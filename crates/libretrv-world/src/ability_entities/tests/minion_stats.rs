//! A minion's live stats, its pools and the absorb, its fuel upgrades and its scale.

use super::*;

/// A minion's pool fills from its absorbs, and its hits take its held mods.
#[test]
fn minion_pool_fills_from_absorbs() {
    use libretrv_content::tables::{Absorb, FuelDef, FuelDefs, FuelMode, HAS_TAG, TagOwner};
    const PECK: &str = "abilities/test/chicken_peck";
    let path = |name: &str| prefab_key(&format!("abilities/test/tr7_{name}"));
    let absorb = |name: &str, kind, to_parent, removes| {
        let absorb = Absorb {
            amount: 1.0,
            kind,
            to_parent,
            removes,
        };
        effect(&path(name), 0x260, 0.1, &[], EffectDetail::Absorb(absorb))
    };
    let finding = |name: &str, owner, absorbs: &str| {
        let pulse = Pulse {
            applies: Applies {
                effect: path(absorbs),
                ..Applies::default()
            },
            period: 100.0,
            ..still_pulse()
        };
        let filter = Filter::Class {
            name: HAS_TAG.to_owned(),
            tag: "t".to_owned(),
            owner,
        };
        Prefab {
            finder: Some(Box::new(Finder {
                filter,
                ..finder_of(-1, 10.0, &[], NONE)
            })),
            ..effect(&path(name), 0x108, -1.0, &[], EffectDetail::Pulse(pulse))
        }
    };
    let harder = EffectDetail::Stats(StatEffect {
        modifiers: vec![Modifier {
            stat: OUTGOING_DAMAGE as i64,
            op: 1,
            amount: 0.75,
            ..cast_slow()
        }],
        holder_is_source: false,
    });
    let peck = brain_swing(
        PECK,
        DamageInfo {
            damage_type: 0,
            factor: 2.0,
            ..DamageInfo::DEFAULT
        },
        MeleeShape::Sphere { radius: 2.0 },
        0.0,
    );
    let golem = Prefab {
        path: path("golem"),
        components: [decoy().components, vec![0x1CC]].concat(),
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: vec![path("golem_find")],
        }),
        lifetime: None,
        ..decoy()
    };
    let also = vec![
        golem,
        finding("golem_find", TagOwner::Shared, "golem_absorb"),
        absorb("golem_absorb", 4, true, false),
        finding("recount", TagOwner::Searcher, "recount_absorb"),
        absorb("recount_absorb", 1, true, false),
        absorb("eaten", 1, false, true),
        effect(&path("harder"), 0x110, -1.0, &[], harder),
        peck,
    ];
    let pool = |max| FuelDef {
        max,
        mode: FuelMode::Keep,
        rate: 0.0,
        flags: Vec::new(),
    };
    let fuels = FuelDefs::from_defs([(1, pool(6.0)), (4, pool(7.0))]);
    let ring = Ring {
        radius: 1.0,
        velocity: [0.0, 4.0, 3.0],
        offset: [0.0, 0.5, 0.0],
    };
    // A 0x140 makes it a holder.
    let tagged = Prefab {
        tags: vec![NO_AGGRO.into(), "t".into()],
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: Vec::new(),
        }),
        ..chicken()
    };
    let (mut rig, alice) = wearing_ring_in(
        (ring, 2),
        (tagged, 12.0),
        (&[], also),
        (&[], |mut content: WorldContent| {
            let key = (prefab_key(THROWN), prefab_key(PECK));
            let swing = swing_path(PECK, 0.8, &[(0.2, "hit_begin"), (0.6, "hit_end")]);
            content.swings = [(key, swing)].into_iter().collect();
            content.with_fuels(fuels)
        }),
    );
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let mob = rig.mob_at(standing_mob(), 6.5, 0.5);
    let told = ring_key(&mut rig, alice, 10);
    let [m1, m2] = [0, 1].map(|at| sown(&told)[at].entity);
    // Pools as the watcher is told of them.
    let pools = |events: &[Outgoing]| -> Vec<(EntityId, u32, f32, f32)> {
        let changed = to(events, 2).into_iter().filter_map(|event| match event {
            WorldEvent::FuelChanged {
                entity,
                kind,
                old,
                new,
                ..
            } => Some((*entity, *kind, *old, *new)),
            _ => None,
        });
        changed.collect()
    };
    let apply = |rig: &mut Rig, holder, name: &str, ms| {
        rig.outside(ms, |instance, now| {
            let sim = &mut instance.sim;
            sim.apply((holder, alice, None), &path(name), Via::Applier, now)
        })
    };
    let marked = apply(&mut rig, m1, "harder", 20).events;
    let sheet =
        |e: &&WorldEvent| matches!(e, WorldEvent::MobSheetChanged { mob, .. } if *mob == m1);
    assert!(to(&marked, 2).iter().any(sheet), "{marked:?}");
    let born = rig.spawn(
        EntitySpawn::new(&path("golem"), [0.5, GROUND, 2.5], alice),
        30,
    );
    let g = sown(&born)[0].entity;
    assert_eq!(pools(&born), [(g, 4, 0.0, 1.0), (g, 4, 1.0, 2.0)]);
    let recounted = apply(&mut rig, alice, "recount", 40).events;
    assert_eq!(
        pools(&recounted),
        [(alice, 1, 0.0, 1.0), (alice, 1, 1.0, 2.0)]
    );
    // Each chicken's first hit on the mob.
    let mut first: BTreeMap<EntityId, f64> = BTreeMap::new();
    let mut ms = 50;
    while first.len() < 2 && ms < 6_000 {
        ms += 40;
        for event in to(&rig.tick(ms), 1) {
            if let WorldEvent::MobHit {
                mob: hit,
                attacker,
                amount,
                ..
            } = event
                && *hit == mob
            {
                first.entry(*attacker).or_insert(*amount);
            }
        }
    }
    // Stat 0 * f12 * stat 12: 50 * 2 * 1, and * 1.75 under the mod.
    assert_eq!(
        (first.get(&m1), first.get(&m2)),
        (Some(&175.0), Some(&100.0))
    );
    let eaten = apply(&mut rig, m1, "eaten", ms + 10).events;
    assert_eq!(pools(&eaten), [(alice, 1, 2.0, 3.0)]);
    assert_eq!(
        gone(&rig.tick(ms + 40))
            .into_iter()
            .map(|(id, _)| id)
            .collect::<Vec<_>>(),
        [m1]
    );
}

