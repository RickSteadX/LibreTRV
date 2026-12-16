//! The zone layout of a world as the client computes it from `WORLD_DATA`, ported bit for bit
//! (FACT, docs/research/w2-zone-layout-and-map.md sections 3 and 4).
//!
//! The client works out which zone every position lies in by itself, from the world definition's
//! seed and its scenario's zone list, and its world map draws those zones. Adventure-world terrain
//! made from the zone this layout gives each block column therefore agrees with the map everywhere.
//! A position belongs to the hex ([`Hex`]) whose jittered site
//! ([`CellSeeds`]) is nearest ([`ZoneLayout::cell_at`]; the client's Voronoi test `FUN_140953170`,
//! `FUN_140951bc0`, picks the same except on a border, INFERRED, w2 section 4.1), and a hex takes
//! its zone by the first rule of [`ZoneLayout::zone_of`] (`FUN_140947320`): fixed, scattered, ring,
//! weighted, else the first zone. Each quirk of the exe is kept; not ported: the last bit of
//! `atan2f` (INFERRED equal).
//!
//! The client's borders are not the straight Voronoi edges but wavy lines: it warps every cell's
//! outline ([`warp`]). [`ZoneLayout::warped_cell_at`] gives the cell whose warped outline holds a
//! position, which is what the client shows there; [`ZoneLayout::cell_at`] the straight one. The
//! client tests a block column at its corner; trvd tests the prime worlds' and the Sky Realm's
//! at its centre, the adventure2 files' as they say ([`ZoneTest`], [`ZoneLayout::column_hex`]).
//! Within its zone a hex takes the main ground or an alternate ([`ground_slot`], [`ZoneOf`]).

mod hex;
mod rng;
mod warp;
mod worley;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

pub use hex::Hex;
pub(crate) use hex::NEIGHBOURHOOD;
use rng::{Draw, TinyMt32, XorShift128, lcg};
pub use warp::warp;
use warp::{BORDER_REACH, Outline};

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

/// Where a block column's zone is tested ([`ZoneLayout::column_hex`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ZoneTest {
    /// At its centre (x + 0.5, z + 0.5): trvd's test of the prime worlds and the Sky Realm (ours,
    /// their goldens' until a re-baseline).
    #[default]
    Centre,
    /// At its corner (x, z), as the client tests it (FACT, the layout port: the block corner;
    /// OBSERVED, the corner labels agree with the ground's family on 99.55 % of the border columns
    /// against 91.38 % at the centre, notes/sky/gap-1-4.md section 1).
    Corner,
}

/// Which of its zone's grounds a hex takes ([`ground_slot`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// The zone's own biome.
    Main,
    /// The zone's f20 entry of this index.
    Alternate(usize),
}

/// The ground slot of `hex` in a zone of `f21` with `alternates` f20 entries (FACT
/// `FUN_140946b00`): with f21 2, a hex whose q and r are both odd takes an f20 entry, drawn by
/// xorshift128 from 12345 r + 1103515245 q (the draw INFERRED as the ring draw's range; with one
/// entry no draw counts); every other hex the main ground.
#[must_use]
pub fn ground_slot(hex: Hex, f21: i32, alternates: usize) -> Slot {
    let odd = |v: i32| v.rem_euclid(2) == 1;
    if f21 != 2 || alternates == 0 || !odd(hex.q) || !odd(hex.r) {
        return Slot::Main;
    }
    let w = (hex.r as u32)
        .wrapping_mul(RING_SEED[0])
        .wrapping_add((hex.q as u32).wrapping_mul(RING_SEED[1]));
    // Fewer than 2^31 alternates: the conversions are exact.
    Slot::Alternate(XorShift128::new(w).range(0, alternates as i32) as usize)
}

