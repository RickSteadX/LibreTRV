//! The ground of an adventure world (docs/worldgen.md section 6, docs/worlds-plan.md step W4):
//! every map column generated, a pure function of the world of a tier ([`TierWorld`]) and the
//! position. The zone the client's own layout gives a block column ([`crate::zones`]) decides its
//! ground, so the map, which draws the same zones, and the ground agree at every block
//! (docs/research/w2-zone-layout-and-map.md section 8).
//!
//! # A block column
//!
//! The block column `(x, z)` takes the cell and the zone of its centre, `(x + 0.5, z + 0.5)`:
//!
//! 1. Each zone's biome has a height field of its own ([`BiomeGround`]): its base height plus its
//!    relief times [`OCTAVES`] octaves of value noise of its wavelength, seeded by the world's
//!    seed and the biome. A biome with a sub-biome ([`SubBiome`]) drops its ground to the
//!    sub-biome's where a noise of the sub-biome's own lies below its threshold.
//! 2. The height blends the fields of the cells near the column: those of the hex its map
//!    column's centre rounds to and of two rings around it. A cell whose site lies `e` blocks
//!    farther than the nearest site weighs `smoothstep(1 - e / (2 BLEND))` while `e` is less than
//!    `2 BLEND`, the nearest cell 1; on the line through two sites, `e` is twice the distance to
//!    their cells' border, so the blend reaches [`BLEND`] blocks into each side. The weights
//!    change smoothly with the position, so the height runs on across a zone border, the mean of
//!    the two fields on it. Near its zones' borders a sub-biome takes its biome's ground, so that
//!    its steps stay inside its zones.
//! 3. Around the spawn ([`Recipe::spawn`]) the ground is flat at the spawn zone's base height
//!    within [`PLATEAU_RADIUS`] blocks, then ramps to the blended height over [`PLATEAU_RAMP`]
//!    more ([`AdventureGround::plateau`]).
//! 4. The cells follow the column's own zone, not the blend: its biome's surface switches exactly
//!    where the client's zone does, and the map shows that zone there. From the top: the surface,
//!    soil down to 5 to 9 blocks below it, then stone; sand on ground at most one block above
//!    [`SEA_LEVEL`], two blocks deep; water over the ground up to the sea level; the floor at `y`
//!    0 to 3; air above.
//!
//! 5. Plants grow on the surface ([`Plant`]): a share of the biome's block columns, by a draw of
//!    each column's own, hold one of its plants in the cell above their surface, turned a
//!    quarter turn drawn too, with the empty block entity the client draws it from ([`PLANT_BODY`]).
//!    None grows on the shore, under the sea or within the spawn's plateau.
//! 6. Decorations stand on the ground ([`decorations`]): on a grid of [`DECOR_GRID`] blocks, each
//!    square holds at most one, at a spot of its own, by its biome's density and weights; it
//!    stands where the ground lies above the shore, away from the spawn's plateau, and only where
//!    its whole footprint lies in one cell of the layout, so inside its zone. Its origin stands
//!    on the ground there and its cells fill the air around it, never the ground or the water;
//!    where two meet, the first square's in grid order holds the cell, and a decoration's cell
//!    takes a plant's place.
//!
//! 7. Under the surface lie caves and ore ([`underground`]): tunnels carved to air of light 0 in
//!    cave regions, under a roof, and clusters of the resource block by the world's tier and the
//!    biome, buried, on the caves' walls and standing on the ground. A cave opens the surface only
//!    through a mouth, a passage that climbs from its floor at 45 degrees; the mouth's cells open
//!    to the sky take the sky's light, and no plant, decoration or surface ore grows on them; a
//!    surface cluster takes a plant's place, a decoration's cell its.
//!
//! The heights are kept between [`MIN_GROUND`] and [`MAX_GROUND`]; a cave that opens to the sky
//! lowers a column's top below its height.
//!
//! # What is the game's
//!
//! Every cell's kind and value is the install's or the official worlds' (docs/worldgen.md section
//! 6): the biomes' grass, dirt and stone are the install's natural blocks (FACT); the sea level,
//! the water's cells, the sand's depth and the floor are what the official worlds hold (OBSERVED,
//! the captures of 2026-10-19, 2026-10-23 and 2026-10-26). The heights, reliefs and wavelengths
//! are ours, set near the official worlds' where a capture holds the biome. The official
//! generator's shapes are the server's: a heightmap has no overhang, which the official worlds
//! have (OBSERVED, the two-level biome's upper level over its lower one).
//!
//! # Determinism
//!
//! Stored edits sit on the ground, so it is the same on every run and machine, as the hub's
//! generated ground (`crate::worldgen`): integer hashing (splitmix64), `f64` with add, subtract,
//! multiply, divide, square root, floor and round only, each exact under IEEE 754, and the f32
//! layout of the zones' port. A change to the algorithm or to a biome's ground bumps
//! [`ADVENTURE_VERSION`], which the terrain's profile id names ([`AdventureGround::profile`]).

use std::collections::HashMap;
use std::fmt;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::{Arc, Mutex, PoisonError};

use trove_content::kiwi::Cell;

use crate::columns::{
    AIR_CELL, COLUMN_EDGE, ColumnData, FNV_START, SOLID_LIGHT, ShellTemplate, column_origin, fnv,
};
use crate::error::WorldError;
use crate::worldgen::{TintField, mix, smoothstep, value_noise};
use crate::worlds::{Biome, Recipe, TierWorld};
use crate::zones::{Hex, Placement, ZoneLayout};

pub mod decorations;
pub mod underground;

pub use decorations::{Decoration, Decorations, Growth, PLANT_BODY, Plant};
pub use underground::{CAVE_AIR, ORE_KIND, ore_cell, ore_name};

use underground::{
    CAVE_DEPTH, CAVE_FLOOR, CAVE_MIN_HEIGHT, CAVE_MOUTH_CHANCE, CAVE_MOUTH_DEPTH, CAVE_MOUTH_FLOOR,
    CAVE_MOUTH_HEIGHT, CAVE_MOUTH_RISE, CAVE_MOUTH_SLOPE, CAVE_MOUTH_STEP, CAVE_MOUTH_WIDTH,
    CAVE_ORE_CHANCE, CAVE_REGION_EDGE, CAVE_REGION_LEVEL, CAVE_REGION_WAVE, CAVE_SIZE, CAVE_WALL,
    CaveField, ORE_DEPTH, ORE_STEP, SURFACE_ORE_REACH, SURFACE_ORE_STEP, narrowing, unit,
};

/// The ground's version, in the terrain's profile id (`adventure/6`): a change to the algorithm
/// or to a biome's ground or growth bumps it, since stored edits sit on the ground it makes.
/// Version 2 adds the decorations, version 3 the plants, version 4 the caves and the ore, version
/// 5 narrows the caves' mouths, version 6 gathers the caves into regions under a roof, opens them
/// through sloping passages and adds the ore on the ground, in the cave walls and in veins of
/// fire.
pub const ADVENTURE_VERSION: u32 = 6;

/// The side of the decorations' grid squares, in blocks (ours): one decoration at most each.
pub const DECOR_GRID: i32 = 24;

/// How far a decoration's spot keeps from its square's sides, in blocks (ours): two spots lie at
/// least twice that apart.
pub const DECOR_MARGIN: i32 = 4;

/// The highest water cell of the sea (OBSERVED: the top water cell of the official seas lies at
/// `y` 60 in S1's Novice world and in two worlds of the capture of 2026-10-26).
pub const SEA_LEVEL: i32 = 60;

/// How far from a zone's border the fields of its two sides blend, in blocks on each side, on
/// the line through the two cells' sites (ours).
pub const BLEND: f64 = 48.0;

/// The radius of the flat ground around the spawn, in blocks (ours).
pub const PLATEAU_RADIUS: f64 = 12.0;

/// The blocks over which the plateau ramps to the blended height (ours).
pub const PLATEAU_RAMP: f64 = 24.0;

/// Octaves of a biome's noise: wavelengths λ, λ/2 and λ/4, weights 1, 1/2 and 1/4 (ours, the hub
/// ground's).
pub const OCTAVES: u32 = 3;

/// The lowest ground: four blocks above the floor's four layers (ours).
pub const MIN_GROUND: i32 = 8;

/// The highest ground (ours, the hub ground's, below the column's 256 so that the air above
/// shows).
pub const MAX_GROUND: i32 = 240;

/// The soil's mean depth: the first stone lies this many blocks below the surface, give or take
/// [`SOIL_SPREAD`] (ours; OBSERVED, the official land biomes' first stone lies a median 7 or 8
/// blocks below their surface, 4 or 5 at the tenth percentile and 10 or 11 at the ninetieth).
pub const SOIL_DEPTH: i32 = 7;

/// How far the soil's depth wanders from [`SOIL_DEPTH`], in blocks (ours).
pub const SOIL_SPREAD: f64 = 2.0;

/// The longest wavelength of the soil depth's noise, in blocks (ours).
const SOIL_WAVELENGTH: f64 = 48.0;

/// How sharply a sub-biome's ground meets its biome's: the noise steps over which the one turns
/// into the other (ours).
const SUB_EDGE: f64 = 0.08;

/// The blocks inside a zone's border over which its sub-biome gives way to its noise (ours): a
/// two-level biome's lower level runs along its zones' borders, where the official one's shows
/// more often too (OBSERVED, docs/worldgen.md section 6).
const SUB_RIM: f64 = 16.0;

