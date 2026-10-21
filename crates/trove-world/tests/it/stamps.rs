//! Admin blueprint stamps (docs/showcase.md W6): every block through the guard, one audit row,
//! the changed blocks for every player, taking a stamp back, and persistence like any edit.

use trove_store::{Aabb, Store, WorldId};
use trove_world::{
    Block, BlockChange, BlockPos, CornerstoneGeometry, MAX_STAMP_CELLS, SessionId, StampedCell,
    WorldError, WorldEvent,
};

use crate::common::{BLUE, GLASS, Harness, RED, SURFACE, UNKNOWN, recipients, server, to};

/// Above the flat ground, away from the hub's protected centre.
fn spot(x: i32, z: i32) -> BlockPos {
    BlockPos::new(x, SURFACE + 1, z)
}

fn cell(pos: BlockPos, block: Block) -> BlockChange {
    BlockChange { pos, block }
}

/// The blocks changed in the events addressed to `session`.
fn changes(events: &[trove_world::Outgoing], session: u64) -> Vec<BlockChange> {
    to(events, session)
        .into_iter()
        .flat_map(|event| match event {
            WorldEvent::BlocksChanged(changes) => changes,
            other => panic!("unexpected event {other:?}"),
        })
        .collect()
}

#[test]
fn every_block_of_a_stamp_goes_through_the_guard_and_one_row_audits_it() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    // Bob's cornerstone, and an edit of Alice's the stamp will cover.
    let anchor = BlockPos::new(60, SURFACE, 60);
    t.registry
        .place_cornerstone(&mut t.store, SessionId(2), anchor)
        .unwrap();
    let corner = CornerstoneGeometry::default().volume_at(anchor).unwrap();
    let in_cornerstone = BlockPos::new(corner.min()[0], SURFACE + 1, corner.min()[2]);
    let edited = spot(100, 100);
    t.edit(1, edited, RED).unwrap();
    let fresh = spot(101, 100);
    let ground = BlockPos::new(102, SURFACE, 100);
    let ground_block = t.hub().generated_block_at(ground);
    assert!(!ground_block.is_air());

    let cells = [
        cell(spot(0, 0), BLUE),                // the protected centre
        cell(BlockPos::new(300, 90, 0), BLUE), // outside the hub's bounds
        cell(in_cornerstone, BLUE),            // another player's cornerstone
        cell(spot(103, 100), UNKNOWN),         // not in the catalog
        cell(edited, GLASS),                   // over Alice's edit
        cell(fresh, RED),                      // named twice: the last wins
        cell(fresh, BLUE),
        cell(ground, ground_block), // already there
    ];
    let note = "e_test at 100, 85, 100 rotation 0; asked in chat by account:1";
    let outcome = t
        .registry
        .admin_stamp(&mut t.store, server(), t.hub, &cells, Some(note))
        .unwrap();
    assert_eq!(
        (outcome.changed, outcome.unchanged, outcome.refused),
        (2, 1, 4)
    );
    assert_eq!(
        outcome.previous,
        [
            StampedCell {
                pos: edited,
                placed: GLASS,
                before: Some(RED)
            },
            StampedCell {
                pos: fresh,
                placed: BLUE,
                before: None
            },
        ]
    );
    // Every player sees the changes, the one who asked included, in position order.
    assert_eq!(recipients(&outcome.events), [1, 2].into());
    for session in [1, 2] {
        assert_eq!(
            changes(&outcome.events, session),
            [cell(edited, GLASS), cell(fresh, BLUE)]
        );
    }
    assert_eq!(t.hub().block_at(edited), GLASS);
    assert_eq!(t.hub().block_at(fresh), BLUE);
    assert!(t.hub().block_at(spot(0, 0)).is_air());
    assert!(t.hub().block_at(in_cornerstone).is_air());

    // One row, as the server, with the note and the counts.
    let rows = t.store.audit().tail(10, Some("world.stamp")).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].actor, server());
    assert_eq!(
        rows[0].target.as_deref(),
        Some(format!("world:{}", t.hub.0).as_str())
    );
    assert_eq!(
        rows[0].note.as_deref(),
        Some(format!("{note}; 2 changed, 1 unchanged, 4 refused").as_str())
    );

    // Too many blocks, or a world that is not loaded: refused before anything changes.
    let many = vec![cell(spot(110, 110), RED); MAX_STAMP_CELLS + 1];
    assert!(matches!(
        t.registry
            .admin_stamp(&mut t.store, server(), t.hub, &many, None),
        Err(WorldError::StampTooLarge { cells, max }) if cells == MAX_STAMP_CELLS + 1 && max == MAX_STAMP_CELLS
    ));
    assert!(matches!(
        t.registry
            .admin_stamp(&mut t.store, server(), WorldId(999), &cells, None),
        Err(WorldError::UnknownWorld(WorldId(999)))
    ));
    assert!(t.hub().block_at(spot(110, 110)).is_air());
    assert_eq!(
        t.store.audit().tail(10, Some("world.stamp")).unwrap().len(),
        1
    );
}

