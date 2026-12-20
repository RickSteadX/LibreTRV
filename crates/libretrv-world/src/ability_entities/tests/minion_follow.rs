//! A walking minion's follow and a ring's start, and a minion shooter.

use super::*;

/// A walking minion follows its owner at her pace, and a ring starts at her heading.
#[test]
fn minion_matches_owner_pace() {
    use crate::mobs::sheet::MATCH_LABEL;
    use crate::stats::op::SET;
    let creature = Prefab {
        behaviour: Some(Behaviour {
            class: "minionMelee".into(),
            reach: 2.0,
            give_up: 1.0,
            follow: 2.5,
            ..Behaviour::DEFAULT
        }),
        sequences: Vec::new(),
        ..chicken()
    };
    let ring = still_ring(1.0);
    let (mut rig, alice) = wearing_ring((ring, 3), (creature, 60.0), (&[], Vec::new()));
    rig.join(2);
    let east = Rotation::new(std::f32::consts::FRAC_PI_2, 0.0);
    let run = |rig: &mut Rig, x: f32, velocity: [f32; 3]| {
        let at = Position::new(x, GROUND, 0.5);
        rig.registry
            .move_player(SessionId(1), at, east, velocity)
            .unwrap();
    };
    run(&mut rig, 0.5, [0.0; 3]);
    let told = ring_key(&mut rig, alice, 10);
    let views = sown(&told);
    let at: Vec<[f32; 2]> = (views.iter())
        .map(|view| [view.position[0], view.position[2]])
        .collect();
    let apart = |[ax, az]: [f32; 2], [bx, bz]: [f32; 2]| (ax - bx).hypot(az - bz);
    assert_eq!(at.len(), 3);
    assert!(near(at[0][0], 1.5) && near(at[0][1], 0.5), "{at:?}");
    let spaced = [(0, 1), (1, 2), (2, 0)].map(|(a, b)| apart(at[a], at[b]));
    let even = at.iter().all(|&p| near(apart(p, [0.5, 0.5]), 1.0));
    assert!(
        even && spaced.iter().all(|d| near(*d, 3f32.sqrt())),
        "{at:?}"
    );
    let id = views[0].entity;
    let (mut states, mut sets, mut paces, mut stops) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut mob = None;
    for tick in 1..250u64 {
        let ms = 10 + tick * 40;
        // She runs from 0.4 s to 2.4 s, then stands, steps 0.45 on at 5 s, inside the 0.5
        // margin; a mob comes at 8 s.
        let nudge = if ms >= 5_010 { 0.45 } else { 0.0 };
        let x = 0.5 + 6.0 * (ms.clamp(400, 2_400) - 400) as f32 / 1000.0 + nudge;
        let going = (400..2_400).contains(&ms);
        run(&mut rig, x, if going { [6.0, 0.0, 0.0] } else { [0.0; 3] });
        if ms == 8_010 {
            mob = Some(rig.mob_at(standing_mob(), 20.5, 0.5));
            run(&mut rig, x, [0.0; 3]);
        }
        for event in to(&rig.tick(ms), 1) {
            match event {
                WorldEvent::WalkerState { minion, state, .. } if *minion == id => {
                    states.push(*state);
                }
                WorldEvent::MobSheetChanged { mob, change } if *mob == id => {
                    let added = change.added.iter().map(|(_, entry)| {
                        let m = &entry.modifier;
                        (m.stat, m.op, m.amount, m.label.clone(), entry.source)
                    });
                    sets.push((added.collect::<Vec<_>>(), change.removed.len()));
                }
                WorldEvent::MobMoved {
                    mob,
                    position,
                    velocity,
                    ..
                } if *mob == id => {
                    paces.push((ms, velocity[0].hypot(velocity[2])));
                    if *velocity == [0.0; 3] && ms < 8_010 {
                        stops.push(*position);
                    }
                }
                _ => {}
            }
        }
    }
    let mob = mob.unwrap();
    use MobState::{Chase, Follow, Idle};
    assert_eq!(states, [Follow, Idle, Chase { target: mob }], "{paces:?}");
    // Its owner's 6 a second as stat 8 set to 60, while she runs; then a walk of 6 * 0.3.
    let set = (8, SET, 60.0, MATCH_LABEL.into(), id.0 as i64);
    assert_eq!(sets, [(vec![set], 0), (Vec::new(), 1)]);
    let running: Vec<f32> = (paces.iter())
        .filter(|(ms, pace)| *ms < 2_400 && *pace > 0.0)
        .map(|(_, pace)| *pace)
        .collect();
    assert!(
        !running.is_empty() && running.iter().all(|pace| near(*pace, 6.0)),
        "{paces:?}"
    );
    let walked = paces
        .iter()
        .any(|(ms, pace)| *ms > 2_400 && near(*pace, 1.8));
    assert!(walked, "{paces:?}");
    // It stood within 2.5 of her before the mob came.
    let stood = stops.last().expect("a stop");
    let away = (stood[0] - 12.5).hypot(stood[2] - 0.5);
    assert!((2.0..=2.5).contains(&away), "{stops:?}");
}

