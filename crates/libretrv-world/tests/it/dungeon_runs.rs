//! A dungeon comes alive (`libretrv_world::dungeon_runs`): a player near wakes its boss and mobs, the
//! boss's death leaves a chest and its quest portals, and a dungeon nobody is near sleeps, keeping
//! its portals; a cleared one wakes without its boss. Made-up kits.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::blueprint::BoundingBox;
use libretrv_content::dungeon::{Joint, Kit, KitKind, KitPiece, PieceCell, PieceCells, PieceShape};
use libretrv_content::tables::DamageInfo;
use libretrv_store::{Store, WorldId, WorldKind};
use libretrv_world::dungeon_runs::{Prop, stand};
use libretrv_world::dungeons::{KitClass, Kits, MemoryPieces, Spot};
use libretrv_world::stream::StreamSettings;
use libretrv_world::worlds::{Biome, TierWorld, ZoneLevel};
use libretrv_world::{
    AdventureGround, ColumnSet, ColumnTerrain, EntityId, PlayerSeed, Position, Rotation, SessionId,
    ShellTemplate, Strike, WorldEvent, WorldFactory, WorldSpec, mobs::MobView,
};

use crate::common::*;

/// The names of every biome's open-ground mobs.
fn all_kinds() -> std::collections::BTreeSet<&'static str> {
    let data = libretrv_world::data::Data::builtin();
    let open = Biome::ALL
        .into_iter()
        .flat_map(|b| data.biome(b).open_ground.iter().copied());
    let laid = open.chain(data.spawn_layers().mobs());
    laid.map(|id| data.mob(id).name.as_str()).collect()
}

/// The room's traps, by its edges, with their voxels' data, value and quarter turn (bits 27 and
/// 28): a blue line turret, a spike, a barricade, a red mortar, a falling trap over the spike turned
/// to +x, a red line turret turned to -z and a blue mortar.
const TRAPS: [([i32; 3], u16, u32); 7] = [
    ([8, 1, 8], 152, 0),
    ([0, 1, 8], 150, 0),
    ([0, 1, 7], 157, 0),
    ([8, 1, 0], 155, 1),
    ([0, 3, 8], 156, 1 << 27),
    ([5, 1, 8], 152, 1 | 2 << 27),
    ([6, 1, 0], 155, 0),
];

/// The room's vanishing block, by its west wall, with no record.
const VANISHING: [i32; 3] = [0, 1, 4];

/// A one-room lair in every biome: a 9 × 9 floor, its boss in the middle, two mobs, two
/// teleporters and its quest portals' spots around it, its [`TRAPS`] with bare records and its
/// [`VANISHING`].
fn kits() -> Kits {
    kits_of(KitKind::Lair)
}

/// [`kits`]' room as a large dungeon.
fn large_kits() -> Kits {
    kits_of(KitKind::Dungeon)
}

/// [`large_kits`]' room with a lesser boss's spot (tag 3) in its corner, 4 blocks from its boss's.
fn large_kits_with_lesser() -> Kits {
    kits_tagged(KitKind::Dungeon, &[(3, [1, 1, 7])])
}

/// [`kits`]' room as a kit of type `kind`.
fn kits_of(kind: KitKind) -> Kits {
    kits_tagged(kind, &[])
}

/// [`kits_of`] with the tags `extra` too.
fn kits_tagged(kind: KitKind, extra: &[(u8, [i32; 3])]) -> Kits {
    kits_called("room", kind, extra)
}

/// [`kits_tagged`]'s room under the kit name `name`.
fn kits_called(name: &str, kind: KitKind, extra: &[(u8, [i32; 3])]) -> Kits {
    let path = PathBuf::from("room.blueprint");
    let floor = (0..9)
        .flat_map(|x| (0..9).map(move |z| (x, z)))
        .filter(|&(x, z)| (x, z) != (0, 0))
        .map(|(x, z)| ([x, 0, z], 21, 0x30_4050));
    let cells = floor
        .chain(TRAPS)
        .chain([(VANISHING, 154, 0)])
        .map(|(pos, kind, data)| PieceCell { pos, kind, data });
    let mut source = MemoryPieces::new();
    source.insert(
        path.clone(),
        PieceCells {
            cells: cells.collect(),
            records: TRAPS.map(|(pos, ..)| (pos, vec![0x1E])).into(),
            ..PieceCells::default()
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
            tag(11, [6, 1, 3]),
            tag(7, [1, 1, 1]),
            tag(7, [7, 1, 1]),
        ]
        .into_iter()
        .chain(extra.iter().map(|&(number, pos)| tag(number, pos)))
        .collect(),
        bounds: BoundingBox {
            min: [0, 0, 0],
            max: [8, 1, 8],
        },
        collisions: Vec::new(),
        cells: 86,
    };
    let kit = Kit {
        name: name.into(),
        kind,
        pieces: vec![KitPiece {
            shape: Arc::new(shape),
            quantity: 1,
            weight: 1.0,
        }],
        bounds: None,
        skipped: Vec::new(),
        folder: String::new(),
        captured: false,
    };
    Kits::with_biomes(vec![(kit, Biome::ALL.to_vec())], Arc::new(source))
}

/// A run's room on its pad carries its traps' records in its columns, as an adventure world's
/// dungeon does: the client draws a trap, decoration or plant from its block entity.
#[test]
fn a_room_on_its_pad_carries_its_traps_records() {
    use libretrv_world::pads::{PAD, Pads};

    let kits = kits();
    let kit = Arc::clone(&kits.list()[0]);
    let layout = libretrv_world::dungeons::assemble(&kit, 0).unwrap();
    let pads = Pads::new([(kit, layout)], kits.source().as_ref()).unwrap();
    let mut bodies = Vec::new();
    for x in (0..PAD).step_by(16) {
        for z in (0..PAD).step_by(16) {
            let column = pads.column([x, z], &template()).unwrap();
            for k in 0..16 {
                let records = column.records(k).unwrap();
                bodies.extend(records.block_entities.into_iter().map(|record| record.body));
            }
        }
    }
    assert_eq!(bodies, vec![vec![0x1E]; TRAPS.len()]);
}

fn template() -> ShellTemplate {
    crate::worlds::template()
}

fn ground(world: TierWorld) -> AdventureGround {
    ground_of(world, kits())
}

fn ground_of(world: TierWorld, kits: Kits) -> AdventureGround {
    AdventureGround::new(world, template())
        .unwrap()
        .with_dungeons(kits)
}

/// A lair's chest, whatever its biome.
const LAIR_CHEST: Prop = Prop::Chest(Biome::Sea, KitClass::Lair);

/// A lair chest's 0x4E gear rule: 2 pieces for each player within 45 blocks (FACT, the install's
/// `chest_quest_standard_small`).
const LAIR_LOOT: libretrv_content::tables::LootSpec = libretrv_content::tables::LootSpec {
    count: 2.0,
    floor: 0,
    reach: 45.0,
};

/// A harness whose adventure worlds stand on their ground with the made-up kits.
fn harness() -> Harness {
    harness_with(Store::open_in_memory().unwrap(), content_with_chest())
}

/// The content with the chest's prefab as the install holds it: its MaxHealth, stat 2, 3 (FACT).
fn content_with_chest() -> Arc<libretrv_world::WorldContent> {
    let path = libretrv_world::data::Data::builtin().prop_prefab(LAIR_CHEST);
    let chest = libretrv_content::tables::Prefab {
        path: libretrv_content::tables::prefab_key(path),
        stats: Some(vec![0.0, 0.0, 3.0]),
        ..Default::default()
    };
    let prefabs = libretrv_content::tables::Prefabs::from_prefabs([chest]);
    Arc::new(Arc::unwrap_or_clone(content()).with_prefabs(prefabs))
}

const FIREBALL: &str = "abilities/environment/trap_fireball_bullet";

/// The content with the line turret's fireball as the install holds it: 22 % of its target's most
/// health, a spell (FACT).
fn content_with_fireball() -> Arc<libretrv_world::WorldContent> {
    use libretrv_content::tables::{Prefab, Prefabs, Projectile};
    let mut projectile = Projectile::default();
    projectile.hit.hit.health_share = 0.22;
    projectile.hit.hit.damage_type = 1;
    let fireball = Prefab {
        path: FIREBALL.into(),
        components: vec![0x2E, 0xAE],
        projectile: Some(Box::new(projectile)),
        gravity: Some(0.0),
        ..Default::default()
    };
    let prefabs = Prefabs::from_prefabs([fireball]);
    Arc::new(Arc::unwrap_or_clone(content()).with_prefabs(prefabs))
}

const SHOOTER: &str = "abilities/test/shooter";
/// [`SHOOTER`]'s twin, whose bullet also takes what stands within 3 blocks of what it meets.
const AREA_SHOOTER: &str = "abilities/test/area_shooter";

/// [`content_with_chest`]'s, its chest of `health` most health in a box of `size`, group 8 and
/// mask 209 (FACT, every dungeon chest's), with shooters whose bullets deal 100 and a loot hat to
/// drop.
fn content_for_shots(size: f32, health: f32) -> Arc<libretrv_world::WorldContent> {
    use libretrv_content::tables::*;
    let path = libretrv_world::data::Data::builtin().prop_prefab(LAIR_CHEST);
    let chest = Prefab {
        path: prefab_key(path),
        stats: Some(vec![0.0, 0.0, health]),
        loot: Some(LAIR_LOOT),
        rigid_body: Some(RigidBody {
            mask: 209,
            group: 8,
            aabb: Some([size; 3]),
            capsule: None,
            parts: Vec::new(),
        }),
        ..Default::default()
    };
    let mut projectile = Projectile::default();
    (projectile.hit.hit.flat, projectile.hit.hit.damage_type) = (100, 0);
    let bullet = Prefab {
        path: "abilities/test/bullet".into(),
        components: vec![0x2E, 0xAE],
        projectile: Some(Box::new(projectile)),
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
            bound: true,
        }),
        name_key: "$prefabs_loot_hat_zq_name".into(),
        equip: Some(Equip {
            slot_type: slot_type::HAT,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        ..ItemDef::new("equipment/zq_hat")
    };
    let content = Arc::unwrap_or_clone(content()).with_prefabs(prefabs);
    let items = ItemCatalog::from_items(vec![hat]);
    Arc::new(content.with_abilities(uses).with_items(items))
}

/// [`harness`] over `store` with `content`: trvd started anew on the same database.
fn harness_with(store: Store, content: Arc<libretrv_world::WorldContent>) -> Harness {
    harness_of(store, content, kits)
}

/// [`harness_with`], its adventure worlds' dungeons of `kits`.
fn harness_of(
    store: Store,
    content: Arc<libretrv_world::WorldContent>,
    kits: fn() -> Kits,
) -> Harness {
    harness_streamed(store, content, kits, None)
}

/// [`harness_of`], its adventure worlds' map columns streamed as `stream` says.
fn harness_streamed(
    store: Store,
    content: Arc<libretrv_world::WorldContent>,
    kits: fn() -> Kits,
    stream: Option<StreamSettings>,
) -> Harness {
    let flat = flat_worlds(&content.blocks);
    let blocks = content.blocks.clone();
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        if spec.kind == WorldKind::Adventure
            && let Some(world) = spec.tier
        {
            let ground = ground_of(world, kits());
            let spawn = ground.spawn_column();
            let set =
                ColumnSet::adventure(ground, [libretrv_world::column_origin(spawn[0], spawn[1])])?;
            setup.generator = Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?);
            setup.config.stream = stream;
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

fn everyone(_: libretrv_world::EntityId) -> bool {
    true
}

/// A large dungeon's boss in an Uber 9 world is born at 5.8 times the level's health and 1.2
/// times its stat 12, each with its mods' adds (affixed as every boss, gap-1-9 §6), and its
/// birth tells its physical, spell, stability and stat 12.
#[test]
fn a_large_dungeons_boss_in_an_uber_9_world_is_born_at_its_roles_share_of_the_level() {
    let mut t = harness_of(
        Store::open_in_memory().unwrap(),
        content_with_chest(),
        large_kits,
    );
    let uber_9 = ZoneLevel::new(12).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, uber_9).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let tier_world = TierWorld::of_row(&row).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let ground = ground_of(tier_world, large_kits());
    let (_, dungeon) = ground.mapped_dungeons().remove(0);
    assert_eq!(dungeon.class, KitClass::Large);
    let (_, boss_at) = dungeon
        .spots()
        .into_iter()
        .find(|(s, _)| *s == Spot::Boss)
        .unwrap();
    step(&mut t, stand(boss_at));
    let woke = to(&t.registry.tick(Instant::now() + Duration::from_secs(1)), 1);
    let boss = woke.iter().find_map(|event| match event {
        WorldEvent::MobSpawned(view) if view.home == boss_at => Some(view),
        _ => None,
    });
    let boss = boss.expect("the boss is born");
    let data = libretrv_world::data::Data::builtin();
    let level = data.mob_tier(uber_9);
    // Its mods, known by their entries in its spawn in draw order, add to its numbers as they
    // add to its seed's (MobSeed::modded).
    let (mut health, mut outgoing) = (level.health * 5.8, level.outgoing * 1.2);
    let mut shown = &boss.affixes[..];
    assert!(!shown.is_empty());
    while !shown.is_empty() {
        let row = (data.mob_tiers().mods().iter())
            .find(|row| {
                let held = shown.iter().map(|affix| &affix.entry);
                !row.entries.is_empty() && held.take(row.entries.len()).eq(&row.entries)
            })
            .expect("a mod's entries");
        if row.health_add != 0.0 {
            health = (health + level.health * row.health_add).round();
        }
        outgoing += level.outgoing * row.damage_add;
        shown = &shown[row.entries.len()..];
    }
    assert_eq!(boss.max_health, health);
    let told: std::collections::BTreeMap<usize, f32> = boss.told.iter().copied().collect();
    let wanted = [(0, 12.0), (1, 12.0), (6, 212.0), (12, outgoing)];
    assert_eq!(told, wanted.into());
}

/// A dungeon's boss, born without its quest's adds, which wait for its engage
/// (libretrv_world::kill_quests), falls leaving its quest portals and its chest, the portals each leading to the other; its teleporters lead to
/// each other; asleep, it keeps its portals, and wakes without its boss.
#[test]
fn a_boss_falls_leaving_its_chest_and_quest_portals_which_outlast_its_sleep() {
    let (removal, sleep_after) = (
        tuning().dungeons.break_removal,
        tuning().dungeons.sleep_after,
    );
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let tier_world = TierWorld::of_row(&row).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let ground = ground(tier_world);
    let (_, dungeon) = ground.mapped_dungeons().remove(0);
    let zone = ground
        .zone_at(dungeon.origin[0], dungeon.origin[2])
        .unwrap();
    let biome = ground.recipe().zones[zone].biome;
    let spots = dungeon.spots();
    let (_, boss_at) = spots.iter().find(|(s, _)| *s == Spot::Boss).unwrap();
    let start = Instant::now();
    // Far from it: nothing of it wakes (the open ground's mobs may come).
    assert!(!to(&t.registry.tick(start), 1).iter().any(|event| matches!(
        event,
        WorldEvent::MobSpawned(view) if view.home == *boss_at
    )));
    // Beside the boss's spot: the boss and two mobs, activated a moment later.
    let here = stand(*boss_at);
    step(&mut t, [here[0] + 1.5, here[1], here[2]]);
    let woke = to(&t.registry.tick(start + Duration::from_secs(1)), 1);
    // The dungeon's own mobs, not the open ground's (libretrv_world::spawner), which stand farther.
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
    let boss = born
        .iter()
        .find(|view| view.home == *boss_at)
        .unwrap()
        .clone();
    let data = libretrv_world::data::Data::builtin();
    assert_eq!(born.len(), 3, "{woke:?}");
    // Its biome's (biomes.yaml): a lair boss, and its mobs' and mini bosses'.
    let mobs = data.biome(biome);
    let names = |draw: &libretrv_world::data::MobDraw| -> Vec<String> {
        draw.mobs().map(|id| data.mob(id).name.clone()).collect()
    };
    assert!(names(&mobs.bosses).contains(&boss.kind), "{}", boss.kind);
    let others = [
        names(&mobs.dungeon_mobs),
        names(mobs.mini_bosses.or(&mobs.dungeon_mobs)),
    ];
    for view in born.iter().filter(|view| view.home != *boss_at) {
        assert!(
            others.iter().flatten().any(|name| *name == view.kind),
            "{}",
            view.kind
        );
    }
    // A lair's boss of the tier: 3.8 times an ordinary mob of its level (mob_tiers.yaml).
    assert_eq!(boss.max_health, data.mob_tier(adept).health * 3.8);
    let later = to(&t.registry.tick(start + Duration::from_millis(1_100)), 1);
    let activated = later
        .iter()
        .filter(|event| {
            matches!(event, WorldEvent::MobActivated { mob, .. } if born.iter().any(|view| view.entity == *mob))
        })
        .count();
    assert_eq!(activated, born.len());
    // Struck down.
    let mut now = start + Duration::from_millis(1_200);
    let (mut fell, mut cleared) = (false, Vec::new());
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
            cleared.extend(told.iter().cloned());
            // A lair boss's kill in an Adept world: a level-1 class counts Novice's kill.
            let xp = &tuning().xp;
            let boss = xp.slowed(f64::from(xp.kill[0]) * xp.boss.lair);
            let gained: u32 = told
                .iter()
                .filter_map(|event| match event {
                    WorldEvent::ExperienceGained { amount, .. } => Some(*amount),
                    _ => None,
                })
                .sum();
            assert!(gained >= boss, "{gained}");
        }
        if fell {
            break;
        }
        now += Duration::from_millis(10);
    }
    assert!(fell, "the boss died");
    // The chest where it fell, the quest portals at their spots, in its death's frame; the world
    // ticks every 40 ms, and the boss goes 80 ms after its death.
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
    assert_eq!(props.len(), 3, "{cleared:?}");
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
    assert!(matches!(props[2].0, Prop::Chest(_, KitClass::Lair)));
    let spot = |wanted| stand(spots.iter().find(|(s, _)| *s == wanted).unwrap().1);
    let (completion, outside) = (spot(Spot::Completion), spot(Spot::Exit));
    assert_eq!(
        props[..2],
        [(Prop::Completion, completion), (Prop::Outside, outside)]
    );
    // A player who comes now is shown them, and the dungeon's teleporters, which stood since she
    // came near.
    let shown_props = |t: &Harness, now| {
        let shown = t.registry.show_mobs(SessionId(1), now).unwrap();
        let props = to(&shown, 1).into_iter().filter_map(|event| match event {
            WorldEvent::PropSpawned { entity, prop, .. } => Some((entity, prop)),
            _ => None,
        });
        props.collect::<Vec<_>>()
    };
    assert_eq!(shown_props(&t, now).len(), 5);
    // Each teleporter takes a player to the other's place exactly.
    let ends: Vec<[f32; 3]> = spots
        .iter()
        .filter(|(s, _)| *s == Spot::Teleporter)
        .map(|&(_, at)| stand(at))
        .collect();
    assert_eq!(ends.len(), 2);
    for (from, to) in [(ends[0], ends[1]), (ends[1], ends[0])] {
        step(&mut t, [from[0] + 0.5, from[1], from[2]]);
        assert_eq!(t.registry.portal_use(SessionId(1), None), Some(to));
    }
    // The chest stands with its health; each quest portal takes a player near it to the other,
    // and does nothing for one away from it.
    let chest_at = props[2].1;
    assert!(cleared.iter().any(|event| matches!(
        event,
        // The stand-in prefab's MaxHealth.
        WorldEvent::PropSpawned { prop: Prop::Chest(..), health, .. } if *health == 3
    )));
    step(&mut t, [here[0] + 60.0, here[1], here[2]]);
    assert_eq!(t.registry.portal_use(SessionId(1), None), None);
    for (from, to) in [(completion, outside), (outside, completion)] {
        step(&mut t, [from[0], from[1], from[2] + 1.0]);
        assert_eq!(t.registry.portal_use(SessionId(1), None), Some(to));
    }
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
    let portals = shown_props(&t, broke);
    assert_eq!(portals.len(), 4, "the quest portals and the teleporters");
    assert!(portals.iter().all(|(_, prop)| prop.is_portal()));
    let now = broke + Duration::from_millis(200);
    // Far away for long enough: its mobs go, its portals stay.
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
    assert_eq!(removed, 0, "{slept:?}");
    // Back again: its mobs, not its boss, and the same portals, none stood again.
    step(&mut t, [here[0] + 1.5, here[1], here[2]]);
    let again = to(
        &t.registry.tick(away + sleep_after + Duration::from_secs(3)),
        1,
    );
    assert!(
        !again
            .iter()
            .any(|event| matches!(event, WorldEvent::PropSpawned { .. }))
    );
    assert_eq!(shown_props(&t, away + sleep_after), portals);
    let homes: Vec<[i32; 3]> = again
        .iter()
        .filter_map(|event| match event {
            WorldEvent::MobSpawned(view) if in_dungeon(view.position) => Some(view.home),
            _ => None,
        })
        .collect();
    assert_eq!(homes.len(), 2, "{again:?}");
    assert!(!homes.contains(boss_at));
}

/// An admin's kill (`mob.kill`, the bosses alone) fells a woken dungeon's boss and none of its
/// other mobs, and the dungeon clears as when a player strikes it down: its chest and its quest
/// portals stand.
#[test]
fn an_admins_kill_fells_a_woken_dungeons_boss_alone_and_it_clears() {
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let tier_world = TierWorld::of_row(&row).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let (_, dungeon) = ground(tier_world).mapped_dungeons().remove(0);
    let spots = dungeon.spots();
    let (_, boss_at) = spots.iter().find(|(s, _)| *s == Spot::Boss).unwrap();
    let here = stand(*boss_at);
    step(&mut t, [here[0] + 1.5, here[1], here[2]]);
    let start = Instant::now();
    t.registry.tick(start + Duration::from_secs(1));
    let now = start + Duration::from_millis(1_200);
    let killed = t.registry.kill_mobs(SessionId(1), 32.0, true, now).unwrap();
    let [boss] = &killed.killed[..] else {
        panic!("{:?}", killed.killed);
    };
    assert!(boss.boss);
    assert!(to(&killed.events, 1).iter().any(|event| matches!(
        event,
        WorldEvent::MobHit { mob, died: true, .. } if *mob == boss.entity
    )));
    let mut cleared = Vec::new();
    for step in 1..=25 {
        cleared.extend(to(
            &t.registry.tick(now + Duration::from_millis(40 * step)),
            1,
        ));
    }
    let props: Vec<Prop> = cleared
        .iter()
        .filter_map(|event| match event {
            WorldEvent::PropSpawned { prop, .. } => Some(*prop),
            _ => None,
        })
        .collect();
    assert!(matches!(props[2], Prop::Chest(..)), "{props:?}");
    assert_eq!(props[..2], [Prop::Completion, Prop::Outside]);
    assert!(
        t.registry
            .instance(world)
            .unwrap()
            .dungeon_cleared(dungeon.origin)
    );
}

/// A lair's boss bears its kill quest's two adds a moment after its first ability's use (gems U10
/// 3, D2b; OBSERVED Skylands and DW): none at its waking, then its quest's pair beside it at the
/// wave role's numbers (1.0 / 0.5), tagged `quest minion`; killed, they pay no experience.
#[test]
fn a_lair_boss_bears_its_quests_two_adds_after_its_first_ability_and_they_pay_nothing() {
    use libretrv_world::kill_quests::{ADDS_AFTER, MINION_TAGS};
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let tier_world = TierWorld::of_row(&row).unwrap();
    let alice = t.account("Alice");
    let joined = t
        .registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let alice = joined_entity(&joined, 1);
    let (_, dungeon) = ground(tier_world).mapped_dungeons().remove(0);
    let (boss_at, _) = dungeon.boss_spot().unwrap();
    let here = stand(boss_at);
    step(&mut t, [here[0] + 1.5, here[1], here[2]]);
    let start = Instant::now() + Duration::from_secs(1);
    let at_spot = |view: &MobView| view.home == boss_at;
    let woke = to(&t.registry.tick(start), 1);
    let born: Vec<&MobView> = (woke.iter())
        .filter_map(|event| match event {
            WorldEvent::MobSpawned(view) if at_spot(view) => Some(view),
            _ => None,
        })
        .collect();
    let [boss] = born[..] else {
        panic!("the boss alone: {born:?}");
    };
    let boss = boss.clone();
    // Its first ability's use, then its adds.
    let (mut used, mut adds, mut now) = (None, Vec::new(), start);
    while adds.is_empty() {
        now += Duration::from_millis(40);
        assert!(now < start + Duration::from_secs(10), "no adds");
        for event in to(&t.registry.tick(now), 1) {
            match event {
                WorldEvent::MobAttack { mob, .. } if mob == boss.entity => {
                    used.get_or_insert(now);
                }
                WorldEvent::MobSpawned(view) if at_spot(&view) => adds.push(view),
                _ => {}
            }
        }
    }
    let used = used.expect("its first ability came first");
    assert!(now >= used + ADDS_AFTER, "{:?}", now - used);
    let data = libretrv_world::data::Data::builtin();
    let prefab = &data.named(&boss.kind).unwrap().prefab;
    let quests = libretrv_world::world_quests::WorldQuests::builtin();
    let quest = quests.kill(false, prefab).expect("its kill quest");
    let mut kinds: Vec<String> = (adds.iter())
        .map(|view| data.named(&view.kind).unwrap().prefab.clone())
        .collect();
    kinds.sort();
    assert_eq!(kinds, quest.adds(), "{}", quest.quest);
    let tier = data.mob_tier(adept);
    for add in &adds {
        let tagged = MINION_TAGS
            .iter()
            .all(|tag| add.tags.iter().any(|held| held == tag));
        assert!(tagged, "{:?}", add.tags);
        let told: std::collections::BTreeMap<usize, f32> = add.told.iter().copied().collect();
        assert_eq!(
            (add.max_health, told.get(&12)),
            (tier.health, Some(&(tier.outgoing * 0.5)))
        );
    }
    // Killed with the boss and the lair's mobs: a kill's grant each but theirs.
    let later = now + Duration::from_millis(200);
    let killed = t
        .registry
        .kill_mobs(SessionId(1), 8.0, false, later)
        .unwrap();
    let killed: Vec<EntityId> = killed.killed.iter().map(|mob| mob.entity).collect();
    assert!(
        adds.iter().all(|add| killed.contains(&add.entity)),
        "{killed:?}"
    );
    let ticks = (1..=5).map(|step| later + Duration::from_millis(40 * step));
    let told: Vec<_> = ticks.flat_map(|at| t.registry.tick(at)).collect();
    let kills: u32 = grants(&told, alice).iter().map(|&(_, kills)| kills).sum();
    assert_eq!(kills as usize, killed.len() - adds.len(), "{told:?}");
}

/// A large dungeon's lesser boss, at its quest spot (tag 3), has its own quest, and its death ends
/// it: the lair chest at the quest's rewards point (its cell + (0.5, 0, −0.5)), then the quest's
/// end, while the dungeon's boss and its own quest stand (the owner's item 7: a 3-star dungeon's
/// minor bosses dropped no chest).
#[test]
fn a_large_dungeons_lesser_boss_leaves_a_lair_chest_at_its_quests_end() {
    use libretrv_world::kill_quests::QuestRole;
    let mut t = harness_of(
        Store::open_in_memory().unwrap(),
        content_with_chest(),
        large_kits_with_lesser,
    );
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let tier_world = TierWorld::of_row(&row).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let ground = ground_of(tier_world, large_kits_with_lesser());
    let (_, dungeon) = ground.mapped_dungeons().remove(0);
    assert_eq!(dungeon.class, KitClass::Large);
    let spots = dungeon.spots();
    let (_, lesser_at) = *spots.iter().find(|(s, _)| *s == Spot::Quest).unwrap();
    let here = stand(lesser_at);
    step(&mut t, [here[0] - 1.5, here[1], here[2]]);
    let start = Instant::now();
    let woke = to(&t.registry.tick(start + Duration::from_secs(1)), 1);
    let elite = woke.iter().find_map(|event| match event {
        WorldEvent::MobSpawned(view) if view.home == lesser_at => Some(view.entity),
        _ => None,
    });
    let elite = elite.expect("the lesser boss is born");
    let quests: Vec<(QuestRole, [i32; 3])> = woke
        .iter()
        .filter_map(|event| match event {
            WorldEvent::KillQuestShown(quest) => Some((quest.role, quest.at)),
            _ => None,
        })
        .collect();
    assert!(
        quests.contains(&(QuestRole::Lesser, lesser_at)),
        "{quests:?}"
    );
    assert_eq!(quests.len(), 2, "the boss's quest and the lesser boss's");
    // Killed alone: its chest at its quest's rewards point, then its quest's end.
    let now = start + Duration::from_millis(1_200);
    let killed = t.registry.kill_mobs(SessionId(1), 3.0, false, now).unwrap();
    let killed: Vec<_> = killed.killed.iter().map(|mob| mob.entity).collect();
    assert_eq!(killed, [elite]);
    let mut told = Vec::new();
    for step in 1..=25 {
        told.extend(to(
            &t.registry.tick(now + Duration::from_millis(40 * step)),
            1,
        ));
    }
    let rewards = [here[0], here[1], here[2] - 1.0];
    let chest = told.iter().position(|event| {
        matches!(event, WorldEvent::PropSpawned { prop: Prop::Chest(_, KitClass::Lair), position, .. } if *position == rewards)
    });
    let ended = told.iter().position(|event| {
        matches!(event, WorldEvent::KillQuestEnded { quest, granted } if quest.role == QuestRole::Lesser && *granted == rewards)
    });
    let (Some(chest), Some(ended)) = (chest, ended) else {
        panic!("{told:?}");
    };
    assert!(chest < ended, "the chest first");
    // The dungeon is not cleared: its boss stands.
    let instance = t.registry.instance(world).unwrap();
    assert!(!instance.dungeon_cleared(dungeon.origin));
    let boss_quest = told.iter().any(|event| {
        matches!(event, WorldEvent::KillQuestEnded { quest, .. } if quest.role == QuestRole::Boss)
    });
    assert!(!boss_quest);
}

