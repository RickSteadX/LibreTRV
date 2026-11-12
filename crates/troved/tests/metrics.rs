//! `server.metrics` end to end (benchmark steps BM1 and BM2): the hub's world thread counts a
//! client's movement ticks with their waits and its thinks with their lateness, labels each job by the
//! function it was written in, and reading its numbers queues no job, while `world.list` queues
//! one a call; each world counts what its players were sent and holds in their outboxes. Every
//! value is made up.

mod support;

use std::time::Duration;

use trove_admin::results::{Metrics, StoreMetrics, WorldAssignment, WorldMetrics, WorldSummary};
use trove_admin::{
    AccountRef, AdminClient, Request, WorldAssignParams, WorldCreateParams, WorldKind, WorldRef,
};
use trove_client::{Logout, Movement, Vec3};
use troved::MapStreamSettings;

use support::e2e::*;
use support::*;

const GLYPH: u64 = 900_000_000_000_931;

async fn metrics(admin: &mut AdminClient) -> Metrics {
    admin.call_as(&Request::ServerMetrics).await.unwrap()
}

/// Reads `server.metrics` until the store thread has copied its numbers `copies` times since
/// the reading `since`; returns the last reading.
async fn after_copies(admin: &mut AdminClient, since: &Metrics, copies: usize) -> Metrics {
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    let (mut at, mut left) = (since.store.at_ns, copies);
    loop {
        let read = metrics(admin).await;
        if read.store.at_ns != at {
            (at, left) = (read.store.at_ns, left - 1);
            if left == 0 {
                return read;
            }
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "no copy within {TIMEOUT:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The jobs of `later` since `earlier`.
fn jobs_since(later: &Metrics, earlier: &Metrics) -> u64 {
    later.store.job.since(&earlier.store.job).count
}

/// The hub's thread in `metrics`: troved runs each world on a thread of its own, its store being
/// a file.
fn hub_thread(metrics: &Metrics) -> &StoreMetrics {
    let hub = metrics
        .worlds
        .iter()
        .find(|world| world.kind == WorldKind::Hub);
    let name = &hub.expect("the hub's row").name;
    let thread = metrics
        .threads
        .iter()
        .find(|thread| thread.worlds.contains(name));
    &thread.expect("the hub's thread").thread
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_store_thread_times_its_work_and_reading_it_queues_nothing() {
    let harness = Harness::start().await;
    harness.allow_and_skip(GLYPH, "Zq Meter").await;
    let mut admin = harness.admin().await;
    let mut session = login(&harness, GLYPH).await;
    let start = session.own_position().unwrap();
    for step in 0..20u8 {
        let position = Vec3::new(start.x + f32::from(step) * 0.5, start.y, start.z);
        let velocity = Vec3::new(2.5, 0.0, 0.0);
        session
            .send_movement(&Movement { position, velocity })
            .await
            .unwrap();
    }

    // The 20 updates are 20 ticks of the hub's thread, each with its wait; the thinks went on,
    // each with its lateness.
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    let moved = loop {
        let read = metrics(&mut admin).await;
        if hub_thread(&read).tick.count >= 20 {
            break read;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{} ticks",
            hub_thread(&read).tick.count
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(moved.store.tick.count, 0, "none on the store thread");
    let store = hub_thread(&moved);
    assert_eq!(store.tick_wait.count, store.tick.count);
    assert!(store.tick_wait.percentile(99.0).unwrap() <= store.tick_wait.max);
    assert!(store.think.count >= 1 && store.think_late.count == store.think.count);
    assert!(store.think_phases.worlds.count >= 1);
    session.logout(Logout::Exit).await;
    harness.wait_for_sessions(0).await;

    // Reading the numbers 20 times, and on while two copies pass, queues no job.
    let before = metrics(&mut admin).await;
    for _ in 0..20 {
        metrics(&mut admin).await;
    }
    let read = after_copies(&mut admin, &before, 2).await;
    assert!(
        jobs_since(&read, &before) < 20,
        "{} jobs",
        jobs_since(&read, &before)
    );

    // 20 calls of world.list are 20 jobs, under the label of the function they were written in;
    // the login's join is under its own.
    for _ in 0..20 {
        let _: serde_json::Value = admin.call_as(&Request::WorldList).await.unwrap();
    }
    let listed = after_copies(&mut admin, &read, 2).await;
    assert!(jobs_since(&listed, &read) >= 20);
    let (list_label, _) = listed
        .store
        .jobs
        .iter()
        .map(|(label, times)| {
            let earlier = read.store.jobs.get(label).cloned().unwrap_or_default();
            (label, times.since(&earlier).count)
        })
        .max_by_key(|(_, count)| *count)
        .unwrap();
    assert!(
        list_label.contains("admin::Backend::handle_request"),
        "{list_label}"
    );
    let labels: Vec<_> = hub_thread(&listed).jobs.keys().collect();
    let entered = labels
        .iter()
        .any(|label| label.contains("world::game::enter"));
    assert!(entered, "{labels:?}");
}

/// The row of the world of tier 0 in `metrics`.
fn novice(metrics: &Metrics) -> &WorldMetrics {
    let tier = |world: &&WorldMetrics| world.tier == Some(0);
    metrics.worlds.iter().find(tier).expect("a row of tier 0")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_world_counts_what_its_players_were_sent() {
    let harness = Harness::start_with(Options {
        adventure_stream: Some(MapStreamSettings { radius: 32 }),
        ..Options::default()
    })
    .await;
    let mut admin = harness.admin().await;
    let world: WorldSummary = admin
        .call_as(&Request::WorldCreate(WorldCreateParams {
            name: None,
            kind: WorldKind::Adventure,
            seed: Some(77),
            tier: Some(0),
        }))
        .await
        .unwrap();
    let mut sessions = Vec::new();
    for (glyph, name) in [(GLYPH + 1, "Zq Mover"), (GLYPH + 2, "Zq Watcher")] {
        let account = harness.allow_and_skip(glyph, name).await;
        let _: WorldAssignment = admin
            .call_as(&Request::WorldAssign(WorldAssignParams {
                account: AccountRef::Id(trove_admin::AccountId(account)),
                world: Some(WorldRef::Name(world.name.parse().unwrap())),
            }))
            .await
            .unwrap();
        sessions.push(login(&harness, glyph).await);
    }
    let read = metrics(&mut admin).await;
    let before = after_copies(&mut admin, &read, 1).await;

    // The mover walks east, 8 blocks an update: the watcher is sent each move as a relay, the
    // mover the columns ahead, made by the world's ground.
    let start = sessions[0].own_position().unwrap();
    for step in 1..=10u8 {
        let position = Vec3::new(start.x + f32::from(step) * 8.0, start.y, start.z);
        let velocity = Vec3::new(8.0, 0.0, 0.0);
        sessions[0]
            .send_movement(&Movement { position, velocity })
            .await
            .unwrap();
    }
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    let moved = loop {
        let read = metrics(&mut admin).await;
        let sent = &novice(&read).traffic;
        let relayed = sent.relays - novice(&before).traffic.relays;
        if relayed >= 10 && sent.columns > 0 {
            break read;
        }
        assert!(tokio::time::Instant::now() < deadline, "{relayed} relays");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let row = novice(&moved);
    assert_eq!((row.kind, row.players), (WorldKind::Adventure, 2));
    assert!(row.ticks > 0 && row.columns_made > 0);
    let sent = &row.traffic;
    assert_eq!(
        [sent.world, sent.map].map(|counts| (counts.dropped, counts.closed)),
        [(0, 0); 2]
    );
    assert!(sent.world.frames >= sent.relays && sent.map.frames > 0 && sent.map.bytes > 0);
    assert_eq!(row.outboxes.len(), 2);
    assert_eq!(moved.store.ticks_dropped, 0);
    for session in sessions {
        session.close().await;
    }
}