// a minion shooter, the Tomb Raiser's pet3

/// A `minionShooter` with no foe follows its owner past its f5; with a foe 15 off it closes to
/// within its f1, not to a melee brain's hold, stops and shoots its 0xBA at it there.
#[test]
fn shooter_minion_holds_reach() {
    const SHOOT: &str = "abilities/test/pet_shoot";
    const DART: &str = "abilities/test/pet_dart";
    let UseKind::Shooter(thrower) = shooter(30.0, 2.0).kind else {
        unreachable!()
    };
    let shoot = Prefab {
        path: prefab_key(SHOOT),
        shooter: Some(Box::new(Shooter {
            bullets: vec![DART.into()],
            ..thrower
        })),
        ..Prefab::default()
    };
    let dart = projectile(DART, 0x40F, None, hit(0, ""), 0.0);
    let creature = Prefab {
        behaviour: Some(Behaviour {
            class: Behaviour::MINION_SHOOTER.into(),
            near: 3.0,
            reach: 6.0,
            give_up: 1.0,
            back_away: 0.0,
            follow: 1.0,
            wide: None,
        }),
        sequences: vec![brain_sequence(&[SHOOT], 1)],
        ..chicken()
    };
    let times = ShotTimes {
        duration: 0.5,
        interruptible: None,
        shots: vec![ShotEvent {
            time: 0.2,
            origin: [0.0, 1.0, 0.0],
        }],
        sides: false,
    };
    let (mut rig, alice) = wearing_ring_in(
        (still_ring(1.0), 1),
        (creature, 60.0),
        (&[], vec![shoot, dart]),
        (&[], |mut content: WorldContent| {
            content.shots = [((prefab_key(THROWN), prefab_key(SHOOT)), times)]
                .into_iter()
                .collect();
            content
        }),
    );
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let told = ring_key(&mut rig, alice, 10);
    let id = sown(&told)[0].entity;
    // She walks 6 east and stands; no foe is near.
    rig.place(1, 6.5, 0.5);
    let (mut states, mut stops, mut shots) = (Vec::new(), Vec::new(), Vec::new());
    let mut mob = None;
    for tick in 1..250u64 {
        let ms = 10 + tick * 40;
        if ms == 4_010 {
            mob = Some(rig.mob_at(standing_mob(), 21.5, 0.5));
        }
        for event in to(&rig.tick(ms), 1) {
            match event {
                WorldEvent::WalkerState { minion, state, .. } if *minion == id => {
                    states.push(*state);
                }
                WorldEvent::MobMoved {
                    mob,
                    position,
                    velocity,
                    ..
                } if *mob == id && *velocity == [0.0; 3] => stops.push((ms, *position)),
                WorldEvent::BulletFired {
                    owner, velocity, ..
                } if *owner == id => shots.push((ms, *velocity)),
                _ => {}
            }
        }
    }
    let mob = mob.unwrap();
    use MobState::{Chase, Follow};
    assert_eq!(states.first(), Some(&Follow), "{states:?}");
    assert!(states.contains(&Chase { target: mob }), "{states:?}");
    assert!(!states.contains(&MobState::GiveUp), "{states:?}");
    // It stood within its follow of her before the mob came.
    let from = |at: [f32; 3], x: f32| (at[0] - x).hypot(at[2] - 0.5);
    let (_, stood) = stops.iter().rfind(|(ms, _)| *ms < 4_010).expect("a stop");
    assert!(from(*stood, 6.5) <= 1.5, "{stops:?}");
    // Then it stood within 6 of the mob, past a melee brain's hold of 5.28, and shot at it.
    let (_, held) = stops.last().expect("a stop");
    assert!((5.3..=6.0).contains(&from(*held, 21.5)), "{stops:?}");
    assert!(!shots.is_empty() && shots.iter().all(|(ms, _)| *ms > 4_010));
    assert!(
        shots.iter().all(|(_, v)| v[0] > 20.0),
        "at the mob: {shots:?}"
    );
}

