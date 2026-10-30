//! MVP 5: two players see each other and each other's movement; nothing crosses instances.

use trove_store::WorldKind;
use trove_world::{
    ClassId, Outgoing, PlayerSeed, Position, Rotation, SessionId, WorldError, WorldEvent,
};

use crate::common::{Harness, SURFACE, joined_entity, recipients, to};

fn spawn() -> Position {
    Position::new(0.5, SURFACE as f32 + 1.0, 0.5)
}

#[test]
fn two_players_see_each_other_and_each_others_movement() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));

    let first = t.join(1, alice);
    assert_eq!(recipients(&first), [1].into());
    let alice_entity = joined_entity(&first, 1);
    let class = t.registry.content().classes.default_class().unwrap();
    assert_eq!(
        to(&first, 1),
        [WorldEvent::Joined {
            world: t.hub,
            kind: WorldKind::Hub,
            entity: alice_entity,
            position: spawn(),
            rotation: Rotation::default(),
            class,
        }]
    );
    assert_ne!(alice_entity.0, 0, "entity ids are never 0");

    let second = t.join(2, bob);
    let bob_entity = joined_entity(&second, 2);
    assert_ne!(alice_entity, bob_entity);
    // Bob: his own Joined, then Alice.
    let to_bob = to(&second, 2);
    assert_eq!(to_bob.len(), 2);
    match &to_bob[1] {
        WorldEvent::PlayerSpawned(view) => {
            assert_eq!(view.entity, alice_entity);
            assert_eq!(view.account, alice);
            assert_eq!(view.name.as_deref(), Some("Alice"));
            assert_eq!(view.position, spawn());
            assert_eq!(view.class, class);
        }
        other => panic!("expected Alice's spawn, got {other:?}"),
    }
    // Alice: Bob.
    match to(&second, 1).as_slice() {
        [WorldEvent::PlayerSpawned(view)] => {
            assert_eq!(view.entity, bob_entity);
            assert_eq!(view.name.as_deref(), Some("Bob"));
        }
        other => panic!("expected Bob's spawn, got {other:?}"),
    }

    // Alice walks and turns: Bob sees it.
    let (position, rotation) = (Position::new(10.5, 32.0, -3.25), Rotation::new(1.5, -0.25));
    let moved = t
        .registry
        .move_player(SessionId(1), position, rotation, [0.0; 3])
        .unwrap();
    assert_eq!(
        moved,
        [Outgoing::new(
            SessionId(2),
            WorldEvent::PlayerMoved {
                entity: alice_entity,
                position,
                rotation,
            }
        )]
    );
    // Bob turns on the spot: Alice sees it.
    let turned = t
        .registry
        .move_player(SessionId(2), spawn(), Rotation::new(3.0, 0.0), [0.0; 3])
        .unwrap();
    assert_eq!(recipients(&turned), [1].into());
    assert!(matches!(
        &to(&turned, 1)[..],
        [WorldEvent::PlayerMoved { entity, rotation, .. }] if *entity == bob_entity && rotation.yaw == 3.0
    ));

    // The instance reflects both.
    let hub = t.hub();
    assert_eq!(hub.player_count(), 2);
    assert_eq!(hub.player(SessionId(1)).unwrap().position, position);
    assert_eq!(
        hub.player(SessionId(2)).unwrap().rotation,
        Rotation::new(3.0, 0.0)
    );
}

