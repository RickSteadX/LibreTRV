//! A player's minions: the creatures its abilities spawn, the chloromancer's plants among them. A
//! spawn of a prefab that holds a brain (0xDE) and health (0x02) is a minion's, chosen by those
//! components and never by name (`Sim::spawn_at`). A minion is an ability entity, cast by its
//! spawn's caster and gone as one goes, with a creature's stores beside. The sources of the rules:
//! - Its vitals start at its 0x02 f22 of its 0x0E's MaxHealth (OBSERVED: a plant starts at 1 of
//!   100), whole for a −1 (OBSERVED: chickens, the neon ninja's decoys); it stands [`GROUND_LIFT`]
//!   above the block under its spawn (OBSERVED; the snap in the air ours).
//! - Its 0x140 effects are cast by its owner from its spare id, its id + 1 (OBSERVED, the lava
//!   converter's); its hits take its sheet's stats (INFERRED from the hit's read of the hitter's
//!   stat 12, FACT `FUN_1408bfb90`).
//! - At its birth its 0x162 takes away the oldest of the others past its cap within its radius,
//!   the cap raised by each f4 tag its owner holds (FACT `FUN_1406f4960`, census exe section 7).
//! - A hostile hit lands nothing on it (OBSERVED: 41 mob swings took nothing of a plant), but the
//!   mob side's on one the mobs fight does ([`Sim::fought`]; INFERRED: 1 decoy of 99 killed by a
//!   mob; the exe's f6 a hit's knockback, FACT `FUN_1408c1170`), in a PvP world another player's
//!   chain's too (INFERRED, the same f6 rule), within its 0x02 clamp (FACT
//!   `FUN_1408c1350`, `FUN_1408bfb90`); dead, it goes [`DEATH_LINGER`] later (OBSERVED S1).
//! - Its activation goes out at its first tick (OBSERVED 12 of 12 in the frame after its birth). A
//!   player who comes later is not shown it (left out).
//! - A lure ([`libretrv_content::tables::Prefab::lures`]) holds [`REDIRECT_AGGRO`] and its owner's
//!   body (OBSERVED: the neon ninja's decoys' 0x0A; INFERRED that its inline sets it), and at its
//!   birth turns the chasers within [`PULL_RADIUS`] to it (FACT `FUN_140732310`).
//! - A played animation (0x2BA) plays its state on it ([`libretrv_content::tables::CreatureKeys`]),
//!   each 0x122 key's effect going on as a hit's f16 (map f0, OBSERVED the lasher's aura in golden
//!   C), refreshed by later ones (INFERRED, map-exe section 6).

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{Behaviour, Prefab};
use tracing::debug;

use super::sweep::Body;
use super::turret::{Burst, NO_AGGRO};
use super::walker::{self, Walker};
use super::{EntitySpawn, InheritedStats, distance};
use crate::effects::{NO_CASTER, Via};
use crate::entities::Birth;
use crate::events::{EntityId, Outgoing, WorldEvent};
use crate::instance::{Sim, Vitals};
use crate::mobs::sheet::{MOVEMENT_SPEED, MobSheet, SheetChange};
use crate::mobs::{Act, TICK};
use crate::motion::{Blocks, Terrain};
use crate::stats::STAT_COUNT;

/// How far above the top of the block it stands on a minion is born, in blocks (OBSERVED: 0.001,
/// 12 of 12 plants in golden C).
pub(crate) const GROUND_LIFT: f32 = 0.001;

/// How far below where its spawn lands a minion's block is looked for, in blocks (ours); with none
/// it stands where it landed.
pub(crate) const MAX_DROP: i32 = 256;

/// How long a dead minion stands: it goes at the first tick past it, the second after its death
/// (OBSERVED S1: the bloom's removal 0.08 s after its death).
pub(crate) const DEATH_LINGER: Duration = TICK;

/// How many keys one minion's state fires at one tick at most (ours, against a loop shorter than a
/// tick).
const MAX_KEYS: usize = 8;

