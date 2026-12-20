//! One removal time, a minion's hide, the PvP and PvE-only effects, and a player's
//! turrets, minions, lures and arcs.

use super::*;

/// Each 0x220 sets the removal anew, a 0x216 minion hides from birth, and PvP picks spawns.
#[test]
fn each_0x220_sets_removal_anew() {
    use libretrv_content::tables::{HOLDER_HIDE_COMPONENT, HolderHide};
    let path = |name: &str| prefab_key(&format!("abilities/test/pc2_{name}"));
    let removal = |name: &str, seconds| Prefab {
        path: path(name),
        components: vec![0x220],
        sets_removal: Some(seconds),
        ..Prefab::default()
    };
    let minion = |name: &str, life| Prefab {
        path: path(name),
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: Vec::new(),
        }),
        lifetime: Some(life),
        ..decoy()
    };
    let hider = Prefab {
        components: [&decoy().components[..], &[HOLDER_HIDE_COMPONENT, 0x162]].concat(),
        holder_hide: Some(HolderHide {
            hide: SlotHide {
                slot: 28,
                reason: 1,
                hides: true,
            },
            owners: true,
        }),
        area_cap: Some(AreaCap {
            count: 1,
            radius: 60.5,
            same_owner: true,
            tag: String::new(),
            raised: Vec::new(),
        }),
        ..minion("h", 5.0)
    };
    let mut pve = spawner(&path("pve"), &path("pve_blast"), &[]);
    let mut pvp = spawner(&path("pvp"), &path("pvp_blast"), &[]);
    if let (Some(pve), Some(pvp)) = (&mut pve.effect, &mut pvp.effect) {
        pve.base.world_check = false;
        if let EffectDetail::Spawn(spawn) = &mut pvp.detail {
            spawn.flags[5] = true;
        }
    }
    let turret = Prefab {
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: vec![path("pve"), path("pvp")],
        }),
        ..minion("t", 1.0)
    };
    let prefabs = vec![
        removal("r8", 8.0),
        removal("r05", 0.5),
        minion("m", 10.0),
        minion("n", 20.0),
        hider,
        spawner(&path("sows"), &path("h"), &[]),
        turret,
        pve,
        pvp,
        blast(&path("pve_blast"), 1.0, 1),
        blast(&path("pvp_blast"), 1.0, 1),
    ];
    let ready = Prefabs::from_prefabs(prefabs.clone());
    assert!(Readiness::of_chain(&path("sows"), &ready).chain_ready());
    let mut rig = Rig::new(Vec::new(), prefabs);
    let alice = rig.join(1);
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let own = |rig: &mut Rig, name: &str, x: f32, ms| {
        let born = rig.spawn(EntitySpawn::new(&path(name), [x, GROUND, 4.5], alice), ms);
        let id = sown(&born).first().map(|view| view.entity);
        (id, born)
    };
    let hidden = |events: &[Outgoing]| -> Vec<i64> {
        (to(events, 2).into_iter())
            .filter_map(|event| match *event {
                WorldEvent::SlotHidden {
                    player,
                    slot: 28,
                    mask,
                } if player == alice => Some(mask),
                _ => None,
            })
            .collect()
    };
    let (m, _) = own(&mut rig, "m", 2.5, 0);
    let (n, _) = own(&mut rig, "n", 4.5, 0);
    let (h, born) = own(&mut rig, "h", -2.5, 0);
    assert_eq!(hidden(&born), [1]);
    let (_, again) = own(&mut rig, "h", -4.5, 1_000);
    assert_eq!(hidden(&again), [1, 1], "{again:?}");
    assert!(gone(&again).iter().any(|(id, _)| Some(*id) == h));
    let removes = |rig: &mut Rig, holder: Option<EntityId>, name: &str, ms| {
        let holder = holder.expect("born");
        rig.outside(ms, |instance, now| {
            instance
                .sim
                .apply((holder, alice, None), &path(name), Via::Applier, now)
        });
    };
    removes(&mut rig, m, "r8", 1_000);
    removes(&mut rig, m, "r8", 6_000);
    let (mut went, mut cleared) = (BTreeMap::new(), Vec::new());
    for ms in (40..=14_200).step_by(40) {
        if ms == 12_000 {
            removes(&mut rig, n, "r8", ms);
        }
        if ms == 13_000 {
            removes(&mut rig, n, "r05", ms);
        }
        let ticked = rig.tick(ms);
        for (id, _) in gone(&ticked) {
            went.insert(id, ms);
        }
        cleared.extend(hidden(&ticked).into_iter().map(|mask| (ms, mask)));
    }
    assert_eq!(
        (went.get(&m.unwrap()), went.get(&n.unwrap())),
        (Some(&14_040), Some(&13_520))
    );
    assert_eq!(cleared, [(6_040, 0)]);
    // A turret's two spawns in a PvE world, then with PvP on.
    let (_, pve_born) = own(&mut rig, "t", 0.5, 14_200);
    rig.outside(14_200, |instance, _| instance.set_pvp(true));
    let (_, pvp_born) = own(&mut rig, "t", 0.5, 14_240);
    let blasts = |events: &[Outgoing]| {
        (
            births(events, &path("pve_blast")),
            births(events, &path("pvp_blast")),
        )
    };
    assert_eq!((blasts(&pve_born), blasts(&pvp_born)), ((1, 0), (0, 1)));
}

