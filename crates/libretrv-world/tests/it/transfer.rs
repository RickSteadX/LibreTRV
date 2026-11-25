//! A world-change request produces a transfer decision; carrying it out moves the player
//! between instances without events crossing them.

use libretrv_store::WorldKind;
use libretrv_world::{
    ClassId, PlayerSeed, Position, Rotation, SessionId, WorldError, WorldEvent, WorldTarget,
};

use crate::common::{Harness, SURFACE, joined_entity, recipients, to};

#[test]
fn a_world_change_moves_the_player_between_instances() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    let adventure = t
        .registry
        .create_world(
            &mut t.store,
            "adventure-1",
            WorldKind::Adventure,
            Some(1234),
        )
        .unwrap();
    assert_eq!(adventure.seed, Some(1234));
    assert!(
        t.registry.instance(adventure.id).is_none(),
        "loaded on demand"
    );
    let alice_entity = joined_entity(&t.join(1, alice), 1);
    t.join(2, bob);
    t.registry
        .switch_class(&mut t.store, SessionId(1), ClassId(3))
        .unwrap();

    let decision = t
        .registry
        .request_world_change(
            &mut t.store,
            SessionId(1),
            &WorldTarget::Name("adventure-1".into()),
        )
        .unwrap();
    assert_eq!(
        (decision.account, decision.from, decision.to, decision.kind),
        (alice, t.hub, adventure.id, WorldKind::Adventure)
    );
    assert_eq!(
        decision.spawn,
        Position::new(0.5, SURFACE as f32 + 1.0, 0.5)
    );
    // Deciding moves nobody.
    assert_eq!(t.registry.world_of(SessionId(1)), Some(t.hub));
    assert!(t.registry.instance(adventure.id).is_some());

    let outcome = t.registry.transfer(&mut t.store, &decision).unwrap();
    // Bob, in the hub, sees Alice despawn; Alice, alone in the adventure world, sees her arrival.
    assert_eq!(recipients(&outcome.departure.events), [2].into());
    assert_eq!(
        to(&outcome.departure.events, 2),
        [WorldEvent::PlayerDespawned {
            entity: alice_entity
        }]
    );
    assert_eq!(recipients(&outcome.events), [1].into());
    assert!(matches!(
        &to(&outcome.events, 1)[..],
        [WorldEvent::Joined { world, kind: WorldKind::Adventure, class: ClassId(3), .. }] if *world == adventure.id
    ));
    assert_eq!(t.registry.world_of(SessionId(1)), Some(adventure.id));
    assert_eq!(t.hub().player_count(), 1);

    // Moving in the adventure world reaches nobody in the hub.
    let moved = t
        .registry
        .move_player(
            SessionId(1),
            Position::new(3.0, 32.0, 3.0),
            Rotation::default(),
            [0.0; 3],
        )
        .unwrap();
    assert!(moved.is_empty());

    // Back to the hub: Bob sees Alice spawn again.
    let back = t
        .registry
        .request_world_change(&mut t.store, SessionId(1), &WorldTarget::Hub)
        .unwrap();
    let outcome = t.registry.transfer(&mut t.store, &back).unwrap();
    assert!(outcome.departure.events.is_empty());
    assert_eq!(recipients(&outcome.events), [1, 2].into());
    assert!(matches!(
        &to(&outcome.events, 2)[..],
        [WorldEvent::PlayerSpawned(view)] if view.account == alice && view.class == ClassId(3)
    ));
}

#[test]
fn world_change_requests_are_checked() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    let adventure = t
        .registry
        .create_world(&mut t.store, "adventure-1", WorldKind::Adventure, None)
        .unwrap();
    t.join(1, alice);
    assert!(matches!(
        t.registry.request_world_change(&mut t.store, SessionId(1), &WorldTarget::Hub),
        Err(WorldError::AlreadyInWorld(world)) if world == t.hub
    ));
    assert!(matches!(
        t.registry.request_world_change(&mut t.store, SessionId(1), &WorldTarget::Name("nowhere".into())),
        Err(WorldError::UnknownWorldName(name)) if name == "nowhere"
    ));
    assert!(matches!(
        t.registry.request_world_change(
            &mut t.store,
            SessionId(1),
            &WorldTarget::Id(libretrv_store::WorldId(77))
        ),
        Err(WorldError::UnknownWorld(libretrv_store::WorldId(77)))
    ));
    assert!(matches!(
        t.registry
            .request_world_change(&mut t.store, SessionId(9), &WorldTarget::Hub),
        Err(WorldError::UnknownSession(SessionId(9)))
    ));

    // A decision goes stale once the player is elsewhere.
    let decision = t
        .registry
        .request_world_change(&mut t.store, SessionId(1), &WorldTarget::Id(adventure.id))
        .unwrap();
    t.registry.transfer(&mut t.store, &decision).unwrap();
    assert!(matches!(
        t.registry.transfer(&mut t.store, &decision),
        Err(WorldError::StaleTransfer {
            session: SessionId(1),
            ..
        })
    ));
}

#[test]
fn a_reconnecting_client_can_carry_out_a_decision_itself() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    let adventure = t
        .registry
        .create_world(&mut t.store, "adventure-1", WorldKind::Adventure, None)
        .unwrap();
    t.join(1, alice);
    let decision = t
        .registry
        .request_world_change(&mut t.store, SessionId(1), &WorldTarget::Id(adventure.id))
        .unwrap();
    // The old connection closes, a new one logs in to the target world.
    let departure = t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    assert!(departure.saved.is_ok());
    let events = t
        .registry
        .join(
            &mut t.store,
            decision.to,
            SessionId(2),
            PlayerSeed::new(decision.account),
        )
        .unwrap();
    assert!(matches!(
        &to(&events, 2)[..],
        [WorldEvent::Joined { world, .. }] if *world == adventure.id
    ));
}
