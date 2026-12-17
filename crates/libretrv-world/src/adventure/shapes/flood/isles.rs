//! The Treasure Isles' ground (`flood_isletreasure`, zone 4; notes/water/plan.md D9a,
//! notes/water/gen-flood-isletreasure.md section 15): the Lost Isles' sea floor and islands
//! ([`super::super::isles`]) 40 blocks higher, under the Drowned World's sea at 100 (OBSERVED: the
//! 5-wide walls' profile the Lost Isles' + 40, the shelf mask's autocorrelation theirs).
//!
//! OBSERVED against the Lost Isles: the shelf rarer (40-43 % of the open sea), no islet under
//! about 400 columns, tops rising slower inland, a flank a block wider, every top up to 101 sand
//! and coarser sand patches over it, plants on sand as on grass. Each floor's and cap's shares are
//! its row's, the noises cut at their quantiles; the world's floor cap picks the deep floor's open
//! or capped shares. Shared with the flood grounds ([`Pieces`]): the sea, and the border band, where
//! the sand lies straight on the stone.

use std::sync::Arc;

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use super::super::isles::floor::{self, Apron, Floor, Mask, Texture, Wall};
use super::super::isles::islands::{self, Islands};
use super::super::toolbox::band::Band;
use super::super::toolbox::noise::{Node, Sampler, Simplex, simplex_sampler};
use super::super::toolbox::quantiles::Quantiles;
use super::super::toolbox::sea::Sea;
use super::super::toolbox::soil;
use super::super::{AltStone, Build, ComposeAt, Layers, SettleAt, Settled, Shape, ShapeRow};
use super::Pieces;
use crate::adventure::SAND_DEPTH;

/// The salt of the beach's noise's offset (ours).
const BEACH: u64 = 0xF100_D150;

/// A row's `params` block.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    mask: MaskRow,
    wall: Wall,
    apron: Apron,
    deep: Levels,
    shelf: Levels,
    islands: islands::Params,
    beach: Beach,
    #[serde(rename = "src")]
    _src: String,
}

/// The shelf mask ([`Mask`]), its level its `quantile` quantile.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct MaskRow {
    octaves: i32,
    scale: f32,
    quantile: f64,
}

/// A floor's levels from `base` up, each one's share of the floor in percent: `open`, and in a
/// world that caps its floor `capped` (`open` where left out); a one-octave noise of `scale` cut
/// at its quantiles for them ([`Texture`]).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Levels {
    base: f64,
    scale: f32,
    open: Vec<f64>,
    #[serde(default)]
    capped: Option<Vec<f64>>,
}

/// Which land tops are sand: per top `[y, share]` the percent that is, by a one-octave noise of
/// `scale`; tops under the first all sand, over the last none.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Beach {
    scale: f32,
    sand: Vec<[f64; 2]>,
}

/// The noise value at each running total of `shares` but the last: the cuts that give levels in
/// turn those shares of the columns.
fn cuts(noise: &Sampler, shares: &[f64]) -> Result<Vec<f32>, String> {
    let total: f64 = shares.iter().sum();
    if shares.iter().any(|&share| share < 0.0) || total.is_nan() || total <= 0.0 {
        return Err("levels: shares of 0 or more, some over 0".to_owned());
    }
    let quantiles = Quantiles::new(noise, vec![(0.0, 0.0), (1.0, 1.0)])?;
    let mut running = 0.0;
    let firsts = &shares[..shares.len() - 1];
    Ok((firsts.iter())
        .map(|&share| {
            running += share;
            quantiles.value_at(running / total)
        })
        .collect())
}

impl Levels {
    /// The floor's texture in a world that caps its floor or not.
    fn texture(&self, capped: bool) -> Result<Texture, String> {
        let shares = (self.capped.as_ref())
            .filter(|_| capped)
            .unwrap_or(&self.open);
        let noise = simplex_sampler(1, self.scale, 0.0, 1.0);
        Ok(Texture {
            base: self.base,
            scale: self.scale,
            cuts: cuts(&noise, shares)?,
        })
    }
}

/// The shape of its row (`shape: isles`).
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    Ok(Arc::new(TreasureIsles::new(build)?))
}

/// The Treasure Isles' ground.
#[derive(Debug)]
struct TreasureIsles {
    row: &'static ShapeRow,
    floor: Floor,
    islands: Islands,
    beach: Sampler,
    /// From which noise value each top from `beach_from` up is sand.
    sand_cuts: Vec<f32>,
    beach_from: i32,
    sea: Sea,
    band: Band,
    grass: Cell,
    dirt: Cell,
    stone: Cell,
    sand: Cell,
}

