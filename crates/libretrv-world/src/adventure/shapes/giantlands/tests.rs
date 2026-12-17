//! The Sundered Uplands' own tests (design wg2 sections 6.3 and 9): the per-column rules of the
//! capture its fixture keeps (tests/fixtures/biome_acceptance/giantlands.yaml, `quick`), its
//! distributions in full mode, the corridors along zone borders, the arrival's plate, the lower
//! level in patches, and reads alone.

use std::collections::BTreeSet;

use super::{Giantlands, helix};
use crate::adventure::shapes::harness::fixture::PathRows;
use crate::adventure::shapes::harness::metrics::{self, Metrics};
use crate::adventure::shapes::harness::sample::{BLOCK_COLUMNS, Run, Sample, World};
use crate::adventure::shapes::harness::{self, Extra};
use crate::adventure::shapes::{Build, Family, GroundCtx, Level, Pad, Seeds, data};
use crate::adventure::tests::{ground, made_up_pads};
use crate::adventure::{AdventureGround, Profile};
use crate::block_kinds;
use crate::columns::COLUMN_EDGE;
use crate::worlds::Biome;

/// The layers' acceptance statistics (OBSERVED).
const FIXTURE: &str = include_str!("../../../../tests/fixtures/biome_acceptance/giantlands.yaml");

/// The bound `bound` (`max`, `min`, `within`) of the quick row `row`.
fn quick(row: &str, bound: &str) -> f64 {
    let fixture: serde_norway::Value = serde_norway::from_str(FIXTURE).unwrap();
    fixture["giantlands_01"]["quick"][row][bound]
        .as_f64()
        .unwrap_or_else(|| panic!("quick row {row} has no {bound}"))
}

/// Worlds whose recipes hold the Sundered Uplands: Uber 7's, which starts there, and Long Shade's.
const WORLDS: [(u8, u32); 2] = [(10, 7919), (15, 0xdead_beef)];

/// Whether the block column `(x, z)` lies in a Sundered Uplands zone.
fn uplands(g: &AdventureGround, x: i32, z: i32) -> bool {
    (g.zone_at(x, z)).is_some_and(|zone| g.recipe().zones[zone].biome == Biome::Giantlands)
}

/// Whether the block column `(x, z)` lies in a ramp's disc.
fn in_disc(g: &AdventureGround, x: i32, z: i32) -> bool {
    let ctx = GroundCtx::new(g, g.zone_at(x, z));
    helix::helix_at(&ctx, x, z).is_some_and(|helix| helix.disc(x, z))
}

/// Whether the block column `(x, z)` is one the quick rows leave out: in a ramp's disc or on the
/// spawn's plateau and its ramp.
fn excluded(g: &AdventureGround, x: i32, z: i32) -> bool {
    in_disc(g, x, z) || g.plateau_weight(x, z) < 1.0
}

/// The plate over a profile's floor: its lowest and highest `y`.
fn plate(profile: &Profile) -> Option<(i32, i32)> {
    profile.layers.levels().max_by_key(|&(_, high)| high)
}

/// The highest solid `y` of a profile.
fn top(profile: &Profile) -> i32 {
    (profile.layers.highest_add()).map_or(profile.height, |high| high.max(profile.height))
}

/// Up to `most` map columns wholly in Sundered Uplands zones, out from the spawn, each block
/// column 24 blocks or more from another zone (the warped outline), off the plateau.
fn interior(g: &AdventureGround, most: usize) -> Vec<[i32; 2]> {
    let [sx, sz] = g.spawn_column();
    let mut found = Vec::new();
    'rings: for ring in 1..=24 {
        for step in 0..8 * ring {
            let side = step / (2 * ring);
            let along = step % (2 * ring) - ring;
            let (i, j) = match side {
                0 => (along, -ring),
                1 => (ring, along),
                2 => (-along, ring),
                _ => (-ring, -along),
            };
            let origin = crate::columns::column_origin(sx + i * 80, sz + j * 80);
            let corners = [(0, 0), (15, 0), (0, 15), (15, 15), (8, 8)];
            let clear = corners.iter().all(|&(dx, dz)| {
                let (x, z) = (origin[0] + dx, origin[1] + dz);
                let ctx = GroundCtx::new(g, g.zone_at(x, z));
                uplands(g, x, z) && ctx.borders(x, z).warped_zone >= 24.0 && !excluded(g, x, z)
            });
            if clear {
                found.push(origin);
                if found.len() == most {
                    break 'rings;
                }
            }
        }
    }
    found
}

