//! Cornerstone placement, editing and saving.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use libretrv_store::{Aabb, WorldKind};
use libretrv_world::{
    Block, BlockChange, BlockPos, ContainerKind, CornerstoneRejection, CornerstoneSettings,
    EditTarget, EntityId, Inventory, ItemStack, PlayerSeed, PlotSpec, PlotState, RejectReason,
    SessionId, WorldError, WorldEvent, inventory::Container, wear::BlockTool,
};

use crate::common::{
    BLUE, EAST, FAR, FixedTierWorld, GLASS, HIGH, Harness, RAISED, RED, STONE, SURFACE, TURNED,
    WEST, admin, ids, plot_at, recipients, to, tuning,
};

const STATION: &str = "placeable/crafting/forge_interactive";

/// The band of the facing-0 plot on the ground at `origin`.
fn band(origin: [i32; 2]) -> Aabb {
    let floor = SURFACE + 1;
    let spec = PlotSpec {
        origin,
        floor,
        facing: 0,
    };
    spec.band().unwrap()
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

/// `events` without the lot's base coming or going: the flat ground's stone under a plot's floor,
/// as which the base is solid, is left out of their block changes.
fn built(events: &[WorldEvent]) -> Vec<WorldEvent> {
    let built = |change: &&BlockChange| change.pos.y > SURFACE || change.block != STONE;
    let kept = events.iter().filter_map(|event| match event {
        WorldEvent::BlocksChanged(changes) => {
            let changes: Vec<BlockChange> = changes.iter().filter(built).copied().collect();
            (!changes.is_empty()).then_some(WorldEvent::BlocksChanged(changes))
        }
        event => Some(event.clone()),
    });
    kept.collect()
}

fn rejection(result: Result<impl std::fmt::Debug, WorldError>) -> CornerstoneRejection {
    match result {
        Err(WorldError::Cornerstone(rejection)) => rejection,
        other => panic!("expected a cornerstone rejection, got {other:?}"),
    }
}

#[test]
fn place_edit_save_restore_elsewhere() {
    let mut t = Harness::plotted();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);

    // A first cornerstone: nothing saved yet, so nothing changes in the world.
    let placed = t.place(1, EAST).unwrap();
    let volume = band(EAST);
    assert_eq!(placed.volume, volume);
    assert_eq!(
        (placed.revision, placed.restored, placed.dropped),
        (None, 0, 0)
    );
    assert_eq!(recipients(&placed.events), [1, 2].into());
    let east = plot_at(t.hub(), EAST);
    assert_eq!(
        to(&placed.events, 2),
        [WorldEvent::CornerstonePlaced {
            plot: east,
            owner: alice,
            moved_from: None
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
    let reverted = built(&to(&removal.events, 2));
    assert_eq!(
        reverted[0],
        WorldEvent::CornerstoneRemoved {
            plot: east,
            owner: alice,
            part_of_move: false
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
        ])
    );
    for (pos, _) in tower {
        assert_eq!(t.hub().block_at(pos), t.hub().generated_block_at(pos));
    }

    // Placed again elsewhere, the saved build comes back at the same offsets.
    let again = t.place(1, WEST).unwrap();
    let new_volume = band(WEST);
    assert_eq!((again.revision, again.restored), (Some(1), 3));
    for (pos, block) in tower {
        assert_eq!(t.hub().block_at(moved(pos, &volume, &new_volume)), block);
    }
}

#[test]
fn placement_needs_free_plot() {
    let mut t = Harness::plotted();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    t.place(1, EAST).unwrap();
    assert_eq!(t.hub().cornerstones().count(), 1);

    // Bob on Alice's plot, on no plot, and on one an area protected since covers.
    assert_eq!(
        rejection(t.place(2, EAST)),
        CornerstoneRejection::Taken(alice)
    );
    let nowhere =
        t.registry
            .claim_plot(&mut t.store, SessionId(2), EntityId(99_999), Instant::now());
    assert_eq!(
        rejection(nowhere),
        CornerstoneRejection::NoPlot(EntityId(99_999))
    );
    let spot = Aabb::new([-100, 0, -100], [-100, 0, -100]).unwrap();
    let area = t
        .registry
        .admin_protect(&mut t.store, admin(), t.hub, spot, None)
        .unwrap();
    assert_eq!(
        rejection(t.place(2, WEST)),
        CornerstoneRejection::Protected(area)
    );
    t.registry
        .admin_unprotect(&mut t.store, admin(), area)
        .unwrap();
    t.place(2, WEST).unwrap();
}

fn state(t: &Harness, origin: [i32; 2]) -> PlotState {
    let mut plots = t.hub().plots();
    plots.find(|plot| plot.spec.origin == origin).unwrap().state
}

/// The positions each `BlocksChanged` of `events` changes, in order.
fn changed(events: &[WorldEvent]) -> Vec<BTreeSet<BlockPos>> {
    let changes = events.iter().filter_map(|event| match event {
        WorldEvent::BlocksChanged(changes) => Some(changes.iter().map(|c| c.pos).collect()),
        _ => None,
    });
    changes.collect()
}

/// Saves `build` as the cornerstone of `session`'s player, built on the plot at `origin`.
fn save_build(t: &mut Harness, session: u64, origin: [i32; 2], build: &[(BlockPos, Block)]) {
    t.place(session, origin).unwrap();
    for &(pos, block) in build {
        t.edit(session, pos, block).unwrap();
    }
    t.registry
        .remove_cornerstone(&mut t.store, SessionId(session))
        .unwrap();
}

#[test]
fn claim_raises_build_by_layer() {
    let mut t = Harness::plotted();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    let timing = tuning().cornerstones;
    let floor = SURFACE + 1;
    // On the floor, under it and two over it, built on EAST and claimed on WEST.
    let build = [
        (BlockPos::new(50, floor, 50), RED),
        (BlockPos::new(51, floor - 1, 50), Block::Air),
        (BlockPos::new(52, floor + 2, 50), GLASS),
    ];
    save_build(&mut t, 1, EAST, &build);
    let on_west = |(pos, _): (BlockPos, Block)| BlockPos::new(pos.x - 160, pos.y, pos.z - 160);
    let west = plot_at(t.hub(), WEST);
    let t0 = Instant::now();
    let claim = t
        .registry
        .claim_plot(&mut t.store, SessionId(1), west, t0)
        .unwrap();
    let placed = WorldEvent::CornerstonePlaced {
        plot: west,
        owner: alice,
        moved_from: None,
    };
    assert_eq!(to(&claim.events, 2), [placed]);
    assert_eq!(state(&t, WEST), PlotState::Building);
    assert!(t.edit(1, on_west(build[0]), BLUE).is_err(), "not ready yet");
    let tick = |t: &mut Harness, after: Duration| built(&to(&t.registry.tick(t0 + after), 2));

    // Step 0 shows the floor's layer and the one under it; step 1 changes nothing but keeps its
    // time, and step 2 shows the rest (the base rising under the floor left out).
    let first = changed(&tick(&mut t, Duration::ZERO));
    assert_eq!(
        first,
        [BTreeSet::from([on_west(build[0]), on_west(build[1])])]
    );
    assert_eq!(t.hub().block_at(on_west(build[0])), RED);
    assert_eq!(t.hub().block_at(on_west(build[2])), Block::Air);
    assert!(tick(&mut t, timing.layer_step * 2 - Duration::from_millis(1)).is_empty());
    let last = changed(&tick(&mut t, timing.layer_step * 2));
    assert_eq!(last, [BTreeSet::from([on_west(build[2])])]);
    // Ready at ready_after, not one millisecond before; then the 16 chunks are relit, one a step.
    assert!(tick(&mut t, timing.ready_after - Duration::from_millis(1)).is_empty());
    let ready = WorldEvent::CornerstoneReady { plot: west };
    assert_eq!(tick(&mut t, timing.ready_after), [ready]);
    let lit = tick(&mut t, timing.ready_after + timing.light_step * 16);
    let chunks = |chunk| WorldEvent::CornerstoneLit { plot: west, chunk };
    assert_eq!(lit, (0..16).map(chunks).collect::<Vec<_>>());
    assert!(tick(&mut t, RAISED).is_empty());
    for (pos, block) in build {
        assert_eq!(t.hub().block_at(on_west((pos, block))), block);
    }

    // A build that reaches the band's top turns ready one step after its last layer.
    let top = BlockPos::new(50, floor + 149, 50);
    save_build(&mut t, 2, EAST, &[(top, RED)]);
    let east = plot_at(t.hub(), EAST);
    let t1 = Instant::now();
    t.registry
        .claim_plot(&mut t.store, SessionId(2), east, t1)
        .unwrap();
    let step = timing.layer_step;
    let last = t.registry.tick(t1 + step * 149);
    assert_eq!(changed(&built(&to(&last, 1))), [BTreeSet::from([top])]);
    assert!(
        t.registry
            .tick(t1 + step * 150 - Duration::from_millis(1))
            .is_empty()
    );
    assert_eq!(state(&t, EAST), PlotState::Building);
    // Alice holds the plot's column too, so she is told.
    let ready = WorldEvent::CornerstoneReady { plot: east };
    assert_eq!(to(&t.registry.tick(t1 + step * 150), 1), [ready]);
    assert_eq!(state(&t, EAST), PlotState::Ready);
}

#[test]
fn a_second_claim_moves_the_build() {
    let mut t = Harness::plotted();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    let floor = SURFACE + 1;
    let build = [
        (BlockPos::new(50, floor, 50), RED),
        (BlockPos::new(60, floor + 3, 55), GLASS),
    ];
    t.place(1, EAST).unwrap();
    for (pos, block) in build {
        t.edit(1, pos, block).unwrap();
    }
    let (east, west) = (plot_at(t.hub(), EAST), plot_at(t.hub(), WEST));
    assert_eq!(
        rejection(t.place(1, EAST)),
        CornerstoneRejection::Taken(alice)
    );

    let t0 = Instant::now();
    let moved = t
        .registry
        .claim_plot(&mut t.store, SessionId(1), west, t0)
        .unwrap();
    let seen = built(&to(&moved.events, 2));
    let removed = WorldEvent::CornerstoneRemoved {
        plot: east,
        owner: alice,
        part_of_move: true,
    };
    assert_eq!(seen[0], removed);
    assert_eq!(
        changed(&seen[1..2]),
        [BTreeSet::from(build.map(|(pos, _)| pos))]
    );
    let placed = WorldEvent::CornerstonePlaced {
        plot: west,
        owner: alice,
        moved_from: Some(east),
    };
    assert_eq!(seen[2..], [placed]);
    assert_eq!(built(&to(&moved.events, 1)), seen);
    for (pos, _) in build {
        assert_eq!(t.hub().block_at(pos), t.hub().generated_block_at(pos));
    }
    assert_eq!(
        (state(&t, EAST), state(&t, WEST)),
        (PlotState::Free, PlotState::Building)
    );
    // While it rises, no other claim.
    assert_eq!(rejection(t.place(1, HIGH)), CornerstoneRejection::Building);

    t.registry.tick(t0 + RAISED);
    for (pos, block) in build {
        let there = BlockPos::new(pos.x - 160, pos.y, pos.z - 160);
        assert_eq!(t.hub().block_at(there), block);
    }
    assert!(t.edit(1, BlockPos::new(-110, floor, -110), BLUE).is_ok());
    // The pick-up saved it once, and the new plot holds that revision.
    assert_eq!(t.store.cornerstones().revisions(alice).unwrap().len(), 1);
    assert_eq!((moved.revision, moved.restored), (Some(1), 2));
}

#[test]
fn plot_column_owner_only() {
    let mut t = Harness::plotted();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    // HIGH's floor is 60: its band runs from y 10 to 209, over the ground of y 0 to 31.
    let plot = plot_at(t.hub(), HIGH);
    let at = |y| BlockPos::new(-60, y, -100);
    let refused = |result: Result<_, WorldError>| match result {
        Err(WorldError::EditRejected(rejection)) => rejection.reason == RejectReason::Lot(plot),
        _ => false,
    };
    let hits = |t: &mut Harness, session, pos, damage_type| {
        let tool = BlockTool {
            power: 300,
            damage: 1,
            damage_type,
        };
        let hits = t
            .registry
            .hit_blocks(SessionId(session), &[pos], tool, Instant::now());
        !hits.unwrap().events.is_empty()
    };
    // Free, the column is closed to everyone.
    assert!(refused(t.edit(1, at(70), RED)));
    assert!(!hits(&mut t, 1, at(20), 3));

    t.place(1, HIGH).unwrap();
    // Bob is refused anywhere in Alice's column.
    for y in [70, 220] {
        assert!(refused(t.edit(2, at(y), RED)));
    }
    for y in [5, 20] {
        assert!(!hits(&mut t, 2, at(y), 3));
    }
    // But a hit of damage type 31 skips the plot's policy, as the client's gate does.
    assert!(hits(&mut t, 2, at(20), 31));
    // Alice places and mines only inside the band, and only mines with another type of hit
    // when her cornerstone is damageable (it is not).
    let applied = t.edit(1, at(209), RED).unwrap();
    assert_eq!(applied.target, EditTarget::Cornerstone(alice));
    assert!(refused(t.edit(1, at(210), RED)));
    assert!(hits(&mut t, 1, at(10), 3));
    assert!(!hits(&mut t, 1, at(9), 3));
    assert!(!hits(&mut t, 1, at(20), 0));
    assert_eq!(t.hub().block_at(at(210)), Block::Air);
}

#[test]
fn damageable_cornerstone_takes_owner_hits() {
    let mut t = Harness::plotted();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    t.place(1, HIGH).unwrap();
    // Alice's bomb (a hit of damage type 0) on the ground inside HIGH's band.
    let bomb = |t: &mut Harness| {
        let tool = BlockTool {
            power: 300,
            damage: 1,
            damage_type: 0,
        };
        let ground = BlockPos::new(-60, 20, -100);
        let hits = t
            .registry
            .hit_blocks(SessionId(1), &[ground], tool, Instant::now());
        !hits.unwrap().events.is_empty()
    };
    let set = |t: &mut Harness, damageable| {
        let settings = CornerstoneSettings {
            slot: 0,
            damageable,
        };
        let now = Instant::now();
        let set = t
            .registry
            .set_cornerstone_settings(&mut t.store, SessionId(1), settings, now);
        set.unwrap()
    };
    assert!(!bomb(&mut t));

    // Damageable: both players are told, and the bomb hits.
    let events = set(&mut t, true);
    let plot = plot_at(t.hub(), HIGH);
    let told = WorldEvent::CornerstoneDamage {
        plot,
        owner: alice,
        damageable: true,
    };
    assert_eq!(recipients(&events), BTreeSet::from([1, 2]));
    assert_eq!(to(&events, 1), [told]);
    assert!(bomb(&mut t));
    // The setting is kept for the next claim, and taken back.
    t.registry
        .remove_cornerstone(&mut t.store, SessionId(1))
        .unwrap();
    t.place(1, HIGH).unwrap();
    assert!(bomb(&mut t));
    set(&mut t, false);
    assert!(!bomb(&mut t));
}

#[test]
fn clearing_slot_keeps_revisions() {
    let mut t = Harness::plotted();
    let alice = t.account("Alice");
    t.join(1, alice);
    let pos = BlockPos::new(61, SURFACE + 1, 61);
    save_build(&mut t, 1, EAST, &[(pos, GLASS)]);
    t.place(1, EAST).unwrap();
    assert_eq!(t.hub().block_at(pos), GLASS);

    // The glass goes, and the plot is claimed again, from the empty revision.
    let now = Instant::now();
    let cleared = t
        .registry
        .clear_cornerstone_slot(&mut t.store, SessionId(1), 0, now)
        .unwrap();
    let seen = built(&to(&cleared, 1));
    assert_eq!(changed(&seen), [BTreeSet::from([pos])]);
    let placed = WorldEvent::CornerstonePlaced {
        plot: plot_at(t.hub(), EAST),
        owner: alice,
        moved_from: None,
    };
    assert_eq!(seen.last(), Some(&placed));
    let risen = t.registry.tick(now + Duration::from_secs(10));
    assert!(changed(&built(&to(&risen, 1))).is_empty());
    assert_eq!(t.hub().block_at(pos), Block::Air);
    let revisions = t.store.cornerstones().revisions(alice).unwrap();
    let kept: Vec<u32> = revisions.iter().map(|kept| kept.revision).collect();
    assert_eq!(kept, [1, 2]);
    assert_eq!(
        rejection(
            t.registry
                .clear_cornerstone_slot(&mut t.store, SessionId(1), 4, now)
        ),
        CornerstoneRejection::NoSlot(4)
    );
}

#[test]
fn later_protection_stops_owner() {
    let mut t = Harness::plotted();
    let alice = t.account("Alice");
    t.join(1, alice);
    t.place(1, EAST).unwrap();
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
    assert!(t.edit(1, BlockPos::new(50, SURFACE + 1, 50), RED).is_ok());
}

#[test]
fn leaving_saves_and_removes_the_cornerstone() {
    let mut t = Harness::plotted();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    t.place(1, EAST).unwrap();
    let pos = BlockPos::new(61, SURFACE + 1, 61);
    t.edit(1, pos, RED).unwrap();

    let departure = t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    assert_eq!(departure.saved.unwrap().cornerstone_revision, Some(1));
    // Bob sees Alice go, her cornerstone go, and its block revert.
    let seen = built(&to(&departure.events, 2));
    assert!(matches!(seen[0], WorldEvent::PlayerDespawned { .. }));
    assert_eq!(
        seen[1],
        WorldEvent::CornerstoneRemoved {
            plot: plot_at(t.hub(), EAST),
            owner: alice,
            part_of_move: false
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
    let latest = t.store.cornerstones().latest(alice, 0).unwrap().unwrap();
    assert_eq!(latest.revision, 1);
    assert!(latest.fixtures.is_none());

    // A cornerstone that did not change since its last save is not saved again.
    t.join(1, alice);
    t.place(1, EAST).unwrap();
    let departure = t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    assert_eq!(departure.saved.unwrap().cornerstone_revision, None);
    assert_eq!(t.store.cornerstones().revisions(alice).unwrap().len(), 1);
}

#[test]
fn build_rotates_to_plot_facing() {
    let mut t = Harness::plotted();
    let alice = t.account("Alice");
    let adventure = t
        .registry
        .create_world(&mut t.store, "adventure-1", WorldKind::Adventure, Some(1))
        .unwrap()
        .id;
    let framework = ItemStack::new("placeable/frameworks/test", 1);
    let mut bag = Inventory::new().with(Container::new(ContainerKind::Build, 1));
    bag.put_new(ContainerKind::Build, 0, &framework, &ids())
        .unwrap();
    let seed = PlayerSeed::new(alice).with_inventory(bag);
    t.registry
        .join_hub(&mut t.store, SessionId(1), seed)
        .unwrap();
    t.place(1, EAST).unwrap();
    let build = [
        (BlockPos::new(49, SURFACE + 1, 51), RED),
        (BlockPos::new(50, SURFACE + 2, 48), GLASS),
        (BlockPos::new(61, SURFACE, 63), Block::Air),
    ];
    for (pos, block) in [build[0], build[2]] {
        t.edit(1, pos, block).unwrap();
    }
    // The glass is a framework's.
    let (pos, block) = build[1];
    let cells = [BlockChange { pos, block }];
    t.registry
        .build_framework(SessionId(1), pos, &framework.prefab, &cells)
        .unwrap();
    // Moving to the adventure world picks it up, so it can be placed there.
    let decision = t
        .registry
        .request_world_change(
            &mut t.store,
            SessionId(1),
            &libretrv_world::WorldTarget::Id(adventure),
        )
        .unwrap();
    let outcome = t.registry.transfer(&mut t.store, &decision).unwrap();
    assert!(outcome.departure.saved.is_ok());
    assert_eq!(t.hub().cornerstones().count(), 0);
    // A plot facing 1 holds the lot cell (x, z) of a plot facing 0 at (z, 15 - x).
    let placed = t.place(1, TURNED).unwrap();
    assert_eq!((placed.world, placed.restored), (adventure, 3));
    for (pos, block) in build {
        let (x, z) = (pos.x - EAST[0], pos.z - EAST[1]);
        let turned = BlockPos::new(TURNED[0] + z, pos.y, TURNED[1] + 15 - x);
        assert_eq!(t.instance(adventure).block_at(turned), block, "{pos}");
        // Placed unturned, each block turned a quarter with the lot.
        let cell = t.instance(adventure).cell_at(turned, false).unwrap();
        assert_eq!(cell.data >> 27, u32::from(!block.is_air()), "{pos}");
    }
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

/// A save from before turns were kept in the lot's frame shows them as saved on any plot, until its
/// owner builds: what the plot showed then turns with the lot from there on, a block saved without
/// a word too.
#[test]
fn older_save_turns_once_built_on() {
    // A block turned twice beside an unturned one, and two unturned ones: the first format, which
    // has no words.
    for (saved, then) in [([2, 0], [1, 3]), ([0, 0], [3, 3])] {
        older_save_turns(saved, then);
    }
}

/// Two red blocks of an older save that show the quarter turns `saved` on every plot, and `then` on
/// one facing 0 once built on at one facing 1.
fn older_save_turns(saved: [u32; 2], then: [u32; 2]) {
    let mut t = Harness::plotted();
    let alice = t.account("Alice");
    let blocks = &t.registry.content().blocks;
    let own = libretrv_world::block_cell(blocks, RED).unwrap().data;
    let turned = |turns: [u32; 2]| turns.map(|quarters| own | quarters << 27);
    // At the lot cells (2, 51, 3) and (3, 51, 3).
    let index = (51 * 16 + 3) * 16 + 2;
    let words = [index, index + 1].into_iter().zip(turned(saved));
    let blob = libretrv_world::voxels::encode_with_words(
        libretrv_world::LOT_DIMS,
        &BTreeMap::from([(index, RED), (index + 1, RED)]),
        &words.filter(|&(_, word)| word != own).collect(),
        blocks,
    );
    let mut cornerstones = t.store.cornerstones();
    cornerstones
        .save(alice, 0, None, &blob.unwrap(), None)
        .unwrap();
    let adventure = t
        .registry
        .create_world(&mut t.store, "adventure-1", WorldKind::Adventure, Some(1))
        .unwrap()
        .id;
    let shown = |t: &Harness, cells: [BlockPos; 2]| {
        cells.map(|pos| t.instance(adventure).cell_at(pos, false).unwrap().data)
    };
    let y = SURFACE + 2;
    let straight = [2, 3].map(|x| BlockPos::new(FAR[0] + x, y, FAR[1] + 3));
    let quarter = [2, 3].map(|x| BlockPos::new(TURNED[0] + 3, y, TURNED[1] + 15 - x));
    t.registry
        .join(
            &mut t.store,
            adventure,
            SessionId(1),
            PlayerSeed::new(alice),
        )
        .unwrap();
    for (plot, at) in [(FAR, straight), (TURNED, quarter)] {
        t.place(1, plot).unwrap();
        assert_eq!(shown(&t, at), turned(saved), "as saved");
    }
    // Built on at the plot of facing 1, then loaded on the one of facing 0.
    let [first, _] = quarter;
    t.edit(1, BlockPos::new(first.x, y + 1, first.z), GLASS)
        .unwrap();
    assert_eq!(shown(&t, quarter), turned(saved));
    t.registry
        .remove_cornerstone(&mut t.store, SessionId(1))
        .unwrap();
    t.place(1, FAR).unwrap();
    assert_eq!(shown(&t, straight), turned(then));
}

#[test]
fn store_keeps_twenty_revisions() {
    let mut t = Harness::plotted();
    let alice = t.account("Alice");
    t.join(1, alice);
    // A claim's saves write over its own revision, so each claim makes one.
    for n in 0..25 {
        let origin = if n % 2 == 0 { EAST } else { WEST };
        t.place(1, origin).unwrap();
        for block in [RED, GLASS] {
            let cell = BlockPos::new(origin[0] + 13, SURFACE + 1, origin[1] + 13);
            t.edit(1, cell, block).unwrap();
            let saved = t.registry.save_cornerstone(&mut t.store, SessionId(1));
            assert_eq!(saved.unwrap(), n + 1);
        }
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
fn lot_objects_travel_with_build() {
    let mut t = Harness::plotted();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    let adventure = t
        .registry
        .create_world(&mut t.store, "adventure-1", WorldKind::Adventure, Some(1))
        .unwrap()
        .id;
    let target = libretrv_world::WorldTarget::Id(adventure);
    t.join(1, alice);
    t.join(2, bob);
    t.place(1, EAST).unwrap();
    let (station, cell) = (
        STATION,
        BlockPos::new(EAST[0] + 3, SURFACE + 1, EAST[1] + 11),
    );
    let placed = t
        .registry
        .place_object(&mut t.store, SessionId(1), station, cell, 1)
        .unwrap();
    let object = placed.object;
    assert_eq!(
        to(&placed.events, 2),
        [WorldEvent::ObjectPlaced(object.clone())]
    );
    // The cornerstone's, not the world's: picked up, it goes for everyone with the build.
    assert!(t.store.objects().list(t.hub).unwrap().is_empty());
    let removal = t
        .registry
        .remove_cornerstone(&mut t.store, SessionId(1))
        .unwrap();
    let (id, entity) = (object.id, object.entity);
    let gone = WorldEvent::ObjectRemoved { id, cell, entity };
    assert!(to(&removal.events, 2).contains(&gone));
    assert_eq!(t.hub().object_count(), 0);

    // On a plot facing 1 in another world it stands where the lot turns its cell, a quarter turn
    // less.
    let decision = t
        .registry
        .request_world_change(&mut t.store, SessionId(1), &target)
        .unwrap();
    t.registry.transfer(&mut t.store, &decision).unwrap();
    t.place(1, TURNED).unwrap();
    let turned = BlockPos::new(TURNED[0] + 11, SURFACE + 1, TURNED[1] + 15 - 3);
    let there = t.instance(adventure).object_at(turned).cloned().unwrap();
    let seen = (there.path.as_str(), there.rotation, there.owner);
    assert_eq!(seen, (station, 0, Some(alice)));
    // Its owner takes it away, and the next claim has it no more.
    t.registry
        .remove_object(&mut t.store, SessionId(1), turned, Instant::now())
        .unwrap();
    t.registry
        .remove_cornerstone(&mut t.store, SessionId(1))
        .unwrap();
    t.place(1, TURNED).unwrap();
    assert_eq!(t.instance(adventure).object_count(), 0);
}

#[test]
fn an_unreadable_save_refuses_placement() {
    let mut t = Harness::plotted();
    let alice = t.account("Alice");
    t.join(1, alice);
    t.store
        .cornerstones()
        .save(alice, 0, None, b"not a voxel blob", None)
        .unwrap();
    match t.place(1, EAST) {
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
fn invalid_plots_never_load() {
    let content = crate::common::content();
    let mut flat = crate::common::flat_worlds(&content.blocks);
    let plot = |origin| PlotSpec {
        origin,
        floor: SURFACE + 1,
        facing: 0,
    };
    flat.hub.config.plots = vec![plot([3, 48]), plot(EAST), plot(EAST), plot([0, 0])];
    let store = libretrv_store::Store::open_in_memory().unwrap();
    let t = Harness::with_factory(store, content, Box::new(flat));
    let loaded: Vec<[i32; 2]> = t.hub().plots().map(|plot| plot.spec.origin).collect();
    assert_eq!(loaded, [EAST]);
}

/// A database that knows neither the accounts nor the worlds, so every write fails.
fn broken_store() -> libretrv_store::Store {
    libretrv_store::Store::open_in_memory().unwrap()
}

#[test]
fn failed_save_used_by_placement() {
    let mut t = Harness::plotted();
    let alice = t.account("Alice");
    t.join(1, alice);
    t.place(1, EAST).unwrap();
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
    assert!(t.store.cornerstones().latest(alice, 0).unwrap().is_none());

    // Placed again before any retry: the content still in memory comes back, unsaved.
    t.join(1, alice);
    let placed = t.place(1, WEST).unwrap();
    assert_eq!((placed.revision, placed.restored), (None, 1));
    assert!(t.hub().cornerstone(alice).unwrap().unsaved);
    let there = moved(inside, &band(EAST), &band(WEST));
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
fn failed_save_retried_on_flush() {
    let mut t = Harness::plotted();
    let alice = t.account("Alice");
    t.join(1, alice);
    t.place(1, EAST).unwrap();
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
            .latest(alice, 0)
            .unwrap()
            .unwrap()
            .revision,
        1
    );
    // Nothing pending any more.
    assert_eq!(
        t.registry.flush_all(&mut t.store).unwrap(),
        libretrv_world::FlushReport::default()
    );

    t.join(1, alice);
    let placed = t.place(1, EAST).unwrap();
    assert_eq!((placed.revision, placed.restored), (Some(1), 1));
    assert!(!t.hub().cornerstone(alice).unwrap().unsaved);
}

/// A harness whose adventure worlds stand on their ground with its lots, biomes.yaml's.
fn lotted() -> Harness {
    use libretrv_world::{AdventureGround, ColumnSet, ColumnTerrain, WorldFactory, WorldSpec};
    let content = crate::common::content();
    let flat = crate::common::flat_worlds(&content.blocks);
    let blocks = content.blocks.clone();
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        if let Some(world) = spec.tier.filter(|_| spec.kind == WorldKind::Adventure) {
            let ground = AdventureGround::new(world, crate::worlds::template())?
                .with_lots(libretrv_world::data::Data::builtin());
            let spawn = ground.spawn_column();
            let set =
                ColumnSet::adventure(ground, [libretrv_world::column_origin(spawn[0], spawn[1])])?;
            setup.generator = Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?);
        }
        Ok(setup)
    });
    let store = libretrv_store::Store::open_in_memory().unwrap();
    Harness::with_options(store, content, factory, crate::common::options())
}

#[test]
fn generated_world_plot_takes_claim() {
    use libretrv_world::PlayerSeed;
    use libretrv_world::adventure::{LOT_BASE, LOT_DEPTH};
    use libretrv_world::worlds::ZoneLevel;
    let mut t = lotted();
    let world = t
        .registry
        .fixed_tier_world(&mut t.store, ZoneLevel::NOVICE)
        .unwrap();
    let alice = t.account("Alice");
    let join = |t: &mut Harness| {
        let seed = PlayerSeed::new(alice);
        t.registry
            .join(&mut t.store, world, SessionId(1), seed)
            .unwrap();
    };
    join(&mut t);
    // The plot nearest the spawn, free on its lot: air on its floor, the base under it.
    let at = t.instance(world).player(SessionId(1)).unwrap().position;
    let far = |spec: &PlotSpec| {
        (spec.origin[0] - at.x as i32).abs() + (spec.origin[1] - at.z as i32).abs()
    };
    let plots = t.instance(world).plots();
    let plot = plots.min_by_key(|plot| far(&plot.spec)).unwrap();
    let [x, z] = plot.spec.origin;
    let floor = plot.spec.floor;
    let (on_floor, base) = (
        BlockPos::new(x + 8, floor, z + 8),
        BlockPos::new(x + 8, floor - 1, z + 8),
    );
    let block = |t: &Harness, pos| t.instance(world).block_at(pos);
    assert_eq!(
        (
            block(&t, on_floor) == Block::Air,
            block(&t, base) == Block::Air
        ),
        (true, false)
    );
    assert_eq!(plot.state, PlotState::Free);
    // Under the base the ground is the world's, the cornerstone's too.
    let deep = BlockPos::new(x + 8, floor - LOT_DEPTH - 1, z + 8);
    let cell = |t: &Harness| t.instance(world).cell_at(deep, false);
    let ground = cell(&t);
    assert!(ground.is_some_and(|ground| ground.kind != LOT_BASE.kind));

    // Claimed and ready, the owner builds on the floor and digs the base.
    t.place(1, plot.spec.origin).unwrap();
    let state = |t: &Harness| {
        t.instance(world)
            .plots()
            .find(|p| p.id == plot.id)
            .unwrap()
            .state
    };
    assert_eq!(state(&t), PlotState::Ready);
    assert_eq!(cell(&t), ground);
    t.edit(1, on_floor, RED).unwrap();
    t.edit(1, base, Block::Air).unwrap();
    assert_eq!((block(&t, on_floor), block(&t, base)), (RED, Block::Air));

    // Leaving picks it up and saves it: the lot shows its ground again, and the next claim brings
    // the build back.
    t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    assert_eq!(
        (
            block(&t, on_floor) == Block::Air,
            block(&t, base) == Block::Air
        ),
        (true, false)
    );
    assert_eq!((state(&t), cell(&t)), (PlotState::Free, ground));
    join(&mut t);
    t.place(1, plot.spec.origin).unwrap();
    assert_eq!((block(&t, on_floor), block(&t, base)), (RED, Block::Air));
}
