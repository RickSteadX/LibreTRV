//! Roster mobs swing by their files, who a brain may take, the use gate and the chase.

use super::*;

/// The roster's fae as a made-up `meleeBasic` {f1 2, f3 1.3, f6 14, stat 24 at 1}, `norotate`, of
/// the one sequence `ability`. It has an `AreaPhysics` use behind `gate`, whose swing plays 1.0 s
/// at its feet, its hit window 0.30 to 0.47 s. The fixture content with it and its kind.
fn ml1_content(
    ability: libretrv_content::tables::Prefab,
    gate: Option<libretrv_content::tables::MeleeShape>,
) -> std::sync::Arc<libretrv_world::WorldContent> {
    ml1_content_as(ability, gate, |fae| fae)
}

/// [`ml1_content`] with its fae as `made` makes it.
fn ml1_content_as(
    ability: libretrv_content::tables::Prefab,
    gate: Option<libretrv_content::tables::MeleeShape>,
    made: impl FnOnce(libretrv_content::tables::Prefab) -> libretrv_content::tables::Prefab,
) -> std::sync::Arc<libretrv_world::WorldContent> {
    use libretrv_content::tables::{
        Behaviour, BlockAttacks, BrainShape, CreatureKeys, CreatureShots, Prefab, Prefabs,
        Sequence, SwingPath, SwingSample, prefab_key,
    };
    const FAE: &str = "npc/fae_shadow_mwarrior";
    let mut stats = vec![0.0; 47];
    (stats[11], stats[12], stats[24]) = (1.0, 1.0, 1.0);
    let creature = Prefab {
        path: FAE.into(),
        kind: libretrv_world::mobs::CREATURE_KIND,
        behaviour: Some(Behaviour {
            class: "meleeBasic".into(),
            ..Behaviour::DEFAULT
        }),
        sequences: vec![Sequence {
            abilities: vec![ability.path.clone()],
            weight: 1,
            condition: None,
        }],
        action_time: Some(1.3),
        search: Some(14.0),
        tags: vec!["norotate".into()],
        stats: Some(stats),
        ..Prefab::default()
    };
    let creature = made(creature);
    let ability = Prefab {
        brain_use: Some("AreaPhysics".into()),
        brain_shape: gate.map(|shape| BrainShape {
            shape,
            bone: None,
            offset: [0.0; 3],
        }),
        ..ability
    };
    let pose = |time| SwingSample {
        time,
        position: [0.0; 3],
        orientation: [0.0, 0.0, 0.0, 1.0],
    };
    let path = SwingPath {
        ability: prefab_key(&ability.path),
        state: "melee".into(),
        variant: "melee".into(),
        animation: String::new(),
        bone: String::new(),
        duration: 1.0,
        at_attack_speed: false,
        events: vec![(0.30, "hit_begin".into()), (0.47, "hit_end".into())],
        samples: vec![pose(0.0), pose(1.0)],
    };
    let swings = [((FAE.to_owned(), prefab_key(&ability.path)), path)];
    let prefabs = Prefabs::from_prefabs([creature.clone(), ability]);
    let mut content =
        std::sync::Arc::unwrap_or_clone(crate::common::content()).with_prefabs(prefabs.clone());
    content.swings = swings.into_iter().collect();
    let (id, mob) = (content.data.roster())
        .find(|(_, mob)| mob.prefab == FAE)
        .unwrap();
    let (attacks, keys, shots) = (
        BlockAttacks::default(),
        CreatureKeys::default(),
        CreatureShots::default(),
    );
    let tables = (&attacks, &content.swings, &keys, &shots);
    let kind = libretrv_world::MobKind::of(mob, &creature, &prefabs, tables, &content.data);
    content.mob_kinds.insert(id, kind);
    std::sync::Arc::new(content)
}

