//! A player's stats in the registry (docs/gear-plan.md step 7): the sources a join gathers, and
//! what a change of the class's gear and a class switch change. Every value is made up; the level
//! up's change is in `combat.rs`.

use std::collections::BTreeMap;
use std::sync::Arc;

use trove_content::tables::{
    ClassGear, CollectionBonus, Equip, Gear, ItemCatalog, ItemDef, Modifier, PowerRankTable,
    item_rarity, slot_type,
};
use trove_store::Store;
use trove_world::inventory::class_slot;
use trove_world::stats::{CLASS_LABEL, STAT_COUNT, collection_modifiers, op};
use trove_world::{ClassId, ContainerKind, Health, ItemStack, PlayerSeed, SessionId, WorldEvent};

use crate::common::{Harness, content, flat_worlds, joined_entity, recipients, to};

const SWORD: &str = "equipment/zq_sword";

fn modifier(stat: i64, op: i64, amount: f32, flags: i64) -> Modifier {
    Modifier {
        stat,
        op,
        amount,
        label: String::new(),
        flags,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    }
}

/// The default class, the one a new player joins as.
fn first_class() -> ClassId {
    content().classes.default_class().unwrap()
}

/// A harness whose content has a common sword that adds 12 to stat 0, the first class's levels
/// (level 1: 30 % more health; level 2: 40 health) and a power rank table.
fn harness() -> Harness {
    let base = content();
    let key = base.classes.get(first_class()).unwrap().key.clone();
    let sword = ItemDef {
        category: "Equipment".into(),
        rarity: item_rarity::COMMON,
        equip: Some(Equip {
            slot_type: slot_type::WEAPON,
            modifiers: vec![modifier(0, op::ADD, 12.0, 3)],
            power_rank_key: 0,
            class: -1,
        }),
        gear: Some(Gear {
            level_requirement: 0,
            upgrades: 0,
            level: 0,
            rolls: Vec::new(),
            effects: String::new(),
        }),
        ..ItemDef::new(SWORD)
    };
    let levels = ClassGear {
        level_stats: BTreeMap::from([
            (1, vec![modifier(2, op::MULTIPLY_SUM, 0.3, 3)]),
            (2, vec![modifier(2, op::ADD, 40.0, 3)]),
        ]),
        ..ClassGear::default()
    };
    let content = Arc::new(
        Arc::unwrap_or_clone(base)
            .with_items(ItemCatalog::from_items(vec![sword]))
            .with_class_gear(BTreeMap::from([(key, levels)]))
            .with_power_ranks(PowerRankTable {
                rows: BTreeMap::from([(1, 1), (500, 30)]),
            }),
    );
    let factory = flat_worlds(&content.blocks);
    Harness::with_factory(Store::open_in_memory().unwrap(), content, Box::new(factory))
}

/// A dragon's bonus: 500 health and 30 power rank.
fn dragon() -> Vec<Modifier> {
    let bonus = CollectionBonus {
        modifiers: vec![Modifier {
            label: "zq_dragon_maxhealth".into(),
            ..modifier(2, op::ADD, 500.0, 1)
        }],
        power_rank_key: 500,
        power_rank_label: "zq_dragon_powerrank".into(),
    };
    collection_modifiers(
        &bonus,
        &PowerRankTable {
            rows: BTreeMap::from([(500, 30)]),
        },
    )
}

/// `health` with the first level's 30 %, in the client's single precision.
fn with_level_one(health: f32) -> f64 {
    f64::from(health * (1.0 + 0.3_f32))
}

/// A seed with 1,000 base health, the dragon's bonus, and the sword in the first class's weapon
/// slot for a new account.
fn seed(account: trove_store::AccountId) -> PlayerSeed {
    let weapon = class_slot(first_class().0 as usize, slot_type::WEAPON).unwrap();
    PlayerSeed::new(account)
        .with_max_health(1000.0)
        .with_bonuses(dragon())
        .with_starter_items(vec![(
            ContainerKind::Class,
            weapon,
            ItemStack::new(SWORD, 1),
        )])
}

#[test]
fn a_joining_player_s_stats_hold_its_class_its_gear_and_its_bonuses() {
    let mut t = harness();
    let alice = t.account("Alice");
    t.registry
        .join_hub(&mut t.store, SessionId(1), seed(alice))
        .unwrap();
    // 15 for level 1, 1 for the common sword, 30 for the dragon.
    assert_eq!(t.registry.power_rank(SessionId(1)), Some(46));
    let stats = t.registry.stats(SessionId(1)).unwrap();
    // (1,000 + 500) × 1.3, and the sword's 12.
    let healthy = with_level_one(1500.0);
    assert_eq!((stats.max_health(), stats.integer(2)), (healthy, 1950));
    assert_eq!(stats.value(0), 12.0);
    assert_eq!(stats.context(), 9, "a troved world and an owned class");
    assert_eq!(
        t.registry.player_health(SessionId(1)),
        Some(Health::full(healthy))
    );
    // The class's modifiers carry its label, the sword's its slot type's name.
    let labels: Vec<&str> = stats
        .modifiers()
        .values()
        .map(|m| m.label.as_str())
        .collect();
    assert!(labels.contains(&CLASS_LABEL));
    assert!(labels.contains(&"Weapon"));
    assert!(labels.contains(&"zq_dragon_powerrank"));
    // A class's records apply up to its level: 40 more health at level 2.
    let bob = t.account("Bob");
    let progress = [(first_class(), trove_world::Progress { level: 2, xp: 0 })];
    t.registry
        .join_hub(
            &mut t.store,
            SessionId(2),
            seed(bob).with_progress(progress.into_iter().collect()),
        )
        .unwrap();
    let stats = t.registry.stats(SessionId(2)).unwrap();
    assert_eq!(
        (stats.max_health(), stats.power_rank()),
        (with_level_one(1540.0), 61)
    );
    assert_eq!(stats.integer(2), 2002);
}

