//! MVP 2 and 5: edits outside the protected centre replicate; edits inside are refused; edits are
//! written in batches.

use std::time::{Duration, Instant};

use trove_world::{
    Block, BlockChange, BlockPos, ChunkGeometry, ChunkPos, EditRejection, EditTarget, Outgoing,
    RejectReason, SessionId, WorldError, WorldEvent, provisional,
};

use crate::common::{BLUE, GLASS, Harness, RED, STONE, SURFACE, UNKNOWN};

fn rejection(result: Result<trove_world::EditApplied, WorldError>) -> EditRejection {
    match result {
        Err(WorldError::EditRejected(rejection)) => rejection,
        other => panic!("expected a rejection, got {other:?}"),
    }
}

#[test]
fn edits_outside_the_protected_centre_replicate_and_inside_are_refused() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    let centre = t.hub().protected_areas()[0].clone();
    assert_eq!(centre.label.as_deref(), Some(provisional::HUB_CENTRE_LABEL));

    // Outside: placed, replicated to Bob, visible in the instance.
    let outside = BlockPos::new(40, SURFACE + 1, 0);
    let applied = t.edit(1, outside, RED).unwrap();
    assert_eq!(applied.target, EditTarget::World);
    assert_eq!(
        applied.change,
        Some(BlockChange {
            pos: outside,
            block: RED
        })
    );
    assert_eq!(
        applied.events,
        [Outgoing::new(
            SessionId(2),
            WorldEvent::BlocksChanged(vec![BlockChange {
                pos: outside,
                block: RED
            }])
        )]
    );
    assert_eq!(t.hub().block_at(outside), RED);

    // Bob digs a ground block outside: Alice sees air there.
    let ground = BlockPos::new(-40, SURFACE, 7);
    assert_eq!(t.hub().block_at(ground), STONE);
    let dug = t.edit(2, ground, Block::Air).unwrap();
    assert_eq!(
        dug.events,
        [Outgoing::new(
            SessionId(1),
            WorldEvent::BlocksChanged(vec![BlockChange {
                pos: ground,
                block: Block::Air
            }])
        )]
    );

    // Inside the centre, at its middle and on every face: refused, nothing replicated, nothing
    // changed, and the rejection names the area and the real block.
    let [x0, y0, z0] = centre.bounds.min();
    let [x1, y1, z1] = centre.bounds.max();
    for pos in [
        BlockPos::new(0, SURFACE, 0),
        BlockPos::new(0, SURFACE + 1, 0),
        BlockPos::new(x0, y0, z0),
        BlockPos::new(x1, y1, z1),
        BlockPos::new(x0, SURFACE, z1),
        BlockPos::new(x1, SURFACE + 1, 0),
        BlockPos::new(0, y1, z0),
    ] {
        let before = t.hub().block_at(pos);
        for block in [RED, Block::Air] {
            let refused = rejection(t.edit(1, pos, block));
            assert_eq!(refused.pos, pos);
            assert_eq!(refused.reason, RejectReason::Protected(centre.id));
            assert_eq!(refused.current, before);
        }
        assert_eq!(t.hub().block_at(pos), before, "{pos}");
    }
    // One block past each face is editable again.
    for pos in [
        BlockPos::new(x0 - 1, SURFACE + 1, 0),
        BlockPos::new(x1 + 1, SURFACE + 1, 0),
        BlockPos::new(0, SURFACE + 1, z0 - 1),
        BlockPos::new(0, SURFACE + 1, z1 + 1),
    ] {
        assert!(t.edit(1, pos, GLASS).is_ok(), "{pos}");
    }
    // The plaza is generated inside the centre and stays.
    assert_eq!(t.hub().block_at(BlockPos::new(0, SURFACE, 0)), BLUE);
}

