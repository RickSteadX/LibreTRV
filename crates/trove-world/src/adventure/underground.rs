//! What lies under an adventure world's ground and on it (docs/worldgen.md section 8,
//! docs/worlds-plan.md steps W6 and W7b): caves and ore.
//!
//! - **Caves** are tunnels where two fields of 3D value noise both lie near 0 (`CaveField`):
//!   a cell under the surface is carved to air of light 0 when the sum of the two fields' squares
//!   falls below the square of its column's cave radius. The fields are sampled on a lattice of
//!   [`CAVE_STEP`] blocks and read between its points trilinearly, so a map column and a cell read
//!   alone get the same answer. Caves run only in cave regions, 12 to 17 % of the land
//!   ([`CAVE_REGION_LEVEL`]), [`CAVE_SIZE`] times as wide as their biome's radius
//!   ([`Biome::caves`]), under ground at least [`CAVE_MIN_HEIGHT`] high, above the floor, to an
//!   end [`CAVE_DEPTH`] blocks down (`narrowing`), and never within reach of the spawn's plateau.
//!   They keep a roof of [`CAVE_MOUTH_DEPTH`] blocks but at their mouths: from a spot on a
//!   lattice of [`CAVE_MOUTH_STEP`] blocks inside a cave region, by [`CAVE_MOUTH_CHANCE`], a
//!   passage climbs from the floor of the cave under it to the surface at [`CAVE_MOUTH_SLOPE`],
//!   [`CAVE_MOUTH_WIDTH`] wide and [`CAVE_MOUTH_HEIGHT`] high, on a floor no cave carves
//!   ([`CAVE_MOUTH_FLOOR`]), so that every mouth leads down to a cave without a drop. A mouth's
//!   cells open to the sky take the sky's light, as the air above the ground does (ours;
//!   INFERRED, the official worlds' covered air is mostly dark, what lights their openings is not
//!   measured).
//! - **Ore** is the install's resource block, kind 27 ([`ORE_KIND`]), its value the ore's model
//!   (FACT, the client registers the models of 32 ores by value, `FUN_140454310`; value 0 is
//!   Shapestone, 1 Formicite, 2 Infinium, 3 Primordial Flame, 6 Glacial Shard by their items'
//!   names in the install). It comes in three places, as in the official worlds: clusters buried
//!   around spots on a lattice of [`ORE_STEP`] blocks ([`Biome::ores`]); clusters standing on the
//!   ground around spots on a lattice of [`SURFACE_ORE_STEP`] blocks ([`Biome::surface_ores`]),
//!   whole above it and sinking into it; and patches on the caves' walls, around spots in the cave
//!   regions ([`CAVE_ORE_CHANCE`], [`CAVE_WALL`]). A cluster's value is drawn by the world's tier
//!   and the biome ([`ore_values`]), and above Novice some of its cells are fire ore
//!   ([`Biome::fire_vein`]). Buried ore never takes the surface, air, water or the floor.
//!
//! OBSERVED in the official worlds (docs/worldgen.md section 8): covered air holds 0.6 to 10 % of
//! the land biomes' ground, at a median 11 to 24 blocks down, at light 0 in 75 to 100 % of its
//! cells; caves of 8 cells or more number 3 to 12 per 10,000 block columns. Ore cells number 0.006
//! to 0.018 per block column; 9 to 37 % of them stand on the ground, 15 to 40 % line the caves'
//! walls and 45 to 57 % lie buried, in clusters of a median 1 to 3 cells; a Novice world's ore is
//! all common but for some cinnabar, the higher tiers' a mix. After the owner's playtest of
//! 2026-10-26 troved's caves come a quarter as often and bigger, and its ore more often than the
//! official worlds' (the private measurement's synthetic twin, a Novice world's 1,048,576 block
//! columns): covered air 2.1 to 6.1 %, 0.2 to 0.7 caves per 10,000 block columns, 0.18 to 0.87 %
//! of the land's block columns open (four worlds), against 3.1 to 4.9 and 1.3 to 2.8 % before; ore
//! 0.027 to 0.041 per block column, 26 to 37 % on the ground, 12 to 27 % in the caves' walls, the
//! rest buried.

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

/// The longest wavelength of the noise that marks the cave regions, in blocks (ours).
pub const CAVE_REGION_WAVE: f64 = 224.0;

/// The noise level above which a cave region lies (ours, set so that the regions take 12 to 17 %
/// of the land, measured on four worlds: caves come a quarter as often as before step W7b and
/// bigger, the owner's call after the playtest of 2026-10-26).
pub const CAVE_REGION_LEVEL: f64 = 0.27;

/// Over how much of the noise a region's caves narrow to nothing at its edge (ours).
pub const CAVE_REGION_EDGE: f64 = 0.08;

/// How much wider caves run inside their regions than a biome's radius gives (ours): fewer caves,
/// bigger ones.
pub const CAVE_SIZE: f64 = 1.9;

/// The lowest surface caves run under, and over how many blocks above it they grow to their
/// width (ours): none under the plains by the sea.
pub const CAVE_MIN_HEIGHT: i32 = super::SEA_LEVEL + 12;

/// The caves' roof, in blocks (ours): no cave runs less deep but through a mouth, so that a
/// tunnel that only nears the surface carves nothing.
pub const CAVE_MOUTH_DEPTH: i32 = 6;

