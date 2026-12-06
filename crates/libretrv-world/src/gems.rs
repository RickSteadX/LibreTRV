//! Making a gem: which gem, its tier, level and stats, each given or rolled by the game's rules.
//!
//! The gems are the install's (FACT): `item/gem/small/<colour>_t<n>`, the plain gems, and
//! `item/gem/large/<colour>_<ability>_t<n>`, the empowered ones, each of an ability; the colours
//! red (fire), blue (water), yellow (air) and opal (cosmic). A gem's prefab names the stats it may
//! roll with their weights (`Gem::pool`, 0x2D2 field 3) and its tier (0x2D2 field 0); the tier's
//! record names each stat's range, how many stats a gem holds and what each level gives
//! (`GemTier`). INFERRED, how the official server used them (the forms OBSERVED on every gem of the
//! goldens): from level 1 to the gem's, each level's rewards, and level 1's random list, add a stat
//! with one fraction of its range while the gem holds fewer than the count, else a fraction to a
//! random stat, or a step to every stat ([`GemRoll`]); a stat is drawn by weight without one twice
//! and with one damage at most, physical or magic (OBSERVED: none of the goldens' gems had both,
//! docs/research/gear-items.md section 5.2). What the admin gives is taken, checked against these
//! ([`GemRefusal`]); the rest is rolled.

use libretrv_content::tables::{
    GemTier, ItemDef, Modifier, WeightedStat, gem_level_reward as reward, item_rarity,
};

use crate::WorldContent;
use crate::gear::stat_kind::{MAGIC_DAMAGE, PHYSICAL_DAMAGE};
use crate::gear::{Dice, GivenStat, StatKind};
use crate::inventory::{GemData, GemRoll};

/// The tiers of the empowered gems: from 100 (FACT 103-475, theirs are 109 to 112 and 120 to 123,
/// the plain gems' below 100).
const EMPOWERED: std::ops::RangeFrom<i64> = 100..;

/// What the gem badges count of `gem` of `def` (`GemStatsFullyUpgraded` and `GemsFullyUpgraded`:
/// FACT, "Empowered Gem Stats Fully Upgraded" and "Fully upgrade {0}/{1} max level Stellar Gem
/// stats to 100%"): its rolled stats whose every fraction is 1, and whether all of its stats are,
/// for an empowered gem at its tier's highest level, of Stellar rarity (tiers 110 and 121 in
/// 103-475, FACT) or of a later tier's (Crystal, Mystic: ours, the badge being older than they
/// are); nothing for any other.
#[must_use]
pub fn counts_full(gem: &GemData, def: &ItemDef, content: &WorldContent) -> (u32, bool) {
    let rarity = gem.rarity.unwrap_or(def.rarity);
    let stellar = (item_rarity::STELLAR1..=item_rarity::STELLAR5).contains(&rarity)
        && (rarity - item_rarity::STELLAR1) % 2 == 0;
    let highest = content
        .gem_tiers
        .get(gem.tier)
        .map(|tier| tier.highest_level);
    let counted = EMPOWERED.contains(&gem.tier)
        && (stellar || rarity >= item_rarity::CRYSTAL1)
        && highest.is_some_and(|highest| gem.level >= highest);
    if !counted {
        return (0, false);
    }
    let full = |roll: &&GemRoll| {
        let mut fractions = roll.ups.iter().filter(|up| **up >= 0.0).peekable();
        fractions.peek().is_some() && fractions.all(|up| *up >= 1.0)
    };
    let stats = gem.rolls.iter().filter(full).count();
    let whole = stats > 0 && stats == gem.rolls.len();
    (u32::try_from(stats).unwrap_or(u32::MAX), whole)
}

/// A gem's element, by the colour its prefabs are named by; read by its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GemElement {
    /// Fire, the red gems.
    Fire,
    /// Water, the blue gems.
    Water,
    /// Air, the yellow gems.
    Air,
    /// Cosmic, the opal gems.
    Cosmic,
}

