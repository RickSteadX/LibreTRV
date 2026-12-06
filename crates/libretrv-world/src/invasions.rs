//! Invasions (trvd's event calendar, data/events.yaml `invasions`): while one is on in an Elite or
//! higher adventure world (an event's, or in an Uber world made while none is, the standard one's
//! Shadow Giant, WIKI), its invader comes for each living player every `every`
//! ([`Invasion`]): the world is warned of a point 27 to 42 blocks from the player
//! (`WillSpawnInvader`, which the host tells), and 4 s later the invader is born there, at the
//! zone level, tagged [`INVADER_TAG`], fighting.
//!
//! OBSERVED (aw, 2026-11-26, Turkeytopia): 8 warnings at 5 moments in Elite to U10 worlds, one
//! point per player 27 to 42 blocks away, the invader born 4.0 to 4.05 s after it, an ordinary
//! tiered mob of its prefab, born fighting; the kill moves `InvadersKilled`. INFERRED: the
//! service's 300 s the period (6 of 11 stays of 138 to 280 s saw none) and its 0x142 360 s
//! the invader's lifetime, after which it goes. Ours: the first warning one period after the
//! world's invasion begins, the point at the player's height (its birth sets it on the ground),
//! the tag's name, no `invasion_explosion` spawn.

use std::time::{Duration, Instant};

use tracing::debug;

use crate::data::MobId;
use crate::events::{EntityId, Outgoing, WorldEvent};
use crate::instance::Instance;
use crate::mobs::MobRole;
use crate::registry::Registry;
use libretrv_store::WorldId;

/// The tag an invader carries beside its seed's (INFERRED: a 7-byte tag on the 6 invaders seen,
/// masked; ours its text), by which its kill moves `InvadersKilled`.
pub const INVADER_TAG: &str = "invader";

/// From the warning to the birth (OBSERVED, 4.01 to 4.05 s at 5 of 5 moments).
const WARNING: Duration = Duration::from_secs(4);

/// How long an invader lives unkilled (INFERRED: its 0x142 f0 360.0).
const LIFETIME: Duration = Duration::from_secs(360);

/// How far from its player an invader comes, horizontally (OBSERVED: 27.3 to 41.9 blocks).
const NEAREST: f32 = 27.0;
const FARTHEST: f32 = 42.0;

/// An invasion on in a world: the data's mob that invades and how often.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Invasion {
    /// The invader.
    pub kind: MobId,
    /// The time between two warnings.
    pub every: Duration,
}

/// A world's invasion as it runs ([`Instance::invading`]).
#[derive(Debug)]
pub(crate) struct Invading {
    invasion: Invasion,
    /// The next warnings' time.
    next: Instant,
    /// The points warned of, each with its birth's time.
    warned: Vec<(Instant, [f32; 3])>,
    /// The invaders alive, each with its birth's time.
    invaders: Vec<(EntityId, Instant)>,
    dice: u64,
}

/// What an invasion's tick did ([`Registry::tick_invasion`]).
#[derive(Debug, Default)]
pub struct InvasionTick {
    /// The points warned of, each told to the world as `WillSpawnInvader` by the host.
    pub warned: Vec<[f32; 3]>,
    /// The invaders born.
    pub born: Vec<EntityId>,
    /// What their births and the old ones' leaving tell.
    pub events: Vec<Outgoing>,
}

impl Registry {
    /// `world`'s invasion from `now` on, none for `None`; one already on as `invasion` runs on.
    /// Nothing for a world not loaded.
    pub fn set_invasion(&mut self, world: WorldId, invasion: Option<Invasion>, now: Instant) {
        if let Some(instance) = self.instance_mut(world) {
            instance.set_invasion(invasion, now);
        }
    }

    /// Whether `world` runs an invasion.
    #[must_use]
    pub fn invaded(&self, world: WorldId) -> bool {
        self.instance(world)
            .is_some_and(|instance| instance.invading.is_some())
    }

