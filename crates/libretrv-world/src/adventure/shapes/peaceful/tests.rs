//! The Peaceful Hills' own tests (design wg2 sections 6.3 and 9): the capture's rules and
//! distributions its fixture keeps (tests/fixtures/biome_acceptance/peaceful.yaml), and the
//! Novice arrival over solid ground.

use std::collections::HashMap;

use super::lens::Void;
use super::{Peaceful, SPAWN_CLEAR};
use crate::adventure::AdventureGround;
use crate::adventure::shapes::harness::fixture::PathRows;
use crate::adventure::shapes::harness::metrics::{self, Metrics};
use crate::adventure::shapes::harness::sample::{BLOCK_COLUMNS, Run, Sample, World};
use crate::adventure::shapes::harness::{self, Extra};
use crate::adventure::shapes::{Build, Family, GroundCtx, data};
use crate::adventure::tests::{ground, template};
use crate::block_kinds;
use crate::town_portal::TUTORIAL_ORIGIN;
use crate::worlds::{Biome, TierWorld};

/// The kinds the toolkit leaves out of the ground: glass, trees, prefabs, glows, updrafts.
const DROP: [u16; 7] = [18, 21, 23, 54, 55, 56, 159];

/// The heights the official gaps lie in (OBSERVED: 99.8 % of them).
const BAND: [i32; 2] = [45, 95];

/// The soil's kinds: dirt and grass.
const SOIL: [u16; 2] = [1, 2];

/// The wedge's border bins, in blocks from another zone's warped outline: near and far.
const TRENCH_BINS: [[f64; 2]; 2] = [[0.0, 8.0], [32.0, f64::INFINITY]];

/// The peaceful shape of the zone `zone` of `g`, as its ground built it.
fn hills_of(g: &AdventureGround, zone: usize) -> Peaceful {
    let file = data::file(Family::Peaceful);
    let key = if g.recipe().zones[zone].official.is_some() {
        "peacefulhills_falltrees_caves"
    } else {
        "peaceful"
    };
    let build = Build {
        key,
        row: &file.rows[key],
        shared: file.shared.as_ref(),
        biome: Biome::Peaceful.row(),
        seeds: g.shapes[zone].seeds,
        floor_capped: false,
    };
    Peaceful::new(&build, true).expect("the peaceful row builds")
}

/// A soil's depth and the cell under it: kind and value.
type SoilEnd = (i32, (u16, u32));

/// A block column as the checks read it, from its runs as the toolkit keeps them.
#[derive(Debug, Clone, Copy)]
struct Col {
    top: i32,
    /// The thickest gap in the band: its lowest and highest air `y`.
    gap: Option<[i32; 2]>,
    gaps: u32,
    /// Gaps outside the band.
    outside: u32,
    liquid: bool,
    /// The soil's end, where it ends on ground.
    soil: Option<SoilEnd>,
    /// The distance to another zone's warped outline.
    border: f64,
}

impl Col {
    fn of(runs: &[Run], border: f64) -> Option<Self> {
        let ground: Vec<&Run> = (runs.iter())
            .filter(|run| block_kinds::collides(run.cell.kind) && !DROP.contains(&run.cell.kind))
            .collect();
        let top = i32::from(ground.last()?.high);
        let liquid = (runs.iter())
            .any(|run| block_kinds::liquid(run.cell.kind) && i32::from(run.high) > top);
        let (mut gap, mut gaps, mut outside) = (None::<[i32; 2]>, 0, 0);
        for pair in ground.windows(2) {
            let [low, high] = [i32::from(pair[0].high) + 1, i32::from(pair[1].low) - 1];
            if high < low {
                continue;
            }
            gaps += 1;
            if low < BAND[0] || high > BAND[1] {
                outside += 1;
            } else if gap.is_none_or(|[l, h]| high - low > h - l) {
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
                soil = Some((depth, (run.cell.kind, run.value())));
                break;
            }
            depth += i32::from(run.high) - i32::from(run.low) + 1;
            at = i32::from(run.low) - 1;
        }
        Some(Self {
            top,
            gap,
            gaps,
            outside,
            liquid,
            soil: soil.filter(|_| !liquid),
            border,
        })
    }

