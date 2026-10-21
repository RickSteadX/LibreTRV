//! What a spawned mob does between its birth and its removal: it idles and wanders about its home,
//! chases a player who comes near, swings at one in reach, gives up after a while and walks home,
//! and dies when its health runs out.
//!
//! The official server moves a mob; the client only shows what it is told and carries the mob
//! along its last velocity in between (OBSERVED, docs/research/s8-mob-motion.md sections 1 and 8).
//! A [`Brain`] holds one mob's state and decides, every [`TICK`], what the players should be told:
//! [`Act`]s, which the world host ([`super::host`]) turns into messages and delivers. Hits on the
//! mob come from the host ([`Brain::hurt`]).
//!
//! | Behaviour | Official (s8-mob-motion) | troved |
//! |---|---|---|
//! | wander | a random walk on a 1.335 s think: an idle mob sets off with p 0.2 or turns with p 0.1, a walking one goes on with p 0.2, at 2.04 blocks/s in a uniform heading | the same, and a mob more than [`WANDER_TETHER`] from home heads back towards it (ours: nothing pulled official mobs home) |
//! | aggro | the nearest player within about 13.5 blocks (3D) of an idle or wandering mob | the same |
//! | chase | 6.8 blocks/s, steered each tick the heading changes | steered when off by [`STEER_ANGLE`], at most every [`STEER_PERIOD`] (ours, fewer messages) |
//! | swing | stop, `UseItemInSlot (0)`, at 0.6 to 1.3 blocks, 1.3 to 2.0 s apart | stop within [`CLOSE_IN`], swing within [`ATTACK_REACH`] every [`ATTACK_PERIOD`] |
//! | give up | 5 s after aggro, wherever the player is | 5 s after aggro or the mob's last swing (ours: a mob that reaches the player keeps fighting), or past [`LEASH_RADIUS`] from home |
//! | return | walk home at 2.04, ignoring players, then idle | the same; the mob's health is full again at home |
//!
//! A mob's own swing lands [`HIT_DELAY`] after it if the target is still within [`HIT_REACH`]
//! (ours: no clean melee hit was captured, s8-mob-attacks section 3).
//!
//! The brain moves in straight lines at the height of its home block and knows nothing of the
//! terrain, so it suits flat ground such as the hub's plaza (s8-mob-motion section 9: "On a flat
//! hub, troved can skip pathfinding and collision").

use std::time::{Duration, Instant};

use crate::protocol::MobState;

/// How often the brains run: the official server's tick (OBSERVED, frames every 40.7 ms median,
/// s8-mob-motion section 1).
pub(crate) const TICK: Duration = Duration::from_millis(40);

/// A newborn mob does nothing this long, so that its activation update
/// ([`crate::protocol::ACTIVATION_DELAY`]) reaches the players before anything it does; ours.
pub(crate) const WAKE: Duration = Duration::from_millis(250);

/// How often a wandering mob decides anew (OBSERVED, s8-mob-motion section 4.2).
pub(crate) const WANDER_THINK: Duration = Duration::from_millis(1335);

/// Chances per think that an idle mob sets off, that it only turns, and that a walking mob goes
/// on (OBSERVED 0.2, 0.103 and 0.18; s8-mob-motion section 9).
const P_START: f32 = 0.2;
const P_TURN: f32 = 0.1;
const P_CONTINUE: f32 = 0.2;

/// Walking speed, while wandering and going home, in blocks per second (OBSERVED for every type).
pub(crate) const WALK_SPEED: f32 = 2.04;

/// Running speed while chasing, in blocks per second (OBSERVED; stat 8, 68, times 0.1).
pub(crate) const CHASE_SPEED: f32 = 6.8;

/// A wandering mob this far from home heads back towards it, in blocks; ours.
pub(crate) const WANDER_TETHER: f32 = 8.0;

/// A player this near (3D) an idle or wandering mob draws it, in blocks (OBSERVED: aggro at up to
/// 13.6, none at 13.9; s8-mob-motion section 5.1).
pub(crate) const AGGRO_RADIUS: f32 = 13.5;

/// A chase ends this long after the aggro or the mob's last swing (OBSERVED: 5.03 to 5.36 s after
/// aggro in 9 of 10 chases, s8-mob-motion section 6.1; restarting it at a swing is ours).
pub(crate) const GIVE_UP: Duration = Duration::from_secs(5);

