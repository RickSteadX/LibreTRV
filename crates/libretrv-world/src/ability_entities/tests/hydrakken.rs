//! The install's Hydrakken (`TRV_INSTALL`).

use super::*;

/// A Hydrakken spits only over a clear low arc (its gate made up as 38 under -30), its 5
/// globs from its posed `VFX_mouth_CC` on the dice's yaws; the Dreadnought's salvo rocket.
#[test]
fn hydrakken_spits_low_arc() {
    let Some(real) = installed() else { return };
    let npc = |path: &str| format!("abilities/npc/shadowtitan/{path}");
    // The salvo spawner made up to list its rocket twice.
    let salvo = npc("dreadnought_salvo_effect_target_left");
    let twice = "abilities/test/twice";
    let mut listed = real.prefabs.get(&prefab_key(&salvo)).unwrap().clone();
    listed.path = twice.to_owned();
    if let Some(EffectDetail::Spawn(spawn)) = listed.effect.as_mut().map(|e| &mut e.detail) {
        spawn.prefabs = vec![spawn.prefabs[0].clone(); 2];
    }
    // Its spit's gate's spawner, made up as 38 under -30.
    let seed = titan_seed(&real, 4);
    let spit = seed.plan.as_ref().unwrap().sequences[8].first.as_deref();
    let gated = real
        .prefabs
        .get(spit.unwrap())
        .and_then(|spit| spit.throws.clone());
    let mut gate = real.prefabs.get(&gated.unwrap()).unwrap().clone();
    if let Some(EffectDetail::Spawn(spawn)) = gate.effect.as_mut().map(|e| &mut e.detail) {
        let throw = spawn.throw.as_mut().unwrap();
        (throw.speed, throw.gravity) = (38.0, -30.0);
    }
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| {
        let all = std::iter::once(gate).chain(real.prefabs.iter().cloned());
        let prefabs = Prefabs::from_prefabs(all.chain([listed]));
        real.with_prefabs(prefabs)
    });
    rig.join(1);
    let content = Arc::clone(&rig.instance().sim.content);
    let mut seed = titan_seed(&content, 4);
    hits_for(&mut seed, 1.0);
    draw_only(&mut seed, Some(8));
    let spawned = rig.registry.spawn_mobs(SessionId(1), seed, 1, rig.t0);
    let hydra = spawned.unwrap().mobs[0].clone();
    let (feet, yaw) = (hydra.position, hydra.yaw);
    let ahead = |far: f32| [feet[0] + far * yaw.sin(), GROUND, feet[2] + far * yaw.cos()];
    let centre = |[x, _, z]: [f32; 3]| [x, GROUND + crate::motion::PLAYER_BOUNDS[1] / 2.0, z];
    rig.place(1, ahead(40.0)[0], ahead(40.0)[2]);
    // A wall of 7 * 7 cells from `low` to `high`, 20 blocks ahead.
    let [mx, _, mz] = ahead(20.0).map(|axis| axis.floor() as i32);
    let wall = |low: i32, high: i32| -> Vec<[i32; 3]> {
        let side = move |y| (-3..=3).flat_map(move |x| (-3..=3).map(move |z| [mx + x, y, mz + z]));
        (low..high).flat_map(side).collect()
    };
    let spits = |rig: &mut Rig, span: std::ops::Range<u64>| {
        span.step_by(40).find(|&ms| {
            let told = rig.tick(ms);
            let mut events = to(&told, 1).into_iter();
            events.any(|e| matches!(e, WorldEvent::MobAttack { mob, .. } if *mob == hydra.entity))
        })
    };
    let ground = crate::provisional::GROUND_BLOCK_PREFIXES;
    let ground = content.blocks.pick(ground);
    rig.blocks(&wall(32, 39), ground.unwrap());
    assert_eq!(spits(&mut rig, 40..6_000), None, "behind a low wall");
    rig.blocks(&wall(39, 72), ground.unwrap());
    assert_eq!(spits(&mut rig, 6_000..12_000), None, "behind a tall wall");
    for [x, y, z] in wall(32, 72) {
        let cell = BlockPos::new(x, y, z);
        let cleared = rig.registry.edit_block(SessionId(1), cell, Block::Air);
        cleared.unwrap();
    }
    // Its spew's key in `ability_shoot_cc`, and its throw.
    let (creature, spew) = ("npc/shadowtitan/hydra", npc("hydra_acidspit_spew_cc"));
    let keys = &content.prefabs.get(creature).unwrap().text_keys;
    let key = keys.iter().find(|key| key.effect == prefab_key(&spew));
    let shoot = content.keys.get(creature, "ability_shoot_cc").unwrap();
    let mut keyed = (0..64).filter_map(|n| shoot.nth(n));
    let keyed = keyed.find(|(_, event)| event.eq_ignore_ascii_case(&key.unwrap().key));
    let spewed = (keyed.unwrap().0 * 1_000.0).round() as u64;
    let thrown = content.prefabs.get(&spew).and_then(Prefab::thrown).unwrap();
    let at = spits(&mut rig, 12_000..18_000).expect("a spit over a clear arc") + spewed;
    let (dice, who) = (Dice::landing_at(0.5), (hydra.entity, hydra.entity, None));
    let mut draws = dice.clone();
    let told = rig.outside(at, |instance, now| {
        instance.sim.dice = dice;
        let spews = (0..5).map(|_| instance.apply_effect(who, &spew, Via::Hit, now));
        spews.flatten().collect::<Vec<_>>()
    });
    let glob = npc("hydra_acidspit_projectile");
    let mut globs = born(&told);
    globs.retain(|view| view.prefab == glob);
    // Each spew, which holds attachment effects, is told on the Titan in map f0.
    let spews: Vec<EntityId> = (to(&told, 1).into_iter())
        .filter_map(|e| match e {
            WorldEvent::EffectAdded {
                holder,
                effect,
                prefab,
                map: EffectMap::F0,
                ..
            } if *holder == hydra.entity && *prefab == prefab_key(&spew) => Some(*effect),
            _ => None,
        })
        .collect();
    assert_eq!(spews.len(), 5);
    let pose = shoot.pose("VFX_mouth_CC", spewed as f32 / 1_000.0);
    let mouth = cells::turned(pose.unwrap().position.map(|axis| axis * 2.0), yaw);
    let mouth: [f32; 3] = std::array::from_fn(|k| feet[k] + mouth[k]);
    let aim = centre(ahead(40.0));
    let (dx, dz) = (aim[0] - mouth[0], aim[2] - mouth[2]);
    let (reach, rise, heading) = (dx.hypot(dz), aim[1] - mouth[1], dx.atan2(dz));
    // The low arc at the spew's f0 under its f1.
    let (s, g) = (thrown.speed, -thrown.gravity);
    let root = (s.powi(4) - g * (g * reach * reach + 2.0 * rise * s * s)).sqrt();
    let pitch = ((s * s - root) / (g * reach)).atan();
    let off = |a: f32| ((a + TAU / 2.0).rem_euclid(TAU) - TAU / 2.0).abs();
    let pitch_of = |v: [f32; 3]| (v[1] / v.iter().map(|k| k * k).sum::<f32>().sqrt()).asin();
    let mut draw = |[low, high]: [f32; 2]| low + (high - low) * draws.unit();
    assert_eq!(globs.len(), 5);
    for view in &globs {
        let (v, at) = (view.velocity.unwrap(), view.position);
        let speed = v.iter().map(|k| k * k).sum::<f32>().sqrt();
        let (k, turn) = (draw(thrown.factor), draw(thrown.yaw).to_radians());
        assert!((0..3).all(|k| (at[k] - mouth[k]).abs() < 1e-3), "{view:?}");
        assert!((speed - k * s).abs() < 1e-3, "{speed} {k}");
        assert!(off(v[0].atan2(v[2]) - heading - turn) < 1e-4, "{turn}");
        assert!((pitch_of(v) - pitch).abs() < 1e-3);
        assert!(off(view.yaw.unwrap() - heading) < 1e-4);
    }
    // Running from it at 4 a second, she is led: a sixth takes the low arc to where she will be
    // at its flight's end (the exe leads by her whole velocity), higher than the still arc.
    let (away, still) = ([4.0 * yaw.sin(), 0.0, 4.0 * yaw.cos()], Rotation::default());
    let there = Position::new(aim[0], GROUND, aim[2]);
    let moved = rig.registry.move_player(SessionId(1), there, still, away);
    moved.unwrap();
    let led = rig.outside(at, |instance, now| {
        instance.apply_effect(who, &spew, Via::Hit, now)
    });
    let led = born(&led).into_iter().find(|view| view.prefab == glob);
    let led = pitch_of(led.unwrap().velocity.unwrap());
    let (mut flight, mut lead) = (0.0f32, pitch);
    for _ in 0..60 {
        let d: [f32; 3] = std::array::from_fn(|k| aim[k] + away[k] * flight - mouth[k]);
        let (far, up) = (d[0].hypot(d[2]), d[1]);
        let root = (s.powi(4) - g * (g * far * far + 2.0 * up * s * s)).sqrt();
        lead = ((s * s - root) / (g * far)).atan();
        flight = far / (s * lead.cos());
    }
    assert!(led > pitch + 0.01, "{led} {pitch}");
    assert!((led - lead).abs() < 1e-3, "{led} {lead}");
    // The first, of k 1, flies at its own gravity, with Alice out of its way. The spews go two
    // ticks on.
    rig.place(1, aim[0] + 12.0 * yaw.cos(), aim[2] - 12.0 * yaw.sin());
    let (first, mut rest, mut ended) = (globs[0].clone(), None, Vec::new());
    for ms in (at + 7..at + 3_000).step_by(40) {
        let told = rig.tick(ms);
        rest = rest.or(gone(&told).into_iter().find(|(id, _)| *id == first.entity));
        let ends = to(&told, 1).into_iter().filter(
            |e| matches!(e, WorldEvent::EffectRemoved { effect, .. } if spews.contains(effect)),
        );
        ended.extend(ends.map(|_| ms - at));
    }
    assert_eq!(ended, [87; 5]);
    // How far it lands at `gravity`, falling as a flight steps (`Flight::at`).
    let landing = |gravity: f32| {
        let [vx, vy, vz] = first.velocity.unwrap();
        let up = vy - gravity * STEP_SECONDS / 2.0;
        let fall = (up + (up * up + 2.0 * gravity * (mouth[1] - GROUND)).sqrt()) / gravity;
        vx.hypot(vz) * fall
    };
    let own = content.prefabs.get(&glob).and_then(|prefab| prefab.gravity);
    let (own, solve) = (-own.unwrap(), g);
    let (_, rest) = rest.expect("the glob lands");
    let landed = (rest[0] - mouth[0]).hypot(rest[2] - mouth[2]);
    let (at_own, at_solve) = (landing(own), landing(solve));
    let told = format!("{landed} of {reach}: {at_own} at {own}, {at_solve} at {solve}");
    assert!((landed - at_own).abs() < 0.2, "{told}");
    assert!(landed > at_solve + 1.0, "{told}");

    let told = rig.outside(at + 3_000, |instance, now| {
        instance.sim.dice = Dice::landing_at(0.0);
        instance.apply_effect(who, &salvo, Via::Hit, now)
    });
    let rocket = npc("dreadnought_salvo_effect_projectile");
    let mut rockets = born(&told);
    rockets.retain(|view| view.prefab == rocket);
    assert_eq!(rockets.len(), 1);
    let aim = centre([aim[0] + 12.0 * yaw.cos(), 0.0, aim[2] - 12.0 * yaw.sin()]);
    let d: [f32; 3] = std::array::from_fn(|k| aim[k] - feet[k]);
    let line = d.iter().map(|k| k * k).sum::<f32>().sqrt();
    let v = rockets[0].velocity.unwrap();
    // (r dx, L + r (dy - L), r dz): its rise over its run gives r.
    let r = line / (v[1] / v[0].hypot(v[2]) * d[0].hypot(d[2]) - d[1] + line);
    assert!((r - 0.3).abs() < 0.01, "{r}");
    // Made up to list its rocket twice, it throws two.
    let told = rig.outside(at + 3_000, |instance, now| {
        instance.apply_effect(who, twice, Via::Hit, now)
    });
    let rockets = born(&told).into_iter().filter(|view| view.prefab == rocket);
    assert_eq!(rockets.count(), 2);
}