impl TreasureIsles {
    fn new(build: &Build) -> Result<Self, String> {
        let pieces = Pieces::of(build)?;
        let params: Params = build.row.params()?;
        let ground = &build.biome.ground;
        // Its row's shore, else (a sea's row) its surface.
        let sand = ground.shore.unwrap_or(ground.surface);
        let capped = pieces.floor.capped();
        let mask = params.mask;
        let mask_noise =
            Sampler::new(Node::Simplex(Simplex::octaves(mask.octaves))).scale(mask.scale);
        let mask_quantiles = Quantiles::new(&mask_noise, vec![(0.0, 0.0), (1.0, 1.0)])?;
        let beach = &params.beach;
        let ys: Vec<f64> = beach.sand.iter().map(|&[y, _]| y).collect();
        let first = ys.first().copied().ok_or("beach: no sand share")?;
        if ys.windows(2).any(|pair| pair[1] != pair[0] + 1.0) {
            return Err("beach: the sand shares' tops one after another".to_owned());
        }
        let beach_noise = simplex_sampler(1, beach.scale, 0.0, 1.0);
        let beach_quantiles = Quantiles::new(&beach_noise, vec![(0.0, 0.0), (1.0, 1.0)])?;
        let seed = build.seeds.key;
        Ok(Self {
            row: build.row,
            floor: Floor::new(
                Mask {
                    octaves: mask.octaves,
                    scale: mask.scale,
                    level: f64::from(mask_quantiles.value_at(mask.quantile)),
                },
                params.wall,
                params.apron,
                params.deep.texture(capped)?,
                params.shelf.texture(capped)?,
                seed,
            ),
            islands: Islands::new(params.islands, seed)?,
            beach: beach_noise.offset(floor::offset(seed, BEACH)),
            sand_cuts: (beach.sand.iter())
                .map(|&[_, share]| beach_quantiles.value_at(1.0 - share / 100.0))
                .collect(),
            // A top's height: the conversion is exact.
            beach_from: first as i32,
            sea: pieces.sea,
            band: pieces.band,
            grass: ground.surface,
            dirt: ground.soil,
            stone: ground.stone,
            sand,
        })
    }

    /// Whether the top of the block column `(x, z)` at `height` is sand: under the beach's tops,
    /// and on them where its noise reaches the top's cut.
    fn sandy(&self, x: i32, z: i32, height: i32) -> bool {
        let Ok(at) = usize::try_from(height - self.beach_from) else {
            return true;
        };
        let Some(&cut) = self.sand_cuts.get(at) else {
            return false;
        };
        // Block coordinates of a world are well within an f32's whole numbers.
        self.beach.eval2(x as f32, z as f32) >= cut
    }

    /// Sand two deep, then the soil tree's dirt (the sand counts), then stone.
    fn sand_over_dirt(&self, depth: i32) -> Layers {
        let mut layers = Layers::plain(self.sand, self.sand, SAND_DEPTH, self.stone);
        if depth > SAND_DEPTH {
            layers.alt[0] = Some(AltStone {
                from_depth: SAND_DEPTH,
                to_depth: depth - 1,
                cell: self.dirt,
            });
        }
        layers
    }
}

impl Shape for TreasureIsles {
    /// The sea floor, an island over it where one reaches.
    fn field(&self, x: i32, z: i32, _: f64) -> f64 {
        let floor = self.floor.height(x, z);
        self.islands
            .height(x, z)
            .map_or(floor, |island| island.max(floor))
    }

    /// The sea over every column under its level.
    fn settle(&self, at: &SettleAt<'_>) -> Settled {
        let mut settled = Settled::plain(at.blended);
        settled.liquid = self.sea.over(settled.height);
        settled
    }

