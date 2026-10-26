//! The hub's terrain as map columns: what an instance sends ([`Instance::column`]) and shows
//! ([`Instance::cell_at`]) once its world has edits, a cornerstone's blocks and placed objects.
//! The columns are made up here; nothing comes from a capture.

use std::sync::Arc;

use trove_content::kiwi::{self, Cell, ChunkCells, KiwiChunk, KiwiColumn};
use trove_store::{Store, WorldKind};
use trove_world::{
    AIR_CELL, Block, BlockPos, ColumnData, ColumnSet, ColumnTerrain, HARD_PLAZA_KIND,
    PROTECTED_CELL_BIT, ProtectionSwitch, SessionId, WorldFactory, WorldSpec, open_cell,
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
            if low > GROUND {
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

/// A harness whose hub's terrain is `terrain`.
fn harness(terrain: ColumnTerrain) -> Harness {
    let content = content();
    let flat = flat_worlds(&content.blocks);
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        if spec.kind == WorldKind::Hub {
            setup.generator = Box::new(terrain.clone());
        }
        Ok(setup)
    });
    Harness::with_factory(Store::open_in_memory().unwrap(), content, factory)
}

fn decoded(blob: &[u8]) -> KiwiColumn {
    KiwiColumn::decode(&kiwi::inflate_column(blob).unwrap()).unwrap()
}

/// The cell at block `pos` of `column`, whose origin is `origin`.
fn cell_in(column: &KiwiColumn, origin: [i32; 2], pos: [i32; 3]) -> Option<Cell> {
    let [x, y, z] = pos;
    column.cell(
        (x - origin[0]) as usize,
        y as usize,
        (z - origin[1]) as usize,
    )
}

#[test]
fn edits_and_objects_are_baked_into_the_encoded_column() {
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
    t.registry
        .place_cornerstone(
            &mut t.store,
            SessionId(1),
            BlockPos::new(100, GROUND as i32, 100),
        )
        .unwrap();
    let kept = [105, 21, 105];
    t.edit(1, BlockPos::from(kept), RED).unwrap();
    assert_eq!(
        t.hub().edit_count(),
        4,
        "the cornerstone's block is the cornerstone's"
    );

    let red = trove_world::block_cell(&t.registry.content().blocks, RED).unwrap();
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
    // Off the columns: the flat column's cells, a cornerstone's block baked into its column.
    assert_eq!(
        hub.cell_at(BlockPos::new(400, GROUND as i32, 400), false),
        Some(STONE_CELL)
    );
    let flat = hub.column([96, 96], false).unwrap().unwrap();
    assert_eq!((flat.owner, flat.apply_owner), (None, false));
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
fn a_protection_switch_names_the_players_whose_columns_go_again() {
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
            trove_world::PlayerSeed::new(carol),
        )
        .unwrap();
    let flat = t
        .registry
        .set_protection(&mut t.store, server(), adventure, false, None)
        .unwrap();
    assert_eq!((flat.changed, flat.resend), (true, Vec::new()));
}
