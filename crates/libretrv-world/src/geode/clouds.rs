//! Clouds, temporary blocks and milk in a cave (G6, plan §2).
//!
//! - **Clouds.** A turret shot's impact (the engine's 0x146, on a hit alone) bears a cloud of the
//!   file's `cloud.prefabs`; in a cave the engine holds back its effects at spawn
//!   (`EffectStore::held_births`, set at the cave's first tick) and this file runs them: from its
//!   birth, every `tick_ms` while it lives (its 0x142), on everything its pulse's sphere (its
//!   0x140) meets: an explorer takes the damage effect's flat health (`explorer::gas_damage`, kind
//!   `hit_kind`) and its f19 of N-Charge (`ncharge::nc_change`), and holds the effect for
//!   `shown_ms` (none while it dodges, an immunity held, as a blast's: INFERRED); a blastflower takes the flat health as an effect's hit and the f19 of its energy;
//!   any other creature the f19 of its energy, never below `energy_floor`, never lethal.
//! - **Temporary blocks.** The converters' cells go back as `crate::converters` says; in a world
//!   type `restores.world_types` names, the converters put their cells in (y, x, z) order and
//!   a column sent while a cell is to go back lists it in its blob's scheduled list.
//! - **Milk.** A player in milk holds `milk_effect_player` (data/liquids.yaml's contact, the
//!   engine's 0x25E: +5 N-Charge a pulse); a flower gains health a pulse ([`super::flowers`]).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{EffectDetail, Prefab};

use crate::ability_entities::distance;
use crate::effects::EffectMap;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::Instance;
use crate::motion::PLAYER_BOUNDS;

use super::flowers::{HazardEvent, data};

/// hazards.yaml `cloud` (each value's mark is the file's).
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloudData {
    /// The cloud prefabs whose effects at spawn the cave runs.
    pub prefabs: Vec<String>,
    /// The pulse's damage effect.
    pub damage: String,
    /// The pulse's period.
    pub tick_ms: u64,
    /// How long a player holds the damage effect.
    pub shown_ms: u64,
    /// The hit's kind on a player.
    pub hit_kind: i64,
    /// The least energy a creature goes down to.
    pub energy_floor: i32,
}

/// hazards.yaml `restores`.
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestoreData {
    /// The world types whose converters put their cells in (y, x, z) order and whose columns
    /// list their pending restores.
    pub world_types: Vec<i64>,
}

/// Whether the converters of a world of type `world_type` order their cells and its columns list
/// their restores (module docs).
#[must_use]
pub fn restores_listed(world_type: i64) -> bool {
    data().restores.world_types.contains(&world_type)
}

/// A cave's live clouds, the effects shown on players and the creatures' energy.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Clouds {
    live: BTreeMap<EntityId, Cloud>,
    /// Each shown damage effect: when it goes, its holder and its id.
    shown: Vec<(Instant, EntityId, EntityId)>,
    /// The energy of each creature a cloud took from.
    energy: BTreeMap<EntityId, i32>,
}

/// A live cloud.
#[derive(Debug, Clone, PartialEq)]
struct Cloud {
    at: [f32; 3],
    radius: f32,
    next: Instant,
}

/// The radius of the pulse a cloud's prefab holds at its spawn (FACT its 0x140's 0x108).
fn radius_of(prefab: Option<&Prefab>) -> f32 {
    let inline = prefab
        .and_then(|p| p.at_spawn.as_ref())
        .map(|at| at.inline.iter());
    let pulse = inline.into_iter().flatten().find_map(|inline| {
        match &inline.prefab.as_deref()?.effect.as_ref()?.detail {
            EffectDetail::Pulse(pulse) => pulse.shape.as_ref().map(|shape| shape.extent()),
            _ => None,
        }
    });
    pulse.unwrap_or(0.0)
}

/// The damage effect's flat health and energy (FACT its 0x138's start hit, f32 and f19).
fn damage_of(prefab: Option<&Prefab>) -> Option<(u64, f64, i64)> {
    let effect = prefab?.effect.as_ref()?;
    let EffectDetail::Damage(dot) = &effect.detail else {
        return None;
    };
    let hit = &dot.start.hit;
    Some((effect.component, hit.flat as f64, hit.energy))
}

