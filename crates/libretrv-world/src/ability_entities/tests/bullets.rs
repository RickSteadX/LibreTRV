//! Bullets and falling projectiles, as the server and the client fly them.

use super::*;

#[test]
fn bullet_hits_mob_in_path() {
    let mut rig = Rig::new(vec![shooter(30.0, 1.0)], vec![bullet(0.25, "")]);
    let (alice, bob) = (rig.join(1), rig.join(2));
    let mobs = rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 1000.0), 2);
    rig.wall(&[[2, 33, 2]]);
    let shot = rig.fire(alice, [0.5, 33.2, 0.5], [2.0, 0.0, 0.0], 7, 0);
    // Its spawn alone: its birth sweeps the steps that begin within a tick, to x 2.5, and meets
    // nothing.
    let open = fired(&shot);
    assert!(matches!(
        to(&shot, 2)[..],
        [WorldEvent::BulletFired { bullet, owner, team, draw: 7, prefab, origin, velocity, life, .. }]
            if *bullet == open && *owner == alice && *team == PLAYER_TEAM && *prefab == prefab_key(BULLET)
                && *origin == [0.5, 33.2, 0.5] && *velocity == [30.0, 0.0, 0.0]
                && *life == Duration::from_secs(1)
    ));
    // The other meets the wall at x 2, 0.05 s on, in a step its birth sweeps: it stops there.
    let walled = fired(&rig.fire(bob, [0.5, 33.2, 2.5], [1.0, 0.0, 0.0], 8, 0));
    // The open bullet's ray enters the mob's capsule (the default body, radius 0.8 about a core
    // up to 1.04 above its feet) at x 2.716, 0.074 s on. That is in the step from 2/30 s, which
    // begins before the tick after the one at 40 ms, so that one sweeps it.
    let first = rig.tick(40);
    assert_eq!(mobs_hit(&first), [mobs[0]]);
    assert!(matches!(
        to(&first, 1).iter().find(|event| matches!(event, WorldEvent::MobHit { .. })),
        Some(WorldEvent::MobHit { attacker, kind: HitKind::Shot, amount, .. })
            if *attacker == alice && *amount == 100.0
    ));
    let [(entity, at)] = gone(&first)[..] else {
        panic!("{first:?}");
    };
    assert_eq!(entity, walled);
    assert!(near(at[0], 2.0 - REST_OFFSET) && near(at[2], 2.5), "{at:?}");
    // The hit bullet is gone a tick after its hit, where it rests: its entry, 0.001 out along
    // the capsule's normal.
    let second = rig.tick(80);
    let [(entity, at)] = gone(&second)[..] else {
        panic!("{second:?}");
    };
    assert_eq!(entity, open);
    assert!(near(at[0], 2.715_18) && near(at[1], 33.200_2), "{at:?}");
    assert!(mobs_hit(&second).is_empty());
}

#[test]
fn fast_bullet_stops_at_wall() {
    let mut rig = Rig::new(vec![shooter(170.0, 1.0)], vec![bullet(0.25, "")]);
    let alice = rig.join(1);
    rig.mob(1);
    rig.wall(&[[2, 33, 0]]);
    // At 170 blocks/s a step is 5.7 blocks: the wall's face at x 2 and the mob's body, met from
    // x 2.72, lie in its first step, which its birth sweeps.
    let shot = rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, 0);
    let bullet = fired(&shot);
    let next = rig.tick(40);
    assert!(mobs_hit(&next).is_empty());
    let [(entity, at)] = gone(&next)[..] else {
        panic!("{next:?}");
    };
    assert_eq!(entity, bullet);
    assert!(
        near(at[0], 2.0 - REST_OFFSET) && near(at[1], 33.2) && near(at[2], 0.5),
        "{at:?}"
    );
    assert!(mobs_hit(&rig.tick(80)).is_empty());
}

