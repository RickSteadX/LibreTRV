//! The Leafy Archipelago's ground (`flood_highlands_01`, zone 1 but its odd-odd hexes;
//! notes/water/plan.md D7, notes/water/gen-flood-highlands.md section 13): islands on the sea.
//!
//! - **Field.** One seeded simplex at the row's `wave` (OBSERVED: height correlation 0.46 to 0.50
//!   at 64 blocks) mapped onto the capture's height quantiles, both visits pooled ([`Field`]);
//!   under it the world's floor ([`super::Pieces`]) through the row's open or capped quantiles, so
//!   the quantiles' floor share is the floor's. The shelf, the beach flat at 100 to 102, the rise,
//!   the slabs' clamp at 148 to 150 and the knolls to 195 are the quantiles' (OBSERVED shares;
//!   INFERRED one field).
//! - **Void.** Under tops of 130 or more, air over a floor at about 119 under a roof at about 132,
//!   in a share of the columns that rises with the top, pillars between ([`Void`]); its floor
//!   bare stone, the soil the slab's alone (OBSERVED 94 %).
//! - **Caps.** By the top and the world's noisy cut lines ([`Caps`]): sand two cells under 102.5
//!   ± 1, peaceful stone two cells under 119 ± 4, grass one cell above; a top under the sea sand
//!   two cells; dirt to the soil tree's depth under them, stone below. A border band's wet column
//!   lays its sand straight on its stone.
//! - **Plants** by the top's cap, one model cell turned at random ([`Caps::plant`]).

use std::sync::Arc;

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use super::super::toolbox::caps::Cuts;
use super::super::toolbox::noise::{Sampler, simplex_sampler};
use super::super::toolbox::quantiles::Quantiles;
use super::super::toolbox::soil;
use super::super::{
    Add, AltStone, Band, BandKind, Build, ComposeAt, Layers, SettleAt, Settled, Shape, ShapeRow,
};
use super::Pieces;
use super::ocean::FloorMaps;
use crate::adventure::underground::unit;
use crate::adventure::{Plant, solid};
use crate::worldgen::mix;

/// A band column's bit in its `Natural`'s `extra`.
const BAND: u32 = 1;

/// The salts of the noises' offsets and the plants' draw (ours).
const FIELD: u64 = 0xF1_0D01;
const VOID_FLOOR: u64 = 0xF1_0D02;
const VOID_ROOF: u64 = 0xF1_0D03;
const PILLARS: u64 = 0xF1_0D04;
const PLANTS: u64 = 0xF1_0D05;

/// The row's `params` block.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    wave: f32,
    heights: Vec<(f64, f64)>,
    floor: FloorMaps,
    void: VoidRow,
    caps: CapsRow,
    #[serde(rename = "src")]
    _src: String,
}

/// The shape of its row (`shape: highlands`).
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    Ok(Arc::new(Highlands::new(build)?))
}

/// A noise's offset of a world: whole blocks within 32,768 either way.
fn offset(seed: u64, salt: u64) -> [f32; 2] {
    let word = mix(seed ^ salt);
    // 16 bits each: the conversions are exact.
    let along = |bits: u64| (bits & 0xFFFF) as f32 - 32_768.0;
    [along(word), along(word >> 16)]
}

/// A ground's own height field: a seeded one-octave simplex at its wave, mapped onto its
/// quantiles.
#[derive(Debug)]
pub(super) struct Field {
    noise: Sampler,
    map: Quantiles,
}

impl Field {
    /// The field of a ground whose seed is `seed`.
    pub(super) fn new(seed: u64, wave: f32, heights: Vec<(f64, f64)>) -> Result<Self, String> {
        let noise = simplex_sampler(1, wave, 0.0, 1.0).offset(offset(seed, FIELD));
        let map = Quantiles::new(&noise, heights)?;
        Ok(Self { noise, map })
    }

    /// Its height at the block column `(x, z)`.
    pub(super) fn height(&self, x: i32, z: i32) -> f64 {
        // Block coordinates of a world are well within an f32's whole numbers.
        self.map.height(self.noise.eval2(x as f32, z as f32))
    }

    /// Its height at the block column `(x, z)` with its quantile `kept` times its own
    /// ([`crate::adventure::shapes::Coast`]).
    pub(super) fn kept(&self, x: i32, z: i32, kept: f64) -> f64 {
        // Block coordinates of a world are well within an f32's whole numbers.
        self.map.kept(self.noise.eval2(x as f32, z as f32), kept)
    }

    /// Its median height.
    pub(super) fn median(&self) -> f64 {
        self.map.height(self.map.value_at(0.5))
    }
}