    /// The beach's and the sea floor's sand over the dirt, the land's grass over it; in the band
    /// the sand on the stone.
    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        let (x, z, top) = (at.x, at.z, at.natural.height);
        if top < self.sea.level {
            // Within the column's height: the conversion is exact after the rounding.
            let own = self.field(x, z, 0.0).round() as i32;
            if self.band.holds(&at.ctx(), x, z, top, own) {
                return Layers::plain(self.sand, self.sand, SAND_DEPTH, self.stone);
            }
        }
        let depth = soil::depth(self.row.soil, x, z).unwrap_or(SAND_DEPTH);
        if self.sandy(x, z, at.height) {
            self.sand_over_dirt(depth)
        } else {
            Layers::plain(self.grass, self.dirt, depth, self.stone)
        }
    }

    fn reach(&self) -> f64 {
        self.row.reach()
    }

    fn base(&self) -> f64 {
        f64::from(self.sea.level)
    }

    /// Two flat floors with walls between.
    #[cfg(test)]
    fn stepped(&self) -> bool {
        true
    }

    fn version(&self) -> u32 {
        super::version()
    }

    /// The sea's water is the shape's own ([`Sea`]).
    fn floods(&self) -> bool {
        false
    }

    /// None: its sand is its land as much as its grass (OBSERVED: plants and decorations on both).
    fn shore(&self) -> Option<Cell> {
        None
    }

    fn tunnels(&self) -> f64 {
        self.row.tunnels()
    }
}

#[cfg(test)]
mod tests {
    //! The Treasure Isles against the capture (D9a test 1; the fixture
    //! tests/fixtures/biome_acceptance/flood-isles.yaml).

    use crate::adventure::shapes::GroundCtx;
    use crate::adventure::shapes::data::Soil;
    use crate::adventure::shapes::harness::fixture::PathRows;
    use crate::adventure::shapes::harness::metrics::Metrics;
    use crate::adventure::shapes::harness::sample::{BLOCK_COLUMNS, MapColumn, Run, Sample, World};
    use crate::adventure::shapes::harness::{self, Extra};
    use crate::adventure::shapes::toolbox::soil;
    use crate::block_kinds;
    use crate::columns::COLUMN_EDGE;

    /// The sea's top (OBSERVED).
    const SEA: i32 = 100;

    /// Kinds left out of the ground: glass, trees, prefabs, glows, updrafts (the toolkit's).
    const DROP: [u16; 7] = [18, 21, 23, 54, 55, 56, 159];

    /// The ground's plants, kind and value.
    const PLANTS: [(u16, u32); 3] = [(34, 32), (8, 18), (8, 17)];

    /// The far field: this far from other zones (the note's `d >= 64`).
    const FAR: f64 = 64.0;

    /// The island tops' inland distance bins (1-4, 5-11, 12-22, 23-29), and how far from other
    /// zones their columns lie.
    const INLAND: [(f64, f64); 4] = [(0.5, 4.5), (4.5, 11.5), (11.5, 22.5), (22.5, 29.5)];
    const INLAND_FAR: f64 = 32.0;

    /// How far around a map column its inland distances look, in blocks.
    const MARGIN: i32 = 32;

    /// The counts of one world.
    #[derive(Default)]
    struct Tally {
        columns: u64,
        ruled: u64,
        wet: u64,
        sea_top: u64,
        /// Far columns by class: deep, wall, shelf, rise, land.
        far: [u64; 5],
        far_high: u64,
        deep: [u64; 4],
        shelf: [u64; 5],
        land: [u64; 5],
        sand: [u64; 5],
        all_land: u64,
        plants: [u64; 3],
        inland: [Vec<i32>; 4],
        /// Dry columns whose natural ground stands 1, and 2 or more, over all eight around.
        lone: [u64; 2],
    }

    impl Tally {
        fn add(&mut self, other: Self) {
            let sum = |a: &mut [u64], b: &[u64]| a.iter_mut().zip(b).for_each(|(a, b)| *a += b);
            self.columns += other.columns;
            self.ruled += other.ruled;
            self.wet += other.wet;
            self.sea_top += other.sea_top;
            sum(&mut self.far, &other.far);
            self.far_high += other.far_high;
            sum(&mut self.deep, &other.deep);
            sum(&mut self.shelf, &other.shelf);
            sum(&mut self.land, &other.land);
            sum(&mut self.sand, &other.sand);
            self.all_land += other.all_land;
            sum(&mut self.plants, &other.plants);
            sum(&mut self.lone, &other.lone);
            for (a, b) in self.inland.iter_mut().zip(other.inland) {
                a.extend(b);
            }
        }

        fn of(world: &World) -> Self {
            let mut tally = Self::default();
            for column in &world.columns {
                tally.column(world, column);
            }
            tally
        }

