//! A Titan's tears, eyes, lasers and breath, and the Prophet.

use super::*;

/// A Prophet's tears leave its posed `VFX_head` at its `woe` keys (the probe) and
/// burst where they land; its eyes fall from `VFX_eye_R`; a dead Prophet's bursts hurt nothing.
#[test]
fn titan_tears_burst_on_landing() {
    use libretrv_world::combat::{OUTGOING_DAMAGE, PHYSICAL_DAMAGE};
    use libretrv_world::{HitForm, HitKind};
    let Some((content, mut t)) = titan_stage() else {
        return;
    };
    let zone = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    players(&mut t, Some(world), ["Alice", "Bob"], None);
    let tick = TICK.as_secs_f32();
    let late = |at: f32, due: f32| (-1e-3..=tick + 1e-3).contains(&(at - due));
    let gap = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt();
    let unturned = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let turn = |q, v| libretrv_content::granny::Matrix::compose([0.0; 3], q, unturned).apply(v);
    // The world's `p` in the frame of a mob at `feet` facing `yaw`.
    let framed = |p: [f32; 3], feet: [f32; 3], yaw: f32| {
        let ([x, y, z], (sin, cos)) = (std::array::from_fn(|k| p[k] - feet[k]), yaw.sin_cos());
        [x * cos - z * sin, y, x * sin + z * cos]
    };
    let creature = "npc/shadowtitan/prophet";
    let scale = content.prefabs.get(creature).and_then(|p| p.scale).unwrap();
    // A Prophet at `share` drawing `drawn` alone, Alice 6 blocks behind it and Bob 25.
    let titan = |t: &mut Harness, share: f64, drawn: usize, now: Instant| {
        let mut seed = titan_seed(&content, 2, Difficulty::Normal);
        with_stats(&mut seed, &[(PHYSICAL_DAMAGE, 7.0), (OUTGOING_DAMAGE, 1.0)]);
        seed.health = Some(seed.max_health * share);
        seed.tags.push("norotate".to_owned());
        draw_only(&mut seed, Some(drawn));
        let prophet = spawn_one(t, seed, now);
        let ([x, y, z], (sin, cos)) = (prophet.position, prophet.yaw.sin_cos());
        for (session, behind) in [(1, 6.0), (2, 25.0)] {
            put(
                t,
                session,
                [x - behind * sin, y, z - behind * cos],
                [0.0; 3],
            );
        }
        prophet
    };
    // Every event of `secs` from its first use, at seconds from it, `step` after each tick.
    type Step<'a> = &'a mut dyn FnMut(&mut Harness, &[WorldEvent]);
    let fight = |t: &mut Harness, now: &mut Instant, prophet: &MobView, secs: f32, step: Step| {
        let (start, mut from, mut seen) = (*now, None::<Instant>, Vec::new());
        while from.is_none_or(|from| (*now - from).as_secs_f32() < secs) {
            assert!(*now - start < Duration::from_secs(10), "no use");
            *now += TICK;
            let events = to(&t.registry.tick(*now), 1);
            let used = |e: &WorldEvent| matches!(e, WorldEvent::MobAttack { mob, .. } if *mob == prophet.entity);
            from = from.or(events.iter().any(used).then_some(*now));
            step(t, &events);
            let at = from.map_or(-1.0, |from| (*now - from).as_secs_f32());
            seen.extend(events.into_iter().map(|event| (at, event)));
        }
        t.registry.despawn_mobs(SessionId(1), *now).unwrap();
        seen
    };
    let mut now = Instant::now();
    let prophet = titan(&mut t, 0.9, 1, now);
    let (feet, yaw, ground) = (prophet.position, prophet.yaw, prophet.position[1]);
    // At the first tear's birth Bob goes a block aside from where it lands.
    let mut first: Option<([f32; 3], [f32; 3])> = None;
    let seen = fight(&mut t, &mut now, &prophet, 5.4, &mut |t, events| {
        let tear = events.iter().find_map(|event| match event {
            WorldEvent::AbilityEntitySpawned(view) => Some((view.position, view.velocity?)),
            _ => None,
        });
        if let (None, Some(([px, py, pz], [vx, vy, vz]))) = (first, tear) {
            let fall = (vy + (vy * vy + 20.0 * (py - ground)).sqrt()) / 10.0;
            let (lx, lz, way) = (px + vx * fall, pz + vz * fall, vx.hypot(vz));
            first = Some(([lx, ground, lz], [lx - vz / way, ground, lz + vx / way]));
            put(t, 2, first.unwrap().1, [0.0; 3]);
        }
    });
    let ((landing, bob), woe) = (first.unwrap(), content.keys.get(creature, "woe").unwrap());
    let born = |end: &str| -> Vec<(f32, &libretrv_world::ability_entities::AbilityEntityView)> {
        let born = seen.iter().filter_map(|(at, event)| match event {
            WorldEvent::AbilityEntitySpawned(view) => Some((*at, &**view)),
            _ => None,
        });
        born.filter(|(_, view)| view.prefab.ends_with(end))
            .collect()
    };
    let keys = (0..64).filter_map(|n| woe.nth(n));
    let keys =
        keys.filter_map(|(at, key)| (at < 5.4 && key.starts_with("VFX_cryTear")).then_some(at));
    let keys: Vec<f32> = keys.collect();
    let tears = born("crying_projectile");
    assert_eq!((keys.len(), tears.len()), (8, 20), "{keys:?}");
    let mut drawn = Vec::new();
    for (index, &(at, tear)) in tears.iter().enumerate() {
        let pose = woe.pose("VFX_head", at).unwrap();
        let head = pose.position.map(|axis| axis * scale);
        assert!(late(at, keys[(index / 2).min(7)]) && tear.caster == prophet.entity && tear.flies);
        assert!(
            tear.team == 2 && tear.parent == Some(prophet.entity),
            "{tear:?}"
        );
        assert!(gap(head, framed(tear.position, feet, yaw)) < 1e-3);
        // Its launch in the Prophet's frame against [1, 1, 1] in the head's: a factor and a yaw.
        let m = framed(tear.velocity.unwrap(), [0.0; 3], yaw);
        let u = turn(pose.orientation, [1.0; 3]);
        let factor = gap(m, [0.0; 3]) / 3.0f32.sqrt();
        let off =
            (m[1] - factor * u[1]).abs() + (m[0].hypot(m[2]) - factor * u[0].hypot(u[2])).abs();
        let yawed = (m[0].atan2(m[2]) - u[0].atan2(u[2])).to_degrees();
        let fan = [90.0, 60.0][usize::from(index >= 14)];
        assert!((1.0 - 1e-3..=10.0 + 1e-3).contains(&factor) && off < 1e-3);
        let yawed = (yawed + 540.0).rem_euclid(360.0) - 180.0;
        assert!(yawed.abs() <= fan + 0.01);
        drawn.push((factor, yawed));
    }
    // Each drawn anew: 20 draws spread over their ranges.
    let spread = |of: fn(&(f32, f32)) -> f32| {
        let all = drawn.iter().map(of);
        all.clone().fold(f32::MIN, f32::max) - all.fold(f32::MAX, f32::min)
    };
    assert!(spread(|d| d.0) > 2.0 && spread(|d| d.1) > 30.0, "{drawn:?}");
    let unit = |at: f32| turn(woe.pose("VFX_head", at).unwrap().orientation, [1.0; 3]);
    assert!(gap(unit(keys[0]), [0.49, -0.55, 1.57]) < 0.05);
    assert!(gap(unit(keys[7]), [0.87, 1.45, 0.38]) < 0.05);
    // The first tear's burst: its hit on Bob and its wear the next tick, then its removal.
    let blasts = born("crying_explosion");
    let near = blasts.iter().find(|(_, b)| gap(b.position, landing) < 0.5);
    let &(burst_at, burst) = near.unwrap();
    let next = |(at, _): &&(f32, WorldEvent)| (at - burst_at - tick).abs() < 1e-3;
    let next: Vec<&WorldEvent> = seen.iter().filter(next).map(|(_, e)| e).collect();
    let (dx, dz) = (bob[0] - burst.position[0], bob[2] - burst.position[2]);
    let pushed =
        |[px, _, pz]: [f32; 3]| (px * dx + pz * dz) / (px.hypot(pz) * dx.hypot(dz)) > 0.999;
    let hurt = |e: &&&WorldEvent| {
        matches!(e, WorldEvent::PlayerHurt { attacker, kind: HitKind::Mob, form: HitForm::Direct,
            amount, push: Some(push), .. }
            if *attacker == prophet.entity && *amount == 15.0 + 3.0 * 7.0 && pushed(*push))
    };
    assert!(burst.caster == prophet.entity && next.iter().any(|e| hurt(&e)));
    assert!(
        burst.team == 2 && burst.parent == Some(prophet.entity),
        "{burst:?}"
    );
    let worn = |e: &&&WorldEvent| matches!(e, WorldEvent::BlockDamaged { amount: 6..=10, power: 500, hitter, .. } if *hitter == prophet.entity);
    let gone = seen.iter().find(|(_, e)| matches!(e, WorldEvent::AbilityEntityGone { entity, .. } if *entity == burst.entity));
    assert!(next.iter().any(|e| worn(&e)));
    assert!(gone.is_some_and(|(at, _)| *at > burst_at + tick + 1e-3 && at - burst_at <= 0.1));
    // Eye Shake: its first eye, and the velocity told of it as it falls.
    let prophet = titan(&mut t, 0.8, 0, now);
    let (feet, yaw) = (prophet.position, prophet.yaw);
    let seen = fight(&mut t, &mut now, &prophet, 3.0, &mut |_, _| {});
    let shake = content.keys.get(creature, "shake").unwrap();
    let key = (0..64)
        .filter_map(|n| shake.nth(n))
        .find(|(_, key)| *key == "VFX_eyeShakeSpawn");
    let born = seen.iter().find_map(|(at, event)| match event {
        WorldEvent::MobSpawned(view) if view.owner == Some(prophet.entity) => Some((*at, view)),
        _ => None,
    });
    let (eye_at, eye) = born.unwrap();
    let posed = shake.pose("VFX_eye_R", eye_at).unwrap();
    let posed = posed.position.map(|axis| axis * scale);
    assert!(late(eye_at, key.unwrap().0) && gap(posed, framed(eye.position, feet, yaw)) < 1e-3);
    assert!(eye.kind == "prophet_eye" && (5.0..6.0).contains(&(eye.position[1] - ground)));
    let falls = seen.iter().filter_map(|(at, event)| match *event {
        WorldEvent::MobVelocity { mob, velocity } if mob == eye.entity && velocity[1] < 0.0 => {
            Some((at - eye_at, velocity[1]))
        }
        _ => None,
    });
    let falls: Vec<(f32, f32)> = falls.collect();
    let at_10 = |(after, vy): &(f32, f32)| (vy + 10.0 * after).abs() < 1e-3;
    assert!(falls.len() > 20 && falls.iter().all(at_10), "{falls:?}");
    // Killed at its first tear's birth, in a PvP world: the tears that land once it is gone burst,
    // and their bursts hurt and wear nothing, though Bob stands a block from where the first lands.
    let admin = libretrv_store::Actor::Admin { uid: 1000, pid: 1 };
    (t.registry.set_pvp(&mut t.store, admin, world, true, None)).unwrap();
    let prophet = titan(&mut t, 0.9, 1, now);
    let lethal = flat_hit(1_000_000_000);
    let (start, mut killed, mut gone, mut seen) = (now, false, None::<Instant>, Vec::new());
    while gone.is_none_or(|at| now - at < Duration::from_secs(3)) {
        assert!(now - start < Duration::from_secs(10), "no tear");
        now += TICK;
        let events = to(&t.registry.tick(now), 1);
        let tear = events.iter().find_map(|event| match event {
            WorldEvent::AbilityEntitySpawned(view) => Some((view.position, view.velocity?)),
            _ => None,
        });
        if let (false, Some(([px, py, pz], [vx, vy, vz]))) = (killed, tear) {
            let [x, y, z] = prophet.position;
            put(&mut t, 1, [x + 1.0, y, z], [0.0; 3]);
            let struck =
                t.registry
                    .strike(SessionId(1), Strike::Ability, Some(&lethal), now, &|_| true);
            assert_eq!(struck.unwrap().hits, 1);
            let fall = (vy + (vy * vy + 20.0 * (py - ground)).sqrt()) / 10.0;
            let (lx, lz, way) = (px + vx * fall, pz + vz * fall, vx.hypot(vz));
            put(&mut t, 2, [lx - vz / way, ground, lz + vx / way], [0.0; 3]);
            killed = true;
        }
        let removed = |e: &WorldEvent| matches!(e, WorldEvent::MobRemoved { mob, .. } if *mob == prophet.entity);
        gone = gone.or(events.iter().any(removed).then_some(now));
        seen.extend(events.into_iter().filter(|_| gone.is_some()));
    }
    let burst = |e: &WorldEvent| matches!(e, WorldEvent::AbilityEntitySpawned(view) if view.prefab.ends_with("crying_explosion"));
    let dealt = |e: &WorldEvent| {
        matches!(
            e,
            WorldEvent::PlayerHurt { .. } | WorldEvent::BlockDamaged { .. }
        )
    };
    assert!(
        seen.iter().any(burst) && !seen.iter().any(dealt),
        "{seen:?}"
    );
}

