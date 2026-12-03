//! The Fae Forest's own tests (design wg2 sections 6.3 and 9): the capture's rules and
//! distributions its fixture keeps (tests/fixtures/biome_acceptance/fae.yaml), and an arrival in
//! the Uncanny Valley over solid ground.

use std::collections::HashMap;

use super::SPAWN_CLEAR;
use crate::adventure::shapes::GroundCtx;
use crate::adventure::shapes::harness::fixture::PathRows;
use crate::adventure::shapes::harness::metrics::{self, Metrics};
use crate::adventure::shapes::harness::sample::{BLOCK_COLUMNS, Run, Sample, World};
use crate::adventure::shapes::harness::{self, Extra};
use crate::adventure::tests::ground;
use crate::block_kinds;
use crate::worlds::Biome;

/// The kinds the toolkit leaves out of the ground: glass, trees, prefabs, glows, updrafts.
const DROP: [u16; 7] = [18, 21, 23, 54, 55, 56, 159];

/// The heights whose air the survey counts (y 40 to 100).
const AIR_YS: std::ops::RangeInclusive<i32> = 40..=100;

/// The depths under the top whose stone the seam share counts (survey 2.3).
const DEEP: [i32; 3] = [12, 16, 20];

/// The heights a path's void layer keeps to: its gaps' lowest floor and highest roof (OBSERVED:
/// 97.6, 99.0 and 92.5 % of the official natural gaps of faewilds01, 02 and 03; survey 2.5-2.7).
fn band(path: &str) -> [i32; 2] {
    match path {
        "faewilds03" => [50, 73],
        "faewilds02" => [60, 99],
        _ => [55, 99],
    }
}

/// A block column as the checks read it, from its runs as the toolkit keeps them.
#[derive(Debug, Clone)]
struct Col {
    top: i32,
    /// Its gaps under the top: each one's floor (the top of the ground under it) and roof (the
    /// lowest cell of the ground over it).
    gaps: Vec<[i32; 2]>,
    /// Whether `y` holds ground, for y 40 to 100.
    ground: [bool; 61],
    /// Its water's highest cell and whether ground lies over it.
    water: Option<(i32, bool)>,
    /// Whether its cell at y 51 is water.
    film: bool,
    /// Its cells 12, 16 and 20 under the top, where they are stone: whether plain stone 3:0.
    deep: [Option<bool>; 3],
    /// The distance to another zone's warped outline.
    border: f64,
}

impl Col {
    fn of(runs: &[Run], border: f64) -> Option<Self> {
        let solid: Vec<&Run> = (runs.iter())
            .filter(|run| block_kinds::collides(run.cell.kind) && !DROP.contains(&run.cell.kind))
            .collect();
        let top = i32::from(solid.last()?.high);
        let at = |y: i32| {
            (solid.iter()).find(|run| (i32::from(run.low)..=i32::from(run.high)).contains(&y))
        };
        let mut gaps = Vec::new();
        for pair in solid.windows(2) {
            let [floor, roof] = [i32::from(pair[0].high), i32::from(pair[1].low)];
            if roof > floor + 1 {
                gaps.push([floor, roof]);
            }
        }
        let ground = std::array::from_fn(|k| at(*AIR_YS.start() + k as i32).is_some());
        let wet = |run: &&Run| block_kinds::liquid(run.cell.kind);
        let water = (runs.iter().filter(wet).map(|run| i32::from(run.high)).max())
            .map(|high| (high, top > high));
        let film = (runs.iter().filter(wet)).any(|run| {
            run.cell.kind == 19 && (i32::from(run.low)..=i32::from(run.high)).contains(&51)
        });
        let deep = DEEP.map(|d| {
            at(top - d)
                .filter(|run| run.cell.kind == 3)
                .map(|run| run.value() == 0)
        });
        Some(Self {
            top,
            gaps,
            ground,
            water,
            film,
            deep,
            border,
        })
    }

    /// Whether `y` (40 to 100) lies in air or liquid under its top.
    fn hollow(&self, y: i32) -> bool {
        y < self.top && !self.ground[(y - *AIR_YS.start()) as usize]
    }
}

/// The counted block columns of a world, by position.
fn cols_of(world: &World) -> HashMap<[i32; 2], Col> {
    let g = &world.ground;
    let mut cols = HashMap::new();
    for column in &world.columns {
        for i in (0..BLOCK_COLUMNS).filter(|&i| column.own[i]) {
            let [x, z] = column.at(i);
            let border = GroundCtx::new(g, g.zone_at(x, z)).borders(x, z).warped_zone;
            if let Some(col) = Col::of(column.runs(i), border) {
                cols.insert([x, z], col);
            }
        }
    }
    cols
}