/// A made-up 0x6C at `path` of no bone, in `shape`, its hit of `block_damage` (f31) at power 1000.
fn ml1_melee(
    path: &str,
    shape: libretrv_content::tables::MeleeShape,
    block_damage: i64,
) -> libretrv_content::tables::Prefab {
    use libretrv_content::tables::{BrainSwing, DamageParameters, MeleeVolume, Prefab};
    let hit = libretrv_content::tables::DamageInfo {
        damage_type: 0,
        factor: 1.0,
        power: Some(1_000),
        block_damage,
        ..libretrv_content::tables::DamageInfo::DEFAULT
    };
    let hit = DamageParameters {
        hit,
        on_hit: String::new(),
        second_effect: String::new(),
    };
    Prefab {
        path: path.into(),
        hits: vec![(0x6C, 0, hit)],
        melee: Some(MeleeVolume { shape, bone: None }),
        swing: Some(Box::new(BrainSwing {
            state: "melee".into(),
            ..BrainSwing::default()
        })),
        ..Prefab::default()
    }
}

/// What a fight of the fae of `content` told for 5 s in an adventure world, in ms from its birth.
/// That is its uses, its hits on Alice and whether it chased her. Also the blocks it wore by how
/// much, and where a red block was laid first beside it where `block`.
struct Ml1Run {
    laid: Option<libretrv_world::BlockPos>,
    uses: Vec<u64>,
    hits: Vec<u64>,
    chased: bool,
    worn: Vec<(libretrv_world::BlockPos, u32)>,
}

fn ml1_fight(
    content: &std::sync::Arc<libretrv_world::WorldContent>,
    block: bool,
    place: impl Fn([f32; 3], [f32; 2], Option<u64>) -> [f32; 3],
) -> Ml1Run {
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = libretrv_store::Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, std::sync::Arc::clone(content), Box::new(factory));
    let zone = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    let seed = PlayerSeed::new(t.account("Alice")).with_max_health(1e9);
    let joined = t.registry.join(&mut t.store, world, SessionId(1), seed);
    let alice = crate::common::joined_entity(&joined.unwrap(), 1);
    let feet = (crate::common::SURFACE + 1) as f32;
    let stand = |t: &mut Harness, [x, y, z]: [f32; 3]| {
        let moved = (t.registry).move_player(
            SessionId(1),
            Position::new(x, y, z),
            Rotation::default(),
            [0.0; 3],
        );
        moved.unwrap();
    };
    stand(&mut t, [0.5, feet, 0.5]);
    let kind = content.data.by_prefab("npc/fae_shadow_mwarrior").unwrap();
    let seed = content.mob_seed(kind, 1, libretrv_world::mobs::MobRole::Normal);
    let start = Instant::now();
    let fae = (t.registry.spawn_mobs(SessionId(1), seed, 1, start).unwrap()).mobs[0].clone();
    let ahead = [fae.yaw.sin(), fae.yaw.cos()];
    // A cell 2 ahead and 1 to its side, which a wedge's slam reaches.
    let [x, y, z] = fae.position;
    let cell = |v: f32| v.floor() as i32;
    let [sx, sz] = ahead;
    let beside =
        libretrv_world::BlockPos::new(cell(x + 2.0 * sx + sz), cell(y), cell(z + 2.0 * sz - sx));
    let laid = block.then_some(beside);
    if let Some(pos) = laid {
        let laid = t.registry.edit_block(SessionId(1), pos, crate::common::RED);
        laid.unwrap();
    }
    let mut run = Ml1Run {
        laid,
        uses: Vec::new(),
        hits: Vec::new(),
        chased: false,
        worn: Vec::new(),
    };
    for tick in 1..=125 {
        let ms = 40 * tick;
        stand(
            &mut t,
            place(fae.position, ahead, run.uses.first().copied()),
        );
        for event in to(
            &t.registry.tick(start + TICK * u32::try_from(tick).unwrap()),
            1,
        ) {
            match event {
                WorldEvent::MobAttack { mob, .. } if mob == fae.entity => run.uses.push(ms),
                WorldEvent::PlayerHurt {
                    victim, attacker, ..
                } if (victim, attacker) == (alice, fae.entity) => {
                    run.hits.push(ms);
                }
                WorldEvent::MobState {
                    mob,
                    state: MobState::Chase { .. },
                } if mob == fae.entity => {
                    run.chased = true;
                }
                WorldEvent::BlockDamaged {
                    pos,
                    amount,
                    hitter,
                    ..
                } if hitter == fae.entity => run.worn.push((pos, amount)),
                _ => {}
            }
        }
    }
    run
}

