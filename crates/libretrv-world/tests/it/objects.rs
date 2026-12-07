//! Placed objects: the guard and the cell's occupancy, every player told, removal by the owner or
//! an admin, the admin's audit rows, a restart and an admin reset, and a world's initial objects.

use std::time::Instant;

use libretrv_store::{Store, WorldId};
use libretrv_world::{
    BlockPos, EntityId, ObjectId, ObjectSpec, ObjectView, RejectReason, SessionId, WorldError,
    WorldEvent, WorldFactory, WorldSpec,
};

use crate::common::{
    BLUE, EAST, Harness, SURFACE, WEST, admin, content, flat_worlds, joined_entity, plot_at,
    recipients, server, to,
};

const STATION: &str = "placeable/crafting/forge_interactive";
const DECO: &str = "placeable/deco/plant";

/// Above the flat ground, away from the hub's protected centre.
fn spot(x: i32, z: i32) -> BlockPos {
    BlockPos::new(x, SURFACE + 1, z)
}

fn reason(result: Result<impl std::fmt::Debug, WorldError>) -> RejectReason {
    match result {
        Err(WorldError::EditRejected(rejection)) => rejection.reason,
        other => panic!("not refused: {other:?}"),
    }
}

fn place(
    t: &mut Harness,
    session: u64,
    path: &str,
    cell: BlockPos,
    rotation: u8,
) -> Result<libretrv_world::ObjectPlacement, WorldError> {
    t.registry
        .place_object(&mut t.store, SessionId(session), path, cell, rotation)
}

fn spec(path: &str, cell: BlockPos, rotation: u8) -> ObjectSpec {
    ObjectSpec {
        path: path.into(),
        cell,
        rotation,
    }
}

fn audit_actions(store: &mut Store) -> Vec<(String, Option<String>)> {
    store
        .audit()
        .tail(usize::MAX, Some("world."))
        .unwrap()
        .into_iter()
        .map(|row| (row.action, row.note))
        .collect()
}

#[test]
fn a_placed_object_reaches_every_player_and_occupies_its_cell() {
    let mut t = Harness::plotted();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    let bob_entity = joined_entity(&t.join(2, bob), 2);
    let audited = audit_actions(&mut t.store).len();

    let cell = spot(40, 40);
    let placed = place(&mut t, 1, STATION, cell, 1).unwrap();
    // Shown to both at once, so its entity id is drawn now, the counter's next.
    let expected = ObjectView {
        id: placed.object.id,
        path: STATION.into(),
        cell,
        rotation: 1,
        owner: Some(alice),
        entity: Some(EntityId(bob_entity.0 + 1)),
    };
    assert_eq!(placed.object, expected);
    assert_eq!(recipients(&placed.events), [1, 2].into());
    for session in [1, 2] {
        assert_eq!(
            to(&placed.events, session),
            [WorldEvent::ObjectPlaced(expected.clone())]
        );
    }
    assert_eq!(t.hub().object_at(cell), Some(&expected));
    assert_eq!(t.hub().object_count(), 1);
    // Stored at once, and a player's placement is not audited.
    let stored = t.store.objects().list(t.hub).unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].pos, cell.to_array());
    assert_eq!(audit_actions(&mut t.store).len(), audited);

    // The cell is taken: for a block, and for another object.
    assert_eq!(reason(t.edit(2, cell, BLUE)), RejectReason::Occupied);
    assert_eq!(
        reason(place(&mut t, 2, DECO, cell, 0)),
        RejectReason::Occupied
    );
    // Breaking the air of its cell changes nothing and leaves the object.
    assert!(
        t.edit(2, cell, libretrv_world::Block::Air)
            .unwrap()
            .change
            .is_none()
    );
    assert!(t.hub().object_at(cell).is_some());
    // An object needs air: not on the ground's top layer.
    assert_eq!(
        reason(place(&mut t, 1, DECO, BlockPos::new(41, SURFACE, 40), 0)),
        RejectReason::Occupied
    );
    // The guard as for a block: the protected centre, the bounds, another's plot.
    assert!(matches!(
        reason(place(&mut t, 1, DECO, spot(0, 0), 0)),
        RejectReason::Protected(_)
    ));
    assert_eq!(
        reason(place(&mut t, 1, DECO, BlockPos::new(100_000, 90, 0), 0)),
        RejectReason::OutOfBounds
    );
    t.place(2, WEST).unwrap();
    let inside = BlockPos::new(WEST[0], SURFACE + 1, WEST[1]);
    assert_eq!(
        reason(place(&mut t, 1, DECO, inside, 0)),
        RejectReason::Lot(plot_at(t.hub(), WEST))
    );
    // Paths and rotations that cannot be stored.
    for (path, rotation) in [("", 0), (DECO, 4), ("bad\npath", 0)] {
        assert_eq!(
            reason(place(&mut t, 1, path, spot(42, 40), rotation)),
            RejectReason::InvalidObject
        );
    }
    assert_eq!(t.hub().object_count(), 1);
    assert_eq!(t.store.objects().list(t.hub).unwrap().len(), 1);
}

