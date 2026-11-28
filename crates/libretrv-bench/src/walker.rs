//! A player's random walk: legs on a bearing drawn uniformly, each kept for an exponential time,
//! some of them pauses, inside a disc around the world's spawn clipped to the adventure worlds'
//! bounds, and above the spawn, clear of the ground, or on it ([`Walk::ground`]). Its height
//! carries a tag that names each `MovementUpdate`.

use std::f32::consts::{PI, TAU};
use std::sync::Arc;
use std::time::Duration;

use libretrv_client::{Movement, Vec3};
use libretrv_world::AdventureGround;
use libretrv_world::provisional::ADVENTURE_BOUNDS;
use libretrv_world::tinymt::TinyMt64;
use libretrv_world::worlds::ZoneRole;
use serde::{Deserialize, Serialize};

/// How far inside [`ADVENTURE_BOUNDS`] the walk stays, in blocks.
const EDGE: f32 = 8.0;

/// How the players walk.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Walk {
    /// Blocks a second: trvd's base walking speed by default.
    pub speed: f32,
    /// Between two `MovementUpdate`s: the real client's median, 205 ms, by default.
    pub interval: Duration,
    /// How much shorter or longer each interval may be drawn.
    pub jitter: Duration,
    /// The disc around the spawn, in blocks, clipped to [`ADVENTURE_BOUNDS`] (±8,192) less 8
    /// blocks: trvd refuses a step far past a world's bounds.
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
    /// Each player walks one ray from the spawn instead of the disc, the rays of a world's
    /// players spread evenly ([`ray_bearing`]): out to where its ray reaches the world's edge,
    /// back to the spawn and out again ([`Walker::ray_out`]), every player of a step starting
    /// together (`crate::swarm::Swarm::restart_rays`); trvd's tier worlds' bounds alone hold it.
    #[serde(default)]
    pub rays: bool,
    /// On the ground instead of [`Walk::hover`] above the spawn: the feet on the land's surface
    /// (or the water's) under the player, by the world's ground made from its tier and seed as
    /// trvd makes it. trvd then reads the cells round a walker's feet, as a real player's.
    #[serde(default)]
    pub ground: bool,
    /// With [`Walk::rays`], into fresh land only: each ray starts where the pre-explore grid ends
    /// and goes out to the world's edge, then the next on a bearing no ray took before
    /// ([`Walker::fresh_out`]), so trvd makes new columns all the time.
    #[serde(default)]
    pub fresh: bool,
}

/// The bearing of the ray of a world's `index`-th player: `index` golden angles, so that the rays
/// of any number of players spread evenly around the spawn.
pub fn ray_bearing(index: usize) -> f32 {
    let golden = PI * (3.0 - 5f32.sqrt());
    (index as f32 * golden).rem_euclid(TAU)
}

/// How far from its corners trvd's tier worlds let a ray go: their bounds, [`ADVENTURE_BOUNDS`]
/// (trvd's `ADVENTURE_STREAM_BOUNDS`), less [`EDGE`].
const RAY_BOUNDS: f32 = (ADVENTURE_BOUNDS.1[0] + 1) as f32 - EDGE;

/// How far the ray on `bearing` from `from` goes before it reaches the world's edge: the first
/// point, in steps of 8 blocks, in the zone of the sea from the edge ring outward
/// (`ZoneRole::Edge`, the Sea of Regret) or past trvd's bounds.
pub fn edge_of(ground: &AdventureGround, from: [f32; 2], bearing: f32) -> f32 {
    let (sin, cos) = bearing.sin_cos();
    let sea = |x: f32, z: f32| {
        let zone = ground.zone_at(x.floor() as i32, z.floor() as i32);
        zone.is_none_or(|zone| ground.recipe().zones[zone].role == ZoneRole::Edge)
    };
    let mut out = 0.0;
    loop {
        let (x, z) = (from[0] + out * sin, from[1] + out * cos);
        if x.abs() > RAY_BOUNDS || z.abs() > RAY_BOUNDS || sea(x, z) {
            return out;
        }
        out += 8.0;
    }
}

/// A player's ray ([`Walk::rays`]): its bearing, how far from the spawn it turns back, how far
/// out the player is and whether it walks outward.
#[derive(Debug, Clone, Copy)]
struct Ray {
    bearing: f32,
    stop: f32,
    out: f32,
    outward: bool,
}

/// A fresh walker's rays ([`Walk::fresh`]): its rank among its world's players, how many rays it
/// began, and how far from the spawn each starts.
#[derive(Debug, Clone, Copy)]
struct Fresh {
    nth: usize,
    legs: usize,
    from: f32,
}

