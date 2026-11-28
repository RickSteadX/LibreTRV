//! The ground of an adventure world (docs/worldgen.md section 6):
//! every map column generated, a pure function of the world of a tier ([`TierWorld`]) and the
//! position. The zone the client's own layout gives a block column ([`crate::zones`]) decides its
//! ground, so the map, which draws the same zones, and the ground agree at every block
//! (docs/research/w2-zone-layout-and-map.md section 8).
//!
//! The block column `(x, z)` takes the cell and zone of its centre, the cell whose warped outline
//! holds it as the client's own ([`ZoneLayout::warped_cell_at`]):
//! 1. Each zone's row (its official path's, else its biome's) has its own height field
//!    ([`BiomeGround`], [`Hills`], [`SubBiome`]), with its lakes, caverns and canopy.
//! 2. The height blends the fields of the cells near the column, reaching [`BLEND`] blocks into
//!    each side of a border, a sea's [`SHORE_BLEND`] into the land.
//! 3. Around the spawn the ground is flat within [`PLATEAU_RADIUS`], then ramps over
//!    [`PLATEAU_RAMP`].
//! 4. The cells follow the column's own zone: surface (or a patch), soil, stone, sand at a sea's
//!    shore, water to [`SEA_LEVEL`] where a flooding zone's field reaches or to a lake's top,
//!    the floor.
//! 5. Plants grow on the surface ([`Plant`], [`PLANT_BODY`]), and the harvest layers each zone
//!    lists lay its resource plants, wild plants and harvesting entities ([`harvest`]).
//! 6. Decorations stand on the ground on a [`DECOR_GRID`] grid ([`decorations`]).
//! 7. Under the surface lie caves and ore ([`underground`], [`ore`]): tunnels carved to air of
//!    light 0 in cave regions, under a roof that thins where the ground slopes, and nodes of the
//!    resource block by the ore layers each zone lists, mounds on the ground and on the caves'
//!    floors, some with a soul's or another ore's cells mixed in.
//! 8. With its lots ([`AdventureGround::with_lots`], [`lots`]), cornerstone lots.
//!
//! The biomes' grass, dirt and stone are the install's natural blocks (FACT); the sea level, water,
//! sand's depth and floor are the official worlds' (OBSERVED, three official
//! captures); the heights are ours, and a heightmap has no overhang, which the
//! official worlds have (OBSERVED, the two-level biome's upper level over its lower one). The
//! ground is the same on every run and machine, as the hub's (`crate::worldgen`): integer hashing
//! (splitmix64) and `f64` operations each exact under IEEE 754; a change bumps
//! [`ADVENTURE_VERSION`].

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::{Arc, Mutex, PoisonError};

use libretrv_content::kiwi::Cell;

use crate::columns::{
    AIR_CELL, COLUMN_EDGE, ColumnData, FNV_START, SOLID_LIGHT, ShellTemplate, column_origin, fnv,
};
use crate::error::WorldError;
use crate::worldgen::{TintField, mix, smoothstep, value_noise};
use crate::worlds::{Biome, BiomeGen, Realm, Recipe, TierWorld, ZoneRecipe};
use crate::zones::{Hex, NEIGHBOURHOOD, Placement, ZoneLayout};

pub mod decorations;
pub mod dungeons;
pub mod harvest;
pub mod lots;
pub mod ore;
pub mod shrines;
pub mod sky;
pub mod spaced;
pub mod underground;

pub use decorations::{Decoration, Decorations, Growth, PLANT_BODY, Plant};
pub use lots::{LOT_BASE, LOT_DEPTH};
pub use underground::ORE_KIND;
pub(crate) use underground::{CAVE_AIR, ore_cell, ore_name};

use harvest::{
    Grown, HarvestField, HarvestGround, HarvestLayer, HarvestObject, HarvestTable, Seat, Spot,
};
use ore::{NodeKind, NodeScale, OreField, OreGround, OreLayer, OreNode, OreTable, Place};
use underground::{
    CAVE_DEPTH, CAVE_FLOOR, CAVE_LINTEL, CAVE_MIN_HEIGHT, CAVE_MOUTH_DROP, CAVE_MOUTH_LEAST,
    CAVE_MOUTH_SPAN, CAVE_PILLAR_REACH, CAVE_REGION_EDGE, CAVE_REGION_LEVEL, CAVE_REGION_WAVE,
    CAVE_ROOF, CAVE_SHEET, CAVE_SIZE, CAVE_SLOPE, CAVE_SLOPE_SPAN, CaveField, narrowing,
};

/// The ground's version, in the terrain's profile id (`adventure/20`): a change to the algorithm
/// or to a biome's ground or growth bumps it, since stored edits sit on the ground it makes.
pub const ADVENTURE_VERSION: u32 = 20;

/// The side of the decorations' grid squares, in blocks (ours): one decoration at most each.
pub const DECOR_GRID: i32 = 24;

/// How far a decoration's spot keeps from its square's sides, in blocks (ours): two spots lie at
/// least twice that apart.
pub(crate) const DECOR_MARGIN: i32 = 4;

/// The highest water cell of the sea (OBSERVED: the top water cell of the official seas lies at
/// `y` 60 in S1's Novice world and in two worlds of another capture).
pub const SEA_LEVEL: i32 = 60;

/// How far from a zone's border the fields of its two sides blend, in blocks on each side, on
/// the line through the two cells' sites (ours).
pub const BLEND: f64 = 48.0;

/// How far a sea's field (a ground with a shore: the sea's, the Lost Isles') reaches into a land
/// zone's side of their border, in blocks; on the sea's side the land's reaches [`BLEND`]. Set so
/// that the land rises from the shore as the official land does beside the Lost Isles (OBSERVED,
/// the adventure worlds' capture: the highlands a median of 68 within 4 blocks of the isles, 77
/// within 8, 88 within 16 and their own 98 to 100 past that, where trvd's lie at 69, 73, 89 and
/// their own past 24; the low lands' water within 16 blocks of the isles, trvd's within 20).
pub const SHORE_BLEND: f64 = 24.0;

/// The radius of the flat ground around the spawn, in blocks (ours).
pub const PLATEAU_RADIUS: f64 = 12.0;

/// The blocks over which the plateau ramps to the blended height (ours).
pub const PLATEAU_RAMP: f64 = 24.0;

/// Octaves of a biome's noise: wavelengths λ, λ/2 and λ/4, weights 1, 1/2 and 1/4 (ours, the hub
/// ground's).
pub(crate) const OCTAVES: u32 = 3;

/// The lowest ground: four blocks above the floor's four layers (ours).
pub(crate) const MIN_GROUND: i32 = 8;

/// The highest ground (ours, the hub ground's, below the column's 256 so that the air above
/// shows).
pub(crate) const MAX_GROUND: i32 = 240;

/// The soil's mean depth: the first stone lies this many blocks below the surface, give or take
/// [`SOIL_SPREAD`] (ours; OBSERVED, the official land biomes' first stone lies a median 7 or 8
/// blocks below their surface, 4 or 5 at the tenth percentile and 10 or 11 at the ninetieth).
pub(crate) const SOIL_DEPTH: i32 = 7;

/// How far the soil's depth wanders from [`SOIL_DEPTH`], in blocks (ours).
pub(crate) const SOIL_SPREAD: f64 = 2.0;

/// The longest wavelength of the soil depth's noise, in blocks (ours).
const SOIL_WAVELENGTH: f64 = 48.0;

/// How sharply a sub-biome's ground meets its biome's: the noise steps over which the one turns
/// into the other (ours).
const SUB_EDGE: f64 = 0.08;

/// The blocks over which a biome's lakes fade out before its zone's border, and around the
/// spawn's plateau (ours): within this of the border none lies.
const LAKE_MARGIN: f64 = 24.0;

/// Over how much of its noise past the level a canopy thickens from its holes' edges (ours).
const CANOPY_EDGE: f64 = 0.12;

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
pub(crate) const FLOOR_TOP: Cell = solid(35, 0);

/// Sand, kind 20 value 1 (`natural/piratesand`, the install's only sand item, FACT): the sea's
/// floor and the shore.
pub const SAND: Cell = solid(20, 1);

/// The sand's depth (OBSERVED: 2 blocks of sand on a captured sea floor).
pub(crate) const SAND_DEPTH: i32 = 2;

/// Water's kind (FACT, the install's `gameplay/water`, type 19).
pub const WATER_KIND: u16 = 19;

/// Grass's kind (FACT, the install's `placeable/block/natural/` grass items, type 2).
const GRASS_KIND: u16 = 2;

/// The light of the top water cell (OBSERVED: 11 in 94 % of the official sea's top water cells).
pub const WATER_LIGHT: u16 = 11;

/// The light each water cell below the top loses (OBSERVED: 11, 7, 3 and then 0 down a captured
/// sea).
pub const WATER_FADE: u16 = 4;

/// The value of the water under the sea's top cell (FACT, the install's `gameplay/deepwater`, type
/// 19 value 16). The client swims slower in it than in the top cell's value 0: gravity -4 and a
/// fall of at most 5 blocks a second, against -29 and 10 (FACT, the exe's swim modes).
pub const DEEP_WATER: u32 = 16;

/// The water cell `depth` blocks below the sea's top: value 0 at the top and [`DEEP_WATER`] under
/// it, the light of [`WATER_LIGHT`] less [`WATER_FADE`] per block. OBSERVED, by depth under each
/// column's top water cell, in every world read: S1's conn 254, conns 710, 723 and 727 of
/// another capture and the Drowned World hold 16 in 1,418, 3,702, 2,172, 1,303,835 and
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

/// A cell of data/biomes.yaml, `[kind, value]` ([`solid`]).
fn yaml_cell<'de, D: serde::Deserializer<'de>>(cell: D) -> Result<Cell, D::Error> {
    let (kind, value) = serde::Deserialize::deserialize(cell)?;
    Ok(solid(kind, value))
}

/// A cell of data/biomes.yaml that a row may leave out ([`yaml_cell`]).
fn yaml_cell_or_none<'de, D: serde::Deserializer<'de>>(cell: D) -> Result<Option<Cell>, D::Error> {
    let cell: Option<(u16, u32)> = serde::Deserialize::deserialize(cell)?;
    Ok(cell.map(|(kind, value)| solid(kind, value)))
}

/// The ground of a biome: its height field and its cells. The cells are the install's natural
/// blocks of the biome (FACT, the `placeable/block/natural/` items, docs/worldgen.md section 2);
/// the heights are ours, near the official worlds' where a capture holds the biome
/// (docs/worldgen.md section 6). Each biome's is data/biomes.yaml's ([`BiomeGen::ground`]).
///
/// [`BiomeGen::ground`]: crate::worlds::BiomeGen::ground
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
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
    #[serde(deserialize_with = "yaml_cell")]
    pub surface: Cell,
    /// The cells under the surface down to the stone.
    #[serde(deserialize_with = "yaml_cell")]
    pub soil: Cell,
    /// The stone below them.
    #[serde(deserialize_with = "yaml_cell")]
    pub stone: Cell,
    /// Its sub-biome, if it has one.
    pub sub: Option<SubBiome>,
    /// Whether water fills its ground up to [`SEA_LEVEL`], and the ground of the zones beside it
    /// as far as its field reaches into theirs; without, its own ground lies dry below it, its
    /// surface its stone, as the official land's does away from the sea (docs/worldgen.md
    /// section 6).
    #[serde(default)]
    pub floods: bool,
    /// The sand of its shore and sea floor: ground at most a block above the sea, and under
    /// water, is this, two blocks deep. Without it, ground under water shows its soil, and
    /// the shore its surface. A ground with a shore is a sea's: its field reaches
    /// [`SHORE_BLEND`] into a land zone.
    #[serde(default, deserialize_with = "yaml_cell_or_none")]
    pub shore: Option<Cell>,
    /// Patches of other cells on its surface, the first that holds a column taking it.
    #[serde(default)]
    pub patches: Vec<Patch>,
    /// Its lakes, their water above the sea's.
    #[serde(default)]
    pub lakes: Option<Lakes>,
    /// Its caverns under a crust.
    #[serde(default)]
    pub caverns: Option<Caverns>,
    /// Its canopy, a sheet high over the ground.
    #[serde(default)]
    pub canopy: Option<Canopy>,
}