/// The tag a lure holds from its birth, which a mob's pick takes first (FACT `FUN_140732310`,
/// `FUN_14077a140`).
pub(crate) const REDIRECT_AGGRO: &str = "redirectaggro";

/// The tag that, as [`NO_AGGRO`], keeps the mobs off a minion they would fight ([`Sim::fought`];
/// the Solarion's egg holds both, FACT dump).
pub(crate) const NOT_TARGETABLE: &str = "nottargetable";

/// The tag a minion that drops nothing is born with, in its birth's 0xD4 f1 (OBSERVED: 2 of 2
/// phoenix births).
pub(crate) const NO_LOOT: &str = "noloot";

/// How near its owner a mob chasing the owner must be for a lure's birth to pull it, in blocks
/// (FACT `FUN_140732310`).
const PULL_RADIUS: f32 = 20.0;

/// A minion's brain (module docs).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Minion {
    /// Its behaviour, 0xDE f0.
    pub(crate) behaviour: Behaviour,
    /// Its home block, 0x56 f15: the block its feet are in.
    pub(crate) home: [i32; 3],
    /// Its slot 0's ability's id, when its brain has a sequence.
    pub(crate) item: Option<EntityId>,
    /// Whether its activation went out.
    pub(crate) active: bool,
    /// A turret's target.
    pub(crate) target: Option<EntityId>,
    /// When a turret last picked its target.
    pub(crate) picked: Option<Instant>,
    /// Until when a turret leaves its attack be.
    pub(crate) waits: Option<Instant>,
    /// A turret's use under way.
    pub(crate) burst: Option<Burst>,
    /// The state it plays.
    pub(crate) playing: Option<Playing>,
    /// A walking brain's mind (`walker`).
    pub(crate) walker: Option<Box<Walker>>,
    /// Its 0x0E's modifiers (module docs).
    pub(crate) sheet: MobSheet,
    /// The upgrades of its 0x20E it had, by index (`crate::fuel`).
    pub(crate) upgraded: BTreeSet<usize>,
    /// Its brain's action time an upgrade set, in seconds, over its prefab's.
    pub(crate) action_time: Option<f32>,
}

/// A state a minion plays: which, since when, and how many of its keys fired.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Playing {
    state: String,
    started: Instant,
    fired: usize,
}

impl Minion {
    /// What tells this minion `id`'s activation: a walker's, naming its brain, else the plain one.
    pub(crate) fn activation(&self, id: EntityId) -> WorldEvent {
        match &self.walker {
            Some(_) => WorldEvent::WalkerActivated {
                minion: id,
                brain: self.behaviour.class.clone(),
            },
            None => WorldEvent::MinionActivated { minion: id },
        }
    }

    /// A minion of `behaviour` at `home`, its slot 0's ability `item`, not yet active.
    pub(crate) fn new(behaviour: Behaviour, home: [i32; 3], item: Option<EntityId>) -> Self {
        Self {
            behaviour,
            home,
            item,
            active: false,
            target: None,
            picked: None,
            waits: None,
            burst: None,
            playing: None,
            walker: None,
            sheet: MobSheet::minion(0.0, &[]),
            upgraded: BTreeSet::new(),
            action_time: None,
        }
    }
}

