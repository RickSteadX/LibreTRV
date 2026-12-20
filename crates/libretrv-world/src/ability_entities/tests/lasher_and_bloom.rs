//! The lasher's spin, Empowered Growth and the big plants, and Mini Bloom.

use super::*;

const BULB_FULL: &str = "abilities/test/bulb_full";
const BULB_FULL_SPAWNER: &str = "abilities/test/bulb_full_spawner";
const BULB_SPIN: &str = "abilities/test/bulb_spin";
const BULB_LIFE: &str = "abilities/test/bulb_life";
const BULB_AURA: &str = "abilities/test/bulb_aura";
const BULB_LASH: &str = "abilities/test/bulb_lash";
const BULB_SNARE: &str = "abilities/test/bulb_snare";

/// [`plant_rig`]'s plant made a lasher, whose aura lashes every foe within 5 once it is full.
fn lasher_rig() -> Rig {
    let spawner = EffectDetail::Apply(ApplyEffects {
        effects: vec![prefab_key(BULB_SPIN), prefab_key(BULB_LIFE)],
        ..ApplyEffects::default()
    });
    let spin = EffectDetail::Animation(PlayAnimation {
        mode: GRAPH_MODE,
        state: "spin".into(),
    });
    let life = Prefab {
        path: prefab_key(BULB_LIFE),
        components: vec![0x220],
        sets_removal: Some(5.0),
        ..Prefab::default()
    };
    let pulse = Pulse {
        applies: Applies {
            effect: prefab_key(BULB_LASH),
            by_holder: true,
            ..Applies::default()
        },
        period: 0.8,
        ..still_pulse()
    };
    let aura = Prefab {
        finder: Some(Box::new(finder_of(16, 5.0, &[HOSTILE], NONE))),
        ..refreshable(effect(
            BULB_AURA,
            0x108,
            2.0,
            &[],
            EffectDetail::Pulse(pulse),
        ))
    };
    let none = DamageParameters {
        hit: DamageInfo::DEFAULT,
        ..hit(0, "")
    };
    let lash = EffectDetail::Damage(Box::new(DamageOverTime {
        start: hit(100, BULB_SNARE),
        end: none.clone(),
        tick: none,
        ..over_time()
    }));
    let snare = EffectDetail::Stats(StatEffect {
        modifiers: Vec::new(),
        holder_is_source: false,
    });
    let clip = |duration, keys: &[f32]| Clip {
        duration,
        keys: keys.iter().map(|&at| (at, "lash".to_owned())).collect(),
        ..Clip::default()
    };
    let spins = KeyTimes {
        clips: vec![clip(0.3, &[]), clip(0.3, &[0.05])],
    };
    garden(
        |plant| {
            plant.behaviour = Some(Behaviour {
                class: "immobile".into(),
                ..Behaviour::DEFAULT
            });
            plant.text_keys = vec![TextKey {
                key: "lash".into(),
                effect: prefab_key(BULB_AURA),
            }];
            if let Some(at_spawn) = &mut plant.at_spawn {
                at_spawn.effects.push(prefab_key(BULB_FULL));
            }
            vec![
                full_trigger(BULB_FULL, BULB_FULL_SPAWNER),
                effect(BULB_FULL_SPAWNER, 0x5C, f32::MIN, &[], spawner),
                effect(BULB_SPIN, 0x2BA, f32::MIN, &[], spin),
                life,
                aura,
                effect(BULB_LASH, 0x138, 0.1, &[], lash),
                effect(BULB_SNARE, 0x110, 0.5, &[], snare),
            ]
        },
        |mut content| {
            let spin = (SEEDLING_PLANT.to_owned(), "spin".to_owned());
            content.keys = [(spin, spins)].into_iter().collect();
            content
        },
    )
}

