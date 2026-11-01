//! MVP 3 and the batching rules: edits and cornerstones survive a restart (a file-backed database
//! closed and reopened).

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use serde_json::json;
use trove_store::{AccountId, ProfileMeta, Store, WorldId};
use trove_world::{
    Block, BlockId, BlockPos, ClassId, FlushPolicy, PlayerSeed, SessionId, WorldError, WorldEvent,
    voxels,
};

use crate::common::{EAST, GLASS, Harness, RED, STONE, SURFACE, WEST, content, joined_entity, to};

fn open(path: &Path) -> Harness {
    Harness::with_store(Store::open(path).unwrap())
}

fn plotted(path: &Path) -> Harness {
    Harness::with_plots(Store::open(path).unwrap())
}

fn glyph_account(store: &mut Store, n: u32) -> AccountId {
    store
        .accounts()
        .find_by_glyph_id(&format!("test-glyph-{n:04}"))
        .unwrap()
        .unwrap()
        .id
}

#[test]
fn edits_cornerstones_and_classes_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("troved.db");
    let world_edits = [
        (BlockPos::new(40, SURFACE + 1, 0), RED),
        (BlockPos::new(-40, SURFACE, 7), Block::Air),
        (BlockPos::new(200, SURFACE + 5, -200), GLASS),
    ];
    let saved_build = [
        (BlockPos::new(61, SURFACE + 1, 61), RED),
        (BlockPos::new(62, SURFACE, 61), Block::Air),
    ];
    let unsaved_build = (BlockPos::new(63, SURFACE + 1, 63), GLASS);
    let hub;
    {
        let mut t = plotted(&path);
        hub = t.hub;
        let (alice, bob) = (t.account("Alice"), t.account("Bob"));
        t.join(1, alice);
        t.join(2, bob);
        for (pos, block) in world_edits {
            t.edit(2, pos, block).unwrap();
        }
        t.registry
            .switch_class(&mut t.store, SessionId(1), ClassId(12))
            .unwrap();
        t.place(1, EAST).unwrap();
        for (pos, block) in saved_build {
            t.edit(1, pos, block).unwrap();
        }
        assert_eq!(
            t.registry
                .save_cornerstone(&mut t.store, SessionId(1))
                .unwrap(),
            1
        );
        // Built after the explicit save: saved on leave, over the claim's revision.
        t.edit(1, unsaved_build.0, unsaved_build.1).unwrap();
        let departure = t.registry.leave(&mut t.store, SessionId(1)).unwrap();
        assert_eq!(departure.saved.unwrap().cornerstone_revision, Some(1));
        // Bob stays until shutdown.
        let report = t.registry.flush_all(&mut t.store).unwrap();
        assert_eq!(
            report.chunks_written, 0,
            "the leave already wrote the edits"
        );
    }

    // Restart: a new store connection and a new registry over the same file.
    let mut t = plotted(&path);
    assert_eq!(t.hub, hub, "the hub is reused, not created again");
    assert_eq!(t.store.worlds().list().unwrap().len(), 1);
    assert_eq!(t.hub().protected_areas().len(), 1);
    for (pos, block) in world_edits {
        assert_eq!(t.hub().block_at(pos), block, "{pos}");
    }
    assert_eq!(t.hub().edit_count(), world_edits.len());
    assert_eq!(t.hub().unsaved_cells(), 0);
    // Nothing of the cornerstone is in the world until its owner places it.
    for (pos, _) in saved_build {
        assert_eq!(t.hub().block_at(pos), t.hub().generated_block_at(pos));
    }

    let alice = glyph_account(&mut t.store, 1);
    let joined = t
        .registry
        .join_hub(&mut t.store, SessionId(5), PlayerSeed::new(alice))
        .unwrap();
    assert!(matches!(
        &to(&joined, 5)[0],
        WorldEvent::Joined {
            class: ClassId(12),
            ..
        }
    ));
    let _ = joined_entity(&joined, 5);
    let placed = t.place(5, WEST).unwrap();
    assert_eq!(
        (placed.revision, placed.restored, placed.dropped),
        (Some(1), 3, 0)
    );
    let shift = |pos: BlockPos| {
        let (a, b) = (EAST, WEST);
        BlockPos::new(pos.x - a[0] + b[0], pos.y, pos.z - a[1] + b[1])
    };
    for (pos, block) in saved_build.into_iter().chain([unsaved_build]) {
        assert_eq!(t.hub().block_at(shift(pos)), block, "{pos}");
    }
}

