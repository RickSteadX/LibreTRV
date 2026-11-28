//! The ramps' tests (design wg2 section 4 and 6.4), against
//! tests/fixtures/biome_acceptance/giantlands-connectors.yaml. They read the ground as players get
//! it, the ramps standing in the layers' shaft and meeting their plates.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use super::*;
use crate::adventure::tests::ground;
use crate::adventure::{AdventureGround, ORE_KIND};

const FIXTURE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/biome_acceptance/giantlands-connectors.yaml"
));

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fixture {
    giantlands_01: Acceptance,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Acceptance {
    status: String,
    quick: Quick,
    full: Full,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Quick {
    world: World,
    head: Row,
    slab_free_within: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct World {
    tier: u8,
    seed: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Full {
    tiers: Vec<u8>,
    seeds: u32,
    rows: BTreeMap<String, Row>,
}

/// A statistic: its official value or values at the points `at`, and its band.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    #[serde(default)]
    at: Vec<f64>,
    official: Values,
    min: Option<Values>,
    max: Option<Values>,
    tol: Option<Values>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Values {
    One(f64),
    Many(Vec<Option<f64>>),
}

impl Values {
    /// Its value at the `i`th point: the one for all, or the list's.
    fn at(&self, i: usize) -> Option<f64> {
        match self {
            Self::One(value) => Some(*value),
            Self::Many(list) => list.get(i).copied().flatten(),
        }
    }
}

impl Row {
    /// What is wrong with `got`, its value at each point.
    fn misses(&self, name: &str, got: &[f64]) -> Vec<String> {
        let mut misses = Vec::new();
        for (i, &value) in got.iter().enumerate() {
            let official = self.official.at(i).unwrap_or(f64::NAN);
            let bound = |values: &Option<Values>| values.as_ref().and_then(|v| v.at(i));
            let low = bound(&self.min).unwrap_or(f64::NEG_INFINITY);
            let high = bound(&self.max).unwrap_or(f64::INFINITY);
            let tol = bound(&self.tol).unwrap_or(f64::INFINITY);
            if !(value >= low && value <= high && (value - official).abs() <= tol) {
                misses.push(format!("{name}[{i}] = {value:.3}, official {official}"));
            }
        }
        misses
    }
}

fn fixture() -> Acceptance {
    let fixture: Fixture = serde_norway::from_str(FIXTURE).expect("the connectors fixture reads");
    assert_eq!(fixture.giantlands_01.status, "active");
    fixture.giantlands_01
}

fn giantlands(g: &AdventureGround, x: i32, z: i32) -> bool {
    g.zone_at(x, z)
        .is_some_and(|zone| g.recipe().zones[zone].biome == Biome::Giantlands)
}

/// The starting hexes' sites and centres, where shrines stand.
fn shrine_points(g: &AdventureGround) -> Vec<[f64; 2]> {
    (g.recipe().zones.iter())
        .filter(|zone| zone.role == ZoneRole::Start && zone.rule.placement == Placement::Fixed)
        .flat_map(|zone| {
            let hex = Hex::new(zone.rule.a, zone.rule.b);
            [g.layout.site(hex), hex.centre(g.layout.hex_size())]
        })
        .map(|point| point.map(f64::from))
        .collect()
}

/// The distance from `point` to the cell `cell`'s square.
fn distance_to_cell(point: [f64; 2], cell: [i32; 2]) -> f64 {
    let gap = |axis: usize| {
        let low = f64::from(cell[axis] * CELL);
        (low - point[axis])
            .max(point[axis] - low - f64::from(CELL))
            .max(0.0)
    };
    gap(0).hypot(gap(1))
}

/// The block columns of the cell `cell`, as the ground's map columns hold them: each column's
/// height and its cells from the height up to `top`.
fn columns_of(g: &AdventureGround, cell: [i32; 2], top: i32) -> Vec<([i32; 2], i32, Vec<Cell>)> {
    let mut out = Vec::new();
    for ox in (0..CELL).step_by(16) {
        for oz in (0..CELL).step_by(16) {
            let origin = [cell[0] * CELL + ox, cell[1] * CELL + oz];
            let column = g.column(origin).expect("a map column");
            for lx in 0..16 {
                for lz in 0..16 {
                    let (x, z) = (origin[0] + lx, origin[1] + lz);
                    let height = g.height(x, z);
                    let cells = (height..=top)
                        .map(|y| {
                            let (lx, y, lz) = (lx as usize, y as usize, lz as usize);
                            column.cell(lx, y, lz).unwrap_or(crate::columns::AIR_CELL)
                        })
                        .collect();
                    out.push(([x, z], height, cells));
                }
            }
        }
    }
    out
}

/// Whether a cell is ground a player stands on: not air, water or a plant.
fn walked(cell: Cell) -> bool {
    ![0, 8, 9, 19, 34, 63, 106].contains(&cell.kind)
}

#[test]
fn each_giantlands_cell_holds_one_ramp_from_its_floor_to_its_slab() {
    let quick = fixture().quick;
    let g = ground(quick.world.tier, quick.world.seed);
    let ctx = GroundCtx::new(&g, None);
    let spawn = g.spawn;
    let shrines = shrine_points(&g);
    let [sx, sz] = g.spawn_column();
    let home = [sx.div_euclid(CELL), sz.div_euclid(CELL)];
    // The cells round the spawn: a ramp stands wholly in its cell, in giantlands, off the
    // plateau; a cell wholly giantlands and clear of the plateau and the shrines holds one.
    let mut clear = Vec::new();
    for i in -5..=5 {
        for j in -5..=5 {
            let cell = [home[0] + i, home[1] + j];
            let helix = helix_of_cell(&ctx, cell);
            if let Some(helix) = helix {
                let reach = helix.radius + DISC;
                let [cx, cz] = helix.centre;
                for (axis, centre) in [cx, cz].into_iter().enumerate() {
                    let low = f64::from(cell[axis] * CELL);
                    assert!(centre - reach >= low && centre + reach <= low + f64::from(CELL));
                }
                assert!(
                    (cx - spawn[0]).hypot(cz - spawn[1]) > reach + PLATEAU_RADIUS + PLATEAU_RAMP
                );
                let (x0, z0) = ((cx - reach).floor() as i32, (cz - reach).floor() as i32);
                for x in x0..=x0 + 2 * reach.ceil() as i32 {
                    for z in z0..=z0 + 2 * reach.ceil() as i32 {
                        assert!(!helix.disc(x, z) || giantlands(&g, x, z), "({x}, {z})");
                    }
                }
            }
            let whole = (0..=CELL).step_by(8).all(|dx| {
                (0..=CELL).step_by(8).all(|dz| {
                    giantlands(
                        &g,
                        cell[0] * CELL + dx.min(127),
                        cell[1] * CELL + dz.min(127),
                    )
                })
            });
            let off = distance_to_cell(spawn, cell) > PLATEAU_RADIUS + PLATEAU_RAMP
                && (shrines.iter()).all(|&point| distance_to_cell(point, cell) > SHRINE_CLEAR);
            if whole && off {
                let helix = helix.unwrap_or_else(|| panic!("cell {cell:?} holds no ramp"));
                clear.push((distance_to_cell(spawn, cell), cell, helix));
            }
        }
    }
    assert!(clear.len() >= 3, "{} clear giantlands cells", clear.len());
    // The nearest such cell's columns: outside the disc nothing is solid from the floor to the
    // slab; inside the shaft the only ground over the floor is the treads, and they climb from
    // the floor to the head, one piece.
    let (_, cell, helix) = *clear.iter().min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
    let inside = helix.radius - quick.slab_free_within;
    let (mut head, mut treads, mut feet) = (0, BTreeSet::new(), Vec::new());
    for ([x, z], height, cells) in columns_of(&g, cell, 150) {
        let ground = |y: i32| walked(cells[(y - height) as usize]);
        if !helix.disc(x, z) {
            assert!(!(80..=121).all(ground), "({x}, {z}) solid floor to slab");
            continue;
        }
        let runs = helix.treads(x, z, height);
        let tread = |y: i32| {
            runs.iter()
                .flatten()
                .any(|&(low, high)| (low..=high).contains(&y))
        };
        if helix.distance(x, z) <= inside {
            // Ore stands on the floor and in the treads alike.
            let ore = |y: i32| cells[(y - height) as usize].kind == ORE_KIND;
            for y in (height + 1..=150).filter(|&y| !ore(y)) {
                assert_eq!(
                    ground(y),
                    tread(y),
                    "({x}, {y}, {z}): only treads in the shaft"
                );
            }
            if helix.distance(x, z) >= 1.5 {
                head = head.max(runs.iter().flatten().map(|run| run.1).max().unwrap_or(0));
            }
        }
        for y in (height + 1..=121).filter(|&y| ground(y)) {
            treads.insert([x, y, z]);
            if y == height + 1 {
                feet.push([x, y, z]);
            }
        }
    }
    let misses = quick.head.misses("head", &[f64::from(head)]);
    assert!(misses.is_empty(), "{misses:?}");
    // From the cells on the floor, through touching tread cells, up to the slab's band.
    let mut reached: BTreeSet<[i32; 3]> = feet.iter().copied().collect();
    let mut stack = feet;
    while let Some([x, y, z]) = stack.pop() {
        for (dx, dy, dz) in
            (-1..=1).flat_map(|a| (-1..=1).flat_map(move |b| (-1..=1).map(move |c| (a, b, c))))
        {
            let next = [x + dx, y + dy, z + dz];
            if treads.contains(&next) && reached.insert(next) {
                stack.push(next);
            }
        }
    }
    let top = reached.iter().map(|cell| cell[1]).max().unwrap_or(0);
    assert_eq!(top, 121, "the treads climb from the floor to y {top} only");
}

#[test]
fn lots_keep_off_the_ramps() {
    let quick = fixture().quick;
    let g = ground(quick.world.tier, quick.world.seed).with_lots(crate::data::Data::builtin());
    let ctx = GroundCtx::new(&g, None);
    let mut beside = 0;
    for plot in g.plots() {
        let [x, z] = plot.origin;
        assert!(
            !reserved(&ctx, [x, z], [x + 15, z + 15]),
            "{plot:?} on a ramp's disc"
        );
        beside += usize::from(reserved(&ctx, [x - 16, z - 16], [x + 31, z + 31]));
    }
    assert!(beside > 0, "no lot beside a ramp: the test sees nothing");
}

/// A block column round a ramp: where it lies, its distance from the axis, its tread runs and its
/// upper level's top.
struct Around {
    at: [i32; 2],
    r: f64,
    runs: [Option<(i32, i32)>; 3],
    upper: Option<i32>,
}

/// The connector statistics of the ramps of some worlds, as the toolkit's connectors.py measures
/// the official ones, from the ramps placed and the columns in their discs.
#[derive(Default)]
struct Connectors {
    columns: f64,
    full_cells: usize,
    full_with_one: usize,
    max_per_cell: usize,
    centres: Vec<[f64; 2]>,
    nearest: Vec<f64>,
    rmax: Vec<f64>,
    twist: Vec<f64>,
    right: usize,
    tops: Vec<f64>,
    thick: BTreeMap<i32, usize>,
    walls: Vec<f64>,
    axis: Vec<f64>,
    head_slab: Vec<bool>,
}

impl Connectors {
    /// Adds the ramps of `g`'s cells within `span` cells of its spawn.
    fn add(&mut self, g: &AdventureGround, span: i32) {
        let ctx = GroundCtx::new(g, None);
        let [sx, sz] = g.spawn_column();
        let mut helices = Vec::new();
        for i in sx.div_euclid(CELL) - span..=sx.div_euclid(CELL) + span {
            for j in sz.div_euclid(CELL) - span..=sz.div_euclid(CELL) + span {
                let points = (0..CELL)
                    .step_by(4)
                    .flat_map(|dx| (0..CELL).step_by(4).map(move |dz| (dx, dz)));
                let held = points
                    .filter(|&(dx, dz)| giantlands(g, i * CELL + dx, j * CELL + dz))
                    .count();
                let share = held as f64 / 1024.0;
                self.columns += share * f64::from(CELL * CELL);
                let helix = helix_of_cell(&ctx, [i, j]);
                if share >= 0.95 {
                    self.full_cells += 1;
                    self.full_with_one += usize::from(helix.is_some());
                }
                helices.extend(helix);
            }
        }
        let mut per_cell = BTreeMap::new();
        for helix in &helices {
            let cell = helix.centre.map(|v| (v / f64::from(CELL)).floor() as i32);
            *per_cell.entry(cell).or_insert(0) += 1;
            self.centres
                .push(helix.centre.map(|v| v.rem_euclid(f64::from(CELL))));
            self.measure(g, helix);
        }
        let most = per_cell.into_values().max().unwrap_or(0);
        self.max_per_cell = self.max_per_cell.max(most);
        if helices.len() >= 5 {
            for a in &helices {
                let near = (helices.iter())
                    .filter(|b| b.centre != a.centre)
                    .map(|b| (a.centre[0] - b.centre[0]).hypot(a.centre[1] - b.centre[1]));
                self.nearest.push(near.fold(f64::INFINITY, f64::min));
            }
        }
    }

    /// A ramp's own statistics from the columns round it.
    fn measure(&mut self, g: &AdventureGround, helix: &Helix) {
        let [cx, cz] = helix.centre.map(|v| v.floor() as i32);
        let columns: Vec<Around> = (cx - 22..=cx + 22)
            .flat_map(|x| (cz - 22..=cz + 22).map(move |z| (x, z)))
            .map(|(x, z)| Around {
                at: [x, z],
                r: helix.distance(x, z),
                runs: helix.treads(x, z, g.height(x, z)),
                upper: g.levels(x, z).upper,
            })
            .collect();
        let rmax = (columns.iter())
            .filter(|column| column.runs.iter().any(Option::is_some))
            .map(|column| column.r)
            .fold(0.0, f64::max);
        self.rmax.push(rmax);
        self.twist.push(helix.twist);
        self.right += usize::from(helix.hand == 1);
        let angle = |[x, z]: [i32; 2]| {
            let [dx, dz] = helix.offset(x, z);
            detmath::atan2(dz, dx).to_degrees()
        };
        let (mut top, mut walls, mut axis) = (0, BTreeMap::new(), (0, 0));
        for &Around { at, r, runs, upper } in &columns {
            let runs = runs.iter().flatten();
            if (1.5..=rmax - 2.0).contains(&r) {
                let high = runs
                    .clone()
                    .filter(|run| run.0 >= 100 && run.1 >= 110)
                    .map(|run| run.1);
                top = top.max(high.max().unwrap_or(0));
            }
            if (3.0..=rmax - 4.0).contains(&r) {
                for &(low, high) in runs.clone().filter(|run| run.0 > 80 && run.1 < 121) {
                    *self.thick.entry(high - low + 1).or_default() += 1;
                }
            }
            let tread_wall = runs
                .clone()
                .any(|&(low, high)| (100..=127).contains(&low) && high >= 128);
            if upper.is_some_and(|top| top >= 128) || tread_wall {
                // Ten-degree bins: the conversion is exact.
                let bin = ((angle(at) + 180.0) / 10.0).floor() as i32;
                let wall = walls.entry(bin).or_insert(f64::INFINITY);
                *wall = f64::min(*wall, r);
            }
            if r < 1.0 {
                axis.1 += 38;
                axis.0 += runs
                    .map(|&(low, high)| (high.min(119) - low.max(82) + 1).max(0))
                    .sum::<i32>();
            }
        }
        self.tops.push(f64::from(top));
        let mut walls: Vec<f64> = walls.into_values().collect();
        walls.sort_by(f64::total_cmp);
        if !walls.is_empty() {
            self.walls.push(walls[walls.len() / 2] - rmax);
        }
        if axis.1 > 0 {
            self.axis.push(f64::from(axis.0) / f64::from(axis.1));
        }
        // Where the tread reaches y 128, the plates beyond the rim.
        let head = f64::from(helix.hand) * helix.twist * (128.0 - helix.phase);
        let near_head =
            |at: [i32; 2]| ((angle(at) - head).rem_euclid(360.0) + 180.0).rem_euclid(360.0) - 180.0;
        let beyond: Vec<bool> = (columns.iter())
            .filter(|column| {
                (rmax + 1.0..=rmax + 5.0).contains(&column.r) && near_head(column.at).abs() < 25.0
            })
            .map(|column| column.upper.is_some_and(|top| top >= 124))
            .collect();
        if !beyond.is_empty() {
            let slab = beyond.iter().filter(|&&slab| slab).count();
            self.head_slab.push(2 * slab >= beyond.len());
        }
    }

    /// The statistic `name` at the points `at`.
    fn get(&self, name: &str, at: &[f64]) -> Vec<f64> {
        let quantiles = |values: &[f64]| {
            let mut sorted = values.to_vec();
            sorted.sort_by(f64::total_cmp);
            // connectors.py's: the value at int(p * (n - 1)).
            at.iter()
                .map(|&p| {
                    sorted
                        .get((p * (sorted.len() - 1) as f64) as usize)
                        .copied()
                        .unwrap_or(f64::NAN)
                })
                .collect::<Vec<f64>>()
        };
        let share = |n: usize, of: usize| n as f64 / of as f64;
        let mean = |values: &[f64]| values.iter().sum::<f64>() / values.len() as f64;
        let mode = || {
            let mut counts = BTreeMap::new();
            for &top in &self.tops {
                *counts.entry(top as i32).or_insert(0) += 1;
            }
            counts
                .into_iter()
                .max_by_key(|&(top, n)| (n, -top))
                .unwrap_or((0, 0))
        };
        let thick: usize = self.thick.values().sum();
        match name {
            "cols_per_helix" => vec![self.columns / self.rmax.len() as f64],
            "full_cells_one_share" => vec![share(self.full_with_one, self.full_cells)],
            "max_per_cell" => vec![self.max_per_cell as f64],
            "cell_local_x" => quantiles(&self.centres.iter().map(|c| c[0]).collect::<Vec<_>>()),
            "cell_local_z" => quantiles(&self.centres.iter().map(|c| c[1]).collect::<Vec<_>>()),
            "nn_q" => quantiles(&self.nearest),
            "rmax_q" => quantiles(&self.rmax),
            "twist_abs_q" => quantiles(&self.twist),
            "right_hand_share" => vec![share(self.right, self.rmax.len())],
            "top_mode" => vec![f64::from(mode().0)],
            "top_at_mode_share" => vec![share(mode().1, self.tops.len())],
            "top_q" => quantiles(&self.tops),
            "thickness_mid_pct" => at
                .iter()
                .map(|&t| 100.0 * share(self.thick.get(&(t as i32)).copied().unwrap_or(0), thick))
                .collect(),
            "wall_minus_rmax_q" => quantiles(&self.walls),
            "axis_fill_mean" => vec![mean(&self.axis)],
            "head_meets_slab_share" => {
                vec![share(
                    self.head_slab.iter().filter(|&&slab| slab).count(),
                    self.head_slab.len(),
                )]
            }
            other => panic!("no statistic {other}"),
        }
    }
}

#[test]
fn the_ramps_match_the_official_ones() {
    // Full mode only (design wg2 6.1): a few thousand map columns' worth of ramps.
    if std::env::var_os("TRV_BIOME_FULL").is_none() {
        return;
    }
    let full = fixture().full;
    let mut connectors = Connectors::default();
    for k in 0..full.seeds {
        // The toolkit's trvd seeds, the tiers in turn.
        let tier = full.tiers[k as usize % full.tiers.len()];
        connectors.add(&ground(tier, (7919 * (k + 1)) ^ 0x5EED_0000), 12);
    }
    let mut misses = Vec::new();
    for (name, row) in &full.rows {
        let got = connectors.get(name, &row.at);
        println!("{name:22} {got:.2?}");
        misses.extend(row.misses(name, &got));
    }
    assert!(misses.is_empty(), "{misses:#?}");
}
