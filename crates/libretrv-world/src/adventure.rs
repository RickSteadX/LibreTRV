//! The ground of an adventure world (docs/worldgen.md section 6):
//! every map column generated, a pure function of the world of a tier ([`TierWorld`]) and the
//! position. The zone the client's own layout gives a block column ([`crate::zones`]) decides its
//! ground, so the map, which draws the same zones, and the ground agree at every block
//! (docs/research/w2-zone-layout-and-map.md section 8).
//!
//! The block column `(x, z)` takes the cell and zone of its centre, the cell whose warped outline
//! holds it as the client's own ([`ZoneLayout::warped_cell_at`]):
//! 1. Each zone has its own ground (`shapes`): its family's shape, from its path's or its
//!    family's row of `data/shapes/`; the sea and the Radiant Ruins' land, which no family
//!    holds, the legacy height field of their data/biomes.yaml row ([`BiomeGround`], [`Hills`]).
//!    In a file with `sub_biomes` (the Drowned World's) an odd-odd hex of a zone with f21 2 takes
//!    an f20 alternate's ground instead, its path's row (FACT `FUN_140946b00`,
//!    [`crate::zones::ground_slot`]): a ground of its own at every step below, its zone's for
//!    what the zone lists (dungeons, lots, ore, harvest, pools).
//! 2. The height blends the fields of the zones near the column: each zone takes its neighbours'
//!    fields as far in as its own row's reach, by the distance to the warped outline
//!    (`shapes::Blend::weights`), a sea's [`SHORE_BLEND`] into the land.
//! 3. Around the spawn the ground is flat within [`PLATEAU_RADIUS`], then ramps over
//!    [`PLATEAU_RAMP`]; then the column's own zone's shape settles it (its carves, its liquid).
//! 4. The cells follow the column's own zone: its shape's layers (surface, soil, stone, void and
//!    liquid bands under the surface, runs over it), sand at a sea's shore, water to the ground's
//!    sea level ([`AdventureGround::sea_level`]) where a flooding zone's field reaches or to a
//!    shape's own liquid's top, the floor.
//! 5. Plants grow on the surface ([`Plant`], [`PLANT_BODY`]), and the harvest layers each zone
//!    lists lay its resource plants, wild plants and harvesting entities ([`harvest`]).
//! 6. Decorations stand on the ground on a [`DECOR_GRID`] grid ([`decorations`]), and on an upper
//!    level or under it where their growth lists them so ([`Growth::layers`]); their cells under
//!    their origin stand in the ground as roots, as the official stamper writes them, and an
//!    updraft source of theirs lifts air currents over it ([`sky::lift`]).
//! 7. Under the surface lie caves and ore ([`underground`], [`ore`]): tunnels carved to air of
//!    light 0 in cave regions, under a roof that thins where the ground slopes, and nodes of the
//!    resource block by the ore layers each zone lists, mounds on the ground and on the caves'
//!    floors, some with a soul's or another ore's cells mixed in.
//! 8. With its lots ([`AdventureGround::with_lots`], [`lots`]), cornerstone lots.
//!
//! The biomes' grass, dirt and stone are the install's natural blocks (FACT); the sea level, water,
//! sand's depth and floor are the official worlds' (OBSERVED, three official captures); the
//! shapes are fitted to the official ground's statistics per biome path (docs/worldgen.md
//! section 6), not copies of its generator. The ground is the same on every run and machine, as
//! the hub's (`crate::worldgen`): integer hashing (splitmix64) and `f64` operations each exact
//! under IEEE 754; a change bumps [`ADVENTURE_VERSION`].

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::hash::{BuildHasherDefault, Hasher};
use std::ops::Range;
use std::sync::{Arc, Mutex, PoisonError};

use libretrv_content::kiwi::Cell;

use crate::columns::{
    AIR_CELL, COLUMN_EDGE, ColumnData, FNV_START, SOLID_LIGHT, ShellTemplate, column_origin, fnv,
};
use crate::error::WorldError;
use crate::worldgen::{TintField, mix, smoothstep};
use crate::worlds::{Biome, BiomeGen, OfficialZone, Realm, Recipe, TierWorld, ZoneRecipe};
use crate::zones::{Hex, NEIGHBOURHOOD, Placement, Slot, ZoneLayout, ground_slot};

pub mod decorations;
pub mod dungeons;
pub mod harvest;
pub mod lots;
pub mod ore;
mod overlay;
pub mod pools;
mod seats;
mod shapes;
/// The exe's soil tree, which the hub's generated ground reads too ([`crate::hub_ground`]).
pub(crate) use shapes::toolbox::soil::tree as soil_tree;
/// The exe's 3D simplex node and clamp, and a point's distance to a segment, which the chunk tint
/// per ground family reads ([`crate::worldgen::TintField`]).
pub(crate) use shapes::toolbox::{
    borders::to_segment,
    noise::{Simplex, clamp01},
};
pub mod shrines;
pub mod sky;
pub mod spaced;
pub mod underground;

pub use decorations::{Decoration, Decorations, Growth, GrowthLevel, PLANT_BODY, Plant};
pub use lots::{LOT_BASE, LOT_DEPTH};
pub(crate) use seats::{Top, chosen};
pub(crate) use shapes::LiquidKind;
pub use underground::ORE_KIND;
pub(crate) use underground::{CAVE_AIR, ore_cell, ore_name};

use harvest::{
    Grown, HarvestField, HarvestGround, HarvestLayer, HarvestObject, HarvestTable, Seat, Spot,
};
use ore::{NodeKind, NodeScale, OreField, OreGround, OreLayer, OreNode, OreTable, Place};
use shapes::{
    Add, ComposeAt, GroundCtx, Layers, Level, Overlay, SettleAt, Shape, StampCache, StampKey,
};
use underground::{
    CAVE_ABOVE_SEA, CAVE_DEPTH, CAVE_FLOOR, CAVE_LINTEL, CAVE_MOUTH_DROP, CAVE_MOUTH_LEAST,
    CAVE_MOUTH_SPAN, CAVE_PILLAR_REACH, CAVE_REGION_EDGE, CAVE_REGION_LEVEL, CAVE_REGION_WAVE,
    CAVE_ROOF, CAVE_SHEET, CAVE_SIZE, CAVE_SLOPE, CAVE_SLOPE_SPAN, CaveField, narrowing,
};

/// The ground's version, in the terrain's profile id (`adventure/25`): a change to the algorithm
/// or to a biome's ground or growth bumps it, since stored edits sit on the ground it makes. A
/// shape family's own change bumps its own version, which the id also holds (`shapes`).
pub const ADVENTURE_VERSION: u32 = 25;

/// The side of the decorations' grid squares, in blocks (ours): a growth's candidates of a square
/// are as many as it stands there on the mean, rounded up, one for most.
pub const DECOR_GRID: i32 = 24;

/// The highest `y` no decoration's roots reach (ours): they leave the bedrock and the layer on it.
const ROOTS_FLOOR: i32 = 3;

/// How much lower than its origin's ground the ground under a rooted decoration's ground layer
/// may lie, at most (ours): its roots fill the gap, as the official ones on a slope do (OBSERVED:
/// the official decorations stand 2 to 6 blocks into the ground on the median, design wg2 11 Q4).
const ROOTS_SLACK: i32 = 4;

/// How far a decoration's spot keeps from its square's sides, in blocks (ours): two spots lie at
/// least twice that apart.
pub(crate) const DECOR_MARGIN: i32 = 4;

/// The highest water cell of the sea (OBSERVED: the top water cell of the official seas lies at
/// `y` 60 in S1's Novice world and in two worlds of another capture): every ground's but one whose
/// shape family sets its own ([`AdventureGround::sea_level`]).
pub const SEA_LEVEL: i32 = 60;

/// How far a sea's field (the legacy sea's, a ground with a shore) reaches into a land zone's
/// side of their border, in blocks, and the reach off the zones' layout. Set so that the land
/// rises from the shore as the official land does beside the Lost Isles (OBSERVED, the adventure
/// worlds' capture: the highlands a median of 68 within 4 blocks of the isles, 77 within 8, 88
/// within 16 and their own 98 to 100 past that).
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

/// The ground of a biome: its cells, and the legacy height field the zones no shape family holds
/// take (the sea's, the Radiant Ruins' land). The cells are the install's natural blocks of the
/// biome (FACT, the `placeable/block/natural/` items, docs/worldgen.md section 2), which the
/// shapes take too; the heights are ours. Each biome's is data/biomes.yaml's
/// ([`BiomeGen::ground`]).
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
    /// Whether water fills its ground up to the sea's level, and the ground of the zones beside it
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

/// A blended height ([`AdventureGround::blended`]).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Blend {
    /// The height, before the plateau.
    height: f64,
    /// Whether a flooding zone's cell weighs in it ([`Wet::sea`]).
    sea: bool,
    /// The liquid of a zone beside that reaches the column under its own ([`shapes::Spill`]).
    spill: Option<shapes::Spill>,
}

/// The liquid a block column's blend and settle give it ([`AdventureGround::water_of`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Wet {
    /// Its own liquid's top and kind, its shape's ([`Shape::settle`]).
    pub(crate) liquid: Option<(i32, LiquidKind)>,
    /// A second liquid under that one, from the height up to its top: its shape's
    /// ([`Shape::under`]) or a zone's beside it ([`shapes::Spill`]).
    pub(crate) under: Option<(i32, LiquidKind)>,
    /// Whether a flooding zone's cell weighs in its blend ([`BiomeGround::floods`]): the sea's
    /// water fills its ground below the sea's level, on either side of the zone's border.
    pub(crate) sea: bool,
}

/// The water's top of a column that holds none: under the floor (ours).
pub const DRY: i32 = 0;

/// What a block column is made of: its height and its cells from the top down. What every cell
/// read takes comes first ([`Layers`]).
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
struct Profile {
    /// The surface's `y`.
    height: i32,
    /// Its liquid's top ([`AdventureGround::liquid_top`]), of the kind its layers name.
    water: i32,
    /// Whether the bedrock reaches `y` 2.
    deep_floor: bool,
    /// The plant above the surface, if one grows there.
    plant: Option<(Cell, &'static Plant)>,
    /// Its cells under and over the height ([`Layers`]).
    layers: Layers,
    /// Whether its shape gives it an upper level ([`Shape::upper`]): its plants, ore and seats
    /// stand on both levels.
    two_levels: bool,
    /// The column's caves: their radius and roof.
    caves: CaveColumn,
    /// The lowest `y` of the opening a cave makes down from the surface, `height + 1` where none
    /// does: the cells from it up to the surface are carved and open to the sky.
    shaft: i32,
    /// Whether it lies within [`CLEAR_MARGIN`](dungeons::CLEAR_MARGIN) of a dungeon's pieces: its
    /// ground then holds its own cells only, no cave or ore at any depth.
    bare: bool,
}

impl Profile {
    /// The cell at height `y`: the floor, then its layers' ([`Layers::cell`]).
    fn cell(&self, y: i32) -> Cell {
        match y {
            0 | 1 => BEDROCK,
            2 if self.deep_floor => BEDROCK,
            2 => FLOOR_TOP,
            3 if self.deep_floor => FLOOR_TOP,
            y if y < 0 => AIR_CELL,
            y => self.layers.cell(self.height, self.water, self.plant, y),
        }
    }

    /// The top of its upper level, where its shape gives it one ([`Profile::two_levels`]).
    fn upper(&self) -> Option<i32> {
        if self.two_levels {
            self.layers.upper_top()
        } else {
            None
        }
    }

    /// The highest top its ground stands on: its upper level's, else its height.
    fn top_level(&self) -> i32 {
        self.upper().map_or(self.height, |top| top.max(self.height))
    }