/// A minion's birth as the players are told it ([`WorldEvent::MinionSpawned`]): a form-A spawn of
/// its prefab without fields 6 and 7 (module docs).
#[derive(Clone, Debug, PartialEq)]
pub struct MinionView {
    /// Its id.
    pub entity: EntityId,
    /// Its prefab, short form.
    pub prefab: String,
    /// Its prefab's skeleton, 0x50 f0, which its owner's skin may dress.
    pub skeleton: Option<String>,
    /// Whether its rig also carries its owner's shown weapon at `AP_weapon` (a 0x16E's f8).
    pub armed: bool,
    /// Where it stands, or for a walker where it is thrown from.
    pub position: [f32; 3],
    /// A walker's velocity as it is thrown, 0x2E f1 when not 0.
    pub velocity: [f32; 3],
    /// Its facing; `None` leaves it out.
    pub yaw: Option<f32>,
    /// Its owner, 0x0C f0.
    pub owner: EntityId,
    /// Its team, 0x0C f1.
    pub team: i64,
    /// The entity it came from, 0x0C f2, as an ability entity's
    /// ([`super::AbilityEntityView::parent`]); `None` leaves it out.
    pub parent: Option<EntityId>,
    /// Its home block, 0x56 f15.
    pub home: [i32; 3],
    /// Its brain's class, 0xDE f0's.
    pub brain: String,
    /// Its slots' abilities, from slot 0: each one's id and prefab, as the install writes it.
    pub items: Vec<(EntityId, String)>,
    /// How many slots its 0x16 f0 holds, its prefab's.
    pub slots: usize,
    /// The stats it took from its owner.
    pub stats: Option<InheritedStats>,
    /// Its birth on the instance's clock, 0x162 f5, for a prefab that holds a 0x162.
    pub start: Option<Instant>,
    /// Its health where its prefab leaves it to the birth, 0x02 f22 (module docs).
    pub health: Option<f64>,
    /// The tags its spawner added, 0xD4 f1 (`noloot`); empty leaves it out.
    pub tags: Vec<String>,
}

/// Where a minion whose spawn lands at `at` stands over `blocks` (module docs).
fn standing(blocks: &Blocks, at: [f32; 3]) -> [f32; 3] {
    let (x, z) = (at[0].floor() as i32, at[2].floor() as i32);
    let from = at[1].floor() as i32;
    (0..=MAX_DROP)
        .map(|drop| from.saturating_sub(drop))
        .find(|&y| blocks.solid([x, y, z]))
        .map_or(at, |y| [at[0], y as f32 + 1.0 + GROUND_LIFT, at[2]])
}

/// The stats of `prefab`'s 0x0E, 0 where it holds none.
pub(super) fn sheet_of(prefab: &Prefab) -> [f32; STAT_COUNT] {
    let mut sheet = [0.0; STAT_COUNT];
    for (value, own) in sheet.iter_mut().zip(prefab.stats.iter().flatten()) {
        *value = *own;
    }
    sheet
}

