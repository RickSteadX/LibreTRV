//! The sampler: every second, on a thread of its own with a small runtime of its own for the
//! admin socket (the players' runtime is saturated exactly when it is the limit), it reads
//! troved's `status` and `server.metrics`, troved's process, threads, cgroup and log, the
//! bench's threads and scope, the machine and the players' numbers into a [`Snapshot`]. It keeps
//! each second's [`Summary`], appended to samples.jsonl as it comes, the run's abort and the
//! step's early stop. Every 5 s, on a second thread so that the first one's reading does not
//! slow it, it also times `world.list`, a job of the store thread, against `status`, which is
//! none: the store's lag.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use serde::de::{DeserializeOwned, IgnoredAny};
use tokio::time::{Instant, sleep_until, timeout};
use trove_admin::results::{Histogram, Metrics};
use trove_admin::{AdminClient, Request};

use crate::judge::{self, Breach, Limits, Summary};
use crate::probe::{self, Cgroup, Log, LogCounts, Machine, Process, Task};
use crate::swarm::{Reader, Reading, State, lock, nanos, next_due};

/// How often the sampler reads, and the store probe goes.
const PERIOD: Duration = Duration::from_secs(1);
const PROBE_PERIOD: Duration = Duration::from_secs(5);
/// How long an admin call may take before its connection is given up; the store probe's may
/// take longer, a slow answer being what it measures.
const CALL_TIMEOUT: Duration = Duration::from_secs(1);
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
/// The seconds an early stop looks back over.
const LAST: usize = 10;

/// What the sampler watches.
#[derive(Debug, Clone)]
pub struct Watch {
    /// troved's main process.
    pub pid: u32,
    /// troved's unit's cgroup folder and the bench's scope's; none outside a unit.
    pub troved_cgroup: Option<PathBuf>,
    pub bench_cgroup: Option<PathBuf>,
    /// troved's admin socket, log and database.
    pub admin: PathBuf,
    pub log: Option<PathBuf>,
    pub database: PathBuf,
    /// The run's folder, whose disk must keep room, and the column's samples.jsonl, a line a
    /// second; none to keep the seconds in memory only.
    pub run: PathBuf,
    pub samples: Option<PathBuf>,
    /// The bench's logical CPUs.
    pub bench_cpus: usize,
}

/// The players' numbers merged, as a window of them needs them.
#[derive(Debug, Clone, Default)]
pub struct Clients {
    /// Players in game, and those that failed.
    pub in_game: u64,
    pub failed: u64,
    /// By world: its players in game, and the moving updates of all of its players.
    pub worlds: BTreeMap<usize, (u64, u64)>,
    pub updates: u64,
    pub velocities: u64,
    pub transforms: u64,
    pub silent: u64,
    pub disconnects: u64,
    pub events_dropped: u64,
    /// Hits, health and teleports of a player's own entity.
    pub combat: u64,
    pub mob_moves: u64,
    pub held: u64,
    pub in_reach: u64,
    /// Received: world frames and bytes, map-data bytes.
    pub world_frames: u64,
    pub world_bytes: u64,
    pub map_bytes: u64,
    pub staleness: Histogram,
    pub receipt: Histogram,
    pub confirm: Histogram,
    pub as_ping: Histogram,
    pub pacing_lag: Histogram,
    /// The login time of each player that got in.
    pub logins: Histogram,
    pub ticker: Histogram,
}

