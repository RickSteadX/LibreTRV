//! The sheet's recompute and the sources' modifiers, against values worked out by hand from the
//! FACT rules (module docs). Every value is made up.

use std::collections::BTreeMap;

use libretrv_content::tables::{
    ClassGear, CollectionBonus, Equip, Gear, ItemDef, Modifier, PowerRankTable, StatRoll,
    item_rarity, slot_type,
};

use super::*;
use crate::inventory::GearData;

fn modifier(stat: i64, op: i64, amount: f32, label: &str, flags: i64) -> Modifier {
    Modifier {
        stat,
        op,
        amount,
        label: label.to_owned(),
        flags,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    }
}

/// A sheet whose stat 0 is `base`, holding `modifiers` as one source, in a hub context of an
/// owned class.
fn sheet(base: f32, modifiers: Vec<Modifier>) -> StatSheet {
    let mut array = [0.0; STAT_COUNT];
    array[0] = base;
    let mut sheet = StatSheet::new(array);
    sheet.set(Source::Bonuses, modifiers);
    sheet.set_context(context(true));
    sheet
}

#[test]
fn the_first_stage_adds_then_multiplies_by_its_factors_and_sums() {
    // (100 + 20) × 2 × (1 + 0.5 + 0.25) = 420.
    let first = vec![
        modifier(0, op::ADD, 20.0, "a", 1),
        modifier(0, op::MULTIPLY, 2.0, "b", 1),
        modifier(0, op::MULTIPLY_SUM, 0.5, "c", 1),
        modifier(0, op::MULTIPLY_SUM, 0.25, "d", 1),
    ];
    assert_eq!(sheet(100.0, first.clone()).value(0), 420.0);
    // The second stage (flag 0x40) after it: (420 + 10) × 0.5 × (1 + 1) = 430.
    let mut both = first;
    both.extend([
        modifier(0, op::ADD, 10.0, "e", 0x41),
        modifier(0, op::MULTIPLY, 0.5, "f", 0x41),
        modifier(0, op::MULTIPLY_SUM, 1.0, "g", 0x41),
    ]);
    assert_eq!(sheet(100.0, both).value(0), 430.0);
    // Another stat's modifiers leave stat 0 alone.
    assert_eq!(
        sheet(100.0, vec![modifier(1, op::ADD, 5.0, "a", 1)]).value(0),
        100.0
    );
}

#[test]
fn floors_ceilings_and_sets_bound_the_value() {
    // The largest floor and the smallest ceiling count.
    let floors = vec![
        modifier(0, op::MINIMUM, 300.0, "a", 1),
        modifier(0, op::MINIMUM, 500.0, "b", 1),
    ];
    assert_eq!(sheet(100.0, floors).value(0), 500.0);
    let ceilings = vec![
        modifier(0, op::MAXIMUM, 80.0, "a", 1),
        modifier(0, op::MAXIMUM, 60.0, "b", 1),
    ];
    assert_eq!(sheet(100.0, ceilings).value(0), 60.0);
    // A set replaces the first stage's value after its floor, the smallest set counting; the
    // second stage still adds.
    let sets = vec![
        modifier(0, op::SET, 70.0, "a", 1),
        modifier(0, op::SET, 40.0, "b", 1),
        modifier(0, op::MINIMUM, 300.0, "c", 1),
        modifier(0, op::ADD, 5.0, "d", 0x41),
    ];
    // 40 + 5 = 45, then the floor of 300 again.
    assert_eq!(sheet(100.0, sets).value(0), 300.0);
    let set_then_add = vec![
        modifier(0, op::SET, 40.0, "a", 1),
        modifier(0, op::ADD, 5.0, "d", 0x41),
    ];
    assert_eq!(sheet(100.0, set_then_add).value(0), 45.0);
    // Every running value stays within ±1e9.
    let huge = vec![
        modifier(0, op::MULTIPLY, 1e6, "a", 1),
        modifier(0, op::MULTIPLY, 1e6, "b", 1),
    ];
    assert_eq!(sheet(100.0, huge).value(0), 1e9);
}

#[test]
fn a_nullify_drops_the_modifiers_of_its_label() {
    let modifiers = vec![
        modifier(0, op::ADD, 50.0, "slow", 1),
        modifier(0, op::MULTIPLY, 3.0, "slow", 1),
        modifier(0, op::NULLIFY, 0.0, "slow", 1),
        modifier(0, op::ADD, 7.0, "kept", 1),
    ];
    assert_eq!(sheet(100.0, modifiers).value(0), 107.0);
}

