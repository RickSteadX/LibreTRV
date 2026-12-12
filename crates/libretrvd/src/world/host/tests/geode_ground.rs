//! The Geode caves' host tests of G3 (plan §1.1): a cave's world opens through the factory's cave
//! line on its kits (G0's fixture archive), its blocks the ground's, its tiers and sites its own.

use std::collections::BTreeMap;

use libretrv_store::NewWorld;
use libretrv_world::geode::ground::{CaveKits, fixture};
use libretrv_world::geode::tiers::tier_at;

use super::*;

#[test]
fn a_cave_opens_on_its_kits_with_its_rooms_tiers_and_sites() {
    let dir = tempfile::tempdir().unwrap();
    fixture::write_archive(dir.path()).unwrap();
    let stamps: BTreeMap<String, Arc<Blueprint>> = (fixture::airlocks().into_iter())
        .map(|(name, file)| (name, Arc::new(file)))
        .collect();
    let kits = CaveKits::read(dir.path(), &|name| stamps.get(name).cloned()).unwrap();
    let grounds = AdventureGrounds {
        cave_kits: Some(Arc::new(kits)),
        ..AdventureGrounds::blank()
    };
    let mut f = Fixture::start_with_grounds(
        None,
        synthetic(),
        None,
        FIRST_ID,
        tables::placeholder(),
        grounds,
    );
    let new = NewWorld {
        seed: Some(5),
        ..NewWorld::new("geode_cave_a-1", WorldKind::GeodeCave)
    };
    let id = f.store.worlds().create(Actor::server(), &new).unwrap().id;
    f.host.registry.load(&mut f.store, id).unwrap();
    let instance = f.host.registry().instance(id).unwrap();
    let cave = instance.geode().unwrap();
    // The entrance's floor under the arrival, its air above (the fixture's floor at y 24).
    let floor = 3 * 64 + fixture::FLOOR_Y;
    assert!(!instance.block_at(BlockPos::new(32, floor, 31)).is_air());
    assert!(instance.block_at(BlockPos::new(32, floor + 1, 31)).is_air());
    let main: Vec<_> = (cave.sites.rooms.iter())
        .filter(|room| room.role == "main")
        .collect();
    assert!(main.len() >= 5 * 15 - 1, "{} main rooms", main.len());
    for room in main.iter().step_by(7) {
        let centre = [0, 1, 2].map(|a| (room.slot[a] * 64 + 32) as f32);
        assert_eq!(tier_at(instance, centre), Some(room.tier));
    }
    // The spawner sites stand in the cave's air, never a block.
    assert!(!cave.sites.spawners.is_empty());
    for site in cave.sites.spawners.iter().step_by(97) {
        let [x, y, z] = site.pos.map(|v| v.floor() as i32);
        assert!(
            instance.block_at(BlockPos::new(x, y, z)).is_air(),
            "{site:?}"
        );
    }
}
