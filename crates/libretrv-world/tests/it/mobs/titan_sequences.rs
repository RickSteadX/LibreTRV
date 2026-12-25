//! A Titan's sequences, stomps, phases, walks, curls and spikebots.

use super::*;

/// Slots and times: the Spike Walker's stomps and curl 2 : 2 : 1 whole, its big curl at 45 %, its
/// combo at 35 %. Its curl comes from 15 off, and a stomp at once 9.5 past its right front foot.
#[test]
fn titan_draws_sequences_by_gate() {
    let Some((content, mut t)) = titan_stage() else {
        return;
    };
    // A stomp's `interruptible` (boss_spider.gsf).
    let end = 1.033;
    players(&mut t, None, ["Alice"], None);
    let mut now = Instant::now();
    // Its uses at `share` of its health, with Alice `across` and `ahead` of it in its frame (+x
    // to (cos yaw, -sin yaw)), its curls left out but where it `curls`: (seconds, slot).
    let mut fight = |share: f64, [across, ahead]: [f32; 2], draws: usize, curls: bool| {
        let start = now;
        put(&mut t, 1, [1.5, 32.0, -0.5], [0.0; 3]);
        let mut seed = titan_seed(&content, 1, Difficulty::Normal);
        seed.health = Some(seed.max_health * share);
        (seed.swing.health_share, seed.swing.factor) = (0.0, 0.0);
        // Nor do its uses on the engine, so that Alice lives through the draws.
        with_stats(&mut seed, &[(libretrv_world::combat::PHYSICAL_DAMAGE, 0.0)]);
        // Nor its Spikebots, whose touch hurts: none is drawn.
        let mut plan = (**seed.plan.as_ref().unwrap()).clone();
        let out: &[usize] = if curls { &[5] } else { &[5, 6, 7] };
        for &index in out {
            plan.sequences[index].weight = 0;
        }
        seed.plan = Some(Arc::new(plan));
        let titan = spawn_one(&mut t, seed, start);
        let ([x, y, z], (sin, cos)) = (titan.position, titan.yaw.sin_cos());
        let (dx, dz) = (across * cos + ahead * sin, ahead * cos - across * sin);
        put(&mut t, 1, [x + dx, y, z + dz], [0.0; 3]);
        let mut uses = Vec::new();
        while uses.len() < draws {
            now += TICK;
            for event in to(&t.registry.tick(now), 1) {
                if let WorldEvent::MobAttack { slot, .. } = event {
                    uses.push(((now - start).as_secs_f32(), slot));
                }
            }
        }
        t.registry.despawn_mobs(SessionId(1), now).unwrap();
        uses
    };
    let full = fight(1.0, [0.0, 3.9], 1000, true);
    // But 6 s after a curl: its use lasts its s1 f0, 5 s, and its timer, due twice in it,
    // comes due a third time.
    let gap = |slot| if slot == 4 { 6.0 } else { 2.0 };
    assert!(
        full.windows(2)
            .all(|two| (two[1].0 - two[0].0 - gap(two[0].1)).abs() < 0.05)
    );
    let count = |slot| full.iter().filter(|(_, used)| *used == slot).count();
    let (left, right, curl) = (count(1), count(2), count(4));
    assert_eq!(left + right + curl, 1000, "only the stomps and the curl");
    assert!(
        (330..=470).contains(&left) && (330..=470).contains(&right),
        "{left} {right}"
    );
    assert!((140..=260).contains(&curl), "{curl}");
    let hurt = fight(0.45, [0.0, 3.9], 200, true);
    assert!(hurt.iter().all(|(_, slot)| *slot != 4) && hurt.iter().any(|(_, slot)| *slot == 5));
    let low = fight(0.35, [0.0, 3.9], 300, true);
    let combo = low.windows(3).find(|three| {
        three.iter().map(|use_| use_.1).eq([2, 1, 0]) && {
            let gap = |a: (f32, u8), b: (f32, u8)| (b.0 - a.0 - end).abs() <= TICK.as_secs_f32();
            gap(three[0], three[1]) && gap(three[1], three[2])
        }
    });
    assert!(combo.is_some(), "{low:?}");
    assert_eq!(fight(1.0, [0.0, 15.0], 1, true)[0].1, 4);
    let creature = "npc/shadowtitan/spikewalker";
    let scale = content.prefabs.get(creature).and_then(|p| p.scale).unwrap();
    let foot = content.keys.rest(creature, "VFX_foot_front_R").unwrap();
    let [fx, _, fz] = foot.position.map(|axis| axis * scale);
    let out = fx.hypot(fz);
    assert!(out + 9.5 > 10.6, "{out}");
    let past = 1.0 + 9.5 / out;
    let (at, slot) = fight(1.0, [fx * past, fz * past], 1, false)[0];
    let wake = content.data.tuning().ai.wake.as_secs_f32();
    assert!(
        [1, 2].contains(&slot) && at <= wake + 2.0 * TICK.as_secs_f32(),
        "{at} {slot}"
    );
}

