//! The official new-account start (`libretrv_world::new_start`): what a fresh account starts with,
//! and what an account that held something before keeps.

use libretrv_world::inventory::ContainerKind::{Adventure, Build, Currency, Discovery, Geode};
use libretrv_world::new_start;

use super::*;

/// A fresh account goes on the new-account start at its first join: its marker written, 45-slot
/// bags and the start's items. An account that held something before (here a class) keeps the
/// older start.
#[test]
fn a_fresh_account_starts_as_the_official_new_account() {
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

/// A new account's bag expansion grows its bag and geode bag by a row of 5, told in the purchase's
/// own update and kept for its next join; an account of the older start, whose bags hold 150, is
/// refused it as owned.
#[test]
fn an_expansion_grows_a_new_accounts_bags_by_a_row() {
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
/// start goes without trvd's stand-ins for what the tutorial gives, the starter mount among
/// them, until play gives it; an account of the older start keeps owning it.
#[test]
fn an_account_that_begins_in_the_tutorial_goes_without_the_stand_ins() {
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
fn a_new_accounts_first_claim_raises_its_starter_build() {
    use libretrv_world::cornerstone_file::{CornerstoneFile, Fixture as LotFixture, LotCell};

    let mut f = garden_fixture(seeds(&[]), &Default::default(), [96, 64]);
    // A colour block on the lot's floor and the station beside it, in the lot's frame: the floor
    // at y 50 is the plot's 41.
    let file = CornerstoneFile {
        cells: vec![LotCell {
            cell: [4, 50, 4],
            kind: 24,
            data: 0x80_8080,
        }],
        fixtures: vec![LotFixture {
            path: STATION.to_owned(),
            cell: [8, 50, 8],
            turn: 0,
            item: None,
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
fn the_free_ball_bundt_deal_gives_its_mount_once() {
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