// a player's turret throws its own

/// A player's turret throws its own shell on its action time, as a mob throws.
#[test]
fn player_turret_throws_its_own_shell() {
    use libretrv_content::tables::{BRAIN_USE_COMPONENT, BrainThrow, THROW_BONE, THROW_EVENTS};
    let path = |name: &str| prefab_key(&format!("abilities/test/pc3_{name}"));
    let mut wears = full_trigger(&path("t"), &path("heard"));
    if let Some(Component {
        detail: EffectDetail::Trigger(heard),
        ..
    }) = &mut wears.effect
    {
        (heard.on_healed, heard.health_share) = (false, 0.0);
        (heard.on_dealt, heard.dealt_tag) = (true, "x".into());
    }
    let thrower = Thrower {
        bullet: path("shell"),
        speed: 30.0,
        gravity: -36.0,
        consumes: false,
        slow: 0.5,
        cost: 0.0,
        predicted: true,
        cooldown: 0.0,
        fuel: 0.0,
        field_22: false,
        masks: [Vec::new(), Vec::new()],
        charges: 1,
        charge: None,
    };
    let shoot = Prefab {
        path: path("shoot"),
        components: vec![THROWER_USE, BRAIN_USE_COMPONENT],
        brain_use: Some("Throw".into()),
        throws: Some(String::new()),
        thrower: Some(Box::new(BrainThrow {
            thrower,
            state: "throw".into(),
            unknown: false,
            lead: 1.0,
            arc: 0,
        })),
        ..Prefab::default()
    };
    let mut shell = icicle();
    shell.path = path("shell");
    if let Some(spawner) = &mut shell.spawner {
        spawner.prefab = path("blast");
    }
    let mut stats = vec![0.0; STAT_COUNT];
    for stat in [2, 11, 12, 24, 27] {
        stats[stat] = 1.0;
    }
    let turret = Prefab {
        path: path("turret"),
        components: vec![0x02, 0x0E, 0x16, 0x2E, 0x56, 0x142, 0xDE],
        stats: Some(stats),
        slots: Some(1),
        behaviour: Some(Behaviour {
            class: "turret".into(),
            reach: 12.0,
            give_up: 2.0,
            ..Behaviour::DEFAULT
        }),
        action_time: Some(1.0),
        sequences: vec![Sequence {
            abilities: vec![path("shoot")],
            weight: 1,
            condition: None,
        }],
        lifetime: Some(10.0),
        at_spawn: None,
        ..decoy()
    };
    let prefabs = vec![
        wears,
        bare(&path("heard"), 1.0),
        shoot,
        shell,
        Prefab {
            tags: vec!["x".into()],
            ..blast(&path("blast"), 4.5, 100)
        },
        turret,
    ];
    let ready = Prefabs::from_prefabs(prefabs.clone());
    assert!(Readiness::of_chain(&path("turret"), &ready).chain_ready());
    let clip = Clip {
        duration: 2.0,
        keys: [(0.3, THROW_EVENTS[0]), (0.6, THROW_EVENTS[1])]
            .map(|(at, key)| (at, key.to_owned()))
            .into(),
        ..Clip::default()
    };
    let bone = SwingSample {
        time: 0.0,
        position: [0.0, 1.5, 0.0],
        orientation: [0.0, 0.0, 0.0, 1.0],
    };
    let mut rig = Rig::with_content(Vec::new(), prefabs, |mut content| {
        let state = (
            (path("turret"), "throw".to_owned()),
            KeyTimes { clips: vec![clip] },
        );
        let keys: libretrv_content::tables::CreatureKeys = [state].into_iter().collect();
        content.keys = keys.with_rest(&path("turret"), THROW_BONE, bone);
        content
    });
    let (alice, _) = (rig.join(1), rig.join(2));
    let a = rig.mob_at(still_mob(), 10.5, 0.5);
    rig.place(1, 0.5, -30.5);
    rig.place(2, 30.5, -30.5);
    let born = rig.spawn(
        EntitySpawn::new(&path("turret"), [0.5, GROUND, 0.5], alice),
        0,
    );
    let r = sown(&born)[0].entity;
    rig.outside(0, |instance, now| {
        let wears = (alice, alice, None);
        instance.sim.apply(wears, &path("t"), Via::Applier, now)
    });
    let (mut did, mut shells) = (Vec::new(), Vec::new());
    for ms in (20..=2_400).step_by(20) {
        for event in to(&rig.tick(ms), 1) {
            match event {
                WorldEvent::MinionUsed { minion, .. } if *minion == r => did.push((ms, "use")),
                WorldEvent::BulletFired {
                    bullet,
                    owner,
                    origin,
                    velocity,
                    ..
                } if *owner == r => {
                    did.push((ms, "shell"));
                    shells.push((
                        *bullet,
                        *origin,
                        velocity.iter().map(|v| v * v).sum::<f32>(),
                    ));
                }
                WorldEvent::AbilityEntityGone { entity, position }
                    if shells.iter().any(|(shell, ..)| shell == entity) =>
                {
                    let (dx, dz) = (position[0] - 10.5, position[2] - 0.5);
                    assert!(dx.hypot(dz) < 1.0, "{position:?}");
                    did.push((ms, "down"));
                }
                WorldEvent::MobHit { mob, owner, .. } if *mob == a && *owner == Some(alice) => {
                    did.push((ms, "hit"));
                }
                WorldEvent::EffectAdded {
                    holder, component, ..
                } if *holder == alice && *component == 0x1D2 => did.push((ms, "heard")),
                _ => {}
            }
        }
    }
    let at = |what: &str| -> Vec<u64> {
        let at = did.iter().filter(|(_, did)| *did == what);
        at.map(|(ms, _)| *ms).collect()
    };
    let [first, second] = at("use")[..2] else {
        panic!("{did:?}");
    };
    assert_eq!(second - first, 1_000, "{did:?}");
    assert_eq!(at("shell")[..2], [first + 300, second + 300], "{did:?}");
    for (_, origin, speed) in &shells[..2] {
        assert!(near(origin[0], 0.5) && near(origin[1], GROUND + 1.5) && near(origin[2], 0.5));
        assert!((speed.sqrt() - 30.0).abs() < 1e-2, "{shells:?}");
    }
    assert!(at("down").len() >= 2 && at("hit").len() >= 2, "{did:?}");
    assert!(at("heard").first() >= at("hit").first(), "{did:?}");
}

