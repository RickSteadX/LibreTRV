//! MVP 3: cornerstone placement, editing and saving.

use trove_store::{Aabb, WorldKind};
use trove_world::{
    Block, BlockChange, BlockPos, CornerstoneGeometry, CornerstoneRejection, EditTarget,
    PlayerSeed, RejectReason, SessionId, WorldError, WorldEvent,
};

use crate::common::{GLASS, Harness, RED, STONE, SURFACE, admin, recipients, to};

/// Anchor of a cornerstone that fits in the hub away from its centre.
fn east() -> BlockPos {
    BlockPos::new(60, SURFACE, 60)
}

fn west() -> BlockPos {
    BlockPos::new(-100, SURFACE, -100)
}

fn volume_at(anchor: BlockPos) -> Aabb {
    CornerstoneGeometry::default().volume_at(anchor).unwrap()
}

/// The position at the same offset from the volume's minimum corner in another volume.
fn moved(pos: BlockPos, from: &Aabb, to: &Aabb) -> BlockPos {
    let (a, b) = (from.min(), to.min());
    BlockPos::new(
        pos.x - a[0] + b[0],
        pos.y - a[1] + b[1],
        pos.z - a[2] + b[2],
    )
}

fn rejection(result: Result<impl std::fmt::Debug, WorldError>) -> CornerstoneRejection {
    match result {
        Err(WorldError::Cornerstone(rejection)) => rejection,
        other => panic!("expected a cornerstone rejection, got {other:?}"),
    }
}

#[test]
fn place_edit_save_and_restore_somewhere_else() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);

    // A first cornerstone: nothing saved yet, so nothing changes in the world.
    let placed = t
        .registry
        .place_cornerstone(&mut t.store, SessionId(1), east())
        .unwrap();
    let volume = volume_at(east());
    assert_eq!(placed.volume, volume);
    assert_eq!(
        (placed.revision, placed.restored, placed.dropped),
        (None, 0, 0)
    );
    assert_eq!(recipients(&placed.events), [1, 2].into());
    assert_eq!(
        to(&placed.events, 2),
        [WorldEvent::CornerstonePlaced {
            owner: alice,
            volume
        }]
    );

    // Alice builds inside: the edits belong to the cornerstone and replicate to Bob.
    let tower = [
        (BlockPos::new(61, SURFACE + 1, 61), RED),
        (BlockPos::new(61, SURFACE + 2, 61), GLASS),
        (BlockPos::new(62, SURFACE, 61), Block::Air),
    ];
    for (pos, block) in tower {
        let applied = t.edit(1, pos, block).unwrap();
        assert_eq!(applied.target, EditTarget::Cornerstone(alice));
        assert_eq!(
            to(&applied.events, 2),
            [WorldEvent::BlocksChanged(vec![BlockChange { pos, block }])]
        );
    }
    assert_eq!(
        t.hub().edit_count(),
        0,
        "cornerstone edits are not world edits"
    );
    let view = t.hub().cornerstone(alice).unwrap();
    assert_eq!((view.blocks, view.unsaved), (3, true));

    // Explicit save.
    let revision = t
        .registry
        .save_cornerstone(&mut t.store, SessionId(1))
        .unwrap();
    assert_eq!(revision, 1);
    assert!(!t.hub().cornerstone(alice).unwrap().unsaved);

    // Picking it up shows the world beneath again.
    let removal = t
        .registry
        .remove_cornerstone(&mut t.store, SessionId(1))
        .unwrap();
    assert_eq!(removal.revision, None, "nothing changed since the save");
    let reverted = to(&removal.events, 2);
    assert_eq!(
        reverted[0],
        WorldEvent::CornerstoneRemoved {
            owner: alice,
            volume
        }
    );
    assert_eq!(
        reverted[1],
        WorldEvent::BlocksChanged(vec![
            BlockChange {
                pos: BlockPos::new(61, SURFACE + 1, 61),
                block: Block::Air
            },
            BlockChange {
                pos: BlockPos::new(61, SURFACE + 2, 61),
                block: Block::Air
            },
            BlockChange {
                pos: BlockPos::new(62, SURFACE, 61),
                block: STONE
            },
        ])
    );
    for (pos, _) in tower {
        assert_eq!(t.hub().block_at(pos), t.hub().generated_block_at(pos));
    }

    // Placed again elsewhere, the saved build comes back at the same offsets, for everyone.
    let again = t
        .registry
        .place_cornerstone(&mut t.store, SessionId(1), west())
        .unwrap();
    let new_volume = volume_at(west());
    assert_eq!((again.revision, again.restored), (Some(1), 3));
    for (pos, block) in tower {
        assert_eq!(t.hub().block_at(moved(pos, &volume, &new_volume)), block);
    }
    let shown: Vec<WorldEvent> = to(&again.events, 1);
    assert_eq!(
        shown[0],
        WorldEvent::CornerstonePlaced {
            owner: alice,
            volume: new_volume
        }
    );
    match &shown[1] {
        WorldEvent::BlocksChanged(changes) => assert_eq!(changes.len(), 3),
        other => panic!("expected the restored blocks, got {other:?}"),
    }
    assert_eq!(to(&again.events, 2), shown, "Bob sees the same");
}

