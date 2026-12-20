//! Launchers and the fan.

use super::*;

#[test]
fn launcher_shell_lifts_under_f4() {
    const LAUNCHER: &str = "abilities/test/Cannon";
    const SHELL: &str = "abilities/test/cannon_projectile";
    const SHELL_BLAST: &str = "abilities/test/cannon_explosion";
    // A launcher of f3 10, f4 -20, f6 1.2, f11 -0.25 and f16 1.5. Its shell falls at 0 and lives
    // 9 s of its own, and spawns a blast of power 500 and 300 a block in a sphere of 2 where it
    // lands.
    let launcher = AbilityUse {
        path: prefab_key(LAUNCHER),
        components: vec![LAUNCHER_USE],
        kind: UseKind::Launcher(Launcher {
            bullet: prefab_key(SHELL),
            cost: 0.0,
            speed: 10.0,
            gravity: -20.0,
            cooldown: 1.2,
            bone: String::new(),
            lift: -0.25,
            repeat: false,
            life: Some(1.5),
            mask: Vec::new(),
        }),
        ..AbilityUse::default()
    };
    let mut shell = icicle();
    shell.path = prefab_key(SHELL);
    shell.gravity = Some(0.0);
    if let Some(spawner) = &mut shell.spawner {
        spawner.prefab = prefab_key(SHELL_BLAST);
    }
    let mut boom = blast(SHELL_BLAST, 2.0, 100);
    if let Some(explosion) = &mut boom.explosion {
        explosion.hit.hit.power = Some(500);
        explosion.hit.hit.block_damage = 300;
    }
    let mut rig = Rig::new(vec![launcher], vec![shell, boom]);
    let alice = rig.join(1);
    // A tap, then its SetProjectileOrigin from 6.5 blocks over her stand-in, which a shooter's
    // sqrt(10) would replace, aimed 36.87 degrees down along +x.
    let path = LAUNCHER.to_owned();
    let (item, counter, hit) = (77, 1, ShotHit::Full);
    let begin = AbilityInput::Begin {
        item,
        counter,
        path: path.clone(),
        hit,
    };
    assert!(rig.input(1, 0, begin).is_empty(), "no other player");
    let end = end(counter, &path);
    assert!(rig.input(1, 0, end).is_empty());
    let aim = [4.0, -3.0, 0.0];
    let origin = [0.5, 39.5, 0.5];
    let shot = AbilityInput::Shot {
        counter,
        origin,
        direction: aim,
    };
    let mut events = rig.input(1, 10, shot);
    // Its f6 starts, and the shell flies with the one draw its shot took.
    let told = to(&events, 1);
    let draw = Prediction::new(alice.0).next_u64();
    let [
        WorldEvent::CooldownStarted { started, .. },
        WorldEvent::BulletFired {
            owner,
            draw: d,
            origin: from,
            velocity,
            gravity,
            life,
            ..
        },
    ] = told[..]
    else {
        panic!("{told:?}");
    };
    assert_eq!(
        (started.path.as_str(), started.cooldown.duration),
        (prefab_key(LAUNCHER).as_str(), f64::from(1.2f32))
    );
    assert_eq!((*owner, *d, *from), (alice, draw, origin));
    let lasts = Duration::from_millis(1500);
    assert_eq!((*gravity, *life), (Some(-20.0), lasts));
    // At f3, its pitch the aim's less atan 0.25 and its yaw the aim's.
    let velocity = *velocity;
    let pitch = |way: [f32; 3]| way[1].atan2(way[0].hypot(way[2])).to_degrees();
    assert!(
        near(distance([0.0; 3], velocity), 10.0) && velocity[2] == 0.0,
        "{velocity:?}"
    );
    assert!(
        near(pitch(velocity) - pitch(aim), -14.036_243),
        "{velocity:?}"
    );
    // f4's -20 brings it onto the ground's top at x 3.975; its prefab's 0 would take it on to
    // x 6.59. It explodes there, and at the next tick the blast wears the cell below.
    for ms in (40..=720).step_by(40) {
        events.extend(rig.tick(ms));
    }
    let blasts: Vec<[f32; 3]> = born(&events)
        .iter()
        .filter(|view| view.prefab == prefab_key(SHELL_BLAST))
        .map(|view| view.position)
        .collect();
    let [at] = blasts[..] else {
        panic!("{events:?}");
    };
    assert!(
        near(at[0], 3.974_95) && near(at[1], GROUND) && at[2] == 0.5,
        "{at:?}"
    );
    let below = BlockPos::new(3, 31, 0);
    let worn = to(&events, 1).into_iter().any(|event| {
        matches!(event, WorldEvent::BlockDamaged { pos, power: 500, hitter, .. }
            if *pos == below && *hitter == alice)
    });
    assert!(worn, "{events:?}");
    // A later shot's origin 12 blocks over her stand-in, past the reach and trvd's allowance,
    // gives way to the stand-in.
    let far = AbilityInput::Shot {
        counter,
        origin: [0.5, GROUND + BONE_HEIGHT + 12.0, 0.5],
        direction: aim,
    };
    let fired = to(&rig.input(1, 800, far), 1)
        .into_iter()
        .find_map(|event| match event {
            WorldEvent::BulletFired { origin, .. } => Some(*origin),
            _ => None,
        });
    assert_eq!(fired, Some([0.5, GROUND + BONE_HEIGHT, 0.5]));
}

