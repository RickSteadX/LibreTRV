//! Startup and graceful shutdown: notifications, closed connections, finished store writes.

mod support;

use std::time::Duration;

use libretrv_admin::results::WorldSummary;
use libretrv_admin::{AdminClient, Request, WorldCreateParams, WorldKind, WorldName};
use libretrv_store::Store;
use libretrvd::Notification;

use support::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ready_only_after_binding_and_a_graceful_stop() {
    let mut harness = Harness::start().await;
    let seen = harness.notifier.seen();
    let ready = seen
        .iter()
        .position(|notification| *notification == Notification::Ready)
        .expect("READY was sent");
    assert!(
        seen[..ready]
            .iter()
            .any(|n| matches!(n, Notification::Status(text) if text.contains("binding"))),
        "{seen:?}"
    );
    assert!(
        matches!(&seen[ready + 1], Notification::Status(text) if text.starts_with("ready")),
        "{seen:?}"
    );

    // A player in game, an idle AS connection and an admin connection are all open.
    let glyph = 700_000_000_000_401;
    harness.allow_and_skip(glyph, "Stayer").await;
    let mut player = enter(&harness, glyph, "stayer@example.invalid", 11).await;
    let mut idle = Client::connect(harness.as_addr()).await;
    assert!(as_handshake(&mut idle, VERSION).await);
    let mut admin = harness.admin().await;

    // A store write right before the shutdown must survive it.
    let created: WorldSummary = admin
        .call_as(&Request::WorldCreate(WorldCreateParams {
            name: Some(WorldName::new("last-word").unwrap()),
            kind: WorldKind::Adventure,
            seed: Some(7),
            tier: None,
        }))
        .await
        .unwrap();
    let as_addr = harness.as_addr();
    let admin_path = harness.admin_path().to_owned();

    let started = tokio::time::Instant::now();
    harness.stop().await;
    assert!(started.elapsed() < Duration::from_secs(5));

    assert!(player.world.closed().await.is_empty());
    assert!(player.as_conn.closed().await.is_empty());
    assert!(player.mapdata.closed().await.is_empty());
    assert!(idle.closed().await.is_empty());
    assert!(
        admin.call(&Request::Status).await.is_err(),
        "the admin connection is closed"
    );
    assert!(
        tokio::net::TcpStream::connect(as_addr).await.is_err(),
        "the AS listener is gone"
    );
    assert!(!admin_path.exists(), "the admin socket file is removed");
    assert!(AdminClient::connect(&admin_path).await.is_err());

    let seen = harness.notifier.seen();
    assert_eq!(
        seen.iter()
            .filter(|n| **n == Notification::Stopping)
            .count(),
        1
    );

    // The database is closed and complete: reopening finds the new world.
    let mut store = Store::open(&harness.db_path).unwrap();
    let world = store
        .worlds()
        .get_by_name("last-word")
        .unwrap()
        .expect("the world written before shutdown");
    assert_eq!(world.seed, Some(7));
    assert_eq!(u64::try_from(world.id.0).unwrap(), created.id.0);
    assert!(
        !harness.db_path.with_extension("db-wal").exists() || {
            // SQLite removes the WAL when the last connection closes cleanly; an empty one is fine.
            std::fs::metadata(harness.db_path.with_extension("db-wal"))
                .map(|m| m.len() == 0)
                .unwrap_or(true)
        }
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_reuses_the_hub_and_its_slot() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("trvd.db");
    for round in 0..2 {
        let server = libretrvd::ServerBuilder::new(keys(), VERSION)
            .store_path(&db)
            .hub_entry(synthetic_entry())
            .start()
            .await
            .unwrap();
        let worlds = server.worlds();
        assert_eq!(worlds.len(), 1, "round {round}: one hub, created once");
        assert_eq!(worlds[0].name, "hub");
        server.shutdown().await;
    }
    let mut store = Store::open(&db).unwrap();
    let creations = store.audit().tail(100, Some("world.create")).unwrap();
    assert_eq!(creations.len(), 1);
    assert_eq!(creations[0].actor.kind_str(), "server");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn startup_errors_name_what_failed() {
    let dir = tempfile::tempdir().unwrap();
    // The AS address is taken by another listener.
    let taken = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = taken.local_addr().unwrap();
    let error = libretrvd::ServerBuilder::new(keys(), VERSION)
        .store_path(dir.path().join("a.db"))
        .hub_entry(synthetic_entry())
        .as_listen(vec![addr])
        .start()
        .await
        .unwrap_err();
    assert!(error.to_string().contains(&addr.to_string()), "{error}");

    let error = libretrvd::ServerBuilder::new(keys(), VERSION)
        .hub_entry(synthetic_entry())
        .start()
        .await
        .unwrap_err();
    assert!(matches!(error, libretrvd::StartError::NoStore), "{error}");

    // Without the hub entry, which trvd builds its players into: refused before the store opens.
    let never = dir.path().join("never.db");
    let error = libretrvd::ServerBuilder::new(keys(), VERSION)
        .store_path(&never)
        .start()
        .await
        .unwrap_err();
    assert!(
        matches!(error, libretrvd::StartError::NoHubEntry),
        "{error}"
    );
    assert!(error.to_string().contains("world.entry_content"), "{error}");
    assert!(!never.exists(), "the store was not created");

    let error = libretrvd::ServerBuilder::new(keys(), VERSION)
        .store_path(dir.path().join("b.db"))
        .hub_entry(synthetic_entry())
        .timeouts(libretrvd::Timeouts {
            keepalive: Duration::ZERO,
            ..libretrvd::Timeouts::default()
        })
        .start()
        .await
        .unwrap_err();
    assert!(
        matches!(error, libretrvd::StartError::Invalid(_)),
        "{error}"
    );
}
