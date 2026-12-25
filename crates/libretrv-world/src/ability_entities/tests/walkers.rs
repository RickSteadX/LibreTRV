//! Walking minions: chickens, creatures, a walker's channel, self-cast and draw gate, and
//! drains.

use super::*;

/// A rig whose player 1 wears [`RING_KEY`] throwing one chicken: a `meleeBasic` minion, full at its
/// birth, of made-up numbers, alive 12 s.
fn chicken_rig() -> (Rig, EntityId) {
    wearing_chicken(&[], Vec::new(), |content| content)
}

/// [`chicken_rig`] with the f14 `mods`, `also` beside it and its content changed by `change`.
fn wearing_chicken(
    mods: &[&str],
    also: Vec<Prefab>,
    change: impl FnOnce(WorldContent) -> WorldContent,
) -> (Rig, EntityId) {
    let ring = Ring {
        radius: 1.0,
        velocity: [0.0, 4.0, 3.0],
        offset: [0.0, 0.5, 0.0],
    };
    wearing_ring_in((ring, 1), (chicken(), 12.0), (&[], also), (mods, change))
}

/// What a rig told session 1 of a walker (at, ...).
#[derive(Default)]
struct WalkerRun {
    uses: Vec<(u64, u8)>,
    /// Its abilities told cooled.
    cooled: Vec<(u64, String)>,
    /// Its hits: the target and the amount.
    hits: Vec<(u64, EntityId, f64)>,
    /// Its bullets' births: their velocity.
    shots: Vec<(u64, [f32; 3])>,
    worn: Vec<BlockPos>,
    /// Who took an effect of it.
    marked: Vec<EntityId>,
    /// The highest its feet were told, -infinity if never.
    highest: f32,
}

/// [`WalkerRun`] of the walker `id`, `ticks` each 40 ms, its dice landing at `roll` at each.
fn walker_run(rig: &mut Rig, id: EntityId, roll: f32, ticks: std::ops::Range<u64>) -> WalkerRun {
    let mut run = WalkerRun {
        highest: f32::NEG_INFINITY,
        ..WalkerRun::default()
    };
    for tick in ticks {
        let ms = 10 + tick * 40;
        rig.instance().sim.dice = Dice::landing_at(roll);
        for event in to(&rig.tick(ms), 1) {
            match event {
                WorldEvent::MinionUsed { minion, slot } if *minion == id => {
                    run.uses.push((ms, *slot));
                }
                WorldEvent::MinionCooled { minion, path } if *minion == id => {
                    run.cooled.push((ms, path.clone()));
                }
                WorldEvent::MobHit {
                    mob,
                    attacker,
                    amount,
                    ..
                } if *attacker == id => run.hits.push((ms, *mob, *amount)),
                WorldEvent::BulletFired {
                    owner, velocity, ..
                } if *owner == id => run.shots.push((ms, *velocity)),
                WorldEvent::BlockDamaged { pos, .. } => run.worn.push(*pos),
                WorldEvent::EffectAdded { holder, caster, .. } if *caster == id => {
                    run.marked.push(*holder);
                }
                WorldEvent::MobMoved { mob, position, .. } if *mob == id => {
                    run.highest = run.highest.max(position[1]);
                }
                _ => {}
            }
        }
    }
    run
}

/// A chicken walks to the nearest foe past a `noaggro` one, stops at its reach, goes at 12 s.
#[test]
fn chicken_walks_to_nearest_foe() {
    let (mut rig, alice) = chicken_rig();
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let ignored = MobSeed {
        prefab: Some(Arc::new(Prefab {
            path: "npc/test/ignored".into(),
            tags: vec![NO_AGGRO.into()],
            ..Prefab::default()
        })),
        ..standing_mob()
    };
    rig.mob_at(ignored, 5.5, 0.5);
    let far = rig.mob_at(standing_mob(), 12.5, 0.5);
    let told = ring_key(&mut rig, alice, 10);
    let view = sown(&told)[0].clone();
    assert_ne!(view.velocity, [0.0; 3]);
    assert_eq!((view.health, view.start), (Some(100.0), None));
    let id = view.entity;
    let (mut chases, mut stops, mut used, mut rose) = (Vec::new(), Vec::new(), 0, false);
    let (mut nearer, mut gone_at) = (None, None);
    for tick in 1..320u64 {
        // A mob comes nearer than the one it stands at.
        if tick == 150 {
            nearer = Some(rig.mob_at(standing_mob(), 10.5, 0.5));
        }
        let ms = 10 + tick * 40;
        let told = rig.tick(ms);
        let now = rig.at(ms);
        let sim = &rig.instance().sim;
        // Each of its foes, and no one else, is one asked for alone.
        let foes: BTreeSet<EntityId> = (sim.foes(id, now, |_| true).into_iter())
            .map(|(foe, _)| foe)
            .collect();
        let alone = (0..id.0 + 20).map(EntityId);
        let alone = alone.filter(|&entity| sim.foe(id, entity, now).is_some());
        assert_eq!(foes, alone.collect(), "{ms}");
        for event in to(&told, 1) {
            match event {
                WorldEvent::WalkerState { minion, state, .. } if *minion == id => {
                    chases.push(*state);
                }
                WorldEvent::MobVelocity { mob, velocity } if *mob == id => {
                    rose |= velocity[1] > 0.0;
                }
                WorldEvent::MobMoved {
                    mob,
                    position,
                    velocity,
                    ..
                } if *mob == id && *velocity == [0.0; 3] => stops.push(*position),
                WorldEvent::MinionUsed { minion, .. } if *minion == id => used += 1,
                WorldEvent::AbilityEntityGone { entity, .. } if *entity == id => {
                    gone_at.get_or_insert(ms);
                }
                _ => {}
            }
        }
    }
    assert!(rose, "told its velocity on its way up");
    let chase = |target| MobState::Chase { target };
    assert_eq!(chases, [chase(far), chase(nearer.unwrap())]);
    let stop = stops
        .iter()
        .find(|at| (at[0] - 12.5).hypot(at[2] - 0.5) <= 2.0);
    assert!(stop.is_some_and(|at| near(at[1], GROUND)), "{stops:?}");
    assert!(used > 2, "one use a 0.5 s action, {used}");
    assert!(
        (12_000..12_100).contains(&(gone_at.unwrap() - 10)),
        "{gone_at:?}"
    );
}

