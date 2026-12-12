//! The Shadow Tower's data on the user's install and, when `TRV_DUNGEONS` names the dungeon
//! kits, floors planned from them and where their rooms start; a run's rooms, made up. Names and
//! counts only: nothing of the kits is printed or kept.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::blueprint::anchor_object_turns;
use libretrv_content::dungeon::{KitLimits, load_kits, load_rooted};
use libretrv_content::tables::FloorSets;
use libretrv_store::{TowerArrival, WorldId};
use libretrv_world::dungeon_runs::{ChestRole, Prop, stand};
use libretrv_world::dungeons::{FilePieces, KitClass, Kits, Spot};
use libretrv_world::mobs::{MobRole, MobView, TierStats};
use libretrv_world::pads::Pads;
use libretrv_world::tower::{
    DIFFICULTIES, Difficulty, NO_FLOOR, NO_FLUX, Room, RoomKind, Tower, TowerData, TowerPlan,
};
use libretrv_world::{
    BlockPos, Outgoing, Position, Registry, Rotation, SessionId, Strike, WorldEvent,
};

use crate::common::{Harness, flat_hit, server, to, tuning};

/// How many of the room's spots are `spot`.
fn count(room: &Room, spot: Spot) -> usize {
    let tags = room.layout.tags(&room.kit);
    tags.iter()
        .filter(|(tag, _)| Spot::of(*tag) == Some(spot))
        .count()
}

#[test]
fn a_hard_hydrakken_floor_takes_the_files_flux_and_plans_three_dungeons_then_its_pinnacle() {
    let data = TowerData::builtin();
    // A `!titan` birth's spot takes a stationary target.
    assert!(data.titan_marker);
    let Some(root) = crate::common::install_root() else {
        return;
    };
    let install = libretrv_content::Install::open(&root).unwrap();
    for prefab in data.prefabs() {
        let path = format!("prefabs/{prefab}.binfab");
        assert!(install.entry(&path).is_some(), "{prefab}");
    }
    let sets = FloorSets::load(&install).unwrap();
    // Each Titan's numbers were seen at its floor set's Hard level.
    for floor in &data.floors {
        let hard = &sets.set(&floor.set).unwrap().levels[Difficulty::Hard as usize];
        let seen = data.titan_stats.rows[&floor.titan].level;
        assert_eq!(i64::from(seen), hard.levels[0], "{}", floor.titan);
    }
    let hydrakken = &data.floors[3];
    let hard = &sets.set(&hydrakken.set).unwrap().levels[Difficulty::Hard as usize];
    assert_eq!((hard.flux, hard.levels), (2_500, [10, 10]));
    assert_eq!(hard.world_tags, ["shadowTower10"]);
    // A vault's reward's text, a station's refusals' and the difficulties' names are the
    // install's.
    let english = libretrv_content::tables::LanguageTable::load(&install, "en").unwrap();
    let text = english
        .get(libretrv_world::locks::EARNED)
        .unwrap_or_default();
    assert!(text.contains("{0}") && text.contains("{1}"), "{text}");
    let keys = DIFFICULTIES.iter().chain(&[NO_FLUX, NO_FLOOR]);
    assert!(keys.into_iter().all(|key| english.get(key).is_some()));
    // The vault's own key, its loot tables' items, the keys' 2.0 s channel and the loot items'
    // shared tag are the install's.
    let read = |path: &str| install.read(&format!("prefabs/{path}.binfab")).unwrap();
    let vault = libretrv_world::data::Data::builtin().prop_prefab(Prop::Vault);
    let vault = libretrv_content::tables::Prefab::read(vault, &read(vault)).unwrap();
    assert_eq!(vault.keys, ["item/key/delvekey_01"]);
    let tables = libretrv_world::loot_tags::LootTags::builtin();
    let item = |path: &str| libretrv_content::tables::item_def(path, &read(path));
    assert!(tables.items().all(|path| item(path).is_some()));
    let mut keys = vault.keys.iter().chain(&data.keys);
    assert!(keys.all(|key| item(key).unwrap().channel == Some(2.0)));
    // Each gives seven pieces.
    let loot = data.floors.iter().flat_map(|floor| &floor.loot);
    let items = loot.map(|loot| libretrv_content::tables::Prefab::read(loot, &read(loot)).unwrap());
    assert!(items.into_iter().all(|item| {
        item.tags.iter().any(|tag| tag == "shadowchest")
            && item.loot.map(|loot| loot.count) == Some(7.0)
    }));
    // A lair's and a dungeon's chest give 2 and 3 pieces to each player within 45 blocks, carry
    // their own loot tag and break by hits.
    let chests = [
        (KitClass::Lair, 2.0, "lairchest"),
        (KitClass::Large, 3.0, "dungeonchest"),
    ];
    let builtin = libretrv_world::data::Data::builtin();
    let chest = |class| {
        let path = builtin.prop_prefab(Prop::Chest(libretrv_world::worlds::Biome::Sea, class));
        libretrv_content::tables::Prefab::read(path, &read(path)).unwrap()
    };
    for (class, count, tag) in chests {
        let chest = chest(class);
        let loot = chest.loot.unwrap();
        assert_eq!((loot.count, loot.reach), (count, 45.0), "{class:?}");
        assert!(chest.tags.iter().any(|own| own == tag), "{class:?}");
    }
    let prefabs = chests.map(|(class, ..)| chest(class));
    let content = Arc::unwrap_or_clone(crate::common::content())
        .with_prefabs(libretrv_content::tables::Prefabs::from_prefabs(prefabs));
    assert!(
        chests
            .iter()
            .all(|&(class, ..)| content.chest_health(class) > 0)
    );
    // Each mold lists the recipe of the vault's own key, of 40 fragments, and its conversions of
    // the old keys need a live event; each old key is made of its difficulty's fragment by the
    // recipe the molds add, known to all and needing no station, and the run's elites drop that
    // fragment.
    let recipes = libretrv_content::tables::RecipeBook::load(&install).unwrap();
    let stations = libretrv_content::tables::StationBook::load(&install).unwrap();
    for mold in &data.molds.prefabs {
        let lists = stations.get(mold).unwrap().categories.iter();
        let lists = lists.flat_map(|category| &category.recipes);
        let lists: Vec<_> = lists.filter_map(|id| recipes.get(id)).collect();
        let own = lists
            .iter()
            .find(|recipe| recipe.results[0].prefab == vault.keys[0]);
        assert_eq!(own.unwrap().inputs[0].count, 40, "{mold}");
        let converts = lists
            .iter()
            .filter(|recipe| recipe.id.contains("convert_delve"));
        let events: Vec<&str> = converts.map(|recipe| recipe.event.as_str()).collect();
        assert!(
            !events.is_empty() && events.iter().all(|event| !event.is_empty()),
            "{mold}"
        );
    }
    let made = data.key_recipes(&recipes).map(|recipe| {
        let recipe = recipe.unwrap();
        let free = !(recipe.needs_station || recipe.needs_unlock) && recipe.event.is_empty();
        (recipe.id.to_ascii_lowercase(), recipe.inputs.len(), free)
    });
    let ids = [
        "recipe_item_shadowkey",
        "recipe_item_shadowkey_hard",
        "recipe_item_shadowkey_ultra",
    ];
    assert_eq!(made, ids.map(|id| (id.to_owned(), 1, true)));
    let drops = data.clone().with_recipes(&recipes).drops;
    let dropped = drops
        .iter()
        .map(|roll| roll.items.keys().next().unwrap().as_str());
    let fragments = [
        "shadowkey_fragment",
        "shadowkey_hard_fragment",
        "shadowkey_ultra_fragment",
    ];
    let fragments = fragments.map(|fragment| format!("item/crafting/{fragment}"));
    assert_eq!(dropped.collect::<Vec<_>>(), fragments);
    assert!(fragments.iter().all(|fragment| item(fragment).is_some()));
    let Ok(dir) = std::env::var("TRV_DUNGEONS") else {
        return;
    };
    let dir = Path::new(&dir);
    let (kits, _) = load_kits(dir, &KitLimits::DEFAULT).unwrap();
    let kits = Kits::new(kits, Arc::new(FilePieces::new(KitLimits::DEFAULT)), &[]);
    let read = |rooted: &libretrv_world::tower::Rooted| {
        let folder = dir.join(&rooted.kit);
        load_rooted(&folder, &rooted.root, &KitLimits::DEFAULT).map_err(|error| error.to_string())
    };
    let tower = Tower::new(data.clone(), &sets, &kits, read).unwrap();
    assert_eq!(tower.pool().len(), data.kits.len());
    // The lobby places the Shadowy Market, route B's soul trades.
    let mut objects = tower.lobby_objects().iter();
    assert!(objects.any(|object| object.path == crate::crafting::SHADOWY_MARKET));
    // The lobby assembles with its stations, 5 of each difficulty, each its kind-77 cell of
    // colour 0 with its record under its closed object.
    for difficulty in Difficulty::ALL {
        let stations = tower.stations().iter();
        let stations = stations.filter(|station| tower.portal(&station.open) == Some(difficulty));
        assert_eq!(stations.count(), 5, "{difficulty:?}");
    }
    let lobby = tower.lobby();
    for station in tower.stations() {
        let [x, y, z] = station.cell.to_array();
        let cell = lobby.cell(x, y, z);
        assert_eq!((cell.kind, cell.data & 0xFF_FFFF), (77, 0));
        let records = lobby.cells(0).unwrap().records(x, z);
        assert!(records.iter().any(|(at, _)| *at == y));
        let mut objects = tower.lobby_objects().iter();
        let object = objects.find(|object| object.cell == station.cell).unwrap();
        assert_eq!(object.path, station.closed);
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
            assert!(matches!(room.kind, RoomKind::Dungeon(_)));
        }
        assert_eq!(pinnacle.kit.name, "shadowtower_drownedchamber");
        let root = pinnacle.layout.placed[0].piece;
        assert_eq!(pinnacle.kit.pieces[root].shape.name, "boss_01");
        assert_eq!(count(pinnacle, Spot::Boss), 1);
    }
    // A run's dungeons take their floor types' mobs, each as many times as its count, and its
    // Pinnacle none.
    let plan = TowerPlan::of(&tower, 4, Difficulty::Hard, 0).unwrap();
    let run = tower.run(4, Difficulty::Hard, 0, &[]).unwrap();
    for (room, run) in plan.rooms.iter().zip(run.runs()) {
        let mut mobs = BTreeMap::new();
        for mob in &run.mobs {
            *mobs.entry(mob.clone()).or_insert(0) += 1;
        }
        let kind = room.kind.floor_type(data).map(|kind| kind.mobs.clone());
        assert_eq!(mobs, kind.unwrap_or_default(), "{}", room.kit.name);
    }
    // Every kit's room arrives beside a teleporter end (tag 7), but City of Bones' and Tree's,
    // whose pair is a lift inside the dungeon, at their exit (OBSERVED); with air at its
    // feet and head, a floor at most a block under them and no object there. A kit whose two ends
    // both count arrives beside the one in its start piece, the nearer the developers' spawn point
    // (OBSERVED, the probe's 200 seeds).
    let lifts = ["shadowdungeon_cityofbones", "shadowdungeon_tree"];
    let starts: BTreeMap<&str, &[&str]> = BTreeMap::from([
        ("shadowdungeon", &["staging_template"][..]),
        ("shadowdungeon_blackhole", &["black-hole"]),
        ("shadowdungeon_caveruins", &["minedungeon_entrance"]),
        ("shadowdungeon_deeppurple", &["dng_sa_meta_spawn"]),
        ("shadowdungeon_despair", &["despair_g", "despair_g2"]),
        (
            "shadowdungeon_frozencavern",
            &["shadowdungeon_frozencaverns_entry_cretoriani"],
        ),
        ("shadowdungeon_neonprison", &["lostprison_basepiece_01"]),
        ("shadowdungeon_shadowtemple", &["shadow_temple_start_end"]),
        ("shadowdungeon_underthesea", &["underwaterdungeon"]),
    ]);
    for kit in tower.pool() {
        let layout = libretrv_world::dungeons::assemble(kit, 0).unwrap();
        let pads = Pads::new([(Arc::clone(kit), layout)], kits.source().as_ref());
        let pads = pads
            .unwrap()
            .with_runs(0, vec![RoomKind::Dungeon(0)], data, &[]);
        let (run, room) = (&pads.runs()[0], &pads.rooms()[0]);
        let [ax, ay, az] = run.arrival;
        // Beside the end, not in it.
        let near = |[x, y, z]: [f32; 3]| {
            let (dx, dz) = ((ax - x).abs(), (az - z).abs());
            dx <= 1.0 && dz <= 1.0 && dx + dz > 0.0 && ay == y
        };
        let beside = |spots: Vec<(Spot, [i32; 3])>| {
            let mut ends = spots.into_iter();
            ends.any(|(spot, end)| spot == Spot::Teleporter && near(stand(end)))
        };
        let lift = lifts.contains(&kit.name.as_str());
        assert_eq!(beside(room.spots()), !lift, "{}", kit.name);
        if let Some(pieces) = starts.get(kit.name.as_str()) {
            let start = pieces.iter().any(|piece| beside(room.spots_in(piece)));
            assert!(start, "{}", kit.name);
        }
        assert!(!lift || run.arrival == run.exit, "{}", kit.name);
        let cell @ [x, y, z] = run.arrival.map(|at| at.floor() as i32);
        let cells = pads.cells(0).unwrap();
        let solid = |y| matches!(cells.at(x, y, z), Some(Some(cell)) if cell.is_solid());
        let floor = solid(y - 1) || solid(y - 2);
        assert!(!solid(y) && !solid(y + 1) && floor, "{}", kit.name);
        let objects = pads.objects();
        let taken = objects.iter().any(|object| object.cell.to_array() == cell);
        assert!(!taken, "{}", kit.name);
        // Where a totem stands in the open, its quest's chest does too, air at its rewards and
        // above.
        let quests = room.spots().into_iter();
        let quests = quests.filter(|(spot, _)| matches!(spot, Spot::Quest | Spot::Boss));
        for (spot, at) in quests {
            let totem = in_the_open(&pads, 0, stand(at));
            let chest = in_the_open(&pads, 0, run.skulls.rewards_at(at));
            assert!(chest || !totem, "{} {spot:?}", kit.name);
        }
    }
    // Every floor's Pinnacle assembles, with one station of no difficulty under its closed
    // object. Its skulls bring the floor's Titan, and an admin's run of its kit the
    // Titan of the first floor whose Pinnacle that kit is; its vault stands in the open.
    for floor in 1..=data.floors.len() {
        let plan = TowerPlan::of(&tower, floor, Difficulty::Normal, 1).unwrap();
        let pinnacle = plan.rooms.last().unwrap();
        assert_eq!(pinnacle.kit.name, data.floors[floor - 1].pinnacle.kit);
        assert_eq!(pinnacle.kind, RoomKind::Pinnacle(floor));
        let run = tower.run(floor, Difficulty::Normal, 1, &[]).unwrap();
        let [station] = run.stations() else {
            panic!("floor {floor}: {:?}", run.stations());
        };
        assert_eq!(tower.portal(&station.open), None);
        let objects = run.objects();
        let object = objects.iter().find(|object| object.cell == station.cell);
        assert_eq!(object.unwrap().path, station.closed);
        let last = run.runs().len() - 1;
        let skulls = &run.runs()[last].skulls;
        assert_eq!(skulls.boss[0].titan, Some(floor));
        let spots = run.rooms()[last].spots().into_iter();
        let mut bosses = spots.filter(|(spot, _)| *spot == Spot::Boss);
        let boss = bosses.next().unwrap().1;
        let vault = in_the_open(&run, last, skulls.rewards_at(boss));
        assert!(vault, "floor {floor}");
        let kit = &data.floors[floor - 1].pinnacle.kit;
        let first = data.floors.iter().position(|row| row.pinnacle.kit == *kit);
        let alone = tower.kit_run(kit, Difficulty::Normal, 1, &[]).unwrap();
        let titan = alone.runs()[0].skulls.boss[0].titan;
        assert_eq!(titan, first.map(|at| at + 1), "{kit}");
    }
}

