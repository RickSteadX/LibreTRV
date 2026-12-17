//! The Haunted Isles' ground (`flood_undead_01`, zone 2 but its odd-odd hexes;
//! notes/water/plan.md D8, notes/water/gen-flood-undead.md section 14): islands on the sea, one
//! cave band under both.
//!
//! - **Field.** A seeded simplex at the row's `land.wave` mapped onto the capture's tops, wet and
//!   dry pooled ([`Land`]); under it the world's floor ([`super::Pieces`]) through the row's open
//!   or capped quantiles, piled at 69 in both (OBSERVED). The shelf, the mounds, the beach flat at
//!   100 to 101 and the land's spread are the table's (OBSERVED shares; INFERRED one field).
//! - **Caves.** One band of air following the top, under the sea as under land, on a blob mask
//!   whose share goes by the top, a 3:1 cell under it; under the sea a roof thinner than two
//!   cells opens the column down to the cave's floor, which the sea fills ([`Caves`]).
//! - **Caps** as the highlands' ([`Caps`]): sand two cells under 102.5, stone 3:0 two under 118,
//!   grass 2:1 one above, wet tops sand; dirt 1:1 to the soil tree's depth, stone 3:0 below.
//! - **Plants** by the top's cap: undead grass 8:1 and pirate pebbles 34:32.

use std::sync::Arc;

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use super::super::toolbox::noise::{Sampler, simplex_sampler};
use super::super::toolbox::quantiles::Quantiles;
use super::super::toolbox::soil;
use super::super::{Band, BandKind, Build, ComposeAt, Layers, SettleAt, Settled, Shape, ShapeRow};
use super::Pieces;
use super::highlands::{Caps, CapsRow};
use super::ocean::FloorMaps;
use crate::adventure::solid;
use crate::worldgen::mix;

/// A band column's bit in its `Natural`'s `extra`, each flood land ground's.
pub(super) const BAND: u32 = 1;

/// A breached column's bit: its cave opened to the sea, its top the cave's floor.
const BREACH: u32 = 2;

/// The salts of the noises' offsets (ours).
const FIELD: u64 = 0xF1_0D21;
const DETAIL: u64 = 0xF1_0D22;
const MASK: u64 = 0xF1_0D23;
const ROOF: u64 = 0xF1_0D24;
const FLOOR: u64 = 0xF1_0D25;

/// How far inside its zone a column's cave may breach, in blocks (ours: past the blend's half).
const INSIDE: f64 = 11.0;

/// The lowest cave floor cell (ours: over the bedrock and its kind 35).
const LOWEST: i32 = 5;

/// The row's `params` block.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    land: LandRow,
    floor: FloorMaps,
    caves: CaveRow,
    caps: CapsRow,
    #[serde(rename = "src")]
    _src: String,
}

/// The shape of its row (`shape: undead`).
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    Ok(Arc::new(Undead::new(build)?))
}

/// A noise's offset of a world: whole blocks within 32,768 either way.
pub(super) fn offset(seed: u64, salt: u64) -> [f32; 2] {
    let word = mix(seed ^ salt);
    // 16 bits each: the conversions are exact.
    let along = |bits: u64| (bits & 0xFFFF) as f32 - 32_768.0;
    [along(word), along(word >> 16)]
}

fn one() -> i32 {
    1
}

/// A ground's land field: a seeded simplex of `octaves` at `wave` mapped onto `heights`, `(q,
/// height)` from `q` 0 to 1, and the detail and the terraces on its land.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LandRow {
    wave: f32,
    #[serde(default = "one")]
    octaves: i32,
    heights: Vec<(f64, f64)>,
    #[serde(default)]
    detail: Option<DetailRow>,
    #[serde(default)]
    terrace: Option<TerraceRow>,
}

/// The terraces over `from`: each `height` blocks of the field eased into a flat and a riser,
/// `sharp` the ease's power (1 for none).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TerraceRow {
    from: f64,
    height: f64,
    sharp: f64,
}