/// A large dungeon's quest ends go in the official order and credit by their shape (D3a 1, 2;
/// OBSERVED DW, water/gap-1-2 §9.3, gap-2-9 §2): a room's, its lesser boss's, `$Quest_Complete`
/// with a room's credit and a lair's clear's experience, then its chest, then its
/// `QuestRewardsGranted`; its boss's, its quest portals first, then `$Quest_Complete` with a large
/// dungeon's credit and its experience, its chest, its `QuestRewardsGranted`.
#[test]
fn a_large_dungeons_room_and_boss_ends_go_portals_chat_experience_chest_rewards() {
    use libretrv_world::dungeon_runs::ChestRole;
    use libretrv_world::kill_quests::QuestRole;
    let mut t = harness_of(
        Store::open_in_memory().unwrap(),
        content_with_chest(),
        large_kits_with_lesser,
    );
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let ground = ground_of(TierWorld::of_row(&row).unwrap(), large_kits_with_lesser());
    let (_, dungeon) = ground.mapped_dungeons().remove(0);
    let (_, lesser_at) = *dungeon
        .spots()
        .iter()
        .find(|(s, _)| *s == Spot::Quest)
        .unwrap();
    let here = stand(lesser_at);
    step(&mut t, [here[0] - 1.5, here[1], here[2]]);
    let start = Instant::now();
    t.registry.tick(start + Duration::from_secs(1));
    // The index in `told` of the first event `wanted` takes.
    let at = |told: &[WorldEvent], wanted: &dyn Fn(&WorldEvent) -> bool| {
        told.iter()
            .position(wanted)
            .unwrap_or_else(|| panic!("{told:?}"))
    };
    let ended = |t: &mut Harness, start: Instant| {
        let ticks = (1..=25).map(|step| t.registry.tick(start + Duration::from_millis(40 * step)));
        ticks.flat_map(|events| to(&events, 1)).collect::<Vec<_>>()
    };
    // Its room's end.
    let now = start + Duration::from_millis(1_200);
    t.registry.kill_mobs(SessionId(1), 2.0, false, now).unwrap();
    let told = ended(&mut t, now);
    let chat = at(&told, &|event| {
        matches!(
            event,
            WorldEvent::QuestCompleted {
                chest: Some(ChestRole::Room),
                ..
            }
        )
    });
    // Its experience next (the kills' own come before).
    let gained = |event: &WorldEvent| matches!(event, WorldEvent::ExperienceGained { .. });
    let paid = chat + at(&told[chat..], &gained);
    let chest = at(&told, &|event| {
        matches!(
            event,
            WorldEvent::PropSpawned {
                prop: Prop::Chest(_, KitClass::Lair),
                ..
            }
        )
    });
    let granted = at(
        &told,
        &|event| matches!(event, WorldEvent::KillQuestEnded { quest, .. } if quest.role == QuestRole::Lesser),
    );
    assert!(chat < paid && paid < chest && chest < granted, "{told:?}");
    // Its boss's end.
    let later = now + Duration::from_secs(2);
    t.registry
        .kill_mobs(SessionId(1), 64.0, true, later)
        .unwrap();
    let told = ended(&mut t, later);
    let portal = |event: &WorldEvent| {
        matches!(
            event,
            WorldEvent::PropSpawned {
                prop: Prop::Completion | Prop::Outside,
                ..
            }
        )
    };
    let portals = told.iter().rposition(portal).expect("its quest portals");
    let chat = at(&told, &|event| {
        matches!(
            event,
            WorldEvent::QuestCompleted {
                chest: Some(ChestRole::Large),
                ..
            }
        )
    });
    let paid = chat + at(&told[chat..], &gained);
    let chest = at(&told, &|event| {
        matches!(
            event,
            WorldEvent::PropSpawned {
                prop: Prop::Chest(_, KitClass::Large),
                ..
            }
        )
    });
    let granted = at(
        &told,
        &|event| matches!(event, WorldEvent::KillQuestEnded { quest, .. } if quest.role == QuestRole::Boss),
    );
    assert!(
        portals < chat && chat < paid && paid < chest && chest < granted,
        "{told:?}"
    );
}

/// A lair whose boss spot drew Cursed Skulls stands their totem in place of its boss, naming its
/// spot's quest, a named assault of data/world_quests.yaml with its waves: the Loot key starts the
/// waves, the next comes once a wave's mobs are dead, and the last one's end ends the quest as the
/// boss's death would: the totem goes, the lair chest stands at the quest's rewards point (its
/// cell + (0.5, 0, −0.5)), then the quest's end, and the lair is cleared, the quest credited by
/// its name to the player in it.
#[test]
fn a_lairs_cursed_skulls_start_on_the_loot_key_and_their_last_wave_ends_the_quest_with_its_chest() {
    use libretrv_world::data::{Data, SkullShares};
    use libretrv_world::kill_quests::{Objective, QuestRole};
    use libretrv_world::skulls::Stage;
    let mut content = Arc::unwrap_or_clone(content_with_chest());
    let every = SkullShares {
        lair: 1.0,
        lesser: 0.0,
    };
    content.data = Arc::new(Data::clone(Data::builtin()).with_skulls(every));
    let mut t = harness_with(Store::open_in_memory().unwrap(), Arc::new(content));
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let tier_world = TierWorld::of_row(&row).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let (_, dungeon) = ground(tier_world).mapped_dungeons().remove(0);
    assert_eq!(dungeon.class, KitClass::Lair);
    let (boss_at, _) = dungeon.boss_spot().unwrap();
    let here = stand(boss_at);
    step(&mut t, [here[0] - 1.5, here[1], here[2]]);
    let start = Instant::now();
    let woke = to(&t.registry.tick(start + Duration::from_secs(1)), 1);
    let boss = woke
        .iter()
        .any(|event| matches!(event, WorldEvent::MobSpawned(view) if view.home == boss_at));
    assert!(!boss, "no boss at the skulls' spot");
    let totem = woke.iter().find_map(|event| match event {
        WorldEvent::PropSpawned {
            entity,
            prop: Prop::Skulls,
            position,
            quest: Some(quest),
            ..
        } if *position == here => Some((*entity, *quest)),
        _ => None,
    });
    let (totem, quest) = totem.expect("the totem stands at the boss spot");
    let shown = woke.iter().find_map(|event| match event {
        WorldEvent::KillQuestShown(shown) if shown.quest == quest => Some(shown.clone()),
        _ => None,
    });
    let shown = shown.expect("its quest goes with its column");
    assert_eq!(
        (shown.role, shown.at, shown.ended),
        (QuestRole::Lair, boss_at, false)
    );
    let Objective::Skulls(waves) = &shown.objective else {
        panic!("an assault: {shown:?}");
    };
    let assaults = libretrv_world::world_quests::WorldQuests::builtin()
        .assaults
        .values();
    let mut assaults = assaults.flatten();
    let named = assaults.find(|assault| assault.quest.is_some() && assault.quest == shown.name);
    assert_eq!(
        named.map(|assault| assault.mobs()).as_ref(),
        Some(waves),
        "{shown:?}"
    );
    // The Loot key starts the first wave; each wave's mobs killed bring the next.
    let mut now = start + Duration::from_millis(1_100);
    let mut told = to(&t.registry.use_skulls(SessionId(1), None, now).unwrap(), 1);
    for (index, kinds) in waves.iter().enumerate() {
        let wave = told.iter().rev().find_map(|event| match event {
            WorldEvent::QuestChanged {
                quest: changed,
                stage: Stage::Wave { index: at, mobs },
                ..
            } if *changed == quest && *at == index => Some(mobs.clone()),
            _ => None,
        });
        let wave = wave.unwrap_or_else(|| panic!("wave {index}: {told:?}"));
        assert_eq!(wave.len(), kinds.len());
        let killed = t
            .registry
            .kill_mobs(SessionId(1), 12.0, false, now)
            .unwrap();
        let killed: Vec<_> = killed.killed.iter().map(|mob| mob.entity).collect();
        assert!(
            wave.iter().all(|(mob, _)| killed.contains(mob)),
            "{killed:?}"
        );
        told.clear();
        for _ in 0..15 {
            now += Duration::from_millis(40);
            told.extend(to(&t.registry.tick(now), 1));
        }
    }
    // The last wave's end: the totem goes, the chest at the rewards point, then the quest's end.
    let rewards = [here[0], here[1], here[2] - 1.0];
    let gone = told.iter().position(
        |event| matches!(event, WorldEvent::PropRemoved { entity, .. } if *entity == totem),
    );
    let chest = told.iter().position(|event| {
        matches!(event, WorldEvent::PropSpawned { prop: Prop::Chest(_, KitClass::Lair), position, .. } if *position == rewards)
    });
    let ended = told.iter().position(|event| {
        matches!(event, WorldEvent::KillQuestEnded { quest: ended, granted } if ended.quest == quest && *granted == rewards)
    });
    let (Some(gone), Some(chest), Some(ended)) = (gone, chest, ended) else {
        panic!("{told:?}");
    };
    assert!(
        gone < chest && chest < ended,
        "the totem, the chest, the quest's end"
    );
    let credited = told.iter().filter_map(|event| match event {
        WorldEvent::QuestCompleted { name, chest, .. } => Some((name.clone(), *chest)),
        _ => None,
    });
    let lair = Some(libretrv_world::dungeon_runs::ChestRole::Lair);
    assert_eq!(credited.collect::<Vec<_>>(), [(shown.name.clone(), lair)]);
    let instance = t.registry.instance(world).unwrap();
    assert!(instance.dungeon_cleared(dungeon.origin));
}

/// The middle of [`colosseum_kits`]' arena, on both axes of its base.
const ARENA_MIDDLE: i32 = 23;

/// The radius of [`colosseum_kits`]' arena: its wall's inside.
const ARENA_RADIUS: f64 = 20.0;

/// The Shadow Colosseum's kit (data/adventure2/everdark.yaml `colosseum`) as a large dungeon of
/// one round arena, as the archive's is (a floor walled about, a dais a step up in its middle; its radius
/// [`ARENA_RADIUS`], the archive's about 46), its one quest spot (tag 3) on the dais in its middle,
/// as the archive's (FACT, its base's one tag), and neither portal tag.
fn colosseum_kits() -> Kits {
    let colosseum = libretrv_world::worlds::adventure2::colosseum().unwrap();
    let path = PathBuf::from("base.blueprint");
    let c = ARENA_MIDDLE;
    let from_middle = |x: i32, z: i32| f64::from((x - c).pow(2) + (z - c).pow(2)).sqrt();
    let all = (0..=2 * c).flat_map(|x| (0..=2 * c).map(move |z| (x, z)));
    let cells = all.flat_map(|(x, z)| {
        let r = from_middle(x, z);
        let wall = (ARENA_RADIUS..ARENA_RADIUS + 3.0).contains(&r);
        let top = match r {
            _ if wall => 6,
            _ if r <= 2.5 => 1,
            _ if r < ARENA_RADIUS + 3.0 => 0,
            _ => -1,
        };
        (0..=top).map(move |y| PieceCell {
            pos: [x, y, z],
            kind: 21,
            data: 0x30_4050,
        })
    });
    let cells: Vec<PieceCell> = cells.collect();
    let count = cells.len();
    let mut source = MemoryPieces::new();
    source.insert(
        path.clone(),
        PieceCells {
            cells,
            ..PieceCells::default()
        },
    );
    let tag = |number, pos| Joint {
        number,
        turns: 0,
        pos,
    };
    let shape = PieceShape {
        name: "base".into(),
        path,
        plug: tag(0, [0, 0, 0]),
        sockets: Vec::new(),
        tags: vec![tag(3, [c, 2, c])],
        bounds: BoundingBox {
            min: [0, 0, 0],
            max: [2 * c, 6, 2 * c],
        },
        collisions: Vec::new(),
        cells: count,
    };
    let kit = Kit {
        name: colosseum.kit.clone(),
        kind: KitKind::Dungeon,
        pieces: vec![KitPiece {
            shape: Arc::new(shape),
            quantity: 1,
            weight: 1.0,
        }],
        bounds: None,
        skipped: Vec::new(),
        folder: String::new(),
        captured: false,
    };
    Kits::with_biomes(vec![(kit, Biome::ALL.to_vec())], Arc::new(source))
}

