//! Minion chains' readers, the death-tag gate and a netted kill's drop.

use super::*;

/// A meat's dino reads ready with bare health, a draw flag, an empty table and a parent's taunt.
#[test]
fn meat_dino_readiness_reads() {
    use libretrv_content::tables::Taunt;
    let path = |name: &str| prefab_key(&format!("abilities/test/dt1_{name}"));
    let mut spawn = spawner(&path("spawn"), &path("dino"), &[]);
    if let Some(Component {
        detail: EffectDetail::Spawn(spawn),
        ..
    }) = &mut spawn.effect
    {
        spawn.field_14 = vec![path("health")];
    }
    let health = EffectDetail::Stats(StatEffect {
        modifiers: Vec::new(),
        holder_is_source: false,
    });
    let taunt = EffectDetail::Taunt(Taunt { taunter: 0 });
    let bite = DamageInfo {
        factor: 1.75,
        ..DamageInfo::DEFAULT
    };
    let mut swing = brain_swing(&path("bite"), bite, MeleeShape::Sphere { radius: 1.0 }, 0.0);
    swing.brain_use = Some("AreaPhysics".into());
    swing.hits[0].2.on_hit = path("taunt");
    let base = vec![
        Prefab {
            path: path("meat"),
            components: vec![0x140, 0x142],
            at_spawn: Some(AtSpawn {
                inline: Vec::new(),
                effects: vec![path("spawn")],
            }),
            lifetime: Some(0.5),
            ..Prefab::default()
        },
        spawn,
        Prefab {
            path: path("dino"),
            behaviour: Some(Behaviour {
                class: "minionMelee".into(),
                reach: 2.0,
                give_up: 1.0,
                ..Behaviour::DEFAULT
            }),
            sequences: vec![brain_sequence(&[&path("bite")], 1)],
            ..chicken()
        },
        swing,
        effect(&path("taunt"), 0x296, 1.0, &[], taunt),
        effect(&path("health"), 0x110, f32::MIN, &[], health),
        bare(&path("draw"), 1.0),
    ];
    let ready = |change: &dyn Fn(&mut [Prefab])| {
        let mut prefabs = base.clone();
        change(&mut prefabs);
        Readiness::of_chain(&path("meat"), &Prefabs::from_prefabs(prefabs)).chain_ready()
    };
    let taunter = |prefabs: &mut [Prefab], by: i64| {
        prefabs[4].effect.as_mut().unwrap().detail = EffectDetail::Taunt(Taunt { taunter: by });
    };
    let meat_health = |prefabs: &mut [Prefab]| {
        prefabs[0].components.push(0x02);
        prefabs[0].health = Some(-1.0);
    };
    let draw = |prefabs: &mut [Prefab]| {
        if let Some(EffectDetail::Spawn(spawn)) = prefabs[1].effect.as_mut().map(|e| &mut e.detail)
        {
            spawn.field_14.push(path("draw"));
        }
    };
    let table = |prefabs: &mut [Prefab]| prefabs[2].components.push(0x4E);
    let empty = |prefabs: &mut [Prefab]| {
        table(prefabs);
        prefabs[2].empty_table = true;
    };
    let parent = |prefabs: &mut [Prefab]| taunter(prefabs, Taunt::PARENT);
    assert!(ready(&|_| {}), "the chain without the four");
    type Form<'a> = &'a dyn Fn(&mut [Prefab]);
    let forms: [Form<'_>; 4] = [&meat_health, &draw, &empty, &parent];
    for (n, form) in forms.iter().enumerate() {
        assert!(ready(form), "form {n}");
    }
    let all = |prefabs: &mut [Prefab]| forms.iter().for_each(|form| form(prefabs));
    assert!(ready(&all));
    let sheet = |prefabs: &mut [Prefab]| {
        meat_health(prefabs);
        prefabs[0].components.push(0x0E);
        prefabs[0].stats = Some(vec![0.0, 0.0, 10.0]);
    };
    assert!(!ready(&sheet), "a sheet and no death trigger");
    assert!(!ready(&table), "a table naming an item, spawned dropping");
    // Nor an empty table on a minion that does not walk, as the Bobble Pod's piñatas, whose spawn
    // takes no f14.
    let still = |prefabs: &mut [Prefab]| {
        let brain = prefabs[2].behaviour.as_mut().unwrap();
        brain.class = "turret".into();
        prefabs[2].sequences.clear();
        if let Some(EffectDetail::Spawn(spawn)) = prefabs[1].effect.as_mut().map(|e| &mut e.detail)
        {
            spawn.field_14.clear();
        }
    };
    assert!(ready(&still) && !ready(&|prefabs| (still(prefabs), empty(prefabs)).1));
    assert!(!ready(&|prefabs| taunter(prefabs, 2)), "its source's taunt");
}

/// The install's minion readers turn the Dino Tamer's Dino Buddies ready, and the Tomb Raiser's
/// passive, whose pets their summons' mods and taunt share.
#[test]
fn readers_ready_dino_and_raiser() {
    use libretrv_content::tables::Taunt;
    let Some(real) = installed() else {
        return;
    };
    let prefabs = &real.prefabs;
    fn detail(p: &Prefab) -> Option<&EffectDetail> {
        p.effect.as_ref().map(|effect| &effect.detail)
    }
    let parents = |p: &Prefab| matches!(detail(p), Some(EffectDetail::Taunt(t)) if t.taunter == Taunt::PARENT);
    let taunts: Vec<&str> = (prefabs.iter().filter(|p| parents(p)))
        .map(|p| p.path.as_str())
        .collect();
    assert_eq!(taunts, ["abilities/npc/summon/effect_taunt"]);
    let reaching = |p: &&Prefab| p.reaches().iter().any(|r| prefab_key(r) == taunts[0]);
    let swings: Vec<&Prefab> = prefabs.iter().filter(reaching).collect();
    assert!(!swings.is_empty());
    let mut users = Vec::new();
    for swing in &swings {
        let used = swing.brain_use.as_deref();
        assert!(
            used == Some("AreaPhysics") && swing.melee.is_some(),
            "{}",
            swing.path
        );
        let uses = |p: &&Prefab| {
            p.brain_abilities()
                .iter()
                .any(|a| prefab_key(a) == swing.path)
        };
        users.extend(prefabs.iter().filter(uses).map(|p| p.path.as_str()));
    }
    // The tank's and the Tomb Raiser's pets 4 and 5: a new user, a mob's above all, fails here.
    let pets = [
        "dinosaur_summon_tank",
        "tomb_raiser_subclass_pet4",
        "tomb_raiser_subclass_pet5",
    ];
    assert_eq!(users, pets.map(|pet| format!("npc/summon/{pet}")));
    let bare_health = |p: &Prefab| {
        let entity = p.effect.is_none() && p.kind != 0x58 && !p.is_minion() && !p.is_body();
        entity && p.health.is_some() && p.stats.is_none()
    };
    fn spawn(p: &Prefab) -> Option<&SpawnPrefabs> {
        match detail(p) {
            Some(EffectDetail::Spawn(spawn)) => Some(spawn),
            _ => None,
        }
    }
    let bare =
        |path: &String| matches!(prefabs.get(path).and_then(detail), Some(EffectDetail::Bare));
    let draws = |p: &Prefab| spawn(p).is_some_and(|spawn| spawn.field_14.iter().any(bare));
    let empty = |path: &String| {
        prefabs
            .get(path)
            .is_some_and(|p| p.is_minion() && p.empty_table)
    };
    let drops_empty = |p: &Prefab| {
        spawn(p).is_some_and(|spawn| spawn.flags[1] && spawn.prefabs.iter().any(empty))
    };
    let read = |p: &Prefab| bare_health(p) || draws(p) || drops_empty(p) || parents(p);
    let holders: Vec<&Prefab> = prefabs.iter().filter(|p| read(p)).collect();
    for holder in &holders {
        let ready = Readiness::of_chain(&holder.path, prefabs);
        let unread = (!ready.chain_ready()).then_some(&ready.unread);
        eprintln!("read by DT1: {} {unread:?}", holder.path);
    }
    let marker = "abilities/mods_01/dinotamer/deep_wounds_pet_effects_spawner";
    eprintln!(
        "{marker} ready: {}",
        Readiness::of_chain(marker, prefabs).chain_ready()
    );
    let turned = turned_ready(&real, |reach| reach.iter().any(|p| read(p)));
    let buddy =
        ["meat_summon", "ultimate/meat_summon"].map(|item| format!("abilities/dinotamer/{item}"));
    let tomb = "abilities/subclass/tomb_raiser/tomb_raiser".to_owned();
    assert_eq!(turned.uses, [&buddy[..], &[tomb]].concat());
    assert_eq!(
        turned.brain,
        ["abilities/NPC/summon/basic_attack_melee_taunt"]
    );
    let bite = prefab_key(turned.brain[0]);
    assert!(swings.iter().any(|swing| swing.path == bite));
    // Of the served mobs' own effects only the mana beeniebot's birth reads them (its prefab's
    // first at-spawn entry): a mob served since the gem worlds (the Skylands' mana mobs).
    assert_eq!(turned.own, ["npc/beeniebot_mana#0"]);
    // Nor does a mob trvd serves reach what they read: the roster's, the Titans' and what they
    // bear, their brains' uses and the keys these fire. The exceptions are the mana mobs' mana
    // spawns (the gem worlds' mana mobs) and the giantlands blastflower's spawns. Their draws
    // are read too (a turret's moves, the spawner's to run).
    let tower = crate::tower::TowerData::builtin();
    let titans = tower.floors.iter().map(|floor| floor.titan.as_str());
    let borne = prefabs.reach_mob(titans.clone()).borne;
    let kinds = real.mob_kinds.values().map(|kind| &*kind.prefab);
    let titans = titans.filter_map(|titan| prefabs.get(titan));
    let mut roots: Vec<&str> = Vec::new();
    for creature in kinds.chain(titans).chain(borne) {
        roots.push(&creature.path);
        for used in creature.brain_abilities() {
            roots.push(used);
            for state in prefabs.get(used).into_iter().flat_map(Prefab::use_states) {
                roots.extend(real.keys.fired(creature, state));
            }
        }
    }
    let reached = prefabs.reach_mob(roots).prefabs;
    let served: Vec<&str> = (reached.iter().filter(|p| read(p)))
        .map(|p| p.path.as_str())
        .collect();
    let mana = ["water", "opal", "air", "fire"]
        .map(|kind| format!("effects/mysticism/system/spawn_{kind}"));
    let blastflower = ["caterpillar_spawn_biggest", "beetle_spawn", "hellbug_spawn"]
        .map(|spawn| format!("abilities/npc/giantlands/blastflower_{spawn}"));
    assert_eq!(served, [&mana[..], &blastflower[..]].concat(), "{served:?}");
    for dino in ["tank", "dps", "stun"] {
        let dino = format!("npc/summon/dinosaur_summon_{dino}");
        let creature = prefabs.get(&dino).expect("a dino");
        for bite in creature.brain_abilities() {
            let swing = real.swings.get(&dino, bite).expect("a rig's swing");
            let hits: Vec<f32> = swing.hits().collect();
            let windows = swing.hit_windows();
            eprintln!("{dino} {bite}: hit windows {windows:?}, hits {hits:?}");
            assert!(!(windows.is_empty() && hits.is_empty()), "{dino} {bite}");
        }
    }
}

// the death-tag gate and a netted kill's drop

/// A death-tag gate hears a netted mob's death alone, and its meat drops while the mob lies there.
#[test]
fn death_tag_hears_netted_death() {
    let path = |name: &str| prefab_key(&format!("abilities/test/dt2_{name}"));
    // A trigger heard on f9 alone, of `gate`, its effect on its holder or on the dead.
    let heard = |name: &str, applies: &str, gate: &str, on_holder| {
        let mut heard = full_trigger(&path(name), &path(applies));
        if let Some(EffectDetail::Trigger(trigger)) = heard.effect.as_mut().map(|e| &mut e.detail) {
            (trigger.on_healed, trigger.on_near_death) = (false, true);
            (trigger.dead_tag, trigger.on_holder) = (gate.into(), on_holder);
        }
        heard
    };
    let drop = PickupDrop {
        count: 1,
        item: path("meat"),
        reach: 45.0,
        personal: true,
        ..PickupDrop::default()
    };
    let drop = effect(
        &path("drop"),
        0x1D4,
        f32::MIN,
        &[],
        EffectDetail::Drop(drop),
    );
    let net = vec!["net".to_owned()];
    let prefabs = vec![
        heard("g", "k", "net", true),
        heard("u", "k2", "", true),
        heard("t", "drop", "net", false),
        drop,
        Prefab {
            path: path("meat"),
            components: vec![0x1D8],
            pickup_effects: vec![path("f")],
            ..Prefab::default()
        },
        Prefab {
            tags: net.clone(),
            ..bare(&path("n"), 10.0)
        },
        // Of 1 s, a tick every 0.5 s of 1,000.
        Prefab {
            path: path("burn"),
            tags: net,
            ..burn(0.5, hit(1_000, ""))
        },
        bare(&path("k"), 10.0),
        bare(&path("k2"), 10.0),
        bare(&path("f"), 10.0),
        blast(BLAST, 1.0, 1),
    ];
    let mut rig = Rig::new(Vec::new(), prefabs);
    let (alice, bob) = (rig.join(1), rig.join(2));
    let weak = || MobSeed {
        ai: standing_mob().ai,
        search: 0.0,
        ..MobSeed::new("testmob", Data::builtin(), 30.0)
    };
    let [m1, m2, m3] =
        [(4.5, 0.5), (4.5, 10.5), (-6.5, 0.5)].map(|(x, z)| rig.mob_at(weak(), x, z));
    rig.place(1, 0.5, 0.5);
    rig.place(2, 0.5, 3.5);
    let put = |rig: &mut Rig, holder, name: &str, ms| {
        rig.outside(ms, |instance, now| {
            let sim = &mut instance.sim;
            sim.apply((holder, alice, None), &path(name), Via::Applier, now)
        })
    };
    for name in ["g", "u", "t"] {
        put(&mut rig, alice, name, 0);
    }
    put(&mut rig, m1, "n", 0);
    put(&mut rig, m3, "burn", 300);
    let (mut adds, mut cubes, mut died) = (Vec::new(), Vec::new(), BTreeMap::new());
    let mut m1_gone = None;
    for ms in (40..=1_600).step_by(40) {
        if let Some(&(at, mob)) = [(0, m1), (200, m2)].iter().find(|blow| blow.0 + 40 == ms) {
            let place = rig.view().sim.at(mob, rig.at(at)).expect("placed");
            rig.spawn(EntitySpawn::new(BLAST, place, bob), at);
        }
        let events = rig.tick(ms);
        for event in to(&events, 1) {
            match event {
                WorldEvent::EffectAdded { holder, prefab, .. } => {
                    let marks = ["k", "k2", "f"];
                    if let Some(&name) = marks.iter().find(|name| *prefab == path(name)) {
                        adds.push((ms, *holder, name));
                    }
                }
                WorldEvent::LootSpawned(cube) => {
                    cubes.push((ms, cube.owner, [cube.at.x, cube.at.z]));
                }
                WorldEvent::MobHit {
                    mob, died: true, ..
                } => _ = died.insert(*mob, ms),
                WorldEvent::MobRemoved { mob, .. } if *mob == m1 => m1_gone = Some(ms),
                _ => {}
            }
        }
        let told = |event: &&WorldEvent| matches!(event, WorldEvent::LootSpawned(_));
        let theirs = to(&events, 2).into_iter().filter(told).count();
        assert_eq!(theirs, to(&events, 1).into_iter().filter(told).count());
    }
    let [d1, d2, d3] = [m1, m2, m3].map(|mob| died[&mob]);
    assert_eq!([d1, d2], [40, 240]);
    let heard = |name| -> Vec<u64> {
        let of = adds
            .iter()
            .filter(|(_, who, of)| *of == name && *who == alice);
        of.map(|(ms, ..)| *ms).collect()
    };
    // At the tick after each death, M2's heard by the ungated trigger alone.
    assert_eq!(heard("k"), [d1 + 40, d3 + 40], "{adds:?}");
    assert_eq!(heard("k2"), [d1 + 40, d2 + 40, d3 + 40]);
    // M1's meat at its block while it still lies there, and M3's; each picked for F on her.
    let at_m1 = (d1 + 40, alice, [4.5, 0.5]);
    assert_eq!(cubes, [at_m1, (d3 + 40, alice, [-6.5, 0.5])]);
    assert!(m1_gone.is_some_and(|gone| gone > d1 + 40), "{m1_gone:?}");
    let fed: Vec<_> = (adds.iter().filter(|(_, _, name)| *name == "f"))
        .map(|(ms, holder, _)| (*ms, *holder))
        .collect();
    assert_eq!(fed.len(), cubes.len(), "{fed:?}");
    for (&(ms, holder), &(dropped, ..)) in fed.iter().zip(&cubes) {
        let picked = dropped + 527..dropped + 527 + 40;
        assert!(holder == alice && picked.contains(&ms), "{fed:?} {cubes:?}");
    }
}

/// EV20, OT11: the bee's `nova_stinger`, a 0x246 ring of five stingers, spawns them once at its
/// state's `interruptible` (its `instant_spin` holds no `hit_begin`, the install). Each is 1
/// block out from the bee's feet, 0.5 up, 72 degrees apart from its facing on. They fly straight out
/// at 10 blocks/s (`FUN_1407966b0`, `FUN_14086c630`), and its use ends there.
#[test]
fn the_bees_nova_spawns_five_stingers() {
    use libretrv_content::tables::{PatternShape, SpawnPattern};
    const BEE: &str = "npc/test_bee";
    const NOVA: &str = "abilities/test/nova_stinger";
    let nova = Prefab {
        path: prefab_key(NOVA),
        pattern: Some(Box::new(SpawnPattern {
            state: "instant_spin".into(),
            spawns: vec![prefab_key(BULLET); 5],
            cooldown: 8.0,
            shape: PatternShape::Ring {
                radius: 1.0,
                velocity: [0.0, 0.0, 10.0],
                offset: [0.0, 0.5, 0.0],
            },
        })),
        ..Prefab::default()
    };
    let bee = Prefab {
        path: prefab_key(BEE),
        sequences: ["abilities/test/basic".to_owned(), NOVA.to_owned()]
            .map(|ability| Sequence {
                abilities: vec![ability],
                weight: 1,
                condition: None,
            })
            .into(),
        ..Prefab::default()
    };
    let spin = Clip {
        duration: 1.333,
        keys: vec![(0.933, "interruptible".to_owned())],
        ..Clip::default()
    };
    let prefabs = vec![nova, bee.clone(), bullet(0.2, "")];
    let mut rig = Rig::with_content(Vec::new(), prefabs, |mut content| {
        let state = (
            (prefab_key(BEE), "instant_spin".to_owned()),
            KeyTimes { clips: vec![spin] },
        );
        content.keys = [state].into_iter().collect();
        content
    });
    let (_, _) = (rig.join(1), rig.join(2));
    let seed = MobSeed {
        prefab: Some(Arc::new(bee)),
        ..standing_mob()
    };
    let mob = rig.mob_at(seed, 10.5, 0.5);
    let (feet, yaw) = {
        let view = rig.view();
        (
            view.sim.at(mob, rig.t0).unwrap(),
            view.sim.yaw(mob).unwrap(),
        )
    };
    let mut told = rig.outside(0, |instance, now| {
        let prefabs = Arc::clone(&instance.sim.content);
        let mind = instance.sim.ents.brain.get_mut(&mob).unwrap();
        mind.begin_use(1, now, &prefabs.prefabs);
        Vec::new()
    });
    let mut stingers = Vec::new();
    for ms in (40..=2_000).step_by(40) {
        let events = rig.tick(ms);
        for event in to(&events, 1) {
            if let WorldEvent::BulletFired {
                owner,
                prefab,
                origin,
                velocity,
                ..
            } = event
                && *owner == mob
                && *prefab == prefab_key(BULLET)
            {
                stingers.push((ms, *origin, *velocity));
            }
        }
        told.extend(events);
    }
    assert_eq!(stingers.len(), 5, "{told:?}");
    for (k, (ms, origin, velocity)) in stingers.iter().enumerate() {
        // At the first tick past its `interruptible`.
        assert_eq!(*ms, 960);
        let angle = yaw + k as f32 * std::f32::consts::TAU / 5.0;
        let out = [angle.sin(), 0.0, angle.cos()];
        let want = [feet[0] + out[0], feet[1] + 0.5, feet[2] + out[2]];
        assert!(
            (0..3).all(|i| (origin[i] - want[i]).abs() < 1e-3),
            "{origin:?} {want:?}"
        );
        assert!(
            (0..3).all(|i| (velocity[i] - 10.0 * out[i]).abs() < 1e-3),
            "{velocity:?}"
        );
    }
    assert!(!rig.view().sim.ents.brain[&mob].uses.busy());
}

/// The Tomb Raiser's tier 1 passive, its power rank asked of no one, raises its pets at its
/// kills. It goes by its chooser's weights, 11, 3, 3, 3 and 1 of 21. The chance, the 30 s
/// cooldown and the pick are all on the instance's dice. Over 1,500 kills 9 s apart, pet1 is
/// about half of them and every pet comes.
#[test]
fn tomb_raiser_picks_by_weight() {
    let Some(real) = installed() else { return };
    let tier = "abilities/subclass/tomb_raiser/tomb_raiser_effect_tier1";
    let prefabs: Vec<Prefab> = real
        .prefabs
        .iter()
        .map(|prefab| {
            let mut prefab = prefab.clone();
            if prefab.path == tier {
                prefab.requirements = None;
            }
            prefab
        })
        .collect();
    let real = real.with_prefabs(Prefabs::from_prefabs(prefabs));
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    // Her cooldowns run one second a second.
    let alice = rig.join_seeded(1, |mut seed: PlayerSeed| {
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        most(1e9)(seed)
    });
    let now = rig.at(0);
    let worn = (rig.instance().sim).apply((alice, alice, None), tier, Via::Applier, now);
    assert!(matches!(worn.outcome(), Some(Outcome::Added(_))));
    let mut blow = libretrv_content::tables::DamageInfo::DEFAULT;
    blow.flat = 1_000_000;
    let mut raised: BTreeMap<String, u32> = BTreeMap::new();
    for kill in 0..1_500 {
        let ms = 1_000 + kill * 9_000;
        rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 1.0), 1);
        let struck = rig.registry.strike(
            SessionId(1),
            Strike::Ability,
            Some(&blow),
            rig.at(ms),
            &|_| true,
        );
        assert!(struck.unwrap().hits == 1);
        for tick in 1..=10 {
            for event in to(&rig.tick(ms + 40 * tick), 1) {
                if let WorldEvent::MinionSpawned(view) = event {
                    *raised.entry(view.prefab.clone()).or_default() += 1;
                }
            }
        }
    }
    let pet = |n: u32| {
        raised
            .get(&format!("npc/summon/tomb_raiser_subclass_pet{n}"))
            .copied()
    };
    let all: u32 = raised.values().sum();
    let first = f64::from(pet(1).unwrap_or(0)) / f64::from(all);
    assert!(
        raised.len() == 5 && (1..=5).all(|n| pet(n).is_some()),
        "{raised:?}"
    );
    assert!((0.45..0.62).contains(&first) && all > 150, "{raised:?}");
}
