//! An adventure world of a tier served end to end: an admin makes the
//! Novice world (`world.create` with a tier) and sends an account's logins there
//! (`world.assign`), and a libretrv-client logs in: the assignment names the world as an adventure
//! world, `WORLD_DATA` carries the world's definition from its recipe, the column manifest lists
//! the 64 columns around the spawn and the map data sends each from the world's ground, and a walk
//! across a border between two biomes' zones is sent the columns along the way, the surface
//! switching where the client's layout puts the border, and the plots of the lots among them. The
//! world, its seed and its account are made up; the ground is trvd's own (no install: no
//! decorations, blank fixed parts).

mod support;

use std::collections::HashSet;
use std::time::Duration;

use libretrv_admin::results::{WorldAssignment, WorldSummary};
use libretrv_admin::{
    AccountRef, AdminError, Request, WorldAssignParams, WorldCreateParams, WorldKind, WorldRef,
};
use libretrv_client::{Event, Movement, Vec3};
use libretrv_content::kiwi::{self, KiwiColumn};
use libretrv_world::worlds::{Recipe, TierWorld, ZoneLevel};
use libretrv_world::{AdventureGround, ShellTemplate};
use libretrvd::MapStreamSettings;
use libretrvd::world::columns::adventure_entry;

use support::e2e::{drain_until, login};
use support::*;

/// The made-up world's seed.
const SEED: u32 = 77;

/// Where the plots `events` spawn stand, in tenths of a block.
fn plots_in(events: &[Event]) -> Vec<[i32; 3]> {
    let stand = |at: &Vec3| [at.x, at.y, at.z].map(|v| (v * 10.0).round() as i32);
    events
        .iter()
        .filter_map(|event| match event {
            Event::EntitySpawned {
                asset_path: Some(path),
                position: Some(at),
                ..
            } if path == "cornerstone" => Some(stand(at)),
            _ => None,
        })
        .collect()
}

