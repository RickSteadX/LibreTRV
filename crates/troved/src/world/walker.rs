//! How a client moves a player it does not own, and a walker that moves by the same rules, for the
//! puppets ([`super::puppets`]).
//!
//! A client simulates every other player itself (FACT, docs/research/s10-remote-player-motion.md
//! sections 3 and 4): each frame its motion step turns the player's locomotion state into an input
//! direction, turns that by the player's facing, speeds the player up toward its walking speed,
//! slows it by friction, pulls it down by its gravity and sweeps its collision box against the
//! blocks, climbing a step of a block and stepping down one. The messages only set the inputs and
//! correct the result: the locomotion state (from the relayed movement keys) sets the direction,
//! `SetRotationLocal` the facing, at once for a player on foot, `SetVelocity` the velocity, and the
//! transform the position, where an error under 3 blocks is drawn as a short slide and a larger
//! one as a jump.
//!
//! A [`Walker`] moves by that step over a world's blocks ([`Terrain`]: the cells the world shows
//! its players, [`super::host::WorldHost::walk`]), with the gravity and collision box troved gives
//! every player ([`crate::world::content::PLAYER_GRAVITY`], [`PLAYER_BOUNDS`]). A puppet whose
//! keys, facing and jumps reach the client when the puppet uses them, in order, then moves on the
//! client as it moves in troved, a latency later, and its transforms only correct a little drift
//! (section 6 there). The model of the client in this module's tests corrects such a puppet by a
//! few hundredths of a block when it follows a player in circles, in small steps, walking and
//! stopping, up and down stairs, off a ledge and up a wall it has to jump. A [`Pilot`] steers a
//! walker as a player steers: forward held toward a goal, let go where the slide ends at the stop,
//! set off again only when the goal has moved a step away, a facing changed only when it is more
//! than [`TURN_STEP`] off, and a jump when a block too high to step onto stops it.

use tokio::time::Instant;

use crate::world::content::{PLAYER_BOUNDS, PLAYER_GRAVITY};

/// How fast a player on the ground speeds up, in blocks per second squared: the acceleration of
/// every block type but two kinds (FACT, `FUN_140557ff0`, `FUN_1408d7570`). OBSERVED: 218 of 343
/// starts in the official relay went 4.9 and then 7.9 blocks per second over the server's first
/// two 40.7 ms ticks (s10 section 5).
pub(crate) const ACCELERATION: f32 = 120.0;

/// How fast a player on the ground slows by friction, in blocks per second squared (FACT,
/// `FUN_1408d7360`, `FUN_1408d74d0`). OBSERVED: 233 of 339 stops in the official relay fell by 1.4
/// to 2.3 blocks per second a tick, 45 × 0.0407 = 1.83 (s10 section 5).
pub(crate) const FRICTION: f32 = 45.0;

/// How fast a player in the air speeds up, in blocks per second squared (FACT, `FUN_1408d7570`'s
/// default for a player off the ground).
const AIR_ACCELERATION: f32 = 35.0;

/// How fast a player in the air slows, in blocks per second squared (FACT, `FUN_1408d74d0`).
const AIR_FRICTION: f32 = 5.0;

/// The fastest fall, in blocks per second (FACT, `FUN_140775ce0`'s default, -30; OBSERVED as the
/// fastest players' `SetVelocity`, 16 times exactly).
const FALL_LIMIT: f32 = -30.0;

/// A jump's upward speed, in blocks per second: the first `SetVelocity` after a relayed
/// `BeginJumpWithId`, in its frame, held 10.1 in 683 of the 830 jumps of the hub capture
/// (OBSERVED, s10 section 5); under [`PLAYER_GRAVITY`] a jump rises 1.76 blocks.
pub(crate) const JUMP_SPEED: f32 = 10.1;

/// How high a step a player climbs as it walks into it, in blocks: the client lifts the box by
/// 1.00001, moves it on and sets it down on what it finds (FACT, `FUN_1408d8420`).
const STEP_UP: f32 = 1.000_01;

/// How far a player that walks off an edge is set down instead of falling, in blocks (FACT,
/// `FUN_1408d82b0`).
const STEP_DOWN: f32 = 1.01;

/// The client climbs or steps down at most once in this long, in seconds (FACT, both functions).
const STEP_GAP: f32 = 0.02;

/// The client climbs only a move whose slope is below 30° (FACT, `FUN_1408d8420`): tan 30°.
const STEP_SLOPE: f32 = 0.577_350_3;

/// The least blocked move the client climbs for, in blocks (FACT, `FUN_1408d8420`'s 1e-6 squared).
const STEP_REST: f32 = 0.001;

/// The least turn a [`Pilot`] makes, in radians: 5°, the turn below which the official server
/// tells no one of a player's new facing (FACT, `FUN_1408fa5e0`).
pub(crate) const TURN_STEP: f32 = 0.087_266_46;

/// Shortest time between two jumps of a pilot that a block keeps stopping, in seconds; ours.
const JUMP_AGAIN: f32 = 0.8;

/// Longest frame of a walker's simulation, in seconds; ours: a client frame at 120 frames a second.
const FRAME: f32 = 1.0 / 120.0;

/// Longest time a walker is moved on at once, in seconds; ours: a stall of the puppet's task moves
/// it no further than this.
const LONGEST_ADVANCE: f32 = 1.0;

/// A speed at or below this, in blocks per second, is standing (FACT: the client's friction leaves
/// a speed this small alone, `FUN_1408d7360`).
const STANDING: f32 = 0.001;

/// Nearer than this to its goal, in blocks, a pilot lets go of forward and no longer turns
/// toward it; ours: so that it neither walks past a goal it set off for from close by nor spins on
/// the spot.
const NEAR: f32 = 0.5;

/// A little play at a block's face, in blocks; ours: a box resting on a face does not count the
/// cell beyond it as one it is in.
const SKIN: f32 = 1e-4;

