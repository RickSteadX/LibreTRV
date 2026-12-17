//! The Cursed Skulls of a Shadow Tower run's rooms (WIKI ST). An awake room stands a totem
//! ([`Prop::Skulls`], `quest_assault_trigger`: FACT "Cursed Skulls", "Press `[HK:Loot]` to activate
//! the cursed skulls."; OBSERVED a spawned entity, an interaction's target, in S1) at each of its
//! quest spots (tag 3) and at its boss spot (tag 4) whose quest has not ended. The Loot key, an
//! interaction or a hit (the client sends none, FACT) starts its waves ([`Skulls`]); after the last
//! its quest has ended and its rewards fall. The sources of the rules:
//! - While its waves run its body's mask is 0 ([`armed_mask`]; OBSERVED, the official start's 0;
//!   INFERRED, the re-arm); at a quest's end a dungeon chest ([`Prop::QuestChest`]) comes in the
//!   same tick (OBSERVED, every official quest's end).
//! - A room with no living player while a wave runs is a wipe: its mobs go, with no death or kill
//!   (`Sim::take_away`), and its totem is armed again; a Pinnacle's waits `wipe_after` (OBSERVED
//!   103-463 capture, 2 of 2) and raises its dead [`RAISE_AFTER`] later (OBSERVED, the
//!   wipe's dead).
//! - The run's clock starts at its first totem's first start and a wipe does not reset it (OBSERVED
//!   103-463 capture); a Titan's fall clears the floor in its death's frame (OBSERVED).
//! - Each totem names its quest ([`WorldEvent::QuestShown`]): the client accepts the Loot key or a
//!   hit only while that quest is there and not started (FACT, `FUN_14082d200`; OBSERVED, 21 of 21
//!   official totems), and the HUD counts its waves (FACT, `FUN_140820600`); it stays after its end
//!   until the room sleeps (OBSERVED).
//!
//! The roles are ours: the waves' mobs [`MobRole::Wave`], the mini bosses and the Dream Monster
//! [`MobRole::MiniBoss`]; a Titan's is `!titan`'s.
//!
//! An adventure dungeon's spot may hold Cursed Skulls in place of its boss (OBSERVED, the aw and na
//! captures: 77 of 294 lair quests, 44 of 99 large dungeons' lesser ones): a lair's boss spot or a
//! large dungeon's lesser spot, never a recipe lair's or a large dungeon's boss's (0 of 45 each).
//! The same layout held skulls in one world and a boss in another, so a spot draws once, with a
//! seed of its own, at its biome's share (biomes.yaml `dungeons.skulls`). Its totem names the
//! spot's quest, an assault quest in the form of its boss's ([`crate::kill_quests`]): it goes with
//! its map column, the wave with it, and it ends as the boss's would, its chest at its rewards and
//! a boss spot's the dungeon's clear (OBSERVED, the 3 ends seen). The quest is one of its biome's
//! named assaults, drawn with a seed of its spot ([`crate::world_quests`]; OBSERVED, each official
//! skull quest ran its own fixed two waves); a biome with none holds no skulls. A wipe is as a
//! room's, among the players within the dungeons' `wake_reach` of it (ours).
//!
//! Each quest's end credits it to the players it ran for ([`WorldEvent::QuestCompleted`]): a
//! room's tag 3 at its end, to the players in its room, by its floor type's name; a boss spot's
//! with its room's clear (`Instance::clear_if_won`), a Pinnacle's by its floor set's name
//! (INFERRED: `$Quest_Complete` at each of the 6 Titans' ends of the stboss capture).

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tracing::{debug, info, warn};

use crate::content::WorldContent;
use crate::dungeon_runs::{ChestRole, Prop, Run, RunProp, stand};
use crate::dungeons::{KitClass, PlacedDungeon, Spot};
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::geom::BlockPos;
use crate::instance::{Instance, spot_draw as draw};
use crate::loot_tags::Roll;
use crate::mobs::{MobRole, MobSeed};
use crate::pads::RoomRun;
use crate::tower::{Difficulty, FloorQuest, RoomKind, TowerData};
use crate::worlds::Biome;

/// The salts of an adventure dungeon spot's draws of its skulls and of their quest (ours).
const SKULLS_DRAW: u64 = 0x5c11;
const SKULL_QUEST_DRAW: u64 = 0x3a0b_0000;

/// How long after a Pinnacle's dead player was taken to its room's arrival it lives again
/// (module docs; OBSERVED 103-463 capture: 0.08 and 0.12 s).
pub const RAISE_AFTER: Duration = Duration::from_millis(100);

/// A wave: its mobs' prefabs, one a mob, their role, what each player in its room rolls at the
/// death of one, and a Pinnacle's floor.
#[derive(Debug, Clone, PartialEq)]
pub struct Wave {
    /// The prefabs.
    pub mobs: Vec<String>,
    /// Their role.
    pub role: MobRole,
    /// The rolls.
    pub loot: Vec<Roll>,
    /// A Pinnacle's: its floor, from 1, whose Titan is its one mob.
    pub titan: Option<usize>,
}

/// A room's Cursed Skulls (module docs): the waves at its quest spots and at its boss spot, how
/// far around a totem a wave's mobs stand, and who stands in for a Titan that cannot be born.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Skulls {
    /// A tag 3's waves.
    pub quest: Vec<Wave>,
    /// The tag 4's waves.
    pub boss: Vec<Wave>,
    /// How far around its totem a wave's mobs stand, in blocks.
    pub reach: i32,
    /// Where its quests leave their rewards, from their totems' cells.
    pub rewards: [f32; 3],
    /// The prefab born in a Titan's place when it cannot be: the Dream Monster's (ours).
    pub stand_in: String,
    /// How long after a Pinnacle's last death its wipe comes.
    pub wipe_after: Duration,
    /// A Pinnacle's quest's text and region.
    pub titan_quest: Option<FloorQuest>,
    /// A tag 3's quest's name, its 0xC0 f21 ([`crate::world_quests`]).
    pub quest_name: Option<String>,
    /// The tag 4's quest's name.
    pub boss_name: Option<String>,
    /// The Shadow Colosseum's: its one wave is an invasion ([`crate::invasions`]).
    pub invasion: Option<Arc<crate::worlds::adventure2::Colosseum>>,
    /// The tags its waves' mobs are born with beside their prefabs' (a gem kit's assault's).
    pub tags: Vec<String>,
    /// A gem kit's swarm, which it runs in place of waves ([`crate::kill_quests`]).
    pub swarm: Option<crate::world_quests::Swarm>,
}