/// A Hard Spike Walker's birth numbers (103-463 capture), its
/// left stomp on Bob by its posed foot for 10,890, not Carol, and its stamp's wear.
#[test]
fn titan_stomps_hit_at_bones() {
    use libretrv_world::combat::{OUTGOING_DAMAGE, PHYSICAL_DAMAGE};
    use libretrv_world::{HitForm, HitKind};
    let Some((content, mut t)) = titan_stage() else {
        return;
    };
    let zone = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    let [_, bob, carol] = players(&mut t, Some(world), ["Alice", "Bob", "Carol"], Some(1e9));
    let mut seed = titan_seed(&content, 1, Difficulty::Hard);
    seed.health = Some(seed.max_health * 0.8);
    (seed.swing.health_share, seed.swing.factor) = (0.0, 0.0);
    let start = Instant::now();
    let titan = spawn_one(&mut t, seed, start);
    let told = |stat| {
        titan
            .told
            .iter()
            .find(|(at, _)| *at == stat)
            .map(|(_, v)| *v)
    };
    assert_eq!(titan.max_health, 209_925_000.0);
    assert_eq!(told(PHYSICAL_DAMAGE), Some(12.0));
    assert_eq!(told(OUTGOING_DAMAGE), Some(907.5));
    // The left front foot at the stomp's hit in the Titan's frame (+x to (cos yaw, -sin yaw)).
    let creature = "npc/shadowtitan/spikewalker";
    let path = (content.swings)
        .get(creature, "abilities/npc/shadowtitan/spikewalker_melee_left")
        .unwrap();
    let hit = path.hits().next().unwrap();
    let scale = content.prefabs.get(creature).and_then(|p| p.scale).unwrap();
    let [fx, _, fz] = path.at(hit).unwrap().position.map(|axis| axis * scale);
    let ([x, y, z], (sin, cos)) = (titan.position, titan.yaw.sin_cos());
    let place = |across: f32, ahead: f32| {
        Position::new(
            x + across * cos + ahead * sin,
            y,
            z - across * sin + ahead * cos,
        )
    };
    let out = |far: f32| {
        let k = 1.0 + far / fx.hypot(fz);
        place(fx * k, fz * k)
    };
    for (session, at) in [(1, place(0.0, 3.0)), (2, out(3.0)), (3, out(6.0))] {
        put(&mut t, session, at.to_array(), [0.0; 3]);
    }
    let mut seen: Vec<(f32, WorldEvent)> = Vec::new();
    let mut now = start;
    let use_of = |event: &WorldEvent| match event {
        WorldEvent::MobAttack { mob, slot, .. } if *mob == titan.entity => Some(*slot),
        _ => None,
    };
    // Each first use of `slot`: when, and what came until its next use.
    let window = |seen: &[(f32, WorldEvent)], slot| {
        let begin = seen.iter().position(|(_, e)| use_of(e) == Some(slot))?;
        let rest = &seen[begin + 1..];
        let end = rest.iter().position(|(_, e)| use_of(e).is_some())?;
        Some((seen[begin].0, rest[..end].to_vec()))
    };
    while [1, 0].iter().any(|&slot| window(&seen, slot).is_none()) {
        assert!(now - start < Duration::from_secs(120), "no stomp and stamp");
        now += TICK;
        let at = (now - start).as_secs_f32();
        seen.extend(to(&t.registry.tick(now), 1).into_iter().map(|e| (at, e)));
    }
    let hurt = |events: &[(f32, WorldEvent)]| -> Vec<(f32, EntityId, f64)> {
        let titans = events.iter().filter_map(|(at, event)| match event {
            WorldEvent::PlayerHurt {
                victim,
                attacker,
                kind,
                form,
                amount,
                ..
            } if *attacker == titan.entity => {
                assert_eq!((*kind, *form), (HitKind::Mob, HitForm::Direct));
                Some((*at, *victim, *amount))
            }
            _ => None,
        });
        titans.collect()
    };
    let (stomped, after) = window(&seen, 1).unwrap();
    let stomp = hurt(&after);
    let on_bob: Vec<_> = stomp.iter().filter(|hurt| hurt.1 == bob).collect();
    assert_eq!(on_bob.len(), 1, "{stomp:?}");
    let late = on_bob[0].0 - stomped - hit;
    assert!((-1e-3..=TICK.as_secs_f32()).contains(&late), "{late}");
    assert_eq!(on_bob[0].2, 10_890.0);
    assert!(stomp.iter().all(|hurt| hurt.1 != carol), "{stomp:?}");
    let (stamped, after) = window(&seen, 0).unwrap();
    let worn: Vec<f32> = (after.iter())
        .filter_map(|(at, event)| match event {
            WorldEvent::BlockDamaged {
                amount: 10, hitter, ..
            } if *hitter == titan.entity => Some(at - stamped),
            _ => None,
        })
        .collect();
    let window_of = 2.1 - 1e-3..=2.333 + TICK.as_secs_f32();
    assert!(
        !worn.is_empty() && worn.iter().all(|at| window_of.contains(at)),
        "{worn:?}"
    );
}