/// A chase also ends when the mob is this far from home, in blocks; ours.
pub(crate) const LEASH_RADIUS: f32 = 30.0;

/// A chasing mob stops when this near its target (centre to centre, on the ground plane), in
/// blocks; ours, inside the official swings' 0.6 to 1.3.
pub(crate) const CLOSE_IN: f32 = 1.4;

/// A mob swings at a target this near, in blocks (INFERRED from the prefab's `meleeBasic` f1 = 2.0,
/// s8-mob-attacks section 8).
pub(crate) const ATTACK_REACH: f32 = 2.0;

/// Time between two swings of one mob (OBSERVED 1.29 to 1.42 s, s8-mob-attacks section 8).
pub(crate) const ATTACK_PERIOD: Duration = Duration::from_millis(1330);

/// How long after a swing its hit lands; ours.
pub(crate) const HIT_DELAY: Duration = Duration::from_millis(300);

/// A swing hits only a target still this near when it lands, in blocks; ours.
pub(crate) const HIT_REACH: f32 = 3.0;

/// Highest a target may stand above or below a mob to be swung at or hit, in blocks; ours.
pub(crate) const HIT_HEIGHT: f32 = 3.0;

/// While a mob moves, its position goes out this often (OBSERVED 1.05 s, s8-mob-motion section 9).
pub(crate) const TRANSFORM_PERIOD: Duration = Duration::from_millis(1050);

/// A chase is steered anew at most this often; ours (the official server steered every tick).
pub(crate) const STEER_PERIOD: Duration = Duration::from_millis(120);

/// A chase is steered anew when the heading to the target is off by more than this, in radians;
/// ours.
pub(crate) const STEER_ANGLE: f32 = 0.15;

/// What the players should be told of one mob.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Act {
    /// The mob turns to `yaw` and moves at `velocity` from `position` (a zero velocity: it stops
    /// there).
    Move {
        position: [f32; 3],
        yaw: f32,
        velocity: [f32; 3],
    },
    /// The mob turns where it stands.
    Turn { yaw: f32 },
    /// Where the mob is now, while it moves (a correction of the client's own reckoning).
    Position {
        position: [f32; 3],
        velocity: [f32; 3],
        yaw: f32,
    },
    /// Its AI state changed.
    State(MobState),
    /// The mob swings at the player entity `target`, facing it.
    Swing { target: u64 },
    /// Its swing lands on the player entity `target`.
    Hit { target: u64 },
    /// It is home and whole again: its health is `health`.
    Healed { health: f64 },
}

/// What a hit did to a mob.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Hurt {
    /// Its health after the hit, 0 when it died.
    pub(crate) health: f64,
    /// Whether the hit killed it.
    pub(crate) died: bool,
    /// Whether the hit made it chase the attacker (it was not chasing before).
    pub(crate) provoked: bool,
}

/// What a brain is doing.
#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    /// Standing.
    Idle,
    /// Walking a wander leg.
    Walk,
    /// Running after the player entity `target`, or standing and swinging at it.
    Chase { target: u64 },
    /// Walking back home (no aggro on the way).
    Return,
    /// Dead.
    Dead,
}

/// One mob's mind (module docs).
#[derive(Debug, Clone)]
pub(crate) struct Brain {
    /// The centre of its home block, at its floor.
    home: [f32; 3],
    /// Where it was at `since`, and how it has moved since.
    origin: [f32; 3],
    velocity: [f32; 3],
    since: Instant,
    yaw: f32,
    state: State,
    /// When it was born, plus [`WAKE`].
    awake: Instant,
    /// When a wandering mob decides anew.
    next_think: Instant,
    /// When its position last went out.
    told_position: Instant,
    /// When its heading was last set.
    steered: Instant,
    /// When it may swing next.
    next_swing: Instant,
    /// The swing on its way: when it lands, and on whom.
    swing: Option<(Instant, u64)>,
    /// When its chase began or it last swung.
    engaged: Instant,
    health: f64,
    max_health: f64,
    /// xorshift64 state, seeded from the entity id: each mob wanders its own way, the same way
    /// each run.
    rng: u64,
}