impl Skulls {
    /// The Cursed Skulls of a room of `kind` of `tower` (module docs): a dungeon's two tag-3 waves
    /// and the Dream Monster's, a Pinnacle's one tag-4 wave of its floor's Titan; none for a floor
    /// or floor type the data lacks.
    #[must_use]
    pub fn of(kind: RoomKind, tower: &TowerData) -> Self {
        let wave = |mobs, role, loot: &[Roll], titan| Wave {
            mobs,
            role,
            loot: loot.to_vec(),
            titan,
        };
        let (mut titan_quest, mut quest_name, mut boss_name) = (None, None, None);
        let (quest, boss) = match kind {
            RoomKind::Pinnacle(floor) => {
                let row = floor.checked_sub(1).and_then(|at| tower.floors.get(at));
                let Some(row) = row else {
                    return Self::default();
                };
                titan_quest = Some(row.quest.clone());
                boss_name = Some(row.set.clone());
                let titan = wave(vec![row.titan.clone()], MobRole::Boss, &[], Some(floor));
                (Vec::new(), vec![titan])
            }
            RoomKind::Dungeon(_) => {
                let Some(kind) = kind.floor_type(tower) else {
                    return Self::default();
                };
                quest_name = Some(kind.quest.clone());
                let [mobs, mini_bosses] = kind.waves();
                let quest = vec![
                    wave(mobs, MobRole::Wave, &[], None),
                    wave(mini_bosses, MobRole::MiniBoss, &tower.drops, None),
                ];
                let dream = vec![tower.dream_monster.clone()];
                (
                    quest,
                    vec![wave(dream, MobRole::MiniBoss, &tower.drops, None)],
                )
            }
        };
        Self {
            quest,
            boss,
            reach: tower.wave_reach,
            rewards: tower.rewards,
            stand_in: tower.dream_monster.clone(),
            wipe_after: Duration::try_from_secs_f32(tower.wipe_after).unwrap_or_default(),
            titan_quest,
            quest_name,
            boss_name,
            invasion: None,
            tags: Vec::new(),
            swarm: None,
        }
    }

    /// An adventure dungeon spot's Cursed Skulls (module docs): the quest `name` of `waves`, at a
    /// quest spot or a boss spot alike, their mobs within `reach` of its totem, its rewards at its
    /// quest's ([`crate::kill_quests::REWARDS`]).
    #[must_use]
    pub fn of_spot(name: Option<String>, waves: Vec<Wave>, reach: i32) -> Self {
        Self {
            quest: waves.clone(),
            boss: waves,
            reach,
            rewards: crate::kill_quests::REWARDS,
            quest_name: name.clone(),
            boss_name: name,
            ..Self::default()
        }
    }

    /// The Shadow Colosseum's skull ([`crate::invasions`]): its quest, one wave of its invaders.
    #[must_use]
    pub fn invaded(colosseum: &crate::worlds::adventure2::Colosseum, reach: i32) -> Self {
        let wave = Wave {
            mobs: colosseum.invaders(),
            role: MobRole::Wave,
            loot: Vec::new(),
            titan: None,
        };
        Self {
            invasion: Some(Arc::new(colosseum.clone())),
            ..Self::of_spot(Some(colosseum.quest.clone()), vec![wave], reach)
        }
    }

    /// The name of a tag 4's quest at `boss`, else a tag 3's.
    #[must_use]
    pub fn name(&self, boss: bool) -> Option<&str> {
        if boss {
            &self.boss_name
        } else {
            &self.quest_name
        }
        .as_deref()
    }

    /// Its waves' mobs, as its quest names them.
    #[must_use]
    pub fn mobs(&self, boss: bool) -> Vec<Vec<String>> {
        self.waves(boss)
            .iter()
            .map(|wave| wave.mobs.clone())
            .collect()
    }

    /// Whether its boss spot brings a Titan: a Pinnacle's.
    #[must_use]
    pub(crate) fn is_pinnacle(&self) -> bool {
        self.boss.iter().any(|wave| wave.titan.is_some())
    }

    /// Where the quest of a totem at the spot `at` leaves its rewards (module docs).
    #[must_use]
    pub fn rewards_at(&self, at: [i32; 3]) -> [f32; 3] {
        let [x, y, z] = at.map(|at| at as f32);
        let [dx, dy, dz] = self.rewards;
        [x + dx, y + dy, z + dz]
    }

    /// A tag 4's waves at `boss`, else a tag 3's.
    fn waves(&self, boss: bool) -> &[Wave] {
        if boss { &self.boss } else { &self.quest }
    }
}

/// Where a totem's quest stands ([`WorldEvent::QuestChanged`]).
#[derive(Debug, Clone, PartialEq)]
pub enum Stage {
    /// No wave runs: a wipe armed it again.
    Waiting,
    /// A wave of it runs, as it began or for a player who comes later.
    Wave {
        /// Which of its waves.
        index: usize,
        /// Its mobs, each with whether it died.
        mobs: Vec<(EntityId, bool)>,
    },
    /// Mobs of its running wave died.
    Killed {
        /// Which of its waves.
        index: usize,
        /// How many mobs the wave has.
        count: usize,
        /// Their places in it.
        places: Vec<usize>,
    },
    /// It ended.
    Ended {
        /// At the end itself, where its rewards are ([`Skulls::rewards_at`]); `None` for a player
        /// who comes later.
        granted: Option<[f32; 3]>,
    },
    /// A swarm's, as it runs or waits ([`crate::kill_quests`]).
    Swarm {
        /// Its mobs alive.
        live: Vec<EntityId>,
        /// How many of its mobs died.
        killed: usize,
        /// Whether it runs.
        running: bool,
    },
}

/// The collision mask of an armed totem's body, its prefab's 0x0A f11 (FACT 209); `None` for a
/// prefab with no rigid body. A totem's is 0 while its waves run (module docs).
#[must_use]
pub fn armed_mask(content: &WorldContent) -> Option<i64> {
    let path = content.data.prop_prefab(Prop::Skulls);
    let prefab = content.prefabs.get(path)?;
    prefab.rigid_body.as_ref().map(|body| body.mask)
}

/// Whether `totem`, among the room's standing `totems`, may start once no wave of it runs: at the
/// boss spot, once every tag-3 quest of the room has ended.
pub(crate) fn unlocked(totems: &[Totem], totem: &Totem) -> bool {
    !totem.boss || totems.iter().all(|other| other.boss)
}

/// The change of `totem`'s quest to `stage`.
pub(crate) fn changed(totem: &Totem, stage: Stage) -> WorldEvent {
    WorldEvent::QuestChanged {
        quest: totem.quest,
        totem: totem.prop,
        stage,
    }
}

