//! The game data that is ours or seen on the wire, read from the repository's `data/` files
//! (docs/ecs-plan.md, "Data files"): mobs.yaml (who), biomes.yaml (where) and tuning.yaml (how
//! strong). Each value's source is the comment beside it there, not here.
//!
//! [`Data::builtin`] is the copy built into the binary, the one the server and the tests read;
//! [`Data::parse`] reads any other. Mob names are resolved to [`MobId`]s as the files are read,
//! and data whose names do not resolve or whose numbers are not above 0 is refused.

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use trove_content::tables::item_rarity;

use crate::dungeon_runs::Prop;
use crate::worlds::Biome;

/// A mob of the roster, by its place there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MobId(usize);

/// A mob of the roster, with mobs.yaml's defaults filled in.
#[allow(missing_docs)] // mobs.yaml's keys
#[derive(Debug, Clone, PartialEq)]
pub struct Mob {
    pub name: String,
    pub prefab: String,
    pub health: u32,
    pub ability: String,
    pub attack_state: String,
    pub shot: Option<Shot>,
}

/// What a mob that shoots fires (mobs.yaml).
#[allow(missing_docs)] // mobs.yaml's keys
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shot {
    pub bullet: String,
    pub lifetime_ms: u64,
    pub period_ms: u64,
    pub wind_up_ms: u64,
    pub speed: u16,
    pub walk_slow: f32,
    pub cast_ms: u64,
    pub cast_slow: f32,
}

/// A biome's mobs (biomes.yaml).
#[allow(missing_docs)] // biomes.yaml's keys
#[derive(Debug, Clone, PartialEq)]
pub struct BiomeMobs {
    pub open_ground: Vec<MobId>,
    pub boss: MobId,
    pub dungeon_mob: MobId,
}

/// What a tier's mob is scaled by (tuning.yaml; [`crate::mobs::TierStats::of`]).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Tiers {
    pub(crate) top_level: u8,
    pub(crate) physical: f64,
    pub(crate) swing_step: f64,
    pub(crate) normal: Scale,
    pub(crate) elite: Scale,
    pub(crate) boss: Scale,
}

/// A rank's factors on a tier's health and swing.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Scale {
    pub(crate) health: f64,
    pub(crate) swing: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Props {
    chest: String,
    chest_per_hit: u8,
    completion: String,
    teleporter: String,
}

/// The data files, read and checked.
#[derive(Debug, Clone, PartialEq)]
pub struct Data {
    mobs: Vec<Mob>,
    pub(crate) mob_health: u32,
    birth_stats: BTreeMap<u64, f32>,
    biomes: BTreeMap<Biome, BiomeMobs>,
    props: Props,
    pub(crate) tiers: Tiers,
    chest_rarity: Vec<i64>,
}

