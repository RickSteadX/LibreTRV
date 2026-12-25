//! Pickups, personal drops, random finders and a Doubloon's turrets.

use super::*;

/// A drop gives each player near its own cubes, told to all in one frame. The server picks them up
/// on its own 0.527 s on, a heal of 10 % each. Each cube goes when its flight is over.
#[test]
fn drop_cubes_reach_near_players() {
    const CURE: &str = "abilities/test/cure";
    let cure = HealingParameters {
        health_share: 0.1,
        ..HealingParameters::default()
    };
    let more = vec![effect(
        CURE,
        0x1D6,
        f32::MIN,
        &[],
        EffectDetail::Heal {
            heal: cure,
            resets_save: false,
        },
    )];
    let (mut rig, alice, bob) = pickup_rig(Vec::new(), 5, &[CURE], more);
    let vitals = rig.instance().sim.ents.vitals.get_mut(&alice).unwrap();
    let max = vitals.max;
    *vitals = crate::instance::Vitals::born(0.2 * max, max).unwrap();
    let told = urn_burst(&mut rig, alice, 0.5, 10);
    let cubes: Vec<&crate::loot::LootCube> = to(&told, 3)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::LootSpawned(cube) => Some(&**cube),
            _ => None,
        })
        .collect();
    let of = |who| cubes.iter().filter(|cube| cube.owner == who).count();
    assert_eq!((of(alice), of(bob), cubes.len()), (5, 5, 10), "{told:?}");
    let cube = cubes[0];
    assert!(cube.collects_itself && cube.sound == "$ZQ_SOUND");
    assert_eq!([cube.at.x, cube.at.z], [0.5, 0.5]);
    let speed = cube.toss.iter().map(|axis| axis * axis).sum::<f32>().sqrt();
    assert!(
        (speed - 11.0).abs() < 0.01 && cube.toss[1] > 10.0,
        "{cube:?}"
    );
    let picked = |events: &[Outgoing], who| {
        let told = to(events, 3).into_iter();
        told.filter(|event| matches!(event, WorldEvent::LootPickedUp { collector, .. } if *collector == who))
            .count()
    };
    let gone = |events: &[Outgoing]| {
        let told = to(events, 3).into_iter();
        told.filter(|event| matches!(event, WorldEvent::LootGone { .. }))
            .count()
    };
    assert_eq!(picked(&rig.tick(530), alice), 0);
    let late = rig.tick(540);
    assert_eq!((picked(&late, alice), picked(&late, bob)), (5, 5));
    let cures = heals(&late);
    assert_eq!(cures.len(), 5, "{late:?}");
    assert!(cures.iter().all(|cure| (cure.2 - 0.1 * max).abs() < 1e-3));
    // Alice's stood where they fell; Bob's fly the 40 blocks at 20 a second.
    assert_eq!(gone(&late) + gone(&rig.tick(580)), 5);
    assert_eq!(gone(&rig.tick(2_600)), 5);
}

/// A dead player gets no cubes, and a player who dies before its cubes are picked up loses them at
/// once, with nothing on it.
#[test]
fn absent_player_gets_no_cubes() {
    const CURE: &str = "abilities/test/cure";
    let cure = HealingParameters {
        health_share: 0.1,
        ..HealingParameters::default()
    };
    let more = vec![effect(
        CURE,
        0x1D6,
        f32::MIN,
        &[],
        EffectDetail::Heal {
            heal: cure,
            resets_save: false,
        },
    )];
    let (mut rig, alice, bob) = pickup_rig(Vec::new(), 5, &[CURE], more);
    let vitals = rig.instance().sim.ents.vitals.get_mut(&alice).unwrap();
    *vitals = crate::instance::Vitals::born(0.2 * vitals.max, vitals.max).unwrap();
    let late = rig.join(4);
    rig.place(4, 10.5, 0.5);
    let die = |rig: &mut Rig, session| {
        let at = rig.at(0);
        let players = &mut rig.instance().sim.players;
        players.get_mut(&SessionId(session)).unwrap().death = Some(crate::instance::Death::at(at));
    };
    die(&mut rig, 4);
    let told = urn_burst(&mut rig, alice, 0.5, 10);
    let owns = |who| {
        told_of(
            &told,
            3,
            |event| matches!(event, WorldEvent::LootSpawned(cube) if cube.owner == who),
        )
        .len()
    };
    assert_eq!((owns(alice), owns(bob), owns(late)), (5, 5, 0));
    die(&mut rig, 2);
    let gone = |event: &WorldEvent| matches!(event, WorldEvent::LootGone { .. });
    assert_eq!(told_of(&rig.tick(50), 3, gone).len(), 5);
    let picked = rig.tick(540);
    let by = |who| {
        told_of(&picked, 3, |event| {
            matches!(event, WorldEvent::LootPickedUp { collector, .. } if *collector == who)
        })
        .len()
    };
    assert_eq!((by(alice), by(bob)), (5, 0));
    assert_eq!(heals(&picked).len(), 5, "{picked:?}");
}

