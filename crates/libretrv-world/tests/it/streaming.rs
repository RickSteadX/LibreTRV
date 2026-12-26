//! Map streaming as the registry decides it: the columns each player of a hub made of map columns
//! holds, and those due as it moves. Also those that go again after a protection switch, the
//! entry's variant checked at the join, and the placed objects that follow their columns. The
//! columns are the made-up ones of `columns.rs`; nothing comes from a capture.

use std::collections::HashSet;
use std::sync::Arc;

use libretrv_content::tables::{PlaceableItem, PlaceableItems, PlacementMaterial};
use libretrv_store::{Store, WorldKind};
use libretrv_world::stream::{StreamSettings, column_distance};
use libretrv_world::{
    BlockPos, EntityId, InstanceConfig, ObjectCatalog, ObjectSpec, ObjectView, Outgoing,
    PlayerSeed, Position, Rotation, SKY_LIGHT, SessionId, WorldContent, WorldEvent, WorldFactory,
    WorldSpec,
};

use crate::columns::{ENTRY, decoded, terrain};
use crate::common::*;

/// A hub made of the made-up columns, streamed as `stream` says; with `views` false it keeps no
/// column views.
fn harness(stream: Option<StreamSettings>, views: bool) -> Harness {
    harness_of(content(), stream, views)
}

fn harness_of(content: Arc<WorldContent>, stream: Option<StreamSettings>, views: bool) -> Harness {
    let terrain = terrain();
    let flat = flat_worlds(&content.blocks);
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        if spec.kind == WorldKind::Hub {
            setup.generator = Box::new(terrain.clone());
            setup.config.stream = stream;
            setup.config.column_views = views;
        }
        Ok(setup)
    });
    Harness::with_factory(Store::open_in_memory().unwrap(), content, factory)
}

fn streaming(radius: u32) -> Harness {
    harness(Some(StreamSettings { radius }), true)
}

/// What `events` send `session`, every event addressed to it: the columns due in order, the
/// variant of each batch (whether open) and the placed objects shown.
#[derive(Debug, Default)]
struct Sent {
    due: Vec<[i32; 2]>,
    open: Vec<bool>,
    objects: Vec<ObjectView>,
}

fn sent(events: &[Outgoing], session: u64) -> Sent {
    assert!(
        events.iter().all(|event| event.to == SessionId(session)),
        "{events:?}"
    );
    let mut sent = Sent::default();
    for event in events {
        match &event.event {
            WorldEvent::ColumnsDue { origins, open } => {
                assert!(!origins.is_empty(), "no empty batch");
                sent.due.extend(origins);
                sent.open.push(*open);
            }
            WorldEvent::ObjectPlaced(object) => sent.objects.push(object.clone()),
            other => panic!("not a streaming event: {other:?}"),
        }
    }
    sent
}

/// `session`'s player moved to `(dx, dz)` from the spawn and stands there, looking along +z.
fn step(t: &mut Harness, session: u64, dx: f32, dz: f32) {
    go(t, session, [dx, dz], 0.0, [0.0; 3]);
}

/// `session`'s player moved to `at` from the spawn, looking along `yaw` and going at `velocity`.
fn go(t: &mut Harness, session: u64, [dx, dz]: [f32; 2], yaw: f32, velocity: [f32; 3]) {
    let spawn = t.hub().spawn();
    t.registry
        .move_player(
            SessionId(session),
            Position::new(spawn.x + dx, spawn.y, spawn.z + dz),
            Rotation::new(yaw, 0.0),
            velocity,
        )
        .unwrap();
}

/// Streams to `session` in batches of `budget` until nothing more is due; every column sent.
fn stream_all(t: &mut Harness, session: u64, budget: usize) -> Vec<[i32; 2]> {
    let mut all = Vec::new();
    for _ in 0..64 {
        let batch = sent(&t.registry.columns_due(SessionId(session), budget), session);
        if batch.due.is_empty() {
            return all;
        }
        assert!(batch.due.len() <= budget);
        all.extend(batch.due);
    }
    panic!("streaming never settled");
}

