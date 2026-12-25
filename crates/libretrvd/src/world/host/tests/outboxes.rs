//! An outbox's bounds and waits, and a lane's drop counts.

use super::*;

/// An outbox is bounded in messages and in bytes and closes on what must not be missed, and the
/// ticks in flight are bounded per session.
#[test]
fn outbox_bounded_closes_on_critical() {
    let (outbox, mut reader) = outbox();
    let tick = protocol::transform_update(1, [0.0; 3], Some([0.0; 3]), None);
    let mut queued = 0;
    while outbox.push(tick.clone(), Delivery::Lossy) == Pushed::Queued {
        queued += 1;
        assert!(queued <= OUTBOX_MESSAGES, "bounded in messages");
    }
    assert!(reader.queued_bytes() <= OUTBOX_BYTES, "bounded in bytes");
    assert!(!reader.fell_behind().is_cancelled(), "movement is lossy");
    assert_eq!(
        outbox.push(protocol::player_removed(2), Delivery::Reliable),
        Pushed::FellBehind
    );
    assert!(reader.fell_behind().is_cancelled());
    // Taking messages out frees their bytes.
    let before = reader.queued_bytes();
    let taken = reader.try_recv().unwrap();
    assert_eq!(reader.queued_bytes(), before - frame_len(&taken));
    drop(reader);
    assert_eq!(outbox.push(tick, Delivery::Lossy), Pushed::Gone);
    // Movement is small enough for the message bound to come first; large arrivals and class
    // changes (16 KiB here) meet the byte bound after a few dozen.
    let (outbox, reader) = super::super::outbox::outbox();
    let large = RawMessage {
        type_id: wire::WorldEntityUpdate::TYPE_ID,
        fields: vec![libretrv_codec::RawField::bytes(1, vec![0; 16 * 1024])],
    };
    let mut queued = 0;
    while outbox.push(large.clone(), Delivery::Lossy) == Pushed::Queued {
        queued += 1;
        assert!(queued <= OUTBOX_MESSAGES, "bounded in messages only");
    }
    assert_eq!(queued, OUTBOX_BYTES / large.encoded_len());
    assert!(reader.queued_bytes() <= OUTBOX_BYTES);
    assert_eq!(outbox.push(large, Delivery::Reliable), Pushed::FellBehind);
    assert!(reader.fell_behind().is_cancelled());
    let gate = TickGate::default();
    let still = update([0.0; 3]);
    let held: Vec<Tick> = (0..TICKS_IN_FLIGHT)
        .map(|_| gate.tick(SessionId(1), &still).unwrap())
        .collect();
    assert!(gate.tick(SessionId(1), &still).is_none());
    drop(held);
    assert!(gate.tick(SessionId(1), &still).is_some());
}

