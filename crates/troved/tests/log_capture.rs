//! A full login with distinctive marker values in the ticket, the email, the account id and the
//! tokens, logged at trace level in both formats without the redaction writer, plus the refusal
//! paths that see the same markers (unknown account, wrong token, replayed map-data token, an
//! oversized login frame). None of the markers may appear:
//!
//! - in any log line;
//! - in the `Debug` output of the server, its world endpoints or its lifecycle notifications;
//! - in what the admin endpoint returns (`status`, `account.list`, `account.pending`,
//!   `audit.tail`);
//! - in the database: neither in the raw bytes of its files (tokens as decimal text and as
//!   little- and big-endian integers) nor in a dump of every table, where the Glyph account id
//!   may appear in `accounts.glyph_account_id` only (trove-store looks accounts up by it, by
//!   design) and no integer column holds a token or the nonce.
//!
//! This test installs the process-wide tracing subscriber, so it lives in its own test binary.

mod support;

use std::io::{self, Write};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use rusqlite::types::ValueRef;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use trove_admin::Request;
use trove_codec::generated::p1_103_453 as wire;
use trove_codec::{Message, RawMessage};

use support::*;

const GLYPH: u64 = 918_273_645_546_372;
const EMAIL: &str = "zq.marker.mail7@example.invalid";
const TICKET_TOKEN: &str = "TKTMARKERq7w3e9TOKEN";
const TICKET_IP: &str = "198.51.100.231";
const SIGNATURE: &str = "SIGMARKERc2lnbmF0dXJlLW1hcmtlci1vbmx5LWZvci10ZXN0cw0K8vQx2A0Kd3E=";
const NONCE: i32 = 1_987_654_321;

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

