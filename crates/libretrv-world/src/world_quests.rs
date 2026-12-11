//! The named world quests of trvd's worlds, data/world_quests.yaml: the assault quest a spot's
//! Cursed Skulls run in each biome ([`crate::skulls`]), the name of a dungeon boss's kill quest
//! ([`crate::kill_quests`]), and the named quests trvd does not produce yet with what each waits
//! for. A quest's name is its 0xC0 f21 and what a `quest` objective's targets name (FACT); the
//! official server credits a quest at its end, to each player its `$Quest_Complete` goes to
//! (OBSERVED; [`crate::WorldEvent::QuestCompleted`]).

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::Deserialize;

use crate::worlds::Biome;

const WORLD_QUESTS_YAML: &str = include_str!("../../../data/world_quests.yaml");

/// What data/world_quests.yaml holds (its comments say what each is).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldQuests {
    /// The file's sources.
    pub src: String,
    /// Each biome's assault quests.
    pub assaults: BTreeMap<Biome, Vec<Assault>>,
    /// The biomes that draw another's assaults.
    pub same_as: BTreeMap<Biome, Biome>,
    /// A kill quest's name by its boss's prefab.
    pub kills: BTreeMap<String, String>,
    /// The quest names the objectives filter on that trvd does not produce.
    pub blocked: Vec<Blocked>,
}

/// An assault quest: its name, `None` for one no capture names, and its waves, each its mobs'
/// prefabs under `npc/` and how many of each.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Assault {
    /// Its name.
    pub quest: Option<String>,
    /// Its waves.
    pub waves: Vec<BTreeMap<String, u8>>,
}

impl Assault {
    /// Its waves' mobs' prefabs, each as many times as its count.
    #[must_use]
    pub fn mobs(&self) -> Vec<Vec<String>> {
        let wave = |wave: &BTreeMap<String, u8>| {
            let mobs = wave.iter();
            let mobs =
                mobs.flat_map(|(mob, &n)| std::iter::repeat_n(format!("npc/{mob}"), n.into()));
            mobs.collect()
        };
        self.waves.iter().map(wave).collect()
    }
}

/// Named quests trvd does not produce, and what they wait for.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Blocked {
    /// What they wait for.
    pub waits: String,
    /// Their names.
    pub names: Vec<String>,
}

impl WorldQuests {
    /// The built-in file.
    ///
    /// # Panics
    ///
    /// When data/world_quests.yaml does not read, which its test catches.
    #[must_use]
    pub fn builtin() -> &'static Self {
        static DATA: LazyLock<WorldQuests> = LazyLock::new(|| {
            serde_norway::from_str(WORLD_QUESTS_YAML).expect("data/world_quests.yaml")
        });
        &DATA
    }

    /// The assault quests a spot's skulls in `biome` draw from: its own, else its `same_as`'s.
    #[must_use]
    pub fn assaults(&self, biome: Biome) -> &[Assault] {
        let biome = self.same_as.get(&biome).copied().unwrap_or(biome);
        self.assaults.get(&biome).map_or(&[], Vec::as_slice)
    }

    /// The name of the kill quest of the boss of `prefab`.
    #[must_use]
    pub fn kill_name(&self, prefab: &str) -> Option<&str> {
        self.kills.get(prefab).map(String::as_str)
    }

    /// The names of the assault quests trvd's skulls run.
    pub fn assault_names(&self) -> impl Iterator<Item = &str> {
        let quests = self.assaults.values().flatten();
        quests.filter_map(|assault| assault.quest.as_deref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::Data;

    /// The file reads; every wave mob is a roster mob, which a wave can bear; every quest has two
    /// waves; no name is both run and blocked, nor blocked twice.
    #[test]
    fn the_world_quests_read_and_their_mobs_are_the_rosters() {
        let quests = WorldQuests::builtin();
        let data = Data::builtin();
        for (biome, assaults) in &quests.assaults {
            for assault in assaults {
                assert_eq!(assault.waves.len(), 2, "{biome:?} {:?}", assault.quest);
                for mob in assault.mobs().iter().flatten() {
                    assert!(
                        data.by_prefab(mob).is_some(),
                        "{biome:?}: {mob} is no roster mob"
                    );
                }
            }
        }
        let mut blocked: Vec<&str> = quests
            .blocked
            .iter()
            .flat_map(|b| &b.names)
            .map(String::as_str)
            .collect();
        let count = blocked.len();
        blocked.sort_unstable();
        blocked.dedup();
        assert_eq!(blocked.len(), count, "a name blocked twice");
        for name in quests.assault_names() {
            assert!(!blocked.contains(&name), "{name} is run and blocked");
        }
        assert!(
            quests
                .same_as
                .keys()
                .all(|biome| !quests.assaults.contains_key(biome))
        );
    }
}
