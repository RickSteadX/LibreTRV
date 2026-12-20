//! The turret.

use super::*;

/// [`plant_rig`]'s plant made a turret tagged [`PLANT_TAG`], which shoots volleys once full.
fn turret_rig() -> Rig {
    turret_garden(Vec::new(), Vec::new())
}

/// A player's turret's bullet wears no block; its owner's, or a mob's turret's, wears the wall.
#[test]
fn player_turret_bullet_wears_no_block() {
    const MATE_BULLET: &str = "abilities/test/mate_bullet";
    let mut mate = projectile(MATE_BULLET, 0x40F, None, hit(100, ""), 0.0);
    if let Some(projectile) = &mut mate.projectile {
        (projectile.hit.hit.power, projectile.hit.hit.block_damage) = (Some(500), 50);
    }
    let mut rig = turret_garden(vec![mate], Vec::new());
    let alice = rig.join(1);
    let mob = rig.mob(1);
    let plant = |rig: &mut Rig, caster, z| {
        let spawn = EntitySpawn::new(SEEDLING_PLANT, [-6.5, GROUND, z], caster);
        sown(&rig.spawn(spawn, 0))[0].entity
    };
    let (own, mobs) = (plant(&mut rig, alice, -10.5), plant(&mut rig, mob, -14.5));
    // Each bullet flies along +x at its own row of the wall at x 4.
    let rows = [
        (own, None, 10),
        (alice, None, 13),
        (mobs, None, 16),
        (alice, Some(own), 19),
    ];
    rig.wall(&rows.map(|(_, _, z)| [4, 33, z]));
    rig.wall(&[[4, 33, 22]]);
    let mut events = Vec::new();
    let bullet = |caster, parent, z: i32| EntitySpawn {
        parent,
        velocity: [25.0, 0.0, 0.0],
        life: Some(1.0),
        ..EntitySpawn::new(MATE_BULLET, [1.5, 33.5, z as f32 + 0.5], caster)
    };
    for (caster, parent, z) in rows {
        events.extend(rig.spawn(bullet(caster, parent, z), 0));
    }
    // A mob's own bullet, which carries its swing (`Sim::mob_shot`), wears as its mob.
    let swing = Some(hit(100, "").hit);
    events.extend(rig.spawn(
        EntitySpawn {
            swing,
            ..bullet(mob, None, 22)
        },
        0,
    ));
    for ms in (40..=200).step_by(40) {
        events.extend(rig.tick(ms));
    }
    let worn: BTreeMap<i32, EntityId> = to(&events, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::BlockDamaged { pos, hitter, .. } => Some((pos.z, *hitter)),
            _ => None,
        })
        .collect();
    let want = BTreeMap::from([(13, alice), (16, mob), (22, mob)]);
    assert_eq!(worn, want, "{events:?}");
}

/// A turret never shoots while its `Shoot` gate finds no line to its target (`FUN_140700920`).
#[test]
fn turret_holds_fire_behind_wall() {
    let mut rig = turret_rig();
    let (alice, _) = (rig.join(1), rig.join(2));
    let mob = rig.mob_at(testmob(), 0.5, 60.5);
    let plant = |rig: &mut Rig, caster, x| {
        let spawn = EntitySpawn::new(SEEDLING_PLANT, [x, GROUND, 0.5], caster);
        sown(&rig.spawn(spawn, 0))[0].entity
    };
    let (own, theirs) = (plant(&mut rig, alice, 0.5), plant(&mut rig, mob, 6.5));
    rig.place(1, 0.5, 30.5);
    let wall: Vec<[i32; 3]> = (-2..=2)
        .flat_map(|z| (32..35).map(move |y| [3, y, z]))
        .collect();
    rig.wall(&wall);
    let used = |rig: &mut Rig, span: std::ops::Range<u64>| {
        let told: Vec<_> = (span.step_by(40)).flat_map(|ms| rig.tick(ms)).collect();
        let told = to(&told, 1);
        let target = WorldEvent::MinionTargeted {
            minion: own,
            target: Some(theirs),
        };
        let uses = told.iter().filter(
            |event| matches!(event, WorldEvent::MinionUsed { minion, .. } if *minion == own),
        );
        (told.contains(&&target), uses.count())
    };
    // Full from 1.8 s, it tries every 1.5 s, and goes 5.5 s after full.
    assert_eq!(used(&mut rig, 40..4_000), (true, 0), "behind the wall");
    for &[x, y, z] in &wall {
        let cleared = rig
            .registry
            .edit_block(SessionId(1), BlockPos::new(x, y, z), Block::Air);
        cleared.unwrap();
    }
    assert_eq!(used(&mut rig, 4_000..7_000).1, 1, "in the open");
}

