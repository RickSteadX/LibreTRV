//! Neon City's own tests (design wg2 sections 6.3 and 9): the capture's measures its fixture keeps
//! (tests/fixtures/biome_acceptance/neon.yaml; survey-neoncity's neonmetrics.py in Rust, its
//! definitions kept, pooled over the sample's worlds), and the plasma a floor takes.

use std::collections::HashMap;

use crate::adventure::shapes::harness::fixture::PathRows;
use crate::adventure::shapes::harness::metrics::Metrics;
use crate::adventure::shapes::harness::sample::{BLOCK_COLUMNS, Run, Sample};
use crate::adventure::shapes::harness::{self, Extra};
use crate::adventure::tests::{ground, made_up_kits};
use crate::block_kinds;
use crate::data::Data;

/// The kinds neonmetrics.py leaves out of the ground: decorations and prefabs.
const DECOR: [u16; 8] = [18, 21, 23, 24, 54, 55, 56, 159];

/// The plots' levels (OBSERVED, survey 2.2).
const LEVELS: [i32; 10] = [61, 62, 64, 65, 67, 68, 69, 71, 72, 74];

/// The quantiles neonmetrics.py prints.
const QS: [f64; 9] = [0.01, 0.05, 0.1, 0.25, 0.5, 0.75, 0.9, 0.95, 0.99];

/// Still plasma, and the grass and dirt of the city.
const PLASMA: u16 = 70;
const GRASS: (u16, u32) = (2, 8);
const DIRT: (u16, u32) = (1, 7);

/// A block column as neonmetrics.py reads it.
#[derive(Debug, Clone)]
struct Col {
    /// The top ground cell's `y` and kind, value.
    top: i32,
    kind: (u16, u32),
    /// The liquid over the ground: the kind of its highest run, and that run's lowest and highest.
    liquid: Option<(u16, i32, i32)>,
    /// The ground's runs from the top down while they touch, at most three: kind, value, thickness
    /// and lowest `y`.
    stack: Vec<(u16, u32, i32, i32)>,
}

impl Col {
    fn of(runs: &[Run]) -> Option<Self> {
        let ground =
            |run: &Run| block_kinds::collides(run.cell.kind) && !DECOR.contains(&run.cell.kind);
        let top_run = runs
            .iter()
            .filter(|run| ground(run))
            .max_by_key(|run| run.high)?;
        let top = i32::from(top_run.high);
        let liquid = (runs.iter())
            .filter(|run| block_kinds::liquid(run.cell.kind) && i32::from(run.high) > top)
            .max_by_key(|run| run.high)
            .map(|run| (run.cell.kind, i32::from(run.low), i32::from(run.high)));
        let mut stack: Vec<(u16, u32, i32, i32)> = Vec::new();
        for run in runs.iter().rev() {
            let (low, high) = (i32::from(run.low), i32::from(run.high));
            if !ground(run) || low > top {
                continue;
            }
            if stack.last().is_some_and(|last| last.3 != high + 1) {
                break;
            }
            stack.push((run.cell.kind, run.value(), high - low + 1, low));
            if stack.len() >= 3 {
                break;
            }
        }
        Some(Self {
            top,
            kind: (top_run.cell.kind, top_run.value()),
            liquid,
            stack,
        })
    }
}

/// Whether the coordinate `c` lies on the channels' lattice (survey 2.4).
fn on_lattice(c: i32) -> bool {
    (80..=132).contains(&(16 * i64::from(c)).rem_euclid(425))
}

/// The values at [`QS`] of `values`, as neonmetrics.py takes them.
fn quantiles(values: &mut [i32]) -> Vec<f64> {
    values.sort_unstable();
    let last = values.len().saturating_sub(1);
    // Within the list: the conversions are exact.
    (QS.iter())
        .map(|&q| f64::from(values[((q * last as f64 + 0.5) as usize).min(last)]))
        .collect()
}

/// The phase of `period` holding most of `counts`, and that most.
fn best(counts: &HashMap<i32, u64>, period: i32) -> (i32, u64) {
    (0..period)
        .map(|phase| (phase, counts.get(&phase).copied().unwrap_or(0)))
        .fold((0, 0), |a, b| if b.1 > a.1 { b } else { a })
}

