//! The adventure worlds of a tier: one per tier, made on first need
//! and kept, made anew only by an admin, or by a visit once it has expired (`world_lifetime`);
//! and, against the user's install, the names and assets the built-in recipes take.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use libretrv_content::Install;
use libretrv_store::{Store, WorldKind};
use libretrv_world::worlds::{
    Biome, BiomeGen, RECIPE_VERSION, Recipe, START_OBJECTIVE, TierRefusal, TierWorld, ZoneLevel,
};
use libretrv_world::{PlayerSeed, RegistryOptions, SessionId, WorldError, WorldFactory, WorldSpec};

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
    let path = dir.path().join("trvd.db");
    let options = RegistryOptions {
        world_seed: 0x5eed,
        ..options()
    };
    let novice = ZoneLevel::NOVICE;
    // The seed is the caller's (trvd draws one); the base seed does not count.
    let expected = TierWorld::new(novice, TierWorld::seed_for(0, novice));
    let world = {
        let (mut t, seen) = recording(Store::open(&path).unwrap(), options.clone());
        let world = t.registry.fixed_tier_world(&mut t.store, novice).unwrap();
        let row = t.store.worlds().get(world).unwrap().unwrap();
        assert_eq!(row.name, "novice");
        assert_eq!(row.kind, WorldKind::Adventure);
        assert_eq!((row.tier, row.recipe), (Some(0), Some(RECIPE_VERSION)));
        assert_eq!(TierWorld::of_row(&row), Some(expected));
        assert!(t.registry.instance(world).is_some(), "loaded");
        assert!(seen.lock().unwrap().contains(&Some(expected)));
        // The same world the next time, and another for another tier.
        assert_eq!(
            t.registry.fixed_tier_world(&mut t.store, novice).unwrap(),
            world
        );
        let uber = t
            .registry
            .fixed_tier_world(&mut t.store, ZoneLevel::new(4).unwrap())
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
    assert_eq!(
        t.registry.fixed_tier_world(&mut t.store, novice).unwrap(),
        world
    );
    assert!(seen.lock().unwrap().contains(&Some(expected)));
}

/// A hub that renewals named "hub-2-2-2" takes the plain name back at startup while it is live,
/// audited; an expired one keeps its name, and the hub made at that start to take over gets the
/// plain one.
#[test]
fn a_numbered_hub_takes_the_plain_name_back_at_startup() {
    const LIFETIME: i64 = 2 * 60 * 60;
    let start = |name: &str, age: i64| {
        let mut store = Store::open_in_memory().unwrap();
        let spec = libretrv_store::NewWorld::new(name, WorldKind::Hub);
        let hub = store.worlds().create(server(), &spec).unwrap();
        let options = RegistryOptions {
            world_lifetime: Some(std::time::Duration::from_secs(LIFETIME as u64)),
            ..options()
        };
        let content = content();
        let factory = Box::new(flat_worlds(&content.blocks));
        let mut registry = libretrv_world::Registry::new(content, factory, options, ids());
        let now = hub.created_at.unix_timestamp() + age;
        registry.restore_hub_name(&mut store, now).unwrap();
        assert_eq!(registry.ensure_hub(&mut store).unwrap(), hub.id);
        registry.renew_hub(&mut store, now).unwrap();
        let live = registry.hub().unwrap();
        let [kept, live] = [hub.id, live].map(|id| store.worlds().get(id).unwrap().unwrap().name);
        let renamed = store.audit().tail(1, Some("world.rename")).unwrap().len();
        (kept, live, renamed)
    };
    let names = |kept: &str, live: &str, renamed| (kept.to_owned(), live.to_owned(), renamed);
    assert_eq!(start("hub-2-2-2", 60), names("hub", "hub", 1));
    assert_eq!(start("hub-2-2", LIFETIME), names("hub-2-2", "hub", 0));
}

