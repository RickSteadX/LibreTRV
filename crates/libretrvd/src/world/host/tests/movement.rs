//! Movement: the interest radius, teleports, facing, velocities and transforms.

use super::*;

/// The messages of `messages` that are no `SetVelocity`.
fn without_velocity(messages: Vec<RawMessage>) -> Vec<RawMessage> {
    messages
        .into_iter()
        .filter(|message| set_velocity_of(message).is_none())
        .collect()
}

#[test]
fn players_move_within_interest() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, direct) = f.join(1, alice, 41);
    assert!(direct.is_empty(), "alone in the hub");
    let (mut to_bob, direct) = f.join(2, bob, 42);
    // Bob is shown Alice on the hub's spawn, as WORLD_PLAYER_FULL_DATA with her class: a fresh
    // account's, the adventurer, 9 on the wire.
    assert_eq!(direct.len(), 1);
    assert_eq!(
        reading::parse_player_full_data(&direct[0]),
        Some(reading::ShownPlayer {
            entity: 41,
            position: Some(f.spawn),
            yaw: Some(0.0),
            class: Some(9),
        })
    );
    // Alice is told about Bob through her outbox.
    let told = drain(&mut to_alice);
    assert_eq!(told.len(), 1);
    assert_eq!(
        reading::parse_player_full_data(&told[0]).unwrap().entity,
        42
    );

    // Bob moves within the radius: Alice gets his velocity, then his transform with it.
    f.step(2, [3.0, 0.0, -1.0]);
    let moved = drain(&mut to_alice);
    assert_eq!(moved.len(), 2);
    assert_eq!(set_velocity_of(&moved[0]), Some((42, [1.0, 0.0, -1.0])));
    assert_eq!(moved[1].type_id, wire::WorldEntityUpdate::TYPE_ID);
    let (entity, at, velocity) = reading::parse_transform_update(&moved[1]).unwrap();
    assert_eq!((entity, velocity), (42, Some([1.0, 0.0, -1.0])));
    assert_eq!(at, [f.spawn[0] + 3.0, f.spawn[1], f.spawn[2] - 1.0]);
    assert!(drain(&mut to_bob).is_empty(), "nothing back to the mover");

    // Bob walks far away: Alice gets the last update (his transform; his velocity did not
    // change), then nothing.
    f.step(2, [190.0, 0.0, 0.0]);
    assert_eq!(drain(&mut to_alice).len(), 1);
    f.step(2, [191.0, 0.0, 0.0]);
    assert!(drain(&mut to_alice).is_empty(), "out of range");
    // Alice moves meanwhile; Bob, out of range, hears nothing.
    f.step(1, [1.0, 0.0, 1.0]);
    assert!(drain(&mut to_bob).is_empty());
    // Bob comes back: Alice sees him, and Bob catches up on where Alice stands.
    f.step(2, [2.0, 0.0, 2.0]);
    assert_eq!(
        reading::parse_transform_update(&without_velocity(drain(&mut to_alice))[0])
            .unwrap()
            .0,
        42
    );
    let caught_up = drain(&mut to_bob);
    assert_eq!(
        reading::parse_transform_update(&caught_up[0]),
        Some((41, [f.spawn[0] + 1.0, f.spawn[1], f.spawn[2] + 1.0], None))
    );

    // A position outside the world is refused and reaches no one.
    f.moved(1, [f32::NAN, 0.0, 0.0]);
    f.moved(1, [1e9, 0.0, 0.0]);
    assert!(drain(&mut to_bob).is_empty());

    // Bob leaves: Alice is told with WORLD_PLAYER_REMOVED.
    f.host.leave(&mut f.store, SessionId(2));
    let left = drain(&mut to_alice);
    assert_eq!(left.len(), 1);
    assert_eq!(reading::parse_player_removed(&left[0]), Some(42));
}

