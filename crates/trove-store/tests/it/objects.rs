//! Placed objects (docs/showcase.md, step W7): placing, listing and removing, one object per cell,
//! the audit row of admin actions written with the objects, and the world reset.

use trove_store::{
    AccountId, AuditRecord, NewObject, NewWorld, ObjectId, StoreError, WorldId, WorldKind,
};

use crate::common::*;

fn object(path: &str, pos: [i32; 3], rotation: u8, owner: Option<AccountId>) -> NewObject {
    NewObject {
        path: path.into(),
        pos,
        rotation,
        owner,
    }
}

#[test]
fn objects_are_placed_listed_and_removed_one_per_cell() {
    let (mut store, alice) = store_with_account();
    let hub = store
        .worlds()
        .create(admin(), &NewWorld::new("hub", WorldKind::Hub))
        .unwrap()
        .id;
    let other = store
        .worlds()
        .create(admin(), &NewWorld::new("adv", WorldKind::Adventure))
        .unwrap()
        .id;
    let audited = audit_rows(&mut store).len();

    let station = store
        .objects()
        .place(
            hub,
            &object(
                "placeable/crafting/a_interactive",
                [3, 85, -7],
                1,
                Some(alice),
            ),
        )
        .unwrap();
    assert_eq!(station.world_id, hub);
    assert_eq!(station.path, "placeable/crafting/a_interactive");
    assert_eq!((station.pos, station.rotation), ([3, 85, -7], 1));
    assert_eq!(station.owner, Some(alice));
    let deco = store
        .objects()
        .place(hub, &object("placeable/deco/b", [4, 85, -7], 0, None))
        .unwrap();
    // The same cell of another world is free.
    store
        .objects()
        .place(other, &object("placeable/deco/b", [3, 85, -7], 3, None))
        .unwrap();
    assert_eq!(
        audit_rows(&mut store).len(),
        audited,
        "a player's placement is not audited"
    );

    // One object per cell.
    assert!(matches!(
        store.objects().place(hub, &object("placeable/deco/c", [3, 85, -7], 0, None)),
        Err(StoreError::ObjectCellTaken { world, pos }) if world == hub && pos == [3, 85, -7]
    ));
    // Paths, rotations, worlds and owners are checked.
    for bad in [
        object("", [0, 0, 0], 0, None),
        object(&"p".repeat(257), [0, 0, 0], 0, None),
        object("placeable/deco/\n", [0, 0, 0], 0, None),
        object("placeable/deco/c", [0, 0, 0], 4, None),
    ] {
        assert!(matches!(
            store.objects().place(hub, &bad),
            Err(StoreError::InvalidInput(_))
        ));
    }
    assert!(matches!(
        store
            .objects()
            .place(WorldId(404), &object("p", [0, 0, 0], 0, None)),
        Err(StoreError::WorldNotFound(_))
    ));
    assert!(matches!(
        store.objects().place(hub, &object("p", [0, 0, 0], 0, Some(AccountId(404)))),
        Err(StoreError::AccountNotFound(id)) if id == AccountId(404)
    ));

    let listed = store.objects().list(hub).unwrap();
    assert_eq!(listed, [station.clone(), deco.clone()]);
    assert_eq!(store.objects().get(deco.id).unwrap(), Some(deco.clone()));

    assert_eq!(store.objects().remove(station.id).unwrap(), station);
    assert!(matches!(
        store.objects().remove(station.id),
        Err(StoreError::ObjectNotFound(id)) if id == station.id
    ));
    assert_eq!(store.objects().list(hub).unwrap(), [deco]);
    assert!(matches!(
        store.objects().list(WorldId(404)),
        Err(StoreError::WorldNotFound(_))
    ));
}

