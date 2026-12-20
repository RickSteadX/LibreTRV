//! Reward claims and star bars.

use super::*;

/// A rewards claim that does not fit waits in the window, stored Unclaimed.
#[test]
fn unfit_claim_waits_in_window() {
    use crate::world::content::{Catalog, Claiming, PlayerBuilder, StoreData};
    use libretrv_content::tables::{Claim, Claims, ItemCatalog, ItemDef};
    use libretrv_entity::{Change, Obj, ObjectBuilder, UpdateView, Val};
    use libretrv_world::inventory::ContainerKind;

    const PINATA: &str = "item/pinata_starbar_notrade";
    const JUNK: &str = "item/equipment/zq_junk";
    let pinata = Obj::new().with(0, Val::Str(PINATA.into()));
    let pinata = Val::List(vec![Val::Obj(pinata.with(1, Val::Int(1)))]);
    let mut object = ObjectBuilder::new("claimprefab").unwrap();
    object.set_in(0, 11, Val::Bool(true)).unwrap();
    object.set_in(1, 0, pinata).unwrap();
    let template = Claim {
        kind: "ClaimPrefab".into(),
        items: vec![(PINATA.into(), 1)],
        object: object.encode(),
        auto: true,
        ..Claim::default()
    };
    let item = |path: &str, stackable| ItemDef {
        category: "Items".into(),
        stackable,
        ..ItemDef::new(path)
    };
    let items = ItemCatalog::from_items(vec![item(PINATA, true), item(JUNK, false)]);
    let mut content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    content.claims = Claims::from_claims([("zq_pinata".to_owned(), template)]);
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let classes = class_page();
    let content = f.host.registry().content();
    let players = PlayerBuilder::synthetic();
    let catalog = Catalog::load(classes, StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let alice = f.account("Alice");
    let junk: Vec<_> = (0..150)
        .map(|slot| libretrv_store::ItemRow {
            container: ContainerKind::Adventure.index(),
            slot,
            prefab: JUNK.into(),
            count: 1,
            data: None,
        })
        .collect();
    f.store.items().write(alice, &junk, &[]).unwrap();
    let _alice = f.join(1, alice, 41);

    let keys = ["zq_pinata".to_owned()];
    let gave = f
        .host
        .give_claim(&mut f.store, alice, &keys, Claiming::Items, &[]);
    let gave = gave.unwrap();
    assert!(gave.update.is_none());
    let added = protocol::delta_update(41, &gave.added.unwrap());
    let run = added.field(1).unwrap().value.as_bytes().unwrap();
    let view = UpdateView::parse(run).unwrap();
    let claims = view.component(protocol::CLAIMS_COMPONENT).unwrap();
    let entries = claims.patch(0, 0).unwrap().entries;
    let [(_, Change::Replace(Val::Obj(element)) | Change::Update(Val::Obj(element)))] =
        &entries[..]
    else {
        panic!("not one claim added: {entries:?}");
    };
    let Some(Val::Obj(claim)) = element.get(0, 1) else {
        panic!("no claim in {element:?}");
    };
    let shown = (claim.get(0, 2), claim.get(0, 11));
    assert_eq!(shown, (Some(&Val::Int(0)), Some(&Val::Bool(false))));
    let stored = f.store.claims().list(alice).unwrap();
    let stored: Vec<_> = stored.iter().map(|row| (row.state, row.shown)).collect();
    assert_eq!(stored, [(0, true)]);
    let held = f.store.items().load(alice).unwrap();
    assert!(held.iter().all(|row| row.prefab != PINATA));
}

/// Quest ends fill the Star Bars of the players they credit by their shape, with no daily cap. A
/// lair's is +6, a room's +2. The ninth end fills the bar and pays its tier.
#[test]
fn quest_ends_fill_star_bars() {
    use libretrv_content::tables::{Claim, Claims, StarBarTiers};
    use libretrv_entity::{ComponentView, ObjectBuilder, Val};
    use libretrv_world::dungeon_runs::{ChestRole, stand};
    let tiers = (1..=5).map(|n| (format!("zq_bar_{n}"), format!("zq_bar_patron_{n}")));
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    content.star_bar = StarBarTiers {
        tiers: tiers.collect(),
    };
    // The first tier's claim, paid at once: 500 cubits.
    let mut object = ObjectBuilder::new("claimprefab").unwrap();
    object.set_in(0, 11, Val::Bool(true)).unwrap();
    let tier = Claim {
        kind: "ClaimPrefab".into(),
        points: 500,
        object: object.encode(),
        auto: true,
        ..Claim::default()
    };
    content.claims = Claims::from_claims([("zq_bar_1".to_owned(), tier)]);
    let grounds = AdventureGrounds {
        dungeons: one_room_kits(),
        ..AdventureGrounds::blank()
    };
    let content = Arc::new(content);
    let mut f = Fixture::start_with_grounds(None, synthetic(), None, FIRST_ID, content, grounds);
    let players = crate::world::content::PlayerBuilder::synthetic();
    let content = f.host.registry().content();
    let store_data = crate::world::content::StoreData::builtin();
    let catalog = crate::world::content::Catalog::load(class_page(), store_data, content, &players);
    f.host.set_catalog(Arc::new(catalog.unwrap()));
    // Wednesday 2026-11-04 12:00 UTC; the day ends on Thursday at 11:00.
    const THURSDAY: i64 = 1_793_876_400_000;
    let start = Instant::now();
    f.host.registry.set_wall_clock(start, 1_793_793_600_000);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let adept = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let hosted = f
        .host
        .create_tier_world(&mut f.store, admin, adept, Some(42));
    f.hub = hosted.unwrap().world.id;
    let (_, dungeon, _) = f
        .host
        .place_dungeon(&mut f.store, admin, f.hub, "lair", None)
        .unwrap();
    let inside = stand(dungeon.spots()[0].1);
    let names = ["Alice", "Bob"];
    let mut readers = Vec::new();
    for (n, name) in (1..).zip(names) {
        let account = f.account(name);
        readers.push(f.join(n, account, 40 + n).0);
        f.moved(n, inside);
    }
    let alice = f.host.members[&SessionId(1)].account;
    // Each 0x148 update a reader was sent, its fields.
    let bars = |reader: &mut OutboxReader| -> Vec<Vec<(u64, Val)>> {
        let updates = drain(reader)
            .into_iter()
            .filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID)
            .flat_map(|m| update_components(&m));
        let bars = updates.filter(|(wire, _)| *wire == protocol::STAR_BAR_COMPONENT);
        bars.map(|(wire, body)| {
            let delta = ComponentView::parse_delta(wire, &body).unwrap();
            let fields = delta.fields(0).into_iter();
            fields
                .map(|num| (num, delta.get(0, num).unwrap()))
                .collect()
        })
        .collect()
    };
    for reader in &mut readers {
        drain(reader);
    }
    let stars = |n: i64| vec![(0, Val::Int(n))];
    for _ in 0..8 {
        quest_ended(&mut f, ChestRole::Lair);
    }
    let gains = [6, 12, 18, 24, 30, 36, 42, 48];
    for reader in &mut readers {
        assert_eq!(bars(reader), gains.map(stars));
    }
    // A room's reaches 50: the bar fills and shows the second tier next.
    quest_ended(&mut f, ChestRole::Room);
    let next = Val::Str("zq_bar_2".into());
    let filled = vec![(0, Val::Int(0)), (5, next.clone()), (6, Val::Int(1))];
    for reader in &mut readers {
        assert_eq!(bars(reader), std::slice::from_ref(&filled));
    }

    f.host.leave(&mut f.store, SessionId(1));
    let (mut to_alice, _) = f.join(4, alice, 44);
    let profile = f.host.own_profile(&mut f.store, SessionId(4)).unwrap();
    let ids = OwnIds {
        entity: 44,
        embedded: Vec::new(),
    };
    let blob = f.host.entry.players().own(&profile, &ids, 7).unwrap();
    let entity = libretrv_entity::EntityView::parse(&blob).unwrap();
    let bar = entity.component(protocol::STAR_BAR_COMPONENT).unwrap();
    let entered = [0, 2, 5, 6].map(|num| bar.get(0, num));
    let key = Val::Str("zq_bar_1".into());
    let wanted = [Val::Int(0), Val::Int(50), next, Val::Int(1)];
    assert_eq!(entered, wanted.map(Some));

    drain(&mut to_alice);
    let thursday = start + Duration::from_millis(100);
    f.host.registry.set_wall_clock(thursday, THURSDAY);
    f.host.think(&mut f.store, thursday);
    let anew = vec![(0, Val::Int(0)), (5, key), (6, Val::Int(0))];
    assert_eq!(bars(&mut to_alice), [anew]);
}