impl Sim {
    /// Spawns at `now` over `blocks` the minion of `prefab` that `spawn` asks for, `depth` spawns
    /// deep (module docs): its birth to every player present, then what its 0x162 took away, then
    /// what its birth's effects tell and their spawns.
    pub(super) fn spawn_minion(
        &mut self,
        blocks: &Blocks,
        spawn: EntitySpawn,
        prefab: &Prefab,
        now: Instant,
        depth: u8,
    ) -> Vec<Outgoing> {
        let caster = self.combat_stats(spawn.caster);
        let stats = spawn.inherit.as_ref().zip(caster).map(|(listed, stats)| {
            let values = Box::new(std::array::from_fn(|stat| stats.stat(stat)));
            InheritedStats {
                values,
                listed: listed.clone(),
                whole: prefab.stats.is_none(),
            }
        });
        // The 0x0E its birth sends: its prefab's, its listed stats its caster's.
        let mut sheet = sheet_of(prefab);
        if let Some(stats) = &stats {
            let listed = stats
                .listed
                .iter()
                .filter_map(|&stat| usize::try_from(stat).ok());
            for at in listed.filter(|&at| at < STAT_COUNT) {
                sheet[at] = stats.values[at];
            }
        }
        // Its 0x1DEs tested on no one: unborn, it holds nothing yet.
        let folded = self.folded_mods(&spawn.mods, (NO_CASTER, spawn.caster), now);
        let sheet = walker::under_mods(sheet, &self.content, &folded);
        let max = f64::from(sheet[2]);
        let walks = prefab.behaviour.as_ref().is_some_and(Behaviour::walks);
        let whole = prefab.health.is_some_and(|health| health < 0.0);
        let health = if whole { Some(max) } else { prefab.health };
        let Some(vitals) = health.and_then(|health| Vitals::born(health, max)) else {
            debug!(prefab = %prefab.path, "a minion born dead or of no MaxHealth; not spawned");
            return Vec::new();
        };
        let id = if prefab.at_spawn.is_some() {
            self.ids.next_with_spare()
        } else {
            self.ids.next()
        };
        let slots = prefab.slots.unwrap_or(0);
        let abilities = prefab.brain_abilities();
        let filled = if walks { slots } else { slots.min(1) };
        let items: Vec<(EntityId, String)> = abilities
            .into_iter()
            .take(filled)
            .map(|path| (self.ids.next(), path.to_owned()))
            .collect();
        let stands = standing(blocks, spawn.position);
        let position = if walks {
            walker::thrown_from(
                blocks,
                prefab,
                spawn.position,
                &self.content.data.tuning().ai,
            )
        } else {
            stands
        };
        let home = stands.map(|axis| axis.floor() as i32);
        let team = spawn.team.unwrap_or_else(|| self.ents.team(spawn.caster));
        let spawn = EntitySpawn {
            position,
            team: Some(team),
            ..spawn
        };
        let behaviour = prefab.behaviour.clone().unwrap_or(Behaviour::DEFAULT);
        let brain = behaviour.class.clone();
        let mut minion = Minion::new(behaviour, home, items.first().map(|(id, _)| *id));
        let mods = walker::mods_told(id, &self.content, &folded, &mut self.ids);
        minion.sheet = MobSheet::minion(sheet[MOVEMENT_SPEED], &mods);
        if walks {
            let data = &self.content.data;
            let walker = Walker::born(id, prefab, &spawn, stands, &sheet, now, data);
            minion.walker = Some(Box::new(walker.with(&items)));
        }
        let told = self.told_of_cast(spawn.caster);
        let birth = Birth::Minion {
            prefab,
            spawn: &spawn,
            sheet: Box::new(sheet),
            vitals,
            minion,
            told: told.clone(),
            born: now,
        };
        self.ents.spawn(id, birth);
        if !spawn.tags.is_empty() {
            let tags = self.ents.tags.entry(id).or_default();
            tags.extend(spawn.tags.iter().cloned());
        }
        let lures = prefab.lures();
        if lures {
            // A lure holds `redirectaggro` and its owner's body (module docs).
            let tags = self.ents.tags.entry(id).or_default();
            tags.push(REDIRECT_AGGRO.to_owned());
            if let Some(body) = self.ents.body.get_mut(&id) {
                (body.group, body.mask) = (Body::PLAYER.group, Body::PLAYER.mask);
            }
        }
        let view = MinionView {
            entity: id,
            prefab: prefab.path.clone(),
            skeleton: prefab.rig.as_ref().map(|(skeleton, _)| skeleton.clone()),
            armed: spawn.armed,
            position,
            velocity: if walks { spawn.velocity } else { [0.0; 3] },
            yaw: spawn.yaw,
            owner: spawn.caster,
            team,
            parent: spawn.parent,
            home,
            brain,
            items,
            slots,
            stats,
            start: prefab.area_cap.is_some().then_some(now),
            health: whole.then_some(max),
            tags: spawn.tags,
        };
        debug!(entity = %id, prefab = %prefab.path, "minion spawned");
        let event = WorldEvent::MinionSpawned(view);
        self.keep_birth(id, &event);
        let mut events: Vec<Outgoing> = told
            .iter()
            .map(|&to| Outgoing::new(to, event.clone()))
            .collect();
        if lures {
            events.extend(self.pull(id, spawn.caster, now));
        }
        if !mods.is_empty() {
            let change = SheetChange {
                size: mods.len(),
                added: mods,
                removed: Vec::new(),
            };
            let event = WorldEvent::MobSheetChanged { mob: id, change };
            events.extend(self.to_told(&told, &event));
        }
        if let Some((on, hide)) = self.ents.hide.get(&id).copied() {
            events.extend(self.tell_hidden(on, hide.slot));
        }
        events.extend(self.cap(id, prefab));
        // Its upgrades at its pool's level 0, before its birth's effects fill the pool.
        events.extend(self.upgrade(id, now));
        let (later, spawns) = self.birth_effects(blocks, (id, spawn.caster), prefab, (now, depth));
        events.extend(later);
        events.extend(self.run_spawns_at(blocks, spawns, now, depth + 1));
        events
    }