/// A Hydrakken glob's pool turns the 3 * 3 cells round it to acid for 12 s, splashes
/// Alice for 5.5 * PD, and a second pool bears a `nokillcredit` snake.
#[test]
fn pool_lays_acid_and_snake() {
    let Some(real) = installed() else { return };
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    let alice = rig.join(1);
    let content = Arc::clone(&rig.instance().sim.content);
    let mut seed = titan_seed(&content, 4);
    hits_for(&mut seed, 10.0);
    draw_only(&mut seed, None);
    let spawned = rig.registry.spawn_mobs(SessionId(1), seed, 1, rig.t0);
    let hydra = spawned.unwrap().mobs[0].entity;
    // A pit three deep beside (4, 31, 0), the cell the glob drops on.
    for y in 29..32 {
        let dug = rig
            .registry
            .edit_block(SessionId(1), BlockPos::new(3, y, 0), Block::Air);
        dug.unwrap();
    }
    rig.place(1, 5.5, 0.5);
    let drop = EntitySpawn {
        velocity: [0.0, -5.0, 0.0],
        mob: true,
        ..EntitySpawn::new(
            &npc("hydra_acidspit_projectile"),
            [4.5, GROUND + 3.0, 0.5],
            hydra,
        )
    };
    rig.spawn(drop, 0);
    let area = npc("hydra_acidspit_area");
    let landed = (1..100).map(|k| 20 * k).find_map(|ms| {
        let told = rig.tick(ms);
        let pool = born(&told)
            .into_iter()
            .find(|view| view.prefab == area)
            .cloned();
        pool.map(|pool| (ms, pool, told))
    });
    let (at, pool, told) = landed.expect("the glob lands");
    let changed = |told: &[Outgoing]| -> Vec<(BlockPos, Block)> {
        let changes = to(told, 1).into_iter().filter_map(|event| match event {
            WorldEvent::BlocksChanged(changes) => Some(changes.iter().map(|c| (c.pos, c.block))),
            _ => None,
        });
        changes.flatten().collect()
    };
    let cells = |changes: &[(BlockPos, Block)]| -> BTreeSet<BlockPos> {
        changes.iter().map(|(pos, _)| *pos).collect()
    };
    let off = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| (a[k] - b[k]).abs()).fold(0.0, f32::max);
    assert!(off(pool.position, [4.5, GROUND, 0.5]) < 0.01, "{pool:?}");
    let acid = content
        .blocks
        .item_block("placeable/block/gameplay/acid")
        .unwrap();
    let square = (3..6).flat_map(|x| (-1..2).map(move |z| BlockPos::new(x, 32, z)));
    let laid: BTreeSet<BlockPos> = square
        .filter(|pos| *pos != BlockPos::new(3, 32, 0))
        .collect();
    let put = changed(&told);
    assert!(put.iter().all(|(_, block)| *block == Block::Palette(acid)));
    assert_eq!(cells(&put), laid);
    let kind = content.blocks.material(acid).unwrap().block_type;
    for &pos in &laid {
        let cell = rig.view().cell_at(pos, true).unwrap();
        assert_eq!(
            (i64::from(cell.kind), cell.data & 0x2000_0000),
            (kind, 0x2000_0000)
        );
        assert_eq!(cell.data & 0x00FF_FFFF, 0, "{pos:?}");
    }
    // The splash, 5.5 * its PhysicalDamage, at once and three fires (0.36 s) on: the two between
    // come in her hit window.
    let splashes = |told: &[Outgoing]| {
        let hurt = to(told, 1).into_iter().filter_map(|event| match event {
            WorldEvent::PlayerHurt {
                victim,
                attacker,
                amount,
                ..
            } if *victim == alice => Some((*attacker, *amount)),
            _ => None,
        });
        hurt.collect::<Vec<_>>()
    };
    let mut hurt = vec![(at, splashes(&told))];
    for ms in (at + 40..=at + 400).step_by(40) {
        hurt.push((ms, splashes(&rig.tick(ms))));
    }
    hurt.retain(|(_, hits)| !hits.is_empty());
    let explosion = content.prefabs.get(&npc("hydra_acidspit_explosion"));
    let detail = explosion.and_then(|prefab| Some(&prefab.effect.as_ref()?.detail));
    let Some(EffectDetail::Damage(damage)) = detail else {
        panic!("{detail:?}");
    };
    let amount = f64::from(damage.start.hit.factor * 10.0).round();
    assert_eq!(
        hurt,
        [
            (at, vec![(hydra, amount)]),
            (at + 360, vec![(hydra, amount)])
        ]
    );
    // Gone at 12 s, its cells back as they were by then, and nothing more; the pit filled at 1 s,
    // the cell over it is taken in that tick, and goes back 12 s later.
    rig.place(1, 30.5, 0.5);
    let (mut back, mut gone_at, mut over_pit) = (Vec::new(), None, Vec::new());
    let ground = crate::provisional::GROUND_BLOCK_PREFIXES;
    let (ground, pit) = (content.blocks.pick(ground), BlockPos::new(3, 32, 0));
    for ms in (at + 440..=at + 13_000).step_by(40) {
        if ms == at + 1_000 {
            rig.blocks(&[[3, 31, 0]], ground.unwrap());
        }
        let told = rig.tick(ms);
        let mut changes = changed(&told);
        let over = changes.iter().filter(|(pos, _)| *pos == pit);
        over_pit.extend(over.map(|&(_, block)| (ms, block)));
        changes.retain(|(pos, _)| laid.contains(pos));
        if !changes.is_empty() {
            back.push((ms, changes));
        }
        if gone(&told).iter().any(|(entity, _)| *entity == pool.entity) {
            gone_at = Some(ms);
        }
    }
    assert_eq!(gone_at, Some(at + 12_040));
    // The liquid flow wakes on every change. So the pit's acid, which stands till 13 s,
    // runs into the freed cells beside it a step (0.5 s) after the next tick. They go
    // back with it, in its batch.
    let [
        (when, changes),
        (flowed_at, flowed),
        (with_pit_at, with_pit),
    ] = &back[..]
    else {
        panic!("{back:?}");
    };
    assert!((at + 12_000..=at + 12_040).contains(when), "{when}");
    assert_eq!(cells(changes), laid);
    assert!(changes.iter().all(|(_, block)| *block == Block::Air));
    assert!((when + 500..=when + 600).contains(flowed_at), "{flowed_at}");
    let beside_pit = [[3, -1], [3, 1], [4, 0]].map(|[x, z]| BlockPos::new(x, 32, z));
    assert_eq!(cells(flowed), BTreeSet::from(beside_pit));
    let (put, back_at) = (Block::Palette(acid), at + 13_000);
    assert_eq!(over_pit, [(at + 1_000, put), (back_at, Block::Air)]);
    assert_eq!(
        (*with_pit_at, cells(with_pit)),
        (back_at, BTreeSet::from(beside_pit))
    );
    // A pool where no one stands, the dice on its snake.
    let told = rig.outside(at + 13_040, |instance, now| {
        instance.sim.dice = Dice::landing_at(0.9);
        let (sim, blocks) = instance.sim_and_blocks();
        let spawn = EntitySpawn {
            mob: true,
            ..EntitySpawn::new(&area, [10.5, GROUND + 0.001, 8.5], hydra)
        };
        sim.spawn_at(&blocks, spawn, now, 0)
    });
    let snakes: Vec<&MobView> = to(&told, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::MobSpawned(view) => Some(&**view),
            _ => None,
        })
        .collect();
    let [snake] = &snakes[..] else {
        panic!("{snakes:?}");
    };
    assert_eq!(snake.owner, Some(hydra));
    assert!(
        snake.tags.iter().any(|tag| tag == "nokillcredit"),
        "{snake:?}"
    );
    let [x, _, z] = snake.position;
    assert!((x - 10.5).hypot(z - 8.5) < 0.5, "{snake:?}");
}

