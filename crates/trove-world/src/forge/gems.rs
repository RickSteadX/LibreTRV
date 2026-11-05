//! What the Gem Forge does to a gem (gear upgrade design section 7.2): which types it allows on
//! the roll the window names (FACT, 0x2D2's rule, `FUN_140682660`) and what each changes. A
//! changed roll's amount then follows from its fractions and steps ([`GemRoll::value`]). The Gems
//! tab's level-up (section 7.4) is a try that may fail ([`level`]); its tier-up (section 7.5) is
//! sure ([`tier_up`]).
//!
//! The window counts the rolls in 0x2D2 field 5's order, which is the gem's stats' as troved sends
//! them ([`roll_at`]); a stat without a roll (an admin's override) allows nothing.

use trove_content::tables::{
    GemTier, ItemDef, Material, gem_tier_upgrade, gem_upgrade_cost, gem_upgrade_result,
    upgrade_type,
};

use super::{ForgeData, GemChance, UpgradeRequest};
use crate::WorldContent;
use crate::gear::stat_kind::LIGHT;
use crate::gear::{Dice, StatKind};
use crate::gems::weighted;
use crate::inventory::{GemData, GemRoll};

/// The karma bar: a gem whose karma fills it succeeds at its next try (FACT, the constant at
/// `0x141357428` the window shows it against; its text "Guarantees a successful upgrade if the
/// bar fills up").
const KARMA_BAR: i64 = 125;

/// The foci Improve Stat takes one of (FACT, the window's fixed options at `0x141328650`).
const FOCI: [&str; 3] = [
    "item/gem/booster/augment1",
    "item/gem/booster/augment2",
    "item/gem/booster/augment3",
];

/// Reroll Stat's option, which the tier's cost holds (FACT, the same options).
pub(super) const CHAOS_SPARK: &str = "item/gem/booster/chaosspark";

/// Move Boost's option, which the station's cost holds (FACT, the same options).
pub(super) const CHAOS_FLARE: &str = "item/gem/booster/chaosflare";

/// The share of a range the focus `booster` adds to each fraction, its 0x2DE field 5; `None` for
/// no focus of the window's.
pub(super) fn focus(booster: &str, content: &WorldContent) -> Option<f32> {
    let def = content
        .items
        .get(booster)
        .filter(|_| FOCI.contains(&booster))?;
    Some(def.booster?.augment)
}

/// Whether `gem` of `def` allows the request's type: a level-up below its tier's highest level; a
/// tier-up at it, when the next tier exists and the tier's record lets it go there; on the roll it
/// names, Improve Stat while the roll's amount is below its high (f9); Reroll Stat
/// on a roll other than light while the gem holds fewer stats than its pool lists (troved reads
/// the pool's field 1 alone, `Gem::pool`) and one is left to draw ([`rerolls`], ours); Move Boost
/// on a roll of more than one fraction (f5) with another roll to take it (ours); false for the
/// types troved does not forge.
pub(super) fn allows(
    gem: &GemData,
    def: &ItemDef,
    request: &UpgradeRequest<'_>,
    content: &WorldContent,
) -> bool {
    if request.upgrade == upgrade_type::ADD_GEM_QUALITY {
        let highest = content.gem_tiers.highest_level(gem.tier);
        return highest.is_some_and(|highest| gem.level < highest);
    }
    if request.upgrade == upgrade_type::UPGRADE_GEM_TIER {
        let goes = [gem_tier_upgrade::MAX_TIER, gem_tier_upgrade::INCREMENT_TIER];
        let at_top = |tier: &GemTier| gem.level >= tier.highest_level;
        let tier = content.gem_tiers.get(gem.tier);
        let next = content.gem_tiers.get(gem.tier + 1);
        return next.is_some() && tier.is_some_and(|t| at_top(t) && goes.contains(&t.tier_up.0));
    }
    let Some((named, at)) = roll_at(gem, request.arg) else {
        return false;
    };
    let roll = &gem.rolls[at];
    match request.upgrade {
        upgrade_type::ADD_GEM_STAT_BONUS => gem.stats[named].amount < roll.high,
        upgrade_type::RESELECT_GEM_STATS => {
            let listed = def.gem.as_ref().map_or(0, |made| made.pool.len());
            roll.stat != LIGHT.stat
                && gem.stats.len() < listed
                && !rerolls(gem, def, at, content).is_empty()
        }
        upgrade_type::MOVE_GEM_UPGRADE => roll.fractions() > 1 && gem.rolls.len() > 1,
        _ => false,
    }
}

