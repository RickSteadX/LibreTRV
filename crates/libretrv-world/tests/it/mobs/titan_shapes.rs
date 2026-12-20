//! A Titan's roll, spell damage, shapes, slaps and backing off, and a mob's knockback.

use super::*;

/// A Spike Walker's big curl pulse, then its roll straight by its root motion at
/// 12.5 a second, hitting Bob once, laying spikes under its foot and stopping at a wall.
#[test]
fn titan_roll_stops_at_wall() {
    use libretrv_world::combat::{OUTGOING_DAMAGE, PHYSICAL_DAMAGE};
    use libretrv_world::{Block, BlockPos};
    let Some((content, mut t)) = titan_stage() else {
        return;
    };
    let spikes = content.blocks.item_block("placeable/block/gameplay/spikes");
    let spikes = Block::Palette(spikes.unwrap());
    let zone = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    let [_, bob] = players(&mut t, Some(world), ["Alice", "Bob"], None);
    let mut seed = titan_seed(&content, 1, Difficulty::Normal);
    seed.health = Some(seed.max_health * 0.45);
    with_stats(&mut seed, &[(PHYSICAL_DAMAGE, 8.0), (OUTGOING_DAMAGE, 1.0)]);
    let mut moves = seed
        .plan
        .as_ref()
        .unwrap()
        .sequences
        .iter()
        .flat_map(|s| &s.moves);
    assert!(moves.all(|mv| mv.engine), "every sequence on the engine");
    draw_only(&mut seed, Some(7));
    let creature = "npc/shadowtitan/spikewalker";
    let ([w, _, d], tick) = (seed.bounds, TICK.as_secs_f32());
    let cycle = &content.keys.get(creature, "charge_cycle").unwrap().clips[0];
    let speed = cycle.drift[0].hypot(cycle.drift[1]) / cycle.duration;
    let (ground, mut now) = (crate::common::SURFACE, Instant::now());
    // One fight, a wall before it or not: the Titan, and every event at seconds from its big curl.
    let mut fight = |t: &mut Harness, walled: bool| {
        put(t, 1, [0.5, ground as f32 + 1.0, 0.5], [0.0; 3]);
        let titan = spawn_one(t, seed.clone(), now);
        let ([x, y, z], (sin, cos)) = (titan.position, titan.yaw.sin_cos());
        let place =
            |ahead: f32, aside: f32| [x + ahead * sin + aside * cos, z + ahead * cos - aside * sin];
        let stand = |t: &mut Harness, session: u64, ahead: f32, aside: f32| {
            let [px, pz] = place(ahead, aside);
            put(t, session, [px, y, pz], [0.0; 3]);
        };
        for aside in (-8..=8).filter(|_| walled) {
            let [bx, bz] = place(6.0, aside as f32).map(|axis| axis.floor() as i32);
            let rock = t.instance(world).block_at(BlockPos::new(bx, ground, bz));
            for up in 1..=3 {
                t.edit(1, BlockPos::new(bx, ground + up, bz), rock).unwrap();
            }
        }
        stand(t, 1, 18.0, 0.0);
        stand(t, 2, 0.0, -40.0);
        let (start, mut curled, mut seen) = (now, None::<Instant>, Vec::new());
        while curled.is_none_or(|from| now - from < Duration::from_millis(7_500)) {
            assert!(now - start < Duration::from_secs(20), "no big curl");
            now += TICK;
            let events = to(&t.registry.tick(now), 1);
            let curls = |event: &WorldEvent| matches!(event, WorldEvent::MobAttack { slot: 5, .. });
            if curled.is_none() && events.iter().any(curls) {
                curled = Some(now);
            }
            let at = curled.map_or(-1.0, |from| (now - from).as_secs_f32());
            seen.extend(events.into_iter().map(|event| (at, event)));
            let once = |secs: f32| (secs..secs + tick).contains(&at) && !walled;
            if once(1.0) {
                stand(t, 2, 0.0, 12.0);
            }
            if once(4.0) {
                stand(t, 2, 13.0, 0.0);
            }
            if once(5.2) {
                stand(t, 1, 8.0, 10.0);
            }
        }
        t.registry.despawn_mobs(SessionId(1), now).unwrap();
        (titan, seen)
    };
    // Its roll's start, where it stood then, its places told in its roll and its moves told then
    // (seconds, place), each place on to its roll's end.
    type Course = (f32, [f32; 3], Vec<(f32, [f32; 3])>, Vec<f32>);
    let course = |titan: &MobView, seen: &[(f32, WorldEvent)]| -> Course {
        let rolled = seen.iter().find_map(|(at, event)| match event {
            WorldEvent::MobAttack { mob, slot: 6, .. } if *mob == titan.entity => Some(*at),
            _ => None,
        });
        let rolled = rolled.unwrap();
        let (mut from, mut placed, mut moved) = (titan.position, Vec::new(), Vec::new());
        for (at, event) in seen
            .iter()
            .filter(|(at, _)| *at < rolled + 2.0 + 2.0 * tick)
        {
            match *event {
                WorldEvent::MobPlaced { mob, position } if mob == titan.entity => {
                    placed.push((*at - rolled, position));
                }
                WorldEvent::MobMoved { mob, position, .. }
                | WorldEvent::MobPosition { mob, position, .. }
                    if mob == titan.entity && *at < rolled =>
                {
                    from = position;
                }
                WorldEvent::MobMoved { mob, .. }
                | WorldEvent::MobPosition { mob, .. }
                | WorldEvent::MobVelocity { mob, .. }
                | WorldEvent::MobPushed { mob, .. }
                | WorldEvent::MobTurned { mob, .. }
                    if mob == titan.entity && *at >= rolled =>
                {
                    moved.push(*at - rolled);
                }
                _ => {}
            }
        }
        (rolled, from, placed, moved)
    };
    let (titan, seen) = fight(&mut t, false);
    let (rolled, from, placed, moved) = course(&titan, &seen);
    assert!((rolled - 5.0).abs() <= tick, "{rolled}");
    let hurt: Vec<(f32, EntityId, f64)> = (seen.iter())
        .filter_map(|(at, event)| match event {
            WorldEvent::PlayerHurt {
                victim,
                attacker,
                amount,
                ..
            } if *attacker == titan.entity && *at >= 0.0 => Some((*at, *victim, *amount)),
            _ => None,
        })
        .collect();
    let late = |at: f32, due: f32| (-1e-3..=tick).contains(&(at - due));
    let [(curl, on_curl, curl_hit), (rolls, on_roll, roll_hit)] = hurt[..] else {
        panic!("{hurt:?}")
    };
    assert!(late(curl, 3.0) && late(rolls, rolled + 1.05), "{hurt:?}");
    assert_eq!(
        (on_curl, curl_hit, on_roll, roll_hit),
        (bob, 40.0, bob, 44.0)
    );
    // Its move is not told; its place is, on its way along its facing at the root speed and where
    // it stops 2 s on, about 24 blocks off.
    let [.., (stopped, to)] = placed[..] else {
        panic!("{placed:?}")
    };
    let along = [speed * titan.yaw.sin(), 0.0, speed * titan.yaw.cos()];
    let on_way = |&(at, p): &(f32, [f32; 3])| {
        distance(p, std::array::from_fn(|k| from[k] + along[k] * at)) < 1e-3
    };
    assert!(
        moved.is_empty() && placed.len() >= 2,
        "{moved:?} {placed:?}"
    );
    assert!(
        late(stopped, 2.0) && placed.iter().all(on_way),
        "{placed:?}"
    );
    let rolled_off = distance(from, to);
    assert!((23.0..26.0).contains(&rolled_off), "{rolled_off}");
    // Its back right foot's spike effects at each `charge_flop`, within its box as it rolls; the
    // block changes then are spikes laid round those of them on the ground.
    let flops: Vec<f32> = (cycle.keys.iter())
        .filter(|(_, key)| key == "charge_flop")
        .map(|(at, _)| *at)
        .collect();
    let window = (seen.iter()).filter(|(at, _)| (rolled..=rolled + stopped).contains(at));
    let (mut feet, mut laid) = (Vec::new(), Vec::new());
    for (at, event) in window {
        match event {
            WorldEvent::AbilityEntitySpawned(view)
                if view.prefab.ends_with("spikefootstep_effect") =>
            {
                feet.push((at - rolled, view.position));
            }
            WorldEvent::BlocksChanged(changed) => laid.extend(changed.iter().cloned()),
            _ => {}
        }
    }
    assert_eq!(feet.len(), 2 * flops.len(), "{feet:?}");
    for (k, &(at, [fx, _, fz])) in feet.iter().enumerate() {
        let due = flops[k % flops.len()] + (k / flops.len()) as f32 * cycle.duration;
        let (cx, cz) = (from[0] + along[0] * at, from[2] + along[2] * at);
        let within = (fx - cx).abs() <= w / 2.0 && (fz - cz).abs() <= d / 2.0;
        assert!(late(at, due) && within, "{feet:?}");
    }
    let near = |pos: BlockPos| {
        let (px, pz) = (pos.x as f32 + 0.5, pos.z as f32 + 0.5);
        feet.iter()
            .any(|(_, [fx, _, fz])| (px - fx).hypot(pz - fz) < 1.5)
    };
    let spiked = laid
        .iter()
        .all(|change| change.block == spikes && near(change.pos));
    assert!(!laid.is_empty() && spiked, "{laid:?}");
    // Walled: it stops where its box meets the wall's face, told there at its roll's end.
    let (titan, seen) = fight(&mut t, true);
    let (_, _, placed, moved) = course(&titan, &seen);
    let [.., (stopped, stood)] = placed[..] else {
        panic!("{placed:?}")
    };
    assert!(
        moved.is_empty() && late(stopped, 2.0),
        "{moved:?} {placed:?}"
    );
    let (sin, cos) = titan.yaw.sin_cos();
    let half = sin.abs() * w / 2.0 + cos.abs() * d / 2.0;
    let gone = distance(titan.position, stood);
    assert!((gone - (5.5 - half)).abs() < 0.05, "{gone} {half}");
}

