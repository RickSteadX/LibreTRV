//! The toolkit's core metrics in ground mode (design wg2 6.2; /dev/shm/wg2/tools/metrics.py, whose
//! names and definitions these keep). Each counted block column is reduced to its ground runs:
//! the colliding kinds less the drop set (glass, prefab structures, glows, updrafts, and trees
//! where they are not the ground), liquids and non-colliding kinds counting as air. Shares are in
//! percent. Unlike the toolkit nothing is rounded, and a metric with nothing to measure (no
//! liquid, no gap) is left out.
//!
//! Names: `surface_q`, `gap_q`, `thick_top_q`, `thick_top_major_q`, `water_top_q`, `water_depth_q`
//! (quantiles 0, 1, 5, 10, 25, 50, 75, 90, 95, 99, 100 %); `surface_mean`, `surface_sd`,
//! `surface_hist8` (32 bins of 8 blocks); `empty_pct`, `liquid_pct`, `multi_run_pct`,
//! `covered_pct`, `overhang_edge_pct`; `layers_all`, `layers_major` (shares of 1, 2 and 3 or more
//! runs, of all counted columns); `gap_bins` (1, 2-3, 4-7, 8-15, 16-31, 32-63, 64+),
//! `gaps_per_col`; `thick_all_bins` (1, 2-3, 4-7, 8-15, 16-31, 32-63, 64-127, 128+);
//! `major_<n>_<k>_bottom_q` and `_top_q` (q10, q50, q90 of major layer `k` from the top in columns
//! of `n` major layers, 3 for 3 or more); `slope_bins` (0, 1, 2, 3, 4-5, 6-8, 9-15, 16-31, 32+),
//! `slope_mean`; `autocorr` (lags 1, 2, 3, 4, 6, 8, 12, 16, 24, 32, 48, 64), `corr_length`
//! (infinite for the toolkit's `>64`); `mat_surface.<kind>:<value>`, `mat_soil.<k>:<v>`,
//! `mat_deep.<k>:<v>`, `liquid_kinds.<kind>` (0 where absent; the bare family name holds how many
//! cells its shares count). Besides the toolkit's, the shared
//! per-column checks: `soil_tree_pct` and `soil_tree_near_pct` (soil depth equal to the soil tree,
//! within 1 of it) and `wedge_pct` (3:0 the first cell under the soil), over dry columns whose
//! soil ends on ground.

use std::collections::{BTreeMap, HashMap};

use super::sample::{BLOCK_COLUMNS, MapColumn, Run};
use crate::adventure::shapes::data::Soil;
use crate::adventure::shapes::toolbox::soil;
use crate::block_kinds;

/// Kinds left out of the ground: glass, prefab structures, deco glows, updrafts (the toolkit's).
const DEFAULT_DROP: [u16; 6] = [18, 23, 54, 55, 56, 159];

/// Colour blocks: trees, except where they are a fifth of the colliding cells or more (candy's
/// ground).
const TREE_KIND: u16 = 21;

/// Air gaps below this merge into one major layer.
const MAJOR_GAP: i32 = 12;

const LAGS: [i32; 12] = [1, 2, 3, 4, 6, 8, 12, 16, 24, 32, 48, 64];
const SLOPE_BINS: [(i32, i32); 9] = [
    (0, 0),
    (1, 1),
    (2, 2),
    (3, 3),
    (4, 5),
    (6, 8),
    (9, 15),
    (16, 31),
    (32, 255),
];
const GAP_BINS: [(i32, i32); 7] = [
    (1, 1),
    (2, 3),
    (4, 7),
    (8, 15),
    (16, 31),
    (32, 63),
    (64, 255),
];
const THICK_BINS: [(i32, i32); 8] = [
    (1, 1),
    (2, 3),
    (4, 7),
    (8, 15),
    (16, 31),
    (32, 63),
    (64, 127),
    (128, 255),
];
const QS: [f64; 11] = [0.0, 0.01, 0.05, 0.1, 0.25, 0.5, 0.75, 0.9, 0.95, 0.99, 1.0];
const MAJOR_QS: [f64; 3] = [0.1, 0.5, 0.9];

/// The soil's kinds: dirt, grass, sand, snow, permafrost.
const SOIL_KINDS: [u16; 5] = [1, 2, 20, 100, 102];

