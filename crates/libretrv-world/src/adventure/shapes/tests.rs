use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock};

use super::toolbox::fbm::fbm;
use super::*;
use crate::adventure::tests::{ground, made_up_kits, made_up_pads};
use crate::adventure::{AdventureGround, DRY, Natural, ORE_KIND, PLANT_BODY, SHORE_BLEND, Wet};

/// The made-up two-level shape's slab: its lowest and highest `y`.
const SLAB: [i32; 2] = [125, 130];

/// Its upper level's plants, on half its tops.
static UPPER: LazyLock<Vec<Plant>> = LazyLock::new(|| {
    vec![Plant {
        kind: 8,
        value: 11,
        share: 0.5,
        prefab: None,
    }]
});

/// A made-up two-level shape, the form of the Sundered Uplands' (design wg2 section 4) but none of
/// its numbers: a rolling floor about 66 and a slab over it where a noise runs high and all round
/// the spawn, where players arrive on it.
#[derive(Debug)]
struct TwoLevel {
    seed: u64,
}

impl Shape for TwoLevel {
    fn field(&self, x: i32, z: i32, _: f64) -> f64 {
        66.0 + 8.0 * fbm(self.seed, x, z, 96.0, 3, 0.5)
    }

    fn settle(&self, at: &SettleAt<'_>) -> Settled {
        let slab =
            at.plateau < 1.0 || fbm(mix(self.seed ^ 0x51AB), at.x, at.z, 48.0, 2, 0.5) > -0.2;
        Settled {
            extra: u32::from(slab),
            ..Settled::plain(at.blended)
        }
    }

    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        let ground = &Biome::Giantlands.row().ground;
        let mut layers = Layers::plain(ground.stone, ground.stone, 1, ground.stone);
        if at.natural.extra == 1 {
            // An Upper pad levels the slab's top at its floor.
            let top = (at.upper)
                .filter(|pad| pad.ease > 0.0)
                .map_or(SLAB[1], |pad| pad.y);
            let mut slab = Add::of(SLAB[0], top, ground.stone, true).expect("in the column");
            slab.top = ground.surface;
            layers.push_add(slab);
        }
        layers
    }

    fn upper(&self, natural: &Natural) -> Option<i32> {
        (natural.extra == 1).then_some(SLAB[1])
    }

    fn pad_level(&self, natural: &Natural, floor: i32) -> Level {
        if self.upper(natural).is_some() && floor >= SLAB[0] {
            Level::Upper
        } else {
            Level::Base
        }
    }

    fn reach(&self) -> f64 {
        DEFAULT_REACH
    }

    fn base(&self) -> f64 {
        66.0
    }

    fn spawn_floor(&self, _: &SettleAt<'_>) -> Option<i32> {
        Some(SLAB[1])
    }

    fn plants(&self, level: Level) -> Option<&'static [Plant]> {
        (level == Level::Upper).then_some(UPPER.as_slice())
    }

    fn version(&self) -> u32 {
        0
    }

    fn floods(&self) -> bool {
        false
    }

    fn shore(&self) -> Option<Cell> {
        None
    }

    fn tunnels(&self) -> f64 {
        0.0
    }
}

/// The ground of the world of `tier` and `seed` with every zone's shape the made-up two-level one.
pub(in crate::adventure) fn two_level_ground(tier: u8, seed: u32) -> AdventureGround {
    ground(tier, seed).with_shapes(|zone, _| {
        let seed = 0x2_1E7E_1000 ^ zone as u64;
        Some(Arc::new(TwoLevel { seed }) as Arc<dyn Shape>)
    })
}

