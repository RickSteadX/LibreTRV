//! A full login with distinctive marker values in the ticket, the email, the account id, the
//! client constant, a chat channel name, chat lines (admin commands among them), the tokens, the
//! made-up class body troved builds its players from (a string of it) and the display name the
//! own entity carries, and a visible puppet's name, which the client gets in the puppet's full
//! entity beside the class body's string, and a line the puppet says, then the profile's reset, logged at trace level in both
//! formats without the redaction writer, plus the refusal paths that see the same markers (unknown
//! account, wrong token, replayed map-data token, an oversized login frame). None of the markers
//! may appear:
//!
//! - in any log line (the display name included);
//! - in the `Debug` output of the server, its world endpoints or its lifecycle notifications (the
//!   display name included);
//! - in what the admin endpoint returns (`status`, `account.list`, `account.pending`,
//!   `audit.tail`, `puppet.add`, `puppet.act`, `puppet.list`; display names aside, which
//!   `account.list` shows);
//! - in the telemetry: its files, the callsite layer's table and `telemetry.export`, where the
//!   display names, the loopback address the test connects from, the player's entity id, the
//!   home directory and the user name are markers too;
//! - in the database: neither in the raw bytes of its files (tokens as decimal text and as
//!   little- and big-endian integers) nor in a dump of every table, where the Glyph account id
//!   may appear in `accounts.glyph_account_id` only (trove-store looks accounts up by it, by
//!   design), the class body's string only in the prefab paths of the items the player holds
//!   (kept by design too), and no integer column holds a token or the nonce.
//!
//! Before it, the headless client (trove-client) walks the same paths with markers of its own: a
//! full login through a recording tap with movement, a class switch, an unhandled net event and
//! inventory requests (a trash, a split and a split the rules refuse, its count a marker) while a
//! second player comes in, so each is shown the other in `WORLD_PLAYER_FULL_DATA`, then a login of
//! an unknown account and a world login with a token changed on the way. Its markers (the tokens
//! and the nonce as they crossed the wire, read off a [`Tap`]) must not appear in any of the above
//! either, nor in what the client hands out (its stage trace, events, errors and `Debug` output).
//!
//! This test installs the process-wide tracing subscriber, so it lives in its own test binary.

mod support;

use std::io::{self, Write};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rusqlite::types::ValueRef;
use tracing_subscriber::Layer;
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

const GLYPH: u64 = 918_273_645_546_372;
const EMAIL: &str = "zq.marker.mail7@example.invalid";
const TICKET_TOKEN: &str = "TKTMARKERq7w3e9TOKEN";
const TICKET_IP: &str = "198.51.100.231";
const SIGNATURE: &str = "SIGMARKERc2lnbmF0dXJlLW1hcmtlci1vbmx5LWZvci10ZXN0cw0K8vQx2A0Kd3E=";
const NONCE: i64 = 1_987_654_321;
const CHANNEL: &str = "Global_ChanMarkerQ5x#en";
const CHAT: &str = "ChatMarkerK4v";
/// The mark every string of the made-up class bodies carries, which the own entity and the others'
/// entity of a player carry.
const CLASS_MARKER: &str = troved::world::content::SYNTHETIC_MARK;
/// The display name, which the own entity carries (the admin may see it, the logs never).
const NAME: &str = "Zqnamemarker4";
/// A second account, played by a visible puppet whose `puppet.add` name is a marker: the client
/// is shown it in the puppet's full entity, and nothing else ever holds it.
const GLYPH_B: u64 = 918_273_645_546_375;
const NAME_B: &str = "Zqnamemarker6";
const PUPPET_NAME: &str = "Zqpuppetmarker7";
/// A line the puppet says: its listener's client gets it, nothing else ever holds it.
const SAID: &str = "SaidMarkerW8n";
/// trove-client's player, logged in through a tap: its Glyph account id, email and display name.
const CLIENT_GLYPH: u64 = 918_273_645_546_381;
const CLIENT_EMAIL: &str = "zq.e2e.marker5@example.invalid";
const CLIENT_NAME: &str = "Zqnamemarker7";
/// An account trove-client tries that is not on the allow-list.
const UNKNOWN_GLYPH: u64 = 918_273_645_546_382;
const UNKNOWN_EMAIL: &str = "zq.e2e.marker6@example.invalid";
/// The second trove-client player, shown the first: its Glyph account id, email and name.
const VIEWER_GLYPH: u64 = 918_273_645_546_383;
const VIEWER_EMAIL: &str = "zq.e2e.marker9@example.invalid";
const VIEWER_NAME: &str = "Zqnamemarker9";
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