impl GemElement {
    /// Every element.
    pub const ALL: [Self; 4] = [Self::Fire, Self::Water, Self::Air, Self::Cosmic];

    /// The colour in its prefabs' names.
    #[must_use]
    pub fn colour(self) -> &'static str {
        match self {
            Self::Fire => "red",
            Self::Water => "blue",
            Self::Air => "yellow",
            Self::Cosmic => "opal",
        }
    }

    /// Its name, as the admin gives it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Fire => "fire",
            Self::Water => "water",
            Self::Air => "air",
            Self::Cosmic => "cosmic",
        }
    }
}

/// A gem prefab the module docs name: its element, whether it is empowered and its ability, and
/// the tier in its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GemName {
    /// The element.
    pub element: GemElement,
    /// The ability of an empowered gem, as its name has it (`nova_stun`); `None` for a plain gem.
    pub ability: Option<String>,
    /// The `<n>` of its name's `_t<n>`.
    pub named_tier: i64,
}

impl GemName {
    /// The name of the gem prefab `path`, when it is one the module docs name.
    #[must_use]
    pub fn of(path: &str) -> Option<Self> {
        let (dir, stem) = path.rsplit_once('/')?;
        let (rest, tier) = stem.rsplit_once("_t")?;
        let named_tier = tier
            .bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| tier.parse().ok())??;
        let (colour, ability) = rest
            .split_once('_')
            .map_or((rest, None), |(colour, ability)| {
                (colour, Some(ability.to_owned()))
            });
        let element = GemElement::ALL
            .into_iter()
            .find(|element| element.colour() == colour)?;
        match (dir, &ability) {
            ("item/gem/small", None) | ("item/gem/large", Some(_)) => Some(Self {
                element,
                ability,
                named_tier,
            }),
            _ => None,
        }
    }
}

/// Which gem the admin asks for, each part rolled when left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GemChoice {
    /// The element.
    pub element: Option<GemElement>,
    /// Empowered (`item/gem/large`) or plain.
    pub empowered: Option<bool>,
    /// An empowered gem's ability, as its prefabs name it.
    pub ability: Option<String>,
    /// The tier: the gem's 0x2D2 field 0, or the tier its name gives.
    pub tier: Option<i64>,
}

/// What the admin gives of a gem's values; the rest is rolled ([`make`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GemSpec {
    /// The level, from 1 to its tier's highest.
    pub level: Option<i64>,
    /// Stats, each at most once.
    pub stats: Vec<GivenStat>,
    /// An admin's override: the rules are not checked (a level past the tier's highest, stats
    /// the gem does not roll, more stats than it holds, both damages, amounts outside the
    /// ranges); what is given is taken, the rest rolled as usual.
    pub unchecked: bool,
}

/// Why a gem cannot be made as asked; each message names what the rules allow.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum GemRefusal {
    /// The item is no gem.
    #[error("that item is not a gem")]
    NotGem,
    /// No gem is as asked.
    #[error("no gem is {0}")]
    NoGem(String),
    /// An ability for a plain gem.
    #[error("only an empowered gem has an ability")]
    AbilityOfPlain,
    /// An ability no empowered gem of the element has.
    #[error("no empowered gem has the ability {ability}; they have {abilities}")]
    Ability {
        /// The ability asked.
        ability: String,
        /// The ones there are.
        abilities: String,
    },
    /// A tier the game lacks.
    #[error("tier {0} is not one of the game's")]
    Tier(i64),
    /// A level outside the tier's.
    #[error("the level must be from 1 to {highest} at tier {tier}")]
    Level {
        /// The tier.
        tier: i64,
        /// Its highest level.
        highest: i64,
    },
    /// A stat given twice.
    #[error("{0} is given twice")]
    Twice(StatKind),
    /// A stat the gem does not roll.
    #[error("this gem does not roll {stat}; it rolls {allowed}")]
    NotRolled {
        /// The stat.
        stat: StatKind,
        /// What it rolls.
        allowed: String,
    },
    /// More stats than the gem holds.
    #[error("this gem holds {0} stats")]
    TooMany(usize),
    /// Physical and magic damage both.
    #[error("a gem rolls physical or magic damage, not both")]
    BothDamages,
    /// A stat outside the tier's ranges given without an amount, under the override.
    #[error("{0} has no range at this tier: give its amount")]
    NoRange(StatKind),
    /// An amount outside the stat's range at the level.
    #[error("{stat} must be from {low} to {high} at tier {tier} and level {level}")]
    Amount {
        /// The stat.
        stat: StatKind,
        /// The lowest.
        low: f32,
        /// The highest.
        high: f32,
        /// The tier.
        tier: i64,
        /// The level.
        level: i64,
    },
}