/// A Prophet chases on at 6.8 through its Eye Shake to its leash, its turn word untold,
/// and stands through its Rain of Woe from 0.033 s to 5.333 s.
#[test]
fn prophet_chases_through_eye_shake() {
    let Some((content, mut t)) = titan_stage() else {
        return;
    };
    players(&mut t, None, ["Alice"], Some(1e9));
    let (tick, mut now) = (TICK.as_secs_f32(), Instant::now());
    // A Prophet drawing `drawn` alone, Alice 9 ahead of it going along its velocity as told: its
    // ground speed at each tick at seconds from its use, and when its turn word was told.
    let mut run = |t: &mut Harness, drawn: usize| {
        let mut seed = titan_seed(&content, 2, Difficulty::Normal);
        seed.health = Some(seed.max_health * 0.8);
        draw_only(&mut seed, Some(drawn));
        let prophet = spawn_one(t, seed, now);
        let ([x, y, z], (sin, cos)) = (prophet.position, prophet.yaw.sin_cos());
        let mut her = Position::new(x + 9.0 * sin, y, z + 9.0 * cos);
        put(t, 1, her.to_array(), [0.0; 3]);
        let (mut way, mut used) = ([0.0f32; 3], None::<Instant>);
        let (mut paces, mut flags) = (Vec::new(), Vec::new());
        while used.is_none_or(|from| now - from < Duration::from_millis(5_600)) {
            assert!(paces.len() < 500, "no use");
            now += TICK;
            for event in to(&t.registry.tick(now), 1) {
                match event {
                    WorldEvent::MobMoved { mob, velocity, .. } if mob == prophet.entity => {
                        way = velocity;
                    }
                    WorldEvent::MobAttack { mob, .. } if mob == prophet.entity => {
                        used = used.or(Some(now));
                    }
                    WorldEvent::MobAiFlags { mob, .. } if mob == prophet.entity => flags.push(now),
                    _ => {}
                }
            }
            paces.push((
                used.map(|from| (now - from).as_secs_f32()),
                way[0].hypot(way[2]),
            ));
            her = Position::new(her.x + way[0] * tick, her.y, her.z + way[2] * tick);
            put(t, 1, her.to_array(), way);
        }
        t.registry.despawn_mobs(SessionId(1), now).unwrap();
        let flags = flags.iter().map(|at| (*at - used.unwrap()).as_secs_f32());
        (paces, flags.collect::<Vec<f32>>())
    };
    let within = |paces: &[(Option<f32>, f32)], from: f32, to: f32| -> Vec<f32> {
        let paces = paces
            .iter()
            .filter(|(at, _)| at.is_some_and(|at| (from..to).contains(&at)));
        paces.map(|(_, pace)| *pace).collect()
    };
    let chases = |pace: &f32| (pace - 6.8).abs() < 1e-3;
    let (shaking, flags) = run(&mut t, 0);
    assert!(within(&shaking, 0.0, 4.0).iter().all(chases), "{shaking:?}");
    assert!(!flags.iter().any(|at| (0.0..5.4).contains(at)), "{flags:?}");
    let (weeping, _) = run(&mut t, 1);
    let stands = within(&weeping, 0.033 + 2.0 * tick, 5.333);
    assert!(
        within(&weeping, 0.0, 0.033).iter().all(chases),
        "{weeping:?}"
    );
    assert!(stands.iter().all(|pace| *pace == 0.0), "{weeping:?}");
    assert!(within(&weeping, 5.333 + 2.0 * tick, 5.6).iter().any(chases));
}

