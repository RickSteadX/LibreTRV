//! The Shadow Tower's data on the user's install and, when `TROVEPS_DUNGEONS` names the owner's
//! kits, floors planned from them. Names and counts only: nothing of the kits is printed or kept.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use trove_content::dungeon::{KitLimits, load_kits, load_rooted};
use trove_content::tables::FloorSets;
use trove_world::dungeons::{FilePieces, Kits, Spot};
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
    // Every floor's Pinnacle assembles.
    for floor in 1..=data.floors.len() {
        let plan = TowerPlan::of(&tower, floor, Difficulty::Normal, 1).unwrap();
        let pinnacle = plan.rooms.last().unwrap();
        assert_eq!(pinnacle.kit.name, data.floors[floor - 1].pinnacle.kit);
    }
}