#[test]
fn the_uplands_keep_the_captures_rules_in_every_column() {
    // Two layers that never touch (no column solid from the floor through the gap, no floor at
    // the slab's height, no top in between), steps that are flats or plate edges, plates that
    // keep the capture's vertical rule, and each level's own plants and cells: giantlands stone
    // and its patches on the floor, grass on the plates.
    let upper: BTreeSet<(u16, u32)> = [(8, 11), (8, 13), (8, 12)].into();
    let floor_cells: BTreeSet<(u16, u32)> = [(3, 17), (51, 17), (3, 0)].into();
    let (mut columns, mut through, mut high_floor, mut between) = (0u32, 0u32, 0u32, 0u32);
    let (mut steps, mut middling, mut plates, mut ruled) = (0u32, 0u32, 0u32, 0u32);
    let (mut plants, mut own_plants, mut levels) = (0u32, 0u32, BTreeSet::new());
    for (tier, seed) in WORLDS {
        let g = ground(tier, seed);
        let origins = interior(&g, 6);
        assert!(
            origins.len() >= 4,
            "tier {tier}: {} map columns",
            origins.len()
        );
        for [ox, oz] in origins {
            let profiles: Vec<Profile> = (0..COLUMN_EDGE * COLUMN_EDGE)
                .map(|k| g.profile_alone(ox + k / COLUMN_EDGE, oz + k % COLUMN_EDGE))
                .collect();
            for (k, profile) in profiles.iter().enumerate() {
                columns += 1;
                let floor = profile.height;
                through += u32::from((80..=121).all(|y| y <= floor || profile.layers.in_add(y)));
                high_floor += u32::from(floor >= 100);
                between += u32::from((80..=119).contains(&top(profile)));
                if k % 16 < 15 {
                    let step = (top(profile) - top(&profiles[k + 1])).abs();
                    steps += 1;
                    middling += u32::from((2..=31).contains(&step));
                }
                let cell = |y: i32| (profile.cell(y).kind, profile.cell(y).data & 0x00FF_FFFF);
                assert!(floor_cells.contains(&cell(floor)), "{:?}", cell(floor));
                if let Some((low, high)) = plate(profile) {
                    assert_eq!(cell(high), (2, 9), "grass on the plate");
                    let thickness = high - low + 1;
                    plates += 1;
                    ruled += u32::from(low == 127 - thickness / 3);
                }
                let mut grown = |plant: Option<(libretrv_content::kiwi::Cell, _)>, up: bool| {
                    if let Some((cell, _)) = plant {
                        let kind = (cell.kind, cell.data & 0x00FF_FFFF);
                        plants += 1;
                        own_plants += u32::from(upper.contains(&kind) == up);
                        levels.insert(up);
                    }
                };
                grown(profile.plant, false);
                grown(profile.layers.upper_plant, true);
            }
        }
    }
    let pct = |n: u32, of: u32| 100.0 * f64::from(n) / f64::from(of.max(1));
    let rows = [
        ("solid_through_pct", pct(through, columns), "max"),
        ("floor_ge_100_pct", pct(high_floor, columns), "max"),
        ("top_80_119_pct", pct(between, columns), "max"),
        ("slope_2_31_pct", pct(middling, steps), "max"),
        ("vertical_rule_pct", pct(ruled, plates), "min"),
        ("plants_by_level_pct", pct(own_plants, plants), "min"),
    ];
    for (row, got, bound) in rows {
        let limit = quick(row, bound);
        let holds = if bound == "max" {
            got <= limit
        } else {
            got >= limit
        };
        assert!(holds, "{row}: {got:.3} against {bound} {limit}");
    }
    // The sample holds both levels, and plants on both.
    let covered = pct(plates, columns);
    assert!((30.0..=95.0).contains(&covered), "{covered:.1} % covered");
    assert_eq!(levels.len(), 2, "plants on both levels");
}

