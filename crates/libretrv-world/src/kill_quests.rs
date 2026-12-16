//! The quests of an adventure world's dungeon bosses: a lair's boss, a large dungeon's boss and each
//! of its lesser bosses has one, an entity no prefab holds (OBSERVED, the aw and na captures of
//! 2026-11-26, 363 spawns: 263 of lairs' quests, 45 of large dungeons' boss quests, 55 of their
//! lesser bosses'; FACT the components). The client lists a quest on its HUD while its player
//! stands in its region (FACT: the quest controller's tick, `FUN_1403c7490`, shows it through
//! `FUN_1403c70b0` and the HUD's `updateQuest`, `FUN_1403679c0`), with its objective's text:
//! `$Quest_KillDescription` filled with its boss's name key (FACT `FUN_1408274e0`),
//! `$ObjectiveComplete` once it ended (FACT `FUN_1408299f0`). Without the quest, nothing shows in
//! a dungeon (the owner's item 6).
//!
//! The name key is one the install's English holds ([`crate::WorldContent::mob_name`]): the client
//! shows a key its language lacks as it is, "Slay the $fae_darkfae_mwarrior!" (FACT 103-475: the
//! description `FUN_14085b270` fills in what its lookup `FUN_140829480` gives, the key itself
//! where neither it nor its lower case is in the table). The old captures' keys matched the
//! prefab's brain's name, else `$` and its file's name, in 362 of 456 quests (OBSERVED); but a
//! brain's name is often an editor's label no language holds (`Yeti` on the four trog chiefs),
//! and the names the wiki gives the bosses are the file keys' texts (WIKI: Frozen Soulstealer,
//! Viking Bonejarl, Smoldering Dragon), so the file's key goes first.
//!
//! Its life (OBSERVED, the na capture's 4 ends, the forms on all 363 spawns):
//! - It comes with its dungeon's first waking ([`crate::dungeon_runs`]): its cell its boss's spot,
//!   its region a lair's 35.2-block cylinder round it, a large dungeon's boss's the dungeon's box,
//!   a lesser boss's a box round its spot (INFERRED: the part of the dungeon its spot stands in, a
//!   box lopsided round it, OBSERVED); its boss born a moment later.
//! - It stands, with its id, until the world goes, and goes to a player with its map column, as
//!   a dungeon's portals do (OBSERVED: 64 of the 363 quests spawned again in their connection with
//!   their id, 103 times, each ended).
//! - At its boss's death, in one frame (OBSERVED, the DW's four ends, water/gap-1-2 §9.3): its
//!   quest portals, where its kit has them; `$Quest_Complete` and the quest's experience to each
//!   player it credits ([`WorldEvent::QuestCompleted`]); its chest at its rewards point, its
//!   cell plus (0.5, 0, −0.5) ([`REWARDS`]); `QuestRewardsGranted` there and the controller's
//!   end; no `OnCompletedObjective`. A lair's and a large dungeon's boss's end is the dungeon's
//!   clear (`Instance::clear_if_won`); a lesser boss's, a room's, leaves
//!   `chest_quest_standard_small`, the lair chest (OBSERVED: all 55 lesser kill quests name it in
//!   0xC0 f14, and the one end seen stood it), whose loot its prefab's tags give (FACT), and
//!   credits a room's stars ([`ChestRole::Room`]), not a lair's (OBSERVED, 10 of 10 room ends +2,
//!   gap-2-9 §2).
//! - Its boss is born with its quest's adds (world_quests.yaml `kills`, by its role and boss;
//!   OBSERVED the 0xC2 s0 f2 pairs), which its quest names. Ours: born with it, where the official
//!   ones came at its engage (OBSERVED, gap-1-2 §5).
//!
//! A spot may hold Cursed Skulls in place of its boss ([`crate::skulls`]): its quest is the same
//! but for its objective, an assault in place of the kill ([`Objective::Skulls`]; OBSERVED, all 122
//! skull quests: the components, 0xC0 and the tag of the kill quests of their role, 0xEE in place
//! of 0xC2), and it ends at its last wave's end as the boss's death would end it.
//!
//! A quest is named as the official one is, its 0xC0 f21 ([`crate::world_quests`]): a kill quest
//! by its boss's prefab, a spot's skulls by the assault they run; its end credits it to the
//! players in its dungeon ([`WorldEvent::QuestCompleted`]).
//!
//! Ours: a cleared dungeon's boss quest and a lesser boss's ended quest stand ended, their boss not
//! born again at a later waking (a lesser boss's end is its spot's quest's end, `Runs::ended`).

