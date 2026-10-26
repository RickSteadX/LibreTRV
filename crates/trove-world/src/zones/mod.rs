//! The zone layout of a world as the client computes it from `WORLD_DATA`, ported bit for bit
//! (FACT, docs/research/w2-zone-layout-and-map.md sections 3 and 4).
//!
//! The client works out which zone every position lies in by itself, from the world definition's
//! seed and its scenario's zone list, and its world map draws those zones. Adventure-world terrain
//! made from the zone this layout gives each block column therefore agrees with the map
//! everywhere (docs/worlds-plan.md, step W1).
//!
//! # The grid
//!
//! Pointy-top hexes on the world's x and z ([`Hex`]), of the scenario's hex size. Each hex has a
//! site: its centre moved by up to the jitter in x and z, by two steps of an LCG started from the
//! hex's seed ([`CellSeeds`]). A position belongs to the hex whose site is nearest among the 19
//! hexes around the hex it rounds to ([`ZoneLayout::cell_at`]): the client keeps each hex's Voronoi
//! polygon of those sites and tests them (`FUN_140953170`, `FUN_140951bc0`), which picks the same
//! hex except on a border (INFERRED, w2 section 4.1).
//!
//! # The zones
//!
//! A hex takes its zone by the first rule that finds one ([`ZoneLayout::zone_of`],
//! `FUN_140947320`), with `d` its distance to the origin:
//!
//! 1. [`Placement::Fixed`]: the first fixed zone at the hex.
//! 2. [`Placement::Scattered`]: a scattered zone that drew the hex when the layout was made.
//! 3. [`Placement::Ring`]: the ring zones whose `a ≤ min(d, outer ring) ≤ b`; one of them by a
//!    random draw or by the hex's angle ([`ScenarioSpec::ring_random`]).
//! 4. [`Placement::Weighted`]: the weighted zones whose `b ≤ d`, by a draw weighted by their `a`
//!    and seeded with the nearest feature point of Worley noise at the hex's site.
//! 5. The first zone of the list.
//!
//! Each quirk of the exe is kept: the weighted walk gives the first zone one value more and the
//! last one less than their weights; a negative whole quotient loses 1 more than a floor; a
//! scattered zone drops a free hex its last allowed draw found. What a layout does not port: the
//! polygons' borders themselves, and the last bit of `atan2f` in the angle split of rings, which
//! the client takes from its C runtime (INFERRED equal; troved's own recipes are to share rings at
//! random, docs/worlds-plan.md step W3).

mod hex;
mod rng;
mod worley;

use std::collections::{HashMap, HashSet};

pub use hex::Hex;
use rng::{Draw, TinyMt32, XorShift128, lcg};

/// The grid's base hex size and jitter: the jitter is 120 × (size x / 290) and
/// 200 × (size z / 290), times the scenario's jitter factor (FACT, `0x1413664a0`,
/// `FUN_140952e80`, `FUN_140952e10`).
const BASE_SIZE: f32 = 290.0;
const BASE_JITTER: [f32; 2] = [120.0, 200.0];

/// 2⁻³², the scale of a jitter draw (`0x1410e77b4`).
const TWO_POW_M32: f32 = f32::from_bits(0x2F80_0000);

/// The float cell seed's multipliers (`0x141169134`, `0x141169138`).
const FLOAT_SEED: [f32; 2] = [f32::from_bits(0x4E27_76CB), f32::from_bits(0x4E5A_4500)];

/// The integer cell seed's multipliers (`FUN_140951800`).
const INT_SEED: [u32; 2] = [0x29DD_B2C5, 0x3691_3FED];

/// The ring draw's multipliers of r and q (`FUN_1409477b0`).
const RING_SEED: [u32; 2] = [12_345, 1_103_515_245];

/// The rings a scattered zone may draw from, at most (`FUN_140946180`).
const MAX_SCATTER_RING: i32 = 50;

