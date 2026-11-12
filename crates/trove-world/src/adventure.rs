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
//!    relief times [`OCTAVES`] octaves of value noise of its wavelength, the rolling ground, and
//!    its hills ([`Hills`]): where a slower noise passes its level they rise over the rolling
//!    ground, with ridges along their crests, and their sides step in cliffs where a third noise
//!    runs high; dells sink where the noise falls as far the other way. Each noise is seeded by the
//!    world's seed and the biome. A biome with a sub-biome ([`SubBiome`]) drops its ground to the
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
//!    stands where the ground lies above the shore, away from the spawn's plateau, only where
//!    its whole footprint lies in one cell of the layout, so inside its zone, and only where the
//!    ground under its lowest cells lies at most a block below its origin's, so that it never
//!    hangs over a cliff. Its origin stands
//!    on the ground there and its cells fill the air around it, never the ground or the water;
//!    where two meet, the first square's in grid order holds the cell, and a decoration's cell
//!    takes a plant's place.
//!
//! 7. Under the surface lie caves and ore ([`underground`]): tunnels carved to air of light 0 in
//!    cave regions, under a roof, and clusters of the resource block by the world's tier and the
//!    biome, buried, on the caves' walls and standing on the ground, some with souls mixed in. The
//!    roof thins where the ground slopes, so a cave opens only a hillside, where a tunnel meets
//!    it, and never deeper than a short drop; the mouth's cells open to the sky take the sky's
//!    light, and no plant, decoration or surface ore grows on them; a surface cluster takes a
//!    plant's place, a decoration's cell its.
//!
//! 8. With its lots ([`AdventureGround::with_lots`], [`lots`]), a share of each zone's map columns
//!    by its biome are cornerstone lots: [`LOT_DEPTH`] cells of [`LOT_BASE`] under a plot's
//!    floor, air over it but for the decorations beside it that reach over it.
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
pub mod dungeons;
pub mod lots;
pub mod underground;

pub use decorations::{Decoration, Decorations, Growth, PLANT_BODY, Plant};
pub use lots::{LOT_BASE, LOT_DEPTH};
pub use underground::{CAVE_AIR, ORE_KIND, ore_cell, ore_name};

use underground::{
    CAVE_DEPTH, CAVE_FLOOR, CAVE_LINTEL, CAVE_MIN_HEIGHT, CAVE_MOUTH_DROP, CAVE_MOUTH_LEAST,
    CAVE_MOUTH_SPAN, CAVE_ORE_CHANCE, CAVE_PILLAR_REACH, CAVE_REGION_EDGE, CAVE_REGION_LEVEL,
    CAVE_REGION_WAVE, CAVE_ROOF, CAVE_SHEET, CAVE_SIZE, CAVE_SLOPE, CAVE_SLOPE_SPAN, CAVE_WALL,
    CaveField, ORE_DEPTH, ORE_STEP, SOUL_CHAIN, SOUL_CHANCE, SOUL_MOST, SURFACE_ORE_REACH,
    SURFACE_ORE_STEP, narrowing, unit,
};

/// The ground's version, in the terrain's profile id (`adventure/14`): a change to the algorithm
/// or to a biome's ground or growth bumps it, since stored edits sit on the ground it makes.
/// Version 2 adds the decorations, version 3 the plants, version 4 the caves and the ore, version
/// 5 narrows the caves' mouths, version 6 gathers the caves into regions under a roof, opens them
/// through sloping passages and adds the ore on the ground, in the cave walls and in veins of
/// fire; version 7 raises hills, ridges, cliffs and dells, opens the caves where hillsides meet
/// them in place of the passages, keeps decorations off cliffs' edges and mixes souls into the
/// ore; version 8 gives the decorations' glass and glow and the dungeons' cells the no-item bit,
/// and the dungeons' colour cells kind 23 ([`crate::columns::marked_cell`]); version 9 gives the
/// water under the sea's top cell [`DEEP_WATER`]; version 10 opens a dungeon's spot tags' cells;
/// version 11 writes a dungeon's traps with their block entities and its cells' fourth byte,
/// version 12 its decorations and plants with theirs, version 13 leaves out its anchors of kinds
/// 66, 72 and 82 again, version 14 writes its dirt and stone as hard dirt and hard stone.
pub const ADVENTURE_VERSION: u32 = 14;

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

/// The value of the water under the sea's top cell (FACT, the install's `gameplay/deepwater`, type
/// 19 value 16). The client swims slower in it than in the top cell's value 0: gravity -4 and a
/// fall of at most 5 blocks a second, against -29 and 10 (FACT, the exe's swim modes).
pub const DEEP_WATER: u32 = 16;

/// The water cell `depth` blocks below the sea's top: value 0 at the top and [`DEEP_WATER`] under
/// it, the light of [`WATER_LIGHT`] less [`WATER_FADE`] per block. OBSERVED, by depth under each
/// column's top water cell, in every world read: S1's conn 254, conns 710, 723 and 727 of
/// 2026-10-26 and the Drowned World of 2026-11-01 hold 16 in 1,418, 3,702, 2,172, 1,303,835 and
/// 8,096,109 cells under the top, against 0, 0, 0, 0 and 2 of 0; their top cells 0 in 90 to 99 %.
#[must_use]
pub fn water(depth: i32) -> Cell {
    let fade = u16::try_from(depth.max(0))
        .unwrap_or(u16::MAX)
        .saturating_mul(WATER_FADE);
    Cell {
        kind: WATER_KIND,
        data: if depth > 0 { DEEP_WATER } else { 0 },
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
    /// Its hills, ridges, cliffs and dells over the rolling ground.
    pub hills: Hills,
    /// The surface cell.
    pub surface: Cell,
    /// The cells under the surface down to the stone.
    pub soil: Cell,
    /// The stone below them.
    pub stone: Cell,
    /// Its sub-biome, if it has one.
    pub sub: Option<SubBiome>,
}

/// A biome's hills (ours, shaped after the official worlds' surfaces, docs/worldgen.md section 6):
/// where a slow noise of their own passes its level they rise over the rolling ground, with ridges
/// along their crests, and they step in terraces of cliffs where a third noise runs high; where
/// the noise falls as far below the level's negative, dells sink as the hills rise, smoothly.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hills {
    /// How high they rise at most, in blocks.
    pub height: f64,
    /// How deep the dells sink at most, in blocks.
    pub dells: f64,
    /// The longest wavelength of their noise, in blocks.
    pub wavelength: f64,
    /// The noise's level above which they rise; the dells sink below its negative.
    pub level: f64,
    /// Over how much of the noise past the level they rise to their height: little for mesas.
    pub rise: f64,
    /// How high the ridges along their crests rise, in blocks.
    pub ridges: f64,
    /// The height of the terraces they step by, in blocks; 0 for none.
    pub terrace: f64,
    /// How much of them the cliffs take: the cliff noise's level lies 0.4 less this.
    pub cliffs: f64,
}

