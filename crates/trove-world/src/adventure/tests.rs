use std::collections::BTreeMap;

use super::*;
use crate::worldgen::tests::{captured, layered};
use crate::worlds::ZoneLevel;

/// Fixed parts from a synthetic captured column: chunks with cells up to its ground, without
/// above.
fn template() -> ShellTemplate {
    let column = captured([0, 0], None, false, layered(40));
    ShellTemplate::from_shells(&[column.shell()])
}

fn ground(tier: u8, seed: u32) -> AdventureGround {
    AdventureGround::new(
        TierWorld::new(ZoneLevel::new(tier).unwrap(), seed),
        template(),
    )
    .unwrap()
}

/// The surface cells a column of `zone` may show: its biome's, its sub-biome's and the shore's
/// sand.
fn allowed(ground: &AdventureGround, zone: usize) -> Vec<Cell> {
    let biome = ground.recipe().zones[zone].biome.ground();
    let mut cells = vec![biome.surface, SAND];
    cells.extend(biome.sub.map(|sub| sub.surface));
    cells
}

/// Block columns along rows and columns of the world, `span` blocks either side of the spawn,
/// `apart` blocks between the lines: each line's neighbouring pairs in order.
fn lines(span: i32, apart: i32) -> Vec<Vec<(i32, i32)>> {
    let mut lines = Vec::new();
    for offset in (-span..=span).step_by(apart.unsigned_abs() as usize) {
        lines.push((-span..=span).map(|x| (x, offset)).collect());
        lines.push((-span..=span).map(|z| (offset, z)).collect());
    }
    lines
}

#[test]
fn every_biome_grows_the_installs_blocks() {
    // FACT, the install's `placeable/block/natural/` items (docs/worldgen.md section 2): kind and
    // material value of the surface, the soil and the stone.
    let expected: [(Biome, [(u16, u32); 3]); 12] = [
        (Biome::Sea, [(20, 1), (20, 1), (3, 0)]),
        (Biome::Highlands, [(2, 0), (1, 0), (3, 0)]),
        (Biome::Peaceful, [(2, 2), (1, 2), (3, 2)]),
        (Biome::Undead, [(2, 1), (1, 1), (3, 1)]),
        (Biome::Fae, [(2, 4), (1, 3), (3, 3)]),
        (Biome::Frontier, [(2, 6), (1, 5), (3, 5)]),
        (Biome::Tundra, [(100, 0), (102, 0), (3, 6)]),
        (Biome::Candy, [(2, 7), (1, 6), (3, 7)]),
        (Biome::Dragon, [(2, 5), (1, 4), (3, 4)]),
        (Biome::Radiant, [(2, 9), (1, 8), (3, 9)]),
        (Biome::Dino, [(2, 12), (1, 10), (3, 15)]),
        (Biome::Giantlands, [(2, 9), (3, 17), (3, 17)]),
    ];
    assert_eq!(expected.len(), Biome::ALL.len());
    for (biome, cells) in expected {
        let ground = biome.ground();
        let got = [ground.surface, ground.soil, ground.stone].map(|cell| {
            assert_eq!(cell.light, SOLID_LIGHT, "{biome}");
            (cell.kind, cell.data)
        });
        assert_eq!(got, cells, "{biome}");
        assert!(ground.relief > 0.0 && ground.wavelength > 0.0, "{biome}");
        assert!(ground.base > f64::from(MIN_GROUND) && ground.base < f64::from(MAX_GROUND));
        // Only the two-level biome has a sub-biome: its lower level of giantlands stone.
        assert_eq!(ground.sub.is_some(), biome.two_levels(), "{biome}");
        if let Some(sub) = ground.sub {
            assert_eq!((sub.surface.kind, sub.surface.data), (3, 17));
            assert!(sub.base + 40.0 < ground.base);
        }
    }
    // Land lies above the sea, the sea's floor below it.
    for biome in Biome::ALL {
        let base = biome.ground().base;
        assert_eq!(base < f64::from(SEA_LEVEL), biome == Biome::Sea, "{biome}");
    }
}

#[test]
fn adventure_ground_is_deterministic() {
    let (a, b) = (ground(3, 77), ground(3, 77));
    for origin in [[0, 0], [-64, 160], [4_096, -4_096], [-2_400, 2_400]] {
        let blob = |g: &AdventureGround| g.column(origin).unwrap().encode(false, &[]).unwrap();
        assert_eq!(blob(&a), blob(&b), "{origin:?}");
    }
    let other = ground(3, 78);
    let differs =
        (0..64).any(|i| a.height(i * 37, 500 - i * 11) != other.height(i * 37, 500 - i * 11));
    assert!(differs);
    assert_ne!(a.profile(), other.profile());
    assert_eq!(a.profile(), "adventure/1 tier=3 seed=77 recipe=2");
    assert_ne!(a.profile(), ground(4, 77).profile());
}

