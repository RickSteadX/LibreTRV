//! The Cursed Vale's own tests (design wg2 sections 6.3 and 9): the capture's rules and
//! distributions its fixture keeps (tests/fixtures/biome_acceptance/undead.yaml), and arrivals
//! over solid ground.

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

/// The least gap a cave holds, in cells (survey-undead 1.3).
const CAVE: i32 = 4;

/// The lags of the roughness rows, in blocks.
const LAGS: [i32; 3] = [16, 64, 128];

/// A pit's ring: 24 points 12 blocks out (survey-undead 1.4's "12-block ring").
fn ring() -> Vec<[i32; 2]> {
    // The points of a 24-gon of radius 12, rounded: (12 cos, 12 sin) at every 15 degrees.
    const R: [[i32; 2]; 7] = [[12, 0], [12, 3], [10, 6], [8, 8], [6, 10], [3, 12], [0, 12]];
    let mut points = Vec::new();
    for [a, b] in R {
        for [sa, sb] in [[1, 1], [-1, 1], [-1, -1], [1, -1]] {
            points.push([a * sa, b * sb]);
        }
    }
    points.sort_unstable();
    points.dedup();
    points
}

/// The wedge's border bins, in blocks from another zone's warped outline: near and far.
const TRENCH_BINS: [[f64; 2]; 2] = [[0.0, 8.0], [32.0, f64::INFINITY]];

/// A block column as the checks read it, from its runs as the toolkit keeps them.
#[derive(Debug, Clone, Copy)]
struct Col {
    top: i32,
    /// The gap under the top run: its lowest and highest air `y`.
    gap: Option<[i32; 2]>,
    gaps: u32,
    /// The lowest air `y` of any gap.
    lowest: Option<i32>,
    liquid: bool,
    /// The cell under the soil (grass and dirt) where it is ground.
    under: Option<(u16, u32)>,
    /// The distance to another zone's warped outline.
    border: f64,
    /// Whether a tree's cell (kind 21) stands over its top.
    canopy: bool,
    /// The tree's cells that rise right from its top.
    trunk: i32,
}

/// The trees' kind (accept.py's `TREE`).
const TREE: u16 = 21;

impl Col {
    fn of(runs: &[Run], border: f64) -> Option<Self> {
        let ground: Vec<&Run> = (runs.iter())
            .filter(|run| block_kinds::collides(run.cell.kind) && !DROP.contains(&run.cell.kind))
            .collect();
        let top = i32::from(ground.last()?.high);
        let liquid = (runs.iter())
            .any(|run| block_kinds::liquid(run.cell.kind) && i32::from(run.high) > top);
        let mut merged: Vec<[i32; 2]> = Vec::new();
        for run in &ground {
            let (low, high) = (i32::from(run.low), i32::from(run.high));
            match merged.last_mut() {
                Some(last) if last[1] + 1 == low => last[1] = high,
                _ => merged.push([low, high]),
            }
        }
        let gaps = merged.windows(2).map(|p| [p[0][1] + 1, p[1][0] - 1]);
        let lowest = gaps.clone().map(|[low, _]| low).min();
        let gap = gaps.clone().next_back();
        // Down from the top through the soil to the first other cell.
        let (mut under, mut at) = (None, top);
        for run in ground.iter().rev() {
            if i32::from(run.high) != at {
                break;
            }
            if ![1, 2].contains(&run.cell.kind) {
                under = Some((run.cell.kind, run.value()));
                break;
            }
            at = i32::from(run.low) - 1;
        }
        let trees = runs.iter().filter(|run| run.cell.kind == TREE);
        let trunk = (trees.clone())
            .filter(|run| i32::from(run.low) == top + 1)
            .map(|run| i32::from(run.high) - i32::from(run.low) + 1)
            .sum();
        Some(Self {
            top,
            gap,
            gaps: u32::try_from(merged.len() - 1).unwrap_or(u32::MAX),
            lowest,
            liquid,
            under: under.filter(|_| !liquid),
            border,
            canopy: trees.clone().any(|run| i32::from(run.low) > top),
            trunk,
        })
    }

