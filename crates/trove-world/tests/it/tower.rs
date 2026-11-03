//! The Shadow Tower's data on the user's install and, when `TROVEPS_DUNGEONS` names the owner's
//! kits, floors planned from them and where their rooms start; a run's rooms, made up. Names and
//! counts only: nothing of the kits is printed or kept.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use trove_content::dungeon::{KitLimits, load_kits, load_rooted};
use trove_content::tables::{DamageInfo, FloorSets};
use trove_store::WorldId;
use trove_world::dungeon_runs::Prop;
use trove_world::dungeons::{FilePieces, Kits, Spot};
use trove_world::mobs::{MobRank, TierStats};
use trove_world::pads::Pads;
use trove_world::tower::{Difficulty, Room, Tower, TowerData, TowerPlan};
use trove_world::{
    BlockPos, Outgoing, Position, Registry, Rotation, SessionId, Strike, WorldEvent,
};

use crate::common::{Harness, server, to, tuning};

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
        let pads = pads.unwrap().with_runs(0, vec![None], data);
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

/// Where a made-up room's mini boss's spot (tag 3) and boss spot (tag 4) lie.
const QUEST: [i32; 3] = [2, 1, 6];
const BOSS: [i32; 3] = [4, 1, 2];

/// Where a gated room's wing lies ([`pads`]): its plug, on the room piece's socket, as a cell of
/// the room; a cell of the wing plus this is the room's.
const WING: [i32; 3] = [9, 0, 0];
/// Where a gated room's barricades stand: in its room piece, then in its wing, each as a cell of
/// its piece.
const GATES: [[[i32; 3]; 2]; 2] = [[[8, 1, 3], [8, 1, 4]], [[2, 1, 0], [2, 1, 1]]];
/// Where the wing's mini boss's spot lies, as a cell of its own.
const WING_QUEST: [i32; 3] = [1, 1, 1];
/// Where a gated room's annex lies, its plug on the room piece's other socket, as a cell of the
/// room, and its barricade, as a cell of its own.
const ANNEX: [i32; 3] = [0, 0, 9];
const ANNEX_GATE: [i32; 3] = [1, 1, 1];