#[test]
fn the_timer_saves_a_standing_cornerstone_and_each_claim_makes_one_revision() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("troved.db");
    let cell = |origin: [i32; 2]| BlockPos::new(origin[0] + 5, SURFACE + 1, origin[1] + 5);
    let saved = |t: &mut Harness, at| {
        let report = t.registry.flush_due(&mut t.store, at).unwrap();
        report.cornerstones_saved
    };
    {
        let mut t = plotted(&path);
        let alice = t.account("Alice");
        t.join(1, alice);
        for (claims, origin) in [EAST, WEST, EAST].into_iter().enumerate() {
            t.place(1, origin).unwrap();
            for block in [RED, GLASS] {
                t.edit(1, cell(origin), block).unwrap();
                let now = Instant::now();
                assert_eq!(saved(&mut t, now), 0);
                assert_eq!(saved(&mut t, now + FlushPolicy::default().delay), 1);
            }
            let revisions = t.store.cornerstones().revisions(alice).unwrap();
            assert_eq!(revisions.len(), claims + 1);
        }
        // Then the server stops with no leave and no flush, as in a crash.
    }
    let mut t = plotted(&path);
    let alice = glyph_account(&mut t.store, 1);
    t.join(1, alice);
    assert_eq!(t.place(1, WEST).unwrap().revision, Some(3));
    assert_eq!(t.hub().block_at(cell(WEST)), GLASS);

    // With slot 1 selected, a claim places that slot's build, none yet, and saves into it.
    t.registry
        .remove_cornerstone(&mut t.store, SessionId(1))
        .unwrap();
    let extra = Some(json!({ "cornerstone": { "slot": 1 } }));
    let meta = ProfileMeta {
        active_class_id: None,
        extra,
    };
    t.store
        .profile()
        .upsert_profile_meta_local(alice, &meta)
        .unwrap();
    assert_eq!(t.place(1, EAST).unwrap().restored, 0);
    t.edit(1, cell(EAST), RED).unwrap();
    let departure = t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    assert_eq!(departure.saved.unwrap().cornerstone_revision, Some(4));
    let latest = |t: &mut Harness, slot| t.store.cornerstones().latest(alice, slot).unwrap();
    assert_eq!(latest(&mut t, 0).unwrap().revision, 3);
    assert_eq!(latest(&mut t, 1).unwrap().revision, 4);
}

#[test]
fn flush_all_saves_placed_cornerstones_and_unsaved_edits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("troved.db");
    let inside = BlockPos::new(EAST[0] + 1, SURFACE + 3, EAST[1] + 1);
    let outside = BlockPos::new(120, SURFACE + 1, 120);
    {
        let mut t = plotted(&path);
        let alice = t.account("Alice");
        t.join(1, alice);
        t.edit(1, outside, RED).unwrap();
        t.place(1, EAST).unwrap();
        t.edit(1, inside, GLASS).unwrap();
        assert_eq!(t.hub().unsaved_cells(), 1);
        // Shutdown with Alice still in the world.
        let report = t.registry.flush_all(&mut t.store).unwrap();
        assert_eq!((report.chunks_written, report.cornerstones_saved), (1, 1));
        assert_eq!(t.hub().unsaved_cells(), 0);
        assert!(!t.hub().cornerstone(alice).unwrap().unsaved);
        // Nothing left: a second flush writes nothing.
        assert_eq!(
            t.registry.flush_all(&mut t.store).unwrap(),
            trove_world::FlushReport::default()
        );
    }
    let mut t = plotted(&path);
    assert_eq!(t.hub().block_at(outside), RED);
    let alice = glyph_account(&mut t.store, 1);
    t.join(1, alice);
    let placed = t.place(1, EAST).unwrap();
    assert_eq!(placed.revision, Some(1));
    assert_eq!(t.hub().block_at(inside), GLASS);
}

#[test]
fn edits_stored_with_another_cell_size_are_read_and_rewritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("troved.db");
    let hub: WorldId;
    {
        let t = open(&path);
        hub = t.hub;
    }
    // A row written with 16-block cells: cell (-3, 2, 4) covers x -48..-33, y 32..47, z 64..79.
    let content = content();
    let mut store = Store::open(&path).unwrap();
    let mut voxels_16 = BTreeMap::new();
    voxels_16.insert(0, RED); // (-48, 32, 64)
    voxels_16.insert(1 + 2 * 16 + 3 * 256, Block::Air); // (-47, 35, 66)
    let blob = voxels::encode([16, 16, 16], &voxels_16, &content.blocks).unwrap();
    store.chunk_edits().upsert(hub, -3, 2, 4, &blob).unwrap();
    drop(store);

    let mut t = open(&path);
    assert_eq!(t.hub().block_at(BlockPos::new(-48, 32, 64)), RED);
    assert_eq!(t.hub().block_at(BlockPos::new(-47, 35, 66)), Block::Air);
    assert_eq!(t.hub().edit_count(), 2);
    assert_eq!(t.hub().unsaved_cells(), 1, "regridded edits are rewritten");
    t.registry.flush_all(&mut t.store).unwrap();
    let cells: Vec<[i32; 3]> = t
        .store
        .chunk_edits()
        .load_all(hub)
        .unwrap()
        .iter()
        .map(|row| [row.cx, row.cy, row.cz])
        .collect();
    assert_eq!(
        cells,
        [[-3, 2, 4], [-2, 1, 2]],
        "old row stays, new 32-block row added"
    );
    drop(t);

    // Reloaded (old row first, then the newer one): same blocks.
    let t = open(&path);
    assert_eq!(t.hub().block_at(BlockPos::new(-48, 32, 64)), RED);
    assert_eq!(t.hub().block_at(BlockPos::new(-47, 35, 66)), Block::Air);
}