/// The Shadow Colosseum's run (data/adventure2/everdark.yaml `colosseum`): one Cursed Skull
/// stands in place of its boss, on the cell the official holds under it (kind 5, protected, its record naming the
/// skull), shown before the skull, and names `quest_invasion_shadow` in the official invasion
/// quest's form: its invaders, its golem, three of them to kill and 60 s to survive. The Loot key
/// starts it, the client hiding the skull at its start: a point warned of about every 6.7 s on the
/// arena's circle at 4/5 of its radius on its floor, its invader and an `invasion_explosion` there
/// 4 s later, each wave of three led by a Darknik Warbot, the quest's count of golems at each
/// golem's death. Three golems dead are not enough before 60 s; at 60 s the quest ends as a
/// boss's: the skull goes with its cell, the Everdark Vault stands at the quest's rewards point
/// locked for the player with both keys, each to its own loot, the offer 2 blocks beside it, the
/// quest's end and its credit, and no portal.
#[test]
fn the_colosseums_invasion_calls_its_invaders_and_three_warbots_and_a_minute_open_the_vault() {
    use libretrv_world::invasions::{InvasionChange, InvasionEvent, InvasionQuest};
    use libretrv_world::kill_quests::{Objective, QuestRole};
    let colosseum = libretrv_world::worlds::adventure2::colosseum().unwrap();
    let mut t = harness_of(
        Store::open_in_memory().unwrap(),
        content_with_chest(),
        colosseum_kits,
    );
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let alice = t.account("Alice");
    let joined = t
        .registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let alice = joined_entity(&joined, 1);
    let ground = ground_of(TierWorld::of_row(&row).unwrap(), colosseum_kits());
    let (_, dungeon) = ground.mapped_dungeons().remove(0);
    let (_, skull_at) = dungeon.spots()[0];
    let here = stand(skull_at);
    step(&mut t, [here[0] - 1.5, here[1], here[2]]);
    let start = Instant::now();
    let woke = to(&t.registry.tick(start + Duration::from_secs(1)), 1);
    let boss =
        |event: &WorldEvent| matches!(event, WorldEvent::MobSpawned(view) if view.home == skull_at);
    assert!(!woke.iter().any(boss), "no boss at the skull");
    let quest = woke.iter().find_map(|event| match event {
        WorldEvent::KillQuestShown(quest) => Some(quest.clone()),
        _ => None,
    });
    let quest = quest.expect("the Colosseum's quest");
    assert_eq!(
        (quest.role, quest.name.as_deref(), quest.at, quest.chest),
        (
            QuestRole::Boss,
            Some(colosseum.quest.as_str()),
            skull_at,
            Prop::InvasionVault
        )
    );
    let invasion = InvasionQuest {
        others: colosseum.others.clone(),
        golem: colosseum.golem.clone(),
        golems: 3,
        survive_s: 60,
    };
    assert_eq!(quest.objective, Objective::Invasion(invasion));
    let (totem, totem_at) = woke
        .iter()
        .enumerate()
        .find_map(|(index, event)| match event {
            WorldEvent::PropSpawned {
                entity,
                prop: Prop::Skulls,
                ..
            } => Some((*entity, index)),
            _ => None,
        })
        .expect("its skull");
    // Its cell, and the record naming it, before it.
    let skull_cell = libretrv_world::BlockPos::new(skull_at[0], skull_at[1], skull_at[2]);
    let changed_at = |events: &[WorldEvent]| {
        events.iter().position(|event| {
            matches!(event, WorldEvent::BlocksChanged(changes)
                if changes.iter().any(|change| change.pos == skull_cell))
        })
    };
    assert!(changed_at(&woke).is_some_and(|at| at < totem_at));
    let instance = t.registry.instance(world).unwrap();
    let cell = instance.cell_at(skull_cell, false).unwrap();
    assert_eq!((cell.kind, cell.data), (5, 0x4000_0000));
    let prefab = libretrv_world::data::Data::builtin().prop_prefab(Prop::Skulls);
    let mut record = vec![0x08, prefab.len() as u8];
    record.extend(prefab.as_bytes());
    record.push(0x16);
    record.extend(totem.0.to_le_bytes());
    record.extend([0x28, 0x00, 0x1e]);
    assert_eq!(instance.body_at(skull_cell).as_deref(), Some(&record[..]));

    // The Loot key starts it; every invader is killed at its birth.
    let began = start + Duration::from_millis(1_100);
    let mut now = began;
    let mut told = to(&t.registry.use_skulls(SessionId(1), None, now).unwrap(), 1);
    let (mut warned, mut births, mut blasts) = (Vec::new(), Vec::new(), Vec::new());
    let (mut ended, mut changes) = (Vec::new(), Vec::new());
    while now < began + Duration::from_millis(61_000) {
        for event in std::mem::take(&mut told) {
            match event {
                WorldEvent::Invasion(InvasionEvent::Warned { point }) => warned.push((now, point)),
                WorldEvent::Invasion(InvasionEvent::Exploded { at, prefab, .. }) => {
                    assert_eq!(prefab, colosseum.explosion);
                    blasts.push(at);
                }
                WorldEvent::MobSpawned(view)
                    if warned.iter().any(|(_, point)| *point == view.position) =>
                {
                    births.push((now, view.kind.clone(), view.position));
                }
                WorldEvent::InvasionChanged {
                    quest: of, change, ..
                } => {
                    assert_eq!(of, quest.quest);
                    changes.push((now, change));
                }
                event if now >= began + Duration::from_secs(59) => ended.push((now, event)),
                _ => {}
            }
        }
        if births.last().is_some_and(|&(at, ..)| at == now) {
            t.registry
                .kill_mobs(SessionId(1), 20.0, false, now)
                .unwrap();
        }
        now += Duration::from_millis(40);
        told = to(&t.registry.tick(now), 1);
    }
    let data = libretrv_world::data::Data::builtin();
    let golem_name = &data.mob(data.by_prefab(&colosseum.golem).unwrap()).name;
    // Warned about every 6.7 s; each invader 4 s after its warning, where it was warned of, with
    // its explosion; the golem first in each wave of three.
    assert!(warned.len() >= 9, "{}", warned.len());
    for pair in warned.windows(2) {
        let gap = (pair[1].0 - pair[0].0).as_millis();
        assert!((6_620..=6_780).contains(&gap), "{gap}");
    }
    // On the arena's circle at 4/5 of its radius, on its floor: off the skull's dais.
    let ring = ARENA_RADIUS * f64::from(colosseum.ring);
    for &(_, [x, y, z]) in &warned {
        let off = f64::from(x - here[0]).hypot(f64::from(z - here[2]));
        assert!((ring - 1.0..=ring + 1.0).contains(&off), "{off} of {ring}");
        assert_eq!(y, here[1] - 1.0, "on the floor a step under the skull");
    }
    for (index, (born, kind, at)) in births.iter().enumerate() {
        let (warning, point) = warned[index];
        assert!(
            (4_000..=4_080).contains(&(*born - warning).as_millis()),
            "{index}"
        );
        assert_eq!(*at, point);
        assert_eq!(blasts[index], point);
        let golem = index % 3 == 0 && index < 9;
        assert_eq!(kind == golem_name, golem, "{index}: {kind}");
    }
    // The quest's own changes: its start, each call (the golems' marked), each birth, the golems'
    // count at each golem's death.
    assert_eq!(changes[0], (began, InvasionChange::Started { at: began }));
    let calls: Vec<bool> = (changes.iter())
        .filter_map(|(_, change)| match change {
            InvasionChange::Called { golem, .. } => Some(*golem),
            _ => None,
        })
        .collect();
    assert_eq!(calls.len(), warned.len());
    assert!(
        calls
            .iter()
            .enumerate()
            .all(|(i, &golem)| golem == (i % 3 == 0 && i < 9))
    );
    let born: Vec<&str> = (changes.iter())
        .filter_map(|(_, change)| match change {
            InvasionChange::Born { prefab, .. } => Some(prefab.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(born.len(), births.len());
    assert!(
        born.iter()
            .step_by(3)
            .take(3)
            .all(|&prefab| prefab == colosseum.golem)
    );
    let golems: Vec<usize> = (changes.iter())
        .filter_map(|(_, change)| match change {
            InvasionChange::Gone {
                golems: Some(golems),
                ..
            } => Some(*golems),
            _ => None,
        })
        .collect();
    assert_eq!(golems, [1, 2, 3]);
    // Three golems died by 45 s; the vault waits for the minute.
    let until = |event: &WorldEvent| ended.iter().find(|(_, e)| e == event).map(|(at, _)| *at);
    let vault = ended.iter().find_map(|(at, event)| match event {
        WorldEvent::PropSpawned {
            prop: Prop::InvasionVault,
            position,
            lock: Some(lock),
            ..
        } => Some((*at, *position, lock.clone())),
        _ => None,
    });
    let (at, position, lock) = vault.expect("the Everdark Vault");
    assert!(at >= began + Duration::from_secs(60), "{:?}", at - began);
    assert_eq!(position, quest.rewards());
    let keys: Vec<(&str, &str)> = (lock.keys.iter())
        .map(|key| (key.as_str(), lock.loot_of(key)))
        .collect();
    let want: Vec<(&str, &str)> = (colosseum.lock.iter())
        .map(|key| (key.key.as_str(), key.loot.as_str()))
        .collect();
    assert_eq!(keys, want);
    assert_eq!(lock.reserved, [alice]);
    let offer = ended.iter().find_map(|(_, event)| match event {
        WorldEvent::PropSpawned {
            prop: Prop::Offer,
            position,
            ..
        } => Some(*position),
        _ => None,
    });
    let rewards = quest.rewards();
    assert_eq!(offer, Some([rewards[0], rewards[1], rewards[2] + 2.0]));
    let gone = WorldEvent::PropRemoved {
        entity: totem,
        position: here,
    };
    assert!(
        until(&gone).is_some_and(|gone| gone <= at),
        "the skull goes first"
    );
    // Its cell goes with it.
    let events: Vec<WorldEvent> = ended.iter().map(|(_, event)| event.clone()).collect();
    assert!(changed_at(&events).is_some());
    let instance = t.registry.instance(world).unwrap();
    assert_ne!(
        instance.cell_at(skull_cell, false).map(|cell| cell.kind),
        Some(5)
    );
    assert_eq!(instance.body_at(skull_cell), None);
    let credited = ended.iter().filter_map(|(_, event)| match event {
        WorldEvent::QuestCompleted { name, .. } => name.clone(),
        _ => None,
    });
    assert_eq!(
        credited.collect::<Vec<_>>(),
        std::slice::from_ref(&colosseum.quest)
    );
    let quest_end = ended.iter().any(|(_, event)| {
        matches!(event, WorldEvent::KillQuestEnded { quest: done, .. } if done.quest == quest.quest)
    });
    assert!(quest_end);
    // No portal: the official stood none, and its kit has neither tag.
    let portal = |event: &WorldEvent| matches!(event, WorldEvent::PropSpawned { prop, .. } if prop.is_portal());
    assert!(!woke.iter().chain(&events).any(portal));
}

/// The Shadow Colosseum's skull stays standing on its cell while its waves run, out of sight on
/// the client (its quest's start, [`the_colosseums_invasion_calls_its_invaders_and_three_warbots_and_a_minute_open_the_vault`]);
/// a wipe takes the invaders away and sets the quest waiting again, which shows the skull again,
/// armed for the Loot key.
#[test]
fn a_wipe_in_the_colosseum_shows_its_skull_again() {
    use libretrv_world::invasions::InvasionChange;
    let mut t = harness_of(
        Store::open_in_memory().unwrap(),
        content_with_chest(),
        colosseum_kits,
    );
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let ground = ground_of(TierWorld::of_row(&row).unwrap(), colosseum_kits());
    let (_, dungeon) = ground.mapped_dungeons().remove(0);
    let (_, skull_at) = dungeon.spots()[0];
    let here = stand(skull_at);
    step(&mut t, [here[0] - 1.5, here[1], here[2]]);
    let start = Instant::now();
    t.registry.tick(start + Duration::from_secs(1));
    let mut now = start + Duration::from_millis(1_100);
    let started = to(&t.registry.use_skulls(SessionId(1), None, now).unwrap(), 1);
    assert!(started.iter().any(|event| matches!(
        event,
        WorldEvent::InvasionChanged {
            change: InvasionChange::Started { .. },
            ..
        }
    )));
    // An invader is born, then everyone leaves.
    now += Duration::from_millis(4_100);
    t.registry.tick(now);
    step(&mut t, [here[0] + 300.0, here[1] + 40.0, here[2]]);
    let mut told = Vec::new();
    for _ in 0..100 {
        now += Duration::from_millis(100);
        told.extend(to(&t.registry.tick(now), 1));
    }
    let waiting = told.iter().any(|event| {
        matches!(
            event,
            WorldEvent::InvasionChanged {
                change: InvasionChange::Waiting,
                ..
            }
        )
    });
    assert!(waiting, "{told:?}");
    let instance = t.registry.instance(world).unwrap();
    let cell = instance.cell_at(
        libretrv_world::BlockPos::new(skull_at[0], skull_at[1], skull_at[2]),
        false,
    );
    assert_eq!(cell.map(|cell| cell.kind), Some(5), "the skull stands");
}

/// The archive's Shadow Colosseum kit, alone, in every biome; none without `TRV_DUNGEON_ARCHIVE`.
fn archive_colosseum_kits() -> Kits {
    use libretrv_content::dungeon::{KitLimits, load_archive};
    use libretrv_world::data::KitData;
    use libretrv_world::dungeons::FilePieces;
    let colosseum = libretrv_world::worlds::adventure2::colosseum().unwrap();
    let source = Arc::new(FilePieces::new(KitLimits::DEFAULT));
    let Ok(root) = std::env::var("TRV_DUNGEON_ARCHIVE") else {
        return Kits::with_biomes(Vec::new(), source);
    };
    let kinds = &KitData::builtin().kinds;
    let limits = &KitLimits::DEFAULT;
    let (archive, _) = load_archive(std::path::Path::new(&root), kinds, limits).unwrap();
    let kit = archive.into_iter().find(|kit| kit.name == colosseum.kit);
    let kits = kit
        .map(|kit| (kit, Biome::ALL.to_vec()))
        .into_iter()
        .collect();
    Kits::with_biomes(kits, source)
}

/// The archive's Shadow Colosseum, when `TRV_DUNGEON_ARCHIVE` names the archive: its invaders come
/// on its arena's floor, off the skull's stepped dais, at 4/5 of the arena's radius (its wall about
/// 44 to 48 blocks from the skull), each where a player stands; its end stands no portal.
#[test]
fn the_archives_colosseum_calls_its_invaders_on_its_arenas_circle() {
    use libretrv_world::invasions::InvasionEvent;
    if std::env::var_os("TRV_DUNGEON_ARCHIVE").is_none() {
        eprintln!("TRV_DUNGEON_ARCHIVE is not set: skipped");
        return;
    }
    let colosseum = libretrv_world::worlds::adventure2::colosseum().unwrap();
    let store = Store::open_in_memory().unwrap();
    let mut t = harness_of(store, content_with_chest(), archive_colosseum_kits);
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let ground = ground_of(TierWorld::of_row(&row).unwrap(), archive_colosseum_kits());
    let mapped = ground.mapped_dungeons();
    let (_, dungeon) = (mapped.iter())
        .find(|(_, dungeon)| dungeon.kit.name == colosseum.kit)
        .expect("a Colosseum stands");
    let (_, skull_at) = dungeon.spots()[0];
    let here = stand(skull_at);
    step(&mut t, [here[0] - 1.5, here[1], here[2]]);
    let start = Instant::now();
    t.registry.tick(start + Duration::from_secs(1));
    let began = start + Duration::from_millis(1_100);
    let mut now = began;
    let mut told = to(&t.registry.use_skulls(SessionId(1), None, now).unwrap(), 1);
    let (mut warned, mut log) = (Vec::new(), Vec::new());
    while now < began + Duration::from_millis(61_000) {
        let mut born = false;
        for event in std::mem::take(&mut told) {
            match &event {
                WorldEvent::Invasion(InvasionEvent::Warned { point }) => warned.push(*point),
                WorldEvent::MobSpawned(view) => born |= warned.contains(&view.position),
                _ => {}
            }
            log.push(event);
        }
        if born {
            t.registry
                .kill_mobs(SessionId(1), 64.0, false, now)
                .unwrap();
        }
        now += Duration::from_millis(40);
        told = to(&t.registry.tick(now), 1);
    }
    let instance = t.registry.instance(world).unwrap();
    let solid = |x: f32, y: f32, z: f32| {
        let pos =
            libretrv_world::BlockPos::new(x.floor() as i32, y.floor() as i32, z.floor() as i32);
        instance
            .cell_at(pos, false)
            .is_some_and(|cell| cell.is_solid())
    };
    assert!(warned.len() >= 9, "{}", warned.len());
    for &[x, y, z] in &warned {
        let off = f64::from(x - here[0]).hypot(f64::from(z - here[2]));
        assert!((0.8 * 40.0..=0.8 * 50.0).contains(&off), "{off}");
        assert!(
            y <= here[1] - 3.0,
            "under the dais: {y} by the skull's {}",
            here[1]
        );
        let stands = solid(x, y - 1.0, z) && !solid(x, y, z) && !solid(x, y + 1.0, z);
        assert!(stands, "{x} {y} {z}");
    }
    let vault = |event: &WorldEvent| {
        matches!(
            event,
            WorldEvent::PropSpawned {
                prop: Prop::InvasionVault,
                ..
            }
        )
    };
    assert!(log.iter().any(vault), "the fight ends");
    let portal = |event: &WorldEvent| matches!(event, WorldEvent::PropSpawned { prop, .. } if prop.is_portal());
    assert!(!log.iter().any(portal));
}

/// The Everdark Vault's keys reach its lock in play: trvd's world host takes an interaction for a
/// key's use only when its item is one of the content's `vault_keys` (the actions' check), which
/// the content reads from the install; they hold both of the vault's keys beside the Shadow
/// Tower's. Skipped without `TRV_INSTALL`.
#[test]
fn the_everdark_vaults_keys_are_keys_to_the_world_host() {
    let Some(root) = install_root() else {
        eprintln!("TRV_INSTALL is not set: skipped");
        return;
    };
    let install = libretrv_content::Install::open(root).expect("the install opens");
    let content = libretrv_world::WorldContent::from_install(&install, "en").unwrap();
    let colosseum = libretrv_world::worlds::adventure2::colosseum().unwrap();
    let tower = libretrv_world::tower::TowerData::builtin();
    let keys = colosseum.lock.iter().map(|key| &key.key).chain(&tower.keys);
    for key in keys {
        let taken = content
            .vault_keys
            .iter()
            .any(|k| k.eq_ignore_ascii_case(key));
        assert!(taken, "{key}");
    }
}

/// A dungeon's teleporters stand once and go with their map columns, as placed objects do: a
/// player who left their columns behind and comes back is shown them again, with their ids.
#[test]
fn a_dungeons_teleporters_go_again_with_their_columns_and_their_ids() {
    let stream = Some(StreamSettings { radius: 64 });
    let store = Store::open_in_memory().unwrap();
    let mut t = harness_streamed(store, content_with_chest(), kits, stream);
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let (_, dungeon) = ground(TierWorld::of_row(&row).unwrap())
        .mapped_dungeons()
        .remove(0);
    let ends: Vec<[f32; 3]> = (dungeon.spots().into_iter())
        .filter(|(spot, _)| *spot == Spot::Teleporter)
        .map(|(_, at)| stand(at))
        .collect();
    // Its teleporters as `events` show them to her, sorted.
    let shown = |events: &[_]| {
        let mut shown: Vec<_> = (to(events, 1).into_iter())
            .filter_map(|event| match event {
                WorldEvent::PropSpawned {
                    entity,
                    prop: Prop::Teleporter,
                    position,
                    ..
                } if ends.contains(&position) => Some((entity, position)),
                _ => None,
            })
            .collect();
        shown.sort_by_key(|(entity, _)| *entity);
        shown
    };
    // Every column due where she stands.
    let streamed = |t: &mut Harness| {
        let mut events = Vec::new();
        for _ in 0..64 {
            let batch = t.registry.columns_due(SessionId(1), 64);
            if batch.is_empty() {
                return events;
            }
            events.extend(batch);
        }
        panic!("streaming never settled");
    };
    let here = ends[0];
    step(&mut t, here);
    assert!(shown(&streamed(&mut t)).is_empty());
    let start = Instant::now();
    let stood = shown(&t.registry.tick(start));
    assert_eq!(stood.len(), 2);
    // Far off, its columns forgotten; back, they go again with the same teleporters, none made
    // anew.
    step(&mut t, [here[0] + 400.0, here[1], here[2]]);
    assert!(shown(&streamed(&mut t)).is_empty());
    let check = tuning().dungeons.check;
    t.registry.tick(start + check);
    step(&mut t, here);
    assert!(shown(&t.registry.tick(start + check * 2)).is_empty());
    assert_eq!(shown(&streamed(&mut t)), stood);
}

/// A dungeon whose boss finds the world full stays asleep, its teleporters standing, and wakes with
/// it once there is room.
#[test]
fn a_dungeon_whose_boss_finds_the_world_full_wakes_with_it_once_there_is_room() {
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let (_, dungeon) = ground_of(TierWorld::of_row(&row).unwrap(), kits())
        .mapped_dungeons()
        .remove(0);
    let spots = dungeon.spots();
    let (_, boss_at) = spots.iter().find(|(s, _)| *s == Spot::Boss).unwrap();
    let here = stand(*boss_at);
    step(&mut t, [here[0] + 1.5, here[1], here[2]]);
    let start = Instant::now();
    let fae = mob("fae", 50.0);
    for count in [5, 1] {
        while t
            .registry
            .spawn_mobs(SessionId(1), fae.clone(), count, start)
            .is_ok()
        {}
    }
    let boss_born = |events: &[_]| {
        to(events, 1)
            .iter()
            .any(|event| matches!(event, WorldEvent::MobSpawned(view) if view.home == *boss_at))
    };
    // Its teleporters stand all the same.
    let full = t.registry.tick(start);
    assert!(!boss_born(&full));
    let teleporters = to(&full, 1).into_iter().filter(|event| {
        matches!(
            event,
            WorldEvent::PropSpawned {
                prop: Prop::Teleporter,
                ..
            }
        )
    });
    assert_eq!(teleporters.count(), 2);
    t.registry.despawn_mobs(SessionId(1), start).unwrap();
    let later = start + tuning().dungeons.check;
    assert!(boss_born(&t.registry.tick(later)));
}

/// A dungeon's mobs draw by their kind's `MobKind::plan`, never its zone plan.
#[test]
fn a_dungeons_mobs_draw_by_their_kinds_plan_never_its_zone_plan() {
    use libretrv_world::mobs::{BossPlan, MobKind, MobRole};
    let data = libretrv_world::data::Data::builtin();
    let mut content = Arc::unwrap_or_clone(content_with_chest());
    let plan = Arc::new(BossPlan {
        sequences: Vec::new(),
        action: 2.0,
        search: 0.0,
        retarget: Duration::from_secs(10),
        near: 0.0,
        back: 0.0,
        hold: 0.0,
        stays: false,
        returns: false,
        from_end: false,
        roster: false,
        throws: None,
        shoots: None,
        phases: None,
        wander: None,
    });
    // Every biome's dungeon mobs and mini bosses.
    let kinds = Biome::ALL.into_iter().flat_map(|biome| {
        let mobs = data.biome(biome);
        mobs.dungeon_mobs.mobs().chain(mobs.mini_bosses.mobs())
    });
    for kind in kinds {
        let seed = content.mob_seed(kind, 0, MobRole::Normal);
        let mob = MobKind {
            attack: seed.attack,
            bounds: seed.bounds,
            gravity: seed.gravity,
            reach: seed.reach,
            moves: Vec::new(),
            plan: None,
            zone_plan: Some(Arc::clone(&plan)),
            prefab: Arc::default(),
            body: None,
            hit: None,
            walks: true,
            stance: libretrv_world::mobs::Stance::Walks,
        };
        content.mob_kinds.insert(kind, mob);
    }
    let mut t = harness_with(Store::open_in_memory().unwrap(), Arc::new(content));
    let world = (t.registry)
        .fixed_tier_world(&mut t.store, ZoneLevel::new(1).unwrap())
        .unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let tier = TierWorld::of_row(&row).unwrap();
    let (_, dungeon) = ground(tier).mapped_dungeons().remove(0);
    let seed = PlayerSeed::new(t.account("Alice")).with_max_health(1e9);
    let joined = t.registry.join(&mut t.store, world, SessionId(1), seed);
    let alice = crate::common::joined_entity(&joined.unwrap(), 1);
    let spots = dungeon.spots();
    let (_, boss_at) = spots.iter().find(|(s, _)| *s == Spot::Boss).unwrap();
    let here = stand(*boss_at);
    step(&mut t, [here[0] + 1.5, here[1], here[2]]);
    // The dungeon's own mobs, not the open ground's, which stand farther.
    let in_dungeon = |at: [f32; 3]| (at[0] - here[0]).hypot(at[2] - here[2]) < 12.0;
    let start = Instant::now();
    let mut mobs = Vec::new();
    let mut swung = std::collections::BTreeSet::new();
    for tick in 0..150 {
        for event in to(
            &t.registry.tick(start + libretrv_world::mobs::TICK * tick),
            1,
        ) {
            match event {
                WorldEvent::MobSpawned(view)
                    if in_dungeon(view.position) && view.home != *boss_at =>
                {
                    mobs.push(view.entity);
                }
                WorldEvent::MobAttack { mob, target, .. } if target == alice => {
                    swung.insert(mob);
                }
                _ => {}
            }
        }
    }
    let swung: Vec<bool> = mobs.iter().map(|mob| swung.contains(mob)).collect();
    assert_eq!(swung, [true, true]);
}

/// A blow that fells whatever it reaches.
const BLOW: DamageInfo = DamageInfo {
    flat: 100_000,
    damage_type: 0,
    ..DamageInfo::DEFAULT
};

#[test]
fn a_cleared_dungeon_s_turret_switches_off_and_its_barricade_goes_in_the_frame_its_boss_falls() {
    use libretrv_content::kiwi::{self, Cell, ChunkCells, KiwiColumn};
    use libretrv_world::{BlockPos, column_origin};
    let mut t = harness_with(Store::open_in_memory().unwrap(), content_with_fireball());
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let alice = PlayerSeed::new(t.account("Alice"));
    t.registry
        .join(&mut t.store, world, SessionId(1), alice)
        .unwrap();
    let (_, dungeon) = ground_of(TierWorld::of_row(&row).unwrap(), kits())
        .mapped_dungeons()
        .remove(0);
    let [x, y, z] = dungeon.origin;
    let placed = dungeon.layout.placed[0];
    let traps = TRAPS.map(|(pos, ..)| {
        let [px, py, pz] = placed.at(pos);
        BlockPos::new(x + px, y + py, z + pz)
    });
    let (spike, barricade) = (traps[1], traps[2]);
    let cells = |t: &Harness| -> [Cell; 7] {
        let instance = t.registry.instance(world).unwrap();
        traps.map(|pos| instance.cell_at(pos, false).unwrap())
    };
    let before = cells(&t);
    assert_eq!(before.map(|cell| cell.kind), TRAPS.map(|(_, kind, _)| kind));
    assert!(before.iter().all(|cell| cell.data >> 24 & 7 == 0), "on");
    // Beside the boss: the dungeon wakes, and the boss falls to her blows.
    let spots = dungeon.spots();
    let (_, boss_at) = spots.iter().find(|(s, _)| *s == Spot::Boss).unwrap();
    let here = stand(*boss_at);
    step(&mut t, [here[0] + 1.5, here[1], here[2]]);
    let start = Instant::now();
    t.registry.tick(start);
    let mut now = start;
    let frame = loop {
        now += Duration::from_millis(40);
        assert!(now < start + Duration::from_secs(5), "no clear");
        let struck = t
            .registry
            .strike(SessionId(1), Strike::Ability, Some(&BLOW), now, &everyone)
            .unwrap();
        let mut told = to(&struck.events, 1);
        told.extend(to(&t.registry.tick(now), 1));
        if told.contains(&WorldEvent::DungeonsCleared) {
            break told;
        }
    };
    // One block change in that frame: the turrets and falling trap off, the barricade air, the
    // spike as it was.
    let changed: Vec<Vec<BlockPos>> = frame
        .iter()
        .filter_map(|event| match event {
            WorldEvent::BlocksChanged(changes) => Some(changes.iter().map(|c| c.pos).collect()),
            _ => None,
        })
        .collect();
    let mut moved: Vec<BlockPos> = traps.into_iter().filter(|&pos| pos != spike).collect();
    moved.sort_unstable();
    assert_eq!(changed, [moved]);
    let after = cells(&t);
    for (was, cell) in before.into_iter().zip(after) {
        match was.kind {
            150 => assert_eq!(cell, was),
            157 => assert_eq!(cell.kind, 0),
            _ => assert_eq!((cell.kind, cell.data), (was.kind, was.data | 7 << 24)),
        }
    }
    // A column built now agrees, and the barricade's record is gone with it.
    let instance = t.registry.instance(world).unwrap();
    for (pos, cell) in traps.into_iter().zip(after) {
        let origin = column_origin(pos.x, pos.z);
        let blob = instance.column(origin, false).unwrap().unwrap().column;
        let column = KiwiColumn::decode(&kiwi::inflate_column(&blob).unwrap()).unwrap();
        let chunk = &column.chunks[usize::try_from(pos.y / 16).unwrap()];
        let local = [pos.x - origin[0], pos.y % 16, pos.z - origin[1]];
        let [lx, ly, lz] = local.map(|v| usize::try_from(v).unwrap());
        let index = ChunkCells::index(lx, ly, lz).unwrap();
        assert_eq!(chunk.cells.as_ref().unwrap().get(index), Some(cell));
        let records = chunk.records().unwrap().block_entities;
        let recorded = records.iter().any(|record| record.pos == local);
        assert_eq!(recorded, pos != barricade, "{pos}");
    }
    assert_eq!(instance.edit_count(), 0, "nothing for the store");
    // Off, the turrets shoot no more, though their slots come by 7.5 s.
    let mut shots = 0;
    while now < start + Duration::from_secs(8) {
        now += Duration::from_millis(40);
        let told = to(&t.registry.tick(now), 1);
        let trap_spawn = |event: &&WorldEvent| matches!(event, WorldEvent::AbilityEntitySpawned(view) if view.trap);
        shots += told.iter().filter(trap_spawn).count();
    }
    assert_eq!(shots, 0);
}

/// Where a shadow dungeon's wing lies ([`shadow_kits`]): its plug, on the room's socket, as a cell
/// of the room.
const WING: [i32; 3] = [9, 0, 0];
/// Its room's barricade, then its wing's, each as a cell of its piece.
const BARRICADES: [[i32; 3]; 2] = [[8, 1, 8], [2, 1, 2]];

/// A shadow dungeon in every biome, as an admin would place one ([`Kits::with_biomes`] sets its
/// draws by hand; a kit data/shadow_tower.yaml names is in no draw otherwise), made up but named
/// after one of that file's kits: a 9 × 9 room holding its boss's spot and an elite's, and a 3 × 3
/// wing at [`WING`] holding another elite's; each piece holds its [`BARRICADES`].
fn shadow_kits() -> Kits {
    kits_named(&libretrv_world::tower::TowerData::builtin().kits[0])
}

/// [`shadow_kits`]' dungeon under the kit name `name`.
fn kits_named(name: &str) -> Kits {
    let mut source = MemoryPieces::new();
    let tag = |number, pos| Joint {
        number,
        turns: 0,
        pos,
    };
    let mut piece = |name: &str, side: i32, plug, barricade, tags| {
        let path = PathBuf::from(format!("{name}.blueprint"));
        let floor = (0..side).flat_map(|x| (0..side).map(move |z| ([x, 0, z], 21)));
        let cells = floor.chain([(barricade, 157)]);
        let cells = cells.map(|(pos, kind)| PieceCell { pos, kind, data: 0 });
        let cells: Vec<_> = cells.collect();
        let shape = PieceShape {
            name: name.into(),
            path: path.clone(),
            plug: tag(plug, [0, 0, 0]),
            sockets: Vec::new(),
            tags,
            bounds: BoundingBox {
                min: [0, 0, 0],
                max: [side - 1, 1, side - 1],
            },
            collisions: Vec::new(),
            cells: cells.len(),
        };
        let cells = PieceCells {
            cells,
            ..PieceCells::default()
        };
        source.insert(path, cells);
        shape
    };
    let tags = vec![tag(4, [4, 1, 4]), tag(3, [1, 1, 7])];
    let mut room = piece("room", 9, 0, BARRICADES[0], tags);
    room.sockets.push(tag(1, WING));
    let wing = piece("wing", 3, 1, BARRICADES[1], vec![tag(3, [1, 1, 1])]);
    let pieces = [room, wing].map(|shape| KitPiece {
        shape: Arc::new(shape),
        quantity: 1,
        weight: 1.0,
    });
    let kit = Kit {
        name: name.into(),
        kind: KitKind::Lair,
        pieces: pieces.into(),
        bounds: None,
        skipped: Vec::new(),
        folder: String::new(),
        captured: false,
    };
    Kits::with_biomes(vec![(kit, Biome::ALL.to_vec())], Arc::new(source))
}

/// In any adventure dungeon, a shadow dungeon or a large one as Luminopolis's Command Centre (whose
/// two "minor" wings hold barricades, OBSERVED in the world.dungeons kit), a part's barricade goes
/// when its elite dies, and the rest at the clear.
#[test]
fn in_any_adventure_dungeon_a_parts_barricade_goes_when_its_elite_dies_and_the_rest_at_the_clear() {
    let both: [fn() -> Kits; 2] = [shadow_kits, || kits_named("luminopolis_commandcentre")];
    for kits in both {
        let (barricades, [at_elite, at_clear]) = opened(kits);
        assert_eq!(at_elite, [vec![barricades[0]]]);
        assert_eq!(at_clear, [vec![barricades[1]]]);
    }
}

/// A dungeon woken with room in the world's mobs for its boss alone leaves its lesser bosses
/// unborn, with no quest: the barricades that waited on them stand open from its wake, so that its
/// boss can be reached, and its death clears it.
#[test]
fn a_dungeon_woken_with_room_for_its_boss_alone_stands_its_barricades_open() {
    use libretrv_world::BlockPos;
    let kits = || kits_named("luminopolis_commandcentre");
    let mut t = harness_of(Store::open_in_memory().unwrap(), content_with_chest(), kits);
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let alice = PlayerSeed::new(t.account("Alice"));
    t.registry
        .join(&mut t.store, world, SessionId(1), alice)
        .unwrap();
    let ground = ground_of(TierWorld::of_row(&row).unwrap(), kits());
    let (_, dungeon) = ground.mapped_dungeons().remove(0);
    let [x, y, z] = dungeon.origin;
    let barricades = [0, 1].map(|part| {
        let [px, py, pz] = dungeon.layout.placed[part].at(BARRICADES[part]);
        BlockPos::new(x + px, y + py, z + pz)
    });
    let mut both = barricades.to_vec();
    both.sort_unstable();
    let spots = dungeon.spots();
    let (_, boss) = spots.iter().find(|(spot, _)| *spot == Spot::Boss).unwrap();
    // The world's mobs one short of full.
    let start = Instant::now();
    let held = |t: &Harness| t.registry.instance(world).unwrap().mob_count();
    while held(&t) + 1 < tuning().world.max_mobs {
        let fae = mob("fae", 50.0);
        t.registry.spawn_mobs(SessionId(1), fae, 1, start).unwrap();
    }
    step(&mut t, stand(*boss));
    let told = to(&t.registry.tick(start), 1);
    let born = told.iter().filter_map(|event| match event {
        WorldEvent::MobSpawned(view) => Some(view.home),
        _ => None,
    });
    assert_eq!(born.collect::<Vec<_>>(), [*boss]);
    let changed = told.iter().filter_map(|event| match event {
        WorldEvent::BlocksChanged(changes) => {
            let mut cells: Vec<BlockPos> = changes.iter().map(|c| c.pos).collect();
            cells.sort_unstable();
            Some(cells)
        }
        _ => None,
    });
    assert_eq!(changed.collect::<Vec<_>>(), [both]);
    let killed = t
        .registry
        .kill_mobs(SessionId(1), 8.0, true, start)
        .unwrap();
    assert_eq!(killed.killed.len(), 1);
    let told = to(&t.registry.tick(start + tuning().dungeons.check), 1);
    assert!(told.contains(&WorldEvent::DungeonsCleared));
}

/// In an adventure world of `kits`, its dungeon's [`BARRICADES`] and the cells each block change
/// turned to air (sorted) at the check after the room's elite died, then at the boss's: the clear.
fn opened(
    kits: fn() -> Kits,
) -> (
    [libretrv_world::BlockPos; 2],
    [Vec<Vec<libretrv_world::BlockPos>>; 2],
) {
    use libretrv_world::BlockPos;
    let store = Store::open_in_memory().unwrap();
    let mut t = harness_of(store, content_with_chest(), kits);
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let alice = PlayerSeed::new(t.account("Alice"));
    t.registry
        .join(&mut t.store, world, SessionId(1), alice)
        .unwrap();
    let ground = ground_of(TierWorld::of_row(&row).unwrap(), kits());
    let (_, dungeon) = ground.mapped_dungeons().remove(0);
    let [x, y, z] = dungeon.origin;
    let barricades = [0, 1].map(|part| {
        let [px, py, pz] = dungeon.layout.placed[part].at(BARRICADES[part]);
        BlockPos::new(x + px, y + py, z + pz)
    });
    let spot = |part, wanted| {
        let mut spots = dungeon.spots_of(part).into_iter();
        spots.find(|&(kind, _)| kind == wanted).unwrap().1
    };
    let (elite, boss) = (spot(0, Spot::Quest), spot(0, Spot::Boss));
    // From where a mob stands, a shot straight up meets it alone; what it tells.
    let shoot = |t: &mut Harness, at: [i32; 3], now| {
        let here = stand(at);
        step(t, here);
        let shot = Strike::Shot {
            origin: here,
            direction: [0.0, 1.0, 0.0],
        };
        let registry = &mut t.registry;
        let struck = registry.strike(SessionId(1), shot, Some(&BLOW), now, &everyone);
        let struck = struck.unwrap();
        assert_eq!(struck.hits, 1);
        to(&struck.events, 1)
    };
    let changed = |told: &[WorldEvent]| -> Vec<Vec<BlockPos>> {
        let changes = told.iter().filter_map(|event| match event {
            WorldEvent::BlocksChanged(changes) => {
                let mut cells: Vec<BlockPos> = changes.iter().map(|c| c.pos).collect();
                cells.sort_unstable();
                Some(cells)
            }
            _ => None,
        });
        changes.collect()
    };
    let start = Instant::now();
    step(&mut t, stand(elite));
    t.registry.tick(start);
    shoot(&mut t, elite, start);
    let now = start + tuning().dungeons.check;
    let told = to(&t.registry.tick(now), 1);
    let at_elite = changed(&told);
    assert!(!told.contains(&WorldEvent::DungeonsCleared));
    let mut told = shoot(&mut t, boss, now);
    told.extend(to(&t.registry.tick(now + tuning().dungeons.check), 1));
    assert!(told.contains(&WorldEvent::DungeonsCleared));
    (barricades, [at_elite, changed(&told)])
}

#[test]
fn a_blue_line_turret_looks_again_after_ten_seconds_then_shoots_on_its_slot() {
    use libretrv_world::{BlockPos, HitForm, HitKind};
    // No open-ground mob comes between Alice and the turrets.
    let content = without_open_ground(Arc::unwrap_or_clone(content_with_fireball()));
    let mut t = harness_with(Store::open_in_memory().unwrap(), Arc::new(content));
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let alice = PlayerSeed::new(t.account("Alice"));
    t.registry
        .join(&mut t.store, world, SessionId(1), alice)
        .unwrap();
    // A dungeon whose blue turret looks out over open ground for 31 blocks.
    let ground = ground(TierWorld::of_row(&row).unwrap());
    let open = |dungeon: &libretrv_world::dungeons::PlacedDungeon| {
        let [x, y, z] = dungeon.origin;
        let [px, py, pz] = dungeon.layout.placed[0].at(TRAPS[0].0);
        let (x, y, z) = (x + px, y + py, z + pz);
        let [fx, _, fz] =
            libretrv_world::dungeons::turn([0, 0, 1], (ground.cell(x, y, z).data >> 27 & 3) as u8);
        (1..=31).all(|k| !ground.solid(x + fx * k, y, z + fz * k))
    };
    let mapped = ground.mapped_dungeons();
    let (_, dungeon) = mapped.into_iter().find(|(_, d)| open(d)).unwrap();
    let [x, y, z] = dungeon.origin;
    let instance = t.registry.instance(world).unwrap();
    // A turret's cell and the way its front looks.
    let turret = |trap: usize| {
        let [px, py, pz] = dungeon.layout.placed[0].at(TRAPS[trap].0);
        let pos = BlockPos::new(x + px, y + py, z + pz);
        let cell = instance.cell_at(pos, false).unwrap();
        (
            pos,
            libretrv_world::dungeons::turn([0, 0, 1], (cell.data >> 27 & 3) as u8),
        )
    };
    let ((blue, front), (_, red)) = (turret(0), turret(5));
    assert_eq!(red, front.map(|k| -k), "turned");
    let [fx, fy, fz] = front;
    let muzzle = BlockPos::new(blue.x + fx, blue.y + fy, blue.z + fz);
    // Alice `away` blocks out of the blue one's front, on its floor.
    let before = |away: i32| {
        let at = blue.to_array().map(|at| at as f32);
        [0, 1, 2].map(|k| at[k] + [0.5, 0.0, 0.5][k] + (front[k] * away) as f32)
    };
    let max = t.registry.player_health(SessionId(1)).unwrap().max;
    step(&mut t, before(31));
    // Woken at the clock's start, each first looks at its slot: the blue one at 3 s, the period's
    // start, the red one 1.5 s later. 31 blocks off, Alice holds them back, and they look again 10 s
    // later, when she stands 20 blocks off. At 16 s she puts a block in front of the blue one, which
    // then holds fire. Their shots by time, out of each one's front:
    let start = Instant::now();
    let (mut shots, mut hurts, mut told) = (Vec::new(), Vec::new(), Vec::new());
    for ms in (0..=20_000).step_by(20) {
        if ms == 8_000 {
            step(&mut t, before(20));
        }
        if ms == 16_000 {
            t.edit(1, muzzle, STONE).unwrap();
        }
        let events = to(&t.registry.tick(start + Duration::from_millis(ms)), 1);
        for event in &events {
            match event {
                WorldEvent::AbilityEntitySpawned(view) if view.trap => {
                    assert_eq!(view.prefab, FIREBALL);
                    shots.push((ms, view.velocity, view.entity));
                }
                WorldEvent::PlayerHurt {
                    attacker: EntityId(0),
                    kind: HitKind::Trap,
                    form:
                        HitForm::Effect {
                            names_holder: false,
                            flags: 0,
                        },
                    amount,
                    ..
                } => hurts.push((amount / max * 100.0).round()),
                _ => {}
            }
        }
        told.extend(events);
    }
    let along = |way: [i32; 3]| Some(way.map(|k| k as f32 * 10.0));
    let times = shots.iter().map(|&(at, velocity, _)| (at, velocity));
    assert_eq!(
        times.collect::<Vec<_>>(),
        [
            (13_000, along(front)),
            (14_500, along(red)),
            (15_000, along(front)),
            (16_500, along(red)),
            (19_500, along(red))
        ]
    );
    assert_eq!(hurts, [22.0, 22.0], "the blue one's");
    // The first, stopped by her, goes with no stop told: on a player, a removal alone.
    let first = shots[0].2;
    let stopped = told
        .iter()
        .any(|event| matches!(event, WorldEvent::BulletStopped { bullet, .. } if *bullet == first));
    let gone = told.iter().any(
        |event| matches!(event, WorldEvent::AbilityEntityGone { entity, .. } if *entity == first),
    );
    assert_eq!((stopped, gone), (false, true));
}

/// `content` whose open ground holds no mobs, the dungeons' own standing as before: the zone
/// spawns keep only the kinds a content's `mob_kinds` holds, every kind if it holds none
/// (`is_known` in instance.rs's `tick_spawner`), and this one holds only the Spike Walker, whom no
/// open ground holds.
fn without_open_ground(mut content: libretrv_world::WorldContent) -> libretrv_world::WorldContent {
    use libretrv_world::mobs::{MobKind, MobRole};
    let data = libretrv_world::data::Data::builtin();
    let titan = data.by_prefab("npc/shadowtitan/spikewalker").unwrap();
    let seed = content.mob_seed(titan, 0, MobRole::Boss);
    let kind = MobKind {
        attack: seed.attack,
        bounds: seed.bounds,
        gravity: seed.gravity,
        reach: seed.reach,
        moves: Vec::new(),
        plan: None,
        zone_plan: None,
        prefab: Arc::default(),
        body: None,
        hit: None,
        walks: true,
        stance: libretrv_world::mobs::Stance::Walks,
    };
    content.mob_kinds.insert(titan, kind);
    content
}

/// `content` with every roster mob a chaser ([`libretrv_world::mobs::MobAttack::Chase`]): they
/// come round a player and never swing at her.
fn chasers_only(mut content: libretrv_world::WorldContent) -> libretrv_world::WorldContent {
    use libretrv_world::mobs::{MobAttack, MobKind, MobRole};
    let data = libretrv_world::data::Data::builtin();
    for (mob, _) in data.roster() {
        let seed = content.mob_seed(mob, 0, MobRole::Boss);
        let kind = MobKind {
            attack: MobAttack::Chase,
            bounds: seed.bounds,
            gravity: seed.gravity,
            reach: seed.reach,
            moves: Vec::new(),
            plan: None,
            zone_plan: None,
            prefab: Arc::default(),
            body: None,
            hit: None,
            walks: true,
            stance: libretrv_world::mobs::Stance::Walks,
        };
        content.mob_kinds.insert(mob, kind);
    }
    content
}

#[test]
fn a_red_mortar_lobs_at_the_player_8_blocks_off_and_its_blast_spares_the_mobs_round_her() {
    use libretrv_content::tables::{
        AbilityUse, AbilityUses, BARE_EFFECT_COMPONENT, Effect, EffectBase, EffectDetail,
        Explosion, ITEM_EFFECTS_USE, ItemEffects, MeleeShape, Prefab, Prefabs, Projectile, Spawner,
        UseKind,
    };
    use libretrv_world::{HitForm, HitKind};
    const BOMB: &str = "abilities/environment/trap_aimed_bomb_projectile";
    const BLAST: &str = "abilities/environment/trap_aimed_bomb_explosion";
    // The install's (FACT): the bomb, of team 2, falls at 10, meets players' bodies and lands
    // nothing; its blast, of team 0, takes 5 % + 15 within 2.75 blocks, a spell.
    let mut projectile = Projectile::default();
    (projectile.group, projectile.impact_at_contact) = (64, true);
    let mut hit = projectile.hit.clone();
    projectile.hit.hit.damage_type = -1;
    (hit.hit.health_share, hit.hit.flat, hit.hit.damage_type) = (0.05, 15, 1);
    let spawner = Spawner {
        prefab: BLAST.into(),
        ..Spawner::default()
    };
    let bomb = Prefab {
        path: BOMB.into(),
        components: vec![0x2E, 0xAE, 0x146],
        projectile: Some(Box::new(projectile)),
        gravity: Some(-10.0),
        team: Some(2),
        spawner: Some(Box::new(spawner)),
        ..Default::default()
    };
    let shape = Some(MeleeShape::Sphere { radius: 2.75 });
    let explosion = Explosion {
        hit,
        shape,
        offset: [0.0; 3],
        max_targets: 100,
        removes: true,
    };
    let blast = Prefab {
        path: BLAST.into(),
        components: vec![0x2E, 0xB2],
        explosion: Some(Box::new(explosion)),
        team: Some(0),
        ..Default::default()
    };
    // A charm whose wearer holds `noaggro` (made up).
    const CHARM: &str = "abilities/test/noaggro_charm";
    let base = EffectBase {
        world_check: true,
        duration: f32::MIN,
        player_factor: 1.0,
        unique: false,
        immunity: Vec::new(),
        removable: false,
        factor: 1.0,
    };
    let noaggro = Prefab {
        path: "abilities/test/noaggro".into(),
        components: vec![BARE_EFFECT_COMPONENT],
        effect: Some(Effect {
            component: BARE_EFFECT_COMPONENT,
            base,
            detail: EffectDetail::Bare,
        }),
        tags: vec!["noaggro".into()],
        ..Default::default()
    };
    let charm = AbilityUse {
        path: CHARM.into(),
        components: vec![ITEM_EFFECTS_USE],
        kind: UseKind::ItemEffects(ItemEffects {
            effects: vec![noaggro.path.clone()],
            casts: false,
        }),
        ..AbilityUse::default()
    };
    let prefabs = Prefabs::from_prefabs([bomb, blast, noaggro]);
    let uses = AbilityUses::from_uses([charm]).with_readiness(&prefabs);
    // Its mobs come round her but never swing, so no mob's hit opens her hit window before the
    // blast.
    let content = chasers_only(Arc::unwrap_or_clone(content())).with_prefabs(prefabs);
    let mut t = harness_with(
        Store::open_in_memory().unwrap(),
        Arc::new(content.with_abilities(uses)),
    );
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    // Strong enough to outlast the room's mobs.
    let alice = PlayerSeed::new(t.account("Alice")).with_max_health(100_000.0);
    t.registry
        .join(&mut t.store, world, SessionId(1), alice)
        .unwrap();
    let (_, dungeon) = ground_of(TierWorld::of_row(&row).unwrap(), kits())
        .mapped_dungeons()
        .remove(0);
    // Alice stands still in the room 8 blocks in front of the red mortar, its mobs coming round her.
    let [x, y, z] = dungeon.layout.placed[0].at([7, 1, 8]);
    let [ox, oy, oz] = dungeon.origin.map(|k| k as f32);
    step(
        &mut t,
        [ox + x as f32 + 0.5, oy + y as f32, oz + z as f32 + 0.5],
    );
    let start = Instant::now();
    let max = t.registry.player_health(SessionId(1)).unwrap().max;
    // She wears the charm for the first 5 s, so the blue mortar beside, its slot the period's
    // start, holds fire at 4 s.
    let mut told = Vec::new();
    for ms in (0..8_000).step_by(40) {
        let at = start + Duration::from_millis(ms);
        let worn = match ms {
            0 => Some(vec![(1, CHARM.to_owned())]),
            5_000 => Some(Vec::new()),
            _ => None,
        };
        if let Some(worn) = worn {
            told.extend(to(&t.registry.wear(SessionId(1), worn, Vec::new(), at), 1));
        }
        told.extend(to(&t.registry.tick(at), 1));
    }
    let spawns: Vec<_> = told
        .iter()
        .filter_map(|event| match event {
            WorldEvent::AbilityEntitySpawned(view) => Some(view),
            _ => None,
        })
        .collect();
    let [bomb, blast] = spawns[..] else {
        panic!("{spawns:?}");
    };
    // The bomb at its first slot, 2 s into the 4 s period, with its prefab's team, 10 blocks a
    // second for 4 s.
    assert_eq!(
        (bomb.prefab.as_str(), bomb.trap, bomb.team),
        (BOMB, true, 2)
    );
    let six = start + Duration::from_secs(6);
    assert_eq!(
        (bomb.life, bomb.mask, bomb.start),
        (Some(4.0), Some(11), six)
    );
    let speed = bomb
        .velocity
        .unwrap()
        .map(|k| k * k)
        .iter()
        .sum::<f32>()
        .sqrt();
    assert!((speed - 10.0).abs() < 1e-3);
    // Its blast takes its team, 2 over its prefab's 0, hits her in its own name and spares the
    // mobs, one of which stood in it.
    assert_eq!(
        (blast.prefab.as_str(), blast.trap, blast.team),
        (BLAST, true, 2)
    );
    let hurts: Vec<(EntityId, f64)> = told
        .iter()
        .filter_map(|event| match event {
            WorldEvent::PlayerHurt {
                attacker,
                kind: HitKind::Trap,
                form: HitForm::Direct,
                amount,
                ..
            } => Some((*attacker, *amount)),
            _ => None,
        })
        .collect();
    assert_eq!(hurts, [(blast.entity, (max * 0.05).floor() + 15.0)]);
    assert!(
        !told
            .iter()
            .any(|event| matches!(event, WorldEvent::MobHit { .. }))
    );
    // Where each mob stood as the blast came.
    let blasted = told.iter().position(
        |event| matches!(event, WorldEvent::AbilityEntitySpawned(view) if view.entity == blast.entity),
    );
    let mut last = std::collections::BTreeMap::new();
    for event in &told[..blasted.unwrap()] {
        if let WorldEvent::MobMoved {
            mob,
            position,
            velocity,
            ..
        } = event
        {
            last.insert(*mob, (*position, *velocity));
        }
    }
    let inside = |&(at, v): &([f32; 3], [f32; 3])| {
        let off = (0..3).map(|k| (at[k] - blast.position[k]).powi(2));
        v == [0.0; 3] && off.sum::<f32>().sqrt() < 2.75
    };
    assert!(last.values().any(inside), "{last:?}");
}

#[test]
fn a_falling_trap_warns_as_the_player_walks_under_it_and_drops_its_bomb_a_second_later() {
    use libretrv_content::kiwi::{self, ChunkCells, KiwiColumn};
    use libretrv_content::tables::{Prefab, Prefabs, Projectile};
    use libretrv_world::{Block, BlockPos, column_origin};
    const BOMB: &str = "abilities/environment/trap_falling";
    // The install's bomb falls at 20 (FACT); made up, it lands nothing.
    let bomb = Prefab {
        path: BOMB.into(),
        components: vec![0x2E, 0xAE],
        projectile: Some(Box::new(Projectile::default())),
        gravity: Some(-20.0),
        ..Default::default()
    };
    let content = Arc::unwrap_or_clone(content());
    let content = Arc::new(content.with_prefabs(Prefabs::from_prefabs([bomb])));
    let mut t = harness_with(Store::open_in_memory().unwrap(), content);
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let alice = PlayerSeed::new(t.account("Alice")).with_max_health(100_000.0);
    t.registry
        .join(&mut t.store, world, SessionId(1), alice)
        .unwrap();
    let (_, dungeon) = ground_of(TierWorld::of_row(&row).unwrap(), kits())
        .mapped_dungeons()
        .remove(0);
    let (placed, [x, y, z]) = (dungeon.layout.placed[0], dungeon.origin);
    let cell_of = |pos| {
        let [px, py, pz] = placed.at(pos);
        BlockPos::new(x + px, y + py, z + pz)
    };
    let feet = |pos| {
        let [x, y, z] = cell_of(pos).to_array().map(|k| k as f32);
        [x + 0.5, y, z + 0.5]
    };
    let trap = cell_of(TRAPS[4].0);
    let instance = t.registry.instance(world).unwrap();
    let before = instance.cell_at(trap, false).unwrap();
    // Alice stands 2 blocks beside the box under it, then walks in 2 s on.
    step(&mut t, feet([6, 1, 6]));
    let start = Instant::now();
    let (mut changes, mut bombs) = (Vec::new(), Vec::new());
    for ms in (0..4_000).step_by(40) {
        if ms == 2_000 {
            step(&mut t, feet([2, 1, 6]));
        }
        for event in to(&t.registry.tick(start + Duration::from_millis(ms)), 1) {
            match event {
                WorldEvent::BlocksChanged(changed) if changed.iter().any(|c| c.pos == trap) => {
                    let instance = t.registry.instance(world).unwrap();
                    let cell = instance.cell_at(trap, false).unwrap();
                    changes.push((ms, cell.kind, cell.data));
                }
                WorldEvent::AbilityEntitySpawned(view) if view.trap => bombs.push((ms, view)),
                _ => {}
            }
        }
    }
    // Its warning, value 1, then 1 s later air keeping that value, and its bomb drops from the
    // middle of its bottom face drifting along its front.
    assert_eq!(changes, [(2_000, 156, before.data + 1), (3_000, 0, 1)]);
    let [(3_000, bomb)] = &bombs[..] else {
        panic!("{bombs:?}");
    };
    let [bx, by, bz] = trap.to_array().map(|k| k as f32);
    assert_eq!(
        (bomb.prefab.as_str(), bomb.position),
        (BOMB, [bx + 0.5, by, bz + 0.5])
    );
    let front = libretrv_world::dungeons::turn([0, 0, 1], (before.data >> 27 & 3) as u8);
    let drift = front.map(|k| k as f32 * 0.1);
    assert_eq!(
        (bomb.velocity, bomb.mask, bomb.life),
        (Some(drift), Some(11), None)
    );
    // A column built now shows the air without the trap's record, and so it stays under the
    // block Alice puts there.
    let shown = |t: &Harness| {
        let instance = t.registry.instance(world).unwrap();
        let origin = column_origin(trap.x, trap.z);
        let blob = instance.column(origin, false).unwrap().unwrap().column;
        let column = KiwiColumn::decode(&kiwi::inflate_column(&blob).unwrap()).unwrap();
        let chunk = &column.chunks[usize::try_from(trap.y / 16).unwrap()];
        let local = [trap.x - origin[0], trap.y % 16, trap.z - origin[1]];
        let [lx, ly, lz] = local.map(|v| usize::try_from(v).unwrap());
        let index = ChunkCells::index(lx, ly, lz).unwrap();
        let kind = chunk.cells.as_ref().unwrap().get(index).unwrap().kind;
        let records = chunk.records().unwrap().block_entities;
        (kind, records.iter().any(|record| record.pos == local))
    };
    assert_eq!(shown(&t), (0, false));
    let instance = t.registry.instance(world).unwrap();
    assert_eq!(instance.edit_count(), 0, "nothing for the store");
    t.edit(1, trap, STONE).unwrap();
    let (kind, recorded) = shown(&t);
    assert!(kind != 0 && !recorded, "{kind}");
    // Alice takes another dungeon's falling trap away: its bomb drops at once.
    let (_, other) = ground(TierWorld::of_row(&row).unwrap())
        .mapped_dungeons()
        .remove(1);
    let [px, py, pz] = other.layout.placed[0].at(TRAPS[4].0);
    let [ox, oy, oz] = other.origin;
    let taken = t.edit(1, BlockPos::new(ox + px, oy + py, oz + pz), Block::Air);
    let dropped = to(&taken.unwrap().events, 1).into_iter().filter(
        |event| matches!(event, WorldEvent::AbilityEntitySpawned(view) if view.prefab == BOMB),
    );
    assert_eq!(dropped.count(), 1);
}

#[test]
fn a_vanishing_block_a_player_touches_from_the_side_turns_to_air_3_7_s_later() {
    use libretrv_content::kiwi::{self, ChunkCells, KiwiColumn};
    use libretrv_world::{BlockPos, block_kinds::variant, column_origin, motion::PLAYER_BOUNDS};
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let alice = PlayerSeed::new(t.account("Alice"));
    t.registry
        .join(&mut t.store, world, SessionId(1), alice)
        .unwrap();
    let (_, dungeon) = ground_of(TierWorld::of_row(&row).unwrap(), kits())
        .mapped_dungeons()
        .remove(0);
    let placed = dungeon.layout.placed[0];
    let (at, beside) = (placed.at(VANISHING), placed.at([1, 1, 4]));
    let [x, y, z] = [0, 1, 2].map(|k| dungeon.origin[k] + at[k]);
    let block = BlockPos::new(x, y, z);
    let instance = t.registry.instance(world).unwrap();
    let before = instance.cell_at(block, false).unwrap();
    assert_eq!(before.kind, 154);
    // Alice beside it on the floor, her box 0.005 off its side.
    let off = 0.505 + PLAYER_BOUNDS[0] / 2.0;
    let out = [beside[0] - at[0], beside[2] - at[2]].map(|k| k as f32 * off);
    let feet = Position::new(x as f32 + 0.5 + out[0], y as f32, z as f32 + 0.5 + out[1]);
    let start = Instant::now();
    t.registry
        .move_player_at(SessionId(1), feet, Rotation::default(), [0.0; 3], start)
        .unwrap();
    let mut changes = Vec::new();
    for ms in (0..5_000).step_by(50) {
        for event in to(&t.registry.tick(start + Duration::from_millis(ms)), 1) {
            if let WorldEvent::BlocksChanged(changed) = event
                && changed.iter().any(|c| c.pos == block)
            {
                let cell = t.registry.instance(world).unwrap().cell_at(block, false);
                changes.push((ms, cell.map(|cell| (cell.kind, cell.data))));
            }
        }
    }
    // 3.7 s on, air keeping its value; a column built now agrees, and the store holds nothing.
    let air = Some((0, variant(before.data)));
    assert_eq!(changes, [(3_700, air)]);
    let instance = t.registry.instance(world).unwrap();
    let origin = column_origin(x, z);
    let blob = instance.column(origin, false).unwrap().unwrap().column;
    let column = KiwiColumn::decode(&kiwi::inflate_column(&blob).unwrap()).unwrap();
    let chunk = &column.chunks[usize::try_from(y / 16).unwrap()];
    let [lx, ly, lz] = [x - origin[0], y % 16, z - origin[1]].map(|v| usize::try_from(v).unwrap());
    let index = ChunkCells::index(lx, ly, lz).unwrap();
    let shown = chunk.cells.as_ref().unwrap().get(index);
    let shown = shown.map(|cell| (cell.kind, cell.data));
    assert_eq!(shown, air);
    assert_eq!(instance.edit_count(), 0, "nothing for the store");
}

/// Alice (session 1) in a world of zone level `zone` and `content`, [`content_for_shots`]'s, her
/// bullets at their shooter's speed, after her blows felled its dungeon's boss: the world, her
/// entity, the chest the boss left and where, and when it came.
fn chest_world(
    content: Arc<libretrv_world::WorldContent>,
    zone: u8,
) -> (Harness, WorldId, EntityId, (EntityId, [f32; 3]), Instant) {
    chest_world_of(content, zone, kits)
}

/// [`chest_world`], its dungeons of `kits`.
fn chest_world_of(
    content: Arc<libretrv_world::WorldContent>,
    zone: u8,
    kits: fn() -> Kits,
) -> (Harness, WorldId, EntityId, (EntityId, [f32; 3]), Instant) {
    let mut t = harness_of(Store::open_in_memory().unwrap(), content, kits);
    let zone = ZoneLevel::new(zone).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let mut seed = PlayerSeed::new(t.account("Alice"));
    // Its bullets at their shooter's speed.
    seed.base_stats[27] = 1.0;
    let joined = t.registry.join(&mut t.store, world, SessionId(1), seed);
    let shooter = joined_entity(&joined.unwrap(), 1);
    let (_, dungeon) = ground_of(TierWorld::of_row(&row).unwrap(), kits())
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
        let struck = t
            .registry
            .strike(SessionId(1), Strike::Ability, Some(&BLOW), now, &everyone)
            .unwrap();
        let mut told = to(&struck.events, 1);
        told.extend(to(&t.registry.tick(now), 1));
        chest = told.into_iter().find_map(|event| match event {
            WorldEvent::PropSpawned {
                entity,
                prop: Prop::Chest(..),
                position,
                ..
            } => Some((entity, position)),
            _ => None,
        });
    }
    (t, world, shooter, chest.unwrap(), now)
}

/// A chest breaks at its hits by strike and bullet on its prefab's box (FACT
/// `chest_quest_standard_small`, FACT `chest_quest_shadow`).
#[test]
fn a_chest_breaks_at_its_third_hit_by_a_strike_and_by_an_engine_bullet() {
    use libretrv_world::{
        HitKind, abilities::AbilityInput, ability_entities::ShotHit, combat::SHOT_RADIUS,
    };
    let (mut t, _, shooter, (chest, at), now) = chest_world(content_for_shots(1.0, 3.0), 1);
    let hits = |chest: EntityId, events: &[WorldEvent]| -> Vec<(HitKind, u8)> {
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
    // 2. A swing reaches the mob and the chest: the mob, the chest, then the settled kill's
    // experience.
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
    assert!(died < struck && struck < gained, "{second:?}");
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
    let made = [&first, &second, &third, &input, &ticks].map(|events| hits(chest, events));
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
    // 5. The shadow chest's box: a bullet 0.1 over its lid passes, ten into its side, at its top
    // corner (1.4 up, 0.7 aside) and its foot (0.1 up) by turns, open it.
    let (mut t, _, _, (chest, at), now) = chest_world(content_for_shots(1.5, 10.0), 1);
    let later = |ms| now + Duration::from_millis(ms);
    step(&mut t, [at[0] - 2.5, at[1], at[2]]);
    let begin = AbilityInput::Begin {
        item: 77,
        counter: 1,
        path: SHOOTER.into(),
        hit: ShotHit::Full,
    };
    t.registry.ability_input(SessionId(1), begin, later(10));
    let mut shoot = |[height, aside]: [f32; 2], ms: u64| {
        let fired = AbilityInput::Shot {
            counter: 1,
            origin: [at[0] - 2.5, at[1] + height, at[2] + aside],
            direction: [1.0, 0.0, 0.0],
        };
        let mut told = to(&t.registry.ability_input(SessionId(1), fired, later(ms)), 1);
        for tick in 1..=4 {
            told.extend(to(&t.registry.tick(later(ms + tick * 40)), 1));
        }
        hits(chest, &told)
    };
    assert_eq!(shoot([1.6, 0.0], 100), []);
    let mut side = Vec::new();
    for (aim, n) in [[1.4, 0.7], [0.1, 0.0]].into_iter().cycle().zip(1..=10) {
        side.extend(shoot(aim, 100 + n * 200));
    }
    assert_eq!(
        side,
        (0..10).rev().map(|left| (shot, left)).collect::<Vec<_>>()
    );
    // Where `TRV_INSTALL` names one, its shadow chest's box and its totem's capsule are read.
    let Some(root) = std::env::var_os("TRV_INSTALL") else {
        return;
    };
    let install = libretrv_content::Install::open(root).expect("the install opens");
    let body = |prop| {
        let path = libretrv_world::data::Data::builtin().prop_prefab(prop);
        let data = install
            .read(&format!("prefabs/{path}.binfab"))
            .expect("held");
        let prefab = libretrv_content::tables::Prefab::read(path, &data).expect("a prefab");
        let body = prefab.rigid_body.expect("a body");
        (body.aabb, body.capsule.map(|capsule| capsule.radius))
    };
    assert_eq!(body(Prop::ShadowChest), (Some([1.5; 3]), None));
    assert_eq!(body(Prop::Skulls), (None, Some(1.0)));
}

#[test]
fn in_a_pvp_world_a_hit_lands_on_the_mobs_then_the_players_then_the_chest_one_of_its_3() {
    use libretrv_world::{abilities::AbilityInput, ability_entities::ShotHit};
    let (mut t, world, alice, (chest, at), now) = chest_world(content_for_shots(1.0, 3.0), 1);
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
    // 2. Her ability, past Bob's hit window, reaches the three: the fae, then Bob, then the chest.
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
            later(600),
            &everyone,
        )
        .unwrap();
    assert_eq!(landed(to(&struck.events, 1)), ["mob", "player", "chest 1"]);
}

/// A lair chest broken at zone level 8 gives each player near it in its dungeon its own two
/// pieces, which its own class wears, and its own roll of the chest's tags with its find; one past
/// the chest's reach gets nothing.
#[test]
fn a_chest_gives_each_player_near_in_its_dungeon_its_own_pieces_for_its_class_and_tag_roll() {
    use libretrv_content::tables::{ClassGear, Equip, Gear, ItemCatalog, ItemDef, Prefab, Prefabs};
    use libretrv_content::tables::{item_type, prefab_key, slot_type};
    use libretrv_world::loot_tags::{Found, LootTags};
    use libretrv_world::{ItemData, data::DropRarity};
    const BOX: &str = "item/lootbox/zq_box";
    let chest = Prefab {
        path: prefab_key(libretrv_world::data::Data::builtin().prop_prefab(LAIR_CHEST)),
        stats: Some(vec![0.0, 0.0, 3.0]),
        tags: vec!["zq_drop".into()],
        loot: Some(LAIR_LOOT),
        ..Default::default()
    };
    let tags = LootTags::parse(
        "zq_drop: [{chance: 100, items: {item/lootbox/zq_box: [1, 1]},
                    found: {particles: zq.pkfx, sound: zq_sound, text: $ZqFound}}]",
    );
    let piece = |path: &str, kind, slot| ItemDef {
        category: "Equipment".into(),
        name_key: format!("$prefabs_loot_{}_name", path.replace('/', "_")),
        item_type: kind,
        equip: Some(Equip {
            slot_type: slot,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        gear: Some(Gear {
            level_requirement: 0,
            upgrades: 0,
            level: 0,
            rolls: Vec::new(),
            effects: String::new(),
            bound: true,
        }),
        ..ItemDef::new(path)
    };
    let (hat, sword, staff) = (
        "equipment/zq_hat",
        "equipment/zq_sword",
        "equipment/zq_staff",
    );
    let zq_box = ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(BOX)
    };
    let items = vec![
        piece(hat, item_type::HAT, slot_type::HAT),
        piece(sword, item_type::WEAPON_MELEE, slot_type::WEAPON),
        piece(staff, item_type::WEAPON_STAFF, slot_type::WEAPON),
        zq_box,
    ];
    let wears = |kind| ClassGear {
        item_types: vec![kind],
        ..ClassGear::default()
    };
    let class_gear = [
        ("knight".into(), wears(item_type::WEAPON_MELEE)),
        ("icemage".into(), wears(item_type::WEAPON_STAFF)),
    ];
    let content = Arc::unwrap_or_clone(content()).with_prefabs(Prefabs::from_prefabs([chest]));
    let content = content.with_items(ItemCatalog::from_items(items));
    let content = content.with_class_gear(class_gear.into_iter().collect());
    let content = Arc::new(content.with_loot_tags(tags.unwrap()));
    let class = |key| content.classes.by_key(key).unwrap().id;
    let (mut t, world, alice, (_, at), now) = chest_world(Arc::clone(&content), 8);
    // Alice a knight beside the chest; Bob an ice mage 10 blocks over it and Carol 60, both in
    // its dungeon's columns.
    t.registry
        .switch_class(&mut t.store, SessionId(1), class("knight"))
        .unwrap();
    step(&mut t, [at[0] + 0.5, at[1], at[2]]);
    let mut entities = vec![alice];
    for (session, name, up) in [(2, "Bob", 10.0), (3, "Carol", 60.0)] {
        let seed = PlayerSeed::new(t.account(name));
        let joined = t
            .registry
            .join(&mut t.store, world, SessionId(session), seed);
        entities.push(joined_entity(&joined.unwrap(), session));
        let over = Position::new(at[0], at[1] + up, at[2]);
        t.registry
            .move_player(SessionId(session), over, Rotation::default(), [0.0; 3])
            .unwrap();
    }
    t.registry
        .switch_class(&mut t.store, SessionId(2), class("icemage"))
        .unwrap();
    let mut told = Vec::new();
    for hit in 1..=3 {
        let at = now + Duration::from_millis(500 * hit);
        let swing = Strike::Swing { yaw: None };
        let struck = t.registry.strike(SessionId(1), swing, None, at, &everyone);
        told.extend(struck.unwrap().events);
    }
    // Each one's waiting pieces and collected boxes, as Alice is told of every cube, and the
    // finds each is told.
    let pieces = |owner| -> Vec<(String, i64)> {
        let cubes = told.iter().filter_map(|outgoing| match &outgoing.event {
            WorldEvent::LootSpawned(cube) if outgoing.to == SessionId(1) && cube.owner == owner => {
                let ItemData::Gear(gear) = &cube.data else {
                    panic!("no rolled piece: {cube:?}");
                };
                assert!(!cube.collects_itself, "it waits for Loot");
                Some((cube.prefab.clone(), gear.rarity))
            }
            _ => None,
        });
        cubes.collect()
    };
    let boxes = |owner| {
        let collected = told.iter().filter(|outgoing| {
            matches!(&outgoing.event, WorldEvent::LootCollected(cube)
                if outgoing.to == SessionId(1) && cube.owner == owner && cube.prefab == BOX)
        });
        collected.count()
    };
    let finds = |session| {
        let found = told.iter().filter(|outgoing| {
            outgoing.to == SessionId(session) && matches!(outgoing.event, WorldEvent::ItemFound(_))
        });
        found
            .map(|outgoing| outgoing.event.clone())
            .collect::<Vec<_>>()
    };
    let gear = &libretrv_world::data::Data::builtin().loot().gear;
    let row = gear.rarity.iter().find(|row| row.zones[1] >= 8).unwrap();
    let drawn = |rarity: i64| {
        let of = |weights: &std::collections::BTreeMap<DropRarity, u32>| {
            weights.contains_key(&DropRarity::Is(rarity))
        };
        of(&row.weights.weights)
            || row.weights.weights.contains_key(&DropRarity::Shadow) && of(&gear.shadow.weights)
    };
    let found = WorldEvent::ItemFound(Found {
        particles: "zq.pkfx".into(),
        sound: "zq_sound".into(),
        text: "$ZqFound".into(),
    });
    for (session, own) in [(1, sword), (2, staff)] {
        let mine = pieces(entities[session - 1]);
        assert_eq!(mine.len(), 2, "{mine:?}");
        assert!(
            mine.iter()
                .all(|(item, _)| [hat, own].contains(&item.as_str())),
            "{mine:?}"
        );
        assert!(mine.iter().all(|&(_, rarity)| drawn(rarity)), "{mine:?}");
        assert_eq!(boxes(entities[session - 1]), 1);
        assert_eq!(finds(session as u64), std::slice::from_ref(&found));
    }
    assert_eq!((pieces(entities[2]).len(), boxes(entities[2])), (0, 0));
    assert!(finds(3).is_empty());
}

/// A lair chest's pieces at zone level 8 each wear a style of the Legendary group, the rarity
/// they were drawn at, or of the group of the chest's biome, about as often (data/loot.yaml's
/// `gear.looks`), and never one of a costume's, a style vault's or a style in progress, though
/// the hat pool holds them.
#[test]
fn a_chests_pieces_wear_their_rarity_s_or_their_biome_s_styles_alone() {
    use libretrv_content::tables::{Appearance, Equip, Gear, ItemCatalog, ItemDef, LootSpec};
    use libretrv_content::tables::{Prefab, Prefabs, appearance_type, item_type};
    use libretrv_content::tables::{prefab_key, slot_type};
    let data = libretrv_world::data::Data::builtin();
    let chest = Prefab {
        path: prefab_key(data.prop_prefab(LAIR_CHEST)),
        stats: Some(vec![0.0, 0.0, 3.0]),
        loot: Some(LootSpec {
            count: 40.0,
            ..LAIR_LOOT
        }),
        ..Default::default()
    };
    let hat = ItemDef {
        category: "Equipment".into(),
        name_key: "$prefabs_loot_hat_zq_name".into(),
        item_type: item_type::HAT,
        equip: Some(Equip {
            slot_type: slot_type::HAT,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        gear: Some(Gear {
            level_requirement: 0,
            upgrades: 0,
            level: 0,
            rolls: Vec::new(),
            effects: String::new(),
            bound: true,
        }),
        ..ItemDef::new("equipment/zq_hat")
    };
    // One hat style in each rarity's and biome's group, and in three groups no piece may wear.
    let looks = &data.loot().gear.looks;
    let barred = ["Costume Hat Styles", "Hat Style Vault", "InProgress"].map(String::from);
    let groups = (looks.rarities.values().chain(looks.biomes.values()))
        .cloned()
        .chain(barred);
    let style = |group: &str| Appearance {
        blueprint: format!("{group}.blueprint"),
        name_key: format!("$zq_{group}_name"),
        description_key: String::new(),
        appearance_type: appearance_type::HAT,
        tags: Vec::new(),
        prefab: String::new(),
    };
    let groups = groups
        .map(|group| (group.clone(), vec![style(&group)]))
        .collect();
    let content = Arc::unwrap_or_clone(content()).with_prefabs(Prefabs::from_prefabs([chest]));
    let mut content = content.with_items(ItemCatalog::from_items(vec![hat]));
    content.style_groups = [(item_type::HAT, groups)].into();
    let (mut t, world, alice, (_, at), now) = chest_world(Arc::new(content), 8);
    step(&mut t, [at[0] + 0.5, at[1], at[2]]);
    let mut told = Vec::new();
    for hit in 1..=3 {
        let at = now + Duration::from_millis(500 * hit);
        let swing = Strike::Swing { yaw: None };
        let struck = t.registry.strike(SessionId(1), swing, None, at, &everyone);
        told.extend(to(&struck.unwrap().events, 1));
    }
    // Each piece's group, by its style's model.
    let mut worn = std::collections::BTreeMap::new();
    for event in &told {
        if let WorldEvent::LootSpawned(cube) = event
            && cube.owner == alice
            && let libretrv_world::ItemData::Gear(gear) = &cube.data
        {
            let look = gear.look.as_ref().expect("a piece with no style");
            let group = look.blueprint.trim_end_matches(".blueprint").to_owned();
            *worn.entry(group).or_insert(0) += 1;
        }
    }
    // The chest's biome: its dungeon's zone's.
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let ground = ground_of(TierWorld::of_row(&row).unwrap(), kits());
    let (hex, _) = ground.mapped_dungeons().remove(0);
    let biome = ground.recipe().zones[ground.layout().zone_of(hex).unwrap()].biome;
    let biome = looks
        .biomes
        .get(&biome)
        .expect("a chest in a biome with no styles");
    let seen: std::collections::BTreeSet<&str> = worn.keys().map(String::as_str).collect();
    assert_eq!(seen, [biome.as_str(), "Legendary"].into(), "{worn:?}");
    assert_eq!(worn.values().sum::<i32>(), 40, "{worn:?}");
    assert!((10..=30).contains(&worn[biome]), "{worn:?}");
}

/// A large dungeon's boss at zone level 8 leaves the large chest, which gives each player near it
/// three pieces and data/loot_tags.yaml's `dungeonchest` and `largechest` rows, Gearcrafter's
/// Vaults, the zone's gem boxes and `largechest`'s Glim; a lair's chest at zone 1 gives neither a vault, a gem box nor a Chaos
/// Chest, but three Glim and 2 to 4 Delve Key Fragments 9 times in 10 (OBSERVED, the new-account
/// capture's 10 chests at zones 0 to 2).
#[test]
fn a_large_dungeons_chest_gives_three_pieces_vaults_and_a_gem_box_and_a_low_lairs_glim() {
    use libretrv_content::tables::{Equip, Gear, ItemCatalog, ItemDef, LootSpec, Prefab, Prefabs};
    use libretrv_content::tables::{item_type, prefab_key, slot_type};
    use libretrv_world::loot_tags::LootTags;
    const VAULT: &str = "item/lootbox/gearcrafting";
    const GLIM: &str = "item/crafting/warpseed";
    const FRAGMENT: &str = "item/crafting/delvekey_01_fragment";
    const CHAOS: &str = "item/lootbox/chaoschest_notrade";
    let data = libretrv_world::data::Data::builtin();
    let gem_box = format!("item/lootbox/gems/{}", data.loot().gem_boxes[&8]);
    // The install's two chests: their 0xD4 tags and 0x4E f7 (FACT).
    let chest = |class, own: [&str; 2], count| Prefab {
        path: prefab_key(data.prop_prefab(Prop::Chest(Biome::Sea, class))),
        stats: Some(vec![0.0, 0.0, 3.0]),
        tags: (own.into_iter())
            .chain(["raredrop", "chaoschestdrop", "fluxrockcommon"])
            .chain(["fluxrockuncommon", "fluxrockrare", "foci_gem_box_timer"])
            .map(String::from)
            .collect(),
        loot: Some(LootSpec { count, ..LAIR_LOOT }),
        ..Default::default()
    };
    let chests = [
        chest(KitClass::Lair, ["smallchest", "lairchest"], 2.0),
        chest(KitClass::Large, ["largechest", "dungeonchest"], 3.0),
    ];
    let hat = ItemDef {
        category: "Equipment".into(),
        name_key: "$prefabs_loot_hat_zq_name".into(),
        item_type: item_type::HAT,
        equip: Some(Equip {
            slot_type: slot_type::HAT,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        gear: Some(Gear {
            level_requirement: 0,
            upgrades: 0,
            level: 0,
            rolls: Vec::new(),
            effects: String::new(),
            bound: true,
        }),
        ..ItemDef::new("equipment/zq_hat")
    };
    let stack = |path: &str| ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let items = vec![hat, stack(VAULT), stack(&gem_box), stack(GLIM)];
    let items = [items, vec![stack(FRAGMENT), stack(CHAOS)]].concat();
    let content = Arc::unwrap_or_clone(content()).with_prefabs(Prefabs::from_prefabs(chests));
    let content = Arc::new(content.with_items(ItemCatalog::from_items(items)));
    // What each player of `entities` got of the chest Alice breaks: its pieces, then each
    // stack's count by prefab.
    let open = |zone, kits| {
        let (mut t, world, alice, (_, at), now) = chest_world_of(Arc::clone(&content), zone, kits);
        step(&mut t, [at[0] + 0.5, at[1], at[2]]);
        let seed = PlayerSeed::new(t.account("Bob"));
        let joined = t.registry.join(&mut t.store, world, SessionId(2), seed);
        let bob = joined_entity(&joined.unwrap(), 2);
        let over = Position::new(at[0], at[1] + 10.0, at[2]);
        t.registry
            .move_player(SessionId(2), over, Rotation::default(), [0.0; 3])
            .unwrap();
        let mut told = Vec::new();
        for hit in 1..=3 {
            let at = now + Duration::from_millis(500 * hit);
            let swing = Strike::Swing { yaw: None };
            let struck = t.registry.strike(SessionId(1), swing, None, at, &everyone);
            told.extend(to(&struck.unwrap().events, 1));
        }
        [alice, bob].map(|owner| {
            let (mut pieces, mut stacks) = (0, std::collections::BTreeMap::new());
            for event in &told {
                match event {
                    WorldEvent::LootSpawned(cube) if cube.owner == owner => {
                        assert!(matches!(cube.data, libretrv_world::ItemData::Gear(_)));
                        pieces += 1;
                    }
                    WorldEvent::LootCollected(cube) if cube.owner == owner => {
                        *stacks.entry(cube.prefab.clone()).or_insert(0) += cube.count;
                    }
                    _ => {}
                }
            }
            (pieces, stacks)
        })
    };
    // `dungeonchest`'s counts, and at most one more of each from `raredrop`'s rows at zone 8.
    let tables = LootTags::builtin();
    let rows = tables.rolls("dungeonchest");
    let [vaults, most] = *rows.iter().find_map(|row| row.items.get(VAULT)).unwrap();
    let [boxes, most_boxes] = rows.iter().find_map(|row| row.gem_box).unwrap();
    // And `largechest`'s Glim, fragments and gem boxes (OBSERVED DW, the egg chest's).
    let large = tables.rolls("largechest");
    let [large_boxes, most_large] = large.iter().find_map(|row| row.gem_box).unwrap();
    let (boxes, most_boxes) = (boxes + large_boxes, most_boxes + most_large);
    let large_glim = large.iter().find_map(|row| row.items.get(GLIM)).unwrap()[0];
    let rare = tables.rolls("raredrop").iter();
    let rare = rare.filter(|row| {
        row.zones
            .is_none_or(|[low, high]| (low..=high).contains(&8))
    });
    let rare_vaults: u32 = rare
        .clone()
        .filter_map(|row| row.items.get(VAULT))
        .map(|counts| counts[1])
        .sum();
    let rare_boxes: u32 = rare
        .filter_map(|row| row.gem_box)
        .map(|counts| counts[1])
        .sum();
    let within =
        |low, high, count: Option<&u32>| (low..=high).contains(&count.copied().unwrap_or(0));
    for (pieces, stacks) in open(8, large_kits) {
        assert_eq!(pieces, 3);
        assert!(
            within(vaults, most + rare_vaults, stacks.get(VAULT)),
            "{stacks:?}"
        );
        let most_boxes = most_boxes + rare_boxes;
        assert!(
            within(boxes, most_boxes, stacks.get(&gem_box)),
            "{stacks:?}"
        );
        assert_eq!(stacks.get(GLIM), Some(&large_glim), "{stacks:?}");
    }
    for (pieces, stacks) in open(1, kits) {
        assert_eq!(pieces, 2);
        let gem_boxes = stacks
            .keys()
            .filter(|path| path.starts_with("item/lootbox/gems/"));
        assert!(
            !stacks.contains_key(VAULT) && gem_boxes.count() == 0,
            "{stacks:?}"
        );
        assert!(!stacks.contains_key(CHAOS), "{stacks:?}");
        assert_eq!(stacks.get(GLIM), Some(&3), "{stacks:?}");
        let fragments = stacks.get(FRAGMENT).copied().unwrap_or(0);
        assert!(fragments == 0 || (2..=4).contains(&fragments), "{stacks:?}");
    }
}

/// The biomes whose recipe lairs [`recipe_kits`] holds, each with its land word and its Recipe
/// (FACT, the install's `item/unlocker/recipe_<word>`).
const RECIPES: [(Biome, &str, &str); 8] = [
    (
        Biome::Highlands,
        "highlands",
        "item/unlocker/recipe_highlands",
    ),
    (Biome::Undead, "undead", "item/unlocker/recipe_undead"),
    (Biome::Fae, "fae", "item/unlocker/recipe_fae"),
    (Biome::Frontier, "frontier", "item/unlocker/recipe_frontier"),
    (Biome::Tundra, "tundra", "item/unlocker/recipe_tundra"),
    (Biome::Candy, "candy", "item/unlocker/recipe_candy"),
    (Biome::Dragon, "dragon", "item/unlocker/recipe_dragon"),
    (Biome::Dino, "dino", "item/unlocker/recipe_dino"),
];

/// [`kits`]' room as the dungeon archive's recipe lair (`shrine/<land>/recipe*`) of each of
/// [`RECIPES`]' lands.
fn recipe_kits() -> Kits {
    let rooms = kits();
    let lairs = RECIPES.map(|(_, land, _)| {
        let mut kit = libretrv_content::dungeon::Kit::clone(&rooms.list()[0]);
        kit.name = format!("shrine/{land}/recipe_room");
        kit
    });
    Kits::archive(lairs.to_vec(), Arc::clone(rooms.source()), &[])
}

/// A recipe lair's chest gives each looter its biome's Recipe, which teaches one of the biome's
/// recipes, and no pieces (WIKI; the install's chest carries the tags `recipe` and
/// `recipe_event` alone and 0x4E f7 0, FACT), where before its tags gave nothing.
#[test]
fn a_recipe_lairs_chest_gives_its_biomes_recipe() {
    use libretrv_content::tables::{ItemCatalog, ItemDef, LootSpec, Prefab, Prefabs, prefab_key};
    const LED: &str = "item/unlocker/recipe_block_led";
    let data = libretrv_world::data::Data::builtin();
    let chest = Prefab {
        path: prefab_key(data.prop_prefab(Prop::Chest(Biome::Highlands, KitClass::Recipe))),
        stats: Some(vec![0.0, 0.0, 3.0]),
        tags: vec!["recipe".into(), "recipe_event".into()],
        loot: Some(LootSpec {
            count: 0.0,
            ..LAIR_LOOT
        }),
        ..Default::default()
    };
    let stack = |path: &str| ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let recipes = RECIPES.map(|(.., recipe)| stack(recipe));
    let items = ItemCatalog::from_items(recipes.into_iter().chain([stack(LED)]).collect());
    let content = Arc::unwrap_or_clone(content()).with_prefabs(Prefabs::from_prefabs([chest]));
    let content = Arc::new(content.with_items(items));
    let (mut t, _, _, (_, at), now) = chest_world_of(content, 1, recipe_kits);
    step(&mut t, [at[0] + 0.5, at[1], at[2]]);
    let mut told = Vec::new();
    for hit in 1..=3 {
        let at = now + Duration::from_millis(500 * hit);
        let swing = Strike::Swing { yaw: None };
        let struck = t.registry.strike(SessionId(1), swing, None, at, &everyone);
        told.extend(to(&struck.unwrap().events, 1));
    }
    let mut given = Vec::new();
    let mut broken = None;
    for event in &told {
        match event {
            WorldEvent::LootSpawned(cube) => panic!("a piece: {cube:?}"),
            WorldEvent::LootCollected(cube) => given.push((cube.prefab.as_str(), cube.count)),
            WorldEvent::ChestBroken { biome, .. } => broken = *biome,
            _ => {}
        }
    }
    let biome = broken.expect("a recipe lair's chest of a biome");
    let (.., recipe) = RECIPES.iter().find(|(of, ..)| *of == biome).unwrap();
    assert!(given.contains(&(recipe, 1)), "{biome:?}: {given:?}");
    let others = given.iter().filter(|&&(item, _)| item != *recipe);
    assert!(others.clone().all(|&(item, _)| item == LED), "{given:?}");
}

/// A zone-9 lair chest gives Astral Echoes one time in about 20, one stack of 20 to 35, as a zone-2
/// one does (OBSERVED: 1 of 24 aw chests at zones 4 to 13, a stack of 35; 1 of 13 at zones 0 to
/// 2, of 20), with its three Glim and, nearly always, 2 to 4 Delve Key Fragments (27 of 27 aw).
#[test]
fn a_zone_9_chest_drops_echoes_at_the_aw_rate() {
    use libretrv_world::loot_tags::{LootTags, RollAt};
    const ECHOES: &str = "item/currency/progression/progression_essence";
    const GLIM: &str = "item/crafting/warpseed";
    const FRAGMENT: &str = "item/crafting/delvekey_01_fragment";
    let (tables, content) = (LootTags::builtin(), content());
    let tags = ["lairchest", "astralechoesdrop"].map(String::from);
    for zone in [9, 2] {
        let (mut echoes, mut fragments) = (0, 0);
        for seed in 0..4_000 {
            let drawn = tables.roll(&tags, RollAt::new(0, zone), seed, &content);
            let count =
                |item: &'static str| (drawn.items.iter()).filter(move |stack| stack.prefab == item);
            for stack in count(ECHOES) {
                assert!((20..=35).contains(&stack.count), "{stack:?}");
                echoes += 1;
            }
            assert_eq!(count(GLIM).count(), 3);
            for stack in count(FRAGMENT) {
                assert!((2..=4).contains(&stack.count), "{stack:?}");
                fragments += 1;
            }
        }
        assert!(
            (140..=260).contains(&echoes),
            "zone {zone}: {echoes} of 4,000"
        );
        assert!(fragments > 3_800, "zone {zone}: {fragments} of 4,000");
    }
}

/// The world bosses' bundle (data/loot_tags.yaml `worldboss`) holds in the Drowned World alone,
/// by the ground where its boss fell (gems G18, G22): on its open grounds Glim, Delve Key
/// Fragments, a gem box and Mana Maximizers; on the dragon lairs' ground the Mana Maximizers alone
/// (OBSERVED c6, the sea dragon's); in any other world nothing.
#[test]
fn the_world_bosses_bundle_holds_by_the_drowned_worlds_grounds() {
    use libretrv_world::loot_tags::{LootTags, RollAt};
    const MANA: &str = "item/unlocker/mysticism/mana_expansion";
    let (tables, content) = (LootTags::builtin(), content());
    let tags = ["worldboss".to_owned()];
    let given = |biome: Option<Biome>| {
        let mut at = RollAt::new(0, 12);
        at.biome = biome;
        let drawn = tables.roll(&tags, at, 7, &content);
        let mut items: Vec<String> = drawn.items.into_iter().map(|stack| stack.prefab).collect();
        items.sort_unstable();
        items
    };
    assert_eq!(given(Some(Biome::FloodDragonlair)), [MANA]);
    let open = given(Some(Biome::FloodOcean));
    assert_eq!(open.len(), 4, "{open:?}");
    assert!(open.iter().any(|item| item == MANA), "{open:?}");
    assert!(given(Some(Biome::Highlands)).is_empty());
    assert!(given(None).is_empty());
}

/// A Cursed Skylands world boss rolls its world's table, `LootTable_World_Curselands` (its
/// scenario's, data/loot_tags.yaml `table`), beside lairchest's: 4 or 5 Glim, 2 or 3 Mana
/// Maximizers and an E.G.G. Fragment a kill on the mean (OBSERVED 3 kills at level 8: Glim 5, 4, 4;
/// Maximizers 2, 3, 2; fragments 1, 0, 2); a world whose scenario lists no such table, and loot
/// of no world, roll none of it.
#[test]
fn a_skylands_world_boss_rolls_the_curselands_table() {
    use libretrv_world::loot_tags::{LootTags, RollAt};
    use libretrv_world::worlds::WorldKey;
    use libretrv_world::worlds::adventure2::{DROWNED, SKYLANDS};
    const GLIM: &str = "item/crafting/warpseed";
    const MANA: &str = "item/unlocker/mysticism/mana_expansion";
    const EGG: &str = "item/dragon/egg/atmos_notrade_fragment";
    let (tables, content) = (LootTags::builtin(), content());
    // The tags the Skylands' promotion gives a world boss (its scenario's worldnpctags).
    let skylands = WorldKey::of(SKYLANDS).unwrap().file();
    let tags = &skylands.scenario.npc_tags.as_ref().unwrap().tags;
    let given = |world: Option<&str>, seed: u64| {
        let mut at = RollAt::new(0, 8);
        at.world = world;
        let drawn = tables.roll(tags, at, seed, &content);
        [GLIM, MANA, EGG].map(|item| {
            let stacks = drawn.items.iter().filter(|stack| stack.prefab == item);
            stacks.map(|stack| stack.count).sum::<u32>()
        })
    };
    let mut eggs = 0;
    for seed in 0..2_000 {
        let [glim, mana, egg] = given(Some(SKYLANDS), seed);
        assert!(
            (4..=5).contains(&glim) && (2..=3).contains(&mana),
            "{glim} {mana}"
        );
        eggs += egg;
        for world in [Some(DROWNED), None] {
            assert_eq!(given(world, seed), [3, 0, 0], "{world:?}");
        }
    }
    assert!((1_800..=2_200).contains(&eggs), "{eggs} of 2,000 kills");
}

/// A lair chest's flux rocks come at the observed small-chest rates, a Flux Crystal 10 %, a Relic
/// and an Artifact 2 % each (6, 1 and 1 of 58), at zones 9 and 2; its `chaoschestdrop` gives no
/// Chaos Chest at either (the owner's, 2026-12-06: OBSERVED 7 % at zones 4 and up).
#[test]
fn a_lair_chests_flux_comes_at_the_observed_rates_and_no_chaos_chest() {
    use libretrv_world::loot_tags::{LootTags, RollAt};
    const CHAOS: &str = "item/lootbox/chaoschest_notrade";
    let (tables, content) = (LootTags::builtin(), content());
    let tags = [
        "chaoschestdrop",
        "fluxrockcommon",
        "fluxrockuncommon",
        "fluxrockrare",
    ];
    let tags = tags.map(String::from);
    let items = [
        CHAOS,
        "item/fluxrock_01",
        "item/fluxrock_02",
        "item/fluxrock_03",
    ];
    for (zone, bands) in [
        (9, [0..=0, 300..=500, 30..=130, 30..=130]),
        (2, [0..=0, 300..=500, 30..=130, 30..=130]),
    ] {
        let mut counts = [0u32; 4];
        for seed in 0..4_000 {
            let drawn = tables.roll(&tags, RollAt::new(0, zone), seed, &content);
            for stack in &drawn.items {
                if let Some(at) = items.iter().position(|item| *item == stack.prefab) {
                    counts[at] += 1;
                }
            }
        }
        let kept = (0..4).all(|at| bands[at].contains(&counts[at]));
        assert!(kept, "zone {zone}: {counts:?} of 4,000");
    }
}

/// Magic Find raises a dropped piece past its zone's draw: at zone 8, whose row draws Legendary
/// alone, a looter of a huge Magic Find gets pieces raised one or more rarities, never past the
/// row's Shadow 5, and each raised piece's cube carries the find's particles and sound and comes
/// right after the owner's `MagicFindTriggered`; an unraised piece has neither (OBSERVED, aw: the
/// line before the raised cube, 29 of 29).
#[test]
fn a_magic_find_trigger_raises_a_rarity_and_says_magicfind_triggered() {
    use libretrv_content::tables::{Equip, Gear, ItemCatalog, ItemDef, Modifier, Prefab, Prefabs};
    use libretrv_content::tables::{item_rarity, item_type, prefab_key, slot_type};
    use libretrv_world::drops::{MAGIC_FIND_PARTICLES, MAGIC_FIND_SOUND, MAGIC_FIND_STAT};
    use libretrv_world::stats::Granted;
    let data = libretrv_world::data::Data::builtin();
    let chest = Prefab {
        path: prefab_key(data.prop_prefab(LAIR_CHEST)),
        stats: Some(vec![0.0, 0.0, 3.0]),
        loot: Some(LAIR_LOOT),
        ..Default::default()
    };
    let hat = ItemDef {
        category: "Equipment".into(),
        name_key: "$prefabs_loot_hat_zq_name".into(),
        item_type: item_type::HAT,
        equip: Some(Equip {
            slot_type: slot_type::HAT,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        gear: Some(Gear {
            level_requirement: 0,
            upgrades: 0,
            level: 0,
            rolls: Vec::new(),
            effects: String::new(),
            bound: true,
        }),
        ..ItemDef::new("equipment/zq_hat")
    };
    let content = Arc::unwrap_or_clone(content()).with_prefabs(Prefabs::from_prefabs([chest]));
    let content = Arc::new(content.with_items(ItemCatalog::from_items(vec![hat])));
    let lucky = Modifier {
        stat: MAGIC_FIND_STAT as i64,
        op: 1,
        amount: 1_000_000.0,
        label: "zq".into(),
        flags: Modifier::DEFAULT_FLAGS,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    };
    let mut raised = 0;
    for _ in 0..3 {
        let (mut t, _, alice, (_, at), now) = chest_world_of(Arc::clone(&content), 8, kits);
        let granted = t
            .registry
            .set_granted(SessionId(1), Granted::Patron, vec![lucky.clone()]);
        granted.unwrap();
        step(&mut t, [at[0] + 0.5, at[1], at[2]]);
        let mut told = Vec::new();
        for hit in 1..=3 {
            let at = now + Duration::from_millis(500 * hit);
            let swing = Strike::Swing { yaw: None };
            let struck = t.registry.strike(SessionId(1), swing, None, at, &everyone);
            told.extend(to(&struck.unwrap().events, 1));
        }
        let mut pieces = 0;
        for (place, event) in told.iter().enumerate() {
            let WorldEvent::LootSpawned(cube) = event else {
                continue;
            };
            let libretrv_world::ItemData::Gear(gear) = &cube.data else {
                continue;
            };
            pieces += 1;
            let found = gear.rarity > item_rarity::LEGENDARY;
            assert!(gear.rarity <= item_rarity::SHADOW5, "{gear:?}");
            let fx = (cube.particles.as_str(), cube.sound.as_str());
            let said =
                place > 0 && told[place - 1] == WorldEvent::MagicFindTriggered { player: alice };
            if found {
                assert_eq!(fx, (MAGIC_FIND_PARTICLES, MAGIC_FIND_SOUND));
                assert!(said, "the line right before the raised piece");
                raised += 1;
            } else {
                assert_eq!(fx, ("", ""));
                assert!(!said);
            }
        }
        assert_eq!(pieces, 2);
        let lines = told.iter().filter(
            |event| matches!(event, WorldEvent::MagicFindTriggered { player } if *player == alice),
        );
        assert!(lines.count() <= 2);
    }
    assert!(raised > 0, "no piece of six raised at the most chance");
}

/// A dead mob settles once: its killer gets the kill and its own roll of the mob's tags wherever
/// it stands, each other player within the mob's 0x4E f19 its own roll and no kill; a `noloot` mob
/// gives nothing, and a mob that carries `lairchest`, as a world boss does, gives each player near
/// the lair chest's vaults.
#[test]
fn a_dead_mob_gives_its_killer_the_kill_and_each_player_near_its_own_glim() {
    use libretrv_content::tables::{ItemCatalog, ItemDef, LootSpec, Prefab, Prefabs};
    use libretrv_world::{abilities::AbilityInput, ability_entities::ShotHit, loot_tags::LootTags};
    const GLIM: &str = "item/crafting/warpseed";
    const CHUNKS: &str = "item/crafting/mushroomparts";
    const VAULT: &str = "item/lootbox/gearcrafting";
    // The file's rows with dice that hit: Glim at 100 %, as the mushroom chunks are.
    let file = include_str!("../../../../data/loot_tags.yaml");
    let sure = file.replace(
        "commondrop_npc: [{chance: 17,",
        "commondrop_npc: [{chance: 100,",
    );
    let tables = LootTags::parse(&sure).unwrap();
    assert_eq!(tables.rolls("mushroomman")[0].chance, 100.0);
    assert_eq!(tables.rolls("commondrop_npc")[0].chance, 100.0);
    // An ordinary mob's 0x4E: a piece at 15 % for each player within 45 blocks (FACT).
    let mob_prefab = |path: &str, tags: [&str; 2]| Prefab {
        path: path.into(),
        tags: tags.map(String::from).to_vec(),
        loot: Some(LootSpec {
            count: 0.15,
            floor: 0,
            reach: 45.0,
        }),
        ..Default::default()
    };
    let mobs = [
        mob_prefab("npc/zq_mushroom", ["commondrop_npc", "mushroomman"]),
        mob_prefab("npc/zq_clone", ["commondrop_npc", "noloot"]),
        mob_prefab("npc/zq_eggkeeper", ["lairchest", "worldboss"]),
    ];
    let gem_box = format!(
        "item/lootbox/gems/{}",
        libretrv_world::data::Data::builtin().loot().gem_boxes[&8]
    );
    let stack = |path: &str| ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let shots = content_for_shots(1.0, 3.0);
    let prefabs = shots.prefabs.iter().cloned().chain(mobs.clone());
    let items = (shots.items.items.iter().cloned())
        .chain([GLIM, CHUNKS, VAULT, &gem_box].map(stack))
        .collect();
    let content = (*shots)
        .clone()
        .with_prefabs(Prefabs::from_prefabs(prefabs));
    let content = content.with_items(ItemCatalog::from_items(items));
    let content = Arc::new(content.with_loot_tags(tables));
    let mut t = harness_of(Store::open_in_memory().unwrap(), content, kits);
    let zone = ZoneLevel::new(8).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    let mut entities = Vec::new();
    for (session, name) in [(1, "Alice"), (2, "Bob")] {
        let mut seed = PlayerSeed::new(t.account(name));
        // Her bullets at their shooter's speed.
        seed.base_stats[27] = 1.0;
        let joined = t
            .registry
            .join(&mut t.store, world, SessionId(session), seed);
        entities.push(joined_entity(&joined.unwrap(), session));
    }
    let (alice, bob) = (entities[0], entities[1]);
    let mut now = Instant::now();
    t.registry.tick(now);
    let put = |t: &mut Harness, session, at: [f32; 3]| {
        let at = Position::new(at[0], at[1], at[2]);
        let moved = t
            .registry
            .move_player(SessionId(session), at, Rotation::default(), [0.0; 3]);
        moved.unwrap();
    };
    // A mob of `prefab` born beside Alice, and where it stands.
    let born = |t: &mut Harness, prefab: &Prefab, now| {
        let mut seed = mob("fae", 1.0);
        seed.prefab = Some(Arc::new(prefab.clone()));
        let spawned = t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap();
        spawned.mobs[0].position
    };
    // Each one's collected stacks by prefab, and the kills each was told it made.
    let got = |told: &[libretrv_world::Outgoing], owner| {
        let mut stacks = std::collections::BTreeMap::new();
        let mut kills = 0;
        for outgoing in told.iter().filter(|outgoing| outgoing.to == SessionId(1)) {
            match &outgoing.event {
                WorldEvent::LootCollected(cube) if cube.owner == owner => {
                    *stacks.entry(cube.prefab.clone()).or_insert(0) += cube.count;
                }
                WorldEvent::ExperienceGained {
                    player, kills: k, ..
                } if *player == owner => {
                    kills += k;
                }
                _ => {}
            }
        }
        (
            stacks.get(GLIM).copied(),
            stacks.get(CHUNKS).copied(),
            kills,
            stacks,
        )
    };
    // 1. Alice kills a mushroom man with Bob 20 blocks off: each gets its own Glim and chunks,
    // and only Alice the kill.
    let at = born(&mut t, &mobs[0], now);
    put(&mut t, 1, at);
    put(&mut t, 2, [at[0] + 20.0, at[1], at[2]]);
    now += Duration::from_millis(100);
    let strike = |t: &mut Harness, now| {
        let struck = t
            .registry
            .strike(SessionId(1), Strike::Ability, Some(&BLOW), now, &everyone);
        struck.unwrap().events
    };
    let told = strike(&mut t, now);
    let (glim, chunks, kills, _) = got(&told, alice);
    assert_eq!(
        (glim, chunks.is_some(), kills),
        (Some(1), true, 1),
        "{told:?}"
    );
    let (glim, chunks, kills, _) = got(&told, bob);
    assert_eq!(
        (glim, chunks.is_some(), kills),
        (Some(1), true, 0),
        "{told:?}"
    );
    // 2. A noloot mob gives nobody anything.
    now += Duration::from_millis(500);
    let at = born(&mut t, &mobs[1], now);
    put(&mut t, 1, at);
    now += Duration::from_millis(100);
    let told = strike(&mut t, now);
    let cube = |outgoing: &libretrv_world::Outgoing| {
        matches!(
            outgoing.event,
            WorldEvent::LootCollected(_) | WorldEvent::LootSpawned(_)
        )
    };
    assert!(!told.iter().any(cube), "{told:?}");
    // 3. A world boss's lair chest rows: each player near gets its vaults.
    now += Duration::from_millis(500);
    let at = born(&mut t, &mobs[2], now);
    put(&mut t, 1, at);
    put(&mut t, 2, [at[0] + 20.0, at[1], at[2]]);
    now += Duration::from_millis(100);
    let told = strike(&mut t, now);
    let row = LootTags::builtin().rolls("lairchest");
    let [low, high] = row
        .iter()
        .find_map(|row| row.items.get(VAULT))
        .copied()
        .unwrap();
    for owner in [alice, bob] {
        let vaults = got(&told, owner).3.get(VAULT).copied().unwrap_or(0);
        assert!((low..=high).contains(&vaults), "{told:?}");
    }
    // 4. Alice's bullet kills a mushroom man after she went 60 blocks off, past its f19: she
    // still gets its Glim and the kill, at the tick that lands it.
    now += Duration::from_millis(500);
    let at = born(&mut t, &mobs[0], now);
    put(&mut t, 2, [at[0] + 200.0, at[1], at[2]]);
    put(&mut t, 1, [at[0] - 4.0, at[1], at[2]]);
    let begin = AbilityInput::Begin {
        item: 77,
        counter: 1,
        path: SHOOTER.into(),
        hit: ShotHit::Full,
    };
    let fired = AbilityInput::Shot {
        counter: 1,
        origin: [at[0] - 4.0, at[1] + 0.5, at[2]],
        direction: [1.0, 0.0, 0.0],
    };
    let mut told = Vec::new();
    for (ms, input) in [(10, begin), (20, fired)] {
        let input = t
            .registry
            .ability_input(SessionId(1), input, now + Duration::from_millis(ms));
        assert_eq!(got(&input, alice).2, 0, "{input:?}");
    }
    put(&mut t, 1, [at[0] - 60.0, at[1], at[2]]);
    for ms in (40..=600).step_by(40) {
        told.extend(t.registry.tick(now + Duration::from_millis(ms)));
    }
    let (glim, _, kills, _) = got(&told, alice);
    assert_eq!((glim, kills), (Some(1), 1), "{told:?}");
    // With an install, a served mob carries each mob drop row's tag, and the rows' items are its.
    let Some(root) = install_root() else {
        return;
    };
    let install = libretrv_content::Install::open(root).expect("the install opens");
    let content = libretrv_world::WorldContent::from_install(&install, "en").unwrap();
    assert_eq!(content.unserved_mob_drops(), Vec::<&str>::new());
    for tag in libretrv_world::MOB_DROPS {
        for row in content.loot_tags.rolls(tag) {
            assert!(
                row.items
                    .keys()
                    .all(|item| content.items.get(item).is_some()),
                "{tag}"
            );
        }
    }
}

/// A gem world's gem boxes are its element's (data/loot.yaml `gem_box_colours`): a world boss
/// killed in a level-12 Drowned World gives its killer the level's tier in water, `tier9_blue`,
/// a box its adventure "Collect Water Gem Boxes" counts (FACT: itemacquired of `tier3_blue` to
/// `tier12_blue`; OBSERVED: every gem box of the two DW visits blue, 11 `tier9_blue` at level
/// 12); the same kill in an adventure world gives the generic box.
#[test]
fn a_drowned_worlds_world_boss_gives_the_levels_water_gem_box() {
    use libretrv_content::tables::{ItemCatalog, ItemDef, LootSpec, Prefab, Prefabs};
    use libretrv_world::loot_tags::LootTags;
    use libretrv_world::worlds::adventure2::WorldKey;
    let level = ZoneLevel::new(12).unwrap();
    // The file's rows, the lair chest's gem box sure, as every world boss carries `lairchest`.
    let file = include_str!("../../../../data/loot_tags.yaml");
    let row = "{zones: [4, 15], chance: 65, gem_box: [1, 1]}";
    assert!(file.contains(row));
    let tables = LootTags::parse(&file.replace(row, "{zones: [4, 15], gem_box: [1, 1]}")).unwrap();
    let boss = Prefab {
        path: "npc/zq_worldboss".into(),
        tags: ["lairchest", "worldboss"].map(String::from).to_vec(),
        loot: Some(LootSpec {
            count: 0.15,
            floor: 0,
            reach: 45.0,
        }),
        ..Default::default()
    };
    let boxes = [
        "item/lootbox/gems/tier9_blue",
        "item/lootbox/gems/tier9_generic",
    ];
    let stack = |path: &str| ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let base = content();
    let items = (base.items.items.iter().cloned()).chain(boxes.map(stack));
    let content = (*base)
        .clone()
        .with_prefabs(Prefabs::from_prefabs([boss.clone()]));
    let content = content.with_items(ItemCatalog::from_items(items.collect()));
    let content = Arc::new(content.with_loot_tags(tables));
    // The gem boxes the boss's killer collects, in a Drowned World or an adventure world.
    let gem_boxes = |drowned: bool| {
        let flat = flat_worlds(&content.blocks);
        let blocks = content.blocks.clone();
        let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
            let mut setup = flat.setup(spec)?;
            if let Some(mut world) = spec.tier {
                if drowned {
                    world =
                        TierWorld::adventure2(WorldKey::of("drowned").unwrap(), level, world.seed);
                }
                let ground = AdventureGround::new(world, template())?;
                let spawn = ground.spawn_column();
                let origin = libretrv_world::column_origin(spawn[0], spawn[1]);
                let set = ColumnSet::adventure(ground, [origin])?;
                setup.generator = Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?);
            }
            Ok(setup)
        });
        let store = Store::open_in_memory().unwrap();
        let mut t = Harness::with_options(store, Arc::clone(&content), factory, options());
        let world = t.registry.fixed_tier_world(&mut t.store, level).unwrap();
        let alice = PlayerSeed::new(t.account("Alice"));
        let joined = t.registry.join(&mut t.store, world, SessionId(1), alice);
        let alice = joined_entity(&joined.unwrap(), 1);
        let now = Instant::now();
        t.registry.tick(now);
        let mut seed = mob("fae", 1.0);
        seed.prefab = Some(Arc::new(boss.clone()));
        let at = t
            .registry
            .spawn_mobs(SessionId(1), seed, 1, now)
            .unwrap()
            .mobs[0]
            .position;
        step(&mut t, at);
        let later = now + Duration::from_millis(100);
        let struck =
            t.registry
                .strike(SessionId(1), Strike::Ability, Some(&BLOW), later, &everyone);
        let mut found = std::collections::BTreeMap::new();
        for outgoing in struck.unwrap().events {
            if let WorldEvent::LootCollected(cube) = outgoing.event
                && cube.owner == alice
                && cube.prefab.starts_with("item/lootbox/gems/")
            {
                *found.entry(cube.prefab).or_insert(0) += cube.count;
            }
        }
        found
            .into_iter()
            .map(|(prefab, count)| (prefab, count > 0))
            .collect::<Vec<_>>()
    };
    assert_eq!(gem_boxes(true), [(boxes[0].to_owned(), true)]);
    assert_eq!(gem_boxes(false), [(boxes[1].to_owned(), true)]);
}

/// The weekday Daily Bonus and an event's loot at a kill (data/loot.yaml `daily_bonus`,
/// `Registry::set_holiday_loot`): a mob's sure Radiant Shard comes once on a Monday and twice on
/// a Tuesday, whose `LootTable_Global_Tues` doubles them, or on a Monday of a Bonus Week; with an
/// event's rows on, its box falls beside them, and Magic Find's tries are noted for the counter.
#[test]
fn a_tuesday_kill_rolls_the_days_table_and_an_events_rows() {
    use libretrv_content::tables::{ItemCatalog, ItemDef, LootSpec, Prefab, Prefabs};
    use libretrv_world::loot_tags::LootTags;
    use libretrv_world::{Act, Bonuses};
    const SHARD: &str = "item/crafting/radiantshard";
    const PLUMED: &str = "item/lootbox/event/november2023";
    // Monday 2026-11-23, 12:00 UTC, and the Tuesday after.
    const MONDAY: i64 = 1_795_435_200_000;
    const TUESDAY: i64 = MONDAY + 86_400_000;
    let rows = "zq_day: [{items: {item/crafting/radiantshard: [1, 1]}}]\n\
                zq_event: [{items: {item/lootbox/event/november2023: [1, 1]}}]";
    let tables = LootTags::parse(rows).unwrap();
    let event = tables.rolls("zq_event").to_vec();
    // A mob that always deals one piece.
    let prefab = Prefab {
        path: "npc/zq_digger".into(),
        tags: vec!["zq_day".into()],
        loot: Some(LootSpec {
            count: 1.0,
            floor: 0,
            reach: 45.0,
        }),
        ..Default::default()
    };
    let stack = |path: &str| ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let shots = content_for_shots(1.0, 3.0);
    let prefabs = shots.prefabs.iter().cloned().chain([prefab.clone()]);
    let items = (shots.items.items.iter().cloned())
        .chain([SHARD, PLUMED].map(stack))
        .collect();
    let mut content = (*shots)
        .clone()
        .with_prefabs(Prefabs::from_prefabs(prefabs))
        .with_items(ItemCatalog::from_items(items))
        .with_loot_tags(tables);
    // The install names Tuesday's global table (FACT, prefabs/loot/dailybonus f4).
    content.daily_bonus.tables = [(1, vec!["LootTable_Global_Tues".to_owned()])].into();
    let mut t = harness_of(Store::open_in_memory().unwrap(), Arc::new(content), kits);
    let zone = ZoneLevel::new(8).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    let seed = PlayerSeed::new(t.account("Alice"));
    let joined = t.registry.join(&mut t.store, world, SessionId(1), seed);
    let alice = joined_entity(&joined.unwrap(), 1);
    let mut now = Instant::now();
    t.registry.tick(now);
    // Alice kills a mob at `wall`: her collected stacks by prefab, and the pieces noted dealt.
    let kill = |t: &mut Harness, now: Instant, wall: i64| {
        t.registry.set_wall_clock(now, wall);
        let mut seed = mob("fae", 1.0);
        seed.prefab = Some(Arc::new(prefab.clone()));
        let spawned = t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap();
        let at = spawned.mobs[0].position;
        let at = Position::new(at[0], at[1], at[2]);
        let moved = (t.registry).move_player(SessionId(1), at, Rotation::default(), [0.0; 3]);
        moved.unwrap();
        let later = now + Duration::from_millis(100);
        let struck =
            t.registry
                .strike(SessionId(1), Strike::Ability, Some(&BLOW), later, &everyone);
        let mut got = std::collections::BTreeMap::new();
        for outgoing in struck.unwrap().events {
            if let WorldEvent::LootCollected(cube) = &outgoing.event
                && cube.owner == alice
            {
                *got.entry(cube.prefab.clone()).or_insert(0) += cube.count;
            }
        }
        let dealt: u32 = (t.registry.take_acts().into_iter())
            .filter_map(|(_, act)| match act {
                Act::PiecesDealt { pieces, .. } => Some(pieces),
                _ => None,
            })
            .sum();
        (got.get(SHARD).copied(), got.get(PLUMED).copied(), dealt)
    };
    assert_eq!(kill(&mut t, now, MONDAY), (Some(1), None, 1));
    now += Duration::from_secs(1);
    assert_eq!(kill(&mut t, now, TUESDAY), (Some(2), None, 1));
    now += Duration::from_secs(1);
    t.registry.set_bonuses(Bonuses {
        every_day: true,
        ..Bonuses::default()
    });
    assert_eq!(kill(&mut t, now, MONDAY), (Some(2), None, 1));
    t.registry.set_bonuses(Bonuses::default());
    t.registry.set_holiday_loot(event);
    now += Duration::from_secs(1);
    assert_eq!(kill(&mut t, now, MONDAY), (Some(1), Some(1), 1));
}

/// Experience by tier in a zone level 12 world, with Alice's class at level 22, which counts zone
/// level 8, the highest it is recommended for, with its difficulty pay, and Bob's and Carol's at
/// 30, which count 12. A kill pays its killer wherever it stands, and the kill, then each
/// player near its own grant; a lair's boss pays the three its kill, and its clear pays Alice and
/// Bob, who stand in the lair, and not Carol 20 blocks outside it. Uncapped clears pay Alice
/// zone 12's, with no difficulty pay, and at a slowdown of 1 the amounts are the file's rows.
#[test]
fn experience_goes_by_tier_and_class_level_to_the_players_near_a_kill_and_in_a_cleared_lair() {
    use libretrv_world::data::{Data, Xp};
    use libretrv_world::{abilities::AbilityInput, ability_entities::ShotHit};
    let data = Data::builtin();
    let xp = tuning().xp.clone();
    let (eight, zone) = (ZoneLevel::new(8).unwrap(), ZoneLevel::new(12).unwrap());
    assert_eq!(ZoneLevel::highest_for_class(22), eight);
    assert!(ZoneLevel::highest_for_class(30) >= zone);
    assert!(xp.kill[8] < xp.kill[12] && xp.lair[8] < xp.lair[12]);
    // Alice's step from zone level 8 is the most difficulty pays.
    assert_eq!(
        xp.above.factor(zone, eight, data.mob_tiers()),
        xp.above.most
    );
    // What `row` pays at `at` in the zone level 12 world, `times` over, slowed by `xp`.
    let pay = |xp: &Xp, row: [u32; 16], at: ZoneLevel, times: f64| {
        let above = xp.above.factor(zone, at, data.mob_tiers());
        xp.slowed(f64::from(row[usize::from(at.get())]) * times * above)
    };
    // 1. Alice's bullet kills a mob after she went 60 blocks off, past loot.yaml's near.reach,
    // with Bob 20 blocks from it and Carol far off.
    let (mut t, [alice, bob, carol]) = xp_world(Arc::clone(data));
    let mut now = Instant::now();
    t.registry.tick(now);
    let spawned = t.registry.spawn_mobs(SessionId(1), mob("fae", 1.0), 1, now);
    let at = spawned.unwrap().mobs[0].position;
    for (session, x, z) in [(1, -4.0, 0.0), (2, 0.0, 20.0), (3, 200.0, 0.0)] {
        put(&mut t, session, [at[0] + x, at[1], at[2] + z]);
    }
    let begin = AbilityInput::Begin {
        item: 77,
        counter: 1,
        path: SHOOTER.into(),
        hit: ShotHit::Full,
    };
    let fired = AbilityInput::Shot {
        counter: 1,
        origin: [at[0] - 4.0, at[1] + 0.5, at[2]],
        direction: [1.0, 0.0, 0.0],
    };
    for (ms, input) in [(10, begin), (20, fired)] {
        now += Duration::from_millis(ms);
        let input = t.registry.ability_input(SessionId(1), input, now);
        assert!(grants(&input, alice).is_empty(), "{input:?}");
    }
    put(&mut t, 1, [at[0] - 60.0, at[1], at[2]]);
    let mut told = Vec::new();
    for ms in (40..=600).step_by(40) {
        told.extend(t.registry.tick(now + Duration::from_millis(ms)));
    }
    assert_eq!(grants(&told, alice), [(pay(&xp, xp.kill, eight, 1.0), 1)]);
    assert_eq!(grants(&told, bob), [(pay(&xp, xp.kill, zone, 1.0), 0)]);
    assert!(grants(&told, carol).is_empty(), "{told:?}");
    // 2. The lair, at the file's pace, with uncapped clears and at a slowdown of 1.
    let uncapped = Xp {
        cap_clears: false,
        ..xp.clone()
    };
    let official = Xp {
        slowdown: 1.0,
        ..xp.clone()
    };
    for paced in [xp.clone(), uncapped, official] {
        let with = Arc::new(Data::clone(data).with_xp(paced.clone()).unwrap());
        let (mut t, [alice, bob, carol]) = xp_world(with);
        let placed = [(1, 1.5, 0.0), (2, 0.0, 2.5), (3, 0.0, 20.0)];
        let (struck, after) = lair_cleared(&mut t, &placed, now);
        for (player, counted, kills) in [(alice, eight, 1), (bob, zone, 0), (carol, zone, 0)] {
            let boss = (pay(&paced, paced.kill, counted, paced.boss.lair), kills);
            let got = grants(&struck, player);
            assert!(got.contains(&boss), "{paced:?} {got:?}");
            assert!(got.iter().all(|&(_, k)| k == kills || player == alice));
        }
        let alice_counts = if paced.cap_clears { eight } else { zone };
        let clear = |at| (pay(&paced, paced.lair, at, 1.0), 0);
        assert_eq!(grants(&after, alice), [clear(alice_counts)], "{paced:?}");
        assert_eq!(grants(&after, bob), [clear(zone)], "{paced:?}");
        assert!(grants(&after, carol).is_empty(), "{after:?}");
        if paced.slowdown == 1.0 {
            let tripled = (f64::from(xp.lair[8]) * xp.above.most).round() as u32;
            assert_eq!(grants(&after, alice), [(tripled, 0)]);
        }
    }
}

/// Difficulty pay (tuning.yaml `xp.above`): a kill of a class at level 20, whose zone is Uber 4, in
/// an Uber 6 world pays its Uber 4 kill times √(450,000 ÷ 93,000), the ordinary mobs' health
/// there and at Uber 4; Bob's class at 25, whose zone is above the world's, its kill at ×1.
#[test]
fn a_kill_above_the_class_zone_pays_the_square_root_of_the_mob_health_step() {
    use libretrv_world::data::Data;
    let (data, xp) = (Data::builtin(), &tuning().xp);
    let (uber_4, uber_6) = (ZoneLevel::new(7).unwrap(), ZoneLevel::new(9).unwrap());
    assert_eq!(ZoneLevel::highest_for_class(20), uber_4);
    assert!(ZoneLevel::highest_for_class(25) > uber_6);
    let healths = (data.mob_tier(uber_4).health, data.mob_tier(uber_6).health);
    assert_eq!(healths, (93_000.0, 450_000.0));
    let (mut t, [alice, bob, carol]) = xp_world_at(Arc::clone(data), uber_6, [20, 25, 20]);
    let now = Instant::now();
    t.registry.tick(now);
    let spawned = t.registry.spawn_mobs(SessionId(1), mob("fae", 1.0), 1, now);
    let at = spawned.unwrap().mobs[0].position;
    for (session, x) in [(1, -1.0), (2, 1.0), (3, 200.0)] {
        put(&mut t, session, [at[0] + x, at[1], at[2]]);
    }
    let mut told = t
        .registry
        .kill_mobs(SessionId(1), 4.0, false, now)
        .unwrap()
        .events;
    for ms in (40..=400).step_by(40) {
        told.extend(t.registry.tick(now + Duration::from_millis(ms)));
    }
    let stepped = f64::from(xp.kill[7]) * (450_000.0_f64 / 93_000.0).sqrt();
    assert_eq!(grants(&told, alice), [(xp.slowed(stepped), 1)]);
    assert_eq!(grants(&told, bob), [(xp.slowed(f64::from(xp.kill[9])), 0)]);
    assert!(grants(&told, carol).is_empty(), "{told:?}");
}

/// Difficulty pay looks at most `tiers` (3) zone levels up and pays at most `most` (3): an
/// adventure's completion of two lair clears four levels above a class 27's zone, Uber 8, pays
/// its Uber 8 clears times √(Uber 11's health ÷ Uber 8's), not Uber 12's, and four above a class
/// 22's, Uber 5, ×3.
#[test]
fn an_adventure_four_tiers_up_pays_the_third_tiers_step_held_to_the_most() {
    use libretrv_world::data::Data;
    let (data, xp) = (Data::builtin(), &tuning().xp);
    let level = |level| ZoneLevel::new(level).unwrap();
    let (uber_5, uber_8) = (level(8), level(11));
    assert_eq!(ZoneLevel::highest_for_class(27), uber_8);
    assert_eq!(ZoneLevel::highest_for_class(22), uber_5);
    let (mut t, [alice, bob, _]) = xp_world_at(Arc::clone(data), level(12), [27, 22, 30]);
    let health = |at| data.mob_tier(level(at)).health;
    let third = (health(14) / health(11)).sqrt();
    assert!(third < xp.above.most && (health(15) / health(11)).sqrt() > xp.above.most);
    let told = t
        .registry
        .grant_lair_experience(SessionId(1), Some(level(15)), 2.0);
    let paid = f64::from(xp.lair[11]) * 2.0 * third;
    assert_eq!(grants(&told, alice), [(xp.slowed(paid), 0)]);
    let told = t
        .registry
        .grant_lair_experience(SessionId(2), Some(level(12)), 2.0);
    let paid = f64::from(xp.lair[8]) * 2.0 * xp.above.most;
    assert_eq!(grants(&told, bob), [(xp.slowed(paid), 0)]);
}

/// A zone level 12 world of the made-up lairs ([`xp_world_at`]), every class of Alice's at level
/// 22 and of Bob's and Carol's at 30.
fn xp_world(data: Arc<libretrv_world::data::Data>) -> (Harness, [EntityId; 3]) {
    xp_world_at(data, ZoneLevel::new(12).unwrap(), [22, 30, 30])
}

/// A world of zone level `zone` of the made-up lairs, with [`content_for_shots`]' shooters and
/// `data`, its lairs' bosses all bosses (no Cursed Skulls), and Alice, Bob and Carol in it, every
/// class of each at its level of `levels`.
fn xp_world_at(
    data: Arc<libretrv_world::data::Data>,
    zone: ZoneLevel,
    levels: [u32; 3],
) -> (Harness, [EntityId; 3]) {
    use libretrv_world::data::{Data, SkullShares};
    let mut content = Arc::unwrap_or_clone(content_for_shots(1.0, 3.0));
    content.data = Arc::new(Data::clone(&data).with_skulls(SkullShares::NONE));
    let mut t = harness_of(Store::open_in_memory().unwrap(), Arc::new(content), kits);
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    let classes: Vec<_> = (t.registry.content().classes.iter())
        .map(|class| class.id)
        .collect();
    let mut players = [EntityId(0); 3];
    let named = [(1, "Alice"), (2, "Bob"), (3, "Carol")]
        .into_iter()
        .zip(levels);
    for ((session, name), level) in named {
        let progress = classes
            .iter()
            .map(|&class| (class, libretrv_world::Progress::at(level, 0)));
        let mut seed = PlayerSeed::new(t.account(name)).with_progress(progress.collect());
        // Its bullets at their shooter's speed.
        seed.base_stats[27] = 1.0;
        let joined = t
            .registry
            .join(&mut t.store, world, SessionId(session), seed);
        players[usize::try_from(session).unwrap() - 1] = joined_entity(&joined.unwrap(), session);
    }
    (t, players)
}

/// A blow that fells an Uber 9 lair's boss (49,400,000 health, mob_tiers.yaml) in a few.
const FELLING: DamageInfo = DamageInfo {
    flat: 10_000_000,
    ..BLOW
};

/// The players of `placed`, each a session and its x and z off the first lair's boss's spot of
/// the world of session 1, put there from `start` (in [`xp_world`]'s world: Alice beside it, Bob
/// in the lair and Carol 20 blocks outside it); session 1 strikes until the boss falls: the events
/// of the strike that felled it before its lair's clear, then the clear's and a second of ticks'.
fn lair_cleared(
    t: &mut Harness,
    placed: &[(u64, f32, f32)],
    start: Instant,
) -> (Vec<libretrv_world::Outgoing>, Vec<libretrv_world::Outgoing>) {
    let world = t.registry.world_of(SessionId(1)).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let ground = ground_of(TierWorld::of_row(&row).unwrap(), kits());
    let (_, dungeon) = ground.mapped_dungeons().remove(0);
    let spots = dungeon.spots();
    let (_, boss_at) = spots.iter().find(|(s, _)| *s == Spot::Boss).unwrap();
    let here = stand(*boss_at);
    for &(session, x, z) in placed {
        put(t, session, [here[0] + x, here[1], here[2] + z]);
    }
    let woke = t.registry.tick(start);
    let boss = woke.iter().find_map(|outgoing| match &outgoing.event {
        WorldEvent::MobSpawned(view) if view.home == *boss_at => Some(view.entity),
        _ => None,
    });
    let boss = boss.expect("the lair wakes");
    let felled = |outgoing: &libretrv_world::Outgoing| matches!(outgoing.event, WorldEvent::MobHit { mob, died: true, .. } if mob == boss);
    let mut now = start;
    loop {
        now += Duration::from_millis(40);
        assert!(now < start + Duration::from_secs(20), "the boss lives");
        let struck = t.registry.strike(
            SessionId(1),
            Strike::Ability,
            Some(&FELLING),
            now,
            &everyone,
        );
        let mut struck = struck.unwrap().events;
        if struck.iter().any(felled) {
            // The clear, in the kill's frame after it: from its first portal or quest end.
            let clear = |outgoing: &libretrv_world::Outgoing| {
                let event = &outgoing.event;
                matches!(
                    event,
                    WorldEvent::PropSpawned { .. } | WorldEvent::QuestCompleted { .. }
                )
            };
            let mut after = struck.split_off(struck.iter().position(clear).unwrap_or(struck.len()));
            let ticks = (1..=25).map(|step| now + Duration::from_millis(40 * step));
            after.extend(ticks.flat_map(|at| t.registry.tick(at)));
            return (struck, after);
        }
        t.registry.tick(now);
    }
}

/// `session`'s player moved to `at`.
fn put(t: &mut Harness, session: u64, at: [f32; 3]) {
    let at = Position::new(at[0], at[1], at[2]);
    let moved = t
        .registry
        .move_player(SessionId(session), at, Rotation::default(), [0.0; 3]);
    moved.unwrap();
}

/// The experience grants of `player` that the first player is told of among `told`, as amount
/// and kills.
fn grants(told: &[libretrv_world::Outgoing], player: EntityId) -> Vec<(u32, u32)> {
    let told = told.iter().filter(|outgoing| outgoing.to == SessionId(1));
    let gained = told.filter_map(|outgoing| match outgoing.event {
        WorldEvent::ExperienceGained {
            player: whose,
            amount,
            kills,
            ..
        } if whose == player => Some((amount, kills)),
        _ => None,
    });
    gained.collect()
}

/// Also U15 test 2 (notes/sky/plan.md), the land-world regression of the fog per world: a fresh
/// world gives a lone player its own cells alone, and it gets the same back when it rejoins.
#[test]
fn an_adventure_world_tells_its_player_what_it_has_seen() {
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let alice = t.account("Alice");
    let joined = t
        .registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let seen = |events: &[WorldEvent]| -> Vec<libretrv_world::explored::Region> {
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
    let mut known = libretrv_world::explored::Explored::default();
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

/// U15 test 1 on the Drowned World (notes/sky/plan.md; notes/gems/build.md G28): the fog is the
/// world's. A second player joining gets the cells the first revealed with its entry, and each is
/// told of the cells the other reveals.
#[test]
fn a_drowned_worlds_second_player_gets_the_first_players_cells_at_its_entry() {
    use libretrv_world::Outgoing;
    use libretrv_world::explored::{ADVENTURE2_REACH, Explored, Region};
    use libretrv_world::worlds::adventure2::WorldKey;
    let level = ZoneLevel::new(12).unwrap();
    let content = content_with_chest();
    let flat = flat_worlds(&content.blocks);
    let blocks = content.blocks.clone();
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        if let Some(world) = spec.tier {
            let key = WorldKey::of("drowned").unwrap();
            let ground =
                AdventureGround::new(TierWorld::adventure2(key, level, world.seed), template())?;
            let spawn = ground.spawn_column();
            let set =
                ColumnSet::adventure(ground, [libretrv_world::column_origin(spawn[0], spawn[1])])?;
            setup.generator = Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?);
        }
        Ok(setup)
    });
    let store = Store::open_in_memory().unwrap();
    let mut t = Harness::with_options(store, content, factory, options());
    let world = t.registry.fixed_tier_world(&mut t.store, level).unwrap();
    let seen = |events: &[Outgoing], session| -> Vec<Region> {
        let told = to(events, session).into_iter();
        let regions = told.filter_map(|event| match event {
            WorldEvent::Explored { regions } => Some(regions),
            _ => None,
        });
        regions.flatten().collect()
    };
    let at = |t: &Harness, session| {
        t.instance(world)
            .player(SessionId(session))
            .unwrap()
            .position
    };
    let go = |t: &mut Harness, session, to: Position| {
        (t.registry)
            .move_player(SessionId(session), to, Rotation::default(), [0.0; 3])
            .unwrap()
    };
    let mut known = Explored::default();
    // A fresh world: Alice's entry holds her own disc alone; then she goes 600 blocks east.
    let alice = PlayerSeed::new(t.account("Alice"));
    let joined = t.registry.join(&mut t.store, world, SessionId(1), alice);
    let spawn = at(&t, 1);
    assert_eq!(
        seen(&joined.unwrap(), 1),
        known.reveal_disc(spawn.to_array())
    );
    let east = Position::new(spawn.x + 600.0, spawn.y, spawn.z);
    let moved = go(&mut t, 1, east);
    assert_eq!(
        seen(&moved, 1),
        known.reveal_within(east.to_array(), ADVENTURE2_REACH)
    );
    // Bob's entry holds every cell the world has seen, Alice's far ones too.
    let bob = PlayerSeed::new(t.account("Bob"));
    let joined = t
        .registry
        .join(&mut t.store, world, SessionId(2), bob)
        .unwrap();
    let arrival = at(&t, 2);
    let anew = known.reveal_disc(arrival.to_array());
    assert!(known.has(east.x as i32, east.z as i32));
    assert_eq!(seen(&joined, 2), known.regions());
    assert_eq!(
        seen(&joined, 1),
        anew,
        "Alice is told of the cells Bob's disc revealed"
    );
    // Bob goes 600 blocks west: both are told of the regions that changed, whole.
    let west = Position::new(arrival.x - 600.0, arrival.y, arrival.z);
    let moved = go(&mut t, 2, west);
    let changed = known.reveal_within(west.to_array(), ADVENTURE2_REACH);
    assert!(!changed.is_empty());
    assert_eq!(
        (seen(&moved, 1), seen(&moved, 2)),
        (changed.clone(), changed)
    );
}

#[test]
fn an_empty_adventure_world_rests_then_stops_and_comes_back_as_it_was() {
    use libretrv_world::Rest;
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let start = Instant::now();
    assert_eq!(t.registry.rest(start), Rest::Busy);
    let instance = t.registry.instance(world).unwrap();
    let spawn = instance.player(SessionId(1)).unwrap().position;
    let far = Position::new(spawn.x + 600.0, spawn.y, spawn.z);
    (t.registry)
        .move_player(SessionId(1), far, Rotation::default(), [0.0; 3])
        .unwrap();
    t.registry.tick(start);
    t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    // Its residents fall asleep (spawner.sleep_after); then nothing moves or waits in it.
    let mut at = start;
    while t.registry.rest(at) == Rest::Busy && at < start + Duration::from_secs(60) {
        at += Duration::from_secs(1);
        t.registry.tick(at);
    }
    assert!(matches!(t.registry.rest(at), Rest::Until(_)), "it rests");
    assert!(t.registry.stop_idle(&mut t.store, world, at));
    assert!(t.registry.instance(world).is_none());
    // Its next load takes back what it held in memory alone: the fog Alice cleared, both places.
    t.registry.load(&mut t.store, world).unwrap();
    let again = t
        .registry
        .join(&mut t.store, world, SessionId(2), PlayerSeed::new(alice))
        .unwrap();
    let seen: Vec<_> = (to(&again, 2).into_iter())
        .filter_map(|event| match event {
            WorldEvent::Explored { regions } => Some(regions),
            _ => None,
        })
        .flatten()
        .collect();
    let mut known = libretrv_world::explored::Explored::default();
    known.reveal(spawn.to_array());
    known.reveal(far.to_array());
    assert_eq!(seen, known.regions());
}

/// A world whose lair was cleared stops idle and comes back with the lair's completion portals
/// standing from its load at the same cells, each leading where it led.
#[test]
fn a_cleared_dungeons_completion_portals_stand_again_after_an_idle_stop() {
    use libretrv_world::Rest;
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let start = Instant::now();
    lair_cleared(&mut t, &[(1, 1.5, 0.0)], start);
    // The quest portals the player of `session` is shown, in their order, and where each takes
    // her from beside it.
    let quest_portals = |t: &mut Harness, session: u64, now| {
        let shown = t.registry.show_mobs(SessionId(session), now).unwrap();
        let portals: Vec<_> = (to(&shown, session).into_iter())
            .filter_map(|event| match event {
                WorldEvent::PropSpawned {
                    entity,
                    prop: prop @ (Prop::Completion | Prop::Outside),
                    position,
                    ..
                } => Some((entity, prop, position)),
                _ => None,
            })
            .collect();
        let led = portals.into_iter().map(|(entity, prop, at)| {
            put(t, session, [at[0], at[1], at[2] + 1.0]);
            let to = t.registry.portal_use(SessionId(session), Some(entity));
            (prop, at, to.expect("it takes her"))
        });
        led.collect::<Vec<_>>()
    };
    let before = quest_portals(&mut t, 1, start);
    let [
        (Prop::Completion, one, to_other),
        (Prop::Outside, other, to_one),
    ] = before[..]
    else {
        panic!("{before:?}");
    };
    assert_eq!([to_other, to_one], [other, one], "each to the other");
    // She leaves; its lair and residents fall asleep, and it stops.
    t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    let mut at = start + Duration::from_secs(2);
    while t.registry.rest(at) == Rest::Busy && at < start + Duration::from_secs(300) {
        at += Duration::from_secs(1);
        t.registry.tick(at);
    }
    assert!(t.registry.stop_idle(&mut t.store, world, at), "it stops");
    assert!(t.registry.instance(world).is_none());
    // Loaded again, before anyone comes near the lair: the same portals at the same cells, each
    // leading where it led.
    t.registry.load(&mut t.store, world).unwrap();
    t.registry
        .join(&mut t.store, world, SessionId(2), PlayerSeed::new(alice))
        .unwrap();
    assert_eq!(quest_portals(&mut t, 2, at), before);
}

/// A cleared lair's boss chest that nobody broke outlives the lair's sleep and its world's idle
/// stop, its hits as they were, and breaks at its last hit.
#[test]
fn a_cleared_lairs_unbroken_chest_outlives_its_sleep_and_an_idle_stop() {
    use libretrv_world::Rest;
    let sleep_after = tuning().dungeons.sleep_after;
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let start = Instant::now();
    let (_, cleared) = lair_cleared(&mut t, &[(1, 1.5, 0.0)], start);
    let chest_at = (to(&cleared, 1).into_iter())
        .find_map(|event| match event {
            WorldEvent::PropSpawned {
                prop: Prop::Chest(..),
                position,
                ..
            } => Some(position),
            _ => None,
        })
        .expect("the boss's chest");
    // The hits it has left after a swing of the player of `session` beside it at `now`.
    let swing = |t: &mut Harness, session: u64, now| {
        put(t, session, [chest_at[0] + 0.5, chest_at[1], chest_at[2]]);
        let struck = t.registry.strike(
            SessionId(session),
            Strike::Swing { yaw: None },
            None,
            now,
            &everyone,
        );
        let left = to(&struck.unwrap().events, session).into_iter();
        let left = left.filter_map(|event| match event {
            WorldEvent::PropHit { health_after, .. } => Some(health_after),
            _ => None,
        });
        left.collect::<Vec<_>>()
    };
    let now = start + Duration::from_secs(2);
    assert_eq!(swing(&mut t, 1, now), [2]);
    // She goes 400 blocks off for longer than the lair sleeps after: the chest stays.
    put(
        &mut t,
        1,
        [chest_at[0] + 400.0, chest_at[1] + 40.0, chest_at[2] + 400.0],
    );
    let away = now + Duration::from_secs(1);
    t.registry.tick(away);
    let slept = to(
        &t.registry.tick(away + sleep_after + Duration::from_secs(1)),
        1,
    );
    assert!(
        !slept
            .iter()
            .any(|event| matches!(event, WorldEvent::PropRemoved { .. })),
        "{slept:?}"
    );
    // She leaves, the world rests and stops; loaded again, the chest stands with its 2 hits.
    t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    let mut at = away + sleep_after + Duration::from_secs(2);
    while t.registry.rest(at) == Rest::Busy && at < start + Duration::from_secs(400) {
        at += Duration::from_secs(1);
        t.registry.tick(at);
    }
    assert!(t.registry.stop_idle(&mut t.store, world, at), "it stops");
    t.registry.load(&mut t.store, world).unwrap();
    t.registry
        .join(&mut t.store, world, SessionId(2), PlayerSeed::new(alice))
        .unwrap();
    let shown = t.registry.show_mobs(SessionId(2), at).unwrap();
    let chests: Vec<_> = (to(&shown, 2).into_iter())
        .filter_map(|event| match event {
            WorldEvent::PropSpawned {
                prop: Prop::Chest(..),
                position,
                health,
                ..
            } => Some((position, health)),
            _ => None,
        })
        .collect();
    assert_eq!(chests, [(chest_at, 2)]);
    let now = at + Duration::from_secs(1);
    assert_eq!(swing(&mut t, 2, now), [1]);
    assert_eq!(swing(&mut t, 2, now + Duration::from_secs(1)), [0]);
}

#[test]
fn a_join_lays_its_waking_reach_at_once_and_its_stream_circle_a_budget_a_tick() {
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let laid = |t: &Harness| t.registry.instance(world).unwrap().laid_columns();
    let spawner = tuning().spawner;
    let reach = (spawner.wake_radius / 16.0).ceil() as usize + 1;
    let start = Instant::now();
    t.registry.tick(start);
    // The squares of columns a waking player might reach, and a budget of its circle.
    let first = laid(&t);
    assert!(
        first <= (2 * reach + 1).pow(2) + spawner.populate_per_tick,
        "{first}"
    );
    let circle = libretrv_world::stream::stream_offsets(libretrv_world::stream::STREAM_RADIUS);
    let tick = libretrv_world::mobs::TICK;
    for step in 1..=40 {
        t.registry.tick(start + tick * step);
    }
    let whole = laid(&t);
    assert!(whole >= circle.len(), "{whole} of {}", circle.len());
    t.registry.tick(start + tick * 41);
    assert_eq!(laid(&t), whole, "nothing more to lay where it stands");
}

#[test]
fn attacks_wear_an_adventure_worlds_ground() {
    use libretrv_world::attack::AttackReach;
    use libretrv_world::wear::BlockTool;
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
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
    let below = libretrv_world::BlockPos::new(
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
    let clear = libretrv_world::data::Data::builtin()
        .spawn_layers()
        .arrival_clear();
    let spawner = tuning().spawner;
    let (spawn_check, sleep_after) = (spawner.check, spawner.sleep_after);
    let mut t = harness();
    let uber = ZoneLevel::new(4).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, uber).unwrap();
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
            away >= clear - 1.0,
            "the spawn's ring stays clear: {view:?}"
        );
    }
    // Standing still, nothing new comes: the columns are populated and their residents awake.
    let (again, _) = residents_over(&mut t, start + spawn_check * 2, 5, &[]);
    assert!(again.is_empty(), "{again:?}");
    // Far away, those left behind leave her sight at once and go to sleep, and the residents
    // there wake.
    let far = Position::new(spawn.x + 400.0, spawn.y, spawn.z);
    t.registry
        .move_player(SessionId(1), far, Rotation::default(), [0.0; 3])
        .unwrap();
    let kept = |t: &Harness| {
        let instance = t.registry.instance(world).unwrap();
        born.iter()
            .filter(|view| instance.mob(view.entity).is_some())
            .count()
    };
    let later = start + spawn_check * 7;
    let (_, gone) = residents_over(&mut t, later, 2, &born);
    assert_eq!(gone, born.len(), "out of her sight");
    assert_eq!(kept(&t), born.len(), "not asleep before sleep_after");
    residents_over(&mut t, later + sleep_after + spawn_check, 2, &born);
    assert_eq!(kept(&t), 0);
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

/// The first of `born` with no other within a strike's reach, which a kill takes alone.
fn lone(born: &[MobView]) -> MobView {
    let apart = |a: &MobView, b: &MobView| {
        let [dx, dz] = [a.position[0] - b.position[0], a.position[2] - b.position[2]];
        a.entity == b.entity || dx.hypot(dz) > 12.0
    };
    let lone = born
        .iter()
        .find(|view| born.iter().all(|other| apart(view, other)));
    lone.expect("a resident alone").clone()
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
    // An Uber world: residents, one alone among them, stand within the wake radius of its spawn.
    let uber = ZoneLevel::new(4).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, uber).unwrap();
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
    let victim = lone(&born);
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
    // An Uber world: residents, one alone among them, stand within the wake radius of its spawn.
    let uber = ZoneLevel::new(4).unwrap();
    let mut t = harness();
    let world = t.registry.fixed_tier_world(&mut t.store, uber).unwrap();
    let alice = t.account("Alice");
    let enter = |t: &mut Harness| {
        t.registry
            .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
            .unwrap();
    };
    enter(&mut t);
    let start = Instant::now();
    let (born, _) = residents_over(&mut t, start, 2, &[]);
    let victim = lone(&born);
    let now = kill(&mut t, world, &victim, start + spawn_check * 2);
    // trvd's timer writes the kill; then trvd stops.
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
    assert_eq!(
        t.registry.fixed_tier_world(&mut t.store, uber).unwrap(),
        world
    );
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
    let uber = ZoneLevel::new(4).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, uber).unwrap();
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
    use libretrv_world::adventure::dungeons::CLEAR_MARGIN;
    let spawn_check = tuning().spawner.check;
    let mut t = harness();
    let uber = ZoneLevel::new(4).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, uber).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let ground = ground(TierWorld::of_row(&row).unwrap());
    // The cave open to the sky nearest the spawn, and a floor well under its ground.
    let [sx, sz] = ground.spawn_column();
    let mut grid: Vec<(i32, i32)> = (-400..400)
        .step_by(3)
        .flat_map(|x| (-400..400).step_by(3).map(move |z| (sx + x, sz + z)))
        .collect();
    grid.sort_by_key(|&(x, z)| (x - sx).pow(2) + (z - sz).pow(2));
    let cave = grid.into_iter().find_map(|(x, z)| {
        if !ground.open(x, z) {
            return None;
        }
        let top = ground.height(x, z);
        (0..top - 12)
            .rev()
            .find(|&y| {
                ground.solid(x, y - 1, z) && !ground.solid(x, y, z) && !ground.solid(x, y + 1, z)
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
    // The residents near it, each on the ground's top, none down in the cave by it; a dungeon's
    // own mobs are none of them.
    let residents = born.iter().filter(|view| {
        let [bx, _, bz] = view.home;
        ground.dungeons_covering(bx, bz, CLEAR_MARGIN).is_empty()
    });
    let residents: Vec<&MobView> = residents.collect();
    assert!(!residents.is_empty(), "{born:?}");
    for view in residents {
        let [bx, _, bz] = view.home;
        assert!(
            view.home[1] > ground.height(bx, bz),
            "on the ground's top: {view:?}"
        );
        assert!(view.home[1] > y, "not in the cave: {view:?}");
    }
}

/// A Radiant lair of the islands' biome: [`kits`]' room, its tags those of a Dark Heart lair (the
/// boss's, two teleporters, a completion portal and two prisms), with a station on its floor.
fn sky_kits() -> Kits {
    let room = kits_of(KitKind::Lair);
    let kit = Arc::clone(&room.list()[0]);
    let path = kit.pieces[0].shape.path.clone();
    let mut cells = room
        .source()
        .cells(&kit.pieces[0].shape)
        .unwrap()
        .as_ref()
        .clone();
    cells.objects.push(libretrv_content::dungeon::PieceObject {
        pos: [2, 1, 6],
        prefab: "placeable/quest/zq_chassis_interactive".into(),
        turns: 0,
    });
    let mut shape = kit.pieces[0].shape.as_ref().clone();
    let prism = |pos, turns| Joint {
        number: 10,
        turns,
        pos,
    };
    shape
        .tags
        .extend([prism([3, 1, 3], 0), prism([7, 1, 6], 1)]);
    let mut source = MemoryPieces::new();
    source.insert(path, cells);
    let kit = Kit {
        pieces: vec![KitPiece {
            shape: Arc::new(shape),
            quantity: 1,
            weight: 1.0,
        }],
        ..kit.as_ref().clone()
    };
    Kits::with_biomes(vec![(kit, vec![Biome::RadiantIslands])], Arc::new(source))
}

/// A quest marker of five cells: an upright red cross a cell deep.
fn marker() -> Arc<libretrv_content::blueprint::Blueprint> {
    use libretrv_content::blueprint::{Blueprint, Colour, Voxel};
    let red = Colour {
        r: 0xcd,
        g: 0x15,
        b: 0x15,
    };
    let voxels = [[0, 0, 0], [-1, 1, 0], [0, 1, 0], [1, 1, 0], [0, 2, 0]]
        .map(|pos| Voxel {
            pos,
            block_type: 21,
            colour: red,
            flags: 0,
        })
        .to_vec();
    Arc::new(Blueprint {
        version: 5,
        origin: None,
        bounds: None,
        voxels,
        entities: Vec::new(),
    })
}

/// A Sky Realm's lair stands no mob: a player 50 blocks off wakes it, its teleporters standing
/// and its station placed once; the end of its quest stands its completion portal and stamps the
/// marker over it, once.
#[test]
fn a_sky_lair_stands_its_teleporters_without_mobs_and_its_quest_end_marks_it() {
    let mut t = sky_harness(content_with_chest());
    let world = t.registry.sky_world(&mut t.store, 0, 0x5eed).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let ground = ground_of(TierWorld::sky(0x5eed), sky_kits());
    let (_, lair) = ground.mapped_dungeons().remove(0);
    let spots = lair.spots();
    let ([x0, _], [_, z1]) = lair.extent();
    let record = lair.record_spot();
    step(
        &mut t,
        [x0 as f32 - 50.0, record[1] as f32, z1 as f32 + 0.5],
    );
    let start = Instant::now();
    let woke = to(&t.registry.tick(start + Duration::from_secs(1)), 1);
    let props: Vec<(Prop, [f32; 3])> = woke
        .iter()
        .filter_map(|event| match event {
            WorldEvent::PropSpawned { prop, position, .. } => Some((*prop, *position)),
            _ => None,
        })
        .collect();
    let ends: Vec<_> = spots
        .iter()
        .filter(|(s, _)| *s == Spot::Teleporter)
        .collect();
    assert_eq!(props.len(), ends.len() + 1, "{woke:?}");
    assert!(props.contains(&(Prop::DarkHeart, stand(record))));
    // No mob at its spots: the only births are the islands' giants.
    assert!(woke.iter().all(|event| match event {
        WorldEvent::MobSpawned(view) => view.kind == "radiant_giant",
        _ => true,
    }));
    assert!(spots.iter().any(|(s, _)| *s == Spot::Prism));
    // Its station, placed once.
    let placed = to(&t.registry.place_standing_objects(&mut t.store), 1);
    assert!(placed.iter().any(|event| matches!(
        event,
        WorldEvent::ObjectPlaced(view) if view.path.ends_with("zq_chassis_interactive")
    )));
    assert_eq!(t.store.objects().list(world).unwrap().len(), 1);

    // Its quest's end: the completion portal at its tag, the marker over it in one change.
    let ended = to(&t.registry.end_dungeon_quest(world, lair.origin), 1);
    let (_, completion) = spots.iter().find(|(s, _)| *s == Spot::Completion).unwrap();
    assert!(ended.iter().any(|event| matches!(
        event,
        WorldEvent::PropSpawned { prop: Prop::Completion, position, .. } if *position == stand(*completion)
    )));
    let changes: Vec<_> = ended
        .iter()
        .filter_map(|event| match event {
            WorldEvent::BlocksChanged(changes) => Some(changes.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(changes.len(), 1, "{ended:?}");
    let (low, high) = lair.bounds();
    let base = [
        (low[0] + high[0]).div_euclid(2),
        high[1] + 1,
        (low[2] + high[2]).div_euclid(2),
    ];
    let mut cells: Vec<[i32; 3]> = changes[0]
        .iter()
        .map(|change| change.pos.to_array())
        .collect();
    cells.sort_unstable();
    let mut wanted: Vec<[i32; 3]> = [[0, 0, 0], [-1, 1, 0], [0, 1, 0], [1, 1, 0], [0, 2, 0]]
        .map(|p| [base[0] + p[0], base[1] + p[1], base[2] + p[2]])
        .to_vec();
    wanted.sort_unstable();
    assert_eq!(cells, wanted);
    assert!(changes[0].iter().all(|change| !change.block.is_air()));
    assert!(t.registry.end_dungeon_quest(world, lair.origin).is_empty());
}

/// `content` on the fixture's palette with a red colour block for [`marker`].
fn with_red(content: Arc<libretrv_world::WorldContent>) -> Arc<libretrv_world::WorldContent> {
    let mut palette = palette();
    palette
        .entries
        .push(libretrv_content::tables::PaletteEntry {
            index: 8,
            path: "placeable/block/color/red_02".into(),
            block_type: None,
            flags: None,
            value: None,
            raw: [Some(48), Some(0), Some(2 * 0xcd_1515)],
        });
    let mut content = Arc::unwrap_or_clone(content);
    content.blocks = libretrv_world::BlockCatalog::from_palette(&palette).unwrap();
    Arc::new(content)
}

/// A harness whose Sky Realm worlds stand on their ground with [`sky_kits`] and [`marker`], its
/// content `content` with a red colour block for the marker ([`with_red`]).
fn sky_harness(content: Arc<libretrv_world::WorldContent>) -> Harness {
    let content = with_red(content);
    let blocks = content.blocks.clone();
    let flat = flat_worlds(&content.blocks);
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let (WorldKind::SkyRealm, Some(world)) = (spec.kind, spec.tier) else {
            return flat.setup(spec);
        };
        let ground = ground_of(world, sky_kits()).with_quest_marker(marker());
        let spawn = ground.spawn_column();
        let set =
            ColumnSet::adventure(ground, [libretrv_world::column_origin(spawn[0], spawn[1])])?;
        let mut config = libretrv_world::InstanceConfig::adventure();
        config.bounds =
            libretrv_store::Aabb::from_corners([-8_192, 0, -8_192], [8_192, 255, 8_192]);
        Ok(libretrv_world::InstanceSetup {
            config,
            generator: Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?),
            initial_protection: Vec::new(),
            initial_objects: Vec::new(),
            geode: None,
        })
    });
    let store = Store::open_in_memory().unwrap();
    Harness::with_options(store, content, factory, options())
}

/// A Dark Heart started by the Loot key stands a prism on each of its lair's prism spots in its
/// turn; a hit breaks a prism, whose tag gives the player a Radiant Shard; 45 s later the quest
/// grants its experience and its rewards, stands the lair's completion portal and the marker,
/// and the prism left goes 40 ms after; an ended Dark Heart does not start again.
#[test]
fn a_dark_heart_started_by_the_loot_key_stands_its_prisms_and_ends_at_45_s() {
    use libretrv_content::tables::{ItemCatalog, ItemDef, Prefab, Prefabs, prefab_key};
    use libretrv_world::dark_hearts::HeartChange;
    const SHARD: &str = "item/crafting/radiantshard";
    let data = libretrv_world::data::Data::builtin();
    // The install's prism (FACT, its 0xD4).
    let prism = Prefab {
        path: prefab_key(data.prop_prefab(Prop::Prism)),
        tags: vec!["harvestingradiantprism".into()],
        ..Default::default()
    };
    let item = |path, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let items = vec![
        item(SHARD, "Crafting"),
        item("item/lootbox/radiant", "Items"),
    ];
    let content = Arc::unwrap_or_clone(content_with_chest());
    let content = content.with_prefabs(Prefabs::from_prefabs([prism]));
    let content = content.with_items(ItemCatalog::from_items(items));
    let mut t = sky_harness(Arc::new(content));
    let world = t.registry.sky_world(&mut t.store, 0, 0x5eed).unwrap();
    let alice = t.account("Alice");
    let joined = t
        .registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let alice = joined_entity(&joined, 1);
    let ground = ground_of(TierWorld::sky(0x5eed), sky_kits());
    let (_, lair) = ground.mapped_dungeons().remove(0);
    let heart = stand(lair.record_spot());
    step(&mut t, [heart[0] + 1.0, heart[1], heart[2]]);
    let start = Instant::now();
    let woke = to(&t.registry.tick(start + Duration::from_secs(1)), 1);
    let quest = woke.iter().find_map(|event| match event {
        WorldEvent::HeartShown(quest) => Some(quest.clone()),
        _ => None,
    });
    let quest = quest.expect("the Dark Heart's quest");
    assert_eq!(quest.prisms, lair.prism_spots());
    assert_eq!(quest.prisms.len(), 2);

    // The Loot key: a prism on every spot, in its turn, and the quest's start.
    let now = start + Duration::from_millis(1_100);
    let started = to(&t.registry.use_skulls(SessionId(1), None, now).unwrap(), 1);
    let prisms: Vec<(EntityId, [f32; 3], Option<f32>)> = started
        .iter()
        .filter_map(|event| match event {
            WorldEvent::PropSpawned {
                entity,
                prop: Prop::Prism,
                position,
                yaw,
                health: 1,
                ..
            } => Some((*entity, *position, *yaw)),
            _ => None,
        })
        .collect();
    let wanted: Vec<_> = (quest.prisms.iter())
        .map(|&(at, turns)| {
            (
                stand(at),
                Some(f32::from(turns) * std::f32::consts::FRAC_PI_2),
            )
        })
        .collect();
    let got: Vec<_> = prisms.iter().map(|&(_, at, yaw)| (at, yaw)).collect();
    assert_eq!(got, wanted);
    assert!(started.contains(&WorldEvent::HeartChanged {
        quest: quest.quest,
        trigger: quest.trigger,
        change: HeartChange::Started(now),
    }));
    assert!(t.registry.use_skulls(SessionId(1), None, now).is_none());

    // A swing beside the first prism breaks it, and its tag gives her one Radiant Shard.
    let (first, at, _) = prisms[0];
    step(&mut t, [at[0] + 0.5, at[1], at[2]]);
    let hit = now + Duration::from_millis(500);
    let swing = Strike::Swing { yaw: None };
    let struck = t.registry.strike(SessionId(1), swing, None, hit, &everyone);
    let struck = to(&struck.unwrap().events, 1);
    let broke = |event: &WorldEvent| matches!(event, WorldEvent::PropHit { entity, health_after: 0, .. } if *entity == first);
    assert!(struck.iter().any(broke), "{struck:?}");
    assert!(struck.iter().any(|event| matches!(
        event,
        WorldEvent::LootCollected(cube) if cube.prefab == SHARD && cube.count == 1 && cube.owner == alice
    )));

    // 45 s after the start, in one frame: her experience, the rewards, the portal and the marker.
    let last = data.tuning().dark_heart.last;
    let early = to(&t.registry.tick(now + last - Duration::from_millis(10)), 1);
    assert!(
        !early
            .iter()
            .any(|event| matches!(event, WorldEvent::HeartChanged { .. }))
    );
    let ended = to(&t.registry.tick(now + last), 1);
    let gained = ended.iter().find_map(|event| match event {
        WorldEvent::ExperienceGained { player, amount, .. } if *player == alice => Some(*amount),
        _ => None,
    });
    assert_eq!(gained, Some(data.tuning().xp.slowed(46.0)));
    let [x, y, z] = lair.record_spot().map(|v| v as f32);
    assert!(ended.contains(&WorldEvent::HeartChanged {
        quest: quest.quest,
        trigger: quest.trigger,
        change: HeartChange::Ended {
            granted: Some([x + 0.5, y, z - 0.5]),
            portals: true,
        },
    }));
    assert!(ended.iter().any(|event| matches!(
        event,
        WorldEvent::PropSpawned {
            prop: Prop::Completion,
            ..
        }
    )));
    assert!(
        ended
            .iter()
            .any(|event| matches!(event, WorldEvent::BlocksChanged(_)))
    );
    // The prism left goes 40 ms later.
    let (second, at, _) = prisms[1];
    let removal = data.tuning().dark_heart.removal;
    let gone = to(&t.registry.tick(now + last + removal), 1);
    assert!(gone.contains(&WorldEvent::PropRemoved {
        entity: second,
        position: at,
    }));
    step(&mut t, [heart[0] + 1.0, heart[1], heart[2]]);
    let later = now + last + Duration::from_secs(1);
    assert!(t.registry.use_skulls(SessionId(1), None, later).is_none());
}

/// The Sky Realm's loot: a Radiant Giant's kill gives its killer the giant's own 115 experience
/// (slowed), whatever the zone level, one cube of 18, 20, 22 or 24 Radiant Shards and a loot piece
/// of the world's own row, Legendary or Relic; a radiant plant broken gives Glim near 44 % of the
/// time where a land plant gives none, and a Sky ore cell its Sky ore and, rarely, the Golden Vale
/// egg fragment.
#[test]
fn the_sky_realms_giants_plants_and_ore_give_its_loot() {
    use libretrv_content::kiwi::Cell;
    use libretrv_content::tables::{ItemCatalog, ItemDef, LootSpec, Prefab, Prefabs, item_rarity};
    use libretrv_world::inventory::ItemData;
    const SHARD: &str = "item/crafting/radiantshard";
    const GLIM: &str = "item/crafting/warpseed";
    const SKY_ORE: &str = "item/crafting/ore_sky";
    const FRAGMENT: &str = "item/dragon/egg/bird_notrade_fragment";
    let data = libretrv_world::data::Data::builtin();
    // The install's giant (FACT): its loot tag, one piece, Legendary at least, 45 blocks.
    let giant = Prefab {
        path: "npc/giant_radiant".into(),
        tags: vec!["radiantgiant".into()],
        loot: Some(LootSpec {
            count: 1.0,
            floor: item_rarity::LEGENDARY,
            reach: 45.0,
        }),
        ..Default::default()
    };
    let stack = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let shots = content_for_shots(1.0, 3.0);
    let prefabs = shots.prefabs.iter().cloned().chain([giant.clone()]);
    let added = [
        stack(SHARD, "Crafting"),
        stack(GLIM, "Crafting"),
        stack(SKY_ORE, "Crafting"),
        stack("item/lootbox/radiant", "Items"),
        stack(FRAGMENT, "Items"),
    ];
    let items = shots.items.items.iter().cloned().chain(added).collect();
    let content = (*shots)
        .clone()
        .with_prefabs(Prefabs::from_prefabs(prefabs));
    let content = Arc::new(content.with_items(ItemCatalog::from_items(items)));
    let mut t = sky_harness(Arc::clone(&content));
    let world = t.registry.sky_world(&mut t.store, 0, 0x5eed).unwrap();
    let seed = PlayerSeed::new(t.account("Alice"));
    let joined = t.registry.join(&mut t.store, world, SessionId(1), seed);
    let alice = joined_entity(&joined.unwrap(), 1);
    let mut now = Instant::now();
    t.registry.tick(now);
    for _ in 0..12 {
        now += Duration::from_millis(500);
        let mut seed = mob("radiant_giant", 1.0);
        seed.prefab = Some(Arc::new(giant.clone()));
        let spawned = t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap();
        step(&mut t, spawned.mobs[0].position);
        now += Duration::from_millis(100);
        let struck = t
            .registry
            .strike(SessionId(1), Strike::Ability, Some(&BLOW), now, &everyone);
        let told = to(&struck.unwrap().events, 1);
        let gained = told.iter().find_map(|event| match event {
            WorldEvent::ExperienceGained {
                player,
                amount,
                kills: 1,
                ..
            } if *player == alice => Some(*amount),
            _ => None,
        });
        assert_eq!(gained, Some(data.tuning().xp.slowed(115.0)), "{told:?}");
        let shards: Vec<u32> = (told.iter())
            .filter_map(|event| match event {
                WorldEvent::LootCollected(cube) if cube.prefab == SHARD => Some(cube.count),
                _ => None,
            })
            .collect();
        assert!(matches!(shards[..], [18 | 20 | 22 | 24]), "{shards:?}");
        let rarities: Vec<i64> = (told.iter())
            .filter_map(|event| match event {
                WorldEvent::LootSpawned(cube) => match &cube.data {
                    ItemData::Gear(piece) => Some(piece.rarity),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        let sky_row = [item_rarity::LEGENDARY, item_rarity::RELIC];
        assert!(
            matches!(rarities[..], [rarity] if sky_row.contains(&rarity)),
            "{rarities:?}"
        );
    }

    // The islands' blocks, broken 4,000 times each with seeded dice.
    let breaks = |cell: Cell, biome: Biome| {
        let mut given = std::collections::BTreeMap::new();
        for seed in 0..4_000_u64 {
            let items = libretrv_world::drops::of_break(
                cell,
                Some(biome),
                &content,
                libretrv_world::loot_tags::RollAt::new(0, 0),
                || seed,
            );
            for item in items {
                *given.entry(item.prefab).or_insert(0) += item.count;
            }
        }
        given
    };
    let plant = Cell {
        kind: 8,
        data: 11,
        light: 0,
    };
    let glim = breaks(plant, Biome::RadiantIslands)[GLIM];
    assert!((1_640..=1_880).contains(&glim), "{glim} Glim in 4,000");
    assert_eq!(breaks(plant, Biome::RadiantBigIsland).len(), 1);
    // A biome without a row of its own: the adventure worlds' one rate (data/loot.yaml
    // `plants_elsewhere`, 36 %).
    let elsewhere = breaks(plant, Biome::Highlands)[GLIM];
    assert!(
        (1_320..=1_560).contains(&elsewhere),
        "{elsewhere} Glim in 4,000"
    );
    let ore = Cell {
        kind: libretrv_world::adventure::ORE_KIND,
        data: 8,
        light: 0,
    };
    let given = breaks(ore, Biome::RadiantIslands);
    assert_eq!(given[SKY_ORE], 4_000);
    let fragments = given.get(FRAGMENT).copied().unwrap_or(0);
    assert!(
        (10..=50).contains(&fragments),
        "{fragments} fragments in 4,000"
    );
}

/// A level 12 Drowned World's first hex of a zone of `biome` in the map's rings that stands the
/// room as the Large `kit` with two more NPC cells and three quest cells: the dungeon, and what a
/// player beside its boss cell saw woken in the tick after.
fn a_drowned_large_woken(
    kit: &'static str,
    biome: Biome,
) -> (
    Arc<libretrv_world::dungeons::PlacedDungeon>,
    Vec<WorldEvent>,
) {
    use libretrv_world::worlds::adventure2::WorldKey;
    let npcs = [[2, 1, 2], [6, 1, 6], [3, 1, 6], [6, 1, 3]];
    let rooms = [[1, 1, 7], [7, 1, 1], [7, 1, 7]];
    let extra: Vec<(u8, [i32; 3])> = (npcs[2..].iter().map(|&at| (1, at)))
        .chain(rooms.iter().map(|&at| (3, at)))
        .collect();
    let kits = move || kits_called(kit, KitKind::Dungeon, &extra);
    let level = ZoneLevel::new(12).unwrap();
    let drowned = move |world: TierWorld| {
        let world = TierWorld::adventure2(WorldKey::of("drowned").unwrap(), level, world.seed);
        let ground = AdventureGround::new(world, template())
            .unwrap()
            .with_dungeons(kits());
        let mut hexes = (1..=12).flat_map(|ring| libretrv_world::zones::Hex::ORIGIN.ring(ring));
        let placed = |hex| ground.clone().with_placed([(hex, kit.to_owned())]);
        let of_biome = |hex| {
            let placed = placed(hex);
            let Some(dungeon) = placed.dungeons_of(hex).first().cloned() else {
                return false;
            };
            let zone = placed.zone_at(dungeon.origin[0], dungeon.origin[2]);
            zone.is_some_and(|zone| placed.recipe().zones[zone].biome == biome)
        };
        let hex = hexes.find(|&hex| of_biome(hex));
        (placed(hex.expect("a hex stands it")), hex.unwrap())
    };
    let content = content_with_chest();
    let flat = flat_worlds(&content.blocks);
    let blocks = content.blocks.clone();
    let made = drowned.clone();
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        if spec.kind == WorldKind::Adventure
            && let Some(world) = spec.tier
        {
            let (ground, _) = made(world);
            let spawn = ground.spawn_column();
            let set =
                ColumnSet::adventure(ground, [libretrv_world::column_origin(spawn[0], spawn[1])])?;
            setup.generator = Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?);
        }
        Ok(setup)
    });
    let mut t = Harness::with_options(
        Store::open_in_memory().unwrap(),
        content,
        factory,
        options(),
    );
    let world = t.registry.fixed_tier_world(&mut t.store, level).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let (ground, hex) = drowned(TierWorld::of_row(&row).unwrap());
    let dungeon = ground.dungeons_of(hex)[0].clone();
    assert_eq!(dungeon.class, KitClass::Large);
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let (boss_at, _) = dungeon.boss_spot().unwrap();
    let here = stand(boss_at);
    step(&mut t, [here[0] + 1.5, here[1], here[2]]);
    let woke = to(&t.registry.tick(Instant::now() + Duration::from_secs(1)), 1);
    (dungeon, woke)
}

/// What a Large of `kit` in a zone of `biome` woke ([`a_drowned_large_woken`]) stands by the row
/// `row`: its boss on its
/// boss cell, born in the tick its boss controller is first shown, its quest one of the row's
/// bosses naming it; two rooms on two of its three quest cells, each one of the row's rooms, a
/// kill's boss its quest's; a resident of the row's on every NPC cell's column, at its integer
/// corner, tagged `dungeon`. The boss quest's name.
fn stands_its_row(
    (kit, biome): (&'static str, Biome),
    row: &libretrv_world::dungeon_runs::KitRow,
) -> String {
    use libretrv_world::kill_quests::QuestRole;
    let (dungeon, woke) = a_drowned_large_woken(kit, biome);
    let data = libretrv_world::data::Data::builtin();
    let quests = libretrv_world::world_quests::WorldQuests::builtin();
    let prefab = |view: &MobView| data.named(&view.kind).unwrap().prefab.clone();
    let born: Vec<&MobView> = (woke.iter())
        .filter_map(|event| match event {
            WorldEvent::MobSpawned(view) => Some(view),
            _ => None,
        })
        .collect();
    let shown: Vec<_> = (woke.iter())
        .filter_map(|event| match event {
            WorldEvent::KillQuestShown(quest) => Some(quest),
            _ => None,
        })
        .collect();
    let totems: Vec<_> = (woke.iter())
        .filter_map(|event| match event {
            WorldEvent::QuestShown { at, name, .. } => Some((*at, name.clone())),
            _ => None,
        })
        .collect();
    let column = |at: [i32; 3]| [at[0], at[2]];
    let born_at = |at: [i32; 3]| born.iter().find(|view| column(view.home) == column(at));
    // The boss controller and its boss, in one tick.
    let (boss_at, _) = dungeon.boss_spot().unwrap();
    let [boss_quest] = shown
        .iter()
        .filter(|q| q.role == QuestRole::Boss)
        .collect::<Vec<_>>()[..]
    else {
        panic!("{shown:?}");
    };
    assert_eq!(boss_quest.at, boss_at);
    let name = boss_quest.name.clone().unwrap();
    assert!(row.bosses.contains_key(&name), "{name}");
    let kill = quests.kill_named(&name, &[]).unwrap();
    let boss = born_at(boss_at).expect("its boss");
    assert_eq!(prefab(boss), format!("npc/{}", kill.boss));
    // Two rooms on two of the three quest cells, each its quest's: a kill's boss or skulls.
    let cells_of = |wanted: Spot| {
        let spots = dungeon
            .spots()
            .into_iter()
            .filter(move |(spot, _)| *spot == wanted);
        spots.map(|(_, at)| at).collect::<Vec<[i32; 3]>>()
    };
    let lesser = (shown.iter().filter(|q| q.role == QuestRole::Lesser))
        .map(|q| (q.at, q.name.clone()))
        .chain(totems);
    let lesser: Vec<([i32; 3], Option<String>)> = lesser.collect();
    assert_eq!(lesser.len(), 2, "{shown:?}");
    let cells = cells_of(Spot::Quest);
    for (at, name) in &lesser {
        assert!(cells.contains(at), "{lesser:?} {cells:?}");
        let name = name.as_deref().unwrap();
        assert!(row.rooms.contains_key(name), "{name}");
        if let Some(kill) = quests.kill_named(name, &[]) {
            let boss = born_at(*at).expect("its lesser boss");
            assert_eq!(prefab(boss), format!("npc/{}", kill.boss));
        }
    }
    // A resident on every NPC cell, at its integer corner, of the row's.
    let npc_columns: Vec<[i32; 2]> = cells_of(Spot::Enemy).into_iter().map(column).collect();
    let residents: Vec<&&MobView> = (born.iter())
        .filter(|view| npc_columns.contains(&column(view.home)))
        .collect();
    assert_eq!(residents.len(), npc_columns.len(), "{born:?}");
    for resident in residents {
        let [x, _, z] = resident.position;
        assert_eq!([x, z], column(resident.home).map(|v| v as f32));
        let own = prefab(resident);
        assert!(
            row.residents.keys().any(|mob| own == format!("npc/{mob}")),
            "{own}"
        );
        assert!(
            resident.tags.iter().any(|tag| tag == "dungeon"),
            "{:?}",
            resident.tags
        );
    }
    name
}

/// The Drowned World's kits' book.
fn drowned_kits() -> &'static libretrv_world::dungeon_runs::KitBook {
    use libretrv_world::worlds::adventure2::WorldKey;
    let file = WorldKey::of("drowned").unwrap().file();
    file.kits.as_ref().unwrap()
}

/// D14 test 2 in a world (notes/water/plan.md D14; OBSERVED water/gap-2-6.md §4-5): a Drowned
/// World's Large of a kit with a row (the room as rainbowtree) stands its kit's crew
/// ([`stands_its_row`]): its boss the wildfae king or queen.
#[test]
fn a_drowned_worlds_large_stands_its_kits_residents_and_its_boss_with_its_controller() {
    let kit = ("rainbowtree", Biome::FloodHighlands);
    let name = stands_its_row(kit, &drowned_kits().rows["rainbowtree"]);
    let king = "quest_kill_wildfae_king_dungeon";
    assert!([king, "quest_kill_wildfae_queen_dungeon"].contains(&name.as_str()));
}

/// Playtest 1 issue 2 (OBSERVED gap-2-6 §4-5: every held Large stood a boss controller, two rooms
/// with quests and a resident on every NPC cell): a fae Large no capture held (ziggurat) stands
/// its zone's held Large's crew ([`stands_its_row`]), not dark fae residents as mini bosses.
#[test]
fn a_drowned_worlds_unseen_large_stands_its_zones_crew() {
    let book = drowned_kits();
    let row = book
        .row("ziggurat", KitClass::Large, Biome::FloodFae)
        .unwrap();
    assert_eq!(row.residents, book.rows["faestatue"].residents);
    stands_its_row(("ziggurat", Biome::FloodFae), &row);
}

/// A Drowned World's kit wakes when a player comes within 64 blocks of its pieces (tuning.yaml
/// `kit_wake_reach`; OBSERVED: its 24 lair quest bosses born with the player 47 to 76 blocks from
/// the lair, median 62), so its crew stands before the player gets there: none of it at 66
/// blocks, its boss at 60, where any other world's dungeon (`wake_reach` 32) still sleeps.
#[test]
fn a_drowned_worlds_kit_stands_its_crew_before_a_player_gets_there() {
    use libretrv_world::worlds::adventure2::WorldKey;
    let level = ZoneLevel::new(12).unwrap();
    // The room as rainbowtree, placed in the first hex of the map's rings that stands it.
    let drowned = move |world: TierWorld| {
        let world = TierWorld::adventure2(WorldKey::of("drowned").unwrap(), level, world.seed);
        let kits = kits_called("rainbowtree", KitKind::Dungeon, &[]);
        let ground = AdventureGround::new(world, template())
            .unwrap()
            .with_dungeons(kits);
        let placed = |hex| {
            ground
                .clone()
                .with_placed([(hex, "rainbowtree".to_owned())])
        };
        let mut hexes = (1..=6).flat_map(|ring| libretrv_world::zones::Hex::ORIGIN.ring(ring));
        let hex = hexes.find(|&hex| !placed(hex).dungeons_of(hex).is_empty());
        (placed(hex.expect("a hex stands it")), hex.unwrap())
    };
    let content = content_with_chest();
    let flat = flat_worlds(&content.blocks);
    let blocks = content.blocks.clone();
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        if let Some(world) = spec.tier {
            let (ground, _) = drowned(world);
            let spawn = ground.spawn_column();
            let origin = libretrv_world::column_origin(spawn[0], spawn[1]);
            let set = ColumnSet::adventure(ground, [origin])?;
            setup.generator = Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?);
        }
        Ok(setup)
    });
    let store = Store::open_in_memory().unwrap();
    let mut t = Harness::with_options(store, content, factory, options());
    let world = t.registry.fixed_tier_world(&mut t.store, level).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let (ground, hex) = drowned(TierWorld::of_row(&row).unwrap());
    let dungeon = ground.dungeons_of(hex)[0].clone();
    let alice = PlayerSeed::new(t.account("Alice"));
    t.registry
        .join(&mut t.store, world, SessionId(1), alice)
        .unwrap();
    // Its mobs standing with a player `off` blocks east of its pieces.
    let ([_, z0], [x1, z1]) = dungeon.extent();
    let mut now = Instant::now();
    let mut crew = |t: &mut Harness, off: i32| {
        let z = (z0 + z1) as f32 / 2.0;
        step(t, [(x1 + off) as f32 + 0.5, dungeon.origin[1] as f32, z]);
        now += Duration::from_secs(1);
        t.registry.tick(now);
        let mobs = t.instance(world).mobs();
        mobs.filter(|mob| dungeon.covers(mob.home[0], mob.home[2], 0))
            .count()
    };
    assert_eq!(crew(&mut t, 66), 0);
    assert!(crew(&mut t, 60) > 0);
}