/// The cave's prefabs whose effects at spawn it runs itself (`EffectStore::held_births`): the
/// clouds' and the blastflowers' (whose death trigger's explosion [`super::flowers`] makes).
pub(crate) fn hold_births(instance: &mut Instance) {
    if instance.geode.is_none() || !instance.sim.effects.held_births.is_empty() {
        return;
    }
    let data = data();
    let flowers = data.flower.explosions.keys().cloned();
    let held = data.cloud.prefabs.iter().cloned().chain(flowers).collect();
    instance.sim.effects.held_births = held;
}

/// The clouds' clock at `now` (module docs).
pub fn tick(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    if instance.geode.is_none() {
        return Vec::new();
    }
    let data = &data().cloud;
    hold_births(instance);
    let content = Arc::clone(instance.content());
    // All but G10b's totems, which stay for it (`super::reveal`).
    let totem = super::reveal::totem_path(instance);
    let ents = &instance.sim.ents;
    let own = |id: &EntityId| {
        let prefab = ents.spawned.get(id).map(|s| s.prefab.as_str());
        prefab.is_none_or(|prefab| totem.as_deref() != Some(prefab))
    };
    let (born, rest): (Vec<EntityId>, Vec<EntityId>) =
        (instance.sim.effects.born_held.iter()).partition(|id| own(id));
    instance.sim.effects.born_held = rest;
    let mut found = Vec::new();
    for entity in born {
        let Some(at) = instance.sim.at(entity, now) else {
            continue;
        };
        let prefab = instance
            .sim
            .ents
            .spawned
            .get(&entity)
            .map(|s| s.prefab.clone());
        let radius = radius_of(prefab.and_then(|p| content.prefabs.get(&p)));
        found.push((
            entity,
            Cloud {
                at,
                radius,
                next: now,
            },
        ));
    }
    let mut events = Vec::new();
    let step = Duration::from_millis(data.tick_ms);
    let Some(cave) = instance.geode.as_mut() else {
        return events;
    };
    let clouds = &mut cave.turrets.clouds;
    clouds.live.extend(found);
    let gone: Vec<(EntityId, EntityId)> = (clouds.shown.iter())
        .filter(|(at, ..)| *at <= now)
        .map(|&(_, holder, effect)| (holder, effect))
        .collect();
    clouds.shown.retain(|(at, ..)| *at > now);
    let live: Vec<(EntityId, Cloud)> = clouds.live.iter().map(|(&id, c)| (id, c.clone())).collect();
    for (holder, effect) in gone {
        let removed = WorldEvent::EffectRemoved {
            holder,
            effect,
            map: EffectMap::F0,
        };
        events.extend(instance.to_all(&removed));
    }
    for (id, mut cloud) in live {
        if !instance.sim.live(id) {
            if let Some(cave) = instance.geode.as_mut() {
                cave.turrets.clouds.live.remove(&id);
            }
            continue;
        }
        while cloud.next <= now && !step.is_zero() {
            events.extend(pulse(instance, &cloud, now));
            cloud.next += step;
        }
        if let Some(cave) = instance.geode.as_mut() {
            cave.turrets.clouds.live.insert(id, cloud);
        }
    }
    events
}

