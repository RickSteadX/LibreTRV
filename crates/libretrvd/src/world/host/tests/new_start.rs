//! The official new-account start (`libretrv_world::new_start`): what a fresh account starts with,
//! and what an account that held something before keeps.

use libretrv_world::inventory::ContainerKind::{Adventure, Build, Currency, Discovery, Geode};
use libretrv_world::new_start;

use super::*;

/// A fresh account goes on the new-account start at its first join: its marker written, 45-slot
/// bags and the start's items. An account that held something before (here a class) keeps the
/// older start.
#[test]
fn fresh_account_matches_official() {
    let mut f = Fixture::new().on_new_start();
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    let start = new_start::start_of(&mut f.store, alice).unwrap();
    assert_eq!(start.as_deref(), Some("103-473"));
    let held = f.host.registry().inventory(SessionId(1)).unwrap();
    let size = |kind| held.container(kind).unwrap().len();
    assert_eq!([Adventure, Geode, Build].map(size), [45, 45, 45]);
    let at = |kind, slot| {
        let slot = held.container(kind).unwrap().get(slot)?;
        Some((slot.item.prefab.as_str(), slot.count))
    };
    assert_eq!(at(Build, 0), Some(("placeable/block/primal/grey", 900)));
    assert_eq!(at(Currency, 0), Some(("item/crafting/flux", 10)));
    assert_eq!(at(Discovery, 3), Some(("abilities/discovery/ncharge", 1)));

    let bob = f.account("Bob");
    f.store.profile().grant_class_local(bob, "knight").unwrap();
    f.join(2, bob, 42);
    assert!(!new_start::is_new_start(&mut f.store, bob).unwrap());
    let held = f.host.registry().inventory(SessionId(2)).unwrap();
    let size = |kind| held.container(kind).unwrap().len();
    assert_eq!([Adventure, Geode, Build].map(size), [150, 150, 55]);
}

/// A new account's bag expansion grows its bag and geode bag by a row of 5. It is told in the
/// purchase's own update and kept for its next join. An account of the older start, whose bags
/// hold 150, is refused it as owned.
#[test]
fn expansion_adds_bag_row() {
    use crate::world::content::{Catalog, Cost, PlayerBuilder, PurchaseRefusal, StoreData};
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    use libretrv_entity::ComponentView;
    use libretrv_store::Currency;

    // An item, so that the catalogue sells data/store.yaml's rows beside the class page.
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let content = content.with_items(ItemCatalog::from_items(vec![ItemDef::new("item/zq_ore")]));
    let content = Arc::new(content);
    let f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, content);
    let mut f = f.on_new_start();
    let players = PlayerBuilder::synthetic();
    let content = f.host.registry().content();
    let catalog = Catalog::load(class_page(), StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog.clone()));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let admin = Actor::Admin { uid: 1, pid: 1 };
    for account in [alice, bob] {
        let granted = f
            .store
            .wallets()
            .grant(admin, account, Currency::Credits, 500);
        granted.unwrap();
    }
    f.store.profile().grant_class_local(bob, "knight").unwrap();
    f.join(1, alice, 41);
    f.join(2, bob, 42);
    let expansion = catalog.resolve(b"INVENTORY_EXPANSION", &catalog.deals().view(None, 0));
    let expansion = expansion.unwrap();
    let (currency, paid) = expansion.cost(b"TWC").unwrap();

    let cost = Cost::Paid(SessionId(1), currency, paid);
    let given = f.host.grant_product(&mut f.store, alice, expansion, cost);
    let update = given.unwrap().update.unwrap();
    let grown: Vec<(u64, u64)> = update_components(&update)
        .iter()
        .filter(|(wire, _)| [0x196, 0x368].contains(wire))
        .map(|(wire, body)| {
            let delta = ComponentView::parse_delta(*wire, body).unwrap();
            (*wire, delta.patch(0, 0).unwrap().count)
        })
        .collect();
    assert_eq!(grown, [(0x196, 50), (0x368, 50)]);
    f.host.leave(&mut f.store, SessionId(1));
    f.join(3, alice, 43);
    let held = f.host.registry().inventory(SessionId(3)).unwrap();
    let size = |kind| held.container(kind).unwrap().len();
    assert_eq!([Adventure, Geode].map(size), [50, 50]);

    let cost = Cost::Paid(SessionId(2), currency, paid);
    let refused = f.host.grant_product(&mut f.store, bob, expansion, cost);
    assert_eq!(refused.err(), Some(PurchaseRefusal::AlreadyOwn));
}

