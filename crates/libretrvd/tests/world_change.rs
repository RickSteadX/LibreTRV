//! The world change end to end (docs/flows.md section 7): a libretrv-client in the hub joins the
//! atlas's Novice item, gets `WORLD_TRANSFER` on its world connection, the old world's connections
//! closed and the new `NM_WORLD_INFO` on the AS, logs in to the adventure world trvd made on that
//! first visit with the session's token and is streamed its columns; the game menu's hub entry
//! brings it back to the hub the same way. A join of the atlas's other worlds is refused and the
//! player stays; an admin's `world.tp` moves a player to another world and to a point in it. A join
//! of a tier above the player's power rank is refused with the requirements' code. The atlas's sky
//! item takes a player of its power rank to the Sky Realm, made on that visit, and the next visit to
//! the same one. The atlas's geode item is refused without `world.geode_hub`, and with it takes the
//! player to the geode hub, whose captured hub portal brings it back. The accounts, the worlds and
//! the geode hub's entry are made up; the ground is trvd's own.

mod support;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use libretrv_admin::results::WorldTravel;
use libretrv_admin::{AccountRef, MasterySetParams, Request, WorldRef, WorldTpParams};
use libretrv_client::{Event, Movement, Session, Vec3};
use libretrv_codec::Message;
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_content::tables::{MasteryReward, MasteryTable, PowerRankTable, reward_kind};
use libretrv_world::worlds::ZoneLevel;

use support::columns::{ground_blob, write_shared_entry_spawns};
use support::e2e::{Dir, Leg, Tap, client_config, drain_until, login, login_with, untouched};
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
            hub: None,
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