#[test]
fn every_family_file_reads_and_builds_its_rows() {
    for (family, (name, text)) in Family::ALL.into_iter().zip(crate::data::SHAPES_YAML) {
        assert_eq!(
            family.name(),
            name,
            "data.rs lists the files in Family::ALL's order"
        );
        data::parse(family, text).unwrap_or_else(|error| panic!("{error}"));
    }
    // The adventure2 families' files are their worlds' `ground` blocks, their biomes theirs alone.
    assert_eq!(Family::of(Biome::FloodUndead), Some(Family::Flood));
    assert_eq!(Family::of(Biome::FloodRegret), Some(Family::Flood));
    for family in Family::ALL {
        let name = family.name();
        let biome = (Biome::ALL.into_iter())
            .find(|&biome| Family::of(biome) == Some(family))
            .unwrap();
        for (key, row) in &data::file(family).rows {
            let build = Build {
                key,
                row,
                shared: data::file(family).shared.as_ref(),
                biome: biome.row(),
                seeds: Seeds {
                    world: 1,
                    zone: 2,
                    key: 3,
                    family: 4,
                },
                floor_capped: false,
            };
            let shape = family
                .build(&build)
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            assert!(
                shape.reach() > 0.0 && shape.legacy().is_none(),
                "{name}: {key}"
            );
        }
    }
}

#[test]
fn a_columns_natural_is_kept_whole() {
    let natural = Natural {
        zone: Some(7),
        height: 66,
        wet: Wet {
            liquid: Some((49, LiquidKind::Lava)),
            under: Some((40, LiquidKind::Painwater)),
            sea: true,
        },
        extra: 0xDEAD_BEEF,
    };
    let g = ground(0, 1);
    g.naturals.put(5, -9, natural);
    assert_eq!(g.naturals.get(5, -9), Some(natural));
}

#[test]
fn zone_weights_run_on_and_are_even_on_the_warped_outline() {
    // Rows reaching 14 to 48 blocks (frontier02's coast, the isles, the default, the old legacy):
    // every zone's share of a column's blend changes by under 0.1 a block, where three zones meet
    // too, and where the zone switches between two columns each weighs its neighbour almost as
    // its own: the blend follows the outline the client draws, not the straight one.
    let g = ground(3, 77);
    let reaches = [14.0, 20.0, 24.0, 48.0];
    let reach = |zone: Option<usize>| zone.map_or(SHORE_BLEND, |zone| reaches[zone % 4]);
    let shares = |x: i32, z: i32| -> Vec<(Option<usize>, f64)> {
        let sites = g.sites(crate::columns::column_origin(x, z));
        let own = g.zone_at(x, z);
        let beside = toolbox::borders::beside(&g, &sites, x, z, own, 48.0);
        let weights =
            Blend::default().weights(reach(own), beside.iter().map(|(zone, d)| (d, reach(zone))));
        let mut shares = vec![(own, 1.0)];
        shares.extend(beside.iter().map(|(zone, _)| zone).zip(weights));
        let total: f64 = shares.iter().map(|&(_, weight)| weight).sum();
        shares
            .iter()
            .map(|&(zone, weight)| (zone, weight / total))
            .collect()
    };
    let of = |shares: &[(Option<usize>, f64)], zone| {
        (shares.iter()).find_map(|&(of, share)| (of == zone).then_some(share))
    };
    let step = |a: &[(Option<usize>, f64)], b: &[(Option<usize>, f64)]| {
        (a.iter().chain(b))
            .map(|&(zone, _)| (of(a, zone).unwrap_or(0.0) - of(b, zone).unwrap_or(0.0)).abs())
            .fold(0.0, f64::max)
    };
    let (mut triple, mut switches) = (0, 0);
    for line in (-600..600).step_by(40) {
        for i in -600..600 {
            for [x, z, nx, nz] in [[i, line, i + 1, line], [line, i, line, i + 1]] {
                let (a, b) = (shares(x, z), shares(nx, nz));
                assert!(step(&a, &b) < 0.1, "({x}, {z}) to ({nx}, {nz})");
                triple += usize::from(a.iter().filter(|&&(_, share)| share > 0.05).count() >= 3);
                let (here, there) = (g.zone_at(x, z), g.zone_at(nx, nz));
                if here != there {
                    let (across, back) = (of(&a, there), of(&b, here));
                    assert!(
                        across.unwrap_or(0.0) > 0.35 && back.unwrap_or(0.0) > 0.35,
                        "({x}, {z}): {a:?} against ({nx}, {nz}): {b:?}"
                    );
                    switches += 1;
                }
            }
        }
    }
    assert!(triple > 100 && switches > 100, "{triple} {switches}");
}

