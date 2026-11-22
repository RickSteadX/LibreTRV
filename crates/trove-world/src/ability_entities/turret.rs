//! A turret minion's brain (0xDE f0 [`TURRET`], the chloromancer's gatling): its attack state
//! `shootattackimmobile` as the authority runs it (FACT `FUN_140619360`, `FUN_1406126c0`; the
//! client runs none of it, target/agents/notes/chloro/map-exe.md section 5). At each tick once it
//! is active it picks the nearest valid target (glitches ML4) within 0xDE f1 field 1 that holds no
//! [`NO_AGGRO`], a dungeon's prop never (FACT `FUN_14077a140`; the reach INFERRED, the exe's brain
//! field + 10 unread; the prop ours), anew every 0xDE f1 field 2 seconds or once its target is no
//! longer one (FACT; with none at every tick, ours). It faces its target, told past tuning.yaml's
//! `ai.steer_angle` (ours), and tries its attack: while its brain's first sequence's condition
//! holds (the gatling's `Tags` of its held full spawner), the 0x11E gate of its ability finds its
//! target (`Sim::gate`, glitches ML5) and no use is under way, it uses that
//! sequence's ability, its slot 0's, and leaves its attack be for its action time (0x56 f3 × stat
//! 24; INFERRED, one burst a gatling, OBSERVED 6 of 6), else for [`RETRY_SHARE`] of it (FACT
//! the time; that it holds the next try INFERRED).
//!
//! A use fires at each shot event of the shooter's animation
//! ([`trove_content::tables::CreatureShots`]) [`VOLLEY`] bullets from the shooter's bone at the
//! minion's scale, at its target's box centre, its brain's else its minion's, led by its velocity
//! × 0xBA f26 (FACT `FUN_14078d860`; `Sim::shot_aim`), or along its facing once the target is
//! gone, at the shooter's speed × stat 27 for its life (FACT `FUN_14078e3e0`); it ends with its
//! animation. Their hits are the minion's, with its stats. Left out: the 0x16 first-use touch (as
//! a mob's attack), the state's give-up and a kill's experience. A mob's use (`uses`) fires so
//! too.
//!
//! Piratelord step PC3: a use of its own 0x72 ([`trove_content::tables::Prefabs::turret_throw`])
//! throws as a mob's does, by one path (`Sim::brain_throw`; FACT `FUN_1407aa6b0` takes any
//! non-player's brain target): at its state's `throw`, from its throw bone posed there, else at
//! rest; the use ends at the later of `throw` and `interruptible` (FACT `LAB_1407aa750`).

use std::sync::Arc;
use std::time::{Duration, Instant};

use trove_content::tables::{BrainThrow, KeyTimes, Shooter, THROW_BONE, THROW_EVENTS};

use super::{EntitySpawn, PROJECTILE_SPEED, SHOT_MASK, distance, shot_yaw, unit};
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::Sim;
use crate::mobs::{angle_between, yaw_to};
use crate::motion::Blocks;

/// A turret's brain class (FACT `FUN_140751020`).
pub(crate) const TURRET: &str = "turret";

/// The tag of what a brain takes for no target, a turret's, a walker's or a mob's (FACT
/// `FUN_14077a140`, `FUN_14077a7c0`).
pub(crate) const NO_AGGRO: &str = "noaggro";

/// The bullets one shot event of a turret fires (OBSERVED: 11 volleys of 2 from one origin at one
/// velocity in each of the 6 bursts of the chloromancer golden; why two, where a firefly's shot
/// event fires one, is UNKNOWN).
pub(crate) const VOLLEY: usize = 2;

/// The share of its action time a turret leaves its attack be after one it could not make (FACT
/// `FUN_1406126c0`: its timer to now + this × 0x56 f3 × stat 24).
pub(crate) const RETRY_SHARE: f32 = 0.25;

/// `ActionTimeMod`, the stat a brain's action time is multiplied by (FACT `FUN_14077a410`).
pub(crate) const ACTION_TIME_MOD: usize = 24;

/// A turret's use under way: when it began and how many of its shot events fired.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Burst {
    began: Instant,
    fired: usize,
}

