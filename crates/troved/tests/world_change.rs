//! The world change end to end (docs/worlds-plan.md step W8, docs/flows.md section 7): a
//! trove-client in the hub joins the atlas's Novice item, gets `WORLD_TRANSFER` on its world
//! connection, the old world's connections closed and the new `NM_WORLD_INFO` on the AS, logs in
//! to the adventure world troved made on that first visit with the session's token and is streamed
//! its columns; the game menu's hub entry brings it back to the hub the same way. A join of the
//! atlas's other worlds is refused and the player stays; an admin's `world.tp` moves a player to
//! another world and to a point in it. A join of a tier above the player's power rank is refused
//! with the requirements' code (docs/worlds-plan.md step W9). The accounts and the world are made
//! up; the ground is troved's own.

mod support;

use std::time::Duration;

use trove_admin::results::WorldTravel;
use trove_admin::{AccountRef, Request, WorldRef, WorldTpParams};
use trove_client::{Event, Movement, Session, Vec3};
use trove_world::worlds::ZoneLevel;

use support::e2e::{drain_until, login};
use support::*;

/// How long a world change may take here: the first visit makes the tier's world in a debug
/// build, and the AS sends the new world 1.33 s after the transfer.
const CHANGE: Duration = Duration::from_secs(30);

/// Waits for the world change's two events and returns the new world's kind, then logs in to it.
async fn follow_change(player: &mut Session, from: u32, to: u32, key: &str) {
    let transfer = player
        .wait_for_event(CHANGE, |event| matches!(event, Event::WorldTransfer { .. }))
        .await
        .unwrap();
    assert_eq!(
        transfer,
        Event::WorldTransfer {
            from_kind: Some(from),
            to_kind: Some(to),
            portal_key: key.to_owned(),
        }
    );
    let changed = player
        .wait_for_event(CHANGE, |event| matches!(event, Event::WorldChanged { .. }))
        .await
        .unwrap();
    let Event::WorldChanged { world_kind, .. } = changed else {
        unreachable!()
    };
    assert_eq!(world_kind, Some(to));
    assert!(!player.is_in_game(), "out of the game until the new login");
    player.login().await.unwrap();
    assert!(player.is_in_game());
    assert_eq!(player.world_kind(), Some(to));
    // Its world loaded, it moves, as the real client does once its loading screen is gone.
    loaded(player).await;
}

/// `player` reports where it stands: its client has loaded its world (an admin's `world.tp`
/// waits for that).
async fn loaded(player: &mut Session) {
    let position = player.own_position().unwrap_or(Vec3::new(0.5, 90.0, 0.5));
    player
        .send_movement(&Movement {
            position,
            velocity: Vec3::new(0.0, 0.0, 0.0),
        })
        .await
        .unwrap();
}

/// The id of `tier`'s item in troved's atlas, as the join's field 0 carries it.
fn item(tier: ZoneLevel) -> i32 {
    i32::try_from(troved::world::content::tier_item_id(tier)).unwrap()
}

