//! End to end: the headless test client (libretrv-client) against trvd in-process, on loopback
//! with OS-assigned ports and made-up framing keys.
//!
//! Each test drives the real client through trvd's AS, world and map-data roles and checks
//! the outcome on both sides: what the client reached (its stage trace and events) and what
//! trvd reports over the admin socket. The conversation these tests walk through is written
//! down step by step in docs/flows.md; [`login_reaches_in_game`] checks it message by message as
//! the client recorded it, and [`the_wire_framing_matches_docs_flows`] frame by frame as it
//! crossed the wire.
//!
//! Some tests put a [`Tap`] between client and trvd: it records the conversation (the session
//! tokens a test needs to know) and can change a message on the way, which is the only way to
//! make an unmodified client present a wrong token ([`wrong_token_refused`]).
//!
//! The world side runs on libretrv-world, hosted in trvd: [`class_switch_all_classes`] switches
//! through every class with a known wire number and restarts trvd on the same database file,
//! and [`a_silent_p1_like_client_stays_connected`] holds trvd to its idle policy.
//!
//! Every value is obviously fake: Glyph account ids from `900_000_000_001_000` up, placeholder
//! emails under `example.invalid`, tickets minted by libretrv-codec.

mod support;

use std::sync::Arc;
use std::time::Duration;

use libretrv_admin::Request;
use libretrv_admin::results::{ServerStatus, WorldSummary};
use libretrv_client::{ClientError, Conn, Event, FrameKind, Stage, Trace};
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message, RawMessage};
use libretrv_frame::Flag;
use libretrvd::world::classes::CLASS_NUMBERS;
use libretrvd::{ClassNumbering, Timeouts, protocol};

use support::e2e::*;
use support::*;

/// `(message, framing)` of every record of `conn` in the trace, sent or received, in order.
fn conversation(trace: &Trace, conn: Conn, sent: bool) -> Vec<(String, FrameKind)> {
    trace
        .stages
        .iter()
        .flat_map(|stage| if sent { &stage.sent } else { &stage.received })
        .filter(|record| record.conn == conn)
        .map(|record| (record.label(), record.frame))
        .collect()
}

fn steps(steps: &[(&str, FrameKind)]) -> Vec<(String, FrameKind)> {
    steps
        .iter()
        .map(|(name, frame)| ((*name).to_owned(), *frame))
        .collect()
}

async fn status(harness: &Harness) -> ServerStatus {
    harness
        .admin()
        .await
        .call_as(&Request::Status)
        .await
        .unwrap()
}

async fn hub_players(harness: &Harness) -> u32 {
    let worlds: Vec<WorldSummary> = harness
        .admin()
        .await
        .call_as(&Request::WorldList)
        .await
        .unwrap();
    worlds
        .iter()
        .find(|world| world.name == "hub")
        .unwrap()
        .players
}

/// The next event matching `wanted`, polling `session` (and answering keepalives) meanwhile.
async fn expect_event(
    session: &mut libretrv_client::Session,
    what: &str,
    wanted: impl FnMut(&Event) -> bool,
) -> Event {
    session
        .wait_for_event(TIMEOUT, wanted)
        .await
        .unwrap_or_else(|error| panic!("no {what}: {error}"))
}

/// Matches the class event of `entity`.
fn class_of(entity: u64) -> impl FnMut(&Event) -> bool {
    move |event| matches!(event, Event::ClassChanged { entity_id, .. } if *entity_id == entity)
}

