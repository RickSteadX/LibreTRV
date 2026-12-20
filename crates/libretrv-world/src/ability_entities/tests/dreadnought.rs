//! The install's Dreadnought (`TRV_INSTALL`).

use super::*;

/// A rig on the install's content `real`, the made-up `made` beside its prefabs.
fn titan_rig(real: WorldContent, made: Vec<Prefab>) -> Rig {
    Rig::with_content(Vec::new(), Vec::new(), |_| {
        let prefabs = Prefabs::from_prefabs(real.prefabs.iter().cloned().chain(made));
        real.with_prefabs(prefabs)
    })
}

/// A Dreadnought's salvo shields it from physical hits for 6 s, its 24 rockets leave its posed pods
/// and burst on Bob, and their fire pulses every 0.5 s until 60 s.
#[test]
fn dreadnought_salvo_shields_and_rockets_burn() {
    let Some(real) = installed() else { return };
    let typed = |path: &str, damage_type| {
        let mut blast = blast_with(path, 6.0, 1, MARK);
        blast.explosion.as_mut().unwrap().hit.hit.damage_type = damage_type;
        blast
    };
    let (physical, spell) = ("abilities/test/physical", "abilities/test/spell");
    let piercing = "abilities/test/piercing";
    let mut pierces = typed(piercing, 0);
    pierces.explosion.as_mut().unwrap().hit.hit.passes_shields = true;
    let made = [
        typed(physical, 0),
        typed(spell, 1),
        pierces,
        bare(MARK, 1.0),
    ];
    let mut rig = titan_rig(real, made.into());
    let (alice, bob) = (rig.join_seeded(1, most(1e6)), rig.join_seeded(2, most(1e6)));
    let content = Arc::clone(&rig.instance().sim.content);
    let npc = |path: &str| prefab_key(&format!("abilities/npc/shadowtitan/dreadnought_{path}"));
    let mut seed = titan_seed(&content, 5);
    seed.health = Some(seed.max_health * 0.7);
    hits_for(&mut seed, 10.0);
    draw_only(&mut seed, Some(7));
    let spawned = rig.registry.spawn_mobs(SessionId(1), seed, 1, rig.t0);
    let titan = spawned.unwrap().mobs[0].clone();
    let (feet, yaw, id) = (titan.position, titan.yaw, titan.entity);
    let off = |ahead: f32| [feet[0] + ahead * yaw.sin(), feet[2] + ahead * yaw.cos()];
    let ([ax, az], [bx, bz]) = (off(4.0), off(-60.0));
    rig.place(1, ax, az);
    rig.place(2, bx, bz);
    let salvoes = |told: &[Outgoing]| {
        let mut events = to(told, 1).into_iter();
        events.any(|e| matches!(e, WorldEvent::MobAttack { mob, slot: 0, .. } if *mob == id))
    };
    let at = (40..6_000).step_by(40).find(|&ms| salvoes(&rig.tick(ms)));
    let (at, mut seen) = (at.expect("a salvo"), Vec::new());
    let (spawn, area) = (npc("immunity_medium_spawn"), npc("salvo_effect_area"));
    let (mut areas, mut fire) = (Vec::new(), None);
    for ms in (at + 40..at + 14_000).step_by(40) {
        let blast = |path| EntitySpawn::new(path, feet, alice);
        let by_hand = |instance: &mut Instance, now| {
            instance.apply_effect((id, id, None), &spawn, Via::Hit, now)
        };
        let mut told = Vec::new();
        match ms - at {
            280 => rig.instance().sim.dice = Dice::landing_at(0.75),
            1_000 | 6_480 => drop(rig.spawn(blast(physical), ms)),
            1_040 => drop(rig.spawn(blast(spell), ms)),
            5_280 => told = rig.outside(ms, by_hand),
            10_800 => {
                rig.instance().sim.dice = Dice::landing_at(0.75);
                told = rig.outside(ms, by_hand);
            }
            11_000 => {
                let classed = DamageInfo {
                    flat: 300,
                    damage_type: 4,
                    ..DamageInfo::DEFAULT
                };
                let strike = Strike::Ability;
                let (session, now) = (SessionId(1), rig.at(ms));
                let struck = rig
                    .registry
                    .strike(session, strike, Some(&classed), now, &|_| true);
                told = struck.unwrap().events;
            }
            11_040 => drop(rig.spawn(blast(piercing), ms)),
            _ => {}
        }
        told.extend(rig.tick(ms));
        let events = to(&told, 1).into_iter().cloned();
        seen.extend(events.map(|event| (ms - at, event)));
        let landed = born(&told).into_iter().filter(|view| view.prefab == area);
        areas.extend(landed.map(|view| (ms, view.entity, view.position)));
        if areas.len() < 24 || fire.is_some() {
            continue;
        }
        // Bob 2 off a fire of the last tick, as far from the others as he may stand.
        let gap = |[x, z]: [f32; 2], other: [f32; 3]| (x - other[0]).hypot(z - other[2]);
        let last = areas.iter().filter(|fired| fired.0 == ms);
        let spots = last.flat_map(|&(_, fired, [x, _, z])| {
            let around = (0..16u8).map(|n| f32::from(n) * TAU / 16.0);
            around.map(move |turn| (fired, [x + 2.0 * turn.sin(), z + 2.0 * turn.cos()]))
        });
        let room = |(fired, spot): &(EntityId, [f32; 2])| {
            let others = areas.iter().filter(|other| other.1 != *fired);
            let gaps = others.map(|other| gap(*spot, other.2));
            gaps.fold(f32::MAX, f32::min)
        };
        let best = spots.max_by(|a, b| room(a).total_cmp(&room(b))).unwrap();
        assert!(room(&best) > 4.0, "{areas:?}");
        rig.place(2, best.1[0], best.1[1]);
        fire = Some((ms - at, best.0));
    }
    let tick = |ms: u64| seen.iter().filter(move |seen| seen.0 == ms);
    let tick = |ms: u64| tick(ms).map(|seen| &seen.1);
    // Its shields: physical at its key, gone in the first tick past 6 s on (so its spawn's copy
    // held); by hand, none 5 s on and one 10.5 s on, physical by the same dice.
    let shields = [
        npc("immunity_medium_physical"),
        npc("immunity_medium_spell"),
    ];
    let shielded = |(ms, event): &(u64, WorldEvent)| match event {
        WorldEvent::EffectAdded { effect, prefab, .. } if shields.contains(prefab) => {
            Some((*ms, *effect, prefab.clone()))
        }
        _ => None,
    };
    let added: Vec<(u64, EntityId, String)> = seen.iter().filter_map(shielded).collect();
    let starts: Vec<u64> = added.iter().map(|add| add.0).collect();
    let shield = added[0].1;
    assert!(starts == [280, 10_800] && added.iter().all(|add| add.2 == shields[0]));
    let ends =
        |e: &WorldEvent| matches!(e, WorldEvent::EffectRemoved { effect, .. } if *effect == shield);
    let removed = (6_240..=6_400).find(|&ms| tick(ms).any(ends));
    assert_eq!(removed, Some(6_320));
    let cooled = |(ms, e): &(u64, WorldEvent)| match e {
        WorldEvent::MobCooled {
            mob,
            path,
            effect: true,
            ..
        } if *mob == id => Some((*ms, path.clone())),
        _ => None,
    };
    let cooled: Vec<(u64, String)> = seen.iter().filter_map(cooled).collect();
    assert_eq!(cooled, [(10_280, spawn.clone())]);
    // Alice's physical blast under the first and her type-4 strike under the second take
    // nothing and show the shield, the blast marking it; her spell blast and her f24 one take what
    // her physical one takes after the shield.
    let shows = |e: &WorldEvent, shield: EntityId| match e {
        WorldEvent::DamageModified { holder, effect } => *holder == id && *effect == shield,
        _ => false,
    };
    let mark = prefab_key(MARK);
    let marks = |e: &WorldEvent| match e {
        WorldEvent::EffectAdded { holder, prefab, .. } => *holder == id && *prefab == mark,
        _ => false,
    };
    let nothing =
        |e: &WorldEvent| matches!(e, WorldEvent::NothingDealt { target, .. } if *target == id);
    let took = |ms: u64| {
        tick(ms).find_map(|e| match e {
            WorldEvent::MobHit { mob, amount, .. } if *mob == id => Some(*amount),
            _ => None,
        })
    };
    for (cut, (_, shield, _)) in [1_040, 11_000].into_iter().zip(&added) {
        assert_eq!(tick(cut).filter(|e| shows(e, *shield)).count(), 1);
        assert!(tick(cut).any(nothing) && took(cut).is_none());
    }
    assert!(tick(1_040).any(marks));
    let full = took(6_520).unwrap();
    assert!(full > 0.0 && took(1_080) == Some(full) && took(11_080) == Some(full));
    // 24 rockets, each at its key's tick, from the pod its spawner names posed then.
    let creature = content.prefabs.get("npc/shadowtitan/dreadnought").unwrap();
    let timed = content.prefabs.get(&npc("salvo")).unwrap().timed.clone();
    let timed = timed.unwrap();
    let times = content.keys.get(&creature.path, &timed.begin).unwrap();
    let pod = |key: &str| {
        let mut keys = creature.text_keys.iter();
        let entry = keys.find(|entry| entry.key.eq_ignore_ascii_case(key))?;
        match &content.prefabs.get(&entry.effect)?.effect.as_ref()?.detail {
            EffectDetail::Spawn(spawn) if spawn.throw.is_some() => spawn.bone.clone(),
            _ => None,
        }
    };
    let keys = (0..256).filter_map(|n| times.nth(n));
    let keys = keys.take_while(|(t, _)| f64::from(*t) < timed.lasts());
    let pods: Vec<(f32, String)> = keys.filter_map(|(t, key)| Some((t, pod(key)?))).collect();
    let rocket = npc("salvo_effect_projectile");
    let rockets = seen.iter().filter_map(|(ms, e)| match e {
        WorldEvent::AbilityEntitySpawned(view) if view.prefab == rocket && *ms < 6_000 => {
            Some((*ms, view.entity, view.position))
        }
        _ => None,
    });
    let mut rockets: Vec<(u64, EntityId, [f32; 3])> = rockets.collect();
    rockets.sort_unstable_by_key(|&(ms, rocket, _)| (ms, rocket));
    assert_eq!((rockets.len(), pods.len()), (24, 24));
    for ((ms, _, from), (key, pod)) in rockets.iter().zip(&pods) {
        let elapsed = *ms as f32 / 1_000.0;
        assert!((0.0..0.041).contains(&(elapsed - key)), "{elapsed} {key}");
        let posed = times.pose(pod, elapsed).unwrap().position;
        let posed = cells::turned(posed.map(|axis| axis * 0.9), yaw);
        let near = (0..3).all(|k| (from[k] - feet[k] - posed[k]).abs() < 1e-2);
        assert!(near, "{pod} at {elapsed}");
    }
    // Bob takes the burst a tick after the fire lands, then its pulse on each tick past every 0.5 s
    // from the last (none caught up).
    let (landed, fired) = fire.expect("24 fires");
    let damage = |hit: &DamageInfo| hit.flat as f64 + f64::from(hit.factor) * 10.0;
    let burst = content.prefabs.get(&npc("salvo_effect_explosion")).unwrap();
    let burst = damage(&burst.explosion.as_deref().unwrap().hit.hit);
    let pulse = content.prefabs.get(&npc("salvo_effect_damage")).unwrap();
    let Some(EffectDetail::Damage(pulse)) = pulse.effect.as_ref().map(|e| &e.detail) else {
        panic!("the fire's damage");
    };
    let pulse = damage(&pulse.start.hit);
    let hurts = |(ms, e): &(u64, WorldEvent)| match e {
        WorldEvent::PlayerHurt {
            victim,
            form,
            amount,
            ..
        } if *victim == bob => Some((*ms, matches!(form, HitForm::Effect { .. }), *amount)),
        _ => None,
    };
    let hurt: Vec<(u64, bool, f64)> = seen.iter().filter_map(hurts).collect();
    let cut = |expected: f64, amount: f64| (-1e-3..1.0).contains(&(expected - amount));
    let (first, pulses) = (hurt[0], &hurt[1..]);
    assert!(
        first.0 == landed + 40 && !first.1 && cut(burst, first.2),
        "{hurt:?}"
    );
    assert!(pulses.len() >= 9 && pulses.iter().all(|hit| hit.1 && cut(pulse, hit.2)));
    let times = std::iter::once(landed).chain(pulses.iter().map(|hit| hit.0));
    let times: Vec<u64> = times.collect();
    assert!(times.windows(2).all(|w| w[1] - w[0] == 520), "{hurt:?}");
    // The fire goes in the first tick past 60 s.
    rig.place(2, bx, bz);
    let mut later = Vec::new();
    run(&mut rig, at + 14_000..at + landed + 60_080, &mut later);
    let gone = later.iter().find(|(_, e)| match e {
        WorldEvent::AbilityEntityGone { entity, .. } => *entity == fired,
        _ => false,
    });
    assert_eq!(gone.map(|(ms, _)| ms - at - landed), Some(60_040));
}