impl Brain {
    /// A mob of `max_health` born at `position` facing `yaw` at `now`; its home is where it stands.
    pub(crate) fn new(
        entity: u64,
        position: [f32; 3],
        yaw: f32,
        max_health: f64,
        now: Instant,
    ) -> Self {
        Self {
            home: position,
            origin: position,
            velocity: [0.0; 3],
            since: now,
            yaw,
            state: State::Idle,
            awake: now + WAKE,
            next_think: now + WANDER_THINK,
            told_position: now,
            steered: now,
            next_swing: now,
            swing: None,
            engaged: now,
            health: max_health,
            max_health,
            rng: entity.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1,
        }
    }

    /// Where the mob is at `now`.
    pub(crate) fn position(&self, now: Instant) -> [f32; 3] {
        let elapsed = now.saturating_duration_since(self.since).as_secs_f32();
        let [x, y, z] = self.origin;
        let [vx, vy, vz] = self.velocity;
        [x + vx * elapsed, y + vy * elapsed, z + vz * elapsed]
    }

    /// Its velocity (zero while it stands).
    pub(crate) fn velocity(&self) -> [f32; 3] {
        self.velocity
    }

    /// The way it faces, in radians (0 faces +z, growing towards +x).
    pub(crate) fn yaw(&self) -> f32 {
        self.yaw
    }

    /// Whether it is moving.
    pub(crate) fn moving(&self) -> bool {
        self.velocity != [0.0; 3]
    }

    /// Whether it died.
    pub(crate) fn dead(&self) -> bool {
        self.state == State::Dead
    }

    /// Its health.
    pub(crate) fn health(&self) -> f64 {
        self.health
    }

    /// Its AI state as the players see it, when it is not idle: what a player who comes later
    /// must be told.
    pub(crate) fn shown_state(&self) -> Option<MobState> {
        match self.state {
            State::Chase { target } => Some(MobState::Chase { target }),
            State::Return => Some(MobState::GiveUp),
            State::Dead => Some(MobState::Dead),
            State::Idle | State::Walk => None,
        }
    }

    /// The player entity it is after, if any.
    #[cfg(test)]
    pub(crate) fn target(&self) -> Option<u64> {
        match self.state {
            State::Chase { target } => Some(target),
            _ => None,
        }
    }

    /// The player entity `attacker` hit the mob for `amount` at `now`. A mob that dies stops where
    /// it is; one that was not chasing chases the attacker. `None` when it was dead already.
    pub(crate) fn hurt(&mut self, amount: f64, attacker: u64, now: Instant) -> Option<Hurt> {
        if self.dead() {
            return None;
        }
        self.health = (self.health - amount.max(0.0)).max(0.0);
        if self.health <= 0.0 {
            self.origin = self.position(now);
            self.velocity = [0.0; 3];
            self.since = now;
            self.state = State::Dead;
            self.swing = None;
            return Some(Hurt {
                health: 0.0,
                died: true,
                provoked: false,
            });
        }
        let provoked = !matches!(self.state, State::Chase { .. });
        if provoked {
            self.state = State::Chase { target: attacker };
        }
        self.engaged = now;
        Some(Hurt {
            health: self.health,
            died: false,
            provoked,
        })
    }

    /// Decides what the mob does at `now`, given the players of its world (entity id, position),
    /// and returns what the players should be told.
    pub(crate) fn think(&mut self, now: Instant, players: &[(u64, [f32; 3])]) -> Vec<Act> {
        let mut acts = Vec::new();
        let here = self.position(now);
        if now < self.awake {
            return acts;
        }
        match self.state {
            State::Dead => return acts,
            State::Idle | State::Walk => {
                if let Some(target) = self.aggro(here, players) {
                    self.state = State::Chase { target };
                    self.engaged = now;
                    self.next_swing = self.next_swing.max(now);
                    acts.push(Act::State(MobState::Chase { target }));
                    self.chase(now, here, players, &mut acts);
                } else if now >= self.next_think {
                    self.next_think = now + WANDER_THINK;
                    self.wander(now, here, &mut acts);
                }
            }
            State::Chase { .. } => self.chase(now, here, players, &mut acts),
            State::Return => {
                if self.arrived(here, self.home) {
                    self.set_motion(now, self.home, [0.0; 3], &mut acts);
                    self.state = State::Idle;
                    self.next_think = now + WANDER_THINK;
                    acts.push(Act::State(MobState::Idle));
                    if self.health < self.max_health {
                        self.health = self.max_health;
                        acts.push(Act::Healed {
                            health: self.health,
                        });
                    }
                }
            }
        }
        if self.moving()
            && now.saturating_duration_since(self.told_position) >= TRANSFORM_PERIOD
            && !acts.iter().any(|act| matches!(act, Act::Move { .. }))
        {
            self.told_position = now;
            acts.push(Act::Position {
                position: self.position(now),
                velocity: self.velocity,
                yaw: self.yaw,
            });
        }
        acts
    }

