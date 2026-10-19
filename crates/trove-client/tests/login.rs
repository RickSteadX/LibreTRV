//! The login against the scripted fake server: the whole way, step by step, and with the
//! variations P1 tolerates (packed and compressed server frames, `WORLD_READY` on the timer).

mod support;

use std::net::SocketAddr;
use std::time::Duration;

use support::{
    ACCOUNT, CHANNEL, ENTITY, End, FakeServer, FrameSeen, LOGIN_TOKEN, RESP1_TOKEN, RESP2_LEAD,
    ack, as_handshake, as_login, assert_minted_ticket, config, local_player_loaded, login_finished,
    mapdata_ack, nm_assign, nm_with_texts, raw, resp1, resp2, serve_login, serve_login_with,
    world_handshake, world_login_request,
};
use trove_client::choices::msgs;
use trove_client::{ClientConfig, Conn, FrameKind, Session, Stage, guard};
use trove_codec::{Message, RawField};
use trove_frame::Flag;

async fn session_for(as_addr: SocketAddr, config: ClientConfig) -> Session {
    let target = guard::resolve(&as_addr.to_string(), Duration::from_secs(1))
        .await
        .expect("loopback passes the guard");
    Session::new(target, support::test_keys(), config).expect("session")
}

/// A `NET_NM` assigning `world` whose body also carries `filler` text fields.
fn crowded_nm(world: &str, filler: usize) -> trove_codec::RawMessage {
    let channel = format!("$Channel_World#{CHANNEL}");
    let mut texts = vec![world.to_owned(), channel];
    texts.extend((0..filler).map(|i| format!("f{i}")));
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    nm_with_texts(&texts)
}

/// The default parse limits admit server messages far beyond trove-codec's strict
/// pre-authentication preset (64 fields). Here a world assignment holds a thousand fields in its
/// body and a thousand nested ones. A limit refuses a message for its body's count; a nested
/// sequence over the limit would only be read as text.
#[tokio::test]
async fn a_large_world_assignment_passes_the_default_limits() {
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr();
    let mut nm = crowded_nm(&server.world_addr().to_string(), 1000);
    nm.fields
        .extend((3..1003).map(|num| RawField::uint(num, 1)));
    let script = tokio::spawn(async move {
        let seen = serve_login_with(&server, &nm).await;
        (server, seen)
    });
    let mut session = session_for(as_addr, config()).await;
    session.login().await.expect("login");
    assert_eq!(session.channel_id(), Some(CHANNEL));
    drop(script.await.expect("server script"));
}

/// With limits too tight for the world assignment's body, the client reads the body as text, as P1
/// reads whole segments, and still finds the address and channel.
#[tokio::test]
async fn a_world_assignment_over_the_nesting_budget_is_read_as_text() {
    let server = FakeServer::bind().await;
    let (as_addr, world_addr) = (server.as_addr(), server.world_addr());
    let nm = crowded_nm(&world_addr.to_string(), 100);
    let script = tokio::spawn(async move {
        let seen = serve_login_with(&server, &nm).await;
        (server, seen)
    });
    let mut config = config();
    config.limits.max_fields_per_message = 16;
    let mut session = session_for(as_addr, config).await;
    session.login().await.expect("login");
    assert_eq!(
        session.world_address().map(ToString::to_string),
        Some(world_addr.to_string())
    );
    assert_eq!(session.channel_id(), Some(CHANNEL));
    drop(script.await.expect("server script"));
}