/// A solid cell of `kind` and material value `value`, light 0.
const fn solid(kind: u16, value: u32) -> Cell {
    Cell {
        kind,
        data: value,
        light: SOLID_LIGHT,
    }
}

/// Bedrock, kind 15 value 0: `y` 0 and 1 in every column and `y` 2 in half of them (OBSERVED in
/// every official world read: 2 of the 4 floor layers).
pub const BEDROCK: Cell = solid(15, 0);

/// The layer on the bedrock, kind 35 value 0 (OBSERVED: at `y` 3 where the bedrock reaches `y`
/// 2, at `y` 2 elsewhere; stone above).
pub const FLOOR_TOP: Cell = solid(35, 0);

/// Sand, kind 20 value 1 (`natural/piratesand`, the install's only sand item, FACT): the sea's
/// floor and the shore.
pub const SAND: Cell = solid(20, 1);

/// The sand's depth (OBSERVED: 2 blocks of sand on the sea floor of the capture of 2026-10-26).
pub const SAND_DEPTH: i32 = 2;

/// Water's kind (FACT, the install's `gameplay/water`, type 19).
pub const WATER_KIND: u16 = 19;

/// The light of the top water cell (OBSERVED: 11 in 94 % of the official sea's top water cells).
pub const WATER_LIGHT: u16 = 11;

/// The light each water cell below the top loses (OBSERVED: 11, 7, 3 and then 0 down the sea of
/// the capture of 2026-10-26).
pub const WATER_FADE: u16 = 4;

/// The water cell `depth` blocks below the sea's top: value 0 (OBSERVED), the light of
/// [`WATER_LIGHT`] less [`WATER_FADE`] per block.
#[must_use]
pub fn water(depth: i32) -> Cell {
    let fade = u16::try_from(depth.max(0))
        .unwrap_or(u16::MAX)
        .saturating_mul(WATER_FADE);
    Cell {
        kind: WATER_KIND,
        data: 0,
        light: WATER_LIGHT.saturating_sub(fade),
    }
}

/// Grass of material value `value` (kind 2).
const fn grass(value: u32) -> Cell {
    solid(2, value)
}

/// Dirt of material value `value` (kind 1).
const fn dirt(value: u32) -> Cell {
    solid(1, value)
}

/// Stone of material value `value` (kind 3).
const fn stone(value: u32) -> Cell {
    solid(3, value)
}

/// The ground of a biome: its height field and its cells. The cells are the install's natural
/// blocks of the biome (FACT, the `placeable/block/natural/` items, docs/worldgen.md section 2);
/// the heights are ours, near the official worlds' where a capture holds the biome
/// (docs/worldgen.md section 6).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BiomeGround {
    /// Its base height: the surface's `y` where its noise is 0.
    pub base: f64,
    /// How far its noise lifts or lowers the surface, in blocks.
    pub relief: f64,
    /// The longest wavelength of its noise, in blocks.
    pub wavelength: f64,
    /// The surface cell.
    pub surface: Cell,
    /// The cells under the surface down to the stone.
    pub soil: Cell,
    /// The stone below them.
    pub stone: Cell,
    /// Its sub-biome, if it has one.
    pub sub: Option<SubBiome>,
}

/// A sub-biome: a second ground inside a biome's zones, where a noise of its own lies below its
/// threshold. The official generator's sub-biomes are the server's (docs/worldgen.md section 6);
/// this one is ours, after the official two-level biome, whose lower level shows in about a
/// quarter of its zones' columns (OBSERVED). It never crosses a zone's border: the zone decides
/// first, the sub-biome only which of its biome's two grounds a column takes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubBiome {
    /// The noise's level below which the sub-biome takes the ground; the noise lies in -1 to 1.
    pub threshold: f64,
    /// The longest wavelength of its noise, in blocks.
    pub wavelength: f64,
    /// Its base height.
    pub base: f64,
    /// How far its own noise lifts or lowers its surface, in blocks.
    pub relief: f64,
    /// Its surface cell.
    pub surface: Cell,
    /// Its cells under the surface down to the stone, which its biome's is.
    pub soil: Cell,
}

impl Biome {
    /// The biome's ground (ours but for its cells, which are the install's; [`BiomeGround`]).
    #[must_use]
    pub fn ground(self) -> BiomeGround {
        let (base, relief, wavelength, surface, soil, rock) = match self {
            // The sea's floor: sand over stone, some 20 blocks under the water (OBSERVED: the
            // capture's sea, 20 blocks deep at the median).
            Self::Sea => (40.0, 6.0, 128.0, SAND, SAND, stone(0)),
            // OBSERVED, the highlands of three worlds: a median surface of 99 to 108.
            Self::Highlands => (102.0, 14.0, 112.0, grass(0), dirt(0), stone(0)),
            // OBSERVED, the peaceful hills of three worlds: a median of 83 or 84.
            Self::Peaceful => (84.0, 6.0, 128.0, grass(2), dirt(2), stone(2)),
            Self::Undead => (92.0, 12.0, 96.0, grass(1), dirt(1), stone(1)),
            Self::Fae => (96.0, 12.0, 96.0, grass(4), dirt(3), stone(3)),
            // OBSERVED, the frontier of two worlds: a median of 78 to 93.
            Self::Frontier => (86.0, 10.0, 96.0, grass(6), dirt(5), stone(5)),
            // Snow (kind 100) over tundra dirt (kind 102), the install's tundra blocks (FACT);
            // OBSERVED, the capture's tundra: a median of 104, snow on 93 % of its tops.
            Self::Tundra => (104.0, 8.0, 128.0, solid(100, 0), solid(102, 0), stone(6)),
            // OBSERVED, two candy biomes: a median of 102 to 104. Their stone is the install's
            // candy stone (ours: the official candy ground lies on coloured blocks).
            Self::Candy => (104.0, 10.0, 96.0, grass(7), dirt(6), stone(7)),
            Self::Dragon => (108.0, 18.0, 144.0, grass(5), dirt(4), stone(4)),
            Self::Radiant => (96.0, 12.0, 96.0, grass(9), dirt(8), stone(9)),
            // A swamp a little above the sea, with ponds in its hollows.
            Self::Dino => (68.0, 8.0, 96.0, grass(12), dirt(10), stone(15)),
            // The upper level: grass of value 9 over the install's giantlands stone (value 17);
            // OBSERVED, the capture's two-level biome: a median of 128 to 131.
            Self::Giantlands => (129.0, 3.0, 96.0, grass(9), stone(17), stone(17)),
        };
        let sub = match self {
            // The lower level, giantlands stone some 60 blocks down (OBSERVED: a median of 63 to
            // 69, 24 % of the biome's terrain-top ground columns).
            Self::Giantlands => Some(SubBiome {
                threshold: GIANTLANDS_THRESHOLD,
                wavelength: 72.0,
                base: 66.0,
                relief: 3.0,
                surface: stone(17),
                soil: stone(17),
            }),
            _ => None,
        };
        BiomeGround {
            base,
            relief,
            wavelength,
            surface,
            soil,
            stone: rock,
            sub,
        }
    }
}

/// The level below which the two-level biome's noise gives its lower level (ours): with the rim
/// along its zones' borders ([`SUB_RIM`]), the lower level takes 23.8 % of the biome's ground in
/// five Uber 12 worlds' zones, measured on 70,924 columns 8 blocks apart, as the official
/// biome's lower level holds 24 % of its terrain-top ground columns (OBSERVED).
const GIANTLANDS_THRESHOLD: f64 = -0.30;

/// What a block column is made of: its height and its cells from the top down.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Profile {
    /// The surface's `y`.
    height: i32,
    /// The surface cell.
    surface: Cell,
    /// The soil's cell.
    soil: Cell,
    /// The first stone's depth below the surface.
    stone_at: i32,
    /// The stone.
    stone: Cell,
    /// Whether the bedrock reaches `y` 2.
    deep_floor: bool,
    /// The plant above the surface, if one grows there.
    plant: Option<Cell>,
    /// The column's caves: their radius and whether a mouth may pass.
    caves: CaveColumn,
    /// The lowest `y` of the shaft a cave opens down from the surface, `height + 1` where none
    /// does: the cells from it up to the surface are carved and open to the sky.
    shaft: i32,
}

impl Profile {
    /// The cell at height `y`.
    fn cell(&self, y: i32) -> Cell {
        match y {
            0 | 1 => BEDROCK,
            2 if self.deep_floor => BEDROCK,
            2 => FLOOR_TOP,
            3 if self.deep_floor => FLOOR_TOP,
            y if y < 0 => AIR_CELL,
            y if y > self.height => {
                if y <= SEA_LEVEL {
                    water(SEA_LEVEL - y)
                } else if y == self.height + 1
                    && let Some(plant) = self.plant
                {
                    plant
                } else {
                    AIR_CELL
                }
            }
            y => match self.height - y {
                0 => self.surface,
                depth if depth < self.stone_at => self.soil,
                _ => self.stone,
            },
        }
    }
}

/// The cave fields' samples a reading needs, kept as it reads them, and the corners of the
/// lattice cell it read last.
struct Samples<'a> {
    field: &'a CaveField,
    at: PointMap<(i32, i32, i32), f64>,
    last: Option<((i32, i32, i32), [f64; 8])>,
}

/// A map keyed by points of a column or the lattice, with [`PointHasher`].
type PointMap<K, V> = HashMap<K, V, BuildHasherDefault<PointHasher>>;

/// The hasher of [`PointMap`]: a multiply and a rotation a word, as its keys are a column's own
/// and need no defence (std's default hasher took a third of a column's time).
#[derive(Default)]
struct PointHasher(u64);

