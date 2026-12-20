//! The urn's pick.

use super::*;

const POT: &str = "abilities/test/pot";
const POT_BLAST: &str = "abilities/test/pot_blast";

/// A projectile at `path` of no hit, under `gravity`, that spawns `impact` where it stops.
fn pot(path: &str, gravity: f32, impact: &str) -> Prefab {
    let mut hit = hit(0, "");
    hit.hit.damage_type = NEVER_APPLIED;
    Prefab {
        spawner: Some(Box::new(Spawner {
            prefab: prefab_key(impact),
            ..Spawner::default()
        })),
        ..projectile(path, 0x40F, None, hit, gravity)
    }
}

/// A 0x11A at `path` of the `Ring` 0.5 out, 15 up and 2 out, of `count` * `spawns`.
fn pot_ring(path: &str, count: usize, spawns: &str) -> Prefab {
    let ring = SpawnPrefabs {
        place: "Ring".to_owned(),
        ring: Some(Ring {
            radius: 0.5,
            velocity: [0.0, 15.0, 2.0],
            offset: [0.0; 3],
        }),
        prefabs: vec![prefab_key(spawns); count],
        flags: [true, true, true, false, false, false],
        ..SpawnPrefabs::default()
    };
    effect(path, 0x11A, f32::MIN, &[], EffectDetail::Spawn(ring))
}

/// A rig of `prefabs` with its player 1 at the spawn and a mob 3 blocks off; the player's id and
/// the mob's.
fn urn_rig(prefabs: Vec<Prefab>) -> (Rig, EntityId, EntityId) {
    let mut rig = Rig::new(Vec::new(), prefabs);
    let alice = rig.join(1);
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let mob = rig.mob_at(standing_mob(), 3.5, 0.5);
    (rig, alice, mob)
}

/// A 0x226 applies one entry, by weight on the dice over its positive ones, in its explosion's
/// frame; one that CanApply refuses brings nothing, with no second draw.
#[test]
fn pick_applies_weighted_entry() {
    let names = [
        "abilities/test/e0",
        "abilities/test/e1",
        "abilities/test/e2",
    ];
    let marks = [
        "abilities/test/m0",
        "abilities/test/m1",
        "abilities/test/m2",
    ];
    let entries = [
        (names[0], 1.5),
        (names[1], 0.0),
        (names[2], 2.0),
        (MARK, 1.0),
    ];
    let mut prefabs = vec![
        blast_applying(URN_BLAST, URN_PICK),
        picks(URN_PICK, &entries),
        Prefab {
            requirements: Some(Requirements {
                conditions: vec![
                    Condition::Tags(vec!["overstuffedringmod".into()]),
                    Condition::WorldType {
                        only: Vec::new(),
                        never: vec![16, 14],
                    },
                ],
                of_controller: true,
            }),
            ..spawner(MARK, marks[1], &[])
        },
    ];
    for (name, mark) in names.iter().zip(marks) {
        prefabs.push(spawner(name, mark, &[]));
        prefabs.push(blast(mark, 1.0, 100));
    }
    let (mut rig, alice, _) = urn_rig(prefabs);
    // Over 4.5 in all: the first to 1.5, none for the second, the third to 3.5, the gated last.
    let rolls = [(0.2, 1, 0), (0.34, 0, 1), (0.7, 0, 1), (0.9, 0, 0)];
    for (at, (roll, first, third)) in rolls.into_iter().enumerate() {
        let ms = 10 + 80 * at as u64;
        let told = urn_burst(&mut rig, alice, roll, ms);
        let picked = (
            births(&told, marks[0]),
            births(&told, marks[1]),
            births(&told, marks[2]),
        );
        assert_eq!(picked, (first, 0, third), "{roll}: {told:?}");
        rig.tick(ms + 40);
    }
}

/// A mob's own 0x226 with a told shape (a 0x2C) is held and told, in f1, until the next tick,
/// its pick applied all the same. Seen in a delve capture: `viking_dino_delve_chancetoapply`,
/// added in its mob's activation and removed in the next frame, 39-41 ms on. A player's is not
/// told.
#[test]
fn shown_pick_lasts_one_tick() {
    let mut pick = picks(URN_PICK, &[(POT_BLAST, 1.0)]);
    pick.components.push(0x2C);
    let (mut rig, alice, mob) = urn_rig(vec![pick, blast(POT_BLAST, 1.0, 100)]);
    rig.tick(40);
    let key = prefab_key(URN_PICK);
    let applied = rig.outside(40, |instance, now| {
        let mob_own = instance.apply_effect((mob, mob, None), URN_PICK, Via::Applier, now);
        let player = instance.apply_effect((alice, alice, None), URN_PICK, Via::Applier, now);
        (mob_own, player)
    });
    let added = |events: &[Outgoing]| -> Vec<(EntityId, EntityId, EffectMap)> {
        (to(events, 1).into_iter())
            .filter_map(|event| match event {
                WorldEvent::EffectAdded {
                    holder,
                    effect,
                    prefab,
                    map,
                    ..
                } if *prefab == key => Some((*holder, *effect, *map)),
                _ => None,
            })
            .collect()
    };
    let [(holder, effect, map)] = added(&applied.0)[..] else {
        panic!("{:?}", applied.0);
    };
    assert_eq!((holder, map), (mob, EffectMap::F1));
    assert!(added(&applied.1).is_empty());
    let removed = |events: &[Outgoing]| {
        to(events, 1).into_iter().any(
            |event| matches!(event, WorldEvent::EffectRemoved { effect: gone, .. } if *gone == effect),
        )
    };
    assert!(removed(&rig.tick(80)));
}