/// U9 in a world (notes/sky/plan.md U9, gems G38): a Cursed Skylands lair of a kit with a row
/// (the room as lair/highlands/beehive, the only kit its highland lair layer finds), sited on its
/// land, wakes its kit row's crew as a player comes near: a resident on each of its NPC cells, of
/// the row's (bee, bee_firefly, shadow_knight; OBSERVED gap-1-6 section 2).
#[test]
fn a_skylands_lair_wakes_its_kit_rows_crew() {
    use libretrv_world::worlds::adventure2::WorldKey;
    const KIT: &str = "lair/highlands/beehive";
    let level = ZoneLevel::new(8).unwrap();
    let skylands = move |world: TierWorld| {
        let world = TierWorld::adventure2(WorldKey::of("skylands").unwrap(), level, world.seed);
        let ground = AdventureGround::new(world, template())
            .unwrap()
            .with_dungeons(kits_called(KIT, KitKind::Lair, &[]));
        let mut hexes = (2..=8).flat_map(|ring| libretrv_world::zones::Hex::ORIGIN.ring(ring));
        let lair = |hex| {
            let found = ground.dungeons_of(hex);
            found
                .iter()
                .find(|d| d.class == KitClass::Lair && !d.in_air())
                .cloned()
        };
        let hex = hexes.find(|&hex| lair(hex).is_some());
        let lair = lair(hex.expect("a hex stands it")).unwrap();
        (ground, lair)
    };
    let content = content_with_chest();
    let flat = flat_worlds(&content.blocks);
    let blocks = content.blocks.clone();
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        if let Some(world) = spec.tier {
            let (ground, _) = skylands(world);
            let spawn = ground.spawn_column();
            let origin = libretrv_world::column_origin(spawn[0], spawn[1]);
            let set = ColumnSet::adventure(ground, [origin])?;
            setup.generator = Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?);
        }
        Ok(setup)
    });
    let store = Store::open_in_memory().unwrap();
    let mut t = Harness::with_options(store, content, factory, options());
    let world = t.registry.fixed_tier_world(&mut t.store, level).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let (_, lair) = skylands(TierWorld::of_row(&row).unwrap());
    let alice = PlayerSeed::new(t.account("Alice"));
    t.registry
        .join(&mut t.store, world, SessionId(1), alice)
        .unwrap();
    let ([_, z0], [x1, z1]) = lair.extent();
    let z = (z0 + z1) as f32 / 2.0;
    step(&mut t, [(x1 + 10) as f32 + 0.5, lair.origin[1] as f32, z]);
    t.registry.tick(Instant::now() + Duration::from_secs(1));
    let data = libretrv_world::data::Data::builtin();
    let file = WorldKey::of("skylands").unwrap().file();
    let row = &file.kits.as_ref().unwrap().rows[KIT];
    let column = |at: [i32; 3]| [at[0], at[2]];
    let npcs: Vec<[i32; 2]> = (lair.spots().into_iter())
        .filter(|(spot, _)| *spot == Spot::Enemy)
        .map(|(_, at)| column(at))
        .collect();
    let mobs = t.instance(world).mobs();
    let crew: Vec<&MobView> = mobs
        .filter(|mob| npcs.contains(&column(mob.home)))
        .collect();
    assert_eq!(crew.len(), npcs.len(), "{crew:?}");
    for mob in crew {
        let prefab = &data.named(&mob.kind).unwrap().prefab;
        assert!(
            row.residents
                .keys()
                .any(|kind| *prefab == format!("npc/{kind}")),
            "{prefab}"
        );
    }
}