#[test]
fn an_expired_world_hands_newcomers_to_a_fresh_one_and_goes_once_empty() {
    const LIFETIME: i64 = 2 * 60 * 60;
    let options = RegistryOptions {
        world_lifetime: Some(std::time::Duration::from_secs(LIFETIME as u64)),
        ..options()
    };
    let (mut t, _) = recording(Store::open_in_memory().unwrap(), options);
    let novice = ZoneLevel::NOVICE;
    let old = t.registry.tier_world(&mut t.store, novice, 0, 7).unwrap();
    let row = t.store.worlds().get(old).unwrap().unwrap();
    let made = row.created_at.unix_timestamp();
    let (hub, hub_made) = {
        let hub = t.store.worlds().get(t.hub).unwrap().unwrap();
        (hub.id, hub.created_at.unix_timestamp())
    };
    // What an admin set on it: PvP on, protection off, one protected area.
    let server = libretrv_store::Actor::server();
    t.store.worlds().set_pvp(server, old, true, None).unwrap();
    t.store
        .worlds()
        .set_protection(server, old, false, None)
        .unwrap();
    let area = libretrv_store::Aabb::from_corners([0, 0, 0], [3, 3, 3]);
    t.store
        .worlds()
        .protect(server, old, area, Some("plaza"))
        .unwrap();
    let alice = t.account("alice");
    t.registry
        .join(&mut t.store, old, SessionId(1), PlayerSeed::new(alice))
        .unwrap();

    // A second short of its lifetime it is still the tier's.
    let before = made + LIFETIME - 1;
    assert_eq!(
        t.registry
            .tier_world(&mut t.store, novice, before, 8)
            .unwrap(),
        old
    );
    // At it, a newcomer gets a fresh world with the seed it is given and what the admin set.
    let at = made.max(hub_made) + LIFETIME;
    let fresh = t.registry.tier_world(&mut t.store, novice, at, 8).unwrap();
    assert_ne!(fresh, old);
    let row = t.store.worlds().get(fresh).unwrap().unwrap();
    assert_eq!(row.name, "novice-2", "the expired one keeps its name");
    assert_eq!(TierWorld::of_row(&row).map(|world| world.seed), Some(8));
    assert_eq!((row.pvp, row.protection), (true, false));
    let areas = t.store.worlds().protected_areas(fresh).unwrap();
    assert_eq!(
        areas
            .iter()
            .map(|area| (area.bounds, area.label.as_deref()))
            .collect::<Vec<_>>(),
        [(area, Some("plaza"))]
    );
    assert_eq!(
        t.store.worlds().by_tier(0).unwrap().map(|row| row.id),
        Some(fresh)
    );

    // The hub is made anew too, and takes the logins; the old one keeps its name until it goes.
    let new_hub = t.registry.renew_hub(&mut t.store, at).unwrap().unwrap();
    assert_eq!(t.registry.hub(), Some(new_hub));
    assert_eq!(
        t.store.worlds().get(new_hub).unwrap().unwrap().name,
        "hub-2"
    );
    // The fresh worlds were made now, on the real clock: within their lifetime a minute on.
    let soon = made + 60;
    assert_eq!(
        t.registry.renew_hub(&mut t.store, soon).unwrap(),
        None,
        "live"
    );

    // The old world keeps its player; the empty old hub goes, rows and all. (Bob holds the fresh
    // world, made on the real clock and so expired too at `at`; the hub logins go to stays.)
    let bob = t.account("bob");
    t.registry
        .join(&mut t.store, fresh, SessionId(2), PlayerSeed::new(bob))
        .unwrap();
    assert_eq!(
        t.registry
            .end_expired_worlds(&mut t.store, at, &BTreeSet::new()),
        [hub]
    );
    assert!(t.store.worlds().get(hub).unwrap().is_none());
    assert!(t.registry.instance(old).is_some(), "Alice is still in it");
    t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    assert_eq!(
        t.registry
            .end_expired_worlds(&mut t.store, at, &BTreeSet::new()),
        [old]
    );
    assert!(t.store.worlds().get(old).unwrap().is_none());
    assert!(t.registry.instance(old).is_none());
    assert!(t.store.worlds().get(fresh).unwrap().is_some());
    assert!(t.store.worlds().get(new_hub).unwrap().is_some());
}