#[test]
fn movement_reaches_only_players_within_the_interest_radius() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    let bob_entity = joined_entity(&t.join(2, bob), 2);
    let radius = t.hub().config().interest_radius.unwrap();
    assert_eq!(radius, trove_world::provisional::DEFAULT_INTEREST_RADIUS);

    // Alice walks out of range: Bob gets that last step, then nothing.
    let far = Position::new(200.5, 32.0, 0.5);
    let leaving = t
        .registry
        .move_player(SessionId(1), far, Rotation::default(), [0.0; 3])
        .unwrap();
    assert_eq!(recipients(&leaving), [2].into());
    let farther = Position::new(210.5, 32.0, 0.5);
    let silent = t
        .registry
        .move_player(SessionId(1), farther, Rotation::default(), [0.0; 3])
        .unwrap();
    assert!(silent.is_empty(), "{silent:?}");
    // Bob moves while Alice is far: Alice hears nothing.
    let bob_spot = Position::new(-20.5, 32.0, 4.5);
    let unheard = t
        .registry
        .move_player(SessionId(2), bob_spot, Rotation::default(), [0.0; 3])
        .unwrap();
    assert!(unheard.is_empty(), "{unheard:?}");

    // Alice comes back: Bob sees her, and Alice catches up on where Bob went meanwhile.
    let back = Position::new(5.5, 32.0, 0.5);
    let returning = t
        .registry
        .move_player(SessionId(1), back, Rotation::default(), [0.0; 3])
        .unwrap();
    assert_eq!(recipients(&returning), [1, 2].into());
    assert_eq!(
        to(&returning, 1),
        [WorldEvent::PlayerMoved {
            entity: bob_entity,
            position: bob_spot,
            rotation: Rotation::default(),
        }]
    );
    // In range again: an ordinary step reaches Bob only.
    let step = t
        .registry
        .move_player(
            SessionId(1),
            Position::new(6.5, 32.0, 0.5),
            Rotation::default(),
            [0.0; 3],
        )
        .unwrap();
    assert_eq!(recipients(&step), [2].into());
}

#[test]
fn spawns_and_despawns_reach_the_whole_instance() {
    let mut t = Harness::new();
    let (alice, bob, carol) = (t.account("Alice"), t.account("Bob"), t.account("Carol"));
    t.join(1, alice);
    t.join(2, bob);
    // Bob is far away; Carol's arrival still reaches him.
    t.registry
        .move_player(
            SessionId(2),
            Position::new(250.0, 32.0, 250.0),
            Rotation::default(),
            [0.0; 3],
        )
        .unwrap();
    let joined = t.join(3, carol);
    assert_eq!(recipients(&joined), [1, 2, 3].into());
    let carol_entity = joined_entity(&joined, 3);

    let departure = t.registry.leave(&mut t.store, SessionId(3)).unwrap();
    assert_eq!(departure.account, carol);
    assert_eq!(departure.world, t.hub);
    assert!(departure.saved.is_ok());
    assert_eq!(
        departure.events,
        [
            Outgoing::new(
                SessionId(1),
                WorldEvent::PlayerDespawned {
                    entity: carol_entity
                }
            ),
            Outgoing::new(
                SessionId(2),
                WorldEvent::PlayerDespawned {
                    entity: carol_entity
                }
            ),
        ]
    );
    assert_eq!(t.hub().player_count(), 2);
    assert!(t.registry.world_of(SessionId(3)).is_none());

    // Carol comes back with a new entity id.
    let again = t.join(3, carol);
    assert_ne!(joined_entity(&again, 3), carol_entity);
}

