//! The hub's terrain as map columns: what an instance sends ([`Instance::column`]) and shows
//! ([`Instance::cell_at`]) once its world has edits, a cornerstone's blocks and placed objects.
//! The columns are made up here; nothing comes from a capture.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Instant;

use libretrv_content::kiwi::{self, Cell, ChunkCells, KiwiChunk, KiwiColumn};
use libretrv_store::{Store, WorldKind};
use libretrv_world::{
    AIR_CELL, BAND_BELOW, Block, BlockPos, ColumnData, ColumnSet, ColumnTerrain, HARD_PLAZA_KIND,
    LOT_DIMS, PROTECTED_CELL_BIT, PlotSpec, ProtectionSwitch, SessionId, WorldEvent, WorldFactory,
    WorldSpec, adventure::LOT_BASE, open_cell,
};

use crate::common::*;

/// The terrain's ground: stone up to this height, air with sky light above.
const GROUND: usize = 20;

/// Stone, as the made-up columns hold it.
const STONE_CELL: Cell = Cell {
    kind: 3,
    data: 0x0000_0002,
    light: 0,
};

/// A protected plaza cell at local (1, GROUND, 1) of each column.
const PLAZA_CELL: Cell = Cell {
    kind: HARD_PLAZA_KIND,
    data: 0x6012_3456,
    light: 0,
};

/// A made-up fixed part: the colour varint in 5 bytes and a cell count of `cells`.
fn fixed(cells: usize) -> [u8; kiwi::CHUNK_FIXED_LEN] {
    let mut out = kiwi::BLANK_FIXED;
    out[74..78].copy_from_slice(&(cells as u32).to_le_bytes());
    out
}

/// Stone up to [`GROUND`] with one plaza cell, sky above.
fn ground_column() -> KiwiColumn {
    ground_column_with(&[])
}

/// [`ground_column`] with the cells `extra` at their column-local positions.
fn ground_column_with(extra: &[([usize; 3], Cell)]) -> KiwiColumn {
    let chunks = (0..kiwi::COLUMN_CHUNKS)
        .map(|k| {
            let low = k * kiwi::CHUNK_EDGE;
            let heights = low..low + kiwi::CHUNK_EDGE;
            if low > GROUND && !extra.iter().any(|(at, _)| heights.contains(&at[1])) {
                return KiwiChunk::empty(fixed(0));
            }
            let mut cells = ChunkCells::filled(AIR_CELL);
            for y in 0..kiwi::CHUNK_EDGE {
                for z in 0..kiwi::CHUNK_EDGE {
                    for x in 0..kiwi::CHUNK_EDGE {
                        let held = extra.iter().find(|(at, _)| *at == [x, low + y, z]);
                        let cell = match (held, low + y) {
                            (Some(&(_, cell)), _) => cell,
                            (None, GROUND) if (x, z) == (1, 1) => PLAZA_CELL,
                            (None, h) if h <= GROUND => STONE_CELL,
                            _ => continue,
                        };
                        cells.set(ChunkCells::index(x, y, z).unwrap(), cell);
                    }
                }
            }
            let solid = cells.solid_count();
            KiwiChunk {
                version: kiwi::KIWI_VERSION,
                fixed: fixed(solid),
                cells: Some(cells),
                tail: kiwi::NO_RECORDS.to_vec(),
            }
        })
        .collect();
    KiwiColumn {
        version: kiwi::KIWI_VERSION,
        stamp: 1,
        reserved: 0,
        anchors: Vec::new(),
        anchor_pad: [0; 4],
        chunks,
    }
}

/// The made-up entry's columns, outside the test layout's protected centre, around the spawn
/// column (40, 40).
pub const ENTRY: [[i32; 2]; 4] = [[32, 32], [48, 32], [32, 48], [48, 48]];

/// The terrain of the made-up entry's columns, flat beyond them.
pub fn terrain() -> ColumnTerrain {
    terrain_with(&[])
}

/// [`terrain`] with the cells `extra` at their column-local positions in each column.
pub fn terrain_with(extra: &[([usize; 3], Cell)]) -> ColumnTerrain {
    let column = ground_column_with(extra);
    let entry = ENTRY.map(|origin| ColumnData::from_kiwi(origin, &column, &[], Some(1), true));
    let set = ColumnSet::from_entry(entry.into_iter().map(Result::unwrap)).unwrap();
    ColumnTerrain::from_set(set, &content().blocks, [40, 40]).unwrap()
}

/// The lot of the plot on the flat ground east of the columns.
const LOT: [i32; 2] = [96, 96];

