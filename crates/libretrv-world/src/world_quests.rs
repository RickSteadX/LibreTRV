//! The named world quests of trvd's worlds, data/world_quests.yaml: the assault quest a spot's
//! Cursed Skulls run in each biome ([`crate::skulls`]), a dungeon boss's kill quest by its role
//! and boss, with the adds its boss is born with ([`crate::kill_quests`]), the events' quests,
//! and the named quests trvd does not produce yet with what each waits for. A quest's name is
//! its 0xC0 f21 and what a `quest` objective's targets name (FACT); the official server credits
//! a quest at its end, to each player its `$Quest_Complete` goes to (OBSERVED;
//! [`crate::WorldEvent::QuestCompleted`]).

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
    /// The dungeon bosses' kill quests.
    pub kills: Vec<Kill>,
    /// The events' quests, by event.
    pub events: BTreeMap<String, EventQuests>,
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

/// Whose kill quest a row is: a lair's or a large dungeon's room boss's (`small`), a large
/// dungeon's boss's (`large`), or either (`any`, a row no capture told the role of).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KillRole {
    /// A lair's or a large dungeon's room boss's.
    Small,
    /// A large dungeon's boss's.
    Large,
    /// Either.
    Any,
}

/// A dungeon boss's kill quest: its role, its boss's prefab under `npc/`, its name, the adds its
/// boss is born with (their prefabs under `npc/` and how many of each) and a chest of its own.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Kill {
    /// Whose it is.
    pub role: KillRole,
    /// Its boss.
    pub boss: String,
    /// Its name.
    pub quest: String,
    /// Its adds.
    #[serde(default)]
    pub adds: BTreeMap<String, u8>,
    /// Its chest's prefab, 0xC0 f14, where it is not its role's.
    #[serde(default)]
    pub chest: Option<String>,
}

impl Kill {
    /// Its adds' prefabs, each as many times as its count.
    #[must_use]
    pub fn adds(&self) -> Vec<String> {
        let adds = self.adds.iter();
        adds.flat_map(|(mob, &n)| std::iter::repeat_n(format!("npc/{mob}"), n.into()))
            .collect()
    }
}

/// An event's quests: its kill quests and its assaults.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventQuests {
    /// Its kill quests.
    #[serde(default)]
    pub kills: Vec<Kill>,
    /// Its assaults.
    #[serde(default)]
    pub assaults: Vec<Assault>,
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

    /// The kill quest of the boss of `prefab` in a `large` dungeon's boss's role or a small one:
    /// its row of that role, else its `any` row, else an event's row of that role.
    #[must_use]
    pub fn kill(&self, large: bool, prefab: &str) -> Option<&Kill> {
        let boss = prefab.strip_prefix("npc/")?;
        let role = if large {
            KillRole::Large
        } else {
            KillRole::Small
        };
        let events = self.events.values().flat_map(|event| &event.kills);
        let rows = || self.kills.iter().filter(|kill| kill.boss == boss);
        let row = rows().find(|kill| kill.role == role);
        let row = row.or_else(|| rows().find(|kill| kill.role == KillRole::Any));
        row.or_else(|| {
            let mut events = events.filter(|kill| kill.boss == boss);
            events.find(|kill| kill.role == role || kill.role == KillRole::Any)
        })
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
    use std::collections::BTreeSet;

    /// The file reads; every wave mob is a roster mob, which a wave can bear; every quest has two
    /// waves; no name is both run and blocked, nor blocked twice; a kill row's adds are roster
    /// mobs where its boss is one, and a boss has one row of each role.
    #[test]
    fn the_world_quests_read_and_their_mobs_are_the_rosters() {
        let quests = WorldQuests::builtin();
        let data = Data::builtin();
        let events = quests.events.values();
        let kills = quests
            .kills
            .iter()
            .chain(events.flat_map(|event| &event.kills));
        let mut keys = BTreeSet::new();
        for kill in kills {
            assert!(
                keys.insert((kill.boss.as_str(), kill.role as u8)),
                "{kill:?}"
            );
            if data.by_prefab(&format!("npc/{}", kill.boss)).is_some() {
                for add in kill.adds() {
                    assert!(data.by_prefab(&add).is_some(), "{}: {add}", kill.quest);
                }
            }
        }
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

    /// A boss's kill quest and its adds go by its role (D3a 3; OBSERVED DW, water/gap-2-4
    /// §3.10, gap-2-1 §5): biped_mushroom_boss runs `quest_kill_biped_mushroom` with
    /// biped_mushroom ×2 in a lair or a room, `quest_kill_biped_mushroom_dungeon` with spider_brown
    /// ×2 as a large dungeon's boss; the fae bosses take their minion pairs; a goldens' row of
    /// either role serves both.
    #[test]
    fn a_bosss_kill_quest_and_its_adds_go_by_its_role() {
        let quests = WorldQuests::builtin();
        let kill = |large, boss: &str| {
            let row = quests.kill(large, &format!("npc/{boss}")).unwrap();
            (row.quest.as_str(), row.adds())
        };
        let npc = |mobs: &[&str]| {
            mobs.iter()
                .map(|mob| format!("npc/{mob}"))
                .collect::<Vec<_>>()
        };
        let mushroom = "biped_mushroom_boss";
        let small = ("quest_kill_biped_mushroom", npc(&["biped_mushroom"; 2]));
        assert_eq!(kill(false, mushroom), small);
        let large = (
            "quest_kill_biped_mushroom_dungeon",
            npc(&["spider_brown"; 2]),
        );
        assert_eq!(kill(true, mushroom), large);
        let minions = [
            (
                true,
                "fae_wildfae_king_boss",
                npc(&["fae_wildfae_fwarrior"; 2]),
            ),
            (
                true,
                "fae_wildfae_queen_boss",
                npc(&["fae_wildfae_mrogue", "fae_wildfae_mwarrior"]),
            ),
            (
                false,
                "fae_darkfae_queen_boss",
                npc(&["fae_darkfae_frogue", "fae_darkfae_fwarrior"]),
            ),
            (
                false,
                "fae_darkfae_king_boss",
                npc(&["fae_darkfae_mcaster", "fae_darkfae_mwarrior"]),
            ),
        ];
        for (large, boss, adds) in minions {
            assert_eq!(kill(large, boss).1, adds, "{boss}");
        }
        assert_eq!(kill(true, "punchbot_boss"), kill(false, "punchbot_boss"));
        assert!(quests.kill(true, "npc/biped_mushroom_cave_boss").is_none());
    }
}
