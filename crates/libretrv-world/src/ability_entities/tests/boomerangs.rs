//! A boomerang's aura and catch.

use super::*;

#[test]
fn boomerang_aura_hits_its_shape_once() {
    let mut none = hit(0, "");
    none.hit.damage_type = NEVER_APPLIED;
    let entry = EffectDetail::Damage(Box::new(DamageOverTime {
        start: hit(100, ""),
        end: none.clone(),
        tick: none,
        interval: 0.5,
        ..over_time()
    }));
    let prefabs = vec![
        aura_bullet(),
        effect(ENTRY, 0x138, 0.5, &[], entry),
        Prefab {
            path: prefab_key(BLAST),
            ..impact(0.1, None)
        },
    ];
    let mut rig = Rig::new(vec![piercer(7.0, 9.0)], prefabs);
    let alice = rig.join(1);
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let mob = rig.mob_at(testmob(), 1.5, 0.5);
    rig.mob_at(testmob(), 2.5, 6.5);
    rig.place(2, 60.5, 60.5);
    let aim = ([0.5, 33.0, 0.5], [1.0, 0.0, 0.0]);
    let shot = rig.outside(0, |instance, now| {
        instance.fire(shot(alice, PIERCER, 1, aim, now), now)
    });
    // In the shot's own frame, on the mob in the shape alone, in its map f0, and nothing told of
    // the bullet's own.
    assert_eq!(mobs_hit(&shot), [mob], "{shot:?}");
    let adds: Vec<(EntityId, EffectMap, EntityId)> = to(&shot, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::EffectAdded {
                holder,
                map,
                caster,
                ..
            } => Some((*holder, *map, *caster)),
            _ => None,
        })
        .collect();
    assert_eq!(adds, [(mob, EffectMap::F0, alice)]);
    let held = |rig: &Rig| -> Vec<(Instant, Option<Instant>)> {
        let effects = rig.view().effects();
        effects
            .on(mob)
            .filter(|held| held.prefab == prefab_key(ENTRY))
            .map(|held| (held.start, held.end))
            .collect()
    };
    let first = held(&rig);
    assert_eq!(first.len(), 1);
    // Its fire 0.25 s on, the mob still in the shape, leaves the entry as it was.
    let again = ticks(&mut rig, 40, 480);
    assert!(mobs_hit(&again).is_empty(), "{again:?}");
    assert_eq!(held(&rig), first);
    let refreshed = |event: &&&WorldEvent| matches!(event, WorldEvent::EffectRefreshed { .. });
    assert_eq!(to(&again, 1).iter().filter(refreshed).count(), 0);
    // It ends, the bullet has flown on; on the way back the mob takes one more.
    let rest = ticks(&mut rig, 520, 3200);
    assert!(!born(&rest).is_empty(), "{rest:?}");
    let on_it = mobs_hit(&rest).iter().filter(|hit| **hit == mob).count();
    assert_eq!(on_it, 1, "{rest:?}");
}