#[test]
fn no_plate_comes_within_four_blocks_of_another_zone() {
    // Along lines through each world: wherever the warped outline of another zone lies within
    // the fixture's reach of an Uplands column, the column holds no plate (an open corridor),
    // off the spawn's plateau.
    let within = quick("slab_near_zone_border", "within");
    let most = quick("slab_near_zone_border", "max");
    let (mut near, mut plated, mut far_plates) = (0u32, 0u32, 0u32);
    for (tier, seed) in WORLDS {
        let g = ground(tier, seed);
        let [sx, sz] = g.spawn_column();
        for line in (-1_200..=1_200).step_by(150) {
            for i in -1_200..=1_200 {
                for (x, z) in [(sx + i, sz + line), (sx + line, sz + i)] {
                    if !uplands(&g, x, z) || g.plateau_weight(x, z) < 1.0 {
                        continue;
                    }
                    let ctx = GroundCtx::new(&g, g.zone_at(x, z));
                    let border = ctx.borders(x, z).warped_zone;
                    let has_plate = g.levels_planned(x, z).upper.is_some();
                    if border < within {
                        near += 1;
                        plated += u32::from(has_plate);
                    } else {
                        far_plates += u32::from(has_plate);
                    }
                }
            }
        }
    }
    assert!(near >= 200 && far_plates >= 1_000, "{near} {far_plates}");
    assert!(f64::from(plated) <= most, "{plated} of {near} plated");
}

#[test]
fn the_arrival_stands_on_its_own_plate() {
    // Uber 7 starts in the Uplands: its spawn's shrine is an Upper pad at the arrival plate's top,
    // the plate levelled there over the shrine's footprint and thinning out over its ramp, sixty
    // blocks of air under it and the floor left where it lies.
    let g = ground(10, 7919).with_shrines(&made_up_pads());
    assert_eq!(g.plateau(), 132);
    let shrine = (g.shrines().iter())
        .find(|shrine| shrine.hex == g.spawn_hex())
        .expect("the spawn's shrine");
    assert_eq!((shrine.dungeon.floor(), shrine.level), (132, Level::Upper));
    let ([x0, z0], [x1, z1]) = shrine.dungeon.extent();
    let ramp = shrine.dungeon.ramp();
    for x in x0 - ramp..=x1 + ramp {
        for z in z0 - ramp..=z1 + ramp {
            let profile = g.profile_alone(x, z);
            let on = (x0..=x1).contains(&x) && (z0..=z1).contains(&z);
            let Some((low, high)) = plate(&profile) else {
                assert!(!on, "({x}, {z}): no plate on the footprint");
                continue;
            };
            if on {
                assert_eq!(high, 132, "({x}, {z}) on the footprint");
            }
            assert!(low >= 123 && high <= 136, "({x}, {z}): {low} to {high}");
            assert!(
                profile.height + 40 < low,
                "({x}, {z}): no tower from the floor"
            );
            assert_eq!(profile.height, g.levels_planned(x, z).base, "({x}, {z})");
        }
    }
    // Where the natural plate is another (a footprint reaching past the arrival's plate), the
    // floor's pad levels it at its top and eases back to it over the ramp.
    let row = &data::file(Family::Giantlands).rows["giantlands_01"];
    let seeds = Seeds {
        world: 1,
        zone: 2,
        key: 3,
        family: 4,
    };
    let biome = Biome::Giantlands.row();
    let build = Build {
        key: "giantlands_01",
        row,
        shared: None,
        biome,
        seeds,
        floor_capped: false,
    };
    let shape = Giantlands::new(&build).unwrap();
    let pad = |ease: f64| {
        Some(Pad {
            level: Level::Upper,
            y: 132,
            ease,
            floor: 60,
        })
    };
    assert_eq!(shape.plate(3, None), Some((126, 128)), "the natural plate");
    assert_eq!(shape.plate(0, None), None);
    assert_eq!(
        shape.plate(3, pad(1.0)),
        Some((125, 132)),
        "on the footprint"
    );
    assert_eq!(shape.plate(0, pad(1.0)), Some((125, 132)));
    assert_eq!(
        shape.plate(3, pad(0.5)),
        Some((125, 130)),
        "halfway: 6 thick"
    );
    assert_eq!(shape.plate(0, pad(0.05)), None, "the ramp's end");
}

