//! Runs delve modifiers: what the mods in a tier's plan ([`super::plan`]) do. The data is
//! data/delves/mods.yaml ([`ModsData`]), and each effect it names comes from the install.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{EffectDetail, Modifier, SpawnPrefabs};
use serde::Deserialize;

use super::DelveData;
use super::births::{self, Birth, Role};
use super::devices::{DelveDevice, DeviceKind};
use super::events::Part;
use super::later::What;
use super::plan::{self, TierPlan};
use super::types::{SpawnForm, region_of};
use crate::effects::{Outcome, SpawnRequest, Via};
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::{Instance, Sim};

/// A creature's prefab kind (the install's 0x58).
const CREATURE: u8 = 0x58;

/// data/delves/mods.yaml. Its file holds each value's source.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModsData {
    pub src: String,
    pub creature_mods: BTreeMap<String, Vec<String>>,
    pub path_mods: BTreeMap<String, Vec<String>>,
    pub lair_mods: BTreeMap<String, LairRow>,
    pub mutators: BTreeMap<String, MutatorRow>,
    pub first_mutator_after_ms: u64,
    pub summons_under: String,
    pub under_pressure: UnderPressure,
    pub refill: Refill,
    pub deltaliths: Deltaliths,
}

/// A lair mod's run-time part.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LairRow {
    /// The boss's stat 11 at its birth.
    #[serde(default)]
    pub incoming: Option<f32>,
    /// The effects its boss holds.
    #[serde(default)]
    pub effects: Vec<String>,
}

/// A tier mutator's player effect.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MutatorRow {
    pub effect: String,
    /// Whether its stat modifiers go on alone.
    #[serde(default)]
    pub stats: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnderPressure {
    /// The least depth.
    pub from: u32,
    pub effect: String,
}

/// The flask refill.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Refill {
    /// The flask's pool.
    pub pool: u32,
    /// The stat its count is.
    pub stat: usize,
    /// The pool a boss birth clears.
    pub cleared: u32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Deltaliths {
    pub prefab: String,
    pub yaw: f32,
    pub entry_max: usize,
    pub lair_max: usize,
    pub lair_late_ms: u64,
    pub entry_creature: Vec<[i32; 3]>,
    pub entry_other: Vec<[i32; 3]>,
    pub entry_y: i32,
    pub lair: Vec<[f32; 3]>,
}

impl Deltaliths {
    /// The sign prefab of `deco`.
    #[must_use]
    pub fn prefab_of(&self, deco: &str) -> String {
        self.prefab.replace("{deco}", deco).to_ascii_lowercase()
    }
}

/// The built-in mods.yaml.
fn data() -> &'static ModsData {
    &DelveData::builtin().mods
}

/// A Vulnerable lair mod's stat 11 for its boss, by its plan id.
#[must_use]
pub fn incoming(lair_mod: &str) -> Option<f32> {
    data().lair_mods.get(lair_mod)?.incoming
}

/// The modifiers' components on the wire: a deltalith's, which its prefab gives.
#[derive(Debug, Clone, PartialEq)]
pub enum ModsPart {
    /// 0x2E: where it stands, its prefab's scale, facing `yaw` degrees.
    Transform {
        /// f0.
        at: [f32; 3],
        /// f4, its prefab's; `None` where the content lacks the prefab, whose own scale the
        /// client then keeps (a default 1 doubled a half-size deltalith).
        scale: Option<f32>,
        /// f6's turn.
        yaw: f32,
    },
    /// 0x60, sent empty (on every captured deltalith).
    Interactable,
    /// 0x4A: its model's blueprint and scale.
    Model {
        /// f0.
        blueprint: String,
        /// f1.
        scale: f32,
    },
    /// 0xCE: its sign's title and content keys.
    Sign {
        /// f0.
        titles: Vec<String>,
        /// f1.
        contents: Vec<String>,
    },
    /// 0x2C: its particle effect and scale.
    Particle {
        /// f0.
        path: String,
        /// f8.
        scale: f32,
    },
}

/// A deltalith's state: the deco it shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DeltalithState {
    /// Its deco, `placeable/deco/delve/<deco>_interactable`.
    pub deco: String,
}

/// A modifier's delayed step ([`What::Mods`]).
#[derive(Debug, Clone, PartialEq)]
pub enum ModsStep {
    /// Tier `n`'s mutator goes on (tier 0's, a frame after the entry).
    Mutator(u32),
    /// Tier `n`'s late lair sign of `deco` at `at`.
    LairSign {
        /// The tier.
        n: u32,
        deco: String,
        /// Where.
        at: [f32; 3],
    },
}

/// What a summon's birth takes of its spawner (`births::spawn_as`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Summoned {
    /// Its owner, 0x0C f0 and f2: its spawner's holder.
    pub owner: Option<EntityId>,
    /// The velocity it is thrown at.
    pub velocity: Option<[f32; 3]>,
    /// The effects its owner casts on it in its frame (0x11A f14).
    pub effects: Vec<String>,
}

/// The tier mutator on now.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Mutator {
    tier: u32,
    deco: String,
    /// Each player's hold: the effect, or the server id of its stat modifiers.
    held: BTreeMap<SessionId, EntityId>,
}

/// What a delve keeps of its modifiers ([`super::Delve`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModsState {
    /// Each living delve mob's birth, its clone's.
    pub(crate) births: BTreeMap<EntityId, Birth>,
    /// The tier mutator on now.
    pub(crate) mutator: Option<Mutator>,
    /// Under Pressure's hold on each player.
    pub(crate) pressure: BTreeMap<SessionId, EntityId>,
}

/// What the engine keeps of a delve's modifiers (`Sim::delve_mods`).
#[derive(Debug, Default)]
pub struct SimMods {
    /// The summons waiting for their births, in order.
    pub(crate) summons: Vec<SpawnRequest>,
    /// The mobs with a target, whose next chase is no aggro.
    pub(crate) chasing: BTreeSet<EntityId>,
}

impl Sim {
    /// Whether `request` of `spawn` is a delve summon, queued for its birth.
    pub(crate) fn delve_summon(&mut self, request: &SpawnRequest, spawn: &SpawnPrefabs) -> bool {
        if self.delve_mods.is_none() || !request.prefab.starts_with(&data().summons_under) {
            return false;
        }
        let clone = spawn.flags[3] && spawn.prefabs.is_empty();
        let creatures = !spawn.prefabs.is_empty()
            && (spawn.prefabs.iter())
                .all(|path| (self.content.prefabs.get(path)).is_some_and(|p| p.kind == CREATURE));
        if !(clone || creatures) {
            return false;
        }
        if let Some(mods) = self.delve_mods.as_mut() {
            mods.summons.push(request.clone());
        }
        true
    }
}

/// Applies each of `paths` to `holder`, cast by `caster` with `source`, as `via` says: their
/// events and spawns; the ids added, in order.
fn put_on(
    instance: &mut Instance,
    (holder, caster, source): (EntityId, EntityId, Option<i64>),
    paths: &[String],
    via: Via,
    now: Instant,
) -> (Vec<Outgoing>, Vec<EntityId>) {
    let mut events = Vec::new();
    let mut added = Vec::new();
    for path in paths {
        let applied = instance.sim.apply((holder, caster, source), path, via, now);
        if let Some(Outcome::Added(id)) = applied.outcome() {
            added.push(*id);
        }
        events.extend(applied.events);
        let (sim, blocks) = instance.sim_and_blocks();
        events.extend(sim.run_spawns(&blocks, applied.spawns, now));
    }
    (events, added)
}

/// The delve mob `entity`, just born of `birth` at `now`: its birth kept, then its mods' effects.
pub(crate) fn born(
    instance: &mut Instance,
    entity: EntityId,
    birth: &Birth,
    now: Instant,
) -> Vec<Outgoing> {
    let data = data();
    let Some(delve) = instance.delve.as_mut() else {
        return Vec::new();
    };
    delve.mods.births.insert(entity, birth.clone());
    if birth.clone || matches!(birth.role, Role::Summon | Role::Npc) {
        return Vec::new();
    }
    let mut paths: Vec<String> = (birth.mods.iter())
        .filter_map(|id| data.creature_mods.get(id))
        .flatten()
        .cloned()
        .collect();
    let tagged = birth
        .path_tag
        .as_ref()
        .and_then(|tag| data.path_mods.get(tag));
    paths.extend(tagged.into_iter().flatten().cloned());
    if birth.role == Role::Boss {
        let plan = plan::plan_of(instance, birth.tier);
        let lair = plan.and_then(|plan| data.lair_mods.get(plan.lair_mod.as_deref()?));
        paths.extend(lair.into_iter().flat_map(|row| row.effects.iter().cloned()));
    }
    put_on(instance, (entity, entity, None), &paths, Via::Hit, now).0
}

/// Forgets the delve mob `entity`'s birth, gone.
pub(crate) fn gone(instance: &mut Instance, entity: EntityId) {
    if let Some(delve) = instance.delve.as_mut() {
        delve.mods.births.remove(&entity);
    }
}

