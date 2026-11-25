//! Worlds, protected areas and chunk edits.

use libretrv_store::{Aabb, AreaId, NewWorld, StoreError, WorldId, WorldKind};

use crate::common::*;

#[test]
fn create_list_and_look_up_worlds() {
    let mut store = store();
    let hub = store
        .worlds()
        .create(admin(), &NewWorld::new("hub", WorldKind::Hub))
        .unwrap();
    let adventure = store
        .worlds()
        .create(
            admin(),
            &NewWorld {
                seed: Some(-7_000_000_000),
                profile_id: Some("medieval-highlands".into()),
                ..NewWorld::new("adventure-1", WorldKind::Adventure)
            },
        )
        .unwrap();
    assert_eq!(
        (hub.name.as_str(), hub.kind, hub.seed),
        ("hub", WorldKind::Hub, None)
    );
    assert_eq!(adventure.seed, Some(-7_000_000_000));
    assert_eq!(adventure.profile_id.as_deref(), Some("medieval-highlands"));

    assert_eq!(
        store.worlds().list().unwrap(),
        [hub.clone(), adventure.clone()]
    );
    assert_eq!(store.worlds().get(hub.id).unwrap(), Some(hub.clone()));
    assert_eq!(
        store.worlds().get_by_name("adventure-1").unwrap(),
        Some(adventure)
    );
    assert_eq!(store.worlds().get_by_name("nope").unwrap(), None);
    assert_eq!(store.worlds().get(WorldId(999)).unwrap(), None);

    let taken = store
        .worlds()
        .create(admin(), &NewWorld::new("hub", WorldKind::Adventure));
    assert!(
        matches!(taken, Err(StoreError::WorldNameTaken(ref name)) if name == "hub"),
        "{taken:?}"
    );
    for bad in [
        "",
        " hub2",
        "hub2 ",
        "hub\nforged log line",
        "\0hub",
        "hub\u{7f}",
    ] {
        let result = store
            .worlds()
            .create(admin(), &NewWorld::new(bad, WorldKind::Hub));
        assert!(
            matches!(result, Err(StoreError::InvalidInput(_))),
            "{bad:?}: {result:?}"
        );
    }
    assert_eq!(store.worlds().list().unwrap().len(), 2);

    let audit = audit_rows(&mut store);
    let creates: Vec<_> = audit
        .iter()
        .filter(|row| row.action == "world.create")
        .collect();
    assert_eq!(creates.len(), 2, "failed creates are not audited");
    assert_eq!(
        creates[0].target.as_deref(),
        Some(format!("world:{}", hub.id).as_str())
    );
    assert_eq!(creates[0].actor, admin());
}

#[test]
fn protected_area_bounds_are_inclusive() {
    let mut store = store();
    let hub = store
        .worlds()
        .create(admin(), &NewWorld::new("hub", WorldKind::Hub))
        .unwrap()
        .id;
    let other = store
        .worlds()
        .create(admin(), &NewWorld::new("other", WorldKind::Adventure))
        .unwrap()
        .id;
    let bounds = Aabb::new([-16, 0, -16], [15, 63, 15]).unwrap();
    let area = store
        .worlds()
        .protect(admin(), hub, bounds, Some("hub centre"))
        .unwrap();

    let inside = [
        (-16, 0, -16),
        (15, 63, 15),
        (-16, 63, 15),
        (15, 0, -16),
        (0, 30, 0),
    ];
    let outside = [
        (-17, 0, 0),
        (16, 0, 0),
        (0, -1, 0),
        (0, 64, 0),
        (0, 0, -17),
        (0, 0, 16),
    ];
    for (x, y, z) in inside {
        assert!(
            store.worlds().is_protected(hub, x, y, z).unwrap(),
            "({x},{y},{z}) inside"
        );
        assert!(bounds.contains(x, y, z));
        assert!(
            !store.worlds().is_protected(other, x, y, z).unwrap(),
            "other world is unprotected"
        );
    }
    for (x, y, z) in outside {
        assert!(
            !store.worlds().is_protected(hub, x, y, z).unwrap(),
            "({x},{y},{z}) outside"
        );
        assert!(!bounds.contains(x, y, z));
    }

    let areas = store.worlds().protected_areas(hub).unwrap();
    assert_eq!(areas.len(), 1);
    assert_eq!(
        (areas[0].id, areas[0].world_id, areas[0].bounds),
        (area, hub, bounds)
    );
    assert_eq!(areas[0].label.as_deref(), Some("hub centre"));
    assert!(store.worlds().protected_areas(other).unwrap().is_empty());

    let removed = store.worlds().unprotect(admin(), area).unwrap();
    assert_eq!(removed, areas[0]);
    assert!(!store.worlds().is_protected(hub, 0, 30, 0).unwrap());
    assert!(matches!(
        store.worlds().unprotect(admin(), area),
        Err(StoreError::AreaNotFound(id)) if id == area
    ));

    let actions: Vec<_> = audit_rows(&mut store)
        .into_iter()
        .filter(|row| row.action.starts_with("world.") && row.action.contains("protect"))
        .map(|row| (row.action, row.target, row.note))
        .collect();
    let note = format!("area {area} (-16,0,-16)..=(15,63,15) \"hub centre\"");
    assert_eq!(
        actions,
        [
            (
                "world.protect".to_owned(),
                Some(format!("world:{hub}")),
                Some(note.clone())
            ),
            (
                "world.unprotect".to_owned(),
                Some(format!("world:{hub}")),
                Some(note)
            ),
        ]
    );
}

