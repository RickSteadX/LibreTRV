//! A shrine's objects stand where the official server's do, and a mining pit's ore breaks.

use std::path::PathBuf;
use std::sync::Arc;

use libretrv_content::blueprint::{Blueprint, BlueprintEntity, Colour, Voxel};
use libretrv_content::dungeon::{Kit, KitKind, KitPiece, PLUG, piece_cells, piece_shape};

use super::ShrinePads;
use crate::adventure::AdventureGround;
use crate::adventure::tests::template;
use crate::block_kinds::{self, RESOURCE_KIND};
use crate::columns::{HARD_PLAZA_KIND, NO_ITEM_CELL_BIT, PROTECTED_CELL_BIT, is_protected_cell};
use crate::data::KitData;
use crate::dungeons::MemoryPieces;
use crate::geom::BlockPos;
use crate::worlds::TierWorld;

const MINING_SIGN: &str = "placeable/sign/tutorial_mining_interactive";

fn voxel(pos: [i32; 3], block_type: u16, flags: u8) -> Voxel {
    Voxel {
        pos,
        block_type,
        colour: Colour {
            r: 0x39,
            g: 0x37,
            b: 0x2F,
        },
        flags,
    }
}

/// A one-piece pad named `name` of `voxels` and the anchors `(cell, kind, prefab)`, its cells
/// kept in `source`.
fn pad(
    name: &str,
    mut voxels: Vec<Voxel>,
    anchors: &[([i32; 3], u16, &str)],
    source: &mut MemoryPieces,
) -> Arc<Kit> {
    let mut entities = Vec::new();
    for &(pos, kind, prefab) in anchors {
        voxels.push(voxel(pos, kind, 0));
        let mut data = vec![0x08, u8::try_from(prefab.len()).unwrap()];
        data.extend_from_slice(prefab.as_bytes());
        data.push(0x1e);
        entities.push(BlueprintEntity { pos, data });
    }
    let blueprint = Blueprint::from_voxels(voxels, entities);
    let path = PathBuf::from(format!("{name}.blueprint"));
    let shape = piece_shape(name, &path, &blueprint).unwrap();
    source.insert(path, piece_cells(&blueprint));
    Arc::new(Kit {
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
        captured: true,
    })
}

/// The tutorial's start village as the archive lays it out (grass on two layers of dirt, its
/// plug in the dirt facing 2, its stations on the grass, the Qubesly's kind-76 anchor in the
/// dirt under it), and a mining rock (shapestone around Shapestone ore, its sign on top, its plug
/// in it) for every point of interest of the peaceful tutorial zone.
fn tutorial_pads() -> ShrinePads {
    let mut source = MemoryPieces::new();
    let qubesly = [0, 12, 0];
    let plug = [0, 12, -23];
    let mut ground = Vec::new();
    for x in -8..=8 {
        for z in -30..=8 {
            ground.push(voxel([x, 13, z], 2, 0));
            for y in 11..=12 {
                if [x, y, z] != qubesly && [x, y, z] != plug {
                    ground.push(voxel([x, y, z], 1, 0));
                }
            }
        }
    }
    ground.push(voxel(plug, PLUG, 2 << 3));
    let village = pad(
        "e_g_start_adventure_tutorial",
        ground,
        &[
            ([4, 14, 6], 5, "placeable/crafting/home_novice_interactive"),
            (
                [-4, 14, -10],
                5,
                "placeable/sign/static/tutorial_sunstatue_interactive",
            ),
            (
                [6, 15, -4],
                5,
                "placeable/sign/static/howto_adv_world_interactive",
            ),
            (
                qubesly,
                76,
                "npc/tutorial/startingzone_qubesly_scriptable_01",
            ),
            ([-2, 14, 4], 76, "npc/tutorial/rooster_immobile_01"),
        ],
        &mut source,
    );
    let mut rock = Vec::new();
    for x in -2..=2 {
        for z in -2..=2 {
            for y in 0..=3 {
                let ore = (x + z + y) % 3 == 0;
                if [x, y, z] != [0, 2, 0] {
                    rock.push(voxel([x, y, z], if ore { RESOURCE_KIND } else { 21 }, 0));
                }
            }
        }
    }
    rock.push(voxel([0, 2, 0], PLUG, 0));
    let rock = pad(
        "mining_pit_rock",
        rock,
        &[([-1, 4, 0], 5, MINING_SIGN)],
        &mut source,
    );
    let data = KitData::builtin().spawn_shrines.clone();
    let mut kits = vec![("tutorial/e_g_start_adventure_tutorial".to_owned(), village)];
    for target in data.target_pads("peaceful_tutorial_sebastian") {
        kits.push((target.pad.clone(), Arc::clone(&rock)));
    }
    ShrinePads::new(kits, Arc::new(source), data)
}

