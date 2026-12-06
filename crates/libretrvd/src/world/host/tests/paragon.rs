//! Paragon levels' claims and the Primal Paragon Cube through the world host (`paragon`).

use super::*;
use crate::world::content::{Catalog, PlayerBuilder, StoreData};
use libretrv_content::tables::{
    Claim, Claims, ClassGear, GemTiers, ItemCatalog, ItemDef, Lockbox, ParagonRewards, UnlockRule,
    lockbox_rule,
};
use libretrv_entity::{ObjectBuilder, Val};
use libretrv_world::lootbox::{LootboxBook, LootboxData};
use libretrv_world::progress::{PARAGON_XP, ProgressChange};

const TROVIAN: &str = "item/currency/prestige/basic";
const CUBE: &str = "item/lootbox/prestige_prime";
const BASIC: &str = "prestige_levelup_reward_basic";

/// An auto claim of `items`, as the install's level-up claims are.
fn auto_claim(items: Vec<(String, u32)>) -> Claim {
    let mut object = ObjectBuilder::new("claimprefab").unwrap();
    object.set_in(0, 11, Val::Bool(true)).unwrap();
    Claim {
        kind: "ClaimPrefab".into(),
        items,
        object: object.encode(),
        auto: true,
        ..Claim::default()
    }
}

/// Every placeholder class with its Primal Loop and the install's Paragon claims (the primes to
/// 13), the Trovian Loop and the Cube, whose table is the built-in lootboxes.yaml's.
fn content() -> libretrv_world::WorldContent {
    let stem = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let primal = |class: &str| format!("item/currency/prestige/{class}");
    let prime = |class: &str| format!("prestige_levelup_reward_prime_{class}");
    let classes = tables::PLACEHOLDER_CLASS_STEMS;
    let free = UnlockRule {
        kind: lockbox_rule::FREE,
        tiers: (0, 0),
        costs: Vec::new(),
        step: 0,
        patron: 0,
    };
    let cube = ItemDef {
        lockbox: Some(Lockbox {
            rules: vec![free],
            tiers: [
                "lockbox_prestige_prime_common".into(),
                String::new(),
                String::new(),
            ],
        }),
        ..stem(CUBE, "Items")
    };
    let loops = classes.iter().map(|class| stem(&primal(class), "Currency"));
    let items: Vec<ItemDef> = [stem(TROVIAN, "Currency"), cube]
        .into_iter()
        .chain(loops)
        .collect();
    let items = ItemCatalog::from_items(items);
    let book = LootboxBook::load(&items, &GemTiers::default(), LootboxData::builtin());
    let mut content = Arc::unwrap_or_clone(tables::placeholder())
        .with_items(items)
        .with_lootboxes(book);
    let basic = (BASIC.to_owned(), auto_claim(vec![(TROVIAN.into(), 1)]));
    let primes = classes
        .iter()
        .map(|class| (prime(class), auto_claim(vec![(primal(class), 1)])));
    content.claims = Claims::from_claims(std::iter::once(basic).chain(primes));
    let gear = |class: &str| ClassGear {
        paragon: ParagonRewards {
            levels: [2, 3, 5, 7, 11, 13]
                .map(|level| (level, vec![BASIC.to_owned()]))
                .into(),
            every: vec![BASIC.into()],
            prime: vec![prime(class)],
            past_service: Vec::new(),
        },
        ..ClassGear::default()
    };
    content.class_gear = classes
        .iter()
        .map(|class| ((*class).to_owned(), gear(class)))
        .collect();
    content
}

/// The count of `prefab` the player of session 1 holds.
fn count(f: &Fixture, prefab: &str) -> u32 {
    let held = f.host.registry.inventory(SessionId(1)).unwrap();
    let held = held.items().filter(|(.., slot)| slot.item.prefab == prefab);
    held.map(|(.., slot)| slot.count).sum()
}