/// A mob's hit pushes its player away by the exe's formula: a Spike Walker's stomp 5 out,
/// 1.65 up; a fae's swing by 15 * the share it took, within 0.75 and 1.25.
#[test]
fn mob_hit_knocks_player_back() {
    use libretrv_world::combat::{OUTGOING_DAMAGE, PHYSICAL_DAMAGE};
    let Some((content, mut t)) = titan_stage() else {
        return;
    };
    let zone = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    let [_, bob, carol] = players(&mut t, Some(world), ["Alice", "Bob", "Carol"], None);
    let mut seed = titan_seed(&content, 1, Difficulty::Normal);
    with_stats(&mut seed, &[(PHYSICAL_DAMAGE, 7.0), (OUTGOING_DAMAGE, 1.0)]);
    let left = &seed.plan.as_ref().unwrap().sequences[1];
    assert_eq!(left.moves[0].slot, 1, "the left stomp");
    draw_only(&mut seed, Some(1));
    let mut now = Instant::now();
    let titan = spawn_one(&mut t, seed, now);
    // Alice its target at its front, Bob out from its left front foot at the stomp's hit (as in
    // the stomp test above), Carol behind it.
    let creature = "npc/shadowtitan/spikewalker";
    let path = (content.swings)
        .get(creature, "abilities/npc/shadowtitan/spikewalker_melee_left")
        .unwrap();
    let scale = content.prefabs.get(creature).and_then(|p| p.scale).unwrap();
    let [fx, _, fz] = (path.at(path.hits().next().unwrap()).unwrap().position).map(|a| a * scale);
    let ([x, y, z], (sin, cos)) = (titan.position, titan.yaw.sin_cos());
    let place = |across: f32, ahead: f32| {
        let (px, pz) = (across * cos + ahead * sin, ahead * cos - across * sin);
        Position::new(x + px, y, z + pz)
    };
    let out = 1.0 + 3.0 / fx.hypot(fz);
    let (at_bob, at_carol) = (place(fx * out, fz * out), place(0.0, -40.0));
    for (session, at) in [(1, place(0.0, 3.0)), (2, at_bob), (3, at_carol)] {
        put(&mut t, session, at.to_array(), [0.0; 3]);
    }
    // The first hit of `mob` on `victim`: its push, what it took and what it left; and the unit
    // on the ground from `from` to `to`.
    let first_hit = |t: &mut Harness, mob, victim, now: &mut Instant| {
        let until = *now + Duration::from_secs(60);
        loop {
            assert!(*now < until, "no hit");
            *now += TICK;
            let hit = to(&t.registry.tick(*now), 1)
                .into_iter()
                .find_map(|e| match e {
                    WorldEvent::PlayerHurt {
                        victim: hurt,
                        attacker,
                        push,
                        amount,
                        health_after,
                        ..
                    } if (hurt, attacker) == (victim, mob) => Some((push, amount, health_after)),
                    _ => None,
                });
            if let Some(hit) = hit {
                return hit;
            }
        }
    };
    let away = |from: [f32; 3], to: Position| {
        let (dx, dz) = (to.x - from[0], to.z - from[2]);
        (dx / dx.hypot(dz), dz / dx.hypot(dz))
    };
    let (nx, nz) = away(titan.position, at_bob);
    let (Some([px, py, pz]), ..) = first_hit(&mut t, titan.entity, bob, &mut now) else {
        panic!("no push")
    };
    let pushed = [(px - 5.0 * nx).abs(), py - 1.65, (pz - 5.0 * nz).abs()];
    assert!(pushed.iter().all(|off| off.abs() < 1e-4), "{px} {py} {pz}");
    // A roster mob's swing, with its ability's knockback, Carol alone near it.
    t.registry.despawn_mobs(SessionId(1), now).unwrap();
    for session in [1, 2] {
        put(&mut t, session, [x + 80.0, y, z], [0.0; 3]);
    }
    let kind = (content.data).by_prefab("npc/fae_shadow_mwarrior").unwrap();
    let fae = content.mob_seed(kind, 1, libretrv_world::mobs::MobRole::Normal);
    let fae = t.registry.spawn_mobs(SessionId(3), fae, 1, now);
    let fae = fae.unwrap().mobs[0].clone();
    let (Some([px, py, pz]), taken, left) = first_hit(&mut t, fae.entity, carol, &mut now) else {
        panic!("no push")
    };
    // Her first hit, so she had her most before it.
    let strength = (15.0 * taken / (taken + left)).clamp(0.75, 1.25) as f32;
    let (out, (nx, nz)) = (px.hypot(pz), away(fae.position, at_carol));
    assert!((out - 5.0 * strength).abs() < 1e-4, "{out} {strength}");
    assert!((py - 1.65 * strength).abs() < 1e-4, "{py} {strength}");
    assert!((px * nx + pz * nz) / out > 0.9, "away from the fae");
}