/// A void band's row: `floor` its floor's top cell and `roof` its roof's lowest cell, each a
/// height and how far its noise moves it either way.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct VoidRow {
    floor: (f64, f64),
    roof: (f64, f64),
    /// The highest a roof's lowest cell lies.
    #[serde(default)]
    most: Option<f64>,
    /// The floor's and the roof's noises' scale, in blocks.
    wave: f32,
    /// The pillars' noise's scale, in blocks.
    pillars: f32,
    /// The least ground over it, in blocks.
    least: i32,
    /// `[top, share]`, tops rising: the share of the columns of that top that hold it, between
    /// rows linearly; none under the first row's top, the last row's share over the last.
    carve: Vec<(f64, f64)>,
    #[serde(rename = "src")]
    _src: String,
}

/// A band of air under high tops, pillars between ([`VoidRow`]).
#[derive(Debug)]
pub(super) struct Void {
    row: VoidRow,
    floor: Sampler,
    roof: Sampler,
    pillars: Sampler,
    /// The pillars' noise's distribution, read as a column's rank.
    rank: Quantiles,
}

impl Void {
    /// The void of `row` in a ground whose seed is `seed`.
    pub(super) fn new(row: VoidRow, seed: u64) -> Result<Self, String> {
        let carve = &row.carve;
        let rising = carve.windows(2).all(|w| w[0].0 < w[1].0);
        if carve.is_empty() || !rising || carve.iter().any(|c| !(0.0..=1.0).contains(&c.1)) {
            return Err("void.carve: tops rising, shares 0 to 1".to_owned());
        }
        let noise =
            |wave: f32, salt: u64| simplex_sampler(1, wave, -1.0, 1.0).offset(offset(seed, salt));
        let pillars = noise(row.pillars, PILLARS);
        let rank = Quantiles::new(&pillars, vec![(0.0, 0.0), (1.0, 1.0)])?;
        Ok(Self {
            floor: noise(row.wave, VOID_FLOOR),
            roof: noise(row.wave, VOID_ROOF),
            pillars,
            rank,
            row,
        })
    }

    /// The share of the columns topped `top` that hold it.
    fn share(&self, top: i32) -> f64 {
        let (top, carve) = (f64::from(top), &self.row.carve);
        let at = carve.partition_point(|&(t, _)| t <= top);
        match at {
            0 => 0.0,
            at if at == carve.len() => carve[at - 1].1,
            at => {
                let ((t0, s0), (t1, s1)) = (carve[at - 1], carve[at]);
                s0 + (s1 - s0) * (top - t0) / (t1 - t0)
            }
        }
    }

    /// The void of the block column `(x, z)` topped `top`, if it holds one.
    pub(super) fn band(&self, x: i32, z: i32, top: i32) -> Option<Band> {
        let share = self.share(top);
        // Block coordinates of a world are well within an f32's whole numbers.
        let (fx, fz) = (x as f32, z as f32);
        if share <= 0.0 || self.rank.height(self.pillars.eval2(fx, fz)) >= share {
            return None;
        }
        let at = |(mean, swing): (f64, f64), noise: &Sampler| {
            mean + swing * f64::from(noise.eval2(fx, fz))
        };
        let floor = at(self.row.floor, &self.floor).round();
        let roof = (at(self.row.roof, &self.roof).round())
            .min(self.row.most.unwrap_or(f64::INFINITY))
            .min(f64::from(top - self.row.least));
        // Within a column's heights: the conversions are exact.
        let (low, high) = (floor as i32 + 1, roof as i32 - 1);
        (high >= low).then_some(Band {
            low: u8::try_from(low).ok()?,
            high: u8::try_from(high).ok()?,
            kind: BandKind::Air,
        })
    }
}

/// A cap's row: from its line up, a top takes its cell, `cells` deep, and its plants.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CapRow {
    /// Its line, none for the lowest cap.
    #[serde(default)]
    from: Option<f64>,
    /// The multiple of the world's cut noise (data/adventure2/drowned.yaml `shared.cuts`) that
    /// moves its line.
    #[serde(default)]
    swing: f64,
    cell: (u16, u32),
    cells: i32,
    #[serde(default)]
    plants: Vec<Plant>,
}

/// A ground's caps: its dry tops' by height, lines rising, and its wet tops'.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CapsRow {
    dry: Vec<CapRow>,
    wet: CapRow,
    #[serde(rename = "src")]
    _src: String,
}

/// A top's cap: its cell, how many cells deep, and the plants on it.
#[derive(Debug, Clone)]
pub(super) struct Cap {
    from: f64,
    swing: f64,
    pub(super) cell: Cell,
    pub(super) cells: i32,
    plants: Vec<Plant>,
}