    /// `world`'s invasion brought up to `now` (module docs): its old invaders gone, the invaders
    /// warned of born, and new points warned of when its time came.
    pub fn tick_invasion(&mut self, world: WorldId, now: Instant) -> InvasionTick {
        self.instance_mut(world)
            .map(|instance| instance.tick_invasion(now))
            .unwrap_or_default()
    }
}

impl Instance {
    fn set_invasion(&mut self, invasion: Option<Invasion>, now: Instant) {
        let same = |running: &Invading| Some(running.invasion) == invasion;
        if self.invading.as_ref().is_some_and(same) {
            return;
        }
        self.invading = invasion.map(|invasion| Invading {
            invasion,
            next: now + invasion.every,
            warned: Vec::new(),
            invaders: Vec::new(),
            dice: crate::worldgen::mix(self.id().0.cast_unsigned() ^ 0x1A7A_D3D0),
        });
    }

    fn tick_invasion(&mut self, now: Instant) -> InvasionTick {
        let mut tick = InvasionTick::default();
        let Some(mut invading) = self.invading.take() else {
            return tick;
        };
        // Those whose time ran out go; the dead are the kill's.
        let (old, kept): (Vec<_>, Vec<_>) = (invading.invaders.drain(..))
            .filter(|(mob, _)| self.sim.ents.brain.contains_key(mob))
            .partition(|(_, born)| *born + LIFETIME <= now);
        invading.invaders = kept;
        let mut removed = Vec::new();
        for (mob, _) in old {
            tick.events.extend(self.sim.drop_ability_entities_of(mob));
            if let Some(position) = self.sim.remove_mob(mob, now) {
                removed.push(WorldEvent::MobRemoved { mob, position });
            }
        }
        tick.events.extend(self.sim.to_all_each(&removed));
        // The points warned of whose time came.
        let (due, later): (Vec<_>, Vec<_>) =
            (invading.warned.drain(..)).partition(|(at, _)| *at <= now);
        invading.warned = later;
        let level = self
            .adventure_ground()
            .map(|ground| ground.world().tier.get());
        if let Some(level) = level.filter(|_| !due.is_empty()) {
            let mut seed = self
                .content()
                .mob_seed(invading.invasion.kind, level, MobRole::Normal);
            if !seed.tags.iter().any(|tag| tag == INVADER_TAG) {
                seed.tags.push(INVADER_TAG.to_owned());
            }
            for (_, at) in due {
                let home = at.map(|axis| axis.floor() as i32);
                let view = self.born(&seed, at, home, 0.0, now);
                tick.events.extend(self.birth_told(&view, now));
                let activate = now + crate::dungeon_runs::ACTIVATE_AFTER;
                self.runs.activations.push((activate, view.entity, true));
                invading.invaders.push((view.entity, now));
                tick.born.push(view.entity);
            }
            tick.events.extend(self.tell_world_health());
        }
        // A point for each living player when the time came.
        if now >= invading.next {
            invading.next = now + invading.invasion.every;
            let players = self.sim.players.values();
            let living = players.filter(|player| player.death.is_none());
            let at: Vec<[f32; 3]> = living.map(|player| player.position.to_array()).collect();
            for feet in at {
                invading.dice = crate::worldgen::mix(invading.dice);
                let unit = |bits: u64| (bits >> 11) as f32 / (1_u64 << 53) as f32;
                let angle = unit(invading.dice) * std::f32::consts::TAU;
                let reach = NEAREST + unit(invading.dice.rotate_left(29)) * (FARTHEST - NEAREST);
                let x = (feet[0] + angle.cos() * reach).floor() + 0.5;
                let z = (feet[2] + angle.sin() * reach).floor() + 0.5;
                let point = [x, feet[1].floor() + 1.0, z];
                invading.warned.push((now + WARNING, point));
                tick.warned.push(point);
            }
        }
        if !tick.warned.is_empty() || !tick.born.is_empty() {
            debug!(
                world = %self.id(),
                warned = tick.warned.len(),
                born = tick.born.len(),
                "an invasion's tick"
            );
        }
        self.invading = Some(invading);
        tick
    }
}
