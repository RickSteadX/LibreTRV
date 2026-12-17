//! The open sea's ground, the start's and the open ocean's (`flood_ocean_01`, zones 0 and 5;
//! notes/water/plan.md D7, notes/water/gen-flood-ocean.md sections 4 and 8): nothing but a sea
//! floor under the water to the sea level.
//!
//! - **Floor.** The world's floor field ([`super::Pieces`]) mapped through the row's open or
//!   capped quantiles, as the world caps its floor (OBSERVED: c4, capped, 65 to 68 with 46 % at
//!   68; c6, open, 64 to 70). One field for every hex of both zones, so no seam between sea hexes.
//! - **Cells.** One sand cell (the biome row's surface), then the row's dirt until sand and dirt
//!   are the soil tree's depth, then stone (FACT the tree, OBSERVED 30,000 of 30,000 columns); the
//!   bedrock and kind 35 the foundation's.
//! - **Band.** A border band column is bare stone from its floor down, its top `band.drop` lower
//!   (OBSERVED: the sand neighbour 1 higher at 54 to 70 % of the band's inner edges; INFERRED).
//! - Nothing grows or lies on it (OBSERVED: no plant, rock, cave or ore); the pools are the
//!   layer's (data/tuning.yaml `land_pools`).

use std::sync::Arc;

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use super::super::toolbox::quantiles::Quantiles;
use super::super::toolbox::soil;
use super::super::{Build, ComposeAt, Layers, SettleAt, Settled, Shape, ShapeRow};
use super::Pieces;
use crate::adventure::solid;

/// A band column's bit in its `Natural`'s `extra`.
const BAND: u32 = 1;

/// The row's `params` block.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    floor: FloorMaps,
    band: BandParams,
    /// The soil under the sand, `[kind, value]`.
    dirt: (u16, u32),
    #[serde(rename = "src")]
    _src: String,
}

/// A ground's two maps of the world's floor field, `(q, height)` from `q` 0 to 1: the open
/// world's and the capped one's.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FloorMaps {
    pub(super) open: Vec<(f64, f64)>,
    pub(super) capped: Vec<(f64, f64)>,
    #[serde(rename = "src")]
    _src: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct BandParams {
    /// How much lower a band column's top lies than the floor around it.
    drop: i32,
    #[serde(rename = "src")]
    _src: String,
}

/// The shape of its row (`shape: ocean`).
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    Ok(Arc::new(Ocean::new(build)?))
}

/// The sea floor.
#[derive(Debug)]
struct Ocean {
    row: &'static ShapeRow,
    pieces: Pieces,
    map: Quantiles,
    drop: i32,
    sand: Cell,
    dirt: Cell,
    stone: Cell,
}

impl Ocean {
    fn new(build: &Build) -> Result<Self, String> {
        let pieces = Pieces::of(build)?;
        let params: Params = build.row.params()?;
        let map = pieces.floor.map(params.floor.open, params.floor.capped)?;
        let ground = &build.biome.ground;
        Ok(Self {
            row: build.row,
            pieces,
            map,
            drop: params.band.drop,
            sand: ground.surface,
            dirt: solid(params.dirt.0, params.dirt.1),
            stone: ground.stone,
        })
    }
}

impl Shape for Ocean {
    fn field(&self, x: i32, z: i32, _: f64) -> f64 {
        self.pieces.floor.height(&self.map, x, z)
    }

