//! The install's Daughter of the Moon (`TRV_INSTALL`).

use super::*;

/// The Daughter's crest from her posed `VFX_L_hand` bears a Sawblade that cuts every other copy,
/// breaks at Bob's fifth hit and goes 1 s after her death.
#[test]
fn daughter_crest_lands_as_a_sawblade() {
    let Some(real) = installed() else { return };
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    let most = most(1e6);
    let alice = rig.join_seeded(1, most);
    let _ = (rig.join_seeded(2, most), rig.join_seeded(3, most));
    let content = Arc::clone(&rig.instance().sim.content);
    let mut seed = titan_seed(&content, 6);
    hits_for(&mut seed, 10.0);
    let mut plan = (**seed.plan.as_ref().unwrap()).clone();
    for sequence in &mut plan.sequences {
        let alone = u32::from(sequence.moves[0].slot == 14);
        (sequence.weight, sequence.condition) = (alone, None);
        sequence.moves[0].cooldown = Duration::from_secs(600);
    }
    (seed.plan, seed.ai) = (Some(Arc::new(plan)), seed.ai.chasing_at(0.0));
    seed.tags.push(crate::mobs::NO_ROTATE_TAG.to_owned());
    let path = seed.prefab.as_ref().unwrap().path.clone();
    let spawned = rig.registry.spawn_mobs(SessionId(1), seed, 1, rig.t0);
    let daughter = spawned.unwrap().mobs[0].clone();
    let (her, [x0, y0, z0], yaw) = (daughter.entity, daughter.position, daughter.yaw);
    // Where `ahead` of her is, or of `from` and its `aside`.
    let spot = |from: [f32; 3], aside: f32, ahead: f32| {
        let [x, _, z] = cells::turned([aside, 0.0, ahead], yaw);
        [from[0] + x, from[2] + z]
    };
    let put = |rig: &mut Rig, session, [x, z]: [f32; 2]| rig.place(session, x, z);
    put(&mut rig, 1, spot([x0, y0, z0], 0.0, 8.0));
    put(&mut rig, 2, spot([x0, y0, z0], 60.0, -60.0));
    put(&mut rig, 3, spot([x0, y0, z0], -60.0, -60.0));
    let mut seen = Vec::new();
    run(&mut rig, 40..6_000, &mut seen);
    let told = log(&seen, 0);
    let times = |told: &[Logged], what: &str, who| -> Vec<u64> {
        logged(told, what, who).iter().map(|e| e.0).collect()
    };
    let at = times(&told, "used", Some(her));
    // Her crest leaves her posed hand at its key and hits Alice, whole, for 5 * PD.
    let (crest, fling) = (npc("luna_hands_fling_bullet"), npc("luna_hands_fling"));
    let crests = logged(&told, &crest, None);
    let (shot, _, bullet, origin, _) = crests[0].clone();
    let hand = content.shots.get(&path, &fling).unwrap().shots[0].origin;
    let scale = content.prefabs.get(&path).unwrap().scale.unwrap();
    let posed = cells::turned(hand.map(|k| k * scale), yaw);
    let posed = (0..3).all(|k| (origin[k] - [x0, y0, z0][k] - posed[k]).abs() < 1e-3);
    assert!(at.len() == 1 && crests.len() == 1 && (733..773).contains(&(shot - at[0])) && posed);
    let hurt = logged(&told, "hurt", Some(alice));
    let factor = content.prefabs.get(&crest).unwrap().hits[0].2.hit.factor;
    assert!((hurt[0].4 - f64::from(10.0 * factor)).abs() < 1.0);
    let whole = seen.iter().find_map(|(_, e)| match e {
        WorldEvent::PlayerHurt {
            amount: a,
            health_after: h,
            ..
        } => Some(a + h),
        _ => None,
    });
    // Where it stops, a Sawblade of hers at its prefab's MaxHealth, telling level -1.
    let disks = logged(&told, "moon_disk", None);
    let (born, _, first, landed, max) = disks[0].clone();
    let rest = logged(&told, "gone", Some(bullet))[0].3;
    let hers = |e: &(u64, WorldEvent)| match &e.1 {
        WorldEvent::MobSpawned(v) => v.owner == Some(her) && v.level == Some(-1),
        _ => false,
    };
    let rested = (0..3).all(|k| (rest[k] - landed[k]).abs() < 1e-2);
    assert!(disks.len() == 1 && max == 5.0 && rested && seen.iter().any(hers));
    // Alice, in it, holds one of its 5.5 % copies at a time, each 0.2 s, the next at its fire a
    // tick later; every other one hurts her, the rest in her hit window, in her name.
    let touch = prefab_key("abilities/npc/affixes/sawblade_damage_effect");
    let mut adds = times(&told, &touch, Some(alice));
    adds.retain(|ms| *ms <= born + 1_000);
    let removed = times(&told, "removed", Some(alice));
    let cut = |e: &&&Logged| e.0 <= born + 1_000 && (e.4 / whole.unwrap() - 0.055).abs() < 1e-6;
    let cuts: Vec<u64> = hurt[1..].iter().filter(cut).map(|e| e.0).collect();
    let next = |w: &[u64]| w[1] - w[0] == 240 && removed.contains(&(w[0] + 200));
    assert!(adds.len() >= 4 && adds.windows(2).all(next), "{adds:?}");
    let other = |w: &[u64]| w[1] - w[0] == 480;
    assert!(
        cuts.len() >= 2 && cuts.windows(2).all(other),
        "{cuts:?} {adds:?}"
    );
    let named = |seen: &[(u64, WorldEvent)], ms: u64| {
        seen.iter().find_map(|(at, e)| match e {
            WorldEvent::PlayerHurt {
                victim, attacker, ..
            } if *at == ms && *victim == alice => Some(*attacker),
            _ => None,
        })
    };
    assert!(
        cuts.iter().all(|ms| named(&seen, *ms) == Some(her)),
        "{cuts:?}"
    );
    // Bob hits it once. With Alice 5 from it and Bob 20, it stands where it landed.
    let strike = |rig: &mut Rig, s, flat, ms| {
        let mut blow = DamageInfo::DEFAULT;
        (blow.flat, blow.damage_type) = (flat, 0);
        let now = rig.at(ms);
        let out = rig
            .registry
            .strike(SessionId(s), Strike::Ability, Some(&blow), now, &|_| true);
        let out = out.unwrap().events;
        let told: Vec<_> = to(&out, 1).into_iter().map(|e| (ms, e.clone())).collect();
        log(&told, 0)
    };
    let (mut hits, mine) = (Vec::new(), |e: &Logged| {
        (e.2 == first).then(|| (e.1.clone(), e.4))
    });
    put(&mut rig, 1, spot(landed, 0.0, 5.0));
    put(&mut rig, 2, spot(landed, 0.0, 1.0));
    let told = strike(&mut rig, 2, 1_000, born + 1_040);
    hits.extend(told.iter().filter_map(mine));
    put(&mut rig, 2, spot(landed, 0.0, 20.0));
    seen.clear();
    run(&mut rig, born + 1_040..born + 11_040, &mut seen);
    let told = log(&seen, 0);
    let moved = logged(&told, "moved", Some(first));
    let still = |e: &&Logged| e.3[0] == landed[0] && e.3[2] == landed[2] && e.3 == moved[0].3;
    assert!(moved.iter().all(still), "{moved:?}");
    let turned =
        |e: &&(u64, WorldEvent)| matches!(e.1, WorldEvent::MobTurned { mob, .. } if mob == first);
    let told_motion = moved.len() + seen.iter().filter(turned).count();
    assert!(told_motion <= 4, "{told_motion}");
    // Each of Bob's hits takes 1, and the fifth breaks it, 10 s after the first.
    put(&mut rig, 2, spot(landed, 0.0, 1.0));
    for k in 1..5 {
        let told = strike(&mut rig, 2, 1_000, born + 11_040 + 40 * k);
        hits.extend(told.iter().filter_map(mine));
    }
    let took = |k| (["struck", "killed"][usize::from(k == 4)].to_owned(), 1.0);
    assert_eq!(hits, (0..5).map(took).collect::<Vec<_>>());
    // Crests set down 40 and 20 from her, and 20 and 1 aside: one Sawblade gone at the next
    // tick, its 0x210's 30 passed, and two, which crowd apart.
    let ms = born + 12_000;
    let drop = |rig: &mut Rig, [x, z]: [f32; 2], ms| {
        let mut down = EntitySpawn::new(&crest, [x, GROUND + 3.0, z], her);
        (down.velocity, down.mob) = ([0.0, -5.0, 0.0], true);
        rig.spawn(down, ms)
    };
    // Alice clear of them, but within the 86 blocks a player is shown mobs (`mob_view_enter`).
    put(&mut rig, 1, spot([x0, y0, z0], 20.0, -30.0));
    put(&mut rig, 2, spot([x0, y0, z0], -60.0, 60.0));
    drop(&mut rig, spot([x0, y0, z0], 0.0, -40.0), ms);
    drop(&mut rig, spot([x0, y0, z0], 0.0, -20.0), ms);
    drop(&mut rig, spot([x0, y0, z0], 1.0, -20.0), ms);
    seen.clear();
    run(&mut rig, ms + 40..ms + 2_000, &mut seen);
    let told = log(&seen, 0);
    let mut disks = logged(&told, "moon_disk", None);
    let [fx, fz] = spot([x0, y0, z0], 0.0, -40.0);
    let far = |e: &&Logged| (e.3[0] - fx).hypot(e.3[2] - fz) < 0.5;
    let (first_far, _) = disks.iter().copied().partition::<Vec<_>, _>(far);
    disks.retain(|e| !far(e));
    let [(went, _, far, _, _)] = &first_far[..] else {
        panic!("{first_far:?}");
    };
    assert_eq!(times(&told, "mob gone", Some(*far)), [went + 40]);
    let ((_, _, second, at, _), [sx, sz]) = (disks[0].clone(), spot([x0, y0, z0], 0.0, -20.0));
    assert!(disks.len() == 2 && (at[0] - sx).hypot(at[2] - sz) < 0.5);
    let pushed = |id| {
        let pushed =
            |e: &(u64, WorldEvent)| matches!(e.1, WorldEvent::MobPushed { mob, .. } if mob == id);
        seen.iter().any(pushed)
    };
    assert!(pushed(second) && pushed(disks[1].2));
    // They go 1 s after her death, with no death or experience of their own; a crest set down
    // then bears nothing. Alice in one is hurt by it in no one's name once she is gone, 80 ms
    // after her death.
    put(&mut rig, 3, spot([x0, y0, z0], 0.0, 1.0));
    let killed = strike(&mut rig, 3, 1_000_000_000_000, ms + 2_000);
    assert_eq!(times(&killed, "killed", Some(her)).len(), 1);
    assert!(times(&killed, "mob gone", Some(second)).is_empty());
    drop(&mut rig, spot([x0, y0, z0], 0.0, -10.0), ms + 2_000);
    rig.place(1, at[0], at[2]);
    seen.clear();
    run(&mut rig, ms + 2_040..ms + 4_000, &mut seen);
    let told = log(&seen, 0);
    let late: Vec<u64> = logged(&told, "hurt", Some(alice))
        .iter()
        .map(|e| e.0)
        .collect();
    let removal = ms + 2_120;
    let gone = |at: &u64| *at > removal;
    assert!(late.iter().any(gone), "{late:?}");
    assert!(
        late.iter()
            .filter(|ms| gone(ms))
            .all(|ms| named(&seen, *ms) == Some(EntityId(0)))
    );
    let of_it = |what| times(&told, what, Some(second));
    assert_eq!(of_it("mob gone"), [ms + 3_000]);
    assert_eq!(times(&told, "mob gone", Some(disks[1].2)), [ms + 3_000]);
    let hit = of_it("struck").len() + of_it("killed").len();
    assert!(hit == 0 && times(&told, "moon_disk", None).is_empty());
    let learnt = |e: &(u64, WorldEvent)| matches!(e.1, WorldEvent::ExperienceGained { .. });
    assert!(!seen.iter().any(learnt));
}