/// Where `bone`, a point of a model's frame (+z its facing, +x its left), stands for a model at
/// `at` facing `yaw` drawn at `scale` (as a throw's bone, `Sim::throw_origin`).
fn turned(at: [f32; 3], bone: [f32; 3], yaw: f32, scale: f32) -> [f32; 3] {
    let (sin, cos) = yaw.sin_cos();
    [
        at[0] + scale * (bone[0] * cos + bone[2] * sin),
        at[1] + scale * bone[1],
        at[2] + scale * (bone[2] * cos - bone[0] * sin),
    ]
}

impl Sim {
    /// The minion `id`'s brain at `now` over `blocks` (module docs): a turret's due volleys, its
    /// pick, its turn and its attack; nothing for one not yet active or of another class.
    pub(super) fn turret(&mut self, blocks: &Blocks, id: EntityId, now: Instant) -> Vec<Outgoing> {
        let turret = self
            .ents
            .minion
            .get(&id)
            .is_some_and(|minion| minion.active && minion.behaviour.is(TURRET));
        if !turret {
            return Vec::new();
        }
        let mut events = self.volleys(blocks, id, now);
        events.extend(self.pick(blocks, id, now));
        events.extend(self.attack(blocks, id, now));
        events
    }

    /// The players told of `id`'s birth.
    pub(super) fn told_of(&self, id: EntityId) -> Vec<SessionId> {
        self.ents.told.get(&id).cloned().unwrap_or_default()
    }

    /// What the minion `id` may take at `now` within `reach`, nearest first, then by id (module
    /// docs).
    pub(super) fn foes(&self, id: EntityId, now: Instant, reach: f32) -> Vec<EntityId> {
        let Some(place) = self.ents.place.get(&id) else {
            return Vec::new();
        };
        let mut near: Vec<(f32, EntityId)> = self
            .targets(id, now)
            .into_iter()
            .filter(|target| {
                target.hostile
                    && !self.ents.prop.contains_key(&target.entity)
                    && !self.holds_tag(target.entity, NO_AGGRO)
            })
            .map(|target| (distance(place.at, target.feet), target.entity))
            .filter(|&(away, _)| away <= reach)
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        near.into_iter().map(|(_, entity)| entity).collect()
    }

    /// The turret `id`'s pick of its target at `now` over `blocks` (module docs), told when it
    /// changes: the first valid of its foes ([`Sim::first_valid`]), else the one it holds.
    fn pick(&mut self, blocks: &Blocks, id: EntityId, now: Instant) -> Vec<Outgoing> {
        let reach = self.ents.minion.get(&id).map_or(0.0, |m| m.behaviour.reach);
        let foes = self.foes(id, now, reach);
        let Some(minion) = self.ents.minion.get(&id) else {
            return Vec::new();
        };
        let period = Duration::try_from_secs_f64(minion.behaviour.give_up).unwrap_or_default();
        let held = minion.target.filter(|target| foes.contains(target));
        if held.is_some() && minion.picked.is_some_and(|picked| now < picked + period) {
            return Vec::new();
        }
        // A walk that waited makes no pick: it looks again at the next tick.
        let pick = self.first_valid(blocks, id, foes, now);
        let (Ok(pick), Some(minion)) = (pick, self.ents.minion.get_mut(&id)) else {
            return Vec::new();
        };
        minion.picked = Some(now);
        let target = pick.or(held);
        if target == minion.target {
            return Vec::new();
        }
        minion.target = target;
        self.to_told(
            &self.told_of(id),
            &WorldEvent::MinionTargeted { minion: id, target },
        )
    }

