//! What lies under an adventure world's ground (docs/worldgen.md section 8, docs/worlds-plan.md
//! step W6): caves and ore.
//!
//! - **Caves** are tunnels where two fields of 3D value noise both lie near 0 (`CaveField`):
//!   a cell under the surface is carved to air of light 0 when the sum of the two fields' squares
//!   falls below the square of its biome's cave radius ([`Biome::caves`]). The fields are sampled
//!   on a lattice of [`CAVE_STEP`] blocks and read between its points trilinearly, so a map
//!   column and a cell read alone get the same answer. Caves stay above the floor, narrow to an
//!   end [`CAVE_DEPTH`] blocks under the surface and to a mouth at it (`narrowing`), open to the
//!   sky where a tunnel runs near the surface, and never run within reach of the spawn's plateau
//!   or under the shore and the sea. An opening's shaft, the carved cells from the surface down to the first uncarved
//!   one, takes the sky's light, as the air above the ground does (ours; INFERRED, the official
//!   worlds' covered air is mostly dark, what lights their openings is not measured).
//! - **Ore** is the install's resource block, kind 27 ([`ORE_KIND`]), its value the ore's model
//!   (FACT, the client registers the models of 32 ores by value, `FUN_140454310`): clusters around
//!   spots on a lattice of [`ORE_STEP`] blocks, each with a chance by its biome
//!   ([`Biome::ores`]), a radius drawn from 0.8 to 2 blocks and a value drawn by the world's tier
//!   and the biome ([`ore_values`]); a cluster replaces the ground cells within its radius but
//!   the surface's, and some of them, never air, water or the floor.
//!
//! OBSERVED in the official worlds (docs/worldgen.md section 8): covered air holds 0.6 to 10 % of
//! the land biomes' ground, at a median 11 to 24 blocks down, at light 0 in 75 to 100 % of its
//! cells; caves of 8 cells or more number 3 to 12 per 10,000 block columns, and half to nearly
//! all of them open to the sky. Ore cells number 0.007 to 0.028 per block column, at a median 14
//! to 30 blocks under the surface, in clusters of a median 1 or 2 cells and at most 15 to 67; a
//! Novice world's are all common ore, the higher tiers' a mix. troved's measure the same way
//! (the private measurement's synthetic twin, a Novice world's 1,048,576 block columns): covered
//! air 4.2 to 5.1 % at a median 19 to 21 blocks down, 3.1 to 4.9 caves per 10,000 block columns,
//! 33 to 50 % of them open, 1 to 3 % of the land's block columns open; ore 0.016 to 0.018 per
//! block column at a median 22 to 25 blocks.

use trove_content::kiwi::Cell;

use crate::columns::SOLID_LIGHT;
use crate::worldgen::{mix, smoothstep};
use crate::worlds::{Biome, ZoneLevel};

/// The resource block's kind (FACT, the exe's `$Block_Resource_name` type; the install's
/// `placeable/block/resource/ore_common` is kind 27, value 0).
pub const ORE_KIND: u16 = 27;

/// The lattice of the cave fields' samples, in blocks (ours).
pub const CAVE_STEP: i32 = 4;

/// How far under the surface caves reach, in blocks (ours; OBSERVED, the official covered air
/// lies at the ninetieth percentile 22 to 48 blocks under the surface).
pub const CAVE_DEPTH: i32 = 44;

/// The lowest cave cell (ours): two blocks above the floor's four layers.
pub const CAVE_FLOOR: i32 = 6;

/// The lattice of the ore clusters' spots, in blocks (ours).
pub const ORE_STEP: i32 = 12;

/// How deep under the surface a cluster's spot lies at most, in blocks (ours; OBSERVED, the
/// official land biomes' ore lies at a median 14 to 30 blocks down, at the ninetieth percentile
/// 21 to 60).
pub const ORE_DEPTH: i32 = 48;

/// Covered air: a carved cell, no block and no light (OBSERVED: light 0 in 89 % of the official
/// caves' cells).
pub const CAVE_AIR: Cell = Cell {
    kind: 0,
    data: 0,
    light: 0,
};