#[test]
fn bullet_speed_uses_stat_27() {
    let mut rig = Rig::new(vec![shooter(30.0, 1.0)], vec![bullet(0.25, "")]);
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[PROJECTILE_SPEED] = 2.0;
        seed
    });
    let mob = rig.mob(1);
    let shot = rig.fire(alice, [0.5, 33.2, 0.5], [2.0, 0.0, 0.0], 1, 0);
    let told = to(&shot, 1);
    let WorldEvent::BulletFired {
        bullet, velocity, ..
    } = told[0]
    else {
        panic!("{told:?}");
    };
    assert_eq!(*velocity, [60.0, 0.0, 0.0]);
    // At 60 blocks/s it meets the mob's body at x 2.72 0.037 s on, in its second step, which
    // begins within a tick of its birth: the hit goes with its spawn.
    assert_eq!(mobs_hit(&shot), [mob]);
    let [(entity, _)] = gone(&rig.tick(40))[..] else {
        panic!("not gone");
    };
    assert_eq!(entity, *bullet);
}

#[test]
fn expired_bullet_goes_next_tick() {
    let mut rig = Rig::new(vec![shooter(30.0, 0.1)], vec![bullet(0.25, "")]);
    let alice = rig.join(1);
    let shot = fired(&rig.fire(alice, [0.5, 33.2, 0.5], [0.0, 0.0, 1.0], 1, 0));
    assert!(gone(&rig.tick(40)).is_empty());
    assert!(gone(&rig.tick(80)).is_empty());
    let [(entity, at)] = gone(&rig.tick(120))[..] else {
        panic!("not gone");
    };
    assert_eq!(entity, shot);
    // Where its life ended: 0.1 s at 30 blocks/s.
    assert!(near(at[2], 3.5), "{at:?}");
}

#[test]
fn player_fire_rate_is_capped() {
    let mut rig = Rig::new(vec![shooter(30.0, 1.0)], vec![bullet(0.25, "")]);
    let (alice, bob) = (rig.join(1), rig.join(2));
    let from = [0.5, 33.2, 0.5];
    for (draw, ms) in [(1, 0), (2, 0), (3, 1)] {
        fired(&rig.fire(alice, from, [0.0, 0.0, 1.0], draw, ms));
    }
    assert!(rig.fire(alice, from, [0.0, 0.0, 1.0], 4, 50).is_empty());
    // Another player's cap is its own; the first's frees a bullet 0.1 s after each.
    fired(&rig.fire(bob, from, [0.0, 0.0, 1.0], 5, 50));
    fired(&rig.fire(alice, from, [0.0, 0.0, 1.0], 6, 100));
    // No bullet for a shooter the content does not hold, or a shot of no direction.
    let none = rig.outside(300, |instance, now| {
        let aim = (from, [1.0, 0.0, 0.0]);
        instance.fire(shot(alice, "abilities/test/none", 5, aim, now), now)
    });
    assert!(none.is_empty());
    assert!(rig.fire(alice, from, [0.0; 3], 6, 300).is_empty());
}

#[test]
fn far_origin_uses_stand_in() {
    let mut rig = Rig::new(vec![shooter(30.0, 1.0)], vec![bullet(0.25, "")]);
    let alice = rig.join(1);
    let far = rig.fire(alice, [9.5, 33.0, 0.5], [1.0, 0.0, 0.0], 1, 0);
    assert!(matches!(
        to(&far, 1)[..],
        [WorldEvent::BulletFired { origin, .. }] if *origin == [0.5, GROUND + BONE_HEIGHT, 0.5]
    ));
}

