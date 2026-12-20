//! Mobs against a player's minions, and a minion's hits.

use super::*;

/// Mobs fight a player's minion of 0x02 f6, its lure first, and never one without.
#[test]
fn mobs_fight_lure_minions_first() {
    use crate::mobs::{MobAttack, firefly_attack, firefly_bullet};

    let path = |name: &str| prefab_key(&format!("abilities/test/so8_{name}"));
    let mut stats = vec![0.0; STAT_COUNT];
    stats[2] = 1000.0;
    stats[crate::combat::INCOMING_DAMAGE] = 1.0;
    let dying = EffectDetail::Trigger(Trigger {
        on_death: true,
        ..hearing(Applies {
            effect: path("fall"),
            by_holder: true,
            ..Applies::default()
        })
    });
    // Each of a mob's body (`Body::MOB`).
    let minion = |name: &str, hittable, inline: Vec<InlineEffect>, effects: Vec<String>| Prefab {
        path: path(name),
        hittable,
        health: Some(100.0),
        stats: Some(stats.clone()),
        rigid_body: Some(RigidBody {
            mask: 208,
            group: 4,
            aabb: None,
            capsule: Some(BodyCapsule {
                radius: 0.8,
                height: 1.8,
            }),
            parts: Vec::new(),
        }),
        at_spawn: Some(AtSpawn { inline, effects }),
        lifetime: None,
        ..decoy()
    };
    let dying = InlineEffect {
        class: "combateventeffectspawner".into(),
        effects: Vec::new(),
        prefab: Some(Box::new(effect(
            &format!("{}#0", path("w")),
            0x12C,
            -1.0,
            &[],
            dying,
        ))),
    };
    let half = StatEffect {
        modifiers: vec![modifier(
            crate::combat::INCOMING_DAMAGE as i64,
            crate::stats::op::MULTIPLY,
            0.5,
            "half",
        )],
        holder_is_source: false,
    };
    let burn = |name: &str, flat| {
        let damage = DamageOverTime {
            start: hit(flat, ""),
            ..over_time()
        };
        effect(
            &path(name),
            0x138,
            0.1,
            &[],
            EffectDetail::Damage(Box::new(damage)),
        )
    };
    let prefabs = vec![
        minion("w", true, vec![dying], vec![path("half")]),
        minion("l", false, Vec::new(), Vec::new()),
        minion("remains", false, Vec::new(), Vec::new()),
        effect(&path("half"), 0x110, -1.0, &[], EffectDetail::Stats(half)),
        spawner(&path("fall"), &path("remains"), &[]),
        Prefab {
            tags: vec![NO_AGGRO.into()],
            ..bare(&path("calm"), 4.0)
        },
        burn("burn", 10),
        burn("lethal", 1_000),
        decoy(),
        firefly_bullet(),
    ];
    let mut rig = Rig::new(Vec::new(), prefabs);
    let alice = rig.join(1);
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    // Both mobs of physical damage 30: a swing or a bullet deals 30 (its stat 0 times 1).
    let hitting = |seed: MobSeed| {
        let mut values: [f32; crate::stats::STAT_COUNT] =
            std::array::from_fn(|stat| seed.stats.stat(stat));
        values[crate::combat::PHYSICAL_DAMAGE] = 30.0;
        MobSeed {
            stats: crate::combat::CombatStats::from_values(values),
            ..seed
        }
    };
    let m = rig.mob_at(hitting(testmob()), 8.5, 0.5);
    let shooting = standing_mob().with_attack(MobAttack::Ranged(firefly_attack()));
    let shooter = rig.mob_at(hitting(shooting), 12.5, 6.5);
    // Bob far off, out of the fight.
    rig.place(2, -40.5, 0.5);
    let born = |rig: &mut Rig, prefab: &str, x: f32, ms| {
        let events = rig.spawn(EntitySpawn::new(prefab, [x, GROUND, 0.5], alice), ms);
        sown(&events)[0].entity
    };
    let (w, l) = (
        born(&mut rig, &path("w"), 5.5, 0),
        born(&mut rig, &path("l"), 9.5, 0),
    );
    // m's chases and its landings on `of`, told to Alice at each tick of `span`.
    let run = |rig: &mut Rig, span: std::ops::RangeInclusive<u64>, of: EntityId| {
        let (mut chased, mut landed) = (Vec::new(), Vec::new());
        for ms in span.step_by(40) {
            for event in to(&rig.tick(ms), 1) {
                match event {
                    WorldEvent::MobState {
                        mob,
                        state: MobState::Chase { target },
                    } if *mob == m => chased.push(*target),
                    WorldEvent::MobHit {
                        mob,
                        attacker,
                        amount,
                        ..
                    } if *mob == of && *attacker == m => landed.push((ms, *amount)),
                    _ => {}
                }
            }
        }
        (chased, landed)
    };
    let (chased, landed) = run(&mut rig, 40..=3_000, w);
    let mut all = chased.clone();
    assert_eq!(chased, [w]);
    // Its 30, at half.
    let Some(&(first, 15.0)) = landed.first() else {
        panic!("{landed:?}");
    };
    let apply = |rig: &mut Rig, holder, name: &str, caster, ms| {
        rig.outside(ms, |instance, now| {
            let put = instance
                .sim
                .apply((holder, caster, None), &path(name), Via::Applier, now);
            put.events
        })
    };
    let calm = first + 40;
    apply(&mut rig, w, "calm", alice, calm);
    let (chased, landed) = run(&mut rig, calm + 40..=calm + 2_400, w);
    all.extend(&chased);
    assert_eq!((&chased[..], &landed[..]), (&[alice][..], &[][..]));
    let at_lure = calm + 2_440;
    let lured = rig.spawn(EntitySpawn::new(DECOY, [1.5, GROUND, 0.5], alice), at_lure);
    let lure = sown(&lured)[0].entity;
    let pulled = to(&lured, 1).into_iter().any(|event| {
        matches!(event, WorldEvent::MobState { mob, state: MobState::Chase { target } }
            if *mob == m && *target == lure)
    });
    assert!(pulled, "{lured:?}");
    // m's damage over time: nothing on l, and w killed once its calm is over.
    let hurt = |events: &[Outgoing], of: EntityId| {
        to(events, 1).into_iter().find_map(|event| match event {
            WorldEvent::MobHit { mob, died, .. } if *mob == of => Some(*died),
            _ => None,
        })
    };
    let after = calm + 4_040;
    let on_l = [apply(&mut rig, l, "burn", m, after), rig.tick(after + 40)].concat();
    assert_eq!(hurt(&on_l, l), None);
    // The shooter's bullet along -x at w's middle: it passes l and lands on w at half.
    let speed = firefly_attack().speed;
    let mut shot = rig.outside(after + 80, |instance, now| {
        let (sim, blocks) = instance.sim_and_blocks();
        let way = (shooter, [12.5, GROUND + 0.55, 0.5], [-speed, 0.0, 0.0]);
        sim.mob_shot(&blocks, way, now)
    });
    for ms in (after + 120..=after + 360).step_by(40) {
        shot.extend(rig.tick(ms));
    }
    let landings: Vec<(EntityId, f64)> = to(&shot, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::MobHit {
                mob,
                attacker,
                amount,
                ..
            } if *attacker == shooter => Some((*mob, *amount)),
            _ => None,
        })
        .collect();
    assert_eq!(landings, [(w, 15.0)], "{shot:?}");
    let on_w = apply(&mut rig, w, "lethal", m, after + 400);
    assert_eq!(hurt(&on_w, w), Some(true));
    let fell = rig.outside(after + 400, |instance, _| instance.sim.ents.place[&w].at);
    let spawned = rig.tick(after + 440);
    let remains = sown(&spawned);
    let [remains] = remains[..] else {
        panic!("{remains:?}");
    };
    assert_eq!(remains.prefab, path("remains"));
    assert_eq!(
        (remains.position[0], remains.position[2]),
        (fell[0], fell[2])
    );
    all.extend(run(&mut rig, after + 480..=after + 1_320, w).0);
    assert!(!all.contains(&l), "{all:?}");
}

