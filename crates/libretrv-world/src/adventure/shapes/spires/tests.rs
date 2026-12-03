//! The spires' own tests (design wg2 sections 6.3 and 9): the capture's measures its fixture keeps
//! (tests/fixtures/biome_acceptance/spires.yaml; the survey's checkers, notes/wg2/spires-tools
//! summary.py, peaks.py, caps.py and grad.py, in Rust), and no water by another path's ground.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::adventure::shapes::harness::fixture::PathRows;
use crate::adventure::shapes::harness::metrics::Metrics;
use crate::adventure::shapes::harness::sample::{BLOCK_COLUMNS, Run, Sample};
use crate::adventure::shapes::harness::{self, Extra};
use crate::adventure::tests::ground;
use crate::block_kinds::liquid;
use crate::zones::Hex;

/// The kinds the checkers count as ground: dirt, grass, stone, bedrock and the dungeons' hard dirt
/// and stone (no plant).
const TERRAIN: [u16; 7] = [1, 2, 3, 15, 35, 50, 51];

const N4: [[i32; 2]; 4] = [[1, 0], [-1, 0], [0, 1], [0, -1]];
const N8: [[i32; 2]; 8] = [
    [1, 0],
    [-1, 0],
    [0, 1],
    [0, -1],
    [1, 1],
    [1, -1],
    [-1, 1],
    [-1, -1],
];

/// The upland: over this a column is the high ground's (survey 6).
const UPLAND: i32 = 70;

/// Peaks and caps stand at or over this (spires02's checkers' floor), the gradient is read from
/// [`GRADIENT_FLOOR`].
const PEAK_FLOOR: i32 = 80;
const GRADIENT_FLOOR: i32 = 85;

/// A peak is the highest of the disc of this radius around it, read every 2 blocks.
const PEAK_RADIUS: i32 = 8;

/// The floor of a path: spires01's plain and the family's own recipes' at the sea's level,
/// spires02's basins one higher (survey 5.1).
fn floor_of(path: &str) -> i32 {
    if path == "spires02" { 61 } else { 60 }
}

/// A block column as the checkers read it: the ground's top and the water's over it.
#[derive(Debug, Clone, Copy)]
struct Col {
    top: i32,
    water: Option<i32>,
    /// The top cell's kind and value.
    top_cell: (u16, u32),
}

impl Col {
    fn of(runs: &[Run]) -> Option<Self> {
        let last = (runs.iter()).rfind(|run| TERRAIN.contains(&run.cell.kind))?;
        let top = i32::from(last.high);
        let water = (runs.iter())
            .filter(|run| liquid(run.cell.kind) && i32::from(run.low) > top)
            .map(|run| i32::from(run.high))
            .max();
        Some(Self {
            top,
            water,
            top_cell: (last.cell.kind, last.value()),
        })
    }

    fn depth(&self) -> Option<i32> {
        self.water.map(|water| water - self.top)
    }
}

/// The values at `qs` of sorted `values`, as the checkers take them (the nearest rank).
fn quantiles(values: &mut [f64], qs: &[f64]) -> Vec<f64> {
    values.sort_by(f64::total_cmp);
    if values.is_empty() {
        return Vec::new();
    }
    // Within the list: the conversion is exact.
    let last = (values.len() - 1) as f64;
    (qs.iter())
        .map(|&q| values[((q * last + 0.5) as usize).min(values.len() - 1)])
        .collect()
}

fn pct(n: usize, of: usize) -> f64 {
    100.0 * n as f64 / of.max(1) as f64
}

/// The share of columns that keep a rule, of `of` that it applies to: 100 where it applies to
/// none.
fn kept(n: usize, of: usize) -> f64 {
    if of == 0 { 100.0 } else { pct(n, of) }
}

