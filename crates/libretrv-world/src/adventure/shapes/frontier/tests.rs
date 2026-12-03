//! The Desert Frontier's own tests (design wg2 sections 6.3 and 9): the capture's rules and
//! distributions its fixture keeps (tests/fixtures/biome_acceptance/frontier.yaml; the measures of
//! the survey's checker, notes/wg2/frontier-probe/frontier_metrics.py, in Rust), and no mesa by a
//! dungeon.

use std::collections::{HashMap, HashSet, VecDeque};

use super::ROCK;
use super::mesa::MesaPlain;
use crate::adventure::dungeons::FLOOR_RAMP_MOST;
use crate::adventure::shapes::data::Soil;
use crate::adventure::shapes::harness::fixture::PathRows;
use crate::adventure::shapes::harness::metrics::Metrics;
use crate::adventure::shapes::harness::sample::{BLOCK_COLUMNS, Run, Sample};
use crate::adventure::shapes::harness::{self, Extra};
use crate::adventure::shapes::toolbox::soil;
use crate::adventure::tests::{ground, made_up_kits};

/// The kinds the checker counts as ground: dirt, grass, stone, bedrock, sand, desert rock and the
/// dungeons' hard dirt and stone.
const TERRAIN: [u16; 9] = [1, 2, 3, 15, 35, 22, 20, 50, 51];

/// A rock top at or over this is a mesa's.
const MESA_TOP: i32 = 90;

/// The cave layer's floors: a gap of 3 or more whose floor's top lies within it is a cave
/// (survey 2.5, 3.3).
const LAYER: [i32; 2] = [50, 72];

/// Where every gap of 3 or more has its floor: the layer and its chambers' rims (OBSERVED: 98.3
/// and 96.7 % of the natural columns' gaps; no tunnels).
const RIMS: [i32; 2] = [50, 79];

const N4: [[i32; 2]; 4] = [[1, 0], [-1, 0], [0, 1], [0, -1]];

/// The ring a closed bowl's centre lies 4 blocks under: 16 points at radius 12 (the checker's
/// `round(12 cos a), round(12 sin a)`).
const RING: [[i32; 2]; 16] = [
    [12, 0],
    [11, 5],
    [8, 8],
    [5, 11],
    [0, 12],
    [-5, 11],
    [-8, 8],
    [-11, 5],
    [-12, 0],
    [-11, -5],
    [-8, -8],
    [-5, -11],
    [0, -12],
    [5, -11],
    [8, -8],
    [11, -5],
];

/// A block column as the checker reads it.
#[derive(Debug, Clone, Copy)]
struct Col {
    top: i32,
    top_cell: (u16, u32),
    mesa: bool,
    /// A mesa's rock stands on stone and its top on 100 to 109.
    mesa_rule: bool,
    /// The highest gap of 3 or more whose floor lies in the layer: its floor's top and its roof's
    /// bottom.
    cave: Option<[i32; 2]>,
    /// Gaps of 3 or more, and those with their floor in [`RIMS`].
    gaps: u32,
    gaps_in_layer: u32,
    /// Grass over dirt: the dirt's cells, and whether grass and dirt reach the soil tree's depth
    /// where they end on stone.
    dirt: Option<i32>,
    tree: Option<bool>,
    seam: i32,
    buried_rock: bool,
}