/// A standing, unturning Daughter at 59 %, PD 10, Alice 8 ahead, all at 1,000,000 health, a stone
/// wall 5 ahead where `walled`: the rig, her birth, Alice.
fn daughter_at_59(real: &WorldContent, walled: bool) -> (Rig, crate::mobs::MobView, EntityId) {
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real.clone());
    let most = most(1e6);
    let alice = rig.join_seeded(1, most);
    let _ = (rig.join_seeded(2, most), rig.join_seeded(3, most));
    let mut seed = titan_seed(real, 6);
    hits_for(&mut seed, 10.0);
    seed.ai = seed.ai.chasing_at(0.0);
    seed.health = Some(seed.max_health * 0.59);
    seed.tags.push(crate::mobs::NO_ROTATE_TAG.to_owned());
    let her = rig.registry.spawn_mobs(SessionId(1), seed, 1, rig.t0);
    let her = her.unwrap().mobs[0].clone();
    let ahead = |aside: f32, ahead: f32| {
        let [x, _, z] = cells::turned([aside, 0.0, ahead], her.yaw);
        [her.position[0] + x, her.position[2] + z]
    };
    for (session, [aside, along]) in [(1, [0.0, 8.0]), (2, [60.0, -60.0]), (3, [-60.0, -60.0])] {
        let [x, z] = ahead(aside, along);
        rig.place(session, x, z);
    }
    let cells = (-40i16..=40)
        .map(|k| ahead(f32::from(k) / 10.0, 5.0))
        .flat_map(|[x, z]| (32..48).map(move |y| [x.floor() as i32, y, z.floor() as i32]));
    let cells: BTreeSet<[i32; 3]> = cells.filter(|_| walled).collect();
    rig.wall(&cells.into_iter().collect::<Vec<_>>());
    (rig, her, alice)
}

