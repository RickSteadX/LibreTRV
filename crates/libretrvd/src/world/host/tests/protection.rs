//! The protection switch and the columns it sends again.

use super::*;

/// Movement ticks of `session`'s player at `at` (from the spawn) until streaming settles;
/// the columns it was sent.
fn stream_at(f: &mut Fixture, session: u64, at: [f32; 3]) -> Vec<(i32, i32)> {
    let mut got = Vec::new();
    for _ in 0..8 {
        f.step(session, at);
        let frames = drain_frames(f.maps.get_mut(&session).unwrap());
        got.extend(streamed(frames));
    }
    got
}

#[test]
fn switch_resends_held_columns() {
    let entry = plaza_entry();
    let settings = MapStreamSettings { radius: 32 };
    let mut f = Fixture::with_entry(&entry, Some(settings));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    f.join_seat(2, bob, 42, Seat::Puppet { visible: true });
    // Alice walks east, places a block there and comes back part of the way, to the column
    // (64, 64). She holds the circle of two columns around it, the plaza's (48, 64) and the
    // block's (96, 64) among them. The columns that left it are forgotten.
    stream_at(&mut f, 1, [40.0, 0.0, 0.0]);
    let placed = [105, 41, 64];
    f.host
        .build(&mut f.store, SessionId(1), place(placed), Instant::now());
    let placed_cell = {
        let changes = changed(&mut f, 1);
        assert_eq!(changes.len(), 1);
        let change = changes[0].1;
        Cell {
            kind: change.kind,
            data: change.data,
            light: change.light,
        }
    };
    stream_at(&mut f, 1, [16.0, 0.0, 0.0]);
    let held: HashSet<(i32, i32)> = libretrv_world::stream::stream_offsets(32)
        .into_iter()
        .map(|[dx, dz]| (64 + 16 * dx, 64 + 16 * dz))
        .collect();
    assert!(held.contains(&(96, 64)) && held.contains(&(48, 64)));
    assert_eq!(held.len(), 13, "the circle of two columns");
    let instance = f.host.registry().instance(f.hub).unwrap();
    let holds = |origin: (i32, i32)| {
        instance.has_column(SessionId(1), BlockPos::new(origin.0, 41, origin.1))
    };
    assert!(held.iter().all(|&origin| holds(origin)));
    assert!(!holds((128, 64)) && !holds((48, 32)), "left the circle");

    // Protection off: stored, and the nearest columns go out at once.
    let hub = f.hub;
    assert!(
        f.host
            .set_protection(&mut f.store, Actor::server(), hub, false, None)
            .unwrap()
    );
    assert!(!f.host.protection(hub));
    let map = f.maps.get_mut(&1).unwrap();
    let (first, mut edits) = columns_and_edits(drain_frames(map));
    assert_eq!(first.len(), held.len(), "all within the first batch");
    assert_eq!(first[0].0, (64, 64), "her own column first");
    // Nothing more with the next movement ticks: every one came once.
    let mut again = first;
    for _ in 0..6 {
        f.step(1, [16.0, 0.0, 0.0]);
        let (columns, more) = columns_and_edits(drain_frames(f.maps.get_mut(&1).unwrap()));
        edits.extend(more.into_iter().map(|(at, pos)| (at + again.len(), pos)));
        again.extend(columns);
    }
    let origins: Vec<(i32, i32)> = again.iter().map(|(origin, _)| *origin).collect();
    let distinct: HashSet<(i32, i32)> = origins.iter().copied().collect();
    assert_eq!(origins.len(), distinct.len(), "each once");
    assert_eq!(distinct, held);
    // In the open variant: no owner anywhere, the plaza opened.
    for (origin, message) in &again {
        assert_eq!(message, &instance_column(&f, *origin, true), "{origin:?}");
        assert!(message.field(4).is_none());
    }
    let opened = &again.iter().find(|(o, _)| *o == (48, 64)).unwrap().1;
    assert_ne!(opened, &entry[2], "the plaza opened");
    // The stored edit came again inside its column (96, 64), no block change after it.
    let east = &again.iter().find(|(o, _)| *o == (96, 64)).unwrap().1;
    assert_eq!(column_cell(east, placed), Some(placed_cell));
    assert!(edits.is_empty(), "{edits:?}");

    // Protection on again: the protected variant, the plaza column as captured.
    assert!(
        f.host
            .set_protection(&mut f.store, Actor::server(), hub, true, None)
            .unwrap()
    );
    let (back, _) = columns_and_edits(drain_frames(f.maps.get_mut(&1).unwrap()));
    // As captured, its owner included, and its field 3 in its cells, so without field 3.
    let plaza = &back.iter().find(|(o, _)| *o == (48, 64)).unwrap().1;
    assert_eq!(plaza, &instance_column(&f, (48, 64), false));
    let int = |n| plaza.field(n).and_then(|field| field.value.as_int());
    assert_eq!((int(3), int(4), int(5)), (None, Some(1), Some(1)));
    assert_eq!(
        column_cell(plaza, [53, 32, 64]),
        Some(Cell {
            kind: libretrv_world::HARD_PLAZA_KIND,
            data: 0x4000_00FF,
            light: 0
        }),
        "the override of field 3"
    );
    for _ in 0..6 {
        f.step(1, [16.0, 0.0, 0.0]);
    }
    drain_frames(f.maps.get_mut(&1).unwrap());
    // The same switch again changes nothing and sends nothing.
    assert!(
        !f.host
            .set_protection(&mut f.store, Actor::server(), hub, true, None)
            .unwrap()
    );
    f.step(1, [16.0, 0.0, 0.0]);
    assert!(drain_frames(f.maps.get_mut(&1).unwrap()).is_empty());
    let actions: Vec<String> = world_audit(&mut f.store)
        .into_iter()
        .map(|(action, note)| format!("{action}: {note}"))
        .filter(|row| row.starts_with("world.protection"))
        .collect();
    assert_eq!(
        actions,
        [
            "world.protection: protection off",
            "world.protection: protection on"
        ]
    );
}