#[test]
fn lasher_spin_aura_refreshes() {
    let mut rig = lasher_rig();
    let alice = rig.join(1);
    rig.join(2);
    // Mobs that stand still: three within 5 of where Alice's plant will stand, one 9 away.
    let still = MobSeed {
        boss: true,
        ..MobSeed::new("testmob", Data::builtin(), 1e9)
    };
    let near = [(3.5, 0.5), (0.5, 4.0), (-3.5, 0.5)].map(|(x, z)| rig.mob_at(still.clone(), x, z));
    let far = rig.mob_at(still, 0.5, 9.5);
    let mut ticks = vec![(0, sow(&mut rig, 1, 0.5, [0.0, -1.0, 0.0], 0))];
    rig.place(1, 0.5, 60.5);
    rig.place(2, 30.5, 60.5);
    for ms in (40..=8_000).step_by(40) {
        ticks.push((ms, rig.tick(ms)));
    }
    let (born, plant) = ticks
        .iter()
        .find_map(|(ms, events)| Some((*ms, sown(events).first()?.entity)))
        .unwrap();
    // What Alice is told, by when after the plant's birth.
    let told: Vec<(u64, &WorldEvent)> = ticks
        .iter()
        .flat_map(|(ms, events)| {
            to(events, 1)
                .into_iter()
                .map(move |event| (ms - born, event))
        })
        .collect();
    let when = |what: &dyn Fn(&WorldEvent) -> bool| -> Vec<u64> {
        told.iter()
            .filter(|(_, event)| what(event))
            .map(|(after, _)| *after)
            .collect()
    };
    let added = |path: &str, on: EntityId, into: EffectMap| {
        when(
            &|event| matches!(event, WorldEvent::EffectAdded { holder, prefab, map, .. } if *holder == on && prefab == path && *map == into),
        )
    };
    // Full at 1.80 s, its trigger at the next tick plays its spin, which goes at the tick after.
    assert_eq!(added(BULB_SPIN, plant, EffectMap::F1), [1_840]);
    let ended = when(
        &|event| matches!(event, WorldEvent::EffectRemoved { holder, map: EffectMap::F1, .. } if *holder == plant),
    );
    assert!(ended.contains(&1_880), "{ended:?}");
    // Its first key, 0.35 s into the spin, puts the aura on as a hit's f16, which lashes the three
    // near mobs at once and every 0.8 s after, each lash Alice's through her minion, with a snare.
    assert_eq!(added(BULB_AURA, plant, EffectMap::F0), [2_200]);
    let lashes = [2_200, 3_000, 3_800, 4_600, 5_400, 6_200];
    for mob in near {
        let hits = when(
            &|event| matches!(event, WorldEvent::MobHit { mob: hit, attacker, owner: Some(by), provoked: false, .. } if *hit == mob && *attacker == alice && *by == alice),
        );
        assert_eq!(hits, lashes);
        assert_eq!(added(BULB_SNARE, mob, EffectMap::F0), lashes);
    }
    assert!(
        when(&|event| matches!(event, WorldEvent::MobHit { mob, .. } if *mob == far)).is_empty()
    );
    // Each later key, every 0.3 s, refreshes the 2 s aura and moves no lash, until the plant goes
    // 5 s after its trigger.
    let refreshed = when(
        &|event| matches!(event, WorldEvent::EffectRefreshed { holder, .. } if *holder == plant),
    );
    assert_eq!(
        (&refreshed[..3], refreshed.len()),
        (&[2_520, 2_800, 3_120][..], 15)
    );
    let gone = when(
        &|event| matches!(event, WorldEvent::AbilityEntityGone { entity, .. } if *entity == plant),
    );
    assert_eq!(gone, [6_880]);
}

// Empowered Growth and the big plants