/// A Hard Prophet is a level-9 boss at MovementSpeed 68 that keeps its 35 % under
/// its eyes' stats effect and deals its birth PhysicalDamage * stat 12 by a spell swing.
#[test]
fn titan_spell_damage_is_physical() {
    use libretrv_world::combat::{OUTGOING_DAMAGE, PHYSICAL_DAMAGE};
    use libretrv_world::tower::TowerData;
    let Some(install) = installed() else { return };
    let content = libretrv_world::WorldContent::from_install(&install, "en").unwrap();
    let (creature, effect) = (
        "npc/shadowtitan/prophet",
        "abilities/npc/shadowtitan/prophet_eyeshake_eye_spawn_stats",
    );
    let mut prophet = content.prefabs.get(creature).unwrap().clone();
    let own = prophet.at_spawn.get_or_insert_with(Default::default);
    own.effects.push(effect.to_owned());
    let prefabs = std::iter::once(prophet).chain(content.prefabs.iter().cloned());
    let prefabs = libretrv_content::tables::Prefabs::from_prefabs(prefabs);
    let content = Arc::new(content.with_prefabs(prefabs));
    let mut t = stage(&content);
    players(&mut t, None, ["Alice"], None);
    put(&mut t, 1, [1.5, 32.0, -0.5], [0.0; 3]);
    let mut seed = titan_seed(&content, 2, Difficulty::Hard);
    seed.health = Some(seed.max_health * 0.35);
    (seed.swing.health_share, seed.swing.damage_type) = (0.0, 1);
    // Its left slap alone.
    let mut plan = (**seed.plan.as_ref().unwrap()).clone();
    for (index, sequence) in plan.sequences.iter_mut().enumerate() {
        sequence.weight *= u32::from(index == 3);
        sequence.moves.iter_mut().for_each(|mv| mv.engine = false);
    }
    let slap = plan.sequences[3].moves[0].power;
    seed.plan = Some(Arc::new(plan));
    // No mob shot reads it.
    assert_eq!(seed.stats.stat(27), 1.0);
    let mut now = Instant::now();
    let spawned = t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap();
    let titan = spawned.mobs[0].clone();
    let tiers = libretrv_world::data::Data::builtin().mob_tiers();
    let hard = TowerData::builtin().titan_stats.at(tiers, creature, 9);
    let hard = hard.unwrap();
    assert_eq!(titan.max_health, hard.health);
    assert_eq!(titan.speed, 68.0);
    let health = (to(&spawned.events, 1).into_iter()).find_map(|event| match event {
        WorldEvent::MobHealth { mob, health } if mob == titan.entity => Some(health),
        _ => None,
    });
    let share = health.unwrap() / (hard.health * 0.2);
    assert!((share - 0.35).abs() < 1e-6, "{share}");
    let ([x, y, z], (sin, cos)) = (titan.position, titan.yaw.sin_cos());
    put(&mut t, 1, [x + 2.0 * sin, y, z + 2.0 * cos], [0.0; 3]);
    let until = now + Duration::from_secs(30);
    let amount = loop {
        assert!(now < until, "no hit");
        now += TICK;
        let hurt = (to(&t.registry.tick(now), 1).into_iter()).find_map(|event| match event {
            WorldEvent::PlayerHurt {
                attacker, amount, ..
            } if attacker == titan.entity => Some(amount),
            _ => None,
        });
        if let Some(amount) = hurt {
            break amount;
        }
    };
    // Its physical damage times the slap's power, times its stat 12.
    let dealt = hard.stats[&PHYSICAL_DAMAGE] * slap * hard.stats[&OUTGOING_DAMAGE];
    assert_eq!(amount, f64::from(dealt));
}

