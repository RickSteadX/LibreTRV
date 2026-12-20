//! Stealth and a lure, a taunt, and a pull on mobs.

use super::*;

const FLIP: &str = "abilities/test/flip";
const CLOAK: &str = "abilities/test/cloak";
const STEALTH: &str = "abilities/test/stealth";
const DECOY_SPAWNER: &str = "abilities/test/decoy_spawner";

/// A rig whose self-cast [`FLIP`] puts on a held 0x5C of 2.5 s {f3, f6} holding a `noaggro`
/// 0x1D2, then a 0x11A spawning [`decoy`], as the neon ninja's Shadow Flip; the flip is tagged
/// `nointeractiondespawn`, as the install's.
fn flip_rig() -> Rig {
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    let mut flip = item_burst(CLOAK);
    flip.path = prefab_key(FLIP);
    if let UseKind::SelfCast(cast) = &mut flip.kind {
        cast.effects.push(prefab_key(DECOY_SPAWNER));
    }
    let cloak = EffectDetail::Apply(ApplyEffects {
        effects: vec![prefab_key(STEALTH)],
        held: true,
        ends_children: true,
        ends_at_begin: true,
        ..ApplyEffects::default()
    });
    let prefabs = vec![
        effect(CLOAK, 0x5C, 2.5, &[], cloak),
        Prefab {
            tags: vec![NO_AGGRO.into()],
            ..bare(STEALTH, -1.0)
        },
        spawner(DECOY_SPAWNER, DECOY, &[]),
        decoy(),
    ];
    let tagged = ItemDef {
        tags: vec!["nointeractiondespawn".into()],
        ..ItemDef::new(FLIP)
    };
    let rig = Rig::with_content(vec![flip], prefabs, |content| {
        content.with_items(ItemCatalog::from_items(vec![tagged]))
    });
    assert!(rig.view().content().abilities.engine_ready(FLIP));
    rig
}

/// A flip turns a near chaser to the decoy, and stealth keeps mobs off until it ends.
#[test]
fn flip_retargets_to_decoy() {
    let mut rig = flip_rig();
    let alice = rig.join(1);
    rig.join(2);
    let near = rig.mob_at(testmob(), 1.5, 0.5);
    let far = rig.mob_at(testmob(), 25.5, 0.5);
    rig.place(2, 0.5, 200.5);
    let states = |events: &[Outgoing], of: EntityId| -> Vec<MobState> {
        let states = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::MobState { mob, state } if *mob == of => Some(*state),
            _ => None,
        });
        states.collect()
    };
    let chase = |target| MobState::Chase { target };
    // Awake, the near mob aggroes on Alice; the far one chases her as one she hit.
    assert_eq!(states(&rig.tick(280), near), [chase(alice)]);
    rig.outside(320, |instance, now| {
        let far = instance.sim.ents.brain.get_mut(&far).unwrap();
        far.ai.provoke(alice, now);
    });
    let begin = begin(BURST_ITEM, 1, FLIP);
    let flipped = rig.input(1, 320, begin);
    let [decoy] = sown(&flipped)[..] else {
        panic!("one decoy");
    };
    assert_eq!(decoy.health, Some(1.0));
    // Its spawner is Alice, who holds the 0x11A, named in its 0x0C f2.
    assert_eq!(decoy.parent, Some(alice));
    let decoy = decoy.entity;
    assert_eq!(states(&flipped, near), [chase(decoy)]);
    assert!(states(&flipped, far).is_empty());
    let (mut seen_near, mut seen_far) = (Vec::new(), Vec::new());
    for ms in (360..=3_400).step_by(40) {
        let events = rig.tick(ms);
        seen_near.extend(states(&events, near).into_iter().map(|state| (ms, state)));
        seen_far.extend(states(&events, far).into_iter().map(|state| (ms, state)));
    }
    // The decoy goes at 1 s; the near mob gives up then and stands home, healed there, taking no
    // one until the stealth ends 2.5 s after the flip.
    let near_states: Vec<MobState> = seen_near.iter().map(|&(_, state)| state).collect();
    let after = [MobState::GiveUp, chase(alice)];
    assert_eq!(near_states, after);
    assert!((1_320..=1_400).contains(&seen_near[0].0), "{seen_near:?}");
    assert!((2_820..=2_880).contains(&seen_near[1].0), "{seen_near:?}");
    // The far mob drops her at once and never turns to the decoy.
    assert_eq!(seen_far.first(), Some(&(360, MobState::GiveUp)));
    assert!(!seen_far.iter().any(|(_, state)| *state == chase(decoy)));
}

