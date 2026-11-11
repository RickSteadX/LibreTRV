//! A player's random walk: legs on a bearing drawn uniformly, each kept for an exponential time,
//! some of them pauses, inside a disc around the world's spawn clipped to the adventure worlds'
//! bounds, and above the spawn, clear of the ground. Its height carries a tag that names each
//! `MovementUpdate`.

use std::f32::consts::{PI, TAU};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use trove_client::{Movement, Vec3};
use trove_world::provisional::ADVENTURE_BOUNDS;
use trove_world::tinymt::TinyMt64;

/// How far inside [`ADVENTURE_BOUNDS`] the walk stays, in blocks.
const EDGE: f32 = 8.0;

/// How the players walk.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Walk {
    /// Blocks a second: troved's base walking speed by default.
    pub speed: f32,
    /// Between two `MovementUpdate`s: the real client's median, 205 ms, by default.
    pub interval: Duration,
    /// How much shorter or longer each interval may be drawn.
    pub jitter: Duration,
    /// The disc around the spawn, in blocks, clipped to [`ADVENTURE_BOUNDS`] (±1024) less 8
    /// blocks: troved refuses a step far past a world's bounds.
    pub radius: f32,
    /// How far above the spawn the players walk, in blocks.
    pub hover: f32,
    /// The mean leg in seconds; a leg is cut to 1 to 12 s.
    pub mean_leg: f32,
    /// The share of legs that are pauses of 1 to 3 s.
    pub pauses: f32,
    /// The real client's world `Ping` every 204 ms and `SetInput` every 250 ms; without them a
    /// `SetInput` goes when the walk and each leg begin only.
    pub cadence: bool,
}

impl Default for Walk {
    fn default() -> Self {
        Self {
            speed: 8.0,
            interval: Duration::from_millis(205),
            jitter: Duration::from_millis(10),
            radius: 256.0,
            hover: 32.0,
            mean_leg: 4.0,
            pauses: 0.15,
            cadence: true,
        }
    }
}

/// One player's walk.
#[derive(Debug, Clone)]
pub struct Walker {
    walk: Walk,
    rng: TinyMt64,
    centre: [f32; 2],
    y: f32,
    at: [f32; 2],
    /// The leg's velocity in x and z; zero in a pause.
    velocity: [f32; 2],
    yaw: f32,
    /// Seconds left of the leg.
    left: f32,
    /// Standing at a pre-explore hop, however far from the disc.
    hopping: bool,
}