/// A Titan's Normal and Ultra numbers grow from its Hard row as an
/// ordinary mob's do in mob_tiers.yaml, health by its health column and stat 12 by its outgoing
/// column, and the OBSERVED Hard row holds at its own level.
#[test]
fn a_titans_normal_and_ultra_numbers_follow_the_zone_curve_and_its_hard_row_holds() {
    use libretrv_world::combat::OUTGOING_DAMAGE;
    let numbers = &TowerData::builtin().titan_stats;
    let tiers = libretrv_world::data::Data::builtin().mob_tiers();
    let walker = "npc/shadowtitan/spikewalker";
    let row = &numbers.rows[walker];
    let at = |level| {
        let at = numbers.at(tiers, walker, level).unwrap();
        (at.health, at.stats[&OUTGOING_DAMAGE])
    };
    assert_eq!(at(row.level), (row.health, row.outgoing));
    // Its row is level 9's (450,000 health, 415 outgoing): Normal's level 4 is 12,500 and 17.3,
    // Ultra's level 12 13,000,000 and 6,000.
    let near = |(health, outgoing): (f64, f32), want: (f64, f32)| {
        (health - want.0).abs() <= 1.0 && (outgoing - want.1).abs() < 1e-2
    };
    assert!(near(at(4), (5_831_250.0, 37.83)), "{:?}", at(4));
    assert!(near(at(12), (6_064_500_000.0, 13_120.48)), "{:?}", at(12));
}

/// Whether the cell of `at` in room `room` of `pads`, and the one above it, hold no solid block.
fn in_the_open(pads: &Pads, room: usize, at: [f32; 3]) -> bool {
    let [x, y, z] = at.map(|at| at.floor() as i32);
    let cells = pads.cells(room).unwrap();
    let solid = |y| matches!(cells.at(x, y, z), Some(Some(cell)) if cell.is_solid());
    !solid(y) && !solid(y + 1)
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
/// The boss spot's quarter turns in its piece.
const BOSS_TURNS: u8 = 2;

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

/// A linked room's hall, a 5 × 5 piece with its plug on the annex's socket ([`pads_with`]), whose
/// box reaches over the room piece as a later piece's may over the root's (OBSERVED: the
/// kits' root boxes hold their whole dungeon): its teleporter end, where players arrive beside it
/// along the world's x (the room's z once turned), its exit spot, its completion spot and its next
/// portal, each as a cell of the room.
const HALL_END: [i32; 3] = [1, 1, 12];
const ARRIVAL: [i32; 3] = [1, 1, 13];
const HALL_EXIT: [i32; 3] = [3, 1, 13];
const HALL_COMPLETION: [i32; 3] = [0, 1, 9];
const HALL_PORTAL: [i32; 3] = [4, 1, 10];
/// A linked room's other teleporter end and completion spot, in its room piece.
const ROOM_END: [i32; 3] = [8, 1, 8];
const ROOM_COMPLETION: [i32; 3] = [7, 1, 0];

/// A run's two rooms on their pads at the made-up level 7, each one 9 × 9 floor with two enemy
/// spots, a mini boss's at [`QUEST`] and a boss's at [`BOSS`], and on its floor the data's next
/// portal at [`PORTAL`], a [`STATION`] and the Dungeon Reset Switch, its plug at a corner, turned
/// [`TURNS`] times; both of the data's first floor type. When `gated`, a 3 × 3 wing with its own
/// mini boss's spot at [`WING_QUEST`] lies at [`WING`] and a 3 × 3 annex with none at [`ANNEX`];
/// the room piece and the wing hold their [`GATES`], the annex its [`ANNEX_GATE`].
fn pads(gated: bool) -> Pads {
    pads_of(gated, TowerData::builtin())
}

/// [`pads`] of the tower data `data`.
fn pads_of(gated: bool, data: &TowerData) -> Pads {
    pads_with(gated, false, data, RoomKind::Dungeon(0)).0
}

/// [`pads_of`], its second room of `last`, and when `linked` the hall ([`HALL_END`]) holds the
/// next portal, and a teleporter pair and two completion spots stand in the hall and the room
/// piece; with its pieces' cells.
fn pads_with(
    gated: bool,
    linked: bool,
    data: &TowerData,
    last: RoomKind,
) -> (Pads, libretrv_world::dungeons::MemoryPieces) {
    use libretrv_content::blueprint::BoundingBox;
    use libretrv_content::dungeon::{Joint, Kit, KitKind, KitPiece, PieceCell, PieceObject};
    use libretrv_content::dungeon::{PieceCells, PieceShape};
    use std::path::PathBuf;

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
    let mut pieces = libretrv_world::dungeons::MemoryPieces::new();
    let joint = |number, pos| Joint {
        number,
        turns: 0,
        pos,
    };
    // A piece `side` blocks square on its floor, its plug numbered `plug` at its corner, kit stone
    // at the far corner, and its gates.
    let mut piece = |name: &str, side, plug, gates: &[[i32; 3]], objects, tags: &[(u8, _)]| {
        let path = PathBuf::from(format!("{name}.blueprint"));
        let far = move |x, z| if [x, z] == [side - 1; 2] { 3 } else { 21 };
        let floor = (0..side).flat_map(|x| (0..side).map(move |z| ([x, 0, z], far(x, z))));
        let cells = floor.chain(gates.iter().map(|&pos| (pos, 157)));
        let cells = cells.map(|(pos, kind)| PieceCell { pos, kind, data: 0 });
        let cells: Vec<_> = cells.collect();
        let tags = tags.iter().map(|&(number, pos)| Joint {
            turns: if number == 4 { BOSS_TURNS } else { 0 },
            ..joint(number, pos)
        });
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
    let mut tags = vec![(1, [2, 1, 2]), (1, [6, 1, 2]), (3, QUEST), (4, BOSS)];
    let mut objects = objects.to_vec();
    let in_hall = |[x, y, z]: [i32; 3]| [x - ANNEX[0], y, z - ANNEX[2]];
    let hall = linked.then(|| {
        tags.extend([(7, ROOM_END), (8, ROOM_COMPLETION)]);
        let portal = vec![PieceObject {
            pos: in_hall(HALL_PORTAL),
            ..objects.remove(0)
        }];
        let tags = [(7, HALL_END), (11, HALL_EXIT), (8, HALL_COMPLETION)];
        let tags = tags.map(|(tag, at)| (tag, in_hall(at)));
        let mut hall = piece("hall", 5, 2, &[], portal, &tags);
        hall.bounds.min[2] = -ANNEX[2];
        hall
    });
    let gates = if gated { &GATES[0][..] } else { &[] };
    let mut room = piece("room", 9, 0, gates, objects, &tags);
    let wing = gated.then(|| piece("wing", 3, 1, &GATES[1], Vec::new(), &[(3, WING_QUEST)]));
    let annex = gated.then(|| piece("annex", 3, 2, &[ANNEX_GATE], Vec::new(), &[]));
    if gated {
        room.sockets.extend([joint(1, WING), joint(2, ANNEX)]);
    }
    if linked {
        room.sockets.push(joint(2, ANNEX));
    }
    let shapes = std::iter::once(room).chain(wing).chain(annex).chain(hall);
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
        folder: String::new(),
        captured: false,
    });
    let layouts = (0..).filter_map(|seed| libretrv_world::dungeons::assemble(&kit, seed));
    let layout = layouts
        .into_iter()
        .find(|layout| layout.placed[0].turns == TURNS);
    let layout = layout.unwrap();
    let rooms = vec![(kit, layout); 2];
    let pads = Pads::new(rooms, &pieces).unwrap();
    let pads = pads.with_runs(7, vec![RoomKind::Dungeon(0), last], data, &[]);
    (pads.of_floor(3, Difficulty::Hard, data), pieces)
}

/// A harness with a run world of `pads` ([`pads`]) as trvd makes it, its rooms' columns, which
/// Alice (session 1) and Bob (session 2) joined at its start; its content's Cursed Skulls are the
/// install's ([`totem`]).
fn run(pads: Pads) -> (Harness, WorldId) {
    let prefabs = [libretrv_world::mobs::firefly_bullet(), totem()];
    let content = Arc::unwrap_or_clone(crate::common::content());
    let prefabs = libretrv_content::tables::Prefabs::from_prefabs(prefabs);
    run_with(pads, Arc::new(content.with_prefabs(prefabs)))
}

