//! A Titan's parts and waves, its pinmen, pinfae and minions, and its keys.

use super::*;

/// A Pinata God's parts come off below their shares with their rig pieces and
/// shapes, a later player sees them gone, and its killing hit comes before its last two.
#[test]
fn titan_parts_come_off() {
    use libretrv_content::tables::*;
    use libretrv_world::{abilities::AbilityInput, ability_entities::ShotHit};
    let Some(install) = installed() else { return };
    let content = libretrv_world::WorldContent::from_install(&install, "en").unwrap();
    // Straight bullets of 10 blocks a second, each of a share of its most health and a life.
    let shots = [(0.045, 1.0), (0.455, 1.0), (0.04, 0.225), (1.0, 1.0)];
    let path = |(share, life): (f32, f32)| format!("abilities/test/bullet_{share}_{life}");
    let bullet = |shot: (f32, f32)| {
        let mut projectile = Projectile::default();
        projectile.hit.hit.health_share = shot.0;
        projectile.hit.hit.damage_type = 0;
        let (projectile, gravity) = (Some(Box::new(projectile)), Some(0.0));
        let (path, components) = (path(shot), vec![0x2E, 0xAE]);
        let bullet = Prefab {
            path,
            components,
            gravity,
            projectile,
            ..Default::default()
        };
        let kind = UseKind::Shooter(Shooter {
            speed: 10.0,
            life: shot.1,
            bullets: vec![bullet.path.clone()],
            ..Shooter::default()
        });
        let (path, components) = (format!("{}_shooter", bullet.path), vec![0xBA]);
        (
            bullet,
            AbilityUse {
                path,
                components,
                kind,
                ..AbilityUse::default()
            },
        )
    };
    let (bullets, uses): (Vec<_>, Vec<_>) = shots.into_iter().map(bullet).unzip();
    // Its waves left out, so that no minion meets the bullets.
    let waveless = content
        .prefabs
        .iter()
        .cloned()
        .map(|prefab| match prefab.path.as_str() {
            "npc/shadowtitan/pinatagod" => Prefab {
                at_spawn: None,
                ..prefab
            },
            _ => prefab,
        });
    let prefabs = Prefabs::from_prefabs(waveless.chain(bullets));
    let uses = AbilityUses::from_uses(uses).with_readiness(&prefabs);
    let content = Arc::new(content.with_prefabs(prefabs).with_abilities(uses));
    let mut t = stage(&content);
    let mut alice = PlayerSeed::new(t.account("Alice"));
    alice.base_stats[27] = 1.0;
    (t.registry.join_hub(&mut t.store, SessionId(1), alice)).unwrap();
    let mut seed = titan_seed(&content, 3, Difficulty::Normal);
    let mut plan = (**seed.plan.as_ref().unwrap()).clone();
    plan.sequences
        .iter_mut()
        .for_each(|sequence| sequence.weight = 0);
    (seed.plan, seed.tags) = (Some(Arc::new(plan)), vec!["norotate".into()]);
    let mut now = Instant::now();
    let god = spawn_one(&mut t, seed, now);
    // Its frame: x to its left, y up, z ahead. Alice stands within its reach, so it holds.
    let ([fx, fy, fz], (sin, cos)) = (god.position, god.yaw.sin_cos());
    let way = |[x, y, z]: [f32; 3]| [x * cos + z * sin, y, z * cos - x * sin];
    let place = |at| {
        let [x, y, z] = way(at);
        Position::new(fx + x, fy + y, fz + z)
    };
    put(&mut t, 1, place([0.0, 2.5, 0.0]).to_array(), [0.0; 3]);
    // Alice shoots `shot` from `from` along `along`: the events of the tick of its hit and the
    // next, or of the last when it hits nothing.
    let mut counter = 0i64;
    let hit = |told: &[WorldEvent]| {
        told.iter()
            .any(|event| matches!(event, WorldEvent::MobHit { mob, .. } if *mob == god.entity))
    };
    let mut shoot = |t: &mut Harness, shot, from, along, now: &mut Instant| {
        counter += 1;
        let (path, item) = (format!("{}_shooter", path(shot)), counter as u64);
        let begin = AbilityInput::Begin {
            item,
            counter,
            path,
            hit: ShotHit::Full,
        };
        let (origin, direction) = (place(from), way(along));
        let origin = [origin.x, origin.y, origin.z];
        let shot = AbilityInput::Shot {
            counter,
            origin,
            direction,
        };
        let mut told = to(&t.registry.ability_input(SessionId(1), begin, *now), 1);
        told.extend(to(&t.registry.ability_input(SessionId(1), shot, *now), 1));
        assert!(!hit(&told), "a hit at the shot");
        for _ in 0..30 {
            *now += TICK;
            told = to(&t.registry.tick(*now), 1);
            if hit(&told) {
                *now += TICK;
                told.extend(to(&t.registry.tick(*now), 1));
                break;
            }
        }
        told
    };
    // The parts each tells: their indices, the pieces left, and whether they come off now.
    let lost = |told: &[WorldEvent]| -> Vec<(Vec<usize>, usize, bool)> {
        let lost = told.iter().filter_map(|event| match event {
            WorldEvent::MobPartsLost {
                mob,
                parts,
                entries: 15,
                pieces,
                now,
                ..
            } if *mob == god.entity => Some((
                parts.iter().map(|(index, _)| *index).collect(),
                *pieces,
                *now,
            )),
            _ => None,
        });
        lost.collect()
    };
    let (ahead, back) = ([0.0, 3.5, 5.1], [0.0, 0.0, -1.0]);
    let told = shoot(&mut t, shots[0], ahead, back, &mut now);
    assert!(
        hit(&told) && lost(&told) == [(vec![0, 1, 2], 23, true)],
        "{told:?}"
    );
    let muzzle = told.iter().find_map(|event| match event {
        WorldEvent::MobPartsLost { parts, .. } => Some(parts.clone()),
        _ => None,
    });
    let piece = |(_, part): (usize, PartEntry)| {
        let piece = part.piece.unwrap();
        (part.attach, piece.key, piece.model)
    };
    let muzzle: Vec<_> = muzzle.unwrap().into_iter().map(piece).collect();
    let want = [
        ("AP_muzzle_L", 13, "muzzle_L"),
        ("AP_muzzle_R", 14, "muzzle_R"),
        ("AP_ring", 15, "muzzle_ring"),
    ];
    let model = |model| format!("C_M_boss_pinatagod_shadow_{model}");
    assert_eq!(muzzle, want.map(|(at, key, m)| (at.into(), key, model(m))));
    let told = shoot(&mut t, shots[1], ahead, back, &mut now);
    assert!(hit(&told) && lost(&told) == [((3..12).collect(), 14, true)]);
    // At its front-right foot from its right.
    let (foot, leftward) = ([-3.25, 0.375, 1.176], [1.0, 0.0, 0.0]);
    let told = shoot(&mut t, shots[2], foot, leftward, &mut now);
    assert!(hit(&told) && lost(&told) == [(vec![12], 13, true)]);
    let told = shoot(&mut t, shots[2], foot, leftward, &mut now);
    assert!(!hit(&told) && lost(&told).is_empty(), "{told:?}");
    // Bob comes now: its birth, then its parts as they are.
    let bob = t.account("Bob");
    t.join(2, bob);
    let shown = to(&t.registry.show_mobs(SessionId(2), now).unwrap(), 2);
    let first = |told: &[WorldEvent], kind| {
        let kind_of = |event: &WorldEvent| match event {
            WorldEvent::MobSpawned(_) => 0,
            WorldEvent::MobHit { died: true, .. } => 1,
            WorldEvent::MobPartsLost { .. } => 2,
            _ => 3,
        };
        told.iter().position(|event| kind_of(event) == kind)
    };
    assert!(first(&shown, 0).is_some() && first(&shown, 0) < first(&shown, 2));
    assert_eq!(lost(&shown), [((0..13).collect(), 13, false)]);
    let told = shoot(&mut t, shots[3], ahead, back, &mut now);
    assert!(
        first(&told, 1).is_some() && first(&told, 1) < first(&told, 2),
        "{told:?}"
    );
    assert_eq!(lost(&told), [(vec![13, 14], 11, true)]);
    // A second, born at 47 of a most of 100, sheds the 12 parts above that at its first tick; its
    // front-right foot's share is that, so it stays.
    let mut seed = titan_seed(&content, 3, Difficulty::Normal);
    (seed.max_health, seed.health) = (100.0, Some(47.0));
    let other = (t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap()).mobs[0].entity;
    now += TICK;
    let told = to(&t.registry.tick(now), 1);
    let shed = told.into_iter().find_map(|event| match event {
        WorldEvent::MobPartsLost { mob, parts, .. } if mob == other => {
            Some(Vec::from_iter(parts.into_iter().map(|(index, _)| index)))
        }
        _ => None,
    });
    assert_eq!(shed, Some((0..12).collect()));
}

