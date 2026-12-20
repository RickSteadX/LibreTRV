//! Leeches, a channel's heal of its user's minions and a player's knockback guard.

use super::*;

/// A channel's leech heals once a tick, and its heal reaches its user's own minions, not another's.
#[test]
fn channel_leech_heals_user_and_minions() {
    use libretrv_content::tables::{CHANNEL_USE, ChannelUse, ClassChannels, Leech};
    let path = |name: &str| prefab_key(&format!("abilities/test/tr9_{name}"));
    let beam = path("beam");
    let list = |effects: &[&str]| {
        EffectDetail::Apply(ApplyEffects {
            effects: effects.iter().map(|name| path(name)).collect(),
            ..ApplyEffects::default()
        })
    };
    let gated = |name: &str, leech: &str, condition| Prefab {
        requirements: Some(Requirements {
            conditions: vec![condition],
            of_controller: false,
        }),
        ..effect(&path(name), 0x5C, f32::MIN, &[], list(&[leech]))
    };
    let leech = |name: &str, health| {
        let leech = Leech {
            health,
            energy: 0.0,
            once: true,
            cooldown: 0.0,
        };
        effect(&path(name), 0x232, 0.1, &[], EffectDetail::Leech(leech))
    };
    let zoned = || Condition::ZoneTag(vec!["a".into()]);
    let mut stats = vec![0.0; STAT_COUNT];
    stats[2] = 100.0;
    let minion = Prefab {
        path: path("minion"),
        health: Some(50.0),
        stats: Some(stats),
        lifetime: None,
        ..decoy()
    };
    let prefabs = vec![
        effect(
            &path("split"),
            0x5C,
            f32::MIN,
            &[],
            list(&["spawn", "ultra_spawn"]),
        ),
        gated("spawn", "leech", Condition::SetNone(vec![zoned()])),
        gated("ultra_spawn", "ultra", zoned()),
        leech("leech", 0.1),
        leech("ultra", 5.0),
        minion,
    ];
    let hit = DamageParameters {
        hit: DamageInfo {
            flat: 100,
            damage_type: 0,
            ..DamageInfo::DEFAULT
        },
        on_hit: String::new(),
        second_effect: path("split"),
    };
    let channel = ChannelUse {
        state: "melee".into(),
        volume: Some(MeleeVolume {
            shape: MeleeShape::Sphere { radius: 3.0 },
            bone: None,
        }),
        period: 0.25,
        mods: Vec::new(),
        cooldown: 0.0,
        at_event: false,
        most: 50,
        heal: HealingParameters {
            health: 3,
            ..HealingParameters::default()
        },
        unread: false,
    };
    let held = AbilityUse {
        path: beam.clone(),
        components: vec![CHANNEL_USE],
        kind: UseKind::Channel(channel),
        hits: vec![(CHANNEL_USE, 6, hit)],
        ..AbilityUse::default()
    };
    let posed = swing_path(&beam, 10.0, &[]);
    let mut rig = Rig::with_content(vec![held], prefabs, |mut content| {
        content.channels = ClassChannels::from_iter([((beam.clone(), "zq.gsf".to_owned()), posed)])
            .with_set("knight", "zq.gsf");
        content
    });
    let (alice, bob) = (rig.join(1), rig.join(2));
    rig.place(1, 0.5, 0.5);
    rig.place(2, 0.5, 8.5);
    let born = |rig: &mut Rig, owner, [x, z]: [f32; 2]| {
        let spawn = EntitySpawn::new(&path("minion"), [x, GROUND, z], owner);
        sown(&rig.spawn(spawn, 0))[0].entity
    };
    let hers = born(&mut rig, alice, [0.5, 2.0]);
    born(&mut rig, bob, [2.0, 0.5]);
    rig.outside(0, |instance, now| instance.sim.spiked(alice, 0.5, now));
    let healed = |events: &[Outgoing]| -> Vec<(EntityId, f64)> {
        let healed = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::Healed { target, amount, .. } => Some((*target, *amount)),
            _ => None,
        });
        healed.collect()
    };
    let begin = begin(9_040, 1, &beam);
    let mut events = rig.input(1, 100, begin);
    for ms in (140..=300).step_by(40) {
        events.extend(rig.tick(ms));
    }
    assert_eq!(healed(&events), [(hers, 3.0)]);
    // Two mobs come within its sphere for its next tick, at 350 ms.
    let mobs = [(2.0, -1.0), (-1.0, 0.5)].map(|(x, z)| rig.mob_at(standing_mob(), x, z));
    rig.place(2, 0.5, 8.5);
    let ticked = |rig: &mut Rig, from: u64| {
        let mut events = Vec::new();
        for ms in (from..from + 200).step_by(40) {
            events.extend(rig.tick(ms));
        }
        let hits = hits(&to(&events, 1));
        assert_eq!(hits.iter().map(|(mob, _)| *mob).collect::<Vec<_>>(), mobs);
        let first = hits[0].1;
        assert!(first >= 10.0, "{hits:?}");
        let mut heals = healed(&events);
        heals.sort_by_key(|(target, _)| *target);
        let mut want = vec![(alice, (first * 0.1).trunc()), (hers, 3.0)];
        want.sort_by_key(|(target, _)| *target);
        assert_eq!(heals, want);
    };
    // Held unspent as that tick begins, the leech hears its first landing as it lands, and its
    // refresh by the f20 does not hear it again.
    rig.outside(330, |instance, now| {
        instance.apply_effect((alice, alice, None), &path("leech"), Via::Applier, now)
    });
    ticked(&mut rig, 340);
    // Gone by the tick at 600 ms, the leech the f20 puts on anew hears that tick's first landing.
    ticked(&mut rig, 540);
}