/// The change of `totem`'s quest back to waiting, at a wipe or its dungeon's sleep: the
/// Colosseum's in its own form ([`crate::invasions`]).
pub(crate) fn waiting(totem: &Totem) -> WorldEvent {
    if totem.skulls.swarm.is_some() {
        return changed(totem, crate::kill_quests::swarm_stage(&[], false));
    }
    if totem.skulls.invasion.is_none() {
        return changed(totem, Stage::Waiting);
    }
    WorldEvent::InvasionChanged {
        quest: totem.quest,
        totem: totem.prop,
        change: crate::invasions::InvasionChange::Waiting,
    }
}

/// A wave's loot due to a player where its mob fell (module docs), the registry's to roll and
/// drop ([`Instance::take_wave_loot`]).
#[derive(Debug)]
pub(crate) struct WaveLoot {
    pub(crate) owner: SessionId,
    pub(crate) at: [f32; 3],
    pub(crate) rolls: Vec<Roll>,
    pub(crate) difficulty: Difficulty,
}

/// An adventure dungeon's spots that hold Cursed Skulls, each with its own.
pub(crate) type SkullSpots = Vec<([i32; 3], Arc<Skulls>)>;

/// A totem standing in an awake room or adventure dungeon.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Totem {
    pub(crate) at: [i32; 3],
    /// The yaw its spot faces: a boss spot's ([`PlacedDungeon::boss_spot`]), else 0.
    pub(crate) yaw: f32,
    /// Whether it stands at the boss spot (tag 4).
    pub(crate) boss: bool,
    pub(crate) prop: EntityId,
    /// Its quest's entity.
    pub(crate) quest: EntityId,
    /// Its wave while one runs.
    pub(crate) wave: Option<Running>,
    /// Its waves: its room's, or its spot's own.
    pub(crate) skulls: Arc<Skulls>,
    /// Its waves' mobs' zone level.
    pub(crate) level: u8,
}

/// A totem's wave that runs.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Running {
    pub(crate) index: usize,
    /// Its mobs, each with whether its quest told it died.
    pub(crate) mobs: Vec<(EntityId, bool)>,
    pub(crate) since: Instant,
    /// Whether it is a Pinnacle's Titan's.
    pub(crate) titan: bool,
    /// The Shadow Colosseum's invaders' calls ([`crate::invasions`]).
    pub(crate) called: Option<crate::invasions::Called>,
}

impl Running {
    /// The wave as its quest tells it.
    pub(crate) fn stage(&self) -> Stage {
        let (index, mobs) = (self.index, self.mobs.clone());
        Stage::Wave { index, mobs }
    }
}

impl Instance {
    /// The totems of the room `dungeon`, woken at `origin` as `room`, whose quests have not
    /// ended (module docs), told of by the caller ([`Instance::quest_shown`]).
    pub(crate) fn raise_skulls(
        &mut self,
        origin: [i32; 3],
        dungeon: &PlacedDungeon,
        room: &RoomRun,
    ) -> Vec<Totem> {
        let skulls = Arc::new(room.skulls.clone());
        let spots = dungeon.spots();
        let quests = spots.iter().filter(|(spot, _)| *spot == Spot::Quest);
        let quests = quests
            .filter(|_| !skulls.quest.is_empty())
            .map(|&(_, at)| (at, 0.0, false));
        let boss = dungeon.boss_spot().filter(|_| !skulls.boss.is_empty());
        let boss = boss.map(|(at, yaw)| (at, yaw, true));
        let mut totems = Vec::new();
        for (at, yaw, boss) in quests.chain(boss) {
            if self.runs.ended.contains(&at) {
                continue;
            }
            let (prop, quest) = (self.sim.ids.next(), self.sim.ids.next());
            totems.push(self.raise_totem(
                origin,
                Totem {
                    at,
                    yaw,
                    boss,
                    prop,
                    quest,
                    wave: None,
                    skulls: Arc::clone(&skulls),
                    level: room.level,
                },
            ));
        }
        totems
    }

    /// `totem` stands in the run woken at `origin`.
    fn raise_totem(&mut self, origin: [i32; 3], totem: Totem) -> Totem {
        let entry = RunProp {
            prop: Prop::Skulls,
            run: crate::dungeon_runs::RunKey::Dungeon(origin),
            partner: None,
        };
        self.spawn_prop(totem.prop, entry, stand(totem.at));
        totem
    }

    /// The spots of the adventure dungeon `dungeon` of `biome` that hold Cursed Skulls in place of
    /// a boss (module docs), with their quest: a lair's boss spot `boss` at the biome's `lair`
    /// share, a large dungeon's lesser spots `lesser` at its `lesser` share, each by its own draw
    /// and drawing its quest among the biome's assaults; none for a biome with no assault. The
    /// Shadow Colosseum's boss spot always, with its invasion ([`crate::invasions`]).
    pub(crate) fn skull_spots(
        &self,
        dungeon: &PlacedDungeon,
        biome: Biome,
        boss: Option<[i32; 3]>,
        lesser: &[[i32; 3]],
    ) -> SkullSpots {
        let data = &self.content().data;
        let reach = data.tuning().dungeons.skull_reach;
        // The Shadow Colosseum's one skull, always ([`crate::invasions`]).
        if let Some(colosseum) = crate::invasions::colosseum_of(dungeon) {
            let skulls = Arc::new(Skulls::invaded(colosseum, reach));
            return boss.map(|at| (at, skulls)).into_iter().collect();
        }
        let shares = data.dungeon_row(biome).skulls;
        let spots: Vec<[i32; 3]> = match dungeon.class {
            KitClass::Lair => (boss.into_iter())
                .filter(|&at| draw(at, SKULLS_DRAW) < shares.lair)
                .collect(),
            KitClass::Large => (lesser.iter().copied())
                .filter(|&at| draw(at, SKULLS_DRAW) < shares.lesser)
                .collect(),
            _ => Vec::new(),
        };
        let assaults = crate::world_quests::WorldQuests::builtin().assaults(biome);
        let skulls = |at: [i32; 3]| {
            let at_most = assaults.len().saturating_sub(1);
            let pick = (draw(at, SKULL_QUEST_DRAW) * assaults.len() as f64) as usize;
            let assault = assaults.get(pick.min(at_most))?;
            let wave = |mobs| Wave {
                mobs,
                role: MobRole::Wave,
                loot: Vec::new(),
                titan: None,
            };
            let waves = assault.mobs().into_iter().map(wave).collect();
            let name = assault.quest.clone();
            Some((at, Arc::new(Skulls::of_spot(name, waves, reach))))
        };
        spots.into_iter().filter_map(skulls).collect()
    }