#[test]
fn edits_are_refused_outside_the_bounds_and_for_unknown_blocks() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    let (min, max) = provisional::HUB_BOUNDS;
    for pos in [
        BlockPos::new(max[0] + 1, SURFACE + 1, 40),
        BlockPos::new(min[0] - 1, SURFACE + 1, 40),
        BlockPos::new(40, min[1] - 1, 40),
        BlockPos::new(40, max[1] + 1, 40),
        BlockPos::new(i32::MAX, i32::MAX, i32::MAX),
        BlockPos::new(i32::MIN, i32::MIN, i32::MIN),
    ] {
        let refused = rejection(t.edit(1, pos, RED));
        assert_eq!(refused.reason, RejectReason::OutOfBounds);
        assert_eq!(refused.current, Block::Air);
    }
    let pos = BlockPos::new(40, SURFACE + 1, 40);
    let refused = rejection(t.edit(1, pos, UNKNOWN));
    assert_eq!(
        refused.reason,
        RejectReason::UnknownBlock(UNKNOWN.id().unwrap())
    );
    assert_eq!(t.hub().block_at(pos), Block::Air);
    assert_eq!(t.hub().edit_count(), 0);
    // The corners of the bounds are editable.
    assert!(t.edit(1, BlockPos::from(max), RED).is_ok());
    assert!(
        t.edit(1, BlockPos::new(min[0], min[1], max[2]), RED)
            .is_ok()
    );
    // Unknown session.
    assert!(matches!(
        t.edit(7, pos, RED),
        Err(WorldError::UnknownSession(SessionId(7)))
    ));
}

#[test]
fn an_edit_that_changes_nothing_replicates_nothing() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    let ground = BlockPos::new(50, SURFACE, 50);
    let same = t.edit(1, ground, STONE).unwrap();
    assert_eq!(same.change, None);
    assert!(same.events.is_empty());
    assert_eq!(t.hub().edit_count(), 0);
    assert_eq!(t.hub().unsaved_cells(), 0);
}

#[test]
fn edits_are_written_in_batches() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    let policy = t.hub().config().flush;
    assert_eq!(policy.delay, provisional::FLUSH_DELAY);

    // Two edits in one 32-block cell, one in another.
    for pos in [
        BlockPos::new(40, SURFACE + 1, 40),
        BlockPos::new(41, SURFACE + 1, 40),
        BlockPos::new(100, SURFACE + 1, 40),
    ] {
        t.edit(1, pos, RED).unwrap();
    }
    assert_eq!(t.hub().unsaved_cells(), 2);
    let start = Instant::now();
    // The first tick only notes the time; nothing is written before the delay.
    assert_eq!(
        t.registry
            .flush_due(&mut t.store, start)
            .unwrap()
            .chunks_written,
        0
    );
    let early = start + policy.delay - Duration::from_millis(1);
    assert_eq!(
        t.registry
            .flush_due(&mut t.store, early)
            .unwrap()
            .chunks_written,
        0
    );
    assert!(t.store.chunk_edits().load_all(t.hub).unwrap().is_empty());
    // At the delay both cells are written once.
    let report = t
        .registry
        .flush_due(&mut t.store, start + policy.delay)
        .unwrap();
    assert_eq!(report.chunks_written, 2);
    assert_eq!(t.hub().unsaved_cells(), 0);
    let rows = t.store.chunk_edits().load_all(t.hub).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| row.rev == 1));
    // Nothing left to write.
    let later = start + policy.delay * 3;
    assert_eq!(
        t.registry
            .flush_due(&mut t.store, later)
            .unwrap()
            .chunks_written,
        0
    );

    // Another edit in the first cell rewrites that cell only, after its own delay.
    t.edit(1, BlockPos::new(42, SURFACE + 1, 40), GLASS)
        .unwrap();
    assert_eq!(
        t.registry
            .flush_due(&mut t.store, later)
            .unwrap()
            .chunks_written,
        0
    );
    assert_eq!(
        t.registry
            .flush_due(&mut t.store, later + policy.delay)
            .unwrap()
            .chunks_written,
        1
    );
    let revisions: Vec<i64> = t
        .store
        .chunk_edits()
        .load_all(t.hub)
        .unwrap()
        .iter()
        .map(|row| row.rev)
        .collect();
    assert_eq!(revisions, [2, 1]);
}