#[test]
fn events_never_cross_instances() {
    let mut t = Harness::new();
    let (alice, bob, carol) = (t.account("Alice"), t.account("Bob"), t.account("Carol"));
    let adventure = t
        .registry
        .create_world(&mut t.store, "adventure-1", WorldKind::Adventure, Some(7))
        .unwrap()
        .id;
    t.join(1, alice);
    t.join(2, bob);
    let carol_joined = t
        .registry
        .join(
            &mut t.store,
            adventure,
            SessionId(3),
            PlayerSeed::new(carol),
        )
        .unwrap();
    assert_eq!(
        recipients(&carol_joined),
        [3].into(),
        "nobody in the hub hears Carol arrive"
    );
    assert!(matches!(
        &to(&carol_joined, 3)[..],
        [WorldEvent::Joined { world, kind: WorldKind::Adventure, .. }] if *world == adventure
    ));

    let mut all = Vec::new();
    all.extend(
        t.registry
            .move_player(
                SessionId(1),
                Position::new(3.0, 32.0, 3.0),
                Rotation::default(),
                [0.0; 3],
            )
            .unwrap(),
    );
    all.extend(
        t.edit(1, trove_world::BlockPos::new(40, 32, 0), crate::common::RED)
            .unwrap()
            .events,
    );
    all.extend(
        t.registry
            .switch_class(&mut t.store, SessionId(2), ClassId(5))
            .unwrap(),
    );
    assert!(!all.is_empty());
    assert!(!recipients(&all).contains(&3), "{all:?}");

    let mut adventure_events = Vec::new();
    adventure_events.extend(
        t.registry
            .move_player(
                SessionId(3),
                Position::new(1.0, 32.0, 1.0),
                Rotation::default(),
                [0.0; 3],
            )
            .unwrap(),
    );
    adventure_events.extend(
        t.edit(3, trove_world::BlockPos::new(0, 32, 0), crate::common::RED)
            .unwrap()
            .events,
    );
    adventure_events.extend(
        t.registry
            .switch_class(&mut t.store, SessionId(3), ClassId(6))
            .unwrap(),
    );
    assert!(
        adventure_events.is_empty(),
        "Carol is alone: {adventure_events:?}"
    );
    // The adventure edit landed in the adventure world only.
    assert_eq!(
        t.hub().block_at(trove_world::BlockPos::new(0, 32, 0)),
        trove_world::Block::Air
    );
    assert_eq!(
        t.instance(adventure)
            .block_at(trove_world::BlockPos::new(0, 32, 0)),
        crate::common::RED
    );

    let departure = t.registry.leave(&mut t.store, SessionId(3)).unwrap();
    assert!(departure.events.is_empty());
}

#[test]
fn a_session_or_account_is_in_one_world_at_a_time() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    assert!(matches!(
        t.registry
            .join_hub(&mut t.store, SessionId(1), PlayerSeed::new(bob)),
        Err(WorldError::SessionInUse {
            session: SessionId(1),
            ..
        })
    ));
    assert!(matches!(
        t.registry.join_hub(&mut t.store, SessionId(2), PlayerSeed::new(alice)),
        Err(WorldError::AccountOnline { account, .. }) if account == alice
    ));
    let adventure = t
        .registry
        .create_world(&mut t.store, "adventure-1", WorldKind::Adventure, None)
        .unwrap()
        .id;
    assert!(matches!(
        t.registry.join(
            &mut t.store,
            adventure,
            SessionId(2),
            PlayerSeed::new(alice)
        ),
        Err(WorldError::AccountOnline { .. })
    ));
    assert_eq!(t.registry.session_count(), 1);
}

#[test]
fn unknown_and_denied_accounts_cannot_join() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    assert!(matches!(
        t.registry.join_hub(
            &mut t.store,
            SessionId(1),
            PlayerSeed::new(trove_store::AccountId(999))
        ),
        Err(WorldError::UnknownAccount(trove_store::AccountId(999)))
    ));
    t.store
        .accounts()
        .deny(crate::common::admin(), alice)
        .unwrap();
    assert!(matches!(
        t.registry.join_hub(&mut t.store, SessionId(1), PlayerSeed::new(alice)),
        Err(WorldError::AccountDenied(account)) if account == alice
    ));
    assert_eq!(t.hub().player_count(), 0);
    assert!(matches!(
        t.registry.leave(&mut t.store, SessionId(1)),
        Err(WorldError::UnknownSession(SessionId(1)))
    ));
}