#[test]
fn overlapping_areas_and_unknown_worlds() {
    let mut store = store();
    let hub = store
        .worlds()
        .create(admin(), &NewWorld::new("hub", WorldKind::Hub))
        .unwrap()
        .id;
    store
        .worlds()
        .protect(
            admin(),
            hub,
            Aabb::from_corners([10, 10, 10], [0, 0, 0]),
            None,
        )
        .unwrap();
    store
        .worlds()
        .protect(
            admin(),
            hub,
            Aabb::new([5, 5, 5], [20, 20, 20]).unwrap(),
            None,
        )
        .unwrap();
    assert!(store.worlds().is_protected(hub, 20, 20, 20).unwrap());
    assert!(store.worlds().is_protected(hub, 0, 0, 0).unwrap());
    assert!(!store.worlds().is_protected(hub, 21, 0, 0).unwrap());

    let ghost = WorldId(404);
    let unit = Aabb::new([0, 0, 0], [0, 0, 0]).unwrap();
    assert!(
        matches!(store.worlds().protect(admin(), ghost, unit, None), Err(StoreError::WorldNotFound(id)) if id == ghost)
    );
    assert!(matches!(
        store.worlds().is_protected(ghost, 0, 0, 0),
        Err(StoreError::WorldNotFound(_))
    ));
    assert!(matches!(
        store.worlds().protected_areas(ghost),
        Err(StoreError::WorldNotFound(_))
    ));
    assert!(matches!(
        store.worlds().reset(admin(), ghost),
        Err(StoreError::WorldNotFound(_))
    ));
    assert!(matches!(
        store.worlds().unprotect(admin(), AreaId(404)),
        Err(StoreError::AreaNotFound(_))
    ));
}