/// A turret's shells and shots, led, meet a walking mob's box centre where it will be.
#[test]
fn turret_shots_lead_a_walking_mob() {
    use libretrv_content::tables::{BRAIN_USE_COMPONENT, BrainThrow, THROW_BONE, THROW_EVENTS};
    let path = |name: &str| prefab_key(&format!("abilities/test/gl9_{name}"));
    let UseKind::Thrower(mut thrower) = thrower_of(30.0, -36.0).kind else {
        unreachable!()
    };
    thrower.bullet = path("shell");
    let throw = Prefab {
        path: path("throw"),
        components: vec![THROWER_USE, BRAIN_USE_COMPONENT],
        brain_use: Some("Throw".into()),
        throws: Some(String::new()),
        thrower: Some(Box::new(BrainThrow {
            thrower,
            state: "throw".into(),
            unknown: false,
            lead: 1.0,
            arc: 0,
        })),
        ..Prefab::default()
    };
    let UseKind::Shooter(shooter) = shooter(25.0, 1.0).kind else {
        unreachable!()
    };
    let shoot = Prefab {
        path: path("shoot"),
        components: vec![0xBA],
        shooter: Some(Box::new(Shooter {
            lead: 1.0,
            ..shooter
        })),
        ..Prefab::default()
    };
    let mut stats = vec![0.0; STAT_COUNT];
    for stat in [2, 11, 12, 24, 27] {
        stats[stat] = 1.0;
    }
    let turret = |name: &str, ability: &str| Prefab {
        path: path(name),
        components: vec![0x02, 0x0E, 0x16, 0x2E, 0x56, 0x142, 0xDE],
        stats: Some(stats.clone()),
        slots: Some(1),
        behaviour: Some(Behaviour {
            class: "turret".into(),
            reach: 12.0,
            give_up: 2.0,
            ..Behaviour::DEFAULT
        }),
        action_time: Some(0.25),
        sequences: vec![Sequence {
            abilities: vec![path(ability)],
            weight: 1,
            condition: None,
        }],
        lifetime: Some(10.0),
        at_spawn: None,
        ..decoy()
    };
    let mut shell = icicle();
    (shell.path, shell.spawner) = (path("shell"), None);
    let (r, g) = (turret("r", "throw"), turret("g", "shoot"));
    let prefabs = vec![throw, shoot, shell, bullet(0.3, ""), r, g];
    let clip = Clip {
        duration: 0.2,
        keys: [(0.05, THROW_EVENTS[0]), (0.1, THROW_EVENTS[1])]
            .map(|(at, key)| (at, key.to_owned()))
            .into(),
        ..Clip::default()
    };
    let bone = SwingSample {
        time: 0.0,
        position: [0.0, 1.5, 0.0],
        orientation: [0.0, 0.0, 0.0, 1.0],
    };
    let shots = ShotTimes {
        duration: 0.2,
        interruptible: None,
        shots: vec![ShotEvent {
            time: 0.05,
            origin: [0.0, 1.0, 0.0],
        }],
        sides: false,
    };
    let mut rig = Rig::with_content(Vec::new(), prefabs, |mut content| {
        let state = ((path("r"), "throw".into()), KeyTimes { clips: vec![clip] });
        let keys: libretrv_content::tables::CreatureKeys = [state].into_iter().collect();
        content.keys = keys.with_rest(&path("r"), THROW_BONE, bone);
        content.shots = [((path("g"), path("shoot")), shots)].into_iter().collect();
        content
    });
    let (alice, _) = (rig.join(1), rig.join(2));
    let mut walker = MobSeed::new("testmob", Data::builtin(), 1e9);
    walker.ai = walker.ai.chasing_at(4.0);
    let a = rig.mob_at(walker, 10.5, -5.5);
    // A chases Bob across R's and G's line; Alice stands beyond its aggro.
    rig.place(1, 0.5, -30.5);
    rig.place(2, 10.5, 7.5);
    let mut own = |name: &str, z: f32| {
        let spawn = EntitySpawn::new(&path(name), [0.5, GROUND, z], alice);
        sown(&rig.spawn(spawn, 0))[0].entity
    };
    let (r, g) = (own("r", 0.5), own("g", -1.5));
    let (mut moves, mut fired) = (Vec::new(), Vec::new());
    for ms in (20..=3_000).step_by(20) {
        for event in to(&rig.tick(ms), 1) {
            if let WorldEvent::MobMoved {
                mob,
                position,
                velocity,
                ..
            } = *event
                && mob == a
            {
                moves.push((ms, position, velocity));
            }
            if let WorldEvent::BulletFired {
                owner,
                origin,
                velocity,
                ..
            } = *event
            {
                fired.push((ms, owner, origin, velocity));
            }
        }
    }
    // How near a flight from `o` at `v` under `fall` comes to A's box centre carried on from `ms`.
    let nearest = |ms: u64, o: [f32; 3], v: [f32; 3], fall: f32| {
        let last = moves.iter().rev().find(|(at, ..)| *at <= ms);
        let (at, p, va) = *last.expect("A moves");
        let since = (ms - at) as f32 / 1_000.0;
        let rise = crate::mobs::MOB_BOUNDS[1] / 2.0;
        let flight = (1..=360).map(|n| n as f32 / 120.0).map(|t| {
            let shell = |k: usize| o[k] + v[k] * t + if k == 1 { fall * t * t / 2.0 } else { 0.0 };
            let mob = |k: usize| p[k] + va[k] * (since + t) + if k == 1 { rise } else { 0.0 };
            (shell(1) >= GROUND).then(|| (0..3).map(|k| (shell(k) - mob(k)).powi(2)).sum::<f32>())
        });
        let nearest = flight.map_while(|away| away).fold(f32::MAX, f32::min);
        (nearest.sqrt(), va[0].hypot(va[2]))
    };
    // Those from once A sets off.
    fired.retain(|shot| shot.0 > moves[0].0);
    let shells: Vec<_> = fired.iter().filter(|shot| shot.1 == r).take(8).collect();
    assert_eq!(shells.len(), 8, "{fired:?}");
    let mut rises = Vec::new();
    for &&(ms, _, origin, velocity) in &shells {
        let (away, pace) = nearest(ms, origin, velocity, -36.0);
        let rise = (velocity[1].atan2(velocity[0].hypot(velocity[2]))).to_degrees();
        eprintln!("shell at {ms} ms, rising {rise:.1}°, {away:.2} from A walking {pace:.2}");
        assert!(away < 2f32.sqrt() && (pace - 4.0).abs() < 0.1, "{moves:?}");
        rises.push(rise);
    }
    assert!(rises.iter().any(|&rise| rise > 45.0) && rises.iter().any(|&rise| rise < 20.0));
    let volley = fired.iter().find(|shot| shot.1 == g).expect("G shoots");
    let (away, pace) = nearest(volley.0, volley.2, volley.3, 0.0);
    assert!(away < 0.3 && pace > 3.9, "{away} {pace} {volley:?}");
}

