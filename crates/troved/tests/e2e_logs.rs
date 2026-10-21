//! `logs_never_contain_secrets`: the headless client logs in end to end with distinctive marker
//! values, with every log of the process (troved, trove-client, the frame layer, the store)
//! captured at trace level in text and JSON, without troved's redacting writer. The paths that
//! see the markers are all walked: a full login with movement and a clean close, a login of an
//! unknown account, and a world login with a token changed on the way.
//!
//! A class switch (`SetClass`) and an unhandled net event are part of the login's in-game part.
//!
//! The markers: the Glyph account ids, the emails, the minted ticket's token and signature, and
//! the session tokens and the nonce as they crossed the wire (read off a [`Tap`] between client
//! and troved). None may appear in the logs, in what the client hands out (its stage trace,
//! events, errors and `Debug` output), in what the admin endpoint returns, or in the bytes of the
//! database files (where the Glyph account id is kept by design, so it is the one exception
//! there). `log_capture.rs` checks the database table by table with troved's own test client.
//!
//! This test installs the process-wide tracing subscriber, so it lives in its own test binary.

mod support;

use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use trove_admin::Request;
use trove_client::{Event, Movement, TestIdentity, Vec3};
use trove_codec::generated::p1_103_455 as wire;
use trove_codec::ticket::{PLACEHOLDER_SIGNATURE, PLACEHOLDER_TOKEN};
use trove_codec::{Message, RawMessage};

use support::e2e::*;
use support::*;

const GLYPH: u64 = 918_273_645_546_381;
const EMAIL: &str = "zq.e2e.marker5@example.invalid";
const UNKNOWN_GLYPH: u64 = 918_273_645_546_382;
const UNKNOWN_EMAIL: &str = "zq.e2e.marker6@example.invalid";

#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

/// The first message of `type_id` the tap passed on `leg` going `dir`.
fn first(tap: &Tap, leg: Leg, dir: Dir, type_id: u32) -> RawMessage {
    tap.first(leg, dir, type_id)
        .unwrap_or_else(|| panic!("the tap saw no 0x{type_id:08X}"))
}