    /// Its cave: floor (the ground's top under the gap), ceiling (the ground's lowest cell over
    /// it), where the gap is a cave's.
    fn cave(&self) -> Option<[i32; 2]> {
        let [low, high] = self.gap?;
        (high - low + 1 >= CAVE).then_some([low - 1, high + 1])
    }
}

/// The trunks of `cols` (accept.py's): 8-connected clusters of block columns whose tree rises
/// right from the ground, of 3 cells or more.
fn trunks(cols: &HashMap<[i32; 2], Col>) -> usize {
    let mut seen = std::collections::HashSet::new();
    let mut count = 0;
    for (&at, col) in cols {
        if col.trunk == 0 || !seen.insert(at) {
            continue;
        }
        let (mut stack, mut cells) = (vec![at], 0);
        while let Some([x, z]) = stack.pop() {
            cells += cols[&[x, z]].trunk;
            for dx in -1..=1 {
                for dz in -1..=1 {
                    let next = [x + dx, z + dz];
                    if cols.get(&next).is_some_and(|c| c.trunk > 0) && seen.insert(next) {
                        stack.push(next);
                    }
                }
            }
        }
        count += usize::from(cells >= 3);
    }
    count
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

/// The value at `q` of sorted `values`, the nearest rank (as the survey's scripts take it).
fn quantiles(mut values: Vec<i32>, qs: &[f64]) -> Vec<f64> {
    values.sort_unstable();
    if values.is_empty() {
        return Vec::new();
    }
    let last = (values.len() - 1) as f64;
    // Within the list: the conversions are exact.
    qs.iter()
        .map(|&q| f64::from(values[(q * last + 0.5) as usize]))
        .collect()
}

/// `n` of `of` in percent; `empty` where `of` is 0.
fn pct(n: usize, of: usize, empty: f64) -> f64 {
    if of == 0 {
        empty
    } else {
        100.0 * n as f64 / of as f64
    }
}

/// Local depressions (survey-undead 1.4): 8-connected regions of 20 or more columns standing 5
/// or more under the median of their ring; each one's depth under its ring and its bottom.
fn pits(cols: &HashMap<[i32; 2], Col>) -> Vec<(i32, i32)> {
    let ring = ring();
    let mut low: HashMap<[i32; 2], i32> = HashMap::new();
    for (&[x, z], col) in cols {
        let mut around: Vec<i32> = (ring.iter())
            .filter_map(|[dx, dz]| cols.get(&[x + dx, z + dz]).map(|c| c.top))
            .collect();
        if around.len() * 2 < ring.len() {
            continue;
        }
        around.sort_unstable();
        let median = around[around.len() / 2];
        if col.top <= median - 5 {
            low.insert([x, z], median - col.top);
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut found = Vec::new();
    for &start in low.keys() {
        if !seen.insert(start) {
            continue;
        }
        let (mut stack, mut region) = (vec![start], Vec::new());
        while let Some([x, z]) = stack.pop() {
            region.push([x, z]);
            for dx in -1..=1 {
                for dz in -1..=1 {
                    let n = [x + dx, z + dz];
                    if low.contains_key(&n) && seen.insert(n) {
                        stack.push(n);
                    }
                }
            }
        }
        if region.len() >= 20
            && let Some(bottom) = region.iter().min_by_key(|at| cols[*at].top)
        {
            found.push((low[bottom], cols[bottom].top));
        }
    }
    found
}

/// The Cursed Vale's Extra: the per-column rules and the survey's own measures.
struct Vale;

impl Extra for Vale {
    fn metrics(&self, sample: &Sample, rows: &PathRows) -> Metrics {
        let within = (rows.quick.get("interior_tops_55_122_pct"))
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
        let interior: Vec<&Col> = all().filter(|col| col.border >= within).collect();
        let caves: Vec<[i32; 2]> = all().filter_map(Col::cave).collect();

        let mut m = Metrics::default();
        // The trees (on a sample with its decorations).
        m.set(
            "tree_cover_pct",
            [pct(all().filter(|c| c.canopy).count(), n, 0.0)],
        );
        let trunks: usize = worlds.iter().map(trunks).sum();
        m.set("trunks_per_10k", [1e4 * trunks as f64 / n.max(1) as f64]);
        // The rules every column keeps.
        let kept = interior.iter().filter(|c| (55..=122).contains(&c.top));
        m.set(
            "interior_tops_55_122_pct",
            [pct(kept.count(), interior.len(), 100.0)],
        );
        let wet = interior.iter().filter(|c| c.liquid).count();
        m.set("liquid_interior_pct", [pct(wet, interior.len(), 0.0)]);
        let two = all().filter(|c| c.gaps >= 2).count();
        m.set("two_gaps_pct", [pct(two, n, 0.0)]);
        let deep = all().filter(|c| c.lowest.is_some_and(|y| y < 55)).count();
        m.set("gaps_under_55_pct", [pct(deep, n, 0.0)]);

        // The surface.
        let high = |y: i32| pct(all().filter(|c| c.top >= y).count(), n, 0.0);
        m.set("surface_ge120_pct", [high(120)]);
        m.set("share_ge102_pct", [high(102)]);
        m.set("share_ge108_pct", [high(108)]);
        let (mut flat, mut dh, mut grads) = (0, [(0i64, 0i64); 3], Vec::new());
        let (mut pairs, mut steps, mut near) = (0, 0, 0);
        let (mut tiles, mut found) = (Vec::new(), Vec::new());
        let mut trench = [(0, 0); 2];
        for cols in &worlds {
            let top = |x: i32, z: i32| cols.get(&[x, z]).map(|c| c.top);
            let caved = |x: i32, z: i32| cols.get(&[x, z]).is_some_and(|c| c.cave().is_some());
            let mut tile: HashMap<[i32; 2], (usize, usize)> = HashMap::new();
            for (&[x, z], col) in cols {
                let t = col.top;
                let window = (0..5).all(|dx| (0..5).all(|dz| top(x + dx, z + dz) == Some(t)));
                flat += usize::from(window);
                for (k, lag) in LAGS.into_iter().enumerate() {
                    for other in [top(x + lag, z), top(x, z + lag)].into_iter().flatten() {
                        dh[k].0 += i64::from((other - t).abs());
                        dh[k].1 += 1;
                    }
                }
                for [ox, oz] in [[x + 1, z], [x, z + 1]] {
                    let Some(other) = top(ox, oz) else {
                        continue;
                    };
                    pairs += 1;
                    if (other - t).abs() >= 6 {
                        steps += 1;
                        let around = |cx: i32, cz: i32| {
                            (-3..=3).any(|dx| (-3..=3).any(|dz| caved(cx + dx, cz + dz)))
                        };
                        near += usize::from(around(x, z) || around(ox, oz));
                    }
                }
                if (95..=108).contains(&t)
                    && let (Some(e), Some(w), Some(s), Some(nn)) =
                        (top(x + 8, z), top(x - 8, z), top(x, z + 8), top(x, z - 8))
                {
                    grads.push(f64::from(e - w).hypot(f64::from(s - nn)) / 16.0);
                }
                let cell = tile
                    .entry([x.div_euclid(64), z.div_euclid(64)])
                    .or_default();
                cell.0 += 1;
                cell.1 += usize::from(col.cave().is_some());
                if let Some(under) = col.under {
                    for (k, [low, high]) in TRENCH_BINS.into_iter().enumerate() {
                        if (low..high).contains(&col.border) {
                            trench[k].0 += 1;
                            trench[k].1 += usize::from(under == (3, 0));
                        }
                    }
                }
            }
            tiles.extend(
                (tile.values())
                    .filter(|(a, _)| *a >= 2048)
                    .map(|&(a, b)| b as f64 / a as f64),
            );
            found.extend(pits(cols));
        }
        m.set("flat5_pct", [pct(flat, n, 0.0)]);
        for (lag, (sum, count)) in LAGS.into_iter().zip(dh) {
            m.set(
                format!("mean_abs_dh_{lag}"),
                [sum as f64 / count.max(1) as f64],
            );
        }
        grads.sort_by(f64::total_cmp);
        for q in [50, 75] {
            // Within the list: the conversion is exact.
            let at = (f64::from(q) / 100.0 * (grads.len().max(1) - 1) as f64 + 0.5) as usize;
            if let Some(&gradient) = grads.get(at) {
                m.set(format!("ramp_gradient_q{q}"), [gradient]);
            }
        }
        m.set(
            "steps6_per_1k",
            [2000.0 * steps as f64 / pairs.max(1) as f64],
        );
        m.set("steps6_near_caves_pct", [pct(near, steps, 0.0)]);

        // The caves.
        m.set("cave_cols_pct", [pct(caves.len(), n, 0.0)]);
        let floor_band = caves.iter().filter(|[f, _]| (56..=60).contains(f)).count();
        m.set("cave_floor_56_60_pct", [pct(floor_band, caves.len(), 0.0)]);
        let half = [0.5];
        let (floors, ceilings) = (caves.iter().map(|c| c[0]), caves.iter().map(|c| c[1]));
        let gaps = caves.iter().map(|[f, c]| c - f - 1);
        let roofs = (all())
            .filter_map(|c| c.cave().map(|[_, ceiling]| c.top - ceiling + 1))
            .collect();
        let q50 = |values: Vec<i32>| quantiles(values, &half).first().copied().unwrap_or(0.0);
        m.set("cave_floor_q50", [q50(floors.collect())]);
        m.set("cave_ceiling_q50", [q50(ceilings.collect())]);
        m.set("cave_gap_q50", [q50(gaps.collect())]);
        m.set("cave_roof_q50", [q50(roofs)]);
        let caved: Vec<i32> = (tiles.iter())
            .filter(|&&share| share >= 0.02)
            // Hundredths: the conversion is exact for a share in 0 to 1.
            .map(|share| (share * 100.0).round() as i32)
            .collect();
        m.set(
            "tiles64_free_pct",
            [pct(tiles.len() - caved.len(), tiles.len(), 0.0)],
        );
        m.set("tiles64_caved_q50", [q50(caved) / 100.0]);

        // The pits.
        m.set(
            "pits_per_100k",
            [1e5 * found.len() as f64 / n.max(1) as f64],
        );
        m.set("pit_depth_q50", [q50(found.iter().map(|p| p.0).collect())]);
        m.set("pit_bottom_q50", [q50(found.iter().map(|p| p.1).collect())]);
        m.set(
            "trench_3_0_pct",
            trench.map(|(of, wedged)| pct(wedged, of, 0.0)),
        );

        // The toolkit's, as the survey picks them.
        let generic = metrics::ground(&sample.columns());
        let pick = |name: &str, at: &[usize]| -> Vec<f64> {
            let all = generic.get(name).unwrap_or(&[]);
            at.iter().filter_map(|&i| all.get(i).copied()).collect()
        };
        m.set("surface_q_5_50_95_99", pick("surface_q", &[2, 5, 8, 9]));
        m.set("major_2_1_top_q50", pick("major_2_1_top_q", &[1]));
        m.set("major_2_0_bottom_q50", pick("major_2_0_bottom_q", &[1]));
        m
    }
}

#[test]
fn the_cursed_vale_matches_the_capture() {
    // Quick rows with every cargo test, all rows under TRV_BIOME_FULL=1 (design wg2 6.1).
    harness::check("undead", &Vale);
}

#[test]
fn an_arrival_in_the_cursed_vale_stands_over_solid_ground() {
    // A world that starts in the vale: its caves and their mouths keep off the spawn, the plateau
    // and its ramp, though they run on past the clearance.
    let g = (1..=15)
        .flat_map(|tier| (0..12).map(move |seed| (tier, seed)))
        .map(|(tier, seed)| ground(tier, seed))
        .find(|g| {
            let [sx, sz] = g.spawn_column();
            g.zone_at(sx, sz)
                .is_some_and(|zone| g.recipe().zones[zone].biome == Biome::Undead)
        })
        .expect("a world that starts in the cursed vale");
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
                assert!(
                    profile.height >= g.plateau() - 12,
                    "a mouth near the spawn at ({x}, {z}): {}",
                    profile.height
                );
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
