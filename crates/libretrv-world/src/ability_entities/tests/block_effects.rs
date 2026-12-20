//! Water, transformers, a mount's laid blocks and building blocks the server changes.

use super::*;

/// Water a converter's patch feeds goes back with that patch, even where another patch's revert
/// woke it. A 2 by 2 of one holder's water for 2 s inside a ring of another's for 4 s leaves no
/// pool behind. The Uplands' plasma mortars, side by side on a slab, left one that ran for good.
#[test]
fn fed_water_reverts_with_patch() {
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |mut content| {
        let mut palette = palette();
        palette.entries.push(PaletteEntry {
            index: 4,
            path: "placeable/block/gameplay/water".to_owned(),
            block_type: None,
            flags: None,
            value: None,
            raw: [Some(38), Some(0), Some(0)],
        });
        content.blocks = BlockCatalog::from_palette(&palette).unwrap();
        content
    });
    let holders = [rig.join(1), rig.join(2)];
    rig.place(1, 0.5, 0.5);
    rig.place(2, 0.5, 2.5);
    let water = |lasts| libretrv_content::tables::BlockTransformer {
        cells: Cells::Shape {
            shape: MeleeShape::Sphere { radius: 0.1 },
            offset: [0.0; 3],
            air: true,
        },
        kinds: [Vec::new(), Vec::new()],
        supported: false,
        refused_flags: 0,
        put: libretrv_content::tables::PutBlock::Placeable(
            "placeable/block/gameplay/water".to_owned(),
        ),
        spare_holder: false,
        flags: [0, 0],
        lasts: Some(lasts),
        cap: None,
        period: 100.0,
        refused: Vec::new(),
        allowed: Vec::new(),
    };
    // On the stone, y 32: the hole x and z 10 to 11, the ring round it 9 to 12.
    let hole: Vec<BlockPos> = [(10, 10), (11, 10), (10, 11), (11, 11)]
        .map(|(x, z)| BlockPos::new(x, 32, z))
        .into();
    let ring: Vec<BlockPos> = (9..=12)
        .flat_map(|x| (9..=12).map(move |z| BlockPos::new(x, 32, z)))
        .filter(|pos| !hole.contains(pos))
        .collect();
    rig.outside(0, |instance, _| {
        for (cells, holder, lasts) in [(&hole, holders[0], 2.0), (&ring, holders[1], 4.0)] {
            for pos in cells {
                let at = [pos.x, pos.y, pos.z].map(|v| v as f32 + 0.5);
                instance.sim.converting.push(crate::converters::Conversion {
                    transformer: water(lasts),
                    holder,
                    at,
                    yaw: 0.0,
                });
            }
        }
    });
    let kind = |rig: &Rig, pos: BlockPos| rig.view().cell_at(pos, true).map(|cell| cell.kind);
    rig.tick(40);
    assert!(
        hole.iter()
            .chain(&ring)
            .all(|&pos| kind(&rig, pos) == Some(19))
    );
    // The hole's water gone at 2 s, the ring's still cells fill it again; at 4 s the ring goes,
    // and every cell its water fed goes with it.
    for ms in (80..=12_000).step_by(40) {
        rig.tick(ms);
    }
    assert_eq!(rig.view().flow_counts().layer, 0);
    assert!(
        hole.iter()
            .chain(&ring)
            .all(|&pos| kind(&rig, pos) == Some(0))
    );
}