// a taunt

const TAUNT: &str = "abilities/test/taunt";
const SOURCES_TAUNT: &str = "abilities/test/sources_taunt";

/// A taunted mob chases its taunter through hits and lures until the taunt ends, then picks anew.
#[test]
fn taunted_mob_chases_taunter() {
    use libretrv_content::tables::{TAUNT_COMPONENT, Taunt};
    let taunt = |path, taunter| {
        let detail = EffectDetail::Taunt(Taunt { taunter });
        effect(path, TAUNT_COMPONENT, 3.0, &[], detail)
    };
    let mut sources = item_burst(SOURCES_TAUNT);
    sources.path = prefab_key("abilities/test/sources");
    let prefabs = vec![
        taunt(TAUNT, Taunt::OWNER),
        taunt(SOURCES_TAUNT, 2),
        spawner(DECOY_SPAWNER, DECOY, &[]),
        decoy(),
    ];
    let mut rig = Rig::new(vec![item_burst(DECOY_SPAWNER), sources], prefabs);
    let abilities = &rig.view().content().abilities;
    assert!(abilities.engine_ready(BURST) && !abilities.engine_ready("abilities/test/sources"));
    let alice = rig.join(1);
    let bob = rig.join(2);
    let mob = rig.mob_at(testmob(), 3.5, 0.5);
    rig.place(2, 5.5, 0.5);
    let states = |events: &[Outgoing]| -> Vec<MobState> {
        let states = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::MobState { mob: of, state } if *of == mob => Some(*state),
            _ => None,
        });
        states.collect()
    };
    let chase = |target| MobState::Chase { target };
    // A strike at `ms` by `session`'s player of 1, putting on `on_hit`.
    let strike = |rig: &mut Rig, session, ms, on_hit| {
        let hit = hit(1, on_hit);
        let melee = Some(crate::EngineMelee {
            hit: &hit,
            slot_type: Some(1),
            tags: &[],
        });
        let now = rig.at(ms);
        let damage = (Some(&hit.hit), melee);
        let struck =
            (rig.registry).strike_with(SessionId(session), Strike::Ability, damage, now, &|_| true);
        struck.unwrap().events
    };
    assert_eq!(states(&rig.tick(280)), [chase(bob)]);
    let on_mob = |event: &&WorldEvent| match event {
        WorldEvent::EffectAdded { holder, .. } => *holder == mob,
        WorldEvent::MobHit { mob: hit, .. } => *hit == mob,
        _ => false,
    };
    let told = |events: &[Outgoing]| to(events, 2).into_iter().filter(on_mob).count();
    assert_eq!(told(&strike(&mut rig, 1, 320, TAUNT)), 2);
    assert_eq!(states(&rig.tick(360)), [chase(alice)]);
    assert_eq!(told(&strike(&mut rig, 2, 400, "")), 1);
    // Her own lure would pull a mob that chases her but for the taunt.
    assert_eq!(sown(&burst(&mut rig, 1, 400)).len(), 1);
    // The mob's states told at each tick of `span`.
    let run = |rig: &mut Rig, span: std::ops::RangeInclusive<u64>| -> Vec<(u64, MobState)> {
        let ticks = span.step_by(40).map(|ms| (ms, states(&rig.tick(ms))));
        let ticks: Vec<_> = ticks.collect();
        (ticks.into_iter())
            .flat_map(|(ms, told)| told.into_iter().map(move |state| (ms, state)))
            .collect()
    };
    let mut seen = run(&mut rig, 440..=2_280);
    strike(&mut rig, 1, 2_320, TAUNT);
    // Bob beside the mob, on its far side from Alice, before the first hit's taunt would end.
    let at = rig.outside(3_000, |instance, now| {
        instance.sim.ents.brain[&mob].ai.position(now)
    });
    rig.place(2, at[0] + 0.4, at[2]);
    seen.extend(run(&mut rig, 3_000..=5_280));
    assert!(seen.is_empty(), "{seen:?}");
    let seen = run(&mut rig, 5_320..=5_600);
    let [(ended, state)] = seen[..] else {
        panic!("{seen:?}");
    };
    assert!(
        state == chase(bob) && (5_320..=5_400).contains(&ended),
        "{seen:?}"
    );
    // On Bob it moves nothing; Alice dead (two spikes past her hit window, the first saved), hers
    // turns no one.
    let taunts = |rig: &mut Rig, holder, ms| {
        rig.outside(ms, |instance, now| {
            let put = instance
                .sim
                .apply((holder, alice, None), TAUNT, Via::Hit, now);
            assert!(matches!(put.outcome(), Some(Outcome::Added(_))));
        });
    };
    let spike = |rig: &mut Rig, ms| rig.outside(ms, |i, now| i.sim.spiked(alice, 2.0, now));
    taunts(&mut rig, bob, 5_600);
    spike(&mut rig, 5_600);
    let mut seen = run(&mut rig, 5_640..=5_960);
    spike(&mut rig, 6_000);
    taunts(&mut rig, mob, 6_000);
    seen.extend(run(&mut rig, 6_040..=6_800));
    assert!(seen.is_empty(), "{seen:?}");
}

