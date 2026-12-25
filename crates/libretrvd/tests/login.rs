//! The AS role end to end: access control, version check, the allow-list and import states,
//! one session per account, and connection safety.

mod support;

use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

use libretrv_admin::results::{AccountSummary, ImportStatus, PendingLogin};
use libretrv_admin::{
    AccountParams, AccountRef, AdminError, AllowPendingParams, DisplayName, ImportSkipParams,
    ImportState, PendingToken, Request,
};
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message, RawMessage};

use libretrvd::{Limits, Timeouts};
use support::*;

const EMAIL: &str = "tester@example.invalid";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closes_disallowed_cidrs_unread() {
    let harness = Harness::start_with(Options {
        allowed_cidrs: Some(vec!["10.0.0.0/8".parse().unwrap()]),
        ..Options::default()
    })
    .await;
    for addr in [harness.as_addr(), harness.hub_addr()] {
        let mut conn = Client::connect(addr).await;
        // The server may close before or after these bytes arrive; either way nothing answers.
        let _ = conn.try_send(&auth_handshake(VERSION)).await;
        assert!(conn.closed().await.is_empty());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wrong_version_is_refused() {
    let harness = Harness::start().await;
    let mut conn = Client::connect(harness.as_addr()).await;
    assert!(!as_handshake(&mut conn, "STABLE-103-453").await);
    assert!(conn.closed().await.is_empty());

    // Case and surrounding whitespace do not matter (S1 shows the exact upper-case string; folding
    // it costs the real client nothing).
    let mut conn = Client::connect(harness.as_addr()).await;
    assert!(as_handshake(&mut conn, " stable-103-455 ").await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn login_states_in_order() {
    let mut harness = Harness::start().await;
    let glyph = 900_000_000_000_101;
    let mut admin = harness.admin().await;

    // Unknown: refused and remembered.
    as_login(&harness, glyph, EMAIL)
        .await
        .err()
        .expect("unknown accounts are refused");
    as_login(&harness, glyph, EMAIL)
        .await
        .err()
        .expect("still refused");
    let pending: Vec<PendingLogin> = admin.call_as(&Request::AccountPending).await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].attempts, 2);
    assert_eq!(pending[0].masked_glyph_id, "***101");
    assert_eq!(pending[0].display_name, None);

    // Allowed from the pending list: state never, so the login needs the (missing) relay.
    let allowed: AccountSummary = admin
        .call_as(&Request::AccountAllowPending(AllowPendingParams {
            token: PendingToken::new(pending[0].token.clone()).unwrap(),
            display_name: Some(DisplayName::new("Tester").unwrap()),
        }))
        .await
        .unwrap();
    assert!(allowed.allowed);
    assert_eq!(allowed.import_state, ImportState::Never);
    let pending: Vec<PendingLogin> = admin.call_as(&Request::AccountPending).await.unwrap();
    assert!(pending.is_empty(), "allowing clears the entry");
    as_login(&harness, glyph, EMAIL)
        .await
        .err()
        .expect("a never-imported account needs the relay");

    // import.skip: imported with an empty profile, so the login is local.
    let status: ImportStatus = admin
        .call_as(&Request::ImportSkip(ImportSkipParams {
            account: AccountRef::Id(allowed.id),
            confirm: true,
        }))
        .await
        .unwrap();
    assert_eq!(status.state, ImportState::Imported);
    assert_eq!(status.imported_from_build, None);
    let session = as_login(&harness, glyph, EMAIL)
        .await
        .unwrap_or_else(|_| panic!("the skipped account logs in"));
    assert!(session.resp1 > 0);
    assert!(session.followup >= libretrvd::protocol::RESP2_TOKEN_MIN);
    assert_eq!(session.assignment.address, "127.0.0.1");
    assert_eq!(session.assignment.port, harness.hub_port());
    let hub = &harness.server().worlds()[0];
    assert_eq!(
        session.assignment.world_id,
        libretrvd::protocol::wire_world_id(hub.id)
    );

    // A second skip is refused by the state machine.
    let error = admin
        .call(&Request::ImportSkip(ImportSkipParams {
            account: AccountRef::Id(allowed.id),
            confirm: true,
        }))
        .await
        .unwrap_err();
    assert_eq!(error.rpc().unwrap().code, AdminError::INVALID_STATE);
    drop(session);
    harness.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn armed_reimport_needs_relay() {
    let glyph = 900_000_000_000_102;
    let prepare = move |store: &mut libretrv_store::Store| {
        let admin = libretrv_store::Actor::Admin { uid: 0, pid: 1 };
        let account = (store
            .accounts()
            .allow(admin, &glyph.to_string(), Some("Armed")))
        .unwrap();
        store.import().skip(admin, account.id).unwrap();
        store.import().arm(admin, account.id).unwrap();
    };
    let harness = Harness::start_with(Options {
        prepare: Some(Box::new(prepare)),
        ..Options::default()
    })
    .await;
    let mut admin = harness.admin().await;
    let account = AccountRef::Name(DisplayName::new("Armed").unwrap());
    let status: ImportStatus = admin
        .call_as(&Request::ImportStatus(AccountParams {
            account: account.clone(),
        }))
        .await
        .unwrap();
    assert_eq!(status.state, ImportState::Armed);
    as_login(&harness, glyph, EMAIL)
        .await
        .err()
        .expect("an armed account is refused");
    let _: ImportStatus = admin
        .call_as(&Request::ImportCancel(AccountParams { account }))
        .await
        .unwrap();
    assert!(as_login(&harness, glyph, EMAIL).await.is_ok());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn denied_accounts_are_refused() {
    let harness = Harness::start().await;
    let glyph = 900_000_000_000_103;
    let account = harness.allow_and_skip(glyph, "Denied").await;
    let mut admin = harness.admin().await;
    let denied: AccountSummary = admin
        .call_as(&Request::AccountDeny(AccountParams {
            account: AccountRef::Id(libretrv_admin::AccountId(account)),
        }))
        .await
        .unwrap();
    assert!(!denied.allowed);
    as_login(&harness, glyph, EMAIL)
        .await
        .err()
        .expect("denied accounts are refused");
    let pending: Vec<PendingLogin> = admin.call_as(&Request::AccountPending).await.unwrap();
    assert!(pending.is_empty(), "a denied account is known, not pending");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ticket_account_must_match() {
    let harness = Harness::start().await;
    let glyph = 900_000_000_000_104;
    harness.allow_and_skip(glyph, "Mismatch").await;
    let other_ticket = ticket(glyph + 1, EMAIL);
    let mut conn = Client::connect(harness.as_addr()).await;
    assert!(as_handshake(&mut conn, VERSION).await);
    conn.send_login(&auth_login(glyph, &other_ticket)).await;
    assert!(conn.closed().await.is_empty());

    // A ticket that is not XML at all.
    let mut conn = Client::connect(harness.as_addr()).await;
    assert!(as_handshake(&mut conn, VERSION).await);
    conn.send_login(&auth_login_with(glyph, "not a ticket", "sig"))
        .await;
    assert!(conn.closed().await.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_session_per_account() {
    let harness = Harness::start().await;
    let glyph = 900_000_000_000_105;
    harness.allow_and_skip(glyph, "Single").await;

    // A second login while the first one waits for its world login is closed.
    let first = as_login(&harness, glyph, EMAIL).await.ok().unwrap();
    as_login(&harness, glyph, EMAIL)
        .await
        .err()
        .expect("a login in progress blocks a second one");

    // Once the first is in a world, a new login completes and replaces it.
    drop(first);
    harness.wait_for_sessions(0).await;
    let mut player = enter(&harness, glyph, EMAIL, 41).await;
    let replacement = as_login(&harness, glyph, EMAIL)
        .await
        .unwrap_or_else(|_| panic!("a completed session can be replaced"));
    assert!(player.world.closed().await.is_empty());
    assert!(player.as_conn.closed().await.is_empty());
    assert!(player.mapdata.closed().await.is_empty());

    // The replacement is the live session: its world login works.
    let addr = harness.hub_addr();
    let world = world_login_flow(addr, glyph, EMAIL, replacement.resp1, 42).await;
    assert!(world.is_ok());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn connection_cap_per_address() {
    let harness = Harness::start_with(Options {
        limits: Limits {
            connections_per_ip: 2,
            ..Limits::default()
        },
        ..Options::default()
    })
    .await;
    let mut first = Client::connect(harness.as_addr()).await;
    let mut second = Client::connect(harness.as_addr()).await;
    assert!(as_handshake(&mut first, VERSION).await);
    assert!(as_handshake(&mut second, VERSION).await);
    let mut third = Client::connect(harness.as_addr()).await;
    let _ = third.try_send(&auth_handshake(VERSION)).await;
    assert!(
        third.closed().await.is_empty(),
        "over the cap: closed unread"
    );
    drop(first);
    // The server notices the close asynchronously; retry until the slot is free.
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    loop {
        let mut fourth = Client::connect(harness.as_addr()).await;
        if fourth.try_send(&auth_handshake(VERSION)).await.is_ok()
            && let Some(Read::Message(ack)) = fourth.read(Duration::from_secs(1)).await
        {
            assert_eq!(ack.type_id, wire::AuthHandshakeAck::TYPE_ID);
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the slot was never freed"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_login_phase_has_a_deadline() {
    let harness = Harness::start_with(Options {
        timeouts: Timeouts {
            login: Duration::from_millis(500),
            ..timeouts()
        },
        ..Options::default()
    })
    .await;
    let mut silent = Client::connect(harness.as_addr()).await;
    let started = tokio::time::Instant::now();
    assert!(silent.closed().await.is_empty());
    assert!(started.elapsed() < Duration::from_secs(5));

    // Handshaking without logging in runs into the same deadline.
    let mut halfway = Client::connect(harness.as_addr()).await;
    assert!(as_handshake(&mut halfway, VERSION).await);
    assert!(halfway.closed().await.is_empty());

    // So does a login whose follow-up never comes: the AS answers with AUTH_RESP1 and
    // AUTH_RESP2, then waits for it, as the official AS does, and assigns no world.
    let glyph = 900_000_000_000_107;
    harness.allow_and_skip(glyph, "Mute").await;
    let mut mute = Client::connect(harness.as_addr()).await;
    assert!(as_handshake(&mut mute, VERSION).await);
    mute.send_login(&auth_login(glyph, &ticket(glyph, EMAIL)))
        .await;
    let answered: Vec<u32> = mute
        .closed()
        .await
        .iter()
        .map(|message| message.type_id)
        .collect();
    assert_eq!(
        answered,
        [wire::AuthResp1::TYPE_ID, wire::AuthResp2::TYPE_ID]
    );
    harness.wait_for_sessions(0).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn oversized_client_frames_close_the_connection() {
    let harness = Harness::start_with(Options {
        limits: Limits {
            max_client_frame: 4096,
            ..Limits::default()
        },
        ..Options::default()
    })
    .await;
    let mut conn = Client::connect(harness.as_addr()).await;
    // A header announcing 8 KiB, more than the 4 KiB limit; the body never needs to follow.
    let mut header = 8192u32.to_le_bytes().to_vec();
    header.push(0);
    conn.send_raw(&header).await.unwrap();
    assert!(conn.closed().await.is_empty());

    // A frame within the limit is fine.
    let mut conn = Client::connect(harness.as_addr()).await;
    assert!(as_handshake(&mut conn, VERSION).await);
}

/// `count` bytes of well-formed `NET_KEEPALIVE` messages after `first`: cheap to send, and
/// (like any message) costly to parse in bulk.
fn padded_with_keepalives(first: &RawMessage, count: usize) -> Vec<u8> {
    let mut payload = first.encode().unwrap();
    let keepalive = wire::NetKeepalive::default().to_raw().encode().unwrap();
    while payload.len() < count {
        payload.extend_from_slice(&keepalive);
    }
    payload
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pre_login_reads_small_payloads() {
    let harness = Harness::start().await;
    let limit = usize::try_from(Limits::default().max_login_frame).unwrap();
    assert!(limit < usize::try_from(Limits::default().max_client_frame).unwrap());
    let oversized = limit + 1024;

    // A valid handshake followed, in the same frame, by more than a login ever needs: closed
    // before anything is parsed, so not even the handshake is answered.
    let mut conn = Client::connect(harness.as_addr()).await;
    let _ = conn
        .send_payload(&padded_with_keepalives(&auth_handshake(VERSION), oversized))
        .await;
    assert!(conn.closed().await.is_empty(), "plain frame");

    // The same in a deflated frame of a few KiB that inflates past the limit.
    let mut conn = Client::connect(harness.as_addr()).await;
    let _ = conn
        .send_deflated_payload(&padded_with_keepalives(&auth_handshake(VERSION), oversized))
        .await;
    assert!(conn.closed().await.is_empty(), "deflated frame");

    // The login message itself, after an accepted handshake.
    let glyph = 900_000_000_000_106;
    harness.allow_and_skip(glyph, "Bulky").await;
    let mut conn = Client::connect(harness.as_addr()).await;
    assert!(as_handshake(&mut conn, VERSION).await);
    let _ = conn
        .send_deflated_payload(&padded_with_keepalives(
            &auth_login(glyph, &ticket(glyph, EMAIL)),
            oversized,
        ))
        .await;
    assert!(conn.closed().await.is_empty(), "login frame");

    // The first message on a world port.
    let mut conn = Client::connect(harness.hub_addr()).await;
    let _ = conn
        .send_payload(&padded_with_keepalives(
            &wire::WorldPostLoginAck::default().to_raw(),
            oversized,
        ))
        .await;
    assert!(conn.closed().await.is_empty(), "world port");

    // A frame of exactly the limit is still read, and once logged in the full client frame
    // limit applies again: the same payload in game is fine.
    let mut conn = Client::connect(harness.as_addr()).await;
    conn.send_payload(&padded_with_keepalives(
        &auth_handshake(VERSION),
        limit - 9 * 2,
    ))
    .await
    .unwrap();
    assert_eq!(
        conn.next().await.type_id,
        wire::AuthHandshakeAck::TYPE_ID,
        "at the limit"
    );
    let mut player = enter(&harness, glyph, EMAIL, 31).await;
    let keepalive = wire::NetKeepalive::default().to_raw();
    for conn in [&mut player.world, &mut player.as_conn] {
        conn.send_payload(&padded_with_keepalives(&keepalive, oversized))
            .await
            .unwrap();
    }
    player.world.stays_open(Duration::from_millis(300)).await;
    player.as_conn.stays_open(Duration::from_millis(10)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn malformed_messages_close_connection() {
    let harness = Harness::start_with(Options {
        limits: Limits {
            max_anomalies: 2,
            ..Limits::default()
        },
        ..Options::default()
    })
    .await;
    let mut conn = Client::connect(harness.as_addr()).await;
    // Frames that decrypt fine but hold no well-formed message.
    for _ in 0..2 {
        conn.send_payload(&[0x05, 0, 0, 0, 0xaa, 0xbb, 0xcc, 0xdd, 0x00])
            .await
            .unwrap();
    }
    // Two anomalies are tolerated: the handshake still works.
    assert!(as_handshake(&mut conn, VERSION).await);
    let _ = conn.send_payload(&[1, 2, 3]).await;
    assert!(conn.closed().await.is_empty(), "the third anomaly closes");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pre_login_uses_strict_limits() {
    let harness = Harness::start_with(Options {
        limits: Limits {
            max_anomalies: 3,
            ..Limits::default()
        },
        ..Options::default()
    })
    .await;
    // A handshake carrying 100 fields: within the frame limits, but over the 64 fields the
    // pre-authentication parse limits allow, so it is an anomaly and never answered.
    let mut bloated = auth_handshake(VERSION);
    bloated
        .fields
        .extend((0..97u32).map(|n| libretrv_codec::RawField::uint(10 + n, 1)));
    assert_eq!(bloated.fields.len(), 100);
    let mut conn = Client::connect(harness.as_addr()).await;
    conn.send(&bloated).await;
    conn.stays_open(Duration::from_millis(300)).await;
    // The connection still works for a handshake within the limits.
    assert!(as_handshake(&mut conn, VERSION).await);
    // Three more anomalies make four, one over the limit of three: closed.
    for _ in 0..3 {
        let _ = conn.try_send(&bloated).await;
    }
    assert!(conn.closed().await.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn first_message_is_handshake() {
    let harness = Harness::start().await;
    let mut conn = Client::connect(harness.as_addr()).await;
    conn.send(&auth_login(1, &ticket(1, EMAIL))).await;
    assert!(conn.closed().await.is_empty());

    // On a world port, anything but the handshake or the post-login ack is closed.
    let mut conn = Client::connect(harness.hub_addr()).await;
    conn.send(&wire::WorldReady::default().to_raw()).await;
    assert!(conn.closed().await.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ipv6_loopback_checks_ipv6_nets() {
    if std::net::TcpListener::bind("[::1]:0").is_err() {
        eprintln!("skipped: no IPv6 loopback on this host");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let start = |db: &str, cidrs: Vec<ipnet::IpNet>| {
        libretrvd::ServerBuilder::new(keys(), VERSION)
            .store_path(dir.path().join(db))
            .hub_entry(synthetic_entry())
            .as_listen(vec!["[::1]:0".parse().unwrap()])
            .world_listen(vec!["::1".parse().unwrap()])
            .public_world_address("::1")
            .allowed_cidrs(cidrs)
            .start()
    };
    let v4_only = start("a.db", vec!["127.0.0.0/8".parse().unwrap()])
        .await
        .unwrap();
    let mut refused = Client::connect(v4_only.as_addrs()[0]).await;
    let _ = refused.try_send(&auth_handshake(VERSION)).await;
    assert!(
        refused.closed().await.is_empty(),
        "::1 is not in 127.0.0.0/8"
    );
    v4_only.shutdown().await;

    let v6 = start("b.db", vec!["::1/128".parse().unwrap()])
        .await
        .unwrap();
    let mut accepted = Client::connect(v6.as_addrs()[0]).await;
    assert!(as_handshake(&mut accepted, VERSION).await);
    v6.shutdown().await;
}

/// trvd's end of a loopback IPv4 connection as `/proc/net/tcp` lists it: the kind of timer
/// pending on it (2 is the keepalive timer, 0 none) and the time left on that timer in clock
/// ticks (1/100 s). `None` when the connection is not listed.
fn server_side_timer(server: SocketAddr, client: SocketAddr) -> Option<(u8, u64)> {
    let table = std::fs::read_to_string("/proc/net/tcp").ok()?;
    let (local, remote) = (
        format!(":{:04X}", server.port()),
        format!(":{:04X}", client.port()),
    );
    table.lines().skip(1).find_map(|line| {
        let columns: Vec<&str> = line.split_whitespace().collect();
        let ours =
            columns.len() > 5 && columns[1].ends_with(&local) && columns[2].ends_with(&remote);
        let (timer, when) = columns.get(5).filter(|_| ours)?.split_once(':')?;
        Some((timer.parse().ok()?, u64::from_str_radix(when, 16).ok()?))
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn accepted_get_dead_peer_settings() {
    if !Path::new("/proc/net/tcp").exists() {
        eprintln!("skipped: no /proc/net/tcp to read trvd's socket timers from");
        return;
    }
    // Far from the kernel's default keepalive idle time of two hours: trvd's probes start after
    // half of it, 4 s.
    let dead_peer = Duration::from_secs(8);
    let harness = Harness::start_with(Options {
        timeouts: Timeouts {
            dead_peer,
            ..timeouts()
        },
        ..Options::default()
    })
    .await;
    // The AS port and a world port (game and map-data connections arrive there): trvd sets the
    // options as it accepts, before it reads a byte, so a silent connection has them too.
    for addr in [harness.as_addr(), harness.hub_addr()] {
        let conn = Client::connect(addr).await;
        let client = conn.local_addr();
        let deadline = tokio::time::Instant::now() + TIMEOUT;
        let when = loop {
            match server_side_timer(addr, client) {
                Some((2, when)) => break when,
                seen => assert!(
                    tokio::time::Instant::now() < deadline,
                    "trvd's end of the connection to {addr} has no keepalive timer: {seen:?}"
                ),
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        assert!(
            when <= 400,
            "the keepalive timer fires in {when} ticks, not within half of dead_peer ({dead_peer:?})"
        );
        drop(conn);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn post_login_uses_game_limits() {
    let harness = Harness::start_with(Options {
        limits: Limits {
            max_anomalies: 2,
            ..Limits::default()
        },
        ..Options::default()
    })
    .await;
    let glyph = 900_000_000_000_131;
    harness.allow_and_skip(glyph, "Roomy").await;
    let mut player = enter(&harness, glyph, EMAIL, 41).await;
    // Over the strict pre-authentication limits, well within the in-game ones: a message of 101
    // fields (64 before login, 1024 after) and a frame of 40 messages (16 before login, 64 after).
    let mut wide = wire::NetKeepalive::default().to_raw();
    wide.fields
        .extend((0..100u32).map(|n| libretrv_codec::RawField::uint(10 + n, 1)));
    let forty = wire::NetKeepalive::default()
        .to_raw()
        .encode()
        .unwrap()
        .repeat(40);
    // Each would be an anomaly before login: five on each connection, past the limit of two. A
    // send that fails is left to `stays_open` below, which names the closed connection.
    for conn in [&mut player.as_conn, &mut player.world, &mut player.mapdata] {
        for _ in 0..3 {
            let _ = conn.try_send(&wide).await;
        }
        for _ in 0..2 {
            let _ = conn.send_payload(&forty).await;
        }
    }
    player.as_conn.stays_open(Duration::from_millis(300)).await;
    player.world.stays_open(Duration::from_millis(10)).await;
    player.mapdata.stays_open(Duration::from_millis(10)).await;
    harness.wait_for_players(1).await;
}

/// The key the libre tests sign tickets with.
const TICKET_KEY: [u8; libretrv_codec::SIGNING_KEY_LEN] = [7; libretrv_codec::SIGNING_KEY_LEN];

/// A harness in libre mode whose store holds one signed-up account, #1 "Newbie", named.
async fn libre_harness() -> Harness {
    use libretrv_store::auth::{Admission, SignUp};
    let prepare: Prepare = Box::new(|store| {
        let hash = "$argon2id$v=19$m=19456,t=2,p=1$c2FsdHNhbHQ$aGFzaGhhc2hoYXNoaGFzaA";
        let sign_up = SignUp {
            login_name: "Newbie",
            password_hash: hash,
            code: None,
            admission: Admission {
                open: true,
                invites: true,
                approval: false,
            },
        };
        let server = libretrv_store::Actor::server();
        let made = store.auth().sign_up(server, &sign_up).unwrap();
        let named = store
            .accounts()
            .choose_name(server, made.account(), "Newbie");
        named.unwrap().unwrap();
    });
    Harness::start_with(Options {
        auth: Some(libretrvd::AuthSettings::libre(&TICKET_KEY)),
        prepare: Some(prepare),
        ..Options::default()
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn forged_ticket_is_refused() {
    use libretrv_admin::results::{IssuedTicket, RevokedTickets};
    use libretrv_client::TestIdentity;
    use support::e2e::{config_for, is_as_refusal, login_error_with, login_with};

    let mut harness = libre_harness().await;
    let newbie = AccountRef::Id(libretrv_admin::AccountId(1));
    let wire_id = libretrv_store::LIBRE_ID_BASE + 1;

    // A ticket minted for the account, as a Glyph-style client sends one, is told it is refused.
    let forged = config_for(TestIdentity::new(wire_id).unwrap());
    let (error, _) = login_error_with(harness.as_addr(), forged).await;
    assert!(is_as_refusal(&error), "{error}");

    // A ticket trvd issued logs in to the world.
    let mut admin = harness.admin().await;
    let issued: IssuedTicket = admin
        .call_as(&Request::AuthTicket(AccountParams {
            account: newbie.clone(),
        }))
        .await
        .unwrap();
    let identity = TestIdentity::issued(&issued.ticket).unwrap();
    assert_eq!(identity.account_id(), wire_id);
    let session = login_with(harness.as_addr(), config_for(identity.clone())).await;

    // Revoked, it ends the session and logs in no more.
    let revoked: RevokedTickets = admin
        .call_as(&Request::AuthRevoke(AccountParams { account: newbie }))
        .await
        .unwrap();
    assert_eq!((revoked.tickets, revoked.sessions), (1, 1));
    drop(session);
    let (error, _) = login_error_with(harness.as_addr(), config_for(identity)).await;
    assert!(is_as_refusal(&error), "{error}");
    harness.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_exchange_rekeys_every_connection() {
    use libretrv_client::KeyExchange;
    use rsa::pkcs8::{EncodePrivateKey, EncodePublicKey, LineEnding};
    use support::e2e::{client_config, login_error_with, login_with};

    let key = rsa::PrivateKey::new(&mut getrandom::SysRng, 2048).unwrap();
    let private = key.to_pkcs8_pem(LineEnding::LF).unwrap();
    let public = key
        .to_public_key()
        .to_public_key_pem(LineEnding::LF)
        .unwrap();
    let auth = libretrvd::AuthSettings::default()
        .with_key_exchange(libretrvd::KeyExchangeMode::Require, &private)
        .unwrap();
    let harness = Harness::start_with(Options {
        auth: Some(auth),
        ..Options::default()
    })
    .await;
    let glyph = 900_000_000_000_401;
    harness.allow_and_skip(glyph, "Sealed").await;

    // With the key every connection runs the exchange; `require` lets none in without it, so
    // reaching the game shows the AS, the world and the map-data connection all re-keyed.
    let mut sealed = client_config(glyph);
    sealed.key_exchange = Some(KeyExchange::from_pem(&public).unwrap());
    let session = login_with(harness.as_addr(), sealed).await;
    drop(session);

    // Without it the AS takes no handshake.
    let (_, stage) = login_error_with(harness.as_addr(), client_config(glyph)).await;
    assert_eq!(stage, libretrv_client::Stage::AsHandshake, "{stage}");
}