#[test]
fn the_lower_level_shows_in_patches() {
    // Over the Uplands of three worlds, read 8 blocks apart: a third of the columns open to the
    // sky on the floor, the rest under a plate some sixty blocks over it (OBSERVED 34 % open, a
    // gap of 64 at the median), the floor's stone never another biome's surface.
    let stone = Biome::Giantlands.row().ground.stone;
    for seed in [0, 77, 0xdead_beef] {
        let g = ground(15, seed);
        let (mut open, mut covered, mut gaps) = (0u32, 0u32, Vec::new());
        for x in (-1_600..=1_600).step_by(8) {
            for z in (-1_600..=1_600).step_by(8) {
                if !uplands(&g, x, z) || excluded(&g, x, z) {
                    if g.surface(x, z) == stone {
                        let zone = g.zone_at(x, z).unwrap();
                        assert!(g.recipe().zones[zone].biome.row().two_levels, "({x}, {z})");
                    }
                    continue;
                }
                let profile = g.profile_alone(x, z);
                match plate(&profile) {
                    Some((low, _)) => {
                        covered += 1;
                        gaps.push(low - profile.height - 1);
                    }
                    None => open += 1,
                }
            }
        }
        let share = f64::from(open) / f64::from(open + covered).max(1.0);
        assert!(
            open + covered >= 2_000,
            "seed {seed:#x}: {}",
            open + covered
        );
        assert!(
            (0.2..=0.5).contains(&share),
            "seed {seed:#x}: {share:.2} open"
        );
        gaps.sort_unstable();
        let median = gaps[gaps.len() / 2];
        assert!((54..=74).contains(&median), "seed {seed:#x}: gap {median}");
    }
}

#[test]
fn a_cell_read_alone_matches_its_column_on_the_plates() {
    // Map columns under plates with plants on both levels: every cell from under the floor to
    // over the plates, read alone on a ground of its own, is its column's.
    let (alone, made) = (ground(10, 7919), ground(10, 7919));
    let origins = interior(&made, 2);
    assert_eq!(origins.len(), 2);
    let (mut slab_cells, mut upper_plants) = (0, 0);
    for origin in origins {
        let column = made.column(origin).unwrap();
        for lx in 0..16 {
            for lz in 0..16 {
                let (x, z) = (origin[0] + lx, origin[1] + lz);
                let held = |y: i32| {
                    let (lx, y, lz) = (lx as usize, y as usize, lz as usize);
                    column.cell(lx, y, lz).unwrap_or(crate::columns::AIR_CELL)
                };
                let height = made.height(x, z);
                for y in height - 4..=140 {
                    assert_eq!(alone.cell(x, y, z), held(y), "({x}, {y}, {z})");
                }
                if let Some(upper) = made.levels(x, z).upper {
                    slab_cells += 1;
                    upper_plants += i32::from(held(upper + 1).kind == 8);
                }
            }
        }
    }
    assert!(
        slab_cells > 100 && upper_plants > 0,
        "{slab_cells} {upper_plants}"
    );
}

/// The fixture's metrics the generic ones leave out (design wg2 6.2), as the layers survey's
/// scripts measure the capture: the quick rows' per-column rules, the plates' thicknesses and
/// their mean in from the plate edges (basic.py, quick.py), and the few values of the toolkit's
/// lists the full rows name.
struct Uplands;

/// Kinds the layers survey leaves out of the ground: glass, trees, prefabs, glows, updrafts.
const NOT_GROUND: [u16; 7] = [18, 21, 23, 54, 55, 56, 159];

/// Where a plate's bottom lies for its thickness `T`: `MID - floor(T / 3)` (OBSERVED).
const MID: i32 = 127;

/// The distances in from a plate edge the fixture's `edge_profile_t` reads, in blocks.
const EDGE_AT: [i32; 5] = [1, 4, 8, 12, 16];

