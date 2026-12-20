//! A walker's finder-gated self-cast, a minion's own hit, and seekers.

use super::*;

/// A `minionMelee` whose self-cast behind a `finder` gate of `gate` kills it and blows it up: the
/// rig, the walker and, with `foe`, a mob.
fn seeking_walker(foe: bool, life: f64, gate: f32) -> (Rig, EntityId, Option<EntityId>) {
    let path = |name: &str| prefab_key(&format!("abilities/test/sh4_{name}"));
    let UseKind::SelfCast(cast) = item_burst(&path("kill")).kind else {
        unreachable!("a self-cast");
    };
    let gate = Finder {
        source: "chunk".into(),
        ..finder_of(1, gate, &[HOSTILE_VALID_TARGET], "random")
    };
    let explode = Prefab {
        path: path("explode"),
        components: vec![SELF_CAST_USE, 0x11E],
        self_cast: Some(Box::new(cast)),
        brain_use: Some("finder".into()),
        gate_finder: Some(Box::new(gate)),
        ..Prefab::default()
    };
    let all = DamageParameters {
        hit: DamageInfo {
            health_share: 1.0,
            ..DamageInfo::DEFAULT
        },
        ..hit(0, "")
    };
    let kill = Prefab {
        path: path("kill"),
        ..burn(0.5, all)
    };
    let mut dying = full_trigger(&path("dying"), &path("blow"));
    if let Some(Component {
        detail: EffectDetail::Trigger(trigger),
        ..
    }) = &mut dying.effect
    {
        (trigger.on_healed, trigger.health_share, trigger.on_death) = (false, 0.0, true);
    }
    let base = chicken();
    // It takes its hits whole, as the seekers' 0x0E.
    let mut stats = base.stats.clone().expect("stats");
    stats[crate::combat::INCOMING_DAMAGE] = 1.0;
    let creature = Prefab {
        components: [base.components.as_slice(), &[0x140]].concat(),
        stats: Some(stats),
        behaviour: Some(Behaviour {
            class: "minionMelee".into(),
            reach: 2.0,
            give_up: 5.0,
            follow: 1.0,
            ..Behaviour::DEFAULT
        }),
        search: Some(100.0),
        // The seekers' 0x56 f22: it takes a foe it can walk to.
        walks_to: true,
        action_time: Some(1.0),
        sequences: vec![brain_sequence(&[&path("explode")], 1)],
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: vec![path("dying")],
        }),
        ..base
    };
    let ring = still_ring(1.0);
    let more = vec![
        explode,
        kill,
        dying,
        spawner(&path("blow"), &path("blast"), &[]),
        blast(&path("blast"), 1.75, 10),
    ];
    let (mut rig, alice) = wearing_ring((ring, 1), (creature, life), (&[], more));
    assert!(rig.view().content().abilities.engine_ready(CHARM));
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let mob = foe.then(|| rig.mob_at(standing_mob(), 8.5, 0.5));
    let told = ring_key(&mut rig, alice, 10);
    (rig, sown(&told)[0].entity, mob)
}

/// A seeker takes the mob it can walk to over a nearer one boxed in.
#[test]
fn seeker_prefers_reachable_mob() {
    let (mut rig, _, _) = seeking_walker(false, 15.0, 3.0);
    let boxed = rig.mob_at(standing_mob(), 5.5, 0.5);
    let open = rig.mob_at(standing_mob(), 0.5, 9.5);
    let y = GROUND as i32;
    let walls = [[4, 0], [6, 0], [5, -1], [5, 1]].into_iter();
    let walls = walls.flat_map(|[x, z]| [[x, y, z], [x, y + 1, z]]);
    rig.wall(&walls.chain([[5, y + 2, 0]]).collect::<Vec<_>>());
    let hit: Vec<EntityId> = (1..150u64)
        .flat_map(|tick| mobs_hit(&rig.tick(10 + tick * 40)))
        .collect();
    assert!(hit.contains(&open) && !hit.contains(&boxed), "{hit:?}");
}

/// A seeker walks its path round a wall (`FUN_1406130a0`) until its gate finds the mob behind
/// it.
#[test]
fn seeker_walks_around_wall() {
    let (mut rig, _, mob) = seeking_walker(true, 15.0, 3.0);
    let mob = mob.expect("placed");
    let y = GROUND as i32;
    let wall: Vec<[i32; 3]> = (-3..=3).flat_map(|z| [[5, y, z], [5, y + 1, z]]).collect();
    rig.wall(&wall);
    let hit: Vec<EntityId> = (1..150u64)
        .flat_map(|tick| mobs_hit(&rig.tick(10 + tick * 40)))
        .collect();
    assert!(hit.contains(&mob), "{hit:?}");
}