// a leech of every hit and a player's knockback guard

/// A leech of every hit heals each landing its holder is named for, and no tick on a foe.
#[test]
fn every_hit_leech_heals_each_landing() {
    use libretrv_content::tables::Leech;
    let path = |name: &str| prefab_key(&format!("abilities/test/rv1_{name}"));
    let leech = Leech {
        health: 0.05,
        energy: 0.0,
        once: false,
        cooldown: 0.0,
    };
    let cost = EffectDetail::Damage(Box::new(DamageOverTime {
        start: hit(200, ""),
        ..over_time()
    }));
    let prefabs = vec![
        refreshable(effect(
            &path("leech"),
            0x232,
            1.1,
            &[],
            EffectDetail::Leech(leech),
        )),
        effect(&path("cost"), 0x138, 0.1, &[], cost),
        burn(0.2, hit(300, "")),
    ];
    let mut leeching = hit(100, "");
    leeching.second_effect = path("leech");
    // An item whose hit's f20 is the leech is ready.
    let bullet = projectile(BULLET, 0x40F, None, leeching.clone(), 0.0);
    let held = [&prefabs[..], &[bullet]].concat();
    let listed =
        AbilityUses::from_uses([shooter(30.0, 1.0)]).with_readiness(&Prefabs::from_prefabs(held));
    assert!(
        listed.engine_ready(SHOOTER),
        "{:?}",
        listed.readiness(SHOOTER)
    );
    let mut rig = Rig::new(Vec::new(), prefabs);
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[MAX_HEALTH] = 10_000.0;
        seed
    });
    rig.join(2);
    let still = unhurt_standing_mob();
    let mobs = rig.mobs(1, still, 3);
    rig.outside(0, |instance, now| instance.sim.spiked(alice, 0.5, now));
    let plain = hit(100, "");
    // A pass of `melee` at `ms`: its hits' amounts and her heals, in order.
    let pass = |rig: &mut Rig, ms, melee: &DamageParameters| {
        let own = Some(crate::EngineMelee {
            hit: melee,
            slot_type: Some(17),
            tags: &[],
        });
        let now = rig.at(ms);
        let damage = (Some(&melee.hit), own);
        let struck =
            (rig.registry).strike_with(SessionId(1), Strike::Ability, damage, now, &|_| true);
        let events = struck.unwrap().events;
        let hits = hits(&to(&events, 1)).into_iter().map(|(_, amount)| amount);
        (hits.collect::<Vec<f64>>(), healed(&events, alice))
    };
    let leeched = |hits: &[f64]| -> Vec<f64> {
        let share = f64::from(0.05_f32);
        hits.iter().map(|amount| (amount * share).trunc()).collect()
    };
    for ms in [400, 900] {
        let (hits, heals) = pass(&mut rig, ms, &leeching);
        assert!(
            hits.len() == 3 && hits.iter().all(|amount| *amount >= 20.0),
            "{hits:?}"
        );
        assert_eq!(heals, leeched(&hits), "at {ms}");
    }
    // Her burn on a mob ticks every 0.2 s from 920 ms while the leech holds, to 2 s.
    let mut events = rig.outside(920, |instance, now| {
        instance.apply_effect((mobs[0], alice, None), BURN, Via::Hit, now)
    });
    for ms in (960..=1_920).step_by(40) {
        events.extend(rig.tick(ms));
    }
    let ticks = (to(&events, 1).into_iter()).filter(|event| {
        matches!(
            event,
            WorldEvent::MobHit {
                form: HitForm::Effect { .. },
                ..
            }
        )
    });
    assert!(ticks.count() >= 4);
    assert!(healed(&events, alice).is_empty());
    let events = rig.outside(1_960, |instance, now| {
        instance.apply_effect((alice, alice, None), &path("cost"), Via::Applier, now)
    });
    assert_eq!(healed(&events, alice), [10.0]);
    for ms in (2_000..=2_400).step_by(40) {
        rig.tick(ms);
    }
    let (hits, heals) = pass(&mut rig, 2_400, &plain);
    assert!(hits.len() == 3 && heals.is_empty(), "{hits:?} {heals:?}");
}