impl WorldContent {
    /// The gem prefab `choice` asks for, what it leaves out rolled from `seed` (module docs): an
    /// element, then plain or empowered, then an ability, then a tier, each among those the
    /// install has for what was chosen before.
    ///
    /// # Errors
    ///
    /// [`GemRefusal::NoGem`], [`GemRefusal::AbilityOfPlain`] or [`GemRefusal::Ability`].
    pub fn pick_gem(&self, choice: &GemChoice, seed: u64) -> Result<&ItemDef, GemRefusal> {
        if choice.ability.is_some() && choice.empowered == Some(false) {
            return Err(GemRefusal::AbilityOfPlain);
        }
        let mut dice = Dice(seed);
        let mut gems: Vec<(&ItemDef, GemName)> = self
            .items
            .under("item/gem/")
            .filter(|def| def.gem.is_some())
            .filter_map(|def| Some((def, GemName::of(&def.path)?)))
            .filter(|(def, name)| {
                choice.tier.is_none_or(|tier| {
                    name.named_tier == tier || def.gem.as_ref().is_some_and(|gem| gem.tier == tier)
                })
            })
            .collect();
        let asked = describe(choice);
        // What is given narrows the gems first; an ability must be one of the element's.
        if let Some(ability) = &choice.ability {
            let mut abilities: Vec<String> = gems
                .iter()
                .filter(|(_, name)| choice.element.is_none_or(|element| name.element == element))
                .filter_map(|(_, name)| name.ability.clone())
                .collect();
            abilities.sort();
            abilities.dedup();
            if !abilities.contains(ability) {
                return Err(GemRefusal::Ability {
                    ability: ability.clone(),
                    abilities: abilities.join(", "),
                });
            }
            gems.retain(|(_, name)| name.ability.as_ref() == Some(ability));
        }
        draw(&mut dice, gems, choice).ok_or(GemRefusal::NoGem(asked))
    }
}

/// One of `gems` drawn as [`WorldContent::pick_gem`] draws it: an element, then plain or
/// empowered, then an empowered gem's ability, each alike among those of the gems left and
/// `choice`'s when it gives one, then the gem; `None` when none is left.
pub(crate) fn draw<'a>(
    dice: &mut Dice,
    mut gems: Vec<(&'a ItemDef, GemName)>,
    choice: &GemChoice,
) -> Option<&'a ItemDef> {
    let element = pick(dice, choice.element, &gems, |(_, name)| name.element)?;
    gems.retain(|(_, name)| name.element == element);
    let empowered = pick(dice, choice.empowered, &gems, |(_, name)| {
        name.ability.is_some()
    })?;
    gems.retain(|(_, name)| name.ability.is_some() == empowered);
    if empowered {
        let ability = pick(dice, None, &gems, |(_, name)| name.ability.clone()).flatten()?;
        gems.retain(|(_, name)| name.ability.as_deref() == Some(ability.as_str()));
    }
    gems.sort_by(|a, b| a.0.path.cmp(&b.0.path));
    dice.pick(&gems).map(|(def, _)| *def)
}

