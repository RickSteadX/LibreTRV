//! Deaths near a holder and of it.

use super::*;

/// A hostile death near the holder and a minion's drain death fire their triggers.
#[test]
fn nearby_and_drain_deaths_fire_triggers() {
    use libretrv_content::tables::{Drain, FuelDef, FuelDefs, FuelMode};
    let path = |name: &str| prefab_key(&format!("abilities/test/tr6_{name}"));
    let fuel = |kind, amount| EffectDetail::Fuel { kind, amount };
    let trigger = |effect: &str, on_death, on_near_death| {
        EffectDetail::Trigger(Trigger {
            on_death,
            on_near_death,
            ..hearing(Applies {
                effect: path(effect),
                ..Applies::default()
            })
        })
    };
    let find = Pulse {
        applies: Applies {
            effect: path("spend"),
            ..Applies::default()
        },
        period: 100.0,
        ..still_pulse()
    };
    let owner = Finder {
        shape: None,
        types: vec![0],
        everywhere: true,
        ..finder_of(1, 1.0, &[IS_OWNER], NONE)
    };
    let drain = Drain {
        period: 1.0,
        health: 1_000,
        ..Drain::default()
    };
    let prefabs = vec![
        Prefab {
            path: path("minion"),
            lifetime: None,
            ..decoy()
        },
        effect(&path("near"), 0x12C, -1.0, &[], {
            let mut near = trigger("soul", false, true);
            if let EffectDetail::Trigger(near) = &mut near {
                near.blocked_tags = vec!["noxp".into()];
            }
            near
        }),
        effect(&path("soul"), 0x20C, 0.0, &[], fuel(6, 1.0)),
        effect(
            &path("dying"),
            0x12C,
            -1.0,
            &[],
            trigger("find", true, false),
        ),
        Prefab {
            finder: Some(Box::new(owner)),
            ..effect(&path("find"), 0x108, -1.0, &[], EffectDetail::Pulse(find))
        },
        effect(&path("spend"), 0x20C, 0.0, &[], fuel(1, -1.0)),
        effect(&path("drain"), 0x25E, -1.0, &[], EffectDetail::Drain(drain)),
        bare(&path("mark"), -1.0),
    ];
    let pool = |max| FuelDef {
        max,
        mode: FuelMode::Keep,
        rate: 0.0,
        flags: Vec::new(),
    };
    let fuels = FuelDefs::from_defs([(1, pool(6.0)), (6, pool(3.0))]);
    let mut rig = Rig::with_content(Vec::new(), prefabs, |content| content.with_fuels(fuels));
    let (alice, _) = (rig.join(1), rig.join(2));
    let near = rig.mob_at(standing_mob(), 15.5, 0.5);
    let far = rig.mob_at(standing_mob(), 25.5, 0.5);
    let noxp = MobSeed {
        prefab: Some(Arc::default()),
        tags: vec!["noxp".into()],
        ..standing_mob()
    };
    let tagged = rig.mob_at(noxp, 8.5, 0.5);
    rig.place(1, 0.5, 0.5);
    let spawned = rig.spawn(
        EntitySpawn::new(&path("minion"), [0.5, GROUND, 2.5], alice),
        0,
    );
    let minion = sown(&spawned)[0].entity;
    let apply = |rig: &mut Rig, holder, name: &str, ms| {
        rig.outside(ms, |instance, now| {
            let sim = &mut instance.sim;
            sim.apply((holder, alice, None), &path(name), Via::Applier, now)
        })
    };
    apply(&mut rig, alice, "near", 100);
    apply(&mut rig, minion, "dying", 100);
    rig.outside(100, |instance, now| {
        instance.sim.change_fuel(alice, 1, 3.0, now)
    });
    // Alice's pools as each of `events` changes them.
    let changes = |events: &[Outgoing]| -> Vec<(u32, f32, f32)> {
        let changed = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::FuelChanged {
                entity,
                kind,
                old,
                new,
                ..
            } if *entity == alice => Some((*kind, *old, *new)),
            _ => None,
        });
        changed.collect()
    };
    let blow = flat_hit(1_000_000_000);
    // The `noxp` mob's death is heard too: f30 is not read on a death (`FUN_140655a20`, its
    // tests in the hit gate `FUN_1406551e0` alone).
    for (mob, x, ms, gained) in [
        (near, 16.5, 200, vec![(6, 0.0, 1.0)]),
        (far, 26.5, 300, vec![]),
        (tagged, 9.5, 350, vec![(6, 1.0, 2.0)]),
    ] {
        rig.place(2, x, 0.5);
        let now = rig.at(ms);
        let struck = rig
            .registry
            .strike(SessionId(2), Strike::Ability, Some(&blow), now, &|_| true);
        let struck = struck.unwrap().events;
        let died = |e: &&WorldEvent| matches!(e, WorldEvent::MobHit { died: true, mob: m, .. } if *m == mob);
        assert!(to(&struck, 1).iter().any(died));
        assert!(changes(&struck).is_empty());
        assert_eq!(changes(&rig.tick(ms + 40)), gained, "{ms}");
    }
    // The drain's death: her pool 1 down at the next tick, once.
    let drained = apply(&mut rig, minion, "drain", 400).events;
    assert!(changes(&drained).is_empty());
    let dead = apply(&mut rig, minion, "mark", 420);
    assert_eq!(dead.outcome(), Some(&Outcome::Refused(Refusal::NoHolder)));
    assert_eq!(changes(&rig.tick(440)), [(1, 3.0, 2.0)]);
    let later: Vec<Outgoing> = (12..20).flat_map(|tick| rig.tick(tick * 40)).collect();
    assert!(changes(&later).is_empty());
    let gone = apply(&mut rig, minion, "mark", 820);
    assert_eq!(gone.outcome(), Some(&Outcome::Refused(Refusal::NoHolder)));
}