/// A Prophet's eye stands off, chases at 1.5 * (its stats effect), backs off,
/// retargets and shoots 2 * 12 * 600 (`FUN_140765e60`, `FUN_140700920`; the 103-463
/// capture).
#[test]
fn titan_eyes_shoot_led_bolts() {
    use libretrv_world::BlockPos;
    use libretrv_world::mobs::{angle_between, yaw_to};
    use std::f32::consts::FRAC_PI_2;
    let Some(install) = installed() else { return };
    let mut content = libretrv_world::WorldContent::from_install(&install, "en").unwrap();
    let tuning = include_str!("../../../../../data/tuning.yaml");
    let one = tuning.replace("titan_summons: 100", "titan_summons: 1");
    assert_ne!(one, tuning);
    let data = libretrv_world::data::Data::parse(
        include_str!("../../../../../data/mobs.yaml"),
        include_str!("../../../../../data/biomes.yaml"),
        &one,
        include_str!("../../../../../data/traps.yaml"),
    );
    content.data = Arc::new(data.unwrap());
    let kind = content.data.by_prefab("npc/shadowtitan/prophet_minion_eye");
    let kind = content.mob_kinds.get_mut(&kind.unwrap()).unwrap();
    let mut plan = (**kind.zone_plan.as_ref().unwrap()).clone();
    plan.throws = Some(1.0);
    kind.zone_plan = Some(Arc::new(plan));
    let content = Arc::new(content);
    let mut t = stage(&content);
    let zone = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    let [alice, bob] = players(&mut t, Some(world), ["Alice", "Bob"], Some(1e9));
    let mut seed = titan_seed(&content, 2, Difficulty::Hard);
    seed.health = Some(seed.max_health * 0.8);
    seed.tags.push("norotate".to_owned());
    draw_only(&mut seed, Some(0));
    let (start, tick) = (Instant::now(), TICK.as_secs_f32());
    let mut now = start;
    let prophet = spawn_one(&mut t, seed, now);
    let ([x, ground, z], ahead) = (prophet.position, prophet.yaw);
    // `n` blocks from `at` along the bearing `yaw`, on the ground.
    let off =
        |at: [f32; 3], yaw: f32, n: f32| [at[0] + n * yaw.sin(), ground, at[2] + n * yaw.cos()];
    put(&mut t, 1, off([x, ground, z], ahead, -6.0), [0.0; 3]);
    // Each tick from the first eye's aggro: the seconds since, Alice, Bob and Alice's velocity,
    // and its events; the eye stands where its last bolt left, and is where it was told last.
    let (mut seen, mut eye, mut aggro, mut speed) = (Vec::new(), None, None::<Instant>, 0.0);
    let (mut placed, mut placing, mut last, mut went) = ([[0.0; 3]; 3], 0, [0.0; 3], [0.0; 3]);
    let (mut moved, mut bearing) = (([0.0; 3], [0.0; 3], start), 0.0);
    let reckon = |(at, velocity, from): ([f32; 3], [f32; 3], Instant), now: Instant| {
        let secs = (now - from).as_secs_f32();
        std::array::from_fn(|k| at[k] + velocity[k] * secs)
    };
    while aggro.is_none_or(|from| now - from < Duration::from_secs(33)) {
        assert!(now - start < Duration::from_secs(50), "no eye");
        now += TICK;
        let events = to(&t.registry.tick(now), 1);
        for event in &events {
            match *event {
                WorldEvent::MobSpawned(ref view)
                    if view.owner == Some(prophet.entity) && eye.is_none() =>
                {
                    (eye, speed, placing) = (Some(view.entity), view.speed * 0.15, 1);
                    let ([her, him], aside) = ([15.0, 40.0], [ahead.cos(), 0.0, -ahead.sin()]);
                    placed = [
                        off(view.position, ahead, her),
                        off(view.position, ahead, him),
                        aside,
                    ];
                }
                WorldEvent::BulletFired { owner, origin, .. } if Some(owner) == eye => {
                    last = origin
                }
                WorldEvent::MobMoved {
                    mob,
                    position,
                    velocity,
                    ..
                } if Some(mob) == eye => (went, moved) = (velocity, (position, velocity, now)),
                WorldEvent::MobPosition {
                    mob,
                    position,
                    velocity,
                    ..
                } if Some(mob) == eye => moved = (position, velocity, now),
                WorldEvent::MobState { mob, .. } if Some(mob) == eye => aggro = aggro.or(Some(now)),
                _ => {}
            }
        }
        let s = aggro.map_or(-1.0, |from| (now - from).as_secs_f32());
        // Alice 25 off at 4.5 s; Bob 8 aside at 7 s.
        if placing == 2 && s >= 4.5 {
            (placed[0], placed[2]) = (off(last, ahead, 25.0), [0.0; 3]);
        } else if placing == 3 && s >= 7.0 {
            placed[1] = off(last, ahead + FRAC_PI_2, 8.0);
        }
        if [(1, true), (2, s >= 4.5), (3, s >= 7.0)].contains(&(placing, true)) {
            placing += 1;
            put(&mut t, 1, placed[0], placed[2]);
            put(&mut t, 2, placed[1], [0.0; 3]);
        } else if placing == 4 && s >= 16.0 {
            // Bob 15 off it at 16 s, so that it stands, and Alice past its search.
            placing += 1;
            let at = reckon(moved, now);
            let yaw = yaw_to(at, placed[1]);
            (placed[0], placed[1]) = (off(at, yaw, -60.0), off(at, yaw, 15.0));
            put(&mut t, 1, placed[0], [0.0; 3]);
            put(&mut t, 2, placed[1], [0.0; 3]);
        } else if placing == 4 && s >= 10.0 && went != [0.0; 3] {
            // Bob keeps as far from it as it moves, so that it backs off to 16 s.
            placed[1] = std::array::from_fn(|k| placed[1][k] + went[k] * tick);
            put(&mut t, 2, placed[1], [0.0; 3]);
        } else if placing == 5 && s >= 19.0 {
            // At 19 s a wall halfway between them, 3 high and 5 wide.
            placing += 1;
            let at = reckon(moved, now);
            let (yaw, feet) = (yaw_to(at, placed[1]), ground.floor() as i32);
            let half = (at[0] - placed[1][0]).hypot(at[2] - placed[1][2]) / 2.0;
            for aside in -2..=2 {
                let [x, _, z] = off(off(at, yaw, half), yaw + FRAC_PI_2, aside as f32);
                let [x, z] = [x, z].map(|axis| axis.floor() as i32);
                let rock = t.instance(world).block_at(BlockPos::new(x, feet - 1, z));
                for up in 0..3 {
                    t.edit(2, BlockPos::new(x, feet + up, z), rock).unwrap();
                }
            }
        } else if placing == 6 && s >= 24.0 {
            // At 24 s Bob 15 off it clear of the wall, Alice halfway between them.
            placing += 1;
            let at = reckon(moved, now);
            bearing = yaw_to(at, placed[1]) + FRAC_PI_2;
            (placed[0], placed[1]) = (off(at, bearing, 7.5), off(at, bearing, 15.0));
            put(&mut t, 1, placed[0], [0.0; 3]);
            put(&mut t, 2, placed[1], [0.0; 3]);
        } else if placing == 7 && s >= 27.0 {
            // At 27 s Alice past its search again.
            placing += 1;
            placed[0] = off(reckon(moved, now), bearing, -60.0);
            put(&mut t, 1, placed[0], [0.0; 3]);
        } else if placing >= 8 && s >= 30.0 {
            // From 30 s Bob 48 off it, however it chases him.
            placing = 9;
            placed[1] = off(reckon(moved, now), bearing, 48.0);
            put(&mut t, 2, placed[1], [0.0; 3]);
        }
        seen.extend((s >= 0.0).then_some((s, placed, events)));
    }
    let eye = eye.unwrap();
    let all = || (seen.iter()).flat_map(|(s, p, events)| events.iter().map(move |e| (*s, *p, e)));
    let late = |at: f32, due: f32| (-1e-3..=tick + 1e-3).contains(&(at - due));
    let unit = |v: [f32; 3]| v.map(|k| k / (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt());
    let used =
        |e: &WorldEvent| matches!(e, WorldEvent::MobAttack { mob, slot: 0, .. } if *mob == eye);
    let uses = all().filter_map(|(s, _, e)| (s < 9.0 && used(e)).then_some(s));
    let uses: Vec<f32> = uses.collect();
    let apart = |two: &[f32]| (two[1] - two[0] - 2.0).abs() < 1e-3;
    assert!(uses.len() >= 4 && uses.windows(2).all(apart), "{uses:?}");
    for &used in &uses {
        // Its bolt at 45 a second from its feet once landed, along her lead at her middle.
        let bolt = all().find_map(|(s, p, e)| match *e {
            WorldEvent::BulletFired {
                owner,
                origin,
                velocity,
                ..
            } if owner == eye && s >= used => Some((s, p, origin, velocity)),
            _ => None,
        });
        let (s, [her, _, way], origin, velocity) = bolt.unwrap();
        let rise = libretrv_world::motion::PLAYER_BOUNDS[1] / 2.0;
        let to_her = unit(std::array::from_fn(|k| {
            her[k] + rise * f32::from(k == 1) - origin[k]
        }));
        let led = unit(std::array::from_fn(|k| velocity[k] - way[k]));
        let fast = (velocity.iter().map(|k| k * k).sum::<f32>().sqrt() - 45.0).abs() < 1e-2;
        let (aimed, footed) = (
            (0..3).all(|k| (led[k] - to_her[k]).abs() < 1e-3),
            origin[1] == ground,
        );
        assert!(
            late(s, used + 0.167) && fast && aimed && (used < 1.5 || footed),
            "{used}"
        );
        let sheet = |due: f32, on: bool| {
            all().any(|(s, _, e)| matches!(e, WorldEvent::MobSheetChanged { mob, change }
            if *mob == eye && late(s, due) && change.added.iter().any(|(_, m)| m.modifier.stat == 8 && m.modifier.amount == 0.6) == on && (on || !change.removed.is_empty())))
        };
        assert!(sheet(used, true) && sheet(used + 0.867, false), "{used}");
    }
    assert!(all().any(|(.., e)| matches!(e, WorldEvent::PlayerHurt { victim, attacker, kind: libretrv_world::HitKind::Mob, amount, .. }
        if *victim == alice && *attacker == eye && *amount == 2.0 * 12.0 * 600.0)));
    // Standing until she goes 25 off, it chases her at its speed * 1.5. It takes Bob 10 s after
    // its aggro and backs off from him at 0.4 of that, facing its way on the half turn away from
    // him.
    let moves = |from: f32, to: f32| {
        all().filter_map(move |(s, p, e)| match *e {
            WorldEvent::MobMoved {
                mob,
                position,
                yaw,
                velocity,
                ..
            } if mob == eye && (from..to).contains(&s) => Some((position, p, yaw, velocity)),
            _ => None,
        })
    };
    let paced = |v: [f32; 3], pace: f32| {
        [pace, 0.6 * pace]
            .map(|pace| (v[0].hypot(v[2]) - pace).abs() < 1e-2)
            .contains(&true)
    };
    assert!(moves(1.5, 4.5).all(|(.., v)| v[0] == 0.0 && v[2] == 0.0));
    let chases = |(at, [her, ..], _, v): ([f32; 3], [[f32; 3]; 3], f32, [f32; 3])| {
        paced(v, speed) && angle_between(v[0].atan2(v[2]), yaw_to(at, her)) < 1e-2
    };
    assert!(moves(4.5, 7.0).any(chases));
    let taken = all().find(|(.., e)| matches!(e, WorldEvent::MobState { mob, state: MobState::Chase { target } } if *mob == eye && *target == bob));
    assert!(taken.is_some_and(|(s, ..)| (10.0..10.9).contains(&s)));
    let (at, [_, him, _], yaw, v) = moves(10.0, 16.0).find(|(.., v)| *v != [0.0; 3]).unwrap();
    let away = angle_between(v[0].atan2(v[2]), yaw_to(him, at)) < HALF_TURN_AWAY;
    assert!(paced(v, 0.4 * speed) && angle_between(yaw, yaw_to(him, at)) < HALF_TURN_AWAY && away);
    // It uses nothing while it backs off (`FUN_14061afc0`): from its first move away from him
    // to its next move towards him, more than one use's 2 s; it stands between its legs.
    let backs = |(at, [_, him, _], _, v): &([f32; 3], [[f32; 3]; 3], f32, [f32; 3])| {
        *v == [0.0; 3] || angle_between(v[0].atan2(v[2]), yaw_to(*him, *at)) < HALF_TURN_AWAY
    };
    let told = all().filter_map(|(s, p, e)| match *e {
        WorldEvent::MobMoved {
            mob,
            position,
            yaw,
            velocity,
            ..
        } if mob == eye && s >= 10.0 => Some((s, (position, p, yaw, velocity))),
        _ => None,
    });
    let told: Vec<_> = told.collect();
    let from = told
        .iter()
        .position(|(_, m)| m.3 != [0.0; 3] && backs(m))
        .unwrap();
    let to = (told[from..].iter())
        .find(|(_, m)| !backs(m))
        .map_or(16.0, |(s, _)| s.min(16.0));
    let backing = all().filter(|(s, ..)| (told[from].0..to).contains(s));
    assert!(
        to - told[from].0 > 2.0 && !backing.into_iter().any(|(.., e)| used(e)),
        "{to}"
    );
    // Bob 15 off from 16 s, it stands and uses slot 0 again; with the wall between them from 19 s
    // its `Shoot` gate finds no clear line, and it uses nothing.
    let uses = |from: f32, to: f32| {
        let within = |&(s, _, e): &(f32, _, &WorldEvent)| (from..to).contains(&s) && used(e);
        all().filter(within).count()
    };
    assert!(uses(16.0, 19.0) > 0 && uses(19.0 + 2.0 * tick, 24.0) == 0);
    // From 24 s Alice's body on its line, then from 30 s Bob past its 45, it uses nothing; between,
    // with the line clear, it uses slot 0.
    assert!(uses(24.0 + 2.0 * tick, 27.0) == 0 && uses(27.0, 30.0) > 0);
    assert_eq!(uses(30.0 + 2.0 * tick, 33.0), 0);
}

/// A Prophet's 21 beams leave its posed eye bones along their heading, hit Bob 5
/// along for 10 + 4 * 5 and wear a block, but spare Alice 14 along.
#[test]
fn titan_lasers_reach_double() {
    use libretrv_world::combat::{OUTGOING_DAMAGE, SPELL_DAMAGE};
    use libretrv_world::mobs::angle_between;
    use libretrv_world::{BlockPos, HitForm, HitKind};
    let Some((content, mut t)) = titan_stage() else {
        return;
    };
    let zone = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    let [alice, bob] = players(&mut t, Some(world), ["Alice", "Bob"], Some(1e9));
    let creature = "npc/shadowtitan/prophet";
    let mut seed = titan_seed(&content, 2, Difficulty::Normal);
    with_stats(&mut seed, &[(SPELL_DAMAGE, 5.0), (OUTGOING_DAMAGE, 1.0)]);
    seed.health = Some(seed.max_health * 0.35);
    seed.tags.push("norotate".to_owned());
    draw_only(&mut seed, Some(2));
    let (start, tick) = (Instant::now(), TICK.as_secs_f32());
    let mut now = start;
    let prophet = spawn_one(&mut t, seed, now);
    let (feet, yaw) = (prophet.position, prophet.yaw);
    // `n` blocks from `at` along the bearing `way`, on the ground.
    let off =
        |at: [f32; 3], way: f32, n: f32| [at[0] + n * way.sin(), feet[1], at[2] + n * way.cos()];
    put(&mut t, 1, off(feet, yaw, -6.0), [0.0; 3]);
    // Each event of 8 s from its use, at seconds from it; at the first beam's birth Bob goes 5
    // along it, Alice 14, and a block 3 along it.
    let (mut seen, mut used, mut first) = (Vec::new(), None::<Instant>, None);
    while used.is_none_or(|from| now - from < Duration::from_secs(8)) {
        assert!(now - start < Duration::from_secs(10), "no use");
        now += TICK;
        let events = to(&t.registry.tick(now), 1);
        let use_of = |e: &WorldEvent| matches!(e, WorldEvent::MobAttack { mob, .. } if *mob == prophet.entity);
        used = used.or(events.iter().any(use_of).then_some(now));
        let beam = events.iter().find_map(|event| match event {
            WorldEvent::AbilityEntitySpawned(view) => Some(view.clone()),
            _ => None,
        });
        if let (None, Some(beam)) = (&first, beam) {
            let way = beam.yaw.unwrap();
            put(&mut t, 2, off(beam.position, way, 5.0), [0.0; 3]);
            put(&mut t, 1, off(beam.position, way, 14.0), [0.0; 3]);
            let [x, _, z] = off(beam.position, way, 3.0).map(|k| k.floor() as i32);
            let block = BlockPos::new(x, beam.position[1].floor() as i32, z);
            t.edit(1, block, crate::common::RED).unwrap();
            first = Some((way, block));
        }
        let at = used.map_or(-1.0, |from| (now - from).as_secs_f32());
        seen.extend(events.into_iter().map(|event| (at, event)));
    }
    let late = |at: f32, due: f32| (-1e-3..=tick + 1e-3).contains(&(at - due));
    let gap = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt();
    let unturned = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let turn = |q, v| libretrv_content::granny::Matrix::compose([0.0; 3], q, unturned).apply(v);
    // The world's `p` in the Prophet's frame.
    let framed = |p: [f32; 3]| {
        let ([x, y, z], (sin, cos)) = (std::array::from_fn(|k| p[k] - feet[k]), yaw.sin_cos());
        [x * cos - z * sin, y, x * sin + z * cos]
    };
    let disco = content.keys.get(creature, "disco").unwrap();
    let keys = (0..64)
        .filter_map(|n| disco.nth(n))
        .filter_map(|(at, key)| match key {
            "VFX_eyeBeamLeft" => Some((at, "eye_L_JNT")),
            "VFX_eyeBeamRight" => Some((at, "eye_R_JNT")),
            _ => None,
        });
    let keys: Vec<(f32, &str)> = keys.collect();
    let beams = seen.iter().filter_map(|(at, event)| match event {
        WorldEvent::AbilityEntitySpawned(view) => Some((*at, view)),
        _ => None,
    });
    let beams: Vec<_> = beams.collect();
    let lefts = keys.iter().filter(|(_, bone)| *bone == "eye_L_JNT").count();
    assert_eq!((keys.len(), lefts, beams.len()), (21, 11, 21));
    let scale = content.prefabs.get(creature).and_then(|p| p.scale).unwrap();
    for (&(key, bone), &(at, beam)) in keys.iter().zip(&beams) {
        let pose = disco.pose(bone, at).unwrap();
        // The yaw of its +x on the ground less a quarter turn (`FUN_1409068f0`).
        let side = turn(pose.orientation, [1.0, 0.0, 0.0]);
        let heading = yaw + side[0].atan2(side[2]) - std::f32::consts::FRAC_PI_2;
        let placed = gap(pose.position.map(|k| k * scale), framed(beam.position)) < 1e-3;
        let faces = angle_between(beam.yaw.unwrap(), heading) < 1e-3;
        let owned = beam.caster == prophet.entity && !beam.flies && beam.velocity.is_none();
        assert!(late(at, key) && placed && faces && owned, "{key} {bone}");
        let gone = seen.iter().find(|(_, e)| matches!(e, WorldEvent::AbilityEntityGone { entity, .. } if *entity == beam.entity));
        assert!(gone.is_some_and(|(s, _)| s - at > 0.25 && s - at <= 0.25 + tick + 1e-3));
    }
    // The first beam's two pulses, a tick after its birth and 0.2 s later: the second wears the
    // block but comes in Bob's hit window.
    let ((way, block), born) = (first.unwrap(), beams[0].0);
    let pulses = |at: &[f32]| at.len() == 2 && late(at[0], tick) && late(at[1], tick + 0.2);
    let of_first = |s: f32| (born..born + 0.25 + tick).contains(&s);
    let along = |[x, _, z]: [f32; 3]| x * way.sin() + z * way.cos() > 0.999 * x.hypot(z);
    // Each hit on `who` while the first beam lives: when, and whether in its form and amount.
    let hurt = |who| -> Vec<(f32, bool)> {
        let hits = seen.iter().filter_map(|(s, e)| match e {
            WorldEvent::PlayerHurt { victim, .. } if *victim == who && of_first(*s) => Some((
                s - born,
                matches!(e, WorldEvent::PlayerHurt { attacker, kind: HitKind::Mob, form: HitForm::Direct, amount, push: Some(push), .. }
                    if *attacker == prophet.entity && *amount == 10.0 + 4.0 * 5.0 && along(*push)),
            )),
            _ => None,
        });
        hits.collect()
    };
    let on_bob = hurt(bob);
    let at: Vec<f32> = on_bob.iter().map(|hit| hit.0).collect();
    let first_pulse = at.len() == 1 && late(at[0], tick);
    assert!(first_pulse && on_bob.iter().all(|hit| hit.1), "{on_bob:?}");
    assert!(hurt(alice).is_empty(), "{:?}", hurt(alice));
    let worn = seen.iter().filter(|(s, e)| of_first(*s) && matches!(e, WorldEvent::BlockDamaged { pos, amount: 1, power: 200, hitter } if *pos == block && *hitter == prophet.entity));
    assert!(pulses(&worn.map(|(s, _)| s - born).collect::<Vec<f32>>()));
}

/// A Pinata God's breath hits Alice at every other of 8 ticks from its posed `VFX_mouth`
/// (the probe), and its keys hold its yaw and stand it past the use's end.
#[test]
fn titan_breath_ticks_from_mouth() {
    use libretrv_world::HitKind;
    use libretrv_world::combat::{OUTGOING_DAMAGE, SPELL_DAMAGE};
    use libretrv_world::mobs::{angle_between, yaw_to};
    let Some((content, mut t)) = titan_stage() else {
        return;
    };
    let [alice, bob] = players(&mut t, None, ["Alice", "Bob"], None);
    // `n` blocks from `at` along the bearing `way`.
    let off = |[x, y, z]: [f32; 3], way: f32, n: f32| [x + n * way.sin(), y, z + n * way.cos()];
    // A Pinata God tagged `tags` drawing only its breath, its every sequence on the engine.
    let titan = |t: &mut Harness, tags: &[&str], now| {
        let mut seed = titan_seed(&content, 3, Difficulty::Normal);
        seed.health = Some(seed.max_health * 0.9);
        with_stats(&mut seed, &[(SPELL_DAMAGE, 4.0), (OUTGOING_DAMAGE, 1.0)]);
        seed.tags.extend(tags.iter().map(|tag| (*tag).to_owned()));
        let mut plan = (**seed.plan.as_ref().unwrap()).clone();
        for (index, sequence) in plan.sequences.iter_mut().enumerate() {
            assert!(sequence.moves.iter().all(|mv| mv.engine));
            sequence.weight *= u32::from(index == 0);
        }
        seed.plan = Some(Arc::new(plan));
        spawn_one(t, seed, now)
    };
    let (tick, start) = (TICK.as_secs_f32(), Instant::now());
    let late = |at: f32, due: f32| (-1e-3..=tick + 1e-3).contains(&(at - due));
    let mut now = start;
    let god = titan(&mut t, &["norotate"], now);
    let (feet, yaw) = (god.position, god.yaw);
    let (her, him) = (off(feet, yaw, 4.0), off(feet, yaw, -3.0));
    put(&mut t, 1, her, [0.0; 3]);
    put(&mut t, 2, him, [0.0; 3]);
    // Each event to 3 s from its use, at seconds from it.
    let used_by = |e: &WorldEvent, god: EntityId| matches!(e, WorldEvent::MobAttack { mob, slot: 0, .. } if *mob == god);
    let (mut used, mut seen) = (None::<Instant>, Vec::new());
    while used.is_none_or(|from| now - from < Duration::from_secs(3)) {
        assert!(now - start < Duration::from_secs(10), "no breath");
        now += TICK;
        let events = to(&t.registry.tick(now), 1);
        used = used.or(events.iter().any(|e| used_by(e, god.entity)).then_some(now));
        let at = used.map_or(-1.0, |from| (now - from).as_secs_f32());
        seen.extend(events.into_iter().map(|event| (at, event)));
    }
    // Its f14's * 0.5 on and off, by its key: its keys' `movespeed` slows come and go beside it.
    let changes = seen.iter().filter_map(|(s, e)| match e {
        WorldEvent::MobSheetChanged { mob, change } if *s >= 0.0 && *mob == god.entity => {
            Some((*s, change))
        }
        _ => None,
    });
    let half = |m: &libretrv_world::mobs::sheet::MobModifier| {
        m.modifier.stat == 8 && m.modifier.amount == 0.5
    };
    let halves: Vec<(f32, u64)> = (changes.clone())
        .flat_map(|(s, change)| change.added.iter().map(move |(key, m)| (s, *key, m)))
        .filter(|(.., m)| half(m))
        .map(|(s, key, _)| (s, key))
        .collect();
    let [(0.0, key)] = halves[..] else {
        panic!("{halves:?}")
    };
    let ends: Vec<f32> = changes
        .filter(|(_, change)| change.removed.contains(&key))
        .map(|(s, _)| s)
        .collect();
    assert!(matches!(ends[..], [s] if late(s, 2.533)), "{ends:?}");
    // Its hits on `who`: when, and whether in its form and amount, pushed away from it.
    let hurt = |who| -> Vec<(f32, bool)> {
        let hits = seen.iter().filter_map(|(s, e)| match e {
            WorldEvent::PlayerHurt { victim, .. } if *victim == who => Some((*s,
                matches!(e, WorldEvent::PlayerHurt { attacker, kind: HitKind::Mob, amount, push: Some([px, _, pz]), .. }
                    if *attacker == god.entity && *amount == 0.75 * 4.0
                    && px * (her[0] - feet[0]) + pz * (her[2] - feet[2]) > 0.0),
            )),
            _ => None,
        });
        hits.collect()
    };
    let on_her = hurt(alice);
    assert_eq!(on_her.len(), 4, "{on_her:?}");
    for (k, (at, ok)) in on_her.iter().enumerate() {
        assert!(*ok && late(*at, 1.1 + 0.4 * k as f32), "{on_her:?}");
    }
    assert!(hurt(bob).is_empty(), "{:?}", hurt(bob));
    t.registry.despawn_mobs(SessionId(1), now).unwrap();
    // Free to turn, Bob gone far off and Alice circling it: at each tick from its use, its yaw,
    // how far that is off her, and its speed when told.
    let god = titan(&mut t, &[], now);
    put(&mut t, 2, off(god.position, god.yaw, -60.0), [0.0; 3]);
    let (mut place, mut angle, mut yaw) = ((god.position, [0.0; 3], now), god.yaw, god.yaw);
    let (mut used, mut seen, god) = (None::<Instant>, Vec::new(), god.entity);
    while used.is_none_or(|from| now - from < Duration::from_secs(3)) {
        assert!(now - start < Duration::from_secs(25), "no breath");
        let ((at, [vx, _, vz], _), secs) = (place, (now - place.2).as_secs_f32());
        let at = [at[0] + vx * secs, at[1], at[2] + vz * secs];
        angle += tick;
        let her = off(at, angle, 8.0);
        put(&mut t, 1, her, [8.0 * angle.cos(), 0.0, -8.0 * angle.sin()]);
        now += TICK;
        let mut speed = None;
        for event in to(&t.registry.tick(now), 1) {
            used = used.or(used_by(&event, god).then_some(now));
            match event {
                WorldEvent::MobMoved {
                    mob,
                    position,
                    velocity,
                    yaw: to,
                    ..
                } if mob == god => {
                    speed = Some(velocity[0].hypot(velocity[2]));
                    (place, yaw) = ((position, velocity, now), to);
                }
                WorldEvent::MobTurned { mob, yaw: to } if mob == god => yaw = to,
                _ => {}
            }
        }
        let s = used.map_or(-1.0, |from| (now - from).as_secs_f32());
        seen.push((s, yaw, angle_between(yaw, yaw_to(at, her)), speed));
    }
    let within = |from: f32, to: f32| seen.iter().filter(move |(s, ..)| (from..to).contains(s));
    assert!(within(0.0, 0.2).all(|(_, _, off, _)| *off < 0.3));
    let held: Vec<f32> = within(0.2 + 2.0 * tick, 2.633)
        .map(|(_, yaw, ..)| *yaw)
        .collect();
    assert!(held.iter().all(|yaw| *yaw == held[0]), "{held:?}");
    assert!(within(0.2 + 2.0 * tick, 2.633).any(|(_, _, off, _)| *off > 1.0));
    assert!(within(2.633 + 2.0 * tick, 3.0).all(|(_, _, off, _)| *off < 0.3));
    let paces =
        |from: f32, to: f32| within(from, to).filter_map(|(s, .., speed)| Some((*s, (*speed)?)));
    assert!(paces(0.133 + tick, 2.7).all(|(_, speed)| speed == 0.0));
    let walks = paces(0.2, 3.0).find(|(_, speed)| *speed > 0.0);
    let full = tuning().ai.chase_speed();
    assert!(
        walks.is_some_and(|(s, speed)| late(s, 2.7 + tick) && (speed - full).abs() < 1e-3),
        "{walks:?}"
    );
}