/// Slots: the Daughter at 79 % sheathes her sword first (phase 0 to 1 at once, 0x270),
/// then uses only her pistols (phase 2); whole, only her swords.
#[test]
fn titan_phase_follows_health() {
    let Some((content, mut t)) = titan_stage() else {
        return;
    };
    players(&mut t, None, ["Alice"], None);
    let slots = (content.prefabs.get("npc/shadowtitan/luna"))
        .unwrap()
        .brain_abilities();
    let slot = |name: &str| {
        let path = format!("abilities/npc/shadowtitan/{name}");
        let at = slots
            .iter()
            .position(|ability| ability.eq_ignore_ascii_case(&path));
        u8::try_from(at.unwrap()).unwrap()
    };
    let mut now = Instant::now();
    // Her first `count` uses at `share` of her health, Alice 3 blocks before her.
    let mut uses = |share: f64, count: usize| {
        let start = now;
        put(&mut t, 1, [1.5, 32.0, -0.5], [0.0; 3]);
        let mut seed = titan_seed(&content, 6, Difficulty::Normal);
        seed.health = Some(seed.max_health * share);
        (seed.swing.health_share, seed.swing.factor) = (0.0, 0.0);
        with_stats(&mut seed, &[(libretrv_world::combat::PHYSICAL_DAMAGE, 0.0)]);
        let titan = spawn_one(&mut t, seed, start);
        let [x, y, z] = titan.position;
        let ahead = [x + titan.yaw.sin() * 3.0, y, z + titan.yaw.cos() * 3.0];
        put(&mut t, 1, ahead, [0.0; 3]);
        let mut used = Vec::new();
        while used.len() < count {
            assert!(now - start < Duration::from_secs(120), "{used:?}");
            now += TICK;
            for event in to(&t.registry.tick(now), 1) {
                if let WorldEvent::MobAttack { slot, .. } = event {
                    used.push(slot);
                }
            }
        }
        t.registry.despawn_mobs(SessionId(1), now).unwrap();
        used
    };
    let hurt = uses(0.79, 8);
    let pistols = [
        "luna_pistol_melee",
        "luna_pistol_spray",
        "luna_pistol_chargeupshot",
    ]
    .map(slot);
    assert_eq!(hurt[0], slot("luna_transition_sheath_sword"), "{hurt:?}");
    assert!(
        hurt[1..].iter().all(|used| pistols.contains(used)),
        "{hurt:?}"
    );
    let swords = [
        "luna_sword_launcher",
        "luna_sword_combo",
        "luna_sword_melee",
    ]
    .map(slot);
    let whole = uses(1.0, 8);
    assert!(whole.iter().all(|used| swords.contains(used)), "{whole:?}");
}

/// A walking Spike Walker's footsteps at its feet's keys and rest pose, gone 2 s
/// on (103-463 capture), and its stamp's yaw held from 0.3 s to 3.333 s.
#[test]
fn titan_footsteps_spawn_at_feet() {
    use libretrv_world::mobs::angle_between;
    let Some((content, mut t)) = titan_stage() else {
        return;
    };
    let ready = |name: &str| {
        let path = format!("abilities/npc/shadowtitan/{name}");
        libretrv_content::tables::Readiness::of_chain(&path, &content.prefabs).chain_ready()
    };
    assert!(ready("spikewalker_spikefootstep_frontleft_spawn"));
    assert!(ready("prophet_crying_projectile_spawn"));
    players(&mut t, None, ["Alice"], None);
    let mut now = Instant::now();
    // A Titan at `share` of its health whose hits deal nothing, Alice `away` blocks before it.
    let titan = |t: &mut Harness, share: f64, away: f32, now: Instant| {
        put(t, 1, [1.5, 32.0, -0.5], [0.0; 3]);
        let mut seed = titan_seed(&content, 1, Difficulty::Normal);
        seed.health = Some(seed.max_health * share);
        (seed.swing.health_share, seed.swing.factor) = (0.0, 0.0);
        with_stats(&mut seed, &[(libretrv_world::combat::PHYSICAL_DAMAGE, 0.0)]);
        let titan = spawn_one(t, seed, now);
        let [x, y, z] = titan.position;
        put(
            t,
            1,
            [x + titan.yaw.sin() * away, y, z + titan.yaw.cos() * away],
            [0.0; 3],
        );
        titan
    };
    let walker = titan(&mut t, 1.0, 21.0, now);
    let ([x, y, z], (sin, cos)) = (walker.position, walker.yaw.sin_cos());
    let mut her = Position::new(x + 21.0 * sin, y, z + 21.0 * cos);
    // Its course as first told (time, place, velocity), and its footsteps (time, place), for 4 s.
    let (mut steps, mut gone) = (Vec::new(), Vec::new());
    let mut course: Option<(Instant, [f32; 3], [f32; 3])> = None;
    for _ in 0..100 {
        if let Some((_, _, [vx, _, vz])) = course {
            let step = TICK.as_secs_f32();
            her = Position::new(her.x + vx * step, her.y, her.z + vz * step);
            put(&mut t, 1, her.to_array(), [vx, 0.0, vz]);
        }
        now += TICK;
        for event in to(&t.registry.tick(now), 1) {
            match event {
                WorldEvent::MobMoved {
                    mob,
                    position,
                    velocity,
                    ..
                } if mob == walker.entity && course.is_none() && velocity != [0.0; 3] => {
                    course = Some((now, position, velocity));
                }
                WorldEvent::AbilityEntitySpawned(view)
                    if view.prefab.ends_with("footstep_effect") =>
                {
                    steps.push((now, view.position, view.entity));
                }
                WorldEvent::AbilityEntityGone { entity, .. } => gone.push((now, entity)),
                _ => {}
            }
        }
    }
    let (off, [x, _, z], [vx, _, vz]) = course.unwrap();
    let (sin, cos) = vx.atan2(vz).sin_cos();
    // Each foot's key in its walk, its side (+ its left) and how far ahead of the Titan's middle
    // it stood (103-463 capture: +/-3.29 aside, 0.20 or -1.11 ahead).
    let feet = [
        (0.5, -1.0, 0.20),
        (0.667, 1.0, -1.11),
        (1.833, 1.0, 0.20),
        (2.0, -1.0, -1.11),
    ];
    let (rate, cycle) = (0.6 * 6.8, 2.667);
    assert!((vx.hypot(vz) - 6.8).abs() < 1e-3);
    assert!(steps.len() >= 2 * feet.len(), "{steps:?}");
    let pair = (steps[2].0 - steps[0].0).as_secs_f32();
    assert!((pair - 1.333 / rate).abs() <= TICK.as_secs_f32(), "{pair}");
    let (born, _, first) = steps[0];
    let went = gone
        .iter()
        .find(|(_, entity)| *entity == first)
        .map(|(at, _)| *at - born);
    let lasts = 2.0..=2.0 + TICK.as_secs_f32();
    assert!(
        went.is_some_and(|went| lasts.contains(&went.as_secs_f32())),
        "{went:?}"
    );
    let feet = feet.iter().chain(&feet).enumerate();
    for ((at, [px, _, pz], _), (n, &(key, side, front))) in steps.into_iter().zip(feet) {
        let (secs, due) = (
            (at - off).as_secs_f32(),
            (key + cycle * (n / 4) as f32) / rate,
        );
        assert!(
            (-1e-3..=TICK.as_secs_f32()).contains(&(secs - due)),
            "{secs} {due}"
        );
        let (dx, dz) = (px - x - vx * secs, pz - z - vz * secs);
        let (across, ahead) = (dx * cos - dz * sin, dx * sin + dz * cos);
        let place = (across - 3.29 * side).abs() < 0.02 && (ahead - front).abs() < 0.02;
        assert!(place, "{across} {ahead}");
    }
    t.registry.despawn_mobs(SessionId(1), now).unwrap();
    // Alice runs round it at 2 rad/s; its yaw at each tick from its stamp's use, and her bearing.
    let stamper = titan(&mut t, 0.8, 3.0, now);
    let ([x, y, z], mut yaw, mut angle) = (stamper.position, stamper.yaw, 0.0f32);
    let (mut stamped, mut seen) = (None, Vec::new());
    while stamped.is_none_or(|from: Instant| now - from < Duration::from_secs(4)) {
        assert!(seen.len() < 3000, "no stamp");
        angle += 2.0 * TICK.as_secs_f32();
        round(&mut t, [x, y, z], 3.0, angle, 6.0);
        now += TICK;
        for event in to(&t.registry.tick(now), 1) {
            match event {
                WorldEvent::MobTurned { mob, yaw: to }
                | WorldEvent::MobMoved { mob, yaw: to, .. }
                    if mob == stamper.entity =>
                {
                    yaw = to
                }
                WorldEvent::MobAttack { mob, slot: 0, .. } if mob == stamper.entity => {
                    stamped = stamped.or(Some(now));
                }
                _ => {}
            }
        }
        seen.push((stamped.map(|from| (now - from).as_secs_f32()), yaw, angle));
    }
    let tick = TICK.as_secs_f32();
    let within = |from: f32, to: f32| {
        let at = seen
            .iter()
            .filter(move |(t, ..)| t.is_some_and(|t| t >= from && t < to));
        at.map(|&(_, yaw, angle)| (yaw, angle_between(yaw, angle)))
    };
    assert!(within(0.15, 0.3).all(|(_, off)| off < 0.3));
    let held: Vec<(f32, f32)> = within(0.3 + tick, 3.333).collect();
    assert!(held.iter().all(|(yaw, _)| *yaw == held[0].0), "{held:?}");
    assert!(held.iter().any(|(_, off)| *off > 1.0));
    assert!(within(3.333 + 2.0 * tick, 3.7).all(|(_, off)| off < 0.3));
}