/// What a walker moves through: the blocks of a world.
pub(crate) trait Terrain {
    /// Whether the block in `cell` stops a player, as the client's collision decides
    /// ([`trove_world::block_kinds::collides`]).
    fn solid(&self, cell: [i32; 3]) -> bool;
}

/// -1, 0 or 1, as the client reads a sign (0 for both zeros).
fn sign(value: f32) -> i8 {
    if value > 0.0 {
        1
    } else if value < 0.0 {
        -1
    } else {
        0
    }
}

/// One axis of the client's speeding up (FACT, `FUN_1408d6ec0`): the velocity `current` moved by
/// `delta` toward `limit`. Along `delta` it grows to `limit` at most, or keeps a larger speed it
/// already had; against it, it slows by `delta`, and past zero it grows along `delta` up to
/// `limit`. With no `delta` it stays.
fn approach(current: f32, delta: f32, limit: f32) -> f32 {
    let along = f32::from(sign(delta));
    if sign(current) == sign(delta) {
        return along * (current.abs() + delta.abs()).min(current.abs().max(limit.abs()));
    }
    let sum = current + delta;
    if sign(sum) == sign(current) {
        return sum;
    }
    along * sum.abs().min(limit.abs())
}

/// A box standing on `feet`: its least and greatest corners, [`PLAYER_BOUNDS`] wide and tall,
/// as the client puts a player's box on its position (FACT, `FUN_1405f28e0`).
fn player_box(feet: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let [width, height, depth] = PLAYER_BOUNDS;
    (
        [feet[0] - width / 2.0, feet[1], feet[2] - depth / 2.0],
        [
            feet[0] + width / 2.0,
            feet[1] + height,
            feet[2] + depth / 2.0,
        ],
    )
}

/// The cells from `low` to `high` on one axis.
fn span(low: f32, high: f32) -> std::ops::RangeInclusive<i32> {
    ((low + SKIN).floor() as i32)..=((high - SKIN).floor() as i32)
}

/// Whether any cell the box covers stops a player.
fn overlaps((low, high): ([f32; 3], [f32; 3]), terrain: &impl Terrain) -> bool {
    span(low[0], high[0]).any(|x| {
        span(low[1], high[1]).any(|y| span(low[2], high[2]).any(|z| terrain.solid([x, y, z])))
    })
}

/// How far the box moves along `axis` by `delta` before a block stops it, and whether one did.
/// Only the cells the box moves into count, so a box that touches a block's face slides along it.
fn sweep(
    (low, high): ([f32; 3], [f32; 3]),
    axis: usize,
    delta: f32,
    terrain: &impl Terrain,
) -> (f32, bool) {
    if delta == 0.0 {
        return (0.0, false);
    }
    let (a, b) = match axis {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    };
    let stops = |at: i32| {
        span(low[a], high[a]).any(|i| {
            span(low[b], high[b]).any(|j| {
                let mut cell = [0; 3];
                cell[axis] = at;
                cell[a] = i;
                cell[b] = j;
                terrain.solid(cell)
            })
        })
    };
    if delta > 0.0 {
        let first = (high[axis] - SKIN).floor() as i32 + 1;
        let last = (high[axis] + delta - SKIN).floor() as i32;
        for at in first..=last {
            if stops(at) {
                return ((at as f32 - high[axis]).clamp(0.0, delta), true);
            }
        }
    } else {
        let first = (low[axis] + SKIN).floor() as i32 - 1;
        let last = (low[axis] + delta + SKIN).floor() as i32;
        for at in (last..=first).rev() {
            if stops(at) {
                return (((at + 1) as f32 - low[axis]).clamp(delta, 0.0), true);
            }
        }
    }
    (delta, false)
}

/// A player moving over a world's blocks by the client's motion step (module docs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Walker {
    /// Where it stands: the middle of its box's floor.
    pub(crate) position: [f32; 3],
    /// Its velocity, in blocks per second.
    pub(crate) velocity: [f32; 3],
    /// Its facing, in radians: forward takes it along `(sin yaw, 0, cos yaw)`, as the client turns
    /// a player's input by its facing (FACT, `FUN_1408d75f0`).
    pub(crate) yaw: f32,
    /// Whether it holds forward: the movement keys 1, locomotion state 2.
    pub(crate) forward: bool,
    /// Its walking speed, in blocks per second: its MovementSpeed × 0.1 (FACT, `FUN_140775c10`).
    pub(crate) speed: f32,
    /// Whether it stood on a block after its last frame, the client's on-ground flag (FACT, set
    /// from the collision in `FUN_1408d7cd0`): the ground's acceleration and friction then apply.
    pub(crate) grounded: bool,
    /// Whether a block it could not climb took most of its move in its last frame.
    pub(crate) blocked: bool,
    /// Seconds since it last climbed or stepped down ([`STEP_GAP`]).
    since_step: f32,
    /// Seconds since it last jumped.
    since_jump: f32,
}

impl Walker {
    /// A walker at `position`, walking at `speed`, that has yet to find the ground.
    pub(crate) fn new(position: [f32; 3], speed: f32) -> Self {
        Self {
            position,
            velocity: [0.0; 3],
            yaw: 0.0,
            forward: false,
            speed,
            grounded: false,
            blocked: false,
            since_step: STEP_GAP,
            since_jump: JUMP_AGAIN,
        }
    }

    /// Moves it on by `seconds` ([`LONGEST_ADVANCE`] at most) over `terrain`, in frames of at most
    /// [`FRAME`].
    pub(crate) fn advance(&mut self, seconds: f32, terrain: &impl Terrain) {
        if !seconds.is_finite() || seconds <= 0.0 {
            return;
        }
        let seconds = seconds.min(LONGEST_ADVANCE);
        let frames = (seconds / FRAME).ceil().max(1.0);
        let step = seconds / frames;
        for _ in 0..frames as u32 {
            self.frame(step, terrain);
        }
    }