/// The heals of `target` in `events` to session 1, in order.
fn healed(events: &[Outgoing], target: EntityId) -> Vec<f64> {
    let heals = to(events, 1).into_iter().filter_map(|event| match event {
        WorldEvent::Healed {
            target: of, amount, ..
        } if *of == target => Some(*amount),
        _ => None,
    });
    heals.collect()
}

/// A player's knockback guard stops a mob's push and lifts her by its knock-up alone.
#[test]
fn guard_stops_push_keeps_lift() {
    use libretrv_content::tables::DamageModifier;
    let path = |name: &str| prefab_key(&format!("abilities/test/rv1_{name}"));
    let guard = |name: &str, capacity| {
        let guard = DamageModifier {
            damage: 1.0,
            push: 0.0,
            push_floor: 0.0,
            capacity,
            energy: 1.0,
            shows: false,
            types: Vec::new(),
        };
        effect(
            &path(name),
            0x20A,
            60.0,
            &[],
            EffectDetail::DamageModifier(guard),
        )
    };
    let capped = AbilityUse {
        path: path("capped_cast"),
        ..item_burst(&path("capped"))
    };
    let uses = vec![item_burst(&path("guard")), capped];
    let mut rig = Rig::new(uses, vec![guard("guard", -1.0), guard("capped", 0.5)]);
    let abilities = &rig.view().content().abilities;
    // A guard with a capacity runs too, and goes once its hits reach it (`effects::shield`).
    assert!(abilities.engine_ready(BURST) && abilities.engine_ready(&path("capped_cast")));
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[MAX_HEALTH] = 10_000.0;
        seed
    });
    rig.join(2);
    let mob = rig.mob_at(standing_mob(), 3.5, 0.5);
    rig.place(1, 0.5, 0.5);
    // The mob's hit `damage` on her at `ms`: what it took and its push.
    let blow = |rig: &mut Rig, ms, damage| {
        rig.outside(ms, |instance, now| {
            let sim = &mut instance.sim;
            let dealer = sim.dealer_of(mob, None, now).unwrap();
            let hit = Hit {
                dealer,
                damage,
                form: HitForm::Direct,
                tags: &[],
                spike: false,
            };
            let landing = sim.land(alice, &hit, now, Rolls::Never).unwrap();
            let hurt = to(&landing.events, 1)
                .into_iter()
                .find_map(|event| match event {
                    WorldEvent::PlayerHurt { amount, push, .. } => Some((*amount, *push)),
                    _ => None,
                });
            hurt.expect("hurt")
        })
    };
    let pushing = DamageInfo {
        flat: 100,
        knockback_factor: 1.5,
        ..DamageInfo::DEFAULT
    };
    let lifting = DamageInfo {
        flat: 100,
        knockup: 0.5,
        knockback_from: 1_000,
        ..DamageInfo::DEFAULT
    };
    assert_eq!(blow(&mut rig, 100, lifting).1, None);
    let (bare, push) = blow(&mut rig, 500, pushing);
    assert!(push.is_some_and(|push| push[0] < -1.0), "{push:?}");
    rig.outside(600, |instance, now| {
        instance.apply_effect((alice, alice, None), &path("guard"), Via::Applier, now)
    });
    assert_eq!(blow(&mut rig, 900, pushing), (bare, None));
    assert_eq!(
        blow(&mut rig, 1_300, lifting),
        (bare, Some([0.0, 2.5, 0.0]))
    );
}
