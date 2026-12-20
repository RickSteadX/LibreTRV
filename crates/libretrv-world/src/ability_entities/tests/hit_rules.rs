//! A shaped hit's block part, a player's own costs and its re-apply by its base's rule.

use super::*;

/// A shaped hit's block part wears the tufts in its wedge, and a player's shaped hit can crit.
#[test]
fn shaped_hit_wears_wedge_tufts() {
    use libretrv_content::tables::{BlockPart, ShapedHit};
    let path = |name: &str| prefab_key(&format!("abilities/test/rv2_{name}"));
    let mut damage = hit(100, "");
    (damage.hit.critical, damage.hit.block_damage) = (0.5, 10);
    // The largest roll the dice give is 1 - 2^-24; a mob's roll is 1.0.
    (damage.hit.power, damage.hit.critical_chance) = (Some(100), 1.0 - f32::EPSILON / 2.0);
    let part = BlockPart {
        hardness: [100, 100],
        refused_flags: 0,
        shape: MeleeShape::Wedge {
            near: 0.5,
            far: 3.5,
            length: 4.5,
            height: 1.9,
        },
        offset: [0.0; 3],
    };
    let shaped = |name: &str, blocks| {
        let shaped = ShapedHit {
            hit: damage.clone(),
            finder: finder_of(-1, 6.0, &[HOSTILE, HURTABLE], NONE),
            blocks,
        };
        let detail = EffectDetail::ShapedHit(Box::new(shaped));
        effect(&path(name), 0x2FE, 1.0, &[], detail)
    };
    let prefabs = vec![shaped("spears", Some(part)), shaped("plain", None)];
    let mut rig = Rig::new(Vec::new(), prefabs);
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[crate::combat::CRITICAL_HIT_CHANCE] = 1_000.0;
        seed
    });
    rig.join(2);
    let still = unhurt_standing_mob();
    let mob = rig.mob_at(still, 0.5, 3.5);
    let tufts = [[0, 32, 1], [1, 32, 2], [-1, 32, 3]];
    rig.blocks(&tufts, PLANT);
    rig.blocks(&[[0, 32, -2]], PLANT);
    rig.wall(&[[0, 32, 2]]);
    let struck = rig.outside(100, |instance, now| {
        instance.apply_effect((alice, alice, None), &path("spears"), Via::Applier, now)
    });
    let critical = (to(&struck, 1).into_iter()).filter_map(|event| match event {
        WorldEvent::MobHit {
            mob: hit, critical, ..
        } if *hit == mob => Some(*critical),
        _ => None,
    });
    assert_eq!(critical.collect::<Vec<bool>>(), [true]);
    // The blocks hit at the next tick to `session`: where, and what each was told, a hit or its
    // tool's damage when worn out.
    let worn = rig.tick(140);
    let blocky = |session| -> Vec<(BlockPos, u32)> {
        let told = to(&worn, session)
            .into_iter()
            .filter_map(|event| match event {
                WorldEvent::BlockDamaged { pos, amount, .. } => Some((*pos, *amount)),
                WorldEvent::BlockWornOut { pos, tool } => Some((*pos, tool.damage)),
                _ => None,
            });
        told.collect()
    };
    let tufts = tufts.map(|[x, y, z]| BlockPos::new(x, y, z));
    let worn_out = tufts.iter().flat_map(|&tuft| [(tuft, 1), (tuft, 10)]);
    assert_eq!(blocky(1), worn_out.collect::<Vec<_>>());
    assert_eq!(blocky(2), tufts.map(|tuft| (tuft, 1)));
    let hurt = rig.outside(160, |instance, now| {
        instance.apply_effect((mob, mob, None), &path("plain"), Via::Applier, now)
    });
    let critical = (to(&hurt, 1).into_iter()).filter_map(|event| match event {
        WorldEvent::PlayerHurt {
            victim, critical, ..
        } if *victim == alice => Some(*critical),
        _ => None,
    });
    assert_eq!(critical.collect::<Vec<bool>>(), [false]);
}

// a player's own costs

