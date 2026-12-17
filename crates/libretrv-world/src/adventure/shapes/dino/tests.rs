//! The Jurassic Jungle's own tests (design wg2 sections 6.3 and 9): the capture's rules and
//! distributions its fixture keeps (tests/fixtures/biome_acceptance/dino.yaml), measured as
//! survey-dino's dino_accept.py measures them, and the canopy's edges.

use std::collections::{HashMap, VecDeque};

use super::{Dino, Params};
use crate::adventure::AdventureGround;
use crate::adventure::shapes::GroundCtx;
use crate::adventure::shapes::data::Soil;
use crate::adventure::shapes::harness::fixture::PathRows;
use crate::adventure::shapes::harness::metrics::Metrics;
use crate::adventure::shapes::harness::sample::{BLOCK_COLUMNS, MapColumn, Run, Sample};
use crate::adventure::shapes::harness::{self, Extra};
use crate::adventure::shapes::toolbox::soil;
use crate::adventure::shapes::{Build, Family, Shape, data};
use crate::adventure::tests::{ground, made_up_kits};
use crate::block_kinds;
use crate::worlds::Biome;
use crate::zones::Hex;

/// The kinds of the ground under the floor's top, as dino_accept.py reads it: bedrock, the floor,
/// stone, dirt, grass, hard dirt and stone, ore, sand, a lot's base.
const GROUND: [u16; 10] = [15, 35, 3, 1, 2, 50, 51, 4, 20, 6];

/// The canopy's kind.
const CANOPY: u16 = 30;

/// The four neighbours of a block column.
const AROUND: [[i32; 2]; 4] = [[1, 0], [-1, 0], [0, 1], [0, -1]];

/// A block column as the checks read it.
#[derive(Debug, Clone)]
struct Col {
    /// The top of the ground run from the bedrock up.
    floor: i32,
    /// The floor's top cell: kind and value.
    top: (u16, u32),
    /// Its canopy cells' runs.
    canopy: Vec<[i32; 2]>,
    /// Its liquid over the floor: the top and its cells' kinds and values.
    water: Option<(i32, Vec<(u16, u32)>)>,
    /// Whether ground stands over air over its floor, the canopy aside: a cave.
    cave: bool,
    /// Whether an air current rises in it.
    updraft: bool,
    /// Whether its soil (grass and dirt) reaches the soil tree's depth exactly.
    soil_tree: bool,
    /// The distance to another zone's warped outline.
    border: f64,
}

impl Col {
    fn of([x, z]: [i32; 2], runs: &[Run], border: f64) -> Option<Self> {
        let (mut floor, mut last) = (None::<i32>, 0);
        for (at, run) in runs.iter().enumerate() {
            let low = i32::from(run.low);
            if !GROUND.contains(&run.cell.kind) || floor.is_some_and(|f| low > f + 1) {
                break;
            }
            floor = Some(i32::from(run.high));
            last = at;
        }
        let floor = floor?;
        let stone = (runs[..=last].iter().rev()).find(|run| ![1, 2].contains(&run.cell.kind));
        let soil = stone.map(|run| floor - i32::from(run.high));
        let soil_tree = soil.is_some() && soil == soil::depth(Soil::Tree, x, z);
        let over = &runs[last + 1..];
        let top = (runs[last].cell.kind, runs[last].value());
        let canopy = (over.iter())
            .filter(|run| run.cell.kind == CANOPY)
            .map(|run| [i32::from(run.low), i32::from(run.high)])
            .collect();
        let liquid: Vec<&Run> = (over.iter())
            .filter(|run| block_kinds::liquid(run.cell.kind))
            .collect();
        let water = (liquid.iter().map(|run| i32::from(run.high)).max()).map(|top| {
            (
                top,
                liquid.iter().map(|r| (r.cell.kind, r.value())).collect(),
            )
        });
        let cave = over
            .iter()
            .any(|run| block_kinds::collides(run.cell.kind) && GROUND.contains(&run.cell.kind));
        let updraft = (over.iter()).any(|run| run.cell.kind == crate::adventure::sky::AIR_CURRENT);
        Some(Self {
            floor,
            top,
            canopy,
            water,
            cave,
            updraft,
            soil_tree,
            border,
        })
    }
}