#[test]
fn a_tier_admits_a_player_whose_power_rank_reaches_its_own() {
    let (mut t, _) = recording(Store::open_in_memory().unwrap(), options());
    let adept = ZoneLevel::new(1).unwrap();
    let elite = ZoneLevel::new(2).unwrap();
    // In no world, the power rank is not known.
    assert_eq!(
        t.registry.tier_admission(SessionId(1), ZoneLevel::NOVICE),
        Err(TierRefusal::NotInWorld)
    );
    // A new player's base is 0, its power rank its class's: Novice alone.
    let bob = t.account("Bob");
    t.registry
        .join_hub(&mut t.store, SessionId(2), PlayerSeed::new(bob))
        .unwrap();
    let class_rank = t.registry.power_rank(SessionId(2)).unwrap();
    assert!(class_rank < adept.power_rank());
    assert_eq!(
        t.registry.tier_admission(SessionId(2), ZoneLevel::NOVICE),
        Ok(())
    );
    assert!(t.registry.tier_admission(SessionId(2), adept).is_err());
    // A player of power rank 60: Novice and Adept (60) open, Elite (100) locked.
    let alice = t.account("Alice");
    t.registry
        .join_hub(
            &mut t.store,
            SessionId(1),
            PlayerSeed::new(alice).with_base_power_rank(60 - class_rank),
        )
        .unwrap();
    assert_eq!(t.registry.power_rank(SessionId(1)), Some(60));
    assert_eq!(
        t.registry.tier_admission(SessionId(1), ZoneLevel::NOVICE),
        Ok(())
    );
    assert_eq!(t.registry.tier_admission(SessionId(1), adept), Ok(()));
    assert_eq!(
        t.registry.tier_admission(SessionId(1), elite),
        Err(TierRefusal::PowerRank {
            tier: elite,
            needs: 100
        })
    );
}

#[test]
fn only_an_admin_makes_a_world_of_a_tier_anew_and_not_with_players_in_it() {
    let (mut t, seen) = recording(Store::open_in_memory().unwrap(), options());
    let tier = ZoneLevel::new(2).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, tier).unwrap();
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
    // The old ground's terrain settings went with it.
    assert_eq!(row.profile_id, None);
    // The next need loads it from the new seed, and its settings are stored: the start after
    // finds them as they are and says nothing.
    assert_eq!(
        t.registry.fixed_tier_world(&mut t.store, tier).unwrap(),
        world
    );
    let profile = t.store.worlds().get(world).unwrap().unwrap().profile_id;
    assert!(profile.is_some());
    t.registry.unload(&mut t.store, world).unwrap();
    t.registry.fixed_tier_world(&mut t.store, tier).unwrap();
    assert_eq!(
        t.store.worlds().get(world).unwrap().unwrap().profile_id,
        profile
    );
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
        let row = &biome.row().look;
        assert!(has_key(&row.objective), "{biome}: {}", row.objective);
        assert!(has_prefab(&row.lighting), "{biome}: {}", row.lighting);
        if let Some(weather) = &row.weather {
            assert!(has_prefab(weather), "{biome}: {weather}");
        }
    }
    // And every zone of every built-in recipe.
    for tier in ZoneLevel::all() {
        for zone in Recipe::newest(tier).zones {
            assert!(has_key(zone.name), "{tier}: {}", zone.name);
            let lighting = &zone.biome.row().look.lighting;
            assert!(has_prefab(lighting), "{tier}: {lighting}");
        }
    }
}