/// The lattice of the mouths' spots, in blocks (ours).
pub const CAVE_MOUTH_STEP: i32 = 32;

/// The chance of a mouth's spot inside a cave region holding a mouth, when a cave runs under it
/// (ours).
pub const CAVE_MOUTH_CHANCE: f64 = 0.7;

/// How many blocks a mouth's floor climbs for every block along the ground (ours: 45 degrees, a
/// stair of single blocks; the owner's playtest of 2026-10-26 asked for diagonal mouths, not a
/// drop).
pub const CAVE_MOUTH_SLOPE: f64 = 1.0;

/// A mouth's half width, least and most, in blocks (ours).
pub const CAVE_MOUTH_WIDTH: [f64; 2] = [4.0, 6.0];

/// A mouth's height over its floor, in blocks (ours).
pub const CAVE_MOUTH_HEIGHT: f64 = 7.0;

/// How thick the floor under a mouth stays where the mouth crosses a cave, in blocks (ours): a
/// ramp down to the cave's floor rather than a drop.
pub const CAVE_MOUTH_FLOOR: f64 = 3.0;

/// How far above its spot's surface a mouth's floor climbs, in blocks (ours): past ground that
/// rises along its way.
pub const CAVE_MOUTH_RISE: f64 = 8.0;

/// The lattice of the ore clusters' spots, in blocks (ours).
pub const ORE_STEP: i32 = 12;

/// How deep under the surface a cluster's spot lies at most, in blocks (ours; OBSERVED, the
/// official land biomes' ore lies at a median 14 to 30 blocks down, at the ninetieth percentile
/// 21 to 60).
pub const ORE_DEPTH: i32 = 48;

/// The lattice of the surface clusters' spots, in blocks (ours, set near the official worlds'
/// 0.4 to 1.3 surface clusters per 1,000 block columns, OBSERVED).
pub const SURFACE_ORE_STEP: i32 = 28;

/// How far above the surface a surface cluster's cells reach at most (its centre at most a block
/// up, its radius under three; OBSERVED, the official ones reach a median 1 to 2 blocks above
/// the ground, at the ninetieth percentile 3 to 4).
pub const SURFACE_ORE_REACH: i32 = 4;

/// The chance of a wall spot in a cave region holding a patch of ore on the caves' walls (ours;
/// OBSERVED, the official worlds' cave walls hold a fifth to a third of their ore, in clusters of
/// a median 3 cells, at the ninetieth percentile 12 to 19, bigger than the buried ones).
pub const CAVE_ORE_CHANCE: f64 = 0.6;

/// How far past a tunnel's radius its wall reaches, as a factor of the radius (ours): a wall
/// patch's cells are ore only there.
pub const CAVE_WALL: f64 = 1.2;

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
            _ => 0.18,
        }
    }

    /// The chance that a surface spot of the biome holds a cluster on the ground (ours; OBSERVED,
    /// a fifth to a quarter of the official worlds' ore lies above the surface, 0.4 to 1.3
    /// clusters per 1,000 block columns; FACT, the install's texts: Shapestone and Formicite "can
    /// be found on or below the surface").
    #[must_use]
    pub fn surface_ores(self) -> f64 {
        match self {
            Self::Sea => 0.0,
            _ => 0.45,
        }
    }

    /// The share of a non-Novice cluster's cells that are fire ore, value 3 (FACT, the install's
    /// text: Primordial Flame is "found within Shapestone, Formicite, and Infinium veins", and
    /// "in Neon City and the Dragonfire Peaks"; the shares ours, OBSERVED fire at 1 to 8 % of the
    /// higher tiers' ore and 28 % in the neon city).
    #[must_use]
    pub fn fire_vein(self) -> f64 {
        match self {
            Self::Dragon => 0.25,
            _ => 0.05,
        }
    }
}

/// The ore values of a cluster in a world of `tier` in `biome`, with their weights; fire ore
/// comes inside the clusters ([`Biome::fire_vein`]). The install holds no table of ore by tier
/// (its item and guide texts name biomes only, FACT), so the tiers' mixes are what the goldens
/// show (OBSERVED: a Novice world's ore is common but for some cinnabar; the Master, Adept 5 and
/// Uber 9 worlds' about two thirds common, a fifth uncommon, then rare, fire and star; the tundra
/// adds ice, FACT "found only within Permafrost zones", and the two-level biome its upper and
/// lower ores; cinnabar lies in one Novice world's second highlands at 5 %, not in another's, so
/// troved's one highlands holds 3 %). The Adept and Expert tiers, which no golden holds, step
/// from the Novice mix to the Master one (ours).
#[must_use]
pub fn ore_values(tier: ZoneLevel, biome: Biome) -> Vec<(u32, u32)> {
    let novice = tier == ZoneLevel::NOVICE;
    let mut values = match tier.get() {
        0 => vec![(0, 97)],
        1 => vec![(0, 85), (1, 15)],
        2 => vec![(0, 75), (1, 20), (2, 5)],
        _ => vec![(0, 70), (1, 22), (2, 7), (4, 1)],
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

/// How much a cave narrows towards its end: its radius's factor at `depth` blocks under the
/// surface (ours): the whole down to 12 blocks before [`CAVE_DEPTH`], fading to nothing there.
pub(crate) fn narrowing(depth: i32) -> f64 {
    smoothstep(f64::from(CAVE_DEPTH - depth) / 12.0)
}
