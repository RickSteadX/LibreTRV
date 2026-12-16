//! Fishing on the install's own content: a cast of the Basic Fishing Pole into water floats its
//! bobber. The pole's projectile, its impact explosion and the bobber the explosion asks for must
//! all be among the prefabs the world loads, as no class ability reaches them. The Nautical
//! Assembler's canned-fish donation gives a Mark of the Angler.

use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_store::Store;
use libretrv_world::fishing::FishInput;
use libretrv_world::mobs::TICK;
use libretrv_world::{Block, BlockPos, Position, Rotation, SessionId, WorldContent, WorldEvent};

use crate::common::*;

const POLE: &str = "collections/fishing/basic_pole";

#[test]
fn a_cast_of_the_basic_pole_into_water_floats_its_bobber_on_the_installs_content() {
    let Some(root) = install_root() else {
        return;
    };
    let install = libretrv_content::Install::open(root).expect("the install opens");
    let content = Arc::new(WorldContent::from_install(&install, "en").expect("the content"));
    let pole = content
        .fishing
        .pole(POLE)
        .expect("the Basic Fishing Pole")
        .clone();
    let factory = Box::new(flat_worlds(&content.blocks));
    let store = Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), factory);
    let alice = t.account("Alice");
    t.join(1, alice);
    t.registry.client_loaded(SessionId(1)).unwrap();
    // A pond in the ground's top layer ahead of Alice, east of the protected plaza.
    let water = content.blocks.palette_block(19, 0, 0).expect("water");
    for x in 27..36 {
        for z in -3..=3 {
            let pos = BlockPos::new(x, SURFACE, z);
            t.edit(1, pos, Block::Palette(water)).unwrap();
        }
    }
    let stand = Position::new(25.5, (SURFACE + 1) as f32, 0.5);
    let moved = t
        .registry
        .move_player(SessionId(1), stand, Rotation::default(), [0.0; 3]);
    moved.unwrap();

    let mut now = Instant::now();
    let begin = FishInput::Begin {
        item: 1,
        counter: 7,
        pole: POLE.into(),
        owned: vec![POLE.into()],
        bite: 1.0,
    };
    let mut told = Vec::new();
    for input in [
        begin,
        FishInput::Casting(true),
        FishInput::Aim([1.0, -1.0, 0.0]),
    ] {
        told.extend(t.registry.fish(SessionId(1), input, now));
    }
    let until = now + Duration::from_secs(2);
    while now < until {
        now += TICK;
        told.extend(t.registry.tick(now));
    }
    let told = to(&told, 1);
    assert!(
        !told
            .iter()
            .any(|event| matches!(event, WorldEvent::FishingCancelled { .. })),
        "the cast was reset: {told:?}"
    );
    let lure = told.iter().find_map(|event| match event {
        WorldEvent::LureSpawned { lure, .. } => Some(*lure),
        _ => None,
    });
    let lure = lure.expect("SpawnedLure: a bobber floats");
    let born: Vec<(libretrv_world::EntityId, &str)> = (told.iter())
        .filter_map(|event| match event {
            WorldEvent::AbilityEntitySpawned(view) => Some((view.entity, view.prefab.as_str())),
            _ => None,
        })
        .collect();
    let prefabs: Vec<&str> = born.iter().map(|&(_, prefab)| prefab).collect();
    let chain = [&pole.projectile, &pole.explosion, &pole.bobber].map(String::as_str);
    assert_eq!(prefabs, chain, "the cast's three spawns");
    assert_eq!(born[2].0, lure, "SpawnedLure names the bobber");
}

/// The install's Basic Canned Fish donation (FACT: its use's drop names the tag
/// `item_consumable_donation_auto_fishing_progression_coin`) gives one Mark of the Angler
/// (data/loot_tags.yaml, WIKI), the donation taken; the lures donation, whose tag no source fills,
/// is refused and kept.
#[test]
fn a_canned_fish_donation_gives_a_mark_of_the_angler() {
    use libretrv_world::ItemStack;

    const COINS: &str = "item/consumable/donation/fishing_progression_coin_donation";
    const LURES: &str = "item/consumable/donation/fishing_bait";
    const MARK: &str = "item/currency/progression/fishing_coin";
    let Some(root) = install_root() else {
        return;
    };
    let install = libretrv_content::Install::open(root).expect("the install opens");
    let content = Arc::new(WorldContent::from_install(&install, "en").expect("the content"));
    let factory = Box::new(flat_worlds(&content.blocks));
    let store = Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), factory);
    let alice = t.account("Alice");
    t.join(1, alice);
    let stacks = [ItemStack::new(COINS, 1), ItemStack::new(LURES, 1)];
    t.registry
        .grant_items(&mut t.store, alice, &stacks, &[])
        .unwrap();
    let held = |t: &Harness, prefab: &str| {
        let inventory = t.registry.inventory(SessionId(1)).unwrap();
        let mut slots = inventory
            .items()
            .filter(|(_, _, slot)| slot.item.prefab == prefab);
        slots
            .next()
            .map(|(_, _, slot)| (slot.item.id.0, slot.count))
    };
    let (coins, _) = held(&t, COINS).expect("the donation");
    let (lures, _) = held(&t, LURES).expect("the lures donation");
    let now = Instant::now();
    let used = t.registry.use_ring_box(SessionId(1), coins as i64, 7, now);
    used.expect("the donation's use");
    assert_eq!(held(&t, COINS), None);
    assert_eq!(held(&t, MARK).map(|(_, count)| count), Some(1));
    assert!(
        t.registry
            .use_ring_box(SessionId(1), lures as i64, 7, now)
            .is_err()
    );
    assert_eq!(held(&t, LURES).map(|(_, count)| count), Some(1));
}

