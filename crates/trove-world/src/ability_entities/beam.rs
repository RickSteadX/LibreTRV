//! What a spawn throws and what hits about it: on the install's data, a third swing's cyclone and
//! a flame turret's flame.
//!
//! A spawn with a velocity and neither a flight nor a blast falls under its 0x2E f3 in closed form
//! from where it was born, as the client flies it from the same two values, and rests at the first
//! block it enters (ours; the wire tells no landing).
//!
//! A 0x244 pulses at the entity's place, falling or not, at its first tick (FACT `FUN_140611760`
//! sets its last pulse a period back) and then at each tick a period on from its last pulse, so
//! the ticks add drift (FACT `FUN_1406110b0`; OBSERVED 15 hits +0.04, +0.57 and +1.09 s after their
//! spawns, on a 0.5 s period). Each pulse lands its hit on every hostile in its shape as its age
//! scales it ([`trove_content::tables::Beam::shape_at`]), again and again, with no once-only set,
//! then wears each block of that shape by its f31 (FACT `FUN_140610a90`, `FUN_140584240`,
//! `FUN_140765c00`), a mob's chain's as the mob's use does, and none once its caster is gone.
//!
//! A 0x158 pulses first its f3 after its entity's birth, then at each tick a period on from its
//! last pulse (FACT `FUN_1406e5140`, `FUN_1406e4fd0`; the store of the last is the 0x244's, as no
//! prefab holds both). Each pulse applies its effect to every hostile in its shape at the entity's
//! place, as often as it pulses: no once-only set, and one by no one refreshes no copy (FACT
//! `FUN_1406e4ec0`, `FUN_1406e4e10`), so a player standing in a trap's flame takes a burn at each
//! (INFERRED: the server's own add keeps each). A pulse takes only the bodies whose group its
//! mask holds, the one its spawner set (a trap's 0xB, which a player's group meets and a mob's
//! does not), else `AREA_MASK` (FACT `FUN_1406e4cb0`); its own group, +0x378, is unread, and
//! meets a player's (OBSERVED: flames burn players).

use std::sync::Arc;
use std::time::{Duration, Instant};

use trove_content::tables::{DamageParameters, MeleeShape, Prefab};

use super::{EntitySpawn, Target, cells, finder, root_of, sweep};
use crate::effects::NO_CASTER;
use crate::events::{EntityId, Outgoing};
use crate::instance::Sim;
use crate::motion::Blocks;

/// A 0x158's collision mask, +0x37C, until its spawner sets one (FACT, exe 103-457: a trap writes
/// 0xB over it).
const AREA_MASK: i64 = 0x40E;

/// A thrown entity's fall (module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Fall {
    from: [f32; 3],
    velocity: [f32; 3],
    gravity: f32,
}

impl Fall {
    /// The fall of `spawn` of `prefab`, under its 0x2E f3, or none without a transform (ours, as a
    /// flight's).
    pub(crate) fn new(prefab: &Prefab, spawn: &EntitySpawn) -> Self {
        Self {
            from: spawn.position,
            velocity: spawn.velocity,
            gravity: prefab.gravity.filter(|g| g.is_finite()).unwrap_or(0.0),
        }
    }

    /// Where it is `t` seconds after its birth, in the air.
    fn at(&self, t: f32) -> [f32; 3] {
        let [x, y, z] = self.from;
        let [vx, vy, vz] = self.velocity;
        [
            x + vx * t,
            y + vy * t + 0.5 * self.gravity * t * t,
            z + vz * t,
        ]
    }
}

impl Sim {
    /// The entity `id`'s fall as far as `now`, over `blocks` (module docs); nothing once it rests.
    pub(super) fn fall(&mut self, blocks: &Blocks, id: EntityId, now: Instant) {
        let ents = &mut self.ents;
        let (Some(fall), Some(spawned), Some(place)) = (
            ents.fall.get(&id),
            ents.spawned.get(&id),
            ents.place.get_mut(&id),
        ) else {
            return;
        };
        let t = now.saturating_duration_since(spawned.born).as_secs_f32();
        let next = fall.at(t);
        match sweep::first_block(place.at, next, blocks) {
            Some((rest, _)) => {
                place.at = rest;
                ents.fall.remove(&id);
            }
            None => place.at = next,
        }
    }