/// Breadth-first distances inside `set` from its columns beside a dry one of `cols` (1 there).
fn inner(set: &HashSet<[i32; 2]>, cols: &HashMap<[i32; 2], Col>) -> HashMap<[i32; 2], u32> {
    let mut sorted: Vec<[i32; 2]> = set.iter().copied().collect();
    sorted.sort_unstable();
    let (mut dist, mut queue) = (HashMap::new(), VecDeque::new());
    for [x, z] in sorted {
        let shore = N4
            .iter()
            .any(|[dx, dz]| (cols.get(&[x + dx, z + dz])).is_some_and(|col| col.water.is_none()));
        if shore {
            dist.insert([x, z], 1);
            queue.push_back([x, z]);
        }
    }
    while let Some(at) = queue.pop_front() {
        let next = dist[&at] + 1;
        for [dx, dz] in N4 {
            let n = [at[0] + dx, at[1] + dz];
            if set.contains(&n) && !dist.contains_key(&n) {
                dist.insert(n, next);
                queue.push_back(n);
            }
        }
    }
    dist
}

/// The columns of `dist` no neighbour of lies deeper in: a water's middle line.
fn ridge(dist: &HashMap<[i32; 2], u32>) -> usize {
    (dist.iter())
        .filter(|&(&[x, z], &d)| {
            (N8.iter()).all(|[dx, dz]| dist.get(&[x + dx, z + dz]).is_none_or(|&o| o <= d))
        })
        .count()
}

#[derive(Default)]
struct Tally {
    floor: i32,
    columns: usize,
    /// Dry columns by height.
    dry: HashMap<i32, usize>,
    plain: usize,
    upland: Vec<f64>,
    wet: usize,
    water_at_floor: usize,
    wet_dirt: usize,
    stone_tops: usize,
    /// Indicator correlation sums at lags 32 and 64 (pairs, products).
    corr: [(f64, f64); 2],
    corr_columns: f64,
    /// Columns in the ramp's and the wall's height bands, and their contours' edges.
    bands: [(usize, usize); 2],
    /// Water columns 6 and 7 or more deep.
    deep: [usize; 2],
    by_inner: [Vec<f64>; 4],
    reached: usize,
    ridges: usize,
    shallow: usize,
    shallow_ridges: usize,
    banks: usize,
    banks_at_floor: usize,
    peaks: usize,
    peak_heights: Vec<f64>,
    peak_spacing: Vec<f64>,
    peak_area: usize,
    caps: usize,
    gradients: [usize; 3],
}

impl Tally {
    fn world(&mut self, cols: &HashMap<[i32; 2], Col>) {
        let floor = self.floor;
        let height = |at: [i32; 2]| cols.get(&at).map(|col| col.top);
        let mut wet: HashMap<[i32; 2], i32> = HashMap::new();
        for (&at, col) in cols {
            self.columns += 1;
            let h = col.top;
            self.plain += usize::from(h <= floor);
            if h > UPLAND {
                self.upland.push(f64::from(h));
            }
            if col.top_cell.0 == 3 {
                self.stone_tops += 1;
            }
            if let Some(depth) = col.depth() {
                wet.insert(at, depth);
                self.wet += 1;
                self.water_at_floor += usize::from(col.water == Some(floor));
                self.wet_dirt += usize::from(col.top_cell.0 == 1);
                if depth >= 6 {
                    self.deep[usize::from(depth >= 7)] += 1;
                }
                continue;
            }
            *self.dry.entry(h).or_default() += 1;
        }
        self.correlations(cols, floor);
        for (k, (low, high)) in [(floor, floor + 4), (67, 79)].into_iter().enumerate() {
            let band = cols
                .values()
                .filter(|col| (low + 1..=high).contains(&col.top));
            self.bands[k].0 += band.count();
            for (&[x, z], col) in cols {
                for n in [[x + 1, z], [x, z + 1]] {
                    let Some(o) = height(n) else {
                        continue;
                    };
                    self.bands[k].1 += usize::from((col.top <= low) != (o <= low));
                }
            }
        }
        self.water(cols, &wet, floor);
        self.peaks(cols);
        self.caps(cols);
        for (&[x, z], col) in cols {
            if col.top < GRADIENT_FLOOR {
                continue;
            }
            let h = |dx: i32, dz: i32| height([x + dx, z + dz]);
            let (Some(a), Some(b), Some(c), Some(d)) = (h(2, 0), h(-2, 0), h(0, 2), h(0, -2))
            else {
                continue;
            };
            let g = (f64::from(a - b) / 4.0).hypot(f64::from(c - d) / 4.0);
            self.gradients[0] += 1;
            self.gradients[1] += usize::from((0.25..1.0).contains(&g));
            self.gradients[2] += usize::from(g >= 1.5);
        }
    }

