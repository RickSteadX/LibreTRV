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
//! [`an_ice_mage_snares_a_spawned_mob_drops_an_icicle_on_it_and_wards_itself`] plays a made-up ice
//! mage on the ability engine.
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
use trove_client::{
    ClientError, Conn, Event, FrameKind, Logout, Movement, NetParam, Stage, Trace, Vec3,
};
use trove_codec::generated::exe_103_457 as wire;
use trove_codec::{Message, RawMessage};
use trove_entity::{Change, EntityView, UpdateView, Val};
use trove_frame::Flag;
use troved::reading::ShownObject;
use troved::trove_world::{
    Block, BlockId, BlockPos, RejectReason, WorldContent, WorldError, provisional,
};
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
            (Deflated, &["WORLD_NET_EVENT"]),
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

/// The made-up ice mage of the test below, the starter class (wire 6, keyed `icemage`): a shot at
/// slot type 17 whose bullet snares, a summon at slot type 1 costing 15 whose icicle lands as an
/// explosion that snares, and a ward at slot type 3 whose shield holds four mods. The hub entry
/// with its players, and the world content.
fn ice_mage() -> (Arc<troved::HubEntry>, Arc<WorldContent>) {
    use trove_content::tables::{
        AbilityUse, AbilityUses, ClassLook, DamageInfo, DamageParameters, Effect, EffectBase,
        EffectDetail, Explosion, MeleeShape, Modifier, Prefab, Prefabs, Projectile, SELF_CAST_USE,
        SHOOTER_USE, SUMMON_USE, SelfCast, Shield, Shooter, Skin, Spawner, StatEffect, Summon,
        UseKind, prefab_key,
    };
    use troved::world::content::{BaseStats, ClassBody, Equippable, PlayerBuilder};
    let skin = Skin {
        skeleton: "zqmage.skeleton.gr2".into(),
        ..Skin::default()
    };
    let bar = [(ICE_SHOT, 17), (ICE_CRASH, 1), (ICE_WARD, 3)];
    let item = |path: &str, slot| Equippable {
        path: path.into(),
        slot_type: Some(slot),
    };
    let class = ClassBody {
        look: ClassLook {
            skeleton: skin.skeleton.clone(),
            animation_set: "zqmage.gsf".into(),
            starter_items: Vec::new(),
            skins: [(1, "zqmage_lvl1".to_owned())].into(),
            abilities: [(1, vec![ICE_SHOT.to_owned()])].into(),
            removed: Default::default(),
        },
        skins: [("zqmage_lvl1".to_owned(), skin)].into(),
        abilities: bar.map(|(path, slot)| (1, item(path, slot))).into(),
        weapon: None,
    };
    let base = BaseStats::of(troved::trove_world::data::Data::builtin());
    let players = PlayerBuilder::from_parts([(6, class)].into(), Vec::new(), Vec::new(), base);
    let entry = troved::HubEntry::synthetic_with(players, Some(6)).unwrap();

    let hit = |damage_type, on_hit: &str| DamageParameters {
        hit: DamageInfo {
            flat: 10,
            damage_type,
            ..DamageInfo::DEFAULT
        },
        on_hit: prefab_key(on_hit),
        second_effect: String::new(),
    };
    let flying = |path: &str, hit, gravity| Prefab {
        path: prefab_key(path),
        components: vec![0x2E, 0xAE],
        projectile: Some(Projectile {
            life: 9.0,
            hit,
            mask: 0x40F,
            ..Projectile::default()
        }),
        gravity: Some(gravity),
        ..Prefab::default()
    };
    let effect = |path: &str, component, duration, detail| Prefab {
        path: prefab_key(path),
        components: vec![component],
        effect: Some(Effect {
            component,
            base: EffectBase {
                world_check: true,
                duration,
                player_factor: 1.0,
                unique: false,
                immunity: Vec::new(),
                removable: false,
                factor: 1.0,
            },
            detail,
        }),
        ..Prefab::default()
    };
    // The icicle's own hit, of type -1, does nothing; it lands as the explosion.
    let mut icicle = flying(ICE_ICICLE, hit(-1, ""), -24.0);
    // Each spawner hands on the caster's stat 1, as the install's do among theirs.
    let spawner = |path| Spawner {
        prefab: prefab_key(path),
        stats: vec![1],
        ..Spawner::default()
    };
    icicle.spawner = Some(spawner(ICE_BLAST));
    let blast = Prefab {
        path: prefab_key(ICE_BLAST),
        components: vec![0x2E, 0xB2],
        explosion: Some(Explosion {
            hit: hit(0, ICE_SNARE),
            shape: Some(MeleeShape::Sphere { radius: 6.0 }),
            offset: [0.0; 3],
            max_targets: 100,
            removes: true,
        }),
        ..Prefab::default()
    };
    let modifier = |stat| Modifier {
        stat,
        op: 1,
        amount: 1.0,
        ..Modifier::read(&Default::default())
    };
    let stats = StatEffect {
        modifiers: [7, 22, 45, 46].map(modifier).into(),
        holder_is_source: false,
    };
    // Every hit it clamps takes nothing.
    let shield = Shield {
        uses: -1,
        threshold: 0.0,
        field_6: String::new(),
        field_7: -1.0,
        consumed: false,
        field_11: false,
        clamp_min: 0.0,
        clamp_max: 0.0,
        min_distance: 0,
        max_distance: 0,
    };
    let ward = EffectDetail::Shield { stats, shield };
    let made_up = [
        flying(ICE_BULLET, hit(0, ICE_SNARE), 0.0),
        icicle,
        blast,
        // A particle effect (0x2C): a bare 0x1D2 with no shape is told to no one.
        Prefab {
            components: vec![0x1D2, 0x2C],
            ..effect(ICE_SNARE, 0x1D2, 3.5, EffectDetail::Bare)
        },
        effect(ICE_SHIELD, 0x106, 6.0, ward),
    ];

    let shot = UseKind::Shooter(Shooter {
        speed: 60.0,
        life: 1.0,
        bullets: vec![prefab_key(ICE_BULLET)],
        ..Shooter::default()
    });
    let crash = UseKind::Summon(Summon {
        count: 1,
        range: 5.0,
        width: 0.0,
        cost: 15.0,
        weapon: false,
        cooldown: 1.0,
        cast_modifiers: Vec::new(),
        release: 1,
        end_state: String::new(),
        height: 4.5,
        aim_marker: String::new(),
        use_target: true,
        scale: true,
        charges: 1,
    });
    let ward = UseKind::SelfCast(SelfCast {
        state: "shield".into(),
        effects: vec![prefab_key(ICE_SHIELD)],
        cooldown: 1.0,
        cooldown_vfx: String::new(),
        cooldown_sound: String::new(),
        cost: 10,
        field_8: true,
        deferred: false,
        field_11: false,
        weapon_check: false,
        field_16: false,
        toggle: false,
        toggle_wait: 0.0,
        field_19: f64::MIN,
        field_20: true,
        charges: 1,
    });
    let uses = [
        (bar[0], vec![SHOOTER_USE], shot, None),
        (bar[1], vec![SUMMON_USE, 0x146], crash, Some(ICE_ICICLE)),
        (bar[2], vec![SELF_CAST_USE], ward, None),
    ]
    .map(|((path, slot), components, kind, spawns)| AbilityUse {
        path: prefab_key(path),
        components,
        slot_type: i64::try_from(slot).ok(),
        kind,
        spawner: spawns.map(spawner),
        ..AbilityUse::default()
    });
    let placeholder = troved::world::tables::placeholder();
    let prefabs = Prefabs::from_prefabs(placeholder.prefabs.iter().cloned().chain(made_up));
    let abilities = AbilityUses::from_uses(uses)
        .with_class("icemage", bar.map(|(path, _)| path))
        .with_readiness(&prefabs);
    assert!(bar.iter().all(|(path, _)| abilities.engine_ready(path)));
    let content = Arc::unwrap_or_clone(placeholder)
        .with_abilities(abilities)
        .with_prefabs(prefabs);
    (Arc::new(entry), Arc::new(content))
}