impl Col {
    fn of(runs: &[Run], x: i32, z: i32) -> Option<Self> {
        let terrain: Vec<&Run> = (runs.iter())
            .filter(|run| TERRAIN.contains(&run.cell.kind))
            .collect();
        let last = terrain.last()?;
        let top = i32::from(last.high);
        let top_cell = (last.cell.kind, last.value());
        let liquid = (runs.iter())
            .any(|run| crate::block_kinds::liquid(run.cell.kind) && i32::from(run.low) > top);
        let mesa = top_cell.0 == 22 && top >= MESA_TOP;
        let under = |y: i32| (terrain.iter()).find(|run| i32::from(run.high) == y);
        let mesa_rule = mesa
            && (100..=109).contains(&top)
            && under(i32::from(last.low) - 1).is_some_and(|run| run.cell.kind == 3);
        let (mut cave, mut gaps, mut gaps_in_layer) = (None, 0, 0);
        for pair in terrain.windows(2) {
            let (floor, roof) = (i32::from(pair[0].high), i32::from(pair[1].low));
            if roof - floor - 1 < 3 {
                continue;
            }
            gaps += 1;
            gaps_in_layer += u32::from((RIMS[0]..=RIMS[1]).contains(&floor));
            if (LAYER[0]..=LAYER[1]).contains(&floor) {
                cave = Some([floor, roof]);
            }
        }
        let grass = top_cell.0 == 2 && terrain.len() > 1;
        let dirt = grass.then(|| {
            (terrain.iter())
                .filter(|run| run.cell.kind == 1)
                .map(|run| i32::from(run.high - run.low) + 1)
                .sum()
        });
        // Down from the top through grass and dirt to the first other cell.
        let tree = (grass && !liquid)
            .then(|| {
                let (mut depth, mut at) = (0, top);
                for run in terrain.iter().rev() {
                    if i32::from(run.high) != at {
                        return None;
                    }
                    if ![1, 2].contains(&run.cell.kind) {
                        return (run.cell.kind == 3).then_some(depth);
                    }
                    depth += i32::from(run.high - run.low) + 1;
                    at = i32::from(run.low) - 1;
                }
                None
            })
            .flatten()
            .map(|depth| Some(depth) == soil::depth(Soil::Tree, x, z));
        let seam = (terrain.iter())
            .filter(|run| run.cell.kind == 3 && run.value() == 0)
            .map(|run| i32::from(run.high - run.low) + 1)
            .sum();
        let buried_rock = top_cell.0 != 22
            && (terrain.iter()).any(|run| run.cell.kind == 22 && i32::from(run.high) <= 70);
        Some(Self {
            top,
            top_cell,
            mesa,
            mesa_rule,
            cave,
            gaps,
            gaps_in_layer,
            dirt,
            tree,
            seam,
            buried_rock,
        })
    }
}

/// The values at `qs` of sorted `values`, as the checker takes them.
fn quantiles<T: Copy + Into<f64> + PartialOrd>(values: &mut [T], qs: &[f64]) -> Vec<f64> {
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    if values.is_empty() {
        return Vec::new();
    }
    // Within the list: the conversion is exact.
    let at = |q: f64| values[(q * (values.len() - 1) as f64) as usize].into();
    qs.iter().map(|&q| at(q)).collect()
}

fn pct(n: usize, of: usize) -> f64 {
    100.0 * n as f64 / of.max(1) as f64
}

/// The share of columns that keep a rule, of `of` that it applies to: 100 where it applies to
/// none (a rule held by no column holds).
fn kept(n: usize, of: usize) -> f64 {
    if of == 0 { 100.0 } else { pct(n, of) }
}

/// The 4-connected components of `keys`.
fn components(keys: &HashSet<[i32; 2]>) -> Vec<Vec<[i32; 2]>> {
    let mut sorted: Vec<[i32; 2]> = keys.iter().copied().collect();
    sorted.sort_unstable();
    let (mut seen, mut out) = (HashSet::new(), Vec::new());
    for start in sorted {
        if !seen.insert(start) {
            continue;
        }
        let (mut queue, mut component) = (VecDeque::from([start]), Vec::new());
        while let Some(at) = queue.pop_front() {
            component.push(at);
            for [dx, dz] in N4 {
                let next = [at[0] + dx, at[1] + dz];
                if keys.contains(&next) && seen.insert(next) {
                    queue.push_back(next);
                }
            }
        }
        out.push(component);
    }
    out
}

/// A component's centroid, elongation (the square root of its covariance's eigenvalues' ratio)
/// and length.
fn shape(component: &[[i32; 2]]) -> ([f64; 2], f64, f64) {
    let n = component.len() as f64;
    let (sx, sz) = (component.iter()).fold((0.0, 0.0), |(a, b), k| {
        (a + f64::from(k[0]), b + f64::from(k[1]))
    });
    let (cx, cz) = (sx / n, sz / n);
    let (mut xx, mut zz, mut xz) = (0.0, 0.0, 0.0);
    for k in component {
        let (dx, dz) = (f64::from(k[0]) - cx, f64::from(k[1]) - cz);
        xx += dx * dx / n;
        zz += dz * dz / n;
        xz += dx * dz / n;
    }
    let (tr, det) = (xx + zz, xx * zz - xz * xz);
    let root = (tr * tr / 4.0 - det).max(0.0).sqrt();
    let elongation = ((tr / 2.0 + root) / (tr / 2.0 - root).max(0.25)).sqrt();
    ([cx, cz], elongation, 4.0 * (tr / 2.0 + root).sqrt())
}