/// An integer field of a recorded message, as i64 (tokens are below 2^63, the nonce is an i32).
fn token(message: &RawMessage, num: u32) -> i64 {
    let value = message.field(num).unwrap().value.as_int().unwrap();
    i64::try_from(value).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn logs_never_contain_secrets() {
    let captured = Captured::default();
    let (text_sink, json_sink) = (captured.clone(), captured.clone());
    tracing_subscriber::registry()
        .with(tracing_subscriber::EnvFilter::new("trace"))
        .with(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(move || text_sink.clone()),
        )
        .with(
            tracing_subscriber::fmt::layer()
                .json()
                .with_writer(move || json_sink.clone()),
        )
        .init();

    let mut harness = Harness::start().await;
    harness.allow_and_skip(GLYPH, "Marker").await;
    let identity = TestIdentity::with_email(GLYPH, EMAIL).unwrap();
    let mut client_output = String::new();

    // A full login through a recording tap, a few steps, a clean close.
    let tap = Tap::start(&harness, untouched()).await;
    let mut session = login_with(tap.as_addr(), config_for(identity.clone())).await;
    for x in 0..3u8 {
        let step = Movement {
            position: Vec3::new(60.0 + f32::from(x), 85.0, 64.5),
            velocity: Vec3::new(1.0, 0.0, 0.0),
        };
        session.send_movement(&step).await.unwrap();
    }
    session.switch_class(7).await.unwrap();
    session
        .send_net_event(&trove_client::NetEvent {
            name: "InvitePlayer".to_owned(),
            params: vec![
                trove_client::NetParam::Text(EMAIL.to_owned()),
                trove_client::NetParam::Int(0),
            ],
            constant: Some(376),
        })
        .await
        .unwrap();
    let events = drain_until(
        &mut session,
        tokio::time::Instant::now() + Duration::from_millis(200),
    )
    .await;
    client_output.push_str(&serde_json::to_string(session.trace()).unwrap());
    client_output.push_str(&serde_json::to_string(&events).unwrap());
    client_output.push_str(&format!("{session:?} {identity:?} {events:?}"));
    client_output.push_str(&format!("{:?}", session.close().await));

    // The values that crossed the wire.
    let resp1 = token(
        &first(&tap, Leg::As, Dir::ToClient, wire::AuthResp1::TYPE_ID),
        0,
    );
    let resp2_message = first(&tap, Leg::As, Dir::ToClient, wire::AuthResp2::TYPE_ID);
    let (resp2, resp2_constant) = (token(&resp2_message, 1), token(&resp2_message, 2));
    let world_login = first(&tap, Leg::World, Dir::ToServer, wire::WorldLogin::TYPE_ID);
    assert_eq!(token(&world_login, 1), resp1, "the client echoes the token");
    let nonce = token(&world_login, 5);
    let finished = token(
        &first(
            &tap,
            Leg::World,
            Dir::ToClient,
            wire::WorldLoginFinished::TYPE_ID,
        ),
        1,
    );
    let ack = first(
        &tap,
        Leg::MapData,
        Dir::ToServer,
        wire::WorldPostLoginAck::TYPE_ID,
    );
    assert_eq!((token(&ack, 1), token(&ack, 2)), (nonce, finished));
    drop(tap);
    harness.wait_for_sessions(0).await;

    // An unknown account with markers of its own: refused at the AS.
    let unknown = TestIdentity::with_email(UNKNOWN_GLYPH, UNKNOWN_EMAIL).unwrap();
    let (error, _) = login_error_with(harness.as_addr(), config_for(unknown)).await;
    assert!(is_as_refusal(&error), "{error}");
    client_output.push_str(&format!("{error} {error:?}"));

    // A world login with a token changed on the way: refused with status 00 00.
    let changed = Arc::new(|leg, dir, message: RawMessage| {
        if leg == Leg::As && dir == Dir::ToClient && message.type_id == wire::AuthResp1::TYPE_ID {
            let issued = wire::AuthResp1::from_raw(&message).unwrap().resp1_token;
            return troved::protocol::auth_resp1(issued ^ 0x0f0f);
        }
        message
    });
    let tap = Tap::start(&harness, changed).await;
    let (error, _) = login_error_with(tap.as_addr(), config_for(identity)).await;
    assert!(
        matches!(error, trove_client::ClientError::LoginRefused { .. }),
        "{error}"
    );
    client_output.push_str(&format!("{error} {error:?}"));
    let refused_issued = token(
        &first(&tap, Leg::As, Dir::ToClient, wire::AuthResp1::TYPE_ID),
        0,
    );
    let refused_login = first(&tap, Leg::World, Dir::ToServer, wire::WorldLogin::TYPE_ID);
    let (refused_presented, refused_nonce) = (token(&refused_login, 1), token(&refused_login, 5));
    assert_eq!(refused_presented, refused_issued ^ 0x0f0f);
    drop(tap);
    harness.wait_for_sessions(0).await;

    // What the admin endpoint hands out.
    let mut admin = harness.admin().await;
    let mut admin_output = String::new();
    for request in [
        Request::Status,
        Request::AccountList,
        Request::AccountPending,
        Request::AuditTail(trove_admin::AuditTailParams {
            n: 1000,
            action_prefix: None,
        }),
    ] {
        admin_output.push_str(&admin.call(&request).await.unwrap().to_string());
    }
    assert!(admin_output.contains("***381"), "admin output captured");
    assert!(
        admin_output.contains("***382"),
        "the unknown account is pending"
    );
    harness.stop().await;

    let logs = String::from_utf8_lossy(&captured.0.lock().unwrap()).into_owned();
    // The capture works and covers both sides at trace level.
    for expected in [
        "login accepted",
        "in game",
        "class switched",
        "net event not handled",
        "world login refused",
        "login refused: the account is not on the allow-list",
        "stage reached",
        "opened frame",
        "\"level\":\"TRACE\"",
    ] {
        assert!(logs.contains(expected), "the capture lacks {expected:?}");
    }
    assert!(
        events
            .iter()
            .all(|event| !matches!(event, Event::Disconnected { .. })),
        "{events:?}"
    );

    let tokens = [
        resp1,
        resp2,
        resp2_constant,
        finished,
        nonce,
        refused_issued,
        refused_presented,
        refused_nonce,
    ];
    let mut markers: Vec<String> = vec![
        GLYPH.to_string(),
        UNKNOWN_GLYPH.to_string(),
        EMAIL.to_owned(),
        UNKNOWN_EMAIL.to_owned(),
        "zq.e2e".to_owned(),
        PLACEHOLDER_TOKEN.to_owned(),
        PLACEHOLDER_SIGNATURE.to_owned(),
        "authTicket".to_owned(),
    ];
    // Tokens are random below 2^63 and the nonce a random i32; a value with fewer than seven
    // digits (a nonce, one time in a few thousand) would match ordinary log text, so it is left
    // out of the text markers.
    for value in tokens
        .iter()
        .filter(|value| value.unsigned_abs() >= 1_000_000)
    {
        markers.push(value.to_string());
        markers.push(format!("{value:x}"));
        markers.push(format!("{value:X}"));
    }
    for (what, text) in [
        ("the log", &logs),
        ("the client's output", &client_output),
        ("the admin results", &admin_output),
    ] {
        for marker in &markers {
            assert!(!text.contains(marker.as_str()), "{marker} reached {what}");
        }
    }

    // The database files, byte by byte; the Glyph account id is stored by design.
    let mut db_bytes = Vec::new();
    for suffix in ["", "-wal", "-shm"] {
        let mut path = harness.db_path.clone().into_os_string();
        path.push(suffix);
        db_bytes.extend(std::fs::read(&path).unwrap_or_default());
    }
    assert!(!db_bytes.is_empty());
    for marker in markers
        .iter()
        .filter(|marker| **marker != GLYPH.to_string())
    {
        assert!(
            !contains(&db_bytes, marker.as_bytes()),
            "{marker} reached the database"
        );
    }
    for value in tokens {
        for encoded in [value.to_le_bytes(), value.to_be_bytes()] {
            assert!(
                !contains(&db_bytes, &encoded),
                "a token reached the database"
            );
        }
    }
}