/// A Dreadnought's stomp, skewer and blast hit from its posed bones (103-463 capture: one
/// wedge hit of its blast).
#[test]
fn dreadnought_stomps_skewers_and_blasts() {
    let Some(real) = installed() else { return };
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    let players: Vec<EntityId> = (1..=3).map(|n| rig.join_seeded(n, most(1e6))).collect();
    let content = Arc::clone(&rig.instance().sim.content);
    let npc = |path: &str| prefab_key(&format!("abilities/npc/shadowtitan/dreadnought_{path}"));
    let creature = content.prefabs.get("npc/shadowtitan/dreadnought").unwrap();
    let state = |used: &str| {
        let timed = content.prefabs.get(&npc(used)).unwrap().timed.as_deref();
        content
            .keys
            .get(&creature.path, &timed.unwrap().begin)
            .unwrap()
    };
    let shaped = |path: &str| match &content.prefabs.get(&npc(path)).unwrap().effect {
        Some(effect) => match &effect.detail {
            EffectDetail::ShapedHit(shaped) => shaped.as_ref().clone(),
            _ => panic!("{path}"),
        },
        None => panic!("{path}"),
    };
    // Whether `amount` is the hit of the shaped hit at `path`, PD 10, within a point.
    let deals = |path: &str, amount: f64| {
        let hit = shaped(path).hit.hit;
        (-1e-3..1.0).contains(&(hit.flat as f64 + f64::from(hit.factor) * 10.0 - amount))
    };
    let off = |feet: [f32; 3], yaw: f32, [aside, ahead]: [f32; 2]| {
        let [x, _, z] = cells::turned([aside, 0.0, ahead], yaw);
        [feet[0] + x, feet[2] + z]
    };
    // A Dreadnought at `health` drawing sequence `drawn` alone from `ms`, the players at `spots`
    // (aside, ahead) from it: it, where it stood at the end and Alice's events from its draw.
    let mut ms = 0;
    let mut fight = |rig: &mut Rig, (health, drawn), spots: &[[f32; 2]]| {
        let mut seed = titan_seed(&content, 5);
        seed.health = Some(seed.max_health * health);
        hits_for(&mut seed, 10.0);
        draw_only(&mut seed, Some(drawn));
        let spawned = rig.registry.spawn_mobs(SessionId(1), seed, 1, rig.at(ms));
        let titan = spawned.unwrap().mobs[0].clone();
        for (n, spot) in (1..).zip(spots) {
            let [x, z] = off(titan.position, titan.yaw, *spot);
            rig.place(n, x, z);
        }
        let draws = |told: &[Outgoing]| {
            let mut events = to(told, 1).into_iter();
            events.any(|e| matches!(e, WorldEvent::MobAttack { mob, .. } if *mob == titan.entity))
        };
        let mut span = (ms + 40..ms + 8_000).step_by(40);
        let (at, mut seen) = (span.find(|&t| draws(&rig.tick(t))).unwrap(), Vec::new());
        run(rig, at + 40..at + 6_000, &mut seen);
        ms = at + 6_000;
        let stood = rig.view().sim.at(titan.entity, rig.at(ms)).unwrap();
        rig.registry.despawn_mobs(SessionId(1), rig.at(ms)).unwrap();
        let seen: Vec<(u64, WorldEvent)> = seen.into_iter().map(|(t, e)| (t - at, e)).collect();
        (titan, stood, seen)
    };
    let hurt = |seen: &[(u64, WorldEvent)], who: EntityId| -> Vec<(u64, f64, Option<[f32; 3]>)> {
        let hurts = seen.iter().filter_map(|(t, e)| match e {
            WorldEvent::PlayerHurt {
                victim,
                amount,
                form: crate::combat::HitForm::Direct,
                push,
                ..
            } if *victim == who => Some((*t, *amount, *push)),
            _ => None,
        });
        hurts.collect()
    };
    // The tick from the draw that a key of `used` fires in, and how far in it is then.
    let key = |used: &str, event: &str| {
        let at = state(used).first(event).unwrap();
        let fires = |t: &u64| at <= Duration::from_millis(*t).as_secs_f32();
        let tick = (40..).step_by(40).find(fires).unwrap();
        (tick, Duration::from_millis(tick).as_secs_f32())
    };
    // The stomp: Bob 3 and Carol 7 out from the foot it stamps, on its far side from Alice.
    let (struck, stamp) = key("stomp", "VFX_stomp_FL");
    let foot = state("stomp").pose("AP_foot_FL", stamp).unwrap().position;
    let ([fx, _, fz], out) = (foot.map(|axis| axis * 0.9), foot[0].signum());
    let bob = [fx + 3.0 * out, fz];
    let spots = [[0.0, 4.6], bob, [bob[0] + 4.0 * out, fz]];
    let (titan, [x, _, z], seen) = fight(&mut rig, (0.9, 3), &spots);
    let stomp = |hit: &[(u64, f64, Option<[f32; 3]>)]| {
        hit.len() == 1 && hit[0].0 == struck && deals("stomp_effect_aoe_damage", hit[0].1)
    };
    let [alice, bob_hit] = [hurt(&seen, players[0]), hurt(&seen, players[1])];
    assert!(stomp(&alice) && stomp(&bob_hit) && hurt(&seen, players[2]).is_empty());
    let [bx, bz] = off(titan.position, titan.yaw, bob);
    let (away, push) = ([bx - x, bz - z], bob_hit[0].2.unwrap());
    let along = (away[0] * push[0] + away[1] * push[2]) / away[0].hypot(away[1]);
    assert!((along - push[0].hypot(push[2])).abs() < 1e-3, "{push:?}");
    // The skewer, and its wedge on the yaw alone against Alice's body.
    let (titan, stood, seen) = fight(&mut rig, (0.5, 10), &[[0.0, 4.5], [0.0, -60.0]]);
    let ((stab, into), alice) = (key("skewer", "VFX_skewer"), hurt(&seen, players[0]));
    let once = alice.len() == 1 && alice[0].0 == stab;
    assert!(once && deals("skewer_effect_damage", alice[0].1));
    let finder = shaped("skewer_effect_damage").finder;
    let (bone, offset, shape) = (finder.bone, finder.offset, finder.shape.unwrap());
    let pose = state("skewer").pose(&bone.unwrap(), into).unwrap();
    let [ax, az] = off(titan.position, titan.yaw, [0.0, 4.5]);
    let body = ([ax, GROUND + 0.6, az], [ax, GROUND + 0.9, az]);
    let meets = |turn| {
        let offset = crate::combat::rotate(turn, offset);
        let at = [0, 1, 2].map(|k| pose.position[k] * 0.9 + offset[k]);
        let sweep = crate::combat::Sweep::new([crate::combat::Anchor { at, turn }]);
        let (on_bone, sweep) = (true, sweep.map(Arc::new));
        let reach = MeleeReach {
            shape,
            on_bone,
            sweep,
        };
        reach.reaches_capsule(stood, Some(titan.yaw), body, Capsule::PLAYER.radius)
    };
    assert!(meets(pose.orientation) && !meets([0.0, 0.0, 0.0, 1.0]));
    // The blast: its splitter told for two ticks at its key, and one of its wedges on
    // Alice.
    let (titan, _, seen) = fight(&mut rig, (0.7, 6), &[[0.0, 3.0], [0.0, -60.0]]);
    let ((shot, _), splitter) = (key("blast", "VFX_blast"), npc("blast_effect_splitter"));
    let on = |e: &WorldEvent| match e {
        WorldEvent::EffectAdded {
            effect,
            holder,
            prefab,
            ..
        } => (*holder == titan.entity && *prefab == splitter).then_some(*effect),
        _ => None,
    };
    let (told, effect) = seen.iter().find_map(|(t, e)| Some((*t, on(e)?))).unwrap();
    let off = |e: &WorldEvent| matches!(e, WorldEvent::EffectRemoved { effect: gone, .. } if *gone == effect);
    let gone = seen.iter().find(|(_, e)| off(e)).map(|seen| seen.0);
    assert_eq!((told, gone), (shot, Some(shot + 80)));
    let alice = hurt(&seen, players[0]);
    let blast = |hit: &(u64, f64, _)| hit.0 == shot && deals("blast_effect_aoe_damage_l", hit.1);
    assert!(alice.len() == 1 && alice.iter().all(blast));
}