/// `n` of `of` in percent; `empty` where `of` is 0 (a rule held by no column holds).
fn pct(n: usize, of: usize, empty: f64) -> f64 {
    if of == 0 {
        empty
    } else {
        100.0 * n as f64 / of as f64
    }
}

/// The values at `qs` of `values`, as the harness's quantiles take them.
fn quantiles(mut values: Vec<i32>, qs: &[f64]) -> Vec<f64> {
    values.sort_unstable();
    if values.is_empty() {
        return Vec::new();
    }
    // Within the list: the conversion is exact.
    let at = |q: f64| f64::from(values[(q * (values.len() - 1) as f64) as usize]);
    qs.iter().map(|&q| at(q)).collect()
}

/// The Fae Forest's Extra: the per-column rules and the survey's own measures (faecheck.py's).
struct Forest;

impl Extra for Forest {
    fn metrics(&self, sample: &Sample, rows: &PathRows) -> Metrics {
        let within = (rows.quick.get("interior_tops_le_118_pct"))
            .and_then(|row| row.within)
            .expect("the interior's reach");
        let worlds: Vec<HashMap<[i32; 2], Col>> = std::thread::scope(|scope| {
            let each: Vec<_> = (sample.worlds.iter())
                .map(|world| scope.spawn(move || cols_of(world)))
                .collect();
            each.into_iter()
                .map(|world| world.join().expect("a world's columns"))
                .collect()
        });
        let all = || worlds.iter().flat_map(HashMap::values);
        let n = all().count();
        let mut m = Metrics::default();

        // The rules every column keeps.
        let interior: Vec<&Col> = all().filter(|c| c.border >= within).collect();
        let low = interior.iter().filter(|c| c.top <= 118).count();
        m.set(
            "interior_tops_le_118_pct",
            [pct(low, interior.len(), 100.0)],
        );
        let gaps: Vec<[i32; 2]> = all().flat_map(|c| c.gaps.iter().copied()).collect();
        let [floor_low, roof_high] = band(&sample.path);
        let banded = (gaps.iter())
            .filter(|&&[floor, roof]| floor >= floor_low && roof <= roof_high)
            .count();
        m.set("gaps_in_band_pct", [pct(banded, gaps.len(), 100.0)]);
        let wet: Vec<(i32, bool)> = interior.iter().filter_map(|c| c.water).collect();
        m.set("wet_interior_pct", [pct(wet.len(), interior.len(), 0.0)]);
        let levels = (wet.iter())
            .filter(|(high, _)| [51, 76].contains(high))
            .count();
        m.set("water_at_level_pct", [pct(levels, wet.len(), 100.0)]);
        let floored: Vec<&Col> = all()
            .filter(|c| c.gaps.iter().any(|&[floor, _]| floor == 50))
            .collect();
        let filmed = floored.iter().filter(|c| c.film).count();
        m.set("floor50_water_pct", [pct(filmed, floored.len(), 100.0)]);

        // The survey's measures.
        let tops: Vec<i32> = all().map(|c| c.top).collect();
        m.set(
            "tops_q_10_25_50_75_90",
            quantiles(tops.clone(), &[0.1, 0.25, 0.5, 0.75, 0.9]),
        );
        let at_96 = tops.iter().filter(|&&t| t == 96).count();
        m.set("tops_96_pct", [pct(at_96, n, 0.0)]);
        let high = tops.iter().filter(|&&t| t >= 118).count();
        m.set("tops_ge_118_pct", [pct(high, n, 0.0)]);
        let air = |y: i32| {
            let under: Vec<&Col> = all().filter(|c| c.top > y).collect();
            pct(
                under.iter().filter(|c| c.hollow(y)).count(),
                under.len(),
                0.0,
            )
        };
        let (peak, value) =
            (AIR_YS.map(|y| (y, air(y)))).fold(
                (0, -1.0),
                |best, (y, v)| if v > best.1 { (y, v) } else { best },
            );
        m.set("air_peak", [f64::from(peak), value]);
        let ys = [52, 56, 64, 72, 76, 78, 80, 84, 88, 92, 96];
        m.set("air_by_y", ys.map(air).to_vec());
        let (mut plain, mut stone) = (0, 0);
        for c in all() {
            for d in c.deep.iter().flatten() {
                stone += 1;
                plain += usize::from(*d);
            }
        }
        m.set("deep_3_0_pct", [pct(plain, stone, 0.0)]);
        m.set("floor50_pct", [pct(floored.len(), n, 0.0)]);
        let tall = floored
            .iter()
            .filter(|c| {
                c.gaps
                    .iter()
                    .any(|&[floor, roof]| floor == 50 && roof - 51 >= 22)
            })
            .count();
        m.set("floor50_tall_pct", [pct(tall, floored.len(), 0.0)]);
        let water_75_76 = |roofed: bool| {
            let hits = all().filter(|c| {
                c.water
                    .is_some_and(|(high, over)| [75, 76].contains(&high) && over == roofed)
            });
            pct(hits.count(), n, 0.0)
        };
        m.set("water_75_76_open_pct", [water_75_76(false)]);
        m.set("water_75_76_roof_pct", [water_75_76(true)]);
        let mut steep = 0;
        for cols in &worlds {
            for (&[x, z], col) in cols {
                let around = (-3..=3).flat_map(|dx| (-3..=3).map(move |dz| [x + dx, z + dz]));
                let highest = around.filter_map(|at| cols.get(&at)).map(|c| c.top).max();
                steep += usize::from(highest.is_some_and(|h| h - col.top >= 5));
            }
        }
        m.set("steep_ge5_pct", [pct(steep, n, 0.0)]);

        // The toolkit's, as the survey picks them.
        let generic = metrics::ground(&sample.columns());
        let pick = |name: &str, at: &[usize]| -> Vec<f64> {
            let all = generic.get(name).unwrap_or(&[]);
            at.iter().filter_map(|&i| all.get(i).copied()).collect()
        };
        m.set("surface_q_25_75", pick("surface_q", &[4, 6]));
        m.set("autocorr_32_64", pick("autocorr", &[9, 11]));
        let slopes = pick("slope_bins", &[0, 1]);
        m.set("slope_bins_0_1", [slopes.iter().sum::<f64>()]);
        m.set("gap_bins_4_8_16", pick("gap_bins", &[2, 3, 4]));
        m.set("gap_bins_2_4_8_16", pick("gap_bins", &[1, 2, 3, 4]));
        m.set("major_2_1_top_q50", pick("major_2_1_top_q", &[1]));
        m.set("major_2_0_bottom_q50", pick("major_2_0_bottom_q", &[1]));
        m.set("water_top_q50", pick("water_top_q", &[5]));
        m.set("water_depth_q50", pick("water_depth_q", &[5]));
        m
    }
}