/// An idle Prophet is hit by bullets, a blast and a swing where its 20 shapes stand in
/// its idle loop (the probe), not where its box or a column at its feet would be.
#[test]
fn compound_shapes_take_hits() {
    use libretrv_content::tables::*;
    use libretrv_world::{abilities::AbilityInput, ability_entities::ShotHit, combat::MeleeReach};
    use std::f32::consts::SQRT_2;
    let Some(install) = installed() else { return };
    let content = libretrv_world::WorldContent::from_install(&install, "en").unwrap();
    // A straight bullet of 100, and one whose life's end spawns a ball of radius 1 of 100.
    let mut hit = Projectile::default().hit;
    (hit.hit.flat, hit.hit.damage_type) = (100, 0);
    let (bullet, ending, blast) = (
        "abilities/test/bullet",
        "abilities/test/end",
        "abilities/test/blast",
    );
    let prefab = |path: &str, components: Vec<u64>| Prefab {
        path: path.into(),
        components,
        gravity: Some(0.0),
        ..Default::default()
    };
    let mut shot = prefab(bullet, vec![0x2E, 0xAE]);
    shot.projectile = Some(Box::new(Projectile::default()));
    shot.projectile.as_mut().unwrap().hit = hit.clone();
    let mut ends = prefab(ending, vec![0x2E, 0xAE, 0x146]);
    ends.projectile = Some(Box::new(Projectile::default()));
    ends.projectile.as_mut().unwrap().impact_at_end = true;
    ends.spawner = Some(Box::new(Spawner::default()));
    ends.spawner.as_mut().unwrap().prefab = blast.into();
    let mut bursts = prefab(blast, vec![0x2E, 0xB2]);
    let shape = Some(MeleeShape::Sphere { radius: 1.0 });
    let (offset, max_targets) = ([0.0; 3], 100);
    bursts.explosion = Some(Box::new(Explosion {
        hit,
        shape,
        offset,
        max_targets,
        removes: true,
    }));
    // The second's life ends sqrt(2) blocks along its way.
    let shooter = |life: f32, bullet: &str| AbilityUse {
        path: format!("{bullet}_shooter"),
        components: vec![0xBA],
        kind: UseKind::Shooter(Shooter {
            speed: 30.0,
            life,
            bullets: vec![bullet.into()],
            ..Shooter::default()
        }),
        ..AbilityUse::default()
    };
    let uses = [shooter(1.0, bullet), shooter(SQRT_2 / 30.0, ending)];
    let prefabs =
        Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([shot, ends, bursts]));
    let uses = AbilityUses::from_uses(uses).with_readiness(&prefabs);
    let content = Arc::new(content.with_prefabs(prefabs).with_abilities(uses));
    let mut t = stage(&content);
    let mut alice = PlayerSeed::new(t.account("Alice"));
    alice.base_stats[27] = 1.0;
    (t.registry.join_hub(&mut t.store, SessionId(1), alice)).unwrap();
    put(&mut t, 1, [1.5, 32.0, -0.5], [0.0; 3]);
    // It draws nothing and never turns.
    let mut seed = titan_seed(&content, 2, Difficulty::Normal);
    draw_only(&mut seed, None);
    seed.tags.push("norotate".into());
    let mut now = Instant::now();
    let spawned = t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap();
    let prophet = spawned.mobs[0].clone();
    // Its frame: x to its left, y up, z ahead.
    let ([fx, fy, fz], (sin, cos)) = (prophet.position, prophet.yaw.sin_cos());
    let way = |[x, y, z]: [f32; 3]| [x * cos + z * sin, y, z * cos - x * sin];
    let place = |at| {
        let [x, y, z] = way(at);
        [fx + x, fy + y, fz + z]
    };
    let hits = |told: &[WorldEvent]| {
        let on = |event: &&WorldEvent| matches!(event, WorldEvent::MobHit { mob, .. } if *mob == prophet.entity);
        told.iter().filter(on).count()
    };
    // Each from Alice 2.5 above its feet: where from, which way, and its hits.
    let shots = [
        // 1.04 or more over every shape.
        (bullet, [1.0, 8.47, 0.0], [-1.0, 0.0, 0.0], 0),
        // Through its box, 0.43 or more from every shape.
        (bullet, [3.0, 0.2, 1.2], [-1.0, 0.0, 0.0], 0),
        // Through its head, 0.56 or more inside a shape.
        (bullet, [4.0, 5.0, 0.0], [-1.0, 0.0, 0.0], 1),
        // A blast 4.5 up and 1 before it, 0.17 to 0.22 from a shape, its way 0.17 clear of them.
        (ending, [0.0, 4.5, 1.0 + SQRT_2], [0.0, 0.0, -1.0], 1),
        // Down beside its left sleeve, 0.6 before it, which the loop fills, its sleeve or its eye
        // 0.28 or more inside; its rest pose leaves it 0.29 clear.
        (bullet, [1.8, 5.6, 0.6], [0.0, -1.0, 0.0], 1),
    ];
    for (counter, (bullet, from, along, wanted)) in (1i64..).zip(shots) {
        put(&mut t, 1, place([0.0, 2.5, 0.0]), [0.0; 3]);
        let (path, item, hit) = (
            format!("{bullet}_shooter"),
            counter.unsigned_abs(),
            ShotHit::Full,
        );
        let begin = AbilityInput::Begin {
            item,
            counter,
            path,
            hit,
        };
        let (origin, direction) = (place(from), way(along));
        let shot = AbilityInput::Shot {
            counter,
            origin,
            direction,
        };
        let mut told = to(&t.registry.ability_input(SessionId(1), begin, now), 1);
        told.extend(to(&t.registry.ability_input(SessionId(1), shot, now), 1));
        for _ in 0..30 {
            now += TICK;
            told.extend(to(&t.registry.tick(now), 1));
        }
        let fired = told
            .iter()
            .any(|event| matches!(event, WorldEvent::BulletFired { .. }));
        assert!(fired && hits(&told) == wanted, "{from:?} {told:?}");
    }
    // A ball of 1.2 about Alice's feet beside its left eye, 6.2 up: 0.93 or less from a shape.
    put(&mut t, 1, place([3.3, 6.2, 0.6]), [0.0; 3]);
    let shape = MeleeShape::Sphere { radius: 1.2 };
    let reach = MeleeReach {
        shape,
        on_bone: false,
        sweep: None,
    };
    let swing = Strike::Melee {
        yaw: Some(prophet.yaw),
        reach,
        ability: false,
    };
    let blow = DamageInfo {
        flat: 100,
        damage_type: 0,
        ..DamageInfo::DEFAULT
    };
    let struck = t
        .registry
        .strike(SessionId(1), swing, Some(&blow), now, &|_| true);
    assert_eq!(hits(&to(&struck.unwrap().events, 1)), 1);
}

