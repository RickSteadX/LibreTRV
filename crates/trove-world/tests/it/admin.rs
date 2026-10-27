//! R5 and MVP 2: the hub's protected centre, admin protect, unprotect and reset on a live
//! instance, and the audit rows they leave.

use std::time::Instant;

use trove_store::{Aabb, Actor, WorldKind};
use trove_world::{
    Block, BlockChange, BlockPos, Outgoing, RejectReason, SessionId, WorldError, WorldEvent,
    provisional,
};

use crate::common::{GLASS, Harness, RED, STONE, SURFACE, admin, server};

#[test]
fn the_hub_is_created_once_with_its_protected_centre() {
    let mut t = Harness::new();
    let worlds = t.store.worlds().list().unwrap();
    assert_eq!(worlds.len(), 1);
    assert_eq!(
        (worlds[0].name.as_str(), worlds[0].kind),
        ("hub", WorldKind::Hub)
    );
    assert!(
        worlds[0]
            .profile_id
            .as_deref()
            .unwrap()
            .starts_with("flat/1 ")
    );
    let areas = t.store.worlds().protected_areas(t.hub).unwrap();
    assert_eq!(areas.len(), 1);
    let (min, max) = crate::common::HUB_CENTRE;
    assert_eq!((areas[0].bounds.min(), areas[0].bounds.max()), (min, max));
    assert_eq!(
        areas[0].label.as_deref(),
        Some(provisional::HUB_CENTRE_LABEL)
    );
    // Both writes are audited with the server actor.
    let audit = t.store.audit().tail(10, Some("world.")).unwrap();
    let rows: Vec<(&str, Actor)> = audit
        .iter()
        .map(|row| (row.action.as_str(), row.actor))
        .collect();
    assert_eq!(
        rows,
        [("world.create", server()), ("world.protect", server())]
    );

    // A second start reuses it.
    let again = t.registry.ensure_hub(&mut t.store).unwrap();
    assert_eq!(again, t.hub);
    assert_eq!(t.store.worlds().list().unwrap().len(), 1);
    assert_eq!(t.store.audit().tail(10, Some("world.")).unwrap().len(), 2);
}

fn fresh_registry() -> trove_world::Registry {
    let content = crate::common::content();
    trove_world::Registry::new(
        content.clone(),
        Box::new(crate::common::flat_worlds(&content.blocks)),
        crate::common::options(),
        crate::common::ids(),
    )
}

#[test]
fn a_hub_created_without_its_centre_gets_it_once() {
    // A hub as troved created it before it hosted this crate: no protected area.
    let mut store = trove_store::Store::open_in_memory().unwrap();
    let hub = store
        .worlds()
        .create(
            Actor::Server { pid: 1 },
            &trove_store::NewWorld::new("hub", WorldKind::Hub),
        )
        .unwrap()
        .id;
    let mut registry = fresh_registry();
    assert_eq!(registry.ensure_hub(&mut store).unwrap(), hub);
    let areas = store.worlds().protected_areas(hub).unwrap();
    assert_eq!(areas.len(), 1);
    let (min, max) = crate::common::HUB_CENTRE;
    assert_eq!((areas[0].bounds.min(), areas[0].bounds.max()), (min, max));
    assert_eq!(
        areas[0].label.as_deref(),
        Some(provisional::HUB_CENTRE_LABEL)
    );
    let protects = store.audit().tail(10, Some("world.protect")).unwrap();
    assert_eq!(protects.len(), 1);
    assert_eq!(protects[0].actor, server());
    assert_eq!(
        protects[0].target.as_deref(),
        Some(&*format!("world:{}", hub.0))
    );
    // It is enforced on the live instance.
    assert!(
        registry
            .instance(hub)
            .unwrap()
            .protection_at(BlockPos::new(0, SURFACE, 0))
            .is_some()
    );

    // An admin removes it: the next start does not bring it back.
    registry
        .admin_unprotect(&mut store, admin(), areas[0].id)
        .unwrap();
    drop(registry);
    let mut registry = fresh_registry();
    registry.ensure_hub(&mut store).unwrap();
    assert!(store.worlds().protected_areas(hub).unwrap().is_empty());
    assert_eq!(
        store.audit().tail(10, Some("world.protect")).unwrap().len(),
        1,
        "created once"
    );
}