use std::time::Instant;

use tracing::debug;

use crate::data::MobId;
use crate::dungeon_runs::{ChestRole, Prop, RunProp};
use crate::dungeons::{KitClass, PlacedDungeon, Spot};
use crate::events::{EntityId, Outgoing, WorldEvent};
use crate::instance::Instance;

/// Where a quest grants its rewards and its chest stands, from its cell (OBSERVED, the na
/// capture's 4 ends: 3 lairs' and a lesser boss's; as the Cursed Skulls' and the Dark Hearts').
pub const REWARDS: [f32; 3] = [0.5, 0.0, -0.5];

/// Whose quest it is (OBSERVED, 0xC0 f10: 6 a lair's, 2 a large dungeon's lesser boss's, 10 its
/// boss's).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuestRole {
    /// A lair's boss's, any dungeon but a large one's.
    Lair,
    /// A large dungeon's lesser boss's, at a quest spot (tag 3).
    Lesser,
    /// A large dungeon's boss's.
    Boss,
}

/// What a player is shown of a dungeon boss's quest ([`WorldEvent::KillQuestShown`]).
#[derive(Debug, Clone, PartialEq)]
pub struct KillQuest {
    /// The quest's entity.
    pub quest: EntityId,
    /// Whose it is.
    pub role: QuestRole,
    /// Its name, its 0xC0 f21; `None` for one no capture names.
    pub name: Option<String>,
    /// Its boss's spot: the quest's cell.
    pub at: [i32; 3],
    /// Its box, its lowest and highest cells (module docs).
    pub region: ([i32; 3], [i32; 3]),
    /// What it asks.
    pub objective: Objective,
    /// The chest its end leaves.
    pub chest: Prop,
    /// The dungeon's world map record ([`PlacedDungeon::record_spot`]).
    pub record: [i32; 3],
    /// The dungeon's completion and exit spots, where its end stands the quest portals: a lair's
    /// and a large dungeon's boss's quest's alone.
    pub portals: Vec<(Spot, [i32; 3])>,
    /// A lair's switched traps' cells, which its end switches off (0x1A8 f0; OBSERVED, every
    /// lair's, the archive's kits matched; none for a large dungeon's quests, gap-1-2 §4).
    pub traps: Vec<[i32; 3]>,
    /// Whether it ended.
    pub ended: bool,
}

/// What a dungeon's quest asks (module docs).
#[derive(Debug, Clone, PartialEq)]
pub enum Objective {
    /// Its boss's death.
    Kill {
        /// Its boss's prefab.
        boss: String,
        /// Its boss's name key, which its description names.
        name: String,
        /// Its boss's adds' prefabs (world_quests.yaml).
        adds: Vec<String>,
        /// Its boss and adds as born; `None` for a boss not born.
        born: Option<Born>,
    },
    /// Its Cursed Skulls' waves fought off: their mobs' prefabs.
    Skulls(Vec<Vec<String>>),
    /// The Shadow Colosseum's invasion survived ([`crate::invasions`]), its own form (0x2DC) in
    /// place of the Cursed Skulls' (OBSERVED c1101b conn 8).
    Invasion(crate::invasions::InvasionQuest),
}

/// A kill quest's boss and its adds as born (0xC2 s1 f0 and f1, OBSERVED; read by no client path,
/// FACT).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Born {
    /// The boss.
    pub boss: EntityId,
    /// Its adds.
    pub adds: Vec<EntityId>,
}

impl KillQuest {
    /// Where its rewards are granted and its chest stands ([`REWARDS`]).
    #[must_use]
    pub fn rewards(&self) -> [f32; 3] {
        let [x, y, z] = self.at.map(|v| v as f32);
        [x + REWARDS[0], y + REWARDS[1], z + REWARDS[2]]
    }

