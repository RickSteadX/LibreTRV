//! Allies through the registry (`trove_world::allies`): one comes beside its player, follows it
//! at its pace on the ground, stops, catches up and goes, and allies follow in their players'
//! session order.

use std::time::{Duration, Instant};

use trove_world::allies::{Pace, walk_speed};
use trove_world::data::Data;
use trove_world::{Outgoing, Position, Rotation, SessionId, WorldEvent};

use crate::common::{Harness, to, tuning};

/// The ally events among `events`.
fn ally_events(events: Vec<Outgoing>) -> Vec<Outgoing> {
    events
        .into_iter()
        .filter(|out| {
            matches!(
                out.event,
                WorldEvent::AllySpawned(_)
                    | WorldEvent::AllyMoved { .. }
                    | WorldEvent::AllyGone { .. }
            )
        })
        .collect()
}

/// Player `session` goes to `at` at `velocity`.
fn go(t: &mut Harness, session: u64, [x, y, z]: [f32; 3], velocity: [f32; 3]) {
    let at = Position::new(x, y, z);
    t.registry
        .move_player(SessionId(session), at, Rotation::default(), velocity)
        .unwrap();
}

/// Player `session` stands at `at`.
fn stand(t: &mut Harness, session: u64, at: [f32; 3]) {
    go(t, session, at, [0.0; 3]);
}

/// The horizontal speed of `velocity`.
fn speed(velocity: [f32; 3]) -> f32 {
    velocity[0].hypot(velocity[2])
}

#[test]
fn an_ally_comes_beside_its_player_keeps_its_pace_stops_and_catches_up() {
    // Off the plaza, whose fixture block is no ground.
    let mut t = Harness::new();
    let (alice, bob) = (t.account("alice"), t.account("bob"));
    t.join(1, alice);
    t.join(2, bob);
    stand(&mut t, 1, [50.0, 32.0, 10.0]);
    stand(&mut t, 2, [-50.0, 32.0, 10.0]);
    let now = Instant::now();
    // Bob's ally comes first, under the lower id.
    let npc = Some("collections/pet/zq_npc".to_owned());
    let (bobs, _) = t.registry.set_ally(SessionId(2), npc.clone(), now).unwrap();
    let (first, spawned) = t.registry.set_ally(SessionId(1), npc, now).unwrap();
    let [WorldEvent::AllySpawned(view)] = &to(&spawned, 1)[..] else {
        panic!("a spawn: {spawned:?}");
    };
    assert_eq!(view.position, [51.0, 32.0, 10.0]);
    // Standing near: nothing to do.
    assert!(ally_events(t.registry.tick(now)).is_empty());
    // The player walks ten blocks along +z at 7 blocks a second: the ally sets off towards it at
    // its speed, from its spawn's walk.
    go(&mut t, 1, [50.0, 32.0, 20.0], [0.0, 0.0, 7.0]);
    let set_off = ally_events(t.registry.tick(now));
    assert_eq!(set_off.len(), 2, "both players told");
    let WorldEvent::AllyMoved {
        velocity,
        pace,
        was,
        ..
    } = set_off[0].event
    else {
        panic!("a move");
    };
    assert_eq!((pace, was), (Pace::Match(7.0), Pace::Walk));
    assert!((speed(velocity) - 7.0).abs() < 1e-3, "{velocity:?}");
    // On its way the same heading and a speed within `speed_step` of its pace are not told
    // again; a bigger change of its player's speed is.
    go(&mut t, 1, [50.0, 32.0, 20.0], [0.0, 0.0, 7.3]);
    let on_its_way = t.registry.tick(now + Duration::from_millis(300));
    assert!(ally_events(on_its_way).is_empty());
    go(&mut t, 1, [50.0, 32.0, 20.0], [0.0, 0.0, 9.0]);
    let faster = ally_events(t.registry.tick(now + Duration::from_millis(400)));
    assert_eq!(faster.len(), 2, "both players told");
    assert!(
        matches!(
            faster[0].event,
            WorldEvent::AllyMoved {
                pace: Pace::Match(9.0),
                was: Pace::Match(7.0),
                ..
            }
        ),
        "{faster:?}"
    );
    // Its player stops short of it: it walks on, at a mob's walk, and stops within its keep-near.
    stand(&mut t, 1, [50.0, 32.0, 20.0]);
    let walking = ally_events(t.registry.tick(now + Duration::from_secs(1)));
    let WorldEvent::AllyMoved {
        velocity,
        pace: Pace::Walk,
        was: Pace::Match(_),
        ..
    } = walking[0].event
    else {
        panic!("a walk: {walking:?}");
    };
    let walk = walk_speed(Data::builtin());
    assert!((speed(velocity) - walk).abs() < 1e-3, "{velocity:?}");
    let arrived = ally_events(t.registry.tick(now + Duration::from_millis(1_600)));
    assert!(matches!(
        arrived[0].event,
        WorldEvent::AllyMoved {
            velocity: [0.0, 0.0, 0.0],
            pace: Pace::Stand,
            was: Pace::Walk,
            ..
        }
    ));
    let WorldEvent::AllyMoved { position, .. } = arrived[0].event else {
        unreachable!()
    };
    let away = speed([position[0] - 50.0, 0.0, position[2] - 20.0]);
    assert!(away <= tuning().allies.keep_near, "{away}");
    // Both players teleport far away: each ally is put back beside its player at once, in their
    // sessions' order, not by id.
    stand(&mut t, 1, [200.0, 32.0, 20.0]);
    stand(&mut t, 2, [-200.0, 32.0, 20.0]);
    let caught = ally_events(t.registry.tick(now + Duration::from_secs(2)));
    assert!(matches!(
        caught[0].event,
        WorldEvent::AllyMoved {
            position: [201.0, 32.0, 20.0],
            pace: Pace::Stand,
            ..
        }
    ));
    assert!(matches!(caught[2].event, WorldEvent::AllyMoved { ally, .. } if Some(ally) == bobs));
    // A new choice takes the old one away first; none takes it away.
    let npc = Some("collections/pet/zq2_npc".to_owned());
    let (second, changed) = t.registry.set_ally(SessionId(1), npc, now).unwrap();
    let changed = to(&changed, 1);
    assert!(matches!(changed[0], WorldEvent::AllyGone { ally, .. } if Some(ally) == first));
    assert!(matches!(changed[1], WorldEvent::AllySpawned(_)));
    let (_, gone) = t.registry.set_ally(SessionId(1), None, now).unwrap();
    assert!(matches!(
        to(&gone, 1)[..],
        [WorldEvent::AllyGone { ally, .. }] if Some(ally) == second
    ));
}