impl Captured {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

fn file_bytes(path: &std::path::Path) -> Vec<u8> {
    std::fs::read(path).unwrap_or_default()
}

/// Every word of `text` (its runs of letters and digits).
fn words_of(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
}

/// Every string and object key in `value`, for the word checks of the telemetry.
fn strings_of(value: &serde_json::Value, into: &mut Vec<String>) {
    match value {
        serde_json::Value::String(text) => into.push(text.clone()),
        serde_json::Value::Array(values) => values.iter().for_each(|value| strings_of(value, into)),
        serde_json::Value::Object(map) => {
            for (key, value) in map {
                into.push(key.clone());
                strings_of(value, into);
            }
        }
        _ => {}
    }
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

/// trove-client's walk: everything the client handed out, and the tokens and nonces that crossed
/// the wire.
async fn client_walk(harness: &Harness) -> (String, [i64; 8]) {
    harness.allow_and_skip(CLIENT_GLYPH, CLIENT_NAME).await;
    harness.allow_and_skip(VIEWER_GLYPH, VIEWER_NAME).await;
    let identity = TestIdentity::with_email(CLIENT_GLYPH, CLIENT_EMAIL).unwrap();
    let mut client_output = String::new();

    // A full login through a recording tap, a few steps, a clean close.
    let tap = Tap::start(harness, untouched()).await;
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
    let identity_b = TestIdentity::with_email(VIEWER_GLYPH, VIEWER_EMAIL).unwrap();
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
                trove_client::NetParam::text(CLIENT_EMAIL),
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
    assert!(
        events
            .iter()
            .all(|event| !matches!(event, Event::Disconnected { .. })),
        "{events:?}"
    );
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
    for marker in [CLIENT_NAME, CLASS_MARKER] {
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
        Some(VIEWER_NAME)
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
    let tap = Tap::start(harness, changed).await;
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
    (client_output, tokens)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_secret_reaches_the_logs_debug_output_admin_results_or_the_database() {
    let captured = Captured::default();
    let text_sink = captured.clone();
    let json_sink = captured.clone();
    // The telemetry's layer, as the binary installs it: every warning and error by callsite.
    let callsites = troved::telemetry::CallsiteLayer::new();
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
        .with(
            callsites
                .clone()
                .with_filter(tracing_subscriber::filter::LevelFilter::WARN),
        )
        .init();

    // Players troved builds into its synthetic entry from made-up class bodies, which carry the
    // mark; classes are owned, as the binary has them.
    let content = Arc::new(troved::HubEntry::synthetic(Some(support::entry::STARTER)).unwrap());

    // The account may give chat commands: a fresh store gives it local id 1.
    let fae = trove_world::data::Data::builtin()
        .named("fae")
        .unwrap()
        .prefab
        .as_str();
    let mut harness = Harness::start_with(Options {
        content: Some(content),
        chat_accounts: vec![1],
        mobs: Some(Arc::new(troved::world::content::MobCatalog::synthetic())),
        spawn_templates: Some(spawn_templates(&[fae])),
        telemetry_files: true,
        ..Options::default()
    })
    .await;
    assert_eq!(harness.allow_and_skip(GLYPH, NAME).await, 1);
    assert_eq!(harness.allow_and_skip(GLYPH_B, NAME_B).await, 2);
    let (client_output, client_tokens) = client_walk(&harness).await;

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
            client_constant: Some(CLIENT_CONSTANT),
            session_nonce: NONCE,
            signature: trove_codec::Secret::new(SIGNATURE.to_owned()),
            ticket_xml: trove_codec::Secret::new(xml.clone()),
            ..Default::default()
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
    let resp2 = wire::AuthResp2::from_raw(&as_conn.expect(wire::AuthResp2::TYPE_ID).await).unwrap();
    let (token2, resp2_constant) = (resp2.followup_token.unwrap(), resp2.unknown_2.unwrap());
    as_conn.send_raw_pair(&login_followup(GLYPH, token2)).await;
    let assignment = loop {
        let nm = as_conn.expect(wire::NetNm::TYPE_ID).await;
        if let Some(assignment) = troved::reading::parse_world_assignment(&nm) {
            break assignment;
        }
    };
    let addr = SocketAddr::from(([127, 0, 0, 1], assignment.port));
    // A global chat channel whose name holds a marker: echoed, never logged.
    as_conn
        .send(&session_data(wire::ChannelJoin {
            channel_name: CHANNEL.to_owned(),
            channel_class: None,
            ..Default::default()
        }))
        .await;
    as_conn.expect(wire::NetNm::TYPE_ID).await;

    // A world login with a wrong token and the marker ticket: refused.
    let mut wrong = Client::connect(addr).await;
    wrong.send(&world_handshake(GLYPH, EMAIL)).await;
    wrong.expect(wire::WorldHandshakeAck::TYPE_ID).await;
    wrong
        .send(&RawMessage::empty(wire::WorldHandshakeDone::TYPE_ID))
        .await;
    wrong.expect(wire::WorldPreChallenge::TYPE_ID).await;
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
                channel_id: Some(assignment.world_id),
                unknown_fields: Vec::new(),
            }
            .to_raw(),
        )
        .await;
    world.expect(wire::WorldData::TYPE_ID).await;
    world
        .send(&RawMessage::empty(wire::WorldReady::TYPE_ID))
        .await;
    let loaded = world.expect(wire::WorldLocalPlayerLoaded::TYPE_ID).await;
    let entity = troved::reading::parse_local_player_loaded(&loaded).unwrap();
    world.expect(wire::WorldNetEvent::TYPE_ID).await;
    let own = loaded.field(2).unwrap().value.as_bytes().unwrap();
    for marker in [NAME, CLASS_MARKER] {
        assert!(
            contains(own, marker.as_bytes()),
            "{marker} not in the own entity"
        );
    }

    // A visible puppet with a marker name: the client is shown its full entity, the name and the
    // class body's string in it.
    let added = harness
        .admin()
        .await
        .call(&Request::PuppetAdd(trove_admin::PuppetAddParams {
            account: trove_admin::AccountRef::Id(trove_admin::AccountId(2)),
            world: None,
            name: Some(trove_admin::DisplayName::new(PUPPET_NAME).unwrap()),
            visible: true,
        }))
        .await
        .unwrap()
        .to_string();
    let full = world.expect(wire::WorldPlayerFullData::TYPE_ID).await;
    let shown = support::entry::shown_entity(&full);
    assert!(shown.parses);
    assert_eq!(shown.name.as_deref(), Some(PUPPET_NAME));
    let blob =
        troved::reading::read_zlib_unfinished(full.field(1).unwrap().value.as_bytes().unwrap())
            .unwrap();
    assert!(contains(&blob, CLASS_MARKER.as_bytes()), "the class body");
    // The puppet says a marker line: the client's AS connection gets it from the puppet's name.
    let said = harness
        .admin()
        .await
        .call(&Request::PuppetAct(trove_admin::PuppetActParams {
            puppet: 1,
            action: trove_admin::PuppetAction::Say {
                text: trove_admin::ChatText::new(format!("so {SAID} here")).unwrap(),
                channel: trove_admin::ChatChannel::Say,
            },
        }))
        .await
        .unwrap()
        .to_string();
    let line = loop {
        if let Some(line) = troved::reading::parse_player_line(&as_conn.next().await) {
            break line;
        }
    };
    assert_eq!(
        (line.sender.as_str(), line.text.as_str()),
        (PUPPET_NAME, format!("so {SAID} here").as_str())
    );

    // Chat lines holding a marker: a plain line (relayed, so it comes back), an unknown command
    // and a name `!spawn` does not know (both answered by system lines), then a command that
    // works. Only the command names and outcomes, and the relay's channel kind, may be logged.
    as_conn
        .send(&chat_line(&format!("hello {CHAT} there")))
        .await;
    assert_eq!(
        expect_player_line(&mut as_conn).await.text,
        format!("hello {CHAT} there")
    );
    for line in [
        format!("!{CHAT}"),
        format!("!spawn {CHAT}"),
        "!spawn fae".to_owned(),
    ] {
        as_conn.send(&chat_line(&line)).await;
        expect_system_line(&mut as_conn).await;
    }
    world.expect(wire::WorldSpawnEntity::TYPE_ID).await;
    world.expect(wire::WorldEntityUpdate::TYPE_ID).await;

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
    let mut admin_results = added + &said;
    for request in [
        Request::Status,
        Request::AccountList,
        Request::AccountPending,
        Request::AuditTail(trove_admin::AuditTailParams {
            n: 1000,
            action_prefix: None,
        }),
        Request::WorldList,
        Request::PuppetList,
    ] {
        let value = admin.call(&request).await.unwrap();
        admin_results.push_str(&value.to_string());
        admin_results.push('\n');
    }
    assert!(
        admin_results.contains("***372"),
        "the admin results are captured: {admin_results}"
    );
    assert!(admin_results.contains("***381"), "trove-client's account");
    assert!(
        admin_results.contains("***382"),
        "the unknown account is pending"
    );
    let debug_output = format!(
        "{:?}\n{:?}\n{:?}",
        harness.server(),
        harness.server().worlds(),
        harness.notifier
    );

    drop((world, as_conn));
    let _ = mapdata.closed().await;
    // The profile's reset, once the player is gone: logged by account id and counts.
    harness.wait_for_sessions(0).await;
    let reset = admin
        .call(&Request::AccountResetProfile(
            trove_admin::AccountResetProfileParams {
                account: trove_admin::AccountRef::Id(trove_admin::AccountId(1)),
                confirm: true,
            },
        ))
        .await
        .unwrap();
    // The player held what a new player holds: the starter class's weapon and the blocks.
    let held = troved::world::content::PlayerBuilder::synthetic()
        .starter_items(Some(STARTER))
        .len();
    assert_eq!(
        reset["removed"]["items"],
        serde_json::json!(held),
        "the reset counts the held items too: {reset}"
    );
    admin_results.push_str(&reset.to_string());
    // The telemetry's export of everything it kept, then its files once troved wrote them at
    // its stop.
    let export = admin
        .call(&Request::TelemetryExport(
            trove_admin::TelemetryExportParams {
                window: trove_admin::TelemetryWindow::All,
            },
        ))
        .await
        .unwrap();
    harness.stop().await;
    let mut telemetry_files = String::new();
    for file in std::fs::read_dir(harness.telemetry_dir()).unwrap() {
        let bytes = std::fs::read(file.unwrap().path()).unwrap();
        telemetry_files.push_str(&String::from_utf8(bytes).unwrap());
    }
    let counted = callsites.counted().join("\n");

    let logs = captured.text();
    assert!(logs.contains("login accepted"), "the capture works");
    assert!(
        logs.contains("admin chat command") && logs.contains("unknown name"),
        "the chat commands were logged"
    );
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
    assert!(
        logs.contains("profile reset by an admin"),
        "the reset was logged"
    );
    // trove-client's walk, on both sides.
    for expected in [
        "in game",
        "class switched",
        "net event not handled",
        "world login refused",
        "login refused: the account is not on the allow-list",
        "stage reached",
    ] {
        assert!(logs.contains(expected), "the capture lacks {expected:?}");
    }
    assert!(
        admin_results.contains(NAME),
        "the admin results name the account"
    );
    assert!(
        admin_results.contains(NAME_B),
        "the admin results name the puppet's account"
    );
    assert!(admin_results.contains(CLIENT_NAME) && admin_results.contains(VIEWER_NAME));
    for (what, text) in [("the log", &logs), ("Debug output", &debug_output)] {
        for marker in [NAME, NAME_B, "Zqnamemarker", "namemarker4", "namemarker6"] {
            assert!(!text.contains(marker), "{marker} reached {what}");
        }
    }
    // trove-client's own markers; a token or nonce with fewer than seven digits (a nonce, one
    // time in a few thousand) would match ordinary log text, so it is left out of the texts.
    let mut client_markers = vec![
        CLIENT_GLYPH.to_string(),
        VIEWER_GLYPH.to_string(),
        UNKNOWN_GLYPH.to_string(),
        CLIENT_EMAIL.to_owned(),
        UNKNOWN_EMAIL.to_owned(),
        "zq.e2e".to_owned(),
        PLACEHOLDER_TOKEN.to_owned(),
        PLACEHOLDER_SIGNATURE.to_owned(),
        "authTicket".to_owned(),
        COUNT_MARKER.to_string(),
    ];
    for value in client_tokens
        .iter()
        .filter(|value| value.unsigned_abs() >= 1_000_000)
    {
        client_markers.push(value.to_string());
        client_markers.push(format!("{value:x}"));
        client_markers.push(format!("{value:X}"));
    }
    for marker in &client_markers {
        assert!(
            !client_output.contains(marker.as_str()),
            "{marker} reached the client's output"
        );
    }
    for marker in [CLIENT_NAME, VIEWER_NAME, CLASS_MARKER, "Zqnamemarker"] {
        assert!(
            !client_output.contains(marker),
            "{marker} reached the client's output"
        );
    }

    let glyph = GLYPH.to_string();
    let mut token_values: Vec<i64> = [resp1, login_finished, NONCE]
        .into_iter()
        .chain(i64::try_from(token2))
        .chain(i64::try_from(resp2_constant))
        .chain(i64::try_from(CLIENT_CONSTANT))
        .collect();
    let mut token_texts = Vec::new();
    for value in &token_values {
        token_texts.push(value.to_string());
        token_texts.push(format!("{value:x}"));
        token_texts.push(format!("{value:X}"));
    }
    token_texts.push(token2.to_string());
    token_values.extend(client_tokens);
    // The Glyph account ids troved stores by design.
    let stored = [
        glyph.clone(),
        CLIENT_GLYPH.to_string(),
        VIEWER_GLYPH.to_string(),
    ];
    let markers: Vec<&str> = [
        glyph.as_str(),
        other.as_str(),
        EMAIL,
        TICKET_TOKEN,
        TICKET_IP,
        SIGNATURE,
        CHANNEL,
        "ChanMarkerQ5x",
        CHAT,
        "chatmarkerk4v",
        "authTicket",
        "zq.marker",
        CLASS_MARKER,
        PUPPET_NAME,
        "Zqpuppetmarker",
        SAID,
        "saidmarkerw8n",
    ]
    .into_iter()
    .chain(token_texts.iter().map(String::as_str))
    .chain(client_markers.iter().map(String::as_str))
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

    // The telemetry: its files, the layer's table and the export, with the display names, the
    // address the test connects from, the home directory and the user name as markers too.
    // The entity id is small, so it is looked for as a word of the texts and keys, never as a
    // count's digits; the layer's sites end in a line number and a count, left out of it.
    assert!(
        telemetry_files.contains("\"calls\"") && telemetry_files.contains("WORLD_READY"),
        "the telemetry wrote its record: {telemetry_files}"
    );
    assert_eq!(export["format"], "troveps-telemetry/1");
    assert!(
        export["calls"]
            .as_array()
            .is_some_and(|calls| !calls.is_empty()),
        "the export holds the calls"
    );
    let record: serde_json::Value =
        serde_json::from_str(telemetry_files.lines().next().unwrap()).unwrap();
    let run = record["run"].as_str().unwrap().to_owned();
    assert_eq!(export["runs"][0]["run"], 1, "runs are numbered: {export}");
    let mut times = export["calls"].as_array().unwrap().iter();
    assert!(
        times.all(|call| [&call["first"], &call["last"]]
            .iter()
            .all(|time| time.as_str().is_some_and(|time| time.ends_with(":00Z")))),
        "the export's times are cut to the hour"
    );
    let export_text = export.to_string();
    assert!(!export_text.contains(&run), "the export holds no run tag");
    let home = std::env::var("HOME").unwrap_or_default();
    let user = std::env::var("USER").unwrap_or_default();
    let mut telemetry_markers: Vec<&str> = markers.clone();
    telemetry_markers.extend([NAME, NAME_B, CLIENT_NAME, VIEWER_NAME, "Zqnamemarker"]);
    telemetry_markers.push("127.0.0.1");
    telemetry_markers.extend(
        [home.as_str(), user.as_str()]
            .into_iter()
            .filter(|m| m.len() >= 3),
    );
    for (what, text) in [
        ("the telemetry files", &telemetry_files),
        ("the callsite table", &counted),
        ("the telemetry export", &export_text),
    ] {
        for marker in &telemetry_markers {
            assert!(!text.contains(marker), "{marker} reached {what}");
        }
    }
    let entity = entity.to_string();
    let mut texts = Vec::new();
    strings_of(&export, &mut texts);
    for line in telemetry_files.lines() {
        strings_of(&serde_json::from_str(line).unwrap(), &mut texts);
    }
    for line in counted.lines() {
        let site = line.rsplit_once(' ').map_or(line, |(site, _)| site);
        texts.push(
            site.rsplit_once(':')
                .map_or(site, |(site, _)| site)
                .to_owned(),
        );
    }
    for text in &texts {
        assert!(
            words_of(text).all(|word| word != entity),
            "the entity id reached the telemetry: {text}"
        );
    }

    // The database files, byte by byte. The Glyph account id is stored by design.
    let mut files = Vec::new();
    for suffix in ["", "-wal", "-shm"] {
        let mut path = harness.db_path.clone().into_os_string();
        path.push(suffix);
        files.push(file_bytes(std::path::Path::new(&path)));
    }
    assert!(!files[0].is_empty());
    // The class bodies' mark only where the store keeps the prefab paths of the items a new
    // player holds (`support::entry::marks_only_held_items`).
    for (index, bytes) in files.iter().enumerate() {
        for marker in markers
            .iter()
            .filter(|marker| !stored.contains(&marker.to_string()) && **marker != CLASS_MARKER)
        {
            assert!(
                !contains(bytes, marker.as_bytes()),
                "{marker} reached database file {index}"
            );
        }
        assert!(
            support::entry::marks_only_held_items(bytes),
            "{CLASS_MARKER} reached database file {index}"
        );
        for value in &token_values {
            for encoded in [value.to_le_bytes(), value.to_be_bytes()] {
                assert!(
                    !contains(bytes, &encoded),
                    "a token reached database file {index}"
                );
            }
        }
    }

    // And table by table: the Glyph account ids only where accounts are looked up by them, no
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
                !token_values.contains(value) && !stored.contains(&value.to_string()),
                "{table}.{column} holds a token, the nonce or the account id"
            ),
            ValueDump::Text(text) => {
                for marker in markers.iter().filter(|marker| **marker != CLASS_MARKER) {
                    let allowed = stored.contains(&marker.to_string())
                        && table == "accounts"
                        && column == "glyph_account_id"
                        && text == marker;
                    assert!(
                        allowed || !text.contains(marker),
                        "{marker} reached {table}.{column}"
                    );
                }
                assert!(
                    support::entry::marks_only_held_items(text.as_bytes()),
                    "{CLASS_MARKER} reached {table}.{column}"
                );
            }
        }
    }
}