/// The map columns `events` carry: whether each came with an owner (field 4), its origin and its
/// cells.
fn columns(events: &[Event]) -> Vec<(bool, (i32, i32), KiwiColumn)> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::MapColumn {
                x,
                z,
                column,
                entry,
                ..
            } => {
                let raw = kiwi::inflate_column(column.as_bytes()).expect("a zlib column");
                let decoded = KiwiColumn::decode(&raw).expect("a kiwi column");
                Some((*entry, (*x, *z), decoded))
            }
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_player_enters_an_adventure_world_and_walks_into_another_biome() {
    let harness = Harness::start_with(Options {
        adventure_stream: Some(MapStreamSettings { radius: 32 }),
        ..Options::default()
    })
    .await;
    let mut admin = harness.admin().await;
    let created: WorldSummary = admin
        .call_as(&Request::WorldCreate(WorldCreateParams {
            name: None,
            kind: WorldKind::Adventure,
            seed: Some(u64::from(SEED)),
            tier: Some(0),
        }))
        .await
        .unwrap();
    assert_eq!((created.name.as_str(), created.tier), ("novice", Some(0)));
    assert_eq!(created.seed, u64::from(SEED));
    // One world per tier.
    let again = admin
        .call(&Request::WorldCreate(WorldCreateParams {
            name: None,
            kind: WorldKind::Adventure,
            seed: None,
            tier: Some(0),
        }))
        .await
        .unwrap_err();
    let again = again.rpc().unwrap();
    assert_eq!(again.code, AdminError::INVALID_STATE);
    assert!(again.message.contains("tier 0"), "{}", again.message);

    let glyph = 900_000_000_000_701;
    let account = harness.allow_and_skip(glyph, "Explorer").await;
    let assigned: WorldAssignment = admin
        .call_as(&Request::WorldAssign(WorldAssignParams {
            account: AccountRef::Id(libretrv_admin::AccountId(account)),
            world: Some(WorldRef::Name("novice".parse().unwrap())),
        }))
        .await
        .unwrap();
    assert_eq!(
        assigned.world.as_ref().map(|world| world.id),
        Some(created.id)
    );
    let endpoint = harness
        .server()
        .worlds()
        .into_iter()
        .find(|world| world.name == "novice")
        .unwrap();
    let mut player = login(&harness, glyph).await;
    assert_eq!(player.world_kind(), Some(12), "an adventure world");
    assert_eq!(
        player.world_id(),
        Some(libretrvd::protocol::wire_world_id(endpoint.id))
    );

    // The world's definition, from its recipe: the client lays out the zones trvd's ground is
    // made of.
    let world = TierWorld::new(ZoneLevel::NOVICE, SEED);
    let recipe = Recipe::newest(ZoneLevel::NOVICE);
    let definition = libretrvd::reading::parse_world_data(player.world_data().unwrap()).unwrap();
    assert_eq!((definition.level, definition.requirement_level), (0, 0));
    assert_eq!(definition.seed, SEED);
    assert_eq!(
        definition.scenario.mode,
        libretrvd::protocol::ADVENTURE_MODE
    );
    assert_eq!(definition.layout(), recipe.layout());
    let spawn = [endpoint.spawn[0], endpoint.spawn[2]];
    assert_eq!(definition.spawn, [spawn[0], -1, spawn[1]]);

    // The manifest lists the 64 columns around the spawn, and the map data sends each of them
    // before the client's WORLD_READY.
    let entry: Vec<(i32, i32)> = adventure_entry(spawn)
        .into_iter()
        .map(|[x, z]| (x, z))
        .collect();
    assert_eq!(player.column_manifest(), Some(&entry[..]));
    // Those that came before the player loaded are in the login's trace, the others came as
    // events.
    let deadline = tokio::time::Instant::now() + Duration::from_millis(800);
    let late = columns(&drain_until(&mut player, deadline).await);
    let trace = player.trace();
    assert!(trace.stages.iter().all(|stage| stage.omitted == 0));
    let map_data = trace
        .stages
        .iter()
        .flat_map(|stage| stage.received_labels())
        .filter(|label| label == "WORLD_MAP_DATA")
        .count();
    assert_eq!(map_data + late.len(), entry.len());
    // As the world's ground makes them: those that came late, and some asked for again, which
    // trvd sends as it sent them.
    let ground = AdventureGround::new(world, ShellTemplate::blank())
        .unwrap()
        .with_lots(libretrv_world::data::Data::builtin());
    for (_, (x, z), column) in &late {
        assert!(entry.contains(&(*x, *z)));
        let made = ground.column([*x, *z]).unwrap().to_kiwi(false, &[]);
        assert_eq!(column, &made, "({x}, {z})");
    }
    let asked = [entry[0], entry[9], entry[63]];
    for &(x, z) in &asked {
        player.request_column(x, z).await.unwrap();
    }
    let deadline = tokio::time::Instant::now() + Duration::from_millis(1_000);
    let again = columns(&drain_until(&mut player, deadline).await);
    let back: HashSet<(i32, i32)> = again.iter().map(|(_, origin, _)| *origin).collect();
    assert_eq!(back, asked.iter().copied().collect::<HashSet<_>>());
    for (_, (x, z), column) in &again {
        let made = ground.column([*x, *z]).unwrap().to_kiwi(false, &[]);
        assert_eq!(column, &made, "({x}, {z})");
    }

    // The first border east of the spawn between zones of two biomes, as the client's layout
    // puts it, warped, on land.
    let layout = world.layout().unwrap();
    let biome_at = |x: i32| {
        let zone = layout
            .warped_zone_at(x as f32 + 0.5, spawn[1] as f32 + 0.5)
            .unwrap();
        recipe.zones[zone].biome
    };
    let land = |x: i32| ground.height(x, spawn[1]) > libretrv_world::adventure::SEA_LEVEL + 1;
    let border = (spawn[0]..spawn[0] + 2_000)
        .find(|&x| biome_at(x) != biome_at(x - 1) && land(x) && land(x - 1))
        .unwrap();
    // A walk east past it, at a run's speed; columns come with the movement ticks.
    let height = ground.height(spawn[0], spawn[1]) as f32 + 1.0;
    let (mut streamed, mut plots) = (Vec::new(), Vec::new());
    let end = border + 48;
    let mut x = spawn[0];
    while x <= end {
        let step = Movement {
            position: Vec3::new(x as f32 + 0.5, height, spawn[1] as f32 + 0.5),
            velocity: Vec3::new(8.0, 0.0, 0.0),
        };
        player.send_movement(&step).await.unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_millis(150);
        let events = drain_until(&mut player, deadline).await;
        streamed.extend(columns(&events));
        plots.extend(plots_in(&events));
        x += 8;
    }
    for _ in 0..20 {
        let still = Movement {
            position: Vec3::new(end as f32 + 0.5, height, spawn[1] as f32 + 0.5),
            velocity: Vec3::new(0.0, 0.0, 0.0),
        };
        player.send_movement(&still).await.unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_millis(150);
        let events = drain_until(&mut player, deadline).await;
        streamed.extend(columns(&events));
        plots.extend(plots_in(&events));
    }

    // Every streamed column is the ground's, once each, and they reach past the border; only a
    // lot's is owned, by its plot. An entry column the circle left before the walk came to it
    // goes again (forgotten, then sent again, as the official server streamed its columns).
    assert!(!streamed.is_empty());
    let lots: HashSet<(i32, i32)> = ground
        .plots()
        .iter()
        .map(|plot| (plot.origin[0], plot.origin[1]))
        .collect();
    let mut origins = HashSet::new();
    for (owned, (x, z), column) in &streamed {
        assert_eq!(*owned, lots.contains(&(*x, *z)), "({x}, {z})");
        assert!(origins.insert((*x, *z)), "a column twice: ({x}, {z})");
        let made = ground.column([*x, *z]).unwrap().to_kiwi(false, &[]);
        assert_eq!(column, &made, "({x}, {z})");
    }
    // Each lot streamed brings its plot, standing on its edge.
    let mut stands: Vec<[i32; 3]> = ground
        .plots()
        .iter()
        .filter(|plot| origins.contains(&(plot.origin[0], plot.origin[1])))
        .map(|plot| plot.stand().map(|v| (v * 10.0).round() as i32))
        .collect();
    stands.sort_unstable();
    plots.sort_unstable();
    assert!(!stands.is_empty());
    assert_eq!(plots, stands);
    let end_column = libretrv_world::column_origin(end, spawn[1]);
    assert!(
        origins.contains(&(end_column[0], end_column[1])),
        "the walk's end"
    );
    // The surface switches at the border, as the zone does.
    let surface = |x: i32| ground.surface(x, spawn[1]);
    assert_ne!(surface(border - 1), surface(border));
    player.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_assignment_back_to_the_hub_and_a_world_not_served_are_handled() {
    let harness = Harness::start().await;
    let mut admin = harness.admin().await;
    let glyph = 900_000_000_000_702;
    let account = harness.allow_and_skip(glyph, "Stayer").await;
    let id = AccountRef::Id(libretrv_admin::AccountId(account));
    // An unknown world is refused; no world sends the account back to the hub.
    let unknown = admin
        .call(&Request::WorldAssign(WorldAssignParams {
            account: id.clone(),
            world: Some(WorldRef::Name("nowhere".parse().unwrap())),
        }))
        .await
        .unwrap_err();
    let unknown = unknown.rpc().unwrap();
    assert!(unknown.message.contains("nowhere"), "{}", unknown.message);
    let back: WorldAssignment = admin
        .call_as(&Request::WorldAssign(WorldAssignParams {
            account: id,
            world: None,
        }))
        .await
        .unwrap();
    assert_eq!(back.world, None);
    let player = login(&harness, glyph).await;
    assert_eq!(player.world_kind(), Some(10), "the hub");
    player.close().await;
}