/// `given`, or one of the values `of` gives `gems`, drawn alike; `None` when no gem has it.
fn pick<T: PartialEq + Ord + Clone>(
    dice: &mut Dice,
    given: Option<T>,
    gems: &[(&ItemDef, GemName)],
    of: impl Fn(&(&ItemDef, GemName)) -> T,
) -> Option<T> {
    let mut values: Vec<T> = gems.iter().map(of).collect();
    values.sort();
    values.dedup();
    match given {
        Some(given) => values.contains(&given).then_some(given),
        None => {
            let at = dice.below(i64::try_from(values.len()).unwrap_or_default());
            usize::try_from(at)
                .ok()
                .and_then(|at| values.get(at).cloned())
        }
    }
}

/// What a choice asks for, for a refusal's message.
fn describe(choice: &GemChoice) -> String {
    let mut words = Vec::new();
    words.push(
        choice
            .element
            .map_or("of any element", GemElement::name)
            .to_owned(),
    );
    match choice.empowered {
        Some(true) => words.push(String::from("empowered")),
        Some(false) => words.push(String::from("plain")),
        None => {}
    }
    if let Some(ability) = &choice.ability {
        words.push(format!("with the ability {ability}"));
    }
    if let Some(tier) = choice.tier {
        words.push(format!("at tier {tier}"));
    }
    words.join(" ")
}

/// A gem of `def` at `tier`, its level and stats made by `spec`, what it leaves out rolled from
/// `seed` (module docs). `tier` is the prefab's own unless the admin gave another.
///
/// # Errors
///
/// The first [`GemRefusal`] that applies.
pub fn make(
    def: &ItemDef,
    tier: i64,
    record: Option<&GemTier>,
    spec: &GemSpec,
    seed: u64,
) -> Result<GemData, GemRefusal> {
    let gem = def.gem.as_ref().ok_or(GemRefusal::NotGem)?;
    let record = record.ok_or(GemRefusal::Tier(tier))?;
    let mut dice = Dice(seed);
    let highest = record.highest_level;
    let level = match spec.level {
        Some(level) if level < 1 || (!spec.unchecked && level > highest) => {
            return Err(GemRefusal::Level { tier, highest });
        }
        Some(level) => level,
        None => 1 + dice.below(highest),
    };
    for (index, given) in spec.stats.iter().enumerate() {
        if spec.stats[..index]
            .iter()
            .any(|other| other.kind == given.kind)
        {
            return Err(GemRefusal::Twice(given.kind));
        }
    }
    let mut pool = pool(&gem.pool, record, |_| false);
    let count = usize::try_from(record.stat_count)
        .unwrap_or_default()
        .min(pool.len());
    for given in spec.stats.iter().filter(|_| !spec.unchecked) {
        if !pool.iter().any(|(kind, _)| *kind == given.kind) {
            let names: Vec<String> = pool.iter().map(|(kind, _)| kind.name()).collect();
            return Err(GemRefusal::NotRolled {
                stat: given.kind,
                allowed: names.join(", "),
            });
        }
    }
    if !spec.unchecked && spec.stats.len() > count {
        return Err(GemRefusal::TooMany(count));
    }
    if !spec.unchecked
        && spec
            .stats
            .iter()
            .filter(|given| damage(&given.kind))
            .count()
            > 1
    {
        return Err(GemRefusal::BothDamages);
    }
    let given: Vec<StatKind> = spec.stats.iter().map(|given| given.kind).collect();
    pool.retain(|(kind, _)| !given.contains(kind));
    let fixed = |kind: &StatKind| {
        spec.stats
            .iter()
            .any(|g| g.kind == *kind && g.amount.is_some())
    };
    // Each level's rewards in turn (module docs); the stats given come first, all of them by level
    // 1, and a fraction goes to a roll not given its amount.
    let mut rolls: Vec<(StatKind, Vec<f32>)> = Vec::new();
    // A level past the tier's highest, under the override, gives nothing more.
    for at in 1..=level.min(highest.max(1)) {
        let open = |kind: &StatKind| !fixed(kind);
        reach(
            at,
            record,
            &mut rolls,
            (&given, &mut pool),
            &open,
            &mut dice,
        );
        while at == 1 && rolls.len() < given.len() {
            add(&given, &mut rolls, &mut pool, &mut dice);
        }
    }
    let mut gem = GemData {
        tier,
        level,
        ..GemData::default()
    };
    for (kind, ups) in rolls {
        let amount = spec
            .stats
            .iter()
            .find(|given| given.kind == kind)
            .and_then(|given| given.amount);
        let Some(range) = record.range(kind.stat, kind.op) else {
            // Only a stat given under the override has no range: its amount is needed.
            gem.stats
                .push(modifier(kind, amount.ok_or(GemRefusal::NoRange(kind))?));
            continue;
        };
        let mut roll = GemRoll::of(range, ups);
        if let Some(amount) = amount {
            if !spec.unchecked && !(roll.low..=roll.high).contains(&amount) {
                let (low, high) = (roll.low, roll.high);
                return Err(GemRefusal::Amount {
                    stat: kind,
                    low,
                    high,
                    tier,
                    level,
                });
            }
            let Some(fitted) = roll.fit(range, amount, record.most_steps()) else {
                // Past what the tier's steps reach: an override, as a stat without a range.
                gem.stats.push(modifier(kind, amount));
                continue;
            };
            roll = fitted;
        }
        gem.stats
            .push(modifier(kind, amount.unwrap_or_else(|| roll.value())));
        gem.rolls.push(roll);
    }
    Ok(gem)
}