/// A lone Hydrakken pool, centred as in the capture, lays 12 cells of acid, flows a ring
/// of 14 half a second on, and all 26 go back to air in one batch at 12 s.
#[test]
fn pool_flows_acid_ring() {
    let Some(real) = installed() else { return };
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    rig.join(1);
    rig.place(1, 60.5, 60.5);
    let content = Arc::clone(&rig.instance().sim.content);
    let mut seed = titan_seed(&content, 4);
    draw_only(&mut seed, None);
    let spawned = rig.registry.spawn_mobs(SessionId(1), seed, 1, rig.t0);
    let hydra = spawned.unwrap().mobs[0].entity;
    let area = prefab_key("abilities/npc/shadowtitan/hydra_acidspit_area");
    let told = rig.outside(1_000, |instance, now| {
        instance.sim.dice = Dice::landing_at(0.0);
        let (sim, blocks) = instance.sim_and_blocks();
        let spawn = EntitySpawn {
            mob: true,
            ..EntitySpawn::new(&area, [10.01, GROUND + 0.001, 8.5], hydra)
        };
        sim.spawn_at(&blocks, spawn, now, 0)
    });
    let pool = born(&told)
        .iter()
        .find(|view| view.prefab == area)
        .unwrap()
        .entity;
    // Each tick's changed cells, with the kind and data each then holds.
    let (mut seen, mut gone_at) = (Vec::new(), None);
    for ms in (1_040..=14_000).step_by(40) {
        let told = rig.tick(ms);
        let changes = to(&told, 1).into_iter().filter_map(|event| match event {
            WorldEvent::BlocksChanged(changes) => Some(changes.iter().map(|change| change.pos)),
            _ => None,
        });
        let cell = |pos| {
            rig.view()
                .cell_at(pos, true)
                .map(|cell| (cell.kind, cell.data))
        };
        let changed: BTreeMap<BlockPos, Option<(u16, u32)>> =
            changes.flatten().map(|pos| (pos, cell(pos))).collect();
        if !changed.is_empty() {
            seen.push((ms, changed));
        }
        if gone(&told).iter().any(|(entity, _)| *entity == pool) {
            gone_at = Some(ms);
        }
    }
    let [(laid_at, laid), (flowed_at, flowed), (back_at, back)] = &seen[..] else {
        panic!("{seen:?}");
    };
    // Every acid cell, put or flowed by the liquid flow, carries data 0 below the
    // converter's flag and turn bits: acid's row has no levels, no falling bit and no cover.
    let shown = seen
        .iter()
        .flat_map(|(_, changed)| changed.values().flatten());
    let acid: Vec<&(u16, u32)> = shown.filter(|(kind, _)| [83, 84].contains(kind)).collect();
    assert_eq!(acid.len(), 26);
    assert!(
        acid.iter().all(|(_, data)| data & 0x07FF_FFFF == 0),
        "{acid:?}"
    );
    // 4 by 3 of acid at its act, the cells whose box lies within 1.25 of it.
    let xs: BTreeSet<i32> = laid.keys().map(|pos| pos.x).collect();
    let zs: BTreeSet<i32> = laid.keys().map(|pos| pos.z).collect();
    assert_eq!((xs.len(), zs.len(), laid.len()), (4, 3, 12), "{laid:?}");
    assert!(
        laid.iter()
            .all(|(pos, cell)| pos.y == 32 && cell.unwrap().0 == 83)
    );
    // Half a second on, flowing acid in the ring along their sides, and nothing more.
    let beside = |pos: &BlockPos| {
        [(1, 0), (-1, 0), (0, 1), (0, -1)].map(|(x, z)| BlockPos::new(pos.x + x, pos.y, pos.z + z))
    };
    let ring: BTreeSet<BlockPos> = laid
        .keys()
        .flat_map(beside)
        .filter(|pos| !laid.contains_key(pos))
        .collect();
    assert_eq!(flowed.keys().copied().collect::<BTreeSet<_>>(), ring);
    assert!(ring.len() == 14 && flowed.values().all(|cell| *cell == Some((84, 0))));
    assert!(
        (laid_at + 500..laid_at + 540).contains(flowed_at),
        "{flowed_at}"
    );
    // All 26 back to air in one batch 12 s after its act, as the pool goes.
    let patch: BTreeSet<BlockPos> = laid.keys().chain(&ring).copied().collect();
    assert_eq!(back.keys().copied().collect::<BTreeSet<_>>(), patch);
    assert!(
        back.values()
            .all(|cell| cell.is_none_or(|(kind, _)| kind == 0))
    );
    assert_eq!(
        (*back_at, gone_at),
        (laid_at + 12_000, Some(laid_at + 12_000))
    );
}