    /// The turret `id`'s turn to its target and its attack at `now` over `blocks` (module docs).
    fn attack(&mut self, blocks: &Blocks, id: EntityId, now: Instant) -> Vec<Outgoing> {
        let Some(target) = self.ents.minion.get(&id).and_then(|minion| minion.target) else {
            return Vec::new();
        };
        let (Some(there), Some(place)) = (self.at(target, now), self.ents.place.get_mut(&id))
        else {
            return Vec::new();
        };
        let mut events = Vec::new();
        let yaw = yaw_to(place.at, there);
        let steer = self.content.data.tuning().ai.steer_angle;
        if place
            .yaw
            .is_none_or(|facing| angle_between(yaw, facing) > steer)
        {
            place.yaw = Some(yaw);
            let turned = WorldEvent::MinionTurned { minion: id, yaw };
            events.extend(self.to_told(&self.told_of(id), &turned));
        }
        let content = Arc::clone(&self.content);
        let prefab = self
            .ents
            .spawned
            .get(&id)
            .and_then(|spawned| content.prefabs.get(&spawned.prefab));
        let Some(prefab) = prefab else {
            return events;
        };
        let waits = self.ents.minion.get(&id).and_then(|minion| minion.waits);
        if waits.is_some_and(|until| now < until) {
            return events;
        }
        let sequence = prefab.sequences.first();
        let open = (sequence.and_then(|sequence| sequence.condition.as_ref()))
            .is_none_or(|condition| self.meets(id, condition, now))
            && (sequence.and_then(|sequence| sequence.abilities.first()))
                .is_none_or(|first| self.gate(blocks, id, first, now));
        let pace = self
            .ents
            .stats
            .get(&id)
            .map_or(1.0, |stats| stats.stat(ACTION_TIME_MOD));
        let Some(minion) = self.ents.minion.get_mut(&id) else {
            return events;
        };
        let time = minion.action_time.or(prefab.action_time).unwrap_or(0.0) * pace;
        let uses = open && minion.burst.is_none() && minion.item.is_some();
        let wait = if uses { time } else { time * RETRY_SHARE };
        minion.waits = Some(now + Duration::try_from_secs_f32(wait).unwrap_or_default());
        if uses {
            minion.burst = Some(Burst {
                began: now,
                fired: 0,
            });
            let used = WorldEvent::MinionUsed {
                minion: id,
                slot: 0,
            };
            events.extend(self.to_told(&self.told_of(id), &used));
        }
        events
    }

    /// The shot events of the turret `id`'s use due at `now` over `blocks` (module docs), each a
    /// volley; the use ends with its animation, or for its own 0x72 at the later of `throw` and
    /// `interruptible` ([`trove_content::tables::Prefabs::turret_throw`]), or at once without a shooter, a throw or its
    /// animation.
    fn volleys(&mut self, blocks: &Blocks, id: EntityId, now: Instant) -> Vec<Outgoing> {
        let Some(burst) = self.ents.minion.get(&id).and_then(|minion| minion.burst) else {
            return Vec::new();
        };
        let content = Arc::clone(&self.content);
        let creature = self
            .ents
            .spawned
            .get(&id)
            .map(|spawned| spawned.prefab.as_str());
        let ability = creature
            .and_then(|creature| content.prefabs.get(creature))
            .and_then(|prefab| prefab.sequences.first())
            .and_then(|sequence| sequence.abilities.first());
        let used = ability.and_then(|ability| content.prefabs.get(ability));
        let shooter = used.and_then(|used| used.shooter.as_ref());
        let times = creature
            .zip(ability)
            .and_then(|(creature, ability)| content.shots.get(creature, ability));
        let thrower = used.and_then(|used| used.thrower.as_ref());
        let thrown = (creature.zip(thrower)).and_then(|(creature, thrown)| {
            Some((thrown, content.keys.get(creature, &thrown.state)?))
        });
        let elapsed = now.saturating_duration_since(burst.began).as_secs_f32();
        let mut events = Vec::new();
        let mut fired = burst.fired;
        let mut lasts = false;
        if let (Some(shooter), Some(times)) = (shooter, times) {
            let due = times.shots.iter().skip(fired);
            for shot in due.take_while(|shot| shot.time <= elapsed) {
                let volley = (shooter, shot.origin, fired);
                events.extend(self.volley(blocks, id, volley, VOLLEY, now));
                fired += 1;
            }
            lasts = elapsed < times.duration;
        } else if let Some((thrown, times)) = thrown
            && let [Some(throw), Some(end)] = THROW_EVENTS.map(|event| times.first(event))
        {
            if fired == 0 && throw <= elapsed {
                events.extend(self.turret_throw(blocks, (id, thrown), times, elapsed, now));
                fired = 1;
            }
            lasts = elapsed < throw.max(end);
        }
        if let Some(minion) = self.ents.minion.get_mut(&id) {
            minion.burst = lasts.then_some(Burst { fired, ..burst });
        }
        events
    }