#[test]
fn bullet_effect_source_plus_one() {
    let mut rig = Rig::new(
        vec![shooter(30.0, 1.0)],
        vec![bullet(0.25, CHILL), bare(CHILL, 2.0)],
    );
    let alice = rig.join(1);
    let mob = rig.mob(1);
    let shot = fired(&rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, 0));
    let hit = rig.tick(40);
    let told = to(&hit, 1);
    let at = told
        .iter()
        .position(|event| matches!(event, WorldEvent::MobHit { .. }))
        .unwrap();
    let source = i64::try_from(shot.0 + 1).unwrap();
    // Its id + 1 names nothing: the effect's own id is a later one.
    assert!(matches!(
        told[at + 1],
        WorldEvent::EffectAdded { holder, effect, map: EffectMap::F0, source: Some(s), caster, from, transient: false, prefab, .. }
            if *holder == mob && *s == source && effect.0 > shot.0 + 1 && *caster == alice
                && *from == alice && *prefab == prefab_key(CHILL)
    ));
    let held: Vec<_> = rig.view().effects().on(mob).collect();
    assert_eq!(held.len(), 1);
    assert_eq!((held[0].map, held[0].source), (EffectMap::F0, Some(source)));
}

/// In a PvP world each ability entity takes the other player and never its caster, Alice: one
/// rig per case, Bob standing at (`x`, 0.5).
#[test]
fn pvp_entity_spares_caster() {
    // A bullet hits Bob and passes Alice: it leaves inside its owner's body, which it passes.
    fn bullet_hits(rig: &mut Rig, alice: EntityId, bob: EntityId) {
        fired(&rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, 0));
        let hit = rig.tick(40);
        assert!(matches!(
            to(&hit, 1)[..],
            [WorldEvent::PlayerHurt { victim, attacker, kind: HitKind::Shot, amount, .. }, ..]
                if *victim == bob && *attacker == alice && *amount == 100.0
        ));
    }
    // An explosion hurts Bob in range: both stand 1 block from it.
    fn explosion_hurts(rig: &mut Rig, alice: EntityId, bob: EntityId) {
        rig.spawn(EntitySpawn::new(BLAST, [1.5, GROUND, 0.5], alice), 0);
        assert_eq!(players_hurt(&rig.tick(40)), [bob]);
        // One 3.72 from Bob misses him: a player is met as a column of 0.5, not his capsule of
        // 0.6.
        rig.spawn(EntitySpawn::new(BLAST, [6.22, GROUND, 0.5], alice), 80);
        assert!(players_hurt(&rig.tick(120)).is_empty());
    }
    // A finder about Alice's entity takes Bob alone.
    fn finder_takes(rig: &mut Rig, alice: EntityId, bob: EntityId) {
        let birth = rig.spawn(EntitySpawn::new(IMPACT, [1.5, GROUND, 0.5], alice), 0);
        let entity = born(&birth)[0].entity;
        let hostile = finder_of(-1, 6.0, &[HOSTILE, HURTABLE], NONE);
        assert_eq!(rig.find(entity, &hostile, 0), [bob]);
        let friendly = finder_of(-1, 6.0, &[FRIENDLY], NONE);
        assert!(rig.find(entity, &friendly, 0).is_empty());
    }
    // A shield on Bob takes a bullet and only its shooter is told, of nothing dealt.
    fn shield_takes(rig: &mut Rig, alice: EntityId, bob: EntityId) {
        rig.outside(0, |instance, now| {
            instance.apply_effect((bob, bob, None), SHIELD, Via::Applier, now)
        });
        fired(&rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, 0));
        let hit = rig.tick(40);
        assert!(hurts(&to(&hit, 1)).is_empty() && hurts(&to(&hit, 2)).is_empty());
        let nothing = |event: &WorldEvent| matches!(event, WorldEvent::NothingDealt { .. });
        let dealt = WorldEvent::NothingDealt {
            attacker: alice,
            target: bob,
        };
        assert_eq!(told_of(&hit, 1, nothing), [&dealt]);
        assert!(told_of(&hit, 2, nothing).is_empty());
        // Used up, the shield goes with its removal.
        for session in [1, 2] {
            assert!(
                to(&hit, session).iter().any(
                    |e| matches!(e, WorldEvent::EffectRemoved { holder, .. } if *holder == bob)
                ),
                "{session}"
            );
        }
        assert!(rig.view().effects().on(bob).next().is_none());
    }
    type Check = fn(&mut Rig, EntityId, EntityId);
    let shot = || vec![shooter(30.0, 1.0)];
    let cases: [(Vec<AbilityUse>, Vec<Prefab>, f32, Check); 4] = [
        (shot(), vec![bullet(0.25, "")], 3.5, bullet_hits),
        (vec![], vec![blast(BLAST, 3.2, 100)], 2.5, explosion_hurts),
        (vec![], vec![impact(1.0, None)], 2.5, finder_takes),
        (shot(), vec![bullet(0.25, ""), shield()], 3.5, shield_takes),
    ];
    for (uses, prefabs, x, check) in cases {
        let mut rig = Rig::new(uses, prefabs);
        let (alice, bob) = (rig.join(1), rig.join(2));
        rig.pvp();
        rig.place(2, x, 0.5);
        check(&mut rig, alice, bob);
    }
}

