//! A dungeon comes alive (docs/worlds-plan.md step W11, `trove_world::dungeon_runs`): a player
//! near wakes its boss and mobs, the boss's death leaves a chest and a completion portal, and a
//! dungeon nobody is near sleeps; a cleared one wakes without its boss. Made-up kits.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use trove_content::blueprint::BoundingBox;
use trove_content::dungeon::{Joint, Kit, KitKind, KitPiece, PieceCell, PieceCells, PieceShape};
use trove_content::tables::DamageInfo;
use trove_store::{Store, WorldId, WorldKind};
use trove_world::dungeon_runs::{Prop, stand, start_of};
use trove_world::dungeons::{Kits, MemoryPieces, Spot};
use trove_world::worlds::{Biome, TierWorld, ZoneLevel};
use trove_world::{
    AdventureGround, ColumnSet, ColumnTerrain, EntityId, PlayerSeed, Position, Rotation, SessionId,
    ShellTemplate, Strike, WorldEvent, WorldFactory, WorldSpec, mobs::MobView,
};

use crate::common::*;

/// The names of every biome's open-ground mobs.
fn all_kinds() -> std::collections::BTreeSet<&'static str> {
    let data = trove_world::data::Data::builtin();
    let open = Biome::ALL
        .into_iter()
        .flat_map(|b| &data.biome(b).open_ground);
    open.map(|&id| data.mob(id).name.as_str()).collect()
}

/// A one-room lair in every biome: a 9 × 9 floor, its boss in the middle, two mobs and the
/// completion portal's spot around it.
fn kits() -> Kits {
    let path = PathBuf::from("room.blueprint");
    let cells = (0..9)
        .flat_map(|x| (0..9).map(move |z| (x, z)))
        .filter(|&(x, z)| (x, z) != (0, 0))
        .map(|(x, z)| PieceCell {
            pos: [x, 0, z],
            kind: 21,
            data: 0x30_4050,
        })
        .collect();
    let mut source = MemoryPieces::new();
    source.insert(
        path.clone(),
        PieceCells {
            cells,
            carves: Vec::new(),
        },
    );
    let tag = |number, pos| Joint {
        number,
        turns: 0,
        pos,
    };
    let shape = PieceShape {
        name: "room".into(),
        path,
        plug: tag(0, [0, 0, 0]),
        sockets: Vec::new(),
        tags: vec![
            tag(4, [4, 1, 4]),
            tag(1, [2, 1, 2]),
            tag(1, [6, 1, 6]),
            tag(8, [4, 1, 7]),
            tag(7, [1, 1, 1]),
            tag(7, [7, 1, 1]),
        ],
        bounds: BoundingBox {
            min: [0, 0, 0],
            max: [8, 1, 8],
        },
        collisions: Vec::new(),
        cells: 80,
    };
    let kit = Kit {
        name: "room".into(),
        kind: KitKind::Lair,
        pieces: vec![KitPiece {
            shape: Arc::new(shape),
            quantity: 1,
            weight: 1.0,
        }],
        bounds: None,
        skipped: Vec::new(),
    };
    Kits::with_biomes(vec![(kit, Biome::ALL.to_vec())], Arc::new(source))
}

fn template() -> ShellTemplate {
    crate::worlds::template()
}

fn ground(world: TierWorld) -> AdventureGround {
    AdventureGround::new(world, template())
        .unwrap()
        .with_dungeons(kits())
}

/// A harness whose adventure worlds stand on their ground with the made-up kits.
fn harness() -> Harness {
    harness_with(Store::open_in_memory().unwrap(), content_with_chest())
}

/// The content with the chest's prefab as the install holds it: its MaxHealth, stat 2, 3 (FACT).
fn content_with_chest() -> Arc<trove_world::WorldContent> {
    let path = trove_world::data::Data::builtin().prop_prefab(Prop::Chest(Biome::Sea));
    let chest = trove_content::tables::Prefab {
        path: trove_content::tables::prefab_key(path),
        stats: Some(vec![0.0, 0.0, 3.0]),
        ..Default::default()
    };
    let prefabs = trove_content::tables::Prefabs::from_prefabs([chest]);
    Arc::new((*content()).clone().with_prefabs(prefabs))
}

const SHOOTER: &str = "abilities/test/shooter";
/// [`SHOOTER`]'s twin, whose bullet also takes what stands within 3 blocks of what it meets.
const AREA_SHOOTER: &str = "abilities/test/area_shooter";