/// The Cursed Skulls' prefab with its body as the install holds it, which a hit must meet: a
/// capsule of radius 1 and f2 1, group 8, mask 209 (FACT, `quest_assault_trigger`).
fn totem() -> libretrv_content::tables::Prefab {
    use libretrv_content::tables::{BodyCapsule, Prefab, RigidBody, prefab_key};
    let capsule = Some(BodyCapsule {
        radius: 1.0,
        height: 1.0,
    });
    Prefab {
        path: prefab_key(libretrv_world::data::Data::builtin().prop_prefab(Prop::Skulls)),
        rigid_body: Some(RigidBody {
            mask: 209,
            group: 8,
            aabb: None,
            capsule,
            parts: Vec::new(),
        }),
        ..Prefab::default()
    }
}

/// [`run`] with `content`.
fn run_with(pads: Pads, content: Arc<libretrv_world::WorldContent>) -> (Harness, WorldId) {
    use libretrv_store::Store;
    use libretrv_world::{
        ColumnSet, ColumnTerrain, InstanceConfig, InstanceSetup, PlayerSeed, WorldFactory,
        WorldSpec,
    };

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
            geode: None,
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
    let [x, y, z] = libretrv_world::dungeons::turn(cell, TURNS);
    let [ox, oy, oz] = rooms[room].origin;
    BlockPos::new(ox + x, oy + y, oz + z)
}

/// Where the cell `cell` of room `room` of `world`'s run lies, the room turned, on its floor.
fn at(t: &Harness, world: WorldId, room: usize, cell: [i32; 3]) -> Position {
    let [x, y, z] = libretrv_world::dungeon_runs::stand(block(t, world, room, cell).to_array());
    Position::new(x, y, z)
}

/// Where the quest of the totem at the cell `cell` of room `room` of `world`'s run leaves its
/// rewards: the cell, the room turned, plus shadow_tower.yaml's `rewards`.
fn rewards(t: &Harness, world: WorldId, room: usize, cell: [i32; 3]) -> [f32; 3] {
    let [x, y, z] = block(t, world, room, cell).to_array().map(|at| at as f32);
    let [dx, dy, dz] = TowerData::builtin().rewards;
    [x + dx, y + dy, z + dz]
}

/// The player of `session` stands at `at`.
fn stand_at(registry: &mut Registry, session: u64, at: Position) {
    let id = SessionId(session);
    let moved = registry.move_player(id, at, Rotation::default(), [0.0; 3]);
    moved.unwrap();
}

/// Bob's strikes in a PvP world from `now` on, each a hit window after the last, until one kills
/// or knocks out Alice, at most 20: what session 1 is told; `now` is the last one's time.
fn bob_strikes(registry: &mut Registry, now: &mut Instant) -> Vec<WorldEvent> {
    let mut told = Vec::new();
    for _ in 0..20 {
        let hits = registry.strike(SessionId(2), Strike::Ability, None, *now, &|_| true);
        let events = to(&hits.unwrap().events, 1);
        let ended = |e: &WorldEvent| {
            matches!(
                e,
                WorldEvent::PlayerDied { .. } | WorldEvent::Knockout { .. }
            )
        };
        let over = events.iter().any(ended);
        told.extend(events);
        if over {
            break;
        }
        *now += tuning().combat.hit_window;
    }
    told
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
fn props(events: &[Outgoing]) -> Vec<(libretrv_world::EntityId, Prop, [f32; 3])> {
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

/// Session 1's room's Cursed Skulls run from `now`: the nearest that may start, until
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

/// A cleared tower room opens its next portal to the next room's arrival.
#[test]
fn a_cleared_tower_room_opens_its_next_portal_to_the_next_rooms_arrival() {
    use libretrv_world::dungeons::inverse;

    let (pads, pieces) = pads_with(false, true, TowerData::builtin(), RoomKind::Dungeon(0));
    let (mut t, world) = run(pads);
    let (alice_at, room_start) = (at(&t, world, 1, [2, 1, 4]), at(&t, world, 1, ARRIVAL));
    let skulls_at = [0, 1].map(|room| at(&t, world, room, START));
    let portal_at = at(&t, world, 0, [4, 1, 11]);
    let joined = t.instance(world).player(SessionId(1)).unwrap().position;
    assert_eq!(joined, at(&t, world, 0, ARRIVAL), "beside the hall's end");
    let at = |room, cell| at(&t, world, room, cell).to_array();
    let (arrival0, arrival1, exit0) = (at(0, ARRIVAL), at(1, ARRIVAL), at(0, HALL_EXIT));
    let down = at(0, ROOM_END);
    let completions =
        [ROOM_COMPLETION, HALL_COMPLETION].map(|cell| (Prop::Completion, at(0, cell)));
    let [on_room, on_hall] = [[3, 1, 5], [2, 1, 11]].map(|cell| [0, 1].map(|room| at(room, cell)));
    let (drone_at, other_at) = (at(0, [2, 1, 2]), at(0, [6, 1, 2]));
    let boss_rewards = rewards(&t, world, 0, BOSS);
    // The objects placed, each with its turn, as session 1 is told.
    let placed = |events: &[Outgoing]| {
        let placed = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::ObjectPlaced(object) => Some((object.path, object.rotation)),
            _ => None,
        });
        placed.collect::<Vec<_>>()
    };
    // An unturned anchor's object faces 180°, turned the other way to its room
    // (libretrv_world::dungeons::PlacedDungeon::objects).
    let turned = |path: &str| {
        (
            path.to_owned(),
            (anchor_object_turns(0) + inverse(TURNS)) & 3,
        )
    };
    let Harness {
        store, registry, ..
    } = &mut t;
    assert_eq!(registry.portal_use(SessionId(1), None), None, "closed");
    let start = Instant::now();
    let woke = to(&registry.tick(start), 1);
    let born = woke.iter().filter_map(|event| match event {
        WorldEvent::MobSpawned(mob) => Some((mob.kind.as_str(), mob.position, mob.max_health)),
        _ => None,
    });
    let health = TierStats::of(
        libretrv_world::data::Data::builtin(),
        7,
        MobRole::Normal,
        None,
    )
    .max_health;
    // The floor type's first mob at both (shadow_tower.yaml: 4 Shadow Drones, then 2 Spiders).
    let drone = ("shadow_drone", drone_at, health);
    let other = ("shadow_drone", other_at, health);
    assert_eq!(born.collect::<Vec<_>>(), [drone, other]);
    let next = &TowerData::builtin().next;
    let shown = placed(&registry.show_objects(SessionId(1)).unwrap());
    let room = [turned(STATION), turned(&next.closed)];
    assert_eq!(shown, [room.clone(), room].concat());
    let purple = registry.portal_use(SessionId(1), None);
    assert_eq!(purple, Some(down), "the teleporter");
    assert_eq!(
        placed(&registry.open_next_portals(store)),
        [],
        "opens at the clear"
    );

    stand_at(registry, 1, skulls_at[0]);
    let (cleared, mut now) = run_skulls(registry, start);
    let floor = |seconds, flawless| WorldEvent::FloorCleared {
        floor: 3,
        difficulty: Difficulty::Hard,
        seconds,
        flawless,
    };
    let any = |event: &WorldEvent| matches!(event, WorldEvent::FloorCleared { .. });
    assert!(!to(&cleared, 1).iter().any(any), "room 1 is not the last");
    let cleared = props(&cleared);
    let spawned = cleared.iter().map(|&(_, prop, position)| (prop, position));
    let chest = [(Prop::ShadowChest, boss_rewards)];
    assert_eq!(
        spawned.collect::<Vec<_>>(),
        [&chest[..], &completions].concat()
    );
    let later = props(&registry.tick(now + Duration::from_secs(1)));
    assert_eq!(later, [], "cleared once");
    let back = cleared[1..].iter().map(|&(portal, _, [x, y, z])| {
        stand_at(registry, 1, Position::new(x, y, z));
        registry.portal_use(SessionId(1), Some(portal))
    });
    let back: Vec<_> = back.collect();
    assert_eq!(
        back,
        [Some(exit0), Some(arrival0)],
        "the completion portals"
    );
    let opened = placed(&registry.open_next_portals(store));
    assert_eq!(opened, [turned(&next.open)]);
    stand_at(registry, 1, portal_at);
    let next = registry.portal_use(SessionId(1), None);
    assert_eq!(next, Some(arrival1));

    // Away from room 2's start, Bob's hits in a PvP world knock Alice out to that start with
    // deaths off, and kill her with them on.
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
        let knockout = bob_strikes(registry, &mut now)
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

    // Room 2's clear, the run's last, clears its floor for both, in the time since room
    // 1 woke: flawless for Bob, not for Alice, who died in it.
    stand_at(registry, 1, skulls_at[1]);
    let (cleared, end) = run_skulls(registry, back);
    let floor = |flawless| floor(Some((end - start).as_secs_f32()), flawless);
    assert!(to(&cleared, 1).contains(&floor(false)) && to(&cleared, 2).contains(&floor(true)));

    let pads = t.instance(world).pads().unwrap();
    let mark = |at| pads.mark(at, &pieces).unwrap().unwrap();
    let arrival = |piece: &str, cell| TowerArrival {
        kit: "room".into(),
        piece: piece.into(),
        cell,
    };
    assert_eq!(mark(on_room[1]), arrival("room", [3, 1, 5]));
    let hall = mark(on_hall[1]);
    assert_eq!(hall, arrival("hall", [2, 1, 2]));
    let data = TowerData {
        arrivals: vec![hall],
        ..TowerData::builtin().clone()
    };
    let (rooms, _) = pads_with(false, true, &data, RoomKind::Dungeon(0));
    let arrivals = rooms.runs().iter().map(|room| room.arrival);
    assert_eq!(arrivals.collect::<Vec<_>>(), on_hall);
}

/// A sealed room's made-up kit, two of whose rooms make a run: an 11 × 11 floor under a ceiling 4
/// up, walled round in kit stone, and a wall along x = 4 parting its hall (x 1 to 3) from the
/// rest. The hall holds a lone teleporter end (tag 7), its partner missing, which its players
/// arrive beside; the rest its mini boss's and boss's spots and its next portal.
const SEALED_END: [i32; 3] = [2, 1, 8];
const SEALED_QUEST: [i32; 3] = [6, 1, 7];
const SEALED_BOSS: [i32; 3] = [6, 1, 3];
const SEALED_PORTAL: [i32; 3] = [8, 1, 9];

/// The run of two sealed rooms ([`SEALED_END`]) at the made-up level 7, turned [`TURNS`] times.
fn sealed_pads() -> Pads {
    use libretrv_content::blueprint::BoundingBox;
    use libretrv_content::dungeon::{Joint, Kit, KitKind, KitPiece, PieceCell, PieceCells};
    use libretrv_content::dungeon::{PieceObject, PieceShape};
    use std::path::PathBuf;

    let data = TowerData::builtin();
    let stone = |pos| PieceCell {
        pos,
        kind: 21,
        data: 0,
    };
    let mut cells = Vec::new();
    for x in 0..=10 {
        for z in 0..=10 {
            cells.extend([stone([x, 0, z]), stone([x, 4, z])]);
            if x == 0 || x == 4 || x == 10 || z == 0 || z == 10 {
                cells.extend((1..4).map(|y| stone([x, y, z])));
            }
        }
    }
    let joint = |number, pos| Joint {
        number,
        turns: 0,
        pos,
    };
    let tags = [(7, SEALED_END), (3, SEALED_QUEST), (4, SEALED_BOSS)];
    let path = PathBuf::from("sealed.blueprint");
    let shape = PieceShape {
        name: "sealed".into(),
        path: path.clone(),
        plug: joint(0, [0, 0, 0]),
        sockets: Vec::new(),
        tags: tags.map(|(number, pos)| joint(number, pos)).to_vec(),
        bounds: BoundingBox {
            min: [0, 0, 0],
            max: [10, 4, 10],
        },
        collisions: Vec::new(),
        cells: cells.len(),
    };
    let objects = vec![PieceObject {
        pos: SEALED_PORTAL,
        prefab: data.next.open.clone(),
        turns: 0,
    }];
    let mut pieces = libretrv_world::dungeons::MemoryPieces::new();
    let piece = PieceCells {
        cells,
        objects,
        ..PieceCells::default()
    };
    pieces.insert(path, piece);
    let kit = Arc::new(Kit {
        name: "sealed".into(),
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
    });
    let layouts = (0..).filter_map(|seed| libretrv_world::dungeons::assemble(&kit, seed));
    let mut layouts = layouts.filter(|layout| layout.placed[0].turns == TURNS);
    let layout = layouts.next().unwrap();
    let pads = Pads::new(vec![(kit, layout); 2], &pieces).unwrap();
    let pads = pads.with_runs(7, vec![RoomKind::Dungeon(0); 2], data, &[]);
    pads.of_floor(3, Difficulty::Hard, data)
}

