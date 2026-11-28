//! The players against trvd in-process: two of them log in to the hub, walk for about 4 s at
//! the real client's cadence and see each other, and what they count adds up, as it does in the
//! sampler's window over the walk, each of whose seconds goes to samples.jsonl as it comes.
//! trvd has made-up keys and its default timeouts, and keeps its data and admin socket under
//! CARGO_TARGET_TMPDIR. Every value is made up.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use libretrv_admin::results::{AccountSummary, ImportStatus};
use libretrv_admin::{
    AccountAllowParams, AccountRef, AdminClient, DisplayName, GlyphAccountId, ImportSkipParams,
    Request,
};
use libretrv_bench::judge::Limits;
use libretrv_bench::sampler::{Sampler, Snapshot, Watch};
use libretrv_bench::swarm::{self, Plan, State, Swarm};
use libretrv_bench::walker::Walk;
use libretrv_client::FramingKeys;
use libretrvd::{HubEntry, ServerBuilder};

const VERSION: &str = "STABLE-103-455";

/// The sampler's newest snapshot, once there is one: its first comes after a scan of /proc, which
/// a busy machine slows.
async fn latest(sampler: &Sampler) -> Snapshot {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(snapshot) = sampler.latest() {
            return snapshot;
        }
        assert!(tokio::time::Instant::now() < deadline, "no snapshot in 5 s");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Allows player `index`'s account and skips its import, as a run does.
async fn allow(admin: &mut AdminClient, index: usize) {
    let account: AccountSummary = admin
        .call_as(&Request::AccountAllow(AccountAllowParams {
            glyph_account_id: GlyphAccountId::new(swarm::glyph(index).to_string()).unwrap(),
            display_name: Some(DisplayName::new(format!("bench-{:04}", index + 1)).unwrap()),
        }))
        .await
        .unwrap();
    let _: ImportStatus = admin
        .call_as(&Request::ImportSkip(ImportSkipParams {
            account: AccountRef::Id(account.id),
            confirm: true,
        }))
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_players_walk_the_hub_and_see_each_other() {
    let scratch =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("bs{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).unwrap();
    // A socket path past trvd's 107 bytes goes to the runtime folder instead, never /tmp.
    let mut socket = scratch.join("admin.sock");
    if socket.as_os_str().len() > 107 {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR");
        socket = PathBuf::from(runtime).join(format!("trv-bench-{}.sock", std::process::id()));
    }
    let keys = FramingKeys::new(
        core::array::from_fn(|i| 0x30 + i as u8),
        core::array::from_fn(|i| 0x90 ^ (i as u8)),
    );
    let server = ServerBuilder::new(keys.clone(), VERSION)
        .store_path(scratch.join("trvd.db"))
        .admin_socket(&socket, None)
        .hub_entry(Arc::new(HubEntry::synthetic(None).unwrap()))
        .start()
        .await
        .unwrap();
    let mut admin = AdminClient::connect(&socket).await.unwrap();
    allow(&mut admin, 0).await;
    allow(&mut admin, 1).await;

    let plan = Plan {
        target: server.as_addrs()[0],
        keys,
        version: VERSION.to_owned(),
        worlds: vec![0, 0],
        walk: Walk {
            radius: 32.0,
            ..Walk::default()
        },
        seed: 1,
        grounds: Vec::new(),
    };
    let mut swarm = Swarm::new(plan).unwrap();
    swarm.join(0);
    swarm.join(1);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while swarm.playing() < 2 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "{:?}",
            swarm.reading().players
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // The sampler watches trvd, here this process, through the walk.
    let watch = Watch {
        pid: std::process::id(),
        trvd_cgroup: None,
        bench_cgroup: None,
        admin: socket.clone(),
        log: None,
        database: scratch.join("trvd.db"),
        run: scratch.clone(),
        samples: Some(scratch.join("samples.jsonl")),
        bench_cpus: 2,
    };
    let sampler = Sampler::start(watch, swarm.reader(), Limits::default()).unwrap();
    let first = latest(&sampler).await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    let window = sampler.window(&first, &latest(&sampler).await);
    let seconds = tokio::task::spawn_blocking(move || sampler.stop())
        .await
        .unwrap();
    let reading = swarm.stop().await;
    server.shutdown().await;
    // Each second went to samples.jsonl as it came.
    let samples = std::fs::read_to_string(scratch.join("samples.jsonl")).unwrap_or_default();
    let _ = std::fs::remove_file(&socket);
    let _ = std::fs::remove_dir_all(&scratch);

    for (index, player) in reading.players.iter().enumerate() {
        let report = format!("player {index}: {player:?}");
        assert_eq!(player.state, State::Left, "{report}");
        // Each saw the other arrive and walk: its velocity, and transforms each matched to
        // exactly one send of its, a view of the other sampled at least 10 times and never 2 s
        // old; the hub has no mob.
        assert_eq!(player.arrivals, 1, "{report}");
        assert!(
            player.velocities >= 1 && player.receipt.count >= 1,
            "{report}"
        );
        let others = (
            player.unmatched,
            player.mob_moves,
            player.mob_velocities,
            player.spawned,
        );
        assert_eq!(others, (0, 0, 0, 0), "{report}");
        assert!(player.staleness.count >= 10, "{report}");
        assert!(player.staleness.max < 2_000_000_000, "{report}");
        // Every update was confirmed; the cadence's pings were answered, the AS's too.
        assert!(player.updates >= 15, "{report}");
        assert_eq!(player.confirm.count, player.updates, "{report}");
        assert!(
            player.world_ping.count >= 10 && player.as_ping.count >= 1,
            "{report}"
        );
        // No hit, no loss, nothing from another world.
        let hits = (player.damage, player.health, player.teleports);
        assert_eq!(hits, (0, 0, 0), "{report}");
        let losses = (player.disconnects, player.events_dropped, player.foreign);
        assert_eq!(losses, (0, 0, 0), "{report}");
        assert!(player.traffic.world.received.frames > 0, "{report}");
    }
    assert!(reading.ticker.count > 0);

    // The window of 3 or 4 s: both players walking and seeing each other, the hub's world thread
    // running their ticks and trvd answering for itself (its store thread, with no world of its
    // own, sleeps on its queue).
    let report = format!("{window:?}");
    assert!(
        seconds.len() >= 3 && window.wall_ns >= 3_000_000_000,
        "{report}"
    );
    assert_eq!(samples.lines().count(), seconds.len());
    assert_eq!(
        (window.players, window.failed, window.disconnects),
        (2, 0, 0),
        "{report}"
    );
    assert!(
        window.staleness.count >= 10 && window.velocities > 0,
        "{report}"
    );
    assert!(
        window.ticks >= 10 && window.tick_wait.count == window.ticks,
        "{report}"
    );
    assert!(window.store_busy.is_some_and(|busy| busy > 0.0), "{report}");
    assert!(window.trvd_alive && window.world_cpu > 0.0, "{report}");
}