/// A run's two rooms on their pads at the made-up level 7, each one 9 × 9 floor with two enemy
/// spots, a mini boss's at [`QUEST`] and a boss's at [`BOSS`], and on its floor the data's next
/// portal at [`PORTAL`], a [`STATION`] and the Dungeon Reset Switch, its plug at a corner, turned
/// [`TURNS`] times; both of the data's first floor type. When `gated`, a 3 × 3 wing with its own
/// mini boss's spot at [`WING_QUEST`] lies at [`WING`] and a 3 × 3 annex with none at [`ANNEX`];
/// the room piece and the wing hold their [`GATES`], the annex its [`ANNEX_GATE`].
fn pads(gated: bool) -> Pads {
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
    let mut pieces = trove_world::dungeons::MemoryPieces::new();
    let joint = |number, pos| Joint {
        number,
        turns: 0,
        pos,
    };
    // A piece `side` blocks square on its floor, its plug numbered `plug` at its corner, and its
    // gates.
    let mut piece = |name: &str, side, plug, gates: &[[i32; 3]], objects, tags: &[(u8, _)]| {
        let path = PathBuf::from(format!("{name}.blueprint"));
        let floor = (0..side).flat_map(|x| (0..side).map(move |z| ([x, 0, z], 21)));
        let cells = floor.chain(gates.iter().map(|&pos| (pos, 157)));
        let cells = cells.map(|(pos, kind)| PieceCell { pos, kind, data: 0 });
        let cells: Vec<_> = cells.collect();
        let tags = tags.iter().map(|&(number, pos)| joint(number, pos));
        let shape = PieceShape {
            name: name.into(),
            path: path.clone(),
            plug: joint(plug, [0, 0, 0]),
            sockets: Vec::new(),
            tags: tags.collect(),
            bounds: BoundingBox {
                min: [0, 0, 0],
                max: [side - 1, 1, side - 1],
            },
            collisions: Vec::new(),
            cells: cells.len(),
        };
        let cells = PieceCells {
            cells,
            objects,
            ..PieceCells::default()
        };
        pieces.insert(path, cells);
        shape
    };
    let tags = [(1, [2, 1, 2]), (1, [6, 1, 2]), (3, QUEST), (4, BOSS)];
    let gates = if gated { &GATES[0][..] } else { &[] };
    let mut room = piece("room", 9, 0, gates, objects.to_vec(), &tags);
    let wing = gated.then(|| piece("wing", 3, 1, &GATES[1], Vec::new(), &[(3, WING_QUEST)]));
    let annex = gated.then(|| piece("annex", 3, 2, &[ANNEX_GATE], Vec::new(), &[]));
    if gated {
        room.sockets.extend([joint(1, WING), joint(2, ANNEX)]);
    }
    let shapes = std::iter::once(room).chain(wing).chain(annex);
    let kit_pieces = shapes.map(|shape| KitPiece {
        shape: Arc::new(shape),
        quantity: 1,
        weight: 1.0,
    });
    let kit = Arc::new(Kit {
        name: "room".into(),
        kind: KitKind::Dungeon,
        pieces: kit_pieces.collect(),
        bounds: None,
        skipped: Vec::new(),
    });
    let layouts = (0..).filter_map(|seed| trove_world::dungeons::assemble(&kit, seed));
    let layout = layouts
        .into_iter()
        .find(|layout| layout.placed[0].turns == TURNS);
    let layout = layout.unwrap();
    let rooms = vec![(kit, layout); 2];
    let pads = Pads::new(rooms, &pieces).unwrap();
    pads.with_runs(7, vec![Some(0); 2], data)
}

/// A harness with a run world of `pads` ([`pads`]) as troved makes it, its rooms' columns, which
/// Alice (session 1) and Bob (session 2) joined at its start.
fn run(pads: Pads) -> (Harness, WorldId) {
    use trove_store::Store;
    use trove_world::{
        ColumnSet, ColumnTerrain, InstanceConfig, InstanceSetup, PlayerSeed, WorldFactory,
        WorldSpec,
    };

    let content = crate::common::content();
    let flat = crate::common::flat_worlds(&content.blocks);
    let blocks = content.blocks.clone();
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
    let world = t.registry.open_run(&mut t.store, pads, "run").unwrap();
    for (session, name) in [(1, "Alice"), (2, "Bob")] {
        let seed = PlayerSeed::new(t.account(name));
        let id = SessionId(session);
        t.registry.join(&mut t.store, world, id, seed).unwrap();
    }
    (t, world)
}

/// Where the cell `cell` of room `room` of `world`'s run lies, the room turned.
fn block(t: &Harness, world: WorldId, room: usize, cell: [i32; 3]) -> BlockPos {
    let rooms = t.instance(world).pads().unwrap().rooms();
    let [x, y, z] = trove_world::dungeons::turn(cell, TURNS);
    let [ox, oy, oz] = rooms[room].origin;
    BlockPos::new(ox + x, oy + y, oz + z)
}

/// Where the cell `cell` of room `room` of `world`'s run lies, the room turned, on its floor.
fn at(t: &Harness, world: WorldId, room: usize, cell: [i32; 3]) -> Position {
    let [x, y, z] = trove_world::dungeon_runs::stand(block(t, world, room, cell).to_array());
    Position::new(x, y, z)
}

/// The player of `session` stands at `at`.
fn stand_at(registry: &mut Registry, session: u64, at: Position) {
    let id = SessionId(session);
    let moved = registry.move_player(id, at, Rotation::default(), [0.0; 3]);
    moved.unwrap();
}

