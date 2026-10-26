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
//! The heights are kept between [`MIN_GROUND`] and [`MAX_GROUND`].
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

use trove_content::kiwi::Cell;

use crate::columns::{
    AIR_CELL, COLUMN_EDGE, ColumnData, FNV_START, SOLID_LIGHT, ShellTemplate, column_origin, fnv,
};
use crate::error::WorldError;
use crate::worldgen::{TintField, mix, smoothstep, value_noise};
use crate::worlds::{Biome, Recipe, TierWorld};
use crate::zones::{Hex, Placement, ZoneLayout};

/// The ground's version, in the terrain's profile id (`adventure/1`): a change to the algorithm
/// or to a biome's ground bumps it, since stored edits sit on the ground it makes.
pub const ADVENTURE_VERSION: u32 = 1;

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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
        };
        // Whole numbers within the column's height: the conversion is exact.
        let spawn_column = ground.spawn_column();
        let base = ground
            .zone_at(spawn_column[0], spawn_column[1])
            .map_or(f64::from(SEA_LEVEL + 2), |zone| ground.grounds[zone].base);
        ground.plateau = (base.round() as i32).clamp(SEA_LEVEL + 2, MAX_GROUND);
        Ok(ground)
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

    /// The block column's profile: its height and cells.
    fn profile_at(&self, sites: &[Site], x: i32, z: i32) -> Profile {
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
        Profile {
            height,
            surface,
            soil,
            stone_at,
            stone: ground.stone,
            deep_floor: floor & 1 == 1,
        }
    }

    /// The cell at the world position `(x, y, z)`, `y` 0 to 255, as the column there holds it
    /// ([`AdventureGround::column`]).
    #[must_use]
    pub fn cell(&self, x: i32, y: i32, z: i32) -> Cell {
        self.profile_at(&self.sites(column_origin(x, z)), x, z)
            .cell(y)
    }

    /// The surface cell of the block column `(x, z)`: its zone's biome's, its sub-biome's, or the
    /// shore's sand.
    #[must_use]
    pub fn surface(&self, x: i32, z: i32) -> Cell {
        self.profile_at(&self.sites(column_origin(x, z)), x, z)
            .surface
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
        for dx in 0..COLUMN_EDGE {
            for dz in 0..COLUMN_EDGE {
                profiles.push(self.profile_at(
                    &sites,
                    origin[0].saturating_add(dx),
                    origin[1].saturating_add(dz),
                ));
            }
        }
        let edge = COLUMN_EDGE as usize;
        ColumnData::generated(origin, &self.template, Some(&self.tint), |x, y, z| {
            let y = i32::try_from(y).unwrap_or(i32::MAX);
            profiles[x * edge + z].cell(y)
        })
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
    /// recipe version.
    #[must_use]
    pub fn profile(&self) -> String {
        format!(
            "adventure/{ADVENTURE_VERSION} tier={} seed={} recipe={}",
            self.world.tier.get(),
            self.world.seed,
            self.world.recipe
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
