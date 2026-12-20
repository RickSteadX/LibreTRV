//! Rings, beams and a trap's flame.

use super::*;

/// A `Ring` of three stands its spawns 120 degrees apart about their holder, each thrown on its way out
/// and told its velocity; each falls to the ground and goes from there.
#[test]
fn ring_spaces_spawns_round_holder() {
    let ring = Ring {
        radius: 1.0,
        velocity: [0.0, 4.0, 3.0],
        offset: [0.0, 0.5, 0.0],
    };
    let (mut rig, alice) = wearing_ring((ring, 3), (Prefab::default(), 1.2), (&[], Vec::new()));
    let told = ring_key(&mut rig, alice, 10);
    let views = born(&told);
    assert_eq!(views.len(), 3, "{told:?}");
    let centre = 0.5;
    let mut ways = Vec::new();
    for view in &views {
        let [dx, dy, dz] = view.position;
        let (dx, dz) = (dx - centre, dz - centre);
        assert!(
            near(dx.hypot(dz), 1.0) && near(dy, GROUND + 0.5),
            "{view:?}"
        );
        let [vx, vy, vz] = view.velocity.unwrap();
        assert!(near(vy, 4.0) && near(vx, 3.0 * dx) && near(vz, 3.0 * dz));
        assert_eq!(
            (view.caster, view.parent, view.flies),
            (alice, Some(alice), false)
        );
        ways.push(dx.atan2(dz).to_degrees().rem_euclid(360.0));
    }
    ways.sort_by(f32::total_cmp);
    assert!((ways[1] - ways[0] - 120.0).abs() < 0.01, "{ways:?}");
    assert!((ways[2] - ways[1] - 120.0).abs() < 0.01, "{ways:?}");
    // They land 0.91 s on, 3 * 0.91 further out, and go from there at the end of their life.
    let left = (1..40)
        .map(|tick| gone(&rig.tick(10 + tick * 40)))
        .find(|left| !left.is_empty());
    let left = left.unwrap();
    assert_eq!(left.len(), 3);
    for (_, [px, py, pz]) in left {
        assert!(near(py, GROUND) && ((px - centre).hypot(pz - centre) - 3.73).abs() < 0.1);
    }
}

/// A 0x244 beam pulses at its first tick and each period, and a cap of three takes the oldest.
#[test]
fn beam_cap_drops_oldest() {
    let pulsing = hit(5, "");
    let beam = Prefab {
        beam: Some(Box::new(Beam {
            period: 0.1,
            grow: 0.1,
            stays: true,
            shape: Some(MeleeShape::Upright {
                radius: 4.0,
                length: 6.0,
            }),
            hit: DamageParameters {
                hit: DamageInfo {
                    text: 0,
                    ..pulsing.hit
                },
                ..pulsing
            },
        })),
        area_cap: Some(AreaCap {
            count: 3,
            radius: 30.0,
            same_owner: true,
            tag: String::new(),
            raised: Vec::new(),
        }),
        ..Prefab::default()
    };
    let (mut rig, alice) = wearing_ring((still_ring(0.0), 1), (beam, 0.2), (&[], Vec::new()));
    rig.join(2);
    let close = rig.mob_at(testmob(), 2.5, 0.5);
    let grown = rig.mob_at(testmob(), 4.5, 0.5);
    rig.mob_at(testmob(), 10.5, 0.5);
    let told = ring_key(&mut rig, alice, 10);
    let spawned = born(&told)[0].entity;
    // Its first tick, 0.04 s old and four tenths grown: the close mob alone.
    let first = rig.tick(50);
    assert_eq!(mobs_hit(&first), [close], "{first:?}");
    assert!(
        to(&first, 1)
            .iter()
            .any(|event| matches!(event, WorldEvent::MobHit { text: 0, .. }))
    );
    // Not 0.1 s from there yet; then whole, on both, and on again.
    assert!(mobs_hit(&rig.tick(90)).is_empty());
    assert!(mobs_hit(&rig.tick(130)).is_empty());
    assert_eq!(mobs_hit(&rig.tick(170)), [close, grown]);
    assert!(mobs_hit(&rig.tick(210)).is_empty());
    assert_eq!(gone(&rig.tick(250))[0].0, spawned);
    let oldest = born(&ring_key(&mut rig, alice, 260))[0].entity;
    assert!(gone(&ring_key(&mut rig, alice, 261)).is_empty());
    assert!(gone(&ring_key(&mut rig, alice, 262)).is_empty());
    let fourth: Vec<EntityId> = gone(&ring_key(&mut rig, alice, 263))
        .iter()
        .map(|gone| gone.0)
        .collect();
    assert_eq!(fourth, [oldest]);
}

