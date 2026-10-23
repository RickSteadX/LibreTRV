//! In game against the scripted fake server: typed events in the observed forms, movement, the
//! class switch, liveness answers, the logout notice, disconnects, deadlines and cancel safety.

mod support;

use std::net::SocketAddr;
use std::time::Duration;

use bytes::Bytes;
use support::{
    ENTITY, FakeServer, LoggedIn, SPAWN, class_component, class_replies, config, entity_update,
    keepalive, mapdata_ping, moved, player_full_data, player_removed, raw, serve_login, world_info,
};
use trove_client::choices::{self, msgs};
use trove_client::{
    ClientConfig, ClientError, Conn, Event, KeepalivePolicy, Logout, Movement, NetParam, Session,
    Stage, Vec3, guard,
};
use trove_codec::{Message, RawField, RawValue};

const OTHER: u64 = 77;
const WAIT: Duration = Duration::from_secs(5);

async fn session_for(as_addr: SocketAddr, config: ClientConfig) -> Session {
    let target = guard::resolve(&as_addr.to_string(), Duration::from_secs(1))
        .await
        .expect("loopback passes the guard");
    Session::new(target, support::test_keys(), config).expect("session")
}

/// Logs in against a fresh fake server; returns the session, the server's connections and the
/// server (to keep its listeners alive).
async fn in_game(config: ClientConfig) -> (Session, LoggedIn, FakeServer) {
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr();
    let script = tokio::spawn(async move {
        let seen = serve_login(&server).await;
        (server, seen)
    });
    let mut session = session_for(as_addr, config).await;
    session.login().await.expect("login");
    let (server, seen) = script.await.expect("server script");
    (session, seen, server)
}

/// A non-player spawn with an asset path and an entity blob at `position` (game §5).
fn spawn_of(entity: u64, position: Vec3) -> trove_codec::RawMessage {
    let mut blob = support::entity_blob(entity, position);
    blob[0] = 0x4e;
    msgs::WorldSpawnEntity {
        entity_id: Some(entity),
        entity: Bytes::from(blob),
        asset_path: Some("example/asset".to_owned()),
        cell_x: Some(16),
        cell_y: Some(80),
        cell_z: None,
        ..Default::default()
    }
    .to_raw()
}