#[test]
fn empowered_growth_swaps_seed() {
    // As the install's: the self-cast holds a 20 s 0x5C, told for its icon, whose 24 s swap goes
    // at its end, and the big plant's own timer heals it 20 % of its most every 0.1 s.
    const EMPOWER: &str = "abilities/test/empower";
    const BIG_SWAP: &str = "abilities/test/big_swap";
    const BIG_TIMER: &str = "abilities/test/big_timer";
    let mut rig = garden(
        |plant| {
            if let Some(at_spawn) = &mut plant.at_spawn {
                at_spawn.effects[0] = prefab_key(BIG_TIMER);
            }
            let timer = EffectDetail::Periodic(Periodic {
                applies: by_holder(PLANT_HEAL),
                period: 0.1,
                always: true,
                at_once: false,
            });
            let empower = EffectDetail::Apply(ApplyEffects {
                effects: vec![prefab_key(BIG_SWAP)],
                field_7: Vec::new(),
                held: true,
                ends_children: true,
                to_owner: false,
                ends_at_begin: false,
                delay: 0.0,
                icon: "ui/test/empower.png".into(),
            });
            let swap = EffectDetail::Swap(vec![Swap {
                from: prefab_key("item/test/small_seedling"),
                to: prefab_key(SEEDLING),
            }]);
            vec![
                effect(BIG_TIMER, 0x13C, -1.0, &[], timer),
                effect(EMPOWER, 0x5C, 20.0, &[], empower),
                effect(BIG_SWAP, SWAP_COMPONENT, 24.0, &[], swap),
            ]
        },
        |mut content| {
            let uses = content
                .abilities
                .iter()
                .cloned()
                .chain([item_burst(EMPOWER)]);
            content.abilities = AbilityUses::from_uses(uses).with_readiness(&content.prefabs);
            content
        },
    );
    let alice = rig.join(1);
    rig.join(2);
    let mut ticks = vec![(0, burst(&mut rig, 1, 0))];
    ticks[0]
        .1
        .extend(sow(&mut rig, 1, 0.5, [0.0, -1.0, 0.0], 0));
    let swapped = rig.registry.swaps(SessionId(1));
    assert_eq!(
        swapped
            .iter()
            .map(|swap| swap.to.as_str())
            .collect::<Vec<_>>(),
        [SEEDLING]
    );
    let mut last = Vec::new();
    for ms in (40..=20_080).step_by(40) {
        ticks.push((ms, rig.tick(ms)));
        if ms == 19_960 {
            last = rig.registry.swaps(SessionId(1));
        }
    }
    assert_eq!(last, swapped);
    assert!(rig.registry.swaps(SessionId(1)).is_empty());
    // Bob is told both on Alice at the cast and both gone at the first tick past 20 s.
    let when = |what: &dyn Fn(&WorldEvent) -> bool| -> Vec<u64> {
        let told = ticks
            .iter()
            .flat_map(|(ms, events)| to(events, 2).into_iter().map(move |event| (*ms, event)));
        told.filter(|(_, event)| what(event))
            .map(|(ms, _)| ms)
            .collect()
    };
    for path in [EMPOWER, BIG_SWAP] {
        let added = when(
            &|event| matches!(event, WorldEvent::EffectAdded { holder, prefab, map: EffectMap::F1, .. } if *holder == alice && *prefab == prefab_key(path)),
        );
        assert_eq!(added, [0], "{path}");
    }
    let removed = when(
        &|event| matches!(event, WorldEvent::EffectRemoved { holder, .. } if *holder == alice),
    );
    assert_eq!(removed, [20_040, 20_040]);
    // The big plant is full at its fifth heal, 0.60 s after its birth.
    let (born, plant) = ticks
        .iter()
        .find_map(|(ms, events)| Some((*ms, sown(events).first()?.entity)))
        .unwrap();
    let healed: Vec<u64> = ticks
        .iter()
        .flat_map(|(ms, events)| {
            let on_plant = heals(events)
                .into_iter()
                .filter(|(target, ..)| *target == plant);
            on_plant.map(move |_| ms - born)
        })
        .collect();
    assert_eq!(healed, [120, 240, 360, 480, 600]);
}

// Mini Bloom

const BLOOM: &str = "abilities/test/bloom";
const BLOOM_SEED: &str = "abilities/test/bloom_seed";
const FLOWER: &str = "abilities/test/flower";
const FLOWER_BLAST: &str = "abilities/test/flower_blast";