/// A Hydrakken's spray bears five snakes at half a zone mob's health whose bites, 0.367 s into
/// their use, stack an unrefreshed debuff of + 0.05 each.
#[test]
fn snakes_bite_and_stack_debuff() {
    let Some(real) = installed() else { return };
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    let alice = rig.join_seeded(1, most(1e9));
    let content = Arc::clone(&rig.instance().sim.content);
    let mut seed = titan_seed(&content, 4);
    seed.health = Some(seed.max_health * 0.35);
    hits_for(&mut seed, 100.0);
    draw_only(&mut seed, Some(27));
    let spawned = rig.registry.spawn_mobs(SessionId(1), seed, 1, rig.t0);
    let hydra = spawned.unwrap().mobs[0].clone();
    let (feet, (sin, cos)) = (hydra.position, hydra.yaw.sin_cos());
    let place = |rig: &mut Rig, ahead: f32, aside: f32| {
        let (x, z) = (ahead * sin + aside * cos, ahead * cos - aside * sin);
        rig.place(1, feet[0] + x, feet[2] + z);
    };
    place(&mut rig, 15.0, 0.0);
    let sprays = |told: &[Outgoing]| {
        let mut events = to(told, 1).into_iter();
        events.any(
            |e| matches!(e, WorldEvent::MobAttack { mob, slot: 11, .. } if *mob == hydra.entity),
        )
    };
    let at = (40..6_000).step_by(40).find(|&ms| sprays(&rig.tick(ms)));
    let (at, mut seen) = (at.expect("a spray"), Vec::new());
    run(&mut rig, at + 40..at + 440, &mut seen);
    let shot = npc("hydra_snake_projectile");
    let shots: Vec<(u64, EntityId)> = (seen.iter())
        .filter_map(|(ms, event)| match event {
            WorldEvent::AbilityEntitySpawned(view) if view.prefab == shot => {
                Some((*ms, view.entity))
            }
            _ => None,
        })
        .collect();
    assert!(shots.len() == 5 && shots.iter().all(|s| s.0 == at + 400));
    // Aside, out of the spray's wedge; she kills the first snake at its birth.
    place(&mut rig, 15.0, 20.0);
    let born_snake = |seen: &[(u64, WorldEvent)]| {
        seen.iter().find_map(|(_, event)| match event {
            WorldEvent::MobSpawned(first) => Some(first.clone()),
            _ => None,
        })
    };
    let mut ms = at + 440;
    while born_snake(&seen).is_none() && ms < at + 5_000 {
        run(&mut rig, ms..ms + 40, &mut seen);
        ms += 40;
    }
    let first = born_snake(&seen).expect("a snake");
    rig.place(1, first.position[0] + 1.0, first.position[2]);
    let blow = DamageInfo {
        flat: 1_000_000_000,
        damage_type: 0,
        ..DamageInfo::DEFAULT
    };
    let now = rig.at(ms - 40);
    let struck = rig
        .registry
        .strike(SessionId(1), Strike::Ability, Some(&blow), now, &|_| true);
    let struck = struck.unwrap().events;
    let died = |e: &&WorldEvent| matches!(e, WorldEvent::MobHit { died: true, mob, .. } if *mob == first.entity);
    let gained = |e: &&WorldEvent| matches!(e, WorldEvent::ExperienceGained { .. });
    assert!(to(&struck, 1).iter().any(died) && to(&struck, 1).iter().any(gained));
    place(&mut rig, 15.0, 20.0);
    run(&mut rig, ms..at + 20_000, &mut seen);
    let (mut snakes, mut rests, mut health) = (Vec::new(), Vec::new(), Vec::new());
    let (mut began, mut held, mut copies, mut most) = (BTreeMap::new(), Vec::new(), Vec::new(), 0);
    let mut ended = BTreeMap::new();
    let bite = content.prefabs.get(&npc("hydra_snake_attack_melee"));
    let dealt = (100.0 * bite.unwrap().hits[0].2.hit.factor).trunc();
    let half = |health: f64, snake: &MobView| (health / snake.max_health - 0.5).abs() < 1e-6;
    for (ms, event) in &seen {
        match event {
            WorldEvent::MobSpawned(snake) => snakes.push((*ms, snake.clone())),
            WorldEvent::MobHealth { mob, .. } => health.push(*mob),
            WorldEvent::AbilityEntityGone { entity, position } => rests.push((*entity, *position)),
            WorldEvent::MobAttack { mob, .. } => drop(began.insert(*mob, *ms)),
            WorldEvent::EffectAdded {
                holder,
                effect,
                prefab,
                ..
            } if *holder == alice && *prefab == npc("hydra_snake_attack_debuff_effect") => {
                held.push(*effect);
                copies.push((*ms, *effect));
            }
            WorldEvent::EffectRemoved { effect, .. } => {
                held.retain(|copy| copy != effect);
                ended.insert(*effect, *ms);
            }
            WorldEvent::EffectRefreshed { effect, .. } => assert!(!held.contains(effect)),
            // Each bite, cut to a whole point as every hit is, with the copies she holds then.
            WorldEvent::PlayerHurt {
                attacker, amount, ..
            } if began.contains_key(attacker) => {
                let snake = snakes.iter().find(|(_, snake)| snake.entity == *attacker);
                let told = snake.and_then(|(_, snake)| {
                    snake.told.iter().find(|(stat, _)| *stat == OUTGOING_DAMAGE)
                });
                let damage = f64::from((dealt * told.unwrap().1).trunc());
                let stacked = damage * (1.0 + 0.05 * held.len() as f64);
                let after = ms - began[attacker];
                let cut = (-1e-3..=1.001).contains(&(stacked - amount));
                assert!((367..407).contains(&after) && cut, "{after} {amount}");
                most = most.max(held.len());
            }
            _ => {}
        }
    }
    assert_eq!(snakes.len(), 5);
    for (_, snake) in &snakes {
        let at_rest = |r: &[f32; 3]| (0..3).all(|k| (r[k] - snake.position[k]).abs() < 1e-3);
        let rested = rests
            .iter()
            .any(|r| shots.iter().any(|s| s.1 == r.0) && at_rest(&r.1));
        let untagged = !snake.tags.iter().any(|tag| tag == "nokillcredit");
        let owned = snake.kind == "hydrasnek" && snake.owner == Some(hydra.entity);
        let own = snake.mods.iter().any(|(_, m)| m.modifier.amount == 0.5);
        let halved = half(snake.health, snake) && own && !health.contains(&snake.entity);
        assert!(owned && untagged && rested && halved, "{snake:?}");
    }
    // Each copy goes in the first tick past 5 s; those that end in time.
    let lasted = |(ms, id): &(u64, EntityId)| ended.get(id).map(|end| end - ms);
    let lasted: Vec<Option<u64>> = copies
        .iter()
        .filter(|c| c.0 + 5_040 <= at + 20_000)
        .map(lasted)
        .collect();
    assert!(
        most >= 2 && lasted.len() > 1 && lasted.iter().all(|end| *end == Some(5_040)),
        "{lasted:?}"
    );
    // Far off, the rest go 120 s after their births.
    place(&mut rig, 15.0, 80.0);
    seen.clear();
    run(&mut rig, at + 20_000..at + 122_000, &mut seen);
    for (born, snake) in snakes.iter().filter(|s| s.1.entity != first.entity) {
        let removed = seen.iter().find_map(|(ms, event)| match event {
            WorldEvent::MobRemoved { mob, .. } if *mob == snake.entity => Some(ms - born),
            _ => None,
        });
        assert!(removed.is_some_and(|after| (120_000..=120_040).contains(&after)));
    }
    // The Titan's summons at the most, each a pool's: a shot that lands bears nothing.
    let summons = content.data.tuning().world.titan_summons;
    let full = rig.outside(at + 122_000, |instance, now| {
        let who = (hydra.entity, hydra.entity, None);
        let pool = npc("hydra_acidspit_spawn_snake");
        let births = (0..summons).flat_map(|_| instance.apply_effect(who, &pool, Via::Hit, now));
        births.collect::<Vec<_>>()
    });
    let mob = |e: &&WorldEvent| matches!(e, WorldEvent::MobSpawned(_));
    let up = [feet[0] - 10.0 * cos, GROUND + 3.0, feet[2] + 10.0 * sin];
    let drop = EntitySpawn {
        velocity: [0.0, -5.0, 0.0],
        mob: true,
        ..EntitySpawn::new(&shot, up, hydra.entity)
    };
    let dropped = born(&rig.spawn(drop, at + 122_000))[0].entity;
    seen.clear();
    run(&mut rig, at + 122_040..at + 124_000, &mut seen);
    let gone = |e: &(u64, WorldEvent)| matches!(e.1, WorldEvent::AbilityEntityGone { entity, .. } if entity == dropped);
    let later = seen.iter().map(|e| &e.1).filter(mob).count();
    assert_eq!(to(&full, 1).into_iter().filter(mob).count(), summons);
    assert!(later == 0 && seen.iter().any(gone));
}

