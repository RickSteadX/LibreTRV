//! Candoria's own tests (design wg2 sections 6.3 and 9): the capture's rules and distributions its
//! fixture keeps (tests/fixtures/biome_acceptance/candy.yaml), measured as survey-candy's
//! candy_check.py and strata_rule.py measure them, and the chocolate kept in its lakes.

use std::collections::{HashMap, HashSet, VecDeque};

use super::FROST;
use super::strata::{self, COLOUR_KIND};
use crate::adventure::AdventureGround;
use crate::adventure::shapes::data::Soil;
use crate::adventure::shapes::harness::fixture::PathRows;
use crate::adventure::shapes::harness::metrics::Metrics;
use crate::adventure::shapes::harness::sample::{BLOCK_COLUMNS, MapColumn, Run, Sample};
use crate::adventure::shapes::harness::{self, Extra};
use crate::adventure::shapes::toolbox::soil;
use crate::adventure::tests::{ground, made_up_kits};
use crate::zones::Hex;

/// The strata's colours (survey-candy 1.2).
const STRATA: [u32; 4] = [0xFF_6089, 0xED_EDED, 0xDD_64E1, 0xD5_8CB7];

/// The chocolate lakes' `y` and the chocolate's kind (OBSERVED).
const LAKE: i32 = 100;
const CHOCOLATE: u16 = 80;

/// The natural ground's kinds besides colour blocks: dirt, grass, stone, bedrock, ore, the floor's
/// layer (survey-candy's natural filter).
const NATURAL: [u16; 6] = [1, 2, 3, 15, 27, 35];

/// A block column as candy_check reads it.
struct Col {
    /// Its ground's top (the frosting where frosted) and its grass under any frosting.
    top: i32,
    grass: i32,
    frost: bool,
    /// Its ground's runs up to its top, merged where they touch, bottom up.
    ground: Vec<[i32; 2]>,
    /// Its liquid over the ground: top and kind.
    liquid: Option<(i32, u16)>,
    /// Its grass and dirt under any frosting.
    soil: i32,
    /// Strata cells from over the floor's layer up to its soil, those the rule colours right
    /// (dry columns only, as strata_rule.py).
    strata: [u32; 2],
}

impl Col {
    /// The column of `runs` whose ground's top is `top`, its strata stepping every `divisor`.
    fn of(runs: &[Run], top: i32, divisor: i32) -> Option<Self> {
        let at =
            |y: i32| (runs.iter()).find(|r| (i32::from(r.low)..=i32::from(r.high)).contains(&y));
        let natural = |run: &Run| {
            NATURAL.contains(&run.cell.kind)
                || (run.cell.kind == COLOUR_KIND
                    && (STRATA.contains(&run.value()) || run.value() == FROST))
        };
        let mut ground: Vec<[i32; 2]> = Vec::new();
        for run in runs
            .iter()
            .filter(|run| natural(run) && i32::from(run.low) <= top)
        {
            let (low, high) = (i32::from(run.low), i32::from(run.high).min(top));
            match ground.last_mut() {
                Some(last) if last[1] + 1 >= low => last[1] = high,
                _ => ground.push([low, high]),
            }
        }
        if ground.last()?[1] != top {
            return None;
        }
        let frost = at(top).is_some_and(|r| r.cell.kind == COLOUR_KIND && r.value() == FROST);
        let grass = top - i32::from(frost);
        let liquid = (runs.iter())
            .filter(|r| crate::block_kinds::liquid(r.cell.kind) && i32::from(r.low) > top)
            .max_by_key(|r| r.high)
            .map(|r| (i32::from(r.high), r.cell.kind));
        let mut base = grass;
        while at(base).is_some_and(|r| matches!(r.cell.kind, 1 | 2)) {
            base -= 1;
        }
        let mut col = Self {
            top,
            grass,
            frost,
            ground,
            liquid,
            soil: grass - base,
            strata: [0, 0],
        };
        if col.liquid.is_none() {
            let floor = (runs.iter().filter(|r| r.cell.kind == 35))
                .map(|r| i32::from(r.high))
                .max()
                .unwrap_or(2);
            for y in floor + 1..=base {
                if let Some(run) = at(y).filter(|r| r.cell.kind == COLOUR_KIND)
                    && STRATA.contains(&run.value())
                {
                    col.strata[0] += 1;
                    let rule = strata::rgb(grass.div_euclid(divisor), y);
                    col.strata[1] += u32::from(run.value() == rule);
                }
            }
        }
        Some(col)
    }