/// [`content_with_chest`]'s, its chest in a capsule a bullet meets (made up: the install's is a
/// kind-4 shape no shot meets), with shooters whose bullets deal 100 and a loot hat to drop.
fn content_for_shots() -> Arc<trove_world::WorldContent> {
    use trove_content::tables::*;
    let path = trove_world::data::Data::builtin().prop_prefab(Prop::Chest(Biome::Sea));
    let capsule = Some(BodyCapsule {
        radius: 0.5,
        height: 2.0,
    });
    let chest = Prefab {
        path: prefab_key(path),
        stats: Some(vec![0.0, 0.0, 3.0]),
        rigid_body: Some(RigidBody {
            mask: 208,
            group: 4,
            capsule,
        }),
        ..Default::default()
    };
    let mut projectile = Projectile::default();
    (projectile.hit.hit.flat, projectile.hit.hit.damage_type) = (100, 0);
    let bullet = Prefab {
        path: "abilities/test/bullet".into(),
        components: vec![0x2E, 0xAE],
        projectile: Some(projectile),
        gravity: Some(0.0),
        ..Default::default()
    };
    let mut area = bullet.clone();
    area.path = "abilities/test/area_bullet".into();
    area.projectile.as_mut().unwrap().shape = Some(MeleeShape::Sphere { radius: 3.0 });
    let shooter = |path: &str, bullet: &Prefab| {
        let shooter = Shooter {
            speed: 30.0,
            life: 1.0,
            bullets: vec![bullet.path.clone()],
            ..Shooter::default()
        };
        AbilityUse {
            path: path.into(),
            components: vec![0xBA],
            kind: UseKind::Shooter(shooter),
            ..AbilityUse::default()
        }
    };
    let uses = [shooter(SHOOTER, &bullet), shooter(AREA_SHOOTER, &area)];
    let prefabs = Prefabs::from_prefabs([chest, bullet, area]);
    let uses = AbilityUses::from_uses(uses).with_readiness(&prefabs);
    let rolls = vec![StatRoll {
        stat: 2,
        op: 1,
        boosts: 0,
        value: 0.0,
        top: 0.0,
    }];
    let hat = ItemDef {
        item_type: item_type::HAT,
        gear: Some(Gear {
            level_requirement: 0,
            upgrades: 0,
            level: 0,
            rolls,
            effects: String::new(),
        }),
        name_key: "$prefabs_loot_hat_zq_name".into(),
        ..ItemDef::new("equipment/zq_hat")
    };
    let content = (*content()).clone().with_prefabs(prefabs);
    let items = ItemCatalog::from_items(vec![hat]);
    Arc::new(content.with_abilities(uses).with_items(items))
}

/// [`harness`] over `store` with `content`: troved started anew on the same database.
fn harness_with(store: Store, content: Arc<trove_world::WorldContent>) -> Harness {
    let flat = flat_worlds(&content.blocks);
    let blocks = content.blocks.clone();
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        if spec.kind == WorldKind::Adventure
            && let Some(world) = spec.tier
        {
            let ground = ground(world);
            let spawn = ground.spawn_column();
            let set = ColumnSet::adventure(ground, [spawn])?;
            setup.generator = Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?);
        }
        Ok(setup)
    });
    Harness::with_options(store, content, factory, options())
}

fn step(t: &mut Harness, at: [f32; 3]) {
    t.registry
        .move_player(
            SessionId(1),
            Position::new(at[0], at[1], at[2]),
            Rotation::default(),
            [0.0; 3],
        )
        .unwrap();
}

fn everyone(_: trove_world::EntityId) -> bool {
    true
}