/// One pulse of `cloud` at `now` on everything inside it (module docs).
fn pulse(instance: &mut Instance, cloud: &Cloud, now: Instant) -> Vec<Outgoing> {
    let data = &data().cloud;
    let content = Arc::clone(instance.content());
    let Some((component, flat, energy)) = damage_of(content.prefabs.get(&data.damage)) else {
        return Vec::new();
    };
    let inside = |feet: [f32; 3], height: f32| {
        let half = PLAYER_BOUNDS[0] / 2.0;
        let low = [feet[0] - half, feet[1], feet[2] - half];
        let high = [feet[0] + half, feet[1] + height, feet[2] + half];
        let nearest: [f32; 3] = std::array::from_fn(|k| cloud.at[k].clamp(low[k], high[k]));
        distance(nearest, cloud.at) <= cloud.radius
    };
    let players: Vec<(SessionId, EntityId)> = (instance.sim.players.iter())
        .filter(|(_, p)| p.death.is_none() && p.explorer.is_some())
        .filter(|(_, p)| !instance.sim.immune(p.entity, now))
        .filter(|(_, p)| inside(p.position.to_array(), PLAYER_BOUNDS[1]))
        .map(|(&session, p)| (session, p.entity))
        .collect();
    let flowers: Vec<EntityId> = instance.sim.ents.flower_fuse.keys().copied().collect();
    let creatures: Vec<(EntityId, bool)> = (instance.sim.ents.brain.iter())
        .filter(|(_, mind)| !mind.ai.dead())
        .filter(|(_, mind)| inside(mind.ai.position(now), 1.0))
        .map(|(&id, _)| (id, flowers.contains(&id)))
        .collect();
    let mut events = Vec::new();
    for (session, entity) in players {
        events.extend(super::explorer::gas_damage(
            instance,
            session,
            flat,
            data.hit_kind,
            now,
        ));
        events.extend(super::ncharge::nc_change(
            instance,
            session,
            -(energy as f64),
            now,
        ));
        let effect = instance.sim.ids.next();
        let added = WorldEvent::EffectAdded {
            holder: entity,
            effect,
            map: EffectMap::F0,
            prefab: data.damage.clone(),
            component,
            source: None,
            caster: EntityId(0),
            team: 0,
            start: now,
            transient: true,
            next_tick: None,
            from: entity,
        };
        events.extend(instance.to_all(&added));
        let at = now + Duration::from_millis(data.shown_ms);
        if let Some(cave) = instance.geode.as_mut() {
            cave.turrets.clouds.shown.push((at, entity, effect));
        }
    }
    for (creature, flower) in creatures {
        if flower {
            events.extend(super::flowers::hurt(instance, creature, flat, now).0);
        }
        events.extend(lose_energy(instance, creature, energy, flower));
    }
    events
}

/// `amount` of `creature`'s energy gone to a cloud, down to the floor: its `SetCombatEnergyLocal`
/// when it changed.
fn lose_energy(
    instance: &mut Instance,
    creature: EntityId,
    amount: i64,
    flower: bool,
) -> Vec<Outgoing> {
    let floor = data().cloud.energy_floor;
    let held = if flower {
        instance
            .sim
            .ents
            .flower_fuse
            .get(&creature)
            .map(|fuse| fuse.energy)
    } else {
        let cave = instance.geode.as_ref();
        Some(
            cave.and_then(|cave| cave.turrets.clouds.energy.get(&creature).copied())
                .unwrap_or(0),
        )
    };
    let Some(held) = held else {
        return Vec::new();
    };
    let left = (i64::from(held) - amount).max(i64::from(floor));
    let left = i32::try_from(left).unwrap_or(floor);
    if left == held {
        return Vec::new();
    }
    if flower {
        if let Some(fuse) = instance.sim.ents.flower_fuse.get_mut(&creature) {
            fuse.energy = left;
        }
    } else if let Some(cave) = instance.geode.as_mut() {
        cave.turrets.clouds.energy.insert(creature, left);
    }
    instance.to_all(&WorldEvent::Hazard(HazardEvent::Energy {
        entity: creature,
        energy: left,
    }))
}

/// Puts `cells` in the cave `world` as its server's own change (transient, as a hazard's), every
/// player present told: the tests' ground, a creature's put.
pub fn put_cells(
    registry: &mut crate::Registry,
    world: libretrv_store::WorldId,
    cells: &[([i32; 3], libretrv_content::kiwi::Cell)],
) -> Vec<Outgoing> {
    let Some(instance) = registry.instance_mut(world).filter(|i| i.geode.is_some()) else {
        return Vec::new();
    };
    let mut changes = Vec::new();
    for &(at, cell) in cells {
        let pos = crate::geom::BlockPos::new(at[0], at[1], at[2]);
        instance.transient.set(pos, cell);
        let block = instance.block_at(pos);
        changes.push(crate::events::BlockChange { pos, block });
    }
    instance.tell_changes(changes, None)
}