impl Hasher for PointHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.write_u64(u64::from(byte));
        }
    }

    fn write_i32(&mut self, value: i32) {
        // The bits as they are.
        self.write_u64(u64::from(value as u32));
    }

    fn write_u64(&mut self, value: u64) {
        self.0 = (self.0.rotate_left(5) ^ value).wrapping_mul(0x517C_C1B7_2722_0A95);
    }

    fn write_usize(&mut self, value: usize) {
        self.write_u64(value as u64);
    }
}

impl<'a> Samples<'a> {
    fn new(field: &'a CaveField) -> Self {
        Self {
            field,
            at: HashMap::default(),
            last: None,
        }
    }

    /// The fields at the cell `(x, y, z)` ([`CaveField::at`]).
    fn value(&mut self, x: i32, y: i32, z: i32) -> f64 {
        let step = underground::CAVE_STEP;
        let base = |v: i32| v.div_euclid(step) * step;
        let (bx, by, bz) = (base(x), base(y), base(z));
        if let Some((at, corners)) = self.last
            && at == (bx, by, bz)
        {
            return CaveField::at(&corners, x, y, z);
        }
        let corners: [f64; 8] = std::array::from_fn(|i| {
            let at = (
                bx + (i & 1) as i32 * step,
                by + ((i >> 1) & 1) as i32 * step,
                bz + ((i >> 2) & 1) as i32 * step,
            );
            *self
                .at
                .entry(at)
                .or_insert_with(|| self.field.sample(at.0, at.1, at.2))
        });
        self.last = Some(((bx, by, bz), corners));
        CaveField::at(&corners, x, y, z)
    }
}

/// An ore cluster: its centre, its radius squared, its value, the share of its cells that are
/// fire ore ([`Biome::fire_vein`]) and its cells' seed.
#[derive(Debug, Clone, Copy)]
struct Cluster {
    centre: [f64; 3],
    radius2: f64,
    value: u32,
    fire: f64,
    seed: u64,
}

/// The value of fire ore, which veins the others (FACT, the models `FUN_140454310` registers).
const FIRE_ORE: u32 = 3;

/// A block column's caves: their radius in the fields' units (0 where none run), the surface's
/// height, and whether caves may run there at all, a mouth's passage among them.
#[derive(Debug, Clone, Copy, PartialEq)]
struct CaveColumn {
    radius: f64,
    height: i32,
    allowed: bool,
}

/// A cave's mouth (module docs, step 7): a passage that climbs from the floor of a cave to the
/// surface at [`CAVE_MOUTH_SLOPE`], on a floor no cave carves.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Mouth {
    /// Its floor's low end, x, y and z: on the floor of the cave under its spot.
    low: [f64; 3],
    /// Its way up along the ground, a unit vector, x and z.
    along: [f64; 2],
    /// How far it runs along the ground, in blocks.
    length: f64,
    /// Its half width, in blocks.
    half_width: f64,
}

/// How far from its spot a mouth reaches along the ground at most, in blocks: up from the
/// deepest cave to its rise, and its half width.
const MOUTH_REACH: i32 =
    ((CAVE_DEPTH as f64 + CAVE_MOUTH_RISE) / CAVE_MOUTH_SLOPE + CAVE_MOUTH_WIDTH[1]) as i32 + 1;

impl Mouth {
    /// Whether the cell `(x, y, z)` lies in the passage (`Some(true)`) or in its floor
    /// (`Some(false)`), the cells under its lower half within [`CAVE_MOUTH_FLOOR`] blocks of its
    /// floor. Across the passage is round: a half ellipse each side, as wide as the mouth and as
    /// high.
    fn holds(&self, x: i32, y: i32, z: i32) -> Option<bool> {
        let (dx, dz) = (
            f64::from(x) + 0.5 - self.low[0],
            f64::from(z) + 0.5 - self.low[2],
        );
        let along = dx * self.along[0] + dz * self.along[1];
        let side = dz * self.along[0] - dx * self.along[1];
        let on = along.clamp(0.0, self.length);
        let across = (side * side + (along - on).powi(2)) / (self.half_width * self.half_width);
        if across >= 1.0 {
            return None;
        }
        let up = f64::from(y) + 0.5 - (self.low[1] + on * CAVE_MOUTH_SLOPE);
        let half = CAVE_MOUTH_HEIGHT / 2.0;
        if up < -CAVE_MOUTH_FLOOR || up >= CAVE_MOUTH_HEIGHT {
            return None;
        }
        if across + ((up - half) / half).powi(2) < 1.0 {
            Some(true)
        } else {
            (up < half).then_some(false)
        }
    }

    /// The block columns it reaches: the box's low and high corners, both inclusive.
    fn bounds(&self) -> ([i32; 2], [i32; 2]) {
        let end = [
            self.low[0] + self.along[0] * self.length,
            self.low[2] + self.along[1] * self.length,
        ];
        // Within the world's few thousand blocks: the conversions are exact.
        let low = |a: f64, b: f64| (a.min(b) - self.half_width).floor() as i32;
        let high = |a: f64, b: f64| (a.max(b) + self.half_width).floor() as i32;
        (
            [low(self.low[0], end[0]), low(self.low[2], end[1])],
            [high(self.low[0], end[0]), high(self.low[2], end[1])],
        )
    }
}

/// How far under its surface a column's caves and ore reach, in blocks: the caves' depth, or
/// the deepest spot's depth and a cluster's reach and the surface's fall over it.
const UNDER_REACH: i32 = if CAVE_DEPTH > ORE_DEPTH + 8 {
    CAVE_DEPTH
} else {
    ORE_DEPTH + 8
};

/// The share of a cluster's cells within its radius that are ore (ours).
const ORE_FILL: f64 = 0.6;

/// The value of the ore at `(x, y, z)` among `clusters`, the first one's where two meet: within
/// a cluster's radius, a share `fill` of its cells.
fn ore_of(clusters: &[Cluster], fill: f64, x: i32, y: i32, z: i32) -> Option<u32> {
    let at = [f64::from(x) + 0.5, f64::from(y) + 0.5, f64::from(z) + 0.5];
    clusters.iter().find_map(|cluster| {
        let d2: f64 = (0..3).map(|i| (at[i] - cluster.centre[i]).powi(2)).sum();
        if d2 > cluster.radius2 {
            return None;
        }
        let cell = mix(cluster.seed ^ mix((x as u64) ^ mix((y as u64) ^ mix(z as u64))));
        if unit(cell) >= fill {
            return None;
        }
        Some(if unit(mix(cell ^ 0xF1)) < cluster.fire {
            FIRE_ORE
        } else {
            cluster.value
        })
    })
}

/// A cell near a map column: its zone and its site.
#[derive(Debug, Clone, Copy)]
struct Site {
    zone: Option<usize>,
    at: [f64; 2],
}

/// A cell near a block column: its zone and its site's distance from the column's centre.
#[derive(Debug, Clone, Copy)]
struct Near {
    zone: Option<usize>,
    distance: f64,
}

/// How far inside the zone `zone` the column of the cells `near` lies: the nearest site of
/// another zone's cells less the nearest of its own, twice the distance to the zone's border on
/// the line through the two sites; negative outside the zone, infinite when no cell near is of
/// another zone.
fn inner(near: &[Near], zone: Option<usize>) -> f64 {
    let (mut own, mut other) = (f64::INFINITY, f64::INFINITY);
    for cell in near {
        if cell.zone == zone {
            own = own.min(cell.distance);
        } else {
            other = other.min(cell.distance);
        }
    }
    if other.is_infinite() {
        return f64::INFINITY;
    }
    other - own
}

/// The ground of an adventure world (module docs): a pure function of its [`TierWorld`] and the
/// position.
#[derive(Clone)]
pub struct AdventureGround {
    world: TierWorld,
    recipe: Recipe,
    layout: ZoneLayout,
    /// Per zone index, its biome's ground.
    grounds: Vec<BiomeGround>,
    /// Per zone index, a seed of its biome's noise.
    seeds: Vec<u64>,
    /// The zone of every hex up to two past the farthest the recipe places; past them the
    /// layout's own answer, which needs no noise there.
    zones: HashMap<Hex, Option<usize>>,
    /// The noise's seed, from the world's.
    seed: u64,
    /// The spawn, x and z in blocks.
    spawn: [f64; 2],
    /// The plateau's height.
    plateau: i32,
    template: ShellTemplate,
    tint: TintField,
    decorations: Arc<Decorations>,
    caves: CaveField,
    /// How far the farthest-reaching decoration of the world's biomes reaches from its origin.
    reach: i32,
    /// The highest cell any of them puts above its origin.
    rise: i32,
    /// The mouths of the lattice cells found so far, by cell ([`AdventureGround::mouth_at`]):
    /// every block column near one reads it again.
    mouths: Arc<Mouths>,
}

/// The mouths of the lattice cells found so far, by cell.
type Mouths = Mutex<HashMap<(i32, i32), Option<Mouth>>>;

/// A decoration placed on the ground: its name, the cell its origin stands in and its quarter
/// turns about the y axis, 0 to 3.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedDecoration {
    /// The decoration's name ([`Decoration::name`]).
    pub name: String,
    /// The cell its origin stands in: on the ground's surface.
    pub origin: [i32; 3],
    /// Its quarter turns.
    pub turns: u8,
}

/// A placed decoration with its cells.
#[derive(Clone)]
struct Placed {
    origin: [i32; 3],
    turns: u8,
    decoration: Arc<Decoration>,
}

