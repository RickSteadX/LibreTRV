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
    let progress = [(first_class(), trove_world::Progress::at(2, 0))];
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

#[test]
fn a_mastery_level_adds_its_power_rank_at_the_join_and_when_set() {
    use trove_content::tables::{MasteryReward, MasteryTable, reward_kind};
    use trove_world::stats::MASTERY_LABEL;

    // Every level up to 2 gives key 200's power rank, 4; each above, key 202's, 1.
    let rank = |key| MasteryReward {
        kind: reward_kind::POWER_RANK,
        power_rank_key: key,
        ..MasteryReward::default()
    };
    let mastery = MasteryTable {
        deltas: vec![0, 0, 25, 25, 50],
        level_rewards: vec![Vec::new(); 5],
        recurring: vec![rank(200)],
        after_cap: vec![rank(202)],
        cap: 2,
        ..MasteryTable::default()
    };
    let base = content();
    let content = Arc::new(
        Arc::unwrap_or_clone(base)
            .with_power_ranks(PowerRankTable {
                rows: BTreeMap::from([(200, 4), (202, 1)]),
            })
            .with_mastery(mastery),
    );
    let factory = flat_worlds(&content.blocks);
    let mut t = Harness::with_factory(Store::open_in_memory().unwrap(), content, Box::new(factory));
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.registry
        .join_hub(
            &mut t.store,
            SessionId(1),
            PlayerSeed::new(alice).with_mastery(2),
        )
        .unwrap();
    t.registry
        .join_hub(&mut t.store, SessionId(2), PlayerSeed::new(bob))
        .unwrap();
    // 15 for class level 1, 8 for mastery 2; Bob, without mastery, the class's alone.
    assert_eq!(t.registry.power_rank(SessionId(1)), Some(23));
    assert_eq!(t.registry.power_rank(SessionId(2)), Some(15));
    let labels: Vec<&str> = t
        .registry
        .stats(SessionId(1))
        .unwrap()
        .modifiers()
        .values()
        .map(|modifier| modifier.label.as_str())
        .collect();
    assert!(labels.contains(&MASTERY_LABEL), "{labels:?}");
    // Mastery 4: 8 and 1 for each of 3 and 4. Both players see the change, Alice her power rank.
    let events = t.registry.set_mastery(SessionId(1), 4).unwrap();
    assert_eq!(t.registry.power_rank(SessionId(1)), Some(25));
    assert!(matches!(
        &to(&events, 1)[..],
        [
            WorldEvent::StatsChanged { .. },
            WorldEvent::PowerRankChanged { power_rank: 25, .. }
        ]
    ));
    assert!(matches!(
        &to(&events, 2)[..],
        [WorldEvent::StatsChanged { .. }]
    ));
    // The same level again changes nothing; 0 takes it away.
    assert!(t.registry.set_mastery(SessionId(1), 4).unwrap().is_empty());
    t.registry.set_mastery(SessionId(1), 0).unwrap();
    assert_eq!(t.registry.power_rank(SessionId(1)), Some(15));
}