#[test]
fn blocks_missing_from_the_palette_fall_back_to_the_terrain() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("troved.db");
    let pos = BlockPos::new(50, SURFACE, 50);
    {
        let mut t = open(&path);
        let alice = t.account("Alice");
        t.join(1, alice);
        // The sign entry, to be gone from the palette below.
        t.edit(1, pos, Block::Palette(BlockId(6))).unwrap();
        t.edit(1, BlockPos::new(51, SURFACE, 50), RED).unwrap();
        t.registry.flush_all(&mut t.store).unwrap();
    }
    // A content patch drops the sign and reorders the rest.
    let mut paths = crate::common::PALETTE_PATHS.to_vec();
    paths.retain(|path| !path.contains("sign"));
    paths.reverse();
    let palette = trove_content::tables::BlockPalette {
        entries: crate::common::palette()
            .entries
            .into_iter()
            .filter(|entry| !entry.path.contains("sign"))
            .rev()
            .enumerate()
            .map(|(index, mut entry)| {
                entry.index = index as u32;
                entry
            })
            .collect(),
    };
    let patched = std::sync::Arc::new(trove_world::WorldContent::new(
        trove_world::BlockCatalog::from_palette(&palette).unwrap(),
        crate::common::content().classes.clone(),
    ));
    let flat = crate::common::flat_worlds(&patched.blocks);
    let t = Harness::with_factory(Store::open(&path).unwrap(), patched.clone(), Box::new(flat));
    // red_01 moved from index 1 to the second-to-last position and is still found by path.
    let red_now = patched.blocks.ids_of_path("placeable/block/color/red_01")[0];
    assert_eq!(red_now, BlockId(paths.len() as u32 - 2));
    assert_eq!(
        t.hub().block_at(BlockPos::new(51, SURFACE, 50)),
        Block::Palette(red_now)
    );
    // The sign is gone: the generated ground shows (the patched palette's ground block).
    assert_eq!(t.hub().block_at(pos), t.hub().generated_block_at(pos));
    assert_ne!(
        t.hub().block_at(pos),
        STONE,
        "ids moved; the ground is the new textured id"
    );
}

#[test]
fn unreadable_edit_rows_stop_the_world_from_loading() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("troved.db");
    let hub = open(&path).hub;
    let mut store = Store::open(&path).unwrap();
    store
        .chunk_edits()
        .upsert(hub, 1, 1, 1, b"garbage")
        .unwrap();
    let content = content();
    let mut registry = trove_world::Registry::new(
        content.clone(),
        Box::new(crate::common::flat_worlds(&content.blocks)),
        crate::common::options(),
        crate::common::ids(),
    );
    match registry.ensure_hub(&mut store) {
        Err(WorldError::CorruptChunkEdits { world, cell, .. }) => {
            assert_eq!((world, cell), (hub, [1, 1, 1]));
        }
        other => panic!("expected CorruptChunkEdits, got {other:?}"),
    }
    assert!(registry.instance(hub).is_none());

    // Cell coordinates that put edits outside the i32 range are refused too.
    store
        .chunk_edits()
        .upsert(
            hub,
            1,
            1,
            1,
            &voxels::encode([32; 3], &BTreeMap::new(), &content.blocks).unwrap(),
        )
        .unwrap();
    let blob = voxels::encode([32; 3], &BTreeMap::from([(0, RED)]), &content.blocks).unwrap();
    store
        .chunk_edits()
        .upsert(hub, i32::MAX, 0, 0, &blob)
        .unwrap();
    assert!(matches!(
        registry.ensure_hub(&mut store),
        Err(WorldError::EditCellOutOfRange {
            cell: [i32::MAX, 0, 0],
            ..
        })
    ));
}