// a pull on mobs

const PULL: &str = "abilities/test/pull";
const VACUUM: &str = "abilities/test/vacuum";
const HOLD: &str = "abilities/test/hold";

/// A rig of Alice's vacuum [`BURST`] pulling foes, refused on `nomagnetattract`, and four still
/// mobs about her.
fn pull_rig() -> (Rig, EntityId, [EntityId; 4]) {
    use libretrv_content::tables::Pull;
    let pull = EffectDetail::Pull(Pull {
        inner: 0.5,
        outer: 10.0,
        speed: 25.0,
        ramp: 0.5,
        mode: 0,
        path: -1,
    });
    let vacuum = EffectDetail::Pulse(Pulse {
        applies: Applies {
            effect: prefab_key(PULL),
            by_holder: true,
            ..Applies::default()
        },
        period: 0.45,
        ..still_pulse()
    });
    let stun = EffectDetail::Stun(Stun {
        freezes_animation: true,
        field_3: false,
    });
    let prefabs = vec![
        Prefab {
            finder: Some(Box::new(finder_of(16, 10.0, &[HOSTILE, HURTABLE], NONE))),
            ..effect(VACUUM, 0x108, 1.0, &[], vacuum)
        },
        effect(PULL, PULL_COMPONENT, 1.5, &[Pull::IMMUNE], pull),
        effect(HOLD, 0x1E4, 10.0, &[], stun),
    ];
    let mut rig = Rig::new(vec![item_burst(VACUUM)], prefabs);
    assert!(rig.view().content().abilities.engine_ready(BURST));
    let alice = rig.join(1);
    rig.join(2);
    let mut still = testmob();
    (still.search, still.ai.p_start) = (0.0, 0.0);
    let tagged = Prefab {
        tags: vec![Pull::IMMUNE.into()],
        ..Prefab::default()
    };
    let immune = MobSeed {
        prefab: Some(Arc::new(tagged)),
        ..still.clone()
    };
    let east = rig.mob_at(still.clone(), 8.5, 0.5);
    let west = rig.mob_at(still.clone(), -11.5, 0.5);
    let north = rig.mob_at(immune, 0.5, 6.5);
    let south = rig.mob_at(still, 0.5, -6.5);
    rig.place(2, 40.5, 40.5);
    rig.outside(240, |instance, now| {
        let put = instance
            .sim
            .apply((south, alice, None), HOLD, Via::Hit, now);
        assert!(matches!(put.outcome(), Some(Outcome::Added(_))));
    });
    (rig, alice, [east, west, north, south])
}

