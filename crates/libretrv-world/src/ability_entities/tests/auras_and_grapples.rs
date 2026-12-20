//! A weapon hide and a scatter, an aura's buff and a grapple.

use super::*;

const METEOR_SPAWNER: &str = "abilities/test/meteor_spawner";
const METEOR_SCATTER: &str = "abilities/test/meteor_scatter";

/// A thrown bomb hides its owner's weapon till it goes, and a player's scatter spawns about her.
#[test]
fn bomb_hides_weapon_and_scatters() {
    use libretrv_content::tables::{HOLDER_HIDE_COMPONENT, HolderHide, RANDOM_IN_RADIUS, Scatter};
    let mut bomb = icicle();
    bomb.path = prefab_key(BOMB);
    bomb.components.push(HOLDER_HIDE_COMPONENT);
    bomb.holder_hide = Some(HolderHide {
        hide: SlotHide {
            slot: 0,
            reason: 1,
            hides: true,
        },
        owners: true,
    });
    let spawner = EffectDetail::Apply(ApplyEffects {
        effects: vec![prefab_key(METEOR_SCATTER)],
        ..ApplyEffects::default()
    });
    let scatter = EffectDetail::Spawn(SpawnPrefabs {
        place: RANDOM_IN_RADIUS.into(),
        scatter: Some(Box::new(Scatter {
            radius: [1.0, 6.0],
            drops: false,
        })),
        prefabs: vec![prefab_key(IMPACT); 8],
        flags: [true, true, true, false, false, false],
        ..SpawnPrefabs::default()
    });
    let prefabs = vec![
        bomb,
        impact(1.0, None),
        effect(METEOR_SPAWNER, 0x5C, f32::MIN, &[], spawner),
        effect(METEOR_SCATTER, 0x11A, f32::MIN, &[], scatter),
    ];
    let uses = vec![thrower_of(10.0, -20.0), item_burst(METEOR_SPAWNER)];
    let mut rig = Rig::new(uses, prefabs);
    let alice = rig.join(1);
    rig.join(2);
    rig.place(1, 40.5, 40.5);
    let hidden = |events: &[Outgoing]| -> Vec<(i64, i64)> {
        let told = to(events, 2).into_iter();
        told.filter_map(|event| match *event {
            WorldEvent::SlotHidden { player, slot, mask } if player == alice => Some((slot, mask)),
            _ => None,
        })
        .collect()
    };
    let thrown = throw_whole(&mut rig, 0, 1);
    assert_eq!(hidden(&thrown), [(0, 1)], "{thrown:?}");
    let bullet = to(&thrown, 1).into_iter().find_map(|event| match event {
        WorldEvent::BulletFired { bullet, .. } => Some(*bullet),
        _ => None,
    });
    let bullet = bullet.expect("thrown");
    let went = (40..=2_000).step_by(40).any(|ms| {
        let ticked = rig.tick(ms);
        let gone = gone(&ticked).iter().any(|(id, _)| *id == bullet);
        assert_eq!(hidden(&ticked), if gone { vec![(0, 0)] } else { vec![] });
        gone
    });
    assert!(went, "the bomb went");
    // Eight impacts, each within its cell of the ring from 1 to 6 about her.
    let cast = burst(&mut rig, 1, 2_100);
    let meteors: Vec<[f32; 3]> = (born(&cast).into_iter())
        .filter(|view| view.prefab == prefab_key(IMPACT))
        .map(|view| view.position)
        .collect();
    assert_eq!(meteors.len(), 8, "{cast:?}");
    let cell = std::f32::consts::FRAC_1_SQRT_2;
    for at in &meteors {
        let off = (at[0] - 40.5).hypot(at[2] - 40.5);
        assert!((1.0 - cell..=6.0 + cell).contains(&off), "{at:?}");
    }
    assert!(meteors.iter().any(|at| *at != meteors[0]), "{meteors:?}");
}

// an aura's buff