/// Past half an outbox, what follows waits in order; frames join up to the frame budget.
#[test]
fn half_full_outbox_waits_whole() {
    // Alice reads nothing; Bob's movement fills half her outbox, then waits.
    let fill = |f: &mut Fixture, mover: u64| {
        for step in 0..OUTBOX_MESSAGES + 8 {
            let x = (step % 32) as f32;
            f.step(mover, [x, 0.0, 0.5]);
        }
    };
    // Once she reads again, the next tick sends her what waited.
    let read_on = |f: &mut Fixture, to_alice: &mut OutboxReader| {
        assert!(!to_alice.fell_behind().is_cancelled());
        drain(to_alice);
        f.host.think(&mut f.store, Instant::now());
        drain(to_alice)
    };

    // A newcomer's arrival waits: Alice must not miss it.
    let mut f = Fixture::new();
    let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (_to_bob, _) = f.join(2, bob, 42);
    fill(&mut f, 2);
    let (_to_carol, _) = f.join(3, carol, 43);
    let told = read_on(&mut f, &mut to_alice);
    let full = wire::WorldPlayerFullData::TYPE_ID;
    assert!(told.iter().any(|m| m.type_id == full), "an arrival");

    // A departure waits: the same.
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (_to_bob, _) = f.join(2, bob, 42);
    fill(&mut f, 2);
    f.host.leave(&mut f.store, SessionId(2));
    let told = read_on(&mut f, &mut to_alice);
    assert!(told.contains(&protocol::player_removed(42)), "a departure");

    // A class change waits: the same.
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (_to_bob, _) = f.join(2, bob, 42);
    fill(&mut f, 2);
    f.host.switch_class(&mut f.store, SessionId(2), 7).unwrap();
    let told = read_on(&mut f, &mut to_alice);
    let switched = told.iter().filter_map(reading::parse_class_update);
    assert_eq!(switched.collect::<Vec<_>>(), [(42, 7)], "a class change");
    // Past half of an outbox, what follows waits. Once the client read it, it arrives joined and
    // in order. A newer move of an entity replaces the one that waited, but no lossy message that
    // is not a move (a cancel) does.
    let (outbox, mut reader) = outbox();
    let mut lane = Lane::new(outbox);
    let step = |x: f32| {
        (
            protocol::transform_update(42, [x; 3], None, None),
            Delivery::Lossy,
        )
    };
    for x in 0..=OUTBOX_MESSAGES / 2 {
        assert_eq!(lane.send(vec![step(x as f32)]), Pushed::Queued);
    }
    let (gone, left) = (protocol::player_removed(43), protocol::player_removed(44));
    let [first, second] = [1, 2].map(|counter| protocol::cancel_interaction(42, counter));
    let lossy = |message: &RawMessage| (message.clone(), Delivery::Lossy);
    let reliable = |message: &RawMessage| (message.clone(), Delivery::Reliable);
    lane.send(vec![step(1.0), reliable(&gone), lossy(&first)]);
    lane.send(vec![step(2.0), reliable(&left), lossy(&second)]);
    assert_eq!(drain_frames(&mut reader).len(), OUTBOX_MESSAGES / 2 + 1);
    lane.flush();
    let joined = vec![gone, first, step(2.0).0, left, second];
    assert_eq!(drain_frames(&mut reader), [joined]);
    // A lane joins messages in frames up to `build::MAP_FRAME_BYTES`, in order, one larger than
    // that alone.
    let cell = Cell {
        kind: 21,
        data: 0x00FF_0000,
        light: 0,
    };
    // Ten half-full chunks of 2,048 cells each: one change apiece, about 18 KB each.
    let cells = (0..10).flat_map(|chunk| {
        (0..2048).map(move |i| ([chunk * 16 + i % 16, i / 256, i / 16 % 16], cell))
    });
    let changes = build::block_changes(cells);
    assert_eq!(changes.len(), 10);
    let budget = build::MAP_FRAME_BYTES;
    let sizes = changes.iter().map(RawMessage::encoded_len);
    assert!(sizes.into_iter().all(|size| size > 4096 && size < budget));
    let (outbox, mut reader) = map_outbox();
    let mut lane = Lane::new(outbox);
    let reliable = changes.iter().map(|m| (m.clone(), Delivery::Reliable));
    assert_eq!(lane.send(reliable.collect()), Pushed::Queued);
    let framed = drain_frames(&mut reader);
    assert!(framed.len() > 1 && framed.len() < 10, "{}", framed.len());
    assert!(framed.iter().all(|frame| frame_len(frame) <= budget));
    assert_eq!(framed.concat(), changes, "nothing lost or reordered");
}