/// While new accounts begin in the tutorial (`world.tutorial`), an account on the new-account
/// start goes without trvd's stand-ins for what the tutorial gives. It lacks each, the
/// starter mount among them, until play gives it. An account of the older start keeps owning
/// it.
#[test]
fn tutorial_start_skips_stand_ins() {
    use crate::world::content::{COLLECTION_KINDS, DEFAULT_MOUNT, Equippable, PlayerBuilder};

    const MOUNT: i64 = 2;
    // A builder whose one collectable is the starter mount, so that the stand-in resolves.
    let collections = (COLLECTION_KINDS.iter())
        .map(|kind| {
            let path = DEFAULT_MOUNT.to_owned();
            let mount = Equippable {
                path,
                slot_type: Some(kind.slot_type),
            };
            (kind.kind == MOUNT).then_some(mount).into_iter().collect()
        })
        .collect();
    let players = PlayerBuilder::synthetic().with_collections(collections);
    let players = players.with_unlocks(&libretrv_content::tables::Unlocks::default());
    let entry = Arc::new(HubEntry::synthetic_with(players.clone(), None).unwrap());
    let mut f = Fixture::with_hub_entry(entry, None, FIRST_ID).on_start(true);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.store.profile().grant_class_local(bob, "knight").unwrap();
    f.join(1, alice, 41);
    f.join(2, bob, 42);
    let owns_mount = |f: &mut Fixture, session| {
        let profile = f
            .host
            .player_profile(&mut f.store, SessionId(session))
            .unwrap();
        players.owns(&profile, MOUNT, DEFAULT_MOUNT)
    };
    assert!(!owns_mount(&mut f, 1));
    assert!(owns_mount(&mut f, 2));

    // The tutorial's claim gives it, as a row of its own.
    let horse = [(MOUNT, DEFAULT_MOUNT.to_owned())];
    f.collect(alice, &horse);
    f.host.leave(&mut f.store, SessionId(1));
    f.join(3, alice, 43);
    assert!(owns_mount(&mut f, 3));
}

/// With a starter build (`world.starter_cornerstone`), a new account's slot 0 holds it from its
/// start, and its first claim raises its cells and its fixtures in the lot; an account of the
/// older start has none.
#[test]
fn first_claim_raises_starter_build() {
    use libretrv_world::cornerstone_file::{CornerstoneFile, Fixture as LotFixture, LotCell};

    let mut f = garden_fixture(seeds(&[]), &Default::default(), [96, 64]);
    // A colour block on the lot's floor, turned a quarter, and the station beside it, in the lot's
    // frame: the floor at y 50 is the plot's 41.
    let file = CornerstoneFile {
        cells: vec![LotCell {
            cell: [4, 50, 4],
            kind: 24,
            data: 0x0880_8080,
        }],
        fixtures: vec![LotFixture {
            path: STATION.to_owned(),
            cell: [8, 50, 8],
            turn: 0,
            item: None,
            tilt: 0,
        }],
        ..CornerstoneFile::default()
    };
    let build = file.build(f.host.registry().content()).unwrap();
    let mut start = new_start::NewStart::builtin().clone();
    start.cornerstone = Some(build);
    f = f.on(start);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.store.profile().grant_class_local(bob, "knight").unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.join(2, bob, 42);
    assert!(f.store.cornerstones().latest(bob, 0).unwrap().is_none());

    let plot = f.host.registry().instance(f.hub).unwrap().plots().next();
    let plot = plot.unwrap().id;
    drain(&mut to_alice);
    changes(&mut f, 1);
    f.host.claim_plot(&mut f.store, SessionId(1), plot).unwrap();
    f.host
        .think(&mut f.store, Instant::now() + Duration::from_secs(30));
    let raised = changes(&mut f, 1);
    assert!(raised.contains(&([100, 41, 68], (24, None))), "{raised:?}");
    let instance = f.host.registry().instance(f.hub).unwrap();
    let cell = instance.cell_at(BlockPos::new(100, 41, 68), false);
    assert_eq!(cell.unwrap().data, 0x0880_8080);
    let (spawns, _) = objects_in(&drain(&mut to_alice));
    let shown: Vec<_> = spawns
        .iter()
        .map(|spawn| spawn.asset_path.as_deref())
        .collect();
    assert_eq!(shown, [Some(STATION)]);
}