#[tokio::test]
async fn others_arrive_move_switch_class_and_leave() {
    let (mut session, mut li, _server) = in_game(config()).await;
    assert_eq!(session.own_entity_id(), Some(ENTITY));
    assert_eq!(session.own_position(), Some(SPAWN));

    // Another player arrives, moves, switches class and leaves; a world entity comes and goes;
    // the server also sends a type the schema set does not know.
    let position = Vec3::new(70.5, 85.0, 60.5);
    let velocity = Vec3::new(0.0, 0.0, 4.0);
    li.world
        .send_frame(trove_frame::Flag::Plain, &[player_full_data(OTHER, SPAWN)])
        .await;
    li.world
        .send_frame(
            trove_frame::Flag::Deflated,
            &[
                moved(OTHER, position, velocity),
                entity_update(OTHER, class_component(7)),
                spawn_of(90, Vec3::new(1.5, 2.0, 3.5)),
                raw(0x0BAD_F00D, vec![RawField::bytes(1, vec![1u8; 20])]),
                raw(
                    msgs::WorldEntityPosition::TYPE_ID,
                    vec![RawField::uint(0, 90), RawField::uint(1, 16)],
                ),
                player_removed(OTHER),
            ],
        )
        .await;

    let mut events = Vec::new();
    while events.len() < 7 {
        events.push(session.next_event(WAIT).await.expect("event"));
    }
    assert_eq!(
        events[0],
        Event::PlayerArrived {
            entity_id: OTHER,
            position: Some(SPAWN),
            is_self: false
        }
    );
    assert_eq!(
        events[1],
        Event::EntityMoved {
            entity_id: OTHER,
            position: Some(position),
            velocity: Some(velocity),
            rotation: Some([0.0, 0.0, 0.0, 1.0]),
            is_self: false,
        }
    );
    assert_eq!(
        events[2],
        Event::ClassChanged {
            entity_id: OTHER,
            class: Some(7),
            is_self: false,
        }
    );
    assert_eq!(
        events[3],
        Event::EntitySpawned {
            entity_id: Some(90),
            asset_path: Some("example/asset".to_owned()),
            position: Some(Vec3::new(1.5, 2.0, 3.5)),
            is_self: false,
        }
    );
    assert!(matches!(
        events[4],
        Event::Unknown { conn: Conn::World, type_id: 0x0BAD_F00D, len } if len > 20
    ));
    assert_eq!(
        events[5],
        Event::EntityLeft {
            entity_id: 90,
            cell: [16, 0, 0],
            is_self: false
        }
    );
    assert_eq!(
        events[6],
        Event::PlayerLeft {
            entity_id: OTHER,
            is_self: false
        }
    );
    assert!(
        events
            .iter()
            .filter(|e| !matches!(e, Event::Unknown { .. }))
            .all(Event::is_other_entity)
    );
    let json = serde_json::to_string(&events).expect("events serialize");
    assert!(json.contains(r#""event":"player_arrived""#), "{json}");

    // The server drops the world connection: one Disconnected event, then the session is over.
    li.world.close().await;
    let event = session.next_event(WAIT).await.expect("disconnect");
    assert!(
        matches!(
            &event,
            Event::Disconnected { conn: Conn::World, session_ended: true, reason } if reason.contains("closed")
        ),
        "{event:?}"
    );
    assert!(!session.is_in_game(), "the session is over");
    assert!(matches!(
        session.next_event(WAIT).await,
        Err(ClientError::Ended)
    ));
    assert!(matches!(
        session.send_movement(&Movement::default()).await,
        Err(ClientError::Ended)
    ));
    session.close().await;
}

#[tokio::test]
async fn movement_goes_out_as_movement_update() {
    let (mut session, mut li, _server) = in_game(config()).await;
    let start = session.own_position().expect("the spawn");
    let mut sent = Vec::new();
    for i in 1..=3 {
        let step = Movement {
            position: Vec3::new(start.x, start.y, start.z + i as f32),
            velocity: Vec3::new(0.0, 0.0, 5.0),
        };
        session.send_movement(&step).await.expect("movement");
        sent.push(step);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(session.own_position(), Some(sent[2].position));
    let mut clocks = Vec::new();
    for step in &sent {
        let got = li.world.expect(msgs::WorldNetEvent::TYPE_ID).await;
        assert_eq!(got.flag, trove_frame::Flag::Plain);
        assert_eq!(
            got.bytes.len(),
            72,
            "73 B in S1 with a three-byte entity id"
        );
        let event = msgs::WorldNetEvent::from_raw(&got.raw).expect("typed");
        assert_eq!(event.entity_id, ENTITY);
        assert_eq!(event.event_name, "MovementUpdate");
        assert_eq!(event.event_constant, Some(28));
        let params = trove_codec::netevent::parse_params(&event.params.bytes).expect("params");
        assert_eq!(params.len(), 4);
        assert_eq!(params[0], NetParam::Vec3f(step.position.to_array()));
        assert_eq!(params[1], NetParam::Vec3f(step.velocity.to_array()));
        let (NetParam::F64(clock), NetParam::F32(interval)) = (&params[2], &params[3]) else {
            panic!("clock and interval: {params:?}");
        };
        assert!(*interval > 0.0);
        clocks.push(*clock);
    }
    assert!(clocks.windows(2).all(|w| w[1] > w[0]), "{clocks:?}");

    // The server confirms a step with Confirm(f64), which the client hands out as an event.
    li.world
        .send_deflated(&choices::net_event(
            ENTITY,
            &trove_client::NetEvent {
                name: "Confirm".to_owned(),
                params: vec![NetParam::F64(clocks[0])],
                constant: Some(28),
            },
        ))
        .await;
    assert_eq!(
        session.next_event(WAIT).await.expect("event"),
        Event::NetEvent {
            entity_id: Some(ENTITY),
            name: Some("Confirm".to_owned()),
            params_len: 9,
        }
    );
    session.close().await;
}

#[tokio::test]
async fn liveness_is_answered_as_the_real_client_does() {
    let (mut session, mut li, _server) = in_game(config()).await;

    // An AS keepalive gets the clock ping, and the server's answer is taken.
    li.as_conn.send(&keepalive()).await;
    assert_eq!(
        session.next_event(WAIT).await.expect("event"),
        Event::Keepalive {
            conn: Conn::As,
            answered: true
        }
    );
    let ping = li.as_conn.expect(msgs::AuthPing::TYPE_ID).await;
    assert_eq!(ping.flag, trove_frame::Flag::Plain);
    assert_eq!(ping.bytes.len(), 18);
    let clock = choices::ping_clock(&ping.raw).expect("a wire-5 clock");
    li.as_conn.send(&choices::auth_ping(clock + 0.01)).await;
    assert_eq!(
        session.next_event(WAIT).await.expect("event"),
        Event::PingAnswered {
            clock: Some(clock + 0.01)
        }
    );

    // Map-data pings are echoed byte for byte, the empty first one and the later ones.
    for seconds in [None, Some(0.25)] {
        let ping = mapdata_ping(seconds);
        li.mapdata.send_deflated(&ping).await;
        assert_eq!(
            session.next_event(WAIT).await.expect("event"),
            Event::MapDataPing { answered: true }
        );
        let echo = li.mapdata.expect(msgs::MapdataPing::TYPE_ID).await;
        assert_eq!(echo.bytes.as_ref(), ping.encode().expect("encodes"));
    }

    // A keepalive on the world connection is reported, not answered: S1 has none there.
    li.world.send(&keepalive()).await;
    assert_eq!(
        session.next_event(WAIT).await.expect("event"),
        Event::Keepalive {
            conn: Conn::World,
            answered: false
        }
    );
    li.world.expect_nothing(Duration::from_millis(150)).await;
    li.as_conn.expect_nothing(Duration::from_millis(10)).await;
    session.close().await;
}

#[tokio::test]
async fn liveness_can_be_ignored_as_p1_does() {
    let mut config = config();
    config.keepalive = KeepalivePolicy::Ignore;
    let (mut session, mut li, _server) = in_game(config).await;
    li.as_conn.send(&keepalive()).await;
    li.mapdata.send_deflated(&mapdata_ping(Some(0.5))).await;
    let mut events = vec![
        session.next_event(WAIT).await.expect("event"),
        session.next_event(WAIT).await.expect("event"),
    ];
    events.sort_by_key(|e| format!("{e:?}"));
    assert_eq!(
        events,
        [
            Event::Keepalive {
                conn: Conn::As,
                answered: false
            },
            Event::MapDataPing { answered: false },
        ]
    );
    li.as_conn.expect_nothing(Duration::from_millis(150)).await;
    li.mapdata.expect_nothing(Duration::from_millis(10)).await;
    session.close().await;
}

#[tokio::test]
async fn the_class_switch_ends_with_the_servers_replies() {
    let (mut session, mut li, _server) = in_game(config()).await;

    // SetClass with the wire number of icemage (choices::CLASS_NUMBERS), the own entity as actor.
    session.switch_class(6).await.expect("SetClass");
    let sent = li.world.expect(msgs::WorldNetEvent::TYPE_ID).await;
    let event = msgs::WorldNetEvent::from_raw(&sent.raw).expect("typed");
    assert_eq!(event.entity_id, ENTITY);
    assert_eq!(event.event_name, "SetClass");
    assert_eq!(event.event_constant, Some(10));
    assert_eq!(event.params.bytes.as_ref(), [0x00, 0x0c, 0x02, 0x00]);

    // The official replies, to the switcher only, in one frame.
    li.world
        .send_frame(trove_frame::Flag::Deflated, &class_replies(ENTITY, 6))
        .await;
    let events: Vec<Event> = [
        session.next_event(WAIT).await.expect("event"),
        session.next_event(WAIT).await.expect("event"),
        session.next_event(WAIT).await.expect("event"),
    ]
    .into();
    assert!(
        matches!(&events[0], Event::NetEvent { entity_id: Some(ENTITY), name: Some(name), .. } if name == "PlayInitSound"),
        "{events:?}"
    );
    assert_eq!(
        events[1],
        Event::ClassChanged {
            entity_id: ENTITY,
            class: Some(6),
            is_self: true,
        }
    );
    assert!(!events[1].is_other_entity());
    assert!(
        matches!(&events[2], Event::NetEvent { name: Some(name), .. } if name == "OnSubclassChangeComplete"),
        "{events:?}"
    );

    // Any other event goes out with typed parameters and comes back generic.
    let mode = trove_client::NetEvent {
        name: "SetMode".to_owned(),
        params: vec![NetParam::Int(1)],
        constant: Some(47),
    };
    session.send_net_event(&mode).await.expect("SetMode");
    let sent = li.world.expect(msgs::WorldNetEvent::TYPE_ID).await;
    let event = msgs::WorldNetEvent::from_raw(&sent.raw).expect("typed");
    assert_eq!(
        (event.event_name.as_str(), event.event_constant),
        ("SetMode", Some(47))
    );
    assert_eq!(event.params.bytes.as_ref(), [0x00, 0x02]);
    session.close().await;
}

#[tokio::test]
async fn events_from_world_load_are_kept_and_self_is_recognised() {
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr();
    let script = tokio::spawn(async move {
        use support::{
            as_handshake, as_login, assign, entry_frame, joins, login_finished, mapdata_ack,
            world_data, world_handshake, world_login_request,
        };
        let mut as_conn = server.accept_as().await;
        as_handshake(&mut as_conn).await;
        as_login(&mut as_conn, &assign(&server)).await;
        let mut world = server.accept_world().await;
        world_handshake(&mut world).await;
        world_login_request(&mut world).await;
        world.send_deflated(&login_finished()).await;
        let mut mapdata = server.accept_world().await;
        mapdata_ack(&mut mapdata).await;
        joins(&mut world).await;
        // A spawn before WORLD_DATA is dropped (P1); after it, spawns are kept, even before the
        // client knows its own entity.
        world.send_deflated(&spawn_of(1, Vec3::default())).await;
        world
            .send_frame(
                trove_frame::Flag::Deflated,
                &[
                    world_data(),
                    spawn_of(ENTITY, Vec3::default()),
                    spawn_of(OTHER, Vec3::default()),
                ],
            )
            .await;
        mapdata
            .send(&raw(msgs::WorldMapData::TYPE_ID, vec![]))
            .await;
        world.expect(msgs::WorldReady::TYPE_ID).await;
        world
            .send_frame(trove_frame::Flag::Deflated, &entry_frame(ENTITY))
            .await;
        (server, as_conn, world, mapdata)
    });
    let mut session = session_for(as_addr, config()).await;
    session.login().await.expect("login");
    let first = session.next_event(WAIT).await.expect("event");
    let second = session.next_event(WAIT).await.expect("event");
    assert!(
        matches!(
            first,
            Event::EntitySpawned {
                entity_id: Some(ENTITY),
                is_self: true,
                ..
            }
        ),
        "{first:?}"
    );
    assert!(
        matches!(
            second,
            Event::EntitySpawned {
                entity_id: Some(OTHER),
                is_self: false,
                ..
            }
        ),
        "{second:?}"
    );
    assert!(
        session
            .trace()
            .notes()
            .any(|(_, n)| n.contains("WORLD_SPAWN_ENTITY before the first WORLD_DATA"))
    );
    let _ = script.await.expect("script");
    session.close().await;
}

#[tokio::test]
async fn deadlines_and_timeouts_while_idle() {
    let (mut session, _li, _server) = in_game(config()).await;
    let started = tokio::time::Instant::now();
    let polled = session
        .poll_event_for(Duration::from_millis(100))
        .await
        .expect("no error");
    assert_eq!(polled, None);
    assert!(started.elapsed() >= Duration::from_millis(100));
    let error = session
        .next_event(Duration::from_millis(50))
        .await
        .expect_err("nothing came");
    assert!(error.is_timeout(), "{error}");
    let error = session
        .wait_for_event(Duration::from_millis(50), |_| true)
        .await
        .expect_err("nothing came");
    assert!(error.is_timeout());
    // Still usable afterwards.
    assert!(session.is_in_game());
    session.close().await;
}

#[tokio::test]
async fn polling_is_cancel_safe_under_select() {
    let (mut session, li, _server) = in_game(config()).await;
    // Map data stays open: its end would be an event of its own.
    let LoggedIn {
        mut as_conn,
        mut world,
        mapdata,
        ..
    } = li;
    let feeder = tokio::spawn(async move {
        for i in 0..40u64 {
            world
                .send_deflated(&moved(
                    OTHER,
                    Vec3::new(i as f32, 0.0, 0.0),
                    Vec3::default(),
                ))
                .await;
            if i % 10 == 0 {
                as_conn.send(&keepalive()).await;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        (as_conn, world)
    });
    // Interleave movement ticks with polling, as trove-hc walk does; a tick cancels the poll.
    let mut ticker = tokio::time::interval(Duration::from_millis(3));
    let mut seen = Vec::new();
    let mut keepalives = 0;
    let mut sent = 0;
    while seen.len() < 40 {
        tokio::select! {
            event = session.next_event(WAIT) => match event.expect("event") {
                Event::EntityMoved { position: Some(position), .. } => seen.push(position.x as u64),
                Event::Keepalive { answered: true, .. } => keepalives += 1,
                other => panic!("unexpected {other:?}"),
            },
            _ = ticker.tick() => {
                session
                    .send_movement(&Movement { position: Vec3::new(sent as f32, 0.0, 0.0), ..Movement::default() })
                    .await
                    .expect("movement");
                sent += 1;
            }
        }
    }
    assert_eq!(
        seen,
        (0..40).collect::<Vec<u64>>(),
        "no event lost or reordered"
    );
    // The last keepalive's event may still be queued.
    while keepalives < 4 {
        match session.next_event(WAIT).await.expect("event") {
            Event::Keepalive { answered: true, .. } => keepalives += 1,
            other => panic!("unexpected {other:?}"),
        }
    }
    let (mut as_conn, mut world) = feeder.await.expect("feeder");
    // Every movement and every ping arrived intact (a torn frame would break the stream).
    let mut moves = 0;
    while let Some(got) = world.next_message(Duration::from_millis(300)).await {
        assert_eq!(got.raw.type_id, msgs::WorldNetEvent::TYPE_ID);
        moves += 1;
    }
    let mut pings = 0;
    while let Some(got) = as_conn.next_message(Duration::from_millis(100)).await {
        assert_eq!(got.raw.type_id, msgs::AuthPing::TYPE_ID);
        pings += 1;
    }
    assert_eq!(moves, sent);
    assert_eq!(pings, 4);
    session.close().await;
    drop(mapdata);
}

#[tokio::test]
async fn mapdata_closing_does_not_end_the_session() {
    let (mut session, mut li, _server) = in_game(config()).await;
    li.mapdata.close().await;
    let event = session.next_event(WAIT).await.expect("event");
    assert!(
        matches!(
            event,
            Event::Disconnected {
                conn: Conn::MapData,
                session_ended: false,
                ..
            }
        ),
        "{event:?}"
    );
    li.world.send(&player_full_data(OTHER, SPAWN)).await;
    assert!(matches!(
        session.next_event(WAIT).await.expect("event"),
        Event::PlayerArrived { .. }
    ));
    assert!(session.is_in_game());
    session.close().await;
}

#[tokio::test]
async fn the_as_closing_in_game_ends_the_session() {
    let (mut session, li, _server) = in_game(config()).await;
    li.as_conn.close().await;
    let event = session.next_event(WAIT).await.expect("event");
    assert!(
        matches!(
            event,
            Event::Disconnected {
                conn: Conn::As,
                session_ended: true,
                ..
            }
        ),
        "{event:?}"
    );
    // Regression: `is_in_game` stayed true after the server had ended the session.
    assert!(!session.is_in_game(), "the session is over");
    assert!(matches!(
        session.next_event(WAIT).await,
        Err(ClientError::Ended)
    ));
    // No AS connection, no notice: the close is still clean on the others.
    session.close().await;
}

#[tokio::test]
async fn a_log_off_sends_its_notice_and_abandoning_sends_none() {
    let (session, mut li, _server) = in_game(config()).await;
    let server_side = tokio::spawn(async move {
        let notice = li.as_conn.expect(msgs::AuthLogout::TYPE_ID).await;
        // Nothing goes out on world or map data first (login §3.4).
        li.world.expect_nothing(Duration::from_millis(50)).await;
        li.mapdata.expect_nothing(Duration::from_millis(10)).await;
        notice
    });
    session.logout(Logout::LogOff).await;
    let notice = server_side.await.expect("server side");
    assert_eq!(
        notice.bytes.as_ref(),
        [0x07, 0, 0, 0, 0x8d, 0x77, 0xfa, 0x0d, 0x03, 0x02, 0x0f],
        "AUTH_LOGOUT {{0: 2}}, as at the log off in S1"
    );

    let (session, mut li, _server) = in_game(config()).await;
    let summary = session.abandon().await;
    assert_eq!(summary.stage, Stage::InGame);
    li.as_conn.expect_nothing(Duration::from_millis(100)).await;
}

#[tokio::test]
async fn a_new_world_address_in_game_is_reported_not_followed() {
    let (mut session, mut li, _server) = in_game(config()).await;
    li.as_conn.send(&world_info("127.0.0.1:40001")).await;
    let event = session.next_event(WAIT).await.expect("event");
    assert_eq!(
        event,
        Event::WorldReassigned {
            address: "127.0.0.1:40001".to_owned()
        }
    );
    assert!(matches!(
        session.next_event(WAIT).await.expect("event"),
        Event::Message {
            conn: Conn::As,
            name: "NET_NM",
            ..
        }
    ));
    assert_ne!(
        session.world_address().map(ToString::to_string).as_deref(),
        Some("127.0.0.1:40001")
    );
    session.close().await;
}

#[tokio::test]
async fn an_xc_challenge_in_game_is_an_error() {
    let (mut session, mut li, _server) = in_game(config()).await;
    li.world
        .send(&raw(
            msgs::WorldXcChallenge::TYPE_ID,
            vec![RawField::new(0, RawValue::Varint(3))],
        ))
        .await;
    let error = session.next_event(WAIT).await.expect_err("challenge");
    assert!(
        matches!(error, ClientError::XcChallenge { conn: Conn::World }),
        "{error}"
    );
    assert!(matches!(
        session.next_event(WAIT).await,
        Err(ClientError::Ended)
    ));
    // Nothing answers it.
    li.world.expect_nothing(Duration::from_millis(100)).await;
    session.abandon().await;
}

#[tokio::test]
async fn events_and_movement_need_the_login_first() {
    let server = FakeServer::bind().await;
    let mut session = session_for(server.as_addr(), config()).await;
    assert!(matches!(
        session.next_event(Duration::from_millis(10)).await,
        Err(ClientError::WrongStage {
            stage: Stage::AsConnect,
            ..
        })
    ));
    assert!(matches!(
        session.send_movement(&Movement::default()).await,
        Err(ClientError::WrongStage { .. })
    ));
    assert!(matches!(
        session.switch_class(1).await,
        Err(ClientError::WrongStage { .. })
    ));
}