/// A run's room whose kit's link is broken, its arrival in a hall walled off from its totems and
/// its teleporter end's partner missing, gets our teleporter pair out of the hall
/// (`libretrv_world::pads::room_portals`), and is completed through it: from its arrival to its
/// totems, its boss's clear, its clear's portal to its exit and its next portal to the next
/// room's arrival.
#[test]
fn a_run_room_with_a_broken_link_is_completed_through_our_teleporters() {
    use libretrv_world::dungeon_reach::DungeonReach;
    use libretrv_world::dungeon_runs::PortalPlan;

    let pads = sealed_pads();
    let data = libretrv_world::data::Data::builtin();
    let (room, first, cells) = (&pads.rooms()[0], &pads.runs()[0], pads.cells(0).unwrap());
    // The kit's own leave the hall shut: no teleporter, and a walk from the arrival meets no
    // totem.
    assert_eq!(PortalPlan::official(room).teleporters, []);
    let gates = libretrv_world::traps::gated(room, cells, data);
    let spots = room.spots().into_iter();
    let totems: Vec<[i32; 3]> = (spots
        .filter(|(spot, _)| matches!(spot, Spot::Quest | Spot::Boss)))
    .map(|(_, at)| at)
    .collect();
    let reach = DungeonReach::of_room(room, cells, &gates, &totems);
    let shut = reach.walk_room(
        first.arrival,
        &gates,
        &totems,
        &[],
        &first.completions(room),
    );
    assert_eq!((shut.ended.len(), shut.boss), (0, Some(false)));
    // Ours: a pair out of the hall, and the room passes its walk.
    let ours = first.portals.teleporters.clone();
    assert_eq!(ours.len(), 2);
    assert!(ours.iter().all(|portal| portal.prop == Prop::Teleporter));
    assert_eq!((ours[0].to, ours[1].to), (ours[1].at, ours[0].at));
    assert_eq!(pads.check(0, data).unwrap().why, Vec::<String>::new());
    let (exit, arrival1) = (first.exit, pads.runs()[1].arrival);
    let clear: Vec<_> = first
        .portals
        .quest
        .iter()
        .map(|p| (p.prop, p.at, p.to))
        .collect();

    let (mut t, world) = run(pads);
    let joined = t.instance(world).player(SessionId(1)).unwrap().position;
    let arrival = t.instance(world).pads().unwrap().runs()[0].arrival;
    assert_eq!(joined.to_array(), arrival, "beside the hall's end");
    let (between, boss_rewards) = (
        at(&t, world, 0, [7, 1, 5]),
        rewards(&t, world, 0, SEALED_BOSS),
    );
    let next_at = at(&t, world, 0, SEALED_PORTAL);
    let Harness {
        store, registry, ..
    } = &mut t;
    let start = Instant::now();
    registry.tick(start);
    // Out of the hall by ours.
    let [x, y, z] = ours[0].at;
    stand_at(registry, 1, Position::new(x, y, z));
    assert_eq!(registry.portal_use(SessionId(1), None), Some(ours[0].to));
    // Its totems, the boss's last, clear it.
    stand_at(registry, 1, between);
    let (cleared, _) = run_skulls(registry, start + Duration::from_secs(1));
    let cleared = props(&cleared);
    let spawned = cleared.iter().map(|&(_, prop, position)| (prop, position));
    let planned = clear.iter().map(|&(prop, at, _)| (prop, at));
    let chest = (Prop::ShadowChest, boss_rewards);
    assert_eq!(
        spawned.collect::<Vec<_>>(),
        std::iter::once(chest).chain(planned).collect::<Vec<_>>()
    );
    // Its clear's portal in reach to its exit, then its next portal to the next room's arrival.
    let (portal, _, [x, y, z]) = cleared[clear.len()];
    let to_exit = clear.last().unwrap().2;
    stand_at(registry, 1, Position::new(x, y, z));
    assert_eq!(
        registry.portal_use(SessionId(1), Some(portal)),
        Some(to_exit)
    );
    let walked = clear.iter().any(|&(_, _, to)| to == exit);
    assert!(walked, "a portal of its clear leads to its exit");
    let opened = to(&registry.open_next_portals(store), 1);
    let open = &TowerData::builtin().next.open;
    let open = |event: &WorldEvent| matches!(event, WorldEvent::ObjectPlaced(object) if object.path == *open);
    assert_eq!(opened.iter().filter(|event| open(event)).count(), 1);
    stand_at(registry, 1, next_at);
    assert_eq!(registry.portal_use(SessionId(1), None), Some(arrival1));
}

/// A floor's clear counts at its difficulty and below until the week turns, Monday 11:00 UTC.
#[test]
fn a_floors_clear_counts_at_its_difficulty_and_below_until_the_week_turns() {
    use libretrv_world::tower::Clears;

    // Monday 2026-11-02 11:00 UTC, Unix milliseconds.
    const TURN: i64 = 1_793_617_200_000;
    let mut clears = Clears::default();
    (1..=3).for_each(|floor| clears.record(floor, Difficulty::Hard, TURN - 60_000));
    assert!(clears.opens(4, Difficulty::Normal, TURN - 1));
    assert!(!clears.opens(4, Difficulty::Normal, TURN + 60_000));
}

/// A Titan's souls are counted per tower week, floor and difficulty; a record kept before the
/// count, a week end alone, reads as once that week.
#[test]
fn a_titans_souls_are_counted_per_week_floor_and_difficulty() {
    use libretrv_world::locks::Souls;

    // Monday 2026-11-02 11:00 UTC, Unix milliseconds.
    const TURN: i64 = 1_793_617_200_000;
    let mut souls = Souls::default();
    assert!(souls.take(3, Difficulty::Hard, TURN - 60_000, 1));
    assert!(!souls.take(3, Difficulty::Hard, TURN - 1, 1));
    assert!(souls.take(3, Difficulty::Ultra, TURN - 1, 1));
    assert!(souls.take(4, Difficulty::Hard, TURN - 1, 1));
    assert!(souls.take(3, Difficulty::Hard, TURN + 60_000, 1));
    let old = serde_json::json!({"3": [0, TURN, 0]});
    let mut old: Souls = serde_json::from_value(old).unwrap();
    let taken = [1, 2, 3].map(|_| old.take(3, Difficulty::Hard, TURN - 1, 3));
    assert_eq!(taken, [true, true, false]);
}

/// A floor's best time is kept for its tower week only.
#[test]
fn a_floors_best_time_is_kept_for_its_week_only() {
    use libretrv_world::tower::{Clears, Times};

    // Monday 2026-11-02 11:00 UTC, Unix milliseconds.
    const TURN: i64 = 1_793_617_200_000;
    let (mut clears, mut times) = (Clears::default(), Times::default());
    for (seconds, at) in [(80.0, TURN - 60_000), (90.0, TURN - 1)] {
        clears.record(1, Difficulty::Normal, at);
        times.record(1, Difficulty::Normal, seconds, at);
    }
    let shown = |times: &Times, clears: &Clears, now| times.shown(clears, 6, 0, now);
    let normal = |seconds| [(1, Difficulty::Normal, seconds)];
    assert_eq!(shown(&times, &clears, TURN - 1), normal(80.0));
    clears.record(1, Difficulty::Normal, TURN + 60_000);
    assert_eq!(shown(&times, &clears, TURN + 60_000), normal(0.0));
    times.record(1, Difficulty::Normal, 95.0, TURN + 60_000);
    assert_eq!(shown(&times, &clears, TURN + 60_000), normal(95.0));
}

/// A room's Cursed Skulls bring their waves and bosses, and a wipe arms them again.
#[test]
fn a_rooms_cursed_skulls_bring_their_waves_and_a_wipe_arms_them_again() {
    use libretrv_world::skulls::Stage;
    use libretrv_world::{PlayerSeed, RespawnRefusal};

    let (mut t, world) = run(pads(false));
    let (quest_at, boss_at) = (at(&t, world, 0, QUEST), at(&t, world, 0, BOSS));
    let (corner, start0) = (at(&t, world, 0, [8, 1, 0]), at(&t, world, 0, START));
    let elsewhere = at(&t, world, 1, START);
    let cells = [QUEST, BOSS].map(|cell| block(&t, world, 0, cell).to_array());
    let granted_at = [QUEST, BOSS].map(|cell| rewards(&t, world, 0, cell));
    let carol = PlayerSeed::new(t.account("Carol"));
    let back = carol.clone();
    let Harness {
        store, registry, ..
    } = &mut t;
    let tier =
        |role| TierStats::of(libretrv_world::data::Data::builtin(), 7, role, None).max_health;
    let mobs = |kind: &str, rank, count| vec![(kind.to_owned(), tier(rank)); count];
    let wave = [
        mobs("shadow_drone", MobRole::Normal, 4),
        mobs("shadow_spider", MobRole::Normal, 2),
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
    let wave_of = |index, events: &[Outgoing]| {
        let mobs = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::MobSpawned(mob) => Some((mob.entity, false)),
            _ => None,
        });
        let mobs = mobs.collect();
        Stage::Wave { index, mobs }
    };
    let killed = |index, count, places| Stage::Killed {
        index,
        count,
        places,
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
    // Each quest named: the first skulls' by their floor type, the Dream Monster's not.
    let shown = |quest, at, name: Option<&String>, waves| WorldEvent::QuestShown {
        quest,
        at,
        name: name.cloned(),
        waves,
        titan: None,
    };
    let quest_waves = data.floor_types[0].waves().to_vec();
    let quest_name = Some(&data.floor_types[0].quest);
    let first_shown = shown(first_quest, cells[0], quest_name, quest_waves);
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
    let running = change(first_quest, quest, wave_of(0, &first));
    assert_eq!(quests(&first, 1), [running]);
    // A shot straight up from where one of them stands meets it alone: with it dead, the next look
    // brings no mini boss while the other five stand.
    let one = to(&first, 1).into_iter().find_map(|event| match event {
        WorldEvent::MobSpawned(mob) => Some(mob.position),
        _ => None,
    });
    let [x, y, z] = one.unwrap();
    stand_at(registry, 1, Position::new(x, y, z));
    let blow = flat_hit(100_000_000);
    let shot = Strike::Shot {
        origin: [x, y, z],
        direction: [0.0, 1.0, 0.0],
    };
    let struck = registry.strike(SessionId(1), shot, Some(&blow), start, &|_| true);
    assert_eq!(struck.unwrap().hits, 1);
    let mut now = start + tuning().dungeons.check;
    let looked = registry.tick(now);
    assert_eq!(born(&looked), [], "five stand");
    let one_died = change(first_quest, quest, killed(0, 6, vec![0]));
    assert_eq!(quests(&looked, 1), [one_died]);
    registry.join(store, world, SessionId(3), carol).unwrap();
    let carols = registry.show_mobs(SessionId(3), now).unwrap();
    assert_eq!(links(&carols, 3), [first_quest, last_quest]);
    let Stage::Wave {
        index,
        mobs: mut seen,
    } = wave_of(0, &first)
    else {
        unreachable!()
    };
    seen[0].1 = true;
    let running = change(first_quest, quest, Stage::Wave { index, mobs: seen });
    assert_eq!(quests(&carols, 3), [first_shown.clone(), running]);
    registry.leave(store, SessionId(3)).unwrap();
    registry.despawn_mobs(SessionId(1), now).unwrap();
    now += Duration::from_secs(1);
    let elites = mobs("shadow_knight", MobRole::MiniBoss, 2);
    let next = registry.tick(now);
    assert_eq!(born(&next), elites);
    let rest = change(first_quest, quest, killed(0, 6, (1..6).collect()));
    let second = change(first_quest, quest, wave_of(1, &next));
    assert_eq!(quests(&next, 1), [rest, second], "the quest's next wave");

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
    bob_strikes(registry, &mut now);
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
    assert_eq!(went, (Vec::new(), 1), "the totem goes, its quest stays");
    let dream = shown(
        last_quest,
        cells[1],
        None,
        vec![vec![data.dream_monster.clone()]],
    );
    let both = change(first_quest, quest, killed(1, 2, vec![0, 1]));
    let granted = Some(granted_at[0]);
    let ended = change(first_quest, quest, Stage::Ended { granted });
    assert_eq!(quests(&looked, 1), [both, ended, dream.clone()]);
    // Its end credits it to her, in the room, by its name and its chest's role.
    let credited = |events: &[Outgoing]| {
        let done = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::QuestCompleted { name, chest, .. } => Some((name, chest)),
            _ => None,
        });
        done.collect::<Vec<_>>()
    };
    let quest_done = (quest_name.cloned(), Some(ChestRole::QuestChest));
    assert_eq!(credited(&looked), [quest_done]);
    // Carol, who comes now, is shown the first quest ended and the second's.
    registry.join(store, world, SessionId(3), back).unwrap();
    let carols = registry.show_mobs(SessionId(3), now).unwrap();
    let late = change(first_quest, quest, Stage::Ended { granted: None });
    assert_eq!(quests(&carols, 3), [dream, first_shown, late]);
    registry.leave(store, SessionId(3)).unwrap();

    let last = registry.use_skulls(SessionId(1), None, now).unwrap();
    assert_eq!(born(&last), mobs("dream_monster", MobRole::MiniBoss, 1));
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
        (Prop::ShadowChest, granted_at[1])
    );
    // The room's clear ends the Dream Monster's quest, unnamed.
    assert_eq!(credited(&cleared), [(None, Some(ChestRole::ShadowChest))]);
}