/// G27 (gems D3b; INFERRED the runtime, gems GQ3): a Drowned World lair whose kit runs only a
/// swarm (davyjones: the undead pirates, 30 to kill, 10 alive at most, 10 a call) stands its
/// totem on its controller's cell in place of a boss, its quest the swarm. The Loot key calls 10,
/// born tagged `swarmer`; each look after deaths calls more, never above 10 alive nor 30 born,
/// while its count goes up; the 30th death ends it as a boss's would (G5): the totem goes, the
/// lair chest stands at the rewards point, then the quest's end, credited to the player by its
/// name with the lair's chest role, and the lair is cleared.
#[test]
fn a_drowned_lairs_swarm_counts_to_its_kills_with_at_most_its_live_cap_and_ends_as_a_boss() {
    use libretrv_world::kill_quests::{Objective, QuestRole, SWARM_TAG};
    use libretrv_world::skulls::Stage;
    use libretrv_world::worlds::adventure2::WorldKey;
    const KIT: &str = "lair/isletreasure/davyjones";
    let kits = || kits_called(KIT, KitKind::Lair, &[]);
    let level = ZoneLevel::new(12).unwrap();
    let drowned = move |world: TierWorld| {
        let world = TierWorld::adventure2(WorldKey::of("drowned").unwrap(), level, world.seed);
        let ground = AdventureGround::new(world, template())
            .unwrap()
            .with_dungeons(kits());
        let mut hexes = (1..=6).flat_map(|ring| libretrv_world::zones::Hex::ORIGIN.ring(ring));
        let placed = |hex| ground.clone().with_placed([(hex, KIT.to_owned())]);
        let hex = hexes.find(|&hex| !placed(hex).dungeons_of(hex).is_empty());
        (placed(hex.expect("a hex stands it")), hex.unwrap())
    };
    let content = content_with_chest();
    let flat = flat_worlds(&content.blocks);
    let blocks = content.blocks.clone();
    let made = drowned;
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        if spec.kind == WorldKind::Adventure
            && let Some(world) = spec.tier
        {
            let (ground, _) = made(world);
            let spawn = ground.spawn_column();
            let set =
                ColumnSet::adventure(ground, [libretrv_world::column_origin(spawn[0], spawn[1])])?;
            setup.generator = Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?);
        }
        Ok(setup)
    });
    let store = Store::open_in_memory().unwrap();
    let mut t = Harness::with_options(store, content, factory, options());
    let world = t.registry.fixed_tier_world(&mut t.store, level).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let (ground, hex) = drowned(TierWorld::of_row(&row).unwrap());
    let dungeon = ground.dungeons_of(hex)[0].clone();
    assert_eq!(dungeon.class, KitClass::Lair);
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let (boss_at, _) = dungeon.boss_spot().unwrap();
    let here = stand(boss_at);
    step(&mut t, [here[0] - 1.5, here[1], here[2]]);
    let start = Instant::now();
    let woke = to(&t.registry.tick(start + Duration::from_secs(1)), 1);
    let shown = woke.iter().find_map(|event| match event {
        WorldEvent::KillQuestShown(shown) => Some(shown.clone()),
        _ => None,
    });
    let shown = shown.expect("its controller's quest");
    assert_eq!((shown.role, shown.at), (QuestRole::Lair, boss_at));
    let Objective::Swarm(swarm) = &shown.objective else {
        panic!("a swarm: {shown:?}");
    };
    assert_eq!(shown.name.as_deref(), Some(swarm.quest.as_str()));
    assert_eq!(
        (swarm.mob.as_str(), swarm.kills, swarm.live, swarm.call),
        ("biped_pirate_undead_melee", 30, 10, 10)
    );
    let totem = woke.iter().find_map(|event| match event {
        WorldEvent::PropSpawned {
            entity,
            prop: Prop::Skulls,
            quest: Some(quest),
            ..
        } if *quest == shown.quest => Some(*entity),
        _ => None,
    });
    let totem = totem.expect("its totem");
    let data = libretrv_world::data::Data::builtin();
    let pirate = swarm.prefab();
    let born_in = |told: &[WorldEvent]| -> Vec<MobView> {
        let born = told.iter().filter_map(|event| match event {
            WorldEvent::MobSpawned(view) if data.named(&view.kind).unwrap().prefab == pirate => {
                Some(view.clone())
            }
            _ => None,
        });
        born.collect()
    };
    let boss = woke
        .iter()
        .any(|event| matches!(event, WorldEvent::MobSpawned(view) if view.home == boss_at));
    assert!(
        !boss && born_in(&woke).is_empty(),
        "no boss nor swarm before the start"
    );
    // The Loot key calls the first 10; every look after deaths, more, until 30 died.
    let mut now = start + Duration::from_millis(1_100);
    let mut told = to(&t.registry.use_skulls(SessionId(1), None, now).unwrap(), 1);
    let (mut born, mut counts, mut ended) = (Vec::new(), Vec::new(), Vec::new());
    for _ in 0..6 {
        let calls = told.iter().filter_map(|event| match event {
            WorldEvent::QuestChanged {
                quest,
                stage: Stage::Swarm { live, killed, .. },
                ..
            } if *quest == shown.quest => Some((live.len(), *killed)),
            _ => None,
        });
        counts.extend(calls);
        let views = born_in(&told);
        assert!(views.len() <= 10, "{} in a call", views.len());
        for view in &views {
            assert!(
                view.tags.iter().any(|tag| tag == SWARM_TAG),
                "{:?}",
                view.tags
            );
        }
        born.extend(views.into_iter().map(|view| view.entity));
        if told
            .iter()
            .any(|event| matches!(event, WorldEvent::KillQuestEnded { .. }))
        {
            ended = told;
            break;
        }
        t.registry
            .kill_mobs(SessionId(1), 12.0, false, now)
            .unwrap();
        told = Vec::new();
        for _ in 0..15 {
            now += Duration::from_millis(40);
            told.extend(to(&t.registry.tick(now), 1));
        }
    }
    assert_eq!(
        counts,
        [(10, 0), (10, 10), (10, 20)],
        "alive and killed at each call"
    );
    born.sort_unstable();
    born.dedup();
    assert_eq!(born.len(), 30, "as many born as must die");
    // The 30th death: the totem, the chest at the rewards point, then the quest's end (G5).
    let rewards = [here[0], here[1], here[2] - 1.0];
    let gone = ended.iter().position(
        |event| matches!(event, WorldEvent::PropRemoved { entity, .. } if *entity == totem),
    );
    let chest = ended.iter().position(|event| {
        matches!(event, WorldEvent::PropSpawned { prop: Prop::Chest(_, KitClass::Lair), position, .. } if *position == rewards)
    });
    let end = ended.iter().position(|event| {
        matches!(event, WorldEvent::KillQuestEnded { quest, granted } if quest.quest == shown.quest && *granted == rewards)
    });
    let (Some(gone), Some(chest), Some(end)) = (gone, chest, end) else {
        panic!("{ended:?}");
    };
    assert!(gone < chest && chest < end, "the totem, the chest, the end");
    let credited = ended.iter().filter_map(|event| match event {
        WorldEvent::QuestCompleted { name, chest, .. } => Some((name.clone(), *chest)),
        _ => None,
    });
    let lair = Some(libretrv_world::dungeon_runs::ChestRole::Lair);
    assert_eq!(credited.collect::<Vec<_>>(), [(shown.name.clone(), lair)]);
    let instance = t.registry.instance(world).unwrap();
    assert!(instance.dungeon_cleared(dungeon.origin));
}