/// A harness whose hub's terrain is `terrain`, with a plot at [`LOT`].
fn harness(terrain: ColumnTerrain) -> Harness {
    harness_on(terrain, LOT)
}

/// [`harness`] with the plot's lot at `lot`.
fn harness_on(terrain: ColumnTerrain, lot: [i32; 2]) -> Harness {
    let content = content();
    let flat = flat_worlds(&content.blocks);
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        if spec.kind == WorldKind::Hub {
            setup.generator = Box::new(terrain.clone());
            let (origin, floor) = (lot, GROUND as i32 + 1);
            let facing = 0;
            setup.config.plots = vec![PlotSpec {
                origin,
                floor,
                facing,
            }];
        }
        Ok(setup)
    });
    Harness::with_factory(Store::open_in_memory().unwrap(), content, factory)
}

pub fn decoded(blob: &[u8]) -> KiwiColumn {
    KiwiColumn::decode(&kiwi::inflate_column(blob).unwrap()).unwrap()
}

/// The cell at block `pos` of `column`, whose origin is `origin`.
pub fn cell_in(column: &KiwiColumn, origin: [i32; 2], pos: [i32; 3]) -> Option<Cell> {
    let [x, y, z] = pos;
    column.cell(
        (x - origin[0]) as usize,
        y as usize,
        (z - origin[1]) as usize,
    )
}

#[test]
fn cornerstone_holds_lot_column() {
    // A plot on an entry column, whose plaza cell the client protects, a tree's crown over its
    // floor and leaves 179 over it, past the band's top.
    let lot = ENTRY[0];
    let (crown, high) = ([3, GROUND + 6, 4], [12, GROUND + 180, 9]);
    let leaves = Cell {
        kind: 21,
        data: 0x0000_0005,
        light: 0,
    };
    let extra = [(crown, leaves), (high, leaves)];
    let mut t = harness_on(terrain_with(&extra), lot);
    let alice = t.account("Alice");
    // The saved build: a block over the plaza cell and one beside it, the layer under the floor.
    let under = (BAND_BELOW - 1) as u32;
    let index = |x, z| x + LOT_DIMS[0] * (z + LOT_DIMS[2] * under);
    let build = BTreeMap::from([(index(1, 1), RED), (index(2, 1), RED)]);
    let blocks = &t.registry.content().blocks;
    let blob = libretrv_world::voxels::encode(LOT_DIMS, &build, blocks).unwrap();
    let red = libretrv_world::block_cell(blocks, RED);
    t.store
        .cornerstones()
        .save(alice, 0, None, &blob, None)
        .unwrap();
    t.join(1, alice);
    let t0 = Instant::now();
    let plot = plot_at(t.hub(), lot);
    t.registry
        .claim_plot(&mut t.store, SessionId(1), plot, t0)
        .unwrap();

    // Step k writes the layer k over the floor and the one k + 1 under it. Step 0 writes the
    // layer under the floor but the plaza cell, step 5 the crown and a layer of the base, step
    // 179 the leaves over the band.
    let [x, z] = lot;
    let at = |[cx, cy, cz]: [usize; 3]| BlockPos::new(x + cx as i32, cy as i32, z + cz as i32);
    let changed = |events: &[WorldEvent]| -> Vec<BTreeSet<BlockPos>> {
        let changes = events.iter().filter_map(|event| match event {
            WorldEvent::BlocksChanged(changes) => Some(changes.iter().map(|c| c.pos).collect()),
            _ => None,
        });
        changes.collect()
    };
    let cells = (0..256).flat_map(|y| (0..16).flat_map(move |z| (0..16).map(move |x| [x, y, z])));
    let plaza = [1, GROUND, 1];
    let under: BTreeSet<BlockPos> = cells
        .clone()
        .filter(|&cell| cell[1] <= GROUND && cell != plaza)
        .map(at)
        .collect();
    let layer = |y: usize| -> BTreeSet<BlockPos> {
        under
            .iter()
            .copied()
            .filter(|pos| pos.y == y as i32)
            .collect()
    };
    let first = changed(&to(&t.registry.tick(t0), 1));
    assert_eq!(first, [layer(GROUND)]);
    let step = tuning().cornerstones.layer_step;
    // A tick sends every step due by then, each in its own change.
    let fifth = changed(&to(&t.registry.tick(t0 + step * 5), 1));
    let mut expected: Vec<BTreeSet<BlockPos>> = (1..=5).map(|k| layer(GROUND - k)).collect();
    expected[4].insert(at(crown));
    assert_eq!(fifth, expected);
    let base = changed(&to(&t.registry.tick(t0 + step * GROUND as u32), 1));
    let expected: Vec<BTreeSet<BlockPos>> = (6..=GROUND).map(|k| layer(GROUND - k)).collect();
    assert_eq!(base, expected);
    let top = changed(&to(&t.registry.tick(t0 + step * 179), 1));
    assert_eq!(top, [BTreeSet::from([at(high)])]);
    t.registry.tick(t0 + RAISED);

    // Risen: the base under the floor, the build's block beside the plaza cell, air over the
    // floor to the column's top, in the column it sends, the entry's too, and the cells it shows.
    let shown = |[cx, cy, cz]: [usize; 3]| match (cx, cy, cz) {
        (1, GROUND, 1) => Some(PLAZA_CELL),
        (2, GROUND, 1) => red,
        (_, cy, _) if cy <= GROUND => Some(LOT_BASE),
        _ => Some(AIR_CELL),
    };
    let hub = t.hub();
    let sent = decoded(&hub.column(lot, false).unwrap().unwrap().column);
    let entry = decoded(&hub.entry_column(lot, false).unwrap().unwrap().column);
    for cell in cells.clone() {
        let [cx, cy, cz] = cell;
        let expected = shown(cell);
        // A chunk without cells holds air.
        let held = |column: &KiwiColumn| column.cell(cx, cy, cz).or(Some(AIR_CELL));
        assert_eq!(
            (held(&sent), held(&entry)),
            (expected, expected),
            "{cell:?}"
        );
        assert_eq!(hub.cell_at(at(cell), false), expected, "{cell:?}");
    }

    // Picked up, the cells shown are the world's again: under the floor but the plaza cell, the
    // crown and the leaves change back.
    let removal = t
        .registry
        .remove_cornerstone(&mut t.store, SessionId(1))
        .unwrap();
    let mut back = under;
    back.extend([at(crown), at(high)]);
    assert_eq!(changed(&to(&removal.events, 1)), [back]);
    let terrain = terrain_with(&extra);
    for cell in cells {
        let pos = at(cell);
        assert_eq!(
            t.hub().cell_at(pos, false),
            terrain.cell_at(pos),
            "{cell:?}"
        );
    }
}