/// A patch of other cells on a biome's surface (exposed dirt or stone): where its noise passes
/// its level and the column steps at least `steep` blocks to a neighbour.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Patch {
    /// The cell it shows.
    #[serde(deserialize_with = "yaml_cell")]
    pub cell: Cell,
    /// The noise's level above which it lies, in -1 to 1; -1 or less for everywhere.
    #[serde(default = "everywhere")]
    pub level: f64,
    /// The longest wavelength of its noise, in blocks.
    #[serde(default = "patch_wave")]
    pub wave: f64,
    /// The least step to a neighbouring column it needs, in blocks; 0 for none.
    #[serde(default)]
    pub steep: i32,
}

fn everywhere() -> f64 {
    -1.0
}

fn patch_wave() -> f64 {
    32.0
}

/// A biome's lakes: where a noise of their own passes its level the ground sinks to a bed
/// `depth` blocks under `top` and water fills it to `top`; around them, over `banks` of the
/// noise, the ground eases to `rim` blocks over the water, rising where it lies lower so that
/// the water is held, sinking by `pull` of the way where it lies higher. They keep away from
/// their zone's borders and the spawn, so the zone holds them whole.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lakes {
    /// The water's top, `y`.
    pub top: i32,
    /// How far under the top the beds lie.
    pub depth: f64,
    /// The longest wavelength of their noise, in blocks.
    pub wavelength: f64,
    /// The noise's level above which a lake lies.
    pub level: f64,
    /// Over how much of the noise below the level the banks ease to the rim.
    pub banks: f64,
    /// Over how much of the noise above the level the bed sinks to its depth.
    pub edge: f64,
    /// How high over the water the banks' rim lies, in blocks.
    pub rim: f64,
    /// How much of the way higher ground sinks to the rim, 0 to 1: 0 keeps a gorge's walls.
    pub pull: f64,
}

/// A biome's caverns: where a noise of their own passes its level, a void opens `crust` blocks
/// under the surface, up to `height` blocks high where the noise runs highest, its floor and
/// ceiling closing towards its edge. They keep away from the shore, the spawn and the dungeons,
/// as the caves do.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Caverns {
    /// The crust over them, in blocks.
    pub crust: f64,
    /// Their greatest height, in blocks.
    pub height: f64,
    /// The longest wavelength of their noise, in blocks.
    pub wavelength: f64,
    /// The noise's level above which they open.
    pub level: f64,
    /// Over how much of the noise past the level they reach their height.
    pub rise: f64,
}

/// A biome's canopy: a sheet of `cell` from about `bottom` up `thickness` blocks, holed where
/// its noise falls below its level, and never within `clear` blocks of the ground under it.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Canopy {
    /// Its cell.
    #[serde(deserialize_with = "yaml_cell")]
    pub cell: Cell,
    /// Its underside's mean `y`.
    pub bottom: f64,
    /// Its mean thickness, in blocks.
    pub thickness: f64,
    /// How far its underside and its thickness wander, in blocks.
    pub relief: f64,
    /// The longest wavelength of its noises, in blocks.
    pub wavelength: f64,
    /// The noise's level below which it is holed.
    pub level: f64,
    /// The least air between the ground and its underside, in blocks.
    pub clear: i32,
}

/// A biome's hills (ours, shaped after the official worlds' surfaces, docs/worldgen.md section 6):
/// where a slow noise of their own passes its level they rise over the rolling ground, with ridges
/// along their crests, and they step in terraces of cliffs where a third noise runs high; where
/// the noise falls as far below the level's negative, dells sink as the hills rise, smoothly.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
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
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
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
    #[serde(deserialize_with = "yaml_cell")]
    pub surface: Cell,
    /// Its cells under the surface down to the stone, which its biome's is.
    #[serde(deserialize_with = "yaml_cell")]
    pub soil: Cell,
}

/// A blended height ([`AdventureGround::blended`]).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Blend {
    /// The height, before the plateau.
    height: f64,
    /// How far into its sub-biome the column's zone lies, 0 to 1.
    into: f64,
    /// What water it may hold.
    wet: Wet,
}

/// The water a block column's blend gives it ([`AdventureGround::water_of`]).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Wet {
    /// The top of the lake whose bed it lies in, if it does ([`Lakes`]).
    lake: Option<i32>,
    /// Whether a flooding zone's cell weighs in its blend ([`BiomeGround::floods`]): the sea's
    /// water fills its ground below the sea's level, on either side of the zone's border.
    sea: bool,
}

/// The water's top of a column that holds none: under the floor (ours).
pub const DRY: i32 = 0;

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
    plant: Option<(Cell, &'static Plant)>,
    /// The column's caves: their radius and roof.
    caves: CaveColumn,
    /// The lowest `y` of the opening a cave makes down from the surface, `height + 1` where none
    /// does: the cells from it up to the surface are carved and open to the sky.
    shaft: i32,
    /// Whether it lies within [`CLEAR_MARGIN`](dungeons::CLEAR_MARGIN) of a dungeon's pieces: its
    /// ground then holds its own cells only, no cave or ore at any depth.
    bare: bool,
    /// Its water's top ([`AdventureGround::water_top`]).
    water: i32,
    /// Its caverns' void, its lowest and highest `y` ([`Caverns`]).
    cavern: Option<(i32, i32)>,
    /// Its canopy, its lowest and highest `y` and its cell ([`Canopy`]).
    canopy: Option<(i32, i32, Cell)>,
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
                if y <= self.water {
                    water(self.water - y)
                } else if let Some((low, high, cell)) = self.canopy
                    && (low..=high).contains(&y)
                {
                    cell
                } else if y == self.height + 1
                    && let Some((plant, _)) = self.plant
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

/// A block column's caves: their radius in the fields' units (0 where none run), the surface's
/// height, whether caves may run there at all, and how thick their roof stays under the surface.
#[derive(Debug, Clone, Copy, PartialEq)]
struct CaveColumn {
    radius: f64,
    height: i32,
    allowed: bool,
    roof: i32,
}

/// A box's ore nodes by where their seeds stand.
#[derive(Default)]
struct Nodes {
    surface: Vec<Arc<OreNode>>,
    floors: Vec<Arc<OreNode>>,
}

impl Nodes {
    fn of(nodes: Vec<Arc<OreNode>>) -> Self {
        let mut sorted = Self::default();
        for node in nodes {
            match node.place {
                Place::Surface => sorted.surface.push(node),
                Place::Floor => sorted.floors.push(node),
            }
        }
        sorted
    }
}

/// The value of the first of `nodes` that holds the cell `(x, y, z)`.
fn ore_of(nodes: &[Arc<OreNode>], x: i32, y: i32, z: i32) -> Option<u32> {
    nodes.iter().find_map(|node| node.at(x, y, z))
}

/// A cell near a map column: its zone and its site.
#[derive(Debug, Clone, Copy)]
struct Site {
    zone: Option<usize>,
    at: [f64; 2],
}

/// The cells near a map column ([`AdventureGround::sites`]).
type Sites = [Site; NEIGHBOURHOOD];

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
    /// Per zone index, its row of data/biomes.yaml's `worldgen`: its path's or its biome's
    /// ([`crate::worlds::ZoneRecipe::row`]).
    rows: Vec<&'static BiomeGen>,
    /// Per zone index, a seed of its row's noise.
    seeds: Vec<u64>,
    /// The zone of every hex up to two past the farthest the recipe places; past them the
    /// layout's own answer, which needs no noise there.
    zones: PointMap<Hex, Option<usize>>,
    /// The noise's seed, from the world's.
    seed: u64,
    /// The spawn, x and z in blocks, and its hex.
    spawn: [f64; 2],
    spawn_hex: Hex,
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
    cells: Recent<(i32, i32, i32), Cell>,
    /// The profiles of the block columns read alone lately ([`AdventureGround::profile_alone`]).
    profiles: Recent<(i32, i32), Profile>,
    /// The decorations of the grid squares read lately ([`AdventureGround::placed_kept`]).
    placed: Recent<(i32, i32), Option<Placed>>,
    /// The blends of the block columns read lately ([`AdventureGround::natural_at`]).
    naturals: Naturals,
    /// For the Sky Realm, its ground ([`sky`]), which takes the place of the land's.
    sky: Option<Arc<sky::SkyGround>>,
    /// Its ore ([`ore`]).
    ore: OreField,
    /// Per zone index, the ore layers it lists ([`OreTable::of_zone`]).
    ore_layers: Vec<Vec<&'static OreLayer>>,
    /// Its harvest layers' plants ([`harvest`]).
    harvest: HarvestField,
    /// Per zone index, the harvest layers it lists ([`HarvestTable::of_zone`]).
    harvest_layers: Vec<Vec<&'static HarvestLayer>>,
    /// How far the farthest-reaching prop reaches from its origin, 0 without props.
    prop_reach: i32,
    /// The props of the squares read lately ([`AdventureGround::prop_square`]).
    prop_memo: PropMemo,
    /// The blueprint stamped over a dungeon whose quest ended
    /// ([`crate::dungeon_runs::end_marks`]).
    marker: Option<Arc<libretrv_content::blueprint::Blueprint>>,
    /// How far above a column's ground its ore stands at most, and how far under it the caves
    /// and the ore reach.
    ore_rise: i32,
    under_reach: i32,
    /// For the Sky Realm, its water ([`sky::water`]), if it pours.
    water: Option<Arc<sky::water::Water>>,
    /// Its starting zones' spawn shrines ([`shrines`]).
    shrines: Arc<shrines::Shrines>,
}

/// The caves of block columns and the lowest `y` of their openings, by column.
type CaveMemo = Mutex<PointMap<(i32, i32), (CaveColumn, i32)>>;

/// What was read lately, in two generations: once the newer holds `bound` entries it becomes
/// the older and the older is dropped, so at most twice `bound` stay. Shared by the threads that
/// read the ground; a clone starts empty.
struct Recent<K, V> {
    kept: Mutex<[PointMap<K, V>; 2]>,
    bound: usize,
}

impl<K: std::hash::Hash + Eq, V: Clone> Recent<K, V> {
    fn new(bound: usize) -> Self {
        Self {
            kept: Mutex::new([PointMap::default(), PointMap::default()]),
            bound,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, [PointMap<K, V>; 2]> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn get(&self, key: &K) -> Option<V> {
        let kept = self.lock();
        kept[0].get(key).or_else(|| kept[1].get(key)).cloned()
    }

    /// Forgets everything it keeps.
    fn clear(&self) {
        *self.lock() = [PointMap::default(), PointMap::default()];
    }

    fn put(&self, key: K, value: V) {
        let mut kept = self.lock();
        if kept[0].len() >= self.bound {
            kept[1] = std::mem::take(&mut kept[0]);
        }
        kept[0].insert(key, value);
    }
}

impl<K, V> Clone for Recent<K, V> {
    fn clone(&self) -> Self {
        Self {
            kept: Mutex::new([PointMap::default(), PointMap::default()]),
            bound: self.bound,
        }
    }
}

/// The cells [`AdventureGround::cell`] keeps a generation (ours): some thousands of block columns'
/// worth around the players and the mobs, about 1 MiB.
const CELL_MEMO: usize = 32_768;

/// The block columns whose profiles [`AdventureGround::profile_alone`] keeps a generation (ours):
/// the columns around the players and the mobs, whose cells they read one by one, about 0.7 MiB.
const PROFILE_MEMO: usize = 4_096;

/// The decoration grid squares whose decoration [`AdventureGround::placed_kept`] keeps a
/// generation (ours): some 1,500 by 1,500 blocks, about 0.2 MiB.
const DECOR_MEMO: usize = 4_096;

/// The map columns whose blends [`Naturals`] keeps a generation (ours): 2.5 KiB each, 1.3 MiB.
const NATURAL_MEMO: usize = 512;

/// The props of the squares read lately, by prop row and square ([`AdventureGround::prop_square`]).
type PropMemo = Recent<(usize, i32, i32), Arc<[Placed]>>;

/// The squares [`PropMemo`] keeps a generation (ours).
const PROP_MEMO: usize = 4_096;

/// What the blend gives a block column before the floors ([`AdventureGround::natural_at`]): its
/// zone, its height with the plateau, the water its blend gives it and whether its zone's
/// sub-biome takes its ground.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Natural {
    zone: Option<usize>,
    height: i32,
    wet: Wet,
    sub: bool,
}

/// A [`Natural`] in 8 bytes, as [`Naturals`] keeps it; height 0 (under [`MIN_GROUND`]) where none
/// is kept yet.
#[derive(Clone, Copy, Default)]
struct Packed {
    height: i16,
    lake: i16,
    zone: u16,
    sea: bool,
    sub: bool,
}

impl Packed {
    const NO_ZONE: u16 = u16::MAX;
    const NO_LAKE: i16 = i16::MIN;

