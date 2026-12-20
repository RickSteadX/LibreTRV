//! Trade posts.

use super::*;

/// A trade at a placed trading post, as the client reads it. Both players are listed with
/// `PendingPlayerAdded` ahead of the post's delta, and the post is kept while in use. The trade's
/// insertion names both at state 0. The partner sees an offer in the giver's Escrow. The swap ends
/// with `TradeTerminated (key, 0)` to both and the bags swapped. Then a leave mid-trade ends it on
/// the partner's client with no `TradeTerminated` (`FUN_1407b2f30`). The trade's entry goes and
/// the partner is listed again before the leaver's despawn. The leaver's offer is back in its
/// stored bag.
#[test]
fn post_trade_matches_client() {
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    use libretrv_entity::{Change, ComponentView, Val};
    use libretrv_world::trade::TRADING_POST;

    use crate::world::inventory::EscrowMove;

    const STONE: &str = "item/zq_stone";
    const FLUX: &str = "item/crafting/flux";
    const POST_ITEM: &str = "placeable/tradingpost";
    let item = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let items = [
        (STONE, "Items"),
        (FLUX, "Crafting"),
        (POST_ITEM, "Building"),
    ];
    let items = ItemCatalog::from_items(items.map(|(path, category)| item(path, category)).into());
    let pairs = (tables::PLACEHOLDER_OBJECTS.iter().copied())
        .chain([(POST_ITEM, TRADING_POST)])
        .map(|(item, spawn)| (item.to_owned(), spawn.to_owned()));
    let content = Arc::unwrap_or_clone(tables::placeholder())
        .with_items(items)
        .with_objects(libretrv_world::ObjectCatalog::from_pairs(pairs));
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    f.step(1, [40.0, 0.0, 0.0]);
    f.step(2, [40.0, 0.0, 2.0]);
    let now = Instant::now();
    let cell = [f.spawn[0] as i32 + 41, 85, f.spawn[2] as i32];
    let gifts = [
        (alice, ItemStack::new(POST_ITEM, 1)),
        (alice, ItemStack::new(STONE, 1)),
        (bob, ItemStack::new(FLUX, 500)),
    ];
    for (account, stack) in gifts {
        let grant = "inventory.grant";
        (f.host)
            .grant_items(
                &mut f.store,
                Actor::server(),
                grant,
                account,
                &[stack],
                "test",
            )
            .unwrap();
    }
    drain(&mut to_alice);
    (f.host).build(
        &mut f.store,
        SessionId(1),
        place_object(POST_ITEM, cell, 0),
        now,
    );
    let (spawns, _) = objects_in(&drain(&mut to_alice));
    assert_eq!(spawns[0].asset_path.as_deref(), Some(TRADING_POST));
    let post = spawns[0].entity;
    drain(&mut to_bob);

    // The post's net events, field 4 30, by name.
    let on_post = |messages: &[RawMessage], name: &str| -> Vec<Vec<Param>> {
        let events = messages
            .iter()
            .filter_map(|m| wire::WorldNetEvent::from_raw(m).ok());
        events
            .filter(|e| e.entity_id == post && e.event_name == name && e.event_constant == Some(30))
            .map(|e| net_event::parse_params(&e.params.bytes).unwrap())
            .collect()
    };
    // The post's 0x3C deltas of s1 `num`, entry by entry.
    let entries = |messages: &[RawMessage], num: u64| -> Vec<(u64, Change)> {
        let updates = messages.iter().filter(|m| {
            m.type_id == wire::WorldEntityUpdate::TYPE_ID
                && m.field(0).and_then(|f| f.value.as_int()) == Some(i128::from(post))
        });
        let bodies = updates
            .flat_map(update_components)
            .filter(|(w, _)| *w == 0x3C);
        let patches = bodies.filter_map(|(_, body)| {
            ComponentView::parse_delta(0x3C, &body)
                .unwrap()
                .patch(1, num)
        });
        patches.flat_map(|patch| patch.entries).collect()
    };
    let sides = |change: &Change| -> Vec<(Option<Val>, Option<Val>)> {
        let Change::Replace(Val::Obj(trade)) = change else {
            panic!("an insertion: {change:?}");
        };
        let Some(Val::List(sides)) = trade.get(0, 0) else {
            panic!("its sides");
        };
        let side = |side: &Val| match side {
            Val::Obj(side) => (side.get(0, 0).cloned(), side.get(0, 2).cloned()),
            _ => panic!("a side"),
        };
        sides.iter().map(side).collect()
    };
    let slot_of = |f: &Fixture, session: u64, prefab: &str| {
        let held = f.host.registry().inventory(SessionId(session)).unwrap();
        let mut items = held.items();
        let (kind, at, _) = items
            .find(|(_, _, slot)| slot.item.prefab == prefab)
            .unwrap();
        (kind, at)
    };
    let terminated = |messages: &[RawMessage]| on_post(messages, net_event::TRADE_TERMINATED);

    // Both use the post: each listing reaches both, PendingPlayerAdded ahead of its delta, and
    // no interaction is cancelled.
    let subject = i64::try_from(post).unwrap();
    f.host
        .world_interaction(&mut f.store, SessionId(1), subject, 7);
    f.host
        .world_interaction(&mut f.store, SessionId(2), subject, 8);
    let seen = drain(&mut to_bob);
    let added = on_post(&seen, net_event::PENDING_PLAYER_ADDED);
    assert_eq!(added, [vec![Param::Int64(41)], vec![Param::Int64(42)]]);
    assert_eq!(entries(&seen, 0).len(), 2);
    assert!(
        !names(&seen)
            .iter()
            .any(|name| name == "CancelInteractionRPC")
    );
    drain(&mut to_alice);

    // Its owner's pick-up is refused while players are at it.
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Destroy { pos: cell },
        now,
    );
    assert!(objects_in(&drain(&mut to_bob)).1.is_empty());
    assert!(f.host.registry().post_in_use(EntityId(post)));
    drain(&mut to_alice);

    // Alice picks Bob: both leave the list, and the trade's insertion names both at state 0.
    f.host.initiate_trade(
        &mut f.store,
        SessionId(1),
        Some(EntityId(post)),
        EntityId(42),
        now,
    );
    let seen = drain(&mut to_bob);
    assert_eq!(on_post(&seen, net_event::PENDING_PLAYER_REMOVED).len(), 2);
    let started = entries(&seen, 1);
    assert_eq!(started.len(), 1);
    let both_open = vec![
        (Some(Val::I64(41)), Some(Val::Int(0))),
        (Some(Val::I64(42)), Some(Val::Int(0))),
    ];
    assert_eq!(sides(&started[0].1), both_open);
    let key = started[0].0;
    drain(&mut to_alice);

    // Each offers; Bob sees Alice's stone in her Escrow (0xE2), as the client's window reads it.
    let (from, at) = slot_of(&f, 1, STONE);
    let offer = EscrowMove::In { from, at, count: 1 };
    f.host.escrow_move(SessionId(1), offer, now).unwrap();
    let escrow_of = |messages: &[RawMessage], entity: u64| {
        messages
            .iter()
            .filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID)
            .filter(|m| m.field(0).and_then(|f| f.value.as_int()) == Some(i128::from(entity)))
            .flat_map(update_components)
            .any(|(wire, _)| wire == 0xE2)
    };
    assert!(escrow_of(&drain(&mut to_bob), 41));
    let (from, at) = slot_of(&f, 2, FLUX);
    let offer = EscrowMove::In {
        from,
        at,
        count: 500,
    };
    f.host.escrow_move(SessionId(2), offer, now).unwrap();
    for session in [1, 2] {
        f.host.lock_trade(SessionId(session));
    }
    let later = now + Duration::from_secs(2);
    // trvctl's `trade list`: both accounts, locked in, one stack offered each.
    let report = f.host.trades_report(later);
    let [post_shown] = report.as_slice() else {
        panic!("{report:?}");
    };
    assert_eq!((post_shown.post, post_shown.pending), (post, 0));
    let sides: Vec<(u64, &str, u32)> = (post_shown.trades.iter())
        .flat_map(|trade| &trade.sides)
        .map(|side| (side.account.0, side.state.as_str(), side.offered))
        .collect();
    let id = |account: AccountId| u64::try_from(account.0).unwrap();
    assert_eq!(
        sides,
        [(id(alice), "locked_in", 1), (id(bob), "locked_in", 1)]
    );
    f.host
        .accept_trade(&mut f.store, SessionId(1), later)
        .unwrap();
    drain(&mut to_alice);
    drain(&mut to_bob);
    f.host
        .accept_trade(&mut f.store, SessionId(2), later)
        .unwrap();
    let done = vec![vec![Param::Int(i64::try_from(key).unwrap()), Param::Int(0)]];
    assert_eq!(terminated(&drain(&mut to_alice)), done);
    assert_eq!(terminated(&drain(&mut to_bob)), done);
    let held = |f: &Fixture, session: u64, prefab: &str| {
        f.host
            .registry()
            .inventory(SessionId(session))
            .unwrap()
            .count_of(prefab)
    };
    assert_eq!((held(&f, 1, FLUX), held(&f, 1, STONE)), (500, 0));
    assert_eq!((held(&f, 2, STONE), held(&f, 2, FLUX)), (1, 0));
    assert!(!f.host.registry().post_in_use(EntityId(post)));

    // A second trade, Bob offering the stone; Bob leaves mid-trade. Alice sees the entry go and
    // herself listed again in a frame before Bob's despawn, with no TradeTerminated, and Bob's
    // stored bag holds the stone again.
    f.host
        .world_interaction(&mut f.store, SessionId(1), subject, 9);
    f.host
        .world_interaction(&mut f.store, SessionId(2), subject, 10);
    f.host
        .initiate_trade(&mut f.store, SessionId(1), None, EntityId(42), now);
    let (from, at) = slot_of(&f, 2, STONE);
    let offer = EscrowMove::In { from, at, count: 1 };
    f.host.escrow_move(SessionId(2), offer, now).unwrap();
    drain(&mut to_alice);
    f.host.leave(&mut f.store, SessionId(2));
    let frames = drain_frames(&mut to_alice);
    assert!(frames.iter().all(|frame| terminated(frame).is_empty()));
    let ended = frames.iter().position(|frame| {
        on_post(frame, net_event::PENDING_PLAYER_ADDED) == [vec![Param::Int64(41)]]
    });
    let removed = protocol::player_removed(42);
    let gone = frames.iter().position(|frame| frame.contains(&removed));
    let (Some(ended), Some(gone)) = (ended, gone) else {
        panic!("the end and the despawn: {ended:?} {gone:?}");
    };
    assert!(
        ended < gone,
        "the end at frame {ended}, the despawn at {gone}"
    );
    let rows = f.store.items().load(bob).unwrap();
    let escrow = libretrv_world::inventory::ContainerKind::Escrow.index();
    assert!(
        rows.iter()
            .any(|row| row.prefab == STONE && row.container != escrow)
    );
    assert!(rows.iter().all(|row| row.container != escrow));
}