/// The modal value of `values` and how many hold it, the lowest value of a tie.
fn mode(values: &[i32]) -> (i32, usize) {
    let mut counts: HashMap<i32, usize> = HashMap::new();
    for &v in values {
        *counts.entry(v).or_default() += 1;
    }
    (counts.into_iter())
        .max_by_key(|&(v, n)| (n, -v))
        .unwrap_or_default()
}

/// neonmetrics.py's counts, summed over the worlds.
#[derive(Debug, Default)]
struct Tally {
    columns: u64,
    still: u64,
    still_on: u64,
    still_on_dirt: u64,
    lattice: u64,
    lattice_wet: u64,
    steps: u64,
    steps_on_40: u64,
    steps_off_40: u64,
    steps_on_10: u64,
    cells: u64,
    cells_flat: u64,
    modes: [u64; 11],
    dlevels: [u64; 5],
    squares: u64,
    raised: Vec<i32>,
    raised2: u64,
    beside_raised: [u64; 2],
    dry: u64,
    dry_grass: u64,
    dirt: Vec<i32>,
    dirt_pairs: [Vec<(i32, i32)>; 3],
    grass: u64,
    stone0: Vec<i32>,
}

impl Tally {
    /// Adds a world's own columns (neonmetrics.py's `world_metrics`).
    fn world(&mut self, cols: &HashMap<[i32; 2], Col>) {
        let mut clean: HashMap<[i32; 2], i32> = HashMap::new();
        let mut sorted: Vec<[i32; 2]> = cols.keys().copied().collect();
        sorted.sort_unstable();
        for &[x, z] in &sorted {
            let col = &cols[&[x, z]];
            self.columns += 1;
            let lattice = on_lattice(x) || on_lattice(z);
            let kind = col.liquid.map(|(kind, _, _)| kind);
            if kind == Some(PLASMA) {
                self.still += 1;
                self.still_on += u64::from(lattice);
                self.still_on_dirt += u64::from(col.kind == DIRT);
            }
            if lattice {
                self.lattice += 1;
                self.lattice_wet += u64::from(matches!(kind, Some(70 | 71)));
            }
            if kind.is_none() {
                self.dry += 1;
                self.dry_grass += u64::from(col.kind == GRASS);
                if [1, 2, 3, 50, 51].contains(&col.kind.0) {
                    clean.insert([x, z], col.top);
                }
            }
            if kind.is_none() && col.kind == GRASS && col.stack.len() >= 3 && col.stack[1].0 == 1 {
                self.grass += 1;
                self.dirt.push(col.stack[1].2);
                if (col.stack[2].0, col.stack[2].1) == (3, 0) {
                    self.stone0.push(col.stack[2].3);
                }
            }
        }
        // Steps of 2 or more between clean neighbours, by their lattice phase along each axis.
        let (mut on_x, mut on_z) = (HashMap::new(), HashMap::new());
        let mut steps = 0;
        for &[x, z] in &sorted {
            let Some(&h) = clean.get(&[x, z]) else {
                continue;
            };
            for (dx, dz, counts, c) in [(1, 0, &mut on_x, x + 1), (0, 1, &mut on_z, z + 1)] {
                if clean
                    .get(&[x + dx, z + dz])
                    .is_some_and(|&h2| (h2 - h).abs() >= 2)
                {
                    *counts.entry(c.rem_euclid(40)).or_insert(0u64) += 1;
                    steps += 1;
                }
            }
        }
        let ((px, nx), (pz, nz)) = (best(&on_x, 40), best(&on_z, 40));
        let on_40 = nx + nz;
        let mut tens = [HashMap::new(), HashMap::new()];
        for (counts, phase, ten) in [(&on_x, px, 0), (&on_z, pz, 1)] {
            for (&r, &n) in counts {
                if r != phase {
                    *tens[ten].entry(r % 10).or_insert(0) += n;
                }
            }
        }
        let ((qx, mx), (qz, mz)) = (best(&tens[0], 10), best(&tens[1], 10));
        self.steps += steps;
        self.steps_on_40 += on_40;
        self.steps_off_40 += steps - on_40;
        self.steps_on_10 += mx + mz;
        // The 40-squares' modes.
        let mut squares: HashMap<[i32; 2], Vec<i32>> = HashMap::new();
        for (&[x, z], &h) in &clean {
            let at = [(x - px).div_euclid(40), (z - pz).div_euclid(40)];
            squares.entry(at).or_default().push(h);
        }
        let mut modes: HashMap<[i32; 2], i32> = HashMap::new();
        for (&at, heights) in &squares {
            if heights.len() < 800 {
                continue;
            }
            let (top, n) = mode(heights);
            modes.insert(at, top);
            self.cells += 1;
            self.cells_flat += u64::from(2 * n >= heights.len());
            let k = LEVELS.iter().position(|&level| level == top);
            self.modes[k.unwrap_or(10)] += 1;
        }
        for (&[i, j], &m) in &modes {
            for n in [[i + 1, j], [i, j + 1]] {
                let index = |h: i32| LEVELS.iter().position(|&level| level == h);
                if let (Some(&u), Some(a)) = (modes.get(&n), index(m))
                    && let Some(b) = index(u)
                {
                    self.dlevels[a.abs_diff(b).min(4)] += 1;
                }
            }
        }
        // The 10-squares on the best 10-phase, at one height on 80 % of their clean columns.
        let mut tens: HashMap<[i32; 2], Vec<i32>> = HashMap::new();
        for (&[x, z], &h) in &clean {
            let at = [(x - qx).div_euclid(10), (z - qz).div_euclid(10)];
            tens.entry(at).or_default().push(h);
        }
        let mut rises: HashMap<[i32; 2], i32> = HashMap::new();
        for (&[i, j], heights) in &tens {
            if heights.len() < 100 {
                continue;
            }
            let (top, n) = mode(heights);
            if 5 * n < 4 * heights.len() {
                continue;
            }
            let centre = [i * 10 + qx + 5, j * 10 + qz + 5];
            let plot = [
                (centre[0] - px).div_euclid(40),
                (centre[1] - pz).div_euclid(40),
            ];
            if let Some(&m) = modes.get(&plot) {
                rises.insert([i, j], top - m);
            }
        }
        for (&[i, j], &dh) in &rises {
            self.squares += u64::from(dh >= 0);
            if dh <= 0 {
                continue;
            }
            self.raised.push(dh);
            self.raised2 += u64::from(dh >= 2);
            for n in [[i + 1, j], [i - 1, j], [i, j + 1], [i, j - 1]] {
                if let Some(&u) = rises.get(&n) {
                    self.beside_raised[0] += 1;
                    self.beside_raised[1] += u64::from(u > 0);
                }
            }
        }
        // The dirt's thickness at lags along x, from every fourth column.
        let dirt: HashMap<[i32; 2], i32> = (sorted.iter())
            .filter_map(|&at| {
                let col = &cols[&at];
                let grass = col.liquid.is_none() && col.kind == GRASS;
                (grass && col.stack.len() >= 3 && col.stack[1].0 == 1)
                    .then_some((at, col.stack[1].2))
            })
            .collect();
        for &[x, z] in &sorted {
            let Some(&v) = dirt.get(&[x, z]) else {
                continue;
            };
            if (x + z).rem_euclid(4) != 0 {
                continue;
            }
            for (pairs, lag) in self.dirt_pairs.iter_mut().zip([8, 16, 32]) {
                if let Some(&u) = dirt.get(&[x + lag, z]) {
                    pairs.push((v, u));
                }
            }
        }
    }

