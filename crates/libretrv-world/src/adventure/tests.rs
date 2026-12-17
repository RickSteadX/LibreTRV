use std::collections::BTreeMap;
use std::sync::Arc;

use super::*;
use crate::PlotSpec;
use crate::worldgen::tests::{captured, layered};
use crate::worlds::{ZoneLevel, ZoneRole};

/// A cell's six neighbours' offsets.
const NEIGHBOURS: [[i32; 3]; 6] = [
    [1, 0, 0],
    [-1, 0, 0],
    [0, 1, 0],
    [0, -1, 0],
    [0, 0, 1],
    [0, 0, -1],
];

/// Fixed parts from a synthetic captured column: chunks with cells up to its ground, without
/// above.
pub(super) fn template() -> ShellTemplate {
    let column = captured([0, 0], None, false, layered(40));
    ShellTemplate::from_shells(&[column.shell()])
}

pub(super) fn ground(tier: u8, seed: u32) -> AdventureGround {
    AdventureGround::new(
        TierWorld::new(ZoneLevel::new(tier).unwrap(), seed),
        template(),
    )
    .unwrap()
}

/// A world of `tier` stored with trvd's first recipe (one zone per biome): its Radiant Ruins'
/// land, which no shape family holds, keeps the legacy shape and digs its tunnels
/// (data/biomes.yaml `caves`). The legacy caves' world.
fn legacy_caves_ground(tier: u8, seed: u32) -> AdventureGround {
    let world = TierWorld {
        recipe: 1,
        ..TierWorld::new(ZoneLevel::new(tier).unwrap(), seed)
    };
    AdventureGround::new(world, template()).unwrap()
}