    /// The plain's indicator correlation at lags 32 and 64, read from every 7th column.
    fn correlations(&mut self, cols: &HashMap<[i32; 2], Col>, floor: i32) {
        let on = |col: &Col| f64::from(u8::from(col.top <= floor));
        let mut picks: Vec<([i32; 2], &Col)> = cols.iter().map(|(&at, col)| (at, col)).collect();
        picks.sort_unstable_by_key(|&(at, _)| at);
        let picks: Vec<_> = picks.into_iter().step_by(7).collect();
        let p = picks.iter().map(|&(_, col)| on(col)).sum::<f64>() / picks.len().max(1) as f64;
        if p <= 0.0 || p >= 1.0 {
            return;
        }
        for (k, lag) in [32, 64].into_iter().enumerate() {
            let (mut sum, mut pairs) = (0.0, 0.0);
            for &([x, z], col) in &picks {
                for n in [[x + lag, z], [x, z + lag]] {
                    if let Some(o) = cols.get(&n) {
                        sum += (on(col) - p) * (on(o) - p);
                        pairs += 1.0;
                    }
                }
            }
            let corr = if pairs > 0.0 {
                sum / pairs / (p * (1.0 - p))
            } else {
                0.0
            };
            self.corr[k].0 += corr * cols.len() as f64;
        }
        self.corr_columns += cols.len() as f64;
    }

    /// The water's depths by distance from its shore, its width, its shallow channels and banks.
    fn water(&mut self, cols: &HashMap<[i32; 2], Col>, wet: &HashMap<[i32; 2], i32>, floor: i32) {
        let set: HashSet<[i32; 2]> = wet.keys().copied().collect();
        let dist = inner(&set, cols);
        self.reached += dist.len();
        self.ridges += ridge(&dist);
        for (at, &d) in &dist {
            if let Some(k) = [1, 3, 6, 10].iter().position(|&want| want == d.min(10)) {
                self.by_inner[k].push(f64::from(wet[at]));
            }
        }
        let depth = |x: i32, z: i32| wet.get(&[x, z]).copied().unwrap_or(0);
        let shallow: HashSet<[i32; 2]> = (wet.keys().copied())
            .filter(|&[x, z]| (-4..=4).all(|dx| (-4..=4).all(|dz| depth(x + dx, z + dz) <= 2)))
            .collect();
        self.shallow += shallow.len();
        self.shallow_ridges += ridge(&inner(&shallow, cols));
        for &[x, z] in wet.keys() {
            for [dx, dz] in N4 {
                let Some(col) = cols.get(&[x + dx, z + dz]) else {
                    continue;
                };
                if col.water.is_none() {
                    self.banks += 1;
                    self.banks_at_floor += usize::from(col.top == floor);
                }
            }
        }
    }

    /// Local maxima of the disc of [`PEAK_RADIUS`], those closer than it merged into the highest,
    /// and their nearest neighbour.
    fn peaks(&mut self, cols: &HashMap<[i32; 2], Col>) {
        let r = PEAK_RADIUS;
        let mut found: Vec<([i32; 2], i32)> = Vec::new();
        for (&[x, z], col) in cols {
            let h = col.top;
            if h < PEAK_FLOOR {
                continue;
            }
            self.peak_area += 1;
            let highest = (-r..=r).step_by(2).all(|dx| {
                (-r..=r).step_by(2).all(|dz| {
                    if dx * dx + dz * dz > r * r {
                        return true;
                    }
                    cols.get(&[x + dx, z + dz])
                        .is_some_and(|o| o.top < h || (o.top == h && [dx, dz] >= [0, 0]))
                })
            });
            if highest {
                found.push(([x, z], h));
            }
        }
        found.sort_unstable_by_key(|&(at, h)| (-h, at));
        let mut kept: Vec<[i32; 2]> = Vec::new();
        for (at, h) in found {
            let far = |k: &[i32; 2]| (at[0] - k[0]).pow(2) + (at[1] - k[1]).pow(2) > r * r;
            if kept.iter().all(far) {
                kept.push(at);
                self.peak_heights.push(f64::from(h));
            }
        }
        self.peaks += kept.len();
        for (n, a) in kept.iter().enumerate() {
            let nearest = (kept.iter().enumerate())
                .filter(|&(m, _)| m != n)
                .map(|(_, b)| f64::from(a[0] - b[0]).hypot(f64::from(a[1] - b[1])))
                .min_by(f64::total_cmp);
            self.peak_spacing.extend(nearest);
        }
    }