// a minion's fuel upgrades and its scale

/// A minion's fuel upgrades stack once each, and its scale applies once.
#[test]
fn minion_fuel_upgrades_stack_once() {
    use libretrv_content::tables::{FuelDef, FuelDefs, FuelMode, FuelUpgrade, FuelUpgrades};
    const PECK: &str = "abilities/test/chicken_peck";
    let path = |name: &str| prefab_key(&format!("abilities/test/tr8_{name}"));
    let add = |stat: usize, amount| Modifier {
        stat: stat as i64,
        op: 1,
        amount,
        ..cast_slow()
    };
    let later = |level| FuelUpgrade {
        level,
        mods: vec![add(OUTGOING_DAMAGE, 0.75), add(2, 5000.0)],
        effects: vec![path("grow")],
        action_time: None,
    };
    let first = FuelUpgrade {
        mods: vec![add(OUTGOING_DAMAGE, 4.5)],
        effects: Vec::new(),
        ..later(0.0)
    };
    let upgrades = FuelUpgrades {
        kind: 4,
        upgrades: vec![first, later(1.0), later(2.0)],
    };
    let mut golem = chicken();
    if let Some(stats) = &mut golem.stats {
        stats[0] = 10.0;
        stats[OUTGOING_DAMAGE] = 0.5;
    }
    let golem = Prefab {
        path: path("golem"),
        components: [golem.components.clone(), vec![0x140, 0x1CC, 0x20E]].concat(),
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: Vec::new(),
        }),
        upgrades: Some(upgrades),
        ..golem
    };
    let (grow, fill) = (
        EffectDetail::Resize {
            factor: 1.2,
            other_parts: false,
        },
        EffectDetail::Fuel {
            kind: 4,
            amount: 1.0,
        },
    );
    let peck = brain_swing(
        PECK,
        DamageInfo {
            damage_type: 0,
            factor: 2.0,
            ..DamageInfo::DEFAULT
        },
        MeleeShape::Sphere { radius: 2.0 },
        0.0,
    );
    let prefabs = vec![
        golem,
        effect(&path("grow"), 0x156, -1.0, &[], grow),
        effect(&path("fill"), 0x20C, 0.1, &[], fill),
        peck,
    ];
    let pool = FuelDef {
        max: 7.0,
        mode: FuelMode::Keep,
        rate: 0.0,
        flags: Vec::new(),
    };
    let mut rig = Rig::with_content(Vec::new(), prefabs, |mut content: WorldContent| {
        let key = (path("golem"), prefab_key(PECK));
        let swing = swing_path(PECK, 0.8, &[(0.2, "hit_begin"), (0.6, "hit_end")]);
        content.swings = [(key, swing)].into_iter().collect();
        content.with_fuels(FuelDefs::from_defs([(4, pool)]))
    });
    let alice = rig.join(1);
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let mob = rig.mob_at(standing_mob(), 6.5, 0.5);
    let [g1, g2] = [(20, -0.5), (30, 1.5)].map(|(ms, z)| {
        let born = rig.spawn(
            EntitySpawn::new(&path("golem"), [4.5, GROUND, z], alice),
            ms,
        );
        let g = sown(&born)[0].entity;
        // Its upgrade 0 in its birth's frame, its source itself.
        let first = to(&born, 2).into_iter().find_map(|event| match event {
            WorldEvent::MobSheetChanged { mob, change } if *mob == g => Some(change.clone()),
            _ => None,
        });
        let added: Vec<(i64, f32, i64)> = (first.expect("upgrade 0").added.iter())
            .map(|(_, entry)| (entry.modifier.stat, entry.modifier.amount, entry.source))
            .collect();
        assert_eq!(added, [(OUTGOING_DAMAGE as i64, 4.5, g.0 as i64)]);
        g
    });
    let mut filled = Vec::new();
    for ms in [40, 50] {
        filled.extend(rig.outside(ms, |instance, now| {
            let fill = path("fill");
            instance
                .sim
                .apply((g2, alice, None), &fill, Via::Applier, now)
                .events
        }));
    }
    let watched = to(&filled, 2);
    let health: Vec<f64> = (watched.iter())
        .filter_map(|event| match event {
            WorldEvent::MobHealth { mob, health } if *mob == g2 => Some(*health),
            _ => None,
        })
        .collect();
    assert_eq!(health, [5_100.0, 10_100.0]);
    let sizes: Vec<(f32, Option<[f32; 3]>)> = (watched.iter())
        .filter_map(|event| match event {
            WorldEvent::Scaled {
                entity,
                scale,
                bounds,
                ..
            } if *entity == g2 => Some((*scale, *bounds)),
            _ => None,
        })
        .collect();
    assert_eq!(sizes.len(), 1, "{sizes:?}");
    assert!(near(sizes[0].0, 1.2) && near(sizes[0].1.unwrap()[1], 1.2));
    // Each golem's first hit on the mob: stat 0 * f12 * stat 12, 10 * 2 * 5 and 10 * 2 * 6.5.
    let mut first: BTreeMap<EntityId, f64> = BTreeMap::new();
    let mut ms = 60;
    while first.len() < 2 && ms < 6_000 {
        ms += 40;
        for event in to(&rig.tick(ms), 1) {
            if let WorldEvent::MobHit {
                mob: hit,
                attacker,
                amount,
                ..
            } = event
                && *hit == mob
            {
                first.entry(*attacker).or_insert(*amount);
            }
        }
    }
    assert_eq!(
        (first.get(&g1), first.get(&g2)),
        (Some(&100.0), Some(&130.0))
    );
}