/// A trap's flame burns the player in it at each pulse and spares the mob in it.
#[test]
fn trap_flame_burns_player_spares_mob() {
    const FLAME: &str = "abilities/environment/trap_flamethrower";
    const FLAME_BURN: &str = "abilities/environment/trap_flamethrower_damage";
    let flame = Prefab {
        path: prefab_key(FLAME),
        components: vec![0x2E, 0x158, 0x142],
        lifetime: Some(1.5),
        area_effect: Some(libretrv_content::tables::AreaEffect {
            effect: prefab_key(FLAME_BURN),
            by_holder: false,
            period: 0.25,
            delay: 0.5,
            shape: Some(MeleeShape::Lengthwise {
                radius: 0.5,
                length: 5.5,
            }),
        }),
        ..Prefab::default()
    };
    // 5 % of most health at once and every 0.5 s for 1.5 s.
    let share = DamageParameters {
        hit: DamageInfo {
            health_share: 0.05,
            ..DamageInfo::DEFAULT
        },
        ..hit(0, "")
    };
    let damage = DamageOverTime {
        start: share.clone(),
        tick: share,
        interval: 0.5,
        ..over_time()
    };
    let detail = EffectDetail::Damage(Box::new(damage));
    let burn = effect(FLAME_BURN, 0x138, 1.5, &[], detail);
    let mut rig = Rig::new(vec![], vec![flame, burn]);
    let alice = rig.join(1);
    rig.join(2);
    // On one line at z 0.5: the flame at x 0.5 facing +x, a mob that swings for nothing at 2.5,
    // Alice at 4.5; Bob far behind it.
    let harmless = MobSeed {
        swing: DamageInfo::DEFAULT,
        ..testmob()
    };
    let mob = rig.mob_at(harmless, 2.5, 0.5);
    rig.place(2, -20.5, 0.5);
    rig.place(1, 4.5, 0.5);
    let spawn = EntitySpawn {
        yaw: Some(std::f32::consts::FRAC_PI_2),
        mask: Some(0xB),
        trap: true,
        ..EntitySpawn::new(FLAME, [0.5, GROUND + 0.5, 0.5], NO_CASTER)
    };
    let mut told = rig.spawn(spawn, 0);
    for ms in (1..=80).map(|k| 40 * k) {
        told.extend(rig.tick(ms));
    }
    let max = rig.registry.player_health(SessionId(1)).unwrap().max;
    let burns: Vec<EntityId> = to(&told, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::EffectAdded { holder, prefab, .. } if *prefab == prefab_key(FLAME_BURN) => {
                Some(*holder)
            }
            _ => None,
        })
        .collect();
    let hurts: Vec<f64> = to(&told, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::PlayerHurt {
                victim,
                attacker: EntityId(0),
                kind: HitKind::Trap,
                form:
                    HitForm::Effect {
                        names_holder: true,
                        flags: 1,
                    },
                amount,
                ..
            } if *victim == alice => Some((amount / max * 100.0).round()),
            _ => None,
        })
        .collect();
    // One burn at each of its four pulses (0.52, 0.8, 1.08 and 1.36 s), each its start hit and
    // two ticks. Of those 12 hits the 5 out of her hit window land, at 0.52, 1.04, 1.36, 1.8 and
    // 2.36 s.
    assert_eq!(burns, [alice; 4]);
    assert_eq!(hurts, [5.0; 5]);
    assert!(mobs_hit(&told).is_empty(), "{told:?}");
    let at = rig.view().sim.at(mob, rig.at(3_200)).unwrap();
    let in_flame = (1.0..=6.0).contains(&at[0]) && (at[2] - 0.5).abs() < 0.5;
    assert!(in_flame, "{at:?}");
}
