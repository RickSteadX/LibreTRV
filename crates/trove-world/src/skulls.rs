//! The Cursed Skulls of a Shadow Tower run's rooms (step T5; WIKI ST). An awake room stands a
//! totem ([`Prop::Skulls`], `quest_assault_trigger`: FACT "Cursed Skulls", "Press `[HK:Loot]` to
//! activate the cursed skulls."; OBSERVED a spawned entity, an interaction's target, in S1) at each
//! of its quest spots (tag 3) and at its boss spot (tag 4) whose quest has not ended. Not the
//! captured lairs' kind-5 cell with its record: a block change carries no record, so such a cell
//! could not come back after a wipe (ours).
//!
//! - The Loot key or an interaction at one within the dungeons' `portal_reach`, or a player's hit
//!   on it, a strike's or the engine's (the client sends none, FACT; WIKI ST: "attacking it"),
//!   starts its waves ([`Skulls`]): a tag 3's the room's floor type's mobs, then its mini bosses;
//!   the tag 4's the Dream Monster, once every tag-3 quest of the room has ended; a Pinnacle's one
//!   tag 4's its floor's Titan (step T13B; WIKI ST), born as `!titan` bears it but fighting from
//!   its birth's frame (`crate::mobs`; Shadow Titans B2), else the Dream Monster, and not while
//!   neither can be. While its waves run its body's mask is 0, so no hit meets it, and a wipe
//!   gives back its prefab's ([`armed_mask`]; OBSERVED, the official start's 0; INFERRED, the
//!   re-arm). A wave's mobs stand on the free cells nearest the totem within
//!   shadow_tower.yaml's `wave_reach` that a walk from it reaches, at the room's level, but a
//!   Pinnacle's Titan, or its stand-in, on the spot itself, facing its way
//!   ([`PlacedDungeon::boss_spot`], step T7); the next wave comes once they are all gone, killed
//!   or taken away by an admin. After its last wave its quest has ended, its rewards at the
//!   totem's cell plus shadow_tower.yaml's `rewards`: the totem goes, a tag 3's dungeon chest
//!   ([`Prop::QuestChest`]) comes there in the same tick (OBSERVED, every official quest's end),
//!   its part's barricades may open ([`crate::traps`]), and for the tag 4 the room is cleared,
//!   its chest there too ([`crate::dungeon_runs`]). At the death of a mini boss or the Dream
//!   Monster each player in the room rolls the run's key's fragments at its difficulty
//!   ([`crate::tower::TowerData::drops`], step T10), which fall for them where it fell.
//! - A player who died in a room during the wave running there may not respawn until that wave is
//!   over (WIKI ST: no tombstone, no revive), then comes back at the room's arrival
//!   ([`crate::pads::RoomRun::arrival`]), as a knockout does at once (deaths off: nobody dies, so
//!   nothing waits). Once no living player is in the room while a wave runs, that is a wipe: in
//!   that tick the wave's mobs go with the mobs they own (a Titan's Spikebots) and what all of
//!   them cast, with no death or kill (`Sim::take_away`; WIKI ST: "start over again from just
//!   before the totem is activated"), and its totem is armed again, its next start a new Titan.
//!   Potions are not refilled (the owner's Q6).
//! - A Pinnacle's wipe waits shadow_tower.yaml's `wipe_after` from the room's last death, and its
//!   mobs' casts live out their times (OBSERVED 103-463 capture 2026-11-14, 2 of 2). The server
//!   raises a Pinnacle's dead itself, with no request and no death screen: once no wave holds one
//!   and `wipe_after` has passed since its death, it goes to the room's arrival
//!   ([`WorldEvent::PlayerTaken`]; ours, as the arena's respawn point) and lives again
//!   [`RAISE_AFTER`] later (OBSERVED, the wipe's dead; ours, a dead member when no wipe comes).
//! - The run's clock starts at its first totem's first start, and a wipe does not reset it
//!   (OBSERVED 103-463 capture 2026-11-14; ours, in a run of rooms the first room's totem). A
//!   Titan's fall is looked at in the next tick, so the floor's clear comes with it (OBSERVED: in
//!   its death's frame).
//! - A room that sleeps arms its totems again; an ended quest stays ended while the world is
//!   loaded.
//! - Each totem names its quest, an entity of its own that no prefab holds, shown once the totem
//!   may start ([`WorldEvent::QuestShown`]): the client accepts the Loot key or a hit at a totem
//!   only while that quest is there and not started (FACT, `FUN_14082d200`; OBSERVED, 21 of 21
//!   official totems). Its changes follow the waves and their mobs' deaths, which the HUD's
//!   quest line counts (FACT, `FUN_140820600`); after its end it stays, ended, until the room
//!   sleeps, as the official one stayed (OBSERVED), and a player who comes is shown it so. A
//!   Pinnacle's quest carries its floor's text and region (shadow_tower.yaml's `quest`).
//!
//! The ranks are ours: Normal mobs, Elite mini bosses and Dream Monster; a Titan's is `!titan`'s.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use tracing::{debug, info, warn};

