//! A cave critter's brain ([`crate::geode::behaviours`] gives a cave's critters one; no other mob
//! holds one).

use std::time::Instant;

use super::{
    Act, Brain, MobAttack, MobState, State, WANDER_REACHED, angle_between, distance, yaw_to,
};
use crate::events::EntityId;

/// A critter's idlewander numbers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Idle {
    /// How far from where it stands it walks to.
    pub radius: f32,
    /// The chance that a think walks.
    pub walks: f32,
    /// The chance that a think that does not walk turns.
    pub turns: f32,
    /// Its walking pace, a share of its chase speed (0x56 f12).
    pub pace: f32,
}

/// A `skittish` critter's escape.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Escape {
    /// A player within this sends it off (0x56 f6).
    pub radius: f32,
    /// Its running pace, a share of its chase speed (0x56 f21).
    pub run: f32,
}

/// What makes a mob a cave critter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Critter {
    pub idle: Idle,
    /// Its escape, a `skittish`'s.
    pub escape: Option<Escape>,
    /// Whether it runs now.
    pub(crate) running: bool,
    /// Whom a hit came from since its last think, a `skittish`'s.
    pub(crate) startled: Option<EntityId>,
}

impl Critter {
    /// A critter idling as `idle`, running as `escape`.
    #[must_use]
    pub fn new(idle: Idle, escape: Option<Escape>) -> Self {
        Self {
            idle,
            escape,
            running: false,
            startled: None,
        }
    }
}

/// The step of a running critter's heading.
const HEADING_STEP: f32 = std::f32::consts::FRAC_PI_4;

impl Brain {
    /// Makes it the critter `critter`.
    pub(crate) fn make_critter(&mut self, critter: Critter) {
        self.critter = Some(Box::new(critter));
    }

    pub(crate) fn is_critter(&self) -> bool {
        self.critter.is_some()
    }

    /// One idle tick of a critter at `here`, `players` the world's: a `skittish`'s
    /// escape, a chasing kind's aggro as the engine's, else its idlewander.
    pub(crate) fn critter_think(
        &mut self,
        now: Instant,
        here: [f32; 3],
        players: &[(EntityId, [f32; 3])],
        acts: &mut Vec<Act>,
    ) {
        let Some(critter) = self.critter.as_deref().copied() else {
            return;
        };
        if let Some(escape) = critter.escape {
            let startled = (critter.startled)
                .and_then(|by| players.iter().find(|(player, _)| *player == by))
                .map(|(_, at)| *at);
            let near = (players.iter())
                .map(|(_, at)| (*at, distance(here, *at)))
                .filter(|(_, apart)| *apart <= escape.radius)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(at, _)| at);
            if let Some(critter) = self.critter.as_deref_mut() {
                critter.startled = None;
            }
            match near.or(startled) {
                Some(from) => return self.run_from(now, here, from, escape, acts),
                None if critter.running => return self.calm(now, here, critter.idle, acts),
                None => {}
            }
        } else if self.plan().is_some()
            && let Some(target) = self.aggro(now)
        {
            self.take(now, here, target);
            acts.push(Act::State(MobState::Chase { target }));
            return self.chase(now, here, players, acts);
        }
        self.critter_idle(now, here, critter.idle, acts);
    }

    /// A hit on a critter by `attacker`: a `skittish` one runs from it at its next think, and a
    /// `wanderer` takes no target, neither telling anything now (`Some(false)`); a chasing kind is
    /// provoked as the engine's (`None`).
    pub(crate) fn critter_provoked(&mut self, attacker: EntityId) -> Option<bool> {
        let chases = self.plan().is_some();
        let critter = self.critter.as_deref_mut()?;
        if critter.escape.is_some() {
            critter.startled = Some(attacker);
            return Some(false);
        }
        (!chases).then_some(false)
    }

    /// Runs from a player at `from`, told when it starts.
    fn run_from(
        &mut self,
        now: Instant,
        here: [f32; 3],
        from: [f32; 3],
        escape: Escape,
        acts: &mut Vec<Act>,
    ) {
        let started = self
            .critter
            .as_ref()
            .is_some_and(|critter| !critter.running);
        if let Some(critter) = self.critter.as_deref_mut() {
            critter.running = true;
        }
        if started {
            self.state = State::Walk;
            acts.push(Act::State(MobState::Escape { pace: escape.run }));
        }
        let heading = (yaw_to(from, here) / HEADING_STEP).round() * HEADING_STEP;
        let speed = self.ai.chase_speed() * escape.run;
        let steady = !started
            && angle_between(heading, self.yaw) < 1e-3
            && (self.told_speed - speed).abs() < 1e-3;
        if steady {
            return;
        }
        self.yaw = heading;
        let velocity = [heading.sin() * speed, 0.0, heading.cos() * speed];
        self.set_motion(now, here, velocity, acts);
    }

    /// Stops running, back in state 1 at its walking pace.
    fn calm(&mut self, now: Instant, here: [f32; 3], idle: Idle, acts: &mut Vec<Act>) {
        if let Some(critter) = self.critter.as_deref_mut() {
            critter.running = false;
        }
        self.set_motion(now, here, [0.0; 3], acts);
        self.state = State::Idle;
        self.next_think = now + self.ai.wander_think;
        acts.push(Act::State(MobState::Calm { pace: idle.pace }));
    }

    /// One tick of its idlewander, as `wander_idly` with `idle`'s numbers.
    fn critter_idle(&mut self, now: Instant, here: [f32; 3], idle: Idle, acts: &mut Vec<Act>) {
        if let State::Wander { to: Some(to) } = self.state {
            let walks_on = !self.arrived_within(here, to, WANDER_REACHED) && self.held.is_none();
            if walks_on && self.on_course() {
                return;
            }
            self.set_motion(now, here, [0.0; 3], acts);
            self.state = State::Wander { to: None };
            self.next_think = now + self.ai.wander_think;
        }
        if now < self.next_think || self.rooted() {
            return;
        }
        self.next_think = now + self.ai.wander_think;
        if self.unit() < idle.walks && self.walks && self.turns() {
            let bearing = self.unit() * std::f32::consts::TAU;
            let reach = self.unit() * idle.radius;
            let [x, y, z] = here;
            let to = [x + bearing.sin() * reach, y, z + bearing.cos() * reach];
            self.head_for(now, here, to, self.ai.chase_speed() * idle.pace, acts);
            self.state = State::Wander { to: Some(to) };
            return;
        }
        if self.unit() < idle.turns && self.turns() {
            self.yaw = self.unit() * std::f32::consts::TAU - std::f32::consts::PI;
            acts.push(Act::Turn { yaw: self.yaw });
        }
    }

    /// A critter's acts less what would hurt: a melee kind's swing and every hit.
    pub(crate) fn harmless(&self, acts: &mut Vec<Act>) {
        if self.critter.is_none() {
            return;
        }
        let melee = matches!(self.attack, MobAttack::Melee);
        acts.retain(|act| match act {
            Act::Hit { .. } => false,
            Act::Swing { .. } => !melee,
            _ => true,
        });
    }
}
