//! Spawned mobs (docs/refactor.md step 5.2): births beside a player with ids from the registry's
//! counter, their activations, what a player who comes later is shown of them, their removal and
//! the bound per world. troved turns these events into messages; the tests read the events.

use std::time::{Duration, Instant};

use trove_world::mobs::{TICK, distance, mob_place};
use trove_world::{
    EntityId, MobSeed, MobState, MobView, PlayerSeed, Position, Rotation, SessionId, Strike,
    WorldError, WorldEvent,
};

use crate::common::{Harness, firefly_attack, mob, recipients, to, tuning};

/// A mob's health at birth in these tests, the hub fae's (OBSERVED in S1's births).
const HEALTH: f64 = 1100.0;

fn fae() -> MobSeed {
    mob("fae", HEALTH)
}

/// The kinds of `events`, for a player's view of a newcomer's mobs.
fn kinds(events: &[WorldEvent]) -> Vec<&'static str> {
    events
        .iter()
        .map(|event| match event {
            WorldEvent::MobSpawned(_) => "spawned",
            WorldEvent::MobActivated { .. } => "activated",
            WorldEvent::MobMoved { .. } => "moved",
            WorldEvent::MobState { .. } => "state",
            WorldEvent::MobHealth { .. } => "health",
            _ => "other",
        })
        .collect()
}