    /// One frame of the client's motion step (FACT, `FUN_1408d8d90`): friction, then speeding up
    /// along its facing while it holds forward, gravity, then the move against the blocks with its
    /// climb and its step down; the velocity is then what was moved, as the client keeps it
    /// (`FUN_1408d7cd0`, `FUN_1408d70d0`).
    fn frame(&mut self, dt: f32, terrain: &impl Terrain) {
        self.since_step += dt;
        self.since_jump += dt;
        let (acceleration, friction) = if self.grounded {
            (ACCELERATION, FRICTION)
        } else {
            (AIR_ACCELERATION, AIR_FRICTION)
        };
        let [mut vx, vy, mut vz] = self.velocity;
        let speed = vx.hypot(vz);
        if speed > STANDING {
            let drop = friction * dt;
            if drop >= speed {
                (vx, vz) = (0.0, 0.0);
            } else {
                vx -= vx / speed * drop;
                vz -= vz / speed * drop;
            }
        }
        let (dx, dz) = if self.forward {
            (self.yaw.sin(), self.yaw.cos())
        } else {
            (0.0, 0.0)
        };
        vx = approach(vx, dx * acceleration * dt, dx * self.speed);
        vz = approach(vz, dz * acceleration * dt, dz * self.speed);
        let vy = (vy + PLAYER_GRAVITY * dt).max(FALL_LIMIT);
        let want = [vx * dt, vy * dt, vz * dt];

        let start = self.position;
        let mut at = start;
        let (fall, hit_y) = sweep(player_box(at), 1, want[1], terrain);
        at[1] += fall;
        let (along_x, hit_x) = sweep(player_box(at), 0, want[0], terrain);
        at[0] += along_x;
        let (along_z, hit_z) = sweep(player_box(at), 2, want[2], terrain);
        at[2] += along_z;
        let mut moved = [along_x, fall, along_z];
        let mut landed = hit_y && want[1] < 0.0;
        self.blocked = false;

        let rest = [want[0] - along_x, want[2] - along_z];
        let climbing = want[1] < STEP_SLOPE * want[0].hypot(want[2]);
        let mut stepped = false;
        if (hit_x || hit_z) && rest[0].hypot(rest[1]) > STEP_REST {
            if self.since_step > STEP_GAP
                && climbing
                && let Some(onto) = climb(at, rest, terrain)
            {
                moved[0] += onto[0] - at[0];
                moved[2] += onto[2] - at[2];
                at = onto;
                landed = true;
                stepped = true;
                self.since_step = 0.0;
            }
            // Sliding along a wall is not being stopped by it: only a block that takes most of the
            // move counts.
            let wanted = want[0].hypot(want[2]);
            self.blocked = !stepped && self.forward && moved[0].hypot(moved[2]) < wanted / 2.0;
        }
        if !stepped && !landed && self.grounded && want[1] < 0.0 && self.since_step > STEP_GAP {
            let (drop, found) = sweep(player_box(at), 1, -STEP_DOWN, terrain);
            if found {
                at[1] += drop;
                landed = true;
                self.since_step = 0.0;
            }
        }
        self.position = at;
        self.velocity = moved.map(|moved| moved / dt);
        if stepped {
            // The client keeps the vertical move of the frame's own sweep, not the step's.
            self.velocity[1] = fall / dt;
        }
        self.grounded = landed;
    }

    /// Jumps when it stands: its upward speed becomes [`JUMP_SPEED`]; `true` when it jumped.
    pub(crate) fn jump(&mut self) -> bool {
        if !self.grounded {
            return false;
        }
        self.velocity[1] = JUMP_SPEED;
        self.grounded = false;
        self.since_jump = 0.0;
        true
    }

    /// How fast it moves on the ground plane, in blocks per second.
    pub(crate) fn speed_now(&self) -> f32 {
        self.velocity[0].hypot(self.velocity[2])
    }

    /// Whether it stands on the ground without moving.
    pub(crate) fn is_still(&self) -> bool {
        self.grounded && self.speed_now() <= STANDING && self.velocity[1].abs() <= STANDING
    }

    /// How far it slides on the ground from its speed once it lets go of forward, in blocks.
    pub(crate) fn braking_distance(&self) -> f32 {
        let speed = self.speed_now();
        speed * speed / (2.0 * FRICTION)
    }
}

/// Where a box stopped at `at` by a block ends up when it climbs onto it, moving on by `rest` on
/// the ground plane, as the client climbs (FACT, `FUN_1408d8420`): lifted by [`STEP_UP`] where
/// nothing is above it, moved on without touching a block, and set down on one; `None` when it
/// cannot.
fn climb(at: [f32; 3], rest: [f32; 2], terrain: &impl Terrain) -> Option<[f32; 3]> {
    let mut up = [at[0], at[1] + STEP_UP, at[2]];
    if overlaps(player_box(up), terrain) {
        return None;
    }
    let (along_x, hit_x) = sweep(player_box(up), 0, rest[0], terrain);
    up[0] += along_x;
    let (along_z, hit_z) = sweep(player_box(up), 2, rest[1], terrain);
    up[2] += along_z;
    if hit_x || hit_z {
        return None;
    }
    let (down, found) = sweep(player_box(up), 1, -STEP_UP, terrain);
    found.then_some([up[0], up[1] + down, up[2]])
}

/// What the others must be told of a [`Pilot`]'s inputs, at once and in one frame.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct Inputs {
    /// A new facing.
    pub(crate) yaw: Option<f32>,
    /// Forward taken or let go.
    pub(crate) forward: Option<bool>,
    /// A jump.
    pub(crate) jump: bool,
}

/// A walker steered as a player steers (module docs), looked at every `period`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pilot {
    pub(crate) walker: Walker,
    /// How long until it steers again, in seconds: it lets go of forward that much early, half of
    /// it, so that its stop falls around the goal's.
    period: f32,
    /// When the walker was last moved on.
    at: Instant,
}

impl Pilot {
    pub(crate) fn new(walker: Walker, period: f32, now: Instant) -> Self {
        Self {
            walker,
            period,
            at: now,
        }
    }