/// A class levelling from 30 to its next prime Paragon level gets each level's Trovian Loop and
/// the prime's Primal Loop of its class, each level once; a Primal Paragon Cube opened gives one
/// Primal Loop of the active class.
#[test]
fn paragon_levels_pay_their_loops_once_and_a_cube_a_primal_loop() {
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content()));
    let players = PlayerBuilder::synthetic();
    let world = f.host.registry().content();
    let catalog = Catalog::load(class_page(), StoreData::builtin(), world, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let class = f.host.active_class(SessionId(1)).unwrap();
    let key = f
        .host
        .registry()
        .content()
        .classes
        .get(class)
        .unwrap()
        .key
        .clone();
    let primal = format!("item/currency/prestige/{key}");
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let change = |f: &mut Fixture, change| {
        let made = f
            .host
            .change_progress(&mut f.store, admin, "xp.grant", alice, None, change)
            .unwrap();
        made.after.paragon
    };

    // Level 30 is Paragon level 0, which pays nothing; levels 1 and 2 pay two Trovian Loops and
    // the prime 2 its Primal Loop.
    assert_eq!(change(&mut f, ProgressChange::SetLevel(30)), 0);
    assert_eq!((count(&f, TROVIAN), count(&f, &primal)), (0, 0));
    assert_eq!(change(&mut f, ProgressChange::Gain(2 * PARAGON_XP)), 2);
    assert_eq!((count(&f, TROVIAN), count(&f, &primal)), (2, 1));
    // Half a level pays nothing; the prime 3 pays its two loops, levels 1 and 2 not again.
    assert_eq!(change(&mut f, ProgressChange::Gain(PARAGON_XP / 2)), 2);
    assert_eq!(change(&mut f, ProgressChange::Gain(PARAGON_XP / 2)), 3);
    assert_eq!((count(&f, TROVIAN), count(&f, &primal)), (3, 2));

    // The Cube, opened free, gives one Primal Loop of the active class and goes.
    let cube = [libretrv_world::ItemStack::new(CUBE, 1)];
    let granted = f
        .host
        .grant_items(&mut f.store, Actor::server(), "test", alice, &cube, "test");
    granted.unwrap();
    let held = f.host.registry.inventory(SessionId(1)).unwrap();
    let found = held.items().find(|(.., slot)| slot.item.prefab == CUBE);
    let (bag, _, slot) = found.unwrap();
    let (item, bag) = (slot.item.id.0 as i64, bag.index());
    let opened = f
        .host
        .open_box(&mut f.store, SessionId(1), item, bag, lockbox_rule::FREE);
    opened.unwrap();
    assert_eq!((count(&f, CUBE), count(&f, &primal)), (0, 3));
}

/// With the install `TRV_INSTALL` names: the real claims of Paragon levels 1 and 2 give two
/// Trovian Loops (a third from the prime's roll at most), the class's Primal Loop and one Primal
/// Paragon Piñata, which is thrown for its rolls, and no item spent at once stays in the bag; the
/// Cube opens for a Primal Loop.
#[test]
fn the_installs_paragon_claims_pay_loops_and_a_pinata() {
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
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, content);
    let players = PlayerBuilder::synthetic();
    let world = f.host.registry().content();
    let catalog = Catalog::load(class_page(), StoreData::builtin(), world, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let class = f.host.active_class(SessionId(1)).unwrap();
    let key = f
        .host
        .registry()
        .content()
        .classes
        .get(class)
        .unwrap()
        .key
        .clone();
    let primal = format!("item/currency/prestige/{key}");
    let admin = Actor::Admin { uid: 1, pid: 1 };
    for change in [
        ProgressChange::SetLevel(30),
        ProgressChange::Gain(2 * PARAGON_XP),
    ] {
        let made = f
            .host
            .change_progress(&mut f.store, admin, "xp.grant", alice, None, change);
        made.unwrap();
    }
    assert!(
        (2..=3).contains(&count(&f, TROVIAN)),
        "{}",
        count(&f, TROVIAN)
    );
    assert_eq!(count(&f, &primal), 1);
    assert_eq!(count(&f, "item/pinata_prestige"), 1);
    // The piñata is thrown for its rolls (lootboxes.yaml `prestigepinata`).
    let world = f.host.registry().content();
    let thrown = libretrv_world::lootbox::thrown_pinatas(world, "item/pinata_prestige");
    assert_eq!(thrown, Some(true));
    let spent = [
        "item/consumable/prestige_basic_level",
        "item/consumable/prestige_prime_level",
    ];
    assert_eq!(spent.map(|item| count(&f, item)), [0, 0]);
    let cube = [libretrv_world::ItemStack::new(CUBE, 1)];
    let granted = f
        .host
        .grant_items(&mut f.store, Actor::server(), "test", alice, &cube, "test");
    granted.unwrap();
    let held = f.host.registry.inventory(SessionId(1)).unwrap();
    let found = held.items().find(|(.., slot)| slot.item.prefab == CUBE);
    let (bag, _, slot) = found.unwrap();
    let (item, bag) = (slot.item.id.0 as i64, bag.index());
    let opened = f
        .host
        .open_box(&mut f.store, SessionId(1), item, bag, lockbox_rule::FREE);
    opened.unwrap();
    assert_eq!(count(&f, &primal), 2);
}