#[test]
fn spawned_mobs_reach_the_world_and_later_arrivals_until_despawned() {
    let (offsets, combat, ai) = (&tuning().admin_spawn.offsets, tuning().combat, tuning().ai);
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    let (carol, dave) = (t.account("Carol"), t.account("Dave"));
    let now = Instant::now();
    // Nobody is in a world yet.
    assert!(matches!(
        t.registry.spawn_mobs(SessionId(1), fae(), 1, now),
        Err(WorldError::UnknownSession(SessionId(1)))
    ));
    assert!(matches!(
        t.registry.despawn_mobs(SessionId(1), now),
        Err(WorldError::UnknownSession(SessionId(1)))
    ));
    // Alice is entity 1 and Bob 2, the counter's first.
    t.join(1, alice);
    t.join(2, bob);
    let at = Position::new(1.5, 32.0, -0.5);
    t.registry
        .move_player(SessionId(1), at, Rotation::default(), [0.0; 3])
        .unwrap();

    // Two mobs beside Alice, on block centres facing her, told to both players. Their ids are the
    // counter's next, each ability's after its mob's.
    let spawned = t.registry.spawn_mobs(SessionId(1), fae(), 2, now).unwrap();
    assert_eq!(spawned.world, t.hub);
    assert_eq!(spawned.told, [SessionId(1), SessionId(2)]);
    let expected: Vec<MobView> = [(3, offsets[0]), (5, offsets[1])]
        .into_iter()
        .map(|(id, offset)| {
            let (mut position, mut home, yaw) = mob_place(at, offset);
            // Each stands on the ground under its spot (trove_world::mobs::settle): this fixture's
            // plaza block has no material and stops nothing, so the stone under it, a block lower.
            position[1] -= 1.0;
            home[1] -= 1;
            MobView {
                entity: EntityId(id),
                ability: EntityId(id + 1),
                kind: "fae".into(),
                position,
                home,
                yaw,
                max_health: HEALTH,
                slots: Vec::new(),
            }
        })
        .collect();
    assert_eq!(spawned.mobs, expected);
    let births: Vec<WorldEvent> = expected
        .iter()
        .cloned()
        .map(WorldEvent::MobSpawned)
        .collect();
    for session in [1, 2] {
        assert_eq!(to(&spawned.events, session), births);
    }
    assert_eq!(t.hub().mob_count(), 2);
    assert_eq!(t.hub().mob(EntityId(5)), Some(&expected[1]));
    assert_eq!(
        t.hub().mobs().collect::<Vec<_>>(),
        [&expected[0], &expected[1]]
    );

    // The activations go to the players told who are still there: Bob left meanwhile.
    t.registry.leave(&mut t.store, SessionId(2)).unwrap();
    let activated = t
        .registry
        .activate_mobs(t.hub, &[EntityId(3), EntityId(5)], &spawned.told);
    assert_eq!(recipients(&activated).into_iter().collect::<Vec<_>>(), [1]);
    assert_eq!(
        to(&activated, 1),
        [EntityId(3), EntityId(5)].map(|mob| WorldEvent::MobActivated { mob })
    );

    // Carol comes later: per mob its birth and its activation, nothing more while the mobs are
    // where and as they were born.
    t.join(3, carol);
    let shown = t.registry.show_mobs(SessionId(3), now).unwrap();
    assert_eq!(
        to(&shown, 3),
        [
            WorldEvent::MobSpawned(expected[0].clone()),
            WorldEvent::MobActivated { mob: EntityId(3) },
            WorldEvent::MobSpawned(expected[1].clone()),
            WorldEvent::MobActivated { mob: EntityId(5) },
        ]
    );
    assert_eq!(recipients(&shown).len(), 1, "Carol alone");

    // Alice's ability hurts both, and they chase her once awake. Dave, who comes after, is shown
    // each where it runs, chasing Alice, with the health the hit left.
    let hit = t
        .registry
        .strike(SessionId(1), Strike::Ability, None, now, &|_| true)
        .unwrap();
    assert_eq!(hit.hits, 2);
    let left: Vec<f64> = to(&hit.events, 1)
        .into_iter()
        .map(|event| match event {
            WorldEvent::MobHit { health_after, .. } => health_after,
            other => panic!("a mob's hit: {other:?}"),
        })
        .collect();
    assert!(
        left.iter()
            .all(|health| *health <= HEALTH - combat.player_damage * combat.ability_factor)
    );
    t.registry.tick(now + ai.wake);
    t.join(4, dave);
    let later = now + ai.wake + Duration::from_millis(100);
    let shown = to(&t.registry.show_mobs(SessionId(4), later).unwrap(), 4);
    assert_eq!(
        kinds(&shown),
        [
            "spawned",
            "activated",
            "moved",
            "state",
            "health",
            "spawned",
            "activated",
            "moved",
            "state",
            "health"
        ]
    );
    for (mob, health) in [(EntityId(3), left[0]), (EntityId(5), left[1])] {
        assert!(shown.contains(&WorldEvent::MobState {
            mob,
            state: MobState::Chase {
                target: EntityId(1)
            }
        }));
        assert!(shown.contains(&WorldEvent::MobHealth { mob, health }));
    }
    for event in &shown {
        if let WorldEvent::MobMoved { velocity, .. } = event {
            assert!((velocity[0].hypot(velocity[2]) - ai.chase_speed()).abs() < 1e-3);
        }
    }

    // !despawn: every player present is told, the next arrival gets none, and a late activation
    // sends nothing.
    let removed = t.registry.despawn_mobs(SessionId(1), later).unwrap();
    assert_eq!(removed.removed, 2);
    for session in [1, 3, 4] {
        let gone: Vec<EntityId> = to(&removed.events, session)
            .into_iter()
            .map(|event| match event {
                WorldEvent::MobRemoved { mob, .. } => mob,
                other => panic!("a removal: {other:?}"),
            })
            .collect();
        assert_eq!(gone, [EntityId(3), EntityId(5)]);
    }
    assert!(
        t.registry
            .activate_mobs(t.hub, &[EntityId(3)], &[SessionId(1)])
            .is_empty()
    );
    assert_eq!(
        t.registry
            .despawn_mobs(SessionId(1), later)
            .unwrap()
            .removed,
        0
    );
    assert!(
        t.registry
            .show_mobs(SessionId(4), later)
            .unwrap()
            .is_empty()
    );
    assert_eq!(t.hub().mob_count(), 0);
}

