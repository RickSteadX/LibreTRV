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
//!   clear (`Instance::clear_if_won`), in its kill's frame after the kill's experience and loot
//!   (OBSERVED fr9713, the sea dragon's); a lesser boss's, a room's, leaves
//!   `chest_quest_standard_small`, the lair chest (OBSERVED: all 55 lesser kill quests name it in
//!   0xC0 f14, and the one end seen stood it), whose loot its prefab's tags give (FACT), and
//!   credits a room's stars ([`ChestRole::Room`]), not a lair's (OBSERVED, 10 of 10 room ends +2,
//!   gap-2-9 §2). A boss whose kill row names a chest of its own leaves that one in its class's
//!   place (`own_chest`: the sea dragon's egg chest).
//! - Its boss bears its quest's adds (world_quests.yaml `kills`, by its role and boss; OBSERVED
//!   the 0xC2 s0 f2 pairs), which its quest names, at its engage: a moment after its first
//!   ability's use ([`ADDS_AFTER`]), beside it, none once it fell (`Instance::bear_adds`;
//!   OBSERVED DW, the adds born in the frame of 0xC2 s1 f2, gap-1-2 §5; the Skylands' 2
//!   spider_brown 0.12 s after the boss's slot 0, none from a boss dead 44 ms after its first).
//!   A small boss's are of its role [`MobRole::Wave`] (1.0 / 0.5) and tagged [`MINION_TAGS`], a
//!   large dungeon boss's [`MobRole::BossMinion`] and [`BOSS_MINION_TAGS`] (OBSERVED DW 0xD4 f1).
//!   Neither's kill pays experience ([`pays`]). The client reads none of 0xC2 s1 (FACT), so the
//!   adds go in it at the quest's next showing, not in a frame of their own (ours).
//!
//! A spot may hold Cursed Skulls in place of its boss ([`crate::skulls`]): its quest is the same
//! but for its objective, an assault in place of the kill ([`Objective::Skulls`]; OBSERVED, all 122
//! skull quests: the components, 0xC0 and the tag of the kill quests of their role, 0xEE in place
//! of 0xC2), and it ends at its last wave's end as the boss's death would end it.
//!
//! A gem world's lair controller may run a swarm in place of its boss ([`Objective::Swarm`];
//! OBSERVED DW: 33 swarm controllers, 0x2AC in place of 0xC2 and the tag [`SWARM_TAG`], their
//! totems as an assault's; FACT the fields, water/gap-1-2 §7). No swarm was fought, so its runtime
//! is INFERRED (gems GQ3, data/world_quests.yaml `swarms`): its totem's start calls its mobs
//! beside the totem, at most `call` at a call and `live` alive at once, born tagged as their quest
//! and paying nothing (as an assault's), and each look after a death calls more until as many came
//! as must die (`kills`); once that many died it ends as the boss's death would, the client's own
//! test of its end its count at `kills` and no trigger cell (FACT `FUN_140825d60`).
//!
//! A quest is named as the official one is, its 0xC0 f21 ([`crate::world_quests`]): a kill quest
//! by its boss's prefab, a spot's skulls by the assault they run; its end credits it to the
//! players in its dungeon ([`WorldEvent::QuestCompleted`]).
//!
//! Ours: a cleared dungeon's boss quest and a lesser boss's ended quest stand ended, their boss not
//! born again at a later waking (a lesser boss's end is its spot's quest's end, `Runs::ended`).

use std::time::{Duration, Instant};

use tracing::debug;

use crate::data::{Mob, MobId};
use crate::dungeon_runs::{ChestRole, Prop, RunProp};
use crate::dungeons::{KitClass, PlacedDungeon, Spot};
use crate::events::{EntityId, Outgoing, WorldEvent};
use crate::instance::Instance;
use crate::mobs::{MobRole, MobSeed};
use crate::skulls::{Running, Stage, changed};
use crate::world_quests::Swarm;

/// The tags a small boss's quest add is born with beside its prefab's (OBSERVED DW 0xD4 f1
/// `quest minion` on pirate_melee; the Skylands' adds `minion`).
pub const MINION_TAGS: [&str; 2] = ["quest", "minion"];