/// The Tomb Raiser's passive: an f17 trigger hears its holder's kill of a mob, by its own hit, its
/// bullet or its damage over time. It does not hear its minion's (`FUN_140655a20`: the killer is
/// the holder). f22 gates on the dead mob's tags.
#[test]
fn kill_fires_killers_f17_trigger() {
    use libretrv_content::tables::{FuelDef, FuelDefs, FuelMode};
    let path = |name: &str| prefab_key(&format!("abilities/test/sp3_{name}"));
    let kills = |gain: &str, dead_tag: &str| {
        EffectDetail::Trigger(Trigger {
            on_kill: true,
            dead_tag: dead_tag.into(),
            ..hearing(by_holder(&path(gain)))
        })
    };
    let fuel = |kind| EffectDetail::Fuel { kind, amount: 1.0 };
    let lethal = 1_000_000_000;
    let burn = DamageOverTime {
        tick: hit(lethal, ""),
        interval: 0.5,
        ..over_time()
    };
    let drain = Drain {
        period: 1.0,
        health: 1_000,
        ..Drain::default()
    };
    // Of a mob's outgoing factor, which its minion's hits read.
    let mut stats = vec![0.0; STAT_COUNT];
    stats[2] = 1.0;
    stats[crate::combat::OUTGOING_DAMAGE] = 1.0;
    let prefabs = vec![
        projectile(
            BULLET,
            0x40F,
            Some(MeleeShape::Sphere { radius: 0.25 }),
            hit(lethal, ""),
            0.0,
        ),
        effect(&path("kills"), 0x12C, -1.0, &[], kills("gain", "")),
        effect(&path("zq_kills"), 0x12C, -1.0, &[], kills("zq_gain", "zq")),
        effect(&path("gain"), 0x20C, 0.0, &[], fuel(9)),
        effect(&path("zq_gain"), 0x20C, 0.0, &[], fuel(8)),
        spawner(&path("born"), &path("w"), &[]),
        Prefab {
            path: path("w"),
            stats: Some(stats),
            at_spawn: None,
            lifetime: None,
            ..decoy()
        },
        effect(
            &path("burn"),
            0x138,
            2.0,
            &[],
            EffectDetail::Damage(Box::new(burn)),
        ),
        effect(&path("drain"), 0x25E, -1.0, &[], EffectDetail::Drain(drain)),
    ];
    let pool = FuelDef {
        max: 9.0,
        mode: FuelMode::Keep,
        rate: 0.0,
        flags: Vec::new(),
    };
    let fuels = FuelDefs::from_defs([(8, pool.clone()), (9, pool)]);
    let mut rig = Rig::with_content(vec![shooter(30.0, 1.0)], prefabs, |content| {
        content.with_fuels(fuels)
    });
    let (alice, _) = (rig.join(1), rig.join(2));
    let zq = MobSeed {
        prefab: Some(Arc::default()),
        tags: vec!["zq".into()],
        ..standing_mob()
    };
    let [shot, struck, burnt, minions, tagged] = [
        rig.mob_at(standing_mob(), 4.5, 0.5),
        rig.mob_at(standing_mob(), 20.5, 0.5),
        rig.mob_at(standing_mob(), 40.5, 0.5),
        rig.mob_at(standing_mob(), 60.5, 0.5),
        rig.mob_at(zq, 80.5, 0.5),
    ];
    rig.place(1, 0.5, 0.5);
    rig.place(2, -40.5, 0.5);
    let apply = |rig: &mut Rig, (holder, caster), name: &str, ms| {
        rig.outside(ms, |instance, now| {
            instance.apply_effect((holder, caster, None), &path(name), Via::Applier, now)
        })
    };
    apply(&mut rig, (alice, alice), "kills", 0);
    apply(&mut rig, (alice, alice), "zq_kills", 0);
    let hers = apply(&mut rig, (alice, alice), "born", 0);
    let w = sown(&hers)[0].entity;
    // Alice's pools 8 and 9 as `events` change them, and whether `mob` died among them.
    let changes = |events: &[Outgoing]| -> Vec<(u32, f32, f32)> {
        let changed = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::FuelChanged {
                entity,
                kind,
                old,
                new,
                ..
            } if *entity == alice => Some((*kind, *old, *new)),
            _ => None,
        });
        changed.collect()
    };
    let died = |events: &[Outgoing], mob| {
        to(events, 1).into_iter().any(
            |event| matches!(event, WorldEvent::MobHit { died: true, mob: m, .. } if *m == mob),
        )
    };
    let ticks = |rig: &mut Rig, from: u64, until: u64| -> Vec<Outgoing> {
        (from..until)
            .step_by(40)
            .flat_map(|ms| rig.tick(ms))
            .collect()
    };
    let blow = flat_hit(lethal);
    let strike = |rig: &mut Rig, ms| {
        let now = rig.at(ms);
        let struck =
            (rig.registry).strike(SessionId(1), Strike::Ability, Some(&blow), now, &|_| true);
        struck.unwrap().events
    };
    // Her bullet's kill.
    let mut fired = rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, 100);
    fired.extend(ticks(&mut rig, 140, 500));
    assert!(died(&fired, shot));
    assert_eq!(changes(&fired), [(9, 0.0, 1.0)]);
    // Her own hit's, heard at the next tick.
    rig.place(1, 21.5, 0.5);
    let hit = strike(&mut rig, 500);
    assert!(died(&hit, struck) && changes(&hit).is_empty());
    assert_eq!(changes(&rig.tick(540)), [(9, 1.0, 2.0)]);
    // Her damage over time's.
    let mut over = apply(&mut rig, (burnt, alice), "burn", 600);
    over.extend(ticks(&mut rig, 640, 1_300));
    assert!(died(&over, burnt));
    assert_eq!(changes(&over), [(9, 2.0, 3.0)]);
    // Her minion's burn, its dealer the minion as for its own swing: her f17 does not fire, but
    // the kill is hers.
    rig.registry.take_acts();
    let mut theirs = apply(&mut rig, (minions, w), "burn", 1_300);
    theirs.extend(ticks(&mut rig, 1_340, 2_000));
    assert!(died(&theirs, minions), "{theirs:?}");
    assert!(changes(&theirs).is_empty(), "{theirs:?}");
    let acts = rig.registry.take_acts();
    let killed = |(_, act): &&(SessionId, Act)| matches!(act, Act::Killed { .. });
    let killers: Vec<_> = acts.iter().filter(killed).map(|(by, _)| *by).collect();
    assert_eq!(killers, [SessionId(1)]);
    // A `zq` mob's: both triggers.
    rig.place(1, 81.5, 0.5);
    let mut hit = strike(&mut rig, 2_000);
    hit.extend(rig.tick(2_040));
    assert!(died(&hit, tagged));
    assert_eq!(changes(&hit), [(9, 3.0, 4.0), (8, 0.0, 1.0)]);
    // Her minion's death by drain: nothing.
    let mut drained = apply(&mut rig, (w, alice), "drain", 2_100);
    drained.extend(ticks(&mut rig, 2_140, 3_000));
    assert!(changes(&drained).is_empty());
    let gone = rig.outside(3_000, |instance, now| {
        let sim = &mut instance.sim;
        sim.apply((w, alice, None), &path("gain"), Via::Applier, now)
    });
    assert_eq!(gone.outcome(), Some(&Outcome::Refused(Refusal::NoHolder)));
}