#[test]
fn chunk_edit_revisions_bump_and_reset_clears_only_that_world() {
    let mut store = store();
    let hub = store
        .worlds()
        .create(admin(), &NewWorld::new("hub", WorldKind::Hub))
        .unwrap()
        .id;
    let other = store
        .worlds()
        .create(admin(), &NewWorld::new("other", WorldKind::Adventure))
        .unwrap()
        .id;

    assert_eq!(store.chunk_edits().upsert(hub, 0, 0, 0, b"a").unwrap(), 1);
    assert_eq!(store.chunk_edits().upsert(hub, 0, 0, 0, b"ab").unwrap(), 2);
    assert_eq!(store.chunk_edits().upsert(hub, 0, 0, 0, b"abc").unwrap(), 3);
    assert_eq!(
        store.chunk_edits().upsert(hub, -1, 2, -3, b"neg").unwrap(),
        1
    );
    assert_eq!(
        store
            .chunk_edits()
            .upsert(other, 0, 0, 0, b"other")
            .unwrap(),
        1
    );

    let edits = store.chunk_edits().load_all(hub).unwrap();
    let summary: Vec<_> = edits
        .iter()
        .map(|edit| {
            (
                (edit.cx, edit.cy, edit.cz),
                edit.edit_blob.as_slice(),
                edit.rev,
            )
        })
        .collect();
    assert_eq!(
        summary,
        [((-1, 2, -3), &b"neg"[..], 1), ((0, 0, 0), &b"abc"[..], 3)]
    );
    assert!(edits.iter().all(|edit| edit.world_id == hub));
    assert!(
        edits[0].updated_at >= edits[1].updated_at,
        "the (-1,2,-3) chunk was written last"
    );

    assert_eq!(store.worlds().reset(admin(), hub).unwrap().chunks, 2);
    assert!(store.chunk_edits().load_all(hub).unwrap().is_empty());
    assert_eq!(
        store.chunk_edits().load_all(other).unwrap().len(),
        1,
        "other world untouched"
    );
    assert_eq!(
        store.chunk_edits().upsert(hub, 0, 0, 0, b"fresh").unwrap(),
        1,
        "rev restarts after reset"
    );

    let reset = audit_rows(&mut store)
        .into_iter()
        .find(|row| row.action == "world.reset")
        .unwrap();
    assert_eq!(reset.target, Some(format!("world:{hub}")));
    assert_eq!(
        reset.note.as_deref(),
        Some("2 edited chunk(s) and 0 placed object(s) discarded")
    );

    let ghost = WorldId(404);
    assert!(
        matches!(store.chunk_edits().upsert(ghost, 0, 0, 0, b"x"), Err(StoreError::WorldNotFound(id)) if id == ghost)
    );
    assert!(matches!(
        store.chunk_edits().load_all(ghost),
        Err(StoreError::WorldNotFound(_))
    ));
}

#[test]
fn the_pvp_switch_is_stored_and_audited_once_per_change() {
    let mut store = store();
    let hub = store
        .worlds()
        .create(admin(), &NewWorld::new("hub", WorldKind::Hub))
        .unwrap();
    assert!(!hub.pvp, "worlds start PvE");
    assert!(
        store
            .worlds()
            .set_pvp(server(), hub.id, true, Some("asked by account:3"))
            .unwrap()
    );
    assert!(store.worlds().get(hub.id).unwrap().unwrap().pvp);
    // The same switch again changes nothing and writes nothing.
    assert!(!store.worlds().set_pvp(admin(), hub.id, true, None).unwrap());
    assert!(
        store
            .worlds()
            .set_pvp(admin(), hub.id, false, None)
            .unwrap()
    );
    assert!(!store.worlds().get(hub.id).unwrap().unwrap().pvp);
    let pvp: Vec<_> = audit_rows(&mut store)
        .into_iter()
        .filter(|entry| entry.action == "world.pvp")
        .map(|entry| entry.note)
        .collect();
    assert_eq!(
        pvp,
        [
            Some("pvp on; asked by account:3".to_owned()),
            Some("pvp off".to_owned())
        ]
    );
    assert!(matches!(
        store.worlds().set_pvp(admin(), WorldId(99), true, None),
        Err(StoreError::WorldNotFound(_))
    ));
}

#[test]
fn the_protection_switch_is_stored_and_audited_once_per_change() {
    let mut store = store();
    let hub = store
        .worlds()
        .create(admin(), &NewWorld::new("hub", WorldKind::Hub))
        .unwrap();
    assert!(hub.protection, "worlds start protected, the official state");
    assert!(
        store
            .worlds()
            .set_protection(server(), hub.id, false, Some("asked by account:3"))
            .unwrap()
    );
    assert!(!store.worlds().get(hub.id).unwrap().unwrap().protection);
    // The same switch again changes nothing and writes nothing; PvP stays as it was.
    assert!(
        !store
            .worlds()
            .set_protection(admin(), hub.id, false, None)
            .unwrap()
    );
    assert!(!store.worlds().get(hub.id).unwrap().unwrap().pvp);
    assert!(
        store
            .worlds()
            .set_protection(admin(), hub.id, true, None)
            .unwrap()
    );
    assert!(store.worlds().get(hub.id).unwrap().unwrap().protection);
    let rows: Vec<_> = audit_rows(&mut store)
        .into_iter()
        .filter(|entry| entry.action == "world.protection")
        .map(|entry| (entry.target, entry.note))
        .collect();
    let target = Some(format!("world:{}", hub.id.0));
    assert_eq!(
        rows,
        [
            (
                target.clone(),
                Some("protection off; asked by account:3".to_owned())
            ),
            (target, Some("protection on".to_owned()))
        ]
    );
    assert!(matches!(
        store
            .worlds()
            .set_protection(admin(), WorldId(99), false, None),
        Err(StoreError::WorldNotFound(_))
    ));
}