#[test]
fn column_bakes_edits_and_objects() {
    let mut t = harness(terrain());
    assert_eq!(
        t.hub().spawn().y,
        (GROUND + 1) as f32,
        "on the columns' ground"
    );
    let alice = t.account("Alice");
    t.join(1, alice);
    let origin = [32, 32];
    // Nothing edited yet: the column as the terrain has it.
    let before = t.hub().column(origin, false).unwrap().unwrap();
    assert_eq!((before.x, before.z), (32, 32));
    assert_eq!((before.owner, before.apply_owner), (Some(1), true));
    assert_eq!(decoded(&before.column), {
        let data = ColumnData::from_kiwi(origin, &ground_column(), &[], None, false).unwrap();
        data.to_kiwi(false, &[])
    });
    let again = t.hub().column(origin, false).unwrap().unwrap();
    assert!(Arc::ptr_eq(&before.column, &again.column), "kept");

    // A block placed on the ground, one taken out of it, a block without a material, and an
    // object on air; and an edit in the next column east.
    let (placed, dug, plain, object) = ([40, 21, 40], [41, 20, 40], [42, 21, 40], [43, 21, 41]);
    t.edit(1, BlockPos::from(placed), RED).unwrap();
    t.edit(1, BlockPos::from(dug), Block::Air).unwrap();
    t.edit(1, BlockPos::from(plain), BLUE).unwrap();
    t.registry
        .place_object(
            &mut t.store,
            SessionId(1),
            "placeable/deco/plant_01",
            BlockPos::from(object),
            0,
        )
        .unwrap();
    t.edit(1, BlockPos::new(50, 21, 40), RED).unwrap();
    // A cornerstone out on the flat column, its owner's block inside it.
    t.place(1, LOT).unwrap();
    let kept = [105, 21, 105];
    t.edit(1, BlockPos::from(kept), RED).unwrap();
    assert_eq!(
        t.hub().edit_count(),
        4,
        "the cornerstone's block is the cornerstone's"
    );

    let red = libretrv_world::block_cell(&t.registry.content().blocks, RED).unwrap();
    let hub = t.hub();
    for open in [false, true] {
        let after = hub.column(origin, open).unwrap().unwrap();
        assert!(!Arc::ptr_eq(&before.column, &after.column));
        let column = decoded(&after.column);
        let at = |pos| cell_in(&column, origin, pos);
        assert_eq!(at(placed), Some(red), "the placed block");
        assert_eq!(at(dug), Some(AIR_CELL), "the block taken out");
        // A block without a material is no cell: the terrain's shows.
        assert_eq!(at(plain), Some(AIR_CELL));
        assert_eq!(hub.cell_at(BlockPos::from(plain), open), None);
        assert_eq!(at(object), Some(AIR_CELL), "the object stands on air");
        assert_eq!(at([39, 20, 39]), Some(STONE_CELL), "the terrain elsewhere");
        // The plaza cell opened in the open variant only; the edits never.
        let plaza = if open {
            open_cell(PLAZA_CELL)
        } else {
            PLAZA_CELL
        };
        assert_eq!(at([33, GROUND as i32, 33]), Some(plaza));
        assert_eq!(
            at([33, GROUND as i32, 33]).map(|c| c.data & PROTECTED_CELL_BIT != 0),
            Some(!open)
        );
        // What the column holds is what the instance shows.
        for pos in [placed, dug, object, [39, 20, 39], [33, GROUND as i32, 33]] {
            assert_eq!(hub.cell_at(BlockPos::from(pos), open), at(pos), "{pos:?}");
        }
        // The edit east is in its own column only.
        assert_eq!(at([47, 21, 40]), Some(AIR_CELL));
        let east = decoded(&hub.column([48, 32], open).unwrap().unwrap().column);
        assert_eq!(cell_in(&east, [48, 32], [50, 21, 40]), Some(red));
    }
    // Unchanged since: kept.
    let first = hub.column(origin, false).unwrap().unwrap();
    let second = hub.column(origin, false).unwrap().unwrap();
    assert!(Arc::ptr_eq(&first.column, &second.column));
    // Off the columns: the flat column's cells, a cornerstone's block baked into its column,
    // which its plot owns.
    assert_eq!(
        hub.cell_at(BlockPos::new(400, GROUND as i32, 400), false),
        Some(STONE_CELL)
    );
    let flat = hub.column(LOT, false).unwrap().unwrap();
    assert_eq!(
        (flat.owner, flat.apply_owner),
        (Some(plot_at(hub, LOT).0), true)
    );
    assert_eq!(cell_in(&decoded(&flat.column), [96, 96], kept), Some(red));
    assert_eq!(hub.cell_at(BlockPos::from(kept), false), Some(red));
    let elsewhere = hub.column([160, 160], false).unwrap().unwrap();
    assert_eq!(
        cell_in(&decoded(&elsewhere.column), [160, 160], [170, 21, 170]),
        Some(AIR_CELL)
    );
    assert!(
        hub.column([8, 0], false).unwrap().is_err(),
        "not a column origin"
    );

    // A world whose terrain is not made of columns sends none, and shows its blocks' cells.
    let flat = Harness::new();
    assert!(flat.hub().column(origin, false).is_none());
    assert!(flat.hub().column_terrain().is_none());
    assert_eq!(
        flat.hub()
            .cell_at(BlockPos::new(100, SURFACE + 1, 100), false),
        Some(AIR_CELL)
    );
}