/// A Prophet's shapes follow what it plays: in `disco` a bullet through its eye's rest
/// place misses and one at the dropped eye hits (the probe).
#[test]
fn shapes_follow_animation() {
    use libretrv_content::tables::*;
    use libretrv_world::{abilities::AbilityInput, ability_entities::ShotHit};
    let Some(install) = installed() else { return };
    let content = libretrv_world::WorldContent::from_install(&install, "en").unwrap();
    // A straight bullet of 100 at 30 blocks a second.
    let (bullet, mut flies) = ("abilities/test/bullet", Projectile::default());
    (flies.hit.hit.flat, flies.hit.hit.damage_type) = (100, 0);
    let shot = Prefab {
        path: bullet.into(),
        components: vec![0x2E, 0xAE],
        gravity: Some(0.0),
        projectile: Some(Box::new(flies)),
        ..Default::default()
    };
    let shooter = AbilityUse {
        path: format!("{bullet}_shooter"),
        components: vec![0xBA],
        kind: UseKind::Shooter(Shooter {
            speed: 30.0,
            life: 1.0,
            bullets: vec![bullet.into()],
            ..Shooter::default()
        }),
        ..AbilityUse::default()
    };
    let prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([shot]));
    let uses = AbilityUses::from_uses([shooter]).with_readiness(&prefabs);
    let content = Arc::new(content.with_prefabs(prefabs).with_abilities(uses));
    let mut t = stage(&content);
    let mut alice = PlayerSeed::new(t.account("Alice")).with_max_health(1e9);
    alice.base_stats[27] = 1.0;
    let joined = t.registry.join_hub(&mut t.store, SessionId(1), alice);
    joined.unwrap();
    let mut seed = titan_seed(&content, 2, Difficulty::Normal);
    seed.health = Some(seed.max_health * 0.35);
    seed.tags.push("norotate".into());
    draw_only(&mut seed, Some(2));
    let (start, mut used) = (Instant::now(), None::<Instant>);
    let mut now = start;
    let prophet = spawn_one(&mut t, seed, now);
    // Its frame: x to its left, y up, z ahead.
    let ([fx, fy, fz], (sin, cos)) = (prophet.position, prophet.yaw.sin_cos());
    let way = |[x, y, z]: [f32; 3]| [x * cos + z * sin, y, z * cos - x * sin];
    let place = |at| {
        let [x, y, z] = way(at);
        [fx + x, fy + y, fz + z]
    };
    put(&mut t, 1, place([0.0, 2.5, 0.0]), [0.0; 3]);
    while used.is_none_or(|from| now - from < Duration::from_secs(3)) {
        assert!(now - start < Duration::from_secs(10), "no use");
        now += TICK;
        let told = to(&t.registry.tick(now), 1);
        let use_of = |e: &WorldEvent| matches!(e, WorldEvent::MobAttack { mob, .. } if *mob == prophet.entity);
        used = used.or(told.iter().any(use_of).then_some(now));
    }
    // Through the rest place, from 3.3 before it, then from 2 before it at the dropped eye.
    let shots = [([1.87, 6.62, 3.3], -1.0, 0), ([2.47, 0.74, 2.0], 1.0, 1)];
    for (counter, (from, along, wanted)) in (1i64..).zip(shots) {
        let (path, item, hit) = (
            format!("{bullet}_shooter"),
            counter.unsigned_abs(),
            ShotHit::Full,
        );
        let begin = AbilityInput::Begin {
            item,
            counter,
            path,
            hit,
        };
        let (origin, direction) = (place(from), way([0.0, 0.0, along]));
        let shot = AbilityInput::Shot {
            counter,
            origin,
            direction,
        };
        let mut told = to(&t.registry.ability_input(SessionId(1), begin, now), 1);
        told.extend(to(&t.registry.ability_input(SessionId(1), shot, now), 1));
        for _ in 0..15 {
            now += TICK;
            told.extend(to(&t.registry.tick(now), 1));
        }
        let on = |event: &&WorldEvent| matches!(event, WorldEvent::MobHit { mob, .. } if *mob == prophet.entity);
        assert_eq!(told.iter().filter(on).count(), wanted, "{from:?}");
    }
}