/// A pull brings mobs in reach to its caster, the stunned too, and ends with its caster gone.
#[test]
fn pull_drags_mobs_to_caster() {
    use crate::mobs::{distance, distance_3d};
    let (mut rig, alice, [east, west, north, south]) = pull_rig();
    let at = |rig: &mut Rig, mob, ms| {
        rig.outside(ms, |instance, now| {
            instance.sim.ents.brain[&mob].ai.position(now)
        })
    };
    let from_alice = |at: [f32; 3]| distance_3d(at, [0.5, GROUND, 0.5]);
    rig.tick(240);
    rig.outside(280, |instance, now| {
        for (holder, caster) in [(west, alice), (alice, west)] {
            let put = instance
                .sim
                .apply((holder, caster, None), PULL, Via::Hit, now);
            assert!(matches!(put.outcome(), Some(Outcome::Added(_))));
        }
    });
    let before = [west, north].map(|mob| at(&mut rig, mob, 280));
    burst(&mut rig, 1, 280);
    let (mut told, mut nearest) = (0, f32::MAX);
    for ms in (320..=1_800).step_by(40) {
        let events = rig.tick(ms);
        told += (to(&events, 2).into_iter())
            .filter(|event| match event {
                WorldEvent::MobPushed { mob, .. } | WorldEvent::MobVelocity { mob, .. } => {
                    *mob == east
                }
                _ => false,
            })
            .count();
        let here = at(&mut rig, east, ms);
        nearest = nearest.min(from_alice(here));
        if ms == 400 {
            assert!(distance(here, [8.5, GROUND, 0.5]) < 1.5, "{here:?}");
        }
        if ms == 1_280 {
            for mob in [east, south] {
                let near = from_alice(at(&mut rig, mob, ms));
                assert!(near < 0.75, "{mob}: {near}");
            }
        }
    }
    assert!(told > 0 && nearest > 0.4, "{told} {nearest}");
    for (mob, was) in [west, north].into_iter().zip(before) {
        assert_eq!(at(&mut rig, mob, 1_800), was, "{mob}");
    }
    // Alice gone 0.3 s on: her pull on the east mob ends at the next tick, and it stops.
    let (mut rig, _, [east, ..]) = pull_rig();
    rig.tick(240);
    burst(&mut rig, 1, 280);
    for ms in (320..=560).step_by(40) {
        rig.tick(ms);
    }
    rig.registry.leave(&mut rig.store, SessionId(1)).unwrap();
    let events = rig.tick(600);
    let ended = to(&events, 2)
        .into_iter()
        .any(|event| matches!(event, WorldEvent::EffectRemoved { holder, .. } if *holder == east));
    let stopped = to(&events, 2).into_iter().any(|event| match event {
        WorldEvent::MobVelocity { mob, velocity } => *mob == east && *velocity == [0.0; 3],
        _ => false,
    });
    assert!(ended && stopped, "{events:?}");
    let still = at(&mut rig, east, 600);
    assert!(still != [8.5, GROUND, 0.5] && at(&mut rig, east, 900) == still);
    // Alice a block up: the east mob comes in under her and stays, never told back east.
    let (mut rig, _, [east, ..]) = pull_rig();
    rig.tick(240);
    let up = Position::new(0.5, GROUND + 1.0, 0.5);
    let moved = rig
        .registry
        .move_player(SessionId(1), up, Rotation::default(), [0.0; 3]);
    moved.unwrap();
    burst(&mut rig, 1, 280);
    let mut told = Vec::new();
    for ms in (320..=2_400).step_by(40) {
        for event in to(&rig.tick(ms), 2) {
            match event {
                WorldEvent::MobPushed { mob, velocity }
                | WorldEvent::MobVelocity { mob, velocity }
                | WorldEvent::MobPosition { mob, velocity, .. }
                    if *mob == east =>
                {
                    told.push((ms, velocity[0]));
                }
                _ => {}
            }
        }
    }
    let under = distance(at(&mut rig, east, 2_400), [0.5, GROUND, 0.5]);
    let settled = told.iter().all(|&(ms, _)| ms < 1_600);
    let back = told.iter().any(|&(_, x)| x > 0.0);
    let calm = settled && !back && told.len() < 40;
    assert!(under < 0.1 && calm, "{under} {told:?}");
}