/// A Drowned World at zone level 12 of `kits` and `content`, its ground's dungeons those of the
/// hex `find` picks and its quest marker [`marker`]: the harness, Alice's session 1 joined, and
/// that hex's first dungeon.
fn drowned_large(
    kits: Kits,
    content: Arc<libretrv_world::WorldContent>,
    find: fn(&AdventureGround) -> Option<libretrv_world::zones::Hex>,
) -> (Harness, Arc<libretrv_world::dungeons::PlacedDungeon>) {
    use libretrv_world::worlds::adventure2::WorldKey;
    let level = ZoneLevel::new(12).unwrap();
    let drowned = move |world: TierWorld| {
        let world = TierWorld::adventure2(WorldKey::of("drowned").unwrap(), level, world.seed);
        let ground = AdventureGround::new(world, template()).unwrap();
        ground
            .with_dungeons(kits.clone())
            .with_quest_marker(marker())
    };
    let flat = flat_worlds(&content.blocks);
    let blocks = content.blocks.clone();
    let made = drowned.clone();
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        if spec.kind == WorldKind::Adventure
            && let Some(world) = spec.tier
        {
            let ground = made(world);
            let spawn = ground.spawn_column();
            let set =
                ColumnSet::adventure(ground, [libretrv_world::column_origin(spawn[0], spawn[1])])?;
            setup.generator = Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?);
        }
        Ok(setup)
    });
    let store = Store::open_in_memory().unwrap();
    let mut t = Harness::with_options(store, content, factory, options());
    let world = t.registry.fixed_tier_world(&mut t.store, level).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let ground = drowned(TierWorld::of_row(&row).unwrap());
    let hex = find(&ground).expect("a hex stands it");
    let dungeon = ground.dungeons_of(hex)[0].clone();
    assert_eq!(dungeon.class, KitClass::Large);
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    (t, dungeon)
}