#[test]
fn a_world_keeps_a_bounded_number_of_mobs() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    let now = Instant::now();
    let spider = || mob("spider", HEALTH);
    let (offsets, max) = (tuning().admin_spawn.offsets.len(), tuning().world.max_mobs);
    // One spawn places at most one mob per offset.
    let spawned = t
        .registry
        .spawn_mobs(SessionId(1), spider(), 10, now)
        .unwrap();
    assert_eq!(spawned.mobs.len(), offsets);
    while t.hub().mob_count() + offsets <= max {
        t.registry
            .spawn_mobs(SessionId(1), spider(), 5, now)
            .unwrap();
    }
    let held = t.hub().mob_count();
    assert!(held <= max);
    let next = t.registry.next_entity_id();
    assert!(matches!(
        t.registry.spawn_mobs(SessionId(1), spider(), 5, now),
        Err(WorldError::TooManyMobs { world, held: kept }) if world == t.hub && kept == held
    ));
    assert_eq!(t.hub().mob_count(), held);
    // The refusal drew no id.
    assert_eq!(t.registry.next_entity_id(), EntityId(next.0 + 1));
    // A seed without a usable health is refused before anything.
    for health in [f64::NAN, f64::INFINITY, 0.0, -1.0] {
        assert!(matches!(
            t.registry
                .spawn_mobs(SessionId(1), mob("spider", health), 1, now),
            Err(WorldError::InvalidMaxHealth)
        ));
    }
}

#[test]
fn a_hurt_mob_that_gave_up_is_whole_again_at_home() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    // Bob's client still loads the world: he is told everything and never chased.
    let bob = PlayerSeed::new(bob).with_loading(true);
    t.registry
        .join_hub(&mut t.store, SessionId(2), bob)
        .unwrap();
    let start = Instant::now();
    let spawned = t
        .registry
        .spawn_mobs(SessionId(1), fae(), 1, start)
        .unwrap();
    let mob = spawned.mobs[0].clone();
    // Alice hurts it and leaves: it gives up and walks home.
    let hit = t
        .registry
        .strike(SessionId(1), Strike::Ability, None, start, &|_| true)
        .unwrap();
    assert!(matches!(
        to(&hit.events, 2)[..],
        [WorldEvent::MobHit { mob: id, died: false, .. }] if id == mob.entity
    ));
    t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    let mut told = Vec::new();
    let mut now = start;
    while now < start + Duration::from_secs(20) {
        now += TICK;
        told.extend(to(&t.registry.tick(now), 2));
    }
    let home = WorldEvent::MobState {
        mob: mob.entity,
        state: MobState::Idle,
    };
    let idle = told.iter().position(|event| *event == home).expect("home");
    assert_eq!(
        told.get(idle + 1),
        Some(&WorldEvent::MobHealed {
            mob: mob.entity,
            health: mob.max_health,
        })
    );
}

#[test]
fn mobs_that_chase_one_player_stand_apart_around_it() {
    // Owner check O5 of 2026-10-23: five mobs after one player bunched into one spot.
    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    let start = Instant::now();
    let her = [1.5, 32.0, -0.5];
    t.registry
        .move_player(
            SessionId(1),
            Position::new(her[0], her[1], her[2]),
            Rotation::default(),
            [0.0; 3],
        )
        .unwrap();
    let spawned = t
        .registry
        .spawn_mobs(SessionId(1), fae(), 5, start)
        .unwrap();
    assert_eq!(spawned.mobs.len(), 5);
    // Four seconds of ticks: they wake, chase Alice, who stands still, and reach her.
    let mut now = start;
    for _ in 0..100 {
        now += TICK;
        t.registry.tick(now);
    }
    let shown = to(&t.registry.show_mobs(SessionId(1), now).unwrap(), 1);
    let places: Vec<[f32; 3]> = shown
        .iter()
        .filter_map(|event| match event {
            WorldEvent::MobMoved {
                position, velocity, ..
            } => {
                assert_eq!(*velocity, [0.0; 3], "standing");
                Some(*position)
            }
            _ => None,
        })
        .collect();
    assert_eq!(places.len(), 5);
    for (i, a) in places.iter().enumerate() {
        let reach = trove_content::tables::Behaviour::DEFAULT.reach;
        assert!(distance(*a, her) <= reach, "{a:?} within reach");
        for b in &places[i + 1..] {
            assert!(distance(*a, *b) >= 1.0, "{a:?} and {b:?} apart");
        }
    }
}