/// A Pinata God's waves burst from its posed panels as hits take it past
/// their shares, 4 Pinmen of its level each, but none for a dead one or the killing hit.
#[test]
fn titan_waves_burst_from_holes() {
    use libretrv_content::tables::{DamageInfo, Readiness};
    use libretrv_world::mobs::{MobRole, angle_between};
    use std::f32::consts::{PI, TAU};
    let Some(install) = installed() else { return };
    let content =
        crate::common::uncrowded(&install, "npc/shadowtitan/pinatagod_minion_pinman_basic");
    let mut t = stage(&content);
    players(&mut t, None, ["Alice"], Some(1e9));
    let (creature, tick) = ("npc/shadowtitan/pinatagod", TICK.as_secs_f32());
    // Alice `n` behind the Pinata God `god`.
    let behind = |t: &mut Harness, god: &MobView, n: f32| {
        let ([x, y, z], (sin, cos)) = (god.position, god.yaw.sin_cos());
        put(t, 1, [x - n * sin, y, z - n * cos], [0.0; 3]);
    };
    // A Pinata God at `share` drawing nothing, Alice 3 behind it.
    let titan = |t: &mut Harness, share: f64, now| {
        let mut seed = titan_seed(&content, 3, Difficulty::Normal);
        seed.health = Some(seed.max_health * share);
        draw_only(&mut seed, None);
        seed.tags = vec!["norotate".into()];
        let god = spawn_one(t, seed, now);
        behind(t, &god, 3.0);
        god
    };
    // Alice's hit of `share` of its most, a kill at 1, and what it tells her.
    let strike = |t: &mut Harness, share: f32, now| {
        let mut blow = DamageInfo::DEFAULT;
        (blow.health_share, blow.damage_type) = (share, 0);
        blow.flat = if share == 1.0 { 1_000_000_000 } else { 0 };
        let hits = (t.registry).strike(SessionId(1), Strike::Ability, Some(&blow), now, &|_| true);
        let hits = hits.unwrap();
        assert!(hits.hits >= 1);
        to(&hits.events, 1)
    };
    // A hit and its events, then the next tick's births by kind and its events.
    let hit = |t: &mut Harness, share: f32, now: &mut Instant| {
        let struck = strike(t, share, *now);
        *now += TICK;
        let told = to(&t.registry.tick(*now), 1);
        let born = told.iter().filter_map(|event| match event {
            WorldEvent::MobSpawned(view) => Some((**view).clone()),
            _ => None,
        });
        let mut born: Vec<MobView> = born.collect();
        born.sort_by(|a, b| a.kind.cmp(&b.kind));
        (born, struck, told)
    };
    let kinds = |born: &[MobView]| Vec::from_iter(born.iter().map(|view| view.kind.clone()));
    let mut now = Instant::now();
    let god = titan(&mut t, 1.0, now);
    let (wave, struck, told) = hit(&mut t, 0.07, &mut now);
    // The next tick brings its wave's births, then its panel off.
    let panel_off = |event: &WorldEvent| {
        matches!(event, WorldEvent::MobPartsLost { mob, parts, .. }
            if *mob == god.entity && parts.iter().any(|(index, _)| *index == 3))
    };
    let birth = |event: &WorldEvent| matches!(event, WorldEvent::MobSpawned(_));
    assert!(!struck.iter().any(panel_off) && !struck.iter().any(birth));
    let off = told.iter().position(panel_off);
    assert!(
        off.is_some_and(|off| told.iter().rposition(birth) < Some(off)),
        "{told:?}"
    );
    assert_eq!(kinds(&wave), ["primordial_pinman"; 4]);
    // Where its idle loop holds the panel, at each 1/60 s.
    let idle = content.keys.get(creature, "idle").unwrap();
    let scale = content.prefabs.get(creature).and_then(|p| p.scale).unwrap();
    let ([fx, fy, fz], (sin, cos)) = (god.position, god.yaw.sin_cos());
    let frames = (idle.clips.iter().map(|clip| clip.duration).sum::<f32>() * 60.0) as usize;
    let poses = (0..frames).filter_map(|n| idle.pose("AP_panel_R_01", n as f32 / 60.0));
    let panel: Vec<[f32; 3]> = (poses.map(|pose| {
        let [x, y, z] = pose.position.map(|axis| axis * scale);
        [fx + x * cos + z * sin, fy + y, fz + z * cos - x * sin]
    }))
    .collect();
    let minion = "npc/shadowtitan/pinatagod_minion_pinman_basic";
    let kind = (content.data).by_prefab(minion).unwrap();
    let level = u8::try_from(god.level.unwrap()).unwrap();
    let whole = (content.mob_seed(kind, level, MobRole::Normal)).max_health;
    let gap = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt();
    for view in &wave {
        let turns = [0.0, PI / 2.0, -PI];
        let turned = turns
            .iter()
            .any(|&turn| angle_between(view.yaw, turn) < 1e-4);
        let posed = |at: &[f32; 3]| gap(view.position, *at) < 0.02 && turned;
        let healed =
            |e: &WorldEvent| matches!(e, WorldEvent::MobHealth { mob, .. } if *mob == view.entity);
        let owned = view.owner == Some(god.entity) && view.max_health == whole;
        let tagged = view.tags.iter().any(|tag| tag == "nokillcredit");
        let posed = panel.iter().any(posed) && !told.iter().any(healed);
        assert!(owned && tagged && posed, "{view:?}");
    }
    let mut seen: Vec<(f32, WorldEvent)> = told.into_iter().map(|event| (0.0, event)).collect();
    let (born, _, told) = hit(&mut t, 0.01, &mut now);
    assert!(born.is_empty());
    seen.extend(told.into_iter().map(|event| (tick, event)));
    let (born, _, told) = hit(&mut t, 0.07, &mut now);
    let both = [["autumn_pinman"; 4], ["winter_pinman"; 4]].concat();
    assert_eq!(kinds(&born), both);
    seen.extend(told.into_iter().map(|event| (2.0 * tick, event)));
    // The fight on, every event at seconds from wave 1, to 0.5 s past a pinman's first swipe, at
    // which Alice steps 3 blocks further off so that it walks.
    let (start, ids) = (
        now - 2 * TICK,
        Vec::from_iter(wave.iter().map(|v| v.entity)),
    );
    let swiped = |seen: &[(f32, WorldEvent)]| {
        seen.iter().find_map(|(at, event)| match event {
            WorldEvent::MobAttack { mob, slot: 0, .. } if ids.contains(mob) => Some((*at, *mob)),
            _ => None,
        })
    };
    while swiped(&seen).is_none_or(|(at, _)| seen.last().unwrap().0 < at + 0.5) {
        assert!(now - start < Duration::from_secs(10), "no swipe");
        if swiped(&seen).is_some_and(|(at, _)| at == seen.last().unwrap().0) {
            behind(&mut t, &god, 6.0);
        }
        now += TICK;
        let (at, told) = ((now - start).as_secs_f32(), to(&t.registry.tick(now), 1));
        seen.extend(told.into_iter().map(|event| (at, event)));
    }
    // Each one's first velocity told, a tick after its throw: 25 degrees to 65 degrees to the Titan's left, of
    // the bone's turn within 0.2, and ksqrt(3) long at its birth, k in [5, 8].
    let gravity = content.prefabs.get(minion).and_then(|p| p.gravity).unwrap();
    for id in &ids {
        let thrown = seen.iter().find_map(|(_, event)| match event {
            WorldEvent::MobVelocity { mob, velocity } if mob == id => Some(*velocity),
            _ => None,
        });
        let [vx, vy, vz] = thrown.unwrap();
        let left = (vx.atan2(vz) - god.yaw + PI).rem_euclid(TAU) - PI;
        let k = vx.hypot(vz).hypot(vy - gravity * tick) / 3f32.sqrt();
        let (low, high) = (25f32.to_radians() - 0.2, 65f32.to_radians() + 0.2);
        assert!((low..=high).contains(&left) && (5.0..=8.0).contains(&k));
    }
    // The swipe's slow on its sheet, told at its use and off at 0.433 s; its pace then and after.
    let (at, pinman) = swiped(&seen).unwrap();
    let speed = (wave.iter().find(|view| view.entity == pinman)).map_or(0.0, |v| v.speed) * 0.1;
    let sheet = |e: &WorldEvent, on: bool| {
        matches!(e, WorldEvent::MobSheetChanged { mob, change } if *mob == pinman
            && change.added.iter().any(|(_, m)| m.modifier.stat == 8 && m.modifier.amount == 0.5)
                == on)
    };
    let told = |on: bool| -> Vec<f32> {
        let told = seen.iter().filter(|(_, event)| sheet(event, on));
        told.map(|(s, _)| *s).collect()
    };
    let late = |s: f32, due: f32| (-1e-3..=tick + 1e-3).contains(&(s - due));
    assert!(told(true) == [at] && matches!(told(false)[..], [off] if late(off, at + 0.433)));
    let paces = |from: f32, to: f32| -> Vec<f32> {
        let moved = seen.iter().filter_map(|(s, event)| match event {
            WorldEvent::MobMoved { mob, velocity, .. } if *mob == pinman => Some((*s, *velocity)),
            _ => None,
        });
        let moved = moved.filter(|(s, _)| (from..to).contains(s));
        moved.map(|(_, [x, _, z])| x.hypot(z)).collect()
    };
    let (slowed, after) = (paces(at, at + 0.433), paces(at + 0.433, f32::MAX));
    let half = slowed.iter().all(|pace| (pace - 0.5 * speed).abs() < 1e-2);
    let whole = matches!(after[..], [pace, ..] if (pace - speed).abs() < 1e-2);
    assert!(!slowed.is_empty() && half && whole, "{slowed:?} {after:?}");
    // A hit and a kill in one tick bring none; nor does a birth below shares, nor its kill.
    t.registry.despawn_mobs(SessionId(1), now).unwrap();
    titan(&mut t, 1.0, now);
    strike(&mut t, 0.07, now);
    assert!(hit(&mut t, 1.0, &mut now).0.is_empty());
    t.registry.despawn_mobs(SessionId(1), now).unwrap();
    titan(&mut t, 0.35, now);
    assert!(hit(&mut t, 0.005, &mut now).0.is_empty());
    let wave = "autumn_pinman autumn_pinman primordial_pinman spring_pinman".split(' ');
    assert_eq!(kinds(&hit(&mut t, 0.02, &mut now).0), Vec::from_iter(wave));
    assert!(hit(&mut t, 1.0, &mut now).0.is_empty());
    // A player's chain of an f3 trigger runs too.
    let tier1 = "abilities/subclass/adventurer/adventurer_effect_tier1";
    assert!(Readiness::of_chain(tier1, &content.prefabs).chain_ready());
}