/// No more cubes of drops come than a world keeps.
#[test]
fn drop_caps_world_cubes() {
    let most = crate::effects::MAX_PICKUPS;
    let count = u32::try_from(most).unwrap();
    let (mut rig, alice, _) = pickup_rig(Vec::new(), count, &[], Vec::new());
    let told = urn_burst(&mut rig, alice, 0.5, 10);
    let cube = |event: &WorldEvent| matches!(event, WorldEvent::LootSpawned(_));
    assert_eq!(told_of(&told, 3, cube).len(), most);
}

/// A personal drop is its caster's player's alone, and a kill still drops its hit's candy.
#[test]
fn personal_drop_is_casters_alone() {
    const CANDY: &str = "abilities/test/cb1_candy";
    const MARK_K: &str = "abilities/test/cb1_mark";
    const MARK_K2: &str = "abilities/test/cb1_mark2";
    const OWN: &str = "abilities/test/cb1_own";
    const SHARED: &str = "abilities/test/cb1_shared";
    const LIST: &str = "abilities/test/cb1_list";
    let drop = |path: &str, count, personal| {
        let drop = PickupDrop {
            count,
            item: prefab_key(CANDY),
            reach: 45.0,
            personal,
            ..PickupDrop::default()
        };
        effect(path, 0x1D4, f32::MIN, &[], EffectDetail::Drop(drop))
    };
    let list = EffectDetail::Apply(ApplyEffects {
        effects: vec![prefab_key(MARK_K2), prefab_key(OWN)],
        ..ApplyEffects::default()
    });
    let at_spawn = AtSpawn {
        inline: Vec::new(),
        effects: vec![prefab_key(OWN)],
    };
    // A rig whose bullet's hit puts `on_hit` on a mob of `health` 3 blocks ahead of Alice.
    let rig_of = |on_hit: &str, health| {
        let prefabs = vec![
            bullet(0.25, on_hit),
            impact(9.0, Some(at_spawn.clone())),
            drop(OWN, 1, true),
            drop(SHARED, 2, false),
            effect(LIST, 0x5C, f32::MIN, &[], list.clone()),
            bare(MARK_K, 10.0),
            bare(MARK_K2, 10.0),
            Prefab {
                path: prefab_key(CANDY),
                components: vec![0x1D8],
                pickup_effects: vec![prefab_key(MARK_K)],
                ..Prefab::default()
            },
        ];
        let mut rig = Rig::new(vec![shooter(30.0, 1.0)], prefabs);
        let (alice, bob) = (rig.join(1), rig.join(2));
        rig.place(2, 0.5, 3.5);
        let mob = rig.mobs(1, MobSeed::new("testmob", Data::builtin(), health), 1)[0];
        (rig, alice, bob, mob)
    };
    let shoot = |rig: &mut Rig, alice| {
        fired(&rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, 0));
        [40, 80].map(|ms| rig.tick(ms)).concat()
    };
    let cubes = |events: &[Outgoing], session| -> Vec<(EntityId, [f32; 2])> {
        (to(events, session).into_iter())
            .filter_map(|event| match event {
                WorldEvent::LootSpawned(cube) => Some((cube.owner, [cube.at.x, cube.at.z])),
                _ => None,
            })
            .collect()
    };
    let holds = |rig: &Rig, who, mark: &str| {
        let mark = prefab_key(mark);
        rig.view()
            .sim
            .effects
            .on(who)
            .any(|held| held.prefab == mark)
    };
    let (mut rig, alice, bob, _) = rig_of(OWN, 1000.0);
    let told = shoot(&mut rig, alice);
    let at_mob = [3.5, 0.5];
    assert_eq!(cubes(&told, 1), [(alice, at_mob)], "{told:?}");
    assert_eq!(cubes(&told, 2), [(alice, at_mob)]);
    rig.tick(700);
    assert!(holds(&rig, alice, MARK_K) && !holds(&rig, bob, MARK_K));
    // Each player near its own two cubes of a shared drop, as the urn's.
    let (mut rig, alice, bob, _) = rig_of(SHARED, 1000.0);
    let shared = cubes(&shoot(&mut rig, alice), 1);
    let of = |who| shared.iter().filter(|(owner, _)| *owner == who).count();
    assert_eq!((of(alice), of(bob), shared.len()), (2, 2, 4));
    // Cast by an entity of Alice's: hers, and none with her 50 blocks off; none cast by the mob.
    let (mut rig, alice, _, mob_caster) = rig_of("", 1000.0);
    let place = [0.5, GROUND, 0.5];
    let cast = rig.spawn(EntitySpawn::new(IMPACT, place, alice), 0);
    assert_eq!(cubes(&cast, 2), [(alice, [0.5, 0.5])]);
    let cast = rig.spawn(EntitySpawn::new(IMPACT, place, mob_caster), 20);
    assert_eq!(cubes(&cast, 1), []);
    rig.place(1, 50.5, 0.5);
    let cast = rig.spawn(EntitySpawn::new(IMPACT, place, alice), 40);
    assert_eq!((cubes(&cast, 1), cubes(&cast, 2)), (Vec::new(), Vec::new()));
    // A killing hit still drops its candy; a later apply on the dead mob does not.
    let (mut rig, alice, _, dead) = rig_of(OWN, 50.0);
    assert_eq!(cubes(&shoot(&mut rig, alice), 1), [(alice, at_mob)]);
    assert!(rig.view().sim.ents.dead(dead));
    let later = rig.outside(90, |instance, now| {
        instance.sim.apply((dead, alice, None), OWN, Via::Hit, now)
    });
    assert_eq!(later.outcome(), Some(&Outcome::Refused(Refusal::NoHolder)));
    // Through a one-shot 0x5C: the candy on a kill but not its mark, both on a live mob.
    let marks = |events: &[Outgoing]| holders(&to(events, 1), &prefab_key(MARK_K2)).len();
    let (mut rig, alice, _, _) = rig_of(LIST, 50.0);
    let told = shoot(&mut rig, alice);
    assert_eq!((cubes(&told, 1), marks(&told)), (vec![(alice, at_mob)], 0));
    let (mut rig, alice, _, live) = rig_of(LIST, 1000.0);
    let told = shoot(&mut rig, alice);
    assert_eq!((cubes(&told, 1), marks(&told)), (vec![(alice, at_mob)], 1));
    assert!(holds(&rig, live, MARK_K2));
}