/// A player in the air is followed on the ground under it, and its ally is put beside it only once
/// it stands on the ground again (the owner, 2026-10-30).
#[test]
fn an_ally_walks_on_the_ground_under_a_flying_player_and_catches_up_once_it_lands() {
    let mut t = Harness::new();
    let alice = t.account("alice");
    t.join(1, alice);
    stand(&mut t, 1, [50.0, 32.0, 10.0]);
    let now = Instant::now();
    let npc = Some("collections/pet/zq_npc".to_owned());
    t.registry.set_ally(SessionId(1), npc, now).unwrap();
    // She glides off, high and far: it sets off at her pace on the ground, not beside her.
    go(&mut t, 1, [50.0, 52.0, 60.0], [0.0, -2.0, 12.0]);
    let set_off = to(&ally_events(t.registry.tick(now)), 1);
    assert!(
        matches!(
            set_off[..],
            [WorldEvent::AllyMoved {
                position: [51.0, 32.0, 10.0],
                pace: Pace::Match(12.0),
                ..
            }]
        ),
        "{set_off:?}"
    );
    // She lands: it is put beside her at once, on the ground.
    stand(&mut t, 1, [50.0, 32.0, 60.0]);
    let caught = to(
        &ally_events(t.registry.tick(now + Duration::from_millis(500))),
        1,
    );
    assert!(
        matches!(
            caught[..],
            [WorldEvent::AllyMoved {
                position: [51.0, 32.0, 60.0],
                pace: Pace::Stand,
                ..
            }]
        ),
        "{caught:?}"
    );
}

#[test]
fn a_players_leave_takes_its_ally_away_where_it_stood_at_the_last_tick() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("alice"), t.account("bob"));
    t.join(1, alice);
    t.join(2, bob);
    stand(&mut t, 1, [10.0, 40.0, 10.0]);
    // Well after the wall clock, even on a slow run.
    let t0 = Instant::now() + Duration::from_secs(10);
    let npc = Some("collections/pet/zq_npc".to_owned());
    let (ally, _) = t.registry.set_ally(SessionId(1), npc, t0).unwrap();
    // The player walks ten blocks along +z: the ally sets off, and is still on its way at the
    // last tick before the leave.
    stand(&mut t, 1, [10.0, 40.0, 20.0]);
    let set_off = ally_events(t.registry.tick(t0 + Duration::from_millis(40)));
    let WorldEvent::AllyMoved {
        position: p,
        velocity: v,
        ..
    } = set_off[0].event
    else {
        panic!("a move: {set_off:?}");
    };
    assert!(ally_events(t.registry.tick(t0 + Duration::from_millis(240))).is_empty());
    let departure = t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    let [
        WorldEvent::AllyGone {
            ally: gone,
            position,
        },
        WorldEvent::PlayerDespawned { .. },
    ] = to(&departure.events, 2)[..]
    else {
        panic!("the ally, then its player: {:?}", departure.events);
    };
    assert_eq!(Some(gone), ally);
    for axis in 0..3 {
        let stood = p[axis] + v[axis] * 0.2;
        assert!((position[axis] - stood).abs() < 1e-4, "{position:?}");
    }
}
