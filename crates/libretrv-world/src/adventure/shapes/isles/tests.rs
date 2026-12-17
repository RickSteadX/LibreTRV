//! The Lost Isles' own tests (design wg2 sections 6.3 and 9): the capture's per-column rules and
//! distributions its fixture keeps (tests/fixtures/biome_acceptance/isles.yaml), and the sea held
//! at its coasts.

use super::Isles;
use crate::adventure::shapes::harness::fixture::PathRows;
use crate::adventure::shapes::harness::metrics::{self, Metrics};
use crate::adventure::shapes::harness::sample::{BLOCK_COLUMNS, Run, Sample, World};
use crate::adventure::shapes::harness::{self, Extra};
use crate::adventure::shapes::{Build, Family, GroundCtx, data};
use crate::adventure::tests::ground;
use crate::adventure::{AdventureGround, SAND, SEA_LEVEL, water};
use crate::block_kinds;
use crate::worlds::Biome;
use crate::zones::Hex;

/// The isles' shape of the zone `zone` of `g`, as its ground built it.
fn isles_of(g: &AdventureGround, zone: usize) -> Isles {
    let file = data::file(Family::Isles);
    let key = if g.recipe().zones[zone].official.is_some() {
        "pirate01"
    } else {
        "pirate"
    };
    let build = Build {
        key,
        row: &file.rows[key],
        shared: file.shared.as_ref(),
        biome: Biome::Isles.row(),
        seeds: g.shapes[zone].seeds,
        floor_capped: false,
    };
    Isles::new(&build).expect("the isles' row builds")
}

/// The kinds the toolkit leaves out of the ground: glass, trees, prefabs, glows, updrafts.
const DROP: [u16; 7] = [18, 21, 23, 54, 55, 56, 159];

/// A block column's cells as the toolkit reads them: its ground runs (colliding, the dropped
/// kinds left out), its liquid's top.
struct Read<'a> {
    runs: Vec<&'a Run>,
    liquid: Option<i32>,
}

impl<'a> Read<'a> {
    fn of(runs: &'a [Run]) -> Self {
        let liquid = (runs.iter())
            .filter(|run| block_kinds::liquid(run.cell.kind))
            .map(|run| i32::from(run.high))
            .max();
        let runs = (runs.iter())
            .filter(|run| block_kinds::collides(run.cell.kind) && !DROP.contains(&run.cell.kind))
            .collect();
        Self { runs, liquid }
    }

    fn top(&self) -> Option<i32> {
        self.runs.last().map(|run| i32::from(run.high))
    }

    /// The top run's cells from the top down: (kind, value, thickness).
    fn stack(&self) -> Vec<(u16, u32, i32)> {
        let mut stack = Vec::new();
        let mut at = self.top();
        for run in self.runs.iter().rev() {
            if Some(i32::from(run.high)) != at {
                break;
            }
            stack.push((
                run.cell.kind,
                run.value(),
                i32::from(run.high) - i32::from(run.low) + 1,
            ));
            at = Some(i32::from(run.low) - 1);
        }
        stack
    }
}

/// The isles' Extra: the per-column rules and the survey's derived distributions.
struct Lost;

/// The counts of one world.
#[derive(Default)]
struct Tally {
    columns: u64,
    ruled: u64,
    wet: u64,
    sea_top: u64,
    open: u64,
    open_floor: u64,
    far: u64,
    far_high: u64,
    natural: u64,
    at_19: u64,
    shelf: [u64; 4],
}

impl Tally {
    fn add(&mut self, other: &Self) {
        self.columns += other.columns;
        self.ruled += other.ruled;
        self.wet += other.wet;
        self.sea_top += other.sea_top;
        self.open += other.open;
        self.open_floor += other.open_floor;
        self.far += other.far;
        self.far_high += other.far_high;
        self.natural += other.natural;
        self.at_19 += other.at_19;
        for (sum, n) in self.shelf.iter_mut().zip(other.shelf) {
            *sum += n;
        }
    }