    /// Its 0xC0 f9 f5, a uuid string the same at each of its sends (OBSERVED, a lair's; ours its
    /// value, from its id and cell).
    #[must_use]
    pub fn uuid(&self) -> String {
        let [x, y, z] = self.at.map(|v| u64::from(v.cast_unsigned()));
        let seed = self.quest.0 ^ x.rotate_left(21) ^ y.rotate_left(42) ^ z;
        let (high, low) = (crate::worldgen::mix(seed), crate::worldgen::mix(!seed));
        format!(
            "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
            high >> 32,
            (high >> 16) & 0xffff,
            high & 0xfff,
            0x8000 | (low >> 48) & 0x3fff,
            low & 0xffff_ffff_ffff
        )
    }
}

/// A dungeon boss's quest standing ([`crate::dungeon_runs::Runs::quests`]).
#[derive(Debug, Clone)]
pub(crate) struct Kill {
    pub(crate) quest: KillQuest,
    /// Its boss, born at its dungeon's latest waking; `None` for one not born.
    pub(crate) target: Option<EntityId>,
}

/// A dungeon's boss quest's end ([`Instance::end_boss_quest`]): its name, where its rewards are
/// granted, and its end told.
pub(crate) type BossEnd = (Option<String>, [f32; 3], Vec<Outgoing>);

/// What stands at a woken dungeon's quest spot, which its quest names.
pub(crate) struct Quarry {
    pub(crate) at: [i32; 3],
    pub(crate) foe: Foe,
}

/// A quest spot's foe.
pub(crate) enum Foe {
    /// A boss of its kind, and the mob born there with its adds.
    Boss(MobId, Option<Born>),
    /// Cursed Skulls ([`crate::skulls`]): the assault's name and its waves' mobs' prefabs.
    Skulls(Option<String>, Vec<Vec<String>>),
}

impl Quarry {
    /// The boss born at its spot.
    fn born(&self) -> Option<EntityId> {
        match &self.foe {
            Foe::Boss(_, born) => born.as_ref().map(|born| born.boss),
            Foe::Skulls(..) => None,
        }
    }
}

/// The adds of the boss of `prefab` in a large dungeon's boss's role (`large`) or a small one's,
/// as its kill quest names them ([`crate::world_quests::WorldQuests::kill`]).
pub(crate) fn adds_of(prefab: &str, large: bool) -> Vec<String> {
    let quests = crate::world_quests::WorldQuests::builtin();
    quests
        .kill(large, prefab)
        .map(|kill| kill.adds())
        .unwrap_or_default()
}

impl Instance {
    /// The quests of `dungeon` at its waking with its clear's chest `chest` and its switched
    /// traps' cells `traps` (module docs): its boss's, `boss`, and a large dungeon's lesser
    /// bosses', `lesser`, of those born or whose quest ended. At its first waking they stand, a
    /// cleared dungeon's boss quest and a lesser spot's whose quest ended ended, shown to the
    /// players who hold their columns; at a later one the standing ones take the bosses born.
    pub(crate) fn stand_kills(
        &mut self,
        dungeon: &PlacedDungeon,
        (chest, traps): (Prop, Vec<[i32; 3]>),
        boss: Option<Quarry>,
        lesser: Vec<Quarry>,
    ) -> Vec<Outgoing> {
        let origin = dungeon.origin;
        if let Some(kills) = self.runs.quests.get_mut(&origin) {
            let quarries: Vec<Quarry> = boss.into_iter().chain(lesser).collect();
            for kill in kills.iter_mut().filter(|kill| !kill.quest.ended) {
                let quarry = quarries.iter().find(|quarry| quarry.at == kill.quest.at);
                kill.target = quarry.and_then(Quarry::born);
                if let (
                    Some(Quarry {
                        foe: Foe::Boss(_, now),
                        ..
                    }),
                    Objective::Kill { born, .. },
                ) = (quarry, &mut kill.quest.objective)
                {
                    born.clone_from(now);
                }
            }
            return Vec::new();
        }
        let large = dungeon.class == KitClass::Large;
        let cleared = self.runs.cleared.contains(&origin);
        let spots = dungeon.spots().into_iter();
        let portals = spots.filter(|(spot, _)| matches!(spot, Spot::Completion | Spot::Exit));
        let portals: Vec<(Spot, [i32; 3])> = portals.collect();
        let mut kills = Vec::new();
        if let Some(boss) = boss {
            let role = if large {
                QuestRole::Boss
            } else {
                QuestRole::Lair
            };
            let mut kill = self.kill(dungeon, role, boss, chest, portals, cleared);
            if !large {
                kill.quest.traps = traps;
            }
            kills.push(kill);
        }
        // A lesser boss's chest is a lair's, of the dungeon's biome.
        if let Some(biome) = chest.chest_biome().filter(|_| large) {
            for quarry in lesser {
                let ended = self.runs.ended.contains(&quarry.at);
                let chest = Prop::Chest(biome, KitClass::Lair);
                let kill = self.kill(dungeon, QuestRole::Lesser, quarry, chest, Vec::new(), ended);
                kills.push(kill);
            }
        }
        let shown: Vec<Outgoing> = (kills.iter())
            .flat_map(|kill| {
                self.kill_told(&kill.quest, &WorldEvent::KillQuestShown(kill.quest.clone()))
            })
            .collect();
        self.runs.quests.insert(origin, kills);
        shown
    }