/// `daughter_at_59`'s pistol thrown on the dice's lob from her posed `VFX_spawn` shoots Alice
/// 1.33 s apart, and her moonlight and phase 4 come on time.
#[test]
fn daughter_pistol_lands_and_shoots() {
    let Some(real) = installed() else { return };
    let flower = "abilities/item/flowerball_explosion";
    let flower =
        libretrv_content::tables::Readiness::of_chain(flower, &real.prefabs).unknown_classes;
    assert!(flower.iter().any(|class| class == RANKED_INLINE_CLASS));
    let mut blast = blast_with("abilities/test/lethal", 1.0, 1, "");
    let hit = &mut blast.explosion.as_mut().unwrap().hit.hit;
    (hit.flat, hit.passes_shields) = (1_000_000_000, true);
    let prefabs = Prefabs::from_prefabs(real.prefabs.iter().cloned().chain([blast]));
    let real = real.with_prefabs(prefabs);
    // Her fight to her throw's begin and 1 s on, the dice then at `roll`: when it began.
    let throw = |rig: &mut Rig, her, roll, seen: &mut Vec<(u64, WorldEvent)>| {
        let throws =
            |e: &WorldEvent| matches!(e, WorldEvent::MobAttack { mob, slot: 7, .. } if *mob == her);
        let mut ms = 40;
        while !seen.iter().any(|(_, e)| throws(e)) {
            run(rig, ms..ms + 40, seen);
            ms += 40;
        }
        run(rig, ms..ms + 960, seen);
        rig.instance().sim.dice = Dice::landing_at(roll);
        ms - 40
    };
    // The bullets fired: when, whose, from where, at what velocity, under what gravity, facing
    // where, for how long.
    type Fired = (u64, EntityId, [f32; 3], [f32; 3], Option<f32>, f32, f32);
    let fired = |seen: &[(u64, WorldEvent)], whose: EntityId| -> Vec<Fired> {
        let fired = seen.iter().filter_map(|(ms, e)| match e {
            WorldEvent::BulletFired {
                owner,
                origin,
                velocity,
                gravity,
                yaw,
                life,
                ..
            } if *owner == whose => {
                let life = life.as_secs_f32();
                Some((*ms, *owner, *origin, *velocity, *gravity, *yaw, life))
            }
            _ => None,
        });
        fired.collect()
    };
    // Whether `thrown` flies along the lob `k` to Alice's box centre.
    let lob = |rig: &Rig, alice, thrown: &Fired, k: usize| {
        let aim = rig.view().sim.box_centre(alice, rig.at(thrown.0)).unwrap();
        let lobs = crate::traps::lob::lobs(thrown.2, aim, [0.0; 3], 20.0, -20.0);
        lobs.len() == 2 && (0..3).all(|axis| (lobs[k].2[axis] * 20.0 - thrown.3[axis]).abs() < 1e-3)
    };
    let phase_4 = [0.0, 1.0, 2.0, 9.0, 10.0];
    let (mut rig, view, alice) = daughter_at_59(&real, false);
    let (her, mut seen) = (view.entity, Vec::new());
    let began = throw(&mut rig, her, 0.25, &mut seen);
    run(&mut rig, began + 1_000..began + 9_800, &mut seen);
    let thrown = fired(&seen, her)[0];
    let keys = real
        .keys
        .get("npc/shadowtitan/luna", "ranged_transition_to_1h");
    let elapsed = (thrown.0 - began) as f32 / 1e3;
    let pose = keys
        .unwrap()
        .pose(libretrv_content::tables::THROW_BONE, elapsed)
        .unwrap();
    let posed = cells::turned(pose.position.map(|axis| axis * 0.7), view.yaw);
    let posed = (0..3).all(|k| (thrown.2[k] - view.position[k] - posed[k]).abs() < 1e-3);
    assert!((1_033..1_073).contains(&(thrown.0 - began)) && posed && thrown.5 == view.yaw);
    assert!(thrown.4 == Some(-20.0) && lob(&rig, alice, &thrown, 1));
    // Where it stops, hers, the Moon Pistol: its burst, its shots; her moonlight, a phase 4 move.
    let told = log(&seen, 0);
    let (born, _, pistol, at, _) = logged(&told, "moon_pistol", None)[0].clone();
    let hers = |e: &(u64, WorldEvent)| {
        matches!(&e.1, WorldEvent::MobSpawned(v)
            if v.entity == pistol && v.owner == Some(her))
    };
    // Its burst comes a tick after the throw hit Alice, in her hit window: what of it
    // hurts her first is a bolt.
    let thrown_hit = |e: &(u64, WorldEvent)| {
        e.0 == born && matches!(e.1, WorldEvent::PlayerHurt { victim, .. } if victim == alice)
    };
    let by_it = |e: &&(u64, WorldEvent)| {
        matches!(e.1, WorldEvent::PlayerHurt { attacker, amount, .. }
            if attacker == pistol && amount == 10.0)
    };
    let first = seen.iter().find(by_it).unwrap().0;
    assert!(seen.iter().any(hers) && seen.iter().any(thrown_hit) && first > born + 40);
    let shots = fired(&seen, pistol);
    let bolt = |s: &Fired| {
        let speed = s.3.iter().map(|k| k * k).sum::<f32>().sqrt();
        (speed - 25.0).abs() < 1e-3 && (s.6 - 0.7).abs() < 1e-4
    };
    assert!(shots.len() >= 4 && shots[0].0 < born + 2_000 && shots.iter().all(bolt));
    assert!(shots.windows(2).all(|w| w[1].0 - w[0].0 >= 1_330));
    let used = &logged(&told, "used", Some(her))[1..];
    let lit = logged(&told, &npc("luna_moonlight_pillar_aoe_players"), Some(her));
    assert!(used[1].4 == 8.0 && (2_067..2_107).contains(&(used[1].0 - began)));
    // Its pillar is told to no one.
    assert!(lit.is_empty() && used[2].0 >= used[1].0 + 5_200);
    assert!(phase_4.contains(&used[2].4) && logged(&told, "mob gone", Some(pistol)).is_empty());
    rig.place(2, at[0], at[2] + 1.0);
    let mut blow = DamageInfo::DEFAULT;
    (blow.flat, blow.damage_type) = (1_000, 0);
    let now = rig.at(began + 9_800);
    let out = (rig.registry).strike(SessionId(2), Strike::Ability, Some(&blow), now, &|_| true);
    let out = out.unwrap().events;
    let struck = log(
        &to(&out, 1)
            .into_iter()
            .map(|e| (1, e.clone()))
            .collect::<Vec<_>>(),
        0,
    );
    let struck = logged(&struck, "struck", Some(pistol));
    assert!(struck.len() == 1 && struck[0].4 == 0.0);
    // With no one within its search it drops its target and stands, and stays, Alice going about
    // far off.
    let far = |rig: &mut Rig, session, [aside, along]: [f32; 2]| {
        let [x, _, z] = cells::turned([aside, 0.0, along], view.yaw);
        rig.place(session, view.position[0] + x, view.position[2] + z);
    };
    far(&mut rig, 2, [0.0, -70.0]);
    seen.clear();
    let about = [
        [60.0, 60.0],
        [-60.0, 60.0],
        [60.0, -60.0],
        [70.0, 0.0],
        [-70.0, 20.0],
    ];
    for (k, at) in (0..).zip(about) {
        far(&mut rig, 1, at);
        let from = began + 9_840 + 4_000 * k;
        run(&mut rig, from..from + 4_000, &mut seen);
    }
    let told = log(&seen, 0);
    let motion = |e: &&(u64, WorldEvent)| {
        e.0 >= began + 12_840
            && matches!(e.1, WorldEvent::MobMoved { mob, .. } | WorldEvent::MobTurned { mob, .. }
                if mob == pistol)
    };
    let shot = |f: &Fired| f.0 >= began + 12_840;
    assert!(!seen.iter().any(|e| motion(&e)) && !fired(&seen, pistol).iter().any(shot));
    assert!(logged(&told, "mob gone", Some(pistol)).is_empty());
    // The other lob; Alice killed at 1.5 s, her moonlight comes, then for Bob a phase 4 move.
    let (mut rig, view, alice) = daughter_at_59(&real, false);
    let (her, mut seen) = (view.entity, Vec::new());
    let began = throw(&mut rig, her, 0.75, &mut seen);
    run(&mut rig, began + 1_000..began + 1_520, &mut seen);
    assert!(lob(&rig, alice, &fired(&seen, her)[0], 0));
    let there = rig.view().sim.at(alice, rig.at(began + 1_520)).unwrap();
    let lethal = EntitySpawn::new("abilities/test/lethal", there, her);
    drop(rig.spawn(lethal, began + 1_520));
    run(&mut rig, began + 1_560..began + 7_400, &mut seen);
    let [x, _, z] = cells::turned([0.0, 0.0, 6.0], view.yaw);
    rig.place(2, view.position[0] + x, view.position[2] + z);
    run(&mut rig, began + 7_400..began + 10_000, &mut seen);
    let died = |e: &(u64, WorldEvent)| {
        matches!(e.1, WorldEvent::PlayerDied { victim, .. } if victim == alice)
            && e.0 < began + 1_600
    };
    let told = log(&seen, 0);
    let used = &logged(&told, "used", Some(her))[1..];
    assert!(seen.iter().any(died) && used[1].4 == 8.0);
    assert!((2_067..2_107).contains(&(used[1].0 - began)));
    assert!(phase_4.contains(&used[2].4) && logged(&told, "moon_pistol", None).len() == 1);
    // Behind the wall, from her feet to Alice's.
    let (mut rig, view, alice) = daughter_at_59(&real, true);
    let mut seen = Vec::new();
    let began = throw(&mut rig, view.entity, 0.25, &mut seen);
    run(&mut rig, began + 1_000..began + 1_100, &mut seen);
    let thrown = fired(&seen, view.entity)[0];
    let feet = rig.view().sim.at(alice, rig.at(thrown.0)).unwrap();
    let line = unit([0, 1, 2].map(|k| feet[k] - view.position[k])).unwrap();
    assert!((0..3).all(|k| (line[k] * 20.0 - thrown.3[k]).abs() < 1e-3));
}