/// A mastery level's stat records beside its power rank (progression design-v2 2.7): from mastery 1
/// to 10 a player gains nine levels' health and damage and the flask a named level gives.
#[test]
fn a_mastery_level_adds_its_health_damage_and_named_stats() {
    use trove_content::tables::{MasteryReward, MasteryTable, reward_kind};
    use trove_world::stats::MASTERY_LABEL;

    // Every level: key 200's power rank, +0.6 % health and +0.2 % damage; level 8: +1 MaxFlasks.
    let (health, damage, flask) = (
        modifier(2, op::MULTIPLY_SUM, 0.006, 1),
        modifier(0, op::MULTIPLY_SUM, 0.002, 1),
        modifier(16, op::ADD, 1.0, 1),
    );
    let stats = |stats| MasteryReward {
        kind: reward_kind::STATS,
        stats,
        ..MasteryReward::default()
    };
    let rank = MasteryReward {
        kind: reward_kind::POWER_RANK,
        power_rank_key: 200,
        ..MasteryReward::default()
    };
    let mut level_rewards = vec![Vec::new(); 11];
    level_rewards[8] = vec![8];
    let mastery = MasteryTable {
        deltas: vec![25; 11],
        level_rewards,
        rewards: BTreeMap::from([(8, stats(vec![flask.clone()]))]),
        recurring: vec![rank, stats(vec![health.clone(), damage.clone()])],
        cap: 10,
        ..MasteryTable::default()
    };
    let ranks = PowerRankTable {
        rows: BTreeMap::from([(200, 4)]),
    };
    let base = content();
    let content = Arc::new(
        Arc::unwrap_or_clone(base)
            .with_power_ranks(ranks.clone())
            .with_mastery(mastery),
    );
    let factory = flat_worlds(&content.blocks);
    let mut t = Harness::with_factory(Store::open_in_memory().unwrap(), content, Box::new(factory));
    let alice = t.account("Alice");
    let seed = PlayerSeed::new(alice).with_mastery(1);
    t.registry
        .join_hub(&mut t.store, SessionId(1), seed)
        .unwrap();
    // The mastery's share of a stat, and the stat as the client computes it.
    let share = |t: &Harness, of: &Modifier| -> f32 {
        let sheet = t.registry.stats(SessionId(1)).unwrap();
        let mine = sheet
            .modifiers()
            .values()
            .filter(|m| m.label == MASTERY_LABEL);
        let mine = mine.filter(|m| (m.stat, m.op) == (of.stat, of.op));
        mine.map(|m| m.amount).sum()
    };
    let value = |t: &Harness, stat: i64| {
        let sheet = t.registry.stats(SessionId(1)).unwrap();
        sheet.value(usize::try_from(stat).unwrap())
    };
    let close = |a: f32, b: f32| (a - b).abs() < 1e-5;
    assert!(close(share(&t, &health), health.amount));
    assert!(close(share(&t, &damage), damage.amount));
    assert!(close(share(&t, &flask), 0.0));
    let (rank_before, flasks_before) = (
        t.registry.power_rank(SessionId(1)).unwrap(),
        value(&t, flask.stat),
    );
    let health_before = value(&t, health.stat);

    t.registry.set_mastery(SessionId(1), 10).unwrap();
    assert!(close(share(&t, &health), 10.0 * health.amount));
    assert!(close(share(&t, &damage), 10.0 * damage.amount));
    assert!(close(value(&t, flask.stat) - flasks_before, flask.amount));
    // The health rises by the nine levels' percent; no absolute value is shown.
    let ratio = (1.0 + 10.0 * health.amount) / (1.0 + health.amount);
    assert!(close(value(&t, health.stat) / health_before, ratio));
    assert_eq!(
        t.registry.power_rank(SessionId(1)),
        Some(rank_before + 9 * ranks.get(200))
    );
}

/// The host's sources (docs/gear-plan.md step 14): the collectables a player chose and the
/// collection bonuses of what it owns change its stats and power rank, every player told.
#[test]
fn the_hosts_chosen_collectables_and_bonuses_change_the_power_rank() {
    use trove_world::stats::{Granted, power_rank_modifier};

    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    let alice_entity = joined_entity(&t.join(1, alice), 1);
    t.join(2, bob);
    let before = t.registry.power_rank(SessionId(1)).unwrap();
    let events = t
        .registry
        .set_granted(
            SessionId(1),
            Granted::Chosen,
            vec![power_rank_modifier(50, "Flask")],
        )
        .unwrap();
    assert_eq!(t.registry.power_rank(SessionId(1)), Some(before + 50));
    assert_eq!(recipients(&events), [1, 2].into());
    assert!(to(&events, 1).contains(&WorldEvent::PowerRankChanged {
        player: alice_entity,
        power_rank: before + 50
    }));
    // The bonuses apart from the choices: taking the bonus away keeps the flask's 50.
    t.registry
        .set_granted(
            SessionId(1),
            Granted::Bonuses,
            vec![power_rank_modifier(30, "dragon_zq_powerrank")],
        )
        .unwrap();
    assert_eq!(t.registry.power_rank(SessionId(1)), Some(before + 80));
    t.registry
        .set_granted(SessionId(1), Granted::Bonuses, Vec::new())
        .unwrap();
    assert_eq!(t.registry.power_rank(SessionId(1)), Some(before + 50));
    // The same again tells nobody; a player in no world is refused.
    assert!(
        t.registry
            .set_granted(SessionId(1), Granted::Bonuses, Vec::new())
            .unwrap()
            .is_empty()
    );
    assert!(
        t.registry
            .set_granted(SessionId(9), Granted::Chosen, Vec::new())
            .is_err()
    );
}