/// A Spike Walker's stamp lays spikes in the 6 * 3 cells of its wedge but over a trench
/// and stomped cells, for good, hurting for 5 %; a stomp's or step's cell is air again 60 s on.
#[test]
fn titan_stamp_patch_stays() {
    use libretrv_world::combat::HitKind;
    use libretrv_world::{Block, BlockPos};
    use std::collections::BTreeSet;
    let Some((content, mut t)) = titan_stage() else {
        return;
    };
    let spikes = content.blocks.item_block("placeable/block/gameplay/spikes");
    let spikes = Block::Palette(spikes.unwrap());
    let novice = libretrv_world::worlds::ZoneLevel::NOVICE;
    let world = t.registry.fixed_tier_world(&mut t.store, novice).unwrap();
    players(&mut t, Some(world), ["Alice"], None);
    let max = t.registry.player_health(SessionId(1)).unwrap().max;
    let (ground, still) = (crate::common::SURFACE, Rotation::default());
    let mut now = Instant::now();
    let place = |t: &mut Harness, x: f32, z: f32| {
        let at = Position::new(x, ground as f32 + 1.0, z);
        let moved = t.registry.move_player(SessionId(1), at, still, [0.0; 3]);
        to(&moved.unwrap(), 1)
    };
    // Its hits deal nothing.
    let mut seed = titan_seed(&content, 1, Difficulty::Normal);
    seed.health = Some(seed.max_health * 0.8);
    (seed.swing.health_share, seed.swing.factor) = (0.0, 0.0);
    with_stats(&mut seed, &[(libretrv_world::combat::PHYSICAL_DAMAGE, 0.0)]);
    let titan = t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap();
    let [x, _, z] = titan.mobs[0].position;
    place(&mut t, x, z + 3.0);
    // The cells over the trench.
    let (fx, fz) = (x.floor() as i32, z.floor() as i32);
    let over: BTreeSet<BlockPos> = (1..10)
        .map(|d| BlockPos::new(fx, ground + 1, fz + d))
        .collect();
    for pos in &over {
        t.edit(1, BlockPos::new(pos.x, ground, pos.z), Block::Air)
            .unwrap();
    }
    // Each block change with its time, and the stamp's effect (time, place, yaw), for 100 s.
    let (mut changes, mut stamp) = (Vec::new(), None);
    for _ in 0..2_500 {
        now += TICK;
        for event in to(&t.registry.tick(now), 1) {
            match event {
                WorldEvent::BlocksChanged(changed) => {
                    let cells = changed.iter().map(|change| (change.pos, change.block));
                    changes.push((now, cells.collect::<Vec<_>>()));
                }
                WorldEvent::AbilityEntitySpawned(view)
                    if view.prefab.ends_with("spikestamp_effect") && stamp.is_none() =>
                {
                    stamp = Some((now, view.position, view.yaw.unwrap_or(0.0)));
                }
                _ => {}
            }
        }
        // Onto the patch at the next tick: a spike's hit, 5 % of her most health; then off it.
        let Some((at, ..)) = stamp.filter(|(at, ..)| now - *at == TICK) else {
            continue;
        };
        let (_, cells) = changes.iter().find(|(when, _)| *when == at).unwrap();
        let pos: BlockPos = cells[0].0;
        let told = place(&mut t, pos.x as f32 + 0.5, pos.z as f32 + 0.5);
        let hit = |event: &WorldEvent| match event {
            WorldEvent::PlayerHurt { kind, amount, .. } => {
                *kind == HitKind::Trap && (amount / max * 1000.0).round() == 50.0
            }
            _ => false,
        };
        assert!(told.iter().any(hit), "{told:?}");
        place(&mut t, x, z - 12.0);
    }
    let (at, [ax, _, az], yaw) = stamp.unwrap();
    assert!(now - at > Duration::from_secs(61), "a stamp late");
    let mut stamped = changes.iter().filter(|(when, _)| *when == at);
    let (_, laid) = stamped.next().unwrap();
    assert!(stamped.next().is_none(), "one block change");
    // The cells on the ground whose middle lies within 3 aside of its effect and 0 to 3 ahead.
    let y = ground + 1;
    let (sin, cos) = yaw.sin_cos();
    let mut patch = BTreeSet::new();
    for (cx, cz) in (-5..=5).flat_map(|dx| (-5..=5).map(move |dz| (ax as i32 + dx, az as i32 + dz)))
    {
        let (dx, dz) = (cx as f32 + 0.5 - ax, cz as f32 + 0.5 - az);
        let (ahead, aside) = (dx * sin + dz * cos, dx * cos - dz * sin);
        if (0.0..=3.0).contains(&ahead) && aside.abs() <= 3.0 {
            patch.insert(BlockPos::new(cx, y, cz));
        }
    }
    assert_eq!(patch.len(), 18);
    let before = changes.iter().filter(|(when, _)| *when < at);
    let spiked: BTreeSet<BlockPos> = before
        .flat_map(|(_, cells)| cells.iter().map(|c| c.0))
        .collect();
    let laid_at: BTreeSet<BlockPos> = laid.iter().map(|(pos, _)| *pos).collect();
    assert!(laid.iter().all(|(_, block)| *block == spikes));
    let left = patch
        .iter()
        .filter(|pos| !over.contains(pos) && !spiked.contains(pos));
    assert_eq!(laid_at, left.copied().collect());
    assert!(patch.intersection(&over).count() >= 3, "{patch:?}");
    // The stamp's cells never change again; the first other one is air 60 s on.
    for (_, cells) in changes.iter().filter(|(when, _)| *when > at) {
        assert!(cells.iter().all(|(pos, _)| !laid_at.contains(pos)));
    }
    let (from, cells) = changes.iter().find(|(when, _)| *when != at).unwrap();
    let (from, pos) = (*from, cells[0].0);
    let mut later = changes.iter().filter(|(when, _)| *when > from);
    let back = later
        .find(|(_, c)| c.iter().any(|&(at, _)| at == pos))
        .unwrap();
    assert_eq!(back.0 - from, Duration::from_secs(60));
    assert!(back.1.contains(&(pos, Block::Air)), "{back:?}");
}