#[test]
fn a_hub_with_an_admin_area_gets_no_second_centre() {
    let mut store = trove_store::Store::open_in_memory().unwrap();
    let hub = store
        .worlds()
        .create(
            Actor::Server { pid: 1 },
            &trove_store::NewWorld::new("hub", WorldKind::Hub),
        )
        .unwrap()
        .id;
    let bounds = Aabb::new([100, 0, 100], [110, 40, 110]).unwrap();
    store
        .worlds()
        .protect(admin(), hub, bounds, Some("spawn tower"))
        .unwrap();
    let mut registry = fresh_registry();
    registry.ensure_hub(&mut store).unwrap();
    let areas = store.worlds().protected_areas(hub).unwrap();
    assert_eq!(areas.len(), 1);
    assert_eq!(areas[0].label.as_deref(), Some("spawn tower"));
}

#[test]
fn a_world_named_like_the_hub_must_be_a_hub() {
    let mut store = trove_store::Store::open_in_memory().unwrap();
    store
        .worlds()
        .create(
            admin(),
            &trove_store::NewWorld::new("hub", WorldKind::Adventure),
        )
        .unwrap();
    let content = crate::common::content();
    let mut registry = trove_world::Registry::new(
        content.clone(),
        Box::new(crate::common::flat_worlds(&content.blocks)),
        crate::common::options(),
        crate::common::ids(),
    );
    assert!(matches!(
        registry.ensure_hub(&mut store),
        Err(WorldError::InvalidConfig(_))
    ));
    assert!(registry.hub().is_none());
}

#[test]
fn admin_protect_and_unprotect_take_effect_on_a_live_instance() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    let pos = BlockPos::new(100, SURFACE + 1, 100);
    assert!(t.edit(1, pos, RED).is_ok());

    let bounds = Aabb::new([90, 0, 90], [110, 255, 110]).unwrap();
    let area = t
        .registry
        .admin_protect(&mut t.store, admin(), t.hub, bounds, Some("garden"))
        .unwrap();
    assert_eq!(t.hub().protection_at(pos), Some(area));
    // The existing edit stays; new edits are refused at once, for both players.
    assert_eq!(t.hub().block_at(pos), RED);
    for session in [1, 2] {
        match t.edit(session, pos, GLASS) {
            Err(WorldError::EditRejected(rejection)) => {
                assert_eq!(rejection.reason, RejectReason::Protected(area));
                assert_eq!(rejection.current, RED);
            }
            other => panic!("expected a rejection, got {other:?}"),
        }
    }
    let audit = t.store.audit().tail(1, Some("world.")).unwrap();
    assert_eq!(
        (audit[0].action.as_str(), audit[0].actor),
        ("world.protect", admin())
    );
    assert_eq!(
        audit[0].target.as_deref(),
        Some(format!("world:{}", t.hub).as_str())
    );

    let removed = t
        .registry
        .admin_unprotect(&mut t.store, admin(), area)
        .unwrap();
    assert_eq!(removed.bounds, bounds);
    assert_eq!(t.hub().protection_at(pos), None);
    assert!(t.edit(1, pos, GLASS).is_ok());
    let audit = t.store.audit().tail(1, Some("world.")).unwrap();
    assert_eq!(audit[0].action, "world.unprotect");

    // The hub's centre can be lifted the same way.
    let centre = t.hub().protected_areas()[0].id;
    t.registry
        .admin_unprotect(&mut t.store, admin(), centre)
        .unwrap();
    assert!(t.edit(1, BlockPos::new(0, SURFACE + 1, 0), RED).is_ok());
}