/// `request`'s upgrade, which `gem` of `def` allows ([`allows`]), done to it: Improve Stat raises
/// each fraction of the roll by the focus's share, at most to 1 (INFERRED: the shown percent rises
/// by the share); Reroll Stat gives the roll a stat of [`rerolls`] drawn from `dice` by weight, its
/// fractions and steps kept (ours: what was paid for keeps its worth); Move Boost moves the roll's
/// last fraction to another roll drawn from `dice` (ours: the request names only the source). Each
/// changed roll's range and amount follow ([`restat`]).
pub(super) fn apply(
    gem: &mut GemData,
    def: &ItemDef,
    request: &UpgradeRequest<'_>,
    dice: &mut Dice,
    content: &WorldContent,
) {
    let (Some((named, at)), Some(tier)) =
        (roll_at(gem, request.arg), content.gem_tiers.get(gem.tier))
    else {
        return;
    };
    match request.upgrade {
        upgrade_type::ADD_GEM_STAT_BONUS => {
            let share = focus(request.booster, content).unwrap_or_default();
            for up in gem.rolls[at].ups.iter_mut().filter(|up| **up >= 0.0) {
                *up = (*up + share).min(1.0);
            }
            restat(gem, at, tier);
        }
        upgrade_type::RESELECT_GEM_STATS => {
            let pool = rerolls(gem, def, at, content);
            let Some(&(new, _)) = weighted(&pool, dice).and_then(|index| pool.get(index)) else {
                return;
            };
            let (stat, roll) = (&mut gem.stats[named], &mut gem.rolls[at]);
            (stat.stat, stat.op, roll.stat, roll.op) = (new.stat, new.op, new.stat, new.op);
            restat(gem, at, tier);
        }
        upgrade_type::MOVE_GEM_UPGRADE => {
            let others: Vec<usize> = (0..gem.rolls.len()).filter(|&to| to != at).collect();
            let ups = &mut gem.rolls[at].ups;
            let last = ups.iter().rposition(|up| *up >= 0.0);
            let (Some(&to), Some(last)) = (dice.pick(&others), last) else {
                return;
            };
            let moved = ups.remove(last);
            gem.rolls[to].ups.push(moved);
            restat(gem, at, tier);
            restat(gem, to, tier);
        }
        _ => {}
    }
}

/// What a try at `gem`'s next level costs (FACT, `FUN_140682c20`; design section 7.4): the dust
/// and the amber of `def`'s first colour its level record asks, each less `efficiency` percent of
/// it rounded down, then the record's materials, and the booster named (ours: a boosted try is
/// not free); nothing at the highest level.
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
pub(super) fn level_cost(
    gem: &GemData,
    def: &ItemDef,
    booster: &str,
    efficiency: f32,
    content: &WorldContent,
) -> Vec<Material> {
    let tier = content.gem_tiers.get(gem.tier);
    let Some(level) = tier.and_then(|tier| tier.levels.get(&(gem.level + 1))) else {
        return Vec::new();
    };
    let colour = def.gem.as_ref().and_then(|made| made.colours.first());
    let colours = colour.and_then(|colour| content.gem_dusts.of(*colour));
    let (dust, amber) = colours.cloned().unwrap_or_default();
    let asks = |kind| [kind, gem_upgrade_cost::DUST_AND_AMBER].contains(&level.cost);
    let less = |count: i64| count - (count as f64 * f64::from(efficiency) * 0.01) as i64;
    let mut cost = Vec::new();
    for (prefab, count, kind) in [
        (dust, level.dust, gem_upgrade_cost::DUST),
        (amber, level.amber, gem_upgrade_cost::AMBER),
    ] {
        if asks(kind) {
            let count = less(count).max(0);
            cost.push(Material { prefab, count });
        }
    }
    cost.extend(level.materials.iter().cloned());
    if !booster.is_empty() {
        let prefab = booster.to_owned();
        cost.push(Material { prefab, count: 1 });
    }
    cost
}