/// A Pinman slams at its `movespeed_30`, holds at its reach of 2, closes on a
/// walker to sqrt(0.7) * 2, and walks back from its leash of 30 to take Alice anew.
#[test]
fn pinman_holds_reach_and_leash() {
    use libretrv_content::tables::DamageInfo;
    use libretrv_world::mobs::{angle_between, yaw_to};
    let Some(install) = installed() else { return };
    let content =
        crate::common::uncrowded(&install, "npc/shadowtitan/pinatagod_minion_pinman_basic");
    let mut t = stage(&content);
    players(&mut t, None, ["Alice"], Some(1e9));
    let mut seed = titan_seed(&content, 3, Difficulty::Normal);
    draw_only(&mut seed, None);
    seed.tags = vec!["norotate".into()];
    let (start, tick) = (Instant::now(), TICK.as_secs_f32());
    let god = spawn_one(&mut t, seed, start);
    let ([x, ground, z], (sin, cos)) = (god.position, god.yaw.sin_cos());
    // Alice `n` behind it, walking further off at `pace`.
    let walk = |t: &mut Harness, n: f32, pace: f32| {
        let at = [x - n * sin, ground, z - n * cos];
        put(t, 1, at, [-pace * sin, 0.0, -pace * cos]);
        at
    };
    walk(&mut t, 3.0, 0.0);
    let mut blow = DamageInfo::DEFAULT;
    (blow.health_share, blow.damage_type) = (0.07, 0);
    let struck = (t.registry).strike(SessionId(1), Strike::Ability, Some(&blow), start, &|_| true);
    assert!(struck.unwrap().hits >= 1);
    // So far off, the slam's gate finds her first, on its way: one begun
    // standing holds its turn from its `rotate_off` at 0 s and stands (103-463 capture:
    // the slams began 1.0 to 8.4 blocks from the player).
    let mut her = walk(&mut t, 9.0, 0.0);
    // Each tick: the seconds since, Alice, where the pinman is as a client reckons it on the ground
    // (where it was told last, along its velocity since), and its move told; its aggros and slams.
    let (mut now, mut pinman, mut seen) = (start, None, Vec::new());
    let (mut taken, mut slams, mut gave_up) = (Vec::new(), Vec::new(), None);
    let (mut moved, mut speed) = (([0.0; 3], [0.0; 3], start), 0.0);
    let reckon = |(at, v, from): ([f32; 3], [f32; 3], Instant), now: Instant| -> [f32; 3] {
        std::array::from_fn(|k| at[k] + v[k] * (now - from).as_secs_f32())
    };
    while gave_up.is_none() || taken.len() < 2 {
        assert!(now - start < Duration::from_secs(50), "no second aggro");
        now += TICK;
        let (s, mut told) = ((now - start).as_secs_f32() - tick, None);
        for event in to(&t.registry.tick(now), 1) {
            match event {
                WorldEvent::MobSpawned(view)
                    if pinman.is_none() && view.owner == Some(god.entity) =>
                {
                    (pinman, speed) = (Some(view.entity), view.speed * 0.1);
                    moved = (view.position, view.velocity, now);
                }
                WorldEvent::MobMoved {
                    mob,
                    position,
                    velocity,
                    ..
                } if Some(mob) == pinman => {
                    (moved, told) = ((position, velocity, now), Some((position, velocity)));
                }
                WorldEvent::MobVelocity { mob, velocity } if Some(mob) == pinman => {
                    moved = (reckon(moved, now), velocity, now);
                }
                WorldEvent::MobAttack { mob, slot: 1, .. } if Some(mob) == pinman => slams.push(s),
                WorldEvent::MobState { mob, state } if Some(mob) == pinman => match state {
                    MobState::GiveUp => gave_up = gave_up.or(Some(s)),
                    MobState::Chase { .. } => taken.push(seen.len()),
                    _ => {}
                },
                _ => {}
            }
        }
        seen.push((s, her, reckon(moved, now), told));
        if s >= 6.0 {
            let n = 9.0 + 3.0 * (gave_up.unwrap_or(s) - 6.0);
            her = walk(&mut t, n, if gave_up.is_none() { 3.0 } else { 0.0 });
        }
    }
    let (gave_up, pace) = (gave_up.unwrap(), |v: [f32; 3]| v[0].hypot(v[2]));
    let moves = |from: f32, to: f32| {
        let told = seen.iter().filter(move |(s, ..)| (from..to).contains(s));
        told.filter_map(|&(s, her, _, told)| told.map(|(at, v)| (s, her, at, v)))
    };
    // Alice standing, it stands within 2 of her; her walking off, every stop is within 1.673.
    let (_, her, at, _) = seen.iter().find(|(s, ..)| *s >= 6.0).unwrap();
    let held = moves(4.5, 6.0).all(|(.., v)| pace(v) == 0.0);
    assert!(held && (1.7..=2.0).contains(&distance(*at, *her)));
    let stops = moves(7.0, gave_up).filter(|(.., v)| pace(*v) == 0.0);
    let stops: Vec<f32> = stops.map(|(_, her, at, _)| distance(at, her)).collect();
    let closes = stops.iter().all(|&away| away <= 1.674);
    assert!(stops.len() >= 3 && closes, "{stops:?}");
    // Its slams walk at 30 % from their `movespeed_30` to their `movespeed_100`.
    let slams = slams.iter().filter(|&&s| s < gave_up);
    let slowed = slams.flat_map(|s| moves(s + 0.5 * tick, (s + 1.567 - 0.5 * tick).min(gave_up)));
    let slowed: Vec<f32> = slowed.map(|(.., v)| pace(v)).filter(|&v| v > 0.0).collect();
    let thirty = slowed.iter().all(|v| (v - 0.3 * speed).abs() < 1e-2);
    assert!(!slowed.is_empty() && thirty, "{slowed:?}");
    // Past 30 from where it took her, it walks straight back there, at its walk once a slam is
    // over, and stands there on the ground; then it takes her anew.
    let (home, walk) = (seen[taken[0]].2, content.data.tuning().ai.walk_slow * speed);
    let left = seen.iter().find(|(s, ..)| *s == gave_up).unwrap().2;
    let back = moves(gave_up, f32::MAX).find(|(.., v)| pace(*v) == 0.0);
    let (back, _, stop, _) = back.unwrap();
    let way: Vec<_> = moves(gave_up, back).map(|(_, _, at, v)| (at, v)).collect();
    let off = |&(at, v): &([f32; 3], [f32; 3])| angle_between(v[0].atan2(v[2]), yaw_to(at, home));
    let walks = (pace(way.last().unwrap().1) - walk).abs() < 1e-2;
    let homeward = way.iter().all(|m| off(m) < 1e-2) && walks;
    assert!(
        (30.0..30.3).contains(&distance(left, home)) && homeward,
        "{way:?}"
    );
    let ground_there = distance(stop, home) < 1e-3 && (stop[1] - ground).abs() < 1e-3;
    assert!(ground_there && seen[taken[1]].0 > back, "{stop:?} {home:?}");
}