/// What the checker measures of one world's block columns, added up over the worlds.
#[derive(Default)]
struct Tally {
    natural: usize,
    grass_tops: usize,
    rock_tops: usize,
    low_rock: usize,
    buried_rock: usize,
    plain: Vec<i32>,
    steps: [usize; 5],
    /// E|dh| sums and counts at the lags, all and plain under 100.
    dh: [[(f64, usize); 5]; 2],
    mesa_cols: usize,
    mesa_rule: usize,
    mesas: Vec<Mesa>,
    caves: usize,
    chambers: usize,
    floors: Vec<i32>,
    ceilings: Vec<i32>,
    gaps: u32,
    gaps_in_layer: u32,
    hills: Vec<Hill>,
    bowls: usize,
    dirt: Vec<i32>,
    tree: [usize; 2],
    seams: Vec<i32>,
    plain_60_100: usize,
}

struct Mesa {
    size: usize,
    top: i32,
    flat: f64,
    over: Option<i32>,
    wall: f64,
    elongation: f64,
    nn: Option<f64>,
}

struct Hill {
    size: usize,
    peak: i32,
    gradient: f64,
    elongation: f64,
}

const LAGS: [i32; 5] = [1, 4, 16, 64, 128];

impl Tally {
    fn world(&mut self, cols: &HashMap<[i32; 2], Col>) {
        let mut heights: HashMap<[i32; 2], i32> = HashMap::new();
        let (mut mesa, mut caves) = (HashMap::new(), HashMap::new());
        for (&at, col) in cols {
            self.natural += 1;
            self.gaps += col.gaps;
            self.gaps_in_layer += col.gaps_in_layer;
            if col.mesa {
                mesa.insert(at, col.top);
                self.rock_tops += 1;
                self.mesa_cols += 1;
                self.mesa_rule += usize::from(col.mesa_rule);
                continue;
            }
            heights.insert(at, col.top);
            self.plain.push(col.top);
            self.plain_60_100 += usize::from((60..=100).contains(&col.top));
            match col.top_cell {
                (2, 6) => self.grass_tops += 1,
                (22, _) => {
                    self.rock_tops += 1;
                    self.low_rock += 1;
                }
                _ => {}
            }
            self.buried_rock += usize::from(col.buried_rock);
            self.dirt.extend(col.dirt);
            if let Some(exact) = col.tree {
                self.tree[usize::from(exact)] += 1;
            }
            if col.seam > 0 {
                self.seams.push(col.seam);
            }
            if let Some(cave) = col.cave {
                caves.insert(at, cave);
            }
        }
        self.caves += caves.len();
        // Steps and the structure function, mesas left out.
        for (&[x, z], &h) in &heights {
            for [dx, dz] in [[1, 0], [0, 1]] {
                if let Some(&o) = heights.get(&[x + dx, z + dz]) {
                    let bin = match (o - h).abs() {
                        0 => 0,
                        1 => 1,
                        2..=3 => 2,
                        4..=8 => 3,
                        _ => 4,
                    };
                    self.steps[bin] += 1;
                }
            }
            if (x + z).rem_euclid(3) != 0 {
                continue;
            }
            for (k, lag) in LAGS.into_iter().enumerate() {
                for n in [[x + lag, z], [x, z + lag]] {
                    let Some(&o) = heights.get(&n) else {
                        continue;
                    };
                    let d = f64::from((o - h).abs());
                    self.dh[0][k].0 += d;
                    self.dh[0][k].1 += 1;
                    if h < 100 && o < 100 {
                        self.dh[1][k].0 += d;
                        self.dh[1][k].1 += 1;
                    }
                }
            }
        }
        self.mesas(&mesa, &heights);
        self.chambers(&caves, &heights);
        self.hills(&heights);
        self.bowls(&heights);
    }