#[test]
fn the_context_decides_which_modifiers_count() {
    let mut array = [0.0; STAT_COUNT];
    array[0] = 100.0;
    let mut sheet = StatSheet::new(array);
    assert_eq!(sheet.context(), StatSheet::DEFAULT_CONTEXT);
    sheet.set(
        Source::Bonuses,
        vec![
            // Counts in every trvd world (bit 0).
            modifier(0, op::ADD, 1.0, "hub", 1),
            // Needs an owned class (bit 3) besides bit 0.
            modifier(0, op::ADD, 10.0, "owned", 9),
            // Only in PvP worlds (bit 1), which trvd's are not.
            modifier(0, op::ADD, 100.0, "pvp", 2),
            // Bit 7: not in PvP.
            modifier(0, op::ADD, 1000.0, "peace", 0x81),
            // No world bit, but stat 25 counts in every context.
            modifier(25, op::ADD, 15.0, "rank", 0x30),
            modifier(2, op::ADD, 15.0, "health", 0x30),
        ],
    );
    sheet.set_context(context(false));
    assert_eq!(
        (sheet.value(0), sheet.value(25), sheet.value(2)),
        (1101.0, 15.0, 0.0)
    );
    let change = sheet.set_context(context(true));
    assert_eq!(change.context, Some(9));
    assert_eq!(sheet.value(0), 1111.0);
    assert!(sheet.set_context(context(true)).is_empty());
    // In a PvP context the PvP modifier counts and the peaceful one does not.
    sheet.set_context(context(true) | 2);
    assert_eq!(sheet.value(0), 211.0);
}

#[test]
fn the_power_rank_is_stat_25_rounded_half_up() {
    let mut sheet = StatSheet::new([0.0; STAT_COUNT]);
    sheet.set(
        Source::Class,
        vec![
            power_rank_modifier(15, CLASS_LABEL),
            power_rank_modifier(1, CLASS_LABEL),
        ],
    );
    assert_eq!(sheet.power_rank(), 16);
    sheet.set(
        Source::Bonuses,
        vec![modifier(25, op::ADD, 2.5, "half", POWER_RANK_FLAGS)],
    );
    assert_eq!((sheet.power_rank(), sheet.integer(25)), (19, 19));
    sheet.set(
        Source::Bonuses,
        vec![modifier(25, op::ADD, 2.49, "less", POWER_RANK_FLAGS)],
    );
    assert_eq!(sheet.power_rank(), 18);
}

#[test]
fn a_source_s_modifiers_are_replaced_under_fresh_keys_and_the_others_keep_theirs() {
    let mut sheet = StatSheet::new([0.0; STAT_COUNT]);
    let class = vec![power_rank_modifier(15, CLASS_LABEL)];
    let added = sheet.set(Source::Class, class.clone());
    assert_eq!((added.removed.len(), added.size), (0, 1));
    assert_eq!(added.added[0].0, 0);
    let weapon = vec![
        modifier(0, op::ADD, 5.0, "Weapon", 3),
        power_rank_modifier(1, "Weapon"),
    ];
    sheet.set(Source::Equipment(slot_type::WEAPON), weapon.clone());
    // The same modifiers again: nothing changes.
    assert!(sheet.set(Source::Class, class).is_empty());
    // A level up replaces the class's: key 0 goes, key 3 comes; the weapon keeps 1 and 2.
    let change = sheet.set(Source::Class, vec![power_rank_modifier(30, CLASS_LABEL)]);
    assert_eq!(change.removed, [0]);
    assert_eq!(
        change.added.iter().map(|(key, _)| *key).collect::<Vec<_>>(),
        [3]
    );
    assert_eq!(change.size, 3);
    assert_eq!(
        sheet.modifiers().keys().copied().collect::<Vec<_>>(),
        [1, 2, 3]
    );
    assert_eq!(sheet.power_rank(), 31);
    // An emptied source leaves nothing behind.
    let change = sheet.set(Source::Equipment(slot_type::WEAPON), Vec::new());
    assert_eq!((change.removed.as_slice(), change.size), (&[1, 2][..], 1));
    // Two changes merged as one delta: a key added then removed is not sent.
    let mut merged = sheet.set(Source::Bonuses, vec![power_rank_modifier(5, "a")]);
    merged.merge(sheet.set(Source::Bonuses, vec![power_rank_modifier(6, "b")]));
    assert_eq!(merged.removed, Vec::<u64>::new());
    assert_eq!(
        merged.added.iter().map(|(key, _)| *key).collect::<Vec<_>>(),
        [5]
    );
    assert_eq!(merged.size, 2);
}