    /// The nearest player within [`AGGRO_RADIUS`] (3D).
    fn aggro(&self, here: [f32; 3], players: &[(u64, [f32; 3])]) -> Option<u64> {
        players
            .iter()
            .map(|(entity, at)| (*entity, distance_3d(here, *at)))
            .filter(|(_, away)| *away <= AGGRO_RADIUS)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(entity, _)| entity)
    }

    /// One wander think (module docs).
    fn wander(&mut self, now: Instant, here: [f32; 3], acts: &mut Vec<Act>) {
        let roll = self.unit();
        let walking = self.state == State::Walk;
        if walking && roll >= P_CONTINUE {
            self.set_motion(now, here, [0.0; 3], acts);
            self.state = State::Idle;
            return;
        }
        if !walking && roll >= P_START {
            if roll < P_START + P_TURN {
                self.yaw = self.unit() * std::f32::consts::TAU - std::f32::consts::PI;
                acts.push(Act::Turn { yaw: self.yaw });
            }
            return;
        }
        // Set off, or go on in a new heading; back towards home when it strayed.
        let away = distance(here, self.home);
        let heading = if away > WANDER_TETHER {
            yaw_to(here, self.home) + (self.unit() - 0.5) * std::f32::consts::FRAC_PI_2
        } else {
            self.unit() * std::f32::consts::TAU - std::f32::consts::PI
        };
        self.yaw = heading;
        let velocity = [heading.sin() * WALK_SPEED, 0.0, heading.cos() * WALK_SPEED];
        self.set_motion(now, here, velocity, acts);
        self.state = State::Walk;
    }

    /// One tick of a chase: give up and go home, stop and swing, or run at the target.
    fn chase(
        &mut self,
        now: Instant,
        here: [f32; 3],
        players: &[(u64, [f32; 3])],
        acts: &mut Vec<Act>,
    ) {
        let State::Chase { target } = self.state else {
            return;
        };
        let found = players
            .iter()
            .find(|(entity, _)| *entity == target)
            .map(|(_, at)| *at);
        let Some(at) = found.filter(|_| {
            now.saturating_duration_since(self.engaged) < GIVE_UP
                && distance(here, self.home) <= LEASH_RADIUS
        }) else {
            self.swing = None;
            self.state = State::Return;
            acts.push(Act::State(MobState::GiveUp));
            self.head_for(now, here, self.home, WALK_SPEED, acts);
            return;
        };
        if let Some((lands, on)) = self.swing
            && now >= lands
        {
            self.swing = None;
            if players.iter().any(|(entity, at)| {
                *entity == on
                    && distance(here, *at) <= HIT_REACH
                    && (at[1] - here[1]).abs() <= HIT_HEIGHT
            }) {
                acts.push(Act::Hit { target: on });
            }
        }
        let away = distance(here, at);
        let level = (at[1] - here[1]).abs() <= HIT_HEIGHT;
        if away <= ATTACK_REACH && level && now >= self.next_swing {
            self.face(now, here, at, acts);
            self.next_swing = now + ATTACK_PERIOD;
            self.engaged = now;
            self.swing = Some((now + HIT_DELAY, target));
            acts.push(Act::Swing { target });
            return;
        }
        if away <= CLOSE_IN {
            self.face(now, here, at, acts);
            return;
        }
        let heading = yaw_to(here, at);
        let off = angle_between(heading, self.yaw);
        let due = now.saturating_duration_since(self.steered) >= STEER_PERIOD;
        if !self.moving() || (due && off > STEER_ANGLE) {
            let to = [at[0], self.home[1], at[2]];
            self.head_for(now, here, to, CHASE_SPEED, acts);
        }
    }

    /// Stands at `here` facing `at`: stops if it moves, turns if it faces away.
    fn face(&mut self, now: Instant, here: [f32; 3], at: [f32; 3], acts: &mut Vec<Act>) {
        let yaw = yaw_to(here, at);
        if self.moving() {
            self.yaw = yaw;
            self.set_motion(now, here, [0.0; 3], acts);
        } else if angle_between(yaw, self.yaw) > STEER_ANGLE {
            self.yaw = yaw;
            acts.push(Act::Turn { yaw });
        }
    }

    /// Sets off from `here` towards `to` at `speed`, on the ground plane.
    fn head_for(
        &mut self,
        now: Instant,
        here: [f32; 3],
        to: [f32; 3],
        speed: f32,
        acts: &mut Vec<Act>,
    ) {
        let (dx, dz) = (to[0] - here[0], to[2] - here[2]);
        let length = dx.hypot(dz);
        if length < f32::EPSILON {
            return;
        }
        self.yaw = dx.atan2(dz);
        let velocity = [dx / length * speed, 0.0, dz / length * speed];
        self.set_motion(now, here, velocity, acts);
    }

    fn set_motion(&mut self, now: Instant, at: [f32; 3], velocity: [f32; 3], acts: &mut Vec<Act>) {
        self.origin = at;
        self.velocity = velocity;
        self.since = now;
        self.steered = now;
        self.told_position = now;
        acts.push(Act::Move {
            position: at,
            yaw: self.yaw,
            velocity,
        });
    }

    /// Whether the mob reaches `to` before the next tick, or already passed it (a late tick must
    /// not let it walk on).
    fn arrived(&self, here: [f32; 3], to: [f32; 3]) -> bool {
        let speed = self.velocity[0].hypot(self.velocity[2]);
        let step = speed * TICK.as_secs_f32();
        let ahead = self.velocity[0] * (to[0] - here[0]) + self.velocity[2] * (to[2] - here[2]);
        distance(here, to) <= step.max(0.05) || (self.moving() && ahead <= 0.0)
    }

    /// A number in `[0, 1)`.
    fn unit(&mut self) -> f32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        (x >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// Distance on the ground plane (x, z).
pub(crate) fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (b[0] - a[0]).hypot(b[2] - a[2])
}