/// For `server.metrics`, a lane whose client stopped reading counts each lossy message it
/// drops, and a close once, with no drop after it.
#[test]
fn lane_counts_drops_and_close() {
    let (outbox, _reader) = outbox();
    let mut lane = Lane::new(outbox);
    // 16 KiB updates that no newer one replaces: a few dozen fill the outbox and its lane.
    let large = |delivery| {
        let fields = vec![libretrv_codec::RawField::bytes(1, vec![0; 16 * 1024])];
        let type_id = wire::WorldEntityUpdate::TYPE_ID;
        vec![(RawMessage { type_id, fields }, delivery)]
    };
    let mut waited = 0;
    while lane.send(large(Delivery::Lossy)) == Pushed::Queued {
        waited = lane.occupancy().waiting;
    }
    assert!(waited > 0);
    assert_eq!(lane.take_counts().dropped, waited + 1, "the last one too");
    assert_eq!(lane.occupancy().waiting, 0);
    while lane.send(large(Delivery::Reliable)) == Pushed::Queued {}
    assert_eq!(
        lane.flush(),
        Pushed::Queued,
        "nothing waits after the close"
    );
    let counts = lane.take_counts();
    assert_eq!((counts.dropped, counts.closed), (0, 1));
}

/// Moves that wait together reach a player in one frame, in order, ahead of anything it is sent after
/// them, and nobody is told of its own.
#[test]
fn held_moves_go_together() {
    let mut f = Fixture::far_sighted();
    let mut join = |session: u64, name: &str| {
        let account = f.account(name);
        f.join(session, account, 40 + session).0
    };
    let mut readers = [join(1, "Alice"), join(2, "Bob"), join(3, "Carol")];
    readers.iter_mut().for_each(|reader| drop(drain(reader)));
    let gate = TickGate::default();
    for session in [1, 2] {
        let at = [f.spawn[0] + session as f32, f.spawn[1], f.spawn[2]];
        let tick = gate.tick(SessionId(session), &update(at)).unwrap();
        f.host.tick_held(tick);
    }
    assert!(f.host.holds_relays());
    assert!(
        drain_frames(&mut readers[2]).is_empty(),
        "nothing before they go"
    );
    // A reliable message to Carol does not pass them.
    let gone = protocol::player_removed(99);
    f.host
        .deliver_frame(SessionId(3), vec![gone.clone()], Delivery::Reliable);
    assert!(!f.host.holds_relays());
    let frames = drain_frames(&mut readers[2]);
    assert_eq!((frames.len(), &frames[1]), (2, &vec![gone]));
    let movers = |frame: &[RawMessage]| -> Vec<Option<i128>> {
        let mut of: Vec<_> = frame
            .iter()
            .map(|message| message.field(0).and_then(|field| field.value.as_int()))
            .collect();
        of.dedup();
        of
    };
    assert_eq!(movers(&frames[0]), [Some(41), Some(42)]);
    // Alice and Bob were told of each other alone.
    let [alice, bob, _] = readers.each_mut().map(drain);
    assert_eq!(
        (movers(&alice), movers(&bob)),
        (vec![Some(42)], vec![Some(41)])
    );
}

/// A newcomer is shown a player as it is now, whatever was kept of its look for the one before.
#[test]
fn kept_look_follows_player() {
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    let shown = |f: &Fixture| {
        let view = f.host.view_of(EntityId(41)).unwrap();
        let class = f.host.classes.wire(view.class).unwrap();
        let profile = f.host.shown_profile(&view, class);
        let ids = f.host.own_ids(EntityId(41));
        let entity = f.host.entry.others_entity(&profile, &ids, alice.0).unwrap();
        let whole = protocol::player_full_data_of(41, &entity);
        (f.host.arrival_of(&view).unwrap().build().unwrap(), whole)
    };
    let (first, whole) = shown(&f);
    assert_eq!(first, whole);
    f.step(1, [3.0, 0.0, 2.0]);
    let (moved, whole) = shown(&f);
    assert_eq!(moved, whole);
    assert_ne!(moved, first);
    f.host.members.get_mut(&SessionId(1)).unwrap().weapon_hidden = 1;
    let (hidden, whole) = shown(&f);
    assert_eq!(hidden, whole);
    assert_ne!(hidden, moved);
}