    /// `natural` packed, where each of its numbers fits.
    fn of(natural: Natural) -> Option<Self> {
        let zone = match natural.zone {
            Some(zone) => u16::try_from(zone)
                .ok()
                .filter(|&zone| zone != Self::NO_ZONE)?,
            None => Self::NO_ZONE,
        };
        let lake = match natural.wet.lake {
            Some(top) => i16::try_from(top)
                .ok()
                .filter(|&top| top != Self::NO_LAKE)?,
            None => Self::NO_LAKE,
        };
        let height = i16::try_from(natural.height).ok().filter(|&h| h > 0)?;
        Some(Self {
            height,
            lake,
            zone,
            sea: natural.wet.sea,
            sub: natural.sub,
        })
    }

    fn natural(self) -> Option<Natural> {
        (self.height > 0).then(|| Natural {
            zone: (self.zone != Self::NO_ZONE).then_some(usize::from(self.zone)),
            height: i32::from(self.height),
            wet: Wet {
                lake: (self.lake != Self::NO_LAKE).then_some(i32::from(self.lake)),
                sea: self.sea,
            },
            sub: self.sub,
        })
    }
}

/// A map column's 16 × 16 blends, by `x * 16 + z` within it, and the cells near it.
struct NaturalTile {
    blends: [Packed; (COLUMN_EDGE * COLUMN_EDGE) as usize],
    sites: Option<Sites>,
}

/// The blends of the block columns read lately, by map column: the movement reads, the
/// decorations' placing and the columns made share them.
#[derive(Clone)]
struct Naturals(Recent<(i32, i32), Arc<Mutex<NaturalTile>>>);

impl Naturals {
    fn new() -> Self {
        Self(Recent::new(NATURAL_MEMO))
    }

    /// The map column of the block column `(x, z)` and its index within it.
    fn spot(x: i32, z: i32) -> ((i32, i32), usize) {
        let [ox, oz] = column_origin(x, z);
        // Within the column: 0 to 255.
        ((ox, oz), ((x - ox) * COLUMN_EDGE + (z - oz)) as usize)
    }

    fn get(&self, x: i32, z: i32) -> Option<Natural> {
        let (origin, index) = Self::spot(x, z);
        let tile = self.0.get(&origin)?;
        let packed = tile.lock().unwrap_or_else(PoisonError::into_inner).blends[index];
        packed.natural()
    }

    fn put(&self, x: i32, z: i32, natural: Natural) {
        let Some(packed) = Packed::of(natural) else {
            return;
        };
        let (origin, index) = Self::spot(x, z);
        self.tile(origin)
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .blends[index] = packed;
    }

    /// The cells near the map column at `origin`, `sites` working them out the first time.
    fn sites(&self, origin: [i32; 2], sites: impl FnOnce() -> Sites) -> Sites {
        let tile = self.tile((origin[0], origin[1]));
        let mut tile = tile.lock().unwrap_or_else(PoisonError::into_inner);
        *tile.sites.get_or_insert_with(sites)
    }

    fn tile(&self, origin: (i32, i32)) -> Arc<Mutex<NaturalTile>> {
        self.0.get(&origin).unwrap_or_else(|| {
            let tile = Arc::new(Mutex::new(NaturalTile {
                blends: [Packed::default(); 256],
                sites: None,
            }));
            self.0.put(origin, Arc::clone(&tile));
            tile
        })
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
    sites: PointMap<(i32, i32), Sites>,
    /// The heights and the water their blends give them.
    at: PointMap<(i32, i32), (i32, Wet)>,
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
    fn sites(&mut self, origin: [i32; 2]) -> &Sites {
        let ground = self.ground;
        self.sites
            .entry((origin[0], origin[1]))
            .or_insert_with(|| ground.naturals.sites(origin, || ground.sites(origin)))
    }

    /// The ground's height at the block column `(x, z)` ([`AdventureGround::height`]).
    fn get(&mut self, x: i32, z: i32) -> i32 {
        self.both(x, z).0
    }

    /// The ground's height at the block column `(x, z)` and the water its blend gives it.
    fn both(&mut self, x: i32, z: i32) -> (i32, Wet) {
        if let Some(&both) = self.at.get(&(x, z)) {
            return both;
        }
        let natural = self.natural(x, z);
        let both = (self.ground.padded(x, z, natural.height), natural.wet);
        self.at.insert((x, z), both);
        both
    }

    /// What the blend gives the block column `(x, z)` ([`AdventureGround::natural_at`]).
    fn natural(&mut self, x: i32, z: i32) -> Natural {
        let ground = self.ground;
        match ground.naturals.get(x, z) {
            Some(natural) => natural,
            None => ground.natural_of(self.sites(column_origin(x, z)), x, z),
        }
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

    /// Its cells in the world's block column `(x, z)`, by `y`, rising, each turned with it
    /// ([`decorations::turned_cell`]).
    fn column(&self, x: i32, z: i32) -> impl Iterator<Item = (i32, Cell)> + '_ {
        let (lx, lz) = self.local(x, z);
        let base = self.origin[1];
        self.decoration
            .column(lx, lz)
            .iter()
            .map(move |&(dy, cell)| (base + dy, decorations::turned_cell(cell, self.turns)))
    }

    /// The block entity body its cell at the world's `(x, y, z)` carries, if it carries one.
    fn body(&self, x: i32, y: i32, z: i32) -> Option<&[u8]> {
        let (lx, lz) = self.local(x, z);
        self.decoration.body([lx, y - self.origin[1], lz])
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
            .field("zones", &self.rows.len())
            .field("plateau", &self.plateau)
            .finish_non_exhaustive()
    }
}

/// A row's own salt, so that two biomes' or paths' noises differ: FNV-1a of its name.
fn salt_of(name: &str) -> u64 {
    let mut digest = FNV_START;
    fnv(&mut digest, name.as_bytes());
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
        let rows: Vec<&'static BiomeGen> = recipe.zones.iter().map(ZoneRecipe::row).collect();
        let (ore_layers, harvest_layers) = Self::layers_of(&recipe);
        let seeds = recipe
            .zones
            .iter()
            .map(|zone| mix(seed ^ salt_of(zone.row_name())))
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
        let mut zones = PointMap::default();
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
        let spawn_hex = recipe.spawn_hex(world.seed);
        let [sx, sz] = recipe.spawn(world.seed);
        let spawn = [f64::from(sx), f64::from(sz)];
        let mut ground = Self {
            world,
            recipe,
            layout,
            rows,
            seeds,
            zones,
            seed,
            spawn,
            spawn_hex,
            plateau: 0,
            template,
            tint: TintField::flat(),
            decorations: Arc::new(Decorations::none()),
            caves: CaveField::new(seed),
            reach: 0,
            rise: 0,
            read_alone: Arc::default(),
            cells: Recent::new(CELL_MEMO),
            profiles: Recent::new(PROFILE_MEMO),
            placed: Recent::new(DECOR_MEMO),
            naturals: Naturals::new(),
            dungeons: Arc::default(),
            lots: Arc::default(),
            sky: None,
            ore: OreField::new(seed, NodeScale::OFFICIAL),
            ore_layers,
            harvest: HarvestField::new(seed),
            harvest_layers,
            prop_reach: 0,
            prop_memo: PropMemo::new(PROP_MEMO),
            marker: None,
            ore_rise: 0,
            under_reach: CAVE_DEPTH,
            water: None,
            shrines: Arc::default(),
        };
        ground.ore_reaches();
        // Whole numbers within the column's height: the conversion is exact.
        let spawn_column = ground.spawn_column();
        if ground.recipe.realm == Realm::Sky {
            // The stand-in arrival until the archive's is given ([`AdventureGround::with_arrival`]).
            let land = sky::land::Land::new(&ground.recipe, ground.layout.clone(), seed);
            let row = &Biome::RadiantIslands.row().ground;
            let ore = OreField::new(seed, NodeScale::OFFICIAL);
            let island = sky::SkyGround::new(land, ore, row.surface, row.stone, spawn_column);
            ground.plateau = island.spawn_floor();
            ground.sky = Some(Arc::new(island));
            return Ok(ground);
        }
        let base = ground
            .zone_at(spawn_column[0], spawn_column[1])
            .map_or(f64::from(SEA_LEVEL + 2), |zone| {
                ground.rows[zone].ground.base
            });
        ground.plateau = (base.round() as i32).clamp(SEA_LEVEL + 2, MAX_GROUND);
        Ok(ground)
    }