/// The families of shares whose absent keys are 0.
const SHARES: [&str; 4] = ["mat_surface.", "mat_soil.", "mat_deep.", "liquid_kinds."];

/// Metrics by name: a scalar is one value.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Metrics(BTreeMap<String, Vec<f64>>);

impl Metrics {
    pub(crate) fn set(&mut self, name: impl Into<String>, value: impl Into<Vec<f64>>) {
        self.0.insert(name.into(), value.into());
    }

    /// The metric `name`; 0 for a share that was measured but never seen.
    pub(crate) fn get(&self, name: &str) -> Option<&[f64]> {
        const ZERO: &[f64] = &[0.0];
        match self.0.get(name) {
            Some(value) => Some(value),
            None => {
                let family = SHARES.iter().find(|share| name.starts_with(*share))?;
                let measured = family.trim_end_matches('.');
                self.0.contains_key(measured).then_some(ZERO)
            }
        }
    }

    /// Adds `other`'s metrics, its own names taking the place of these.
    pub(crate) fn extend(&mut self, other: Metrics) {
        self.0.extend(other.0);
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&String, &Vec<f64>)> {
        self.0.iter()
    }
}

/// An integer histogram.
type Hist = BTreeMap<i32, u64>;

fn add(h: &mut Hist, v: i32) {
    *h.entry(v).or_default() += 1;
}

fn total(h: &Hist) -> u64 {
    h.values().sum()
}

/// The quantiles `qs` of `h`, as the toolkit takes them; `None` when it is empty.
fn quantiles(h: &Hist, qs: &[f64]) -> Option<Vec<f64>> {
    let tot = total(h);
    if tot == 0 {
        return None;
    }
    let quantile = |q: f64| {
        let target = q * (tot - 1) as f64;
        let mut acc = 0;
        for (&k, &n) in h {
            acc += n;
            if acc as f64 > target {
                return f64::from(k);
            }
        }
        f64::from(*h.keys().last().unwrap_or(&0))
    };
    Some(qs.iter().map(|&q| quantile(q)).collect())
}

/// The shares of `h` in each of `bins`, in percent.
fn binned(h: &Hist, bins: &[(i32, i32)]) -> Vec<f64> {
    let tot = total(h).max(1) as f64;
    (bins.iter())
        .map(|&(low, high)| 100.0 * h.range(low..=high).map(|(_, n)| *n).sum::<u64>() as f64 / tot)
        .collect()
}

/// The mean of `h`.
fn mean(h: &Hist) -> Option<f64> {
    let tot = total(h);
    (tot > 0).then(|| {
        h.iter()
            .map(|(&k, &n)| f64::from(k) * n as f64)
            .sum::<f64>()
            / tot as f64
    })
}

/// The shares of 1, 2 and 3 or more layers among all counted columns.
fn layer_shares(h: &Hist) -> Vec<f64> {
    let tot = total(h).max(1) as f64;
    let n = |low: i32, high: i32| h.range(low..=high).map(|(_, n)| *n).sum::<u64>() as f64;
    vec![
        100.0 * n(1, 1) / tot,
        100.0 * n(2, 2) / tot,
        100.0 * n(3, i32::MAX) / tot,
    ]
}

/// Percent `a` of `b`.
fn pct(a: u64, b: u64) -> f64 {
    if b == 0 {
        0.0
    } else {
        100.0 * a as f64 / b as f64
    }
}

/// The kinds left out of the ground in the map columns `worlds`: the toolkit's, plus colour
/// blocks where they are under a fifth of the colliding cells of every `max(1, n / 200)`th map
/// column.
fn drop_set(worlds: &[&[MapColumn]]) -> Vec<u16> {
    let all: Vec<&MapColumn> = worlds.iter().flat_map(|w| w.iter()).collect();
    let stride = (all.len() / 200).max(1);
    let (mut trees, mut colliding) = (0u64, 0u64);
    for column in all.iter().step_by(stride) {
        for i in 0..BLOCK_COLUMNS {
            for run in column.runs(i) {
                if block_kinds::collides(run.cell.kind) {
                    let n = u64::from(run.high - run.low) + 1;
                    colliding += n;
                    if run.cell.kind == TREE_KIND {
                        trees += n;
                    }
                }
            }
        }
    }
    let mut drop = DEFAULT_DROP.to_vec();
    if (trees as f64 / colliding.max(1) as f64) < 0.2 {
        drop.push(TREE_KIND);
    }
    drop
}