/// `gem` of `def` a level up, what its next level of `tier` gives as [`make`] gives it, a stat it
/// gains drawn from the rest of its pool; its rolls' ranges and its amounts follow, a stat without
/// a range keeping its own.
pub(crate) fn level_up(gem: &mut GemData, def: &ItemDef, tier: &GemTier, dice: &mut Dice) {
    let held: Vec<StatKind> = gem
        .stats
        .iter()
        .map(|s| StatKind {
            stat: s.stat,
            op: s.op,
        })
        .collect();
    let one_damage = held.iter().any(damage);
    let made = def.gem.as_ref();
    let barred = |kind: &StatKind| held.contains(kind) || (one_damage && damage(kind));
    let mut pool = made.map_or_else(Vec::new, |made| pool(&made.pool, tier, barred));
    let ups = |kind: &StatKind| gem.roll(kind.stat, kind.op).map(|roll| roll.ups.clone());
    let mut rolls: Vec<_> = held
        .iter()
        .map(|k| (*k, ups(k).unwrap_or_default()))
        .collect();
    let open = |kind: &StatKind| gem.roll(kind.stat, kind.op).is_some();
    reach(
        gem.level + 1,
        tier,
        &mut rolls,
        (&[], &mut pool),
        &open,
        dice,
    );
    gem.level += 1;
    gem.rolls.clear();
    for (at, (kind, ups)) in rolls.into_iter().enumerate() {
        let Some(range) = tier.range(kind.stat, kind.op) else {
            continue;
        };
        let roll = GemRoll::of(range, ups);
        match gem.stats.get_mut(at) {
            Some(stat) => stat.amount = roll.value(),
            None => gem.stats.push(modifier(kind, roll.value())),
        }
        gem.rolls.push(roll);
    }
}