fn tutorial_ground() -> AdventureGround {
    let g = AdventureGround::new(TierWorld::tutorial(7), template()).unwrap();
    g.with_shrines(&tutorial_pads())
}

/// The mining pits the ground stands.
fn pits(g: &AdventureGround) -> impl Iterator<Item = &super::Shrine> {
    (g.shrines().iter()).filter(|shrine| shrine.pad.starts_with("tutorial/mining_pit/"))
}

/// The tutorial village's bench and signs stand on its grass, in their anchors' cells, the how-to
/// sign anchored a cell over it as the official one hangs; the Qubesly, born over its anchor in
/// the dirt, stands on the grass, and the rooster, over its anchor left out, drops onto it; each
/// mining sign stands on its rock (OBSERVED, the new-account capture's spawns over its columns).
#[test]
fn a_shrines_stations_signs_and_npcs_stand_on_the_blocks_under_them() {
    let g = tutorial_ground();
    let ([sx, sz], floor) = (g.spawn_column(), g.plateau());
    // The village unturned, its plug on the spawn's column a cell over the plateau.
    let world = |[x, y, z]: [i32; 3]| BlockPos::new(sx + x, floor + 1 + y - 12, sz + z + 23);
    let at = |path: &str| {
        let object = (g.shrine_objects().iter()).find(|object| object.path == path);
        object.unwrap().cell
    };
    let grass = [
        ("placeable/crafting/home_novice_interactive", [4, 14, 6]),
        (
            "placeable/sign/static/tutorial_sunstatue_interactive",
            [-4, 14, -10],
        ),
        (
            "npc/tutorial/startingzone_qubesly_scriptable_01",
            [0, 14, 0],
        ),
        ("npc/tutorial/rooster_immobile_01", [-2, 14, 4]),
    ];
    for (path, cell) in grass {
        let BlockPos { x, y, z } = at(path);
        assert_eq!(BlockPos::new(x, y, z), world(cell), "{path}");
        assert_eq!(g.cell(x, y - 1, z).kind, 2, "{path} on the grass");
        assert!(!g.solid(x, y, z), "{path}");
    }
    let howto = "placeable/sign/static/howto_adv_world_interactive";
    assert_eq!(at(howto), world([6, 15, -4]));

    let mut signs = 0;
    for pit in pits(&g) {
        let ([x0, z0], [x1, z1]) = pit.dungeon.extent();
        let inside = |o: &&crate::objects::ObjectSpec| {
            (x0..=x1).contains(&o.cell.x) && (z0..=z1).contains(&o.cell.z)
        };
        let sign = (g.shrine_objects().iter().filter(inside)).find(|o| o.path == MINING_SIGN);
        let BlockPos { x, y, z } = sign.unwrap().cell;
        assert_eq!(y, pit.dungeon.origin[1] + 2, "its anchor's cell");
        assert!(g.solid(x, y - 1, z) && !g.solid(x, y, z), "on its rock");
        signs += 1;
    }
    assert!(signs >= 3, "{signs} mining pits");
}

/// A mining pit's Shapestone ore breaks under the block tool and gives its ore, while the
/// shapestone around it stays whole, as the official pits' do (OBSERVED: their ore with neither
/// mark, their rock with both).
#[test]
fn a_mining_pits_ore_breaks_and_gives_its_ore_while_its_rock_stays_whole() {
    let g = tutorial_ground();
    let (mut ore, mut rock) = (0, 0);
    for pit in pits(&g) {
        let ([x0, z0], [x1, z1]) = pit.dungeon.extent();
        let floor = pit.dungeon.floor();
        for (x, z) in (x0..=x1).flat_map(|x| (z0..=z1).map(move |z| (x, z))) {
            for y in floor - 2..=floor + 4 {
                let cell = g.cell(x, y, z);
                if cell.kind == RESOURCE_KIND {
                    let variant = block_kinds::variant(cell.data);
                    assert!(block_kinds::hardness(cell.kind, variant) <= 300);
                    assert!(!is_protected_cell(cell));
                    assert_eq!(cell.data & NO_ITEM_CELL_BIT, 0, "gives its ore");
                    ore += 1;
                } else if cell.kind == HARD_PLAZA_KIND {
                    assert!(is_protected_cell(cell));
                    let marks = NO_ITEM_CELL_BIT | PROTECTED_CELL_BIT;
                    assert_eq!(cell.data & marks, marks);
                    rock += 1;
                }
            }
        }
    }
    assert!(ore >= 3 && rock > ore, "{ore} ore, {rock} rock");
}