    /// The quest of `role` of `dungeon`'s boss `quarry` (module docs).
    fn kill(
        &mut self,
        dungeon: &PlacedDungeon,
        role: QuestRole,
        quarry: Quarry,
        chest: Prop,
        portals: Vec<(Spot, [i32; 3])>,
        ended: bool,
    ) -> Kill {
        let region = match role {
            QuestRole::Lesser => dungeon.part_box(quarry.at),
            QuestRole::Lair | QuestRole::Boss => None,
        };
        let target = quarry.born();
        let quests = crate::world_quests::WorldQuests::builtin();
        let large = role == QuestRole::Boss;
        let (objective, quest_name) = match quarry.foe {
            Foe::Boss(kind, born) => {
                let boss = self.content().data.mob(kind).prefab.clone();
                let name = self.content().mob_name(kind, large);
                let row = quests.kill(large, &boss);
                let quest = row.map(|row| row.quest.clone());
                let adds = row.map(crate::world_quests::Kill::adds).unwrap_or_default();
                let kill = Objective::Kill {
                    boss,
                    name,
                    adds,
                    born,
                };
                (kill, quest)
            }
            Foe::Skulls(name, waves) => match crate::invasions::colosseum_of(dungeon) {
                Some(colosseum) => {
                    let invasion = crate::invasions::InvasionQuest::of(colosseum);
                    (Objective::Invasion(invasion), name)
                }
                None => (Objective::Skulls(waves), name),
            },
        };
        let quest = KillQuest {
            quest: self.sim.ids.next(),
            name: quest_name,
            role,
            at: quarry.at,
            region: region.unwrap_or_else(|| dungeon.bounds()),
            objective,
            chest,
            record: dungeon.record_spot(),
            portals,
            traps: Vec::new(),
            ended,
        };
        Kill { quest, target }
    }

    /// `event` about the quest `quest` to the players who hold its cell's map column.
    fn kill_told(&self, quest: &KillQuest, event: &WorldEvent) -> Vec<Outgoing> {
        self.column_told(quest.at, event)
    }

    /// `event` to the players who hold the map column of the cell `at`, as a dungeon's quest and
    /// its portals go (`Instance::portal_shown`).
    pub(crate) fn column_told(&self, at: [i32; 3], event: &WorldEvent) -> Vec<Outgoing> {
        let [x, y, z] = at;
        let cell = crate::geom::BlockPos::new(x, y, z);
        let holders = self.sessions().filter(|&to| self.has_column(to, cell));
        Outgoing::each(holders, event).collect()
    }