#[test]
fn admin_placements_and_removals_write_their_audit_row_all_or_nothing() {
    let mut store = store();
    let hub = store
        .worlds()
        .create(admin(), &NewWorld::new("hub", WorldKind::Hub))
        .unwrap()
        .id;
    let target = format!("world:{hub}");
    let record = AuditRecord {
        action: "world.place_objects",
        target: Some(&target),
        note: Some("castle; asked in chat by account:1"),
        ..AuditRecord::default()
    };
    let placed = store
        .objects()
        .place_all(
            hub,
            &[
                object("placeable/deco/a", [0, 1, 0], 0, None),
                object("placeable/deco/b", [1, 1, 0], 2, None),
            ],
            Some((server(), &record)),
        )
        .unwrap();
    assert_eq!(placed.len(), 2);
    let row = audit_rows(&mut store).pop().unwrap();
    assert_eq!(row.action, "world.place_objects");
    assert_eq!(row.target.as_deref(), Some(target.as_str()));

    // A taken cell refuses the whole set, and its audit row with it.
    let rows = audit_rows(&mut store).len();
    assert!(matches!(
        store.objects().place_all(
            hub,
            &[
                object("placeable/deco/c", [2, 1, 0], 0, None),
                object("placeable/deco/d", [1, 1, 0], 0, None),
            ],
            Some((server(), &record)),
        ),
        Err(StoreError::ObjectCellTaken { .. })
    ));
    assert_eq!(audit_rows(&mut store).len(), rows);
    assert_eq!(store.objects().list(hub).unwrap(), placed);

    // An unknown id refuses the whole removal.
    let removal = AuditRecord {
        action: "world.remove_objects",
        target: Some(&target),
        ..AuditRecord::default()
    };
    assert!(matches!(
        store.objects().remove_all(&[placed[0].id, ObjectId(404)], Some((server(), &removal))),
        Err(StoreError::ObjectNotFound(id)) if id == ObjectId(404)
    ));
    assert_eq!(store.objects().list(hub).unwrap().len(), 2);
    let removed = store
        .objects()
        .remove_all(&[placed[1].id, placed[0].id], Some((server(), &removal)))
        .unwrap();
    assert_eq!(removed, [placed[1].clone(), placed[0].clone()]);
    assert!(store.objects().list(hub).unwrap().is_empty());
    assert_eq!(
        audit_rows(&mut store).pop().unwrap().action,
        "world.remove_objects"
    );
}

#[test]
fn a_world_reset_discards_its_objects() {
    let mut store = store();
    let hub = store
        .worlds()
        .create(admin(), &NewWorld::new("hub", WorldKind::Hub))
        .unwrap()
        .id;
    let other = store
        .worlds()
        .create(admin(), &NewWorld::new("adv", WorldKind::Adventure))
        .unwrap()
        .id;
    for world in [hub, other] {
        store
            .objects()
            .place(world, &object("placeable/deco/a", [0, 1, 0], 0, None))
            .unwrap();
    }
    store.chunk_edits().upsert(hub, 0, 0, 0, b"edit").unwrap();
    let reset = store.worlds().reset(admin(), hub).unwrap();
    assert_eq!((reset.chunks, reset.objects), (1, 1));
    assert!(store.objects().list(hub).unwrap().is_empty());
    assert_eq!(store.objects().list(other).unwrap().len(), 1);
    let row = audit_rows(&mut store).pop().unwrap();
    assert_eq!(
        row.note.as_deref(),
        Some("1 edited chunk(s) and 1 placed object(s) discarded")
    );
}

#[test]
fn objects_survive_a_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("troved.db");
    let hub;
    let placed;
    {
        let mut store = trove_store::Store::open(&path).unwrap();
        hub = store
            .worlds()
            .create(admin(), &NewWorld::new("hub", WorldKind::Hub))
            .unwrap()
            .id;
        placed = store
            .objects()
            .place(hub, &object("placeable/deco/a", [-5, 90, 12], 2, None))
            .unwrap();
    }
    let mut store = trove_store::Store::open(&path).unwrap();
    assert_eq!(store.schema_version().unwrap(), 3);
    assert_eq!(store.objects().list(hub).unwrap(), [placed]);
}