/// The summons queued since the last tick, born at `now`.
pub(crate) fn bear_summons(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let requests = (instance.sim.delve_mods.as_mut())
        .map(|mods| std::mem::take(&mut mods.summons))
        .unwrap_or_default();
    let mut events = Vec::new();
    for request in requests {
        events.extend(summon(instance, &request, now));
    }
    // The births of the mobs gone since.
    let gone: Vec<EntityId> = (instance.delve.as_ref())
        .map(|delve| delve.mods.births.keys().copied().collect())
        .unwrap_or_default();
    for entity in gone {
        if !instance.sim.ents.brain.contains_key(&entity) {
            self::gone(instance, entity);
        }
    }
    events
}

/// One summon's births at `now`: each prefab its spawn lists, or its holder's own for a clone.
fn summon(instance: &mut Instance, request: &SpawnRequest, now: Instant) -> Vec<Outgoing> {
    let content = Arc::clone(instance.content());
    let Some(EffectDetail::Spawn(spawn)) = content
        .prefabs
        .get(&request.prefab)
        .and_then(|prefab| Some(&prefab.effect.as_ref()?.detail))
    else {
        return Vec::new();
    };
    let holder = request.holder;
    let Some(at) = instance.sim.at(holder, now) else {
        return Vec::new();
    };
    let parent = instance.delve.as_ref();
    let Some(parent) = parent
        .and_then(|delve| delve.mods.births.get(&holder))
        .cloned()
    else {
        return Vec::new();
    };
    let prefabs = if spawn.prefabs.is_empty() {
        vec![parent.prefab.clone()]
    } else {
        spawn.prefabs.clone()
    };
    let mut events = Vec::new();
    for prefab in prefabs {
        let birth = if spawn.prefabs.is_empty() {
            parent.clone_of()
        } else {
            Birth {
                prefab,
                role: Role::Summon,
                clone: false,
                mods: Vec::new(),
                room: None,
                path_tag: None,
                lair_tag: None,
                ..parent.clone()
            }
        };
        let (place, velocity) = placed(instance, spawn, at);
        let summoned = Summoned {
            owner: Some(holder),
            velocity,
            effects: spawn.field_14.clone(),
        };
        let yaw = std::f32::consts::TAU * instance.sim.dice.unit();
        let form = (place, yaw, SpawnForm::Asset);
        let (entity, told) = births::spawn_as(instance, &birth, form, &summoned, now);
        events.extend(told);
        events.extend(cap(instance, entity, &birth.prefab, now));
        let activates = now + crate::dungeon_runs::ACTIVATE_AFTER;
        instance.runs.activations.push((activates, entity, false));
    }
    events
}

/// A summon's 0x162 at its birth, as a minion's (`FUN_1406f4960`). While its cap or more others
/// of its prefab (or holding its tag), of its owner when f3, stand within its radius, the oldest
/// goes. It's sent as gone (spitsFire's turrets, 3 within 32 blocks). The removal's wire form is
/// a guess.
fn cap(instance: &mut Instance, id: EntityId, prefab: &str, now: Instant) -> Vec<Outgoing> {
    let content = Arc::clone(instance.content());
    let cap = content
        .prefabs
        .get(prefab)
        .and_then(|p| p.area_cap.as_ref());
    let (Some(cap), Some(at)) = (cap, instance.sim.at(id, now)) else {
        return Vec::new();
    };
    let Some(delve) = instance.delve.as_ref() else {
        return Vec::new();
    };
    let sim = &instance.sim;
    let owner = |entity| (sim.ents.brain.get(&entity)).and_then(|mind| mind.view.owner);
    let raised: i64 = (cap.raised.iter())
        .filter(|(tag, _)| owner(id).is_some_and(|owner| sim.holds_tag(owner, tag)))
        .map(|(_, by)| by)
        .sum();
    // Ids rise with each birth: the lowest is the oldest.
    let near: Vec<EntityId> = (delve.mods.births.iter())
        .filter(|&(&other, birth)| {
            let matches = if cap.tag.is_empty() {
                birth.prefab == prefab
            } else {
                sim.holds_tag(other, &cap.tag)
            };
            other != id
                && matches
                && !sim.ents.dead(other)
                && (!cap.same_owner || owner(other) == owner(id))
                && (sim.at(other, now)).is_some_and(|there| {
                    let d: f32 = (0..3).map(|i| (there[i] - at[i]).powi(2)).sum();
                    d <= cap.radius * cap.radius
                })
        })
        .map(|(&other, _)| other)
        .collect();
    let keep = usize::try_from((cap.count + raised).saturating_sub(1)).unwrap_or(0);
    let oldest = near[..near.len().saturating_sub(keep)].to_vec();
    let mut events = Vec::new();
    for mob in oldest {
        events.extend(instance.sim.drop_ability_entities_of(mob));
        if let Some(position) = instance.sim.remove_mob(mob, now) {
            events.extend(
                instance
                    .sim
                    .to_all(&WorldEvent::MobRemoved { mob, position }),
            );
        }
        gone(instance, mob);
    }
    events
}

/// Where a summon of `spawn` held at `at` is born, and the velocity it is thrown at. A
/// RandomVelocity's is born at its holder's feet and offset. Its velocity is multiplied by a
/// factor in its range, turned by a yaw in its range and a bearing the run draws. A chicken's is
/// (0.55, 8.25, 9.62), up 6 * 1.375, out 7 * 1.375. A RandomInRadius's is born at a distance in
/// its range, a bearing drawn (level). Any other's is born at the holder.
fn placed(
    instance: &mut Instance,
    spawn: &SpawnPrefabs,
    at: [f32; 3],
) -> ([f32; 3], Option<[f32; 3]>) {
    let dice = &mut instance.sim.dice;
    if let Some(random) = &spawn.random {
        let [low, high] = random.factor;
        let factor = low + (high - low) * dice.unit();
        let [y0, y1] = random.yaw;
        let turn =
            (y0 + (y1 - y0) * dice.unit()).to_radians() + std::f32::consts::TAU * dice.unit();
        let [ahead, up, side] = random.velocity.map(|v| v * factor);
        let (sin, cos) = turn.sin_cos();
        let velocity = [ahead * sin + side * cos, up, ahead * cos - side * sin];
        let start = [0, 1, 2].map(|k| at[k] + random.offset[k]);
        return (start, Some(velocity));
    }
    if let Some(scatter) = spawn.scatter.as_deref() {
        let [low, high] = scatter.radius;
        let away = low + (high - low) * dice.unit();
        let (sin, cos) = (std::f32::consts::TAU * dice.unit()).sin_cos();
        return ([at[0] + away * sin, at[1], at[2] + away * cos], None);
    }
    (at, None)
}

/// The stat modifiers of the mutator effect `path` that go on alone: its stat effect's, the
/// Nullify dropped.
fn mutator_mods(instance: &Instance, path: &str) -> Vec<Modifier> {
    let prefab = instance.content().prefabs.get(path);
    let detail = prefab.and_then(|prefab| Some(&prefab.effect.as_ref()?.detail));
    let Some(EffectDetail::Stats(stats)) = detail else {
        return Vec::new();
    };
    (stats.modifiers.iter())
        .filter(|modifier| modifier.op != crate::stats::op::NULLIFY)
        .cloned()
        .collect()
}

/// The mutator of row `row` on `session`'s player at `now`: its hold and what it tells.
fn hold(
    instance: &mut Instance,
    session: SessionId,
    row: &MutatorRow,
    now: Instant,
) -> Option<(EntityId, Vec<Outgoing>)> {
    let player = instance.sim.players.get(&session)?.entity;
    if row.stats {
        let mods = mutator_mods(instance, &row.effect);
        let id = instance.sim.ids.next();
        let mut events = Vec::new();
        instance
            .sim
            .put_mods(id, player, id, &mods, true, &mut events);
        return Some((id, events));
    }
    let service = instance
        .delve
        .as_ref()
        .and_then(|delve| delve.service().entity());
    // The id's eight bytes as they are.
    let source = service.map(|service| service.0 as i64);
    let (events, added) = put_on(
        instance,
        (player, player, source),
        std::slice::from_ref(&row.effect),
        Via::Applier,
        now,
    );
    Some((added.first().copied()?, events))
}

/// Takes the mutator of row `row` held by `id` off `session`'s player.
fn unhold(
    instance: &mut Instance,
    session: SessionId,
    row: &MutatorRow,
    id: EntityId,
) -> Vec<Outgoing> {
    if !row.stats {
        return instance.sim.end_effects(vec![id], true);
    }
    let Some(player) = instance
        .sim
        .players
        .get(&session)
        .map(|player| player.entity)
    else {
        return Vec::new();
    };
    let mut events = Vec::new();
    instance
        .sim
        .put_mods(id, player, id, &[], true, &mut events);
    events
}

/// Tier `n`'s mutator on every player at `now`; nothing for a tier without one, or
/// one whose deco mods.yaml lacks.
pub fn mutator_on(instance: &mut Instance, n: u32, now: Instant) -> Vec<Outgoing> {
    let mut events = mutator_off(instance, now);
    let Some(deco) = plan::plan_of(instance, n).and_then(|plan| Some(plan.mutator?.1)) else {
        return events;
    };
    let Some(row) = data().mutators.get(&deco) else {
        return events;
    };
    let sessions: Vec<SessionId> = instance.sim.players.keys().copied().collect();
    let mut held = BTreeMap::new();
    for session in sessions {
        if let Some((id, told)) = hold(instance, session, row, now) {
            held.insert(session, id);
            events.extend(told);
        }
    }
    if let Some(delve) = instance.delve.as_mut() {
        delve.mods.mutator = Some(Mutator {
            tier: n,
            deco,
            held,
        });
    }
    events
}

