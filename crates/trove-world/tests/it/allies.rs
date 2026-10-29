//! Allies through the registry (`trove_world::allies`): one comes beside its player, follows it,
//! stops, catches up and goes, and allies follow in their players' session order.

use std::time::{Duration, Instant};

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

/// Player `session` goes to `at`.
fn stand(t: &mut Harness, session: u64, [x, y, z]: [f32; 3]) {
    let at = Position::new(x, y, z);
    t.registry
        .move_player(SessionId(session), at, Rotation::default())
        .unwrap();
}

#[test]
fn an_ally_comes_beside_its_player_follows_it_stops_and_catches_up() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("alice"), t.account("bob"));
    t.join(1, alice);
    t.join(2, bob);
    stand(&mut t, 1, [10.0, 40.0, 10.0]);
    stand(&mut t, 2, [-10.0, 40.0, 10.0]);
    let now = Instant::now();
    // Bob's ally comes first, under the lower id.
    let npc = Some("collections/pet/zq_npc".to_owned());
    let (bobs, _) = t.registry.set_ally(SessionId(2), npc.clone(), now).unwrap();
    let (first, spawned) = t.registry.set_ally(SessionId(1), npc, now).unwrap();
    let [WorldEvent::AllySpawned(view)] = &to(&spawned, 1)[..] else {
        panic!("a spawn: {spawned:?}");
    };
    assert_eq!(view.position, [11.5, 40.0, 10.0]);
    // Standing near: nothing to do.
    assert!(ally_events(t.registry.tick(now)).is_empty());
    // The player walks ten blocks along +z: the ally sets off towards it at its follow speed.
    stand(&mut t, 1, [10.0, 40.0, 20.0]);
    let set_off = ally_events(t.registry.tick(now));
    assert_eq!(set_off.len(), 2, "both players told");
    let WorldEvent::AllyMoved { velocity, .. } = set_off[0].event else {
        panic!("a move");
    };
    let speed = velocity[0].hypot(velocity[2]);
    assert!(
        (speed - tuning().allies.follow_speed).abs() < 1e-3,
        "{speed}"
    );
    // On its way the same heading is not told again; within its keep-near it stops.
    let on_its_way = t.registry.tick(now + Duration::from_millis(300));
    assert!(ally_events(on_its_way).is_empty());
    let arrived = ally_events(t.registry.tick(now + Duration::from_secs(1)));
    assert!(matches!(
        arrived[0].event,
        WorldEvent::AllyMoved {
            velocity: [0.0, 0.0, 0.0],
            ..
        }
    ));
    // Both players teleport far away: each ally is put back beside its player at once, in their
    // sessions' order, not by id.
    stand(&mut t, 1, [200.0, 50.0, 20.0]);
    stand(&mut t, 2, [-200.0, 50.0, 20.0]);
    let caught = ally_events(t.registry.tick(now + Duration::from_secs(2)));
    assert!(matches!(
        caught[0].event,
        WorldEvent::AllyMoved {
            position: [201.5, 50.0, 20.0],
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
