//! Failure cases against the scripted fake server: version rejection, login refusal, a world
//! address outside the allowed ranges, silence, anti-cheat challenges, malformed frames and
//! messages, and broken limits. Each must end the login with a clear error, recorded in the
//! trace, without hanging.

mod support;

use std::net::SocketAddr;
use std::time::Duration;

use support::{
    FakeServer, ServerConn, ack, as_handshake, as_login, config, login_finished, mapdata_ack,
    nm_assign, nm_with_texts, quick_config, raw, resp1, resp2, world_handshake,
    world_login_request,
};
use trove_client::choices::msgs;
use trove_client::{ClientConfig, ClientError, Conn, Session, Stage, guard};
use trove_codec::{Message, RawField};
use trove_frame::{Flag, FrameError};

const SHORT: Duration = Duration::from_millis(500);

async fn session_for(as_addr: SocketAddr, config: ClientConfig) -> Session {
    let target = guard::resolve(&as_addr.to_string(), Duration::from_secs(1))
        .await
        .expect("loopback passes the guard");
    Session::new(target, support::test_keys(), config).expect("session")
}

/// Runs the login against `server` and returns the error it ends with, after checking that the
/// trace recorded it in the stage the session stopped in.
async fn login_error(as_addr: SocketAddr, config: ClientConfig) -> (ClientError, Session) {
    let mut session = session_for(as_addr, config).await;
    let error = session.login().await.expect_err("the login must fail");
    let stage = session.stage();
    let record = session.stage_record(stage).expect("a login stage");
    assert_eq!(
        record.error.as_deref(),
        Some(error.to_string().as_str()),
        "the trace records the error in stage {stage}"
    );
    // A failed session cannot be driven further.
    assert!(matches!(session.login().await, Err(ClientError::Ended)));
    (error, session)
}

#[tokio::test]
async fn version_rejected_by_a_handshake_ack_without_field_0() {
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr();
    let script = tokio::spawn(async move {
        let mut conn = server.accept_as().await;
        conn.expect(msgs::AuthHandshake::TYPE_ID).await;
        conn.send(&raw(
            msgs::AuthHandshakeAck::TYPE_ID,
            vec![RawField::uint(1, 5)],
        ))
        .await;
        conn
    });
    let (error, session) = login_error(as_addr, config()).await;
    assert!(
        matches!(error, ClientError::VersionRejected { conn: Conn::As, .. }),
        "{error}"
    );
    assert_eq!(session.stage(), Stage::AsHandshake);
    drop(script.await.expect("script"));
}

#[tokio::test]
async fn version_rejected_by_auth_version_error() {
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr();
    let script = tokio::spawn(async move {
        let mut conn = server.accept_as().await;
        conn.expect(msgs::AuthHandshake::TYPE_ID).await;
        conn.send(&raw(msgs::AuthVersionError::TYPE_ID, vec![]))
            .await;
        conn
    });
    let (error, _) = login_error(as_addr, config()).await;
    assert!(error.to_string().contains("AUTH_VERSION_ERROR"), "{error}");
    drop(script.await.expect("script"));
}

#[tokio::test]
async fn version_rejected_by_the_world() {
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr();
    let script = tokio::spawn(async move {
        let mut as_conn = server.accept_as().await;
        as_handshake(&mut as_conn).await;
        as_login(&mut as_conn, &nm_assign(&server.world_addr().to_string())).await;
        let mut world = server.accept_world().await;
        world.expect(msgs::WorldHandshake::TYPE_ID).await;
        world
            .send(&raw(msgs::WorldHandshakeAck::TYPE_ID, vec![]))
            .await;
        (server, as_conn, world)
    });
    let (error, session) = login_error(as_addr, config()).await;
    assert!(
        matches!(
            error,
            ClientError::VersionRejected {
                conn: Conn::World,
                ..
            }
        ),
        "{error}"
    );
    assert_eq!(session.stage(), Stage::WorldHandshake);
    drop(script.await.expect("script"));
}