/// A Hydrakken's `COL_torso` capsules lie centred on their bone, the second
/// at its offset times scale 2 (`FUN_1407f1e40`, `FUN_1408c7fb0`, `FUN_14077c6a0`).
#[test]
fn torso_capsule_centred_on_bone() {
    use libretrv_content::tables::*;
    use libretrv_world::{abilities::AbilityInput, ability_entities::ShotHit};
    let Some(install) = installed() else { return };
    let content = libretrv_world::WorldContent::from_install(&install, "en").unwrap();
    // A straight bullet of 100 at 30 blocks a second, for 9 blocks.
    let (bullet, mut flies) = ("abilities/test/bullet", Projectile::default());
    (flies.hit.hit.flat, flies.hit.hit.damage_type) = (100, 0);
    let shot = Prefab {
        path: bullet.into(),
        components: vec![0x2E, 0xAE],
        gravity: Some(0.0),
        projectile: Some(Box::new(flies)),
        ..Default::default()
    };
    let shooter = AbilityUse {
        path: format!("{bullet}_shooter"),
        components: vec![0xBA],
        kind: UseKind::Shooter(Shooter {
            speed: 30.0,
            life: 0.3,
            bullets: vec![bullet.into()],
            ..Shooter::default()
        }),
        ..AbilityUse::default()
    };
    let prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([shot]));
    let uses = AbilityUses::from_uses([shooter]).with_readiness(&prefabs);
    let content = Arc::new(content.with_prefabs(prefabs).with_abilities(uses));
    let mut t = stage(&content);
    for (session, name) in [(1, "Alice"), (2, "Bob")] {
        let mut seed = PlayerSeed::new(t.account(name)).with_max_health(1e9);
        seed.base_stats[27] = 1.0;
        (t.registry.join_hub(&mut t.store, SessionId(session), seed)).unwrap();
    }
    let mut seed = titan_seed(&content, 4, Difficulty::Normal);
    seed.tags.push("norotate".into());
    draw_only(&mut seed, None);
    let mut now = Instant::now();
    let hydra = spawn_one(&mut t, seed, now);
    // Its frame: x to its left, y up, z ahead.
    let ([fx, fy, fz], (sin, cos)) = (hydra.position, hydra.yaw.sin_cos());
    let way = |[x, y, z]: [f32; 3]| [x * cos + z * sin, y, z * cos - x * sin];
    let place = |at| {
        let [x, y, z] = way(at);
        [fx + x, fy + y, fz + z]
    };
    let stand = |t: &mut Harness, session, at| put(t, session, place(at), [0.0; 3]);
    stand(&mut t, 2, [0.0; 3]);
    for _ in 0..10 {
        now += TICK;
        t.registry.tick(now);
    }
    // From 3 before it, 9 blocks back, across its right half, then 12.5 to its left; from 8 up,
    // down through its second `COL_torso`, then past that one's left end.
    let (back, down) = ([0.0, 0.0, -1.0], [0.0, -1.0, 0.0]);
    let shots = [
        ([-4.48, 2.5, 3.0], back, 1),
        ([12.43, 1.0, 3.0], back, 0),
        ([0.0, 8.0, -12.25], down, 1),
        ([6.75, 8.0, -12.4], down, 0),
    ];
    for (counter, ([x, y, z], along, wanted)) in (1i64..).zip(shots) {
        stand(&mut t, 1, [x, y - 1.0, z]);
        let (path, item, hit) = (
            format!("{bullet}_shooter"),
            counter.unsigned_abs(),
            ShotHit::Full,
        );
        let begin = AbilityInput::Begin {
            item,
            counter,
            path,
            hit,
        };
        let (origin, direction) = (place([x, y, z]), way(along));
        let shot = AbilityInput::Shot {
            counter,
            origin,
            direction,
        };
        let mut told = to(&t.registry.ability_input(SessionId(1), begin, now), 1);
        told.extend(to(&t.registry.ability_input(SessionId(1), shot, now), 1));
        for _ in 0..15 {
            now += TICK;
            told.extend(to(&t.registry.tick(now), 1));
        }
        let fired = told
            .iter()
            .any(|event| matches!(event, WorldEvent::BulletFired { .. }));
        let on = |event: &&WorldEvent| matches!(event, WorldEvent::MobHit { mob, .. } if *mob == hydra.entity);
        assert!(fired && told.iter().filter(on).count() == wanted, "{x} {z}");
    }
}