#[test]
fn the_owner_takes_its_object_away_and_an_admin_any() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    let mine = place(&mut t, 1, STATION, spot(40, 40), 0).unwrap().object;
    let theirs = place(&mut t, 2, DECO, spot(44, 40), 2).unwrap().object;

    // Not Bob's, and nothing at an empty cell.
    assert_eq!(
        reason(
            t.registry
                .remove_object(&mut t.store, SessionId(2), mine.cell, Instant::now())
        ),
        RejectReason::NotOwner
    );
    assert_eq!(
        reason(
            t.registry
                .remove_object(&mut t.store, SessionId(1), spot(50, 50), Instant::now())
        ),
        RejectReason::NoObject
    );
    let audited = audit_actions(&mut t.store).len();
    let removed = t
        .registry
        .remove_object(&mut t.store, SessionId(1), mine.cell, Instant::now())
        .unwrap();
    assert_eq!(removed.object, mine);
    assert!(mine.entity.is_some(), "shown when placed");
    for session in [1, 2] {
        assert_eq!(
            to(&removed.events, session),
            [WorldEvent::ObjectRemoved {
                id: mine.id,
                cell: mine.cell,
                entity: mine.entity
            }]
        );
    }
    assert!(t.hub().object_at(mine.cell).is_none());
    assert_eq!(audit_actions(&mut t.store).len(), audited, "not audited");
    // The cell is free again.
    t.edit(2, mine.cell, BLUE).unwrap();

    // An admin takes Bob's, audited with the counts; an id the world lacks is counted.
    let note = "picked up in chat by account:1";
    let outcome = t
        .registry
        .admin_remove_objects(
            &mut t.store,
            server(),
            t.hub,
            &[theirs.id, ObjectId(9_999)],
            Some(note),
        )
        .unwrap();
    assert_eq!(outcome.removed, std::slice::from_ref(&theirs));
    assert_eq!(outcome.missing, 1);
    assert_eq!(recipients(&outcome.events), [1, 2].into());
    assert!(t.store.objects().list(t.hub).unwrap().is_empty());
    assert_eq!(
        audit_actions(&mut t.store).pop().unwrap(),
        (
            "world.remove_objects".to_owned(),
            Some(format!("{note}; 1 removed, 1 missing"))
        )
    );
    assert!(matches!(
        t.registry
            .admin_remove_objects(&mut t.store, server(), WorldId(404), &[], None),
        Err(WorldError::UnknownWorld(_))
    ));
}

