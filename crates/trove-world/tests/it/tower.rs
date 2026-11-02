//! The Shadow Tower's data on the user's install and, when `TROVEPS_DUNGEONS` names the owner's
//! kits, floors planned from them and where their rooms start; a run's rooms, made up. Names and
//! counts only: nothing of the kits is printed or kept.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use trove_content::dungeon::{KitLimits, load_kits, load_rooted};
use trove_content::tables::FloorSets;
use trove_world::dungeons::{FilePieces, Kits, Spot};
use trove_world::pads::Pads;
use trove_world::tower::{Difficulty, Room, Tower, TowerData, TowerPlan};

/// How many of the room's spots are `spot`.
fn count(room: &Room, spot: Spot) -> usize {
    let tags = room.layout.tags(&room.kit);
    tags.iter()
        .filter(|(tag, _)| Spot::of(*tag) == Some(spot))
        .count()
}

#[test]
fn a_hard_hydrakken_floor_takes_the_files_flux_and_plans_three_dungeons_then_its_pinnacle() {
    let Some(root) = crate::common::install_root() else {
        return;
    };
    let install = trove_content::Install::open(&root).unwrap();
    let data = TowerData::builtin();
    for prefab in data.prefabs() {
        let path = format!("prefabs/{prefab}.binfab");
        assert!(install.entry(&path).is_some(), "{prefab}");
    }
    let sets = FloorSets::load(&install).unwrap();
    let hydrakken = &data.floors[3];
    let hard = &sets.set(&hydrakken.set).unwrap().levels[Difficulty::Hard as usize];
    assert_eq!((hard.flux, hard.levels), (2_500, [10, 10]));
    assert_eq!(hard.world_tags, ["shadowTower10"]);
    let Ok(dir) = std::env::var("TROVEPS_DUNGEONS") else {
        return;
    };
    let dir = Path::new(&dir);
    let (kits, _) = load_kits(dir, &KitLimits::DEFAULT).unwrap();
    let kits = Kits::new(kits, Arc::new(FilePieces::new(KitLimits::DEFAULT)));
    let read = |rooted: &trove_world::tower::Rooted| {
        let folder = dir.join(&rooted.kit);
        load_rooted(&folder, &rooted.root, &KitLimits::DEFAULT).map_err(|error| error.to_string())
    };
    let tower = Tower::new(data.clone(), &sets, &kits, read).unwrap();
    assert_eq!(tower.pool().len(), data.kits.len());
    // The lobby assembles and places its floor portals, 5 of each difficulty.
    for difficulty in [Difficulty::Normal, Difficulty::Hard, Difficulty::Ultra] {
        let objects = tower.lobby_objects().iter();
        let portals = objects.filter(|object| tower.portal(&object.path) == Some(difficulty));
        assert_eq!(portals.count(), 5, "{difficulty:?}");
    }
    for seed in 0..8 {
        let plan = TowerPlan::of(&tower, 4, Difficulty::Hard, seed).unwrap();
        assert_eq!(plan.level, *hard);
        let [dungeons @ .., pinnacle] = plan.rooms.as_slice() else {
            panic!("no room");
        };
        let kits: BTreeSet<&str> = dungeons.iter().map(|room| room.kit.name.as_str()).collect();
        assert_eq!((dungeons.len(), kits.len()), (3, 3), "{kits:?}");
        for room in dungeons {
            assert!(count(room, Spot::Quest) >= 1, "{}", room.kit.name);
            assert_eq!(count(room, Spot::Boss), 1, "{}", room.kit.name);
            assert!(room.floor_type.is_some());
        }
        assert_eq!(pinnacle.kit.name, "shadowtower_drownedchamber");
        let root = pinnacle.layout.placed[0].piece;
        assert_eq!(pinnacle.kit.pieces[root].shape.name, "boss_01");
        assert_eq!(count(pinnacle, Spot::Boss), 1);
    }
    // A run's dungeons take their floor types' mobs, each as many times as its count, and its
    // Pinnacle none (step T4).
    let plan = TowerPlan::of(&tower, 4, Difficulty::Hard, 0).unwrap();
    let run = tower.run(4, Difficulty::Hard, 0).unwrap();
    for (room, run) in plan.rooms.iter().zip(run.runs()) {
        let mut mobs = BTreeMap::new();
        for mob in &run.mobs {
            *mobs.entry(mob.clone()).or_insert(0) += 1;
        }
        let kind = room.floor_type.map(|kind| &data.floor_types[kind]);
        let kind = kind.map(|kind| kind.mobs.clone());
        assert_eq!(mobs, kind.unwrap_or_default(), "{}", room.kit.name);
    }
    // Every kit's room starts at its exit spot (tag 11), else in the part named here (OBSERVED),
    // with air at its feet and head, a floor at most a block under them and
    // no object there (step T4).
    let parts = BTreeMap::from([
        ("shadowdungeon_caveruins", "minedungeon_entrance"),
        ("shadowdungeon_lightdarkness", "sa_spawn"),
        ("shadowdungeon_neonprison", "lostprison_basepiece_01"),
        ("shadowdungeon_titan", "sa_spawn"),
        ("shadowdungeon_underthesea", "underwaterdungeon"),
    ]);
    for kit in tower.pool() {
        let layout = trove_world::dungeons::assemble(kit, 0).unwrap();
        let pads = Pads::new([(Arc::clone(kit), layout)], kits.source().as_ref());
        let pads = pads.unwrap().with_runs(0, vec![Vec::new()], data);
        let start = pads.runs()[0].start.map(|at| at.floor() as i32);
        let room = &pads.rooms()[0];
        let shapes = room.layout.placed.iter();
        let shapes = shapes.map(|placed| (placed, &kit.pieces[placed.piece].shape));
        let shapes: Vec<_> = shapes.collect();
        let exit = shapes
            .iter()
            .find(|(_, shape)| shape.tags.iter().any(|tag| tag.number == 11));
        let part = parts.get(kit.name.as_str()).copied();
        let part = part.or(exit.map(|(_, shape)| shape.name.as_str())).unwrap();
        let holding = shapes.iter().filter(|(placed, shape)| {
            let (low, high) = placed.bounds(shape);
            (0..3).all(|i| (low[i]..=high[i]).contains(&(start[i] - room.origin[i])))
        });
        let holding: Vec<&str> = holding.map(|(_, shape)| shape.name.as_str()).collect();
        assert!(holding.contains(&part), "{}: {holding:?}", kit.name);
        if !parts.contains_key(kit.name.as_str()) {
            let exit = trove_world::dungeon_runs::start_of(room);
            assert_eq!(pads.runs()[0].start, exit, "{}: its exit spot", kit.name);
        }
        let [x, y, z] = start;
        let cells = pads.cells(0).unwrap();
        let solid = |y| matches!(cells.at(x, y, z), Some(Some(cell)) if cell.is_solid());
        let floor = solid(y - 1) || solid(y - 2);
        assert!(!solid(y) && !solid(y + 1) && floor, "{}", kit.name);
        let objects = pads.objects();
        let taken = objects.iter().any(|object| object.cell.to_array() == start);
        assert!(!taken, "{}", kit.name);
    }
    // Every floor's Pinnacle assembles.
    for floor in 1..=data.floors.len() {
        let plan = TowerPlan::of(&tower, floor, Difficulty::Normal, 1).unwrap();
        let pinnacle = plan.rooms.last().unwrap();
        assert_eq!(pinnacle.kit.name, data.floors[floor - 1].pinnacle.kit);
    }
}