/// What reaching `level` of `record` gives `rolls` (module docs): its rewards, and its random
/// list's at their chances; while they are fewer than the tier's count, a stat of `given`, else
/// one drawn from `pool`, else a fraction to a roll `open` takes.
fn reach(
    level: i64,
    record: &GemTier,
    rolls: &mut Vec<(StatKind, Vec<f32>)>,
    (given, pool): (&[StatKind], &mut Vec<(StatKind, f32)>),
    open: &dyn Fn(&StatKind) -> bool,
    dice: &mut Dice,
) {
    let most = usize::try_from(record.stat_count).unwrap_or_default();
    let mut rewards = Vec::new();
    if let Some(entry) = record.levels.get(&level) {
        rewards.extend(&entry.rewards);
        for (chance, more) in &entry.random {
            if dice.unit() < *chance {
                rewards.extend(more);
            }
        }
    }
    for reward in rewards {
        let adds = matches!(reward, reward::ADD_STAT | reward::ADD_STAT_AND_UPGRADE);
        let added = adds && rolls.len() < most && add(given, rolls, pool, dice);
        match reward {
            reward::UPGRADE_ALL_STATS => rolls.iter_mut().for_each(|(_, ups)| ups.push(-1.0)),
            reward::ADD_STAT_AND_UPGRADE | reward::UPGRADE_STAT if !added => {
                let open: Vec<usize> = (0..rolls.len()).filter(|&i| open(&rolls[i].0)).collect();
                if let Some(&index) = dice.pick(&open) {
                    rolls[index].1.push(dice.unit());
                }
            }
            // UpgradeSetBonuses (4) is in no 103-457 level record, and no gem has a set bonus
            // (FACT, gem_upgradedata; 0x2D2 field 3's field 2 empty in every gem).
            _ => {}
        }
    }
}

/// The stats of `entries` (a gem's `Gem::pool` or `Gem::offered`) with a weight and a range
/// at `record`, each once with its weight, but none `barred`.
pub(crate) fn pool<'a>(
    entries: impl IntoIterator<Item = &'a WeightedStat>,
    record: &GemTier,
    barred: impl Fn(&StatKind) -> bool,
) -> Vec<(StatKind, f32)> {
    let mut pool: Vec<(StatKind, f32)> = Vec::new();
    for entry in entries {
        let kind = StatKind {
            stat: entry.stat,
            op: entry.op,
        };
        let fresh = !barred(&kind) && !pool.iter().any(|(known, _)| *known == kind);
        if entry.weight > 0.0 && record.range(kind.stat, kind.op).is_some() && fresh {
            pool.push((kind, entry.weight));
        }
    }
    pool
}

/// Physical or magic damage, of which a gem rolls one at most (module docs).
fn damage(kind: &StatKind) -> bool {
    *kind == PHYSICAL_DAMAGE || *kind == MAGIC_DAMAGE
}

/// Adds a roll of one fraction to `rolls`: the next of `given`, else one drawn by weight from
/// `pool`, one damage at most; false when the pool has none left.
fn add(
    given: &[StatKind],
    rolls: &mut Vec<(StatKind, Vec<f32>)>,
    pool: &mut Vec<(StatKind, f32)>,
    dice: &mut Dice,
) -> bool {
    let kind = match given.get(rolls.len()) {
        Some(kind) => *kind,
        None => {
            if rolls.iter().any(|(kind, _)| damage(kind)) {
                pool.retain(|(kind, _)| !damage(kind));
            }
            let Some(index) = weighted(pool, dice) else {
                return false;
            };
            pool.remove(index).0
        }
    };
    rolls.push((kind, vec![dice.unit()]));
    true
}

/// The place in `pool` of a stat drawn by its weight; `None` for an empty pool.
pub(crate) fn weighted(pool: &[(StatKind, f32)], dice: &mut Dice) -> Option<usize> {
    if pool.is_empty() {
        return None;
    }
    let total: f32 = pool.iter().map(|(_, weight)| weight).sum();
    let mut at = dice.unit() * total;
    let index = pool.iter().position(|(_, weight)| {
        at -= weight;
        at < 0.0
    });
    Some(index.unwrap_or(pool.len() - 1))
}

/// The modifier of `amount` of `kind` a gem gives.
fn modifier(kind: StatKind, amount: f32) -> Modifier {
    Modifier {
        stat: kind.stat,
        op: kind.op,
        amount,
        label: String::new(),
        flags: Modifier::DEFAULT_FLAGS,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    }
}

#[cfg(test)]
mod tests;
