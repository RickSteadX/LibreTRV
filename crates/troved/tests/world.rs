//! The world role end to end: the AS, world and map-data flow to in game, two players seeing
//! each other, token checks, keepalives and timeouts.

mod support;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use trove_codec::generated::p1_103_453 as wire;
use trove_codec::{Message, RawField, RawMessage};
use troved::{EntryContext, Timeouts, WorldEntryContent, protocol};

use support::*;

const EMAIL_A: &str = "player.a@example.invalid";
const EMAIL_B: &str = "player.b@example.invalid";
const EMAIL_C: &str = "player.c@example.invalid";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_player_walks_from_the_as_into_the_hub() {
    let mut harness = Harness::start().await;
    let glyph = 900_000_000_000_201;
    harness.allow_and_skip(glyph, "Walker").await;
    let mut player = enter(&harness, glyph, EMAIL_A, -5).await;
    assert_eq!(player.assignment.port, harness.hub_port());

    // Alone in the hub: nothing else arrives, and the connections stay up.
    player.world.stays_open(Duration::from_millis(300)).await;
    harness.wait_for_sessions(1).await;
    let mut admin = harness.admin().await;
    let status: trove_admin::results::ServerStatus =
        admin.call_as(&trove_admin::Request::Status).await.unwrap();
    assert_eq!(status.sessions[0].world.as_deref(), Some("hub"));
    assert_eq!(status.sessions[0].account.label.as_deref(), Some("Walker"));
    assert_eq!(status.build_profile.as_deref(), Some("TEST-BUILD"));

    // Leaving: closing every connection ends the session.
    drop(player);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_players_see_each_other_spawn_and_move() {
    let harness = Harness::start().await;
    let (glyph_a, glyph_b) = (900_000_000_000_202, 900_000_000_000_203);
    harness.allow_and_skip(glyph_a, "Alpha").await;
    harness.allow_and_skip(glyph_b, "Bravo").await;

    let mut a = enter(&harness, glyph_a, EMAIL_A, 1).await;
    let mut b = enter(&harness, glyph_b, EMAIL_B, 2).await;
    assert_ne!(a.entity, b.entity);

    // B, entering second, is shown A; A is told about B. Each spawn is followed by the player's
    // class, the default one for a fresh account.
    assert_eq!(expect_spawn(&mut b.world).await, (a.entity, 0));
    assert_eq!(expect_spawn(&mut a.world).await, (b.entity, 0));

    // A moves in trove-client's layout: trove-world keeps the position, and B receives A's own
    // fields, naming A.
    let step = position_tick(a.entity, [3.5, 32.0, -1.25]);
    a.world.send(&step).await;
    let moved = b.world.expect(wire::WorldEntityPosition::TYPE_ID).await;
    assert_eq!(
        protocol::parse_relayed_movement(&moved),
        Some((a.entity, step.fields.clone()))
    );
    let players = harness
        .server()
        .world_ops()
        .players(harness.server().worlds()[0].id)
        .await
        .unwrap();
    let alpha = players
        .iter()
        .find(|player| player.entity.0 == a.entity)
        .unwrap();
    assert_eq!(
        alpha.position,
        troved::trove_world::Position::new(3.5, 32.0, -1.25)
    );

    // Movement in another layout (the real client's, until S7b maps it) is relayed unread to
    // the others, fields intact.
    let position = RawMessage {
        type_id: wire::WorldPositionUpdate::TYPE_ID,
        fields: vec![
            RawField::int(0, -12),
            RawField::int(1, 70),
            RawField::int(2, 33),
        ],
    };
    let rotation = RawMessage {
        type_id: wire::WorldRotationUpdate::TYPE_ID,
        fields: vec![RawField::uint(0, 90)],
    };
    a.world.send(&position).await;
    a.world.send(&rotation).await;
    let moved = b.world.expect(wire::WorldEntityPosition::TYPE_ID).await;
    assert_eq!(
        protocol::parse_relayed_movement(&moved),
        Some((a.entity, position.fields.clone()))
    );
    let turned = b.world.expect(wire::WorldRotationUpdate::TYPE_ID).await;
    assert_eq!(
        protocol::parse_relayed_movement(&turned),
        Some((a.entity, rotation.fields.clone()))
    );

    // B moves; A sees it, and B gets nothing back.
    b.world.send(&position).await;
    let moved = a.world.expect(wire::WorldEntityPosition::TYPE_ID).await;
    assert_eq!(
        protocol::parse_relayed_movement(&moved).unwrap().0,
        b.entity
    );
    b.world.stays_open(Duration::from_millis(200)).await;

    let mut admin = harness.admin().await;
    let worlds: Vec<trove_admin::results::WorldSummary> = admin
        .call_as(&trove_admin::Request::WorldList)
        .await
        .unwrap();
    assert_eq!(worlds[0].players, 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn oversized_movement_is_dropped_not_relayed() {
    let harness = Harness::start().await;
    let (glyph_a, glyph_b) = (900_000_000_000_214, 900_000_000_000_215);
    harness.allow_and_skip(glyph_a, "Heavy").await;
    harness.allow_and_skip(glyph_b, "Watcher").await;
    let mut a = enter(&harness, glyph_a, EMAIL_A, 14).await;
    let mut b = enter(&harness, glyph_b, EMAIL_B, 15).await;
    expect_spawn(&mut a.world).await;
    expect_spawn(&mut b.world).await;

    // Real movement is tens of bytes; anything over the relay limit is dropped and counted.
    for len in [protocol::MAX_RELAYED_MOVEMENT, 4096, 512 * 1024] {
        let big = RawMessage {
            type_id: wire::WorldPositionUpdate::TYPE_ID,
            fields: vec![
                RawField::uint(0, a.entity),
                RawField::bytes(1, vec![0x5a; len]),
            ],
        };
        assert!(protocol::movement_fields_len(&big.fields) > protocol::MAX_RELAYED_MOVEMENT);
        a.world.send(&big).await;
    }
    // One that fits arrives, so the larger ones before it were not just slow.
    let small = RawMessage {
        type_id: wire::WorldRotationUpdate::TYPE_ID,
        fields: vec![RawField::uint(0, a.entity), RawField::bytes(1, vec![1; 40])],
    };
    a.world.send(&small).await;
    let relayed = b.world.expect(wire::WorldRotationUpdate::TYPE_ID).await;
    assert_eq!(
        protocol::parse_relayed_movement(&relayed),
        Some((a.entity, small.fields.clone()))
    );
    b.world.stays_open(Duration::from_millis(200)).await;
    harness.wait_for_players(2).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wrong_and_replayed_tokens_are_refused() {
    let harness = Harness::start().await;
    let glyph = 900_000_000_000_204;
    harness.allow_and_skip(glyph, "Tokens").await;
    let session = as_login(&harness, glyph, EMAIL_A).await.ok().unwrap();
    let addr = SocketAddr::from(([127, 0, 0, 1], session.assignment.port));

    // A wrong AUTH_RESP1 token: refused with status 00 00, then closed.
    let (mut conn, finished) = world_login_flow(addr, glyph, EMAIL_A, session.resp1 ^ 0x5a5a, 7)
        .await
        .err()
        .expect("a wrong token is refused");
    let finished = wire::WorldLoginFinished::from_raw(&finished).unwrap();
    assert_eq!(finished.status.as_deref(), Some(&[0u8, 0][..]));
    assert!(conn.closed().await.is_empty());

    // Another account has no pending login: the handshake (a version check) is accepted, the
    // login is refused with status 00 00, then closed.
    let (mut conn, refusal) = world_login_flow(addr, glyph + 1, EMAIL_A, session.resp1, 7)
        .await
        .err()
        .expect("no session for that account");
    assert_eq!(refusal.type_id, wire::WorldLoginFinished::TYPE_ID);
    let refusal = wire::WorldLoginFinished::from_raw(&refusal).unwrap();
    assert_eq!(refusal.status.as_deref(), Some(&[0u8, 0][..]));
    assert!(conn.closed().await.is_empty());

    // The right token works once.
    let world = world_login_flow(addr, glyph, EMAIL_A, session.resp1, 7)
        .await
        .ok()
        .expect("the right token works");
    let replay = world_login_flow(addr, glyph, EMAIL_A, session.resp1, 7).await;
    let (mut replayed, _) = replay.err().expect("a replayed token is refused");
    assert!(replayed.closed().await.is_empty());

    // Map data: wrong nonce, wrong token, then the right pair once.
    let token = world.login_finished;
    assert!(
        mapdata_flow(addr, glyph, 8, token).await.is_err(),
        "wrong nonce"
    );
    assert!(
        mapdata_flow(addr, glyph, 7, token ^ 1).await.is_err(),
        "wrong token"
    );
    let mapdata = mapdata_flow(addr, glyph, 7, token).await;
    assert!(mapdata.is_ok(), "the right pair works");
    assert!(
        mapdata_flow(addr, glyph, 7, token).await.is_err(),
        "a replayed map-data token is refused"
    );
    drop((session, world, mapdata));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn keepalives_flow_and_silent_clients_are_dropped() {
    let harness = Harness::start_with(Options {
        timeouts: Timeouts {
            keepalive: Duration::from_millis(300),
            idle: Some(Duration::from_millis(1500)),
            ..timeouts()
        },
        ..Options::default()
    })
    .await;
    let (quiet_glyph, chatty_glyph) = (900_000_000_000_205, 900_000_000_000_206);
    harness.allow_and_skip(quiet_glyph, "Quiet").await;
    harness.allow_and_skip(chatty_glyph, "Chatty").await;
    let mut quiet = enter(&harness, quiet_glyph, EMAIL_A, 3).await;
    let mut chatty = enter(&harness, chatty_glyph, EMAIL_B, 4).await;
    expect_spawn(&mut quiet.world).await;
    expect_spawn(&mut chatty.world).await;

    // The chatty client answers keepalives with its own and stays; the quiet one is dropped
    // once it has said nothing for the idle limit, keepalives from the server notwithstanding.
    let keep_talking = tokio::spawn(async move {
        let mut keepalives_seen = 0;
        let deadline = tokio::time::Instant::now() + Duration::from_millis(3000);
        while tokio::time::Instant::now() < deadline {
            match chatty.world.read(Duration::from_millis(400)).await {
                Some(Read::Message(message)) if message.type_id == wire::NetKeepalive::TYPE_ID => {
                    keepalives_seen += 1;
                    chatty
                        .world
                        .send(&wire::NetKeepalive::default().to_raw())
                        .await;
                    chatty
                        .as_conn
                        .send(&wire::NetKeepalive::default().to_raw())
                        .await;
                }
                Some(Read::Message(_)) | None => {}
                Some(Read::Closed) => panic!("the chatty client was dropped"),
            }
        }
        (chatty, keepalives_seen)
    });
    let started = tokio::time::Instant::now();
    assert!(quiet.world.closed().await.is_empty());
    assert!(started.elapsed() >= Duration::from_millis(1000));
    let (_chatty, keepalives_seen) = keep_talking.await.unwrap();
    assert!(keepalives_seen >= 3, "only {keepalives_seen} keepalives");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_world_assignment_expires_without_a_world_login() {
    let harness = Harness::start_with(Options {
        timeouts: Timeouts {
            world_login: Duration::from_millis(400),
            ..timeouts()
        },
        ..Options::default()
    })
    .await;
    let glyph = 900_000_000_000_207;
    harness.allow_and_skip(glyph, "Late").await;
    let mut session = as_login(&harness, glyph, EMAIL_A).await.ok().unwrap();
    assert!(
        session.conn.closed().await.is_empty(),
        "the AS connection is closed"
    );
    let addr = SocketAddr::from(([127, 0, 0, 1], session.assignment.port));
    let late = world_login_flow(addr, glyph, EMAIL_A, session.resp1, 1).await;
    assert!(late.is_err(), "the token died with the session");
    harness.wait_for_sessions(0).await;
    // The account can log in again at once.
    assert!(as_login(&harness, glyph, EMAIL_A).await.is_ok());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_map_data_token_dies_with_its_world_connection() {
    let harness = Harness::start().await;
    let glyph = 900_000_000_000_211;
    harness.allow_and_skip(glyph, "Early").await;
    let session = as_login(&harness, glyph, EMAIL_A).await.ok().unwrap();
    let addr = SocketAddr::from(([127, 0, 0, 1], session.assignment.port));
    let world = world_login_flow(addr, glyph, EMAIL_A, session.resp1, 21)
        .await
        .ok()
        .unwrap();
    let token = world.login_finished;

    // The world connection enters and ends before any map-data connection came.
    let mut conn = world.conn;
    conn.send(&RawMessage::empty(wire::WorldReady::TYPE_ID))
        .await;
    conn.expect(wire::WorldData::TYPE_ID).await;
    conn.expect(wire::WorldLocalPlayerLoaded::TYPE_ID).await;
    harness.wait_for_players(1).await;
    drop(conn);
    harness.wait_for_players(0).await;

    // The session lives on (its AS connection is open), but the token went with the world
    // connection that was issued it: no acknowledgement, no map data.
    harness.wait_for_sessions(1).await;
    assert!(
        mapdata_flow(addr, glyph, 21, token).await.is_err(),
        "a map-data login for a world connection that has ended is refused"
    );
    drop(session);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_client_that_stops_reading_is_dropped_without_stalling_the_others() {
    let harness = Harness::start_with(Options {
        timeouts: Timeouts {
            keepalive: Duration::from_millis(300),
            // Also the send timeout: a client that takes no data for this long is dropped.
            idle: Some(Duration::from_secs(2)),
            ..timeouts()
        },
        ..Options::default()
    })
    .await;
    let (glyph_a, glyph_b, glyph_c) = (
        900_000_000_000_212,
        900_000_000_000_213,
        900_000_000_000_216,
    );
    harness.allow_and_skip(glyph_a, "Mover").await;
    harness.allow_and_skip(glyph_b, "Sleeper").await;
    harness.allow_and_skip(glyph_c, "Watcher").await;
    let mut a = enter(&harness, glyph_a, EMAIL_A, 12).await;
    let mut b = enter(&harness, glyph_b, EMAIL_B, 13).await;
    let mut c = enter(&harness, glyph_c, EMAIL_C, 16).await;
    for _ in 0..2 {
        expect_spawn(&mut a.world).await;
    }
    expect_spawn(&mut b.world).await;
    for _ in 0..2 {
        expect_spawn(&mut c.world).await;
    }
    harness.wait_for_players(3).await;

    // From here on B never reads (a frozen client, a laptop gone to sleep), but it keeps
    // writing keepalives, so the idle limit never applies to it.
    let keepalive = wire::NetKeepalive::default().to_raw();
    let b_writes = {
        let keepalive = keepalive.clone();
        tokio::spawn(async move {
            while b.world.try_send(&keepalive).await.is_ok()
                && b.as_conn.try_send(&keepalive).await.is_ok()
            {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            b
        })
    };
    // C reads everything and answers keepalives; it counts A's movement as it arrives and keeps
    // the longest wait between two relays.
    let relayed = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let stop = tokio_util::sync::CancellationToken::new();
    let c_reads = {
        let (relayed, stop, keepalive) = (Arc::clone(&relayed), stop.clone(), keepalive.clone());
        tokio::spawn(async move {
            let mut answered = tokio::time::Instant::now();
            let mut last_relay: Option<tokio::time::Instant> = None;
            let mut longest_gap = Duration::ZERO;
            while !stop.is_cancelled() {
                match c.world.read(Duration::from_millis(100)).await {
                    Some(Read::Message(message))
                        if message.type_id == wire::WorldEntityPosition::TYPE_ID =>
                    {
                        relayed.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if let Some(last) = last_relay {
                            longest_gap = longest_gap.max(last.elapsed());
                        }
                        last_relay = Some(tokio::time::Instant::now());
                    }
                    Some(Read::Closed) => panic!("the watcher was dropped"),
                    _ => {}
                }
                if answered.elapsed() > Duration::from_millis(300) {
                    c.world.send(&keepalive).await;
                    c.as_conn.send(&keepalive).await;
                    answered = tokio::time::Instant::now();
                }
            }
            (c, longest_gap)
        })
    };
    // A moves without pause: small, valid ticks, far more than the socket buffers between troved
    // and B can hold, while B's outbox drops what does not fit.
    let a_moves = {
        let (stop, keepalive) = (stop.clone(), keepalive.clone());
        let entity = a.entity;
        tokio::spawn(async move {
            let mut step = 0u32;
            let mut answered = tokio::time::Instant::now();
            while !stop.is_cancelled() {
                let x = (step % 64) as f32;
                if a.world
                    .try_send(&position_tick(entity, [x, 32.0, 0.5]))
                    .await
                    .is_err()
                {
                    panic!("the mover was dropped");
                }
                step += 1;
                if answered.elapsed() > Duration::from_millis(300) {
                    a.as_conn.send(&keepalive).await;
                    answered = tokio::time::Instant::now();
                }
                if step.is_multiple_of(256) {
                    tokio::task::yield_now().await;
                }
            }
            a
        })
    };

    // B's world connection cannot take more data. troved gives up on it within the send
    // timeout instead of waiting in the send forever (deaf to session ends, idle checks and
    // shutdown), and B leaves the world; B's writes start failing once troved closed its side.
    harness.wait_for_players(2).await;
    let b = tokio::time::timeout(TIMEOUT, b_writes)
        .await
        .expect("troved closed B's world connection")
        .unwrap();
    // Meanwhile, and after, C kept receiving A's movement: one stuck client stalled no one.
    let before = relayed.load(std::sync::atomic::Ordering::Relaxed);
    assert!(before > 0, "C received nothing while B was stuck");
    tokio::time::sleep(Duration::from_millis(500)).await;
    let after = relayed.load(std::sync::atomic::Ordering::Relaxed);
    assert!(after > before, "C stopped receiving: {before} then {after}");
    stop.cancel();
    let (_a, (_c, longest_gap)) = (a_moves.await.unwrap(), c_reads.await.unwrap());
    // Had B's full outbox held up the store thread, C would have waited for B's send timeout
    // (2 s) at least once.
    assert!(
        longest_gap < Duration::from_secs(1),
        "C waited {longest_gap:?} for A's movement while B was stuck"
    );
    harness.wait_for_players(2).await;
    drop(b);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hostile_net_events_are_ignored_and_a_valid_switch_still_works() {
    let harness = Harness::start().await;
    let (glyph_a, glyph_b) = (900_000_000_000_217, 900_000_000_000_218);
    let account_a = harness.allow_and_skip(glyph_a, "Prankster").await;
    harness.allow_and_skip(glyph_b, "Witness").await;
    let mut a = enter(&harness, glyph_a, EMAIL_A, 17).await;
    let mut b = enter(&harness, glyph_b, EMAIL_B, 18).await;
    expect_spawn(&mut a.world).await;
    expect_spawn(&mut b.world).await;

    let event = |name: &str, params: Vec<u8>| {
        wire::WorldNetEvent {
            entity_id: a.entity,
            params: trove_codec::Blob::new("NetEventParams", params),
            event_name: name.to_owned(),
            event_constant: Some(10),
            unknown_fields: Vec::new(),
        }
        .to_raw()
    };
    let hostile = [
        // SetClass with parameters that do not read: an unknown kind, a cut-short varint, a
        // vector array claiming four billion entries, a text first parameter.
        event("SetClass", vec![0x04, 0xff]),
        event("SetClass", vec![0x00, 0xff, 0xff]),
        event("SetClass", vec![0x16, 0xff, 0xff, 0xff, 0xff, 0x0f]),
        event("SetClass", vec![0x08, 0x02, b'h', b'i']),
        // Numbers outside the class table.
        set_class(a.entity, 20),
        set_class(a.entity, -7),
        // Not in P1's form at all: no params field, no name, a very long name.
        RawMessage {
            type_id: wire::WorldNetEvent::TYPE_ID,
            fields: vec![RawField::uint(0, a.entity), RawField::text(2, "SetClass")],
        },
        RawMessage {
            type_id: wire::WorldNetEvent::TYPE_ID,
            fields: vec![RawField::bytes(1, vec![0, 2])],
        },
        event(&"X".repeat(5000), vec![0x00, 0x02]),
    ];
    for message in &hostile {
        a.world.send(message).await;
    }
    // None of them changed anything or told anyone: the next class B hears of is the valid one.
    a.world.send(&set_class(a.entity, 3)).await;
    assert_eq!(expect_class(&mut b.world).await, (a.entity, 3));
    let class = harness
        .server()
        .world_ops()
        .class_of(i64::try_from(account_a).unwrap())
        .await
        .unwrap();
    assert_eq!((class.key.as_str(), class.wire), ("chloromancer", Some(3)));
    // And A is still connected and in its world.
    a.world.stays_open(Duration::from_millis(200)).await;
    harness.wait_for_players(2).await;
}

/// Entry content that marks every message, to show a capture-based implementation plugs in.
struct MarkedContent;

impl WorldEntryContent for MarkedContent {
    fn map_data(&self, _entry: &EntryContext) -> Vec<RawMessage> {
        vec![RawMessage {
            type_id: wire::WorldMapData::TYPE_ID,
            fields: vec![RawField::text(0, "map")],
        }]
    }

    fn world_data(&self, entry: &EntryContext) -> Vec<RawMessage> {
        vec![RawMessage {
            type_id: wire::WorldData::TYPE_ID,
            fields: vec![RawField::text(0, &entry.world_name)],
        }]
    }

    fn player_loaded(&self, entry: &EntryContext) -> Vec<RawMessage> {
        vec![
            protocol::local_player_loaded(entry.entity_id),
            RawMessage {
                type_id: wire::WorldPlayerFullData::TYPE_ID,
                fields: vec![RawField::bytes(1, vec![0x78, 0x01])],
            },
        ]
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn entry_content_is_pluggable() {
    let harness = Harness::start_with(Options {
        content: Some(Arc::new(MarkedContent)),
        ..Options::default()
    })
    .await;
    let glyph = 900_000_000_000_208;
    harness.allow_and_skip(glyph, "Content").await;
    let session = as_login(&harness, glyph, EMAIL_A).await.ok().unwrap();
    let addr = SocketAddr::from(([127, 0, 0, 1], session.assignment.port));
    let world = world_login_flow(addr, glyph, EMAIL_A, session.resp1, 9)
        .await
        .ok()
        .unwrap();
    let mut mapdata = Client::connect(addr).await;
    mapdata
        .send(&post_login_ack(glyph, 9, world.login_finished))
        .await;
    mapdata.expect(wire::WorldPostLoginAckAck::TYPE_ID).await;
    let map = mapdata.expect(wire::WorldMapData::TYPE_ID).await;
    assert_eq!(
        map.field(0).unwrap().value.as_bytes().unwrap().as_ref(),
        b"map"
    );

    let mut conn = world.conn;
    // WORLD_READY without a channel join: WORLD_DATA still comes first.
    conn.send(&RawMessage::empty(wire::WorldReady::TYPE_ID))
        .await;
    let data = conn.expect(wire::WorldData::TYPE_ID).await;
    assert_eq!(
        data.field(0).unwrap().value.as_bytes().unwrap().as_ref(),
        b"hub"
    );
    conn.expect(wire::WorldLocalPlayerLoaded::TYPE_ID).await;
    conn.expect(wire::WorldPlayerFullData::TYPE_ID).await;
    drop(session);
}
