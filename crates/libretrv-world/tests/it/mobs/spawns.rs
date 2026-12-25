//! Mob spawns, what a later player is shown of them, the bound per world, a mob's way home and
//! its chase.

use super::*;

/// The mob ids of the births among `events` to `session`.
fn births_to(events: &[libretrv_world::Outgoing], session: u64) -> Vec<EntityId> {
    let born = to(events, session)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::MobSpawned(view) => Some(view.entity),
            _ => None,
        });
    born.collect()
}

#[test]
fn players_see_only_near_mobs() {
    let world = tuning().world;
    let (enter, leave) = (world.mob_view_enter, world.mob_view_leave);
    let mut t = Harness::new();
    let (alice, bob, carol) = (t.account("Alice"), t.account("Bob"), t.account("Carol"));
    t.join(1, alice);
    t.join(2, bob);
    let now = Instant::now();
    let step = |t: &mut Harness, session: u64, x: f32, z: f32| {
        let at = Position::new(x, 32.0, z);
        let moved = t
            .registry
            .move_player(SessionId(session), at, Rotation::default(), [0.0; 3]);
        moved.unwrap();
    };
    step(&mut t, 1, 1.5, -0.5);
    step(&mut t, 2, 151.5, -0.5);
    // A mob born beside Alice is told to her alone, one beside Bob to him alone.
    let ours = t.registry.spawn_mobs(SessionId(1), fae(), 1, now).unwrap();
    let mob = ours.mobs[0].entity;
    assert_eq!(recipients(&ours.events), [1].into());
    let his = t.registry.spawn_mobs(SessionId(2), fae(), 1, now).unwrap();
    assert_eq!(recipients(&his.events), [2].into());
    // Carol, who comes in at the spawn beside Alice, is shown Alice's mob alone.
    t.join(3, carol);
    let shown = t.registry.show_mobs(SessionId(3), now).unwrap();
    assert_eq!(births_to(&shown, 3), [mob]);
    // Alice's hit on it goes to those shown it.
    let x = ours.mobs[0].position[0];
    step(&mut t, 1, x - 1.5, ours.mobs[0].position[2]);
    let everyone = |_: EntityId| true;
    let hit = t
        .registry
        .strike(SessionId(1), Strike::Ability, None, now, &everyone);
    let hit = hit.unwrap();
    assert_eq!(hit.hits, 1);
    let told = hit
        .events
        .iter()
        .filter(|out| matches!(out.event, WorldEvent::MobHit { .. }));
    assert_eq!(
        recipients(&told.cloned().collect::<Vec<_>>()),
        [1, 3].into()
    );
    // Bob, coming near, is shown it within the enter radius and told it is gone past the leave
    // radius, but not in the band between, whichever way he comes.
    let z = ours.mobs[0].position[2];
    let band = (enter + leave) / 2.0;
    let mut tick = 0;
    let mut walk = |t: &mut Harness, away: f32| {
        step(t, 2, x + away, z);
        tick += 1;
        let told = t.registry.tick(now + TICK * tick);
        let gone = to(&told, 2).into_iter().filter(
            |event| matches!(event, WorldEvent::MobRemoved { mob: gone, .. } if *gone == mob),
        );
        (births_to(&told, 2).contains(&mob), gone.count())
    };
    assert_eq!(walk(&mut t, band), (false, 0), "not yet in sight");
    assert_eq!(walk(&mut t, enter - 1.0), (true, 0), "in sight");
    assert_eq!(walk(&mut t, band), (false, 0), "still in sight");
    assert_eq!(walk(&mut t, leave + 1.0), (false, 1), "out of sight");
    assert_eq!(walk(&mut t, band), (false, 0), "not yet in sight again");
}