/// A block column as the layers survey reads it: its ground runs (touching runs merged), the
/// floor (the run on the bedrock) and the top run over the floor.
struct Read {
    runs: Vec<[i32; 2]>,
    floor: Option<i32>,
    top: Option<[i32; 2]>,
}

impl Read {
    fn of(runs: &[Run]) -> Self {
        let mut merged: Vec<[i32; 2]> = Vec::new();
        let ground = |run: &&Run| {
            block_kinds::collides(run.cell.kind) && !NOT_GROUND.contains(&run.cell.kind)
        };
        for run in runs.iter().filter(ground) {
            let (low, high) = (i32::from(run.low), i32::from(run.high));
            match merged.last_mut() {
                Some(last) if last[1] + 1 == low => last[1] = high,
                _ => merged.push([low, high]),
            }
        }
        let floor = merged.first().filter(|run| run[0] <= 2).map(|run| run[1]);
        let over = usize::from(floor.is_some());
        let top = merged.get(over..).and_then(<[_]>::last).copied();
        Self {
            runs: merged,
            floor,
            top,
        }
    }

    /// The plate over the floor (masks.py's slab, its floor under y 100, a gap of 12 or more
    /// under the plate): its bottom and top.
    fn plate(&self) -> Option<[i32; 2]> {
        let (floor, top) = (self.floor?, self.top?);
        (floor < 100 && top[0] >= 100 && top[0] - floor > 12).then_some(top)
    }

    /// Whether masks.py counts it a slab column: under a plate, or its floor at the plates.
    fn slab(&self) -> bool {
        self.plate().is_some() || self.floor.is_some_and(|floor| floor >= 100)
    }

    fn surface(&self) -> Option<i32> {
        self.runs.last().map(|run| run[1])
    }
}

/// What the quick rows' rules read besides the cells: the reach of `slab_near_zone_border` and
/// each level's own plants.
#[derive(Clone, Copy)]
struct Rules<'a> {
    within: f64,
    upper: &'a BTreeSet<(u16, u32)>,
    lower: &'a BTreeSet<(u16, u32)>,
}

/// The counts of [`Uplands`]' metrics.
#[derive(Default)]
struct Tally {
    columns: u64,
    through: u64,
    far: u64,
    far_between: u64,
    far_high_floor: u64,
    near_plated: u64,
    plates: u64,
    ruled: u64,
    thickness: [u64; 6],
    edge: [(u64, u64); EDGE_AT.len()],
    plants: u64,
    own_plants: u64,
}

impl Tally {
    fn add(&mut self, other: &Self) {
        self.columns += other.columns;
        self.through += other.through;
        self.far += other.far;
        self.far_between += other.far_between;
        self.far_high_floor += other.far_high_floor;
        self.near_plated += other.near_plated;
        self.plates += other.plates;
        self.ruled += other.ruled;
        for (a, b) in self.thickness.iter_mut().zip(other.thickness) {
            *a += b;
        }
        for (a, b) in self.edge.iter_mut().zip(other.edge) {
            a.0 += b.0;
            a.1 += b.1;
        }
        self.plants += other.plants;
        self.own_plants += other.own_plants;
    }