impl Cap {
    fn of(row: CapRow) -> Self {
        let (kind, value) = row.cell;
        Self {
            from: row.from.unwrap_or(f64::NEG_INFINITY),
            swing: row.swing,
            cell: solid(kind, value),
            cells: row.cells,
            plants: row.plants,
        }
    }

    /// The cap `cell` one cell deep, no plant on it.
    pub(super) fn bare(cell: Cell) -> Self {
        Self {
            from: f64::NEG_INFINITY,
            swing: 0.0,
            cell,
            cells: 1,
            plants: Vec::new(),
        }
    }
}

/// A ground's caps in a world ([`CapsRow`]): a dry top takes the highest cap whose line it
/// reaches, each line moved by the world's cut noise ([`Cuts`]); the ground's dirt and stone
/// under them.
#[derive(Debug)]
pub(super) struct Caps {
    dry: Vec<Cap>,
    wet: Cap,
    cuts: Cuts,
    sea: i32,
    seed: u64,
    dirt: Cell,
    stone: Cell,
}

impl Caps {
    /// The caps of `row` in the ground `build`, of the world's `pieces`.
    pub(super) fn new(row: CapsRow, pieces: &Pieces, build: &Build) -> Result<Self, String> {
        let lines: Vec<Option<f64>> = row.dry.iter().map(|cap| cap.from).collect();
        let rising = lines.windows(2).all(|w| w[0] < w[1]);
        let deep = (row.dry.iter()).chain([&row.wet]).all(|cap| cap.cells >= 1);
        if !(lines.first() == Some(&None) && lines[1..].iter().all(Option::is_some) && rising) {
            return Err("caps.dry: the lowest with no line, the others' lines rising".to_owned());
        }
        if !deep {
            return Err("caps: every cap one cell deep or more".to_owned());
        }
        Ok(Self {
            dry: row.dry.into_iter().map(Cap::of).collect(),
            wet: Cap::of(row.wet),
            cuts: pieces.cuts,
            sea: pieces.sea.level,
            seed: build.seeds.key,
            dirt: build.biome.ground.soil,
            stone: build.biome.ground.stone,
        })
    }

    /// The cap of the block column `(x, z)` topped `top`.
    pub(super) fn at(&self, x: i32, z: i32, top: i32) -> &Cap {
        if top < self.sea {
            return &self.wet;
        }
        let jitter = self.cuts.line(0.0, x, z);
        let top = f64::from(top);
        (self.dry.iter().rev())
            .find(|cap| top >= cap.from + cap.swing * jitter)
            .unwrap_or(&self.dry[0])
    }

    /// The plant on the block column `(x, z)` capped `cap`, if one grows there: by its cap's
    /// shares, turned at random (OBSERVED: the four turns alike).
    pub(super) fn plant(&self, cap: &Cap, x: i32, z: i32) -> Option<Cell> {
        // The sign extensions are the hash's own.
        let draw = mix(self.seed ^ mix(PLANTS ^ mix((x as u64) ^ mix(z as u64))));
        let roll = unit(draw);
        let mut reach = 0.0;
        for plant in &cap.plants {
            reach += plant.share;
            if roll < reach {
                // Two bits: the conversion is exact.
                return Some(plant.cell((draw & 3) as u8));
            }
        }
        None
    }

    /// The layers of the block column `(x, z)` topped `top` and capped `cap`, `depth` its soil
    /// tree's (its cap's cells and the dirt under them): no dirt where it is `bare`, no soil
    /// under its `void`, its plant over a dry natural top.
    pub(super) fn layers(
        &self,
        at: &ComposeAt<'_, '_>,
        cap: &Cap,
        depth: i32,
        bare: bool,
        void: Option<Band>,
    ) -> Layers {
        let top = at.height;
        // The slab's cells alone hold soil.
        let depth = void.map_or(depth, |void| depth.min(top - i32::from(void.high)));
        let cells = cap.cells.min(depth.max(1));
        let mut layers = Layers::plain(cap.cell, cap.cell, cells, self.stone);
        if !bare && depth > cells {
            layers.alt[0] = Some(AltStone {
                from_depth: cells,
                to_depth: depth - 1,
                cell: self.dirt,
            });
        }
        if let Some(void) = void {
            layers.push_band(void);
        }
        let natural = top == at.natural.height && !at.cleared;
        if natural
            && top >= self.sea
            && let Some(plant) = self.plant(cap, at.x, at.z)
            && let Some(add) = Add::of(top + 1, top + 1, plant, false)
        {
            layers.push_add(add.of_models());
        }
        layers
    }
}