/// A random finder of a negative count keeps one, names ignore case, and a fire drops off a kill.
#[test]
fn negative_count_random_finder_keeps_one() {
    use libretrv_content::tables::{FuelDef, FuelDefs, FuelMode};
    let path = |name: &str| prefab_key(&format!("abilities/test/sh2_{name}"));
    let applies = |name: &str| Applies {
        effect: path(name),
        by_holder: true,
        ..Applies::default()
    };
    let pulse = |name: &str, period, finder| {
        let pulse = Pulse {
            applies: applies(&format!("{name}_mark")),
            period,
            ..still_pulse()
        };
        let held = effect(&path(name), 0x108, -1.0, &[], EffectDetail::Pulse(pulse));
        let mark = refreshable(bare(&path(&format!("{name}_mark")), 10.0));
        [
            Prefab {
                finder: Some(finder),
                ..held
            },
            mark,
        ]
    };
    let lower = Finder {
        source: "chunk".to_owned(),
        ..finder_of(0, 20.0, &["hostilevalidtarget"], "random")
    };
    let finders = [
        pulse(
            "a",
            5.0,
            Box::new(finder_of(-1, 20.0, &[HURTABLE, HOSTILE], RANDOM)),
        ),
        pulse(
            "upper",
            100.0,
            Box::new(finder_of(0, 20.0, &[HOSTILE], RANDOM)),
        ),
        pulse("lower", 100.0, Box::new(lower)),
    ];
    let minion = Prefab {
        path: path("minion"),
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: Vec::new(),
        }),
        lifetime: None,
        ..decoy()
    };
    let mut rig = Rig::new(
        Vec::new(),
        finders.into_iter().flatten().chain([minion]).collect(),
    );
    let (alice, bob) = (rig.join(1), rig.join(2));
    let near = [(5.5, 0.5), (0.5, 8.5), (-6.5, 0.5)].map(|(x, z)| rig.mob_at(standing_mob(), x, z));
    let far = rig.mob_at(standing_mob(), 25.5, 0.5);
    let lone = rig.mob_at(standing_mob(), -36.5, 0.5);
    rig.place(1, 0.5, 0.5);
    rig.place(2, -40.5, 0.5);
    let own = rig.spawn(
        EntitySpawn::new(&path("minion"), [2.5, GROUND, 2.5], alice),
        0,
    );
    let own = sown(&own)[0].entity;
    let wear = |rig: &mut Rig, who, name: &str, ms| {
        rig.outside(ms, |instance, now| {
            instance
                .sim
                .apply((who, who, None), &path(name), Via::Applier, now)
                .events
        })
    };
    // Whom each K add (true) and refresh touches, by the tick.
    let (mut ids, mut touched) = (BTreeMap::new(), Vec::new());
    let mut note = |ms, events: &[Outgoing]| {
        for event in to(events, 1) {
            match event {
                WorldEvent::EffectAdded {
                    holder,
                    effect,
                    prefab,
                    ..
                } if *prefab == path("a_mark") => {
                    ids.insert(*effect, *holder);
                    touched.push((ms, *holder, true));
                }
                WorldEvent::EffectRefreshed { holder, effect, .. } if ids.contains_key(effect) => {
                    touched.push((ms, *holder, false));
                }
                _ => {}
            }
        }
    };
    note(
        0,
        &[wear(&mut rig, alice, "a", 0), wear(&mut rig, bob, "a", 0)].concat(),
    );
    for ms in (40..=15_040).step_by(40) {
        note(ms, &rig.tick(ms));
    }
    let (theirs, hers): (Vec<_>, Vec<_>) =
        touched.into_iter().partition(|(.., who, _)| *who == lone);
    let fires = [0, 5_000, 10_000, 15_000];
    let refreshed = fires.map(|ms| (ms, lone, ms == 0));
    assert_eq!(theirs, refreshed);
    assert_eq!(
        hers.iter().map(|(ms, ..)| *ms).collect::<Vec<_>>(),
        fires,
        "{hers:?}"
    );
    assert!(
        hers.iter().all(|(_, who, _)| near.contains(who)),
        "{hers:?} {far}"
    );
    // Upper and lower case find the same: the three near mobs, not her minion.
    let found = |rig: &mut Rig, name: &str, ms| -> BTreeSet<EntityId> {
        let events = [wear(rig, alice, name, ms), rig.tick(ms + 40)].concat();
        let mark = path(&format!("{name}_mark"));
        holders(&to(&events, 1), &mark).into_iter().collect()
    };
    let upper = found(&mut rig, "upper", 15_100);
    assert_eq!(upper, near.into());
    assert_eq!(found(&mut rig, "lower", 15_200), upper);
    assert!(!upper.contains(&own));

    // A trigger's fire on a mob its hit just killed drops its cube alone.
    let trigger = |name: &str, cooldown| Trigger {
        on_dealt: true,
        dealt_tag: "x".into(),
        cooldown,
        on_holder: false,
        ..hearing(applies(name))
    };
    let drop = PickupDrop {
        count: 1,
        item: path("whisper"),
        reach: 45.0,
        personal: true,
        ..PickupDrop::default()
    };
    let gain = EffectDetail::Fuel {
        kind: 9,
        amount: 1.0,
    };
    let heard = |name: &str, cooldown| EffectDetail::Trigger(trigger(name, cooldown));
    let prefabs = vec![
        effect(&path("t"), 0x12C, -1.0, &[], heard("drop", 0.45)),
        effect(&path("t2"), 0x12C, -1.0, &[], heard("s", 0.0)),
        effect(
            &path("drop"),
            0x1D4,
            f32::MIN,
            &[],
            EffectDetail::Drop(drop),
        ),
        bare(&path("s"), 10.0),
        effect(&path("gain"), 0x20C, 0.0, &[], gain),
        Prefab {
            path: path("whisper"),
            components: vec![0x1D8],
            pickup_effects: vec![path("gain")],
            ..Prefab::default()
        },
        Prefab {
            tags: vec!["x".into()],
            ..blast(BLAST, 3.0, 100)
        },
    ];
    let pool = FuelDef {
        max: 11.0,
        mode: FuelMode::Keep,
        rate: 0.0,
        flags: Vec::new(),
    };
    let fuels = FuelDefs::from_defs([(9, pool)]);
    let mut rig = Rig::with_content(Vec::new(), prefabs, |content| content.with_fuels(fuels));
    // Her cooldowns run one second a second.
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed
    });
    rig.join(2);
    let weak = MobSeed {
        ai: standing_mob().ai,
        search: 0.0,
        ..MobSeed::new("testmob", Data::builtin(), 30.0)
    };
    let (m1, m2) = (
        rig.mob_at(weak, 4.5, 0.5),
        rig.mob_at(standing_mob(), 4.5, 10.5),
    );
    rig.place(1, 0.5, 0.5);
    rig.place(2, -40.5, 0.5);
    wear(&mut rig, alice, "t", 0);
    wear(&mut rig, alice, "t2", 0);
    let (mut cubes, mut fuel, mut put) = (Vec::new(), Vec::new(), Vec::new());
    let mut m1_went = Vec::new();
    for ms in (40..=1_400).step_by(40) {
        // At M1, then twice where M2, which they provoke, stands.
        let blows = [(0, m1), (200, m2), (480, m2)];
        if let Some(&(at, mob)) = blows.iter().find(|blow| blow.0 + 40 == ms) {
            let place = rig.view().sim.at(mob, rig.at(at)).expect("placed");
            rig.spawn(EntitySpawn::new(BLAST, place, alice), at);
        }
        for event in to(&rig.tick(ms), 1) {
            match event {
                WorldEvent::LootSpawned(cube) => {
                    cubes.push((ms, cube.owner, [cube.at.x, cube.at.z]));
                }
                WorldEvent::FuelChanged {
                    entity,
                    kind: 9,
                    new,
                    ..
                } if *entity == alice => fuel.push((ms, *new)),
                WorldEvent::EffectAdded { holder, prefab, .. } if *prefab == path("s") => {
                    put.push((ms, *holder));
                }
                WorldEvent::MobHit {
                    mob, died: true, ..
                } if *mob == m1 => m1_went.push(ms),
                WorldEvent::MobRemoved { mob, .. } if *mob == m1 => m1_went.push(ms),
                _ => {}
            }
        }
    }
    // Killed at 40, its cube at the next tick's fire, while it is still placed (gone at 120 or
    // later); none for M2's hit within the 0.45 s, one past it.
    assert!(
        m1_went.len() == 2 && m1_went[0] == 40 && m1_went[1] > 80,
        "{m1_went:?}"
    );
    let at = |(ms, owner, [x, z]): (u64, EntityId, [f32; 2])| (ms, owner, [x, z] == [4.5, 0.5]);
    let cubes: Vec<_> = cubes.into_iter().map(at).collect();
    assert_eq!(cubes, [(80, alice, true), (560, alice, false)]);
    // S off the same hits goes on the live M2 alone.
    assert!(
        put.iter().all(|(_, holder)| *holder == m2) && put[0].0 == 280,
        "{put:?}"
    );
    let picked = fuel.iter().map(|(ms, new)| (*ms >= 80 + 527, *new));
    assert_eq!(picked.collect::<Vec<_>>(), [(true, 1.0), (true, 2.0)]);
}