    /// The skull spots of a gem world's kit planned as `plan` ([`crate::dungeon_runs::KitPlan`]),
    /// in a zone of `zone_tags`, in a world made during the events `live`: each controller whose
    /// quest is an assault, its waves its row's, their mobs born tagged `assaultquest`,
    /// `dungeon` in a Large, `quest` and the zone's tags (OBSERVED DW, water/gap-1-2 §3: a room
    /// assault's mobs [assaultquest, dungeon, quest, zone tags]), whose kills pay nothing
    /// ([`crate::kill_quests::pays`]); or a swarm, its mobs so tagged with its own tag first
    /// (INFERRED, [`crate::kill_quests`]). Its totem stands on the controller's cell
    /// ([`Instance::raise_spot_skulls`]).
    pub(crate) fn planned_skulls(
        &self,
        dungeon: &PlacedDungeon,
        plan: &crate::dungeon_runs::KitPlan,
        zone_tags: &[&str],
        live: &[&str],
    ) -> SkullSpots {
        use crate::kill_quests::{ASSAULT_TAG, DUNGEON_TAG, SWARM_TAG};
        let reach = self.content().data.tuning().dungeons.skull_reach;
        let quests = crate::world_quests::WorldQuests::builtin();
        let large = (dungeon.class == KitClass::Large).then_some(DUNGEON_TAG);
        let tagged = |first| {
            let tags = [first].into_iter().chain(large).chain(["quest"]);
            (tags.chain(zone_tags.iter().copied()))
                .map(str::to_owned)
                .collect::<Vec<String>>()
        };
        let tags = tagged(ASSAULT_TAG);
        let controllers = plan.boss.iter().chain(&plan.rooms);
        let spots = controllers.filter_map(|controller| {
            let quest = controller.quest.as_deref()?;
            if let Some(swarm) = quests.swarm_named(quest) {
                let skulls = Skulls {
                    tags: tagged(SWARM_TAG),
                    swarm: Some(swarm.clone()),
                    ..Skulls::of_spot(Some(swarm.quest.clone()), Vec::new(), reach)
                };
                return Some((controller.at, Arc::new(skulls)));
            }
            let assault = quests.assault_named(quest, live)?;
            let wave = |mobs| Wave {
                mobs,
                role: MobRole::Wave,
                loot: Vec::new(),
                titan: None,
            };
            let waves = assault.mobs().into_iter().map(wave).collect();
            let skulls = Skulls {
                tags: tags.clone(),
                ..Skulls::of_spot(assault.quest.clone(), waves, reach)
            };
            Some((controller.at, Arc::new(skulls)))
        });
        spots.collect()
    }

    /// The totems of the adventure dungeon woken at `origin` at its skull `spots`, its boss spot
    /// and its yaw `boss`, each naming its spot's quest ([`crate::kill_quests`]), with its waves'
    /// mobs at `level`; none at a spot whose quest ended. Told of by the caller.
    pub(crate) fn raise_spot_skulls(
        &mut self,
        origin: [i32; 3],
        spots: SkullSpots,
        boss: Option<([i32; 3], f32)>,
        level: u8,
    ) -> Vec<Totem> {
        let mut totems = Vec::new();
        for (at, skulls) in spots {
            let kills = self.runs.quests.get(&origin).into_iter().flatten();
            let mut open = kills.filter(|kill| !kill.quest.ended);
            let Some(quest) = open
                .find(|kill| kill.quest.at == at)
                .map(|kill| kill.quest.quest)
            else {
                continue;
            };
            let yaw = boss.filter(|&(spot, _)| spot == at).map(|(_, yaw)| yaw);
            let totem = Totem {
                at,
                yaw: yaw.unwrap_or(0.0),
                boss: yaw.is_some(),
                prop: self.sim.ids.next(),
                quest,
                wave: None,
                skulls,
                level,
            };
            totems.push(self.raise_totem(origin, totem));
        }
        totems
    }

    /// The standing totem `prop`, and its room's run.
    pub(crate) fn standing(&self, prop: EntityId) -> Option<(&Run, &Totem)> {
        let run = self
            .runs
            .runs
            .get(&self.sim.ents.prop.get(&prop)?.run.dungeon()?)?;
        Some((run, run.totems.iter().find(|totem| totem.prop == prop)?))
    }

    /// What a player is told of the quest of the totem `prop` (module docs), after the totem: the
    /// quest once the totem may start, then its wave while one runs.
    pub(crate) fn quest_shown(&self, prop: EntityId) -> Vec<WorldEvent> {
        let Some((run, totem)) = self.standing(prop) else {
            return Vec::new();
        };
        self.shown(run, totem)
    }

    /// What a player who comes is shown of the awake rooms' ended quests (module docs).
    pub(crate) fn ended_quests_shown(&self) -> Vec<WorldEvent> {
        let runs = self.runs.runs.values();
        let ended = runs.flat_map(|run| run.ended_quests.iter().map(move |totem| (run, totem)));
        let shown = ended.flat_map(|(run, totem)| self.shown(run, totem));
        shown.collect()
    }

    /// The quest of `totem` of `run` once the totem may start or it ended, then its wave or end; an
    /// adventure dungeon's goes with its column instead, its wave with it
    /// ([`Instance::wave_shown`]).
    fn shown(&self, run: &Run, totem: &Totem) -> Vec<WorldEvent> {
        if run.room.is_none() || !unlocked(&run.totems, totem) {
            return Vec::new();
        }
        let mut shown = vec![WorldEvent::QuestShown {
            quest: totem.quest,
            at: totem.at,
            name: totem.skulls.name(totem.boss).map(str::to_owned),
            waves: totem.skulls.mobs(totem.boss),
            titan: totem.skulls.titan_quest.clone().filter(|_| totem.boss),
        }];
        if let Some(wave) = &totem.wave {
            shown.push(changed(totem, wave.stage()));
        } else if run.ended_quests.contains(totem) {
            shown.push(changed(totem, Stage::Ended { granted: None }));
        }
        shown
    }

    /// The running wave of the totem naming `quest` in the dungeon woken at `origin`, as a player
    /// who comes is shown it after the quest.
    pub(crate) fn wave_shown(&self, origin: [i32; 3], quest: EntityId) -> Option<WorldEvent> {
        let run = self.runs.runs.get(&origin)?;
        let totem = run.totems.iter().find(|totem| totem.quest == quest)?;
        let wave = totem.wave.as_ref()?;
        if totem.skulls.swarm.is_some() {
            let stage = crate::kill_quests::swarm_stage(&wave.mobs, true);
            return Some(changed(totem, stage));
        }
        let Some(called) = &wave.called else {
            return Some(changed(totem, wave.stage()));
        };
        let state = called.state(wave.since, &wave.mobs);
        Some(WorldEvent::InvasionChanged {
            quest,
            totem: totem.prop,
            change: crate::invasions::InvasionChange::Running(state),
        })
    }

