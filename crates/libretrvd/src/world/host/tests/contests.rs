//! Contests.

use super::*;

/// A contest pays its tiers once after the week, and never for the weeks before.
#[test]
fn contest_pays_tiers_once() {
    use crate::world::content::{Catalog, EntryContext, PlayerBuilder, StoreData};
    use libretrv_content::tables::{Board, BoardSource, Claim, Claims, ItemDef, LeaderboardTable};
    use libretrv_entity::{
        Body, Change, EntityBuilder, EntityView, ObjectBuilder, UpdateView, Val,
    };
    use libretrv_world::progress::ProgressChange;
    const COINS: &str = "item/currency/coin_bomb_legacy";
    const WEDNESDAY: i64 = 1_793_793_600_000;
    const MONDAY: i64 = 1_794_222_000_000;
    const XP: &str = "$Leaderboard_XPAllClasses_Weekly";
    let mut object = ObjectBuilder::new("claimprefab").unwrap();
    object.set_in(0, 11, Val::Bool(true)).unwrap();
    let claim = |n| Claim {
        kind: "ClaimPrefab".into(),
        items: vec![(COINS.into(), n)],
        object: object.encode(),
        auto: true,
        ..Claim::default()
    };
    let keys = ["empowered_4", "booster5_mystic_1", "lootbox_dailychest_1"];
    let claims = keys.into_iter().zip([1, 10, 100]);
    let claims = claims.map(|(key, n)| (format!("contest_{key}"), claim(n)));
    let metric = libretrv_content::tables::player_metric("TotalPrestigeLevels").unwrap();
    let paragon = BoardSource::PlayerMetric { metric };
    let board = |id, contest_only, name: &str, source| Board {
        id,
        name: name.into(),
        reset: 2,
        contest_only,
        tracking: 1,
        source,
    };
    let boards = [
        board(10019, true, XP, BoardSource::XpAllClasses),
        board(50000, false, "", paragon),
    ];
    let coins = ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(COINS)
    };
    let mut f = heap_fixture_with(synthetic(), vec![coins], |content| {
        content.leaderboards = LeaderboardTable {
            boards: boards.into_iter().map(|b| (b.id, b)).collect(),
        };
        content.claims = Claims::from_claims(claims);
    });
    let classes = class_page();
    let content = Arc::clone(f.host.registry().content());
    let players = PlayerBuilder::synthetic();
    let catalog = Catalog::load(classes, StoreData::builtin(), &content, &players);
    f.host.set_catalog(Arc::new(catalog.unwrap()));
    f.host.registry.set_wall_clock(Instant::now(), WEDNESDAY);
    let contests = Contests::load(&content.leaderboards, &content.claims, |_| None);
    f.host.set_contests(&mut f.store, Some(Arc::new(contests)));
    let alice = f.account("Alice");
    let week = 7 * 86_400_000;
    let past = [MONDAY - week, MONDAY - 2 * week].map(|period_ends| libretrv_store::Score {
        board: 50000,
        period_ends,
        score: 100.0,
        at: period_ends - 1,
    });
    let past = [(alice, past.to_vec())];
    f.store.metrics().upsert(&[], &past).unwrap();
    // A captured contests service, its 0x2E6 empty.
    let mut service = EntityBuilder::new(0x36, 7);
    let captured = Body::new(protocol::CONTESTS_COMPONENT).unwrap();
    service.push_raw(protocol::CONTESTS_COMPONENT, captured.encode());
    let entry = HubEntry::synthetic(None).unwrap();
    let entry = entry.with_sent_service(7, service.assemble().into());
    // Per period of the entry's 0x2E6, its contests' boards; and the periods' ends.
    let listed = |f: &Fixture| {
        let mut at = EntryContext::new(f.hub.0, "hub", WorldKind::Hub, alice.0, 9, 41, [0; 3]);
        at.contests = f.host.contests_body(Instant::now());
        let loaded = entry.player_loaded_messages(&at);
        let service = wire::WorldServiceState::from_raw(&loaded[0]).unwrap();
        let service = EntityView::parse(&service.entity).unwrap();
        let view = service.component(protocol::CONTESTS_COMPONENT).unwrap();
        let list = |value: Option<Val>| match value {
            Some(Val::List(list)) => list,
            other => panic!("{other:?}"),
        };
        let field = |value: &Val, num| match value {
            Val::Obj(object) => object.get(0, num).cloned(),
            _ => None,
        };
        let boards = list(view.get(0, 3)).into_iter().map(|period| {
            let contests = list(field(&period, 0));
            contests.iter().map(|contest| field(contest, 1)).collect()
        });
        let ends = list(view.get(0, 4)).into_iter().map(|end| field(&end, 0));
        (boards.collect::<Vec<Vec<_>>>(), ends.collect::<Vec<_>>())
    };
    // Thursday 11:00 UTC ends the day.
    let ends = [0, WEDNESDAY + 23 * 3_600_000, MONDAY];
    let ends = ends.map(|ms| Some(Val::I64(ms)));
    let both = vec![Some(Val::I64(50000)), Some(Val::I64(10019))];
    assert_eq!(listed(&f), (vec![vec![], vec![], both], ends.to_vec()));
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.host.think(&mut f.store, Instant::now());
    assert!(f.store.claims().list(alice).unwrap().is_empty());

    let admin = Actor::Admin { uid: 1, pid: 1 };
    let gain = ProgressChange::Gain(25_000);
    let made = f
        .host
        .change_progress(&mut f.store, admin, "xp.grant", alice, None, gain);
    made.unwrap();
    // The week ends; its pay waits a grace.
    let at = |f: &mut Fixture, ms| {
        f.host.registry.set_wall_clock(Instant::now(), ms);
        f.host.think(&mut f.store, Instant::now());
    };
    at(&mut f, MONDAY + 1_000);
    drain(&mut to_alice);
    at(&mut f, MONDAY + 62_000);
    let claims = |m: &RawMessage| {
        let update = m.type_id == wire::WorldEntityUpdate::TYPE_ID;
        update
            && update_components(m)
                .iter()
                .any(|c| c.0 == protocol::CLAIMS_COMPONENT)
    };
    let frames = drain_frames(&mut to_alice).into_iter();
    let frames = frames.filter(|frame| frame.iter().any(claims));
    let [frame] = &frames.collect::<Vec<_>>()[..] else {
        panic!("not one frame of claims");
    };
    let update = frame.last().and_then(|m| m.field(1)?.value.as_bytes());
    let update = UpdateView::parse(update.unwrap()).unwrap();
    let added = update.component(protocol::CLAIMS_COMPONENT).unwrap();
    let added = added.patch(0, 0).unwrap().entries.into_iter();
    let added = added.map(|(_, change)| match change {
        Change::Replace(Val::Obj(element)) => match element.get(0, 1) {
            Some(Val::Obj(claim)) => (claim.get(0, 10).cloned(), claim.get(0, 4).cloned()),
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    });
    let text = ["$Claims_ContestDescription", XP, "1", "25000"];
    let text = Some(Val::List(text.map(|s| Val::Str(s.into())).to_vec()));
    let key = |key: &str| Some(Val::Str(key.into()));
    let paid = vec![
        (key("contest_booster5_mystic_1"), text.clone()),
        (key("contest_lootbox_dailychest_1"), text),
    ];
    assert_eq!(added.collect::<Vec<_>>(), paid);
    let coins = |f: &mut Fixture| {
        let held = f.store.items().load(alice).unwrap().into_iter();
        let held = held.filter(|row| row.prefab == COINS);
        held.map(|row| row.count).sum::<u32>()
    };
    assert_eq!(coins(&mut f), 110);
    at(&mut f, MONDAY + 63_000);
    f.host.leave(&mut f.store, SessionId(1));
    let _ = f.join(2, alice, 42);
    at(&mut f, MONDAY + 64_000);
    let claimed = f.store.claims().list(alice).unwrap().len();
    assert_eq!((claimed, coins(&mut f)), (2, 110));

    // Off: no contest listed, and the experience board is not tracked.
    f.host.leave(&mut f.store, SessionId(2));
    f.host.set_contests(&mut f.store, None);
    let next = [MONDAY + 86_400_000, MONDAY + week].map(|ms| Some(Val::I64(ms)));
    let none = vec![Some(Val::I64(0)), next[0].clone(), next[1].clone()];
    assert_eq!(listed(&f), (vec![vec![]; 3], none));
    let bob = f.account("Bob");
    let _ = f.join(3, bob, 43);
    let made = f
        .host
        .change_progress(&mut f.store, admin, "xp.grant", bob, None, gain);
    made.unwrap();
    f.host.leave(&mut f.store, SessionId(3));
    let scores = f.store.metrics().scores(bob, MONDAY + 64_000).unwrap();
    assert!(scores.iter().all(|s| s.board != 10019), "{scores:?}");
}