/// A chicken beside another player makes no target of a player: with no mob near, it wanders at a
/// walk and fights no one, in a world without PvP.
#[test]
fn chicken_ignores_players() {
    let (mut rig, alice) = chicken_rig();
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    rig.place(2, 4.5, 0.5);
    let told = ring_key(&mut rig, alice, 10);
    let id = sown(&told)[0].entity;
    let mut walked = false;
    for tick in 1..290u64 {
        for event in to(&rig.tick(10 + tick * 40), 1) {
            match event {
                WorldEvent::WalkerState { minion, .. }
                | WorldEvent::MinionUsed { minion, .. }
                | WorldEvent::PlayerHurt {
                    attacker: minion, ..
                } => {
                    assert_ne!(*minion, id, "{event:?}");
                }
                WorldEvent::MobMoved { mob, velocity, .. }
                    if *mob == id && *velocity != [0.0; 3] =>
                {
                    assert!(near(velocity[0].hypot(velocity[2]), 6.0 * 0.3));
                    walked = true;
                }
                _ => {}
            }
        }
    }
    assert!(walked);
}

/// A walker nearer its target than its 0xDE f0 backs away, then stands at or under its hold.
#[test]
fn walker_backs_off_when_close() {
    let creature = Prefab {
        behaviour: Some(Behaviour {
            class: "meleeBasic".into(),
            reach: 2.0,
            near: 1.5,
            give_up: 1.0,
            ..Behaviour::DEFAULT
        }),
        ..chicken()
    };
    let ring = still_ring(1.0);
    let (mut rig, alice) = wearing_ring_in(
        (ring, 1),
        (creature, 12.0),
        (&[], Vec::new()),
        (&[], |content: WorldContent| content),
    );
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let told = ring_key(&mut rig, alice, 10);
    let view = sown(&told)[0].clone();
    let mob = rig.mob_at(standing_mob(), view.position[0] + 0.5, view.position[2]);
    let now = rig.at(0);
    let foe = rig.instance().sim.at(mob, now).unwrap();
    assert!(crate::mobs::distance(view.position, foe) < 1.5);
    let (mut backed, mut stood) = (false, None);
    for tick in 1..100u64 {
        for event in to(&rig.tick(10 + tick * 40), 1) {
            if let WorldEvent::MobMoved {
                mob,
                position,
                velocity,
                ..
            } = event
                && *mob == view.entity
            {
                backed |= velocity[0] < 0.0;
                stood = (*velocity == [0.0; 3]).then_some(*position);
            }
        }
    }
    assert!(backed, "it moves off the mob");
    let stood = stood.expect("it stops");
    let away = crate::mobs::distance(stood, foe);
    // Its hold, reach^2 - 0.3 * (reach^2 - near^2).
    assert!((1.5..=3.475f32.sqrt()).contains(&away), "{away}");
}

/// EV14: a `minionShooter` (the Tomb Raiser's pet3, f0 3, f1 6, f3 0) runs into its f1 and there
/// stands or circles its target as a `shootattack` does, never running off past it.
#[test]
fn pet3_circles_its_target_within_f1() {
    let creature = Prefab {
        behaviour: Some(Behaviour {
            class: Behaviour::MINION_SHOOTER.into(),
            near: 3.0,
            reach: 6.0,
            give_up: 5.0,
            back_away: 0.0,
            follow: 1.0,
            wide: None,
        }),
        ..chicken()
    };
    let (mut rig, alice) = wearing_ring_in(
        (still_ring(1.0), 1),
        (creature, 60.0),
        (&[], Vec::new()),
        (&[], |content: WorldContent| content),
    );
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let told = ring_key(&mut rig, alice, 10);
    let view = sown(&told)[0].clone();
    let mob = rig.mob_at(
        unhurt_standing_mob(),
        view.position[0] + 12.0,
        view.position[2],
    );
    let now = rig.at(0);
    let foe = rig.instance().sim.at(mob, now).unwrap();
    let (mut within, mut sideways, mut farthest) = (false, 0, 0.0f32);
    for tick in 1..1_000u64 {
        for event in to(&rig.tick(10 + tick * 40), 1) {
            let WorldEvent::MobMoved {
                mob: moved,
                position,
                velocity,
                ..
            } = event
            else {
                continue;
            };
            if *moved != view.entity {
                continue;
            }
            let away = crate::mobs::distance(*position, foe);
            within |= away <= 6.0;
            if !within {
                continue;
            }
            farthest = farthest.max(away);
            // Moving at a right angle to the line to its target: circling.
            let speed = velocity[0].hypot(velocity[2]);
            let (dx, dz) = (foe[0] - position[0], foe[2] - position[2]);
            let along = (velocity[0] * dx + velocity[2] * dz) / (speed * dx.hypot(dz));
            if speed > 0.0 && along.abs() < 0.3 {
                sideways += 1;
            }
        }
    }
    assert!(within, "it runs into its f1");
    assert!(sideways > 0, "it circles its target");
    assert!(farthest <= 6.5, "it keeps within its f1: {farthest}");
}