/// A player's turret shoots down at the middle of a mob's turret's 0x2A box.
#[test]
fn turret_aims_at_turret_middle() {
    let mut rig = turret_rig();
    let (alice, _) = (rig.join(1), rig.join(2));
    let mob = rig.mob_at(testmob(), 0.5, 60.5);
    let plant = |rig: &mut Rig, caster, at| {
        let spawn = EntitySpawn::new(SEEDLING_PLANT, at, caster);
        sown(&rig.spawn(spawn, 0))[0].entity
    };
    let own = plant(&mut rig, alice, [0.5, GROUND, 0.5]);
    let middle = [6.5, GROUND + 0.25, 0.5];
    plant(&mut rig, mob, [6.5, GROUND, 0.5]);
    rig.place(1, 0.5, 30.5);
    let mut events = Vec::new();
    for ms in (40..=8_000).step_by(40) {
        events.extend(rig.tick(ms));
    }
    let shot = to(&events, 1).into_iter().find_map(|event| match *event {
        WorldEvent::BulletFired {
            owner,
            origin,
            velocity,
            ..
        } if owner == own => Some((origin, velocity)),
        _ => None,
    });
    let (origin, velocity) = shot.expect("Alice's turret shoots");
    // How near its line comes to the middle.
    let d: [f32; 3] = std::array::from_fn(|k| middle[k] - origin[k]);
    let dot = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| a[k] * b[k]).sum::<f32>();
    let along = dot(d, velocity) / dot(velocity, velocity);
    let off: f32 = (0..3).map(|k| (d[k] - velocity[k] * along).powi(2)).sum();
    assert!(along > 0.0 && off.sqrt() < 0.01, "{origin:?} {velocity:?}");
}

#[test]
fn full_turret_bursts_once() {
    let mut rig = turret_rig();
    let (alice, _) = (rig.join(1), rig.join(2));
    let mob = rig.mob_at(testmob(), 8.5, 0.5);
    let down = [0.0, -1.0, 0.0];
    // Alice's plant stands 8 from the mob, Bob's 22; both players go far from it, which stays.
    let mut ticks: Vec<(u64, Vec<Outgoing>)> = vec![(0, sow(&mut rig, 1, 0.5, down, 0))];
    ticks[0].1.extend(sow(&mut rig, 2, 30.5, down, 0));
    rig.place(1, 0.5, 60.5);
    rig.place(2, 30.5, 60.5);
    for ms in (40..=8_000).step_by(40) {
        ticks.push((ms, rig.tick(ms)));
    }
    let plants: Vec<(u64, EntityId)> = ticks
        .iter()
        .flat_map(|(ms, events)| sown(events).into_iter().map(|view| (*ms, view.entity)))
        .collect();
    let [(born, near), (later, far)] = plants[..] else {
        panic!("{plants:?}");
    };
    assert_eq!(born, later);
    // What each plant's brain did, by when after its birth.
    let did = |plant: EntityId| -> Vec<(u64, String)> {
        let mut did = Vec::new();
        for (ms, events) in &ticks {
            for event in to(events, 1) {
                let what = match event {
                    WorldEvent::MinionTargeted { minion, target } if *minion == plant => {
                        format!("target {:?}", target.map(|target| target == mob))
                    }
                    WorldEvent::MinionUsed { minion, slot } if *minion == plant => {
                        format!("use {slot}")
                    }
                    WorldEvent::BulletFired { owner, .. } if *owner == plant => "bullet".into(),
                    WorldEvent::MobHit {
                        mob: hit,
                        attacker,
                        owner,
                        ..
                    } if *attacker == plant && *hit == mob && *owner == Some(alice) => "hit".into(),
                    WorldEvent::AbilityEntityGone { entity, .. } if *entity == plant => {
                        "gone".into()
                    }
                    _ => continue,
                };
                did.push((ms - born, what));
            }
        }
        did
    };
    // The near one takes the mob at its first think; full at 1.80 s, it shoots at its first try
    // past full, a quarter of 6 s after the last; its two volleys hit the mob as Alice's minion's.
    let near_did = did(near);
    let at = |what: &str| -> Vec<u64> {
        near_did
            .iter()
            .filter(|(_, did)| did == what)
            .map(|(after, _)| *after)
            .collect()
    };
    assert_eq!(at("target Some(true)"), [80], "{near_did:?}");
    assert_eq!(at("use 0"), [3_120]);
    assert_eq!(at("bullet"), [3_720, 3_720, 4_120, 4_120]);
    assert_eq!(at("hit").len(), 4, "{near_did:?}");
    // Both go 5.5 s after the full trigger, at the tick after the heal to full.
    assert_eq!(at("gone"), [7_360]);
    assert_eq!(did(far), [(7_360, "gone".to_owned())]);
}