/// The Leafy Archipelago.
#[derive(Debug)]
struct Highlands {
    row: &'static ShapeRow,
    pieces: Pieces,
    land: Field,
    floor: Quantiles,
    void: Void,
    caps: Caps,
}

impl Highlands {
    fn new(build: &Build) -> Result<Self, String> {
        let pieces = Pieces::of(build)?;
        let params: Params = build.row.params()?;
        let seed = build.seeds.key;
        let floor = pieces.floor.map(params.floor.open, params.floor.capped)?;
        Ok(Self {
            row: build.row,
            land: Field::new(seed, params.wave, params.heights)?,
            floor,
            void: Void::new(params.void, seed)?,
            caps: Caps::new(params.caps, &pieces, build)?,
            pieces,
        })
    }
}

impl Shape for Highlands {
    fn fallen(&self, x: i32, z: i32, kept: f64) -> Option<f64> {
        let floor = self.pieces.floor.height(&self.floor, x, z);
        Some(self.land.kept(x, z, kept).max(floor))
    }

    /// The land's field over the world's floor.
    fn field(&self, x: i32, z: i32, _: f64) -> f64 {
        let floor = self.pieces.floor.height(&self.floor, x, z);
        self.land.height(x, z).max(floor)
    }

    /// The blended height, a wet border band column noted; the sea over it.
    fn settle(&self, at: &SettleAt<'_>) -> Settled {
        let mut settled = Settled::plain(at.blended);
        // Within the column's heights: the conversion is exact.
        let own = self.field(at.x, at.z, 0.0).round() as i32;
        if (self.pieces.band).holds(&at.ctx, at.x, at.z, settled.height, own) {
            settled.extra = BAND;
        }
        settled.liquid = self.pieces.sea.over(settled.height);
        settled
    }

    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        let (x, z, top) = (at.x, at.z, at.height);
        let natural = top == at.natural.height;
        let cap = self.caps.at(x, z, top);
        let depth = soil::depth(self.row.soil, x, z).unwrap_or(1);
        let bare = natural && at.natural.extra & BAND != 0;
        let void = (natural && !at.cleared)
            .then(|| self.void.band(x, z, top))
            .flatten();
        self.caps.layers(at, cap, depth, bare, void)
    }

    fn reach(&self) -> f64 {
        self.row.reach()
    }

    fn base(&self) -> f64 {
        self.land.median()
    }

    fn version(&self) -> u32 {
        super::version()
    }

    /// The sea level's water is the shape's own ([`super::super::toolbox::sea::Sea`]).
    fn floods(&self) -> bool {
        false
    }

    fn shore(&self) -> Option<Cell> {
        None
    }

    fn tunnels(&self) -> f64 {
        self.row.tunnels()
    }
}

#[cfg(test)]
mod tests {
    use super::super::ocean::tests::{
        Point, coast_metrics, grounds, is, pct, quantiles, spread, wants_coast,
    };
    use crate::adventure::AdventureGround;
    use crate::adventure::shapes::data::Soil;
    use crate::adventure::shapes::harness::fixture::PathRows;
    use crate::adventure::shapes::harness::metrics::Metrics;
    use crate::adventure::shapes::harness::sample::Sample;
    use crate::adventure::shapes::harness::{self, Extra};
    use crate::adventure::shapes::toolbox::soil;

    /// The quantiles the notes' height tables share.
    const QS: [f64; 12] = [
        0.05, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 0.95, 0.99,
    ];

    /// The tops whose caps the notes' tables give by height: sand's at 101 to 104, grass's at
    /// 113 to 125 every other block.
    const SAND_YS: [i32; 4] = [101, 102, 103, 104];
    const GRASS_YS: [i32; 7] = [113, 115, 117, 119, 121, 123, 125];

    /// The highlands' metrics, both grounds: over each visit's interior spread its tops, their
    /// caps by height, plants and soil, and the voids under the high ones.
    struct Archipelago;

    /// What a dry column's cells show: its cap, plant, soil and void.
    #[derive(Default)]
    struct Tally {
        /// Per top in [`SAND_YS`] and [`GRASS_YS`]: columns, sand tops, grass tops.
        sand: [(usize, usize); 4],
        grass: [(usize, usize); 7],
        /// Per cap (sand, 3:2, grass): columns and those with a plant.
        plants: [(usize, usize); 3],
        /// Sand and 3:2 tops, and those whose soil is the soil tree's depth.
        soil: (usize, usize),
        /// Columns holding a void, and the voids' floors and roofs.
        voids: usize,
        floors: Vec<i32>,
        roofs: Vec<i32>,
        /// Tops of 135 or more, and those holding a void.
        high: (usize, usize),
    }

