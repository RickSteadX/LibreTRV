//! A run's players on the world host (D3c, `delves::run`): the join's seat of the
//! DelvePlayerData from the account, a rating fact kept in the record, a frame's experience told
//! in one class progression.

use libretrv_world::delves::events::{DelveEvent, Part};
use libretrv_world::delves::rating::Pair;
use libretrv_world::delves::records::RecordsPart;
use libretrv_world::delves::store::DelveRecord;
use libretrv_world::delves::{DelveData, DelveOrder};
use libretrv_world::{DelveKind, EntityId};

use super::*;

/// Run 3's pair at its entry (OBSERVED, gap-2-6).
const RUN3: (f32, f32) = (5871.9336, 5968.936);

/// Plan D3c test 2, the host's part. The join seats alice's row from her karma (Minor 290,
/// Major 298: f9 301) and her record's private pair, slots 0/1; the postpath's fact keeps the
/// new pair; three grants in one batch go each with its GrantExperience and one 0x14 after the
/// last (OBSERVED run 2: 18 + 16 + 18, one 0x14 of +52).
#[test]
fn a_delve_join_seats_its_row_and_the_run_keeps_its_pair_and_tells_progress_once() {
    let mut f = Fixture::start_with(None, synthetic(), None, FIRST_ID);
    let alice = f.account("Alice");
    let karma = serde_json::json!({"DelveCompletionMinor": 290, "DelveCompletionMajor": 298});
    let key = super::super::lootbox::KARMA_KEY;
    (f.host.store_extra(&mut f.store, alice, key, &karma)).unwrap();
    let mut record = DelveRecord::default();
    record.set_pair(DelveKind::Private, -1, Pair::new(RUN3.0, RUN3.1));
    record.save(&mut f.store, alice).unwrap();
    let order = DelveOrder::private(&DelveData::builtin().world, 126, vec![alice]);
    let hosted = f.host.serve_delve(&mut f.store, &order, 7, 1_000);
    let world = hosted.unwrap().world.id;
    f.hub = world;
    // Her rested pool spent, so that the grants below stay within her level.
    let spent = f
        .host
        .set_rested(&mut f.store, Actor::server(), alice, Some(0));
    spent.unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);

    // The seat.
    let delve = f.host.registry.delve(world).unwrap();
    let rows = &delve.service().state().tiers[0].players;
    let row = rows.iter().find(|row| row.player == 41).unwrap();
    assert_eq!((row.f3, row.f4), RUN3);
    let counts = (row.f5, row.f6, row.f7, row.f8, row.f9);
    assert_eq!(counts, (290, 298, 0, 1, 301));

    // A rating's fact: the pair kept.
    let rated = Pair::new(5880.5615, RUN3.1);
    let parts = vec![Part::Records(RecordsPart::Rated {
        kind: DelveKind::Private,
        pair: rated,
    })];
    let fact = DelveEvent::OwnUpdate {
        player: EntityId(41),
        parts,
    };
    let fact = Outgoing::new(SessionId(1), WorldEvent::Delve(fact));
    f.host.route_with_progress(&mut f.store, vec![fact]);
    let kept = DelveRecord::load(&mut f.store, alice).unwrap();
    assert_eq!(kept.private, Some(rated));

    // Three grants, one 0x14 after the last.
    drain(&mut to_alice);
    let mut events = Vec::new();
    for official in [15.0, 12.0, 15.0] {
        events.extend(f.host.registry.grant_experience(SessionId(1), official));
    }
    let amounts = events.iter().filter_map(|out| match out.event {
        WorldEvent::ExperienceGained { amount, .. } => Some(amount),
        _ => None,
    });
    let amounts: Vec<u32> = amounts.collect();
    assert_eq!(amounts.len(), 3);
    f.host.route_with_progress(&mut f.store, events);
    let messages: Vec<RawMessage> = drain_frames(&mut to_alice).concat();
    let grants: Vec<RawMessage> = (amounts.iter())
        .map(|&amount| protocol::grant_experience(41, amount))
        .collect();
    let grants = messages
        .iter()
        .enumerate()
        .filter(|(_, message)| grants.contains(message));
    let grants: Vec<usize> = grants.map(|(at, _)| at).collect();
    assert_eq!(grants.len(), 3);
    let progressions = messages.iter().enumerate().filter(|(_, message)| {
        message.type_id == wire::WorldEntityUpdate::TYPE_ID
            && message.field(0).and_then(|f| f.value.as_int()) == Some(41)
            && update_components(message)
                .iter()
                .any(|(component, _)| *component == protocol::CLASS_COMPONENT)
    });
    let progressions: Vec<usize> = progressions.map(|(at, _)| at).collect();
    let [one] = progressions[..] else {
        panic!("one 0x14: {progressions:?}");
    };
    assert!(grants.iter().all(|&grant| grant < one), "{grants:?} {one}");
}