/// The offset `(x, z)` turned `turns` quarter turns.
fn turned(x: i32, z: i32, turns: u8) -> (i32, i32) {
    match turns & 3 {
        0 => (x, z),
        1 => (-z, x),
        2 => (-x, -z),
        _ => (z, -x),
    }
}

impl Placed {
    /// The decoration's own offset of the world's block column `(x, z)`.
    fn local(&self, x: i32, z: i32) -> (i32, i32) {
        let (dx, dz) = (x - self.origin[0], z - self.origin[2]);
        // The inverse of `turns` quarter turns: the rest of a full turn.
        turned(dx, dz, (4 - (self.turns & 3)) & 3)
    }

    /// Its cells in the world's block column `(x, z)`, by `y`, rising.
    fn column(&self, x: i32, z: i32) -> impl Iterator<Item = (i32, Cell)> + '_ {
        let (lx, lz) = self.local(x, z);
        let base = self.origin[1];
        self.decoration
            .column(lx, lz)
            .iter()
            .map(move |&(dy, cell)| (base + dy, cell))
    }

    /// Its footprint's box in the world, its lowest x and z and its highest.
    fn bounds(&self) -> ([i32; 2], [i32; 2]) {
        let Some((low, high)) = self.decoration.bounds() else {
            let at = [self.origin[0], self.origin[2]];
            return (at, at);
        };
        let corners = [
            turned(low[0], low[1], self.turns),
            turned(low[0], high[1], self.turns),
            turned(high[0], low[1], self.turns),
            turned(high[0], high[1], self.turns),
        ];
        let xs = corners.map(|(x, _)| x + self.origin[0]);
        let zs = corners.map(|(_, z)| z + self.origin[2]);
        let min = |v: [i32; 4]| v.into_iter().min().unwrap_or(0);
        let max = |v: [i32; 4]| v.into_iter().max().unwrap_or(0);
        ([min(xs), min(zs)], [max(xs), max(zs)])
    }
}

impl fmt::Debug for AdventureGround {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AdventureGround")
            .field("world", &self.world)
            .field("zones", &self.grounds.len())
            .field("plateau", &self.plateau)
            .finish_non_exhaustive()
    }
}

/// A biome's own salt, so that two biomes' noises differ: FNV-1a of its name.
fn salt_of(biome: Biome) -> u64 {
    let mut digest = FNV_START;
    fnv(&mut digest, biome.name().as_bytes());
    digest
}

/// [`OCTAVES`] octaves of value noise of `seed` with the longest wavelength `wave`, in -1 to 1.
fn fractal(seed: u64, x: i32, z: i32, wave: f64) -> f64 {
    let (x, z) = (f64::from(x), f64::from(z));
    let (mut sum, mut weight, mut total, mut wave) = (0.0, 1.0, 0.0, wave);
    for octave in 0..OCTAVES {
        sum += weight * value_noise(seed, octave, x, z, wave);
        total += weight;
        weight *= 0.5;
        wave *= 0.5;
    }
    sum / total
}

impl AdventureGround {
    /// The ground of `world`, its columns' chunks taking their fixed parts from `template`
    /// ([`ColumnData::generated`]) and a flat tint ([`TintField::flat`]).
    ///
    /// # Errors
    ///
    /// [`WorldError::Recipe`] when the world's recipe version is unknown or its recipe does not
    /// validate.
    pub fn new(world: TierWorld, template: ShellTemplate) -> Result<Self, WorldError> {
        let recipe = world.recipe()?;
        recipe.validate()?;
        let layout = ZoneLayout::new(&recipe.layout(), world.seed);
        let seed = mix(u64::from(world.seed) ^ 0xAD7E_4E70_0000_0001);
        let grounds = recipe
            .zones
            .iter()
            .map(|zone| zone.biome.ground())
            .collect();
        let seeds = recipe
            .zones
            .iter()
            .map(|zone| mix(seed ^ salt_of(zone.biome)))
            .collect();
        // The farthest ring a zone's placement names: a fixed hex's distance, a weighted zone's
        // first ring, a ring zone's or a scattered zone's last. Past it the ring rule decides,
        // without the weighted rule's noise.
        let reach = recipe
            .zones
            .iter()
            .map(|zone| {
                let rule = zone.rule;
                match rule.placement {
                    Placement::Fixed => Hex::new(rule.a, rule.b).distance(Hex::ORIGIN),
                    Placement::Weighted => rule.b,
                    Placement::Ring | Placement::Scattered => rule.a.max(rule.b),
                    Placement::Other(_) => 0,
                }
            })
            .max()
            .unwrap_or(0)
            .clamp(0, 64)
            .saturating_add(2);
        let mut zones = HashMap::new();
        for ring in 0..=reach.unsigned_abs() {
            let hexes = if ring == 0 {
                vec![Hex::ORIGIN]
            } else {
                Hex::ORIGIN.ring(ring)
            };
            for hex in hexes {
                zones.insert(hex, layout.zone_of(hex));
            }
        }
        let [sx, sz] = recipe.spawn();
        let spawn = [f64::from(sx), f64::from(sz)];
        let mut ground = Self {
            world,
            recipe,
            layout,
            grounds,
            seeds,
            zones,
            seed,
            spawn,
            plateau: 0,
            template,
            tint: TintField::flat(),
            decorations: Arc::new(Decorations::none()),
            caves: CaveField::new(seed),
            reach: 0,
            rise: 0,
            mouths: Arc::default(),
        };
        // Whole numbers within the column's height: the conversion is exact.
        let spawn_column = ground.spawn_column();
        let base = ground
            .zone_at(spawn_column[0], spawn_column[1])
            .map_or(f64::from(SEA_LEVEL + 2), |zone| ground.grounds[zone].base);
        ground.plateau = (base.round() as i32).clamp(SEA_LEVEL + 2, MAX_GROUND);
        Ok(ground)
    }

    /// The ground with `decorations` standing on it (module docs, step 5): those its biomes'
    /// growth names; a name `decorations` lacks does not grow.
    #[must_use]
    pub fn with_decorations(mut self, decorations: Arc<Decorations>) -> Self {
        let grown = self
            .recipe
            .zones
            .iter()
            .flat_map(|zone| zone.biome.growth().kinds.iter())
            .filter_map(|&(name, _)| decorations.get(name));
        let (mut reach, mut rise) = (0, 0);
        for decoration in grown {
            reach = reach.max(decoration.reach());
            rise = rise.max(decoration.top());
        }
        self.reach = reach;
        self.rise = rise;
        self.decorations = decorations;
        self
    }

    /// The decorations it draws from.
    #[must_use]
    pub fn decorations(&self) -> &Arc<Decorations> {
        &self.decorations
    }

    /// The decoration of the grid square `(gx, gz)`, if one stands there (module docs, step 5).
    fn placed(&self, gx: i32, gz: i32) -> Option<Placed> {
        let square = mix(self.seed ^ mix(0xDEC0 ^ mix((gx as u64) ^ mix(gz as u64))));
        let draw = |salt: u64| mix(square ^ salt);
        let span = (DECOR_GRID - 2 * DECOR_MARGIN) as u64;
        // Within the square: the conversions are exact.
        let x = gx * DECOR_GRID + DECOR_MARGIN + (draw(1) % span) as i32;
        let z = gz * DECOR_GRID + DECOR_MARGIN + (draw(2) % span) as i32;
        let zone = self.zone_at(x, z)?;
        let growth = self.recipe.zones[zone].biome.growth();
        let kinds: Vec<(&Arc<Decoration>, u32)> = growth
            .kinds
            .iter()
            .filter_map(|&(name, weight)| Some((self.decorations.get(name)?, weight)))
            .collect();
        let total: u64 = kinds.iter().map(|&(_, weight)| u64::from(weight)).sum();
        if total == 0 {
            return None;
        }
        let chance = growth.density * f64::from(DECOR_GRID * DECOR_GRID) / 10_000.0;
        // The top 53 bits as a fraction, exact in an f64.
        let roll = (draw(3) >> 11) as f64 / (1u64 << 53) as f64;
        if roll >= chance {
            return None;
        }
        let mut pick = draw(4) % total;
        let mut chosen = kinds[0].0;
        for &(decoration, weight) in &kinds {
            if pick < u64::from(weight) {
                chosen = decoration;
                break;
            }
            pick -= u64::from(weight);
        }
        let height = self.height(x, z);
        if height <= SEA_LEVEL + 1 || self.open(x, z) {
            return None;
        }
        let (dx, dz) = (
            f64::from(x) + 0.5 - self.spawn[0],
            f64::from(z) + 0.5 - self.spawn[1],
        );
        let clear = PLATEAU_RADIUS + PLATEAU_RAMP + f64::from(chosen.reach());
        if dx * dx + dz * dz <= clear * clear {
            return None;
        }
        let placed = Placed {
            origin: [x, height + 1, z],
            // Two bits: the conversion is exact.
            turns: (draw(5) & 3) as u8,
            decoration: Arc::clone(chosen),
        };
        // A cell of the layout is convex: with its footprint's four corners in the cell, the
        // whole footprint is, and so inside the zone.
        let ([x0, z0], [x1, z1]) = placed.bounds();
        let cell = self.layout.cell_at(x as f32 + 0.5, z as f32 + 0.5);
        let inside = [(x0, z0), (x0, z1), (x1, z0), (x1, z1)]
            .into_iter()
            .all(|(cx, cz)| self.layout.cell_at(cx as f32 + 0.5, cz as f32 + 0.5) == cell);
        inside.then_some(placed)
    }