#[test]
fn refusal_restores_generated_cell() {
    let mut f = Fixture::generated(&plaza_entry(), None);
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    // The plaza is the spawn's column (48, 64); the entry's other columns are generated, and
    // (64, 48) lies inside the hub's protected centre (x 47 to 79, z 48 to 80).
    let (x, z) = (70, 52);
    let (top, ground, air) = {
        let instance = f.host.registry().instance(f.hub).unwrap();
        let terrain = instance.column_terrain().unwrap();
        let set = terrain.set().unwrap();
        assert!(set.generates([64, 48]) && !set.generates([48, 64]));
        let top = terrain.top_solid_y(x, z).unwrap();
        let at = |y| {
            terrain
                .cell_at(libretrv_world::BlockPos::new(x, y, z))
                .unwrap()
        };
        (top, at(top), at(top + 1))
    };
    // The plaza's floor is protected, so its edge has no ground: the default layers' grass.
    assert_eq!((ground.kind, ground.data), (2, 0));
    assert_eq!(air.kind, 0);
    let now = Instant::now();
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Destroy { pos: [x, top, z] },
        now,
    );
    let cells = changed(&mut f, 1);
    assert_eq!(cells.len(), 1);
    assert_eq!(cells[0].0, [x, top, z]);
    assert_eq!(
        cell_of(&cells[0].1),
        (ground.kind, ground.data, ground.light)
    );
    // A block placed in the air above: the generated air comes back.
    f.host
        .build(&mut f.store, SessionId(1), place([x, top + 1, z]), now);
    let cells = changed(&mut f, 1);
    assert_eq!(cell_of(&cells[0].1), (air.kind, air.data, air.light));
    // The plaza's own cells come back as captured.
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Destroy { pos: [55, 40, 66] },
        now,
    );
    assert_eq!(cell_of(&changed(&mut f, 1)[0].1), (23, 0x6012_3456, 0));
    assert_eq!(
        f.host.registry().instance(f.hub).unwrap().edit_count(),
        0,
        "every edit refused"
    );
}