#[test]
fn protection_switch_resends_columns() {
    let mut t = harness(terrain());
    let (alice, bob, carol) = (t.account("Alice"), t.account("Bob"), t.account("Carol"));
    t.join(1, alice);
    t.join(2, bob);
    let hub = t.hub;
    // Off: every player of the hub, in session order; the switch is in force at once.
    let off = t
        .registry
        .set_protection(&mut t.store, server(), hub, false, None)
        .unwrap();
    assert_eq!(
        off,
        ProtectionSwitch {
            changed: true,
            resend: vec![SessionId(1), SessionId(2)]
        }
    );
    assert!(!t.hub().world().protection);
    // The same switch again: nothing changed, nobody named.
    assert_eq!(
        t.registry
            .set_protection(&mut t.store, server(), hub, false, None)
            .unwrap(),
        ProtectionSwitch::default()
    );
    // Back on with Bob gone: Alice alone.
    t.registry.leave(&mut t.store, SessionId(2)).unwrap();
    let on = t
        .registry
        .set_protection(&mut t.store, server(), hub, true, None)
        .unwrap();
    assert_eq!(on.resend, [SessionId(1)]);
    assert!(t.hub().world().protection);
    // An adventure world's flat terrain carries no protection: its players are not named.
    let adventure = t
        .registry
        .create_world(&mut t.store, "adventure-1", WorldKind::Adventure, None)
        .unwrap()
        .id;
    t.registry
        .join(
            &mut t.store,
            adventure,
            SessionId(3),
            libretrv_world::PlayerSeed::new(carol),
        )
        .unwrap();
    let flat = t
        .registry
        .set_protection(&mut t.store, server(), adventure, false, None)
        .unwrap();
    assert_eq!((flat.changed, flat.resend), (true, Vec::new()));
}