        /// The counts of one map column.
        fn column(&mut self, world: &World, column: &MapColumn) {
            let g = &world.ground;
            let mut land = Vec::new();
            for i in (0..BLOCK_COLUMNS).filter(|&i| column.own[i]) {
                let [x, z] = column.at(i);
                let runs = column.runs(i);
                let ground: Vec<&Run> = (runs.iter())
                    .filter(|run| {
                        block_kinds::collides(run.cell.kind) && !DROP.contains(&run.cell.kind)
                    })
                    .collect();
                let Some(top) = ground.last().map(|run| i32::from(run.high)) else {
                    continue;
                };
                let liquid = (runs.iter())
                    .filter(|run| block_kinds::liquid(run.cell.kind))
                    .map(|run| i32::from(run.high))
                    .max()
                    .filter(|&liquid| liquid > top);
                self.columns += 1;
                self.ruled += u64::from(stacked(&ground, x, z, top));
                if let Some(liquid) = liquid {
                    self.wet += 1;
                    self.sea_top += u64::from(liquid == SEA);
                }
                let dry = liquid.is_none() && top >= SEA;
                let far = GroundCtx::new(g, None).borders(x, z).warped_zone;
                if dry {
                    self.all_land += 1;
                    let height = |dx: i32, dz: i32| g.natural_at(x + dx, z + dz).height;
                    let around = (-1..=1).flat_map(|dx| (-1..=1).map(move |dz| (dx, dz)));
                    let around = around.filter(|&step| step != (0, 0));
                    let own = height(0, 0);
                    let over = around.map(|(dx, dz)| own - height(dx, dz)).min();
                    if let Some(at) = over.and_then(|over| usize::try_from(over.min(2) - 1).ok()) {
                        self.lone[at] += 1;
                    }
                    let plant = runs.iter().find(|run| i32::from(run.low) == top + 1);
                    for (n, &(kind, value)) in self.plants.iter_mut().zip(&PLANTS) {
                        *n += u64::from(
                            plant.is_some_and(|p| (p.cell.kind, p.value()) == (kind, value)),
                        );
                    }
                    if let Ok(at) = usize::try_from(top - SEA)
                        && at < 5
                    {
                        self.land[at] += 1;
                        let sand = ground.last().is_some_and(|run| run.cell.kind == 20);
                        self.sand[at] += u64::from(sand);
                    }
                    if far >= INLAND_FAR {
                        land.push((i, top));
                    }
                }
                if far < FAR {
                    continue;
                }
                let class = match top {
                    _ if dry => 4,
                    ..=61 => 0,
                    62..=81 => 1,
                    82..=86 => 2,
                    _ => 3,
                };
                self.far[class] += 1;
                self.far_high += u64::from(dry && top > 104);
                if let Some(n) = usize::try_from(top - 58)
                    .ok()
                    .and_then(|at| self.deep.get_mut(at))
                {
                    *n += u64::from(class == 0);
                }
                if let Some(n) = usize::try_from(top - 82)
                    .ok()
                    .and_then(|at| self.shelf.get_mut(at))
                {
                    *n += u64::from(class == 2);
                }
            }
            if !land.is_empty() {
                let inland = inland(world, column.origin);
                for (i, top) in land {
                    let d = inland[i];
                    if let Some(bin) = INLAND
                        .iter()
                        .position(|&(low, high)| (low..high).contains(&d))
                    {
                        self.inland[bin].push(top);
                    }
                }
            }
        }
    }

    /// Each block column's chamfer distance (1, 1.414) inland from the nearest wet column, of the
    /// map column at `origin`: its natural ground's, [`MARGIN`] around it read.
    fn inland(world: &World, origin: [i32; 2]) -> Vec<f64> {
        let side = COLUMN_EDGE + 2 * MARGIN;
        // A window of a few thousand: the conversions are exact.
        let at = |i: i32, j: i32| (i * side + j) as usize;
        let mut d: Vec<f64> = (0..side * side)
            .map(|k| {
                let (x, z) = (origin[0] - MARGIN + k / side, origin[1] - MARGIN + k % side);
                if world.ground.natural_at(x, z).height < SEA {
                    0.0
                } else {
                    f64::INFINITY
                }
            })
            .collect();
        let steps = [
            (-1, -1, 2f64.sqrt()),
            (-1, 0, 1.0),
            (-1, 1, 2f64.sqrt()),
            (0, -1, 1.0),
        ];
        let inside = |i: i32, j: i32| (0..side).contains(&i) && (0..side).contains(&j);
        for pass in [1, -1] {
            let range: Vec<i32> = if pass == 1 {
                (0..side).collect()
            } else {
                (0..side).rev().collect()
            };
            for &i in &range {
                for &j in &range {
                    for &(di, dj, step) in &steps {
                        let (ni, nj) = (i + pass * di, j + pass * dj);
                        if inside(ni, nj) {
                            d[at(i, j)] = d[at(i, j)].min(d[at(ni, nj)] + step);
                        }
                    }
                }
            }
        }
        (0..BLOCK_COLUMNS)
            .map(|i| {
                // Within a map column: the conversions are exact.
                let (lx, lz) = ((i / 16) as i32, (i % 16) as i32);
                d[at(lx + MARGIN, lz + MARGIN)]
            })
            .collect()
    }