#[test]
fn a_stamp_is_decided_once_per_lattice_cell() {
    let g = ground(0, 1);
    let made = AtomicUsize::new(0);
    let read = |ctx: &GroundCtx<'_>, cell: [i32; 2]| {
        ctx.stamp(0x57A3, cell, || {
            made.fetch_add(1, Ordering::Relaxed);
            (cell[0] > 0).then_some(cell[0] * 10)
        })
    };
    let ctx = GroundCtx::new(&g, Some(0));
    let cache = StampCache::default();
    let reading = GroundCtx {
        local: Some(&cache),
        ..ctx
    };
    for ctx in [ctx, reading, ctx] {
        assert_eq!(read(&ctx, [3, -4]).as_deref(), Some(&30));
        assert_eq!(
            read(&ctx, [-3, 4]),
            None,
            "a cell without one keeps its none"
        );
    }
    assert_eq!(made.load(Ordering::Relaxed), 2);
    g.shed();
    assert_eq!(read(&ctx, [3, -4]).as_deref(), Some(&30));
    assert_eq!(made.load(Ordering::Relaxed), 3, "decided anew once shed");
}

#[test]
fn the_warped_zone_border_lies_where_the_zone_switches() {
    let g = ground(3, 77);
    let ctx = GroundCtx::new(&g, None);
    let (mut switches, mut far) = (0, 0);
    for z in (-1_200..1_200).step_by(150) {
        for x in -1_200..1_200 {
            let borders = ctx.borders(x, z);
            assert!(borders.warped_zone >= 0.0 && borders.warped_hex <= borders.warped_zone);
            if borders.zone >= toolbox::borders::WARPED_WITHIN {
                assert!(borders.warped_zone.is_infinite());
                far += 1;
            }
            if g.zone_at(x, z) != g.zone_at(x + 1, z) {
                // The outline passes between the two columns' centres.
                let beside = ctx.borders(x + 1, z);
                assert!(
                    borders.warped_zone <= 1.5 && beside.warped_zone <= 1.5,
                    "({x}, {z})"
                );
                switches += 1;
            }
        }
    }
    assert!(switches >= 20 && far >= 1_000, "{switches} {far}");
}

#[test]
fn planners_read_the_natural_ground_and_an_upper_floor_stands_on_the_slab() {
    let g = two_level_ground(0, 31)
        .with_dungeons(made_up_kits())
        .with_shrines(&made_up_pads());
    // Single cells first, at the spawn and out over the dungeons' hexes: the hexes' dungeons are
    // planned inside these reads, and a planner reading a profile would recurse without end.
    let [sx, sz] = g.spawn_column();
    for (dx, dz) in [
        (0, 0),
        (40, 0),
        (300, -200),
        (-500, 350),
        (700, 700),
        (-900, -60),
    ] {
        for y in [60, 100, SLAB[1]] {
            let _ = g.cell(sx + dx, y, sz + dz);
        }
    }
    let mapped = g.mapped_dungeons();
    assert!(mapped.len() >= 5, "{}", mapped.len());
    for (_, dungeon) in &mapped {
        assert!(dungeon.floor() < SLAB[0], "a dungeon stands on the floor");
    }
    // The spawn's shrine stands on the slab: an Upper pad, its floor the slab's top over its
    // footprint, easing out over its ramp; the floor under it left as it lies.
    assert_eq!(g.plateau(), SLAB[1]);
    let shrine = (g.shrines().iter())
        .find(|shrine| shrine.hex == g.spawn_hex())
        .expect("the spawn's shrine");
    assert_eq!(
        (shrine.dungeon.floor(), shrine.level),
        (SLAB[1], Level::Upper)
    );
    let ([x0, z0], [x1, _]) = shrine.dungeon.extent();
    let ramp = shrine.dungeon.ramp();
    // On its footprint, on its ramp, past it.
    for (x, z, on) in [
        (x0, z0, 2),
        (x1, z0, 2),
        (x0 - 2, z0, 1),
        (x0 - ramp - 2, z0, 0),
    ] {
        let natural = g.natural_at(x, z);
        let pad = g.padded(x, z, &natural);
        let (level, pulled) = match on {
            2 => (Level::Upper, pad.ease == 1.0),
            1 => (Level::Upper, pad.ease > 0.0 && pad.ease < 1.0),
            _ => (Level::Base, pad.ease == 0.0),
        };
        assert!(pad.level == level && pulled, "({x}, {z}): {pad:?}");
        assert_eq!(
            g.height(x, z),
            g.levels_planned(x, z).base,
            "the floor left"
        );
        if on == 2 {
            assert_eq!(g.levels(x, z).upper, Some(SLAB[1]));
        }
    }
}