#[test]
fn the_class_adds_its_levels_records_and_15_a_level() {
    let levels = ClassGear {
        level_stats: BTreeMap::from([
            (1, vec![modifier(2, op::MULTIPLY_SUM, 0.3, "", 3)]),
            (2, vec![modifier(0, op::ADD, 20.0, "", 3)]),
            (3, vec![modifier(0, op::ADD, 30.0, "", 1)]),
        ]),
        ..ClassGear::default()
    };
    let at_two = class_modifiers(Some(&levels), 2, false);
    assert_eq!(at_two.len(), 3);
    assert!(at_two.iter().all(|m| m.label == CLASS_LABEL));
    assert_eq!((at_two[0].stat, at_two[0].amount), (25, 30.0));
    assert_eq!((at_two[1].stat, at_two[2].stat), (2, 0));
    // A class without level records still has its level's power rank.
    assert_eq!(
        class_modifiers(None, 1, false),
        [power_rank_modifier(15, CLASS_LABEL)]
    );
    // A base of 1,000 health is 1,300 with the first level's 30 %.
    let mut base = [0.0; STAT_COUNT];
    base[MAX_HEALTH] = 1000.0;
    let mut sheet = StatSheet::new(base);
    sheet.set(Source::Class, class_modifiers(Some(&levels), 1, false));
    sheet.set_context(context(true));
    assert_eq!((sheet.max_health(), sheet.power_rank()), (1300.0, 15));
}

#[test]
fn modifiers_alike_are_merged_as_the_authority_s_adder_merges_them() {
    // The same stat, operation, label, flags and depth mode make one modifier (FACT,
    // FUN_1408f17e0): adds and sums added, factors multiplied, a set replaced, a floor dropped.
    let apart = Modifier {
        depth_mode: 1,
        ..modifier(2, op::ADD, 1.0, CLASS_LABEL, 3)
    };
    let modifiers = merged(vec![
        modifier(2, op::MULTIPLY_SUM, 0.25, CLASS_LABEL, 3),
        modifier(2, op::ADD, 10.0, CLASS_LABEL, 3),
        modifier(2, op::MULTIPLY_SUM, 0.5, CLASS_LABEL, 3),
        modifier(2, op::ADD, 5.0, CLASS_LABEL, 3),
        modifier(4, op::MULTIPLY, 2.0, CLASS_LABEL, 3),
        modifier(4, op::MULTIPLY, 1.5, CLASS_LABEL, 3),
        modifier(5, op::SET, 7.0, CLASS_LABEL, 3),
        modifier(5, op::SET, 9.0, CLASS_LABEL, 3),
        modifier(6, op::MINIMUM, 1.0, CLASS_LABEL, 3),
        modifier(6, op::MINIMUM, 4.0, CLASS_LABEL, 3),
        // Another label, other flags or another depth mode stay apart.
        modifier(2, op::ADD, 1.0, "other", 3),
        modifier(2, op::ADD, 1.0, CLASS_LABEL, 1),
        apart.clone(),
    ]);
    let amounts: Vec<(i64, i64, f32)> =
        modifiers.iter().map(|m| (m.stat, m.op, m.amount)).collect();
    assert_eq!(
        amounts,
        [
            (2, op::MULTIPLY_SUM, 0.75),
            (2, op::ADD, 15.0),
            (4, op::MULTIPLY, 3.0),
            (5, op::SET, 9.0),
            (6, op::MINIMUM, 1.0),
            (2, op::ADD, 1.0),
            (2, op::ADD, 1.0),
            (2, op::ADD, 1.0),
        ]
    );
    assert_eq!(modifiers[7], apart);

    // A class's records of two levels come to one modifier a stat and operation in the sheet.
    let levels = ClassGear {
        level_stats: BTreeMap::from([
            (1, vec![modifier(2, op::MULTIPLY_SUM, 0.25, "", 3)]),
            (2, vec![modifier(2, op::MULTIPLY_SUM, 0.25, "", 3)]),
        ]),
        ..ClassGear::default()
    };
    let mut base = [0.0; STAT_COUNT];
    base[MAX_HEALTH] = 1000.0;
    let mut sheet = StatSheet::new(base);
    sheet.set(Source::Class, class_modifiers(Some(&levels), 2, false));
    sheet.set_context(context(true));
    assert_eq!(sheet.modifiers().len(), 2, "the power rank and one record");
    assert_eq!((sheet.max_health(), sheet.power_rank()), (1500.0, 30));
}