// a player's minion sheds its parts

/// A player's minion sheds its 0x1B2 parts as its health falls and all at its death.
#[test]
fn minion_sheds_parts_as_health_falls() {
    use libretrv_content::tables::{Drain, PartEntry};
    let path = |name: &str| prefab_key(&format!("abilities/test/pc4_{name}"));
    let part = |share: f32| PartEntry {
        attach: format!("part_{share}"),
        share,
        sound: String::new(),
        piece: None,
    };
    let mut stats = vec![0.0; STAT_COUNT];
    stats[2] = 3.0;
    let decoy = Prefab {
        path: path("d"),
        components: vec![0x02, 0x0A, 0x0E, 0x2E, 0x56, 0x140, 0x142, 0x1B2, 0xDE],
        stats: Some(stats),
        at_spawn: Some(AtSpawn::default()),
        lifetime: Some(10.0),
        parts: vec![part(0.9), part(0.5), part(0.2)],
        pieces: 3,
        ..decoy()
    };
    let drain = Drain {
        health: 1,
        ..Drain::default()
    };
    let drain = effect(&path("drain"), 0x25E, 0.1, &[], EffectDetail::Drain(drain));
    let prefabs = vec![decoy, drain];
    let ready = Prefabs::from_prefabs(prefabs.clone());
    assert!(Readiness::of_chain(&path("d"), &ready).chain_ready());
    let mut rig = Rig::new(Vec::new(), prefabs);
    let alice = rig.join(1);
    let born = rig.spawn(EntitySpawn::new(&path("d"), [0.5, GROUND, 0.5], alice), 0);
    let d = sown(&born)[0].entity;
    let mut lost = Vec::new();
    for ms in (40..=3_200).step_by(40) {
        if ms == 1_200 {
            rig.join(2);
        }
        let mut events = rig.tick(ms);
        if ms % 1_000 == 0 {
            events.extend(rig.outside(ms, |instance, now| {
                let drains = (d, NO_CASTER, None);
                instance.apply_effect(drains, &path("drain"), Via::Applier, now)
            }));
        }
        for (session, event) in [1, 2]
            .into_iter()
            .flat_map(|n| to(&events, n).into_iter().map(move |e| (n, e)))
        {
            if let WorldEvent::MobPartsLost {
                mob, parts, now, ..
            } = event
                && *mob == d
            {
                let lost_now: Vec<usize> = parts.iter().map(|(index, _)| *index).collect();
                lost.push((ms, session, lost_now, *now));
            }
        }
    }
    let want = [
        (1_040, 1, vec![0], true),
        (2_040, 1, vec![1], true),
        (3_040, 1, vec![2], true),
    ];
    assert_eq!(lost, want);
}