/// A Spike Walker's curl stands it from 0.067 s to 1.3 s past the use's end and holds
/// its yaw to 1.333 s past it; a Dreadnought's stomp cools from its end, 10.5 s apart at least.
#[test]
fn titan_curl_holds_end_state() {
    use libretrv_world::combat::{PHYSICAL_DAMAGE, SPELL_DAMAGE};
    use libretrv_world::mobs::angle_between;
    let Some((content, mut t)) = titan_stage() else {
        return;
    };
    players(&mut t, None, ["Alice"], None);
    let (born, tick) = (Instant::now(), TICK.as_secs_f32());
    // The Titan of `floor`, whole, whose hits deal nothing, Alice `away` blocks before it.
    let titan = |t: &mut Harness, floor: usize, away: f32, now: Instant| {
        round(t, [1.5, 32.0, -0.5], 0.0, 0.0, 0.0);
        let mut seed = titan_seed(&content, floor, Difficulty::Normal);
        (seed.swing.health_share, seed.swing.factor) = (0.0, 0.0);
        with_stats(&mut seed, &[(PHYSICAL_DAMAGE, 0.0), (SPELL_DAMAGE, 0.0)]);
        let titan = spawn_one(t, seed, now);
        round(t, titan.position, away, titan.yaw, 0.0);
        titan
    };
    let walker = titan(&mut t, 1, 15.0, born);
    // From its curl on: its course and yaw as last told, and Alice's bearing from where it stood.
    let (mut now, mut course, mut yaw, mut angle) = (born, [0.0f32; 3], walker.yaw, walker.yaw);
    let (mut curled, mut seen, mut used) = (None::<Instant>, Vec::new(), Vec::new());
    while curled.is_none_or(|from| now - from < Duration::from_secs(8)) {
        assert!(now - born < Duration::from_secs(30), "no curl");
        if curled.is_some() {
            angle += 0.3 * tick;
            round(&mut t, walker.position, 21.0, angle, 6.3);
        }
        now += TICK;
        for event in to(&t.registry.tick(now), 1) {
            match event {
                WorldEvent::MobMoved {
                    mob,
                    yaw: to,
                    velocity,
                    ..
                }
                | WorldEvent::MobPosition {
                    mob,
                    yaw: to,
                    velocity,
                    ..
                } if mob == walker.entity => (course, yaw) = (velocity, to),
                WorldEvent::MobVelocity { mob, velocity } if mob == walker.entity => {
                    course = velocity;
                }
                WorldEvent::MobTurned { mob, yaw: to } if mob == walker.entity => yaw = to,
                WorldEvent::MobAttack { mob, slot, .. } if mob == walker.entity => {
                    if let Some(from) = curled {
                        used.push((now - from).as_secs_f32());
                    } else {
                        assert_eq!(slot, 4);
                        curled = Some(now);
                    }
                }
                _ => {}
            }
        }
        if let Some(from) = curled {
            seen.push((
                (now - from).as_secs_f32(),
                course,
                yaw,
                angle_between(yaw, angle),
            ));
        }
    }
    let within = |from: f32, to: f32| {
        let at = seen.iter().filter(move |(t, ..)| *t >= from && *t < to);
        at.map(|&(_, course, yaw, off)| (course, yaw, off))
    };
    assert!(within(0.067 + 2.0 * tick, 6.3).all(|(course, ..)| course == [0.0; 3]));
    assert!(within(6.3, 6.3 + 3.0 * tick).any(|(course, ..)| course != [0.0; 3]));
    let held: Vec<(f32, f32)> = within(2.0 * tick, 6.333)
        .map(|(_, y, off)| (y, off))
        .collect();
    assert!(held.iter().all(|(y, _)| *y == held[0].0), "{held:?}");
    assert!(held.iter().any(|(_, off)| *off > 1.0), "{held:?}");
    assert!(within(6.333 + 0.3, 7.0).all(|(.., off)| off < 0.3));
    assert!(used.iter().all(|at| *at > 6.3), "{used:?}");
    t.registry.despawn_mobs(SessionId(1), now).unwrap();
    // The Dreadnought's stomp, Alice at the front of its box.
    let dreadnought = content.prefabs.get("npc/shadowtitan/dreadnought").unwrap();
    let slots = dreadnought.brain_abilities();
    let stomp = slots.iter().position(|a| a.ends_with("dreadnought_stomp"));
    let (stomp, start) = (stomp.unwrap(), now);
    let dreadnought = titan(&mut t, 5, 3.9, now);
    let mut stomps = Vec::new();
    while stomps.len() < 3 {
        assert!(now - start < Duration::from_secs(400), "{stomps:?}");
        now += TICK;
        let stomped = to(&t.registry.tick(now), 1).into_iter().filter(|event| {
            matches!(event, WorldEvent::MobAttack { mob, slot, .. }
                if *mob == dreadnought.entity && usize::from(*slot) == stomp)
        });
        stomps.extend(stomped.map(|_| (now - start).as_secs_f32()));
    }
    assert!(
        stomps.windows(2).all(|two| two[1] - two[0] >= 10.5 - 1e-3),
        "{stomps:?}"
    );
}