#[test]
fn gear_power_rank_follows_the_rarity_its_boosts_and_its_level() {
    let roll = |boosts| StatRoll {
        stat: 0,
        op: 1,
        boosts,
        value: 0.0,
        top: 0.0,
    };
    // A common piece of no roll at level 0: its rarity's power rank.
    assert_eq!(gear_power_rank(1, &[], false, 0), 1);
    // 43 × (1 + 0.0375 × 2) = 46.225; level 2: max(46.225 × 1.12, 48.225) = 51.77, 52.
    assert_eq!(gear_power_rank(43, &[roll(1), roll(1)], false, 2), 52);
    // A ring counts twice its rolls: 43 × 1.225 = 52.675, 53.
    assert_eq!(
        gear_power_rank(43, &[roll(0), roll(0), roll(0)], true, 0),
        53
    );
    // At a low rarity the level adds more than its share: 7 × 1.06 = 7.42 against 7 + 1 = 8.
    assert_eq!(gear_power_rank(7, &[], false, 1), 8);
}

fn ranks() -> PowerRankTable {
    PowerRankTable {
        rows: BTreeMap::from([(1, 1), (8, 55), (401, 20), (500, 30)]),
    }
}

#[test]
fn an_equipped_item_adds_its_stats_and_power_rank_under_its_slot_s_name() {
    let weapon = ItemDef {
        rarity: item_rarity::COMMON,
        equip: Some(Equip {
            slot_type: slot_type::WEAPON,
            modifiers: vec![modifier(0, op::ADD, 12.0, "", 3)],
            power_rank_key: 0,
            class: -1,
        }),
        gear: Some(Gear {
            level_requirement: 0,
            upgrades: 0,
            level: 0,
            rolls: Vec::new(),
            effects: String::new(),
            bound: true,
        }),
        ..ItemDef::new("equipment/zq_sword")
    };
    let plain = item_modifiers(&weapon, &ItemData::Plain, &ranks(), "Weapon");
    assert_eq!(plain.len(), 2);
    assert!(plain.iter().all(|m| m.label == "Weapon"));
    assert_eq!((plain[0].stat, plain[0].amount), (0, 12.0));
    assert_eq!(
        (plain[1].stat, plain[1].amount, plain[1].flags),
        (25, 1.0, 0x33)
    );
    // A rolled piece: its own stats, rarity and level.
    let rolled = ItemData::Gear(GearData {
        rarity: item_rarity::SHADOW1,
        level: 2,
        secondaries: 0,
        rolls: Vec::new(),
        stats: vec![modifier(2, op::ADD, 300.0, "", 3)],
        look: None,
        ..GearData::default()
    });
    let own = item_modifiers(&weapon, &rolled, &ranks(), "Weapon");
    assert_eq!((own[0].stat, own[0].amount), (2, 300.0));
    // 55 × 1.12 = 61.6 against 57: 62.
    assert_eq!(own[1].amount, 62.0);
    // An ally names a power rank key and is no gear.
    let ally = ItemDef {
        equip: Some(Equip {
            slot_type: slot_type::PET,
            modifiers: Vec::new(),
            power_rank_key: 401,
            class: -1,
        }),
        ..ItemDef::new("collections/pet/zq_ally")
    };
    let pet = item_modifiers(&ally, &ItemData::Plain, &ranks(), "Pet");
    assert_eq!(pet, [power_rank_modifier(20, "Pet")]);
}

#[test]
fn a_collection_bonus_needs_an_owned_class() {
    let bonus = CollectionBonus {
        modifiers: vec![modifier(2, op::ADD, 500.0, "zq_dragon_maxhealth", 1)],
        power_rank_key: 500,
        power_rank_label: "zq_dragon_powerrank".into(),
    };
    let modifiers = collection_modifiers(&bonus, &ranks());
    assert_eq!(modifiers[0].flags, 9);
    assert_eq!(modifiers[0].label, "zq_dragon_maxhealth");
    assert_eq!(
        (
            modifiers[1].amount,
            modifiers[1].flags,
            modifiers[1].label.as_str()
        ),
        (30.0, 0x3b, "zq_dragon_powerrank")
    );
    let mut base = [0.0; STAT_COUNT];
    base[MAX_HEALTH] = 1000.0;
    let mut sheet = StatSheet::new(base);
    sheet.set(Source::Bonuses, modifiers);
    sheet.set_context(context(false));
    assert_eq!((sheet.max_health(), sheet.power_rank()), (1000.0, 0));
    sheet.set_context(context(true));
    assert_eq!((sheet.max_health(), sheet.power_rank()), (1500.0, 30));
}