/// A PvP-only cost lands in PvP alone, and a player's own cost never crits.
#[test]
fn pvp_cost_only_in_pvp() {
    let path = |name: &str| prefab_key(&format!("abilities/test/rv3_{name}"));
    let cost = |share: f32, pvp_only: bool| {
        let mut start = hit(0, "");
        (start.hit.health_share, start.hit.critical) = (share, 1.0);
        EffectDetail::Damage(Box::new(DamageOverTime {
            start,
            pvp_only,
            ..over_time()
        }))
    };
    let list = EffectDetail::Apply(ApplyEffects {
        effects: vec![path("a"), path("b")],
        ..ApplyEffects::default()
    });
    let prefabs = vec![
        effect(&path("costs"), 0x5C, 0.0, &[], list),
        effect(&path("a"), 0x138, 0.5, &[], cost(0.03, false)),
        effect(&path("b"), 0x138, 0.5, &[], cost(0.015, true)),
    ];
    let mut rig = Rig::new(Vec::new(), prefabs);
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[MAX_HEALTH] = 10_000.0;
        seed.base_stats[crate::combat::CRITICAL_HIT_CHANCE] = 1_000.0;
        seed.base_stats[crate::combat::CRITICAL_HIT_DAMAGE] = 100.0;
        seed
    });
    rig.join(2);
    let still = unhurt_standing_mob();
    let mob = rig.mob_at(still, 0.5, 3.5);
    // The costs at `ms`: what was added to Alice, as session 2 is told, and her hurts.
    let costs = |rig: &mut Rig, ms| {
        let events = rig.outside(ms, |instance, now| {
            instance.apply_effect((alice, alice, None), &path("costs"), Via::Applier, now)
        });
        let added = to(&events, 2).into_iter().filter_map(|event| match event {
            WorldEvent::EffectAdded { holder, prefab, .. } if *holder == alice => {
                Some(prefab.clone())
            }
            _ => None,
        });
        let hurt = to(&events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::PlayerHurt {
                victim,
                amount,
                critical,
                ..
            } if *victim == alice => Some((*amount, *critical)),
            _ => None,
        });
        (added.collect::<Vec<_>>(), hurt.collect::<Vec<_>>())
    };
    assert_eq!(
        costs(&mut rig, 100),
        (vec![path("a")], vec![(300.0, false)])
    );
    for ms in (140..=1_500).step_by(40) {
        rig.tick(ms);
    }
    rig.outside(1_500, |instance, _| instance.set_pvp(true));
    // B lands in A's hit window, which takes and tells nothing.
    let both = vec![path("a"), path("b")];
    assert_eq!(costs(&mut rig, 1_540), (both, vec![(300.0, false)]));
    let struck = rig.outside(1_580, |instance, now| {
        instance.apply_effect((mob, alice, None), &path("a"), Via::Hit, now)
    });
    let critical = (to(&struck, 1).into_iter()).filter_map(|event| match event {
        WorldEvent::MobHit {
            mob: hit, critical, ..
        } if *hit == mob => Some(*critical),
        _ => None,
    });
    assert_eq!(critical.collect::<Vec<bool>>(), [true]);
}

// a player's re-apply by its base's rule