fn distance_3d(a: [f32; 3], b: [f32; 3]) -> f32 {
    distance(a, b).hypot(b[1] - a[1])
}

/// The yaw that faces `to` from `from` (0 faces +z, growing towards +x).
pub(crate) fn yaw_to(from: [f32; 3], to: [f32; 3]) -> f32 {
    (to[0] - from[0]).atan2(to[2] - from[2])
}

/// The angle between two yaws, in `[0, pi]`.
pub(crate) fn angle_between(a: f32, b: f32) -> f32 {
    let turn = (a - b).rem_euclid(std::f32::consts::TAU);
    turn.min(std::f32::consts::TAU - turn)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOB: u64 = 200_001;
    const PLAYER: u64 = 113_802;
    const HEALTH: f64 = 1100.0;

    /// A mob born [`WAKE`] before `start`: awake from `start` on.
    fn brain(at: [f32; 3], start: Instant) -> Brain {
        Brain::new(MOB, at, 0.0, HEALTH, start - WAKE)
    }

    #[test]
    fn a_newborn_mob_keeps_still_until_it_wakes() {
        let start = Instant::now();
        let mut brain = Brain::new(MOB, [0.5, 85.0, 0.5], 0.0, HEALTH, start);
        let near = [(PLAYER, [2.5, 85.0, 0.5])];
        assert!(run(&mut brain, start, WAKE.as_secs_f32() - 0.04, &near).is_empty());
        let acts = run(&mut brain, start + WAKE - TICK, 0.08, &near);
        assert_eq!(acts[0].1, Act::State(MobState::Chase { target: PLAYER }));
    }

    fn run(
        brain: &mut Brain,
        from: Instant,
        seconds: f32,
        players: &[(u64, [f32; 3])],
    ) -> Vec<(Duration, Act)> {
        let mut acts = Vec::new();
        let steps = (seconds / TICK.as_secs_f32()).round() as u32;
        for step in 1..=steps {
            let now = from + TICK * step;
            for act in brain.think(now, players) {
                acts.push((now - from, act));
            }
        }
        acts
    }

    fn moves(acts: &[(Duration, Act)]) -> Vec<([f32; 3], [f32; 3])> {
        acts.iter()
            .filter_map(|(_, act)| match act {
                Act::Move {
                    position, velocity, ..
                } => Some((*position, *velocity)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn an_idle_mob_wanders_about_its_home_at_the_walking_speed() {
        let start = Instant::now();
        let home = [10.5, 85.0, 20.5];
        let mut brain = brain(home, start);
        let acts = run(&mut brain, start, 300.0, &[]);
        let moves = moves(&acts);
        assert!(moves.len() >= 20, "{} moves in five minutes", moves.len());
        for (position, velocity) in &moves {
            assert!(distance(*position, home) <= WANDER_TETHER + 3.0 * WALK_SPEED * 1.4);
            assert_eq!(position[1], home[1]);
            if *velocity != [0.0; 3] {
                assert!((velocity[0].hypot(velocity[2]) - WALK_SPEED).abs() < 1e-3);
                assert_eq!(velocity[1], 0.0);
            }
        }
        // Walks get positions on the way, and some thinks only turn the mob.
        assert!(
            acts.iter()
                .any(|(_, act)| matches!(act, Act::Position { .. }))
        );
        assert!(acts.iter().any(|(_, act)| matches!(act, Act::Turn { .. })));
        assert!(
            !acts
                .iter()
                .any(|(_, act)| matches!(act, Act::Swing { .. } | Act::State(_)))
        );
    }

    #[test]
    fn a_near_player_is_chased_swung_at_and_hit() {
        let start = Instant::now();
        let mut brain = brain([0.5, 85.0, 0.5], start);
        let player = [8.5, 86.0, 0.5];
        let acts = run(&mut brain, start, 6.0, &[(PLAYER, player)]);
        assert_eq!(acts[0].1, Act::State(MobState::Chase { target: PLAYER }));
        let Act::Move { yaw, velocity, .. } = &acts[1].1 else {
            panic!("the chase starts with a move: {:?}", acts[1]);
        };
        assert!((yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-3, "faces +x");
        assert!((velocity[0] - CHASE_SPEED).abs() < 1e-3);
        let swings: Vec<Duration> = acts
            .iter()
            .filter(|(_, act)| *act == Act::Swing { target: PLAYER })
            .map(|(at, _)| *at)
            .collect();
        let hits: Vec<Duration> = acts
            .iter()
            .filter(|(_, act)| *act == Act::Hit { target: PLAYER })
            .map(|(at, _)| *at)
            .collect();
        assert!(swings.len() >= 3, "{swings:?}");
        for pair in swings.windows(2) {
            assert!(pair[1] - pair[0] >= ATTACK_PERIOD);
        }
        for (swing, hit) in swings.iter().zip(&hits) {
            assert!(*hit - *swing >= HIT_DELAY && *hit - *swing < HIT_DELAY + TICK * 2);
        }
        // A mob that keeps swinging keeps fighting past the give-up time.
        assert_eq!(brain.target(), Some(PLAYER));
        let here = brain.position(start + Duration::from_secs(6));
        assert!(distance(here, player) <= CLOSE_IN);
        assert!(!brain.moving());
    }

    #[test]
    fn a_dodged_swing_does_not_hit() {
        let start = Instant::now();
        let mut brain = brain([0.5, 85.0, 0.5], start);
        let near = [1.5, 85.0, 0.5];
        let acts = run(&mut brain, start, 0.08, &[(PLAYER, near)]);
        assert!(
            acts.iter()
                .any(|(_, act)| *act == Act::Swing { target: PLAYER })
        );
        // The player steps away before the swing lands.
        let far = [5.5, 85.0, 0.5];
        let acts = run(&mut brain, start + TICK * 2, 0.4, &[(PLAYER, far)]);
        assert!(!acts.iter().any(|(_, act)| matches!(act, Act::Hit { .. })));
    }

    #[test]
    fn an_unreached_player_is_given_up_after_five_seconds_and_the_mob_walks_home() {
        let start = Instant::now();
        let home = [0.5, 85.0, 0.5];
        let mut brain = brain(home, start);
        let mut now = start;
        // The player stands on a ledge out of the mob's reach: it runs below and waits.
        let player = [6.0, 90.0, 0.5];
        let mut acts = Vec::new();
        while brain.target().is_some() || now == start {
            now += TICK;
            acts.extend(brain.think(now, &[(PLAYER, player)]));
            assert!(now - start < Duration::from_secs(7));
        }
        let gave_up = now - start;
        assert!(
            gave_up >= GIVE_UP && gave_up < GIVE_UP + TICK * 3,
            "{gave_up:?}"
        );
        assert!(!acts.iter().any(|act| matches!(act, Act::Swing { .. })));
        assert!(acts.contains(&Act::State(MobState::GiveUp)));
        // Home it goes at the walking speed, ignoring a player right beside it, and stands there.
        let beside = brain.position(now);
        let way = run(&mut brain, now, 1.0, &[(PLAYER, beside)]);
        assert!(
            !way.iter().any(|(_, act)| matches!(
                act,
                Act::Swing { .. } | Act::State(MobState::Chase { .. })
            ))
        );
        let back = run(&mut brain, now + Duration::from_secs(1), 25.0, &[]);
        let moves = moves(&back);
        let stop = moves.iter().find(|(_, velocity)| *velocity == [0.0; 3]);
        assert_eq!(stop, Some(&(home, [0.0; 3])));
        assert!(
            back.iter()
                .any(|(_, act)| *act == Act::State(MobState::Idle))
        );
        assert!(!back.iter().any(|(_, act)| matches!(act, Act::Swing { .. })));
    }

    #[test]
    fn hits_provoke_a_mob_wear_it_down_and_kill_it() {
        let start = Instant::now();
        let mut brain = brain([0.5, 85.0, 0.5], start);
        let far = [20.5, 85.0, 0.5];
        assert!(run(&mut brain, start, 1.0, &[(PLAYER, far)]).is_empty());
        let now = start + Duration::from_secs(1);
        let first = brain.hurt(400.0, PLAYER, now).unwrap();
        assert_eq!(
            first,
            Hurt {
                health: 700.0,
                died: false,
                provoked: true
            }
        );
        assert_eq!(brain.target(), Some(PLAYER));
        let acts = brain.think(now + TICK, &[(PLAYER, far)]);
        assert!(matches!(acts[..], [Act::Move { .. }]), "{acts:?}");
        assert!(!brain.hurt(400.0, PLAYER, now + TICK).unwrap().provoked);
        let last = brain.hurt(400.0, PLAYER, now + TICK * 2).unwrap();
        assert!(last.died && last.health == 0.0);
        assert!(brain.dead() && !brain.moving());
        assert_eq!(brain.hurt(1.0, PLAYER, now + TICK * 3), None);
        assert!(brain.think(now + TICK * 4, &[(PLAYER, far)]).is_empty());
    }

    #[test]
    fn a_hurt_mob_that_gave_up_is_whole_again_at_home() {
        let start = Instant::now();
        let home = [0.5, 85.0, 0.5];
        let mut brain = brain(home, start);
        brain.hurt(100.0, PLAYER, start).unwrap();
        // The attacker is gone: the mob gives up at once and walks the few steps it made home.
        let acts = run(&mut brain, start, 10.0, &[]);
        assert!(acts.contains(&(TICK, Act::State(MobState::GiveUp))));
        assert!(
            acts.iter()
                .any(|(_, act)| *act == Act::Healed { health: HEALTH })
        );
        assert_eq!(brain.health(), HEALTH);
    }

    #[test]
    fn a_late_tick_does_not_let_a_returning_mob_walk_past_home() {
        let start = Instant::now();
        let home = [0.5, 85.0, 0.5];
        let mut brain = brain(home, start);
        // It runs at a player for 0.3 s (2 blocks), the player goes, and it walks back...
        brain.think(start + TICK, &[(PLAYER, [8.5, 85.0, 0.5])]);
        let gone = start + TICK + Duration::from_millis(300);
        let acts = brain.think(gone, &[]);
        assert!(acts.contains(&Act::State(MobState::GiveUp)), "{acts:?}");
        // ...and the store thread stalls past the moment it gets home.
        let late = gone + Duration::from_secs(3);
        let acts = brain.think(late, &[]);
        assert!(acts.contains(&Act::State(MobState::Idle)), "{acts:?}");
        assert_eq!(brain.position(late), home);
        assert!(!brain.moving());
    }

    #[test]
    fn mobs_wander_their_own_ways() {
        let start = Instant::now();
        let first = |entity: u64| {
            let mut brain = Brain::new(entity, [0.5, 85.0, 0.5], 0.0, HEALTH, start);
            run(&mut brain, start, 30.0, &[])
                .into_iter()
                .find_map(|(at, act)| matches!(act, Act::Move { .. }).then_some((at, act)))
        };
        assert_ne!(first(MOB), first(MOB + 2));
        assert_eq!(first(MOB), first(MOB));
    }
}
