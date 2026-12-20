//! Gifts and claims.

use super::*;

/// The claims' answers in `messages`: each event's name and its id.
fn claim_answers(messages: &[RawMessage]) -> Vec<(String, Vec<Param>)> {
    let events = messages
        .iter()
        .filter_map(|m| wire::WorldNetEvent::from_raw(m).ok());
    let answers = events.filter(|e| e.event_name.starts_with("Claim"));
    let answers = answers.map(|e| {
        (
            e.event_name,
            net_event::parse_params(&e.params.bytes).unwrap(),
        )
    });
    answers.collect()
}

/// A CLAIM 50 ms after the last is refused, `ClaimFailed (id, 0)`, its claim left waiting;
/// 100 ms after it, the client's own spacing, it is paid.
#[test]
fn second_press_within_50ms_refused() {
    use libretrv_store::claims::{CLAIMED, UNCLAIMED};

    let (mut f, alice, mut to_alice, gift) = gifting();
    gift(&mut f, alice);
    gift(&mut f, alice);
    drain(&mut to_alice);
    let ids = f.store.claims().list(alice).unwrap();
    let ids: Vec<String> = ids.into_iter().map(|row| row.id).collect();
    let text = |id: &str| Param::text(id.as_bytes().to_vec());
    let t0 = Instant::now();
    let presses = [
        (&ids[0], t0, net_event::CLAIM_SUCCEEDED),
        (
            &ids[1],
            t0 + Duration::from_millis(50),
            net_event::CLAIM_FAILED,
        ),
        (
            &ids[1],
            t0 + Duration::from_millis(150),
            net_event::CLAIM_SUCCEEDED,
        ),
    ];
    let mut states = Vec::new();
    for (id, at, answer) in presses {
        f.host.claim(&mut f.store, SessionId(1), id, at);
        let answers = claim_answers(&drain(&mut to_alice));
        let [(name, params)] = &answers[..] else {
            panic!("not one answer: {answers:?}");
        };
        assert_eq!((name.as_str(), &params[0]), (answer, &text(id)));
        let rows = f.store.claims().list(alice).unwrap();
        states.push(rows.iter().map(|row| row.state).collect::<Vec<_>>());
    }
    let expected = [
        vec![CLAIMED, UNCLAIMED],
        vec![CLAIMED, UNCLAIMED],
        vec![CLAIMED, CLAIMED],
    ];
    assert_eq!(states, expected);
}

/// A claim whose stone would pass the stone's carry limit of 1 waits: `ClaimFailed (id, 3)` and
/// the line `$Claims_ItemCapReached` in one frame, its row still waiting, while the first is paid.
#[test]
fn claim_over_carry_limit_waits() {
    use libretrv_store::claims::{CLAIMED, UNCLAIMED};
    use libretrv_world::item_limits::ItemLimits;

    let (mut f, alice, mut to_alice, gift) = gifting();
    let limits = ItemLimits::new([("item/zq_stone".to_owned(), 1, 0)]);
    f.host.registry.set_item_limits(limits);
    gift(&mut f, alice);
    gift(&mut f, alice);
    drain(&mut to_alice);
    let rows = f.store.claims().list(alice).unwrap();
    let ids: Vec<String> = rows.into_iter().map(|row| row.id).collect();
    let t0 = Instant::now();
    f.host.claim(&mut f.store, SessionId(1), &ids[0], t0);
    drain(&mut to_alice);
    let later = t0 + Duration::from_millis(150);
    f.host.claim(&mut f.store, SessionId(1), &ids[1], later);
    let told = drain(&mut to_alice);
    let text = Param::text(ids[1].as_bytes().to_vec());
    let failed = (
        net_event::CLAIM_FAILED.to_owned(),
        vec![text, Param::Int(3)],
    );
    assert_eq!(claim_answers(&told), [failed]);
    let line = told
        .iter()
        .find_map(|m| wire::ChatMessage::from_raw(m).ok());
    let line = line.map(|line| line.text.expose().clone());
    assert_eq!(line.as_deref(), Some("$Claims_ItemCapReached"));
    let rows = f.store.claims().list(alice).unwrap();
    let states: Vec<_> = rows.iter().map(|row| row.state).collect();
    assert_eq!(states, [CLAIMED, UNCLAIMED]);
}

/// The window lists at most 350 claims: the 351st gift's update adds it, removes the
/// oldest and gives the map's count as 350.
#[test]
fn the_351st_claim_removes_the_oldest() {
    use libretrv_entity::ComponentView;

    let (mut f, alice, mut to_alice, gift) = gifting();
    for _ in 0..350 {
        gift(&mut f, alice);
        drain(&mut to_alice);
    }
    gift(&mut f, alice);
    let told = drain(&mut to_alice);
    let bodies = told
        .iter()
        .filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID)
        .flat_map(update_components)
        .filter(|(wire, _)| *wire == protocol::CLAIMS_COMPONENT);
    let patches: Vec<_> = bodies
        .map(|(wire, body)| {
            ComponentView::parse_delta(wire, &body)
                .unwrap()
                .patch(0, 0)
                .unwrap()
        })
        .collect();
    let [patch] = &patches[..] else {
        panic!("not one claims delta: {patches:?}");
    };
    let added: Vec<u64> = patch.entries.iter().map(|(key, _)| *key).collect();
    assert_eq!(
        (added, &patch.removed[..], patch.count),
        (vec![351], &[1][..], 350)
    );
    // The next entry lists the 350 the store keeps waiting, the oldest first.
    let listed = f.host.listed_claims(&mut f.store, alice, None);
    let keys: Vec<u64> = listed.iter().map(|claim| claim.key).collect();
    assert_eq!((keys.len(), keys[0]), (350, 1));
}
