//! Fishing on the install's own content (the fishing rig fix): a cast of the Basic Fishing Pole
//! into water floats its bobber. The engine flies the pole's projectile, its impact is the pole's
//! explosion and the explosion's ask bears the bobber, so all three must be among the prefabs the
//! world loads from the install, as no class ability reaches them.

use std::sync::Arc;
use std::time::{Duration, Instant};

use trove_store::Store;
use trove_world::fishing::FishInput;
use trove_world::mobs::TICK;
use trove_world::{Block, BlockPos, Position, Rotation, SessionId, WorldContent, WorldEvent};

use crate::common::*;

const POLE: &str = "collections/fishing/basic_pole";

#[test]
fn a_cast_of_the_basic_pole_into_water_floats_its_bobber_on_the_installs_content() {
    let Some(root) = install_root() else {
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = Arc::new(WorldContent::from_install(&install, "en").expect("the content"));
    let pole = content
        .fishing
        .pole(POLE)
        .expect("the Basic Fishing Pole")
        .clone();
    let factory = Box::new(flat_worlds(&content.blocks));
    let store = Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), factory);
    let alice = t.account("Alice");
    t.join(1, alice);
    t.registry.client_loaded(SessionId(1)).unwrap();
    // A pond in the ground's top layer ahead of Alice, east of the protected plaza.
    let water = content.blocks.palette_block(19, 0, 0).expect("water");
    for x in 27..36 {
        for z in -3..=3 {
            let pos = BlockPos::new(x, SURFACE, z);
            t.edit(1, pos, Block::Palette(water)).unwrap();
        }
    }
    let stand = Position::new(25.5, (SURFACE + 1) as f32, 0.5);
    let moved = t
        .registry
        .move_player(SessionId(1), stand, Rotation::default(), [0.0; 3]);
    moved.unwrap();

    let mut now = Instant::now();
    let begin = FishInput::Begin {
        item: 1,
        counter: 7,
        pole: POLE.into(),
        owned: vec![POLE.into()],
    };
    let mut told = Vec::new();
    for input in [
        begin,
        FishInput::Casting(true),
        FishInput::Aim([1.0, -1.0, 0.0]),
    ] {
        told.extend(t.registry.fish(SessionId(1), input, now));
    }
    let until = now + Duration::from_secs(2);
    while now < until {
        now += TICK;
        told.extend(t.registry.tick(now));
    }
    let told = to(&told, 1);
    assert!(
        !told
            .iter()
            .any(|event| matches!(event, WorldEvent::FishingCancelled { .. })),
        "the cast was reset: {told:?}"
    );
    let lure = told.iter().find_map(|event| match event {
        WorldEvent::LureSpawned { lure, .. } => Some(*lure),
        _ => None,
    });
    let lure = lure.expect("SpawnedLure: a bobber floats");
    let born: Vec<(trove_world::EntityId, &str)> = (told.iter())
        .filter_map(|event| match event {
            WorldEvent::AbilityEntitySpawned(view) => Some((view.entity, view.prefab.as_str())),
            _ => None,
        })
        .collect();
    let prefabs: Vec<&str> = born.iter().map(|&(_, prefab)| prefab).collect();
    let chain = [&pole.projectile, &pole.explosion, &pole.bobber].map(String::as_str);
    assert_eq!(prefabs, chain, "the cast's three spawns");
    assert_eq!(born[2].0, lure, "SpawnedLure names the bobber");
}