/// A Prophet's slaps hit at the tentacle's tip and `root_JNT` at their hit moments, its
/// combo 1.233 and 2.333 s apart, and its walk paced by the right slap's keys.
#[test]
fn slaps_hit_tip_and_base() {
    use libretrv_world::combat::{OUTGOING_DAMAGE, PHYSICAL_DAMAGE};
    let Some((content, mut t)) = titan_stage() else {
        return;
    };
    let [alice] = players(&mut t, None, ["Alice"], Some(1e9));
    let (tick, mut now) = (TICK.as_secs_f32(), Instant::now());
    let speed = tuning().ai.chase_speed();
    // One fight of `secs` from its first use: its sequence `drawn` alone, `gated` or not, turning
    // or not. Alice is `ahead` of it and from 1.2 s `aside` too. Returns the Prophet, and what
    // Alice is told, at seconds from its first use.
    let mut fight = |t: &mut Harness,
                     (drawn, gated): (usize, bool),
                     turns: bool,
                     ahead: f32,
                     aside: f32,
                     secs: f32| {
        let mut seed = titan_seed(&content, 2, Difficulty::Normal);
        seed.health = Some(seed.max_health * 0.5);
        with_stats(&mut seed, &[(PHYSICAL_DAMAGE, 7.0), (OUTGOING_DAMAGE, 1.0)]);
        seed.tags.extend((!turns).then(|| "norotate".to_owned()));
        let mut plan = (**seed.plan.as_ref().unwrap()).clone();
        for (index, sequence) in plan.sequences.iter_mut().enumerate() {
            assert!(index < 3 || sequence.moves.iter().all(|mv| mv.engine));
            sequence.weight *= u32::from(index == drawn);
            if !gated {
                sequence.gate = None;
            }
        }
        seed.plan = Some(Arc::new(plan));
        let prophet = spawn_one(t, seed, now);
        let ([x, y, z], (sin, cos)) = (prophet.position, prophet.yaw.sin_cos());
        let stand = |t: &mut Harness, aside: f32| {
            let (px, pz) = (x + ahead * sin + aside * cos, z + ahead * cos - aside * sin);
            put(t, 1, [px, y, pz], [0.0; 3]);
        };
        stand(t, 0.0);
        let (start, mut used, mut seen) = (now, None::<Instant>, Vec::new());
        while used.is_none_or(|from| (now - from).as_secs_f32() < secs) {
            assert!(now - start < Duration::from_secs(10), "no slap");
            now += TICK;
            let events = to(&t.registry.tick(now), 1);
            let uses = |event: &WorldEvent| matches!(event, WorldEvent::MobAttack { mob, .. } if *mob == prophet.entity);
            if used.is_none() && events.iter().any(uses) {
                used = Some(now);
            }
            let at = used.map_or(-1.0, |from| (now - from).as_secs_f32());
            if (1.2..1.2 + tick).contains(&at) {
                stand(t, aside);
            }
            seen.extend(events.into_iter().map(|event| (at, event)));
        }
        t.registry.despawn_mobs(SessionId(1), now).unwrap();
        (prophet.entity, seen)
    };
    let late = |at: f32, due: f32| (-1e-3..=tick + 1e-3).contains(&(at - due));
    // Its uses and its hits on Alice: (seconds, slot or amount).
    let told = |prophet: EntityId, seen: &[(f32, WorldEvent)]| {
        let (mut uses, mut hits) = (Vec::new(), Vec::new());
        for (at, event) in seen {
            match *event {
                WorldEvent::MobAttack { mob, slot, .. } if mob == prophet => uses.push((*at, slot)),
                WorldEvent::PlayerHurt {
                    victim,
                    attacker,
                    amount,
                    ..
                } if attacker == prophet && victim == alice => hits.push((*at, amount)),
                _ => {}
            }
        }
        (uses, hits)
    };
    let (prophet, seen) = fight(&mut t, (5, true), true, 1.5, 0.0, 4.7);
    let (uses, hits) = told(prophet, &seen);
    let [(0.0, 3), (right, 4), (left, 3)] = uses[..] else {
        panic!("{uses:?}")
    };
    assert!(late(right, 1.233) && late(left - right, 2.333), "{uses:?}");
    let due = [0.533, right + 0.567, right + 1.367, left + 0.533];
    assert_eq!(hits.len(), due.len(), "{hits:?}");
    for ((at, amount), due) in hits.iter().zip(due) {
        assert!(late(*at, due) && *amount == 7.0, "{hits:?}");
    }
    let (prophet, seen) = fight(&mut t, (3, true), false, 4.75, 0.0, 4.7);
    let (_, hits) = told(prophet, &seen);
    assert!(
        matches!(hits[..], [(at, 7.0), ..] if late(at, 0.533)),
        "{hits:?}"
    );
    // Its course as told: (seconds, yaw, speed).
    let (prophet, seen) = fight(&mut t, (4, false), true, 20.0, 4.0, 4.7);
    let course: Vec<(f32, f32, f32)> = (seen.iter())
        .filter_map(|(at, event)| match *event {
            WorldEvent::MobMoved {
                mob, yaw, velocity, ..
            } if mob == prophet => Some((*at, yaw, velocity[0].hypot(velocity[2]))),
            WorldEvent::MobTurned { mob, yaw } if mob == prophet => Some((*at, yaw, f32::NAN)),
            _ => None,
        })
        .collect();
    let paced = |from: f32| {
        course
            .iter()
            .find(|(at, _, pace)| *at >= from && !pace.is_nan())
    };
    let early = |(at, _, pace): &&(f32, f32, f32)| *at < 0.367 && !pace.is_nan();
    let (_, _, before) = course.iter().rfind(early).unwrap();
    let (slowed, _, half) = paced(0.367).unwrap();
    let (sped, _, full) = paced(2.3).unwrap();
    assert!(
        (before - speed).abs() < 1e-3 && (half - speed / 2.0).abs() < 1e-3,
        "{course:?}"
    );
    assert!(
        late(*slowed, 0.367 + tick) && late(*sped, 2.3 + tick),
        "{course:?}"
    );
    assert!((full - speed).abs() < 1e-3, "{course:?}");
    let mut slow = (course.iter()).filter(|(at, ..)| (0.367 + 2.0 * tick..2.3).contains(at));
    assert!(slow.all(|(.., pace)| pace.is_nan() || (pace - half).abs() < 1e-3));
    let (_, held, _) = course.iter().rfind(|(at, ..)| *at < 1.1).unwrap();
    let turned = course.iter().find(|(at, yaw, _)| *at >= 1.1 && yaw != held);
    assert!(
        turned.is_some_and(|(at, ..)| (1.733..2.3).contains(at)),
        "{course:?}"
    );
}