impl Clients {
    /// `reading`'s players merged.
    pub fn of(reading: &Reading) -> Self {
        let mut all = Self {
            ticker: reading.ticker.clone(),
            ..Self::default()
        };
        for player in &reading.players {
            let in_game = u64::from(matches!(player.state, State::InGame | State::Exploring));
            let world = all.worlds.entry(player.world).or_default();
            *world = (world.0 + in_game, world.1 + player.moving_updates);
            all.in_game += in_game;
            all.failed += u64::from(player.state == State::Failed);
            all.updates += player.updates;
            all.velocities += player.velocities;
            all.transforms += player.transforms;
            all.silent += player.silent;
            all.disconnects += player.disconnects;
            all.events_dropped += player.events_dropped;
            all.combat += player.damage + player.health + player.teleports;
            all.mob_moves += player.mob_moves;
            all.held += player.held;
            all.in_reach += player.in_reach;
            let traffic = player.traffic;
            all.world_frames += traffic.world.received.frames;
            all.world_bytes += traffic.world.received.bytes;
            all.map_bytes += traffic.mapdata.received.bytes;
            for (all, theirs) in [
                (&mut all.staleness, &player.staleness),
                (&mut all.receipt, &player.receipt),
                (&mut all.confirm, &player.confirm),
                (&mut all.as_ping, &player.as_ping),
                (&mut all.pacing_lag, &player.pacing_lag),
            ] {
                all.merge(theirs);
            }
            if let Some(login) = player.login {
                all.logins.record(login);
            }
        }
        all
    }
}

/// What the sampler read at one moment: counts since troved, a thread or the machine began,
/// and gauges.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    /// When, in nanoseconds on the sampler's clock.
    pub at: u64,
    /// troved's own numbers, the last that came: they count from troved's start and carry the
    /// time they were read, so a window over them stays exact; none before the first. The
    /// seconds whose `server.metrics` did not answer.
    pub metrics: Option<Metrics>,
    pub metrics_missed: u64,
    /// How long `status` had not answered, in nanoseconds.
    pub status_silent: u64,
    /// Round trips of `world.list` every 5 s, those that did not answer, and of `status` every
    /// second.
    pub store_probe: Histogram,
    pub store_probe_failed: u64,
    pub control_probe: Histogram,
    pub clients: Clients,
    /// troved's threads and the bench's, by thread id.
    pub troved: BTreeMap<u32, Task>,
    pub bench: BTreeMap<u32, Task>,
    /// troved's process, none once it is gone, and its open files, counted every 5 s.
    pub process: Option<Process>,
    pub files: u64,
    /// troved's unit's cgroup and the bench's scope; none outside a unit.
    pub troved_cgroup: Option<Cgroup>,
    pub bench_cgroup: Option<Cgroup>,
    pub machine: Machine,
    /// Bytes free in the run's folder, read every 30 s.
    pub disk_free: u64,
    /// troved's database with its write-ahead log, in bytes, and its log's lines.
    pub database: u64,
    pub log: LogCounts,
    /// The game and troveds other than the bench's running, counted every 30 s.
    pub neighbours: u64,
    /// The bench's logical CPUs.
    pub bench_cpus: usize,
}

/// The store probe's round trips, the probes that did not answer, and `status`'s round trips.
#[derive(Debug, Clone, Default)]
struct Probes {
    store: Histogram,
    store_failed: u64,
    control: Histogram,
}

#[derive(Default)]
struct Shared {
    running: AtomicBool,
    /// The last [`LAST`] + 1 snapshots, the newest last; taken before `seconds` where both are.
    recent: Mutex<VecDeque<Snapshot>>,
    seconds: Mutex<Vec<Summary>>,
    probes: Mutex<Probes>,
    abort: Mutex<Option<String>>,
    early: Mutex<Option<Breach>>,
}

/// The sampler of one troved.
pub struct Sampler {
    shared: Arc<Shared>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

impl Sampler {
    /// Starts sampling `watch` and the players `players` read, judging early stops by
    /// `limits`. troved's `status` must answer already: 10 s without an answer aborts.
    pub fn start(watch: Watch, players: Reader, limits: Limits) -> Result<Self> {
        let shared = Arc::new(Shared::default());
        shared.running.store(true, Relaxed);
        let mut sampler = Self {
            shared,
            threads: Vec::new(),
        };
        let socket = watch.admin.clone();
        sampler.spawn("bench-watch", async move |shared| {
            sample(&watch, &players, &limits, shared).await;
        })?;
        sampler.spawn("bench-probe", async move |shared| {
            probe_store(&socket, shared).await;
        })?;
        Ok(sampler)
    }