/// Pinmen draw again 1.3 s after their last use ends, never sooner (103-463
/// capture: slam to slam 3.04 s, swipe to slam 1.66 s).
#[test]
fn pinmen_period_follows_last_use() {
    use libretrv_content::tables::DamageInfo;
    use std::collections::BTreeMap;
    let Some(install) = installed() else { return };
    let pinman = "npc/shadowtitan/pinatagod_minion_pinman_basic";
    let content = crate::common::uncrowded(&install, pinman);
    let kind = &content.mob_kinds[&content.data.by_prefab(pinman).unwrap()];
    let plan = kind.zone_plan.as_ref().unwrap();
    let moves = plan.sequences.iter().flat_map(|sequence| &sequence.moves);
    let lasts: BTreeMap<u8, f32> = moves.map(|mv| (mv.slot, mv.lasts.as_secs_f32())).collect();
    let (period, tick) = (plan.action, TICK.as_secs_f32());
    assert!(
        (period - 1.3).abs() < 1e-6 && (lasts[&1] - 1.6).abs() < 1e-3,
        "{lasts:?}"
    );
    let mut t = stage(&content);
    players(&mut t, None, ["Alice"], Some(1e9));
    let mut seed = titan_seed(&content, 3, Difficulty::Normal);
    draw_only(&mut seed, None);
    seed.tags = vec!["norotate".into()];
    let start = Instant::now();
    let god = spawn_one(&mut t, seed, start);
    let ([x, y, z], (sin, cos)) = (god.position, god.yaw.sin_cos());
    put(&mut t, 1, [x - 3.0 * sin, y, z - 3.0 * cos], [0.0; 3]);
    let mut blow = DamageInfo::DEFAULT;
    (blow.health_share, blow.damage_type) = (0.07, 0);
    let struck = (t.registry).strike(SessionId(1), Strike::Ability, Some(&blow), start, &|_| true);
    assert!(struck.unwrap().hits >= 1);
    // Each pinman's uses: seconds and slot.
    let (mut now, mut uses) = (start, BTreeMap::<EntityId, Vec<(f32, u8)>>::new());
    let mut pinmen = Vec::new();
    while now - start < Duration::from_secs(12) {
        now += TICK;
        let at = (now - start).as_secs_f32();
        for event in to(&t.registry.tick(now), 1) {
            match event {
                WorldEvent::MobSpawned(view) if view.owner == Some(god.entity) => {
                    pinmen.push(view.entity);
                }
                WorldEvent::MobAttack { mob, slot, .. } if pinmen.contains(&mob) => {
                    uses.entry(mob).or_default().push((at, slot));
                }
                _ => {}
            }
        }
    }
    // From each use's end to the next use: its period, or a retry or more later.
    let gaps = uses.values().flat_map(|used| used.windows(2));
    let gaps: Vec<(u8, f32)> = gaps
        .map(|w| (w[0].1, w[1].0 - w[0].0 - lasts[&w[0].1]))
        .collect();
    let late = |&(_, gap): &(u8, f32)| gap >= period - 1e-3;
    let on_time = |&(slot, gap): &(u8, f32)| slot == 1 && gap <= period + tick + 1e-3;
    assert!(gaps.len() >= 4 && gaps.iter().all(late), "{gaps:?}");
    assert!(gaps.iter().any(on_time), "{gaps:?}");
}