#[test]
fn the_surface_switches_where_the_zone_does() {
    for (tier, seed) in [(3, 77), (15, 0xdead_beef)] {
        let g = ground(tier, seed);
        let mut borders = 0;
        for line in lines(1_200, 400) {
            let columns: Vec<(Option<usize>, Cell, i32)> = line
                .iter()
                .map(|&(x, z)| (g.zone_at(x, z), g.surface(x, z), g.height(x, z)))
                .collect();
            for (&(x, z), (zone, surface, _)) in line.iter().zip(&columns) {
                let zone = zone.unwrap();
                // Every column shows its own zone's ground, which the map shows there.
                assert!(
                    allowed(&g, zone).contains(surface),
                    "tier {tier} at ({x}, {z}): zone {zone}, {surface:?}"
                );
            }
            for pair in columns.windows(2) {
                let [(a_zone, a_surface, a_height), (b_zone, b_surface, b_height)] = pair else {
                    unreachable!();
                };
                let (a_biome, b_biome) = (
                    g.recipe().zones[a_zone.unwrap()].biome,
                    g.recipe().zones[b_zone.unwrap()].biome,
                );
                let shore = *a_height <= SEA_LEVEL + 1 || *b_height <= SEA_LEVEL + 1;
                if a_biome != b_biome && !shore {
                    // A border between two biomes: the surface switches on it.
                    assert_ne!(a_surface, b_surface, "tier {tier}");
                    borders += 1;
                } else if a_biome == b_biome && !shore && a_biome.ground().sub.is_none() {
                    // Nowhere else.
                    assert_eq!(a_surface, b_surface, "tier {tier}");
                }
            }
        }
        assert!(borders >= 20, "tier {tier}: {borders} borders crossed");
    }
}

#[test]
fn heights_run_on_across_zone_borders() {
    for (tier, seed) in [(0, 1), (3, 77), (15, 0xdead_beef)] {
        let g = ground(tier, seed);
        let (mut steps, mut gentle, mut at_borders) = (0u32, 0u32, 0u32);
        for line in lines(1_200, 400) {
            let columns: Vec<(usize, i32)> = line
                .iter()
                .map(|&(x, z)| (g.zone_at(x, z).unwrap(), g.height(x, z)))
                .collect();
            for pair in columns.windows(2) {
                let [(a_zone, a), (b_zone, b)] = pair else {
                    unreachable!();
                };
                let two_levels = [a_zone, b_zone]
                    .iter()
                    .any(|zone| g.recipe().zones[**zone].biome.two_levels());
                if two_levels {
                    continue;
                }
                let step = (a - b).abs();
                assert!(step <= 2, "tier {tier}: a step of {step}");
                steps += 1;
                gentle += u32::from(step <= 1);
                if a_zone != b_zone {
                    at_borders += 1;
                }
            }
        }
        assert!(at_borders >= 20, "tier {tier}: {at_borders}");
        assert!(
            f64::from(gentle) >= 0.95 * f64::from(steps),
            "tier {tier}: {gentle} of {steps} steps of one block or none"
        );
    }
}

#[test]
fn columns_hold_the_cells_cell_gives() {
    let g = ground(3, 77);
    // The spawn's, a biome's, and the sea's past the edge.
    for origin in [[0, 0], [400, -416], [3_008, 0]] {
        let column = g.column(origin).unwrap();
        let mut floors = BTreeMap::new();
        for x in 0..16 {
            for z in 0..16 {
                let (wx, wz) = (origin[0] + x, origin[1] + z);
                let height = g.height(wx, wz);
                let ys = [0, 1, 2, 3, 4, 255]
                    .into_iter()
                    .chain(height - 9..=height + 2)
                    .chain([SEA_LEVEL - 1, SEA_LEVEL, SEA_LEVEL + 1]);
                for y in ys {
                    let got = column
                        .cell(x as usize, usize::try_from(y).unwrap(), z as usize)
                        .unwrap_or(AIR_CELL);
                    assert_eq!(got, g.cell(wx, y, wz), "({wx}, {y}, {wz})");
                }
                let cell = |y: i32| g.cell(wx, y, wz);
                assert_eq!((cell(0), cell(1)), (BEDROCK, BEDROCK));
                let key = |cell: Cell| (cell.kind, cell.data, cell.light);
                *floors.entry((key(cell(2)), key(cell(3)))).or_insert(0u32) += 1;
                assert_eq!(cell(height), g.surface(wx, wz));
                assert!(cell(height + 1).kind == 0 || cell(height + 1).kind == WATER_KIND);
            }
        }
        // The floor: the bedrock reaches y 2 in some columns, the layer over it lies above.
        let (bedrock, top) = ((15, 0, 0), (35, 0, 0));
        assert!(
            floors
                .keys()
                .all(|&(two, three)| (two, three) == (bedrock, top)
                    || (two == top && three.0 == 3)),
            "{floors:?}"
        );
        assert_eq!(floors.len(), 2, "{origin:?}: {floors:?}");
    }
}