/// A chicken's use hits each mob in its shape once per use, with its stats under its spawn's mod.
#[test]
fn chicken_hits_once_per_use() {
    const MOD: &str = "abilities/test/chicken_mod";
    const PECK: &str = "abilities/test/chicken_peck";
    let modifier = modifier(12, 1, 1.0, "minionmod");
    let stats = EffectDetail::Stats(StatEffect {
        modifiers: vec![modifier],
        holder_is_source: false,
    });
    let hit = DamageInfo {
        damage_type: 0,
        factor: 2.0,
        text: 4,
        ..DamageInfo::DEFAULT
    };
    let peck = Prefab {
        path: prefab_key(PECK),
        hits: vec![(
            0x6C,
            0,
            DamageParameters {
                hit,
                on_hit: String::new(),
                second_effect: String::new(),
            },
        )],
        melee: Some(MeleeVolume {
            shape: MeleeShape::Sphere { radius: 2.0 },
            bone: None,
        }),
        swing: Some(Box::new(BrainSwing {
            state: "melee".into(),
            slow: Some(0.5),
            ..BrainSwing::default()
        })),
        ..Prefab::default()
    };
    let path = swing_path(PECK, 0.8, &[(0.2, "hit_begin"), (0.6, "hit_end")]);
    let (mut rig, alice) = wearing_chicken(
        &[MOD],
        vec![effect(MOD, 0x110, -1.0, &[], stats), peck],
        |mut content| {
            let key = (prefab_key(THROWN), prefab_key(PECK));
            // Another creature's swing of the same ability, with no window, is not this one's.
            let other = (prefab_key("abilities/other"), prefab_key(PECK));
            let others = swing_path(PECK, 0.8, &[]);
            content.swings = [(key, path), (other, others)].into_iter().collect();
            content
        },
    );
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let mob = rig.mob_at(standing_mob(), 6.5, 0.5);
    let far = rig.mob_at(standing_mob(), 60.5, 0.5);
    let told = ring_key(&mut rig, alice, 10);
    let id = sown(&told)[0].entity;
    let sheet = to(&told, 1).into_iter().find_map(|event| match event {
        WorldEvent::MobSheetChanged { mob, change } if *mob == id => Some(change.clone()),
        _ => None,
    });
    let sheet = sheet.expect("told in its birth's frame");
    assert_eq!((sheet.added[0].0, sheet.size), (2, 1));
    assert_eq!(sheet.added[0].1.modifier.stat, 12);
    let (mut uses, mut slows, mut hits) = (Vec::new(), Vec::new(), Vec::new());
    for tick in 1..150u64 {
        let ms = 10 + tick * 40;
        for event in to(&rig.tick(ms), 1) {
            match event {
                WorldEvent::MinionUsed { minion, .. } if *minion == id => uses.push(ms),
                WorldEvent::MobCast { mob, slow, .. } if *mob == id => slows.push((ms, *slow)),
                WorldEvent::MobHit {
                    mob,
                    attacker,
                    amount,
                    text,
                    owner,
                    ..
                } if *attacker == id => {
                    assert_eq!((*text, *owner), (4, Some(alice)));
                    hits.push((ms, *mob, *amount));
                }
                _ => {}
            }
        }
    }
    assert!(uses.len() >= 2, "{uses:?}");
    assert!(uses[1] - uses[0] >= 800, "a use plays out: {uses:?}");
    assert_eq!(slows[0], (uses[0], Some(0.5)));
    assert_eq!(slows[1].1, None);
    assert!((800..880).contains(&(slows[1].0 - uses[0])), "{slows:?}");
    let in_use = |use_at: u64| {
        hits.iter()
            .filter(move |hit| (use_at..use_at + 800).contains(&hit.0))
    };
    let first: Vec<_> = in_use(uses[0]).collect();
    assert_eq!(first.len(), 1, "{hits:?}");
    assert!((200..=240).contains(&(first[0].0 - uses[0])), "{hits:?}");
    assert_eq!(first[0].1, mob);
    assert!(hits.iter().all(|hit| hit.1 != far));
    assert_eq!(in_use(uses[1]).count(), 1, "{hits:?}");
    // Its stat 0 * f12 * stat 12, its 1 and the mod's 1.
    assert_eq!(first[0].2, 200.0, "{hits:?}");
}