impl Walker {
    /// The walk of player `index` of a run seeded `seed`, from a point drawn uniformly in the
    /// disc around `spawn`, inside the bounds.
    pub fn new(walk: Walk, seed: u64, index: usize, spawn: Vec3) -> Self {
        let rng = TinyMt64::new(seed ^ (index as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut walker = Self {
            walk,
            rng,
            centre: [spawn.x, spawn.z],
            y: spawn.y + walk.hover,
            at: [spawn.x, spawn.z],
            velocity: [0.0; 2],
            yaw: 0.0,
            left: 0.0,
            hopping: false,
        };
        let (distance, angle) = (walk.radius * walker.unit().sqrt(), TAU * walker.unit());
        walker.at = [
            spawn.x + distance * angle.sin(),
            spawn.z + distance * angle.cos(),
        ];
        walker.keep_inside();
        walker.begin_leg();
        walker
    }

    /// The step to send, its height carrying `tag` in its lowest 8 mantissa bits: under 0.002
    /// blocks near y 100, below troved's 1-block drift rule, and copied as it is into every
    /// transform troved relays.
    pub fn movement(&self, tag: u8) -> Movement {
        let y = f32::from_bits((self.y.to_bits() & !0xFF) | u32::from(tag));
        Movement {
            position: Vec3::new(self.at[0], y, self.at[1]),
            velocity: Vec3::new(self.velocity[0], 0.0, self.velocity[1]),
        }
    }

    /// Walks on for `elapsed`, unless it stands at a hop; returns whether a leg began on the way.
    pub fn advance(&mut self, elapsed: Duration) -> bool {
        if self.hopping {
            return false;
        }
        let (mut time, mut began) = (elapsed.as_secs_f32(), false);
        while time > 0.0 {
            let part = time.min(self.left);
            self.at[0] += self.velocity[0] * part;
            self.at[1] += self.velocity[1] * part;
            (self.left, time) = (self.left - part, time - part);
            if self.left <= 0.0 {
                self.begin_leg();
                began = true;
            }
        }
        self.keep_inside();
        began
    }

    /// Stands still at `offset` from the spawn, inside the bounds but however far from the disc,
    /// until [`Walker::walk_on`]: a pre-explore hop, which troved takes as it is.
    pub fn hop(&mut self, offset: [f32; 2]) {
        self.hopping = true;
        self.at = [self.centre[0] + offset[0], self.centre[1] + offset[1]];
        self.velocity = [0.0; 2];
        self.keep_inside();
    }

    /// Whether it stands at a hop.
    pub fn hopping(&self) -> bool {
        self.hopping
    }

    /// Walks on from its hop, back on the disc's edge if it stood past it.
    pub fn walk_on(&mut self) {
        self.hopping = false;
        self.keep_inside();
        self.begin_leg();
    }

    /// The next interval between two steps, drawn within the jitter; the first one, a random
    /// phase.
    pub fn interval(&mut self, first: bool) -> Duration {
        let interval = self.walk.interval.as_secs_f32();
        let drawn = if first {
            interval * self.unit()
        } else {
            interval + self.walk.jitter.as_secs_f32() * (2.0 * self.unit() - 1.0)
        };
        Duration::from_secs_f32(drawn.max(0.0))
    }

    /// The facing `SetInput` tells: the bearing of the last leg walked.
    pub fn yaw(&self) -> f32 {
        self.yaw
    }

    /// The keys `SetInput` tells: forward (bit 0) while walking, none in a pause.
    pub fn keys(&self) -> i64 {
        i64::from(self.velocity != [0.0; 2])
    }

    fn begin_leg(&mut self) {
        if self.unit() < self.walk.pauses {
            self.velocity = [0.0; 2];
            self.left = 1.0 + 2.0 * self.unit();
        } else {
            let bearing = TAU * self.unit();
            self.head(bearing);
            self.left = (-self.walk.mean_leg * (1.0 - self.unit()).ln()).clamp(1.0, 12.0);
        }
    }

    /// Faces `bearing`, as `atan2(vx, vz)`, at the walk's speed.
    fn head(&mut self, bearing: f32) {
        self.yaw = bearing;
        self.velocity = [
            self.walk.speed * bearing.sin(),
            self.walk.speed * bearing.cos(),
        ];
    }

    /// Back on the disc's edge, unless at a hop, and turned back within 60° of inward; then back
    /// inside the bounds, and turned back on each axis it crossed them on.
    fn keep_inside(&mut self) {
        let [dx, dz] = [self.at[0] - self.centre[0], self.at[1] - self.centre[1]];
        let distance = (dx * dx + dz * dz).sqrt();
        if distance > self.walk.radius && !self.hopping {
            let scale = self.walk.radius / distance;
            self.at = [self.centre[0] + dx * scale, self.centre[1] + dz * scale];
            if self.velocity != [0.0; 2] {
                let turn = (2.0 * self.unit() - 1.0) * PI / 3.0;
                self.head((-dx).atan2(-dz) + turn);
            }
        }
        // x and z, the bounds' first and third axes; their last block ends 1 past its corner.
        let (min, max) = ADVENTURE_BOUNDS;
        for (axis, low, high) in [(0, min[0], max[0]), (1, min[2], max[2])] {
            let (low, high) = (low as f32 + EDGE, (high + 1) as f32 - EDGE);
            let at = self.at[axis];
            if at < low || at > high {
                self.at[axis] = at.clamp(low, high);
                let inward = if at < low { 1.0 } else { -1.0 };
                self.velocity[axis] = inward * self.velocity[axis].abs();
                if self.velocity != [0.0; 2] {
                    self.yaw = self.velocity[0].atan2(self.velocity[1]);
                }
            }
        }
    }

    /// A number drawn in [0, 1).
    fn unit(&mut self) -> f32 {
        (self.rng.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// The tag a relayed position carries ([`Walker::movement`]).
pub fn tag_of(position: Vec3) -> u8 {
    position.y.to_bits() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_whole_world_walk_from_a_spawn_near_the_edge_stays_inside_the_bounds() {
        let walk = Walk {
            radius: 1024.0,
            ..Walk::default()
        };
        let mut walker = Walker::new(walk, 7, 0, Vec3::new(900.0, 40.0, -900.0));
        for _ in 0..3_000 {
            walker.advance(Duration::from_millis(205));
            let at = walker.movement(0).position;
            assert!(at.x.abs() <= 1016.0 && at.z.abs() <= 1016.0, "{at:?}");
        }
    }
}