/// How a zone places itself: the scenario zone's f4 (FACT, `FUN_140947320`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Placement {
    /// Mode 0: the rings `a` to `b` around the origin; the outermost ring zone also takes every
    /// hex beyond its ring.
    Ring,
    /// Mode 1: the one hex `(a, b)`.
    Fixed,
    /// Mode 2: hexes at distance `b` or more, with weight `a`.
    Weighted,
    /// Mode 3: [`ZoneRule::count`] hexes drawn from the rings `a` to `b`.
    Scattered,
    /// Any other mode, which the layout never places (S1's worlds hold none).
    Other(i32),
}

impl Placement {
    /// The placement of mode `mode`.
    #[must_use]
    pub fn from_mode(mode: i32) -> Self {
        match mode {
            0 => Self::Ring,
            1 => Self::Fixed,
            2 => Self::Weighted,
            3 => Self::Scattered,
            other => Self::Other(other),
        }
    }

    /// The mode on the wire (the zone's f4).
    #[must_use]
    pub fn mode(self) -> i32 {
        match self {
            Self::Ring => 0,
            Self::Fixed => 1,
            Self::Weighted => 2,
            Self::Scattered => 3,
            Self::Other(mode) => mode,
        }
    }
}

/// What the layout reads of one zone (`ScenarioObjective`): its placement and numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZoneRule {
    /// The placement mode (f4).
    pub placement: Placement,
    /// The placement's first number (f3's first half): a ring's inner ring, a fixed hex's q, a
    /// weighted zone's weight, a scattered zone's first ring.
    pub a: i32,
    /// The placement's second number (f3's second half): a ring's outer ring, a fixed hex's r,
    /// a weighted zone's least distance, a scattered zone's last ring.
    pub b: i32,
    /// How many hexes a scattered zone takes (f19); the others ignore it.
    pub count: i32,
}

impl ZoneRule {
    /// A zone of `placement` with the numbers `a` and `b` and a count of 1.
    #[must_use]
    pub const fn new(placement: Placement, a: i32, b: i32) -> Self {
        Self {
            placement,
            a,
            b,
            count: 1,
        }
    }
}

/// How a hex's seed is made (FACT, `FUN_140951800`): the world definition's f13 true picks
/// [`CellSeeds::Integer`], as in every world S1 holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CellSeeds {
    /// `fx × 0x29DDB2C5 + fz × 0x36913FED + seed`, fx and fz the hex centre over the hex size,
    /// truncated and 1 less when negative.
    #[default]
    Integer,
    /// An f32 sum of the centre's truncated coordinates over the size times Worley's two
    /// multipliers, and the seed.
    Float,
}

/// What the layout reads of a world: the scenario's numbers and zones and the world definition's
/// cell-seed mode. The seed comes separately ([`ZoneLayout::new`]).
#[derive(Debug, Clone, PartialEq)]
pub struct ScenarioSpec {
    /// The hex size in blocks along x and z (scenario f5).
    pub hex_size: [f32; 2],
    /// The jitter factor (scenario f12).
    pub jitter_factor: f32,
    /// The scale of the weighted zones' noise along x and z (scenario f7; the client's default
    /// is 100 × 100).
    pub noise_scale: [f32; 2],
    /// Whether ring zones share a ring by a random draw (true) or by angle (scenario f3).
    pub ring_random: bool,
    /// The cell-seed mode (world definition f13).
    pub cell_seeds: CellSeeds,
    /// The zones, in the scenario's order (scenario f2).
    pub zones: Vec<ZoneRule>,
}

/// The hex grid: the seed, the size and the jitter (`FUN_140951580` and its setters).
#[derive(Debug, Clone)]
struct Grid {
    seed: u32,
    size: [f32; 2],
    jitter: [f32; 2],
    cell_seeds: CellSeeds,
}

impl Grid {
    fn new(seed: u32, spec: &ScenarioSpec) -> Self {
        let size = spec.hex_size;
        let jitter = [
            (BASE_JITTER[0] * (size[0] / BASE_SIZE)) * spec.jitter_factor,
            (BASE_JITTER[1] * (size[1] / BASE_SIZE)) * spec.jitter_factor,
        ];
        Self {
            seed,
            size,
            jitter,
            cell_seeds: spec.cell_seeds,
        }
    }