/// A room's first skulls leave a dungeon chest at their rewards (the install's MaxHealth, FACT),
/// its last the shadow chest.
#[test]
fn a_rooms_first_skulls_leave_a_dungeon_chest_and_its_last_its_shadow_chest_where_their_rewards_are()
 {
    use libretrv_content::tables::{Gear, ItemCatalog, ItemDef, Prefab, Prefabs};
    use libretrv_content::tables::{item_type, prefab_key};
    use libretrv_world::skulls::Stage;

    // A quest's rewards lie one block −z of its totem's centre (OBSERVED, 3 of 3 official ends).
    assert_eq!(TowerData::builtin().rewards, [0.5, 0.0, -0.5]);
    let data = libretrv_world::data::Data::builtin();
    // The dungeon chest's 0x4E: 2 pieces for each player within 45 blocks (FACT, the install's).
    let loot = libretrv_content::tables::LootSpec {
        count: 2.0,
        floor: 0,
        reach: 45.0,
    };
    let chest = |prop, hits| Prefab {
        path: prefab_key(data.prop_prefab(prop)),
        stats: Some(vec![0.0, 0.0, hits]),
        loot: Some(loot),
        ..Prefab::default()
    };
    let (small, shadow) = (chest(Prop::QuestChest, 3.0), chest(Prop::ShadowChest, 10.0));
    let prefabs = [libretrv_world::mobs::firefly_bullet(), small, shadow];
    let gear = Gear {
        level_requirement: 0,
        upgrades: 0,
        level: 0,
        rolls: Vec::new(),
        effects: String::new(),
        bound: true,
    };
    let hat = ItemDef {
        item_type: item_type::HAT,
        gear: Some(gear),
        name_key: "$prefabs_loot_hat_zq_name".into(),
        equip: Some(libretrv_content::tables::Equip {
            slot_type: libretrv_content::tables::slot_type::HAT,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        ..ItemDef::new("equipment/zq_hat")
    };
    let content = Arc::unwrap_or_clone(crate::common::content())
        .with_items(ItemCatalog::from_items(vec![hat]))
        .with_prefabs(Prefabs::from_prefabs(prefabs));
    let (mut t, world) = run_with(pads(false), Arc::new(content));
    let [first, last] = [QUEST, BOSS].map(|cell| rewards(&t, world, 0, cell));
    let boss_at = at(&t, world, 0, BOSS);
    let [alice, bob] =
        [1, 2].map(|session| t.instance(world).player(SessionId(session)).unwrap().entity);
    let Harness { registry, .. } = &mut t;
    // The quests' ends and the props spawned, as session 1 is told: where, and a chest's hits.
    let told = |events: &[Outgoing]| {
        let told = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::QuestChanged {
                stage: Stage::Ended { granted },
                ..
            } => Some((None, granted, 0)),
            WorldEvent::PropSpawned {
                prop,
                position,
                health,
                ..
            } => Some((Some(prop), Some(position), health)),
            _ => None,
        });
        told.collect::<Vec<_>>()
    };
    // Each of a quest's waves taken away by an admin, the next looked at a second later.
    let waves = |registry: &mut Registry, now: &mut Instant, count| {
        registry.use_skulls(SessionId(1), None, *now).unwrap();
        let mut looked = Vec::new();
        for _ in 0..count {
            registry.despawn_mobs(SessionId(1), *now).unwrap();
            *now += Duration::from_secs(1);
            looked = registry.tick(*now);
        }
        looked
    };
    let mut now = Instant::now();
    registry.tick(now);

    let ended = waves(registry, &mut now, 2);
    let chest = (Some(Prop::QuestChest), Some(first), 3);
    assert_eq!(told(&ended), [(None, Some(first), 0), chest]);
    let [(chest, ..)] = props(&ended)[..] else {
        panic!("one chest");
    };
    // A shot of today's path through the boss skulls, started and their wave taken away, goes on
    // to the chest beyond them: a running totem takes no hits. Then two swings break the chest.
    let way = [boss_at.x - first[0], boss_at.z - first[2]];
    let unit = way.map(|part| part / way[0].hypot(way[1]));
    let from = Position::new(
        boss_at.x + unit[0] * 2.0,
        boss_at.y,
        boss_at.z + unit[1] * 2.0,
    );
    stand_at(registry, 1, from);
    registry.use_skulls(SessionId(1), None, now).unwrap();
    registry.despawn_mobs(SessionId(1), now).unwrap();
    let shot = Strike::Shot {
        origin: [from.x, from.y + 1.0, from.z],
        direction: [-unit[0], 0.0, -unit[1]],
    };
    let [x, y, z] = first;
    let (mut left, mut owners) = (Vec::new(), Vec::new());
    for strike in [
        shot,
        Strike::Swing { yaw: None },
        Strike::Swing { yaw: None },
    ] {
        now += Duration::from_millis(500);
        let struck = registry.strike(SessionId(1), strike, None, now, &|_| true);
        stand_at(registry, 1, Position::new(x + 0.5, y, z));
        for event in to(&struck.unwrap().events, 1) {
            match event {
                WorldEvent::PropHit {
                    entity,
                    health_after,
                    ..
                } if entity == chest => left.push(health_after),
                WorldEvent::LootSpawned(cube) => owners.push(cube.owner),
                _ => {}
            }
        }
    }
    // Alice, who broke it, and Bob, in the run and near, each get its two pieces.
    assert_eq!(
        (left, owners),
        (vec![2, 1, 0], vec![alice, alice, bob, bob])
    );

    // The boss skulls' quest, its wave taken away above, ends at the next look.
    now += Duration::from_secs(1);
    let cleared = registry.tick(now);
    let chest = (Some(Prop::ShadowChest), Some(last), 10);
    assert_eq!(told(&cleared)[..2], [(None, Some(last), 0), chest]);
}

/// A floor's Pinnacle skulls summon its Titan, whose death leaves the vault and clears the floor.
#[test]
fn a_floors_pinnacle_skulls_summon_its_titan_whose_death_leaves_the_vault_and_clears_the_floor() {
    use libretrv_content::tables::{FloorLevel, FloorSet};
    use libretrv_world::skulls::Stage;

    let data = TowerData::builtin();
    let tags = vec!["zqTower5".to_owned()];
    let level = FloorLevel {
        flux: 0,
        levels: [5, 5],
        world_tags: tags.clone(),
    };
    let set = FloorSet {
        boss: data.floors[0].set.clone(),
        name: "$zq_titan".into(),
        levels: vec![level; 3],
    };
    let tier =
        |level, role| TierStats::of(libretrv_world::data::Data::builtin(), level, role, None);
    // The run with `content`: Alice, beside the Pinnacle's boss spot once room 1 woke, wakes it
    // and, after `!spawn` filled the world where `full`, uses the Loot key there. What she is told
    // of both, the spot's cell and its rewards.
    let summon = |content, full: bool| {
        let pads = pads_with(false, false, data, RoomKind::Pinnacle(1)).0;
        let pads = pads.of_floor(1, Difficulty::Normal, data);
        let (mut t, world) = run_with(pads, Arc::new(content));
        let (spot, granted) = (block(&t, world, 1, BOSS), rewards(&t, world, 1, BOSS));
        let near = at(&t, world, 1, BOSS);
        let mut now = Instant::now();
        t.registry.tick(now);
        stand_at(&mut t.registry, 1, near);
        now += tuning().dungeons.check;
        let woke = to(&t.registry.tick(now), 1);
        let fae = crate::common::mob("fae", 50.0);
        let mut spawn = |count| t.registry.spawn_mobs(SessionId(1), fae.clone(), count, now);
        for count in [5, 1] {
            while full && spawn(count).is_ok() {}
        }
        let summoned = t.registry.use_skulls(SessionId(1), None, now).unwrap();
        (t, (woke, summoned), (spot.to_array(), granted), now)
    };
    let mut content = Arc::unwrap_or_clone(crate::common::content());
    content.floor_sets.sets.push(set);
    let (mut t, (woke, summoned), (spot, granted), now) = summon(content, false);
    let shown = woke.into_iter().find_map(|event| match event {
        WorldEvent::QuestShown { at, waves, .. } if at == spot => Some(waves),
        _ => None,
    });
    assert_eq!(shown, Some(vec![vec![data.floors[0].titan.clone()]]));
    let titan = to(&summoned, 1).into_iter().find_map(|event| match event {
        WorldEvent::MobSpawned(mob) => Some(mob),
        _ => None,
    });
    let titan = titan.unwrap();
    let numbers = &data.titan_stats;
    let tiers = libretrv_world::data::Data::builtin().mob_tiers();
    let boss = numbers.at(tiers, &data.floors[0].titan, 5).unwrap().health;
    let titan_born = (titan.kind.as_str(), titan.max_health, &titan.tags);
    assert_eq!(titan_born, ("spike_walker", boss, &tags));
    let [x, y, z] = titan.position;
    stand_at(&mut t.registry, 1, Position::new(x, y, z));
    let blow = flat_hit(100_000_000);
    let struck = t
        .registry
        .strike(SessionId(1), Strike::Ability, Some(&blow), now, &|_| true);
    assert_eq!(struck.unwrap().hits, 1);
    let cleared = to(&t.registry.tick(now + tuning().dungeons.check), 1);
    let ended = |event: &WorldEvent| match event {
        WorldEvent::QuestChanged { stage, .. } => {
            *stage
                == Stage::Ended {
                    granted: Some(granted),
                }
        }
        _ => false,
    };
    assert!(cleared.iter().any(ended));
    let vault = cleared.iter().find_map(|event| match event {
        WorldEvent::PropSpawned {
            prop: Prop::Vault,
            position,
            lock,
            ..
        } => Some((*position, lock.is_some())),
        _ => None,
    });
    assert_eq!(vault, Some((granted, true)));
    let floor = cleared.iter().find_map(|event| match event {
        WorldEvent::FloorCleared {
            floor, difficulty, ..
        } => Some((*floor, *difficulty)),
        _ => None,
    });
    assert_eq!(floor, Some((1, Difficulty::Normal)));

    let bare = || Arc::unwrap_or_clone(crate::common::content());
    let (_, (_, summoned), ..) = summon(bare(), false);
    let dream = (
        "dream_monster".to_owned(),
        tier(7, MobRole::Boss).max_health,
    );
    assert_eq!(born(&summoned), std::slice::from_ref(&dream));

    let (mut t, (_, summoned), _, now) = summon(bare(), true);
    assert!(summoned.is_empty(), "{summoned:?}");
    let now = now + tuning().dungeons.check;
    let looked = to(&t.registry.tick(now), 1);
    let cleared = |event: &WorldEvent| {
        matches!(
            event,
            WorldEvent::PropSpawned {
                prop: Prop::Vault,
                ..
            } | WorldEvent::FloorCleared { .. }
        )
    };
    assert!(!looked.iter().any(cleared), "{looked:?}");
    t.registry.despawn_mobs(SessionId(1), now).unwrap();
    let summoned = t.registry.use_skulls(SessionId(1), None, now).unwrap();
    assert_eq!(born(&summoned), [dream]);
}