/// Each ore model's value and name (FACT, the models `FUN_140454310` registers by value): the
/// value the resource block's cell holds, and the name of its models `ore_<name>_00` to `_02`.
pub const ORE_MODELS: [(u32, &str); 32] = [
    (0, "common"),
    (1, "uncommon"),
    (2, "rare"),
    (3, "fire"),
    (4, "star"),
    (5, "recipe"),
    (6, "ice"),
    (8, "sky"),
    (9, "cinnabar"),
    (10, "cryptic"),
    (11, "gleamstone"),
    (12, "builderite"),
    (13, "ancientgears"),
    (14, "moonstone"),
    (15, "quirkstone"),
    (16, "lunarium"),
    (17, "blazine"),
    (18, "sparkzite"),
    (19, "everlight"),
    (20, "geminite"),
    (21, "chronozine"),
    (22, "mightstone"),
    (23, "buildersbox"),
    (24, "builderschest"),
    (25, "buildersvault"),
    (26, "nitroglitterine"),
    (27, "veridium"),
    (29, "gl_upper"),
    (30, "gl_lower"),
    (31, "maxuber1"),
    (32, "maxuber2"),
    (33, "maxuber3"),
];

/// The name of the ore model of value `value`.
#[must_use]
pub fn ore_name(value: u32) -> Option<&'static str> {
    ORE_MODELS
        .iter()
        .find(|&&(at, _)| at == value)
        .map(|&(_, name)| name)
}

/// The ore cell of value `value`.
#[must_use]
pub const fn ore_cell(value: u32) -> Cell {
    Cell {
        kind: ORE_KIND,
        data: value,
        light: SOLID_LIGHT,
    }
}

impl Biome {
    /// How wide the biome's caves run: the radius of its tunnels in the fields' units, 0 for none
    /// (ours, set so that a land biome's covered air holds some 4 % of its ground, as the official
    /// worlds' hold 0.6 to 10 %; OBSERVED, the peaceful hills' and the tundra's hold the most, the
    /// sea's none, and the two-level biome's 25 % is its upper level's overhang, which troved's
    /// heightmap does not have).
    #[must_use]
    pub fn caves(self) -> f64 {
        match self {
            Self::Sea | Self::Giantlands => 0.0,
            Self::Peaceful | Self::Tundra => 0.20,
            Self::Candy => 0.13,
            Self::Frontier | Self::Dino => 0.17,
            Self::Highlands | Self::Undead | Self::Fae | Self::Dragon | Self::Radiant => 0.185,
        }
    }

    /// The chance that an ore spot of the biome holds a cluster (ours, set so that a land biome
    /// holds some 0.017 ore cells per block column, as the official worlds' land biomes hold
    /// 0.007 to 0.028).
    #[must_use]
    pub fn ores(self) -> f64 {
        match self {
            Self::Sea => 0.0,
            _ => 0.32,
        }
    }
}

/// The ore values of a world of `tier` in `biome`, with their weights (ours; OBSERVED, a Novice
/// world's ore is common but for some cinnabar, the higher tiers' about two thirds common, a
/// fifth uncommon and the rest rare, fire and star; the tundra adds ice and the two-level biome
/// its own upper and lower ores; cinnabar lies in one Novice world's second highlands, at 5 %, not
/// in another's, so troved's one highlands holds 3 %).
#[must_use]
pub fn ore_values(tier: ZoneLevel, biome: Biome) -> Vec<(u32, u32)> {
    let novice = tier == ZoneLevel::NOVICE;
    let mut values = if novice {
        vec![(0, 97)]
    } else {
        vec![(0, 66), (1, 22), (2, 6), (3, 5), (4, 1)]
    };
    match biome {
        Biome::Highlands => values.push((9, 3)),
        Biome::Tundra if !novice => values.push((6, 7)),
        Biome::Giantlands if !novice => values.extend([(29, 4), (30, 8)]),
        _ => {}
    }
    values
}

/// A fraction in 0 to 1 from a hash: its top 53 bits, exact in an `f64`.
pub(crate) fn unit(hash: u64) -> f64 {
    (hash >> 11) as f64 / (1u64 << 53) as f64
}

/// The noise's value at the lattice point `(ix, iy, iz)` of `octave`, in -1 to 1.
fn lattice3(seed: u64, octave: u32, ix: i64, iy: i64, iz: i64) -> f64 {
    let hash =
        mix(seed ^ mix(u64::from(octave) ^ mix(ix as u64 ^ mix(iy as u64 ^ mix(iz as u64)))));
    2.0 * unit(hash) - 1.0
}