#[tokio::test]
async fn as_closing_after_the_login_is_a_refused_login() {
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr();
    let script = tokio::spawn(async move {
        let mut conn = server.accept_as().await;
        as_handshake(&mut conn).await;
        conn.expect(msgs::AuthLogin::TYPE_ID).await;
        conn.close().await;
    });
    let (error, session) = login_error(as_addr, config()).await;
    assert!(
        matches!(error, ClientError::LoginRefused { conn: Conn::As, .. }),
        "{error}"
    );
    assert_eq!(session.stage(), Stage::AsLogin);
    script.await.expect("script");
}

#[tokio::test]
async fn world_login_finished_with_status_00_00_is_a_refused_login() {
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr();
    let script = tokio::spawn(async move {
        let mut as_conn = server.accept_as().await;
        as_handshake(&mut as_conn).await;
        as_login(&mut as_conn, &nm_assign(&server.world_addr().to_string())).await;
        let mut world = server.accept_world().await;
        world_handshake(&mut world).await;
        world_login_request(&mut world).await;
        world
            .send(&raw(
                msgs::WorldLoginFinished::TYPE_ID,
                vec![RawField::bytes(0, vec![0u8, 0])],
            ))
            .await;
        (server, as_conn, world)
    });
    let (error, session) = login_error(as_addr, config()).await;
    assert!(
        matches!(
            error,
            ClientError::LoginRefused {
                conn: Conn::World,
                ..
            }
        ),
        "{error}"
    );
    assert_eq!(session.stage(), Stage::WorldLogin);
    drop(script.await.expect("script"));
}

/// The world address comes from the server, so it must pass the guard before any connection.
/// These are reserved ranges that route nowhere; the official addresses (51.77.91.76,
/// 13.115.152.46) are covered by the guard's unit tests, which never open a socket.
#[tokio::test]
async fn world_address_outside_the_allowed_ranges_is_refused_before_connecting() {
    for (address, rule) in [
        ("192.0.2.10", "documentation TEST-NET-1 192.0.2.0/24"),
        ("0.0.0.0", "unspecified address 0.0.0.0"),
        ("224.0.0.1", "multicast 224.0.0.0/4"),
        ("169.254.10.10", "link-local 169.254.0.0/16"),
        ("[2001:db8::1]", "IPv6 documentation 2001:db8::/32"),
        ("[fe80::1]", "IPv6 link-local fe80::/10"),
        // Unbracketed, as troved writes IPv6 literals: read as an address, then refused.
        ("2001:db8::2", "IPv6 documentation 2001:db8::/32"),
        ("fe80::2", "IPv6 link-local fe80::/10"),
    ] {
        let server = FakeServer::bind().await;
        let as_addr = server.as_addr();
        let world_port = server.world_addr().port();
        let nm_text = format!("{address}:{world_port}");
        let script = tokio::spawn(async move {
            let mut as_conn = server.accept_as().await;
            as_handshake(&mut as_conn).await;
            as_login(&mut as_conn, &nm_assign(&nm_text)).await;
            (server, as_conn)
        });
        let (error, session) = login_error(as_addr, config()).await;
        assert_eq!(error.guard_rule(), Some(rule), "{address}: {error}");
        assert!(error.to_string().contains(rule));
        assert_eq!(session.stage(), Stage::WorldConnect);
        assert!(session.peer(Conn::World).is_none());
        let (server, _as_conn) = script.await.expect("script");
        assert!(
            !server
                .world_connection_within(Duration::from_millis(100))
                .await,
            "{address}: nothing may connect anywhere"
        );
    }
}

#[tokio::test]
async fn world_address_with_an_invalid_port_is_a_protocol_error() {
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr();
    let script = tokio::spawn(async move {
        let mut as_conn = server.accept_as().await;
        as_handshake(&mut as_conn).await;
        as_login(&mut as_conn, &nm_with_texts(&["127.0.0.1:0"])).await;
        (server, as_conn)
    });
    let (error, _) = login_error(as_addr, config()).await;
    assert!(
        matches!(&error, ClientError::Protocol { conn: Conn::As, detail } if detail.contains("127.0.0.1:0")),
        "{error}"
    );
    drop(script.await.expect("script"));
}