    /// The dungeons' quests standing in the map columns `due`, as they stand, a running wave
    /// after its quest ([`Instance::wave_shown`]): what a player is shown with its columns.
    pub(crate) fn kills_in(&self, due: impl Fn([i32; 2]) -> bool) -> Vec<WorldEvent> {
        let kills = self.runs.quests.iter();
        let kills = kills.flat_map(|(&origin, kills)| kills.iter().map(move |kill| (origin, kill)));
        let kills = kills.filter(|(_, kill)| {
            let [x, _, z] = kill.quest.at;
            due(crate::columns::column_origin(x, z))
        });
        let shown = kills.flat_map(|(origin, kill)| {
            let wave = self.wave_shown(origin, kill.quest.quest);
            std::iter::once(WorldEvent::KillQuestShown(kill.quest.clone())).chain(wave)
        });
        shown.collect()
    }

    /// The boss quest of the dungeon at `origin` ended with its clear: its name, where its chest
    /// stands, and its end to tell its column's holders, after the chest; `None` for a dungeon with
    /// no such quest.
    pub(crate) fn end_boss_quest(&mut self, origin: [i32; 3]) -> Option<BossEnd> {
        let kills = self.runs.quests.get_mut(&origin)?;
        let boss = |kill: &&mut Kill| kill.quest.role != QuestRole::Lesser;
        let kill = kills.iter_mut().find(boss)?;
        kill.quest.ended = true;
        kill.target = None;
        let quest = kill.quest.clone();
        let granted = quest.rewards();
        let told = self.kill_told(
            &quest,
            &WorldEvent::KillQuestEnded {
                quest: quest.clone(),
                granted,
            },
        );
        Some((quest.name, granted, told))
    }

    /// The lesser bosses of the dungeon woken at `origin` that fell since its last look, and its
    /// lesser spots whose Cursed Skulls ended, end their quests, rooms' (module docs): each its
    /// quest complete for each player in the dungeon with a lair's clear's experience (OBSERVED
    /// DW: `$Quest_Complete`, then 2,520 at level 12, a lair's), its chest at its rewards point to
    /// every player present, then its end to its column's holders.
    pub(crate) fn end_lesser_quests(&mut self, origin: [i32; 3], now: Instant) -> Vec<Outgoing> {
        let Some(kills) = self.runs.quests.get(&origin) else {
            return Vec::new();
        };
        let lesser = kills.iter().enumerate();
        let lesser = lesser.filter(|(_, kill)| kill.quest.role == QuestRole::Lesser);
        let won = |kill: &Kill| match kill.quest.objective {
            Objective::Kill { .. } => self.boss_fell(kill.target, now).is_some(),
            Objective::Skulls(_) | Objective::Invasion(_) => {
                self.runs.ended.contains(&kill.quest.at)
            }
        };
        let due: Vec<usize> = lesser
            .filter(|(_, kill)| !kill.quest.ended && won(kill))
            .map(|(index, _)| index)
            .collect();
        let mut events = Vec::new();
        for index in due {
            let Some(kill) = self
                .runs
                .quests
                .get_mut(&origin)
                .map(|kills| &mut kills[index])
            else {
                continue;
            };
            kill.quest.ended = true;
            kill.target = None;
            let quest = kill.quest.clone();
            self.runs.ended.insert(quest.at);
            let done = self.quest_completed(origin, quest.name.as_deref(), Some(ChestRole::Room));
            let zone = crate::worlds::ZoneLevel::clamped(i64::from(self.sim.level));
            for out in done {
                let session = out.to;
                events.push(out);
                let class = crate::dungeons::KitClass::Lair;
                events.extend(self.sim.clear_experience(session, zone, class));
            }
            let granted = quest.rewards();
            let chest = self.sim.ids.next();
            let entry = RunProp {
                prop: quest.chest,
                run: crate::dungeon_runs::RunKey::Dungeon(origin),
                partner: None,
            };
            self.spawn_prop(chest, entry, granted);
            debug!(world = %self.id(), at = ?quest.at, "a lesser boss's quest ended");
            let shown = self.prop_shown(chest).into_iter();
            events.extend(shown.flat_map(|event| self.to_all(&event)));
            let ended = WorldEvent::KillQuestEnded {
                quest: quest.clone(),
                granted,
            };
            events.extend(self.kill_told(&quest, &ended));
        }
        events
    }
}