/// A block cell above the made-up ground (top at 20) in the column at `origin`.
fn cell_in(origin: [i32; 2]) -> BlockPos {
    BlockPos::new(origin[0] + 4, 21, origin[1] + 4)
}

#[test]
fn columns_stream_nearest_first() {
    let mut t = streaming(32);
    let alice = t.account("Alice");
    t.join(1, alice);
    // The spawn stands in the entry's column (32, 32), and the entry's columns are held.
    let hub = t.hub();
    for origin in ENTRY {
        assert!(hub.has_column(SessionId(1), cell_in(origin)));
    }
    assert!(!hub.has_column(SessionId(1), cell_in([16, 16])));
    // No budget: nothing goes, and streaming stays unsettled.
    assert!(t.registry.columns_due(SessionId(1), 0).is_empty());
    let first = sent(&t.registry.columns_due(SessionId(1), 4), 1);
    assert_eq!(first.due, [[16, 32], [32, 16], [16, 16], [16, 48]]);
    assert_eq!(first.open, [false], "protection on");
    assert!(first.objects.is_empty());
    // The rest, until every column within the radius is held: the circle of two columns holds
    // 13, the entry's 4 among them.
    let mut all = first.due;
    all.extend(stream_all(&mut t, 1, 4));
    let distinct: HashSet<[i32; 2]> = all.iter().copied().collect();
    assert_eq!(all.len(), 13 - ENTRY.len());
    assert_eq!(distinct.len(), all.len(), "no column twice");
    let here = [32, 32];
    assert!(all.iter().all(|&c| column_distance(c, here) <= 32));
    assert!(all.iter().all(|c| !ENTRY.contains(c)));
    assert!(
        all.windows(2)
            .all(|w| column_distance(w[0], here) <= column_distance(w[1], here)),
        "nearest first"
    );
    assert!(t.hub().has_column(SessionId(1), cell_in([16, 16])));
    // Settled: standing in the same column sends nothing more.
    step(&mut t, 1, 3.0, -2.0);
    assert!(t.registry.columns_due(SessionId(1), 16).is_empty());
    // A step into the next column east brings the circle's new part, nearest first, and the
    // columns that left it are forgotten.
    step(&mut t, 1, 16.0, 0.0);
    let east = sent(&t.registry.columns_due(SessionId(1), 16), 1);
    assert_eq!(east.due, [[64, 16], [64, 48], [48, 0], [48, 64], [80, 32]]);
    assert!(t.registry.columns_due(SessionId(1), 16).is_empty());
    let hub = t.hub();
    assert!(!hub.has_column(SessionId(1), cell_in([16, 16])));
    assert!(!hub.has_column(SessionId(1), cell_in([0, 32])));
    assert!(hub.has_column(SessionId(1), cell_in([16, 32])));
}

#[test]
fn columns_stream_the_way_a_player_looks_and_goes() {
    use std::f32::consts::{FRAC_PI_2, PI};
    // How far east and north of the player each column of a batch past the close ones lies.
    let batch = |yaw: f32, velocity: [f32; 3]| -> Vec<[i32; 2]> {
        let mut t = streaming(192);
        let alice = t.account("Alice");
        t.join(1, alice);
        // Away from the hub's bounds and the entry, standing until the close columns are there.
        go(&mut t, 1, [0.0, 0.0], yaw, velocity);
        let close = sent(&t.registry.columns_due(SessionId(1), 29), 1);
        let far = sent(&t.registry.columns_due(SessionId(1), 25), 1);
        let away = |due: &[[i32; 2]]| -> Vec<[i32; 2]> {
            (due.iter().map(|[x, z]| [(x - 32) / 16, (z - 32) / 16])).collect()
        };
        assert!(
            away(&close.due)
                .iter()
                .filter(|[x, z]| x * x + z * z <= 9)
                .count()
                >= 29 - ENTRY.len(),
            "the ground close by first, all round"
        );
        away(&far.due)
    };
    // Standing and looking east: east of it alone.
    let east = batch(FRAC_PI_2, [0.0; 3]);
    assert!(east.iter().all(|&[x, z]| x > z.abs()), "{east:?}");
    // Running east with its back turned: both ways, before either side.
    let both = batch(FRAC_PI_2 + PI, [12.0, 0.0, 0.0]);
    assert!(both.iter().all(|&[x, z]| x.abs() > z.abs()), "{both:?}");
    assert!(both.iter().any(|&[x, _]| x > 0) && both.iter().any(|&[x, _]| x < 0));
    // A fall goes no way along the ground.
    assert_eq!(batch(FRAC_PI_2, [0.0, -40.0, 0.0]), east);
}