    /// The measures, each where it has something to measure.
    fn metrics(mut self) -> Metrics {
        let mut m = Metrics::default();
        let mut share = |name: &str, a: u64, b: u64, scale: f64| {
            if b > 0 {
                m.set(name, [scale * a as f64 / b as f64]);
            }
        };
        share("plasma70_pct", self.still, self.columns, 100.0);
        share("still_on_lattice", self.still_on, self.still, 1.0);
        share("still_on_dirt", self.still_on_dirt, self.still, 1.0);
        share("lattice_wet", self.lattice_wet, self.lattice, 1.0);
        share("steps_on_40", self.steps_on_40, self.steps, 1.0);
        share(
            "steps_on_10_of_rest",
            self.steps_on_10,
            self.steps_off_40,
            1.0,
        );
        share("cells_flat_share", self.cells_flat, self.cells, 1.0);
        share(
            "modes_in_level_set",
            self.cells - self.modes[10],
            self.cells,
            1.0,
        );
        share("raised2_share", self.raised2, self.squares, 1.0);
        share(
            "raised_nb_raised",
            self.beside_raised[1],
            self.beside_raised[0],
            1.0,
        );
        share("dry_top_grass_pct", self.dry_grass, self.dry, 100.0);
        share(
            "stone0_under_dirt",
            self.stone0.len() as u64,
            self.grass,
            1.0,
        );
        let shares = |counts: &[u64], scale: f64| -> Vec<f64> {
            let all: u64 = counts.iter().sum();
            counts
                .iter()
                .map(|&n| scale * n as f64 / all as f64)
                .collect()
        };
        if self.cells > 0 {
            m.set("mode_hist", shares(&self.modes, 1.0)[..10].to_vec());
        }
        if self.dlevels.iter().sum::<u64>() > 0 {
            m.set("nb_dlevel_pct", shares(&self.dlevels, 100.0));
        }
        if !self.raised.is_empty() {
            m.set("raised_dh_q", quantiles(&mut self.raised));
        }
        if !self.dirt.is_empty() {
            let n = self.dirt.len() as f64;
            let mean = self.dirt.iter().map(|&v| f64::from(v)).sum::<f64>() / n;
            let var = (self.dirt.iter())
                .map(|&v| (f64::from(v) - mean).powi(2))
                .sum::<f64>()
                / n;
            let ac = self.dirt_pairs.iter().map(|pairs| {
                let cov = (pairs.iter())
                    .map(|&(a, b)| (f64::from(a) - mean) * (f64::from(b) - mean))
                    .sum::<f64>();
                cov / pairs.len().max(1) as f64 / var.max(f64::MIN_POSITIVE)
            });
            m.set("dirt_autocorr", ac.collect::<Vec<_>>());
            m.set("dirt_q", quantiles(&mut self.dirt));
        }
        if !self.stone0.is_empty() {
            m.set("stone0_bottom_q", quantiles(&mut self.stone0));
        }
        m
    }
}