    /// The Sky Realm's ground with its arrival island stamped from `kit`, the dungeon archive's
    /// [`sky::ARRIVAL_BLUEPRINT`] read as a one-piece kit, its cells from `source`
    /// ([`sky::SkyGround::with_arrival`]); an adventure world's ground as it is.
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidContent`] when the kit's cells cannot be read.
    pub fn with_arrival(
        mut self,
        kit: Arc<libretrv_content::dungeon::Kit>,
        source: &dyn crate::dungeons::PieceSource,
    ) -> Result<Self, WorldError> {
        if let Some(sky) = &self.sky {
            let island = sky::SkyGround::clone(sky).with_arrival(kit, source)?;
            self.plateau = island.spawn_floor();
            self.sky = Some(Arc::new(island));
            self.forget();
        }
        Ok(self)
    }

    /// The ground with `marker` stamped over each dungeon whose quest ends
    /// ([`crate::dungeon_runs::end_marks`]; the Sky Realm's `poi/red_x`). It is no part of the
    /// generated ground: the stamp is an edit of the running world.
    #[must_use]
    pub fn with_quest_marker(self, marker: Arc<libretrv_content::blueprint::Blueprint>) -> Self {
        Self {
            marker: Some(marker),
            ..self
        }
    }

    /// The blueprint stamped over a dungeon whose quest ended, if it has one.
    #[must_use]
    pub fn quest_marker(&self) -> Option<&libretrv_content::blueprint::Blueprint> {
        self.marker.as_deref()
    }

    /// The ground with its ore nodes at `scale` against the official size (module docs, step 7;
    /// [`NodeScale`]).
    #[must_use]
    pub fn with_ore_scale(mut self, scale: NodeScale) -> Self {
        self.ore = self.ore.rescaled(scale);
        if let Some(sky) = &self.sky {
            self.sky = Some(Arc::new(sky::SkyGround::clone(sky).with_ore_scale(scale)));
        }
        self.ore_reaches();
        self.forget();
        self
    }

    /// Its ore nodes' scale.
    #[must_use]
    pub fn ore_scale(&self) -> NodeScale {
        self.ore.scale()
    }

    /// Works out how far above its ground a column's ore stands at most, and how far under it
    /// the caves and the ore reach, from its zones' layers at its scale.
    fn ore_reaches(&mut self) {
        let kinds = || (self.ore_layers.iter().flatten()).flat_map(|layer| layer.kinds.iter());
        let surface = || kinds().filter(|kind| kind.place == Place::Surface);
        let floors = || kinds().filter(|kind| kind.place == Place::Floor);
        // Cells above the ground stand on more of it, within the band's layers.
        let rise = self.ore.rise(surface()) + self.ore.sink(surface()) + 1;
        let under = CAVE_DEPTH + self.ore.sink(floors()) + 1;
        (self.ore_rise, self.under_reach) = (rise, under);
    }

    /// Lets go of what it keeps of what it read, a resting world's (`crate::Instance::shed`): the
    /// cells, profiles, decorations, blends, caves and props read lately and the dungeons' cells,
    /// each made again the same when read again.
    pub(crate) fn shed(&self) {
        self.cells.clear();
        self.profiles.clear();
        self.placed.clear();
        self.naturals.0.clear();
        self.prop_memo.clear();
        *self.memo() = PointMap::default();
        self.shed_dungeon_cells();
    }

    /// Forgets the cells and the ore read so far, once what the ground is made of changed.
    fn forget(&mut self) {
        self.cells = self.cells.clone();
        self.profiles = self.profiles.clone();
        self.placed = self.placed.clone();
        self.naturals = self.naturals.clone();
        self.ore = self.ore.clone();
        self.prop_memo = self.prop_memo.clone();
        self.read_alone = Arc::default();
    }

    /// How far above a column's ground its ore stands at most.
    #[must_use]
    pub fn ore_rise(&self) -> i32 {
        self.ore_rise
    }

    /// The Sky Realm's ground, for a Sky Realm.
    #[must_use]
    pub fn sky(&self) -> Option<&Arc<sky::SkyGround>> {
        self.sky.as_ref()
    }

    /// The ground with `decorations` standing on it (module docs, step 6): those its biomes'
    /// growth names; a name `decorations` lacks does not grow.
    #[must_use]
    pub fn with_decorations(mut self, decorations: Arc<Decorations>) -> Self {
        let grown = self
            .recipe
            .zones
            .iter()
            .flat_map(|zone| zone.row().growth.kinds.iter())
            .filter_map(|(name, _)| decorations.get(name));
        let (mut reach, mut rise) = (0, 0);
        for decoration in grown {
            reach = reach.max(decoration.reach());
            rise = rise.max(decoration.top());
        }
        let props = (HarvestTable::builtin().props().iter())
            .flat_map(|row| decorations.props(&row.family).iter());
        let mut prop_reach = 0;
        for prop in props {
            prop_reach = prop_reach.max(prop.reach().max(1));
            rise = rise.max(prop.top());
        }
        self.reach = reach;
        self.rise = rise;
        self.prop_reach = prop_reach;
        if let Some(sky) = &self.sky {
            let grown =
                sky::SkyGround::clone(sky).with_decorations(Arc::clone(&decorations), reach);
            self.sky = Some(Arc::new(grown));
        }
        self.decorations = decorations;
        self.forget();
        self
    }

    /// The decorations it draws from.
    #[must_use]
    pub fn decorations(&self) -> &Arc<Decorations> {
        &self.decorations
    }

    /// [`AdventureGround::placed`], kept for the next reads.
    fn placed_kept(&self, gx: i32, gz: i32) -> Option<Placed> {
        if let Some(placed) = self.placed.get(&(gx, gz)) {
            return placed;
        }
        let placed = self.placed(gx, gz);
        self.placed.put((gx, gz), placed.clone());
        placed
    }

    /// The decoration of the grid square `(gx, gz)`, if one stands there (module docs, step 6).
    fn placed(&self, gx: i32, gz: i32) -> Option<Placed> {
        let square = mix(self.seed ^ mix(0xDEC0 ^ mix((gx as u64) ^ mix(gz as u64))));
        let draw = |salt: u64| mix(square ^ salt);
        let span = (DECOR_GRID - 2 * DECOR_MARGIN) as u64;
        // Within the square: the conversions are exact.
        let x = gx * DECOR_GRID + DECOR_MARGIN + (draw(1) % span) as i32;
        let z = gz * DECOR_GRID + DECOR_MARGIN + (draw(2) % span) as i32;
        let zone = self.zone_at(x, z)?;
        let growth = &self.rows[zone].growth;
        let kinds: Vec<(&Arc<Decoration>, u32)> = growth
            .kinds
            .iter()
            .filter_map(|(name, weight)| Some((self.decorations.get(name)?, *weight)))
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
        // Two bits: the conversion is exact.
        let turns = (draw(5) & 3) as u8;
        self.stand(x, z, chosen, turns)
    }

    /// The decoration `chosen` standing on the block column `(x, z)` turned `turns` quarter turns,
    /// if it may stand there: on dry ground no cave opens, clear of dungeons, the spawn's plateau
    /// and the lots, its base on the ground and its footprint in the column's zone cell.
    fn stand(&self, x: i32, z: i32, chosen: &Arc<Decoration>, turns: u8) -> Option<Placed> {
        let height = self.height(x, z);
        if height <= self.water_top(x, z) + 1 || self.open(x, z) {
            return None;
        }
        let reach = chosen.reach();
        if self.meets_dungeon([x - reach, z - reach], [x + reach, z + reach]) {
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
        // Its footprint's corners and edges' middles in the cell: a warped border bends over
        // some tens of blocks, so the whole footprint is in the cell, and so inside the zone.
        let ([x0, z0], [x1, z1]) = placed.bounds();
        let (xm, zm) = ((x0 + x1) / 2, (z0 + z1) / 2);
        let cell_of =
            |cx: i32, cz: i32| self.layout.warped_cell_at(cx as f32 + 0.5, cz as f32 + 0.5);
        let cell = cell_of(x, z);
        let inside = [
            (x0, z0),
            (x0, z1),
            (x1, z0),
            (x1, z1),
            (xm, z0),
            (xm, z1),
            (x0, zm),
            (x1, zm),
        ]
        .into_iter()
        .all(|(cx, cz)| cell_of(cx, cz) == cell);
        inside.then_some(placed)
    }

    /// The decorations whose footprints may reach the box from `low` to `high` (block columns,
    /// both inclusive), in grid order.
    fn placed_near(&self, low: [i32; 2], high: [i32; 2]) -> Vec<Placed> {
        let mut found = self.props_near(low, high);
        if self.decorations.is_empty() {
            return found;
        }
        // A square's spot lies DECOR_MARGIN to DECOR_GRID - 1 - DECOR_MARGIN into it and a
        // footprint within `reach` of its spot, so only these squares' may reach the box.
        let reach = self.reach;
        let first = |v: i32| v.saturating_sub(reach).saturating_add(DECOR_MARGIN);
        let last = |v: i32| v.saturating_add(reach).saturating_sub(DECOR_MARGIN);
        let square = |v: i32| v.div_euclid(DECOR_GRID);
        for gx in square(first(low[0]))..=square(last(high[0])) {
            for gz in square(first(low[1]))..=square(last(high[1])) {
                let Some(placed) = self.placed_kept(gx, gz) else {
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

    /// The props (data/harvest.yaml `props`, [`Decorations::props`]) whose footprints may reach
    /// the box from `low` to `high` (block columns, both inclusive).
    fn props_near(&self, low: [i32; 2], high: [i32; 2]) -> Vec<Placed> {
        if self.prop_reach == 0 || self.sky.is_some() {
            return Vec::new();
        }
        let reach = self.prop_reach;
        let square = spaced::Spaced::square_of;
        let mut found = Vec::new();
        for (at, row) in HarvestTable::builtin().props().iter().enumerate() {
            for gx in square(low[0].saturating_sub(reach))..=square(high[0].saturating_add(reach)) {
                for gz in
                    square(low[1].saturating_sub(reach))..=square(high[1].saturating_add(reach))
                {
                    for placed in self.prop_square(at, row, gx, gz).iter() {
                        let ([x0, z0], [x1, z1]) = placed.bounds();
                        if x1 >= low[0] && x0 <= high[0] && z1 >= low[1] && z0 <= high[1] {
                            found.push(placed.clone());
                        }
                    }
                }
            }
        }
        found
    }

    /// The props of the row `row` (the `at`th) standing from the square `(gx, gz)` of the spaced
    /// sampler: a candidate stands one of its family's props, drawn, in a zone of a path it names
    /// where [`AdventureGround::stand`] takes it.
    fn prop_square(&self, at: usize, row: &harvest::PropRow, gx: i32, gz: i32) -> Arc<[Placed]> {
        if let Some(found) = self.prop_memo.get(&(at, gx, gz)) {
            return found;
        }
        let props = self.decorations.props(&row.family);
        let salt = mix(self.seed ^ salt_of(&row.family) ^ 0x9209_5000);
        let spaced = spaced::Spaced::new(salt, row.density / 10_000.0, row.spacing);
        let placed: Arc<[Placed]> = (spaced.kept(gx, gz).into_iter())
            .filter_map(|c| {
                let [x, z] = c.at;
                let zone = self.zone_at(x, z)?;
                let path = &self.recipe.zones[zone].official?.path;
                let last = path.rsplit('/').next()?;
                if props.is_empty() || !row.paths.iter().any(|named| named == last) {
                    return None;
                }
                // A few props: the conversions are exact.
                let chosen = &props[(mix(c.seed ^ 0x9C) % props.len() as u64) as usize];
                self.stand(x, z, chosen, (mix(c.seed ^ 0x7E) & 3) as u8)
            })
            .collect();
        self.prop_memo.put((at, gx, gz), Arc::clone(&placed));
        placed
    }

    /// The decorations whose footprints reach the box from `low` to `high` (block columns, both
    /// inclusive), in grid order.
    #[must_use]
    pub fn decorations_in(&self, low: [i32; 2], high: [i32; 2]) -> Vec<PlacedDecoration> {
        if let Some(sky) = &self.sky {
            return sky.decorations_in(low, high);
        }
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

    /// The zone of the block column `(x, z)`: its centre's, as the client lays it out, its
    /// borders warped ([`ZoneLayout::warped_cell_at`]).
    #[must_use]
    pub fn zone_at(&self, x: i32, z: i32) -> Option<usize> {
        match self.naturals.get(x, z) {
            Some(natural) => natural.zone,
            None => self.zone_anew(x, z),
        }
    }

    /// [`AdventureGround::zone_at`], worked out.
    fn zone_anew(&self, x: i32, z: i32) -> Option<usize> {
        let hex = self.layout.warped_cell_at(x as f32 + 0.5, z as f32 + 0.5);
        self.zone_of(hex)
    }

    /// The cells near the map column at `origin`: the hex its centre rounds to and the hexes of
    /// two rings around it, each with its zone and its site.
    fn sites(&self, origin: [i32; 2]) -> Sites {
        let half = COLUMN_EDGE / 2;
        let (cx, cz) = (
            origin[0].saturating_add(half),
            origin[1].saturating_add(half),
        );
        let home = Hex::at(cx as f32, cz as f32, self.layout.hex_size());
        home.within_two().map(|hex| {
            let [sx, sz] = self.layout.site(hex);
            Site {
                zone: self.zone_of(hex),
                at: [f64::from(sx), f64::from(sz)],
            }
        })
    }

    /// The cells of `sites` with their sites' distances from the block column `(x, z)`'s centre.
    fn near(sites: &Sites, x: i32, z: i32) -> [Near; NEIGHBOURHOOD] {
        let (px, pz) = (f64::from(x) + 0.5, f64::from(z) + 0.5);
        sites.map(|site| {
            let (dx, dz) = (px - site.at[0], pz - site.at[1]);
            Near {
                zone: site.zone,
                distance: (dx * dx + dz * dz).sqrt(),
            }
        })
    }

    /// The height field of the zone `zone` at `(x, z)`, before the blend, with how far into the
    /// sub-biome the column lies (0 to 1); `inner` ([`inner`]) fades a sub-biome in over
    /// [`SUB_RIM`] so the blend holds no step.
    fn field(&self, zone: Option<usize>, x: i32, z: i32, inner: f64) -> (f64, f64) {
        let Some(zone) = zone else {
            return (f64::from(self.plateau), 0.0);
        };
        let ground = &self.rows[zone].ground;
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

    /// The blended height at `(x, z)` (module docs, step 2), with its zone's lakes but before the
    /// plateau, how far into its sub-biome the zone `zone` lies there, and its water's top.
    fn blended(&self, sites: &Sites, x: i32, z: i32, zone: Option<usize>) -> Blend {
        let near = Self::near(sites, x, z);
        // Each zone's field once: its cells share it, as they share its `inner`.
        let mut fields = [(None, (0.0, 0.0)); NEIGHBOURHOOD + 1];
        let mut known = 0;
        let mut field_of = |zone: Option<usize>| {
            if let Some(&(_, field)) = fields[..known].iter().find(|(of, _)| *of == zone) {
                return field;
            }
            let field = self.field(zone, x, z, inner(&near, zone));
            fields[known] = (zone, field);
            known += 1;
            field
        };
        let mut nearest = (f64::INFINITY, None);
        for cell in &near {
            if cell.distance < nearest.0 {
                nearest = (cell.distance, cell.zone);
            }
        }
        let shore =
            |zone: Option<usize>| zone.is_none_or(|zone| self.rows[zone].ground.shore.is_some());
        let on_land = !shore(nearest.1);
        let (mut sum, mut weights, mut sea) = (0.0, 0.0, false);
        for cell in &near {
            // Twice the distance to the border with the nearest cell, on the line through the
            // two sites: the weight runs on as the nearest cell changes, and is 1 on the border
            // whatever its reach.
            let behind = cell.distance - nearest.0;
            let reach = if on_land && shore(cell.zone) {
                SHORE_BLEND
            } else {
                BLEND
            };
            if behind >= 2.0 * reach {
                continue;
            }
            let weight = smoothstep(1.0 - behind / (2.0 * reach));
            let field = field_of(cell.zone).0;
            sum += weight * field;
            weights += weight;
            sea |= cell.zone.is_none_or(|zone| self.rows[zone].ground.floods);
        }
        let into = field_of(zone).1;
        let own = nearest.1;
        let (height, lake) = self.with_lakes(own, x, z, sum / weights, inner(&near, own));
        Blend {
            height,
            into,
            wet: Wet { lake, sea },
        }
    }

    /// The blended height `height` at `(x, z)` with the lakes of the zone `zone`, the nearest
    /// cell's, `inner` ([`inner`]) inside it ([`Lakes`]): eased to their banks and sunk to their
    /// beds; and the lake's top where it lies in a bed. They fade out over [`LAKE_MARGIN`] before
    /// the zone's border and around the spawn's plateau, so each lies whole on its zone's ground,
    /// held by its banks.
    fn with_lakes(
        &self,
        zone: Option<usize>,
        x: i32,
        z: i32,
        height: f64,
        inner: f64,
    ) -> (f64, Option<i32>) {
        let lakes = zone.and_then(|zone| Some((self.rows[zone].ground.lakes?, self.seeds[zone])));
        let Some((lakes, seed)) = lakes else {
            return (height, None);
        };
        // Half the gap on the line through the two sites: the distance to the border.
        let border = smoothstep((inner / 2.0 - LAKE_MARGIN) / LAKE_MARGIN);
        let (dx, dz) = (
            f64::from(x) + 0.5 - self.spawn[0],
            f64::from(z) + 0.5 - self.spawn[1],
        );
        let clear = PLATEAU_RADIUS + PLATEAU_RAMP + LAKE_MARGIN;
        let spawn = smoothstep(((dx * dx + dz * dz).sqrt() - clear) / LAKE_MARGIN);
        let noise =
            fractal(mix(seed ^ 0x1A4E), x, z, lakes.wavelength) - 2.0 * (1.0 - border * spawn);
        let bank = smoothstep((noise - (lakes.level - lakes.banks)) / lakes.banks);
        if bank <= 0.0 {
            return (height, None);
        }
        let top = f64::from(lakes.top);
        let rim = top + lakes.rim;
        let pull = if height < rim { 1.0 } else { lakes.pull };
        let eased = height + bank * pull * (rim - height);
        let bed = smoothstep((noise - lakes.level) / lakes.edge);
        let sunk = eased + bed * (top - lakes.depth - eased);
        (sunk, (bed > 0.0).then_some(lakes.top))
    }

    /// The water's top of a column of the zone `zone` whose blend gives it `wet`: a lake's where
    /// it lies in a lake's bed, else the sea's where the zone floods ([`BiomeGround::floods`]) or a
    /// flooding zone weighs in the blend, else [`DRY`]. Off the zones' layout, the sea's. OBSERVED,
    /// the adventure worlds' capture: across the Lost Isles' borders the land's ground holds water
    /// as often as the isles' beside it, and water stands against no dry ground there.
    fn water_of(&self, zone: Option<usize>, wet: Wet) -> i32 {
        let floods = zone.is_none_or(|zone| self.rows[zone].ground.floods);
        wet.lake
            .unwrap_or(if floods || wet.sea { SEA_LEVEL } else { DRY })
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
        if let Some(sky) = &self.sky {
            return self.sky_made(sky, x, z).top_solid();
        }
        self.padded(x, z, self.natural_at(x, z).height)
    }

    /// The top of the water over the block column `(x, z)`: a lake's ([`Lakes`]), the sea's,
    /// [`SEA_LEVEL`], where its zone floods or a flooding zone's field reaches, else [`DRY`]; the
    /// column holds water where its ground lies under it.
    #[must_use]
    pub fn water_top(&self, x: i32, z: i32) -> i32 {
        if self.sky.is_some() {
            return SEA_LEVEL;
        }
        self.natural(x, z).1
    }

    /// The ground's height at the block column `(x, z)` before the dungeons' floors, and its
    /// water's top.
    fn natural(&self, x: i32, z: i32) -> (i32, i32) {
        let natural = self.natural_at(x, z);
        (natural.height, self.water_of(natural.zone, natural.wet))
    }

    /// What the blend gives the block column `(x, z)` ([`Natural`]), kept for the next reads.
    fn natural_at(&self, x: i32, z: i32) -> Natural {
        if let Some(natural) = self.naturals.get(x, z) {
            return natural;
        }
        let origin = column_origin(x, z);
        let sites = self.naturals.sites(origin, || self.sites(origin));
        self.natural_of(&sites, x, z)
    }

    /// [`AdventureGround::natural_at`] worked out, `sites` the cells near its map column, and
    /// kept.
    fn natural_of(&self, sites: &Sites, x: i32, z: i32) -> Natural {
        let zone = self.zone_anew(x, z);
        let blend = self.blended(sites, x, z, zone);
        let natural = Natural {
            zone,
            height: self.with_plateau(x, z, blend.height),
            wet: blend.wet,
            sub: blend.into >= 0.5,
        };
        self.naturals.put(x, z, natural);
        natural
    }

    /// The ground's height at the block column `(x, z)` before the dungeons' floors.
    fn unpadded_height(&self, x: i32, z: i32) -> i32 {
        if let Some(natural) = self.naturals.get(x, z) {
            return natural.height;
        }
        // The blend's height is the same whatever its zone: a height alone needs none.
        let origin = column_origin(x, z);
        let sites = self.naturals.sites(origin, || self.sites(origin));
        self.with_plateau(x, z, self.blended(&sites, x, z, None).height)
    }

    /// Whether the block column `(x, z)`'s natural ground lies on the shore or under water.
    fn wet(&self, x: i32, z: i32) -> bool {
        let (height, water) = self.natural(x, z);
        height <= water + 1
    }

    /// The block column's profile: its height and cells, and its caves' opening to the sky.
    /// `heights` are the heights read so far.
    fn profile_at(
        &self,
        heights: &mut Heights<'_>,
        x: i32,
        z: i32,
        samples: &mut Samples<'_>,
    ) -> Profile {
        let natural = heights.natural(x, z);
        let (zone, height) = (natural.zone, self.padded(x, z, natural.height));
        heights.at.insert((x, z), (height, natural.wet));
        let water = self.water_of(zone, natural.wet);
        let ground = &zone
            .map_or(Biome::Peaceful.row(), |zone| self.rows[zone])
            .ground;
        let (mut surface, mut soil) = (ground.surface, ground.soil);
        let sub = ground.sub.filter(|_| natural.sub);
        if let Some(sub) = sub {
            (surface, soil) = (sub.surface, sub.soil);
        }
        let soil_noise = fractal(mix(self.seed ^ 0x501), x, z, SOIL_WAVELENGTH);
        // A few blocks either way: the conversion is exact.
        let mut stone_at = SOIL_DEPTH + (SOIL_SPREAD * soil_noise).round() as i32;
        let mut shore = false;
        if let Some(sand) = ground.shore
            && height <= SEA_LEVEL + 1
            && (height >= SEA_LEVEL || height < water)
        {
            (surface, soil, stone_at, shore) = (sand, sand, SAND_DEPTH, true);
        } else if height < water {
            // A bed under the water shows the soil.
            surface = soil;
        } else if height < SEA_LEVEL {
            // Dry ground below the sea's level shows its stone (OBSERVED, docs/worldgen.md section
            // 6).
            (surface, soil) = (ground.stone, ground.stone);
        } else if sub.is_none()
            && let Some(zone) = zone
            && let Some(cell) = self.patch_at(zone, heights, x, z, height)
        {
            surface = cell;
        }
        let floor = mix(self.seed ^ mix((x as u64) ^ mix(z as u64)));
        let (caves, mut shaft) = self.caves_of(heights, samples, x, z);
        let bare = self.near_dungeon(x, z);
        let cleared = bare || self.lot_of(x, z).is_some();
        if cleared {
            // No cave opens a dungeon's ground.
            shaft = height + 1;
        }
        let plant = if shaft <= height || cleared || shore || height < water.max(SEA_LEVEL) {
            None
        } else {
            self.small_plant_at(x, z, zone, height)
        };
        let cavern = (zone.zip(ground.caverns))
            .filter(|_| !cleared)
            .and_then(|(zone, caverns)| self.cavern_at(zone, &caverns, x, z, height, water));
        let canopy = (zone.zip(ground.canopy))
            .and_then(|(zone, canopy)| self.canopy_at(zone, &canopy, x, z, height.max(water)));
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
            bare,
            water,
            cavern,
            canopy,
        }
    }

    /// The cell of the first of its zone's patches ([`Patch`]) that holds the block column `(x,
    /// z)` of the zone `zone`, its surface at `height`, if one does.
    fn patch_at(
        &self,
        zone: usize,
        heights: &mut Heights<'_>,
        x: i32,
        z: i32,
        height: i32,
    ) -> Option<Cell> {
        let patches = &self.rows[zone].ground.patches;
        let mut steep = None;
        for (index, patch) in patches.iter().enumerate() {
            if patch.steep > 0 {
                let step = match steep {
                    Some(step) => step,
                    None => {
                        let mut most = 0;
                        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                            most = i32::max(most, (heights.get(x + dx, z + dz) - height).abs());
                        }
                        *steep.insert(most)
                    }
                };
                if step < patch.steep {
                    continue;
                }
            }
            if patch.level > -1.0 {
                let salt = 0x9A7C_0000 ^ index as u64;
                let noise = fractal(mix(self.seeds[zone] ^ salt), x, z, patch.wave);
                if noise <= patch.level {
                    continue;
                }
            }
            return Some(patch.cell);
        }
        None
    }