/// Where a made-up room places its next portal, on its floor.
const PORTAL: [i32; 3] = [6, 1, 6];
/// Where its players start: beside the portal along the world's x, the room's z once turned.
const START: [i32; 3] = [6, 1, 7];
/// The made-up rooms' quarter turns.
const TURNS: u8 = 1;
/// A station the made-up rooms place.
const STATION: &str = "placeable/crafting/deconstructor_interactive";

/// A run's two rooms on their pads at the made-up level 7, each one 9 × 9 floor with two enemy
/// spots, a mini boss's and a boss's, and on its floor the data's next portal at [`PORTAL`], a
/// [`STATION`] and the Dungeon Reset Switch, its plug at a corner, turned [`TURNS`] times; a
/// Shadow Drone and a Shadow Spider take the enemy spots.
fn pads() -> Pads {
    use std::path::PathBuf;
    use trove_content::blueprint::BoundingBox;
    use trove_content::dungeon::{Joint, Kit, KitKind, KitPiece, PieceCell, PieceObject};
    use trove_content::dungeon::{PieceCells, PieceShape};

    let data = TowerData::builtin();
    let objects = [
        (data.next.open.as_str(), PORTAL),
        (&data.left_out[0], [1, 1, 1]),
        (STATION, [1, 1, 7]),
    ];
    let objects = objects.map(|(prefab, pos)| PieceObject {
        pos,
        prefab: prefab.to_owned(),
        turns: 0,
    });
    let path = PathBuf::from("room.blueprint");
    let floor = (0..9).flat_map(|x| (0..9).map(move |z| [x, 0, z]));
    let floor = floor.map(|pos| PieceCell {
        pos,
        kind: 21,
        data: 0,
    });
    let mut pieces = trove_world::dungeons::MemoryPieces::new();
    let cells = PieceCells {
        cells: floor.collect(),
        objects: objects.to_vec(),
        ..PieceCells::default()
    };
    pieces.insert(path.clone(), cells);
    let joint = |number, pos| Joint {
        number,
        turns: 0,
        pos,
    };
    let tags = [
        (1, [2, 1, 2]),
        (1, [6, 1, 2]),
        (3, [2, 1, 6]),
        (4, [4, 1, 2]),
    ];
    let shape = PieceShape {
        name: "room".into(),
        path,
        plug: joint(0, [0, 0, 0]),
        sockets: Vec::new(),
        tags: tags.map(|(number, pos)| joint(number, pos)).to_vec(),
        bounds: BoundingBox {
            min: [0, 0, 0],
            max: [8, 1, 8],
        },
        collisions: Vec::new(),
        cells: 81,
    };
    let kit = Arc::new(Kit {
        name: "room".into(),
        kind: KitKind::Dungeon,
        pieces: vec![KitPiece {
            shape: Arc::new(shape),
            quantity: 1,
            weight: 1.0,
        }],
        bounds: None,
        skipped: Vec::new(),
    });
    let layouts = (0..).filter_map(|seed| trove_world::dungeons::assemble(&kit, seed));
    let layout = layouts
        .into_iter()
        .find(|layout| layout.placed[0].turns == TURNS);
    let layout = layout.unwrap();
    let rooms = vec![(kit, layout); 2];
    let mobs = vec![
        "npc/biped_shadow".to_owned(),
        "npc/spider_shadow".to_owned(),
    ];
    let pads = Pads::new(rooms, &pieces).unwrap();
    pads.with_runs(7, vec![mobs; 2], data)
}

