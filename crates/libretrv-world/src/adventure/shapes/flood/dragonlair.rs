//! The sea dragon's and Flakbeard's ground (`flood_dragonlair`, zones 8 and 7; notes/water/plan.md
//! D9a, notes/water/gen-flood-dragonlair.md sections 4 and 9): a flat sea floor at 61 to 65 under
//! the Drowned World's sea, sand two deep, the soil tree's dirt under it, then stone. Nothing
//! else: no land, plant, rock, cave or ore (OBSERVED, zone 8).
//!
//! Zone 7's WORLD_DATA names this biome's path (OBSERVED), so it reads this row, the isles' layers
//! adding what they place at sea. The floor: the row's shares of each level, a noise cut at its
//! quantiles; the world's floor cap picks the open or capped shares. INFERRED fit (the noise
//! UNKNOWN, not a seedless exe simplex): the exe's simplex of 5 octaves at scale 112 with a world
//! offset, whose autocorrelation and steps match the capture's (0.955 at lag 1 to 0.17 at 32; 92 %
//! of the steps 0). Shared with the flood grounds ([`Pieces`]): the sea, and the border band, where
//! the sand lies straight on the stone.

use std::sync::Arc;

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use super::super::toolbox::band::Band;
use super::super::toolbox::noise::{Sampler, simplex_sampler};
use super::super::toolbox::quantiles::Quantiles;
use super::super::toolbox::sea::Sea;
use super::super::toolbox::soil;
use super::super::{AltStone, Build, ComposeAt, Layers, SettleAt, Settled, Shape, ShapeRow};
use super::Pieces;
use crate::adventure::SAND_DEPTH;
use crate::worldgen::mix;

/// The salt of the floor noise's offset (ours).
const FLOOR: u64 = 0xF100_D1A1;

/// A row's `params` block.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    /// The floor's noise: the exe's `simplex` of `octaves` octaves at `scale`.
    octaves: i32,
    scale: f32,
    /// The floor's lowest level.
    base: f64,
    /// Each level's share of the floor from `base` up, in percent, and in a world that caps its
    /// floor (`open`'s where left out).
    open: Vec<f64>,
    #[serde(default)]
    capped: Option<Vec<f64>>,
    #[serde(rename = "src")]
    _src: String,
}

/// The heights a floor's quantiles map to for `shares` of its levels from `base` up: each level
/// from half a block under it to half over, so that the field rounds to it on its share and runs
/// on without a step.
fn heights(base: f64, shares: &[f64]) -> Vec<(f64, f64)> {
    let total: f64 = shares.iter().sum();
    let mut rows = vec![(0.0, base - 0.5)];
    let mut running = 0.0;
    for (at, share) in shares.iter().enumerate() {
        running += share;
        // A few levels: the conversion is exact.
        rows.push(((running / total).min(1.0), base + at as f64 + 0.5));
    }
    if let Some(last) = rows.last_mut() {
        last.0 = 1.0;
    }
    rows
}

/// A noise's offset in `seed`'s world: whole blocks within 32,768 either way.
fn offset(seed: u64) -> [f32; 2] {
    let word = mix(seed ^ FLOOR);
    // 16 bits each: the conversions are exact.
    let along = |bits: u64| (bits & 0xFFFF) as f32 - 32_768.0;
    [along(word), along(word >> 16)]
}

/// The shape of its row (`shape: dragonlair`).
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    Ok(Arc::new(Dragonlair::new(build)?))
}

/// The dragon lairs' sea floor.
#[derive(Debug)]
struct Dragonlair {
    row: &'static ShapeRow,
    noise: Sampler,
    floor: Quantiles,
    base: f64,
    sea: Sea,
    band: Band,
    sand: Cell,
    dirt: Cell,
    stone: Cell,
}

impl Dragonlair {
    fn new(build: &Build) -> Result<Self, String> {
        let pieces = Pieces::of(build)?;
        let params: Params = build.row.params()?;
        let shares = (params.capped.as_ref())
            .filter(|_| pieces.floor.capped())
            .unwrap_or(&params.open);
        if shares.is_empty() || shares.iter().any(|&share| share <= 0.0) {
            return Err("open, capped: each level's share over 0".to_owned());
        }
        let noise = simplex_sampler(params.octaves, params.scale, 0.0, 1.0);
        let floor = Quantiles::new(&noise, heights(params.base, shares))?;
        let ground = &build.biome.ground;
        Ok(Self {
            row: build.row,
            // Zones 7 and 8 read one row: one field across the world's lairs.
            noise: noise.offset(offset(build.seeds.key)),
            floor,
            base: params.base,
            sea: pieces.sea,
            band: pieces.band,
            sand: ground.surface,
            dirt: ground.soil,
            stone: ground.stone,
        })
    }
}