/// The cell `(kind, value)` of the run holding `y`.
fn cell_at(runs: &[Run], y: i32) -> Option<&Run> {
    runs.iter()
        .find(|run| (i32::from(run.low)..=i32::from(run.high)).contains(&y))
}

fn key(run: &Run) -> String {
    format!("{}:{}", run.cell.kind, run.value())
}

/// The metrics of the counted block columns of `worlds`' map columns (a sample's, world by world).
pub(crate) fn ground(worlds: &[&[MapColumn]]) -> Metrics {
    let drop = drop_set(worlds);
    let is_ground =
        |run: &Run| block_kinds::collides(run.cell.kind) && !drop.contains(&run.cell.kind);
    let is_liquid = |run: &Run| block_kinds::liquid(run.cell.kind);

    // Pass 1: each counted block column's top ground cell, -1 for none, `None` for not counted.
    let mut index: HashMap<(usize, i32, i32), usize> = HashMap::new();
    let mut surfaces: Vec<(usize, &MapColumn, [Option<i32>; BLOCK_COLUMNS])> = Vec::new();
    for (w, columns) in worlds.iter().enumerate() {
        for column in columns.iter() {
            let tops = std::array::from_fn(|i| {
                column.own[i].then(|| {
                    (column.runs(i).iter().rev())
                        .find(|run| is_ground(run))
                        .map_or(-1, |run| i32::from(run.high))
                })
            });
            index.insert((w, column.origin[0], column.origin[1]), surfaces.len());
            surfaces.push((w, column, tops));
        }
    }
    let height = |w: usize, x: i32, z: i32| -> Option<i32> {
        let &at = index.get(&(w, x & !15, z & !15))?;
        surfaces[at].2[((x & 15) * 16 + (z & 15)) as usize]
    };

    let mut m = Metrics::default();
    let (mut surface, mut layers_all, mut layers_major, mut gaps) =
        (Hist::new(), Hist::new(), Hist::new(), Hist::new());
    let (mut thick_all, mut thick_top, mut thick_top_major, mut slopes) =
        (Hist::new(), Hist::new(), Hist::new(), Hist::new());
    let (mut water_top, mut water_depth) = (Hist::new(), Hist::new());
    let mut liquid_kinds: BTreeMap<String, u64> = BTreeMap::new();
    let mut materials: [BTreeMap<String, u64>; 3] = Default::default();
    let mut major_bounds: BTreeMap<(usize, usize), (Hist, Hist)> = BTreeMap::new();
    let (mut n_cols, mut n_empty, mut n_liquid) = (0u64, 0u64, 0u64);
    let (mut n_overhang, mut n_multi, mut n_covered) = (0u64, 0u64, 0u64);
    let (mut soil_measured, mut soil_exact, mut soil_near, mut soil_wedge) = (0u64, 0, 0, 0);

    // Pass 2: the runs.
    for &(w, column, tops) in &surfaces {
        for (i, top) in tops.iter().enumerate() {
            let Some(top) = *top else {
                continue;
            };
            n_cols += 1;
            let runs = column.runs(i);
            let [x, z] = column.at(i);
            let mut merged: Vec<[i32; 2]> = Vec::new();
            for run in runs.iter().filter(|run| is_ground(run)) {
                let (low, high) = (i32::from(run.low), i32::from(run.high));
                match merged.last_mut() {
                    Some(last) if last[1] + 1 == low => last[1] = high,
                    _ => merged.push([low, high]),
                }
            }
            // The highest liquid above the ground (anywhere, where there is none).
            let liquid = (runs.iter())
                .filter(|run| is_liquid(run) && i32::from(run.low) > top)
                .max_by_key(|run| run.high);
            if let Some(run) = liquid {
                let lt = i32::from(run.high);
                n_liquid += 1;
                add(&mut water_top, lt);
                add(&mut water_depth, if top >= 0 { lt - top } else { lt + 1 });
                *liquid_kinds.entry(run.cell.kind.to_string()).or_default() += 1;
            }
            if merged.is_empty() {
                n_empty += 1;
                add(&mut layers_all, 0);
                add(&mut layers_major, 0);
                continue;
            }
            add(&mut surface, top);
            add(&mut layers_all, merged.len() as i32);
            for [a, b] in &merged {
                add(&mut thick_all, b - a + 1);
            }
            let last = merged[merged.len() - 1];
            add(&mut thick_top, last[1] - last[0] + 1);
            for pair in merged.windows(2) {
                add(&mut gaps, pair[1][0] - pair[0][1] - 1);
            }
            let mut major = vec![merged[0]];
            for &[a, b] in &merged[1..] {
                let end = major.len() - 1;
                if a - major[end][1] - 1 < MAJOR_GAP {
                    major[end][1] = b;
                } else {
                    major.push([a, b]);
                }
            }
            let nm = major.len();
            add(&mut layers_major, nm as i32);
            add(
                &mut thick_top_major,
                major[nm - 1][1] - major[nm - 1][0] + 1,
            );
            if nm >= 2 {
                n_covered += 1;
            }
            for k in 0..nm.min(3) {
                let [a, b] = major[nm - 1 - k];
                let bounds = major_bounds.entry((nm.min(3), k)).or_default();
                add(&mut bounds.0, a);
                add(&mut bounds.1, b);
            }
            if merged.len() >= 2 {
                n_multi += 1;
                let gap_top = last[0] - 1;
                let opens = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                    .into_iter()
                    .any(|(dx, dz)| height(w, x + dx, z + dz).is_some_and(|h| h < gap_top));
                n_overhang += u64::from(opens);
            }
            for (dx, dz) in [(1, 0), (0, 1)] {
                if let Some(h) = height(w, x + dx, z + dz).filter(|&h| h >= 0) {
                    add(&mut slopes, (h - top).abs());
                }
            }
            // Materials: the top ground cell, 1 to 3 under it, 12, 16 and 20 under it.
            let [surface_mat, soil_mat, deep_mat] = &mut materials;
            if let Some(run) = cell_at(runs, top) {
                *surface_mat.entry(key(run)).or_default() += 1;
            }
            for d in 1..=3 {
                if let Some(run) = cell_at(runs, top - d).filter(|run| is_ground(run)) {
                    *soil_mat.entry(key(run)).or_default() += 1;
                }
            }
            for d in [12, 16, 20] {
                if top - d >= 4 {
                    let k = cell_at(runs, top - d).map_or_else(|| "0:0".to_owned(), key);
                    *deep_mat.entry(k).or_default() += 1;
                }
            }
            // The soil: its depth down to the first cell of another kind, where that is ground.
            if liquid.is_none() {
                let under = (0..=top).rev().find(|&y| {
                    cell_at(runs, y).is_none_or(|run| !SOIL_KINDS.contains(&run.cell.kind))
                });
                let end = under.and_then(|y| {
                    cell_at(runs, y)
                        .filter(|run| is_ground(run))
                        .map(|r| (y, r))
                });
                if let (Some((y, run)), Some(tree)) = (end, soil::depth(Soil::Tree, x, z)) {
                    let depth = top - y;
                    soil_measured += 1;
                    soil_exact += u64::from(depth == tree);
                    soil_near += u64::from((depth - tree).abs() <= 1);
                    soil_wedge += u64::from(run.cell.kind == 3 && run.value() == 0);
                }
            }
        }
    }

    // The surface's autocorrelation on a 4-block lattice of anchors, along x and z.
    let tops = || {
        surfaces
            .iter()
            .flat_map(|s| s.2.iter().flatten().copied().filter(|&h| h >= 0))
    };
    let count = tops().count();
    if count > 10 {
        let mu = tops().map(i64::from).sum::<i64>() as f64 / count as f64;
        let var = tops().map(|h| (f64::from(h) - mu).powi(2)).sum::<f64>() / count as f64;
        let mut autocorr = Vec::with_capacity(LAGS.len());
        for lag in LAGS {
            let (mut num, mut cnt) = (0.0, 0u64);
            for &(w, column, tops) in &surfaces {
                for i in (0..BLOCK_COLUMNS).step_by(4).filter(|i| (i / 16) % 4 == 0) {
                    let Some(h0) = tops[i].filter(|&h| h >= 0) else {
                        continue;
                    };
                    let [x, z] = column.at(i);
                    for (dx, dz) in [(lag, 0), (0, lag)] {
                        if let Some(h1) = height(w, x + dx, z + dz).filter(|&h| h >= 0) {
                            num += (f64::from(h0) - mu) * (f64::from(h1) - mu);
                            cnt += 1;
                        }
                    }
                }
            }
            autocorr.push(if cnt > 0 && var > 0.0 {
                num / cnt as f64 / var
            } else {
                f64::NAN
            });
        }
        m.set("surface_mean", [mu]);
        m.set("surface_sd", [var.sqrt()]);
        m.set("corr_length", [corr_length(&autocorr)]);
        m.set("autocorr", autocorr);
    }

    m.set("map_columns", [surfaces.len() as f64]);
    m.set("block_columns", [n_cols as f64]);
    m.set("empty_pct", [pct(n_empty, n_cols)]);
    m.set("liquid_pct", [pct(n_liquid, n_cols)]);
    m.set("multi_run_pct", [pct(n_multi, n_cols)]);
    m.set("covered_pct", [pct(n_covered, n_cols)]);
    m.set("overhang_edge_pct", [pct(n_overhang, n_cols)]);
    for (name, h) in [
        ("surface_q", &surface),
        ("gap_q", &gaps),
        ("thick_top_q", &thick_top),
        ("thick_top_major_q", &thick_top_major),
        ("water_top_q", &water_top),
        ("water_depth_q", &water_depth),
    ] {
        if let Some(q) = quantiles(h, &QS) {
            m.set(name, q);
        }
    }
    let surface_total = total(&surface).max(1) as f64;
    let hist8 = (0..32).map(|b| {
        100.0
            * surface
                .range(b * 8..b * 8 + 8)
                .map(|(_, n)| *n)
                .sum::<u64>() as f64
            / surface_total
    });
    m.set("surface_hist8", hist8.collect::<Vec<_>>());
    m.set("layers_all", layer_shares(&layers_all));
    m.set("layers_major", layer_shares(&layers_major));
    m.set("gap_bins", binned(&gaps, &GAP_BINS));
    m.set("gaps_per_col", [total(&gaps) as f64 / n_cols.max(1) as f64]);
    m.set("thick_all_bins", binned(&thick_all, &THICK_BINS));
    for ((n, k), (bottom, top)) in &major_bounds {
        if let Some(q) = quantiles(bottom, &MAJOR_QS) {
            m.set(format!("major_{n}_{k}_bottom_q"), q);
        }
        if let Some(q) = quantiles(top, &MAJOR_QS) {
            m.set(format!("major_{n}_{k}_top_q"), q);
        }
    }
    m.set("slope_bins", binned(&slopes, &SLOPE_BINS));
    if let Some(slope) = mean(&slopes) {
        m.set("slope_mean", [slope]);
    }
    let mut shares = |family: &str, h: &BTreeMap<String, u64>| {
        let tot = h.values().sum::<u64>().max(1) as f64;
        m.set(family, [tot]);
        for (k, n) in h {
            m.set(format!("{family}.{k}"), [100.0 * *n as f64 / tot]);
        }
    };
    let [surface_mat, soil_mat, deep_mat] = &materials;
    shares("mat_surface", surface_mat);
    shares("mat_soil", soil_mat);
    shares("mat_deep", deep_mat);
    shares("liquid_kinds", &liquid_kinds);
    if soil_measured > 0 {
        m.set("soil_tree_pct", [pct(soil_exact, soil_measured)]);
        m.set("soil_tree_near_pct", [pct(soil_near, soil_measured)]);
        m.set("wedge_pct", [pct(soil_wedge, soil_measured)]);
    }
    m
}

/// The first lag, interpolated, at which `autocorr` (at [`LAGS`]) falls below 1/e; infinite if it
/// never does.
fn corr_length(autocorr: &[f64]) -> f64 {
    let limit = 1.0 / std::f64::consts::E;
    let (mut prev_lag, mut prev) = (0.0, 1.0);
    for (&lag, &v) in LAGS.iter().zip(autocorr) {
        if v.is_nan() {
            continue;
        }
        let lag = f64::from(lag);
        if v < limit {
            if prev == v {
                return lag;
            }
            return prev_lag + (prev - limit) / (prev - v) * (lag - prev_lag);
        }
        (prev_lag, prev) = (lag, v);
    }
    f64::INFINITY
}