    fn wet(&self) -> bool {
        self.liquid.is_some()
    }

    /// Whether its soil runs to the soil tree's depth at `(x, z)`, as soiltree.py has it: `None`
    /// under water, with no soil, or where the soil ends on a cave.
    fn on_tree(&self, x: i32, z: i32) -> Option<bool> {
        let [.., roof] = self.ground.as_slice() else {
            return None;
        };
        let cut = self.ground.len() >= 2 && self.grass - self.soil < roof[0];
        if self.wet() || self.soil < 1 || cut {
            return None;
        }
        Some(soil::depth(Soil::Tree, x, z) == Some(self.soil))
    }

    /// Its cave, candy_check's: a gap of 2 or more under its top run, its floor at 60 to 95:
    /// the floor's top, the roof's bottom and the gap.
    fn cave(&self) -> Option<[i32; 3]> {
        let [.., below, roof] = self.ground.as_slice() else {
            return None;
        };
        let gap = roof[0] - below[1] - 1;
        (gap >= 2 && (60..=95).contains(&below[1])).then_some([below[1], roof[0], gap])
    }

    /// The roof's bottom over a chocolate lake's void.
    fn lake_roof(&self) -> Option<i32> {
        let [.., below, roof] = self.ground.as_slice() else {
            return None;
        };
        (below[1] == LAKE - 1 && roof[0] > LAKE).then_some(roof[0])
    }

    /// Whether it lies in a chocolate lake: under the chocolate or under a lake's roof.
    fn lake(&self) -> bool {
        self.lake_roof().is_some() || self.liquid == Some((LAKE, CHOCOLATE)) && self.top < LAKE
    }
}

/// The values at the `qs` of `values`, as candy_check takes them.
fn quantiles(mut values: Vec<i32>, qs: &[f64]) -> Vec<f64> {
    values.sort_unstable();
    if values.is_empty() {
        return Vec::new();
    }
    // Indices within the list: the conversions are exact.
    let at = |q: f64| f64::from(values[((q * values.len() as f64) as usize).min(values.len() - 1)]);
    qs.iter().map(|&q| at(q)).collect()
}

/// `n` of `of` in percent; `empty` where `of` is 0.
fn pct(n: usize, of: usize, empty: f64) -> f64 {
    if of == 0 {
        empty
    } else {
        100.0 * n as f64 / of as f64
    }
}

/// The sizes of the 4-connected components of `set`.
fn components(set: &HashSet<[i32; 2]>) -> Vec<usize> {
    let (mut seen, mut sizes) = (HashSet::new(), Vec::new());
    for &start in set {
        if !seen.insert(start) {
            continue;
        }
        let (mut queue, mut size) = (VecDeque::from([start]), 0);
        while let Some([x, z]) = queue.pop_front() {
            size += 1;
            for next in [[x + 1, z], [x - 1, z], [x, z + 1], [x, z - 1]] {
                if set.contains(&next) && seen.insert(next) {
                    queue.push_back(next);
                }
            }
        }
        sizes.push(size);
    }
    sizes
}

/// A world's counted columns by block column.
fn columns(ground: &AdventureGround, map: &[MapColumn], divisor: i32) -> HashMap<[i32; 2], Col> {
    let mut cols = HashMap::new();
    for column in map {
        for i in (0..BLOCK_COLUMNS).filter(|&i| column.own[i]) {
            let [x, z] = column.at(i);
            if let Some(col) = Col::of(column.runs(i), ground.height(x, z), divisor) {
                cols.insert([x, z], col);
            }
        }
    }
    cols
}

/// Candoria's metrics: survey-candy section 5's, over the sample's columns.
struct Candoria;