/// [`turret_garden`] with Mini Bloom's made-up chain beside, as the install's: a worn trigger that
/// throws [`BLOOM_SEED`], which grows [`FLOWER`] that bursts once full.
fn bloom_rig() -> Rig {
    use libretrv_content::tables::{
        Intercept, InterceptEntry, ItemEffects, RandomVelocity, Requirements,
    };
    let path = |name: &str| prefab_key(&format!("abilities/test/{name}"));
    // The victim of a hit tagged BASIC_TAG its wearer deals gets the seeding, at most once a
    // second.
    let throws = EffectDetail::Trigger(Trigger {
        on_dealt: true,
        dealt_tag: BASIC_TAG.into(),
        cooldown: 1.0,
        on_holder: false,
        ..hearing(Applies {
            effect: path("bloom_seeding"),
            by_holder: true,
            ..Applies::default()
        })
    });
    // The flower's death, at full too, is cast by no one.
    let mut end = full_trigger(&path("flower_end"), &path("flower_death"));
    if let Some(Component {
        detail: EffectDetail::Trigger(kills),
        ..
    }) = &mut end.effect
    {
        kills.applies.by_holder = false;
    }
    let heal = |share| EffectDetail::Heal {
        heal: HealingParameters {
            health_share: share,
            ..HealingParameters::default()
        },
        resets_save: false,
    };
    let apply = |names: &[&str]| {
        EffectDetail::Apply(ApplyEffects {
            effects: names.iter().map(|name| path(name)).collect(),
            ..ApplyEffects::default()
        })
    };
    let seeding = EffectDetail::Spawn(SpawnPrefabs {
        spawn_type: 0,
        rank: 0,
        place: "RandomVelocity".into(),
        random: Some(RandomVelocity {
            offset: [0.0, 2.0, 0.0],
            velocity: [0.0, 2.75, 1.75],
            factor: [1.0, 1.5],
            yaw: [0.0, 360.0],
        }),
        ring: None,
        prefabs: vec![prefab_key(BLOOM_SEED)],
        stats: Vec::new(),
        field_14: Vec::new(),
        flags: [true, false, true, false, false, false],
        ..SpawnPrefabs::default()
    });
    let mut seed = icicle();
    seed.path = prefab_key(BLOOM_SEED);
    if let Some(spawner) = &mut seed.spawner {
        spawner.prefab = prefab_key(FLOWER);
    }
    let mut stats = vec![0.0; STAT_COUNT];
    stats[2] = 100.0;
    stats[crate::combat::INCOMING_DAMAGE] = 1.0;
    let flower = Prefab {
        path: prefab_key(FLOWER),
        kind: 0x58,
        components: vec![0x02, 0x0A, 0x0E, 0x2E, 0x140, 0xDE],
        health: Some(1.0),
        stats: Some(stats),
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
        behaviour: Some(Behaviour {
            class: "immobile".into(),
            ..Behaviour::DEFAULT
        }),
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: ["flower_catch", "flower_full", "flower_end"]
                .map(path)
                .to_vec(),
        }),
        ..Prefab::default()
    };
    let catch = EffectDetail::Intercept(Intercept {
        mode: 1,
        removes: false,
        own_caster: false,
        entries: vec![InterceptEntry {
            into: path("flower_boost"),
            intercepts: vec![prefab_key(MARK)],
        }],
        cast: true,
        sourced: false,
    });
    let pulse = EffectDetail::Pulse(Pulse {
        applies: Applies {
            effect: path("flower_heals"),
            by_holder: true,
            ..Applies::default()
        },
        period: 1.0,
        ..still_pulse()
    });
    let aura = Prefab {
        finder: Some(Box::new(finder_of(16, 5.0, &[FRIENDLY], NONE))),
        ..effect(&path("flower_aura"), 0x108, 0.01, &[], pulse)
    };
    let whole = Prefab {
        requirements: Some(Requirements {
            conditions: vec![Condition::Tags(vec![PLANT_TAG.into()])],
            of_controller: false,
        }),
        ..effect(&path("flower_whole"), 0x1D6, 0.1, &[], heal(1.0))
    };
    let none = DamageParameters {
        hit: DamageInfo::DEFAULT,
        ..hit(0, "")
    };
    let mut death = hit(0, "");
    death.hit.health_share = 1.0;
    let death = EffectDetail::Damage(Box::new(DamageOverTime {
        start: death,
        end: none.clone(),
        tick: none,
        ..over_time()
    }));
    let burst = apply(&["flower_blasting", "flower_aura"]);
    let heals = apply(&["flower_whole", "flower_eighth"]);
    let made =
        |name: &str, kind, duration, detail| effect(&path(name), kind, duration, &[], detail);
    let prefabs = vec![
        made("bloom_trigger", 0x12C, -1.0, throws),
        made("bloom_seeding", 0x11A, f32::MIN, seeding),
        seed,
        flower,
        made("flower_catch", 0x1B4, -1.0, catch),
        made("flower_boost", 0x1D6, 0.1, heal(1.0)),
        full_trigger(&path("flower_full"), &path("flower_burst")),
        made("flower_burst", 0x5C, f32::MIN, burst),
        spawner(&path("flower_blasting"), FLOWER_BLAST, &[]),
        blast(FLOWER_BLAST, 5.0, 100),
        aura,
        made("flower_heals", 0x5C, f32::MIN, heals),
        whole,
        made("flower_eighth", 0x1D6, 0.1, heal(0.125)),
        end,
        made("flower_death", 0x138, 0.1, death),
    ];
    let worn = AbilityUse {
        path: prefab_key(BLOOM),
        components: vec![0x12A],
        kind: UseKind::ItemEffects(ItemEffects {
            effects: vec![path("bloom_trigger")],
            casts: false,
        }),
        ..AbilityUse::default()
    };
    turret_garden(prefabs, vec![worn])
}

