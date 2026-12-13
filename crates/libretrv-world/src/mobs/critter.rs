//! A cave critter's brain (G7c; [`crate::geode::behaviours`] gives a cave's critters one, no
//! other mob holds one).
//!
//! - **Idle** is its state 1's idlewander: each think (tuning's `wander_think`) it walks to a
//!   point within [`Idle::radius`] by [`Idle::walks`]'s chance at its 0x56 f12 pace, or else
//!   turns by [`Idle::turns`]'s, as the engine's `meleeBoss` wander does (FACT `FUN_14061cbb0`)
//!   with the critter's numbers. A `skittish`'s are {0.002, 0, 1}: it turns in place and never
//!   walks; a `wanderer`'s its 0xDE {f2, f1, f0} (OBSERVED gap-1-9 §5, the jelotl's {8, 0.25,
//!   0}).
//! - **Escape** ([`Escape`], a `skittish`'s alone): a player within its 0x56 f6 sends it to state
//!   9, running straight away from the nearest at its run pace (0x56 f21) on a heading of a 45°
//!   step, steered anew each tick that heading changes; none within, it stops in state 1 at its
//!   walking pace (0x56 f12), each change told with its `npcmovement` (OBSERVED gap-1-9 §5,
//!   s. 9 escapes: entries at 0.4-2.9 blocks, 45° headings; INFERRED the end radius). A hit sends
//!   it off as a player's coming does. A rooted one is told its escape and stands.
//! - **Harmless**: it never takes a target it does not run from, but as a `meleeBasic` or
//!   `shooterBasic` chases as the engine's do; its melee swing and hit never go out (OBSERVED: no
//!   critter ever hurt a player, and no melee critter used an item, in six visits).

use std::time::Instant;

use super::{
    Act, Brain, MobAttack, MobState, State, WANDER_REACHED, angle_between, distance, yaw_to,
};
use crate::events::EntityId;

/// A critter's idlewander numbers (module docs).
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

/// A `skittish` critter's escape (module docs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Escape {
    /// A player within this sends it off (0x56 f6).
    pub radius: f32,
    /// Its running pace, a share of its chase speed (0x56 f21).
    pub run: f32,
}

/// What makes a mob a cave critter (module docs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Critter {
    /// Its idle.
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

/// The step of a running critter's heading (OBSERVED, module docs).
const HEADING_STEP: f32 = std::f32::consts::FRAC_PI_4;

impl Brain {
    /// Makes it the critter `critter` (module docs).
    pub(crate) fn make_critter(&mut self, critter: Critter) {
        self.critter = Some(Box::new(critter));
    }

    /// Whether it is a cave critter.
    pub(crate) fn is_critter(&self) -> bool {
        self.critter.is_some()
    }

    /// One idle tick of a critter at `here`, `players` the world's (module docs): a `skittish`'s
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

    /// Runs from a player at `from`, told when it starts (module docs).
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

    /// One tick of its idlewander (module docs), as `wander_idly` with `idle`'s numbers.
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

    /// A critter's acts less what would hurt: a melee kind's swing and every hit (module docs).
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