#[test]
fn an_admins_objects_pass_the_guard_and_one_row_audits_them() {
    let mut t = Harness::plotted();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    t.place(2, EAST).unwrap();
    let in_cornerstone = BlockPos::new(EAST[0], SURFACE + 1, EAST[1]);
    t.edit(1, spot(100, 101), BLUE).unwrap();

    let specs = [
        spec(DECO, spot(100, 100), 3),    // placed
        spec(STATION, spot(100, 100), 0), // the same cell again
        spec(DECO, spot(0, 0), 0),        // the protected centre
        spec(DECO, in_cornerstone, 0),    // any plot's column
        spec(DECO, spot(100, 101), 0),    // a block there
        spec(STATION, spot(102, 100), 1), // placed
        spec(DECO, spot(104, 100), 7),    // a rotation out of range
    ];
    let note = "e_test at 100, 85, 100 turned 0; asked in chat by account:1";
    let outcome = t
        .registry
        .admin_place_objects(
            &mut t.store,
            server(),
            t.hub,
            &specs,
            Some(alice),
            Some(note),
        )
        .unwrap();
    assert_eq!(outcome.placed.len(), 2);
    assert_eq!(outcome.refused, 5);
    assert_eq!(
        outcome
            .placed
            .iter()
            .map(|object| (
                object.path.as_str(),
                object.cell,
                object.rotation,
                object.owner
            ))
            .collect::<Vec<_>>(),
        [
            (DECO, spot(100, 100), 3, Some(alice)),
            (STATION, spot(102, 100), 1, Some(alice)),
        ]
    );
    assert_eq!(to(&outcome.events, 2).len(), 2, "Bob sees both");
    assert_eq!(
        audit_actions(&mut t.store).pop().unwrap(),
        (
            "world.place_objects".to_owned(),
            Some(format!("{note}; 2 placed, 5 refused"))
        )
    );
    assert_eq!(t.store.objects().list(t.hub).unwrap().len(), 2);

    // Nothing to place: the row alone.
    let none = t
        .registry
        .admin_place_objects(&mut t.store, server(), t.hub, &specs[..1], None, None)
        .unwrap();
    assert_eq!((none.placed.len(), none.refused), (0, 1));
    assert!(none.events.is_empty());
    assert_eq!(
        audit_actions(&mut t.store).pop().unwrap().1.as_deref(),
        Some("0 placed, 1 refused")
    );
}

#[test]
fn objects_survive_a_restart_and_a_newcomer_is_shown_them() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trvd.db");
    let placed;
    {
        let mut t = Harness::with_store(Store::open(&path).unwrap());
        let alice = t.account("Alice");
        t.join(1, alice);
        placed = place(&mut t, 1, STATION, spot(40, 40), 2).unwrap().object;
    }
    let mut t = Harness::with_store(Store::open(&path).unwrap());
    // As stored: its entity id lived in memory only, and is drawn again when it is shown.
    let stored = ObjectView {
        entity: None,
        ..placed.clone()
    };
    assert_eq!(t.hub().objects().collect::<Vec<_>>(), [&stored]);
    let bob = t.account("Bob");
    let bob_entity = joined_entity(&t.join(5, bob), 5);
    // The newcomer is shown the object after its join.
    let shown = ObjectView {
        entity: Some(EntityId(bob_entity.0 + 1)),
        ..stored
    };
    assert_eq!(
        to(&t.registry.show_objects(SessionId(5)).unwrap(), 5),
        [WorldEvent::ObjectPlaced(shown)]
    );
    // Still occupied after the restart.
    assert_eq!(reason(t.edit(5, placed.cell, BLUE)), RejectReason::Occupied);
}