/// An aura holds its buff on a friend while its pulse finds him.
#[test]
fn aura_buffs_friend_in_pulse() {
    use libretrv_content::tables::Aura;
    let path = |name: &str| prefab_key(&format!("abilities/test/ll6_{name}"));
    let pulse = |name: &str| Prefab {
        finder: Some(Box::new(finder_of(10, 6.0, &[FRIENDLY], NONE))),
        ..effect(
            &path(name),
            0x108,
            2.0,
            &[],
            EffectDetail::Pulse(Pulse {
                applies: Applies {
                    effect: path("aura"),
                    by_holder: true,
                    ..Applies::default()
                },
                period: 0.0667,
                ..still_pulse()
            }),
        )
    };
    let aura = EffectDetail::Aura(Aura {
        list: ApplyEffects {
            effects: vec![path("buff")],
            held: true,
            ends_children: true,
            ..ApplyEffects::default()
        },
        one_per_caster: false,
        keeps_with_source: false,
    });
    let buff = EffectDetail::Stats(StatEffect {
        modifiers: vec![modifier(8, 1, 10.0, "ll6")],
        holder_is_source: false,
    });
    let at_spawn = AtSpawn {
        inline: Vec::new(),
        effects: vec![path("pulse"), path("twin")],
    };
    let prefabs = vec![
        impact(3.0, Some(at_spawn)),
        pulse("pulse"),
        pulse("twin"),
        effect(&path("aura"), 0x240, f32::MIN, &[], aura),
        effect(&path("buff"), 0x110, f32::MIN, &[], buff),
    ];
    let mut rig = Rig::new(Vec::new(), prefabs);
    let (alice, bob) = (rig.join(1), rig.join(2));
    rig.place(1, 40.5, 40.5);
    rig.place(2, 2.5, 0.5);
    // How many buffs Bob holds by the mods he is told of; the aura is never told.
    let mut held = BTreeSet::new();
    let mut count = |events: &[Outgoing]| {
        for event in to(events, 2) {
            match event {
                WorldEvent::EffectStatsChanged {
                    player,
                    effect,
                    change,
                    ..
                } if *player == bob => {
                    if !change.added.is_empty() {
                        held.insert(*effect);
                    } else if !change.removed.is_empty() {
                        held.remove(effect);
                    }
                }
                WorldEvent::EffectAdded { prefab, .. } => assert_ne!(*prefab, path("aura")),
                _ => {}
            }
        }
        held.len()
    };
    let spawned = rig.spawn(EntitySpawn::new(IMPACT, [0.5, GROUND, 0.5], alice), 0);
    let mut counts = vec![(0, count(&spawned))];
    for ms in (40..=2_400).step_by(40) {
        match ms {
            640 => rig.place(2, 20.5, 0.5),
            1_040 => rig.place(2, 2.5, 0.5),
            _ => {}
        }
        let ticked = rig.tick(ms);
        counts.push((ms, count(&ticked)));
    }
    // A fire every 80 ms on the rig's 40 ms ticks: each change within 80 ms of its cause.
    let at = |range: std::ops::RangeInclusive<u64>| -> BTreeSet<usize> {
        let within = counts.iter().filter(|(ms, _)| range.contains(ms));
        within.map(|(_, count)| *count).collect()
    };
    assert_eq!(at(0..=600), [1].into(), "{counts:?}");
    assert_eq!(at(720..=1_000), [0].into(), "{counts:?}");
    assert_eq!(at(1_120..=2_000), [1].into(), "{counts:?}");
    assert_eq!(at(2_080..=2_400), [0].into(), "{counts:?}");
}

// a grapple

const GRAPPLE: &str = "abilities/test/grapple";
const GRAPPLE_ITEM: u64 = 9_050;
const HOOK: &str = "abilities/test/hook";
const ATTACH: &str = "abilities/test/attach";