/// A Titan led past its leash wanders until a player comes within its f6.
#[test]
fn leashed_titan_wanders_until_f6() {
    use libretrv_world::mobs::{BossPlan, MobKind, Wander};
    use std::sync::Arc;
    let mut t = Harness::new();
    let account = t.account("Alice");
    let alice = crate::common::joined_entity(&t.join(1, account), 1);
    let (sight, pace) = (4.0, 0.3);
    let plan = BossPlan {
        sequences: Vec::new(),
        action: 2.0,
        search: sight + 10.0,
        retarget: Duration::from_secs(5),
        near: 0.0,
        back: 0.4,
        hold: 1.0,
        stays: true,
        throws: None,
        shoots: None,
        returns: false,
        from_end: false,
        roster: false,
        phases: None,
        wander: Some(Wander { sight, pace }),
    };
    let seed = fae();
    let kind = MobKind {
        attack: seed.attack.clone(),
        bounds: seed.bounds,
        gravity: seed.gravity,
        reach: seed.reach,
        moves: Vec::new(),
        plan: Some(Arc::new(plan)),
        zone_plan: None,
        prefab: Arc::default(),
        body: None,
        hit: None,
        walks: true,
        stance: libretrv_world::mobs::Stance::Walks,
    };
    let mut seed = seed.with_kind(&kind);
    seed.boss = true;
    let start = Instant::now();
    let titan = (t.registry.spawn_mobs(SessionId(1), seed, 1, start).unwrap()).mobs[0].clone();
    // Alice `away` along +x from a spot, standing; its chase speed is MovementSpeed * 0.1.
    let (speed, still) = (titan.speed * 0.1, Rotation::default());
    let put = |t: &mut Harness, [x, y, z]: [f32; 3], away: f32| {
        let at = Position::new(x + away, y, z);
        (t.registry.move_player(SessionId(1), at, still, [0.0; 3])).unwrap();
    };
    // Each tick: where it is as a client reckons it, its states, its paces and its slows told.
    let (mut now, mut moved) = (start, (titan.position, [0.0; 3], start));
    let reckon = |(at, v, from): ([f32; 3], [f32; 3], Instant), now: Instant| -> [f32; 3] {
        std::array::from_fn(|k| at[k] + v[k] * (now - from).as_secs_f32())
    };
    let mut step = |t: &mut Harness, now: &mut Instant| {
        *now += TICK;
        let (mut states, mut paces, mut slows) = (Vec::new(), Vec::new(), Vec::new());
        for event in to(&t.registry.tick(*now), 1) {
            match event {
                WorldEvent::MobMoved {
                    mob,
                    position,
                    velocity,
                    ..
                }
                | WorldEvent::MobPosition {
                    mob,
                    position,
                    velocity,
                    ..
                } if mob == titan.entity => {
                    moved = (position, velocity, *now);
                    paces.push(velocity[0].hypot(velocity[2]));
                }
                WorldEvent::MobVelocity { mob, velocity } if mob == titan.entity => {
                    moved = (reckon(moved, *now), velocity, *now);
                    paces.push(velocity[0].hypot(velocity[2]));
                }
                WorldEvent::MobState { mob, state } if mob == titan.entity => states.push(state),
                WorldEvent::MobPace { mob, slow, .. } if mob == titan.entity => slows.push(slow),
                _ => {}
            }
        }
        (reckon(moved, *now), states, paces, slows)
    };
    let (mut took, mut left, mut away) = (None, None, 3.0);
    while left.is_none() {
        assert!(now - start < Duration::from_secs(20), "no leash");
        put(&mut t, titan.position, away);
        away += 0.4;
        let (at, states, _, slows) = step(&mut t, &mut now);
        if states.contains(&MobState::Chase { target: alice }) {
            took = took.or(Some(at));
        }
        if states.contains(&MobState::Idle) {
            assert_eq!(slows, [Some(pace)]);
            left = Some(at);
        }
    }
    let past = distance(left.unwrap(), took.unwrap());
    assert!((30.0..30.5).contains(&past), "{past}");
    let (mut at, mut walks) = (left.unwrap(), Vec::new());
    let wandered = now;
    while now - wandered < Duration::from_secs(20) {
        put(&mut t, at, 8.0);
        let (here, states, paces, _) = step(&mut t, &mut now);
        assert!(states.is_empty(), "{states:?}");
        (at, walks) = (here, [walks, paces].concat());
    }
    let walked: Vec<f32> = walks.into_iter().filter(|&v| v > 0.0).collect();
    let wanders = walked.iter().all(|v| (v - pace * speed).abs() < 1e-3);
    assert!(!walked.is_empty() && wanders, "{walked:?}");
    put(&mut t, at, 3.0);
    let (_, states, _, _) = step(&mut t, &mut now);
    assert_eq!(states, [MobState::Chase { target: alice }]);
}

