//! The equip check and the rolls, on made-up items.

use trove_content::tables::{ClassGear, Equip, Gear, ItemDef, StatRoll, item_rarity, item_type};

use super::*;

fn hat(rarity: i64) -> ItemDef {
    ItemDef {
        rarity,
        item_type: item_type::HAT,
        equip: Some(Equip {
            slot_type: slot_type::HAT,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        gear: Some(Gear {
            level_requirement: 0,
            upgrades: 0,
            level: 0,
            rolls: vec![StatRoll {
                stat: 2,
                boosts: 0,
                value: 0.0,
                top: 0.0,
            }],
            effects: String::new(),
        }),
        ..ItemDef::new("equipment/zq_hat")
    }
}

fn sword() -> ItemDef {
    ItemDef {
        item_type: item_type::WEAPON_MELEE,
        equip: Some(Equip {
            slot_type: slot_type::WEAPON,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        ..hat(item_rarity::COMMON)
    }
}

fn knight() -> ClassGear {
    ClassGear {
        item_types: vec![item_type::WEAPON_MELEE],
        ..ClassGear::default()
    }
}

#[test]
fn a_rarity_asks_for_its_class_level() {
    let levels: Vec<i64> = [0, 1, 2, 3, 4, 5, 7, 21, 22, 26, 27, 31, 32, -1]
        .into_iter()
        .map(rarity_level)
        .collect();
    assert_eq!(levels, [0, 0, 4, 6, 8, 10, 10, 10, 20, 20, 30, 30, 1, 1]);
    // The prefab's 0x100 field 1 adds to it; field 17 overrides a rolled piece's rarity.
    let mut def = hat(item_rarity::RARE);
    def.gear.as_mut().unwrap().level_requirement = 3;
    assert_eq!(required_level(&def, &ItemData::Plain), 7);
    let rolled = ItemData::Gear(roll(&def, item_rarity::EPIC, 0, 1).unwrap());
    assert_eq!(required_level(&def, &rolled), 9);
    def.rarity_override = item_rarity::LEGENDARY;
    assert_eq!(effective_rarity(&def, &rolled), item_rarity::LEGENDARY);
}

#[test]
fn the_check_follows_the_type_the_class_the_binding_and_the_level() {
    let gear = knight();
    // Any class wears a hat; only the knight's list holds the melee weapon.
    assert_eq!(check(&hat(0), &ItemData::Plain, None, 0, 1), Ok(()));
    assert_eq!(check(&sword(), &ItemData::Plain, Some(&gear), 0, 1), Ok(()));
    assert_eq!(
        check(
            &sword(),
            &ItemData::Plain,
            Some(&ClassGear::default()),
            0,
            1
        ),
        Err(EquipRefusal::WrongType)
    );
    // Bound to class 3: refused to class 0.
    let mut bound = hat(0);
    bound.equip.as_mut().unwrap().class = 3;
    assert_eq!(
        check(&bound, &ItemData::Plain, None, 0, 1),
        Err(EquipRefusal::WrongClass)
    );
    assert_eq!(check(&bound, &ItemData::Plain, None, 3, 1), Ok(()));
    // A Shadow hat needs level 10.
    let shadow = hat(item_rarity::SHADOW1);
    assert_eq!(
        check(&shadow, &ItemData::Plain, None, 0, 9),
        Err(EquipRefusal::Level { needs: 10 })
    );
    assert_eq!(check(&shadow, &ItemData::Plain, None, 0, 10), Ok(()));
    // A geode companion, and an item that does not equip.
    let mut companion = hat(0);
    companion.item_type = item_type::GEODE_COMPANION;
    assert_eq!(
        check(&companion, &ItemData::Plain, None, 0, 30),
        Err(EquipRefusal::Geode)
    );
    let potion = ItemDef::new("item/zq_potion");
    assert_eq!(
        check(&potion, &ItemData::Plain, None, 0, 30),
        Err(EquipRefusal::NoPlace)
    );
    // The client's codes.
    assert_eq!(EquipRefusal::WrongType.code(), Some(0));
    assert_eq!(EquipRefusal::Level { needs: 4 }.code(), Some(1));
    assert_eq!(EquipRefusal::Geode.code(), Some(3));
    assert_eq!(EquipRefusal::NotBound.code(), None);
}

#[test]
fn a_roll_values_the_prefab_s_stats_by_rarity_and_level() {
    // Maximum health: 100 a tier; a Shadow1 piece (tier 8) at level 2 tops at 960.
    let def = hat(0);
    let rolled = roll(&def, item_rarity::SHADOW1, 2, 7).unwrap();
    assert_eq!((rolled.rarity, rolled.level), (item_rarity::SHADOW1, 2));
    assert_eq!(rolled.rolls.len(), 1);
    let only = &rolled.rolls[0];
    assert_eq!((only.stat, only.boosts, only.top), (2, 0, 960.0));
    assert!(only.value >= 864.0 && only.value <= 960.0, "{}", only.value);
    // Its modifier adds the value to the stat.
    assert_eq!(rolled.stats.len(), 1);
    assert_eq!(
        (
            rolled.stats[0].stat,
            rolled.stats[0].op,
            rolled.stats[0].amount
        ),
        (2, crate::stats::op::ADD, only.value)
    );
    // The same seed rolls the same piece; another seed another value; a level past 5 is 5.
    assert_eq!(roll(&def, item_rarity::SHADOW1, 2, 7), Some(rolled.clone()));
    assert_ne!(roll(&def, item_rarity::SHADOW1, 2, 8), Some(rolled));
    assert_eq!(roll(&def, 0, 9, 1).unwrap().level, 5);
    // An item that is no gear has nothing to roll.
    assert_eq!(roll(&ItemDef::new("item/zq_potion"), 0, 0, 1), None);
}