/// Neon City's measures for the harness.
struct NeonCity;

impl Extra for NeonCity {
    fn metrics(&self, sample: &Sample, _: &PathRows) -> Metrics {
        let mut tally = Tally::default();
        for world in &sample.worlds {
            let mut cols = HashMap::new();
            for column in &world.columns {
                for i in 0..BLOCK_COLUMNS {
                    if let (true, Some(col)) = (column.own[i], Col::of(column.runs(i))) {
                        cols.insert(column.at(i), col);
                    }
                }
            }
            tally.world(&cols);
        }
        tally.metrics()
    }
}

#[test]
fn neon_city_matches_the_capture() {
    // Quick rows with every cargo test, all rows under TRV_BIOME_FULL=1 (design wg2 6.1).
    harness::check("neon", &NeonCity);
}

/// A lot's floor or a dungeon's ramp that moves a channel's column takes its plasma: none in the
/// floor's top cell or over it, as the official's lots and dungeons replace channel cells. A
/// channel's column no floor moves keeps its plasma flush, under a lot's base or an ore node
/// neither.
#[test]
fn a_floor_that_moves_a_channel_takes_its_plasma() {
    let (mut moved, mut kept) = (0, 0);
    for (tier, seed) in [(6, 3), (8, 5)] {
        let g = ground(tier, seed)
            .with_dungeons(made_up_kits())
            .with_lots(Data::builtin());
        let [sx, sz] = g.spawn_column();
        for x in (sx - 400..sx + 400).step_by(3) {
            for z in (sz - 400..sz + 400).step_by(3) {
                let natural = g.natural_at(x, z);
                let flush = natural
                    .wet
                    .liquid
                    .is_some_and(|(top, _)| top == natural.height);
                if !flush {
                    continue;
                }
                let height = g.height(x, z);
                for y in height + 1..=natural.height.max(height) + 1 {
                    let cell = g.cell(x, y, z);
                    assert!(!block_kinds::liquid(cell.kind), "({x}, {y}, {z}): {cell:?}");
                }
                let top = g.cell(x, height, z).kind;
                if height != natural.height {
                    moved += 1;
                    assert!(!block_kinds::liquid(top), "({x}, {height}, {z}): {top}");
                } else {
                    kept += usize::from(top == PLASMA);
                }
            }
        }
    }
    assert!(moved >= 20 && kept >= 1_000, "{moved} moved, {kept} kept");
}
