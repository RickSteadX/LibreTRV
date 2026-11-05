//! data/forge.yaml: the forges' rules no install table holds (gear upgrade design section 3.7),
//! each row naming its source.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer};

use super::AuraLists;
use crate::data::DataError;
use crate::gear::StatKind;

/// data/forge.yaml, read.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForgeData {
    /// The Enchanted Forge's auras ([`super::AuraBook`]).
    pub auras: AuraLists,
    /// The Gem Forge's Reroll Stat.
    pub gem_reroll: GemReroll,
    /// The Gems tab's level-ups.
    pub gem_levels: GemLevels,
    /// The official star gains of new rolls.
    pub star_gain: StarGains,
    /// The Loot Collector's Buy Back records.
    pub deconstruct: DeconstructLog,
}

/// How long an account keeps its Loot Collector records for Buy Back
/// (`crate::deconstruct::Records`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeconstructLog {
    /// How many it keeps, the oldest dropped past them.
    pub log_size: usize,
    /// How many minutes one is kept.
    pub log_minutes: u64,
}

/// The official star gains (gear upgrade design part 14): by stat and rarity, what a roll's
/// 5-star value is over its 0-star value (0x100 field 8's field 9 over field 8, OBSERVED).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StarGains(BTreeMap<(StatKind, i64), f64>);

impl StarGains {
    /// The ratio of `kind` at `rarity`, where the goldens show one.
    #[must_use]
    pub fn of(&self, kind: StatKind, rarity: i64) -> Option<f64> {
        self.0.get(&(kind, rarity)).copied()
    }
}

/// By troved's stat names ([`StatKind::named`]), rarity to ratio; a name of no stat, or a ratio
/// below 1, is refused.
impl<'de> Deserialize<'de> for StarGains {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let mut gains = BTreeMap::new();
        for (name, ratios) in BTreeMap::<String, BTreeMap<i64, f64>>::deserialize(from)? {
            let kind = StatKind::named(&name)
                .ok_or_else(|| D::Error::custom(format!("{name} is not a stat")))?;
            for (rarity, ratio) in ratios {
                if ratio < 1.0 {
                    return Err(D::Error::custom(format!(
                        "{name} at {rarity} falls by a star"
                    )));
                }
                gains.insert((kind, rarity), ratio);
            }
        }
        Ok(Self(gains))
    }
}

/// How a try at a gem's next level goes (gear upgrade design section 7.4, the owner's answer).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GemLevels {
    /// Whether a try succeeds at the level's own chance or always.
    pub chance: GemChance,
    /// What a failed try adds to the gem's karma.
    pub karma_per_failure: i64,
}

/// Which chance a gem level-up takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GemChance {
    /// The level's own, times a booster's (the install).
    Install,
    /// Every try succeeds.
    Always,
}

/// What the Gem Forge's Reroll Stat may draw (gear upgrade design section 7.2).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GemReroll {
    /// Groups of stats a gem holds one of, each by troved's names ([`StatKind::named`]).
    #[serde(deserialize_with = "stat_groups")]
    pub variants: Vec<Vec<StatKind>>,
}

/// Groups of stats by troved's names; a name of no stat is refused.
fn stat_groups<'de, D: Deserializer<'de>>(to: D) -> Result<Vec<Vec<StatKind>>, D::Error> {
    let named = |name: &String| {
        StatKind::named(name).ok_or_else(|| D::Error::custom(format!("{name} is not a stat")))
    };
    let groups = Vec::<Vec<String>>::deserialize(to)?;
    groups
        .iter()
        .map(|group| group.iter().map(named).collect())
        .collect()
}

const FORGE_YAML: &str = include_str!("../../../../data/forge.yaml");

impl ForgeData {
    /// The data file built into the binary.
    ///
    /// # Panics
    ///
    /// Never: the forge's test reads it.
    pub fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<ForgeData> =
            LazyLock::new(|| ForgeData::parse(FORGE_YAML).expect("built-in forge data"));
        &BUILTIN
    }

    /// The data of the file's text.
    ///
    /// # Errors
    ///
    /// A [`DataError`] for a text that does not parse.
    pub fn parse(text: &str) -> Result<Self, DataError> {
        serde_norway::from_str(text).map_err(|error| DataError(format!("forge.yaml: {error}")))
    }
}