/// Fresh rays' bearings: player `nth`'s `k`-th takes golden angle `nth + k × STRIDE`, never
/// another player's while a world has fewer players.
const STRIDE: usize = 1024;
/// A fresh ray goes at least this far past its start, or its bearing is passed over; after this
/// many passed over in a row, a ray starts at the spawn.
const FRESH_LEG: f32 = 64.0;
const FRESH_TRIES: usize = 64;

/// The height of feet on the ground at `(x, z)`: on the land's surface or the water's.
fn feet(ground: &AdventureGround, x: f32, z: f32) -> f32 {
    let (x, z) = (x.floor() as i32, z.floor() as i32);
    (ground.height(x, z).max(ground.water_top(x, z)) + 1) as f32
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
            rays: false,
            ground: false,
            fresh: false,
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
    /// Its ray, with [`Walk::rays`] ([`Walker::ray_out`]).
    ray: Option<Ray>,
    /// Its world's ground, for [`Walk::ground`] and [`Walk::fresh`] ([`Walker::with_ground`]).
    ground: Option<Arc<AdventureGround>>,
    fresh: Option<Fresh>,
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
            ray: None,
            ground: None,
            fresh: None,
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

    /// Walks on `ground`, the world's, for [`Walk::ground`] and [`Walk::fresh`].
    pub fn with_ground(mut self, ground: Option<Arc<AdventureGround>>) -> Self {
        self.ground = ground;
        self
    }

    /// The step to send, its height carrying `tag` in its lowest 8 mantissa bits: under 0.002
    /// blocks near y 100, below trvd's 1-block drift rule, and copied as it is into every
    /// transform trvd relays.
    pub fn movement(&self, tag: u8) -> Movement {
        let y = match &self.ground {
            Some(ground) if self.walk.ground => feet(ground, self.at[0], self.at[1]),
            _ => self.y,
        };
        let y = f32::from_bits((y.to_bits() & !0xFF) | u32::from(tag));
        Movement {
            position: Vec3::new(self.at[0], y, self.at[1]),
            velocity: Vec3::new(self.velocity[0], 0.0, self.velocity[1]),
        }
    }

    /// Walks its ray from the spawn on `bearing` at the walk's speed out to `stop` blocks (the
    /// world's edge), back to the spawn and out again.
    pub fn ray_out(&mut self, bearing: f32, stop: f32) {
        self.ray = Some(Ray {
            bearing,
            stop: stop.max(EDGE),
            out: 0.0,
            outward: true,
        });
        self.at = self.centre;
        self.head(bearing);
        self.left = f32::INFINITY;
    }

    /// Walks fresh rays ([`Walk::fresh`]) as its world's `nth` player, each from `from` blocks
    /// past the spawn, where the pre-explore grid ends: out to the world's edge on its ground
    /// ([`edge_of`]), then the next.
    pub fn fresh_out(&mut self, nth: usize, from: f32) {
        self.fresh = Some(Fresh { nth, legs: 0, from });
        self.next_leg();
    }

    /// Its next fresh ray: the first of the next bearings whose edge lies at least [`FRESH_LEG`]
    /// past the start, else one from the spawn.
    fn next_leg(&mut self) {
        let (Some(mut fresh), Some(ground)) = (self.fresh, self.ground.clone()) else {
            return;
        };
        let mut leg = None;
        for _ in 0..FRESH_TRIES {
            let bearing = ray_bearing(fresh.nth + fresh.legs * STRIDE);
            fresh.legs += 1;
            let stop = edge_of(&ground, self.centre, bearing);
            leg = Some((bearing, stop, fresh.from));
            if stop >= fresh.from + FRESH_LEG {
                break;
            }
            leg = leg.map(|(bearing, stop, _)| (bearing, stop, 0.0));
        }
        self.fresh = Some(fresh);
        if let Some((bearing, stop, out)) = leg {
            self.ray_out(bearing, stop);
            self.ray = self.ray.map(|ray| Ray { out, ..ray });
            self.at = [
                self.centre[0] + out * bearing.sin(),
                self.centre[1] + out * bearing.cos(),
            ];
        }
    }

    /// Starts its ray again, unless it stands at a hop (`crate::swarm::Swarm::restart_rays`): from
    /// the spawn, or a fresh ray from its start; nothing without a ray.
    pub fn restart_ray(&mut self) {
        if let Some(ray) = self.ray.filter(|_| !self.hopping) {
            self.ray_from_start(ray);
        }
    }

    fn ray_from_start(&mut self, ray: Ray) {
        let out = self.fresh.map_or(0.0, |fresh| fresh.from);
        let out = if ray.stop >= out + FRESH_LEG {
            out
        } else {
            0.0
        };
        self.ray_out(ray.bearing, ray.stop);
        self.ray = self.ray.map(|ray| Ray { out, ..ray });
        self.at = [
            self.centre[0] + out * ray.bearing.sin(),
            self.centre[1] + out * ray.bearing.cos(),
        ];
    }

    /// Walks on for `elapsed`, unless it stands at a hop; returns whether a leg began on the way.
    pub fn advance(&mut self, elapsed: Duration) -> bool {
        if self.hopping {
            return false;
        }
        if let Some(mut ray) = self.ray {
            let mut walked = self.walk.speed * elapsed.as_secs_f32();
            while walked > 0.0 {
                let room = if ray.outward {
                    ray.stop - ray.out
                } else {
                    ray.out
                };
                let part = walked.min(room);
                ray.out += if ray.outward { part } else { -part };
                walked -= part;
                if part >= room && ray.outward && self.fresh.is_some() {
                    self.next_leg();
                    ray = self.ray.unwrap_or(ray);
                } else if part >= room {
                    ray.outward = !ray.outward;
                }
            }
            let bearing = if ray.outward {
                ray.bearing
            } else {
                ray.bearing + PI
            };
            self.at = [
                self.centre[0] + ray.out * ray.bearing.sin(),
                self.centre[1] + ray.out * ray.bearing.cos(),
            ]
            .map(|at| at.clamp(-RAY_BOUNDS, RAY_BOUNDS));
            self.head(bearing);
            self.ray = Some(ray);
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
    /// until [`Walker::walk_on`]: a pre-explore hop, which trvd takes as it is.
    pub fn hop(&mut self, offset: [f32; 2]) {
        self.hopping = true;
        self.at = [self.centre[0] + offset[0], self.centre[1] + offset[1]];
        self.velocity = [0.0; 2];
        if self.ray.is_none() {
            self.keep_inside();
        }
    }

    /// Whether it stands at a hop.
    pub fn hopping(&self) -> bool {
        self.hopping
    }

    /// Walks on from its hop, back on the disc's edge if it stood past it; a ray's walker starts
    /// its ray again from the spawn.
    pub fn walk_on(&mut self) {
        self.hopping = false;
        if let Some(ray) = self.ray {
            self.ray_from_start(ray);
            return;
        }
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
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn a_rays_edge_is_where_its_world_meets_the_sea_of_regret() {
        let tier = libretrv_world::worlds::ZoneLevel::new(0).unwrap();
        let world = libretrv_world::worlds::TierWorld::new(tier, 0x7B00);
        let ground = AdventureGround::new(world, libretrv_world::ShellTemplate::blank()).unwrap();
        let [x, z] = ground.spawn_column().map(|at| at as f32 + 8.0);
        let edges: Vec<f32> = (0..64)
            .map(|nth| edge_of(&ground, [x, z], ray_bearing(nth)))
            .collect();
        let (low, high) = edges.iter().fold((f32::MAX, 0f32), |(low, high), &at| {
            (low.min(at), high.max(at))
        });
        eprintln!("the novice world's edge: {low} to {high} blocks from its spawn");
        assert!(low > 100.0 && high < RAY_BOUNDS, "{low} to {high}");
    }

    #[test]
    fn a_ray_goes_out_at_its_speed_to_its_stop_and_back() {
        let walk = Walk {
            speed: 24.0,
            rays: true,
            ..Walk::default()
        };
        let spawn = Vec3::new(100.0, 40.0, -50.0);
        let mut walker = Walker::new(walk, 7, 3, spawn);
        let bearing = ray_bearing(3);
        walker.ray_out(bearing, 120.0);
        walker.advance(Duration::from_secs(2));
        let at = walker.movement(0).position;
        let out = |at: Vec3| ((at.x - 100.0).powi(2) + (at.z + 50.0).powi(2)).sqrt();
        assert!((out(at) - 48.0).abs() < 0.01, "{at:?}");
        assert!(((at.x - 100.0).atan2(at.z + 50.0) - bearing).abs() < 0.01);
        // Past its stop it walks back: 48 + 144 blocks are its stop and 72 back, 48 out.
        walker.advance(Duration::from_secs(6));
        let back = walker.movement(0);
        assert!((out(back.position) - 48.0).abs() < 0.01, "{back:?}");
        let inward = (back.velocity.x * (at.x - 100.0) + back.velocity.z * (at.z + 50.0)) < 0.0;
        assert!(inward, "{back:?}");
        // Started again, it is at the spawn and walks out.
        walker.restart_ray();
        walker.advance(Duration::from_secs(1));
        assert!((out(walker.movement(0).position) - 24.0).abs() < 0.01);
        // The rays of any number of players spread evenly: no two of the first 64 within 2°.
        let mut bearings: Vec<f32> = (0..64).map(ray_bearing).collect();
        bearings.sort_by(f32::total_cmp);
        assert!(
            bearings
                .windows(2)
                .all(|pair| pair[1] - pair[0] > 2f32.to_radians())
        );
    }

    fn novice_ground() -> Arc<AdventureGround> {
        let tier = libretrv_world::worlds::ZoneLevel::new(0).unwrap();
        let world = libretrv_world::worlds::TierWorld::new(tier, 0x7B00);
        let ground = AdventureGround::new(world, libretrv_world::ShellTemplate::blank()).unwrap();
        Arc::new(ground)
    }

    #[test]
    fn a_ground_walker_keeps_its_feet_on_the_land_under_it() {
        let ground = novice_ground();
        let [x, z] = ground.spawn_column().map(|at| at as f32 + 8.0);
        let walk = Walk {
            ground: true,
            ..Walk::default()
        };
        let spawn = Vec3::new(x, 200.0, z);
        let mut walker = Walker::new(walk, 7, 0, spawn).with_ground(Some(ground.clone()));
        let mut heights = BTreeSet::new();
        for _ in 0..600 {
            walker.advance(Duration::from_millis(205));
            let at = walker.movement(0).position;
            let (bx, bz) = (at.x.floor() as i32, at.z.floor() as i32);
            let feet = ground.height(bx, bz).max(ground.water_top(bx, bz)) + 1;
            assert!((at.y - feet as f32).abs() < 0.01, "{at:?} over {feet}");
            heights.insert(feet);
        }
        // It walks over hills, not on one level.
        assert!(heights.len() > 3, "{heights:?}");
    }

    #[test]
    fn a_fresh_walker_walks_out_past_the_grid_and_never_back() {
        let ground = novice_ground();
        let [x, z] = ground.spawn_column().map(|at| at as f32 + 8.0);
        let walk = Walk {
            speed: 24.0,
            rays: true,
            fresh: true,
            ..Walk::default()
        };
        let mut walker =
            Walker::new(walk, 7, 0, Vec3::new(x, 40.0, z)).with_ground(Some(ground.clone()));
        let from = 150.0;
        walker.fresh_out(0, from);
        let out = |at: Vec3| (at.x - x).hypot(at.z - z);
        let (mut last, mut legs, mut bearings) = (out(walker.movement(0).position), 0, Vec::new());
        assert!((last - from).abs() < 0.5, "starts at {last}");
        // Rays to the novice world's edge run hundreds to thousands of blocks.
        for _ in 0..12_000 {
            walker.advance(Duration::from_millis(205));
            let at = walker.movement(0);
            let now = out(at.position);
            if now + 1.0 < last {
                // A new ray, from where the grid ends, on a bearing of its own.
                assert!((now - from).abs() < 5.0 * 24.0 * 0.205, "back to {now}");
                legs += 1;
            } else {
                assert!(
                    at.velocity.x * (at.position.x - x) + at.velocity.z * (at.position.z - z)
                        >= 0.0
                );
            }
            let bearing = (at.velocity.x.atan2(at.velocity.z) * 100.0).round() as i32;
            if !bearings.contains(&bearing) {
                bearings.push(bearing);
            }
            last = now;
        }
        assert!(legs >= 3, "{legs} rays");
        assert!(bearings.len() > legs, "{bearings:?}");
    }

    #[test]
    fn a_whole_world_walk_from_a_spawn_near_the_edge_stays_inside_the_bounds() {
        let walk = Walk {
            radius: 1024.0,
            ..Walk::default()
        };
        let mut walker = Walker::new(walk, 7, 0, Vec3::new(8_000.0, 40.0, -8_000.0));
        for _ in 0..3_000 {
            walker.advance(Duration::from_millis(205));
            let at = walker.movement(0).position;
            assert!(at.x.abs() <= 8_184.0 && at.z.abs() <= 8_184.0, "{at:?}");
        }
    }
}