#[test]
fn departed_columns_resend_on_return() {
    let mut t = streaming(16);
    let alice = t.account("Alice");
    t.join(1, alice);
    // The circle of one column around (32, 32): the entry's (48, 48), a corner, is forgotten at
    // once, and (16, 32) and (32, 16) come.
    let first = stream_all(&mut t, 1, 16);
    assert_eq!(first, [[16, 32], [32, 16]]);
    assert!(!t.hub().has_column(SessionId(1), cell_in([48, 48])));
    // 192 east, to the column (224, 32): every column held so far is forgotten, without an
    // event, and the circle there comes, inside the hub's bounds (x up to 255).
    step(&mut t, 1, 192.0, 0.0);
    let far = sent(&t.registry.columns_due(SessionId(1), 16), 1);
    assert_eq!(
        far.due,
        [[224, 32], [208, 32], [224, 16], [224, 48], [240, 32]]
    );
    for origin in ENTRY.into_iter().chain(first) {
        assert!(!t.hub().has_column(SessionId(1), cell_in(origin)));
    }
    // A switch queues what it holds now; walking back forgets those before their turn, so the
    // re-send leaves them out, and streaming sends the entry's columns again.
    let hub = t.hub;
    let switch = t
        .registry
        .set_protection(&mut t.store, server(), hub, false, None)
        .unwrap();
    assert_eq!(switch.resend, [SessionId(1)]);
    step(&mut t, 1, 0.0, 0.0);
    let back = sent(&t.registry.columns_due(SessionId(1), 16), 1);
    assert_eq!(back.due, [[32, 32], [16, 32], [32, 16], [32, 48], [48, 32]]);
    assert_eq!(back.open, [true], "in the variant now in force");
    assert!(t.registry.resend_due(SessionId(1), 16).is_empty());
}

#[test]
fn protection_switch_requeues_columns() {
    let mut t = streaming(32);
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    let held: HashSet<[i32; 2]> = stream_all(&mut t, 1, 16).into_iter().chain(ENTRY).collect();
    // Bob receives no map columns: he holds every column, and is not named.
    t.registry
        .join_hub(
            &mut t.store,
            SessionId(2),
            PlayerSeed::new(bob).with_columns(false),
        )
        .unwrap();
    assert!(t.hub().has_column(SessionId(2), cell_in([160, 160])));
    assert!(t.registry.columns_due(SessionId(2), 16).is_empty());
    let hub = t.hub;
    let switch = t
        .registry
        .set_protection(&mut t.store, server(), hub, false, None)
        .unwrap();
    assert!(switch.changed);
    assert_eq!(switch.resend, [SessionId(1)]);
    // No budget, nothing; the queue stays.
    assert!(t.registry.resend_due(SessionId(1), 0).is_empty());
    let first = sent(&t.registry.resend_due(SessionId(1), 9), 1);
    assert_eq!(first.due.len(), 9);
    assert_eq!(first.open, [true]);
    assert_eq!(first.due[0], [32, 32], "its own column first");
    // Then the ring around it, by origin, before the next ring.
    assert_eq!(
        &first.due[1..9],
        [
            [16, 16],
            [16, 32],
            [16, 48],
            [32, 16],
            [32, 48],
            [48, 16],
            [48, 32],
            [48, 48]
        ]
    );
    let rest = sent(&t.registry.resend_due(SessionId(1), 16), 1);
    assert_eq!(rest.due.len(), held.len() - 9);
    assert!(t.registry.resend_due(SessionId(1), 16).is_empty());
    let again: Vec<[i32; 2]> = first.due.into_iter().chain(rest.due).collect();
    assert_eq!(again.iter().copied().collect::<HashSet<_>>(), held);
    assert_eq!(again.len(), held.len(), "each once");
    // The same switch again queues nothing; the other way queues everything again.
    let same = t
        .registry
        .set_protection(&mut t.store, server(), hub, false, None)
        .unwrap();
    assert!(same.resend.is_empty());
    assert!(t.registry.resend_due(SessionId(1), 16).is_empty());
    t.registry
        .set_protection(&mut t.store, server(), hub, true, None)
        .unwrap();
    let back = sent(&t.registry.resend_due(SessionId(1), 4), 1);
    assert_eq!(back.due[0], [32, 32]);
    assert_eq!(back.open, [false]);
}