    /// The lure `id` of `owner` at its birth at `now` (module docs): each live mob within
    /// [`PULL_RADIUS`] of `owner` that chases it chases the lure instead, told to every player.
    fn pull(&mut self, id: EntityId, owner: EntityId, now: Instant) -> Vec<Outgoing> {
        let Some(at) = self.at(owner, now) else {
            return Vec::new();
        };
        let mut told = Vec::new();
        for (&mob, mind) in &mut self.ents.brain {
            let near = distance(mind.ai.position(now), at) <= PULL_RADIUS;
            // A taunted one keeps its taunter (crate::mobs).
            if mind.ai.dead() || mind.ai.target() != Some(owner) || !near || mind.ai.taunted() {
                continue;
            }
            let mut acts = Vec::new();
            mind.ai.retarget(now, id, &mut acts);
            for act in acts {
                if let Act::State(state) = act {
                    let mut event = WorldEvent::MobState { mob, state };
                    mind.sheet.follow(&mut event);
                    told.push(event);
                }
            }
        }
        told.iter().flat_map(|event| self.to_all(event)).collect()
    }

    /// The lures the mobs may take (module docs): the live minions holding [`REDIRECT_AGGRO`] and
    /// no [`NO_AGGRO`] on no mob's side, with where they stand.
    pub(crate) fn lures(&self) -> Vec<(EntityId, [f32; 3])> {
        let ents = &self.ents;
        let lure = |id: EntityId| {
            !ents.dead(id)
                && self.holds_tag(id, REDIRECT_AGGRO)
                && !self.holds_tag(id, NO_AGGRO)
                && !ents.brain.contains_key(&super::root_of(ents, id))
        };
        let lures = ents.minion.keys().filter(|&&id| lure(id));
        lures
            .filter_map(|&id| Some((id, ents.place.get(&id)?.at)))
            .collect()
    }

    /// Whether the mobs fight the minion `id`: live, of a player's chain, its prefab
    /// holding 0x02 f6 or a lure's, and neither it, held or in its prefab (which counts without a
    /// 0x140, as the Boomeranger's chickens'), nor its effects hold [`NO_AGGRO`] or
    /// [`NOT_TARGETABLE`].
    pub(crate) fn fought(&self, id: EntityId) -> bool {
        let ents = &self.ents;
        let Some(prefab) = self.prefab_of(id) else {
            return false;
        };
        // The cheap gates first: the tags take a pass over the effects.
        let fights = (prefab.hittable || prefab.lures())
            && ents.minion.contains_key(&id)
            && !ents.dead(id)
            && ents.session.contains_key(&super::root_of(ents, id));
        fights
            && ![NO_AGGRO, NOT_TARGETABLE].iter().any(|tag| {
                let own = prefab.tags.iter().any(|own| own.eq_ignore_ascii_case(tag));
                own || self.holds_tag(id, tag)
            })
    }

    /// The minions the mobs fight but the `lures` ([`Sim::lures`]), with where they stand
    /// ([`Sim::fought`]).
    pub(crate) fn fought_minions(&self, lures: &[EntityId]) -> Vec<(EntityId, [f32; 3])> {
        let ents = &self.ents;
        let fought = ents
            .minion
            .keys()
            .filter(|&&id| !lures.contains(&id) && self.fought(id));
        fought
            .filter_map(|&id| Some((id, ents.place.get(&id)?.at)))
            .collect()
    }