impl Extra for Candoria {
    fn metrics(&self, sample: &Sample, _: &PathRows) -> Metrics {
        let divisor = if sample.path == "candy01" { 2 } else { 10 };
        let worlds: Vec<HashMap<[i32; 2], Col>> = (sample.worlds.iter())
            .map(|world| columns(&world.ground, &world.columns, divisor))
            .collect();
        let all = || worlds.iter().flat_map(HashMap::values);
        let n = all().count();
        let mut m = Metrics::default();

        // The rules: the soil tree, the strata's colours, the chocolate's level.
        let on_tree: Vec<bool> = (worlds.iter())
            .flat_map(|cols| cols.iter().filter_map(|(&[x, z], c)| c.on_tree(x, z)))
            .collect();
        let exact = on_tree.iter().filter(|&&on| on).count();
        m.set("soil_tree_exact_pct", [pct(exact, on_tree.len(), 100.0)]);
        let [strata, ruled] = all().fold([0, 0], |[s, r], c| [s + c.strata[0], r + c.strata[1]]);
        m.set(
            "strata_rule_pct",
            [pct(ruled as usize, strata as usize, 100.0)],
        );
        let wet: Vec<&Col> = all().filter(|c| c.wet()).collect();
        m.set("wet_pct", [pct(wet.len(), n, 0.0)]);
        let at_lake = wet
            .iter()
            .filter(|c| c.liquid == Some((LAKE, CHOCOLATE)))
            .count();
        m.set("chocolate_at_100_pct", [pct(at_lake, wet.len(), 100.0)]);
        let low_frost = all().filter(|c| c.frost && c.grass < 108).count();
        m.set(
            "frost_under_108_pct",
            [pct(low_frost, all().filter(|c| c.frost).count(), 0.0)],
        );

        // The ground's heights (its top, the bed under a lake), the dry ground's steps.
        let tops: Vec<i32> = all().map(|c| c.top).collect();
        m.set(
            "h_q05_25_50_75_95",
            quantiles(tops.clone(), &[0.05, 0.25, 0.5, 0.75, 0.95]),
        );
        let mean = tops.iter().map(|&h| f64::from(h)).sum::<f64>() / n.max(1) as f64;
        let var = tops
            .iter()
            .map(|&h| (f64::from(h) - mean).powi(2))
            .sum::<f64>()
            / n.max(1) as f64;
        m.set("h_sd", [var.sqrt()]);
        let (mut steps, mut flat, mut dry_n) = ([0usize; 3], 0, 0);
        for cols in &worlds {
            let top = |x: i32, z: i32| cols.get(&[x, z]).filter(|c| !c.wet()).map(|c| c.top);
            for (&[x, z], col) in cols.iter().filter(|(_, c)| !c.wet()) {
                dry_n += 1;
                for next in [top(x + 1, z), top(x, z + 1)].into_iter().flatten() {
                    let step = (next - col.top).abs();
                    steps[usize::from(step >= 1) + usize::from(step >= 4)] += 1;
                }
                let around = [top(x + 1, z), top(x - 1, z), top(x, z + 1), top(x, z - 1)];
                flat += usize::from(around.iter().all(|&h| h == Some(col.top)));
            }
        }
        let pairs = steps.iter().sum();
        m.set("flat_pct", [pct(flat, dry_n, 0.0)]);
        m.set("slope_0_pct", [pct(steps[0], pairs, 0.0)]);
        m.set("cliff_pairs_ge4_pct", [pct(steps[2], pairs, 0.0)]);

        // The cave band.
        let caves: Vec<(&Col, [i32; 3])> = all()
            .filter_map(|c| c.cave().map(|cave| (c, cave)))
            .collect();
        m.set("cave_pct", [pct(caves.len(), n, 0.0)]);
        if !caves.is_empty() {
            let q50 =
                |k: usize| quantiles(caves.iter().map(|(_, cave)| cave[k]).collect(), &[0.5])[0];
            m.set("cave_floor_roof_gap_q50", [q50(0), q50(1), q50(2)]);
        }

        // The lakes.
        let (mut mask, mut roofs, mut lakes) = (0, Vec::new(), Vec::new());
        for cols in &worlds {
            let set: HashSet<[i32; 2]> = (cols.iter())
                .filter(|(_, c)| c.lake())
                .map(|(&at, _)| at)
                .collect();
            mask += set.len();
            roofs.extend(set.iter().filter_map(|at| cols[at].lake_roof()));
            lakes.extend(components(&set).into_iter().filter(|&size| size >= 30));
        }
        m.set(
            "lake_mask_roofed_pct",
            [pct(mask, n, 0.0), pct(roofs.len(), n, 0.0)],
        );
        if !roofs.is_empty() {
            m.set("lake_roof_q50", quantiles(roofs, &[0.5]));
        }
        m.set(
            "lakes_ge30_per_100k",
            [1e5 * lakes.len() as f64 / n.max(1) as f64],
        );
        if !lakes.is_empty() {
            // A lake's columns within a sample: the conversion is exact.
            m.set(
                "lake_area_q50",
                quantiles(lakes.iter().map(|&s| s as i32).collect(), &[0.5]),
            );
        }

        // The peaks: a top of 140 or more that none within 12 blocks rises over, 16 apart.
        let mut peaks: Vec<(usize, [i32; 2], i32)> = Vec::new();
        for (w, cols) in worlds.iter().enumerate() {
            let mut high: Vec<([i32; 2], i32)> = (cols.iter())
                .filter(|&(&[x, z], c)| c.top >= 140 && (x + z) % 2 == 0)
                .map(|(&at, c)| (at, c.top))
                .collect();
            high.sort_unstable_by_key(|&(at, top)| (-top, at));
            for ([x, z], top) in high {
                let highest = (-6..=6).all(|i| {
                    (-6..=6).all(|j| {
                        cols.get(&[x + 2 * i, z + 2 * j])
                            .is_none_or(|c| c.top <= top)
                    })
                });
                let apart = (peaks.iter())
                    .all(|&(pw, [px, pz], _)| pw != w || (px - x).pow(2) + (pz - z).pow(2) > 256);
                if highest && apart {
                    peaks.push((w, [x, z], top));
                }
            }
        }
        m.set(
            "peaks_ge140_per_100k",
            [1e5 * peaks.len() as f64 / n.max(1) as f64],
        );
        let tops: Vec<i32> = peaks.iter().map(|&(_, _, top)| top).collect();
        if let (Some(&low), Some(&high)) = (tops.iter().min(), tops.iter().max()) {
            m.set("peak_tops", [f64::from(low), f64::from(high)]);
        }

        // The frosting.
        let high: Vec<&Col> = all().filter(|c| !c.wet() && c.top >= 118).collect();
        let frosted = high.iter().filter(|c| c.frost).count();
        m.set(
            "frost_h118_top_pct",
            [
                pct(frosted, high.len(), 0.0),
                pct(all().filter(|c| c.frost).count(), n, 0.0),
            ],
        );
        m
    }
}