    /// `event` about the quest of the totem at `at` of the run woken at `origin` to the players
    /// who hold the quest: a room's every player, an adventure dungeon's the holders of its column
    /// ([`crate::kill_quests`]).
    pub(crate) fn quest_told(
        &self,
        origin: [i32; 3],
        at: [i32; 3],
        event: &WorldEvent,
    ) -> Vec<Outgoing> {
        match self.runs.runs.get(&origin).and_then(|run| run.room) {
            Some(_) => self.to_all(event),
            None => self.column_told(at, event),
        }
    }

    /// The Loot key or an interaction of the player of `session` at `now`: the waves
    /// of the totem `named`, or without one of the nearest, that may start within the dungeons'
    /// `interact_reach` begin, else a Dark Heart's quest so ([`Instance::use_heart`]); `None` when
    /// none does (or the player is dead), so that a portal in reach takes the key.
    pub(crate) fn use_skulls(
        &mut self,
        session: SessionId,
        named: Option<EntityId>,
        now: Instant,
    ) -> Option<Vec<Outgoing>> {
        let reach = self.content().data.tuning().dungeons.interact_reach;
        let player = self.sim.players.get(&session)?;
        let at = player.position.to_array();
        if player.death.is_some() {
            return None;
        }
        let mut near: Vec<(f32, [i32; 3], EntityId)> = Vec::new();
        for (&origin, run) in &self.runs.runs {
            let totems = run.totems.iter();
            let totems = totems.filter(|totem| named.is_none_or(|named| totem.prop == named));
            let away = totems.map(|totem| (crate::mobs::distance(at, stand(totem.at)), totem));
            let within = away.filter(|(away, _)| *away <= reach);
            near.extend(within.map(|(away, totem)| (away, origin, totem.prop)));
        }
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut near = near.into_iter();
        match near.find(|&(_, origin, prop)| self.may_start(origin, prop)) {
            Some((_, origin, prop)) => Some(self.wave(origin, prop, 0, now)),
            // Else a Dark Heart's quest (crate::dark_hearts).
            None => self.use_heart(session, named, now),
        }
    }

    /// The totems players' hits struck since the last call
    /// ([`crate::instance::Sim::struck_totems`]) start their waves at `now` (module docs).
    pub(crate) fn skulls_struck(&mut self, now: Instant) -> Vec<Outgoing> {
        let mut events = self.hearts_struck(now);
        for prop in std::mem::take(&mut self.sim.struck_totems) {
            let run = (self.sim.ents.prop.get(&prop)).and_then(|entry| entry.run.dungeon());
            if let Some(origin) = run.filter(|&origin| self.may_start(origin, prop)) {
                events.extend(self.wave(origin, prop, 0, now));
            } else if let Some((_, totem)) = self.standing(prop) {
                let (at, boss) = (totem.at, totem.boss);
                debug!(world = %self.id(), ?at, boss, "a struck totem may not start yet");
            }
        }
        events
    }

    /// Whether the totem `prop` of the room woken at `origin` may start: no wave of it runs, and at
    /// the boss spot every tag-3 quest of the room has ended.
    fn may_start(&self, origin: [i32; 3], prop: EntityId) -> bool {
        let Some(run) = self.runs.runs.get(&origin) else {
            return false;
        };
        let totem = run.totems.iter().find(|totem| totem.prop == prop);
        totem.is_some_and(|totem| totem.wave.is_none() && unlocked(&run.totems, totem))
    }

    /// The wave `index` of the totem `prop` of the room woken at `origin` begins at `now` (module
    /// docs): its mobs, born within the world's `max_mobs`, to every player present.
    fn wave(
        &mut self,
        origin: [i32; 3],
        prop: EntityId,
        index: usize,
        now: Instant,
    ) -> Vec<Outgoing> {
        let run = self.runs.runs.get(&origin);
        let Some(totem) = run.and_then(|run| run.totems.iter().find(|t| t.prop == prop)) else {
            return Vec::new();
        };
        let (at, yaw, level) = (totem.at, totem.yaw, totem.level);
        let skulls = Arc::clone(&totem.skulls);
        if skulls.invasion.is_some() {
            return self.begin_invasion_quest(origin, prop, now);
        }
        if skulls.swarm.is_some() {
            return self.call_swarm(origin, prop, false, now);
        }
        let Some(wave) = skulls.waves(totem.boss).get(index) else {
            return Vec::new();
        };
        let content = std::sync::Arc::clone(self.content());
        let room_left = content
            .data
            .tuning()
            .world
            .max_mobs
            .saturating_sub(self.sim.mobs_held(false));
        let (count, reach) = (wave.mobs.len(), skulls.reach);
        let (places, yaw) = if wave.titan.is_some() {
            (vec![at; count], yaw)
        } else {
            (self.wave_places(at, reach, count), 0.0)
        };
        let mut born = Vec::new();
        let run = self.runs.runs.get(&origin);
        let class = run.map(|run| run.dungeon.class);
        let adventure = run.is_some_and(|run| run.room.is_none());
        for (mob, cell) in wave.mobs.iter().zip(places).take(room_left) {
            let Some((seed, fights)) = self.wave_seed((&skulls, level), wave, mob) else {
                continue;
            };
            let view = self.born(&seed, stand(cell), cell, yaw, now);
            // A Titan is its room's boss.
            if let Some(mind) = self.sim.ents.brain.get_mut(&view.entity) {
                mind.boss_of = class.filter(|_| seed.boss);
            }
            born.push((view, fights));
        }
        if born.is_empty() && wave.titan.is_some() {
            // Else it would end at the next look and leave the vault for nothing.
            warn!(world = %self.id(), ?at, "a Pinnacle's Titan is not born; its skulls stay armed");
            return Vec::new();
        }
        if born.is_empty() && adventure {
            // Else its quest would end at the next look with no fight (ours).
            debug!(world = %self.id(), ?at, "a wave's mobs find no room; its skulls stay armed");
            return Vec::new();
        }
        let mobs: Vec<EntityId> = born.iter().map(|(view, _)| view.entity).collect();
        debug!(world = %self.id(), ?at, index, mobs = mobs.len(), "a totem's wave");
        let mut change = None;
        if let Some(run) = self.runs.runs.get_mut(&origin) {
            run.mobs.extend(&mobs);
            if let Some(totem) = run.totems.iter_mut().find(|totem| totem.prop == prop) {
                let titan = wave.titan.is_some();
                let wave = Running {
                    index,
                    mobs: mobs.into_iter().map(|mob| (mob, false)).collect(),
                    since: now,
                    titan,
                    called: None,
                };
                change = Some(changed(totem, wave.stage()));
                totem.wave = Some(wave);
            }
        }
        self.runs.started.get_or_insert(now);
        self.arm(prop, false);
        let floor = wave.titan.and_then(|floor| floor.checked_sub(1));
        let search = floor.and_then(|floor| TowerData::builtin().floors.get(floor)?.search);
        let mut told = Vec::new();
        for (view, fights) in &born {
            told.extend(self.birth_told(view, now));
            let (mob, mut due) = (view.entity, now + crate::dungeon_runs::ACTIVATE_AFTER);
            let mut fighting = false;
            if *fights {
                // Born fighting, it takes its target in its birth's frame, and its activation
                // comes at the next tick, before its first think (crate::mobs).
                let (sim, blocks) = self.sim_and_blocks();
                let target = sim.wake_fighting(&blocks, mob, now);
                told.extend(self.to_all(&WorldEvent::MobAwoke {
                    mob,
                    search,
                    target,
                }));
                (due, fighting) = (now, target.is_some());
            }
            self.runs.activations.push((due, mob, fighting));
        }
        told.extend(
            change
                .iter()
                .flat_map(|event| self.quest_told(origin, at, event)),
        );
        told
    }