/// A trading post the hub entry spawns as a whole entity (form B, the October hub's, seen),
/// its prefab in its own 0x0 f0 with the capture's `!`, is a post: its use lists the player.
#[test]
fn entry_post_lists_user() {
    use libretrv_entity::{Body, EntityBuilder, Val};
    use libretrv_world::trade::TRADING_POST;

    const POST: u64 = 900_077;
    let mut own = Body::new(0x00).unwrap();
    own.set_in(0, 0, Val::Str(format!("!{TRADING_POST}")))
        .unwrap();
    let mut entity = EntityBuilder::new(0x36, i64::try_from(POST).unwrap());
    entity.push(&own);
    let post = wire::WorldSpawnEntity {
        entity_id: Some(POST),
        entity: entity.assemble().into(),
        ..wire::WorldSpawnEntity::default()
    };
    let entry = HubEntry::synthetic(None).unwrap().with_spawn(post);
    let mut f = Fixture::with_hub_entry(Arc::new(entry), None, FIRST_ID);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let subject = i64::try_from(POST).unwrap();
    f.host
        .world_interaction(&mut f.store, SessionId(1), subject, 7);
    let report = f.host.trades_report(Instant::now());
    let listed: Vec<(u64, u32)> = report.iter().map(|p| (p.post, p.pending)).collect();
    assert_eq!(listed, [(POST, 1)]);
    assert!(!names(&drain(&mut to_alice)).contains(&"CancelInteractionRPC".to_owned()));
}

