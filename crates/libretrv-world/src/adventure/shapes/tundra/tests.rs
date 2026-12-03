//! The Permafrost's own tests (design wg2 sections 6.3 and 9): the capture's rules and
//! distributions its fixture keeps (tests/fixtures/biome_acceptance/tundra.yaml), and the Adept
//! arrival over solid ground.

use std::collections::{HashMap, HashSet};

use super::SPAWN_CLEAR;
use crate::adventure::shapes::GroundCtx;
use crate::adventure::shapes::harness::fixture::PathRows;
use crate::adventure::shapes::harness::metrics::{self, Metrics};
use crate::adventure::shapes::harness::sample::{BLOCK_COLUMNS, Run, Sample, World};
use crate::adventure::shapes::harness::{self, Extra};
use crate::adventure::tests::ground;
use crate::block_kinds;
use crate::worlds::Biome;

/// The kinds the survey leaves out of the ground: lot bases, glass, trees, prefabs, glows,
/// updrafts.
const DROP: [u16; 9] = [6, 18, 21, 23, 24, 54, 55, 56, 159];

/// The soil's kinds: snow and permafrost.
const SOIL: [u16; 2] = [100, 102];

/// Each path's lens band, which every gap of its ground and every interior top lies in, and the
/// tops of its mouths, the lens's floors open to the sky (OBSERVED: the official lenses, the
/// survey's mouth band 66-82 for tundra02).
fn bands(path: &str) -> [[i32; 2]; 2] {
    match path {
        "tundra01" => [[70, 126], [78, 91]],
        "tundra03" => [[95, 131], [95, 101]],
        _ => [[60, 108], [66, 82]],
    }
}

/// A block column as the checks read it, from its runs as the toolkit keeps them.
#[derive(Debug, Clone, Copy)]
struct Col {
    top: i32,
    /// The thickest gap: its lowest and highest air `y`.
    gap: Option<[i32; 2]>,
    gaps: u32,
    liquid: bool,
    snow: bool,
    /// The soil's depth, where it ends on ground under a dry top.
    soil: Option<i32>,
    /// Plain stone 3:0 in its top run.
    wedge: bool,
    /// The distance to another zone's warped outline.
    border: f64,
}

impl Col {
    fn of(runs: &[Run], border: f64) -> Option<Self> {
        let ground: Vec<&Run> = (runs.iter())
            .filter(|run| block_kinds::collides(run.cell.kind) && !DROP.contains(&run.cell.kind))
            .collect();
        let last = ground.last()?;
        let top = i32::from(last.high);
        let liquid =
            (runs.iter()).any(|run| block_kinds::liquid(run.cell.kind) && i32::from(run.low) > top);
        let (mut gap, mut gaps, mut top_run) = (None::<[i32; 2]>, 0, i32::from(ground[0].low));
        for pair in ground.windows(2) {
            let [low, high] = [i32::from(pair[0].high) + 1, i32::from(pair[1].low) - 1];
            if high < low {
                continue;
            }
            gaps += 1;
            top_run = high + 1;
            if gap.is_none_or(|[l, h]| high - low > h - l) {
                gap = Some([low, high]);
            }
        }
        // Down from the top through the soil to the first other cell, which must be ground.
        let (mut depth, mut soil, mut at) = (0, None, top);
        for run in ground.iter().rev() {
            if i32::from(run.high) != at {
                break;
            }
            if !SOIL.contains(&run.cell.kind) {
                soil = Some(depth);
                break;
            }
            depth += i32::from(run.high) - i32::from(run.low) + 1;
            at = i32::from(run.low) - 1;
        }
        let wedge = (ground.iter())
            .any(|run| i32::from(run.low) >= top_run && run.cell.kind == 3 && run.value() == 0);
        Some(Self {
            top,
            gap,
            gaps,
            liquid,
            snow: last.cell.kind == 100,
            soil: soil.filter(|_| !liquid),
            wedge,
            border,
        })
    }

