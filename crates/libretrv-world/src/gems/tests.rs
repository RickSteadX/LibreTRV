//! Choosing and making gems, on made-up gems and tiers.

use libretrv_content::tables::{
    Gem, GemLevel, GemStatRange, GemTier, GemTiers, ItemCatalog, ItemDef, WeightedStat, item_type,
};

use super::*;
use crate::gear::stat_kind::{
    CRITICAL_DAMAGE, CRITICAL_HIT, HEALTH_REGEN, MAGIC_DAMAGE, PHYSICAL_DAMAGE,
};
use crate::{BlockCatalog, BlockKey, ClassCatalog};

fn gem(path: &str, tier: i64) -> ItemDef {
    let weighted = |stat, weight| WeightedStat {
        stat,
        op: 1,
        weight,
    };
    ItemDef {
        item_type: item_type::GEM,
        gem: Some(Gem {
            tier,
            colours: vec![1],
            class: -1,
            level: -1,
            pool: vec![
                weighted(1, 0.5),
                weighted(0, 0.5),
                weighted(7, 0.25),
                weighted(22, 0.25),
                weighted(4, 0.0),
                weighted(1, 0.5),
            ],
            more: Vec::new(),
            augments: Vec::new(),
        }),
        ..ItemDef::new(path)
    }
}

fn content() -> WorldContent {
    let items = ItemCatalog::from_items(vec![
        gem("item/gem/small/blue_t1", 1),
        gem("item/gem/small/blue_t2", 2),
        gem("item/gem/small/opal_t11", 53),
        gem("item/gem/small/blue_t2_concat1", 2),
        gem("item/gem/large/blue_nova_stun_t109", 109),
        gem("item/gem/large/blue_shield_t109", 109),
        gem("item/gem/large/zq_test", 109),
    ]);
    let blocks = BlockCatalog::from_keys([BlockKey::path("placeable/block/zq_stone")]).unwrap();
    WorldContent::new(
        blocks,
        ClassCatalog::from_classes(&[libretrv_content::tables::ClassInfo {
            id: "zq".into(),
            display_key: None,
            display_name: None,
            is_variant: false,
        }])
        .unwrap(),
    )
    .with_items(items)
}

/// A tier of three stats and ten levels: physical and magic damage 10 to 20 (a step of 2),
/// critical hit and critical damage 1 to 2 (a step of 0.5); level 1 gives a stat and its list two
/// more, levels 5 and 10 a stat or a fraction, every other level a step.
fn tier() -> GemTier {
    let level = |level| GemLevel {
        rewards: vec![if level == 1 || level % 5 == 0 { 2 } else { 3 }],
        random: vec![(1.0, vec![2]); if level == 1 { 2 } else { 0 }],
        ..GemLevel::default()
    };
    let range = |stat, low, high, step| GemStatRange {
        stat,
        op: 1,
        low,
        high,
        step,
    };
    GemTier {
        highest_level: 10,
        stat_count: 3,
        ranges: vec![
            range(0, 10.0, 20.0, 2.0),
            range(1, 10.0, 20.0, 2.0),
            range(4, 5.0, 6.0, 1.0),
            range(7, 1.0, 2.0, 0.5),
            range(22, 1.0, 2.0, 0.5),
        ],
        levels: (1..=10).map(|at| (at, level(at))).collect(),
        ..GemTier::default()
    }
}

#[test]
fn a_gem_prefab_s_name_gives_its_element_ability_and_tier() {
    assert_eq!(
        GemName::of("item/gem/small/opal_t11"),
        Some(GemName {
            element: GemElement::Cosmic,
            ability: None,
            named_tier: 11
        })
    );
    assert_eq!(
        GemName::of("item/gem/large/red_nova_stun_t110"),
        Some(GemName {
            element: GemElement::Fire,
            ability: Some("nova_stun".into()),
            named_tier: 110
        })
    );
    for not_one in [
        "item/gem/small/blue_t2_concat1",
        "item/gem/large/blue_noah_test",
        "item/gem/large/prismatic_mastery_t150",
        "item/gem/small/blue_nova_t2",
        "item/gem/large/blue_t109",
    ] {
        assert_eq!(GemName::of(not_one), None, "{not_one}");
    }
}