/// A player's re-apply adds a copy where its base's rule refuses a refresh.
#[test]
fn reapply_stacks_without_refresh() {
    use libretrv_content::tables::{Refreshes, ShapedHit};
    let path = |name: &str| prefab_key(&format!("abilities/test/rv4_{name}"));
    let capped = |most| Refreshes {
        refreshable: true,
        most,
        own_caster: false,
    };
    let applies = |name: &str| Applies {
        effect: path(name),
        by_holder: true,
        ..Applies::default()
    };
    let dot = |start, tick, growth| {
        EffectDetail::Damage(Box::new(DamageOverTime {
            start: hit(start, ""),
            tick: hit(tick, ""),
            growth,
            ..over_time()
        }))
    };
    let timer = EffectDetail::Periodic(Periodic {
        applies: applies("x"),
        period: 0.333,
        always: true,
        at_once: true,
    });
    let shaped = EffectDetail::ShapedHit(Box::new(ShapedHit {
        hit: hit(10, ""),
        finder: finder_of(-1, 4.0, &[HOSTILE, HURTABLE], NONE),
        blocks: None,
    }));
    let pulse = EffectDetail::Pulse(Pulse {
        applies: applies("d"),
        period: 0.5,
        ..still_pulse()
    });
    let delayed = EffectDetail::Apply(ApplyEffects {
        effects: vec![path("e")],
        held: true,
        delay: 1.0,
        ..ApplyEffects::default()
    });
    let late = EffectDetail::Apply(ApplyEffects {
        effects: vec![path("e")],
        held: true,
        delay: 0.1,
        ..ApplyEffects::default()
    });
    let stats = || {
        EffectDetail::Stats(StatEffect {
            modifiers: Vec::new(),
            holder_is_source: false,
        })
    };
    let mut unique = effect(&path("unique"), 0x110, 5.0, &[], stats());
    unique.refreshes = capped(1);
    unique.effect.as_mut().expect("an effect").base.unique = true;
    let prefabs = vec![
        effect(&path("timer"), 0x13C, 1.0, &[], timer),
        effect(&path("x"), 0x2FE, 1.0, &[], shaped),
        Prefab {
            finder: Some(Box::new(finder_of(-1, 4.0, &[HOSTILE, HURTABLE], NONE))),
            ..effect(&path("pulse"), 0x108, 1.9, &[], pulse)
        },
        effect(&path("d"), 0x5C, 1.5, &[], delayed),
        effect(&path("e"), 0x138, 0.01, &[], dot(20, 0, 0.0)),
        Prefab {
            refreshes: capped(3),
            ..effect(&path("g"), 0x138, 5.0, &[], dot(0, 66, 0.5))
        },
        effect(&path("plain"), 0x110, 5.0, &[], stats()),
        unique,
        effect(&path("l"), 0x5C, f32::MIN, &[], late),
    ];
    let mut rig = Rig::new(Vec::new(), prefabs);
    let alice = rig.join(1);
    rig.join(2);
    let still = unhurt_standing_mob();
    let mob = rig.mob_at(still, 0.5, 2.5);
    rig.place(1, 0.5, 0.5);
    let put = |rig: &mut Rig, ms, (holder, name): (EntityId, &str)| {
        rig.outside(ms, |instance, now| {
            instance.apply_effect((holder, alice, None), &path(name), Via::Applier, now)
        })
    };
    let mut told = put(&mut rig, 0, (alice, "timer"));
    told.extend(put(&mut rig, 0, (alice, "pulse")));
    told.extend(put(&mut rig, 0, (mob, "g")));
    let mut seen = vec![(0, told)];
    for ms in (20..=4_000).step_by(20) {
        let mut told = rig.tick(ms);
        if ms % 500 == 0 && ms <= 2_000 {
            told.extend(put(&mut rig, ms, (mob, "g")));
        }
        seen.push((ms, told));
    }
    // When the mob took a hit of `amount`, which tells each kind of hit apart.
    let hits = |amount: f64| -> Vec<u64> {
        let hits = seen.iter().flat_map(|(ms, told)| {
            let of = to(told, 1).into_iter().filter(move |event| {
                matches!(event, WorldEvent::MobHit { mob: hit, amount: a, .. }
                    if *hit == mob && *a == amount)
            });
            of.map(move |_| *ms)
        });
        hits.collect()
    };
    let x = hits(10.0);
    assert!(
        (3..=4).contains(&x.len()) && x.iter().all(|ms| *ms <= 1_000),
        "{x:?}"
    );
    // The copies of X she holds, as session 2 is told, at their most.
    let (mut held, mut most) = (BTreeSet::new(), 0);
    for event in seen.iter().flat_map(|(_, told)| to(told, 2)) {
        match event {
            WorldEvent::EffectAdded {
                holder,
                effect,
                prefab,
                ..
            } if *holder == alice && *prefab == path("x") => {
                held.insert(*effect);
            }
            WorldEvent::EffectRemoved { effect, .. } => {
                held.remove(effect);
            }
            _ => {}
        }
        most = most.max(held.len());
    }
    assert!((2..=4).contains(&most), "{most}");
    let e = hits(20.0);
    let near = |ms: u64, at: u64| ms.abs_diff(at) <= 80;
    assert!(
        e.len() == 4
            && e.iter()
                .zip([1_000, 1_500, 2_000, 2_500])
                .all(|(ms, at)| near(*ms, at)),
        "{e:?}"
    );
    let g_adds = (seen.iter().flat_map(|(_, told)| to(told, 2))).filter(|event| {
        matches!(event, WorldEvent::EffectAdded { holder, prefab, .. }
            if *holder == mob && *prefab == path("g"))
    });
    assert_eq!(g_adds.count(), 2);
    let (first, second) = (hits(165.0), hits(66.0));
    assert!(first.iter().any(|ms| *ms > 2_000) && second.iter().any(|ms| *ms > 2_000));
    assert!(hits(198.0).is_empty());
    // A plain 0x110 again adds a second copy; a unique one is refused.
    for name in ["plain", "unique"] {
        let added = put(&mut rig, 4_040, (alice, name));
        assert_eq!(to(&added, 2).len(), 1, "{added:?}");
        let again = put(&mut rig, 4_080, (alice, name));
        let added = to(&again, 2).into_iter().map(
            |event| matches!(event, WorldEvent::EffectAdded { holder, .. } if *holder == alice),
        );
        let want: &[bool] = if name == "plain" { &[true] } else { &[] };
        assert_eq!(added.collect::<Vec<_>>(), want, "{again:?}");
    }
    // L is told to no one, so its copies are counted in the store.
    let copies = |rig: &Rig| {
        let held = rig.view().effects().on(mob);
        held.filter(|held| held.prefab == path("l")).count()
    };
    put(&mut rig, 4_100, (mob, "l"));
    for ms in (4_120..=4_300).step_by(20) {
        rig.tick(ms);
    }
    put(&mut rig, 4_300, (mob, "l"));
    let after_fire = copies(&rig);
    put(&mut rig, 4_320, (mob, "l"));
    assert_eq!((after_fire, copies(&rig)), (1, 2));
}