/// The mutator on now off every player at `now`.
pub fn mutator_off(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let _ = now;
    let Some(mutator) = instance
        .delve
        .as_mut()
        .and_then(|delve| delve.mods.mutator.take())
    else {
        return Vec::new();
    };
    let Some(row) = data().mutators.get(&mutator.deco) else {
        return Vec::new();
    };
    let mut events = Vec::new();
    for (session, id) in mutator.held {
        events.extend(unhold(instance, session, row, id));
    }
    events
}

/// `session`'s player's flask refilled at `now`: the pool to floor(stat 16) when it
/// changes; at a boss's birth (`boss`) pool 2 cleared first.
pub fn refill(
    instance: &mut Instance,
    session: SessionId,
    boss: bool,
    now: Instant,
) -> Vec<Outgoing> {
    let refill = data().refill;
    let Some(player) = instance.sim.players.get(&session) else {
        return Vec::new();
    };
    let entity = player.entity;
    let full = player.stats.value(refill.stat).floor().max(0.0);
    let mut events = Vec::new();
    if boss && instance.sim.fuel.amount(entity, refill.cleared) != 0.0 {
        events.extend(instance.sim.set_fuel(entity, refill.cleared, 0.0, now));
    }
    if instance.sim.fuel.amount(entity, refill.pool) != full {
        events.extend(instance.sim.set_fuel(entity, refill.pool, full, now));
    }
    events
}

/// Every player's flask refilled at `now` ([`refill`]).
fn refill_all(instance: &mut Instance, boss: bool, now: Instant) -> Vec<Outgoing> {
    let sessions: Vec<SessionId> = instance.sim.players.keys().copied().collect();
    (sessions.into_iter())
        .flat_map(|session| refill(instance, session, boss, now))
        .collect()
}

/// Under Pressure on `session`'s player, come into tier region `n` at `now`: from
/// its depth, the players' sheets at it first (0x3AC f7 no later than the add).
pub fn pressure(
    instance: &mut Instance,
    session: SessionId,
    n: u32,
    now: Instant,
) -> Vec<Outgoing> {
    let rule = &data().under_pressure;
    let Some(depth) = plan::plan_of(instance, n).map(|plan| plan.depth) else {
        return Vec::new();
    };
    let held = instance
        .delve
        .as_ref()
        .is_some_and(|delve| delve.mods.pressure.contains_key(&session));
    let Some(player) = instance
        .sim
        .players
        .get(&session)
        .map(|player| player.entity)
    else {
        return Vec::new();
    };
    if depth < rule.from || held {
        return Vec::new();
    }
    plan::set_depth(instance, i64::from(depth));
    let (events, added) = put_on(
        instance,
        (player, player, None),
        std::slice::from_ref(&rule.effect),
        Via::Applier,
        now,
    );
    if let (Some(&id), Some(delve)) = (added.first(), instance.delve.as_mut()) {
        delve.mods.pressure.insert(session, id);
    }
    events
}

/// `session`'s dead player is back to life at `now`: the mutator on now and Under Pressure go on
/// it again, whose effects its death ended. A mutator of stat modifiers alone outlived it.
pub(crate) fn came_back(
    instance: &mut Instance,
    session: SessionId,
    now: Instant,
) -> Vec<Outgoing> {
    let Some(delve) = instance.delve.as_mut() else {
        return Vec::new();
    };
    let ended = |id: Option<&EntityId>| id.is_none_or(|id| instance.sim.effects.get(*id).is_none());
    let mutator = (delve.mods.mutator.as_ref())
        .filter(|mutator| ended(mutator.held.get(&session)))
        .and_then(|mutator| data().mutators.get(&mutator.deco))
        .filter(|row| !row.stats);
    if ended(delve.mods.pressure.get(&session)) {
        delve.mods.pressure.remove(&session);
    }
    let mut events = Vec::new();
    if let Some((id, told)) = mutator.and_then(|row| hold(instance, session, row, now)) {
        events.extend(told);
        if let Some(mutator) = (instance.delve.as_mut()).and_then(|d| d.mods.mutator.as_mut()) {
            mutator.held.insert(session, id);
        }
    }
    let at = instance.sim.players.get(&session).map(|p| p.position.x);
    if let Some(x) = at {
        events.extend(pressure(instance, session, region_of(x), now));
    }
    events
}

/// `session`'s player leaves the delve at `now`: its mutator and Under Pressure off.
pub fn left(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    let _ = now;
    let Some(delve) = instance.delve.as_mut() else {
        return Vec::new();
    };
    let pressure = delve.mods.pressure.remove(&session);
    let mutator = delve.mods.mutator.as_mut();
    let held =
        mutator.and_then(|mutator| Some((mutator.deco.clone(), mutator.held.remove(&session)?)));
    let mut events = Vec::new();
    if let Some((deco, id)) = held
        && let Some(row) = data().mutators.get(&deco)
    {
        events.extend(unhold(instance, session, row, id));
    }
    events.extend(pressure.map_or_else(Vec::new, |id| instance.sim.end_effects(vec![id], true)));
    events
}

/// `session`'s player joined at `now`: its entry refill, and the mutator on now (a late
/// joiner holds it as the others do).
pub fn joined(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    let mut events = refill(instance, session, false, now);
    let deco = instance
        .delve
        .as_ref()
        .and_then(|delve| Some(delve.mods.mutator.as_ref()?.deco.clone()));
    if let Some(row) = deco.and_then(|deco| data().mutators.get(&deco))
        && let Some((id, told)) = hold(instance, session, row, now)
    {
        events.extend(told);
        if let Some(mutator) = instance
            .delve
            .as_mut()
            .and_then(|delve| delve.mods.mutator.as_mut())
        {
            mutator.held.insert(session, id);
        }
    }
    events
}

/// Tier `n` began at `now`: its mutator (tier 0's a frame later, `later`), then every flask.
pub fn tier_started(instance: &mut Instance, n: u32, now: Instant) -> Vec<Outgoing> {
    let mut events = Vec::new();
    if n == 0 {
        let at = now + Duration::from_millis(data().first_mutator_after_ms);
        if let Some(delve) = instance.delve.as_mut() {
            delve.later_mut().push(at, What::Mods(ModsStep::Mutator(0)));
        }
    } else {
        events.extend(mutator_on(instance, n, now));
    }
    events.extend(refill_all(instance, false, now));
    events
}

/// Tier `n`'s boss was born at `now`: every flask refilled.
pub fn boss_born(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    refill_all(instance, true, now)
}

/// Tier `n`'s boss died at `now`: its mutator off.
pub fn boss_died(instance: &mut Instance, n: u32, now: Instant) -> Vec<Outgoing> {
    let on = instance
        .delve
        .as_ref()
        .and_then(|delve| Some(delve.mods.mutator.as_ref()?.tier));
    if on != Some(n) {
        return Vec::new();
    }
    mutator_off(instance, now)
}

/// One of the modifiers' delayed steps at `now`.
pub(crate) fn step(instance: &mut Instance, step: ModsStep, now: Instant) -> Vec<Outgoing> {
    match step {
        ModsStep::Mutator(n) => mutator_on(instance, n, now),
        ModsStep::LairSign { n, deco, at } => sign(instance, n, &deco, at),
    }
}

/// The sign of `deco` made for tier `n` at `at`, sent to those who see its column.
fn sign(instance: &mut Instance, n: u32, deco: &str, at: [f32; 3]) -> Vec<Outgoing> {
    let rule = &data().deltaliths;
    let id = instance.sim.ids.next();
    let mut device =
        DelveDevice::new(DeviceKind::Deltalith, rule.prefab_of(deco), n).facing(rule.yaw);
    device.state = super::devices::DeviceState::Deltalith(DeltalithState {
        deco: deco.to_owned(),
    });
    instance.spawn_device(id, device, at, None);
    // The full form, as every deltalith's send; none uses the asset form.
    let Some(record) = instance.device_record(id, false, false) else {
        return Vec::new();
    };
    instance.show_created(id, record)
}

/// The creature deltaliths of `plan` (one per creature type and mod pair, a shared mod again),
/// then the others (its mutator, its loot tag, its path mod), each a deco.
fn entry_decos(plan: &TierPlan) -> (Vec<String>, Vec<String>) {
    let rows = &DelveData::builtin().plan;
    let deco = |id: &str| rows.creature_mod(id).and_then(|row| row.deco.clone());
    let creatures: Vec<String> = (plan.types.iter())
        .flat_map(|kind| kind.mods.iter())
        .filter_map(|id| deco(id))
        .collect();
    let mut others: Vec<String> = plan.mutator.iter().map(|(_, deco)| deco.clone()).collect();
    others.extend(plan.vault.then(|| rows.vault.deco.clone()));
    let path_mod = plan.path_mod.as_deref();
    let path_mod = path_mod.and_then(|id| rows.path_mods.rows.iter().find(|row| row.id == id));
    others.extend(path_mod.and_then(|row| row.deco.clone()));
    (creatures, others)
}

