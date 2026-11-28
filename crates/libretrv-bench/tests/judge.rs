//! The judge on made-up snapshots of a step of 16 players in one tier world: a clean step passes,
//! leaving out what the run counted before it; staleness fails a step and receipt latency, a
//! diagnostic, does not; the load generator's lag, or outboxes dropping while it is busy, make a
//! step invalid; a step without relay pairs reads no data, and one with few samples is thin; a
//! tick wait far past its limit over the last 10 s stops a step early; and low memory or the OOM
//! killer abort the run. Every value is made up.

use std::collections::BTreeMap;

use libretrv_admin::WorldKind;
use libretrv_admin::results::{Histogram, Metrics, OutboxCounts, WorldMetrics, WorldTraffic};
use libretrv_bench::judge::{self, Judgement, Limits, Outcome, Summary};
use libretrv_bench::probe::{Cgroup, Process, Task};
use libretrv_bench::sampler::Snapshot;

const S: u64 = 1_000_000_000;

/// `count` times of `ms` milliseconds each.
fn times(count: u64, ms: f64) -> Histogram {
    let mut times = Histogram::default();
    for _ in 0..count {
        times.record((ms * 1e6) as u64);
    }
    times
}

/// A thread that ran `run` seconds and waited 1.
fn task(name: &str, run: u64) -> Task {
    Task {
        name: name.to_owned(),
        run: run * S,
        wait: S,
        switches: 0,
        forced: 0,
    }
}

/// trvd's numbers at `at` seconds on its clock: its store thread busy `busy` seconds in all,
/// and `frames` frames handed to the players of its tier-0 world.
fn metrics(at: u64, busy: u64, frames: u64) -> Metrics {
    let mut metrics = Metrics::default();
    metrics.store.at_ns = at * S;
    metrics.store.tick.sum = busy * S;
    let world = OutboxCounts {
        frames,
        ..OutboxCounts::default()
    };
    metrics.worlds.push(WorldMetrics {
        name: "adventure-0".to_owned(),
        kind: WorldKind::Adventure,
        tier: Some(0),
        players: 16,
        mobs: 0,
        mobs_awake: 0,
        ticks: 0,
        tick_ns: 0,
        columns_kept: 0,
        columns_made: 0,
        made_ns: 0,
        columns_warmed: 0,
        traffic: WorldTraffic {
            world,
            ..WorldTraffic::default()
        },
        outboxes: Vec::new(),
    });
    metrics
}

/// The start of a clean step's 45 s window and its end: every number well inside its limit,
/// after a bad patch earlier in the run that the window must leave out.
fn clean() -> (Snapshot, Snapshot) {
    let mut start = Snapshot {
        at: 10 * S,
        metrics: Some(metrics(100, 50, 40_000)),
        process: Some(Process::default()),
        trvd_cgroup: Some(Cgroup {
            memory: 1 << 30,
            ..Cgroup::default()
        }),
        disk_free: 400 << 30,
        bench_cpus: 2,
        ..Snapshot::default()
    };
    start.machine.memory_available = 20 << 30;
    start.metrics.as_mut().unwrap().store.tick_wait = times(1_000, 3_000.0);
    start.clients.staleness = times(1_000, 4_000.0);
    start.clients.worlds = BTreeMap::from([(0, (16, 500))]);
    start.trvd = BTreeMap::from([(1, task("trvd-store", 30)), (2, task("trvd", 20))]);
    start.bench = BTreeMap::from([(9, task("tokio-runtime-worker", 10))]);

    let mut end = start.clone();
    end.at = 55 * S;
    // The store thread busy 20 s of its 45.
    let mut after = metrics(145, 70, 140_000);
    after.store.tick_wait.merge(&times(1_000, 3_000.0));
    after.store.tick_wait.merge(&times(3_000, 1.0));
    after.store.think_late = times(1_000, 2.0);
    end.metrics = Some(after);
    let players = &mut end.clients;
    // 2,000 moving updates, each to 15 other players.
    players.worlds = BTreeMap::from([(0, (16, 2_500))]);
    players.velocities = 29_500;
    players.updates = 3_000;
    players.staleness.merge(&times(2_000, 1_200.0));
    players.receipt = times(2_000, 20.0);
    players.confirm = times(3_000, 1.0);
    players.pacing_lag = times(3_000, 1.0);
    players.in_reach = 441 * 16 * 45;
    players.held = players.in_reach * 97 / 100;
    end.trvd = BTreeMap::from([(1, task("trvd-store", 50)), (2, task("trvd", 40))]);
    // A third of the bench's 2 CPUs.
    end.bench = BTreeMap::from([(9, task("tokio-runtime-worker", 40))]);
    (start, end)
}