    /// The turret `id`'s throw of `thrown` at `now` over `blocks`, `elapsed` into its state's
    /// `times` (module docs): from its throw bone posed there, else at rest, else its feet.
    fn turret_throw(
        &mut self,
        blocks: &Blocks,
        (id, thrown): (EntityId, &BrainThrow),
        times: &KeyTimes,
        elapsed: f32,
        now: Instant,
    ) -> Vec<Outgoing> {
        let (Some(here), Some(spawned)) = (self.at(id, now), self.ents.spawned.get(&id)) else {
            return Vec::new();
        };
        let yaw = self.yaw(id).unwrap_or(0.0);
        let rest = || self.content.keys.rest(&spawned.prefab, THROW_BONE);
        let bone = times.pose(THROW_BONE, elapsed).or_else(rest);
        let from = bone.map_or(here, |pose| {
            turned(here, pose.position, yaw, self.scale_of(id))
        });
        let target = self.ents.minion.get(&id).and_then(|minion| minion.target);
        self.brain_throw(blocks, (id, thrown), (here, from, yaw), target, now)
    }

    /// Which way a shot of `id`, a mob or a minion, leaves `origin` at `now` at `speed` (module
    /// docs): at its target, its brain's else its minion's, at that one's middle
    /// ([`Sim::aim_centre`]), led by its velocity × `lead` (FACT `FUN_14078d860`, the
    /// gravity-free intercept of `FUN_1408860d0`); `None` without a live target.
    pub(crate) fn shot_aim(
        &self,
        id: EntityId,
        origin: [f32; 3],
        (lead, speed): (f32, f32),
        now: Instant,
    ) -> Option<[f32; 3]> {
        let target = self.foe_of(id)?;
        let centre = self.aim_centre(target, now)?;
        let velocity = self.velocity_of(target).map(|axis| axis * lead);
        // The time t > 0 at which |d + velocity t| = speed t, where the shot outruns it (ours
        // else: at its centre).
        let d: [f32; 3] = std::array::from_fn(|k| centre[k] - origin[k]);
        let dot = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| a[k] * b[k]).sum::<f32>();
        let (a, b) = (speed * speed - dot(velocity, velocity), dot(d, velocity));
        let t = if a > 0.0 {
            (b + (b * b + a * dot(d, d)).sqrt()) / a
        } else {
            0.0
        };
        unit(std::array::from_fn(|k| d[k] + velocity[k] * t))
    }

    /// One volley of `count` bullets of the creature `id` at `now` over `blocks` (module docs): of
    /// `shooter`, from its bone at `bone` in the model's frame, the use's shot `number`.
    pub(super) fn volley(
        &mut self,
        blocks: &Blocks,
        id: EntityId,
        (shooter, bone, number): (&Shooter, [f32; 3], usize),
        count: usize,
        now: Instant,
    ) -> Vec<Outgoing> {
        let (Some(at), Some(stats)) = (self.at(id, now), self.ents.stats.get(&id)) else {
            return Vec::new();
        };
        let yaw = self.yaw(id).unwrap_or(0.0);
        let origin = turned(at, bone, yaw, self.scale_of(id));
        let speed = shooter.speed * stats.stat(PROJECTILE_SPEED);
        let aimed = self.shot_aim(id, origin, (shooter.lead, shooter.speed), now);
        let way = aimed.unwrap_or([yaw.sin(), 0.0, yaw.cos()]);
        let velocity = way.map(|axis| axis * speed);
        let mut events = Vec::new();
        for k in 0..count {
            let turn = (number * count + k) % shooter.bullets.len().max(1);
            let Some(bullet) = shooter.bullets.get(turn) else {
                break;
            };
            let faces_flight = self
                .content
                .prefabs
                .get(bullet)
                .and_then(|prefab| prefab.projectile.as_ref())
                .is_some_and(|projectile| projectile.faces_flight);
            let spawn = EntitySpawn {
                yaw: Some(shot_yaw(faces_flight, yaw, velocity)),
                velocity,
                life: Some(shooter.life),
                mask: Some(SHOT_MASK),
                pierce: Some(shooter.pierce()),
                shot: true,
                ..EntitySpawn::new(bullet, origin, id)
            };
            events.extend(self.spawn_at(blocks, spawn, now, 0));
        }
        events
    }
}