impl Captured {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

fn file_bytes(path: &std::path::Path) -> Vec<u8> {
    std::fs::read(path).unwrap_or_default()
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

/// Every value of every table, as `(table, column, value)`; integers in decimal, blobs lossily
/// as text.
fn dump_tables(path: &std::path::Path) -> Vec<(String, String, ValueDump)> {
    let db = rusqlite::Connection::open(path).unwrap();
    let tables: Vec<String> = db
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut out = Vec::new();
    for table in tables {
        let mut statement = db.prepare(&format!("SELECT * FROM \"{table}\"")).unwrap();
        let columns: Vec<String> = statement
            .column_names()
            .into_iter()
            .map(str::to_owned)
            .collect();
        let mut rows = statement.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            for (index, column) in columns.iter().enumerate() {
                let value = match row.get_ref(index).unwrap() {
                    ValueRef::Null => continue,
                    ValueRef::Integer(value) => ValueDump::Integer(value),
                    ValueRef::Real(value) => ValueDump::Text(value.to_string()),
                    ValueRef::Text(bytes) | ValueRef::Blob(bytes) => {
                        ValueDump::Text(String::from_utf8_lossy(bytes).into_owned())
                    }
                };
                out.push((table.clone(), column.clone(), value));
            }
        }
    }
    out
}

#[derive(Debug)]
enum ValueDump {
    Integer(i64),
    Text(String),
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_secret_reaches_the_logs_debug_output_admin_results_or_the_database() {
    let captured = Captured::default();
    let text_sink = captured.clone();
    let json_sink = captured.clone();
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

    // A ticket whose every distinctive value is a marker.
    let ticket = ticket(GLYPH, EMAIL);
    let xml = ticket
        .xml()
        .expose()
        .replace("PLACEHOLDER_OPAQUE_TOKEN", TICKET_TOKEN)
        .replace("127.0.0.1", TICKET_IP);
    assert!(xml.contains(TICKET_TOKEN) && xml.contains(TICKET_IP));
    let marker_world_login = |resp1_token: i64| {
        wire::WorldLogin {
            account_id: GLYPH,
            resp1_token,
            unknown_2: 1,
            session_nonce: NONCE,
            signature: trove_codec::Secret::new(SIGNATURE.to_owned()),
            ticket_xml: trove_codec::Secret::new(xml.clone()),
            unknown_fields: Vec::new(),
        }
        .to_raw()
    };

    // AS login.
    let mut as_conn = Client::connect(harness.as_addr()).await;
    assert!(as_handshake(&mut as_conn, VERSION).await);
    as_conn
        .send_login(&auth_login_with(GLYPH, &xml, SIGNATURE))
        .await;
    let resp1 = wire::AuthResp1::from_raw(&as_conn.expect(wire::AuthResp1::TYPE_ID).await)
        .unwrap()
        .resp1_token;
    let resp2 = as_conn.expect(wire::AuthResp2::TYPE_ID).await;
    let token2 = resp2
        .field(1)
        .and_then(|field| field.value.as_int())
        .and_then(|value| u64::try_from(value).ok())
        .unwrap();
    let nm = as_conn.expect(wire::NetNm::TYPE_ID).await;
    let assignment = troved::protocol::parse_world_assignment(&nm).unwrap();
    let addr = SocketAddr::from(([127, 0, 0, 1], assignment.port));

    // A world login with a wrong token and the marker ticket: refused.
    let mut wrong = Client::connect(addr).await;
    wrong.send(&world_handshake(GLYPH, EMAIL)).await;
    wrong.expect(wire::WorldHandshakeAck::TYPE_ID).await;
    wrong
        .send(&RawMessage::empty(wire::WorldHandshakeDone::TYPE_ID))
        .await;
    wrong.expect(wire::WorldPreChallenge::TYPE_ID).await;
    wrong.send_empty().await;
    wrong.send_login(&marker_world_login(resp1 ^ 0x77)).await;
    let refused =
        wire::WorldLoginFinished::from_raw(&wrong.expect(wire::WorldLoginFinished::TYPE_ID).await)
            .unwrap();
    assert!(refused.status.is_some());

    // World login with the same marker ticket, then map data and entry.
    let mut world = Client::connect(addr).await;
    world.send(&world_handshake(GLYPH, EMAIL)).await;
    world.expect(wire::WorldHandshakeAck::TYPE_ID).await;
    world
        .send(&RawMessage::empty(wire::WorldHandshakeDone::TYPE_ID))
        .await;
    world.expect(wire::WorldPreChallenge::TYPE_ID).await;
    world.send_empty().await;
    world.send_login(&marker_world_login(resp1)).await;
    let finished =
        wire::WorldLoginFinished::from_raw(&world.expect(wire::WorldLoginFinished::TYPE_ID).await)
            .unwrap();
    assert_eq!(finished.status, None);
    let login_finished = finished.login_finished_token;
    let mut mapdata = mapdata_flow(addr, GLYPH, NONCE, login_finished)
        .await
        .ok()
        .unwrap();
    world
        .send(
            &wire::WorldChannelJoin {
                channel_id: assignment.channel,
                unknown_fields: Vec::new(),
            }
            .to_raw(),
        )
        .await;
    world.expect(wire::WorldData::TYPE_ID).await;
    world
        .send(&RawMessage::empty(wire::WorldReady::TYPE_ID))
        .await;
    world.expect(wire::WorldLocalPlayerLoaded::TYPE_ID).await;

    // A refused login of an unknown account with the same markers, a replayed token, and an
    // oversized login frame that carries the marker ticket.
    let other = (GLYPH + 1).to_string();
    let mut unknown = Client::connect(harness.as_addr()).await;
    assert!(as_handshake(&mut unknown, VERSION).await);
    unknown
        .send_login(&auth_login_with(
            GLYPH + 1,
            &xml.replace(&GLYPH.to_string(), &other),
            SIGNATURE,
        ))
        .await;
    assert!(unknown.closed().await.is_empty());
    assert!(
        mapdata_flow(addr, GLYPH, NONCE, login_finished)
            .await
            .is_err()
    );
    let mut oversized = Client::connect(harness.as_addr()).await;
    assert!(as_handshake(&mut oversized, VERSION).await);
    let mut bulky = auth_login_with(GLYPH, &xml, SIGNATURE).encode().unwrap();
    let keepalive = wire::NetKeepalive::default().to_raw().encode().unwrap();
    while bulky.len() <= usize::try_from(troved::protocol::DEFAULT_MAX_LOGIN_FRAME).unwrap() {
        bulky.extend_from_slice(&keepalive);
    }
    let _ = oversized.send_deflated_payload(&bulky).await;
    assert!(oversized.closed().await.is_empty());

    // What the admin endpoint hands out, and Debug output of the server.
    let mut admin = harness.admin().await;
    let mut admin_results = String::new();
    for request in [
        Request::Status,
        Request::AccountList,
        Request::AccountPending,
        Request::AuditTail(trove_admin::AuditTailParams {
            n: 1000,
            action_prefix: None,
        }),
        Request::WorldList,
    ] {
        let value = admin.call(&request).await.unwrap();
        admin_results.push_str(&value.to_string());
        admin_results.push('\n');
    }
    assert!(
        admin_results.contains("***372"),
        "the admin results are captured: {admin_results}"
    );
    let debug_output = format!(
        "{:?}\n{:?}\n{:?}",
        harness.server(),
        harness.server().worlds(),
        harness.notifier
    );

    drop((world, as_conn));
    let _ = mapdata.closed().await;
    harness.stop().await;

    let logs = captured.text();
    assert!(logs.contains("login accepted"), "the capture works");
    assert!(
        !logs.contains("not wiped"),
        "every login frame was wiped after use"
    );
    assert!(logs.contains("opened frame"), "trace level is on");
    assert!(logs.contains("TRACE") && logs.contains("\"level\":\"TRACE\""));
    assert!(
        logs.contains("limits.max_login_frame"),
        "the oversized frame was refused"
    );

    let glyph = GLYPH.to_string();
    let token_values: Vec<i64> = [resp1, login_finished, i64::from(NONCE)]
        .into_iter()
        .chain(i64::try_from(token2))
        .collect();
    let mut token_texts = Vec::new();
    for value in &token_values {
        token_texts.push(value.to_string());
        token_texts.push(format!("{value:x}"));
        token_texts.push(format!("{value:X}"));
    }
    token_texts.push(token2.to_string());
    let markers: Vec<&str> = [
        glyph.as_str(),
        other.as_str(),
        EMAIL,
        TICKET_TOKEN,
        TICKET_IP,
        SIGNATURE,
        "authTicket",
        "zq.marker",
    ]
    .into_iter()
    .chain(token_texts.iter().map(String::as_str))
    .collect();
    for (what, text) in [
        ("the log", &logs),
        ("the admin results", &admin_results),
        ("Debug output", &debug_output),
    ] {
        for marker in &markers {
            assert!(!text.contains(marker), "{marker} reached {what}");
        }
    }

    // The database files, byte by byte. The Glyph account id is stored by design.
    let mut files = Vec::new();
    for suffix in ["", "-wal", "-shm"] {
        let mut path = harness.db_path.clone().into_os_string();
        path.push(suffix);
        files.push(file_bytes(std::path::Path::new(&path)));
    }
    assert!(!files[0].is_empty());
    for (index, bytes) in files.iter().enumerate() {
        for marker in markers.iter().filter(|marker| **marker != glyph) {
            assert!(
                !contains(bytes, marker.as_bytes()),
                "{marker} reached database file {index}"
            );
        }
        for value in &token_values {
            for encoded in [value.to_le_bytes(), value.to_be_bytes()] {
                assert!(
                    !contains(bytes, &encoded),
                    "a token reached database file {index}"
                );
            }
        }
    }

    // And table by table: the Glyph account id only where accounts are looked up by it, no
    // token or nonce in any column.
    let dump = dump_tables(&harness.db_path);
    assert!(
        dump.iter()
            .any(|(table, column, _)| table == "accounts" && column == "glyph_account_id"),
        "the dump covers the accounts table"
    );
    for (table, column, value) in &dump {
        match value {
            ValueDump::Integer(value) => assert!(
                !token_values.contains(value) && value.to_string() != glyph,
                "{table}.{column} holds a token, the nonce or the account id"
            ),
            ValueDump::Text(text) => {
                for marker in &markers {
                    let allowed = *marker == glyph
                        && table == "accounts"
                        && column == "glyph_account_id"
                        && text == &glyph;
                    assert!(
                        allowed || !text.contains(marker),
                        "{marker} reached {table}.{column}"
                    );
                }
            }
        }
    }
}