#[test]
fn placement_avoids_protected_areas_bounds_and_other_cornerstones() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    let centre = t.hub().protected_areas()[0].id;
    let geometry = CornerstoneGeometry::default();
    let [ax, _, _] = geometry.anchor();
    let [sx, _, _] = geometry.size();

    // Right next to the centre's +x face: the volume touches it.
    let touching = BlockPos::new(16 + ax as i32, SURFACE, 0);
    assert_eq!(
        rejection(
            t.registry
                .place_cornerstone(&mut t.store, SessionId(1), touching)
        ),
        CornerstoneRejection::Protected(centre)
    );
    // One further: clear.
    let clear = BlockPos::new(17 + ax as i32, SURFACE, 0);
    t.registry
        .place_cornerstone(&mut t.store, SessionId(1), clear)
        .unwrap();
    assert_eq!(
        t.registry.instance(t.hub).unwrap().cornerstones().count(),
        1
    );

    // Bob overlapping Alice's volume by one block: refused; next to it: fine.
    let overlapping = BlockPos::new(clear.x + sx as i32 - 1, SURFACE, 0);
    assert_eq!(
        rejection(
            t.registry
                .place_cornerstone(&mut t.store, SessionId(2), overlapping)
        ),
        CornerstoneRejection::Overlaps(alice)
    );
    // Leaving the hub's bounds.
    let edge = BlockPos::new(255 - (sx - ax) as i32 + 2, SURFACE, -200);
    assert_eq!(
        rejection(
            t.registry
                .place_cornerstone(&mut t.store, SessionId(2), edge)
        ),
        CornerstoneRejection::OutOfBounds
    );
    // Anchors whose volume leaves the coordinate range are refused, not overflowed.
    for anchor in [
        BlockPos::new(i32::MAX, i32::MAX, i32::MAX),
        BlockPos::new(i32::MIN, i32::MIN, i32::MIN),
    ] {
        assert_eq!(
            rejection(
                t.registry
                    .place_cornerstone(&mut t.store, SessionId(2), anchor)
            ),
            CornerstoneRejection::OutOfBounds
        );
    }
    let beside = BlockPos::new(clear.x + sx as i32, SURFACE, 0);
    t.registry
        .place_cornerstone(&mut t.store, SessionId(2), beside)
        .unwrap();

    // Alice cannot place a second one.
    assert_eq!(
        rejection(t.registry.place_cornerstone(
            &mut t.store,
            SessionId(1),
            BlockPos::new(-100, SURFACE, -100)
        )),
        CornerstoneRejection::AlreadyPlaced(t.hub)
    );
}

#[test]
fn only_the_owner_edits_inside_a_cornerstone() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    t.registry
        .place_cornerstone(&mut t.store, SessionId(1), east())
        .unwrap();
    let inside = BlockPos::new(61, SURFACE + 1, 61);
    match t.edit(2, inside, RED) {
        Err(WorldError::EditRejected(rejection)) => {
            assert_eq!(rejection.reason, RejectReason::ForeignCornerstone(alice));
            assert_eq!(rejection.current, Block::Air);
        }
        other => panic!("expected a rejection, got {other:?}"),
    }
    assert_eq!(t.hub().block_at(inside), Block::Air);
    assert!(t.edit(1, inside, RED).is_ok());
}

#[test]
fn an_area_protected_after_placement_also_stops_the_owner() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    t.registry
        .place_cornerstone(&mut t.store, SessionId(1), east())
        .unwrap();
    let inside = BlockPos::new(61, SURFACE + 1, 61);
    let area = t
        .registry
        .admin_protect(
            &mut t.store,
            admin(),
            t.hub,
            Aabb::new([60, 0, 60], [62, 255, 62]).unwrap(),
            Some("monument"),
        )
        .unwrap();
    match t.edit(1, inside, RED) {
        Err(WorldError::EditRejected(rejection)) => {
            assert_eq!(rejection.reason, RejectReason::Protected(area));
        }
        other => panic!("expected a rejection, got {other:?}"),
    }
    // Outside the new area, still inside the cornerstone: allowed.
    assert!(t.edit(1, BlockPos::new(70, SURFACE + 1, 70), RED).is_ok());
}