/// A mob's standing cast is shown, after the mob, to a player who comes into the mob's sight after
/// the cast's birth, told gone before the mob when the mob leaves that sight, and shown again.
#[test]
fn late_viewer_sees_mob_cast() {
    const PATCH: &str = "abilities/test/burn_patch";
    let patch = Prefab {
        path: prefab_key(PATCH),
        components: vec![0x2E, 0x142],
        lifetime: Some(30.0),
        ..Prefab::default()
    };
    let mut rig = Rig::new(Vec::new(), vec![patch]);
    rig.join(1);
    rig.join(2);
    let mut seed = testmob();
    (seed.search, seed.ai.p_start) = (0.0, 0.0);
    let mob = rig.mob_at(seed, 0.5, 0.5);
    let [x, _, z] = rig.view().sim.ents.brain[&mob].view.position;
    let walk = |rig: &mut Rig, away: f32, ms| {
        rig.place(2, x + away, z);
        rig.tick(ms)
    };
    // Bob far off when the mob lays its patch: not told of it.
    walk(&mut rig, 150.0, 40);
    let laid = rig.spawn(EntitySpawn::new(PATCH, [x, GROUND, z], mob), 60);
    let patch = to(&laid, 1)
        .into_iter()
        .find_map(|event| match event {
            WorldEvent::AbilityEntitySpawned(view) => Some(view.entity),
            _ => None,
        })
        .expect("Alice is told of the patch");
    assert!(to(&laid, 2).is_empty());
    // What Bob is told of the mob and its patch: births, then removals.
    let told = |events: &[Outgoing]| -> Vec<(&str, EntityId)> {
        to(events, 2)
            .into_iter()
            .filter_map(|event| match event {
                WorldEvent::MobSpawned(view) => Some(("born", view.entity)),
                WorldEvent::AbilityEntitySpawned(view) => Some(("born", view.entity)),
                WorldEvent::AbilityEntityGone { entity, .. } => Some(("gone", *entity)),
                WorldEvent::MobRemoved { mob, .. } => Some(("gone", *mob)),
                _ => None,
            })
            .collect()
    };
    let came = [("born", mob), ("born", patch)];
    assert_eq!(told(&walk(&mut rig, 60.0, 80)), came);
    assert_eq!(
        told(&walk(&mut rig, 150.0, 120)),
        [("gone", patch), ("gone", mob)]
    );
    assert_eq!(told(&walk(&mut rig, 60.0, 160)), came);
}

