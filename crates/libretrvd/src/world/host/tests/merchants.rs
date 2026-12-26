//! Merchants and their offers.

use super::*;

/// A merchant data/merchants.yaml names sells from its spawn's own inline catalog. Its
/// interaction stands. A purchase takes the price and gives the item in one frame with 0xA6 f15
/// and `OnPurchaseCompleted (offer, true)`, up to the offer's limit. A purchase it cannot pay,
/// one past the limit and one after `NotifyFinished` get `(offer, false)` alone. Another 0x218
/// holder's interaction is cancelled. f15 goes in the entry only once the account bought.
#[test]
fn merchant_sells_up_to_limit() {
    use crate::world::content::EntryContext;
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    use libretrv_entity::{Body, EntityBuilder, EntityView, Obj, Val};
    use libretrv_store::WorldKind;
    use libretrv_world::inventory::ContainerKind;

    const ECHOES: &str = "item/currency/progression/progression_essence";
    const SPHERE: &str = "item/currency/progression/progression_node_unlock";
    const KEY: &str = "purchase_nodes_2";
    let (celestial, other) = (900_001_u64, 900_002_u64);
    // A form-B spawn of `prefab` whose 0x218 holds one catalog: a sphere for 1,100 echoes, limit 2.
    let spawn = |id: u64, prefab: &str| {
        let requirement = Obj::new()
            .with(0, Val::Str("none".into()))
            .with(1, Val::Obj(Obj::new()));
        let offer = Obj::new()
            .with(0, Val::Str(SPHERE.into()))
            .with(1, Val::Int(1))
            .with(2, Val::Str(ECHOES.into()))
            .with(3, Val::Int(1_100))
            .with(6, Val::Str(KEY.into()))
            .with(11, Val::Str(KEY.into()))
            .with(17, Val::Obj(requirement));
        let limit = Val::Obj(Obj::new().with(0, Val::Int(2)));
        let catalog = Obj::new()
            .with(0, Val::List(vec![Val::Obj(offer)]))
            .with(1, Val::StrMap(vec![(KEY.into(), limit)]))
            .with(4, Val::Int(-1));
        let mut store = Body::new(0x218).unwrap();
        store
            .set_in(1, 0, Val::List(vec![Val::Obj(catalog)]))
            .unwrap();
        let mut own = Body::new(0x00).unwrap();
        own.set_in(0, 0, Val::Str(prefab.into())).unwrap();
        let mut entity = EntityBuilder::new(0x58, i64::try_from(id).unwrap());
        entity.push(&own).push(&store);
        wire::WorldSpawnEntity {
            entity_id: Some(id),
            entity: entity.assemble().into(),
            ..wire::WorldSpawnEntity::default()
        }
    };
    let entry = HubEntry::synthetic(None).unwrap();
    let entry = entry.with_spawn(spawn(celestial, "npc/chloromancer_progression_hub"));
    let entry = entry.with_spawn(spawn(other, "npc/merchant_geode"));
    let item = |path: &str| ItemDef {
        category: "Currency".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let items = ItemCatalog::from_items(vec![item(ECHOES), item(SPHERE)]);
    let content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    let mut f =
        Fixture::start_with_content(None, Arc::new(entry), None, FIRST_ID, Arc::new(content));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    for (account, echoes) in [(alice, 2_300), (bob, 1_100)] {
        let held = libretrv_store::ItemRow {
            container: ContainerKind::Currency.index(),
            slot: 0,
            prefab: ECHOES.into(),
            count: echoes,
            data: None,
        };
        f.store.items().write(account, &[held], &[]).unwrap();
    }
    let (alice_s, bob_s) = (SessionId(1), SessionId(2));
    // 0xA6 f15 of Alice's own entity at an entry.
    let entry_counts = |f: &mut Fixture| {
        let profile = f.host.own_profile(&mut f.store, alice_s).unwrap();
        let mut at = EntryContext::new(f.hub.0, "hub", WorldKind::Hub, alice.0, 9, 41, [0; 3]);
        at = at.with_profile(profile, Vec::new());
        let loaded = f.host.entry.player_loaded_messages(&at);
        let own = (loaded.iter())
            .find(|m| m.type_id == wire::WorldLocalPlayerLoaded::TYPE_ID)
            .unwrap();
        let blob = own.field(2).unwrap().value.as_bytes().unwrap();
        let entity = EntityView::parse(blob).unwrap();
        let store = entity.component(protocol::STORE_COMPONENT).unwrap();
        store.get(0, protocol::NPC_PURCHASES_FIELD)
    };
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    assert_eq!(entry_counts(&mut f), None);
    let count = |f: &Fixture, session, prefab| {
        let inventory = f.host.registry().inventory(session).unwrap();
        inventory.crafting_count(prefab)
    };
    let buy = |f: &mut Fixture, session| f.host.purchase(&mut f.store, session, 0, 0);
    let interact = |f: &mut Fixture, session, subject: u64, counter| {
        let subject = i64::try_from(subject).unwrap();
        f.host
            .world_interaction(&mut f.store, session, subject, counter);
    };
    let answer = |own, ok| protocol::purchase_completed(own, 0, ok);
    let refused = |own, why| {
        let key = format!("$NPC_Store_Cannot_Purchase_{why}");
        [answer(own, false), super::super::trade::notice(&key)]
    };
    // The one frame of a purchase: its answer first, and 0xA6 f15 last.
    let bought = |reader: &mut OutboxReader| {
        let frames = drain_frames(reader);
        let [frame] = &frames[..] else {
            panic!("{} frames", frames.len());
        };
        assert_eq!(frame.first(), Some(&answer(41, true)));
        let bodies = deltas(frame, 41, protocol::STORE_COMPONENT);
        let view = libretrv_entity::ComponentView::parse_delta(0xa6, &bodies[0]).unwrap();
        view.get(0, protocol::NPC_PURCHASES_FIELD)
    };
    let shown = |n| {
        let element = Val::Obj(Obj::new().with(0, Val::Int(n)));
        Some(Val::StrMap(vec![(KEY.into(), element)]))
    };

    // Before its store is open a purchase is refused; the Celestial's interaction stands.
    buy(&mut f, alice_s);
    assert_eq!(drain(&mut to_alice), refused(41, "Default"));
    interact(&mut f, alice_s, celestial, 7);
    assert!(drain(&mut to_alice).is_empty());
    // Two purchases take 1,100 echoes each and give a sphere each, the count shown in f15.
    buy(&mut f, alice_s);
    assert_eq!(bought(&mut to_alice), shown(1));
    buy(&mut f, alice_s);
    assert_eq!(bought(&mut to_alice), shown(2));
    let held = |f: &Fixture, session| (count(f, session, ECHOES), count(f, session, SPHERE));
    assert_eq!(held(&f, alice_s), (100, 2));
    // The third is past the limit: refused alone, nothing changed.
    buy(&mut f, alice_s);
    assert_eq!(drain(&mut to_alice), refused(41, "Maximum"));
    assert_eq!(held(&f, alice_s), (100, 2));

    // Bob's store closes at NotifyFinished; opened again it sells him one, and a second he
    // cannot pay for is refused.
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_bob);
    drain(&mut to_alice);
    interact(&mut f, bob_s, celestial, 3);
    f.host.close_merchant(bob_s);
    buy(&mut f, bob_s);
    assert_eq!(drain(&mut to_bob), refused(42, "Default"));
    interact(&mut f, bob_s, celestial, 4);
    buy(&mut f, bob_s);
    let frames = drain_frames(&mut to_bob);
    assert_eq!(frames[0].first(), Some(&answer(42, true)));
    assert_eq!(held(&f, bob_s), (0, 1));
    buy(&mut f, bob_s);
    assert_eq!(drain(&mut to_bob), refused(42, "Default"));
    assert_eq!(held(&f, bob_s), (0, 1));

    // Another holder of 0x218 is not served: its interaction is cancelled.
    drain(&mut to_alice);
    interact(&mut f, alice_s, other, 9);
    assert_eq!(drain(&mut to_alice), [protocol::cancel_interaction(41, 9)]);
    drain(&mut to_bob);

    // The counts are kept: after a relog the entry shows them, and the limit still holds.
    f.host.leave(&mut f.store, alice_s);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    assert_eq!(entry_counts(&mut f), shown(2));
    interact(&mut f, alice_s, celestial, 10);
    buy(&mut f, alice_s);
    assert_eq!(drain(&mut to_alice), refused(41, "Maximum"));
}