/// A trade-blocked account (`account.trade_block`) is refused its trade request with
/// `$PleaseContactCSForSupport` and leaves the post's list; its use of a post is refused and
/// cancelled the same way, and its partner stays listed.
#[test]
fn blocked_account_gets_cs_text() {
    use libretrv_entity::{Body, EntityBuilder, Val};
    use libretrv_store::{NewSanction, SanctionKind};
    use libretrv_world::trade::TRADING_POST;

    const POST: u64 = 900_078;
    let mut own = Body::new(0x00).unwrap();
    own.set_in(0, 0, Val::Str(format!("!{TRADING_POST}")))
        .unwrap();
    let mut entity = EntityBuilder::new(0x36, i64::try_from(POST).unwrap());
    entity.push(&own);
    let post = wire::WorldSpawnEntity {
        entity_id: Some(POST),
        entity: entity.assemble().into(),
        ..wire::WorldSpawnEntity::default()
    };
    let entry = HubEntry::synthetic(None).unwrap().with_spawn(post);
    let mut f = Fixture::with_hub_entry(Arc::new(entry), None, FIRST_ID);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    let subject = i64::try_from(POST).unwrap();
    f.host
        .world_interaction(&mut f.store, SessionId(1), subject, 7);
    f.host
        .world_interaction(&mut f.store, SessionId(2), subject, 8);
    let pending = |f: &Fixture| f.host.trades_report(Instant::now())[0].pending;
    assert_eq!(pending(&f), 2);
    let block = NewSanction {
        kind: SanctionKind::Trade,
        channel: None,
        reason: "scam",
        ends_at: None,
    };
    (f.store.moderation())
        .sanction(Actor::server(), alice, &block)
        .unwrap();
    drain(&mut to_alice);
    drain(&mut to_bob);

    // `TradeLimitChanged (1, 0, code)` on Alice's own 0x7FE: the client's CS text.
    let keys = |messages: &[RawMessage]| -> Vec<Vec<Param>> {
        let events = messages
            .iter()
            .filter_map(|m| wire::WorldNetEvent::from_raw(m).ok());
        let blocked = events.filter(|e| {
            e.entity_id == 41
                && e.event_name == net_event::TRADE_LIMIT_CHANGED
                && e.event_constant == Some(1023)
        });
        blocked
            .map(|e| net_event::parse_params(&e.params.bytes).unwrap())
            .collect()
    };
    let cs = vec![
        Param::Int(trade::TRADE_BLOCKED_KIND),
        Param::Int(0),
        Param::Int(trade::TRADE_BLOCKED_CODE),
    ];
    let now = Instant::now();
    (f.host).initiate_trade(
        &mut f.store,
        SessionId(1),
        Some(EntityId(POST)),
        EntityId(42),
        now,
    );
    assert_eq!(keys(&drain(&mut to_alice)), std::slice::from_ref(&cs));
    let report = f.host.trades_report(now);
    assert!(report[0].trades.is_empty());
    assert_eq!(pending(&f), 1, "Bob alone stays listed");

    f.host
        .world_interaction(&mut f.store, SessionId(1), subject, 9);
    let told = drain(&mut to_alice);
    assert_eq!(keys(&told), [cs]);
    assert!(names(&told).contains(&"CancelInteractionRPC".to_owned()));
    assert_eq!(pending(&f), 1);
}