#[test]
fn taking_the_class_s_gear_away_restates_it_for_every_player() {
    let mut t = harness();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    let alice_entity = joined_entity(
        &t.registry
            .join_hub(&mut t.store, SessionId(1), seed(alice))
            .unwrap(),
        1,
    );
    t.join(2, bob);
    let weapon = class_slot(first_class().0 as usize, slot_type::WEAPON).unwrap();
    let taken = t
        .registry
        .take_items(&mut t.store, alice, ContainerKind::Class, weapon, 1, &[])
        .unwrap();
    assert!(taken.online);
    // Both players are told the change in place, the weapon's binding gone with its stats;
    // Alice her new power rank, after it.
    assert_eq!(recipients(&taken.events), [1, 2].into());
    let own = to(&taken.events, 1);
    let Some(WorldEvent::EquipmentChanged {
        player,
        bindings,
        stats,
        ..
    }) = own.first()
    else {
        panic!("no equipment change: {own:?}");
    };
    assert_eq!(*player, alice_entity);
    assert_eq!(bindings, &[(slot_type::WEAPON, -1)]);
    assert_eq!((stats.removed.len(), stats.added.len()), (2, 0));
    assert_eq!(
        own.last(),
        Some(&WorldEvent::PowerRankChanged {
            player: alice_entity,
            power_rank: 45
        })
    );
    assert!(
        to(&taken.events, 2)
            .iter()
            .all(|event| !matches!(event, WorldEvent::PowerRankChanged { .. }))
    );
    assert_eq!(t.registry.stats(SessionId(1)).unwrap().value(0), 0.0);
    // A change of the bag alone changes no stat.
    let bag = t
        .registry
        .grant_items(&mut t.store, alice, &[ItemStack::new(SWORD, 1)], &[])
        .unwrap();
    assert!(
        bag.events
            .iter()
            .all(|out| matches!(out.event, WorldEvent::InventoryChanged { .. }))
    );
}

#[test]
fn a_class_switch_restates_the_class_and_its_gear() {
    let mut t = harness();
    let alice = t.account("Alice");
    let alice_entity = joined_entity(
        &t.registry
            .join_hub(&mut t.store, SessionId(1), seed(alice))
            .unwrap(),
        1,
    );
    let other = t
        .registry
        .content()
        .classes
        .iter()
        .map(|entry| entry.id)
        .find(|&class| class != first_class())
        .unwrap();
    let events = t
        .registry
        .switch_class(&mut t.store, SessionId(1), other)
        .unwrap();
    // The other class has no records and no gear: 15 for its level alone, and the base health
    // with the dragon's.
    assert_eq!(
        to(&events, 1).last(),
        Some(&WorldEvent::PowerRankChanged {
            player: alice_entity,
            power_rank: 45
        })
    );
    let stats = t.registry.stats(SessionId(1)).unwrap();
    assert_eq!((stats.max_health(), stats.value(0)), (1500.0, 0.0));
    // Within the new maximum, the player keeps its health.
    assert_eq!(
        t.registry
            .player_health(SessionId(1))
            .map(|h| (h.now, h.max)),
        Some((1500.0, 1500.0))
    );
    // Back to the first class: its gear counts again, and its health may grow back.
    t.registry
        .switch_class(&mut t.store, SessionId(1), first_class())
        .unwrap();
    assert_eq!(t.registry.power_rank(SessionId(1)), Some(46));
    assert_eq!(
        t.registry
            .player_health(SessionId(1))
            .map(|h| (h.now, h.max)),
        Some((1500.0, with_level_one(1500.0)))
    );
}

#[test]
fn a_class_s_gear_is_found_in_the_block_of_its_number() {
    let mut t = harness();
    let alice = t.account("Alice");
    // The first class is number 9 on the wire: its sword sits in block 9.
    t.registry
        .set_class_blocks(BTreeMap::from([(first_class(), 9)]));
    let weapon = class_slot(9, slot_type::WEAPON).unwrap();
    let seed = PlayerSeed::new(alice).with_starter_items(vec![(
        ContainerKind::Class,
        weapon,
        ItemStack::new(SWORD, 1),
    )]);
    t.registry
        .join_hub(&mut t.store, SessionId(1), seed)
        .unwrap();
    assert_eq!(t.registry.power_rank(SessionId(1)), Some(16));
    // The base array the seed gave, untouched by the modifiers.
    let stats = t.registry.stats(SessionId(1)).unwrap();
    assert_eq!(stats.base().len(), STAT_COUNT);
    assert_eq!(stats.base()[0], 0.0);
}
