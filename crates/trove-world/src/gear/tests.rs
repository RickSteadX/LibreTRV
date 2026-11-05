//! The equip check and the rolls, on made-up items.

use trove_content::tables::{
    Appearance, ClassGear, Equip, Gear, ItemDef, StatRoll, item_rarity, item_type,
};

use crate::inventory::GearData;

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
    // Maximum health: 100 a tier; a Shadow1 piece (tier 8) has a 0-star value of 720 to 800, and
    // a 5-star value its star gain times that (forge.yaml's, else tuning's 1.5).
    let def = hat(0);
    let gains = &crate::forge::ForgeData::builtin().star_gain;
    let gain = gains.of(stat_kind::MAXIMUM_HEALTH, item_rarity::SHADOW1);
    let rolled = roll(&def, item_rarity::SHADOW1, 2, 7, gear()).unwrap();
    assert_eq!((rolled.rarity, rolled.level), (item_rarity::SHADOW1, 2));
    // The primary and the two secondaries a Shadow piece drops with, 0x100 field 3 counting them.
    assert_eq!((rolled.rolls.len(), rolled.secondaries), (3, 2));
    let first = &rolled.rolls[0];
    assert_eq!((first.stat, first.op, first.boosts), (2, 1, 0));
    assert!((720.0..=800.0).contains(&first.value), "{}", first.value);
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
        roll(&def, item_rarity::SHADOW1, 2, 7, gear()),
        Some(rolled.clone())
    );
    assert_ne!(roll(&def, item_rarity::SHADOW1, 2, 8, gear()), Some(rolled));
    assert_eq!(roll(&def, 0, 9, 1, gear()).unwrap().level, 5);
    // An item that is no gear has nothing to roll.
    assert_eq!(roll(&ItemDef::new("item/zq_potion"), 0, 0, 1, gear()), None);
}

#[test]
fn a_new_roll_takes_its_stats_official_star_gain() {
    // A Crystal5 hat's maximum health: its 5-star value over its 0-star one is the goldens' for
    // that stat at Crystal5 (forge.yaml); at Radiant3, where they show none, 1.5 (tuning's).
    let gains = &crate::forge::ForgeData::builtin().star_gain;
    let health = stat_kind::MAXIMUM_HEALTH;
    assert_eq!(gains.of(health, item_rarity::RADIANT3), None);
    let crystal = gains.of(health, item_rarity::CRYSTAL5).unwrap();
    for (rarity, gain) in [
        (item_rarity::CRYSTAL5, crystal),
        (item_rarity::RADIANT3, 1.5),
    ] {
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
            // Every 0-star value within troved's range at level 0, and every amount within it at
            // the piece's level; the level from 0 to 5.
            for (roll, stat) in piece.rolls.iter().zip(&piece.stats) {
                let kind = StatKind {
                    stat: roll.stat,
                    op: roll.op,
                };
                let (low, high) = range(kind, piece.rarity, 0, gear());
                assert!((low..=high).contains(&roll.value));
                let (low, high) = range(kind, piece.rarity, piece.level, gear());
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
    // A Crystal1 hat at level 0: health 2,300 tops, critical damage 23; one of the second group
    // and an amount given, the rest rolled.
    let piece = make(
        &hat(0),
        &spec(
            item_rarity::CRYSTAL1,
            0,
            vec![
                given(MAGIC_FIND, None),
                given(CRITICAL_DAMAGE, Some(22.5)),
                given(MAXIMUM_HEALTH, Some(2200.0)),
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
    assert_eq!((piece.rolls[0].value, piece.rolls[2].value), (2200.0, 22.5));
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
            low: 90.0,
            high: 100.0,
            rarity: "Common".into(),
            level: 0
        }
    );
    assert_eq!(
        amount.to_string(),
        "maximum_health must be from 90 to 100 at Common and level 0 (troved's ranges)"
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