    fn mesas(&mut self, mesa: &HashMap<[i32; 2], i32>, heights: &HashMap<[i32; 2], i32>) {
        let keys: HashSet<[i32; 2]> = mesa.keys().copied().collect();
        let mut found: Vec<(Mesa, [f64; 2])> = Vec::new();
        for component in components(&keys).into_iter().filter(|c| c.len() >= 12) {
            let set: HashSet<[i32; 2]> = component.iter().copied().collect();
            let mut tops: Vec<i32> = component.iter().map(|k| mesa[k]).collect();
            tops.sort_unstable();
            let top = tops[tops.len() / 2];
            let flat =
                tops.iter().filter(|&&t| (t - top).abs() <= 1).count() as f64 / tops.len() as f64;
            let (mut ring, mut walls, mut edges) = (Vec::new(), 0, 0);
            for &[x, z] in &component {
                for [dx, dz] in N4 {
                    let n = [x + dx, z + dz];
                    if let Some(&h) = heights.get(&n).filter(|_| !set.contains(&n)) {
                        edges += 1;
                        walls += usize::from(mesa[&[x, z]] - h >= 9);
                    }
                }
                for dx in (-6..=6).step_by(2) {
                    for dz in (-6..=6).step_by(2) {
                        let n = [x + dx, z + dz];
                        if let Some(&h) = heights.get(&n).filter(|_| !set.contains(&n)) {
                            ring.push(h);
                        }
                    }
                }
            }
            ring.sort_unstable();
            let (centre, elongation, _) = shape(&component);
            let mesa = Mesa {
                size: component.len(),
                top,
                flat,
                over: (!ring.is_empty()).then(|| top - ring[ring.len() / 2]),
                wall: walls as f64 / edges.max(1) as f64,
                elongation,
                nn: None,
            };
            found.push((mesa, centre));
        }
        for at in 0..found.len() {
            let c = found[at].1;
            let nn = (found.iter().enumerate())
                .filter(|&(other, _)| other != at)
                .map(|(_, (_, o))| ((o[0] - c[0]).powi(2) + (o[1] - c[1]).powi(2)).sqrt())
                .fold(None, |best: Option<f64>, d| {
                    Some(best.map_or(d, |b| b.min(d)))
                });
            found[at].0.nn = nn;
        }
        self.mesas.extend(found.into_iter().map(|(mesa, _)| mesa));
    }

    fn chambers(&mut self, caves: &HashMap<[i32; 2], [i32; 2]>, heights: &HashMap<[i32; 2], i32>) {
        // The distance into the chamber: 1 at a column beside open ground.
        let mut depth: HashMap<[i32; 2], u32> = HashMap::new();
        let mut queue = VecDeque::new();
        let mut keys: Vec<[i32; 2]> = caves.keys().copied().collect();
        keys.sort_unstable();
        for &[x, z] in &keys {
            let open = N4.iter().any(|[dx, dz]| {
                let n = [x + dx, z + dz];
                heights.contains_key(&n) && !caves.contains_key(&n)
            });
            if open {
                depth.insert([x, z], 1);
                queue.push_back([x, z]);
            }
        }
        while let Some(at) = queue.pop_front() {
            let next_depth = depth[&at] + 1;
            for [dx, dz] in N4 {
                let n = [at[0] + dx, at[1] + dz];
                if caves.contains_key(&n) && !depth.contains_key(&n) {
                    depth.insert(n, next_depth);
                    queue.push_back(n);
                }
            }
        }
        let set: HashSet<[i32; 2]> = caves.keys().copied().collect();
        for component in components(&set).into_iter().filter(|c| c.len() >= 20) {
            self.chambers += 1;
            for k in component
                .iter()
                .filter(|k| depth.get(*k).is_none_or(|&d| d >= 6))
            {
                self.floors.push(caves[k][0]);
                self.ceilings.push(caves[k][1]);
            }
        }
    }

    fn hills(&mut self, heights: &HashMap<[i32; 2], i32>) {
        let high: HashSet<[i32; 2]> = (heights.iter())
            .filter(|&(_, &h)| h >= 104)
            .map(|(&k, _)| k)
            .collect();
        for component in components(&high).into_iter().filter(|c| c.len() >= 30) {
            let mut gradients: Vec<f64> = (component.iter())
                .filter_map(|&[x, z]| {
                    let h = |dx: i32, dz: i32| heights.get(&[x + dx, z + dz]).copied();
                    let (a, b, c, d) = (h(2, 0)?, h(-2, 0)?, h(0, 2)?, h(0, -2)?);
                    Some((f64::from(a - b) / 4.0).hypot(f64::from(c - d) / 4.0))
                })
                .collect();
            gradients.sort_by(f64::total_cmp);
            let (_, elongation, _) = shape(&component);
            self.hills.push(Hill {
                size: component.len(),
                peak: component.iter().map(|k| heights[k]).max().unwrap_or(0),
                gradient: gradients.get(gradients.len() / 2).copied().unwrap_or(0.0),
                elongation,
            });
        }
    }