/// The install's effects a mob's 0x108 fires are refreshed or added as their bases say.
#[test]
fn periodic_spawner_effects_refresh_by_base() {
    let Some(root) = std::env::var_os("TRV_INSTALL") else {
        eprintln!("TRV_INSTALL is not set: skipped");
        return;
    };
    let install = libretrv_content::Install::open(root).unwrap();
    let real = WorldContent::from_install(&install, "en").unwrap();
    let spin = prefab_key("abilities/NPC/spin_short_damage");
    let pillar = prefab_key("abilities/npc/shadowtitan/luna_moonlight_pillar_aoe_players_effect");
    let aura = |fires: &str, period: f64, finds: bool| {
        let sphere = MeleeShape::Sphere { radius: 8.0 };
        let pulse = Pulse {
            applies: Applies {
                effect: fires.to_owned(),
                by_holder: true,
                ..Applies::default()
            },
            period,
            shape: (!finds).then_some(sphere),
            ..still_pulse()
        };
        let path = format!("abilities/test/aura_{}", fires.rsplit('/').next().unwrap());
        Prefab {
            finder: (finds.then(|| finder_of(16, 8.0, &[HOSTILE], NONE))).map(Box::new),
            ..effect(&path, 0x108, -1.0, &[], EffectDetail::Pulse(pulse))
        }
    };
    // `from` made up at `path` as `change` says, dealing nothing, so that only the pillar's hits
    // open Alice's hit window.
    let made = |from: &str, path: &str, change: fn(&mut Prefab)| {
        let mut made = real.prefabs.get(from).unwrap().clone();
        made.path = format!("abilities/test/{path}");
        change(&mut made);
        if let Some(EffectDetail::Damage(damage)) = made.effect.as_mut().map(|e| &mut e.detail) {
            for part in [&mut damage.start, &mut damage.tick, &mut damage.end] {
                part.hit = DamageInfo::DEFAULT;
            }
        }
        made
    };
    // The spin; the pillar made up to end at a 0x142 of 1 s, to take 2 refreshes at most (f8),
    // and to take its own caster's alone (f18), which two mobs fire.
    let spin = made(&spin, "spin", |_| {});
    let ends = made(&pillar, "ends", |made| made.lifetime = Some(1.0));
    let most = made(&pillar, "most", |made| made.refreshes.most = 2);
    let own = made(&pillar, "own", |made| made.refreshes.own_caster = true);
    let auras = [
        aura(&spin.path, 0.2, true),
        aura(&pillar, 0.04, false),
        aura(&ends.path, 0.04, false),
        aura(&most.path, 0.04, false),
        aura(&own.path, 0.04, false),
        aura(&own.path, 0.04, false),
    ];
    let made = [spin.clone(), ends.clone(), most.clone(), own.clone()];
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| {
        let prefabs = auras.iter().chain(&made).cloned();
        let prefabs = Prefabs::from_prefabs(prefabs.chain(real.prefabs.iter().cloned()));
        real.with_prefabs(prefabs)
    });
    rig.join(1);
    // Five stand beside her at most, a sixth with the first.
    let mut mobs = rig.mobs(1, standing_mob(), 5);
    mobs.extend(rig.mobs(1, standing_mob(), 1));
    let mut told = Vec::new();
    for (mob, aura) in mobs.iter().zip(&auras) {
        told.extend(rig.outside(0, |instance, now| {
            instance.apply_effect((*mob, *mob, None), &aura.path, Via::Hit, now)
        }));
    }
    // What Alice is told of each effect, and of each mob's hits on her.
    let (mut seen, mut names) = (BTreeMap::<_, Vec<_>>::new(), BTreeMap::new());
    let mut hits = BTreeMap::<_, Vec<u64>>::new();
    let mut note = |ms: u64, told: &[Outgoing]| {
        for event in to(told, 1) {
            let (effect, what) = match event {
                WorldEvent::EffectAdded { effect, prefab, .. } => {
                    names.insert(*effect, prefab.clone());
                    (effect, '+')
                }
                WorldEvent::EffectRefreshed { effect, .. } => (effect, '~'),
                WorldEvent::EffectRemoved { effect, .. } => (effect, '-'),
                WorldEvent::PlayerHurt { attacker, .. } => {
                    hits.entry(*attacker).or_default().push(ms);
                    continue;
                }
                _ => continue,
            };
            let name = names[effect].clone();
            seen.entry(name).or_default().push((ms, what));
        }
    };
    note(0, &told);
    for ms in (40..3_000).step_by(40) {
        let told = rig.tick(ms);
        note(ms, &told);
    }
    // One spin at a time, gone in the first tick at 0.6 s, its life and 0.1 s, the next at the
    // fire in that tick, after its removal.
    let copies = (0..5).flat_map(|k| [(600 * k, '+'), (600 * k + 600, '-')]);
    assert_eq!(seen[&spin.path], copies.take(9).collect::<Vec<_>>());
    // One pillar, refreshed at each fire, its hits at its add and in the first tick at or past each
    // 0.5 s on.
    let refreshed = (40..3_000).step_by(40).map(|ms| (ms, '~'));
    let pillars: Vec<_> = [(0, '+')].into_iter().chain(refreshed).collect();
    assert_eq!(seen[&pillar], pillars);
    let ticks = (0..6).map(|k: u64| (500 * k).div_ceil(40) * 40);
    assert_eq!(hits[&mobs[1]], ticks.collect::<Vec<_>>());
    // The made-up pillars: the first goes in the first tick past its 0x142 though refreshed, and
    // comes anew at the next fire; the second's third fire adds a copy; the third is held twice.
    let times = |path: &str, what: char| -> Vec<u64> {
        let told = seen[path].iter().filter(|e| e.1 == what);
        told.map(|e| e.0).collect()
    };
    assert_eq!(times(&ends.path, '-'), [1_040, 2_080]);
    assert_eq!(times(&ends.path, '+'), [0, 1_040, 2_080]);
    let thirds: Vec<u64> = (0..3_000).step_by(120).collect();
    assert_eq!(times(&most.path, '+'), thirds);
    assert_eq!(times(&own.path, '+'), [0, 0]);
}

