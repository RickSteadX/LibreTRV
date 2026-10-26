//! `logs_never_contain_secrets`: the headless client logs in end to end with distinctive marker
//! values, with every log of the process (troved, trove-client, the frame layer, the store)
//! captured at trace level in text and JSON, without troved's redacting writer. The paths that
//! see the markers are all walked: a full login with movement and a clean close, a login of an
//! unknown account, and a world login with a token changed on the way.
//!
//! A class switch (`SetClass`), an unhandled net event and inventory requests (a trash, a split and
//! a split the rules refuse, its count a marker) are part of the login's in-game part.
//! troved builds its players into its synthetic shared entry from made-up class bodies
//! (`HubEntry::synthetic`), so the own entity it builds carries the player's display
//! name: a marker name, and the mark every string of the class bodies carries, must reach the
//! client but never the logs, the client's output or (the class body's) the database, but for
//! the prefab paths of the items the player holds, which the items table keeps. A second
//! player comes in meanwhile, so each is shown the other: the other's marker name and the class
//! body's strings reach the other client in `WORLD_PLAYER_FULL_DATA`, never the logs or either
//! client's output.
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
use trove_codec::generated::exe_103_457 as wire;
use trove_codec::ticket::{PLACEHOLDER_SIGNATURE, PLACEHOLDER_TOKEN};
use trove_codec::{Message, RawMessage};

use support::e2e::*;
use support::entry::STARTER;
use support::*;