/// The entry's own 0x290 says f2 true beside the listing slots for a player of the Marketplace's
/// mastery (the official server sent f2 at every entry). Below it, where no slot can hold a sale
/// for f2's notice, the own 0x290 keeps the client's defaults.
#[test]
fn entry_0x290_sets_f2() {
    use libretrv_entity::{ComponentView, Val};

    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    content.mastery = libretrv_content::tables::MasteryTable {
        deltas: vec![10; 21],
        level_rewards: vec![Vec::new(); 21],
        ..Default::default()
    };
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    master(&mut f, alice, 20);
    let own_market = |direct: &[RawMessage], own: u64| -> Vec<(Vec<u64>, Option<Val>)> {
        let updates = direct.iter().filter(|m| {
            m.type_id == wire::WorldEntityUpdate::TYPE_ID
                && m.field(0).and_then(|f| f.value.as_int()) == Some(i128::from(own))
        });
        let bodies = updates
            .flat_map(update_components)
            .filter(|(w, _)| *w == 0x290);
        let read = |(_, body): (u64, Vec<u8>)| {
            let view = ComponentView::parse_delta(0x290, &body).unwrap();
            (view.fields(0), view.get(0, 2))
        };
        bodies.map(read).collect()
    };
    let (_, direct) = f.join(1, alice, 41);
    assert_eq!(
        own_market(&direct, 41),
        [(vec![0, 2], Some(Val::Bool(true)))]
    );
    let (_, direct) = f.join(2, bob, 42);
    assert!(own_market(&direct, 42).is_empty());
}