/// Bob's 20 strikes at `now` in a PvP world: what session 1 is told.
fn bob_strikes(registry: &mut Registry, now: Instant) -> Vec<WorldEvent> {
    let strikes =
        (0..20).map(|_| registry.strike(SessionId(2), Strike::Ability, None, now, &|_| true));
    let strikes: Vec<_> = strikes.map(|hits| hits.unwrap().events).collect();
    to(&strikes.concat(), 1)
}

/// The mobs born that `events` tell session 1 of: their kinds and most health.
fn born(events: &[Outgoing]) -> Vec<(String, f64)> {
    let born = to(events, 1).into_iter().filter_map(|event| match event {
        WorldEvent::MobSpawned(mob) => Some((mob.kind, mob.max_health)),
        _ => None,
    });
    born.collect()
}

/// The props spawned that `events` tell session 1 of, and where.
fn props(events: &[Outgoing]) -> Vec<(trove_world::EntityId, Prop, [f32; 3])> {
    let props = to(events, 1).into_iter().filter_map(|event| match event {
        WorldEvent::PropSpawned {
            entity,
            prop,
            position,
            ..
        } => Some((entity, prop, position)),
        _ => None,
    });
    props.collect()
}

/// Session 1's room's Cursed Skulls run from `now` (step T5): the nearest that may start, until
/// none does, each wave taken away by an admin and the next looked at a second later; the events
/// of the tick that ended the last, and its time.
fn run_skulls(registry: &mut Registry, mut now: Instant) -> (Vec<Outgoing>, Instant) {
    let mut last = Vec::new();
    while registry.use_skulls(SessionId(1), None, now).is_some() {
        loop {
            registry.despawn_mobs(SessionId(1), now).unwrap();
            now += Duration::from_secs(1);
            last = registry.tick(now);
            if born(&last).is_empty() {
                break;
            }
        }
    }
    (last, now)
}

/// A run's two rooms (Shadow Tower step T4), made up ([`pads`]). The player arrives at room 1's
/// start, beside its next portal, which wakes its two mobs, of their kind and the floor's level,
/// and no boss or elite; each room's next portal stands closed and leads nowhere, its station
/// stands, both turned with the room, and its Dungeon Reset Switch is left out. Once room 1's
/// Cursed Skulls are done it leaves, once, a shadow chest at its boss spot and a completion portal
/// to its start, and its next portal opens, turned as the closed one, to room 2's start, where a
/// knockout elsewhere in room 2 sends the player, and a death respawns it.
#[test]
fn a_cleared_tower_room_opens_its_next_portal_to_the_next_rooms_start() {
    use trove_world::dungeons::inverse;

    let (mut t, world) = run(pads(false));
    let (alice_at, room_start) = (at(&t, world, 1, [2, 1, 4]), at(&t, world, 1, START));
    let at = |room, cell| at(&t, world, room, cell).to_array();
    let (start0, start1) = (at(0, START), at(1, START));
    let (drone_at, other_at, boss_at) = (at(0, [2, 1, 2]), at(0, [6, 1, 2]), at(0, BOSS));
    // The objects placed, each with its turn, as session 1 is told.
    let placed = |events: &[Outgoing]| {
        let placed = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::ObjectPlaced(object) => Some((object.path, object.rotation)),
            _ => None,
        });
        placed.collect::<Vec<_>>()
    };
    // An object turns the other way to its room (trove_world::dungeons::PlacedDungeon::objects).
    let turned = |path: &str| (path.to_owned(), inverse(TURNS));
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
    // The floor type's first mob at both (shadow_tower.yaml: 4 Shadow Drones, then 2 Spiders).
    let drone = ("shadow_drone", drone_at, health);
    let other = ("shadow_drone", other_at, health);
    assert_eq!(born.collect::<Vec<_>>(), [drone, other]);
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

    let (cleared, now) = run_skulls(registry, start);
    let cleared = props(&cleared);
    let spawned = cleared.iter().map(|&(_, prop, position)| (prop, position));
    // No completion spot: its completion portal comes beside the chest (trove_world::dungeon_runs).
    let [x, y, z] = boss_at;
    let chest = (Prop::ShadowChest, [x, y, z]);
    let portal = (Prop::Completion, [x + 3.0, y, z]);
    assert_eq!(spawned.collect::<Vec<_>>(), [chest, portal]);
    let later = props(&registry.tick(now + Duration::from_secs(1)));
    assert_eq!(later, [], "cleared once");
    let completion = Some(cleared[1].0);
    let back = registry.portal_use(SessionId(1), completion);
    assert_eq!(back, Some(start0), "the completion portal");
    let opened = placed(&registry.open_next_portals(store));
    assert_eq!(opened, [turned(&next.open)]);
    let next = registry.portal_use(SessionId(1), None);
    assert_eq!(next, Some(start1));

    // Away from room 2's start, Bob's hits in a PvP world knock Alice out to that start with
    // deaths off (step T5), and kill her with them on.
    stand_at(registry, 1, alice_at);
    stand_at(
        registry,
        2,
        Position::new(alice_at.x + 1.5, alice_at.y, alice_at.z),
    );
    let pvp = registry.set_pvp(store, server(), world, true, None);
    assert_eq!(pvp.ok(), Some(true));
    for deaths in [false, true] {
        registry.set_player_death(deaths);
        let knockout = bob_strikes(registry, now)
            .into_iter()
            .find_map(|event| match event {
                WorldEvent::Knockout { spawn, .. } => Some(spawn),
                _ => None,
            });
        assert_eq!(knockout, (!deaths).then_some(room_start), "deaths {deaths}");
    }
    let back = now + tuning().combat.respawn_delay + Duration::from_secs(1);
    registry.tick(back);
    let respawned = to(&registry.respawn(SessionId(1), back).unwrap(), 1);
    let WorldEvent::PlayerRespawned { spawn, .. } = respawned[0] else {
        panic!("{respawned:?}");
    };
    assert_eq!(spawn, room_start);
}