#[test]
fn requested_held_column_goes_first() {
    let mut t = streaming(32);
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    // Before streaming, only the entry's columns are held: one of them goes again, alone.
    assert!(t.registry.column_requested(SessionId(1), [48, 48]));
    let again = sent(&t.registry.resend_due(SessionId(1), 16), 1);
    assert_eq!(again.due, [[48, 48]]);
    assert_eq!(again.open, [false], "in the variant in force");
    assert!(t.registry.resend_due(SessionId(1), 16).is_empty());
    // A column not held yet is streaming's: nothing is queued, and streaming still sends it once.
    assert!(!t.registry.column_requested(SessionId(1), [16, 16]));
    let streamed = stream_all(&mut t, 1, 16);
    assert_eq!(streamed.iter().filter(|&&c| c == [16, 16]).count(), 1);
    // Off the 16-block grid, nothing.
    assert!(!t.registry.column_requested(SessionId(1), [17, 16]));
    // During a protection switch's re-send, a request goes ahead of the queue, once.
    let hub = t.hub;
    t.registry
        .set_protection(&mut t.store, server(), hub, false, None)
        .unwrap();
    let far = [0, 32];
    assert!(t.registry.column_requested(SessionId(1), far));
    assert!(t.registry.column_requested(SessionId(1), far));
    let first = sent(&t.registry.resend_due(SessionId(1), 2), 1);
    assert_eq!(first.due, [far, [32, 32]], "the request, then the nearest");
    let mut rest = Vec::new();
    loop {
        let batch = sent(&t.registry.resend_due(SessionId(1), 16), 1);
        if batch.due.is_empty() {
            break;
        }
        rest.extend(batch.due);
    }
    assert!(!rest.contains(&far), "not twice");
    assert_eq!(rest.len() + 2, 13);
    // Bob receives no map columns, and a player in no world asks for nothing.
    t.registry
        .join_hub(
            &mut t.store,
            SessionId(2),
            PlayerSeed::new(bob).with_columns(false),
        )
        .unwrap();
    assert!(!t.registry.column_requested(SessionId(2), [32, 32]));
    assert!(!t.registry.column_requested(SessionId(9), [32, 32]));
}