    /// The void of the caverns ([`Caverns`]) of the zone `zone` under the block column `(x, z)`,
    /// its surface at `height` and its water's top at `water`: its lowest and highest `y`, where
    /// they open there and caves may run ([`AdventureGround::caves_allowed`]).
    fn cavern_at(
        &self,
        zone: usize,
        caverns: &Caverns,
        x: i32,
        z: i32,
        height: i32,
        water: i32,
    ) -> Option<(i32, i32)> {
        if !self.caves_allowed(x, z, height, water) {
            return None;
        }
        let noise = fractal(mix(self.seeds[zone] ^ 0xCA4E), x, z, caverns.wavelength);
        let open = smoothstep((noise - caverns.level) / caverns.rise);
        if open <= 0.0 {
            return None;
        }
        let middle = f64::from(height) - caverns.crust - caverns.height / 2.0;
        let half = caverns.height * open / 2.0;
        // Within the column's height: the conversions are exact.
        let (low, high) = (
            (middle - half).round() as i32,
            (middle + half).round() as i32,
        );
        let low = low.max(CAVE_FLOOR);
        (high > low).then_some((low, high))
    }

    /// The canopy ([`Canopy`]) of the zone `zone` over the block column `(x, z)`, its ground or
    /// water's top at `floor`: its lowest and highest `y` and its cell, where it is not holed.
    fn canopy_at(
        &self,
        zone: usize,
        canopy: &Canopy,
        x: i32,
        z: i32,
        floor: i32,
    ) -> Option<(i32, i32, Cell)> {
        let seed = self.seeds[zone];
        let holes = fractal(mix(seed ^ 0xCA40), x, z, canopy.wavelength);
        if holes <= canopy.level {
            return None;
        }
        // It thins to its holes' edges.
        let edge = smoothstep((holes - canopy.level) / CANOPY_EDGE);
        let bottom =
            canopy.bottom + canopy.relief * fractal(mix(seed ^ 0xCA41), x, z, canopy.wavelength);
        let thickness = edge
            * (canopy.thickness
                + canopy.relief * fractal(mix(seed ^ 0xCA42), x, z, canopy.wavelength / 2.0));
        // Within the column's height: the conversions are exact.
        let low = (bottom.round() as i32).max(floor + canopy.clear);
        let high = ((bottom + thickness).round() as i32 - 1).min(255);
        (high >= low).then_some((low, high, canopy.cell))
    }