    /// Flat caps: regions of one height at or over [`PEAK_FLOOR`] of 12 columns or more, nothing
    /// higher beside them, 3 or more lower on at least 40 % of their edges.
    fn caps(&mut self, cols: &HashMap<[i32; 2], Col>) {
        let mut seen = HashSet::new();
        let mut keys: Vec<[i32; 2]> = cols.keys().copied().collect();
        keys.sort_unstable();
        for start in keys {
            let h = cols[&start].top;
            if h < PEAK_FLOOR || !seen.insert(start) {
                continue;
            }
            let (mut region, mut queue) = (Vec::new(), VecDeque::from([start]));
            while let Some(at) = queue.pop_front() {
                region.push(at);
                for [dx, dz] in N4 {
                    let n = [at[0] + dx, at[1] + dz];
                    if cols.get(&n).is_some_and(|o| o.top == h) && seen.insert(n) {
                        queue.push_back(n);
                    }
                }
            }
            if region.len() < 12 {
                continue;
            }
            let set: HashSet<[i32; 2]> = region.iter().copied().collect();
            let (mut edges, mut drops, mut ups) = (0, 0, 0);
            for &[x, z] in &region {
                for [dx, dz] in N4 {
                    let n = [x + dx, z + dz];
                    let Some(o) = cols.get(&n).filter(|_| !set.contains(&n)) else {
                        continue;
                    };
                    edges += 1;
                    drops += usize::from(o.top <= h - 3);
                    ups += usize::from(o.top > h);
                }
            }
            if edges > 0 && drops * 10 >= edges * 4 && ups == 0 {
                self.caps += 1;
            }
        }
    }

    fn metrics(mut self) -> Metrics {
        let mut m = Metrics::default();
        // The checker's levels: the floor, 1 to 4 over it, 65-67, 68-79, 80 and over (spires02's
        // second and third share 65).
        let f = self.floor;
        let dry: usize = self.dry.values().sum();
        let share = |low: i32, high: i32| {
            let n = (self.dry.iter()).filter(|&(h, _)| (low..=high).contains(h));
            pct(n.map(|(_, &n)| n).sum(), dry)
        };
        let levels = [(f, f), (f + 1, f + 4), (65, 67), (68, 79), (80, i32::MAX)];
        m.set(
            "dry_levels_pct",
            levels.map(|(low, high)| share(low, high)).to_vec(),
        );
        m.set("dry_under_floor_pct", [share(i32::MIN, f - 1)]);
        m.set(
            "levels_pct",
            [
                pct(self.plain, self.columns),
                pct(self.upland.len(), self.columns),
                pct(self.wet, self.columns),
                pct(self.wet, self.plain),
            ],
        );
        if self.corr_columns > 0.0 {
            m.set(
                "plain_corr",
                self.corr.map(|(sum, _)| sum / self.corr_columns).to_vec(),
            );
        }
        let width = |(n, edges): (usize, usize)| n as f64 / edges.max(1) as f64;
        m.set("ramp_wall_width", self.bands.map(width).to_vec());
        m.set(
            "upland_q",
            quantiles(&mut self.upland, &[0.1, 0.5, 0.9, 0.99]),
        );
        m.set("stone_top_pct", [pct(self.stone_tops, self.columns)]);
        m.set("water_at_floor_pct", [kept(self.water_at_floor, self.wet)]);
        m.set("water_on_dirt_pct", [kept(self.wet_dirt, self.wet)]);
        if self.wet > 0 {
            m.set("deep_pct", self.deep.map(|n| pct(n, self.wet)).to_vec());
            let medians = (self.by_inner.iter_mut())
                .map(|depths| quantiles(depths, &[0.5]).first().copied().unwrap_or(0.0))
                .collect::<Vec<f64>>();
            m.set("depth_by_inner", medians);
            m.set("water_width", [width((self.reached, self.ridges))]);
            m.set(
                "channels",
                [
                    pct(self.shallow, self.plain),
                    width((self.shallow, self.shallow_ridges)),
                ],
            );
            m.set("banks_at_floor_pct", [pct(self.banks_at_floor, self.banks)]);
        }
        if self.peak_area > 0 {
            m.set(
                "peaks",
                [
                    1e4 * self.peaks as f64 / self.peak_area as f64,
                    quantiles(&mut self.peak_spacing, &[0.5])
                        .first()
                        .copied()
                        .unwrap_or(0.0),
                ],
            );
            m.set("peak_q", quantiles(&mut self.peak_heights, &[0.5, 0.9]));
        }
        m.set(
            "caps_per100k",
            [1e5 * self.caps as f64 / self.columns.max(1) as f64],
        );
        let [all, gentle, steep] = self.gradients;
        if all > 0 {
            m.set("upland_gradient_pct", [pct(gentle, all), pct(steep, all)]);
        }
        m
    }
}