/// A Dreadnought's autocannon cone sweeps across Alice from its posed gun, and its incinerate hits
/// at every other key and sets four burns 15 out for 30 s.
#[test]
fn dreadnought_autocannon_and_incinerate() {
    let Some(real) = installed() else { return };
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    let players: Vec<EntityId> = (1..=2).map(|n| rig.join_seeded(n, most(1e6))).collect();
    let content = Arc::clone(&rig.instance().sim.content);
    let npc = |path: &str| prefab_key(&format!("abilities/npc/shadowtitan/dreadnought_{path}"));
    let creature = content.prefabs.get("npc/shadowtitan/dreadnought").unwrap();
    let state = |used: &str| {
        let timed = content.prefabs.get(&npc(used)).unwrap().timed.as_deref();
        content
            .keys
            .get(&creature.path, &timed.unwrap().begin)
            .unwrap()
    };
    let effect = |path: &str| {
        content
            .prefabs
            .get(&npc(path))
            .and_then(|p| p.effect.clone())
    };
    // Whether `amount` is the start hit of the damage at `path`, PD 10, within a point.
    let deals = |path: &str, amount: f64| match effect(path).unwrap().detail {
        EffectDetail::Damage(damage) => {
            let hit = damage.start.hit;
            (-1e-3..1.0).contains(&(hit.flat as f64 + f64::from(hit.factor) * 10.0 - amount))
        }
        _ => false,
    };
    let off = |feet: [f32; 3], yaw: f32, [aside, ahead]: [f32; 2]| {
        let [x, _, z] = cells::turned([aside, 0.0, ahead], yaw);
        [feet[0] + x, feet[2] + z]
    };
    type Seen = Vec<(u64, Vec<WorldEvent>, ([f32; 3], f32))>;
    // A Dreadnought at `health` drawing sequence `drawn` alone from `ms`. Alice is at `alice`
    // (aside, ahead) from it, and Bob at `bob` from where it stands at its draw. Returns it and,
    // each tick from its draw for `span` ms, the events to Alice and where it stands and faces.
    let mut ms = 0;
    let mut fight = |rig: &mut Rig, (health, drawn), [alice, bob]: [[f32; 2]; 2], span| {
        let mut seed = titan_seed(&content, 5);
        seed.health = Some(seed.max_health * health);
        hits_for(&mut seed, 10.0);
        draw_only(&mut seed, Some(drawn));
        let spawned = rig.registry.spawn_mobs(SessionId(1), seed, 1, rig.at(ms));
        let titan = spawned.unwrap().mobs[0].clone();
        let [x, z] = off(titan.position, titan.yaw, alice);
        rig.place(1, x, z);
        let [x, z] = off(titan.position, titan.yaw, [0.0, -60.0]);
        rig.place(2, x, z);
        let draws = |told: &[Outgoing]| {
            let mut events = to(told, 1).into_iter();
            events.any(|e| matches!(e, WorldEvent::MobAttack { mob, .. } if *mob == titan.entity))
        };
        let mut span_to_draw = (ms + 40..ms + 8_000).step_by(40);
        let at = span_to_draw.find(|&t| draws(&rig.tick(t))).unwrap();
        let stands = |rig: &Rig, t| {
            let sim = &rig.view().sim;
            let id = titan.entity;
            (sim.at(id, rig.at(t)).unwrap(), sim.yaw(id).unwrap())
        };
        let (feet, yaw) = stands(rig, at);
        let [x, z] = off(feet, yaw, bob);
        rig.place(2, x, z);
        let mut seen: Seen = Vec::new();
        for t in (at + 40..at + span).step_by(40) {
            let told = to(&rig.tick(t), 1).into_iter().cloned().collect();
            seen.push((t - at, told, stands(rig, t)));
        }
        ms = at + span;
        rig.registry.despawn_mobs(SessionId(1), rig.at(ms)).unwrap();
        (titan, seen)
    };
    let hurt = |seen: &Seen, who: EntityId| -> Vec<(u64, f64)> {
        let hurts = seen.iter().flat_map(|(t, told, _)| {
            told.iter().filter_map(move |e| match e {
                WorldEvent::PlayerHurt { victim, amount, .. } if *victim == who => {
                    Some((*t, *amount))
                }
                _ => None,
            })
        });
        hurts.collect()
    };
    // The tick from the draw that each key `event` of `used` fires in.
    let keys = |used: &str, event: &str| -> Vec<u64> {
        let times = state(used);
        let keys = (0..256).filter_map(|n| times.nth(n));
        let keys = keys.filter(|(_, key)| key.eq_ignore_ascii_case(event));
        keys.map(|(at, _)| {
            let fires = |t: &u64| at <= Duration::from_millis(*t).as_secs_f32();
            (40..).step_by(40).find(fires).unwrap()
        })
        .collect()
    };
    // The autocannon: Alice hit by every other copy, 0.32 s apart, while its cone sweeps across
    // her, after its key and before its end. Not pinned: the gun's offset, in world axes.
    let (_, seen) = fight(&mut rig, (0.9, 4), [[0.0, 8.0], [-8.0, 0.0]], 7_400);
    let fired = keys("autocannon", "VFX_autocannon")[0];
    let lasts = effect("autocannon_effect_spawn_aoe").unwrap().base.duration;
    let lasts = fired + u64::try_from(Duration::from_secs_f32(lasts).as_millis()).unwrap();
    let alice = hurt(&seen, players[0]);
    let hit: Vec<u64> = alice.iter().map(|hurt| hurt.0).collect();
    let (first, last) = (hit[0], hit[hit.len() - 1]);
    assert!(
        hit.len() >= 2 && fired < first && last + 80 < lasts,
        "{hit:?}"
    );
    assert!(hit.windows(2).all(|w| w[1] - w[0] == 320), "{hit:?}");
    let shot = |hurt: &(u64, f64)| deals("autocannon_effect_aoe_damage", hurt.1);
    assert!(alice.iter().all(shot) && hurt(&seen, players[1]).is_empty());
    // The incinerate: a hit at every other key, then four patches on an arc 15 out, each gone 30 s
    // on.
    let (_, seen) = fight(&mut rig, (0.5, 11), [[0.0, 6.0], [0.0, -60.0]], 33_600);
    let used = content
        .prefabs
        .get(&npc("incinerate"))
        .unwrap()
        .timed
        .as_ref();
    let used = Duration::from_secs_f64(used.unwrap().length).as_millis();
    let alice = hurt(&seen, players[0]);
    let alice = alice.iter().filter(|hurt| u128::from(hurt.0) < used);
    let flame = |hurt: &&(u64, f64)| deals("incinerate_effect_aoe_damage", hurt.1);
    assert!(alice.clone().all(|hurt| flame(&hurt)));
    let flames = keys("incinerate", "VFX_incinerate");
    let landed: Vec<u64> = flames.into_iter().step_by(2).collect();
    assert_eq!(alice.map(|hurt| hurt.0).collect::<Vec<_>>(), landed);
    let (burnt, patch) = (
        keys("incinerate", "VFX_burn")[0],
        npc("incinerate_effect_burn_target"),
    );
    let (_, told, (feet, yaw)) = seen.iter().find(|seen| seen.0 == burnt).unwrap();
    let gone: BTreeMap<EntityId, u64> = (seen.iter())
        .flat_map(|(t, told, _)| told.iter().map(move |e| (t, e)))
        .filter_map(|(t, e)| match e {
            WorldEvent::AbilityEntityGone { entity, .. } => Some((*entity, *t)),
            _ => None,
        })
        .collect();
    let mut angles = Vec::new();
    for e in told {
        let WorldEvent::AbilityEntitySpawned(view) = e else {
            continue;
        };
        let [dx, dy, dz] = [0, 1, 2].map(|k| view.position[k] - feet[k]);
        let out = (dx.hypot(dz) - 15.0).abs() < 1e-3 && dy.abs() < 1e-3;
        assert!(view.prefab == patch && out && gone.get(&view.entity) == Some(&(burnt + 30_040)));
        angles.push((dx.atan2(dz) - yaw).to_degrees());
    }
    let arc = [-22.5, -7.5, 7.5, 22.5];
    assert!(
        angles.len() == 4 && angles.iter().zip(arc).all(|(a, b)| (a - b).abs() < 1e-2),
        "{angles:?}"
    );
}