    /// The seed of the hex centred at `centre` (FACT, `FUN_140951800`).
    fn cell_seed(&self, centre: [f32; 2]) -> u32 {
        match self.cell_seeds {
            CellSeeds::Integer => {
                let index = |v: f32, size: f32| {
                    let quotient = v / size;
                    let t = quotient as i32;
                    if quotient < 0.0 { t.wrapping_sub(1) } else { t }
                };
                let fx = index(centre[0], self.size[0]) as u32;
                let fz = index(centre[1], self.size[1]) as u32;
                fx.wrapping_mul(INT_SEED[0])
                    .wrapping_add(fz.wrapping_mul(INT_SEED[1]))
                    .wrapping_add(self.seed)
            }
            CellSeeds::Float => {
                let part = |v: f32, size: f32| {
                    let inverse = 1.0 / size;
                    let scaled = (v as i32) as f32 * inverse;
                    if inverse * v < 0.0 {
                        scaled - 1.0
                    } else {
                        scaled
                    }
                };
                let fx = part(centre[0], self.size[0]);
                let fz = part(centre[1], self.size[1]);
                let sum = (fx * FLOAT_SEED[0] + self.seed as f32) + fz * FLOAT_SEED[1];
                (sum as i64) as u32
            }
        }
    }

    /// The hex's site: its centre and the two jitter draws (FACT, `FUN_140951bc0`).
    fn site(&self, hex: Hex) -> [f32; 2] {
        let centre = hex.centre(self.size);
        let u = lcg(self.cell_seed(centre));
        let v = lcg(u);
        let offset = |draw: u32, jitter: f32| ((draw as f32 * TWO_POW_M32) * 2.0 - 1.0) * jitter;
        [
            centre[0] + offset(u, self.jitter[0]),
            centre[1] + offset(v, self.jitter[1]),
        ]
    }
}

/// A world's zone layout: which zone every position and hex takes, as the client works it out.
#[derive(Debug, Clone)]
pub struct ZoneLayout {
    grid: Grid,
    seed: u32,
    zones: Vec<ZoneRule>,
    ring_random: bool,
    noise_scale: [f32; 2],
    /// The outermost ring: the largest `b` of the ring zones (`FUN_140947f30`).
    outer_ring: i32,
    /// The hexes the scattered zones drew, to the index of their zone.
    scattered: HashMap<Hex, usize>,
}

impl ZoneLayout {
    /// The layout of `spec` for the world seed `seed` (the world definition's f4). The scattered
    /// zones draw their hexes here, as the client draws them when it reads the zone list.
    #[must_use]
    pub fn new(spec: &ScenarioSpec, seed: u32) -> Self {
        Self {
            grid: Grid::new(seed, spec),
            seed,
            zones: spec.zones.clone(),
            ring_random: spec.ring_random,
            noise_scale: spec.noise_scale,
            outer_ring: outer_ring(&spec.zones),
            scattered: scatter(&spec.zones, seed),
        }
    }

    /// The zones, in the scenario's order.
    #[must_use]
    pub fn zones(&self) -> &[ZoneRule] {
        &self.zones
    }

    /// The hex size in blocks.
    #[must_use]
    pub fn hex_size(&self) -> [f32; 2] {
        self.grid.size
    }

    /// The jitter in blocks along x and z.
    #[must_use]
    pub fn jitter(&self) -> [f32; 2] {
        self.grid.jitter
    }

    /// The site of `hex`: its centre moved by its jitter.
    #[must_use]
    pub fn site(&self, hex: Hex) -> [f32; 2] {
        self.grid.site(hex)
    }