    /// The blended floor, a band column's lower; the sea over it.
    fn settle(&self, at: &SettleAt<'_>) -> Settled {
        let mut settled = Settled::plain(at.blended);
        // Within the column's heights: the conversion is exact.
        let own = self.field(at.x, at.z, 0.0).round() as i32;
        if (self.pieces.band).holds(&at.ctx, at.x, at.z, settled.height, own) {
            settled.height -= self.drop;
            settled.extra = BAND;
        }
        settled.liquid = self.pieces.sea.over(settled.height);
        settled
    }

    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        if at.natural.extra & BAND != 0 {
            return Layers::plain(self.stone, self.stone, 1, self.stone);
        }
        let depth = soil::depth(self.row.soil, at.x, at.z).unwrap_or(1);
        Layers::plain(self.sand, self.dirt, depth.max(1), self.stone)
    }

    fn reach(&self) -> f64 {
        self.row.reach()
    }

    /// The floor's median.
    fn base(&self) -> f64 {
        self.map.height(self.map.value_at(0.5))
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

/// The flood grounds' harness helpers (notes/water/plan.md D7 tests): each visit's interior
/// spread of block columns, as the notes' tables count them, and the ocean's fixture.
#[cfg(test)]
pub(super) mod tests {
    use libretrv_content::kiwi::Cell;

    use crate::adventure::AdventureGround;
    use crate::adventure::shapes::GroundCtx;
    use crate::adventure::shapes::data::Soil;
    use crate::adventure::shapes::harness::fixture::PathRows;
    use crate::adventure::shapes::harness::metrics::Metrics;
    use crate::adventure::shapes::harness::sample::{Sample, in_band};
    use crate::adventure::shapes::harness::{self, Extra};
    use crate::adventure::shapes::toolbox::soil;
    use crate::zones::Hex;

    /// How far from another ground a column of a ground's interior lies, at least (the notes').
    const INTERIOR: f64 = 24.0;

    /// The rings of hexes a Drowned World's grounds lie in: the Sea of Regret's at 16 and in.
    const RINGS: u32 = 16;

    /// A block column of a ground's spread and its natural top.
    #[derive(Debug, Clone, Copy)]
    pub(in super::super) struct Point {
        pub(in super::super) x: i32,
        pub(in super::super) z: i32,
        pub(in super::super) top: i32,
    }

    /// The ground indices of the path whose last part is `name` in `g`: zones and alternates.
    pub(in super::super) fn grounds(g: &AdventureGround, name: &str) -> Vec<usize> {
        let last = |path: &str| path.rsplit('/').next().unwrap_or(path).to_owned();
        let mut found = Vec::new();
        for (at, zone) in g.recipe.zones.iter().enumerate() {
            let Some(official) = zone.official else {
                continue;
            };
            if last(&official.path) == name {
                found.push(at);
            }
            if let Some((_, alternates)) = g.alternates.get(at) {
                let named = (official.sub_biomes.iter()).position(|path| last(path) == name);
                found.extend(named.map(|k| alternates.start + k));
            }
        }
        found
    }

    /// The interior block columns of the grounds `of` in `g` on a grid of `step` blocks: their
    /// warped hex's, off the spawn's plateau and the border bands, [`INTERIOR`] from another
    /// ground.
    pub(in super::super) fn spread(g: &AdventureGround, of: &[usize], step: i32) -> Vec<Point> {
        let ctx = GroundCtx::new(g, None);
        let size = g.layout.hex_size();
        let reach = size[0].max(size[1]);
        let hexes = (1..=RINGS).flat_map(|ring| Hex::ORIGIN.ring(ring));
        let mut points = Vec::new();
        for hex in std::iter::once(Hex::ORIGIN).chain(hexes) {
            if !g.ground_of(hex).is_some_and(|ground| of.contains(&ground)) {
                continue;
            }
            let [cx, cz] = hex.centre(size);
            // Within a world's coordinates: the conversions are exact.
            let span = |c: f32| {
                let low = ((c - reach) as i32).div_euclid(step) * step;
                (low..=(c + reach) as i32).step_by(step as usize)
            };
            for x in span(cx) {
                for z in span(cz) {
                    let ours = g.layout.column_hex(x, z) == hex
                        && g.plateau_weight(x, z) >= 1.0
                        && !in_band(g, x, z)
                        && ctx.borders(x, z).warped_zone >= INTERIOR;
                    if ours {
                        let top = g.natural_at(x, z).height;
                        points.push(Point { x, z, top });
                    }
                }
            }
        }
        points
    }

    /// How far from a sea's outline a coast's columns lie ([`coast`]), at most.
    const COAST: f64 = 24.0;

    /// The coast of the grounds `of` in `g`: their block columns whose nearest other ground is a
    /// sea's ([`crate::adventure::shapes::Coast`]), under [`COAST`] from its warped outline, each
    /// with that distance, off the spawn's plateau. Read across each straight border of one of
    /// their hexes with a sea's hex, its middle 80 blocks every 10, 0 to 30 blocks in.
    pub(in super::super) fn coast(g: &AdventureGround, of: &[usize]) -> Vec<(Point, f64)> {
        let sea = |hex: Hex| g.is_sea(g.ground_of(hex));
        let hexes = (1..=RINGS).flat_map(|ring| Hex::ORIGIN.ring(ring));
        let mut points = Vec::new();
        for hex in std::iter::once(Hex::ORIGIN).chain(hexes) {
            if !g.ground_of(hex).is_some_and(|ground| of.contains(&ground)) {
                continue;
            }
            let a = g.layout.site(hex).map(f64::from);
            for across in hex.ring(1).into_iter().filter(|&h| sea(h)) {
                let b = g.layout.site(across).map(f64::from);
                let length = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
                let u = [(b[0] - a[0]) / length, (b[1] - a[1]) / length];
                let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
                for t in (-40..=40).step_by(10) {
                    for s in 0..=30 {
                        let (s, t) = (f64::from(s), f64::from(t));
                        // Within a world's coordinates: the conversions are exact.
                        let x = (mid[0] - s * u[0] - t * u[1]).floor() as i32;
                        let z = (mid[1] - s * u[1] + t * u[0]).floor() as i32;
                        if g.plateau_weight(x, z) < 1.0 {
                            continue;
                        }
                        let natural = g.natural_at(x, z);
                        if !natural.zone.is_some_and(|ground| of.contains(&ground)) {
                            continue;
                        }
                        let beside = g.beside_at(x, z, COAST);
                        let nearest = (beside.iter()).min_by(|a, b| a.1.total_cmp(&b.1));
                        if let Some(&(_, d, true)) = nearest {
                            points.push((
                                Point {
                                    x,
                                    z,
                                    top: natural.height,
                                },
                                d,
                            ));
                        }
                    }
                }
            }
        }
        points.sort_unstable_by_key(|(p, _)| (p.x, p.z));
        points.dedup_by_key(|(p, _)| (p.x, p.z));
        points
    }

    /// A coast's metrics ([`coast`]) over the visits of `sample`: `coast_dry_pct`, the dry share
    /// of its columns 0 to 4, 4 to 8, 8 to 12, 12 to 16 and 16 to 24 blocks from the sea's
    /// outline; `coast_steep_pct`, the share of its dry columns' steps down to a wet neighbour
    /// that are 3 or more.
    pub(in super::super) fn coast_metrics(sample: &Sample, m: &mut Metrics) {
        const BINS: [f64; 5] = [4.0, 8.0, 12.0, 16.0, COAST];
        let (mut columns, mut dry) = ([0usize; 5], [0usize; 5]);
        let (mut steps, mut steep) = (0, 0);
        for world in &sample.worlds {
            let g = &world.ground;
            let sea = g.sea_level();
            for (p, d) in coast(g, &grounds(g, &sample.path)) {
                let bin = BINS.iter().position(|&end| d < end).unwrap_or(4);
                columns[bin] += 1;
                if p.top < sea {
                    continue;
                }
                dry[bin] += 1;
                for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let next = g.natural_at(p.x + dx, p.z + dz).height;
                    if next < sea {
                        steps += 1;
                        steep += usize::from(p.top - next >= 3);
                    }
                }
            }
        }
        let shares: Vec<f64> = (0..5).map(|bin| pct(dry[bin], columns[bin])).collect();
        m.set("coast_dry_pct", shares);
        m.set("coast_steep_pct", [pct(steep, steps)]);
    }

    /// Whether `rows` check a coast's metrics ([`coast_metrics`]): they cost a walk of its coasts.
    pub(in super::super) fn wants_coast(rows: &PathRows) -> bool {
        (rows.quick.keys())
            .chain(rows.full.keys())
            .any(|key| key.starts_with("coast_"))
    }

    /// The share of `values` at each of `range`, in percent.
    pub(in super::super) fn shares(
        values: &[i32],
        range: std::ops::RangeInclusive<i32>,
    ) -> Vec<f64> {
        let all = values.len().max(1) as f64;
        (range.map(|v| values.iter().filter(|&&t| t == v).count() as f64 * 100.0 / all)).collect()
    }

    /// The quantiles `qs` of `values`, nearest rank.
    pub(in super::super) fn quantiles(values: &[i32], qs: &[f64]) -> Vec<f64> {
        let mut sorted = values.to_vec();
        sorted.sort_unstable();
        let last = sorted.len().saturating_sub(1) as f64;
        // 0 to the last: the conversions are exact after the rounding.
        let at = |q: f64| {
            f64::from(
                sorted
                    .get((q * last).round() as usize)
                    .copied()
                    .unwrap_or(0),
            )
        };
        qs.iter().map(|&q| at(q)).collect()
    }

    /// `a` of `b` in percent, 0 of none.
    pub(in super::super) fn pct(a: usize, b: usize) -> f64 {
        a as f64 * 100.0 / b.max(1) as f64
    }

    /// Whether `cell` is the solid `kind:value`.
    pub(in super::super) fn is(cell: Cell, kind: u16, value: u32) -> bool {
        cell.kind == kind && cell.data & 0x00FF_FFFF == value
    }

    /// The ocean's metrics: per visit, its interior floor's shares of 64 to 70; over both, the
    /// steps between neighbours, the sand top, the soil and the water.
    struct Ocean;

    impl Extra for Ocean {
        fn metrics(&self, sample: &Sample, _: &PathRows) -> Metrics {
            let mut m = Metrics::default();
            let (mut steps, mut pairs) = ([0usize; 3], 0);
            let (mut sand, mut tree, mut topped, mut read) = (0, 0, 0, 0);
            for (visit, world) in sample.worlds.iter().enumerate() {
                let g = &world.ground;
                let points = spread(g, &grounds(g, &sample.path), 8);
                let tops: Vec<i32> = points.iter().map(|p| p.top).collect();
                m.set(format!("floor_pct_64_70.{visit}"), shares(&tops, 64..=70));
                for (n, p) in points.iter().enumerate() {
                    for (dx, dz) in [(1, 0), (0, 1)] {
                        let step = (g.natural_at(p.x + dx, p.z + dz).height - p.top).abs();
                        // 0, 1 or 2: the conversion is exact.
                        steps[step.min(2) as usize] += 1;
                        pairs += 1;
                    }
                    if n % 4 != 0 {
                        continue;
                    }
                    // One sand cell, dirt under it to the soil tree's depth, then stone.
                    let profile = g.profile_alone(p.x, p.z);
                    let soil = (0..16)
                        .take_while(|&d| {
                            let cell = profile.cell(p.top - d);
                            is(cell, 20, 1) || is(cell, 1, 0)
                        })
                        .count();
                    read += 1;
                    sand += usize::from(is(profile.cell(p.top), 20, 1));
                    tree += usize::from(Some(soil as i32) == soil::depth(Soil::Tree, p.x, p.z));
                    topped += usize::from(g.water_top(p.x, p.z) == g.sea_level());
                }
            }
            m.set("steps_0_1_2up", steps.map(|s| pct(s, pairs)));
            m.set("sand_top_pct", [pct(sand, read)]);
            m.set("soil_tree_pct_wet", [pct(tree, read)]);
            m.set("water_top_pct", [pct(topped, read)]);
            m
        }
    }

    #[test]
    fn the_ocean_matches_the_capture() {
        // notes/water/plan.md D7 test 1: both floor maps (c4 capped, c6 open) and the steps.
        harness::check("flood-ocean", &Ocean);
    }
}