/// A `Transformer` (the ice mounts') puts its kind, of value 0, in the cells under its holder,
/// each keeping its quarter turn, and spares the cells its holder's box meets.
#[test]
fn transformer_spares_holder() {
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |mut content| {
        let mut palette = palette();
        palette.entries.push(PaletteEntry {
            index: 4,
            path: "placeable/block/gameplay/permafrost".to_owned(),
            block_type: None,
            flags: None,
            value: None,
            raw: [Some(204), Some(0), Some(0)],
        });
        content.blocks = BlockCatalog::from_palette(&palette).unwrap();
        content
    });
    let holder = rig.join(1);
    rig.place(1, 0.5, 0.5);
    let frost = libretrv_content::tables::BlockTransformer {
        cells: Cells::Shape {
            shape: MeleeShape::Box {
                size: [0.25, 1.2, 0.25],
            },
            offset: [0.0, -0.5, 0.0],
            air: false,
        },
        kinds: [vec![3], Vec::new()],
        supported: false,
        refused_flags: 0,
        put: libretrv_content::tables::PutBlock::Kind(102),
        spare_holder: true,
        flags: [2, 0],
        lasts: Some(2.0),
        cap: None,
        period: 100.0,
        refused: Vec::new(),
        allowed: Vec::new(),
    };
    // Under her feet, (0, 31, 0) and (0, 30, 0), stone; the stone put at her shins, (0, 32, 0),
    // her box meets.
    let [shins, under, deeper] = [32, 31, 30].map(|y| BlockPos::new(0, y, 0));
    rig.outside(0, |instance, _| {
        let stone = instance.cell_at(under, true).expect("stone");
        instance.transient.set(shins, stone);
        let turned = libretrv_content::kiwi::Cell {
            data: stone.data | 1 << 27,
            ..stone
        };
        instance.transient.set(under, turned);
        instance.sim.converting.push(crate::converters::Conversion {
            transformer: frost,
            holder,
            at: [0.5, 32.0, 0.5],
            yaw: 0.0,
        });
    });
    rig.tick(40);
    let cell = |pos| rig.view().cell_at(pos, true).expect("a cell");
    assert_eq!(cell(shins).kind, 3);
    let [under, deeper] = [cell(under), cell(deeper)];
    assert_eq!((under.kind, deeper.kind), (102, 102));
    assert_eq!(under.data, 2 << 29 | 1 << 27);
    assert_eq!(deeper.data, 2 << 29);
}

/// A converter of the chosen block (the Bovine Buildmaster's, the Seed Sower's) lays it from its
/// rider's build bag on the open cells over the ground across its way. It lays it 1.5 blocks
/// behind it, while it moves. It lays the block's own value under the converter's turn, and its
/// rider is told too.
#[test]
fn mount_lays_rider_block() {
    use crate::{ContainerKind, ItemStack};
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    // Two colour blocks of value 0x1234 (kind 24), the second placed only in a club's world.
    const GREEN: &str = "placeable/block/color/green_01";
    const CLUB_ONLY: &str = "placeable/block/color/club_01";
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |content| {
        let mut palette = palette();
        for (index, path) in [(4, GREEN), (5, CLUB_ONLY)] {
            palette.entries.push(PaletteEntry {
                index,
                path: path.to_owned(),
                block_type: None,
                flags: None,
                value: None,
                raw: [Some(48), Some(0), Some(0x2468)],
            });
        }
        let item = |path, placement_rules| ItemDef {
            stackable: true,
            placement_rules,
            ..ItemDef::new(path)
        };
        let not_public = crate::placement_rules::NOT_PUBLIC;
        let items = vec![item(GREEN, 0), item(CLUB_ONLY, not_public)];
        WorldContent {
            blocks: BlockCatalog::from_palette(&palette).unwrap(),
            ..content
        }
        .with_items(ItemCatalog::from_items(items))
    });
    let starter = vec![
        (ContainerKind::Build, 0, ItemStack::new(GREEN, 5)),
        (ContainerKind::Build, 1, ItemStack::new(CLUB_ONLY, 5)),
    ];
    let rider = rig.join_seeded(1, |seed| seed.with_starter_items(starter));
    let session = SessionId(1);
    let paver = libretrv_content::tables::BlockTransformer {
        cells: Cells::GroundPath {
            depth: 1,
            width: 3,
            ground: vec![3],
        },
        kinds: [Vec::new(), Vec::new()],
        supported: false,
        refused_flags: 0,
        put: libretrv_content::tables::PutBlock::Chosen { kinds: vec![24] },
        spare_holder: true,
        flags: [0, 0],
        lasts: None,
        cap: None,
        period: 100.0,
        refused: Vec::new(),
        allowed: Vec::new(),
    };
    // Facing +x, the cells it puts take the quarter turn 1.
    let lay = |rig: &mut Rig, chosen, x: f32, velocity| {
        rig.registry.choose_block(session, Some(chosen));
        let at = Position::new(x, GROUND, 4.5);
        (rig.registry
            .move_player(session, at, Rotation::default(), velocity))
        .unwrap();
        rig.outside(0, |instance, _| {
            instance.sim.converting.push(crate::converters::Conversion {
                transformer: paver.clone(),
                holder: rider,
                at: at.to_array(),
                yaw: std::f32::consts::FRAC_PI_2,
            });
        });
        let told = rig.tick(40);
        let own = told.iter().filter(|out| out.to == session);
        let changes = own.filter(|out| matches!(out.event, WorldEvent::BlocksChanged(_)));
        let row = [-1, 0, 1].map(|step| BlockPos::new(x as i32 + step, 32, 3));
        let cells = row.map(|pos| (rig.view().block_at(pos), rig.view().cell_at(pos, true)));
        (changes.count(), cells)
    };
    let held = |rig: &Rig, item| rig.registry.held_count(session, item);
    let laid = (Block::Palette(BlockId(4)), 1 << 27 | 0x1234);
    let shown = |cells: [(Block, Option<libretrv_content::kiwi::Cell>); 3]| {
        cells.map(|(block, cell)| (block, cell.map(|cell| cell.data)))
    };
    let (told, cells) = lay(&mut rig, 0, 0.5, [0.0; 3]);
    assert_eq!((told, cells.map(|(block, _)| block)), (0, [Block::Air; 3]));
    let (told, cells) = lay(&mut rig, 0, 0.5, [0.0, 0.0, 4.0]);
    assert_eq!((told, shown(cells)), (3, [(laid.0, Some(laid.1)); 3]));
    assert_eq!(held(&rig, GREEN), 2);
    // The club's block, refused in the hub: nothing laid, nothing spent.
    let (told, cells) = lay(&mut rig, 1, 10.5, [0.0, 0.0, 4.0]);
    assert_eq!((told, cells.map(|(block, _)| block)), (0, [Block::Air; 3]));
    assert_eq!(held(&rig, CLUB_ONLY), 5);
    // Under her and ahead, nothing.
    assert_eq!(rig.view().block_at(BlockPos::new(0, 32, 4)), Block::Air);
}