    /// Whether `y` lies inside its ground: at or under its height, or in a run of an upper
    /// level's ([`Profile::two_levels`]).
    fn inside(&self, y: i32) -> bool {
        y <= self.height || self.two_levels && self.layers.in_add(y)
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

/// Whether `cell` holds a block ([`AdventureGround::solid`]): not air, a liquid or an air current.
fn holds_block(cell: Cell) -> bool {
    cell.kind != 0 && !crate::block_kinds::liquid(cell.kind) && cell.kind != sky::AIR_CURRENT
}

/// A cell near a map column: its ground index ([`AdventureGround::ground_of`]) and its site.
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

/// The ground index of `hex` in `layout` (module docs, step 1), `alternates` its zones' f21 and
/// alternates' ground indices ([`AdventureGround::grounds_of`]): an alternate's where
/// [`ground_slot`] gives one, else its zone's.
pub(crate) fn ground_in(
    layout: &ZoneLayout,
    alternates: &[(i32, Range<usize>)],
    hex: Hex,
) -> Option<usize> {
    let host = layout.zone_of(hex)?;
    let Some((f21, grounds)) = alternates.get(host) else {
        return Some(host);
    };
    Some(match ground_slot(hex, *f21, grounds.len()) {
        Slot::Main => host,
        Slot::Alternate(at) => grounds.start + at,
    })
}

/// The official zone `zone` as its f20 entry `path` grounds it: its own fields, the entry's path,
/// which picks the shape's row ([`shapes::shape_of`]). Each one made once and kept: the files'
/// zones are fixed and their entries few.
fn alternate_zone(zone: &'static OfficialZone, path: &str) -> &'static OfficialZone {
    type Made = Vec<(&'static OfficialZone, &'static OfficialZone)>;
    static MADE: Mutex<Made> = Mutex::new(Vec::new());
    let mut made = MADE.lock().unwrap_or_else(PoisonError::into_inner);
    let found =
        (made.iter()).find(|(of, alternate)| std::ptr::eq(*of, zone) && alternate.path == path);
    if let Some(&(_, alternate)) = found {
        return alternate;
    }
    let alternate: &'static OfficialZone = Box::leak(Box::new(OfficialZone {
        path: path.to_owned(),
        ..zone.clone()
    }));
    made.push((zone, alternate));
    alternate
}

/// The ground of an adventure world (module docs): a pure function of its [`TierWorld`] and the
/// position.
#[derive(Clone)]
pub struct AdventureGround {
    world: TierWorld,
    recipe: Recipe,
    layout: ZoneLayout,
    /// Per ground index, its row of data/biomes.yaml's `worldgen`: its path's or its biome's
    /// ([`crate::worlds::ZoneRecipe::row`]). Each zone's own ground has its zone's index, the
    /// zones' alternates follow ([`AdventureGround::grounds_of`]).
    rows: Vec<&'static BiomeGen>,
    /// Per ground index, its shape ([`shapes::shape_of`]).
    shapes: Vec<shapes::ZoneShape>,
    /// Per ground index, its zone's index.
    hosts: Vec<usize>,
    /// Per zone index, its f21 and its alternates' ground indices, none unless its file has
    /// `sub_biomes`.
    alternates: Vec<(i32, Range<usize>)>,
    /// The ground off the zones' layout: Peaceful's cells on the plateau's height.
    off_layout: shapes::Legacy,
    /// The ground index of every hex up to two past the farthest the recipe places; past them
    /// worked out ([`ground_in`]), the layout needing no noise there.
    zones: PointMap<Hex, Option<usize>>,
    /// The noise's seed, from the world's.
    seed: u64,
    /// The spawn, x and z in blocks, and its hex.
    spawn: [f64; 2],
    spawn_hex: Hex,
    /// The height the plateau flattens the ground to: the spawn zone's shape's base.
    plateau_base: i32,
    /// The sea level its zones' shape family sets ([`shapes::sea_level`]), none for
    /// [`SEA_LEVEL`]'s.
    sea: Option<i32>,
    /// Whether its sea's top water cell under a lot's or a dungeon's solid is deep water, as its
    /// zones' shape family sets it (its file's `shared.covered_deep`).
    covered_deep: bool,
    /// The floor players arrive on: the spawn zone's shape's spawn floor, else the base.
    plateau: i32,
    template: ShellTemplate,
    tint: TintField,
    decorations: Arc<Decorations>,
    caves: CaveField,
    /// How far the farthest-reaching decoration of the world's biomes reaches from its origin.
    reach: i32,
    /// How deep the deepest-rooted of them reaches under its origin's ground.
    sink: i32,
    /// Whether one of them holds an upward updraft source ([`sky::lift`]).
    lifting: bool,
    /// The most candidates a grid square draws for each layer of the world's growths
    /// ([`AdventureGround::placed`]).
    candidates: Vec<(GrowthLevel, u32)>,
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
    placed: Recent<(i32, i32), Arc<[Placed]>>,
    /// The blends of the block columns read lately ([`AdventureGround::natural_at`]).
    naturals: Naturals,
    /// The shapes' stamps of the lattice cells read lately ([`GroundCtx::stamp`]).
    stamps: Recent<StampKey, shapes::Stamp>,
    /// The warped outlines of the hex cells whose border distances were read lately
    /// ([`shapes::toolbox::borders`]).
    outlines: Recent<Hex, Arc<shapes::toolbox::borders::Pieces>>,
    /// The liquids settled at generation over the map columns read lately
    /// ([`AdventureGround::overlay`]).
    overlays: Recent<(i32, i32), Option<Arc<Overlay>>>,
    /// The liquid cells a settle starts from of the map columns made lately
    /// ([`AdventureGround::loose_liquids`]).
    loose: Recent<(i32, i32), overlay::Loose>,
    /// For the Sky Realm, its ground ([`sky`]), which takes the place of the land's.
    sky: Option<Arc<sky::SkyGround>>,
    /// Whether its layer services run ([`AdventureGround::layer_services`]).
    services: bool,
    /// The Skylands' columns kept for the next reads (`sky::islands`).
    isles: sky::islands::Kept,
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
    /// For a land world, its fishing pools ([`pools`]), if it lays them.
    pools: Option<Arc<pools::LandPools>>,
    /// Its starting zones' spawn shrines ([`shrines`]).
    shrines: Arc<shrines::Shrines>,
    /// Per zone index, whether its ground may not be changed ([`AdventureGround::unmodifiable`]).
    guarded: Vec<bool>,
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

/// The map columns whose blends [`Naturals`] keeps a generation (ours): 3 KiB each, 1.5 MiB.
const NATURAL_MEMO: usize = 512;

/// The props of the squares read lately, by prop row and square ([`AdventureGround::prop_square`]).
type PropMemo = Recent<(usize, i32, i32), Arc<[Placed]>>;

/// The lattice cells whose stamps the ground keeps a generation (ours): a few per map column.
const STAMP_MEMO: usize = 16_384;

/// The hex cells whose warped outlines the ground keeps a generation (ours).
const OUTLINE_MEMO: usize = 1_024;

/// The squares [`PropMemo`] keeps a generation (ours).
const PROP_MEMO: usize = 4_096;

/// The map columns whose overlays the ground keeps a generation (ours).
const OVERLAY_MEMO: usize = 1_024;

/// What the blend and its ground's shape give a block column before the floors
/// ([`AdventureGround::natural_at`]): its ground index (`zone`, [`AdventureGround::ground_at`]),
/// its height with the plateau, its liquid and its shape's own bits ([`Shape::settle`]).
/// Whatever plans reads only this ([`shapes`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Natural {
    pub(crate) zone: Option<usize>,
    pub(crate) height: i32,
    pub(crate) wet: Wet,
    pub(crate) extra: u32,
}

/// A [`Natural`] in 12 bytes, as [`Naturals`] keeps it; height 0 (under [`MIN_GROUND`]) where
/// none is kept yet.
#[derive(Clone, Copy, Default)]
struct Packed {
    height: i16,
    liquid: i16,
    /// The ground index.
    zone: u16,
    /// Bit 0 the sea, bits 1 to 3 the liquid's kind, bits 4 to 6 the second liquid's.
    flags: u8,
    /// The second liquid's top, 0 for none (it lies over the height, which is over 0).
    under: u8,
    extra: u32,
}

impl Packed {
    const NO_ZONE: u16 = u16::MAX;
    const NO_LIQUID: i16 = i16::MIN;

    /// `natural` packed, where each of its numbers fits.
    fn of(natural: Natural) -> Option<Self> {
        let zone = match natural.zone {
            Some(zone) => u16::try_from(zone)
                .ok()
                .filter(|&zone| zone != Self::NO_ZONE)?,
            None => Self::NO_ZONE,
        };
        let (liquid, kind) = match natural.wet.liquid {
            Some((top, kind)) => (
                i16::try_from(top)
                    .ok()
                    .filter(|&top| top != Self::NO_LIQUID)?,
                kind,
            ),
            None => (Self::NO_LIQUID, LiquidKind::Water),
        };
        let height = i16::try_from(natural.height).ok().filter(|&h| h > 0)?;
        let (under, under_kind) = match natural.wet.under {
            Some((top, kind)) => (u8::try_from(top).ok().filter(|&top| top > 0)?, kind),
            None => (0, LiquidKind::Water),
        };
        let flags = u8::from(natural.wet.sea) | kind.bits() << 1 | under_kind.bits() << 4;
        Some(Self {
            height,
            liquid,
            zone,
            flags,
            under,
            extra: natural.extra,
        })
    }