/// The finders `prefab` holds: its 0x1B0, its gate's, a shaped hit's and a spawn place's.
fn finders_in(prefab: &Prefab) -> Vec<&Finder> {
    let own = match prefab.effect.as_ref().map(|effect| &effect.detail) {
        Some(EffectDetail::ShapedHit(hit)) => Some(&hit.finder),
        Some(EffectDetail::Spawn(spawn)) => spawn.target.as_deref().map(|place| &place.finder),
        _ => None,
    };
    let finders = prefab.finder.as_deref().into_iter();
    (finders.chain(prefab.gate_finder.as_deref()).chain(own)).collect()
}

// a Doubloon's turrets and its drop off a kill

/// A Doubloon's finder fuels its taker's own turrets alone, and a kill still drops one.
#[test]
fn doubloon_fuels_only_its_takers_turrets() {
    use libretrv_content::tables::{FuelDef, FuelDefs, FuelMode, HAS_COMPONENT, TagOwner};
    let path = |name: &str| prefab_key(&format!("abilities/test/pc1_{name}"));
    let mut wears = full_trigger(&path("t"), &path("drop"));
    if let Some(Component {
        detail: EffectDetail::Trigger(heard),
        ..
    }) = &mut wears.effect
    {
        (heard.on_healed, heard.health_share, heard.on_holder) = (false, 0.0, false);
        (heard.on_dealt, heard.dealt_tag, heard.cooldown) = (true, "x".into(), 1.0);
    }
    let drop = PickupDrop {
        count: 1,
        item: path("doubloon"),
        reach: 45.0,
        personal: true,
        ..PickupDrop::default()
    };
    let upgrade = |name: &str, component: &str| {
        let pulse = Pulse {
            applies: Applies {
                effect: path("fuel"),
                by_holder: true,
                ..Applies::default()
            },
            period: 600.0,
            ..still_pulse()
        };
        let filter = Filter::Class {
            name: HAS_COMPONENT.into(),
            tag: component.into(),
            owner: TagOwner::Searcher,
        };
        let finder = Finder {
            types: vec![44],
            filter,
            ..finder_of(10, 30.0, &[], NONE)
        };
        Prefab {
            finder: Some(Box::new(finder)),
            ..effect(&path(name), 0x108, 1.0, &[], EffectDetail::Pulse(pulse))
        }
    };
    let fuel = EffectDetail::Fuel {
        kind: 4,
        amount: 1.0,
    };
    let turret = |name: &str, components: &[u64]| Prefab {
        path: path(name),
        components: [&decoy().components[..], components].concat(),
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: Vec::new(),
        }),
        lifetime: None,
        ..decoy()
    };
    let prefabs = vec![
        wears,
        effect(
            &path("drop"),
            0x1D4,
            f32::MIN,
            &[],
            EffectDetail::Drop(drop),
        ),
        Prefab {
            path: path("doubloon"),
            components: vec![0x1D8],
            pickup_effects: vec![path("f")],
            ..Prefab::default()
        },
        upgrade("f", "fuelupgrade"),
        upgrade("unnamed", "nosuchname"),
        effect(&path("fuel"), 0x20C, 0.0, &[], fuel),
        turret("fuelled", &[0x20E]),
        turret("plain", &[]),
        Prefab {
            tags: vec!["x".into()],
            ..blast(BLAST, 3.0, 100)
        },
    ];
    let ready = Prefabs::from_prefabs(prefabs.clone());
    let unnamed = Readiness::of_chain(&path("unnamed"), &ready);
    assert!(Readiness::of_chain(&path("t"), &ready).chain_ready());
    assert_eq!(unnamed.unknown_classes, [HAS_COMPONENT]);
    let pool = FuelDef {
        max: 6.0,
        mode: FuelMode::Keep,
        rate: 0.0,
        flags: Vec::new(),
    };
    let fuels = FuelDefs::from_defs([(4, pool)]);
    let mut rig = Rig::with_content(Vec::new(), prefabs, |content| content.with_fuels(fuels));
    // Her cooldowns run one second a second.
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed
    });
    let bob = rig.join(2);
    rig.place(1, 0.5, 0.5);
    rig.place(2, -40.5, 0.5);
    let weak = MobSeed {
        ai: standing_mob().ai,
        search: 0.0,
        ..MobSeed::new("testmob", Data::builtin(), 30.0)
    };
    let a = rig.mob_at(standing_mob(), 4.5, 0.5);
    let b = rig.mob_at(weak, 4.5, 10.5);
    let c = rig.mob_at(standing_mob(), -4.5, -10.5);
    let mut own = |name: &str, [x, z]: [f32; 2], owner| {
        let born = rig.spawn(EntitySpawn::new(&path(name), [x, GROUND, z], owner), 0);
        sown(&born)[0].entity
    };
    let m = own("fuelled", [2.5, 2.5], alice);
    let o = own("plain", [2.5, -2.5], alice);
    let n = own("fuelled", [-2.5, 2.5], bob);
    rig.outside(0, |instance, now| {
        let wears = (alice, alice, None);
        instance.sim.apply(wears, &path("t"), Via::Applier, now)
    });
    let (mut cubes, mut fuelled) = (Vec::new(), Vec::new());
    for ms in (40..=3_000).step_by(40) {
        let blows = [(0, a), (1_480, b), (1_960, c)];
        if let Some(&(at, mob)) = blows.iter().find(|blow| blow.0 + 40 == ms) {
            let place = rig.view().sim.at(mob, rig.at(at)).expect("placed");
            rig.spawn(EntitySpawn::new(BLAST, place, alice), at);
        }
        for event in to(&rig.tick(ms), 1) {
            match event {
                WorldEvent::LootSpawned(cube) => {
                    let placed = rig.view().sim.at(b, rig.at(ms)).is_some();
                    cubes.push((cube.owner, [cube.at.x, cube.at.z], placed));
                }
                WorldEvent::FuelChanged {
                    entity,
                    kind: 4,
                    new,
                    ..
                } => fuelled.push((*entity, *new)),
                _ => {}
            }
        }
    }
    assert_eq!(
        cubes,
        [(alice, [4.5, 0.5], true), (alice, [4.5, 10.5], true)]
    );
    assert_eq!(fuelled, [(m, 1.0), (m, 2.0)], "{o} {n}");
}