/// A try at `gem`'s next level, its cost taken (design section 7.4; the owner's answer of
/// 2026-11-04, the game's odds), and its `KGemUpgradeResult`: it succeeds at the level's chance
/// times the booster's 0x2DE field 2, or always where data/forge.yaml says so or once the karma
/// bar is full. A success reaches the level, goes on to the next at the level's chance of that
/// times the booster's field 1 (GreatSuccess; INFERRED, the readings), and empties the bar (ours, a
/// pity counter); a failure fills the bar by forge.yaml's karma per failure.
pub(super) fn level(
    gem: &mut GemData,
    def: &ItemDef,
    booster: &str,
    dice: &mut Dice,
    content: &WorldContent,
) -> i64 {
    let tier = content.gem_tiers.get(gem.tier);
    let next = tier.and_then(|tier| Some((tier, tier.levels.get(&(gem.level + 1))?)));
    let Some((tier, next)) = next else {
        return gem_upgrade_result::FAILURE;
    };
    let rules = &ForgeData::builtin().gem_levels;
    let factors = content.items.get(booster).and_then(|def| def.booster);
    let (chance, double) = factors.map_or((1.0, 1.0), |b| (b.chance, b.double));
    let karma = gem.karma.unwrap_or_default();
    let sure = rules.chance == GemChance::Always || karma >= KARMA_BAR;
    if !sure && dice.unit() >= next.chance * chance {
        gem.karma = Some((karma + rules.karma_per_failure).min(KARMA_BAR));
        return gem_upgrade_result::FAILURE;
    }
    gem.karma = gem.karma.map(|_| 0);
    let twice = gem.level + 2 <= tier.highest_level && dice.unit() < next.double * double;
    for _ in 0..=usize::from(twice) {
        crate::gems::level_up(gem, def, tier, dice);
    }
    if twice {
        gem_upgrade_result::GREAT_SUCCESS
    } else {
        gem_upgrade_result::SUCCESS
    }
}

/// What `gem` going up a tier costs: its tier's converter (FACT, the record's field 9).
pub(super) fn converter<'c>(gem: &GemData, content: &'c WorldContent) -> &'c [Material] {
    let tier = content.gem_tiers.get(gem.tier);
    tier.map_or(&[][..], |tier| tier.converter.as_slice())
}

/// `gem`, which allows it ([`allows`]), a tier up (design section 7.5, INFERRED): the next tier, of
/// the rarity its tier's record names, its level and each roll's fractions and steps kept over
/// the next tier's ranges ([`restat`]); it keeps its prefab, as the record naming a rarity
/// suggests.
pub(super) fn tier_up(gem: &mut GemData, content: &WorldContent) {
    let tiers = &content.gem_tiers;
    let (Some(from), Some(to)) = (tiers.get(gem.tier), tiers.get(gem.tier + 1)) else {
        return;
    };
    gem.tier += 1;
    gem.rarity = Some(from.tier_up.1)
        .filter(|rarity| *rarity > 0)
        .or(gem.rarity);
    for at in 0..gem.rolls.len() {
        restat(gem, at, to);
    }
}

/// The place of the stat the window names `arg` among the gem's stats, and of its roll among its
/// rolls (module docs).
fn roll_at(gem: &GemData, arg: i64) -> Option<(usize, usize)> {
    let named = usize::try_from(arg).ok()?;
    let stat = gem.stats.get(named)?;
    let mut rolls = gem.rolls.iter();
    let at = rolls.position(|roll| roll.stat == stat.stat && roll.op == stat.op)?;
    Some((named, at))
}

/// The stats Reroll Stat may give roll `at` of `gem` of `def`, each with its weight (design section
/// 7.2): its pool's with a weight and a range at its tier (FACT weights; health regeneration's 0
/// fits WIKI "removed permanently"), but none the gem holds, the rerolled one included (WIKI "a
/// pool of stats that the gem does not previously have"), nor a variant of another one it holds
/// (data/forge.yaml's `gem_reroll`).
fn rerolls(
    gem: &GemData,
    def: &ItemDef,
    at: usize,
    content: &WorldContent,
) -> Vec<(StatKind, f32)> {
    let (Some(made), Some(tier)) = (def.gem.as_ref(), content.gem_tiers.get(gem.tier)) else {
        return Vec::new();
    };
    let kind = |stat, op| StatKind { stat, op };
    let rerolled = kind(gem.rolls[at].stat, gem.rolls[at].op);
    let held: Vec<StatKind> = gem
        .stats
        .iter()
        .map(|stat| kind(stat.stat, stat.op))
        .collect();
    let groups = &ForgeData::builtin().gem_reroll.variants;
    let barred = |new: &StatKind| {
        let variant = |of: &StatKind| groups.iter().any(|g| g.contains(of) && g.contains(new));
        held.contains(new) || held.iter().any(|of| *of != rerolled && variant(of))
    };
    crate::gems::pool(made, tier, barred)
}

/// Roll `at` of `gem` anew over its stat's range at `tier` from its fractions and steps
/// ([`GemRoll::of`]), and its stat's amount its value.
fn restat(gem: &mut GemData, at: usize, tier: &GemTier) {
    let roll = &mut gem.rolls[at];
    if let Some(range) = tier.range(roll.stat, roll.op) {
        *roll = GemRoll::of(range, std::mem::take(&mut roll.ups));
    }
    let named = gem.stats.iter_mut();
    for stat in named.filter(|stat| stat.stat == roll.stat && stat.op == roll.op) {
        stat.amount = roll.value();
    }
}