#[test]
fn moves_must_be_finite_and_near_the_world() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    let margin = trove_world::provisional::MOVEMENT_MARGIN;
    for position in [
        Position::new(f32::NAN, 32.0, 0.0),
        Position::new(0.0, f32::INFINITY, 0.0),
        Position::new(0.0, 32.0, f32::NEG_INFINITY),
        Position::new(f32::MAX, 32.0, 0.0),
        Position::new(0.0, -margin - 1.0, 0.0),
        Position::new(256.0 + margin + 1.0, 32.0, 0.0),
    ] {
        assert!(
            matches!(
                t.registry
                    .move_player(SessionId(1), position, Rotation::default(), [0.0; 3]),
                Err(WorldError::InvalidPosition(_))
            ),
            "{position:?}"
        );
    }
    assert!(matches!(
        t.registry.move_player(
            SessionId(1),
            Position::new(0.0, 32.0, 0.0),
            Rotation::new(f32::NAN, 0.0),
            [0.0; 3]
        ),
        Err(WorldError::InvalidPosition(_))
    ));
    // Falling a little below the ground is fine.
    t.registry
        .move_player(
            SessionId(1),
            Position::new(0.0, -margin, 0.0),
            Rotation::default(),
            [0.0; 3],
        )
        .unwrap();
    assert!(matches!(
        t.registry.move_player(
            SessionId(9),
            Position::new(0.0, 32.0, 0.0),
            Rotation::default(),
            [0.0; 3]
        ),
        Err(WorldError::UnknownSession(SessionId(9)))
    ));
}

#[test]
fn a_player_with_a_name_override_shows_that_name() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    let events = t
        .registry
        .join_hub(
            &mut t.store,
            SessionId(2),
            PlayerSeed {
                name: Some("Bobby".into()),
                ..PlayerSeed::new(bob)
            },
        )
        .unwrap();
    assert!(matches!(
        &to(&events, 1)[..],
        [WorldEvent::PlayerSpawned(view)] if view.name.as_deref() == Some("Bobby")
    ));
}

#[test]
fn names_that_could_be_emails_or_break_displays_are_refused() {
    let mut t = Harness::new();
    let bob = t.account("Bob");
    for name in [
        "bob@example.invalid",
        "",
        "   ",
        "Bob\nforged",
        "Bob\u{1b}[31m",
        &"x".repeat(65),
    ] {
        let refused = t.registry.join_hub(
            &mut t.store,
            SessionId(2),
            PlayerSeed {
                name: Some(name.to_owned()),
                ..PlayerSeed::new(bob)
            },
        );
        match refused {
            Err(err @ WorldError::InvalidName) => {
                assert!(!err.to_string().contains("example"), "{err}");
            }
            other => panic!("{name:?}: expected InvalidName, got {other:?}"),
        }
    }
    assert_eq!(t.hub().player_count(), 0);
    let longest = "x".repeat(64);
    t.registry
        .join_hub(
            &mut t.store,
            SessionId(2),
            PlayerSeed {
                name: Some(longest.clone()),
                ..PlayerSeed::new(bob)
            },
        )
        .unwrap();
    assert_eq!(t.hub().player(SessionId(2)).unwrap().name, Some(longest));
}

#[test]
fn turning_on_the_spot_keeps_the_position() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    let alice_entity = joined_entity(&t.join(1, alice), 1);
    t.join(2, bob);
    let position = Position::new(7.5, 32.0, 7.5);
    t.registry
        .move_player(SessionId(1), position, Rotation::default(), [0.0; 3])
        .unwrap();
    let turned = t
        .registry
        .rotate_player(SessionId(1), Rotation::new(0.5, 0.1))
        .unwrap();
    assert_eq!(
        turned,
        [Outgoing::new(
            SessionId(2),
            WorldEvent::PlayerMoved {
                entity: alice_entity,
                position,
                rotation: Rotation::new(0.5, 0.1),
            }
        )]
    );
    assert!(matches!(
        t.registry
            .rotate_player(SessionId(1), Rotation::new(f32::NAN, 0.0)),
        Err(WorldError::InvalidPosition(_))
    ));
    assert!(matches!(
        t.registry.rotate_player(SessionId(5), Rotation::default()),
        Err(WorldError::UnknownSession(SessionId(5)))
    ));
}