/// EV9: in a PvP world a player's bullet lands on another player's pet of 0x02 f6 as a mob's hit
/// would. The kill fires the killer's f17, since the pet holds a brain (`FUN_140655a20`). Out of
/// PvP the bullet passes it.
#[test]
fn pvp_pet_kill_fires_f17() {
    use libretrv_content::tables::{FuelDef, FuelDefs, FuelMode};
    let path = |name: &str| prefab_key(&format!("abilities/test/ev9_{name}"));
    let kills = EffectDetail::Trigger(Trigger {
        on_kill: true,
        ..hearing(by_holder(&path("gain")))
    });
    let gain = EffectDetail::Fuel {
        kind: 9,
        amount: 1.0,
    };
    let lethal = hit(1_000_000_000, "");
    // Of 1 health, which takes a hit whole.
    let mut stats = vec![0.0; STAT_COUNT];
    stats[2] = 1.0;
    stats[crate::combat::INCOMING_DAMAGE] = 1.0;
    let prefabs = vec![
        projectile(
            BULLET,
            0x40F,
            Some(MeleeShape::Sphere { radius: 0.25 }),
            lethal,
            0.0,
        ),
        effect(&path("kills"), 0x12C, -1.0, &[], kills),
        effect(&path("gain"), 0x20C, 0.0, &[], gain),
        spawner(&path("born"), &path("pet"), &[]),
        Prefab {
            path: path("pet"),
            hittable: true,
            stats: Some(stats),
            at_spawn: None,
            lifetime: None,
            rigid_body: Some(RigidBody {
                mask: 208,
                group: 4,
                aabb: None,
                capsule: Some(BodyCapsule {
                    radius: 0.5,
                    height: 0.5,
                }),
                parts: Vec::new(),
            }),
            ..decoy()
        },
    ];
    let pool = FuelDef {
        max: 9.0,
        mode: FuelMode::Keep,
        rate: 0.0,
        flags: Vec::new(),
    };
    let fuels = FuelDefs::from_defs([(9, pool)]);
    let mut rig = Rig::with_content(vec![shooter(30.0, 1.0)], prefabs, |content| {
        content.with_fuels(fuels)
    });
    let (alice, bob) = (rig.join(1), rig.join(2));
    rig.place(1, 0.5, 0.5);
    rig.place(2, 4.5, 0.5);
    let apply = |rig: &mut Rig, (holder, caster), name: &str, ms| {
        rig.outside(ms, |instance, now| {
            instance.apply_effect((holder, caster, None), &path(name), Via::Applier, now)
        })
    };
    apply(&mut rig, (alice, alice), "kills", 0);
    let pet = sown(&apply(&mut rig, (bob, bob), "born", 0))[0].entity;
    rig.place(2, -40.5, 0.5);
    let gained = |events: &[Outgoing]| {
        to(events, 1).into_iter().any(|event| {
            matches!(event, WorldEvent::FuelChanged { entity, kind: 9, .. } if *entity == alice)
        })
    };
    // Her bullet along +x through the pet at `ms`, and the ticks of the 0.4 s after.
    let shoot = |rig: &mut Rig, ms: u64| {
        let mut events = rig.fire(alice, [0.5, 32.5, 0.5], [1.0, 0.0, 0.0], 1, ms);
        for at in (ms + 40..ms + 400).step_by(40) {
            events.extend(rig.tick(at));
        }
        events
    };
    let alive = |rig: &mut Rig| {
        rig.outside(0, |instance, _| {
            let vitals = instance.sim.ents.vitals.get(&pet);
            vitals.is_some_and(Vitals::alive)
        })
    };
    // Out of PvP her bullet passes Bob's pet.
    let passed = shoot(&mut rig, 100);
    assert!(alive(&mut rig) && !gained(&passed), "{passed:?}");
    // In PvP it kills the pet, and her f17 fires.
    rig.pvp();
    let killed = shoot(&mut rig, 1_000);
    assert!(!alive(&mut rig), "{killed:?}");
    assert!(gained(&killed), "{killed:?}");
}