/// The sizes of the 4-connected clusters of the block columns of `cols` that are `held`
/// (dino_accept.py's `comps`).
fn clusters(cols: &HashMap<[i32; 2], Col>, held: impl Fn(&Col) -> bool) -> Vec<usize> {
    let mut seen = std::collections::HashSet::new();
    let mut sizes = Vec::new();
    for (&at, col) in cols {
        if !held(col) || !seen.insert(at) {
            continue;
        }
        let (mut queue, mut size) = (VecDeque::from([at]), 0);
        while let Some([x, z]) = queue.pop_front() {
            size += 1;
            for [dx, dz] in AROUND {
                let next = [x + dx, z + dz];
                if cols.get(&next).is_some_and(&held) && seen.insert(next) {
                    queue.push_back(next);
                }
            }
        }
        sizes.push(size);
    }
    sizes
}

/// The counted block columns of each world, by position.
fn cols_of(sample: &Sample) -> Vec<HashMap<[i32; 2], Col>> {
    (sample.worlds.iter())
        .map(|world| {
            let g = &world.ground;
            let mut cols = HashMap::new();
            for column in &world.columns {
                for i in (0..BLOCK_COLUMNS).filter(|&i| column.own[i]) {
                    let [x, z] = column.at(i);
                    let border = GroundCtx::new(g, g.zone_at(x, z)).borders(x, z).warped_zone;
                    if let Some(col) = Col::of([x, z], column.runs(i), border) {
                        cols.insert([x, z], col);
                    }
                }
            }
            cols
        })
        .collect()
}

/// The floor's measures that its zones' borders do not move: its quantiles, spread and high
/// ground under `prefix`, and its water's depth, over `cols`.
fn floor_measures(m: &mut Metrics, prefix: &str, cols: &[&Col], base: i32) {
    let n = cols.len();
    let floors: Vec<f64> = cols.iter().map(|c| f64::from(c.floor)).collect();
    let qs = [0.1, 0.5, 0.9, 0.99];
    m.set(
        format!("{prefix}floor_q_10_50_90_99"),
        quantiles(floors.clone(), &qs),
    );
    let mean = floors.iter().sum::<f64>() / n.max(1) as f64;
    let var = floors.iter().map(|f| (f - mean).powi(2)).sum::<f64>() / n.max(1) as f64;
    m.set(format!("{prefix}floor_sd"), [var.sqrt()]);
    let high = cols.iter().filter(|c| c.floor >= base + 4).count();
    m.set(format!("{prefix}level_ge4_pct"), [pct(high, n, 0.0)]);
    let wet: Vec<i32> = (cols.iter())
        .filter_map(|c| c.water.as_ref().map(|w| w.0 - c.floor))
        .collect();
    let shallow = wet.iter().filter(|&&depth| depth == 1).count();
    m.set(
        format!("{prefix}wet_depth_1_pct"),
        [pct(shallow, wet.len(), 100.0)],
    );
}

/// `n` of `of` in percent; `empty` where `of` is 0 (a rule held by no column holds).
fn pct(n: usize, of: usize, empty: f64) -> f64 {
    if of == 0 {
        empty
    } else {
        100.0 * n as f64 / of as f64
    }
}

/// The values at `qs` of `values`, as dino_accept.py takes them.
fn quantiles(mut values: Vec<f64>, qs: &[f64]) -> Vec<f64> {
    values.sort_by(f64::total_cmp);
    if values.is_empty() {
        return vec![f64::NAN; qs.len()];
    }
    // Within the list: the conversions are exact.
    (qs.iter())
        .map(|&q| values[(q * (values.len() - 1) as f64) as usize])
        .collect()
}