    impl Tally {
        /// Reads the dry column `p` of `g`.
        fn read(&mut self, g: &AdventureGround, p: &Point) {
            let profile = g.profile_alone(p.x, p.z);
            let top = profile.cell(p.top);
            let (sand, stone, grass) = (is(top, 20, 1), is(top, 3, 2), is(top, 2, 0));
            if let Some(at) = SAND_YS.iter().position(|&y| y == p.top) {
                self.sand[at].0 += 1;
                self.sand[at].1 += usize::from(sand);
            }
            if let Some(at) = GRASS_YS.iter().position(|&y| y == p.top) {
                self.grass[at].0 += 1;
                self.grass[at].1 += usize::from(grass);
            }
            let plant = matches!(profile.cell(p.top + 1).kind, 8 | 34);
            if let Some(cap) = [sand, stone, grass].iter().position(|&c| c) {
                self.plants[cap].0 += 1;
                self.plants[cap].1 += usize::from(plant);
            }
            // The void: air under the top, over y 100.
            let air: Vec<i32> = (101..p.top)
                .filter(|&y| profile.cell(y).kind == 0)
                .collect();
            if let (Some(&low), Some(&high)) = (air.first(), air.last()) {
                self.voids += 1;
                self.floors.push(low - 1);
                self.roofs.push(high + 1);
            }
            if p.top >= 135 {
                self.high.0 += 1;
                self.high.1 += usize::from(!air.is_empty());
            }
            if (sand || stone) && air.is_empty() {
                let soil = (0..16)
                    .take_while(|&d| {
                        let cell = profile.cell(p.top - d);
                        is(cell, 20, 1) || is(cell, 3, 2) || is(cell, 1, 0)
                    })
                    .count();
                self.soil.0 += 1;
                self.soil.1 += usize::from(Some(soil as i32) == soil::depth(Soil::Tree, p.x, p.z));
            }
        }

        fn set(self, m: &mut Metrics, all: usize) {
            let share = |(of, n): (usize, usize)| pct(n, of);
            m.set("sand_pct_101_104", self.sand.map(share));
            m.set("grass_pct_113_125", self.grass.map(share));
            m.set("plant_pct_sand_stone_grass", self.plants.map(share));
            m.set("soil_tree_pct_sand_stone", [share(self.soil)]);
            m.set("void_pct", [pct(self.voids, all)]);
            m.set("void_pct_135_up", [share(self.high)]);
            if !self.floors.is_empty() {
                let floor = quantiles(&self.floors, &[0.5])[0];
                m.set(
                    "void_floor_roof_q50",
                    [floor, quantiles(&self.roofs, &[0.5])[0]],
                );
            }
        }
    }

    impl Extra for Archipelago {
        fn metrics(&self, sample: &Sample, rows: &PathRows) -> Metrics {
            let mut m = Metrics::default();
            if wants_coast(rows) {
                coast_metrics(sample, &mut m);
            }
            let (mut tops, mut beds, mut tally) = (Vec::new(), Vec::new(), Tally::default());
            let mut by_land = (0, 0);
            for world in &sample.worlds {
                let g = &world.ground;
                let sea = g.sea_level();
                for p in spread(g, &grounds(g, &sample.path), 12) {
                    tops.push(p.top);
                    if p.top < sea {
                        beds.push(p.top);
                        // A wet column within 4 of land, along the axes.
                        let near =
                            [(1, 0), (-1, 0), (0, 1), (0, -1)]
                                .into_iter()
                                .any(|(dx, dz)| {
                                    (1..=4).any(|k| {
                                        g.natural_at(p.x + k * dx, p.z + k * dz).height >= sea
                                    })
                                });
                        if near {
                            by_land.0 += 1;
                            by_land.1 += usize::from(p.top == sea - 1);
                        }
                    } else {
                        tally.read(g, &p);
                    }
                }
            }
            m.set("top_q", quantiles(&tops, &QS));
            m.set("dry_pct", [pct(tops.len() - beds.len(), tops.len())]);
            m.set("bed_q_0_50_90_100", quantiles(&beds, &[0.0, 0.5, 0.9, 1.0]));
            m.set("bed_99_by_land_pct", [pct(by_land.1, by_land.0)]);
            tally.set(&mut m, tops.len());
            m
        }
    }

    #[test]
    fn the_leafy_archipelago_and_its_shallows_match_the_capture() {
        // notes/water/plan.md D7 tests 2 and 3: the height quantiles, the dry share, the caps by
        // height, the plants, the voids; the shallows' bed.
        harness::check("flood-highlands", &Archipelago);
    }
}