use crate::content::WorldContent;
use crate::dungeon_runs::{Prop, Run, RunProp, stand};
use crate::dungeons::{PlacedDungeon, Spot};
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::geom::BlockPos;
use crate::instance::Instance;
use crate::loot_tags::Roll;
use crate::mobs::{MobRank, MobSeed};
use crate::pads::RoomRun;
use crate::tower::{Difficulty, FloorQuest, RoomKind, TowerData};

/// How long after a Pinnacle's dead player was taken to its room's arrival it lives again
/// (module docs; OBSERVED 103-463 capture 2026-11-14: 0.08 and 0.12 s).
pub const RAISE_AFTER: Duration = Duration::from_millis(100);

/// A wave: its mobs' prefabs, one a mob, their rank, what each player in its room rolls at the
/// death of one, and a Pinnacle's floor.
#[derive(Debug, Clone, PartialEq)]
pub struct Wave {
    /// The prefabs.
    pub mobs: Vec<String>,
    /// Their rank.
    pub rank: MobRank,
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
}

impl Skulls {
    /// The Cursed Skulls of a room of `kind` of `tower` (module docs): a dungeon's two tag-3 waves
    /// and the Dream Monster's, a Pinnacle's one tag-4 wave of its floor's Titan; none for a floor
    /// or floor type the data lacks.
    #[must_use]
    pub fn of(kind: RoomKind, tower: &TowerData) -> Self {
        let wave = |mobs, rank, loot: &[Roll], titan| Wave {
            mobs,
            rank,
            loot: loot.to_vec(),
            titan,
        };
        let mut titan_quest = None;
        let (quest, boss) = match kind {
            RoomKind::Pinnacle(floor) => {
                let row = floor.checked_sub(1).and_then(|at| tower.floors.get(at));
                let Some(row) = row else {
                    return Self::default();
                };
                titan_quest = Some(row.quest.clone());
                let titan = wave(vec![row.titan.clone()], MobRank::Boss, &[], Some(floor));
                (Vec::new(), vec![titan])
            }
            RoomKind::Dungeon(_) => {
                let Some(kind) = kind.floor_type(tower) else {
                    return Self::default();
                };
                let [mobs, mini_bosses] = kind.waves();
                let quest = vec![
                    wave(mobs, MobRank::Normal, &[], None),
                    wave(mini_bosses, MobRank::Elite, &tower.drops, None),
                ];
                let dream = vec![tower.dream_monster.clone()];
                (quest, vec![wave(dream, MobRank::Elite, &tower.drops, None)])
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
        }
    }

    /// Whether its boss spot brings a Titan: a Pinnacle's.
    #[must_use]
    pub fn is_pinnacle(&self) -> bool {
        self.boss.iter().any(|wave| wave.titan.is_some())
    }

    /// Where the quest of a totem at the spot `at` leaves its rewards (module docs).
    #[must_use]
    pub fn rewards_at(&self, at: [i32; 3]) -> [f32; 3] {
        #[allow(clippy::cast_precision_loss)]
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
fn changed(totem: &Totem, stage: Stage) -> WorldEvent {
    WorldEvent::QuestChanged {
        quest: totem.quest,
        totem: totem.prop,
        stage,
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

/// A totem standing in an awake room.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Totem {
    /// Its spot.
    pub(crate) at: [i32; 3],
    /// The yaw its spot faces: a boss spot's ([`PlacedDungeon::boss_spot`]), else 0.
    pub(crate) yaw: f32,
    /// Whether it stands at the boss spot (tag 4).
    pub(crate) boss: bool,
    /// Its prop.
    pub(crate) prop: EntityId,
    /// Its quest's entity.
    pub(crate) quest: EntityId,
    /// Its wave while one runs.
    pub(crate) wave: Option<Running>,
}

/// A totem's wave that runs.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Running {
    /// Which of its waves.
    pub(crate) index: usize,
    /// Its mobs, each with whether its quest told it died.
    pub(crate) mobs: Vec<(EntityId, bool)>,
    /// Since when.
    pub(crate) since: Instant,
    /// Whether it is a Pinnacle's Titan's.
    pub(crate) titan: bool,
}

impl Running {
    /// The wave as its quest tells it.
    fn stage(&self) -> Stage {
        let (index, mobs) = (self.index, self.mobs.clone());
        Stage::Wave { index, mobs }
    }
}

impl Instance {
    /// The totems of the room `dungeon`, woken at `origin` with `skulls`, whose quests have not
    /// ended (module docs), told of by the caller ([`Instance::quest_shown`]).
    pub(crate) fn raise_skulls(
        &mut self,
        origin: [i32; 3],
        dungeon: &PlacedDungeon,
        skulls: &Skulls,
    ) -> Vec<Totem> {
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
            let entry = RunProp {
                prop: Prop::Skulls,
                run: origin,
                partner: None,
            };
            self.spawn_prop(prop, entry, stand(at));
            totems.push(Totem {
                at,
                yaw,
                boss,
                prop,
                quest,
                wave: None,
            });
        }
        totems
    }

    /// The standing totem `prop`, and its room's run.
    pub(crate) fn standing(&self, prop: EntityId) -> Option<(&Run, &Totem)> {
        let run = self.runs.runs.get(&self.sim.ents.prop.get(&prop)?.run)?;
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

    /// The quest of `totem` of `run` once the totem may start or it ended, then its wave or end.
    fn shown(&self, run: &Run, totem: &Totem) -> Vec<WorldEvent> {
        let room = run.room.and_then(|room| self.pads()?.runs().get(room));
        let Some(room) = room.filter(|_| unlocked(&run.totems, totem)) else {
            return Vec::new();
        };
        let waves = room.skulls.waves(totem.boss).iter();
        let mut shown = vec![WorldEvent::QuestShown {
            quest: totem.quest,
            at: totem.at,
            waves: waves.map(|wave| wave.mobs.clone()).collect(),
            titan: room.skulls.titan_quest.clone().filter(|_| totem.boss),
        }];
        if let Some(wave) = &totem.wave {
            shown.push(changed(totem, wave.stage()));
        } else if run.ended_quests.contains(totem) {
            shown.push(changed(totem, Stage::Ended { granted: None }));
        }
        shown
    }

    /// The Loot key or an interaction of the player of `session` at `now` (module docs): the waves
    /// of the totem `named`, or without one of the nearest, that may start within the dungeons'
    /// `portal_reach` begin; `None` when none does (or the player is dead), so that a portal in
    /// reach takes the key.
    pub(crate) fn use_skulls(
        &mut self,
        session: SessionId,
        named: Option<EntityId>,
        now: Instant,
    ) -> Option<Vec<Outgoing>> {
        let reach = self.content().data.tuning().dungeons.portal_reach;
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
        let (_, origin, prop) = near.find(|&(_, origin, prop)| self.may_start(origin, prop))?;
        Some(self.wave(origin, prop, 0, now))
    }

    /// The totems players' hits struck since the last call
    /// ([`crate::instance::Sim::struck_totems`]) start their waves at `now` (module docs).
    pub(crate) fn skulls_struck(&mut self, now: Instant) -> Vec<Outgoing> {
        let mut events = Vec::new();
        for prop in std::mem::take(&mut self.sim.struck_totems) {
            let run = self.sim.ents.prop.get(&prop).map(|entry| entry.run);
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
        let pads = self.pads().cloned();
        let run = self.runs.runs.get(&origin);
        let room =
            run.and_then(|run| Some((run.room?, run.totems.iter().find(|t| t.prop == prop)?)));
        let room = room.and_then(|(room, totem)| Some((pads.as_ref()?.runs().get(room)?, totem)));
        let Some((room, totem)) = room else {
            return Vec::new();
        };
        let (at, yaw) = (totem.at, totem.yaw);
        let Some(wave) = room.skulls.waves(totem.boss).get(index) else {
            return Vec::new();
        };
        let content = std::sync::Arc::clone(self.content());
        let room_left = content
            .data
            .tuning()
            .world
            .max_mobs
            .saturating_sub(self.sim.mobs_held(false));
        let (count, reach) = (wave.mobs.len(), room.skulls.reach);
        let (places, yaw) = if wave.titan.is_some() {
            (vec![at; count], yaw)
        } else {
            (self.wave_places(at, reach, count), 0.0)
        };
        let mut born = Vec::new();
        for (mob, cell) in wave.mobs.iter().zip(places).take(room_left) {
            let Some((seed, fights)) = self.wave_seed(room, wave, mob) else {
                continue;
            };
            born.push((self.born(&seed, stand(cell), cell, yaw, now), fights));
        }
        if born.is_empty() && wave.titan.is_some() {
            // Else it would end at the next look and leave the vault for nothing.
            warn!(world = %self.id(), ?at, "a Pinnacle's Titan is not born; its skulls stay armed");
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
        told.extend(change.iter().flat_map(|event| self.to_all(event)));
        told
    }

    /// The totem `prop`'s body meets hits again when `armed`, else none (module docs).
    fn arm(&mut self, prop: EntityId, armed: bool) {
        let mask = if armed {
            armed_mask(self.content()).unwrap_or(0)
        } else {
            0
        };
        if let Some(body) = self.sim.ents.body.get_mut(&prop) {
            body.mask = mask;
        }
    }

    /// The seed of the mob `mob` of `wave` in `room` (module docs), and whether it is born
    /// fighting: a Titan as `!titan` seeds it at the run's difficulty
    /// ([`crate::WorldContent::titan_seed`]) that wakes after tuning.yaml's `titan_wake_ms`, else
    /// its stand-in; any other at the room's level and the wave's rank.
    fn wave_seed(&self, room: &RoomRun, wave: &Wave, mob: &str) -> Option<(MobSeed, bool)> {
        let content = self.content();
        let at_level = |mob| {
            let seed = content.mob_seed(content.data.by_prefab(mob)?, room.level, wave.rank);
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
            return at_level(&room.skulls.stand_in);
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

    /// Where `count` mobs of a wave stand around the totem at `at` (module docs): the cells within
    /// `reach` on its level with a block under them and air at feet and head, nearest first, that
    /// a walk from the totem over such cells side by side reaches (ours: none behind a wall or a
    /// barricade), in turn when they are fewer; the totem's own without any.
    fn wave_places(&self, at: [i32; 3], reach: i32, count: usize) -> Vec<[i32; 3]> {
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

    /// The Cursed Skulls of the room woken at `origin`, looked at at `now` (module docs): a wipe
    /// takes the waves' mobs away, with their casts and the mobs they own (a Pinnacle's without
    /// the casts, once its `wipe_after` passed), and arms their totems again; a wave whose mobs
    /// are all gone brings the next, and after the last its totem goes and its quest has ended.
    /// The mobs gone since the last look are told of as died, and those killed leave their wave's
    /// loot due.
    pub(crate) fn tick_skulls(&mut self, origin: [i32; 3], now: Instant) -> Vec<Outgoing> {
        let pads = self.pads().cloned();
        let Some(run) = self.runs.runs.get_mut(&origin) else {
            return Vec::new();
        };
        let (Some(pads), Some(room)) = (pads, run.room) else {
            return Vec::new();
        };
        let players = self.sim.players.values();
        let here: Vec<_> = players
            .filter(|player| pads.room_at(player.position.x) == Some(room))
            .map(|player| player.death.map(|death| death.at))
            .collect();
        let wiped = !here.iter().any(Option::is_none);
        // A Pinnacle's wipe comes `wipe_after` after the room's last death.
        let last_death = here.into_iter().flatten().max();
        let wipe_after = pads.runs()[room].skulls.wipe_after;
        let titan_wipe = last_death.map_or(now, |at| at + wipe_after);
        let ents = &self.sim.ents;
        let alive = |mob: &EntityId| ents.brain.contains_key(mob) && !ents.dead(*mob);
        let (mut gone, mut lifted) = (Vec::new(), Vec::new());
        let mut told = Vec::new();
        let mut next = Vec::new();
        let mut looted = Vec::new();
        let mut look_at = None;
        for totem in &mut run.totems {
            let Some(wave) = &mut totem.wave else {
                continue;
            };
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
            let rolls = &pads.runs()[room].skulls.waves(totem.boss)[index].loot;
            if !rolls.is_empty() {
                let dead = places
                    .iter()
                    .map(|&place| (wave.mobs[place].0, rolls.clone()));
                looted.extend(dead);
            }
            let over = wave.mobs.iter().all(|&(_, died)| died);
            if !places.is_empty() {
                let killed = Stage::Killed {
                    index,
                    count,
                    places,
                };
                told.push(changed(totem, killed));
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
        let players = self.sim.players.iter();
        let present = players.filter(|(_, player)| pads.room_at(player.position.x) == Some(room));
        let present: Vec<SessionId> = present.map(|(&session, _)| session).collect();
        for (mob, rolls) in looted {
            let (Some(at), Some(difficulty)) = (self.boss_fell(Some(mob), now), pads.difficulty())
            else {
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
        events.extend(told.iter().flat_map(|event| self.to_all(event)));
        for (prop, index) in next {
            let run = self.runs.runs.get_mut(&origin);
            let totem = run.and_then(|run| run.totems.iter_mut().find(|totem| totem.prop == prop));
            let Some(totem) = totem else {
                continue;
            };
            totem.wave = None;
            let (at, armed_again) = (totem.at, changed(totem, Stage::Waiting));
            let waves = pads.runs()[room].skulls.waves(totem.boss);
            match index {
                None => {
                    debug!(world = %self.id(), ?at, "a wipe; the totem is armed again");
                    self.arm(prop, true);
                    events.extend(self.to_all(&armed_again));
                }
                Some(index) if index < waves.len() => {
                    events.extend(self.wave(origin, prop, index, now));
                }
                Some(_) => {
                    let rewards = pads.runs()[room].skulls.rewards_at(at);
                    events.extend(self.end_quest(origin, prop, rewards));
                }
            }
        }
        events
    }

    /// The quest of the totem `prop` of the room woken at `origin` has ended, its rewards at
    /// `rewards` (module docs): it stays as its totem goes, a tag 3's chest comes there, and a boss
    /// spot's totem that may start now shows its own, to every player present.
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
        run.ended_quests.push(totem.clone());
        self.runs.ended.insert(totem.at);
        debug!(world = %self.id(), at = ?totem.at, "a totem's quest ended");
        let Some(position) = self.sim.remove_prop(prop) else {
            return Vec::new();
        };
        let granted = Some(rewards);
        let mut told = vec![changed(&totem, Stage::Ended { granted })];
        if !totem.boss {
            let chest = self.sim.ids.next();
            let entry = RunProp {
                prop: Prop::QuestChest,
                run: origin,
                partner: None,
            };
            self.spawn_prop(chest, entry, rewards);
            debug!(world = %self.id(), at = ?rewards, "a quest's chest");
            told.extend(self.prop_shown(chest));
        }
        told.push(WorldEvent::PropRemoved {
            entity: prop,
            position,
        });
        told.extend(freed.into_iter().flat_map(|prop| self.quest_shown(prop)));
        told.iter().flat_map(|event| self.to_all(event)).collect()
    }

    /// The waves' loot due since the last call (module docs).
    pub(crate) fn take_wave_loot(&mut self) -> Vec<WaveLoot> {
        std::mem::take(&mut self.runs.wave_loot)
    }

    /// The dead players a wave holds (module docs): those who died in a room during the wave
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
            player.death.is_some_and(|death| {
                let during =
                    |&(at, since): &(usize, Instant)| Some(at) == room && death.at >= since;
                waves.iter().any(during)
            })
        });
        held.map(|(&session, _)| session).collect()
    }

    /// Whether the Titan of a running wave died or went since the last look (module docs).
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
            let (Some(death), Some(room)) = (player.death, room) else {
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
