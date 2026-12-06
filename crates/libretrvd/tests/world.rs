//! The world role end to end: the AS, world and map-data flow to in game in the forms S1
//! showed, two players seeing each other arrive, move and leave, class switches, token checks,
//! liveness and timeouts.

mod support;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message, RawField, RawMessage};
use libretrvd::{Timeouts, protocol, reading};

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

    // Alone in the hub: nothing else arrives (no keepalive on the world connection), and the
    // connections stay up.
    player.world.stays_open(Duration::from_millis(300)).await;
    harness.wait_for_sessions(1).await;
    let mut admin = harness.admin().await;
    let status: libretrv_admin::results::ServerStatus = admin
        .call_as(&libretrv_admin::Request::Status)
        .await
        .unwrap();
    assert_eq!(status.sessions[0].world.as_deref(), Some("hub"));
    assert_eq!(status.sessions[0].account.label.as_deref(), Some("Walker"));
    assert_eq!(status.build_profile.as_deref(), Some("TEST-BUILD"));

    // Leaving: closing every connection ends the session.
    drop(player);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_as_login_follows_the_official_sequence() {
    let harness = Harness::start().await;
    let glyph = 900_000_000_000_220;
    harness.allow_and_skip(glyph, "Sequence").await;
    let session = as_login(&harness, glyph, EMAIL_A).await.ok().unwrap();
    assert!(session.resp1 > 0);
    assert!(session.followup >= protocol::RESP2_TOKEN_MIN);
    // AUTH_RESP2 field 2 is one value per server, field 1 one per login.
    let other = 900_000_000_000_221;
    harness.allow_and_skip(other, "Other").await;
    let second = as_login(&harness, other, EMAIL_B).await.ok().unwrap();
    assert_eq!(second.resp2_constant, session.resp2_constant);
    assert_ne!(second.followup, session.followup);

    // The NET_NM groups in the official order, one frame each, all carrying field 0.
    let inner: Vec<Vec<u32>> = session
        .notices
        .iter()
        .map(|frame| {
            frame
                .iter()
                .map(|message| wire::NetNm::from_raw(message).unwrap().inner_type)
                .collect()
        })
        .collect();
    assert_eq!(
        inner,
        [
            vec![
                wire::NmRequestName::TYPE_ID,
                wire::NmLoginQueue::TYPE_ID,
                wire::NmRecvLogin::TYPE_ID
            ],
            vec![wire::NmUsername::TYPE_ID, wire::NmAck::TYPE_ID],
            vec![wire::NmAccountId::TYPE_ID],
            vec![
                wire::ChannelJoin::TYPE_ID,
                wire::ChannelJoin::TYPE_ID,
                wire::NmWorldInfo::TYPE_ID
            ],
        ]
    );
    let nms: Vec<wire::NetNm> = session
        .notices
        .iter()
        .flatten()
        .map(|message| wire::NetNm::from_raw(message).unwrap())
        .collect();
    assert!(nms.iter().all(|nm| nm.unknown_0.is_some()));
    assert!(nms.iter().all(|nm| nm.unknown_0 == nms[0].unknown_0));
    let inners: Vec<wire::NetNmInner> = nms.iter().map(|nm| nm.inner().unwrap()).collect();
    match &inners[3] {
        wire::NetNmInner::NmUsername(name) => assert_eq!(name.name.expose(), "Sequence"),
        other => panic!("{other:?}"),
    }
    match &inners[5] {
        wire::NetNmInner::NmAccountId(id) => assert_eq!(id.account_id, Some(glyph)),
        other => panic!("{other:?}"),
    }
    let world_id = session.assignment.world_id;
    assert!(world_id < 0, "negative, as the official world ids");
    for (index, class) in [(6, "$Channel_World"), (7, "$Channel_Say")] {
        match &inners[index] {
            wire::NetNmInner::ChannelJoin(join) => {
                assert_eq!(join.channel_name, format!("{class}#{world_id}"));
                assert_eq!(join.channel_class.as_deref(), Some(class));
            }
            other => panic!("{other:?}"),
        }
    }
    match &inners[8] {
        wire::NetNmInner::NmWorldInfo(info) => {
            assert_eq!(
                info.address,
                format!("127.0.0.1:{}", harness.hub_port()),
                "the configured IP literal"
            );
            assert_eq!(
                (
                    info.world_id,
                    info.unknown_3.as_str(),
                    info.world_kind,
                    info.unknown_6,
                    info.unknown_7
                ),
                (Some(world_id), "*", Some(10), Some(-1), Some(32))
            );
        }
        other => panic!("{other:?}"),
    }
    let hub = &harness.server().worlds()[0];
    assert_eq!(world_id, protocol::wire_world_id(hub.id));

    // The client marks itself online, which the AS answers with the official line, and asks to
    // join a global chat channel, which the AS confirms with its class key.
    let mut conn = session.conn;
    conn.send(&session_data(wire::SdSetPresence {
        unknown_0: Some(true),
        unknown_fields: Vec::new(),
    }))
    .await;
    assert_eq!(expect_system_line(&mut conn).await, "$LS_MarkedOnline");
    conn.send(&session_data(wire::ChannelJoin {
        channel_name: "Global_Example#en".to_owned(),
        channel_class: None,
        ..Default::default()
    }))
    .await;
    let confirmed = conn.expect(wire::NetNm::TYPE_ID).await;
    match wire::NetNm::from_raw(&confirmed).unwrap().inner().unwrap() {
        wire::NetNmInner::ChannelJoin(join) => {
            assert_eq!(join.channel_name, "Global_Example#en");
            assert_eq!(join.channel_class.as_deref(), Some("$Channel_Global"));
        }
        other => panic!("{other:?}"),
    }
    conn.stays_open(Duration::from_millis(200)).await;
    drop(second);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_as_sends_keepalives_and_answers_pings_and_the_world_stays_quiet() {
    let harness = Harness::start_with(Options {
        timeouts: Timeouts {
            keepalive: Duration::from_millis(200),
            ..timeouts()
        },
        ..Options::default()
    })
    .await;
    let glyph = 900_000_000_000_222;
    harness.allow_and_skip(glyph, "Pinger").await;
    let mut player = enter(&harness, glyph, EMAIL_A, 22).await;

    // The AS sends keepalives; the client answers each with its clock, and the AS answers that
    // with the clock plus 0.010 s.
    let mut answers = Vec::new();
    let mut clock = 100_000.0;
    while answers.len() < 3 {
        let message = match player.as_conn.read(TIMEOUT).await {
            Some(Read::Message(message)) => message,
            other => panic!("{other:?}"),
        };
        match message.type_id {
            wire::NetKeepalive::TYPE_ID => {
                clock += 2.0;
                let ping = wire::AuthPing {
                    clock: libretrv_codec::F64Bits::from_f64(clock),
                    unknown_fields: Vec::new(),
                };
                player.as_conn.send(&ping.to_raw()).await;
            }
            wire::AuthPing::TYPE_ID => {
                let answer = wire::AuthPing::from_raw(&message).unwrap().clock.to_f64();
                assert!(
                    (answer - (clock + 0.010)).abs() < 1e-9,
                    "{answer} for {clock}"
                );
                answers.push(answer);
            }
            other => panic!("unexpected 0x{other:08X}"),
        }
    }
    // No keepalive on the world connection, whose client was silent all along.
    player.world.stays_open(Duration::from_millis(500)).await;
    harness.wait_for_players(1).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_map_data_connection_is_pinged_and_the_echo_timed() {
    let harness = Harness::start_with(Options {
        timeouts: Timeouts {
            mapdata_first_ping: Duration::from_millis(300),
            mapdata_ping: Duration::from_millis(100),
            ..timeouts()
        },
        ..Options::default()
    })
    .await;
    let glyph = 900_000_000_000_223;
    harness.allow_and_skip(glyph, "Mapper").await;
    let mut player = enter(&harness, glyph, EMAIL_A, 23).await;
    // The first ping is empty; the client echoes each ping byte for byte.
    let first = player.mapdata.expect(wire::MapdataPing::TYPE_ID).await;
    assert_eq!(wire::MapdataPing::from_raw(&first).unwrap().seconds, None);
    player.mapdata.send(&first).await;
    // A later ping carries the round trip of the echoed one.
    let timed = loop {
        let ping = player.mapdata.expect(wire::MapdataPing::TYPE_ID).await;
        player.mapdata.send(&ping).await;
        if let Some(seconds) = wire::MapdataPing::from_raw(&ping).unwrap().seconds {
            break seconds.to_f64();
        }
    };
    assert!((0.0..5.0).contains(&timed), "{timed}");
    assert_eq!(timed, f64::from(timed as f32), "exactly an f32");
}

/// What the world host queues for a player goes out on its map-data connection, after the entry's
/// map data, and on no other connection.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_world_reaches_a_players_map_data_connection() {
    let harness = Harness::start().await;
    let glyph = 900_000_000_000_224;
    let account = harness.allow_and_skip(glyph, "Mapper").await;
    let mut player = enter(&harness, glyph, EMAIL_A, 24).await;
    let cell = protocol::CellOverride {
        cell: 1878,
        kind: 1,
        data: 0x0001_0000,
        light: 0,
    };
    let change = protocol::block_change([16, 80, 112], &[cell]);
    harness
        .server()
        .world_ops()
        .send_map(i64::try_from(account).unwrap(), change)
        .await
        .unwrap();
    let got = player
        .mapdata
        .expect(wire::MapdataBlockChange::TYPE_ID)
        .await;
    assert_eq!(
        reading::parse_block_change(&got),
        Some(([16, 80, 112], vec![cell]))
    );
    let on_world = player.world.drain().await;
    assert!(
        on_world
            .iter()
            .all(|m| m.type_id != wire::MapdataBlockChange::TYPE_ID),
        "map data never travels on the world connection"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_logout_notice_ends_the_session_cleanly() {
    let harness = Harness::start().await;
    let glyph = 900_000_000_000_224;
    harness.allow_and_skip(glyph, "Leaver").await;
    let watcher_glyph = 900_000_000_000_225;
    harness.allow_and_skip(watcher_glyph, "Stayer").await;
    let mut watcher = enter(&harness, watcher_glyph, EMAIL_B, 25).await;
    let mut player = enter(&harness, glyph, EMAIL_A, 24).await;
    expect_arrival(&mut watcher.world).await;
    expect_arrival(&mut player.world).await;
    harness.wait_for_sessions(2).await;

    // {0: 2}: a log off to the menu. trvd ends the session: its world and map-data
    // connections close, and the others see the player leave.
    player
        .as_conn
        .send(
            &wire::AuthLogout {
                reason: Some(2),
                unknown_fields: Vec::new(),
            }
            .to_raw(),
        )
        .await;
    assert!(player.world.closed().await.is_empty());
    assert!(player.mapdata.closed().await.is_empty());
    assert!(player.as_conn.closed().await.is_empty());
    assert_eq!(expect_departure(&mut watcher.world).await, player.entity);
    harness.wait_for_sessions(1).await;
    // The account logs in again at once.
    let again = as_login(&harness, glyph, EMAIL_A).await;
    assert!(again.is_ok());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_players_see_each_other_arrive_move_and_leave() {
    let harness = Harness::start().await;
    let (glyph_a, glyph_b) = (900_000_000_000_202, 900_000_000_000_203);
    harness.allow_and_skip(glyph_a, "Alpha").await;
    harness.allow_and_skip(glyph_b, "Bravo").await;

    let mut a = enter(&harness, glyph_a, EMAIL_A, 1).await;
    let mut b = enter(&harness, glyph_b, EMAIL_B, 2).await;
    assert_ne!(a.entity, b.entity);

    // B, entering second, is shown A; A is told about B. Both stand on the hub's spawn, with a
    // fresh account's class, the adventurer (9 on the wire).
    let hub_spawn = harness.server().worlds()[0].spawn;
    let (seen, at, class) = expect_arrival(&mut b.world).await;
    assert_eq!((seen, class), (a.entity, Some(9)));
    assert_eq!(
        at.map(|value| value.floor() as i32),
        hub_spawn,
        "on the spawn block"
    );
    assert_eq!(expect_arrival(&mut a.world).await.0, b.entity);

    // A moves: A's MovementUpdate is confirmed with its own time, libretrv-world keeps the
    // position, and B sees A's transform with A's velocity.
    let to = [at[0] + 3.0, at[1], at[2] - 1.25];
    a.world.send(&movement_update(a.entity, to, 1234.5)).await;
    assert_eq!(expect_confirm(&mut a.world, a.entity).await, 1234.5);
    assert_eq!(
        expect_moved(&mut b.world).await,
        (a.entity, to, Some([0.5, 0.0, -0.5]))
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
        libretrvd::libretrv_world::Position::new(to[0], to[1], to[2])
    );

    // A MovementUpdate in another layout, and the refuted movement messages, reach no one and
    // are not confirmed.
    let odd = wire::WorldNetEvent {
        entity_id: a.entity,
        params: libretrv_codec::Blob::new("NetEventParams", vec![0x00, 0x02]),
        event_name: "MovementUpdate".to_owned(),
        event_constant: Some(28),
        ..Default::default()
    }
    .to_raw();
    a.world.send(&odd).await;
    for type_id in [0x0D5E_6671, 0x0E0C_B65E] {
        a.world
            .send(&RawMessage {
                type_id,
                fields: vec![RawField::uint(0, a.entity), RawField::bytes(1, vec![0; 12])],
            })
            .await;
    }
    a.world.stays_open(Duration::from_millis(200)).await;
    b.world.stays_open(Duration::from_millis(10)).await;

    // B moves; A sees it, and B gets only its confirmation.
    b.world.send(&movement_update(b.entity, to, 7.0)).await;
    assert_eq!(expect_moved(&mut a.world).await.0, b.entity);
    assert_eq!(expect_confirm(&mut b.world, b.entity).await, 7.0);
    b.world.stays_open(Duration::from_millis(200)).await;

    let mut admin = harness.admin().await;
    let worlds: Vec<libretrv_admin::results::WorldSummary> = admin
        .call_as(&libretrv_admin::Request::WorldList)
        .await
        .unwrap();
    assert_eq!(worlds[0].players, 2);

    // A leaves: B is told with WORLD_PLAYER_REMOVED.
    let gone = a.entity;
    drop(a);
    assert_eq!(expect_departure(&mut b.world).await, gone);
    harness.wait_for_players(1).await;
}

/// The code of a refused world login's result, which carries no text; `None` without one.
fn refused_code(finished: &wire::WorldLoginFinished) -> Option<i64> {
    let status = finished.status.as_ref()?;
    status.text.is_empty().then_some(status.code)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_resp1_token_serves_every_world_login_of_the_session() {
    let harness = Harness::start().await;
    let glyph = 900_000_000_000_204;
    harness.allow_and_skip(glyph, "Tokens").await;
    let session = as_login(&harness, glyph, EMAIL_A).await.ok().unwrap();
    let addr = SocketAddr::from(([127, 0, 0, 1], session.assignment.port));
    let resp1 = session.resp1;

    // A wrong AUTH_RESP1 token: refused with result code 1 and no text, then closed.
    let (mut conn, finished) = world_login_flow(addr, glyph, EMAIL_A, session.resp1 ^ 0x5a5a, 7)
        .await
        .err()
        .expect("a wrong token is refused");
    let finished = wire::WorldLoginFinished::from_raw(&finished).unwrap();
    assert_eq!(
        refused_code(&finished),
        Some(protocol::WORLD_LOGIN_REFUSED_CODE)
    );
    assert!(conn.closed().await.is_empty());

    // Another account has no pending login: the handshake (a version check) is accepted, the
    // login is refused with result code 1, then closed.
    let (mut conn, refusal) = world_login_flow(addr, glyph + 1, EMAIL_A, session.resp1, 7)
        .await
        .err()
        .expect("no session for that account");
    assert_eq!(refusal.type_id, wire::WorldLoginFinished::TYPE_ID);
    let refusal = wire::WorldLoginFinished::from_raw(&refusal).unwrap();
    assert_eq!(
        refused_code(&refusal),
        Some(protocol::WORLD_LOGIN_REFUSED_CODE)
    );
    assert!(conn.closed().await.is_empty());

    // The right token works, and keeps working for a later world login of the session, as after
    // a world change (S1): the new login replaces the first world connection.
    let first = world_login_flow(addr, glyph, EMAIL_A, session.resp1, 7)
        .await
        .ok()
        .expect("the right token works");
    let first_token = first.login_finished;
    let mut first_conn = first.conn;
    let second = world_login_flow(addr, glyph, EMAIL_A, session.resp1, 8)
        .await
        .ok()
        .expect("the same token works again");
    assert!(
        first_conn.closed().await.is_empty(),
        "the old world connection closes"
    );
    assert!(
        mapdata_flow(addr, glyph, 7, first_token).await.is_err(),
        "the replaced login's map-data token is gone"
    );

    // Map data: wrong nonce, wrong token, then the right pair once.
    let token = second.login_finished;
    assert!(
        mapdata_flow(addr, glyph, 7, token).await.is_err(),
        "wrong nonce"
    );
    assert!(
        mapdata_flow(addr, glyph, 8, token ^ 1).await.is_err(),
        "wrong token"
    );
    let mapdata = mapdata_flow(addr, glyph, 8, token).await;
    assert!(mapdata.is_ok(), "the right pair works");
    assert!(
        mapdata_flow(addr, glyph, 8, token).await.is_err(),
        "a replayed map-data token is refused"
    );
    harness.wait_for_sessions(1).await;

    // Once the session ends, so does the token.
    drop((session, second, mapdata));
    harness.wait_for_sessions(0).await;
    assert!(
        world_login_flow(addr, glyph, EMAIL_A, resp1, 9)
            .await
            .is_err()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unparseable_messages_after_login_are_skipped_not_counted() {
    let harness = Harness::start_with(Options {
        limits: libretrvd::Limits {
            max_anomalies: 2,
            ..libretrvd::Limits::default()
        },
        ..Options::default()
    })
    .await;
    let glyph = 900_000_000_000_226;
    harness.allow_and_skip(glyph, "Garbled").await;
    let mut player = enter(&harness, glyph, EMAIL_A, 26).await;
    // Well-framed messages whose fields do not parse: a field of wire 7 (unknown payload), and
    // one without its end marker. Before the login each would be an anomaly, and the limit is 2.
    let unknown_wire = [0x07, 0, 0, 0, 0x5e, 0xb6, 0x0c, 0x0e, 0x07, 0x01, 0x0f];
    let no_end = [0x06, 0, 0, 0, 0x5e, 0xb6, 0x0c, 0x0e, 0x03, 0x01];
    for conn in [&mut player.as_conn, &mut player.world, &mut player.mapdata] {
        for _ in 0..5 {
            conn.send_payload(&unknown_wire).await.unwrap();
            conn.send_payload(&no_end).await.unwrap();
        }
    }
    player.as_conn.stays_open(Duration::from_millis(300)).await;
    player.world.stays_open(Duration::from_millis(10)).await;
    player.mapdata.stays_open(Duration::from_millis(10)).await;
    harness.wait_for_players(1).await;
    // Bytes that do not frame a message still count.
    for _ in 0..3 {
        let _ = player.world.send_payload(&[1, 2, 3]).await;
    }
    assert!(player.world.closed().await.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn silent_clients_are_dropped_when_an_idle_limit_is_set() {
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
    expect_arrival(&mut quiet.world).await;
    expect_arrival(&mut chatty.world).await;

    // The chatty client pings the AS after each keepalive and moves on the world connection, as
    // the real client does, and stays; the quiet one is dropped once it has said nothing for the
    // idle limit, keepalives from the server notwithstanding.
    let entity = chatty.entity;
    let keep_talking = tokio::spawn(async move {
        let mut keepalives_seen = 0;
        let deadline = tokio::time::Instant::now() + Duration::from_millis(3000);
        while tokio::time::Instant::now() < deadline {
            match chatty.as_conn.read(Duration::from_millis(100)).await {
                Some(Read::Message(message)) if message.type_id == wire::NetKeepalive::TYPE_ID => {
                    keepalives_seen += 1;
                    let ping = wire::AuthPing {
                        clock: libretrv_codec::F64Bits::from_f64(1.0),
                        unknown_fields: Vec::new(),
                    };
                    chatty.as_conn.send(&ping.to_raw()).await;
                }
                Some(Read::Message(_)) | None => {}
                Some(Read::Closed) => panic!("the chatty client was dropped"),
            }
            chatty
                .world
                .send(&movement_update(entity, [0.5, 32.0, 0.5], 1.0))
                .await;
            chatty.world.drain().await;
        }
        (chatty, keepalives_seen)
    });
    let started = tokio::time::Instant::now();
    let seen = quiet.world.closed().await;
    // Its velocity (once: it never changes) and its transforms.
    assert!(
        seen.iter().all(|message| {
            message.type_id == wire::WorldEntityUpdate::TYPE_ID
                || server_event(message).1 == "SetVelocity"
        }),
        "only the chatty client's movement"
    );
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
    conn.expect(wire::World004dba16::TYPE_ID).await;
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
        expect_arrival(&mut a.world).await;
    }
    expect_arrival(&mut b.world).await;
    for _ in 0..2 {
        expect_arrival(&mut c.world).await;
    }
    harness.wait_for_players(3).await;

    // From here on B never reads (a frozen client, a laptop gone to sleep), but it keeps
    // writing, so the idle limit never applies to it.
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
    // C reads everything and keeps talking; it counts A's movement as it arrives and keeps the
    // longest wait between two updates.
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
                        if message.type_id == wire::WorldEntityUpdate::TYPE_ID =>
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
    // A moves without pause: small, valid updates, far more than the socket buffers between
    // trvd and B can hold, while B's outbox drops what does not fit. A reads its
    // confirmations as they come. The positions carry pseudo-random fractions: the world
    // connection is compressed, and a steady stream of equal updates would shrink to almost
    // nothing on the wire.
    let a_moves = {
        let (stop, keepalive) = (stop.clone(), keepalive.clone());
        let entity = a.entity;
        tokio::spawn(async move {
            let mut step = 0u32;
            let mut noise = 0x9E37_79B9_u32;
            let mut fraction = move || {
                noise ^= noise << 13;
                noise ^= noise >> 17;
                noise ^= noise << 5;
                (noise >> 8) as f32 / (1u32 << 24) as f32
            };
            let mut answered = tokio::time::Instant::now();
            while !stop.is_cancelled() {
                let x = (step % 64) as f32 + fraction();
                let at = [x, 32.0 + fraction(), 0.5 + fraction()];
                let velocity = [fraction() - 0.5, fraction() - 0.5, fraction() - 0.5];
                if a.world
                    .try_send(&movement_update_with(entity, at, velocity, f64::from(step)))
                    .await
                    .is_err()
                {
                    panic!("the mover was dropped");
                }
                step += 1;
                if step.is_multiple_of(16) {
                    a.world.drain().await;
                }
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

    // B's world connection cannot take more data. trvd gives up on it within the send
    // timeout instead of waiting in the send forever (deaf to session ends, idle checks and
    // shutdown), and B leaves the world; B's writes start failing once trvd closed its side.
    // The socket buffers fill first, megabytes of A's relays: on a loaded host that alone
    // takes several seconds, so the wait is longer than the usual one.
    harness.wait_for_players_within(2, TIMEOUT * 3).await;
    let b = tokio::time::timeout(TIMEOUT, b_writes)
        .await
        .expect("trvd closed B's world connection")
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
async fn hostile_net_events_are_ignored_and_a_valid_switch_is_answered() {
    let harness = Harness::start().await;
    let (glyph_a, glyph_b) = (900_000_000_000_217, 900_000_000_000_218);
    let account_a = harness.allow_and_skip(glyph_a, "Prankster").await;
    harness.allow_and_skip(glyph_b, "Witness").await;
    let mut a = enter(&harness, glyph_a, EMAIL_A, 17).await;
    let mut b = enter(&harness, glyph_b, EMAIL_B, 18).await;
    expect_arrival(&mut a.world).await;
    expect_arrival(&mut b.world).await;

    let event = |name: &str, params: Vec<u8>| {
        wire::WorldNetEvent {
            entity_id: a.entity,
            params: libretrv_codec::Blob::new("NetEventParams", params),
            event_name: name.to_owned(),
            event_constant: Some(10),
            ..Default::default()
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
        // Numbers trvd has no class for: past the end of the class enum, and negative.
        set_class(a.entity, 20),
        set_class(a.entity, -7),
        set_class(a.entity, 18),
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
    // None of them changed anything or was answered: the first answer A gets is to the valid
    // switch, to icemage (6 in the exe's class enum), with the update of its own entity trvd
    // rebuilds for the class. B learns of it through an update of A's entity, never a SetClass,
    // and of nothing before it.
    a.world.send(&set_class(a.entity, 6)).await;
    assert_eq!(expect_class_reply(&mut a.world, a.entity).await, 6);
    let own = a.world.expect(wire::WorldEntityUpdate::TYPE_ID).await;
    let (entity, class, bar) = reading::parse_own_class_update(&own).expect("the own update");
    assert_eq!((entity, class, bar.is_some()), (a.entity, 6, true));
    assert_eq!(expect_class_update(&mut b.world).await, (a.entity, 6));
    let class = harness
        .server()
        .world_ops()
        .class_of(i64::try_from(account_a).unwrap())
        .await
        .unwrap();
    assert_eq!((class.key.as_str(), class.wire), ("icemage", Some(6)));
    b.world.stays_open(Duration::from_millis(200)).await;
    a.world.stays_open(Duration::from_millis(10)).await;
    harness.wait_for_players(2).await;
}

/// A second shared hub entry, beside the harness's own, to show that an entry plugs in: a marked
/// `WORLD_MAP_DATA`, `WORLD_DATA` naming the world, then the own `WORLD_LOCAL_PLAYER_LOADED`
/// marked for trvd's builder and the player's permission state naming its account.
fn write_marked_entry(path: &std::path::Path) {
    use support::entry::message_line;
    let message = |type_id, fields| RawMessage { type_id, fields };
    let lines = [
        r#"{"type":"meta","format":"trv-world-entry/2","own_entity":77,"own_entity_source":"built","complete":true}"#
            .to_owned(),
        message_line(
            "map_data",
            &message(wire::WorldMapData::TYPE_ID, vec![RawField::text(0, "map")]),
            "",
        ),
        message_line(
            "world_data",
            &message(wire::WorldData::TYPE_ID, vec![RawField::int(0, -81_000)]),
            r#","subst":[{"field":0,"kind":"world"}]"#,
        ),
        message_line(
            "player_loaded",
            &message(
                wire::WorldLocalPlayerLoaded::TYPE_ID,
                vec![RawField::uint(0, 77)],
            ),
            r#","subst":[{"field":0,"kind":"entity"}],"own_entity":"built""#,
        ),
        message_line(
            "player_loaded",
            &message(
                wire::WorldPermissionState::TYPE_ID,
                vec![RawField::uint(0, 10_000_001)],
            ),
            r#","subst":[{"field":0,"kind":"account"}]"#,
        ),
        r#"{"type":"end","messages":4}"#.to_owned(),
    ];
    support::entry::write_lines(path, &lines);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn entry_content_is_pluggable() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("marked.world-shared.jsonl");
    write_marked_entry(&path);
    let harness = Harness::start_with(Options {
        content: Some(support::entry::built(&path)),
        ..Options::default()
    })
    .await;
    let glyph = 900_000_000_000_208;
    let account = harness.allow_and_skip(glyph, "Content").await;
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
    // The map data waits for the world connection's WORLD_DATA.
    assert!(
        mapdata.read(Duration::from_millis(300)).await.is_none(),
        "map data before WORLD_DATA"
    );

    let mut conn = world.conn;
    // WORLD_READY without a channel join: WORLD_DATA, naming the world, still comes first.
    conn.send(&RawMessage::empty(wire::WorldReady::TYPE_ID))
        .await;
    let data = conn.expect(wire::WorldData::TYPE_ID).await;
    assert_eq!(
        data.field(0).unwrap().value.as_int(),
        Some(i128::from(session.assignment.world_id))
    );
    let map = mapdata.expect(wire::WorldMapData::TYPE_ID).await;
    assert_eq!(
        map.field(0).unwrap().value.as_bytes().unwrap().as_ref(),
        b"map"
    );
    // The world's clock, then the own entity trvd built in the entry's own line, and the line
    // after it keyed by the player's social id, its local account id.
    conn.expect(wire::World004dba16::TYPE_ID).await;
    let loaded = conn.expect(wire::WorldLocalPlayerLoaded::TYPE_ID).await;
    let own = loaded.field(2).unwrap().value.as_bytes().unwrap();
    assert_eq!(libretrv_entity::rules::check_own_player(own), []);
    // The respawn gate open, then `OnLoginBonus`.
    conn.expect(wire::WorldEntityUpdate::TYPE_ID).await;
    conn.expect(wire::WorldNetEvent::TYPE_ID).await;
    let permission = conn.expect(wire::WorldPermissionState::TYPE_ID).await;
    assert_eq!(
        permission.field(0).unwrap().value.as_int(),
        Some(i128::from(account))
    );
    drop(session);
}