/// A roster mob swings its 0x6C by its shape and window, and its period runs from its draw.
#[test]
fn roster_swing_hits_by_shape() {
    use libretrv_content::tables::MeleeShape;
    let melee = MeleeShape::Lengthwise {
        radius: 1.0,
        length: 0.5,
    };
    let gate = MeleeShape::Lengthwise {
        radius: 1.0,
        length: 1.5,
    };
    let content = ml1_content(ml1_melee("abilities/test/ml1_melee", melee, 0), Some(gate));
    let at = |[x, y, z]: [f32; 3], [sx, sz]: [f32; 2], out: f32, up: f32| {
        [x + sx * out, y + up, z + sz * out]
    };
    let level = ml1_fight(&content, false, |fae, ahead, _| at(fae, ahead, 1.2, 0.0));
    let (first, hits) = (level.uses[0], &level.hits);
    let inside = hits
        .iter()
        .any(|hit| (first + 300..=first + 480).contains(hit));
    let gap = level.uses[1] - first;
    assert!(
        inside && (1_300..=1_400).contains(&gap),
        "{:?} {hits:?}",
        level.uses
    );
    let high = ml1_fight(&content, false, |fae, ahead, _| at(fae, ahead, 1.0, 2.5));
    assert!(high.chased && high.hits.is_empty(), "{:?}", high.hits);
    let behind = ml1_fight(&content, false, |fae, ahead, used| match used {
        Some(_) => at(fae, ahead, -1.5, 0.0),
        None => at(fae, ahead, 1.2, 0.0),
    });
    assert!(
        !behind.uses.is_empty() && behind.hits.is_empty(),
        "{:?}",
        behind.hits
    );
    let far = ml1_fight(&content, false, |fae, ahead, _| at(fae, ahead, 20.0, 0.0));
    assert!(!far.chased && far.uses.is_empty());
    let wedge = MeleeShape::Wedge {
        near: 0.5,
        far: 4.0,
        length: 5.5,
        height: 2.5,
    };
    let slam = ml1_content(ml1_melee("abilities/test/ml1_slam", wedge, 10), None);
    let slammed = ml1_fight(&slam, true, |fae, ahead, _| at(fae, ahead, 1.2, 0.0));
    let laid = slammed.laid.unwrap();
    assert!(slammed.worn.contains(&(laid, 10)), "{:?}", slammed.worn);
}

// the use gate

/// A firefly holds fire while its `Shoot` gate (`FUN_140700920`) finds no line, and gives up
/// on time.
#[test]
fn firefly_needs_line_of_sight() {
    use libretrv_content::tables::{Prefab, Prefabs};
    let shoot = Prefab {
        path: "abilities/npc/firefly_shoot".into(),
        brain_use: Some("Shoot".into()),
        shooter: Some(Box::new(libretrv_world::mobs::firefly_shooter())),
        ..Prefab::default()
    };
    let prefabs = Prefabs::from_prefabs([libretrv_world::mobs::firefly_bullet(), shoot]);
    let content = std::sync::Arc::new(
        std::sync::Arc::unwrap_or_clone(crate::common::content()).with_prefabs(prefabs),
    );
    let ranged = libretrv_world::MobAttack::Ranged(firefly_attack());
    let mut run = Ml4::born(content, 0, mob("firefly", HEALTH).with_attack(ranged));
    run.alice_at(4, 0);
    run.lay(&hut(), crate::common::STONE);
    let told = run.told_within(12_000);
    let at = |what| -> Vec<u32> {
        let at = told.iter().filter(|(_, told)| *told == what);
        at.map(|(at, _)| *at).collect()
    };
    assert!(at("swing").is_empty() && at("shot").is_empty(), "{told:?}");
    let given = at("give up")[0] - at("chase")[0];
    assert!((10_000..=10_400).contains(&given), "{given}");
    run.lay(&hut(), libretrv_world::Block::Air);
    let told = run.told_within(8_000);
    let shots: Vec<u32> = told
        .iter()
        .filter(|(_, what)| *what == "shot")
        .map(|(at, _)| *at)
        .collect();
    assert!(shots.len() >= 2, "{told:?}");
    assert!(
        shots.windows(2).all(|pair| pair[1] - pair[0] == 2_000),
        "{shots:?}"
    );
}