impl TerraceRow {
    /// The terraced height of `h`.
    fn ease(self, h: f64) -> f64 {
        if h <= self.from {
            return h;
        }
        let u = (h - self.from) / self.height;
        let (step, t) = (u.floor(), u.fract());
        let (a, b) = (t.powf(self.sharp), (1.0 - t).powf(self.sharp));
        self.from + self.height * (step + a / (a + b))
    }
}

/// The detail over `from`: `amp` times a simplex at `wave`, its weight rising from 0 at `from` to
/// 1 at `from + ramp`, rounded half up; the height it gives at least `from + 1`.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DetailRow {
    from: f64,
    ramp: f64,
    amp: f64,
    wave: f32,
}

/// A ground's land field ([`LandRow`]).
#[derive(Debug)]
pub(super) struct Land {
    noise: Sampler,
    map: Quantiles,
    detail: Option<(DetailRow, Sampler)>,
    terrace: Option<TerraceRow>,
}

impl Land {
    /// The field of `row` in a ground whose seed is `seed`.
    pub(super) fn new(row: LandRow, seed: u64) -> Result<Self, String> {
        let noise = simplex_sampler(row.octaves, row.wave, 0.0, 1.0).offset(offset(seed, FIELD));
        let map = Quantiles::new(&noise, row.heights)?;
        let detail = row.detail.map(|detail| {
            let noise = simplex_sampler(1, detail.wave, -1.0, 1.0).offset(offset(seed, DETAIL));
            (detail, noise)
        });
        Ok(Self {
            noise,
            map,
            detail,
            terrace: row.terrace,
        })
    }

    /// Its height at the block column `(x, z)`.
    pub(super) fn height(&self, x: i32, z: i32) -> f64 {
        self.kept(x, z, 1.0)
    }

    /// Its height at the block column `(x, z)` with its quantile `kept` times its own
    /// ([`crate::adventure::shapes::Coast`]), the detail and terraces over it.
    pub(super) fn kept(&self, x: i32, z: i32, kept: f64) -> f64 {
        // Block coordinates of a world are well within an f32's whole numbers.
        let (fx, fz) = (x as f32, z as f32);
        let height = self.map.kept(self.noise.eval2(fx, fz), kept);
        let height = match &self.detail {
            Some((detail, noise)) if height > detail.from => {
                let weight = ((height - detail.from) / detail.ramp).min(1.0);
                let add = (detail.amp * weight * f64::from(noise.eval2(fx, fz)) + 0.5).floor();
                (height + add).max(detail.from + 1.0)
            }
            _ => height,
        };
        self.terrace.map_or(height, |terrace| terrace.ease(height))
    }

    /// Its median height, the detail aside.
    pub(super) fn median(&self) -> f64 {
        self.map.height(self.map.value_at(0.5))
    }
}

/// A ground's caves' row: one band of air under the top on a mask.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CaveRow {
    /// The mask's noise's scale, in blocks.
    mask: f32,
    /// `[top, share]`, tops rising: the share of the columns of that top a cave lies under,
    /// between rows linearly; the first row's under it, the last row's over it.
    carve: Vec<(f64, f64)>,
    /// How deep under the top the roof's lowest cell lies, `(q, depth)` of its noise.
    roof: Vec<(f64, f64)>,
    /// How deep under the top the floor's cell lies, `(q, depth)` of its noise.
    floor: Vec<(f64, f64)>,
    /// The depths' noises' scale, in blocks.
    wave: f32,
    /// The floor's cell, `[kind, value]`; none for the stone's.
    #[serde(default)]
    cell: Option<(u16, u32)>,
    /// Under the sea, a roof shallower than this opens its column down to the floor.
    #[serde(default)]
    breach: Option<i32>,
    #[serde(rename = "src")]
    _src: String,
}

/// A column's cave: its roof's lowest cell and its floor's cell, as depths under the top.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Cave {
    pub(super) roof: i32,
    pub(super) floor: i32,
}

