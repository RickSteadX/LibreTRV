//! The adventure worlds of a tier (docs/worlds-plan.md step W3): one per tier, made on first need
//! and kept, made anew only by an admin; and, against the user's install, the names and assets the
//! built-in recipes take.

use std::sync::{Arc, Mutex};

use trove_content::Install;
use trove_store::{Store, WorldKind};
use trove_world::worlds::{Biome, RECIPE_VERSION, Recipe, START_OBJECTIVE, TierWorld, ZoneLevel};
use trove_world::{PlayerSeed, RegistryOptions, SessionId, WorldError, WorldFactory, WorldSpec};

use crate::common::*;

/// A harness whose factory records the tier of every world it sets up.
fn recording(
    store: Store,
    options: RegistryOptions,
) -> (Harness, Arc<Mutex<Vec<Option<TierWorld>>>>) {
    let content = content();
    let flat = flat_worlds(&content.blocks);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        log.lock().unwrap().push(spec.tier);
        flat.setup(spec)
    });
    (
        Harness::with_options(store, content, factory, options),
        seen,
    )
}

#[test]
fn the_world_of_a_tier_is_made_once_and_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("troved.db");
    let options = RegistryOptions {
        world_seed: 0x5eed,
        ..options()
    };
    let novice = ZoneLevel::NOVICE;
    let expected = TierWorld::new(novice, TierWorld::seed_for(0x5eed, novice));
    let world = {
        let (mut t, seen) = recording(Store::open(&path).unwrap(), options.clone());
        let world = t.registry.tier_world(&mut t.store, novice).unwrap();
        let row = t.store.worlds().get(world).unwrap().unwrap();
        assert_eq!(row.name, "novice");
        assert_eq!(row.kind, WorldKind::Adventure);
        assert_eq!((row.tier, row.recipe), (Some(0), Some(RECIPE_VERSION)));
        assert_eq!(TierWorld::of_row(&row), Some(expected));
        assert!(t.registry.instance(world).is_some(), "loaded");
        assert!(seen.lock().unwrap().contains(&Some(expected)));
        // The same world the next time, and another for another tier.
        assert_eq!(t.registry.tier_world(&mut t.store, novice).unwrap(), world);
        let uber = t
            .registry
            .tier_world(&mut t.store, ZoneLevel::new(4).unwrap())
            .unwrap();
        assert_ne!(uber, world);
        assert_eq!(t.store.worlds().get(uber).unwrap().unwrap().name, "uber-1");
        let creates = t
            .store
            .audit()
            .tail(usize::MAX, Some("world.create"))
            .unwrap()
            .into_iter()
            .filter(|row| {
                row.note
                    .as_deref()
                    .is_some_and(|note| note.contains("of tier"))
            })
            .count();
        assert_eq!(creates, 2, "made once each, by the server");
        world
    };
    // After a restart, the same world with the same seed, whatever the base seed is now.
    let (mut t, seen) = recording(
        Store::open(&path).unwrap(),
        RegistryOptions {
            world_seed: 1,
            ..options
        },
    );
    assert_eq!(t.registry.tier_world(&mut t.store, novice).unwrap(), world);
    assert!(seen.lock().unwrap().contains(&Some(expected)));
}

#[test]
fn only_an_admin_makes_a_world_of_a_tier_anew_and_not_with_players_in_it() {
    let (mut t, seen) = recording(Store::open_in_memory().unwrap(), options());
    let tier = ZoneLevel::new(2).unwrap();
    let world = t.registry.tier_world(&mut t.store, tier).unwrap();
    assert!(matches!(
        t.registry
            .admin_regenerate(&mut t.store, server(), world, 9),
        Err(WorldError::AdminRequired {
            action: "world.regenerate",
            ..
        })
    ));
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    assert!(matches!(
        t.registry.admin_regenerate(&mut t.store, admin(), world, 9),
        Err(WorldError::WorldBusy { players: 1, .. })
    ));
    t.registry.leave(&mut t.store, SessionId(1)).unwrap();

    let outcome = t
        .registry
        .admin_regenerate(&mut t.store, admin(), world, 9)
        .unwrap();
    assert_eq!((outcome.removed_chunks, outcome.removed_objects), (0, 0));
    assert!(t.registry.instance(world).is_none(), "unloaded");
    let row = t.store.worlds().get(world).unwrap().unwrap();
    assert_eq!(TierWorld::of_row(&row), Some(TierWorld::new(tier, 9)));
    // The next need loads it from the new seed.
    assert_eq!(t.registry.tier_world(&mut t.store, tier).unwrap(), world);
    assert_eq!(
        seen.lock().unwrap().last(),
        Some(&Some(TierWorld::new(tier, 9)))
    );
    // The hub is no adventure world to make anew.
    assert!(matches!(
        t.registry.admin_regenerate(&mut t.store, admin(), t.hub, 9),
        Err(WorldError::InvalidConfig(_))
    ));
}

#[test]
fn the_recipes_take_names_and_assets_the_install_has() {
    let Some(root) = install_root() else { return };
    let install = Install::open(root).expect("the install opens");
    let names = install
        .read("languages/en/objective.binfab")
        .expect("the English zone names");
    let has_key = |key: &str| {
        names
            .windows(key.len())
            .any(|window| window == key.as_bytes())
    };
    let has_prefab = |path: &str| install.entry(&format!("{path}.binfab")).is_some();
    assert!(has_key(START_OBJECTIVE), "{START_OBJECTIVE}");
    for biome in Biome::ALL {
        assert!(has_key(biome.objective()), "{biome}: {}", biome.objective());
        assert!(
            has_prefab(biome.lighting()),
            "{biome}: {}",
            biome.lighting()
        );
        if let Some(weather) = biome.weather() {
            assert!(has_prefab(weather), "{biome}: {weather}");
        }
    }
    // And every zone of every built-in recipe.
    for tier in ZoneLevel::all() {
        for zone in Recipe::newest(tier).zones {
            assert!(has_key(zone.name), "{tier}: {}", zone.name);
            assert!(has_prefab(zone.lighting()), "{tier}: {}", zone.lighting());
        }
    }
}

#[test]
fn the_ground_takes_the_installs_natural_blocks() {
    let Some(root) = install_root() else { return };
    let install = Install::open(root).expect("the install opens");
    let items = trove_content::tables::load_placeable_items(&install).expect("the block items");
    // Every material of the install's natural blocks, by kind and material value.
    let natural: Vec<(i64, i64)> = items
        .items
        .iter()
        .filter(|item| item.path.starts_with("placeable/block/natural/"))
        .map(|item| (item.material.block_type, item.material.value))
        .collect();
    let has = |cell: trove_content::kiwi::Cell| {
        natural.contains(&(i64::from(cell.kind), i64::from(cell.data)))
    };
    for biome in Biome::ALL {
        let ground = biome.ground();
        for cell in [ground.surface, ground.soil, ground.stone]
            .into_iter()
            .chain(ground.sub.map(|sub| sub.surface))
        {
            assert!(has(cell), "{biome}: kind {} value {}", cell.kind, cell.data);
        }
    }
    assert!(has(trove_world::adventure::SAND));
}