/// A creature draws a sequence by weight and uses each ability in turn in its own slot.
#[test]
fn creature_draws_weighted_sequence_in_turn() {
    const CUT: &str = "abilities/test/creature_cut";
    const STOMP: &str = "abilities/test/creature_stomp";
    const FLING: &str = "abilities/test/creature_fling";
    const STAR: &str = "abilities/test/creature_star";
    let damage = |factor| DamageInfo {
        damage_type: 0,
        factor,
        text: 4,
        ..DamageInfo::DEFAULT
    };
    let stomped = DamageInfo {
        block_damage: 10,
        power: Some(500),
        ..damage(3.0)
    };
    let wedge = MeleeShape::Wedge {
        near: 4.0,
        far: 4.0,
        length: 8.0,
        height: 2.0,
    };
    let cut = brain_swing(CUT, damage(2.0), MeleeShape::Sphere { radius: 6.0 }, 0.0);
    let UseKind::Shooter(thrower) = shooter(10.0, 2.0).kind else {
        unreachable!()
    };
    let fling = Prefab {
        path: prefab_key(FLING),
        shooter: Some(Box::new(Shooter {
            bullets: vec![STAR.into()],
            ..thrower
        })),
        ..Prefab::default()
    };
    let star = projectile(STAR, 0x40F, None, hit(0, ""), 0.0);
    let run = |roll, mobs: bool| {
        let creature = Prefab {
            sequences: vec![
                brain_sequence(&[CUT, STOMP], 2),
                brain_sequence(&[CUT], 1),
                brain_sequence(&[FLING], 1),
            ],
            ..chicken()
        };
        let ring = still_ring(1.0);
        let stomp = brain_swing(STOMP, stomped, wedge, 0.0);
        let swings = [
            (
                CUT,
                swing_path(CUT, 0.4, &[(0.1, "hit_begin"), (0.2, "hit_end")]),
            ),
            (STOMP, swing_path(STOMP, 0.8, &[(0.2, "hit"), (0.4, "hit")])),
        ];
        let shot = ShotEvent {
            time: 0.2,
            origin: [0.0, 1.0, 0.0],
        };
        let times = ShotTimes {
            duration: 0.5,
            interruptible: None,
            shots: vec![shot],
            sides: false,
        };
        let (mut rig, alice) = wearing_ring_in(
            (ring, 1),
            (creature, 12.0),
            (&[], vec![cut.clone(), stomp, fling.clone(), star.clone()]),
            (&[], |mut content: WorldContent| {
                content.swings = swings
                    .into_iter()
                    .map(|(ability, path)| ((prefab_key(THROWN), prefab_key(ability)), path))
                    .collect();
                content.shots = [((prefab_key(THROWN), prefab_key(FLING)), times)]
                    .into_iter()
                    .collect();
                content
            }),
        );
        rig.join(2);
        rig.place(1, 0.5, 0.5);
        let mob = rig.mob_at(standing_mob(), 4.5, 0.5);
        let told = if mobs {
            rig.spawn(EntitySpawn::new(THROWN, [2.5, GROUND, 0.5], mob), 10)
        } else {
            ring_key(&mut rig, alice, 10)
        };
        let view = sown(&told)[0].clone();
        let filled: Vec<&str> = view.items.iter().map(|(_, path)| path.as_str()).collect();
        assert_eq!(
            (filled.as_slice(), view.slots),
            (&[CUT, STOMP, FLING][..], 16)
        );
        let run = walker_run(&mut rig, view.entity, roll, 1..100);
        (mob, run)
    };
    // 0.1 * 4 lands in the first, of weight 2.
    let (mob, first) = run(0.1, false);
    let uses = &first.uses;
    assert_eq!(
        uses[..4].iter().map(|used| used.1).collect::<Vec<_>>(),
        [0, 1, 0, 1]
    );
    assert!((400..480).contains(&(uses[1].0 - uses[0].0)), "{uses:?}");
    assert!(first.shots.is_empty(), "{:?}", first.shots);
    let within = |from: u64, to: u64| {
        first
            .hits
            .iter()
            .filter(move |hit| (from..to).contains(&hit.0))
            .map(|hit| (hit.1, hit.2))
            .collect::<Vec<_>>()
    };
    assert_eq!(within(uses[0].0, uses[1].0), [(mob, 100.0)]);
    // Its two `hit`s take the mob once; a player's walker wears no block.
    assert_eq!(within(uses[1].0, uses[2].0), [(mob, 150.0)]);
    assert!(first.worn.is_empty(), "{:?}", first.worn);
    // The same creature cast by a mob wears each block of its stomp once.
    let (_, mobs) = run(0.1, true);
    let stomps = mobs.uses.iter().filter(|used| used.1 == 1).count();
    let in_stomp = mobs.worn.len() / stomps.max(1);
    assert!(in_stomp > 0, "{:?} {:?}", mobs.uses, mobs.worn);
    let once: BTreeSet<_> = mobs.worn.iter().take(in_stomp).collect();
    assert_eq!(once.len(), in_stomp, "{:?}", mobs.worn);
    // 0.6 * 4 in the second.
    let (_, second) = run(0.6, false);
    assert!(second.uses.iter().take(4).all(|used| used.1 == 0));
    assert!(second.shots.is_empty() && second.worn.is_empty());
    // 0.9 * 4 in the third: its one bullet at its shot event, at the mob.
    let (_, third) = run(0.9, false);
    assert!(third.uses.iter().take(3).all(|used| used.1 == 2));
    assert!(third.hits.is_empty(), "{:?}", third.hits);
    let shots = &third.shots;
    assert_eq!(
        shots.iter().filter(|shot| shot.0 < third.uses[1].0).count(),
        1,
        "{shots:?}"
    );
    assert!((200..=240).contains(&(shots[0].0 - third.uses[0].0)));
    assert!(shots[0].1[0] > 9.0, "at the mob: {shots:?}");
}

/// A `minionMelee` of `also` beside its usual components with a 1.5 s type-4 strike at a mob 4
/// blocks from its owner: what it told, and the mob.
fn cooling_creature(also: &[u64]) -> (WalkerRun, EntityId) {
    const STRIKE: &str = "abilities/test/creature_strike";
    let strike = DamageInfo {
        damage_type: 4,
        factor: 2.0,
        text: 4,
        ..DamageInfo::DEFAULT
    };
    let mut swing = brain_swing(STRIKE, strike, MeleeShape::Sphere { radius: 6.0 }, 1.5);
    swing.hits[0].2.on_hit = prefab_key(MARK);
    let marks = EffectDetail::Stats(StatEffect {
        modifiers: Vec::new(),
        holder_is_source: false,
    });
    let mark = effect(MARK, 0x110, 5.0, &[], marks);
    let base = chicken();
    let creature = Prefab {
        components: [base.components.as_slice(), also].concat(),
        behaviour: Some(Behaviour {
            class: "minionMelee".into(),
            reach: 2.0,
            give_up: 1.0,
            ..Behaviour::DEFAULT
        }),
        sequences: vec![brain_sequence(&[STRIKE], 1)],
        ..base
    };
    let path = swing_path(STRIKE, 0.3, &[(0.1, "hit")]);
    let ring = still_ring(1.0);
    let gear = ClassGear {
        preferred_damage_type: Some(0),
        ..ClassGear::default()
    };
    let (mut rig, alice) = wearing_ring_in(
        (ring, 1),
        (creature, 12.0),
        (&[], vec![swing, mark]),
        (&[], |mut content: WorldContent| {
            content.swings = [((prefab_key(THROWN), prefab_key(STRIKE)), path)]
                .into_iter()
                .collect();
            content.with_class_gear([("knight".to_owned(), gear)].into_iter().collect())
        }),
    );
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let mob = rig.mob_at(standing_mob(), 4.5, 0.5);
    let told = ring_key(&mut rig, alice, 10);
    let id = sown(&told)[0].entity;
    (walker_run(&mut rig, id, 0.5, 1..120), mob)
}