#[test]
fn a_tier_names_its_newest_adventure_world() {
    let mut store = store();
    let tier = |name: &str, tier: u8, recipe: u32| NewWorld {
        seed: Some(77),
        tier: Some(tier),
        recipe: Some(recipe),
        ..NewWorld::new(name, WorldKind::Adventure)
    };
    let novice = store
        .worlds()
        .create(server(), &tier("zq-novice", 0, 1))
        .unwrap();
    assert_eq!(
        (novice.tier, novice.recipe, novice.seed),
        (Some(0), Some(1), Some(77))
    );
    let top = store
        .worlds()
        .create(server(), &tier("zq-uber-12", 15, 2))
        .unwrap();
    assert_eq!(store.worlds().by_tier(0).unwrap(), Some(novice));
    assert_eq!(store.worlds().by_tier(15).unwrap(), Some(top));
    assert_eq!(store.worlds().by_tier(1).unwrap(), None);
    // The plain worlds have none.
    let hub = store
        .worlds()
        .create(admin(), &NewWorld::new("zq-hub", WorldKind::Hub))
        .unwrap();
    assert_eq!((hub.tier, hub.recipe), (None, None));

    // A tier's second world (its first expired): the newest is the tier's.
    let again = store
        .worlds()
        .create(server(), &tier("zq-novice-2", 0, 1))
        .unwrap();
    assert_eq!(store.worlds().by_tier(0).unwrap(), Some(again));
    let refused = [
        tier("zq-a", 16, 1),
        tier("zq-b", 1, 0),
        NewWorld {
            tier: Some(1),
            ..NewWorld::new("zq-c", WorldKind::Adventure)
        },
        NewWorld {
            recipe: Some(1),
            ..NewWorld::new("zq-d", WorldKind::Adventure)
        },
        NewWorld {
            tier: Some(1),
            recipe: Some(1),
            ..NewWorld::new("zq-e", WorldKind::Hub)
        },
    ];
    for world in refused {
        let result = store.worlds().create(server(), &world);
        assert!(
            matches!(result, Err(StoreError::InvalidInput(_))),
            "{result:?}"
        );
    }
    let creates = audit_rows(&mut store)
        .into_iter()
        .filter(|row| row.action == "world.create")
        .count();
    assert_eq!(creates, 4, "refused creates are not audited");
}