/// The install's Master Angler's Fishing Net throws on the engine as a 0x72 (one taken from its
/// stack, s1 f9): with the Lure on, its explosion in a pond lands 5 fish, each a catch that spends a
/// use of the bait; without a bait its throw is refused ([`libretrv_world::nets`]).
#[test]
fn a_net_thrown_with_a_lure_on_lands_5_fish_and_without_one_is_refused() {
    use libretrv_content::tables::UseKind;
    use libretrv_world::ItemStack;
    use libretrv_world::abilities::AbilityInput;
    use libretrv_world::ability_entities::ShotHit;
    use libretrv_world::nets::NetRefusal;

    const NET: &str = "item/fishing/nets/all_liquids_all_pools/net";
    const LURE: &str = "item/fishing/lure";
    let Some(root) = install_root() else {
        return;
    };
    let install = libretrv_content::Install::open(root).expect("the install opens");
    let content = Arc::new(WorldContent::from_install(&install, "en").expect("the content"));
    let thrower = content.abilities.get(NET).map(|net| &net.kind);
    let Some(UseKind::Thrower(throw)) = thrower else {
        panic!("the net throws as a 0x72: {thrower:?}");
    };
    assert!(throw.consumes, "a throw takes one net");
    assert!(
        content.abilities.engine_ready(NET),
        "the engine runs the net's throw"
    );
    let factory = Box::new(flat_worlds(&content.blocks));
    let store = Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), factory);
    let alice = t.account("Alice");
    t.join(1, alice);
    t.registry.client_loaded(SessionId(1)).unwrap();
    let water = content.blocks.palette_block(19, 0, 0).expect("water");
    for x in 27..36 {
        for z in -3..=3 {
            t.edit(1, BlockPos::new(x, SURFACE, z), Block::Palette(water))
                .unwrap();
        }
    }
    let stand = Position::new(25.5, (SURFACE + 1) as f32, 0.5);
    let moved = t
        .registry
        .move_player(SessionId(1), stand, Rotation::default(), [0.0; 3]);
    moved.unwrap();
    let stacks = [ItemStack::new(NET, 2), ItemStack::new(LURE, 1)];
    t.registry
        .grant_items(&mut t.store, alice, &stacks, &[])
        .unwrap();
    let held = |t: &Harness, prefab: &str| {
        let inventory = t.registry.inventory(SessionId(1)).unwrap();
        let mut slots = inventory
            .items()
            .filter(|(.., slot)| slot.item.prefab == prefab);
        slots.next().map(|(.., slot)| slot.item.id.0)
    };
    let mut now = Instant::now();
    let refused = t.registry.net_throw(SessionId(1), NET, now);
    assert_eq!(refused, Some(Err(NetRefusal::NoBait)));

    let lure = held(&t, LURE).expect("the Lure");
    t.registry.use_bait(SessionId(1), lure as i64, now).unwrap();
    let uses = |t: &Harness, now| t.registry.held_bait(SessionId(1), now).unwrap().uses_left;
    let before = uses(&t, now);
    assert_eq!(t.registry.net_throw(SessionId(1), NET, now), Some(Ok(5)));
    let item = held(&t, NET).expect("the nets");
    let (path, counter, hit) = (NET.to_owned(), 3, ShotHit::Full);
    let begin = AbilityInput::Begin {
        item,
        counter,
        path,
        hit,
    };
    let thrown = AbilityInput::Throw {
        item,
        counter,
        direction: [1.0, -0.5, 0.0],
        container: 0,
    };
    let mut told = t.registry.ability_input(SessionId(1), begin, now);
    told.extend(t.registry.ability_input(SessionId(1), thrown, now));
    let until = now + Duration::from_secs(2);
    while now < until {
        now += TICK;
        told.extend(t.registry.tick(now));
    }
    let caught = to(&told, 1)
        .into_iter()
        .filter(|event| matches!(event, WorldEvent::FishCaught { rarity, .. } if *rarity >= 0));
    assert_eq!(caught.count(), 5, "five catches");
    assert_eq!(uses(&t, now), before - 5, "a use of the bait each");

    // A weekly net box of the Depths' recipes, used on grant (data/used_on_grant.yaml), is never
    // held: its bag's next report has it to use, and its use gives a bound net.
    const WEEKLY: &str = "item/lootbox/fishing/fishing_net_omni_weekly_autoconsume";
    const BOUND: &str = "item/fishing/nets/all_liquids_all_pools/net_notrade";
    let stacks = [ItemStack::new(WEEKLY, 1)];
    t.registry.take_bag_reports();
    t.registry
        .grant_items(&mut t.store, alice, &stacks, &[])
        .unwrap();
    assert!(held(&t, WEEKLY).is_none(), "never held");
    let reports = t.registry.take_bag_reports();
    let used: Vec<&str> = (reports.iter())
        .flat_map(|(_, report)| report.used.iter().map(|stack| stack.prefab.as_str()))
        .collect();
    assert_eq!(used, [WEEKLY]);
    let def = content.items.get(WEEKLY).expect("its item");
    let served = libretrv_world::used_on_grant::use_of(&content, def);
    assert!(served.served(), "{served:?}");
    t.registry.use_on_grant(SessionId(1), WEEKLY, now);
    assert!(held(&t, BOUND).is_some(), "a bound net");
}