/// The install's `HasComponent` finders turn the Pirate Captain's Plunderbuss alone ready.
#[test]
fn doubloon_finders_ready_the_plunderbuss() {
    use libretrv_content::tables::{HAS_COMPONENT, TagOwner, finder_class};
    let Some(real) = installed() else {
        return;
    };
    let named = |prefab: &Prefab| -> Vec<(String, TagOwner)> {
        let nodes = finders_in(prefab)
            .into_iter()
            .flat_map(|f| f.filter.nodes());
        let named = nodes.filter_map(|node| match node {
            Filter::Class { name, tag, owner } if finder_class(name) == Some(HAS_COMPONENT) => {
                Some((tag.clone(), *owner))
            }
            _ => None,
        });
        named.collect()
    };
    let users: Vec<(&str, Vec<(String, TagOwner)>)> = (real.prefabs.iter())
        .map(|prefab| (prefab.path.as_str(), named(prefab)))
        .filter(|(_, names)| !names.is_empty())
        .collect();
    eprintln!("the HasComponent filters: {users:?}");
    let doubloon = |name: &str| format!("abilities/piratelord/doubloon_effect_{name}");
    let want = ["upgrade_turret_lifetime_spawner", "upgrade_turret_spawner"].map(doubloon);
    assert!(users.iter().map(|(path, _)| *path).eq(&want));
    let own = [("fuelupgrade".to_owned(), TagOwner::Searcher)];
    assert!(users.iter().all(|(_, names)| names == &own));
    // And First Mate, its gem's and the dead cannon2, whose turrets' hides run, and
    // Man o' War and its gem's, whose turrets throw. The turret's own throw is ready too, held
    // and as its brain's use, now that a mob's throw runs its slow (BrainThrow::runs_on_mob;
    // its 0x72 f10 is 0.5 in 103-457 and 103-475 alike, and a turret stands).
    let turned = turned_ready(&real, |reach| reach.iter().any(|p| !named(p).is_empty()));
    let items = [
        "cannon",
        "cannon2",
        "cannon_bomb",
        "man_o_war",
        "man_o_war_bomb",
        "man_o_war_effect_turret_shoot",
        "passive_spawndoubloon",
    ];
    assert_eq!(
        turned.uses,
        items.map(|item| format!("abilities/piratelord/{item}"))
    );
    let shoot = "abilities/piratelord/man_o_war_effect_turret_shoot";
    assert_eq!(turned.brain, [shoot]);
    assert!(turned.own.is_empty());
}