fn varint(value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    trove_codec::wire::put_varint(&mut out, value);
    out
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
    let (_server, seen) = script.await.expect("server script");

    assert!(session.is_in_game());
    assert_eq!(session.stage(), Stage::InGame);
    assert_eq!(session.own_entity_id(), Some(ENTITY));
    assert_eq!(session.channel_id(), Some(CHANNEL));
    assert_eq!(
        session.world_address().map(ToString::to_string),
        Some(world_addr.to_string())
    );

    // The trace: every stage done, in order, with the messages of each.
    let trace = session.trace();
    let stages: Vec<Stage> = trace.started().map(|r| r.stage).collect();
    assert_eq!(stages, Stage::LOGIN.to_vec());
    assert!(trace.stages.iter().all(|r| r.is_done()), "{trace:#?}");
    let labels = |stage: Stage| {
        let record = trace.stage(stage).expect("record");
        (record.sent_labels(), record.received_labels())
    };
    let strings = |items: &[&str]| items.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert_eq!(labels(Stage::AsConnect), (vec![], vec![]));
    assert_eq!(
        labels(Stage::AsHandshake),
        (
            strings(&["AUTH_HANDSHAKE"]),
            strings(&["AUTH_HANDSHAKE_ACK"])
        )
    );
    assert_eq!(
        labels(Stage::AsLogin),
        (
            strings(&["AUTH_LOGIN", "AUTH_SESSION_DATA"]),
            strings(&["AUTH_RESP1", "AUTH_RESP2", "NET_NM"])
        )
    );
    assert_eq!(
        labels(Stage::WorldHandshake),
        (
            strings(&["WORLD_HANDSHAKE", "WORLD_HANDSHAKE_DONE"]),
            strings(&["WORLD_HANDSHAKE_ACK"])
        )
    );
    assert_eq!(
        labels(Stage::WorldLogin),
        (
            strings(&["<empty frame>", "WORLD_LOGIN"]),
            strings(&["WORLD_PRE_CHALLENGE", "WORLD_LOGIN_FINISHED"])
        )
    );
    assert_eq!(
        labels(Stage::MapData),
        (
            strings(&["WORLD_POST_LOGIN_ACK"]),
            strings(&["WORLD_POST_LOGIN_ACK_ACK"])
        )
    );
    assert_eq!(
        labels(Stage::JoinWorld).0,
        strings(&["WORLD_CHANNEL_JOIN", "WORLD_CHANNEL_JOIN2", "WORLD_READY"])
    );
    // WORLD_DATA and WORLD_MAP_DATA travel on different connections, so their order may vary.
    let mut late: Vec<String> = labels(Stage::JoinWorld).1;
    late.extend(labels(Stage::LoadPlayer).1);
    late.sort();
    assert_eq!(
        late,
        strings(&["WORLD_DATA", "WORLD_LOCAL_PLAYER_LOADED", "WORLD_MAP_DATA"])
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
        [FrameKind::LoginPair, FrameKind::RawPair]
    );
    assert_eq!(
        frames(Stage::WorldLogin),
        [FrameKind::Empty, FrameKind::LoginPair]
    );
    assert_eq!(
        trace.notes().count(),
        0,
        "{:?}",
        trace.notes().collect::<Vec<_>>()
    );
    let json = serde_json::to_string(trace).expect("trace serializes");
    assert!(!json.contains("authTicket") && !json.contains(&ACCOUNT.to_string()));

    // What the server saw: P1's frames, the minted ticket, and every echoed value.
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
        "P1's zlib header"
    );
    assert_eq!(seen.world.zlib_header, Some([0x78, 0x01]));
    assert_eq!(as_seen.login.account_id, ACCOUNT);
    assert_eq!(as_seen.login.unknown_4, 1);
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
    let followup = as_seen.followup.as_ref().expect("follow-up");
    assert_eq!(followup.inner_type, Some(msgs::SdLoginFollowup::TYPE_ID));
    let mut body = vec![0x03];
    body.extend(varint(ACCOUNT));
    body.extend(RESP2_LEAD);
    body.extend([0x21, 0x0f]);
    assert_eq!(followup.body.0.as_ref(), body.as_slice());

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
                flag: Flag::Plain,
                types: vec![]
            },
            FrameSeen {
                flag: Flag::Deflated,
                types: vec![msgs::WorldLogin::TYPE_ID]
            },
        ],
        "the empty pre-challenge reply, then the login pair"
    );
    let world_login = &seen.world_login.login;
    assert_eq!(world_login.account_id, ACCOUNT);
    assert_eq!(world_login.resp1_token, RESP1_TOKEN as i64);
    assert_eq!(world_login.unknown_2, 1);
    assert_eq!(world_login.ticket_xml, as_seen.login.ticket_xml);
    assert_eq!(world_login.signature, as_seen.login.signature);
    assert_eq!(seen.post_login_ack.account_id, ACCOUNT);
    assert_eq!(seen.post_login_ack.session_nonce, world_login.session_nonce);
    assert_eq!(seen.post_login_ack.login_finished_token, LOGIN_TOKEN as i64);
    assert_eq!(seen.channel_join.channel_id, CHANNEL);

    // A clean close: every connection ends with FIN, not a reset, and the server closes too.
    let server_side = tokio::spawn(async move {
        let mut ends = Vec::new();
        for mut conn in [seen.as_conn, seen.world, seen.mapdata] {
            ends.push(conn.wait_end(Duration::from_secs(5)).await);
            conn.close().await;
        }
        ends
    });
    let summary = session.close().await;
    assert!(summary.clean);
    assert_eq!(summary.stage, Stage::InGame);
    assert_eq!(server_side.await.expect("server side"), [End::Eof; 3]);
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
        as_login(&mut as_conn, &nm_assign(&server.world_addr().to_string())).await;
        let mut world = server.accept_world().await;
        world_handshake(&mut world).await;
        world_login_request(&mut world).await;
        world.send(&login_finished()).await;
        let mut mapdata = server.accept_world().await;
        mapdata_ack(&mut mapdata).await;
        world.expect(msgs::WorldChannelJoin::TYPE_ID).await;
        world.expect(msgs::WorldChannelJoin2::TYPE_ID).await;
        world.send(&raw(msgs::WorldData::TYPE_ID, vec![])).await;
        mapdata
            .send(&raw(msgs::WorldMapData::TYPE_ID, vec![]))
            .await;
        world.expect(msgs::WorldReady::TYPE_ID).await;
        world.send(&local_player_loaded(ENTITY)).await;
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
        Err(trove_client::ClientError::WrongStage { .. })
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
        as_login(&mut as_conn, &nm_assign(&server.world_addr().to_string())).await;
        let mut world = server.accept_world().await;
        world_handshake(&mut world).await;
        world_login_request(&mut world).await;
        world.send(&login_finished()).await;
        let mut mapdata = server.accept_world().await;
        mapdata_ack(&mut mapdata).await;
        world.expect(msgs::WorldChannelJoin::TYPE_ID).await;
        world.expect(msgs::WorldChannelJoin2::TYPE_ID).await;
        // No map data: WORLD_READY goes out on the timer, after the player is known.
        world
            .send_frame(
                Flag::Plain,
                &[
                    raw(msgs::WorldData::TYPE_ID, vec![]),
                    local_player_loaded(ENTITY),
                ],
            )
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
        as_login(&mut as_conn, &nm_assign(&server.world_addr().to_string())).await;
        let mut world = server.accept_world().await;
        world_handshake(&mut world).await;
        world_login_request(&mut world).await;
        world.send(&login_finished()).await;
        let mut mapdata = server.accept_world().await;
        mapdata_ack(&mut mapdata).await;
        // The channel joins show that the client has read the ack-ack.
        world.expect(msgs::WorldChannelJoin::TYPE_ID).await;
        world.expect(msgs::WorldChannelJoin2::TYPE_ID).await;
        mapdata.reset();
        world.send(&raw(msgs::WorldData::TYPE_ID, vec![])).await;
        world.expect(msgs::WorldReady::TYPE_ID).await;
        world.send(&local_player_loaded(ENTITY)).await;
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