    /// The hex whose cell holds the position (x, z): the nearest site among the hex the position
    /// rounds to and the hexes the client tests after it, the hexes of the sites within two rings
    /// (`FUN_140952720`). On a tie the earlier of them wins, as the client takes the first polygon
    /// that holds the point.
    #[must_use]
    pub fn cell_at(&self, x: f32, z: f32) -> Hex {
        let size = self.grid.size;
        let home = Hex::at(x, z, size);
        let neighbourhood = std::iter::once(home)
            .chain(home.site_ring(1))
            .chain(home.site_ring(2))
            .map(|hex| {
                let [sx, sz] = self.grid.site(hex);
                Hex::at(sx, sz, size)
            });
        let mut best = home;
        let mut best_distance = self.distance_to_site(home, x, z);
        for hex in neighbourhood {
            let distance = self.distance_to_site(hex, x, z);
            if distance < best_distance {
                best = hex;
                best_distance = distance;
            }
        }
        best
    }

    fn distance_to_site(&self, hex: Hex, x: f32, z: f32) -> f64 {
        let [sx, sz] = self.grid.site(hex);
        let dx = f64::from(sx) - f64::from(x);
        let dz = f64::from(sz) - f64::from(z);
        dx * dx + dz * dz
    }

    /// The index of the zone at the position (x, z), `None` when the scenario has no zones (the
    /// client then gives a default zone of its own).
    #[must_use]
    pub fn zone_at(&self, x: f32, z: f32) -> Option<usize> {
        self.zone_of(self.cell_at(x, z))
    }

    /// The index of the zone `hex` takes (FACT, `FUN_140947320`; module docs), `None` when the
    /// scenario has no zones.
    #[must_use]
    pub fn zone_of(&self, hex: Hex) -> Option<usize> {
        if self.zones.is_empty() {
            return None;
        }
        let d = hex.distance(Hex::ORIGIN);
        let fixed = self
            .zones
            .iter()
            .position(|z| z.placement == Placement::Fixed && z.a == hex.q && z.b == hex.r);
        fixed
            .or_else(|| self.scattered.get(&hex).copied())
            .or_else(|| self.ring_zone(hex, d))
            .or_else(|| self.weighted_zone(hex, d))
            .or(Some(0))
    }

    /// Step 3 of [`ZoneLayout::zone_of`] (`FUN_1409477b0`).
    fn ring_zone(&self, hex: Hex, d: i32) -> Option<usize> {
        let ring = if self.outer_ring < d {
            self.outer_ring
        } else {
            d
        };
        let candidates: Vec<usize> = (0..self.zones.len())
            .filter(|&i| {
                let z = self.zones[i];
                z.placement == Placement::Ring && z.a <= ring && ring <= z.b
            })
            .collect();
        if candidates.is_empty() {
            return None;
        }
        let count = candidates.len() as i32;
        let pick = if self.ring_random {
            let w = (hex.r as u32)
                .wrapping_mul(RING_SEED[0])
                .wrapping_add((hex.q as u32).wrapping_mul(RING_SEED[1]))
                .wrapping_add(self.seed);
            XorShift128::new(w).range(0, count) as usize
        } else {
            angle_sector(hex, d, candidates.len())
        };
        Some(candidates[pick])
    }

    /// Step 4 of [`ZoneLayout::zone_of`] (`FUN_140947520`).
    fn weighted_zone(&self, hex: Hex, d: i32) -> Option<usize> {
        let candidates: Vec<usize> = (0..self.zones.len())
            .filter(|&i| {
                let z = self.zones[i];
                z.placement == Placement::Weighted && z.b <= d
            })
            .collect();
        if candidates.is_empty() {
            return None;
        }
        let total = candidates
            .iter()
            .fold(0i32, |sum, &i| sum.wrapping_add(self.zones[i].a));
        let [sx, sz] = self.grid.site(hex);
        let point = [
            f64::from(sx / self.noise_scale[0]),
            1.0,
            f64::from(sz / self.noise_scale[1]),
        ];
        let id = worley::nearest_id(point, self.seed);
        let drawn = XorShift128::new(id).range(0, total);
        let weights: Vec<i32> = candidates.iter().map(|&i| self.zones[i].a).collect();
        Some(candidates[weighted_pick(&weights, drawn)])
    }
}