/// A Pinata God's wave-11 Pinmen take Alice 20 off, hang back 8 to 12 at their walk,
/// back off from Bob after 10 s, walk their charge-ups by their keys and fire a bullet a use.
#[test]
fn pinfae_hang_back_and_fire() {
    use libretrv_content::tables::DamageInfo;
    use libretrv_world::mobs::{angle_between, yaw_to};
    use std::{collections::BTreeMap, f32::consts::FRAC_PI_2};
    let Some(install) = installed() else { return };
    let mut content = libretrv_world::WorldContent::from_install(&install, "en").unwrap();
    for (fae, unused) in [("shadow", 1), ("winter", 0)] {
        let prefab = format!("npc/shadowtitan/pinatagod_minion_pinfae_{fae}");
        let id = content.data.by_prefab(&prefab).unwrap();
        let kind = content.mob_kinds.get_mut(&id).unwrap();
        let mut plan = (**kind.zone_plan.as_ref().unwrap()).clone();
        plan.sequences[unused].weight = 0;
        if unused == 1 {
            plan.shoots.as_mut().unwrap().back_away = 1.0;
        }
        kind.zone_plan = Some(Arc::new(plan));
        let mut own = (*kind.prefab).clone();
        own.crowds = false;
        kind.prefab = Arc::new(own);
    }
    let content = Arc::new(content);
    let mut t = stage(&content);
    let [alice, bob] = players(&mut t, None, ["Alice", "Bob"], Some(1e9));
    let mut seed = titan_seed(&content, 3, Difficulty::Normal);
    draw_only(&mut seed, None);
    seed.tags = vec!["norotate".into()];
    seed.health = Some(seed.max_health * 0.48);
    let start = Instant::now();
    let god = spawn_one(&mut t, seed, start);
    // `n` off `a` along the yaw `y`, on the ground; Alice and Bob put there.
    let (ground, left) = (god.position[1], god.yaw + FRAC_PI_2);
    let off = |a: [f32; 3], y: f32, n: f32| [a[0] + n * y.sin(), ground, a[2] + n * y.cos()];
    let put_both = |t: &mut Harness, her: [f32; 3], him: [f32; 3]| {
        put(t, 1, her, [0.0; 3]);
        put(t, 2, him, [0.0; 3]);
    };
    let mut her = off(god.position, god.yaw, -3.0);
    let mut him = off(god.position, left, -100.0);
    put_both(&mut t, her, him);
    let mut blow = DamageInfo::DEFAULT;
    (blow.health_share, blow.damage_type) = (0.015, 0);
    let struck = (t.registry).strike(SessionId(1), Strike::Ability, Some(&blow), start, &|_| true);
    assert!(struck.unwrap().hits >= 1);
    // From the wave's birth: the first Winter and Shadow ones as a client reckons them, the Shadow
    // one's moves with where Alice and Bob stood, the aggros, each mob's last use and its bullet.
    let (mut now, mut born, mut told, mut chased) =
        (start, None::<Instant>, Vec::new(), Vec::new());
    let (mut fae, mut moved, mut speed) = ([None; 2], [([0.0; 3], [0.0; 3], start); 2], 0.0);
    let (mut fired, mut uses) = (BTreeMap::new(), 0);
    // The Winter one's uses and moves: when, and at what velocity.
    let (mut charged, mut chilled) = (Vec::new(), Vec::new());
    let reckon = |(at, v, from): ([f32; 3], [f32; 3], Instant), now: Instant| -> [f32; 3] {
        std::array::from_fn(|k| at[k] + v[k] * (now - from).as_secs_f32())
    };
    while born.is_none_or(|born| now - born < Duration::from_secs(18)) {
        assert!(now - start < Duration::from_secs(30), "no wave");
        now += TICK;
        let s = born.map_or(0.0, |born| (now - born).as_secs_f32());
        for event in to(&t.registry.tick(now), 1) {
            let (mob, at, v) = match event {
                WorldEvent::MobSpawned(view) if view.owner == Some(god.entity) => {
                    born = born.or(Some(now));
                    let n = usize::from(view.kind == "shadow_pinman");
                    if fae[n].is_some() || !view.kind.ends_with("_pinman") {
                        continue;
                    }
                    (fae[n], speed) = (Some(view.entity), view.speed * 0.1);
                    (view.entity, Some(view.position), [0.0; 3])
                }
                WorldEvent::MobMoved {
                    mob,
                    position,
                    velocity,
                    ..
                } => {
                    if Some(mob) == fae[1] {
                        told.push((s, position, velocity, her, him));
                    } else if Some(mob) == fae[0] {
                        chilled.push((s, velocity));
                    }
                    (mob, Some(position), velocity)
                }
                WorldEvent::MobVelocity { mob, velocity }
                | WorldEvent::MobPushed { mob, velocity } => (mob, None, velocity),
                WorldEvent::MobState { mob, state } => {
                    if let MobState::Chase { target } = state {
                        chased.push((s, mob, target));
                    }
                    continue;
                }
                // Each use sends one bullet before the next; the last may send it later.
                WorldEvent::MobAttack { mob, .. } => {
                    uses += 1;
                    if Some(mob) == fae[0] {
                        charged.push(s);
                    }
                    assert_ne!(fired.insert(mob, false), Some(false), "{s}");
                    continue;
                }
                WorldEvent::BulletFired { owner, .. } => {
                    assert_eq!(fired.insert(owner, true), Some(false), "{s}");
                    continue;
                }
                _ => continue,
            };
            if let Some(n) = fae.iter().position(|f| *f == Some(mob)) {
                moved[n] = (at.unwrap_or_else(|| reckon(moved[n], now)), v, now);
            }
        }
        // Alice 30 off the Winter one to 2 s, then 20 off it, then from 3 s 30 off the Titan; Bob
        // kept 6 off the Shadow one, away from her, from 8 s to 14 s.
        let [winter, shadow] = [0, 1].map(|n| reckon(moved[n], now));
        if born.is_none() || s >= 14.0 {
            continue;
        } else if s < 3.0 {
            her = off(winter, left, if s < 2.0 { 30.0 } else { 20.0 });
        } else if s < 8.0 {
            her = off(god.position, left, 30.0);
        } else {
            him = off(shadow, yaw_to(her, shadow), 6.0);
        }
        put_both(&mut t, her, him);
    }
    assert!(uses >= 10, "{uses}");
    let ([winter, shadow], walk) = (fae.map(Option::unwrap), 0.4 * speed);
    let taken = |of: EntityId| chased.iter().filter(move |c| c.1 == of);
    let (by, _, whom) = *taken(winter).next().unwrap();
    assert!((2.0..2.2).contains(&by) && whom == alice, "{by}");
    // Its charge-up's pace keys, each told at the think after the tick it fires: from its
    // `movespeed_50` at half its run or walk (or standing), from its `movespeed_0` standing, and
    // from its `movespeed_100` at its whole pace again.
    let charge = content.prefabs.get("abilities/NPC/frostfae_chargeupshot");
    let shooter = charge.and_then(|charge| charge.shooter.as_deref()).unwrap();
    let winter_fae = "npc/shadowtitan/pinatagod_minion_pinfae_winter";
    let keys = content.keys.get(winter_fae, &shooter.state);
    let key = |event| keys.and_then(|keys| keys.first(event)).unwrap() + TICK.as_secs_f32();
    let [half, stand, whole] = ["movespeed_50", "movespeed_0", "movespeed_100"].map(key);
    let paced = |v: &[f32; 3], share: f32| {
        let p = v[0].hypot(v[2]);
        [speed, walk].iter().any(|u| (p - share * u).abs() < 1e-2)
    };
    let (mut halved, mut stood, mut went) = (0, 0, 0);
    for &u in &charged {
        let within = |from: f32, to: f32| {
            chilled
                .iter()
                .filter(move |m| (u + from..u + to).contains(&m.0))
        };
        assert!(
            within(half, stand).all(|(_, v)| *v == [0.0; 3] || paced(v, 0.5)),
            "{u}"
        );
        assert!(
            within(stand, whole).all(|(_, v)| v[0] == 0.0 && v[2] == 0.0),
            "{u}"
        );
        halved += within(half, stand).filter(|(_, v)| paced(v, 0.5)).count();
        stood += within(stand, whole).count();
        went += within(whole, whole + 0.5)
            .filter(|(_, v)| paced(v, 1.0))
            .count();
    }
    assert!(
        halved > 0 && stood > 0 && went > 0,
        "{charged:?} {chilled:?}"
    );
    let moves = |from: f32, to: f32| told.iter().filter(move |m| (from..to).contains(&m.0));
    // At `u` a second, or 0.6 of that in a shot (its 0xBA's mod); off the way from `a` to `b`.
    let pace = |v: [f32; 3], u: f32| {
        let p = v[0].hypot(v[2]);
        (p - u).abs() < 1e-2 || (p - 0.6 * u).abs() < 1e-2
    };
    let off_by = |v: [f32; 3], a, b| angle_between(v[0].atan2(v[2]), yaw_to(a, b));
    // From 3 s it runs at Alice beyond 12, then keeps 8 to 12 off her at its walk.
    let runs: Vec<_> = moves(3.02, 10.0)
        .take_while(|m| distance(m.1, m.3) > 12.0)
        .collect();
    let straight = runs
        .iter()
        .all(|m| pace(m.2, speed) && off_by(m.2, m.1, m.3) < 1e-2);
    assert!(runs.len() >= 2 && straight, "{runs:?}");
    // At the circle's edge it runs again for as long as she stands past 12 (no margin).
    let mut kept = moves(runs.last().unwrap().0 + 0.02, 10.0);
    assert!(kept.all(|m| {
        let away = distance(m.1, m.3);
        let paced = m.2 == [0.0; 3] || pace(m.2, walk) || (away > 12.0 && pace(m.2, speed));
        (8.0..=12.2).contains(&away) && paced
    }));
    // It takes Bob 10 s after its aggro; at its next pick it backs away from him (on the half turn
    // away from him) at its walk, and stands 8 off him once he stays.
    let aggro = taken(shadow).next().unwrap().0;
    let (by, ..) = *taken(shadow).find(|c| c.2 == bob).unwrap();
    assert!((10.0..12.2).contains(&(by - aggro)), "{by}");
    let backs = |m: &&(f32, [f32; 3], [f32; 3], [f32; 3], [f32; 3])| {
        m.2 != [0.0; 3] && off_by(m.2, m.4, m.1) < HALF_TURN_AWAY
    };
    let away: Vec<_> = moves(by, 14.0).filter(backs).collect();
    let walks = away.iter().all(|m| pace(m.2, walk));
    assert!(!away.is_empty() && walks, "{away:?}");
    let stop = moves(14.0, 18.0).find(|m| !backs(m)).unwrap();
    assert!((8.0..8.2).contains(&distance(stop.1, stop.4)), "{stop:?}");
}