/// Why data files were refused: the file, and what is wrong (serde gives the line and column).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct DataError(String);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MobsFile {
    defaults: Defaults,
    roster: Vec<Row>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Defaults {
    health: u32,
    ability: String,
    attack_state: String,
    #[serde(deserialize_with = "unique")]
    birth_stats: BTreeMap<u64, f32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    name: String,
    prefab: String,
    health: Option<u32>,
    ability: Option<String>,
    attack_state: Option<String>,
    shot: Option<Shot>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BiomesFile {
    #[serde(deserialize_with = "unique")]
    biomes: BTreeMap<String, BiomeRow>,
    props: Props,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BiomeRow {
    open_ground: Vec<String>,
    boss: String,
    dungeon_mob: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TuningFile {
    tiers: Tiers,
    chest_rarity: Vec<String>,
}

const MOBS_YAML: &str = include_str!("../../../data/mobs.yaml");
const BIOMES_YAML: &str = include_str!("../../../data/biomes.yaml");
const TUNING_YAML: &str = include_str!("../../../data/tuning.yaml");

impl Data {
    /// The data files built into the binary.
    ///
    /// # Panics
    ///
    /// Never: they are checked by this module's test.
    pub fn builtin() -> &'static Arc<Self> {
        static BUILTIN: LazyLock<Arc<Data>> = LazyLock::new(|| {
            Arc::new(Data::parse(MOBS_YAML, BIOMES_YAML, TUNING_YAML).expect("built-in data"))
        });
        &BUILTIN
    }

    /// The data of the three files' texts.
    ///
    /// # Errors
    ///
    /// A [`DataError`] naming the file: a text that does not parse, a name that resolves to
    /// nothing, or a number that is not above 0.
    pub fn parse(mobs: &str, biomes: &str, tuning: &str) -> Result<Self, DataError> {
        let mobs: MobsFile = read("mobs.yaml", mobs)?;
        let biomes: BiomesFile = read("biomes.yaml", biomes)?;
        let tuning: TuningFile = read("tuning.yaml", tuning)?;
        let defaults = mobs.defaults;
        let roster: Vec<Mob> = mobs
            .roster
            .into_iter()
            .map(|row| Mob {
                name: row.name,
                prefab: row.prefab,
                health: row.health.unwrap_or(defaults.health),
                ability: row.ability.unwrap_or_else(|| defaults.ability.clone()),
                attack_state: row
                    .attack_state
                    .unwrap_or_else(|| defaults.attack_state.clone()),
                shot: row.shot,
            })
            .collect();
        let find = |name: &String| {
            let found = roster.iter().position(|mob| mob.name == *name);
            found
                .map(MobId)
                .ok_or_else(|| DataError(format!("biomes.yaml: {name} is not a mob of mobs.yaml")))
        };
        let mut rows = biomes.biomes;
        let mut by_biome = BTreeMap::new();
        for biome in Biome::ALL {
            let row = rows
                .remove(biome.name())
                .ok_or_else(|| DataError(format!("biomes.yaml: {} is missing", biome.name())))?;
            let mobs = BiomeMobs {
                open_ground: row.open_ground.iter().map(find).collect::<Result<_, _>>()?,
                boss: find(&row.boss)?,
                dungeon_mob: find(&row.dungeon_mob)?,
            };
            by_biome.insert(biome, mobs);
        }
        if let Some(name) = rows.keys().next() {
            return Err(DataError(format!("biomes.yaml: {name} is not a biome")));
        }
        let chest_rarity = tuning
            .chest_rarity
            .iter()
            .map(|name| {
                let found = item_rarity::ALL.iter().find(|(_, known)| known == name);
                found
                    .map(|(value, _)| *value)
                    .ok_or_else(|| DataError(format!("tuning.yaml: {name} is not a rarity")))
            })
            .collect::<Result<_, _>>()?;
        let data = Self {
            mobs: roster,
            mob_health: defaults.health,
            birth_stats: defaults.birth_stats,
            biomes: by_biome,
            props: biomes.props,
            tiers: tuning.tiers,
            chest_rarity,
        };
        data.check()?;
        Ok(data)
    }

    /// The first problem: a mob name `!spawn` could not take or that comes twice, a number not
    /// above 0, a birth stat the client lacks or that is the health, or no chest rarity.
    fn check(&self) -> Result<(), DataError> {
        let fits = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_';
        for (index, mob) in self.mobs.iter().enumerate() {
            let name = &mob.name;
            let taken = self.mobs[..index].iter().any(|other| other.name == *name);
            if name.is_empty() || !name.bytes().all(fits) || taken {
                let what = format!("mobs.yaml: {name:?} is not a !spawn name of its own");
                return Err(DataError(what));
            }
            let health = f64::from(mob.health);
            above_zero("mobs.yaml", &format!("roster.{name}.health"), health)?;
            if let Some(shot) = &mob.shot {
                for (key, value) in [
                    ("lifetime_ms", shot.lifetime_ms as f64),
                    ("period_ms", shot.period_ms as f64),
                    ("wind_up_ms", shot.wind_up_ms as f64),
                    ("speed", f64::from(shot.speed)),
                    ("walk_slow", f64::from(shot.walk_slow)),
                    ("cast_ms", shot.cast_ms as f64),
                    ("cast_slow", f64::from(shot.cast_slow)),
                ] {
                    above_zero("mobs.yaml", &format!("roster.{name}.shot.{key}"), value)?;
                }
            }
        }
        above_zero("mobs.yaml", "defaults.health", f64::from(self.mob_health))?;
        for (&stat, &value) in &self.birth_stats {
            let key = format!("defaults.birth_stats.{stat}");
            if stat == crate::stats::MAX_HEALTH as u64 || stat >= crate::stats::STAT_COUNT as u64 {
                let what = format!("mobs.yaml: {key} is not a stat a birth sets");
                return Err(DataError(what));
            }
            above_zero("mobs.yaml", &key, f64::from(value))?;
        }
        let chest_per_hit = f64::from(self.props.chest_per_hit);
        above_zero("biomes.yaml", "props.chest_per_hit", chest_per_hit)?;
        let tiers = &self.tiers;
        for (key, value) in [
            ("tiers.top_level", f64::from(tiers.top_level)),
            ("tiers.physical", tiers.physical),
            ("tiers.swing_step", tiers.swing_step),
            ("tiers.normal.health", tiers.normal.health),
            ("tiers.normal.swing", tiers.normal.swing),
            ("tiers.elite.health", tiers.elite.health),
            ("tiers.elite.swing", tiers.elite.swing),
            ("tiers.boss.health", tiers.boss.health),
            ("tiers.boss.swing", tiers.boss.swing),
        ] {
            above_zero("tuning.yaml", key, value)?;
        }
        if self.chest_rarity.is_empty() {
            return Err(DataError("tuning.yaml: chest_rarity is empty".to_owned()));
        }
        Ok(())
    }

    /// The roster in its order, each mob with its id.
    pub fn roster(&self) -> impl Iterator<Item = (MobId, &Mob)> {
        self.mobs
            .iter()
            .enumerate()
            .map(|(index, mob)| (MobId(index), mob))
    }

    /// The mob `id` of this data's roster.
    ///
    /// # Panics
    ///
    /// For an id of other data with a longer roster.
    #[must_use]
    pub fn mob(&self, id: MobId) -> &Mob {
        &self.mobs[id.0]
    }

    /// The id of the mob named `name`, exactly.
    #[must_use]
    pub fn find(&self, name: &str) -> Option<MobId> {
        self.mobs.iter().position(|mob| mob.name == name).map(MobId)
    }

    /// The mob named `name`, exactly.
    #[must_use]
    pub fn named(&self, name: &str) -> Option<&Mob> {
        self.mobs.iter().find(|mob| mob.name == name)
    }

    /// The stats a mob's birth sets, by index, but its MaxHealth (its health).
    #[must_use]
    pub fn birth_stats(&self) -> &BTreeMap<u64, f32> {
        &self.birth_stats
    }

    /// The mobs of `biome`.
    #[must_use]
    pub fn biome(&self, biome: Biome) -> &BiomeMobs {
        &self.biomes[&biome]
    }

    /// The prefab of a dungeon's prop.
    #[must_use]
    pub fn prop_prefab(&self, prop: Prop) -> &str {
        match prop {
            Prop::Chest(_) => &self.props.chest,
            Prop::Completion => &self.props.completion,
            Prop::Teleporter => &self.props.teleporter,
        }
    }

    /// What one hit takes from a dungeon's chest.
    #[must_use]
    pub fn chest_per_hit(&self) -> u8 {
        self.props.chest_per_hit
    }

    /// The rarity of a dungeon chest's gear in a world of zone level `level`
    /// ([`item_rarity`]).
    #[must_use]
    pub fn chest_rarity(&self, level: u8) -> i64 {
        let last = self.chest_rarity.len() - 1;
        self.chest_rarity[usize::from(level).min(last)]
    }
}

fn above_zero(file: &str, key: &str, value: f64) -> Result<(), DataError> {
    if value > 0.0 {
        Ok(())
    } else {
        Err(DataError(format!("{file}: {key} is not above 0")))
    }
}

fn read<T: DeserializeOwned>(file: &str, text: &str) -> Result<T, DataError> {
    serde_norway::from_str(text).map_err(|error| DataError(format!("{file}: {error}")))
}

/// A map that refuses a key written twice; serde would keep the last one without a word.
fn unique<'de, D, K, V>(deserializer: D) -> Result<BTreeMap<K, V>, D::Error>
where
    D: serde::Deserializer<'de>,
    K: Deserialize<'de> + Ord + std::fmt::Display,
    V: Deserialize<'de>,
{
    struct Unique<K, V>(std::marker::PhantomData<(K, V)>);

    impl<'de, K, V> serde::de::Visitor<'de> for Unique<K, V>
    where
        K: Deserialize<'de> + Ord + std::fmt::Display,
        V: Deserialize<'de>,
    {
        type Value = BTreeMap<K, V>;

        fn expecting(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result {
            out.write_str("a map whose keys come once")
        }

        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> Result<Self::Value, A::Error> {
            let mut out = BTreeMap::new();
            while let Some((key, value)) = map.next_entry::<K, V>()? {
                if out.contains_key(&key) {
                    return Err(serde::de::Error::custom(format!("{key} comes twice")));
                }
                out.insert(key, value);
            }
            Ok(out)
        }
    }

    deserializer.deserialize_map(Unique(std::marker::PhantomData))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_data_reads_and_a_broken_name_is_refused() {
        let data = Data::builtin();
        assert!(data.roster().all(|(_, mob)| mob.prefab.starts_with("npc/")));
        assert_eq!(data.find("Fae"), None, "names are exact");
        let broken = BIOMES_YAML.replacen("boss: boss_dino", "boss: boss_dinosaur", 1);
        assert_eq!(
            Data::parse(MOBS_YAML, &broken, TUNING_YAML),
            Err(DataError(
                "biomes.yaml: boss_dinosaur is not a mob of mobs.yaml".to_owned()
            ))
        );
        let twice = MOBS_YAML.replacen("    6: 5.0", "    8: 5.0", 1);
        let refused = Data::parse(&twice, BIOMES_YAML, TUNING_YAML).unwrap_err();
        assert!(refused.0.contains("8 comes twice"), "{refused}");
    }
}