#[test]
fn an_object_is_shown_with_one_entity_id_of_the_registrys_counter() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    let alice_entity = joined_entity(&t.join(1, alice), 1);
    let first = place(&mut t, 1, STATION, spot(40, 40), 0).unwrap().object;
    let second = place(&mut t, 1, DECO, spot(44, 40), 0).unwrap().object;

    // Drawn when a player is first shown it, from the counter the players' come from, then kept.
    let shown = first.entity.unwrap();
    assert_eq!(shown, EntityId(alice_entity.0 + 1));
    assert_eq!(t.registry.object_entity(t.hub, first.id), Some(shown));
    assert_eq!(t.hub().object(first.id).unwrap().entity, Some(shown));
    assert_eq!(second.entity, Some(EntityId(shown.0 + 1)));
    // None for an object the world does not hold, or a world not loaded.
    assert_eq!(t.registry.object_entity(t.hub, ObjectId(9_999)), None);
    assert_eq!(t.registry.object_entity(WorldId(404), first.id), None);

    // Its removal carries the id it was shown with, and the id goes with it.
    let removed = t
        .registry
        .remove_object(&mut t.store, SessionId(1), first.cell, Instant::now())
        .unwrap();
    assert_eq!(
        to(&removed.events, 1),
        [WorldEvent::ObjectRemoved {
            id: first.id,
            cell: first.cell,
            entity: Some(shown)
        }]
    );
    assert_eq!(t.registry.object_entity(t.hub, first.id), None);
    // An object placed while nobody is in the world is shown to nobody and draws no id; one
    // never shown carries none when it goes.
    t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    let unseen = t
        .registry
        .admin_place_objects(
            &mut t.store,
            server(),
            t.hub,
            &[spec(DECO, spot(48, 40), 0)],
            None,
            None,
        )
        .unwrap();
    assert!(unseen.events.is_empty());
    let unseen = unseen.placed[0].clone();
    assert_eq!(unseen.entity, None);
    t.join(3, alice);
    let removed = t
        .registry
        .admin_remove_objects(&mut t.store, server(), t.hub, &[unseen.id], None)
        .unwrap();
    assert_eq!(
        to(&removed.events, 3),
        [WorldEvent::ObjectRemoved {
            id: unseen.id,
            cell: unseen.cell,
            entity: None
        }]
    );
}

#[test]
fn an_admin_reset_takes_the_objects_away() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    let placed = place(&mut t, 1, STATION, spot(40, 40), 0).unwrap().object;
    t.edit(1, spot(41, 40), BLUE).unwrap();
    let outcome = t
        .registry
        .admin_reset(&mut t.store, admin(), t.hub)
        .unwrap();
    assert_eq!(outcome.removed_objects, 1);
    assert!(placed.entity.is_some(), "shown when placed");
    assert!(to(&outcome.events, 1).contains(&WorldEvent::ObjectRemoved {
        id: placed.id,
        cell: placed.cell,
        entity: placed.entity
    }));
    assert_eq!(t.hub().object_count(), 0);
    assert!(t.store.objects().list(t.hub).unwrap().is_empty());
}

/// A hub whose setup holds one station and, on the station's cell, a plant: the station stands
/// from its first load, and anew after a reset, for the player in it too.
#[test]
fn a_worlds_initial_objects_stand_again_after_a_reset() {
    let content = content();
    let flat = flat_worlds(&content.blocks);
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        let object = |path: &str| ObjectSpec {
            path: path.to_owned(),
            cell: spot(40, 40),
            rotation: 0,
        };
        setup.initial_objects = vec![object(STATION), object(DECO)];
        Ok(setup)
    });
    let mut t = Harness::with_factory(Store::open_in_memory().unwrap(), content, factory);
    let station = |t: &mut Harness| t.store.objects().list(t.hub).unwrap()[0].path.clone();
    assert_eq!(t.hub().object_count(), 1);
    assert_eq!(station(&mut t), STATION);
    let alice = t.account("Alice");
    t.join(1, alice);
    let outcome = t
        .registry
        .admin_reset(&mut t.store, admin(), t.hub)
        .unwrap();
    assert_eq!(outcome.removed_objects, 1);
    assert_eq!(t.hub().object_count(), 1);
    assert_eq!(station(&mut t), STATION);
    let shown = to(&outcome.events, 1);
    assert!(
        shown
            .iter()
            .any(|event| matches!(event, WorldEvent::ObjectPlaced(_))),
        "{shown:?}"
    );
}