/// troved writes the world address as `format!("{address}:{port}")` in a field of its own
/// (crates/troved/src/protocol.rs, `world_assignment`), so an IPv6 literal arrives without
/// brackets. Regression: the client ignored it and timed out waiting for a world assignment.
#[tokio::test]
async fn an_unbracketed_ipv6_world_address_from_troved_works() {
    let Some(server) = FakeServer::bind_on("[::1]:0", support::test_keys()).await else {
        eprintln!(
            "note: an_unbracketed_ipv6_world_address_from_troved_works: ::1 is not available here; skipping"
        );
        return;
    };
    let (as_addr, world_addr) = (server.as_addr(), server.world_addr());
    let script = tokio::spawn(async move {
        let nm = nm_assign(&format!("::1:{}", server.world_addr().port()));
        let seen = serve_login_with(&server, &nm).await;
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
async fn packed_and_compressed_server_frames_are_read() {
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr();
    let script = tokio::spawn(async move {
        let mut as_conn = server.accept_as().await;
        as_conn.expect(msgs::AuthHandshake::TYPE_ID).await;
        as_conn
            .send_frame(Flag::Deflated, &[ack(msgs::AuthHandshakeAck::TYPE_ID)])
            .await;
        as_conn.expect(msgs::AuthLogin::TYPE_ID).await;
        // RESP1, RESP2 and the assignment in one compressed frame; RESP2 is not first, so P1's
        // segment-offset copy would echo the wrong bytes, this client echoes RESP2's own.
        let nm = nm_assign(&server.world_addr().to_string());
        as_conn
            .send_frame(Flag::Deflated, &[resp1(), resp2(), nm])
            .await;
        let followup = as_conn.expect(msgs::AuthSessionData::TYPE_ID).await;
        let envelope = msgs::AuthSessionData::from_raw(&followup.raw).expect("typed");
        assert_eq!(&envelope.body.0[5..15], RESP2_LEAD.as_slice());

        let mut world = server.accept_world().await;
        world.expect(msgs::WorldHandshake::TYPE_ID).await;
        world
            .send_frame(
                Flag::Deflated,
                &[
                    ack(msgs::WorldHandshakeAck::TYPE_ID),
                    raw(msgs::WorldPreChallenge::TYPE_ID, vec![]),
                ],
            )
            .await;
        world.expect(msgs::WorldHandshakeDone::TYPE_ID).await;
        world.expect(msgs::WorldLogin::TYPE_ID).await;
        world.send_frame(Flag::Deflated, &[login_finished()]).await;
        let mut mapdata = server.accept_world().await;
        mapdata.expect(msgs::WorldPostLoginAck::TYPE_ID).await;
        mapdata
            .send_frame(
                Flag::Deflated,
                &[
                    raw(msgs::WorldPostLoginAckAck::TYPE_ID, vec![]),
                    raw(
                        msgs::WorldMapData::TYPE_ID,
                        vec![RawField::bytes(0, vec![1u8; 5000])],
                    ),
                ],
            )
            .await;
        world.expect(msgs::WorldChannelJoin::TYPE_ID).await;
        world.expect(msgs::WorldChannelJoin2::TYPE_ID).await;
        world
            .send_frame(Flag::Deflated, &[raw(msgs::WorldData::TYPE_ID, vec![])])
            .await;
        world.expect(msgs::WorldReady::TYPE_ID).await;
        world
            .send_frame(Flag::Deflated, &[local_player_loaded(ENTITY)])
            .await;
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
        // No channel number this time: the client joins channel 0, as P1.
        let nm = nm_with_texts(&[&server.world_addr().to_string()]);
        as_login(&mut as_conn, &nm).await;
        let mut world = server.accept_world().await;
        world_handshake(&mut world).await;
        world_login_request(&mut world).await;
        world.send(&login_finished()).await;
        let mut mapdata = server.accept_world().await;
        mapdata_ack(&mut mapdata).await;
        let join = world.expect(msgs::WorldChannelJoin::TYPE_ID).await;
        let typed = msgs::WorldChannelJoin::from_raw(&join.raw).expect("typed");
        assert_eq!(typed.channel_id, 0);
        assert_eq!(join.raw.fields[0].wire, 0, "channel 0 travels as wire 0");
        world.expect(msgs::WorldChannelJoin2::TYPE_ID).await;
        // A player-loaded message before WORLD_DATA is dropped, as P1 does.
        world.send(&local_player_loaded(5)).await;
        world.send(&raw(msgs::WorldData::TYPE_ID, vec![])).await;
        let started = tokio::time::Instant::now();
        world.expect(msgs::WorldReady::TYPE_ID).await;
        assert!(
            started.elapsed() >= Duration::from_millis(80),
            "READY waited for the timer"
        );
        world.send(&local_player_loaded(ENTITY)).await;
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
    assert_eq!(session.channel_id(), None);
    let notes: Vec<String> = session.trace().notes().map(|(_, n)| n.to_owned()).collect();
    assert!(
        notes.iter().any(|n| n.contains("$Channel_World#")),
        "{notes:?}"
    );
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
    // The NM carried "[::1]:<port>"; the map-data connection went to the same peer.
    assert_eq!(
        session.world_address().map(ToString::to_string),
        Some(world_addr.to_string())
    );
    assert_eq!(session.peer(trove_client::Conn::MapData), Some(world_addr));
    let _ = script.await.expect("server script");
    session.close().await;
}