#[test]
fn a_fighting_shooters_slows_reach_a_later_arrival_as_they_stand() {
    use trove_world::MobAttack;

    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    let start = Instant::now();
    let firefly = mob("firefly", HEALTH).with_attack(MobAttack::Ranged(firefly_attack()));
    let mob = t
        .registry
        .spawn_mobs(SessionId(1), firefly, 1, start)
        .unwrap()
        .mobs[0]
        .clone();
    // It fights Alice until it walks round her in a shot: both of its slows are on.
    let (mut walking, mut casting) = (false, false);
    let mut now = start;
    while !(walking && casting) {
        now += TICK;
        assert!(
            now < start + Duration::from_secs(60),
            "never walking in a shot"
        );
        for event in to(&t.registry.tick(now), 1) {
            match event {
                WorldEvent::MobPace { slow, .. } => walking = slow.is_some(),
                WorldEvent::MobCast { slow, .. } => casting = slow.is_some(),
                WorldEvent::MobState { .. } => walking = false,
                _ => {}
            }
        }
    }
    // One who comes now is told its chase, then its walking slow and the shot's, each counting
    // the other as the players present were told them.
    let shown = to(&t.registry.show_mobs(SessionId(1), now).unwrap(), 1);
    let state = shown
        .iter()
        .position(|event| matches!(event, WorldEvent::MobState { .. }))
        .unwrap();
    let firefly = firefly_attack();
    assert_eq!(
        shown[state + 1..state + 3],
        [
            WorldEvent::MobPace {
                mob: mob.entity,
                slow: Some(firefly.walk_slow),
                casting: false,
                size: 1,
            },
            WorldEvent::MobCast {
                mob: mob.entity,
                ability: mob.ability,
                slow: Some(firefly.cast_slow),
                walking: true,
                size: 2,
            },
        ]
    );
}

/// Install-gated (`TROVE_INSTALL`), counts and field values only: the roster mobs' 0x0A capsules
/// and the class bullets' 0xAE f7, f10 and f14 hold the census's (docs/abilities-plan.md step 6b).
#[test]
fn the_roster_reads_capsules_from_0x0a_and_the_class_bullets_hold_the_censuss_0xae_fields() {
    use trove_content::tables::UseKind;
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = trove_world::WorldContent::from_install(&install, "en").expect("its content");
    let kinds = &content.mob_kinds;
    let bodies: Vec<_> = kinds.values().filter_map(|kind| kind.body).collect();
    assert_eq!((bodies.len(), kinds.len()), (41, 41));
    assert!(
        bodies
            .iter()
            .all(|body| (body.mask, body.group) == (208, 4))
    );
    let uses = &content.abilities;
    let (mut bullets, mut unturned_bullets) = (0, 0);
    for class in uses.classes() {
        for path in uses.class_abilities(class) {
            let Some(UseKind::Shooter(shooter)) = uses.get(path).map(|ability| &ability.kind)
            else {
                continue;
            };
            let unturned = path.contains("/icemage/") || path.ends_with("/basic_attack_bow");
            for bullet in &shooter.bullets {
                let prefab = content.prefabs.get(bullet);
                let Some(projectile) = prefab.and_then(|prefab| prefab.projectile.as_ref()) else {
                    continue;
                };
                bullets += 1;
                unturned_bullets += usize::from(unturned);
                assert_eq!((projectile.pierce, projectile.group), (0, 0x40), "{bullet}");
                assert!(!(unturned && projectile.faces_flight), "{bullet}");
            }
        }
    }
    // The ice mage's two and the bow's five, among the class shooters' 30.
    assert_eq!((unturned_bullets, bullets), (7, 30));
}