/// After which step the fake server stops answering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SilentAfter {
    Accept,
    Login,
    WorldHandshake,
    PostLoginAck,
    Joins,
    Ready,
}

/// Plays the standard login until `at`, then holds the connections open without a word.
async fn serve_until(server: &FakeServer, at: SilentAfter) -> Vec<ServerConn> {
    let mut held = Vec::new();
    let mut as_conn = server.accept_as().await;
    if at == SilentAfter::Accept {
        held.push(as_conn);
        return held;
    }
    as_handshake(&mut as_conn).await;
    if at == SilentAfter::Login {
        as_conn.expect(msgs::AuthLogin::TYPE_ID).await;
        held.push(as_conn);
        return held;
    }
    as_login(&mut as_conn, &nm_assign(&server.world_addr().to_string())).await;
    held.push(as_conn);
    let mut world = server.accept_world().await;
    world_handshake(&mut world).await;
    if at == SilentAfter::WorldHandshake {
        held.push(world);
        return held;
    }
    world_login_request(&mut world).await;
    world.send(&login_finished()).await;
    let mut mapdata = server.accept_world().await;
    if at == SilentAfter::PostLoginAck {
        mapdata.expect(msgs::WorldPostLoginAck::TYPE_ID).await;
        held.extend([world, mapdata]);
        return held;
    }
    mapdata_ack(&mut mapdata).await;
    world.expect(msgs::WorldChannelJoin::TYPE_ID).await;
    world.expect(msgs::WorldChannelJoin2::TYPE_ID).await;
    if at == SilentAfter::Joins {
        held.extend([world, mapdata]);
        return held;
    }
    world.send(&raw(msgs::WorldData::TYPE_ID, vec![])).await;
    mapdata
        .send(&raw(msgs::WorldMapData::TYPE_ID, vec![]))
        .await;
    world.expect(msgs::WorldReady::TYPE_ID).await;
    held.extend([world, mapdata]);
    held
}

#[tokio::test]
async fn a_silent_server_times_out_in_every_stage() {
    for (at, stage, waiting_for) in [
        (
            SilentAfter::Accept,
            Stage::AsHandshake,
            "AUTH_HANDSHAKE_ACK",
        ),
        (SilentAfter::Login, Stage::AsLogin, "NET_NM"),
        (
            SilentAfter::WorldHandshake,
            Stage::WorldLogin,
            "WORLD_PRE_CHALLENGE",
        ),
        (
            SilentAfter::PostLoginAck,
            Stage::MapData,
            "WORLD_POST_LOGIN_ACK_ACK",
        ),
        (
            SilentAfter::Joins,
            Stage::JoinWorld,
            "WORLD_DATA or WORLD_MAP_DATA",
        ),
        (
            SilentAfter::Ready,
            Stage::LoadPlayer,
            "WORLD_LOCAL_PLAYER_LOADED",
        ),
    ] {
        let server = FakeServer::bind().await;
        let as_addr = server.as_addr();
        let script = tokio::spawn(async move {
            let held = serve_until(&server, at).await;
            (server, held)
        });
        let started = tokio::time::Instant::now();
        let (error, session) = login_error(as_addr, quick_config(SHORT)).await;
        match &error {
            ClientError::Timeout {
                stage: s,
                waiting_for: w,
                after,
            } => {
                assert_eq!(*s, stage, "{at:?}");
                assert!(w.contains(waiting_for), "{at:?}: waiting for {w}");
                assert_eq!(*after, SHORT);
            }
            other => panic!("{at:?}: expected a timeout, got {other}"),
        }
        assert!(error.is_timeout());
        assert_eq!(session.stage(), stage);
        assert!(
            started.elapsed() < Duration::from_secs(4),
            "{at:?} took too long"
        );
        drop(script.await.expect("script"));
    }
}