#[test]
fn the_sea_lies_on_sand_past_the_edge() {
    let g = ground(0, 5);
    let (x, z) = (3_000, 40);
    let zone = g.zone_at(x, z).unwrap();
    assert_eq!(g.recipe().zones[zone].biome, Biome::Sea);
    let height = g.height(x, z);
    assert!(height < SEA_LEVEL - 4, "{height}");
    assert_eq!(g.cell(x, height, z), SAND);
    assert_eq!(g.cell(x, height - 1, z), SAND);
    assert_eq!(g.cell(x, height - 2, z), Biome::Sea.ground().stone);
    // Water up to the sea level, its light fading 4 a block from 11 at the top.
    assert_eq!(g.cell(x, SEA_LEVEL, z), water(0));
    assert_eq!(water(0).light, 11);
    assert_eq!(g.cell(x, SEA_LEVEL - 1, z).light, 7);
    assert_eq!(g.cell(x, SEA_LEVEL - 2, z).light, 3);
    assert_eq!(g.cell(x, SEA_LEVEL - 3, z).light, 0);
    assert_eq!(g.cell(x, height + 1, z).kind, WATER_KIND);
    assert_eq!(g.cell(x, SEA_LEVEL + 1, z), AIR_CELL);
}

#[test]
fn the_spawn_stands_on_a_plateau() {
    for (tier, seed) in [(0, 0), (7, 0x8000_0000), (15, u32::MAX)] {
        let g = ground(tier, seed);
        let plateau = g.plateau();
        assert_eq!(plateau, 84, "the starting region's peaceful base");
        assert!(plateau > SEA_LEVEL + 1);
        assert_eq!(g.spawn_column(), [0, 0]);
        let reach = PLATEAU_RADIUS as i32 - 1;
        for x in -reach..=reach {
            for z in -reach..=reach {
                if f64::from(x * x + z * z) < (PLATEAU_RADIUS - 1.5) * (PLATEAU_RADIUS - 1.5) {
                    assert_eq!(g.height(x, z), plateau, "tier {tier} at ({x}, {z})");
                }
            }
        }
        // The starting region's grass.
        assert_eq!(g.surface(0, 0), Biome::Peaceful.ground().surface);
    }
}

#[test]
fn the_two_level_biome_shows_its_lower_level_in_patches() {
    let mut seen = 0;
    for seed in [0, 77, 0xdead_beef] {
        let g = ground(15, seed);
        let giantlands = Biome::Giantlands.ground();
        let sub = giantlands.sub.unwrap();
        let (mut upper, mut lower) = (0u32, 0u32);
        let (mut upper_heights, mut lower_heights) = (0i64, 0i64);
        for x in (-1_600..=1_600).step_by(8) {
            for z in (-1_600..=1_600).step_by(8) {
                let zone = g.zone_at(x, z).unwrap();
                let surface = g.surface(x, z);
                let in_two_levels = g.recipe().zones[zone].biome.two_levels();
                // The lower level's stone is no other biome's surface: it never leaves the zone.
                if surface == sub.surface {
                    assert!(in_two_levels, "({x}, {z})");
                }
                if !in_two_levels || g.height(x, z) <= SEA_LEVEL + 1 {
                    continue;
                }
                let height = i64::from(g.height(x, z));
                if surface == sub.surface {
                    lower += 1;
                    lower_heights += height;
                } else {
                    assert_eq!(surface, giantlands.surface);
                    upper += 1;
                    upper_heights += height;
                }
            }
        }
        let share = f64::from(lower) / f64::from(lower + upper).max(1.0);
        assert!(
            (0.15..=0.35).contains(&share),
            "seed {seed:#x}: {lower} of {}",
            lower + upper
        );
        // The lower level lies well below the upper one.
        let mean = |sum: i64, n: u32| sum as f64 / f64::from(n.max(1));
        assert!(
            mean(lower_heights, lower) + 30.0 < mean(upper_heights, upper),
            "seed {seed:#x}"
        );
        seen += lower + upper;
    }
    assert!(seen >= 500, "{seen}");
}