#[test]
fn switch_resends_generated_ground() {
    let settings = MapStreamSettings { radius: 32 };
    let mut f = Fixture::generated(&plaza_entry(), Some(settings));
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    let mut held: HashSet<(i32, i32)> = ENTRY.into_iter().collect();
    held.extend(stream_at(&mut f, 1, [0.0, 0.0, 0.0]));
    assert_eq!(
        held.len(),
        13,
        "the circle of two columns around the spawn's"
    );
    let before: HashMap<(i32, i32), RawMessage> = held
        .iter()
        .map(|&origin| (origin, instance_column(&f, origin, false)))
        .collect();
    // Protection off: every column again, the generated ones as they were, the plaza opened.
    let hub = f.hub;
    assert!(
        f.host
            .set_protection(&mut f.store, Actor::server(), hub, false, None)
            .unwrap()
    );
    let (mut again, edits) = columns_and_edits(drain_frames(f.maps.get_mut(&1).unwrap()));
    for _ in 0..4 {
        f.step(1, [0.0, 0.0, 0.0]);
        let (more, _) = columns_and_edits(drain_frames(f.maps.get_mut(&1).unwrap()));
        again.extend(more);
    }
    assert!(edits.is_empty());
    let origins: HashSet<(i32, i32)> = again.iter().map(|(origin, _)| *origin).collect();
    assert_eq!(origins, held);
    assert_eq!(again.len(), held.len(), "each once");
    for (origin, message) in &again {
        assert!(message.field(4).is_none(), "{origin:?}: no owner when open");
        if *origin == (48, 64) {
            assert_ne!(message, &before[origin], "the plaza opened");
            assert_eq!(
                column_cell(message, [50, 40, 70]).map(|cell| cell.kind),
                Some(libretrv_world::OPEN_PLAZA_KIND)
            );
        } else {
            assert_eq!(
                message, &before[origin],
                "{origin:?}: the same generated ground"
            );
            assert!(message.field(5).is_none());
        }
    }
}

#[test]
fn requested_column_resent_as_was() {
    let settings = MapStreamSettings { radius: 32 };
    let mut f = Fixture::generated(&plaza_entry(), Some(settings));
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    let held: HashSet<(i32, i32)> = stream_at(&mut f, 1, [0.0, 0.0, 0.0])
        .into_iter()
        .chain(ENTRY)
        .collect();
    assert_eq!(held.len(), 13);
    // A generated column the client says it lacks goes again at once, alone and the same.
    let gap = (32, 64);
    assert!(held.contains(&gap));
    f.host.column_requested(SessionId(1), [gap.0, gap.1]);
    let (again, edits) = columns_and_edits(drain_frames(f.maps.get_mut(&1).unwrap()));
    assert!(edits.is_empty());
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].0, gap);
    assert_eq!(again[0].1, instance_column(&f, gap, false));
    // So does the plaza's, with its owner as the switch in force has it.
    f.host.column_requested(SessionId(1), [48, 64]);
    let (plaza, _) = columns_and_edits(drain_frames(f.maps.get_mut(&1).unwrap()));
    assert_eq!(plaza.len(), 1);
    assert_eq!(plaza[0].1, instance_column(&f, (48, 64), false));
    assert!(plaza[0].1.field(4).is_some(), "protected: its owner");
    // One the player was never sent, or off the grid, sends nothing; streaming has it.
    f.host.column_requested(SessionId(1), [160, 160]);
    f.host.column_requested(SessionId(1), [17, 32]);
    assert!(drain_frames(f.maps.get_mut(&1).unwrap()).is_empty());
    // Nor does the next movement tick send any column twice.
    f.step(1, [0.0, 0.0, 0.0]);
    assert!(drain_frames(f.maps.get_mut(&1).unwrap()).is_empty());
}

#[test]
fn unstreamed_columns_resend_and_refusals_follow() {
    let entry = plaza_entry();
    let mut f = Fixture::with_entry(&entry, None);
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    // A refused edit on the plaza (the protected centre) puts its captured cell back.
    let plaza = [55, 40, 66];
    let destroy = BuildRequest::Destroy { pos: plaza };
    f.host
        .build(&mut f.store, SessionId(1), destroy.clone(), Instant::now());
    assert_eq!(cell_of(&changed(&mut f, 1)[0].1), (23, 0x6012_3456, 0));

    // Protection off: the entry's four columns come again at once, opened.
    let hub = f.hub;
    f.host
        .set_protection(&mut f.store, Actor::server(), hub, false, None)
        .unwrap();
    let (again, edits) = columns_and_edits(drain_frames(f.maps.get_mut(&1).unwrap()));
    let origins: HashSet<(i32, i32)> = again.iter().map(|(origin, _)| *origin).collect();
    assert_eq!(origins, ENTRY.into_iter().collect());
    assert!(edits.is_empty(), "no stored edits");
    assert!(again.iter().all(|(_, message)| message.field(4).is_none()));
    // The same refusal now puts the plaza back opened.
    f.host
        .build(&mut f.store, SessionId(1), destroy, Instant::now());
    assert_eq!(cell_of(&changed(&mut f, 1)[0].1), (24, 0x2012_3456, 0));
}

