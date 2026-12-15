//! Welcome Back with the install's thread, lapse effect and companion.

use super::*;
use crate::world::content::{Catalog, PlayerBuilder, StoreData};

const DAY_MS: i64 = 86_400_000;
const PREREQ: &str = "hidden_welcome_back_prereq";
const DUNGEONS: &str = "welcome_back_dungeons";
const COMPANION: &str = "npc/welcome_back_npc";

/// Whether `messages` spawn the companion.
fn spawns_companion(messages: &[RawMessage]) -> bool {
    let spawns = messages.iter();
    let spawns = spawns.filter(|m| m.type_id == wire::WorldSpawnEntity::TYPE_ID);
    let mut paths = spawns.filter_map(|m| m.field(2)?.value.as_bytes());
    paths.any(|path| String::from_utf8_lossy(path).contains(COMPANION))
}

/// With the install `TRV_INSTALL` names: Alice, last in a world 31 days ago, is put on the lapse
/// effect as her client loads the hub; within its 0.15 s she holds the thread again, its nameless
/// first step completed and its Patron pass claimed, Complete Dungeons held and tracked, and her
/// companion stands, shown to her alone (not to Bob, there before, nor Carol, who comes after).
/// Bob, back after a day, still holds the first step and has no companion.
#[test]
fn a_player_back_after_a_month_gets_welcome_back_and_its_companion() {
    let Some(root) = std::env::var_os("TRV_INSTALL") else {
        eprintln!("TRV_INSTALL is not set: skipped");
        return;
    };
    let root = std::path::PathBuf::from(root);
    if !root.join("manifest.txt").is_file() {
        eprintln!("no TRV install at {}: skipped", root.display());
        return;
    }
    let content = tables::from_install(&root).expect("the content loads");
    let entry = Arc::new(HubEntry::synthetic(None).unwrap());
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, content);
    let (world, players) = (f.host.registry().content(), PlayerBuilder::synthetic());
    let catalog = Catalog::load(class_page(), StoreData::builtin(), world, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
    let now = f.host.registry.wall_ms(Instant::now());
    for (account, days) in [(alice, 31), (bob, 1)] {
        let seen = serde_json::json!({ "seen": now - days * DAY_MS });
        let extras = [("welcome_back", &seen)];
        f.store.profile().set_extras(account, &extras).unwrap();
    }
    let (mut to_bob, _) = f.join(2, bob, 42);
    let (mut to_alice, _) = f.join(1, alice, 41);
    let start = Instant::now();
    for tick in 1..=10 {
        f.host
            .think(&mut f.store, start + Duration::from_millis(40 * tick));
    }
    let record = |f: &Fixture, session| {
        let member = f.host.members.get(&SessionId(session)).unwrap();
        member
            .quests
            .as_ref()
            .map(|ledger| ledger.record().clone())
            .unwrap()
    };
    let back = record(&f, 1);
    assert!(back.reached(PREREQ), "{:?}", back.held);
    assert!(back.get(DUNGEONS).is_some_and(|held| !held.done));
    assert_eq!(back.tracked, DUNGEONS);
    let claims = f.store.claims().list(alice).unwrap();
    let pass = Some("welcome_back_patron_7");
    assert!(
        claims.iter().any(|row| row.template.as_deref() == pass),
        "{claims:?}"
    );
    let stayed = record(&f, 2);
    assert!(stayed.get(PREREQ).is_some_and(|held| !held.done));
    assert!(!stayed.reached(PREREQ) && stayed.get(DUNGEONS).is_none());

    assert_eq!(
        f.host.registry.companion_of(SessionId(1)).as_deref(),
        Some(COMPANION)
    );
    assert_eq!(f.host.registry.companion_of(SessionId(2)), None);
    assert!(spawns_companion(&drain(&mut to_alice)));
    assert!(!spawns_companion(&drain(&mut to_bob)));
    let (mut to_carol, direct) = f.join(3, carol, 43);
    assert!(!spawns_companion(&direct) && !spawns_companion(&drain(&mut to_carol)));
}