/// A made-up room's Cursed Skulls (Shadow Tower step T5, [`pads`]). Room 1 wakes with a totem at
/// its mini boss's spot and one at its boss spot, which waits for the first's quest. The Loot key
/// at the first brings the floor type's six mobs at the floor's level, and once they are all gone,
/// not when one is, its two mini bosses. Alice, killed while they stand, may not respawn; once Bob too has left the
/// room, that is a wipe: the mini bosses go, and she may, at the room's start. A strike at the
/// totem starts it again from its first wave; once she has killed its mini bosses it goes. Then the
/// second totem brings the Dream Monster, whose end takes it away and leaves the shadow chest. Each
/// totem names its quest, shown with the first and once that ends with the second, changed at each
/// wave's start, a wipe and its end, and gone with its totem; Carol, who comes during the first
/// wave, is shown both links, the first's quest and its wave.
#[test]
fn a_rooms_cursed_skulls_bring_their_waves_and_a_wipe_arms_them_again() {
    use trove_world::skulls::Stage;
    use trove_world::{PlayerSeed, RespawnRefusal};

    let (mut t, world) = run(pads(false));
    let (quest_at, boss_at) = (at(&t, world, 0, QUEST), at(&t, world, 0, BOSS));
    let (corner, start0) = (at(&t, world, 0, [8, 1, 0]), at(&t, world, 0, START));
    let elsewhere = at(&t, world, 1, START);
    let cells = [QUEST, BOSS].map(|cell| block(&t, world, 0, cell).to_array());
    let carol = PlayerSeed::new(t.account("Carol"));
    let Harness {
        store, registry, ..
    } = &mut t;
    let tier = |rank| TierStats::of(trove_world::data::Data::builtin(), 7, rank).max_health;
    let mobs = |kind: &str, rank, count| vec![(kind.to_owned(), tier(rank)); count];
    let wave = [
        mobs("shadow_drone", MobRank::Normal, 4),
        mobs("shadow_spider", MobRank::Normal, 2),
    ]
    .concat();
    let told = |events: &[Outgoing], what: fn(&WorldEvent) -> bool| {
        to(events, 1).iter().filter(|event| what(event)).count()
    };
    // The totems' links that `events` tell `session` of.
    let links = |events: &[Outgoing], session| {
        let links = to(events, session).into_iter();
        let links = links.filter_map(|event| match event {
            WorldEvent::PropSpawned { quest, .. } => quest,
            _ => None,
        });
        links.collect::<Vec<_>>()
    };
    let change = |quest, totem, stage| WorldEvent::QuestChanged {
        quest,
        totem,
        stage,
    };
    let start = Instant::now();
    let woke = registry.tick(start);
    let [first_quest, last_quest] = links(&woke, 1)[..] else {
        panic!("two links");
    };
    // What `events` tell `session` of room 1's quests.
    let quests = |events: &[Outgoing], session| {
        let quests = to(events, session).into_iter().filter(|event| match event {
            WorldEvent::QuestShown { quest, .. } | WorldEvent::QuestChanged { quest, .. } => {
                [first_quest, last_quest].contains(quest)
            }
            _ => false,
        });
        quests.collect::<Vec<_>>()
    };
    let data = TowerData::builtin();
    let shown = |quest, at, waves| WorldEvent::QuestShown { quest, at, waves };
    let quest_waves = data.floor_types[0].waves().to_vec();
    let first_shown = shown(first_quest, cells[0], quest_waves);
    assert_eq!(quests(&woke, 1), std::slice::from_ref(&first_shown));
    let woke = props(&woke);
    let own = |quest| woke.iter().all(|&(entity, ..)| entity != quest);
    assert!(own(first_quest) && own(last_quest), "quests of their own");
    let skulls = woke.iter().filter(|(_, prop, _)| *prop == Prop::Skulls);
    let skulls: Vec<_> = skulls.map(|&(entity, _, at)| (entity, at)).collect();
    let (quest, boss) = (skulls[0].0, skulls[1].0);
    let spots = [quest_at, boss_at].map(Position::to_array);
    assert_eq!([skulls[0].1, skulls[1].1], spots);
    let waits = registry.use_skulls(SessionId(1), Some(boss), start);
    assert_eq!(waits, None, "the boss spot's waits");

    let first = registry.use_skulls(SessionId(1), Some(quest), start);
    let first = first.unwrap();
    assert_eq!(born(&first), wave);
    let running = change(first_quest, quest, Stage::Wave(0));
    assert_eq!(quests(&first, 1), std::slice::from_ref(&running));
    registry.join(store, world, SessionId(3), carol).unwrap();
    let carols = registry.show_mobs(SessionId(3), start).unwrap();
    assert_eq!(links(&carols, 3), [first_quest, last_quest]);
    assert_eq!(quests(&carols, 3), [first_shown, running]);
    registry.leave(store, SessionId(3)).unwrap();
    // A shot straight up from where one of them stands meets it alone: with it dead, the next look
    // brings no mini boss while the other five stand.
    let one = to(&first, 1).into_iter().find_map(|event| match event {
        WorldEvent::MobSpawned(mob) => Some(mob.position),
        _ => None,
    });
    let [x, y, z] = one.unwrap();
    stand_at(registry, 1, Position::new(x, y, z));
    let blow = DamageInfo {
        flat: 100_000_000,
        ..DamageInfo::DEFAULT
    };
    let shot = Strike::Shot {
        origin: [x, y, z],
        direction: [0.0, 1.0, 0.0],
    };
    let struck = registry.strike(SessionId(1), shot, Some(&blow), start, &|_| true);
    assert_eq!(struck.unwrap().hits, 1);
    let mut now = start + tuning().dungeons.check;
    assert_eq!(born(&registry.tick(now)), [], "five stand");
    registry.despawn_mobs(SessionId(1), now).unwrap();
    now += Duration::from_secs(1);
    let elites = mobs("shadow_knight", MobRank::Elite, 2);
    let next = registry.tick(now);
    assert_eq!(born(&next), elites);
    let second = change(first_quest, quest, Stage::Wave(1));
    assert_eq!(quests(&next, 1), [second], "the quest's next wave");

    // In a corner, away from the mini bosses, Bob's hits in a PvP world kill Alice.
    stand_at(registry, 1, corner);
    stand_at(
        registry,
        2,
        Position::new(corner.x, corner.y, corner.z + 1.5),
    );
    assert_eq!(
        registry.set_pvp(store, server(), world, true, None).ok(),
        Some(true)
    );
    bob_strikes(registry, now);
    assert!(registry.is_dead(SessionId(1)));
    now += tuning().combat.respawn_delay + Duration::from_secs(1);
    registry.tick(now);
    let held = registry.respawn(SessionId(1), now).err();
    assert_eq!(held, Some(RespawnRefusal::TooSoon), "the wave holds her");
    stand_at(registry, 2, elsewhere);
    now += Duration::from_secs(1);
    let wiped = registry.tick(now);
    let gone = told(&wiped, |event| {
        matches!(event, WorldEvent::MobRemoved { .. })
    });
    assert_eq!(gone, 2, "the wipe takes the mini bosses away");
    let armed_again = change(first_quest, quest, Stage::Waiting);
    assert_eq!(quests(&wiped, 1), [armed_again]);
    let allowed = told(&wiped, |event| {
        matches!(event, WorldEvent::RespawnAllowed { .. })
    });
    assert_eq!(allowed, 1);
    let respawned = to(&registry.respawn(SessionId(1), now).unwrap(), 1);
    let WorldEvent::PlayerRespawned { spawn, .. } = respawned[0] else {
        panic!("{respawned:?}");
    };
    assert_eq!(spawn, start0, "at the room's start");

    let again = registry.strike(SessionId(1), Strike::Ability, None, now, &|_| true);
    assert_eq!(born(&again.unwrap().events), wave, "armed again");
    registry.despawn_mobs(SessionId(1), now).unwrap();
    now += Duration::from_secs(1);
    assert_eq!(born(&registry.tick(now)), elites);
    // Beside the totem her blow kills both mini bosses just before the dungeons' next look, which
    // takes the totem away while their bodies still lie there.
    stand_at(registry, 1, quest_at);
    let look = now + tuning().dungeons.check;
    now = look - tuning().combat.remove_after_death / 2;
    let struck = registry.strike(SessionId(1), Strike::Ability, Some(&blow), now, &|_| true);
    assert_eq!(struck.unwrap().hits, 2);
    now = look;
    let looked = registry.tick(now);
    let ended = told(&looked, |event| {
        matches!(event, WorldEvent::PropRemoved { .. })
    });
    let went = (born(&looked), ended);
    assert_eq!(went, (Vec::new(), 2), "the totem goes, and its quest");
    let dream = shown(last_quest, cells[1], vec![vec![data.dream_monster.clone()]]);
    let ended = change(first_quest, quest, Stage::Ended);
    assert_eq!(quests(&looked, 1), [ended, dream]);

    let last = registry.use_skulls(SessionId(1), None, now).unwrap();
    assert_eq!(born(&last), mobs("dream_monster", MobRank::Elite, 1));
    registry.despawn_mobs(SessionId(1), now).unwrap();
    now += Duration::from_secs(1);
    let cleared = registry.tick(now);
    let gone = to(&cleared, 1).into_iter().find_map(|event| match event {
        WorldEvent::PropRemoved { entity, .. } => Some(entity),
        _ => None,
    });
    assert_eq!(gone, Some(boss));
    let named = links(&cleared, 1);
    assert_eq!(named, [], "the chest and portals name no quest");
    let chest = props(&cleared).into_iter().map(|(_, prop, at)| (prop, at));
    assert_eq!(
        chest.collect::<Vec<_>>()[0],
        (Prop::ShadowChest, boss_at.to_array())
    );
}