/// A Titan's death tells its floor's clear in the run's seconds (OBSERVED 103-463 capture).
#[test]
fn a_titans_death_tells_its_floors_clear_in_the_runs_seconds() {
    use libretrv_content::tables::{FloorLevel, FloorSet};

    let data = TowerData::builtin();
    let level = FloorLevel {
        flux: 0,
        levels: [5, 5],
        world_tags: Vec::new(),
    };
    let mut content = Arc::unwrap_or_clone(crate::common::content());
    content.floor_sets.sets.push(FloorSet {
        boss: data.floors[0].set.clone(),
        name: "$zq_titan".into(),
        levels: vec![level; 3],
    });
    let pads = pads_with(false, false, data, RoomKind::Pinnacle(1)).0;
    let pads = pads.of_floor(1, Difficulty::Normal, data);
    let (mut t, world) = run_with(pads, Arc::new(content));
    let near = at(&t, world, 1, BOSS);
    let woke = Instant::now();
    t.registry.tick(woke);
    stand_at(&mut t.registry, 1, near);
    let start = woke + Duration::from_secs(2);
    t.registry.tick(start);
    let titan = summon(&mut t.registry, start).remove(0);
    let [x, y, z] = titan.position;
    stand_at(&mut t.registry, 1, Position::new(x, y, z));
    // A look at the dungeons, the next half a second away; then the blow.
    let killed = start + Duration::from_secs(3);
    t.registry.tick(killed);
    let blow = flat_hit(100_000_000);
    let struck = t
        .registry
        .strike(SessionId(1), Strike::Ability, Some(&blow), killed, &|_| {
            true
        });
    assert_eq!(struck.unwrap().hits, 1);
    let next = killed + libretrv_world::mobs::TICK;
    let cleared = WorldEvent::FloorCleared {
        floor: 1,
        difficulty: Difficulty::Normal,
        seconds: Some((next - start).as_secs_f32()),
        flawless: true,
    };
    let told = to(&t.registry.tick(next), 1);
    assert!(told.contains(&cleared), "{told:?}");
}

/// Floor 1's Pinnacle on Normal with the install's Spike Walker drawing only its Spikebots, Alice
/// beside its spot: the run, the spot, Alice's place and when; `None` without `TRV_INSTALL`.
fn spikebots_pinnacle() -> Option<(Harness, WorldId, BlockPos, Position, Instant)> {
    let Some(root) = std::env::var_os("TRV_INSTALL") else {
        eprintln!("TRV_INSTALL is not set: skipped");
        return None;
    };
    let install = libretrv_content::Install::open(root).expect("the install opens");
    let mut content = libretrv_world::WorldContent::from_install(&install, "en").unwrap();
    let data = TowerData::builtin();
    let kind = content.data.by_prefab(&data.floors[0].titan).unwrap();
    let walker = content.mob_kinds.get_mut(&kind).unwrap();
    let mut plan = (**walker.plan.as_ref().unwrap()).clone();
    for (index, sequence) in plan.sequences.iter_mut().enumerate() {
        sequence.weight *= u32::from(index == 5);
        sequence.condition = None;
    }
    walker.plan = Some(Arc::new(plan));
    let pads = pads_with(false, false, data, RoomKind::Pinnacle(1)).0;
    let pads = pads.of_floor(1, Difficulty::Normal, data);
    let (mut t, world) = run_with(pads, Arc::new(content));
    let (spot, near) = (block(&t, world, 1, BOSS), at(&t, world, 1, BOSS));
    let mut now = Instant::now();
    t.registry.tick(now);
    stand_at(&mut t.registry, 1, near);
    now += tuning().dungeons.check;
    t.registry.tick(now);
    Some((t, world, spot, near, now))
}

/// The mobs session 1's Loot key at its room's Cursed Skulls brings at `now`, as it is told.
fn summon(registry: &mut Registry, now: Instant) -> Vec<MobView> {
    let summoned = registry.use_skulls(SessionId(1), None, now).unwrap();
    let told = to(&summoned, 1).into_iter();
    let born = told.filter_map(|event| match event {
        WorldEvent::MobSpawned(mob) => Some(mob),
        _ => None,
    });
    born.collect()
}

/// A Pinnacle wipe after its last death takes its Titan and raises the dead at the room's arrival.
#[test]
fn a_pinnacle_wipe_after_its_last_death_takes_its_titan_and_raises_the_dead() {
    use libretrv_world::EntityId;
    use libretrv_world::mobs::TICK;
    use libretrv_world::skulls::{RAISE_AFTER, Stage};

    let Some((mut t, world, spot, near, mut now)) = spikebots_pinnacle() else {
        return;
    };
    let alice = t.instance(world).player(SessionId(1)).unwrap().entity;
    let arrival = t.instance(world).pads().unwrap().runs()[1].arrival;
    let arrival = Position::new(arrival[0], arrival[1], arrival[2]);
    let titan = summon(&mut t.registry, now).remove(0);
    let facing = f32::from((BOSS_TURNS + TURNS) & 3) * std::f32::consts::FRAC_PI_2;
    assert_eq!(
        (titan.position, titan.yaw),
        (stand(spot.to_array()), facing)
    );
    let far = [[8, 1, 8], [0, 1, 8]].map(|cell| at(&t, world, 1, cell));

    // Their mobs and Alice's death, tick by tick, until the tick that wipes.
    let (mut ours, mut died) = (vec![titan.entity], None);
    let (start, mut stood) = (now, None);
    let wiped = loop {
        assert!(now - start < Duration::from_secs(90), "no wipe");
        let corner = usize::from((now - start).as_secs() % 2 == 1);
        if died.is_none() && stood != Some(corner) {
            stood = Some(corner);
            stand_at(&mut t.registry, 1, far[corner]);
        }
        now += TICK;
        let events = to(&t.registry.tick(now), 1);
        let waits = events.iter().any(|event| {
            matches!(
                event,
                WorldEvent::QuestChanged {
                    stage: Stage::Waiting,
                    ..
                }
            )
        });
        if waits {
            break events;
        }
        for event in &events {
            match event {
                WorldEvent::MobSpawned(mob) if mob.owner == Some(titan.entity) => {
                    ours.push(mob.entity);
                }
                WorldEvent::PlayerDied { victim, raised, .. } if *victim == alice => {
                    assert!(raised, "a Pinnacle's death");
                    died = Some(now);
                }
                _ => {}
            }
        }
    };
    let after = now - died.expect("Alice died");
    let wipe_after = Duration::from_secs_f32(TowerData::builtin().wipe_after);
    assert!(
        after >= wipe_after && after < wipe_after + TICK,
        "{after:?}"
    );
    let removed: BTreeSet<EntityId> = (wiped.iter())
        .filter_map(|event| match event {
            WorldEvent::MobRemoved { mob, .. } => Some(*mob),
            _ => None,
        })
        .collect();
    let killed = |event: &WorldEvent| match event {
        WorldEvent::MobHit { mob, died, .. } => *died && ours.contains(mob),
        WorldEvent::ExperienceGained { .. } => true,
        _ => false,
    };
    assert!(ours.len() > 1, "{ours:?}");
    let gone = ours.iter().all(|entity| removed.contains(entity));
    assert!(gone && !wiped.iter().any(killed), "{wiped:?}");
    let taken = WorldEvent::PlayerTaken {
        entity: alice,
        spawn: arrival,
    };
    assert!(wiped.contains(&taken), "{wiped:?}");

    now += RAISE_AFTER;
    let raised = to(&t.registry.tick(now), 1);
    let health = t.registry.player_health(SessionId(1)).unwrap().max;
    let back = WorldEvent::PlayerRespawned {
        entity: alice,
        health,
        spawn: arrival,
        raised: true,
        tombstone: None,
    };
    assert!(raised.contains(&back), "{raised:?}");
    assert!(!t.registry.is_dead(SessionId(1)));
    stand_at(&mut t.registry, 1, near);
    let again = summon(&mut t.registry, now).remove(0);
    let anew = (again.position, again.yaw, again.max_health);
    assert_eq!(anew, (titan.position, titan.yaw, titan.max_health));
    assert_ne!(again.entity, titan.entity);
}

/// A Pinnacle's Titan takes its target at birth and uses at its first tick.
#[test]
fn a_pinnacles_titan_takes_its_target_at_birth_and_uses_at_its_first_tick() {
    let Some((mut t, world, _, _, now)) = spikebots_pinnacle() else {
        return;
    };
    let alice = t.instance(world).player(SessionId(1)).unwrap().entity;
    let born = to(&t.registry.use_skulls(SessionId(1), None, now).unwrap(), 1);
    let titan = born.iter().find_map(|event| match event {
        WorldEvent::MobSpawned(mob) => Some(mob.entity),
        _ => None,
    });
    let titan = titan.unwrap();
    let awoke = WorldEvent::MobAwoke {
        mob: titan,
        search: TowerData::builtin().floors[0].search,
        target: Some(alice),
    };
    assert!(born.contains(&awoke), "{born:?}");
    let first = to(&t.registry.tick(now + libretrv_world::mobs::TICK), 1);
    let at = |wanted: &dyn Fn(&WorldEvent) -> bool| first.iter().position(wanted);
    let activated = at(&|event| {
        *event
            == WorldEvent::MobActivated {
                mob: titan,
                fighting: true,
            }
    });
    let used = at(&|event| matches!(event, WorldEvent::MobAttack { mob, .. } if *mob == titan));
    assert!(activated.is_some() && activated < used, "{first:?}");
}

/// A Pinnacle's Titan and its Spikebots are born at its floor's level and tell it.
#[test]
fn a_pinnacles_titan_and_its_spikebots_are_born_at_its_floors_level_and_tell_it() {
    let Some((mut t, _, _, _, mut now)) = spikebots_pinnacle() else {
        return;
    };
    let content = Arc::clone(t.registry.content());
    let set = content.floor_sets.set(&TowerData::builtin().floors[0].set);
    let level = set.unwrap().levels[Difficulty::Normal as usize].levels[0];
    let titan = summon(&mut t.registry, now).remove(0);
    assert_eq!(titan.level.map(i64::from), Some(level));
    let start = now;
    let bot = loop {
        assert!(now - start < Duration::from_secs(30), "no Spikebots");
        now += libretrv_world::mobs::TICK;
        let told = to(&t.registry.tick(now), 1).into_iter();
        let mut born = told.filter_map(|event| match event {
            WorldEvent::MobSpawned(mob) if mob.owner == Some(titan.entity) => Some(mob),
            _ => None,
        });
        if let Some(bot) = born.next() {
            break bot;
        }
    };
    let level = u8::try_from(level).unwrap();
    let numbers = &TowerData::builtin().titan_stats;
    let bot_prefab = "npc/shadowtitan/spikewalker_minion_spikebot";
    let health = numbers.at(content.data.mob_tiers(), bot_prefab, level);
    let born = (bot.kind.as_str(), bot.level, bot.max_health);
    assert_eq!(born, ("spikebot", titan.level, health.unwrap().health));
}