#[test]
fn many_unsaved_cells_are_written_at_the_next_tick() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    let threshold = t.hub().config().flush.max_dirty_cells;
    // One edit per cell along x, outside the centre.
    for cell in 0..threshold as i32 {
        let x = -250 + cell * 32 % 480;
        let z = 40 + (cell * 32 / 480) * 32;
        t.edit(1, BlockPos::new(x, SURFACE + 1, z), RED).unwrap();
    }
    assert_eq!(t.hub().unsaved_cells(), threshold);
    let report = t.registry.flush_due(&mut t.store, Instant::now()).unwrap();
    assert_eq!(report.chunks_written, threshold);
}

#[test]
fn leaving_writes_the_worlds_edits() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    t.edit(1, BlockPos::new(60, SURFACE + 1, -60), RED).unwrap();
    let departure = t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    assert_eq!(departure.saved.unwrap().chunks_written, 1);
    assert_eq!(t.store.chunk_edits().load_all(t.hub).unwrap().len(), 1);
    assert_eq!(t.hub().unsaved_cells(), 0);
}

#[test]
fn chunk_blocks_follow_the_configured_geometry() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    let edited = BlockPos::new(-17, SURFACE + 1, 33);
    t.edit(1, edited, GLASS).unwrap();
    let hub = t.hub();
    let geometry = hub.config().chunk;
    assert_eq!(geometry, ChunkGeometry::default());
    for chunk in [
        geometry.chunk_of(edited),
        geometry.chunk_of(BlockPos::new(0, SURFACE, 0)),
        ChunkPos::new(-1, 0, -1),
        ChunkPos::new(100, 100, 100),
        ChunkPos::new(i32::MAX, i32::MIN, 0),
    ] {
        let blocks = hub.chunk_blocks(chunk);
        assert_eq!(blocks.len(), geometry.volume() as usize);
        for (index, block) in blocks.iter().enumerate() {
            let expected = geometry
                .position(chunk, index as u32)
                .map_or(Block::Air, |pos| hub.block_at(pos));
            assert_eq!(*block, expected, "{chunk} #{index}");
        }
    }
    let (chunk, index) = geometry.locate(edited);
    assert_eq!(hub.chunk_blocks(chunk)[index as usize], GLASS);
}

#[test]
fn chunk_geometry_is_a_parameter() {
    use std::sync::Arc;
    use trove_world::{FlatWorlds, InstanceSetup, WorldSpec};

    let content = crate::common::content();
    let flat = FlatWorlds::new(&content.blocks).unwrap();
    let factory = move |spec: &WorldSpec<'_>| -> Result<InstanceSetup, WorldError> {
        let mut setup = trove_world::WorldFactory::setup(&flat, spec)?;
        setup.config.chunk = ChunkGeometry::new([10, 7, 3]).unwrap();
        Ok(setup)
    };
    let mut t = Harness::with_factory(
        trove_store::Store::open_in_memory().unwrap(),
        Arc::clone(&content),
        Box::new(factory),
    );
    let alice = t.account("Alice");
    t.join(1, alice);
    let pos = BlockPos::new(-41, SURFACE + 1, 77);
    t.edit(1, pos, RED).unwrap();
    let hub = t.hub();
    let geometry = hub.config().chunk;
    assert_eq!(geometry.size(), [10, 7, 3]);
    let (chunk, index) = geometry.locate(pos);
    let blocks = hub.chunk_blocks(chunk);
    assert_eq!(blocks.len(), 210);
    assert_eq!(blocks[index as usize], RED);
    // The persisted cells do not depend on the chunk geometry.
    t.registry.flush_all(&mut t.store).unwrap();
    let rows = t.store.chunk_edits().load_all(t.hub).unwrap();
    assert_eq!(
        rows.iter()
            .map(|row| [row.cx, row.cy, row.cz])
            .collect::<Vec<_>>(),
        [[-2, 1, 2]]
    );
}