/// A made-up room of three gated parts (Shadow Tower step T6, [`pads`]): its room piece, holding
/// the mini boss's spot at [`QUEST`], its wing, holding its own at [`WING_QUEST`], and its annex,
/// holding none. Once the room piece's Cursed Skulls are done its barricades turn to air in one
/// block change, as the world then shows them, and the wing's and the annex's stand until the
/// wing's skulls, the room's last, are done.
#[test]
fn a_parts_barricades_turn_to_air_when_its_quest_ends_and_the_other_parts_stand() {
    let (mut t, world) = run(pads(true));
    let plus = |cell: [i32; 3], by: [i32; 3]| std::array::from_fn(|i| cell[i] + by[i]);
    let wing = |cell| plus(cell, WING);
    let [room_gates, wing_gates] = [GATES[0], GATES[1].map(wing)].map(|gates| {
        let mut gates = gates.map(|cell| block(&t, world, 0, cell));
        gates.sort_unstable();
        gates
    });
    let annex = block(&t, world, 0, plus(ANNEX_GATE, ANNEX));
    let spots = [QUEST, wing(WING_QUEST)].map(|cell| at(&t, world, 0, cell));
    let boss_at = at(&t, world, 0, BOSS);
    // The room piece's barricades, the wing's and the annex's, as the world shows them.
    let kinds = |registry: &Registry| -> Vec<u16> {
        let instance = registry.instance(world).unwrap();
        let cells = room_gates.iter().chain(&wing_gates).chain([&annex]);
        cells
            .map(|&pos| instance.cell_at(pos, false).unwrap().kind)
            .collect()
    };
    let changed = |events: &[Outgoing]| -> Vec<Vec<BlockPos>> {
        let changes = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::BlocksChanged(changes) => {
                let mut cells: Vec<BlockPos> = changes.iter().map(|c| c.pos).collect();
                cells.sort_unstable();
                Some(cells)
            }
            _ => None,
        });
        changes.collect()
    };
    // Beside a totem, its waves started and each taken away by an admin: the tick that ends them.
    let quest = |registry: &mut Registry, spot, totem, now: &mut Instant| {
        stand_at(registry, 1, spot);
        let started = registry.use_skulls(SessionId(1), Some(totem), *now);
        assert!(started.is_some());
        let mut ended = Vec::new();
        for _wave in 0..2 {
            registry.despawn_mobs(SessionId(1), *now).unwrap();
            *now += Duration::from_secs(1);
            ended = registry.tick(*now);
        }
        ended
    };
    let registry = &mut t.registry;
    let mut now = Instant::now();
    let woke = props(&registry.tick(now));
    let skulls = woke.iter().filter(|(_, prop, _)| *prop == Prop::Skulls);
    let skulls: Vec<_> = skulls.map(|&(entity, _, at)| (entity, at)).collect();
    let boss = skulls
        .iter()
        .find(|&&(_, at)| at == boss_at.to_array())
        .unwrap()
        .0;
    assert_eq!(kinds(registry), [157; 5]);

    let ended = quest(registry, spots[0], skulls[0].0, &mut now);
    assert_eq!(changed(&ended), [room_gates.to_vec()]);
    let after = [0, 0, 157, 157, 157];
    assert_eq!(kinds(registry), after, "the wing's and the annex's stand");
    stand_at(registry, 1, boss_at);
    let early = registry.use_skulls(SessionId(1), Some(boss), now);
    assert_eq!(early, None, "the boss spot's waits for the wing's");
    let ended = quest(registry, spots[1], skulls[1].0, &mut now);
    let mut last = vec![wing_gates[0], wing_gates[1], annex];
    last.sort_unstable();
    assert_eq!(changed(&ended), [last]);
    assert_eq!(kinds(registry), [0; 5]);
    stand_at(registry, 1, boss_at);
    let late = registry.use_skulls(SessionId(1), Some(boss), now);
    assert!(late.is_some(), "then it starts");
}