#[test]
fn switch_mid_entry_resends_entry() {
    let mut t = harness(None, true);
    let hub = t.hub;
    let accounts: Vec<_> = ["Alice", "Bob"]
        .into_iter()
        .map(|name| t.account(name))
        .collect();
    let join = |t: &mut Harness, session: u64, entity: u64| {
        t.registry
            .join_hub(
                &mut t.store,
                SessionId(session),
                PlayerSeed::new(accounts[session as usize - 1]).with_entity(EntityId(entity)),
            )
            .unwrap();
    };
    // Alice's entry goes out protected, the switch turns, Bob's goes out opened.
    assert_eq!(t.registry.entry_columns(hub, EntityId(501)), Some(false));
    t.registry
        .set_protection(&mut t.store, server(), hub, false, None)
        .unwrap();
    assert_eq!(t.registry.entry_columns(hub, EntityId(502)), Some(true));
    join(&mut t, 1, 501);
    join(&mut t, 2, 502);
    // Alice gets her entry's columns again from her join, the nearest first; Bob nothing.
    let again = sent(&t.registry.resend_due(SessionId(1), 16), 1);
    assert_eq!(again.due, [[32, 32], [32, 48], [48, 32], [48, 48]]);
    assert_eq!(again.open, [true]);
    assert!(t.registry.resend_due(SessionId(2), 16).is_empty());
    // Without streaming a player holds every column.
    assert!(t.hub().has_column(SessionId(1), cell_in([160, 160])));
    assert!(t.registry.columns_due(SessionId(1), 16).is_empty());

    // A world whose terrain is not made of map columns records nothing.
    let adventure = t
        .registry
        .create_world(&mut t.store, "adventure-1", WorldKind::Adventure, None)
        .unwrap()
        .id;
    assert_eq!(t.registry.entry_columns(adventure, EntityId(503)), None);
}

#[test]
fn viewless_world_streams_nothing() {
    let mut t = harness(Some(StreamSettings::default()), false);
    let alice = t.account("Alice");
    t.join(1, alice);
    let hub = t.hub;
    assert_eq!(t.registry.entry_columns(hub, EntityId(900)), None);
    assert!(t.registry.columns_due(SessionId(1), 16).is_empty());
    assert!(t.hub().has_column(SessionId(1), cell_in([160, 160])));
    let switch = t
        .registry
        .set_protection(&mut t.store, server(), hub, false, None)
        .unwrap();
    assert!(switch.changed && switch.resend.is_empty());
    assert!(t.registry.resend_due(SessionId(1), 16).is_empty());
    // The column itself still goes out opened.
    assert!(t.hub().column([32, 32], true).unwrap().is_ok());
}

#[test]
fn placed_objects_keep_entity_id() {
    let mut t = streaming(32);
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    let hub = t.hub;
    // One object in an entry column, one out at (80, 80), beyond the radius from the spawn.
    let specs = [
        ObjectSpec {
            path: "placeable/deco/plant_01".into(),
            cell: cell_in([32, 32]),
            rotation: 0,
            tilt: 0,
        },
        ObjectSpec {
            path: "placeable/crafting/forge_interactive".into(),
            cell: cell_in([80, 80]),
            rotation: 1,
            tilt: 0,
        },
    ];
    let outcome = t
        .registry
        .admin_place_objects(&mut t.store, server(), hub, &specs, None, None)
        .unwrap();
    let placed = outcome.placed;
    assert_eq!(placed.len(), 2);
    // Alice holds the entry's column: she is shown the plant at once, its id drawn; the far
    // column is not hers yet, so nobody is shown the forge and it draws no id.
    assert!(t.hub().has_column(SessionId(1), placed[0].cell));
    assert!(!t.hub().has_column(SessionId(1), placed[1].cell));
    assert_eq!(
        sent(&outcome.events, 1).objects,
        std::slice::from_ref(&placed[0])
    );
    let plant = placed[0].entity.expect("shown when placed");
    assert_eq!(placed[1].entity, None);
    // Alice walks to (80, 80): the column streams in and the object follows it, its entity id
    // drawn when she is first shown it.
    stream_all(&mut t, 1, 16);
    step(&mut t, 1, 48.0, 48.0);
    let mut shown = Vec::new();
    loop {
        let batch = sent(&t.registry.columns_due(SessionId(1), 16), 1);
        if batch.due.is_empty() {
            break;
        }
        shown.extend(batch.objects);
    }
    assert_eq!(shown.len(), 1);
    let far = &shown[0];
    assert_eq!((far.id, far.cell), (placed[1].id, placed[1].cell));
    let entity = far.entity.expect("drawn when first shown");
    assert_eq!(entity, EntityId(plant.0 + 1));
    assert_eq!(t.hub().object(far.id).unwrap().entity, Some(entity));
    // Bob enters later: shown the objects of the columns he holds, the entry's, and the far one
    // when it streams to him, each with the id it has.
    t.join(2, bob);
    let entry = sent(&t.registry.show_objects(SessionId(2)).unwrap(), 2).objects;
    assert_eq!(entry, std::slice::from_ref(&placed[0]));
    step(&mut t, 2, 48.0, 48.0);
    let mut again = Vec::new();
    loop {
        let batch = sent(&t.registry.columns_due(SessionId(2), 16), 2);
        if batch.due.is_empty() {
            break;
        }
        again.extend(batch.objects);
    }
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].entity, Some(entity));
    // Its removal carries the id it was shown with.
    let removed = t
        .registry
        .admin_remove_objects(&mut t.store, server(), hub, &[far.id], None)
        .unwrap();
    assert!(removed.events.iter().any(|event| event.event
        == WorldEvent::ObjectRemoved {
            id: far.id,
            cell: far.cell,
            entity: Some(entity)
        }));
}