#[test]
fn switch_reaches_joining_player() {
    let entry = plaza_entry();
    let mut f = Fixture::with_entry(&entry, None);
    let hub = f.hub;
    // Alice's entry goes out protected, before the switch; Bob's after it, opened.
    let alice_entry = f.host.entry_map_data(hub, EntityId(41), entry.clone());
    assert_eq!(alice_entry.len(), ENTRY.len());
    assert!(alice_entry.iter().any(|message| message.field(4).is_some()));
    f.host
        .set_protection(&mut f.store, Actor::server(), hub, false, None)
        .unwrap();
    let bob_entry = f.host.entry_map_data(hub, EntityId(42), entry);
    assert!(bob_entry.iter().all(|message| message.field(4).is_none()));
    let joined = |f: &mut Fixture, session: u64, name: &str| {
        let account = f.account(name);
        let (outbox, _reader) = outbox();
        let (map, mut map_reader) = map_outbox();
        f.host
            .join(
                &mut f.store,
                Join {
                    world: hub,
                    session: SessionId(session),
                    account,
                    entity: EntityId(40 + session),
                    outbox,
                    map: Some(map),
                    seat: Seat::Client,
                    embedded: Vec::new(),
                    shown_name: None,
                    clock: None,
                    started: None,
                },
            )
            .unwrap();
        columns_and_edits(drain_frames(&mut map_reader)).0
    };
    let again = joined(&mut f, 1, "Alice");
    assert_eq!(again.len(), ENTRY.len());
    assert!(again.iter().all(|(_, message)| message.field(4).is_none()));
    assert!(joined(&mut f, 2, "Bob").is_empty());
}

#[tokio::test]
async fn busy_world_defers_entry() {
    // The hub's protection off: its entry goes opened, from the model.
    let entry = plaza_entry();
    let mut f = Fixture::with_entry(&entry, None);
    let hub = f.hub;
    f.host
        .set_protection(&mut f.store, Actor::server(), hub, false, None)
        .unwrap();
    let Fixture { store, host, .. } = f;
    let actor = crate::store_actor::StoreActor::spawn(store).unwrap();
    let handle = actor.handle();
    handle
        .start_worlds(move |_| Ok::<_, ()>((host, ())))
        .await
        .unwrap()
        .unwrap();
    // A job on the world's thread past one second: a map-data connection that waited only a
    // second would send the entry as captured, protected, and the join would send it again.
    let busy = handle.clone();
    let job = tokio::spawn(async move {
        busy.call(|_| std::thread::sleep(Duration::from_millis(1500)))
            .await
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    let started = std::time::Instant::now();
    let world = crate::store_actor::WorldHandle::from(handle);
    let sent = crate::world::mapdata::entry_map_data(&world, hub, EntityId(41), entry.clone())
        .await
        .unwrap();
    assert!(
        started.elapsed() >= Duration::from_millis(1200),
        "behind the job"
    );
    assert_eq!(sent.len(), ENTRY.len());
    assert!(
        sent.iter().all(|message| message.field(4).is_none()),
        "opened"
    );
    job.await.unwrap().unwrap();
    actor.shutdown().await;
}

#[test]
fn protect_command_switches_world() {
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    assert!(matches!(
        f.host
            .switch_command(&mut f.store, alice, WorldSwitch::Protection, None),
        Err(SwitchRefusal::NotInWorld)
    ));
    f.join(1, alice, 41);
    let name = |on: bool| (String::from("hub"), on);
    assert_eq!(
        f.host
            .switch_command(&mut f.store, alice, WorldSwitch::Protection, None)
            .unwrap(),
        name(true)
    );
    assert_eq!(
        f.host
            .switch_command(&mut f.store, alice, WorldSwitch::Protection, Some(false))
            .unwrap(),
        name(false)
    );
    // Without columns of its own the hub has nothing to send again; the switch is stored.
    assert!(!f.host.protection(f.hub));
    assert!(!f.store.worlds().get(f.hub).unwrap().unwrap().protection);
    let note = format!("protection off; asked in chat by account:{}", alice.0);
    assert!(
        world_audit(&mut f.store).contains(&("world.protection".to_owned(), note)),
        "audited as the server, naming the account"
    );
}