/// A sealed hut round the cell 4 along +x of the fae's: walls 2 high, its doorway on the fae's
/// side first, and a roof.
fn hut() -> Vec<[i32; 3]> {
    let walls = [[3, 0], [5, 0], [4, -1], [4, 1]].into_iter();
    let mut hut: Vec<_> = walls.flat_map(|[x, z]| [[x, 0, z], [x, 1, z]]).collect();
    hut.push([4, 2, 0]);
    hut
}

/// A brain takes only a target it can walk to or, with f23, see (`FUN_140779bb0`).
#[test]
fn brain_targets_reachable_only() {
    use libretrv_content::tables::{MeleeShape, Prefab};
    let melee = MeleeShape::Lengthwise {
        radius: 1.0,
        length: 0.5,
    };
    // Of f22 where `walks_to`, else of f23 alone.
    let fae = |walks_to: bool, made: fn(Prefab) -> Prefab| {
        let ability = ml1_melee("abilities/test/ml4_melee", melee, 0);
        let sees_to = !walks_to;
        ml1_content_as(ability, None, move |p| {
            made(Prefab {
                walks_to,
                sees_to,
                ..p
            })
        })
    };
    let (air, stone, hut) = (libretrv_world::Block::Air, crate::common::STONE, hut());
    let mut walker = Ml4::new(fae(true, |p| p), 0);
    walker.alice_at(4, 0);
    walker.lay(&hut, stone);
    assert_eq!(walker.chases_within(5_000), None, "sealed in");
    walker.lay(&hut[..2], air);
    let chase = walker.chases_within(1_000).expect("through the doorway");
    assert!(chase <= 5_000 + 300, "{chase}");

    let mut seer = Ml4::new(fae(false, |p| p), 0);
    seer.alice_at(4, 0);
    seer.lay(&hut, stone);
    assert_eq!(seer.chases_within(2_000), None, "unseen");
    seer.lay(&hut, air);
    let chase = seer.chases_within(1_000).expect("seen");
    assert!(chase <= 2_000 + 300, "{chase}");

    let hovers = |p| Prefab {
        gravity: Some(0.0),
        ..p
    };
    let mut flyer = Ml4::new(fae(true, hovers), 3);
    flyer.alice_at(8, 0);
    assert!(flyer.chases_within(1_000).is_some(), "3 up");

    let titan = |p: Prefab| Prefab {
        search: Some(35.0),
        behaviour: Some(libretrv_content::tables::Behaviour {
            class: "meleeBoss".into(),
            ..libretrv_content::tables::Behaviour::DEFAULT
        }),
        ..p
    };
    let mut titan = Ml4::new(fae(true, titan), 0);
    let pillar: Vec<[i32; 3]> = (0..6).map(|dy| [15, dy, 0]).collect();
    titan.lay(&pillar, stone);
    titan.alice_at(30, 0);
    assert!(titan.chases_within(1_000).is_some(), "round the pillar");
}

// the chase