impl Shape for Dragonlair {
    fn field(&self, x: i32, z: i32, _: f64) -> f64 {
        // Block coordinates of a world are well within an f32's whole numbers.
        self.floor.height(self.noise.eval2(x as f32, z as f32))
    }

    /// The sea over every column under its level.
    fn settle(&self, at: &SettleAt<'_>) -> Settled {
        let mut settled = Settled::plain(at.blended);
        settled.liquid = self.sea.over(settled.height);
        settled
    }

    /// Sand two deep, then the soil tree's dirt (the sand counts), then stone; in the band the
    /// sand on the stone (OBSERVED, sections 4.3 and 4.4).
    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        let (x, z, top) = (at.x, at.z, at.natural.height);
        let mut layers = Layers::plain(self.sand, self.sand, SAND_DEPTH, self.stone);
        if top < self.sea.level {
            // Within the column's height: the conversion is exact after the rounding.
            let own = self.field(x, z, 0.0).round() as i32;
            if self.band.holds(&at.ctx(), x, z, top, own) {
                return layers;
            }
        }
        let depth = soil::depth(self.row.soil, x, z).unwrap_or(SAND_DEPTH);
        if depth > SAND_DEPTH {
            layers.alt[0] = Some(AltStone {
                from_depth: SAND_DEPTH,
                to_depth: depth - 1,
                cell: self.dirt,
            });
        }
        layers
    }

    fn reach(&self) -> f64 {
        self.row.reach()
    }

    fn base(&self) -> f64 {
        self.base
    }

    fn version(&self) -> u32 {
        super::version()
    }

    /// The sea's water is the shape's own ([`Sea`]).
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
    //! The dragon lairs' ground against the capture (D9a test 2; the fixture
    //! tests/fixtures/biome_acceptance/flood-dragonlair.yaml), and zone 7 on it.

    use crate::adventure::shapes::GroundCtx;
    use crate::adventure::shapes::data::Soil;
    use crate::adventure::shapes::harness::fixture::PathRows;
    use crate::adventure::shapes::harness::metrics::{self, Metrics};
    use crate::adventure::shapes::harness::sample::{BLOCK_COLUMNS, Run, Sample, World};
    use crate::adventure::shapes::harness::{self, Extra};
    use crate::adventure::shapes::toolbox::soil;
    use crate::adventure::{AdventureGround, SAND, water};
    use crate::block_kinds;
    use crate::columns::ShellTemplate;
    use crate::worlds::{TierWorld, WorldKey, ZoneLevel};
    use crate::zones::Hex;

    /// The sea's top (OBSERVED).
    const SEA: i32 = 100;

    /// The zones' keys: Flakbeard's (7) and the sea dragon's (8).
    const FLAKBEARD: &str = "adventure2/flood/flood_isletreasure_flakbeard";
    const DRAGON: &str = "adventure2/flood/flood_dragonlair";

    /// The interior: this far inside the zone's border (the note's 24, section 4).
    const INTERIOR: f64 = 24.0;

    /// The index of the zone `key` of `g`.
    fn zone(g: &AdventureGround, key: &str) -> usize {
        (g.recipe().zones.iter())
            .position(|zone| zone.official.is_some_and(|official| official.key == key))
            .expect("the zone")
    }

    /// The counts of one world.
    #[derive(Default)]
    struct Tally {
        columns: u64,
        ruled: u64,
        sea_top: u64,
        dry: u64,
        interior: [u64; 5],
        zones: [u64; 2],
    }

    impl Tally {
        fn add(&mut self, other: &Self) {
            let sum = |a: &mut [u64], b: &[u64]| a.iter_mut().zip(b).for_each(|(a, b)| *a += b);
            self.columns += other.columns;
            self.ruled += other.ruled;
            self.sea_top += other.sea_top;
            self.dry += other.dry;
            sum(&mut self.interior, &other.interior);
            sum(&mut self.zones, &other.zones);
        }

        fn of(world: &World) -> Self {
            let g = &world.ground;
            let zones = [zone(g, FLAKBEARD), zone(g, DRAGON)];
            let mut tally = Self::default();
            for column in &world.columns {
                for i in (0..BLOCK_COLUMNS).filter(|&i| column.own[i]) {
                    let [x, z] = column.at(i);
                    let runs = column.runs(i);
                    let ground: Vec<&Run> = (runs.iter())
                        .filter(|run| block_kinds::collides(run.cell.kind))
                        .collect();
                    let Some(top) = ground.last().map(|run| i32::from(run.high)) else {
                        continue;
                    };
                    let liquid = (runs.iter())
                        .filter(|run| block_kinds::liquid(run.cell.kind))
                        .map(|run| i32::from(run.high))
                        .max()
                        .filter(|&liquid| liquid > top);
                    tally.columns += 1;
                    tally.ruled += u64::from(stacked(&ground, x, z, top));
                    tally.sea_top += u64::from(liquid == Some(SEA));
                    tally.dry += u64::from(liquid.is_none());
                    let level = usize::try_from(top - 61).ok().filter(|&at| at < 5);
                    if let Some(at) = level
                        && GroundCtx::new(g, None).borders(x, z).warped_zone >= INTERIOR
                    {
                        tally.interior[at] += 1;
                    }
                    for (n, &zone) in tally.zones.iter_mut().zip(&zones) {
                        *n += u64::from(g.zone_at(x, z) == Some(zone));
                    }
                }
            }
            tally
        }
    }

    /// Whether a column's top run is the capture's stack: sand two deep, then dirt 1:9 down to
    /// the soil tree's depth (the sand counts), then stone.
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
        stack.get(..3).is_some_and(|stack| {
            stack[..2] == [(20, 1, 2), (1, 9, depth - 2)] && (stack[2].0, stack[2].1) == (3, 0)
        })
    }

    struct Lair;

    impl Extra for Lair {
        fn metrics(&self, sample: &Sample, _: &PathRows) -> Metrics {
            let mut tally = Tally::default();
            for world in &sample.worlds {
                tally.add(&Tally::of(world));
            }
            let pct = |n: u64, of: u64| 100.0 * n as f64 / of.max(1) as f64;
            let shares = |counts: &[u64]| {
                let all = counts.iter().sum();
                counts.iter().map(|&n| pct(n, all)).collect::<Vec<_>>()
            };
            let generic = metrics::ground(&sample.columns());
            let pick = |name: &str, at: &[usize]| -> Vec<f64> {
                let all = generic.get(name).unwrap_or(&[]);
                at.iter().filter_map(|&i| all.get(i).copied()).collect()
            };
            let mut m = Metrics::default();
            m.set("stack_rule_pct", [pct(tally.ruled, tally.columns)]);
            m.set("sea_top_pct", [pct(tally.sea_top, tally.columns)]);
            m.set("dry_pct", [pct(tally.dry, tally.columns)]);
            m.set("floor_interior", shares(&tally.interior));
            m.set(
                "zones_7_8_pct",
                tally.zones.map(|n| pct(n, tally.columns)).to_vec(),
            );
            m.set("slope_bins_0_1_2", pick("slope_bins", &[0, 1, 2]));
            m.set(
                "autocorr_1_2_4_8_16_32",
                pick("autocorr", &[0, 1, 3, 5, 7, 9]),
            );
            m
        }
    }

    #[test]
    fn the_dragonlair_matches_the_capture() {
        // The fixture's quick rows with every cargo test, all of its rows under TRV_BIOME_FULL=1.
        harness::check("flood-dragonlair", &Lair);
    }

    #[test]
    fn zone_7_stands_on_the_dragonlair_ground() {
        // c6's world (OBSERVED seed, level 12): zone 7's WORLD_DATA names flood_dragonlair's
        // path, so its ground is that row's, one field with zone 8's.
        let key = WorldKey::of(crate::worlds::adventure2::DROWNED).unwrap();
        let world = TierWorld::adventure2(key, ZoneLevel::new(12).unwrap(), 2_832_657_604);
        let g = AdventureGround::new(world, ShellTemplate::blank()).unwrap();
        let (flakbeard, dragon) = (zone(&g, FLAKBEARD), zone(&g, DRAGON));
        let field = |at: usize, x: i32, z: i32| g.shapes[at].shape.field(x, z, 0.0);
        for (x, z) in (0..40).map(|k| (k * 97 - 1_900, k * 61 - 1_300)) {
            assert_eq!(field(flakbeard, x, z), field(dragon, x, z), "{x} {z}");
        }
        // Around a zone-7 site: the floor 61 to 65, sand two deep over dirt 1:9, the sea to 100.
        let hex = (1..=16u32)
            .flat_map(|ring| Hex::ORIGIN.ring(ring))
            .find(|&hex| g.layout().zone_of(hex) == Some(flakbeard))
            .expect("a zone-7 hex");
        // Within a world's coordinates: the conversions are exact.
        let [sx, sz] = g.layout().site(hex).map(|v| v as i32);
        for (x, z) in (-6..=6).flat_map(|i| (-6..=6).map(move |j| (sx + 4 * i, sz + 4 * j))) {
            assert_eq!(g.zone_at(x, z), Some(flakbeard), "{x} {z}");
            let top = g.height(x, z);
            assert!((61..=65).contains(&top), "{x} {z}: {top}");
            assert_eq!(
                [g.cell(x, top, z), g.cell(x, top - 1, z)],
                [SAND; 2],
                "{x} {z}"
            );
            let dirt = g.cell(x, top - 2, z);
            assert_eq!((dirt.kind, dirt.data & 0x00FF_FFFF), (1, 9), "{x} {z}");
            assert_eq!(g.cell(x, SEA, z), water(0), "{x} {z}");
            assert_eq!(g.cell(x, SEA + 1, z).kind, 0, "{x} {z}");
        }
    }
}