/// A minion's type-4 hit is its owner's class's, and an f23 cooling holds its next use.
#[test]
fn cooling_ability_holds_creature() {
    let (run, mob) = cooling_creature(&[0x112]);
    assert!(run.uses.len() >= 2, "{:?}", run.uses);
    for (pair, cooled) in run.uses.windows(2).zip(&run.cooled) {
        assert!(
            (1500..1640).contains(&(pair[1].0 - pair[0].0)),
            "{:?}",
            run.uses
        );
        assert!(
            cooled.0 - pair[0].0 >= 1500 && cooled.0 <= pair[1].0,
            "{cooled:?}"
        );
        assert_eq!(cooled.1, "abilities/test/creature_strike");
    }
    assert!(run.cooled.len() + 1 >= run.uses.len(), "{:?}", run.cooled);
    assert_eq!((run.hits[0].1, run.hits[0].2), (mob, 100.0));
    assert_eq!(run.marked[0], mob);
    let (run, _) = cooling_creature(&[]);
    assert!(
        run.uses.len() >= 2 && run.cooled.is_empty(),
        "{:?}",
        run.cooled
    );
}

const DRAIN: &str = "abilities/test/minion_drain";

/// A `minionMelee` channelling flames, tagged `tags`, with a drain of 8 a second, and a mob if
/// `mob`: the rig and the minion.
fn flaming_creature(tags: &[&str], mob: bool, more: Vec<Prefab>) -> (Rig, EntityId) {
    let hit = DamageParameters {
        hit: DamageInfo {
            damage_type: 0,
            factor: 0.1,
            ..DamageInfo::DEFAULT
        },
        on_hit: String::new(),
        second_effect: String::new(),
    };
    let flame = Prefab {
        path: prefab_key(FLAME),
        components: vec![0x184],
        hits: vec![(0x184, 6, hit)],
        channel: Some(Box::new(ChannelUse {
            state: "melee".into(),
            volume: Some(MeleeVolume {
                shape: MeleeShape::Sphere { radius: 3.0 },
                bone: None,
            }),
            period: 0.25,
            mods: Vec::new(),
            cooldown: 0.0,
            at_event: true,
            most: 50,
            heal: HealingParameters::default(),
            unread: false,
        })),
        ..Prefab::default()
    };
    let drain = Drain {
        period: 1.0,
        health: 8,
        ..Drain::default()
    };
    let drain = effect(DRAIN, 0x25E, -1.0, &[], EffectDetail::Drain(drain));
    let base = chicken();
    let creature = Prefab {
        components: [base.components.as_slice(), &[0x140]].concat(),
        behaviour: Some(Behaviour {
            class: "minionMelee".into(),
            reach: 2.0,
            give_up: 1.0,
            ..Behaviour::DEFAULT
        }),
        sequences: vec![brain_sequence(&[FLAME], 1)],
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: vec![prefab_key(DRAIN)],
        }),
        tags: [&[NO_AGGRO][..], tags]
            .concat()
            .iter()
            .map(|&t| t.into())
            .collect(),
        ..base
    };
    let path = swing_path(FLAME, 10.0, &[(0.1, "start_fire")]);
    let ring = still_ring(1.0);
    let (mut rig, alice) = wearing_ring_in(
        (ring, 1),
        (creature, 30.0),
        (&[], [vec![flame, drain], more].concat()),
        (&[], |mut content: WorldContent| {
            content.swings = [((prefab_key(THROWN), prefab_key(FLAME)), path)]
                .into_iter()
                .collect();
            content
        }),
    );
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    if mob {
        rig.mob_at(standing_mob(), 4.5, 0.5);
    }
    let told = ring_key(&mut rig, alice, 10);
    let id = sown(&told)[0].entity;
    (rig, id)
}

/// A walker channels flames within its reach, and its drain kills it at 12 s.
#[test]
fn walker_flames_until_drained() {
    let (mut rig, id) = flaming_creature(&[], true, Vec::new());
    assert!(rig.view().content().abilities.engine_ready(CHARM));
    let (mut used, mut hits, mut health, mut deaths, mut gone) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new(), None);
    for tick in 1..340u64 {
        let ms = 10 + tick * 40;
        for event in to(&rig.tick(ms), 1) {
            match event {
                WorldEvent::MinionUsed { minion, .. } if *minion == id => used.push(ms),
                WorldEvent::MobHit { attacker, .. } if *attacker == id => hits.push(ms),
                WorldEvent::MobHealth { mob, health: now } if *mob == id => {
                    health.push((ms, *now));
                }
                WorldEvent::MobHit { mob, died, .. } if *mob == id => deaths.push((ms, *died)),
                WorldEvent::AbilityEntityGone { entity, .. } if *entity == id => {
                    gone.get_or_insert(ms);
                }
                WorldEvent::ExperienceGained { .. } => panic!("a kill at {ms}"),
                _ => {}
            }
        }
    }
    // The channel: 14 ticks of its first use, 0.25 s apart from 0.1 s in, none from 3.6 s on.
    assert!(used.len() >= 2, "{used:?}");
    let first: Vec<u64> = (hits.iter())
        .map(|&ms| ms - used[0])
        .filter(|&since| since < used[1] - used[0])
        .collect();
    assert_eq!(first.len(), 14, "{first:?}");
    assert!((100..140).contains(&first[0]), "{first:?}");
    assert!(
        first
            .windows(2)
            .all(|pair| (210..=290).contains(&(pair[1] - pair[0])))
    );
    assert!(used[1] - used[0] >= 3_600, "{used:?}");
    // The drain: 92 at its birth, 84 at 1 s down to 4 at 11 s, then its death at 12 s, told once.
    let born = 10;
    let expected: Vec<(u64, f64)> = (1..=11)
        .map(|n: u32| (born + 1_000 * u64::from(n), 92.0 - 8.0 * f64::from(n)))
        .collect();
    assert_eq!(health, expected);
    assert_eq!(deaths, [(born + 12_000, true)]);
    assert_eq!(gone, Some(born + 12_080));
    // Tagged `nodrain`, it is untouched at 20 s.
    let (mut rig, id) = flaming_creature(&["nodrain"], false, Vec::new());
    for tick in 1..510u64 {
        for event in to(&rig.tick(10 + tick * 40), 1) {
            let drained = matches!(event, WorldEvent::MobHealth { mob, .. }
                | WorldEvent::MobHit { mob, .. } if *mob == id);
            assert!(!drained, "{event:?}");
        }
    }
    assert!(
        rig.view()
            .sim
            .ents
            .vitals
            .get(&id)
            .is_some_and(|v| v.alive())
    );
    // On a player the same drain takes nothing.
    let player = rig.registry.player(SessionId(1)).unwrap().entity;
    let applied = rig.outside(20_410, |instance, now| {
        instance
            .sim
            .apply((player, player, None), DRAIN, Via::Applier, now)
    });
    // Held, and told to no one.
    assert!(applied.events.is_empty() && matches!(applied.outcome(), Some(Outcome::Added(_))));
    for tick in 0..100u64 {
        for event in to(&rig.tick(20_450 + tick * 40), 1) {
            let hurt = matches!(
                event,
                WorldEvent::PlayerHurt { .. } | WorldEvent::MobHealth { .. }
            );
            assert!(!hurt, "{event:?}");
        }
    }
}