    /// The decorations whose footprints may reach the box from `low` to `high` (block columns,
    /// both inclusive), in grid order.
    fn placed_near(&self, low: [i32; 2], high: [i32; 2]) -> Vec<Placed> {
        if self.decorations.is_empty() {
            return Vec::new();
        }
        let reach = self.reach + DECOR_GRID;
        let square = |v: i32| v.div_euclid(DECOR_GRID);
        let mut found = Vec::new();
        for gx in square(low[0].saturating_sub(reach))..=square(high[0].saturating_add(reach)) {
            for gz in square(low[1].saturating_sub(reach))..=square(high[1].saturating_add(reach)) {
                let Some(placed) = self.placed(gx, gz) else {
                    continue;
                };
                let ([x0, z0], [x1, z1]) = placed.bounds();
                if x1 >= low[0] && x0 <= high[0] && z1 >= low[1] && z0 <= high[1] {
                    found.push(placed);
                }
            }
        }
        found
    }

    /// The decorations whose footprints reach the box from `low` to `high` (block columns, both
    /// inclusive), in grid order.
    #[must_use]
    pub fn decorations_in(&self, low: [i32; 2], high: [i32; 2]) -> Vec<PlacedDecoration> {
        self.placed_near(low, high)
            .into_iter()
            .map(|placed| PlacedDecoration {
                name: placed.decoration.name().to_owned(),
                origin: placed.origin,
                turns: placed.turns,
            })
            .collect()
    }

    /// The zone of `hex`, from the table where it holds the hex.
    fn zone_of(&self, hex: Hex) -> Option<usize> {
        match self.zones.get(&hex) {
            Some(&zone) => zone,
            None => self.layout.zone_of(hex),
        }
    }

    /// The zone of the block column `(x, z)`: its centre's, as the client lays it out.
    #[must_use]
    pub fn zone_at(&self, x: i32, z: i32) -> Option<usize> {
        let hex = self.layout.cell_at(x as f32 + 0.5, z as f32 + 0.5);
        self.zone_of(hex)
    }

    /// The cells near the map column at `origin`: the hex its centre rounds to and the hexes of
    /// two rings around it, each with its zone and its site. Every cell whose field weighs at a
    /// block column of the map column is among them: its site lies less than `2 BLEND` farther
    /// than the nearest, some 280 blocks at most with the recipes' grids, well inside two rings.
    /// The block columns of a map column share them, so a column and its cells read one by one
    /// agree to the bit.
    fn sites(&self, origin: [i32; 2]) -> Vec<Site> {
        let half = COLUMN_EDGE / 2;
        let (cx, cz) = (
            origin[0].saturating_add(half),
            origin[1].saturating_add(half),
        );
        let home = Hex::at(cx as f32, cz as f32, self.layout.hex_size());
        std::iter::once(home)
            .chain(home.site_ring(1))
            .chain(home.site_ring(2))
            .map(|hex| {
                let [sx, sz] = self.layout.site(hex);
                Site {
                    zone: self.zone_of(hex),
                    at: [f64::from(sx), f64::from(sz)],
                }
            })
            .collect()
    }

    /// The cells of `sites` with their sites' distances from the block column `(x, z)`'s centre.
    fn near(sites: &[Site], x: i32, z: i32) -> Vec<Near> {
        let (px, pz) = (f64::from(x) + 0.5, f64::from(z) + 0.5);
        sites
            .iter()
            .map(|site| {
                let (dx, dz) = (px - site.at[0], pz - site.at[1]);
                Near {
                    zone: site.zone,
                    distance: (dx * dx + dz * dz).sqrt(),
                }
            })
            .collect()
    }

    /// The height field of the zone `zone` at `(x, z)`, before the blend: its biome's, or its
    /// sub-biome's where that takes the ground, with how far into the sub-biome the column lies
    /// (0 the biome's ground, 1 the sub-biome's). `inner` is how far inside the zone the column
    /// lies ([`inner`]): on the zone's border and outside it the sub-biome takes the ground, and
    /// gives way to its noise over [`SUB_RIM`] blocks inside, so that the fields the neighbouring
    /// zones blend with it hold no step of its own.
    fn field(&self, zone: Option<usize>, x: i32, z: i32, inner: f64) -> (f64, f64) {
        let Some(zone) = zone else {
            return (f64::from(self.plateau), 0.0);
        };
        let ground = &self.grounds[zone];
        let seed = self.seeds[zone];
        let own = ground.base + ground.relief * fractal(seed, x, z, ground.wavelength);
        let Some(sub) = ground.sub else {
            return (own, 0.0);
        };
        let level = fractal(mix(seed ^ 0x5B), x, z, sub.wavelength);
        let noise = smoothstep(0.5 - (level - sub.threshold) / SUB_EDGE);
        let rim = 1.0 - smoothstep(inner / (2.0 * SUB_RIM));
        let into = noise.max(rim);
        let lower = sub.base + sub.relief * fractal(mix(seed ^ 0x5C), x, z, sub.wavelength);
        (own + into * (lower - own), into)
    }

    /// The blended height at `(x, z)` (module docs, step 2), before the plateau, and how far into
    /// its sub-biome the zone `zone` lies there.
    fn blended(&self, sites: &[Site], x: i32, z: i32, zone: Option<usize>) -> (f64, f64) {
        let near = Self::near(sites, x, z);
        let nearest = near
            .iter()
            .map(|cell| cell.distance)
            .fold(f64::INFINITY, f64::min);
        let (mut sum, mut weights) = (0.0, 0.0);
        for cell in &near {
            // Twice the distance to the border with the nearest cell, on the line through the
            // two sites: the weight runs on as the nearest cell changes.
            let behind = cell.distance - nearest;
            if behind >= 2.0 * BLEND {
                continue;
            }
            let weight = smoothstep(1.0 - behind / (2.0 * BLEND));
            let field = self.field(cell.zone, x, z, inner(&near, cell.zone)).0;
            sum += weight * field;
            weights += weight;
        }
        let into = self.field(zone, x, z, inner(&near, zone)).1;
        (sum / weights, into)
    }

    /// The height at `(x, z)` from the blended height `blended`: flat around the spawn (module
    /// docs, step 3), within [`MIN_GROUND`] and [`MAX_GROUND`].
    fn with_plateau(&self, x: i32, z: i32, blended: f64) -> i32 {
        let (dx, dz) = (
            f64::from(x) + 0.5 - self.spawn[0],
            f64::from(z) + 0.5 - self.spawn[1],
        );
        let away = (dx * dx + dz * dz).sqrt();
        let plateau = f64::from(self.plateau);
        let s = smoothstep((away - PLATEAU_RADIUS) / PLATEAU_RAMP);
        let height = plateau + s * (blended - plateau);
        // Within the column's height after the clamp, so the conversion is exact.
        (height
            .round()
            .clamp(f64::from(MIN_GROUND), f64::from(MAX_GROUND))) as i32
    }

    /// The ground's height at the block column `(x, z)`: its surface's `y` (module docs).
    #[must_use]
    pub fn height(&self, x: i32, z: i32) -> i32 {
        let sites = self.sites(column_origin(x, z));
        let (blended, _) = self.blended(&sites, x, z, None);
        self.with_plateau(x, z, blended)
    }

    /// The block column's profile: its height and cells, the shaft of a mouth among `mouths`
    /// open to the sky.
    fn profile_at(
        &self,
        sites: &[Site],
        mouths: &[Mouth],
        x: i32,
        z: i32,
        samples: &mut Samples<'_>,
    ) -> Profile {
        let zone = self.zone_at(x, z);
        let (blended, into) = self.blended(sites, x, z, zone);
        let height = self.with_plateau(x, z, blended);
        let ground = zone.map_or(Biome::Peaceful.ground(), |zone| self.grounds[zone]);
        let (mut surface, mut soil) = (ground.surface, ground.soil);
        if let Some(sub) = ground.sub
            && into >= 0.5
        {
            (surface, soil) = (sub.surface, sub.soil);
        }
        let soil_noise = fractal(mix(self.seed ^ 0x501), x, z, SOIL_WAVELENGTH);
        // A few blocks either way: the conversion is exact.
        let mut stone_at = SOIL_DEPTH + (SOIL_SPREAD * soil_noise).round() as i32;
        if height <= SEA_LEVEL + 1 {
            (surface, soil, stone_at) = (SAND, SAND, SAND_DEPTH);
        }
        let floor = mix(self.seed ^ mix((x as u64) ^ mix(z as u64)));
        let caves = match zone.map(|zone| self.recipe.zones[zone].biome) {
            Some(biome) if biome.caves() > 0.0 && self.caves_allowed(x, z, height) => CaveColumn {
                radius: self.cave_radius(biome, x, z, height),
                height,
                allowed: true,
            },
            _ => CaveColumn {
                radius: 0.0,
                height,
                allowed: false,
            },
        };
        let mut shaft = height + 1;
        while self.carved(samples, &caves, mouths, x, shaft - 1, z) {
            shaft -= 1;
        }
        let plant = if shaft <= height {
            None
        } else {
            self.plant_at(x, z, zone, height, surface == SAND)
        };
        Profile {
            height,
            surface,
            soil,
            stone_at,
            stone: ground.stone,
            deep_floor: floor & 1 == 1,
            plant,
            caves,
            shaft,
        }
    }