/// The width of a ridge's crest in its noise (ours): the crest rises where the noise lies within
/// this of 0.
const RIDGE_WIDTH: f64 = 0.25;

/// The longest wavelength of the noise that steps the hills in cliffs, in blocks (ours).
const CLIFF_WAVELENGTH: f64 = 160.0;

/// The cliff noise's level for no cliffs, and over how much of the noise above its level the
/// terraces sharpen to cliffs (ours).
const CLIFF_LEVEL: f64 = 0.4;
const CLIFF_EDGE: f64 = 0.05;

/// How much a terrace's top still rises with the hill under it (ours): a terrace of 12 blocks
/// ends in a cliff of 9.
const TERRACE_TILT: f64 = 0.25;

impl Hills {
    /// Their height over the rolling ground at `(x, z)`, their noises seeded by `seed`, in
    /// blocks: the dells' below it.
    fn at(&self, seed: u64, x: i32, z: i32) -> f64 {
        if self.height <= 0.0 && self.dells <= 0.0 {
            return 0.0;
        }
        let noise = fractal(mix(seed ^ 0x41), x, z, self.wavelength);
        let up = (noise - self.level) / self.rise;
        let mut hill = self.height * smoothstep(up)
            - self.dells * smoothstep((-noise - self.level) / self.rise);
        if self.ridges > 0.0 && up > 0.0 {
            let ridge = fractal(mix(seed ^ 0x42), x, z, self.wavelength / 2.0);
            // Rounded at the top: a crest of one block would stand like a wall.
            let crest = smoothstep(1.0 - ridge.abs() / RIDGE_WIDTH);
            hill += self.ridges * crest * smoothstep(2.0 * up);
        }
        // Only the hills step: terraced dells would ring like a pit.
        if self.terrace > 0.0 && hill > 0.0 {
            let level = fractal(mix(seed ^ 0x43), x, z, CLIFF_WAVELENGTH);
            let cliff = smoothstep((level - (CLIFF_LEVEL - self.cliffs)) / CLIFF_EDGE);
            if cliff > 0.0 {
                let steps = hill / self.terrace;
                let step = steps.floor();
                let stepped = self.terrace * (step + TERRACE_TILT * (steps - step));
                hill += cliff * (stepped - hill);
            }
        }
        hill
    }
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
            Self::Highlands => (98.0, 12.0, 112.0, grass(0), dirt(0), stone(0)),
            // OBSERVED, the peaceful hills of three worlds: a median of 83 or 84.
            Self::Peaceful => (84.0, 6.0, 128.0, grass(2), dirt(2), stone(2)),
            Self::Undead => (90.0, 12.0, 96.0, grass(1), dirt(1), stone(1)),
            Self::Fae => (94.0, 14.0, 96.0, grass(4), dirt(3), stone(3)),
            // OBSERVED, the frontier of three worlds: a median of 78 to 93.
            Self::Frontier => (82.0, 8.0, 96.0, grass(6), dirt(5), stone(5)),
            // Snow (kind 100) over tundra dirt (kind 102), the install's tundra blocks (FACT);
            // OBSERVED, the capture's tundra: a median of 104, snow on 93 % of its tops.
            Self::Tundra => (104.0, 5.0, 128.0, solid(100, 0), solid(102, 0), stone(6)),
            // OBSERVED, two candy biomes: a median of 102 to 104. Their stone is the install's
            // candy stone (ours: the official candy ground lies on coloured blocks).
            Self::Candy => (102.0, 14.0, 48.0, grass(7), dirt(6), stone(7)),
            Self::Dragon => (104.0, 14.0, 144.0, grass(5), dirt(4), stone(4)),
            Self::Radiant => (92.0, 12.0, 96.0, grass(9), dirt(8), stone(9)),
            // A swamp a little above the sea, with ponds in its hollows.
            Self::Dino => (66.0, 8.0, 96.0, grass(12), dirt(10), stone(15)),
            // The upper level: grass of value 9 over the install's giantlands stone (value 17);
            // OBSERVED, the capture's two-level biome: a median of 128 to 131.
            Self::Giantlands => (129.0, 3.0, 96.0, grass(9), stone(17), stone(17)),
        };
        // Height, dells, wavelength, level, rise, ridges, terrace and cliffs (ours), set so that
        // the biomes the goldens hold measure as theirs do: the surface's tenth percentile, median
        // and ninetieth within a few blocks of theirs and its highest near theirs, a step of a
        // block or none between 96 and 99 % of neighbouring columns and of nine or more (a cliff)
        // between 0.4 and 1.7 % (OBSERVED, docs/worldgen.md section 6). The highlands' hills are
        // ridged, the peaceful hills' rare and steep over dells, the frontier's mesas, the
        // tundra's and the candy's lone peaks; the rest ours.
        let (height, dells, hill_wave, level, rise, ridges, terrace, cliffs) = match self {
            Self::Sea | Self::Giantlands => (0.0, 0.0, 128.0, 1.0, 1.0, 0.0, 0.0, 0.0),
            Self::Highlands => (40.0, 0.0, 160.0, 0.15, 0.4, 30.0, 12.0, 0.5),
            Self::Peaceful => (54.0, 18.0, 96.0, 0.37, 0.3, 0.0, 12.0, 1.0),
            Self::Undead | Self::Radiant => (36.0, 10.0, 144.0, 0.15, 0.35, 20.0, 12.0, 0.3),
            Self::Fae => (36.0, 0.0, 128.0, 0.10, 0.4, 0.0, 12.0, 0.15),
            Self::Frontier => (32.0, 10.0, 128.0, 0.15, 0.15, 0.0, 12.0, 0.6),
            Self::Tundra => (50.0, 0.0, 144.0, 0.36, 0.3, 20.0, 12.0, 1.0),
            Self::Candy => (50.0, 0.0, 144.0, 0.20, 0.35, 10.0, 12.0, 0.7),
            Self::Dragon => (60.0, 0.0, 192.0, 0.10, 0.45, 40.0, 14.0, 0.5),
            Self::Dino => (30.0, 0.0, 160.0, 0.30, 0.3, 0.0, 12.0, 0.3),
        };
        let hills = Hills {
            height,
            dells,
            wavelength: hill_wave,
            level,
            rise,
            ridges,
            terrace,
            cliffs,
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
            hills,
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
    /// The column's caves: their radius and roof.
    caves: CaveColumn,
    /// The lowest `y` of the opening a cave makes down from the surface, `height + 1` where none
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
/// fire ore ([`Biome::fire_vein`]), its cells' seed and its souls.
#[derive(Debug, Clone, Copy)]
struct Cluster {
    centre: [f64; 3],
    radius2: f64,
    value: u32,
    fire: f64,
    seed: u64,
    souls: Souls,
}

/// The souls mixed into a cluster ([`underground::SOUL_CHANCE`]): their ore's value and the cells
/// they take, a chain of neighbours from the cluster's cell nearest its centre.
#[derive(Debug, Clone, Copy, Default)]
struct Souls {
    value: u32,
    cells: [[i32; 3]; SOUL_MOST],
    count: usize,
}

impl Souls {
    /// The soul's value at `(x, y, z)`, if a soul takes the cell.
    fn at(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        self.cells[..self.count]
            .contains(&[x, y, z])
            .then_some(self.value)
    }
}

impl Cluster {
    /// Whether the cell `(x, y, z)` lies within its radius and its draw makes it ore at `fill`.
    fn holds(&self, fill: f64, x: i32, y: i32, z: i32) -> bool {
        let at = [f64::from(x) + 0.5, f64::from(y) + 0.5, f64::from(z) + 0.5];
        let d2: f64 = (0..3)
            .map(|i| (at[i] - self.centre[i]) * (at[i] - self.centre[i]))
            .sum();
        d2 <= self.radius2 && unit(self.draw(x, y, z)) < fill
    }

    /// The draw of its cell `(x, y, z)`.
    fn draw(&self, x: i32, y: i32, z: i32) -> u64 {
        mix(self.seed ^ mix((x as u64) ^ mix((y as u64) ^ mix(z as u64))))
    }

    /// The cluster with `count` souls of `value` mixed in: from its cell nearest its centre that
    /// `takes`, each next one a neighbour of the last that `takes` and no soul holds yet, the
    /// first of the six by a draw of the last; the chain ends early where none is left.
    fn with_souls(
        mut self,
        value: u32,
        count: usize,
        mut takes: impl FnMut(i32, i32, i32) -> bool,
    ) -> Self {
        // Within the world's few thousand blocks: the conversions are exact.
        let reach = self.radius2.sqrt().ceil() as i32;
        let [cx, cy, cz] = self.centre.map(|v| v.floor() as i32);
        let mut nearest: Option<(i32, [i32; 3])> = None;
        for dx in -reach..=reach {
            for dy in -reach..=reach {
                for dz in -reach..=reach {
                    let d2 = dx * dx + dy * dy + dz * dz;
                    if nearest.is_some_and(|(best, _)| best <= d2) {
                        continue;
                    }
                    let (x, y, z) = (cx + dx, cy + dy, cz + dz);
                    if takes(x, y, z) {
                        nearest = Some((d2, [x, y, z]));
                    }
                }
            }
        }
        let Some((_, first)) = nearest else {
            return self;
        };
        let mut souls = Souls {
            value,
            cells: [first; SOUL_MOST],
            count: 1,
        };
        while souls.count < count.min(SOUL_MOST) {
            let [x, y, z] = souls.cells[souls.count - 1];
            // Two bits and a half of the draw: the first neighbour tried.
            let start = (self.draw(x, y, z) % 6) as usize;
            let next = (0..6)
                .map(|i| NEIGHBOURS[(start + i) % 6])
                .map(|[dx, dy, dz]| [x + dx, y + dy, z + dz])
                .find(|&[nx, ny, nz]| {
                    !souls.cells[..souls.count].contains(&[nx, ny, nz]) && takes(nx, ny, nz)
                });
            let Some(next) = next else {
                break;
            };
            souls.cells[souls.count] = next;
            souls.count += 1;
        }
        self.souls = souls;
        self
    }
}

/// A cell's six neighbours' offsets.
const NEIGHBOURS: [[i32; 3]; 6] = [
    [1, 0, 0],
    [-1, 0, 0],
    [0, 1, 0],
    [0, -1, 0],
    [0, 0, 1],
    [0, 0, -1],
];

/// How many souls a cluster whose draw is `draw` holds (module docs, step 7): none but by
/// [`SOUL_CHANCE`], then one more by [`SOUL_CHAIN`] each, at most [`SOUL_MOST`].
fn soul_count(draw: u64) -> usize {
    if unit(draw) >= SOUL_CHANCE {
        return 0;
    }
    let mut count = 1;
    while count < SOUL_MOST && unit(mix(draw ^ count as u64)) < SOUL_CHAIN {
        count += 1;
    }
    count
}

/// The value of fire ore, which veins the others (FACT, the models `FUN_140454310` registers).
const FIRE_ORE: u32 = 3;

/// A block column's caves: their radius in the fields' units (0 where none run), the surface's
/// height, whether caves may run there at all, and how thick their roof stays under the surface.
#[derive(Debug, Clone, Copy, PartialEq)]
struct CaveColumn {
    radius: f64,
    height: i32,
    allowed: bool,
    roof: i32,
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

/// The value of the ore at `(x, y, z)` among `clusters`, the first one's where two meet: a soul
/// where one takes the cell, else within a cluster's radius, a share `fill` of its cells.
fn ore_of(clusters: &[Cluster], fill: f64, x: i32, y: i32, z: i32) -> Option<u32> {
    clusters.iter().find_map(|cluster| {
        if let Some(soul) = cluster.souls.at(x, y, z) {
            return Some(soul);
        }
        if !cluster.holds(fill, x, y, z) {
            return None;
        }
        let cell = cluster.draw(x, y, z);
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
    /// The caves of the block columns read alone lately ([`AdventureGround::caves_of`]): a body
    /// moving reads the cells of the same few columns again and again.
    read_alone: Arc<CaveMemo>,
    /// Its dungeons ([`dungeons`]).
    dungeons: Arc<dungeons::DungeonPlan>,
    /// Its cornerstone lots ([`lots`]).
    lots: Arc<lots::Lots>,
    /// The cells read alone lately ([`AdventureGround::cell`]).
    cells: CellMemo,
}

/// The caves of block columns and the lowest `y` of their openings, by column.
type CaveMemo = Mutex<PointMap<(i32, i32), (CaveColumn, i32)>>;

/// The cells [`AdventureGround::cell`] read lately. Each is worked out from noise (a block
/// column's profile, and in the air just above the ground the decorations in reach), and a
/// player's touch box and liquid probe at every movement update, and an awake mob's sweep at
/// every tick, read the same few cells again and again (2026-11-12 benchmark: a movement update
/// in a tier world took 0.6 to 1.3 ms against 0.012 ms in a flat one). Two generations of
/// [`CELL_MEMO`] cells: once the newer fills it becomes the older. A cell is a function of the
/// ground alone, so the memo holds while it lives; a clone, and a ground a builder changed,
/// start with none.
#[derive(Default)]
struct CellMemo(Mutex<CellGenerations>);

#[derive(Default)]
struct CellGenerations {
    newer: PointMap<(i32, i32, i32), Cell>,
    older: PointMap<(i32, i32, i32), Cell>,
}

/// The cells of each of [`CellMemo`]'s generations (ours): some thousands of block columns'
/// worth around the players and the mobs, about 1 MiB.
const CELL_MEMO: usize = 32_768;

impl Clone for CellMemo {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl CellMemo {
    fn lock(&self) -> std::sync::MutexGuard<'_, CellGenerations> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn get(&self, at: (i32, i32, i32)) -> Option<Cell> {
        let memo = self.lock();
        memo.newer.get(&at).or_else(|| memo.older.get(&at)).copied()
    }

    fn put(&self, at: (i32, i32, i32), cell: Cell) {
        let mut memo = self.lock();
        if memo.newer.len() >= CELL_MEMO {
            memo.older = std::mem::take(&mut memo.newer);
        }
        memo.newer.insert(at, cell);
    }
}

/// The most block columns [`CaveMemo`] keeps before it starts anew (ours).
const CAVE_MEMO: usize = 65_536;

/// The heights of the block columns a reading needs, kept as it reads them, with the cells near
/// each map column they lie in ([`AdventureGround::sites`]), the caves under each before its
/// opening is judged ([`AdventureGround::raw_caves`]) and the openings judged
/// ([`AdventureGround::mouth`]).
struct Heights<'a> {
    ground: &'a AdventureGround,
    sites: PointMap<(i32, i32), Vec<Site>>,
    at: PointMap<(i32, i32), i32>,
    caves: PointMap<(i32, i32), (CaveColumn, i32)>,
    mouths: PointMap<(i32, i32), bool>,
    /// Whether the reading is of a cell or a column alone, whose caves the ground keeps.
    alone: bool,
}

impl<'a> Heights<'a> {
    fn new(ground: &'a AdventureGround) -> Self {
        Self {
            ground,
            sites: PointMap::default(),
            at: PointMap::default(),
            caves: PointMap::default(),
            mouths: PointMap::default(),
            alone: false,
        }
    }

    /// A reading of a cell or a block column alone.
    fn alone(ground: &'a AdventureGround) -> Self {
        Self {
            alone: true,
            ..Self::new(ground)
        }
    }

    /// The cells near the map column at `origin`.
    fn sites(&mut self, origin: [i32; 2]) -> &[Site] {
        self.sites
            .entry((origin[0], origin[1]))
            .or_insert_with(|| self.ground.sites(origin))
    }

    /// The ground's height at the block column `(x, z)` ([`AdventureGround::height`]).
    fn get(&mut self, x: i32, z: i32) -> i32 {
        if let Some(&height) = self.at.get(&(x, z)) {
            return height;
        }
        let ground = self.ground;
        let height = ground.height_among(self.sites(column_origin(x, z)), x, z);
        self.at.insert((x, z), height);
        height
    }
}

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
            read_alone: Arc::default(),
            cells: CellMemo::default(),
            dungeons: Arc::default(),
            lots: Arc::default(),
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
        self.cells = CellMemo::default();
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
        let reach = chosen.reach();
        if [
            (-reach, -reach),
            (-reach, reach),
            (reach, -reach),
            (reach, reach),
            (0, 0),
        ]
        .into_iter()
        .any(|(dx, dz)| self.near_dungeon(x + dx, z + dz))
        {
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
        // Two bits: the conversion is exact.
        let turns = (draw(5) & 3) as u8;
        let base: Vec<(i32, i32)> = chosen
            .base()
            .iter()
            .map(|&(bx, bz)| turned(bx, bz, turns))
            .collect();
        // None stands in a cornerstone lot, though one may reach over it ([`lots`]).
        let in_lot = |(ox, oz): (i32, i32)| self.lot_of(x + ox, z + oz).is_some();
        if in_lot((0, 0)) || base.iter().copied().any(in_lot) {
            return None;
        }
        // The ground under its lowest cells at most a block below its origin's: none hangs over
        // a cliff's edge.
        let hangs = base
            .iter()
            .any(|&(ox, oz)| self.height(x + ox, z + oz) < height - 1);
        if hangs {
            return None;
        }
        let placed = Placed {
            origin: [x, height + 1, z],
            turns,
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
        let own = ground.base
            + ground.relief * fractal(seed, x, z, ground.wavelength)
            + ground.hills.at(seed, x, z);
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
        self.height_among(&self.sites(column_origin(x, z)), x, z)
    }

    /// The ground's height at the block column `(x, z)` before the dungeons' floors.
    fn unpadded_height(&self, x: i32, z: i32) -> i32 {
        let (blended, _) = self.blended(&self.sites(column_origin(x, z)), x, z, None);
        self.with_plateau(x, z, blended)
    }

    /// The ground's height at the block column `(x, z)`, `sites` the cells near its map column.
    fn height_among(&self, sites: &[Site], x: i32, z: i32) -> i32 {
        let (blended, _) = self.blended(sites, x, z, None);
        self.padded(x, z, self.with_plateau(x, z, blended))
    }

    /// The block column's profile: its height and cells, and its caves' opening to the sky.
    /// `sites` are the cells near its map column, `heights` the heights read so far.
    fn profile_at(
        &self,
        sites: &[Site],
        heights: &mut Heights<'_>,
        x: i32,
        z: i32,
        samples: &mut Samples<'_>,
    ) -> Profile {
        let zone = self.zone_at(x, z);
        let (blended, into) = self.blended(sites, x, z, zone);
        let height = self.padded(x, z, self.with_plateau(x, z, blended));
        heights.at.insert((x, z), height);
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
        let (caves, mut shaft) = self.caves_of(heights, samples, x, z);
        let cleared = self.cleared(x, z);
        if cleared {
            // No cave opens a dungeon's ground.
            shaft = height + 1;
        }
        let plant = if shaft <= height || cleared {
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

    /// The caves of the block column `(x, z)` and the lowest `y` of their opening to the sky,
    /// its height + 1 where they do not open it (module docs, step 7). Where its roof thins to
    /// nothing a cave may open it: a dent too shallow to walk into keeps its cells, and so does an
    /// opening that is no mouth's ([`AdventureGround::mouth`]); an opening deeper than a short
    /// drop keeps a lintel over the rest. A roof or lintel beside an opening that no neighbour
    /// holds stands on the cave's floor as a pillar ([`AdventureGround::pillar`]).
    fn caves_of(
        &self,
        heights: &mut Heights<'_>,
        samples: &mut Samples<'_>,
        x: i32,
        z: i32,
    ) -> (CaveColumn, i32) {
        if heights.alone
            && let Some(&found) = self.memo().get(&(x, z))
        {
            return found;
        }
        let found = self.judge_caves(heights, samples, x, z);
        if heights.alone {
            let mut memo = self.memo();
            if memo.len() >= CAVE_MEMO {
                memo.clear();
            }
            memo.insert((x, z), found);
        }
        found
    }

    /// The caves read alone lately.
    fn memo(&self) -> std::sync::MutexGuard<'_, PointMap<(i32, i32), (CaveColumn, i32)>> {
        self.read_alone
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The caves of the block column `(x, z)` and the lowest `y` of their opening, judged
    /// ([`AdventureGround::caves_of`]).
    fn judge_caves(
        &self,
        heights: &mut Heights<'_>,
        samples: &mut Samples<'_>,
        x: i32,
        z: i32,
    ) -> (CaveColumn, i32) {
        let (mut caves, open) = self.raw_caves(heights, samples, x, z);
        let height = caves.height;
        if open > 0 {
            caves.roof = if open < CAVE_MOUTH_LEAST {
                open
            } else if open > CAVE_MOUTH_DROP {
                (open - CAVE_MOUTH_DROP).clamp(CAVE_LINTEL, CAVE_ROOF)
            } else if !self.mouth(heights, samples, x, z) {
                open
            } else {
                return (caves, height + 1 - open);
            };
        }
        // A column a cave does not open keeps a lintel's ground over it at least, so that
        // its neighbours' on a slope meet it.
        caves.roof = caves.roof.max(CAVE_LINTEL);
        if let Some(pillar) = self.pillar(heights, samples, &caves, x, z) {
            caves.roof = pillar;
        }
        (caves, height + 1)
    }

    /// The caves of the block column `(x, z)` under the roof its slope leaves, before its opening
    /// is judged, and how deep they open its surface, 0 where they do not.
    fn raw_caves(
        &self,
        heights: &mut Heights<'_>,
        samples: &mut Samples<'_>,
        x: i32,
        z: i32,
    ) -> (CaveColumn, i32) {
        if let Some(&found) = heights.caves.get(&(x, z)) {
            return found;
        }
        let height = heights.get(x, z);
        let mut caves = CaveColumn {
            radius: 0.0,
            height,
            allowed: false,
            roof: CAVE_ROOF,
        };
        if let Some(biome) = self.zone_at(x, z).map(|zone| self.recipe.zones[zone].biome)
            && biome.caves() > 0.0
            && self.caves_allowed(x, z, height)
        {
            caves.allowed = true;
            caves.radius = self.cave_radius(biome, x, z, height);
            if caves.radius > 0.0 {
                caves.roof = Self::roof(heights, x, z);
            }
        }
        let open = if caves.roof == 0 {
            height + 1 - Self::shaft(samples, &caves, x, z)
        } else {
            0
        };
        heights.caves.insert((x, z), (caves, open));
        (caves, open)
    }

    /// The roof that makes the top of the block column `(x, z)`, with the caves `caves` and not
    /// open, a pillar: where its ground's top rests on a cave within [`CAVE_PILLAR_REACH`] blocks
    /// beside an opening, and no neighbour as high or higher holds it, its ground's top meeting
    /// this one's and either higher or thicker, the cells down to that cave's floor stay, so that
    /// nothing floats.
    fn pillar(
        &self,
        heights: &mut Heights<'_>,
        samples: &mut Samples<'_>,
        caves: &CaveColumn,
        x: i32,
        z: i32,
    ) -> Option<i32> {
        if caves.radius <= 0.0 {
            return None;
        }
        let first = Self::first_carved(samples, caves, x, z)?;
        let (mut beside, mut held) = (false, false);
        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let (nx, nz) = (x + dx, z + dz);
            let (mut near, open) = self.raw_caves(heights, samples, nx, nz);
            if (CAVE_MOUTH_LEAST..=CAVE_MOUTH_DROP).contains(&open) {
                beside = true;
                continue;
            }
            if near.height < caves.height || held {
                continue;
            }
            near.roof = Self::kept_roof(&near, open);
            held = match Self::first_carved(samples, &near, nx, nz) {
                None => true,
                Some(below) => {
                    near.height - below < caves.height
                        && (near.height > caves.height || below > first)
                }
            };
        }
        if !beside || held {
            return None;
        }
        let mut end = first;
        while Self::carved(samples, caves, x, caves.height - end, z) {
            end += 1;
        }
        Some(end)
    }

    /// The depth of the first cell a cave carves under the surface of the block column `(x, z)`
    /// with the caves `caves`, within [`CAVE_PILLAR_REACH`] blocks.
    fn first_carved(samples: &mut Samples<'_>, caves: &CaveColumn, x: i32, z: i32) -> Option<i32> {
        (caves.roof..CAVE_PILLAR_REACH)
            .find(|&depth| Self::carved(samples, caves, x, caves.height - depth, z))
    }

    /// The lowest `y` of the cells carved from the surface of the column `(x, z)` down, with the
    /// caves `caves`: `height + 1` where its surface cell stays.
    fn shaft(samples: &mut Samples<'_>, caves: &CaveColumn, x: i32, z: i32) -> i32 {
        let mut shaft = caves.height + 1;
        while Self::carved(samples, caves, x, shaft - 1, z) {
            shaft -= 1;
        }
        shaft
    }

    /// Whether the opening the caves would make in the block column `(x, z)`, an opening of a
    /// mouth's depth, is a mouth's (module docs, step 7): with the openings it joins, those
    /// beside it whose floors lie at most a block apart, it leads out to ground no higher than a
    /// floor beside it, and in to a cave under cover, two blocks high from a floor beside it at
    /// least, so that it is neither a hole in the hillside nor a dent with no cave behind it.
    /// All the openings joined decide alike; more than [`CAVE_MOUTH_SPAN`] of them make none.
    fn mouth(&self, heights: &mut Heights<'_>, samples: &mut Samples<'_>, x: i32, z: i32) -> bool {
        if let Some(&known) = heights.mouths.get(&(x, z)) {
            return known;
        }
        let mouth_deep = |open: i32| (CAVE_MOUTH_LEAST..=CAVE_MOUTH_DROP).contains(&open);
        let mut joined = vec![(x, z)];
        let mut seen: PointMap<(i32, i32), ()> = PointMap::default();
        seen.insert((x, z), ());
        let (mut out, mut into) = (false, false);
        let mut next = 0;
        while next < joined.len() && joined.len() <= CAVE_MOUTH_SPAN {
            let (jx, jz) = joined[next];
            next += 1;
            let (caves, open) = self.raw_caves(heights, samples, jx, jz);
            let floor = caves.height + 1 - open;
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (nx, nz) = (jx + dx, jz + dz);
                let (mut near, open) = self.raw_caves(heights, samples, nx, nz);
                if mouth_deep(open) {
                    let apart = (near.height + 1 - open - floor).abs();
                    if apart <= 1 && seen.insert((nx, nz), ()).is_none() {
                        joined.push((nx, nz));
                    }
                    continue;
                }
                if near.height <= floor {
                    out = true;
                } else if !into {
                    // Its caves as they stay, a pillar's ground included.
                    near.roof = Self::kept_roof(&near, open);
                    if let Some(pillar) = self.pillar(heights, samples, &near, nx, nz) {
                        near.roof = pillar;
                    }
                    into = Self::carved(samples, &near, nx, floor, nz)
                        && Self::carved(samples, &near, nx, floor + 1, nz);
                }
            }
        }
        let opens = joined.len() <= CAVE_MOUTH_SPAN && out && into;
        for at in joined {
            heights.mouths.insert(at, opens);
        }
        opens
    }

    /// The roof a column that does not open keeps over its caves, `caves` as its slope leaves
    /// them and `open` how deep they would open it: a lintel over a deep opening, a dent's cells,
    /// and a lintel's ground at least.
    fn kept_roof(caves: &CaveColumn, open: i32) -> i32 {
        if open > CAVE_MOUTH_DROP {
            (open - CAVE_MOUTH_DROP).clamp(CAVE_LINTEL, CAVE_ROOF)
        } else {
            caves.roof.max(open).max(CAVE_LINTEL)
        }
    }

    /// How thick the caves' roof stays under the block column `(x, z)` (module docs, step 7):
    /// [`CAVE_ROOF`] under flat ground, thinning as the ground's slope there rises through
    /// [`CAVE_SLOPE`], to nothing once thinner than [`CAVE_LINTEL`].
    fn roof(heights: &mut Heights<'_>, x: i32, z: i32) -> i32 {
        let span = CAVE_SLOPE_SPAN;
        let across = |a: i32, b: i32| f64::from((a - b).abs()) / f64::from(2 * span);
        let along_x = across(heights.get(x + span, z), heights.get(x - span, z));
        let along_z = across(heights.get(x, z + span), heights.get(x, z - span));
        let [least, most] = CAVE_SLOPE;
        let thin = smoothstep((along_x.max(along_z) - least) / (most - least));
        // Within the roof's few blocks: the conversion is exact.
        let roof = (f64::from(CAVE_ROOF) * (1.0 - thin)).round() as i32;
        // None thinner than a lintel: it would float where the columns around it open.
        if roof < CAVE_LINTEL { 0 } else { roof }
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

    /// Whether a cave carves the cell `(x, y, z)` of a column with the caves `caves`: a tunnel
    /// does ([`AdventureGround::tunnel`]), and so does one across a sheet of ground no thicker
    /// than [`CAVE_SHEET`] between two of its cells, above and below, which would float.
    fn carved(samples: &mut Samples<'_>, caves: &CaveColumn, x: i32, y: i32, z: i32) -> bool {
        if Self::tunnel(samples, caves, x, y, z) {
            return true;
        }
        let Some(up) = (1..=CAVE_SHEET).find(|&up| Self::tunnel(samples, caves, x, y + up, z))
        else {
            return false;
        };
        (1..=CAVE_SHEET + 1 - up).any(|down| Self::tunnel(samples, caves, x, y - down, z))
    }

    /// Whether a tunnel runs through the cell `(x, y, z)` of a column with the caves `caves`:
    /// under the column's roof and above its end ([`underground::narrowing`]), where the fields
    /// lie within its radius, so that a tunnel that only nears a flat surface carves nothing.
    fn tunnel(samples: &mut Samples<'_>, caves: &CaveColumn, x: i32, y: i32, z: i32) -> bool {
        let depth = caves.height - y;
        if !caves.allowed
            || caves.radius <= 0.0
            || y < CAVE_FLOOR
            || !(caves.roof..CAVE_DEPTH).contains(&depth)
        {
            return false;
        }
        let r = caves.radius * narrowing(depth);
        samples.value(x, y, z) < r * r
    }

    /// The souls a cluster of `biome` whose draw is `draw` holds, their ore and how many (module
    /// docs, step 7): none in a Novice world (OBSERVED, [`underground::SOUL_CHANCE`]).
    fn souls_of(&self, biome: Biome, draw: u64) -> Option<(u32, usize)> {
        if self.world.tier == crate::worlds::ZoneLevel::NOVICE {
            return None;
        }
        let value = biome.soul()?;
        let count = soul_count(draw);
        (count > 0).then_some((value, count))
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
                let height = self.height(x, z);
                let y = height - depth;
                if y < 4 {
                    continue;
                }
                let (value, fire) = self.ore_draw(biome, draw(5));
                let radius = 0.8 + 1.2 * unit(draw(6));
                let mut cluster = Cluster {
                    centre: [f64::from(x) + 0.5, f64::from(y) + 0.5, f64::from(z) + 0.5],
                    radius2: radius * radius,
                    value,
                    fire,
                    seed: draw(7),
                    souls: Souls::default(),
                };
                // Its souls among its own cells under its spot's surface.
                if let Some((soul, count)) = self.souls_of(biome, draw(8)) {
                    let plain = cluster;
                    cluster = cluster.with_souls(soul, count, |x, y, z| {
                        y < height && y >= 4 && plain.holds(ORE_FILL, x, y, z)
                    });
                }
                found.push(cluster);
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
                let depth = CAVE_ROOF + (draw(4) % (CAVE_DEPTH - CAVE_ROOF) as u64) as i32;
                let y = self.height(x, z) - depth;
                if y < CAVE_FLOOR {
                    continue;
                }
                let (value, fire) = self.ore_draw(biome, draw(5));
                let radius = 2.5 + 2.0 * unit(draw(6));
                let mut cluster = Cluster {
                    centre: [f64::from(x) + 0.5, f64::from(y) + 0.5, f64::from(z) + 0.5],
                    radius2: radius * radius,
                    value,
                    fire,
                    seed: draw(7),
                    souls: Souls::default(),
                };
                // Its souls among its own cells on a tunnel's wall, as the caves under its spot
                // run (a neighbour's column differs little).
                if let Some((soul, count)) = self.souls_of(biome, draw(8)) {
                    let plain = cluster;
                    let caves = self.profile_alone(x, z).caves;
                    let mut samples = Samples::new(&self.caves);
                    cluster = cluster.with_souls(soul, count, |x, y, z| {
                        let depth = caves.height - y;
                        if caves.radius <= 0.0
                            || !(caves.roof..CAVE_DEPTH).contains(&depth)
                            || !plain.holds(ORE_FILL, x, y, z)
                        {
                            return false;
                        }
                        let r = caves.radius * narrowing(depth);
                        let field = samples.value(x, y, z);
                        field >= r * r && field < r * r * CAVE_WALL * CAVE_WALL
                    });
                }
                found.push(cluster);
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
        if caves.radius <= 0.0 || !(caves.roof..CAVE_DEPTH).contains(&depth) {
            return None;
        }
        let value = ore_of(walls, ORE_FILL, x, y, z)?;
        let wall = caves.radius * narrowing(depth) * CAVE_WALL;
        (samples.value(x, y, z) < wall * wall).then_some(value)
    }

    /// The ore clusters on the ground whose cells may lie in the box from `low` to `high`, in
    /// lattice order: a spot in each lattice cell of [`SURFACE_ORE_STEP`] blocks holds one by its
    /// biome's chance ([`Biome::surface_ores`]), on land above the shore, away from the spawn's
    /// plateau and its ramp and from a cave's opening; its centre half a block to a block above the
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
                let mut cluster = Cluster {
                    centre: [
                        f64::from(x) + 0.5,
                        f64::from(height) + 0.5 + rise,
                        f64::from(z) + 0.5,
                    ],
                    radius2: radius * radius,
                    value,
                    fire,
                    seed: draw(7),
                    souls: Souls::default(),
                };
                // Its souls among its own cells, whole above its spot's surface, a share sunk
                // into it.
                if let Some((soul, count)) = self.souls_of(biome, draw(8)) {
                    let plain = cluster;
                    cluster = cluster.with_souls(soul, count, |x, y, z| {
                        let above = y - height;
                        if above > 0 {
                            above <= SURFACE_ORE_REACH && plain.holds(1.0, x, y, z)
                        } else {
                            -above <= SURFACE_ORE_REACH && plain.holds(ORE_FILL, x, y, z)
                        }
                    });
                }
                found.push(cluster);
            }
        }
        found
    }

    /// The ore of a surface cluster among `surface` above the column `(x, z)` of the profile
    /// `profile`, at `y` above its surface: in the air only, never on the sea or a cave's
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
        profile: &Profile,
        samples: &mut Samples<'_>,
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
        if Self::carved(samples, &profile.caves, x, y, z) {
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
    /// ([`AdventureGround::column`]), kept for the next reads of it.
    #[must_use]
    pub fn cell(&self, x: i32, y: i32, z: i32) -> Cell {
        if let Some(cell) = self.cells.get((x, y, z)) {
            return cell;
        }
        let cell = self.cell_anew(x, y, z);
        self.cells.put((x, y, z), cell);
        cell
    }

    /// [`AdventureGround::cell`], worked out.
    fn cell_anew(&self, x: i32, y: i32, z: i32) -> Cell {
        if let Some(cell) = self.lot_cell(x, y, z) {
            return cell;
        }
        if let Some(cell) = self.dungeon_cell(x, y, z) {
            if cell.kind == 0 && y <= self.height(x, z) {
                return CAVE_AIR;
            }
            return cell;
        }
        let mut samples = Samples::new(&self.caves);
        let mut heights = Heights::alone(self);
        let profile = self.profile_at(
            &self.sites(column_origin(x, z)),
            &mut heights,
            x,
            z,
            &mut samples,
        );
        if y <= profile.height {
            let clusters = self.clusters_near([x, z], [x, z]);
            let walls = self.walls_near([x, z], [x, z]);
            let surface = self.surface_clusters_near([x, z], [x, z]);
            return Self::under(&profile, &mut samples, &clusters, &walls, &surface, x, y, z);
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
                if self.cleared(x, z) {
                    return None;
                }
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
            .filter(|_| !self.cleared(x, z))
        {
            height = height.max(y);
        }
        let height = self
            .dungeons_covering(x, z, 0)
            .iter()
            .flat_map(|dungeon| {
                self.dungeon_cells(dungeon)
                    .column(x, z)
                    .iter()
                    .filter(|(_, cell)| cell.is_some_and(|cell| cell.kind != 0))
                    .map(|&(y, _)| y)
                    .collect::<Vec<_>>()
            })
            .fold(height, i32::max);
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
        let mut heights = Heights::alone(self);
        self.profile_at(
            &self.sites(column_origin(x, z)),
            &mut heights,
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
        let mut heights = Heights::new(self);
        heights.sites.insert((origin[0], origin[1]), sites.clone());
        for dx in 0..COLUMN_EDGE {
            for dz in 0..COLUMN_EDGE {
                profiles.push(self.profile_at(
                    &sites,
                    &mut heights,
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
                    let cell = Self::under(
                        profile,
                        &mut samples,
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
                if self.cleared(wx, wz) {
                    continue;
                }
                for y in profile.height + 1..=profile.height + SURFACE_ORE_REACH {
                    if !grown.contains_key(&(x, z, y))
                        && let Some(ore) = Self::ore_above(&surface, profile, wx, y, wz)
                    {
                        grown.insert((x, z, y), ore);
                    }
                }
            }
        }
        // The dungeons' cells over all of it, and the records they carry (no two dungeons meet).
        let mut built: PointMap<(usize, usize, i32), Cell> = PointMap::default();
        let mut carried = Vec::new();
        for dungeon in self.dungeons_by_column(origin).iter() {
            // Its pieces' box holds all its cells: one beside the column has none in it.
            let ([x0, z0], [x1, z1]) = dungeon.extent();
            if x1 < origin[0] || x0 > top[0] || z1 < origin[1] || z0 > top[1] {
                continue;
            }
            let cells = self.dungeon_cells(dungeon);
            for x in 0..edge {
                for z in 0..edge {
                    let (wx, wz) = (origin[0] + x as i32, origin[1] + z as i32);
                    for &(y, cell) in cells.column(wx, wz) {
                        let floor = profiles[x * edge + z].height;
                        let air = if y <= floor { CAVE_AIR } else { AIR_CELL };
                        built.entry((x, z, y)).or_insert(cell.unwrap_or(air));
                    }
                    let records = cells.records(wx, wz).iter();
                    carried.extend(records.map(|(y, body)| ((x, z, *y), body.clone())));
                }
            }
        }
        let in_lot = self.lot_of(origin[0], origin[1]).is_some();
        let mut column =
            ColumnData::generated(origin, &self.template, Some(&self.tint), |x, y, z| {
                let y = i32::try_from(y).unwrap_or(i32::MAX);
                let (wx, wz) = (origin[0] + x as i32, origin[1] + z as i32);
                if in_lot && let Some(base) = self.lot_cell(wx, y, wz) {
                    return base;
                }
                if let Some(cell) = built.get(&(x, z, y)) {
                    return *cell;
                }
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
        // A block entity on every plant a decoration, ore or dungeon left and on every dungeon cell
        // that carries one.
        let mut plants = Vec::new();
        for x in 0..edge {
            for z in 0..edge {
                let profile = &profiles[x * edge + z];
                let y = profile.height + 1;
                if profile.plant.is_none()
                    || y <= SEA_LEVEL
                    || grown.contains_key(&(x, z, y))
                    || built.contains_key(&(x, z, y))
                {
                    continue;
                }
                plants.push(((x, z, y), PLANT_BODY.to_vec()));
            }
        }
        column.set_block_entities(plants.into_iter().chain(carried))?;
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
    /// recipe version, and a digest of its decorations ([`Decorations::digest`]), its dungeons'
    /// kits and its lots' shares.
    #[must_use]
    pub fn profile(&self) -> String {
        let mut profile = format!(
            "adventure/{ADVENTURE_VERSION} tier={} seed={} recipe={} decor={:016x}",
            self.world.tier.get(),
            self.world.seed,
            self.world.recipe,
            self.decorations.digest()
        );
        if !self.dungeons.is_empty() {
            profile.push_str(&format!(" dungeons={:016x}", self.dungeons.digest()));
        }
        if let Some(lots) = self.lots.digest() {
            profile.push_str(&format!(" lots={lots:016x}"));
        }
        profile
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