    /// Runs `work` on a thread `name` with a runtime of its own until it ends or the sampler
    /// stops.
    fn spawn(
        &mut self,
        name: &str,
        work: impl AsyncFnOnce(&Shared) + Send + 'static,
    ) -> Result<()> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let shared = Arc::clone(&self.shared);
        let thread = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                runtime.block_on(async {
                    tokio::select! {
                        () = work(&shared) => {}
                        () = stopped(&shared) => {}
                    }
                });
            })?;
        self.threads.push(thread);
        Ok(())
    }

    /// The newest snapshot: where a window starts or ends.
    pub fn latest(&self) -> Option<Snapshot> {
        lock(&self.shared.recent).back().cloned()
    }

    /// The newest snapshot and the second that ended at it.
    pub fn last(&self) -> Option<(Snapshot, Summary)> {
        let recent = lock(&self.shared.recent);
        let seconds = lock(&self.shared.seconds);
        let second = seconds
            .last()
            .filter(|second| Some(second.at) == recent.back().map(|s| s.at));
        Some((recent.back()?.clone(), second?.clone()))
    }

    /// The window from the snapshot `a` to the later `b`, with the gauges of its seconds.
    pub fn window(&self, a: &Snapshot, b: &Snapshot) -> Summary {
        let seconds = lock(&self.shared.seconds);
        let inside = seconds
            .iter()
            .filter(|second| second.at > a.at && second.at <= b.at);
        Summary::over(a, b, inside)
    }

    /// The summaries of the last `n` seconds, the newest last.
    pub fn seconds(&self, n: usize) -> Vec<Summary> {
        let seconds = lock(&self.shared.seconds);
        seconds[seconds.len().saturating_sub(n)..].to_vec()
    }

    /// Why the run must end, once a reason came.
    pub fn abort(&self) -> Option<String> {
        lock(&self.shared.abort).clone()
    }

    /// The limit the last 10 s broke, if they broke one: the step must end.
    pub fn early_stop(&self) -> Option<Breach> {
        lock(&self.shared.early).clone()
    }

    /// Stops the threads; gives every second's summary.
    pub fn stop(mut self) -> Vec<Summary> {
        self.shared.running.store(false, Relaxed);
        for thread in std::mem::take(&mut self.threads) {
            let _ = thread.join();
        }
        std::mem::take(&mut lock(&self.shared.seconds))
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        self.shared.running.store(false, Relaxed);
    }
}