/// A Pinata God's 18 waves bring all 91 minions past the world's 64, crowd apart, tell at
/// most 400 events a tick, and go 1 s after its death.
#[test]
fn titan_91_minions_spread_out() {
    use libretrv_content::tables::DamageInfo;
    use std::collections::BTreeMap;
    let Some((content, mut t)) = titan_stage() else {
        return;
    };
    players(&mut t, None, ["Alice"], Some(1e9));
    let mut seed = titan_seed(&content, 3, Difficulty::Normal);
    draw_only(&mut seed, None);
    seed.tags = vec!["norotate".into()];
    let mut now = Instant::now();
    let titan = |t: &mut Harness, now| spawn_one(t, seed.clone(), now);
    let god = titan(&mut t, now);
    // Alice `behind` the Titan `god` standing at `at`, where she stands, and her shot of `share`
    // of its most from there into it alone.
    let put = |t: &mut Harness, god: &MobView, [x, y, z]: [f32; 3], behind: f32| {
        let (sin, cos) = god.yaw.sin_cos();
        let at = [x - behind * sin, y, z - behind * cos];
        put(t, 1, at, [0.0; 3]);
        at
    };
    let strike = |t: &mut Harness, god: &MobView, [x, y, z]: [f32; 3], share: f32, now| {
        let mut blow = DamageInfo::DEFAULT;
        (blow.health_share, blow.damage_type) = (share, 0);
        blow.flat = if share == 1.0 { 1_000_000_000 } else { 0 };
        let (sin, cos) = god.yaw.sin_cos();
        let shot = Strike::Shot {
            origin: [x, y + 1.0, z],
            direction: [sin, 0.0, cos],
        };
        let struck = (t.registry).strike(SessionId(1), shot, Some(&blow), now, &|_| true);
        let struck = struck.unwrap();
        let told = to(&struck.events, 1);
        let on_it =
            |e: &WorldEvent| matches!(e, WorldEvent::MobHit { mob, .. } if *mob == god.entity);
        assert!(struck.hits == 1 && told.iter().any(on_it), "{told:?}");
        told
    };
    let owned_by = |told: &[WorldEvent], god: &MobView| -> Vec<EntityId> {
        let born = told.iter().filter_map(|event| match event {
            WorldEvent::MobSpawned(view) if view.owner == Some(god.entity) => Some(view.entity),
            _ => None,
        });
        born.collect()
    };
    let from = put(&mut t, &god, god.position, 3.0);
    strike(&mut t, &god, from, 0.85, now);
    // Out of their way, but within the 86 blocks a player is shown mobs (`mob_view_enter`).
    put(&mut t, &god, god.position, 80.0);
    now += TICK;
    let told = to(&t.registry.tick(now), 1);
    assert!(told.len() <= 400, "{} events at their births", told.len());
    let minions = owned_by(&told, &god);
    assert_eq!(minions.len(), 91);
    assert!(t.registry.spawn_mobs(SessionId(1), fae(), 5, now).is_ok());
    // Where each mob stands, as a player who came now is shown it, and the minions' pairs within
    // 1 block of each other.
    let places = |t: &Harness, now| {
        let mut at = BTreeMap::new();
        for event in to(&t.registry.show_mobs(SessionId(1), now).unwrap(), 1) {
            match event {
                WorldEvent::MobSpawned(view) => at.insert(view.entity, view.position),
                WorldEvent::MobMoved { mob, position, .. } => at.insert(mob, position),
                _ => None,
            };
        }
        at
    };
    let close = |at: &BTreeMap<EntityId, [f32; 3]>| -> usize {
        let pairs = minions.iter().enumerate().map(|(n, a)| {
            let near = minions[n + 1..]
                .iter()
                .filter(|b| distance(at[a], at[b]) < 1.0);
            near.count()
        });
        pairs.sum()
    };
    let (start, mut landed, mut pushed) = (now, None, 0);
    while now - start < Duration::from_secs(3) {
        now += TICK;
        let told = to(&t.registry.tick(now), 1);
        assert!(told.len() <= 400, "more than 400 events");
        let pushes = told.iter().filter(
            |event| matches!(event, WorldEvent::MobPushed { mob, .. } if minions.contains(mob)),
        );
        pushed += pushes.count();
        if now - start >= Duration::from_secs(1) {
            landed = landed.or(Some(close(&places(&t, now))));
        }
    }
    let (left, landed) = (close(&places(&t, now)), landed.unwrap());
    assert!(3 * left <= 2 * landed, "{left} of {landed}");
    assert!(pushed > 0);
    // A second one, hit to 15 % 60 blocks ahead of the first, brings the 9 left of the Titans'
    // 100.
    put(&mut t, &god, god.position, -60.0);
    let other = titan(&mut t, now);
    let from = put(&mut t, &other, other.position, 3.0);
    strike(&mut t, &other, from, 0.85, now);
    now += TICK;
    assert_eq!(owned_by(&to(&t.registry.tick(now), 1), &other).len(), 9);
    let at = places(&t, now)[&god.entity];
    let from = put(&mut t, &god, at, 3.0);
    let killed = strike(&mut t, &god, from, 1.0, now);
    let (death, mut told, mut gone) = (now, Vec::new(), Vec::new());
    while now - death < Duration::from_millis(1_200) {
        now += TICK;
        let ticked = to(&t.registry.tick(now), 1);
        let leave = ticked.iter().filter(
            |event| matches!(event, WorldEvent::MobRemoved { mob, .. } if minions.contains(mob)),
        );
        gone.extend(leave.map(|_| now - death));
        told.extend(ticked);
    }
    let after = |gone: &Duration| *gone == Duration::from_secs(1);
    assert!(gone.len() == 91 && gone.iter().all(after), "{gone:?}");
    let died = |event: &WorldEvent| match event {
        WorldEvent::MobHit { mob, died, .. } => *died && minions.contains(mob),
        WorldEvent::MobState { mob, state } => *state == MobState::Dead && minions.contains(mob),
        _ => false,
    };
    assert!(!killed.iter().chain(&told).any(died));
    // That blow gives as much experience as one on a lone Titan.
    let lone = titan(&mut t, now);
    let from = put(&mut t, &lone, lone.position, 3.0);
    let gained = [killed, strike(&mut t, &lone, from, 1.0, now)].map(|told| {
        let gained = told.iter().map(|event| match event {
            WorldEvent::ExperienceGained { amount, .. } => *amount,
            _ => 0,
        });
        gained.sum::<u32>()
    });
    assert!(gained[0] > 0 && gained[0] == gained[1], "{gained:?}");
}

/// A Pinata God's 91 minions face 0, 90 or 180 degrees, each 20 times or more, never 270
/// degrees.
#[test]
fn titan_summons_face_right_angles() {
    use libretrv_content::tables::DamageInfo;
    use std::f32::consts::{FRAC_PI_2, PI, TAU};
    let Some((content, mut t)) = titan_stage() else {
        return;
    };
    players(&mut t, None, ["Alice"], Some(1e9));
    let mut seed = titan_seed(&content, 3, Difficulty::Normal);
    draw_only(&mut seed, None);
    let mut now = Instant::now();
    let god = spawn_one(&mut t, seed, now);
    let ([x, y, z], (sin, cos)) = (god.position, god.yaw.sin_cos());
    put(&mut t, 1, [x - 3.0 * sin, y, z - 3.0 * cos], [0.0; 3]);
    let mut blow = DamageInfo::DEFAULT;
    (blow.health_share, blow.damage_type) = (0.85, 0);
    let only = |entity| entity == god.entity;
    let struck = (t.registry).strike(SessionId(1), Strike::Ability, Some(&blow), now, &only);
    assert_eq!(struck.unwrap().hits, 1);
    now += TICK;
    let born = to(&t.registry.tick(now), 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::MobSpawned(view) if view.owner == Some(god.entity) => Some(view.yaw),
            _ => None,
        });
    let yaws: Vec<f32> = born.collect();
    // How many face each quarter turn, 0 degrees first.
    let off = |yaw: f32, turn: f32| {
        (yaw - turn)
            .rem_euclid(TAU)
            .min((turn - yaw).rem_euclid(TAU))
    };
    let turns = [0.0, FRAC_PI_2, PI, 3.0 * FRAC_PI_2];
    let turns = turns.map(|turn| yaws.iter().filter(|&&yaw| off(yaw, turn) < 1e-4).count());
    assert_eq!(yaws.len(), 91);
    assert!(
        turns.iter().sum::<usize>() == 91 && turns[..3].iter().all(|&n| n >= 20) && turns[3] == 0,
        "{turns:?}"
    );
}