/// The tags a large dungeon boss's quest add is born with (OBSERVED DW 0xD4 f1 `quest boss minion`
/// on pirate_cannoneer ×2).
pub const BOSS_MINION_TAGS: [&str; 3] = ["quest", "boss", "minion"];

/// The tag whose bearer's kill pays no experience (OBSERVED: no GrantExperience for the DW's
/// quest minions and boss-minions nor the Skylands' 2 minions).
pub const MINION_TAG: &str = "minion";

/// The tag a gem world's assault wave mob is born with, whose kill pays no experience either
/// (OBSERVED DW, water/gap-1-2 §3: a room assault's crab_coralshell [assaultquest, dungeon,
/// quest]; gems D2b: no grant; `crate::skulls`).
pub const ASSAULT_TAG: &str = "assaultquest";

/// A swarm quest's tag, 0xD4 f0 (OBSERVED DW, every swarm controller), and its mobs' first, whose
/// kill pays nothing (INFERRED, as an assault's mobs carry its quest's tag, [`ASSAULT_TAG`]).
pub const SWARM_TAG: &str = "swarmer";

/// The tag a Large's quest mobs and residents carry (OBSERVED DW, water/gap-1-2 §3, gap-2-6 §7).
pub const DUNGEON_TAG: &str = "dungeon";

/// How long after its boss's engage is seen its quest's adds are born (ours, at the tick that sees
/// it: OBSERVED 121 ms after the use in the Skylands' lair 2, none 44 ms after it in lair 1).
pub const ADDS_AFTER: Duration = Duration::from_millis(80);

/// How far beside its boss a kill quest's add is born, on either side in turn, in blocks (ours;
/// OBSERVED 3 to 4.5 in the Skylands' lair 2, ours nearer, inside a lair's walls).
const ADD_STEP: f32 = 1.5;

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
    /// The chest its controller names (0xC0 f14) where its kill row names its own
    /// (world_quests.yaml `chest`: the sea dragon's egg chest, the Snowfest quests'
    /// `chest_quest_snowfest`, OBSERVED DW), else `chest`'s prefab. Its end leaves `chest`, that
    /// one where biomes.yaml lists it ([`Prop::OwnChest`]).
    pub chest_prefab: Option<String>,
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
    /// A swarm's mobs killed, as many as it needs (module docs).
    Swarm(Swarm),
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

/// The seeds of the adds of a boss of `kind` at zone level `level` in a large dungeon's boss's
/// role (`large`) or a small one's (module docs): of the role and tags their kind takes.
pub(crate) fn add_seeds(
    content: &crate::WorldContent,
    kind: MobId,
    level: u8,
    large: bool,
) -> Vec<MobSeed> {
    let (role, tags) = if large {
        (MobRole::BossMinion, &BOSS_MINION_TAGS[..])
    } else {
        (MobRole::Wave, &MINION_TAGS[..])
    };
    let adds = adds_of(&content.data.mob(kind).prefab, large);
    let kinds = adds.iter().filter_map(|add| content.data.by_prefab(add));
    kinds
        .map(|kind| {
            let mut seed = content.mob_seed(kind, level, role);
            for tag in tags {
                if !seed.tags.iter().any(|held| held == tag) {
                    seed.tags.push((*tag).to_owned());
                }
            }
            seed
        })
        .collect()
}

/// The chest a boss of `kind` in a large dungeon's boss's role (`large`) or a small one's leaves in
/// place of its class's `chest`: its kill row's own (world_quests.yaml `chest`) where biomes.yaml
/// lists it ([`Prop::OwnChest`]), else `chest`.
pub(crate) fn own_chest(data: &crate::data::Data, kind: MobId, large: bool, chest: Prop) -> Prop {
    let Prop::Chest(biome, class) = chest else {
        return chest;
    };
    let quests = crate::world_quests::WorldQuests::builtin();
    let row = quests.kill(large, &data.mob(kind).prefab);
    let own = row.and_then(|row| data.own_chest(row.chest.as_deref()?, biome, class));
    own.unwrap_or(chest)
}