/// An engine bullet starts the Cursed Skulls and passes a started totem.
#[test]
fn an_engine_bullet_starts_the_cursed_skulls_and_passes_a_started_totem() {
    use libretrv_content::tables::UseKind;
    use libretrv_content::tables::{AbilityUse, AbilityUses, Prefab, Prefabs, Projectile, Shooter};
    use libretrv_world::abilities::AbilityInput;
    use libretrv_world::ability_entities::ShotHit;
    use libretrv_world::skulls::Stage;

    const SHOOTER: &str = "abilities/test/shooter";
    let mut projectile = Projectile::default();
    (projectile.hit.hit.flat, projectile.hit.hit.damage_type) = (100, 0);
    let bullet = Prefab {
        path: "abilities/test/bullet".into(),
        components: vec![0x2E, 0xAE],
        projectile: Some(Box::new(projectile)),
        gravity: Some(0.0),
        ..Prefab::default()
    };
    let shooter = AbilityUse {
        path: SHOOTER.into(),
        components: vec![0xBA],
        kind: UseKind::Shooter(Shooter {
            speed: 30.0,
            life: 1.0,
            bullets: vec![bullet.path.clone()],
            ..Shooter::default()
        }),
        ..AbilityUse::default()
    };
    let prefabs = Prefabs::from_prefabs([libretrv_world::mobs::firefly_bullet(), totem(), bullet]);
    let uses = AbilityUses::from_uses([shooter]).with_readiness(&prefabs);
    let content = Arc::unwrap_or_clone(crate::common::content()).with_prefabs(prefabs);
    let (mut t, world) = run_with(pads(false), Arc::new(content.with_abilities(uses)));
    let [from, close, skulls, behind] =
        [[2, 1, 3], [2, 1, 4], QUEST, [2, 1, 8]].map(|cell| at(&t, world, 0, cell));
    let elsewhere = at(&t, world, 1, START);
    // Alice again, her bullets at their shooter's speed.
    let mut alice = libretrv_world::PlayerSeed::new(t.account("Alice"));
    alice.base_stats[27] = 1.0;
    let Harness {
        store, registry, ..
    } = &mut t;
    registry.leave(store, SessionId(1)).unwrap();
    registry.join(store, world, SessionId(1), alice).unwrap();
    let start = Instant::now();
    let later = |ms| start + Duration::from_millis(ms);
    let woke = registry.tick(start);
    let mut woke = props(&woke).into_iter();
    let totem = woke.find(|(_, prop, _)| *prop == Prop::Skulls).unwrap().0;
    registry.despawn_mobs(SessionId(1), start).unwrap();
    stand_at(registry, 1, from);
    let begin = AbilityInput::Begin {
        item: 77,
        counter: 1,
        path: SHOOTER.into(),
        hit: ShotHit::Full,
    };
    registry.ability_input(SessionId(1), begin, later(10));
    // A shot at `ms` from Alice's spot `from` at the totem, then the ticks of the next 160 ms:
    // what each tells her.
    let shoot = |registry: &mut Registry, from: Position, ms| {
        let shot = AbilityInput::Shot {
            counter: 1,
            origin: [from.x, from.y + 1.5, from.z],
            direction: [skulls.x - from.x, 0.0, skulls.z - from.z],
        };
        let fired = registry.ability_input(SessionId(1), shot, later(ms));
        let mut told = vec![to(&fired, 1)];
        told.extend((1..=4).map(|tick| to(&registry.tick(later(ms + tick * 40)), 1)));
        told
    };
    // The waves of the totem's quest that `told` begins.
    let waves = |told: &[WorldEvent]| {
        let waves = told.iter().filter_map(|event| match event {
            WorldEvent::QuestChanged {
                totem: changed,
                stage: Stage::Wave { index, mobs },
                ..
            } if *changed == totem => Some((*index, mobs.clone())),
            _ => None,
        });
        waves.collect::<Vec<_>>()
    };
    let born = |told: &[WorldEvent]| {
        let born = told.iter().filter_map(|event| match event {
            WorldEvent::MobSpawned(mob) => Some((mob.entity, false)),
            _ => None,
        });
        born.collect::<Vec<_>>()
    };
    // The index of the one of `told` that begins its first wave, its six mobs born in it; none of
    // `told` tells of a hit at the totem.
    let started = |told: Vec<Vec<WorldEvent>>| {
        let hit = |event: &WorldEvent| match event {
            WorldEvent::PropHit { entity: hit, .. }
            | WorldEvent::NothingDealt { target: hit, .. } => *hit == totem,
            _ => false,
        };
        assert!(!told.iter().flatten().any(hit), "{told:?}");
        let started = told.into_iter().enumerate();
        let mut started = started.filter(|(_, told)| !waves(told).is_empty());
        let (Some((index, started)), None) = (started.next(), started.next()) else {
            panic!("one tick begins it");
        };
        assert_eq!(waves(&started), [(0, born(&started))]);
        assert_eq!(born(&started).len(), 6);
        index
    };
    assert_eq!(started(shoot(registry, from, 20)), 1);

    registry.despawn_mobs(SessionId(1), later(220)).unwrap();
    // `!spawn`'s first offset puts it 3 blocks along x.
    let beside = Position::new(behind.x - 3.0, behind.y, behind.z);
    stand_at(registry, 1, beside);
    let fae = crate::common::mob("fae", 50.0);
    let fae = registry.spawn_mobs(SessionId(1), fae, 1, later(220));
    let fae = fae.unwrap().mobs[0].entity;
    stand_at(registry, 1, from);
    let passed = shoot(registry, from, 240).concat();
    let quest = |event: &&WorldEvent| matches!(event, WorldEvent::QuestChanged { .. });
    let met = |event: &&WorldEvent| matches!(event, WorldEvent::MobHit { mob, .. } if *mob == fae);
    let passed_by = (
        passed.iter().filter(quest).count(),
        passed.iter().filter(met).count(),
    );
    assert_eq!(passed_by, (0, 1), "{passed:?}");

    for session in [1, 2] {
        stand_at(registry, session, elsewhere);
    }
    let wiped = to(&registry.tick(later(500)), 1);
    let armed = |event: &WorldEvent| match event {
        WorldEvent::QuestChanged {
            totem: changed,
            stage,
            ..
        } => *changed == totem && *stage == Stage::Waiting,
        _ => false,
    };
    assert!(wiped.iter().any(armed), "{wiped:?}");
    stand_at(registry, 1, close);
    assert_eq!(started(shoot(registry, close, 520)), 0);
}

/// A part's barricades turn to air when its quest ends, and the other parts stand.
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
    // The room's kit stone stays stone, where an adventure dungeon's stands hard.
    let stone = block(&t, world, 0, [8, 0, 8]);
    let instance = t.registry.instance(world).unwrap();
    assert_eq!(instance.cell_at(stone, false).unwrap().kind, 3);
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

/// A Hard run's lone class deals half again and a pair a quarter more (WIKI ST).
#[test]
fn a_hard_runs_lone_class_deals_half_again_and_a_pair_a_quarter_more() {
    use libretrv_world::mobs::TICK;
    use libretrv_world::{MobAttack, PlayerSeed};

    let blow = flat_hit(400);
    // What Alice's, Bob's and Carol's shot each deals a mob of room 1 in a run of `pads`, then
    // what a mob's first hit and a firefly's deal Alice there, both of the tier of level 0.
    let dealt = |pads: Pads| {
        let (mut t, world) = run(pads);
        let (centre, away) = (at(&t, world, 0, [4, 1, 4]), at(&t, world, 1, START));
        let carol = PlayerSeed::new(t.account("Carol"));
        let class = |key| t.registry.content().classes.by_key(key).unwrap().id;
        let classes = [class("knight"), class("knight"), class("icemage")];
        let Harness {
            store, registry, ..
        } = &mut t;
        registry.join(store, world, SessionId(3), carol).unwrap();
        for (session, class) in (1..=3).zip(classes) {
            let switched = registry.switch_class(store, SessionId(session), class);
            switched.unwrap();
        }
        let now = Instant::now();
        let woke = to(&registry.tick(now), 1);
        let mob = woke.into_iter().find_map(|event| match event {
            WorldEvent::MobSpawned(mob) => Some(mob.position),
            _ => None,
        });
        let [x, y, z] = mob.unwrap();
        let shot = Strike::Shot {
            origin: [x, y, z],
            direction: [0.0, 1.0, 0.0],
        };
        let dealt = (1..=3).map(|session| {
            stand_at(registry, session, Position::new(x, y, z));
            let id = SessionId(session);
            let struck = registry.strike(id, shot.clone(), Some(&blow), now, &|_| true);
            let struck = to(&struck.unwrap().events, 1);
            let hit = struck.into_iter().find_map(|event| match event {
                WorldEvent::MobHit { amount, .. } => Some(amount),
                _ => None,
            });
            hit.unwrap()
        });
        let mut dealt: Vec<f64> = dealt.collect();
        // With the room's mobs gone and Bob and Carol in room 2, the two come beside Alice.
        registry.despawn_mobs(SessionId(1), now).unwrap();
        stand_at(registry, 1, centre);
        stand_at(registry, 2, away);
        stand_at(registry, 3, away);
        let tier = TierStats::of(
            libretrv_world::data::Data::builtin(),
            0,
            MobRole::Normal,
            None,
        );
        let ranged = MobAttack::Ranged(crate::common::firefly_attack());
        let mobs = [MobAttack::Melee, ranged].map(|attack| {
            let mut mob = crate::common::mob("zq_mob", tier.max_health).with_attack(attack);
            mob.stats = tier.stats;
            let spawned = registry.spawn_mobs(SessionId(1), mob, 1, now);
            spawned.unwrap().mobs[0].entity
        });
        let mut hits = [None; 2];
        let mut later = now;
        while hits.contains(&None) && later < now + Duration::from_secs(10) {
            later += TICK;
            for event in to(&registry.tick(later), 1) {
                if let WorldEvent::PlayerHurt {
                    attacker, amount, ..
                } = event
                    && let Some(mob) = mobs.iter().position(|&mob| mob == attacker)
                {
                    hits[mob].get_or_insert(amount);
                }
            }
        }
        dealt.extend(hits.map(Option::unwrap));
        dealt
    };
    let normal = pads(false).of_floor(3, Difficulty::Normal, TowerData::builtin());
    let (normal, hard) = (dealt(normal), dealt(pads(false)));
    let bonus = normal.iter().zip([1.25, 1.25, 1.5, 1.0, 1.0]);
    let expected: Vec<f64> = bonus.map(|(dealt, by)| dealt * by).collect();
    assert_eq!(hard, expected, "on Normal {normal:?}");
}