/// A world's walks keep within the tick's pops and serve every brain, 64 players on.
#[test]
fn path_pops_per_tick_bounded() {
    let walker = Prefab {
        path: "npc/test/ml6_walker".into(),
        walks_to: true,
        ..Prefab::default()
    };
    let seed = MobSeed {
        prefab: Some(Arc::new(walker.clone())),
        search: 10.0,
        crowds: false,
        ..standing_mob()
    };
    // A world that keeps them all, past tuning's `max_mobs` of 64.
    let mut tuning = Data::builtin().tuning().clone();
    tuning.world.max_mobs = 600;
    let data = Arc::new((**Data::builtin()).clone().with_tuning(tuning));
    let mut rig = Rig::with_content(Vec::new(), vec![walker], |content| WorldContent {
        data,
        ..content
    });
    rig.join(1);
    rig.join(2);
    let y = GROUND as i32;
    let stand = |rig: &mut Rig, session, at: [f32; 3]| {
        let at = Position::new(at[0], at[1], at[2]);
        let moved =
            (rig.registry).move_player(SessionId(session), at, Rotation::default(), [0.0; 3]);
        moved.unwrap();
    };
    let (mut idle, mut chasers) = (Vec::new(), Vec::new());
    for k in 0..64 {
        let (x, z) = (30 * (k % 8) - 105, 30 * (k / 8) - 105);
        rig.wall(&(0..6).map(|dy| [x, y + dy, z]).collect::<Vec<_>>());
        let session = 10 + k as u64;
        let player = rig.join(session);
        let top = [x as f32 + 0.5, GROUND + 6.0, z as f32 + 0.5];
        stand(&mut rig, session, top);
        for n in 0..9 {
            let mob = rig.mob_at(seed.clone(), x as f32 + 4.5, z as f32 - 3.5 + n as f32);
            if n < 5 {
                idle.push(mob);
            } else {
                chasers.push((mob, player));
            }
        }
    }
    for session in [1, 2] {
        stand(&mut rig, session, [140.0, GROUND, -140.0]);
    }
    let start = rig.at(0);
    for &(mob, player) in &chasers {
        let brain = rig.instance().sim.ents.brain.get_mut(&mob).expect("a mob");
        brain.ai.provoke(player, start);
    }
    let per_tick = rig.view().content().data.tuning().walks.pops_per_tick;
    let mut served = BTreeSet::new();
    for tick in 1..=250u64 {
        rig.tick(tick * 40);
        let sim = &rig.view().sim;
        assert!(sim.walks.spent() <= per_tick, "{}", sim.walks.spent());
        served.extend(sim.taken.keys().map(|&(mob, _)| mob));
        let routed = |&&(mob, _): &&(EntityId, EntityId)| sim.ents.brain[&mob].ai.routed();
        served.extend(chasers.iter().filter(routed).map(|&(mob, _)| mob));
    }
    let unserved = (idle.iter().chain(chasers.iter().map(|(mob, _)| mob)))
        .filter(|mob| !served.contains(mob))
        .count();
    assert_eq!(unserved, 0);
}