    /// The totem `prop`'s body meets hits again when `armed`, else none (module docs).
    pub(crate) fn arm(&mut self, prop: EntityId, armed: bool) {
        let mask = if armed {
            armed_mask(self.content()).unwrap_or(0)
        } else {
            0
        };
        if let Some(body) = self.sim.ents.body.get_mut(&prop) {
            body.mask = mask;
        }
    }

    /// The seed of the mob `mob` of `wave` of `skulls` at `level`, and whether it is born
    /// fighting: a Titan as `!titan` seeds it at the run's difficulty
    /// ([`crate::WorldContent::titan_seed`]) that wakes after tuning.yaml's `titan_wake_ms`, else
    /// its stand-in; any other at the level and the wave's role.
    fn wave_seed(
        &self,
        (skulls, level): (&Skulls, u8),
        wave: &Wave,
        mob: &str,
    ) -> Option<(MobSeed, bool)> {
        let content = self.content();
        let at_level = |mob| {
            let mut seed = content.mob_seed(content.data.by_prefab(mob)?, level, wave.role);
            for tag in &skulls.tags {
                if !seed.tags.contains(tag) {
                    seed.tags.push(tag.clone());
                }
            }
            Some((seed, false))
        };
        let Some(floor) = wave.titan else {
            return at_level(mob);
        };
        let difficulty = self.pads().and_then(|pads| pads.difficulty());
        let Some((_, mut seed)) =
            difficulty.and_then(|difficulty| content.titan_seed(floor, difficulty))
        else {
            warn!(
                world = %self.id(),
                floor,
                "a Pinnacle's Titan cannot be born; the Dream Monster comes"
            );
            return at_level(&skulls.stand_in);
        };
        let sequences = seed.plan.as_ref().map_or(&[][..], |plan| &plan.sequences);
        let engine = sequences.iter();
        let engine = engine.filter(|sequence| sequence.moves.first().is_some_and(|mv| mv.engine));
        let (engine, sequences) = (engine.count(), sequences.len());
        info!(
            world = %self.id(),
            floor,
            titan = %seed.kind,
            sequences,
            engine,
            "a Pinnacle's Titan, its sequences, those on the engine"
        );
        seed.ai.wake = content.data.tuning().ai.titan_wake;
        Some((seed, true))
    }

    /// Where `count` mobs of a wave stand around the totem at `at`: the cells within
    /// `reach` on its level with a block under them and air at feet and head, nearest first, that
    /// a walk from the totem over such cells side by side reaches (ours: none behind a wall or a
    /// barricade), in turn when they are fewer; the totem's own without any.
    pub(crate) fn wave_places(&self, at: [i32; 3], reach: i32, count: usize) -> Vec<[i32; 3]> {
        let [x, y, z] = at;
        let open = self.is_open();
        let solid = |dx, dy, dz| {
            let cell = self.cell_at(BlockPos::new(x + dx, y + dy, z + dz), open);
            cell.is_some_and(|cell| cell.is_solid())
        };
        let free = |[dx, dz]: [i32; 2]| {
            let within = dx.abs().max(dz.abs()) <= reach;
            within && solid(dx, -1, dz) && !solid(dx, 0, dz) && !solid(dx, 1, dz)
        };
        let (mut reached, mut edge) = (BTreeSet::from([[0, 0]]), vec![[0, 0]]);
        while let Some([dx, dz]) = edge.pop() {
            for side in [[dx + 1, dz], [dx - 1, dz], [dx, dz + 1], [dx, dz - 1]] {
                if free(side) && reached.insert(side) {
                    edge.push(side);
                }
            }
        }
        reached.remove(&[0, 0]);
        let mut free: Vec<[i32; 2]> = reached.into_iter().collect();
        free.sort_by_key(|&[dx, dz]| (dx * dx + dz * dz, dx, dz));
        if free.is_empty() {
            free.push([0, 0]);
        }
        let cells = free.iter().cycle().take(count);
        cells.map(|[dx, dz]| [x + dx, y, z + dz]).collect()
    }