#[tokio::test]
async fn an_xc_challenge_on_the_world_connection_ends_the_login() {
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr();
    let script = tokio::spawn(async move {
        let mut as_conn = server.accept_as().await;
        as_handshake(&mut as_conn).await;
        as_login(&mut as_conn, &nm_assign(&server.world_addr().to_string())).await;
        let mut world = server.accept_world().await;
        world_handshake(&mut world).await;
        world_login_request(&mut world).await;
        world
            .send(&raw(
                msgs::WorldXcChallenge::TYPE_ID,
                vec![RawField::uint(0, 1), RawField::text(1, "0000000Achallenge")],
            ))
            .await;
        // The client must not answer it.
        world.expect_nothing(Duration::from_millis(200)).await;
        (server, as_conn, world)
    });
    let (error, _) = login_error(as_addr, config()).await;
    assert!(
        matches!(error, ClientError::XcChallenge { conn: Conn::World }),
        "{error}"
    );
    assert!(error.to_string().contains("never challenges"));
    drop(script.await.expect("script"));
}

/// `choices` promises that a challenge ends the session on any connection. Regression: on the
/// AS connection it was taken for an ordinary message and the login waited for a world
/// assignment until it timed out.
#[tokio::test]
async fn an_xc_challenge_on_the_as_connection_ends_the_login() {
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr();
    let script = tokio::spawn(async move {
        let mut conn = server.accept_as().await;
        as_handshake(&mut conn).await;
        conn.expect(msgs::AuthLogin::TYPE_ID).await;
        conn.send(&raw(
            msgs::WorldXcChallenge::TYPE_ID,
            vec![RawField::uint(0, 1), RawField::text(1, "0000000Achallenge")],
        ))
        .await;
        // The client must not answer it.
        conn.expect_nothing(Duration::from_millis(200)).await;
        (server, conn)
    });
    let (error, session) = login_error(as_addr, quick_config(Duration::from_secs(2))).await;
    assert!(
        matches!(error, ClientError::XcChallenge { conn: Conn::As }),
        "{error}"
    );
    assert_eq!(session.stage(), Stage::AsLogin);
    drop(script.await.expect("script"));
}

#[tokio::test]
async fn an_xc_challenge_on_the_mapdata_connection_ends_the_login() {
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
        mapdata.expect(msgs::WorldPostLoginAck::TYPE_ID).await;
        mapdata
            .send(&raw(
                msgs::WorldXcChallenge::TYPE_ID,
                vec![RawField::uint(0, 2)],
            ))
            .await;
        (server, as_conn, world, mapdata)
    });
    let (error, _) = login_error(as_addr, config()).await;
    assert!(
        matches!(
            error,
            ClientError::XcChallenge {
                conn: Conn::MapData
            }
        ),
        "{error}"
    );
    drop(script.await.expect("script"));
}

/// What the fake AS sends instead of a handshake ack.
#[derive(Debug, Clone, Copy)]
enum Garbage {
    /// Plain text, as if the port belonged to another service.
    Text,
    /// A frame with flag 7.
    BadFlag,
    /// A frame announcing a body far above the limit.
    Oversized,
    /// Half a frame, then the end of the stream.
    Truncated,
    /// A well-framed message without its end marker.
    NoEndMarker,
    /// A message whose total runs past its frame.
    Overrun,
}

async fn send_garbage(conn: &mut ServerConn, garbage: Garbage) {
    match garbage {
        Garbage::Text => conn.send_wire(b"HTTP/1.1 400 Bad Request\r\n\r\n").await,
        Garbage::BadFlag => {
            let mut frame = vec![16, 0, 0, 0, 7];
            frame.extend([0u8; 16]);
            conn.send_wire(&frame).await;
        }
        Garbage::Oversized => conn.send_wire(&[0x00, 0x00, 0x00, 0x02, 0x00]).await,
        Garbage::Truncated => {
            conn.send_wire(&[32, 0, 0, 0, 0, 1, 2, 3]).await;
            let _ = conn.wait_end(Duration::from_millis(1)).await;
        }
        Garbage::NoEndMarker => {
            // AUTH_HANDSHAKE_ACK with field 0 = 1 but no 0x0F.
            let frame = conn.seal(Flag::Plain, &[5, 0, 0, 0, 0x93, 0x58, 0x91, 0x0b, 0x01]);
            conn.send_wire(&frame).await;
        }
        Garbage::Overrun => {
            let frame = conn.seal(Flag::Plain, &[200, 0, 0, 0, 0x93, 0x58, 0x91, 0x0b, 0x0f]);
            conn.send_wire(&frame).await;
        }
    }
}