/// The Daughter's moonlight stops Alice's health coming back, grows by 0.1 at each refresh and ends
/// within 0.15 s of its last fire; Bob's `nova_dot_effect` grows too.
#[test]
fn daughter_moonlight_grows_and_stops_regen() {
    let Some(real) = installed() else { return };
    let mut seed = titan_seed(&real, 6);
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    // A HealthRegen of 10, without which no health comes back (`FUN_1408c2810`).
    let most = |seed: PlayerSeed| {
        let mut seed = most(1e6)(seed);
        seed.base_stats[crate::stats::HEALTH_REGEN] = 10.0;
        seed
    };
    let (alice, bob) = (rig.join_seeded(1, most), rig.join_seeded(2, most));
    let share = 0.02 * rig.registry.player_health(SessionId(1)).unwrap().max;
    hits_for(&mut seed, 100.0);
    draw_only(&mut seed, None);
    seed.ai = seed.ai.chasing_at(0.0);
    seed.tags.push(crate::mobs::NO_ROTATE_TAG.to_owned());
    let spawned = rig.registry.spawn_mobs(SessionId(1), seed, 1, rig.t0);
    let view = spawned.unwrap().mobs[0].clone();
    let her = view.entity;
    let ahead = |rig: &mut Rig, session, along: f32| {
        let [x, _, z] = cells::turned([0.0, 0.0, along], view.yaw);
        rig.place(session, view.position[0] + x, view.position[2] + z);
    };
    ahead(&mut rig, 1, 3.0);
    let pillar = prefab_key("abilities/npc/shadowtitan/luna_moonlight_pillar_aoe_players");
    let lit = |i: &mut Instance, now| i.sim.apply((her, her, None), &pillar, Via::Applier, now);
    drop(rig.outside(40, lit));
    let mut seen = Vec::new();
    run(&mut rig, 80..3_040, &mut seen);
    ahead(&mut rig, 1, 12.0);
    run(&mut rig, 3_040..4_200, &mut seen);
    ahead(&mut rig, 1, 3.0);
    run(&mut rig, 4_200..4_800, &mut seen);
    // Alice's: (ms, what, amount), what one of + a copy, ~ a refresh, - its end, m and M its
    // modifier on and off, h a hurt, r health back.
    use WorldEvent as E;
    let mut patches = Vec::new();
    let told: Vec<(u64, char, f64)> = (seen.iter())
        .filter_map(|(ms, e)| match e {
            E::EffectAdded { holder, .. } if *holder == alice => Some((*ms, '+', 0.0)),
            E::EffectRefreshed { holder, grown, .. } if *holder == alice => {
                patches.push(grown.clone());
                Some((*ms, '~', 0.0))
            }
            E::EffectRemoved { holder, .. } if *holder == alice => Some((*ms, '-', 0.0)),
            E::EffectStatsChanged { player, change, .. } if *player == alice => {
                let added = change
                    .added
                    .iter()
                    .map(|(_, m)| (m.stat, m.op, m.amount, &*m.label));
                let on = added.eq([(4, 4, 0.0, "dot_moon_blessing")]);
                Some((*ms, if on { 'm' } else { 'M' }, 0.0))
            }
            E::PlayerHurt { victim, amount, .. } if *victim == alice => Some((*ms, 'h', *amount)),
            E::HealthRegenerated { entity, .. } if *entity == alice => Some((*ms, 'r', 0.0)),
            _ => None,
        })
        .collect();
    // Her first fire, 1 s in: a copy, its modifier, its start hit; no health back while held.
    let what: String = told.iter().map(|e| e.1).collect();
    let out = what.find('-').unwrap();
    let (first, gone) = (told[0].0, told[out].0);
    assert!(what.starts_with("+mh") && (1_040..1_080).contains(&first));
    assert!(!what[1..out].contains(['r', '+', 'M']) && &what[out..out + 2] == "-M");
    // Each refresh grows the start and tick hits by 0.1 * PD; each tick, 0.5 s on the grid from
    // its start, deals 2 % MH and 0.1 * PD * (1 + the refreshes so far).
    for (n, g) in (1u16..).zip(&patches[..what[..out].matches('~').count()]) {
        let near = |f: f32| (f - 0.1 * (1.0 + f32::from(n))).abs() < 1e-4;
        let grown = |e: &crate::GrownHit| e.factor.is_some_and(near) && e.flat.is_none();
        assert!(
            g.iter().map(|e| e.hit).eq([1, 3]) && g.iter().all(grown),
            "{n} {g:?}"
        );
    }
    let (mut refreshes, mut ticks) = (0.0, Vec::new());
    for &(ms, kind, amount) in &told[..out] {
        refreshes += f64::from(u8::from(kind == '~'));
        if kind == 'h' {
            assert!((amount - share - 10.0 * (1.0 + refreshes)).abs() < 1e-3);
            ticks.push(ms);
        }
    }
    let grid = |(ms, k): (&u64, u64)| (first + 500 * k..first + 500 * k + 40).contains(ms);
    assert!(
        ticks.len() >= 4 && ticks.iter().zip(0..).all(grid),
        "{ticks:?}"
    );
    // Out at 3 s: gone within 0.15 s of the last fire, and health comes back; in again at 4.2 s, a
    // copy at 0.1 * PD.
    let last = told[..out].iter().rev().find(|e| e.1 == '~').unwrap().0;
    let back = what[out..].find('r').map(|r| told[out + r].0);
    assert!(gone - last <= 150 && back.is_some_and(|r| r < 4_200));
    let again = &told[out + what[out..].find('+').unwrap()..];
    assert!(again[0].0 >= 4_200 && again[1].1 == 'm' && (again[2].2 - share - 10.0).abs() < 1e-3);
    // Bob's gem damage over time on her, added and refreshed: its modifier on, its hits grown.
    let nova = prefab_key("abilities/gems/nova_dot_effect");
    let novas = rig.outside(4_800, |instance, now| {
        let sim = &mut instance.sim;
        [0, 1]
            .map(|_| sim.apply((her, bob, None), &nova, Via::Hit, now).events)
            .concat()
    });
    let refreshed = |e: &&E| matches!(e, E::EffectRefreshed { holder, grown, .. } if *holder == her && !grown.is_empty());
    let sheet = |e: &&E| matches!(e, E::MobSheetChanged { mob, change } if *mob == her && change.added.iter().any(|(_, m)| m.modifier.label == "dot_moon_blessing"));
    assert!(to(&novas, 1).iter().any(refreshed) && to(&novas, 1).iter().any(sheet));
}