/// A ground's caves ([`CaveRow`]) in a world.
#[derive(Debug)]
pub(super) struct Caves {
    carve: Vec<(f64, f64)>,
    mask: Sampler,
    /// The mask's distribution, read as a column's rank.
    rank: Quantiles,
    roof: (Sampler, Quantiles),
    floor: (Sampler, Quantiles),
    cell: Option<Cell>,
    breach: Option<i32>,
}

impl Caves {
    /// The caves of `row` in a ground whose seed is `seed`.
    pub(super) fn new(row: CaveRow, seed: u64) -> Result<Self, String> {
        let carve = &row.carve;
        let rising = carve.windows(2).all(|w| w[0].0 < w[1].0);
        if carve.is_empty() || !rising || carve.iter().any(|c| !(0.0..=1.0).contains(&c.1)) {
            return Err("caves.carve: tops rising, shares 0 to 1".to_owned());
        }
        let noise =
            |wave: f32, salt: u64| simplex_sampler(1, wave, -1.0, 1.0).offset(offset(seed, salt));
        let mask = noise(row.mask, MASK);
        let rank = Quantiles::new(&mask, vec![(0.0, 0.0), (1.0, 1.0)])?;
        let depth = |rows: Vec<(f64, f64)>, salt: u64| {
            let noise = noise(row.wave, salt);
            Quantiles::new(&noise, rows).map(|map| (noise, map))
        };
        Ok(Self {
            mask,
            rank,
            roof: depth(row.roof, ROOF)?,
            floor: depth(row.floor, FLOOR)?,
            cell: row.cell.map(|(kind, value)| solid(kind, value)),
            breach: row.breach,
            carve: row.carve,
        })
    }

    /// The share of the columns topped `top` that hold one.
    fn share(&self, top: i32) -> f64 {
        let (top, carve) = (f64::from(top), &self.carve);
        let at = carve.partition_point(|&(t, _)| t <= top);
        match at {
            0 => carve[0].1,
            at if at == carve.len() => carve[at - 1].1,
            at => {
                let ((t0, s0), (t1, s1)) = (carve[at - 1], carve[at]);
                s0 + (s1 - s0) * (top - t0) / (t1 - t0)
            }
        }
    }

    /// The cave of the block column `(x, z)` topped `top`, if it holds one: at least two cells
    /// of air, its floor over the bedrock.
    pub(super) fn at(&self, x: i32, z: i32, top: i32) -> Option<Cave> {
        // Block coordinates of a world are well within an f32's whole numbers.
        let (fx, fz) = (x as f32, z as f32);
        if self.rank.height(self.mask.eval2(fx, fz)) >= self.share(top) {
            return None;
        }
        let depth = |(noise, map): &(Sampler, Quantiles)| map.height(noise.eval2(fx, fz)).round();
        // Depths of a few dozen blocks: the conversions are exact.
        let roof = depth(&self.roof) as i32;
        let floor = (depth(&self.floor) as i32).max(roof + 3);
        (top - floor >= LOWEST).then_some(Cave { roof, floor })
    }

    /// Whether `cave` opens its wet column to the sea.
    pub(super) fn breaks(&self, cave: Cave) -> bool {
        self.breach.is_some_and(|breach| cave.roof < breach)
    }

    /// The bands of `cave` under the top `top`: its air, at least two cells under the top, and
    /// its floor's cell.
    pub(super) fn bands(&self, top: i32, cave: Cave) -> (Option<Band>, Option<Band>) {
        let (low, high) = (top - cave.floor + 1, top - cave.roof.max(1) - 1);
        let band = |low: i32, high: i32, kind: BandKind| {
            Some(Band {
                low: u8::try_from(low).ok()?,
                high: u8::try_from(high).ok()?,
                kind,
            })
        };
        let air = (high >= low)
            .then(|| band(low, high, BandKind::Air))
            .flatten();
        let cell = (self.cell)
            .and_then(|cell| band(low - 1, low - 1, BandKind::Solid(cell)))
            .filter(|_| air.is_some());
        (air, cell)
    }
}