    /// The entity `id`'s 0x244 at `now`, over `blocks` (module docs): what a pulse due tells.
    pub(super) fn beam(&mut self, blocks: &Blocks, id: EntityId, now: Instant) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let ents = &self.ents;
        let (Some(spawned), Some(&caster)) = (ents.spawned.get(&id), ents.owner.get(&id)) else {
            return Vec::new();
        };
        let Some(beam) = content
            .prefabs
            .get(&spawned.prefab)
            .and_then(|prefab| prefab.beam.as_ref())
        else {
            return Vec::new();
        };
        let since = |at: Instant| now.saturating_duration_since(at).as_secs_f32();
        if ents
            .pulsed
            .get(&id)
            .is_some_and(|&last| since(last) < beam.period)
        {
            return Vec::new();
        }
        let Some(shape) = beam.shape_at(since(spawned.born)) else {
            return Vec::new();
        };
        self.ents.pulsed.insert(id, now);
        let targets = finder::hostile_in(self, id, None, shape, now);
        let mut events =
            self.hit_targets(blocks, (id, caster, None), (&targets, &beam.hit), now, 0);
        events.extend(self.beam_blocks(blocks, (id, caster), shape, &beam.hit, now));
        events
    }

    /// The blocks a pulse of the entity `id` of `caster` wears at `now` with `hit` in `shape`
    /// about its place (module docs): each cell of [`cells::shape_cells`] one hit of its f31.
    fn beam_blocks(
        &mut self,
        blocks: &Blocks,
        (id, caster): (EntityId, EntityId),
        shape: MeleeShape,
        hit: &DamageParameters,
        now: Instant,
    ) -> Vec<Outgoing> {
        let attack = hit.hit.block_attack().filter(|attack| attack.damage > 0);
        let (Some(attack), Some(at)) = (attack, self.at(id, now)) else {
            return Vec::new();
        };
        let root = root_of(&self.ents, caster);
        let mob = self.ents.spawned.get(&id).is_some_and(|s| s.mob)
            && self.ents.brain.contains_key(&root);
        let mut events = Vec::new();
        for pos in cells::shape_cells(shape, at, self.yaw(id).unwrap_or(0.0)) {
            events.extend(if mob {
                self.wear_by(blocks, (root, None), pos, (attack, attack.damage), now)
            } else {
                self.wear_cell(blocks, root, pos, attack, now)
            });
        }
        events
    }

    /// The entity `id`'s 0x158 at `now`, over `blocks` (module docs): what a pulse due tells.
    pub(super) fn area(&mut self, blocks: &Blocks, id: EntityId, now: Instant) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let ents = &self.ents;
        let (Some(spawned), Some(&caster)) = (ents.spawned.get(&id), ents.owner.get(&id)) else {
            return Vec::new();
        };
        let Some(area) = content
            .prefabs
            .get(&spawned.prefab)
            .and_then(|prefab| prefab.area_effect.as_ref())
        else {
            return Vec::new();
        };
        let after = |from: Instant, seconds: f32| {
            let wait = Duration::try_from_secs_f32(seconds.max(0.0)).ok();
            wait.and_then(|wait| from.checked_add(wait))
        };
        let due = match ents.pulsed.get(&id) {
            Some(&last) => after(last, area.period),
            None => after(spawned.born, area.delay),
        };
        let (Some(shape), true) = (area.shape, due.is_some_and(|due| due <= now)) else {
            return Vec::new();
        };
        let mask = spawned.mask.unwrap_or(AREA_MASK);
        self.ents.pulsed.insert(id, now);
        let by = area
            .by_holder
            .then_some(if caster == NO_CASTER { id } else { caster });
        let met =
            |target: &Target| (target.body.as_ref()).is_some_and(|body| mask & body.group != 0);
        let mut events = Vec::new();
        let targets = finder::hostile_in(self, id, None, shape, now);
        for target in targets.into_iter().filter(met) {
            let applied = self.apply_area(target.entity, by, &area.effect, now);
            events.extend(applied.events);
            events.extend(self.run_spawns_at(blocks, applied.spawns, now, 1));
        }
        events
    }
}