#[test]
fn teleport_sends_entry_set() {
    // An admin's world.tp far out while streaming is held after the join: TELEPORT_BURST columns
    // around the destination, those the way she looks (+x) first, queued at once.
    let mut f = Fixture::streaming(MapStreamSettings::default());
    f.host.set_stream_pacing(StreamPacing::OFFICIAL);
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    let mut map = f.maps.remove(&1).unwrap();
    f.step(1, [0.0, 0.0, 0.0]);
    assert!(
        streamed(drain_frames(&mut map)).is_empty(),
        "held after the join"
    );
    f.host.face(SessionId(1), std::f32::consts::FRAC_PI_2);
    let to = [2_000.5, 41.0, -300.5];
    assert!(f.host.teleport(alice, to));
    let frames = drain_frames(&mut map);
    assert_eq!(frames.len(), 1, "one frame");
    let burst = streamed(
        frames[0]
            .iter()
            .map(|column| vec![column.clone()])
            .collect(),
    );
    let here = libretrv_world::column_origin(2_000, -301);
    assert_eq!(burst.len(), libretrv_world::stream::TELEPORT_BURST);
    let ahead = |dx: i32, dz: i32| burst.contains(&(here[0] + 16 * dx, here[1] + 16 * dz));
    assert!(
        ahead(11, 0) && ahead(8, 3) && ahead(8, -3),
        "the way she looks"
    );
    assert!(ahead(-3, 0) && ahead(0, 3) && ahead(0, -3), "close by");
    assert!(!ahead(-6, 0) && !ahead(0, 8), "behind and aside later");
    // A position the client sent before it took the TeleportTo forgets none of them, and nothing
    // more streams there until the pacing allows.
    f.step(1, [-20.0, 0.0, 0.0]);
    assert!(streamed(drain_frames(&mut map)).is_empty());
    let instance = f.host.registry().instance(f.hub).unwrap();
    for &(x, z) in &burst {
        let cell = BlockPos::new(x, 41, z);
        assert!(instance.has_column(SessionId(1), cell), "{x} {z}");
    }
}

#[test]
fn kept_facing_sent_once() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    let yaw_of = |message: &RawMessage| {
        reading::parse_transform_yaw(message.field(1).unwrap().value.as_bytes().unwrap())
    };
    // The first update tells the facing trvd holds, the default until a SetInput.
    f.step(1, [1.0, 0.0, 1.0]);
    assert_eq!(yaw_of(&without_velocity(drain(&mut to_bob))[0]), Some(0.0));
    // Alice turns: the next update carries the new facing, the one after it none.
    f.host.face(SessionId(1), 1.25);
    f.step(1, [2.0, 0.0, 2.0]);
    let turned = yaw_of(&without_velocity(drain(&mut to_bob))[0]).unwrap();
    assert!((turned - 1.25).abs() < 1e-5, "{turned}");
    f.step(1, [3.0, 0.0, 3.0]);
    assert_eq!(yaw_of(&without_velocity(drain(&mut to_bob))[0]), None);
    assert_eq!(
        f.host.current_rotation(SessionId(1)).map(|r| r.yaw),
        Some(1.25)
    );
    // Not a number, or a player not in a world: nothing kept, nothing sent.
    f.host.face(SessionId(1), f32::NAN);
    f.host.face(SessionId(9), 2.0);
    assert_eq!(
        f.host.current_rotation(SessionId(1)).map(|r| r.yaw),
        Some(1.25)
    );
    assert!(drain(&mut to_bob).is_empty());
}

#[test]
fn drops_implausible_velocity() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (_to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    // A valid position with a velocity that is not finite or too fast: Alice gets the
    // position alone.
    let spawn = f.spawn;
    let at = |step: f32| [spawn[0] + step, spawn[1], spawn[2]];
    let bad = [
        [f32::NAN, 0.0, 0.0],
        [0.0, f32::INFINITY, 0.0],
        [-1e38, 0.0, 0.0],
        [MAX_SPEED, 1.0, 0.0],
    ];
    for (step, velocity) in bad.into_iter().enumerate() {
        f.moved_at(2, at(step as f32 + 1.0), velocity);
        // No SetVelocity either.
        let moved = drain(&mut to_alice);
        assert_eq!(moved.len(), 1, "{velocity:?}");
        let (entity, _, sent) = reading::parse_transform_update(&moved[0]).unwrap();
        assert_eq!((entity, sent), (42, None), "{velocity:?}");
    }
    // A fall as fast as S1's goes along.
    f.moved_at(2, at(9.0), [0.0, -24.5, 0.0]);
    let moved = drain(&mut to_alice);
    assert_eq!(set_velocity_of(&moved[0]), Some((42, [0.0, -24.5, 0.0])));
    assert_eq!(
        reading::parse_transform_update(&moved[1]).unwrap().2,
        Some([0.0, -24.5, 0.0])
    );
}