/// The spires' [`Extra`]: the checkers' measures.
struct Spires;

impl Extra for Spires {
    fn metrics(&self, sample: &Sample, _: &PathRows) -> Metrics {
        let floor = floor_of(&sample.path);
        let mut tally = Tally {
            floor,
            ..Tally::default()
        };
        for world in &sample.worlds {
            let mut cols = HashMap::new();
            for column in &world.columns {
                for i in (0..BLOCK_COLUMNS).filter(|&i| column.own[i]) {
                    if let Some(col) = Col::of(column.runs(i)) {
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
fn the_forbidden_spires_match_the_capture() {
    harness::check("spires", &Spires);
}

/// How near another path's ground no water lies, in blocks: the shape's fade starts 8 out along
/// the warped outline, which this reads in straight lines (ours, with slack for the outline).
const DRY_BY_OTHERS: i32 = 5;

/// The water keeps off other paths' ground: no water column has another path's within
/// [`DRY_BY_OTHERS`] (OBSERVED: none in the last 16 blocks before a border, survey 5.2), though
/// the plain at the water's level runs up to it, so no river runs into a neighbour's hill.
#[test]
fn the_water_keeps_off_other_paths_ground() {
    let g = ground(7, 11);
    let (layout, zones) = (g.layout(), &g.recipe().zones);
    let row = |x: i32, z: i32| g.zone_at(x, z).map(|zone| zones[zone].row_name());
    let by_others = |x: i32, z: i32| {
        let r = DRY_BY_OTHERS;
        (-r..=r).any(|dx| {
            (-r..=r).any(|dz| dx * dx + dz * dz <= r * r && row(x + dx, z + dz) != row(x, z))
        })
    };
    let spires = |hex: Hex| {
        layout
            .zone_of(hex)
            .is_some_and(|z| zones[z].row_name() == "spires")
    };
    // The middle of each border between a spires hex and another path's, the first 60.
    let hexes = (1..30).flat_map(|ring| Hex::ORIGIN.ring(ring));
    let borders = (hexes.filter(|&hex| spires(hex))).flat_map(|hex| {
        (Hex::ORIGIN.ring(1).into_iter())
            .map(move |step| (hex, Hex::new(hex.q + step.q, hex.r + step.r)))
            .filter(|&(_, other)| !spires(other) && layout.zone_of(other).is_some())
    });
    let (mut plain, mut water) = (0, 0);
    for (hex, other) in borders.take(60) {
        let ([ax, az], [bx, bz]) = (layout.site(hex), layout.site(other));
        // Within the map: the conversions are exact.
        let [mx, mz] = [((ax + bx) / 2.0) as i32, ((az + bz) / 2.0) as i32];
        for x in mx - 16..=mx + 16 {
            for z in mz - 16..=mz + 16 {
                if row(x, z) != Some("spires") {
                    continue;
                }
                let natural = g.natural_at(x, z);
                let wet = natural.wet.liquid.is_some();
                if (natural.height == 60 || wet) && by_others(x, z) {
                    plain += usize::from(!wet);
                    water += usize::from(wet);
                }
            }
        }
    }
    assert!(plain >= 50, "{plain} plain columns by another path");
    assert_eq!(water, 0, "water columns by another path");
}