/// A full Star Bar pays its tier in one frame.
#[test]
fn full_star_bar_pays_tier() {
    use crate::world::content::{Catalog, Cost, PlayerBuilder, StoreData};
    use libretrv_content::tables::{Claim, Claims, ItemCatalog, ItemDef, StarBarTiers};
    use libretrv_entity::{Change, ObjectBuilder, UpdateView, Val};
    use libretrv_world::dungeon_runs::{ChestRole, stand};

    const DRAGONITE: &str = "item/crafting/dragondiamond";
    // A tier's claim, paid at once: its cubits and a Diamond Dragonite.
    let tier = |key: &str, points| {
        let mut object = ObjectBuilder::new("claimprefab").unwrap();
        object.set_in(0, 11, Val::Bool(true)).unwrap();
        let claim = Claim {
            kind: "ClaimPrefab".into(),
            points,
            items: vec![(DRAGONITE.into(), 1)],
            object: object.encode(),
            auto: true,
            ..Claim::default()
        };
        (key.to_owned(), claim)
    };
    let claims = [
        tier("zq_bar_1", 500),
        tier("zq_bar_patron_1", 1_500),
        tier("zq_bar_2", 100),
    ];
    let dragonite = ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(DRAGONITE)
    };
    let items = ItemCatalog::from_items(vec![dragonite]);
    let mut content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    let tiers = (1..=5).map(|n| (format!("zq_bar_{n}"), format!("zq_bar_patron_{n}")));
    content.star_bar = StarBarTiers {
        tiers: tiers.collect(),
    };
    content.claims = Claims::from_claims(claims);
    let grounds = AdventureGrounds {
        dungeons: one_room_kits(),
        ..AdventureGrounds::blank()
    };
    let content = Arc::new(content);
    let mut f = Fixture::start_with_grounds(None, synthetic(), None, FIRST_ID, content, grounds);
    let classes = class_page();
    let content = f.host.registry().content();
    let players = PlayerBuilder::synthetic();
    let catalog = Catalog::load(classes, StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog.clone()));
    // Wednesday 2026-11-04 12:00 UTC; the day ends on Thursday at 11:00.
    const THURSDAY: i64 = 1_793_876_400_000;
    let wednesday = 1_793_793_600_000;
    f.host.registry.set_wall_clock(Instant::now(), wednesday);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let adept = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let hosted = f
        .host
        .create_tier_world(&mut f.store, admin, adept, Some(42));
    f.hub = hosted.unwrap().world.id;
    let (_, dungeon, _) = f
        .host
        .place_dungeon(&mut f.store, admin, f.hub, "lair", None)
        .unwrap();
    let inside = stand(dungeon.spots()[0].1);
    let mut readers = Vec::new();
    for (n, name) in (1..).zip(["Alice", "Bob", "Carol"]) {
        let account = f.account(name);
        let paid = serde_json::Value::from(THURSDAY);
        if n == 3 {
            let mut profile = f.store.profile();
            profile
                .set_extras(account, &[("daily_claim", &paid)])
                .unwrap();
        }
        readers.push(f.join(n, account, 40 + n).0);
        f.moved(n, inside);
        let stars = DailySet {
            stars: Some(46),
            ..DailySet::default()
        };
        let set = f.host.set_daily(&mut f.store, admin, account, stars);
        set.unwrap();
    }
    let bob = f.host.members[&SessionId(2)].account;
    let pass = catalog.product("TROVE_PATRON_30").unwrap();
    drop(drain(&mut readers[1]));
    let patron = f
        .host
        .grant_product(&mut f.store, bob, pass, Cost::Admin(admin));
    patron.unwrap();
    // Bob's bar shows the Patron's next reward at once.
    let shown: Vec<_> = (drain(&mut readers[1]).iter())
        .filter(|message| message.type_id == wire::WorldEntityUpdate::TYPE_ID)
        .filter_map(|message| {
            parse(message)
                .component(protocol::STAR_BAR_COMPONENT)?
                .get(0, 5)
        })
        .collect();
    assert_eq!(shown, [Val::Str("zq_bar_patron_1".into())]);
    readers.iter_mut().for_each(|reader| drop(drain(reader)));
    quest_ended(&mut f, ChestRole::Large);

    fn parse(message: &RawMessage) -> UpdateView<'_> {
        UpdateView::parse(message.field(1).unwrap().value.as_bytes().unwrap()).unwrap()
    }
    // A reader's own frames, which must be one, beside the other players' bag updates its world
    // sees: its event, the goods' cubits, then the last update's 0x148 fields and the key and
    // state of each claim it adds.
    let told = |reader: &mut OutboxReader, own: u64| {
        let frames = drain_frames(reader);
        let own = Some(i128::from(own));
        let is_own = |message: &RawMessage| message.field(0).and_then(|f| f.value.as_int()) == own;
        let mut mine = frames.iter().filter(|frame| frame.iter().any(is_own));
        let [event, goods, last] = &mine.next()?[..] else {
            return None;
        };
        assert!(mine.next().is_none(), "one own frame");
        let event = wire::WorldNetEvent::from_raw(event).unwrap().event_name;
        let cubits = parse(goods).component(protocol::STORE_COMPONENT)?.get(0, 1);
        let (last, bar) = (parse(last), protocol::STAR_BAR_COMPONENT);
        let bar = last.component(bar)?;
        let bar: Vec<_> = (bar.fields(0).into_iter())
            .map(|num| (num, bar.get(0, num)))
            .collect();
        let claims = last
            .component(protocol::CLAIMS_COMPONENT)?
            .patch(0, 0)?
            .entries;
        let claims = claims.into_iter().filter_map(|(_, change)| match change {
            Change::Replace(Val::Obj(element)) => match element.get(0, 1)? {
                Val::Obj(claim) => Some((claim.get(0, 10)?.clone(), claim.get(0, 2)?.clone())),
                _ => None,
            },
            _ => None,
        });
        Some((event, cubits, bar, claims.collect::<Vec<_>>()))
    };
    let key = |key: &str| Val::Str(key.into());
    let wanted = [
        (500, "zq_bar_2", 1, "zq_bar_1"),
        (1_500, "zq_bar_patron_2", 1, "zq_bar_patron_1"),
        (100, "zq_bar_3", 2, "zq_bar_2"),
    ];
    for ((reader, own), (cubits, next, fills, paid)) in readers.iter_mut().zip(41..).zip(wanted) {
        let bar = [(0, Val::Int(6)), (5, key(next)), (6, Val::Int(fills))];
        let filled = (
            "GrantStarBarRewards".to_owned(),
            Some(Val::Int(cubits)),
            bar.map(|(num, value)| (num, Some(value))).into(),
            vec![(key(paid), Val::Int(2))],
        );
        assert_eq!(told(reader, own), Some(filled));
    }
}