/// A chaser walks its path (`FUN_1406130a0`, `FUN_140704b20`) in through a door and stands
/// under a pillar it cannot climb.
#[test]
fn chaser_paths_through_door() {
    use libretrv_content::tables::{MeleeShape, Prefab};
    let melee = MeleeShape::Lengthwise {
        radius: 1.0,
        length: 0.5,
    };
    let ability = ml1_melee("abilities/test/ml6_melee", melee, 0);
    let turning = |p| Prefab {
        tags: Vec::new(),
        ..p
    };
    let content = ml1_content_as(ability, None, turning);
    let mut house = Ml4::new(content.clone(), 0);
    house.alice_at(5, 0);
    let walls = (3..=7).flat_map(|x| (-2..=2i32).map(move |z| [x, z]));
    let walls = walls.filter(|&[x, z]| (x % 4 == 3 || z.abs() == 2) && [x, z] != [5, 2]);
    let walls: Vec<_> = walls.flat_map(|[x, z]| [[x, 0, z], [x, 1, z]]).collect();
    house.lay(&walls, crate::common::STONE);
    let told = house.told_within(8_000);
    assert!(told.iter().any(|(_, what)| *what == "hit"), "{told:?}");

    // Three plain fae come in through a wider house's door, Alice just inside it: each stands at
    // its own place round her, none in her cell at its path's end.
    let mut three = Ml4::born(crate::common::content(), 0, fae());
    let more = (three.t.registry).spawn_mobs(SessionId(1), fae(), 2, three.start);
    assert_eq!(more.unwrap().mobs.len(), 2);
    three.alice_at(6, 0);
    let walls = (3..=9).flat_map(|x| (-4..=1i32).map(move |z| [x, z]));
    let walls = walls.filter(|&[x, z]| (x % 6 == 3 || z == -4 || z == 1) && [x, z] != [6, 1]);
    let walls: Vec<_> = walls.flat_map(|[x, z]| [[x, 0, z], [x, 1, z]]).collect();
    three.lay(&walls, crate::common::STONE);
    three.told_within(6_000);
    let now = three.start + TICK * three.tick;
    let shown = to(&three.t.registry.show_mobs(SessionId(1), now).unwrap(), 1);
    let places: Vec<[f32; 3]> = (shown.iter())
        .filter_map(|event| match event {
            WorldEvent::MobMoved { position, .. } => Some(*position),
            _ => None,
        })
        .collect();
    assert_eq!(places.len(), 3);
    for (i, a) in places.iter().enumerate() {
        for b in &places[i + 1..] {
            assert!(distance(*a, *b) >= 1.0, "{places:?} apart");
        }
    }

    let mut pillar = Ml4::new(content, 0);
    pillar.lay(&[[3, 0, 0], [3, 1, 0]], crate::common::STONE);
    pillar.alice_at(3, 2);
    let mut headings = Vec::new();
    for _ in 0..75 {
        pillar.tick += 1;
        let now = pillar.start + TICK * pillar.tick;
        for event in to(&pillar.t.registry.tick(now), 1) {
            match event {
                WorldEvent::MobMoved {
                    mob, yaw, velocity, ..
                } if mob == pillar.fae => {
                    headings.push((pillar.tick, yaw, velocity));
                }
                WorldEvent::MobTurned { mob, yaw } if mob == pillar.fae => {
                    headings.push((pillar.tick, yaw, [0.0; 3]));
                }
                _ => {}
            }
        }
    }
    // Alice stands along +x of it.
    let faces = |yaw: f32| (yaw - std::f32::consts::FRAC_PI_2).abs() < 0.3;
    assert!(!headings.is_empty(), "never faced her");
    assert!(
        (headings.iter()).all(|&(_, yaw, velocity)| faces(yaw) && velocity == [0.0; 3]),
        "{headings:?}"
    );
}

/// The install's firefly, a `shooterBasic`, is born at 0.75 of its level's health: the captured
/// 825 at level 0 (mob_tiers.yaml's prefab rows).
#[test]
fn firefly_born_at_three_quarters() {
    let Some(install) = installed() else { return };
    let content = WorldContent::from_install(&install, "en").unwrap();
    let firefly = content.data.find("firefly").unwrap();
    let seed = content.mob_seed(firefly, 0, libretrv_world::mobs::MobRole::Normal);
    assert_eq!(seed.max_health, 825.0);
}