#[test]
fn basic_hit_seed_grows_flower() {
    let mut rig = bloom_rig();
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed
    });
    rig.join(2);
    let mob = rig.mob_at(still_mob(), 8.5, 0.5);
    rig.place(2, 30.5, 60.5);
    // Alice wears Mini Bloom and sows a turret between her and the mob; her shots heal it as they
    // pass and hit the mob, at 0, 0.6 s and 4.6 s.
    let worn = vec![(7, prefab_key(BLOOM))];
    let mut ticks = vec![(
        0,
        rig.registry.wear(SessionId(1), worn, Vec::new(), rig.at(0)),
    )];
    ticks[0]
        .1
        .extend(sow(&mut rig, 1, 4.5, [0.0, -1.0, 0.0], 0));
    rig.place(1, 0.5, 0.5);
    let shoot =
        |rig: &mut Rig, draw, ms| rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], draw, ms);
    ticks[0].1.extend(shoot(&mut rig, 1, 0));
    for ms in (40..=6_000).step_by(40) {
        let mut events = rig.tick(ms);
        match ms {
            600 => events.extend(shoot(&mut rig, 2, ms)),
            4_600 => events.extend(shoot(&mut rig, 3, ms)),
            _ => {}
        }
        ticks.push((ms, events));
    }
    let hits = when(
        &ticks,
        |event| matches!(event, WorldEvent::MobHit { mob: m, attacker, .. } if *m == mob && *attacker == alice),
    );
    let plants = when(
        &ticks,
        |event| matches!(event, WorldEvent::MobHit { mob: m, owner: Some(_), .. } if *m == mob),
    );
    let seeds: Vec<(u64, &AbilityEntityView)> = ticks
        .iter()
        .flat_map(|(ms, events)| born(events).into_iter().map(move |view| (*ms, view)))
        .filter(|(_, view)| view.prefab == prefab_key(BLOOM_SEED))
        .collect();
    // A seed at the tick after the first hit, none for the second within the cooldown, one for a
    // plant's after it, its owner's, and none for the third within its cooldown.
    assert_eq!(hits.len(), 3, "{hits:?}");
    let times: Vec<u64> = seeds.iter().map(|(ms, _)| *ms).collect();
    assert!(
        matches!(times[..], [first, plant] if first == hits[0] + 40
        && plant < hits[2] && plants.contains(&(plant - 40))),
        "{times:?} {plants:?}"
    );
    for (ms, seed) in seeds {
        // Alice's, from 2 above her, thrown 2.75 up for each 1.75 ahead, times 1 to 1.5.
        assert_eq!((seed.caster, seed.parent), (alice, Some(alice)));
        assert_eq!(seed.position, [0.5, GROUND + 2.0, 0.5]);
        let [x, up, z] = seed.velocity.unwrap();
        assert!((2.75..=4.125).contains(&up) && near(up * 1.75, x.hypot(z) * 2.75));
        // Its flower stands where it came to rest.
        let rest = ticks
            .iter()
            .flat_map(|(_, events)| gone(events))
            .find(|(entity, _)| *entity == seed.entity)
            .map(|(_, at)| at)
            .unwrap();
        let flower = ticks
            .iter()
            .filter(|(at, _)| *at > ms)
            .flat_map(|(_, events)| sown(events))
            .find(|view| view.prefab == prefab_key(FLOWER))
            .unwrap();
        let at = flower.position;
        assert!(near(at[0], rest[0]) && near(at[2], rest[2]) && near(at[1], GROUND + 0.001));
    }
}