#[test]
fn leaving_player_takes_bullets() {
    let mut rig = Rig::new(vec![shooter(30.0, 1.0)], vec![bullet(0.25, "")]);
    let alice = rig.join(1);
    rig.join(2);
    let shot = fired(&rig.fire(alice, [0.5, 33.2, 0.5], [0.0, 0.0, 1.0], 1, 0));
    let left = rig.registry.leave(&mut rig.store, SessionId(1)).unwrap();
    assert!(matches!(
        to(&left.events, 2)[..],
        [WorldEvent::AbilityEntityGone { entity, .. }, ..] if *entity == shot
    ));
    // The leaver, told of its birth, is gone and told nothing.
    assert!(gone(&left.events).is_empty(), "{:?}", left.events);
}

#[test]
fn entities_tick_after_mobs() {
    let mut rig = Rig::new(vec![shooter(30.0, 1.0)], vec![bullet(0.25, "")]);
    let alice = rig.join(1);
    let mob = rig.mob(1);
    let from = [0.5, 33.2, 0.5];
    // A first bullet provokes it at the tick at 40 ms: it chases its attacker once awake.
    fired(&rig.fire(alice, from, [1.0, 0.0, 0.0], 1, 0));
    assert_eq!(mobs_hit(&rig.tick(40)), [mob]);
    rig.tick(80);
    // The second meets it at the tick at 280 ms, the first it is awake at, where it sets off.
    fired(&rig.fire(alice, from, [1.0, 0.0, 0.0], 2, 240));
    let woke = rig.tick(280);
    let told = to(&woke, 1);
    let moved = told
        .iter()
        .position(
            |event| matches!(event, WorldEvent::MobMoved { mob: moving, .. } if *moving == mob),
        )
        .unwrap_or_else(|| panic!("it did not move: {told:?}"));
    let hit = told
        .iter()
        .position(|event| matches!(event, WorldEvent::MobHit { mob: hit, .. } if *hit == mob))
        .unwrap_or_else(|| panic!("no hit: {told:?}"));
    assert!(moved < hit, "{told:?}");
}

// falling projectiles