#[test]
fn the_ground_takes_the_installs_natural_blocks() {
    let Some(root) = install_root() else { return };
    let install = Install::open(root).expect("the install opens");
    let items = libretrv_content::tables::load_placeable_items(&install).expect("the block items");
    // Every material of the install's natural blocks, by kind and material value.
    let natural: Vec<(i64, i64)> = items
        .items
        .iter()
        .filter(|item| item.path.starts_with("placeable/block/natural/"))
        .map(|item| (item.material.block_type, item.material.value))
        .collect();
    let has = |cell: libretrv_content::kiwi::Cell| {
        natural.contains(&(i64::from(cell.kind), i64::from(cell.data)))
    };
    let rows = Biome::ALL
        .into_iter()
        .map(|biome| (biome.name(), biome.row()));
    let paths = libretrv_world::worlds::BiomeGen::paths().map(|(key, _, row)| (key, row));
    for (name, row) in rows.chain(paths) {
        let ground = &row.ground;
        // Its grass, dirt and stone.
        for cell in [ground.surface, ground.soil, ground.stone] {
            // The Lost Isles' grass and dirt: no item of the 103-457 install, OBSERVED in the
            // official worlds' ground (the adventure worlds' capture, client 103-473); the Cursed
            // Skylands' highland and undead stone so too (its capture, client 103-475).
            let observed = [(2, 10), (1, 9), (3, 11), (3, 12)].contains(&(cell.kind, cell.data));
            assert!(
                has(cell) || observed,
                "{name}: kind {} value {}",
                cell.kind,
                cell.data
            );
        }
    }
    assert!(has(libretrv_world::adventure::SAND));
}

#[test]
fn every_biome_grows_the_installs_blueprints() {
    use libretrv_world::adventure::Decorations;
    use libretrv_world::adventure::decorations::KEPT_TYPES;
    let Some(root) = install_root() else { return };
    let install = Install::open(root).expect("the install opens");
    let decorations = Decorations::load(&install).expect("the blueprints read");
    let rows = (Biome::ALL.iter().map(|biome| (biome.name(), biome.row())))
        .chain(BiomeGen::paths().map(|(key, _, row)| (key, row)));
    for (biome, row) in rows {
        for (name, weight) in row.growth.layers().flat_map(|(_, _, kinds)| kinds) {
            assert!(*weight > 0, "{biome}: {name}");
            let decoration = decorations
                .get(name)
                .unwrap_or_else(|| panic!("{biome}: no blueprint {name} keeps a cell"));
            // A tree reaches no farther than the official ones (OBSERVED, aw: the Forbidden
            // Spires' e_china_spire_large_01 reaches 32 and stands cell for cell), so a column's
            // read looks over few grid squares; its cells are of the kept kinds.
            assert!(decoration.reach() <= 32, "{name}: {}", decoration.reach());
            for (x, z) in decoration.footprint() {
                for &(_, cell) in decoration.column(x, z) {
                    assert!(
                        KEPT_TYPES.contains(&cell.kind),
                        "{name}: kind {}",
                        cell.kind
                    );
                }
            }
        }
    }
    // A Novice world's highlands and peaceful hills grow them.
    let ground =
        libretrv_world::AdventureGround::new(TierWorld::new(ZoneLevel::NOVICE, 3), template())
            .unwrap()
            .with_decorations(std::sync::Arc::new(decorations));
    let placed = ground.decorations_in([-1_200, -1_200], [1_200, 1_200]);
    assert!(placed.len() >= 20, "{}", placed.len());
    assert!(
        placed
            .iter()
            .any(|decoration| decoration.name.starts_with("e_f_"))
    );
}

/// Fixed parts from a synthetic column: chunks with cells below y 48, without above.
pub(crate) fn template() -> libretrv_world::ShellTemplate {
    use libretrv_content::kiwi::{self, Cell, ChunkCells, KiwiChunk, KiwiColumn};
    let chunks = (0..kiwi::COLUMN_CHUNKS)
        .map(|k| {
            if k > 2 {
                return KiwiChunk::empty(kiwi::BLANK_FIXED);
            }
            KiwiChunk {
                version: kiwi::KIWI_VERSION,
                fixed: kiwi::BLANK_FIXED,
                cells: Some(ChunkCells::filled(Cell {
                    kind: 3,
                    data: 0,
                    light: 0,
                })),
                tail: kiwi::NO_RECORDS.to_vec(),
            }
        })
        .collect();
    let column = KiwiColumn {
        version: kiwi::KIWI_VERSION,
        stamp: 0,
        reserved: 0,
        anchors: Vec::new(),
        anchor_pad: [0; 4],
        chunks,
    };
    let data = libretrv_world::ColumnData::from_kiwi([0, 0], &column, &[], None, false).unwrap();
    libretrv_world::ShellTemplate::from_shells(&[data.shell()])
}