/// A hex's zone and its ground there (`crate::worlds::Recipe::zone_of_hex`): its zone (`host`),
/// the ground it takes, and whether that is the zone's alternate ([`ground_slot`]). At a border
/// an alternate is its own zone: the margin's identity is (`host`, `alt`) (notes/sky/plan.md U1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZoneOf {
    /// The zone's index.
    pub host: usize,
    /// The ground: the alternate's biome, else the zone's.
    pub ground: crate::worlds::Biome,
    /// Whether the hex takes an alternate.
    pub alt: bool,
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
    /// Where a block column's zone is tested (trvd's, not the wire's).
    pub zone_test: ZoneTest,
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
    zone_test: ZoneTest,
    /// The outermost ring: the largest `b` of the ring zones (`FUN_140947f30`).
    outer_ring: i32,
    /// The hexes the scattered zones drew, to the index of their zone.
    scattered: HashMap<Hex, usize>,
    /// The warped outlines worked out so far, shared by the layout's clones.
    outlines: Arc<Mutex<HashMap<Hex, Arc<Outline>>>>,
}

/// The most outlines a layout keeps before it starts anew (ours): some hundreds of hexes around
/// the players, each a few dozen points.
const OUTLINES: usize = 4_096;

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
            zone_test: spec.zone_test,
            outer_ring: outer_ring(&spec.zones),
            scattered: scatter(&spec.zones, seed),
            outlines: Arc::default(),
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
        self.nearest(&Around::new(&self.grid, x, z), x, z)
    }

    /// [`ZoneLayout::cell_at`] among `around`, the neighbourhood of the position (x, z).
    fn nearest(&self, around: &Around, x: f32, z: f32) -> Hex {
        let size = self.grid.size;
        let home = around.hexes[0];
        let mut best = home;
        let mut best_distance = squared_to(around.sites[0], x, z);
        // Each hex of the neighbourhood stands for the hex its site rounds to.
        for (&hex, &site) in around.hexes.iter().zip(&around.sites) {
            let rounded = Hex::at(site[0], site[1], size);
            let at = if rounded == hex {
                site
            } else {
                self.grid.site(rounded)
            };
            let distance = squared_to(at, x, z);
            if distance < best_distance {
                best = rounded;
                best_distance = distance;
            }
        }
        best
    }

    /// The hex whose warped outline holds the position (x, z), as the client finds it
    /// (`FUN_140953170`, module docs): the hex the position rounds to, else the first of the hexes
    /// within two rings around it whose outline holds it. Farther than the warp reaches from every
    /// straight border, that is the nearest site's ([`ZoneLayout::cell_at`]), which needs no
    /// outline; in a gap between outlines (a hair wide at most) it is too.
    #[must_use]
    pub fn warped_cell_at(&self, x: f32, z: f32) -> Hex {
        let around = Around::new(&self.grid, x, z);
        let straight = self.nearest(&around, x, z);
        // The position's own hex's neighbourhood is the one around it.
        let border = if straight == around.hexes[0] {
            bisector_distance(around.sites[0], &around.sites[1..], x, z)
        } else {
            self.border_distance(straight, x, z)
        };
        if border > BORDER_REACH {
            return straight;
        }
        (around.hexes.into_iter())
            .find(|&hex| self.outline(hex).holds(x, z))
            .unwrap_or(straight)
    }

    /// The point the zone of the block column (x, z) is tested at: its corner or its centre, as
    /// the layout's [`ZoneTest`] says.
    #[must_use]
    pub fn column_point(&self, x: i32, z: i32) -> [f32; 2] {
        match self.zone_test {
            ZoneTest::Centre => [x as f32 + 0.5, z as f32 + 0.5],
            ZoneTest::Corner => [x as f32, z as f32],
        }
    }

    /// The hex of the block column (x, z), its borders warped: [`ZoneLayout::warped_cell_at`] of
    /// its [`ZoneLayout::column_point`].
    #[must_use]
    pub fn column_hex(&self, x: i32, z: i32) -> Hex {
        let [px, pz] = self.column_point(x, z);
        self.warped_cell_at(px, pz)
    }

    /// The index of the zone at the position (x, z) as the client shows it: the zone of
    /// [`ZoneLayout::warped_cell_at`]'s hex.
    #[must_use]
    pub fn warped_zone_at(&self, x: f32, z: f32) -> Option<usize> {
        self.zone_of(self.warped_cell_at(x, z))
    }

    /// How far the position (x, z) lies from the straight border of `hex`'s cell, at least: its
    /// distance to the nearest bisector between `hex`'s site and the sites within two rings.
    #[must_use]
    pub fn border_distance(&self, hex: Hex, x: f32, z: f32) -> f64 {
        let around = hex.within_two().map(|hex| self.grid.site(hex));
        bisector_distance(around[0], &around[1..], x, z)
    }

    /// The edges of `hex`'s warped outline ([`ZoneLayout::warped_cell_at`]'s), in order: each its
    /// warped points, its far corner left out (the next edge's first point), and the hex across it
    /// (`None` where the outline's box cuts the cell).
    pub(crate) fn warped_edges(&self, hex: Hex) -> Vec<(Vec<[f32; 2]>, Option<Hex>)> {
        let around = hex.within_two();
        let others: Vec<[f32; 2]> = (around[1..].iter())
            .map(|&other| self.grid.site(other))
            .collect();
        let [cx, cz] = hex.centre(self.grid.size);
        let [sx, sz] = self.grid.size.map(|v| 2.0 * v);
        let edges = warp::edges(
            self.grid.site(hex),
            &others,
            [cx - sx, cz - sz],
            [cx + sx, cz + sz],
        );
        (edges.into_iter())
            .map(|(points, along)| (points, along.map(|index| around[index + 1])))
            .collect()
    }

    /// The warped outline of `hex`'s cell: its Voronoi cell among the sites within two rings,
    /// clipped to its centre ± two sizes (FACT, w2 section 4.1), warped ([`warp`]).
    fn outline(&self, hex: Hex) -> Arc<Outline> {
        let lock = || self.outlines.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(outline) = lock().get(&hex) {
            return Arc::clone(outline);
        }
        let others: Vec<[f32; 2]> = (hex.within_two()[1..].iter())
            .map(|&other| self.grid.site(other))
            .collect();
        let [cx, cz] = hex.centre(self.grid.size);
        let [sx, sz] = self.grid.size.map(|v| 2.0 * v);
        let built = Arc::new(warp::outline(
            self.grid.site(hex),
            &others,
            [cx - sx, cz - sz],
            [cx + sx, cz + sz],
        ));
        let mut outlines = lock();
        if outlines.len() >= OUTLINES {
            outlines.clear();
        }
        outlines.insert(hex, Arc::clone(&built));
        built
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

/// The hex a position rounds to and the hexes within two rings of it ([`Hex::within_two`]),
/// with their sites.
struct Around {
    hexes: [Hex; NEIGHBOURHOOD],
    sites: [[f32; 2]; NEIGHBOURHOOD],
}

impl Around {
    fn new(grid: &Grid, x: f32, z: f32) -> Self {
        let hexes = Hex::at(x, z, grid.size).within_two();
        Self {
            hexes,
            sites: hexes.map(|hex| grid.site(hex)),
        }
    }
}

/// The distance from the position (x, z) to the nearest bisector between the site `own` and
/// each of `others`.
fn bisector_distance(own: [f32; 2], others: &[[f32; 2]], x: f32, z: f32) -> f64 {
    let [sx, sz] = own.map(f64::from);
    let (px, pz) = (f64::from(x), f64::from(z));
    let squared = |dx: f64, dz: f64| dx * dx + dz * dz;
    let own = squared(px - sx, pz - sz);
    others
        .iter()
        .map(|&other| {
            let [ox, oz] = other.map(f64::from);
            let theirs = squared(px - ox, pz - oz);
            (theirs - own) / (2.0 * squared(ox - sx, oz - sz).sqrt())
        })
        .fold(f64::INFINITY, f64::min)
}

/// The squared distance from the site `[sx, sz]` to the position (x, z).
fn squared_to([sx, sz]: [f32; 2], x: f32, z: f32) -> f64 {
    let dx = f64::from(sx) - f64::from(x);
    let dz = f64::from(sz) - f64::from(z);
    dx * dx + dz * dz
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