/// A minion's hits are its owner's, and her spawn of f9 false is born `noloot`.
#[test]
fn minion_hits_count_for_owner() {
    use libretrv_content::tables::{FuelDef, FuelDefs, FuelMode};
    let path = |name: &str| prefab_key(&format!("abilities/test/so9_{name}"));
    let hears = EffectDetail::Trigger(Trigger {
        on_dealt: true,
        dealt_tag: "t".into(),
        ..hearing(Applies {
            effect: path("gain"),
            ..Applies::default()
        })
    });
    let mut born = spawner(&path("born"), &path("w"), &[]);
    if let Some(EffectDetail::Spawn(spawn)) = born.effect.as_mut().map(|e| &mut e.detail) {
        spawn.flags[1] = false;
    }
    let burn = DamageOverTime {
        tick: hit(10, ""),
        interval: 0.5,
        ..over_time()
    };
    // Of a mob's outgoing factor, which its hits read.
    let mut stats = vec![0.0; STAT_COUNT];
    stats[2] = 1.0;
    stats[crate::combat::OUTGOING_DAMAGE] = 1.0;
    let prefabs = vec![
        Prefab {
            path: path("w"),
            stats: Some(stats),
            at_spawn: None,
            lifetime: None,
            ..decoy()
        },
        effect(&path("hears"), 0x12C, -1.0, &[], hears),
        effect(
            &path("gain"),
            0x20C,
            0.0,
            &[],
            EffectDetail::Fuel {
                kind: 9,
                amount: 1.0,
            },
        ),
        born,
        Prefab {
            tags: vec!["t".into()],
            ..effect(
                &path("burn"),
                0x138,
                2.0,
                &[],
                EffectDetail::Damage(Box::new(burn)),
            )
        },
    ];
    let pool = FuelDef {
        max: 5.0,
        mode: FuelMode::Keep,
        rate: 0.0,
        flags: Vec::new(),
    };
    let fuels = FuelDefs::from_defs([(9, pool)]);
    let mut rig = Rig::with_content(Vec::new(), prefabs, |content| content.with_fuels(fuels));
    let (alice, _) = (rig.join(1), rig.join(2));
    let mob = rig.mob_at(standing_mob(), 4.5, 0.5);
    rig.place(1, 0.5, 0.5);
    rig.place(2, -40.5, 0.5);
    let apply = |rig: &mut Rig, (holder, caster), name: &str, ms| {
        rig.outside(ms, |instance, now| {
            instance.apply_effect((holder, caster, None), &path(name), Via::Hit, now)
        })
    };
    apply(&mut rig, (alice, alice), "hears", 0);
    let hers = apply(&mut rig, (alice, alice), "born", 0);
    let [w] = sown(&hers)[..] else {
        panic!("{hers:?}");
    };
    assert_eq!(w.tags, [NO_LOOT]);
    let w = w.entity;
    let theirs = apply(&mut rig, (mob, mob), "born", 0);
    let [kept] = sown(&theirs)[..] else {
        panic!("{theirs:?}");
    };
    assert!(kept.tags.is_empty());
    let kept = kept.entity;
    // Alice's pool 9 as each of `events` changes it.
    let changes = |events: &[Outgoing]| -> Vec<(f32, f32)> {
        let changed = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::FuelChanged {
                entity,
                kind: 9,
                old,
                new,
                ..
            } if *entity == alice => Some((*old, *new)),
            _ => None,
        });
        changed.collect()
    };
    let burnt = apply(&mut rig, (mob, w), "burn", 100);
    assert!(changes(&burnt).is_empty());
    apply(&mut rig, (alice, kept), "burn", 100);
    let mut seen = Vec::new();
    for ms in (140..=680).step_by(40) {
        let events = rig.tick(ms);
        let landed = to(&events, 1).into_iter().any(|event| {
            matches!(event, WorldEvent::MobHit { mob: m, attacker, .. } if *m == mob && *attacker == w)
        });
        let theirs = to(&events, 1).into_iter().any(
            |event| matches!(event, WorldEvent::PlayerHurt { attacker, .. } if *attacker == kept),
        );
        assert!(!theirs, "{events:?}");
        seen.push((ms, landed, changes(&events)));
    }
    let first = seen
        .iter()
        .position(|(_, landed, _)| *landed)
        .expect("a tick");
    let gained: Vec<(f32, f32)> = seen.iter().flat_map(|(_, _, c)| c.clone()).collect();
    assert_eq!(gained, [(0.0, 1.0)], "{seen:?}");
    assert_eq!(seen[first + 1].2, [(0.0, 1.0)], "{seen:?}");
}