/// Whether the kill of a mob of the roster row `row` with the tags `tags` (its prefab's and its
/// birth's) pays experience (OBSERVED, gems D2b): not a minion's ([`MINION_TAG`]) nor a gem
/// world's assault wave mob's ([`ASSAULT_TAG`]) or swarm mob's ([`SWARM_TAG`], INFERRED) nor a
/// row's that says `xp: false` (mobs.yaml).
#[must_use]
pub fn pays(row: Option<&Mob>, tags: &[String]) -> bool {
    let quiet = |tag: &String| {
        [MINION_TAG, ASSAULT_TAG, SWARM_TAG]
            .iter()
            .any(|quiet| tag.eq_ignore_ascii_case(quiet))
    };
    !tags.iter().any(quiet) && row.is_none_or(|row| row.xp)
}

impl Instance {
    /// The kill-quest adds of the woken dungeon at `origin`'s bosses (module docs): a boss that
    /// used an ability has them due [`ADDS_AFTER`] later, and bears them then beside it, within
    /// the world's `max_mobs`, activated a moment after and its quest's 0xC2 s1 holding them; a
    /// boss dead first bears none.
    pub(crate) fn bear_adds(&mut self, origin: [i32; 3], now: Instant) -> Vec<Outgoing> {
        let Some(run) = self.runs.runs.get(&origin) else {
            return Vec::new();
        };
        let mut due = Vec::new();
        for &mob in &run.mobs {
            let Some(mind) = self.sim.ents.brain.get_mut(&mob) else {
                continue;
            };
            let (dead, engaged) = (mind.ai.dead(), mind.engaged());
            let Some((_, at)) = mind.adds.as_mut() else {
                continue;
            };
            if dead {
                mind.adds = None;
            } else if engaged && at.is_none() {
                *at = Some(now + ADDS_AFTER);
            } else if at.is_some_and(|at| at <= now) {
                let (seeds, _) = mind.adds.take().unwrap_or_default();
                due.push((mob, mind.ai.position(now), mind.view.home, seeds));
            }
        }
        let max = self.content().data.tuning().world.max_mobs;
        let mut events = Vec::new();
        for (boss, [x, y, z], home, seeds) in due {
            let room = max.saturating_sub(self.sim.mobs_held(false));
            let mut born = Vec::new();
            for (index, seed) in seeds.iter().take(room).enumerate() {
                let side = if index % 2 == 0 { ADD_STEP } else { -ADD_STEP };
                let view = self.born(seed, [x + side, y, z], home, 0.0, now);
                events.extend(self.birth_told(&view, now));
                born.push(view.entity);
            }
            let activate = now + crate::dungeon_runs::ACTIVATE_AFTER;
            let activations = born.iter().map(|&add| (activate, add, false));
            self.runs.activations.extend(activations);
            if let Some(run) = self.runs.runs.get_mut(&origin) {
                run.mobs.extend(&born);
            }
            let kills = self.runs.quests.get_mut(&origin).into_iter().flatten();
            for kill in kills.filter(|kill| kill.target == Some(boss)) {
                if let Objective::Kill {
                    born: Some(quest), ..
                } = &mut kill.quest.objective
                {
                    quest.adds.clone_from(&born);
                }
            }
            debug!(world = %self.id(), ?boss, adds = born.len(), "a boss's quest adds came");
        }
        events
    }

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
                let mut chest = Prop::Chest(biome, KitClass::Lair);
                if let Foe::Boss(kind, _) = quarry.foe {
                    chest = own_chest(&self.content().data, kind, false, chest);
                }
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
            // A gem world's Large: its union box (OBSERVED, notes/sky/gap-1-1.md §4: the death
            // knight dungeon's quest box exactly that union; gap-2-6 §3).
            QuestRole::Boss if dungeon.box_record() => Some(dungeon.union_box()),
            QuestRole::Lair | QuestRole::Boss => None,
        };
        let target = quarry.born();
        let quests = crate::world_quests::WorldQuests::builtin();
        let large = role == QuestRole::Boss;
        let mut chest_prefab = None;
        let (objective, quest_name) = match quarry.foe {
            Foe::Boss(kind, born) => {
                let boss = self.content().data.mob(kind).prefab.clone();
                let name = self.content().mob_name(kind, large);
                let row = quests.kill(large, &boss);
                let quest = row.map(|row| row.quest.clone());
                chest_prefab = row.and_then(|row| row.chest.clone());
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
                // A swarm's totem names its swarm (module docs).
                None => match name.as_deref().and_then(|name| quests.swarm_named(name)) {
                    Some(swarm) => (Objective::Swarm(swarm.clone()), name),
                    None => (Objective::Skulls(waves), name),
                },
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
            chest_prefab,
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
            Objective::Skulls(_) | Objective::Swarm(_) | Objective::Invasion(_) => {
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
            let per_kill = self.lair_per_kill();
            for out in done {
                let session = out.to;
                events.push(out);
                let class = crate::dungeons::KitClass::Lair;
                events.extend(self.sim.clear_experience(session, zone, class, per_kill));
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

/// How many mobs the swarm `swarm` calls at a call, `born` of it born and `alive` of them alive
/// (module docs): at most `call`, `live` alive and `kills` born.
fn swarm_due(swarm: &Swarm, born: usize, alive: usize) -> usize {
    let at_most = |count: u32| usize::try_from(count).unwrap_or(usize::MAX);
    let room = at_most(swarm.live).saturating_sub(alive);
    let left = at_most(swarm.kills).saturating_sub(born);
    at_most(swarm.call).min(room).min(left)
}

/// Whether the swarm `swarm`, its mobs born `mobs` each with whether it died, is won: as many died
/// as must (module docs).
pub(crate) fn swarm_won(swarm: &Swarm, mobs: &[(EntityId, bool)]) -> bool {
    let killed = mobs.iter().filter(|&&(_, died)| died).count();
    killed >= usize::try_from(swarm.kills).unwrap_or(usize::MAX)
}

/// What a swarm's quest shows of its mobs born `mobs`, each with whether it died, while it runs
/// (`running`).
pub(crate) fn swarm_stage(mobs: &[(EntityId, bool)], running: bool) -> Stage {
    let live = mobs.iter().filter(|&&(_, died)| !died);
    Stage::Swarm {
        live: live.map(|&(mob, _)| mob).collect(),
        killed: mobs.iter().filter(|&&(_, died)| died).count(),
        running,
    }
}

impl Instance {
    /// The swarm of the totem `prop` of the dungeon woken at `origin` calls its mobs at `now`
    /// (module docs): at its start, or at a look after deaths (`died`) or while it lacks some, as
    /// many as it may within the world's `max_mobs`, around its totem as an assault's wave; its
    /// quest told its mobs alive and its count when any came or died. A start that finds no room
    /// leaves its totem armed.
    pub(crate) fn call_swarm(
        &mut self,
        origin: [i32; 3],
        prop: EntityId,
        died: bool,
        now: Instant,
    ) -> Vec<Outgoing> {
        let run = self.runs.runs.get(&origin);
        let Some(totem) = run.and_then(|run| run.totems.iter().find(|t| t.prop == prop)) else {
            return Vec::new();
        };
        let Some(swarm) = totem.skulls.swarm.as_ref() else {
            return Vec::new();
        };
        let (at, level, reach) = (totem.at, totem.level, totem.skulls.reach);
        let starting = totem.wave.is_none();
        let mobs = totem.wave.as_ref().map_or(&[][..], |wave| &wave.mobs[..]);
        let alive = mobs.iter().filter(|&&(_, died)| !died).count();
        let due = swarm_due(swarm, mobs.len(), alive);
        let content = std::sync::Arc::clone(self.content());
        let kind = content.data.by_prefab(&swarm.prefab());
        let seed = kind.map(|kind| {
            let mut seed = content.mob_seed(kind, level, MobRole::Wave);
            for tag in &totem.skulls.tags {
                if !seed.tags.contains(tag) {
                    seed.tags.push(tag.clone());
                }
            }
            seed
        });
        let room = (content.data.tuning().world.max_mobs).saturating_sub(self.sim.mobs_held(false));
        let mut born = Vec::new();
        if let Some(seed) = seed {
            for cell in self.wave_places(at, reach, due.min(room)) {
                let stand = crate::dungeon_runs::stand(cell);
                born.push(self.born(&seed, stand, cell, 0.0, now));
            }
        }
        if starting && born.is_empty() {
            debug!(world = %self.id(), ?at, "a swarm's mobs find no room; its totem stays armed");
            return Vec::new();
        }
        if born.is_empty() && !died {
            return Vec::new();
        }
        let ids: Vec<EntityId> = born.iter().map(|view| view.entity).collect();
        let mut change = None;
        if let Some(run) = self.runs.runs.get_mut(&origin) {
            run.mobs.extend(&ids);
            if let Some(totem) = run.totems.iter_mut().find(|totem| totem.prop == prop) {
                let wave = totem.wave.get_or_insert_with(|| Running {
                    index: 0,
                    mobs: Vec::new(),
                    since: now,
                    titan: false,
                    called: None,
                });
                wave.mobs.extend(ids.iter().map(|&mob| (mob, false)));
                let stage = swarm_stage(&wave.mobs, true);
                change = Some(changed(totem, stage));
            }
        }
        if starting {
            self.runs.started.get_or_insert(now);
            self.arm(prop, false);
        }
        debug!(world = %self.id(), ?at, born = ids.len(), "a swarm's call");
        let mut told = Vec::new();
        let activate = now + crate::dungeon_runs::ACTIVATE_AFTER;
        for view in &born {
            told.extend(self.birth_told(view, now));
            self.runs.activations.push((activate, view.entity, false));
        }
        told.extend(
            change
                .iter()
                .flat_map(|event| self.quest_told(origin, at, event)),
        );
        told
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// gems D2b 2 and C19, C20 at a slowdown of 1 (OBSERVED DW and Skylands): a kill pays 66 at L6,
    /// 94 at L8 and 126 at L12; a lair or room quest 2,520 and a Large one 11,340 at L12; a file's
    /// `xp.lair_per_kill` of 34.85 (the Skylands') pays 3,276 at L8 in place of the row; a quest
    /// minion's, a boss-minion's and an `xp: false` row's kill (krampus_angry's, D14) none.
    #[test]
    fn official_experience_at_a_slowdown_of_1_and_none_for_minions() {
        let data = crate::data::Data::builtin();
        let xp = crate::data::Xp {
            slowdown: 1.0,
            ..data.tuning().xp.clone()
        };
        let paid =
            |row: &[u32; 16], level: usize, times: f64| xp.slowed(f64::from(row[level]) * times);
        assert_eq!(
            [6, 8, 12].map(|level| paid(&xp.kill, level, 1.0)),
            [66, 94, 126]
        );
        assert_eq!(paid(&xp.lair, 12, 1.0), 2_520);
        assert_eq!(paid(&xp.lair, 12, xp.dungeon_factor), 11_340);
        let text = format!(
            "{}\nxp: {{lair_per_kill: 34.85, src: test}}\n",
            crate::worlds::adventure2::DROWNED_YAML
        );
        let own = &crate::worlds::Biome::DROWNED;
        let file = crate::worlds::adventure2::Adventure2::parse("drowned", &text, own).unwrap();
        let per_kill = file.lair_per_kill.unwrap();
        assert_eq!(paid(&xp.kill, 8, per_kill), 3_276);
        // Minions and `xp: false` rows pay nothing.
        let tags = |tags: &[&str]| tags.iter().map(|&tag| tag.to_owned()).collect::<Vec<_>>();
        let cannoneer = data
            .by_prefab("npc/biped_pirate_cannoneer")
            .map(|kind| data.mob(kind));
        assert!(pays(cannoneer, &tags(&["quest"])));
        assert!(!pays(cannoneer, &tags(&BOSS_MINION_TAGS)));
        assert!(!pays(None, &tags(&MINION_TAGS)));
        let quiet = cannoneer.map(|row| Mob {
            xp: false,
            ..row.clone()
        });
        assert!(!pays(quiet.as_ref(), &[]));
    }
}