#[test]
fn a_choice_picks_among_the_gems_that_fit_it() {
    let content = content();
    let choose =
        |choice: GemChoice, seed| content.pick_gem(&choice, seed).map(|def| def.path.as_str());
    // Everything rolled: always one of the named gems.
    for seed in 0..50 {
        let path = choose(GemChoice::default(), seed).unwrap();
        assert!(GemName::of(path).is_some(), "{path}");
    }
    // Plain water at tier 2; cosmic at the tier its name gives or its own.
    let plain = |element, tier| GemChoice {
        element: Some(element),
        empowered: Some(false),
        tier: Some(tier),
        ..GemChoice::default()
    };
    assert_eq!(
        choose(plain(GemElement::Water, 2), 1),
        Ok("item/gem/small/blue_t2")
    );
    assert_eq!(
        choose(plain(GemElement::Cosmic, 11), 1),
        Ok("item/gem/small/opal_t11")
    );
    assert_eq!(
        choose(plain(GemElement::Cosmic, 53), 1),
        Ok("item/gem/small/opal_t11")
    );
    // An ability makes it empowered.
    let stun = GemChoice {
        ability: Some("nova_stun".into()),
        ..GemChoice::default()
    };
    assert_eq!(choose(stun, 3), Ok("item/gem/large/blue_nova_stun_t109"));
    // The refusals.
    assert_eq!(
        choose(plain(GemElement::Fire, 1), 1),
        Err(GemRefusal::NoGem("fire plain at tier 1".into()))
    );
    let unknown = GemChoice {
        element: Some(GemElement::Water),
        ability: Some("zq_nothing".into()),
        ..GemChoice::default()
    };
    assert_eq!(
        choose(unknown, 1),
        Err(GemRefusal::Ability {
            ability: "zq_nothing".into(),
            abilities: "nova_stun, shield".into()
        })
    );
    let plain_ability = GemChoice {
        empowered: Some(false),
        ability: Some("nova_stun".into()),
        ..GemChoice::default()
    };
    assert_eq!(choose(plain_ability, 1), Err(GemRefusal::AbilityOfPlain));
}

#[test]
fn a_gem_rolls_its_stats_by_weight_and_takes_each_level_s_rewards() {
    let def = gem("item/gem/small/blue_t1", 1);
    let record = tier();
    for seed in 0..100 {
        let made = make(&def, 1, Some(&record), &GemSpec::default(), seed).unwrap();
        assert_eq!(made.tier, 1);
        assert!((1..=10).contains(&made.level));
        // Three stats, none twice, one damage, never the one of weight 0.
        let mut stats: Vec<i64> = made.stats.iter().map(|stat| stat.stat).collect();
        stats.sort_unstable();
        assert!(stats == [0, 7, 22] || stats == [1, 7, 22], "{stats:?}");
        // All three at level 1, so a step a roll at each level but 5 and 10, and a fraction
        // more at those; each amount its roll's value.
        let level = usize::try_from(made.level).unwrap();
        let ups = || made.rolls.iter().flat_map(|roll| &roll.ups);
        let count = |sign: f32| ups().filter(|up| up.signum() == sign).count();
        let (steps, fractions) = (level - 1 - level / 5, 3 + level / 5);
        assert_eq!((count(-1.0), count(1.0)), (3 * steps, fractions));
        for (stat, roll) in made.stats.iter().zip(&made.rolls) {
            assert_eq!((stat.stat, stat.amount), (roll.stat, roll.value()));
        }
    }
}