#[test]
fn spawned_mobs_reach_late_arrivals() {
    let (offsets, combat, ai) = (&tuning().admin_spawn.offsets, &tuning().combat, tuning().ai);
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
            // Each stands on the ground under its spot (libretrv_world::mobs::settle): this fixture's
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
                velocity: [0.0; 3],
                max_health: HEALTH,
                health: HEALTH,
                mods: Vec::new(),
                slots: Vec::new(),
                speed: tuning().ai.speed,
                told: Vec::new(),
                tags: Vec::new(),
                name: None,
                level: None,
                owner: None,
                from: None,
                ai_flags: 0,
                scale: 1.0,
                added: Vec::new(),
                affixes: Vec::new(),
                delve: None,
                team: 2,
                stance: libretrv_world::mobs::Stance::Walks,
            }
        })
        .collect();
    assert_eq!(spawned.mobs, expected);
    let births: Vec<WorldEvent> = expected
        .iter()
        .map(|view| WorldEvent::MobSpawned(Box::new(view.clone())))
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
        [EntityId(3), EntityId(5)].map(|mob| WorldEvent::MobActivated {
            mob,
            fighting: false,
        })
    );

    // Carol comes later: per mob its birth and its activation, nothing more while the mobs are
    // where and as they were born.
    t.join(3, carol);
    let shown = t.registry.show_mobs(SessionId(3), now).unwrap();
    assert_eq!(
        to(&shown, 3),
        [
            WorldEvent::MobSpawned(Box::new(expected[0].clone())),
            WorldEvent::MobActivated {
                mob: EntityId(3),
                fighting: false,
            },
            WorldEvent::MobSpawned(Box::new(expected[1].clone())),
            WorldEvent::MobActivated {
                mob: EntityId(5),
                fighting: false,
            },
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
    t.registry.tick(now + MOB_WAKE);
    t.join(4, dave);
    let later = now + MOB_WAKE + Duration::from_millis(100);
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
fn world_caps_mob_count() {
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
fn mob_heals_walking_home() {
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
    let hurt_by = match to(&hit.events, 2)[..] {
        [
            WorldEvent::MobHit {
                mob: id,
                died: false,
                health_after,
                ..
            },
        ] if id == mob.entity => mob.max_health - health_after,
        ref other => panic!("{other:?}"),
    };
    t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    let mut told = Vec::new();
    let mut now = start;
    while now < start + Duration::from_secs(20) {
        now += TICK;
        told.extend(
            to(&t.registry.tick(now), 2)
                .into_iter()
                .map(|event| (now, event)),
        );
    }
    // Home, it heals: twice its most on HealthRegen in its `HealingState`, its walking slow at 0
    // and its key the walking slow's next.
    let heal = |event: &WorldEvent| match *event {
        WorldEvent::MobHealing {
            mob: id,
            regen,
            size,
        } if id == mob.entity => Some((regen, size)),
        _ => None,
    };
    let (at, healing) = told
        .iter()
        .enumerate()
        .find_map(|(at, (_, event))| Some((at, heal(event)?)))
        .expect("home");
    assert_eq!(healing, (Some((2.0 * mob.max_health) as f32), 2));
    // It is whole again a tenth of that a second on (`FUN_1408c2810`), then idle, its heal
    // off and its walking slow back.
    let healed = told[at..].iter().find_map(|(when, event)| match *event {
        WorldEvent::MobHealed {
            mob: id,
            health,
            size,
        } if id == mob.entity => Some((*when, health, size)),
        _ => None,
    });
    let (whole_at, health, size) = healed.expect("whole");
    assert_eq!((health, size), (mob.max_health, 1));
    let lost = hurt_by / mob.max_health;
    let took = (whole_at - told[at].0).as_secs_f64();
    assert!(
        (took - lost / 0.2).abs() <= 2.0 * TICK.as_secs_f64(),
        "{took} {lost}"
    );
    assert!(!told.iter().any(|(_, event)| matches!(
        event,
        WorldEvent::MobState { mob: id, state: MobState::Idle } if *id == mob.entity
    )));
}

#[test]
fn chasing_mobs_stand_apart() {
    // Five mobs chasing one player stand apart, not bunched into one spot.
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
        let reach = libretrv_content::tables::Behaviour::DEFAULT.reach;
        assert!(distance(*a, her) <= reach, "{a:?} within reach");
        for b in &places[i + 1..] {
            assert!(distance(*a, *b) >= 1.0, "{a:?} and {b:?} apart");
        }
    }
}

#[test]
fn shooter_slows_reach_late_arrival() {
    use libretrv_world::MobAttack;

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