/// A knight with the Solarion as its subclass: the Solarion's subclass Light rows summed under
/// `subclassmods`, and 15 power rank for each subclass level with rows, by the Solarion's own
/// level (the subclass and star chart design, section 1.1).
#[test]
fn a_solarion_subclass_adds_its_summed_light_and_power_rank_by_its_own_level() {
    use trove_world::Progress;
    use trove_world::stats::SUBCLASS_LABEL;

    let base = content();
    let id = |key: &str| base.classes.by_key(key).unwrap().id;
    let (knight, solarion, bard) = (id("knight"), id("solarion"), id("bard"));
    let light = |amount| Modifier {
        label: "subclassLightTier".into(),
        ..modifier(39, op::ADD, amount, 3)
    };
    let tiers = [
        (1, 5.0),
        (10, 10.0),
        (15, 15.0),
        (20, 25.0),
        (25, 35.0),
        (30, 50.0),
    ];
    let gear = ClassGear {
        subclass_stats: tiers
            .map(|(level, amount)| (level, vec![light(amount)]))
            .into(),
        ..ClassGear::default()
    };
    let content = Arc::new(
        Arc::unwrap_or_clone(base).with_class_gear(BTreeMap::from([("solarion".into(), gear)])),
    );
    let factory = flat_worlds(&content.blocks);
    let mut t = Harness::with_factory(Store::open_in_memory().unwrap(), content, Box::new(factory));
    let at = |level| (solarion, Progress::at(level, 0));
    let joined = |t: &mut Harness, session: u64, account, level| {
        let progress = BTreeMap::from([(knight, Progress::at(10, 0)), at(level)]);
        let seed = PlayerSeed::new(account)
            .with_progress(progress)
            .with_subclasses(BTreeMap::from([(knight, solarion)]));
        t.registry
            .join_hub(&mut t.store, SessionId(session), seed)
            .unwrap();
        t.registry
            .switch_class(&mut t.store, SessionId(session), knight)
            .unwrap();
    };
    let subclass = |t: &Harness, session| {
        let stats = t.registry.stats(SessionId(session)).unwrap();
        let rows = stats
            .modifiers()
            .values()
            .filter(|m| m.label == SUBCLASS_LABEL);
        let mut rows: Vec<(i64, f32)> = rows.map(|m| (m.stat, m.amount)).collect();
        rows.sort_by_key(|(stat, _)| *stat);
        (rows, stats.value(39), stats.power_rank())
    };
    let alice = t.account("Alice");
    joined(&mut t, 1, alice, 30);
    // Level 10 knight: 150 power rank of its own, 90 of the subclass.
    assert_eq!(subclass(&t, 1), (vec![(25, 90.0), (39, 140.0)], 140.0, 240));
    let bob = t.account("Bob");
    joined(&mut t, 2, bob, 20);
    assert_eq!(subclass(&t, 2), (vec![(25, 60.0), (39, 55.0)], 55.0, 210));
    // A switch to a class without a subclass drops them; back, they come again.
    t.registry
        .switch_class(&mut t.store, SessionId(1), bard)
        .unwrap();
    assert_eq!(subclass(&t, 1), (Vec::new(), 0.0, 15));
    t.registry
        .switch_class(&mut t.store, SessionId(1), knight)
        .unwrap();
    assert_eq!(subclass(&t, 1).0.len(), 2);
}