/// The clean step with its end changed by `change`, judged.
fn judged(change: impl FnOnce(&mut Snapshot)) -> Judgement {
    let (start, mut end) = clean();
    change(&mut end);
    judge::judge(&Summary::between(&start, &end), &Limits::default())
}

fn first_breach(judgement: &Judgement) -> (Outcome, &str) {
    let check = judgement
        .breaches
        .first()
        .map_or("", |breach| &breach.check);
    (judgement.outcome, check)
}

#[test]
fn a_step_is_judged_by_what_the_players_saw_and_apart_when_the_bench_or_machine_limited_it() {
    let quiet = judged(|_| {});
    assert_eq!(quiet.outcome, Outcome::Pass, "{quiet:?}");
    assert!(
        quiet.breaches.is_empty() && quiet.tags.is_empty(),
        "{quiet:?}"
    );

    // Views of other players 1.8 s old fail the step; transforms 300 ms late alone do not.
    let stale = judged(|end| end.clients.staleness.merge(&times(2_000, 1_800.0)));
    assert_eq!(
        first_breach(&stale),
        (Outcome::Fail, "staleness"),
        "{stale:?}"
    );
    let late = judged(|end| end.clients.receipt = times(2_000, 300.0));
    assert_eq!(late.outcome, Outcome::Pass, "{late:?}");

    // The load generator was the limit: its updates went 80 ms late, or outboxes dropped while
    // it was 80 % busy.
    let lagging = judged(|end| end.clients.pacing_lag = times(3_000, 80.0));
    assert_eq!(
        first_breach(&lagging),
        (Outcome::Invalid, "pacing lag"),
        "{lagging:?}"
    );
    let slow_reader = judged(|end| {
        end.bench = BTreeMap::from([(9, task("tokio-runtime-worker", 82))]);
        end.metrics.as_mut().unwrap().worlds[0]
            .traffic
            .world
            .dropped = 10;
    });
    let check = "bench busy while outboxes drop";
    assert_eq!(
        first_breach(&slow_reader),
        (Outcome::Invalid, check),
        "{slow_reader:?}"
    );

    // One player a world has no one to see: no data, never a pass. 200 samples are thin.
    let alone = judged(|end| {
        end.clients.worlds = (0..16).map(|world| (world, (1, 2_500))).collect();
        end.clients.staleness = times(1_000, 4_000.0);
    });
    assert_eq!(alone.outcome, Outcome::NoData, "{alone:?}");
    assert_eq!(alone.no_data, ["staleness", "velocities"], "{alone:?}");
    let thin = judged(|end| {
        end.clients.staleness = times(1_000, 4_000.0);
        end.clients.staleness.merge(&times(200, 1_200.0));
    });
    assert_eq!(
        (thin.outcome, thin.tags.as_slice()),
        (Outcome::Pass, &["thin".to_owned()][..])
    );

    // Over the last 10 s, ticks waiting 2.5 s for the store thread stop the step at once.
    let (start, end) = clean();
    let limits = Limits::default();
    assert_eq!(
        judge::early_stop(&Summary::between(&start, &end), &limits),
        None
    );
    let mut backlog = end.clone();
    let store = &mut backlog.metrics.as_mut().unwrap().store;
    store.tick_wait.merge(&times(500, 2_500.0));
    let stop = judge::early_stop(&Summary::between(&start, &backlog), &limits);
    assert_eq!(
        stop.map(|breach| breach.check),
        Some("tick wait".to_owned())
    );

    // 5 GiB of memory available, or a process the OOM killer ended, abort the run.
    assert_eq!(judge::abort(&start, &end, &limits), None);
    let mut short = end.clone();
    short.machine.memory_available = 5 << 30;
    let why = judge::abort(&start, &short, &limits).unwrap_or_default();
    assert!(why.contains("memory available"), "{why}");
    let mut killed = end;
    killed.machine.oom_kills += 1;
    let why = judge::abort(&start, &killed, &limits).unwrap_or_default();
    assert!(why.contains("OOM killer"), "{why}");
}
