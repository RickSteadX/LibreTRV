//! The login against the scripted fake server: the whole way as the official server ran it in
//! S1, step by step, and with the variations the client tolerates (packed and compressed server
//! frames, `WORLD_READY` on the timer, IPv6 and host-name world addresses).

mod support;

use std::net::SocketAddr;
use std::time::Duration;

use support::{
    ACCOUNT, ENTITY, End, FOLLOWUP_TOKEN, FakeServer, FrameSeen, HUB_KIND, LOGIN_TOKEN,
    RESP1_TOKEN, SPAWN, WORLD_ID, as_handshake, as_login, assert_minted_ticket, assign, config,
    entry_frame, joins, local_player_loaded, login_finished, mapdata_ack, nm, raw, resp1, resp2,
    say_channel, serve_login, serve_login_with, world_channel, world_data, world_handshake,
    world_info, world_info_for, world_login_request,
};
use trove_client::choices::{self, msgs};
use trove_client::{ClientConfig, ClientError, Conn, FrameKind, Session, Stage, guard};
use trove_codec::{Message, RawField};
use trove_frame::Flag;

async fn session_for(as_addr: SocketAddr, config: ClientConfig) -> Session {
    let target = guard::resolve(&as_addr.to_string(), Duration::from_secs(1))
        .await
        .expect("loopback passes the guard");
    Session::new(target, support::test_keys(), config).expect("session")
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

#[tokio::test]
async fn login_reaches_in_game_with_a_full_trace() {
    let server = FakeServer::bind().await;
    let (as_addr, world_addr) = (server.as_addr(), server.world_addr());
    let script = tokio::spawn(async move {
        let seen = serve_login(&server).await;
        (server, seen)
    });

    let mut session = session_for(as_addr, config()).await;
    session.login().await.expect("login");
    let (_server, mut seen) = script.await.expect("server script");

    assert!(session.is_in_game());
    assert_eq!(session.stage(), Stage::InGame);
    assert_eq!(session.own_entity_id(), Some(ENTITY));
    assert_eq!(session.own_position(), Some(SPAWN));
    assert_eq!(session.world_id(), Some(WORLD_ID));
    assert_eq!(session.world_kind(), Some(HUB_KIND));
    assert_eq!(
        session.world_address().map(ToString::to_string),
        Some(world_addr.to_string())
    );

    // The trace: every stage done, in order, with the messages of each. The AS keeps talking
    // while the world logs in, so later stages are compared on their own connections.
    let trace = session.trace();
    let stages: Vec<Stage> = trace.started().map(|r| r.stage).collect();
    assert_eq!(stages, Stage::LOGIN.to_vec());
    assert!(trace.stages.iter().all(|r| r.is_done()), "{trace:#?}");
    let labels = |stage: Stage, conn: Conn| {
        let record = trace.stage(stage).expect("record");
        let on = |records: &[trove_client::MessageRecord]| {
            records
                .iter()
                .filter(|r| r.conn == conn)
                .map(trove_client::MessageRecord::label)
                .collect::<Vec<_>>()
        };
        (on(&record.sent), on(&record.received))
    };
    assert_eq!(labels(Stage::AsConnect, Conn::As), (vec![], vec![]));
    assert_eq!(
        labels(Stage::AsHandshake, Conn::As),
        (
            strings(&["AUTH_HANDSHAKE"]),
            strings(&["AUTH_HANDSHAKE_ACK"])
        )
    );
    let (sent, received) = labels(Stage::AsLogin, Conn::As);
    assert_eq!(
        sent,
        strings(&[
            "AUTH_LOGIN",
            "AUTH_SESSION_DATA",
            "AUTH_SESSION_DATA",
            "AUTH_SESSION_DATA",
            "AUTH_SESSION_DATA"
        ])
    );
    let mut expected = strings(&["AUTH_RESP1", "AUTH_RESP2"]);
    expected.extend(std::iter::repeat_n("NET_NM".to_owned(), 9));
    assert_eq!(received, expected, "up to NM_WORLD_INFO");
    assert_eq!(
        labels(Stage::WorldHandshake, Conn::World),
        (
            strings(&["WORLD_HANDSHAKE", "WORLD_HANDSHAKE_DONE"]),
            strings(&["WORLD_HANDSHAKE_ACK"])
        )
    );
    assert_eq!(
        labels(Stage::WorldLogin, Conn::World),
        (
            strings(&["WORLD_LOGIN"]),
            strings(&["WORLD_PRE_CHALLENGE", "WORLD_LOGIN_FINISHED"])
        )
    );
    assert_eq!(
        labels(Stage::MapData, Conn::MapData),
        (
            strings(&["WORLD_POST_LOGIN_ACK"]),
            strings(&["WORLD_POST_LOGIN_ACK_ACK"])
        )
    );
    assert_eq!(
        labels(Stage::JoinWorld, Conn::World).0,
        strings(&["WORLD_CHANNEL_JOIN", "WORLD_CHANNEL_JOIN2", "WORLD_READY"])
    );
    let mut late: Vec<String> = labels(Stage::JoinWorld, Conn::World).1;
    late.extend(labels(Stage::LoadPlayer, Conn::World).1);
    assert_eq!(
        late,
        strings(&[
            "WORLD_DATA",
            "WORLD_PERMISSION_STATE",
            "WORLD_SERVICE_STATE",
            "WORLD_SERVICE_STATE",
            "WORLD_LOCAL_PLAYER_LOADED"
        ])
    );
    let frames = |stage: Stage| -> Vec<FrameKind> {
        trace
            .stage(stage)
            .expect("record")
            .sent
            .iter()
            .map(|r| r.frame)
            .collect()
    };
    assert_eq!(
        frames(Stage::AsLogin),
        [
            FrameKind::LoginPair,
            FrameKind::RawPair,
            FrameKind::Plain,
            FrameKind::Plain,
            FrameKind::Plain
        ]
    );
    assert_eq!(frames(Stage::WorldLogin), [FrameKind::LoginPair]);
    assert_eq!(
        trace.notes().count(),
        0,
        "{:?}",
        trace.notes().collect::<Vec<_>>()
    );
    let json = serde_json::to_string(trace).expect("trace serializes");
    assert!(!json.contains("authTicket") && !json.contains(&ACCOUNT.to_string()));

    // What the server saw: the real client's frames, the minted ticket, every echoed value.
    let as_seen = &seen.as_seen;
    assert_eq!(
        as_seen.login_frames,
        [
            FrameSeen {
                flag: Flag::Plain,
                types: vec![]
            },
            FrameSeen {
                flag: Flag::Deflated,
                types: vec![msgs::AuthLogin::TYPE_ID]
            },
        ],
        "AUTH_LOGIN: an empty flag-0 lead, then the compressed message"
    );
    assert_eq!(
        seen.as_conn.zlib_header,
        Some([0x78, 0x01]),
        "the official zlib header"
    );
    assert_eq!(seen.world.zlib_header, Some([0x78, 0x01]));
    assert_eq!(as_seen.login.account_id, ACCOUNT);
    assert_eq!(as_seen.login.unknown_4, 1);
    assert_eq!(
        as_seen.login.client_constant,
        Some(choices::CLIENT_CONSTANT)
    );
    assert_eq!(as_seen.login.signature.len(), 64);
    assert_minted_ticket(as_seen.login.ticket_xml.expose());
    assert_eq!(
        as_seen.followup_frames,
        [
            FrameSeen {
                flag: Flag::Deflated,
                types: vec![]
            },
            FrameSeen {
                flag: Flag::Plain,
                types: vec![msgs::AuthSessionData::TYPE_ID]
            },
        ],
        "the follow-up: an empty flag-1 lead, then the plain message"
    );
    let followup = &as_seen.followup;
    assert_eq!(followup.account_id, Some(ACCOUNT));
    assert_eq!(followup.followup_token, Some(FOLLOWUP_TOKEN));
    assert_eq!(followup.client_constant, as_seen.login.client_constant);
    assert_eq!(followup.unknown_4, Some(1));
    assert_eq!(as_seen.language, "en");
    assert!(as_seen.global_channel.starts_with("Global_"));
    assert_eq!(
        session.chat_channels(),
        [
            world_channel(),
            say_channel(),
            as_seen.global_channel.clone()
        ]
    );

    assert_eq!(seen.world_hs.version, "STABLE-103-455");
    assert_eq!(seen.world_hs.account_id, ACCOUNT);
    assert!(seen.world_hs.email.expose().ends_with("@example.invalid"));
    assert_eq!(
        seen.world_login.frames,
        [
            FrameSeen {
                flag: Flag::Plain,
                types: vec![]
            },
            FrameSeen {
                flag: Flag::Deflated,
                types: vec![msgs::WorldLogin::TYPE_ID]
            },
        ],
        "the login pair only: no empty frame answers the pre-challenge"
    );
    assert_eq!(
        seen.world.frames[1..4],
        [
            FrameSeen {
                flag: Flag::Plain,
                types: vec![msgs::WorldHandshakeDone::TYPE_ID]
            },
            seen.world_login.frames[0].clone(),
            seen.world_login.frames[1].clone(),
        ],
        "nothing between WORLD_HANDSHAKE_DONE and the login pair"
    );
    let world_login = &seen.world_login.login;
    assert_eq!(world_login.account_id, ACCOUNT);
    assert_eq!(world_login.resp1_token, RESP1_TOKEN as i64);
    assert_eq!(world_login.unknown_2, 1);
    assert_eq!(world_login.client_constant, as_seen.login.client_constant);
    assert_eq!(world_login.ticket_xml, as_seen.login.ticket_xml);
    assert_eq!(world_login.signature, as_seen.login.signature);
    assert_eq!(seen.post_login_ack.account_id, ACCOUNT);
    assert_eq!(seen.post_login_ack.session_nonce, world_login.session_nonce);
    assert_eq!(seen.post_login_ack.login_finished_token, LOGIN_TOKEN as i64);
    assert_eq!(seen.channel_join.channel_id, Some(WORLD_ID));
    // The client said nothing else on the world connection, and nothing on map data.
    seen.world.expect_nothing(Duration::from_millis(100)).await;
    seen.mapdata.expect_nothing(Duration::from_millis(10)).await;

    // The close: the logout notice for a game exit, then every connection ends with FIN, not a
    // reset, and the server closes too.
    let server_side = tokio::spawn(async move {
        let notice = seen.as_conn.expect(msgs::AuthLogout::TYPE_ID).await;
        let mut ends = Vec::new();
        for mut conn in [seen.as_conn, seen.world, seen.mapdata] {
            ends.push(conn.wait_end(Duration::from_secs(5)).await);
            conn.close().await;
        }
        (notice, ends)
    });
    let summary = session.close().await;
    assert!(summary.clean);
    assert_eq!(summary.stage, Stage::InGame);
    let (notice, ends) = server_side.await.expect("server side");
    assert_eq!(notice.flag, Flag::Plain);
    assert_eq!(
        notice.bytes.as_ref(),
        [0x06, 0, 0, 0, 0x8d, 0x77, 0xfa, 0x0d, 0x01, 0x0f],
        "AUTH_LOGOUT {{0: 1}}, as at the game exit in S1"
    );
    assert_eq!(ends, [End::Eof; 3]);
}

#[tokio::test]
async fn step_by_step_sends_nothing_of_a_later_stage() {
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr();
    let (go_tx, go_rx) = tokio::sync::oneshot::channel::<()>();
    let (checked_tx, checked_rx) = tokio::sync::oneshot::channel::<()>();
    let script = tokio::spawn(async move {
        let mut as_conn = server.accept_as().await;
        as_handshake(&mut as_conn).await;
        // The client stops after the handshake: no AUTH_LOGIN may arrive until it goes on.
        go_rx.await.expect("go");
        as_conn.expect_nothing(Duration::from_millis(150)).await;
        checked_tx.send(()).expect("client waits");
        as_login(&mut as_conn, &assign(&server)).await;
        let mut world = server.accept_world().await;
        world_handshake(&mut world).await;
        world_login_request(&mut world).await;
        world.send_deflated(&login_finished()).await;
        let mut mapdata = server.accept_world().await;
        mapdata_ack(&mut mapdata).await;
        joins(&mut world).await;
        support::world_entry(&mut world, &mut mapdata).await;
        (server, as_conn, world, mapdata)
    });

    let mut session = session_for(as_addr, config()).await;
    assert_eq!(session.stage(), Stage::AsConnect);
    session
        .advance_to(Stage::AsHandshake)
        .await
        .expect("handshake");
    assert_eq!(session.stage(), Stage::AsLogin);
    let handshake = session.stage_record(Stage::AsHandshake).expect("record");
    assert!(handshake.is_done());
    assert!(
        session
            .stage_record(Stage::AsLogin)
            .expect("record")
            .started_ms
            .is_none()
    );
    go_tx.send(()).expect("server waits");
    checked_rx.await.expect("server checked");

    let mut reached = Vec::new();
    while session.stage() != Stage::InGame {
        reached.push(session.step().await.expect("step"));
    }
    assert_eq!(reached, Stage::LOGIN[2..].to_vec());
    assert_eq!(session.own_entity_id(), Some(ENTITY));
    assert!(matches!(
        session.step().await,
        Err(ClientError::WrongStage { .. })
    ));
    // Asking for a stage already reached is a no-op.
    session.advance_to(Stage::WorldLogin).await.expect("no-op");
    let _ = script.await.expect("server script");
    session.close().await;
}

/// A stage whose facts arrive while an earlier stage runs is passed by the next step: here
/// `WORLD_LOCAL_PLAYER_LOADED` comes with `WORLD_DATA`, before `WORLD_READY` goes out, so the
/// player is loaded when `JoinWorld` ends. Regression: `step` returned `LoadPlayer` forever
/// without moving the stage marker, so this loop never ended.
#[tokio::test]
async fn step_by_step_passes_a_stage_whose_facts_came_early() {
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr();
    let script = tokio::spawn(async move {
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
        // No map data: WORLD_READY goes out on the timer, after the player is known.
        world
            .send_frame(Flag::Deflated, &[world_data(), local_player_loaded(ENTITY)])
            .await;
        world.expect(msgs::WorldReady::TYPE_ID).await;
        (server, as_conn, world, mapdata)
    });

    let mut config = config();
    config.ready_delay = Duration::from_millis(100);
    let mut session = session_for(as_addr, config).await;
    let mut reached = Vec::new();
    while session.stage() != Stage::InGame {
        assert!(
            reached.len() < Stage::LOGIN.len(),
            "step makes no progress: {reached:?}"
        );
        reached.push(session.step().await.expect("step"));
    }
    assert_eq!(reached, Stage::LOGIN.to_vec());
    assert!(session.is_in_game());
    assert_eq!(session.own_entity_id(), Some(ENTITY));
    let _ = script.await.expect("server script");
    session.close().await;
}

/// Once `WORLD_POST_LOGIN_ACK_ACK` arrived, the map-data connection may end in any way: P1 then
/// only stops reading it (msg §3.3, frame §7), and a clean close was already tolerated.
/// Regression: a reset ended the whole login with an i/o error.
#[tokio::test]
async fn a_map_data_reset_after_its_ack_does_not_end_the_login() {
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr();
    let script = tokio::spawn(async move {
        let mut as_conn = server.accept_as().await;
        as_handshake(&mut as_conn).await;
        as_login(&mut as_conn, &assign(&server)).await;
        let mut world = server.accept_world().await;
        world_handshake(&mut world).await;
        world_login_request(&mut world).await;
        world.send_deflated(&login_finished()).await;
        let mut mapdata = server.accept_world().await;
        mapdata_ack(&mut mapdata).await;
        // The channel joins show that the client has read the ack-ack.
        joins(&mut world).await;
        mapdata.reset();
        world.send_deflated(&world_data()).await;
        world.expect(msgs::WorldReady::TYPE_ID).await;
        world.send_frame(Flag::Deflated, &entry_frame(ENTITY)).await;
        (server, as_conn, world)
    });

    let mut config = config();
    config.ready_delay = Duration::from_millis(300);
    let mut session = session_for(as_addr, config).await;
    session.login().await.expect("the login survives the reset");
    assert_eq!(session.own_entity_id(), Some(ENTITY));
    assert_eq!(session.peer(Conn::MapData), None);
    let notes: Vec<String> = session.trace().notes().map(|(_, n)| n.to_owned()).collect();
    assert!(
        notes
            .iter()
            .any(|n| n.contains("map-data connection ended after WORLD_POST_LOGIN_ACK_ACK")),
        "{notes:?}"
    );
    let _ = script.await.expect("server script");
    session.close().await;
}

/// S1 showed only host names in `NM_WORLD_INFO` (login §3.1). The client resolves one through
/// the guard, once, and connects to an address it allows.
#[tokio::test]
async fn a_host_name_world_address_is_resolved() {
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr();
    let world_port = server.world_addr().port();
    let script = tokio::spawn(async move {
        let assignment = world_info(&format!("localhost:{world_port}"));
        let seen = serve_login_with(&server, &assignment).await;
        (server, seen)
    });
    let mut session = session_for(as_addr, config()).await;
    session.login().await.expect("login");
    assert_eq!(
        session.world_address().map(ToString::to_string),
        Some(format!("localhost:{world_port}"))
    );
    let peer = session.peer(Conn::World).expect("a world peer");
    assert!(peer.ip().is_loopback(), "{peer}");
    assert_eq!(session.peer(Conn::MapData), Some(peer));
    let _ = script.await.expect("server script");
    session.close().await;
}

/// troved may write an IPv6 literal without brackets, as `format!("{address}:{port}")` does.
#[tokio::test]
async fn an_unbracketed_ipv6_world_address_works() {
    let Some(server) = FakeServer::bind_on("[::1]:0", support::test_keys()).await else {
        eprintln!(
            "note: an_unbracketed_ipv6_world_address_works: ::1 is not available here; skipping"
        );
        return;
    };
    let (as_addr, world_addr) = (server.as_addr(), server.world_addr());
    let script = tokio::spawn(async move {
        let assignment = world_info(&format!("::1:{}", server.world_addr().port()));
        let seen = serve_login_with(&server, &assignment).await;
        (server, seen)
    });
    let mut session = session_for(as_addr, config()).await;
    session.login().await.expect("login");
    assert_eq!(session.peer(Conn::World), Some(world_addr));
    assert_eq!(
        session.world_address().map(ToString::to_string),
        Some(world_addr.to_string())
    );
    let _ = script.await.expect("server script");
    session.close().await;
}

#[tokio::test]
async fn ipv6_loopback_works_end_to_end() {
    let Some(server) = FakeServer::bind_on("[::1]:0", support::test_keys()).await else {
        eprintln!("note: ipv6_loopback_works_end_to_end: ::1 is not available here; skipping");
        return;
    };
    let (as_addr, world_addr) = (server.as_addr(), server.world_addr());
    let script = tokio::spawn(async move {
        let seen = serve_login(&server).await;
        (server, seen)
    });
    let mut session = session_for(as_addr, config()).await;
    session.login().await.expect("login over ::1");
    // NM_WORLD_INFO carried "[::1]:<port>"; the map-data connection went to the same peer.
    assert_eq!(
        session.world_address().map(ToString::to_string),
        Some(world_addr.to_string())
    );
    assert_eq!(session.peer(Conn::MapData), Some(world_addr));
    let _ = script.await.expect("server script");
    session.close().await;
}

#[tokio::test]
async fn packed_and_compressed_server_frames_are_read() {
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr();
    let script = tokio::spawn(async move {
        let mut as_conn = server.accept_as().await;
        as_conn.expect(msgs::AuthHandshake::TYPE_ID).await;
        as_conn
            .send_deflated(&support::ack(msgs::AuthHandshakeAck::TYPE_ID))
            .await;
        as_conn.expect(msgs::AuthLogin::TYPE_ID).await;
        // RESP1, RESP2 and the whole NET_NM sequence in one compressed frame: the follow-ups
        // still go out, each once, in the order their triggers arrived.
        as_conn
            .send_frame(
                Flag::Deflated,
                &[
                    resp1(),
                    resp2(),
                    nm(msgs::NmRecvLogin {
                        cluster_name: support::CLUSTER.to_owned(),
                        ..Default::default()
                    }),
                    nm(msgs::NmUsername {
                        name: "player1".into(),
                        unknown_1: None,
                        ..Default::default()
                    }),
                    assign(&server),
                ],
            )
            .await;
        let mut inners = Vec::new();
        for _ in 0..4 {
            inners.push(as_conn.expect_session_data().await.type_id());
        }
        assert_eq!(
            inners,
            [
                msgs::SdLoginFollowup::TYPE_ID,
                msgs::SdSetPresence::TYPE_ID,
                msgs::SdSetLanguage::TYPE_ID,
                msgs::ChannelJoin::TYPE_ID
            ]
        );

        let mut world = server.accept_world().await;
        world.expect(msgs::WorldHandshake::TYPE_ID).await;
        world
            .send_frame(
                Flag::Deflated,
                &[
                    support::ack(msgs::WorldHandshakeAck::TYPE_ID),
                    support::pre_challenge(),
                ],
            )
            .await;
        world.expect(msgs::WorldHandshakeDone::TYPE_ID).await;
        world.expect(msgs::WorldLogin::TYPE_ID).await;
        world.send_deflated(&login_finished()).await;
        let mut mapdata = server.accept_world().await;
        mapdata.expect(msgs::WorldPostLoginAck::TYPE_ID).await;
        mapdata
            .send_frame(
                Flag::Deflated,
                &[
                    raw(msgs::WorldPostLoginAckAck::TYPE_ID, vec![]),
                    raw(
                        msgs::WorldMapData::TYPE_ID,
                        vec![RawField::bytes(2, vec![1u8; 5000])],
                    ),
                ],
            )
            .await;
        joins(&mut world).await;
        world.send_deflated(&world_data()).await;
        world.expect(msgs::WorldReady::TYPE_ID).await;
        world.send_frame(Flag::Deflated, &entry_frame(ENTITY)).await;
        (server, as_conn, world, mapdata)
    });

    let mut session = session_for(as_addr, config()).await;
    session.login().await.expect("login");
    assert_eq!(session.own_entity_id(), Some(ENTITY));
    let received = &session
        .stage_record(Stage::AsLogin)
        .expect("record")
        .received;
    assert!(received.iter().all(|r| r.frame == FrameKind::Deflated));
    let _ = script.await.expect("server script");
    session.close().await;
}

#[tokio::test]
async fn world_ready_goes_out_on_the_timer_without_map_data() {
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr();
    let script = tokio::spawn(async move {
        let mut as_conn = server.accept_as().await;
        as_handshake(&mut as_conn).await;
        // No world id this time: the client's channel join carries no field.
        let assignment = world_info_for(&server.world_addr().to_string(), None);
        as_login(&mut as_conn, &assignment).await;
        let mut world = server.accept_world().await;
        world_handshake(&mut world).await;
        world_login_request(&mut world).await;
        world.send_deflated(&login_finished()).await;
        let mut mapdata = server.accept_world().await;
        mapdata_ack(&mut mapdata).await;
        let join = joins(&mut world).await;
        assert_eq!(join.channel_id, None, "0 is left out");
        // A player-loaded message before WORLD_DATA is dropped, as P1 does.
        world.send_deflated(&local_player_loaded(5)).await;
        world.send_deflated(&world_data()).await;
        let started = tokio::time::Instant::now();
        world.expect(msgs::WorldReady::TYPE_ID).await;
        assert!(
            started.elapsed() >= Duration::from_millis(80),
            "READY waited for the timer"
        );
        world.send_frame(Flag::Deflated, &entry_frame(ENTITY)).await;
        (server, as_conn, world, mapdata)
    });

    let mut config = config();
    config.ready_delay = Duration::from_millis(100);
    let mut session = session_for(as_addr, config).await;
    session.login().await.expect("login");
    assert_eq!(
        session.own_entity_id(),
        Some(ENTITY),
        "the early entity id was dropped"
    );
    assert_eq!(session.world_id(), None);
    let notes: Vec<String> = session.trace().notes().map(|(_, n)| n.to_owned()).collect();
    assert!(notes.iter().any(|n| n.contains("no world id")), "{notes:?}");
    assert!(
        notes
            .iter()
            .any(|n| n.contains("before the first WORLD_DATA")),
        "{notes:?}"
    );
    assert!(notes.iter().any(|n| n.contains("timer")), "{notes:?}");
    let _ = script.await.expect("server script");
    session.close().await;
}

/// A late `AUTH_RESP2`, after other AS messages, still gets the follow-up, as soon as it comes.
#[tokio::test]
async fn a_late_resp2_still_gets_the_followup() {
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr();
    let script = tokio::spawn(async move {
        let mut as_conn = server.accept_as().await;
        as_handshake(&mut as_conn).await;
        as_conn.expect(msgs::AuthLogin::TYPE_ID).await;
        as_conn.send(&resp1()).await;
        as_conn
            .send(&nm(msgs::NmLoginQueue {
                unknown_0: Some(1),
                unknown_2: Some(-1),
                ..Default::default()
            }))
            .await;
        as_conn.expect_nothing(Duration::from_millis(100)).await;
        as_conn.send(&resp2()).await;
        let msgs::AuthSessionDataInner::SdLoginFollowup(followup) =
            as_conn.expect_session_data().await
        else {
            panic!("server: expected the follow-up");
        };
        assert_eq!(followup.followup_token, Some(FOLLOWUP_TOKEN));
        as_conn.send(&assign(&server)).await;
        (server, as_conn)
    });
    let mut session = session_for(as_addr, config()).await;
    session
        .advance_to(Stage::AsLogin)
        .await
        .expect("the world assignment");
    assert_eq!(session.world_id(), Some(WORLD_ID));
    drop(script.await.expect("server script"));
}

/// The default parse limits admit server messages far beyond trove-codec's strict
/// pre-authentication preset (64 fields): here a world assignment holds two thousand fields.
#[tokio::test]
async fn a_large_world_assignment_passes_the_default_limits() {
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr();
    let script = tokio::spawn(async move {
        let info = msgs::NmWorldInfo {
            address: server.world_addr().to_string(),
            world_id: Some(WORLD_ID),
            unknown_3: "*".to_owned(),
            world_kind: Some(HUB_KIND),
            unknown_6: Some(-1),
            unknown_7: Some(32),
            unknown_fields: (8..2008).map(|num| RawField::uint(num, 5)).collect(),
            ..Default::default()
        };
        let seen = serve_login_with(&server, &nm(info)).await;
        (server, seen)
    });
    let mut session = session_for(as_addr, config()).await;
    session.login().await.expect("login");
    assert_eq!(session.world_id(), Some(WORLD_ID));
    drop(script.await.expect("server script"));
}

/// With limits too tight for the world assignment's inner body, the login ends with a limit
/// error that names it.
#[tokio::test]
async fn a_world_assignment_over_the_field_limit_is_a_limit_error() {
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr();
    let script = tokio::spawn(async move {
        let mut as_conn = server.accept_as().await;
        as_handshake(&mut as_conn).await;
        as_conn.expect(msgs::AuthLogin::TYPE_ID).await;
        let info = msgs::NmWorldInfo {
            address: server.world_addr().to_string(),
            unknown_fields: (8..40).map(|num| RawField::uint(num, 5)).collect(),
            ..Default::default()
        };
        as_conn.send(&nm(info)).await;
        (server, as_conn)
    });
    let mut config = config();
    config.limits.max_fields_per_message = 16;
    let mut session = session_for(as_addr, config).await;
    let error = session.login().await.expect_err("over the limit");
    assert!(
        matches!(
            error,
            ClientError::Limit {
                conn: Conn::As,
                what: "fields in one message",
                limit: 16
            }
        ),
        "{error}"
    );
    drop(script.await.expect("server script"));
}