/// A Dreadnought backs off from Alice inside its 0xDE f0, to a spot on the half turn away from
/// her, facing its way, and turns back at its stop; a `norotate` Spike Walker keeps its birth yaw.
#[test]
fn norotate_titan_never_turns() {
    use libretrv_world::mobs::{angle_between, yaw_to};
    let Some((content, mut t)) = titan_stage() else {
        return;
    };
    players(&mut t, None, ["Alice"], None);
    // The Titan of `floor`, whose hits deal nothing and which draws nothing but where it
    // `draws`, tagged `tags`, Alice `away` blocks before it.
    let titan = |t: &mut Harness, floor: usize, (draws, tags): (bool, &[&str]), away: f32, now| {
        round(t, [1.5, 32.0, -0.5], 0.0, 0.0, 0.0);
        let mut seed = titan_seed(&content, floor, Difficulty::Normal);
        (seed.swing.health_share, seed.swing.factor) = (0.0, 0.0);
        with_stats(&mut seed, &[(libretrv_world::combat::PHYSICAL_DAMAGE, 0.0)]);
        if !draws {
            draw_only(&mut seed, None);
        }
        seed.tags.extend(tags.iter().map(|tag| (*tag).to_owned()));
        let titan = spawn_one(t, seed, now);
        round(t, titan.position, away, titan.yaw, 0.0);
        titan
    };
    let (born, tick) = (Instant::now(), TICK.as_secs_f32());
    let mut now = born;
    let dreadnought = titan(&mut t, 5, (false, &[]), 1.5, now);
    let [x, y, z] = dreadnought.position;
    let her = [
        x + 1.5 * dreadnought.yaw.sin(),
        y,
        z + 1.5 * dreadnought.yaw.cos(),
    ];
    // Its turns, and its moves with where they set off from, for 2 s.
    let mut course = Vec::new();
    while now - born < Duration::from_secs(2) {
        now += TICK;
        for event in to(&t.registry.tick(now), 1) {
            match event {
                WorldEvent::MobTurned { mob, yaw } if mob == dreadnought.entity => {
                    course.push((now, yaw, None));
                }
                WorldEvent::MobMoved {
                    mob,
                    position,
                    yaw,
                    velocity,
                    ..
                } if mob == dreadnought.entity => {
                    course.push((now, yaw, Some((position, velocity))))
                }
                _ => {}
            }
        }
    }
    let backs = course
        .iter()
        .position(|(_, _, moved)| moved.is_some_and(|(_, velocity)| velocity != [0.0; 3]));
    let backs = backs.expect("no back-off");
    assert!(backs > 0, "{course:?}");
    let ((set_off, yaw, moved), (turned, way, turn)) = (course[backs], course[backs - 1]);
    let (from, [vx, _, vz]) = moved.unwrap();
    let share = content.prefabs.get("npc/shadowtitan/dreadnought");
    let back = dreadnought.speed * 0.1 * share.and_then(|p| p.back_pace).unwrap();
    assert!((vx.hypot(vz) - back).abs() < 1e-3, "{vx} {vz} {back}");
    assert!(
        angle_between(vx.atan2(vz), yaw_to(her, from)) < HALF_TURN_AWAY,
        "away from her"
    );
    // Its way turned to a tick before it sets off, and to her again as it stops.
    let its_way = turn.is_none() && turned + TICK == set_off && yaw == way;
    assert!(
        its_way && angle_between(way, yaw_to(her, from)) < HALF_TURN_AWAY,
        "{course:?}"
    );
    let stops = course[backs..]
        .iter()
        .find_map(|(_, yaw, moved)| match moved {
            Some((at, velocity)) if *velocity == [0.0; 3] => Some((*at, *yaw)),
            _ => None,
        });
    let (stood, faces) = stops.expect("no stop");
    assert!(
        angle_between(faces, yaw_to(stood, her)) < 1e-3,
        "{course:?}"
    );
    t.registry.despawn_mobs(SessionId(1), now).unwrap();
    let fixed = titan(&mut t, 1, (true, &["norotate"]), 15.0, now);
    let (start, mut angle, mut yaws, mut curled) = (now, fixed.yaw, Vec::new(), None);
    while now - start < Duration::from_secs(10) {
        angle += 0.3 * tick;
        round(&mut t, fixed.position, 15.0, angle, 4.5);
        now += TICK;
        for event in to(&t.registry.tick(now), 1) {
            match event {
                WorldEvent::MobMoved { mob, yaw, .. }
                | WorldEvent::MobPosition { mob, yaw, .. }
                | WorldEvent::MobTurned { mob, yaw }
                    if mob == fixed.entity =>
                {
                    yaws.push(yaw);
                }
                WorldEvent::MobAttack { mob, slot: 4, .. } if mob == fixed.entity => {
                    curled = curled.or(Some((now - start).as_secs_f32()));
                }
                _ => {}
            }
        }
    }
    assert!(curled.is_some_and(|at| at < 3.0), "{curled:?}");
    assert!(yaws.iter().all(|yaw| *yaw == fixed.yaw), "{yaws:?}");
}

/// A Titan's sequence is on the engine only where its uses' keys run whole and its
/// spawns bear roster mobs; the Hydrakken's bite has its swing.
#[test]
fn titan_sequence_runs_whole() {
    let Some((content, _)) = titan_stage() else {
        return;
    };
    let bite = content.swings.get(
        "npc/shadowtitan/hydra",
        "abilities/npc/shadowtitan/hydra_bite_cc",
    );
    let hit = bite.and_then(|bite| bite.hits().next());
    assert!(hit.is_some_and(|hit| (hit - 0.533).abs() < 1e-3), "{hit:?}");
    // Whether each sequence of the Titan of `floor` is on the engine.
    let engine = |floor: usize| -> Vec<bool> {
        let seed = titan_seed(&content, floor, Difficulty::Normal);
        let sequences = &seed.plan.as_ref().unwrap().sequences;
        let on = |sequence: &libretrv_world::mobs::BossSequence| {
            sequence.moves.iter().all(|mv| mv.engine)
        };
        sequences.iter().map(on).collect()
    };
    let (walker, prophet, pinata, luna) = (engine(1), engine(2), engine(3), engine(6));
    assert!(walker[1] && walker[2] && walker[5], "{walker:?}");
    assert!(prophet.iter().all(|on| *on), "{prophet:?}");
    assert!(pinata.iter().all(|on| *on), "{pinata:?}");
    assert!(luna.iter().all(|on| *on), "{luna:?}");
    let ready = |path: &str| {
        let path = format!("abilities/{path}");
        libretrv_content::tables::Readiness::of_chain(&path, &content.prefabs).chain_ready()
    };
    assert!(ready("npc/shadowtitan/prophet_eyeshake_eye_spawn"));
    let shot = "abilities/npc/shadowtitan/prophet_floateye_shoot";
    assert!(
        libretrv_content::tables::Readiness::of_brain_use(shot, &content.prefabs).chain_ready()
    );
    assert!(ready("dinotamer/meat_summon_effect_spawnnpc_dps"));
    let tombraiser = (content.abilities).readiness("abilities/tombraiser/basic_attack_normal");
    assert!(tombraiser.is_some_and(libretrv_content::tables::Readiness::is_ready));
}