#[test]
fn a_cell_read_alone_matches_its_column_on_both_levels() {
    // Map columns with ore seeded on the slab: each cell from the floor to over the slab read
    // alone (on a ground of its own, its memos apart) as its column holds it, the upper plants
    // with their block entities.
    let (alone, made) = (
        two_level_ground(15, 0xdead_beef),
        two_level_ground(15, 0xdead_beef),
    );
    let [sx, sz] = made.spawn_column();
    let nodes = made.ore_nodes_near([sx - 700, sz - 700], [sx + 700, sz + 700]);
    let mut origins: Vec<[i32; 2]> = (nodes.iter())
        .filter(|node| node.seed[1] == SLAB[1])
        .map(|node| crate::columns::column_origin(node.seed[0], node.seed[2]))
        .collect();
    origins.dedup();
    origins.truncate(3);
    assert!(!origins.is_empty(), "no ore seeded on the slab");
    let (mut ore, mut plants) = (0, 0);
    for origin in origins {
        let column = made.column(origin).unwrap();
        let records: Vec<_> = (0..16).map(|k| column.records(k).unwrap()).collect();
        for lx in 0..16 {
            for lz in 0..16 {
                let (x, z) = (origin[0] + lx, origin[1] + lz);
                let held = |y: i32| {
                    let (lx, y, lz) = (lx as usize, y as usize, lz as usize);
                    column.cell(lx, y, lz).unwrap_or(crate::columns::AIR_CELL)
                };
                let height = made.height(x, z);
                let top = SLAB[1] + made.ore_rise() + 2;
                for y in height - 4..=top {
                    assert_eq!(alone.cell(x, y, z), held(y), "({x}, {y}, {z})");
                }
                // The highest block but a plant's.
                let plant = |y: i32| [8, 9, 34, 63, 106].contains(&held(y).kind);
                let block = |y: i32| alone.solid(x, y, z) && !plant(y);
                let highest = (0..256).rev().find(|&y| block(y)).unwrap();
                assert_eq!(alone.top_solid(x, z), highest, "({x}, {z})");
                ore += (SLAB[0]..=top)
                    .filter(|&y| held(y).kind == ORE_KIND)
                    .count();
                let Some(upper) = made.levels(x, z).upper else {
                    continue;
                };
                let plant = held(upper + 1);
                if (plant.kind, plant.data & 0x00FF_FFFF) == (8, 11) {
                    plants += 1;
                    let at = [lx, (upper + 1) % 16, lz];
                    let record = (records[((upper + 1) / 16) as usize].block_entities.iter())
                        .find(|record| record.pos == at)
                        .expect("a block entity on the upper plant");
                    assert_eq!(record.body, PLANT_BODY);
                }
            }
        }
    }
    assert!(
        ore > 0 && plants > 50,
        "{ore} ore cells, {plants} upper plants"
    );
}

