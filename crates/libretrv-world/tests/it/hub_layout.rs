//! The default hub's layout: its spawn on the official hub's spawn point, its plaza and protected
//! centre around it (`provisional::HUB_SPAWN_COLUMN`, docs/research/s1-gameplay-messages.md
//! section 3.4). The other tests use the origin layout of `common::flat_worlds`.

use libretrv_store::Store;
use libretrv_world::{
    BlockPos, FlatWorlds, PlayerSeed, Position, Registry, SessionId, WorldEvent, provisional,
};

use crate::common::{RED, admin, content, ids, options};

#[test]
fn the_default_hub_spawns_players_where_the_official_one_does() {
    let mut store = Store::open_in_memory().unwrap();
    let content = content();
    let factory = FlatWorlds::new(&content.blocks).unwrap();
    let mut registry = Registry::new(content, Box::new(factory), options(), ids());
    let hub = registry.ensure_hub(&mut store).unwrap();
    assert_eq!(
        registry.instance(hub).unwrap().spawn(),
        Position::new(63.5, 85.0, 64.5)
    );

    // The protected centre is the plaza around the spawn.
    let areas = store.worlds().protected_areas(hub).unwrap();
    let (min, max) = provisional::HUB_PROTECTED_CENTRE;
    assert_eq!((areas[0].bounds.min(), areas[0].bounds.max()), (min, max));
    let account = store
        .accounts()
        .allow(admin(), "test-glyph-0001", Some("Lander"))
        .unwrap()
        .id;
    let events = registry
        .join_hub(&mut store, SessionId(1), PlayerSeed::new(account))
        .unwrap();
    let landed = events.iter().find_map(|outgoing| match &outgoing.event {
        WorldEvent::Joined { position, .. } => Some(*position),
        _ => None,
    });
    assert_eq!(landed, Some(Position::new(63.5, 85.0, 64.5)));
    let on_the_plaza = BlockPos::new(63, provisional::HUB_SURFACE_Y + 1, 64);
    assert!(
        registry
            .edit_block(SessionId(1), on_the_plaza, RED)
            .is_err(),
        "the plaza is protected"
    );
    let outside = BlockPos::new(63, provisional::HUB_SURFACE_Y + 1, 100);
    assert!(registry.edit_block(SessionId(1), outside, RED).is_ok());
}
