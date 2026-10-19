//! In game against the scripted fake server: typed events, movement, keepalive answers,
//! disconnects, deadlines and cancel safety.

mod support;

use std::net::SocketAddr;
use std::time::Duration;

use support::{ENTITY, FakeServer, LoggedIn, config, nm_with_texts, raw, serve_login};
use trove_client::choices::{self, msgs};
use trove_client::{
    ClientConfig, ClientError, Conn, Event, KeepalivePolicy, Movement, Session, Stage, Vec3, guard,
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

fn spawn_of(entity: u64) -> trove_codec::RawMessage {
    raw(
        msgs::WorldSpawnEntity::TYPE_ID,
        vec![
            RawField::uint(0, entity),
            RawField::text(2, "player"),
            RawField::int(3, 10),
            RawField::uint(4, 64),
            RawField::int(5, -20),
        ],
    )
}

#[tokio::test]
async fn other_players_events_movement_and_keepalives() {
    let (mut session, mut li, _server) = in_game(config()).await;
    assert_eq!(session.own_entity_id(), Some(ENTITY));

    // The server tells about another player, then chatters.
    li.world.send(&spawn_of(OTHER)).await;
    li.world
        .send(&choices::position_update(
            OTHER,
            Vec3::new(10.5, 64.0, -20.25),
        ))
        .await;
    li.world
        .send(&choices::rotation_update(
            OTHER,
            Vec3::new(0.0, 1.5, 0.0),
            None,
        ))
        .await;
    li.world
        .send(&raw(
            msgs::NetKeepalive::TYPE_ID,
            vec![RawField::uint(0, 9)],
        ))
        .await;
    li.world
        .send(&raw(0x0BAD_F00D, vec![RawField::bytes(1, vec![1u8; 20])]))
        .await;
    li.world
        .send(
            &msgs::WorldNetEvent {
                entity_id: OTHER,
                params: trove_codec::Blob::new("NetEventParams", vec![0u8, 0x16, 2, 0]),
                event_name: "SetClass".to_owned(),
                event_constant: Some(10),
                unknown_fields: vec![],
            }
            .to_raw(),
        )
        .await;

    let mut events = Vec::new();
    while events.len() < 6 {
        events.push(session.next_event(WAIT).await.expect("event"));
    }
    assert_eq!(
        events[0],
        Event::EntitySpawned {
            entity_id: Some(OTHER),
            type_name: Some("player".to_owned()),
            position: Some(Vec3::new(10.0, 64.0, -20.0)),
            is_self: false,
        }
    );
    assert_eq!(
        events[1],
        Event::EntityMoved {
            entity_id: OTHER,
            position: Vec3::new(10.5, 64.0, -20.25),
            via: "WORLD_POSITION_UPDATE",
            is_self: false,
        }
    );
    assert!(matches!(
        events[2],
        Event::EntityRotated {
            entity_id: OTHER,
            is_self: false,
            velocity: None,
            ..
        }
    ));
    assert_eq!(
        events[3],
        Event::Keepalive {
            conn: Conn::World,
            answered: true
        }
    );
    assert!(matches!(
        events[4],
        Event::Unknown { conn: Conn::World, type_id: 0x0BAD_F00D, len } if len > 20
    ));
    // troved tells another player's class with the SetClass event naming that player.
    assert_eq!(
        events[5],
        Event::ClassChanged {
            entity_id: OTHER,
            class: 11,
            is_self: false,
        }
    );
    assert!(events.iter().take(3).all(Event::is_other_entity));
    assert!(events[5].is_other_entity());
    let json = serde_json::to_string(&events).expect("events serialize");
    assert!(json.contains(r#""event":"entity_spawned""#), "{json}");

    // The keepalive was echoed on its connection with the same fields.
    let echo = li.world.expect(msgs::NetKeepalive::TYPE_ID).await;
    assert_eq!(echo.raw.fields, vec![RawField::uint(0, 9)]);

    // Keepalives on the AS and map-data connections are answered there.
    li.as_conn
        .send(&raw(msgs::NetKeepalive::TYPE_ID, vec![]))
        .await;
    li.mapdata
        .send(&raw(msgs::NetKeepalive::TYPE_ID, vec![]))
        .await;
    let mut conns = Vec::new();
    for _ in 0..2 {
        match session.next_event(WAIT).await.expect("event") {
            Event::Keepalive {
                conn,
                answered: true,
            } => conns.push(conn),
            other => panic!("unexpected {other:?}"),
        }
    }
    conns.sort();
    assert_eq!(conns, [Conn::As, Conn::MapData]);
    li.as_conn.expect(msgs::NetKeepalive::TYPE_ID).await;
    li.mapdata.expect(msgs::NetKeepalive::TYPE_ID).await;

    // Movement: position and rotation in the INFERRED layout, with the own entity id.
    let step = Movement {
        position: Vec3::new(1.0, 65.0, 2.5),
        rotation: Some(Vec3::new(0.0, 0.75, 0.0)),
        velocity: Some(Vec3::new(4.0, 0.0, 0.0)),
    };
    session.send_movement(&step).await.expect("movement");
    let position = li.world.expect(msgs::WorldPositionUpdate::TYPE_ID).await;
    assert_eq!(
        choices::parse_entity_position(&position.raw),
        Some((ENTITY, step.position))
    );
    assert_eq!(
        position.raw.fields[1].value.as_bytes().map(|b| b.len()),
        Some(12)
    );
    let rotation = li.world.expect(msgs::WorldRotationUpdate::TYPE_ID).await;
    assert_eq!(
        choices::parse_rotation(&rotation.raw),
        Some((ENTITY, Vec3::new(0.0, 0.75, 0.0), step.velocity))
    );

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
        session.send_movement(&step).await,
        Err(ClientError::Ended)
    ));
    session.close().await;
}

#[tokio::test]
async fn events_from_world_load_are_kept_and_self_is_recognised() {
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr();
    let script = tokio::spawn(async move {
        use support::{
            as_handshake, as_login, local_player_loaded, login_finished, mapdata_ack, nm_assign,
            world_handshake, world_login_request,
        };
        let mut as_conn = server.accept_as().await;
        as_handshake(&mut as_conn).await;
        as_login(&mut as_conn, &nm_assign(&server.world_addr().to_string())).await;
        let mut world = server.accept_world().await;
        world_handshake(&mut world).await;
        world_login_request(&mut world).await;
        world.send(&login_finished()).await;
        let mut mapdata = server.accept_world().await;
        mapdata_ack(&mut mapdata).await;
        world.expect(msgs::WorldChannelJoin::TYPE_ID).await;
        world.expect(msgs::WorldChannelJoin2::TYPE_ID).await;
        // A spawn before WORLD_DATA is dropped (P1); after it, spawns are kept, even before the
        // client knows its own entity.
        world.send(&spawn_of(1)).await;
        world.send(&raw(msgs::WorldData::TYPE_ID, vec![])).await;
        world.send(&spawn_of(ENTITY)).await;
        world.send(&spawn_of(OTHER)).await;
        mapdata
            .send(&raw(msgs::WorldMapData::TYPE_ID, vec![]))
            .await;
        world.expect(msgs::WorldReady::TYPE_ID).await;
        world.send(&local_player_loaded(ENTITY)).await;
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
    let (mut session, mut li, _server) = in_game(config()).await;
    let feeder = tokio::spawn(async move {
        for i in 0..40u64 {
            li.world
                .send(&choices::position_update(
                    OTHER,
                    Vec3::new(i as f32, 0.0, 0.0),
                ))
                .await;
            if i % 10 == 0 {
                li.world
                    .send(&raw(msgs::NetKeepalive::TYPE_ID, vec![]))
                    .await;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        li
    });
    // Interleave movement ticks with polling, as trove-hc walk does; a tick cancels the poll.
    let mut ticker = tokio::time::interval(Duration::from_millis(3));
    let mut moved = Vec::new();
    let mut keepalives = 0;
    let mut sent = 0;
    while moved.len() < 40 {
        tokio::select! {
            event = session.next_event(WAIT) => match event.expect("event") {
                Event::EntityMoved { position, .. } => moved.push(position.x as u64),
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
        moved,
        (0..40).collect::<Vec<u64>>(),
        "no event lost or reordered"
    );
    assert_eq!(keepalives, 4);
    let mut li = feeder.await.expect("feeder");
    // Every movement and every echo arrived intact (a torn frame would break the stream).
    let mut positions = 0;
    let mut echoes = 0;
    while let Some(got) = li.world.next_message(Duration::from_millis(300)).await {
        match got.raw.type_id {
            id if id == msgs::WorldPositionUpdate::TYPE_ID => positions += 1,
            id if id == msgs::NetKeepalive::TYPE_ID => echoes += 1,
            other => panic!("unexpected {}", support::name(other)),
        }
    }
    assert_eq!(positions, sent);
    assert_eq!(echoes, 4);
    session.close().await;
}

#[tokio::test]
async fn keepalives_can_be_ignored_as_p1_does() {
    let mut config = config();
    config.keepalive = KeepalivePolicy::Ignore;
    let (mut session, mut li, _server) = in_game(config).await;
    li.world
        .send(&raw(msgs::NetKeepalive::TYPE_ID, vec![]))
        .await;
    assert_eq!(
        session.next_event(WAIT).await.expect("event"),
        Event::Keepalive {
            conn: Conn::World,
            answered: false
        }
    );
    li.world.expect_nothing(Duration::from_millis(150)).await;
    session.close().await;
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
    li.world.send(&spawn_of(OTHER)).await;
    assert!(matches!(
        session.next_event(WAIT).await.expect("event"),
        Event::EntitySpawned { .. }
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
    session.close().await;
}

/// troved relays a player's movement to the others with the mover's entity in field 0 and the
/// mover's own fields nested in field 1 (crates/troved/src/protocol.rs, `relay_position` and
/// `relay_rotation`). Regression: the client reported these as plain messages, so two clients
/// on troved could not see each other move.
#[tokio::test]
async fn movement_relayed_the_way_troved_does_is_read() {
    let (mut session, mut li, _server) = in_game(config()).await;
    let position = Vec3::new(2.0, 64.0, -3.5);
    li.world
        .send(&raw(
            msgs::WorldEntityPosition::TYPE_ID,
            vec![
                RawField::uint(0, OTHER),
                RawField::nested(1, &choices::position_update(OTHER, position).fields),
            ],
        ))
        .await;
    let (rotation, velocity) = (Vec3::new(0.0, 0.5, 0.0), Vec3::new(1.0, 0.0, 2.0));
    li.world
        .send(&raw(
            msgs::WorldRotationUpdate::TYPE_ID,
            vec![
                RawField::uint(0, OTHER),
                RawField::nested(
                    1,
                    &choices::rotation_update(OTHER, rotation, Some(velocity)).fields,
                ),
            ],
        ))
        .await;
    assert_eq!(
        session.next_event(WAIT).await.expect("event"),
        Event::EntityMoved {
            entity_id: OTHER,
            position,
            via: "WORLD_ENTITY_POSITION",
            is_self: false,
        }
    );
    assert_eq!(
        session.next_event(WAIT).await.expect("event"),
        Event::EntityRotated {
            entity_id: OTHER,
            rotation,
            velocity: Some(velocity),
            is_self: false,
        }
    );
    session.close().await;
}

#[tokio::test]
async fn a_new_world_address_in_game_is_reported_not_followed() {
    let (mut session, mut li, _server) = in_game(config()).await;
    li.as_conn.send(&nm_with_texts(&["127.0.0.1:40001"])).await;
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
    session.close().await;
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

#[tokio::test]
async fn net_events_go_out_and_other_events_stay_generic() {
    let (mut session, mut li, _server) = in_game(config()).await;

    // SetClass: P1's event with the own entity as the actor, one flag-0 frame.
    session.switch_class(11).await.expect("SetClass");
    let sent = li.world.expect(msgs::WorldNetEvent::TYPE_ID).await;
    let event = msgs::WorldNetEvent::from_raw(&sent.raw).expect("typed");
    assert_eq!(event.entity_id, ENTITY);
    assert_eq!(event.event_name, "SetClass");
    assert_eq!(event.event_constant, Some(10));
    assert_eq!(event.params.bytes.as_ref(), [0x00, 0x16, 0x02, 0x00]);
    assert_eq!(choices::class_change(&sent.raw), Some((ENTITY, 11)));

    // Any other event, with typed parameters.
    let mode = trove_client::NetEvent {
        name: "SetMode".to_owned(),
        params: vec![trove_client::NetParam::Int(1)],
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

    // An event from the server that is no class change stays a generic net event; a SetClass
    // naming the player itself is a class change marked as its own.
    li.world
        .send(
            &msgs::WorldNetEvent {
                entity_id: OTHER,
                params: trove_codec::Blob::new("NetEventParams", vec![0u8, 0x02]),
                event_name: "SetMode".to_owned(),
                event_constant: Some(47),
                unknown_fields: vec![],
            }
            .to_raw(),
        )
        .await;
    li.world
        .send(&choices::net_event(
            ENTITY,
            &trove_client::NetEvent::set_class(3),
        ))
        .await;
    assert_eq!(
        session.next_event(WAIT).await.expect("event"),
        Event::NetEvent {
            entity_id: Some(OTHER),
            name: Some("SetMode".to_owned()),
            params_len: 2,
        }
    );
    let own = session.next_event(WAIT).await.expect("event");
    assert_eq!(
        own,
        Event::ClassChanged {
            entity_id: ENTITY,
            class: 3,
            is_self: true,
        }
    );
    assert!(!own.is_other_entity());
}