#[tokio::test]
async fn malformed_frames_and_messages_end_the_login() {
    for garbage in [
        Garbage::Text,
        Garbage::BadFlag,
        Garbage::Oversized,
        Garbage::Truncated,
        Garbage::NoEndMarker,
        Garbage::Overrun,
    ] {
        let server = FakeServer::bind().await;
        let as_addr = server.as_addr();
        let script = tokio::spawn(async move {
            let mut conn = server.accept_as().await;
            conn.expect(msgs::AuthHandshake::TYPE_ID).await;
            send_garbage(&mut conn, garbage).await;
            if matches!(garbage, Garbage::Truncated) {
                conn.close().await;
                None
            } else {
                Some(conn)
            }
        });
        let (error, session) = login_error(as_addr, quick_config(Duration::from_secs(2))).await;
        match (garbage, &error) {
            (Garbage::Text | Garbage::Oversized, ClientError::Frame { source, .. }) => {
                assert!(
                    matches!(source, FrameError::Oversized { .. }),
                    "{garbage:?}: {source}"
                );
            }
            (Garbage::BadFlag, ClientError::Frame { source, .. }) => {
                assert!(
                    matches!(source, FrameError::BadFlag { value: 7 }),
                    "{source}"
                );
            }
            (Garbage::Truncated, ClientError::Frame { source, .. }) => {
                assert!(matches!(source, FrameError::Truncated { .. }), "{source}");
            }
            (Garbage::NoEndMarker | Garbage::Overrun, ClientError::Malformed { conn, .. }) => {
                assert_eq!(*conn, Conn::As);
            }
            (garbage, other) => panic!("{garbage:?}: unexpected error {other}"),
        }
        assert_eq!(session.stage(), Stage::AsHandshake);
        drop(script.await.expect("script"));
    }
}

#[tokio::test]
async fn a_server_with_other_keys_is_a_frame_error() {
    let server = FakeServer::bind_with(support::other_keys()).await;
    let as_addr = server.as_addr();
    let script = tokio::spawn(async move {
        let mut conn = server.accept_as().await;
        // The client's frames do not open with these keys; answer blindly.
        conn.send(&ack(msgs::AuthHandshakeAck::TYPE_ID)).await;
        conn
    });
    let (error, _) = login_error(as_addr, config()).await;
    assert!(
        matches!(error, ClientError::Frame { conn: Conn::As, .. }),
        "{error}"
    );
    drop(script.await.expect("script"));
}

#[tokio::test]
async fn frame_and_message_limits_hold() {
    // Too many messages in one frame.
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr();
    let script = tokio::spawn(async move {
        let mut conn = server.accept_as().await;
        conn.expect(msgs::AuthHandshake::TYPE_ID).await;
        let keepalives = vec![raw(msgs::NetKeepalive::TYPE_ID, vec![]); 5];
        conn.send_frame(Flag::Plain, &keepalives).await;
        conn
    });
    let mut config = config();
    config.limits.max_messages_per_frame = 4;
    let (error, _) = login_error(as_addr, config).await;
    assert!(
        matches!(error, ClientError::Limit { limit: 4, .. }),
        "{error}"
    );
    drop(script.await.expect("script"));

    // A frame body above the configured limit.
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr();
    let script = tokio::spawn(async move {
        let mut conn = server.accept_as().await;
        conn.expect(msgs::AuthHandshake::TYPE_ID).await;
        let big = raw(
            msgs::AuthQueue::TYPE_ID,
            vec![RawField::bytes(0, vec![0u8; 4096])],
        );
        conn.send(&big).await;
        conn
    });
    let mut config = support::config();
    config.limits.max_body_len = 1024;
    let (error, _) = login_error(as_addr, config).await;
    assert!(
        matches!(
            &error,
            ClientError::Frame {
                source: FrameError::Oversized { max: 1024, .. },
                ..
            }
        ),
        "{error}"
    );
    drop(script.await.expect("script"));

    // Too many messages before the client is in game.
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr();
    let script = tokio::spawn(async move {
        let mut conn = server.accept_as().await;
        conn.expect(msgs::AuthHandshake::TYPE_ID).await;
        for _ in 0..4 {
            conn.send(&raw(msgs::NetKeepalive::TYPE_ID, vec![])).await;
        }
        conn
    });
    let mut config = support::config();
    config.limits.max_login_messages = 3;
    let (error, _) = login_error(as_addr, config).await;
    assert!(
        matches!(error, ClientError::Limit { limit: 3, .. }),
        "{error}"
    );
    drop(script.await.expect("script"));
}