/// The 4-connected components of the columns that `keep`, each with whether it is clean: none of
/// its columns borders a column the sample does not hold.
fn components(
    cols: &HashMap<[i32; 2], Col>,
    keep: impl Fn(&Col) -> bool,
) -> Vec<(Vec<[i32; 2]>, bool)> {
    let mut seen = std::collections::HashSet::new();
    let mut found = Vec::new();
    let mut starts: Vec<&[i32; 2]> = cols.keys().collect();
    starts.sort_unstable();
    for &start in starts {
        if seen.contains(&start) || !keep(&cols[&start]) {
            continue;
        }
        let (mut queue, mut cells, mut clean) = (VecDeque::from([start]), Vec::new(), true);
        seen.insert(start);
        while let Some(at) = queue.pop_front() {
            cells.push(at);
            for [dx, dz] in AROUND {
                let n = [at[0] + dx, at[1] + dz];
                match cols.get(&n) {
                    None => clean = false,
                    Some(col) if keep(col) && seen.insert(n) => queue.push_back(n),
                    Some(_) => {}
                }
            }
        }
        found.push((cells, clean));
    }
    found
}

/// A component's length, width and elongation from its second moments (dino_accept.py's `shape`).
fn shape(cells: &[[i32; 2]]) -> [f64; 3] {
    let n = cells.len() as f64;
    let mean = |k: usize| cells.iter().map(|c| f64::from(c[k])).sum::<f64>() / n;
    let (mx, mz) = (mean(0), mean(1));
    let moment = |f: &dyn Fn(&[i32; 2]) -> f64| cells.iter().map(f).sum::<f64>() / n;
    let sxx = moment(&|c| (f64::from(c[0]) - mx).powi(2));
    let szz = moment(&|c| (f64::from(c[1]) - mz).powi(2));
    let sxz = moment(&|c| (f64::from(c[0]) - mx) * (f64::from(c[1]) - mz));
    let trace = sxx + szz;
    let d = (trace * trace / 4.0 - (sxx * szz - sxz * sxz))
        .max(0.0)
        .sqrt();
    let (l1, l2) = (trace / 2.0 + d, (trace / 2.0 - d).max(1e-9));
    let length = (12.0 * l1).sqrt();
    [length, n / length.max(1.0), (l1 / l2).sqrt()]
}

/// The floor's autocorrelation at `lag` blocks, along both axes from every third column.
fn autocorr(worlds: &[HashMap<[i32; 2], Col>], lag: i32, mean: f64, var: f64) -> f64 {
    let (mut sum, mut count) = (0.0, 0u32);
    for cols in worlds {
        for (at, col) in cols {
            if at[0] % 3 != 0 || at[1] % 3 != 0 {
                continue;
            }
            for [dx, dz] in [[lag, 0], [0, lag]] {
                if let Some(other) = cols.get(&[at[0] + dx, at[1] + dz]) {
                    sum += (f64::from(col.floor) - mean) * (f64::from(other.floor) - mean);
                    count += 1;
                }
            }
        }
    }
    if count == 0 || var == 0.0 {
        0.0
    } else {
        sum / f64::from(count) / var
    }
}

/// The Jurassic Jungle's Extra: dino_accept.py's measures of a path's sample.
struct Jungle;