/// The surface cells a column of `zone` may show: its row's, its soil under water, its stone
/// dry below the sea and the shore's sand.
fn allowed(ground: &AdventureGround, zone: usize) -> Vec<Cell> {
    let row = &ground.recipe().zones[zone].row().ground;
    vec![row.surface, row.soil, row.stone, SAND]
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
    let expected: [(Biome, [(u16, u32); 3]); 35] = [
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
        // OBSERVED, the official dinosaur lands: stone of value 0 under their dirt.
        (Biome::Dino, [(2, 12), (1, 10), (3, 0)]),
        (Biome::Giantlands, [(2, 9), (3, 17), (3, 17)]),
        // OBSERVED, the adventure worlds' capture: the Lost Isles', the Forbidden Spires' and Neon
        // City's.
        (Biome::Isles, [(2, 10), (1, 9), (3, 0)]),
        (Biome::Spires, [(2, 14), (1, 12), (3, 0)]),
        (Biome::NeonCity, [(2, 8), (1, 7), (3, 8)]),
        // OBSERVED, the Sky Realm's islands: grass and stone of value 9, dirt of value 8.
        (Biome::RadiantIslands, [(2, 9), (1, 8), (3, 9)]),
        (Biome::RadiantBigIsland, [(2, 9), (1, 8), (3, 9)]),
        // OBSERVED, the Everdark: everdarkgrass over its own soil (grass, dirt 1:4, dirt 1:7).
        (Biome::ShadowStart, [(104, 0), (104, 0), (3, 0)]),
        (Biome::Shadow, [(104, 0), (1, 4), (3, 0)]),
        (Biome::ShadowSea, [(104, 0), (1, 7), (3, 0)]),
        (Biome::ShadowLava, [(3, 0), (3, 0), (3, 0)]),
        // The Drowned World's: each land its family's (OBSERVED grass values), the seas sand over
        // stone (ours); the undead's and fae's stone 3:0, the Sea of Regret bare 3:0 (OBSERVED).
        (Biome::FloodOcean, [(20, 1), (20, 1), (3, 0)]),
        (Biome::FloodHighlands, [(2, 0), (1, 0), (3, 0)]),
        (Biome::FloodUndead, [(2, 1), (1, 1), (3, 0)]),
        (Biome::FloodFae, [(2, 4), (1, 3), (3, 0)]),
        (Biome::FloodIsles, [(2, 10), (1, 9), (3, 0)]),
        (Biome::FloodDragonlair, [(20, 1), (1, 9), (3, 0)]),
        (Biome::FloodRegret, [(3, 0), (3, 0), (3, 0)]),
        // The Cursed Skylands' own (OBSERVED, notes/sky/plan.md U5): the highlands' grass 2:0 over
        // dirt 1:0 and stone 3:11, the undead's 2:1, 1:1 and 3:12; the Abyss bare (ours).
        (Biome::IslandsHighlandsBig, [(2, 0), (1, 0), (3, 11)]),
        (Biome::IslandsHighlands, [(2, 0), (1, 0), (3, 11)]),
        (Biome::IslandsLakes, [(2, 0), (1, 0), (3, 11)]),
        (Biome::IslandsUndeadBig, [(2, 1), (1, 1), (3, 12)]),
        (Biome::IslandsUndead, [(2, 1), (1, 1), (3, 12)]),
        (Biome::IslandsUndeadSmall, [(2, 1), (1, 1), (3, 12)]),
        (Biome::Empty, [(3, 0), (3, 0), (3, 0)]),
    ];
    assert_eq!(expected.len(), Biome::ALL.len());
    for (biome, cells) in expected {
        let ground = &biome.row().ground;
        let got = [ground.surface, ground.soil, ground.stone].map(|cell| {
            assert_eq!(cell.light, SOLID_LIGHT, "{biome}");
            (cell.kind, cell.data)
        });
        assert_eq!(got, cells, "{biome}");
        // The Sky Realm's ground takes its cells alone (adventure::sky), an adventure2 world's
        // heights its file's shapes (data/adventure2).
        if biome.is_sky() || biome.is_adventure2() {
            continue;
        }
        assert!(ground.relief > 0.0 && ground.wavelength > 0.0, "{biome}");
        assert!(ground.base > f64::from(MIN_GROUND) && ground.base < f64::from(MAX_GROUND));
    }
    // Land lies above the sea, the sea's floor and the Lost Isles' below it, on sand.
    for biome in Biome::ALL
        .into_iter()
        .filter(|biome| !biome.is_adventure2())
    {
        let ground = &biome.row().ground;
        let sea = [Biome::Sea, Biome::Isles].contains(&biome);
        assert_eq!(ground.base < f64::from(SEA_LEVEL), sea, "{biome}");
        assert_eq!(ground.shore, sea.then_some(SAND), "{biome}");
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
    // Its form: the version, the world, bare ground's decorations (FNV-1a's start), the shapes'
    // and the harvest layers' digests; the same for the same world.
    let id = a.profile();
    let words: Vec<&str> = id.split(' ').collect();
    let start = format!("adventure/{ADVENTURE_VERSION}");
    assert_eq!(
        words[..5],
        [
            start.as_str(),
            "tier=3",
            "seed=77",
            "recipe=4",
            "decor=cbf29ce484222325"
        ],
        "{id}"
    );
    for (word, key) in words[5..].iter().zip(["shapes=", "harvest="]) {
        let digest = word.strip_prefix(key).unwrap_or_else(|| panic!("{id}"));
        assert!(
            digest.len() == 16 && u64::from_str_radix(digest, 16).is_ok(),
            "{id}"
        );
    }
    assert_eq!(words.len(), 7, "{id}");
    assert_eq!(id, b.profile());
    assert_ne!(id, ground(4, 77).profile());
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
                // Every column shows its own zone's ground, which the map shows there; a redone
                // zone's own cells (its data/shapes row's) are its family's tests' to check.
                assert!(
                    allowed(&g, zone).contains(surface) || g.shapes[zone].legacy.is_none(),
                    "tier {tier} at ({x}, {z}): zone {zone}, {surface:?}"
                );
            }
            for (pair, at) in columns.windows(2).zip(line.windows(2)) {
                let [(a_zone, a_surface, a_height), (b_zone, b_surface, b_height)] = pair else {
                    unreachable!();
                };
                let (a, b) = (
                    &g.recipe().zones[a_zone.unwrap()],
                    &g.recipe().zones[b_zone.unwrap()],
                );
                // Off the shore and the water, on each row's own surface, not a patch's.
                let wet = |(x, z): (i32, i32), height: i32| {
                    height <= g.water_top(x, z).max(SEA_LEVEL) + 1
                };
                let own =
                    a.row().ground.surface == *a_surface && b.row().ground.surface == *b_surface;
                if wet(at[0], *a_height) || wet(at[1], *b_height) || !own {
                    continue;
                }
                if a.biome != b.biome {
                    // A border between two biomes: the surface switches on it.
                    assert_ne!(a_surface, b_surface, "tier {tier}");
                    borders += 1;
                } else if a.row_name() == b.row_name() {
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
        let (mut steps, mut gentle, mut cliffs) = (0u32, 0u32, 0u32);
        let (mut at_borders, mut steep_at_borders) = (0u32, 0u32);
        // Lines 200 apart: enough border crossings outside the stepped shapes (tier 15's candy).
        for line in lines(1_200, 200) {
            let columns: Vec<(usize, i32)> = line
                .iter()
                .map(|&(x, z)| (g.zone_at(x, z).unwrap(), g.height(x, z)))
                .collect();
            for pair in columns.windows(2) {
                let [(a_zone, a), (b_zone, b)] = pair else {
                    unreachable!();
                };
                // Two levels, and a shape stepped by design (flat levels, lattices), step.
                let stepped = [a_zone, b_zone].iter().any(|zone| {
                    g.recipe().zones[**zone].biome.row().two_levels
                        || g.shapes[**zone].shape.stepped()
                });
                if stepped {
                    continue;
                }
                let step = (a - b).abs();
                steps += 1;
                gentle += u32::from(step <= 1);
                cliffs += u32::from(step >= 9);
                if a_zone != b_zone {
                    at_borders += 1;
                    steep_at_borders += u32::from(step > 2);
                }
            }
        }
        // Mostly gentle, with cliffs here and there, as the official worlds' (OBSERVED: a block
        // or none between 92 and 99 % of neighbours, nine or more between 0.4 and 1.7 %).
        assert!(
            f64::from(gentle) >= 0.95 * f64::from(steps),
            "tier {tier}: {gentle} of {steps} steps of one block or none"
        );
        assert!(
            f64::from(cliffs) <= 0.02 * f64::from(steps),
            "tier {tier}: {cliffs} of {steps} cliffs"
        );
        // The borders hold no step of their own: as gentle as the ground around them.
        assert!(at_borders >= 20, "tier {tier}: {at_borders}");
        assert!(
            steep_at_borders * 20 <= at_borders,
            "tier {tier}: {steep_at_borders} of {at_borders} steps at borders steeper than two"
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
                // The floor, the surface, the sea level and down through the caves and the ore.
                let ys = [0, 1, 2, 3, 4, 255]
                    .into_iter()
                    .chain(height - 9..=height + 2)
                    .chain([SEA_LEVEL - 1, SEA_LEVEL, SEA_LEVEL + 1])
                    .chain((height - 60..height - 9).filter(|&y| y >= 0 && (y + x + z) % 3 == 0));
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
                // The surface, but where a cave opens it or ore takes it or rests on it.
                let ore = |y: i32| cell(y).kind == ORE_KIND;
                if !g.open(wx, wz) {
                    assert!(
                        cell(height) == g.surface(wx, wz) || ore(height) || ore(height + 1),
                        "({wx}, {height}, {wz})"
                    );
                }
                // Air, water, a plant or ore above the surface.
                assert!([0, WATER_KIND, 8, 9, 34, 106, ORE_KIND].contains(&cell(height + 1).kind));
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
    // Past the Sea of Regret's ring 30.
    let (x, z) = (7_000, 40);
    let zone = g.zone_at(x, z).unwrap();
    assert_eq!(g.recipe().zones[zone].role, ZoneRole::Edge);
    let height = g.height(x, z);
    assert!(height < SEA_LEVEL - 4, "{height}");
    assert_eq!(g.cell(x, height, z), SAND);
    assert_eq!(g.cell(x, height - 1, z), SAND);
    assert_eq!(g.cell(x, height - 2, z), Biome::Sea.row().ground.stone);
    // Water up to the sea level, its light fading 4 a block from 11 at the top, the install's
    // deep water (value 16) under the top cell.
    assert_eq!(g.cell(x, SEA_LEVEL, z), water(0));
    assert_eq!((water(0).data, water(0).light), (0, 11));
    assert_eq!(g.cell(x, SEA_LEVEL - 1, z).light, 7);
    assert_eq!(g.cell(x, SEA_LEVEL - 2, z).light, 3);
    assert_eq!(g.cell(x, SEA_LEVEL - 3, z).light, 0);
    for y in height + 1..SEA_LEVEL {
        let cell = g.cell(x, y, z);
        assert_eq!((cell.kind, cell.data), (WATER_KIND, 16), "{y}");
    }
    assert_eq!(g.cell(x, SEA_LEVEL + 1, z), AIR_CELL);
}

/// Block columns of `g`'s zones whose row is `row`, 3 blocks apart within 48 of their hexes'
/// sites, at most `most` of them.
fn columns_of(g: &AdventureGround, row: &str, most: usize) -> Vec<(i32, i32)> {
    let mut found = Vec::new();
    for hex in (0..30).flat_map(|ring| {
        if ring == 0 {
            vec![Hex::ORIGIN]
        } else {
            Hex::ORIGIN.ring(ring)
        }
    }) {
        let Some(zone) = g.layout().zone_of(hex) else {
            continue;
        };
        if g.recipe().zones[zone].row_name() != row {
            continue;
        }
        let [sx, sz] = g.layout().site(hex).map(|v| v as i32);
        for x in (sx - 48..=sx + 48).step_by(3) {
            for z in (sz - 48..=sz + 48).step_by(3) {
                if g.zone_at(x, z) == Some(zone) {
                    found.push((x, z));
                }
            }
        }
        if found.len() >= most {
            break;
        }
    }
    found.truncate(most);
    found
}

#[test]
fn the_spawn_stands_on_a_plateau() {
    // Novice's peaceful starting zone, Uber 4's swamp, Long Shade's Sundered Uplands, and a made-up
    // two-level shape, the arrivals of the last two standing on their upper levels.
    let worlds = [(0, 0), (7, 0x8000_0000), (15, u32::MAX)].map(|(tier, seed)| ground(tier, seed));
    let two_levels = shapes::tests::two_level_ground(15, u32::MAX);
    for g in worlds.into_iter().chain([two_levels]) {
        let tier = g.world().tier.get();
        let [sx, sz] = g.spawn_column();
        let zone = g.zone_at(sx, sz).unwrap();
        assert_eq!(g.recipe().zones[zone].role, ZoneRole::Start);
        let base = g.shapes[zone].shape.base().round() as i32;
        assert_eq!(
            g.plateau_base,
            base.clamp(SEA_LEVEL + 2, MAX_GROUND),
            "its zone's base"
        );
        let plateau = g.plateau();
        let upper = g.levels_planned(sx, sz).upper.is_some();
        let reach = PLATEAU_RADIUS as i32 - 1;
        for x in -reach..=reach {
            for z in -reach..=reach {
                if f64::from(x * x + z * z) < (PLATEAU_RADIUS - 1.5) * (PLATEAU_RADIUS - 1.5) {
                    let (wx, wz) = (sx + x, sz + z);
                    let levels = g.levels(wx, wz);
                    let stands = if upper {
                        levels.upper
                    } else {
                        Some(levels.base)
                    };
                    assert_eq!(stands, Some(plateau), "tier {tier} at ({x}, {z})");
                    if upper {
                        // A solid slab over air, no tower from the floor.
                        assert!(g.solid(wx, plateau, wz) && !g.solid(wx, plateau + 1, wz));
                        let under = (levels.base + 1..plateau).filter(|&y| !g.solid(wx, y, wz));
                        assert!(under.count() > 10, "tier {tier} at ({x}, {z})");
                    }
                }
            }
        }
        if upper {
            assert_ne!(plateau, g.plateau_base, "its arrival floor, not its base");
            continue;
        }
        assert_eq!(plateau, g.plateau_base);
        // The starting zone's ground, no cave running under it near the spawn.
        assert!(allowed(&g, zone).contains(&g.surface(sx, sz)));
        let mut columns = BTreeMap::new();
        for (dx, dz) in (-32..=32)
            .step_by(8)
            .flat_map(|x| (-32..=32).step_by(8).map(move |z| (x, z)))
        {
            let (wx, wz) = (sx + dx, sz + dz);
            let origin = column_origin(wx, wz);
            let column = (columns.entry(origin)).or_insert_with(|| g.column(origin).unwrap());
            let (lx, lz) = ((wx - origin[0]) as usize, (wz - origin[1]) as usize);
            for y in 4..g.height(wx, wz) {
                let cell = column.cell(lx, y as usize, lz).unwrap();
                assert_ne!(cell.kind, 0, "({wx}, {y}, {wz})");
            }
        }
    }
}

/// A made-up decoration for every name the biomes' growth lists: a trunk, a crown and a root, its
/// size by the name's length, its colours by its first letters.
fn made_up_decorations() -> Arc<Decorations> {
    let names = decorations::growth_names();
    let decoration = |name: &str| {
        let size = (name.len() % 3) as i32 + 1;
        let colour = u32::from(name.as_bytes()[2]) << 16 | u32::from(name.as_bytes()[3]);
        let wood = Cell {
            kind: 21,
            data: colour,
            light: 0,
        };
        let leaves = Cell {
            kind: 21,
            data: colour ^ 0x00_ff00,
            light: 0,
        };
        let mut cells = vec![([0, -2, 0], wood)];
        cells.extend((0..5).map(|y| ([0, y, 0], wood)));
        for x in -size..=size {
            for z in -size..=size {
                for y in 5..7 {
                    cells.push(([x, y, z + 1], leaves));
                }
            }
        }
        Decoration::new(name, cells)
    };
    Arc::new(Decorations::new(names.into_iter().map(decoration)))
}

fn decorated(tier: u8, seed: u32) -> AdventureGround {
    ground(tier, seed).with_decorations(made_up_decorations())
}

#[test]
fn a_voxel_writes_its_type_and_colour() {
    use libretrv_content::blueprint::{Colour, Voxel};
    let voxel = |block_type| Voxel {
        pos: [1, 2, 3],
        block_type,
        colour: Colour {
            r: 0x12,
            g: 0x34,
            b: 0x56,
        },
        flags: 0,
    };
    // Red the high byte, as the official trees' cells hold the blueprints' colours.
    assert_eq!(
        decorations::voxel_cell(&voxel(21)),
        Some(Cell {
            kind: 21,
            data: 0x12_3456,
            light: 0
        })
    );
    for kind in decorations::KEPT_TYPES {
        assert_eq!(
            decorations::voxel_cell(&voxel(kind)).map(|c| c.kind),
            Some(kind)
        );
    }
    // Anchors, markers, flowing water and fake air stay out.
    for kind in [4, 5, 8, 34, 38, 39, 65] {
        assert_eq!(decorations::voxel_cell(&voxel(kind)), None, "{kind}");
    }
    let blueprint = libretrv_content::Blueprint {
        version: 5,
        origin: Some([0, 0, 0]),
        bounds: None,
        voxels: vec![
            voxel(21),
            voxel(4),
            Voxel {
                pos: [-2, -1, 0],
                ..voxel(18)
            },
        ],
        entities: Vec::new(),
    };
    let decoration = Decoration::from_blueprint("e_zq_tree", &blueprint);
    assert_eq!((decoration.name(), decoration.len()), ("e_zq_tree", 2));
    assert_eq!(decoration.bounds(), Some(([-2, 0], [1, 3])));
    assert_eq!((decoration.reach(), decoration.top()), (3, 2));
    assert_eq!(decoration.column(1, 3).len(), 1);
    assert!(decoration.column(0, 0).is_empty());
}

#[test]
fn decorations_grow_inside_their_zones() {
    let g = decorated(3, 77);
    let decorations = g.decorations().clone();
    let box_ = ([-1_500, -1_500], [1_500, 1_500]);
    let placed = g.decorations_in(box_.0, box_.1);
    assert_eq!(
        placed,
        g.decorations_in(box_.0, box_.1),
        "the same every time"
    );
    assert!(placed.len() >= 50, "{}", placed.len());
    let mut per_biome: BTreeMap<Biome, u32> = BTreeMap::new();
    for decoration in &placed {
        let [x, y, z] = decoration.origin;
        let zone = g.zone_at(x, z).unwrap();
        let biome = g.recipe().zones[zone].biome;
        *per_biome.entry(biome).or_default() += 1;
        // On the ground above the shore and the water (a sunk blueprint lower), by its zone's
        // growth, away from the spawn.
        let height = g.height(x, z);
        let sunk = g.recipe().zones[zone]
            .row()
            .growth
            .sunk
            .get(&decoration.name);
        assert_eq!(y, height + 1 - sunk.copied().unwrap_or(0), "{decoration:?}");
        assert!(height > g.water_top(x, z) + 1);
        assert!(
            g.recipe().zones[zone]
                .row()
                .growth
                .kinds
                .iter()
                .any(|(name, _)| *name == decoration.name)
        );
        let [sx, sz] = g.spawn_column();
        let (dx, dz) = (x - sx, z - sz);
        assert!(f64::from(dx * dx + dz * dz) > (PLATEAU_RADIUS + PLATEAU_RAMP).powi(2));
        // Its whole footprint in its zone.
        let shape = decorations.get(&decoration.name).unwrap();
        for (dx, dz) in shape.footprint() {
            let (tx, tz) = turned(dx, dz, decoration.turns);
            assert_eq!(g.zone_at(x + tx, z + tz), Some(zone), "{decoration:?}");
        }
    }
    // Two spots never crowd each other: those of a square stand apart, and those of two squares
    // farther.
    for (i, a) in placed.iter().enumerate() {
        for b in &placed[i + 1..] {
            let apart = (a.origin[0] - b.origin[0])
                .abs()
                .max((a.origin[2] - b.origin[2]).abs());
            let square =
                |at: [i32; 3]| (at[0].div_euclid(DECOR_GRID), at[2].div_euclid(DECOR_GRID));
            let least = if square(a.origin) == square(b.origin) {
                DECOR_MARGIN
            } else {
                2 * DECOR_MARGIN
            };
            assert!(apart > least, "{a:?} {b:?}");
        }
    }
    // The biomes grow about as densely as their zones' growth says, per column of dry land.
    let mut expected: BTreeMap<Biome, f64> = BTreeMap::new();
    for x in (box_.0[0]..=box_.1[0]).step_by(8) {
        for z in (box_.0[1]..=box_.1[1]).step_by(8) {
            if let Some(zone) = g.zone_at(x, z)
                && g.height(x, z) > g.water_top(x, z) + 1
            {
                let zone = &g.recipe().zones[zone];
                let stands = zone.row().growth.density * 64.0 / 10_000.0;
                *expected.entry(zone.biome).or_default() += stands;
            }
        }
    }
    for (biome, count) in per_biome {
        let expected = expected[&biome];
        if expected >= 30.0 {
            let ratio = f64::from(count) / expected;
            assert!(
                (0.5..=1.2).contains(&ratio),
                "{biome}: {count} for {expected:.0}"
            );
        }
    }
}

/// Nothing born stands in a decoration's block (notes wg2 x.md: a Good Karma monkey in a Neon
/// City decoration): the open ground's floor, which the spawner and the Good Karma NPCs stand on,
/// takes no column where a trunk stands at the feet, and every floor it gives is clear of the
/// decorations at the feet and the head.
#[test]
fn the_open_grounds_floor_keeps_out_of_the_decorations_blocks() {
    use crate::spawner::{Ground, OpenGround, Place};
    let g = decorated(3, 77);
    let bounds = libretrv_store::Aabb::from_corners([-2_000, 0, -2_000], [2_000, 256, 2_000]);
    let open = OpenGround {
        ground: &g,
        bounds: &bounds,
    };
    let floor = |x, z| open.floor(x, z, 0, Place::Ground, [i32::MIN, i32::MAX]);
    let placed = g.decorations_in([-900, -900], [900, 900]);
    let trunks = placed.iter().take(40).filter(|decoration| {
        let [x, y, z] = decoration.origin;
        g.decoration_collides(x, y, z)
    });
    let mut blocked = 0;
    for decoration in trunks {
        let [x, _, z] = decoration.origin;
        blocked += usize::from(floor(x, z).is_none());
        for (dx, dz) in [(0, 0), (1, 0), (0, 1), (-1, 0), (0, -1), (1, 1)] {
            let (x, z) = (x + dx, z + dz);
            if let Some(y) = floor(x, z) {
                let clear = !g.decoration_collides(x, y, z) && !g.decoration_collides(x, y + 1, z);
                assert!(clear, "({x}, {y}, {z})");
            }
        }
    }
    assert!(blocked > 0, "no trunk's column was refused");
}

#[test]
fn decorations_fill_the_air_of_their_columns() {
    let bare = ground(3, 77);
    let g = decorated(3, 77);
    assert_ne!(bare.profile(), g.profile());
    let placed = g.decorations_in([-900, -900], [900, 900]);
    let (mut checked, mut roots) = (0, 0);
    for decoration in placed.iter().take(12) {
        let [x, y, z] = decoration.origin;
        let origin = column_origin(x, z);
        let (with, without) = (g.column(origin).unwrap(), bare.column(origin).unwrap());
        for lx in 0..16 {
            for lz in 0..16 {
                let (wx, wz) = (origin[0] + lx as i32, origin[1] + lz as i32);
                let floor = bare.height(wx, wz).max(bare.water_top(wx, wz));
                for wy in 0..256 {
                    let (a, b) = (
                        with.cell(lx, wy as usize, lz),
                        without.cell(lx, wy as usize, lz),
                    );
                    if wy <= floor && a != b {
                        // The ground and the water stay as they are, but for the roots.
                        assert_eq!(a.map(|cell| cell.kind), Some(21), "({wx}, {wy}, {wz})");
                        roots += 1;
                    } else if a != b {
                        assert_eq!(a.map(|cell| cell.kind), Some(21));
                        checked += 1;
                    }
                }
            }
        }
        // The trunk stands on the ground at the origin, and reads as a block.
        let trunk = g.cell(x, y, z);
        assert_eq!(trunk.kind, 21, "{decoration:?}");
        assert_eq!(
            with.cell(
                (x - origin[0]) as usize,
                y as usize,
                (z - origin[1]) as usize
            ),
            Some(trunk)
        );
        assert!(g.solid(x, y, z) && !bare.solid(x, y, z));
        assert!(g.top_solid(x, z) > g.height(x, z));
        // The root stands in the ground, read alone as its column holds it.
        let root = g.cell(x, y - 2, z);
        assert_eq!(root.kind, 21, "{decoration:?}");
        let (lx, lz) = ((x - origin[0]) as usize, (z - origin[1]) as usize);
        assert_eq!(with.cell(lx, (y - 2) as usize, lz), Some(root));
    }
    assert!(checked > 0 && roots > 0);
}

/// Every name the biomes' growth lists as `decoration`.
fn grown_as(decoration: impl Fn(&str) -> Decoration) -> Arc<Decorations> {
    Arc::new(Decorations::new(
        (decorations::growth_names().into_iter()).map(decoration),
    ))
}

#[test]
fn an_updraft_source_lifts_air_through_whatever_runs_over_it() {
    use crate::columns::{NO_ITEM_CELL_BIT, PROTECTED_CELL_BIT};
    let wood = Cell {
        kind: 21,
        data: 0x40_2010,
        light: 0,
    };
    let source = Cell {
        kind: sky::UPDRAFT_SOURCE,
        data: 20 | NO_ITEM_CELL_BIT | PROTECTED_CELL_BIT,
        light: 0,
    };
    // A source three over the origin, a lid at 12 and another tree's trunk beside.
    let tree = |name: &str| {
        let cells = [([0, 3, 0], source), ([0, 12, 0], wood), ([1, 0, 0], wood)];
        Decoration::new(name, cells)
    };
    let g = ground(3, 77).with_decorations(grown_as(tree));
    let placed = g.decorations_in([-900, -900], [900, 900]);
    assert!(placed.len() > 10);
    for decoration in placed.iter().take(10) {
        let [x, y, z] = decoration.origin;
        let origin = column_origin(x, z);
        let column = g.column(origin).unwrap();
        let (lx, lz) = ((x - origin[0]) as usize, (z - origin[1]) as usize);
        // The current rises from the source to the lid, losing one a block, read alone as in
        // its column; none rises over the lid.
        for dy in 4..12 {
            // Its value the strength less the blocks over the source, with the source's turn.
            let current = Cell {
                kind: sky::AIR_CURRENT,
                data: (20 - (dy - 3)) as u32 | u32::from(decoration.turns) << 27,
                light: crate::columns::SKY_LIGHT,
            };
            assert_eq!(g.cell(x, y + dy, z), current, "{decoration:?} {dy}");
            assert_eq!(column.cell(lx, (y + dy) as usize, lz), Some(current));
        }
        assert_ne!(g.cell(x, y + 13, z).kind, sky::AIR_CURRENT);
        assert!(!g.solid(x, y + 5, z));
    }
}

#[test]
fn a_cell_read_alone_matches_its_column_among_decorations() {
    // The Prehistoric Forest (tier 7): crowns over lower ground, roots, a cleared canopy and its
    // plants, every cell of map columns holding decorations, read alone on a ground of its own.
    let (made, alone) = (decorated(7, 5), decorated(7, 5));
    let placed = made.decorations_in([-1_500, -1_500], [1_500, 1_500]);
    let mut origins: Vec<[i32; 2]> = (placed.iter())
        .map(|placed| column_origin(placed.origin[0], placed.origin[2]))
        .collect();
    origins.dedup();
    assert!(origins.len() >= 8);
    for origin in origins.into_iter().step_by(4).take(8) {
        let column = made.column(origin).unwrap();
        for (lx, lz) in (0..16).flat_map(|lx| (0..16).map(move |lz| (lx, lz))) {
            let (x, z) = (origin[0] + lx, origin[1] + lz);
            for y in 1..220 {
                let held = column.cell(lx as usize, y as usize, lz as usize);
                let held = held.unwrap_or(crate::columns::AIR_CELL);
                assert_eq!(alone.cell(x, y, z), held, "({x}, {y}, {z})");
            }
        }
    }
}

#[test]
fn a_decoration_on_the_floor_clears_the_canopy_its_cells_span() {
    let wood = Cell {
        kind: 21,
        data: 0x40_2010,
        light: 0,
    };
    // A cell on the floor and one 50 over it, and four stubs about them on the floor alone.
    let pole = |name: &str| {
        let mut cells = vec![([0, 0, 0], wood), ([0, 50, 0], wood)];
        cells.extend([[3, 0, 0], [-3, 0, 0], [0, 0, 3], [0, 0, -3]].map(|at| (at, wood)));
        Decoration::new(name, cells)
    };
    // The Prehistoric Forest's canopy (tier 7): its run that `y..=y + 50` meets.
    let g = ground(7, 5).with_decorations(grown_as(pole));
    let canopy = |x: i32, z: i32, y: i32| {
        let profile = g.profile_alone(x, z);
        let mut levels = profile.layers.levels();
        let (low, high) = levels.find(|&(low, high)| low <= y + 50 && high >= y)?;
        Some((low, high, profile.layers.add_cell(low)?))
    };
    let (mut cleared, mut kept) = (0, 0);
    for decoration in g.decorations_in([-2_000, -2_000], [2_000, 2_000]) {
        let [x, y, z] = decoration.origin;
        let Some((low, high, cell)) = canopy(x, z, y) else {
            continue;
        };
        if y != g.height(x, z) + 1 || cleared == 12 {
            continue;
        }
        // None of the canopy over the pole, read alone and in its column.
        let origin = column_origin(x, z);
        let column = g.column(origin).unwrap();
        let (lx, lz) = ((x - origin[0]) as usize, (z - origin[1]) as usize);
        for at in low..=high {
            assert_ne!(g.cell(x, at, z), cell, "{decoration:?} {at}");
            assert_ne!(column.cell(lx, at as usize, lz), Some(cell));
        }
        cleared += 1;
        // A stub's column keeps its canopy, unless another decoration's reach covers it.
        let (sx, sz) = (x + 3, z);
        let stub = canopy(sx, sz, y);
        kept += usize::from(stub.is_some_and(|(low, _, cell)| g.cell(sx, low, sz) == cell));
    }
    assert!(cleared >= 5 && kept >= 1, "{cleared} {kept}");
}

#[test]
fn a_growth_stands_on_its_upper_level_and_hangs_under_it() {
    let rows = |key: &str| {
        BiomeGen::paths()
            .find(|(at, ..)| *at == key)
            .map(|(_, _, row)| row)
    };
    let names = |layer: Option<&decorations::GrowthLayer>| -> Vec<String> {
        (layer.into_iter())
            .flat_map(|layer| layer.kinds.iter().map(|(name, _)| name.clone()))
            .collect()
    };
    // The giantlands' plates (tier 10) and the Prehistoric Forest's canopy (tier 7).
    let upper = names(Biome::Giantlands.row().growth.upper.as_ref());
    let hanging = names(rows("dinosaur_forest_01").and_then(|row| row.growth.hanging.as_ref()));
    assert!(!upper.is_empty() && !hanging.is_empty());
    for (tier, names, hangs) in [(10, upper, false), (7, hanging, true)] {
        let g = decorated(tier, 5);
        let placed = g.decorations_in([-2_000, -2_000], [2_000, 2_000]);
        let on: Vec<_> = placed.iter().filter(|p| names.contains(&p.name)).collect();
        assert!(on.len() >= 5, "tier {tier}: {}", on.len());
        for decoration in on {
            let [x, y, z] = decoration.origin;
            let profile = g.profile_alone(x, z);
            let decoration_top = g.decorations().get(&decoration.name).unwrap().top();
            let (low, high) = (profile.layers.levels())
                .max_by_key(|&(_, high)| high)
                .unwrap();
            if hangs {
                // Its top layer right under the run, over the ground.
                assert_eq!(y + decoration_top, low - 1, "{decoration:?}");
                assert!(y > profile.height + 1);
            } else {
                assert_eq!(y, high + 1, "{decoration:?}");
            }
        }
    }
}

#[test]
fn a_growth_denser_than_its_grid_stands_more_than_one_a_square() {
    // spires02 asks for over three a grid square (tier 2).
    let (_, _, row) = BiomeGen::paths()
        .find(|(key, ..)| *key == "spires02")
        .unwrap();
    assert!(row.growth.density * f64::from(DECOR_GRID * DECOR_GRID) / 10_000.0 > 3.0);
    let g = decorated(2, 5);
    let box_ = ([-2_000, -2_000], [2_000, 2_000]);
    let names: Vec<&str> = row.growth.names().collect();
    let mut squares: BTreeMap<(i32, i32), u32> = BTreeMap::new();
    for decoration in g.decorations_in(box_.0, box_.1) {
        let [x, _, z] = decoration.origin;
        let zone = g.zone_at(x, z).unwrap();
        if g.recipe().zones[zone].biome_path().ends_with("spires02") {
            assert!(names.contains(&decoration.name.as_str()), "{decoration:?}");
            let square = (x.div_euclid(DECOR_GRID), z.div_euclid(DECOR_GRID));
            *squares.entry(square).or_default() += 1;
        }
    }
    let most = squares.values().max().copied().unwrap_or(0);
    let mean = f64::from(squares.values().sum::<u32>()) / squares.len().max(1) as f64;
    assert!(
        most >= 4 && mean >= 2.0,
        "{most} {mean:.2} over {}",
        squares.len()
    );
}

#[test]
fn only_the_decorations_given_grow() {
    let none = ground(0, 1).with_decorations(Arc::new(Decorations::none()));
    assert!(none.decorations_in([-900, -900], [900, 900]).is_empty());
    let one = made_up_decorations()
        .get("e_f_tree_01")
        .map(|decoration| Decoration::clone(decoration))
        .unwrap();
    let g = ground(0, 1).with_decorations(Arc::new(Decorations::new([one])));
    let placed = g.decorations_in([-1_500, -1_500], [1_500, 1_500]);
    assert!(!placed.is_empty());
    assert!(
        placed
            .iter()
            .all(|decoration| decoration.name == "e_f_tree_01")
    );
}

#[test]
fn plants_grow_on_their_biomes_surface_and_carry_a_block_entity() {
    let g = decorated(0, 1);
    let mut grown: BTreeMap<Biome, (u32, u32)> = BTreeMap::new();
    let mut turns = [0u32; 4];
    for cx in -12..12 {
        for cz in -12..12 {
            let origin = [cx * 48, cz * 48];
            let column = g.column(origin).unwrap();
            let records: Vec<_> = (0..16).map(|k| column.records(k).unwrap()).collect();
            let mut plants = 0;
            for lx in 0..16usize {
                for lz in 0..16usize {
                    let (x, z) = (origin[0] + lx as i32, origin[1] + lz as i32);
                    let zone = &g.recipe().zones[g.zone_at(x, z).unwrap()];
                    let biome = zone.biome;
                    let entry = grown.entry(biome).or_default();
                    let height = g.height(x, z);
                    // The shares are of the dry land's columns (OBSERVED, the isles' per land).
                    if height >= g.water_top(x, z) && g.surface(x, z) != SAND {
                        entry.0 += 1;
                    }
                    let y = height + 1;
                    let Some(cell) = column.cell(lx, y as usize, lz) else {
                        continue;
                    };
                    if ![8, 9, 34, 106].contains(&cell.kind) {
                        continue;
                    }
                    // One of its biome's plants, on its ground, turned, in the sky's light, with
                    // the empty block entity on its cell.
                    assert!(
                        (zone.row().plants.iter())
                            .any(|p| (p.kind, p.value) == (cell.kind, cell.data & 0x00FF_FFFF)),
                        "{biome}: {cell:?}"
                    );
                    assert_ne!(g.surface(x, z), SAND);
                    assert!(height >= g.water_top(x, z));
                    assert_eq!(cell.light, crate::columns::SKY_LIGHT);
                    turns[((cell.data >> 27) & 3) as usize] += 1;
                    let at = [lx as i32, y % 16, lz as i32];
                    let record = records[(y / 16) as usize]
                        .block_entities
                        .iter()
                        .find(|record| record.pos == at)
                        .expect("a block entity on the plant");
                    assert_eq!(record.body, PLANT_BODY);
                    entry.1 += 1;
                    plants += 1;
                }
            }
            // No other block entity but the harvest layers' plants'.
            let harvested = g.harvest_in(origin, [origin[0] + 15, origin[1] + 15]);
            let harvested = harvested.iter().filter(|plant| {
                let [x, y, z] = plant.at;
                plant.cell().is_some_and(|cell| g.cell(x, y, z) == cell)
            });
            let all: usize = records.iter().map(|r| r.block_entities.len()).sum();
            assert_eq!(all, plants + harvested.count(), "{origin:?}");
            assert!(records.iter().all(|r| r.entities.is_empty()));
        }
    }
    for (biome, (columns, plants)) in grown {
        let share: f64 = biome.row().plants.iter().map(|p| p.share).sum();
        let expected = share * f64::from(columns);
        if expected >= 50.0 {
            let ratio = f64::from(plants) / expected;
            assert!(
                (0.6..=1.2).contains(&ratio),
                "{biome}: {plants} for {expected:.0}"
            );
        }
    }
    assert!(turns.iter().all(|&n| n > 0), "{turns:?}");
    // None on the plateau.
    let [sx, sz] = g.spawn_column();
    for x in -10..=10 {
        for z in -10..=10 {
            if x * x + z * z < 100 {
                let (x, z) = (sx + x, sz + z);
                let y = g.height(x, z) + 1;
                assert_eq!(g.cell(x, y, z), AIR_CELL, "({x}, {z})");
            }
        }
    }
}

#[test]
fn caves_and_ore_lie_where_they_belong() {
    // The Novice's ground keeps no legacy caves since its zones took their own shapes: its ore
    // only. Tier 5's zones all have their own shapes too: the layers' ore mixes are read there.
    // The legacy tunnels are measured in a world of the first recipe, whose Radiant Ruins keep
    // the legacy shape ([`legacy_caves_ground`]).
    for (tier, seed, tunnels) in [(5, 7, false), (3, 16, true), (0, 5, false)] {
        let g = if tunnels {
            legacy_caves_ground(tier, seed)
        } else {
            ground(tier, seed)
        };
        let mut values: BTreeMap<u32, u32> = BTreeMap::new();
        let (mut land, mut ground_cells, mut covered, mut openings) = (0u32, 0u64, 0u64, 0u32);
        // Ore on the ground, beside a cave, and under the ground.
        let mut places = [0u32; 3];
        for cx in -6..6 {
            for cz in -6..6 {
                let origin = [cx * 208 + 96, cz * 208 - 64];
                let column = g.column(origin).unwrap();
                for lx in 0..16usize {
                    for lz in 0..16usize {
                        let (x, z) = (origin[0] + lx as i32, origin[1] + lz as i32);
                        let height = g.height(x, z);
                        let index = g.zone_at(x, z).unwrap();
                        let zone = &g.recipe().zones[index];
                        let (biome, caves) = (zone.biome, zone.row().caves);
                        // The legacy caves' rules: a redone zone's voids are its shape's bands,
                        // which its family's tests check.
                        let legacy = g.shapes[index].legacy.is_some();
                        let water = g.water_top(x, z);
                        let at = |y: i32| column.cell(lx, y as usize, lz).unwrap_or(AIR_CELL);
                        // The floor stays whole.
                        assert!((0..4).all(|y| at(y).kind != 0 && at(y).kind != ORE_KIND));
                        if legacy && caves > 0.0 && height > water + 3 {
                            land += 1;
                            ground_cells += (height - 3) as u64;
                        }
                        let open = g.open(x, z);
                        openings += u32::from(open);
                        for y in 4..=height + g.ore_rise() {
                            let cell = at(y);
                            if cell.kind == 0 && y <= height && legacy {
                                // A cave: in a biome with caves, above its floor, away from the
                                // shore and the spawn, on high enough ground, within its depth;
                                // under a lintel's ground at least, or open to the sky up from a
                                // short drop on a slope.
                                assert!(caves > 0.0, "{biome}");
                                assert!(g.caves_allowed(x, z, height, water), "({x}, {y}, {z})");
                                assert!(y >= CAVE_FLOOR, "({x}, {y}, {z})");
                                assert!(
                                    height > g.sea_level() + underground::CAVE_ABOVE_SEA,
                                    "{biome} ({x}, {y}, {z}) under {height}"
                                );
                                assert!(height - y < CAVE_DEPTH, "({x}, {y}, {z})");
                                // A chunk all of air holds no cells, so its covered air reads
                                // as the sky's.
                                let held = column.has_cells(y as usize / 16);
                                if cell.light == crate::columns::SKY_LIGHT && held {
                                    assert!(open && (y..=height).all(|up| at(up).kind == 0));
                                    assert!(height - y < underground::CAVE_MOUTH_DROP);
                                } else if !held {
                                    covered += 1;
                                } else {
                                    assert_eq!(cell, CAVE_AIR, "({x}, {y}, {z})");
                                    assert!(
                                        open || height - y >= underground::CAVE_LINTEL,
                                        "({x}, {y}, {z})"
                                    );
                                    covered += 1;
                                }
                            } else if cell.kind == ORE_KIND {
                                // Ore: a model the client knows, of the tier; above the
                                // surface only resting on the ground or on more ore.
                                assert!(underground::ore_name(cell.data).is_some());
                                assert_eq!(cell.light, SOLID_LIGHT);
                                *values.entry(cell.data).or_default() += 1;
                                let place = if y > height {
                                    let below = at(y - 1);
                                    assert!(
                                        below.kind != 0 && below.kind != WATER_KIND,
                                        "({x}, {y}, {z})"
                                    );
                                    0
                                } else if [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0)].iter().any(
                                    |&(dx, dy, dz): &(i32, i32, i32)| {
                                        let (nx, ny, nz) = (x + dx, y + dy, z + dz);
                                        (lx as i32 + dx).clamp(0, 15) == lx as i32 + dx
                                            && (lz as i32 + dz).clamp(0, 15) == lz as i32 + dz
                                            && ny <= height
                                            && column
                                                .cell(
                                                    (nx - origin[0]) as usize,
                                                    ny as usize,
                                                    (nz - origin[1]) as usize,
                                                )
                                                .is_some_and(|c| c == CAVE_AIR)
                                    },
                                ) {
                                    1
                                } else {
                                    2
                                };
                                places[place] += 1;
                            }
                        }
                        if open {
                            // Nothing grows on an opening, and its top lies under its surface.
                            assert_eq!(at(height).kind, 0);
                            assert!(g.top_solid(x, z) < height);
                        }
                    }
                }
            }
        }
        let share = covered as f64 / ground_cells as f64;
        let ores: u32 = places.iter().sum();
        let per_column = f64::from(ores) / (12.0 * 12.0 * 256.0);
        assert!(
            (0.006..=0.05).contains(&per_column),
            "tier {tier}: ore {per_column:.4}"
        );
        // Mounds on the ground, their top layer over it, and on the caves' floors (OBSERVED in
        // the official worlds).
        assert!(
            places[0] * 40 > ores,
            "tier {tier}: on the ground {places:?}"
        );
        if tier > 0 {
            assert!(
                places[1] * 10 > ores,
                "tier {tier}: beside caves {places:?}"
            );
        }
        if tunnels {
            // Enough legacy tunnels to measure, their share of the ground, and openings a long
            // way under a hundredth of the land.
            assert!(
                land > 10_000,
                "tier {tier}: {land} columns of legacy tunnels"
            );
            assert!(
                (0.005..=0.10).contains(&share),
                "tier {tier}: covered {share:.4}"
            );
            assert!(openings * 50 < land, "tier {tier}: {openings} of {land}");
        }
        let common = values[&0];
        assert!(values.values().all(|&n| n <= common), "{values:?}");
        if tier == 0 {
            // A novice world's ore: common, and the spires' cinnabar; no soul (OBSERVED).
            assert!(values.keys().all(|&v| v == 0 || v == 9), "{values:?}");
        } else if !tunnels {
            // The layers' mixes: uncommon and fire nodes, and more (not in the tunnels' world,
            // whose dragon layers hold few rare nodes).
            assert!(values.len() >= 4, "{values:?}");
            assert!([1, 3].iter().all(|v| values.contains_key(v)), "{values:?}");
            // Rare nodes (value 2): 2 to 10 % of the big nodes of the layers that hold them
            // (data/ore_layers.yaml), none in the other layers'. Too few to be sure of among the
            // sample's cells since the Lost Isles took their own shape, so counted over the nodes
            // of the sample's box (about 3 % here).
            let (mut big, mut rare) = (0u32, 0u32);
            for node in g.ore_nodes_near([-1_152, -1_312], [1_151, 991]) {
                big += u32::from(node.value <= 2);
                rare += u32::from(node.value == 2);
            }
            assert!(big > 300, "{big}");
            assert!(
                (big / 100..=big / 10).contains(&rare),
                "{rare} rare of {big}"
            );
        }
    }
}

/// Every zone's ore comes from the layers it lists (data/ore_layers.yaml): every official
/// template's ore layer has a row but the Long Shade ones, every biome's own rows exist, and the
/// zones that list none hold none (OBSERVED).
#[test]
fn a_zone_takes_its_ore_from_the_layers_it_lists() {
    let table = ore::OreTable::builtin();
    let data = crate::worlds::official::AdventureWorlds::builtin();
    for (template, _) in ZoneLevel::all().flat_map(|level| data.zones(level)) {
        for layer in template.layers.iter().filter(|l| l.contains("/ore_")) {
            assert!(
                table.layer(layer).is_some() || layer.ends_with("_levelbanded"),
                "{layer}"
            );
        }
    }
    for biome in Biome::ALL {
        for name in &biome.row().ore {
            assert!(table.layer(name).is_some(), "{biome}: {name}");
        }
    }
    let names = |zone: &crate::worlds::ZoneRecipe| -> Vec<String> {
        (table.of_zone(zone).iter())
            .map(|l| l.name.clone())
            .collect()
    };
    let novice = crate::worlds::Recipe::newest(ZoneLevel::NOVICE);
    let master = crate::worlds::Recipe::newest(ZoneLevel::new(3).unwrap());
    for zone in novice.zones.iter().chain(&master.zones) {
        let key = zone.key();
        let listed = names(zone);
        if key.contains("peaceful_outpost")
            || key.contains("highlands_") && key.ends_with("_novice")
        {
            assert_eq!(listed, ["ore_commononly"], "{key}");
        } else if key.contains("peaceful")
            || key.contains("isletreasure")
            || key.contains("seaofregret")
        {
            assert!(listed.is_empty(), "{key}");
        } else if key.contains("cursedvale") {
            assert_eq!(listed, ["ore_dark"], "{key}");
        }
    }
    // A row's faults refused: a shape the file lacks, a value no ore model has.
    let shapes = "shapes: {s: {size: {cap: 4}, budget: 1, band: [0, 1], start: [0, 0], walk: 2, \
                  spacing: 6}}\nlayers:\n  a: ";
    let parse = |row: &str| ore::OreTable::parse(&format!("{shapes}[{row}]"));
    assert!(parse("{shape: s, place: floor, rate: 1, values: {0: 1}}").is_ok());
    assert!(parse("{shape: t, place: floor, rate: 1, values: {0: 1}}").is_err());
    assert!(parse("{shape: s, place: floor, rate: 1, values: {34: 1}}").is_err());
    // The resource block's models, by value (FACT, `FUN_140454310`).
    assert_eq!(underground::ore_name(0), Some("common"));
    assert_eq!(underground::ore_name(6), Some("ice"));
    assert_eq!(underground::ore_name(4), Some("star"));
    assert_eq!(underground::ore_name(7), Some("darksoul"));
    assert_eq!(underground::ore_name(9), Some("cinnabar"));
    assert_eq!(underground::ore_name(28), Some("bard"));
    assert_eq!(underground::ore_name(30), Some("gl_lower"));
    assert_eq!(underground::ore_name(34), None);
    // Every value up to 33 has a model, each once.
    let values: Vec<u32> = underground::ORE_MODELS.iter().map(|&(v, _)| v).collect();
    assert_eq!(values, (0..34).collect::<Vec<u32>>());
    assert_eq!(
        ore_cell(2),
        Cell {
            kind: 27,
            data: 2,
            light: SOLID_LIGHT
        }
    );
}

#[test]
fn a_cell_read_alone_matches_its_column_under_the_ground() {
    // Block columns with a cave and with ore, each cell from the floor to the surface.
    let g = ground(3, 77);
    let (mut caves, mut ores) = (0, 0);
    for i in 0..100 {
        if caves >= 3 && ores >= 3 {
            break;
        }
        let origin = [(i % 10) * 128 - 640, (i / 10) * 128 - 640];
        let column = g.column(origin).unwrap();
        for x in 0..16usize {
            for z in 0..16usize {
                let (wx, wz) = (origin[0] + x as i32, origin[1] + z as i32);
                let height = g.height(wx, wz);
                let cells: Vec<Cell> = (0..=height)
                    .map(|y| column.cell(x, y as usize, z).unwrap_or(AIR_CELL))
                    .collect();
                let cave = cells.iter().any(|cell| cell.kind == 0);
                let ore = cells.iter().any(|cell| cell.kind == ORE_KIND);
                if !(cave && caves < 3 || ore && ores < 3) {
                    continue;
                }
                (caves, ores) = (caves + usize::from(cave), ores + usize::from(ore));
                for (y, &held) in (0..).zip(&cells) {
                    assert_eq!(g.cell(wx, y, wz), held, "({wx}, {y}, {wz})");
                    assert_eq!(
                        g.solid(wx, y, wz),
                        held.kind != 0 && held.kind != WATER_KIND
                    );
                }
                let reach = height + g.ore_rise();
                let top = (0..=reach).rev().find(|&y| g.solid(wx, y, wz)).unwrap();
                if g.placed_near([wx, wz], [wx, wz]).is_empty() {
                    assert_eq!(g.top_solid(wx, wz), top, "({wx}, {wz})");
                }
            }
        }
    }
    assert!(caves >= 3 && ores >= 3, "{caves} {ores}");
}

#[test]
fn a_cave_opens_only_a_hillside_and_leads_in() {
    // Two worlds with legacy caves: tier 3's and tier 8's of the first recipe
    // ([`legacy_caves_ground`]).
    for (tier, seed) in [(3, 16), (8, 17)] {
        let g = legacy_caves_ground(tier, seed);
        let mut found = 0;
        'search: for x in (-1_000..1_000).step_by(3) {
            for z in (-1_000..1_000).step_by(3) {
                if found >= 12 {
                    break 'search;
                }
                if !g.open(x, z) {
                    continue;
                }
                found += 1;
                let height = g.height(x, z);
                // A short drop: the opening's floor stands on ground, the cave's.
                let floor = g.top_solid(x, z) + 1;
                let drop = height + 1 - floor;
                assert!(
                    (underground::CAVE_MOUTH_LEAST..=underground::CAVE_MOUTH_DROP).contains(&drop),
                    "tier {tier}: ({x}, {z}) drops {drop}"
                );
                assert!(g.solid(x, floor - 1, z));
                // On a slope, never flat ground.
                let span = underground::CAVE_SLOPE_SPAN;
                let rise = (g.height(x + span, z) - g.height(x - span, z))
                    .abs()
                    .max((g.height(x, z + span) - g.height(x, z - span)).abs());
                assert!(
                    f64::from(rise) / f64::from(2 * span) >= underground::CAVE_SLOPE[0],
                    "tier {tier}: ({x}, {z}) rises {rise}"
                );
                // It leads out sideways: a neighbour's floor at most a block above its own.
                let sides = [(1, 0), (-1, 0), (0, 1), (0, -1)];
                assert!(
                    sides.iter().any(|&(dx, dz)| {
                        let (nx, nz) = (x + dx, z + dz);
                        let floor_there = if g.open(nx, nz) {
                            g.top_solid(nx, nz) + 1
                        } else {
                            g.height(nx, nz) + 1
                        };
                        floor_there <= floor + 1
                    }),
                    "tier {tier}: ({x}, {z})"
                );
                // And in: through the openings it joins, floors a block apart at most, to a cave
                // under cover two blocks high from a floor beside it.
                let mut joined = vec![(x, z, floor)];
                let mut seen = std::collections::HashSet::from([(x, z)]);
                let mut into = false;
                let mut next = 0;
                while next < joined.len() && !into && joined.len() <= 400 {
                    let (jx, jz, at) = joined[next];
                    next += 1;
                    for &(dx, dz) in &sides {
                        let (nx, nz) = (jx + dx, jz + dz);
                        if g.open(nx, nz) {
                            let there = g.top_solid(nx, nz) + 1;
                            if (there - at).abs() <= 1 && seen.insert((nx, nz)) {
                                joined.push((nx, nz, there));
                            }
                        } else if g.cell(nx, at, nz) == CAVE_AIR
                            && g.cell(nx, at + 1, nz) == CAVE_AIR
                        {
                            into = true;
                        }
                    }
                }
                assert!(into, "tier {tier}: ({x}, {z}) leads into no cave");
                // A cell read alone matches its column there.
                let origin = column_origin(x, z);
                let column = g.column(origin).unwrap();
                let (lx, lz) = ((x - origin[0]) as usize, (z - origin[1]) as usize);
                for y in floor - 8..=height + 1 {
                    assert_eq!(
                        column.cell(lx, y as usize, lz).unwrap_or(AIR_CELL),
                        g.cell(x, y, z),
                        "({x}, {y}, {z})"
                    );
                }
            }
        }
        assert!(found >= 6, "tier {tier}: {found} openings");
    }
}

/// The origin of a window of 5 x 5 map columns around a hex of `g` whose zone keeps the legacy
/// shape with tunnels, where they open the ground: the legacy caves' (a redone zone has none).
fn legacy_cave_window(g: &AdventureGround) -> Option<[i32; 2]> {
    let tunnelled = |zone: usize| g.shapes[zone].legacy.is_some() && g.shapes[zone].tunnels > 0.0;
    (1..20)
        .flat_map(|ring| Hex::ORIGIN.ring(ring))
        .filter(|&hex| g.layout().zone_of(hex).is_some_and(tunnelled))
        .map(|hex| g.layout().site(hex).map(|v| v as i32))
        // In a cave region: a quarter of the land.
        .filter(|&[sx, sz]| g.cave_region(sx, sz) > 0.5)
        .take(10)
        .map(|[sx, sz]| column_origin(sx - 40, sz - 40))
        .find(|origin| {
            (origin[0]..origin[0] + 80).any(|x| (origin[1]..origin[1] + 80).any(|z| g.open(x, z)))
        })
}

#[test]
fn nothing_floats_over_the_caves() {
    // Every solid cell within a few blocks of the surface over a cave, around a world's
    // openings, joins the ground: a fill through solid cells from it reaches 200 cells or the
    // edge of the columns read. The legacy caves' rule, in a window of a legacy zone's.
    let mut windows = 0;
    for (tier, seed) in [(3, 9), (3, 5), (8, 7), (8, 9)] {
        let g = legacy_caves_ground(tier, seed);
        let Some(origin) = legacy_cave_window(&g) else {
            continue;
        };
        windows += 1;
        let edge = 5;
        let columns: BTreeMap<(i32, i32), ColumnData> = (0..edge)
            .flat_map(|i| (0..edge).map(move |j| (i, j)))
            .map(|(i, j)| {
                let at = [origin[0] + i * 16, origin[1] + j * 16];
                ((at[0], at[1]), g.column(at).unwrap())
            })
            .collect();
        let solid = |x: i32, y: i32, z: i32| -> Option<bool> {
            let at = column_origin(x, z);
            let cell = columns.get(&(at[0], at[1]))?.cell(
                (x - at[0]) as usize,
                y as usize,
                (z - at[1]) as usize,
            )?;
            Some(cell.kind != 0 && cell.kind != WATER_KIND)
        };
        let (mut checked, mut openings) = (0, 0);
        for x in origin[0]..origin[0] + 16 * edge {
            for z in origin[1]..origin[1] + 16 * edge {
                openings += u32::from(g.open(x, z));
                let height = g.height(x, z);
                for y in height - underground::CAVE_PILLAR_REACH..=height {
                    let beside_air = NEIGHBOURS
                        .iter()
                        .any(|&[dx, dy, dz]| solid(x + dx, y + dy, z + dz) == Some(false));
                    if solid(x, y, z) != Some(true) || !beside_air {
                        continue;
                    }
                    checked += 1;
                    let mut seen = std::collections::HashSet::from([(x, y, z)]);
                    let mut stack = vec![(x, y, z)];
                    let mut joined = false;
                    while let Some((a, b, c)) = stack.pop() {
                        if seen.len() > 200 {
                            joined = true;
                            break;
                        }
                        for [dx, dy, dz] in NEIGHBOURS {
                            let next = (a + dx, b + dy, c + dz);
                            match solid(next.0, next.1, next.2) {
                                None => joined = true,
                                Some(true) if seen.insert(next) => stack.push(next),
                                _ => {}
                            }
                        }
                        if joined {
                            break;
                        }
                    }
                    assert!(
                        joined,
                        "tier {tier}: ({x}, {y}, {z}) floats, {} cells, {:?}",
                        seen.len(),
                        g.cell(x, y, z)
                    );
                }
            }
        }
        assert!(openings > 0 && checked > 1_000, "{openings} {checked}");
    }
    assert!(windows >= 2, "{windows} windows over legacy caves");
}

/// A world's nodes are its zones' layers' kinds: a seed only in a zone listing its layer, its
/// value one of its kind's, at most its cap of cells, its other cells its kind's mix-ins from
/// their zone level (the golden soul from Adept, OBSERVED), a floor node's seed on a cave's
/// floor under covered air.
#[test]
fn a_node_is_one_of_its_zones_kinds() {
    let table = ore::OreTable::builtin();
    let mut golden = [0usize; 2];
    for (tier, seed) in [(0, 5), (4, 77), (8, 5)] {
        let g = ground(tier, seed);
        let nodes = g.ore_nodes_near([-1_500, -1_500], [1_500, 1_500]);
        let floors = nodes.iter().filter(|n| n.place == Place::Floor).count();
        assert!(
            nodes.len() > 100 && floors > 10,
            "tier {tier}: {floors} of {}",
            nodes.len()
        );
        for node in &nodes {
            let [x, y, z] = node.seed;
            let zone = &g.recipe().zones[g.zone_at(x, z).unwrap()];
            let layers = table.of_zone(zone);
            let kinds: Vec<&ore::NodeKind> = (layers.iter().flat_map(|layer| &layer.kinds))
                .filter(|kind| kind.place == node.place)
                .filter(|kind| kind.values.iter().any(|&(v, _)| v == node.value))
                .collect();
            assert!(!kinds.is_empty(), "tier {tier}: {node:?} in {}", zone.key());
            let cap = kinds.iter().map(|kind| kind.shape.size.cap).max().unwrap();
            assert!(node.len() <= cap as usize, "{node:?}");
            for (_, value) in node.cells().filter(|&(_, v)| v != node.value) {
                let mixed = |m: &ore::MixIn| m.value == value && tier >= m.from;
                assert!(kinds.iter().any(|k| k.mix.iter().any(mixed)), "{node:?}");
            }
            if kinds
                .iter()
                .any(|k| k.mix.iter().any(|m| m.value == 4 && m.chance >= 0.05))
            {
                golden[0] += usize::from(tier > 0);
                golden[1] += usize::from(node.cells().any(|(_, v)| v == 4));
            }
            if node.place == Place::Floor {
                // Air, more of the node, or a cave plant on the floor (harvest::RESOURCE_KIND).
                let above = g.cell(x, y + 1, z);
                assert!(
                    above == CAVE_AIR
                        || above.kind == ORE_KIND
                        || above.kind == harvest::RESOURCE_KIND,
                    "{node:?} {above:?}"
                );
                assert!(g.solid(x, y, z), "{node:?}");
            }
        }
    }
    // About one big node in ten holds a golden soul's cell from Adept (OBSERVED, 8 to 14 %).
    let share = golden[1] as f64 / golden[0] as f64;
    assert!((0.06..=0.15).contains(&share), "{golden:?}");
}

/// The biomes' names the made-up kits are named by, one kit each.
const MADE_UP_KIT_NAMES: [&str; 9] = [
    "castle", "candy", "dino", "fae", "dragon", "frigid", "lich", "cactus", "rainbow",
];

/// A made-up lair kit of every biome's name it stands in: one room, 9 × 4 × 9 with hollow walls on
/// a floor, its plug at the floor's corner, a pillar of stone under dirt in each inner corner, the
/// boss's tag inside, a carve under the floor.
pub(super) fn made_up_kits() -> crate::dungeons::Kits {
    made_up_kits_named(&MADE_UP_KIT_NAMES)
}

/// [`made_up_kits`]' room as a lair kit of each of `names`, a biome's name or word.
pub(super) fn made_up_kits_named(names: &[&str]) -> crate::dungeons::Kits {
    let mut cells = Vec::new();
    for x in 0..9 {
        for z in 0..9 {
            cells.push(made_up_cell([x, 0, z], 2, 0x40_5060));
            if x == 0 || z == 0 || x == 8 || z == 8 {
                cells.extend((1..4).map(|y| made_up_cell([x, y, z], 21, 0x70_8090)));
            }
            if [x, z].iter().all(|&at| at == 1 || at == 7) {
                cells.push(made_up_cell([x, 1, z], 3, 0));
                cells.push(made_up_cell([x, 2, z], 1, 0));
            }
        }
    }
    // The plug's cell is not one of its own: the floor starts beside it.
    cells.retain(|cell| cell.pos != [0, 0, 0]);
    let bounds = [[0, -1, 0], [8, 3, 8]];
    made_up_lairs(names, cells, vec![[4, -1, 4]], [4, 1, 4], bounds)
}

fn made_up_cell(pos: [i32; 3], kind: u16, data: u32) -> libretrv_content::dungeon::PieceCell {
    libretrv_content::dungeon::PieceCell { pos, kind, data }
}

/// A made-up lair kit of each of `names`, of one piece `room` with these cells and carves, its plug
/// at [0, 0, 0], the boss's tag at `boss` and its box from `min` to `max`.
fn made_up_lairs(
    names: &[&str],
    cells: Vec<libretrv_content::dungeon::PieceCell>,
    carves: Vec<[i32; 3]>,
    boss: [i32; 3],
    [min, max]: [[i32; 3]; 2],
) -> crate::dungeons::Kits {
    use libretrv_content::blueprint::BoundingBox;
    use libretrv_content::dungeon::{Joint, Kit, KitKind, KitPiece, PieceCells, PieceShape};
    use std::path::PathBuf;
    let mut source = crate::dungeons::MemoryPieces::new();
    let mut kits = Vec::new();
    for &name in names {
        let path = PathBuf::from(format!("{name}/room.blueprint"));
        source.insert(
            path.clone(),
            PieceCells {
                cells: cells.clone(),
                carves: carves.clone(),
                ..PieceCells::default()
            },
        );
        let shape = PieceShape {
            name: "room".into(),
            path,
            plug: Joint {
                number: 0,
                turns: 0,
                pos: [0, 0, 0],
            },
            sockets: Vec::new(),
            tags: vec![Joint {
                number: 4,
                turns: 0,
                pos: boss,
            }],
            bounds: BoundingBox { min, max },
            collisions: Vec::new(),
            cells: 0,
        };
        kits.push(Kit {
            name: name.into(),
            kind: KitKind::Lair,
            pieces: vec![KitPiece {
                shape: Arc::new(shape),
                quantity: 1,
                weight: 1.0,
            }],
            bounds: None,
            skipped: Vec::new(),
            folder: String::new(),
            captured: false,
        });
    }
    crate::dungeons::Kits::new(kits, Arc::new(source), &[])
}

#[test]
fn dungeons_stand_on_a_flat_floor_with_their_cells() {
    let g = ground(3, 77).with_dungeons(made_up_kits());
    let mapped = g.mapped_dungeons();
    assert!(mapped.len() >= 10, "{}", mapped.len());
    for (hex, dungeon) in mapped.iter().take(6) {
        assert!(
            g.dungeons_of(*hex)
                .iter()
                .any(|d| d.origin == dungeon.origin)
        );
        let zone = g.zone_of(*hex).unwrap();
        assert_eq!(
            crate::dungeons::kit_biome(&dungeon.kit.name),
            Some(g.recipe().zones[zone].biome)
        );
        let floor = dungeon.floor();
        assert!(floor > SEA_LEVEL);
        let ([x0, z0], [x1, z1]) = dungeon.extent();
        assert_eq!((x1 - x0, z1 - z0), (8, 8));
        for x in x0..=x1 {
            for z in z0..=z1 {
                assert_eq!(g.height(x, z), floor, "({x}, {z})");
                assert!(g.top_solid(x, z) > floor);
            }
        }
        // The column holds the room: a floor, walls, air inside, a carve's air under the floor.
        let origin = column_origin(x0, z0);
        let column = g.column(origin).unwrap();
        for x in x0..=x1 {
            for z in z0..=z1 {
                let (lx, lz) = (x - origin[0], z - origin[1]);
                if !(0..16).contains(&lx) || !(0..16).contains(&lz) {
                    continue;
                }
                for y in floor - 2..=floor + 6 {
                    let got = column
                        .cell(lx as usize, usize::try_from(y).unwrap(), lz as usize)
                        .unwrap_or(AIR_CELL);
                    assert_eq!(got, g.cell(x, y, z), "({x}, {y}, {z})");
                }
                // Nothing grows on it.
                assert!(![8, 9, 34, 106].contains(&g.cell(x, floor + 1, z).kind));
            }
        }
        let spots = dungeon.spots();
        assert_eq!(spots.len(), 1);
        let (spot, at) = spots[0];
        assert_eq!(spot, crate::dungeons::Spot::Boss);
        assert_eq!(
            g.cell(at[0], at[1], at[2]).kind,
            0,
            "the boss stands in the room's air"
        );
        assert_eq!(
            g.cell(at[0], at[1] - 1, at[2]).kind,
            2,
            "on its grass floor"
        );
        assert_eq!(g.cell(at[0], at[1] - 2, at[2]), CAVE_AIR, "over the carve");
    }
    // The same ground places the same dungeons; a ground without kits has none, and its
    // profile and heights are those of before.
    let again = ground(3, 77).with_dungeons(made_up_kits());
    let origins = |g: &AdventureGround| {
        g.mapped_dungeons()
            .iter()
            .map(|(h, d)| (*h, d.origin))
            .collect::<Vec<_>>()
    };
    assert_eq!(origins(&g), origins(&again));
    let bare = ground(3, 77);
    assert!(bare.mapped_dungeons().is_empty());
    assert!(!bare.profile().contains("dungeons="));
    assert!(g.profile().contains("dungeons="));
    let (hex, dungeon) = &mapped[0];
    let _ = hex;
    let ([x0, z0], _) = dungeon.extent();
    assert_eq!(bare.height(x0 - 40, z0 - 40), g.height(x0 - 40, z0 - 40));
}

/// What grows or digs within [`dungeons::CLEAR_MARGIN`] of `g`'s mapped dungeons' pieces: the
/// ground cells, at or under each column's surface, that are neither the plain ground nor a
/// dungeon's, as (ore, cave air, other), and the decorations' cells in those columns.
fn natural_by_dungeons(g: &AdventureGround) -> ([u32; 3], u32) {
    use dungeons::CLEAR_MARGIN;
    let (mut under, mut grown) = ([0u32; 3], 0u32);
    let mut columns: HashMap<[i32; 2], ColumnData> = HashMap::new();
    for (_, dungeon) in g.mapped_dungeons() {
        let m = CLEAR_MARGIN;
        let ([x0, z0], [x1, z1]) = dungeon.extent();
        let (low, high) = ([x0 - m, z0 - m], [x1 + m, z1 + m]);
        let near = (low[0]..=high[0])
            .flat_map(|x| (low[1]..=high[1]).map(move |z| (x, z)))
            .filter(|&(x, z)| dungeon.covers(x, z, m))
            .collect::<Vec<_>>();
        for &(x, z) in &near {
            let origin = column_origin(x, z);
            let column = columns
                .entry(origin)
                .or_insert_with(|| g.column(origin).unwrap());
            let (lx, lz) = ((x - origin[0]) as usize, (z - origin[1]) as usize);
            let plain = g.profile_alone(x, z);
            for y in (plain.height - g.under_reach).max(4)..=plain.height {
                let cell = column.cell(lx, y as usize, lz).unwrap_or(AIR_CELL);
                if cell == plain.cell(y) || g.dungeon_cell(x, y, z).is_some() {
                    continue;
                }
                let kind = match cell {
                    Cell { kind: ORE_KIND, .. } => 0,
                    CAVE_AIR => 1,
                    _ => 2,
                };
                under[kind] += 1;
            }
        }
        for placed in g.placed_near(low, high) {
            grown += near
                .iter()
                .map(|&(x, z)| placed.column(x, z).count() as u32)
                .sum::<u32>();
        }
    }
    (under, grown)
}

#[test]
fn nothing_natural_digs_or_grows_inside_a_dungeons_footprint() {
    // This seed would show surface ore sunk into a footprint and caves under it. A tree's corner
    // over a footprint shows on no seed tried, as these lairs are wider than any made-up tree;
    // the decorations' count still guards it.
    let g = decorated(3, 77).with_dungeons(made_up_kits());
    assert!(g.mapped_dungeons().len() >= 10);
    assert_eq!(natural_by_dungeons(&g), ([0; 3], 0));
}

/// A made-up lair kit of every biome's name with a cellar under its floor (y counted from the plug,
/// the floor at −1): a 9 × 9 plate at y 0, a 5 × 5 cellar over x and z 2 to 6 with its floor at
/// −6 and its walls from −5 to −1, the boss's tag in it at [4, −5, 4], and one column of a carve
/// at [8, 0, 4] over a block at [8, −6, 4], nothing between them.
fn cellar_kits() -> (crate::dungeons::Kits, usize) {
    let mut cells = Vec::new();
    for x in 0..9 {
        for z in 0..9 {
            if [x, z] != [0, 0] && [x, z] != [8, 4] {
                cells.push(made_up_cell([x, 0, z], 2, 0x40_5060));
            }
            let (inside, rim) = (
                (2..=6).contains(&x) && (2..=6).contains(&z),
                [x, z].iter().any(|&at| at == 2 || at == 6),
            );
            if inside {
                cells.push(made_up_cell([x, -6, z], 3, 0));
            }
            if inside && rim {
                cells.extend((-5..=-1).map(|y| made_up_cell([x, y, z], 3, 0)));
            }
        }
    }
    cells.push(made_up_cell([8, -6, 4], 3, 0));
    // The piece writes its cells, its carve and its boss's tag.
    let written = cells.len() + 2;
    let bounds = [[0, -6, 0], [8, 0, 8]];
    let kits = made_up_lairs(
        &MADE_UP_KIT_NAMES,
        cells,
        vec![[8, 0, 4]],
        [4, -5, 4],
        bounds,
    );
    (kits, written)
}

#[test]
fn a_dungeons_rooms_under_its_floor_are_air_and_the_ground_stays_around_them() {
    use crate::dungeons::PlacedDungeon;
    use libretrv_content::dungeon::Kit;
    let (kits, written) = cellar_kits();
    let source = Arc::clone(kits.source());
    let g = ground(3, 77).with_dungeons(kits);
    let mapped = g.mapped_dungeons();
    assert!(mapped.len() >= 4, "{}", mapped.len());
    let mut columns: HashMap<[i32; 2], ColumnData> = HashMap::new();
    for (_, d) in mapped.iter().take(4) {
        let held = g.dungeon_cells(d);
        // The cell at the kit's `p` in the column's build, which `g.cell` agrees with.
        let mut at = |p: [i32; 3]| {
            let [x, y, z] = d.layout.placed[0].at(p);
            let [x, y, z] = [x + d.origin[0], y + d.origin[1], z + d.origin[2]];
            let origin = column_origin(x, z);
            let column = columns
                .entry(origin)
                .or_insert_with(|| g.column(origin).unwrap());
            let (lx, lz) = ((x - origin[0]) as usize, (z - origin[1]) as usize);
            let cell = column.cell(lx, y as usize, lz).unwrap_or(AIR_CELL);
            assert_eq!(cell, g.cell(x, y, z), "({x}, {y}, {z})");
            (cell, [x, y, z])
        };
        let plain = |[x, y, z]: [i32; 3]| g.profile_alone(x, z).cell(y);
        for x in 2..=6 {
            for z in 2..=6 {
                let rim = [x, z].iter().any(|&at| at == 2 || at == 6);
                for y in -6..=-1 {
                    let (cell, w) = at([x, y, z]);
                    if y == -6 || rim {
                        assert_eq!(
                            held.at(w[0], w[1], w[2]),
                            Some(Some(cell)),
                            "the kit's {w:?}"
                        );
                    } else {
                        assert_eq!(cell, CAVE_AIR, "the cellar's air at {w:?}");
                    }
                }
                let (cell, w) = at([x, -7, z]);
                assert_eq!(cell, plain(w), "the ground under the cellar at {w:?}");
            }
        }
        for y in -5..=-1 {
            let (cell, w) = at([8, y, 4]);
            assert_eq!(cell, CAVE_AIR, "a carve anchors its column's span: {w:?}");
        }
        let (_, [x, y, z]) = at([8, -6, 4]);
        assert_eq!(
            g.top_solid(x, z),
            y,
            "the top under a carve's air at ({x}, {z})"
        );
        for x in 0..9 {
            for z in 0..9 {
                if ![x, z].iter().any(|&at| at == 1 || at == 7) {
                    continue;
                }
                for y in -7..=-1 {
                    let (cell, w) = at([x, y, z]);
                    assert_eq!(cell, plain(w), "the ground beside the cellar at {w:?}");
                }
            }
        }
    }
    // Off a ground a piece holds what it writes; on one, 9 cellar columns of 5 cells, less the
    // boss's spot, and the carve's column's 5 more; a captured lair's no more.
    let d = &mapped[0].1;
    assert_eq!(d.cells(source.as_ref(), false).unwrap().len(), written);
    assert_eq!(d.cells(source.as_ref(), true).unwrap().len(), written + 49);
    let kit = Arc::new(Kit {
        captured: true,
        ..Kit::clone(&d.kit)
    });
    let captured = PlacedDungeon::new(kit, d.layout.clone(), d.origin);
    assert_eq!(
        captured.cells(source.as_ref(), true).unwrap().len(),
        written
    );
}

#[test]
fn a_dungeons_floor_lies_at_the_median_ground_around_it() {
    let g = ground(3, 77).with_dungeons(made_up_kits());
    let spread = crate::data::Data::builtin().tuning().dungeons.site_spread;
    let mapped = g.mapped_dungeons();
    assert!(!mapped.is_empty());
    for (_, d) in &mapped {
        // The natural ground 2 and 4 blocks out from each footprint's corners and sides' middles,
        // but beside or inside a footprint: the floor lies within 2 of its median (the floor is
        // the median of the whole ring, every 4 blocks; on ground rising and falling by up to the
        // spread, the corners' and middles' median strays from it by 2).
        let mut ring: Vec<i32> = d
            .footprints()
            .iter()
            .flat_map(|&(low, high)| {
                let middle = [(low[0] + high[0]) / 2, (low[1] + high[1]) / 2];
                [2, 4].into_iter().flat_map(move |out| {
                    let xs = [low[0] - out, middle[0], high[0] + out];
                    let zs = [low[1] - out, middle[1], high[1] + out];
                    xs.into_iter()
                        .flat_map(move |x| zs.map(|z| [x, z]))
                        .filter(move |&[x, z]| x != middle[0] || z != middle[1])
                })
            })
            .filter(|&[x, z]| !d.covers(x, z, 1))
            .map(|[x, z]| g.unpadded_height(x, z))
            .collect();
        ring.sort_unstable();
        let median = ring[ring.len() / 2];
        assert!(
            (d.floor() - median).abs() <= 2,
            "{}: floor {}, ring's median {median}",
            d.kit.name,
            d.floor()
        );
        let around = g.ground_around(d);
        // A lair's ground on a 3 × 3 grid over its box and in the ring rises and falls by the
        // tuning's spread at most (the made-up kits are all lairs).
        let ([x0, z0], [x1, z1]) = d.extent();
        let grid = |low: i32, high: i32| [low, low + (high - low) / 2, high];
        let under = grid(x0, x1)
            .into_iter()
            .flat_map(|x| grid(z0, z1).map(|z| g.unpadded_height(x, z)));
        let heights: Vec<i32> = under.chain(around).collect();
        let (low, high) = (heights.iter().min().unwrap(), heights.iter().max().unwrap());
        assert!(high - low <= spread, "{}: {low} to {high}", d.kit.name);
    }
}

#[test]
fn a_dungeons_edges_ease_back_to_the_ground_around_it() {
    use crate::worldgen::smoothstep;
    use dungeons::{FLOOR_RAMP_MOST, eased};
    // Alone over flat ground, from its floor to the ground at its ramp + 1, by 3 a column at most.
    let alone: Vec<i32> = (0..=9).map(|r| eased(0, [(r, 8, 16)]).0).collect();
    assert_eq!((alone[0], alone[9]), (16, 0));
    let falls = |w: &[i32]| w[1] <= w[0] && w[0] - w[1] <= 3;
    assert!(alone.windows(2).all(falls), "{alone:?}");
    // Two 6 apart, their floors 32 apart, with a lair's ramp and a large dungeon's or two lairs':
    // the blend steps 8 a column at most, where the nearest's floor would step 26.
    for far in [8, FLOOR_RAMP_MOST] {
        let between: Vec<i32> = (0..=6)
            .map(|r| eased(0, [(r, 8, 16), (6 - r, far, -16)]).0)
            .collect();
        assert_eq!((between[0], between[6]), (16, -16));
        assert!(
            between.windows(2).all(|w| (w[0] - w[1]).abs() <= 8),
            "ramps 8 and {far}: {between:?}"
        );
    }
    // In a world, out from the middle of each footprint's side, where no other ramp or lot is.
    let g = ground(3, 77).with_dungeons(made_up_kits());
    let (mut lines, mut steep) = (0, 0);
    for (_, d) in g.mapped_dungeons() {
        let (floor, ramp) = (d.floor(), d.ramp());
        for &(low, high) in d.footprints() {
            let middle = [(low[0] + high[0]) / 2, (low[1] + high[1]) / 2];
            for out in [[-1, 0], [1, 0], [0, -1], [0, 1]] {
                let side = |axis: usize| match out[axis] {
                    -1 => low[axis],
                    1 => high[axis],
                    _ => middle[axis],
                };
                let line: Vec<[i32; 2]> = (1..=ramp + 1)
                    .map(|r| [side(0) + out[0] * r, side(1) + out[1] * r])
                    .collect();
                let alone = line.iter().all(|&[x, z]| {
                    let near = g.dungeons_covering(x, z, FLOOR_RAMP_MOST);
                    let mut others = near.iter().filter(|o| o.origin != d.origin);
                    g.lot_of(x, z).is_none() && others.all(|o| o.reach(x, z) > o.ramp())
                });
                if !alone {
                    continue;
                }
                lines += 1;
                for (r, [x, z]) in (1..).zip(line) {
                    assert_eq!(d.reach(x, z), r);
                    let (natural, height) = (g.unpadded_height(x, z), g.height(x, z));
                    let at = format!("{} at ({x}, {z}), reach {r} of {ramp}", d.kit.name);
                    if r > ramp {
                        // No floor reaches it: its own height (a mesa's top, not the plain under
                        // it that the floors ease from).
                        assert_eq!(height, g.natural_at(x, z).height, "{at}");
                        continue;
                    }
                    let (low, high) = (floor.min(natural), floor.max(natural));
                    assert!((low..=high).contains(&height), "{at}: {height}");
                    let s = smoothstep(f64::from(r) / f64::from(ramp + 1));
                    let most = f64::from((natural - floor).abs()) * s + 1.0;
                    assert!(
                        f64::from((height - floor).abs()) <= most,
                        "{at}: floor {floor}, natural {natural}, height {height}"
                    );
                    steep += usize::from(r == 1 && (natural - floor).abs() >= 2);
                }
            }
        }
    }
    assert!(lines >= 8 && steep > 0, "{lines} lines, {steep} steep");
}

#[test]
fn a_ground_reads_each_dungeons_pieces_once_and_keeps_the_one_read_past_its_budget() {
    use crate::dungeons::{Kits, PieceSource, PlacedDungeon};
    use libretrv_content::dungeon::{Kit, PieceCells, PieceShape};
    use std::sync::atomic::{AtomicUsize, Ordering};
    /// A piece source counting its reads.
    struct Counting(Arc<dyn PieceSource>, AtomicUsize);
    impl PieceSource for Counting {
        fn cells(&self, shape: &PieceShape) -> Result<Arc<PieceCells>, crate::WorldError> {
            self.1.fetch_add(1, Ordering::Relaxed);
            self.0.cells(shape)
        }
    }
    let kits = made_up_kits();
    let counting = Arc::new(Counting(Arc::clone(kits.source()), AtomicUsize::new(0)));
    let kits = kits.list().iter().map(|kit| Kit::clone(kit)).collect();
    let kits = Kits::new(kits, Arc::clone(&counting) as Arc<dyn PieceSource>, &[]);
    let reads = || counting.1.load(Ordering::Relaxed);
    // A room in every hex it fits in, out to 5 rings; each dungeon's boss stands in its air.
    let hexes = (2..=5).flat_map(|ring| Hex::ORIGIN.ring(ring));
    let g = ground(3, 77)
        .with_dungeons(kits)
        .with_placed(hexes.map(|hex| (hex, "castle".to_owned())));
    // Worked out each time, past the memo of cells read (`CellMemo`), so that the pieces' reads
    // show.
    let ask = |g: &AdventureGround, dungeon: &PlacedDungeon| {
        let [x, y, z] = dungeon.spots()[0].1;
        assert_eq!(g.cell_anew(x, y, z).kind, 0);
    };
    let mut mapped = g.mapped_dungeons();
    assert!(mapped.len() >= 30, "{}", mapped.len());
    mapped.truncate(30);
    for _ in 0..2 {
        for (_, dungeon) in &mapped {
            ask(&g, dungeon);
        }
    }
    assert_eq!(reads(), 30, "each dungeon's pieces are read once");
    // A ground keeping fewer cells than a room holds keeps the room being read, and drops it for
    // the next.
    let tight = g.with_cells_budget(1);
    let (a, b) = (&mapped[0].1, &mapped[1].1);
    ask(&tight, a);
    ask(&tight, a);
    assert_eq!(reads(), 31);
    ask(&tight, b);
    ask(&tight, a);
    assert_eq!(reads(), 33);
}

#[test]
fn a_hex_holds_its_large_dungeon_in_its_square_and_lair_sites_by_its_biomes_row() {
    use crate::data::{Data, DungeonRow, SkullShares};
    use crate::dungeons::{KitClass, Kits, PlacedDungeon};
    use dungeons::{CLEAR_MARGIN, LARGE_SQUARE, MAP_RINGS};
    use libretrv_content::blueprint::BoundingBox;
    use libretrv_content::dungeon::{Kit, KitKind, PieceShape};
    use std::collections::BTreeSet;
    type Found = Vec<(Hex, Arc<[Arc<PlacedDungeon>]>)>;
    const VAULT: &str = "shrine/highlands/recipevault";
    // Made-up Highlands kits of the made-up room: a large hall 121 blocks across, wider than a
    // hex's cell holds with its margin, three lairs and an archive's recipe lair, its piece
    // weighed apart so that it is no copy of theirs.
    let rooms = made_up_kits();
    let kits = ["hall", "den", "nook", "cell"].map(|name| {
        let mut kit = Kit::clone(&rooms.list()[0]);
        kit.name = name.into();
        kit.kind = if name == "hall" {
            let shape = &kit.pieces[0].shape;
            let bounds = BoundingBox {
                min: [-60, -1, -60],
                max: [60, 3, 60],
            };
            kit.pieces[0].shape = Arc::new(PieceShape {
                bounds,
                ..PieceShape::clone(shape)
            });
            KitKind::Dungeon
        } else {
            KitKind::Lair
        };
        (kit, vec![Biome::Highlands])
    });
    let mut vault = Kit::clone(&rooms.list()[0]);
    (vault.name, vault.pieces[0].weight) = (VAULT.into(), 2.0);
    let vault = Kits::archive(vec![vault], Arc::clone(rooms.source()), &[]);
    let kits = Kits::with_biomes(kits.into(), Arc::clone(rooms.source())).join(vault);
    assert_eq!(kits.in_draw(Biome::Highlands, KitClass::Recipe).count(), 1);
    let tuning = Data::builtin().tuning().dungeons;
    // A gap between dungeons narrow enough that a hex holds its hall and both lairs.
    const NARROW: i32 = 6;
    // Every Highlands hex holds two lair sites and, from Adept on, its large dungeon and recipe
    // lairs while a recipe design is left.
    let world = |tier: u8, large_gap: i32, site_spread: i32| {
        let g = ground(tier, 77).with_dungeons(kits.clone());
        let g = g.with_placing(|rows, tuning| {
            let from_tier = ZoneLevel::new(1).unwrap();
            let lairs = vec![0.0, 0.0, 1.0];
            let row = DungeonRow {
                lairs,
                recipe: Some(1.0),
                large: 1.0,
                from_tier,
                air: None,
                mobs: true,
                density: 1.0,
                skulls: SkullShares::NONE,
                outposts: Vec::new(),
            };
            rows.insert(Biome::Highlands, row);
            (tuning.large_gap, tuning.site_spread) = (large_gap, site_spread);
            tuning.gap = NARROW;
        });
        let rings = (2..=MAP_RINGS).flat_map(|ring| g.spawn_hex().ring(ring));
        let highlands = |hex: &Hex| {
            let zone = g.zone_of(*hex).unwrap();
            g.recipe().zones[zone].biome == Biome::Highlands
        };
        let found: Found = rings
            .filter(highlands)
            .map(|hex| (hex, g.dungeons_of(hex)))
            .collect();
        (g, found)
    };
    let is_hall = |dungeon: &Arc<PlacedDungeon>| dungeon.kit.name == "hall";
    let is_vault = |dungeon: &Arc<PlacedDungeon>| dungeon.kit.name == VAULT;
    // How far the natural ground under a dungeon rises and falls, on a 3 × 3 grid over its box,
    // and in the ring around it.
    let spread = |g: &AdventureGround, dungeon: &PlacedDungeon| {
        let ([x0, z0], [x1, z1]) = dungeon.extent();
        let grid = |low: i32, high: i32| [low, low + (high - low) / 2, high];
        let heights = grid(x0, x1)
            .into_iter()
            .flat_map(|x| grid(z0, z1).map(|z| g.unpadded_height(x, z)));
        let heights: Vec<i32> = heights.chain(g.ground_around(dungeon)).collect();
        heights.iter().max().unwrap() - heights.iter().min().unwrap()
    };
    let (adept, found) = world(1, 0, tuning.site_spread);
    let every_hall: Vec<&Arc<PlacedDungeon>> = (found.iter())
        .flat_map(|(_, dungeons)| dungeons.iter().filter(|d| is_hall(d)))
        .collect();
    let mut full = None;
    let mut past_cell = 0;
    for (hex, dungeons) in &found {
        // The large dungeon first, then lairs, each of a design of its own.
        let names: BTreeSet<&str> = dungeons.iter().map(|d| d.kit.name.as_str()).collect();
        assert_eq!(names.len(), dungeons.len());
        assert!(dungeons.iter().skip(1).all(|d| !is_hall(d)));
        assert!(dungeons.len() <= 3, "{hex:?}");
        // The large dungeon's map record stands at its root's plug, not at its boss.
        let mut halls = dungeons.iter().filter(|d| is_hall(d));
        let boss = crate::dungeon_runs::boss_of;
        assert!(halls.all(|d| d.record_spot() == d.origin && boss(d) != Some(d.origin)));
        for (n, dungeon) in dungeons.iter().enumerate() {
            let ([x0, z0], [x1, z1]) = dungeon.extent();
            let m = CLEAR_MARGIN;
            let corners = [
                (x0 - m, z0 - m),
                (x0 - m, z1 + m),
                (x1 + m, z0 - m),
                (x1 + m, z1 + m),
            ];
            let in_cell =
                |(x, z): (i32, i32)| adept.layout().cell_at(x as f32 + 0.5, z as f32 + 0.5) == *hex;
            if is_hall(dungeon) {
                // The hall in the hex's square, its plug over the square's middle, wherever its
                // cell ends.
                let low = adept.large_square(*hex).unwrap();
                let middle = low.map(|v| v + LARGE_SQUARE / 2);
                assert_eq!([dungeon.origin[0], dungeon.origin[2]], middle);
                let high = low.map(|v| v + LARGE_SQUARE - 1);
                assert!(x0 >= low[0] && z0 >= low[1] && x1 <= high[0] && z1 <= high[1]);
                past_cell += usize::from(!corners.into_iter().all(in_cell));
            } else {
                // A lair inside the hex's cell, its margin included.
                for corner in corners {
                    assert!(in_cell(corner), "{} at {corner:?}", dungeon.kit.name);
                }
                // Apart from every hall, its hex's and its neighbours'.
                assert!(
                    every_hall
                        .iter()
                        .all(|hall| dungeons::far_apart(hall, dungeon, NARROW))
                );
            }
            for other in &dungeons[n + 1..] {
                assert!(dungeons::far_apart(dungeon, other, NARROW));
            }
            if !is_hall(dungeon) {
                assert!(spread(&adept, dungeon) <= tuning.site_spread);
            }
        }
        if dungeons.len() == 3 {
            full = Some(*hex);
        }
    }
    assert!(past_cell > 0, "some hall reaches past its hex's cell");
    // The recipe lair at the first site, a lair at the second once no recipe design is left.
    let full = full.expect("a hex holds its large dungeon and both lairs");
    assert!(adept.dungeons_of(full).iter().any(is_vault));
    // Each stands on its own flat floor.
    for dungeon in adept.dungeons_of(full).iter() {
        for &(low, high) in dungeon.footprints() {
            for x in low[0]..=high[0] {
                for z in low[1]..=high[1] {
                    assert_eq!(adept.height(x, z), dungeon.floor(), "({x}, {z})");
                }
            }
        }
    }
    // Where the tuning allows any rise and fall, some lair stands over ground steeper than that:
    // in tier 2, whose highlands hexes are the fjord's stepped hex columns (tier 1's rolling
    // highlands hold no lair site that steep).
    let (loose, anywhere) = world(2, 0, i32::MAX);
    let mut lairs = anywhere.iter().flat_map(|(_, dungeons)| dungeons.iter());
    assert!(lairs.any(|d| !is_hall(d) && spread(&loose, d) > tuning.site_spread));
    // The map lists every dungeon.
    let rings = (0..=MAP_RINGS).flat_map(|ring| adept.spawn_hex().ring(ring));
    let placed: usize = rings.map(|hex| adept.dungeons_of(hex).len()).sum();
    let mapped = adept.mapped_dungeons();
    assert_eq!(mapped.len(), placed);
    let listed = |hex: &Hex, dungeon: &PlacedDungeon| {
        let at =
            |(h, mapped): &(Hex, Arc<PlacedDungeon>)| h == hex && mapped.origin == dungeon.origin;
        mapped.iter().any(at)
    };
    assert!(
        found
            .iter()
            .all(|(hex, dungeons)| dungeons.iter().all(|d| listed(hex, d)))
    );
    // A Novice world's hexes hold their lairs, no large dungeon and no recipe lair.
    let (_, novice) = world(0, 0, tuning.site_spread);
    let either = |dungeon: &Arc<PlacedDungeon>| is_hall(dungeon) || is_vault(dungeon);
    assert!(
        novice
            .iter()
            .all(|(_, dungeons)| !dungeons.iter().any(either))
    );
    assert!(novice.iter().any(|(_, dungeons)| dungeons.len() == 2));
    // With the tuning's gap from the large dungeons, every lair's boss stands that far from every
    // one's plug; without it, some lair's stands nearer.
    let near_plug = |found: &Found| {
        let plugs: Vec<[i32; 3]> = (found.iter())
            .flat_map(|(_, dungeons)| dungeons.iter().filter(|d| is_hall(d)).map(|d| d.origin))
            .collect();
        let lairs =
            (found.iter()).flat_map(|(_, dungeons)| dungeons.iter().filter(|d| !is_hall(d)));
        lairs
            .filter(|lair| {
                let [bx, _, bz] = lair.spots()[0].1;
                let near = |[px, _, pz]: &[i32; 3]| (bx - px).pow(2) + (bz - pz).pow(2);
                plugs
                    .iter()
                    .any(|plug| near(plug) < tuning.large_gap.pow(2))
            })
            .count()
    };
    let (_, far) = world(1, tuning.large_gap, tuning.site_spread);
    assert_eq!(near_plug(&far), 0);
    assert!(near_plug(&found) > 0);
}

/// `g` with a made-up large dungeon in every hex of `biome`'s zones, and those within the map's
/// rings that stand on the sea (`AdventureGround::on_the_sea`).
fn ships_on_the_sea(
    g: AdventureGround,
    biome: Biome,
) -> (AdventureGround, Vec<Arc<crate::dungeons::PlacedDungeon>>) {
    use crate::data::{DungeonRow, SkullShares};
    use crate::dungeons::Kits;
    use dungeons::MAP_RINGS;
    use libretrv_content::dungeon::{Kit, KitKind};
    // made_up_kits' room as a large dungeon: its floor at its plug's level, x and z 0 to 8 from
    // it, a carve under its middle.
    let rooms = made_up_kits();
    let mut ship = Kit::clone(&rooms.list()[0]);
    (ship.name, ship.kind) = ("ship".into(), KitKind::Dungeon);
    let kits = Kits::with_biomes(vec![(ship, vec![biome])], Arc::clone(rooms.source()));
    let g = g.with_dungeons(kits).with_placing(|rows, _| {
        let row = DungeonRow {
            lairs: vec![1.0],
            recipe: None,
            large: 1.0,
            density: 1.0,
            from_tier: ZoneLevel::new(0).unwrap(),
            air: None,
            mobs: true,
            skulls: SkullShares::NONE,
            outposts: Vec::new(),
        };
        rows.insert(biome, row);
    });
    let rings = (1..=MAP_RINGS).flat_map(|ring| g.spawn_hex().ring(ring));
    let ships: Vec<_> = rings
        .filter(|&hex| (g.zone_of(hex)).is_some_and(|zone| g.recipe().zones[zone].biome == biome))
        .flat_map(|hex| g.dungeons_of(hex).to_vec())
        .filter(|ship| g.on_the_sea(ship))
        .collect();
    (g, ships)
}

#[test]
fn a_large_dungeon_whose_ring_lies_under_the_sea_stands_on_the_sea_over_its_water() {
    // made_up_kits' room as a large dungeon of the Lost Isles.
    let mut afloat = 0;
    for seed in [77, 78] {
        let (g, ships) = ships_on_the_sea(ground(3, seed), Biome::Isles);
        for ship in ships {
            // On the sea: its plug one cell over the sea's top, the sea and its floor under its
            // floor's cells as they were, no ground raised to it.
            assert!(ship.afloat());
            assert_eq!(ship.origin[1], SEA_LEVEL + 1);
            let (cells, mut carved) = (g.dungeon_cells(&ship), 0);
            let ([x0, z0], [x1, z1]) = ship.extent();
            for (x, z) in (x0..=x1).flat_map(|x| (z0..=z1).map(move |z| (x, z))) {
                let ground = g.natural_at(x, z).height;
                assert_eq!(g.height(x, z), ground);
                if ground >= SEA_LEVEL {
                    continue;
                }
                let cell = g.cell(x, SEA_LEVEL, z);
                if cells.at(x, SEA_LEVEL, z).is_some() {
                    assert_eq!(cell.kind, 0);
                    carved += 1;
                } else {
                    assert!(
                        crate::block_kinds::liquid(cell.kind),
                        "({x}, {z}): {cell:?}"
                    );
                }
            }
            assert!(carved <= 1);
            afloat += 1;
        }
    }
    assert!(afloat >= 5, "{afloat}");
}

/// Each ground reads its own sea level (notes/water/plan.md D4a): the legacy worlds the default
/// 60; the Everdark its file's 90, its sea's large dungeons afloat with their plug at 91; a ground
/// whose sea stands at 100 its plateau level with it and its plugs at 101.
#[test]
fn a_ground_reads_its_own_sea_level() {
    assert_eq!(ground(3, 77).sea_level(), SEA_LEVEL);
    // The captured world's seed (crate::worlds::adventure2's tests).
    let level = ZoneLevel::new(12).unwrap();
    let world = TierWorld::adventure2(crate::worlds::WorldKey::everdark(), level, 1_543_350_857);
    let everdark = AdventureGround::new(world, template()).unwrap();
    let forced = ground(3, 77).with_sea_level(100);
    // Its spawn zone's base, 92, lifted to the sea's top.
    assert_eq!((ground(3, 77).plateau(), forced.plateau()), (92, 100));
    for (g, biome, sea) in [
        (everdark, Biome::ShadowSea, 90),
        (forced, Biome::Isles, 100),
    ] {
        assert_eq!(g.sea_level(), sea);
        let (g, ships) = ships_on_the_sea(g, biome);
        assert!(!ships.is_empty(), "{biome}");
        for ship in ships {
            let [x, y, z] = ship.origin;
            assert!(ship.afloat());
            assert_eq!(y, sea + 1);
            assert_eq!(g.water_top(x, z), sea);
        }
    }
}

/// The Everdark at the captured world's seed, and the map columns at 64 of its hexes' sites:
/// 32 odd-odd hexes of its f21 2 zone (shadow_01, an alternate's hex where a file has
/// `sub_biomes`), then 32 of the other hexes, each in ring order.
fn everdark_sampled() -> (AdventureGround, Vec<[i32; 2]>) {
    let level = ZoneLevel::new(12).unwrap();
    let world = TierWorld::adventure2(crate::worlds::WorldKey::everdark(), level, 1_543_350_857);
    let g = AdventureGround::new(world, template()).unwrap();
    let odd = |hex: Hex| hex.q.rem_euclid(2) == 1 && hex.r.rem_euclid(2) == 1;
    let f21 = |zone: usize| g.recipe().zones[zone].official.map_or(0, |zone| zone.f21);
    let (mut gated, mut other) = (Vec::new(), Vec::new());
    for hex in (1..=12).flat_map(|ring| Hex::ORIGIN.ring(ring)) {
        let Some(zone) = g.layout().zone_of(hex) else {
            continue;
        };
        let [x, z] = g.layout().site(hex).map(|v| v.floor() as i32);
        let into = if odd(hex) && f21(zone) == 2 {
            &mut gated
        } else {
            &mut other
        };
        into.push(column_origin(x, z));
    }
    assert!(gated.len() >= 32, "{}", gated.len());
    let origins = gated.into_iter().take(32).chain(other.into_iter().take(32));
    (g, origins.collect())
}

/// The Everdark keeps one ground per zone (notes/water/plan.md D4c test 1): its file has no
/// `sub_biomes`, so its 64 sampled map columns encode as on main before the ground index.
#[test]
fn the_everdark_keeps_one_ground_per_zone() {
    let (g, origins) = everdark_sampled();
    let mut digest = FNV_START;
    for origin in origins {
        fold(&mut digest, &column_digest(&g, origin).to_le_bytes());
    }
    assert_eq!(digest, 0xf422_7dbb_b93b_46f8, "{digest:#018x}");
}

/// A world whose file has no `tint` table keeps its tint (notes/water/plan.md D12): the chunk floats
/// of a legacy world, the Everdark and the Sky Realm over 49 map columns, pinned on main before the
/// Drowned World's family tint.
#[test]
fn a_world_without_a_tint_table_keeps_its_tint() {
    let level = ZoneLevel::new(12).unwrap();
    let everdark = TierWorld::adventure2(crate::worlds::WorldKey::everdark(), level, 1_543_350_857);
    let mut digest = FNV_START;
    for g in [
        ground(3, 77),
        AdventureGround::new(everdark, template()).unwrap(),
        AdventureGround::new(TierWorld::sky(0x5eed), template()).unwrap(),
    ] {
        for (i, j) in (-3..=3).flat_map(|i| (-3..=3).map(move |j| (i, j))) {
            for k in 0..16 {
                for value in g.tint().chunk_floats([i * 368, j * 432], k) {
                    fold(&mut digest, &value.to_bits().to_le_bytes());
                }
            }
        }
    }
    assert_eq!(digest, 0x7132_ce34_78b8_1b25, "{digest:#018x}");
}

/// A Drowned World zone grounds its odd-odd hexes on its shallow row (notes/water/plan.md D4c test
/// 2): a column of a zone-1 odd-odd hex takes `flood_highlands_shallow_01`'s ground and one of an
/// even hex `flood_highlands_01`'s, as the recipe's slot says, both of zone 1 for what the zone
/// lists, and both make their map column. The placeholder rows build alike, so each ground is
/// told apart by the row key its shape was seeded with.
#[test]
fn a_drowned_world_odd_odd_hex_takes_its_shallow_ground() {
    let key = crate::worlds::WorldKey::of("drowned").unwrap();
    let world = TierWorld::adventure2(key, ZoneLevel::new(12).unwrap(), 2_058_216_969);
    let g = AdventureGround::new(world, template()).unwrap();
    let odd = |hex: Hex| hex.q.rem_euclid(2) == 1 && hex.r.rem_euclid(2) == 1;
    let keyed =
        |ground: usize, row: &str| g.shapes[ground].seeds.key == mix(g.seed ^ shapes::salt(row));
    let mut seen = [false; 2];
    for hex in (1..=12).flat_map(|ring| Hex::ORIGIN.ring(ring)) {
        let [x, z] = g.layout().site(hex).map(|v| v.floor() as i32);
        if g.layout().zone_of(hex) != Some(1) || g.layout().column_hex(x, z) != hex {
            continue;
        }
        let ground = g.ground_at(x, z).unwrap();
        let alt = g.recipe().zone_of_hex(g.layout(), hex).unwrap().alt;
        assert_eq!(
            (ground >= g.recipe().zones.len(), alt),
            (odd(hex), odd(hex)),
            "{hex:?}"
        );
        assert_eq!(g.zone_at(x, z), Some(1), "{hex:?}");
        let row = if odd(hex) {
            "flood_highlands_shallow_01"
        } else {
            "flood_highlands_01"
        };
        assert!(keyed(ground, row), "{hex:?}: {row}");
        if !seen[usize::from(odd(hex))] {
            g.column(column_origin(x, z)).unwrap();
            seen[usize::from(odd(hex))] = true;
        }
    }
    assert_eq!(seen, [true, true]);
}

/// A made-up lair as `trvcap lairs` packs one: its plug over a room sunk under the ground, the
/// room's air carved and the boss's tag on its floor in place of a carve, a wall `reach` blocks out
/// along x.
fn captured_lair(reach: i32) -> Vec<u8> {
    use libretrv_content::blueprint::{Colour, Voxel, encode};
    use libretrv_content::dungeon::{CARVE, PLUG, TAG};
    let voxel = |pos, block_type, b| Voxel {
        pos,
        block_type,
        colour: Colour {
            r: 0x70,
            g: 0x20,
            b,
        },
        flags: 0,
    };
    let mut voxels = vec![voxel([0, 0, 0], PLUG, 0)];
    for x in -2..=2 {
        for z in -2..=2 {
            voxels.push(voxel([x, -5, z], 21, 0x30));
            voxels.extend((-4..0).map(|y| voxel([x, y, z], CARVE, 0)));
        }
    }
    voxels.extend((3..=reach).map(|x| voxel([x, 0, 0], 21, 0x30)));
    voxels.push(voxel([0, -4, 0], TAG, 4));
    encode(&libretrv_content::Blueprint::from_voxels(
        voxels,
        Vec::new(),
    ))
    .unwrap()
}

#[test]
fn captured_lairs_stand_in_their_biomes_by_design_with_their_bosses_in_their_sunk_rooms() {
    use crate::dungeons::{FilePieces, Kits, Spot, kit_biome, kit_design, lair_biome};
    use libretrv_content::dungeon::{KitLimits, load_lairs};
    let folder = tempfile::tempdir().unwrap();
    let names = "highlands_1_A highlands_1_B highlands_1_C highlands_1_D highlands_2_A pirate_1_A";
    for name in names.split(' ').chain(["outpost_1_A"]) {
        let reach = if name == "highlands_2_A" { 26 } else { 4 };
        let path = folder.path().join(format!("{name}.blueprint"));
        std::fs::write(path, captured_lair(reach)).unwrap();
    }
    std::fs::write(folder.path().join("lairs.jsonl"), "{}\n").unwrap();
    let (lairs, failed) = load_lairs(folder.path(), &KitLimits::DEFAULT).unwrap();
    assert!(failed.is_empty(), "{failed:?}");
    let lairs = Kits::lairs(lairs, Arc::new(FilePieces::new(KitLimits::DEFAULT)), &[]);
    assert_eq!(lairs.list().len(), 7);
    let pirate: Vec<&str> = lairs
        .in_biome(Biome::Isles)
        .map(|kit| kit.name.as_str())
        .collect();
    assert_eq!(pirate, ["pirate_1_a"]);
    assert_eq!(lair_biome("frontier_1_a"), Some(Biome::Frontier));
    let outpost = |kit: &Arc<libretrv_content::dungeon::Kit>| kit.name.starts_with("outpost");
    assert!(Biome::ALL.iter().all(|&b| !lairs.in_biome(b).any(outpost)));
    // Every hex out to 8 rings asks for a lair of its biome.
    let hexes: Vec<Hex> = (2..=8).flat_map(|ring| Hex::ORIGIN.ring(ring)).collect();
    let g = ground(1, 1)
        .with_dungeons(made_up_kits().join(lairs))
        .with_placed(hexes.iter().map(|&hex| (hex, "lair".to_owned())));
    let mut designs: BTreeMap<String, usize> = BTreeMap::new();
    let mut sunk = 0;
    for hex in hexes {
        let Some(dungeon) = g.dungeons_of(hex).first().cloned() else {
            continue;
        };
        let name = &dungeon.kit.name;
        let biome = g.recipe().zones[g.zone_of(hex).unwrap()].biome;
        assert_eq!(lair_biome(name).or(kit_biome(name)), Some(biome), "{name}");
        *designs.entry(kit_design(name).to_owned()).or_default() += 1;
        if !name.starts_with("highlands_") {
            continue;
        }
        // The boss stands in its room's air on its floor, under the ground.
        let (spot, [x, y, z]) = dungeon.spots()[0];
        assert_eq!(spot, Spot::Boss);
        assert!(y < dungeon.floor());
        assert_eq!(g.cell(x, y, z).kind, 0, "{name} at ({x}, {y}, {z})");
        assert_eq!(g.cell(x, y - 1, z).kind, 23);
        sunk += 1;
    }
    assert!(sunk > 10, "{sunk}");
    // A design is drawn first: highlands_1's four variations stand no more often than
    // highlands_2, which reaches past a lair's bounds, or the castle.
    let [one, two, castle] = ["highlands_1", "highlands_2", "castle"].map(|d| designs[d]);
    assert!(one < 2 * two.min(castle), "{designs:?}");
}

#[test]
fn a_lair_s_traps_and_decorations_stand_with_their_records_beside_the_plants() {
    use crate::block_kinds::PLANTS;
    use crate::dungeons::{FilePieces, Kits};
    use libretrv_content::blueprint::{BlueprintEntity, Colour, Voxel, encode};
    use libretrv_content::dungeon::{KitLimits, PLUG, TRAP_KINDS, load_lairs};
    // On a floor by the plug, each with a record: a line turret turned once and cut while off
    // (fourth byte 8 | 7), a plain spike and a barricade, each a bare one; a decoration, its
    // record naming its prefab, and a station.
    let voxel = |pos, block_type, b, flags| Voxel {
        pos,
        block_type,
        colour: Colour { r: 0, g: 0, b },
        flags,
    };
    let deco = b"\x68\x04deco\x1e".to_vec();
    let anchors = [
        ([0, 0, 2], 152, 1, 8 | 7, vec![0x1E]),
        ([2, 0, 0], 150, 0, 0, vec![0x1E]),
        ([-2, 0, 0], 157, 0, 0, vec![0x1E]),
        ([0, 0, -2], 4, 0, 0, deco.clone()),
        ([1, 0, -1], 5, 0, 0, b"\x08\x07station\x1e".to_vec()),
    ];
    let floor = (-2..=2).flat_map(|x| (-2..=2).map(move |z| voxel([x, -1, z], 21, 0x30, 0)));
    let anchored = anchors.iter().map(|a| voxel(a.0, a.1, a.2, a.3));
    let voxels = floor.chain([voxel([0, 0, 0], PLUG, 0, 0)]).chain(anchored);
    let records = anchors.iter().map(|(pos, .., body)| BlueprintEntity {
        pos: *pos,
        data: body.clone(),
    });
    let lair = libretrv_content::Blueprint::from_voxels(voxels, records.collect());
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("highlands_1_A.blueprint");
    std::fs::write(path, encode(&lair).unwrap()).unwrap();
    let (lairs, _) = load_lairs(folder.path(), &KitLimits::DEFAULT).unwrap();
    let lairs = Kits::lairs(lairs, Arc::new(FilePieces::new(KitLimits::DEFAULT)), &[]);
    let hexes: Vec<Hex> = (2..=4).flat_map(|ring| Hex::ORIGIN.ring(ring)).collect();
    let g = ground(1, 1)
        .with_dungeons(lairs)
        .with_placed(hexes.iter().map(|&hex| (hex, "highlands_1_a".to_owned())));
    let (mut turns, mut plants) = (std::collections::BTreeSet::new(), 0);
    for dungeon in hexes.iter().flat_map(|&hex| g.dungeons_of(hex).to_vec()) {
        let placed = dungeon.layout.placed[0];
        let at = |p| {
            let [x, y, z] = placed.at(p);
            let [ox, oy, oz] = dungeon.origin;
            [x + ox, y + oy, z + oz]
        };
        // The turret faces its own turn plus its piece's, and is on; the spike is hard.
        let [x, y, z] = at([0, 0, 2]);
        let turret = g.cell(x, y, z);
        let turn = u32::from((1 + placed.turns) & 3);
        assert_eq!((turret.kind, turret.data >> 24 & 0x1F), (152, turn << 3));
        let [sx, sy, sz] = at([2, 0, 0]);
        let spike = g.cell(sx, sy, sz);
        assert_eq!((spike.kind, spike.data & 0x00FF_FFFF), (150, 8));
        let [bx, by, bz] = at([-2, 0, 0]);
        assert_eq!(g.cell(bx, by, bz).kind, 157);
        turns.insert(placed.turns);
        // The decoration stands with its record; the station leaves neither cell nor record.
        let stands = |p| {
            let [x, y, z] = at(p);
            let origin = column_origin(x, z);
            let k = usize::try_from(y / 16).unwrap();
            let records = g.column(origin).unwrap().records(k).unwrap().block_entities;
            let local = [x - origin[0], y % 16, z - origin[1]];
            let body = records.into_iter().find(|r| r.pos == local);
            (g.cell(x, y, z).kind, body.map(|r| r.body))
        };
        assert_eq!(stands([0, 0, -2]), (4, Some(deco.clone())));
        assert_eq!(stands([1, 0, -1]), (0, None));
        // The turret's chunk holds its record, and the plants' around it.
        let origin = column_origin(x, z);
        let column = g.column(origin).unwrap();
        let k = usize::try_from(y / 16).unwrap();
        let records = column.records(k).unwrap().block_entities;
        let local = [x - origin[0], y % 16, z - origin[1]];
        assert!(records.iter().any(|r| r.pos == local && r.body == [0x1E]));
        for record in &records {
            let [lx, ly, lz] = record.pos.map(|v| usize::try_from(v).unwrap());
            let kind = column.cell(lx, k * 16 + ly, lz).unwrap().kind;
            // The plants, the plant of kind 64 among them.
            let plant = PLANTS.contains(&kind) || kind == 64;
            assert!(plant || TRAP_KINDS.contains(&kind) || kind == 4, "{kind}");
            plants += usize::from(plant);
        }
    }
    assert!(turns.len() > 1 && plants > 0, "{turns:?} {plants}");
}

/// Trees of a made-up blueprint under every name the biomes grow: a trunk of kind 21, five
/// voxels high, under a glass voxel.
fn glass_topped_trees() -> Arc<Decorations> {
    use libretrv_content::blueprint::{Colour, Voxel};
    let voxel = |y, block_type| Voxel {
        pos: [0, y, 0],
        block_type,
        colour: Colour {
            r: 0x50,
            g: 0x30,
            b: 0x10,
        },
        flags: 0,
    };
    let blueprint = libretrv_content::Blueprint {
        version: 5,
        origin: Some([0, 0, 0]),
        bounds: None,
        voxels: (0..5).map(|y| voxel(y, 21)).chain([voxel(5, 18)]).collect(),
        entities: Vec::new(),
    };
    let names = decorations::growth_names().into_iter();
    Arc::new(Decorations::new(
        names.map(|name| Decoration::from_blueprint(name, &blueprint)),
    ))
}

#[test]
fn a_shed_terrain_makes_its_columns_and_cells_again_the_same() {
    use crate::block::{BlockCatalog, BlockKey};
    use crate::columns::{ColumnSet, ColumnTerrain};
    use crate::geom::BlockPos;
    let g = ground(3, 77)
        .with_decorations(glass_topped_trees())
        .with_dungeons(made_up_kits());
    let catalog = BlockCatalog::from_keys([BlockKey::path("placeable/block/color/b")]).unwrap();
    let set = ColumnSet::adventure(g.clone(), []).unwrap();
    let terrain = ColumnTerrain::from_set(set, &catalog, g.spawn_column()).unwrap();
    let (_, dungeon) = &g.mapped_dungeons()[0];
    let ([x0, z0], _) = dungeon.extent();
    let [sx, sz] = g.spawn_column();
    let origins = [column_origin(sx, sz), column_origin(x0, z0)];
    let cells: Vec<BlockPos> = (0..40)
        .map(|y| BlockPos::new(x0 + 1, dungeon.floor() - 10 + y, z0 + 1))
        .collect();
    let read = || {
        let blobs: Vec<Vec<u8>> = origins
            .iter()
            .map(|&origin| {
                terrain
                    .encode_column(origin, false, &[])
                    .unwrap()
                    .column
                    .to_vec()
            })
            .collect();
        let cells: Vec<_> = cells.iter().map(|&pos| terrain.cell_at(pos)).collect();
        (blobs, cells)
    };
    let before = read();
    let made = terrain.memo_counts().made;
    assert_eq!(read(), before);
    assert_eq!(terrain.memo_counts().made, made, "kept the second time");
    terrain.shed();
    assert_eq!(read(), before);
    assert_eq!(
        terrain.memo_counts().made,
        made + origins.len() as u64,
        "made again"
    );
}

#[test]
fn a_dungeon_wall_and_floor_reach_the_client_with_the_no_item_bit_and_a_leaf_does_not() {
    use crate::block::{BlockCatalog, BlockKey};
    use crate::columns::{ColumnSet, ColumnTerrain, NO_ITEM_CELL_BIT};
    use crate::geom::BlockPos;
    use libretrv_content::kiwi::{self, KiwiColumn};
    let g = ground(3, 77)
        .with_decorations(glass_topped_trees())
        .with_dungeons(made_up_kits());
    let catalog = BlockCatalog::from_keys([BlockKey::path("placeable/block/color/b")]).unwrap();
    let set = ColumnSet::adventure(g.clone(), []).unwrap();
    let terrain = ColumnTerrain::from_set(set, &catalog, g.spawn_column()).unwrap();
    // The cell the client is sent at a position, the same with the protection switch on and off,
    // and the world's own cell there each time.
    let sent = |[x, y, z]: [i32; 3]| {
        let origin = column_origin(x, z);
        let (lx, lz) = ((x - origin[0]) as usize, (z - origin[1]) as usize);
        let [protected, open] = [false, true].map(|open| {
            let blob = terrain.encode_column(origin, open, &[]).unwrap().column;
            let column = KiwiColumn::decode(&kiwi::inflate_column(&blob).unwrap()).unwrap();
            let cell = column.cell(lx, y as usize, lz).unwrap_or(AIR_CELL);
            let pos = BlockPos::new(x, y, z);
            assert_eq!(terrain.shown_cell(pos, open), Some(cell), "{pos:?}");
            cell
        });
        assert_eq!(protected, open);
        protected
    };
    let marked = |cell: Cell| cell.data & NO_ITEM_CELL_BIT != 0;
    // A dungeon's wall: a structure, kind 23, with the bit and the kit's colour.
    let (_, dungeon) = &g.mapped_dungeons()[0];
    let ([x0, z0], _) = dungeon.extent();
    let wall = sent([x0, dungeon.floor() + 2, z0]);
    assert_eq!((wall.kind, wall.data & 0x00FF_FFFF), (23, 0x70_8090));
    assert!(marked(wall));
    // A pillar's kit stone and dirt: hard stone and hard dirt, with the bit.
    let pillar = [1, 2].map(|up| sent([x0 + 1, dungeon.floor() + 1 + up, z0 + 1]));
    assert_eq!(
        pillar.map(|cell| (cell.kind, marked(cell))),
        [(51, true), (50, true)]
    );
    // Its grass floor, under the boss's spot, stays grass, with the bit too.
    let (_, [bx, by, bz]) = dungeon.spots()[0];
    let floor = sent([bx, by - 1, bz]);
    assert_eq!((floor.kind, marked(floor)), (2, true));
    // A tree's kind-21 trunk is clear, its glass marked.
    let [x, y, z] = g
        .decorations_in([-1_200, -1_200], [1_200, 1_200])
        .into_iter()
        .map(|placed| placed.origin)
        .find(|&[x, _, z]| g.dungeons_covering(x, z, 0).is_empty())
        .expect("a tree");
    let leaf = sent([x, y + 1, z]);
    assert_eq!((leaf.kind, marked(leaf)), (21, false));
    let glass = sent([x, y + 5, z]);
    assert_eq!((glass.kind, marked(glass)), (18, true));
}

#[test]
fn a_novice_worlds_lots_are_pits_of_the_cornerstone_base_each_with_its_plot() {
    let data = crate::data::Data::builtin();
    let g = decorated(0, 31)
        .with_dungeons(made_up_kits())
        .with_lots(data);
    let plots = g.plots();
    let zone = |plot: &PlotSpec| {
        let zone = g.zone_at(plot.origin[0] + 8, plot.origin[1] + 8).unwrap();
        &g.recipe().zones[zone]
    };
    let start: Vec<&PlotSpec> = plots
        .iter()
        .filter(|p| zone(p).role == ZoneRole::Start)
        .collect();
    assert!(start.len() >= 10, "{} of {}", start.len(), plots.len());
    assert!(plots.len() > start.len(), "the biomes hold lots too");
    let lots: std::collections::BTreeSet<[i32; 2]> = plots.iter().map(|p| p.origin).collect();
    for plot in &plots {
        let [x, z] = plot.origin;
        let beside = [[x - 16, z], [x + 16, z], [x, z - 16], [x, z + 16]];
        assert!(
            !beside.iter().any(|n| lots.contains(n)),
            "{plot:?} shares an edge"
        );
        assert!(plot.floor > SEA_LEVEL + 2 && plot.facing < 4, "{plot:?}");
        // None in a zone without a share, as the sea ring.
        let zone = zone(plot);
        assert!(
            zone.role == ZoneRole::Start || data.lots(zone.biome) > 0.0,
            "{plot:?} in {:?}",
            zone.biome
        );
    }
    // Under the floor the base, 51 deep; over it air where no tree reaches, and no tree stands
    // in it; the plot's lot.
    let reaching = |plot: &PlotSpec| {
        let [x0, z0] = plot.origin;
        g.decorations_in(plot.origin, [x0 + 15, z0 + 15])
    };
    for plot in start.iter().take(3) {
        let [x0, z0] = plot.origin;
        let inside = |x: i32, z: i32| (x0..x0 + 16).contains(&x) && (z0..z0 + 16).contains(&z);
        assert!(
            reaching(plot)
                .iter()
                .all(|tree| !inside(tree.origin[0], tree.origin[2]))
        );
        let column = g.column(plot.origin).unwrap();
        for (x, z) in (0..16).flat_map(|x| (0..16).map(move |z| (x, z))) {
            let cell = |y: i32| column.cell(x, y as usize, z).unwrap();
            for y in plot.floor - LOT_DEPTH..plot.floor {
                assert_eq!(cell(y), LOT_BASE, "{plot:?} ({x}, {y}, {z})");
            }
            assert_ne!(cell(plot.floor - LOT_DEPTH - 1).kind, LOT_BASE.kind);
            let (wx, wz) = (x0 + x as i32, z0 + z as i32);
            assert_eq!(g.cell(wx, plot.floor - 1, wz), LOT_BASE);
            if g.decorations_in([wx, wz], [wx, wz]).is_empty() {
                assert!((plot.floor..256).all(|y| cell(y).kind == 0), "{plot:?}");
                assert_eq!(g.top_solid(wx, wz), plot.floor - 1);
            }
        }
    }
    // A tree beside a lot reaches over it.
    let reached = plots
        .iter()
        .find(|plot| !reaching(plot).is_empty())
        .unwrap();
    let column = g.column(reached.origin).unwrap();
    let over = |(x, z): (usize, usize)| {
        (reached.floor..256).any(|y| column.cell(x, y as usize, z).unwrap().kind == 21)
    };
    assert!((0..16).flat_map(|x| (0..16).map(move |z| (x, z))).any(over));
    // The lots name the ground's profile, and a ground without them stays as it was.
    assert!(g.profile().contains(" lots="));
    assert!(!decorated(0, 31).profile().contains(" lots="));
}

/// The Sky Realm's ground is air over the void but for its arrival island: a made-up one-piece
/// kit stamped at the arrival's origin and turn, hardened, protected, with its station; without
/// the archive the stand-in, of the arrival's height.
#[test]
fn the_sky_realm_is_air_but_its_arrival_island() {
    use libretrv_content::blueprint::BoundingBox;
    use libretrv_content::dungeon::{
        Joint, Kit, KitKind, KitPiece, PieceCell, PieceCells, PieceObject, PieceShape,
    };
    use sky::{ARRIVAL_ORIGIN, STAND_IN_TOP};

    let world = TierWorld::sky(0x5eed);
    let stand_in = AdventureGround::new(world, template()).unwrap();
    let [sx, sz] = stand_in.spawn_column();
    assert_eq!([sx, sz], [64, -64]);
    assert_eq!(stand_in.top_solid(sx, sz), STAND_IN_TOP);
    assert_eq!(stand_in.plateau(), STAND_IN_TOP);
    assert!(
        stand_in
            .profile()
            .starts_with("sky/5 seed=24301 recipe=1 land=")
    );
    assert!(stand_in.profile().contains(" stand-in="));
    // Air of light 15 over the void: no bedrock, sea or floor, near or far.
    for (x, z) in [(sx, sz), (300, -300), (-2_000, 4_000)] {
        for y in [0, 1, 2, 19] {
            assert_eq!(stand_in.cell(x, y, z), AIR_CELL, "{x} {y} {z}");
        }
    }

    // A piece of stone under grass, its plug a cell up and a station on its corner.
    let path = std::path::PathBuf::from("arrival.blueprint");
    let cells = [([1, 0, 2], 3), ([1, 1, 2], 2), ([0, 0, 0], 3)];
    let mut source = crate::dungeons::MemoryPieces::new();
    let object = PieceObject {
        pos: [1, 2, 2],
        prefab: "placeable/zq_station_interactive".into(),
        turns: 0,
    };
    source.insert(
        path.clone(),
        PieceCells {
            cells: cells
                .iter()
                .map(|&(pos, kind)| PieceCell { pos, kind, data: 0 })
                .collect(),
            objects: vec![object],
            ..PieceCells::default()
        },
    );
    let joint = |pos| Joint {
        number: 0,
        turns: 0,
        pos,
    };
    let shape = PieceShape {
        name: "arrival".into(),
        path,
        plug: joint([0, 1, 0]),
        sockets: Vec::new(),
        tags: Vec::new(),
        bounds: BoundingBox {
            min: [0, 0, 0],
            max: [1, 2, 2],
        },
        collisions: Vec::new(),
        cells: 3,
    };
    let kit = Arc::new(Kit {
        name: "arrival".into(),
        kind: KitKind::Lair,
        pieces: vec![KitPiece {
            shape: Arc::new(shape),
            quantity: 1,
            weight: 1.0,
        }],
        bounds: None,
        skipped: Vec::new(),
        folder: String::new(),
        captured: true,
    });
    let g = stand_in.with_arrival(kit, &source).unwrap();
    // Turned twice about the origin: (1, 2) lands at (-1, -2) from it.
    let [ox, oy, oz] = ARRIVAL_ORIGIN;
    let (x, z) = (ox - 1, oz - 2);
    let (stone, grass) = (g.cell(x, oy, z), g.cell(x, oy + 1, z));
    assert_eq!(
        (stone.kind, grass.kind),
        (crate::dungeons::HARD_STONE_KIND, 2)
    );
    let bits = crate::columns::NO_ITEM_CELL_BIT | crate::columns::PROTECTED_CELL_BIT;
    assert!([stone, grass].iter().all(|cell| cell.data & bits == bits));
    assert_eq!(g.top_solid(x, z), oy + 1);
    assert_eq!(g.cell(x, oy + 2, z), AIR_CELL);
    assert_eq!(
        g.cell(sx, STAND_IN_TOP, sz),
        AIR_CELL,
        "the stand-in is gone"
    );
    let sky = g.sky().unwrap();
    let station = &sky.objects()[0];
    assert_eq!(station.cell.to_array(), [x, oy + 2, z]);
    assert_ne!(
        g.profile(),
        AdventureGround::new(world, template()).unwrap().profile()
    );
    // Its column reads as its cells.
    let column = g.column(crate::columns::column_origin(x, z)).unwrap();
    let local = |v: i32| usize::try_from(v.rem_euclid(16)).unwrap();
    let at = column.cell(local(x), usize::try_from(oy).unwrap(), local(z));
    assert_eq!(at, Some(stone));
}

/// The Sky Realm's zones as the official world's measure (docs/worldgen.md section 11): nothing
/// below `y` 20 and no floor; the arrival's hex all but empty; an islands' hex a third ground,
/// its islands' tops at the official levels; a slab's hex all ground, its top about 100.
#[test]
fn the_sky_realm_floats_islands_and_a_slab_over_the_void() {
    let g = AdventureGround::new(TierWorld::sky(0x5eed), template()).unwrap();
    let sky = g.sky().unwrap();
    let hexes: Vec<Hex> = (0..6).flat_map(|ring| Hex::ORIGIN.ring(ring)).collect();
    let first = |zone: usize| *hexes.iter().find(|&&h| g.zone_of(h) == Some(zone)).unwrap();
    let [slab, islands, arrival] = [first(0), first(1), first(2)];
    assert_eq!(arrival, Hex::ORIGIN);
    // Every other block column of each hex's cell: its share without a cell and its tops.
    let measure = |hex: Hex| {
        let [cx, cz] = g.layout().site(hex);
        let (mut columns, mut empty, mut tops) = (0, 0, Vec::new());
        for x in (cx as i32 - 130..cx as i32 + 130).step_by(2) {
            for z in (cz as i32 - 130..cz as i32 + 130).step_by(2) {
                if g.layout().warped_cell_at(x as f32 + 0.5, z as f32 + 0.5) != hex {
                    continue;
                }
                let cells = sky.column_cells(x, z);
                assert!(cells.iter().all(|&(y, _)| y >= 20), "({x}, {z})");
                assert_eq!(g.cell(x, 0, z), AIR_CELL);
                columns += 1;
                match cells.last() {
                    Some(&(top, _)) => tops.push(top),
                    None => empty += 1,
                }
            }
        }
        tops.sort_unstable();
        (f64::from(empty) / f64::from(columns), tops)
    };
    let (empty, _) = measure(arrival);
    assert!(empty > 0.85, "the arrival's hex: {empty}");
    let (empty, tops) = measure(islands);
    assert!((0.4..0.9).contains(&empty), "an islands' hex: {empty}");
    assert!(tops.iter().all(|top| (26..=210).contains(top)), "{tops:?}");
    let (empty, tops) = measure(slab);
    assert!(empty < 0.02, "a slab's hex: {empty}");
    let median = tops[tops.len() / 2];
    assert!((94..=108).contains(&median), "the slab's top: {median}");
    // The same world anew holds the same ground.
    let again = AdventureGround::new(TierWorld::sky(0x5eed), template()).unwrap();
    let [x, z] = g.layout().site(islands).map(|v| v as i32);
    assert_eq!(
        again.sky().unwrap().column_cells(x, z),
        sky.column_cells(x, z)
    );
}

/// The Sky Realm's ore, plants and lots as the official world's (docs/worldgen.md sections 8 and
/// 11): mounds of at most 35 cells on the islands' tops, about half at the cap, 3 or 4 layers
/// tall, their top a block over the ground, built of pairs, no two seeds within 12, 1.34 per
/// 1,000 grass- or dirt-topped columns, none on the big island; twice the node scale, caps of 70
/// and more ore; the radiant plants on the grass with their block entities; lots on the big
/// island alone.
#[test]
fn the_sky_realms_islands_hold_mounds_of_sky_ore_and_the_big_island_its_lots() {
    let g = AdventureGround::new(TierWorld::sky(0x5eed), template()).unwrap();
    let sky = g.sky().unwrap();
    let (low, high) = ([-1_400, -1_400], [-377, -377]);
    let nodes = g.ore_nodes_near(low, high);
    let inside = |n: &&Arc<ore::OreNode>| {
        (low[0]..=high[0]).contains(&n.seed[0]) && (low[1]..=high[1]).contains(&n.seed[2])
    };
    let seeded: Vec<&Arc<ore::OreNode>> = nodes.iter().filter(inside).collect();
    // Every other column of the box: those a seed may stand on.
    let mut eligible = 0;
    for x in (low[0]..=high[0]).step_by(2) {
        for z in (low[1]..=high[1]).step_by(2) {
            let biome = sky.land().biome_at(x, z);
            if let Some((_, true)) = sky.land().natural_top(x, z) {
                eligible += 4 * u32::from(biome == Some(Biome::RadiantIslands));
            }
        }
    }
    let rate = seeded.len() as f64 * 1_000.0 / f64::from(eligible);
    assert!((1.14..=1.54).contains(&rate), "{rate} of {eligible}");
    let (mut capped, mut cells, mut paired, mut on_top) = (0, 0, 0, 0);
    let (mut big, mut layered) = (0, 0);
    for (i, node) in seeded.iter().enumerate() {
        assert_eq!(g.zone_at(node.seed[0], node.seed[2]), Some(1));
        assert!(node.len() <= 35);
        capped += usize::from(node.len() == 35);
        let ys: Vec<i32> = node.cells().map(|(at, _)| at[1]).collect();
        let (bottom, top) = (*ys.iter().min().unwrap(), *ys.iter().max().unwrap());
        big += usize::from(node.len() >= 20);
        layered += usize::from(node.len() >= 20 && (3..=4).contains(&(top - bottom + 1)));
        on_top += usize::from(top == node.seed[1] + 1);
        for (at, value) in node.cells() {
            assert_eq!(value, 8);
            cells += 1;
            let beside = [(1, 0), (-1, 0), (0, 1), (0, -1)];
            paired += usize::from(
                beside
                    .iter()
                    .any(|&(dx, dz)| node.at(at[0] + dx, at[1], at[2] + dz).is_some()),
            );
            // The ground holds it.
            let held = sky.column_cells(at[0], at[2]);
            assert!(held.contains(&(at[1], ore_cell(8))), "{at:?}");
        }
        for other in &seeded[i + 1..] {
            let (dx, dz) = (node.seed[0] - other.seed[0], node.seed[2] - other.seed[2]);
            assert!(dx * dx + dz * dz >= 144, "{:?} {:?}", node.seed, other.seed);
        }
    }
    let share = capped as f64 / seeded.len() as f64;
    assert!((0.45..=0.6).contains(&share), "at the cap {share}");
    assert!(
        layered * 100 >= big * 95,
        "{layered} of {big} in 3 or 4 layers"
    );
    assert!(paired * 100 > cells * 98, "{paired} of {cells}");
    assert!(
        on_top * 10 > seeded.len() * 6,
        "{on_top} of {}",
        seeded.len()
    );
    // Twice the size: caps of 70, and more ore.
    let twice = AdventureGround::new(TierWorld::sky(0x5eed), template())
        .unwrap()
        .with_ore_scale(ore::NodeScale::try_from(2.0).unwrap());
    assert!(twice.profile().ends_with(" ore=2"));
    let big = twice.ore_nodes_near(low, high);
    assert!(big.iter().all(|n| n.len() <= 70) && big.iter().any(|n| n.len() == 70));
    let total = |nodes: &[Arc<ore::OreNode>]| nodes.iter().map(|n| n.len()).sum::<usize>();
    assert!(
        total(&big) * 10 > total(&nodes) * 15,
        "{} {}",
        total(&big),
        total(&nodes)
    );

    // Plants on 1.9 % of the grass, each with its block entity.
    let (origin, mut plants, mut grass) = ([-800, -800], 0, 0);
    for i in 0..64 {
        let at = [origin[0] + (i % 8) * 16, origin[1] + (i / 8) * 16];
        for (x, z) in (0..256).map(|j| (at[0] + j % 16, at[1] + j / 16)) {
            grass += usize::from(
                sky.land()
                    .column(x, z)
                    .last()
                    .is_some_and(|c| c.1.kind == 2),
            );
        }
        let column = g.column(at).unwrap();
        for k in 0..16 {
            for record in column.records(k).unwrap().block_entities {
                let [x, y, z] = record.pos.map(|v| usize::try_from(v).unwrap());
                let cell = column.cell(x, y + 16 * k, z).unwrap();
                assert!([8, 63].contains(&cell.kind), "{cell:?}");
                assert_eq!(column.cell(x, y + 16 * k - 1, z).unwrap().kind, 2);
                plants += 1;
            }
        }
    }
    let share = plants as f64 / grass as f64;
    assert!((0.012..=0.026).contains(&share), "{plants} of {grass}");
    let bulb = Biome::RadiantIslands
        .row()
        .plants
        .iter()
        .find(|p| p.kind == 63)
        .unwrap();
    let mut body = vec![0x08, 0x0f];
    body.extend_from_slice(b"plant/bulb_moon");
    body.extend_from_slice(&[0x10, 0x00, 0x1e]);
    assert_eq!(bulb.body(), body);

    // Lots on the big island alone, a pit of the cornerstone base under each floor.
    let g = g.with_lots(crate::data::Data::builtin());
    let plots = g.plots();
    assert!(plots.len() > 100, "{}", plots.len());
    for plot in plots.iter().take(20) {
        let [x, z] = plot.origin;
        assert_eq!(g.zone_at(x + 8, z + 8), Some(0), "{plot:?}");
        assert_eq!(g.cell(x + 8, plot.floor - 1, z + 8), LOT_BASE);
        assert_eq!(g.cell(x + 8, plot.floor - LOT_DEPTH, z + 8), LOT_BASE);
        assert_eq!(g.cell(x + 8, plot.floor, z + 8), AIR_CELL);
        assert_eq!(g.top_solid(x + 3, z + 12), plot.floor - 1);
    }
}

/// A made-up Radiant lair, standing in the islands' biome alone: a 7 × 7 deck of colour about
/// its plug, its boss's tag over the plug, three prism tags, two teleporter tags and a
/// completion tag; an updraft source of strength 20 under a cell of colour 8 above it, and one
/// of strength 5 with open air above.
fn sky_kits() -> crate::dungeons::Kits {
    use libretrv_content::blueprint::BoundingBox;
    use libretrv_content::dungeon::{Joint, Kit, KitKind, KitPiece, PieceCells, PieceShape};
    let mut cells: Vec<_> = (-3..=3)
        .flat_map(|x| (-3..=3).map(move |z| made_up_cell([x, 0, z], 21, 0x60_7080)))
        .collect();
    cells.push(made_up_cell([3, 1, 3], sky::UPDRAFT_SOURCE, 20));
    cells.push(made_up_cell([3, 9, 3], 21, 0x60_7080));
    cells.push(made_up_cell([-3, 1, -3], sky::UPDRAFT_SOURCE, 5));
    let path = std::path::PathBuf::from("radiant/deck.blueprint");
    let mut source = crate::dungeons::MemoryPieces::new();
    source.insert(
        path.clone(),
        PieceCells {
            cells,
            ..PieceCells::default()
        },
    );
    let tag = |number, pos| Joint {
        number,
        turns: 0,
        pos,
    };
    let shape = PieceShape {
        name: "deck".into(),
        path,
        plug: tag(0, [0, 0, 0]),
        sockets: Vec::new(),
        tags: vec![
            tag(4, [0, 1, 0]),
            tag(10, [1, 1, 1]),
            tag(10, [2, 1, 1]),
            tag(10, [1, 1, 2]),
            tag(7, [-2, 1, 2]),
            tag(7, [2, 1, -2]),
            tag(8, [0, 1, 2]),
        ],
        bounds: BoundingBox {
            min: [-3, 0, -3],
            max: [3, 9, 3],
        },
        collisions: Vec::new(),
        cells: 52,
    };
    let kit = Kit {
        name: "deck".into(),
        kind: KitKind::Lair,
        pieces: vec![KitPiece {
            shape: Arc::new(shape),
            quantity: 1,
            weight: 1.0,
        }],
        bounds: None,
        skipped: Vec::new(),
        folder: String::new(),
        captured: false,
    };
    crate::dungeons::Kits::with_biomes(vec![(kit, vec![Biome::RadiantIslands])], Arc::new(source))
}

/// The Sky Realm's lairs stand in the air of the islands' hexes, 0 to 2 a hex and none in the
/// arrival's, their records at the boss's tag at the official heights, their cells over the void
/// with no floor under them, their prism tags reported; its pillars and lairs lift air currents
/// over their sources; its trees, rocks and pillars stand on the natural tops at the official
/// density (docs/worldgen.md section 11).
#[test]
fn the_sky_realms_lairs_stand_in_the_air_and_its_sources_lift_air_currents() {
    use crate::dungeons::Spot;
    let g = AdventureGround::new(TierWorld::sky(0x5eed), template())
        .unwrap()
        .with_dungeons(sky_kits());
    let mut per_hex = [0usize; 3];
    for ring in 1..=dungeons::MAP_RINGS {
        for hex in Hex::ORIGIN.ring(ring) {
            let zone = &g.recipe().zones[g.zone_of(hex).unwrap()];
            let lairs = g.dungeons_of(hex);
            if zone.biome == Biome::RadiantIslands && zone.role == ZoneRole::Biome {
                per_hex[lairs.len()] += 1;
            } else {
                assert!(lairs.is_empty(), "{hex:?}");
            }
        }
    }
    assert!(g.dungeons_of(Hex::ORIGIN).is_empty());
    let hexes: usize = per_hex.iter().sum();
    let mean = (per_hex[1] + 2 * per_hex[2]) as f64 / hexes as f64;
    assert!((0.5..=0.9).contains(&mean), "{per_hex:?}");
    let mapped = g.mapped_dungeons();
    let sky = g.sky().unwrap();
    let (mut floating, mut whole) = (0, 0);
    for (_, lair) in &mapped {
        let record = lair.record_spot();
        assert!((54..=181).contains(&record[1]), "{record:?}");
        let spots = lair.spots();
        assert!(spots.contains(&(Spot::Boss, record)));
        assert_eq!(spots.iter().filter(|(s, _)| *s == Spot::Prism).count(), 3);
        assert_eq!(
            spots.iter().filter(|(s, _)| *s == Spot::Teleporter).count(),
            2
        );
        // Its deck hardened into structure over whatever it meets, nothing flattened under it.
        let [ox, oy, oz] = lair.origin;
        assert_eq!(record, [ox, oy + 1, oz]);
        let at = |p: [i32; 3]| {
            let turned = lair.layout.placed[0].at(p);
            [turned[0] + ox, turned[1] + oy, turned[2] + oz]
        };
        for p in [[-3, 0, -3], [0, 0, 2], [3, 0, -1]] {
            let [x, y, z] = at(p);
            let deck = g.cell(x, y, z);
            assert_eq!(deck.kind, crate::columns::HARD_PLAZA_KIND);
            assert_ne!(deck.data & crate::columns::NO_ITEM_CELL_BIT, 0);
            if sky.land().column(x, z).is_empty() {
                floating += 1;
                assert!((0..y).all(|y| g.cell(x, y, z) == AIR_CELL), "{x} {z}");
            }
        }
        // The air currents: 7 under the cell over the strong source, 5 over the weak one, fewer
        // where an island's cell stops them.
        let run = |p: [i32; 3], most: i32| -> Vec<u32> {
            let found = (p[1] + 1..p[1] + 1 + most).map_while(|y| {
                let [x, y, z] = at([p[0], y, p[2]]);
                let cell = g.cell(x, y, z);
                (cell.kind == sky::AIR_CURRENT).then_some(cell.data & 0xFF_FFFF)
            });
            found.collect()
        };
        let (strong, weak) = (run([3, 1, 3], 8), run([-3, 1, -3], 8));
        assert!(
            strong
                .iter()
                .copied()
                .eq((13..=19).rev().take(strong.len())),
            "{strong:?}"
        );
        assert!(
            weak.iter().copied().eq((0..=4).rev().take(weak.len())),
            "{weak:?}"
        );
        whole += usize::from(strong.len() == 7 && weak.len() == 5);
        let [x, y, z] = at([-3, 2, -3]);
        assert!(!g.solid(x, y, z), "a current is no ground");
    }
    assert!(floating > 0 && mapped.len() > 20, "{} lairs", mapped.len());
    assert!(whole * 2 > mapped.len(), "{whole} whole runs");
    // Each air current's cell carries the empty block entity.
    let (_, lair) = &mapped[0];
    let turned = lair.layout.placed[0].at([3, 4, 3]);
    let [x, y, z] = std::array::from_fn(|axis| turned[axis] + lair.origin[axis]);
    let column = g.column(crate::columns::column_origin(x, z)).unwrap();
    let k = usize::try_from(y / 16).unwrap();
    let local = |v: i32| v.rem_euclid(16);
    let held = column.records(k).unwrap().block_entities;
    let body = held
        .iter()
        .find(|record| record.pos == [local(x), local(y), local(z)])
        .map(|record| record.body.clone());
    assert_eq!(body, Some(PLANT_BODY.to_vec()));

    // A pillar of the install's names, its source keeping its strength and bits 29 and 30, and
    // trees: about 15.7 a 10,000 natural tops, standing on them.
    let pillar = |name: &str| {
        let source = Cell {
            kind: sky::UPDRAFT_SOURCE,
            data: 30 | crate::columns::NO_ITEM_CELL_BIT | crate::columns::PROTECTED_CELL_BIT,
            light: 0,
        };
        let stone = Cell {
            kind: 21,
            data: 0x50_5050,
            light: 0,
        };
        let mut cells: Vec<([i32; 3], Cell)> = (-1..3).map(|y| ([0, y, 0], stone)).collect();
        cells.push(([0, 3, 0], source));
        Decoration::new(name, cells)
    };
    let names = decorations::growth_names();
    let grown = Arc::new(Decorations::new(names.into_iter().map(pillar)));
    let g = AdventureGround::new(TierWorld::sky(0x5eed), template())
        .unwrap()
        .with_decorations(grown);
    let sky = g.sky().unwrap();
    let (low, high) = ([-1_400, -1_400], [-377, -377]);
    // Every other column of the box, each for four.
    let mut natural = 0;
    for x in (low[0]..=high[0]).step_by(2) {
        for z in (low[1]..=high[1]).step_by(2) {
            natural += 4 * usize::from(sky.land().natural_top(x, z).is_some_and(|(_, n)| n));
        }
    }
    let inside =
        |at: [i32; 3]| (low[0]..=high[0]).contains(&at[0]) && (low[1]..=high[1]).contains(&at[2]);
    let placed: Vec<_> = g.decorations_in(low, high);
    let placed: Vec<_> = placed.into_iter().filter(|p| inside(p.origin)).collect();
    let density = placed.len() as f64 * 10_000.0 / natural as f64;
    assert!(
        (13.5..=17.4).contains(&density),
        "{} on {natural}",
        placed.len()
    );
    for decoration in placed.iter().take(40) {
        let [x, y, z] = decoration.origin;
        assert_eq!(
            sky.land().natural_top(x, z).map(|(top, _)| top + 1),
            Some(y)
        );
        let source = g.cell(x, y + 3, z);
        assert_eq!(
            (source.kind, source.data & 0xFF_FFFF),
            (sky::UPDRAFT_SOURCE, 30)
        );
        let above = g.cell(x, y + 4, z);
        assert_eq!((above.kind, above.data & 0xFF_FFFF), (sky::AIR_CURRENT, 29));
    }
}

/// A made-up spawn pad as the archive's are laid out (smaller): stone steps under its walking
/// floor at local y 7, its plug at y 5, the beam at y 32, an updraft source, a carve over a corner,
/// and anchors for an adventure giver, a merchant, a sign record and a Qubesly in the steps; the
/// pads of the Novice world's data rows.
pub(crate) fn made_up_pads() -> shrines::ShrinePads {
    use libretrv_content::blueprint::{Blueprint, BlueprintEntity, Colour, Voxel};
    use libretrv_content::dungeon::{Kit, KitKind, KitPiece, PLUG, piece_cells, piece_shape};
    let voxel = |pos, block_type, b: u8| Voxel {
        pos,
        block_type,
        colour: Colour { r: 0, g: 0, b },
        flags: 0,
    };
    let mut voxels = Vec::new();
    for y in 0..=7 {
        let r = if y < 5 { 6 } else { 10 - y };
        for x in -r..=r {
            for z in -r..=r {
                voxels.push(voxel([x, y, z], 21, 0x40));
            }
        }
    }
    voxels.push(voxel([0, 5, 0], PLUG, 0));
    voxels.push(voxel([2, 7, -2], sky::UPDRAFT_SOURCE, 6));
    voxels.push(voxel([-6, 8, -6], 39, 0));
    let anchors = [
        ([0, 32, 0], 59, "placeable/deco/tutorial_tower_beam"),
        ([3, 8, 2], 5, "npc/outpost/highlands_adventure"),
        ([-3, 8, 0], 5, "npc/outpost/adventurine_merchant"),
        ([2, 8, -3], 7, "sign_tutorial_tip"),
        (
            [-2, 6, -2],
            76,
            "npc/tutorial/highlands_qubesly_scriptable_01",
        ),
    ];
    let mut entities = Vec::new();
    for (pos, kind, prefab) in anchors {
        voxels.push(voxel(pos, kind, 0));
        let mut data = vec![0x08, u8::try_from(prefab.len()).unwrap()];
        data.extend_from_slice(prefab.as_bytes());
        data.push(0x1e);
        entities.push(BlueprintEntity { pos, data });
    }
    let blueprint = Blueprint::from_voxels(voxels, entities);
    let path = std::path::PathBuf::from("spawn_pad_01.blueprint");
    let shape = piece_shape("spawn_pad_01", &path, &blueprint).unwrap();
    let mut source = crate::dungeons::MemoryPieces::new();
    source.insert(path, piece_cells(&blueprint));
    let kit = Arc::new(Kit {
        name: "spawn_pad_01".into(),
        kind: KitKind::Lair,
        pieces: vec![KitPiece {
            shape: Arc::new(shape),
            quantity: 1,
            weight: 1.0,
        }],
        bounds: None,
        skipped: Vec::new(),
        folder: String::new(),
        captured: true,
    });
    let pads = [
        "shrine/highlands/spawn_pad_01",
        "shrine/peaceful/spawn_pad_01",
        "shrine/giantlands/spawn_pad_01",
    ];
    let data = crate::data::KitData::builtin().spawn_shrines.clone();
    let kits = pads.map(|pad| (pad.to_owned(), Arc::clone(&kit)));
    shrines::ShrinePads::new(kits, Arc::new(source), data)
}

/// The tutorial world's start hex holds its start village, the pad of its start zone's
/// `target_adventure_start_tutorial`: its plug, which faces 2, on the spawn's column (64, -64) and
/// the pad unturned, so that Qubesly's anchor 23 blocks north of the plug stands at the start
/// village's place (OBSERVED, (64.5, -40.5) in the capture). The peaceful tutorial zone's hexes
/// near it each hold Sebastian's point of interest.
#[test]
fn the_tutorial_world_stands_its_start_village_on_the_spawn() {
    use libretrv_content::blueprint::{Blueprint, BlueprintEntity, Colour, Voxel};
    use libretrv_content::dungeon::{Kit, KitKind, KitPiece, PLUG, piece_cells, piece_shape};
    let voxel = |pos, block_type, flags| Voxel {
        pos,
        block_type,
        colour: Colour {
            r: 0,
            g: 0,
            b: 0x40,
        },
        flags,
    };
    let mut voxels = Vec::new();
    for x in -6..=6 {
        for z in -30..=6 {
            voxels.push(voxel([x, 0, z], 21, 0));
        }
    }
    // The plug faces 2 (flags turns << 3), as the archive's village's.
    voxels.push(voxel([0, 1, -23], PLUG, 2 << 3));
    let qubesly = "npc/tutorial/startingzone_qubesly_scriptable_01";
    voxels.push(voxel([0, 1, 0], 5, 0));
    let mut data = vec![0x08, u8::try_from(qubesly.len()).unwrap()];
    data.extend_from_slice(qubesly.as_bytes());
    data.push(0x1e);
    let entities = vec![BlueprintEntity {
        pos: [0, 1, 0],
        data,
    }];
    let blueprint = Blueprint::from_voxels(voxels, entities);
    let path = std::path::PathBuf::from("e_g_start_adventure_tutorial.blueprint");
    let shape = piece_shape("e_g_start_adventure_tutorial", &path, &blueprint).unwrap();
    assert_eq!(shape.plug.turns, 2);
    let mut source = crate::dungeons::MemoryPieces::new();
    source.insert(path, piece_cells(&blueprint));
    let kit = Arc::new(Kit {
        name: "e_g_start_adventure_tutorial".into(),
        kind: KitKind::Lair,
        pieces: vec![KitPiece {
            shape: Arc::new(shape),
            quantity: 1,
            weight: 1.0,
        }],
        bounds: None,
        skipped: Vec::new(),
        folder: String::new(),
        captured: true,
    });
    let data = crate::data::KitData::builtin().spawn_shrines.clone();
    let pad = "tutorial/e_g_start_adventure_tutorial";
    // Sebastian's point of interest and the mining pits, the same made-up kit.
    let poi = "tutorial/peaceful_sebastian";
    let mut kits = vec![
        (pad.to_owned(), Arc::clone(&kit)),
        (poi.to_owned(), Arc::clone(&kit)),
    ];
    for target in data.target_pads("peaceful_tutorial_sebastian") {
        kits.push((target.pad.clone(), Arc::clone(&kit)));
    }
    let pads = shrines::ShrinePads::new(kits, Arc::new(source), data);
    let g = AdventureGround::new(TierWorld::tutorial(7), template()).unwrap();
    let g = g.with_shrines(&pads);
    let (spawn, pois): (Vec<_>, Vec<_>) = (g.shrines().iter()).partition(|s| s.pad == pad);
    let [shrine] = &spawn[..] else {
        panic!("{} start villages", spawn.len());
    };
    // Sebastian stands in the peaceful tutorial zone's hexes near the spawn, the village's ring
    // all of them (the highlands only begin at ring 2).
    let peaceful = |hex| {
        let zone = &g.recipe().zones[g.layout().zone_of(hex).unwrap()];
        zone.outpost() == Some("peaceful_tutorial_sebastian")
    };
    assert!(pois.iter().all(|poi| peaceful(poi.hex)));
    let ring = g.spawn_hex().ring(1);
    let sebastians = |hex| {
        (pois.iter())
            .filter(|s| s.hex == hex && s.pad == poi)
            .count()
    };
    let in_ring = ring.iter().filter(|hex| sebastians(**hex) == 1).count();
    assert!(in_ring >= 3, "{in_ring} of the ring's 6 hexes");
    // Its mining pits around Sebastian, none meeting another.
    let pits = (pois.iter()).filter(|s| s.pad.starts_with("tutorial/mining_pit/"));
    assert!(pits.clone().count() >= 3 * in_ring, "{}", pits.count());
    for (n, a) in pois.iter().enumerate() {
        for b in &pois[n + 1..] {
            let (low, high) = b.dungeon.extent();
            assert!(!a.dungeon.meets(low, high, 0), "{} meets {}", a.pad, b.pad);
        }
    }
    let ([sx, sz], floor) = (g.spawn_column(), g.plateau());
    assert_eq!([sx, sz], [64, -64]);
    assert_eq!(shrine.dungeon.origin, [sx, floor + 1, sz]);
    let placed = (g.shrine_objects().iter()).find(|object| object.path == qubesly);
    let cell = placed.unwrap().cell;
    assert_eq!(
        [cell.x, cell.z],
        [64, -41],
        "unturned, where the capture's Qubesly stood"
    );
}

/// The tutorial world's highlands zones stand 3 outposts, the Highlands pad's, as the official
/// tutorial does (OBSERVED, na): each in its own highlands hex near the spawn, with the Qubesly
/// that "Find Qubesly in the Medieval Highlands" names and the adventure giver. A Novice world's
/// biome zones, whose lists stand no outposts, hold none.
#[test]
fn the_tutorial_highlands_stand_three_outposts_with_their_qubesly() {
    let pads = made_up_pads();
    let g = AdventureGround::new(TierWorld::tutorial(7), template()).unwrap();
    let g = g.with_shrines(&pads);
    let outposts: Vec<&shrines::Shrine> = (g.shrines().iter())
        .filter(|shrine| shrine.hex != g.spawn_hex())
        .collect();
    assert_eq!(outposts.len(), 3, "{:?}", g.shrines().len());
    let mut hexes: Vec<_> = outposts.iter().map(|shrine| shrine.hex).collect();
    hexes.dedup();
    assert_eq!(hexes.len(), 3);
    for shrine in &outposts {
        assert_eq!(shrine.pad, "shrine/highlands/spawn_pad_01");
        let zone = &g.recipe().zones[g.layout().zone_of(shrine.hex).unwrap()];
        assert!(zone.tags.contains(&"highlands"), "{:?}", zone.tags);
        assert!(shrine.hex.distance(g.spawn_hex()) <= dungeons::MAP_RINGS as i32);
    }
    let count = |path: &str| {
        (g.shrine_objects().iter())
            .filter(|o| o.path == path)
            .count()
    };
    assert_eq!(count("npc/tutorial/highlands_qubesly_scriptable_01"), 3);
    assert_eq!(count("npc/outpost/highlands_adventure"), 3);
    // A Novice world stands its starting zones' shrines alone.
    let novice = ground(0, 7).with_shrines(&pads);
    let starts = (novice.recipe().zones.iter()).filter(|zone| zone.role == ZoneRole::Start);
    assert_eq!(novice.shrines().len(), starts.count());
}

/// A Novice world's starting hexes each hold a spawn shrine; the spawn's stands on the spawn's
/// column with its floor on the plateau, turned 180°, its cells protected, its updraft lifting,
/// its objects turned with it (the sign record left out, the Qubesly lifted out of the steps); a
/// player arrives on the beam, over the floor; the profile changes with the shrines.
#[test]
fn spawn_shrines_stand_in_the_starting_hexes_and_a_player_arrives_on_the_beam() {
    use crate::block::{BlockCatalog, BlockKey};
    use crate::columns::{ColumnSet, ColumnTerrain, NO_ITEM_CELL_BIT, PROTECTED_CELL_BIT};
    use crate::geom::BlockPos;
    use crate::terrain::TerrainGenerator;
    let bare = ground(0, 42);
    let g = bare.clone().with_shrines(&made_up_pads());
    let starts = g
        .recipe()
        .zones
        .iter()
        .filter(|z| z.role == ZoneRole::Start);
    assert_eq!(g.shrines().len(), starts.count());
    let spawn = (g.shrines().iter())
        .find(|shrine| shrine.hex == g.spawn_hex())
        .unwrap();
    let ([sx, sz], floor) = (g.spawn_column(), g.plateau());
    assert_eq!(spawn.pad, "shrine/highlands/spawn_pad_01");
    assert_eq!(spawn.dungeon.origin, [sx, floor + 1, sz]);
    for shrine in g
        .shrines()
        .iter()
        .filter(|shrine| shrine.hex != g.spawn_hex())
    {
        let [x, _, z] = shrine.dungeon.origin;
        assert_eq!(
            g.layout().cell_at(x as f32 + 0.5, z as f32 + 0.5),
            shrine.hex
        );
        assert_eq!(g.height(x + 6, z - 6), shrine.dungeon.floor());
    }
    // The ground flat at the floor under its footprint; its steps and walking floor protected
    // structure over it, nothing growing beside them.
    assert_eq!(g.height(sx + 6, sz - 6), floor);
    let step = g.cell(sx, floor + 3, sz + 3);
    assert_eq!(step.kind, crate::columns::HARD_PLAZA_KIND);
    let marks = NO_ITEM_CELL_BIT | PROTECTED_CELL_BIT;
    assert_eq!(step.data & marks, marks);
    assert!(g.cleared(sx + 7, sz));
    // Turned 180°: the source at local (2, -2) stands at (-2, 2), its air current over it.
    let source = g.cell(sx - 2, floor + 3, sz + 2);
    assert_eq!(source.kind, sky::UPDRAFT_SOURCE);
    assert_eq!(g.cell(sx - 2, floor + 4, sz + 2).kind, sky::AIR_CURRENT);
    assert!(!g.solid(sx - 2, floor + 4, sz + 2));
    // The beam tops the spawn's column; its column's cells as the cells read alone.
    assert_eq!(g.top_solid(sx, sz), floor + 28);
    let origin = column_origin(sx, sz);
    let at = |x: i32, y: i32, z: i32| {
        let origin = column_origin(x, z);
        let (lx, lz) = ((x - origin[0]) as usize, (z - origin[1]) as usize);
        g.column(origin).unwrap().cell(lx, y as usize, lz)
    };
    assert_eq!(at(sx, floor + 28, sz), Some(g.cell(sx, floor + 28, sz)));
    assert_eq!(at(sx, floor + 3, sz + 3), Some(step));
    // Its objects: the giver turned, the Qubesly on the floor, no sign record.
    let object = |path: &str| {
        let near =
            |o: &&crate::objects::ObjectSpec| (o.cell.x - sx).abs() + (o.cell.z - sz).abs() < 40;
        let found = g
            .shrine_objects()
            .iter()
            .filter(near)
            .find(|o| o.path == path);
        found.map(|o| o.cell)
    };
    let giver = object("npc/outpost/highlands_adventure").unwrap();
    assert_eq!(giver, BlockPos::new(sx - 3, floor + 4, sz - 2));
    let qubesly = object("npc/tutorial/highlands_qubesly_scriptable_01").unwrap();
    assert_eq!(qubesly, BlockPos::new(sx + 2, floor + 4, sz + 2));
    assert!(object("sign_tutorial_tip").is_none());
    let each = 3 * g.shrines().len();
    assert_eq!(
        g.shrine_objects().len(),
        each,
        "a giver, a merchant and a Qubesly each"
    );
    // A player arrives standing on the beam, which it falls through onto the floor.
    let set = ColumnSet::adventure(g.clone(), [origin]).unwrap();
    let blocks = BlockCatalog::from_keys([BlockKey::path("placeable/block/color/b")]).unwrap();
    let terrain = ColumnTerrain::from_set(set, &blocks, [sx, sz]).unwrap();
    let arrival = terrain.spawn();
    let beam = (floor + 29) as f32;
    assert_eq!(
        [arrival.x, arrival.y, arrival.z],
        [sx as f32 + 0.5, beam, sz as f32 + 0.5]
    );
    assert!(!crate::block_kinds::collides(59));
    // The profile names the shrines and changes with them.
    assert!(!bare.profile().contains("shrines="));
    assert!(
        g.profile()
            .contains(&format!("adventure/{ADVENTURE_VERSION} "))
    );
    assert!(g.profile().contains(" shrines="));
}

/// The harvest layers' plants stand where their zones list them, on their spots, apart within a
/// layer, with their cells and block entities in the columns, their wild ones' interactives shown;
/// a live event's layer lays only while it is live.
#[test]
fn harvest_layers_lay_their_plants_on_their_spots_by_their_zones() {
    use harvest::{Form, wild_cell, wild_entity};
    let g = ground(7, 11);
    let (mut counts, mut kinds) = (BTreeMap::<&str, usize>::new(), [0usize; 3]);
    let mut cave = 0;
    for path in ["peaceful", "dinosaur_forest_01", "spires", "frontier01"] {
        // One box in each of several of the path's hexes (some thousand points a hex).
        let columns = columns_of(&g, path, 6000);
        assert!(!columns.is_empty(), "{path}");
        for &(x, z) in columns.iter().step_by(600) {
            let (low, high) = ([x - 48, z - 48], [x + 48, z + 48]);
            let grown = g.harvest_in(low, high);
            for plant in &grown {
                let [px, py, pz] = plant.at;
                let zone = &g.recipe().zones[g.zone_at(px, pz).unwrap()];
                let layer = HarvestTable::builtin().layer(plant.layer).unwrap();
                assert!(
                    zone.layers.iter().any(|l| l.ends_with(plant.layer)),
                    "{}",
                    plant.layer
                );
                assert!(layer.plants().any(|p| p.path == plant.plant.path));
                // On its spot: the canopy in the Primal Preserve, a cave's floor, else the ground
                // or a two-level ground's upper level.
                let upper = g.levels(px, pz).upper;
                let index = g.zone_at(px, pz).unwrap();
                if g.shapes[index].shape.canopy() {
                    assert_eq!(Some(py - 1), upper, "{}", plant.plant.path);
                } else if plant.cave {
                    assert!(g.solid(px, py - 1, pz) && py <= g.height(px, pz));
                    cave += 1;
                } else if upper != Some(py - 1) {
                    assert_eq!(py, g.height(px, pz) + 1, "{}", plant.plant.path);
                }
                // No two of one layer within its spacing, its groups aside.
                let near = grown.iter().filter(|other| {
                    let d = [0, 2].map(|a| f64::from(other.at[a] - plant.at[a]));
                    other.layer == plant.layer
                        && other.at != plant.at
                        && d[0].hypot(d[1]) < layer.spacing
                });
                if plant.plant.group == [1, 1] {
                    assert_eq!(
                        near.filter(|o| o.plant.group == [1, 1]).count(),
                        0,
                        "{}",
                        plant.layer
                    );
                }
                *counts.entry(plant.layer).or_default() += 1;
                match &plant.plant.form {
                    Form::Resource => kinds[0] += 1,
                    Form::Wild { .. } => kinds[1] += 1,
                    Form::Entity { .. } => kinds[2] += 1,
                }
            }
        }
    }
    for layer in [
        "peaceful_harvesting",
        "dinosaur_harvesting",
        "spires_harvesting",
        "frontier01_harvesting",
    ] {
        assert!(
            counts.get(layer).is_some_and(|&n| n >= 5),
            "{layer}: {counts:?}"
        );
    }
    assert!(
        cave > 0 && kinds[0] > 0 && kinds[1] > 0,
        "{counts:?} {kinds:?}"
    );
    assert!(
        !counts.contains_key("mana_active"),
        "no mana without its event"
    );

    // A column holds each plant's cell and block entity, and shows each wild plant's interactive.
    let (mut checked, mut wild) = (0, 0);
    for &(x, z) in columns_of(&g, "spires", 3000).iter().step_by(25) {
        let origin = crate::columns::column_origin(x, z);
        let top = [origin[0] + 15, origin[1] + 15];
        let column = g.column(origin).unwrap();
        let objects = g.harvest_objects(origin);
        for plant in g.harvest_in(origin, top) {
            let [px, py, pz] = plant.at;
            let (lx, lz) = ((px - origin[0]) as usize, (pz - origin[1]) as usize);
            let Some(cell) = plant.cell().filter(|&cell| g.cell(px, py, pz) == cell) else {
                continue;
            };
            assert_eq!(column.cell(lx, py as usize, lz), Some(cell));
            let records = column.records((py / 16) as usize).unwrap();
            let at = [lx as i32, py % 16, lz as i32];
            let record = records.block_entities.iter().find(|r| r.pos == at).unwrap();
            assert_eq!(Some(&record.body), plant.body().as_ref());
            if let Form::Wild {
                interactive, tag, ..
            } = &plant.plant.form
            {
                let object = objects
                    .iter()
                    .find(|o| o.cell == plant.at)
                    .expect("its interactive");
                assert_eq!(
                    (&object.path, object.entity),
                    (interactive, wild_entity(plant.at))
                );
                assert_eq!(wild_cell(object.entity), Some(plant.at));
                assert_eq!(cell.data & 0xF_0000, 2 << 16, "ready");
                let body = libretrv_content::binfab::parse_sections(&record.body);
                assert_eq!(body.sections[1].str(3), Some(tag.as_str()));
                wild += 1;
            }
            checked += 1;
        }
    }
    assert!(checked > 0 && wild > 0, "{checked} {wild}");

    // Wild Trovian Mana lays only while its event is live.
    let live = ground(7, 11).with_events(&["wild_mana_spires".to_owned()]);
    let mana = columns_of(&live, "spires", 3000)
        .iter()
        .step_by(25)
        .any(|&(x, z)| {
            let grown = live.harvest_in([x - 32, z - 32], [x + 32, z + 32]);
            grown.iter().any(|plant| plant.layer == "mana_active")
        });
    assert!(mana);
    assert_ne!(
        live.profile(),
        g.profile(),
        "the live layers are in the profile"
    );
}

/// A family's props (`world.props`) stand in the zones of the paths data/harvest.yaml names, on
/// the ground, their plants carrying their bodies, and their plants' prefabs name their loot.
#[test]
fn props_stand_in_their_paths_zones_with_their_plants_bodies() {
    use libretrv_content::blueprint::{Blueprint, BlueprintEntity, Colour, Voxel};
    let voxel = |pos: [i32; 3], block_type: u16| Voxel {
        pos,
        block_type,
        colour: Colour {
            r: 0x20,
            g: 0x80,
            b: 0x10,
        },
        flags: 0x20,
    };
    let mut voxels: Vec<Voxel> = (0..6).map(|y| voxel([0, y, 0], 23)).collect();
    voxels.extend([voxel([1, 5, 0], 63), voxel([-1, 5, 0], 63)]);
    let body = decorations::prefab_body("plant/bulb_sun");
    let records = [[1, 5, 0], [-1, 5, 0]].map(|pos| BlueprintEntity {
        pos,
        data: body.clone(),
    });
    let blueprint = Blueprint::from_voxels(voxels, records.to_vec());
    let prop = Decoration::from_prop("made_up_sunflower", &blueprint);
    let props = Decorations::none().with_props([("peaceful_sunflower".to_owned(), prop)]);
    let g = ground(0, 21).with_decorations(Arc::new(props));
    let placed = g.decorations_in([-2_500, -2_500], [2_500, 2_500]);
    assert!(placed.len() >= 3, "{placed:?}");
    for prop in &placed {
        let [x, y, z] = prop.origin;
        let zone = &g.recipe().zones[g.zone_at(x, z).unwrap()];
        assert!(
            zone.biome_path().ends_with("peacefulhills_falltrees_caves"),
            "{prop:?}"
        );
        assert_eq!(y, g.height(x, z) + 1);
        assert_eq!(g.cell(x, y, z).kind, 23);
        assert_eq!(g.cell(x, y, z).data, 0x2020_8010, "colour and flags as cut");
    }
    // A bulb: its cell, its body in the column and its prefab for its loot.
    let prop = &placed[0];
    let (dx, dz) = super::turned(1, 0, prop.turns);
    let [x, y, z] = [prop.origin[0] + dx, prop.origin[1] + 5, prop.origin[2] + dz];
    assert_eq!(g.cell(x, y, z).kind, 63);
    assert_eq!(g.plant_at(x, y, z).as_deref(), Some("plant/bulb_sun"));
    let origin = crate::columns::column_origin(x, z);
    let records = g
        .column(origin)
        .unwrap()
        .records((y / 16) as usize)
        .unwrap();
    let at = [x - origin[0], y % 16, z - origin[1]];
    let record = records
        .block_entities
        .iter()
        .find(|r| r.pos == at)
        .expect("the bulb's body");
    assert_eq!(record.body, body);
    // Without the props, none.
    assert!(
        ground(0, 21)
            .decorations_in([-2_500, -2_500], [2_500, 2_500])
            .is_empty()
    );
}

/// FNV-1a of `bytes` folded into `digest`.
fn fold(digest: &mut u64, bytes: &[u8]) {
    fnv(digest, bytes);
}

/// The worlds [`the_ground_gives_what_it_gave_before_its_memos`] reads, each made anew: one of
/// every kind of thing the ground holds (decorations, props, dungeons, lots, shrines), one of
/// other biomes and one bare.
fn pinned_worlds() -> Vec<AdventureGround> {
    use libretrv_content::blueprint::{Blueprint, BlueprintEntity, Colour, Voxel};
    let voxel = |pos: [i32; 3], block_type: u16| Voxel {
        pos,
        block_type,
        colour: Colour {
            r: 0x20,
            g: 0x80,
            b: 0x10,
        },
        flags: 0x20,
    };
    let mut voxels: Vec<Voxel> = (0..6).map(|y| voxel([0, y, 0], 23)).collect();
    voxels.extend([voxel([1, 5, 0], 63), voxel([-1, 5, 0], 63)]);
    let body = decorations::prefab_body("plant/bulb_sun");
    let records = [[1, 5, 0], [-1, 5, 0]].map(|pos| BlueprintEntity {
        pos,
        data: body.clone(),
    });
    let prop = Decoration::from_prop(
        "made_up_sunflower",
        &Blueprint::from_voxels(voxels, records.to_vec()),
    );
    let both = Decorations::clone(&made_up_decorations())
        .with_props([("peaceful_sunflower".to_owned(), prop)]);
    vec![
        ground(0, 31)
            .with_decorations(Arc::new(both))
            .with_dungeons(made_up_kits())
            .with_lots(crate::data::Data::builtin())
            .with_shrines(&made_up_pads()),
        decorated(7, 11).with_dungeons(made_up_kits()),
        ground(15, 0xdead_beef),
    ]
}

/// The map columns of `g` the pinned digests read: the spawn's, two dungeons', a lot's, and one
/// away from all of them.
fn pinned_origins(g: &AdventureGround) -> Vec<[i32; 2]> {
    let [sx, sz] = g.spawn_column();
    let mut origins = vec![column_origin(sx, sz), column_origin(sx + 400, sz - 416)];
    for (_, dungeon) in g.mapped_dungeons().iter().take(2) {
        origins.push(column_origin(dungeon.origin[0], dungeon.origin[2]));
    }
    origins.extend(g.plots().first().map(|plot| plot.origin));
    // Two decorations', a prop's and a harvest plant's near the spawn.
    let (low, high) = ([sx - 300, sz - 300], [sx + 300, sz + 300]);
    let placed = g.decorations_in(low, high);
    let prop = placed.iter().find(|p| p.name == "made_up_sunflower");
    for p in placed.iter().step_by(7).take(2).chain(prop) {
        origins.push(column_origin(p.origin[0], p.origin[2]));
    }
    let grown = g.harvest_in([sx - 100, sz - 100], [sx + 100, sz + 100]);
    origins.extend(
        grown
            .first()
            .map(|plant| column_origin(plant.at[0], plant.at[2])),
    );
    origins
}

/// The digest of every single read of `g` in the map column at `origin`: cells around each
/// fourth block column's surface, its heights, tops and surface, the decorations and harvest
/// objects of the column.
fn reads_digest(g: &AdventureGround, origin: [i32; 2]) -> u64 {
    let mut digest = FNV_START;
    for dx in (0..16).step_by(4) {
        for dz in (0..16).step_by(4) {
            let (x, z) = (origin[0] + dx + dz / 4, origin[1] + dz + dx / 4);
            let height = g.height(x, z);
            for y in (height - 4).max(0)..=(height + 20).min(255) {
                let cell = g.cell(x, y, z);
                fold(&mut digest, &cell.kind.to_le_bytes());
                fold(&mut digest, &cell.data.to_le_bytes());
                fold(&mut digest, &cell.light.to_le_bytes());
                fold(
                    &mut digest,
                    g.plant_at(x, y, z).unwrap_or_default().as_bytes(),
                );
            }
            let surface = g.surface(x, z);
            let tops = [
                height,
                g.water_top(x, z),
                g.top_solid(x, z),
                g.levels(x, z).upper.unwrap_or(-1),
                i32::from(g.open(x, z)),
                i32::from(surface.kind),
            ];
            for value in tops {
                fold(&mut digest, &value.to_le_bytes());
            }
        }
    }
    let top = [origin[0] + 15, origin[1] + 15];
    for placed in g.decorations_in(origin, top) {
        // Its trunk's and a crown's cells, read alone.
        let [x, y, z] = placed.origin;
        for (cx, cz) in [(x, z), (x + 1, z + 1)] {
            for cy in y - 3..y + 8 {
                let cell = g.cell(cx, cy, cz);
                fold(&mut digest, &cell.kind.to_le_bytes());
                fold(&mut digest, &cell.data.to_le_bytes());
            }
        }
        fold(&mut digest, placed.name.as_bytes());
        for value in placed.origin {
            fold(&mut digest, &value.to_le_bytes());
        }
        fold(&mut digest, &[placed.turns]);
    }
    for object in g.harvest_objects(origin) {
        fold(&mut digest, format!("{object:?}").as_bytes());
    }
    digest
}

/// The digest of the column at `origin` as encoded before its deflate.
fn column_digest(g: &AdventureGround, origin: [i32; 2]) -> u64 {
    let bytes = g
        .column(origin)
        .unwrap()
        .to_kiwi(false, &[])
        .encode()
        .unwrap();
    let mut digest = FNV_START;
    fold(&mut digest, &bytes);
    digest
}

/// The pins of [`the_ground_gives_what_it_gave_before_its_memos`], one line per pinned world.
const GROUND_PINS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/ground_pins.txt"
);