    /// The caves of the block column `(x, z)` and the lowest `y` of their opening to the sky,
    /// its height + 1 where they do not open it (module docs, step 7).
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
    /// is judged, and how deep they open its surface, 0 where they do not. None runs within
    /// [`CLEAR_MARGIN`](dungeons::CLEAR_MARGIN) of a dungeon's pieces, so the columns beside see
    /// none there either.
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
        let (height, wet) = heights.both(x, z);
        let zone = self.zone_at(x, z);
        let water = self.water_of(zone, wet);
        let mut caves = CaveColumn {
            radius: 0.0,
            height,
            allowed: false,
            roof: CAVE_ROOF,
        };
        if let Some(radius) = zone.map(|zone| self.rows[zone].caves)
            && radius > 0.0
            && self.caves_allowed(x, z, height, water)
            && !self.near_dungeon(x, z)
        {
            caves.allowed = true;
            caves.radius = self.cave_radius(radius, x, z, height, water);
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

    /// Whether the opening the caves would make in the block column `(x, z)` is a mouth's (module
    /// docs, step 7): with the openings it joins, at most [`CAVE_MOUTH_SPAN`], it leads both out to
    /// the ground and in to a covered cave.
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

    /// Whether caves may run under the block column `(x, z)`, whose surface lies at `height` and
    /// its water's top at `water`: away from the spawn's plateau and its ramp, and above the
    /// shore.
    fn caves_allowed(&self, x: i32, z: i32, height: i32, water: i32) -> bool {
        let (dx, dz) = (
            f64::from(x) + 0.5 - self.spawn[0],
            f64::from(z) + 0.5 - self.spawn[1],
        );
        let clear = PLATEAU_RADIUS + PLATEAU_RAMP + 16.0;
        height > water + 3 && dx * dx + dz * dz > clear * clear
    }

    /// How much of a cave region the block column `(x, z)` lies in, 0 to 1 (module docs, step 7):
    /// a quarter of the land, its edge fading.
    fn cave_region(&self, x: i32, z: i32) -> f64 {
        let noise = fractal(mix(self.seed ^ 0xCA7E_A2EA), x, z, CAVE_REGION_WAVE);
        smoothstep((noise - CAVE_REGION_LEVEL) / CAVE_REGION_EDGE)
    }

    /// The radius of the caves under the block column `(x, z)` at `height` under the water's top
    /// `water`, its zone's row's `radius` ([`BiomeGen::caves`]): that times [`CAVE_SIZE`] in a
    /// cave region, fading below [`CAVE_MIN_HEIGHT`]; 0 where caves may not run.
    fn cave_radius(&self, radius: f64, x: i32, z: i32, height: i32, water: i32) -> f64 {
        if radius <= 0.0 || !self.caves_allowed(x, z, height, water) {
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

    /// The ore nodes whose cells may lie in the box from `low` to `high` (block columns, both
    /// inclusive), by where their seeds stand (module docs, step 7).
    fn ore_nodes(&self, low: [i32; 2], high: [i32; 2]) -> Nodes {
        Nodes::of(self.ore.nodes_near(self, low, high))
    }

    /// The ore nodes whose cells may lie in the box from `low` to `high` (block columns, both
    /// inclusive).
    #[must_use]
    pub fn ore_nodes_near(&self, low: [i32; 2], high: [i32; 2]) -> Vec<Arc<OreNode>> {
        match &self.sky {
            Some(sky) => sky.ore_nodes_near(low, high),
            None => self.ore.nodes_near(self, low, high),
        }
    }

    /// The `y` of a floor node's seed under the block column `(x, z)`: one of its covered floors,
    /// a cell of ground under a cave's or a cavern's covered air within `kind`'s heights, `draw`
    /// choosing among them; none near a dungeon or a lot, or where no cave runs.
    fn floor_seat(&self, kind: &NodeKind, draw: u64, x: i32, z: i32) -> Option<i32> {
        let profile = self.profile_alone(x, z);
        let caveless = profile.caves.radius <= 0.0 && profile.cavern.is_none();
        if profile.bare || caveless || self.cleared(x, z) {
            return None;
        }
        let mut samples = Samples::new(&self.caves);
        let fits = |y: i32| {
            kind.heights
                .is_none_or(|[low, high]| (low..high).contains(&y))
        };
        // The covered cells lie under the surface and under a mouth's opening.
        let top = profile.height.min(profile.shaft - 1);
        let mut above = Self::covered(&mut samples, &profile, x, top, z);
        let mut floors = Vec::new();
        for y in (CAVE_FLOOR.max(profile.height - CAVE_DEPTH)..top).rev() {
            let covered = Self::covered(&mut samples, &profile, x, y, z);
            if above && !covered && fits(y) {
                floors.push(y);
            }
            above = covered;
        }
        // A few dozen floors at most: the conversions are exact.
        (!floors.is_empty()).then(|| floors[(draw % floors.len() as u64) as usize])
    }

    /// Whether the cell `(x, y, z)` under the surface of the column `profile` is covered air: a
    /// cave's or a cavern's.
    fn covered(samples: &mut Samples<'_>, profile: &Profile, x: i32, y: i32, z: i32) -> bool {
        profile
            .cavern
            .is_some_and(|(low, high)| (low..=high).contains(&y))
            || Self::carved(samples, &profile.caves, x, y, z)
    }

    /// The ore of the floor nodes `floors` in the covered cell `(x, y, z)` of the column
    /// `profile`: a node's cell standing on the ground or on more of its node's cells, so that
    /// none floats.
    fn floor_ore(
        floors: &[Arc<OreNode>],
        profile: &Profile,
        samples: &mut Samples<'_>,
        x: i32,
        y: i32,
        z: i32,
    ) -> Option<Cell> {
        let node = floors.iter().find(|node| node.at(x, y, z).is_some())?;
        let mut below = y - 1;
        while Self::covered(samples, profile, x, below, z) {
            if below <= 4 || node.at(x, below, z).is_none() {
                return None;
            }
            below -= 1;
        }
        node.at(x, y, z).map(ore_cell)
    }

    /// The ore of the surface nodes `surface` above the column `(x, z)` of the profile
    /// `profile`, at `y` above its surface: in the air only, never on the sea or a cave's
    /// opening, and where its node does not hang, only on the ground or on more ore, so that no
    /// cell floats.
    fn ore_above(
        &self,
        surface: &[Arc<OreNode>],
        profile: &Profile,
        x: i32,
        y: i32,
        z: i32,
    ) -> Option<Cell> {
        let height = profile.height;
        if y <= height.max(profile.water) || y > height + self.ore_rise || profile.shaft <= height {
            return None;
        }
        let node = surface.iter().find(|node| node.at(x, y, z).is_some())?;
        let held = |at: i32| surface.iter().any(|node| node.at(x, at, z).is_some());
        if !node.hang && !(height + 1..y).all(held) {
            return None;
        }
        node.at(x, y, z).map(ore_cell)
    }

    /// The cell at `(x, y, z)` under or at the surface of the column `profile`: the cave's air,
    /// the ore or the ground's cell.
    fn under(
        &self,
        profile: &Profile,
        samples: &mut Samples<'_>,
        nodes: &Nodes,
        x: i32,
        y: i32,
        z: i32,
    ) -> Cell {
        let cell = profile.cell(y);
        if y > profile.height || profile.height - y > self.under_reach {
            return cell;
        }
        if y >= profile.shaft {
            return AIR_CELL;
        }
        if profile.bare {
            return cell;
        }
        if Self::covered(samples, profile, x, y, z) {
            return Self::floor_ore(&nodes.floors, profile, samples, x, y, z).unwrap_or(CAVE_AIR);
        }
        if y < 4 {
            return cell;
        }
        // A surface node sinks into the ground, its surface cell included; a floor node into its
        // floor, never above its seed's layer.
        let floor = || {
            (nodes.floors.iter()).find_map(|node| node.at(x, y, z).filter(|_| y <= node.seed[1]))
        };
        let ore = ore_of(&nodes.surface, x, y, z).or_else(floor);
        if let Some(value) = ore {
            return ore_cell(value);
        }
        // Grass under a surface node's ore shows its soil (OBSERVED: dirt under 76 % of the
        // official nodes' lowest cells, grass under 6 %).
        let covered = y == profile.height
            && cell.kind == GRASS_KIND
            && !self.cleared(x, z)
            && self
                .ore_above(&nodes.surface, profile, x, y + 1, z)
                .is_some();
        if covered { profile.soil } else { cell }
    }

    /// The plant above the block column `(x, z)` of the zone `zone`, whose surface lies at
    /// `height` out of the water and off the shore (module docs, step 5).
    fn small_plant_at(
        &self,
        x: i32,
        z: i32,
        zone: Option<usize>,
        height: i32,
    ) -> Option<(Cell, &'static Plant)> {
        if height + 1 >= 256 {
            return None;
        }
        let plants = &self.rows[zone?].plants;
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
        decorations::plant_of(
            plants,
            mix(self.seed ^ mix(0x9_1A47 ^ mix((x as u64) ^ mix(z as u64)))),
        )
    }

    /// The cell at the world position `(x, y, z)`, `y` 0 to 255, as the column there holds it
    /// ([`AdventureGround::column`]), kept for the next reads of it.
    #[must_use]
    pub fn cell(&self, x: i32, y: i32, z: i32) -> Cell {
        if let Some(cell) = self.cells.get(&(x, y, z)) {
            return cell;
        }
        let cell = self.cell_anew(x, y, z);
        self.cells.put((x, y, z), cell);
        cell
    }

    /// [`AdventureGround::cell`], worked out.
    fn cell_anew(&self, x: i32, y: i32, z: i32) -> Cell {
        if let Some(sky) = &self.sky {
            return self.sky_made(sky, x, z).cell(y);
        }
        if let Some(cell) = self.lot_cell(x, y, z) {
            return cell;
        }
        if let Some(cell) = self.dungeon_cell(x, y, z) {
            if cell.kind == 0 && y <= self.height(x, z) {
                return CAVE_AIR;
            }
            return cell;
        }
        let profile = self.profile_alone(x, z);
        if y <= profile.height {
            let mut samples = Samples::new(&self.caves);
            let nodes = self.ore_nodes([x, z], [x, z]);
            let cell = self.under(&profile, &mut samples, &nodes, x, y, z);
            if cell == CAVE_AIR
                && let Some(plant) = self.harvest_cell(x, y, z, true)
            {
                return plant;
            }
            return cell;
        }
        let cell = profile.cell(y);
        let reach = (1 + self.rise).max(self.ore_rise);
        if y <= profile.height.max(profile.water) {
            return cell;
        }
        let plant = || self.harvest_cell(x, y, z, false).unwrap_or(cell);
        if y > profile.height + reach {
            return plant();
        }
        // A decoration's cell first, then a surface node's ore, then a harvest layer's plant.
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
                let nodes = self.ore_nodes([x, z], [x, z]);
                self.ore_above(&nodes.surface, &profile, x, y, z)
            })
            .unwrap_or_else(plant)
    }

    /// The cell of the harvest layers' plant at `(x, y, z)`, in a cave's covered air when `cave`,
    /// if one stands there.
    fn harvest_cell(&self, x: i32, y: i32, z: i32, cave: bool) -> Option<Cell> {
        if self.sky.is_some() {
            return None;
        }
        let grown = self.harvest.grown_in(self, [x, z], [x, z]);
        let plant = grown.iter().find(|g| g.at == [x, y, z] && g.cave == cave)?;
        plant.cell()
    }

    /// The harvest layers' plants ([`harvest`]) in the box from `low` to `high` (block columns,
    /// both inclusive), whatever covers them.
    #[must_use]
    pub fn harvest_in(&self, low: [i32; 2], high: [i32; 2]) -> Vec<Grown> {
        if self.sky.is_some() {
            return Vec::new();
        }
        self.harvest.grown_in(self, low, high)
    }

    /// The objects the harvest layers show in the map column at `origin` (a wild plant's
    /// interactive, a harvesting entity), each where its cell holds it: a wild plant where the
    /// ground's cell is its own, an entity where no dungeon or lot cell stands.
    #[must_use]
    pub fn harvest_objects(&self, origin: [i32; 2]) -> Vec<HarvestObject> {
        let top = [origin[0] + COLUMN_EDGE - 1, origin[1] + COLUMN_EDGE - 1];
        let grown = self.harvest_in(origin, top);
        grown
            .iter()
            .filter_map(|plant| {
                let [x, y, z] = plant.at;
                let stands = match plant.cell() {
                    Some(cell) => self.cell(x, y, z) == cell,
                    None => {
                        self.dungeon_cell(x, y, z).is_none() && self.lot_cell(x, y, z).is_none()
                    }
                };
                stands.then(|| plant.object()).flatten()
            })
            .collect()
    }

    /// The plant the ground's cell at `(x, y, z)` is, by its prefab, where the cell is a
    /// generated plant's: a harvest layer's or a prop's (a giant sunflower's bulb). Its break or
    /// harvest gives that plant's loot.
    #[must_use]
    pub fn plant_at(&self, x: i32, y: i32, z: i32) -> Option<String> {
        if self.sky.is_some() || !(0..256).contains(&y) {
            return None;
        }
        let cell = self.cell(x, y, z);
        let grown = self.harvest.grown_in(self, [x, z], [x, z]);
        if let Some(plant) = grown
            .iter()
            .find(|g| g.at == [x, y, z] && g.cell() == Some(cell))
        {
            return Some(plant.plant.path.clone());
        }
        let placed = self.placed_near([x, z], [x, z]);
        let shown = placed.iter().find_map(|placed| {
            placed.column(x, z).find(|&(at, _)| at == y)?;
            Some(placed)
        })?;
        decorations::body_prefab(shown.body(x, y, z)?).map(str::to_owned)
    }

    /// Whether the cell at `(x, y, z)` holds a block: the ground's and the decorations' do, the
    /// water, the air and the air currents do not.
    #[must_use]
    pub fn solid(&self, x: i32, y: i32, z: i32) -> bool {
        if !(0..256).contains(&y) {
            return false;
        }
        let cell = self.cell(x, y, z);
        cell.kind != 0 && cell.kind != WATER_KIND && cell.kind != sky::AIR_CURRENT
    }

    /// The highest `y` holding a block at the block column `(x, z)`: the ground's surface, or a
    /// decoration's cell above it.
    #[must_use]
    pub fn top_solid(&self, x: i32, z: i32) -> i32 {
        if let Some(sky) = &self.sky {
            return self.sky_made(sky, x, z).top_solid();
        }
        let profile = self.profile_alone(x, z);
        // A cave open to the sky: the ground's top lies under its shaft.
        let mut height = profile.shaft - 1;
        let floor = profile.height.max(profile.water);
        let surface = self.ore_nodes([x, z], [x, z]).surface;
        // A surface node's ore over the ground (in a shaft, the cave's air wins).
        if let Some(y) = (profile.height + 1..=profile.height + self.ore_rise)
            .rev()
            .find(|&y| self.ore_above(&surface, &profile, x, y, z).is_some())
            .filter(|_| !self.cleared(x, z))
        {
            height = height.max(y);
        }
        // A dungeon's cells over the ground: where it holds the ground's top as air (a room
        // under its floor), the top lies under that air.
        let (mut solid, mut air) = (Vec::new(), BTreeSet::new());
        let (shrine, _) = self.shrine_column(x, z);
        let dungeons = self.dungeons_covering(x, z, 0);
        let cells = dungeons.iter().map(|dungeon| self.dungeon_cells(dungeon));
        let cells: Vec<_> = cells.collect();
        let columns = cells.iter().map(|cells| cells.column(x, z));
        for &(y, cell) in std::iter::once(&shrine[..]).chain(columns).flatten() {
            if cell.is_some_and(|cell| cell.kind != 0 && cell.kind != sky::AIR_CURRENT) {
                solid.push(y);
            } else {
                air.insert(y);
            }
        }
        while air.contains(&height) {
            height -= 1;
        }
        let mut height = solid.into_iter().fold(height, i32::max);
        if let Some((_, high, _)) = profile.canopy {
            height = height.max(high);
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
        if let Some(sky) = &self.sky {
            let made = self.sky_made(sky, x, z);
            return made.cell(made.top_solid());
        }
        self.profile_alone(x, z).surface
    }

    /// The highest `y` of the canopy over the block column `(x, z)` ([`Canopy`]), where one covers
    /// it: never in the Sky Realm.
    #[must_use]
    pub fn canopy_top(&self, x: i32, z: i32) -> Option<i32> {
        if self.sky.is_some() {
            return None;
        }
        self.profile_alone(x, z).canopy.map(|(_, high, _)| high)
    }

    /// Whether a cave opens the surface of the block column `(x, z)`: never in the Sky Realm.
    #[must_use]
    pub fn open(&self, x: i32, z: i32) -> bool {
        if self.sky.is_some() {
            return false;
        }
        let profile = self.profile_alone(x, z);
        profile.shaft <= profile.height
    }

    /// The profile of the block column `(x, z)` read alone, kept for the next reads.
    fn profile_alone(&self, x: i32, z: i32) -> Profile {
        if let Some(profile) = self.profiles.get(&(x, z)) {
            return profile;
        }
        let mut samples = Samples::new(&self.caves);
        let mut heights = Heights::alone(self);
        let profile = self.profile_at(&mut heights, x, z, &mut samples);
        self.profiles.put((x, z), profile);
        profile
    }

    /// The column at `origin` (a multiple of 16 on both axes): its 16 × 16 profiles, then
    /// [`ColumnData::generated`] with the template's fixed parts and the flat tint.
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidContent`] when `origin` is not a multiple of 16, or the template has
    /// no fixed part of the sort a chunk needs.
    pub fn column(&self, origin: [i32; 2]) -> Result<ColumnData, WorldError> {
        if let Some(sky) = &self.sky {
            let made = |x, z| self.sky_made(sky, x, z);
            return sky::column_of(origin, &self.template, &self.tint, made);
        }
        let mut profiles = Vec::with_capacity((COLUMN_EDGE * COLUMN_EDGE) as usize);
        let sites = self.naturals.sites(origin, || self.sites(origin));
        let mut samples = Samples::new(&self.caves);
        let top = [origin[0] + COLUMN_EDGE - 1, origin[1] + COLUMN_EDGE - 1];
        let mut heights = Heights::new(self);
        heights.sites.insert((origin[0], origin[1]), sites);
        for dx in 0..COLUMN_EDGE {
            for dz in 0..COLUMN_EDGE {
                profiles.push(self.profile_at(
                    &mut heights,
                    origin[0].saturating_add(dx),
                    origin[1].saturating_add(dz),
                    &mut samples,
                ));
            }
        }
        let edge = COLUMN_EDGE as usize;
        // The caves' air and the ore under each surface.
        let nodes = self.ore_nodes(origin, top);
        let mut below: PointMap<(usize, usize, i32), Cell> = PointMap::default();
        for x in 0..edge {
            for z in 0..edge {
                let profile = &profiles[x * edge + z];
                let (wx, wz) = (origin[0] + x as i32, origin[1] + z as i32);
                let lowest = (profile.height - self.under_reach).max(4);
                for y in lowest..=profile.height {
                    let cell = self.under(profile, &mut samples, &nodes, wx, y, wz);
                    if cell != profile.cell(y) {
                        below.insert((x, z, y), cell);
                    }
                }
            }
        }
        // The decorations' cells in the column's air, the first one's where two meet.
        let mut grown: PointMap<(usize, usize, i32), Cell> = PointMap::default();
        let mut harvested = Vec::new();
        for placed in self.placed_near(origin, top) {
            for dx in 0..COLUMN_EDGE {
                for dz in 0..COLUMN_EDGE {
                    let profile = &profiles[(dx * COLUMN_EDGE + dz) as usize];
                    let floor = profile.height.max(profile.water);
                    let (x, z) = (origin[0] + dx, origin[1] + dz);
                    for (y, cell) in placed.column(x, z) {
                        let key = (dx as usize, dz as usize, y);
                        if y > floor && y < 256 && !grown.contains_key(&key) {
                            grown.insert(key, cell);
                            // A prop's plant carries its body (a giant sunflower's bulbs).
                            if let Some(body) = placed.body(x, y, z) {
                                harvested.push((key, body.to_vec()));
                            }
                        }
                    }
                }
            }
        }
        // The surface nodes' ore in the air the decorations left.
        for x in 0..edge {
            for z in 0..edge {
                let profile = &profiles[x * edge + z];
                let (wx, wz) = (origin[0] + x as i32, origin[1] + z as i32);
                if self.cleared(wx, wz) {
                    continue;
                }
                for y in profile.height + 1..=profile.height + self.ore_rise {
                    if !grown.contains_key(&(x, z, y))
                        && let Some(ore) = self.ore_above(&nodes.surface, profile, wx, y, wz)
                    {
                        grown.insert((x, z, y), ore);
                    }
                }
            }
        }
        // The harvest layers' plants in the air the decorations and the ore left, or a cave's.
        for plant in self.harvest.grown_in(self, origin, top) {
            let (Some(cell), Some(body)) = (plant.cell(), plant.body()) else {
                continue;
            };
            // Within the column: the conversions are exact.
            let (x, z) = (
                (plant.at[0] - origin[0]) as usize,
                (plant.at[2] - origin[1]) as usize,
            );
            let profile = &profiles[x * edge + z];
            let key = (x, z, plant.at[1]);
            if plant.cave && below.get(&key) == Some(&CAVE_AIR) {
                below.insert(key, cell);
            } else if !plant.cave
                && plant.at[1] > profile.height.max(profile.water)
                && !grown.contains_key(&key)
            {
                grown.insert(key, cell);
            } else {
                continue;
            }
            harvested.push((key, body));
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
        // The spawn shrines' cells over everything, as a dungeon's (none meets a dungeon).
        if self.has_shrines() {
            for x in 0..edge {
                for z in 0..edge {
                    let (wx, wz) = (origin[0] + x as i32, origin[1] + z as i32);
                    let (cells, records) = self.shrine_column(wx, wz);
                    let floor = profiles[x * edge + z].height;
                    for (y, cell) in cells {
                        let air = if y <= floor { CAVE_AIR } else { AIR_CELL };
                        built.insert((x, z, y), cell.unwrap_or(air));
                    }
                    carried.extend(records.into_iter().map(|(y, body)| ((x, z, y), body)));
                }
            }
        }
        let in_lot = self.lot_of(origin[0], origin[1]).is_some();
        // The highest cell that may hold a block: a profile's water, plant or canopy, or a cell
        // put over it. A lot's base lies under its floor, the surface.
        let mut highest = 0;
        for profile in &profiles {
            highest = highest.max(profile.height.max(profile.water) + 1);
            highest = highest.max(profile.canopy.map_or(0, |(_, high, _)| high));
        }
        for &(_, _, y) in (grown.keys()).chain(built.keys()).chain(below.keys()) {
            highest = highest.max(y);
        }
        let mut column = ColumnData::generated_below(
            origin,
            &self.template,
            Some(&self.tint),
            highest,
            |x, y, z| {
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
                } else if profile.height - y <= self.under_reach {
                    below.get(&(x, z, y))
                } else {
                    None
                };
                held.copied().unwrap_or_else(|| profile.cell(y))
            },
        )?;
        // A block entity on every plant a decoration, ore or dungeon left and on every dungeon cell
        // that carries one.
        let mut plants = Vec::new();
        for x in 0..edge {
            for z in 0..edge {
                let profile = &profiles[x * edge + z];
                let y = profile.height + 1;
                let Some((_, plant)) = profile.plant else {
                    continue;
                };
                if y <= profile.water
                    || grown.contains_key(&(x, z, y))
                    || built.contains_key(&(x, z, y))
                {
                    continue;
                }
                plants.push(((x, z, y), plant.body()));
            }
        }
        let harvested = harvested
            .into_iter()
            .filter(|(key, _)| !built.contains_key(key));
        column.set_block_entities(plants.into_iter().chain(harvested).chain(carried))?;
        Ok(column)
    }

    /// The Sky Realm's block column `(x, z)`: [`AdventureGround::sky_dry`]'s with its water
    /// ([`sky::water`]).
    fn sky_made(&self, sky: &sky::SkyGround, x: i32, z: i32) -> sky::Made {
        self.sky_wet(sky, x, z)
    }

    /// The Sky Realm's block column `(x, z)` before its water: its sky ground's
    /// ([`sky::SkyGround`]), with the cells and block entities of its lairs in the air over it
    /// ([`dungeons`]), which take the place of whatever they meet, and its air currents lifted
    /// anew over them.
    fn sky_dry(&self, sky: &sky::SkyGround, x: i32, z: i32) -> sky::Made {
        let made = sky.made(x, z);
        let lairs = self.dungeons_covering(x, z, 0);
        lairs.iter().fold(made, |made, lair| {
            let cells = self.dungeon_cells(lair);
            made.built(cells.column(x, z), cells.records(x, z))
        })
    }

    /// The hex players arrive in ([`Recipe::spawn_hex`]).
    #[must_use]
    pub fn spawn_hex(&self) -> Hex {
        self.spawn_hex
    }

    /// The ground with the live events `live` in force in its recipe ([`Recipe::with_events`]):
    /// its zones' layers and keys.
    #[must_use]
    pub fn with_events(mut self, live: &[String]) -> Self {
        self.recipe = self.recipe.with_events(live);
        (self.ore_layers, self.harvest_layers) = Self::layers_of(&self.recipe);
        self.harvest = self.harvest.clone();
        self.ore_reaches();
        self.forget();
        self
    }

    /// Per zone index of `recipe`, the ore layers and the harvest layers it lists.
    #[allow(clippy::type_complexity)]
    fn layers_of(
        recipe: &Recipe,
    ) -> (Vec<Vec<&'static OreLayer>>, Vec<Vec<&'static HarvestLayer>>) {
        let ore = (recipe.zones.iter()).map(|zone| OreTable::builtin().of_zone(zone));
        let harvest = (recipe.zones.iter()).map(|zone| HarvestTable::builtin().of_zone(zone));
        (ore.collect(), harvest.collect())
    }

    /// The spawn's block column: the one that holds the recipe's spawn.
    #[must_use]
    pub fn spawn_column(&self) -> [i32; 2] {
        // The spawn lies inside the world: the conversions are exact after the floor.
        [self.spawn[0].floor() as i32, self.spawn[1].floor() as i32]
    }

    /// The plateau's height around the spawn: the spawn zone's base height, at least two blocks
    /// above the sea; in the Sky Realm, the block a player arriving stands on.
    #[must_use]
    pub fn plateau(&self) -> i32 {
        self.plateau
    }

    /// The ground's part of the terrain's profile id: its version, the world's tier, seed and
    /// recipe version, and a digest of its decorations ([`Decorations::digest`]), its dungeons'
    /// kits and its lots' shares.
    #[must_use]
    pub fn profile(&self) -> String {
        let mut profile = match &self.sky {
            Some(sky) => sky.profile(self.world.seed, self.world.recipe),
            None => format!(
                "adventure/{ADVENTURE_VERSION} tier={} seed={} recipe={} decor={:016x}",
                self.world.tier.get(),
                self.world.seed,
                self.world.recipe,
                self.decorations.digest()
            ),
        };
        if !self.dungeons.is_empty() {
            profile.push_str(&format!(" dungeons={:016x}", self.dungeons.digest()));
        }
        if let Some(shrines) = self.shrines_digest() {
            profile.push_str(&format!(" shrines={shrines:016x}"));
        }
        if let Some(lots) = self.lots.digest() {
            profile.push_str(&format!(" lots={lots:016x}"));
        }
        if self.ore.scale() != NodeScale::OFFICIAL {
            profile.push_str(&format!(" ore={}", self.ore.scale()));
        }
        // The harvest layers its zones list change with the live events.
        let mut harvest = FNV_START;
        for layer in self.harvest_layers.iter().flatten() {
            fnv(&mut harvest, layer.name.as_bytes());
        }
        if self.sky.is_none() {
            profile.push_str(&format!(" harvest={harvest:016x}"));
        }
        if let Some(water) = &self.water {
            profile.push_str(&format!(" water={:016x}", water.rule().digest()));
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

/// The ore layers the zones of the hexes `home` and the two rings of hexes around it list, by
/// `zone_of` and `layers` (per zone index), each once, by name: every layer a block column within
/// some hundred blocks of `home`'s may lie in.
pub(crate) fn layers_around(
    home: Hex,
    zone_of: impl Fn(Hex) -> Option<usize>,
    layers: &[Vec<&'static OreLayer>],
) -> Vec<&'static OreLayer> {
    let mut found: Vec<&'static OreLayer> = (home.within_two().into_iter())
        .filter_map(zone_of)
        .flat_map(|zone| layers[zone].iter().copied())
        .collect();
    found.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    found.dedup_by(|a, b| a.name == b.name);
    found
}

impl OreGround for AdventureGround {
    fn tier(&self) -> crate::worlds::ZoneLevel {
        self.world.tier
    }

    fn lists(&self, layer: &OreLayer, x: i32, z: i32) -> bool {
        self.zone_at(x, z).is_some_and(|zone| {
            (self.ore_layers[zone].iter()).any(|held| std::ptr::eq(*held, layer))
        })
    }

    fn layers_near(&self, x: i32, z: i32) -> Vec<&'static OreLayer> {
        let home = Hex::at(x as f32, z as f32, self.layout.hex_size());
        layers_around(home, |hex| self.zone_of(hex), &self.ore_layers)
    }

    /// A surface seed on a land column's top within the kind's heights, off the shore, a cave's
    /// opening, the spawn's plateau, a lot and a dungeon's ground; a floor seed on a covered
    /// floor, a cell of ground under a cave's or a cavern's covered air.
    fn anchor(&self, kind: &NodeKind, draw: u64, x: i32, z: i32) -> Option<i32> {
        match kind.place {
            Place::Surface => {
                let (dx, dz) = (
                    f64::from(x) + 0.5 - self.spawn[0],
                    f64::from(z) + 0.5 - self.spawn[1],
                );
                let clear = PLATEAU_RADIUS + PLATEAU_RAMP;
                if dx * dx + dz * dz <= clear * clear || self.cleared(x, z) {
                    return None;
                }
                let profile = self.profile_alone(x, z);
                let open = profile.shaft <= profile.height;
                let height = profile.height;
                let fits = kind
                    .heights
                    .is_none_or(|[low, high]| (low..high).contains(&height));
                (height > profile.water + 1 && !open && fits).then_some(height)
            }
            Place::Floor => self.floor_seat(kind, draw, x, z),
        }
    }
}

impl HarvestGround for AdventureGround {
    fn rate_at(&self, layer: &HarvestLayer, x: i32, z: i32) -> Option<f64> {
        let zone = self.zone_at(x, z)?;
        let lists = (self.harvest_layers[zone].iter()).any(|held| std::ptr::eq(*held, layer));
        let path = &self.recipe.zones[zone].official?.path;
        lists.then(|| layer.rate_in(path))
    }

    fn harvest_near(&self, x: i32, z: i32) -> Vec<&'static HarvestLayer> {
        let home = Hex::at(x as f32, z as f32, self.layout.hex_size());
        let mut found: Vec<&'static HarvestLayer> = (home.within_two().into_iter())
            .filter_map(|hex| self.zone_of(hex))
            .flat_map(|zone| self.harvest_layers[zone].iter().copied())
            .collect();
        found.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        found.dedup_by(|a, b| a.name == b.name);
        found
    }

    /// Off the spawn's plateau, a lot and a dungeon's ground: on the top a land column's cell over
    /// its ground (off the shore, the water and a cave's opening), or its canopy's where its
    /// zone's ground has a canopy; on the canopy only there; on a cave's covered floor; or the
    /// sea's top cell over the water.
    fn seat(&self, spot: Spot, draw: u64, x: i32, z: i32) -> Option<Seat> {
        let (dx, dz) = (
            f64::from(x) + 0.5 - self.spawn[0],
            f64::from(z) + 0.5 - self.spawn[1],
        );
        let clear = PLATEAU_RADIUS + PLATEAU_RAMP;
        if dx * dx + dz * dz <= clear * clear || self.cleared(x, z) {
            return None;
        }
        let zone = self.zone_at(x, z)?;
        let ground = &self.rows[zone].ground;
        let profile = self.profile_alone(x, z);
        let open = |y: i32| Seat {
            y,
            cave: false,
            floors: 0,
        };
        let canopy = || {
            let (_, high, _) = profile.canopy?;
            (high < 255).then(|| open(high + 1))
        };
        match spot {
            Spot::Top if ground.canopy.is_some() => canopy(),
            Spot::Canopy => canopy(),
            Spot::Top => {
                let height = profile.height;
                let shore = ground.shore == Some(profile.surface);
                // Dry ground, a hollow below the sea's level too (INFERRED: the official rates
                // are per land column, the spires' dry hollows among them).
                let dry = height >= profile.water && height + 1 < 256;
                (dry && !shore && profile.shaft > height && !profile.bare).then(|| open(height + 1))
            }
            Spot::Sea => {
                let wet = profile.water == SEA_LEVEL && profile.height < SEA_LEVEL - 1;
                wet.then(|| open(SEA_LEVEL))
            }
            Spot::CaveFloor => {
                let floors = self.cave_floors(&profile, x, z);
                // A few dozen floors at most: the conversions are exact.
                let floor = *floors.get((draw % floors.len().max(1) as u64) as usize)?;
                Some(Seat {
                    y: floor + 1,
                    cave: true,
                    floors: floors.len() as u32,
                })
            }
        }
    }
}

impl AdventureGround {
    /// The covered floors of the block column `(x, z)` of `profile`: the cells of ground under a
    /// cave's or a cavern's covered air, from the top down; none near a dungeon or where no cave
    /// runs.
    fn cave_floors(&self, profile: &Profile, x: i32, z: i32) -> Vec<i32> {
        let caveless = profile.caves.radius <= 0.0 && profile.cavern.is_none();
        if profile.bare || caveless {
            return Vec::new();
        }
        let mut samples = Samples::new(&self.caves);
        let top = profile.height.min(profile.shaft - 1);
        let mut above = Self::covered(&mut samples, profile, x, top, z);
        let mut floors = Vec::new();
        for y in (CAVE_FLOOR.max(profile.height - CAVE_DEPTH)..top).rev() {
            let covered = Self::covered(&mut samples, profile, x, y, z);
            if above && !covered {
                floors.push(y);
            }
            above = covered;
        }
        floors
    }
}

#[cfg(test)]
mod tests;