/// A turret's bullet still flying when the turret goes hits as one that landed while it stood:
/// its player's minion's hit, of the turret's stats, a type-4 bolt landing too.
#[test]
fn orphan_bullet_hits_as_minion() {
    const BOLT: &str = "abilities/test/plant_bolt";
    // Type 4, of its dealer's physical damage alone.
    let mut bolt = projectile(BOLT, 0x40F, None, hit(0, ""), 0.0);
    if let Some(projectile) = &mut bolt.projectile {
        let hit = &mut projectile.hit.hit;
        (hit.damage_type, hit.stat, hit.factor) = (4, PHYSICAL_DAMAGE as i64, 1.0);
    }
    let mut rig = turret_garden(vec![bolt], Vec::new());
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[PHYSICAL_DAMAGE] = 50.0;
        seed
    });
    rig.join(2);
    let mob = rig.mob_at(testmob(), 8.5, 0.5);
    // The plant takes Alice's physical damage.
    let spawn = EntitySpawn {
        inherit: Some(vec![PHYSICAL_DAMAGE as i64]),
        ..EntitySpawn::new(SEEDLING_PLANT, [0.5, GROUND, 4.5], alice)
    };
    let plant = sown(&rig.spawn(spawn, 0))[0].entity;
    rig.place(1, 0.5, 60.5);
    rig.place(2, 30.5, 60.5);
    // A bolt from the plant 3 blocks short of the mob, flying at it; with `goes` the plant goes
    // as it leaves. Its hits on the mob: amount and owner.
    let shoot = |rig: &mut Rig, ms, goes| {
        let spawn = EntitySpawn {
            velocity: [25.0, 0.0, 0.0],
            life: Some(1.0),
            ..EntitySpawn::new(BOLT, [5.5, 33.0, 0.5], plant)
        };
        let mut events = rig.spawn(spawn, ms);
        if goes {
            rig.outside(ms, |instance, _| instance.sim.despawn(plant));
        }
        for ms in (ms + 40..=ms + 200).step_by(40) {
            events.extend(rig.tick(ms));
        }
        to(&events, 1)
            .into_iter()
            .filter_map(|event| match *event {
                WorldEvent::MobHit {
                    mob: hit,
                    amount,
                    owner,
                    ..
                } if hit == mob => Some((amount, owner)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let stood = shoot(&mut rig, 40, false);
    assert_eq!(stood, [(50.0, Some(alice))]);
    assert_eq!(shoot(&mut rig, 400, true), stood);
}

/// A turret killed with its volleys due neither picks, uses nor fires while its corpse lingers.
#[test]
fn killed_turret_fires_no_volleys() {
    let mut rig = turret_rig();
    let (_, _) = (rig.join(1), rig.join(2));
    rig.mob_at(testmob(), 8.5, 0.5);
    let mut events = sow(&mut rig, 1, 0.5, [0.0, -1.0, 0.0], 0);
    rig.place(1, 0.5, 60.5);
    rig.place(2, 30.5, 60.5);
    let mut ms = 0;
    let plant = loop {
        if let Some(view) = sown(&events).first() {
            break view.entity;
        }
        ms += 40;
        events = rig.tick(ms);
    };
    // Its use is 3.12 s after its birth and its volleys 3.72 s and 4.12 s: it dies just before
    // the first volley.
    let born = ms;
    for ms in (born + 40..=born + 3_680).step_by(40) {
        rig.tick(ms);
    }
    let died = rig.outside(born + 3_680, |instance, now| {
        instance.sim.drain_minion(plant, 1e9, now)
    });
    assert!(!died.is_empty());
    let after: Vec<Outgoing> = (born + 3_720..=born + 4_400)
        .step_by(40)
        .flat_map(|ms| rig.tick(ms))
        .collect();
    let acted: Vec<&WorldEvent> = to(&after, 1)
        .into_iter()
        .filter(|event| match event {
            WorldEvent::MinionTargeted { minion, .. } | WorldEvent::MinionUsed { minion, .. } => {
                *minion == plant
            }
            WorldEvent::BulletFired { owner, .. } => *owner == plant,
            _ => false,
        })
        .collect();
    assert!(acted.is_empty(), "{acted:?}");
}