/// The id of `tier`'s item in trvd's atlas, as the join's field 0 carries it.
fn item(tier: ZoneLevel) -> i32 {
    i32::try_from(libretrvd::world::content::tier_item_id(tier)).unwrap()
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
        adventure_stream: Some(libretrvd::MapStreamSettings { radius: 32 }),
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

    // The atlas's Novice item (type 1, level 0, so field 3 left out); trvd makes the world.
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
        Some(libretrvd::protocol::wire_world_id(novice.id))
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
    let definition = libretrvd::reading::parse_world_data(player.world_data().unwrap()).unwrap();
    assert_eq!(
        definition.scenario.mode,
        libretrvd::protocol::ADVENTURE_MODE
    );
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
        Some(libretrvd::protocol::wire_world_id(novice.id))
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
async fn a_login_after_an_unclean_end_goes_back_to_the_world_left() {
    let harness = Harness::start().await;
    let glyph = 900_000_000_000_809;
    harness.allow_and_skip(glyph, "Crasher").await;
    let mut player = login(&harness, glyph).await;
    player
        .join_atlas(item(ZoneLevel::NOVICE), 0, false)
        .await
        .unwrap();
    follow_change(&mut player, 10, 12, "adventureportal_zonelevel_0").await;
    let novice = player.world_id();
    let stood = Vec3::new(3.5, 95.0, -7.5);
    let step = Movement {
        position: stood,
        velocity: Vec3::new(0.0, 0.0, 0.0),
    };
    player.send_movement(&step).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    // The game ends without its logout (a crash): the next login goes back to the world left,
    // put where it stood (the owner's answer; OBSERVED the crash's re-login going back).
    player.abandon().await;
    harness.wait_for_sessions(0).await;
    let mut back = login(&harness, glyph).await;
    assert_eq!(back.world_id(), novice, "back in the world left");
    let put = back
        .wait_for_event(CHANGE, |event| {
            matches!(event, Event::NetEvent { name: Some(name), .. } if name == "TeleportTo")
        })
        .await;
    assert!(put.is_ok(), "put where it stood: {put:?}");
    // A logout is a clean end: the next login goes to the hub.
    back.close().await;
    harness.wait_for_sessions(0).await;
    let hub = login(&harness, glyph).await;
    assert_eq!(hub.world_kind(), Some(10), "the hub after a logout");
    hub.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_join_of_a_world_trvd_does_not_serve_is_refused_and_the_player_stays() {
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
            code: libretrvd::protocol::WORLD_NOT_FOUND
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
            code: libretrvd::protocol::WORLD_REQUIREMENTS_NOT_MET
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

    let id = AccountRef::Id(libretrv_admin::AccountId(account));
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
    use libretrv_admin::results::{PuppetStatus, WorldSummary};
    use libretrv_admin::{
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
            account: AccountRef::Id(libretrv_admin::AccountId(account)),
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

/// The old world stays open until the new world is named (docs/flows.md section 7, step 3).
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
        vec![libretrv_client::Conn::MapData],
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
    let id = AccountRef::Id(libretrv_admin::AccountId(account));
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

/// The placeholder world content with a mastery whose level 1 gives the Sky Realm's power rank.
fn sky_content() -> Arc<libretrv_world::WorldContent> {
    rank_content(libretrv_world::worlds::SKY_LEVEL)
}

/// The placeholder world content with a mastery whose level 1 gives `level`'s power rank.
fn rank_content(level: libretrv_world::worlds::ZoneLevel) -> Arc<libretrv_world::WorldContent> {
    let rank = MasteryReward {
        kind: reward_kind::POWER_RANK,
        power_rank_key: 1,
        ..MasteryReward::default()
    };
    let mastery = MasteryTable {
        deltas: vec![0, 0],
        level_rewards: vec![Vec::new(); 2],
        recurring: vec![rank],
        cap: 1,
        ..MasteryTable::default()
    };
    let power_ranks = PowerRankTable {
        rows: BTreeMap::from([(1, level.power_rank())]),
    };
    let placeholder = Arc::unwrap_or_clone(libretrvd::world::tables::placeholder());
    Arc::new(
        placeholder
            .with_power_ranks(power_ranks)
            .with_mastery(mastery),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_atlas_sky_item_takes_a_player_of_its_power_rank_to_one_sky_realm() {
    let harness = Harness::start_with(Options {
        world_content: Some(sky_content()),
        adventure_stream: Some(libretrvd::MapStreamSettings { radius: 32 }),
        ..Options::default()
    })
    .await;
    let glyph = 900_000_000_000_805;
    let account = harness.allow_and_skip(glyph, "Skyfarer").await;
    let mut player = login(&harness, glyph).await;
    let sky = i32::try_from(libretrvd::world::content::SKY_ITEM_ID).unwrap();
    let level = i32::from(libretrv_world::worlds::SKY_LEVEL.get());
    // Below Uber 1's power rank of 250 the join is refused, and no world is made for it: an
    // admin's mastery 0, which lasts until the next entry (every entry is at mastery 1 at least).
    let mut admin = harness.admin().await;
    let mastery = |level| {
        Request::MasterySet(MasterySetParams {
            account: AccountRef::Id(libretrv_admin::AccountId(account)),
            level,
            track: Default::default(),
        })
    };
    admin.call(&mastery(0)).await.unwrap();
    player.join_atlas(sky, level, true).await.unwrap();
    let refused = player.wait_for_event(CHANGE, |event| {
        matches!(
            event,
            Event::WorldChangeRefused { .. } | Event::WorldTransfer { .. }
        )
    });
    let code = libretrvd::protocol::WORLD_REQUIREMENTS_NOT_MET;
    assert_eq!(refused.await.unwrap(), Event::WorldChangeRefused { code });
    let skies = |harness: &Harness| {
        let worlds = harness.server().worlds().into_iter();
        worlds
            .filter(|world| world.kind == libretrv_store::WorldKind::SkyRealm)
            .collect::<Vec<_>>()
    };
    assert!(skies(&harness).is_empty());

    // At it, the join goes as the official one did: WORLD_TRANSFER 10 to 12 with the key
    // `skyrealm`, then a kind-12 assignment of field 6 4.
    admin.call(&mastery(1)).await.unwrap();
    player.join_atlas(sky, level, true).await.unwrap();
    let transfer =
        player.wait_for_event(CHANGE, |event| matches!(event, Event::WorldTransfer { .. }));
    let expected = Event::WorldTransfer {
        from_kind: Some(10),
        to_kind: Some(12),
        hub: None,
        portal_key: "skyrealm".to_owned(),
    };
    assert_eq!(transfer.await.unwrap(), expected);
    let changed =
        player.wait_for_event(CHANGE, |event| matches!(event, Event::WorldChanged { .. }));
    let Event::WorldChanged {
        world_kind,
        zone_level,
        ..
    } = changed.await.unwrap()
    else {
        unreachable!()
    };
    assert_eq!((world_kind, zone_level), (Some(12), Some(4)));
    player.login().await.unwrap();
    loaded(&mut player).await;
    let made = skies(&harness);
    assert_eq!(made.len(), 1, "the Sky Realm, made on the first visit");
    let world = Some(libretrvd::protocol::wire_world_id(made[0].id));
    assert_eq!(player.world_id(), world);
    let definition = libretrvd::reading::parse_world_data(player.world_data().unwrap()).unwrap();
    assert_eq!(definition.name, libretrvd::protocol::SKY_DISPLAY);
    assert_eq!(player.column_manifest().unwrap().len(), 64);

    // Home and back: the next visit within its lifetime lands in the same Sky Realm.
    player.request_hub().await.unwrap();
    follow_change(&mut player, 12, 10, "").await;
    player.join_atlas(sky, level, true).await.unwrap();
    follow_change(&mut player, 10, 12, libretrvd::protocol::SKY_SCENARIO).await;
    assert_eq!(player.world_id(), world);
    assert_eq!(skies(&harness).len(), 1, "one Sky Realm");
    player.close().await;
}

/// The atlas's Shores of the Everdark item of level 12 (OBSERVED id -44), with `world.everdark`
/// on, takes a player to the Everdark, whose `WORLD_DATA` is the official one's (OBSERVED, c1101b
/// conn 8): its name, scenario, services and four zones, each with its biome, key, music,
/// lighting, effects and the shadow zone's sub-biome.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_atlas_everdark_item_takes_a_player_to_the_shores_of_the_everdark() {
    let level = libretrv_world::worlds::ZoneLevel::new(12).unwrap();
    let harness = Harness::start_with(Options {
        world_content: Some(rank_content(level)),
        adventure_stream: Some(libretrvd::MapStreamSettings { radius: 32 }),
        everdark: true,
        ..Options::default()
    })
    .await;
    let glyph = 900_000_000_000_806;
    harness.allow_and_skip(glyph, "Shadowfarer").await;
    let mut player = login(&harness, glyph).await;
    player.join_atlas(-44, 12, true).await.unwrap();
    let transfer =
        player.wait_for_event(CHANGE, |event| matches!(event, Event::WorldTransfer { .. }));
    let expected = Event::WorldTransfer {
        from_kind: Some(10),
        to_kind: Some(12),
        hub: None,
        portal_key: "adventure2portal_shadow".to_owned(),
    };
    assert_eq!(transfer.await.unwrap(), expected);
    let changed =
        player.wait_for_event(CHANGE, |event| matches!(event, Event::WorldChanged { .. }));
    let Event::WorldChanged { world_kind, .. } = changed.await.unwrap() else {
        unreachable!()
    };
    assert_eq!(world_kind, Some(12));
    player.login().await.unwrap();
    loaded(&mut player).await;
    // An adventure world of no tier, its level in its name.
    let made: Vec<_> = (harness.server().worlds().into_iter())
        .filter(|world| world.name.starts_with("everdark-12"))
        .collect();
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].kind, libretrv_store::WorldKind::Adventure);
    let world = libretrvd::reading::parse_world_data(player.world_data().unwrap()).unwrap();
    assert_eq!(
        (
            world.name.as_str(),
            world.scenario_name.as_str(),
            world.level,
            world.requirement_level
        ),
        ("$ShoresOfTheEverdark", "adventure2portal_shadow", 12, 12)
    );
    assert_eq!(world.spawn, [64, -1, -64]);
    let scenario = &world.scenario;
    assert_eq!(scenario.name, "Shores of the Everdark");
    assert_eq!(scenario.display, "$ShoresOfTheEverdark");
    assert_eq!(
        scenario.loot_tables,
        [
            "LootTable_Biome_Adventure2_Shadow",
            "LootTable_GlobalDrops",
            "LootTable_GlobalHarvesting"
        ]
    );
    let services: Vec<(&str, &str)> = (scenario.services.iter())
        .map(|(name, kind)| (name.as_str(), kind.as_str()))
        .collect();
    assert_eq!(
        services,
        [
            ("respawn_controller", "respawn_releasable"),
            ("invasion", "invasion_shadow")
        ]
    );
    assert_eq!(
        (scenario.mode, scenario.hex_size, scenario.noise_scale),
        (12, [170.0; 2], [300.0; 2])
    );
    assert_eq!(
        (scenario.jitter_factor, scenario.ring_random, scenario.f13),
        (0.85, true, Some(false))
    );
    let zones: Vec<(&str, &str, i32, &str)> = (scenario.zones.iter())
        .map(|zone| {
            (
                zone.name.as_str(),
                zone.biome.as_str(),
                zone.level,
                zone.key.as_str(),
            )
        })
        .collect();
    assert_eq!(
        zones,
        [
            (
                "$Objective_ForbiddenShadows",
                "biome/adventure2/shadow/shadow_01_groundclutter",
                12,
                "adventure2/shadow/shadow_startingarea_groundclutter"
            ),
            (
                "$Objective_ForbiddenShadows",
                "biome/adventure2/shadow/shadow_01",
                12,
                "adventure2/shadow/shadow_standard_groundclutter"
            ),
            (
                "$Objective_ShadowEmpty",
                "biome/adventure2/flood/flood_ocean_02",
                12,
                "adventure2/shadow/shadow_empty"
            ),
            (
                "$Objective_StygianSea",
                "biome/adventure2/flood/flood_ocean_lava_01",
                12,
                "adventure2/shadow/shadow_sea"
            ),
        ]
    );
    for zone in &scenario.zones {
        assert_eq!(zone.music, "Set_State_mus_biome_06");
        assert_eq!(zone.lighting, "prefabs/zonelighting/shadow");
        assert_eq!(zone.effects, "prefabs/zonefx/realitytearing");
        assert_eq!(zone.clouds, "prefabs/zoneclouds/adventure2_highlands");
    }
    let rules: Vec<(i32, i32, i32)> = (scenario.zones.iter())
        .map(|zone| (zone.rule.placement.mode(), zone.rule.a, zone.rule.b))
        .collect();
    assert_eq!(rules, [(1, -4, 0), (2, 8, 0), (2, 4, 3), (0, 16, 16)]);
    assert_eq!(scenario.zones[0].tags, ["shadow", "startingzone"]);
    assert_eq!(
        scenario.zones[1].sub_biomes,
        (vec!["biome/adventure2/shadow/shadow_flat_01".to_owned()], 2)
    );
    assert_eq!(scenario.zones[1].layers.len(), 5);
    assert_eq!(scenario.zones[0].unknown, Some((1, 1.0)));
    assert_eq!(player.column_manifest().unwrap().len(), 64);
    player.close().await;
}

/// The made-up geode hub's ground layer, below the hub's floor (y 84), so that a player on it
/// stands where only the geode hub's terrain puts it.
const GEODE_GROUND: usize = 40;

/// The entity id of the made-up geode hub's hub portal.
const GEODE_PORTAL: u64 = 6_000_001;

/// The entity ids of the geode hub's three cave portals, type 22 (OBSERVED: the official hub's,
/// in its Mining Facility; plan G0).
const CAVE_PORTALS: [u64; 3] = [54, 60, 117];

/// The cave portals' type (plan G1, `DISCOVERY_PORTAL`).
const CAVE_PORTAL: i64 = 22;

/// A made-up geode hub, as `world.geode_hub` loads one: an entry of ground columns at
/// [`GEODE_GROUND`] around the origin, with its hub portal, a whole (form-B) spawn whose placed
/// object data names the hub (type 4, hub -1), and its three cave portals (type 22), built with
/// `hub`'s players.
fn made_up_geode_hub(dir: &std::path::Path, hub: &libretrvd::HubEntry) -> libretrvd::GeodeHub {
    use libretrv_content::tables::{HUB_PORTAL, PLACED_OBJECT_COMPONENT};
    use libretrv_entity::{Body, EntityBuilder, Val};

    let blob = ground_blob(GEODE_GROUND);
    let columns: Vec<_> = [-32, -16, 0, 16]
        .into_iter()
        .flat_map(|x| [-32, -16, 0, 16].map(|z| (x, z)))
        .map(|(x, z)| libretrvd::protocol::map_column(x, z, blob.clone(), None, true))
        .collect();
    let portal = |id: u64, kind: i64| {
        let mut placed = Body::new(PLACED_OBJECT_COMPONENT).unwrap();
        placed.set_in(1, 0, Val::Int(kind)).unwrap();
        placed.set_in(1, 28, Val::Int(-1)).unwrap();
        let mut portal = EntityBuilder::new(0x4E, i64::try_from(id).unwrap());
        portal.push(&placed);
        let spawn = wire::WorldSpawnEntity {
            entity_id: Some(id),
            entity: portal.assemble().into(),
            ..Default::default()
        };
        spawn.to_raw()
    };
    let mut spawns = vec![portal(GEODE_PORTAL, HUB_PORTAL)];
    spawns.extend(CAVE_PORTALS.map(|id| portal(id, CAVE_PORTAL)));
    let path = dir.join("geode.world-shared.jsonl");
    write_shared_entry_spawns(&path, &columns, &spawns);
    let captured = libretrvd::world::content::CapturedEntryContent::load(&path).unwrap();
    libretrvd::GeodeHub {
        entry: Arc::new(hub.sibling(&captured).unwrap()),
        map_columns: None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_atlas_geode_item_takes_a_player_to_the_geode_hub_trvd_serves_and_its_portal_back() {
    let glyph = 900_000_000_000_806;
    let refused_or_transfer = |event: &Event| {
        matches!(
            event,
            Event::WorldChangeRefused { .. } | Event::WorldTransfer { .. }
        )
    };
    // Without world.geode_hub the atlas's geode join is refused, as before trvd served it.
    let harness = Harness::start().await;
    harness.allow_and_skip(glyph, "Geodian").await;
    let mut player = login(&harness, glyph).await;
    player.join_geode_hub().await.unwrap();
    let refused = player.wait_for_event(CHANGE, refused_or_transfer).await;
    let code = libretrvd::protocol::WORLD_NOT_FOUND;
    assert_eq!(refused.unwrap(), Event::WorldChangeRefused { code });
    assert_eq!(player.world_kind(), Some(10));
    player.close().await;
    drop(harness);

    // With it, the join goes as the official one did: WORLD_TRANSFER {0: 3, 2: 1, 3: 10, 4: 10,
    // 6: "geode_hub"}, then a kind-10 assignment of field 6 -1.
    let dir = tempfile::tempdir().unwrap();
    let hub = synthetic_entry();
    let geode = made_up_geode_hub(dir.path(), &hub);
    let harness = Harness::start_with(Options {
        content: Some(hub),
        geode_hub: Some(geode),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(glyph, "Geodian").await;
    let mut player = login(&harness, glyph).await;
    let hub = player.world_id();
    player.join_geode_hub().await.unwrap();
    let transfer = player.wait_for_event(CHANGE, refused_or_transfer).await;
    let expected = Event::WorldTransfer {
        from_kind: Some(10),
        to_kind: Some(10),
        hub: Some(libretrvd::protocol::TRANSFER_GEODE_HUB),
        portal_key: libretrvd::protocol::GEODE_PORTAL_KEY.to_owned(),
    };
    assert_eq!(transfer.unwrap(), expected);
    let changed =
        player.wait_for_event(CHANGE, |event| matches!(event, Event::WorldChanged { .. }));
    let Event::WorldChanged {
        world_kind,
        zone_level,
        ..
    } = changed.await.unwrap()
    else {
        unreachable!()
    };
    assert_eq!((world_kind, zone_level), (Some(10), Some(-1)));

    // The next world login enters the geode hub, made on that visit, on its own ground.
    player.login().await.unwrap();
    let geodes: Vec<_> = (harness.server().worlds().into_iter())
        .filter(|world| world.kind == libretrv_store::WorldKind::GeodeHub)
        .collect();
    assert_eq!(geodes.len(), 1, "the geode hub, made on the first visit");
    let geode = Some(libretrvd::protocol::wire_world_id(geodes[0].id));
    assert_eq!(player.world_id(), geode);
    let at = player.own_position().unwrap();
    let ground = f32::from(u8::try_from(GEODE_GROUND + 1).unwrap());
    assert!(
        (at.y - ground).abs() < 0.01 && at.x.abs() < 32.0 && at.z.abs() < 32.0,
        "{at:?}"
    );
    loaded(&mut player).await;

    // Its cave portals are cancelled, world.geode_caves being off (on, they lead into the caves:
    // the test below).
    for (counter, id) in (2..).zip(CAVE_PORTALS) {
        player
            .begin_interaction(i64::try_from(id).unwrap(), counter, "")
            .await
            .unwrap();
        let cancel = |event: &Event| matches!(event, Event::NetEvent { name: Some(name), .. } if name == "CancelInteractionRPC");
        assert!(player.wait_for_event(CHANGE, cancel).await.is_ok(), "{id}");
    }

    // Its captured hub portal takes the player back to the hub.
    let portal = i64::try_from(GEODE_PORTAL).unwrap();
    player.begin_interaction(portal, 1, "").await.unwrap();
    follow_change(&mut player, 10, 10, "").await;
    assert_eq!(player.world_id(), hub);
    player.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_geode_hub_cave_portal_takes_a_player_into_its_cave_once_caves_are_on() {
    let glyph = 900_000_000_000_807;
    let dir = tempfile::tempdir().unwrap();
    let cancel = |event: &Event| matches!(event, Event::NetEvent { name: Some(name), .. } if name == "CancelInteractionRPC");
    let portal = i64::try_from(CAVE_PORTALS[0]).unwrap();
    for kits in [None, Some(Arc::default())] {
        let archive = kits.is_some();
        let hub = synthetic_entry();
        let harness = Harness::start_with(Options {
            content: Some(Arc::clone(&hub)),
            geode_hub: Some(made_up_geode_hub(dir.path(), &hub)),
            geode_caves: true,
            cave_kits: kits,
            ..Options::default()
        })
        .await;
        harness.allow_and_skip(glyph, "Geodian").await;
        let mut player = login(&harness, glyph).await;
        player.join_geode_hub().await.unwrap();
        follow_geode(&mut player).await;
        player.begin_interaction(portal, 2, "").await.unwrap();
        if !archive {
            // No archive: refused at the portal (NoArchive), no transfer.
            assert!(player.wait_for_event(CHANGE, cancel).await.is_ok());
            player.close().await;
            continue;
        }
        // Into cave a: WORLD_TRANSFER {1: 1, 2: 1, 3: 10, 4: 16, 6: geode_cave_a}, a kind-16 world.
        let transfer = player
            .wait_for_event(CHANGE, |event| matches!(event, Event::WorldTransfer { .. }))
            .await
            .unwrap();
        let expected = Event::WorldTransfer {
            from_kind: Some(10),
            to_kind: Some(16),
            hub: Some(libretrvd::protocol::TRANSFER_GEODE_HUB),
            portal_key: "geode_cave_a".to_owned(),
        };
        assert_eq!(transfer, expected);
        let changed = player
            .wait_for_event(CHANGE, |event| matches!(event, Event::WorldChanged { .. }))
            .await
            .unwrap();
        assert!(matches!(
            changed,
            Event::WorldChanged {
                world_kind: Some(16),
                ..
            }
        ));
        player.login().await.unwrap();
        assert_eq!(player.world_kind(), Some(16));
        let at = player.own_position().unwrap();
        assert!(
            (at.x - 32.5).abs() < 0.01 && (at.z - 31.5).abs() < 0.01,
            "{at:?}"
        );
        player.close().await;
    }
}

/// Follows a join of the geode hub through its transfer and login.
async fn follow_geode(player: &mut Session) {
    let transfer = |event: &Event| matches!(event, Event::WorldTransfer { .. });
    player.wait_for_event(CHANGE, transfer).await.unwrap();
    let changed = |event: &Event| matches!(event, Event::WorldChanged { .. });
    player.wait_for_event(CHANGE, changed).await.unwrap();
    player.login().await.unwrap();
    loaded(player).await;
}

/// The Drowned World by the atlas (notes/water/plan.md D1b tests 1 and 3, as far as the synthetic
/// hub entry shows them), with `world.drowned` on: from the hub its level-12 item (OBSERVED id
/// −25) gives `WORLD_TRANSFER` 10 → 12 with the flood key and `NM_WORLD_INFO` {f4 12, f6 12, f7 32};
/// the entry opens no Welcome screen and the frame after the own line holds the own 0x36 and
/// 0x2F0, this world last among the recent ones. Its level-6 item from inside sends the own
/// `Confirm` and the transfer 12 → 12 in one frame; its level-13 item is refused without Light;
/// the game menu brings the player home.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_atlas_takes_a_player_into_the_drowned_world_across_its_levels_and_home() {
    let harness = Harness::start_with(Options {
        world_content: Some(rank_content(ZoneLevel::new(13).unwrap())),
        adventure_stream: Some(libretrvd::MapStreamSettings { radius: 32 }),
        drowned: true,
        ..Options::default()
    })
    .await;
    let tap = Tap::start(&harness, untouched()).await;
    let glyph = 900_000_000_000_807;
    harness.allow_and_skip(glyph, "Seafarer").await;
    let mut player = login_with(tap.as_addr(), client_config(glyph)).await;
    let flood = "adventure2portal_flood";

    player.join_atlas(-25, 12, true).await.unwrap();
    let transfer =
        player.wait_for_event(CHANGE, |event| matches!(event, Event::WorldTransfer { .. }));
    let expected = Event::WorldTransfer {
        from_kind: Some(10),
        to_kind: Some(12),
        hub: None,
        portal_key: flood.to_owned(),
    };
    assert_eq!(transfer.await.unwrap(), expected);
    let changed =
        player.wait_for_event(CHANGE, |event| matches!(event, Event::WorldChanged { .. }));
    let Event::WorldChanged {
        world_kind,
        zone_level,
        ..
    } = changed.await.unwrap()
    else {
        unreachable!()
    };
    assert_eq!((world_kind, zone_level), (Some(12), Some(12)));
    let info = (tap.messages(Leg::As, Dir::ToClient).iter()).find_map(|message| {
        let nm = wire::NetNm::from_raw(message).ok()?;
        match nm.inner().ok()? {
            wire::NetNmInner::NmWorldInfo(info) if info.unknown_6 == Some(12) => Some(info),
            _ => None,
        }
    });
    let info = info.expect("the Drowned World's assignment");
    assert_eq!((info.world_kind, info.unknown_7), (Some(12), Some(32)));
    player.login().await.unwrap();
    loaded(&mut player).await;
    let world = player.world_id().unwrap();
    let made: Vec<_> = (harness.server().worlds().into_iter())
        .filter(|world| world.name.starts_with("drowned-12"))
        .collect();
    assert_eq!(made.len(), 1);
    // Its entry: no OnLoginBonus; after the own line the own 0x36 {f1 true} and 0x2F0 with this
    // world last.
    let own = player.own_entity_id().unwrap();
    let entry = entry_messages(&tap, wire::WorldLocalPlayerLoaded::TYPE_ID);
    let names: Vec<String> = support::store::events_of(&entry)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert!(
        !names.iter().any(|name| name == "OnLoginBonus"),
        "{names:?}"
    );
    let touch = entry.iter().find_map(|message| {
        let update = wire::WorldEntityUpdate::from_raw(message).ok()?;
        let run = message.field(1)?.value.as_bytes()?;
        let view = libretrv_entity::UpdateView::parse(run).ok()?;
        (update.entity_or_container_id == own.cast_signed()).then_some(())?;
        let gate = view.component(0x36)?.field(1);
        let recent = view.component(0x2f0)?.field(0);
        Some((gate, recent))
    });
    let (gate, recent) = touch.expect("the own 0x36 and 0x2F0 after the own line");
    assert_eq!(gate, Some(libretrv_entity::Val::Bool(true)));
    let Some(libretrv_entity::Val::List(recent)) = recent else {
        panic!("{recent:?}")
    };
    assert_eq!(recent.last(), Some(&libretrv_entity::Val::I64(world)));

    // Another level from inside: the own Confirm, then the transfer 12 → 12, in one frame.
    player.join_atlas(-19, 6, true).await.unwrap();
    follow_change(&mut player, 12, 12, flood).await;
    let frame = (tap.frames().into_iter())
        .filter(|frame| frame.leg == Leg::World && frame.dir == Dir::ToClient)
        .find(|frame| {
            (frame.messages.iter()).any(|message| {
                wire::WorldTransfer::from_raw(message)
                    .is_ok_and(|transfer| transfer.from_world_kind == Some(12))
            })
        });
    let frame = frame.expect("the level switch's transfer");
    let types: Vec<u32> = frame
        .messages
        .iter()
        .map(|message| message.type_id)
        .collect();
    assert_eq!(
        types,
        [wire::WorldNetEvent::TYPE_ID, wire::WorldTransfer::TYPE_ID]
    );
    let confirm = wire::WorldNetEvent::from_raw(&frame.messages[0]).unwrap();
    assert_eq!(confirm.event_name, "Confirm");
    assert_ne!(player.world_id(), Some(world));

    // Level 13 asks for Light, which a player without gear lacks.
    player.join_atlas(-26, 13, true).await.unwrap();
    let refused = player.wait_for_event(CHANGE, |event| {
        matches!(
            event,
            Event::WorldChangeRefused { .. } | Event::WorldTransfer { .. }
        )
    });
    let code = libretrvd::protocol::WORLD_REQUIREMENTS_NOT_MET;
    assert_eq!(refused.await.unwrap(), Event::WorldChangeRefused { code });

    // Home.
    player.request_hub().await.unwrap();
    follow_change(&mut player, 12, 10, "").await;
    player.close().await;
}

/// The Cursed Skylands (notes/sky/plan.md U4 test 1): atlas id -29 from the hub takes a player
/// to a level-8 Skylands with the transfer form and NM_WORLD_INFO f6 8, its entry tells its
/// services in the file's order (the 27 of the Drowned World's, `libretrv_world`'s test), and the
/// recall goes home by the hub form.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_atlas_takes_a_player_into_the_cursed_skylands_and_home() {
    let level = ZoneLevel::new(8).unwrap();
    let harness = Harness::start_with(Options {
        world_content: Some(rank_content(level)),
        adventure_stream: Some(libretrvd::MapStreamSettings { radius: 32 }),
        skylands: true,
        ..Options::default()
    })
    .await;
    let tap = Tap::start(&harness, untouched()).await;
    let glyph = 900_000_000_000_808;
    harness.allow_and_skip(glyph, "Skyfarer").await;
    let mut player = login_with(tap.as_addr(), client_config(glyph)).await;

    player.join_atlas(-29, 8, true).await.unwrap();
    follow_change(&mut player, 10, 12, "adventure2portal_highlands").await;
    let info = (tap.messages(Leg::As, Dir::ToClient).iter()).find_map(|message| {
        let nm = wire::NetNm::from_raw(message).ok()?;
        match nm.inner().ok()? {
            wire::NetNmInner::NmWorldInfo(info) if info.unknown_6 == Some(8) => Some(info),
            _ => None,
        }
    });
    assert_eq!(info.expect("the Skylands' assignment").world_kind, Some(12));
    let made = (harness.server().worlds().into_iter())
        .filter(|world| world.name.starts_with("skylands-8"))
        .count();
    assert_eq!(made, 1);
    let entry = entry_messages(&tap, wire::WorldServiceState::TYPE_ID);
    let names: Vec<Option<String>> = (entry.iter())
        .filter_map(|message| wire::WorldServiceState::from_raw(message).ok())
        .map(|service| service.service_name)
        .collect();
    let key = libretrv_world::worlds::WorldKey::of(libretrv_world::worlds::adventure2::SKYLANDS);
    let services = &key.unwrap().file().entry.services;
    assert_eq!(services.len(), 27);
    // The test hub's entry holds few services: those it tells come in the file's order.
    let mut order = services.iter();
    assert!(!names.is_empty(), "no service told");
    for name in &names {
        assert!(
            order.any(|service| service == name),
            "{name:?} out of order"
        );
    }

    player.request_hub().await.unwrap();
    follow_change(&mut player, 12, 10, "").await;
    player.close().await;
}

/// The messages to the client on the world connection whose entry held the first message of
/// `type_id`, from that message on.
fn entry_messages(tap: &Tap, type_id: u32) -> Vec<libretrv_codec::RawMessage> {
    let frames: Vec<_> = (tap.frames().into_iter())
        .filter(|frame| frame.leg == Leg::World && frame.dir == Dir::ToClient)
        .collect();
    let conns: Vec<u32> = frames.iter().map(|frame| frame.conn).collect();
    let last = *conns.last().unwrap();
    let messages: Vec<_> = (frames.into_iter())
        .filter(|frame| frame.conn == last)
        .flat_map(|frame| frame.messages)
        .collect();
    let at = messages
        .iter()
        .position(|message| message.type_id == type_id);
    messages[at.expect("the entry")..].to_vec()
}
