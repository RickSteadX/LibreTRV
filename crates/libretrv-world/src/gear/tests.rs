//! The equip check and the rolls, on made-up items.

use libretrv_content::tables::{
    Appearance, ClassGear, Equip, Gear, ItemDef, StatRoll, item_rarity, item_type,
};

use crate::inventory::GearData;

use super::rolls::{dropped_secondaries, has_light};
use super::*;

fn gear() -> &'static crate::data::Gear {
    &crate::data::Data::builtin().tuning().gear
}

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
                op: 1,
                boosts: 0,
                value: 0.0,
                top: 0.0,
            }],
            effects: String::new(),
            bound: true,
        }),
        name_key: "$prefabs_loot_hat_zq_name".into(),
        ..ItemDef::new("equipment/zq_hat")
    }
}

fn face() -> ItemDef {
    ItemDef {
        item_type: item_type::FACE,
        ..hat(item_rarity::COMMON)
    }
}

fn ring() -> ItemDef {
    ItemDef {
        item_type: 17,
        ..hat(item_rarity::COMMON)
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
    let rolled = ItemData::Gear(roll(&def, item_rarity::EPIC, 0, 1, gear()).unwrap());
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
fn a_roll_values_the_stats_by_rarity_and_level() {
    // Maximum health: 105 a tier where data/gear_values.yaml has no row; a Shadow2 hat (tier 9)
    // has a 0-star value of 850.5 to 945, and a 5-star value its star gain times that
    // (forge.yaml's, else tuning's 1.5).
    let def = hat(0);
    let gains = &crate::forge::ForgeData::builtin().star_gain;
    let gain = gains.of(stat_kind::MAXIMUM_HEALTH, item_rarity::SHADOW2);
    let rolled = roll(&def, item_rarity::SHADOW2, 2, 7, gear()).unwrap();
    assert_eq!((rolled.rarity, rolled.level), (item_rarity::SHADOW2, 2));
    // The primary and the two secondaries a Shadow piece drops with, 0x100 field 3 counting them.
    assert_eq!((rolled.rolls.len(), rolled.secondaries), (3, 2));
    let first = &rolled.rolls[0];
    assert_eq!((first.stat, first.op, first.boosts), (2, 1, 0));
    assert!((850.5..=945.0).contains(&first.value), "{}", first.value);
    let ratio = f64::from(first.top / first.value);
    assert!((ratio - gain.unwrap_or(1.5)).abs() < 1e-5, "{ratio}");
    // Each roll's modifier adds its amount at the piece's level, or its percent.
    assert_eq!(rolled.stats.len(), 3);
    for (stat, roll) in rolled.stats.iter().zip(&rolled.rolls) {
        assert_eq!(
            (stat.stat, stat.op, stat.amount),
            (roll.stat, roll.op, amount(roll, 2))
        );
    }
    // The same seed rolls the same piece; another seed another; a level past 5 is 5.
    assert_eq!(
        roll(&def, item_rarity::SHADOW2, 2, 7, gear()),
        Some(rolled.clone())
    );
    assert_ne!(roll(&def, item_rarity::SHADOW2, 2, 8, gear()), Some(rolled));
    assert_eq!(roll(&def, 0, 9, 1, gear()).unwrap().level, 5);
    // An item that is no gear has nothing to roll.
    assert_eq!(roll(&ItemDef::new("item/zq_potion"), 0, 0, 1, gear()), None);
}

#[test]
fn a_dropped_piece_below_radiant_rolls_the_official_values() {
    use stat_kind::{MAXIMUM_HEALTH, PHYSICAL_DAMAGE};
    // A zone-1 lair chest's Rare hat (OBSERVED, the new-account capture's 9 Rare hats and faces):
    // maximum health 91 at 0 stars and 137 at 5, no spread, and one secondary of its first group.
    let mut sword = sword();
    sword.gear.as_mut().unwrap().rolls[0].stat = PHYSICAL_DAMAGE.stat;
    for seed in 0..20 {
        let rare = roll(&hat(0), item_rarity::RARE, 0, seed, gear()).unwrap();
        assert_eq!(kinds(&rare)[0], MAXIMUM_HEALTH);
        assert_eq!((rare.rolls[0].value, rare.rolls[0].top), (91.0, 137.0));
        assert_eq!(rare.stats[0].amount, 91.0);
        assert_eq!((rare.rolls.len(), rare.secondaries), (2, 1));
        // An Uncommon weapon's physical damage 20 to 35 (6 pieces), an Epic one's 78 to 137 with
        // two secondaries.
        let uncommon = roll(&sword, item_rarity::UNCOMMON, 0, seed, gear()).unwrap();
        assert_eq!(
            (uncommon.rolls[0].value, uncommon.rolls[0].top),
            (20.0, 35.0)
        );
        let epic = roll(&sword, item_rarity::EPIC, 2, seed, gear()).unwrap();
        assert_eq!((epic.rolls[0].value, epic.rolls[0].top), (78.0, 137.0));
        assert_eq!(epic.secondaries, 2);
    }
}

/// A zone-9 drop's Legendary hat and weapon roll aw's values (OBSERVED, 26 hats and faces and 17
/// weapons at zones 2 to 13, one range whatever the zone), and so do Relic to Shadow 2's
/// primaries, a ladder that tuning's own Shadow 3 still tops.
#[test]
fn a_zone_9_legendary_rolls_in_the_aw_range() {
    use stat_kind::{MAXIMUM_HEALTH, PHYSICAL_DAMAGE};
    let mut sword = sword();
    sword.gear.as_mut().unwrap().rolls[0].stat = PHYSICAL_DAMAGE.stat;
    for seed in 0..20 {
        let hat = roll(&hat(0), item_rarity::LEGENDARY, 0, seed, gear()).unwrap();
        assert_eq!(kinds(&hat)[0], MAXIMUM_HEALTH);
        assert_eq!((hat.rolls[0].value, hat.rolls[0].top), (316.0, 429.0));
        let weapon = roll(&sword, item_rarity::LEGENDARY, 0, seed, gear()).unwrap();
        assert_eq!((weapon.rolls[0].value, weapon.rolls[0].top), (155.0, 214.0));
    }
    let primary = |rarity| range(PHYSICAL_DAMAGE, sword.item_type, rarity, 0, gear()).0;
    let ladder = [
        item_rarity::RELIC,
        item_rarity::RESPLENDENT,
        item_rarity::SHADOW1,
        item_rarity::SHADOW2,
    ]
    .map(primary);
    assert_eq!(ladder, [232.0, 309.0, 386.0, 506.0]);
    assert!(primary(item_rarity::SHADOW3) > 506.0);
    let health = |rarity| range(MAXIMUM_HEALTH, item_type::HAT, rarity, 0, gear()).0;
    assert_eq!(health(item_rarity::SHADOW1), 826.0);
    assert!(health(item_rarity::SHADOW2) > 826.0);
}

#[test]
fn a_new_roll_takes_its_stats_official_star_gain() {
    // A Shadow3 hat's maximum health, which data/gear_values.yaml has no row for: its 5-star value
    // over its 0-star one is the goldens' for that stat at Shadow3 (forge.yaml); at Shadow4, where
    // they show none, 1.5 (tuning's).
    let gains = &crate::forge::ForgeData::builtin().star_gain;
    let health = stat_kind::MAXIMUM_HEALTH;
    assert_eq!(gains.of(health, item_rarity::SHADOW4), None);
    let shadow = gains.of(health, item_rarity::SHADOW3).unwrap();
    for (rarity, gain) in [(item_rarity::SHADOW3, shadow), (item_rarity::SHADOW4, 1.5)] {
        let rolled = roll(&hat(0), rarity, 5, 11, gear()).unwrap();
        assert_eq!(kinds(&rolled)[0], health);
        let first = &rolled.rolls[0];
        let ratio = f64::from(first.top / first.value);
        assert!((ratio - gain).abs() < 1e-5, "{ratio} at {rarity}");
        // At 5 stars its amount is its 5-star value.
        assert!((rolled.stats[0].amount - first.top).abs() < 0.01);
    }
}

/// The kinds of a piece's rolls.
fn kinds(piece: &GearData) -> Vec<StatKind> {
    piece
        .rolls
        .iter()
        .map(|roll| StatKind {
            stat: roll.stat,
            op: roll.op,
        })
        .collect()
}

#[test]
fn every_rolled_piece_keeps_the_rules() {
    use stat_kind::LIGHT;
    for (def, kind) in [
        (hat(0), GearKind::Hat),
        (face(), GearKind::Face),
        (sword(), GearKind::Weapon),
        (ring(), GearKind::Ring),
    ] {
        // No roll definitions, as the loot hats: the primary comes from the item type.
        let mut def = def;
        def.gear.as_mut().unwrap().rolls.clear();
        for seed in 0..200 {
            let piece = make(&def, &PieceSpec::default(), &[], seed, gear()).unwrap();
            let kinds = kinds(&piece);
            // The primary first, light second from Crystal on, then the dropped secondaries
            // alternating between the groups, none twice.
            assert_eq!(Some(kinds[0]), primary(def.item_type));
            let light = has_light(piece.rarity);
            assert_eq!(kinds.get(1) == Some(&LIGHT), light, "{kinds:?}");
            let secondaries = &kinds[1 + usize::from(light)..];
            assert_eq!(secondaries.len(), dropped_secondaries(kind, piece.rarity));
            assert_eq!(piece.secondaries, i64::try_from(secondaries.len()).unwrap());
            let groups = secondary_groups(kind, piece.rarity);
            for (place, stat) in secondaries.iter().enumerate() {
                assert!(groups[place % 2].contains(stat), "{kind:?} {place} {stat}");
            }
            let mut unique = kinds.clone();
            unique.sort();
            unique.dedup();
            assert_eq!(unique.len(), kinds.len());
            // Every 0-star value within trvd's range at level 0, and every amount within it at
            // the piece's level; the level from 0 to 5.
            for (roll, stat) in piece.rolls.iter().zip(&piece.stats) {
                let kind = StatKind {
                    stat: roll.stat,
                    op: roll.op,
                };
                let (low, high) = range(kind, def.item_type, piece.rarity, 0, gear());
                assert!((low..=high).contains(&roll.value));
                let (low, high) = range(kind, def.item_type, piece.rarity, piece.level, gear());
                assert!(stat.amount >= low * 0.9999 && stat.amount <= high * 1.0001);
            }
            assert!((0..=LEVEL_MAX).contains(&piece.level));
            assert!((0..=RARITY_MAX).contains(&piece.rarity));
        }
    }
}

#[test]
fn what_the_admin_gives_is_taken_and_checked() {
    use stat_kind::{
        ATTACK_SPEED, CRITICAL_DAMAGE, JUMP, LIGHT, MAGIC_FIND, MAXIMUM_HEALTH,
        MAXIMUM_HEALTH_PERCENT, MOVEMENT_SPEED, STABILITY,
    };
    let given = |kind, amount| GivenStat { kind, amount };
    let spec = |rarity, level, stats| PieceSpec {
        rarity: Some(rarity),
        level: Some(level),
        stats,
        look: None,
        unchecked: false,
    };
    // A Crystal1 hat at level 0: health 11,000 and critical damage 30, the official values
    // (data/gear_values.yaml); one of the second group and an amount given, the rest rolled.
    let piece = make(
        &hat(0),
        &spec(
            item_rarity::CRYSTAL1,
            0,
            vec![
                given(MAGIC_FIND, None),
                given(CRITICAL_DAMAGE, Some(30.0)),
                given(MAXIMUM_HEALTH, Some(11000.0)),
            ],
        ),
        &[],
        3,
        gear(),
    )
    .unwrap();
    let rolled = kinds(&piece);
    assert_eq!(
        &rolled[..4],
        [MAXIMUM_HEALTH, LIGHT, CRITICAL_DAMAGE, MAGIC_FIND]
    );
    assert_eq!(
        (piece.rolls[0].value, piece.rolls[2].value),
        (11000.0, 30.0)
    );
    // A Common hat takes the secondaries given, up to three: two of the first group, one of the
    // second.
    let three = make(
        &hat(0),
        &spec(
            item_rarity::COMMON,
            1,
            vec![
                given(STABILITY, None),
                given(ATTACK_SPEED, None),
                given(MOVEMENT_SPEED, None),
            ],
        ),
        &[],
        1,
        gear(),
    )
    .unwrap();
    assert_eq!(
        kinds(&three),
        [MAXIMUM_HEALTH, ATTACK_SPEED, STABILITY, MOVEMENT_SPEED]
    );
    assert_eq!(three.secondaries, 3);
    // The refusals.
    let refused =
        |rarity, stats| make(&hat(0), &spec(rarity, 0, stats), &[], 1, gear()).unwrap_err();
    assert!(matches!(
        refused(
            item_rarity::EPIC,
            vec![given(STABILITY, None), given(JUMP, None)]
        ),
        PieceRefusal::TooMany { .. }
    ));
    assert!(matches!(
        refused(
            item_rarity::EPIC,
            vec![given(stat_kind::MAGIC_DAMAGE, None)]
        ),
        PieceRefusal::NotRolled { .. }
    ));
    assert_eq!(
        refused(item_rarity::EPIC, vec![given(LIGHT, None)]),
        PieceRefusal::Light
    );
    assert_eq!(
        refused(
            item_rarity::EPIC,
            vec![given(JUMP, None), given(JUMP, None)]
        ),
        PieceRefusal::Twice(JUMP)
    );
    let amount = refused(item_rarity::COMMON, vec![given(MAXIMUM_HEALTH, Some(50.0))]);
    assert_eq!(
        amount,
        PieceRefusal::Amount {
            stat: MAXIMUM_HEALTH,
            low: 23.0,
            high: 23.0,
            rarity: "Common".into(),
            level: 0
        }
    );
    assert_eq!(
        amount.to_string(),
        "maximum_health must be from 23 to 23 at Common and level 0"
    );
    assert_eq!(
        refused(
            item_rarity::EPIC,
            vec![given(stat_kind::MAGIC_DAMAGE, None)]
        )
        .to_string()
        .split(';')
        .next(),
        Some("an Epic hat does not roll magic_damage")
    );
    assert_eq!(
        make(
            &hat(0),
            &spec(item_rarity::COMMON, 6, Vec::new()),
            &[],
            1,
            gear()
        ),
        Err(PieceRefusal::Level)
    );
    assert_eq!(
        make(&hat(0), &spec(32, 0, Vec::new()), &[], 1, gear()),
        Err(PieceRefusal::Rarity)
    );
    // The percent of health is a stat of its own.
    assert_eq!(MAXIMUM_HEALTH_PERCENT.name(), "maximum_health_percent");
    assert_eq!(StatKind::named("light"), Some(LIGHT));
}

#[test]
fn a_piece_that_is_not_loot_keeps_its_rarity_and_its_own_stats() {
    use stat_kind::{CRITICAL_HIT, JUMP, MAXIMUM_HEALTH, STABILITY};
    // Not a loot piece: its prefab's rarity, which a given one must match.
    let mut unique = hat(item_rarity::EPIC);
    unique.name_key = "$prefabs_equipment_zq_crown_name".into();
    assert!(!is_loot(&unique));
    let piece = make(&unique, &PieceSpec::default(), &[], 4, gear()).unwrap();
    assert_eq!(piece.rarity, item_rarity::EPIC);
    let spec = PieceSpec {
        rarity: Some(item_rarity::RARE),
        ..PieceSpec::default()
    };
    assert_eq!(
        make(&unique, &spec, &[], 4, gear()),
        Err(PieceRefusal::FixedRarity("Epic".into()))
    );
    // A prefab override wins over everything.
    let mut overridden = hat(0);
    overridden.rarity_override = item_rarity::RARE;
    assert_eq!(
        make(&overridden, &PieceSpec::default(), &[], 4, gear())
            .unwrap()
            .rarity,
        item_rarity::RARE
    );
    // Roll definitions beyond the primary are the piece's secondaries, as the prefab has them.
    let roll = |stat| StatRoll {
        stat,
        op: 1,
        boosts: 0,
        value: 0.0,
        top: 0.0,
    };
    unique.gear.as_mut().unwrap().rolls = vec![roll(7), roll(6)];
    let piece = make(&unique, &PieceSpec::default(), &[], 4, gear()).unwrap();
    assert_eq!(kinds(&piece), [MAXIMUM_HEALTH, CRITICAL_HIT, STABILITY]);
    let spec = PieceSpec {
        stats: vec![GivenStat {
            kind: JUMP,
            amount: None,
        }],
        ..PieceSpec::default()
    };
    assert!(matches!(
        make(&unique, &spec, &[], 4, gear()),
        Err(PieceRefusal::Fixed(_))
    ));
}

#[test]
fn a_loot_piece_takes_a_look_of_its_type_or_the_one_given() {
    let look = |blueprint: &str| Appearance {
        blueprint: blueprint.into(),
        name_key: format!("${blueprint}_name"),
        description_key: String::new(),
        appearance_type: 1,
        tags: Vec::new(),
        prefab: String::new(),
    };
    let looks = [look("zq_hat_a.blueprint"), look("zq_hat_b.blueprint")];
    let piece = make(&hat(0), &PieceSpec::default(), &looks, 9, gear()).unwrap();
    assert!(looks.contains(piece.look.as_ref().unwrap()));
    let spec = PieceSpec {
        look: Some(looks[1].clone()),
        ..PieceSpec::default()
    };
    assert_eq!(
        make(&hat(0), &spec, &looks, 9, gear())
            .unwrap()
            .look
            .as_ref(),
        Some(&looks[1])
    );
    // A piece that is not loot keeps its own look.
    let mut unique = hat(0);
    unique.name_key = "$prefabs_equipment_zq_crown_name".into();
    assert_eq!(
        make(&unique, &PieceSpec::default(), &looks, 9, gear())
            .unwrap()
            .look,
        None
    );
}

#[test]
fn the_override_takes_what_the_rules_refuse() {
    use stat_kind::{MAGIC_DAMAGE, MAXIMUM_HEALTH};
    let spec = |unchecked| PieceSpec {
        rarity: Some(item_rarity::CRYSTAL1),
        level: Some(0),
        stats: vec![
            GivenStat {
                kind: MAXIMUM_HEALTH,
                amount: Some(1_000_000.0),
            },
            GivenStat {
                kind: MAGIC_DAMAGE,
                amount: Some(7.0),
            },
        ],
        look: None,
        unchecked,
    };
    // A hat rolls no magic damage, and the health is far past its range.
    assert!(make(&hat(0), &spec(false), &[], 3, gear()).is_err());
    let piece = make(&hat(0), &spec(true), &[], 3, gear()).unwrap();
    let amount = |kind: StatKind| {
        piece
            .rolls
            .iter()
            .find(|roll| roll.stat == kind.stat && roll.op == kind.op)
            .map(|roll| roll.value)
    };
    assert_eq!(amount(MAXIMUM_HEALTH), Some(1_000_000.0));
    assert_eq!(amount(MAGIC_DAMAGE), Some(7.0));
}

#[test]
fn a_new_crystal_piece_rolls_the_official_light_and_a_mystic2_one_trvds() {
    use stat_kind::LIGHT;
    // data/gear_values.yaml (OBSERVED): each row's 5-star value over its 0-star one is forge.yaml's
    // star gain wherever it has one, as it has for every Light row.
    let gains = &crate::forge::ForgeData::builtin().star_gain;
    for row in GearValues::builtin().rows.iter() {
        let gain = gains.of(row.kind(), row.rarity);
        assert!(gain.is_some() || row.stat != LIGHT.stat, "{row:?}");
        if let (Some(gain), Some(high)) = (gain, row.high) {
            assert!((high / row.low - gain).abs() < 1e-4, "{row:?}");
        }
    }
    // A Crystal1 weapon's Light is 100 at 0 stars and 400 at 5, a Crystal3 ring's 175 and 250,
    // on every piece: no spread. At 2 stars it is two fifths of the way.
    for (def, rarity, low, high) in [
        (sword(), item_rarity::CRYSTAL1, 100.0, 400.0),
        (ring(), item_rarity::CRYSTAL3, 175.0, 250.0),
    ] {
        for seed in 0..20 {
            let piece = roll(&def, rarity, 2, seed, gear()).unwrap();
            let light = &piece.rolls[1];
            assert_eq!((light.stat, light.op), (LIGHT.stat, LIGHT.op));
            assert_eq!((light.value, light.top), (low, high));
            let at_two = low + (high - low) * 0.4;
            assert!((piece.stats[1].amount - at_two).abs() < 0.01);
        }
    }
    // Two boosts at 5 stars: 1.3 times 400.
    let mut boosted = roll(&sword(), item_rarity::CRYSTAL1, 5, 1, gear()).unwrap();
    boosted.rolls[1].boosts = 2;
    boosted.restat();
    assert!((boosted.stats[1].amount - 520.0).abs() < 0.01);
    // Mystic2 has no row: tuning's 5 a tier (29 tiers, the top tenth) and its 1.5 star gain.
    let mystic = roll(&sword(), item_rarity::MYSTIC2, 0, 3, gear()).unwrap();
    let light = &mystic.rolls[1];
    assert_eq!(light.stat, LIGHT.stat);
    assert!((130.5..=145.0).contains(&light.value), "{}", light.value);
    assert!((light.top / light.value - 1.5).abs() < 1e-5);
}

#[test]
fn a_new_stellar3_weapon_rolls_the_official_values_and_a_stored_one_keeps_its_own() {
    use crate::EntityIds;
    use crate::inventory::{Item, ItemData, row_data, row_item};
    use stat_kind::{ATTACK_SPEED, CRITICAL_HIT, PHYSICAL_DAMAGE};
    let mut sword = sword();
    if let Some(gear) = sword.gear.as_mut() {
        gear.rolls[0].stat = PHYSICAL_DAMAGE.stat;
    }
    // data/gear_values.yaml (OBSERVED): a Stellar3 weapon's physical damage is 4,331 at 0 stars and
    // 4,381 at 5, its critical hit 31 and attack speed 22 at every star.
    let given = |kind| GivenStat { kind, amount: None };
    let spec = PieceSpec {
        rarity: Some(item_rarity::STELLAR3),
        level: Some(5),
        stats: vec![given(CRITICAL_HIT), given(ATTACK_SPEED)],
        ..PieceSpec::default()
    };
    for seed in 0..10 {
        let piece = make(&sword, &spec, &[], seed, gear()).unwrap();
        let rolls: Vec<_> = piece
            .rolls
            .iter()
            .map(|roll| (roll.stat, roll.value, roll.top))
            .collect();
        let want = [(0, 4331.0, 4381.0), (15, 22.0, 22.0), (7, 31.0, 31.0)];
        assert_eq!(rolls, want);
        let amounts: Vec<f32> = piece.stats.iter().map(|stat| stat.amount).collect();
        assert_eq!(amounts, [4381.0, 22.0, 31.0]);
    }
    // A Stellar3 weapon stored with trvd's old values reads back with its own rolls and amounts:
    // a load never restats.
    let mut stored = roll(&sword, item_rarity::STELLAR3, 3, 1, gear()).unwrap();
    stored.rolls[0].value = 324.0;
    stored.rolls[0].top = 356.4;
    stored.restat();
    let item = Item {
        id: crate::EntityId(7),
        prefab: "equipment/zq_hat".into(),
        data: ItemData::Gear(stored.clone()),
        locked: None,
        decay: Vec::new(),
    };
    let row = row_data(&item, None).unwrap();
    let (mut loaded, _) = row_item(&item.prefab, row.as_ref(), &EntityIds::new(100)).unwrap();
    loaded
        .data
        .settle(&libretrv_content::tables::GemTiers::default());
    assert_eq!(loaded.data, ItemData::Gear(stored));
}

/// The admin's restat (D10): a Radiant hat stored with trvd's old health is raised to its row,
/// 5,266.2 at 0 stars and 5,290.8 at 5, in the store, its level and boosts kept. A dry run first
/// finds it and writes nothing, and a second run finds nothing more.
#[test]
fn restat_rescales_a_stored_radiant_hat_and_a_dry_run_changes_nothing() {
    use libretrv_content::tables::{GemTiers, ItemCatalog};
    use libretrv_store::{Actor, ItemHolder, ItemRow, Store};

    use super::restat::restat_stored;
    use crate::inventory::{Item, ItemData, row_data};

    let def = hat(item_rarity::RADIANT1);
    let mut old = roll(&def, item_rarity::RADIANT1, 3, 1, gear()).unwrap();
    old.rolls[0].value = 1_300.0;
    old.rolls[0].top = 1_430.0;
    old.restat();
    let item = Item {
        id: crate::EntityId(7),
        prefab: def.path.clone(),
        data: ItemData::Gear(old.clone()),
        locked: None,
        decay: Vec::new(),
    };
    let mut store = Store::open_in_memory().unwrap();
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let account = store.accounts().allow(admin, "zq-hat", None).unwrap().id;
    let row = ItemRow {
        container: 203,
        slot: 4,
        prefab: def.path.clone(),
        count: 1,
        data: row_data(&item, None).unwrap(),
    };
    store.items().write(account, &[row], &[]).unwrap();
    let catalog = ItemCatalog::from_items(vec![def.clone()]);
    let with = (&catalog, &GemTiers::default(), gear());
    let stored = |store: &mut Store| store.items().load(account).unwrap()[0].data.clone();
    let before = stored(&mut store);

    let found = restat_stored(&mut store, with, admin, false).unwrap();
    assert_eq!(found.len(), 1);
    let holder = ItemHolder::Account {
        account,
        container: 203,
    };
    assert_eq!((found[0].holder, found[0].slot), (holder, 4));
    // At 3 stars, three fifths of the way from the row's 0-star value to its 5-star one.
    let (stat, op, was, now) = found[0].stats[0];
    assert_eq!((stat, op, was), (2, 1, old.stats[0].amount));
    assert!(
        (now - (5266.2 + 0.6 * (5290.8 - 5266.2))).abs() < 0.05,
        "{now}"
    );
    assert_eq!(stored(&mut store), before, "a dry run writes nothing");

    restat_stored(&mut store, with, admin, true).unwrap();
    let after = stored(&mut store).unwrap();
    let ItemData::Gear(raised) = serde_json::from_value(after).unwrap() else {
        panic!("not gear");
    };
    let roll = &raised.rolls[0];
    assert!((roll.value - 5266.2).abs() < 0.01 && (roll.top - 5290.8).abs() < 0.05);
    assert_eq!((raised.level, raised.stats[0].amount), (3, now));
    let again = restat_stored(&mut store, with, admin, false).unwrap();
    assert!(again.is_empty(), "raised once");
}