    /// The 0x162 of the new entity `id` of `prefab` (module docs): the oldest others that match,
    /// born first and then by id, each told gone, until fewer than its cap, raised by each f4 tag
    /// its owner holds, stand within its radius.
    pub(super) fn cap(&mut self, id: EntityId, prefab: &Prefab) -> Vec<Outgoing> {
        let ents = &self.ents;
        let (Some(cap), Some(at)) = (&prefab.area_cap, ents.place.get(&id).map(|place| place.at))
        else {
            return Vec::new();
        };
        let owner = ents.owner.get(&id);
        let raised: i64 = (cap.raised.iter())
            .filter(|(tag, _)| owner.is_some_and(|&owner| self.holds_tag(owner, tag)))
            .map(|(_, by)| by)
            .sum();
        let mut near: Vec<(Instant, EntityId)> = ents
            .spawned
            .iter()
            .filter(|&(&other, spawned)| {
                let matches = if cap.tag.is_empty() {
                    spawned.prefab == prefab.path
                } else {
                    self.holds_tag(other, &cap.tag)
                };
                other != id
                    && matches
                    && (!cap.same_owner || ents.owner.get(&other) == owner)
                    && ents
                        .place
                        .get(&other)
                        .is_some_and(|place| distance(place.at, at) <= cap.radius)
            })
            .map(|(&other, spawned)| (spawned.born, other))
            .collect();
        near.sort_unstable();
        let keep = usize::try_from((cap.count + raised).saturating_sub(1)).unwrap_or(0);
        let oldest: Vec<EntityId> = near
            .iter()
            .take(near.len().saturating_sub(keep))
            .map(|&(_, other)| other)
            .collect();
        let mut events = Vec::new();
        for other in oldest {
            debug!(entity = %other, "an entity over its cap; removed");
            events.extend(self.despawn(other));
        }
        events
    }

    /// The minion `id`'s activation at its first tick (module docs): to the players told of its
    /// birth who are still present, once.
    pub(super) fn activate_minion(&mut self, id: EntityId) -> Vec<Outgoing> {
        let Some(minion) = self
            .ents
            .minion
            .get_mut(&id)
            .filter(|minion| !minion.active)
        else {
            return Vec::new();
        };
        minion.active = true;
        let event = minion.activation(id);
        let told = self.ents.told.get(&id).map_or(&[][..], Vec::as_slice);
        self.to_told(told, &event)
    }

    /// Plays `state` on the minion `id` from `now` (module docs); nothing on another holder.
    pub(crate) fn play(&mut self, id: EntityId, state: &str, now: Instant) {
        if let Some(minion) = self.ents.minion.get_mut(&id) {
            minion.playing = Some(Playing {
                state: state.to_owned(),
                started: now,
                fired: 0,
            });
        }
    }

    /// The keys of the state the minion `id` plays that `now` reached, over `blocks` (module
    /// docs): what each key's effect tells, then its spawns.
    pub(super) fn text_keys(
        &mut self,
        blocks: &Blocks,
        id: EntityId,
        now: Instant,
    ) -> Vec<Outgoing> {
        let ents = &self.ents;
        let playing = ents
            .minion
            .get(&id)
            .and_then(|minion| minion.playing.clone());
        let (Some(playing), Some(spawned), Some(&owner)) =
            (playing, ents.spawned.get(&id), ents.owner.get(&id))
        else {
            return Vec::new();
        };
        let content = Arc::clone(&self.content);
        let (Some(prefab), Some(times)) = (
            content.prefabs.get(&spawned.prefab),
            content.keys.get(&spawned.prefab, &playing.state),
        ) else {
            return Vec::new();
        };
        let elapsed = now.saturating_duration_since(playing.started).as_secs_f32();
        let mut fired = playing.fired;
        let (mut events, mut spawns) = (Vec::new(), Vec::new());
        // Cast by its owner with its spare id as source, as its birth's effects.
        let who = (id, owner, super::spare_of(id));
        let due = |fired: usize, at: f32| at <= elapsed && fired < playing.fired + MAX_KEYS;
        while let Some((_, key)) = times.nth(fired).filter(|&(at, _)| due(fired, at)) {
            fired += 1;
            let effects = prefab
                .text_keys
                .iter()
                .filter(|entry| entry.key.eq_ignore_ascii_case(key));
            for entry in effects {
                let applied = self.apply(who, &entry.effect, Via::Hit, now);
                events.extend(applied.events);
                spawns.extend(applied.spawns);
            }
        }
        if let Some(minion) = self.ents.minion.get_mut(&id)
            && let Some(playing) = &mut minion.playing
        {
            playing.fired = fired;
        }
        events.extend(self.run_spawns_at(blocks, spawns, now, 1));
        events
    }
}