/// A Dreadnought's World Ender rings its moved mark and kills Bob through a 0x106
/// shield; an unmarked one finds a mark on its box's edge; the Daughter's backslash kills Carol.
#[test]
fn dreadnought_world_ender_hits_its_mark() {
    let Some(real) = installed() else { return };
    let mut shield = shield();
    shield.effect.as_mut().unwrap().base.duration = 60.0;
    let mut rig = titan_rig(real, vec![shield]);
    let alice = rig.join_seeded(1, most(1e6));
    let (bob, carol) = (rig.join_seeded(2, most(2e3)), rig.join_seeded(3, most(2e3)));
    let content = Arc::clone(&rig.instance().sim.content);
    // Whether an event names the stationary target that goes with `titan`, its id read from the
    // instance alone.
    let names_mark = |rig: &Rig, titan| {
        let mut marks = rig.view().sim.ents.marker.iter();
        let mark = marks.find(|(_, on)| **on == Marked::Mob(titan));
        let mark = mark.map(|(id, _)| format!("{id:?}"));
        move |e: &WorldEvent| {
            mark.as_ref()
                .is_some_and(|id| format!("{e:?}").contains(id.as_str()))
        }
    };
    // Floor `floor`'s Titan at 30 % using its slot `slot` alone, PD 10, born at `ms` beside the
    // first of `by`'s players. The mobs before it are gone. It is marked at its birth spot or
    // not, no one told of its mark. Its marks are then put at `marks` (aside, up, ahead) from it
    // if any, and `by` at (aside, ahead) from it. Returns it, its first draw and what it drew
    // within 8 s.
    let titan = |rig: &mut Rig,
                 (floor, slot): (usize, u8),
                 (marked, marks): (bool, &[[f32; 3]]),
                 ms,
                 by: &[(u64, [f32; 2])]| {
        let mut seed = titan_seed(&content, floor);
        seed.health = Some(seed.max_health * 0.3);
        hits_for(&mut seed, 10.0);
        let mut plan = (**seed.plan.as_ref().unwrap()).clone();
        for sequence in &mut plan.sequences {
            let alone = u32::from(sequence.moves[0].slot == slot);
            (sequence.weight, sequence.condition) = (alone, None);
        }
        (seed.plan, seed.marked) = (Some(Arc::new(plan)), marked);
        let (session, now) = (SessionId(by[0].0), rig.at(ms));
        rig.registry.despawn_mobs(session, now).unwrap();
        let spawned = rig.registry.spawn_mobs(session, seed, 1, now).unwrap();
        let (view, mut seen) = (spawned.mobs[0].clone(), Vec::new());
        let names = names_mark(rig, view.entity);
        assert!(!spawned.events.iter().any(|out| names(&out.event)));
        let sim = &rig.view().sim;
        let mut held = sim.ents.marker.iter();
        let mark = held.find(|(_, on)| **on == Marked::Mob(view.entity));
        let mark = mark.and_then(|(id, _)| sim.at(*id, now));
        assert_eq!(mark, marked.then_some(view.position));
        let at = |[aside, up, ahead]: [f32; 3]| {
            let [x, _, z] = cells::turned([aside, 0.0, ahead], view.yaw);
            [0, 1, 2].map(|k| view.position[k] + [x, up, z][k])
        };
        if !marks.is_empty() {
            rig.outside(ms, |instance, _| {
                instance.sim.unmark(Marked::Mob(view.entity));
                for &spot in marks {
                    instance.sim.mark(at(spot), Marked::Mob(view.entity));
                }
            });
        }
        for &(session, [aside, ahead]) in by {
            let [x, _, z] = cells::turned([aside, 0.0, ahead], view.yaw);
            rig.place(session, view.position[0] + x, view.position[2] + z);
        }
        run(rig, ms + 40..ms + 8_000, &mut seen);
        let at = logged(&log(&seen, ms), "used", Some(view.entity))[0].0 + ms;
        (view, at, seen)
    };
    rig.outside(0, |instance, now| {
        instance.apply_effect((bob, bob, None), SHIELD, Via::Hit, now)
    });
    let near = [(1, [0.0, 4.0]), (2, [25.0, 0.0]), (3, [-33.0, 0.0])];
    let moved = [[0.0, 0.0, 8.0]];
    let (dreadnought, at, mut seen) = titan(&mut rig, (5, 9), (true, &moved), 0, &near);
    let [x, _, z] = cells::turned(moved[0], dreadnought.yaw);
    let mark = [0, 1, 2].map(|k| dreadnought.position[k] + [x, 0.0, z][k]);
    let names = names_mark(&rig, dreadnought.entity);
    run(&mut rig, 8_000..at + 14_400, &mut seen);
    assert!(!seen.iter().any(|(_, e)| names(e)));
    // Its `Target` entries at rest and heading 0, whichever way it faces.
    let entries = ["worldender_effect_vfx", "worldender_projectile"];
    let entries = entries.map(|path| npc(&format!("dreadnought_{path}")));
    let rests = |e: &WorldEvent| match e {
        WorldEvent::AbilityEntitySpawned(view) if entries.contains(&view.prefab) => {
            Some(view.yaw == Some(0.0) && view.velocity.is_none_or(|v| v == [0.0; 3]))
        }
        _ => None,
    };
    let rests: Vec<bool> = seen.iter().filter_map(|(_, e)| rests(e)).collect();
    assert_eq!(rests, [true, true]);
    let seen = log(&seen, at);
    let born = |path: &str| logged(&seen, &npc(path), None);
    let gone = |id| logged(&seen, "gone", Some(id)).first().map(|gone| gone.0);
    // The reticle at the mark from its key, never removed.
    let [&(shown, _, reticle, spot, _)] = born("dreadnought_worldender_effect_vfx")[..] else {
        panic!("{seen:?}")
    };
    assert!((1_667..1_707).contains(&shown) && spot == mark);
    assert_eq!(gone(reticle), None);
    // The delay told on the Titan for 1 s, the ring born with it and gone 10 s on, which hits
    // Alice for 8 * PD each 0.5 s (the install's 8).
    let pulse = 80.0;
    let delay = npc("dreadnought_worldender_projectile_delay");
    let [&(added, ..)] = logged(&seen, &delay, Some(dreadnought.entity))[..] else {
        panic!("{seen:?}")
    };
    let removed = logged(&seen, "removed", Some(dreadnought.entity));
    assert!((3_600..3_640).contains(&added) && removed[0].0 == added + 1_000);
    let [&(ringed, _, ring, ..)] = born("dreadnought_worldender_aoe_area")[..] else {
        panic!("{seen:?}")
    };
    assert!(ringed == added && gone(ring) == Some(added + 10_040));
    let hurt = logged(&seen, "hurt", Some(alice));
    let burns: Vec<u64> = (hurt.iter())
        .filter_map(|e| (pulse - e.4).abs().lt(&1.0).then_some(e.0))
        .collect();
    assert!(burns.len() >= 19 && burns.iter().all(|&burn| burn < added + 10_040));
    let mut gaps = burns.windows(2).map(|w| w[1] - w[0]);
    assert!(gaps.all(|gap| (480..=520).contains(&gap)));
    // The bomb 19 over the mark as the delay ends; its blast kills Bob, his one hit.
    let [&(dropped, _, _, bomb, _)] = born("dreadnought_worldender_projectile")[..] else {
        panic!("{seen:?}")
    };
    assert!(dropped == added + 1_000 && bomb == [mark[0], mark[1] + 19.0, mark[2]]);
    let fell = |seen, who| {
        [
            logged(seen, "hurt", Some(who)),
            logged(seen, "died", Some(who)),
        ]
    };
    let fell = |seen, who| fell(seen, who).map(|entries| entries.len());
    let died = logged(&seen, "died", Some(bob))[0].0;
    assert!(fell(&seen, bob) == [1, 1] && (dropped + 1_600..dropped + 1_800).contains(&died));
    // Once it is gone, an unmarked one finds the mark on its box's edge, 1 over its feet, and not
    // the one 1.5 over them, nor its mark.
    let edges = [[0.0, 1.5, 0.0], [0.0, 1.0, 0.0]];
    let (later, _, seen) = titan(&mut rig, (5, 9), (false, &edges), at + 14_400, &near[..1]);
    let [x, y, z] = later.position;
    let seen = log(&seen, 0);
    let reticles = logged(&seen, &npc("dreadnought_worldender_effect_vfx"), None);
    let spots: Vec<[f32; 3]> = reticles.iter().map(|reticle| reticle.3).collect();
    assert_eq!(spots, [[x, y + 1.0, z]]);
    // The Daughter's backslash, 200 % of the most health with f24, kills Carol from whole.
    let daughter = content.prefabs.get("npc/shadowtitan/luna").unwrap();
    let backslash = npc("luna_sword_backslash");
    let swing = content.swings.get(&daughter.path, &backslash).unwrap();
    let pose = swing.at(swing.hit_windows()[0].0).unwrap().position;
    let scale = daughter.scale.unwrap_or(1.0);
    let carol_at = [(3, [pose[0] * scale, pose[2] * scale])];
    let (_, _, last) = titan(&mut rig, (6, 9), (false, &[]), at + 30_000, &carol_at);
    assert_eq!(fell(&log(&last, 0), carol), [1, 1]);
}