/// A world's initial object whose content now faces another way is turned in place at the next
/// load, its id kept (a kit object's facing, `libretrv_content::blueprint::anchor_object_turns`);
/// one whose content now stands lower in its column moves there, not left standing twice (a
/// shrine's stations, once raised over their floor).
#[test]
fn an_initial_object_turns_and_moves_in_its_column_with_its_content() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trvd.db");
    let open = |rotation: u8, lower: i32| {
        let content = content();
        let flat = flat_worlds(&content.blocks);
        let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
            let mut setup = flat.setup(spec)?;
            let path = STATION.to_owned();
            let cell = spot(40, 40);
            let cell = BlockPos::new(cell.x, cell.y + 1 - lower, cell.z);
            setup.initial_objects = vec![ObjectSpec {
                path,
                cell,
                rotation,
            }];
            Ok(setup)
        });
        Harness::with_factory(Store::open(&path).unwrap(), content, factory)
    };
    let stored = |t: &mut Harness| t.store.objects().list(t.hub).unwrap();
    let first = stored(&mut open(0, 0));
    let mut t = open(2, 0);
    let now = stored(&mut t);
    assert_eq!(now.len(), 1);
    assert_eq!((now[0].id, now[0].rotation), (first[0].id, 2));
    assert_eq!(t.hub().objects().next().unwrap().rotation, 2);
    drop(t);
    let mut t = open(2, 1);
    let now = stored(&mut t);
    assert_eq!(now.len(), 1, "{now:?}");
    assert_eq!(now[0].pos, spot(40, 40).to_array());
    assert_eq!(t.hub().objects().count(), 1);
}

/// The tutorial village's NPCs as placed objects: the chicken, a `wanderer`, walks about where it
/// was placed, told as a mob's starts and stops to the player who holds its column, never farther
/// than the brain's radius; the rooster, `immobile`, stands and is told nothing.
#[test]
fn the_tutorial_villages_wanderers_walk_and_idlers_stand() {
    use libretrv_content::tables::NpcBrains;
    use libretrv_world::mobs::WANDER_RADIUS;
    const CHICKEN: &str = "npc/tutorial/chicken_wanderer_01";
    const ROOSTER: &str = "npc/tutorial/rooster_immobile_01";
    let mut content = std::sync::Arc::unwrap_or_clone(content());
    let brains = [(CHICKEN, "wanderer"), (ROOSTER, "immobile")];
    content.npc_brains = std::sync::Arc::new(NpcBrains::from_brains(brains));
    let content = std::sync::Arc::new(content);
    let flat = flat_worlds(&content.blocks);
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        setup.initial_objects = vec![spec_of(CHICKEN, 40), spec_of(ROOSTER, 44)];
        Ok(setup)
    });
    fn spec_of(path: &str, x: i32) -> ObjectSpec {
        spec(path, spot(x, 40), 0)
    }
    let mut t = Harness::with_factory(Store::open_in_memory().unwrap(), content, factory);
    let alice = t.account("Alice");
    t.join(1, alice);
    let entity_of = |t: &Harness, path: &str| {
        let object = t.hub().objects().find(|object| object.path == path);
        object.and_then(|object| object.entity).unwrap()
    };
    let shown = t.registry.show_objects(SessionId(1)).unwrap();
    assert_eq!(
        to(&shown, 1).len(),
        2,
        "the two NPCs at home, no walk told yet"
    );
    let (chicken, rooster) = (entity_of(&t, CHICKEN), entity_of(&t, ROOSTER));

    let start = Instant::now();
    let mut told = Vec::new();
    for tick in 1..=1500 {
        let now = start + std::time::Duration::from_millis(40 * tick);
        told.extend(to(&t.registry.tick(now), 1));
    }
    let moved = |of: EntityId| {
        let mut starts = 0;
        let mut stops = Vec::new();
        for event in &told {
            match event {
                WorldEvent::MobSteered { mob, velocity, .. } if *mob == of => {
                    assert!(velocity[0].hypot(velocity[2]) > 2.0);
                    starts += 1;
                }
                WorldEvent::MobMoved { mob, position, .. } if *mob == of => stops.push(*position),
                WorldEvent::MobTurned { mob, .. } if *mob == of => {}
                _ => {}
            }
        }
        (starts, stops)
    };
    let (starts, stops) = moved(chicken);
    assert!(starts >= 2, "the chicken walked {starts} times in 60 s");
    assert!(stops.len() + 1 >= starts);
    let home = [40.5, (SURFACE + 1) as f32, 40.5];
    for at in &stops {
        let away = (at[0] - home[0]).hypot(at[2] - home[2]);
        assert!(away <= WANDER_RADIUS + 1e-3, "{at:?} is {away} from home");
        assert_eq!(at[1], home[1]);
    }
    let rooster_told = told.iter().any(|event| {
        matches!(event, WorldEvent::MobSteered { mob, .. } | WorldEvent::MobMoved { mob, .. }
            | WorldEvent::MobTurned { mob, .. } if *mob == rooster)
    });
    assert!(!rooster_told);
}