#[test]
fn the_fae_forest_matches_the_capture() {
    // Quick rows with every cargo test, all rows under TRV_BIOME_FULL=1 (design wg2 6.1).
    harness::check("fae", &Forest);
}

#[test]
fn an_arrival_in_the_fae_forest_stands_over_solid_ground() {
    // A world that starts in the Uncanny Valley: its caverns keep off the spawn, the plateau and
    // its ramp, though they run on past the clearance.
    let g = (1..=15)
        .flat_map(|tier| (0..12).map(move |seed| (tier, seed)))
        .map(|(tier, seed)| ground(tier, seed))
        .find(|g| {
            let [sx, sz] = g.spawn_column();
            g.zone_at(sx, sz)
                .is_some_and(|zone| g.recipe().zones[zone].biome == Biome::Fae)
        })
        .expect("a world that starts in the fae forest");
    let [sx, sz] = g.spawn_column();
    let zone = g.zone_at(sx, sz);
    let (mut near, mut past) = (0, 0);
    let reach = SPAWN_CLEAR as i32 + 48;
    for x in sx - reach..=sx + reach {
        for z in sz - reach..=sz + reach {
            if g.zone_at(x, z) != zone {
                continue;
            }
            let profile = g.profile_alone(x, z);
            let banded = profile.layers.bands.iter().any(Option::is_some);
            let (dx, dz) = (f64::from(x - sx), f64::from(z - sz));
            if dx * dx + dz * dz < (SPAWN_CLEAR - 1.0) * (SPAWN_CLEAR - 1.0) {
                assert!(!banded, "a void near the spawn at ({x}, {z})");
                near += 1;
            } else {
                past += usize::from(banded);
            }
        }
    }
    assert!(
        near > 0 && past > 0,
        "{near} columns near, {past} voids past"
    );
}