    /// One sampled world's counts.
    fn of(world: &World, path: &str, rules: Rules<'_>) -> Self {
        let g = &world.ground;
        let ctx = GroundCtx::new(g, None);
        let ours = |x: i32, z: i32| {
            (g.zone_at(x, z)).is_some_and(|zone| {
                g.recipe().zones[zone].biome_path().rsplit('/').next() == Some(path)
            })
        };
        // A raster over the sample's box, as extract.py and masks.py make it: per block column
        // whether it is the path's and open (the plate edges' distances start there), and the
        // counted plate columns' thicknesses.
        let x0 = world.columns.iter().map(|c| c.origin[0]).min().unwrap_or(0);
        let z0 = world.columns.iter().map(|c| c.origin[1]).min().unwrap_or(0);
        let w = world.columns.iter().map(|c| c.origin[0]).max().unwrap_or(0) - x0 + 16;
        let h = world.columns.iter().map(|c| c.origin[1]).max().unwrap_or(0) - z0 + 16;
        // The box's sides are a few thousand blocks at most: the conversions are exact.
        let (wu, hu) = (w as usize, h as usize);
        let mut open = vec![false; wu * hu];
        let mut counted: Vec<(usize, i32)> = Vec::new();
        let mut tally = Self::default();
        for column in &world.columns {
            for i in 0..BLOCK_COLUMNS {
                let [x, z] = column.at(i);
                let j = (z - z0) as usize * wu + (x - x0) as usize;
                let read = Read::of(column.runs(i));
                if !column.own[i] {
                    open[j] = ours(x, z) && !read.slab();
                    continue;
                }
                open[j] = !read.slab();
                tally.column(&ctx, [x, z], &read, column.runs(i), rules);
                if let Some([bottom, top]) = read.plate() {
                    counted.push((j, top - bottom + 1));
                }
            }
        }
        let inside = chamfer(wu, hu, &open);
        for (j, thickness) in counted {
            // Chamfer units of a third of a block, a few thousand at most: exact.
            let d = (f64::from(inside[j]) / 3.0).round() as i32;
            if let Some(k) = EDGE_AT.iter().position(|&at| at == d) {
                tally.edge[k].0 += thickness as u64;
                tally.edge[k].1 += 1;
            }
        }
        tally
    }

    /// One counted block column at `[x, z]`, read as `read` from its cells' `runs`.
    fn column(
        &mut self,
        ctx: &GroundCtx<'_>,
        [x, z]: [i32; 2],
        read: &Read,
        runs: &[Run],
        rules: Rules<'_>,
    ) {
        let Rules {
            within,
            upper,
            lower,
        } = rules;
        self.columns += 1;
        let border = ctx.borders(x, z).warped_zone;
        self.through += u64::from(read.runs.iter().any(|run| run[0] <= 80 && run[1] >= 121));
        if border >= 24.0 {
            self.far += 1;
            self.far_between += u64::from(read.surface().is_some_and(|y| (80..=119).contains(&y)));
            self.far_high_floor += u64::from(read.floor.is_some_and(|floor| floor >= 100));
        }
        let plated = read.top.is_some_and(|top| top[1] >= 100);
        self.near_plated += u64::from(border < within && plated);
        if let Some([bottom, top]) = read.plate() {
            let thickness = top - bottom + 1;
            self.plates += 1;
            self.ruled += u64::from(bottom == MID - thickness / 3);
            // T 1, 2, 3, 4, 5-8, 9 and more: within 1 to 15, so the conversion is exact.
            let bin = match thickness {
                1..=4 => thickness - 1,
                5..=8 => 4,
                _ => 5,
            };
            self.thickness[bin as usize] += 1;
        }
        // A plant on the floor is the lower level's, one on the plate the upper's.
        for run in runs.iter().filter(|run| run.low == run.high) {
            let kind = (run.cell.kind, run.value());
            if !upper.contains(&kind) && !lower.contains(&kind) {
                continue;
            }
            let on = i32::from(run.low) - 1;
            let level = if read.floor == Some(on) {
                lower
            } else if read.plate().is_some_and(|plate| plate[1] == on) {
                upper
            } else {
                continue;
            };
            self.plants += 1;
            self.own_plants += u64::from(level.contains(&kind));
        }
    }
}

/// The 3-4 chamfer distance (thirds of a block) of each cell of a `w` by `h` raster from the
/// nearest cell where `from` holds (img.py's).
fn chamfer(w: usize, h: usize, from: &[bool]) -> Vec<i32> {
    const FAR: i32 = 1 << 29;
    let mut d: Vec<i32> = from.iter().map(|&s| if s { 0 } else { FAR }).collect();
    let relax = |d: &mut Vec<i32>, j: usize, k: usize, step: i32| {
        if d[k] + step < d[j] {
            d[j] = d[k] + step;
        }
    };
    for z in 0..h {
        for x in 0..w {
            let j = z * w + x;
            if x > 0 {
                relax(&mut d, j, j - 1, 3);
            }
            if z > 0 {
                relax(&mut d, j, j - w, 3);
                if x > 0 {
                    relax(&mut d, j, j - w - 1, 4);
                }
                if x + 1 < w {
                    relax(&mut d, j, j - w + 1, 4);
                }
            }
        }
    }
    for z in (0..h).rev() {
        for x in (0..w).rev() {
            let j = z * w + x;
            if x + 1 < w {
                relax(&mut d, j, j + 1, 3);
            }
            if z + 1 < h {
                relax(&mut d, j, j + w, 3);
                if x > 0 {
                    relax(&mut d, j, j + w - 1, 4);
                }
                if x + 1 < w {
                    relax(&mut d, j, j + w + 1, 4);
                }
            }
        }
    }
    d
}