const ICE_SHOT: &str = "abilities/zqmage/shot";
const ICE_BULLET: &str = "abilities/zqmage/shot_bullet";
const ICE_SNARE: &str = "abilities/zqmage/snare";
const ICE_CRASH: &str = "abilities/zqmage/crash";
const ICE_ICICLE: &str = "abilities/zqmage/icicle";
const ICE_BLAST: &str = "abilities/zqmage/blast";
const ICE_WARD: &str = "abilities/zqmage/ward";
const ICE_SHIELD: &str = "abilities/zqmage/ward_shield";

/// What `read` finds in `message` when it is an update of `entity`.
fn in_update<T>(
    message: &RawMessage,
    entity: u64,
    read: impl FnOnce(&UpdateView<'_>) -> Option<T>,
) -> Option<T> {
    let update = wire::WorldEntityUpdate::from_raw(message).ok()?;
    let view = UpdateView::parse(&update.state).ok()?;
    (update.entity_or_container_id as u64 == entity).then(|| read(&view))?
}

/// The prefabs `messages` add to `holder`'s effect map `map` (0x102 f0, f1).
fn effects_added(messages: &[RawMessage], holder: u64, map: u64) -> Vec<String> {
    let patch = |m| in_update(m, holder, |view| view.component(0x102)?.patch(0, map));
    let entries = messages
        .iter()
        .filter_map(patch)
        .flat_map(|patch| patch.entries);
    let added = entries.filter_map(|(_, change)| match change {
        Change::Replace(Val::Obj(entry)) => match entry.get(0, 0)? {
            Val::Prefab { path, .. } => Some(path.clone()),
            _ => None,
        },
        _ => None,
    });
    added.collect()
}

/// The place among `messages` of the first spawn of a prefab under `path`, and what it shows.
fn spawned(messages: &[RawMessage], path: &str) -> Option<(usize, ShownObject)> {
    messages.iter().enumerate().find_map(|(at, message)| {
        let shown = troved::reading::parse_object_spawn(message)?;
        (shown.asset_path.as_deref()?.starts_with(path)).then_some((at, shown))
    })
}

/// What `found` finds in the world messages troved sent through `tap`, waiting up to [`TIMEOUT`].
async fn sent<T>(tap: &Tap, what: &str, found: impl Fn(&[RawMessage]) -> Option<T>) -> T {
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    loop {
        if let Some(it) = found(&tap.messages(Leg::World, Dir::ToClient)) {
            return it;
        }
        let waited = tokio::time::Instant::now() < deadline;
        assert!(waited, "troved never sent {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// The real `ENGINE_CLASSES` runs a client's ice mage against a mob `mob.spawn` brings beside it
/// (docs/abilities-plan.md step 9), through trove-client's interactions: the shot's bullet the
/// client predicted, its hit and snare; Ice Crash's energy, icicle (its stats told whole),
/// explosion and hit; the ward's own effect and mods; and a begin of a wrong item cancelled.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_ice_mage_snares_a_spawned_mob_drops_an_icicle_on_it_and_wards_itself() {
    use NetParam::Vec3f;
    use troved::trove_world::stats::client_base_stats;
    use troved::world::net_event::{SET_DIRECTION, SET_PROJECTILE_ORIGIN};
    let (entry, world) = ice_mage();
    let harness = Harness::start_with(Options {
        content: Some(entry),
        world_content: Some(world),
        mobs: Some(Arc::new(troved::world::content::MobCatalog::synthetic())),
        ..Options::default()
    })
    .await;
    let glyph = 900_000_000_001_141;
    let account = harness.allow_and_skip(glyph, "Frosty").await;
    let tap = Tap::start(&harness, untouched()).await;
    let mut session = login_with(tap.as_addr(), client_config(glyph)).await;
    let own = session.own_entity_id().unwrap();
    let at = session.own_position().unwrap();
    // Her bar's items by path, from her own entity's 0x194.
    let loaded = wire::WorldLocalPlayerLoaded::TYPE_ID;
    let loaded = tap.first(Leg::World, Dir::ToClient, loaded).unwrap();
    let field = loaded.field(2).unwrap();
    let entity = EntityView::parse_lenient(field.value.as_bytes().unwrap()).unwrap();
    let Some(Val::List(bar)) = entity.component(0x194).unwrap().get(0, 0) else {
        panic!("no bar");
    };
    let item = |path: &'static str| {
        let id = |slot: &Val| match slot {
            Val::Obj(slot) => match slot.get(0, 0)? {
                Val::Prefab { path: held, id, .. } => (held == path).then_some(*id),
                _ => None,
            },
            _ => None,
        };
        (bar.iter().find_map(id).unwrap(), path)
    };
    let spawn = trove_admin::MobSpawnParams {
        account: AccountRef::Id(AccountId(account)),
        mob: trove_admin::MobName::new("fae").unwrap(),
        count: 1,
    };
    let mut admin = harness.admin().await;
    let _: serde_json::Value = admin.call(&Request::MobSpawn(spawn)).await.unwrap();
    let (_, mob) = sent(&tap, "the mob", |messages| spawned(messages, "npc/")).await;
    let [x, y, z] = mob.position.unwrap();
    let event = |message: &RawMessage| {
        (message.type_id == wire::WorldNetEvent::TYPE_ID).then(|| server_event(message))
    };
    let told = |messages: &[RawMessage], what: &RawMessage| {
        let what = server_event(what);
        messages.iter().filter_map(event).any(|told| told == what)
    };
    let hits = |messages: &[RawMessage]| {
        let hit =
            |(actor, name, _): &(u64, String, _)| *actor == mob.entity && name == "DamageReceived";
        messages.iter().filter_map(event).filter(hit).count()
    };

    // The shot from her chest at the mob's middle: the bullet the client predicted, f6 her and f7
    // the first draw of her generator, then the hit and the snare in the mob's f0.
    let from = [at.x, at.y + 1.0, at.z];
    let way = [x - from[0], y + 0.9 - from[1], z - from[2]];
    let length = way.iter().map(|axis| axis * axis).sum::<f32>().sqrt();
    let way = way.map(|axis| axis / length);
    let origin = [Vec3f(from), Vec3f(way), NetParam::Int(0)];
    let (shot, rpc) = (item(ICE_SHOT), (SET_PROJECTILE_ORIGIN, 93, &origin[..]));
    use_item(&mut session, shot, 1, Some(rpc)).await;
    let (bullet_at, _) = sent(&tap, "the bullet", |messages| spawned(messages, ICE_BULLET)).await;
    let messages = tap.messages(Leg::World, Dir::ToClient);
    let bullet = wire::WorldSpawnEntity::from_raw(&messages[bullet_at]);
    let draw = troved::trove_world::abilities::Prediction::new(own).next_u64();
    let predicted = bullet.map(|bullet| (bullet.owner_entity_id, bullet.unknown_7));
    assert_eq!(predicted.ok(), Some((Some(own), Some(draw as i64))));
    sent(&tap, "the shot's hit and snare", |messages| {
        let snared = effects_added(messages, mob.entity, 0) == [ICE_SNARE];
        (hits(messages) == 1 && snared).then_some(())
    })
    .await;

    // Ice Crash aimed at the mob: 15 of her 100 energy, the icicle over it of her scale and mask
    // 1, then where it lands the explosion and its hit.
    let aim = [Vec3f([1.0, 0.0, 0.0]), Vec3f([x, y, z])];
    let (crash, rpc) = (item(ICE_CRASH), (SET_DIRECTION, 183, &aim[..]));
    use_item(&mut session, crash, 2, Some(rpc)).await;
    let (born, icicle) = sent(&tap, "the icicle", |messages| spawned(messages, ICE_ICICLE)).await;
    let [icicle_x, _, icicle_z] = icicle.position.unwrap();
    assert_eq!((icicle_x, icicle_z), (x, z));
    let messages = tap.messages(Leg::World, Dir::ToClient);
    assert!(told(&messages, &protocol::set_combat_energy_local(own, 85)));
    let raised = |view: &UpdateView<'_>| {
        let field = |wire, num| view.component(wire)?.get(0, num);
        Some((field(0x2E, 4)?, field(0xAE, 6)?))
    };
    let raised = messages
        .iter()
        .find_map(|m| in_update(m, icicle.entity, raised));
    assert_eq!(raised, Some((Val::F32(0.5), Val::Int(1))));
    // Its 0x0E f0 told whole: the client's base array but at its spawner's stat 1, hers.
    let Some(Val::List(hers)) = entity.component(0x0E).and_then(|stats| stats.get(0, 0)) else {
        panic!("no stats");
    };
    let mut whole = client_base_stats().map(Val::F32).to_vec();
    whole[1] = hers[1].clone();
    let spawn = wire::WorldSpawnEntity::from_raw(&messages[born]).unwrap();
    let overrides = UpdateView::parse_lenient(&spawn.entity).unwrap();
    let stats = overrides.component(0x0E).and_then(|stats| stats.get(0, 0));
    assert_eq!(stats, Some(Val::List(whole)));
    sent(&tap, "the explosion and its hit", |messages| {
        let (blast, _) = spawned(messages, ICE_BLAST)?;
        (hits(&messages[blast..]) == 1).then_some(())
    })
    .await;

    // The ward: its shield in her own f1, and its four mods in her 0x0E in the effect form, no f5.
    use_item(&mut session, item(ICE_WARD), 3, None).await;
    sent(&tap, "the ward's shield and mods", |messages| {
        let shielded = effects_added(messages, own, 1) == [ICE_SHIELD];
        let mods = |view: &UpdateView<'_>| Some(view.component(0x0E)?.patch(0, 1)?.entries);
        let effect_form = |(_, change): &(_, Change)| {
            matches!(change, Change::Replace(Val::Obj(entry)) if entry.get(0, 5).is_none())
        };
        let mut mods = messages.iter().filter_map(|m| in_update(m, own, mods));
        let modded = mods.any(|mods| mods.len() == 4 && mods.iter().all(effect_form));
        (shielded && modded).then_some(())
    })
    .await;

    // A begin naming an item that is not the shot on her bar is cancelled.
    let wrong = shot.0 + 1_000;
    session.begin_interaction(wrong, 4, ICE_SHOT).await.unwrap();
    let cancel = protocol::cancel_interaction(own, 4);
    sent(&tap, "the cancel", |m| told(m, &cancel).then_some(())).await;
}

/// One use of the bar item `item` (its id and path) on interaction `counter`, as the client sends
/// it: the begin, then the RPC (its name, component index and parameters) when there is one, and
/// the end.
async fn use_item(
    session: &mut trove_client::Session,
    (item, path): (i64, &str),
    counter: i64,
    rpc: Option<(&str, i64, &[NetParam])>,
) {
    session
        .begin_interaction(item, counter, path)
        .await
        .unwrap();
    if let Some((name, index, params)) = rpc {
        let bar = trove_client::choices::ABILITY_BAR_CONTAINER;
        let sending = session.item_rpc(bar, item, name, index, counter, params);
        sending.await.unwrap();
    }
    session.end_interaction(counter, path).await.unwrap();
}