    fn bowls(&mut self, heights: &HashMap<[i32; 2], i32>) {
        let mut points = HashSet::new();
        for (&[x, z], &h) in heights {
            if x.rem_euclid(2) != 0 || z.rem_euclid(2) != 0 {
                continue;
            }
            let mut ring: Vec<i32> = (RING.iter())
                .filter_map(|[dx, dz]| heights.get(&[x + dx, z + dz]).copied())
                .collect();
            if ring.len() >= 14 {
                ring.sort_unstable();
                if ring[1] - h >= 4 {
                    points.insert([x, z]);
                }
            }
        }
        // Groups of points two blocks apart.
        let mut sorted: Vec<[i32; 2]> = points.iter().copied().collect();
        sorted.sort_unstable();
        let mut seen = HashSet::new();
        for start in sorted {
            if !seen.insert(start) {
                continue;
            }
            self.bowls += 1;
            let mut queue = VecDeque::from([start]);
            while let Some(at) = queue.pop_front() {
                for [dx, dz] in N4 {
                    let n = [at[0] + 2 * dx, at[1] + 2 * dz];
                    if points.contains(&n) && seen.insert(n) {
                        queue.push_back(n);
                    }
                }
            }
        }
    }

    fn metrics(mut self) -> Metrics {
        let mut m = Metrics::default();
        let per100k = 1e5 / self.natural.max(1) as f64;
        m.set(
            "plain_q",
            quantiles(&mut self.plain, &[0.1, 0.25, 0.5, 0.75, 0.9, 0.99]),
        );
        let pairs: usize = self.steps.iter().sum();
        m.set("steps_pct", self.steps.map(|n| pct(n, pairs)).to_vec());
        let dh = |k: usize| self.dh[k].map(|(sum, n)| sum / n.max(1) as f64).to_vec();
        m.set("dh_all", dh(0));
        m.set("dh_plain", dh(1));
        m.set("grass_top_pct", [pct(self.grass_tops, self.natural)]);
        m.set("rock_top_pct", [pct(self.rock_tops, self.natural)]);
        m.set("low_rock_top_pct", [pct(self.low_rock, self.natural)]);
        m.set("buried_rock_pct", [pct(self.buried_rock, self.natural)]);
        m.set(
            "plain_60_100_pct",
            [kept(self.plain_60_100, self.plain.len())],
        );
        m.set("mesa_rule_pct", [kept(self.mesa_rule, self.mesa_cols)]);
        m.set("mesa_per100k", [self.mesas.len() as f64 * per100k]);
        let covered: usize = self.mesas.iter().map(|mesa| mesa.size).sum();
        m.set("mesa_cover_pct", [pct(covered, self.natural)]);
        if !self.mesas.is_empty() {
            let of = |f: fn(&Mesa) -> f64| self.mesas.iter().map(f).collect::<Vec<f64>>();
            m.set(
                "mesa_size_q",
                quantiles(&mut of(|a| a.size as f64), &[0.1, 0.5, 0.9]),
            );
            m.set(
                "mesa_top_q",
                quantiles(&mut of(|a| f64::from(a.top)), &[0.1, 0.5, 0.9]),
            );
            m.set(
                "mesa_flat_top_median",
                quantiles(&mut of(|a| a.flat), &[0.5]),
            );
            m.set(
                "mesa_wall_ge9_median",
                quantiles(&mut of(|a| a.wall), &[0.5]),
            );
            m.set(
                "mesa_elong_median",
                quantiles(&mut of(|a| a.elongation), &[0.5]),
            );
            let mut over: Vec<i32> = self.mesas.iter().filter_map(|a| a.over).collect();
            m.set("mesa_over_ground_median", quantiles(&mut over, &[0.5]));
            let mut nn: Vec<f64> = self.mesas.iter().filter_map(|a| a.nn).collect();
            m.set("mesa_nn_q", quantiles(&mut nn, &[0.1, 0.5, 0.9]));
        }
        m.set("cave_cols_pct", [pct(self.caves, self.natural)]);
        m.set("chambers_per100k", [self.chambers as f64 * per100k]);
        m.set(
            "chamber_floor_q",
            quantiles(&mut self.floors, &[0.1, 0.5, 0.9]),
        );
        m.set(
            "chamber_ceil_q",
            quantiles(&mut self.ceilings, &[0.1, 0.5, 0.9]),
        );
        m.set(
            "gaps_in_layer_pct",
            [kept(self.gaps_in_layer as usize, self.gaps as usize)],
        );
        m.set("hills104_per100k", [self.hills.len() as f64 * per100k]);
        let hilly: usize = self.hills.iter().map(|hill| hill.size).sum();
        m.set("hills104_cover_pct", [pct(hilly, self.natural)]);
        if !self.hills.is_empty() {
            let mut peaks: Vec<i32> = self.hills.iter().map(|hill| hill.peak).collect();
            m.set("hills104_peak_q", quantiles(&mut peaks, &[0.5, 0.9, 1.0]));
            let mut gradients: Vec<f64> = self.hills.iter().map(|hill| hill.gradient).collect();
            m.set("hills104_grad_median", quantiles(&mut gradients, &[0.5]));
            let mut long: Vec<f64> = self.hills.iter().map(|hill| hill.elongation).collect();
            m.set("hills104_elong_median", quantiles(&mut long, &[0.5]));
        }
        m.set("bowls_per100k", [self.bowls as f64 * per100k]);
        if !self.dirt.is_empty() {
            let n = self.dirt.len() as f64;
            let mean = self.dirt.iter().map(|&d| f64::from(d)).sum::<f64>() / n;
            let var = (self.dirt.iter())
                .map(|&d| (f64::from(d) - mean).powi(2))
                .sum::<f64>()
                / n;
            m.set("dirt_mean_sd", [mean, var.sqrt()]);
        }
        m.set(
            "soil_tree_on_stone_pct",
            [kept(self.tree[1], self.tree[0] + self.tree[1])],
        );
        m.set("seam_cols_pct", [pct(self.seams.len(), self.natural)]);
        m.set("seam_thickness_median", quantiles(&mut self.seams, &[0.5]));
        m
    }
}