/// A forced pick brings its chickens, its ring of bombs or its big pot.
#[test]
fn forced_picks_spawn_payloads() {
    const CHICKENS: &str = "abilities/test/chickens";
    const BOMBS: &str = "abilities/test/bombs";
    const BIG: &str = "abilities/test/big";
    const BOMB: &str = "abilities/test/bomb";
    const BOMB_BLAST: &str = "abilities/test/bomb_blast";
    const BODY: &str = "abilities/test/pot_body";
    const FUSE: &str = "abilities/test/pot_fuse";
    let drop = SpawnPrefabs {
        place: "basic".to_owned(),
        offset: [0.0, 8.0, 0.0],
        prefabs: vec![prefab_key(POT)],
        flags: [true, true, true, false, false, false],
        ..SpawnPrefabs::default()
    };
    let (mut rig, alice, mob) = urn_rig(vec![
        blast_applying(URN_BLAST, URN_PICK),
        picks(URN_PICK, &[(CHICKENS, 1.0), (BOMBS, 1.0), (BIG, 1.0)]),
        pot_ring(CHICKENS, 3, THROWN),
        Prefab {
            path: prefab_key(THROWN),
            gravity: Some(-10.0),
            lifetime: Some(12.0),
            ..chicken()
        },
        pot_ring(BOMBS, 7, BOMB),
        pot(BOMB, -30.0, BOMB_BLAST),
        blast(BOMB_BLAST, 2.0, 100),
        effect(BIG, 0x11A, f32::MIN, &[], EffectDetail::Spawn(drop)),
        pot(POT, -3.2, BODY),
        Prefab {
            path: prefab_key(BODY),
            components: vec![0x2E, 0x0A, 0x0E, 0x142, 0x140],
            lifetime: Some(1.0),
            at_spawn: Some(AtSpawn {
                effects: vec![prefab_key(FUSE)],
                ..AtSpawn::default()
            }),
            ..Prefab::default()
        },
        spawner(FUSE, POT_BLAST, &[]),
        blast(POT_BLAST, 6.6, 100),
    ]);
    let told = urn_burst(&mut rig, alice, 0.1, 10);
    assert_eq!((sown(&told).len(), births(&told, BOMB)), (3, 0), "{told:?}");

    // Seven bombs, with no mask of their spawn's; each comes down 1 s on, gone a tick after its blast.
    let told = urn_burst(&mut rig, alice, 0.5, 50);
    assert_eq!(births(&told, BOMB), 7, "{told:?}");
    let bombs = born(&told);
    let bomb = bombs
        .iter()
        .find(|view| view.prefab == prefab_key(BOMB))
        .unwrap();
    assert!(bomb.flies && bomb.mask.is_none() && near(bomb.velocity.unwrap()[1], 15.0));
    let told = ticks(&mut rig, 90, 1250);
    assert_eq!(births(&told, BOMB_BLAST), 7, "{told:?}");
    assert!(mobs_hit(&told).contains(&mob), "{told:?}");

    // The big pot stands 8 above with no velocity and falls 2.24 s; its body and blast come
    // together, and the body goes 1 s on.
    let told = urn_burst(&mut rig, alice, 0.9, 1300);
    let drops = born(&told);
    let drop = drops
        .iter()
        .find(|view| view.prefab == prefab_key(POT))
        .unwrap();
    assert!(
        near(drop.position[1], GROUND + 8.0) && drop.velocity.is_none(),
        "{drop:?}"
    );
    assert_eq!(births(&ticks(&mut rig, 1340, 3300), BODY), 0);
    let told = ticks(&mut rig, 3340, 3700);
    assert_eq!(
        (births(&told, BODY), births(&told, POT_BLAST)),
        (1, 1),
        "{told:?}"
    );
    assert!(mobs_hit(&told).contains(&mob), "{told:?}");
    let body = born(&told)
        .iter()
        .find(|view| view.prefab == prefab_key(BODY))
        .unwrap()
        .entity;
    let left = ticks(&mut rig, 3740, 4900);
    assert!(gone(&left).iter().any(|(id, _)| *id == body), "{left:?}");
}

/// A multi pot throws seven pots, each with its own explosion and its own second pick, seven in all;
/// a second pick of another multi pot throws seven more.
#[test]
fn multi_pot_throws_seven_own_picks() {
    const MULTI: &str = "abilities/test/multi";
    const AGAIN: &str = "abilities/test/again";
    const SECOND: &str = "abilities/test/second_pick";
    const MARK: &str = "abilities/test/second_mark";
    const LAST: &str = "abilities/test/last_pot";
    let run = |entry: &str| {
        let (mut rig, alice, _) = urn_rig(vec![
            blast_applying(URN_BLAST, URN_PICK),
            picks(URN_PICK, &[(MULTI, 1.0)]),
            pot_ring(MULTI, 7, POT),
            pot(POT, -30.0, POT_BLAST),
            blast_applying(POT_BLAST, SECOND),
            picks(SECOND, &[(entry, 1.0)]),
            spawner(SHARD, MARK, &[]),
            blast(MARK, 1.0, 100),
            pot_ring(AGAIN, 7, LAST),
            pot(LAST, -30.0, MARK),
        ]);
        let told = urn_burst(&mut rig, alice, 0.5, 10);
        assert_eq!(births(&told, POT), 7, "{told:?}");
        ticks(&mut rig, 50, 1250)
    };
    let told = run(SHARD);
    assert_eq!(
        (births(&told, POT_BLAST), births(&told, MARK)),
        (7, 7),
        "{told:?}"
    );
    let told = run(AGAIN);
    assert_eq!(
        (births(&told, POT_BLAST), births(&told, LAST)),
        (7, 49),
        "{told:?}"
    );
}