// a walker's self-cast on touch

const EXPLODE: &str = "abilities/test/ft7_explode";
const EXPLODE_SPAWNER: &str = "abilities/test/ft7_explosion_spawner";
const EXPLOSION: &str = "abilities/test/ft7_explosion";
const EXPLODE_END: &str = "abilities/test/ft7_lifetime";

/// A `minionMelee` whose one use, behind `gate`, explodes at itself, and a mob 7 off: the rig, the
/// walker and the mob.
fn exploding_walker(gate: BrainShape) -> (Rig, EntityId, EntityId) {
    let cast = SelfCast {
        state: "ranged_shoot".into(),
        effects: vec![prefab_key(EXPLODE_SPAWNER), prefab_key(EXPLODE_END)],
        cooldown: 0.0,
        cooldown_vfx: String::new(),
        cooldown_sound: String::new(),
        cost: 0,
        field_8: true,
        deferred: false,
        consumes: false,
        field_11: true,
        weapon_check: false,
        field_16: false,
        toggle: false,
        toggle_wait: 0.0,
        field_19: f64::MIN,
        field_20: true,
        charges: 1,
    };
    let explode = Prefab {
        path: prefab_key(EXPLODE),
        components: vec![SELF_CAST_USE, 0x11E],
        self_cast: Some(Box::new(cast)),
        brain_use: Some("AreaPhysics".into()),
        brain_shape: Some(gate),
        ..Prefab::default()
    };
    let end = Prefab {
        path: prefab_key(EXPLODE_END),
        components: vec![0x220],
        sets_removal: Some(0.001),
        ..Prefab::default()
    };
    let base = chicken();
    // Its 0x140 makes it a holder, as the decoy's.
    let creature = Prefab {
        components: [base.components.as_slice(), &[0x140]].concat(),
        behaviour: Some(Behaviour {
            class: "minionMelee".into(),
            reach: 2.0,
            give_up: 5.0,
            ..Behaviour::DEFAULT
        }),
        sequences: vec![brain_sequence(&[EXPLODE], 1)],
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: Vec::new(),
        }),
        ..base
    };
    let ring = still_ring(1.0);
    let more = vec![
        explode,
        end,
        spawner(EXPLODE_SPAWNER, EXPLOSION, &[]),
        blast(EXPLOSION, 3.0, 10),
    ];
    let (mut rig, alice) = wearing_ring((ring, 1), (creature, 30.0), (&[], more));
    assert!(rig.view().content().abilities.engine_ready(CHARM));
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let mob = rig.mob_at(standing_mob(), 7.5, 0.5);
    let told = ring_key(&mut rig, alice, 10);
    let id = sown(&told)[0].entity;
    (rig, id, mob)
}

/// A walker's self-cast on touch explodes once at the mob and removes it.
#[test]
fn walker_explodes_once_on_touch() {
    let at_bone = BrainShape {
        shape: MeleeShape::Sphere { radius: 1.0 },
        bone: Some("VFX_muzzle_right".into()),
        offset: [0.0; 3],
    };
    let (mut rig, id, mob) = exploding_walker(at_bone);
    let (mut used, mut hits, mut gone, mut death) = (Vec::new(), Vec::new(), None, false);
    for tick in 1..100u64 {
        let ms = 10 + tick * 40;
        let before = rig.view().sim.at(id, rig.at(ms));
        for event in to(&rig.tick(ms), 1) {
            match event {
                WorldEvent::MinionUsed { minion, .. } if *minion == id => {
                    used.push((ms, before));
                }
                WorldEvent::MobHit { mob: hit, .. } if *hit == mob => hits.push(ms),
                WorldEvent::MobHit { mob, died, .. } if *mob == id => death |= *died,
                WorldEvent::AbilityEntityGone { entity, .. } if *entity == id => {
                    gone.get_or_insert(ms);
                }
                _ => {}
            }
        }
    }
    assert_eq!(used.len(), 1, "{used:?}");
    let (at, place) = used[0];
    // It walked from beside its owner to within its hand's reach of the mob.
    let x = place.expect("placed")[0];
    assert!(at > 500 && (5.0..7.5).contains(&x), "{at} {x}");
    // Its explosion hits at its first tick, the use's next.
    assert_eq!(hits, [at + 40], "{hits:?}");
    assert_eq!(gone, Some(at + 40));
    assert!(!death);
    // At its feet, 0.1 wide: it closes within its reach of 2, asking, but not to the gate's 0.6.
    let at_feet = BrainShape {
        shape: MeleeShape::Sphere { radius: 0.1 },
        bone: None,
        offset: [0.0; 3],
    };
    let (mut rig, id, _) = exploding_walker(at_feet);
    let mut nearest = f32::MIN;
    for tick in 1..100u64 {
        let ms = 10 + tick * 40;
        for event in to(&rig.tick(ms), 1) {
            let acts = match event {
                WorldEvent::MinionUsed { minion, .. } => *minion == id,
                WorldEvent::AbilityEntityGone { entity, .. } => *entity == id,
                _ => false,
            };
            assert!(!acts, "{event:?}");
        }
        nearest = nearest.max(rig.view().sim.at(id, rig.at(ms)).expect("placed")[0]);
    }
    assert!((5.5..6.9).contains(&nearest), "{nearest}");
}