    /// The seconds from when its walker was last moved on to `now`, the time it is now moved on
    /// to: the caller moves it ([`Walker::advance`]) over its world's blocks.
    pub(crate) fn elapse(&mut self, now: Instant) -> f32 {
        let seconds = now.saturating_duration_since(self.at).as_secs_f32();
        self.at = self.at.max(now);
        seconds
    }

    /// Steers toward `goal` to stop `stop` short of it on the ground plane: forward held while it
    /// is further, let go where its slide ends there (or on the goal, within [`NEAR`]), and taken
    /// again only when the goal is more than `slack` beyond the stop, counted from where a slide
    /// ends; while it walks it turns toward the goal, and jumps when a block too high to climb
    /// stops it.
    pub(crate) fn steer(&mut self, goal: [f32; 3], stop: f32, slack: f32) -> Inputs {
        let [x, _, z] = self.walker.position;
        let (dx, dz) = (goal[0] - x, goal[2] - z);
        let away = dx.hypot(dz);
        let left = away - stop;
        let mut inputs = Inputs::default();
        if self.walker.forward {
            let ahead = self.walker.speed_now() * self.period / 2.0;
            if left <= self.walker.braking_distance() + ahead || away <= NEAR {
                inputs.forward = self.press(false);
            } else {
                inputs.yaw = self.face(dx.atan2(dz), TURN_STEP);
                if self.walker.blocked && self.walker.since_jump > JUMP_AGAIN {
                    inputs.jump = self.walker.jump();
                }
            }
        } else if left - self.walker.braking_distance() > slack {
            // Sliding, it counts from where the slide ends.
            inputs.yaw = self.face(dx.atan2(dz), TURN_STEP);
            inputs.forward = self.press(true);
        }
        inputs
    }