// a lure takes its mobs' hits, within every minion's clamp

/// A lure takes its mobs' hits within its clamp, and one clamped to 0 is told to no one.
#[test]
fn lure_takes_mob_hits_within_clamp() {
    use libretrv_content::tables::{HitClamp, REDIRECT_AGGRO_EFFECT};
    let path = |name: &str| prefab_key(&format!("abilities/test/pc5_{name}"));
    let mut dies = full_trigger(&format!("{}#0", path("d")), &path("x"));
    if let Some(EffectDetail::Trigger(trigger)) = dies.effect.as_mut().map(|e| &mut e.detail) {
        (trigger.on_healed, trigger.health_share, trigger.on_death) = (false, 0.0, true);
    }
    let dies = InlineEffect {
        class: "combateventeffectspawner".into(),
        effects: Vec::new(),
        prefab: Some(Box::new(dies)),
    };
    let lure = InlineEffect {
        class: REDIRECT_AGGRO_EFFECT.into(),
        effects: Vec::new(),
        prefab: None,
    };
    let minion = |name: &str, (health, most, least), hittable, inline: Vec<InlineEffect>| {
        let mut stats = vec![0.0; STAT_COUNT];
        stats[2] = health;
        stats[crate::combat::INCOMING_DAMAGE] = 1.0;
        Prefab {
            path: path(name),
            hittable,
            stats: Some(stats),
            clamp: Some(HitClamp {
                share: -1.0,
                most,
                least,
            }),
            at_spawn: Some(AtSpawn {
                inline,
                effects: Vec::new(),
            }),
            lifetime: Some(10.0),
            ..decoy()
        }
    };
    let prefabs = vec![
        minion("d", (3.0, 1, 0), false, vec![dies, lure.clone()]),
        minion("k", (200.0, 10, 10), true, Vec::new()),
        minion("z", (6.0, 0, 0), false, vec![lure]),
        spawner(&path("x"), &path("boom"), &[]),
        blast(&path("boom"), 3.0, 10),
    ];
    let seed = testmob();
    let swing = DamageInfo {
        flat: 500,
        health_share: 0.0,
        ..seed.swing
    };
    let seed = MobSeed { swing, ..seed };
    // A's hits on Alice's minion `name` born beside it, as (ms, amount, health after, died),
    // whether A chased it, the hits on A, the blasts born and when the minion went, to 10.2 s.
    let fight = |name: &str, with_mob: bool| {
        let mut rig = Rig::new(Vec::new(), prefabs.clone());
        let alice = rig.join(1);
        rig.join(2);
        let a = with_mob.then(|| rig.mob_at(seed.clone(), 2.5, 0.5));
        rig.place(1, -40.5, 0.5);
        rig.place(2, -40.5, 6.5);
        let born = rig.spawn(EntitySpawn::new(&path(name), [0.5, GROUND, 0.5], alice), 0);
        let id = sown(&born)[0].entity;
        let (mut hits, mut chased, mut on_a) = (Vec::new(), false, 0);
        let (mut blasts, mut gone) = (0, None);
        for ms in (40..=10_200).step_by(40) {
            for event in to(&rig.tick(ms), 1) {
                match event {
                    WorldEvent::MobHit {
                        mob,
                        amount,
                        health_after,
                        died,
                        ..
                    } if *mob == id => hits.push((ms, *amount, *health_after, *died)),
                    WorldEvent::MobHit { mob, .. } if Some(*mob) == a => on_a += 1,
                    WorldEvent::MobState {
                        state: MobState::Chase { target },
                        ..
                    } if *target == id => chased = true,
                    WorldEvent::AbilityEntitySpawned(_) => blasts += 1,
                    WorldEvent::AbilityEntityGone { entity, .. } if *entity == id => {
                        gone = gone.or(Some(ms));
                    }
                    _ => {}
                }
            }
        }
        (hits, chased, on_a, blasts, gone)
    };
    let (d, chased, on_a, blasts, _) = fight("d", true);
    let told: Vec<(f64, f64, bool)> = d
        .iter()
        .map(|&(_, amount, after, died)| (amount, after, died))
        .collect();
    assert_eq!(
        told,
        [(1.0, 2.0, false), (1.0, 1.0, false), (1.0, 0.0, true)],
        "{d:?}"
    );
    assert!(chased);
    // X's blast, born at D's death, hits A, and nothing else did.
    assert_eq!((on_a, blasts), (1, 1), "{d:?}");
    let (k, ..) = fight("k", true);
    assert_eq!(
        k.first().map(|&(_, amount, after, _)| (amount, after)),
        Some((10.0, 190.0))
    );
    let (z, chased, ..) = fight("z", true);
    assert!(chased && z.is_empty(), "{z:?}");
    let (alone, _, _, blasts, gone) = fight("d", false);
    assert!(alone.is_empty() && blasts == 0, "{alone:?}");
    assert!(
        gone.is_some_and(|ms| (10_000..=10_080).contains(&ms)),
        "{gone:?}"
    );
}