/// The made-up banded shape's deep void, its lowest and highest `y`: under ground about 100, deeper
/// than the caves and the ore reach from the top.
const VOID: [i32; 2] = [40, 47];

/// Its flooded band, its lowest and highest `y`, and its lava's top.
const FLOODED: [i32; 3] = [58, 68, 63];

/// Its lava pools' bed and top.
const POOL: [i32; 2] = [90, 92];

/// The `y` of its overlay's spills, high over the ground and its decorations' reach.
const SPILL: i32 = 200;

/// A flowing lava cell, its overlay's.
const SPILLED: Cell = Cell {
    kind: 69,
    data: 0,
    light: 0,
};

/// A made-up shape with bands, generated liquids and an overlay (design wg2 unit F0b), none of a
/// real family's numbers: ground about 100 over a deep void and a flooded band everywhere, a
/// shallow void 3 to 7 blocks under the natural top where a noise lets it, lava pools and flush
/// plasma tops where another runs high or low, and spilled lava over every map column.
#[derive(Debug)]
struct Banded {
    seed: u64,
}

impl Banded {
    /// What a column holds besides its bands, its `Natural`'s `extra`: 1 a lava pool, 2 a flush
    /// plasma top, 0 dry ground.
    fn region(&self, x: i32, z: i32) -> u32 {
        let noise = fbm(mix(self.seed ^ 0x9001), x, z, 128.0, 2, 0.5);
        if noise > 0.3 {
            1
        } else if noise < -0.3 {
            2
        } else {
            0
        }
    }
}

impl Shape for Banded {
    fn field(&self, x: i32, z: i32, _: f64) -> f64 {
        100.0 + 8.0 * fbm(self.seed, x, z, 96.0, 3, 0.5)
    }

    fn settle(&self, at: &SettleAt<'_>) -> Settled {
        let plain = Settled::plain(at.blended);
        match self.region(at.x, at.z) {
            _ if at.plateau < 1.0 => plain,
            1 => Settled {
                height: POOL[0],
                liquid: Some((POOL[1], LiquidKind::Lava)),
                extra: 1,
            },
            2 => Settled {
                liquid: Some((plain.height, LiquidKind::Plasma)),
                extra: 2,
                ..plain
            },
            _ => plain,
        }
    }

    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        let ground = &Biome::Highlands.row().ground;
        let mut layers = Layers::plain(ground.surface, ground.soil, 4, ground.stone);
        if at.natural.extra == 2 {
            layers.top = Some(LiquidKind::Plasma.cell(0));
        }
        let band = |low: i32, high: i32, kind| Band {
            low: low as u8,
            high: high as u8,
            kind,
        };
        // Close under the natural top: a floor that lowers the column would open it.
        if fbm(mix(self.seed ^ 0x5A11), at.x, at.z, 48.0, 2, 0.5) > 0.0 {
            let top = at.natural.height;
            layers.push_band(band(top - 7, top - 3, BandKind::Air));
        }
        let lava = BandKind::Liquid {
            top: FLOODED[2] as u8,
            kind: LiquidKind::Lava,
        };
        layers.push_band(band(FLOODED[0], FLOODED[1], lava));
        layers.push_band(band(VOID[0], VOID[1], BandKind::Air));
        layers
    }

    fn overlay(&self, origin: [i32; 2], _: &GroundCtx<'_>) -> Option<Arc<Overlay>> {
        let [x, z] = origin;
        let mut cells: Vec<_> = (0..16)
            .step_by(5)
            .map(|k| ([x + k, SPILL, z + k], SPILLED))
            .collect();
        // One in the ground, which keeps its own cell.
        cells.push(([x + 3, 20, z + 9], SPILLED));
        cells.sort_by_key(|&(at, _)| at);
        Some(Arc::new(Overlay { cells }))
    }

    fn reach(&self) -> f64 {
        DEFAULT_REACH
    }

    fn base(&self) -> f64 {
        100.0
    }

    fn version(&self) -> u32 {
        0
    }

    fn floods(&self) -> bool {
        false
    }

    fn shore(&self) -> Option<Cell> {
        None
    }

    fn tunnels(&self) -> f64 {
        0.0
    }
}