// building blocks the server changes

/// A mimic placed from the build bag becomes the block of its neighbour's cell as it shows, a
/// converter's ice over air too, with that cell's word. One mimic is spent and the others are
/// told (its placer gets its placing's answer from trvd). A monorail switch pressed takes its
/// ring's next piece, everyone told.
#[test]
fn mimic_copies_neighbour_and_switch_turns() {
    use crate::{ContainerKind, ItemStack};
    const MIMIC: &str = "placeable/block/building/mimic_01";
    const ICE: BlockId = BlockId(5);
    const RAIL: BlockId = BlockId(6);
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |content| {
        let mut palette = palette();
        let entries = [
            (4, MIMIC, [344, 0, 0]),
            (5, "placeable/block/gameplay/permafrost", [204, 0, 0]),
            (6, "placeable/block/monorail/intersection_01", [242, 0, 20]),
        ];
        for (index, path, [kind, flags, value]) in entries {
            palette.entries.push(PaletteEntry {
                index,
                path: path.to_owned(),
                block_type: None,
                flags: None,
                value: None,
                raw: [Some(kind), Some(flags), Some(value)],
            });
        }
        WorldContent {
            blocks: BlockCatalog::from_palette(&palette).unwrap(),
            ..content
        }
    });
    let starter = vec![(ContainerKind::Build, 0, ItemStack::new(MIMIC, 3))];
    rig.join_seeded(1, |seed| seed.with_starter_items(starter));
    rig.join(2);
    // Beside the mimic's cell, over air, a converter's ice turned a quarter.
    let (at, side) = (BlockPos::new(5, 32, 5), BlockPos::new(6, 32, 5));
    let ice = libretrv_content::kiwi::Cell {
        kind: 102,
        data: 1 << 27,
        light: crate::columns::SOLID_LIGHT,
    };
    rig.outside(0, |instance, _| instance.transient.set(side, ice));
    let placed = rig
        .registry
        .place_held_block(SessionId(1), at, Block::Palette(BlockId(4)), MIMIC, None)
        .unwrap();
    let change = placed.change.map(|change| (change.pos, change.block));
    assert_eq!(change, Some((at, Block::Palette(ICE))));
    assert_eq!(rig.view().cell_at(at, true), Some(ice));
    assert_eq!(rig.registry.held_count(SessionId(1), MIMIC), 2);
    let told = |events: &[Outgoing], session| {
        let to = events.iter().filter(|out| out.to == SessionId(session));
        to.filter(|out| matches!(out.event, WorldEvent::BlocksChanged(_)))
            .count()
    };
    assert_eq!((told(&placed.events, 1), told(&placed.events, 2)), (0, 1));
    // A monorail intersection (value 10) pressed swaps to the other (14).
    let rail = BlockPos::new(8, 32, 8);
    rig.blocks(&[[8, 32, 8]], RAIL);
    let pressed = rig.registry.press_block(SessionId(1), rail).unwrap();
    let cell = rig.view().cell_at(rail, true).unwrap();
    assert_eq!((cell.kind, cell.data), (121, 14));
    assert_eq!((told(&pressed, 1), told(&pressed, 2)), (1, 1));
}