    /// Whether caves may run under the block column `(x, z)`, whose surface lies at `height`:
    /// away from the spawn's plateau and its ramp, and above the shore.
    fn caves_allowed(&self, x: i32, z: i32, height: i32) -> bool {
        let (dx, dz) = (
            f64::from(x) + 0.5 - self.spawn[0],
            f64::from(z) + 0.5 - self.spawn[1],
        );
        let clear = PLATEAU_RADIUS + PLATEAU_RAMP + 16.0;
        height > SEA_LEVEL + 3 && dx * dx + dz * dz > clear * clear
    }

    /// How much of a cave region the block column `(x, z)` lies in, 0 to 1 (module docs, step 7):
    /// a quarter of the land, its edge fading.
    fn cave_region(&self, x: i32, z: i32) -> f64 {
        let noise = fractal(mix(self.seed ^ 0xCA7E_A2EA), x, z, CAVE_REGION_WAVE);
        smoothstep((noise - CAVE_REGION_LEVEL) / CAVE_REGION_EDGE)
    }

    /// The radius of the caves under the block column `(x, z)` of `biome`, whose surface lies at
    /// `height`: the biome's ([`Biome::caves`]) times [`CAVE_SIZE`] inside a cave region, fading at
    /// its edge and under ground lower than [`CAVE_MIN_HEIGHT`]; 0 where caves may not run.
    fn cave_radius(&self, biome: Biome, x: i32, z: i32, height: i32) -> f64 {
        let radius = biome.caves();
        if radius <= 0.0 || !self.caves_allowed(x, z, height) {
            return 0.0;
        }
        let high = smoothstep(f64::from(height - CAVE_MIN_HEIGHT) / 8.0);
        radius * CAVE_SIZE * high * self.cave_region(x, z)
    }