#[test]
fn falling_icicle_lands_on_block_below() {
    let mut rig = Rig::new(vec![], vec![icicle(), impact(1.0, None)]);
    let alice = rig.join(1);
    let height = 4.5;
    let spawn = EntitySpawn {
        scale: Some(0.5),
        mask: Some(TERRAIN_MASK),
        ..EntitySpawn::new(ICICLE, [0.5, GROUND + height, 0.5], alice)
    };
    let birth = rig.spawn(spawn, 0);
    let [view] = born(&birth)[..] else {
        panic!("{birth:?}");
    };
    let falling = view.entity;
    assert_eq!(
        (view.flies, view.scale, view.mask, view.caster, view.parent),
        (true, Some(0.5), Some(1), alice, None)
    );
    let fall = (2.0 * height / 24.0).sqrt();
    let (ms, landed) = (1..=30)
        .map(|k| 40 * k)
        .find_map(|ms| {
            let events = rig.tick(ms);
            born(&events).first().map(|view| (ms, (*view).clone()))
        })
        .expect("it never landed");
    // Its landing's step is swept at the last tick before the step begins, or the tick it begins
    // at: never after the fall's end, and at most a step and a tick before it.
    let seconds = ms as f32 / 1000.0;
    assert!(
        seconds <= fall + 1e-3 && seconds > fall - STEP_SECONDS - TICK.as_secs_f32(),
        "{seconds} for {fall}"
    );
    assert_eq!(landed.prefab, prefab_key(IMPACT));
    assert!(near(landed.position[1], GROUND) && near(landed.position[0], 0.5));
    assert_eq!(
        landed.stats.as_ref().map(|stats| stats.listed.clone()),
        Some(vec![1, 7])
    );
    // The icicle is gone at the next tick, where it landed.
    let [(entity, at)] = gone(&rig.tick(ms + 40))[..] else {
        panic!("the icicle stayed");
    };
    assert_eq!(entity, falling);
    assert!(near(at[1], GROUND + REST_OFFSET));
}

#[test]
fn mask_1_projectile_skips_mobs() {
    let mut rig = Rig::new(
        vec![],
        vec![projectile(
            SHARD,
            0x40F,
            Some(MeleeShape::Sphere { radius: 0.25 }),
            hit(100, ""),
            0.0,
        )],
    );
    let alice = rig.join(1);
    let mob = rig.mob(1);
    // Straight down through the mob's body at (3.5, 0.5), from 3 blocks above its feet at 30
    // blocks/s: the ground at 0.1 s.
    let drop = |mask: Option<i64>| EntitySpawn {
        velocity: [0.0, -30.0, 0.0],
        mask,
        ..EntitySpawn::new(SHARD, [3.5, GROUND + 3.0, 0.5], alice)
    };
    let birth = rig.spawn(drop(Some(TERRAIN_MASK)), 0);
    let shard = born(&birth)[0].entity;
    let mut events = birth;
    for ms in [40, 80, 120, 160, 200] {
        events.extend(rig.tick(ms));
    }
    // Mask 1 meets the blocks alone: it lands on the ground, the mob unhit.
    assert!(mobs_hit(&events).is_empty(), "{events:?}");
    let [(entity, at)] = gone(&events)[..] else {
        panic!("{events:?}");
    };
    assert_eq!(entity, shard);
    assert!(
        near(at[1], GROUND + REST_OFFSET) && near(at[0], 3.5),
        "{at:?}"
    );
    // Its own mask meets the mob on the same way, in a step its birth sweeps.
    assert_eq!(mobs_hit(&rig.spawn(drop(None), 200)), [mob]);
}

/// [`testmob`] whose body is `body`.
fn bodied(body: Body) -> MobSeed {
    MobSeed { body, ..testmob() }
}

#[test]
fn bullet_hits_capsule_or_grazes() {
    // A shapeless bullet, which meets bodies by its ray alone, at 170 blocks/s: both mobs lie in
    // the steps its birth sweeps.
    let mut rig = Rig::new(vec![shooter(170.0, 1.0)], vec![bullet_with(None)]);
    let alice = rig.join(1);
    rig.join(2);
    // Two made-up capsules of radius 1.25, whose cores' tops stand 1.3 and 1.2 below the ray at
    // y 35 (h - 1.21 above the feet).
    let capsule = |height| Body {
        shape: Shape::Capsule(Capsule::of_prefab(1.25, height)),
        ..Body::MOB
    };
    rig.mob_at(bodied(capsule(2.91)), 3.5, 0.5);
    let met = rig.mob_at(bodied(capsule(3.01)), 6.5, 0.5);
    let shot = rig.fire(alice, [0.5, 35.0, 0.5], [1.0, 0.0, 0.0], 1, 0);
    assert_eq!(mobs_hit(&shot), [met]);
    // It entered 0.35 before the second mob's axis, and rests 0.001 out along the normal
    // (-0.28, 0.96, 0).
    let [(_, at)] = gone(&rig.tick(40))[..] else {
        panic!("not gone");
    };
    let rest = [6.15 - 0.000_28, 35.000_96, 0.5];
    assert!(
        (0..3).all(|axis| (at[axis] - rest[axis]).abs() < 1e-4),
        "{at:?}"
    );
}