#[test]
fn a_host_chosen_entity_id_is_used_and_checked() {
    use trove_world::EntityId;
    let mut t = Harness::new();
    let (alice, bob, carol) = (t.account("Alice"), t.account("Bob"), t.account("Carol"));
    let chosen = |account| PlayerSeed::new(account).with_entity(EntityId(1000));
    let events = t
        .registry
        .join_hub(&mut t.store, SessionId(1), chosen(alice))
        .unwrap();
    assert_eq!(joined_entity(&events, 1), EntityId(1000));
    assert_eq!(t.hub().player(SessionId(1)).unwrap().entity, EntityId(1000));

    // Taken by a player present, or 0: refused, and nothing changes.
    for refused in [EntityId(1000), EntityId(0)] {
        let attempt = t.registry.join_hub(
            &mut t.store,
            SessionId(2),
            PlayerSeed::new(bob).with_entity(refused),
        );
        assert!(
            matches!(attempt, Err(WorldError::EntityInUse { entity, .. }) if entity == refused),
            "{refused}: {attempt:?}"
        );
    }
    assert_eq!(t.hub().player_count(), 1);

    // The registry's own ids continue above the chosen one.
    let events = t.join(2, bob);
    assert_eq!(joined_entity(&events, 2), EntityId(1001));
    // A lower chosen id that nobody holds is fine.
    let events = t
        .registry
        .join_hub(
            &mut t.store,
            SessionId(3),
            PlayerSeed::new(carol).with_entity(EntityId(7)),
        )
        .unwrap();
    assert_eq!(joined_entity(&events, 3), EntityId(7));
    let to_alice = to(&events, 1);
    assert!(matches!(
        to_alice.as_slice(),
        [WorldEvent::PlayerSpawned(view)] if view.entity == EntityId(7)
    ));

    // A leave frees its id: a later join may choose it again.
    t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    let dave = t.account("Dave");
    let events = t
        .registry
        .join_hub(&mut t.store, SessionId(4), chosen(dave))
        .unwrap();
    assert_eq!(joined_entity(&events, 4), EntityId(1000));
}