#[test]
fn admin_reset_reverts_a_live_instance() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    let saved = BlockPos::new(-40, SURFACE, 40);
    let unsaved = BlockPos::new(40, SURFACE + 1, -40);
    t.edit(1, saved, Block::Air).unwrap();
    let now = Instant::now();
    t.registry.flush_due(&mut t.store, now).unwrap();
    t.registry
        .flush_due(&mut t.store, now + provisional::FLUSH_DELAY)
        .unwrap();
    assert_eq!(t.store.chunk_edits().load_all(t.hub).unwrap().len(), 1);
    t.edit(2, unsaved, RED).unwrap();
    assert_eq!(t.hub().unsaved_cells(), 1);

    // A placed cornerstone is not part of the world's edits and survives the reset.
    let anchor = BlockPos::new(150, SURFACE, 150);
    t.registry
        .place_cornerstone(&mut t.store, SessionId(1), anchor)
        .unwrap();
    let in_cornerstone = BlockPos::new(151, SURFACE + 1, 151);
    t.edit(1, in_cornerstone, GLASS).unwrap();

    let outcome = t
        .registry
        .admin_reset(&mut t.store, admin(), t.hub)
        .unwrap();
    assert_eq!(outcome.removed_chunks, 1);
    let reverted = WorldEvent::BlocksChanged(vec![
        BlockChange {
            pos: saved,
            block: STONE,
        },
        BlockChange {
            pos: unsaved,
            block: Block::Air,
        },
    ]);
    assert_eq!(
        outcome.events,
        [
            Outgoing::new(SessionId(1), reverted.clone()),
            Outgoing::new(SessionId(2), reverted),
        ]
    );
    assert_eq!(t.hub().block_at(saved), STONE);
    assert_eq!(t.hub().block_at(unsaved), Block::Air);
    assert_eq!(t.hub().block_at(in_cornerstone), GLASS);
    assert_eq!((t.hub().edit_count(), t.hub().unsaved_cells()), (0, 0));
    assert!(t.store.chunk_edits().load_all(t.hub).unwrap().is_empty());
    // The discarded unsaved edit is not written later.
    let report = t.registry.flush_all(&mut t.store).unwrap();
    assert_eq!(report.chunks_written, 0);
    assert!(t.store.chunk_edits().load_all(t.hub).unwrap().is_empty());
    // Protected areas stay.
    assert_eq!(t.hub().protected_areas().len(), 1);
    let audit = t.store.audit().tail(1, Some("world.")).unwrap();
    assert_eq!(
        (audit[0].action.as_str(), audit[0].actor),
        ("world.reset", admin())
    );
    assert_eq!(
        audit[0].note.as_deref(),
        Some("1 edited chunk(s) and 0 placed object(s) discarded")
    );
}