#[test]
fn terrain_keeps_cell_class() {
    use libretrv_world::block_kinds::CellClass::{self, BulletsOnly, Free, PlayersOnly, WalkSolid};
    use libretrv_world::walks::WalkCells;
    use libretrv_world::worlds::{TierWorld, ZoneLevel};
    // The four kinds a player stands on and a walk does not, and a plant only a bullet meets.
    let cell = |kind| Cell {
        kind,
        data: 0,
        light: 0,
    };
    let kinds = [(2, 109), (3, 120), (4, 121), (5, 122), (6, 8)];
    let extra = kinds.map(|(x, kind)| ([x, GROUND + 1, 3], cell(kind)));
    let terrain = terrain_with(&extra);
    assert!(ENTRY.iter().all(|&origin| terrain.has_classes(origin)));
    let mut t = harness(terrain);
    let alice = t.account("Alice");
    t.join(1, alice);
    let at = |x, y, z| BlockPos::new(x, y, z);
    let (placed, dug, kept) = (at(40, 21, 40), at(41, 20, 40), at(105, 21, 105));
    assert_eq!(t.hub().blocks().class_at(placed), Free);
    t.edit(1, placed, RED).unwrap();
    t.edit(1, dug, Block::Air).unwrap();
    t.place(1, LOT).unwrap();
    t.edit(1, kept, RED).unwrap();

    let class_of = |cell: Option<Cell>| cell.map_or(Free, |c| CellClass::of(c.kind));
    for open in [false, true] {
        if open {
            let hub = t.hub;
            let switch = t
                .registry
                .set_protection(&mut t.store, server(), hub, false, None);
            switch.unwrap();
        }
        let (hub, blocks) = (t.hub(), t.hub().blocks());
        // An entry column and the cornerstone's on the flat column, every cell, read alone and by
        // one reader across both columns.
        let mut reader = blocks.class_reader();
        for [ox, oz] in [ENTRY[0], LOT] {
            for (x, y, z) in (0..16 * 256 * 16).map(|i| (ox + i % 16, i / 256, oz + i / 16 % 16)) {
                let shown = class_of(hub.cell_at(at(x, y, z), open));
                let read = [blocks.class_at(at(x, y, z)), reader.class_at(at(x, y, z))];
                assert_eq!(read, [shown; 2], "{x} {y} {z} open {open}");
            }
        }
        // Many cells read up at once, past the column's ends too, are each cell's.
        for [ox, oz] in [ENTRY[0], LOT] {
            for i in 0..16 * 16 * 26 {
                let from = [ox + i % 16, i / 256 * 10 - 4, oz + i / 16 % 16];
                let one = |k: &i32| {
                    let cell = [from[0], from[1] + k, from[2]];
                    blocks.class_reader().walk_solid(cell) == Some(false)
                };
                let each = (0..13).filter(one).fold(0, |bits, k| bits | 1 << k);
                assert_eq!(reader.free_cells(from, 13), each, "{from:?} open {open}");
            }
        }
        let row: Vec<CellClass> = (32..40).map(|x| blocks.class_at(at(x, 21, 35))).collect();
        assert_eq!(
            row,
            [
                Free,
                Free,
                PlayersOnly,
                PlayersOnly,
                PlayersOnly,
                PlayersOnly,
                BulletsOnly,
                Free
            ]
        );
        assert_eq!(blocks.class_at(at(33, 20, 33)), WalkSolid, "the plaza cell");
        assert_eq!(
            [placed, kept, dug].map(|pos| blocks.class_at(pos).collides()),
            [true, true, false]
        );
    }

    // Generated ground made at send with no pool, and at a first read.
    let world = TierWorld::new(ZoneLevel::NOVICE, 3);
    let ground = libretrv_world::AdventureGround::new(world, crate::worlds::template()).unwrap();
    let set = ColumnSet::adventure(ground, [[0, 0]]).unwrap();
    let terrain = ColumnTerrain::from_set(set, &content().blocks, [0, 0]).unwrap();
    assert!(!terrain.has_classes([0, 0]));
    terrain.encode_column([0, 0], false, &[]).unwrap();
    assert!(terrain.has_classes([0, 0]) && !terrain.has_classes([16, 0]));
    for y in 0..256 {
        for pos in [at(y % 16, y, 15 - y / 16), at(16 + y % 16, y, y / 16)] {
            let shown = class_of(terrain.shown_cell(pos, false));
            assert_eq!(terrain.class_at(pos), Some(shown), "{pos:?}");
        }
    }
    assert!(terrain.has_classes([16, 0]));
}