impl Extra for Jungle {
    fn metrics(&self, sample: &Sample, _: &PathRows) -> Metrics {
        let row = &data::file(Family::Dino).rows[&sample.path];
        let base = row.params::<Params>().expect("the row's params").base;
        let worlds = cols_of(sample);
        let all = || worlds.iter().flat_map(HashMap::values);
        let n = all().count();
        let mut m = Metrics::default();

        // The rules every column keeps.
        let dry: Vec<&Col> = all().filter(|c| c.water.is_none()).collect();
        let wet: Vec<&Col> = all().filter(|c| c.water.is_some()).collect();
        let covered: Vec<&Col> = all().filter(|c| !c.canopy.is_empty()).collect();
        m.set("caves_pct", [pct(all().filter(|c| c.cave).count(), n, 0.0)]);
        let tree = dry.iter().filter(|c| c.soil_tree).count();
        m.set("floor_soil_tree_pct", [pct(tree, dry.len(), 100.0)]);
        let top = |cell| {
            pct(
                dry.iter().filter(|c| c.top == cell).count(),
                dry.len(),
                100.0,
            )
        };
        m.set("top_grass_2_12_pct", [top((2, 12))]);
        m.set("top_dirt_1_10_pct", [top((1, 10))]);
        let at_60 = (wet.iter()).filter(|c| c.water.as_ref().is_some_and(|w| w.0 == 60));
        m.set("water_top_60_pct", [pct(at_60.count(), wet.len(), 100.0)]);
        m.set("wet_pct", [pct(wet.len(), n, 0.0)]);
        m.set("canopy_columns_pct", [pct(covered.len(), n, 0.0)]);
        // The canopy's holes of 4 columns or more and the updrafts' clusters (dino_accept.py).
        let per_10k = |count: usize| 1e4 * count as f64 / n.max(1) as f64;
        let holes = (worlds.iter())
            .flat_map(|cols| clusters(cols, |c| c.canopy.is_empty()))
            .filter(|&size| size >= 4);
        m.set("canopy_holes_per_10k", [per_10k(holes.count())]);
        let updrafts = (worlds.iter()).flat_map(|cols| clusters(cols, |c| c.updraft));
        m.set("updrafts_per_10k", [per_10k(updrafts.count())]);
        let slab = |c: &Col| -> [i32; 2] {
            let (low, high) = (c.floor + 31, c.floor + 40);
            let inside = |&[a, b]: &[i32; 2]| (b.min(high) - a.max(low) + 1).max(0);
            let cells: i32 = c.canopy.iter().map(|r| r[1] - r[0] + 1).sum();
            let filled: i32 = c.canopy.iter().map(inside).sum();
            [filled, cells - filled]
        };
        let outside: i32 = covered.iter().map(|c| slab(c)[1]).sum();
        let per_column = f64::from(outside) / covered.len().max(1) as f64;
        m.set("canopy_outside_per_column", [per_column]);

        // The floor.
        // The interior: 32 or more from another zone's outline, past the border ramps, whose
        // heights follow the zones beside (survey 2.1's interior row).
        floor_measures(&mut m, "", &all().collect::<Vec<_>>(), base);
        let interior: Vec<&Col> = all().filter(|c| c.border >= 32.0).collect();
        floor_measures(&mut m, "interior_", &interior, base);
        let level = |at: i32| {
            pct(
                all().filter(|c| (c.floor - base).min(4) == at).count(),
                n,
                0.0,
            )
        };
        m.set("level_0_1_pct", [level(0), level(1)]);
        m.set("level_2_pct", [level(2)]);
        m.set("level_3_pct", [level(3)]);
        let floors: Vec<f64> = all().map(|c| f64::from(c.floor)).collect();
        let mean = floors.iter().sum::<f64>() / n.max(1) as f64;
        let var = floors.iter().map(|f| (f - mean).powi(2)).sum::<f64>() / n.max(1) as f64;
        let mut steps = [0usize; 3];
        for cols in &worlds {
            for (at, col) in cols {
                for [dx, dz] in [[1, 0], [0, 1]] {
                    if let Some(other) = cols.get(&[at[0] + dx, at[1] + dz]) {
                        steps[((col.floor - other.floor).unsigned_abs() as usize).min(2)] += 1;
                    }
                }
            }
        }
        let total: usize = steps.iter().sum();
        m.set("floor_dh_0_pct", [pct(steps[0], total, 0.0)]);
        m.set("floor_dh_ge2_pct", [pct(steps[2], total, 0.0)]);
        for lag in [8, 16, 32] {
            m.set(
                format!("floor_autocorr_{lag}"),
                [autocorr(&worlds, lag, mean, var)],
            );
        }

        // The channels, the domes.
        let mut dips = Vec::new();
        let mut domes = 0;
        for cols in &worlds {
            dips.extend(
                (components(cols, |c| c.floor < base).into_iter())
                    .filter(|(_, clean)| *clean)
                    .map(|(cells, _)| cells),
            );
            domes += (components(cols, |c| c.floor >= base + 4).into_iter())
                .filter(|(cells, _)| cells.len() >= 20)
                .count();
        }
        let per_10k = |count: usize| 1e4 * count as f64 / n.max(1) as f64;
        m.set("dips_per_10k", [per_10k(dips.len())]);
        let sizes = quantiles(dips.iter().map(|c| c.len() as f64).collect(), &[0.5, 0.9]);
        m.set("dip_size_q50", [sizes[0]]);
        m.set("dip_size_q90", [sizes[1]]);
        let shapes: Vec<[f64; 3]> = (dips.iter())
            .filter(|cells| cells.len() >= 4)
            .map(|cells| shape(cells))
            .collect();
        let median = |k: usize| quantiles(shapes.iter().map(|s| s[k]).collect(), &[0.5]);
        m.set("dip_width_q50", median(1));
        m.set("dip_elongation_q50", median(2));
        m.set("domes_per_10k", [per_10k(domes)]);

        // The canopy.
        let c = covered.len();
        let lowest = |col: &&&Col| col.canopy.iter().map(|r| r[0]).min() == Some(col.floor + 31);
        let highest = |col: &&&Col| col.canopy.iter().map(|r| r[1]).max() == Some(col.floor + 40);
        m.set(
            "canopy_bottom_31_top_40_pct",
            [
                pct(covered.iter().filter(lowest).count(), c, 0.0),
                pct(covered.iter().filter(highest).count(), c, 0.0),
            ],
        );
        let filled: i32 = covered.iter().map(|col| slab(col)[0]).sum();
        let filled = 10.0 * f64::from(filled) / c.max(1) as f64;
        m.set("canopy_filled_pct", [filled]);
        let full = covered.iter().filter(|col| slab(col)[0] == 10).count();
        m.set("canopy_full_pct", [pct(full, c, 0.0)]);
        m
    }
}