#[test]
fn a_boss_falls_leaving_its_chest_and_portal_and_a_dungeon_sleeps() {
    let (removal, sleep_after) = (
        tuning().dungeons.break_removal,
        tuning().dungeons.sleep_after,
    );
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let tier_world = TierWorld::of_row(&row).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let (_, dungeon) = ground(tier_world).mapped_dungeons().remove(0);
    let spots = dungeon.spots();
    let (_, boss_at) = spots.iter().find(|(s, _)| *s == Spot::Boss).unwrap();
    let start = Instant::now();
    // Far from it: nothing of it wakes (the open ground's mobs may come).
    assert!(!to(&t.registry.tick(start), 1).iter().any(|event| matches!(
        event,
        WorldEvent::MobSpawned(view) if view.kind.starts_with("boss_")
    )));
    // Beside the boss's spot: the boss and two mobs, activated a moment later.
    let here = stand(*boss_at);
    step(&mut t, [here[0] + 1.5, here[1], here[2]]);
    let woke = to(&t.registry.tick(start + Duration::from_secs(1)), 1);
    // The dungeon's own mobs, not the open ground's (trove_world::spawner), which stand farther.
    let in_dungeon = |at: [f32; 3]| {
        let [dx, dz] = [at[0] - here[0], at[2] - here[2]];
        (dx * dx + dz * dz).sqrt() < 12.0
    };
    let born: Vec<_> = woke
        .iter()
        .filter_map(|event| match event {
            WorldEvent::MobSpawned(view) if in_dungeon(view.position) => Some(view.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(born.len(), 3, "{woke:?}");
    let boss = born
        .iter()
        .find(|view| view.kind.starts_with("boss_"))
        .unwrap()
        .clone();
    let data = trove_world::data::Data::builtin();
    assert!(
        Biome::ALL
            .iter()
            .any(|&b| data.mob(data.biome(b).boss).name == boss.kind)
    );
    // The tier's boss: twelve times the health of a mob of its level, four times level 0's.
    assert_eq!(boss.max_health, 1_100.0 * 4.0 * 12.0);
    let later = to(&t.registry.tick(start + Duration::from_millis(1_100)), 1);
    let activated = later
        .iter()
        .filter(|event| {
            matches!(event, WorldEvent::MobActivated { mob } if born.iter().any(|view| view.entity == *mob))
        })
        .count();
    assert_eq!(activated, 3);
    // Struck down.
    let mut now = start + Duration::from_millis(1_200);
    let mut fell = false;
    for _ in 0..5_000 {
        let outcome = t
            .registry
            .strike(SessionId(1), Strike::Ability, None, now, &everyone)
            .unwrap();
        let told = to(&outcome.events, 1);
        fell = told.iter().any(|event| {
            matches!(event, WorldEvent::MobHit { mob, died: true, .. } if *mob == boss.entity)
        });
        if fell {
            // A boss's kill in an Adept world: ten kills' experience, twice a Novice kill's.
            let gained: u32 = told
                .iter()
                .filter_map(|event| match event {
                    WorldEvent::ExperienceGained { amount, .. } => Some(*amount),
                    _ => None,
                })
                .sum();
            assert!(gained >= tuning().xp.kill * 10 * 2, "{gained}");
        }
        if fell {
            break;
        }
        now += Duration::from_millis(10);
    }
    assert!(fell, "the boss died");
    // The chest where it fell, the portal at the completion spot: the world ticks every 40 ms,
    // and the boss goes 80 ms after its death, before the dungeons are looked at again.
    let mut cleared = Vec::new();
    for step in 1..=25 {
        cleared.extend(to(
            &t.registry.tick(now + Duration::from_millis(40 * step)),
            1,
        ));
    }
    let props: Vec<(Prop, [f32; 3])> = cleared
        .iter()
        .filter_map(|event| match event {
            WorldEvent::PropSpawned { prop, position, .. } => Some((*prop, *position)),
            _ => None,
        })
        .collect();
    assert_eq!(props.len(), 2, "{cleared:?}");
    // The world map's marks go again (its cleared dungeon marked).
    assert!(
        cleared
            .iter()
            .any(|event| matches!(event, WorldEvent::DungeonsCleared))
    );
    assert!(
        t.registry
            .instance(world)
            .unwrap()
            .dungeon_cleared(dungeon.origin)
    );
    assert!(matches!(props[0].0, Prop::Chest(_)));
    let (_, completion) = spots.iter().find(|(s, _)| *s == Spot::Completion).unwrap();
    assert_eq!(props[1], (Prop::Completion, stand(*completion)));
    // A player who comes now is shown them, and the dungeon's teleporter pair.
    let shown = t.registry.show_mobs(SessionId(1), now).unwrap();
    assert_eq!(
        to(&shown, 1)
            .iter()
            .filter(|event| matches!(event, WorldEvent::PropSpawned { .. }))
            .count(),
        4
    );
    // Each end of the pair takes a player beside the other.
    let ends: Vec<[f32; 3]> = spots
        .iter()
        .filter(|(s, _)| *s == Spot::Teleporter)
        .map(|&(_, at)| stand(at))
        .collect();
    assert_eq!(ends.len(), 2);
    step(&mut t, [ends[0][0] + 0.5, ends[0][1], ends[0][2]]);
    let to_other = t.registry.portal_use(SessionId(1), None).unwrap();
    assert!(
        (to_other[0] - (ends[1][0] + 1.5)).abs() < 1e-3 && (to_other[2] - ends[1][2]).abs() < 1e-3
    );
    // The chest stands with its health; the portal takes a player near it to the dungeon's start
    // (no exit spot here: above its root's plug), and does nothing for one away from it.
    let chest_at = props[0].1;
    assert!(cleared.iter().any(|event| matches!(
        event,
        // The stand-in prefab's MaxHealth.
        WorldEvent::PropSpawned { prop: Prop::Chest(_), health, .. } if *health == 3
    )));
    let start_cell = start_of(&dungeon);
    assert_eq!(
        start_cell,
        stand([dungeon.origin[0], dungeon.origin[1] + 1, dungeon.origin[2]])
    );
    step(&mut t, [here[0] + 60.0, here[1], here[2]]);
    assert_eq!(t.registry.portal_use(SessionId(1), None), None);
    let portal_at = props[1].1;
    step(&mut t, [portal_at[0] + 1.0, portal_at[1], portal_at[2]]);
    assert_eq!(t.registry.portal_use(SessionId(1), None), Some(start_cell));
    // Three hits break the chest, whatever their damage; it goes a moment later.
    step(&mut t, [chest_at[0] + 0.5, chest_at[1], chest_at[2]]);
    let mut left = Vec::new();
    for hit in 0..4 {
        let at = now + Duration::from_millis(1_100 + 500 * hit);
        let outcome = t
            .registry
            .strike(
                SessionId(1),
                Strike::Swing { yaw: None },
                None,
                at,
                &everyone,
            )
            .unwrap();
        left.extend(
            to(&outcome.events, 1)
                .iter()
                .filter_map(|event| match event {
                    WorldEvent::PropHit { health_after, .. } => Some(*health_after),
                    _ => None,
                }),
        );
    }
    assert_eq!(left, [2, 1, 0], "the fourth strike finds no chest");
    let broke = now + Duration::from_millis(2_100);
    let gone = to(&t.registry.tick(broke + removal), 1);
    assert!(gone.iter().any(|event| matches!(
        event,
        WorldEvent::PropRemoved { position, .. } if *position == chest_at
    )));
    let shown = t.registry.show_mobs(SessionId(1), broke).unwrap();
    assert_eq!(
        to(&shown, 1)
            .iter()
            .filter(|event| matches!(event, WorldEvent::PropSpawned { .. }))
            .count(),
        3,
        "the portal and the teleporters"
    );
    let now = broke + Duration::from_millis(200);
    // Far away for long enough: its mobs and props go.
    step(&mut t, [here[0] + 400.0, here[1] + 40.0, here[2] + 400.0]);
    let away = now + Duration::from_secs(2);
    t.registry.tick(away);
    let slept = to(
        &t.registry.tick(away + sleep_after + Duration::from_secs(1)),
        1,
    );
    let removed = slept
        .iter()
        .filter(|event| matches!(event, WorldEvent::PropRemoved { .. }))
        .count();
    assert_eq!(removed, 3, "the portal and the teleporters: {slept:?}");
    // Back again: its mobs, not its boss.
    step(&mut t, [here[0] + 1.5, here[1], here[2]]);
    let again = to(
        &t.registry.tick(away + sleep_after + Duration::from_secs(3)),
        1,
    );
    let kinds: Vec<String> = again
        .iter()
        .filter_map(|event| match event {
            WorldEvent::MobSpawned(view) if in_dungeon(view.position) => Some(view.kind.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(kinds.len(), 2, "{again:?}");
    assert!(kinds.iter().all(|kind| !kind.starts_with("boss_")));
}

/// A blow that fells whatever it reaches.
const BLOW: DamageInfo = DamageInfo {
    flat: 100_000,
    damage_type: 0,
    ..DamageInfo::DEFAULT
};

/// Alice (session 1) in an Adept world of [`content_for_shots`], her bullets at their shooter's
/// speed, after her blows felled its dungeon's boss: the world, her entity, the chest the boss
/// left and where, and when it came.
fn chest_world() -> (Harness, WorldId, EntityId, (EntityId, [f32; 3]), Instant) {
    let mut t = harness_with(Store::open_in_memory().unwrap(), content_for_shots());
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let mut seed = PlayerSeed::new(t.account("Alice"));
    // Its bullets at their shooter's speed.
    seed.base_stats[27] = 1.0;
    let joined = t.registry.join(&mut t.store, world, SessionId(1), seed);
    let shooter = joined_entity(&joined.unwrap(), 1);
    let (_, dungeon) = ground(TierWorld::of_row(&row).unwrap())
        .mapped_dungeons()
        .remove(0);
    let spots = dungeon.spots();
    let (_, boss_at) = spots.iter().find(|(s, _)| *s == Spot::Boss).unwrap();
    let here = stand(*boss_at);
    step(&mut t, [here[0] + 1.5, here[1], here[2]]);
    // The dungeon wakes, its boss falls to her blows, and its chest comes.
    let start = Instant::now();
    t.registry.tick(start);
    let (mut now, mut chest) = (start, None);
    while chest.is_none() {
        now += Duration::from_millis(40);
        assert!(now < start + Duration::from_secs(5), "no chest");
        t.registry
            .strike(SessionId(1), Strike::Ability, Some(&BLOW), now, &everyone)
            .unwrap();
        chest = to(&t.registry.tick(now), 1)
            .into_iter()
            .find_map(|event| match event {
                WorldEvent::PropSpawned {
                    entity,
                    prop: Prop::Chest(_),
                    position,
                    ..
                } => Some((entity, position)),
                _ => None,
            });
    }
    (t, world, shooter, chest.unwrap(), now)
}

#[test]
fn a_chest_breaks_at_its_third_hit_by_a_strike_and_by_an_engine_bullet() {
    use trove_world::{
        HitKind, abilities::AbilityInput, ability_entities::ShotHit, combat::SHOT_RADIUS,
    };
    let (mut t, _, shooter, (chest, at), now) = chest_world();
    let hits = |events: &[WorldEvent]| -> Vec<(HitKind, u8)> {
        let hit = |event: &WorldEvent| match event {
            WorldEvent::PropHit {
                entity,
                kind,
                health_after,
                ..
            } if *entity == chest => Some((*kind, *health_after)),
            _ => None,
        };
        events.iter().filter_map(hit).collect()
    };
    let shot_from = |x: f32| Strike::Shot {
        origin: [x, at[1] + 1.0, at[2]],
        direction: [1.0, 0.0, 0.0],
    };
    let strike = |t: &mut Harness, kind: Strike, damage: Option<&DamageInfo>, ms: u64| {
        let now = now + Duration::from_millis(ms);
        let outcome = t
            .registry
            .strike(SessionId(1), kind, damage, now, &everyone);
        to(&outcome.unwrap().events, 1)
    };
    fn place(events: &[WorldEvent], wanted: impl Fn(&WorldEvent) -> bool) -> usize {
        let found = events.iter().position(wanted);
        found.unwrap_or_else(|| panic!("{events:?}"))
    }
    // 1. A mob on the line before the chest: the shot meets it and reaches no chest.
    step(&mut t, [at[0] - 4.5, at[1], at[2]]);
    let foe = mob("fae", 10_000.0);
    let spawned = t.registry.spawn_mobs(SessionId(1), foe, 1, now).unwrap();
    let foe = spawned.mobs[0].clone();
    assert!(foe.position[0] < at[0] && (foe.position[2] - at[2]).abs() < SHOT_RADIUS);
    let first = strike(&mut t, shot_from(at[0] - 4.5), None, 100);
    assert!(first.iter().any(|event| matches!(
        event, WorldEvent::MobHit { mob, .. } if *mob == foe.entity
    )));
    // 2. A swing reaches the mob and the chest: the mob, its experience, then the chest.
    step(&mut t, [at[0] - 2.5, at[1], at[2]]);
    let yaw = Some(std::f32::consts::FRAC_PI_2);
    let second = strike(&mut t, Strike::Swing { yaw }, Some(&BLOW), 200);
    let died = place(&second, |event| {
        matches!(event, WorldEvent::MobHit { died: true, .. })
    });
    let gained = place(&second, |event| {
        matches!(event, WorldEvent::ExperienceGained { .. })
    });
    let struck = place(&second, |event| matches!(event, WorldEvent::PropHit { .. }));
    assert!(died < gained && gained < struck, "{second:?}");
    // 3. The mob dead, a shot along the same line reaches the chest.
    let third = strike(&mut t, shot_from(at[0] - 2.5), None, 300);
    // 4. The engine's bullet from the same spot: its first sweep stops just short of the chest,
    // so the first tick breaks it and that tick's drain drops its loot.
    let begin = AbilityInput::Begin {
        item: 77,
        counter: 1,
        path: SHOOTER.into(),
        hit: ShotHit::Full,
    };
    let fired = AbilityInput::Shot {
        counter: 1,
        origin: [at[0] - 2.5, at[1] + 1.0, at[2]],
        direction: [2.5, -0.5, 0.0],
    };
    let mut input = Vec::new();
    for (ms, given) in [(400, begin), (410, fired)] {
        let now = now + Duration::from_millis(ms);
        input.extend(to(&t.registry.ability_input(SessionId(1), given, now), 1));
    }
    let mut ticks = Vec::new();
    for ms in (440..=800).step_by(40) {
        ticks.extend(to(&t.registry.tick(now + Duration::from_millis(ms)), 1));
    }
    let made = [&first, &second, &third, &input, &ticks].map(|events| hits(events));
    let (swing, shot) = (HitKind::Swing, HitKind::Shot);
    let wanted = [
        vec![],
        vec![(swing, 2)],
        vec![(shot, 1)],
        vec![],
        vec![(shot, 0)],
    ];
    assert_eq!(made, wanted, "{input:?} {ticks:?}");
    let mob_hit = |event: &WorldEvent| matches!(event, WorldEvent::MobHit { .. });
    assert!(!input.iter().chain(&ticks).any(mob_hit));
    let broke = place(
        &ticks,
        |event| matches!(event, WorldEvent::PropHit { attacker, .. } if *attacker == shooter),
    );
    let dropped = place(
        &ticks,
        |event| matches!(event, WorldEvent::LootSpawned(cube) if cube.owner == shooter),
    );
    let removed = place(
        &ticks,
        |event| matches!(event, WorldEvent::PropRemoved { entity, position } if *entity == chest && *position == at),
    );
    assert!(broke < dropped && dropped < removed, "{ticks:?}");
}

#[test]
fn in_a_pvp_world_a_hit_lands_on_the_mobs_then_the_players_then_the_chest_one_of_its_3() {
    use trove_world::{abilities::AbilityInput, ability_entities::ShotHit};
    let (mut t, world, alice, (chest, at), now) = chest_world();
    let later = |ms| now + Duration::from_millis(ms);
    // PvP on; Bob beside the chest, off the line from Alice to it, and a fae on that line
    // (tuning.yaml's first `admin_spawn` offset, [3, 0, 0], puts it 3 blocks toward the chest).
    t.registry
        .set_pvp(&mut t.store, server(), world, true, None)
        .unwrap();
    let bob = PlayerSeed::new(t.account("Bob"));
    t.registry
        .join(&mut t.store, world, SessionId(2), bob)
        .unwrap();
    let beside = Position::new(at[0] - 1.0, at[1], at[2] + 1.5);
    t.registry
        .move_player(SessionId(2), beside, Rotation::default(), [0.0; 3])
        .unwrap();
    step(&mut t, [at[0] - 4.5, at[1], at[2]]);
    let fae = mob("fae", 10_000.0);
    t.registry.spawn_mobs(SessionId(1), fae, 1, now).unwrap();
    // What Alice's hits land on, in order; the chest with its hits left.
    let landed = |events: Vec<WorldEvent>| {
        let mut on: Vec<String> = events
            .into_iter()
            .filter_map(|event| match event {
                WorldEvent::MobHit { attacker, .. } if attacker == alice => Some("mob".into()),
                WorldEvent::PlayerHurt { attacker, .. } if attacker == alice => {
                    Some("player".into())
                }
                WorldEvent::PropHit {
                    entity,
                    health_after,
                    ..
                } if entity == chest => Some(format!("chest {health_after}")),
                _ => None,
            })
            .collect();
        on.dedup();
        on
    };
    // 1. Her bullet meets the fae, its area takes Bob and the chest after it, and the engine's hit
    // takes 1 of the chest's 3.
    let begin = AbilityInput::Begin {
        item: 77,
        counter: 1,
        path: AREA_SHOOTER.into(),
        hit: ShotHit::Full,
    };
    let fired = AbilityInput::Shot {
        counter: 1,
        origin: [at[0] - 4.5, at[1] + 1.0, at[2]],
        direction: [1.0, 0.0, 0.0],
    };
    let mut shot = Vec::new();
    for (ms, input) in [(0, begin), (10, fired)] {
        let told = t.registry.ability_input(SessionId(1), input, later(ms));
        shot.extend(to(&told, 1));
    }
    for ms in (40..=200).step_by(40) {
        shot.extend(to(&t.registry.tick(later(ms)), 1));
    }
    assert_eq!(landed(shot), ["mob", "player", "chest 2"]);
    // 2. Her ability reaches the three: the fae, then Bob, then the chest.
    let poke = DamageInfo {
        flat: 100,
        damage_type: 0,
        ..DamageInfo::DEFAULT
    };
    let struck = t
        .registry
        .strike(
            SessionId(1),
            Strike::Ability,
            Some(&poke),
            later(240),
            &everyone,
        )
        .unwrap();
    assert_eq!(landed(to(&struck.events, 1)), ["mob", "player", "chest 1"]);
}

#[test]
fn an_adventure_world_tells_its_player_what_it_has_seen() {
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.tier_world(&mut t.store, adept).unwrap();
    let alice = t.account("Alice");
    let joined = t
        .registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let seen = |events: &[WorldEvent]| -> Vec<trove_world::explored::Region> {
        events
            .iter()
            .filter_map(|event| match event {
                WorldEvent::Explored { regions } => Some(regions.clone()),
                _ => None,
            })
            .flatten()
            .collect()
    };
    let first = seen(&to(&joined, 1));
    assert!(
        !first.is_empty(),
        "the cells around its spawn, at its entry"
    );
    let spawn = t
        .registry
        .instance(world)
        .unwrap()
        .player(SessionId(1))
        .unwrap()
        .position;
    let mut known = trove_world::explored::Explored::default();
    known.reveal(spawn.to_array());
    assert_eq!(first, known.regions());
    // Standing still tells nothing; going 600 blocks tells the regions it saw anew.
    let moved = t
        .registry
        .move_player(SessionId(1), spawn, Rotation::default(), [0.0; 3])
        .unwrap();
    assert!(seen(&to(&moved, 1)).is_empty());
    let far = Position::new(spawn.x + 600.0, spawn.y, spawn.z);
    let moved = t
        .registry
        .move_player(SessionId(1), far, Rotation::default(), [0.0; 3])
        .unwrap();
    let next = seen(&to(&moved, 1));
    assert!(!next.is_empty());
    // It leaves and comes back: what it saw comes back with it, both places.
    t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    let again = t
        .registry
        .join(&mut t.store, world, SessionId(2), PlayerSeed::new(alice))
        .unwrap();
    let back = seen(&to(&again, 2));
    known.reveal(far.to_array());
    assert_eq!(back, known.regions());
    // The hub's players get none.
    let bob = t.account("Bob");
    let hub = t
        .registry
        .join_hub(&mut t.store, SessionId(3), PlayerSeed::new(bob))
        .unwrap();
    assert!(seen(&to(&hub, 3)).is_empty());
}

#[test]
fn attacks_wear_an_adventure_worlds_ground() {
    use trove_world::attack::AttackReach;
    use trove_world::wear::BlockTool;
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.tier_world(&mut t.store, adept).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let spawn = t
        .registry
        .instance(world)
        .unwrap()
        .player(SessionId(1))
        .unwrap()
        .position;
    let instance = t.registry.instance(world).unwrap();
    let below = trove_world::BlockPos::new(
        spawn.x.floor() as i32,
        spawn.y.floor() as i32 - 1,
        spawn.z.floor() as i32,
    );
    eprintln!(
        "spawn {spawn:?} below {:?} cell {:?} block {:?}",
        below,
        instance.cell_at(below, false),
        instance.block_at(below)
    );
    let tool = BlockTool {
        power: 200,
        damage: 100,
        damage_type: 0,
    };
    let hits = t
        .registry
        .attack_blocks(SessionId(1), AttackReach::Around, tool, Instant::now())
        .unwrap();
    assert!(!hits.events.is_empty(), "the ground under it wears");
}

/// The residents the ticks from `start` wake, one check apart, for `checks` checks: the views of
/// the open ground's mobs, and how many of those listed in `watched` went back to sleep.
fn residents_over(
    t: &mut Harness,
    start: Instant,
    checks: u32,
    watched: &[MobView],
) -> (Vec<MobView>, usize) {
    let spawn_check = tuning().spawner.check;
    let mut born = Vec::new();
    let mut slept = 0;
    for check in 0..checks {
        for event in to(&t.registry.tick(start + spawn_check * check), 1) {
            match event {
                WorldEvent::MobSpawned(view) if all_kinds().contains(view.kind.as_str()) => {
                    born.push(view);
                }
                WorldEvent::MobRemoved { mob, .. }
                    if watched.iter().any(|view| view.entity == mob) =>
                {
                    slept += 1;
                }
                _ => {}
            }
        }
    }
    (born, slept)
}

#[test]
fn each_column_gets_its_residents_once_and_they_sleep_and_wake_as_themselves() {
    use trove_world::spawner::SPAWN_CLEAR;
    let spawner = tuning().spawner;
    let (spawn_check, sleep_after) = (spawner.check, spawner.sleep_after);
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.tier_world(&mut t.store, adept).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let spawn = t
        .registry
        .instance(world)
        .unwrap()
        .player(SessionId(1))
        .unwrap()
        .position;
    let start = Instant::now();
    let (born, _) = residents_over(&mut t, start, 2, &[]);
    assert!(!born.is_empty(), "the ground round the spawn has residents");
    for view in &born {
        let [dx, dz] = [view.position[0] - spawn.x, view.position[2] - spawn.z];
        let away = (dx * dx + dz * dz).sqrt();
        assert!(away <= spawner.wake_radius + 1.0, "{view:?}");
        assert!(
            away >= SPAWN_CLEAR - 1.0,
            "the spawn's ring stays clear: {view:?}"
        );
    }
    // Standing still, nothing new comes: the columns are populated and their residents awake.
    let (again, _) = residents_over(&mut t, start + spawn_check * 2, 5, &[]);
    assert!(again.is_empty(), "{again:?}");
    // Far away, those left behind go to sleep, and the residents there wake.
    let far = Position::new(spawn.x + 400.0, spawn.y, spawn.z);
    t.registry
        .move_player(SessionId(1), far, Rotation::default(), [0.0; 3])
        .unwrap();
    let later = start + spawn_check * 7;
    let (_, slept) = residents_over(&mut t, later, 2, &born);
    assert_eq!(slept, 0, "not before sleep_after");
    let (_, slept) = residents_over(&mut t, later + sleep_after + spawn_check, 2, &born);
    assert_eq!(slept, born.len());
    // Back at the spawn, the same residents wake at their homes, and no others.
    t.registry
        .move_player(SessionId(1), spawn, Rotation::default(), [0.0; 3])
        .unwrap();
    let back = later + sleep_after * 3;
    let (woke, _) = residents_over(&mut t, back, 3, &[]);
    assert_eq!(homes(&woke), homes(&born));
    assert!(
        woke.iter()
            .all(|view| born.iter().all(|first| first.entity != view.entity))
    );
}

/// Alice stands on `victim` in `world` from `now` and strikes until it dies; the time after.
fn kill(t: &mut Harness, world: WorldId, victim: &MobView, mut now: Instant) -> Instant {
    let on = Position::new(victim.position[0], victim.position[1], victim.position[2]);
    t.registry
        .move_player(SessionId(1), on, Rotation::default(), [0.0; 3])
        .unwrap();
    let everyone = |_| true;
    let died = (0..40).any(|_| {
        t.registry
            .strike(SessionId(1), Strike::Ability, None, now, &everyone)
            .unwrap();
        now += Duration::from_millis(100);
        t.registry.tick(now);
        t.registry
            .instance(world)
            .unwrap()
            .mob(victim.entity)
            .is_none()
    });
    assert!(died, "no kill within forty strikes");
    now
}

/// The home and kind of each of `views`, sorted.
fn homes(views: &[MobView]) -> Vec<([i32; 3], String)> {
    let mut homes: Vec<([i32; 3], String)> = views
        .iter()
        .map(|view| (view.home, view.kind.clone()))
        .collect();
    homes.sort();
    homes
}

#[test]
fn a_killed_resident_never_comes_back() {
    let (spawn_check, sleep_after) = (tuning().spawner.check, tuning().spawner.sleep_after);
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.tier_world(&mut t.store, adept).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let spawn = t
        .registry
        .instance(world)
        .unwrap()
        .player(SessionId(1))
        .unwrap()
        .position;
    let start = Instant::now();
    let (born, _) = residents_over(&mut t, start, 2, &[]);
    let victim = born.first().expect("a resident").clone();
    let now = kill(&mut t, world, &victim, start + spawn_check * 2);
    // Away until the others sleep, then back: the others wake, the killed one does not.
    let far = Position::new(spawn.x + 400.0, spawn.y, spawn.z);
    t.registry
        .move_player(SessionId(1), far, Rotation::default(), [0.0; 3])
        .unwrap();
    let later = now + spawn_check;
    residents_over(&mut t, later, 2, &[]);
    residents_over(&mut t, later + sleep_after + spawn_check, 2, &[]);
    t.registry
        .move_player(SessionId(1), spawn, Rotation::default(), [0.0; 3])
        .unwrap();
    let (woke, _) = residents_over(&mut t, later + sleep_after * 3, 3, &[]);
    assert_eq!(woke.len(), born.len() - 1, "{woke:?}");
    assert!(
        !woke
            .iter()
            .any(|view| view.home == victim.home && view.kind == victim.kind)
    );
}

#[test]
fn a_killed_resident_stays_dead_across_a_restart_until_the_world_is_made_anew() {
    let spawn_check = tuning().spawner.check;
    let adept = ZoneLevel::new(1).unwrap();
    let mut t = harness();
    let world = t.registry.tier_world(&mut t.store, adept).unwrap();
    let alice = t.account("Alice");
    let enter = |t: &mut Harness| {
        t.registry
            .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
            .unwrap();
    };
    enter(&mut t);
    let start = Instant::now();
    let (born, _) = residents_over(&mut t, start, 2, &[]);
    let victim = born.first().expect("a resident").clone();
    let now = kill(&mut t, world, &victim, start + spawn_check * 2);
    // troved's timer writes the kill; then troved stops.
    t.registry.flush_due(&mut t.store, now).unwrap();
    assert_eq!(
        t.store.worlds().dead_residents(world).unwrap(),
        [victim.home]
    );
    t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    t.registry.flush_all(&mut t.store).unwrap();
    let store = std::mem::replace(&mut t.store, Store::open_in_memory().unwrap());
    drop(t);

    // Started anew on the same database: the same residents but the killed one.
    let mut t = harness_with(store, content_with_chest());
    assert_eq!(t.registry.tier_world(&mut t.store, adept).unwrap(), world);
    enter(&mut t);
    let (woke, _) = residents_over(&mut t, Instant::now(), 2, &[]);
    let mut alive = homes(&born);
    alive.retain(|(home, _)| *home != victim.home);
    assert_eq!(homes(&woke), alive);

    // Made anew from the same seed, the world's columns populate anew, the killed one too.
    let seed = t.store.worlds().get(world).unwrap().unwrap().seed.unwrap();
    t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    t.registry
        .admin_regenerate(&mut t.store, admin(), world, u32::try_from(seed).unwrap())
        .unwrap();
    assert!(t.store.worlds().dead_residents(world).unwrap().is_empty());
    enter(&mut t);
    let (again, _) = residents_over(&mut t, Instant::now(), 2, &[]);
    assert_eq!(homes(&again), homes(&born));
}

#[test]
fn a_world_reset_brings_the_killed_residents_back() {
    let (spawn_check, sleep_after) = (tuning().spawner.check, tuning().spawner.sleep_after);
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.tier_world(&mut t.store, adept).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let spawn = t
        .registry
        .instance(world)
        .unwrap()
        .player(SessionId(1))
        .unwrap()
        .position;
    let start = Instant::now();
    let (born, _) = residents_over(&mut t, start, 2, &[]);
    let first = born.first().expect("a resident").clone();
    let now = kill(&mut t, world, &first, start + spawn_check * 2);
    t.registry.flush_due(&mut t.store, now).unwrap();
    // A second kill, not yet written when the reset comes.
    let second = born.get(1).expect("two residents").clone();
    let now = kill(&mut t, world, &second, now);
    t.registry
        .admin_reset(&mut t.store, admin(), world)
        .unwrap();
    t.registry.flush_all(&mut t.store).unwrap();
    assert!(t.store.worlds().dead_residents(world).unwrap().is_empty());
    // Away until the others sleep, then back: every resident wakes, the killed ones too.
    let far = Position::new(spawn.x + 400.0, spawn.y, spawn.z);
    t.registry
        .move_player(SessionId(1), far, Rotation::default(), [0.0; 3])
        .unwrap();
    let later = now + spawn_check;
    residents_over(&mut t, later, 2, &[]);
    residents_over(&mut t, later + sleep_after + spawn_check, 2, &[]);
    t.registry
        .move_player(SessionId(1), spawn, Rotation::default(), [0.0; 3])
        .unwrap();
    let (woke, _) = residents_over(&mut t, later + sleep_after * 3, 3, &[]);
    assert_eq!(homes(&woke), homes(&born));
}

#[test]
fn a_player_in_a_cave_wakes_the_residents_of_the_ground_above_and_none_lives_in_the_cave() {
    let spawn_check = tuning().spawner.check;
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let ground = ground(TierWorld::of_row(&row).unwrap());
    // A cave open to the sky near the spawn, and a floor well under its ground.
    let cave = (-400..400)
        .step_by(3)
        .flat_map(|x| (-400..400).step_by(3).map(move |z| (x, z)))
        .find_map(|(x, z)| {
            if !ground.open(x, z) {
                return None;
            }
            let top = ground.height(x, z);
            (0..top - 6)
                .rev()
                .find(|&y| {
                    ground.solid(x, y - 1, z)
                        && !ground.solid(x, y, z)
                        && !ground.solid(x, y + 1, z)
                })
                .map(|y| (x, y, z))
        });
    let Some((x, y, z)) = cave else {
        eprintln!("no open cave in the test world: skipped");
        return;
    };
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    #[allow(clippy::cast_precision_loss)]
    let floor = Position::new(x as f32 + 0.5, y as f32, z as f32 + 0.5);
    t.registry
        .move_player(SessionId(1), floor, Rotation::default(), [0.0; 3])
        .unwrap();
    let start = Instant::now();
    let mut born = Vec::new();
    for check in 0..20 {
        let now = start + spawn_check * check;
        born.extend(
            to(&t.registry.tick(now), 1)
                .into_iter()
                .filter_map(|event| match event {
                    WorldEvent::MobSpawned(view) if all_kinds().contains(view.kind.as_str()) => {
                        Some(view)
                    }
                    _ => None,
                }),
        );
    }
    // The residents near it, each on the ground's top, none down in the cave by it.
    assert!(!born.is_empty(), "{born:?}");
    for view in &born {
        let [bx, _, bz] = view.home;
        assert!(
            view.home[1] > ground.height(bx, bz),
            "on the ground's top: {view:?}"
        );
        assert!(view.home[1] > y + 4, "not in the cave: {view:?}");
    }
}