/// `session`'s player stands on the block column `(x, z)`.
fn stand(t: &mut Harness, session: u64, x: i32, z: i32) {
    let y = t.hub().spawn().y;
    t.registry
        .move_player(
            SessionId(session),
            Position::new(x as f32 + 0.5, y, z as f32 + 0.5),
            Rotation::default(),
            [0.0; 3],
        )
        .unwrap();
}

/// A hub streaming within `radius` whose one player, of entity 601, reported the draw distance
/// `draw` before it joined and stands on the block column (40, 40), in the column (32, 32).
fn reported(radius: u32, draw: u32) -> Harness {
    let mut t = streaming(radius);
    let alice = t.account("Alice");
    let hub = t.hub;
    t.registry.set_draw_distance(hub, EntityId(601), draw);
    t.registry
        .join_hub(
            &mut t.store,
            SessionId(1),
            PlayerSeed::new(alice).with_entity(EntityId(601)),
        )
        .unwrap();
    stand(&mut t, 1, 40, 40);
    t
}

#[test]
fn held_column_forgotten_after_drop() {
    // Radius 32, the circle of two columns; the client's draw distance 96 drops a column past
    // 1.15 x 96^2 = 10,598 blocks squared, origin to origin.
    let mut t = reported(32, 96);
    assert_eq!(stream_all(&mut t, 1, 16).len(), 13 - ENTRY.len());
    // 64 east, in the column (96, 32): the circle's new part comes. The column (16, 32), five
    // columns behind, stays held: the client keeps it from any column it may stand in, up to
    // 8 blocks past where it was seen.
    stand(&mut t, 1, 104, 40);
    let east = stream_all(&mut t, 1, 16);
    assert!(east.contains(&[128, 32]) && !east.contains(&[16, 32]));
    assert!(t.hub().has_column(SessionId(1), cell_in([16, 32])));
    // The column (0, 32) lies 96 blocks from the column it stands in, which the client keeps,
    // but 112 from the next one east, 8 blocks on: it is forgotten.
    assert!(!t.hub().has_column(SessionId(1), cell_in([0, 32])));
    // Back home only that one goes again.
    stand(&mut t, 1, 40, 40);
    assert_eq!(stream_all(&mut t, 1, 16), [[0, 32]]);
}