/// A Hydrakken born by `!titan 4` stands 15 along Alice's facing, facing her, and never
/// moves or turns while she walks round it; a Spike Walker walks at her.
#[test]
fn static_titan_never_moves() {
    use libretrv_world::mobs::{angle_between, yaw_to};
    use std::f32::consts::TAU;
    let Some((content, mut t)) = titan_stage() else {
        return;
    };
    let mut alice = PlayerSeed::new(t.account("Alice"));
    alice.base_stats[libretrv_world::combat::INCOMING_DAMAGE] = -100.0; // whatever snakes add
    let mut bob = PlayerSeed::new(t.account("Bob"));
    bob.loading = true;
    for (session, seed) in [(1, alice), (2, bob)] {
        (t.registry.join_hub(&mut t.store, SessionId(session), seed)).unwrap();
    }
    let (facing, admin) = (Rotation::new(0.6, 0.0), Position::new(1.5, 32.0, -0.5));
    let go = |t: &mut Harness, at, way| {
        let moved = t.registry.move_player(SessionId(1), at, facing, way);
        moved.unwrap();
    };
    go(&mut t, admin, [0.0; 3]);
    let start = Instant::now();
    let titan = |t: &mut Harness, floor| {
        spawn_one(t, titan_seed(&content, floor, Difficulty::Normal), start)
    };
    let (hydra, walker) = (titan(&mut t, 4), titan(&mut t, 1));
    let (sin, cos) = facing.yaw.sin_cos();
    let ahead = [admin.x + 15.0 * sin, 0.0, admin.z + 15.0 * cos];
    let faces = angle_between(hydra.yaw, yaw_to(hydra.position, admin.to_array()));
    let off = distance(hydra.position, ahead);
    assert!(off < 0.71 && faces < 1e-3, "{hydra:?}");
    let [x, y, z] = hydra.position;
    let (mut now, mut stirs, mut attacked, mut walked) = (start, Vec::new(), false, false);
    while now - start < Duration::from_secs(90) {
        now += TICK;
        let at = (now - start).as_secs_f32();
        if at <= 60.0 {
            let (away, bearing) = (10.0 + 44.0 * at / 60.0, hydra.yaw + TAU * at / 60.0);
            let (sin, cos) = bearing.sin_cos();
            let (out, round) = (44.0 / 60.0, away * TAU / 60.0);
            let way = [out * sin + round * cos, 0.0, out * cos - round * sin];
            let her = Position::new(x + away * sin, y, z + away * cos);
            go(&mut t, her, way);
        } else if t.registry.world_of(SessionId(1)).is_some() {
            t.registry.leave(&mut t.store, SessionId(1)).unwrap();
        }
        for event in to(&t.registry.tick(now), 2) {
            match event {
                WorldEvent::MobMoved { mob, velocity, .. } if mob == walker.entity => {
                    walked |= velocity != [0.0; 3];
                }
                WorldEvent::MobAttack { mob, .. } if mob == hydra.entity => attacked = true,
                WorldEvent::MobMoved { mob, .. }
                | WorldEvent::MobPosition { mob, .. }
                | WorldEvent::MobVelocity { mob, .. }
                | WorldEvent::MobPushed { mob, .. }
                | WorldEvent::MobTurned { mob, .. }
                    if mob == hydra.entity =>
                {
                    stirs.push((at, event));
                }
                _ => {}
            }
        }
    }
    assert!(attacked && walked, "{attacked} {walked}");
    // Its target gone, it is told standing where it was born, as it faced, and nothing more.
    let stands = |event: &WorldEvent| {
        matches!(*event, WorldEvent::MobMoved { position, yaw, velocity, .. }
            if position == hydra.position && yaw == hydra.yaw && velocity == [0.0; 3])
    };
    let fought = stirs.iter().any(|(at, _)| *at <= 60.0);
    assert!(!fought && stirs.iter().all(|(_, e)| stands(e)), "{stirs:?}");
}

/// The Daughter's launcher keys tell her slow and AI flags at their times, its key at
/// 0 s nothing; its first use touches its item and tells its cooldown's end.
#[test]
fn titan_keys_tell_slow_turn() {
    use libretrv_world::mobs::sheet::MobModifier;
    let Some((content, mut t)) = titan_stage() else {
        return;
    };
    players(&mut t, None, ["Alice"], Some(1e9));
    let mut seed = titan_seed(&content, 6, Difficulty::Normal);
    let mut plan = (**seed.plan.as_ref().unwrap()).clone();
    for sequence in &mut plan.sequences {
        let alone = u32::from(sequence.moves[0].slot == 0);
        (sequence.weight, sequence.condition, sequence.gate) = (alone, None, None);
        sequence.moves[0].cooldown = Duration::from_secs(1);
    }
    seed.plan = Some(Arc::new(plan));
    let launcher =
        libretrv_content::tables::prefab_key(seed.prefab.as_ref().unwrap().brain_abilities()[0]);
    let mut now = Instant::now();
    let her = spawn_one(&mut t, seed, now);
    let ([x, y, z], (sin, cos)) = (her.position, her.yaw.sin_cos());
    put(&mut t, 1, [x + 6.0 * sin, y, z + 6.0 * cos], [0.0; 3]);
    // What Alice is told of her, at seconds from her first use, to 2.5 s after it.
    let (start, mut used, mut seen) = (now, None::<Instant>, Vec::new());
    while used.is_none_or(|from| now - from < Duration::from_millis(2_500)) {
        assert!(now - start < Duration::from_secs(10), "no launcher");
        now += TICK;
        let events = to(&t.registry.tick(now), 1);
        let uses =
            |e: &WorldEvent| matches!(e, WorldEvent::MobAttack { mob, .. } if *mob == her.entity);
        used = used.or(events.iter().any(uses).then_some(now));
        let at = used.map_or(-1.0, |from| (now - from).as_secs_f32());
        seen.extend(events.into_iter().map(|event| (at, event)));
    }
    let tick = TICK.as_secs_f32();
    let late = |at: f32, due: f32| (-1e-3..=tick + 1e-3).contains(&(at - due));
    let (mut told, mut slows) = (Vec::new(), Vec::new());
    for (at, event) in seen.iter().filter(|(at, _)| *at >= 0.0) {
        match event {
            WorldEvent::MobAttack { mob, touch, .. } if *mob == her.entity => {
                told.push((*at, format!("used {touch:?}")));
            }
            WorldEvent::MobAiFlags { mob, flags } if *mob == her.entity => {
                told.push((*at, format!("flags {flags}")));
            }
            WorldEvent::MobCooled {
                mob,
                path,
                effect: false,
                ..
            } if *mob == her.entity => {
                told.push((*at, format!("cooled {}", *path == launcher)));
            }
            WorldEvent::MobSheetChanged { mob, change } if *mob == her.entity => {
                let slow = |entry: &MobModifier| entry.modifier.label == "movespeed";
                for (key, entry) in change.added.iter().filter(|(_, entry)| slow(entry)) {
                    let (m, source) = (&entry.modifier, entry.source);
                    let mine = source == her.entity.0 as i64;
                    told.push((*at, format!("slow {} {} {} {mine}", m.stat, m.op, m.amount)));
                    slows.push(*key);
                }
                let removed = change.removed.iter().filter(|key| slows.contains(key));
                told.extend(removed.map(|_| (*at, "removed".to_owned())));
            }
            _ => {}
        }
    }
    let touch = libretrv_world::SlotTouch {
        item: her.ability,
        component: 0x6C,
        group: 19,
    };
    let due = [
        (0.0, format!("used {:?}", Some(touch))),
        (0.267, "flags 1".to_owned()),
        (0.3, "slow 8 4 0 true".to_owned()),
        (1.0, "cooled true".to_owned()),
        (1.533, "flags 0".to_owned()),
        (1.567, "removed".to_owned()),
    ];
    let first: Vec<&(f32, String)> = told.iter().filter(|(at, _)| *at < 1.9).collect();
    assert_eq!(first.len(), due.len(), "{told:?}");
    for ((at, what), (when, expected)) in first.iter().zip(&due) {
        assert!(late(*at, *when) && what == expected, "{told:?}");
    }
    assert!(
        told.iter()
            .any(|(at, what)| *at >= 1.9 && what == "used None"),
        "{told:?}"
    );
}