/// The first hex of `ground`'s rings 1 to 6 that stands a dungeon.
fn first_large(ground: &AdventureGround) -> Option<libretrv_world::zones::Hex> {
    let mut hexes = (1..=6).flat_map(|ring| libretrv_world::zones::Hex::ORIGIN.ring(ring));
    hexes.find(|&hex| !ground.dungeons_of(hex).is_empty())
}

/// The frame of a Large's boss's death: its boss quest, its quest portals, its loot's count, and
/// where its quest's end and its chest stand in it.
struct DeathFrame {
    frame: Vec<WorldEvent>,
    loot: usize,
    quest: libretrv_world::kill_quests::KillQuest,
    portals: Vec<Prop>,
    done: usize,
    chest: usize,
}

/// `dungeon`'s boss, woken by session 1 beside it, felled by one hit (gems D15; OBSERVED DW c6
/// fr9713, the sea dragon's): its frame holds, in order, its kill's experience, its loot at its
/// death spot, its quest portals, its quest's end and experience, its chest and the quest's rewards
/// at the chest, then the dungeon's clear. A teleporter's trip goes after tuning.yaml's
/// `teleporter_delay`, a quest portal's after its `quest_portal_delay`.
fn felled_in_one_frame(
    t: &mut Harness,
    dungeon: &libretrv_world::dungeons::PlacedDungeon,
) -> DeathFrame {
    use libretrv_world::kill_quests::QuestRole;
    let (boss_at, _) = dungeon.boss_spot().unwrap();
    let here = stand(boss_at);
    step(t, [here[0] + 1.5, here[1], here[2]]);
    let mut now = Instant::now() + Duration::from_secs(1);
    let woke = to(&t.registry.tick(now), 1);
    let quest = woke.iter().find_map(|event| match event {
        WorldEvent::KillQuestShown(quest) if quest.role == QuestRole::Boss => Some(quest.clone()),
        _ => None,
    });
    let quest = quest.expect("its boss quest");
    let data = libretrv_world::data::Data::builtin();
    let row = libretrv_world::world_quests::WorldQuests::builtin()
        .kill_named(quest.name.as_deref().unwrap(), &[])
        .unwrap();
    let keeper = format!("npc/{}", row.boss);
    let boss = woke.iter().find_map(|event| match event {
        WorldEvent::MobSpawned(view) if data.named(&view.kind).unwrap().prefab == keeper => {
            Some(view.clone())
        }
        _ => None,
    });
    let boss = boss.expect("its boss");
    let [bx, by, bz] = boss.position;
    step(t, [bx + 1.5, by, bz]);
    // One hit takes its whole health.
    let felling = DamageInfo {
        health_share: 1.0,
        ..FELLING
    };
    let fell = |event: &WorldEvent| matches!(event, WorldEvent::MobHit { mob, died: true, .. } if *mob == boss.entity);
    let start = now;
    let frame = loop {
        now += Duration::from_millis(40);
        assert!(now < start + Duration::from_secs(5), "the boss lives");
        let struck = t
            .registry
            .strike(
                SessionId(1),
                Strike::Ability,
                Some(&felling),
                now,
                &everyone,
            )
            .unwrap();
        let struck = to(&struck.events, 1);
        if struck.iter().any(fell) {
            break struck;
        }
        t.registry.tick(now);
    };
    let place = |wanted: &dyn Fn(&WorldEvent) -> bool| {
        (frame.iter().position(wanted)).unwrap_or_else(|| panic!("{frame:#?}"))
    };
    let died = place(&fell);
    let xp = |event: &WorldEvent| matches!(event, WorldEvent::ExperienceGained { .. });
    let kill_xp = died + frame[died..].iter().position(xp).unwrap();
    let loot: Vec<usize> = (frame.iter().enumerate())
        .filter(|(_, event)| {
            matches!(
                event,
                WorldEvent::LootSpawned(_) | WorldEvent::LootCollected(_)
            )
        })
        .map(|(at, _)| at)
        .collect();
    let portals: Vec<(usize, Prop)> = (frame.iter().enumerate())
        .filter_map(|(at, event)| match event {
            WorldEvent::PropSpawned { prop, .. } if prop.is_portal() => Some((at, *prop)),
            _ => None,
        })
        .collect();
    let done = place(&|event| matches!(event, WorldEvent::QuestCompleted { .. }));
    let chest =
        place(&|event| matches!(event, WorldEvent::PropSpawned { prop, .. } if prop.is_chest()));
    let rewards = place(&|event| matches!(event, WorldEvent::KillQuestEnded { .. }));
    let cleared = place(&|event| *event == WorldEvent::DungeonsCleared);
    // Its loot, where its prefab gives some (the install's).
    let last = loot.last().copied().unwrap_or(kill_xp);
    assert!(!portals.is_empty(), "{frame:#?}");
    assert!(
        died < kill_xp && loot.first().is_none_or(|&at| kill_xp < at),
        "{frame:#?}"
    );
    assert!(last < portals[0].0, "{frame:#?}");
    assert!(portals[portals.len() - 1].0 < done, "{frame:#?}");
    assert!(xp(&frame[done + 1]) && done + 1 < chest, "{frame:#?}");
    assert!(chest < rewards && rewards < cleared, "{frame:#?}");
    for &at in &loot {
        let (WorldEvent::LootSpawned(cube) | WorldEvent::LootCollected(cube)) = &frame[at] else {
            unreachable!()
        };
        assert_eq!([cube.at.x, cube.at.z], [bx, bz], "{cube:?}");
    }
    let (WorldEvent::PropSpawned { position, .. }, WorldEvent::KillQuestEnded { granted, .. }) =
        (&frame[chest], &frame[rewards])
    else {
        unreachable!()
    };
    assert_eq!(granted, position);
    let dungeons = &tuning().dungeons;
    let spots = dungeon.spots();
    for (wanted, delay) in [
        (Spot::Teleporter, dungeons.teleporter_delay),
        (Spot::Exit, dungeons.quest_portal_delay),
    ] {
        let (_, at) = spots.iter().find(|(spot, _)| *spot == wanted).unwrap();
        let from = stand(*at);
        step(t, [from[0] + 0.5, from[1], from[2]]);
        let trip = t.registry.portal_trip(SessionId(1), None);
        assert_eq!(trip.map(|(_, after)| after), Some(delay), "{wanted:?}");
    }
    let portals = portals.into_iter().map(|(_, prop)| prop).collect();
    DeathFrame {
        loot: loot.len(),
        frame,
        quest,
        portals,
        done,
        chest,
    }
}