#[test]
fn admin_operations_need_an_admin_and_work_on_unloaded_worlds() {
    let mut t = Harness::new();
    let bounds = Aabb::new([0, 0, 0], [1, 1, 1]).unwrap();
    assert!(matches!(
        t.registry
            .admin_protect(&mut t.store, server(), t.hub, bounds, None),
        Err(WorldError::AdminRequired {
            action: "world.protect",
            ..
        })
    ));
    assert!(matches!(
        t.registry.admin_reset(&mut t.store, server(), t.hub),
        Err(WorldError::AdminRequired {
            action: "world.reset",
            ..
        })
    ));
    assert!(matches!(
        t.registry
            .admin_unprotect(&mut t.store, server(), trove_store::AreaId(1)),
        Err(WorldError::AdminRequired {
            action: "world.unprotect",
            ..
        })
    ));
    assert!(matches!(
        t.registry
            .admin_create_world(&mut t.store, server(), "x", WorldKind::Adventure, None),
        Err(WorldError::AdminRequired {
            action: "world.create",
            ..
        })
    ));
    assert_eq!(t.hub().protected_areas().len(), 1);

    // An admin-created world is not loaded until someone goes there; protection applies when it is.
    let world = t
        .registry
        .admin_create_world(
            &mut t.store,
            admin(),
            "arena",
            WorldKind::Adventure,
            Some(42),
        )
        .unwrap();
    assert_eq!(world.seed, Some(42));
    assert!(t.registry.instance(world.id).is_none());
    let area = t
        .registry
        .admin_protect(&mut t.store, admin(), world.id, bounds, Some("arena gate"))
        .unwrap();
    let outcome = t
        .registry
        .admin_reset(&mut t.store, admin(), world.id)
        .unwrap();
    assert_eq!(outcome.removed_chunks, 0);
    assert!(outcome.events.is_empty());
    let alice = t.account("Alice");
    t.registry
        .join(
            &mut t.store,
            world.id,
            SessionId(1),
            trove_world::PlayerSeed::new(alice),
        )
        .unwrap();
    assert_eq!(
        t.instance(world.id).protection_at(BlockPos::new(1, 1, 1)),
        Some(area)
    );
    assert!(matches!(
        t.edit(1, BlockPos::new(1, 1, 1), RED),
        Err(WorldError::EditRejected(_))
    ));
    // Cornerstone worlds are not run as instances.
    let cornerstone_world = t
        .store
        .worlds()
        .create(
            admin(),
            &trove_store::NewWorld::new("plot", WorldKind::Cornerstone),
        )
        .unwrap();
    assert!(matches!(
        t.registry.load(&mut t.store, cornerstone_world.id),
        Err(WorldError::UnsupportedKind {
            kind: WorldKind::Cornerstone,
            ..
        })
    ));
    assert!(matches!(
        t.registry.load(&mut t.store, trove_store::WorldId(999)),
        Err(WorldError::UnknownWorld(trove_store::WorldId(999)))
    ));
}

#[test]
fn unloading_writes_edits_and_waits_for_players_to_leave() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    t.edit(1, BlockPos::new(30, SURFACE + 1, 30), RED).unwrap();
    assert!(matches!(
        t.registry.unload(&mut t.store, t.hub),
        Err(WorldError::WorldBusy { players: 1, .. })
    ));
    let departure = t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    assert!(departure.saved.is_ok());
    assert!(t.edit(1, BlockPos::new(31, SURFACE + 1, 30), RED).is_err());
    assert!(t.registry.unload(&mut t.store, t.hub).unwrap());
    assert!(t.registry.instance(t.hub).is_none());
    assert!(!t.registry.unload(&mut t.store, t.hub).unwrap());
    // Joining loads it again, with the edit.
    t.join(1, alice);
    assert_eq!(t.hub().block_at(BlockPos::new(30, SURFACE + 1, 30)), RED);
}

#[test]
fn a_world_opened_with_other_terrain_settings_keeps_the_new_ones() {
    // A hub whose stored settings an older build wrote (another ground version, say).
    let mut store = trove_store::Store::open_in_memory().unwrap();
    let hub = store
        .worlds()
        .create(
            Actor::Server { pid: 1 },
            &trove_store::NewWorld {
                profile_id: Some("flat/0 older".into()),
                ..trove_store::NewWorld::new("hub", WorldKind::Hub)
            },
        )
        .unwrap()
        .id;
    let mut registry = fresh_registry();
    assert_eq!(registry.ensure_hub(&mut store).unwrap(), hub);
    // Opened once, it is said once: the generator's settings are the stored ones now, so the
    // next start is quiet.
    let stored = store
        .worlds()
        .get(hub)
        .unwrap()
        .unwrap()
        .profile_id
        .unwrap();
    assert!(stored.starts_with("flat/1 "), "{stored}");
    let mut again = fresh_registry();
    again.ensure_hub(&mut store).unwrap();
    assert_eq!(
        store.worlds().get(hub).unwrap().unwrap().profile_id,
        Some(stored)
    );
}