/// The layers of a flood land ground's block column, `row` its row: its cap by its top
/// ([`Caps`]), a wet border band column's sand straight on its stone, and under a natural top the
/// cave of `caves`, none where it breached.
pub(super) fn compose(
    at: &mut ComposeAt<'_, '_>,
    row: &ShapeRow,
    caps: &Caps,
    caves: Option<&Caves>,
) -> Layers {
    let (x, z, top) = (at.x, at.z, at.height);
    let natural = top == at.natural.height;
    let cap = caps.at(x, z, top);
    let depth = soil::depth(row.soil, x, z).unwrap_or(1);
    let bare = natural && at.natural.extra & BAND != 0;
    let open = natural && !at.cleared && at.natural.extra & BREACH == 0;
    let cave = (caves.filter(|_| open)).and_then(|caves| Some((caves, caves.at(x, z, top)?)));
    let (air, cell) = cave.map_or((None, None), |(caves, cave)| caves.bands(top, cave));
    let mut layers = caps.layers(at, cap, depth, bare, air);
    if let Some(cell) = cell {
        layers.push_band(cell);
    }
    layers
}

/// The Haunted Isles.
#[derive(Debug)]
struct Undead {
    row: &'static ShapeRow,
    pieces: Pieces,
    land: Land,
    floor: Quantiles,
    caves: Caves,
    caps: Caps,
}

impl Undead {
    fn new(build: &Build) -> Result<Self, String> {
        let pieces = Pieces::of(build)?;
        let params: Params = build.row.params()?;
        let seed = build.seeds.key;
        let floor = pieces.floor.map(params.floor.open, params.floor.capped)?;
        Ok(Self {
            row: build.row,
            land: Land::new(params.land, seed)?,
            floor,
            caves: Caves::new(params.caves, seed)?,
            caps: Caps::new(params.caps, &pieces, build)?,
            pieces,
        })
    }
}

impl Shape for Undead {
    fn fallen(&self, x: i32, z: i32, kept: f64) -> Option<f64> {
        let floor = self.pieces.floor.height(&self.floor, x, z);
        Some(self.land.kept(x, z, kept).max(floor))
    }

    /// The land's field over the world's floor.
    fn field(&self, x: i32, z: i32, _: f64) -> f64 {
        let floor = self.pieces.floor.height(&self.floor, x, z);
        self.land.height(x, z).max(floor)
    }

    /// The blended height, a wet border band column noted, a wet column whose cave breaks down to
    /// its floor; the sea over it.
    fn settle(&self, at: &SettleAt<'_>) -> Settled {
        let mut settled = Settled::plain(at.blended);
        let (x, z, top) = (at.x, at.z, settled.height);
        // Within the column's heights: the conversion is exact.
        let own = self.field(x, z, 0.0).round() as i32;
        if (self.pieces.band).holds(&at.ctx, x, z, top, own) {
            settled.extra = BAND;
        } else if top < self.pieces.sea.level
            && at.plateau >= 1.0
            && let Some(cave) = self.caves.at(x, z, top)
            && self.caves.breaks(cave)
            && at.border() >= INSIDE
        {
            settled.height = top - cave.floor;
            settled.extra = BREACH;
        }
        settled.liquid = self.pieces.sea.over(settled.height);
        settled
    }

    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        compose(at, self.row, &self.caps, Some(&self.caves))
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

/// The flood land grounds' harness metrics (notes/water/plan.md D8 tests): each visit's interior
/// spread of block columns read for its tops, caps, plants, soil and caves.
#[cfg(test)]
pub(super) mod tests {
    use super::super::ocean::tests::{
        coast_metrics, grounds, is, pct, quantiles, shares, spread, wants_coast,
    };
    use crate::adventure::shapes::data::Soil;
    use crate::adventure::shapes::harness::fixture::PathRows;
    use crate::adventure::shapes::harness::metrics::Metrics;
    use crate::adventure::shapes::harness::sample::Sample;
    use crate::adventure::shapes::harness::{self, Extra};
    use crate::adventure::shapes::toolbox::soil;