/// A run's two rooms (Shadow Tower step T4), made up ([`pads`]). The player arrives at room 1's
/// start, beside its next portal, which wakes its two mobs, of their kinds and the floor's level,
/// and no boss or elite; each room's next portal stands closed and leads nowhere, its station
/// stands, both turned with the room, and its Dungeon Reset Switch is left out. Once room 1's mobs
/// are gone it leaves, once, a shadow chest at its boss spot and a completion portal to its start,
/// and its next portal opens, turned as the closed one, to room 2's start, where a death
/// elsewhere in room 2 respawns the player.
#[test]
fn a_cleared_tower_room_opens_its_next_portal_to_the_next_rooms_start() {
    use std::time::{Duration, Instant};
    use trove_store::Store;
    use trove_world::dungeon_runs::{Prop, stand};
    use trove_world::dungeons::{inverse, turn};
    use trove_world::mobs::{MobRank, TierStats};
    use trove_world::{
        ColumnSet, ColumnTerrain, InstanceConfig, InstanceSetup, Outgoing, PlayerSeed, Position,
        Rotation, SessionId, Strike, WorldEvent, WorldFactory, WorldSpec,
    };

    use crate::common::*;

    let content = content();
    let (blocks, flat) = (content.blocks.clone(), flat_worlds(&content.blocks));
    // troved's run world: its rooms' columns.
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let Some(pads) = spec.pads else {
            return flat.setup(spec);
        };
        let set = ColumnSet::pads(Arc::clone(pads), [], crate::worlds::template())?;
        let config = InstanceConfig {
            bounds: pads.bounds(),
            ..InstanceConfig::adventure()
        };
        let generator = ColumnTerrain::from_set(set, &blocks, pads.spawn_column())?;
        Ok(InstanceSetup {
            config,
            generator: Box::new(generator),
            initial_protection: Vec::new(),
            initial_objects: Vec::new(),
        })
    });
    let mut t = Harness::with_factory(Store::open_in_memory().unwrap(), content, factory);
    let world = t.registry.open_run(&mut t.store, pads(), "run").unwrap();
    let rooms = t.instance(world).pads().unwrap().rooms().to_vec();
    let at = |room: usize, cell: [i32; 3]| {
        let cell = turn(cell, TURNS);
        stand(std::array::from_fn(|i| rooms[room].origin[i] + cell[i]))
    };
    // The objects placed, each with its turn, and the props spawned, as session 1 is told.
    let placed = |events: &[Outgoing]| {
        let placed = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::ObjectPlaced(object) => Some((object.path, object.rotation)),
            _ => None,
        });
        placed.collect::<Vec<_>>()
    };
    let props = |events: &[Outgoing]| {
        let props = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::PropSpawned {
                entity,
                prop,
                position,
                ..
            } => Some((entity, prop, position)),
            _ => None,
        });
        props.collect::<Vec<_>>()
    };
    // An object turns the other way to its room (trove_world::dungeons::PlacedDungeon::objects).
    let turned = |path: &str| (path.to_owned(), inverse(TURNS));
    for (session, name) in [(1, "Alice"), (2, "Bob")] {
        let seed = PlayerSeed::new(t.account(name));
        let id = SessionId(session);
        t.registry.join(&mut t.store, world, id, seed).unwrap();
    }
    let Harness {
        store, registry, ..
    } = &mut t;
    let start = Instant::now();
    let woke = to(&registry.tick(start), 1);
    let born = woke.iter().filter_map(|event| match event {
        WorldEvent::MobSpawned(mob) => Some((mob.kind.as_str(), mob.position, mob.max_health)),
        _ => None,
    });
    let health = TierStats::of(trove_world::data::Data::builtin(), 7, MobRank::Normal).max_health;
    let drone = ("shadow_drone", at(0, [2, 1, 2]), health);
    let spider = ("shadow_spider", at(0, [6, 1, 2]), health);
    assert_eq!(born.collect::<Vec<_>>(), [drone, spider]);
    let next = &TowerData::builtin().next;
    let shown = placed(&registry.show_objects(SessionId(1)).unwrap());
    let room = [turned(&next.closed), turned(STATION)];
    assert_eq!(shown, [room.clone(), room].concat());
    assert_eq!(registry.portal_use(SessionId(1), None), None, "closed");
    assert_eq!(
        placed(&registry.open_next_portals(store)),
        [],
        "opens at the clear"
    );

    registry.despawn_mobs(SessionId(1), start).unwrap();
    let cleared = props(&registry.tick(start + Duration::from_secs(1)));
    let spawned = cleared.iter().map(|&(_, prop, position)| (prop, position));
    // No completion spot: its completion portal comes beside the chest (trove_world::dungeon_runs).
    let [x, y, z] = at(0, [4, 1, 2]);
    let chest = (Prop::ShadowChest, [x, y, z]);
    let portal = (Prop::Completion, [x + 3.0, y, z]);
    assert_eq!(spawned.collect::<Vec<_>>(), [chest, portal]);
    let later = props(&registry.tick(start + Duration::from_secs(2)));
    assert_eq!(later, [], "cleared once");
    let completion = Some(cleared[1].0);
    let back = registry.portal_use(SessionId(1), completion);
    assert_eq!(back, Some(at(0, START)), "the completion portal");
    let opened = placed(&registry.open_next_portals(store));
    assert_eq!(opened, [turned(&next.open)]);
    let next = registry.portal_use(SessionId(1), None);
    assert_eq!(next, Some(at(1, START)));

    // Away from room 2's start, Bob's hits in a PvP world kill Alice.
    let [x, y, z] = at(1, [2, 1, 4]);
    for (session, x) in [(1, x), (2, x + 1.5)] {
        let position = Position::new(x, y, z);
        let id = SessionId(session);
        registry
            .move_player(id, position, Rotation::default(), [0.0; 3])
            .unwrap();
    }
    let pvp = registry.set_pvp(store, server(), world, true, None);
    assert_eq!(pvp.ok(), Some(true));
    for _ in 0..20 {
        let hits = registry.strike(SessionId(2), Strike::Ability, None, start, &|_| true);
        assert!(hits.is_ok());
    }
    let back = start + tuning().combat.respawn_delay + Duration::from_secs(1);
    registry.tick(back);
    let respawned = to(&registry.respawn(SessionId(1), back).unwrap(), 1);
    let WorldEvent::PlayerRespawned { spawn, .. } = respawned[0] else {
        panic!("{respawned:?}");
    };
    let [x, y, z] = at(1, START);
    assert_eq!(spawn, Position::new(x, y, z));
}
