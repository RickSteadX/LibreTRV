//! Puppets, replaced sessions, action relays, an empty host and a half-done join.

use super::*;

#[test]
fn puppet_knows_bar_and_listeners() {
    let mut f = Fixture::new();
    let (alice, robot, shown) = (f.account("Alice"), f.account("Robot"), f.account("Shown"));
    let _alice = f.join(1, alice, 41);
    let _robot = f.join_seat(2, robot, 42, Seat::Puppet { visible: false });
    let _shown = f.join_seat(3, shown, 43, Seat::Puppet { visible: true });
    // The bar names the ids its own entity got (the fixture's 43,001 to 43,003), the basic
    // ability first, as the others' entity of it does.
    let bar = f.host.ability_bar(SessionId(3)).unwrap();
    let ids: Vec<u64> = bar.iter().map(|(_, id)| *id).take(3).collect();
    assert_eq!(ids, [43_001, 43_002, 43_003]);
    assert!(bar[0].0.ends_with("/basic"), "{}", bar[0].0);
    assert_eq!(f.host.ability_bar(SessionId(9)), None);
    // The visible puppet is heard by the client alone, under its display name; the hidden one
    // by nobody; Alice, the only client, by no other client.
    assert_eq!(
        f.host.listeners(SessionId(3)),
        Some(Listeners {
            name: "Shown".to_owned(),
            accounts: vec![alice],
        })
    );
    assert_eq!(f.host.listeners(SessionId(2)).unwrap().accounts, []);
    assert_eq!(f.host.listeners(SessionId(1)).unwrap().accounts, []);
    assert_eq!(f.host.listeners(SessionId(9)), None);
    // Players by the name they are shown under, in any case, the asker left out.
    assert_eq!(f.host.player_named(SessionId(3), "alice"), Ok(41));
    assert_eq!(f.host.player_named(SessionId(3), "ROBOT"), Ok(42));
    assert!(
        f.host.player_named(SessionId(3), "Shown").is_err(),
        "itself"
    );
    assert!(f.host.player_named(SessionId(3), "Zq").is_err());
    assert!(f.host.player_named(SessionId(9), "Alice").is_err());
}