/// A Radiant Giant carries its fixed numbers whatever the zone level. About 45 % are born affixed,
/// 1.5 times as large, a few of them with a brute's health. The Sky Realm's open ground stands
/// them alone on the islands' grass, none on the big island, at about one per 19,000 of the
/// islands' block columns.
#[test]
fn radiant_giant_fixed_stats() {
    use libretrv_world::AdventureGround;
    use libretrv_world::mobs::MobRole;
    use libretrv_world::spawner::{Laying, OpenGround, populate};
    use libretrv_world::worlds::{Biome, TierWorld};
    let content = crate::common::content();
    let data = libretrv_world::data::Data::builtin();
    let giant = data.find("radiant_giant").unwrap();
    for level in [0, 4, 12] {
        let seed = content.mob_seed(giant, level, MobRole::Normal);
        assert_eq!((seed.max_health, seed.level), (184_999.0, Some(8)));
        for (stat, value) in [
            (0, 12.0),
            (1, 12.0),
            (6, 7_170.29),
            (12, 22.49),
            (18, 100.0),
        ] {
            assert_eq!(seed.stats.stat(stat), value, "stat {stat} at level {level}");
            assert!(seed.told.contains(&stat));
        }
    }
    let births: Vec<MobSeed> = (0..4_000)
        .map(|key| content.resident_seed(giant, 4, MobRole::Normal, key))
        .collect();
    let affixed = births.iter().filter(|seed| seed.scale == 1.5).count();
    assert!((1_600..=2_000).contains(&affixed), "{affixed}");
    let plain = content.mob_seed(giant, 4, MobRole::Normal).bounds;
    let brutes = births.iter().filter(|seed| seed.max_health == 209_999.0);
    let brutes: Vec<_> = brutes.collect();
    assert!((40..=140).contains(&brutes.len()), "{}", brutes.len());
    assert!(brutes.iter().all(|seed| seed.scale == 1.5));
    assert!(
        brutes
            .iter()
            .all(|seed| seed.bounds == plain.map(|side| side * 1.5))
    );

    let ground = AdventureGround::new(TierWorld::sky(0x5eed), crate::worlds::template()).unwrap();
    let sky = ground.sky().unwrap();
    let bounds = libretrv_store::Aabb::from_corners([-8_192, 0, -8_192], [8_192, 255, 8_192]);
    let open = OpenGround {
        ground: &ground,
        bounds: &bounds,
    };
    let biome = |x, z| {
        let zone = ground.zone_at(x, z);
        zone.map(|zone| ground.recipe().zones[zone].biome)
    };
    let (mut homes, mut islands) = (Vec::new(), 0);
    for cx in -64..64 {
        for cz in -64..64 {
            let origin = [cx * 16, cz * 16];
            for (x, z) in (0..16)
                .step_by(4)
                .flat_map(|x| (0..16).step_by(4).map(move |z| (x, z)))
            {
                let islands_here =
                    biome(origin[0] + x, origin[1] + z) == Some(Biome::RadiantIslands);
                islands += 16 * usize::from(islands_here);
            }
            let laying = Laying {
                seed: 0x5eed,
                spawn: [64.0, 100.0, -64.0],
                level: 4,
                npc_tags: true,
                quest_elites: true,
                world_boss: None,
                invasion: true,
                data,
                search: &|_| Some(14.0),
            };
            let residents = populate(origin, &open, &laying);
            assert!(residents.len() <= 1);
            homes.extend(residents.into_iter().map(|resident| {
                assert_eq!(resident.kind, giant);
                resident.home
            }));
        }
    }
    for &[x, y, z] in &homes {
        assert_eq!(biome(x, z), Some(Biome::RadiantIslands));
        assert_eq!(sky.land().natural_top(x, z), Some((y - 1, true)));
    }
    let per = islands as f64 / homes.len() as f64;
    // Mostly alone (the nearest a median 46 away).
    let mut near: Vec<f64> = (homes.iter())
        .map(|a| {
            let others = homes.iter().filter(|b| *b != a);
            let away = others.map(|b| f64::from((a[0] - b[0]).pow(2) + (a[2] - b[2]).pow(2)));
            away.fold(f64::MAX, f64::min).sqrt()
        })
        .collect();
    near.sort_by(f64::total_cmp);
    let median = near[near.len() / 2];
    assert!((30.0..=70.0).contains(&median), "{median}");
    assert!((15_000.0..=24_000.0).contains(&per), "one per {per:.0}");
}