/// Murkwater Mark's and Freshwater Fran's offers (data/merchants.yaml). A daily one (f10 1) whose
/// captured f11 names a past day counts under today's daily key, up to its limit. It sells again
/// after the next 11:00 UTC reset. One sold under a live event (f5) is refused while the event is
/// not on, as it is with the live events off.
#[test]
fn daily_resets_event_waits() {
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    use libretrv_entity::{Body, EntityBuilder, Obj, Val};
    use libretrv_world::inventory::ContainerKind;

    const MARKS: &str = "item/currency/progression/fishing_coin";
    const LURE: &str = "item/consumable/lure";
    const OWN: &str = "lures_limit";
    let mark = 900_011_u64;
    let offer = |own: &str, reset: i64, event: &str| {
        let requirement = Obj::new()
            .with(0, Val::Str("none".into()))
            .with(1, Val::Obj(Obj::new()));
        Obj::new()
            .with(0, Val::Str(LURE.into()))
            .with(1, Val::Int(1))
            .with(2, Val::Str(MARKS.into()))
            .with(3, Val::Int(10))
            .with(5, Val::Str(event.into()))
            .with(6, Val::Str(own.into()))
            .with(10, Val::Int(reset))
            .with(11, Val::Str(format!("{own}-2026-10-22-DailyReset")))
            .with(17, Val::Obj(requirement))
    };
    let limit = Val::Obj(Obj::new().with(0, Val::Int(1)));
    let catalog = Obj::new()
        .with(
            0,
            Val::List(vec![
                Val::Obj(offer(OWN, 1, "")),
                Val::Obj(offer("orders", 1, "lava_fishing_dailies")),
            ]),
        )
        .with(
            1,
            Val::StrMap(vec![(format!("{OWN}-2026-10-22-DailyReset"), limit)]),
        )
        .with(4, Val::Int(-1));
    let mut store = Body::new(0x218).unwrap();
    store
        .set_in(1, 0, Val::List(vec![Val::Obj(catalog)]))
        .unwrap();
    let mut own = Body::new(0x00).unwrap();
    own.set_in(0, 0, Val::Str("npc/spirittank_fishing_hub".into()))
        .unwrap();
    let mut entity = EntityBuilder::new(0x58, i64::try_from(mark).unwrap());
    entity.push(&own).push(&store);
    let spawn = wire::WorldSpawnEntity {
        entity_id: Some(mark),
        entity: entity.assemble().into(),
        ..wire::WorldSpawnEntity::default()
    };
    let entry = HubEntry::synthetic(None).unwrap().with_spawn(spawn);
    let item = |path: &str| ItemDef {
        category: "Currency".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let items = ItemCatalog::from_items(vec![item(LURE), item(MARKS)]);
    let content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    let mut f =
        Fixture::start_with_content(None, Arc::new(entry), None, FIRST_ID, Arc::new(content));
    // 2026-12-06 10:00 UTC, an hour before the daily reset.
    f.host
        .registry
        .set_wall_clock(Instant::now(), 1_796_551_200_000);
    let alice = f.account("Alice");
    let held = libretrv_store::ItemRow {
        container: ContainerKind::Currency.index(),
        slot: 0,
        prefab: MARKS.into(),
        count: 100,
        data: None,
    };
    f.store.items().write(alice, &[held], &[]).unwrap();
    let alice_s = SessionId(1);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let subject = i64::try_from(mark).unwrap();
    f.host.world_interaction(&mut f.store, alice_s, subject, 1);
    drain(&mut to_alice);
    let marks = |f: &Fixture| {
        let inventory = f.host.registry().inventory(alice_s).unwrap();
        inventory.crafting_count(MARKS)
    };
    let mut buy = |f: &mut Fixture, at| {
        f.host.purchase(&mut f.store, alice_s, 0, at);
        let frames = drain_frames(&mut to_alice);
        frames.last().and_then(|frame| frame.first().cloned())
    };
    let answer = |at, ok| Some(protocol::purchase_completed(41, at, ok));

    assert_eq!(buy(&mut f, 0), answer(0, true));
    assert_eq!(buy(&mut f, 0), answer(0, false));
    assert_eq!(buy(&mut f, 1), answer(1, false));
    assert_eq!(marks(&f), 90);
    let counts = &f.host.members[&alice_s].npc_purchases;
    assert_eq!(counts.get(&format!("{OWN}-2026-12-6-DailyReset")), Some(&1));
    // 11:01 UTC: the next day's key, sold again.
    f.host
        .registry
        .set_wall_clock(Instant::now(), 1_796_554_860_000);
    assert_eq!(buy(&mut f, 0), answer(0, true));
    assert_eq!(marks(&f), 80);
}

/// A limited offer of the Radiant merchant's kind (monthly, f10 3) sells up to its limit under its
/// month's key, the date unpadded. It refuses the next buy and sells again after the monthly
/// reset. A cubit offer of its NPC store book (f9, f15 2) sells through the store only while its
/// merchant is open. It takes its cubits from the wallet, counts under its week's key in 0xA6 f15
/// and refuses past its weekly limit. Once the client has loaded, the store gets its catalogs with
/// this period's keys, then `OnDailyReset`.
#[test]
fn limited_offer_caps_until_reset() {
    use crate::world::content::{Catalog, PlayerBuilder, PurchaseRefusal, StoreData};
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    use libretrv_entity::{Body, ComponentView, EntityBuilder, Obj, Val};
    use libretrv_store::Currency;
    use libretrv_world::inventory::ContainerKind;

    const COIN: &str = "item/currency/coin_radiant";
    const CACHE: &str = "item/lootbox/dragon/generic_greater_notrade";
    const KEY: &str = "item/key/gearcrafting";
    const PRODUCT: &str = "NPC_ITEM_CRAFTING_GEARCRAFTING_KEY_POINTS";
    let merchant = 900_021_u64;
    let none = || {
        let none = Obj::new().with(0, Val::Str("none".into()));
        Val::Obj(none.with(1, Val::Obj(Obj::new())))
    };
    // As the October hub entry holds them: the Radiant's dragon cache and the gearcrafting key.
    let cache = Obj::new()
        .with(0, Val::Str(CACHE.into()))
        .with(1, Val::Int(1))
        .with(2, Val::Str(COIN.into()))
        .with(3, Val::Int(1))
        .with(6, Val::Str("dragoncache_limit".into()))
        .with(10, Val::Int(3))
        .with(
            11,
            Val::Str("dragoncache_limit-2026-11-1-MonthlyReset".into()),
        )
        .with(17, none());
    let key = Obj::new()
        .with(0, Val::Str(KEY.into()))
        .with(1, Val::Int(1))
        .with(3, Val::Int(4_000))
        .with(6, Val::Str("gearcrafting_key_weekly".into()))
        .with(9, Val::Str(PRODUCT.into()))
        .with(10, Val::Int(2))
        .with(
            11,
            Val::Str("gearcrafting_key_weekly-2026-10-26-WeeklyReset".into()),
        )
        .with(15, Val::Int(2))
        .with(17, none());
    let limit = |n| Val::Obj(Obj::new().with(0, Val::Int(n)));
    let limits = vec![
        ("dragoncache_limit".to_owned(), limit(2)),
        (
            "dragoncache_limit-2026-11-1-MonthlyReset".to_owned(),
            limit(2),
        ),
        ("gearcrafting_key_weekly".to_owned(), limit(1)),
    ];
    let catalog = Obj::new()
        .with(0, Val::List(vec![Val::Obj(cache), Val::Obj(key)]))
        .with(1, Val::StrMap(limits))
        .with(4, Val::Int(-1));
    let mut store = Body::new(0x218).unwrap();
    store
        .set_in(1, 0, Val::List(vec![Val::Obj(catalog)]))
        .unwrap();
    let mut own = Body::new(0x00).unwrap();
    own.set_in(0, 0, Val::Str("npc/hub/merchant_gearcrafting".into()))
        .unwrap();
    let mut entity = EntityBuilder::new(0x58, i64::try_from(merchant).unwrap());
    entity.push(&own).push(&store);
    let spawn = wire::WorldSpawnEntity {
        entity_id: Some(merchant),
        entity: entity.assemble().into(),
        ..wire::WorldSpawnEntity::default()
    };
    let entry = HubEntry::synthetic(None).unwrap().with_spawn(spawn);
    let item = |path: &str| ItemDef {
        category: "Currency".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let items = ItemCatalog::from_items(vec![item(COIN), item(CACHE), item(KEY)]);
    let content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    let mut f =
        Fixture::start_with_content(None, Arc::new(entry), None, FIRST_ID, Arc::new(content));
    let (data, world) = (StoreData::builtin(), f.host.registry().content());
    let catalog = Catalog::load(class_page(), data, world, &PlayerBuilder::synthetic()).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    // Sunday 2026-12-06 12:00 UTC: the next monthly reset is 2027-01-01's, the weekly 12-07's.
    f.host
        .registry
        .set_wall_clock(Instant::now(), 1_796_558_400_000);
    let alice = f.account("Alice");
    let coins = libretrv_store::ItemRow {
        container: ContainerKind::Currency.index(),
        slot: 0,
        prefab: COIN.into(),
        count: 3,
        data: None,
    };
    f.store.items().write(alice, &[coins], &[]).unwrap();
    let admin = Actor::Admin { uid: 1, pid: 1 };
    (f.store
        .wallets()
        .grant(admin, alice, Currency::Cubits, 8_000))
    .unwrap();
    let alice_s = SessionId(1);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let cubits = |f: &mut Fixture| f.store.wallets().get(alice).unwrap().cubits;
    let held = |f: &Fixture, prefab| {
        let inventory = f.host.registry().inventory(alice_s).unwrap();
        inventory.crafting_count(prefab)
    };
    let buy_key = |f: &mut Fixture| {
        let at = (PRODUCT.as_bytes(), b"TWP".as_slice());
        f.host.buy(&mut f.store, alice_s, at, Instant::now()).err()
    };
    let count = |f: &Fixture, key: &str| f.host.members[&alice_s].npc_purchases.get(key).copied();
    const MONTH: &str = "dragoncache_limit-2027-1-1-MonthlyReset";
    const WEEK: &str = "gearcrafting_key_weekly-2026-12-7-WeeklyReset";

    // The book's product does not sell with no merchant open.
    assert_eq!(buy_key(&mut f), Some(PurchaseRefusal::ProductNotFound));
    assert_eq!(cubits(&mut f), 8_000);
    let subject = i64::try_from(merchant).unwrap();
    f.host.world_interaction(&mut f.store, alice_s, subject, 1);
    drain(&mut to_alice);
    let buy = |f: &mut Fixture, to_alice: &mut OutboxReader| {
        f.host.purchase(&mut f.store, alice_s, 0, 0);
        let frames = drain_frames(to_alice);
        frames.last().and_then(|frame| frame.first().cloned())
    };
    let answer = |ok| Some(protocol::purchase_completed(41, 0, ok));

    // Two caches this month, the third refused.
    assert_eq!(buy(&mut f, &mut to_alice), answer(true));
    assert_eq!(buy(&mut f, &mut to_alice), answer(true));
    assert_eq!(buy(&mut f, &mut to_alice), answer(false));
    assert_eq!((held(&f, COIN), held(&f, CACHE)), (1, 2));
    assert_eq!(count(&f, MONTH), Some(2));

    // The key for 4,000 cubits, counted this week; the second is past the weekly limit.
    assert_eq!(buy_key(&mut f), None);
    assert_eq!((cubits(&mut f), held(&f, KEY)), (4_000, 1));
    assert_eq!(count(&f, WEEK), Some(1));
    assert_eq!(buy_key(&mut f), Some(PurchaseRefusal::NotAllowed));
    assert_eq!((cubits(&mut f), held(&f, KEY)), (4_000, 1));

    // Loaded, the store is told its reset, then its offers carry this period's keys.
    drain(&mut to_alice);
    f.host.client_loaded(&mut f.store, alice_s);
    let told = drain(&mut to_alice);
    let reset = protocol::npc_store_event(merchant, "OnDailyReset", "");
    let at = told.iter().position(|message| *message == reset).unwrap();
    let bodies = deltas(&told[at..], merchant, 0x218);
    let view = ComponentView::parse_delta(0x218, &bodies[0]).unwrap();
    let Some(Val::List(catalogs)) = view.get(1, 0) else {
        panic!("no catalogs");
    };
    let Val::Obj(catalog) = &catalogs[0] else {
        panic!("not a catalog");
    };
    let Some(Val::List(offers)) = catalog.get(0, 0) else {
        panic!("no offers");
    };
    let keys: Vec<_> = (offers.iter())
        .map(|offer| match offer {
            Val::Obj(offer) => offer.get(0, 11).cloned(),
            _ => None,
        })
        .collect();
    assert_eq!(
        keys,
        [Some(Val::Str(MONTH.into())), Some(Val::Str(WEEK.into()))]
    );

    // After the monthly reset (2027-01-01 11:01 UTC) the cache sells again, the past keys gone.
    f.host
        .registry
        .set_wall_clock(Instant::now(), 1_798_801_260_000);
    assert_eq!(buy(&mut f, &mut to_alice), answer(true));
    let counts = &f.host.members[&alice_s].npc_purchases;
    let held: Vec<_> = counts.iter().map(|(key, n)| (key.as_str(), *n)).collect();
    assert_eq!(held, [("dragoncache_limit-2027-2-1-MonthlyReset", 1)]);
}