#[test]
fn bullet_born_inside_mob_hits() {
    let mut rig = Rig::new(vec![shooter(30.0, 1.0)], vec![bullet(0.25, "")]);
    let alice = rig.join(1);
    let mobs = rig.mobs(1, testmob(), 2);
    // Inside the first mob's body: the probe at its first step's start, in its spawn's frame.
    let inside = rig.fire(alice, [3.5, 33.0, 0.5], [1.0, 0.0, 0.0], 1, 0);
    assert_eq!(mobs_hit(&inside), [mobs[0]]);
    let [(_, at)] = gone(&rig.tick(40))[..] else {
        panic!("not gone");
    };
    // Where it was born, 0.001 back against its flight.
    assert!(
        near(at[0], 3.5 - REST_OFFSET) && near(at[1], 33.0),
        "{at:?}"
    );
    // 0.1 outside the second's, flying away: its ray never comes nearer.
    let mut away = rig.fire(alice, [4.4, 33.0, 2.5], [1.0, 0.0, 0.0], 2, 100);
    for ms in [120, 160, 200] {
        away.extend(rig.tick(ms));
    }
    assert!(mobs_hit(&away).is_empty(), "{away:?}");
}

#[test]
fn bullet_hits_first_mob_once() {
    let sphere = Some(MeleeShape::Sphere { radius: 0.5 });
    let mut rig = Rig::new(vec![shooter(170.0, 1.0)], vec![bullet_with(sphere)]);
    let alice = rig.join(1);
    rig.join(2);
    // The default bodies, radius 0.8: the ray at y 33 enters the first at x 2.7; the second,
    // 1.0 off the ray, is 0.22 from that point; the third, on the ray in the same step, 1.0.
    let first = rig.mob_at(testmob(), 3.5, 0.5);
    let beside = rig.mob_at(testmob(), 2.5, 1.5);
    rig.mob_at(testmob(), 4.5, 0.5);
    let mut events = rig.fire(alice, [0.5, 33.0, 0.5], [1.0, 0.0, 0.0], 1, 0);
    for ms in [40, 80] {
        events.extend(rig.tick(ms));
    }
    assert_eq!(mobs_hit(&events), [first, beside]);
}

#[test]
fn f17_shooter_pierces_mobs_until_stone() {
    let uses = vec![shooter(170.0, 1.0), piercer(170.0, 1.0)];
    let mut rig = Rig::new(uses, vec![bullet(0.25, "")]);
    let alice = rig.join(1);
    rig.join(2);
    let (first, second) = (
        rig.mob_at(testmob(), 3.5, 0.5),
        rig.mob_at(testmob(), 5.5, 0.5),
    );
    rig.wall(&[[7, 33, 0]]);
    let aim = ([0.5, 33.0, 0.5], [1.0, 0.0, 0.0]);
    let pierced = rig.outside(0, |instance, now| {
        instance.fire(shot(alice, PIERCER, 1, aim, now), now)
    });
    assert_eq!(mobs_hit(&pierced), [first, second]);
    let stopped = rig.fire(alice, aim.0, aim.1, 2, 1);
    assert_eq!(mobs_hit(&stopped), [first]);
    // The piercing one rests 0.001 off the stone's face, the other off the first mob's capsule.
    let rests: Vec<[f32; 3]> = gone(&rig.tick(40)).into_iter().map(|(_, at)| at).collect();
    let [through, held] = rests[..] else {
        panic!("{rests:?}");
    };
    assert!(near(through[0], 7.0 - REST_OFFSET), "{through:?}");
    assert!(near(held[0], 2.7 - REST_OFFSET), "{held:?}");
}

