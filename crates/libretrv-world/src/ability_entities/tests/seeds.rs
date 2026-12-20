//! Healing bullets and the plants seeds grow.

use super::*;

#[test]
fn healing_bullet_heals_once() {
    let mut rig = Rig::new(
        vec![shooter(30.0, 1.0)],
        vec![mending_bullet(), bare(MARK, 0.1)],
    );
    let (alice, bob) = (rig.join(1), rig.join(2));
    let mob = rig.mob(1);
    rig.place(2, 1.8, 0.5);
    // In a PvP world each shoots the other for 100, then they are friends again.
    rig.pvp();
    let from = |x| [x, 33.2, 0.5];
    rig.fire(bob, from(1.8), [-1.0, 0.0, 0.0], 1, 0);
    rig.fire(alice, from(0.5), [1.0, 0.0, 0.0], 2, 0);
    let world = rig.world;
    rig.registry
        .set_pvp(&mut rig.store, ADMIN, world, false, None)
        .unwrap();
    let most = rig.registry.player_health(SessionId(2)).unwrap().max;
    let share = f64::from(0.06f32) * most;
    assert!(rig.registry.player_health(SessionId(1)).unwrap().now < most);
    // Alice's next shot leaves inside her own body and meets Bob's at its birth: the mark, then
    // 6 % of his most, never her own; it flies on to the mob, which it hits at the next tick.
    let shot = rig.fire(alice, from(0.5), [1.0, 0.0, 0.0], 3, 100);
    let told = to(&shot, 1);
    let mark = told
        .iter()
        .position(|event| matches!(event, WorldEvent::EffectAdded { holder, map: EffectMap::F0, caster, .. } if *holder == bob && *caster == alice))
        .unwrap();
    assert!(matches!(told[mark + 1], WorldEvent::Healed { target, .. } if *target == bob));
    assert_eq!(heals(&shot), [(bob, alice, share)]);
    assert!(mobs_hit(&shot).is_empty());
    assert_eq!(mobs_hit(&rig.tick(140)), [mob]);
    // The next heals Bob up to his most, and the one after that heals nothing.
    let second = rig.fire(alice, from(0.5), [1.0, 0.0, 0.0], 4, 300);
    assert_eq!(heals(&second), [(bob, alice, 100.0 - share)]);
    let health = rig.registry.player_health(SessionId(2)).unwrap();
    assert_eq!(health.now, health.max);
    assert!(heals(&rig.fire(alice, from(0.5), [1.0, 0.0, 0.0], 5, 500)).is_empty());
}

/// A rig whose thrower's seed grows [`SEEDLING_PLANT`], a self-healing turret, beside [`shooter`]'s
/// [`mending_bullet`].
fn plant_rig() -> Rig {
    garden(|_| Vec::new(), |content| content)
}