/// `count` places among `slots`: one each while they last, else the first take a pair, a step
/// along its slot's wall to each side.
fn places(slots: &[SignPlace], count: usize) -> Vec<[f32; 3]> {
    let pairs = count.saturating_sub(slots.len()).min(slots.len());
    let mut places = Vec::new();
    for (k, &(at, along)) in slots.iter().enumerate() {
        if k < pairs {
            places.extend([-1.0, 1.0].map(|side| [0, 1, 2].map(|i| at[i] + side * along[i])));
        } else {
            places.push(at);
        }
    }
    places.truncate(count);
    places
}

/// A deltalith's place and the step along its wall to a pair's places beside it.
pub type SignPlace = ([f32; 3], [f32; 3]);

/// A start room's sign places from its ground: the creatures' and the others'.
pub type EntrySlots<'a> = (&'a [SignPlace], &'a [SignPlace]);

/// The step along a wall at +/-z (the start room's walls in its o0 frame).
const ALONG_X: [f32; 3] = [1.0, 0.0, 0.0];

/// Tier `n`'s start-room deltaliths made at `now`. They stand at `slots` when the ground gives
/// them (its creature places, then its other places), else at mods.yaml's template o0 places. It
/// gives their sends to those who see them. The creature signs' order is a draw of the run.
pub fn entry_signs(
    instance: &mut Instance,
    n: u32,
    slots: Option<EntrySlots<'_>>,
    now: Instant,
) -> Vec<Outgoing> {
    let _ = now;
    let rule = &data().deltaliths;
    let Some(plan) = plan::plan_of(instance, n) else {
        return Vec::new();
    };
    let (creatures, others) = entry_decos(&plan);
    let local = |cells: &[[i32; 3]]| -> Vec<SignPlace> {
        let x0 = super::types::REGION_WIDTH * n as f32;
        (cells.iter())
            .map(|&[x, y, z]| {
                let at = [
                    x0 + x as f32 + 0.5,
                    (y + rule.entry_y) as f32,
                    z as f32 + 0.5,
                ];
                (at, ALONG_X)
            })
            .collect()
    };
    let (mut first, second) = match slots {
        Some((first, second)) => (first.to_vec(), second.to_vec()),
        None => (local(&rule.entry_creature), local(&rule.entry_other)),
    };
    // The creatures' places in an order the run draws (random in captures).
    for k in (1..first.len()).rev() {
        let pick = (instance.sim.dice.unit() * (k + 1) as f32) as usize;
        first.swap(k, pick.min(k));
    }
    let mut signs: Vec<(String, [f32; 3])> = creatures
        .iter()
        .cloned()
        .zip(places(&first, creatures.len()))
        .collect();
    signs.extend(others.iter().cloned().zip(places(&second, others.len())));
    signs.truncate(rule.entry_max);
    signs
        .into_iter()
        .flat_map(|(deco, at)| sign(instance, n, &deco, at))
        .collect()
}

/// Tier `n`'s start-room deltaliths at `now` on the ground's start places
/// (`StartIndex::creature_signs` and `other_signs`). The creatures' stand in front of their
/// trophies on the floor. The others' stand on the floor's tag-16 cells (by x, then z: the first
/// at the lower z). Each sign is at its cell's centre on its floor.
pub fn ground_entry_signs(instance: &mut Instance, n: u32, now: Instant) -> Vec<Outgoing> {
    let Some(index) = super::timers::ground_index(instance, n) else {
        return Vec::new();
    };
    let mut creatures: Vec<SignPlace> = (index.start.creature_signs.iter())
        .map(|&(cell, along)| (centre(cell), along.map(|v| v as f32)))
        .collect();
    let mut others: Vec<SignPlace> = (index.start.other_signs.iter())
        .map(|&cell| (centre(cell), ALONG_X))
        .collect();
    let by_xz = |a: &SignPlace, b: &SignPlace| (a.0[0], a.0[2]).partial_cmp(&(b.0[0], b.0[2]));
    creatures.sort_by(|a, b| by_xz(a, b).unwrap_or(std::cmp::Ordering::Equal));
    others.sort_by(|a, b| by_xz(a, b).unwrap_or(std::cmp::Ordering::Equal));
    if creatures.is_empty() {
        creatures.clone_from(&others);
    }
    entry_signs(instance, n, Some((&creatures, &others)), now)
}

/// Tier `n`'s lair deltaliths at `now` on the ground's lair slots A-D (when the lair's
/// controller is first sent, the lair room streaming in), each at its cell's centre on its
/// floor. Nothing without the ground's index.
pub fn ground_lair_signs(instance: &mut Instance, n: u32, now: Instant) -> Vec<Outgoing> {
    let Some(index) = super::timers::ground_index(instance, n) else {
        return Vec::new();
    };
    let places: Vec<[f32; 3]> = index
        .lair
        .deltaliths
        .iter()
        .map(|&cell| centre(cell))
        .collect();
    let origin = index.lair.block.bounds.0.map(|v| v as f32);
    lair_signs(instance, n, Some(&places), origin, now)
}

/// The centre of the cell `[x, y, z]` on its floor.
fn centre([x, y, z]: [i32; 3]) -> [f32; 3] {
    [x as f32 + 0.5, y as f32, z as f32 + 0.5]
}

/// The lair deltaliths of `plan`: its mutator, its loot tag, its lair mod, then its boss's mods
/// but the placebo; past `most`, the boss's second mod dropped.
fn lair_decos(plan: &TierPlan, most: usize) -> Vec<String> {
    let rows = &DelveData::builtin().plan;
    let mut decos: Vec<String> = plan.mutator.iter().map(|(_, deco)| deco.clone()).collect();
    decos.extend(plan.vault.then(|| rows.vault.deco.clone()));
    let lair = plan.lair_mod.as_deref();
    let lair = lair.and_then(|id| rows.lair_mods.rows.iter().find(|row| row.id == id));
    decos.extend(lair.map(|row| row.deco.clone()));
    let mut boss: Vec<String> = (plan.boss_mods.iter())
        .filter_map(|id| rows.creature_mod(id)?.deco.clone())
        .collect();
    if decos.len() + boss.len() > most && boss.len() > 1 {
        boss.remove(1);
    }
    decos.extend(boss);
    decos.truncate(most);
    decos
}

/// Tier `n`'s lair deltaliths at `now`, at `slots` A-D when the ground gives them,
/// else mods.yaml's places from the lair cell's least corner `origin`: A-C now, sent to those who
/// see them, D `lair_late_ms` later.
pub fn lair_signs(
    instance: &mut Instance,
    n: u32,
    slots: Option<&[[f32; 3]]>,
    origin: [f32; 3],
    now: Instant,
) -> Vec<Outgoing> {
    let rule = &data().deltaliths;
    let Some(plan) = plan::plan_of(instance, n) else {
        return Vec::new();
    };
    let decos = lair_decos(&plan, rule.lair_max);
    let at: Vec<[f32; 3]> = match slots {
        Some(slots) => slots.to_vec(),
        None => (rule.lair.iter())
            .map(|place| [0, 1, 2].map(|k| origin[k] + place[k]))
            .collect(),
    };
    let mut events = Vec::new();
    for (k, (deco, at)) in decos.into_iter().zip(at).enumerate() {
        if k + 1 == rule.lair_max {
            let when = now + Duration::from_millis(rule.lair_late_ms);
            if let Some(delve) = instance.delve.as_mut() {
                delve
                    .later_mut()
                    .push(when, What::Mods(ModsStep::LairSign { n, deco, at }));
            }
        } else {
            events.extend(sign(instance, n, &deco, at));
        }
    }
    events
}