const REBIRTH_TIMER: &str = "abilities/test/rebirth_timer";
const REBIRTH_SPLIT: &str = "abilities/test/rebirth_split";
const REBIRTH_DELAY: &str = "abilities/test/rebirth_delay";
const PLANT_SPAWNER: &str = "abilities/test/plant_spawner";
const PLANT_FUEL: &str = "abilities/test/plant_fuel";

/// An applier's s1.f4 feeds its owner's effect, untold, and a spawn list spawns no effect.
#[test]
fn applier_f4_feeds_owners_effect() {
    let delay = prefab_key(REBIRTH_DELAY);
    let mut rig = garden(
        |plant| {
            if let Some(at_spawn) = &mut plant.at_spawn {
                at_spawn.effects = vec![prefab_key(REBIRTH_TIMER)];
            }
            let timer = EffectDetail::Periodic(Periodic {
                applies: by_holder(REBIRTH_SPLIT),
                period: 0.25,
                always: true,
                at_once: false,
            });
            let split = EffectDetail::Apply(ApplyEffects {
                effects: vec![prefab_key(REBIRTH_DELAY)],
                to_owner: true,
                ..ApplyEffects::default()
            });
            let mut spawns = spawner(PLANT_SPAWNER, SEEDLING_PLANT, &[]);
            if let Some(EffectDetail::Spawn(spawn)) = spawns.effect.as_mut().map(|e| &mut e.detail)
            {
                spawn.prefabs.insert(0, prefab_key(PLANT_FUEL));
            }
            let fuel = EffectDetail::Fuel {
                kind: 4,
                amount: 1.0,
            };
            vec![
                effect(REBIRTH_TIMER, 0x13C, -1.0, &[], timer),
                effect(REBIRTH_SPLIT, 0x5C, f32::MIN, &[], split),
                Prefab {
                    components: vec![0x1D2],
                    ..refreshable(bare(REBIRTH_DELAY, 4.0))
                },
                spawns,
                Prefab {
                    kind: EFFECT_KIND,
                    ..effect(PLANT_FUEL, 0x20C, f32::MIN, &[], fuel)
                },
            ]
        },
        |content| content,
    );
    let alice = rig.join(1);
    rig.place(1, 0.5, 0.5);
    let mob = rig.mob(1);
    let mut told = rig.outside(0, |instance, now| {
        let via = crate::effects::Via::Hit;
        let mut events = instance
            .sim
            .apply((mob, mob, None), REBIRTH_TIMER, via, now)
            .events;
        let applied = instance
            .sim
            .apply((alice, alice, None), PLANT_SPAWNER, via, now);
        let (sim, blocks) = instance.sim_and_blocks();
        events.extend(applied.events);
        events.extend(sim.run_spawns(&blocks, applied.spawns, now));
        events
    });
    let plants = sown(&told);
    assert!(plants.len() == 1 && born(&told).is_empty(), "{told:?}");
    let plant = plants[0].entity;
    let held = |rig: &Rig, holder| {
        let effects = rig.view().sim.effects.on(holder);
        effects.filter(|effect| effect.prefab == delay).count()
    };
    let mut counts = Vec::new();
    for ms in (40..=10_000).step_by(40) {
        told.extend(rig.tick(ms));
        counts.push((ms, held(&rig, alice), held(&rig, plant), held(&rig, mob)));
    }
    let first = counts.iter().find(|(_, owner, ..)| *owner > 0);
    assert_eq!(first, Some(&(280, 1, 0, 0)), "{counts:?}");
    assert_eq!(counts.last(), Some(&(10_000, 1, 0, 0)));
    let told_delay = |event: &&WorldEvent| matches!(event, WorldEvent::EffectAdded { prefab, .. } if *prefab == delay);
    assert!(!to(&told, 1).iter().any(told_delay), "{told:?}");
}