#[test]
fn leaving_saves_and_removes_the_cornerstone() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    t.registry
        .place_cornerstone(&mut t.store, SessionId(1), east())
        .unwrap();
    let pos = BlockPos::new(61, SURFACE + 1, 61);
    t.edit(1, pos, RED).unwrap();

    let departure = t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    assert_eq!(departure.saved.unwrap().cornerstone_revision, Some(1));
    // Bob sees Alice go, her cornerstone go, and its block revert.
    let seen = to(&departure.events, 2);
    assert!(matches!(seen[0], WorldEvent::PlayerDespawned { .. }));
    assert_eq!(
        seen[1],
        WorldEvent::CornerstoneRemoved {
            owner: alice,
            volume: volume_at(east())
        }
    );
    assert_eq!(
        seen[2],
        WorldEvent::BlocksChanged(vec![BlockChange {
            pos,
            block: Block::Air
        }])
    );
    assert_eq!(t.hub().cornerstones().count(), 0);
    let latest = t.store.cornerstones().latest(alice).unwrap().unwrap();
    assert_eq!(latest.revision, 1);
    assert!(latest.fixtures.is_none());

    // A cornerstone that did not change since its last save is not saved again.
    t.join(1, alice);
    t.registry
        .place_cornerstone(&mut t.store, SessionId(1), east())
        .unwrap();
    let departure = t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    assert_eq!(departure.saved.unwrap().cornerstone_revision, None);
    assert_eq!(t.store.cornerstones().revisions(alice).unwrap().len(), 1);
}

#[test]
fn one_cornerstone_per_account_across_worlds() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    let adventure = t
        .registry
        .create_world(&mut t.store, "adventure-1", WorldKind::Adventure, Some(1))
        .unwrap()
        .id;
    t.join(1, alice);
    t.registry
        .place_cornerstone(&mut t.store, SessionId(1), east())
        .unwrap();
    // Moving to the adventure world picks it up, so it can be placed there.
    let decision = t
        .registry
        .request_world_change(
            &mut t.store,
            SessionId(1),
            &trove_world::WorldTarget::Id(adventure),
        )
        .unwrap();
    let outcome = t.registry.transfer(&mut t.store, &decision).unwrap();
    assert!(outcome.departure.saved.is_ok());
    assert_eq!(t.hub().cornerstones().count(), 0);
    let placed = t
        .registry
        .place_cornerstone(&mut t.store, SessionId(1), BlockPos::new(500, SURFACE, 500))
        .unwrap();
    assert_eq!(placed.world, adventure);
    assert_eq!(
        rejection(t.registry.place_cornerstone(
            &mut t.store,
            SessionId(1),
            BlockPos::new(-500, SURFACE, -500)
        )),
        CornerstoneRejection::AlreadyPlaced(adventure)
    );
    // Picked up, it can be neither saved nor removed again.
    t.registry
        .remove_cornerstone(&mut t.store, SessionId(1))
        .unwrap();
    assert_eq!(
        rejection(t.registry.save_cornerstone(&mut t.store, SessionId(1))),
        CornerstoneRejection::NotPlaced
    );
    assert_eq!(
        rejection(t.registry.remove_cornerstone(&mut t.store, SessionId(1))),
        CornerstoneRejection::NotPlaced
    );
    assert!(matches!(
        t.registry.save_cornerstone(&mut t.store, SessionId(9)),
        Err(WorldError::UnknownSession(SessionId(9)))
    ));
}

#[test]
fn the_store_keeps_the_newest_twenty_revisions() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    t.registry
        .place_cornerstone(&mut t.store, SessionId(1), east())
        .unwrap();
    for n in 0..25 {
        let block = if n % 2 == 0 { RED } else { GLASS };
        t.edit(1, BlockPos::new(61, SURFACE + 1, 61), block)
            .unwrap();
        assert_eq!(
            t.registry
                .save_cornerstone(&mut t.store, SessionId(1))
                .unwrap(),
            n + 1
        );
    }
    let revisions: Vec<u32> = t
        .store
        .cornerstones()
        .revisions(alice)
        .unwrap()
        .iter()
        .map(|revision| revision.revision)
        .collect();
    assert_eq!(revisions, (6..=25).collect::<Vec<_>>());
    assert_eq!(t.hub().cornerstone(alice).unwrap().revision, Some(25));
}