/// The hub entry's creatures that walk (`InstanceConfig::entry_walkers`): each walks from where it
/// stands at the hub's speed, every walk told to every player present, and a player who joins later
/// is told where one stands away from home.
#[test]
fn the_entrys_wanderers_walk_at_the_hubs_speed_and_a_newcomer_is_told_where() {
    use libretrv_world::mobs::WANDER_RADIUS;
    use libretrv_world::npcs::HUB_WALK_SPEED;
    let penguin = EntityId(9_000_001);
    let home = [40.5, (SURFACE + 1) as f32, 40.5];
    let content = content();
    let flat = flat_worlds(&content.blocks);
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        setup.config.entry_walkers = vec![(penguin, home)];
        Ok(setup)
    });
    let mut t = Harness::with_factory(Store::open_in_memory().unwrap(), content, factory);
    let alice = t.account("Alice");
    t.join(1, alice);
    let start = Instant::now();
    let (mut walks, mut last) = (0, None);
    // Ticks until a second walk has ended, the penguin then standing where it ended.
    for tick in 1..=1500 {
        let now = start + std::time::Duration::from_millis(40 * tick);
        let mut stopped = false;
        for event in to(&t.registry.tick(now), 1) {
            match event {
                WorldEvent::MobSteered { mob, velocity, .. } if mob == penguin => {
                    let speed = velocity[0].hypot(velocity[2]);
                    assert!((speed - HUB_WALK_SPEED).abs() < 1e-3, "{speed}");
                    walks += 1;
                }
                WorldEvent::MobMoved { mob, position, .. } if mob == penguin => {
                    let away = (position[0] - home[0]).hypot(position[2] - home[2]);
                    assert!(
                        away <= WANDER_RADIUS + 1e-3,
                        "{position:?} is {away} from home"
                    );
                    (last, stopped) = (Some(position), true);
                }
                _ => {}
            }
        }
        if walks >= 2 && stopped && last.is_some_and(|at| at != home) {
            break;
        }
    }
    assert!(walks >= 2, "the penguin walked {walks} times in 60 s");
    let last = last.expect("a walk ended");
    let bob = t.account("Bob");
    t.join(2, bob);
    let shown = to(&t.registry.show_objects(SessionId(2)).unwrap(), 2);
    let told = shown.iter().find_map(|event| match event {
        WorldEvent::MobMoved { mob, position, .. } if *mob == penguin => Some(*position),
        _ => None,
    });
    assert_eq!(told, Some(last));
}