/// The ground of the world of `tier` and `seed` with every zone's shape the made-up banded one,
/// its dungeons and lots made up.
fn banded_ground(tier: u8, seed: u32) -> AdventureGround {
    ground(tier, seed)
        .with_shapes(|zone, _| {
            let seed = 0xBA_4D00 ^ zone as u64;
            Some(Arc::new(Banded { seed }) as Arc<dyn Shape>)
        })
        .with_dungeons(made_up_kits())
        .with_lots(crate::data::Data::builtin())
}

/// A block column of `g` near its spawn whose natural ground and all within `margin` of it lie in
/// the banded shape's region `region`, off the plateau.
fn in_region(g: &AdventureGround, region: u32, margin: i32) -> [i32; 2] {
    let [sx, sz] = g.spawn_column();
    let all = |x: i32, z: i32| {
        (-margin..=margin).step_by(2).all(|dx| {
            (-margin..=margin)
                .step_by(2)
                .all(|dz| g.natural_at(x + dx, z + dz).extra == region)
        })
    };
    (100..1_000)
        .step_by(7)
        .flat_map(|r| [[sx + r, sz], [sx - r, sz + r / 2], [sx, sz - r]])
        .find(|&[x, z]| all(x, z))
        .expect("a column of the region")
}

#[test]
fn a_cell_read_alone_matches_its_column_with_bands_and_overlays() {
    // Map columns with cave plants and floor ore on the deep void's floor, a lot and a dungeon:
    // each cell from under the void to over the spills read alone (on a ground of its own, its
    // memos apart) as its column holds it. Under a lot or by a dungeon no band opens: none in a
    // cleared column, none within two blocks of a lowered floor.
    let (alone, made) = (banded_ground(0, 31), banded_ground(0, 31));
    let [sx, sz] = made.spawn_column();
    let (low, high) = ([sx - 600, sz - 600], [sx + 600, sz + 600]);
    let plants: Vec<[i32; 3]> = (made.harvest_in(low, high).into_iter())
        .filter(|plant| plant.cave && plant.at[1] == VOID[0])
        .map(|plant| plant.at)
        .collect();
    let ore: Vec<[i32; 3]> = (made.ore_nodes_near(low, high).into_iter())
        .filter(|node| node.place == crate::adventure::ore::Place::Floor)
        .map(|node| node.seed)
        .filter(|seed| seed[1] == VOID[0] - 1)
        .collect();
    let plot = made.plots().first().expect("a lot").origin;
    let dungeons = made.mapped_dungeons();
    let lowers = |d: &crate::dungeons::PlacedDungeon| {
        d.floor() < made.natural_at(d.origin[0], d.origin[2]).height - 1
    };
    let (_, dungeon) = (dungeons.iter())
        .find(|(_, d)| lowers(d))
        .expect("a dungeon lowering its floor");
    let mut origins: Vec<[i32; 2]> = (plants.iter().take(2).chain(ore.iter().take(2)))
        .map(|&[x, _, z]| crate::columns::column_origin(x, z))
        .collect();
    let [dx, _, dz] = dungeon.origin;
    origins.extend([plot, crate::columns::column_origin(dx, dz)]);
    let (mut grown, mut ores, mut deep, mut cleared, mut lowered) = (0, 0, 0, 0, 0);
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
                for y in (VOID[0] - 4..=height + 2).chain([20, SPILL]) {
                    assert_eq!(alone.cell(x, y, z), held(y), "({x}, {y}, {z})");
                }
                let spilled = lx == lz && lx % 5 == 0;
                assert_eq!(held(SPILL) == SPILLED, spilled, "({x}, {SPILL}, {z})");
                assert_ne!(held(20), SPILLED, "the ground keeps its cell");
                let plant = held(VOID[0]);
                if plants.contains(&[x, VOID[0], z]) && plant.kind != 0 {
                    grown += 1;
                    deep += usize::from(height - (VOID[0] - 1) > made.under_reach);
                }
                // A floor node's cells sink into the void's floor and stand on it.
                ores += (VOID[0] - 4..=VOID[1])
                    .filter(|&y| held(y).kind == ORE_KIND)
                    .count();
                // Band cells: covered air or the flooded band's lava, but a dungeon's own.
                let band = |y: i32| {
                    let cell = held(y);
                    (cell == CAVE_AIR || cell.kind == 67) && made.dungeon_cell(x, y, z).is_none()
                };
                if made.cleared(x, z) {
                    cleared += 1;
                    assert!(!(VOID[0]..height).any(band), "a band under ({x}, {z})");
                } else {
                    // The flooded band as it is: lava to its top, covered air over it.
                    for y in FLOODED[0]..=FLOODED[1] {
                        let lava = LiquidKind::Lava.cell(FLOODED[2] - y);
                        let want = if y <= FLOODED[2] { lava } else { CAVE_AIR };
                        assert_eq!(held(y), want, "({x}, {y}, {z})");
                    }
                }
                if height < made.natural_at(x, z).height - 1 {
                    lowered += 1;
                }
                assert!(!band(height) && !band(height - 1), "({x}, {z}) opens");
            }
        }
    }
    assert!(
        grown > 0 && deep > 0 && ores > 0 && cleared > 100 && lowered > 0,
        "{grown} plants ({deep} past the caves' reach), {ores} ore cells, {cleared} cleared and \
         {lowered} lowered columns"
    );
}

