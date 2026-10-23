//! End to end: the headless test client (trove-client) against troved in-process, on loopback
//! with OS-assigned ports and made-up framing keys (docs/07-test-client.md).
//!
//! Each test drives the real client through troved's AS, world and map-data roles and checks
//! the outcome on both sides: what the client reached (its stage trace and events) and what
//! troved reports over the admin socket. The conversation these tests walk through is written
//! down step by step in docs/flows.md; [`login_reaches_in_game`] checks it message by message as
//! the client recorded it, and [`the_wire_framing_matches_docs_flows`] frame by frame as it
//! crossed the wire.
//!
//! Some tests put a [`Tap`] between client and troved: it records the conversation (the session
//! tokens a test needs to know) and can change a message on the way, which is the only way to
//! make an unmodified client present a wrong token ([`wrong_token_refused`]).
//!
//! The world side runs on trove-world, hosted in troved: [`class_switch_all_classes`] switches
//! through every class with a known wire number and restarts troved on the same database file,
//! [`hub_protected_area_exists`] checks the hub's centre, and
//! [`admin_protect_and_reset_take_effect_on_a_live_world`] shows the admin world methods acting
//! on the live world, through block edits made with troved's world operations (block edits have
//! no wire message yet). [`a_silent_p1_like_client_stays_connected`] holds troved to its idle
//! policy, and [`a_logout_ends_the_session`] to the client's logout notice.
//!
//! Every value is obviously fake: Glyph account ids from `900_000_000_001_000` up, placeholder
//! emails under `example.invalid`, tickets minted by trove-codec.

mod support;

use std::sync::Arc;
use std::time::Duration;

use trove_admin::results::{
    AccountSummary, AuditEntry, PendingLogin, ProtectedArea, ServerStatus, WorldResetReport,
    WorldSummary,
};
use trove_admin::{
    AccountAllowParams, AccountId, AccountParams, AccountRef, AllowPendingParams, AuditTailParams,
    DisplayName, GlyphAccountId, ImportSkipParams, ImportState, PendingToken, Request, WorldName,
    WorldParams, WorldProtectParams, WorldRef, WorldResetParams, WorldUnprotectParams,
};
use trove_client::{ClientError, Conn, Event, FrameKind, Logout, Movement, Stage, Trace, Vec3};
use trove_codec::generated::exe_103_457 as wire;
use trove_codec::{Message, RawMessage};
use trove_frame::Flag;
use troved::trove_world::{Block, BlockId, BlockPos, RejectReason, WorldError, provisional};
use troved::world::classes::CLASS_NUMBERS;
use troved::{ClassNumbering, Timeouts, WorldOpError, protocol};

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
    session: &mut trove_client::Session,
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