/// The weighted walk of `FUN_140947520`: the draw is reduced by each weight in turn and the first
/// weight that brings it below 1 wins, the last when none does. So the first of the weights gets
/// one value more than its weight and the last one value less (FACT, a quirk the port keeps).
fn weighted_pick(weights: &[i32], drawn: i32) -> usize {
    let mut left = drawn;
    for (i, &weight) in weights.iter().enumerate() {
        left = left.wrapping_sub(weight);
        if left < 1 {
            return i;
        }
    }
    weights.len().saturating_sub(1)
}

/// The outermost ring: the largest `b` of the ring zones, i32::MIN without one, and 0 when it is
/// i32::MAX (FACT, `FUN_140947f30`, which tests for i32::MAX, not for its own start value).
fn outer_ring(zones: &[ZoneRule]) -> i32 {
    let outer = zones
        .iter()
        .filter(|z| z.placement == Placement::Ring)
        .fold(i32::MIN, |outer, z| outer.max(z.b));
    if outer == i32::MAX { 0 } else { outer }
}

/// The sector of a ring that the angle split gives `hex` (`FUN_1409477b0`): `int((atan2(1.5 r,
/// √3 (r/2 + q)) + π) / 2π × 6d) mod count`, in f32.
fn angle_sector(hex: Hex, d: i32, count: usize) -> usize {
    let r = hex.r as f32;
    let q = hex.q as f32;
    let y = ((1.0f32 * 3.0) * 0.5) * r;
    let x = (r * 0.5 + q) * (hex::SQRT3 * 1.0);
    let turn = f32::from_bits(0x3E22_F983);
    let sector = ((y.atan2(x) + std::f32::consts::PI) * turn) * (d.wrapping_mul(6) as f32);
    let sector = i64::from(sector as i32) as u64;
    (sector % count as u64) as usize
}

/// The hexes the scattered zones draw, to their zone's index (FACT, `FUN_140946180`). For each
/// scattered zone in order: the cells of its rings in the map's ring order, a TinyMT32 seeded
/// with the world seed, one draw for the first candidate, then for each of its `count` hexes a
/// redraw while the candidate is taken (by a fixed zone or an earlier draw), at most
/// max(4, hexes taken so far) redraws; a candidate found free only by the redraw past that limit
/// is dropped, and one more draw gives the next hex's candidate.
fn scatter(zones: &[ZoneRule], seed: u32) -> HashMap<Hex, usize> {
    scatter_with(zones, |_| TinyMt32::new(seed))
}

/// [`scatter`] with the generator of each zone made by `rng` (its zone's index), for tests.
fn scatter_with<R: Draw>(
    zones: &[ZoneRule],
    mut rng: impl FnMut(usize) -> R,
) -> HashMap<Hex, usize> {
    let mut drawn = HashMap::new();
    if !zones.iter().any(|z| z.placement == Placement::Scattered) {
        return drawn;
    }
    let mut taken: HashSet<Hex> = zones
        .iter()
        .filter(|z| z.placement == Placement::Fixed)
        .map(|z| Hex::new(z.a, z.b))
        .collect();
    for (index, zone) in zones.iter().enumerate() {
        if zone.placement != Placement::Scattered {
            continue;
        }
        let first = zone.a.min(zone.b).max(0);
        let last = zone.a.max(zone.b).min(MAX_SCATTER_RING);
        let mut cells = Vec::new();
        for ring in first..=last {
            cells.extend(Hex::ORIGIN.ring(ring as u32));
        }
        if cells.is_empty() {
            continue;
        }
        let len = cells.len() as i32;
        let mut rng = rng(index);
        let mut candidate = cells[rng.range(0, len) as usize];
        for _ in 0..zone.count.max(0) {
            let limit = taken.len().max(4);
            let mut redraws = 0;
            let mut free = true;
            while taken.contains(&candidate) {
                if redraws > limit {
                    free = false;
                    break;
                }
                candidate = cells[rng.range(0, len) as usize];
                redraws += 1;
            }
            if free && redraws <= limit {
                taken.insert(candidate);
                drawn.insert(candidate, index);
            }
            candidate = cells[rng.range(0, len) as usize];
        }
    }
    drawn
}

#[cfg(test)]
mod tests;