#[test]
fn draw_distance_sets_radius() {
    let reach = |origins: &[[i32; 2]]| {
        origins
            .iter()
            .map(|&origin| column_distance(origin, [32, 32]) / 16)
            .max()
    };
    // Radius 160, draw distance 32: the client's own floor of 96 holds, six columns.
    let mut t = reported(160, 32);
    let first = stream_all(&mut t, 1, 16);
    assert_eq!(reach(&first), Some(6));
    assert!(first.contains(&[128, 32]) && !first.contains(&[144, 32]));
    // 128: the ring out to eight columns comes, nothing inside it twice.
    let hub = t.hub;
    t.registry.set_draw_distance(hub, EntityId(601), 128);
    let ring = stream_all(&mut t, 1, 16);
    assert!(ring.contains(&[160, 32]) && ring.contains(&[144, 32]));
    assert!(ring.iter().all(|origin| !first.contains(origin)));
    // The rim six columns west waited for it: 112 blocks from the column east of the player's,
    // past the drop distance of 96, inside that of 128.
    assert!(!first.contains(&[-64, 32]) && ring.contains(&[-64, 32]));
    // Back to 96: the columns past its drop distance are forgotten, the others kept.
    t.registry.set_draw_distance(hub, EntityId(601), 96);
    assert!(stream_all(&mut t, 1, 16).is_empty());
    assert!(!t.hub().has_column(SessionId(1), cell_in([160, 32])));
    assert!(t.hub().has_column(SessionId(1), cell_in([112, 32])));
}

#[test]
fn refuses_oversized_stream_radius() {
    let mut config = InstanceConfig::hub();
    config.stream = Some(StreamSettings {
        radius: libretrv_world::stream::MAX_STREAM_RADIUS,
    });
    assert!(config.validate().is_ok());
    config.stream = Some(StreamSettings {
        radius: libretrv_world::stream::MAX_STREAM_RADIUS + 1,
    });
    assert!(config.validate().is_err());
}

/// A decoration of the server's goes out as its cell with its record, in the change as it is
/// placed and in its map column after, and no entity is spawned for it.
#[test]
fn decoration_travels_in_its_column() {
    const LAMP: &str = "placeable/deco/zq_lamp";
    let record = [&[0x68, LAMP.len() as u8], LAMP.as_bytes(), &[0x1E]].concat();
    let mut content = Arc::unwrap_or_clone(content());
    let items = PlaceableItems {
        items: vec![PlaceableItem {
            path: LAMP.into(),
            material: PlacementMaterial {
                block_type: 59,
                flags: 0,
                value: 0,
            },
            places: Some(LAMP.into()),
            record: record.clone(),
        }],
    };
    content.objects = ObjectCatalog::from_items(&items, &content.blocks, |_| true);
    let stream = Some(StreamSettings { radius: 32 });
    let mut t = harness_of(Arc::new(content), stream, true);
    let alice = t.account("Alice");
    t.join(1, alice);
    let (hub, cell) = (t.hub, cell_in([32, 32]));
    let spec = ObjectSpec {
        path: LAMP.into(),
        cell,
        rotation: 2,
        tilt: 1,
    };
    let placed = (t.registry)
        .admin_place_objects(&mut t.store, server(), hub, &[spec], None, None)
        .unwrap();
    let [Outgoing { event, .. }] = &placed.events[..] else {
        panic!("{:?}", placed.events);
    };
    assert!(matches!(event, WorldEvent::BlocksChanged(cells) if cells[0].pos == cell));
    assert!(t.registry.show_objects(SessionId(1)).unwrap().is_empty());

    let sent = t.hub().column([32, 32], false).unwrap().unwrap();
    let column = decoded(&sent.column);
    let shown = t.hub().cell_at(cell, false).unwrap();
    // Half a turn is the client's turn 0, faced 180 degrees.
    assert_eq!((shown.kind, shown.data), (59, 1 << 24));
    assert_eq!(shown.light, SKY_LIGHT);
    let [x, y, z] = [cell.x - 32, cell.y, cell.z - 32].map(|v| v as usize);
    assert_eq!(column.cell(x, y, z), Some(shown));
    let records = column.chunks[y / 16].records().unwrap().block_entities;
    let at = [x, y % 16, z].map(|v| v as i32);
    let body = records.iter().find(|entity| entity.pos == at);
    assert_eq!(body.map(|entity| &entity.body), Some(&record));
}