// a walker's draw gate: shape and playable state

const GL11_SWING: &str = "abilities/test/gl11_swing";
const GL11_UNPLAYED: &str = "abilities/test/gl11_unplayed";

/// A skeleton's swing at `path`: a 0x6C capsule r 0.2 * 2.45 behind an `AreaPhysics` 0x11E
/// capsule r 0.5 * 2.5, both at an `AP_damage` its rig lacks (the install's skeleton).
fn skeleton_swing(path: &str) -> Prefab {
    let bone = Some("AP_damage".to_owned());
    let hit = DamageInfo {
        damage_type: 0,
        factor: 1.0,
        text: 4,
        ..DamageInfo::DEFAULT
    };
    let shape = MeleeShape::Lengthwise {
        radius: 0.2,
        length: 2.45,
    };
    let swing = brain_swing(path, hit, shape, 0.0);
    let gate = BrainShape {
        shape: MeleeShape::Lengthwise {
            radius: 0.5,
            length: 2.5,
        },
        bone: bone.clone(),
        offset: [0.0; 3],
    };
    Prefab {
        brain_use: Some("AreaPhysics".into()),
        brain_shape: Some(gate),
        melee: Some(MeleeVolume { shape, bone }),
        ..swing
    }
}

/// A `minionMelee` of [`GL11_SWING`] and [`GL11_UNPLAYED`] by a mob on a step `step` high: what it
/// told over `ticks`, and the mob.
fn gated_walker(
    sequences: Vec<Sequence>,
    step: i32,
    ticks: std::ops::Range<u64>,
) -> (WalkerRun, EntityId) {
    use libretrv_content::tables::CreatureSwings;
    let base = chicken();
    let creature = Prefab {
        behaviour: Some(Behaviour {
            class: "minionMelee".into(),
            reach: 2.0,
            give_up: 5.0,
            ..Behaviour::DEFAULT
        }),
        sequences,
        ..base
    };
    let ring = still_ring(1.0);
    let swings = vec![skeleton_swing(GL11_SWING), skeleton_swing(GL11_UNPLAYED)];
    let (mut rig, alice) = wearing_ring_in(
        (ring, 1),
        (creature, 30.0),
        (&[], swings),
        (&[], |mut content: WorldContent| {
            let path = swing_path(GL11_SWING, 0.4, &[(0.1, "hit_begin"), (0.3, "hit_end")]);
            let swings: CreatureSwings = [((prefab_key(THROWN), prefab_key(GL11_SWING)), path)]
                .into_iter()
                .collect();
            content.swings = swings.with_absent(THROWN, GL11_UNPLAYED);
            content
        }),
    );
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let cells: Vec<[i32; 3]> = (0..step).map(|y| [7, 32 + y, 0]).collect();
    rig.wall(&cells);
    let top = GROUND + step as f32;
    let (place, still) = (Position::new(4.5, top, 0.5), Rotation::default());
    let moved = rig
        .registry
        .move_player(SessionId(2), place, still, [0.0; 3]);
    moved.unwrap();
    let body = Body {
        shape: Shape::Capsule(Capsule::of_prefab(0.8, 2.2)),
        ..Body::MOB
    };
    let seed = MobSeed {
        body,
        ..standing_mob()
    };
    let mob = rig.mobs(2, seed, 1)[0];
    let feet = rig.view().sim.at(mob, rig.at(0)).expect("born");
    assert!(near(feet[0], 7.5) && near(feet[1], top), "{feet:?}");
    let told = ring_key(&mut rig, alice, 10);
    let id = sown(&told)[0].entity;
    (walker_run(&mut rig, id, 0.5, ticks), mob)
}

/// A walker uses only what its gate finds and a state its rig plays.
#[test]
fn walker_draws_only_gated_effects() {
    let (run, mob) = gated_walker(vec![brain_sequence(&[GL11_SWING], 1)], 1, 1..75);
    assert!(
        run.hits.iter().any(|&(_, hit, _)| hit == mob),
        "{:?}",
        run.hits
    );
    let highest = run.highest;
    assert!((GROUND - 0.1..GROUND + 0.5).contains(&highest), "{highest}");
    let (run, _) = gated_walker(vec![brain_sequence(&[GL11_SWING], 1)], 2, 1..75);
    assert!(run.uses.is_empty(), "{:?}", run.uses);
    let both = vec![
        brain_sequence(&[GL11_UNPLAYED], 5),
        brain_sequence(&[GL11_SWING], 1),
    ];
    // Twelve action times of 0.5 s.
    let (run, mob) = gated_walker(both, 0, 1..150);
    assert!(run.uses.len() >= 6, "{:?}", run.uses);
    for (k, &(at, slot)) in run.uses.iter().enumerate() {
        assert_eq!(slot, 1, "{:?}", run.uses);
        let next = run.uses.get(k + 1).map_or(u64::MAX, |&(next, _)| next);
        let after = |&(when, hit, _): &(u64, EntityId, f64)| hit == mob && when >= at;
        let after = |hit: &(u64, EntityId, f64)| after(hit) && hit.0 < next;
        assert!(run.hits.iter().any(after), "{at}: {:?}", run.hits);
    }
    let (run, _) = gated_walker(vec![brain_sequence(&[GL11_UNPLAYED], 5)], 0, 1..150);
    assert!(run.uses.is_empty(), "{:?}", run.uses);
}