fn ended(event: &Event) -> bool {
    matches!(
        event,
        Event::Disconnected {
            session_ended: true,
            ..
        }
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn login_reaches_in_game() {
    let mut harness = Harness::start().await;
    let glyph = 900_000_000_001_001;
    harness.allow_and_skip(glyph, "Lander").await;
    let session = login(&harness, glyph).await;

    // The client: every login stage reached in order, nothing the real client would not expect
    // noted, the hub assigned at troved's world port with the hub's world id and kind.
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

    // The conversation, connection by connection (docs/flows.md). The client asks for its
    // global chat channel when NM_USERNAME arrives; troved's confirmation, a last NET_NM, may still
    // be on its way when the client is in game.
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
    if received.len() == 13 {
        assert_eq!(
            received.pop(),
            steps(&[nm]).pop(),
            "the channel confirmation"
        );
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

    // troved: one session, in the hub, under the account's label.
    let status = status(&harness).await;
    assert_eq!(status.sessions.len(), 1);
    assert_eq!(status.sessions[0].world.as_deref(), Some("hub"));
    assert_eq!(status.sessions[0].account.label.as_deref(), Some("Lander"));
    assert_eq!(hub_players(&harness).await, 1);

    // A clean close ends the session on troved's side as well.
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
    // padding-only leads of the login and raw pairs, troved's messages one per frame except the
    // AS's NET_NM groups (docs/flows.md, the frame table and sections 1 to 3).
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
    // troved's NET_NM groups share a frame as the official AS's did; the last frame, the global
    // channel's confirmation, may still be on its way.
    let mut to_client = tap.framing(Leg::As, Dir::ToClient);
    if to_client.len() == 8 {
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
            (Deflated, &["WORLD_LOCAL_PLAYER_LOADED"]),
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn login_over_ipv6_loopback() {
    if std::net::TcpListener::bind("[::1]:0").is_err() {
        eprintln!("skipped: no IPv6 loopback on this host");
        return;
    }
    let glyph = 900_000_000_001_002;
    let dir = tempfile::tempdir().unwrap();
    let mut store = trove_store::Store::open(dir.path().join("troved.db")).unwrap();
    let admin = trove_store::Actor::Admin { uid: 0, pid: 1 };
    let account = store
        .accounts()
        .allow(admin, &glyph.to_string(), Some("Six"))
        .unwrap();
    store.import().skip(admin, account.id).unwrap();
    let server = troved::ServerBuilder::new(keys(), VERSION)
        .store(store)
        .hub_entry(synthetic_entry())
        .as_listen(vec!["[::1]:0".parse().unwrap()])
        .world_listen(vec!["::1".parse().unwrap()])
        .public_world_address("::1")
        .allowed_cidrs(vec!["::1/128".parse().unwrap()])
        .timeouts(timeouts())
        .start()
        .await
        .unwrap();

    // The world assignment carries the IPv6 literal in brackets; the client connects to it.
    let session = login_with(server.as_addrs()[0], client_config(glyph)).await;
    let hub_port = server.hub_port().unwrap();
    assert_eq!(
        session.world_address().unwrap().to_string(),
        format!("[::1]:{hub_port}")
    );
    assert!(session.trace().notes().next().is_none());
    session.close().await;
    server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_clients_see_each_other() {
    let harness = Harness::start().await;
    let (glyph_a, glyph_b) = (900_000_000_001_011, 900_000_000_001_012);
    harness.allow_and_skip(glyph_a, "Alpha").await;
    harness.allow_and_skip(glyph_b, "Bravo").await;
    let mut a = login(&harness, glyph_a).await;
    let mut b = login(&harness, glyph_b).await;
    let (entity_a, entity_b) = (a.own_entity_id().unwrap(), b.own_entity_id().unwrap());
    assert_ne!(entity_a, entity_b);
    // Players appear on the hub's spawn, the official hub's (63.5, 85, 64.5).
    let spawn_point = Vec3::new(63.5, 85.0, 64.5);
    assert_eq!(harness.server().worlds()[0].spawn, [63, 85, 64]);

    // B entered second and is shown A, as WORLD_PLAYER_FULL_DATA; A is told about B.
    let seen = expect_event(&mut b, "the arrival of A", arrival_of(entity_a)).await;
    assert_eq!(
        seen,
        Event::PlayerArrived {
            entity_id: entity_a,
            position: Some(spawn_point),
            is_self: false,
        }
    );
    let seen = expect_event(&mut a, "the arrival of B", arrival_of(entity_b)).await;
    assert!(seen.is_other_entity());

    // A moves (MovementUpdate); B sees A's transform, naming A, with A's values intact.
    let step = Movement {
        position: Vec3::new(61.5, 85.0, 62.25),
        velocity: Vec3::new(4.0, 0.0, -0.5),
    };
    a.send_movement(&step).await.unwrap();
    let moved = expect_event(&mut b, "A's movement", |event| {
        matches!(event, Event::EntityMoved { .. })
    })
    .await;
    assert_eq!(
        moved,
        Event::EntityMoved {
            entity_id: entity_a,
            position: Some(step.position),
            velocity: Some(step.velocity),
            // The first update tells the facing troved holds: none turned yet, so straight ahead.
            rotation: Some([0.0, 0.0, 0.0, 1.0]),
            is_self: false,
        }
    );

    // B moves; A sees it, and B is not sent its own movement back.
    let back = Movement {
        position: Vec3::new(70.0, 85.0, 60.0),
        velocity: Vec3::new(0.0, 0.0, 0.0),
    };
    b.send_movement(&back).await.unwrap();
    let moved = expect_event(&mut a, "B's movement", |event| {
        matches!(event, Event::EntityMoved { .. })
    })
    .await;
    assert_eq!(moved.entity_id(), Some(entity_b));
    assert!(moved.is_other_entity());
    let echoes = drain_until(
        &mut b,
        tokio::time::Instant::now() + Duration::from_millis(300),
    )
    .await;
    assert!(
        !echoes
            .iter()
            .any(|event| matches!(event, Event::EntityMoved { .. })),
        "{echoes:?}"
    );
    assert_eq!(hub_players(&harness).await, 2);

    // A leaves: B is told with WORLD_PLAYER_REMOVED.
    a.close().await;
    let left = expect_event(&mut b, "A leaving", |event| {
        matches!(event, Event::PlayerLeft { .. })
    })
    .await;
    assert_eq!(left.entity_id(), Some(entity_a));
    harness.wait_for_players(1).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wrong_version_refused() {
    let harness = Harness::start().await;
    let glyph = 900_000_000_001_081;
    harness.allow_and_skip(glyph, "Patched").await;

    // P1's build string against a 103-455 profile: refused at the AS handshake.
    let mut config = client_config(glyph);
    config.version = "STABLE-103-453".to_owned();
    let (error, stage) = login_error_with(harness.as_addr(), config).await;
    assert!(
        matches!(error, ClientError::VersionRejected { conn: Conn::As, .. }),
        "{error}"
    );
    assert_eq!(stage, Stage::AsHandshake);

    // Case does not matter (troved folds it, which costs the real client nothing).
    let mut config = client_config(glyph);
    config.version = VERSION.to_lowercase();
    let session = login_with(harness.as_addr(), config).await;
    drop(session);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unknown_account_refused_then_allowed_via_admin() {
    let harness = Harness::start().await;
    let glyph = 900_000_000_001_021;
    let mut admin = harness.admin().await;

    // Unknown: refused at the AS, and remembered for the admin under a masked id.
    let (error, stage) = login_error(&harness, glyph).await;
    assert!(is_as_refusal(&error), "{error}");
    assert_eq!(stage, Stage::AsLogin);
    let pending: Vec<PendingLogin> = admin.call_as(&Request::AccountPending).await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].masked_glyph_id, "***021");

    // Allowed from the pending list. Its first entrance would need the import relay, which
    // this build lacks, so it is still refused; import.skip lets the test account in.
    let allowed: AccountSummary = admin
        .call_as(&Request::AccountAllowPending(AllowPendingParams {
            token: PendingToken::new(pending[0].token.clone()).unwrap(),
            display_name: Some(DisplayName::new("Newcomer").unwrap()),
        }))
        .await
        .unwrap();
    assert!(allowed.allowed);
    let (error, _) = login_error(&harness, glyph).await;
    assert!(is_as_refusal(&error), "{error}");
    let _: trove_admin::results::ImportStatus = admin
        .call_as(&Request::ImportSkip(ImportSkipParams {
            account: AccountRef::Id(allowed.id),
            confirm: true,
        }))
        .await
        .unwrap();
    let session = login(&harness, glyph).await;
    let status = status(&harness).await;
    assert_eq!(status.sessions[0].account.id, allowed.id);
    assert_eq!(
        status.sessions[0].account.label.as_deref(),
        Some("Newcomer")
    );
    drop(session);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn import_needed_refused_until_import_skip() {
    let harness = Harness::start().await;
    let glyph = 900_000_000_001_031;
    let mut admin = harness.admin().await;
    let account: AccountSummary = admin
        .call_as(&Request::AccountAllow(AccountAllowParams {
            glyph_account_id: GlyphAccountId::new(glyph.to_string()).unwrap(),
            display_name: Some(DisplayName::new("Importer").unwrap()),
        }))
        .await
        .unwrap();
    assert_eq!(account.import_state, ImportState::Never);

    // Allowed but never imported: the first entrance needs the relay; refused, every time.
    for _ in 0..2 {
        let (error, _) = login_error(&harness, glyph).await;
        assert!(is_as_refusal(&error), "{error}");
    }
    let skipped: trove_admin::results::ImportStatus = admin
        .call_as(&Request::ImportSkip(ImportSkipParams {
            account: AccountRef::Id(account.id),
            confirm: true,
        }))
        .await
        .unwrap();
    assert_eq!(skipped.state, ImportState::Imported);
    let session = login(&harness, glyph).await;
    session.close().await;
    harness.wait_for_sessions(0).await;

    // An armed re-import needs the relay too, until it is cancelled.
    let params = AccountParams {
        account: AccountRef::Id(account.id),
    };
    let armed: trove_admin::results::ImportStatus = admin
        .call_as(&Request::ImportArm(params.clone()))
        .await
        .unwrap();
    assert_eq!(armed.state, ImportState::Armed);
    let (error, _) = login_error(&harness, glyph).await;
    assert!(is_as_refusal(&error), "{error}");
    let _: trove_admin::results::ImportStatus =
        admin.call_as(&Request::ImportCancel(params)).await.unwrap();
    let session = login(&harness, glyph).await;
    drop(session);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn relogin_replaces_session() {
    let harness = Harness::start().await;
    let glyph = 900_000_000_001_041;
    harness.allow_and_skip(glyph, "Twice").await;

    // A second login while the first is in game replaces it: the first one's connections close.
    let mut first = login(&harness, glyph).await;
    let mut second = login(&harness, glyph).await;
    expect_event(&mut first, "the end of the replaced session", ended).await;
    assert!(!first.is_in_game());
    assert!(second.is_in_game());
    harness.wait_for_sessions(1).await;
    harness.wait_for_players(1).await;

    // A third login replaces the second as soon as the AS accepts it; while it waits for its
    // world login, a fourth is refused.
    let mut third = session_at(harness.as_addr(), client_config(glyph)).await;
    third.advance_to(Stage::AsLogin).await.unwrap();
    expect_event(&mut second, "the end of the second session", ended).await;
    let (error, stage) = login_error(&harness, glyph).await;
    assert!(is_as_refusal(&error), "{error}");
    assert_eq!(stage, Stage::AsLogin);
    third.login().await.unwrap();
    assert!(third.is_in_game());
    let status = status(&harness).await;
    assert_eq!(status.sessions.len(), 1);
    assert_eq!(status.sessions[0].world.as_deref(), Some("hub"));
    harness.wait_for_players(1).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn idle_client_is_dropped() {
    let idle = Duration::from_millis(1500);
    let harness = Harness::start_with(Options {
        timeouts: Timeouts {
            keepalive: Duration::from_millis(250),
            idle: Some(idle),
            ..timeouts()
        },
        ..Options::default()
    })
    .await;
    let (glyph_quiet, glyph_chatty) = (900_000_000_001_051, 900_000_000_001_052);
    harness.allow_and_skip(glyph_quiet, "Quiet").await;
    harness.allow_and_skip(glyph_chatty, "Chatty").await;

    // The quiet client reads but never answers keepalives (P1's behaviour); the chatty one pings
    // the AS after each keepalive and moves on the world connection, as the real client does
    // (trove-client's default, plus a movement update every 200 ms). Both are polled the whole
    // time.
    let mut quiet = login_with(harness.as_addr(), silent_config(glyph_quiet)).await;
    let mut chatty = login(&harness, glyph_chatty).await;
    let started = tokio::time::Instant::now();
    let keep_moving = async {
        let mut events = Vec::new();
        let step = Movement {
            position: Vec3::new(63.5, 85.0, 64.5),
            velocity: Vec3::new(0.0, 0.0, 0.0),
        };
        while started.elapsed() < idle * 2 {
            chatty.send_movement(&step).await.unwrap();
            events.extend(
                drain_until(
                    &mut chatty,
                    tokio::time::Instant::now() + Duration::from_millis(200),
                )
                .await,
            );
        }
        events
    };
    let (quiet_events, chatty_events) =
        tokio::join!(drain_until(&mut quiet, started + idle * 4), keep_moving);

    let ended_at = started.elapsed();
    let end = quiet_events.iter().position(ended).unwrap_or_else(|| {
        panic!("the quiet client was not dropped: {quiet_events:?}");
    });
    assert!(
        quiet_events[..end].iter().any(|event| matches!(
            event,
            Event::Keepalive {
                conn: Conn::As,
                answered: false,
            }
        )),
        "troved kept the quiet client informed: {quiet_events:?}"
    );
    assert!(!quiet.is_in_game());
    assert!(ended_at >= idle / 2, "dropped too early: {ended_at:?}");

    assert!(
        !chatty_events.iter().any(ended),
        "the chatty client was dropped: {chatty_events:?}"
    );
    assert!(
        chatty_events
            .iter()
            .filter(|event| matches!(
                event,
                Event::Keepalive {
                    conn: Conn::As,
                    answered: true
                }
            ))
            .count()
            >= 3,
        "{chatty_events:?}"
    );
    assert!(
        chatty_events
            .iter()
            .any(|event| matches!(event, Event::PingAnswered { .. })),
        "troved answers the AS pings: {chatty_events:?}"
    );
    assert!(chatty.is_in_game());
    harness.wait_for_sessions(1).await;
    let status = status(&harness).await;
    assert_eq!(status.sessions[0].account.label.as_deref(), Some("Chatty"));
}

/// A tap rewrite that changes the integer field `num` of every `type_id` troved sends on
/// `leg`, by `xor`.
fn corrupt(leg: Leg, type_id: u32, num: u32, xor: u64) -> Rewrite {
    Arc::new(move |on, dir, mut message: RawMessage| {
        if on == leg && dir == Dir::ToClient && message.type_id == type_id {
            for field in &mut message.fields {
                if field.num == num
                    && let Some(value) = field.value.as_int()
                    && let Ok(value) = u64::try_from(value)
                {
                    *field = trove_codec::RawField::uint(num, value ^ xor);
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

    // AUTH_RESP1's token is changed on the way: the client presents in WORLD_LOGIN a token troved
    // never issued, and troved refuses the world login with status 00 00.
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

    // WORLD_LOGIN_FINISHED's token is changed: the world login went through, but troved refuses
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
    // redaction. troved never reads it, so one the schema's u64 cannot hold, here a negative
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
                    *field = trove_codec::RawField::int(num, -0x7E57_C0DE);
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
async fn admin_flows_over_the_socket() {
    let harness = Harness::start().await;
    let glyph = 900_000_000_001_071;
    let account = harness.allow_and_skip(glyph, "Admined").await;
    let mut admin = harness.admin().await;
    let mut player = login(&harness, glyph).await;

    // What the admin sees of a player in game: the session in the hub and the account, by local
    // id and label, its Glyph id masked.
    let status = status(&harness).await;
    assert_eq!(status.sessions.len(), 1);
    assert_eq!(status.sessions[0].account.id, AccountId(account));
    assert_eq!(status.sessions[0].world.as_deref(), Some("hub"));
    assert_eq!(hub_players(&harness).await, 1);
    let accounts: Vec<AccountSummary> = admin.call_as(&Request::AccountList).await.unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].masked_glyph_id, "***071");
    assert_eq!(accounts[0].import_state, ImportState::Imported);
    let listed = admin.call(&Request::AccountList).await.unwrap().to_string();
    assert!(!listed.contains(&glyph.to_string()), "{listed}");

    // account.deny ends the live session: the player's connections close at once.
    let params = AccountParams {
        account: AccountRef::Id(AccountId(account)),
    };
    let denied: AccountSummary = admin
        .call_as(&Request::AccountDeny(params.clone()))
        .await
        .unwrap();
    assert!(!denied.allowed);
    expect_event(&mut player, "the end of the denied session", ended).await;
    harness.wait_for_sessions(0).await;
    harness.wait_for_players(0).await;
    let (error, _) = login_error(&harness, glyph).await;
    assert!(is_as_refusal(&error), "{error}");
    let audit: Vec<AuditEntry> = admin
        .call_as(&Request::AuditTail(AuditTailParams {
            n: 1,
            action_prefix: Some("account.".to_owned()),
        }))
        .await
        .unwrap();
    assert_eq!(audit[0].action, "account.deny");
    assert_eq!(
        audit[0].target.as_deref(),
        Some(&*format!("account:{account}"))
    );

    // account.allow lets the account back in, its import state kept.
    let allowed: AccountSummary = admin
        .call_as(&Request::AccountAllow(AccountAllowParams {
            glyph_account_id: GlyphAccountId::new(glyph.to_string()).unwrap(),
            display_name: None,
        }))
        .await
        .unwrap();
    assert!(allowed.allowed);
    assert_eq!(allowed.import_state, ImportState::Imported);
    let player = login(&harness, glyph).await;
    harness.wait_for_players(1).await;
    drop(player);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_silent_p1_like_client_stays_connected() {
    // troved's own defaults, with the keepalive and dead-peer timers scaled down; in particular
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
    // world and map-data connections, which troved writes nothing on, stay up as well: their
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
    // Twenty keepalive intervals, all of them left unanswered, on the AS: troved keeps writing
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
    // switch through an update of A's entity, and troved holds the new class. The test client
    // numbers classes the same way.
    assert_eq!(trove_client::choices::CLASS_NUMBERS, &CLASS_NUMBERS[..]);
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

    // Numbers troved has no class for are refused and tell no one: the next event B sees is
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
        let mut store = trove_store::Store::open(&harness.db_path).unwrap();
        let meta = store
            .profile()
            .load(trove_store::AccountId(account_a))
            .unwrap()
            .meta
            .unwrap();
        meta.value.active_class_id
    };
    let content = troved::world::tables::placeholder();
    assert_eq!(
        lunarlancer,
        content
            .classes
            .by_key("lunarlancer")
            .map(|class| class.id.0),
        "trove-world's class id"
    );
    // ...and a restarted troved puts A back in it.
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
    let content = troved::world::tables::placeholder();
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

/// The hub as a world reference.
fn hub_ref() -> WorldRef {
    WorldRef::Name(WorldName::new("hub").unwrap())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hub_protected_area_exists() {
    let mut harness = Harness::start().await;
    let glyph = 900_000_000_001_111;
    let account = i64::try_from(harness.allow_and_skip(glyph, "Visitor").await).unwrap();
    let (min, max) = provisional::HUB_PROTECTED_CENTRE;
    for round in ["first start", "after a restart"] {
        let mut admin = harness.admin().await;
        // world.areas: the hub's centre, defined once, by the server.
        let areas: Vec<ProtectedArea> = admin
            .call_as(&Request::WorldAreas(WorldParams { world: hub_ref() }))
            .await
            .unwrap();
        assert_eq!(areas.len(), 1, "{round}");
        assert_eq!((areas[0].aabb.min(), areas[0].aabb.max()), (min, max));
        assert_eq!(
            areas[0].label.as_deref(),
            Some(provisional::HUB_CENTRE_LABEL)
        );
        let audit: Vec<AuditEntry> = admin
            .call_as(&Request::AuditTail(AuditTailParams {
                n: 100,
                action_prefix: Some("world.".to_owned()),
            }))
            .await
            .unwrap();
        let actions: Vec<&str> = audit.iter().map(|row| row.action.as_str()).collect();
        assert_eq!(actions, ["world.create", "world.protect"], "{round}");
        let daemon = trove_admin::access::current_euid().unwrap();
        assert!(audit.iter().all(|row| row.actor_uid == daemon), "{round}");
        let worlds: Vec<WorldSummary> = admin.call_as(&Request::WorldList).await.unwrap();
        assert_eq!(worlds[0].areas, 1);

        // It is enforced on the live hub: an edit at the centre is refused, one outside is not.
        let session = login(&harness, glyph).await;
        let ops = harness.server().world_ops();
        let glass = Block::Palette(BlockId(2));
        let [x, y, z] = harness.server().worlds()[0].spawn;
        let refused = ops
            .edit_block(account, BlockPos::new(x, y, z), glass)
            .await
            .unwrap_err();
        assert!(
            matches!(
                refused,
                WorldOpError::World(WorldError::EditRejected(rejection))
                    if matches!(rejection.reason, RejectReason::Protected(_))
            ),
            "{round}"
        );
        let outside = BlockPos::new(max[0] + 1, y, z);
        assert!(ops.edit_block(account, outside, glass).await.is_ok());
        session.close().await;
        harness.wait_for_players(0).await;
        harness.restart().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_protect_and_reset_take_effect_on_a_live_world() {
    let mut harness = Harness::start().await;
    let glyph = 900_000_000_001_121;
    let account = i64::try_from(harness.allow_and_skip(glyph, "Builder").await).unwrap();
    let session = login(&harness, glyph).await;
    let mut admin = harness.admin().await;
    let ops = harness.server().world_ops();
    let hub = harness.server().worlds()[0].id;
    let glass = Block::Palette(BlockId(2));
    // Above the hub's ground (top layer y 84), away from its protected centre.
    let (built, plot) = (BlockPos::new(20, 85, 20), BlockPos::new(120, 85, 120));
    assert_eq!(ops.block_at(hub, built).await.unwrap(), Some(Block::Air));

    // An edit outside every protected area goes through.
    assert!(
        ops.edit_block(account, built, glass)
            .await
            .unwrap()
            .change
            .is_some()
    );

    // world.protect: the live world refuses edits in the new area at once.
    let area: ProtectedArea = admin
        .call_as(&Request::WorldProtect(WorldProtectParams {
            world: hub_ref(),
            aabb: trove_admin::Aabb::new([115, 0, 115], [125, 120, 125]).unwrap(),
            label: Some("test plot".to_owned()),
        }))
        .await
        .unwrap();
    let area_id = trove_store::AreaId(i64::try_from(area.id.0).unwrap());
    let live = ops.protected_areas(hub).await.unwrap().unwrap();
    assert!(live.iter().any(|protection| protection.id == area_id));
    let refused = ops.edit_block(account, plot, glass).await.unwrap_err();
    assert!(
        matches!(
            &refused,
            WorldOpError::World(WorldError::EditRejected(rejection))
                if rejection.reason == RejectReason::Protected(area_id)
        ),
        "{refused}"
    );

    // world.unprotect: lifted at once.
    let _: ProtectedArea = admin
        .call_as(&Request::WorldUnprotect(WorldUnprotectParams {
            world: hub_ref(),
            area_id: area.id,
        }))
        .await
        .unwrap();
    let live = ops.protected_areas(hub).await.unwrap().unwrap();
    assert!(!live.iter().any(|protection| protection.id == area_id));
    assert!(ops.edit_block(account, plot, glass).await.is_ok());

    // world.reset: the edits were written; the reset discards them, the live blocks revert, and
    // the next flush writes nothing back.
    let written = ops.flush().await.unwrap();
    assert!(written.chunks_written >= 1, "{written:?}");
    let reset: WorldResetReport = admin
        .call_as(&Request::WorldReset(WorldResetParams {
            world: hub_ref(),
            confirm: true,
        }))
        .await
        .unwrap();
    assert!(reset.chunk_edits_removed >= 1, "{reset:?}");
    for pos in [built, plot] {
        assert_eq!(ops.block_at(hub, pos).await.unwrap(), Some(Block::Air));
    }
    assert_eq!(ops.flush().await.unwrap().chunks_written, 0);

    // And it holds: after a restart the blocks are still the generated ones.
    session.close().await;
    harness.wait_for_players(0).await;
    harness.restart().await;
    let ops = harness.server().world_ops();
    for pos in [built, plot] {
        assert_eq!(ops.block_at(hub, pos).await.unwrap(), Some(Block::Air));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_logout_ends_the_session() {
    let harness = Harness::start().await;
    let (glyph_a, glyph_b) = (900_000_000_001_131, 900_000_000_001_132);
    harness.allow_and_skip(glyph_a, "Leaving").await;
    harness.allow_and_skip(glyph_b, "Staying").await;
    let a = login(&harness, glyph_a).await;
    let mut b = login(&harness, glyph_b).await;
    let entity_a = a.own_entity_id().unwrap();
    expect_event(&mut b, "the arrival of A", arrival_of(entity_a)).await;

    // The logout notice of a log off ({0: 2}): troved ends the session, and B sees A leave.
    let summary = a.logout(Logout::LogOff).await;
    assert!(summary.clean, "{summary:?}");
    let left = expect_event(&mut b, "A leaving", |event| {
        matches!(event, Event::PlayerLeft { .. })
    })
    .await;
    assert_eq!(left.entity_id(), Some(entity_a));
    harness.wait_for_sessions(1).await;
    // The account logs in again at once.
    let again = login(&harness, glyph_a).await;
    assert!(again.is_in_game());
}