    /// Whether a column's top run is the capture's stack: sand two deep (under the sea, on the
    /// beach) or grass one, then dirt down to the soil tree's depth, then stone.
    fn stacked(ground: &[&Run], x: i32, z: i32, top: i32) -> bool {
        let depth = soil::depth(Soil::Tree, x, z).expect("the tree");
        let mut stack = Vec::new();
        let mut at = top;
        for run in ground.iter().rev() {
            if i32::from(run.high) != at {
                break;
            }
            let thick = i32::from(run.high) - i32::from(run.low) + 1;
            stack.push((run.cell.kind, run.value(), thick));
            at = i32::from(run.low) - 1;
        }
        let is = |n: usize, cell: (u16, u32), thick: i32| {
            stack
                .get(n)
                .is_some_and(|&(k, v, t)| (k, v) == cell && t == thick)
        };
        let stone = stack.get(2).is_some_and(|&(k, v, _)| (k, v) == (3, 0));
        let sandy = is(0, (20, 1), 2) && is(1, (1, 9), depth - 2);
        let grassy = is(0, (2, 10), 1) && is(1, (1, 9), depth - 1);
        (sandy || grassy) && stone
    }

    /// The median of `tops`, none for none.
    fn median(tops: &mut [i32]) -> f64 {
        tops.sort_unstable();
        tops.get(tops.len() / 2)
            .map_or(f64::NAN, |&top| f64::from(top))
    }

    struct Treasure;

    impl Extra for Treasure {
        fn metrics(&self, sample: &Sample, _: &PathRows) -> Metrics {
            let mut tally = Tally::default();
            std::thread::scope(|scope| {
                let worlds: Vec<_> = (sample.worlds.iter())
                    .map(|world| scope.spawn(move || Tally::of(world)))
                    .collect();
                for world in worlds {
                    tally.add(world.join().expect("a world's tally"));
                }
            });
            let pct = |n: u64, of: u64| 100.0 * n as f64 / of.max(1) as f64;
            let shares = |counts: &[u64]| {
                let all = counts.iter().sum();
                counts.iter().map(|&n| pct(n, all)).collect::<Vec<_>>()
            };
            let mut m = Metrics::default();
            m.set("stack_rule_pct", [pct(tally.ruled, tally.columns)]);
            m.set("sea_top_pct", [pct(tally.sea_top, tally.wet)]);
            m.set("top_over_104_pct", [pct(tally.far_high, tally.far[4])]);
            m.set("far_classes", shares(&tally.far));
            m.set(
                "shelf_of_sea_pct",
                [pct(tally.far[2], tally.far[..3].iter().sum())],
            );
            m.set("deep_levels", shares(&tally.deep));
            m.set("shelf_levels", shares(&tally.shelf));
            let sand = (tally.sand.iter().zip(&tally.land)).map(|(&s, &n)| pct(s, n));
            m.set("sand_by_top", sand.collect::<Vec<_>>());
            m.set(
                "plants_pct",
                tally.plants.map(|n| pct(n, tally.all_land)).to_vec(),
            );
            let per_10k = |n: u64| 1e4 * n as f64 / tally.all_land.max(1) as f64;
            m.set("lone_per_10k", tally.lone.map(per_10k).to_vec());
            m.set(
                "inland_tops",
                tally.inland.map(|mut tops| median(&mut tops)).to_vec(),
            );
            m
        }
    }

    #[test]
    fn the_treasure_isles_match_the_capture() {
        // The fixture's quick rows with every cargo test, all of its rows under TRV_BIOME_FULL=1.
        harness::check("flood-isles", &Treasure);
    }
}