/// The parts the column view's send of the deltalith `entity` carries after its 0x00: its
/// transform, 0x60, its prefab's model, sign and particle (its prefab's values);
/// none for any other device.
pub(crate) fn view_parts(instance: &Instance, entity: EntityId) -> Vec<Part> {
    let Some(device) = instance.sim.ents.device.get(&entity) else {
        return Vec::new();
    };
    if device.kind != DeviceKind::Deltalith {
        return Vec::new();
    }
    let Some(at) = instance.sim.ents.place.get(&entity).map(|place| place.at) else {
        return Vec::new();
    };
    let prefab = instance.content().prefabs.get(&device.prefab);
    let mut parts = vec![
        ModsPart::Transform {
            at,
            scale: prefab.and_then(|prefab| prefab.scale),
            yaw: device.yaw.unwrap_or(data().deltaliths.yaw),
        },
        ModsPart::Interactable,
    ];
    if let Some(prefab) = prefab {
        parts.extend(prefab.model.as_ref().map(|model| ModsPart::Model {
            blueprint: model.blueprint.clone(),
            scale: model.scale,
        }));
        parts.extend(
            prefab
                .sign
                .as_deref()
                .map(|(titles, contents)| ModsPart::Sign {
                    titles: titles.clone(),
                    contents: contents.clone(),
                }),
        );
        parts.extend(
            prefab
                .particle
                .as_deref()
                .map(|(path, scale)| ModsPart::Particle {
                    path: path.clone(),
                    scale: *scale,
                }),
        );
    }
    parts.into_iter().map(Part::Mods).collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use libretrv_content::tables::{
        ApplyEffects, AreaCap, BodyCapsule, EffectDetail, FuelDef, FuelDefs, FuelMode, GrowthScale,
        Model, Prefab, Prefabs, RandomVelocity, RigidBody,
    };
    use libretrv_store::{Store, WorldId, WorldKind};

    use super::*;
    use crate::delves::DelveOrder;
    use crate::effects::EffectMap;
    use crate::mobs::MobState;
    use crate::stats::op;
    use crate::test_rig::{
        account, bare, base, class, flat_hub, modifier, palette, prefab, registry, spawner, stats,
        to, trigger,
    };
    use crate::{
        BlockCatalog, ClassCatalog, PlayerSeed, Registry, WorldContent, WorldFactory, WorldSpec,
    };

    const BERSERK: &str = "abilities/delve/mutators/berserker_onallykilled";
    const BERSERK_STATS: &str = "abilities/delve/mutators/berserker_onallykilled_stats";
    const BUFF: &str = "abilities/delve/mutators/buff_ondeath";
    const BUFF_AOE: &str = "abilities/delve/mutators/buff_ondeath_aoe";
    const CHICKENS: &str = "abilities/delve/mutators/spawnchicken_onaggro";
    const CHICKENS_SPAWN: &str = "abilities/delve/mutators/spawnchicken_onaggro_spawnchickens";
    const CHICKEN: &str = "npc/delve/minion/affix_chicken_shadow";
    const CLONE_SPAWN: &str = "abilities/delve/mutators/spawnclone_ondamage_spawnclone";
    const KILL_30: &str = "abilities/delve/mutators/generic_kill_30s";
    const REFILLER: &str = "abilities/delve/mutators/flaskrefiller_ondeath";
    const STUN: &str = "abilities/delve/mutators/stunondamage_periodic";
    const VAMPIRISM: &str = "abilities/delve/mutators/player_vampirism";
    const PRESSURE: &str = "abilities/delve/healthregen_scaling";
    const SIGN: &str = "placeable/deco/delve/berserker_interactable";
    const STACKING: &str = "abilities/delve/mutators/berserkerstacking_onallykilled";
    const STACKING_SPLITTER: &str =
        "abilities/delve/mutators/berserkerstacking_onallykilled_splitter";
    const STACKING_SCALEUP: &str =
        "abilities/delve/mutators/berserkerstacking_onallykilled_scaleup";
    const STACKING_STATS: &str = "abilities/delve/mutators/berserkerstacking_onallykilled_stats";
    const BEE: &str = "npc/delve/path/bee_taseroid";
    const PLAYER: SessionId = SessionId(1);

    /// The install's prefabs these tests need, in their shapes (the chains as installed, the
    /// bodies made up here).
    fn prefabs() -> Vec<Prefab> {
        let mut chickens = spawner(CHICKENS_SPAWN, CHICKEN, &[]);
        let mut clone = spawner(CLONE_SPAWN, CHICKEN, &[]);
        if let Some(EffectDetail::Spawn(spawn)) = chickens.effect.as_mut().map(|e| &mut e.detail) {
            spawn.random = Some(RandomVelocity {
                offset: [0.0; 3],
                velocity: [7.0, 6.0, 0.0],
                factor: [1.0, 1.5],
                yaw: [0.0, 360.0],
            });
            spawn.field_14 = vec![KILL_30.to_owned()];
        }
        if let Some(EffectDetail::Spawn(spawn)) = clone.effect.as_mut().map(|e| &mut e.detail) {
            spawn.prefabs.clear();
            spawn.flags[3] = true;
        }
        let terror = [
            modifier(11, op::NULLIFY, 0.0, "delvePlayerIncreaseIncomingDamage"),
            modifier(11, op::SET, 1.55, "delvePlayerIncreaseIncomingDamage"),
        ];
        let mut sign = bare(SIGN, f32::MIN);
        sign.effect = None;
        sign.kind = 0x4E;
        sign.scale = Some(0.5);
        sign.model = Some(Model {
            blueprint: "2020/delves/deltaliths/orange_number_06.blueprint".to_owned(),
            scale: 0.166_666,
        });
        sign.sign = Some(Box::new((
            vec!["$title".to_owned()],
            vec!["$content".to_owned()],
        )));
        sign.particle = Some(Box::new(("Particles/axes.pkfx".to_owned(), 1.0)));
        let chicken = Prefab {
            path: CHICKEN.to_owned(),
            kind: CREATURE,
            area_cap: Some(AreaCap {
                count: 3,
                radius: 32.0,
                same_owner: false,
                tag: String::new(),
                raised: Vec::new(),
            }),
            ..Prefab::default()
        };
        let mut prefabs = vec![
            trigger(BERSERK, BERSERK_STATS, |t| {
                t.on_ally_death = true;
                t.cooldown = 3.0;
            }),
            stats(
                BERSERK_STATS,
                f32::MIN,
                vec![modifier(12, op::ADD, 0.5, "delve_berserkerStrength")],
                false,
            ),
            trigger(BUFF, BUFF_AOE, |t| t.on_death = true),
            bare(BUFF_AOE, 1.0),
            trigger(CHICKENS, CHICKENS_SPAWN, |t| {
                t.on_aggro = true;
                t.cooldown = 30.0;
            }),
            chickens,
            clone,
            chicken,
            bare(KILL_30, 30.0),
            bare(REFILLER, f32::MIN),
            bare(STUN, f32::MIN),
            bare(VAMPIRISM, f32::MIN),
            bare(PRESSURE, f32::MIN),
            sign,
            stats(
                "abilities/delve/mutators/tier_player_set_incomingdamagemod_t01",
                f32::MIN,
                terror.to_vec(),
                false,
            ),
            stats(
                "abilities/delve/mutators/tier_player_sub_flasks_02",
                f32::MIN,
                vec![modifier(16, op::ADD, -2.0, "delveNoFlasks")],
                false,
            ),
        ];
        // berserkerHard's chain and a bee_taseroid's size.
        let splitter = ApplyEffects {
            effects: vec![STACKING_SCALEUP.to_owned(), STACKING_STATS.to_owned()],
            ..ApplyEffects::default()
        };
        let scaleup = GrowthScale {
            scale: [1.1, 1.1],
            share: [0.0, 0.1],
            factor: 1.0,
        };
        prefabs.extend([
            trigger(STACKING, STACKING_SPLITTER, |t| {
                t.on_ally_death = true;
                t.cooldown = 1.0;
            }),
            prefab(
                STACKING_SPLITTER,
                0x5C,
                base(f32::MIN),
                EffectDetail::Apply(splitter),
            ),
            prefab(
                STACKING_SCALEUP,
                0x2BC,
                base(f32::MIN),
                EffectDetail::Scale(scaleup),
            ),
            stats(
                STACKING_STATS,
                f32::MIN,
                vec![modifier(12, op::ADD, 0.25, "delve_berserkerStrength")],
                false,
            ),
            Prefab {
                path: BEE.to_owned(),
                kind: CREATURE,
                scale: Some(0.5),
                bounds: Some([0.5, 1.5, 0.5]),
                rigid_body: Some(RigidBody {
                    mask: 209,
                    group: 8,
                    aabb: None,
                    capsule: Some(BodyCapsule {
                        radius: 0.9,
                        height: 2.2,
                    }),
                    parts: Vec::new(),
                }),
                ..Prefab::default()
            },
        ]);
        for deco in ["02", "03"] {
            let path =
                format!("abilities/delve/mutators/tier_player_set_incomingdamagemod_t{deco}");
            prefabs.push(stats(&path, f32::MIN, terror.to_vec(), false));
        }
        for deco in ["01", "03"] {
            let path = format!("abilities/delve/mutators/tier_player_sub_flasks_{deco}");
            prefabs.push(stats(&path, f32::MIN, Vec::new(), false));
        }
        prefabs
    }

    /// A delve's world at `depth` with one player and its service entity 41.
    fn world(depth: u32) -> (Store, Registry, WorldId) {
        let mut store = Store::open_in_memory().unwrap();
        let blocks = BlockCatalog::from_palette(&palette()).unwrap();
        let classes = ClassCatalog::from_classes(&[class("knight")]).unwrap();
        let pool = |max| FuelDef {
            max,
            mode: FuelMode::Keep,
            rate: 0.0,
            flags: Vec::new(),
        };
        let content = WorldContent::new(blocks, classes)
            .with_prefabs(Prefabs::from_prefabs(prefabs()))
            .with_fuels(FuelDefs::from_defs([(2, pool(3.0)), (3, pool(99.0))]));
        let content = Arc::new(content);
        let flat = flat_hub(&content.blocks);
        let factory = move |spec: &WorldSpec<'_>| {
            flat.setup(&WorldSpec {
                kind: WorldKind::Hub,
                ..*spec
            })
        };
        let mut registry = registry(content, factory);
        let alice = account(&mut store, 1);
        let mut order = DelveOrder::private(&DelveData::builtin().world, depth, vec![alice]);
        order.forced.clear();
        let world = registry
            .open_delve(&mut store, &order, 7, (0.0, 1_000))
            .unwrap();
        registry
            .join(&mut store, world, PLAYER, PlayerSeed::new(alice))
            .unwrap();
        let instance = registry.instance_mut(world).unwrap();
        instance
            .delve
            .as_mut()
            .unwrap()
            .service_mut()
            .set_entity(EntityId(41));
        (store, registry, world)
    }

    /// The first tier at or past `from` whose plan `wants`.
    fn tier(instance: &mut Instance, from: u32, wants: impl Fn(&TierPlan) -> bool) -> TierPlan {
        (from..200)
            .filter_map(|n| plan::plan_of(instance, n))
            .find(|plan| wants(plan))
            .expect("a tier that wants it")
    }

    fn held(instance: &Instance, holder: EntityId) -> Vec<String> {
        let held = instance.sim.effects.on(holder);
        held.map(|effect| effect.prefab.clone()).collect()
    }

    fn marked(events: &[Outgoing]) -> Vec<EntityId> {
        let told = to(events, 1);
        let marks = told.into_iter().filter_map(|event| match event {
            WorldEvent::EffectMarked { holder, .. } => Some(*holder),
            _ => None,
        });
        marks.collect()
    }

    fn added_on<'a>(events: &'a [Outgoing], prefab: &str) -> Vec<(EntityId, &'a WorldEvent)> {
        let told = to(events, 1);
        let adds = told.into_iter().filter_map(|event| match event {
            WorldEvent::EffectAdded {
                holder, prefab: p, ..
            } if p == prefab => Some((*holder, event)),
            _ => None,
        });
        adds.collect()
    }

    #[test]
    fn creature_mods_fire_mark_summon() {
        let (_store, mut registry, world) = world(23);
        let t0 = Instant::now();
        let instance = registry.instance_mut(world).unwrap();
        let data = &DelveData::builtin().plan;
        let plan = plan::plan_of(instance, 0).unwrap();
        let path = Birth::path(data, &plan, 1).unwrap();
        let bear = |instance: &mut Instance, mods: &[&str], dx: f32| {
            let birth = Birth {
                mods: mods.iter().map(|&id| id.to_owned()).collect(),
                ..path.clone()
            };
            let at = [32.5 + dx, 217.0, 31.5];
            births::spawn(instance, &birth, at, 0.0, SpawnForm::Asset, t0).0
        };
        let holder = bear(instance, &["berserker"], 0.0);
        let ally = bear(instance, &["berserker"], 2.0);
        let others = [3.0, 4.0].map(|dx| bear(instance, &["placebo"], dx));
        let cursed = bear(instance, &["buffOnDeath"], 40.0);
        let summoner = bear(instance, &["spawnShadowChickens"], -25.0);
        // Born holding their mods' effects; a placebo none.
        assert_eq!(held(instance, holder), [BERSERK]);
        assert_eq!(held(instance, cursed), [BUFF]);
        assert!(held(instance, others[0]).is_empty());

        // An ally's death within 20 fires f32 on the holder and on the dead one itself, each
        // marked at its first activation.
        let t1 = t0 + Duration::from_millis(100);
        let mut out = registry
            .instance_mut(world)
            .unwrap()
            .sim
            .admin_kill(ally, PLAYER, t1);
        out.extend(registry.tick(t1 + Duration::from_millis(40)));
        let mut marks = marked(&out);
        marks.sort();
        assert_eq!(marks, [holder, ally]);
        let grown: Vec<EntityId> = added_on(&out, BERSERK_STATS)
            .iter()
            .map(|(h, _)| *h)
            .collect();
        assert!(
            grown.contains(&holder) && grown.contains(&ally),
            "{grown:?}"
        );

        // Within its 3 s cooldown another death fires nothing; past it the holder fires again,
        // unmarked.
        let t2 = t1 + Duration::from_secs(1);
        let mut out = registry
            .instance_mut(world)
            .unwrap()
            .sim
            .admin_kill(others[0], PLAYER, t2);
        out.extend(registry.tick(t2 + Duration::from_millis(40)));
        assert!(added_on(&out, BERSERK_STATS).is_empty() && marked(&out).is_empty());
        let t3 = t1 + Duration::from_secs(4);
        let mut out = registry
            .instance_mut(world)
            .unwrap()
            .sim
            .admin_kill(others[1], PLAYER, t3);
        out.extend(registry.tick(t3 + Duration::from_millis(40)));
        let fired = to(&out, 1).into_iter().any(|event| match event {
            WorldEvent::EffectAdded {
                holder: h, prefab, ..
            } => *h == holder && prefab == BERSERK_STATS,
            WorldEvent::EffectRefreshed { holder: h, .. } => *h == holder,
            _ => false,
        });
        assert!(fired && marked(&out).is_empty());

        // buffOnDeath's on its holder's own death, marked.
        let t4 = t3 + Duration::from_secs(1);
        let mut out = registry
            .instance_mut(world)
            .unwrap()
            .sim
            .admin_kill(cursed, PLAYER, t4);
        out.extend(registry.tick(t4 + Duration::from_millis(40)));
        assert_eq!(marked(&out), [cursed]);

        // An aggro fires f11, never marked: a chicken per listed prefab, a delve birth in the asset
        // form, owned by its summoner, thrown, its f14 effect on it in its frame.
        let t5 = t4 + Duration::from_secs(1);
        let instance = registry.instance_mut(world).unwrap();
        let player = instance.sim.players[&PLAYER].entity;
        instance
            .sim
            .hear_states(vec![(summoner, MobState::Chase { target: player })]);
        let out = registry.tick(t5);
        assert!(marked(&out).is_empty());
        let chickens: Vec<&crate::MobView> = to(&out, 1)
            .into_iter()
            .filter_map(|event| match event {
                WorldEvent::MobSpawned(view) if view.kind == CHICKEN => Some(&**view),
                _ => None,
            })
            .collect();
        assert_eq!(chickens.len(), 1);
        let chicken = chickens[0];
        assert_eq!(chicken.owner, Some(summoner));
        assert!(chicken.tags.iter().any(|tag| tag == "nokillcredit"));
        assert!(chicken.tags.iter().any(|tag| tag == "noloot"));
        assert!(!chicken.tags.iter().any(|tag| tag == "clone"));
        assert_eq!(
            chicken.delve.as_ref().map(|delve| delve.form),
            Some(SpawnForm::Asset)
        );
        let [vx, vy, vz] = chicken.velocity;
        let out_speed = vx.hypot(vz);
        assert!(
            (7.0..=10.5).contains(&out_speed) && (6.0..=9.0).contains(&vy),
            "{:?}",
            chicken.velocity
        );
        assert_eq!(
            added_on(&out, KILL_30).first().map(|(h, _)| *h),
            Some(chicken.entity)
        );
        // A second aggro inside its 30 s bears none.
        let instance = registry.instance_mut(world).unwrap();
        instance.sim.hear_states(vec![(summoner, MobState::GiveUp)]);
        instance
            .sim
            .hear_states(vec![(summoner, MobState::Chase { target: player })]);
        let out = registry.tick(t5 + Duration::from_secs(1));
        assert!(
            !to(&out, 1)
                .iter()
                .any(|event| matches!(event, WorldEvent::MobSpawned(_)))
        );
        // Its 0x162: a fourth within 32 blocks takes the first away.
        let instance = registry.instance_mut(world).unwrap();
        let request = SpawnRequest {
            prefab: CHICKENS_SPAWN.to_owned(),
            holder: summoner,
            caster: summoner,
            source: None,
        };
        let queue = &mut instance.sim.delve_mods.as_mut().unwrap().summons;
        queue.extend([request.clone(), request.clone(), request]);
        let out = registry.tick(t5 + Duration::from_millis(1_040));
        let removed: Vec<EntityId> = (to(&out, 1).into_iter())
            .filter_map(|event| match event {
                WorldEvent::MobRemoved { mob, .. } => Some(*mob),
                _ => None,
            })
            .collect();
        assert_eq!(removed, [chicken.entity]);

        // A clone: its holder's prefab and birth, its own tags with `clone`, the asset form.
        let instance = registry.instance_mut(world).unwrap();
        let request = SpawnRequest {
            prefab: CLONE_SPAWN.to_owned(),
            holder,
            caster: holder,
            source: None,
        };
        instance
            .sim
            .delve_mods
            .as_mut()
            .unwrap()
            .summons
            .push(request);
        let out = registry.tick(t5 + Duration::from_secs(2));
        let clone = to(&out, 1).into_iter().find_map(|event| match event {
            WorldEvent::MobSpawned(view) if view.entity != holder => Some(view),
            _ => None,
        });
        let clone = clone.unwrap();
        assert_eq!(
            (clone.kind.as_str(), clone.owner),
            (path.prefab.as_str(), Some(holder))
        );
        assert!(clone.tags.iter().any(|tag| tag == "clone"));
        assert!(!clone.tags.iter().any(|tag| tag == "berserker"));
        let instance = registry.instance_mut(world).unwrap();
        assert!(held(instance, clone.entity).is_empty());
    }

    /// berserkerHard's growth, a bee_taseroid's numbers. Its add frame rewrites the capsule's
    /// height alone, h + 1, after the adds and the mod. The next frame grows it *
    /// 1.1 at once. A later stack's add restates its box alone, and its next frame grows it *
    /// 1.1 again.
    #[test]
    fn berserker_growth_frames() {
        let (_store, mut registry, world) = world(114);
        let t0 = Instant::now();
        let instance = registry.instance_mut(world).unwrap();
        let data = &DelveData::builtin().plan;
        let plan = plan::plan_of(instance, 0).unwrap();
        let path = Birth::path(data, &plan, 1).unwrap();
        let bear = |instance: &mut Instance, mods: &[&str], dx: f32| {
            let birth = Birth {
                prefab: BEE.to_owned(),
                mods: mods.iter().map(|&id| id.to_owned()).collect(),
                ..path.clone()
            };
            let at = [32.5 + dx, 217.0, 31.5];
            births::spawn(instance, &birth, at, 0.0, SpawnForm::Asset, t0).0
        };
        let holder = bear(instance, &["berserkerHard"], 0.0);
        let allies = [2.0, 3.0].map(|dx| bear(instance, &["placebo"], dx));
        // What the holder's frames tell of its size: (scale, radius, height, bounds).
        type Size = (Option<f32>, Option<f32>, Option<f32>, Option<[f32; 3]>);
        let sizes = |events: &[Outgoing]| -> (Vec<Size>, Vec<Size>) {
            let (mut reshaped, mut scaled) = (Vec::new(), Vec::new());
            for event in to(events, 1) {
                match event {
                    WorldEvent::Reshaped {
                        entity,
                        scale,
                        radius,
                        height,
                        bounds,
                    } if *entity == holder => reshaped.push((*scale, *radius, *height, *bounds)),
                    WorldEvent::Scaled {
                        entity,
                        scale,
                        capsule,
                        bounds,
                    } if *entity == holder => scaled.push((
                        Some(*scale),
                        capsule.map(|c| c[0]),
                        capsule.map(|c| c[1]),
                        *bounds,
                    )),
                    _ => {}
                }
            }
            (reshaped, scaled)
        };
        let near = |a: &[Size], b: &[Size]| {
            let one = |a: Option<f32>, b: Option<f32>| match (a, b) {
                (Some(a), Some(b)) => (a - b).abs() < 1e-5,
                (a, b) => a.is_none() && b.is_none(),
            };
            let sides = |a: Option<[f32; 3]>, b: Option<[f32; 3]>| {
                (0..3).all(|k| one(a.map(|a| a[k]), b.map(|b| b[k])))
            };
            a.len() == b.len()
                && a.iter().zip(b).all(|(a, b)| {
                    one(a.0, b.0) && one(a.1, b.1) && one(a.2, b.2) && sides(a.3, b.3)
                })
        };
        let kill = |registry: &mut Registry, ally: EntityId, at: Instant| {
            let instance = registry.instance_mut(world).unwrap();
            let mut out = instance.sim.admin_kill(ally, PLAYER, at);
            out.extend(registry.tick(at + Duration::from_millis(40)));
            out
        };

        // The first stack's add frame: the scaleup's and the stats' adds and the mod, then the
        // capsule's height 2.2 + 1 alone.
        let t1 = t0 + Duration::from_millis(100);
        let added = kill(&mut registry, allies[0], t1);
        let (reshaped, scaled) = sizes(&added);
        assert!(scaled.is_empty(), "{scaled:?}");
        assert!(
            near(&reshaped, &[(None, None, Some(3.2), None)]),
            "{reshaped:?}"
        );
        let told = to(&added, 1);
        let at = |wants: &dyn Fn(&WorldEvent) -> bool| told.iter().position(|e| wants(e));
        let stats_added = at(&|e| {
            matches!(e, WorldEvent::EffectAdded { holder: h, prefab, .. }
                if *h == holder && prefab == STACKING_STATS)
        });
        let modded =
            at(&|e| matches!(e, WorldEvent::MobSheetChanged { mob, .. } if *mob == holder));
        let rewrote =
            at(&|e| matches!(e, WorldEvent::Reshaped { entity, .. } if *entity == holder));
        assert!(
            matches!((stats_added, modded, rewrote), (Some(a), Some(b), Some(c)) if a < b && b < c),
            "{told:?}"
        );
        // The next frame: * 1.1, its capsule rebuilt, (h + 1) * F.
        let grown = registry.tick(t1 + Duration::from_millis(80));
        let (reshaped, scaled) = sizes(&grown);
        assert!(reshaped.is_empty());
        let first = (Some(0.55), Some(0.99), Some(3.52), Some([0.55, 1.65, 0.55]));
        assert!(near(&scaled, &[first]), "{scaled:?}");

        // A later stack, past its 1 s cooldown: its add restates the box alone, its next frame
        // grows it * 1.1 again.
        let t2 = t1 + Duration::from_millis(1_500);
        let (reshaped, scaled) = sizes(&kill(&mut registry, allies[1], t2));
        assert!(scaled.is_empty(), "{scaled:?}");
        assert!(
            near(&reshaped, &[(None, None, None, first.3)]),
            "{reshaped:?}"
        );
        let (_, scaled) = sizes(&registry.tick(t2 + Duration::from_millis(80)));
        let second = (
            Some(0.605),
            Some(1.089),
            Some(3.872),
            Some([0.605, 1.815, 0.605]),
        );
        assert!(near(&scaled, &[second]), "{scaled:?}");
    }

    #[test]
    fn path_lair_mods_and_deltaliths() {
        let (_store, mut registry, world) = world(23);
        let now = Instant::now();
        let instance = registry.instance_mut(world).unwrap();
        let data = &DelveData::builtin().plan;
        let content = Arc::clone(instance.content());

        // Vulnerable I-III set the boss's stat 11; no lair mod keeps it 1.
        let plan = plan::plan_of(instance, 0).unwrap();
        for (tag, value) in [
            (None, 1.0),
            (Some("dlv_lair_incdmg_up_15"), 1.15),
            (Some("dlv_lair_incdmg_up_30"), 1.30),
            (Some("dlv_lair_incdmg_up_45"), 1.45),
        ] {
            let birth = Birth {
                lair_tag: tag.map(str::to_owned),
                ..Birth::boss(data, &plan)
            };
            let numbers = births::numbers(data, &content.data, None, &birth);
            assert_eq!(
                numbers.sheet.get(&crate::combat::INCOMING_DAMAGE),
                Some(&value)
            );
        }

        // A Water-Cursed tier's path mobs carry its tag and hold its death trigger.
        let birth = Birth {
            path_tag: Some("flaskRefiller".to_owned()),
            mods: Vec::new(),
            ..Birth::path(data, &plan, 1).unwrap()
        };
        let (mob, told) = births::spawn(
            instance,
            &birth,
            [32.5, 217.0, 31.5],
            0.0,
            SpawnForm::Asset,
            now,
        );
        assert_eq!(held(instance, mob), [REFILLER]);
        let tags = told.iter().find_map(|out| match &out.event {
            WorldEvent::MobSpawned(view) => Some(view.tags.clone()),
            _ => None,
        });
        assert!(tags.unwrap().contains(&"flaskRefiller".to_owned()));

        // Trigger Finger's boss holds its periodic stun.
        let finger = tier(instance, 1, |plan| {
            plan.lair_mod.as_deref() == Some("stopDpsStun")
        });
        let (boss, _) = births::spawn(
            instance,
            &Birth::boss(data, &finger),
            [40.5, 217.0, 31.5],
            0.0,
            SpawnForm::Asset,
            now,
        );
        assert!(held(instance, boss).contains(&STUN.to_owned()));

        // Entry signs: one per creature type and mod pair, a shared mod again; then mutator,
        // loot tag and path mod. Past the places, pairs along their wall.
        let mut entry = plan.clone();
        let mut kind = entry.types[0].clone();
        kind.mods = vec![
            "berserker".to_owned(),
            "buffOnDeath".to_owned(),
            "placebo".to_owned(),
        ];
        let mut other = kind.clone();
        other.mods = vec!["berserker".to_owned()];
        entry.types = vec![kind, other];
        entry.mutator = Some(("vampirism".to_owned(), "vampirism".to_owned()));
        entry.vault = true;
        entry.path_mod = Some("FlaskRefiller".to_owned());
        let (creatures, others) = entry_decos(&entry);
        assert_eq!(creatures, ["berserker", "buffondeath", "berserker"]);
        assert_eq!(others, ["vampirism", "lootlevel", "flaskrefiller"]);
        let slots = [
            ([1.0, 0.0, 0.0], ALONG_X),
            ([5.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        ];
        assert_eq!(
            places(&slots, 3),
            [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [5.0, 0.0, 0.0]]
        );
        assert_eq!(
            places(&slots, 4)[2..],
            [[5.0, 0.0, -1.0], [5.0, 0.0, 1.0]],
            "a pair along its wall"
        );

        // Lair signs: mutator, loot tag, lair mod, the boss's mods but the placebo; past four the
        // boss's second goes.
        let mut lair = entry.clone();
        lair.lair_mod = Some("increaseIncDmg_15".to_owned());
        lair.boss_mods = vec![
            "agile".to_owned(),
            "placebo".to_owned(),
            "berserker".to_owned(),
        ];
        assert_eq!(
            lair_decos(&lair, 4),
            [
                "vampirism",
                "lootlevel",
                "deltalith_bossIncreaseDamage_15",
                "agile"
            ]
        );
        lair.boss_mods.truncate(1);
        lair.vault = false;
        assert_eq!(
            lair_decos(&lair, 4),
            ["vampirism", "deltalith_bossIncreaseDamage_15", "agile"]
        );

        // The start room's signs stand at its places, in their prefab's form.
        let _ = entry_signs(instance, 0, None, now);
        let signs: Vec<EntityId> = (instance.devices())
            .filter(|(_, device)| device.kind == DeviceKind::Deltalith)
            .map(|(id, _)| id)
            .collect();
        let (creatures, others) = entry_decos(&plan::plan_of(instance, 0).unwrap());
        assert_eq!(signs.len(), (creatures.len() + others.len()).min(10));
        let rule = &data_rows().deltaliths;
        let firsts: Vec<[f32; 3]> = (rule.entry_creature.iter().chain(&rule.entry_other))
            .map(|&[x, y, z]| [x as f32 + 0.5, (y + 192) as f32, z as f32 + 0.5])
            .collect();
        for &id in &signs {
            let at = instance.sim.ents.place[&id].at;
            assert!(
                firsts
                    .iter()
                    .any(|f| (f[0] - at[0]).abs() <= 1.0 && f[1..] == at[1..]),
                "{at:?}"
            );
        }
        let id = instance.sim.ids.next();
        let device = DelveDevice::new(DeviceKind::Deltalith, SIGN, 0).facing(180.0);
        instance.spawn_device(id, device, [43.5, 219.0, 24.5], None);
        assert_eq!(
            view_parts(instance, id),
            [
                ModsPart::Transform {
                    at: [43.5, 219.0, 24.5],
                    scale: Some(0.5),
                    yaw: 180.0
                },
                ModsPart::Interactable,
                ModsPart::Model {
                    blueprint: "2020/delves/deltaliths/orange_number_06.blueprint".to_owned(),
                    scale: 0.166_666,
                },
                ModsPart::Sign {
                    titles: vec!["$title".to_owned()],
                    contents: vec!["$content".to_owned()]
                },
                ModsPart::Particle {
                    path: "Particles/axes.pkfx".to_owned(),
                    scale: 1.0
                },
            ]
            .map(Part::Mods)
        );

        // The lair's signs go in the full form, as every deltalith's send does.
        let out = lair_signs(instance, 0, None, [40.0, 219.0, 24.0], now);
        let forms: Vec<SpawnForm> = (out.iter())
            .filter_map(|out| match &out.event {
                WorldEvent::Delve(super::super::events::DelveEvent::Spawn { record, .. }) => {
                    Some(record.form)
                }
                _ => None,
            })
            .collect();
        let full = |form: &SpawnForm| matches!(form, SpawnForm::Full { .. });
        assert!(!forms.is_empty() && forms.iter().all(full), "{forms:?}");
    }

    fn data_rows() -> &'static ModsData {
        data()
    }

    #[test]
    fn mutators_flask_and_pressure_as_observed() {
        let (_store, mut registry, world) = world(159);
        let now = Instant::now();
        let instance = registry.instance_mut(world).unwrap();
        let player = instance.sim.players[&PLAYER].entity;
        let stat = |instance: &Instance, stat| instance.sim.players[&PLAYER].stats.value(stat);

        // Vampirism: its effect in 0x102 f1, its source the service entity 41.
        let vampire = tier(instance, 0, |plan| {
            plan.mutator.as_ref().is_some_and(|m| m.1 == "vampirism")
        });
        let out = mutator_on(instance, vampire.n, now);
        let added = added_on(&out, VAMPIRISM);
        let [(holder, event)] = added.as_slice() else {
            panic!("one add: {added:?}");
        };
        assert_eq!(*holder, player);
        assert!(matches!(
            event,
            WorldEvent::EffectAdded {
                source: Some(41),
                map: EffectMap::F1,
                ..
            }
        ));
        let out = boss_died(instance, vampire.n, now);
        assert!(to(&out, 1).iter().any(
            |event| matches!(event, WorldEvent::EffectRemoved { holder, .. } if *holder == player)
        ));

        // Terror: its Set alone on the own sheet, the Nullify never held (which would drop it).
        let base = stat(instance, 11);
        let terror = tier(instance, 0, |plan| {
            plan.mutator.as_ref().is_some_and(|m| m.0 == "terror")
        });
        let out = mutator_on(instance, terror.n, now);
        assert_eq!(stat(instance, 11), 1.55);
        assert!(
            to(&out, 1)
                .iter()
                .any(|event| matches!(event, WorldEvent::EffectStatsChanged { .. }))
        );
        assert!(
            added_on(
                &out,
                "abilities/delve/mutators/tier_player_set_incomingdamagemod_t01"
            )
            .is_empty()
        );
        let _ = boss_died(instance, terror.n, now);
        assert_eq!(stat(instance, 11), base);

        // The flask: floor(stat 16) at the entry, sent only on a change.
        let id = instance.sim.ids.next();
        let mut sink = Vec::new();
        instance.sim.put_mods(
            id,
            player,
            id,
            &[modifier(16, op::ADD, 20.0, "flasks")],
            false,
            &mut sink,
        );
        let fuel = |events: &[Outgoing]| -> Vec<(u32, f32, f32)> {
            let told = to(events, 1);
            let changes = told.into_iter().filter_map(|event| match event {
                WorldEvent::FuelChanged {
                    entity,
                    kind,
                    old,
                    new,
                    ..
                } if *entity == player => Some((*kind, *old, *new)),
                _ => None,
            });
            changes.collect()
        };
        let full = stat(instance, 16).floor();
        assert_eq!(
            fuel(&refill(instance, PLAYER, false, now)),
            [(3, 0.0, full)]
        );
        assert!(fuel(&refill(instance, PLAYER, false, now)).is_empty());
        // Thirsty II lowers it at the tier's start, after its mutator.
        let thirsty = tier(instance, 1, |plan| {
            plan.mutator.as_ref().is_some_and(|m| m.1 == "flasks_n02")
        });
        let out = tier_started(instance, thirsty.n, now);
        assert_eq!(fuel(&out), [(3, full, full - 2.0)]);
        // A boss's birth clears pool 2 first.
        let _ = instance.sim.set_fuel(player, 2, 2.0, now);
        assert_eq!(fuel(&boss_born(instance, now)), [(2, 2.0, 0.0)]);
        // Tier 0's mutator waits a frame.
        let _ = tier_started(instance, 0, now);
        let later = instance.delve.as_ref().unwrap().later().next_at();
        assert_eq!(later, Some(now + Duration::from_millis(40)));

        // Under Pressure: none at 159, on at 160 with the sheets' depth, once; off at the leave.
        assert!(pressure(instance, PLAYER, 0, now).is_empty());
        let out = pressure(instance, PLAYER, 1, now);
        assert_eq!(added_on(&out, PRESSURE).len(), 1);
        assert!(pressure(instance, PLAYER, 1, now).is_empty());
        assert_eq!(registry.stats(PLAYER).unwrap().depth(), Some(160));
        let instance = registry.instance_mut(world).unwrap();
        let out = left(instance, PLAYER, now);
        assert!(to(&out, 1).iter().any(
            |event| matches!(event, WorldEvent::EffectRemoved { holder, .. } if *holder == player)
        ));
    }

    /// A player back from a death holds the tier's mutator and Under Pressure again.
    #[test]
    fn delve_effects_return_after_death() {
        let (_store, mut registry, world) = world(160);
        let mut now = Instant::now();
        let instance = registry.instance_mut(world).unwrap();
        let player = instance.sim.players[&PLAYER].entity;
        let vampire = tier(instance, 0, |plan| {
            plan.mutator.as_ref().is_some_and(|m| m.1 == "vampirism")
        });
        let _ = mutator_on(instance, vampire.n, now);
        let _ = pressure(instance, PLAYER, 0, now);
        let ours = |instance: &Instance| {
            let mut held = held(instance, player);
            held.retain(|path| path == VAMPIRISM || path == PRESSURE);
            held.sort();
            held
        };
        assert_eq!(ours(instance), [PRESSURE, VAMPIRISM]);
        let _ = instance.sim.fall_out(PLAYER, now);
        now += Duration::from_millis(40);
        let _ = registry.tick(now);
        assert!(ours(registry.instance(world).unwrap()).is_empty());
        for _ in 0..200 {
            now += Duration::from_millis(40);
            let _ = registry.tick(now);
        }
        let instance = registry.instance_mut(world).unwrap();
        assert!(instance.sim.players[&PLAYER].death.is_none(), "not back");
        assert_eq!(ours(instance), [PRESSURE, VAMPIRISM]);
        // Held as before: they come off with the boss and at the leave.
        let _ = boss_died(instance, vampire.n, now);
        assert_eq!(ours(instance), [PRESSURE]);
        let _ = left(instance, PLAYER, now);
        assert!(ours(instance).is_empty());
    }
}