/// A Spike Walker's curl pulse hits Bob 5 aside and Dave 7 above once, 3 s in, 5 * PD,
/// never Carol 7 aside; Alice's shot takes a tenth in the curl and all after it.
#[test]
fn titan_curl_pulse_hits_once() {
    use libretrv_world::combat::{OUTGOING_DAMAGE, PHYSICAL_DAMAGE};
    let Some((content, mut t)) = titan_stage() else {
        return;
    };
    let zone = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    let names = ["Alice", "Bob", "Carol", "Dave"];
    let [_, bob, _, dave] = players(&mut t, Some(world), names, None);
    let mut seed = titan_seed(&content, 1, Difficulty::Normal);
    seed.health = Some(seed.max_health * 0.8);
    with_stats(&mut seed, &[(PHYSICAL_DAMAGE, 7.0), (OUTGOING_DAMAGE, 1.0)]);
    let start = Instant::now();
    let spawned = t.registry.spawn_mobs(SessionId(1), seed, 1, start).unwrap();
    let ([x, y, z], (sin, cos)) = (spawned.mobs[0].position, spawned.mobs[0].yaw.sin_cos());
    // Each player of a session (`ahead`, `aside`, `up`) blocks from where it was born.
    let put = |t: &mut Harness, players: [(u64, f32, f32, f32); 4]| {
        for (session, ahead, aside, up) in players {
            let (dx, dz) = (ahead * sin + aside * cos, ahead * cos - aside * sin);
            put(t, session, [x + dx, y + up, z + dz], [0.0; 3]);
        }
    };
    let blow = libretrv_content::tables::DamageInfo {
        flat: 1_000,
        damage_type: 0,
        ..libretrv_content::tables::DamageInfo::DEFAULT
    };
    // What Alice's shot from `ahead` blocks before it takes off it.
    let shoot = |t: &mut Harness, ahead: f32, now| {
        let origin = [x + ahead * sin, y + 1.0, z + ahead * cos];
        let shot = Strike::Shot {
            origin,
            direction: [-sin, 0.0, -cos],
        };
        let struck = t
            .registry
            .strike(SessionId(1), shot, Some(&blow), now, &|_| true);
        let took = to(&struck.unwrap().events, 1).into_iter();
        let mut took = took.filter_map(|event| match event {
            WorldEvent::MobHit { amount, .. } => Some(amount),
            _ => None,
        });
        took.next().unwrap()
    };
    let away = [
        (2, -40.0, 0.0, 0.0),
        (3, -45.0, 0.0, 0.0),
        (4, -50.0, 0.0, 0.0),
    ];
    let [bob_away, carol_away, dave_away] = away;
    put(
        &mut t,
        [(1, 15.0, 0.0, 0.0), bob_away, carol_away, dave_away],
    );
    let before = shoot(&mut t, 15.0, start);
    let (mut now, mut curled, mut seen, mut shots) = (start, None, Vec::new(), Vec::new());
    while curled.is_none_or(|from| now - from < Duration::from_millis(5_500)) {
        assert!(now - start < Duration::from_secs(30), "no curl");
        now += TICK;
        for event in to(&t.registry.tick(now), 1) {
            if let WorldEvent::MobAttack { slot, .. } = event {
                assert!(curled.is_none() && slot == 4, "{slot}");
                curled = Some(now);
            }
            seen.extend(curled.map(|from| ((now - from).as_secs_f32(), event)));
        }
        let at = curled.map_or(-1.0, |from| (now - from).as_secs_f32());
        let once = |secs: f32| (secs..secs + TICK.as_secs_f32()).contains(&at);
        if once(1.0) {
            let near = [(2, 0.0, 5.0, 0.0), (3, 0.0, -7.0, 0.0), (4, 0.0, 0.0, 7.0)];
            put(&mut t, [(1, 15.0, 0.0, 0.0), near[0], near[1], near[2]]);
        }
        if once(4.0) {
            put(
                &mut t,
                [(1, 21.0, 0.0, 0.0), bob_away, carol_away, dave_away],
            );
        }
        if once(2.0) || once(5.2) {
            shots.push(shoot(&mut t, if at < 4.0 { 15.0 } else { 21.0 }, now));
        }
    }
    assert_eq!(shots, [(before / 10.0).floor(), before], "{before}");
    let hurt: Vec<(f32, EntityId, f64)> = (seen.iter())
        .filter_map(|(at, event)| match event {
            WorldEvent::PlayerHurt { victim, amount, .. } if *at < 5.0 => {
                Some((*at, *victim, *amount))
            }
            _ => None,
        })
        .collect();
    let mut victims: Vec<(EntityId, f64)> = (hurt.iter())
        .map(|&(at, victim, amount)| {
            let late = at - 3.0;
            assert!((-1e-3..=TICK.as_secs_f32()).contains(&late), "{at}");
            (victim, amount)
        })
        .collect();
    victims.sort_by_key(|(victim, _)| *victim);
    let mut expected = vec![(bob, 35.0), (dave, 35.0)];
    expected.sort_by_key(|(victim, _)| *victim);
    assert_eq!(victims, expected, "{hurt:?}");
    for player in [bob, dave] {
        let pulsed = seen.iter().filter(|(_, event)| {
            matches!(event, WorldEvent::EffectAdded { holder, prefab, .. }
                if *holder == player && prefab.ends_with("porcupine_damage"))
        });
        assert_eq!(pulsed.count(), 1);
    }
}