/// A server message with more fields than the client's limit ends the login with a limit error;
/// the fields are counted before any is allocated.
#[tokio::test]
async fn a_message_over_the_field_limit_is_a_limit_error() {
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr();
    let script = tokio::spawn(async move {
        let mut conn = server.accept_as().await;
        conn.expect(msgs::AuthHandshake::TYPE_ID).await;
        let crowded = raw(msgs::AuthQueue::TYPE_ID, vec![RawField::uint(1, 7); 9]);
        conn.send(&crowded).await;
        conn
    });
    let mut config = config();
    config.limits.max_fields_per_message = 8;
    let (error, session) = login_error(as_addr, config).await;
    assert!(
        matches!(
            error,
            ClientError::Limit {
                conn: Conn::As,
                what: "fields in one message",
                limit: 8
            }
        ),
        "{error}"
    );
    assert_eq!(session.stage(), Stage::AsHandshake);
    drop(script.await.expect("script"));
}

#[tokio::test]
async fn nothing_listening_is_a_connect_error() {
    let port = {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        listener.local_addr().expect("addr").port()
    };
    let as_addr: SocketAddr = format!("127.0.0.1:{port}").parse().expect("addr");
    let (error, session) = login_error(as_addr, config()).await;
    assert!(
        matches!(error, ClientError::Connect { conn: Conn::As, .. }),
        "{error}"
    );
    assert_eq!(session.stage(), Stage::AsConnect);
}

#[tokio::test]
async fn the_as_address_itself_must_pass_the_guard() {
    for refused in [
        "51.77.91.76:6560",
        "13.115.152.46:80",
        "0.0.0.0:6560",
        "[ff02::1]:6560",
    ] {
        let error = Session::connect(refused, support::test_keys(), config())
            .await
            .expect_err("refused");
        assert!(error.guard_rule().is_some(), "{refused}: {error}");
    }
    let error = Session::connect("not an address", support::test_keys(), config())
        .await
        .expect_err("malformed");
    assert!(matches!(
        error,
        ClientError::Guard(trove_client::GuardError::Malformed { .. })
    ));
}

#[tokio::test]
async fn resp2_after_the_second_message_means_no_followup() {
    // RESP2 third: P1 skips the follow-up and carries on; the trace says why it was skipped.
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr();
    let script = tokio::spawn(async move {
        let mut as_conn = server.accept_as().await;
        as_handshake(&mut as_conn).await;
        as_conn.expect(msgs::AuthLogin::TYPE_ID).await;
        as_conn.send(&resp1()).await;
        as_conn.send(&raw(msgs::AuthQueue::TYPE_ID, vec![])).await;
        as_conn.send(&resp2()).await;
        as_conn.expect_nothing(Duration::from_millis(100)).await;
        as_conn
            .send(&nm_assign(&server.world_addr().to_string()))
            .await;
        let mut world = server.accept_world().await;
        world_handshake(&mut world).await;
        world_login_request(&mut world).await;
        (server, as_conn, world)
    });
    let mut session = session_for(as_addr, quick_config(SHORT)).await;
    let error = session
        .advance_to(Stage::WorldLogin)
        .await
        .expect_err("the fake world never finishes the login");
    assert!(error.is_timeout(), "{error}");
    let notes: Vec<String> = session.trace().notes().map(|(_, n)| n.to_owned()).collect();
    assert!(
        notes.iter().any(|n| n.contains("no follow-up")),
        "{notes:?}"
    );
    drop(script.await.expect("script"));
}