/// The Deals tab's free Ball Bundt: bought at 0, its mount is the account's; bought once, it
/// leaves the account's list for good.
#[test]
fn bundt_deal_mount_once() {
    use crate::world::content::{
        COLLECTION_KINDS, Catalog, Equippable, PlayerBuilder, PurchaseRefusal, StoreData,
    };
    use crate::world::shop::Bought;
    use libretrv_content::tables::{ItemCatalog, ItemDef};

    const MOUNT: i64 = 2;
    const BUNDT: &str = "collections/mount/ball_bundt";
    // A builder whose one collectable is the mount, and an item, so that the catalogue sells
    // data/store.yaml's rows.
    let collections = (COLLECTION_KINDS.iter())
        .map(|kind| {
            let path = BUNDT.to_owned();
            let mount = Equippable {
                path,
                slot_type: Some(kind.slot_type),
            };
            (kind.kind == MOUNT).then_some(mount).into_iter().collect()
        })
        .collect();
    let players = PlayerBuilder::synthetic().with_collections(collections);
    let players = players.with_unlocks(&libretrv_content::tables::Unlocks::default());
    let entry = Arc::new(HubEntry::synthetic_with(players.clone(), None).unwrap());
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let content = content.with_items(ItemCatalog::from_items(vec![ItemDef::new("item/zq_ore")]));
    let f = Fixture::start_with_content(None, entry, None, FIRST_ID, Arc::new(content));
    let mut f = f.on_new_start();
    let content = f.host.registry().content();
    let catalog = Catalog::load(class_page(), StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let alice = f.account("Alice");
    f.join(1, alice, 41);

    let deal = (&b"DEAL_MOUNT_BALL_BUNDT"[..], &b"TWC"[..]);
    let (tab, bought) = f
        .host
        .buy(&mut f.store, SessionId(1), deal, Instant::now())
        .unwrap();
    assert_eq!(tab, "DAILY_DEALS");
    assert!(matches!(bought, Bought::Paid { paid: 0, .. }));
    let profile = f.host.player_profile(&mut f.store, SessionId(1)).unwrap();
    assert!(players.owns(&profile, MOUNT, BUNDT));
    let again = f.host.buy(&mut f.store, SessionId(1), deal, Instant::now());
    assert_eq!(again.err(), Some(PurchaseRefusal::ProductNotFound));
}

/// The golden thread's first two tutorial steps.
const PICK: &str = "golden_thread_adventureworld_select_starter_class";
const NEXT: &str = "golden_thread_adventureworld_interact_qubesly";

/// A host whose classes are owned (the knight the starter class, as trvd's) and whose new accounts
/// begin in the tutorial, its content's golden thread the tutorial's first two steps, its `hub`
/// a tutorial world; and its hub.
fn tutorial_host() -> (Fixture, WorldId) {
    use libretrv_content::tables::{Activities, Activity, Objective};

    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    let mut book = Activities::default();
    for (id, kind) in [(PICK, "starterclass"), (NEXT, "interacted")] {
        let objective = Objective {
            kind: kind.into(),
            count: 1,
            ..Objective::default()
        };
        let step = Activity {
            id: id.into(),
            category: 1,
            objective,
            ..Activity::default()
        };
        book.by_id.insert(id.to_owned(), step);
    }
    let order = [PICK, NEXT].map(str::to_owned).to_vec();
    book.threads.insert("golden_thread".into(), order);
    content.activities = Arc::new(book);
    let entry = Arc::new(HubEntry::synthetic(Some(0)).unwrap());
    let f = Fixture::start_with_content(None, entry, Some(0), FIRST_ID, Arc::new(content));
    let mut f = f.on_start(true);
    let tutorial = f
        .host
        .serve_tutorial_world(&mut f.store, 1_795_000_000, 7, false);
    let hub = std::mem::replace(&mut f.hub, tutorial.unwrap().world.id);
    (f, hub)
}

/// A new account that begins in the tutorial enters its tutorial world owning no class. Its
/// starter is shown at level 0 with 0x14 f3 true, and it holds the golden thread's starter-class
/// step. The picker's batch gives it the class it picked, made active, f3 false, and completes the
/// step.
#[test]
fn tutorial_picks_starter_class() {
    use super::starter::StarterRefusal;
    use libretrv_entity::{EntityView, Val};

    let (mut f, _) = tutorial_host();
    let alice = f.account("Alice");
    let session = SessionId(1);
    let (mut to_alice, _) = f.join(1, alice, 41);
    let shown = f.host.player_profile(&mut f.store, session).unwrap();
    assert!(shown.starter_pending && shown.owned_classes.is_empty());
    assert_eq!(shown.active_class, 0, "the knight shown");
    let progress = |f: &mut Fixture| {
        let profile = f.host.own_profile(&mut f.store, session).unwrap();
        let ids = f.host.own_ids(EntityId(41));
        let body = f.host.entry.players().own(&profile, &ids, alice.0).unwrap();
        let entity = EntityView::parse(&body).unwrap();
        let class = entity.component(0x14).unwrap();
        (class.field(3), class.field(2))
    };
    assert_eq!(progress(&mut f), (Some(Val::Bool(true)), Some(Val::Int(0))));
    let tracked = |f: &Fixture| {
        let member = f.host.members.get(&session).unwrap();
        member.quests.as_ref().unwrap().record().tracked.clone()
    };
    assert_eq!(tracked(&f), PICK);
    drain(&mut to_alice);

    // The batch of 00:27.449: the pick, its class switch, the picker's close.
    let product = "PLAYERCLASS_candybarbarian";
    f.host
        .unlock_starter_class(&mut f.store, session, product)
        .unwrap();
    // No class update before the switch's: the knight shown is never told owned.
    let told = drain(&mut to_alice);
    assert!(deltas(&told, 41, 0x14).is_empty());
    f.host.switch_class(&mut f.store, session, 5).unwrap();
    f.host.starter_class_selected(&mut f.store, session);
    f.host.follow_adventures(&mut f.store);
    let owned = f.store.profile().owned_classes(alice).unwrap();
    assert_eq!(owned, ["candybarbarian"]);
    assert_eq!(
        progress(&mut f),
        (Some(Val::Bool(false)), Some(Val::Int(5)))
    );
    assert_eq!(tracked(&f), NEXT, "the starter-class step completed");
    let again = f
        .host
        .unlock_starter_class(&mut f.store, session, "PLAYERCLASS_KNIGHT");
    assert_eq!(again, Err(StarterRefusal::Picked));
}

/// The picked class comes with its featured loadout, the class file's starter weapon at its
/// weapon slot, class x 6 + 3, and nothing in its other slots. A new account that left the
/// tutorial before its pick is given the configured starter, the knight, with its weapon at its
/// next join elsewhere.
#[test]
fn starter_class_gets_weapon() {
    use libretrv_world::inventory::ContainerKind::Class;

    let (mut f, hub) = tutorial_host();
    let alice = f.account("Alice");
    let session = SessionId(1);
    f.join(1, alice, 41);
    let worn = |f: &Fixture, session| {
        let held = f.host.registry().inventory(SessionId(session)).unwrap();
        let class = held.container(Class).unwrap();
        let worn: Vec<(usize, String)> = (0..class.len())
            .filter_map(|at| Some((at, class.get(at)?.item.prefab.clone())))
            .collect();
        worn
    };
    assert_eq!(worn(&f, 1), [], "nothing before the pick");
    let product = "PLAYERCLASS_CANDYBARBARIAN";
    f.host
        .unlock_starter_class(&mut f.store, session, product)
        .unwrap();
    let weapon = "equipment/zqsynthetic/starterweapon_candybarbarian";
    assert_eq!(worn(&f, 1), [(33, weapon.to_owned())]);

    // Bob leaves the tutorial before his pick: the hub gives him the knight and its weapon.
    f.hub = hub;
    let bob = f.account("Bob");
    let marker = serde_json::json!("103-473");
    let extras = [(new_start::START_KEY, &marker)];
    f.store.profile().set_extras(bob, &extras).unwrap();
    f.join(2, bob, 42);
    assert_eq!(f.store.profile().owned_classes(bob).unwrap(), ["knight"]);
    let weapon = "equipment/zqsynthetic/starterweapon_knight";
    assert_eq!(worn(&f, 2), [(3, weapon.to_owned())]);
}