/// A Hydrakken's rampage pulls Alice and Bob, not Carol, with auras ending at their 0x142, then
/// stomps round its posed feet; rampages 16.6 s apart at least.
#[test]
fn hydrakken_pulls_then_stomps() {
    let Some(real) = installed() else { return };
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    let players: Vec<EntityId> = (1..=3).map(|n| rig.join_seeded(n, most(1e6))).collect();
    let content = Arc::clone(&rig.instance().sim.content);
    let mut seed = titan_seed(&content, 4);
    seed.health = Some(seed.max_health * 0.15);
    hits_for(&mut seed, 10.0);
    draw_only(&mut seed, Some(35));
    let spawned = rig.registry.spawn_mobs(SessionId(1), seed, 1, rig.t0);
    let hydra = spawned.unwrap().mobs[0].clone();
    let (feet, yaw) = (hydra.position, hydra.yaw);
    let off = |ahead: f32, aside: f32| {
        let [x, _, z] = cells::turned([aside, 0.0, ahead], yaw);
        [feet[0] + x, feet[2] + z]
    };
    for (n, [x, z]) in [(1, off(3.0, 0.0)), (2, off(40.0, 0.0)), (3, off(0.0, 25.0))] {
        rig.place(n, x, z);
    }
    let rampages = |told: &[Outgoing]| {
        let mut events = to(told, 1).into_iter();
        events.any(
            |e| matches!(e, WorldEvent::MobAttack { mob, slot: 0, .. } if *mob == hydra.entity),
        )
    };
    let at = (40..6_000).step_by(40).find(|&ms| rampages(&rig.tick(ms)));
    let (at, mut seen) = (at.expect("a rampage"), Vec::new());
    run(&mut rig, at + 40..at + 2_200, &mut seen);
    let pulls = [
        npc("hydra_magnet_attract_effect"),
        npc("hydra_magnet_pulldown_effect"),
    ];
    // Its splitter, told on it in f0 for two ticks, and its auras in f1.
    let splitter = npc("hydra_magnet_splitter");
    let (mut pulled, mut adds, mut split) = (BTreeMap::new(), 0, BTreeMap::new());
    let mut auras = BTreeSet::new();
    for (ms, event) in &seen {
        match event {
            WorldEvent::EffectAdded {
                holder,
                effect,
                prefab,
                map,
                ..
            } if *holder == hydra.entity && *prefab == splitter => {
                assert!(*ms == at + 40 && *map == EffectMap::F0);
                split.insert(*effect, *ms);
            }
            WorldEvent::EffectAdded {
                holder,
                effect,
                map,
                ..
            } if *holder == hydra.entity => {
                assert!(*ms == at + 40 && *map == EffectMap::F1);
                auras.insert(*effect);
            }
            WorldEvent::EffectAdded {
                holder,
                effect,
                prefab,
                caster,
                ..
            } if pulls.contains(prefab) => {
                assert!(*ms == at + 40 && *caster == hydra.entity && players.contains(holder));
                pulled.insert(*effect, *ms);
                adds += 1;
            }
            WorldEvent::EffectRemoved { effect, .. } if split.contains_key(effect) => {
                assert_eq!(ms - split.remove(effect).unwrap(), 80);
            }
            WorldEvent::EffectRemoved { effect, .. } => {
                let lasted = ms - pulled.remove(effect).unwrap();
                assert!((2_000..=2_040).contains(&lasted), "{lasted}");
            }
            WorldEvent::PlayerHurt { .. } => panic!("pushed while pulled at {ms}"),
            _ => {}
        }
    }
    assert!(adds == 6 && pulled.is_empty() && split.is_empty() && auras.len() == 2);
    // Held at its origin, Alice and Bob; the stomps by the bones its keys name, as it plays.
    for n in [1, 2] {
        rig.place(n, feet[0], feet[2]);
    }
    seen.clear();
    run(&mut rig, at + 2_200..at + 6_000, &mut seen);
    let stomp = npc("hydra_stomp_damage");
    let blast = content
        .prefabs
        .get(&stomp)
        .and_then(|p| p.explosion.as_deref());
    let hit = &blast.unwrap().hit.hit;
    let damage = hit.flat as f64 + f64::from(hit.factor) * 10.0;
    let rampage = content
        .keys
        .get("npc/shadowtitan/hydra", "rampage")
        .unwrap();
    let on = |bone: &str, ms: u64, spot: [f32; 3]| {
        let pose = rampage.pose(bone, (ms - at) as f32 / 1000.0).unwrap();
        let offset = cells::turned(pose.position.map(|axis| axis * 2.0), yaw);
        (0..3).all(|k| (spot[k] - feet[k] - offset[k]).abs() < 1e-2)
    };
    let (mut feet_hit, mut hurt) = ([0, 0], BTreeMap::new());
    for (ms, event) in &seen {
        match event {
            WorldEvent::AbilityEntitySpawned(view) if view.prefab == stomp => {
                let left = on("VFX_foot_L", *ms, view.position);
                let right = on("VFX_foot_R", *ms, view.position);
                assert!(left != right, "{view:?}");
                feet_hit[usize::from(right)] += 1;
            }
            WorldEvent::PlayerHurt {
                victim,
                attacker,
                amount,
                ..
            } => {
                let cut = (-1e-3..1.0).contains(&(damage - amount));
                assert!(*attacker == hydra.entity && cut, "{amount} of {damage}");
                *hurt.entry(*victim).or_insert(0) += 1;
            }
            _ => {}
        }
    }
    assert_eq!(feet_hit, [3, 2]);
    assert_eq!(hurt, BTreeMap::from([(players[0], 5), (players[1], 5)]));
    // The auras go at their 0x142, 3 s after their add.
    let ended = seen.iter().filter_map(|(ms, event)| match event {
        WorldEvent::EffectRemoved { effect, .. } if auras.contains(effect) => Some(*ms),
        _ => None,
    });
    assert_eq!(ended.collect::<Vec<_>>(), [at + 3_080; 2]);
    // For 100 s past the first's pulls, each rampage brings its six and its two auras alone.
    let end = at + 100_200;
    seen.clear();
    run(&mut rig, at + 6_000..end, &mut seen);
    let (mut begins, mut fired, mut auras) = (vec![at], BTreeMap::new(), BTreeMap::new());
    for (ms, event) in &seen {
        match event {
            WorldEvent::MobAttack { mob, slot: 0, .. } if *mob == hydra.entity => begins.push(*ms),
            WorldEvent::EffectAdded { holder, prefab, .. }
                if *holder == hydra.entity && *prefab == splitter => {}
            WorldEvent::EffectAdded { holder, .. } if *holder == hydra.entity => {
                *auras.entry(*ms).or_insert(0) += 1;
            }
            WorldEvent::EffectAdded { prefab, .. } if pulls.contains(prefab) => {
                *fired.entry(*ms).or_insert(0) += 1;
            }
            WorldEvent::EffectRefreshed { component, .. } if *component == PULL_COMPONENT => {
                *fired.entry(*ms).or_insert(0) += 1;
            }
            _ => {}
        }
    }
    let expected: BTreeMap<u64, i32> = (begins[1..].iter())
        .filter(|&&begin| begin + 40 < end)
        .map(|begin| (begin + 40, 6))
        .collect();
    assert!(
        begins.windows(2).all(|w| w[1] - w[0] >= 16_600),
        "{begins:?}"
    );
    assert!(
        begins.len() > 5 && fired == expected,
        "{begins:?} {fired:?}"
    );
    let two = expected
        .keys()
        .map(|ms| (*ms, 2))
        .collect::<BTreeMap<u64, i32>>();
    assert_eq!(auras, two);
}