    /// The quantiles the notes' height tables give: q 1, 5, 10, 25, 50, 75, 90, 95 and 99.
    pub(in super::super) const QS: [f64; 9] = [0.01, 0.05, 0.1, 0.25, 0.5, 0.75, 0.9, 0.95, 0.99];

    /// The tops whose sand share the notes give.
    const SAND_YS: [i32; 4] = [101, 102, 103, 104];

    /// A land ground's metrics: its cap cells (`[kind, value]`: sand, stone, grass), the
    /// quantiles of its `top_q`, the tops whose grass share `grass_pct_ys` reads, and the range
    /// of its floor's shares.
    pub(in super::super) struct Flooded {
        pub(in super::super) caps: [(u16, u32); 3],
        pub(in super::super) qs: &'static [f64],
        pub(in super::super) grass_ys: &'static [i32],
        pub(in super::super) floor: std::ops::RangeInclusive<i32>,
    }

    /// What a visit's columns show.
    #[derive(Default)]
    struct Tally {
        tops: Vec<i32>,
        dry: Vec<i32>,
        wet: Vec<i32>,
        /// Steps between dry neighbours: 0, 1, 2, 3 or more.
        steps: [usize; 4],
        /// Per top in [`SAND_YS`] and the grass tops: columns and those capped so.
        sand: [(usize, usize); 4],
        grass: Vec<(usize, usize)>,
        /// Dry tops of 104 to 140: columns and those capped with stone.
        stone: (usize, usize),
        /// Per cap (sand, stone, grass): columns and those with a plant.
        plants: [(usize, usize); 3],
        /// Cave-free dry columns and those whose soil is the soil tree's depth.
        soil: (usize, usize),
        /// Wet and dry columns: all and those over a cave.
        caves: [(usize, usize); 2],
        roofs: Vec<i32>,
        floors: Vec<i32>,
        /// Caves and those whose floor is 3:1.
        cells: (usize, usize),
    }

    impl Flooded {
        /// Reads the column `(x, z)` topped `top` of `g` into `t`.
        fn read(
            &self,
            g: &crate::adventure::AdventureGround,
            t: &mut Tally,
            x: i32,
            z: i32,
            top: i32,
        ) {
            let sea = g.sea_level();
            t.tops.push(top);
            let profile = g.profile_alone(x, z);
            let cell = |y: i32| profile.cell(y);
            // The cave: air under the top, its roof's lowest cell and its floor's cell.
            let air: Vec<i32> = ((top - 40).max(3)..top)
                .filter(|&y| cell(y).kind == 0)
                .collect();
            let wet = top < sea;
            t.caves[usize::from(!wet)].0 += 1;
            if let (Some(&low), Some(&high)) = (air.first(), air.last()) {
                t.caves[usize::from(!wet)].1 += 1;
                t.roofs.push(top - high - 1);
                t.floors.push(top - low + 1);
                t.cells.0 += 1;
                t.cells.1 += usize::from(is(cell(low - 1), 3, 1));
            }
            if wet {
                t.wet.push(top);
                return;
            }
            t.dry.push(top);
            for (dx, dz) in [(1, 0), (0, 1)] {
                let other = g.natural_at(x + dx, z + dz).height;
                if other >= sea {
                    // 0 to 3: the conversion is exact.
                    t.steps[(other - top).unsigned_abs().min(3) as usize] += 1;
                }
            }
            let [sand, stone, grass] = self.caps.map(|(kind, value)| is(cell(top), kind, value));
            if let Some(at) = SAND_YS.iter().position(|&y| y == top) {
                t.sand[at].0 += 1;
                t.sand[at].1 += usize::from(sand);
            }
            if let Some(at) = self.grass_ys.iter().position(|&y| y == top) {
                t.grass[at].0 += 1;
                t.grass[at].1 += usize::from(grass);
            }
            if (104..=140).contains(&top) {
                t.stone.0 += 1;
                t.stone.1 += usize::from(stone);
            }
            if let Some(cap) = [sand, stone, grass].iter().position(|&c| c) {
                t.plants[cap].0 += 1;
                t.plants[cap].1 += usize::from(matches!(cell(top + 1).kind, 8 | 34));
            }
            if air.is_empty() && (sand || stone || grass) {
                // The cap's cells, then the dirt.
                let capped = (0..2).take_while(|&d| cell(top - d) == cell(top)).count() as i32;
                let dirt = (capped..20)
                    .take_while(|&d| is(cell(top - d), 1, 1) || is(cell(top - d), 1, 3))
                    .count();
                t.soil.0 += 1;
                let depth = capped + dirt as i32;
                t.soil.1 += usize::from(Some(depth) == soil::depth(Soil::Tree, x, z));
            }
        }
    }

