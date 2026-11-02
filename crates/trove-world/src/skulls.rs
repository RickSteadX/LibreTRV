//! The Cursed Skulls of a Shadow Tower run's rooms (step T5; WIKI ST). An awake room stands a
//! totem ([`Prop::Skulls`], `quest_assault_trigger`: FACT "Cursed Skulls", "Press `[HK:Loot]` to
//! activate the cursed skulls."; OBSERVED a spawned entity, an interaction's target, in S1) at each
//! of its quest spots (tag 3) and at its boss spot (tag 4) whose quest has not ended. Not the
//! captured lairs' kind-5 cell with its record: a block change carries no record, so such a cell
//! could not come back after a wipe (ours).
//!
//! - The Loot key or an interaction at one within the dungeons' `portal_reach`, or a strike that
//!   reaches it (`Instance::strike`'s; an engine's hit does not, as the engine's targets hold no
//!   totem), starts its waves ([`Skulls`]): a tag 3's the room's floor type's mobs, then its
//!   mini bosses; the tag 4's the Dream Monster, once every tag-3 quest of the room has ended. A
//!   wave's mobs stand on the free cells nearest the totem within shadow_tower.yaml's
//!   `wave_reach` that a walk from it reaches, at the room's level; the next wave comes once they
//!   are all gone, killed or taken away by an admin. After its last wave its quest has ended: the
//!   totem goes, its part's barricades may open ([`crate::traps`]), and for the tag 4 the room is
//!   cleared ([`crate::dungeon_runs`]).
//! - A player who died in a room during the wave running there may not respawn until that wave is
//!   over (WIKI ST: no tombstone, no revive), then comes back at the room's start
//!   ([`crate::pads::RoomRun::start`]), as a knockout does at once (deaths off: nobody dies, so
//!   nothing waits). Once no living player is in the room while a wave runs, that is a wipe: the
//!   wave's mobs go and its totem is armed again. Potions are not refilled (the owner's Q6).
//! - A room that sleeps arms its totems again; an ended quest stays ended while the world is
//!   loaded.
//!
//! The ranks are ours: Normal mobs, Elite mini bosses and Dream Monster.

use std::collections::BTreeSet;
use std::time::Instant;

use tracing::debug;

use crate::dungeon_runs::{Prop, RunProp, stand};
use crate::dungeons::{PlacedDungeon, Spot};
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::geom::BlockPos;
use crate::instance::Instance;
use crate::mobs::MobRank;
use crate::tower::{FloorType, TowerData};

/// A wave: its mobs' prefabs, one a mob, and their rank.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wave {
    /// The prefabs.
    pub mobs: Vec<String>,
    /// Their rank.
    pub rank: MobRank,
}

/// A room's Cursed Skulls (module docs): the waves at its quest spots and at its boss spot, and how
/// far around a totem a wave's mobs stand.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Skulls {
    /// A tag 3's waves.
    pub quest: Vec<Wave>,
    /// The tag 4's waves.
    pub boss: Vec<Wave>,
    /// How far around its totem a wave's mobs stand, in blocks.
    pub reach: i32,
}

impl Skulls {
    /// The Cursed Skulls of a room of floor type `kind` of `tower`: none without one (a Pinnacle,
    /// until step T7).
    #[must_use]
    pub fn of(kind: Option<&FloorType>, tower: &TowerData) -> Self {
        let Some(kind) = kind else {
            return Self::default();
        };
        let [mobs, mini_bosses] = kind.waves();
        Self {
            quest: vec![
                Wave {
                    mobs,
                    rank: MobRank::Normal,
                },
                Wave {
                    mobs: mini_bosses,
                    rank: MobRank::Elite,
                },
            ],
            boss: vec![Wave {
                mobs: vec![tower.dream_monster.clone()],
                rank: MobRank::Elite,
            }],
            reach: tower.wave_reach,
        }
    }
}

/// A totem standing in an awake room.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Totem {
    /// Its spot.
    pub(crate) at: [i32; 3],
    /// Whether it stands at the boss spot (tag 4).
    pub(crate) boss: bool,
    /// Its prop.
    pub(crate) prop: EntityId,
    /// Its wave while one runs.
    pub(crate) wave: Option<Running>,
}

/// A totem's wave that runs.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Running {
    /// Which of its waves.
    pub(crate) index: usize,
    /// Its mobs.
    pub(crate) mobs: Vec<EntityId>,
    /// Since when.
    pub(crate) since: Instant,
}