/// A walker's finder-gated self-cast kills it by its own hit, and its death blast hits once.
#[test]
fn gated_self_cast_blasts_once() {
    let (mut rig, id, mob) = seeking_walker(true, 15.0, 3.0);
    let mob = mob.expect("placed");
    let (mut used, mut died, mut hits, mut blasts) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    // Within the gate's 3 plus one tick's step at its chase speed, the chicken's 10 blocks a second.
    let step = 0.04 * 10.0;
    let (mut last, mut within) = (None, None);
    for tick in 1..150u64 {
        let ms = 10 + tick * 40;
        let events = rig.tick(ms);
        let gap = [id, mob].map(|at| rig.view().sim.at(at, rig.at(ms)));
        if let [Some(here), Some(there)] = gap
            && (here[0] - there[0]).hypot(here[2] - there[2]) <= 3.0 + step
        {
            within.get_or_insert(ms);
        }
        for event in to(&events, 1) {
            match event {
                WorldEvent::MinionUsed { minion, .. } if *minion == id => {
                    let [here, there] = [id, mob].map(|at| rig.view().sim.at(at, rig.at(ms)));
                    let (here, there) = (here.expect("placed"), there.expect("placed"));
                    used.push((ms, (here[0] - there[0]).hypot(here[2] - there[2])));
                }
                WorldEvent::MobHit { mob: hit, .. } if *hit == mob => hits.push(ms),
                WorldEvent::MobHit {
                    mob, died: true, ..
                } if *mob == id => died.push(ms),
                _ => {}
            }
        }
        blasts.extend(born(&events).into_iter().map(|view| (ms, view.position)));
        last = rig.view().sim.at(id, rig.at(ms)).or(last);
    }
    assert_eq!(used.len(), 1, "{used:?}");
    let (at, gap) = used[0];
    assert!(
        at > 500 && gap > 2.0 && gap <= 3.0 + step,
        "{at} {gap} {step}"
    );
    // A refused try waits 0.25 s: the use comes by the try after the walker first stands there.
    let first = within.expect("within");
    assert!(at <= first + 250 + 40, "{at} {first}");
    assert_eq!(died.len(), 1, "{died:?}");
    assert!((at + 480..at + 560).contains(&died[0]), "{at} {died:?}");
    let [(born_at, place)] = blasts[..] else {
        panic!("{blasts:?}");
    };
    assert!(
        born_at >= died[0] && distance(place, last.expect("placed")) < 0.5,
        "{place:?}"
    );
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert!(hits[0] >= born_at);
    // With no foe it follows its owner 6 off, uses nothing and ends at its 3 s life, unblown.
    let (mut rig, id, _) = seeking_walker(false, 3.0, 3.0);
    rig.place(1, 6.5, 0.5);
    let mut nearest = f32::MAX;
    for tick in 1..120u64 {
        let ms = 10 + tick * 40;
        let events = rig.tick(ms);
        assert!(born(&events).is_empty());
        for event in to(&events, 1) {
            let acts = matches!(event, WorldEvent::MinionUsed { minion, .. } if *minion == id)
                || matches!(event, WorldEvent::MobHit { mob, .. } if *mob == id);
            assert!(!acts, "{event:?}");
        }
        if let Some(at) = rig.view().sim.at(id, rig.at(ms)) {
            nearest = nearest.min(distance(at, [6.5, at[1], 0.5]));
        } else {
            assert!(ms > 3_000, "{ms}");
        }
    }
    assert!(nearest < 2.0, "{nearest}");
    assert!(rig.view().sim.at(id, rig.at(4_810)).is_none());
    // A gate of 0.5, which the mob stands out of: the walker stands within 2 of it, uses nothing.
    let (mut rig, id, mob) = seeking_walker(true, 15.0, 0.5);
    let mob = mob.expect("placed");
    let mut near = Vec::new();
    for tick in 1..150u64 {
        let ms = 10 + tick * 40;
        let events = rig.tick(ms);
        for event in to(&events, 1) {
            let acts = matches!(event, WorldEvent::MinionUsed { minion, .. } if *minion == id)
                || matches!(event, WorldEvent::MobHit { mob, .. } if *mob == id);
            assert!(!acts, "{event:?}");
        }
        let [here, there] = [id, mob].map(|at| rig.view().sim.at(at, rig.at(ms)));
        let (here, there) = (here.expect("alive"), there.expect("placed"));
        if (here[0] - there[0]).hypot(here[2] - there[2]) <= 2.0 {
            near.push(ms);
        }
    }
    assert!(
        near.len() > 25 && near[near.len() - 1] - near[0] > 1_000,
        "{near:?}"
    );
}

/// An energy pickup cuts what cools, and a super buff's cubes give one scale for its life.
#[test]
fn pickup_cuts_cooldowns() {
    const ENERGY: &str = "abilities/test/energy";
    const BIG: &str = "abilities/test/big";
    let cut = CooldownChange {
        add: -2.0,
        multiply: 1.0,
        slots: Vec::new(),
        may_lengthen: false,
        except: Vec::new(),
    };
    let grow = EffectDetail::Resize {
        factor: 1.85,
        other_parts: false,
    };
    let more = vec![
        effect(ENERGY, 0x22C, 0.0, &[], EffectDetail::CooldownChange(cut)),
        refreshable(effect(BIG, 0x156, 12.0, &[], grow)),
    ];
    let path = prefab_key("abilities/test/cooling");
    let cooling = AbilityUse {
        path: path.clone(),
        slot_type: Some(9),
        ..stock(1)
    };
    let (mut rig, alice, _) = pickup_rig(vec![cooling], 3, &[ENERGY, BIG], more);
    assert_eq!(
        rig.registry.switch_cooldowns(SessionId(1), &[path]).len(),
        1
    );
    let sizes = |events: &[Outgoing]| -> Vec<f32> {
        let told = to(events, 3).into_iter();
        told.filter_map(|event| match event {
            WorldEvent::PlayerResized { player, factor } if *player == alice => Some(*factor),
            _ => None,
        })
        .collect()
    };
    urn_burst(&mut rig, alice, 0.5, 10);
    let late = rig.tick(540);
    let cuts = to(&late, 1).into_iter().filter_map(|event| match event {
        WorldEvent::CooldownChanged { remaining, .. } => Some(*remaining),
        _ => None,
    });
    assert_eq!(cuts.collect::<Vec<_>>(), [18.0, 16.0, 14.0], "{late:?}");
    assert_eq!(sizes(&late), [1.85], "{late:?}");
    assert!((rig.instance().sim.scale_of(alice) - 0.5 * 1.85).abs() < 1e-3);
    assert_eq!(sizes(&rig.tick(12_600)), [1.0]);
}