    /// The Cursed Skulls of the run woken at `origin`, looked at at `now` (module docs): a wipe
    /// takes the waves' mobs away, with their casts and the mobs they own (a Pinnacle's without
    /// the casts, once its `wipe_after` passed), and arms their totems again; a wave whose mobs
    /// are all gone brings the next, and after the last its totem goes and its quest has ended.
    /// The mobs gone since the last look are told of as died, and those killed leave their wave's
    /// loot due.
    pub(crate) fn tick_skulls(&mut self, origin: [i32; 3], now: Instant) -> Vec<Outgoing> {
        let pads = self.pads().cloned();
        let run = self.runs.runs.get(&origin);
        let Some(run) = run.filter(|run| run.totems.iter().any(|totem| totem.wave.is_some()))
        else {
            return Vec::new();
        };
        let present = self.players_in_run(run, pads.as_deref());
        let players = present
            .iter()
            .filter_map(|session| self.sim.players.get(session));
        let here: Vec<_> = players
            .map(|player| player.death.as_ref().map(|death| death.at))
            .collect();
        let wiped = !here.iter().any(Option::is_none);
        // A Pinnacle's wipe comes `wipe_after` after the room's last death.
        let last_death = here.into_iter().flatten().max();
        let Some(run) = self.runs.runs.get_mut(&origin) else {
            return Vec::new();
        };
        let ents = &self.sim.ents;
        let alive = |mob: &EntityId| ents.brain.contains_key(mob) && !ents.dead(*mob);
        let (mut gone, mut lifted) = (Vec::new(), Vec::new());
        let mut told = Vec::new();
        let mut next = Vec::new();
        let mut looted = Vec::new();
        let mut look_at = None;
        // The swarms that call again, each with whether mobs of it died.
        let mut calls = Vec::new();
        for totem in &mut run.totems {
            let Some(wave) = &mut totem.wave else {
                continue;
            };
            let titan_wipe = last_death.map_or(now, |at| at + totem.skulls.wipe_after);
            if wiped && wave.titan && now < titan_wipe {
                look_at = Some(titan_wipe);
            } else if wiped {
                let mobs = wave.mobs.iter().map(|&(mob, _)| mob).filter(alive);
                if wave.titan {
                    lifted.extend(mobs);
                } else {
                    gone.extend(mobs);
                }
                next.push((totem.prop, None));
                continue;
            }
            let mut places = Vec::new();
            for (at, (mob, died)) in wave.mobs.iter_mut().enumerate() {
                if !*died && !alive(mob) {
                    *died = true;
                    places.push(at);
                }
            }
            let (index, count) = (wave.index, wave.mobs.len());
            let rolls = totem
                .skulls
                .waves(totem.boss)
                .get(index)
                .map(|wave| &wave.loot);
            if let Some(rolls) = rolls.filter(|rolls| !rolls.is_empty()) {
                let dead = places
                    .iter()
                    .map(|&place| (wave.mobs[place].0, rolls.clone()));
                looted.extend(dead);
            }
            let swarm = totem.skulls.swarm.as_ref();
            let over = match (&wave.called, &totem.skulls.invasion, swarm) {
                (Some(called), Some(colosseum), _) => {
                    called.won(colosseum, &wave.mobs, wave.since, now)
                }
                (.., Some(swarm)) => crate::kill_quests::swarm_won(swarm, &wave.mobs),
                _ => wave.mobs.iter().all(|&(_, died)| died),
            };
            if swarm.is_some() {
                // A swarm tells its deaths with its next call (crate::kill_quests).
                if !over {
                    calls.push((totem.prop, !places.is_empty()));
                }
            } else if !places.is_empty() {
                let event = match &wave.called {
                    // The Colosseum's quest counts its invaders and golems instead (crate::invasions).
                    Some(called) => {
                        let gone = places.iter().map(|&place| wave.mobs[place].0).collect();
                        WorldEvent::InvasionChanged {
                            quest: totem.quest,
                            totem: totem.prop,
                            change: called.gone(gone, &wave.mobs),
                        }
                    }
                    None => {
                        let killed = Stage::Killed {
                            index,
                            count,
                            places,
                        };
                        changed(totem, killed)
                    }
                };
                told.push((totem.at, event));
            }
            if over {
                next.push((totem.prop, Some(index + 1)));
            }
        }
        // A pending wipe is looked at when it is due.
        if let Some(due) = look_at {
            let next = self.runs.next_check.map_or(due, |next| next.min(due));
            self.runs.next_check = Some(next);
        }
        // A wipe's mobs go with the mobs they own and what all of them cast; a Pinnacle's casts
        // stay.
        let mut events = self.sim.take_away(gone, now);
        events.extend(self.sim.take_away_leaving_casts(lifted, now));
        let difficulty = pads.as_ref().and_then(|pads| pads.difficulty());
        for (mob, rolls) in looted {
            let (Some(at), Some(difficulty)) = (self.boss_fell(Some(mob), now), difficulty) else {
                continue;
            };
            let loot = present.iter().map(|&owner| WaveLoot {
                owner,
                at,
                rolls: rolls.clone(),
                difficulty,
            });
            self.runs.wave_loot.extend(loot);
        }
        events.extend(
            told.iter()
                .flat_map(|(at, event)| self.quest_told(origin, *at, event)),
        );
        for (prop, index) in next {
            let run = self.runs.runs.get_mut(&origin);
            let totem = run.and_then(|run| run.totems.iter_mut().find(|totem| totem.prop == prop));
            let Some(totem) = totem else {
                continue;
            };
            let (at, armed_again) = (totem.at, waiting(totem));
            let ran = totem.wave.take();
            let (skulls, boss, quest) = (Arc::clone(&totem.skulls), totem.boss, totem.quest);
            match index {
                None => {
                    debug!(world = %self.id(), ?at, "a wipe; the totem is armed again");
                    self.arm(prop, true);
                    events.extend(self.quest_told(origin, at, &armed_again));
                }
                Some(index) if index < skulls.waves(boss).len() => {
                    events.extend(self.wave(origin, prop, index, now));
                }
                Some(_) => {
                    // The Colosseum's invaders still alive leave its count (crate::invasions).
                    if let Some(ran) = ran.filter(|ran| ran.called.is_some()) {
                        let ended = (prop, quest, at);
                        events.extend(self.end_invasion(origin, ended, &ran.mobs));
                    }
                    events.extend(self.end_quest(origin, prop, skulls.rewards_at(at)));
                }
            }
        }
        for (prop, died) in calls {
            events.extend(self.call_swarm(origin, prop, died, now));
        }
        events.extend(self.call_invaders(origin, now));
        events
    }

    /// The players in the run `run`: a room's in its room, an adventure dungeon's within the
    /// dungeons' `wake_reach` of it (module docs).
    pub(crate) fn players_in_run(
        &self,
        run: &Run,
        pads: Option<&crate::pads::Pads>,
    ) -> Vec<SessionId> {
        let reach = self.content().data.tuning().dungeons.wake_reach;
        let inside = |player: &crate::instance::Player| match (run.room, pads) {
            (Some(room), Some(pads)) => pads.room_at(player.position.x) == Some(room),
            (Some(_), None) => false,
            (None, _) => {
                let [x, _, z] = player.position.to_array().map(|v| v.floor() as i32);
                run.dungeon.covers(x, z, reach)
            }
        };
        let players = self.sim.players.iter().filter(|(_, player)| inside(player));
        players.map(|(&session, _)| session).collect()
    }