/// A member's key opens the floor's vault once and gives its loot item, whose seven pieces are
/// the member's class's to wear and each of a style; other keys are refused.
#[test]
fn a_members_key_opens_the_floors_vault_once_and_gives_its_loot_item() {
    use libretrv_content::tables::slot_type;
    use libretrv_content::tables::{Appearance, ClassGear, Equip, Gear, ItemCatalog, ItemDef};
    use libretrv_content::tables::{Prefab, Prefabs, appearance_type, item_rarity, item_type};
    use libretrv_world::inventory::ItemData;
    use libretrv_world::{EntityId, ItemStack, PlayerSeed};

    const KEY: &str = "item/key/zq_key";
    const CACHE: &str = "item/lootbox/shadow";
    let data = TowerData::builtin();
    let (loot, hard_key) = (&data.floors[2].loot[1], &data.keys[1]);
    let key = |path: &str| ItemDef {
        category: "Items".into(),
        channel: Some(2.0),
        ..ItemDef::new(path)
    };
    let gear = Gear {
        level_requirement: 0,
        upgrades: 0,
        level: 0,
        rolls: Vec::new(),
        effects: String::new(),
        bound: true,
    };
    // A hat, the knight's sword and the ice mage's staff, the hat and the sword each of one style.
    let piece = |path: &str, kind, slot| ItemDef {
        name_key: format!("$prefabs_loot_{}", path.replace('/', "_")),
        item_type: kind,
        equip: Some(Equip {
            slot_type: slot,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        gear: Some(gear.clone()),
        ..ItemDef::new(path)
    };
    let (hat, sword) = ("equipment/zq_hat", "equipment/zq_sword");
    let pieces = [
        piece(hat, item_type::HAT, slot_type::HAT),
        piece(sword, item_type::WEAPON_MELEE, slot_type::WEAPON),
        piece(
            "equipment/zq_staff",
            item_type::WEAPON_STAFF,
            slot_type::WEAPON,
        ),
    ];
    let style = |kind| Appearance {
        blueprint: format!("zq_{kind}.blueprint"),
        name_key: "$zq_style".into(),
        description_key: String::new(),
        appearance_type: kind,
        tags: Vec::new(),
        prefab: String::new(),
    };
    // Each a style of every rarity's group, which a piece that fell draws from.
    let rarities = &libretrv_world::data::Data::builtin()
        .loot()
        .gear
        .looks
        .rarities;
    let groups = |kind| {
        let groups = rarities
            .values()
            .map(|group| (group.clone(), vec![style(kind)]));
        groups.collect::<BTreeMap<String, Vec<Appearance>>>()
    };
    let styles = BTreeMap::from([
        (item_type::HAT, groups(appearance_type::HAT)),
        (
            item_type::WEAPON_MELEE,
            groups(appearance_type::WEAPON_MELEE),
        ),
    ]);
    let wears = |kind| ClassGear {
        item_types: vec![kind],
        ..ClassGear::default()
    };
    let class_gear = BTreeMap::from([
        ("knight".into(), wears(item_type::WEAPON_MELEE)),
        ("icemage".into(), wears(item_type::WEAPON_STAFF)),
    ]);
    let cache = ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(CACHE)
    };
    let normal_key = &data.keys[0];
    let items = [key(KEY), key(normal_key), key(hard_key), cache];
    let items = ItemCatalog::from_items(items.into_iter().chain(pieces).collect());
    let vault = Prefab {
        path: libretrv_world::data::Data::builtin()
            .prop_prefab(Prop::Vault)
            .into(),
        keys: vec![KEY.into()],
        ..Prefab::default()
    };
    // The install's loot item: its tag and its 0x4E f7 and f8 (FACT).
    let tagged = Prefab {
        path: loot.clone(),
        tags: vec!["shadowchest".into()],
        loot: Some(libretrv_content::tables::LootSpec {
            count: 7.0,
            floor: item_rarity::RELIC,
            reach: 0.0,
        }),
        ..Prefab::default()
    };
    let prefabs = [libretrv_world::mobs::firefly_bullet(), vault, tagged];
    let content = Arc::unwrap_or_clone(crate::common::content());
    let mut content = content
        .with_items(items)
        .with_class_gear(class_gear)
        .with_prefabs(Prefabs::from_prefabs(prefabs));
    content.style_groups = styles;
    let (mut t, world) = run_with(pads(false), Arc::new(content));
    let (near, vault_at) = (at(&t, world, 1, [2, 1, 4]), rewards(&t, world, 1, BOSS));
    let far = at(&t, world, 0, START);
    let carol = PlayerSeed::new(t.account("Carol"));
    let entity = |t: &Harness, session| t.instance(world).player(SessionId(session)).unwrap();
    let (alice, bob) = (entity(&t, 1).entity, entity(&t, 2).entity);
    let (alices_account, bobs_account) = (entity(&t, 1).account, entity(&t, 2).account);
    let knight = t.registry.content().classes.by_key("knight").unwrap().id;
    let Harness {
        store, registry, ..
    } = &mut t;
    registry.switch_class(store, SessionId(1), knight).unwrap();
    let held = |registry: &Registry, session, key: &str| -> EntityId {
        let held = registry.inventory(SessionId(session)).unwrap().items();
        let keys = held.filter(|(_, _, slot)| slot.item.prefab == key);
        keys.map(|(_, _, slot)| slot.item.id).max().unwrap()
    };
    let give = |registry: &mut Registry, store: &mut _, session, key: &str| -> EntityId {
        let account = registry
            .instance(world)
            .unwrap()
            .player(SessionId(session))
            .unwrap();
        let stack = [ItemStack::new(key, 1)];
        registry
            .grant_items(store, account.account, &stack, &[])
            .unwrap();
        held(registry, session, key)
    };
    let count_of = |registry: &Registry, session, key| {
        let inventory = registry.inventory(SessionId(session));
        inventory.unwrap().count_of(key)
    };
    let locks = |events: &[Outgoing]| -> Vec<libretrv_world::locks::Lock> {
        let changed = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::LockChanged { lock, .. } => Some(lock),
            _ => None,
        });
        changed.collect()
    };

    let start = Instant::now();
    registry.tick(start);
    let (_, now) = run_skulls(registry, start);
    stand_at(registry, 1, near);
    stand_at(registry, 2, near);
    registry.tick(now + Duration::from_secs(1));
    let (cleared, now) = run_skulls(registry, now + Duration::from_secs(1));
    let vault = to(&cleared, 2).into_iter().find_map(|event| match event {
        WorldEvent::PropSpawned {
            prop: Prop::Vault,
            position,
            lock,
            ..
        } => Some((position, lock?)),
        _ => None,
    });
    let (position, lock) = vault.unwrap();
    assert_eq!(position, vault_at);
    assert_eq!(lock.keys, [KEY, hard_key]);
    assert_eq!((&lock.loot, &lock.sign), (loot, &data.signs[1]));
    assert_eq!(
        (lock.reserved, lock.opening, lock.opened),
        (vec![alice, bob], vec![], vec![])
    );

    // The vault's cache joins the one she holds, leaving the key's slot empty.
    give(registry, store, 1, CACHE);
    let alices = give(registry, store, 1, KEY);
    stand_at(registry, 1, far);
    assert!(
        !registry.use_key(SessionId(1), alices, 1, now),
        "out of reach"
    );
    stand_at(registry, 1, near);
    assert!(registry.use_key(SessionId(1), alices, 1, now));
    assert!(
        !registry.use_key(SessionId(1), alices, 1, now),
        "she is opening it"
    );
    assert_eq!(locks(&registry.tick(now + Duration::from_millis(50))), []);
    let shown = locks(&registry.tick(now + Duration::from_millis(100)));
    assert_eq!(shown[0].opening, [(alice, now)]);
    assert_eq!(count_of(registry, 1, KEY), 1, "the key goes at the end");
    let through = registry.tick(now + Duration::from_millis(2000));
    let lock = &locks(&through)[0];
    assert_eq!((&lock.reserved, &lock.opened), (&vec![bob], &vec![alice]));
    assert!(lock.opening.is_empty());
    assert_eq!(count_of(registry, 1, KEY), 0);
    registry.flush_all(store).unwrap();
    let stored = store.items().load(alices_account).unwrap();
    let kept = stored.iter().any(|row| row.prefab == KEY);
    assert!(!kept, "nor in the store");
    let (mut item, mut souls) = (None, None);
    let (mut shadow, mut caches) = (0, 0);
    for event in to(&through, 1) {
        match event {
            WorldEvent::LootItemSpawned {
                prefab,
                owner,
                position,
                ..
            } => item = Some((prefab, owner, position)),
            WorldEvent::VaultOpened {
                floor,
                difficulty,
                souls: told,
                souls_per_week,
                at,
            } => souls = Some((floor, difficulty, told, souls_per_week, at)),
            WorldEvent::LootSpawned(cube) if cube.owner == alice => {
                let ItemData::Gear(gear) = cube.data else {
                    panic!("no rolled piece: {}", cube.prefab);
                };
                // Hers to wear, a knight's, and of a style.
                assert!(
                    [hat, sword].contains(&cube.prefab.as_str()),
                    "{}",
                    cube.prefab
                );
                assert!(gear.look.is_some(), "{} has no look", cube.prefab);
                let shadow_tiers = item_rarity::SHADOW1..=item_rarity::SHADOW2;
                shadow += usize::from(shadow_tiers.contains(&gear.rarity));
            }
            WorldEvent::LootCollected(cube) if cube.prefab == CACHE => caches += cube.count,
            _ => {}
        }
    }
    assert_eq!(item, Some((loot.clone(), alice, vault_at)));
    assert_eq!((shadow, caches), (7, 1), "its loot item's seven pieces");
    let titan_souls = vec![ItemStack::new("item/crafting/titansoul", 3)];
    let per_week = TowerData::builtin().souls_per_week;
    let floor = (3, Difficulty::Hard, titan_souls, per_week, vault_at);
    assert_eq!(souls, Some(floor));
    let bobs = to(&through, 2).into_iter();
    let bobs = bobs.filter(|event| matches!(event, WorldEvent::VaultOpened { .. }));
    assert_eq!(bobs.count(), 0, "her souls are hers");

    let later = now + Duration::from_secs(3);
    let again = give(registry, store, 1, KEY);
    assert!(
        !registry.use_key(SessionId(1), again, 2, later),
        "once a member"
    );
    registry.join(store, world, SessionId(3), carol).unwrap();
    stand_at(registry, 3, near);
    let carols = give(registry, store, 3, KEY);
    assert!(
        !registry.use_key(SessionId(3), carols, 3, later),
        "no member"
    );

    let normal = give(registry, store, 2, normal_key);
    assert!(
        !registry.use_key(SessionId(2), normal, 3, later),
        "the Normal key"
    );
    let bobs = give(registry, store, 2, hard_key);
    assert!(registry.use_key(SessionId(2), bobs, 4, later));
    let shown = locks(&registry.tick(later + Duration::from_millis(100)));
    assert_eq!(shown[0].opening, [(bob, later)]);
    let ended = later + Duration::from_secs(1);
    assert!(registry.end_key(SessionId(2), 4, ended));
    let lock = &locks(&registry.tick(ended))[0];
    assert_eq!((&lock.reserved, &lock.opening), (&vec![bob], &vec![]));
    assert_eq!(count_of(registry, 2, hard_key), 1, "he keeps it");
    registry.leave(store, SessionId(2)).unwrap();
    let back = PlayerSeed::new(bobs_account);
    registry.join(store, world, SessionId(4), back).unwrap();
    stand_at(registry, 4, near);
    let bobs = held(registry, 4, hard_key);
    assert!(registry.use_key(SessionId(4), bobs, 5, ended));
    let lock = &locks(&registry.tick(ended + Duration::from_secs(2)))[0];
    let back = registry
        .instance(world)
        .unwrap()
        .player(SessionId(4))
        .unwrap();
    assert_eq!(
        (&lock.reserved, &lock.opened),
        (&vec![], &vec![alice, back.entity])
    );
}

/// A Hard run's mini bosses and Dream Monster drop its key fragments for the room's players.
#[test]
fn a_hard_runs_mini_bosses_and_dream_monster_drop_its_key_fragments_for_the_room() {
    use libretrv_content::tables::{ItemCatalog, ItemDef, Recipe, RecipeBook, RecipeItem};
    use libretrv_world::PlayerSeed;
    use libretrv_world::tower::Fragments;

    const FRAGMENT: &str = "item/crafting/zq_fragment";
    const NORMAL_FRAGMENT: &str = "item/crafting/zq_normal_fragment";
    let fragment = |path: &str| ItemDef {
        category: "Crafting".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let items = vec![fragment(FRAGMENT), fragment(NORMAL_FRAGMENT)];
    let content = Arc::unwrap_or_clone(crate::common::content());
    let content = content.with_items(ItemCatalog::from_items(items));
    let data = TowerData {
        fragments: Fragments {
            chance: 100.0,
            counts: [2, 2],
        },
        ..TowerData::builtin().clone()
    };
    let row = |prefab: &str| RecipeItem {
        prefab: prefab.into(),
        count: 1,
        ..RecipeItem::default()
    };
    let recipe = |key: &str, fragment: &str| Recipe {
        id: format!("recipe_{key}"),
        inputs: vec![row(fragment)],
        results: vec![row(key)],
        ..Recipe::default()
    };
    let recipes = [(&data.keys[0], NORMAL_FRAGMENT), (&data.keys[1], FRAGMENT)];
    let recipes = RecipeBook::from_recipes(recipes.map(|(key, fragment)| recipe(key, fragment)));
    let data = data.with_recipes(&recipes);
    let (mut t, world) = run_with(pads_of(false, &data), Arc::new(content));
    let (quest_at, boss_at) = (at(&t, world, 0, QUEST), at(&t, world, 0, BOSS));
    let (elsewhere, carol) = (at(&t, world, 1, START), PlayerSeed::new(t.account("Carol")));
    let Harness {
        store, registry, ..
    } = &mut t;
    registry.join(store, world, SessionId(3), carol).unwrap();
    stand_at(registry, 3, elsewhere);
    let held = |registry: &Registry, session| {
        registry
            .inventory(SessionId(session))
            .unwrap()
            .count_of(FRAGMENT)
    };
    let held = |registry: &Registry| [1, 2, 3].map(|session| held(registry, session));
    let blow = flat_hit(100_000_000);
    // Beside `spot`, Alice's blow kills the wave there before the dungeons' next look.
    let kill = |registry: &mut Registry, spot, now: &mut Instant| {
        stand_at(registry, 1, spot);
        let struck = registry.strike(SessionId(1), Strike::Ability, Some(&blow), *now, &|_| true);
        *now += tuning().dungeons.check;
        registry.tick(*now);
        struck.unwrap().hits
    };

    let mut now = Instant::now();
    registry.tick(now);
    // The room's own mobs away, out of the blow's reach.
    registry.despawn_mobs(SessionId(1), now).unwrap();
    stand_at(registry, 1, quest_at);
    assert!(registry.use_skulls(SessionId(1), None, now).is_some());
    assert_eq!(kill(registry, quest_at, &mut now), 6);
    assert_eq!(held(registry), [0, 0, 0], "the six give nothing");
    assert_eq!(kill(registry, quest_at, &mut now), 2);
    assert_eq!(held(registry), [4, 4, 0]);
    stand_at(registry, 1, boss_at);
    assert!(registry.use_skulls(SessionId(1), None, now).is_some());
    assert_eq!(kill(registry, boss_at, &mut now), 1);
    assert_eq!(held(registry), [6, 6, 0]);
    let normal = registry.inventory(SessionId(1)).unwrap();
    assert_eq!(normal.count_of(NORMAL_FRAGMENT), 0);
}