#[test]
fn fourth_seed_replaces_oldest() {
    let mut rig = plant_rig();
    let (alice, bob) = (rig.join(1), rig.join(2));
    let down = [0.0, -1.0, 0.0];
    let mut ticks: Vec<(u64, Vec<Outgoing>)> = vec![(0, sow(&mut rig, 2, 4.5, down, 0))];
    // Alice's hits the side of a wall 0.74 above the ground.
    rig.wall(&[[0, 32, 2], [0, 33, 2], [0, 34, 2]]);
    ticks[0].1.extend(sow(&mut rig, 1, 0.5, [0.0, 0.0, 1.0], 0));
    for ms in (40..=2_000).step_by(40) {
        ticks.push((ms, rig.tick(ms)));
    }
    let (born, plant) = ticks
        .iter()
        .find_map(|(ms, events)| {
            let view = sown(events).into_iter().find(|view| view.owner == alice)?;
            Some((*ms, view.clone()))
        })
        .unwrap();
    // Below where its seed rests, 0.001 above the ground block's top; its slot 0 its brain's
    // ability.
    let [x, y, z] = plant.position;
    assert!(
        near(x, 0.5) && y == GROUND + 0.001 && near(z, 1.999),
        "{y} {z}"
    );
    assert_eq!(plant.items[0].1, "abilities/test/plant_shoot");
    // A client seed's plant names no spawner in its 0x0C f2.
    assert_eq!(plant.parent, None);
    let id = plant.entity;
    // Activated at the next tick.
    let activated: Vec<u64> = ticks
        .iter()
        .filter(|(_, events)| {
            to(events, 1).iter().any(
                |event| matches!(event, WorldEvent::MinionActivated { minion } if *minion == id),
            )
        })
        .map(|(ms, _)| ms - born)
        .collect();
    assert_eq!(activated, [40]);
    // Its own timer heals it every 0.36 s from 1 of 100 to full at the fifth, each heal's entry in
    // 0x102 f1. Each heal grows it: 0.15 * (1 + 2 * its health share).
    let mut heals = Vec::new();
    let mut scales = Vec::new();
    for (ms, events) in &ticks {
        for event in to(events, 1) {
            match event {
                WorldEvent::Healed {
                    target,
                    healer,
                    amount,
                    ..
                } if *target == id => heals.push((ms - born, *healer, amount.round())),
                WorldEvent::EffectAdded {
                    holder,
                    map,
                    prefab,
                    ..
                } if *holder == id && *prefab == prefab_key(PLANT_HEAL) => {
                    assert_eq!(*map, EffectMap::F1);
                }
                WorldEvent::Scaled {
                    entity,
                    scale,
                    capsule,
                    bounds,
                } if *entity == id => scales.push((*scale, *capsule, *bounds)),
                _ => {}
            }
        }
    }
    let heal = |after, amount| (after, alice, amount);
    assert_eq!(
        heals,
        [
            heal(360, 20.0),
            heal(720, 20.0),
            heal(1_080, 20.0),
            heal(1_440, 20.0),
            heal(1_800, 19.0)
        ]
    );
    let grown: Vec<f32> = scales.iter().map(|(scale, _, _)| *scale).collect();
    let expected = [0.213, 0.273, 0.333, 0.393, 0.45];
    assert!(
        grown.len() == 5 && grown.iter().zip(expected).all(|(a, b)| near(*a, b)),
        "{grown:?}"
    );
    assert_eq!(scales[4].1, Some([3.0, 6.0]));
    assert_eq!(scales[4].2, Some([1.5; 3]));
    // Three more of Alice's beside it: the third of them takes her first away; Bob's stays.
    let mut later = Vec::new();
    for (k, x) in [2.5f32, 6.5, 8.5].into_iter().enumerate() {
        let ms = 2_000 + 200 * k as u64;
        later.extend(sow(&mut rig, 1, x, down, ms));
        later.extend(rig.tick(ms + 40));
        later.extend(rig.tick(ms + 80));
    }
    let all: Vec<Outgoing> = ticks
        .into_iter()
        .flat_map(|(_, events)| events)
        .chain(later.iter().cloned())
        .collect();
    let owners: Vec<EntityId> = sown(&all).iter().map(|view| view.owner).collect();
    assert_eq!(owners, [bob, alice, alice, alice, alice]);
    let plants: Vec<EntityId> = sown(&all).iter().map(|view| view.entity).collect();
    let removed: Vec<EntityId> = gone(&later)
        .into_iter()
        .map(|(entity, _)| entity)
        .filter(|entity| plants.contains(entity))
        .collect();
    assert_eq!(removed, [id]);
}

#[test]
fn healing_bullet_heals_only_own_plant() {
    use libretrv_content::tables::{Intercept, InterceptEntry};

    // The plant's intercept (0x1B4, mode 1) turns the bullet's mark into a heal of 22 % of its
    // most, which lands before the bullet's own 6 %.
    const CATCH: &str = "abilities/test/plant_catch";
    const BOOST: &str = "abilities/test/plant_boost";
    let mut rig = garden(
        |plant| {
            if let Some(at_spawn) = &mut plant.at_spawn {
                at_spawn.effects.push(prefab_key(CATCH));
            }
            let catch = EffectDetail::Intercept(Intercept {
                mode: 1,
                removes: false,
                own_caster: false,
                entries: vec![InterceptEntry {
                    into: prefab_key(BOOST),
                    intercepts: vec![prefab_key(MARK)],
                }],
                cast: true,
                sourced: false,
            });
            let boost = EffectDetail::Heal {
                heal: HealingParameters {
                    health_share: 0.22,
                    ..HealingParameters::default()
                },
                resets_save: false,
            };
            vec![
                effect(CATCH, 0x1B4, -1.0, &[], catch),
                effect(BOOST, 0x1D6, 0.1, &[], boost),
            ]
        },
        |content| content,
    );
    let (alice, bob) = (rig.join(1), rig.join(2));
    let mut events = sow(&mut rig, 1, 4.5, [0.0, -1.0, 0.0], 0);
    let mut ms = 0;
    while sown(&events).is_empty() {
        ms += 40;
        events = rig.tick(ms);
    }
    let plant = sown(&events)[0].entity;
    rig.place(1, 0.5, 0.5);
    rig.place(2, 8.5, 0.5);
    // Each shoots through Alice's plant, born at 1 of 100, which stands between them, before its
    // timer's first heal: with PvP off, then on.
    let mut healed = Vec::new();
    for round in 0..2u64 {
        let start = ms + 160 * round;
        if round == 1 {
            rig.pvp();
        }
        let mut events = rig.fire(alice, [0.5, 32.5, 0.5], [1.0, 0.0, 0.0], 1 + round, start);
        events.extend(rig.fire(bob, [8.5, 32.5, 0.5], [-1.0, 0.0, 0.0], 1 + round, start));
        for at in (start + 40..start + 160).step_by(40) {
            events.extend(rig.tick(at));
        }
        let mut on_plant = heals(&events);
        on_plant.retain(|(target, ..)| *target == plant);
        healed.push(on_plant);
    }
    // 22 then 6 of its 100 each time from Alice's, nothing from Bob's.
    let (boost, share) = (f64::from(0.22f32) * 100.0, f64::from(0.06f32) * 100.0);
    let alices = [(plant, alice, boost), (plant, alice, share)];
    assert_eq!(healed, [alices, alices]);
}