    /// The quest of the totem `prop` of the run woken at `origin` has ended, its rewards at
    /// `rewards` (module docs): its totem goes. A room's quest stays, a tag 3's chest comes there,
    /// and a boss spot's totem that may start now shows its own, to every player present, then a
    /// tag 3's credit to the players in the room; an adventure dungeon's spot has ended, its
    /// quest's end, chest and credit the boss's would bring ([`crate::kill_quests`]).
    fn end_quest(&mut self, origin: [i32; 3], prop: EntityId, rewards: [f32; 3]) -> Vec<Outgoing> {
        let Some(run) = self.runs.runs.get_mut(&origin) else {
            return Vec::new();
        };
        let Some(index) = run.totems.iter().position(|totem| totem.prop == prop) else {
            return Vec::new();
        };
        let totem = run.totems.remove(index);
        let last = !totem.boss && run.totems.iter().all(|other| other.boss);
        let freed: Vec<EntityId> = if last {
            run.totems.iter().map(|totem| totem.prop).collect()
        } else {
            Vec::new()
        };
        let room = run.room;
        if room.is_some() {
            run.ended_quests.push(totem.clone());
        }
        self.runs.ended.insert(totem.at);
        debug!(world = %self.id(), at = ?totem.at, "a totem's quest ended");
        // The Colosseum's skull's cell goes with it (crate::invasions).
        let unanchored = match totem.skulls.invasion {
            Some(_) => self.stand_skull_cell(totem.at, None),
            None => Vec::new(),
        };
        let Some(position) = self.sim.remove_prop(prop) else {
            return unanchored;
        };
        let removed = WorldEvent::PropRemoved {
            entity: prop,
            position,
        };
        if room.is_none() {
            let mut told = self.to_all(&removed);
            told.extend(unanchored);
            return told;
        }
        let granted = Some(rewards);
        let mut told = vec![changed(&totem, Stage::Ended { granted })];
        if !totem.boss {
            let chest = self.sim.ids.next();
            let entry = RunProp {
                prop: Prop::QuestChest,
                run: crate::dungeon_runs::RunKey::Dungeon(origin),
                partner: None,
            };
            self.spawn_prop(chest, entry, rewards);
            debug!(world = %self.id(), at = ?rewards, "a quest's chest");
            told.extend(self.prop_shown(chest));
        }
        told.push(removed);
        told.extend(freed.into_iter().flat_map(|prop| self.quest_shown(prop)));
        let mut events: Vec<Outgoing> = told.iter().flat_map(|event| self.to_all(event)).collect();
        if !totem.boss {
            let (name, chest) = (totem.skulls.name(false), Some(ChestRole::QuestChest));
            events.extend(self.quest_completed(origin, name, chest));
        }
        events
    }

    /// A quest of the run woken at `origin` ended (module docs): its end credited, `$Quest_Complete`
    /// told, to each player in the run, with its `name` and the role of the chest it left
    /// ([`WorldEvent::QuestCompleted`]): a room's players in its room, an adventure dungeon's in it.
    pub(crate) fn quest_completed(
        &self,
        origin: [i32; 3],
        name: Option<&str>,
        chest: Option<ChestRole>,
    ) -> Vec<Outgoing> {
        let Some(run) = self.runs.runs.get(&origin) else {
            return Vec::new();
        };
        let players = match run.room {
            Some(_) => self.players_in_run(run, self.pads().map(|pads| &**pads)),
            None => self.players_in_dungeons(&[origin]),
        };
        let players = players.into_iter().filter_map(|session| {
            let player = self.sim.players.get(&session)?.entity;
            let done = WorldEvent::QuestCompleted {
                player,
                name: name.map(str::to_owned),
                chest,
            };
            Some(Outgoing::new(session, done))
        });
        players.collect()
    }

    /// The waves' loot due since the last call (module docs).
    pub(crate) fn take_wave_loot(&mut self) -> Vec<WaveLoot> {
        std::mem::take(&mut self.runs.wave_loot)
    }

    /// The dead players a wave holds: those who died in a room during the wave
    /// running there.
    pub(crate) fn held_by_waves(&self) -> BTreeSet<SessionId> {
        let Some(pads) = self.pads() else {
            return BTreeSet::new();
        };
        let runs = self.runs.runs.values();
        let waves = runs.flat_map(|run| {
            let totems = run.totems.iter();
            totems.filter_map(move |totem| Some((run.room?, totem.wave.as_ref()?.since)))
        });
        let waves: Vec<(usize, Instant)> = waves.collect();
        let players = self.sim.players.iter();
        let held = players.filter(|(_, player)| {
            let room = pads.room_at(player.position.x);
            player.death.as_ref().is_some_and(|death| {
                let during =
                    |&(at, since): &(usize, Instant)| Some(at) == room && death.at >= since;
                waves.iter().any(during)
            })
        });
        held.map(|(&session, _)| session).collect()
    }

    /// Whether the Titan of a running wave died or went since the last look.
    pub(crate) fn titan_fell(&self) -> bool {
        let ents = &self.sim.ents;
        let runs = self.runs.runs.values();
        let waves = runs.flat_map(|run| run.totems.iter().filter_map(|totem| totem.wave.as_ref()));
        let mut titans = waves.filter(|wave| wave.titan).flat_map(|wave| &wave.mobs);
        titans.any(|&(mob, told)| !told && (!ents.brain.contains_key(&mob) || ents.dead(mob)))
    }

    /// The dead a Pinnacle's server raises itself, at `now` (module docs): those taken
    /// [`RAISE_AFTER`] ago live again where they went; then each dead player in a Pinnacle that
    /// no wave holds goes to its room's arrival, its `wipe_after` after its death.
    pub(crate) fn raise_dead(&mut self, now: Instant) -> Vec<Outgoing> {
        let raising = std::mem::take(&mut self.runs.raising);
        let (due, waiting): (Vec<_>, Vec<_>) = raising.into_iter().partition(|&(at, _)| at <= now);
        self.runs.raising = waiting;
        let mut events = Vec::new();
        for (_, session) in due {
            events.extend(self.live_again(session, None, now));
        }
        let Some(pads) = self.pads().cloned() else {
            return events;
        };
        let held = self.held_by_waves();
        let mut taken = Vec::new();
        for (&session, player) in &mut self.sim.players {
            let room = pads.run_at(player.position.x);
            let (Some(death), Some(room)) = (player.death.as_ref(), room) else {
                continue;
            };
            let waits = self
                .runs
                .raising
                .iter()
                .any(|&(_, raised)| raised == session);
            let due = death.at + room.skulls.wipe_after;
            if !room.skulls.is_pinnacle() || waits || held.contains(&session) || now < due {
                continue;
            }
            let [x, y, z] = room.arrival;
            player.position = crate::geom::Position::new(x, y, z);
            taken.push((session, player.entity, player.position));
        }
        for (session, entity, spawn) in taken {
            debug!(world = %self.id(), player = %entity, "a Pinnacle's dead is taken to be raised");
            self.runs.raising.push((now + RAISE_AFTER, session));
            events.extend(self.to_all(&WorldEvent::PlayerTaken { entity, spawn }));
        }
        events
    }
}