#[test]
fn generated_liquids_hold_nothing_up() {
    // Lava in a pool and plasma flush with the ground's top are no blocks: the highest block is the
    // pool's bed, the one under the plasma; neither is water, both are the column's liquid.
    let g = banded_ground(0, 31);
    let [x, z] = in_region(&g, 1, 0);
    assert_eq!(g.cell(x, POOL[1], z).kind, 67);
    assert!(!g.solid(x, POOL[1], z) && g.solid(x, POOL[0], z));
    assert_eq!(g.top_solid(x, z), POOL[0]);
    assert_eq!(
        (g.water_top(x, z), g.liquid_top(x, z)),
        (DRY, Some((POOL[1], LiquidKind::Lava)))
    );
    let [x, z] = in_region(&g, 2, 0);
    let height = g.height(x, z);
    assert_eq!(g.cell(x, height, z).kind, 70);
    assert!(!g.solid(x, height, z) && g.solid(x, height - 1, z));
    assert_eq!(g.top_solid(x, z), height - 1);
    assert_eq!(
        (g.water_top(x, z), g.liquid_top(x, z)),
        (DRY, Some((height, LiquidKind::Plasma)))
    );
    assert_eq!(
        g.cell(x, height + 1, z),
        crate::columns::AIR_CELL,
        "no plant"
    );
}