// a player's arcs and a spawn's listed mods

/// A player's `Arc` fans its spawns, and a listed mod goes on only while its owner meets it.
#[test]
fn arc_fans_spawns_applies_mod() {
    use crate::mobs::sheet::MOVEMENT_SPEED;
    use libretrv_content::tables::ArcPlace;
    let path = |name: &str| prefab_key(&format!("abilities/test/sh3_{name}"));
    let stats = |name: &str, stat: usize, amount| {
        let modifier = Modifier {
            stat: stat as i64,
            op: 1,
            amount,
            ..cast_slow()
        };
        let stats = StatEffect {
            modifiers: vec![modifier],
            holder_is_source: false,
        };
        effect(&path(name), 0x110, -1.0, &[], EffectDetail::Stats(stats))
    };
    let listing = |name: &str, effects: Vec<String>| {
        let list = ApplyEffects {
            effects,
            held: false,
            ..ApplyEffects::default()
        };
        effect(&path(name), 0x5C, f32::MIN, &[], EffectDetail::Apply(list))
    };
    let arc = |span, start, radius| ArcPlace {
        radius,
        launch: [0.0; 3],
        offset: [0.0; 3],
        span,
        start,
    };
    let (fan, round) = (arc(45.0, -22.5, 0.0), arc(360.0, 0.0, 1.0));
    let spawner = |name: &str, arc, (spawn, count), mods: &[&str]| {
        let spawn = EffectDetail::Spawn(SpawnPrefabs {
            place: "Arc".to_owned(),
            arc: Some(arc),
            prefabs: vec![path(spawn); count],
            stats: vec![PHYSICAL_DAMAGE as i64],
            field_14: mods.iter().map(|name| path(name)).collect(),
            flags: [true, true, true, false, false, false],
            ..SpawnPrefabs::default()
        });
        effect(&path(name), 0x11A, f32::MIN, &[], spawn)
    };
    let needs = Requirements {
        conditions: vec![Condition::Tags(vec!["t".into()])],
        of_controller: true,
    };
    let walker = Prefab {
        path: path("walker"),
        lifetime: Some(30.0),
        ..chicken()
    };
    let peck = &chicken().sequences[0].abilities[0];
    let sphere = MeleeShape::Sphere { radius: 1.0 };
    let peck = Prefab {
        brain_use: Some("AreaPhysics".into()),
        ..brain_swing(peck, DamageInfo::DEFAULT, sphere, 0.0)
    };
    let prefabs = vec![
        spawner("fan", fan, ("walker", 3), &["flask", "apply"]),
        spawner("one", fan, ("walker", 1), &[]),
        spawner("nova", round, ("bullet", 6), &[]),
        spawner("bad", fan, ("walker", 1), &["hurts"]),
        stats("flask", OUTGOING_DAMAGE, 2.0),
        listing("apply", vec![path("speed")]),
        Prefab {
            requirements: Some(needs),
            ..stats("speed", MOVEMENT_SPEED, 110.0)
        },
        listing("hurts", vec![prefab_key(BURN)]),
        burn(1.0, hit(0, "")),
        Prefab {
            tags: vec!["t".into()],
            ..bare(&path("tag"), -1.0)
        },
        Prefab {
            path: path("bullet"),
            lifetime: Some(1.0),
            ..Prefab::default()
        },
        walker,
        peck,
    ];
    let bad = AbilityUse {
        path: path("bad_cast"),
        ..item_burst(&path("bad"))
    };
    let mut rig = Rig::new(vec![item_burst(&path("fan")), bad], prefabs);
    let uses = &rig.view().content().abilities;
    assert!(uses.engine_ready(BURST) && !uses.engine_ready(&path("bad_cast")));
    let alice = rig.join(1);
    let theta = 0.5f32;
    let facing = Rotation {
        yaw: theta,
        pitch: 0.0,
    };
    let here = Position::new(0.5, GROUND, 0.5);
    rig.registry
        .move_player(SessionId(1), here, facing, [0.0; 3])
        .unwrap();
    let cast = |rig: &mut Rig, name: &str, ms| {
        let name = path(name);
        rig.outside(ms, |instance, now| {
            instance.apply_effect((alice, alice, None), &name, Via::Applier, now)
        })
    };
    // Each walker's yaw off hers, in degrees, and the stats its birth's sheet takes.
    let fanned = |told: &[Outgoing]| -> Vec<(i32, Vec<i64>)> {
        let sheets: BTreeMap<EntityId, Vec<i64>> = (to(told, 1).into_iter())
            .filter_map(|event| match event {
                WorldEvent::MobSheetChanged { mob, change } => {
                    let added = change.added.iter().map(|(_, entry)| entry.modifier.stat);
                    Some((*mob, added.collect()))
                }
                _ => None,
            })
            .collect();
        (sown(told).into_iter())
            .map(|view| {
                assert!(near(view.position[0], 0.5) && near(view.position[2], 0.5));
                let off = (view.yaw.expect("faced") - theta).to_degrees();
                let sheet = sheets.get(&view.entity).cloned().unwrap_or_default();
                ((off * 10.0).round() as i32, sheet)
            })
            .collect()
    };
    let flask = vec![OUTGOING_DAMAGE as i64];
    let first = cast(&mut rig, "fan", 10);
    let first = fanned(&first);
    assert_eq!(
        first,
        [(-225, flask.clone()), (0, flask.clone()), (225, flask)]
    );
    cast(&mut rig, "tag", 50);
    let both = vec![OUTGOING_DAMAGE as i64, MOVEMENT_SPEED as i64];
    let again = cast(&mut rig, "fan", 90);
    assert_eq!(
        fanned(&again),
        [(-225, both.clone()), (0, both.clone()), (225, both)]
    );
    let one = cast(&mut rig, "one", 130);
    assert_eq!(fanned(&one), [(-225, Vec::new())]);
    let nova = cast(&mut rig, "nova", 170);
    let ways: Vec<i32> = (born(&nova).into_iter())
        .map(|view| {
            let (dx, dz) = (view.position[0] - 0.5, view.position[2] - 0.5);
            assert!(near(dx.hypot(dz), 1.0), "{view:?}");
            let way = (dx.atan2(dz) - theta).to_degrees().rem_euclid(360.0);
            (way.round() as i32) % 360
        })
        .collect();
    assert_eq!(ways, [0, 72, 144, 216, 288, 0]);
}