/// The map columns among `events`, as their origins.
fn column_origins(events: &[Event]) -> Vec<(i32, i32)> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::MapColumn { x, z, .. } => Some((*x, *z)),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_player_goes_through_the_atlas_to_an_adventure_world_and_back_to_the_hub() {
    let harness = Harness::start_with(Options {
        adventure_stream: Some(troved::MapStreamSettings { radius: 32 }),
        ..Options::default()
    })
    .await;
    let glyph = 900_000_000_000_801;
    harness.allow_and_skip(glyph, "Traveller").await;
    let mut player = login(&harness, glyph).await;
    assert_eq!(player.world_kind(), Some(10), "the hub");
    let hub = player.world_id();
    let hub_channels = player.chat_channels().to_vec();
    assert!(
        harness
            .server()
            .worlds()
            .iter()
            .all(|world| world.name != "novice")
    );

    // The atlas's Novice item (type 1, level 0, so field 3 left out); troved makes the world.
    player
        .join_atlas(item(ZoneLevel::NOVICE), 0, false)
        .await
        .unwrap();
    follow_change(&mut player, 10, 12, "adventureportal_zonelevel_0").await;
    let novice = harness
        .server()
        .worlds()
        .into_iter()
        .find(|world| world.name == "novice")
        .expect("the tier's world, made on its first visit");
    assert_eq!(
        player.world_id(),
        Some(troved::protocol::wire_world_id(novice.id))
    );
    // The chat channels follow the world.
    let world_channel = format!("$Channel_World#{}", player.world_id().unwrap());
    assert!(player.chat_channels().contains(&world_channel));
    assert!(
        hub_channels
            .iter()
            .filter(|channel| channel.starts_with("$Channel_"))
            .all(|channel| !player.chat_channels().contains(channel)),
        "{:?}",
        player.chat_channels()
    );
    // Its definition and its column streams are the new world's.
    let definition = troved::reading::parse_world_data(player.world_data().unwrap()).unwrap();
    assert_eq!(definition.scenario.mode, troved::protocol::ADVENTURE_MODE);
    let manifest = player.column_manifest().unwrap().to_vec();
    assert_eq!(manifest.len(), 64);
    let deadline = tokio::time::Instant::now() + Duration::from_millis(800);
    let late = column_origins(&drain_until(&mut player, deadline).await);
    assert!(late.iter().all(|origin| manifest.contains(origin)));

    // The game menu's hub entry: back to the hub, the same way.
    player.request_hub().await.unwrap();
    follow_change(&mut player, 12, 10, "").await;
    assert_eq!(player.world_id(), hub);
    // A second visit goes to the same world.
    player
        .join_atlas(item(ZoneLevel::NOVICE), 0, false)
        .await
        .unwrap();
    follow_change(&mut player, 10, 12, "adventureportal_zonelevel_0").await;
    assert_eq!(
        player.world_id(),
        Some(troved::protocol::wire_world_id(novice.id))
    );
    let tiers = harness
        .server()
        .worlds()
        .into_iter()
        .filter(|world| world.name == "novice")
        .count();
    assert_eq!(tiers, 1, "one world per tier");
    player.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_join_of_a_world_troved_does_not_serve_is_refused_and_the_player_stays() {
    let harness = Harness::start().await;
    let glyph = 900_000_000_000_802;
    harness.allow_and_skip(glyph, "Stayer").await;
    let mut player = login(&harness, glyph).await;
    // One of the atlas's other worlds (type 14).
    player.join_atlas(-19, 6, true).await.unwrap();
    let refused = player
        .wait_for_event(CHANGE, |event| {
            matches!(
                event,
                Event::WorldChangeRefused { .. } | Event::WorldTransfer { .. }
            )
        })
        .await
        .unwrap();
    assert_eq!(
        refused,
        Event::WorldChangeRefused {
            code: troved::protocol::WORLD_NOT_FOUND
        }
    );
    // The menu's hub entry in the hub changes nothing either.
    player.request_hub().await.unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_millis(2_000);
    let events = drain_until(&mut player, deadline).await;
    assert!(
        events.iter().all(|event| !matches!(
            event,
            Event::WorldTransfer { .. } | Event::Disconnected { .. }
        )),
        "{events:?}"
    );
    assert!(player.is_in_game());
    assert_eq!(player.world_kind(), Some(10));
    player.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_join_of_a_tier_above_the_players_power_rank_is_refused_and_the_player_stays() {
    let harness = Harness::start().await;
    let glyph = 900_000_000_000_804;
    harness.allow_and_skip(glyph, "Novice").await;
    let mut player = login(&harness, glyph).await;
    // A new player's power rank is below Adept's 60: the atlas shows the tier locked, and a join
    // sent anyway is refused with the requirements' code before any world is made for it.
    let adept = ZoneLevel::new(1).unwrap();
    player.join_atlas(item(adept), 1, false).await.unwrap();
    let refused = player
        .wait_for_event(CHANGE, |event| {
            matches!(
                event,
                Event::WorldChangeRefused { .. } | Event::WorldTransfer { .. }
            )
        })
        .await
        .unwrap();
    assert_eq!(
        refused,
        Event::WorldChangeRefused {
            code: troved::protocol::WORLD_REQUIREMENTS_NOT_MET
        }
    );
    assert!(
        harness
            .server()
            .worlds()
            .iter()
            .all(|world| world.name != adept.world_name()),
        "no world made for a locked tier"
    );
    assert!(player.is_in_game());
    assert_eq!(player.world_kind(), Some(10));
    // The Novice tier is open to it.
    player
        .join_atlas(item(ZoneLevel::NOVICE), 0, false)
        .await
        .unwrap();
    follow_change(&mut player, 10, 12, "adventureportal_zonelevel_0").await;
    player.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_admin_moves_a_player_to_another_world_and_within_it() {
    let harness = Harness::start().await;
    let mut admin = harness.admin().await;
    let glyph = 900_000_000_000_803;
    let account = harness.allow_and_skip(glyph, "Carried").await;
    let mut player = login(&harness, glyph).await;
    // The Novice world, made by a first visit through the atlas and then left again.
    player
        .join_atlas(item(ZoneLevel::NOVICE), 0, false)
        .await
        .unwrap();
    follow_change(&mut player, 10, 12, "adventureportal_zonelevel_0").await;
    player.request_hub().await.unwrap();
    follow_change(&mut player, 12, 10, "").await;

    let id = AccountRef::Id(trove_admin::AccountId(account));
    let at = [3.5, 120.0, -7.5];
    let travel: WorldTravel = admin
        .call_as(&Request::WorldTp(WorldTpParams {
            account: id.clone(),
            world: WorldRef::Name("novice".parse().unwrap()),
            position: Some(at),
        }))
        .await
        .unwrap();
    assert!(travel.changed);
    follow_change(&mut player, 10, 12, "adventureportal_zonelevel_0").await;
    // Once in, it is put at the point.
    let teleport = player
        .wait_for_event(CHANGE, |event| {
            matches!(event, Event::NetEvent { name: Some(name), .. } if name == "TeleportTo")
        })
        .await;
    assert!(teleport.is_ok(), "{teleport:?}");
    // Within its world: a teleport, no change.
    let travel: WorldTravel = admin
        .call_as(&Request::WorldTp(WorldTpParams {
            account: id.clone(),
            world: WorldRef::Name("novice".parse().unwrap()),
            position: None,
        }))
        .await
        .unwrap();
    assert!(!travel.changed);
    let teleport = player
        .wait_for_event(CHANGE, |event| {
            matches!(event, Event::NetEvent { name: Some(name), .. } if name == "TeleportTo")
        })
        .await;
    assert!(teleport.is_ok(), "{teleport:?}");
    assert!(player.is_in_game());
    // An account in no world cannot be moved.
    player.close().await;
    let error = admin
        .call(&Request::WorldTp(WorldTpParams {
            account: id,
            world: WorldRef::Name("hub".parse().unwrap()),
            position: None,
        }))
        .await
        .unwrap_err();
    let error = error.rpc().unwrap();
    assert!(
        error.message.contains("not in a world"),
        "{}",
        error.message
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_puppet_goes_to_another_world_under_its_id() {
    use trove_admin::results::{PuppetStatus, WorldSummary};
    use trove_admin::{
        PuppetActParams, PuppetAction, PuppetAddParams, PuppetParams, WorldCreateParams, WorldKind,
    };

    let harness = Harness::start().await;
    let mut admin = harness.admin().await;
    let account = harness.allow_and_skip(900_000_000_000_804, "Pupil").await;
    let novice: WorldSummary = admin
        .call_as(&Request::WorldCreate(WorldCreateParams {
            name: None,
            kind: WorldKind::Adventure,
            seed: Some(77),
            tier: Some(0),
        }))
        .await
        .unwrap();
    let added: PuppetStatus = admin
        .call_as(&Request::PuppetAdd(PuppetAddParams {
            account: AccountRef::Id(trove_admin::AccountId(account)),
            world: None,
            name: None,
            visible: false,
        }))
        .await
        .unwrap();
    assert_ne!(added.world, novice.id);
    let moved: PuppetStatus = admin
        .call_as(&Request::PuppetAct(PuppetActParams {
            puppet: added.id,
            action: PuppetAction::World {
                world: WorldRef::Name("novice".parse().unwrap()),
            },
        }))
        .await
        .unwrap();
    assert_eq!((moved.id, moved.world), (added.id, novice.id));
    let status: PuppetStatus = admin
        .call_as(&Request::PuppetStatus(PuppetParams { puppet: added.id }))
        .await
        .unwrap();
    assert_eq!(status.world, novice.id);
}

/// After `WORLD_TRANSFER` the map data closes first, as the official server's did 0.29 s after the
/// transfer, and the world connection stays open until the AS names the new world (1.33 s): troved
/// lets the client close it, so the client takes the transfer before its world connection ends
/// (docs/flows.md section 7, step 3; the real client's world change of step W10a).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_old_world_stays_open_until_the_new_world_is_named() {
    let harness = Harness::start().await;
    let glyph = 900_000_000_000_805;
    harness.allow_and_skip(glyph, "Lingers").await;
    let mut player = login(&harness, glyph).await;
    player
        .join_atlas(item(ZoneLevel::NOVICE), 0, false)
        .await
        .unwrap();
    player
        .wait_for_event(CHANGE, |event| matches!(event, Event::WorldTransfer { .. }))
        .await
        .unwrap();
    let transfer_at = std::time::Instant::now();
    let mut ended = Vec::new();
    loop {
        match player.next_event(CHANGE).await.unwrap() {
            Event::WorldChanged { .. } => break,
            Event::Disconnected { conn, .. } => ended.push(conn),
            _ => {}
        }
    }
    assert!(
        transfer_at.elapsed() >= Duration::from_millis(1200),
        "the new world came {:?} after the transfer",
        transfer_at.elapsed()
    );
    assert_eq!(
        ended,
        vec![trove_client::Conn::MapData],
        "only the map data ends before the new world is named"
    );
    player.login().await.unwrap();
    assert_eq!(player.world_kind(), Some(12));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_admins_world_change_waits_for_the_client_to_load_its_world() {
    let harness = Harness::start().await;
    let mut admin = harness.admin().await;
    let glyph = 900_000_000_000_806;
    let account = harness.allow_and_skip(glyph, "Patient").await;
    // In the hub, its loading screen not yet gone: it has not moved.
    let mut player = login(&harness, glyph).await;
    let id = AccountRef::Id(trove_admin::AccountId(account));
    let asked = tokio::spawn(async move {
        let travel: WorldTravel = admin
            .call_as(&Request::WorldTp(WorldTpParams {
                account: id,
                world: WorldRef::Name("hub".parse().unwrap()),
                position: Some([60.5, 90.0, 60.5]),
            }))
            .await
            .unwrap();
        travel
    });
    // Nothing goes out while it loads.
    drain_until(
        &mut player,
        tokio::time::Instant::now() + Duration::from_millis(700),
    )
    .await;
    assert!(!asked.is_finished(), "the teleport waits");
    loaded(&mut player).await;
    let travel = tokio::time::timeout(Duration::from_secs(5), asked)
        .await
        .unwrap()
        .unwrap();
    assert!(!travel.changed);
    let teleport = player
        .wait_for_event(CHANGE, |event| {
            matches!(event, Event::NetEvent { name: Some(name), .. } if name == "TeleportTo")
        })
        .await;
    assert!(teleport.is_ok(), "{teleport:?}");
}