    /// The counts of `world`'s sample, `far` how far from other zones a top over 64 counts.
    fn of(world: &World, far: f64) -> Self {
        let g = &world.ground;
        let mut tally = Self::default();
        let mut shapes: Vec<(usize, Isles)> = Vec::new();
        for column in &world.columns {
            for i in 0..BLOCK_COLUMNS {
                if !column.own[i] {
                    continue;
                }
                let [x, z] = column.at(i);
                let Some(zone) = g.zone_at(x, z) else {
                    continue;
                };
                if !shapes.iter().any(|(of, _)| *of == zone) {
                    shapes.push((zone, isles_of(g, zone)));
                }
                let read = Read::of(column.runs(i));
                let Some(top) = read.top() else {
                    continue;
                };
                tally.columns += 1;
                tally.ruled += u64::from(stacked(&read, x, z, top));
                if let Some(liquid) = read.liquid.filter(|&liquid| liquid > top) {
                    tally.wet += 1;
                    tally.sea_top += u64::from(liquid == SEA_LEVEL);
                }
                let border = GroundCtx::new(g, Some(zone)).borders(x, z).warped_zone;
                let isles = shapes.iter().find(|(of, _)| *of == zone).map(|(_, s)| s);
                let island = isles.and_then(|isles| isles.islands.height(x, z));
                if border >= far {
                    tally.far += 1;
                    tally.far_high += u64::from(top > 64);
                    if island.is_none() {
                        tally.open += 1;
                        tally.open_floor += u64::from((18..=46).contains(&top));
                    }
                }
                tally.natural += 1;
                tally.at_19 += u64::from(top == 19);
                if let Ok(at) = usize::try_from(top - 42)
                    && let Some(n) = tally.shelf.get_mut(at)
                {
                    *n += 1;
                }
            }
        }
        tally
    }
}

/// Whether a column's top run is the capture's stack: two cells of sand (a top under the sea or
/// on the beach) or one of grass, then dirt down to the soil tree's depth, then stone.
fn stacked(read: &Read<'_>, x: i32, z: i32, top: i32) -> bool {
    let depth = crate::adventure::shapes::toolbox::soil::depth(
        crate::adventure::shapes::data::Soil::Tree,
        x,
        z,
    )
    .expect("the tree");
    let stack = read.stack();
    let (sand, grass, dirt, stone) = ((20, 1), (2, 10), (1, 9), (3, 0));
    let is = |at: usize, cell: (u16, u32), thick: i32| {
        stack
            .get(at)
            .is_some_and(|&(k, v, t)| (k, v) == cell && t == thick)
    };
    let below = |at: usize| stack.get(at).is_some_and(|&(k, v, _)| (k, v) == stone);
    let sandy = is(0, sand, 2) && is(1, dirt, depth - 2) && below(2);
    let grassy = top >= 60 && is(0, grass, 1) && is(1, dirt, depth - 1) && below(2);
    sandy || grassy
}