    impl Extra for Flooded {
        fn metrics(&self, sample: &Sample, rows: &PathRows) -> Metrics {
            let mut m = Metrics::default();
            if wants_coast(rows) {
                coast_metrics(sample, &mut m);
            }
            let mut all = Tally {
                grass: vec![(0, 0); self.grass_ys.len()],
                ..Tally::default()
            };
            for (visit, world) in sample.worlds.iter().enumerate() {
                let g = &world.ground;
                let mut floor = Vec::new();
                for p in spread(g, &grounds(g, &sample.path), 12) {
                    self.read(g, &mut all, p.x, p.z, p.top);
                    if p.top < g.sea_level() && self.floor.contains(&p.top) {
                        floor.push(p.top);
                    }
                }
                let range = self.floor.clone();
                m.set(
                    format!("floor_pct_{}_{}.{visit}", range.start(), range.end()),
                    shares(&floor, range),
                );
            }
            let share = |(of, n): (usize, usize)| pct(n, of);
            let t = all;
            m.set("top_q", quantiles(&t.tops, self.qs));
            m.set("dry_pct", [pct(t.dry.len(), t.tops.len())]);
            if !t.dry.is_empty() {
                m.set("land_q", quantiles(&t.dry, &QS));
            }
            if !t.wet.is_empty() {
                m.set("bed_q", quantiles(&t.wet, &QS));
                let bed = t.wet.iter().filter(|&&y| y >= 98).count();
                m.set(
                    "bed_99_pct",
                    [pct(t.wet.iter().filter(|&&y| y == 99).count(), bed)],
                );
                m.set(
                    "breach_pct_wet",
                    [pct(t.wet.iter().filter(|&&y| y <= 62).count(), t.wet.len())],
                );
            }
            let steps: usize = t.steps.iter().sum();
            m.set("steps_dry_0_1_2_3up", t.steps.map(|s| pct(s, steps)));
            m.set("sand_pct_101_104", t.sand.map(share));
            m.set(
                "grass_pct_ys",
                t.grass.iter().map(|&g| share(g)).collect::<Vec<_>>(),
            );
            m.set("stone_pct_104_140", [share(t.stone)]);
            m.set("plant_pct_sand_stone_grass", t.plants.map(share));
            m.set("soil_tree_pct_dry", [share(t.soil)]);
            m.set("cave_pct_wet_dry", t.caves.map(share));
            if !t.roofs.is_empty() {
                let q50 = |v: &[i32]| quantiles(v, &[0.5])[0];
                m.set("cave_roof_floor_q50", [q50(&t.roofs), q50(&t.floors)]);
                m.set("cave_cell_pct", [share(t.cells)]);
            }
            m
        }
    }

    #[test]
    fn the_haunted_isles_and_their_shallows_match_the_capture() {
        // notes/water/plan.md D8 tests 1 and 2: the quantiles, the land share, the floor's pile at
        // 69 in both states, the caps by height, the cave band; the shallows' 98/99 bed and caves.
        let undead = Flooded {
            caps: [(20, 1), (3, 0), (2, 1)],
            qs: &QS,
            grass_ys: &[113, 115, 117, 119, 121, 123, 125],
            floor: 63..=69,
        };
        harness::check("flood-undead", &undead);
    }
}