/// A player's re-apply refreshes the first held copy its base lets, from any caster, else adds one.
#[test]
fn re_apply_refreshes_first_allowed_copy() {
    use libretrv_content::tables::{Leech, Refreshes};
    let path = |name: &str| prefab_key(&format!("abilities/test/g4_{name}"));
    let rule = |most, own_caster| Refreshes {
        refreshable: true,
        most,
        own_caster,
    };
    let stats = || {
        EffectDetail::Stats(StatEffect {
            modifiers: Vec::new(),
            holder_is_source: false,
        })
    };
    let dot = |start| {
        EffectDetail::Damage(Box::new(DamageOverTime {
            start: hit(start, ""),
            ..over_time()
        }))
    };
    let ruled = |rule, prefab| Prefab {
        refreshes: rule,
        ..prefab
    };
    let mut s = Prefab {
        path: path("s"),
        refreshes: rule(0, false),
        ..shield()
    };
    if let Some(EffectDetail::Shield { shield, .. }) = s.effect.as_mut().map(|e| &mut e.detail) {
        (
            shield.uses,
            shield.consumed,
            shield.clamp_min,
            shield.clamp_max,
        ) = (3, false, 1.0, 1.0);
    }
    let leech = EffectDetail::Leech(Leech {
        health: 0.5,
        energy: 0.0,
        once: true,
        cooldown: 0.0,
    });
    let catch = EffectDetail::Intercept(Intercept {
        mode: 1,
        removes: false,
        own_caster: true,
        entries: vec![InterceptEntry {
            into: String::new(),
            intercepts: vec![path("none")],
        }],
        cast: true,
        sourced: false,
    });
    let list = EffectDetail::Apply(ApplyEffects {
        effects: vec![path("c")],
        held: true,
        ends_children: true,
        ..ApplyEffects::default()
    });
    let pulse = |name: &str, period, shape| {
        EffectDetail::Pulse(Pulse {
            applies: Applies {
                effect: path(name),
                by_holder: true,
                ..Applies::default()
            },
            period,
            shape,
            ..still_pulse()
        })
    };
    let mut unique = effect(&path("u"), 0x110, 3.0, &[], stats());
    unique.effect.as_mut().expect("an effect").base.unique = true;
    let sphere = Some(MeleeShape::Sphere { radius: 4.0 });
    let prefabs = vec![
        Prefab {
            finder: Some(Box::new(finder_of(-1, 5.0, &[HOSTILE, HURTABLE], NONE))),
            ..effect(&path("p"), 0x108, 0.1, &[], pulse("b", 100.0, None))
        },
        effect(&path("b"), 0x110, f32::MIN, &[], stats()),
        unique,
        effect(&path("fire"), 0x108, 0.5, &[], pulse("k", 0.1, sphere)),
        effect(&path("k"), 0x110, 1.0, &[], stats()),
        effect(&path("x"), 0x110, 3.0, &[], stats()),
        effect(&path("y"), 0x138, 0.1, &[], dot(7)),
        ruled(rule(0, false), effect(&path("r"), 0x110, 3.0, &[], stats())),
        ruled(
            rule(0, true),
            effect(&path("r18"), 0x110, 3.0, &[], stats()),
        ),
        s,
        effect(&path("h"), 0x138, 0.01, &[], dot(10)),
        ruled(
            rule(1, false),
            effect(&path("leech"), 0x232, 5.0, &[], leech),
        ),
        ruled(
            rule(1, false),
            effect(&path("catch"), 0x1B4, 5.0, &[], catch),
        ),
        effect(&path("l"), 0x5C, 1.5, &[], list),
        effect(&path("c"), 0x110, f32::MIN, &[], stats()),
        effect(&path("z"), 0x110, f32::MIN, &[], stats()),
    ];
    let mut rig = Rig::new(Vec::new(), prefabs);
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[crate::stats::MAX_HEALTH] = 1e6;
        seed
    });
    let bob = rig.join(2);
    let still = unhurt_standing_mob();
    let mob = rig.mob_at(still, 0.5, 2.5);
    rig.place(1, 0.5, 0.5);
    let puts = |rig: &mut Rig, ms, puts: &[(EntityId, EntityId, &str)]| {
        rig.outside(ms, |instance, now| {
            let put = |&(holder, caster, name): &(_, _, &str)| {
                instance.apply_effect((holder, caster, None), &path(name), Via::Applier, now)
            };
            puts.iter().flat_map(put).collect::<Vec<_>>()
        })
    };
    let (her, his) = (|name| (mob, alice, name), |name| (mob, bob, name));
    let all = ["x", "y", "y", "r", "r18", "leech", "catch", "l", "z", "u"].map(her);
    let mut seen = puts(&mut rig, 0, &all);
    let own = ["s", "p", "fire"].map(|name| (alice, alice, name));
    seen.extend(puts(&mut rig, 0, &own));
    for ms in (20..=1_800).step_by(20) {
        seen.extend(rig.tick(ms));
        let at: Vec<_> = match ms {
            // A player takes no hit 300 ms after one (`combat.hit_window_ms`).
            40 | 380 | 720 | 1_060 | 1_400 | 1_740 => vec![(alice, mob, "h")],
            500 => vec![
                her("x"),
                his("r"),
                his("r18"),
                her("leech"),
                her("catch"),
                her("l"),
                her("u"),
                (alice, alice, "p"),
            ],
            520 => vec![her("z")],
            700 => vec![(alice, alice, "s")],
            760 => vec![her("leech"), her("catch"), his("catch")],
            _ => Vec::new(),
        };
        seen.extend(puts(&mut rig, ms, &at));
    }
    let told = to(&seen, 2);
    let adds = |name: &str| -> Vec<(EntityId, EntityId)> {
        let of = told.iter().filter_map(|event| match event {
            WorldEvent::EffectAdded {
                effect,
                prefab,
                caster,
                ..
            } if *prefab == path(name) => Some((*effect, *caster)),
            _ => None,
        });
        of.collect()
    };
    let counts = ["x", "r18", "leech", "c", "z", "b", "u", "k"].map(|name| adds(name).len());
    assert_eq!(counts, [2, 2, 1, 2, 1, 1, 1, 1]);
    let hits = told.iter().filter(|event| {
        matches!(event, WorldEvent::MobHit { mob: m, amount, .. } if *m == mob && *amount == 7.0)
    });
    assert_eq!(hits.count(), 2);
    let [(r, by)] = adds("r")[..] else {
        panic!("{:?}", adds("r"));
    };
    let refreshed = told.iter().filter(
        |event| matches!(event, WorldEvent::EffectRefreshed { effect, .. } if *effect == r),
    );
    assert_eq!((by, refreshed.count()), (alice, 1));
    let shielded = to(&seen, 1).into_iter().filter_map(|event| match event {
        WorldEvent::PlayerHurt { victim, amount, .. } if *victim == alice => Some(*amount <= 1.0),
        _ => None,
    });
    let shielded = shielded.collect::<Vec<_>>();
    assert_eq!(shielded, [true, true, true, true, true, false]);
    let c_gone = told.iter().filter(|event| {
        matches!(event, WorldEvent::EffectRemoved { effect, .. }
            if adds("c").iter().any(|(c, _)| c == effect))
    });
    assert_eq!(c_gone.count(), 1);
    // An intercept is told to no one, so its copies are counted in the store.
    let held = rig.view().effects().on(mob);
    assert_eq!(held.filter(|held| held.prefab == path("catch")).count(), 2);
}