#[test]
fn new_velocity_relayed() {
    let mut f = Fixture::new();
    let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (_to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    let spawn = f.spawn;
    let at = |x: f32| [spawn[0] + x, spawn[1], spawn[2]];
    // Bob walks: SetVelocity before the transform, in one frame (the official
    // relay).
    f.moved_at(2, at(1.0), [4.0, 0.0, 0.0]);
    let frames = drain_frames(&mut to_alice);
    assert_eq!(frames.len(), 1);
    assert_eq!(set_velocity_of(&frames[0][0]), Some((42, [4.0, 0.0, 0.0])));
    assert_eq!(frames[0].len(), 2);
    // Then only once it is more than 1 block a second from the one told (the client authority's
    // rule, FUN_1408fa410): not at the same velocity nor 0.9 off, but 1.1 off.
    f.moved_at(2, at(2.0), [4.0, 0.0, 0.0]);
    f.moved_at(2, at(3.0), [4.9, 0.0, 0.0]);
    let within: Vec<_> = drain(&mut to_alice)
        .iter()
        .filter_map(set_velocity_of)
        .collect();
    assert!(within.is_empty(), "{within:?}");
    f.moved_at(2, at(4.0), [5.1, 0.0, 0.0]);
    let past: Vec<_> = drain(&mut to_alice)
        .iter()
        .filter_map(set_velocity_of)
        .collect();
    assert_eq!(past, [(42, [5.1, 0.0, 0.0])]);
    // Without a deadband (`network.velocity_deadband: 0`) it goes with every update.
    f.host.set_relaying(Relaying {
        velocity_deadband: None,
        ..Relaying::default()
    });
    f.moved_at(2, at(5.0), [5.1, 0.0, 0.0]);
    let again: Vec<_> = drain(&mut to_alice)
        .iter()
        .filter_map(set_velocity_of)
        .collect();
    assert_eq!(again, [(42, [5.1, 0.0, 0.0])], "refreshed");
    f.host.set_relaying(Relaying::default());
    f.moved_at(2, at(1.0), [4.0, 0.0, 0.0]);
    drain(&mut to_alice);
    // Carol comes: after the players present, the velocity Bob walks at; Alice stands.
    let (mut to_carol, direct) = f.join(3, carol, 43);
    let velocities: Vec<_> = direct.iter().filter_map(set_velocity_of).collect();
    assert_eq!(velocities, [(42, [4.0, 0.0, 0.0])]);
    assert_eq!(
        set_velocity_of(direct.last().unwrap()),
        velocities.first().copied()
    );
    // She walks out of range and back: the catch-up of Bob carries it too.
    f.moved_at(3, at(190.0), [0.0; 3]);
    drain(&mut to_carol);
    f.moved_at(3, at(-1.0), [0.0; 3]);
    let caught_up = drain(&mut to_carol);
    assert!(
        caught_up
            .iter()
            .any(|message| set_velocity_of(message) == Some((42, [4.0, 0.0, 0.0]))),
        "{} messages",
        caught_up.len()
    );
    // Bob stops: SetVelocity 0, reliably, so that no one sees him run on the spot.
    drain(&mut to_alice);
    f.moved_at(2, at(3.0), [0.0; 3]);
    let stopped = drain(&mut to_alice);
    assert_eq!(set_velocity_of(&stopped[0]), Some((42, [0.0; 3])));
}

#[test]
fn transform_sent_each_second() {
    let mut f = Fixture::new();
    f.host.set_transform_period(TRANSFORM_PERIOD);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (_to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    let spawn = f.spawn;
    let at = |x: f32| [spawn[0] + x, spawn[1], spawn[2]];
    let transforms = |messages: &[RawMessage]| {
        messages
            .iter()
            .filter(|message| reading::parse_transform_update(message).is_some())
            .count()
    };
    // The first update: its velocity and its transform.
    f.moved_at(2, at(1.0), [4.0, 0.0, 0.0]);
    let first = drain(&mut to_alice);
    assert_eq!((first.len(), transforms(&first)), (2, 1));
    // Walking on at the same velocity, within the period and within MAX_DRIFT of where Alice's
    // client carries Bob (the test's ticks take no time): nothing, the client carries him on.
    for step in 1..5 {
        f.moved_at(2, at(1.0 + step as f32 * 0.2), [4.0, 0.0, 0.0]);
    }
    let walked = drain(&mut to_alice);
    assert_eq!((walked.len(), transforms(&walked)), (0, 0));
    // A new velocity alone: SetVelocity without a transform.
    f.moved_at(2, at(1.9), [0.0, 0.0, 4.0]);
    let turned = drain(&mut to_alice);
    assert_eq!((turned.len(), transforms(&turned)), (1, 0));
    assert_eq!(set_velocity_of(&turned[0]), Some((42, [0.0, 0.0, 4.0])));
    // Far from where Alice's client has him (a teleport): the transform at once, his velocity
    // told already.
    f.moved_at(2, at(9.0), [0.0, 0.0, 4.0]);
    let jumped = drain(&mut to_alice);
    assert_eq!((jumped.len(), transforms(&jumped)), (1, 1), "its transform");
    // The stop: its SetVelocity 0 and the transform of where Bob stands, reliably.
    f.moved_at(2, at(9.2), [0.0; 3]);
    let stop = drain_frames(&mut to_alice);
    assert_eq!(stop.len(), 1);
    assert_eq!(set_velocity_of(&stop[0][0]), Some((42, [0.0; 3])));
    let (_, where_, _) = reading::parse_transform_update(&stop[0][1]).unwrap();
    assert_eq!(where_, at(9.2));
}