/// The quintic fade, `6t^5 - 15t^4 + 10t^3`.
fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// 3D value noise of `octave` with lattice spacing `wave` along x and z and `rise` along y, in
/// -1 to 1.
fn value_noise3(seed: u64, octave: u32, at: [f64; 3], wave: f64, rise: f64) -> f64 {
    let (fx, fy, fz) = (at[0] / wave, at[1] / rise, at[2] / wave);
    let (cx, cy, cz) = (fx.floor(), fy.floor(), fz.floor());
    let (tx, ty, tz) = (fade(fx - cx), fade(fy - cy), fade(fz - cz));
    // Whole numbers far inside the range of an i64: the conversions are exact.
    let (ix, iy, iz) = (cx as i64, cy as i64, cz as i64);
    let corner = |dx: i64, dy: i64, dz: i64| lattice3(seed, octave, ix + dx, iy + dy, iz + dz);
    let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
    let x00 = lerp(corner(0, 0, 0), corner(1, 0, 0), tx);
    let x10 = lerp(corner(0, 1, 0), corner(1, 1, 0), tx);
    let x01 = lerp(corner(0, 0, 1), corner(1, 0, 1), tx);
    let x11 = lerp(corner(0, 1, 1), corner(1, 1, 1), tx);
    lerp(lerp(x00, x10, ty), lerp(x01, x11, ty), tz)
}

/// Two octaves of 3D value noise, wavelengths λ and λ/2, weights 1 and 1/2, in -1 to 1.
fn fractal3(seed: u64, at: [f64; 3], wave: f64, rise: f64) -> f64 {
    let first = value_noise3(seed, 0, at, wave, rise);
    let second = value_noise3(seed, 1, at, wave / 2.0, rise / 2.0);
    (first + 0.5 * second) / 1.5
}

/// The longest wavelength of the cave fields along x and z, in blocks (ours, set so that the
/// caves number as the official ones do).
const CAVE_WAVE: f64 = 36.0;

/// The longest wavelength of the cave fields along y, in blocks (ours): flatter than wide.
const CAVE_RISE: f64 = 24.0;

/// The two cave fields of a world, sampled on the lattice of [`CAVE_STEP`] blocks.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CaveField {
    seeds: [u64; 2],
}

impl CaveField {
    /// The fields of the world whose noise seed is `seed`.
    pub(crate) fn new(seed: u64) -> Self {
        Self {
            seeds: [mix(seed ^ 0xCA7E_0001), mix(seed ^ 0xCA7E_0002)],
        }
    }

    /// The sum of the two fields' squares at the lattice point `(x, y, z)`, in blocks.
    pub(crate) fn sample(&self, x: i32, y: i32, z: i32) -> f64 {
        let at = [f64::from(x), f64::from(y), f64::from(z)];
        let a = fractal3(self.seeds[0], at, CAVE_WAVE, CAVE_RISE);
        let b = fractal3(self.seeds[1], at, CAVE_WAVE, CAVE_RISE);
        a * a + b * b
    }

    /// The field at the cell `(x, y, z)`: the trilinear reading of the lattice's eight points
    /// around it, `corners` the samples at its lattice cell's corners, x fastest, then y, then z.
    pub(crate) fn at(corners: &[f64; 8], x: i32, y: i32, z: i32) -> f64 {
        let step = f64::from(CAVE_STEP);
        let t = |v: i32| f64::from(v.rem_euclid(CAVE_STEP)) / step;
        let (tx, ty, tz) = (t(x), t(y), t(z));
        let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
        let x00 = lerp(corners[0], corners[1], tx);
        let x10 = lerp(corners[2], corners[3], tx);
        let x01 = lerp(corners[4], corners[5], tx);
        let x11 = lerp(corners[6], corners[7], tx);
        lerp(lerp(x00, x10, ty), lerp(x01, x11, ty), tz)
    }
}

/// A cave's width at the surface, as a share of its width below (ours): its mouth.
pub const CAVE_MOUTH: f64 = 0.6;

/// How much a cave narrows towards the surface and towards its end: its radius's factor at
/// `depth` blocks under the surface (ours): [`CAVE_MOUTH`] at the surface, the whole from 8 blocks
/// down to 12 blocks before [`CAVE_DEPTH`], fading to nothing there. A tunnel near the surface
/// opens to the sky through a mouth narrower than itself. Kept wide to the surface (the mouth 1),
/// the caves opened a tenth of the land's block columns, and the real client's player fell into
/// one 18 blocks deep within 60 blocks of the spawn (owner's rig, 2026-10-26); with this mouth
/// they open 1 to 3 %.
pub(crate) fn narrowing(depth: i32) -> f64 {
    let top = CAVE_MOUTH + (1.0 - CAVE_MOUTH) * smoothstep(f64::from(depth) / 8.0);
    top * smoothstep(f64::from(CAVE_DEPTH - depth) / 12.0)
}