impl Extra for Lost {
    fn metrics(&self, sample: &Sample, rows: &PathRows) -> Metrics {
        let far = (rows.quick.get("top_over_64_pct"))
            .and_then(|row| row.within)
            .expect("top_over_64_pct's distance from other zones");
        let mut tally = Tally::default();
        std::thread::scope(|scope| {
            let worlds: Vec<_> = (sample.worlds.iter())
                .map(|world| scope.spawn(move || Tally::of(world, far)))
                .collect();
            for world in worlds {
                tally.add(&world.join().expect("a world's tally"));
            }
        });
        let pct = |n: u64, of: u64| 100.0 * n as f64 / of.max(1) as f64;
        let generic = metrics::ground(&sample.columns());
        let pick = |name: &str, at: &[usize]| -> Vec<f64> {
            let all = generic.get(name).unwrap_or(&[]);
            at.iter().filter_map(|&i| all.get(i).copied()).collect()
        };
        let mut m = Metrics::default();
        m.set("stack_rule_pct", [pct(tally.ruled, tally.columns)]);
        m.set("sea_top_pct", [pct(tally.sea_top, tally.wet)]);
        m.set("open_sea_floor_pct", [pct(tally.open_floor, tally.open)]);
        m.set("top_over_64_pct", [pct(tally.far_high, tally.far)]);
        let shelf: u64 = tally.shelf.iter().sum();
        m.set(
            "floor_levels",
            [pct(tally.at_19, tally.natural), pct(shelf, tally.natural)],
        );
        m.set("shelf_split", tally.shelf.map(|n| pct(n, shelf)).to_vec());
        m.set(
            "surface_q_10_25_50_75_90",
            pick("surface_q", &[3, 4, 5, 6, 7]),
        );
        // The 8-block bins 16-23, 24-39, 40-47, 56-63 and 64 up.
        let hist = generic.get("surface_hist8").unwrap_or(&[]);
        let bins = |from: usize, to: usize| hist.get(from..to).map_or(0.0, |b| b.iter().sum());
        m.set(
            "surface_hist8_groups",
            [
                bins(2, 3),
                bins(3, 5),
                bins(5, 6),
                bins(7, 8),
                bins(8, hist.len()),
            ],
        );
        m.set("water_depth_q_50_90", pick("water_depth_q", &[5, 7]));
        m.set("slope_bins_0_1_2_9", pick("slope_bins", &[0, 1, 2, 6]));
        m.set("autocorr_16_64", pick("autocorr", &[7, 11]));
        m
    }
}

#[test]
fn the_isles_match_the_capture() {
    // The fixture's quick rows with every cargo test, all of its rows under TRV_BIOME_FULL=1.
    harness::check("isles", &Lost);
}

#[test]
fn the_sea_stands_on_sand_and_is_held_at_the_coasts() {
    // The Lost Isles' water on sand two deep, at the sea's level; no sea water stands against
    // dry ground lower than it, on the isles' side of a border or the land's (the sea's water
    // fills the land's ground as far as the isles' field reaches). Uber 5's worlds hold the isles
    // beside highlands, tundra and swamp (OBSERVED, its zone list).
    let g = ground(8, 4242);
    let isles: Vec<usize> = (0..g.recipe().zones.len())
        .filter(|&zone| g.recipe().zones[zone].biome == Biome::Isles)
        .collect();
    let (mut wet, mut coast) = (0, 0);
    for hex in (1..30).flat_map(|ring| Hex::ORIGIN.ring(ring)) {
        if !g
            .layout()
            .zone_of(hex)
            .is_some_and(|zone| isles.contains(&zone))
        {
            continue;
        }
        let [sx, sz] = g.layout().site(hex).map(|v| v as i32);
        for x in (sx - 96..sx + 96).step_by(3) {
            for z in (sz - 96..sz + 96).step_by(3) {
                let height = g.height(x, z);
                if g.water_top(x, z) != SEA_LEVEL || height >= SEA_LEVEL {
                    continue;
                }
                let zone = g.zone_at(x, z);
                if zone.is_some_and(|zone| isles.contains(&zone)) {
                    wet += 1;
                    let cells = [height, height - 1, height - 2].map(|y| g.cell(x, y, z));
                    assert_eq!(cells[..2], [SAND, SAND], "({x}, {z})");
                    assert_ne!(cells[2], SAND, "({x}, {z})");
                    assert_eq!(g.cell(x, SEA_LEVEL, z), water(0));
                }
                for (nx, nz) in [(x + 1, z), (x - 1, z), (x, z + 1), (x, z - 1)] {
                    coast += usize::from(g.zone_at(nx, nz) != zone);
                    let held = g.height(nx, nz) >= SEA_LEVEL || g.water_top(nx, nz) == SEA_LEVEL;
                    assert!(held, "({x}, {z}) leaks to ({nx}, {nz})");
                }
            }
        }
        if wet > 4_000 && coast > 40 {
            break;
        }
    }
    assert!(wet > 4_000 && coast > 40, "{wet} wet, {coast} at a coast");
}