#[test]
fn piercing_bullet_hits_mob_once() {
    let sphere = Some(MeleeShape::Sphere { radius: 1.2 });
    let mut rig = Rig::new(vec![piercer(170.0, 1.0)], vec![bullet_with(sphere)]);
    let alice = rig.join(1);
    rig.join(2);
    // The ray enters the first at x 2.7, where the area takes the second, 1.0 farther on the ray.
    let (first, second) = (
        rig.mob_at(testmob(), 3.5, 0.5),
        rig.mob_at(testmob(), 4.5, 0.5),
    );
    let aim = ([0.5, 33.0, 0.5], [1.0, 0.0, 0.0]);
    let shot = rig.outside(0, |instance, now| {
        instance.fire(shot(alice, PIERCER, 1, aim, now), now)
    });
    assert_eq!(mobs_hit(&shot), [first, second]);
}

#[test]
fn bullet_stops_at_stone() {
    // A hit of power 200 that does 20 to a block: the tuft (hardness 100, 1 health) wears out,
    // the stone (200, 600) takes 20.
    let mut wearing = bullet_with(None);
    if let Some(projectile) = &mut wearing.projectile {
        projectile.hit.hit.power = Some(200);
        projectile.hit.hit.block_damage = 20;
    }
    let mut rig = Rig::new(vec![shooter(170.0, 1.0)], vec![wearing]);
    let alice = rig.join(1);
    rig.join(2);
    let (tuft, stone) = (BlockPos::new(2, 32, 0), BlockPos::new(4, 32, 0));
    rig.blocks(&[[2, 32, 0]], PLANT);
    rig.wall(&[[4, 32, 0]]);
    let shot = rig.fire(alice, [0.5, 32.5, 0.5], [1.0, 0.0, 0.0], 1, 0);
    let damaged = |pos, amount| WorldEvent::BlockDamaged {
        pos,
        amount,
        power: 200,
        hitter: alice,
    };
    let worn = WorldEvent::BlockWornOut {
        pos: tuft,
        tool: BlockTool {
            power: 200,
            damage: 20,
            damage_type: 0,
        },
    };
    // After the BulletFired, its sweep's block contacts.
    let blocky = |session| -> Vec<WorldEvent> {
        to(&shot, session)[1..]
            .iter()
            .map(|&event| event.clone())
            .collect()
    };
    assert_eq!(blocky(1), [damaged(tuft, 1), worn, damaged(stone, 20)]);
    assert_eq!(blocky(2), [damaged(tuft, 1), damaged(stone, 20)]);
    let [(_, at)] = gone(&rig.tick(40))[..] else {
        panic!("not gone");
    };
    assert!(
        near(at[0], 4.0 - REST_OFFSET) && near(at[1], 32.5),
        "{at:?}"
    );
}

#[test]
fn damage_only_bullet_skips_effect() {
    let mut chilling = bullet(0.25, CHILL);
    chilling.spawner = icicle().spawner;
    let prefabs = vec![chilling, bare(CHILL, 2.0), impact(1.0, None)];
    let mut rig = Rig::new(vec![shooter(170.0, 1.0)], prefabs);
    let alice = rig.join(1);
    let mob = rig.mob(1);
    let aim = ([0.5, 33.0, 0.5], [1.0, 0.0, 0.0]);
    let damage_only = rig.outside(0, |instance, now| {
        let fire = Fire {
            hit: ShotHit::DamageOnly,
            ..shot(alice, SHOOTER, 1, aim, now)
        };
        instance.fire(fire, now)
    });
    let full = rig.fire(alice, aim.0, aim.1, 2, 1);
    let effects = |events: &[Outgoing]| {
        let told = to(events, 1);
        told.iter()
            .filter(|event| matches!(event, WorldEvent::EffectAdded { .. }))
            .count()
    };
    assert_eq!(mobs_hit(&damage_only), [mob]);
    assert_eq!((effects(&damage_only), born(&damage_only).len()), (0, 0));
    assert_eq!(mobs_hit(&full), [mob]);
    assert_eq!(effects(&full), 1);
    let impacts: Vec<&str> = born(&full)
        .iter()
        .map(|view| view.prefab.as_str())
        .collect();
    assert_eq!(impacts, [prefab_key(IMPACT)]);
}