/// The Daughter's sword burst hits from her posed `VFX_hilt`, then meteors every
/// 4 s burst and leave geysers on Bob, none once she is dead.
#[test]
fn daughter_sword_burst_and_meteor_geysers() {
    let Some(real) = installed() else { return };
    let mut seed = titan_seed(&real, 6);
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    let most = most(1e6);
    let (alice, bob) = (rig.join_seeded(1, most), rig.join_seeded(2, most));
    rig.join_seeded(3, most);
    let share = 0.02 * rig.registry.player_health(SessionId(2)).unwrap().max;
    let content = Arc::clone(&rig.instance().sim.content);
    let npc = |path: &str| prefab_key(&format!("abilities/npc/shadowtitan/luna_{path}"));
    hits_for(&mut seed, 100.0);
    let mut plan = (**seed.plan.as_ref().unwrap()).clone();
    let always = Some(Condition::Always);
    plan.phases.as_mut().unwrap()[0] = vec![crate::mobs::BossWay {
        next: 5,
        condition: always,
        used: None,
    }];
    let sixth = plan.sequences.iter_mut().filter(|s| s.moves[0].slot >= 12);
    sixth.for_each(|s| s.moves[0].cooldown = Duration::from_secs(600));
    (seed.plan, seed.ai) = (Some(Arc::new(plan)), seed.ai.chasing_at(0.0));
    seed.tags.push(crate::mobs::NO_ROTATE_TAG.to_owned());
    let path = seed.prefab.as_ref().unwrap().path.clone();
    let view = rig
        .registry
        .spawn_mobs(SessionId(1), seed, 1, rig.t0)
        .unwrap()
        .mobs[0]
        .clone();
    let (her, feet, yaw) = (view.entity, view.position, view.yaw);
    let spot = |[aside, ahead]: [f32; 2]| {
        let [x, _, z] = cells::turned([aside, 0.0, ahead], yaw);
        [feet[0] + x, feet[2] + z]
    };
    for (session, at) in [(1, [0.0, 8.0]), (2, [60.0, -60.0]), (3, [-60.0, -60.0])] {
        let [x, z] = spot(at);
        rig.place(session, x, z);
    }
    // Alice steps under her 1.68 s into her explosion, so that its pillar's ticks on her leave
    // its burst out of her hit window. Bob goes 1 aside of the first meteor at its
    // birth; Carol kills her at a meteor's past 32 s.
    use WorldEvent as E;
    let meteor = npc("spawn_meteor_effect");
    let views = |seen: &[(u64, WorldEvent)], of: &str| -> Vec<(u64, AbilityEntityView)> {
        let views = seen.iter().filter_map(|(t, e)| match e {
            E::AbilityEntitySpawned(v) if v.prefab == of => Some((*t, (**v).clone())),
            _ => None,
        });
        views.collect()
    };
    let (mut seen, mut first, mut killed, mut began) = (Vec::new(), None, None, None);
    let (explode, mut held) = (npc("moonlight_pillar_explode_aoe_players"), Vec::new());
    for ms in (40..40_000).step_by(40) {
        let told = rig.tick(ms);
        if rig.view().sim.effects.on(her).any(|e| e.prefab == explode) {
            held.push(ms);
        }
        let told: Vec<(u64, WorldEvent)> =
            to(&told, 1).into_iter().map(|e| (ms, e.clone())).collect();
        let uses = |e: &(u64, WorldEvent)| matches!(e.1, E::MobAttack { mob, .. } if mob == her);
        began = began.or(told.iter().any(uses).then_some(ms));
        if began.is_some_and(|began| ms == began + 1_680) {
            let [x, z] = spot([0.0, 3.0]);
            rig.place(1, x, z);
        }
        let at = views(&told, &meteor).first().map(|(_, v)| v.position);
        if let (None, Some([x, _, z])) = (first, at) {
            first = at;
            // Clear of the fourth geyser (r 1.5) by his capsule (r 0.6): 2.06 from it.
            rig.place(2, x + 1.0, z - 0.5);
        } else if let (None, Some(_), true) = (killed, at, ms > 32_000) {
            let [x, z] = spot([0.0, 1.0]);
            rig.place(3, x, z);
            let mut blow = DamageInfo::DEFAULT;
            (blow.flat, blow.damage_type, killed) = (1_000_000_000_000, 0, Some(ms));
            let now = rig.at(ms);
            drop((rig.registry).strike(SessionId(3), Strike::Ability, Some(&blow), now, &|_| true));
        }
        seen.extend(told);
    }
    let told = log(&seen, 0);
    let times =
        |what: &str, who| -> Vec<u64> { logged(&told, what, who).iter().map(|e| e.0).collect() };
    let hurt = |who, amount: f64| {
        let hurt = logged(&told, "hurt", Some(who)).into_iter();
        hurt.filter(move |e| (e.4 - amount).abs() < 1e-3)
            .map(|e| e.0)
    };
    // Her explosion: its pillar for 3.25 s, its sword burst at her posed hilt hitting Alice for
    // 1 * PD, and her next use a phase 6 move.
    let uses = logged(&told, "used", Some(her));
    let begin = uses[0].0;
    assert!(uses[0].4 == 11.0 && (12.0..=14.0).contains(&uses[1].4) && uses[1].0 >= begin + 3_533);
    let pillar = times(&explode, Some(her));
    let lasted: Vec<u64> = (begin..begin + 3_280).step_by(40).collect();
    assert!(pillar.is_empty() && held == lasted, "{held:?}");
    let sword = logged(&told, &npc("moonlight_pillar_explode_explosion"), None);
    let state = content.keys.get(&path, "1h_transition_to_unarmed").unwrap();
    let into = Duration::from_millis(sword[0].0 - begin).as_secs_f32();
    let pose = state.pose("VFX_hilt", into).unwrap().position;
    let scale = content.prefabs.get(&path).unwrap().scale.unwrap();
    let posed = cells::turned(pose.map(|k| k * scale), yaw);
    let key = state.first("VFX_swordExplode").unwrap();
    assert!(sword.len() == 1 && (0.0..0.04).contains(&(into - key)));
    assert!((0..3).all(|k| (sword[0].3[k] - feet[k] - posed[k]).abs() < 1e-3));
    assert!(hurt(alice, 100.0).eq([sword[0].0 + 40]));
    // A meteor of hers every 4 s from 6.567 s, at a cell's centre on the floor 1 to 8 from her,
    // by its spawn's scatter.
    let spawner = content.prefabs.get(&npc("spawn_meteor")).unwrap();
    let Some(EffectDetail::Spawn(spawner)) = spawner.effect.as_ref().map(|e| &e.detail) else {
        panic!("no 0x11A");
    };
    let scatter = libretrv_content::tables::Scatter {
        radius: [1.0, 8.0],
        drops: true,
    };
    assert_eq!(spawner.scatter.as_deref(), Some(&scatter));
    let meteors = views(&seen, &meteor);
    let bursts = views(&seen, &npc("spawn_meteor_effect_explosion"));
    let dropped: Vec<u64> = meteors.iter().map(|m| m.0).collect();
    assert!((begin + 6_567..begin + 6_607).contains(&dropped[0]) && dropped.len() >= 7);
    let apart = |w: &[u64]| (3_960..=4_040).contains(&(w[1] - w[0]));
    assert!(dropped.windows(2).all(apart));
    for (_, m) in &meteors {
        let ([x, y, z], centred) = (m.position, |k: f32| k.fract().abs() == 0.5);
        let off = (x - feet[0]).hypot(z - feet[2]);
        assert!(m.caster == her && centred(x) && centred(z) && y == GROUND);
        assert!((1.0 - 0.71..=8.71).contains(&off), "{off}");
    }
    // Its burst, hers, where it stood 1 s on, its geyser in its spawn: Bob hit for 1.25 * PD + 10,
    // and its f31 of 70 wearing most the cell under it, by the exe's falloff.
    let (burst_at, burst) = &bursts[0];
    let carries = (burst.effects.iter()).any(|e| e.prefab == npc("spawn_meteor_effect_geyser"));
    assert!(burst.caster == her && burst.position == meteors[0].1.position && carries);
    assert!((dropped[0] + 1_000..dropped[0] + 1_120).contains(burst_at));
    assert_eq!(hurt(bob, 135.0).next(), Some(burst_at + 40));
    let worn = seen.iter().filter(|(t, _)| *t == burst_at + 40);
    let worn = worn.filter_map(|(_, e)| match *e {
        E::BlockDamaged {
            pos,
            amount,
            hitter,
            ..
        } if hitter == her => Some((amount, pos)),
        _ => None,
    });
    let [x, _, z] = burst.position.map(|k| k.floor() as i32);
    let under = BlockPos::new(x, GROUND as i32 - 1, z);
    assert!(
        worn.max()
            .is_some_and(|(most, at)| at == under && most <= 70)
    );
    // Bob holds her moonlight from 1 s after it, its hits hers and growing by 0.1 * PD.
    let light = npc("moonlight_pillar_aoe_players_effect");
    let lit = seen.iter().find_map(|(t, e)| match e {
        E::EffectAdded {
            holder,
            prefab,
            caster,
            ..
        } if *holder == bob && *prefab == light => Some((*t, *caster)),
        _ => None,
    });
    let after = |t: u64| (burst_at + 1_000..burst_at + 1_080).contains(&t);
    assert!(lit.is_some_and(|(t, by)| by == her && after(t)));
    let bitten = seen.iter().filter_map(|(_, e)| match e {
        E::PlayerHurt {
            victim,
            attacker,
            amount,
            form,
            ..
        } if *victim == bob => {
            let hers = matches!(form, HitForm::Effect { .. }) && *attacker == her;
            hers.then_some((amount - share) / 10.0)
        }
        _ => None,
    });
    let bitten: Vec<f64> = bitten.collect();
    let whole = bitten.iter().all(|n| n.fract() == 0.0);
    assert!(bitten[0] == 1.0 && whole && bitten.iter().any(|n| *n > 100.0));
    // The burst goes 24 s on, its geyser with it.
    let gone = times("gone", Some(burst.entity));
    assert!(gone.len() == 1 && (burst_at + 24_000..burst_at + 24_080).contains(&gone[0]));
    assert_eq!(times("removed", Some(burst.entity)), gone);
    // Killed at a meteor's birth: no more, and that meteor's burst is never born.
    let (killed, last) = (killed.unwrap(), &meteors.last().unwrap().1);
    assert!(times("mob gone", Some(her)).iter().any(|t| *t > killed));
    assert!(dropped.last() == Some(&killed) && bursts.last().unwrap().0 < killed);
    let fused = times("gone", Some(last.entity));
    let fuse = killed + 1_000..killed + 1_200;
    assert!(fused.len() == 1 && fuse.contains(&fused[0]), "{fused:?}");
}