#[test]
fn candoria_matches_the_capture() {
    // Quick rows with every cargo test, all rows under TRV_BIOME_FULL=1 (design wg2 6.1).
    harness::check("candy", &Candoria);
}

#[test]
fn the_chocolate_stays_in_its_lakes() {
    // No chocolate cell of the Cocoa Craters' lakes lies beside air at its `y`, also where a
    // dungeon's floor eases the ground beside a lake: the carve's walls, the roofs and the banks
    // hold it.
    let mut chocolate = 0;
    for (tier, seed) in [(5, 7), (10, 3)] {
        let g = ground(tier, seed).with_dungeons(made_up_kits());
        let craters: Vec<usize> = (g.recipe().zones.iter().enumerate())
            .filter(|(_, zone)| zone.biome_path() == "biome/candy03")
            .map(|(index, _)| index)
            .collect();
        let hexes = (1..30).flat_map(|ring| Hex::ORIGIN.ring(ring));
        let hexes = hexes.filter(|&hex| {
            g.layout()
                .zone_of(hex)
                .is_some_and(|z| craters.contains(&z))
        });
        for hex in hexes.take(4) {
            let [sx, sz] = g.layout().site(hex).map(|v| v as i32);
            for x in sx - 96..sx + 96 {
                for z in sz - 96..sz + 96 {
                    if g.cell(x, LAKE, z).kind != CHOCOLATE {
                        continue;
                    }
                    chocolate += 1;
                    for (nx, nz) in [(x + 1, z), (x - 1, z), (x, z + 1), (x, z - 1)] {
                        let beside = g.cell(nx, LAKE, nz).kind;
                        assert_ne!(
                            beside, 0,
                            "tier {tier} seed {seed}: ({x}, {z}) beside air at ({nx}, {nz})"
                        );
                    }
                }
            }
        }
    }
    assert!(chocolate > 5_000, "{chocolate} chocolate cells");
}