#[test]
fn damage_only_begin_skips_effects() {
    // Its bullet's f16, reached through its hit as the install lists it (0xAE f3), is of a kind
    // the engine does not run, so the shooter is not engine-ready.
    let mut chilling = bullet(0.25, CHILL);
    chilling.spawner = icicle().spawner;
    chilling.hits = vec![(0xAE, 3, hit(100, CHILL))];
    let mut chill = bare(CHILL, 2.0);
    chill.components.push(0x7E2);
    let uses = vec![shooter(30.0, 1.0), item_burst(CHILL)];
    let mut rig = Rig::new(uses, vec![chilling, chill, impact(1.0, None)]);
    let alice = rig.join(1);
    rig.join(2);
    let mob = rig.mob(1);
    // As Full it is an Other, and so is a DamageOnly self-cast; as DamageOnly it starts.
    let begins = [
        (77, SHOOTER, ShotHit::Full, false),
        (BURST_ITEM, BURST, ShotHit::DamageOnly, false),
        (77, SHOOTER, ShotHit::DamageOnly, true),
    ];
    for (counter, (item, path, hit, starts)) in (1..).zip(begins) {
        let begin = AbilityInput::Begin {
            item,
            counter,
            path: path.into(),
            hit,
        };
        let started = to(&rig.input(1, 0, begin), 2)
            .into_iter()
            .any(|event| matches!(event, WorldEvent::InteractionStarted { .. }));
        assert_eq!(started, starts, "begin {counter}");
    }
    let shot = AbilityInput::Shot {
        counter: 3,
        origin: [0.5, 33.2, 0.5],
        direction: [1.0, 0.0, 0.0],
    };
    let mut events = rig.input(1, 10, shot);
    events.extend(rig.tick(40));
    // Its bullet takes the first draw and hits the mob as a shot: no effect added, no impact born.
    let draw = Prediction::new(alice.0).next_u64();
    let told = told_of(&events, 1, |event| {
        matches!(
            event,
            WorldEvent::BulletFired { .. }
                | WorldEvent::MobHit { .. }
                | WorldEvent::EffectAdded { .. }
                | WorldEvent::AbilityEntitySpawned(_)
        )
    });
    assert!(
        matches!(
            told[..],
            [
                WorldEvent::BulletFired { draw: d, .. },
                WorldEvent::MobHit { mob: m, kind: HitKind::Shot, form: HitForm::Direct, .. },
            ] if *d == draw && *m == mob
        ),
        "{told:?}"
    );
}

#[test]
fn projectile_falls_below_void() {
    let mut rig = Rig::new(vec![], vec![icicle(), impact(1.0, None)]);
    let alice = rig.join(1);
    // Beyond the world's bounds (x 255 at most): air all the way down, and no floor at y 0.
    let birth = rig.spawn(EntitySpawn::new(ICICLE, [300.5, GROUND, 0.5], alice), 0);
    let falling = born(&birth)[0].entity;
    let mut events = Vec::new();
    for ms in (40..=2_400).step_by(40) {
        events.extend(rig.tick(ms));
    }
    let [(entity, at)] = gone(&events)[..] else {
        panic!("{events:?}");
    };
    assert_eq!(entity, falling);
    assert!(at[1] < sweep::FALL_OUT_Y, "{at:?}");
    assert!(born(&events).is_empty(), "{events:?}");
}