    /// The mouth of the lattice cell `(gx, gz)` of [`CAVE_MOUTH_STEP`] blocks, if it holds one
    /// (module docs, step 7): by [`CAVE_MOUTH_CHANCE`], at a spot inside a cave region with a cave
    /// under its roof; from that cave's floor under the spot it climbs in a way of its own until
    /// its floor lies [`CAVE_MOUTH_RISE`] blocks above the spot's surface.
    fn mouth_at(&self, gx: i32, gz: i32) -> Option<Mouth> {
        let spot = mix(self.seed ^ mix(0x7_0E7A ^ mix((gx as u64) ^ mix(gz as u64))));
        let draw = |salt: u64| mix(spot ^ salt);
        if unit(draw(3)) >= CAVE_MOUTH_CHANCE {
            return None;
        }
        let found = self
            .mouths
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&(gx, gz))
            .copied();
        if let Some(mouth) = found {
            return mouth;
        }
        let mouth = self.dig_mouth(gx, gz, draw);
        self.mouths
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert((gx, gz), mouth);
        mouth
    }

    /// The mouth of the lattice cell `(gx, gz)` that passed its chance, its draws `draw`
    /// ([`AdventureGround::mouth_at`]).
    fn dig_mouth(&self, gx: i32, gz: i32, draw: impl Fn(u64) -> u64) -> Option<Mouth> {
        // Within the lattice cell: the conversions are exact.
        let x = gx * CAVE_MOUTH_STEP + (draw(1) % CAVE_MOUTH_STEP as u64) as i32;
        let z = gz * CAVE_MOUTH_STEP + (draw(2) % CAVE_MOUTH_STEP as u64) as i32;
        if self.cave_region(x, z) < 0.5 {
            return None;
        }
        let mut samples = Samples::new(&self.caves);
        let caves = self
            .profile_at(&self.sites(column_origin(x, z)), &[], x, z, &mut samples)
            .caves;
        // The first tunnel cell under the roof, then the lowest of its run: the cave's floor.
        let mut floor = (caves.height - CAVE_DEPTH + 1..=caves.height - CAVE_MOUTH_DEPTH)
            .rev()
            .find(|&y| self.carved(&mut samples, &caves, &[], x, y, z))?;
        while self.carved(&mut samples, &caves, &[], x, floor - 1, z) {
            floor -= 1;
        }
        let turn = std::f64::consts::TAU * unit(draw(4));
        let [least, most] = CAVE_MOUTH_WIDTH;
        Some(Mouth {
            low: [f64::from(x) + 0.5, f64::from(floor), f64::from(z) + 0.5],
            along: [turn.cos(), turn.sin()],
            length: (f64::from(caves.height - floor) + CAVE_MOUTH_RISE) / CAVE_MOUTH_SLOPE,
            half_width: least + (most - least) * unit(draw(5)),
        })
    }

    /// The mouths that reach the box from `low` to `high` (block columns, both inclusive), in
    /// lattice order.
    fn mouths_near(&self, low: [i32; 2], high: [i32; 2]) -> Vec<Mouth> {
        let cell = |v: i32| v.div_euclid(CAVE_MOUTH_STEP);
        let mut found = Vec::new();
        for gx in cell(low[0] - MOUTH_REACH)..=cell(high[0] + MOUTH_REACH) {
            for gz in cell(low[1] - MOUTH_REACH)..=cell(high[1] + MOUTH_REACH) {
                let Some(mouth) = self.mouth_at(gx, gz) else {
                    continue;
                };
                let (from, to) = mouth.bounds();
                if from[0] <= high[0] && to[0] >= low[0] && from[1] <= high[1] && to[1] >= low[1] {
                    found.push(mouth);
                }
            }
        }
        found
    }

    /// Whether a cave carves the cell `(x, y, z)` of a column with the caves `caves`, under its
    /// surface where caves may run: a mouth's passage among `mouths` does, a mouth's floor never
    /// does; else a tunnel deeper than [`CAVE_MOUTH_DEPTH`], where the fields lie within its
    /// radius ([`underground::narrowing`]), so that a tunnel that only nears the surface carves
    /// nothing.
    fn carved(
        &self,
        samples: &mut Samples<'_>,
        caves: &CaveColumn,
        mouths: &[Mouth],
        x: i32,
        y: i32,
        z: i32,
    ) -> bool {
        let depth = caves.height - y;
        if !caves.allowed || y < CAVE_FLOOR || depth < 0 {
            return false;
        }
        let mut floor = false;
        for mouth in mouths {
            match mouth.holds(x, y, z) {
                Some(true) => return true,
                Some(false) => floor = true,
                None => {}
            }
        }
        if floor || caves.radius <= 0.0 || !(CAVE_MOUTH_DEPTH..CAVE_DEPTH).contains(&depth) {
            return false;
        }
        let r = caves.radius * narrowing(depth);
        samples.value(x, y, z) < r * r
    }

    /// The value of an ore cluster in `biome` drawn by `draw` ([`underground::ore_values`]), and
    /// the share of its cells that are fire ore (none in a Novice world).
    fn ore_draw(&self, biome: Biome, draw: u64) -> (u32, f64) {
        let values = underground::ore_values(self.world.tier, biome);
        let total: u64 = values.iter().map(|&(_, w)| u64::from(w)).sum();
        let mut pick = draw % total.max(1);
        let mut value = values[0].0;
        for &(v, w) in &values {
            if pick < u64::from(w) {
                value = v;
                break;
            }
            pick -= u64::from(w);
        }
        let fire = if self.world.tier == crate::worlds::ZoneLevel::NOVICE {
            0.0
        } else {
            biome.fire_vein()
        };
        (value, fire)
    }

    /// The buried ore clusters whose cells may lie in the box from `low` to `high` (block
    /// columns, both inclusive), in lattice order: a spot in each lattice cell of [`ORE_STEP`]
    /// blocks holds one by its biome's chance ([`Biome::ores`]), 1 to [`ORE_DEPTH`] blocks down.
    fn clusters_near(&self, low: [i32; 2], high: [i32; 2]) -> Vec<Cluster> {
        let cell = |v: i32| v.div_euclid(ORE_STEP);
        let mut found = Vec::new();
        for gx in cell(low[0] - 3)..=cell(high[0] + 3) {
            for gz in cell(low[1] - 3)..=cell(high[1] + 3) {
                let spot = mix(self.seed ^ mix(0x0_0E5E ^ mix((gx as u64) ^ mix(gz as u64))));
                let draw = |salt: u64| mix(spot ^ salt);
                // Within the lattice cell: the conversions are exact.
                let x = gx * ORE_STEP + (draw(1) % ORE_STEP as u64) as i32;
                let z = gz * ORE_STEP + (draw(2) % ORE_STEP as u64) as i32;
                let Some(zone) = self.zone_at(x, z) else {
                    continue;
                };
                let biome = self.recipe.zones[zone].biome;
                if unit(draw(3)) >= biome.ores() {
                    continue;
                }
                let depth = 1 + (draw(4) % ORE_DEPTH as u64) as i32;
                let y = self.height(x, z) - depth;
                if y < 4 {
                    continue;
                }
                let (value, fire) = self.ore_draw(biome, draw(5));
                let radius = 0.8 + 1.2 * unit(draw(6));
                found.push(Cluster {
                    centre: [f64::from(x) + 0.5, f64::from(y) + 0.5, f64::from(z) + 0.5],
                    radius2: radius * radius,
                    value,
                    fire,
                    seed: draw(7),
                });
            }
        }
        found
    }

    /// The patches of ore on the caves' walls whose cells may lie in the box from `low` to
    /// `high`, in lattice order: a spot in each lattice cell of [`ORE_STEP`] blocks inside a cave
    /// region holds one by [`CAVE_ORE_CHANCE`], as deep as the caves run, 2.5 to 4.5 blocks wide;
    /// its cells are ore only on a wall ([`CAVE_WALL`]).
    fn walls_near(&self, low: [i32; 2], high: [i32; 2]) -> Vec<Cluster> {
        let cell = |v: i32| v.div_euclid(ORE_STEP);
        let mut found = Vec::new();
        for gx in cell(low[0] - 5)..=cell(high[0] + 5) {
            for gz in cell(low[1] - 5)..=cell(high[1] + 5) {
                let spot = mix(self.seed ^ mix(0x3_0E5E ^ mix((gx as u64) ^ mix(gz as u64))));
                let draw = |salt: u64| mix(spot ^ salt);
                // Within the lattice cell: the conversions are exact.
                let x = gx * ORE_STEP + (draw(1) % ORE_STEP as u64) as i32;
                let z = gz * ORE_STEP + (draw(2) % ORE_STEP as u64) as i32;
                let Some(zone) = self.zone_at(x, z) else {
                    continue;
                };
                let biome = self.recipe.zones[zone].biome;
                if biome.caves() <= 0.0
                    || self.cave_region(x, z) < 0.5
                    || unit(draw(3)) >= CAVE_ORE_CHANCE
                {
                    continue;
                }
                let depth =
                    CAVE_MOUTH_DEPTH + (draw(4) % (CAVE_DEPTH - CAVE_MOUTH_DEPTH) as u64) as i32;
                let y = self.height(x, z) - depth;
                if y < CAVE_FLOOR {
                    continue;
                }
                let (value, fire) = self.ore_draw(biome, draw(5));
                let radius = 2.5 + 2.0 * unit(draw(6));
                found.push(Cluster {
                    centre: [f64::from(x) + 0.5, f64::from(y) + 0.5, f64::from(z) + 0.5],
                    radius2: radius * radius,
                    value,
                    fire,
                    seed: draw(7),
                });
            }
        }
        found
    }

    /// The ore of a wall patch among `walls` at `(x, y, z)`, a cell no cave carves, in the column
    /// with the caves `caves`: where a patch reaches and the cell lies on a tunnel's wall.
    fn ore_on_wall(
        samples: &mut Samples<'_>,
        walls: &[Cluster],
        caves: &CaveColumn,
        x: i32,
        y: i32,
        z: i32,
    ) -> Option<u32> {
        let depth = caves.height - y;
        if caves.radius <= 0.0 || !(CAVE_MOUTH_DEPTH..CAVE_DEPTH).contains(&depth) {
            return None;
        }
        let value = ore_of(walls, ORE_FILL, x, y, z)?;
        let wall = caves.radius * narrowing(depth) * CAVE_WALL;
        (samples.value(x, y, z) < wall * wall).then_some(value)
    }

    /// The ore clusters on the ground whose cells may lie in the box from `low` to `high`, in
    /// lattice order: a spot in each lattice cell of [`SURFACE_ORE_STEP`] blocks holds one by its
    /// biome's chance ([`Biome::surface_ores`]), on land above the shore, away from the spawn's
    /// plateau and its ramp and from a cave's mouth; its centre half a block to a block above the
    /// surface, its radius 0.9 to 2.4 blocks, so that it stands on the ground and sinks into it.
    fn surface_clusters_near(&self, low: [i32; 2], high: [i32; 2]) -> Vec<Cluster> {
        let cell = |v: i32| v.div_euclid(SURFACE_ORE_STEP);
        let mut found = Vec::new();
        for gx in cell(low[0] - 3)..=cell(high[0] + 3) {
            for gz in cell(low[1] - 3)..=cell(high[1] + 3) {
                let spot = mix(self.seed ^ mix(0x5_0E5E ^ mix((gx as u64) ^ mix(gz as u64))));
                let draw = |salt: u64| mix(spot ^ salt);
                // Within the lattice cell: the conversions are exact.
                let x = gx * SURFACE_ORE_STEP + (draw(1) % SURFACE_ORE_STEP as u64) as i32;
                let z = gz * SURFACE_ORE_STEP + (draw(2) % SURFACE_ORE_STEP as u64) as i32;
                let Some(zone) = self.zone_at(x, z) else {
                    continue;
                };
                let biome = self.recipe.zones[zone].biome;
                if unit(draw(3)) >= biome.surface_ores() {
                    continue;
                }
                let (dx, dz) = (
                    f64::from(x) + 0.5 - self.spawn[0],
                    f64::from(z) + 0.5 - self.spawn[1],
                );
                let clear = PLATEAU_RADIUS + PLATEAU_RAMP;
                if dx * dx + dz * dz <= clear * clear {
                    continue;
                }
                let height = self.height(x, z);
                if height <= SEA_LEVEL + 1 || self.open(x, z) {
                    continue;
                }
                let (value, fire) = self.ore_draw(biome, draw(5));
                let radius = 0.9 + 1.5 * unit(draw(6));
                let rise = 0.5 + 0.5 * unit(draw(4));
                found.push(Cluster {
                    centre: [
                        f64::from(x) + 0.5,
                        f64::from(height) + 0.5 + rise,
                        f64::from(z) + 0.5,
                    ],
                    radius2: radius * radius,
                    value,
                    fire,
                    seed: draw(7),
                });
            }
        }
        found
    }

    /// The ore of a surface cluster among `surface` above the column `(x, z)` of the profile
    /// `profile`, at `y` above its surface: in the air only, never on the sea or a mouth's
    /// opening, whole within the cluster's radius, and only on the ground or on more of it, so
    /// that no cell floats.
    fn ore_above(surface: &[Cluster], profile: &Profile, x: i32, y: i32, z: i32) -> Option<Cell> {
        let height = profile.height;
        if y <= height.max(SEA_LEVEL) || y > height + SURFACE_ORE_REACH || profile.shaft <= height {
            return None;
        }
        let mut ore = None;
        for at in height + 1..=y {
            ore = Some(ore_of(surface, 1.0, x, at, z)?);
        }
        ore.map(ore_cell)
    }

    /// The cell at `(x, y, z)` under or at the surface of the column `profile`: the cave's air,
    /// the ore or the ground's cell.
    #[allow(clippy::too_many_arguments)]
    fn under(
        &self,
        profile: &Profile,
        samples: &mut Samples<'_>,
        mouths: &[Mouth],
        clusters: &[Cluster],
        walls: &[Cluster],
        surface: &[Cluster],
        x: i32,
        y: i32,
        z: i32,
    ) -> Cell {
        let cell = profile.cell(y);
        if y > profile.height || profile.height - y > UNDER_REACH {
            return cell;
        }
        if y >= profile.shaft {
            return AIR_CELL;
        }
        if self.carved(samples, &profile.caves, mouths, x, y, z) {
            return CAVE_AIR;
        }
        if y < 4 {
            return cell;
        }
        // A surface cluster sinks into the ground, its surface cell included; a buried one keeps
        // under the surface.
        if profile.height - y <= SURFACE_ORE_REACH
            && let Some(value) = ore_of(surface, ORE_FILL, x, y, z)
        {
            return ore_cell(value);
        }
        if y < profile.height
            && let Some(value) = ore_of(clusters, ORE_FILL, x, y, z)
                .or_else(|| Self::ore_on_wall(samples, walls, &profile.caves, x, y, z))
        {
            return ore_cell(value);
        }
        cell
    }

    /// The plant above the block column `(x, z)` of the zone `zone`, whose surface lies at
    /// `height` (module docs, step 5); `shore` when the surface is the shore's sand.
    fn plant_at(
        &self,
        x: i32,
        z: i32,
        zone: Option<usize>,
        height: i32,
        shore: bool,
    ) -> Option<Cell> {
        if shore || height < SEA_LEVEL || height + 1 >= 256 {
            return None;
        }
        let plants = self.recipe.zones[zone?].biome.plants();
        if plants.is_empty() {
            return None;
        }
        let (dx, dz) = (
            f64::from(x) + 0.5 - self.spawn[0],
            f64::from(z) + 0.5 - self.spawn[1],
        );
        if dx * dx + dz * dz <= PLATEAU_RADIUS * PLATEAU_RADIUS {
            return None;
        }
        let draw = mix(self.seed ^ mix(0x9_1A47 ^ mix((x as u64) ^ mix(z as u64))));
        // The top 53 bits as a fraction, exact in an f64.
        let roll = (draw >> 11) as f64 / (1u64 << 53) as f64;
        let mut reach = 0.0;
        for plant in plants {
            reach += plant.share;
            if roll < reach {
                // Two bits: the conversion is exact.
                return Some(plant.cell((draw & 3) as u8));
            }
        }
        None
    }

    /// The cell at the world position `(x, y, z)`, `y` 0 to 255, as the column there holds it
    /// ([`AdventureGround::column`]).
    #[must_use]
    pub fn cell(&self, x: i32, y: i32, z: i32) -> Cell {
        let mut samples = Samples::new(&self.caves);
        let mouths = self.mouths_near([x, z], [x, z]);
        let profile = self.profile_at(
            &self.sites(column_origin(x, z)),
            &mouths,
            x,
            z,
            &mut samples,
        );
        if y <= profile.height {
            let clusters = self.clusters_near([x, z], [x, z]);
            let walls = self.walls_near([x, z], [x, z]);
            let surface = self.surface_clusters_near([x, z], [x, z]);
            return self.under(
                &profile,
                &mut samples,
                &mouths,
                &clusters,
                &walls,
                &surface,
                x,
                y,
                z,
            );
        }
        let cell = profile.cell(y);
        let reach = (1 + self.rise).max(SURFACE_ORE_REACH);
        if y <= profile.height.max(SEA_LEVEL) || y > profile.height + reach {
            return cell;
        }
        // A decoration's cell first, then a surface cluster's ore.
        self.placed_near([x, z], [x, z])
            .iter()
            .find_map(|placed| {
                placed
                    .column(x, z)
                    .find_map(|(at, cell)| (at == y).then_some(cell))
            })
            .or_else(|| {
                let surface = self.surface_clusters_near([x, z], [x, z]);
                Self::ore_above(&surface, &profile, x, y, z)
            })
            .unwrap_or(cell)
    }

    /// Whether the cell at `(x, y, z)` holds a block: the ground's and the decorations' do, the
    /// water and the air do not.
    #[must_use]
    pub fn solid(&self, x: i32, y: i32, z: i32) -> bool {
        if !(0..256).contains(&y) {
            return false;
        }
        let cell = self.cell(x, y, z);
        cell.kind != 0 && cell.kind != WATER_KIND
    }

    /// The highest `y` holding a block at the block column `(x, z)`: the ground's surface, or a
    /// decoration's cell above it.
    #[must_use]
    pub fn top_solid(&self, x: i32, z: i32) -> i32 {
        let profile = self.profile_alone(x, z);
        // A cave open to the sky: the ground's top lies under its shaft.
        let mut height = profile.shaft - 1;
        let floor = profile.height.max(SEA_LEVEL);
        let surface = self.surface_clusters_near([x, z], [x, z]);
        // A surface cluster's ore over the ground (in a shaft, the cave's air wins).
        if let Some(y) = (profile.height + 1..=profile.height + SURFACE_ORE_REACH)
            .rev()
            .find(|&y| Self::ore_above(&surface, &profile, x, y, z).is_some())
        {
            height = height.max(y);
        }
        self.placed_near([x, z], [x, z])
            .iter()
            .flat_map(|placed| placed.column(x, z).map(|(y, _)| y).collect::<Vec<_>>())
            .filter(|&y| y > floor && y < 256)
            .fold(height, i32::max)
    }

    /// The surface cell of the block column `(x, z)`: its zone's biome's, its sub-biome's, or the
    /// shore's sand.
    #[must_use]
    pub fn surface(&self, x: i32, z: i32) -> Cell {
        self.profile_alone(x, z).surface
    }

    /// Whether a cave opens the surface of the block column `(x, z)`.
    #[must_use]
    pub fn open(&self, x: i32, z: i32) -> bool {
        let profile = self.profile_alone(x, z);
        profile.shaft <= profile.height
    }

    /// The profile of the block column `(x, z)` read alone.
    fn profile_alone(&self, x: i32, z: i32) -> Profile {
        let mut samples = Samples::new(&self.caves);
        let mouths = self.mouths_near([x, z], [x, z]);
        self.profile_at(
            &self.sites(column_origin(x, z)),
            &mouths,
            x,
            z,
            &mut samples,
        )
    }

    /// The column at `origin` (a multiple of 16 on both axes): its 16 × 16 profiles, then
    /// [`ColumnData::generated`] with the template's fixed parts and the flat tint.
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidContent`] when `origin` is not a multiple of 16, or the template has
    /// no fixed part of the sort a chunk needs.
    pub fn column(&self, origin: [i32; 2]) -> Result<ColumnData, WorldError> {
        let mut profiles = Vec::with_capacity((COLUMN_EDGE * COLUMN_EDGE) as usize);
        let sites = self.sites(origin);
        let mut samples = Samples::new(&self.caves);
        let top = [origin[0] + COLUMN_EDGE - 1, origin[1] + COLUMN_EDGE - 1];
        let mouths = self.mouths_near(origin, top);
        for dx in 0..COLUMN_EDGE {
            for dz in 0..COLUMN_EDGE {
                profiles.push(self.profile_at(
                    &sites,
                    &mouths,
                    origin[0].saturating_add(dx),
                    origin[1].saturating_add(dz),
                    &mut samples,
                ));
            }
        }
        let edge = COLUMN_EDGE as usize;
        // The caves' air and the ore under each surface.
        let clusters = self.clusters_near(origin, top);
        let walls = self.walls_near(origin, top);
        let surface = self.surface_clusters_near(origin, top);
        let mut below: PointMap<(usize, usize, i32), Cell> = PointMap::default();
        for x in 0..edge {
            for z in 0..edge {
                let profile = &profiles[x * edge + z];
                let (wx, wz) = (origin[0] + x as i32, origin[1] + z as i32);
                let lowest = (profile.height - UNDER_REACH).max(4);
                for y in lowest..=profile.height {
                    let cell = self.under(
                        profile,
                        &mut samples,
                        &mouths,
                        &clusters,
                        &walls,
                        &surface,
                        wx,
                        y,
                        wz,
                    );
                    if cell != profile.cell(y) {
                        below.insert((x, z, y), cell);
                    }
                }
            }
        }
        // The decorations' cells in the column's air, the first one's where two meet.
        let mut grown: PointMap<(usize, usize, i32), Cell> = PointMap::default();
        for placed in self.placed_near(origin, top) {
            for dx in 0..COLUMN_EDGE {
                for dz in 0..COLUMN_EDGE {
                    let floor = profiles[(dx * COLUMN_EDGE + dz) as usize]
                        .height
                        .max(SEA_LEVEL);
                    let (x, z) = (origin[0] + dx, origin[1] + dz);
                    for (y, cell) in placed.column(x, z) {
                        if y > floor && y < 256 {
                            grown.entry((dx as usize, dz as usize, y)).or_insert(cell);
                        }
                    }
                }
            }
        }
        // The surface clusters' ore in the air the decorations left.
        for x in 0..edge {
            for z in 0..edge {
                let profile = &profiles[x * edge + z];
                let (wx, wz) = (origin[0] + x as i32, origin[1] + z as i32);
                for y in profile.height + 1..=profile.height + SURFACE_ORE_REACH {
                    if !grown.contains_key(&(x, z, y))
                        && let Some(ore) = Self::ore_above(&surface, profile, wx, y, wz)
                    {
                        grown.insert((x, z, y), ore);
                    }
                }
            }
        }
        let mut column =
            ColumnData::generated(origin, &self.template, Some(&self.tint), |x, y, z| {
                let y = i32::try_from(y).unwrap_or(i32::MAX);
                let profile = &profiles[x * edge + z];
                // The decorations and the surface ore lie above the surface, the caves and the ore
                // under it.
                let held = if y > profile.height {
                    grown.get(&(x, z, y))
                } else if profile.height - y <= UNDER_REACH {
                    below.get(&(x, z, y))
                } else {
                    None
                };
                held.copied().unwrap_or_else(|| profile.cell(y))
            })?;
        // A block entity on every plant a decoration or ore left, by chunk, in the order of their
        // cells.
        let mut records: std::collections::BTreeMap<usize, Vec<(i32, i32, i32)>> =
            std::collections::BTreeMap::new();
        for x in 0..edge {
            for z in 0..edge {
                let profile = &profiles[x * edge + z];
                let y = profile.height + 1;
                if profile.plant.is_none() || y <= SEA_LEVEL || grown.contains_key(&(x, z, y)) {
                    continue;
                }
                // Within the column: the conversions are exact.
                let k = (y / COLUMN_EDGE) as usize;
                records
                    .entry(k)
                    .or_default()
                    .push((y % COLUMN_EDGE, z as i32, x as i32));
            }
        }
        for (k, mut cells) in records {
            cells.sort_unstable();
            let block_entities = cells
                .into_iter()
                .map(|(y, z, x)| trove_content::kiwi::BlockEntityRecord {
                    pos: [x, y, z],
                    body: PLANT_BODY.to_vec(),
                })
                .collect();
            let records = trove_content::kiwi::ChunkRecords {
                block_entities,
                entities: Vec::new(),
            };
            column.set_records(k, &records)?;
        }
        Ok(column)
    }

    /// The spawn's block column: the one that holds the recipe's spawn.
    #[must_use]
    pub fn spawn_column(&self) -> [i32; 2] {
        // The spawn lies inside the world: the conversions are exact after the floor.
        [self.spawn[0].floor() as i32, self.spawn[1].floor() as i32]
    }

    /// The plateau's height around the spawn: the spawn zone's base height, at least two blocks
    /// above the sea.
    #[must_use]
    pub fn plateau(&self) -> i32 {
        self.plateau
    }

    /// The ground's part of the terrain's profile id: its version, the world's tier, seed and
    /// recipe version, and a digest of its decorations ([`Decorations::digest`]).
    #[must_use]
    pub fn profile(&self) -> String {
        format!(
            "adventure/{ADVENTURE_VERSION} tier={} seed={} recipe={} decor={:016x}",
            self.world.tier.get(),
            self.world.seed,
            self.world.recipe,
            self.decorations.digest()
        )
    }

    /// The world it is the ground of.
    #[must_use]
    pub fn world(&self) -> TierWorld {
        self.world
    }

    /// Its world's recipe.
    #[must_use]
    pub fn recipe(&self) -> &Recipe {
        &self.recipe
    }

    /// The layout of its zones, as the client computes it.
    #[must_use]
    pub fn layout(&self) -> &ZoneLayout {
        &self.layout
    }

    /// The fixed parts of its columns' chunks.
    #[must_use]
    pub fn template(&self) -> &ShellTemplate {
        &self.template
    }

    /// The tint of its columns' chunks.
    #[must_use]
    pub fn tint(&self) -> &TintField {
        &self.tint
    }
}

#[cfg(test)]
mod tests;