#[test]
fn healing_hit_bursts_flower() {
    let mut rig = bloom_rig();
    let (alice, bob) = (rig.join(1), rig.join(2));
    // Alice's strike hurts Bob in a moment of PvP.
    rig.pvp();
    let blow = flat_hit(300);
    let now = rig.at(0);
    rig.registry
        .strike(SessionId(1), Strike::Ability, Some(&blow), now, &|_| true)
        .unwrap();
    let world = rig.world;
    rig.registry
        .set_pvp(&mut rig.store, ADMIN, world, false, None)
        .unwrap();
    let most = rig.registry.player_health(SessionId(2)).unwrap().max;
    let near_mob = rig.mob_at(still_mob(), 4.5, 4.5);
    let far_mob = rig.mob_at(still_mob(), 8.5, 4.5);
    // Alice's flower at (0.5, 4.5), Bob and his plant 4.5 from it.
    let spawned = rig.spawn(EntitySpawn::new(FLOWER, [0.5, GROUND, 4.5], alice), 0);
    let flower = sown(&spawned)[0].entity;
    let mut ticks = vec![(0, sow(&mut rig, 2, 2.5, [0.0, -1.0, 0.0], 0))];
    rig.place(1, 0.5, 5.5);
    for ms in (40..=1_000).step_by(40) {
        let mut events = rig.tick(ms);
        if ms == 400 {
            events.extend(rig.fire(alice, [0.5, 33.2, 4.5], [0.0, -1.0, 0.0], 1, ms));
        }
        ticks.push((ms, events));
    }
    let plant = ticks
        .iter()
        .flat_map(|(_, events)| sown(events))
        .find(|view| view.owner == bob)
        .unwrap()
        .entity;
    // Alice's shot makes it whole; at the next tick it bursts and a hit cast by no one kills it.
    let whole = when(
        &ticks,
        |event| matches!(event, WorldEvent::Healed { target, health_after, .. } if *target == flower && *health_after == 100.0),
    );
    let [full] = whole[..] else {
        panic!("{whole:?}")
    };
    let burst = full + 40;
    let healed = when(
        &ticks,
        |event| matches!(event, WorldEvent::Healed { target, healer, health_after, .. } if *target == plant && *healer == alice && *health_after == 100.0),
    );
    assert_eq!(healed, [burst]);
    // Bob, untagged, gets an eighth of his most, once.
    let bobs: Vec<(u64, f64)> = ticks
        .iter()
        .flat_map(|(ms, events)| {
            to(events, 1)
                .into_iter()
                .filter_map(move |event| match event {
                    WorldEvent::Healed { target, amount, .. } if *target == bob => {
                        Some((*ms, *amount))
                    }
                    _ => None,
                })
        })
        .collect();
    assert_eq!(bobs, [(burst, most / 8.0)]);
    let died = when(
        &ticks,
        |event| matches!(event, WorldEvent::MobHit { mob, attacker: EntityId(0), died: true, form: HitForm::Effect { names_holder: true, .. }, .. } if *mob == flower),
    );
    assert_eq!(died, [burst]);
    let blast = when(
        &ticks,
        |event| matches!(event, WorldEvent::AbilityEntitySpawned(view) if view.prefab == prefab_key(FLOWER_BLAST) && view.caster == alice && view.parent == Some(flower)),
    );
    assert_eq!(blast, [burst]);
    // The blast hits the mob within 5 of it a tick later, the other none; the flower goes the
    // tick after.
    let hit = |mob: EntityId| {
        when(
            &ticks,
            |event| matches!(event, WorldEvent::MobHit { mob: m, attacker, .. } if *m == mob && *attacker == alice),
        )
    };
    assert_eq!(
        (hit(near_mob), hit(far_mob)),
        (vec![burst + 40], Vec::new())
    );
    let gone_at = when(
        &ticks,
        |event| matches!(event, WorldEvent::AbilityEntityGone { entity, .. } if *entity == flower),
    );
    assert_eq!(gone_at, [burst + 80]);
}