/// The frontier's [`Extra`]: the checker's measures.
struct Frontier;

impl Extra for Frontier {
    fn metrics(&self, sample: &Sample, _: &PathRows) -> Metrics {
        let mut tally = Tally::default();
        for world in &sample.worlds {
            let mut cols = HashMap::new();
            for column in &world.columns {
                for i in (0..BLOCK_COLUMNS).filter(|&i| column.own[i]) {
                    let [x, z] = column.at(i);
                    if let Some(col) = Col::of(column.runs(i), x, z) {
                        cols.insert([x, z], col);
                    }
                }
            }
            tally.world(&cols);
        }
        tally.metrics()
    }
}

#[test]
fn the_desert_frontier_matches_the_capture() {
    harness::check("frontier", &Frontier);
}

/// How far from a structure no mesa stands, in blocks (ours, design wg2 3.9).
const KEEP_OUT: i32 = 8;

/// No mesa stands within [`KEEP_OUT`] of a dungeon: the floors there ease from the plain under
/// it, not from the mesa's top (OBSERVED: no mesa on a structure).
#[test]
fn no_mesa_stands_by_a_dungeon() {
    let mut by = 0;
    for (tier, seed) in [(3, 7), (4, 11), (7, 5), (3, 23)] {
        let g = ground(tier, seed).with_dungeons(made_up_kits());
        for (_, dungeon) in g.mapped_dungeons() {
            let ([x0, z0], [x1, z1]) = dungeon.extent();
            for x in x0 - 12..=x1 + 12 {
                for z in z0 - 12..=z1 + 12 {
                    let natural = g.natural_at(x, z);
                    let path = natural.zone.map(|zone| g.recipe().zones[zone].biome_path());
                    let mesa = MesaPlain::plain_under(&natural);
                    let (Some("biome/frontier01"), Some(plain)) = (path.as_deref(), mesa) else {
                        continue;
                    };
                    if !g.meets_footprint([x, z], [x, z], KEEP_OUT) {
                        continue;
                    }
                    by += 1;
                    // The floors ease from the plain, not from the mesa's top: the column stands
                    // no higher than the plain or a floor near it, and no rock tops it.
                    let floors = g.dungeons_covering(x, z, FLOOR_RAMP_MOST);
                    let floor = floors.iter().map(|dungeon| dungeon.floor()).max();
                    let height = g.height(x, z);
                    let most = floor.map_or(plain, |floor| floor.max(plain));
                    assert!(height <= most, "({x}, {z}) at {height} over {most}");
                    let top = g.cell(x, height, z);
                    assert_ne!(top.kind, ROCK.kind, "({x}, {z}) rock at {height}");
                }
            }
        }
    }
    assert!(by >= 10, "{by} mesa columns by a dungeon");
}