#[test]
fn catch_buffs_owner_and_second_refreshes() {
    const GATE: &str = "zq_catcher";
    const CHARM: &str = "abilities/test/catcher";
    const MARKED: &str = "abilities/test/catcher_mark";
    const MOVE: &str = "abilities/test/catch_move";
    const POWER: &str = "abilities/test/catch_power";
    const CUT: &str = "abilities/test/catch_cut";
    const COOLED: &str = "abilities/test/cooled";
    let gated = |prefab: Prefab| Prefab {
        requirements: Some(Requirements {
            conditions: vec![Condition::Tags(vec![GATE.to_owned()])],
            of_controller: false,
        }),
        ..prefab
    };
    let buff = |path: &str, stat| {
        let stats = StatEffect {
            modifiers: vec![modifier(stat, 1, 30.0, path)],
            holder_is_source: false,
        };
        gated(refreshable(effect(
            path,
            0x110,
            6.5,
            &[],
            EffectDetail::Stats(stats),
        )))
    };
    let cut = CooldownChange {
        add: -7.0,
        multiply: 1.0,
        slots: Vec::new(),
        may_lengthen: false,
        except: Vec::new(),
    };
    let spawner_of = |name: &str, applies: &str| {
        let pulse = Pulse {
            applies: Applies {
                effect: prefab_key(applies),
                by_holder: true,
                ..Applies::default()
            },
            period: 100.0,
            ..still_pulse()
        };
        Prefab {
            finder: Some(Box::new(finder_of(-1, 1.0, &[IS_OWNER], NONE))),
            ..effect(name, 0x108, f32::MIN, &[], EffectDetail::Pulse(pulse))
        }
    };
    let spawners = [
        spawner_of("abilities/test/spawn_move", MOVE),
        spawner_of("abilities/test/spawn_power", POWER),
        spawner_of("abilities/test/spawn_cut", CUT),
    ];
    let catch = Prefab {
        path: prefab_key(BLAST),
        ..impact(
            0.1,
            Some(AtSpawn {
                inline: Vec::new(),
                effects: spawners.iter().map(|held| held.path.clone()).collect(),
            }),
        )
    };
    let mark = Prefab {
        tags: vec![GATE.to_owned()],
        ..bare(MARKED, -1.0)
    };
    let mut prefabs = vec![
        returner(10.0, no_damage(0), no_damage(0)),
        catch,
        buff(MOVE, 8),
        buff(POWER, 0),
        gated(effect(
            CUT,
            0x22C,
            0.0,
            &[],
            EffectDetail::CooldownChange(cut),
        )),
        mark,
    ];
    prefabs.extend(spawners);
    let uses = vec![
        shooter(30.0, 3.0),
        AbilityUse {
            path: prefab_key(COOLED),
            slot_type: Some(9),
            ..stock(1)
        },
        AbilityUse {
            path: prefab_key(CHARM),
            components: vec![ITEM_EFFECTS_USE],
            kind: UseKind::ItemEffects(ItemEffects {
                effects: vec![prefab_key(MARKED)],
                casts: false,
            }),
            ..AbilityUse::default()
        },
    ];
    let mut rig = Rig::new(uses, prefabs);
    let alice = rig.join(1);
    rig.place(1, 0.5, 0.5);
    // What a catch told of: the buffs added, the buffs refreshed, the cut's time remaining.
    let told = |events: &[Outgoing]| {
        let (mut added, mut refreshed, mut cuts) = (Vec::new(), 0, Vec::new());
        for event in to(events, 1) {
            match event {
                WorldEvent::EffectAdded {
                    holder,
                    prefab,
                    map: EffectMap::F0,
                    caster,
                    ..
                } if *holder == alice && *caster == alice && *prefab != prefab_key(CUT) => {
                    added.push(prefab.clone());
                }
                WorldEvent::EffectRefreshed { holder, .. } if *holder == alice => refreshed += 1,
                WorldEvent::CooldownChanged { remaining, .. } => cuts.push(*remaining),
                _ => {}
            }
        }
        (added, refreshed, cuts)
    };
    let catch_at = |x: f32| EntitySpawn::new(BLAST, [x, 32.0, 0.5], alice);
    // Without its tag, nothing goes on.
    assert_eq!(
        told(&rig.spawn(catch_at(0.5), 0)),
        (Vec::new(), 0, Vec::new())
    );
    let now = rig.at(0);
    rig.registry
        .wear(SessionId(1), vec![(1, prefab_key(CHARM))], Vec::new(), now);
    let cooling = rig
        .registry
        .switch_cooldowns(SessionId(1), &[prefab_key(COOLED)]);
    assert_eq!(cooling.len(), 1);
    // A boomerang comes home: both buffs, the cut, and no 0x102 on the explosion's spawn.
    rig.fire(alice, [0.5, 33.0, 0.5], [1.0, 0.0, 0.0], 1, 0);
    let flown = ticks(&mut rig, 40, 1000);
    let [view] = born(&flown)[..] else {
        panic!("{flown:?}");
    };
    assert!(view.effects.is_empty(), "{view:?}");
    let (added, refreshed, cuts) = told(&flown);
    assert_eq!(added, [prefab_key(MOVE), prefab_key(POWER)]);
    assert_eq!(refreshed, 0);
    assert_eq!(cuts, [13.0]);
    // At 3 blocks from her, nobody.
    assert_eq!(
        told(&rig.spawn(catch_at(3.5), 1040)),
        (Vec::new(), 0, Vec::new())
    );
    // Within 1 of her, again: refreshed, and cut again.
    let (added, refreshed, cuts) = told(&rig.spawn(catch_at(1.4), 1080));
    assert!(added.is_empty(), "{added:?}");
    assert_eq!((refreshed, cuts), (2, vec![6.0]));
}

/// What a player wears as a mode 5 catch of a key's 0x11A comes with the first spawn, a unique
/// effect, and is left alone by the next, whose spawn still goes, until it ends.
#[test]
fn catch_buffs_with_first_spawn() {
    const CATCH: &str = "abilities/test/ring_catch";
    const GUARD: &str = "abilities/test/ring_guard";
    let catch = Intercept {
        mode: 5,
        removes: false,
        own_caster: false,
        entries: vec![InterceptEntry {
            into: prefab_key(GUARD),
            intercepts: vec![prefab_key(THROW_RING)],
        }],
        cast: true,
        sourced: false,
    };
    let catch = effect(CATCH, 0x1B4, f32::MIN, &[], EffectDetail::Intercept(catch));
    let mut guard = bare(GUARD, 3.0);
    if let Some(component) = &mut guard.effect {
        component.base.unique = true;
    }
    let (mut rig, alice) = wearing_ring(
        (still_ring(1.0), 1),
        (Prefab::default(), 0.5),
        (&[CATCH], vec![catch, guard]),
    );
    let adds = |event: &WorldEvent| matches!(event, WorldEvent::EffectAdded { .. });
    let first = ring_key(&mut rig, alice, 10);
    assert_eq!(told_of(&first, 1, adds).len(), 1, "{first:?}");
    assert_eq!(born(&first).len(), 1);
    let second = ring_key(&mut rig, alice, 20);
    assert_eq!(born(&second).len(), 1, "{second:?}");
    assert!(told_of(&second, 1, adds).is_empty());
    let refreshes = |event: &WorldEvent| matches!(event, WorldEvent::EffectRefreshed { .. });
    assert!(told_of(&second, 1, refreshes).is_empty());
    let removes = |event: &WorldEvent| matches!(event, WorldEvent::EffectRemoved { .. });
    assert!(told_of(&rig.tick(3000), 1, removes).is_empty());
    assert_eq!(told_of(&rig.tick(3050), 1, removes).len(), 1);
}