impl Extra for Uplands {
    fn excludes(&self, name: &str, ground: &AdventureGround, x: i32, z: i32) -> Option<bool> {
        (name == "ramp_discs").then(|| in_disc(ground, x, z))
    }

    fn metrics(&self, sample: &Sample, rows: &PathRows) -> Metrics {
        let row = &data::file(Family::Giantlands).rows[sample.path.as_str()];
        let plants = row.plants.as_ref().expect("the Uplands' plants by level");
        let kinds = |list: &[crate::adventure::Plant]| -> BTreeSet<(u16, u32)> {
            list.iter().map(|plant| (plant.kind, plant.value)).collect()
        };
        let (upper, lower) = (kinds(&plants.upper), kinds(&plants.lower));
        let rules = Rules {
            within: (rows.quick.get("slab_near_zone_border"))
                .and_then(|row| row.within)
                .expect("slab_near_zone_border's reach"),
            upper: &upper,
            lower: &lower,
        };
        let mut tally = Tally::default();
        std::thread::scope(|scope| {
            let worlds: Vec<_> = (sample.worlds.iter())
                .map(|world| scope.spawn(move || Tally::of(world, &sample.path, rules)))
                .collect();
            for world in worlds {
                tally.add(&world.join().expect("a world's tally"));
            }
        });
        let pct = |n: u64, of: u64| 100.0 * n as f64 / of.max(1) as f64;
        let generic = metrics::ground(&sample.columns());
        let pick = |name: &str, at: &[usize]| -> Vec<f64> {
            let all = generic.get(name).unwrap_or(&[]);
            at.iter().filter_map(|&i| all.get(i).copied()).collect()
        };
        let mut m = Metrics::default();
        m.set("solid_through_pct", [pct(tally.through, tally.columns)]);
        m.set("top_80_119_pct", [pct(tally.far_between, tally.far)]);
        m.set("floor_ge_100_pct", [pct(tally.far_high_floor, tally.far)]);
        m.set(
            "slope_2_31_pct",
            [pick("slope_bins", &[2, 3, 4, 5, 6, 7]).iter().sum::<f64>()],
        );
        m.set("vertical_rule_pct", [pct(tally.ruled, tally.plates)]);
        // A count: no plate column within the reach.
        m.set("slab_near_zone_border", [tally.near_plated as f64]);
        m.set("plants_by_level_pct", [pct(tally.own_plants, tally.plants)]);
        let shares = tally.thickness.map(|n| pct(n, tally.plates));
        m.set("t_share", shares.to_vec());
        let edge = tally.edge.map(|(sum, n)| sum as f64 / n.max(1) as f64);
        m.set("edge_profile_t", edge.to_vec());
        m.set("gap_bins_32_64", pick("gap_bins", &[5, 6]));
        m.set("slope_bins_0_1_32", pick("slope_bins", &[0, 1, 8]));
        m.set("surface_q_10_50_90", pick("surface_q", &[3, 5, 7]));
        m
    }
}

#[test]
fn the_uplands_match_the_capture_in_full() {
    // Full mode only (design wg2 6.1): every row of the fixture on the full sample, the quick
    // rows' rules over it too. In quick mode the quick rows are
    // the_uplands_keep_the_captures_rules_in_every_column's.
    if harness::sample::Mode::from_env() == harness::sample::Mode::Full {
        harness::check("giantlands", &Uplands);
    }
}