#[test]
fn a_chosen_collectable_adds_its_power_rank_under_its_bar_slot_types_name() {
    // A flask of the key FlaskVialGood's (300) and an emblem of FlaskEmblemGood's (310), each 50.
    let ranks = PowerRankTable {
        rows: BTreeMap::from([(300, 50), (310, 50)]),
    };
    let collectable = |key| ItemDef {
        equip: Some(Equip {
            slot_type: 7,
            modifiers: Vec::new(),
            power_rank_key: key,
            class: -1,
        }),
        ..ItemDef::new("collections/flask/zq")
    };
    let flask = chosen_modifiers(&collectable(300), &ranks, slot_type::FLASK);
    assert_eq!(flask, [power_rank_modifier(50, "Flask")]);
    // The second emblem binds slot type 31; one without a key adds nothing.
    let emblem = chosen_modifiers(&collectable(310), &ranks, 31);
    assert_eq!(emblem.len(), 1);
    assert_eq!(emblem[0].amount, 50.0);
    assert!(chosen_modifiers(&collectable(0), &ranks, slot_type::FLASK).is_empty());
}

#[test]
fn a_conveyance_s_speed_counts_untold_for_the_kind_it_moves_as() {
    use libretrv_content::tables::MountMovement;
    let movement = |kind, modifiers| MountMovement { kind, modifiers };
    let set = |stat, amount, label| modifier(stat, op::SET, amount, label, 3);
    let mut mount = ItemDef::new("collections/mount/zq");
    mount.conveyance_kinds = vec![0];
    mount.movement = vec![movement(0, vec![set(8, 70.0, "zq_ground")])];
    let mut wings = ItemDef::new("collections/wings/zq");
    wings.conveyance_kinds = vec![2];
    let glide = vec![set(8, 60.0, "zq_wing"), set(26, 55.0, "zq_glide")];
    wings.movement = vec![movement(2, glide.clone())];
    let mut base = [0.0; STAT_COUNT];
    (base[8], base[26]) = (30.0, 20.0);
    let mut sheet = StatSheet::new(base);
    sheet.set_context(context(true));
    // A swing's slow holds the speed on foot; riding, the mount's Set wins over it, untold.
    let slow = modifier(8, op::MULTIPLY, 0.5, "", 3);
    sheet.set(Source::Cast(7), vec![slow]);
    assert_eq!(sheet.value(8), 15.0);
    let held = sheet.modifiers().clone();
    sheet.ride(conveyance_modifiers(&mount, 0));
    assert_eq!((sheet.value(8), sheet.modifiers()), (70.0, &held));
    // A ride Nullify of the conveyance's label and its own Set, as a Knight's.
    let knight = vec![
        modifier(8, op::NULLIFY, 0.0, "zq_ground", 3),
        set(8, 90.0, "zq_knight"),
    ];
    sheet.set(Source::Effect(9), knight);
    assert_eq!(sheet.value(8), 90.0);
    sheet.set(Source::Effect(9), Vec::new());
    // A mount gliding moves as its ground kind, which it lists alone.
    sheet.ride(conveyance_modifiers(&mount, 2));
    assert_eq!(sheet.value(8), 70.0);
    // Wings give their speeds in a glide only; on foot nothing is held.
    assert_eq!(conveyance_modifiers(&wings, 2), glide);
    assert!(conveyance_modifiers(&wings, 0).is_empty());
    sheet.ride(conveyance_modifiers(&wings, 2));
    assert_eq!((sheet.value(8), sheet.value(26)), (60.0, 55.0));
    sheet.ride(Vec::new());
    assert_eq!((sheet.value(8), sheet.value(26)), (15.0, 20.0));
}

#[test]
fn a_rescalers_row_curves_floors_and_eases_a_stat_past_its_soft_cap_till_it_stops() {
    // PvP's physical damage row: the curve from 168 at 0.666, a soft cap of 600 easing to 780.
    let range = StatRange {
        stat: 0,
        floor: 0.0,
        cap: 600.0,
        curve: Some((168.0, 0.666)),
        raise: false,
        limit: 780.0,
    };
    let ranges = Some(Arc::new(BTreeMap::from([(0, range)])));
    let rescaled = |base: f32| {
        let mut sheet = sheet(base, Vec::new());
        sheet.rescale(ranges.clone());
        sheet
    };
    // √(10,000 − 168) × 0.666 + 168; far past the cap it nears the limit; below the curve's start
    // it stays, with no raise.
    assert!((rescaled(10_000.0).value(0) - 234.04).abs() < 0.01);
    assert!((779.9..780.0).contains(&rescaled(10_000_000.0).value(0)));
    assert!((rescaled(100.0).value(0) - 100.0).abs() < 1e-3);
    let mut stopped = rescaled(10_000.0);
    stopped.rescale(None);
    assert!((stopped.value(0) - 10_000.0).abs() < 1e-3);
}