const GLYPH: u64 = 918_273_645_546_381;
const EMAIL: &str = "zq.e2e.marker5@example.invalid";
const UNKNOWN_GLYPH: u64 = 918_273_645_546_382;
const UNKNOWN_EMAIL: &str = "zq.e2e.marker6@example.invalid";
/// The player's display name, which its own entity carries.
const NAME: &str = "Zqnamemarker7";
/// The mark every string of the made-up class bodies carries, which the own entity and the
/// others' entity carry.
const CLASS_MARKER: &str = troved::world::content::SYNTHETIC_MARK;
/// The second player: its Glyph account id, email and display name.
const GLYPH_B: u64 = 918_273_645_546_383;
const EMAIL_B: &str = "zq.e2e.marker9@example.invalid";
const NAME_B: &str = "Zqnamemarker9";
/// The count of an inventory request the rules refuse: never in the logs.
const COUNT_MARKER: i64 = 735_102_468;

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

    // Classes are owned, as the binary has them: a new player owns the starter alone.
    let content = troved::HubEntry::synthetic(Some(STARTER)).unwrap();
    let mut harness = Harness::start_with(Options {
        content: Some(Arc::new(content)),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(GLYPH, NAME).await;
    harness.allow_and_skip(GLYPH_B, NAME_B).await;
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
    // Classes are owned with built players: the player owns the starter only.
    session.switch_class(STARTER).await.unwrap();
    // A second player comes in and is shown the first; the first is shown the second.
    let entity_a = session.own_entity_id().unwrap();
    let identity_b = TestIdentity::with_email(GLYPH_B, EMAIL_B).unwrap();
    let mut session_b = login_with(harness.as_addr(), config_for(identity_b.clone())).await;
    let arrived = session_b
        .wait_for_event(TIMEOUT, |event| {
            matches!(event, Event::PlayerArrived { entity_id, .. } if *entity_id == entity_a)
        })
        .await
        .unwrap();
    let events_b = drain_until(
        &mut session_b,
        tokio::time::Instant::now() + Duration::from_millis(100),
    )
    .await;
    client_output.push_str(&serde_json::to_string(session_b.trace()).unwrap());
    client_output.push_str(&serde_json::to_string(&events_b).unwrap());
    client_output.push_str(&format!(
        "{arrived:?} {session_b:?} {identity_b:?} {events_b:?}"
    ));
    client_output.push_str(&format!("{:?}", session_b.close().await));
    session
        .send_net_event(&trove_client::NetEvent {
            name: "InvitePlayer".to_owned(),
            params: vec![
                trove_client::NetParam::text(EMAIL),
                trove_client::NetParam::Int(0),
            ],
            constant: Some(376),
        })
        .await
        .unwrap();
    // Inventory requests on the build bag's blocks, whose paths carry the class body's mark: the
    // second stack thrown away, a split of the first, and a split of more than the stack holds,
    // which the rules refuse.
    let entity = i64::try_from(entity_a).unwrap();
    let split = |count| trove_client::NetEvent {
        name: "SwapItemsWithinInventory".to_owned(),
        params: vec![
            trove_client::NetParam::Int64(entity),
            trove_client::NetParam::Int(201),
            trove_client::NetParam::Int(0),
            trove_client::NetParam::Int(54),
            trove_client::NetParam::Int(count),
        ],
        constant: None,
    };
    for request in [
        trove_client::NetEvent {
            name: "TrashItem".to_owned(),
            params: vec![
                trove_client::NetParam::Int(1),
                trove_client::NetParam::Int(100),
            ],
            constant: Some(201),
        },
        split(10),
        split(COUNT_MARKER),
    ] {
        session.send_net_event(&request).await.unwrap();
    }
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
    // The own entity carried both markers to the client.
    let loaded = first(
        &tap,
        Leg::World,
        Dir::ToClient,
        wire::WorldLocalPlayerLoaded::TYPE_ID,
    );
    let own = loaded.field(2).unwrap().value.as_bytes().unwrap();
    for marker in [NAME, CLASS_MARKER] {
        assert!(
            contains(own, marker.as_bytes()),
            "{marker} not in the own entity"
        );
    }
    // The second player reached the first as its full entity: its name and the class body's
    // string.
    let full = first(
        &tap,
        Leg::World,
        Dir::ToClient,
        wire::WorldPlayerFullData::TYPE_ID,
    );
    assert_eq!(
        support::entry::shown_entity(&full).name.as_deref(),
        Some(NAME_B)
    );
    let shown =
        troved::reading::read_zlib_unfinished(full.field(1).unwrap().value.as_bytes().unwrap())
            .unwrap();
    assert!(
        contains(&shown, CLASS_MARKER.as_bytes()),
        "the class body in the others' view"
    );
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
        GLYPH_B.to_string(),
        UNKNOWN_GLYPH.to_string(),
        EMAIL.to_owned(),
        UNKNOWN_EMAIL.to_owned(),
        "zq.e2e".to_owned(),
        PLACEHOLDER_TOKEN.to_owned(),
        PLACEHOLDER_SIGNATURE.to_owned(),
        "authTicket".to_owned(),
        COUNT_MARKER.to_string(),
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
    // The display names are the admin's to see (account.list), never the log's, not even as the
    // other player's name in an arrival; the class body's strings go to the clients only.
    assert!(admin_output.contains(NAME), "admin output captured");
    assert!(admin_output.contains(NAME_B), "admin output captured");
    for (what, text) in [("the log", &logs), ("the client's output", &client_output)] {
        for marker in [NAME, NAME_B, CLASS_MARKER, "Zqnamemarker"] {
            assert!(!text.contains(marker), "{marker} reached {what}");
        }
    }
    assert!(
        !admin_output.contains(CLASS_MARKER),
        "{CLASS_MARKER} reached the admin results"
    );

    // The database files, byte by byte; the Glyph account id is stored by design.
    let mut db_bytes = Vec::new();
    for suffix in ["", "-wal", "-shm"] {
        let mut path = harness.db_path.clone().into_os_string();
        path.push(suffix);
        db_bytes.extend(std::fs::read(&path).unwrap_or_default());
    }
    assert!(!db_bytes.is_empty());
    // The class body's strings stay out of the store, but for the prefab paths of the items a
    // new player holds, which the items table keeps by design.
    assert!(
        support::entry::marks_only_held_items(&db_bytes),
        "{CLASS_MARKER} reached the database"
    );
    for marker in markers
        .iter()
        .filter(|marker| **marker != GLYPH.to_string() && **marker != GLYPH_B.to_string())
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