/// The day's last Star Bar fill pays data/rewards.yaml's credits in place of its tier's claim, in
/// one frame and with no receipt. It pays 50 to a player, 100 to a Patron, twice that in a Double
/// Star Bar week. The bar shows five fills and still names the last tier's claim.
#[test]
fn last_fill_pays_credits() {
    use crate::world::content::{Bonus, Calendar, CalendarData, Catalog, Cost, PlayerBuilder};
    use crate::world::content::{RewardsData, StoreData};
    use libretrv_content::tables::{ItemCatalog, ItemDef, StarBarTiers};
    use libretrv_entity::{UpdateView, Val};
    use libretrv_world::dungeon_runs::{ChestRole, stand};

    // An item, so that the store sells the Patron pass.
    let items = ItemCatalog::from_items(vec![ItemDef::new("item/crafting/dragondiamond")]);
    let mut content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    let tiers = (1..=5).map(|n| (format!("zq_bar_{n}"), format!("zq_bar_patron_{n}")));
    content.star_bar = StarBarTiers {
        tiers: tiers.collect(),
    };
    let grounds = AdventureGrounds {
        dungeons: one_room_kits(),
        ..AdventureGrounds::blank()
    };
    let content = Arc::new(content);
    let mut f = Fixture::start_with_grounds(None, synthetic(), None, FIRST_ID, content, grounds);
    let content = f.host.registry().content();
    let players = PlayerBuilder::synthetic();
    let catalog = Catalog::load(class_page(), StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog.clone()));
    // Wednesday 2026-11-04 12:00 UTC.
    f.host
        .registry
        .set_wall_clock(Instant::now(), 1_793_793_600_000);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let adept = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let hosted = f
        .host
        .create_tier_world(&mut f.store, admin, adept, Some(42));
    f.hub = hosted.unwrap().world.id;
    let (_, dungeon, _) = f
        .host
        .place_dungeon(&mut f.store, admin, f.hub, "lair", None)
        .unwrap();
    let inside = stand(dungeon.spots()[0].1);
    let mut readers = Vec::new();
    let mut accounts = Vec::new();
    for (n, name) in (1..).zip(["Alice", "Bob"]) {
        let account = f.account(name);
        readers.push(f.join(n, account, 40 + n).0);
        f.moved(n, inside);
        accounts.push(account);
    }
    let [alice, bob] = accounts[..] else {
        unreachable!()
    };
    let credits = |f: &mut Fixture, account| f.store.wallets().get(account).unwrap().credits;
    let pass = catalog.product("TROVE_PATRON_30").unwrap();
    let patron = f
        .host
        .grant_product(&mut f.store, bob, pass, Cost::Admin(admin));
    patron.unwrap();
    // Each bar four fills done and 46 stars: a large chest's 10 fill the fifth.
    let last = |f: &mut Fixture, readers: &mut [OutboxReader]| {
        let set = DailySet {
            stars: Some(46),
            fills: Some(4),
            new_day: true,
            ..DailySet::default()
        };
        let before = [alice, bob].map(|account| {
            f.host.set_daily(&mut f.store, admin, account, set).unwrap();
            credits(f, account)
        });
        readers.iter_mut().for_each(|reader| drop(drain(reader)));
        quest_ended(f, ChestRole::Large);
        [credits(f, alice) - before[0], credits(f, bob) - before[1]]
    };
    assert_eq!(RewardsData::builtin().star_bar.last_fill_credits, 50);
    assert_eq!(last(&mut f, &mut readers), [50, 100]);
    // Alice's one frame: the fill's event, her wallet, then the bar's last state.
    let frames = drain_frames(&mut readers[0]);
    let own = Some(41_i128);
    let is_own = |message: &RawMessage| message.field(0).and_then(|f| f.value.as_int()) == own;
    let mut mine = frames.iter().filter(|frame| frame.iter().any(is_own));
    let [event, goods, bar] = &mine.next().unwrap()[..] else {
        panic!("not three messages");
    };
    assert!(mine.next().is_none(), "one own frame");
    fn parse(message: &RawMessage) -> Option<UpdateView<'_>> {
        UpdateView::parse(message.field(1)?.value.as_bytes()?).ok()
    }
    let event = wire::WorldNetEvent::from_raw(event).unwrap().event_name;
    assert_eq!(event, "GrantStarBarRewards");
    let goods = parse(goods).unwrap();
    let wallet = goods.component(protocol::STORE_COMPONENT).unwrap();
    let held = credits(&mut f, alice);
    assert_eq!(wallet.get(0, 2), Some(Val::Int(held)));
    let bar = parse(bar).unwrap();
    assert!(
        bar.component(protocol::CLAIMS_COMPONENT).is_none(),
        "no receipt"
    );
    let bar = bar.component(protocol::STAR_BAR_COMPONENT).unwrap();
    // Its f5 unchanged: the HUD named the install's last tier before the fill and still does.
    let shown = [0, 5, 6].map(|num| bar.get(0, num));
    assert_eq!(shown, [Some(Val::Int(0)), None, Some(Val::Int(5))]);
    let next = f.host.star_bar_shown(SessionId(1)).unwrap().next;
    assert_eq!(next.as_deref(), Some("zq_bar_5"));
    assert!(f.store.claims().list(alice).unwrap().is_empty());

    // A Double Star Bar week doubles the credits.
    let bonuses = [Bonus::DoubleStarBar].into();
    let calendar = Calendar::new(CalendarData::builtin(), false, Vec::new(), bonuses);
    f.host.set_calendar(Arc::new(calendar));
    f.host.think(&mut f.store, Instant::now());
    assert_eq!(last(&mut f, &mut readers), [100, 200]);
}