/// U4 (notes/sky/plan.md): in a synthetic two-start adventure2 world a player joining in the first
/// slot arrives at the spawn, one joining in the next slot at the second start's arrival column,
/// and each comes back after a death at its own arrival raised by the file's `respawn_plus`.
#[test]
fn an_adventure2_world_picks_each_players_start_by_its_age_and_respawns_it_there() {
    use libretrv_world::worlds::adventure2::{Adventure2, WorldKey};
    use libretrv_world::{AdventureGround, ColumnSet, ColumnTerrain, Position, WorldEvent};
    use std::time::{Duration, Instant};
    let text = include_str!("../fixtures/adventure2.yaml");
    let file = Adventure2::parse("synthetic", text, &Biome::EVERDARK).unwrap();
    let key = WorldKey::of_file(Box::leak(Box::new(file)));
    let made = TierWorld::adventure2(key, ZoneLevel::new(12).unwrap(), 7);
    let content = content();
    let flat = flat_worlds(&content.blocks);
    let blocks = content.blocks.clone();
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        if spec.tier.is_some() {
            let ground = AdventureGround::new(made, template())?;
            let spawn = ground.spawn_column();
            let origin = libretrv_world::column_origin(spawn[0], spawn[1]);
            let set = ColumnSet::adventure(ground, [origin])?;
            setup.generator = Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?);
        }
        Ok(setup)
    });
    let mut t = Harness::with_factory(Store::open_in_memory().unwrap(), content, factory);
    let world = (t.registry)
        .fixed_tier_world(&mut t.store, ZoneLevel::NOVICE)
        .unwrap();
    let t0 = Instant::now();
    let join = |t: &mut Harness, session: u64, at: Instant| {
        t.registry.tick(at);
        let seed = PlayerSeed::new(t.account(&format!("p{session}")));
        (t.registry
            .join(&mut t.store, world, SessionId(session), seed))
        .unwrap();
        t.instance(world)
            .player(SessionId(session))
            .unwrap()
            .position
    };
    let first = join(&mut t, 1, t0);
    let second = join(&mut t, 2, t0 + Duration::from_secs(211));
    let instance = t.instance(world);
    assert_eq!(first, instance.spawn());
    let recipe = made.recipe().unwrap();
    let [x, z] = recipe.arrival_of(made.seed, 1).map(|v| v.floor() as i32);
    assert_eq!([second.x, second.z], [x as f32 + 0.5, z as f32 + 0.5]);
    assert_ne!(first, second);
    let raised = |at: Position| Position::new(at.x, at.y + 0.1, at.z);
    for (session, own) in [(1, first), (2, second)] {
        assert_eq!(instance.arrival_of(SessionId(session)), Some(raised(own)));
    }
    // Both die and come back; each at its own start.
    let mut now = t0 + Duration::from_secs(300);
    let mut back = std::collections::BTreeMap::new();
    for session in [1, 2] {
        t.registry.kill_player(SessionId(session), now).unwrap();
    }
    for _ in 0..60 {
        now += Duration::from_millis(500);
        let mut events = t.registry.tick(now);
        for session in [1, 2] {
            events.extend(
                t.registry
                    .respawn(SessionId(session), now)
                    .unwrap_or_default(),
            );
        }
        for outgoing in events {
            if let WorldEvent::PlayerRespawned { entity, spawn, .. } = outgoing.event {
                back.insert(entity, spawn);
            }
        }
    }
    let instance = t.instance(world);
    let entity = |session| instance.player(SessionId(session)).unwrap().entity;
    assert_eq!(back.get(&entity(1)), Some(&raised(first)));
    assert_eq!(back.get(&entity(2)), Some(&raised(second)));
}