#[test]
fn seed_throw_plants_on_landing() {
    const ITEM: u64 = 9_000;
    let mut rig = plant_rig();
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[MAX_ENERGY] = 120.0;
        seed.base_stats[ENERGY_REGEN] = 0.0;
        seed
    });
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let begin = |counter| begin(ITEM, counter, SEEDLING);
    let throw = |counter| AbilityInput::Throw {
        item: ITEM,
        counter,
        direction: [0.0, -1.0, 0.0],
        container: 0,
    };
    let stats = |events: &[Outgoing], session| -> Vec<StatChange> {
        to(events, session)
            .into_iter()
            .filter_map(|event| match event {
                WorldEvent::StatsChanged { player, change } if *player == alice => {
                    Some(change.clone())
                }
                _ => None,
            })
            .collect()
    };
    let energy = |events: &[Outgoing], session| -> Vec<i32> {
        to(events, session)
            .into_iter()
            .filter_map(|event| match event {
                WorldEvent::EnergySet { energy, .. } => Some(*energy),
                _ => None,
            })
            .collect()
    };
    // Her begin slows her, MovementSpeed * f10 from the item, and both players are told.
    let events = rig.input(1, 0, begin(1));
    let slowed = stats(&events, 1);
    let [StatChange { added, .. }] = &slowed[..] else {
        panic!("{events:?}");
    };
    let [(key, slow)] = &added[..] else {
        panic!("{added:?}");
    };
    let shape = (slow.stat, slow.op, slow.amount, slow.flags);
    assert_eq!((shape, slow.label.as_str()), ((8, 4, 0.5, 0x33), "thrown"));
    let sheet = &rig.registry.player(SessionId(1)).unwrap().stats;
    assert_eq!(sheet.source_of(*key), Some(Source::Cast(ITEM)));
    assert_eq!(stats(&events, 2), slowed);
    // Her throw spends 60 of her 120 and takes the slow off as the seed flies, in one input's
    // events: one frame on the wire.
    let mut events = rig.input(1, 80, throw(1));
    assert_eq!((energy(&events, 1), energy(&events, 2)), (vec![60], vec![]));
    for session in [1, 2] {
        let changes = stats(&events, session);
        assert!(
            matches!(&changes[..], [change] if change.removed == [*key] && change.added.is_empty()),
            "{changes:?}"
        );
    }
    let seed = to(&events, 1)
        .into_iter()
        .find_map(|event| match event {
            WorldEvent::BulletFired { bullet, .. } => Some(*bullet),
            _ => None,
        })
        .unwrap();
    for ms in (120..=600).step_by(40) {
        events.extend(rig.tick(ms));
    }
    // Its plant stands where it lands.
    let landed = gone(&events)
        .into_iter()
        .find_map(|(entity, at)| (entity == seed).then_some(at))
        .unwrap();
    let plants = sown(&events);
    let [plant] = &plants[..] else {
        panic!("{plants:?}");
    };
    let [x, y, z] = plant.position;
    assert!(
        near(x, landed[0]) && y == GROUND + 0.001 && near(z, landed[2]),
        "{:?} {landed:?}",
        plant.position
    );
    // A begin with 60 left spends all of it; one at none is refused at its deadline, unslowed.
    rig.input(1, 640, begin(2));
    let events = rig.input(1, 700, throw(2));
    assert_eq!(energy(&events, 1), [0]);
    let mut events = rig.input(1, 720, begin(3));
    assert!(stats(&events, 1).is_empty());
    for ms in (760..=960).step_by(40) {
        events.extend(rig.tick(ms));
    }
    let cancelled = WorldEvent::InteractionCancelled {
        player: alice,
        counter: 3,
        to: crate::abilities::CancelTo::Owner,
    };
    assert!(to(&events, 1).contains(&&cancelled), "{events:?}");
}