#[test]
fn mobs_and_dungeons_keep_off_generated_lava() {
    // In a wide lava pool no mob stands, on the ground or on a sea floor, and no dungeon stands
    // there, though the pool's bed lies far above the sea; on dry ground both may.
    let g = banded_ground(0, 31);
    let bounds = libretrv_store::Aabb::from_corners([-8_192, 0, -8_192], [8_192, 255, 8_192]);
    let open = crate::spawner::OpenGround {
        ground: &g,
        bounds: &bounds,
    };
    let stands =
        |[x, z]: [i32; 2], place| crate::spawner::Ground::floor(&open, x, z, 0, place, [0, 256]);
    let kits = made_up_kits();
    let kit = Arc::clone(&kits.list()[0]);
    let dungeon = |[x, z]: [i32; 2]| {
        let layout = crate::dungeons::assemble(&kit, 1).expect("the made-up lair");
        g.on_ground(crate::dungeons::PlacedDungeon::new(
            Arc::clone(&kit),
            layout,
            [x, 0, z],
        ))
    };
    let (ground, sea) = (
        crate::spawner::Place::Ground,
        crate::spawner::Place::SeaFloor,
    );
    let pool = in_region(&g, 1, 16);
    assert!(g.wet(pool[0], pool[1]));
    assert_eq!((stands(pool, ground), stands(pool, sea)), (None, None));
    assert!(dungeon(pool).is_none());
    let dry = in_region(&g, 0, 16);
    assert!(!g.wet(dry[0], dry[1]));
    assert_eq!(stands(dry, ground), Some(g.height(dry[0], dry[1]) + 1));
    assert!(dungeon(dry).is_some());
}

#[test]
fn flood_borders_blend_in_a_straight_line_and_every_other_family_as_before() {
    // notes/water/plan.md D4b test 1: two flat flood grounds 20 blocks apart, at 80 and 100; a
    // column d blocks inside the lower one from the warped border takes (16 - d) / 32 of the step.
    let flood = data::file(Family::Flood).blend;
    assert_eq!(flood, Blend::Linear { half: 16.0 });
    let weight = |d: f64| flood.weights(DEFAULT_REACH, std::iter::once((d, DEFAULT_REACH)))[0];
    let fractions: Vec<f64> = (1..=5)
        .map(|d| {
            let w = weight(f64::from(d));
            ((80.0 + w * 100.0) / (1.0 + w) - 80.0) / 20.0
        })
        .collect();
    let law = [0.46875, 0.4375, 0.40625, 0.375, 0.34375];
    assert!(
        (fractions.iter().zip(law)).all(|(got, want)| (got - want).abs() < 5e-5),
        "{fractions:?}"
    );
    // On the outline a neighbour weighs as the column's own; from 16 in, nothing.
    assert_eq!((weight(0.0), weight(16.0), weight(30.0)), (1.0, 0.0, 0.0));
    // Every other family keeps the exponential law bit for bit.
    assert_eq!(Blend::exponential(FALL), Blend::default());
    for family in Family::ALL.into_iter().filter(|&f| f != Family::Flood) {
        assert_eq!(
            data::file(family).blend,
            Blend::default(),
            "{}",
            family.name()
        );
    }
}

#[test]
fn the_everdark_ground_stays_as_it_was() {
    // notes/water/plan.md D4b test 3: 64 map columns about the Everdark's spawn (its start, its
    // land and its sea, OBSERVED seed 1543350857 at level 12), every cell as before the toolbox.
    use crate::columns::{ShellTemplate, column_origin};
    use crate::worlds::{TierWorld, WorldKey, ZoneLevel};
    let level = ZoneLevel::new(12).unwrap();
    let world = TierWorld::adventure2(WorldKey::everdark(), level, 1_543_350_857);
    let ground = AdventureGround::new(world, ShellTemplate::blank()).unwrap();
    let mut digest = FNV_START;
    for (i, j) in (-4..4).flat_map(|i| (-4..4).map(move |j| (i, j))) {
        let column = ground
            .column(column_origin(-1216 + i * 48, 64 + j * 48))
            .unwrap();
        for (lx, lz, y) in
            (0..16).flat_map(|x| (0..16).flat_map(move |z| (0..256).map(move |y| (x, z, y))))
        {
            let cell = column.cell(lx, y, lz).unwrap_or(crate::AIR_CELL);
            fnv(&mut digest, &cell.kind.to_le_bytes());
            fnv(&mut digest, &cell.data.to_le_bytes());
        }
    }
    assert_eq!(format!("{digest:016x}"), "b4aa1f57882dd35c");
}