#[test]
fn the_jurassic_jungle_matches_the_capture() {
    // Quick rows with every cargo test, all rows under TRV_BIOME_FULL=1 (design wg2 6.1).
    harness::check("dino", &Jungle);
}

/// The dino shape of the zone `zone` of `g`, as its ground built it.
fn dino_of(g: &AdventureGround, zone: usize) -> Dino {
    let file = data::file(Family::Dino);
    let key = g.recipe().zones[zone].biome_path();
    let key = key.rsplit('/').next().expect("a path");
    let build = Build {
        key: file.rows.get_key_value(key).expect("the path's row").0,
        row: &file.rows[key],
        shared: file.shared.as_ref(),
        biome: Biome::Dino.row(),
        seeds: g.shapes[zone].seeds,
        floor_capped: false,
    };
    Dino::new(&build).expect("the dino row builds")
}

#[test]
fn the_swamp_and_the_forest_step_alike_five_blocks_apart() {
    // Uber 4 holds both (OBSERVED, its zone list): the two paths' fields are one, over their bases.
    let g = ground(7, 11);
    let zone = |path: &str| {
        (g.recipe().zones.iter())
            .position(|z| z.biome_path() == path)
            .expect("the path's zone")
    };
    let swamp = dino_of(&g, zone("biome/dinosaur_swamp_01"));
    let forest = dino_of(&g, zone("biome/dinosaur_forest_01"));
    for (x, z) in (0..400).map(|i| (37 * i - 7_000, 3_000 - 53 * i)) {
        assert_eq!(
            forest.field(x, z, 0.0) - swamp.field(x, z, 0.0),
            5.0,
            "({x}, {z})"
        );
    }
}