#[test]
fn taking_a_stamp_back_restores_what_was_there_and_keeps_later_edits() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    let (edited, fresh, later) = (spot(100, 100), spot(101, 100), spot(102, 100));
    t.edit(1, edited, RED).unwrap();
    let stamp = t
        .registry
        .admin_stamp(
            &mut t.store,
            server(),
            t.hub,
            &[cell(edited, GLASS), cell(fresh, BLUE), cell(later, BLUE)],
            None,
        )
        .unwrap();
    assert_eq!(stamp.changed, 3);
    // Alice changes one stamped block afterwards: hers stays.
    t.edit(1, later, RED).unwrap();

    let outcome = t
        .registry
        .admin_unstamp(
            &mut t.store,
            server(),
            t.hub,
            &stamp.previous,
            Some("asked in chat by account:1"),
        )
        .unwrap();
    assert_eq!((outcome.restored, outcome.kept, outcome.refused), (2, 1, 0));
    assert_eq!(t.hub().block_at(edited), RED);
    assert!(t.hub().block_at(fresh).is_air());
    assert!(
        t.hub().is_generated(fresh),
        "the edit is gone, not air written"
    );
    assert_eq!(t.hub().block_at(later), RED);
    assert_eq!(
        changes(&outcome.events, 1),
        [cell(edited, RED), cell(fresh, Block::Air)]
    );
    let rows = t.store.audit().tail(10, Some("world.unstamp")).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].note.as_deref(),
        Some("asked in chat by account:1; 2 restored, 1 kept, 0 refused")
    );

    // Taking it back twice changes nothing more.
    let again = t
        .registry
        .admin_unstamp(&mut t.store, server(), t.hub, &stamp.previous, None)
        .unwrap();
    assert_eq!((again.restored, again.kept), (0, 3));
    assert!(again.events.is_empty());
}

#[test]
fn an_area_protected_since_the_stamp_keeps_the_earlier_block_out() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    let (edited, fresh) = (spot(100, 100), spot(101, 100));
    t.edit(1, edited, RED).unwrap();
    let stamp = t
        .registry
        .admin_stamp(
            &mut t.store,
            server(),
            t.hub,
            &[cell(edited, GLASS), cell(fresh, BLUE)],
            None,
        )
        .unwrap();
    let bounds = Aabb::new([90, 0, 90], [110, 255, 110]).unwrap();
    t.registry
        .admin_protect(&mut t.store, crate::common::admin(), t.hub, bounds, None)
        .unwrap();
    // Putting Alice's block back would place one in the area; going back to the terrain does not.
    let outcome = t
        .registry
        .admin_unstamp(&mut t.store, server(), t.hub, &stamp.previous, None)
        .unwrap();
    assert_eq!((outcome.restored, outcome.refused), (1, 1));
    assert_eq!(t.hub().block_at(edited), GLASS);
    assert!(t.hub().is_generated(fresh));
}

#[test]
fn a_stamp_and_its_take_back_survive_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("world.db");
    let (edited, fresh) = (spot(100, 100), spot(101, 100));
    let previous = {
        let mut t = Harness::with_store(Store::open(&path).unwrap());
        let alice = t.account("Alice");
        t.join(1, alice);
        t.edit(1, edited, RED).unwrap();
        let stamp = t
            .registry
            .admin_stamp(
                &mut t.store,
                server(),
                t.hub,
                &[cell(edited, GLASS), cell(fresh, BLUE)],
                None,
            )
            .unwrap();
        t.registry.flush_all(&mut t.store).unwrap();
        stamp.previous
    };
    {
        let mut t = Harness::with_store(Store::open(&path).unwrap());
        assert_eq!(t.hub().block_at(edited), GLASS);
        assert_eq!(t.hub().block_at(fresh), BLUE);
        let outcome = t
            .registry
            .admin_unstamp(&mut t.store, server(), t.hub, &previous, None)
            .unwrap();
        assert_eq!(outcome.restored, 2);
        t.registry.flush_all(&mut t.store).unwrap();
    }
    let t = Harness::with_store(Store::open(&path).unwrap());
    assert_eq!(t.hub().block_at(edited), RED);
    assert!(
        t.hub().is_generated(fresh),
        "the removed edit stays removed"
    );
}
