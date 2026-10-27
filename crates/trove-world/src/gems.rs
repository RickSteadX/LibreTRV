//! Making a gem (docs/gear-plan.md step 9a): which gem, its tier, level and stats, each given or
//! rolled by the game's rules.
//!
//! The gems are the install's (FACT): `item/gem/small/<colour>_t<n>`, the plain gems, and
//! `item/gem/large/<colour>_<ability>_t<n>`, the empowered ones, each of an ability; the colours
//! red (fire), blue (water), yellow (air) and opal (cosmic). A gem's prefab names the stats it may
//! roll with their weights (`Gem::pool`, 0x2D2 field 3) and its tier (0x2D2 field 0); the tier's
//! record names each stat's range and how many stats a gem rolls (`GemTier`). INFERRED, how the
//! official server used them: a gem rolls the record's number of stats, drawn by weight without
//! one twice and with one damage at most, physical or magic (OBSERVED: none of the goldens' gems
//! had both, docs/research/gear-items.md section 5.2), each from low to high, and each level
//! above the first adds a step to one of them.
//! What the admin gives is taken, checked against these ([`GemRefusal`]); the rest is rolled.

use trove_content::tables::{GemTier, ItemDef, Modifier};

use crate::WorldContent;
use crate::gear::stat_kind::{MAGIC_DAMAGE, PHYSICAL_DAMAGE};
use crate::gear::{Dice, GivenStat, StatKind};
use crate::inventory::GemData;

/// A gem's element, by the colour its prefabs are named by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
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
        let element = pick(&mut dice, choice.element, &gems, |(_, name)| name.element)
            .ok_or_else(|| GemRefusal::NoGem(asked.clone()))?;
        gems.retain(|(_, name)| name.element == element);
        let empowered = pick(&mut dice, choice.empowered, &gems, |(_, name)| {
            name.ability.is_some()
        })
        .ok_or_else(|| GemRefusal::NoGem(asked.clone()))?;
        gems.retain(|(_, name)| name.ability.is_some() == empowered);
        if empowered {
            let ability = pick(&mut dice, None, &gems, |(_, name)| name.ability.clone())
                .flatten()
                .ok_or_else(|| GemRefusal::NoGem(asked.clone()))?;
            gems.retain(|(_, name)| name.ability.as_deref() == Some(ability.as_str()));
        }
        gems.sort_by(|a, b| a.0.path.cmp(&b.0.path));
        let at = dice.below(i64::try_from(gems.len()).unwrap_or_default());
        usize::try_from(at)
            .ok()
            .and_then(|at| gems.get(at))
            .map(|(def, _)| *def)
            .ok_or(GemRefusal::NoGem(asked))
    }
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
    // The pool: the prefab's stats with a weight and a range at the tier, each once.
    let mut pool: Vec<(StatKind, f32)> = Vec::new();
    for entry in &gem.pool {
        let kind = StatKind {
            stat: entry.stat,
            op: entry.op,
        };
        if entry.weight > 0.0
            && record.range(kind.stat, kind.op).is_some()
            && !pool.iter().any(|(known, _)| *known == kind)
        {
            pool.push((kind, entry.weight));
        }
    }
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
    let damage = |kind: &StatKind| *kind == PHYSICAL_DAMAGE || *kind == MAGIC_DAMAGE;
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
    let mut kinds: Vec<StatKind> = spec.stats.iter().map(|given| given.kind).collect();
    pool.retain(|(kind, _)| !kinds.contains(kind));
    while kinds.len() < count && !pool.is_empty() {
        // One damage at most (module docs).
        if kinds.iter().any(damage) {
            pool.retain(|(kind, _)| !damage(kind));
            if pool.is_empty() {
                break;
            }
        }
        let total: f32 = pool.iter().map(|(_, weight)| weight).sum();
        let mut at = dice.unit() * total;
        let index = pool
            .iter()
            .position(|(_, weight)| {
                at -= weight;
                at < 0.0
            })
            .unwrap_or(pool.len() - 1);
        kinds.push(pool.remove(index).0);
    }
    // A step for each level above the first, to the stats rolled.
    let rolled: Vec<usize> = (0..kinds.len())
        .filter(|&index| {
            !spec
                .stats
                .iter()
                .any(|given| given.kind == kinds[index] && given.amount.is_some())
        })
        .collect();
    let mut steps = vec![0_i64; kinds.len()];
    for _ in 1..level {
        let at = dice.below(i64::try_from(rolled.len()).unwrap_or_default());
        if let Some(index) = usize::try_from(at).ok().and_then(|at| rolled.get(at)) {
            steps[*index] += 1;
        }
    }
    let mut stats = Vec::with_capacity(kinds.len());
    let mut taken = Vec::with_capacity(kinds.len());
    for (index, kind) in kinds.iter().enumerate() {
        let given = spec.stats.iter().find(|given| given.kind == *kind);
        let Some(range) = record.range(kind.stat, kind.op) else {
            // Only a stat given under the override has no range: its amount is needed.
            let amount = given
                .and_then(|given| given.amount)
                .ok_or(GemRefusal::NoRange(*kind))?;
            taken.push(0);
            stats.push(Modifier {
                stat: kind.stat,
                op: kind.op,
                amount,
                label: String::new(),
                flags: Modifier::DEFAULT_FLAGS,
                depth_factor: 0.0,
                depth_mode: 0,
                added: 0.0,
            });
            continue;
        };
        #[allow(clippy::cast_precision_loss)]
        let most = range.high + range.step * (level - 1) as f32;
        let amount = match given.and_then(|given| given.amount) {
            Some(amount) if !spec.unchecked && !(range.low..=most).contains(&amount) => {
                return Err(GemRefusal::Amount {
                    stat: *kind,
                    low: range.low,
                    high: most,
                    tier,
                    level,
                });
            }
            Some(amount) => amount,
            None => {
                #[allow(clippy::cast_precision_loss)]
                let boosted = range.step * steps[index] as f32;
                range.low + (range.high - range.low) * dice.unit() + boosted
            }
        };
        taken.push(steps[index]);
        stats.push(Modifier {
            stat: kind.stat,
            op: kind.op,
            amount,
            label: String::new(),
            flags: Modifier::DEFAULT_FLAGS,
            depth_factor: 0.0,
            depth_mode: 0,
            added: 0.0,
        });
    }
    Ok(GemData {
        tier,
        level,
        stats,
        steps: taken,
    })
}

#[cfg(test)]
mod tests;