impl Instance {
    /// The totems of the room `dungeon`, woken at `origin` with `skulls`, whose quests have not
    /// ended, and what the players are told of them (module docs).
    pub(crate) fn raise_skulls(
        &mut self,
        origin: [i32; 3],
        dungeon: &PlacedDungeon,
        skulls: &Skulls,
    ) -> (Vec<Totem>, Vec<WorldEvent>) {
        let spots = dungeon.spots();
        let quests = spots.iter().filter(|(spot, _)| *spot == Spot::Quest);
        let quests = quests
            .filter(|_| !skulls.quest.is_empty())
            .map(|&(_, at)| (at, false));
        let boss = spots.iter().find(|(spot, _)| *spot == Spot::Boss);
        let boss = boss
            .filter(|_| !skulls.boss.is_empty())
            .map(|&(_, at)| (at, true));
        let (mut totems, mut shown) = (Vec::new(), Vec::new());
        for (at, boss) in quests.chain(boss) {
            if self.runs.ended.contains(&at) {
                continue;
            }
            let prop = self.sim.ids.next();
            let entry = RunProp {
                prop: Prop::Skulls,
                run: origin,
                partner: None,
            };
            self.spawn_prop(prop, entry, stand(at));
            shown.extend(self.prop_shown(prop));
            totems.push(Totem {
                at,
                boss,
                prop,
                wave: None,
            });
        }
        (totems, shown)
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

    /// The totems among the props `struck` a strike reached at `now` start their waves (module
    /// docs).
    pub(crate) fn skulls_struck(&mut self, struck: &[EntityId], now: Instant) -> Vec<Outgoing> {
        let mut events = Vec::new();
        for &prop in struck {
            let run = self.sim.ents.prop.get(&prop).map(|entry| entry.run);
            if let Some(origin) = run.filter(|&origin| self.may_start(origin, prop)) {
                events.extend(self.wave(origin, prop, 0, now));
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
        totem.is_some_and(|totem| {
            totem.wave.is_none() && (!totem.boss || run.totems.iter().all(|other| other.boss))
        })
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
        let (at, boss) = (totem.at, totem.boss);
        let waves = if boss {
            &room.skulls.boss
        } else {
            &room.skulls.quest
        };
        let Some(wave) = waves.get(index) else {
            return Vec::new();
        };
        let content = std::sync::Arc::clone(self.content());
        let room_left = content
            .data
            .tuning()
            .world
            .max_mobs
            .saturating_sub(self.mob_count());
        let places = self.wave_places(at, room.skulls.reach, wave.mobs.len());
        let mut born = Vec::new();
        for (mob, cell) in wave.mobs.iter().zip(places).take(room_left) {
            let Some(kind) = content.data.by_prefab(mob) else {
                continue;
            };
            let seed = content.mob_seed(kind, room.level, wave.rank);
            born.push(self.born(&seed, stand(cell), cell, 0.0, now));
        }
        let mobs: Vec<EntityId> = born.iter().map(|view| view.entity).collect();
        debug!(world = %self.id(), ?at, index, mobs = mobs.len(), "a totem's wave");
        if let Some(run) = self.runs.runs.get_mut(&origin) {
            run.mobs.extend(&mobs);
            if let Some(totem) = run.totems.iter_mut().find(|totem| totem.prop == prop) {
                totem.wave = Some(Running {
                    index,
                    mobs,
                    since: now,
                });
            }
        }
        let due = now + crate::dungeon_runs::ACTIVATE_AFTER;
        let activations = born.iter().map(|view| (due, view.entity));
        self.runs.activations.extend(activations);
        let born = born.into_iter().map(WorldEvent::MobSpawned);
        born.flat_map(|event| self.to_all(&event)).collect()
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
    /// takes the waves' mobs away and arms their totems again; a wave whose mobs are all gone
    /// brings the next, and after the last its totem goes and its quest has ended.
    pub(crate) fn tick_skulls(&mut self, origin: [i32; 3], now: Instant) -> Vec<Outgoing> {
        let pads = self.pads().cloned();
        let Some(run) = self.runs.runs.get(&origin) else {
            return Vec::new();
        };
        let (Some(pads), Some(room)) = (pads, run.room) else {
            return Vec::new();
        };
        let players = self.sim.players.values();
        let mut living = players.filter(|player| player.death.is_none());
        let wiped = !living.any(|player| pads.room_at(player.position.x) == Some(room));
        let ents = &self.sim.ents;
        let alive = |mob: &EntityId| ents.brain.contains_key(mob) && !ents.dead(*mob);
        let mut gone = Vec::new();
        let mut next = Vec::new();
        for totem in &run.totems {
            let Some(wave) = &totem.wave else {
                continue;
            };
            if wiped {
                gone.extend(wave.mobs.iter().copied().filter(alive));
                next.push((totem.prop, None));
            } else if !wave.mobs.iter().any(alive) {
                next.push((totem.prop, Some(wave.index + 1)));
            }
        }
        let mut told = Vec::new();
        for mob in gone {
            if let Some(position) = self.sim.remove_mob(mob, now) {
                told.push(WorldEvent::MobRemoved { mob, position });
            }
        }
        let mut events: Vec<Outgoing> = told.iter().flat_map(|event| self.to_all(event)).collect();
        for (prop, index) in next {
            let run = self.runs.runs.get_mut(&origin);
            let totem = run.and_then(|run| run.totems.iter_mut().find(|totem| totem.prop == prop));
            let Some(totem) = totem else {
                continue;
            };
            totem.wave = None;
            let (at, boss) = (totem.at, totem.boss);
            let waves = &pads.runs()[room].skulls;
            let waves = if boss { &waves.boss } else { &waves.quest };
            match index {
                None => debug!(world = %self.id(), ?at, "a wipe; the totem is armed again"),
                Some(index) if index < waves.len() => {
                    events.extend(self.wave(origin, prop, index, now));
                }
                Some(_) => events.extend(self.end_quest(origin, prop)),
            }
        }
        events
    }

    /// The quest of the totem `prop` of the room woken at `origin` has ended (module docs): it goes,
    /// to every player present.
    fn end_quest(&mut self, origin: [i32; 3], prop: EntityId) -> Vec<Outgoing> {
        let Some(run) = self.runs.runs.get_mut(&origin) else {
            return Vec::new();
        };
        let Some(index) = run.totems.iter().position(|totem| totem.prop == prop) else {
            return Vec::new();
        };
        let totem = run.totems.remove(index);
        self.runs.ended.insert(totem.at);
        debug!(world = %self.id(), at = ?totem.at, "a totem's quest ended");
        let Some(position) = self.sim.remove_prop(prop) else {
            return Vec::new();
        };
        self.to_all(&WorldEvent::PropRemoved {
            entity: prop,
            position,
        })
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
}