/// gems D15 tests 1 and 3 on a Drowned World's Large, its boss of no prefab: the boss's death
/// frame in the official order, and the portals' delays ([`felled_in_one_frame`]); gems G26: its
/// quest's end stamps the marker in that frame after its rewards, unturned on its quest box,
/// centred on the floor of the box's centre, its base at the box's top (OBSERVED DW c7).
#[test]
fn a_drowned_worlds_large_ends_in_its_bosss_death_frame_in_order() {
    let kits = kits_called("rainbowtree", KitKind::Dungeon, &[]);
    let (mut t, dungeon) = drowned_large(kits, with_red(content_with_chest()), first_large);
    let felled = felled_in_one_frame(&mut t, &dungeon);
    let rewards = (felled.frame.iter())
        .position(|event| matches!(event, WorldEvent::KillQuestEnded { .. }))
        .unwrap();
    // The frame's first change of blocks, before its traps' clear.
    let stamped = (felled.frame.iter())
        .position(|event| matches!(event, WorldEvent::BlocksChanged(_)))
        .unwrap_or_else(|| panic!("{:#?}", felled.frame));
    assert!(rewards < stamped, "{:#?}", felled.frame);
    let WorldEvent::BlocksChanged(changes) = &felled.frame[stamped] else {
        unreachable!()
    };
    let mut cells: Vec<[i32; 3]> = changes.iter().map(|c| c.pos.to_array()).collect();
    cells.sort_unstable();
    let [x, _, z] = dungeon.box_centre();
    let base = [x, dungeon.union_box().1[1], z];
    let mut wanted: Vec<[i32; 3]> = (marker().voxels.iter())
        .map(|voxel| std::array::from_fn(|axis| base[axis] + voxel.pos[axis]))
        .collect();
    wanted.sort_unstable();
    assert_eq!(cells, wanted);
    assert_eq!(felled.portals, [Prop::Completion, Prop::Outside]);
    let WorldEvent::PropSpawned { prop, .. } = &felled.frame[felled.chest] else {
        unreachable!()
    };
    assert!(matches!(prop, Prop::Chest(_, KitClass::Large)), "{prop:?}");
    assert_eq!(
        (
            tuning().dungeons.teleporter_delay,
            tuning().dungeons.quest_portal_delay
        ),
        (Duration::from_millis(118), Duration::from_millis(101))
    );
}

/// gems D15 test 1 (install and archive): the sea dragon's lair (zone 8, `_base_pinzo`), on the
/// map as a Large: its eggkeeper of its kit row falls in its death frame in order with its loot at
/// its death spot ([`felled_in_one_frame`]), leaving its blueprint's two quest-outside portals and
/// no completion portal (OBSERVED fr9713) and its own egg chest of 5 health (FACT stat 2) by its
/// boss cell, which its quest names and which pays a Large's stars. Flakbeard has no lair (the
/// owner, 2026-12-17): zone 7 stands none.
#[test]
fn the_sea_dragons_eggkeeper_falls_leaving_its_egg_chest() {
    use libretrv_world::dungeon_runs::ChestRole;
    let (Some(kits), Some(install)) = (archive_kits(), install_root()) else {
        return;
    };
    let install = libretrv_content::Install::open(install).unwrap();
    let content = Arc::new(libretrv_world::WorldContent::from_install(&install, "en").unwrap());
    let data = libretrv_world::data::Data::builtin();
    /// The first hex of the lair zones (`flood_dragonlair`) that stands a dragon lair.
    fn lair_of(ground: &AdventureGround) -> Option<libretrv_world::zones::Hex> {
        let (layout, zones) = (ground.layout(), &ground.recipe().zones);
        let mut hexes = (0..=16).flat_map(|ring| libretrv_world::zones::Hex::ORIGIN.ring(ring));
        hexes.find(|&hex| {
            let zone = layout.zone_of(hex);
            zone.is_some_and(|zone| zones[zone].biome == Biome::FloodDragonlair)
                && (ground.dungeons_of(hex).iter()).any(|d| d.kit.name.contains("dragonlair"))
        })
    }
    let (mut t, dungeon) = drowned_large(kits, content, lair_of);
    assert!(
        dungeon.kit.name.ends_with("dragonlair_sea"),
        "{}",
        dungeon.kit.name
    );
    assert_eq!(dungeon.class, KitClass::Large);
    let felled = felled_in_one_frame(&mut t, &dungeon);
    assert!(felled.loot > 0, "{:#?}", felled.frame);
    assert_eq!(
        felled.quest.name.as_deref(),
        Some("quest_kill_egg_keeper_dungeon_water")
    );
    let own = data.prop_prefab(Prop::OwnChest(Biome::Sea, KitClass::Large, 0));
    assert_eq!(own, "gameplay/chest_quest_dragonegg_water");
    assert_eq!(felled.quest.chest_prefab.as_deref(), Some(own));
    let ours = |prop: &Prop| matches!(prop, Prop::OwnChest(_, KitClass::Large, 0));
    assert!(ours(&felled.quest.chest), "{:?}", felled.quest.chest);
    assert_eq!(felled.portals, [Prop::Outside; 2]);
    let WorldEvent::QuestCompleted { chest: role, .. } = &felled.frame[felled.done] else {
        unreachable!()
    };
    assert_eq!(*role, Some(ChestRole::Large));
    let WorldEvent::PropSpawned {
        prop,
        health,
        position,
        ..
    } = &felled.frame[felled.chest]
    else {
        unreachable!()
    };
    assert!(ours(prop), "{prop:?}");
    assert_eq!(*health, 5);
    // At its boss cell + (0.5, 0, -0.5) (OBSERVED fr9713).
    let [x, y, z] = dungeon.boss_spot().unwrap().0.map(|v| v as f32);
    assert_eq!(*position, [x + 0.5, y, z - 0.5]);
}

/// The kits of `TRV_DUNGEONS` and the dungeon archive's lairs of `TRV_DUNGEON_ARCHIVE`, read from
/// their files; `None` (after a note) where either is not set.
fn archive_kits() -> Option<Kits> {
    use libretrv_content::dungeon::{KitLimits, load_archive, load_kits};
    use libretrv_world::dungeons::FilePieces;
    let (Some(dungeons), Some(archive)) = (
        std::env::var_os("TRV_DUNGEONS"),
        std::env::var_os("TRV_DUNGEON_ARCHIVE"),
    ) else {
        eprintln!("TRV_DUNGEONS or TRV_DUNGEON_ARCHIVE is not set: skipped");
        return None;
    };
    let limits = KitLimits::DEFAULT;
    let files = || Arc::new(FilePieces::new(limits));
    let (large, _) = load_kits(std::path::Path::new(&dungeons), &limits).unwrap();
    let kinds = &libretrv_world::data::KitData::builtin().kinds;
    let (lairs, _) = load_archive(std::path::Path::new(&archive), kinds, &limits).unwrap();
    Some(Kits::new(large, files(), &[]).join(Kits::archive(lairs, files(), &[])))
}

/// gems D15 test 4 (archive): Flakbeard, the open isles' mini-boss in dragon form with no lair,
/// stands in about half the Drowned Worlds (tuning.yaml's `flakbeard.world_rate`), at most once,
/// on the isles' land in a moderately open spot (every column within `open_radius` dry, bare, of
/// no dungeon and within `open_rise` of his top), `lair_gap` or more from every dungeon's record
/// near (OBSERVED c5: open so to 8 blocks, 93 from the nearest lair); no world stands a dungeon of
/// the pirate dragon lair.
#[test]
fn flakbeard_stands_in_half_the_drowned_worlds_in_the_open_isles() {
    use libretrv_world::spawner::{Ground, OpenGround, flakbeard};
    use libretrv_world::worlds::adventure2::WorldKey;
    let Some(kits) = archive_kits() else {
        return;
    };
    let data = libretrv_world::data::Data::builtin();
    let rule = &tuning().flakbeard;
    let bounds = libretrv_store::Aabb::from_corners([-8_192, 0, -8_192], [8_192, 255, 8_192]);
    let level = ZoneLevel::new(12).unwrap();
    let mut stood = 0;
    for seed in 0..16 {
        let world = TierWorld::adventure2(WorldKey::of("drowned").unwrap(), level, seed);
        let ground = AdventureGround::new(world, template()).unwrap();
        let ground = ground.with_dungeons(kits.clone());
        let open = OpenGround {
            ground: &ground,
            bounds: &bounds,
        };
        let Some(resident) = flakbeard(&ground, &open, data) else {
            continue;
        };
        stood += 1;
        let prefab = &data.mob(resident.kind).prefab;
        assert_eq!(prefab, "npc/dragonboss_eggkeeper_pirate_world");
        let [x, y, z] = resident.home;
        let zone = ground.zone_at(x, z).unwrap();
        assert_eq!(ground.recipe().zones[zone].biome, Biome::FloodIsles);
        let r = rule.open_radius;
        for (dx, dz) in (-r..=r).flat_map(|dx| (-r..=r).map(move |dz| (dx, dz))) {
            if dx * dx + dz * dz <= r * r {
                let top = open.top(x + dx, z + dz, 0).expect("bare ground");
                assert!(!top.wet && !top.deco, "{seed}: {dx},{dz} {top:?}");
                assert!((top.y - y).abs() <= rule.open_rise, "{seed}: {dx},{dz}");
            }
        }
        let hex = ground.layout().cell_at(x as f32, z as f32);
        for near in (0..=2).flat_map(|ring| hex.ring(ring)) {
            let dungeons = ground.dungeons_of(near);
            assert!(
                dungeons
                    .iter()
                    .all(|d| !d.kit.name.contains("dragonlair_pirate"))
            );
            for dungeon in dungeons.iter().filter(|d| d.class != KitClass::Ship) {
                let [rx, _, rz] = dungeon.record_spot();
                let away = ((rx - x) as f32).hypot((rz - z) as f32);
                assert!(away >= rule.lair_gap, "{seed}: {} {away}", dungeon.kit.name);
            }
        }
    }
    assert!((4..=12).contains(&stood), "{stood} of 16");
}