#[test]
fn hidden_puppet_seen_by_puppets() {
    let mut f = Fixture::new();
    f.host.set_player_health(1000.0);
    let (alice, robot, shown) = (f.account("Alice"), f.account("Robot"), f.account("Shown"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    // The hidden puppet sees Alice; Alice is told nothing of it, not even its arrival.
    let (mut to_robot, direct) = f.join_seat(2, robot, 42, Seat::Puppet { visible: false });
    let kinds: Vec<u32> = direct.iter().map(|message| message.type_id).collect();
    assert_eq!(kinds, [wire::WorldPlayerFullData::TYPE_ID]);
    assert!(drain(&mut to_alice).is_empty());
    // A visible puppet is shown to both, and is told of the hidden one.
    let (mut to_shown, direct) = f.join_seat(3, shown, 43, Seat::Puppet { visible: true });
    assert_eq!(direct.len(), 2, "Alice and the hidden puppet");
    assert_eq!(drain(&mut to_alice).len(), 1);
    assert_eq!(drain(&mut to_robot).len(), 1);
    // Its moves, relays and the hits it takes stay hidden too.
    f.step(2, [1.0, 0.0, 0.0]);
    f.host.relay(
        SessionId(2),
        vec![(vec![protocol::rotation_local(42, 1.0)], Delivery::Lossy)],
    );
    assert!(drain(&mut to_alice).is_empty());
    assert_eq!(drain(&mut to_shown).len(), 3, "velocity, transform, facing");
    let mob = fae_beside(&mut f, robot);
    drain(&mut to_alice);
    drain(&mut to_shown);
    f.moved(1, [mob[0] + 60.0, mob[1], mob[2]]);
    f.moved(3, [mob[0] + 60.0, mob[1], mob[2] + 2.0]);
    f.moved(2, [mob[0] - 1.0, mob[1], mob[2]]);
    let start = Instant::now();
    let mut now = start;
    let mut robot_hit = false;
    while now < start + Duration::from_secs(2) {
        now += mobs::TICK;
        f.host.think(&mut f.store, now);
        robot_hit |= drain(&mut to_robot)
            .iter()
            .filter_map(set_health)
            .any(|(entity, _)| entity == 42);
        assert!(
            !drain(&mut to_alice)
                .iter()
                .filter_map(set_health)
                .any(|(e, _)| e == 42)
        );
        drain(&mut to_shown);
    }
    assert!(robot_hit, "the mob hit the puppet");
    // It leaves unseen.
    f.host.leave(&mut f.store, SessionId(2));
    assert!(
        drain(&mut to_alice)
            .iter()
            .all(|message| message.type_id != wire::WorldPlayerRemoved::TYPE_ID)
    );
    assert!(
        drain(&mut to_shown)
            .iter()
            .any(|message| message.type_id == wire::WorldPlayerRemoved::TYPE_ID)
    );
}

#[test]
fn replaced_session_leaves_first() {
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    let (_old, _) = f.join(1, alice, 3);
    let (_new, _) = f.join(2, alice, 4);
    assert_eq!(f.host.session_of_account(alice), Some(SessionId(2)));
    assert_eq!(f.host.player_count(f.hub), 1);
    // The old connection's own leave comes later and changes nothing.
    f.host.leave(&mut f.store, SessionId(1));
    assert_eq!(f.host.player_count(f.hub), 1);
}

#[test]
fn action_relays_reach_nearby() {
    let mut f = Fixture::new();
    let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    let (mut to_carol, _) = f.join(3, carol, 43);
    drain(&mut to_alice);
    drain(&mut to_bob);
    // Carol walks out of Alice's range; Bob stays on the spawn.
    f.step(3, [190.0, 0.0, 0.0]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    drain(&mut to_carol);

    let jump = protocol::jump_begin_relay(41, 7);
    let end = protocol::jump_end_relay(41, 7);
    f.host.relay(
        SessionId(1),
        vec![
            (jump.clone(), Delivery::Lossy),
            (vec![end.clone()], Delivery::Lossy),
        ],
    );
    // Bob gets both frames whole and in order; Alice herself and Carol, out of range, nothing.
    assert_eq!(drain_frames(&mut to_bob), [jump, vec![end]]);
    assert!(drain(&mut to_alice).is_empty());
    assert!(drain(&mut to_carol).is_empty());
    // A player no longer in a world relays nothing.
    f.host.leave(&mut f.store, SessionId(1));
    drain(&mut to_bob);
    f.host.relay(
        SessionId(1),
        vec![(vec![protocol::end_interaction(41)], Delivery::Reliable)],
    );
    assert!(drain(&mut to_bob).is_empty());
}

/// An empty host rests: it is busy while a member is here, then rests till its boards' period
/// end, and on its thread it is thought only before a job on its worlds, not before a chore.
#[tokio::test]
async fn job_wakes_resting_host() {
    use crate::store_actor::{StoreActor, WorldHandle};
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    let now = Instant::now();
    f.host.think(&mut f.store, now);
    assert!(matches!(f.host.rest(now), Rest::Until(Some(_))));
    let (_to_alice, _) = f.join(1, alice, 41);
    assert_eq!(f.host.rest(now), Rest::Busy);
    f.host.leave(&mut f.store, SessionId(1));
    f.host.think(&mut f.store, now);
    let Rest::Until(Some(due)) = f.host.rest(now) else {
        panic!("an empty host rests till a due");
    };
    assert!(
        due > now + Duration::from_secs(60),
        "the boards' period end"
    );

    let Fixture { store, host, .. } = f;
    let actor = StoreActor::spawn(store).unwrap();
    let handle = actor.handle();
    handle
        .start_worlds(move |_| Ok::<_, ()>((host, ())))
        .await
        .unwrap()
        .unwrap();
    let thinks = |handle: &crate::store_actor::StoreHandle| handle.metrics().store.think.count;
    tokio::time::sleep(Duration::from_millis(400)).await;
    // The first think after the install, then none (a busy host thinks 10 times in that time).
    assert_eq!(thinks(&handle), 1);
    let world = WorldHandle::from(handle.clone());
    world.call_chore(|_, _| ()).await.unwrap();
    assert_eq!(thinks(&handle), 1, "a chore wakes no think");
    world.call_world(|_, _| ()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(thinks(&handle), 2, "a job on the worlds has a think first");
    actor.shutdown().await;
}

/// A join that stopped half-way, the player in its world but not yet the host's member (a panic
/// in the join job), is undone by the leave its connection posts: no player stays behind.
#[test]
fn leave_removes_half_joined_player() {
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    let seed = PlayerSeed::new(alice).with_entity(EntityId(41));
    (f.host.registry)
        .join(&mut f.store, f.hub, SessionId(1), seed)
        .unwrap();
    assert_eq!(f.host.player_count(f.hub), 1);
    f.host.leave(&mut f.store, SessionId(1));
    assert_eq!(f.host.player_count(f.hub), 0);
}