    fn thickness(&self) -> Option<i32> {
        self.gap.map(|[low, high]| high - low + 1)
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

/// The value at `q` of sorted `values`, as the survey's tools take it.
fn quantile(values: &[i32], q: f64) -> f64 {
    // Within the list: the conversions are exact.
    f64::from(values[(q * (values.len() - 1) as f64 + 0.5) as usize])
}

fn quantiles(mut values: Vec<i32>, qs: &[f64]) -> Vec<f64> {
    values.sort_unstable();
    if values.is_empty() {
        return Vec::new();
    }
    qs.iter().map(|&q| quantile(&values, q)).collect()
}

/// `n` of `of` in percent; `empty` where `of` is 0 (a rule held by no column holds).
fn pct(n: usize, of: usize, empty: f64) -> f64 {
    if of == 0 {
        empty
    } else {
        100.0 * n as f64 / of as f64
    }
}

fn sd(values: &[i32]) -> f64 {
    let n = values.len().max(1) as f64;
    let mean = values.iter().map(|&v| f64::from(v)).sum::<f64>() / n;
    let var = (values.iter())
        .map(|&v| (f64::from(v) - mean).powi(2))
        .sum::<f64>()
        / n;
    var.sqrt()
}

/// The Permafrost's Extra: the per-column rules and the survey's own measures (survey-tundra
/// 2 and 5). "Clean" columns lie more than 3 blocks from any column with air under its ground
/// (the cave roofs' edges left out); "interior" ones `within` or more from another zone's warped
/// outline.
struct Permafrost;

impl Extra for Permafrost {
    fn metrics(&self, sample: &Sample, rows: &PathRows) -> Metrics {
        let within = (rows.quick.get("interior_tops_in_band_pct"))
            .and_then(|row| row.within)
            .expect("the interior's reach");
        let [[low, high], mouth] = bands(&sample.path);
        let worlds: Vec<HashMap<[i32; 2], Col>> = std::thread::scope(|scope| {
            let each: Vec<_> = (sample.worlds.iter())
                .map(|world| scope.spawn(move || cols_of(world)))
                .collect();
            each.into_iter()
                .map(|world| world.join().expect("a world's columns"))
                .collect()
        });
        let all = || worlds.iter().flat_map(HashMap::values);
        let interior: Vec<&Col> = all().filter(|col| col.border >= within).collect();
        let mut m = Metrics::default();

        // The rules every column keeps.
        let inside = |y: i32| (low..=high).contains(&y);
        let kept = interior.iter().filter(|c| inside(c.top)).count();
        m.set(
            "interior_tops_in_band_pct",
            [pct(kept, interior.len(), 100.0)],
        );
        let wet = interior.iter().filter(|c| c.liquid).count();
        m.set("liquid_interior_pct", [pct(wet, interior.len(), 0.0)]);
        let gapped: Vec<&Col> = all().filter(|c| c.gap.is_some()).collect();
        let banded = (gapped.iter())
            .filter(|c| c.gap.is_some_and(|[l, h]| inside(l) && inside(h)))
            .count();
        m.set("gaps_in_band_pct", [pct(banded, gapped.len(), 100.0)]);
        let two = all().filter(|c| c.gaps >= 2).count();
        m.set("two_gaps_pct", [pct(two, all().count(), 0.0)]);
        let snow = interior.iter().filter(|c| c.snow).count();
        m.set("snow_top_pct", [pct(snow, interior.len(), 100.0)]);

        // The survey's distributions over clean columns.
        let (mut clean_tops, mut interior_tops) = (Vec::new(), Vec::new());
        let mut steps = [0usize; 2];
        let mut lags: [Vec<i32>; 2] = [Vec::new(), Vec::new()];
        for cols in &worlds {
            let gapped: HashSet<[i32; 2]> = (cols.iter())
                .filter(|(_, c)| c.gap.is_some())
                .map(|(&at, _)| at)
                .collect();
            let clean = |at: &[i32; 2]| {
                cols.contains_key(at)
                    && (-3..=3)
                        .all(|dx| (-3..=3).all(|dz| !gapped.contains(&[at[0] + dx, at[1] + dz])))
            };
            let clean_set: HashSet<[i32; 2]> = cols.keys().copied().filter(clean).collect();
            for at in &clean_set {
                let col = cols[at];
                clean_tops.push(col.top);
                if col.border >= within {
                    interior_tops.push(col.top);
                }
                let east = [at[0] + 1, at[1]];
                if clean_set.contains(&east) {
                    steps[usize::from(cols[&east].top != col.top)] += 1;
                }
                for (k, lag) in [64, 128].into_iter().enumerate() {
                    for next in [[at[0] + lag, at[1]], [at[0], at[1] + lag]] {
                        if clean_set.contains(&next) {
                            lags[k].push((cols[&next].top - col.top).abs());
                        }
                    }
                }
            }
        }
        let qs = [0.1, 0.5, 0.9, 0.99];
        m.set(
            "clean_top_q_10_50_90_99",
            quantiles(clean_tops.clone(), &qs),
        );
        m.set(
            "clean_top_max",
            [f64::from(*clean_tops.iter().max().unwrap_or(&0))],
        );
        m.set("clean_sd", [sd(&clean_tops)]);
        m.set("interior_sd", [sd(&interior_tops)]);
        m.set(
            "clean_steps_0_pct",
            [pct(steps[0], steps[0] + steps[1], 0.0)],
        );
        let [lag64, lag128] = lags;
        m.set("clean_lag64_p50_p90", quantiles(lag64, &[0.5, 0.9]));
        m.set("clean_lag128_p50_p90", quantiles(lag128, &[0.5, 0.9]));

        // The soil and the wedge.
        let dry: Vec<i32> = all().filter_map(|c| c.soil).collect();
        let soil_hist: Vec<f64> = (4..=11)
            .map(|d| {
                pct(
                    dry.iter().filter(|&&depth| depth == d).count(),
                    dry.len(),
                    0.0,
                )
            })
            .collect();
        m.set("soil_hist_4_11", soil_hist);
        let single: Vec<&Col> = all().filter(|c| c.gaps == 0).collect();
        let wedged = single.iter().filter(|c| c.wedge).count();
        m.set("stone30_pct", [pct(wedged, single.len(), 0.0)]);

        // The lens.
        // Twice each thin gap's middle, so the median is a whole number.
        let thin: Vec<i32> = (gapped.iter())
            .filter(|c| c.thickness().is_some_and(|t| (2..=5).contains(&t)))
            .filter_map(|c| c.gap.map(|[l, h]| l + h))
            .collect();
        if let Some(twice) = quantiles(thin, &[0.5]).first() {
            m.set("thin_lens_centre", [twice / 2.0]);
        }
        for t in [4, 16] {
            let at: Vec<&&Col> = (gapped.iter())
                .filter(|c| c.thickness() == Some(t))
                .collect();
            let lows = at.iter().filter_map(|c| c.gap.map(|[l, _]| l)).collect();
            let highs = at.iter().filter_map(|c| c.gap.map(|[_, h]| h)).collect();
            let (lows, highs) = (quantiles(lows, &[0.5]), quantiles(highs, &[0.5]));
            if let (Some(l), Some(h)) = (lows.first(), highs.first()) {
                m.set(format!("lens_air_{t}_low_high"), [*l, *h]);
            }
        }
        let lens = interior.iter().filter(|c| c.gap.is_some()).count();
        let mouths = (interior.iter())
            .filter(|c| c.gap.is_none() && !c.liquid && (mouth[0]..=mouth[1]).contains(&c.top))
            .count();
        m.set("mouth_pct", [pct(mouths, mouths + lens, 0.0)]);

        // The toolkit's, as the survey picks them.
        let generic = metrics::ground(&sample.columns());
        let pick = |name: &str, at: &[usize]| -> Vec<f64> {
            let all = generic.get(name).unwrap_or(&[]);
            at.iter().filter_map(|&i| all.get(i).copied()).collect()
        };
        m.set("surface_q_10_50_90", pick("surface_q", &[3, 5, 7]));
        m.set("slope_bins_0", pick("slope_bins", &[0]));
        m.set("layers_major_1", pick("layers_major", &[0]));
        m.set("cave_floor_q50", pick("major_2_1_top_q", &[1]));
        m.set("gap_q50", pick("gap_q", &[5]));
        m
    }
}

#[test]
fn the_permafrost_matches_the_capture() {
    // Quick rows with every cargo test, all rows under TRV_BIOME_FULL=1 (design wg2 6.1).
    harness::check("tundra", &Permafrost);
}

#[test]
fn the_adept_arrival_stands_over_solid_ground() {
    // Adept worlds start in the Dead of Winter's outpost. Near the spawn the lens does not run
    // (settle leaves the ground whole there, mouths too), so the arrival, its shrine and the
    // plateau stand on solid ground; past the clearance it runs.
    let (mut near, mut far) = (0, 0);
    for seed in [0, 9, 7919, 0x5EED] {
        let g = ground(1, seed);
        let [sx, sz] = g.spawn_column();
        let zone = g.zone_at(sx, sz).expect("the spawn's zone");
        assert_eq!(g.recipe().zones[zone].biome, Biome::Tundra);
        let reach = SPAWN_CLEAR as i32 + 24;
        for x in (sx - reach..=sx + reach).step_by(2) {
            for z in (sz - reach..=sz + reach).step_by(2) {
                if g.zone_at(x, z) != Some(zone) {
                    continue;
                }
                let profile = g.profile_alone(x, z);
                let banded = profile.layers.bands.iter().any(Option::is_some);
                let (dx, dz) = (f64::from(x - sx), f64::from(z - sz));
                if dx * dx + dz * dz < (SPAWN_CLEAR - 1.0) * (SPAWN_CLEAR - 1.0) {
                    assert!(!banded, "seed {seed}: a void near the spawn at ({x}, {z})");
                    near += 1;
                } else {
                    far += usize::from(banded);
                }
            }
        }
    }
    assert!(
        near > 0 && far > 0,
        "near the spawns {near}, lens past them {far}"
    );
}