// the drain on a player's energy and on any minion

/// A drain takes a player's energy to 0 and ends its parent, and another chained on kills a minion.
#[test]
fn drain_kills_minion() {
    let path = |name: &str| prefab_key(&format!("abilities/test/tr4_{name}"));
    let (p, s, d, kill) = ["p", "s", "d", "kill"].map(path).into();
    let (debt, share, stop) = ["debt", "share", "stop"].map(path).into();
    let list = ApplyEffects {
        effects: vec![s.clone(), d.clone()],
        field_7: vec![d.clone()],
        held: true,
        ends_children: true,
        ..ApplyEffects::default()
    };
    let stat = |stat, op, amount| Modifier {
        stat,
        op,
        amount,
        ..cast_slow()
    };
    let no_regen = StatEffect {
        modifiers: vec![stat(ENERGY_REGEN as i64, 4, 0.0)],
        holder_is_source: false,
    };
    let drain = |period, health, energy| {
        EffectDetail::Drain(Drain {
            period,
            health,
            energy,
            ..Drain::default()
        })
    };
    let more = vec![
        effect(&p, 0x5C, -1.0, &[], EffectDetail::Apply(list)),
        effect(&s, 0x110, -1.0, &[], EffectDetail::Stats(no_regen)),
        effect(&d, 0x25E, -1.0, &[], drain(0.1, 0, (5, 0.0, true))),
        effect(&kill, 0x25E, -1.0, &[], drain(1.0, 40, (0, 0.0, false))),
        effect(&debt, 0x25E, 1.2, &[], drain(0.5, 0, (20, 0.0, false))),
        effect(&share, 0x25E, 0.05, &[], drain(0.1, 0, (0, 1.0, false))),
        effect(&stop, 0x25E, -1.0, &[], drain(0.1, 0, (5, 0.0, true))),
    ];
    let (mut rig, minion) = flaming_creature(&[], false, more);
    let alice = rig.registry.player(SessionId(1)).unwrap().entity;
    let mut applied = rig.outside(100, |instance, now| {
        let player = instance.sim.players.get_mut(&SessionId(1)).unwrap();
        let _ = (player.stats).set(Source::Class, vec![stat(MAX_ENERGY as i64, 1, 100.0)]);
        let stats = player.energy_stats();
        let _ = player.energy(now).set(50, stats);
        let sim = &mut instance.sim;
        sim.apply((alice, alice, None), &p, Via::Applier, now)
    });
    let (mut energy, mut ended, mut deaths) = (Vec::new(), Vec::new(), Vec::new());
    for tick in 3..100u64 {
        let ms = 10 + tick * 40;
        // 84 at 1 s and 76 at 2 s of its own, the other's 40 at 2.5 s; 28 at 3 s, then its death.
        if ms == 2_530 {
            let kills =
                |sim: &mut Sim, now| sim.apply((minion, alice, None), &kill, Via::Applier, now);
            applied = rig.outside(2_500, |instance, now| kills(&mut instance.sim, now));
        }
        let events = [applied.events.split_off(0), rig.tick(ms)].concat();
        for (to, event) in events.iter().map(|out| (out.to.0, &out.event)) {
            match event {
                WorldEvent::EnergySet { energy: left, .. } => energy.push((to, ms, *left)),
                WorldEvent::EffectStatsChanged { .. } if to == 2 => ended.push(ms),
                WorldEvent::MobHit { mob, died, .. } if *died && *mob == minion => deaths.push(ms),
                _ => {}
            }
        }
    }
    // A take each 0.1 s from its add, the first tick at or past each, 45 down to 0, then the end.
    let late = |n: u64, &(to, ms, _): &(u64, u64, i32)| {
        to == 1 && ms.checked_sub(100 * n).is_some_and(|late| late < 40)
    };
    assert!((1..).zip(&energy).all(|(n, take)| late(n, take)));
    let left: Vec<i32> = energy.iter().map(|(_, _, left)| *left).collect();
    assert_eq!(left, [45, 40, 35, 30, 25, 20, 15, 10, 5, 0]);
    assert!(matches!(ended[..], [_, 1_100..1_140]), "{ended:?}");
    assert!(!rig.view().effects().on(alice).any(|held| held.prefab == p));
    assert_eq!(deaths, [3_530, 3_530]);
    // Each drain on alone, regenerating nothing, from `start` energy at `from`: what it sets.
    let sets = |rig: &mut Rig, from: u64, start: i32, drain: &str| {
        let applied = rig.outside(from, |instance, now| {
            let player = instance.sim.players.get_mut(&SessionId(1)).unwrap();
            let stats = player.energy_stats();
            let _ = player.energy(now).set(start, stats);
            let sim = &mut instance.sim;
            let _ = sim.apply((alice, alice, None), &s, Via::Applier, now);
            sim.apply((alice, alice, None), drain, Via::Applier, now)
        });
        let ticks = (1..40).flat_map(|tick| rig.tick(from + tick * 40));
        let events = applied.events.into_iter().chain(ticks.collect::<Vec<_>>());
        let set = |out: Outgoing| match out.event {
            WorldEvent::EnergySet { energy, .. } if out.to.0 == 1 => Some(energy),
            _ => None,
        };
        events.filter_map(set).collect::<Vec<i32>>()
    };
    assert_eq!(sets(&mut rig, 4_000, 50, &debt), [30, 10, -10]);
    assert_eq!(sets(&mut rig, 6_000, 100, &share), [0]);
    assert!(sets(&mut rig, 8_000, 0, &stop).is_empty());
    assert!(
        !rig.view()
            .effects()
            .on(alice)
            .any(|held| held.prefab == stop)
    );
}