#[test]
fn an_unreadable_save_refuses_placement() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    t.store
        .cornerstones()
        .save(alice, b"not a voxel blob", None)
        .unwrap();
    match t
        .registry
        .place_cornerstone(&mut t.store, SessionId(1), east())
    {
        Err(WorldError::CorruptCornerstone {
            account, revision, ..
        }) => {
            assert_eq!((account, revision), (alice, 1));
        }
        other => panic!("expected CorruptCornerstone, got {other:?}"),
    }
    assert_eq!(t.hub().cornerstones().count(), 0);
}

#[test]
fn worlds_without_cornerstones_refuse_them() {
    use std::sync::Arc;
    use trove_world::{FlatWorlds, InstanceSetup, WorldSpec};

    let content = crate::common::content();
    let flat = FlatWorlds::new(&content.blocks).unwrap();
    let factory = move |spec: &WorldSpec<'_>| -> Result<InstanceSetup, WorldError> {
        let mut setup = trove_world::WorldFactory::setup(&flat, spec)?;
        setup.config.cornerstones = None;
        Ok(setup)
    };
    let mut t = crate::common::Harness::with_factory(
        trove_store::Store::open_in_memory().unwrap(),
        Arc::clone(&content),
        Box::new(factory),
    );
    let alice = t.account("Alice");
    t.registry
        .join_hub(&mut t.store, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    assert_eq!(
        rejection(
            t.registry
                .place_cornerstone(&mut t.store, SessionId(1), east())
        ),
        CornerstoneRejection::NotAllowed(t.hub)
    );
}

/// A database that knows neither the accounts nor the worlds, so every write fails.
fn broken_store() -> trove_store::Store {
    trove_store::Store::open_in_memory().unwrap()
}

#[test]
fn a_failed_save_on_leave_is_kept_and_used_by_the_next_placement() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    t.registry
        .place_cornerstone(&mut t.store, SessionId(1), east())
        .unwrap();
    let inside = BlockPos::new(61, SURFACE + 1, 61);
    t.edit(1, inside, RED).unwrap();
    let outside = BlockPos::new(-40, SURFACE + 1, 40);
    t.edit(1, outside, GLASS).unwrap();

    let departure = t.registry.leave(&mut broken_store(), SessionId(1)).unwrap();
    assert!(matches!(departure.saved, Err(WorldError::Store(_))));
    assert_eq!(
        t.hub().cornerstones().count(),
        0,
        "the cornerstone left with its owner"
    );
    assert_eq!(t.hub().unsaved_cells(), 1, "the world edit stays pending");
    assert!(t.store.cornerstones().latest(alice).unwrap().is_none());

    // Placed again before any retry: the content still in memory comes back, unsaved.
    t.join(1, alice);
    let placed = t
        .registry
        .place_cornerstone(&mut t.store, SessionId(1), west())
        .unwrap();
    assert_eq!((placed.revision, placed.restored), (None, 1));
    assert!(t.hub().cornerstone(alice).unwrap().unsaved);
    let there = moved(inside, &volume_at(east()), &volume_at(west()));
    assert_eq!(t.hub().block_at(there), RED);

    let saved = t
        .registry
        .leave(&mut t.store, SessionId(1))
        .unwrap()
        .saved
        .unwrap();
    assert_eq!(saved.cornerstone_revision, Some(1));
    assert_eq!(
        saved.chunks_written, 1,
        "the left-over world edit is written too"
    );
    assert_eq!(t.hub().block_at(outside), GLASS);
}

#[test]
fn a_failed_save_on_leave_is_retried_by_the_next_flush() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    t.registry
        .place_cornerstone(&mut t.store, SessionId(1), east())
        .unwrap();
    t.edit(1, BlockPos::new(61, SURFACE + 1, 61), RED).unwrap();
    let departure = t.registry.leave(&mut broken_store(), SessionId(1)).unwrap();
    assert!(departure.saved.is_err());

    // Still failing: reported, kept.
    assert!(
        t.registry
            .flush_due(&mut broken_store(), std::time::Instant::now())
            .is_err()
    );
    let report = t
        .registry
        .flush_due(&mut t.store, std::time::Instant::now())
        .unwrap();
    assert_eq!(report.cornerstones_saved, 1);
    assert_eq!(
        t.store
            .cornerstones()
            .latest(alice)
            .unwrap()
            .unwrap()
            .revision,
        1
    );
    // Nothing pending any more.
    assert_eq!(
        t.registry.flush_all(&mut t.store).unwrap(),
        trove_world::FlushReport::default()
    );

    t.join(1, alice);
    let placed = t
        .registry
        .place_cornerstone(&mut t.store, SessionId(1), east())
        .unwrap();
    assert_eq!((placed.revision, placed.restored), (Some(1), 1));
    assert!(!t.hub().cornerstone(alice).unwrap().unsaved);
}