#[test]
fn every_world_takes_its_ids_from_the_registrys_one_counter() {
    use trove_store::Store;
    use trove_world::{EntityId, EntityIds, Registry};

    // The host keeps a clone of the counter it gives the registry, as troved does to hand players
    // their ids at the world login.
    let ids = EntityIds::new(500);
    let content = crate::common::content();
    let mut registry = Registry::new(
        content.clone(),
        Box::new(crate::common::flat_worlds(&content.blocks)),
        crate::common::options(),
        ids.clone(),
    );
    let mut store = Store::open_in_memory().unwrap();
    registry.ensure_hub(&mut store).unwrap();
    let adventure = registry
        .create_world(&mut store, "adventure-1", WorldKind::Adventure, None)
        .unwrap()
        .id;
    let [alice, bob, carol] =
        [("0001", "Alice"), ("0002", "Bob"), ("0003", "Carol")].map(|(glyph, name)| {
            store
                .accounts()
                .allow(
                    crate::common::admin(),
                    &format!("test-glyph-{glyph}"),
                    Some(name),
                )
                .unwrap()
                .id
        });

    // Alice in the hub takes the first id, the host draws the next itself, and Bob in the
    // adventure world takes the one after: one counter for every world.
    let joined = registry
        .join_hub(&mut store, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    assert_eq!(joined_entity(&joined, 1), EntityId(500));
    assert_eq!(ids.next(), EntityId(501));
    let joined = registry
        .join(&mut store, adventure, SessionId(2), PlayerSeed::new(bob))
        .unwrap();
    assert_eq!(joined_entity(&joined, 2), EntityId(502));
    // The registry draws from it for the host too.
    assert_eq!(registry.next_entity_id(), EntityId(503));
    // An id the host chose above the counter moves it on, for every world.
    registry
        .join(
            &mut store,
            adventure,
            SessionId(3),
            PlayerSeed::new(carol).with_entity(EntityId(900)),
        )
        .unwrap();
    assert_eq!(ids.next(), EntityId(901));
    // A counter never starts at 0.
    assert_eq!(EntityIds::new(0).next(), EntityId(1));
}

#[test]
fn a_player_has_full_health_of_its_seeds_maximum_until_a_hit_changes_it() {
    use trove_world::{Health, WorldTarget};

    let mut t = Harness::new();
    let (alice, bob, carol) = (t.account("Alice"), t.account("Bob"), t.account("Carol"));
    // Made-up maxima: the default seed's, and one the host names.
    t.join(1, alice);
    let base = trove_world::data::Data::builtin().player_base_stats();
    let full = Health::full(f64::from(base[trove_world::stats::MAX_HEALTH]));
    assert_eq!(t.registry.player_health(SessionId(1)), Some(full));
    t.registry
        .join_hub(
            &mut t.store,
            SessionId(2),
            PlayerSeed::new(bob).with_max_health(250.0),
        )
        .unwrap();
    assert_eq!(
        t.registry.player_health(SessionId(2)),
        Some(Health {
            now: 250.0,
            max: 250.0,
            regen_at: None
        })
    );

    // A hit and its regeneration's schedule stay with the player, and with it alone: Alice's
    // ability of 50 in a PvP world, both on the spawn.
    let at = std::time::Instant::now();
    let hub = t.hub;
    t.registry
        .set_pvp(&mut t.store, crate::common::server(), hub, true, None)
        .unwrap();
    let hit = t
        .registry
        .strike(
            SessionId(1),
            trove_world::Strike::Ability,
            Some(&trove_content::tables::DamageInfo {
                flat: 50,
                ..trove_content::tables::DamageInfo::DEFAULT
            }),
            at,
            &|_| true,
        )
        .unwrap();
    let after = hit
        .events
        .iter()
        .find_map(|outgoing| match outgoing.event {
            WorldEvent::PlayerHurt { health_after, .. } => Some(health_after),
            _ => None,
        })
        .unwrap();
    let hurt = Health {
        now: after,
        max: 250.0,
        regen_at: Some(at + crate::common::tuning().combat.regen_period),
    };
    assert_eq!(after, 200.0);
    assert_eq!(t.registry.player_health(SessionId(2)), Some(hurt));
    assert_eq!(t.registry.player_health(SessionId(1)), Some(full));

    // A maximum that is not finite and above 0 is refused, and nobody joins.
    for refused in [f64::NAN, f64::INFINITY, 0.0, -5.0] {
        assert!(matches!(
            t.registry.join_hub(
                &mut t.store,
                SessionId(3),
                PlayerSeed::new(carol).with_max_health(refused)
            ),
            Err(WorldError::InvalidMaxHealth)
        ));
    }
    assert!(t.registry.player_health(SessionId(3)).is_none());
    assert_eq!(t.hub().player_count(), 2);

    // A transfer keeps it; a leave forgets it, and the next join is full again.
    let adventure = t
        .registry
        .create_world(&mut t.store, "adventure-1", WorldKind::Adventure, None)
        .unwrap()
        .id;
    let decision = t
        .registry
        .request_world_change(&mut t.store, SessionId(2), &WorldTarget::Id(adventure))
        .unwrap();
    t.registry.transfer(&mut t.store, &decision).unwrap();
    assert_eq!(t.registry.player_health(SessionId(2)), Some(hurt));
    t.registry.leave(&mut t.store, SessionId(2)).unwrap();
    assert!(t.registry.player_health(SessionId(2)).is_none());
    t.registry
        .join_hub(
            &mut t.store,
            SessionId(2),
            PlayerSeed::new(bob).with_max_health(250.0),
        )
        .unwrap();
    assert_eq!(
        t.registry
            .player_health(SessionId(2))
            .map(|health| health.now),
        Some(250.0)
    );
}