    /// Its gap's thickness.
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

/// The value at `q` of sorted `values`, as the harness's quantiles take it.
fn quantile(values: &[i32], q: f64) -> f64 {
    // Within the list: the conversion is exact.
    f64::from(values[(q * (values.len() - 1) as f64) as usize])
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

/// The 4-connected depth of each column with a gap into the region of such columns: 1 at its
/// edge.
fn depths(cols: &HashMap<[i32; 2], Col>) -> HashMap<[i32; 2], u32> {
    const AROUND: [[i32; 2]; 4] = [[1, 0], [-1, 0], [0, 1], [0, -1]];
    let cave = |at: [i32; 2]| cols.get(&at).is_some_and(|col| col.gap.is_some());
    let mut ring: Vec<[i32; 2]> = (cols.keys().copied())
        .filter(|&at| cave(at) && AROUND.iter().any(|d| !cave([at[0] + d[0], at[1] + d[1]])))
        .collect();
    let mut depth: HashMap<[i32; 2], u32> = ring.iter().map(|&at| (at, 1)).collect();
    let mut k = 1;
    while !ring.is_empty() {
        k += 1;
        let mut next = Vec::new();
        for at in ring {
            for d in AROUND {
                let n = [at[0] + d[0], at[1] + d[1]];
                if cave(n) && !depth.contains_key(&n) {
                    depth.insert(n, k);
                    next.push(n);
                }
            }
        }
        ring = next;
    }
    depth
}

/// The Pearson correlation of the pairs.
fn correlation(pairs: &[(f64, f64)]) -> Option<f64> {
    let n = pairs.len() as f64;
    let (sa, sb) = pairs
        .iter()
        .fold((0.0, 0.0), |(a, b), p| (a + p.0, b + p.1));
    let (ma, mb) = (sa / n, sb / n);
    let (mut va, mut vb, mut cov) = (0.0, 0.0, 0.0);
    for &(a, b) in pairs {
        va += (a - ma) * (a - ma);
        vb += (b - mb) * (b - mb);
        cov += (a - ma) * (b - mb);
    }
    (va > 0.0 && vb > 0.0).then(|| cov / (va * vb).sqrt())
}

/// The Peaceful Hills' Extra: the per-column rules and the survey's own measures.
struct Hills;

impl Extra for Hills {
    fn metrics(&self, sample: &Sample, rows: &PathRows) -> Metrics {
        let within = (rows.quick.get("interior_tops_57_90_pct"))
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
        let interior: Vec<&Col> = all().filter(|col| col.border >= within).collect();
        let dells: Vec<&Col> = interior.iter().copied().filter(|c| c.top < 76).collect();
        let (gaps, outside) = all().fold((0, 0), |(g, o), c| (g + c.gaps, o + c.outside));
        let dry: Vec<(f64, SoilEnd)> = all()
            .filter_map(|c| c.soil.map(|soil| (c.border, soil)))
            .collect();

        let mut m = Metrics::default();
        // The rules every column keeps.
        let kept = interior.iter().filter(|c| (57..=90).contains(&c.top));
        m.set(
            "interior_tops_57_90_pct",
            [pct(kept.count(), interior.len(), 100.0)],
        );
        let wet = interior.iter().filter(|c| c.liquid).count();
        m.set("liquid_interior_pct", [pct(wet, interior.len(), 0.0)]);
        let banded = (gaps - outside) as usize;
        m.set("gaps_in_band_pct", [pct(banded, gaps as usize, 100.0)]);
        let columns = all().count();
        let two = all().filter(|c| c.gaps >= 2).count();
        m.set("two_gaps_pct", [pct(two, columns, 0.0)]);

        // The survey's distributions.
        let qs = [0.01, 0.05, 0.1, 0.25, 0.5, 0.75, 0.9, 0.95, 0.99];
        let tops = interior.iter().map(|c| c.top).collect();
        m.set("interior_top_q", quantiles(tops, &qs));
        m.set("dells_pct", [pct(dells.len(), interior.len(), 0.0)]);
        let dell_tops = dells.iter().map(|c| c.top).collect();
        m.set("dell_tops_q", quantiles(dell_tops, &[0.1, 0.5, 0.9]));
        let caves = dells.iter().filter(|c| c.gap.is_some()).count();
        m.set("caves_under_dells_pct", [pct(caves, dells.len(), 0.0)]);
        let floors = (all().filter(|c| c.thickness().is_some_and(|t| t >= 11)))
            .filter_map(|c| c.gap.map(|[low, _]| low - 1))
            .collect();
        m.set("lens_floor_t11_q", quantiles(floors, &[0.1, 0.5, 0.9]));
        let (mut edge, mut deep, mut aniso) = ([vec![], vec![], vec![]], vec![], vec![]);
        for cols in &worlds {
            for (at, d) in depths(cols) {
                let col = cols[&at];
                let thickness = col.thickness().unwrap_or_default();
                if let Some(k) = [1, 4, 8].iter().position(|&k| k == d) {
                    edge[k].push(thickness);
                }
                if d >= 8
                    && let Some([_, high]) = col.gap
                {
                    deep.push((f64::from(col.top), f64::from(high + 1)));
                }
            }
            // The lens's stretch east-west, in worlds with enough of it.
            let lens = |at: &[i32; 2]| cols.get(at).map(|c| f64::from(u8::from(c.gap.is_some())));
            let along = |d: [i32; 2]| -> Vec<(f64, f64)> {
                (cols.keys())
                    .filter_map(|at| Some((lens(at)?, lens(&[at[0] + d[0], at[1] + d[1]])?)))
                    .collect()
            };
            let share = cols.values().filter(|c| c.gap.is_some()).count();
            if share * 10 >= cols.len()
                && let (Some(x), Some(z)) =
                    (correlation(&along([32, 0])), correlation(&along([0, 32])))
            {
                aniso.push(x - z);
            }
        }
        let medians = edge.map(|thick| quantiles(thick, &[0.5]).first().copied().unwrap_or(0.0));
        m.set("lens_edge_thickness", medians.to_vec());
        if let Some(slope) = slope(&deep) {
            m.set("deep_ceiling_slope", [slope]);
        }
        if !aniso.is_empty() {
            m.set(
                "lens_aniso",
                [aniso.iter().sum::<f64>() / aniso.len() as f64],
            );
        }
        let trench = TRENCH_BINS.map(|[low, high]| {
            let bin: Vec<_> = (dry.iter())
                .filter(|(border, _)| (low..high).contains(border))
                .collect();
            let wedged = bin
                .iter()
                .filter(|(_, (_, under))| *under == (3, 0))
                .count();
            pct(wedged, bin.len(), 0.0)
        });
        m.set("trench_3_0_pct", trench.to_vec());
        let soil_hist: Vec<f64> = (4..=11)
            .map(|d| {
                pct(
                    dry.iter().filter(|(_, (depth, _))| *depth == d).count(),
                    dry.len(),
                    0.0,
                )
            })
            .collect();
        m.set("soil_hist_4_11", soil_hist);

        // The toolkit's, as the survey picks them.
        let generic = metrics::ground(&sample.columns());
        let pick = |name: &str, at: &[usize]| -> Vec<f64> {
            let all = generic.get(name).unwrap_or(&[]);
            at.iter().filter_map(|&i| all.get(i).copied()).collect()
        };
        m.set("surface_q_5_10_50_90", pick("surface_q", &[2, 3, 5, 7]));
        m.set("autocorr_16_32_64", pick("autocorr", &[7, 9, 11]));
        let slopes = pick("slope_bins", &[0, 1, 6, 7, 8]);
        if let [flat, one, rest @ ..] = &slopes[..] {
            m.set("slope_bins_0_1_9up", [*flat, *one, rest.iter().sum()]);
        }
        m.set("gap_q_50_90_99", pick("gap_q", &[5, 7, 9]));
        m.set("gap_bins_8_16", pick("gap_bins", &[3, 4]));
        m
    }
}

/// The least-squares slope of `b` on `a`.
fn slope(pairs: &[(f64, f64)]) -> Option<f64> {
    let n = pairs.len() as f64;
    let (sa, sb) = pairs
        .iter()
        .fold((0.0, 0.0), |(a, b), p| (a + p.0, b + p.1));
    let (ma, mb) = (sa / n, sb / n);
    let (var, cov) = pairs.iter().fold((0.0, 0.0), |(v, c), &(a, b)| {
        (v + (a - ma) * (a - ma), c + (a - ma) * (b - mb))
    });
    (var > 0.0).then(|| cov / var)
}

#[test]
fn the_peaceful_hills_match_the_capture() {
    // Quick rows with every cargo test, all rows under TRV_BIOME_FULL=1 (design wg2 6.1).
    harness::check("peaceful", &Hills);
}

#[test]
fn the_novice_arrival_stands_over_solid_ground() {
    // Novice worlds start in the peaceful outpost, and the lens is the same at the same place in
    // every world. Where it runs near the spawn it stays shut: no void opens under the arrival,
    // its shrine, the plateau or its ramp.
    let (mut shut, mut open) = (0, 0);
    for seed in [0, 31, 7919, 0x5EED] {
        let g = ground(0, seed);
        let [sx, sz] = g.spawn_column();
        let zone = g.zone_at(sx, sz).expect("the spawn's zone");
        assert_eq!(g.recipe().zones[zone].biome, Biome::Peaceful);
        let hills = hills_of(&g, zone);
        let (lens, _) = hills
            .lens
            .as_ref()
            .expect("the outpost's hills hold their lens");
        let reach = SPAWN_CLEAR as i32 + 16;
        for x in sx - reach..=sx + reach {
            for z in sz - reach..=sz + reach {
                if g.zone_at(x, z) != Some(zone) {
                    continue;
                }
                let profile = g.profile_alone(x, z);
                let void = lens.at(x, z, profile.height);
                let banded = profile.layers.bands.iter().any(Option::is_some);
                let (dx, dz) = (f64::from(x - sx), f64::from(z - sz));
                if dx * dx + dz * dz < (SPAWN_CLEAR - 1.0) * (SPAWN_CLEAR - 1.0) {
                    assert!(!banded, "seed {seed}: a void near the spawn at ({x}, {z})");
                    shut += usize::from(matches!(void, Void::Closed { .. }));
                } else {
                    open += usize::from(banded);
                }
            }
        }
    }
    assert!(
        shut > 0 && open > 0,
        "the lens near the spawns: {shut} shut, {open} open"
    );
}

#[test]
fn the_tutorials_start_village_stands_at_the_official_height() {
    // The start zone's plateau, under the start village, is the official 87 in every world: the
    // village's plug one over it, its floor one over the plug, the Origin Portal Potion's exit on
    // that floor. Its hills hold no lens.
    for seed in [7, 11, 12_345, 3_720_486_879] {
        let g = AdventureGround::new(TierWorld::tutorial(seed), template()).unwrap();
        let [sx, sz] = g.spawn_column();
        assert_eq!((g.plateau(), g.height(sx, sz)), (87, 87), "seed {seed}");
        assert_eq!((g.plateau() + 3) as f32, TUTORIAL_ORIGIN[1]);
        let start = g.zone_at(sx, sz);
        let mut seen = 0;
        for x in (sx - 200..=sx + 200).step_by(4) {
            for z in (sz - 200..=sz + 200).step_by(4) {
                if g.zone_at(x, z) != start {
                    continue;
                }
                seen += 1;
                let profile = g.profile_alone(x, z);
                let void = profile.layers.bands.iter().any(Option::is_some);
                assert!(!void, "seed {seed}: a void at ({x}, {z})");
            }
        }
        assert!(seen > 500, "seed {seed}: {seen} columns of the start zone");
    }
}