/// Matches the arrival of player `entity`.
fn arrival_of(entity: u64) -> impl FnMut(&Event) -> bool {
    move |event| matches!(event, Event::PlayerArrived { entity_id, .. } if *entity_id == entity)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn login_reaches_in_game() {
    let mut harness = Harness::start().await;
    let glyph = 900_000_000_001_001;
    harness.allow_and_skip(glyph, "Lander").await;
    let session = login(&harness, glyph).await;

    // The client: every login stage reached in order, nothing the real client would not expect
    // noted, the hub assigned at trvd's world port with the hub's world id and kind.
    let trace = session.trace();
    let reached: Vec<Stage> = trace.started().map(|record| record.stage).collect();
    assert_eq!(reached, Stage::LOGIN.to_vec());
    assert!(trace.stages.iter().all(|record| record.is_done()));
    let notes: Vec<_> = trace.notes().collect();
    assert!(notes.is_empty(), "{notes:?}");
    let hub = harness.server().worlds().remove(0);
    let address = session.world_address().unwrap();
    assert_eq!(address.to_string(), format!("127.0.0.1:{}", hub.port));
    assert_eq!(session.world_id(), Some(protocol::wire_world_id(hub.id)));
    assert_eq!(session.world_kind(), Some(10));

    // The conversation, connection by connection (docs/flows.md). The client marks itself online
    // when NM_RECV_LOGIN arrives and asks for its global chat channel when NM_USERNAME does; trvd's
    // answers, the online line and the channel's confirmation, the last two NET_NMs, may still be
    // on their way when the client is in game.
    use FrameKind::{Deflated, LoginPair, Plain, RawPair};
    assert_eq!(
        conversation(trace, Conn::As, true),
        steps(&[
            ("AUTH_HANDSHAKE", Plain),
            ("AUTH_LOGIN", LoginPair),
            ("AUTH_SESSION_DATA", RawPair),
            ("AUTH_SESSION_DATA", Plain),
            ("AUTH_SESSION_DATA", Plain),
            ("AUTH_SESSION_DATA", Plain),
        ])
    );
    let mut received = conversation(trace, Conn::As, false);
    let nm = ("NET_NM", Plain);
    assert!(received.len() <= 16, "{received:?}");
    while received.len() > 14 {
        let answer = received.pop();
        assert_eq!(answer, steps(&[nm]).pop(), "the online line or the channel");
    }
    assert_eq!(
        received,
        steps(&[
            ("AUTH_HANDSHAKE_ACK", Plain),
            ("AUTH_RESP1", Plain),
            ("AUTH_RESP2", Plain),
            nm,
            nm,
            nm,
            nm,
            nm,
            nm,
            nm,
            nm,
            nm,
            // The friends list (crate::friends), then the word list (crate::moderation).
            nm,
            nm,
        ])
    );
    assert_eq!(
        conversation(trace, Conn::World, true),
        steps(&[
            ("WORLD_HANDSHAKE", Plain),
            ("WORLD_HANDSHAKE_DONE", Plain),
            ("WORLD_LOGIN", LoginPair),
            ("WORLD_CHANNEL_JOIN", Plain),
            ("WORLD_CHANNEL_JOIN2", Plain),
            ("WORLD_READY", Plain),
        ])
    );
    assert_eq!(
        conversation(trace, Conn::World, false),
        steps(&[
            ("WORLD_HANDSHAKE_ACK", Deflated),
            ("WORLD_PRE_CHALLENGE", Deflated),
            ("WORLD_LOGIN_FINISHED", Deflated),
            ("WORLD_DATA", Deflated),
            ("WORLD_004DBA16", Deflated),
            ("WORLD_LOCAL_PLAYER_LOADED", Deflated),
        ])
    );
    assert_eq!(
        conversation(trace, Conn::MapData, true),
        steps(&[("WORLD_POST_LOGIN_ACK", Plain)])
    );
    assert_eq!(
        conversation(trace, Conn::MapData, false),
        steps(&[
            ("WORLD_POST_LOGIN_ACK_ACK", Plain),
            ("WORLD_MAP_DATA", Plain)
        ])
    );
    // Across the connections, the entry in S1's order (login §4.1): WORLD_DATA, then the map
    // data, then WORLD_READY.
    let received: Vec<_> = trace
        .stages
        .iter()
        .flat_map(|stage| &stage.received)
        .collect();
    let arrived = |name: &str| {
        received
            .iter()
            .position(|record| record.name == Some(name))
            .unwrap_or_else(|| panic!("no {name}"))
    };
    let (world_data, map_data) = (arrived("WORLD_DATA"), arrived("WORLD_MAP_DATA"));
    assert!(world_data < map_data, "WORLD_MAP_DATA before WORLD_DATA");
    let ready = trace
        .stages
        .iter()
        .flat_map(|stage| &stage.sent)
        .find(|record| record.name == Some("WORLD_READY"))
        .unwrap();
    assert!(received[world_data].at_ms <= received[map_data].at_ms);
    assert!(received[map_data].at_ms <= ready.at_ms);

    // trvd: one session, in the hub, under the account's label.
    let status = status(&harness).await;
    assert_eq!(status.sessions.len(), 1);
    assert_eq!(status.sessions[0].world.as_deref(), Some("hub"));
    assert_eq!(status.sessions[0].account.label.as_deref(), Some("Lander"));
    assert_eq!(hub_players(&harness).await, 1);

    // A clean close ends the session on trvd's side as well.
    let summary = session.close().await;
    assert!(summary.clean, "{summary:?}");
    harness.wait_for_sessions(0).await;
    harness.wait_for_players(0).await;
    harness.stop().await;
}

/// `(flag, message names)` per frame, for comparing with [`Tap::framing`].
fn frames(expected: &[(Flag, &[&str])]) -> Vec<(Flag, Vec<String>)> {
    expected
        .iter()
        .map(|(flag, names)| (*flag, names.iter().map(|name| (*name).to_owned()).collect()))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_wire_framing_matches_docs_flows() {
    // The frames as they cross the wire, seen from the server's side through a tap: flags, the
    // padding-only leads of the login and raw pairs, trvd's messages one per frame except the
    // AS's NET_NM groups and the world entry's, which share frames (docs/flows.md, the frame
    // table and sections 1 to 3).
    let harness = Harness::start().await;
    let glyph = 900_000_000_001_003;
    harness.allow_and_skip(glyph, "Framed").await;
    let tap = Tap::start(&harness, untouched()).await;
    let session = login_with(tap.as_addr(), client_config(glyph)).await;
    wait_for_record(&tap, "WORLD_READY", |record| {
        record.iter().any(|frame| {
            frame
                .messages
                .iter()
                .any(|message| message.type_id == wire::WorldReady::TYPE_ID)
        })
    })
    .await;
    use Flag::{Deflated, Plain};
    assert_eq!(
        tap.framing(Leg::As, Dir::ToServer),
        frames(&[
            (Plain, &["AUTH_HANDSHAKE"]),
            (Plain, &[]),
            (Deflated, &["AUTH_LOGIN"]),
            (Deflated, &[]),
            (Plain, &["AUTH_SESSION_DATA"]),
            (Plain, &["AUTH_SESSION_DATA"]),
            (Plain, &["AUTH_SESSION_DATA"]),
            (Plain, &["AUTH_SESSION_DATA"]),
        ])
    );
    // trvd's NET_NM groups share a frame as the official AS's did; the last two frames, the online
    // line and the global channel's confirmation, may still be on their way.
    let mut to_client = tap.framing(Leg::As, Dir::ToClient);
    assert!(to_client.len() <= 11, "{to_client:?}");
    while to_client.len() > 9 {
        assert_eq!(to_client.pop(), frames(&[(Plain, &["NET_NM"])]).pop());
    }
    assert_eq!(
        to_client,
        frames(&[
            (Plain, &["AUTH_HANDSHAKE_ACK"]),
            (Plain, &["AUTH_RESP1"]),
            (Plain, &["AUTH_RESP2"]),
            (Plain, &["NET_NM", "NET_NM", "NET_NM"]),
            (Plain, &["NET_NM", "NET_NM"]),
            (Plain, &["NET_NM"]),
            (Plain, &["NET_NM", "NET_NM", "NET_NM"]),
            // The friends list and the word list, each in a frame of its own (crate::friends,
            // crate::moderation).
            (Plain, &["NET_NM"]),
            (Plain, &["NET_NM"]),
        ])
    );
    // The world login goes out as a login pair, with no empty frame before it.
    assert_eq!(
        tap.framing(Leg::World, Dir::ToServer),
        frames(&[
            (Plain, &["WORLD_HANDSHAKE"]),
            (Plain, &["WORLD_HANDSHAKE_DONE"]),
            (Plain, &[]),
            (Deflated, &["WORLD_LOGIN"]),
            (Plain, &["WORLD_CHANNEL_JOIN"]),
            (Plain, &["WORLD_CHANNEL_JOIN2"]),
            (Plain, &["WORLD_READY"]),
        ])
    );
    assert_eq!(
        tap.framing(Leg::World, Dir::ToClient),
        frames(&[
            // The world server compresses every frame from its ack on, as in S1 (login section 4.1).
            (Deflated, &["WORLD_HANDSHAKE_ACK"]),
            (Deflated, &["WORLD_PRE_CHALLENGE"]),
            (Deflated, &["WORLD_LOGIN_FINISHED"]),
            (Deflated, &["WORLD_DATA"]),
            (
                Deflated,
                &[
                    "WORLD_004DBA16",
                    "WORLD_LOCAL_PLAYER_LOADED",
                    // The respawn gate open, then `OnLoginBonus`.
                    "WORLD_ENTITY_UPDATE",
                    "WORLD_NET_EVENT"
                ],
            ),
        ])
    );
    assert_eq!(
        tap.framing(Leg::MapData, Dir::ToServer),
        frames(&[(Plain, &["WORLD_POST_LOGIN_ACK"])])
    );
    assert_eq!(
        tap.framing(Leg::MapData, Dir::ToClient),
        frames(&[
            (Plain, &["WORLD_POST_LOGIN_ACK_ACK"]),
            (Plain, &["WORLD_MAP_DATA"]),
        ])
    );
    drop(session);
}

/// A tap rewrite that changes the integer field `num` of every `type_id` trvd sends on
/// `leg`, by `xor`.
fn corrupt(leg: Leg, type_id: u32, num: u32, xor: u64) -> Rewrite {
    Arc::new(move |on, dir, mut message: RawMessage| {
        if on == leg && dir == Dir::ToClient && message.type_id == type_id {
            for field in &mut message.fields {
                if field.num == num
                    && let Some(value) = field.value.as_int()
                    && let Ok(value) = u64::try_from(value)
                {
                    *field = libretrv_codec::RawField::uint(num, value ^ xor);
                }
            }
        }
        message
    })
}

fn int_field(message: &RawMessage, num: u32) -> i128 {
    message.field(num).unwrap().value.as_int().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wrong_token_refused() {
    let harness = Harness::start().await;
    let glyph = 900_000_000_001_061;
    harness.allow_and_skip(glyph, "Forger").await;

    // AUTH_RESP1's token is changed on the way: the client presents in WORLD_LOGIN a token trvd
    // never issued, and trvd refuses the world login with status 00 00.
    let tap = Tap::start(
        &harness,
        corrupt(Leg::As, wire::AuthResp1::TYPE_ID, 0, 0x5a5a),
    )
    .await;
    let (error, stage) = login_error_with(tap.as_addr(), client_config(glyph)).await;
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
    assert_eq!(stage, Stage::WorldLogin);
    let issued = tap
        .first(Leg::As, Dir::ToClient, wire::AuthResp1::TYPE_ID)
        .unwrap();
    let presented = tap
        .first(Leg::World, Dir::ToServer, wire::WorldLogin::TYPE_ID)
        .unwrap();
    assert_eq!(int_field(&presented, 1), int_field(&issued, 0) ^ 0x5a5a);
    let answer = tap
        .first(Leg::World, Dir::ToClient, wire::WorldLoginFinished::TYPE_ID)
        .unwrap();
    let answer = wire::WorldLoginFinished::from_raw(&answer).unwrap();
    let status = answer.status.expect("a refusal carries a result");
    assert_eq!(
        (status.code, status.text.len()),
        (protocol::WORLD_LOGIN_REFUSED_CODE, 0)
    );
    drop(tap);
    harness.wait_for_sessions(0).await;

    // WORLD_LOGIN_FINISHED's token is changed: the world login went through, but trvd refuses
    // the map-data connection and closes it without an acknowledgement.
    let tap = Tap::start(
        &harness,
        corrupt(Leg::World, wire::WorldLoginFinished::TYPE_ID, 1, 1),
    )
    .await;
    let (error, stage) = login_error_with(tap.as_addr(), client_config(glyph)).await;
    assert!(
        matches!(
            error,
            ClientError::Closed {
                conn: Conn::MapData,
                ..
            } | ClientError::Io {
                conn: Conn::MapData,
                ..
            }
        ),
        "{error}"
    );
    assert_eq!(stage, Stage::MapData);
    assert!(
        tap.first(
            Leg::MapData,
            Dir::ToServer,
            wire::WorldPostLoginAck::TYPE_ID
        )
        .is_some()
    );
    assert!(
        tap.first(
            Leg::MapData,
            Dir::ToClient,
            wire::WorldPostLoginAckAck::TYPE_ID
        )
        .is_none()
    );
    drop(tap);
    harness.wait_for_sessions(0).await;

    // Untouched, the same account logs in: the refusals locked nothing.
    let session = login(&harness, glyph).await;
    drop(session);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_negative_client_constant_still_logs_in() {
    // The client constant (AUTH_LOGIN field 3, WORLD_LOGIN field 4) lost its wire and width to
    // redaction. trvd never reads it, so one the schema's u64 cannot hold, here a negative
    // zigzag value, refuses nothing.
    let harness = Harness::start().await;
    let glyph = 900_000_000_001_062;
    harness.allow_and_skip(glyph, "Signed").await;
    let rewrite: Rewrite = Arc::new(|_, dir, mut message: RawMessage| {
        let num = match message.type_id {
            wire::AuthLogin::TYPE_ID => 3,
            wire::WorldLogin::TYPE_ID => 4,
            _ => return message,
        };
        if dir == Dir::ToServer {
            for field in &mut message.fields {
                if field.num == num {
                    *field = libretrv_codec::RawField::int(num, -0x7E57_C0DE);
                }
            }
        }
        message
    });
    let tap = Tap::start(&harness, rewrite).await;
    let session = login_with(tap.as_addr(), client_config(glyph)).await;
    assert!(session.is_in_game());
    // The tap records what the client sent: the constant was there to replace.
    let login = tap
        .first(Leg::As, Dir::ToServer, wire::AuthLogin::TYPE_ID)
        .unwrap();
    assert!(login.field(3).is_some());
    let world_login = tap
        .first(Leg::World, Dir::ToServer, wire::WorldLogin::TYPE_ID)
        .unwrap();
    assert!(world_login.field(4).is_some());
    drop(session);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_silent_p1_like_client_stays_connected() {
    // trvd's own defaults, with the keepalive and dead-peer timers scaled down; in particular
    // there is no client-silence limit (`timeouts.idle`).
    let keepalive = Duration::from_millis(200);
    let dead_peer = Duration::from_secs(1);
    let harness = Harness::start_with(Options {
        timeouts: Timeouts {
            keepalive,
            dead_peer,
            ..Timeouts::default()
        },
        ..Options::default()
    })
    .await;
    assert_eq!(Timeouts::default().idle, None);
    let glyph = 900_000_000_001_101;
    harness.allow_and_skip(glyph, "Silent").await;

    // Like P1: after its login it sends nothing, keepalive answers included, and only reads. The
    // world and map-data connections, which trvd writes nothing on, stay up as well: their
    // peer's TCP stack answers the dead-peer probes.
    let mut silent = login_with(harness.as_addr(), silent_config(glyph)).await;
    let stay = dead_peer * 4;
    let started = tokio::time::Instant::now();
    let events = drain_until(&mut silent, started + stay).await;
    assert!(
        started.elapsed() >= stay,
        "the session ended early: {events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, Event::Disconnected { .. })),
        "a connection was closed: {events:?}"
    );
    // Twenty keepalive intervals, all of them left unanswered, on the AS: trvd keeps writing
    // there, as the official AS does, and sends no keepalive on world or map data.
    let keepalives_on = |conn: Conn| {
        events
            .iter()
            .filter(|event| {
                matches!(
                    event,
                    Event::Keepalive {
                        conn: on,
                        answered: false,
                    } if *on == conn
                )
            })
            .count()
    };
    assert!(keepalives_on(Conn::As) >= 10, "{events:?}");
    assert_eq!(keepalives_on(Conn::World), 0, "{events:?}");
    assert_eq!(keepalives_on(Conn::MapData), 0, "{events:?}");
    assert!(silent.is_in_game());
    let status = status(&harness).await;
    assert_eq!(status.sessions.len(), 1);
    assert_eq!(status.sessions[0].world.as_deref(), Some("hub"));
    assert_eq!(hub_players(&harness).await, 1);
    let summary = silent.close().await;
    assert!(summary.clean, "{summary:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn class_switch_all_classes() {
    let mut harness = Harness::start().await;
    let (glyph_a, glyph_b) = (900_000_000_001_091, 900_000_000_001_092);
    let account_a = i64::try_from(harness.allow_and_skip(glyph_a, "Switcher").await).unwrap();
    harness.allow_and_skip(glyph_b, "Observer").await;
    let mut a = login(&harness, glyph_a).await;
    let mut b = login(&harness, glyph_b).await;
    let entity_a = a.own_entity_id().unwrap();
    let class_event = |class, is_self| Event::ClassChanged {
        entity_id: entity_a,
        class: Some(class),
        is_self,
    };
    let ops = harness.server().world_ops();

    // A fresh account's class is the adventurer, 9 on the wire.
    expect_event(&mut b, "the arrival of A", arrival_of(entity_a)).await;
    let current = ops.class_of(account_a).await.unwrap();
    assert_eq!(
        (current.key.as_str(), current.wire),
        ("adventurer", Some(9))
    );

    // Every class of the exe's class enum, the starting one last. A is answered, B learns of each
    // switch through an update of A's entity, and trvd holds the new class. The test client
    // numbers classes the same way.
    assert_eq!(libretrv_client::choices::CLASS_NUMBERS, &CLASS_NUMBERS[..]);
    let numbers: Vec<(i64, &str)> = CLASS_NUMBERS
        .iter()
        .copied()
        .filter(|&(number, _)| number != 9)
        .chain([(9, "adventurer")])
        .collect();
    assert_eq!(numbers.len(), 18);
    for (class, stem) in numbers {
        a.switch_class(class).await.unwrap();
        let answered = expect_event(&mut a, "the class-switch reply", class_of(entity_a)).await;
        assert_eq!(answered, class_event(class, true));
        let seen = expect_event(&mut b, "a class switch", class_of(entity_a)).await;
        assert_eq!(seen, class_event(class, false));
        let current = ops.class_of(account_a).await.unwrap();
        assert_eq!((current.key.as_str(), current.wire), (stem, Some(class)));
    }

    // Numbers trvd has no class for are refused and tell no one: the next event B sees is
    // the next valid switch.
    for refused in [18, 20, -1, i64::MAX, i64::MIN] {
        a.switch_class(refused).await.unwrap();
    }
    a.switch_class(11).await.unwrap();
    let seen = expect_event(&mut b, "the switch to 11", class_of(entity_a)).await;
    assert_eq!(seen, class_event(11, false));
    assert_eq!(ops.class_of(account_a).await.unwrap().key, "lunarlancer");

    // The class survives a restart: it is in the database file...
    a.close().await;
    b.close().await;
    harness.stop().await;
    let lunarlancer = {
        let mut store = libretrv_store::Store::open(&harness.db_path).unwrap();
        let meta = store
            .profile()
            .load(libretrv_store::AccountId(account_a))
            .unwrap()
            .meta
            .unwrap();
        meta.value.active_class_id
    };
    let content = libretrvd::world::tables::placeholder();
    assert_eq!(
        lunarlancer,
        content
            .classes
            .by_key("lunarlancer")
            .map(|class| class.id.0),
        "libretrv-world's class id"
    );
    // ...and a restarted trvd puts A back in it.
    harness.restart().await;
    let a = login(&harness, glyph_a).await;
    let mut b = login(&harness, glyph_b).await;
    let entity_a = a.own_entity_id().unwrap();
    expect_event(
        &mut b,
        "the arrival of A after the restart",
        arrival_of(entity_a),
    )
    .await;
    let ops = harness.server().world_ops();
    assert_eq!(ops.class_of(account_a).await.unwrap().wire, Some(11));
    drop(a);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_replaced_class_table_maps_the_numbers() {
    // The class table is one replaceable value: with another numbering (another build's enum),
    // the client's number 1 names whatever class the table says, and only listed numbers work.
    let content = libretrvd::world::tables::placeholder();
    let numbering =
        ClassNumbering::from_stems(&content.classes, [(1, "tombraiser"), (2, "knight")]).unwrap();
    let harness = Harness::start_with(Options {
        class_numbering: Some(numbering),
        ..Options::default()
    })
    .await;
    let (glyph_a, glyph_b) = (900_000_000_001_093, 900_000_000_001_094);
    let account_a = i64::try_from(harness.allow_and_skip(glyph_a, "Mapped").await).unwrap();
    harness.allow_and_skip(glyph_b, "Viewer").await;
    let mut a = login(&harness, glyph_a).await;
    let mut b = login(&harness, glyph_b).await;
    let entity_a = a.own_entity_id().unwrap();
    // The default class (adventurer) has no number in this table, so B is told none.
    let ops = harness.server().world_ops();
    assert_eq!(ops.class_of(account_a).await.unwrap().wire, None);

    a.switch_class(0).await.unwrap(); // not in the table: refused
    a.switch_class(1).await.unwrap();
    let seen = expect_event(&mut b, "the switch", class_of(entity_a)).await;
    assert_eq!(
        seen,
        Event::ClassChanged {
            entity_id: entity_a,
            class: Some(1),
            is_self: false,
        }
    );
    let current = ops.class_of(account_a).await.unwrap();
    assert_eq!(
        (current.key.as_str(), current.wire),
        ("tombraiser", Some(1))
    );
}