/// Every second until the sampler stops: a snapshot, the second's summary, the abort and the
/// early stop.
async fn sample(watch: &Watch, players: &Reader, limits: &Limits, shared: &Shared) {
    let (epoch, process) = (
        Instant::now(),
        PathBuf::from(format!("/proc/{}", watch.pid)),
    );
    let mut admin = None;
    let mut log = watch.log.as_deref().map(Log::new);
    let (mut answered, mut next) = (epoch, epoch);
    let (mut first, mut files, mut disk_free, mut neighbours) = (None, 0, 0, 0);
    let mut metrics_missed = 0;
    for second in 0u64.. {
        sleep_until(next).await;
        next = next_due(next, PERIOD, Instant::now());
        if !shared.running.load(Relaxed) {
            return;
        }
        let asked = Instant::now();
        let status = call::<IgnoredAny>(&mut admin, &watch.admin, &Request::Status, CALL_TIMEOUT);
        if status.await.is_some() {
            answered = Instant::now();
            lock(&shared.probes)
                .control
                .record_duration(answered - asked);
        }
        let request = &Request::ServerMetrics;
        let answer = call(&mut admin, &watch.admin, request, CALL_TIMEOUT).await;
        metrics_missed += u64::from(answer.is_none());
        let metrics = answer.or_else(|| lock(&shared.recent).back()?.metrics.clone());
        if second % 5 == 0 {
            files = probe::files(&process);
        }
        if second % 30 == 0 {
            disk_free = crate::preflight::disk_free(&watch.run).unwrap_or(0);
            // Not the bench's own troved, which runs in a unit of the bench's.
            let others = crate::preflight::neighbours().into_iter();
            let others = others.filter(|other| !other.cgroup.contains(crate::units::PREFIX));
            neighbours = others.count() as u64;
        }
        let probes = lock(&shared.probes).clone();
        let size = |path: &Path| std::fs::metadata(path).map_or(0, |file| file.len());
        let mut wal = watch.database.clone().into_os_string();
        wal.push("-wal");
        let snapshot = Snapshot {
            at: nanos(epoch.elapsed()),
            metrics,
            metrics_missed,
            status_silent: nanos(answered.elapsed()),
            store_probe: probes.store,
            store_probe_failed: probes.store_failed,
            control_probe: probes.control,
            clients: Clients::of(&players.reading()),
            troved: probe::tasks(&process),
            bench: probe::tasks(Path::new("/proc/self")),
            process: probe::process(&process),
            files,
            troved_cgroup: watch.troved_cgroup.as_deref().map(probe::cgroup),
            bench_cgroup: watch.bench_cgroup.as_deref().map(probe::cgroup),
            machine: probe::machine(),
            disk_free,
            database: size(&watch.database) + size(Path::new(&wal)),
            log: log.as_mut().map(Log::counts).unwrap_or_default(),
            neighbours,
            bench_cpus: watch.bench_cpus,
        };
        let baseline = first.get_or_insert_with(|| snapshot.clone());
        if let Some(reason) = judge::abort(baseline, &snapshot) {
            lock(&shared.abort).get_or_insert(reason);
        }
        let mut recent = lock(&shared.recent);
        let mut seconds = lock(&shared.seconds);
        if let Some(previous) = recent.back() {
            let second = Summary::between(previous, &snapshot);
            // A write that fails loses that line of the file only; the disk's room is an abort.
            if let Some(samples) = &watch.samples {
                let _ = crate::folder::append_line(samples, &second);
            }
            seconds.push(second);
        }
        recent.push_back(snapshot);
        if recent.len() > LAST + 1 {
            recent.pop_front();
        }
        let (Some(oldest), Some(newest)) = (recent.front(), recent.back()) else {
            continue;
        };
        let last = &seconds[seconds.len().saturating_sub(LAST)..];
        *lock(&shared.early) = judge::early_stop(&Summary::over(oldest, newest, last), limits);
    }
}

/// Every 5 s, `world.list`'s round trip: a job the store thread takes in its turn. One that
/// does not answer is counted apart.
async fn probe_store(socket: &Path, shared: &Shared) {
    let mut admin = None;
    let mut next = Instant::now();
    loop {
        sleep_until(next).await;
        next = next_due(next, PROBE_PERIOD, Instant::now());
        let asked = Instant::now();
        let answer: Option<IgnoredAny> =
            call(&mut admin, socket, &Request::WorldList, PROBE_TIMEOUT).await;
        let mut probes = lock(&shared.probes);
        match answer {
            Some(_) => probes.store.record_duration(asked.elapsed()),
            None => probes.store_failed += 1,
        }
    }
}

/// Ends once the sampler stops.
async fn stopped(shared: &Shared) {
    while shared.running.load(Relaxed) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// `request`'s answer on `admin`, connected to `socket` first if it is not; none when it did not
/// come within `limit`. A connection that failed or was given up is dropped, so that a late
/// answer never meets the next request.
async fn call<T: DeserializeOwned>(
    admin: &mut Option<AdminClient>,
    socket: &Path,
    request: &Request,
    limit: Duration,
) -> Option<T> {
    let answer = timeout(limit, async {
        let client = match admin {
            Some(client) => client,
            None => admin.insert(AdminClient::connect(socket).await.ok()?),
        };
        client.call_as(request).await.ok()
    });
    let answer = answer.await.ok().flatten();
    if answer.is_none() {
        *admin = None;
    }
    answer
}