#[test]
fn a_gem_takes_what_the_admin_gives_and_checks_it() {
    let def = gem("item/gem/small/blue_t1", 1);
    let record = tier();
    let spec = |level, stats| GemSpec {
        level: Some(level),
        stats,
        unchecked: false,
    };
    let given = |kind, amount| GivenStat { kind, amount };
    // Critical damage at 3 (2 and two steps at level 3); the other two rolled.
    let made = make(
        &def,
        1,
        Some(&record),
        &spec(3, vec![given(CRITICAL_DAMAGE, Some(3.0))]),
        5,
    )
    .unwrap();
    assert_eq!(made.level, 3);
    assert_eq!(made.stats.len(), 3);
    assert_eq!(
        (made.stats[0].stat, made.stats[0].amount),
        (CRITICAL_DAMAGE.stat, 3.0)
    );
    // The refusals.
    let refused = |level, stats| make(&def, 1, Some(&record), &spec(level, stats), 5).unwrap_err();
    assert_eq!(
        refused(11, Vec::new()),
        GemRefusal::Level {
            tier: 1,
            highest: 10
        }
    );
    assert_eq!(
        refused(1, vec![given(HEALTH_REGEN, None)]).to_string(),
        "this gem does not roll health_regen; it rolls magic_damage, physical_damage, critical_hit, \
         critical_damage"
    );
    assert_eq!(
        refused(1, vec![given(CRITICAL_HIT, Some(2.5))]),
        GemRefusal::Amount {
            stat: CRITICAL_HIT,
            low: 1.0,
            high: 2.0,
            tier: 1,
            level: 1
        }
    );
    assert_eq!(
        refused(
            1,
            vec![given(MAGIC_DAMAGE, None), given(MAGIC_DAMAGE, None)]
        ),
        GemRefusal::Twice(MAGIC_DAMAGE)
    );
    assert_eq!(
        refused(
            1,
            vec![given(MAGIC_DAMAGE, None), given(PHYSICAL_DAMAGE, None)]
        ),
        GemRefusal::BothDamages
    );
    assert_eq!(
        make(&def, 7, None, &GemSpec::default(), 1),
        Err(GemRefusal::Tier(7))
    );
    assert_eq!(
        make(
            &ItemDef::new("item/zq_potion"),
            1,
            Some(&record),
            &GemSpec::default(),
            1
        ),
        Err(GemRefusal::NotGem)
    );
    let _ = GemTiers::default();
}

#[test]
fn the_override_takes_a_gem_as_given() {
    let def = gem("item/gem/small/blue_t1", 1);
    let record = tier();
    let spec = |unchecked| GemSpec {
        level: Some(11),
        stats: vec![
            GivenStat {
                kind: CRITICAL_HIT,
                amount: Some(250.0),
            },
            GivenStat {
                kind: HEALTH_REGEN,
                amount: Some(40.0),
            },
        ],
        unchecked,
    };
    // Level 11 is past tier 1's highest, the amount past its range, and health regen not the
    // gem's: refused by the rules, taken under the override.
    assert!(make(&def, 1, Some(&record), &spec(false), 5).is_err());
    let made = make(&def, 1, Some(&record), &spec(true), 5).unwrap();
    assert_eq!(made.level, 11);
    let amount = |kind: StatKind| {
        made.stats
            .iter()
            .find(|stat| stat.stat == kind.stat && stat.op == kind.op)
            .map(|stat| stat.amount)
    };
    assert_eq!(amount(CRITICAL_HIT), Some(250.0));
    assert_eq!(amount(HEALTH_REGEN), Some(40.0));
}

/// The gem badges count the stats at 100 % of an empowered Stellar (or later) gem at its tier's
/// highest level, and nothing of any other gem.
#[test]
fn the_gem_badges_count_full_stats_of_a_highest_level_empowered_stellar_gem() {
    use crate::inventory::{GemData, GemRoll};
    use libretrv_content::tables::item_rarity::{CRYSTAL1, RADIANT3, STELLAR1, STELLAR3};

    let tiers = GemTiers {
        tiers: [(2, tier()), (109, tier())].into(),
    };
    let content = content().with_gem_tiers(tiers);
    let def = content.items.get("item/gem/large/zq_test").unwrap();
    let roll = |up| GemRoll {
        stat: 0,
        op: 1,
        ups: vec![up, -1.0, 1.0],
        low: 0.0,
        high: 1.0,
    };
    let gem = |tier, level, rarity, ups: [f32; 3]| GemData {
        tier,
        level,
        rolls: ups.map(roll).to_vec(),
        rarity,
        ..GemData::default()
    };
    let counted = |gem: GemData| counts_full(&gem, def, &content);
    assert_eq!(
        counted(gem(109, 10, Some(STELLAR1), [1.0, 1.0, 0.5])),
        (2, false)
    );
    assert_eq!(counted(gem(109, 10, Some(STELLAR3), [1.0; 3])), (3, true));
    assert_eq!(counted(gem(109, 10, Some(CRYSTAL1), [1.0; 3])), (3, true));
    // Below the highest level, a plain gem, a Radiant one, one of its prefab's rarity (none here).
    assert_eq!(counted(gem(109, 9, Some(STELLAR1), [1.0; 3])), (0, false));
    assert_eq!(counted(gem(2, 10, Some(STELLAR1), [1.0; 3])), (0, false));
    assert_eq!(counted(gem(109, 10, Some(RADIANT3), [1.0; 3])), (0, false));
    assert_eq!(counted(gem(109, 10, None, [1.0; 3])), (0, false));
}