    fn natural(self) -> Option<Natural> {
        (self.height > 0).then(|| Natural {
            zone: (self.zone != Self::NO_ZONE).then_some(usize::from(self.zone)),
            height: i32::from(self.height),
            wet: Wet {
                liquid: (self.liquid != Self::NO_LIQUID)
                    .then(|| (i32::from(self.liquid), LiquidKind::of_bits(self.flags >> 1))),
                under: (self.under > 0)
                    .then(|| (i32::from(self.under), LiquidKind::of_bits(self.flags >> 4))),
                sea: self.flags & 1 == 1,
            },
            extra: self.extra,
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
    /// The shapes' stamps it read ([`GroundCtx::stamp`]).
    stamps: StampCache,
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
            stamps: StampCache::default(),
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
        let both = (self.ground.padded(x, z, &natural).floor, natural.wet);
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
    /// Whether it stands on the floor, so clears the level runs it meets ([`Placed::clears`]).
    floor: bool,
}

/// How many candidates a grid square draws for a growth layer of `density`
/// ([`AdventureGround::placed`]): its mean per square, rounded up.
fn candidates_of(density: f64) -> u32 {
    let chance = density * f64::from(DECOR_GRID * DECOR_GRID) / 10_000.0;
    // A few at most: the conversion is exact.
    chance.ceil().clamp(0.0, 64.0) as u32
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

    /// The lowest and highest `y` of its cells in the world's block column `(x, z)` where it
    /// stands on the floor: the span over which it clears a canopy or a plate there
    /// ([`AdventureGround::clear_levels`]).
    fn clears(&self, x: i32, z: i32) -> Option<(i32, i32)> {
        if !self.floor {
            return None;
        }
        let mut cells = self.column(x, z).map(|(y, _)| y);
        let low = cells.next()?;
        Some((low, cells.last().unwrap_or(low)))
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
            .field("zones", &self.recipe.zones.len())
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
    shapes::toolbox::fbm::fbm(seed, x, z, wave, OCTAVES, 0.5)
}

impl AdventureGround {
    /// The ground of `world`, its columns' chunks taking their fixed parts from `template`
    /// ([`ColumnData::generated`]) and its tint ([`AdventureGround::tint`]).
    ///
    /// # Errors
    ///
    /// [`WorldError::Recipe`] when the world's recipe version is unknown or its recipe does not
    /// validate.
    pub fn new(world: TierWorld, template: ShellTemplate) -> Result<Self, WorldError> {
        let recipe = world.recipe()?;
        recipe.validate()?;
        let spawn = recipe.spawn(world.seed);
        Ok(Self::of_recipe(world, recipe, spawn, template))
    }

    /// The ground of `recipe` with `world`'s seed and tier, players arriving at `spawn` (x and z
    /// in blocks), its columns' chunks taking their fixed parts from `template`: a ground no
    /// adventure world's recipe makes, a club's world's ([`crate::club_world`]). The recipe is
    /// taken as it is, unchecked; its layout's cell seeds are the recipe's
    /// ([`Recipe::layout`]).
    #[must_use]
    pub fn of_recipe(
        world: TierWorld,
        recipe: Recipe,
        spawn: [f32; 2],
        template: ShellTemplate,
    ) -> Self {
        let layout = ZoneLayout::new(&recipe.layout(), world.seed);
        let seed = mix(u64::from(world.seed) ^ 0xAD7E_4E70_0000_0001);
        let (alternate_zones, alternates) = Self::grounds_of(&recipe);
        let grounds = || (recipe.zones.iter()).chain(alternate_zones.iter().map(|(_, zone)| zone));
        let rows: Vec<&'static BiomeGen> = grounds().map(ZoneRecipe::row).collect();
        let hosts = (0..recipe.zones.len())
            .chain(alternate_zones.iter().map(|&(host, _)| host))
            .collect();
        let (ore_layers, harvest_layers) = Self::layers_of(&recipe);
        let guarded = Self::guarded_of(&recipe);
        let sea = Self::families(&recipe).find_map(shapes::sea_level);
        let covered_deep = Self::families(&recipe).any(|f| shapes::data::file(f).covered_deep);
        let floor_capped = Self::floor_drawn(&recipe, seed).unwrap_or(false);
        let shapes = Self::zone_shapes(grounds(), &rows, seed, floor_capped);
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
                zones.insert(hex, ground_in(&layout, &alternates, hex));
            }
        }
        let spawn_hex = recipe.spawn_hex(world.seed);
        let spawn = spawn.map(f64::from);
        let mut ground = Self {
            world,
            recipe,
            layout,
            rows,
            shapes,
            hosts,
            alternates,
            off_layout: shapes::Legacy::off_layout(seed),
            zones,
            seed,
            spawn,
            spawn_hex,
            plateau_base: 0,
            plateau: 0,
            sea,
            covered_deep,
            template,
            tint: TintField::flat(),
            decorations: Arc::new(Decorations::none()),
            caves: CaveField::new(seed),
            reach: 0,
            sink: 0,
            lifting: false,
            candidates: Vec::new(),
            read_alone: Arc::default(),
            cells: Recent::new(CELL_MEMO),
            profiles: Recent::new(PROFILE_MEMO),
            placed: Recent::new(DECOR_MEMO),
            naturals: Naturals::new(),
            stamps: Recent::new(STAMP_MEMO),
            outlines: Recent::new(OUTLINE_MEMO),
            overlays: Recent::new(OVERLAY_MEMO),
            loose: Recent::new(overlay::LOOSE_MEMO),
            dungeons: Arc::default(),
            lots: Arc::default(),
            sky: None,
            services: true,
            isles: sky::islands::Kept::default(),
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
            pools: None,
            shrines: Arc::default(),
            guarded,
        };
        ground.ore_reaches();
        ground.tint = ground.tint_of();
        // Whole numbers within the column's height: the conversion is exact.
        let spawn_column = ground.spawn_column();
        // The Sky Realm's, and an adventure2 file's whose ground is the sky's (the Skylands'),
        // its layer services as the file says.
        let sky_file = match ground.recipe.realm {
            Realm::Adventure2(key) => Some(key.file()).filter(|file| file.sky_ground()),
            _ => None,
        };
        if ground.recipe.realm == Realm::Sky || sky_file.is_some() {
            ground.services = sky_file.is_some_and(|file| sky::islands::serves(&file.ground));
            let sky_file = sky_file.is_some();
            let land = sky::land::Land::new(&ground.recipe, ground.layout.clone(), seed);
            let row = &Biome::RadiantIslands.row().ground;
            let ore = OreField::new(seed, NodeScale::OFFICIAL);
            // The Sky Realm's stand-in arrival until the archive's is given
            // ([`AdventureGround::with_arrival`]); the Skylands' none.
            let island = if sky_file {
                sky::SkyGround::bare(land, ore, spawn_column)
            } else {
                sky::SkyGround::new(land, ore, row.surface, row.stone, spawn_column)
            };
            // A Skylands arrival stands on its start's ground (ours, until its pad stands).
            let [sx, sz] = spawn_column;
            let start = (island.land().natural_top(sx, sz)).filter(|_| sky_file);
            ground.plateau = start.map_or_else(|| island.spawn_floor(), |(top, _)| top);
            ground.sky = Some(Arc::new(island));
            return ground;
        }
        ground.settle_plateau();
        ground
    }

    /// Per zone of `recipe`, whether it lists a layer its adventure2 file guards (a row of its
    /// `layers` block with `guard: true`, the Drowned World's `biome/homeworld/gen/unmodifiable`;
    /// notes/water/plan.md D9b): the adventure worlds' Sea of Regret lists that layer too, and no
    /// file guards it there (Q6).
    fn guarded_of(recipe: &Recipe) -> Vec<bool> {
        let Realm::Adventure2(key) = recipe.realm else {
            return vec![false; recipe.zones.len()];
        };
        let layers = &key.file().layers;
        let guards = |layer: &str| {
            let row = layers.get(layer);
            row.and_then(|row| row.get("guard"))
                .and_then(serde_norway::Value::as_bool)
                == Some(true)
        };
        (recipe.zones.iter())
            .map(|zone| zone.layers.iter().any(|layer| guards(layer)))
            .collect()
    }

    /// Whether the block column `(x, z)` may not be changed (notes/water/plan.md D9b): the zone
    /// of the point the client tests it at lists a layer its adventure2 file guards (a `layers`
    /// row with `guard: true`). The guard refuses every edit there.
    #[must_use]
    pub fn unmodifiable(&self, x: i32, z: i32) -> bool {
        let [px, pz] = self.layout.column_point(x, z);
        self.guarded_at(px, pz)
    }

    /// The owner its map column at `origin` carries in its `kiwid` header: 1 where the point
    /// (x0 + 8, z0 + 8) lies in a guarded zone, else 0 (OBSERVED: every Sea of Regret map column
    /// by its centre, notes/water/gen-endoftheworld.md section 5; FACT, the client damages no
    /// block of a column another id owns).
    #[must_use]
    pub fn column_owner(&self, origin: [i32; 2]) -> u64 {
        // A world's coordinates are well within an f32's whole numbers.
        let centre = |v: i32| v as f32 + 8.0;
        u64::from(self.guarded_at(centre(origin[0]), centre(origin[1])))
    }

    /// Whether the point `(x, z)` lies in a guarded zone, by its warped cell.
    fn guarded_at(&self, x: f32, z: f32) -> bool {
        self.guarded.contains(&true)
            && (self.layout.warped_zone_at(x, z))
                .is_some_and(|zone| self.guarded.get(zone) == Some(&true))
    }

    /// Its chunks' tint: its grounds' families' where its file has a `tint` table (the Drowned
    /// World's, notes/water/plan.md D12), else flat ([`TintField::flat`]).
    fn tint_of(&self) -> TintField {
        let Realm::Adventure2(key) = self.recipe.realm else {
            return TintField::flat();
        };
        let Some(table) = key.file().tint.as_ref() else {
            return TintField::flat();
        };
        let grounds: Vec<Option<&str>> = (0..self.rows.len())
            .map(|ground| self.ground_path(ground))
            .map(|path| path.map(|path| path.rsplit('/').next().unwrap_or(path)))
            .collect();
        TintField::by_family(
            table,
            self.layout.clone(),
            self.alternates.clone(),
            &grounds,
        )
    }

    /// The shape of each ground of `grounds`, `rows` their data/biomes.yaml rows, `seed` the
    /// ground's, `floor_capped` its world's floor cap ([`shapes::toolbox::floor`]).
    fn zone_shapes<'a>(
        grounds: impl Iterator<Item = &'a ZoneRecipe>,
        rows: &[&'static BiomeGen],
        seed: u64,
        floor_capped: bool,
    ) -> Vec<shapes::ZoneShape> {
        (grounds.zip(rows))
            .map(|(zone, &row)| {
                // The zone's row's seed: its path's or its biome's name's.
                let zone_seed = mix(seed ^ salt_of(zone.row_name()));
                let seeds = shapes::Seeds {
                    world: seed,
                    zone: zone_seed,
                    key: zone_seed,
                    family: zone_seed,
                };
                shapes::shape_of(zone, row, seeds, floor_capped)
            })
            .collect()
    }

    /// The shape families of `recipe`'s zones.
    fn families(recipe: &Recipe) -> impl Iterator<Item = shapes::Family> + '_ {
        (recipe.zones.iter()).filter_map(|zone| shapes::Family::of(zone.biome))
    }

    /// Whether the world of `recipe` and the ground seed `seed` caps its flood floor
    /// ([`shapes::toolbox::floor::drawn`]), none where its family sets no floor.
    fn floor_drawn(recipe: &Recipe, seed: u64) -> Option<bool> {
        Self::families(recipe).find_map(|family| shapes::toolbox::floor::drawn(family, seed))
    }

    /// The ground with its world's floor cap `capped` in place of its seed's draw, its shapes
    /// built anew: a harness visit's, whose capture showed it. Before the dungeons, whose plan it
    /// keeps.
    #[cfg(test)]
    pub(crate) fn with_floor_capped(mut self, capped: bool) -> Self {
        if Self::floor_drawn(&self.recipe, self.seed).is_none() {
            return self;
        }
        let (alternate_zones, _) = Self::grounds_of(&self.recipe);
        let grounds = (self.recipe.zones.iter()).chain(alternate_zones.iter().map(|(_, z)| z));
        self.shapes = Self::zone_shapes(grounds, &self.rows, self.seed, capped);
        self.forget();
        self.settle_plateau();
        self
    }

    /// Works out the plateau's base and its arrival floor from the spawn zone's shape.
    fn settle_plateau(&mut self) {
        let [x, z] = self.spawn_column();
        let zone = self.ground_at(x, z);
        // Two blocks over the default sea (ours: a dry arrival); level with the top of a family's
        // own (OBSERVED: the Drowned World's start pads have their plug at 101 over its sea at
        // 100, 3 of 3 seeds, notes/water/plan.md D10).
        let least = self.sea.unwrap_or(SEA_LEVEL + 2);
        let base = zone.map_or(f64::from(least), |zone| self.shapes[zone].shape.base());
        // Within the column's height after the clamp: the conversion is exact.
        self.plateau_base = (base.round() as i32).clamp(least, MAX_GROUND);
        let floor = self.shape_of(zone).spawn_floor(&SettleAt::new(
            GroundCtx::new(self, zone),
            None,
            [x, z],
            f64::from(self.plateau_base),
            0.0,
        ));
        self.plateau = floor.unwrap_or(self.plateau_base);
    }

    /// The top water cell of its sea: the level its zones' shape family sets in its file's
    /// `shared:` block (OBSERVED: the Everdark's 90, the Drowned World's 100), else
    /// [`SEA_LEVEL`]. The flooding zones' water, the plateau's least height
    /// ([`AdventureGround::plateau`]), the large dungeons afloat, the lots and the caves read it.
    /// The Sky Realm's is [`SEA_LEVEL`].
    #[must_use]
    pub fn sea_level(&self) -> i32 {
        self.sea.unwrap_or(SEA_LEVEL)
    }

    /// The ground with its sea at `level`, as a family setting it would have it: a test's.
    #[cfg(test)]
    fn with_sea_level(mut self, level: i32) -> Self {
        self.sea = Some(level);
        self.forget();
        self.settle_plateau();
        self
    }

    /// The ground with each zone's shape as `shape` gives it, `None` keeping its own: a test's
    /// made-up shapes. Before the dungeons, whose plan it keeps.
    #[cfg(test)]
    fn with_shapes(mut self, shape: impl Fn(usize, &ZoneRecipe) -> Option<Arc<dyn Shape>>) -> Self {
        for (zone, recipe) in self.recipe.zones.iter().enumerate() {
            if let Some(made) = shape(zone, recipe) {
                self.shapes[zone] = shapes::ZoneShape::new(made, self.shapes[zone].seeds);
            }
        }
        self.forget();
        self.settle_plateau();
        self
    }

    /// The shape of the zone `zone`, the ground off the layout's for none.
    fn shape_of(&self, zone: Option<usize>) -> &dyn Shape {
        match zone {
            Some(zone) => self.shapes[zone].shape.as_ref(),
            None => &self.off_layout,
        }
    }

    /// The legacy shape the zone `zone`'s is, if it is one.
    fn legacy_of(&self, zone: Option<usize>) -> Option<&shapes::Legacy> {
        match zone {
            Some(zone) => self.shapes[zone].legacy.as_ref(),
            None => Some(&self.off_layout),
        }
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
    /// cells, profiles, decorations, blends, stamps, outlines, overlays, caves and props read
    /// lately and the dungeons' cells, each made again the same when read again.
    pub(crate) fn shed(&self) {
        self.cells.clear();
        self.profiles.clear();
        self.placed.clear();
        self.naturals.0.clear();
        self.stamps.clear();
        self.outlines.clear();
        self.overlays.clear();
        self.loose.clear();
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
        self.stamps = self.stamps.clone();
        self.overlays = self.overlays.clone();
        self.loose = self.loose.clone();
        self.ore = self.ore.clone();
        self.prop_memo = self.prop_memo.clone();
        self.read_alone = Arc::default();
        self.isles = self.isles.clone();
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

    /// Whether its layer services run (notes/sky/plan.md U14): the harvest layers' plants, the
    /// fishing pools and the props its zones' layers name. A land world's do; the Sky Realm's do
    /// not (its plants its biome rows', its pools its water's); an adventure2 file's whose ground
    /// is the sky's as its `ground.layer_services` says.
    #[must_use]
    pub fn layer_services(&self) -> bool {
        self.services
    }

    /// The ground with `decorations` standing on it (module docs, step 6): those its biomes'
    /// growth names; a name `decorations` lacks does not grow.
    #[must_use]
    pub fn with_decorations(mut self, decorations: Arc<Decorations>) -> Self {
        let grown = (self.rows.iter())
            .flat_map(|row| row.growth.names())
            .filter_map(|name| decorations.get(name));
        let sunk = (self.rows.iter())
            .flat_map(|row| row.growth.sunk.values())
            .fold(0, |most, &sunk| most.max(sunk));
        let (mut reach, mut sink, mut lifting) = (0, 0, false);
        for decoration in grown {
            reach = reach.max(decoration.reach());
            sink = sink.max(sunk - decoration.low());
            lifting |= decoration.lifts();
        }
        let mut candidates: Vec<(GrowthLevel, u32)> = Vec::new();
        let layers = (self.rows.iter()).flat_map(|row| row.growth.layers());
        for (level, density, kinds) in layers {
            let most = candidates_of(density).max(1);
            if kinds.is_empty() {
                continue;
            }
            match candidates.iter_mut().find(|(at, _)| *at == level) {
                Some((_, held)) => *held = (*held).max(most),
                None => candidates.push((level, most)),
            }
        }
        candidates.sort_unstable_by_key(|&(level, _)| level as u8);
        let props = (HarvestTable::builtin().props().iter())
            .flat_map(|row| decorations.props(&row.family).iter());
        let mut prop_reach = 0;
        for prop in props {
            prop_reach = prop_reach.max(prop.reach().max(1));
        }
        self.reach = reach;
        self.sink = sink;
        self.lifting = lifting;
        self.candidates = candidates;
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
    fn placed_kept(&self, gx: i32, gz: i32) -> Arc<[Placed]> {
        if let Some(placed) = self.placed.get(&(gx, gz)) {
            return placed;
        }
        let placed = self.placed(gx, gz);
        self.placed.put((gx, gz), Arc::clone(&placed));
        placed
    }

    /// The decorations standing from the grid square `(gx, gz)` (module docs, step 6): each layer's
    /// candidates ([`AdventureGround::candidate`]), the ground's first, a candidate within
    /// [`DECOR_MARGIN`] of one of its layer that stands left out. The ground's first candidate
    /// draws as the square alone did when a square held one at most.
    fn placed(&self, gx: i32, gz: i32) -> Arc<[Placed]> {
        let square = mix(self.seed ^ mix(0xDEC0 ^ mix((gx as u64) ^ mix(gz as u64))));
        let mut placed: Vec<Placed> = Vec::new();
        for &(level, most) in &self.candidates {
            let first = placed.len();
            for nth in 0..most {
                let draws = match (level, nth) {
                    (GrowthLevel::Ground, 0) => square,
                    _ => mix(square ^ mix(0x0DEC_1E7E1 ^ ((level as u64) << 32) ^ u64::from(nth))),
                };
                let Some(candidate) = self.candidate(gx, gz, draws, level, nth) else {
                    continue;
                };
                let [x, _, z] = candidate.origin;
                let near = |held: &Placed| {
                    (held.origin[0] - x).abs().max((held.origin[2] - z).abs()) <= DECOR_MARGIN
                };
                if !placed[first..].iter().any(near) {
                    placed.push(candidate);
                }
            }
        }
        placed.into()
    }

    /// The decoration the `nth` candidate of the grid square `(gx, gz)` for the growth layer
    /// `level` stands, its draws from `draws`, if one does: its spot's zone's layer draws it with
    /// a share of its square's mean, a blueprint by weight and its turns, and
    /// [`AdventureGround::stand`] takes it.
    fn candidate(
        &self,
        gx: i32,
        gz: i32,
        draws: u64,
        level: GrowthLevel,
        nth: u32,
    ) -> Option<Placed> {
        let draw = |salt: u64| mix(draws ^ salt);
        let span = (DECOR_GRID - 2 * DECOR_MARGIN) as u64;
        // Within the square: the conversions are exact.
        let x = gx * DECOR_GRID + DECOR_MARGIN + (draw(1) % span) as i32;
        let z = gz * DECOR_GRID + DECOR_MARGIN + (draw(2) % span) as i32;
        let zone = self.ground_at(x, z)?;
        let (_, density, kinds) =
            (self.rows[zone].growth.layers()).find(|&(at, ..)| at == level)?;
        let kinds: Vec<(&Arc<Decoration>, u32)> = kinds
            .iter()
            .filter_map(|(name, weight)| Some((self.decorations.get(name)?, *weight)))
            .collect();
        let total: u64 = kinds.iter().map(|&(_, weight)| u64::from(weight)).sum();
        let many = candidates_of(density);
        if total == 0 || nth >= many {
            return None;
        }
        let chance = density * f64::from(DECOR_GRID * DECOR_GRID) / 10_000.0;
        // The top 53 bits as a fraction, exact in an f64; a lone candidate's share all of it.
        let roll = (draw(3) >> 11) as f64 / (1u64 << 53) as f64;
        if roll * f64::from(many) >= chance {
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
        let mut placed = self.stand(x, z, chosen, turns, level)?;
        let growth = &self.rows[zone].growth;
        placed.origin[1] -= growth.sunk.get(chosen.name()).copied().unwrap_or(0);
        Some(placed)
    }

    /// The `y` of the origin of the decoration `chosen` on the block column `(x, z)` turned
    /// `turns` quarter turns at the growth layer `level`, if it may stand there. On the ground: dry
    /// ground no cave opens, the ground under its ground layer ([`Decoration::base`]) at most a
    /// block below its origin's, its roots' depth lower for one with roots ([`ROOTS_SLACK`]). On
    /// the upper level: the same of its runs' tops. Hanging: its top layer
    /// ([`Decoration::hold`]) right under a run, its lowest cell over the ground.
    fn origin_y(
        &self,
        x: i32,
        z: i32,
        chosen: &Decoration,
        turns: u8,
        level: GrowthLevel,
    ) -> Option<i32> {
        let probes = |probes: &[(i32, i32)]| -> Vec<(i32, i32)> {
            (probes.iter())
                .map(|&(bx, bz)| {
                    let (ox, oz) = turned(bx, bz, turns);
                    (x + ox, z + oz)
                })
                .collect()
        };
        let slack = 1 + (-chosen.low()).clamp(0, ROOTS_SLACK);
        match level {
            GrowthLevel::Ground => {
                let height = self.height(x, z);
                let wet = (self.liquid_top(x, z)).is_some_and(|(top, _)| height <= top + 1);
                if wet || self.open(x, z) {
                    return None;
                }
                // None hangs over a cliff's edge.
                let hangs = (probes(chosen.base()).into_iter())
                    .any(|(px, pz)| self.height(px, pz) < height - slack);
                (!hangs).then_some(height + 1)
            }
            GrowthLevel::Upper => {
                let top_of = |px, pz| self.profile_alone(px, pz).layers.upper_top();
                let top = top_of(x, z)?;
                let hangs = (probes(chosen.base()).into_iter())
                    .any(|(px, pz)| top_of(px, pz).is_none_or(|at| at < top - slack));
                (!hangs).then_some(top + 1)
            }
            GrowthLevel::Hanging => {
                let profile = self.profile_alone(x, z);
                let (low, _) = (profile.layers.levels()).max_by_key(|&(_, high)| high)?;
                let origin = low - 1 - chosen.top();
                let held = (probes(chosen.hold()).into_iter())
                    .all(|(px, pz)| self.profile_alone(px, pz).layers.in_add(low));
                (held && origin + chosen.low() > profile.height + 1).then_some(origin)
            }
        }
    }

    /// The decoration `chosen` standing at the growth layer `level` of the block column `(x, z)`
    /// turned `turns` quarter turns, if it may stand there ([`AdventureGround::origin_y`]): clear
    /// of dungeons, the spawn's plateau and the lots, its footprint in the column's zone cell.
    fn stand(
        &self,
        x: i32,
        z: i32,
        chosen: &Arc<Decoration>,
        turns: u8,
        level: GrowthLevel,
    ) -> Option<Placed> {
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
        let origin_y = self.origin_y(x, z, chosen, turns, level)?;
        let placed = Placed {
            origin: [x, origin_y, z],
            turns,
            decoration: Arc::clone(chosen),
            floor: level == GrowthLevel::Ground,
        };
        // Its footprint's corners and edges' middles in the cell: a warped border bends over
        // some tens of blocks, so the whole footprint is in the cell, and so inside the zone.
        let ([x0, z0], [x1, z1]) = placed.bounds();
        let (xm, zm) = ((x0 + x1) / 2, (z0 + z1) / 2);
        let cell_of = |cx: i32, cz: i32| self.layout.column_hex(cx, cz);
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
        let mut found = Vec::new();
        self.visit_placed(low, high, |placed| found.push(placed.clone()));
        found
    }

    /// Whether a decoration's cell that collides stands at `(x, y, z)`
    /// ([`crate::block_kinds::collides`]): where nothing born may stand.
    pub(crate) fn decoration_collides(&self, x: i32, y: i32, z: i32) -> bool {
        let mut collides = false;
        self.visit_placed([x, z], [x, z], |placed| {
            let mut cells = placed.column(x, z);
            collides |= cells.any(|(at, cell)| at == y && crate::block_kinds::collides(cell.kind));
        });
        collides
    }

    /// The highest `y` a decoration's cell may hold in the block column `(x, z)`: the highest
    /// top of those whose footprints may reach it. A crown may stand over a column far lower
    /// than its origin's, so no bound over the column's own ground holds.
    fn decorations_top(&self, x: i32, z: i32) -> i32 {
        let mut top = i32::MIN;
        self.visit_placed([x, z], [x, z], |placed| {
            top = top.max(placed.origin[1] + placed.decoration.top());
        });
        top
    }

    /// Visits the decorations whose footprints may reach the box from `low` to `high` (block
    /// columns, both inclusive), in grid order, the props (data/harvest.yaml `props`,
    /// [`Decorations::props`]) first.
    fn visit_placed(&self, low: [i32; 2], high: [i32; 2], mut visit: impl FnMut(&Placed)) {
        let mut meets = |placed: &Placed| {
            let ([x0, z0], [x1, z1]) = placed.bounds();
            if x1 >= low[0] && x0 <= high[0] && z1 >= low[1] && z0 <= high[1] {
                visit(placed);
            }
        };
        if self.prop_reach != 0 && self.layer_services() {
            let reach = self.prop_reach;
            let square = spaced::Spaced::square_of;
            let (xs, zs) = (
                square(low[0].saturating_sub(reach))..=square(high[0].saturating_add(reach)),
                square(low[1].saturating_sub(reach))..=square(high[1].saturating_add(reach)),
            );
            for (at, row) in HarvestTable::builtin().props().iter().enumerate() {
                for gx in xs.clone() {
                    for gz in zs.clone() {
                        self.prop_square(at, row, gx, gz)
                            .iter()
                            .for_each(&mut meets);
                    }
                }
            }
        }
        if self.decorations.is_empty() {
            return;
        }
        // A square's spot lies DECOR_MARGIN to DECOR_GRID - 1 - DECOR_MARGIN into it and a
        // footprint within `reach` of its spot, so only these squares' may reach the box.
        let reach = self.reach;
        let first = |v: i32| v.saturating_sub(reach).saturating_add(DECOR_MARGIN);
        let last = |v: i32| v.saturating_add(reach).saturating_sub(DECOR_MARGIN);
        let square = |v: i32| v.div_euclid(DECOR_GRID);
        for gx in square(first(low[0]))..=square(last(high[0])) {
            for gz in square(first(low[1]))..=square(last(high[1])) {
                self.placed_kept(gx, gz).iter().for_each(&mut meets);
            }
        }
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
                let turns = (mix(c.seed ^ 0x7E) & 3) as u8;
                self.stand(x, z, chosen, turns, GrowthLevel::Ground)
            })
            .collect();
        self.prop_memo.put((at, gx, gz), Arc::clone(&placed));
        placed
    }

    /// The decorations whose footprints reach the box from `low` to `high` (block columns, both
    /// inclusive), in grid order.
    #[must_use]
    pub fn decorations_in(&self, low: [i32; 2], high: [i32; 2]) -> Vec<PlacedDecoration> {
        if let Some(sky) = self.sky.as_ref().filter(|_| self.islands()) {
            return (self.decor_in(sky, low, high).into_iter())
                .map(|placed| PlacedDecoration {
                    name: placed.decoration.name().to_owned(),
                    origin: placed.origin,
                    turns: placed.turns,
                })
                .collect();
        }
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

    /// The ground index of `hex` (module docs, step 1), from the table where it holds the hex.
    fn ground_of(&self, hex: Hex) -> Option<usize> {
        match self.zones.get(&hex) {
            Some(&ground) => ground,
            None => ground_in(&self.layout, &self.alternates, hex),
        }
    }

    /// The official biome path of the ground `ground`: its zone's, or its zone's f20 entry for an
    /// alternate ([`AdventureGround::grounds_of`]); none for a zone of trvd's own.
    pub(crate) fn ground_path(&self, ground: usize) -> Option<&'static str> {
        let host = self.hosts[ground];
        let official = self.recipe.zones[host].official?;
        if ground == host {
            return Some(&official.path);
        }
        let first = self.alternates[host].1.start;
        official.sub_biomes.get(ground - first).map(String::as_str)
    }

    /// The zone of `hex`.
    fn zone_of(&self, hex: Hex) -> Option<usize> {
        self.ground_of(hex).map(|ground| self.hosts[ground])
    }

    /// The zone of the block column `(x, z)`: its test point's, as the client lays it out, its
    /// borders warped ([`ZoneLayout::column_hex`]).
    #[must_use]
    pub fn zone_at(&self, x: i32, z: i32) -> Option<usize> {
        self.ground_at(x, z).map(|ground| self.hosts[ground])
    }

    /// The ground index of the block column `(x, z)` (module docs, step 1): its zone's, or an
    /// alternate's past the zones' indices. Its shape, row and plants are that ground's.
    pub(crate) fn ground_at(&self, x: i32, z: i32) -> Option<usize> {
        match self.naturals.get(x, z) {
            Some(natural) => natural.zone,
            None => self.ground_anew(x, z),
        }
    }

    /// The grounds beside the block column `(x, z)` within `within` blocks, each with its distance
    /// along the warped outline, as its blend reads them, and whether each is a sea's
    /// ([`shapes::Coast`]).
    #[cfg(test)]
    pub(crate) fn beside_at(&self, x: i32, z: i32, within: f64) -> Vec<(Option<usize>, f64, bool)> {
        let origin = column_origin(x, z);
        let sites = self.naturals.sites(origin, || self.sites(origin));
        let own = self.ground_anew(x, z);
        let beside = shapes::toolbox::borders::beside(self, &sites, x, z, own, within);
        beside
            .iter()
            .map(|(zone, d)| (zone, d, self.is_sea(zone)))
            .collect()
    }

    /// Whether `ground` is a sea's ([`shapes::Coast`]): off the layout, the sea's.
    pub(crate) fn is_sea(&self, ground: Option<usize>) -> bool {
        ground.is_none_or(|ground| self.shapes[ground].sea)
    }

    /// [`AdventureGround::ground_at`], worked out.
    fn ground_anew(&self, x: i32, z: i32) -> Option<usize> {
        self.ground_of(self.layout.column_hex(x, z))
    }

    /// The cells near the map column at `origin`: the hex its centre rounds to and the hexes of
    /// two rings around it, each with its ground index and its site.
    fn sites(&self, origin: [i32; 2]) -> Sites {
        self.site_hexes(origin).map(|hex| {
            let [sx, sz] = self.layout.site(hex);
            Site {
                zone: self.ground_of(hex),
                at: [f64::from(sx), f64::from(sz)],
            }
        })
    }

    /// The hexes of [`AdventureGround::sites`], in its order.
    fn site_hexes(&self, origin: [i32; 2]) -> [Hex; NEIGHBOURHOOD] {
        let half = COLUMN_EDGE / 2;
        let (cx, cz) = (
            origin[0].saturating_add(half),
            origin[1].saturating_add(half),
        );
        Hex::at(cx as f32, cz as f32, self.layout.hex_size()).within_two()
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

    /// The height field of the zone `zone` at `(x, z)`, before the blend ([`Shape::field`]);
    /// `inner` ([`inner`]) how far inside the zone. Off the layout, the plateau's base.
    fn field(&self, zone: Option<usize>, x: i32, z: i32, inner: f64) -> f64 {
        let Some(zone) = zone else {
            return f64::from(self.plateau_base);
        };
        let shape = &self.shapes[zone];
        match &shape.legacy {
            Some(legacy) => legacy.field(x, z, inner),
            None => shape.shape.field(x, z, inner),
        }
    }

    /// The blended height at `(x, z)` (module docs, step 2), before the plateau, the column's
    /// zone `zone`, and whether a flooding zone weighs in it.
    fn blended(&self, sites: &Sites, x: i32, z: i32, zone: Option<usize>) -> Blend {
        let near = Self::near(sites, x, z);
        // Each zone's field once: its cells share it, as they share its `inner`.
        let mut fields = [(None, 0.0); NEIGHBOURHOOD + 1];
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
        let floods = |zone: Option<usize>| zone.is_none_or(|zone| self.shapes[zone].floods);
        // The column's own zone weighs 1, the others by their distance along the warped outline
        // (design wg2 3.12, as the owner took wave 2's proposal).
        let reach_of =
            |zone: Option<usize>| zone.map_or(SHORE_BLEND, |zone| self.shapes[zone].reach);
        let spill_of = |zone: Option<usize>| zone.and_then(|zone| self.shapes[zone].spill);
        // A world's zones are of one family (or none): any of them gives its coast.
        let coast =
            (sites.iter()).find_map(|site| site.zone.and_then(|zone| self.shapes[zone].coast));
        let within = (sites.iter()).fold(reach_of(zone), |most, site| {
            let spill = spill_of(site.zone).map_or(0.0, |spill| spill.reach);
            most.max(reach_of(site.zone)).max(spill)
        });
        let within = within.max(coast.map_or(0.0, |coast| coast.reach));
        let beside = shapes::toolbox::borders::beside(self, sites, x, z, zone, within);
        let reaches = (beside.iter()).map(|(other, distance)| (distance, reach_of(other)));
        let blend = zone
            .map_or_else(shapes::Blend::default, |zone| self.shapes[zone].blend)
            .weights(reach_of(zone), reaches);
        // How far the nearest sea's outline lies, where the coast reaches: 0 in a sea.
        let shore = coast.and_then(|coast| {
            let shore = if self.is_sea(zone) {
                0.0
            } else {
                (beside.iter())
                    .filter(|&(other, _)| self.is_sea(other))
                    .fold(f64::INFINITY, |nearest, (_, distance)| {
                        nearest.min(distance)
                    })
            };
            (shore < coast.reach).then_some((coast, shore))
        });
        let mut field_of = |zone: Option<usize>| {
            let fallen = shore.zip(zone).and_then(|((coast, shore), zone)| {
                let shape = &self.shapes[zone];
                let kept = coast.kept(shape.keep?, shore);
                shape.shape.fallen(x, z, kept)
            });
            fallen.unwrap_or_else(|| field_of(zone))
        };
        let (mut sum, mut weights, mut sea) = (field_of(zone), 1.0, floods(zone));
        for ((other, _), &weight) in beside.iter().zip(&blend) {
            if weight > 0.0 {
                sum += weight * field_of(other);
                weights += weight;
                sea |= floods(other);
            }
        }
        // A zone beside whose liquid reaches this far out of it (the Sea of Regret's painwater).
        let spill = (beside.iter())
            .find_map(|(other, distance)| spill_of(other).filter(|spill| distance < spill.reach));
        Blend {
            height: sum / weights,
            sea,
            spill,
        }
    }

    /// The water's top of a column of the zone `zone` whose blend and settle give it `wet`: its
    /// shape's liquid's where it has one, else the sea's where the zone floods
    /// ([`Shape::floods`]) or a flooding zone weighs in the blend, else [`DRY`]. Off the zones'
    /// layout, the sea's. OBSERVED, the adventure worlds' capture: across the Lost Isles' borders
    /// the land's ground holds water as often as the isles' beside it, and water stands against
    /// no dry ground there.
    fn water_of(&self, zone: Option<usize>, wet: Wet) -> i32 {
        let floods = zone.is_none_or(|zone| self.shapes[zone].floods);
        wet.liquid
            .map(|(top, _)| top)
            .unwrap_or(if floods || wet.sea {
                self.sea_level()
            } else {
                DRY
            })
    }

    /// The plateau's weight at the block column `(x, z)`: 0 within its radius, 1 past its ramp.
    fn plateau_weight(&self, x: i32, z: i32) -> f64 {
        let (dx, dz) = (
            f64::from(x) + 0.5 - self.spawn[0],
            f64::from(z) + 0.5 - self.spawn[1],
        );
        let away = (dx * dx + dz * dz).sqrt();
        smoothstep((away - PLATEAU_RADIUS) / PLATEAU_RAMP)
    }

    /// The blended height `blended` at `(x, z)` flattened toward the plateau's base (module docs,
    /// step 3), and the plateau's weight there.
    fn flattened(&self, x: i32, z: i32, blended: f64) -> (f64, f64) {
        let plateau = f64::from(self.plateau_base);
        let s = self.plateau_weight(x, z);
        (plateau + s * (blended - plateau), s)
    }

    /// The height at `(x, z)` from the blended height `blended`: flat around the spawn (module
    /// docs, step 3), within [`MIN_GROUND`] and [`MAX_GROUND`].
    fn with_plateau(&self, x: i32, z: i32, blended: f64) -> i32 {
        let (height, _) = self.flattened(x, z, blended);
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
        let natural = self.natural_at(x, z);
        self.padded(x, z, &natural).floor
    }

    /// The top of the water over the block column `(x, z)`: its shape's own water's (a lake, a
    /// river), the sea's ([`AdventureGround::sea_level`]), where its zone floods or a flooding
    /// zone's field reaches, else [`DRY`]; the column holds water where its ground lies under it.
    /// Another liquid's column (a shape's lava, plasma or chocolate) is dry here:
    /// `AdventureGround::liquid_top` has it.
    #[must_use]
    pub fn water_top(&self, x: i32, z: i32) -> i32 {
        match self.liquid_top(x, z) {
            Some((top, LiquidKind::Water)) => top,
            _ => DRY,
        }
    }

    /// The top and kind of the liquid over the block column `(x, z)`'s natural ground, none where
    /// it holds none (design wg2 3.7): [`AdventureGround::water_top`]'s water, or its shape's
    /// liquid. The column holds it where its ground lies under the top, and where the top is its
    /// height and its top cell the liquid's (a flush one, [`Layers::flush`]); a planner may read
    /// it, as it reads the `Natural` alone. In the Sky Realm, the sea's.
    pub(crate) fn liquid_top(&self, x: i32, z: i32) -> Option<(i32, LiquidKind)> {
        if self.sky.is_some() {
            return Some((self.sea_level(), LiquidKind::Water));
        }
        self.liquid_of(&self.natural_at(x, z))
    }

    /// The liquid's top and kind over a column whose blend and settle give it `natural`.
    fn liquid_of(&self, natural: &Natural) -> Option<(i32, LiquidKind)> {
        let top = self.water_of(natural.zone, natural.wet);
        let kind = natural
            .wet
            .liquid
            .map_or(LiquidKind::Water, |(_, kind)| kind);
        (top != DRY).then_some((top, kind))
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
    /// kept: the blend, flattened toward the plateau, then settled by its warped zone's shape
    /// ([`Shape::settle`]).
    fn natural_of(&self, sites: &Sites, x: i32, z: i32) -> Natural {
        let zone = self.ground_anew(x, z);
        let blend = self.blended(sites, x, z, zone);
        let natural = if self.legacy_of(zone).is_some() {
            Natural {
                zone,
                height: self.with_plateau(x, z, blend.height),
                wet: Wet {
                    liquid: None,
                    under: None,
                    sea: blend.sea,
                },
                extra: 0,
            }
        } else {
            let (flat, weight) = self.flattened(x, z, blend.height);
            let at = SettleAt::new(
                GroundCtx::new(self, zone),
                Some(sites),
                [x, z],
                flat,
                weight,
            );
            let shape = self.shape_of(zone);
            let settled = shape.settle(&at);
            let height = settled.height.clamp(shape.lowest(), MAX_GROUND);
            // Its own second liquid, else a neighbour's that reaches under its own.
            let under = (shape.under(&at, &settled))
                .or_else(|| (blend.spill?).under(height, settled.liquid));
            Natural {
                zone,
                height,
                wet: Wet {
                    liquid: settled.liquid,
                    under,
                    sea: blend.sea,
                },
                extra: settled.extra,
            }
        };
        self.naturals.put(x, z, natural);
        natural
    }

    /// The ground's height at the block column `(x, z)` before the dungeons' floors, as planners
    /// read it ([`AdventureGround::levels_planned`]).
    fn unpadded_height(&self, x: i32, z: i32) -> i32 {
        self.levels_planned(x, z).base
    }

    /// Whether the block column `(x, z)`'s natural ground lies on the shore or under a liquid, of
    /// any kind ([`AdventureGround::liquid_top`]).
    fn wet(&self, x: i32, z: i32) -> bool {
        let natural = self.natural_at(x, z);
        (self.liquid_of(&natural)).is_some_and(|(top, _)| natural.height <= top + 1)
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
        let zone = natural.zone;
        let shape = self.shape_of(zone);
        let pad = self.padded(x, z, &natural);
        let height = pad.floor;
        heights.at.insert((x, z), (height, natural.wet));
        // A flush liquid is the column's own top cell (neon's plasma): a floor that moves the
        // column takes it, as the official's lots and dungeons replace channel cells.
        let flush = (natural.wet.liquid).is_some_and(|(top, _)| top == natural.height);
        let water = if flush && height != natural.height {
            DRY
        } else {
            self.water_of(zone, natural.wet)
        };
        let bedrock = zone.map_or_else(Default::default, |zone| self.shapes[zone].bedrock);
        let (caves, mut shaft) = self.caves_of(heights, samples, x, z);
        let bare = self.near_dungeon(x, z);
        let cleared = bare || self.lot_of(x, z).is_some();
        if cleared {
            // No cave opens a dungeon's ground.
            shaft = height + 1;
        }
        let legacy = self.legacy_of(zone);
        let mut at = ComposeAt {
            x,
            z,
            natural,
            height,
            upper: (pad.level == Level::Upper).then_some(pad),
            water,
            cleared,
            heights,
        };
        let mut layers = match legacy {
            Some(legacy) => legacy.compose(&mut at),
            None => shape.compose(&mut at),
        };
        if layers.bands.iter().any(Option::is_some) {
            layers.clip_bands(height - shape.min_roof(), cleared);
        }
        layers.liquid = natural
            .wet
            .liquid
            .map_or(LiquidKind::Water, |(_, kind)| kind);
        layers.under = natural.wet.under;
        let bare_top = layers.plantless || layers.flush();
        let plant =
            if shaft <= height || cleared || bare_top || height < water.max(self.sea_level()) {
                None
            } else {
                self.small_plant_at(x, z, zone, height, Level::Base)
            };
        let two_levels = legacy.is_none() && shape.upper(&natural).is_some();
        if two_levels && !cleared {
            layers.upper_plant = (layers.upper_top())
                .filter(|&top| top >= water)
                .and_then(|top| self.small_plant_at(x, z, zone, top, Level::Upper));
        }
        layers.seal();
        Profile {
            height,
            layers,
            two_levels,
            deep_floor: bedrock.deep(self.seed, x, z),
            plant,
            caves,
            shaft,
            bare,
            water,
        }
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
        let zone = self.ground_at(x, z);
        let water = self.water_of(zone, wet);
        let mut caves = CaveColumn {
            radius: 0.0,
            height,
            allowed: false,
            roof: CAVE_ROOF,
        };
        if let Some(radius) = zone.map(|zone| self.shapes[zone].tunnels)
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
    /// cave region, fading below [`CAVE_ABOVE_SEA`] over the sea's level; 0 where caves may not run.
    fn cave_radius(&self, radius: f64, x: i32, z: i32, height: i32, water: i32) -> f64 {
        if radius <= 0.0 || !self.caves_allowed(x, z, height, water) {
            return 0.0;
        }
        let least = self.sea_level() + CAVE_ABOVE_SEA;
        let high = smoothstep(f64::from(height - least) / 8.0);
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

    /// The `y` of a floor node's seed under the block column `(x, z)`: one of its covered floors
    /// ([`AdventureGround::cave_floors`]) within `kind`'s heights, `draw` choosing among them;
    /// none in a lot.
    fn floor_seat(&self, kind: &NodeKind, draw: u64, x: i32, z: i32) -> Option<i32> {
        let profile = self.profile_alone(x, z);
        let fits = |y: &i32| {
            kind.heights
                .is_none_or(|[low, high]| (low..high).contains(y))
        };
        let floors: Vec<i32> = (self.cave_floors(&profile, x, z).into_iter())
            .filter(fits)
            .collect();
        if floors.is_empty() || self.cleared(x, z) {
            return None;
        }
        // A few dozen floors at most: the conversions are exact.
        Some(floors[(draw % floors.len() as u64) as usize])
    }

    /// Whether the cell `(x, y, z)` under the surface of the column `profile` is covered air: a
    /// cave's or a void band's ([`shapes::Band`]); not a liquid band's.
    fn covered(samples: &mut Samples<'_>, profile: &Profile, x: i32, y: i32, z: i32) -> bool {
        profile.layers.band_air(y) || Self::carved(samples, &profile.caves, x, y, z)
    }

    /// Whether the caves and the ore may change the cell at `y`, at or under the top of the column
    /// `profile`: within [`AdventureGround::under_reach`] of its top, or in a void band or as far
    /// under it as a floor node sinks, at any depth.
    fn digs(&self, profile: &Profile, y: i32) -> bool {
        // How far a floor node sinks under its seed, its seed's cell included.
        let sink = self.under_reach - CAVE_DEPTH;
        profile.height - y <= self.under_reach
            || (profile.layers.air_bands())
                .any(|band| (i32::from(band.low) - sink..=i32::from(band.high)).contains(&y))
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
    /// cell floats. On an upper level ([`Profile::two_levels`]) the nodes seeded on its top do
    /// the same over it, and sink into its run as into the ground (design wg2 3.6).
    fn ore_above(
        &self,
        surface: &[Arc<OreNode>],
        profile: &Profile,
        x: i32,
        y: i32,
        z: i32,
    ) -> Option<Cell> {
        let height = profile.height;
        // Nothing stands on a flush liquid (neon's plasma), ore neither.
        let over_floor = y > height.max(profile.water)
            && y <= height + self.ore_rise
            && profile.shaft > height
            && !profile.layers.flush();
        if over_floor {
            let found = Self::ore_over(surface, |_| true, height, x, y, z);
            if found.is_some() || !profile.two_levels {
                return found;
            }
        }
        if !profile.two_levels {
            return None;
        }
        profile.layers.levels().find_map(|(low, top)| {
            let seeded = |node: &OreNode| node.seed[1] == top;
            if (low..=top).contains(&y) {
                let mut sunk = surface.iter().filter(|node| seeded(node));
                return sunk.find_map(|node| node.at(x, y, z)).map(ore_cell);
            }
            let over = y > top.max(profile.water) && y <= top + self.ore_rise;
            over.then(|| Self::ore_over(surface, seeded, top, x, y, z))
                .flatten()
        })
    }

    /// The ore of the first of `nodes` that `counts` and that holds `(x, y, z)`, `y` over a top at
    /// `top`: where it hangs, or every cell under it down to the top holds a counted node's.
    fn ore_over(
        nodes: &[Arc<OreNode>],
        counts: impl Fn(&OreNode) -> bool,
        top: i32,
        x: i32,
        y: i32,
        z: i32,
    ) -> Option<Cell> {
        let counted = || nodes.iter().filter(|node| counts(node));
        let node = counted().find(|node| node.at(x, y, z).is_some())?;
        let held = |at: i32| counted().any(|node| node.at(x, at, z).is_some());
        if !node.hang && !(top + 1..y).all(held) {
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
        (self.dug(profile, samples, nodes, x, y, z)).unwrap_or_else(|| profile.cell(y))
    }

    /// What the caves and the ore make of the cell `(x, y, z)` under or at the surface of the
    /// column `profile` where they change its ground's cell: the cave's air, the ore, the soil
    /// under a node; `None` where its ground's cell stays.
    fn dug(
        &self,
        profile: &Profile,
        samples: &mut Samples<'_>,
        nodes: &Nodes,
        x: i32,
        y: i32,
        z: i32,
    ) -> Option<Cell> {
        if y > profile.height || !self.digs(profile, y) {
            return None;
        }
        if y >= profile.shaft {
            return Some(AIR_CELL);
        }
        // A liquid band's cells stay as they are: no ore fills its liquid or the air over it; nor
        // a flush liquid's top cell.
        let flush_top = y == profile.height && profile.layers.flush();
        if profile.bare || profile.layers.in_liquid_band(y) || flush_top {
            return None;
        }
        if Self::covered(samples, profile, x, y, z) {
            let ore = Self::floor_ore(&nodes.floors, profile, samples, x, y, z);
            return Some(ore.unwrap_or(CAVE_AIR));
        }
        if y < 4 {
            return None;
        }
        // A surface node sinks into the ground, its surface cell included; a floor node into its
        // floor, never above its seed's layer.
        let floor = || {
            (nodes.floors.iter()).find_map(|node| node.at(x, y, z).filter(|_| y <= node.seed[1]))
        };
        let ore = ore_of(&nodes.surface, x, y, z).or_else(floor);
        if let Some(value) = ore {
            return Some(ore_cell(value));
        }
        // Grass under a surface node's ore shows its soil (OBSERVED: dirt under 76 % of the
        // official nodes' lowest cells, grass under 6 %).
        let covered = y == profile.height
            && profile.cell(y).kind == GRASS_KIND
            && !self.cleared(x, z)
            && self
                .ore_above(&nodes.surface, profile, x, y + 1, z)
                .is_some();
        covered.then_some(profile.layers.soil)
    }

    /// The plant above the block column `(x, z)` of the zone `zone` on `level`, whose top lies at
    /// `height` out of the water and off the shore (module docs, step 5): its shape's plants of
    /// that level ([`Shape::plants`]), else its row's on any level.
    fn small_plant_at(
        &self,
        x: i32,
        z: i32,
        zone: Option<usize>,
        height: i32,
        level: Level,
    ) -> Option<(Cell, &'static Plant)> {
        if height + 1 >= 256 {
            return None;
        }
        let zone = zone?;
        let row: &'static [Plant] = &self.rows[zone].plants;
        let plants = match &self.shapes[zone].legacy {
            Some(_) => row,
            None => self.shapes[zone].shape.plants(level).unwrap_or(row),
        };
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
        // The upper level's draw its own, so the two levels' plants stand apart.
        let salt = match level {
            Level::Base => 0x9_1A47,
            Level::Upper => 0x9_1A48,
        };
        decorations::plant_of(
            plants,
            mix(self.seed ^ mix(salt ^ mix((x as u64) ^ mix(z as u64)))),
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
            // A carve's air inside the ground, at any level, is covered.
            if cell.kind == 0 && self.inside(x, y, z) {
                return CAVE_AIR;
            }
            return cell;
        }
        let mut profile = self.profile_alone(x, z);
        if let Some(pool) = self.pool_cell(&profile, x, y, z) {
            return pool;
        }
        if y <= profile.height {
            if self.roots(&profile, y)
                && let Some(root) =
                    Self::decoration_cell(&self.placed_near([x, z], [x, z]), x, y, z)
            {
                return root;
            }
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
        // Over the ore's reach and the decorations' cells, its levels as they stand before a
        // decoration clears one (an upper growth's cells stand over them); under that, without
        // the levels the decorations clear.
        let above = y > profile.top_level() + self.ore_rise && y > self.decorations_top(x, z);
        let (mut near, mut cleared) = (None, false);
        if !above && profile.layers.levels().next().is_some() {
            let placed = self.placed_near([x, z], [x, z]);
            cleared = Self::clear_levels(&placed, &mut profile, x, z);
            near = Some(placed);
        }
        let cell = profile.cell(y);
        let floor = profile.height.max(profile.water);
        if y <= floor {
            return self.under_solid(cell, || {
                (self.lot_cell(x, y + 1, z)).or_else(|| self.dungeon_cell(x, y + 1, z))
            });
        }
        // A wild plant (one standing on something where a decoration cleared the column's
        // level), else a liquid settled at generation, else the column's own cell.
        let plant = |placed: &[Placed]| {
            (self.harvest_cell(x, y, z, false))
                .filter(|_| !cleared || Self::stands(placed, &profile, [x, y, z]))
                .or_else(|| {
                    let overlay = self.overlay(column_origin(x, z))?;
                    Self::overlaid(&profile, y).then(|| overlay.cell(x, y, z))?
                })
                .unwrap_or(cell)
        };
        if above && !self.lifting {
            return plant(&[]);
        }
        // A decoration's cell first, then an air current over its source, then a surface node's
        // ore, then a harvest layer's plant.
        let placed = near.unwrap_or_else(|| self.placed_near([x, z], [x, z]));
        (!above)
            .then(|| Self::decoration_cell(&placed, x, y, z))
            .flatten()
            .or_else(|| self.current(&placed, floor, x, y, z))
            .or_else(|| {
                if above || self.cleared(x, z) {
                    return None;
                }
                let nodes = self.ore_nodes([x, z], [x, z]);
                self.ore_above(&nodes.surface, &profile, x, y, z)
            })
            .unwrap_or_else(|| plant(&placed))
    }

    /// Clears from `profile`, the block column `(x, z)`'s, the level runs (a canopy, a plate) a
    /// decoration of `placed` standing on the floor meets with its cells' span there: the
    /// official forest holds no canopy in a tree's columns (OBSERVED, dinosaur_forest_01: of the
    /// columns whose tree cells reach its canopy's cells, 1.5 % hold canopy between their lowest
    /// and highest tree cell, and the holes the air trees leave are their footprints, 101 to 300
    /// columns). Whether it cleared one.
    fn clear_levels(placed: &[Placed], profile: &mut Profile, x: i32, z: i32) -> bool {
        if profile.layers.levels().next().is_none() {
            return false;
        }
        let mut cleared = false;
        for (low, high) in placed.iter().filter_map(|placed| placed.clears(x, z)) {
            cleared |= profile.layers.clear_levels(low, high);
        }
        cleared
    }

    /// Whether a cell at `[x, y, z]` of the column of `profile` stands on something: a cell of
    /// the column's own under it, or a decoration's of `placed`.
    fn stands(placed: &[Placed], profile: &Profile, [x, y, z]: [i32; 3]) -> bool {
        profile.cell(y - 1) != AIR_CELL || Self::decoration_cell(placed, x, y - 1, z).is_some()
    }

    /// The liquids settled at generation over the map column at `origin` (design wg2 3.10): the
    /// overlays of the shapes of the zones near it, the lowest zone's cell where two settled one
    /// in the same place; kept for the next reads.
    fn overlay(&self, origin: [i32; 2]) -> Option<Arc<Overlay>> {
        let key = (origin[0], origin[1]);
        if let Some(kept) = self.overlays.get(&key) {
            return kept;
        }
        let sites = self.naturals.sites(origin, || self.sites(origin));
        let mut zones: Vec<usize> = sites.iter().filter_map(|site| site.zone).collect();
        zones.sort_unstable();
        zones.dedup();
        let mut made: Vec<Arc<Overlay>> = (zones.into_iter())
            .filter(|&zone| self.shapes[zone].legacy.is_none())
            .filter_map(|zone| {
                let ctx = GroundCtx::new(self, Some(zone));
                self.shapes[zone].shape.overlay(origin, &ctx)
            })
            .collect();
        let overlay = match made.len() {
            0 | 1 => made.pop(),
            _ => Some(Arc::new(Overlay::merged(&made))),
        };
        self.overlays.put(key, overlay.clone());
        overlay
    }

    /// Whether a decoration's cell at `y` of the column of `profile` stands in its ground as a
    /// root: at or under its height, over [`ROOTS_FLOOR`] and within the deepest roots' depth of
    /// the top, so that a cell read alone finds it as the column does. The official stamper
    /// writes a blueprint's cells under its origin into the ground (OBSERVED: the median
    /// decoration of spires01, neoncity01 and highlands02 stands 5 or 6 blocks into it, 62 to 87 %
    /// of them 2 or more).
    fn roots(&self, profile: &Profile, y: i32) -> bool {
        y > ROOTS_FLOOR && y <= profile.height && y > profile.height - self.sink
    }

    /// The air current at `(x, y, z)` over an updraft source of `placed`, where one rises there:
    /// [`sky::lift`] over the column's cells of `placed` above `floor`, the first's where two meet,
    /// as [`AdventureGround::column`] lifts them.
    fn current(&self, placed: &[Placed], floor: i32, x: i32, y: i32, z: i32) -> Option<Cell> {
        let held = (placed.iter()).flat_map(|placed| placed.column(x, z));
        let mut cells: Vec<(i32, Cell)> = Vec::new();
        for (at, cell) in held.filter(|&(at, _)| at > floor && at < 256) {
            if !cells.iter().any(|&(y, _)| y == at) {
                cells.push((at, cell));
            }
        }
        if !self.lifting || !cells.iter().any(|&(at, cell)| at < y && sky::lifts(cell)) {
            return None;
        }
        cells.sort_unstable_by_key(|&(at, _)| at);
        sky::lift(&mut cells);
        (cells.into_iter())
            .find_map(|(at, cell)| (at == y && cell.kind == sky::AIR_CURRENT).then_some(cell))
    }

    /// The cell the first of `placed` with one at `(x, y, z)` holds there.
    fn decoration_cell(placed: &[Placed], x: i32, y: i32, z: i32) -> Option<Cell> {
        placed.iter().find_map(|placed| {
            placed
                .column(x, z)
                .find_map(|(at, cell)| (at == y).then_some(cell))
        })
    }

    /// Whether an overlay's cell at `y` takes the place of the column `profile`'s own: in its air
    /// over its ground and its liquid, out of its runs.
    fn overlaid(profile: &Profile, y: i32) -> bool {
        y > profile.height.max(profile.water) && y < 256 && !profile.layers.in_add(y)
    }

    /// The ground with the land world's fishing pools `pools` laid ([`pools`]) where its layer
    /// services run; the Sky Realm's are its water's ([`sky::water`]).
    #[must_use]
    pub fn with_pools(mut self, pools: pools::LandPools) -> Self {
        if self.layer_services() {
            self.pools = Some(Arc::new(pools));
            self.isles = self.isles.clone();
        }
        self
    }

    /// The fishing pools ([`pools`]) in the box from `low` to `high` (block columns, both
    /// inclusive).
    #[must_use]
    pub fn pools_in(&self, low: [i32; 2], high: [i32; 2]) -> Vec<pools::Pool> {
        match &self.pools {
            Some(pools) if self.layer_services() => {
                pools.laid_in(self, u64::from(self.world.seed), low, high)
            }
            _ => Vec::new(),
        }
    }

    /// The fishing pool's cell at `(x, y, z)`, `profile` its column's, if one stands there: only
    /// a surface cell of a liquid its zone lays pools in looks for one.
    fn pool_cell(&self, profile: &Profile, x: i32, y: i32, z: i32) -> Option<Cell> {
        let pools = self.pools.as_ref()?;
        let zone = &self.recipe.zones[self.zone_at(x, z)?];
        let kind = profile.cell(y).kind;
        let liquids = pools.liquids(&zone.layers);
        if !liquids.iter().any(|liquid| liquid.still() == kind) || profile.cell(y + 1).kind != 0 {
            return None;
        }
        let laid = self.pools_in([x, z], [x, z]);
        laid.into_iter()
            .find(|pool| pool.at[1] == y)
            .map(|pool| pool.cell)
    }

    /// Whether a fishing pool may stand on the block column `(x, z)`: off the spawn's plateau, a
    /// lot and a dungeon's ground.
    fn pool_ground(&self, x: i32, z: i32) -> bool {
        let (dx, dz) = (
            f64::from(x) + 0.5 - self.spawn[0],
            f64::from(z) + 0.5 - self.spawn[1],
        );
        let clear = PLATEAU_RADIUS + PLATEAU_RAMP;
        dx * dx + dz * dz > clear * clear && !self.cleared(x, z)
    }

    /// The cell of the harvest layers' plant at `(x, y, z)`, in a cave's covered air when `cave`,
    /// if one stands there.
    fn harvest_cell(&self, x: i32, y: i32, z: i32, cave: bool) -> Option<Cell> {
        if !self.layer_services() {
            return None;
        }
        let grown = self.harvest.grown_in(self, [x, z], [x, z]);
        let plant = grown.iter().find(|g| g.at == [x, y, z] && g.cave == cave)?;
        plant.cell()
    }

    /// Whether the cell `(x, y, z)` lies inside the ground at any level ([`Profile::inside`]).
    fn inside(&self, x: i32, y: i32, z: i32) -> bool {
        y <= self.height(x, z)
            || self.levels_planned(x, z).upper.is_some() && self.profile_alone(x, z).inside(y)
    }

    /// The harvest layers' plants ([`harvest`]) in the box from `low` to `high` (block columns,
    /// both inclusive), whatever covers them.
    #[must_use]
    pub fn harvest_in(&self, low: [i32; 2], high: [i32; 2]) -> Vec<Grown> {
        if !self.layer_services() {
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
        if !self.layer_services() || !(0..256).contains(&y) {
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
        // The sky's decorations carry no plant's body.
        if self.sky.is_some() {
            return None;
        }
        let placed = self.placed_near([x, z], [x, z]);
        let shown = placed.iter().find_map(|placed| {
            placed.column(x, z).find(|&(at, _)| at == y)?;
            Some(placed)
        })?;
        decorations::body_prefab(shown.body(x, y, z)?).map(str::to_owned)
    }

    /// Whether the cell at `(x, y, z)` holds a block: the ground's and the decorations' do, the
    /// liquids ([`crate::block_kinds::liquid`]: water, lava, plasma, chocolate and the rest), the
    /// air and the air currents do not.
    #[must_use]
    pub fn solid(&self, x: i32, y: i32, z: i32) -> bool {
        if !(0..256).contains(&y) {
            return false;
        }
        holds_block(self.cell(x, y, z))
    }

    /// The highest `y` holding a block at the block column `(x, z)` ([`AdventureGround::solid`]):
    /// the ground's surface, or a decoration's cell above it.
    #[must_use]
    pub fn top_solid(&self, x: i32, z: i32) -> i32 {
        if let Some(sky) = &self.sky {
            return self.sky_made(sky, x, z).top_solid();
        }
        let profile = self.profile_alone(x, z);
        // A cave open to the sky: the ground's top lies under its shaft; a flush liquid's top
        // cell holds no block.
        let flush = profile.layers.flush() && profile.shaft > profile.height;
        let mut height = profile.shaft - 1 - i32::from(flush);
        let floor = profile.height.max(profile.water);
        let surface = self.ore_nodes([x, z], [x, z]).surface;
        // A surface node's ore over the ground, an upper level's too (in a shaft, the cave's air
        // wins).
        if let Some(y) = (profile.height + 1..=profile.top_level() + self.ore_rise)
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
            if cell.is_some_and(holds_block) {
                solid.push(y);
            } else {
                air.insert(y);
            }
        }
        while air.contains(&height) {
            height -= 1;
        }
        let mut height = solid.into_iter().fold(height, i32::max);
        if let Some(high) = profile.layers.highest_add() {
            height = height.max(high);
        }
        self.placed_near([x, z], [x, z])
            .iter()
            .flat_map(|placed| placed.column(x, z).collect::<Vec<_>>())
            .filter(|&(y, cell)| y > floor && y < 256 && !crate::block_kinds::liquid(cell.kind))
            .fold(height, |height, (y, _)| height.max(y))
    }

    /// The surface cell of the block column `(x, z)`: its zone's biome's, its sub-biome's, or the
    /// shore's sand.
    #[must_use]
    pub fn surface(&self, x: i32, z: i32) -> Cell {
        if let Some(sky) = &self.sky {
            let made = self.sky_made(sky, x, z);
            return made.cell(made.top_solid());
        }
        let layers = self.profile_alone(x, z).layers;
        layers.top.unwrap_or(layers.surface)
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
    /// [`ColumnData::generated`] with the template's fixed parts and its tint.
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
        // The caves' air and the ore under each surface, and in and under its void bands.
        let nodes = self.ore_nodes(origin, top);
        let sink = self.under_reach - CAVE_DEPTH;
        let mut below: PointMap<(usize, usize, i32), Cell> = PointMap::default();
        for x in 0..edge {
            for z in 0..edge {
                let profile = &profiles[x * edge + z];
                let (wx, wz) = (origin[0] + x as i32, origin[1] + z as i32);
                let bands = profile.layers.air_bands();
                let lowest = (bands.map(|band| i32::from(band.low) - sink))
                    .fold(profile.height - self.under_reach, i32::min)
                    .max(4);
                for y in lowest..=profile.height {
                    if let Some(cell) = self.dug(profile, &mut samples, &nodes, wx, y, wz) {
                        below.insert((x, z, y), cell);
                    }
                }
            }
        }
        // The decorations' cells in the column's air, the first one's where two meet, and their
        // roots in its ground.
        let mut grown: PointMap<(usize, usize, i32), Cell> = PointMap::default();
        let mut rooted: PointMap<(usize, usize, i32), Cell> = PointMap::default();
        let mut harvested = Vec::new();
        let mut sources = Vec::new();
        let near = self.placed_near(origin, top);
        for placed in &near {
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
                            if sky::lifts(cell) {
                                sources.push((key.0, key.1));
                            }
                        } else if self.roots(profile, y) && !rooted.contains_key(&key) {
                            rooted.insert(key, cell);
                        }
                    }
                }
            }
        }
        // The level runs the decorations standing on the floor clear.
        let mut cleared = vec![false; edge * edge];
        for x in 0..edge {
            for z in 0..edge {
                let (wx, wz) = (origin[0] + x as i32, origin[1] + z as i32);
                let profile = &mut profiles[x * edge + z];
                cleared[x * edge + z] = Self::clear_levels(&near, profile, wx, wz);
            }
        }
        // The air currents over the decorations' updraft sources.
        sources.sort_unstable();
        sources.dedup();
        for (x, z) in sources {
            let profile = &profiles[x * edge + z];
            let floor = profile.height.max(profile.water);
            let held = (floor + 1..256).filter_map(|y| Some((y, *grown.get(&(x, z, y))?)));
            let mut cells: Vec<(i32, Cell)> = held.collect();
            sky::lift(&mut cells);
            for (y, cell) in cells {
                if cell.kind == sky::AIR_CURRENT && !grown.contains_key(&(x, z, y)) {
                    grown.insert((x, z, y), cell);
                    harvested.push(((x, z, y), PLANT_BODY.to_vec()));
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
                // Over the ground and on and in an upper level's run.
                for y in profile.height + 1..=profile.top_level() + self.ore_rise {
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
            let under = || {
                below
                    .get(&key)
                    .copied()
                    .unwrap_or_else(|| profile.cell(key.2))
            };
            if plant.cave && under() == CAVE_AIR && !rooted.contains_key(&key) {
                below.insert(key, cell);
            } else if !plant.cave
                && plant.at[1] > profile.height.max(profile.water)
                && !grown.contains_key(&key)
                && (!cleared[x * edge + z] || Self::stands(&near, profile, plant.at))
            {
                grown.insert(key, cell);
            } else {
                continue;
            }
            harvested.push((key, body));
        }
        // The liquids settled at generation in the air left over the ground (design wg2 3.10).
        if let Some(overlay) = self.overlay(origin) {
            for &([wx, y, wz], cell) in &overlay.cells {
                let (x, z) = (wx - origin[0], wz - origin[1]);
                if !(0..COLUMN_EDGE).contains(&x) || !(0..COLUMN_EDGE).contains(&z) {
                    continue;
                }
                // Within the column: the conversions are exact.
                let key = (x as usize, z as usize, y);
                let profile = &profiles[key.0 * edge + key.1];
                if Self::overlaid(profile, y) && !grown.contains_key(&key) {
                    grown.insert(key, cell);
                }
            }
        }
        // The fishing pools in the liquids' surfaces ([`pools`]), over whatever stood there.
        for pool in self.pools_in(origin, top) {
            // Within the column: the conversions are exact.
            let (x, z) = (
                (pool.at[0] - origin[0]) as usize,
                (pool.at[2] - origin[1]) as usize,
            );
            let key = (x, z, pool.at[1]);
            if key.2 > profiles[x * edge + z].height {
                grown.insert(key, pool.cell);
            } else {
                rooted.insert(key, pool.cell);
            }
            harvested.retain(|(at, _)| *at != key);
            harvested.push((key, pool.body.to_vec()));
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
                        let inside = profiles[x * edge + z].inside(y);
                        let air = if inside { CAVE_AIR } else { AIR_CELL };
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
                    let profile = &profiles[x * edge + z];
                    for (y, cell) in cells {
                        let air = if profile.inside(y) {
                            CAVE_AIR
                        } else {
                            AIR_CELL
                        };
                        built.insert((x, z, y), cell.unwrap_or(air));
                    }
                    carried.extend(records.into_iter().map(|(y, body)| ((x, z, y), body)));
                }
            }
        }
        let in_lot = self.lot_of(origin[0], origin[1]).is_some();
        // The highest cell that may hold a block: a profile's water, plant, runs or upper level's
        // plant, or a cell put over it. A lot's base lies under its floor, the surface.
        let mut highest = 0;
        for profile in &profiles {
            highest = highest.max(profile.height.max(profile.water) + 1);
            highest = highest.max(profile.layers.highest_add().unwrap_or(0));
            if profile.layers.upper_plant.is_some()
                && let Some(top) = profile.layers.upper_top()
            {
                highest = highest.max(top + 1);
            }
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
                } else if let Some(root) = rooted.get(&(x, z, y)) {
                    Some(root)
                } else if self.digs(profile, y) {
                    below.get(&(x, z, y))
                } else {
                    None
                };
                let cell = held.copied().unwrap_or_else(|| profile.cell(y));
                self.under_solid(cell, || {
                    let lot = in_lot.then(|| self.lot_cell(wx, y + 1, wz)).flatten();
                    lot.or_else(|| built.get(&(x, z, y + 1)).copied())
                })
            },
        )?;
        // A block entity on every plant a decoration, ore or dungeon left, on every model cell of
        // a run that holds its cell (the Everdark's spikes) and on every dungeon cell that carries
        // one.
        let mut plants = Vec::new();
        for x in 0..edge {
            for z in 0..edge {
                let profile = &profiles[x * edge + z];
                let (wx, wz) = (origin[0] + x as i32, origin[1] + z as i32);
                let models = (profile.layers.adds.iter().flatten()).filter(|add| add.models);
                for y in models.flat_map(Add::held) {
                    let key = (x, z, y);
                    let lot = in_lot && self.lot_cell(wx, y, wz).is_some();
                    if !lot && !grown.contains_key(&key) && !built.contains_key(&key) {
                        plants.push((key, PLANT_BODY.to_vec()));
                    }
                }
                let upper = profile.layers.upper_top().map(|top| top + 1);
                let on_floor = profile.plant.map(|(_, plant)| (profile.height + 1, plant));
                let on_upper =
                    (profile.layers.upper_plant.zip(upper)).map(|((_, plant), y)| (y, plant));
                for (y, plant) in on_floor.into_iter().chain(on_upper) {
                    if y <= profile.water
                        || grown.contains_key(&(x, z, y))
                        || built.contains_key(&(x, z, y))
                    {
                        continue;
                    }
                    plants.push(((x, z, y), plant.body()));
                }
            }
        }
        let harvested = harvested
            .into_iter()
            .filter(|(key, _)| !built.contains_key(key));
        column.set_block_entities(plants.into_iter().chain(harvested).chain(carried))?;
        column.set_header_owner(self.column_owner(origin));
        self.note_loose(origin, &column, highest);
        Ok(column)
    }

    /// `cell`, as deep water where it is its sea's top water cell and the cell over it, which
    /// `over` gives where a lot or a dungeon puts one, is solid and its family says so
    /// (`covered_deep`); light 0 under the solid (ours: OBSERVED 0 to 3 under
    /// the Drowned World's start ship).
    fn under_solid(&self, cell: Cell, over: impl FnOnce() -> Option<Cell>) -> Cell {
        let open_top = self.covered_deep && cell.kind == WATER_KIND && cell.data == 0;
        if open_top && over().is_some_and(|over| over.kind != 0 && over.kind != WATER_KIND) {
            Cell {
                data: DEEP_WATER,
                light: 0,
                ..cell
            }
        } else {
            cell
        }
    }

    /// The Sky Realm's block column `(x, z)`: [`AdventureGround::sky_dry`]'s with its water
    /// ([`sky::water`]); the Skylands' through their pipeline's every stage (`sky::islands`).
    fn sky_made(&self, sky: &sky::SkyGround, x: i32, z: i32) -> sky::Made {
        if self.islands() {
            return self.islands_made(sky, x, z);
        }
        self.sky_wet(sky, x, z)
    }

    /// The Sky Realm's block column `(x, z)` before its water: its sky ground's
    /// ([`sky::SkyGround`]), with the cells and block entities of its lairs in the air over it
    /// ([`dungeons`]), which take the place of whatever they meet, and its air currents lifted
    /// anew over them.
    /// The Skylands' through their kits (`sky::islands`).
    fn sky_dry(&self, sky: &sky::SkyGround, x: i32, z: i32) -> sky::Made {
        if self.islands() {
            return self.islands_dry(sky, x, z);
        }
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
    /// its zones' layers and keys, and an adventure2 file's event lists ([`Recipe::made_during`],
    /// as its WORLD_DATA chooses them; `live` the events at its making).
    #[must_use]
    pub fn with_events(mut self, live: &[String]) -> Self {
        self.recipe = self.recipe.made_during(live).with_events(live);
        (self.ore_layers, self.harvest_layers) = Self::layers_of(&self.recipe);
        self.guarded = Self::guarded_of(&self.recipe);
        self.harvest = self.harvest.clone();
        self.ore_reaches();
        self.forget();
        self
    }

    /// The alternate grounds of `recipe`'s zones, each with its zone's index, by ground index past
    /// the zones' own: a zone's own fields, the biome of an f20 entry and its path, which picks
    /// its rows (`crate::worlds::Recipe::zone_of_hex`, none unless the zone's file has
    /// `sub_biomes`); and per zone its f21 and its alternates' ground indices.
    #[allow(clippy::type_complexity)]
    pub(crate) fn grounds_of(
        recipe: &Recipe,
    ) -> (Vec<(usize, ZoneRecipe)>, Vec<(i32, Range<usize>)>) {
        let file = match recipe.realm {
            Realm::Adventure2(key) => Some(key.file()),
            _ => None,
        };
        let (mut zones, mut alternates) = (Vec::new(), Vec::new());
        let mut next = recipe.zones.len();
        for (host, zone) in recipe.zones.iter().enumerate() {
            let biomes =
                (file.and_then(|file| file.alternates.get(host))).map_or(&[][..], Vec::as_slice);
            let first = next;
            if let Some(official) = zone.official {
                for (&biome, path) in biomes.iter().zip(&official.sub_biomes) {
                    let ground = ZoneRecipe {
                        biome,
                        official: Some(alternate_zone(official, path)),
                        ..zone.clone()
                    };
                    zones.push((host, ground));
                    next += 1;
                }
            }
            let f21 = zone.official.map_or(0, |official| official.f21);
            alternates.push((f21, first..next));
        }
        (zones, alternates)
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
    /// above the default sea and level with the top of a shape family's own
    /// ([`AdventureGround::sea_level`]); in the Sky Realm, the block a player arriving stands on.
    #[must_use]
    pub fn plateau(&self) -> i32 {
        self.plateau
    }

    /// The ground's part of the terrain's profile id: its version, the world's tier, seed and
    /// recipe version, and a digest of its decorations ([`Decorations::digest`]), its shapes
    /// (`shapes::digest`), its dungeons' kits and its lots' shares.
    #[must_use]
    pub fn profile(&self) -> String {
        let mut profile = match &self.sky {
            Some(sky) => sky.profile(self.world.seed, self.world.recipe),
            None => format!(
                "adventure/{ADVENTURE_VERSION} tier={} seed={} recipe={} decor={:016x} shapes={:016x}",
                self.world.tier.get(),
                self.world.seed,
                self.world.recipe,
                self.decorations.digest(),
                shapes::digest(&self.shapes)
            ),
        };
        if let Realm::Adventure2(key) = self.recipe.realm {
            profile.push_str(&format!(" realm={key}"));
            if key.file().zone_test == crate::zones::ZoneTest::Corner {
                profile.push_str(" zone_test=corner");
            }
        }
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
        if self.layer_services() {
            profile.push_str(&format!(" harvest={harvest:016x}"));
        }
        if self.islands() {
            profile.push_str(&format!(" islands={}", sky::islands::ISLANDS_VERSION));
        }
        if let Some(water) = &self.water {
            profile.push_str(&format!(" water={:016x}", water.rule().digest()));
        }
        let zones = || self.recipe.zones.iter().map(|zone| zone.layers.as_slice());
        if let Some(pools) = self.pools.as_ref().filter(|pools| pools.lists_any(zones())) {
            profile.push_str(&format!(" pools={:016x}", pools.digest()));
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
    /// floor, a cell of ground under a cave's or a void band's covered air.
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
                // On one of its levels within the kind's heights, by the draw where both are
                // (design wg2 3.5): the ground's top where no cave opens it, or the upper level's.
                let fits = |top: &Top| {
                    let within = kind
                        .heights
                        .is_none_or(|[low, high]| (low..high).contains(&top.y));
                    let open = top.open_ground() && profile.shaft <= profile.height;
                    top.y > profile.water + 1 && within && !open
                };
                chosen(profile.levels().tops(), draw, fits).map(|top| top.y)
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
    /// its ground (off the shore, the water and a cave's opening) or its upper level's, the one
    /// within `heights`, by the draw where both are (design wg2 3.5); its canopy's where its
    /// zone's shape holds a canopy (the shape's `canopy`); on the canopy only there; on a cave's
    /// covered floor; or the sea's top cell over the water. In the sky, on the final surface
    /// (`sky::islands`).
    fn seat(
        &self,
        spot: Spot,
        draw: u64,
        [x, z]: [i32; 2],
        heights: Option<[i32; 2]>,
    ) -> Option<Seat> {
        let (dx, dz) = (
            f64::from(x) + 0.5 - self.spawn[0],
            f64::from(z) + 0.5 - self.spawn[1],
        );
        let clear = PLATEAU_RADIUS + PLATEAU_RAMP;
        if dx * dx + dz * dz <= clear * clear || self.cleared(x, z) {
            return None;
        }
        if let Some(sky) = &self.sky {
            return self.islands_seat(sky, spot, [x, z], heights);
        }
        let zone = self.ground_at(x, z)?;
        let shape = &self.shapes[zone].shape;
        let profile = self.profile_alone(x, z);
        let open = |y: i32| Seat {
            y,
            cave: false,
            floors: 0,
        };
        let canopy = || {
            let high = profile.layers.upper_top()?;
            (high < 255).then(|| open(high + 1))
        };
        match spot {
            Spot::Top if shape.canopy() => canopy(),
            Spot::Canopy => canopy(),
            Spot::Top => {
                let height = profile.height;
                let shore = shape.shore() == Some(profile.layers.surface);
                // Dry ground, a hollow below the sea's level too (INFERRED: the official rates
                // are per land column, the spires' dry hollows among them); no liquid over the
                // top nor in its cell ([`AdventureGround::liquid_top`]).
                let dry = height >= profile.water && !profile.layers.flush();
                let ground = dry && !shore && profile.shaft > height && !profile.bare;
                let fits = |top: &Top| {
                    let cell = top.y + 1;
                    let within = heights.is_none_or(|[low, high]| (low..high).contains(&cell));
                    within && cell < 256 && (ground || !top.open_ground())
                };
                chosen(profile.levels().tops(), draw, fits).map(|top| open(top.y + 1))
            }
            Spot::Sea => {
                let level = self.sea_level();
                let sea = profile.water == level && profile.layers.liquid == LiquidKind::Water;
                (sea && profile.height < level - 1).then(|| open(level))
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

impl pools::PoolGround for AdventureGround {
    fn zone_layers(&self, x: i32, z: i32) -> Option<(&[&'static str], &str)> {
        let ground = self.ground_at(x, z)?;
        let zone = &self.recipe.zones[self.hosts[ground]];
        Some((&zone.layers, self.ground_path(ground)?))
    }

    fn sea_level(&self) -> i32 {
        AdventureGround::sea_level(self)
    }

    fn surface(&self, liquid: shapes::LiquidKind, x: i32, z: i32) -> Option<i32> {
        if !self.pool_ground(x, z) {
            return None;
        }
        if let Some(sky) = &self.sky {
            return self.sky_surface(sky, liquid, x, z);
        }
        let profile = self.profile_alone(x, z);
        let still = liquid.still();
        (1..255)
            .rev()
            .find(|&y| profile.cell(y).kind == still && profile.cell(y + 1).kind == 0)
    }

    fn surface_at(&self, liquid: shapes::LiquidKind, x: i32, y: i32, z: i32) -> bool {
        if !self.pool_ground(x, z) {
            return false;
        }
        if let Some(sky) = &self.sky {
            return self.sky_surface_at(sky, liquid, x, y, z);
        }
        let profile = self.profile_alone(x, z);
        profile.cell(y).kind == liquid.still() && profile.cell(y + 1).kind == 0
    }
}

impl AdventureGround {
    /// The covered floors of the block column `(x, z)` of `profile`, from the top down: the cells
    /// of ground under covered air, a cave's within [`CAVE_DEPTH`] of its top where caves run
    /// there, a void band's at any depth (design wg2 3.4); none near a dungeon.
    fn cave_floors(&self, profile: &Profile, x: i32, z: i32) -> Vec<i32> {
        if profile.bare {
            return Vec::new();
        }
        let mut samples = Samples::new(&self.caves);
        // The covered cells lie under the surface and under a mouth's opening.
        let top = profile.height.min(profile.shaft - 1);
        let caveless = profile.caves.radius <= 0.0;
        let scanned = if caveless {
            top
        } else {
            CAVE_FLOOR.max(profile.height - CAVE_DEPTH)
        };
        let mut floors = Vec::new();
        let mut above = scanned < top && Self::covered(&mut samples, profile, x, top, z);
        for y in (scanned..top).rev() {
            let covered = Self::covered(&mut samples, profile, x, y, z);
            if above && !covered && !profile.layers.in_liquid_band(y) {
                floors.push(y);
            }
            above = covered;
        }
        // The void bands' floors the scan did not reach.
        let scanned_floors = floors.len();
        let bands: Vec<i32> = (profile.layers.air_bands())
            .map(|band| i32::from(band.low) - 1)
            .filter(|&y| (CAVE_FLOOR..scanned.min(top)).contains(&y))
            .collect();
        for y in bands {
            let floor = Self::covered(&mut samples, profile, x, y + 1, z)
                && !Self::covered(&mut samples, profile, x, y, z)
                && !profile.layers.in_liquid_band(y);
            if floor {
                floors.push(y);
            }
        }
        if floors.len() > scanned_floors {
            floors.sort_unstable_by(|a, b| b.cmp(a));
            floors.dedup();
        }
        floors
    }
}

#[cfg(test)]
mod sky_parity;
#[cfg(test)]
mod tests;
