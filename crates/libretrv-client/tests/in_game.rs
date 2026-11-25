//! In game against the scripted fake server: deadlines, cancel safety, disconnects, the logout
//! notice, a new world address, a challenge, and liveness left unanswered. Movement, the class
//! switch, liveness answers and the events of other entities are tested in `machine.rs` and
//! against the real server in trvd's tests.

mod support;

use std::net::SocketAddr;
use std::time::Duration;

use libretrv_client::choices::msgs;
use libretrv_client::{
    ClientConfig, ClientError, Conn, Event, KeepalivePolicy, Logout, Movement, Session, Stage,
    Vec3, guard,
};
use libretrv_codec::{Message, RawField, RawValue};
use support::{
    FakeServer, LoggedIn, SPAWN, config, keepalive, mapdata_ping, moved, player_full_data, raw,
    serve_login, world_info,
};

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
    // Interleave movement ticks with polling, as trv-hc walk does; a tick cancels the poll.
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