/// The map column of `g` at `origin` as the harness reads it.
fn map_column(g: &AdventureGround, origin: [i32; 2]) -> MapColumn {
    let column = g.column(origin).expect("a map column of the ground");
    let cells = |i: usize| {
        (0..256)
            .map(|y| column.cell(i / 16, y, i % 16).unwrap_or(crate::AIR_CELL))
            .collect()
    };
    MapColumn::of(origin, cells, |_| true)
}

#[test]
fn the_canopy_stands_over_the_forest_floor_to_its_zone_line_and_off_dungeons() {
    // Uber 4's Primal Preserve (survey 4.6): the canopy 31 to 40 over the floor of every forest
    // column nothing clears, none in another zone's column, none over a dungeon's ground. The map
    // columns around its first lair and across its first zone line going east.
    let g = ground(7, 11).with_dungeons(made_up_kits());
    let forest = (g.recipe().zones.iter())
        .position(|z| z.biome_path() == "biome/dinosaur_forest_01")
        .expect("the forest's zone");
    let hexes: Vec<Hex> = (1..30)
        .flat_map(|ring| Hex::ORIGIN.ring(ring))
        .filter(|&hex| g.layout().zone_of(hex) == Some(forest))
        .collect();
    let lair = (hexes.iter())
        .find_map(|&hex| g.dungeons_of(hex).first().map(|dungeon| dungeon.origin))
        .expect("a lair in the forest");
    let [sx, sz] = g.layout().site(hexes[0]).map(|v| v as i32);
    let east = (sx..)
        .find(|&x| g.zone_at(x, sz) != Some(forest))
        .expect("its zone line");
    let mut origins = Vec::new();
    for [cx, cz] in [[lair[0], lair[2]], [east, sz]] {
        let snap = |v: i32| v.div_euclid(16) * 16;
        for ox in (-2..=2).map(|k| snap(cx) + 16 * k) {
            origins.extend((-2..=2).map(|k| [ox, snap(cz) + 16 * k]));
        }
    }
    let (mut over, mut edge, mut cleared) = (0, [0, 0], 0);
    let beside = |x: i32, z: i32, forest_side: bool| {
        (AROUND.iter()).any(|[dx, dz]| (g.zone_at(x + dx, z + dz) == Some(forest)) != forest_side)
    };
    for origin in origins {
        let column = map_column(&g, origin);
        for i in 0..BLOCK_COLUMNS {
            let [x, z] = column.at(i);
            let runs = column.runs(i);
            let canopy: Vec<&Run> = runs.iter().filter(|r| r.cell.kind == CANOPY).collect();
            if g.zone_at(x, z) != Some(forest) {
                assert!(canopy.is_empty(), "({x}, {z}): a canopy off the forest");
                edge[0] += usize::from(beside(x, z, false));
            } else if g.cleared(x, z) {
                assert!(
                    canopy.is_empty(),
                    "({x}, {z}): a canopy over a cleared floor"
                );
                cleared += 1;
            } else if let (Some(low), Some(high)) = (canopy.first(), canopy.last()) {
                let floor = g.height(x, z);
                let (low, high) = (i32::from(low.low), i32::from(high.high));
                assert!(low >= floor + 31 && high <= floor + 40, "({x}, {z})");
                over += 1;
                edge[1] += usize::from(beside(x, z, true));
            }
        }
    }
    assert!(
        over > 4_000 && edge[0] > 20 && edge[1] > 20 && cleared > 20,
        "{over} under the canopy, {edge:?} beside the zone line out and in, {cleared} cleared"
    );
}