/// A Spike Walker's 4 Spikebots, born at its posed abdomen at a fifth of the roster mob's
/// health, chase at 1.5x speed, hurt by touch for 5.5 %, give no experience and go at 60 s.
#[test]
fn spikebots_chase_and_expire() {
    use libretrv_content::tables::{EffectDetail, MeleeShape};
    use libretrv_world::combat::PHYSICAL_DAMAGE;
    let Some((content, mut t)) = titan_stage() else {
        return;
    };
    let zone = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    players(&mut t, Some(world), ["Alice"], None);
    let most = t.registry.player_health(SessionId(1)).unwrap().max;
    let mut seed = titan_seed(&content, 1, Difficulty::Normal);
    seed.health = Some(seed.max_health * 0.6);
    with_stats(&mut seed, &[(PHYSICAL_DAMAGE, 0.0), (24, 0.5)]);
    seed.tags.push("norotate".to_owned());
    let mut plan = (**seed.plan.as_ref().unwrap()).clone();
    for index in [0, 2, 3, 4, 6, 7] {
        plan.sequences[index].weight = 0;
    }
    // Its draw timer: 0x56 f3 * stat 24.
    let period = plan.action * seed.stats.stat(24);
    seed.plan = Some(Arc::new(plan));
    let start = Instant::now();
    let spawned = t.registry.spawn_mobs(SessionId(1), seed, 1, start).unwrap();
    let titan = &spawned.mobs[0];
    let ([x, y, z], (sin, cos)) = (titan.position, titan.yaw.sin_cos());
    let step =
        |t: &mut Harness, ahead: f32| put(t, 1, [x + ahead * sin, y, z + ahead * cos], [0.0; 3]);
    step(&mut t, 15.0);
    // Every event, at seconds from its Spikebots' birth; at 3 s Alice steps on to 12, past the
    // reach of its legs, which shots meet, and at 4 s, the Spikebots with her, her shot goes across
    // her feet.
    let (mut now, mut seen, mut summoned, mut struck) = (start, Vec::new(), None, Vec::new());
    while summoned.is_none_or(|from| now - from < Duration::from_millis(60_040)) {
        assert!(now - start < Duration::from_secs(70), "no Spikebots");
        now += TICK;
        let events = to(&t.registry.tick(now), 1);
        let bears = |event: &WorldEvent| matches!(event, WorldEvent::MobAttack { slot: 3, .. });
        if summoned.is_none() && events.iter().any(bears) {
            summoned = Some(now);
        }
        let at = summoned.map_or(-1.0, |from| (now - from).as_secs_f32());
        seen.extend(events.into_iter().map(|event| (at, event)));
        let once = |secs: f32| (secs..secs + TICK.as_secs_f32()).contains(&at);
        if once(0.5) {
            step(&mut t, 6.0);
        }
        if once(3.0) {
            step(&mut t, 12.0);
        }
        if once(4.0) {
            let (x, z) = (x + 12.0 * sin, z + 12.0 * cos);
            let origin = [x + 2.0 * cos, y + 1.0, z - 2.0 * sin];
            let direction = [-2.0 * cos, -0.5, 2.0 * sin];
            let blow = libretrv_content::tables::DamageInfo {
                flat: 1_000_000_000,
                damage_type: 0,
                ..libretrv_content::tables::DamageInfo::DEFAULT
            };
            let shot = Strike::Shot { origin, direction };
            let struck_now = (t.registry).strike(SessionId(1), shot, Some(&blow), now, &|_| true);
            struck = to(&struck_now.unwrap().events, 1);
        }
    }
    let creature = "npc/shadowtitan/spikewalker";
    let instant = content.keys.get(creature, "instant").unwrap();
    let stomped = seen.iter().find_map(|(at, event)| match event {
        WorldEvent::MobAttack { slot: 1, .. } if *at >= 0.0 => Some(*at),
        _ => None,
    });
    let end = instant.first("interruptible").unwrap();
    let late = stomped.unwrap() - (end / period).ceil() * period;
    assert!((-1e-3..=TICK.as_secs_f32()).contains(&late), "{late}");
    // The four, at the abdomen as it is posed at the begin, in the Titan's frame.
    let bots: Vec<&MobView> = (seen.iter())
        .filter_map(|(at, event)| match event {
            WorldEvent::MobSpawned(view) if *at == 0.0 => Some(&**view),
            _ => None,
        })
        .collect();
    let scale = content.prefabs.get(creature).and_then(|p| p.scale).unwrap();
    let [fx, _, fz] = (instant.pose("abdomen_lid_JNT", 0.0).unwrap().position).map(|a| a * scale);
    let abdomen = [x + fx * cos + fz * sin, z - fx * sin + fz * cos];
    let kind = (content.data).by_prefab("npc/shadowtitan/spikewalker_minion_spikebot");
    let level = u8::try_from(titan.level.unwrap()).unwrap();
    let born = content.mob_seed(kind.unwrap(), level, libretrv_world::mobs::MobRole::Normal);
    let fifth = |bot: &MobView, event: &WorldEvent| {
        let WorldEvent::MobHealth { mob, health } = event else {
            return false;
        };
        *mob == bot.entity && (health / born.max_health - 0.2).abs() < 1e-6
    };
    assert_eq!(bots.len(), 4);
    for bot in &bots {
        let owned = bot.kind == "spikebot" && bot.owner == Some(titan.entity);
        let off = (bot.position[0] - abdomen[0]).hypot(bot.position[2] - abdomen[1]);
        let tagged = bot.tags.iter().any(|tag| tag == "nokillcredit");
        let fifth = seen.iter().any(|(_, event)| fifth(bot, event));
        assert!(owned && tagged && off < 1e-3 && bot.max_health == born.max_health && fifth);
    }
    // Their chase from Alice's step to the shot, and their touches.
    let ids: Vec<EntityId> = bots.iter().map(|bot| bot.entity).collect();
    let (mut touches, run) = (Vec::new(), bots[0].speed * 0.1 * 1.5);
    for (at, event) in &seen {
        match event {
            WorldEvent::MobMoved { mob, velocity, .. }
                if ids.contains(mob) && (0.6..3.0).contains(at) =>
            {
                let speed = velocity[0].hypot(velocity[2]);
                assert!(speed == 0.0 || (speed - run).abs() < 1e-3, "{speed}");
            }
            WorldEvent::PlayerHurt {
                attacker, amount, ..
            } if ids.contains(attacker) => {
                touches.push((*at, *attacker, *amount));
            }
            WorldEvent::MobAttack { mob, .. } => assert!(!ids.contains(mob), "{at}"),
            _ => {}
        }
    }
    let by = |bot| touches.iter().filter(move |touch| touch.1 == bot).take(2);
    let mut pairs = ids.iter().map(|&bot| by(bot).collect::<Vec<_>>());
    let pair = pairs.find(|pair| pair.len() == 2).unwrap();
    let gap = pair[1].0 - pair[0].0;
    // Whole points of health, as every hit takes.
    let share = pair.iter().all(|hit| (hit.2 - 0.055 * most).abs() < 1.0);
    let period = (gap - 0.75).abs() <= TICK.as_secs_f32();
    assert!(period && share, "{pair:?}");
    // The touch's aura as its file holds it (the dump's line of it is cut short).
    let bot = "npc/shadowtitan/spikewalker_minion_spikebot";
    let mut details = content.prefabs.get(bot).unwrap().inline_details();
    let aura = details.find_map(|detail| match detail {
        EffectDetail::Pulse(pulse) => Some((pulse.shape, pulse.period)),
        _ => None,
    });
    let upright = MeleeShape::Upright {
        radius: 0.66,
        length: 2.0,
    };
    assert_eq!(aura, Some((Some(upright), 0.75)));
    let killed = struck.iter().find_map(|event| match event {
        WorldEvent::MobHit { mob, died, .. } if *died && ids.contains(mob) => Some(*mob),
        _ => None,
    });
    let gained = |event: &WorldEvent| matches!(event, WorldEvent::ExperienceGained { .. });
    assert!(killed.is_some() && !struck.iter().any(gained), "{struck:?}");
    let removed: Vec<f32> = (seen.iter())
        .filter_map(|(at, event)| match event {
            WorldEvent::MobRemoved { mob, .. } if Some(*mob) != killed => Some(*at),
            _ => None,
        })
        .collect();
    let at_60 = |at: &f32| (60.0..=60.0 + TICK.as_secs_f32()).contains(at);
    let three = removed.len() == 3;
    assert!(three && removed.iter().all(at_60), "{removed:?}");
}