/// A held grapple pulls its player and lands with its blast, and a jump cuts it short.
#[test]
fn held_grapple_pulls_player_and_lands() {
    use libretrv_content::tables::{GRAPPLE_USE, Grapple, GrappleAttach, SPAWNER_COMPONENT};
    let grapple = AbilityUse {
        path: prefab_key(GRAPPLE),
        components: vec![GRAPPLE_USE, SPAWNER_COMPONENT],
        slot_type: Some(19),
        kind: UseKind::Grapple(Grapple {
            speed: 80.0,
            life: 0.6,
            cost: -8,
            cooldown: 6.0,
            unheld: 1.0,
            pull_speed: 35.0,
            hook: prefab_key(HOOK),
            pays_always: true,
            miss_cut: Some(0.0),
            unread: false,
        }),
        spawner: Some(Spawner {
            prefab: prefab_key(LANDING),
            ..Spawner::default()
        }),
        ..AbilityUse::default()
    };
    let mut hook = projectile(HOOK, 0x40F, None, hit(0, ""), 0.0);
    hook.spawner = Some(Box::new(Spawner {
        prefab: prefab_key(ATTACH),
        ..Spawner::default()
    }));
    let holds = EffectDetail::GrappleAttach(GrappleAttach {
        slot_types: vec![19],
        takes_off: false,
    });
    let mut held = effect(ATTACH, 0x27E, -1.0, &[], holds);
    held.path = format!("{}#0", prefab_key(ATTACH));
    let inline = vec![InlineEffect {
        class: "grappleattachedeffect".into(),
        effects: Vec::new(),
        prefab: Some(Box::new(held)),
    }];
    let mut attach = impact(
        8.0,
        Some(AtSpawn {
            inline,
            effects: Vec::new(),
        }),
    );
    attach.path = prefab_key(ATTACH);
    let prefabs = vec![hook, attach, blast(LANDING, 3.5, 10)];
    let mut rig = Rig::new(vec![grapple], prefabs);
    assert!(rig.view().content().abilities.engine_ready(GRAPPLE));
    rig.join_seeded(1, |mut seed| {
        seed.base_stats[MAX_ENERGY] = 100.0;
        seed.base_stats[ENERGY_REGEN] = 0.0;
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed
    });
    rig.place(1, 0.5, 0.5);
    rig.wall(&[[20, 32, 0], [20, 33, 0], [20, 34, 0]]);
    rig.outside(0, |instance, now| {
        let player = instance.sim.players.get_mut(&SessionId(1)).unwrap();
        let stats = player.energy_stats();
        let _ = player.energy(now).set(0, stats);
    });
    let begin = |counter| begin(GRAPPLE_ITEM, counter, GRAPPLE);
    let shot = |counter| AbilityInput::Shot {
        counter,
        origin: [0.5, GROUND + 1.0, 0.5],
        direction: [1.0, 0.0, 0.0],
    };
    let end = |counter| end(counter, GRAPPLE);
    let feet = |rig: &Rig| {
        rig.registry
            .player(SessionId(1))
            .unwrap()
            .position
            .to_array()
    };
    // Each tick from `from` to `to` (ms): its events to Alice and where she stood after it.
    let run = |rig: &mut Rig, from: u64, to: u64| -> Vec<(u64, Vec<Outgoing>, [f32; 3])> {
        let ticks = (from..=to).step_by(40);
        ticks.map(|ms| (ms, rig.tick(ms), feet(rig))).collect()
    };
    let born = |ticks: &[(u64, Vec<Outgoing>, [f32; 3])], prefab: &str| {
        let views = ticks.iter().flat_map(|(ms, events, _)| {
            born(events)
                .into_iter()
                .map(move |view| (*ms, view.clone()))
        });
        (views.filter(|(_, view)| view.prefab == prefab_key(prefab))).collect::<Vec<_>>()
    };
    let told = |events: &[Outgoing], what: &dyn Fn(&WorldEvent) -> bool| {
        to(events, 1).into_iter().any(what)
    };
    let gone = |ticks: &[(u64, Vec<Outgoing>, [f32; 3])], id: EntityId| {
        let went = |e: &WorldEvent| matches!(e, WorldEvent::AbilityEntityGone { entity, .. } if *entity == id);
        (ticks.iter().find(|(_, events, _)| told(events, &went))).map(|(ms, ..)| *ms)
    };
    let energy = |events: &[Outgoing]| -> Vec<i32> {
        (to(events, 1).into_iter())
            .filter_map(|event| match event {
                WorldEvent::EnergySet { energy, .. } => Some(*energy),
                _ => None,
            })
            .collect()
    };
    let distance = |a: [f32; 3], b: [f32; 3]| -> f32 {
        (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt()
    };
    rig.tick(0);
    rig.input(1, 20, begin(1));
    rig.input(1, 100, shot(1));
    rig.input(1, 100, end(1));
    // A jump while the hook flies cuts nothing (`FUN_1406e3ad0`).
    rig.input(1, 110, AbilityInput::Jumped);
    let ticks = run(&mut rig, 120, 1_400);
    let [(held, ref attach)] = born(&ticks, ATTACH)[..] else {
        panic!("not one attach");
    };
    // Held where the hook rests, 0.001 short of the wall's face (`FUN_140784670`).
    assert!(
        (attach.position[0] - (20.0 - REST_OFFSET)).abs() < 1e-5,
        "{attach:?}"
    );
    let [(landed, ref landing)] = born(&ticks, LANDING)[..] else {
        panic!("not one landing");
    };
    let due = held as f32 + distance([0.5, GROUND, 0.5], attach.position) / 35.0 * 1000.0;
    assert!((landed as f32 - due).abs() <= 40.0, "{landed} {due}");
    let short = distance(landing.position, attach.position);
    assert!(short > 0.0 && short < 1.4, "{short}");
    let (_, events, at) = ticks.iter().find(|(ms, ..)| *ms == landed).unwrap();
    assert_eq!((energy(events), *at), (vec![8], landing.position));
    let moved = |e: &WorldEvent| matches!(e, WorldEvent::PlayerMoved { .. });
    assert!(!ticks.iter().any(|(_, events, _)| told(events, &moved)));
    assert_eq!(gone(&ticks, attach.entity), Some(landed + 40));
    assert_eq!(gone(&ticks, landing.entity), Some(landed + 80));
    // The second from the start, cut short by a jump 0.2 s after its hold: 16, no blast, no
    // more pull, and its cooldown done at the next tick.
    rig.place(1, 0.5, 0.5);
    rig.input(1, 6_500, begin(2));
    rig.input(1, 6_520, shot(2));
    rig.input(1, 6_520, end(2));
    let ticks = run(&mut rig, 6_520, 6_880);
    let [(held, _)] = born(&ticks, ATTACH)[..] else {
        panic!("not one attach");
    };
    let jumped = rig.input(1, held + 200, AbilityInput::Jumped);
    assert_eq!(energy(&jumped), [16]);
    let stood = feet(&rig);
    let ticks = run(&mut rig, held + 240, held + 1_000);
    assert!(born(&ticks, LANDING).is_empty() && ticks.iter().all(|(.., at)| *at == stood));
    let done = |e: &WorldEvent| {
        matches!(e, WorldEvent::CooldownCompleted { completion, .. }
            if completion.path == prefab_key(GRAPPLE))
    };
    let completed = ticks.iter().filter(|(_, events, _)| told(events, &done));
    assert_eq!(
        completed.map(|(ms, ..)| *ms).collect::<Vec<_>>(),
        [held + 240]
    );
}