    /// Turns to `yaw` when it is more than `least` off its facing, or with `least` 0 when it is
    /// another facing at all; the turn, if made.
    pub(crate) fn face(&mut self, yaw: f32, least: f32) -> Option<f32> {
        if !yaw.is_finite() {
            return None;
        }
        let off = (yaw - self.walker.yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
            - std::f32::consts::PI;
        let turns = if least > 0.0 {
            off.abs() > least
        } else {
            yaw.to_bits() != self.walker.yaw.to_bits()
        };
        if !turns {
            return None;
        }
        self.walker.yaw = yaw;
        Some(yaw)
    }

    /// Turns toward `at` when it is more than `least` off and not on the spot; the turn, if made.
    pub(crate) fn face_towards(&mut self, at: [f32; 3], least: f32) -> Option<f32> {
        let [x, _, z] = self.walker.position;
        let (dx, dz) = (at[0] - x, at[2] - z);
        if dx.hypot(dz) <= NEAR {
            return None;
        }
        self.face(dx.atan2(dz), least)
    }

    /// Lets go of forward: it slides to a stop.
    pub(crate) fn release(&mut self) -> Inputs {
        Inputs {
            forward: self.press(false),
            ..Inputs::default()
        }
    }

    /// Stops it where it is, its speed on the ground plane gone at once (a teleport); forward let
    /// go.
    pub(crate) fn halt(&mut self) -> Inputs {
        self.walker.velocity[0] = 0.0;
        self.walker.velocity[2] = 0.0;
        self.release()
    }

    /// Whether it let go of forward and stands.
    pub(crate) fn stands(&self) -> bool {
        !self.walker.forward && self.walker.is_still()
    }

    /// Takes or lets go of forward; the change, if any.
    fn press(&mut self, forward: bool) -> Option<bool> {
        (self.walker.forward != forward).then(|| {
            self.walker.forward = forward;
            forward
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::time::Duration;

    use super::*;

    const SPEED: f32 = 8.0;

    /// The ground in the tests: every cell below `height(x, z)` is solid.
    struct Ground<F: Fn(i32, i32) -> i32>(F);

    impl<F: Fn(i32, i32) -> i32> Terrain for Ground<F> {
        fn solid(&self, [x, y, z]: [i32; 3]) -> bool {
            y < (self.0)(x, z)
        }
    }

    /// Flat ground whose top is at height 10.
    fn flat() -> Ground<impl Fn(i32, i32) -> i32> {
        Ground(|_, _| 10)
    }

    fn close(a: f32, b: f32, within: f32) -> bool {
        (a - b).abs() <= within
    }

    /// A walker standing on the flat ground at `x`, `z`.
    fn standing(x: f32, z: f32, speed: f32) -> Walker {
        let mut walker = Walker::new([x, 10.0, z], speed);
        walker.advance(0.05, &flat());
        assert!(walker.grounded && walker.is_still(), "{walker:?}");
        walker
    }

    #[test]
    fn approach_follows_the_clients_three_cases() {
        // Along the push: it grows by it up to the limit, or keeps a larger speed.
        assert_eq!(approach(3.0, 2.0, 8.0), 5.0);
        assert_eq!(approach(7.0, 2.0, 8.0), 8.0);
        assert_eq!(approach(9.0, 2.0, 8.0), 9.0);
        assert_eq!(approach(-3.0, -2.0, -8.0), -5.0);
        // Against it: it slows, and past zero it grows along the push up to the limit.
        assert_eq!(approach(3.0, -2.0, -8.0), 1.0);
        assert_eq!(approach(1.0, -2.0, -8.0), -1.0);
        assert_eq!(approach(1.0, -12.0, -8.0), -8.0);
        // From rest, and with no push at all.
        assert_eq!(approach(0.0, 2.0, 8.0), 2.0);
        assert_eq!(approach(0.0, 12.0, 8.0), 8.0);
        assert_eq!(approach(5.0, 0.0, 0.0), 5.0);
        assert_eq!(approach(0.0, 0.0, 0.0), 0.0);
    }

    #[test]
    fn a_walker_on_the_servers_tick_speeds_up_and_stops_as_the_official_relay_showed() {
        // The official server stepped every 40.7 ms: 4.9 then 7.9 blocks/s from a stop (5 and 8,
        // OBSERVED), and its stops fell by 1.83 a tick (OBSERVED 7, 5.5, 3.5, 1.5 before the 0).
        let tick = 0.0407;
        let mut walker = standing(0.5, 0.5, 11.0);
        walker.forward = true;
        walker.frame(tick, &flat());
        assert!(close(walker.speed_now(), 4.88, 0.01), "{walker:?}");
        walker.frame(tick, &flat());
        assert!(close(walker.speed_now(), 7.93, 0.01), "{walker:?}");
        walker.frame(tick, &flat());
        assert!(close(walker.speed_now(), 10.98, 0.01), "{walker:?}");
        walker.frame(tick, &flat());
        assert!(close(walker.speed_now(), 11.0, 1e-4), "{walker:?}");
        walker.forward = false;
        let mut speeds = Vec::new();
        while !walker.is_still() {
            walker.frame(tick, &flat());
            speeds.push(walker.speed_now());
        }
        let expected = [9.17, 7.34, 5.51, 3.67, 1.84, 0.01, 0.0];
        assert_eq!(speeds.len(), expected.len(), "{speeds:?}");
        for (speed, expected) in speeds.iter().zip(expected) {
            assert!(close(*speed, expected, 0.02), "{speeds:?}");
        }
        // All the while on the ground, the height unchanged.
        assert_eq!(walker.position[1], 10.0);
    }

    #[test]
    fn a_walker_reaches_its_speed_in_a_ninth_of_a_second_and_slides_most_of_a_block() {
        let mut walker = standing(0.5, 0.5, SPEED);
        walker.forward = true;
        let mut seconds = 0.0;
        while walker.speed_now() < SPEED - 1e-4 {
            walker.advance(FRAME, &flat());
            seconds += FRAME;
        }
        // 8 / (120 - 45) = 0.107 s, over 0.43 blocks in continuous time; the frames add up to
        // one frame more at full speed, 0.07 blocks.
        assert!(close(seconds, 0.107, 0.01), "{seconds}");
        assert!(close(walker.position[2] - 0.5, 0.47, 0.05), "{walker:?}");
        let braking = walker.braking_distance();
        assert!(close(braking, 0.711, 0.001), "{braking}");
        let from = walker.position[2];
        walker.forward = false;
        let mut sliding = 0.0;
        while !walker.is_still() {
            walker.advance(FRAME, &flat());
            sliding += FRAME;
        }
        assert!(close(sliding, 0.178, 0.01), "{sliding}");
        assert!(
            close(walker.position[2] - from, braking, 0.04),
            "{walker:?}"
        );
        // Sideways stays sideways: facing +x it walks along +x at its speed.
        let mut walker = standing(0.5, 0.5, SPEED);
        walker.yaw = std::f32::consts::FRAC_PI_2;
        walker.forward = true;
        walker.advance(1.0, &flat());
        assert!(close(walker.velocity[0], SPEED, 1e-4), "{walker:?}");
        assert!(close(walker.velocity[2], 0.0, 1e-4), "{walker:?}");
        // Diagonally its speed is its speed too.
        walker.yaw = std::f32::consts::FRAC_PI_4;
        walker.advance(1.0, &flat());
        assert!(close(walker.speed_now(), SPEED, 1e-3), "{walker:?}");
    }

    #[test]
    fn a_walker_falls_lands_jumps_climbs_steps_down_and_stops_at_walls() {
        // It falls at the players' gravity, never faster than 30 blocks/s, and lands on a block's
        // top: from 20 blocks up it lands after 1.18 s in continuous time (the limit reached after
        // 1.03 s and 15.5 blocks, the last 4.5 blocks at the limit).
        let mut walker = Walker::new([0.5, 30.0, 0.5], SPEED);
        let mut seconds = 0.0;
        let mut fastest = 0.0f32;
        while !walker.grounded {
            walker.advance(FRAME, &flat());
            seconds += FRAME;
            fastest = fastest.min(walker.velocity[1]);
        }
        assert_eq!(walker.position[1], 10.0);
        assert!(close(fastest, -30.0, 0.3), "{fastest}");
        assert!(close(seconds, 1.18, 0.02), "{seconds}");
        walker.advance(FRAME, &flat());
        assert!(walker.is_still(), "{walker:?}");
        // A jump rises 1.76 blocks and comes back down in 0.7 s.
        assert!(walker.jump());
        assert!(!walker.jump(), "no jump in the air");
        let (mut highest, mut airborne) = (0.0f32, 0.0);
        while !walker.grounded {
            walker.advance(FRAME, &flat());
            airborne += FRAME;
            highest = highest.max(walker.position[1] - 10.0);
        }
        assert!(close(highest, 1.76, 0.05), "{highest}");
        assert!(close(airborne, 0.70, 0.02), "{airborne}");

        // Stairs: a block higher every two blocks along +x from x = 2. Walking along them it
        // climbs each step without jumping.
        let stairs = Ground(|x, _| 10 + (x - 2).clamp(0, 10) / 2);
        let mut walker = Walker::new([0.5, 10.0, 0.5], SPEED);
        walker.yaw = std::f32::consts::FRAC_PI_2;
        walker.forward = true;
        walker.advance(1.0, &stairs);
        for _ in 0..12 {
            walker.advance(0.1, &stairs);
            assert!(!walker.blocked, "{walker:?}");
        }
        assert!(walker.position[0] > 12.0, "{walker:?}");
        assert_eq!(walker.position[1], 15.0);
        // Down them again it steps down each one, never in the air for long.
        walker.yaw = -std::f32::consts::FRAC_PI_2;
        let mut aloft = 0;
        for _ in 0..300 {
            walker.advance(FRAME, &stairs);
            aloft += usize::from(!walker.grounded);
        }
        assert!(walker.position[0] < 2.0, "{walker:?}");
        assert_eq!(walker.position[1], 10.0);
        assert!(aloft < 10, "{aloft} frames off the ground");

        // Along a wall it slides, not blocked.
        let side = Ground(|x, _| if x >= 3 { 12 } else { 10 });
        let mut walker = Walker::new([2.5, 10.0, 0.5], SPEED);
        walker.yaw = 0.3;
        walker.forward = true;
        walker.advance(1.0, &side);
        assert!(!walker.blocked && walker.speed_now() > 7.0, "{walker:?}");
        // A wall two blocks high stops it, and it is blocked; a jump takes it up.
        let wall = Ground(|x, _| if x >= 3 { 12 } else { 10 });
        let mut walker = Walker::new([0.5, 10.0, 0.5], SPEED);
        walker.yaw = std::f32::consts::FRAC_PI_2;
        walker.forward = true;
        walker.advance(1.0, &wall);
        assert!(walker.blocked, "{walker:?}");
        assert!(close(
            walker.position[0],
            3.0 - PLAYER_BOUNDS[0] / 2.0,
            1e-3
        ));
        assert!(walker.jump());
        walker.advance(1.0, &wall);
        assert_eq!(walker.position[1], 12.0);
        assert!(walker.position[0] > 4.0 && walker.grounded, "{walker:?}");

        // Off a ledge it falls, keeping most of its speed in the air.
        let ledge = Ground(|x, _| if x < 2 { 15 } else { 10 });
        let mut walker = Walker::new([0.5, 15.0, 0.5], SPEED);
        walker.yaw = std::f32::consts::FRAC_PI_2;
        walker.forward = true;
        walker.advance(0.5, &ledge);
        assert!(!walker.grounded && walker.speed_now() > 7.0, "{walker:?}");
        walker.advance(1.0, &ledge);
        assert_eq!(walker.position[1], 10.0);
        assert!(walker.grounded, "{walker:?}");
    }

    #[test]
    fn a_pilot_turns_only_past_its_step_and_sets_off_only_past_its_slack() {
        let now = Instant::now();
        let mut pilot = Pilot::new(standing(0.0, 0.0, SPEED), 0.05, now);
        // A goal within the slack: it stays, and does not turn.
        assert_eq!(pilot.steer([0.0, 10.0, 2.5], 1.8, 1.2), Inputs::default());
        // Further: it turns toward it and takes forward, in one go.
        let set_off = pilot.steer([3.0, 10.0, 3.0], 1.8, 1.2);
        assert_eq!(set_off.forward, Some(true));
        assert!(close(
            set_off.yaw.unwrap(),
            std::f32::consts::FRAC_PI_4,
            1e-6
        ));
        // A goal 3° off is not worth a turn; one 10° off is.
        let yaw = pilot.walker.yaw;
        let at = |degrees: f32| {
            let angle = yaw + degrees.to_radians();
            [10.0 * angle.sin(), 10.0, 10.0 * angle.cos()]
        };
        assert_eq!(pilot.steer(at(3.0), 1.8, 1.2), Inputs::default());
        let turned = pilot.steer(at(10.0), 1.8, 1.2);
        assert!(close(turned.yaw.unwrap(), yaw + 10f32.to_radians(), 1e-5));
        assert_eq!(turned.forward, None);
        // An explicit facing turns at any difference, and the same facing again does not.
        assert_eq!(pilot.face(1.0, 0.0), Some(1.0));
        assert_eq!(pilot.face(1.0, 0.0), None);
    }

    /// Walks a pilot from the origin to `goal` as a puppet does, steering every 50 ms: how far
    /// off the goal it stands at the end, after how long, and how often it set off.
    fn walk_to(goal: [f32; 3]) -> (f32, f32, usize) {
        let start = Instant::now();
        let mut pilot = Pilot::new(standing(0.0, 0.0, SPEED), 0.05, start);
        let mut seconds = 0.0f32;
        let mut set_offs = 0;
        loop {
            seconds += 0.05;
            let elapsed = pilot.elapse(start + Duration::from_secs_f32(seconds));
            pilot.walker.advance(elapsed, &flat());
            set_offs += usize::from(pilot.steer(goal, 0.0, 0.3).forward == Some(true));
            if pilot.stands() || seconds > 5.0 {
                break;
            }
        }
        let [x, _, z] = pilot.walker.position;
        ((goal[0] - x).hypot(goal[2] - z), seconds, set_offs)
    }

    #[test]
    fn a_pilot_walks_to_a_point_and_stops_near_it() {
        // 10 blocks at 8 blocks/s, and the stop: one walk, ending within a few tenths of a block.
        let (off, seconds, set_offs) = walk_to([6.0, 10.0, -8.0]);
        assert_eq!(set_offs, 1);
        assert!(off < 0.3, "{off} off after {seconds} s");
        assert!(seconds < 1.8, "{seconds}");
        // A goal close by: it lets go on it, not past it.
        let (off, seconds, set_offs) = walk_to([0.45, 10.0, 0.0]);
        assert_eq!(set_offs, 1);
        assert!(off < 0.3, "{off} off after {seconds} s");
    }

    /// The watching client: what the model of docs/research/s10-remote-player-motion.md does
    /// with the messages about a puppet, frame by frame, over the same blocks.
    struct Watcher {
        walker: Walker,
        /// Whether its copy jumps itself at a relayed `BeginJumpWithId`, as the client does when
        /// it binds the copy's jump ability (FACT, `FUN_1408ccf80`, `FUN_140764040`).
        jumps: bool,
        /// The drawn offset of a correction: its size at its start, its start, its length.
        offset: ([f32; 3], f32, f32),
        corrections: Vec<f32>,
    }

    /// A message about the puppet as the host relays it.
    #[derive(Debug, Clone, Copy)]
    enum Shown {
        Facing(f32),
        Forward(bool),
        Jump,
        Velocity([f32; 3]),
        Transform([f32; 3], [f32; 3]),
    }

    impl Watcher {
        /// A correction under 3 blocks is drawn fading over `error / (1.5 × max(5, speed))`
        /// seconds, 1 at most (FACT, `FUN_1408fb140`, `FUN_1408f8eb0`).
        fn apply(&mut self, at: f32, shown: Shown) {
            match shown {
                Shown::Facing(yaw) => self.walker.yaw = yaw,
                Shown::Forward(forward) => self.walker.forward = forward,
                Shown::Jump => {
                    if self.jumps {
                        self.walker.jump();
                    }
                }
                Shown::Velocity(velocity) => self.walker.velocity = velocity,
                Shown::Transform(position, velocity) => {
                    let error = [0, 1, 2].map(|i| self.walker.position[i] - position[i]);
                    let size = error.iter().map(|e| e * e).sum::<f32>().sqrt();
                    self.corrections.push(size);
                    let drawn = self.drawn_offset(at);
                    let offset = [0, 1, 2].map(|i| drawn[i] + error[i]);
                    let length =
                        (offset.iter().map(|e| e * e).sum::<f32>().sqrt() / (1.5 * SPEED)).min(1.0);
                    self.offset = if size < 3.0 {
                        (offset, at, length)
                    } else {
                        ([0.0; 3], at, 0.0)
                    };
                    self.walker.position = position;
                    self.walker.velocity = velocity;
                }
            }
        }

        fn drawn_offset(&self, at: f32) -> [f32; 3] {
            let (offset, start, length) = self.offset;
            let gone = at - start;
            if length <= 0.0 || gone < 0.0 || gone >= length {
                return [0.0; 3];
            }
            offset.map(|e| e * (1.0 - gone / length))
        }

        fn drawn(&self, at: f32) -> [f32; 3] {
            let offset = self.drawn_offset(at);
            [0, 1, 2].map(|i| self.walker.position[i] + offset[i])
        }
    }

    /// The host's relay of a puppet's movement reports, as `WorldHost::tick` makes it:
    /// `SetVelocity` with each report while it moves and at its stop, the transform at the first
    /// report, at a stop and every `TRANSFORM_PERIOD`.
    struct Relay {
        told: Option<[f32; 3]>,
        transform_at: Option<f32>,
    }

    impl Relay {
        fn report(&mut self, at: f32, position: [f32; 3], velocity: [f32; 3]) -> Vec<Shown> {
            let moving = velocity != [0.0; 3];
            let stopped = self.told.replace(velocity) != Some(velocity) && !moving;
            let due = stopped
                || self.transform_at.is_none_or(|then| {
                    at - then >= crate::world::host::TRANSFORM_PERIOD.as_secs_f32()
                });
            let mut shown = Vec::new();
            if moving || stopped {
                shown.push(Shown::Velocity(velocity));
            }
            if due {
                self.transform_at = Some(at);
                shown.push(Shown::Transform(position, velocity));
            }
            shown
        }
    }

    /// How a run went: the largest transform correction, the largest distance between where the
    /// watcher draws the puppet and where it was a latency before, the times it set off and
    /// jumped, and where it ended.
    #[derive(Debug)]
    struct Outcome {
        correction: f32,
        drawn: f32,
        set_offs: usize,
        jumps: usize,
        end: [f32; 3],
    }

    /// Follows `path` (the followed player's position at a time) over `terrain` for `seconds` the
    /// way a puppet does (steering every 50 ms, a report every 200 ms while it moves, one at its
    /// stop and one at a jump, the player seen at 5 reports a second and carried along its
    /// velocity on the ground plane), with the watcher drawing it at 60 frames a second from
    /// messages 40 to 50 ms late, in order; `jumps` as [`Watcher::jumps`].
    fn follow(
        path: impl Fn(f32) -> [f32; 3],
        terrain: &impl Terrain,
        seconds: f32,
        jumps: bool,
    ) -> Outcome {
        const LATENCY: f32 = 0.04;
        let start = Instant::now();
        let at = |seconds: f32| start + Duration::from_secs_f32(seconds);
        let begin = path(0.0);
        let mut walker = Walker::new([begin[0] - 3.0, begin[1], begin[2]], SPEED);
        walker.advance(0.05, terrain);
        let mut pilot = Pilot::new(walker, 0.05, start);
        let mut watcher = Watcher {
            walker,
            jumps,
            offset: ([0.0; 3], 0.0, 0.0),
            corrections: Vec::new(),
        };
        let mut relay = Relay {
            told: None,
            transform_at: None,
        };
        let mut wire: VecDeque<(f32, Shown)> = VecDeque::new();
        let mut arrival = 0.0f32;
        let mut send = |sent: f32, shown: Shown, wire: &mut VecDeque<(f32, Shown)>| {
            // A little jitter, never out of order (one TCP stream).
            let jitter = (sent * 7919.0).sin().abs() * 0.01;
            arrival = arrival.max(sent + LATENCY + jitter);
            wire.push_back((arrival, shown));
        };
        let mut truth: Vec<(f32, [f32; 3])> = Vec::new();
        let (mut seen, mut next_look, mut next_steer) = (path(0.0), 0.0f32, 0.0f32);
        let mut seen_velocity = [0.0f32; 3];
        let (mut told_at, mut moving, mut set_offs, mut jumped) = (f32::NEG_INFINITY, false, 0, 0);
        let mut drawn_off = 0.0f32;
        let frame = 1.0 / 60.0;
        let mut t = 0.0f32;
        while t < seconds {
            while let Some(&(arrives, shown)) = wire.front() {
                if arrives > t {
                    break;
                }
                wire.pop_front();
                watcher.apply(arrives, shown);
            }
            if t >= next_look {
                seen = path(t);
                let later = path(t + 0.01);
                seen_velocity = [0, 1, 2].map(|i| (later[i] - seen[i]) / 0.01);
                seen_velocity[1] = 0.0;
                next_look += 0.2;
            }
            if t >= next_steer {
                let elapsed = pilot.elapse(at(t));
                pilot.walker.advance(elapsed, terrain);
                let carried = (t - (next_look - 0.2)).min(1.5);
                let goal = [0, 1, 2].map(|i| seen[i] + seen_velocity[i] * carried);
                let inputs = pilot.steer(goal, 1.8, 1.2);
                if let Some(yaw) = inputs.yaw {
                    send(t, Shown::Facing(yaw), &mut wire);
                }
                if let Some(forward) = inputs.forward {
                    set_offs += usize::from(forward);
                    send(t, Shown::Forward(forward), &mut wire);
                }
                if inputs.jump {
                    jumped += 1;
                    send(t, Shown::Jump, &mut wire);
                }
                let report = if inputs.jump || !pilot.walker.is_still() {
                    moving = true;
                    (inputs.jump || t - told_at >= 0.2).then_some(pilot.walker.velocity)
                } else if moving {
                    moving = false;
                    Some([0.0; 3])
                } else {
                    None
                };
                if let Some(velocity) = report {
                    told_at = t;
                    for shown in relay.report(t, pilot.walker.position, velocity) {
                        send(t, shown, &mut wire);
                    }
                }
                next_steer += 0.05;
            }
            // Where the puppet is now, without disturbing its own stepping.
            let mut now = pilot;
            let elapsed = now.elapse(at(t));
            now.walker.advance(elapsed, terrain);
            truth.push((t, now.walker.position));
            if t > 0.25 {
                // How far the drawn puppet is from the puppet's path about a latency before: a
                // message waits for the watcher's next frame, so the time is a frame loose.
                let back = t - LATENCY - 0.005;
                let drawn = watcher.drawn(t);
                let off = truth
                    .iter()
                    .filter(|(when, _)| (when - back).abs() <= frame * 1.5)
                    .map(|(_, truth)| {
                        [0, 1, 2]
                            .map(|i| drawn[i] - truth[i])
                            .iter()
                            .map(|e| e * e)
                            .sum::<f32>()
                            .sqrt()
                    })
                    .fold(f32::INFINITY, f32::min);
                drawn_off = drawn_off.max(off);
            }
            watcher.walker.advance(frame, terrain);
            t += frame;
        }
        Outcome {
            correction: watcher.corrections.iter().copied().fold(0.0, f32::max),
            drawn: drawn_off,
            set_offs,
            jumps: jumped,
            end: pilot.walker.position,
        }
    }

    #[test]
    fn a_followed_player_running_in_circles_is_followed_without_a_visible_correction() {
        for (radius, speed) in [(4.0f32, 8.0f32), (8.0, 8.0), (2.5, 9.0)] {
            let turning = speed / radius;
            let outcome = follow(
                |t| {
                    [
                        radius * (turning * t).cos(),
                        10.0,
                        radius * (turning * t).sin(),
                    ]
                },
                &flat(),
                12.0,
                true,
            );
            // troved's puppet of before was corrected by up to 4.4 blocks here, three times by a
            // jump, and one that never told its facing is 11 blocks off; this one about 0.01. The
            // client draws a correction of 0.1 blocks as a slide of 8 ms.
            assert!(outcome.correction < 0.1, "radius {radius}: {outcome:?}");
            assert!(outcome.drawn < 0.1, "radius {radius}: {outcome:?}");
        }
    }

    #[test]
    fn small_steps_of_a_followed_player_leave_the_puppet_standing_and_steady() {
        // A step of 0.6 blocks every 1.2 s: the puppet sets off only once the player is a step
        // beyond its slack, so for every other step, and its short walks are drawn true.
        let outcome = follow(
            |t| {
                let step = (t / 1.2).floor();
                let into = t - step * 1.2;
                [step * 0.6 + (into * 6.0).min(0.6), 10.0, 0.5]
            },
            &flat(),
            12.0,
            true,
        );
        assert!(outcome.set_offs <= 6, "{outcome:?}");
        assert!(outcome.correction < 0.1, "{outcome:?}");
        assert!(outcome.drawn < 0.1, "{outcome:?}");
    }

    #[test]
    fn a_player_who_walks_and_stops_is_followed_and_waited_for() {
        let outcome = follow(
            |t| {
                let leg = (t / 2.5).floor();
                let into = t - leg * 2.5;
                [leg * 4.0 + (into * 8.0).min(4.0), 10.0, 0.5]
            },
            &flat(),
            12.0,
            true,
        );
        // One walk per leg of the player's: five legs in 12 s.
        assert!(outcome.set_offs <= 6, "{outcome:?}");
        assert!(outcome.correction < 0.1, "{outcome:?}");
        assert!(outcome.drawn < 0.1, "{outcome:?}");
    }

    /// The player's path along +x at 6 blocks per second from x = 0, on the ground of `height`.
    fn along(height: impl Fn(i32) -> i32) -> impl Fn(f32) -> [f32; 3] {
        move |t| {
            let x = (6.0 * t).min(30.0);
            [x, height(x.floor() as i32) as f32, 0.5]
        }
    }

    #[test]
    fn a_followed_player_is_followed_up_and_down_stairs_off_a_ledge_and_up_a_wall() {
        // Stairs up: a block higher every two blocks from x = 4 to 14; then down again from 20.
        let stairs = |x: i32| 10 + ((x - 4).clamp(0, 10) / 2) - ((x - 20).clamp(0, 10) / 2);
        // A ledge: 5 blocks down at x = 10.
        let ledge = |x: i32| if x < 10 { 15 } else { 10 };
        // A wall two blocks high at x = 10, to be jumped.
        let wall = |x: i32| if x < 10 { 10 } else { 12 };
        for (name, height, must_jump) in [
            ("stairs", &stairs as &dyn Fn(i32) -> i32, false),
            ("ledge", &ledge, false),
            ("wall", &wall, true),
        ] {
            for jumps in [true, false] {
                let ground = Ground(|x, _| height(x));
                let outcome = follow(along(height), &ground, 8.0, jumps);
                let label = format!("{name}, copy jumps {jumps}: {outcome:?}");
                // It got there, past the obstacle, on the ground at the player's height.
                assert!(outcome.end[0] > 26.0, "{label}");
                assert_eq!(
                    outcome.end[1],
                    height(outcome.end[0].floor() as i32) as f32,
                    "{label}"
                );
                assert_eq!(outcome.jumps > 0, must_jump, "{label}");
                assert!(outcome.correction < 0.1, "{label}");
                assert!(outcome.drawn < 0.2, "{label}");
            }
        }
    }
}