/// A Dreadnought leaps the high arc onto its mark at its `leap` event, hits Bob
/// for 6 * PD, leaves Dave at 1 by his death save, and rises in place with its target dead.
#[test]
fn dreadnought_leaps_and_slams() {
    let Some(real) = installed() else { return };
    let lethal = "abilities/test/lethal";
    let mut blast = blast_with(lethal, 1.0, 1, "");
    let hit = &mut blast.explosion.as_mut().unwrap().hit.hit;
    (hit.flat, hit.passes_shields) = (1_000_000_000, true);
    let mut rig = titan_rig(real, vec![blast]);
    let (bob, carol) = (rig.join_seeded(2, most(1e6)), rig.join_seeded(3, most(1e6)));
    rig.join_seeded(1, most(1e6));
    let dave = rig.join_seeded(4, most(20.0));
    let content = Arc::clone(&rig.instance().sim.content);
    let titan = content.prefabs.get("npc/shadowtitan/dreadnought").unwrap();
    let gravity = -titan.gravity.unwrap();
    // A Dreadnought leaping alone, born at `ms` beside `by`'s first player, its spot marked 15
    // ahead, `by` at (aside, ahead) of it: it, the mark, what session 1 saw, its leap's begin.
    let leaper = |rig: &mut Rig, ms: u64, by: &[(u64, [f32; 2])]| {
        let mut seed = titan_seed(&content, 5);
        seed.health = Some(seed.max_health * 0.7);
        hits_for(&mut seed, 10.0);
        let mut plan = (**seed.plan.as_ref().unwrap()).clone();
        for sequence in &mut plan.sequences {
            sequence.weight = u32::from(sequence.moves[0].slot == 6);
        }
        seed.plan = Some(Arc::new(plan));
        let (session, now) = (SessionId(by[0].0), rig.at(ms));
        rig.registry.despawn_mobs(session, now).unwrap();
        let view = rig.registry.spawn_mobs(session, seed, 1, now).unwrap().mobs[0].clone();
        let at = |[aside, ahead]: [f32; 2]| {
            let [x, _, z] = cells::turned([aside, 0.0, ahead], view.yaw);
            [view.position[0] + x, view.position[1], view.position[2] + z]
        };
        let (mark, entity) = (at([0.0, 15.0]), view.entity);
        rig.outside(ms, |instance, _| {
            instance.sim.mark(mark, Marked::Mob(entity))
        });
        for &(session, spot) in by {
            rig.place(session, at(spot)[0], at(spot)[2]);
        }
        let mut seen = Vec::new();
        for ms in (ms + 40..ms + 8_000).step_by(40) {
            run(rig, ms..ms + 1, &mut seen);
            if (seen.iter()).any(|e| matches!(e.1, WorldEvent::MobAttack { slot: 6, .. })) {
                return (view, mark, seen, ms);
            }
        }
        panic!("no leap: {seen:?}")
    };
    let near = [
        (1, [0.0, 4.0]),
        (2, [6.0, 15.0]),
        (3, [-10.0, 15.0]),
        (4, [-4.0, 15.0]),
    ];
    let (view, mark, mut seen, began) = leaper(&mut rig, 0, &near);
    let id = view.entity;
    run(&mut rig, began + 40..began + 8_000, &mut seen);
    // The slow at its begin; at its jump the slow gone, the high arc at 25 onto the mark.
    let told = |seen: &[(u64, WorldEvent)], ms: u64, what: fn(&WorldEvent) -> bool| {
        seen.iter().any(|(t, e)| *t == ms && what(e))
    };
    let sheet = |e: &WorldEvent| matches!(e, WorldEvent::MobSheetChanged { .. });
    assert!(told(&seen, began, sheet));
    let leapt = |seen: &[(u64, WorldEvent)]| {
        (seen.iter()).find_map(|(t, e)| match e {
            WorldEvent::MobLeapt { velocity, .. } => Some((*t, *velocity)),
            _ => None,
        })
    };
    let (jumped, velocity) = leapt(&seen).unwrap();
    let ([vx, vy, vz], way) = (
        velocity,
        [mark[0] - view.position[0], mark[2] - view.position[2]],
    );
    let ground = vx.hypot(vz);
    assert!((began + 2_133..began + 2_173).contains(&jumped) && told(&seen, jumped, sheet));
    assert!((ground.hypot(vy) - 25.0).abs() < 0.01 && vy > ground);
    assert!((2.0 * vy * ground / gravity - 15.0).abs() < 0.1);
    assert!((vx * way[1] - vz * way[0]).abs() < 0.01);
    // Its yaw held from its jump; down beside the mark; Bob hit and pushed 15 up, Dave saved,
    // Carol not hit.
    let hurt = |who| {
        (seen.iter()).find_map(|(t, e)| match e {
            WorldEvent::PlayerHurt {
                victim,
                amount,
                push,
                saved,
                ..
            } if *victim == who => Some((*t, *amount, *push, saved.is_some())),
            _ => None,
        })
    };
    let (hit, amount, push, _) = hurt(bob).unwrap();
    assert!(hurt(carol).is_none() && (amount - 60.0).abs() < 0.5);
    assert!(push.is_some_and(|push| (push[1] - 15.0).abs() < 0.01));
    assert!(hurt(dave).is_some_and(|(t, _, _, saved)| t == hit && saved));
    // Its moves from its jump at `velocity` within `span` to its landing.
    let moves = |seen: &[(u64, WorldEvent)], span: std::ops::Range<u64>, velocity| {
        let moves = seen.iter().filter(|(t, _)| span.contains(t));
        let moves = moves.filter_map(|(_, e)| match e {
            WorldEvent::MobMoved {
                yaw,
                velocity,
                position,
                ..
            }
            | WorldEvent::MobPosition {
                yaw,
                velocity,
                position,
                ..
            } => Some((*yaw, *velocity, *position)),
            _ => None,
        });
        let mut from = moves
            .skip_while(|&(_, v, _)| v != velocity)
            .collect::<Vec<_>>();
        let landed = from.iter().position(|&(_, v, _)| v == [0.0; 3]).unwrap();
        from.truncate(landed + 1);
        from
    };
    let flown = moves(&seen, jumped..hit + 200, velocity);
    let landed = flown.last().unwrap().2;
    assert!(crate::mobs::angle_between(flown[0].0, vx.atan2(vz)) < 1e-3);
    assert!(flown.iter().all(|&(yaw, ..)| yaw == flown[0].0));
    let motion = |e: &WorldEvent| match e {
        WorldEvent::MobMoved { mob, .. }
        | WorldEvent::MobPosition { mob, .. }
        | WorldEvent::MobVelocity { mob, .. } => *mob == id,
        _ => false,
    };
    let motions = |t: u64| seen.iter().filter(|(at, e)| *at == t && motion(e)).count();
    assert!((jumped..=hit).step_by(40).all(|t| motions(t) <= 2));
    let short = [mark[0] - way[0] / 30.0, mark[2] - way[1] / 30.0];
    assert!((landed[0] - short[0]).hypot(landed[2] - short[1]) <= 1.0);
    // Its next leap 15 s from its begin at the soonest; none once the mark is gone.
    run(&mut rig, began + 8_000..began + 21_000, &mut seen);
    let leaps = |seen: &[(u64, WorldEvent)]| {
        let leaps = seen
            .iter()
            .filter(|(_, e)| matches!(e, WorldEvent::MobAttack { slot: 6, .. }));
        leaps.map(|(t, _)| *t).collect::<Vec<_>>()
    };
    assert!(matches!(leaps(&seen)[..], [_, again] if again >= began + 15_000));
    rig.outside(0, |instance, _| instance.sim.unmark(Marked::Mob(id)));
    run(&mut rig, began + 21_000..began + 38_000, &mut seen);
    assert_eq!(leaps(&seen).len(), 2);
    // Bob its target, dead before its jump, Alice beyond its search: up at 10, down where it stood.
    for gone in [3, 4] {
        rig.registry.leave(&mut rig.store, SessionId(gone)).unwrap();
    }
    let far = [(2, [0.0, 4.0]), (1, [0.0, -60.0])];
    let (view, _, _, began) = leaper(&mut rig, began + 38_000, &far);
    let bob_at = rig.view().sim.at(bob, rig.at(began)).unwrap();
    drop(rig.spawn(EntitySpawn::new(lethal, bob_at, view.entity), began + 40));
    let mut seen = Vec::new();
    run(&mut rig, began + 40..began + 8_000, &mut seen);
    let (jumped, velocity) = leapt(&seen).unwrap();
    let died =
        |e: &WorldEvent| matches!(e, WorldEvent::PlayerDied { victim, .. } if *victim == bob);
    assert!(seen.iter().any(|(t, e)| *t < jumped && died(e)));
    assert_eq!(velocity, [0.0, 10.0, 0.0]);
    let flown = moves(&seen, jumped..began + 8_000, velocity);
    let (stood, landed) = (flown[0].2, flown.last().unwrap().2);
    assert!((landed[0] - stood[0]).hypot(landed[2] - stood[2]) < 0.01);
}