#[test]
fn the_ground_gives_what_it_gave_before_its_memos() {
    // The reads alone, then the columns, then the reads again after the columns were made: the
    // memos never change a value, and the ground gives what its pins hold (TRV_REPIN=1 rewrites
    // them after a change meant to change the ground).
    let names = ["novice-t0-s31", "uber4-t7-s11", "longshade-t15-sdeadbeef"];
    let mut got = Vec::new();
    for ((alone, after), name) in pinned_worlds().into_iter().zip(pinned_worlds()).zip(names) {
        let origins = pinned_origins(&alone);
        let (mut reads, mut columns) = (FNV_START, FNV_START);
        for &origin in &origins {
            fold(&mut reads, &reads_digest(&alone, origin).to_le_bytes());
            fold(&mut columns, &column_digest(&after, origin).to_le_bytes());
        }
        let mut again = FNV_START;
        for &origin in &origins {
            fold(&mut again, &reads_digest(&after, origin).to_le_bytes());
        }
        assert_eq!(reads, again, "{name}: the reads after the columns");
        got.push(format!("{name} {reads:016x} {columns:016x}"));
    }
    let text = std::fs::read_to_string(GROUND_PINS).unwrap_or_default();
    let header: Vec<&str> = text
        .lines()
        .take_while(|line| line.starts_with('#'))
        .collect();
    if std::env::var_os("TRV_REPIN").is_some_and(|value| value == "1") {
        let lines = header.iter().map(|line| (*line).to_owned()).chain(got);
        let pins: String = lines.map(|line| line + "\n").collect();
        std::fs::write(GROUND_PINS, pins).expect("the pins file is writable");
        return;
    }
    let pinned: Vec<&str> = text.lines().filter(|line| !line.starts_with('#')).collect();
    assert_eq!(
        pinned, got,
        "{GROUND_PINS}: a change meant to change the ground: TRV_REPIN=1"
    );
}