// the fan, 0x2FC

/// A fan of three yaws takes a draw per bullet from a stock of four, and a fifth cast is refused.
#[test]
fn fan_fires_bullet_per_yaw() {
    let mut fan = shooter(30.0, 3.0);
    if let UseKind::Shooter(shooter) = fan.kind {
        fan.components = vec![FAN_USE];
        fan.kind = UseKind::Fan(Fan {
            shooter: Shooter {
                cooldown: 25.0,
                charges: 4,
                ..shooter
            },
            yaws: vec![5.0, 0.0, -5.0],
            unread: false,
        });
    }
    let mut rig = Rig::new(vec![fan], vec![bullet(0.5, "")]);
    let alice = rig.join(1);
    let mut client = Prediction::new(alice.0);
    let path = prefab_key(SHOOTER);
    let origin = [0.5, 33.0, 0.5];
    let cast = |rig: &mut Rig, ms, counter| {
        let path = path.clone();
        let (item, direction) = (7, [0.0, 0.0, 1.0]);
        let begin = begin(item, counter, &path);
        let shot = AbilityInput::FanShot {
            item,
            path: path.clone(),
            counter,
            origin,
            direction,
        };
        let mut events = rig.input(1, ms, begin);
        events.extend(rig.input(1, ms, shot));
        events.extend(rig.input(1, ms, end(counter, &path)));
        events
    };
    let (sin, cos) = (
        30.0 * 5f32.to_radians().sin(),
        30.0 * 5f32.to_radians().cos(),
    );
    for counter in 1..=4 {
        let events = cast(&mut rig, 400 * (counter as u64 - 1), counter);
        let told = to(&events, 1);
        let fired: Vec<(u64, [f32; 3], [f32; 3])> = told
            .iter()
            .filter_map(|event| match event {
                WorldEvent::BulletFired {
                    draw,
                    origin,
                    velocity,
                    ..
                } => Some((*draw, *origin, *velocity)),
                _ => None,
            })
            .collect();
        let draws = [client.next_u64(), client.next_u64(), client.next_u64()];
        let ways = [[sin, 0.0, cos], [0.0, 0.0, 30.0], [-sin, 0.0, cos]];
        assert_eq!(fired.len(), 3, "{told:?}");
        for (bullet, (draw, way)) in fired.iter().zip(draws.into_iter().zip(ways)) {
            assert_eq!((bullet.0, bullet.1), (draw, origin));
            assert!(
                (0..3).all(|axis| near(bullet.2[axis], way[axis])),
                "{bullet:?}"
            );
        }
        let left = told.iter().find_map(|event| match event {
            WorldEvent::CooldownStarted { started, .. } if counter == 1 => {
                Some(started.cooldown.charges)
            }
            WorldEvent::CooldownChanged { charges, .. } if counter > 1 => *charges,
            _ => None,
        });
        assert_eq!(left, Some(4 - counter as i32));
    }
    let mut fifth = cast(&mut rig, 2_000, 5);
    fifth.extend(ticks(&mut rig, 2_040, 3_000));
    let told = to(&fifth, 1);
    let fired = |event: &&WorldEvent| matches!(event, WorldEvent::BulletFired { .. });
    let refused =
        |event: &&WorldEvent| matches!(event, WorldEvent::InteractionCancelled { counter: 5, .. });
    assert!(!told.iter().any(fired), "{told:?}");
    assert!(told.iter().any(refused), "{told:?}");
}