/// Alice, last in a world 31 days ago, joins and leaves on the loading screen: her return stays
/// due at her next join, and once her client loads it is spent.
#[test]
fn a_return_left_before_its_load_is_still_due_at_the_next_join() {
    let mut f =
        Fixture::start_with_content(None, synthetic(), None, FIRST_ID, tables::placeholder());
    let alice = f.account("Alice");
    let now = f.host.registry.wall_ms(Instant::now());
    let seen = serde_json::json!({ "seen": now - 31 * DAY_MS });
    let extras = [("welcome_back", &seen)];
    f.store.profile().set_extras(alice, &extras).unwrap();
    let due = |f: &Fixture, session| f.host.members[&SessionId(session)].welcome_due;
    let stored = |f: &mut Fixture| {
        let profile = f.store.profile().load(alice).unwrap();
        let extra = profile.meta.and_then(|row| row.value.extra).unwrap();
        extra["welcome_back"]["due"].as_bool()
    };

    f.join_unloaded(1, alice, 41, Seat::Client);
    assert!(due(&f, 1));
    f.host.leave(&mut f.store, SessionId(1));
    assert_eq!(stored(&mut f), Some(true));
    f.join_unloaded(2, alice, 42, Seat::Client);
    assert!(
        due(&f, 2),
        "still due after a join left on the loading screen"
    );
    f.host.client_loaded(&mut f.store, SessionId(2));
    assert!(!due(&f, 2));
    assert_eq!(stored(&mut f), Some(false));
    f.host.leave(&mut f.store, SessionId(2));
    f.join_unloaded(3, alice, 43, Seat::Client);
    assert!(!due(&f, 3), "welcomed once");
}

/// A Cranny crate whose pool lists two collectables gives one Alice lacks at each use, then,
/// both owned, stays in her bag and its use is cancelled.
#[test]
fn a_cranny_crate_opens_once_per_collectable_lacked_then_stays() {
    use crate::world::content::{PlayerBuilder, SYNTHETIC_MARK};
    use libretrv_content::tables::{ItemCatalog, ItemDef, collection_type::MEMENTO};

    let crate_item = format!("item/unlocker/{SYNTHETIC_MARK}_cranny_crate");
    let pool: Vec<(i64, String)> = (1..=2)
        .map(|n| {
            (
                MEMENTO,
                format!("item/unlocker/{SYNTHETIC_MARK}_memento_{n}"),
            )
        })
        .collect();
    let def = ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(&crate_item)
    };
    let mut content =
        Arc::unwrap_or_clone(tables::placeholder()).with_items(ItemCatalog::from_items(vec![def]));
    content
        .welcome_crates
        .insert(crate_item.clone(), pool.clone());
    let keys = pool.iter().map(|(_, key)| key.clone()).collect();
    let players = PlayerBuilder::synthetic().with_owned_only(MEMENTO, keys);
    let entry = Arc::new(HubEntry::synthetic_with(players, None).unwrap());
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, Arc::new(content));
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let stack = [libretrv_world::ItemStack::new(&crate_item, 3)];
    (f.host)
        .grant_items(&mut f.store, Actor::server(), "test", alice, &stack, "test")
        .unwrap();
    drain(&mut to_alice);
    let held = |f: &Fixture| {
        let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
        let found = inventory
            .items()
            .find(|(.., slot)| slot.item.prefab == crate_item);
        found.map(|(.., slot)| (slot.item.id.0 as i64, slot.count))
    };
    let owned = |f: &Fixture| {
        let collected = &f.host.members[&SessionId(1)].collected;
        pool.iter()
            .filter(|(kind, key)| collected.holds(*kind, key))
            .count()
    };

    for (counter, left) in [(7, 2), (8, 1)] {
        let (item, _) = held(&f).unwrap();
        f.host.use_box(&mut f.store, SessionId(1), item, counter);
        assert_eq!(held(&f).map(|(_, count)| count), Some(left));
        assert_eq!(owned(&f), usize::try_from(3 - left).unwrap());
        drain(&mut to_alice);
    }
    let (item, _) = held(&f).unwrap();
    f.host.use_box(&mut f.store, SessionId(1), item, 9);
    assert_eq!(drain(&mut to_alice), [protocol::cancel_interaction(41, 9)]);
    assert_eq!(held(&f).map(|(_, count)| count), Some(1), "the crate stays");
}