#[test]
fn a_world_of_a_tier_is_made_anew_without_its_edits() {
    let mut store = store();
    let world = store
        .worlds()
        .create(
            server(),
            &NewWorld {
                seed: Some(5),
                tier: Some(4),
                recipe: Some(1),
                ..NewWorld::new("zq-uber-1", WorldKind::Adventure)
            },
        )
        .unwrap()
        .id;
    store.chunk_edits().upsert(world, 0, 0, 0, b"a").unwrap();
    store.chunk_edits().upsert(world, 1, 0, 0, b"b").unwrap();

    let gone = store
        .worlds()
        .regenerate(admin(), world, -9, Some(2))
        .unwrap();
    assert_eq!((gone.chunks, gone.objects), (2, 0));
    assert!(store.chunk_edits().load_all(world).unwrap().is_empty());
    let row = store.worlds().get(world).unwrap().unwrap();
    assert_eq!(
        (row.seed, row.tier, row.recipe),
        (Some(-9), Some(4), Some(2))
    );
    let audited = audit_rows(&mut store)
        .into_iter()
        .find(|row| row.action == "world.regenerate")
        .unwrap();
    assert_eq!(audited.target, Some(format!("world:{world}")));
    assert_eq!(audited.actor, admin());
    assert_eq!(
        audited.note.as_deref(),
        Some("a new seed, recipe 2; 2 edited chunk(s) and 0 placed object(s) discarded")
    );

    // A world of a tier takes a recipe version, and no other world does.
    assert!(matches!(
        store.worlds().regenerate(admin(), world, 1, None),
        Err(StoreError::InvalidInput(_))
    ));
    let hub = store
        .worlds()
        .create(admin(), &NewWorld::new("zq-hub", WorldKind::Hub))
        .unwrap()
        .id;
    assert!(matches!(
        store.worlds().regenerate(admin(), hub, 1, Some(1)),
        Err(StoreError::InvalidInput(_))
    ));
    assert_eq!(
        store
            .worlds()
            .regenerate(admin(), hub, 1, None)
            .unwrap()
            .chunks,
        0
    );
    assert!(matches!(
        store.worlds().regenerate(admin(), WorldId(999), 1, None),
        Err(StoreError::WorldNotFound(_))
    ));
}

#[test]
fn a_world_of_a_tier_survives_a_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trvd.db");
    let made = {
        let mut store = libretrv_store::Store::open(&path).unwrap();
        store
            .worlds()
            .create(
                server(),
                &NewWorld {
                    seed: Some(i64::from(u32::MAX)),
                    tier: Some(7),
                    recipe: Some(3),
                    ..NewWorld::new("zq-uber-4", WorldKind::Adventure)
                },
            )
            .unwrap()
    };
    let mut store = libretrv_store::Store::open(&path).unwrap();
    assert_eq!(store.worlds().by_tier(7).unwrap(), Some(made));
}

#[test]
fn killed_residents_survive_a_reopen_and_go_with_a_reset_or_a_regeneration() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trvd.db");
    let (world, other) = {
        let mut store = libretrv_store::Store::open(&path).unwrap();
        let mut adventure = |name: &str| {
            store
                .worlds()
                .create(
                    server(),
                    &NewWorld {
                        seed: Some(5),
                        ..NewWorld::new(name, WorldKind::Adventure)
                    },
                )
                .unwrap()
                .id
        };
        let (world, other) = (adventure("adventure-1"), adventure("adventure-2"));
        let worlds = &mut store.worlds();
        assert_eq!(
            worlds
                .bury_residents(world, &[[3, 40, -9], [-20, 41, 7]])
                .unwrap(),
            2
        );
        // Again, and one new: only the new one counts.
        assert_eq!(
            worlds
                .bury_residents(world, &[[3, 40, -9], [100, 12, 100]])
                .unwrap(),
            1
        );
        assert_eq!(worlds.bury_residents(other, &[[1, 2, 3]]).unwrap(), 1);
        assert_eq!(worlds.bury_residents(world, &[]).unwrap(), 0);
        assert!(matches!(
            worlds.bury_residents(WorldId(999), &[[0, 0, 0]]),
            Err(StoreError::WorldNotFound(_))
        ));
        (world, other)
    };
    let mut store = libretrv_store::Store::open(&path).unwrap();
    assert_eq!(
        store.worlds().dead_residents(world).unwrap(),
        [[-20, 41, 7], [3, 40, -9], [100, 12, 100]]
    );
    // A reset restores the world's fresh state: they go; so does a regeneration.
    store.worlds().reset(admin(), world).unwrap();
    assert!(store.worlds().dead_residents(world).unwrap().is_empty());
    store
        .worlds()
        .bury_residents(world, &[[3, 40, -9]])
        .unwrap();
    store.worlds().regenerate(admin(), world, 6, None).unwrap();
    assert!(store.worlds().dead_residents(world).unwrap().is_empty());
    assert_eq!(store.worlds().dead_residents(other).unwrap(), [[1, 2, 3]]);
    assert!(
        store
            .worlds()
            .dead_residents(WorldId(999))
            .unwrap()
            .is_empty()
    );
}
