use std::collections::BTreeMap;

use super::*;

fn slot(min_tier: i64, max_tier: i64, unlock_level: i64, colour: i64) -> GemSlot {
    GemSlot {
        min_tier,
        max_tier,
        unlock_level,
        needs_unlock: false,
        colour,
    }
}

fn gem(colours: Vec<i64>, class: i64, augments: &[&str]) -> Gem {
    Gem {
        tier: 3,
        colours,
        class,
        level: -1,
        pool: Vec::new(),
        more: Vec::new(),
        augments: augments.iter().map(|a| (*a).to_owned()).collect(),
    }
}

#[test]
fn the_check_refuses_as_the_client_does_in_its_order() {
    let normal = slot(0, 99, 5, 1);
    let blue = gem(vec![1], -1, &[]);
    assert_eq!(check(&normal, &blue, 3, 7, 5, &[], &[]), Ok(()));
    // Locked comes first, even for a gem that fits nothing else.
    let red_bound = gem(vec![0], 2, &[]);
    assert_eq!(
        check(&normal, &red_bound, 300, 7, 4, &[], &[]),
        Err(SocketRefusal::SlotLocked)
    );
    assert_eq!(
        check(&normal, &red_bound, 3, 7, 5, &[], &[]),
        Err(SocketRefusal::WrongClass)
    );
    assert_eq!(
        check(&normal, &gem(vec![0], 7, &[]), 3, 7, 5, &[], &[]),
        Err(SocketRefusal::WrongColour)
    );
    // A slot of any colour takes any gem.
    assert_eq!(
        check(
            &slot(0, 99, 1, -1),
            &gem(vec![0], -1, &[]),
            3,
            7,
            5,
            &[],
            &[]
        ),
        Ok(())
    );
    // Tiers: an empowered gem in a normal slot, a plain one in an empowered slot.
    assert_eq!(
        check(&normal, &blue, 110, 7, 5, &[], &[]),
        Err(SocketRefusal::NeedsEmpoweredSlot)
    );
    assert_eq!(
        check(&slot(100, 999, 1, 1), &blue, 3, 7, 5, &[], &[]),
        Err(SocketRefusal::NeedsNormalSlot)
    );
}

#[test]
fn a_power_the_player_has_is_refused_unless_its_own_gem_is_replaced() {
    let empowered = slot(100, 999, 1, 1);
    let swap = gem(vec![1], -1, &["abilities/gems/zq_swap"]);
    let held = "abilities/gems/zq_swap".to_owned();
    let other = "abilities/gems/zq_other".to_owned();
    assert_eq!(check(&empowered, &swap, 110, 7, 5, &[&other], &[]), Ok(()));
    assert_eq!(
        check(&empowered, &swap, 110, 7, 5, &[&other, &held], &[]),
        Err(SocketRefusal::DuplicatePower)
    );
    // Replacing the gem that gives it.
    assert_eq!(
        check(
            &empowered,
            &swap,
            110,
            7,
            5,
            &[&held],
            std::slice::from_ref(&held)
        ),
        Ok(())
    );
    // A plain gem has no power to repeat.
    assert_eq!(
        check(&empowered, &gem(vec![1], -1, &[]), 110, 7, 5, &[&held], &[]),
        Ok(())
    );
}

#[test]
fn the_gem_power_rank_counts_the_tier_each_roll_each_fraction_and_each_level_step() {
    // Tier 3's keys and their power ranks in 103-457: Stat 0, UpgradeMin 16, UpgradeMax 21,
    // UpgradeFixed 1, the tier's own 0.
    let tier = GemTier {
        power_rank_keys: [604, 609, 610, 611, 604],
        ..GemTier::default()
    };
    let ranks = PowerRankTable {
        rows: BTreeMap::from([(604, 0), (609, 16), (610, 21), (611, 1)]),
    };
    assert_eq!(gem_power_rank(&tier, &ranks, &[], 0.0), 0);
    // Three rolls and one float of 1.0: 21, as the rig's gem window showed.
    assert_eq!(gem_power_rank(&tier, &ranks, &[&[1.0], &[], &[]], 0.0), 21);
    // Each roll's own key, a fraction from UpgradeMin to UpgradeMax and a step UpgradeFixed.
    let keyed = PowerRankTable {
        rows: BTreeMap::from([(604, 5), (609, 16), (610, 21), (611, 1)]),
    };
    let rolls: [&[f32]; 2] = [&[0.5, -1.0, -1.0], &[1.0]];
    // The first roll's 5 + 18.5 + 2 truncated.
    assert_eq!(
        gem_power_rank(&tier, &keyed, &rolls, 0.0),
        5 + 25 + (5 + 21)
    );
    // A tier whose keys the table lacks counts nothing.
    assert_eq!(
        gem_power_rank(&GemTier::default(), &ranks, &[&[1.0]], 0.0),
        0
    );
}
