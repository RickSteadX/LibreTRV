//! A step's numbers and the rules that judge them. A [`Summary`] is
//! what a window measured: the difference of two of the sampler's snapshots, with the worst
//! gauges of its seconds. [`judge`] gives its outcome: pass, fail or no data, or, apart from
//! trvd's limit, invalid (the load generator was the limit) or contended (the machine was
//! busy). [`early_stop`] ends a step by its last 10 s, and [`abort`] ends the run to keep the
//! machine safe.

use std::cmp::Reverse;
use std::collections::BTreeMap;

use libretrv_admin::results::{Histogram, Metrics, StoreMetrics, WorldMetrics};
use serde::{Deserialize, Serialize};

use crate::probe::{Cgroup, Task};
use crate::sampler::{Clients, Snapshot};

/// The run ends with less memory available than [`Limits::abort_memory_mib`], with the system's
/// memory pressure, some avg10 in percent, over this, ...
const MAX_MEMORY_PRESSURE: f64 = 20.0;
/// ... with less disk free in the run's folder than [`Limits::abort_disk_mib`], with trvd's log
/// over this, ...
const MAX_LOG: u64 = 1 << 30;
/// ... or with trvd's `status` unanswered this long, in nanoseconds.
const MAX_SILENCE: u64 = 10_000_000_000;

/// What a window measured. Times are in nanoseconds, shares from 0 to 1, memory in bytes; a
/// count is the window's, a gauge its end's, or with "largest" or "least" the worst of its
/// seconds. Worlds go by name and tier, players by count: nothing names a player.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    /// When it ended and how long it lasted, on the sampler's clock.
    pub at: u64,
    pub wall_ns: u64,

    /// The players: those in game, those that failed in it, and the connections they lost.
    pub players: u64,
    pub failed: u64,
    pub disconnects: u64,
    /// How old each player's view of each other player of its world was every 200 ms, and the
    /// samples over 2.5 s.
    pub staleness: Histogram,
    pub silent: u64,
    /// Other players' transforms received, and the latency of those matched to their send: a
    /// diagnostic, never judged.
    pub transforms: u64,
    pub receipt: Histogram,
    /// Round trips of `Confirm` and the AS ping; how late updates went, and a 10 ms ticker on
    /// the players' runtime woke; the logins that got in.
    pub confirm: Histogram,
    pub as_ping: Histogram,
    pub pacing_lag: Histogram,
    pub ticker: Histogram,
    pub logins: Histogram,
    /// Updates sent; other players' `SetVelocity` received, and those their worlds' moving
    /// updates call for: one to each other player of the world.
    pub updates: u64,
    pub velocities: u64,
    pub expected_velocities: u64,
    /// Events the client dropped; hits, health and teleports of a player's own entity; mobs'
    /// transforms.
    pub events_dropped: u64,
    pub combat: u64,
    pub mob_moves: u64,
    /// Whether a tier world with players in it streams ground, and the columns held within
    /// reach of those in reach.
    pub streams: bool,
    pub coverage: Option<f64>,
    /// Received by all players: world frames and bytes, map-data bytes.
    pub world_frames: u64,
    pub world_bytes: u64,
    pub map_bytes: u64,

    /// trvd's own numbers, and the seconds whose `server.metrics` did not answer, whose last
    /// answer stood in. The store thread's busy share of its own clock (with world threads, the
    /// busiest one's), the time that is, and the 95th percentile of its seconds; whether one copy of its numbers was over 2 s old (an item
    /// held it); the most items waiting.
    pub metrics_missed: u64,
    pub store_busy: Option<f64>,
    pub store_busy_ns: u64,
    /// The busy time of every world thread together, which `store_time` adds up (the store
    /// thread's alone without world threads).
    #[serde(default)]
    pub threads_busy_ns: u64,
    pub store_busy_p95: Option<f64>,
    pub store_stuck: bool,
    pub queue_max: u64,
    /// Movement ticks run and how long each waited for the thread; how late thinks started,
    /// and those a period late; ticks and relays dropped at the connections' gates.
    pub ticks: u64,
    pub tick_wait: Histogram,
    pub think_late: Histogram,
    pub think_overruns: u64,
    pub ticks_dropped: u64,
    pub relays_dropped: u64,
    /// Where the store thread's time went: ticks, thinks and their phases, flushes, and the 8
    /// jobs by label that took the most.
    pub store_time: BTreeMap<String, u64>,
    /// Frames handed to the players' outboxes, waiting ones replaced, lossy ones dropped,
    /// connections closed for falling behind, streaming held back; movement relays; the time
    /// making new columns took; mobs awake.
    pub frames: u64,
    pub replaced: u64,
    pub dropped: u64,
    pub closed: u64,
    pub held_back: u64,
    pub relays: u64,
    pub made_ns: u64,
    pub mobs_awake: u64,
    /// The 95th percentile over the players of the frames in their world outbox, the largest;
    /// the mean map-data round trip.
    pub outbox_p95: u64,
    pub map_ping_ns: Option<u64>,
    pub worlds: Vec<WorldRow>,
    /// Round trips of `world.list`, a store job, those that did not answer, and of `status`,
    /// which is none; how long `status` went unanswered, the largest.
    pub store_probe: Histogram,
    pub store_probe_failed: u64,
    pub control_probe: Histogram,
    pub status_silent: u64,

    /// trvd from outside: there at every second; cores of its store thread, of the others
    /// (tokio's), the busiest of those, all, and its cgroup's; its threads' wait to run over
    /// their run time; their context switches, and those forced.
    pub trvd_alive: bool,
    pub store_cpu: f64,
    pub tokio_cpu: f64,
    pub busiest_cpu: f64,
    /// Cores of its world threads, of the busiest of them, and of its ground threads.
    #[serde(default)]
    pub world_cpu: f64,
    #[serde(default)]
    pub busiest_world_cpu: f64,
    #[serde(default)]
    pub ground_cpu: f64,
    pub trvd_cpu: f64,
    pub cgroup_cpu: Option<f64>,
    pub trvd_wait: Option<f64>,
    pub switches: u64,
    pub forced_switches: u64,
    /// Its cgroup: memory.current, the largest, and memory.peak since the column's start; anon,
    /// file and sock; times over MemoryHigh; periods throttled and the microseconds; cpu.pressure
    /// and memory.pressure some avg10 in percent, the largest; its tasks, the most.
    pub memory_max: u64,
    pub memory_peak: u64,
    pub anon: u64,
    pub file: u64,
    pub sock: u64,
    pub high: u64,
    pub trvd_throttled: Option<f64>,
    pub trvd_throttled_us: u64,
    pub trvd_pressure: f64,
    pub trvd_memory_pressure: f64,
    pub pids: u64,
    /// Its process: resident memory and the anonymous part, threads, open files, bytes written;
    /// the database's and log's sizes; log lines of a panic, a client that stopped reading, and
    /// of inputs dropped.
    pub rss: u64,
    pub rss_anon: u64,
    pub threads: u64,
    pub files: u64,
    pub written: u64,
    pub database: u64,
    pub log_bytes: u64,
    pub panics: u64,
    pub stopped_reading: u64,
    pub drop_lines: u64,

    /// The bench: cores, their share of its CPUs, its scope's periods throttled.
    pub bench_cpu: f64,
    pub bench_busy: Option<f64>,
    pub bench_throttled: Option<f64>,

    /// The machine: memory available, the least; pressure some avg10 and avg60 in percent, the
    /// largest; its CPUs' busy share; the load, the largest; TCP segments sent again and
    /// connections a listen queue dropped; the game and other trvds running.
    pub memory_available: u64,
    pub cpu_pressure: f64,
    pub memory_pressure: f64,
    pub io_pressure: f64,
    pub cpu_pressure_60: f64,
    pub memory_pressure_60: f64,
    pub io_pressure_60: f64,
    pub machine_busy: Option<f64>,
    pub load: f64,
    pub retransmits: u64,
    pub listen_drops: u64,
    pub neighbours: u64,
}

/// One world in a [`Summary`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldRow {
    /// Its name, and the tier of a tier world.
    pub name: String,
    pub tier: Option<u8>,
    /// Players and mobs awake at the end.
    pub players: u64,
    pub mobs_awake: u64,
    /// Its ticks and their time, movement relays, columns streamed, and columns made and their
    /// time.
    pub ticks: u64,
    pub tick_ns: u64,
    pub relays: u64,
    pub columns: u64,
    pub columns_made: u64,
    pub made_ns: u64,
}

impl Summary {
    /// What happened from the snapshot `a` to the later `b`, with `b`'s gauges.
    pub fn between(a: &Snapshot, b: &Snapshot) -> Self {
        let (was, now) = (&a.clients, &b.clients);
        let count = |of: fn(&Clients) -> u64| of(now).saturating_sub(of(was));
        let times = |of: fn(&Clients) -> &Histogram| of(now).since(of(was));
        let snap = |of: fn(&Snapshot) -> u64| of(b).saturating_sub(of(a));
        let expected_velocities = now.worlds.iter().map(|(world, &(players, moving))| {
            let before = was.worlds.get(world).map_or(0, |&(_, moving)| moving);
            moving.saturating_sub(before) * players.saturating_sub(1)
        });
        let in_reach = count(|c| c.in_reach);
        let (process, machine) = (b.process.unwrap_or_default(), b.machine);
        let trvd = b.trvd_cgroup.unwrap_or_default();
        let mut summary = Self {
            at: b.at,
            wall_ns: b.at.saturating_sub(a.at),
            players: now.in_game,
            failed: count(|c| c.failed),
            disconnects: count(|c| c.disconnects),
            staleness: times(|c| &c.staleness),
            silent: count(|c| c.silent),
            transforms: count(|c| c.transforms),
            receipt: times(|c| &c.receipt),
            confirm: times(|c| &c.confirm),
            as_ping: times(|c| &c.as_ping),
            pacing_lag: times(|c| &c.pacing_lag),
            ticker: times(|c| &c.ticker),
            logins: times(|c| &c.logins),
            updates: count(|c| c.updates),
            velocities: count(|c| c.velocities),
            expected_velocities: expected_velocities.sum(),
            events_dropped: count(|c| c.events_dropped),
            combat: count(|c| c.combat),
            mob_moves: count(|c| c.mob_moves),
            coverage: (in_reach > 0).then(|| count(|c| c.held) as f64 / in_reach as f64),
            world_frames: count(|c| c.world_frames),
            world_bytes: count(|c| c.world_bytes),
            map_bytes: count(|c| c.map_bytes),
            metrics_missed: snap(|s| s.metrics_missed),
            store_probe: b.store_probe.since(&a.store_probe),
            store_probe_failed: snap(|s| s.store_probe_failed),
            control_probe: b.control_probe.since(&a.control_probe),
            status_silent: b.status_silent,
            trvd_alive: b.process.is_some(),
            cgroup_cpu: (a.trvd_cgroup.zip(b.trvd_cgroup)).map(|(was, now)| {
                let used = now.usage_us.saturating_sub(was.usage_us);
                used as f64 * 1e3 / b.at.saturating_sub(a.at).max(1) as f64
            }),
            memory_max: trvd.memory,
            memory_peak: trvd.peak,
            anon: trvd.anon,
            file: trvd.file,
            sock: trvd.sock,
            high: snap(|s| s.trvd_cgroup.map_or(0, |c| c.high)),
            trvd_throttled: throttled(a.trvd_cgroup, b.trvd_cgroup),
            trvd_throttled_us: snap(|s| s.trvd_cgroup.map_or(0, |c| c.throttled_us)),
            trvd_pressure: trvd.cpu_pressure,
            trvd_memory_pressure: trvd.memory_pressure,
            pids: trvd.pids,
            rss: process.rss,
            rss_anon: process.rss_anon,
            threads: process.threads,
            files: b.files,
            written: snap(|s| s.process.map_or(0, |p| p.written)),
            database: b.database,
            log_bytes: b.log.bytes,
            panics: snap(|s| s.log.panics),
            stopped_reading: snap(|s| s.log.stopped_reading),
            drop_lines: snap(|s| {
                let log = s.log;
                log.movements_dropped + log.relays_dropped + log.inputs_dropped
            }),
            bench_throttled: throttled(a.bench_cgroup, b.bench_cgroup),
            memory_available: machine.memory_available,
            cpu_pressure: machine.cpu_pressure,
            memory_pressure: machine.memory_pressure,
            io_pressure: machine.io_pressure,
            cpu_pressure_60: machine.cpu_pressure_60,
            memory_pressure_60: machine.memory_pressure_60,
            io_pressure_60: machine.io_pressure_60,
            machine_busy: share(snap(|s| s.machine.busy), snap(|s| s.machine.total)),
            load: machine.load,
            retransmits: snap(|s| s.machine.retransmits),
            listen_drops: snap(|s| s.machine.listen_drops),
            neighbours: b.neighbours,
            ..Self::default()
        };
        if let (Some(was), Some(now)) = (&a.metrics, &b.metrics) {
            summary.add_store(was, now);
        }
        summary.add_threads(a, b);
        summary
    }

    /// The window from `a` to the later `b`, its gauges the worst of `seconds`, the one-second
    /// summaries that ended in it.
    pub fn over<'a>(
        a: &Snapshot,
        b: &Snapshot,
        seconds: impl IntoIterator<Item = &'a Self>,
    ) -> Self {
        let mut window = Self::between(a, b);
        let mut busy = Vec::new();
        for second in seconds {
            busy.extend(second.store_busy);
            window.store_stuck |= second.store_stuck;
            window.trvd_alive &= second.trvd_alive;
            window.memory_available = window.memory_available.min(second.memory_available);
            for (worst, theirs) in [
                (&mut window.queue_max, second.queue_max),
                (&mut window.outbox_p95, second.outbox_p95),
                (&mut window.status_silent, second.status_silent),
                (&mut window.memory_max, second.memory_max),
                (&mut window.pids, second.pids),
                (&mut window.files, second.files),
                (&mut window.neighbours, second.neighbours),
            ] {
                *worst = (*worst).max(theirs);
            }
            for (worst, theirs) in [
                (&mut window.trvd_pressure, second.trvd_pressure),
                (
                    &mut window.trvd_memory_pressure,
                    second.trvd_memory_pressure,
                ),
                (&mut window.cpu_pressure, second.cpu_pressure),
                (&mut window.memory_pressure, second.memory_pressure),
                (&mut window.io_pressure, second.io_pressure),
                (&mut window.cpu_pressure_60, second.cpu_pressure_60),
                (&mut window.memory_pressure_60, second.memory_pressure_60),
                (&mut window.io_pressure_60, second.io_pressure_60),
                (&mut window.load, second.load),
            ] {
                *worst = worst.max(theirs);
            }
        }
        busy.sort_by(f64::total_cmp);
        window.store_busy_p95 = p95(&busy).or(window.store_busy);
        window
    }

    /// trvd's own numbers from `was` to `now`: the store thread's, or with world threads (trvd
    /// runs each world on a thread of its own when its store is a file) theirs, the busiest
    /// one's busy share, their ticks, waits and times added up.
    fn add_store(&mut self, was: &Metrics, now: &Metrics) {
        let pairs: Vec<(&StoreMetrics, &StoreMetrics)> = if now.threads.is_empty() {
            vec![(&was.store, &now.store)]
        } else {
            (now.threads.iter())
                .filter_map(|thread| {
                    let earlier = was.threads.iter().find(|was| was.worlds == thread.worlds);
                    earlier.map(|earlier| (&earlier.thread, &thread.thread))
                })
                .collect()
        };
        self.store_busy = None;
        self.store_stuck = now.store.age_ms > 2_000;
        self.queue_max = now.store.queue_max;
        self.ticks_dropped = (now.store.ticks_dropped).saturating_sub(was.store.ticks_dropped);
        self.relays_dropped = (now.store.relays_dropped).saturating_sub(was.store.relays_dropped);
        let (mut tick_wait, mut think_late) = (Histogram::default(), Histogram::default());
        let mut times: BTreeMap<String, u64> = BTreeMap::new();
        let mut jobs: BTreeMap<String, u64> = BTreeMap::new();
        self.threads_busy_ns = 0;
        for (before, after) in pairs {
            let span = after.at_ns.saturating_sub(before.at_ns);
            let busy = after.busy_ns().saturating_sub(before.busy_ns());
            self.threads_busy_ns += busy;
            let share = (span > 0).then(|| busy as f64 / span as f64);
            if share > self.store_busy {
                (self.store_busy, self.store_busy_ns) = (share, busy);
            }
            self.store_stuck |= after.age_ms > 2_000;
            self.queue_max = self.queue_max.max(after.queue_max);
            self.ticks += after.tick.count.saturating_sub(before.tick.count);
            tick_wait.merge(&after.tick_wait.since(&before.tick_wait));
            think_late.merge(&after.think_late.since(&before.think_late));
            self.think_overruns += after.think_overruns.saturating_sub(before.think_overruns);
            for ((kind, now), (_, was)) in kinds(after).into_iter().zip(kinds(before)) {
                *times.entry(kind.to_owned()).or_default() += now.saturating_sub(was);
            }
            for (label, time) in &after.jobs {
                let was = before.jobs.get(label).map_or(0, |time| time.sum);
                *jobs.entry(label.clone()).or_default() += time.sum.saturating_sub(was);
            }
        }
        self.store_busy_p95 = self.store_busy;
        (self.tick_wait, self.think_late) = (tick_wait, think_late);
        let mut jobs: Vec<(String, u64)> = jobs.into_iter().collect();
        jobs.sort_by_key(|&(_, time)| Reverse(time));
        jobs.truncate(8);
        self.store_time = times.into_iter().chain(jobs).collect();
        for world in &now.worlds {
            let earlier = was.worlds.iter().find(|earlier| earlier.name == world.name);
            let count =
                |of: fn(&WorldMetrics) -> u64| of(world).saturating_sub(earlier.map_or(0, of));
            self.frames += count(|w| w.traffic.world.frames + w.traffic.map.frames);
            self.replaced += count(|w| w.traffic.world.replaced + w.traffic.map.replaced);
            self.dropped += count(|w| w.traffic.world.dropped + w.traffic.map.dropped);
            self.closed += count(|w| w.traffic.world.closed + w.traffic.map.closed);
            self.held_back += count(|w| w.traffic.held_back);
            let row = WorldRow {
                name: world.name.clone(),
                tier: world.tier,
                players: world.players,
                mobs_awake: world.mobs_awake,
                ticks: count(|w| w.ticks),
                tick_ns: count(|w| w.tick_ns),
                relays: count(|w| w.traffic.relays),
                columns: count(|w| w.traffic.columns),
                columns_made: count(|w| w.columns_made),
                made_ns: count(|w| w.made_ns),
            };
            self.relays += row.relays;
            self.made_ns += row.made_ns;
            self.mobs_awake += row.mobs_awake;
            self.streams |= row.tier.is_some() && row.players > 0;
            self.worlds.push(row);
        }
        let outboxes = now.worlds.iter().flat_map(|world| &world.outboxes);
        let mut frames: Vec<u64> = outboxes.map(|outbox| outbox.world.frames).collect();
        frames.sort_unstable();
        self.outbox_p95 = p95(&frames).unwrap_or(0);
        let echoes = now.map_echoes.saturating_sub(was.map_echoes);
        let trips = now.map_round_trip_ns.saturating_sub(was.map_round_trip_ns);
        self.map_ping_ns = (echoes > 0).then(|| trips / echoes);
    }

    /// trvd's and the bench's threads from `a` to `b`, by schedstat.
    fn add_threads(&mut self, a: &Snapshot, b: &Snapshot) {
        let wall = self.wall_ns.max(1) as f64;
        let (mut store, mut tokio, mut busiest, mut all, mut wait) = (0, 0, 0, 0, 0);
        let (mut worlds, mut busiest_world, mut ground) = (0, 0, 0);
        for (tid, task) in &b.trvd {
            let (run, waited, switches, forced) = since(task, a.trvd.get(tid));
            match task.name.as_str() {
                "trvd-store" => store += run,
                "trvd" => (tokio, busiest) = (tokio + run, busiest.max(run)),
                name if name.starts_with("trvd-world-") => {
                    (worlds, busiest_world) = (worlds + run, busiest_world.max(run));
                }
                name if name.starts_with("trvd-ground-") => ground += run,
                _ => {}
            }
            all += run;
            wait += waited;
            self.switches += switches;
            self.forced_switches += forced;
        }
        [
            self.store_cpu,
            self.tokio_cpu,
            self.busiest_cpu,
            self.trvd_cpu,
        ] = [store, tokio, busiest, all].map(|run| run as f64 / wall);
        [self.world_cpu, self.busiest_world_cpu, self.ground_cpu] =
            [worlds, busiest_world, ground].map(|run| run as f64 / wall);
        self.trvd_wait = share(wait, all);
        let bench = b
            .bench
            .iter()
            .map(|(tid, task)| since(task, a.bench.get(tid)).0);
        self.bench_cpu = bench.sum::<u64>() as f64 / wall;
        self.bench_busy = (b.bench_cpus > 0).then(|| self.bench_cpu / b.bench_cpus as f64);
    }
}

/// Where a thread's time went, by kind: ticks, thinks and their phases, flushes.
fn kinds(store: &StoreMetrics) -> [(&'static str, u64); 7] {
    let phases = &store.think_phases;
    [
        ("ticks", store.tick.sum),
        ("thinks", store.think.sum),
        ("think: inbox", phases.inbox.sum),
        ("think: worlds", phases.worlds.sum),
        ("think: route", phases.route.sum),
        ("think: flush", phases.flush.sum),
        ("flushes", store.flush.sum),
    ]
}

/// The run, wait, switches and forced switches of `task` since `earlier`, the same thread's
/// earlier reading if its id was not taken again.
fn since(task: &Task, earlier: Option<&Task>) -> (u64, u64, u64, u64) {
    let earlier = earlier.filter(|earlier| earlier.name == task.name);
    let count = |of: fn(&Task) -> u64| of(task).saturating_sub(earlier.map_or(0, of));
    let (run, wait) = (count(|t| t.run), count(|t| t.wait));
    (run, wait, count(|t| t.switches), count(|t| t.forced))
}

/// The share of a cgroup's periods throttled from `a` to `b`.
fn throttled(a: Option<Cgroup>, b: Option<Cgroup>) -> Option<f64> {
    let (a, b) = (a?, b?);
    let throttled = b.throttled.saturating_sub(a.throttled);
    share(throttled, b.periods.saturating_sub(a.periods))
}

/// `part` of `whole`, from 0 to 1; none of nothing.
fn share(part: u64, whole: u64) -> Option<f64> {
    (whole > 0).then(|| part as f64 / whole as f64)
}

/// The 95th percentile of the sorted `values`.
fn p95<T: Copy>(values: &[T]) -> Option<T> {
    let rank = (values.len() * 95).div_ceil(100);
    rank.checked_sub(1).map(|at| values[at])
}

/// A step's limits, each a flag of `trv-bench run`: times in milliseconds, shares in percent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    /// To pass: staleness p99, `SetVelocity` received of those called for (at least),
    /// `Confirm` p99, trvd's tick wait p99 and think lateness p99, ...
    pub staleness_ms: f64,
    pub velocities_pct: f64,
    pub confirm_ms: f64,
    pub tick_wait_ms: f64,
    pub think_late_ms: f64,
    /// ... ticks dropped at the gate of the updates sent, lossy drops of the frames handed to
    /// outboxes, streaming coverage (at least), the store thread's busy share and its seconds'
    /// p95, and memory.current's largest of trvd's MemoryMax (in bytes).
    pub ticks_dropped_pct: f64,
    pub lossy_drops_pct: f64,
    pub coverage_pct: f64,
    pub store_busy_pct: f64,
    pub store_busy_p95_pct: f64,
    pub memory_pct: f64,
    pub memory_max: u64,
    /// Invalid: pacing lag p99; the bench's CPUs busy, or its periods throttled; its CPUs busy
    /// while outboxes drop or replace.
    pub pacing_lag_ms: f64,
    pub bench_busy_pct: f64,
    pub bench_throttled_pct: f64,
    pub bench_busy_outbox_pct: f64,
    /// Contended: trvd's threads' wait to run of their run time, trvd's cpu.pressure, the
    /// system's.
    pub trvd_wait_pct: f64,
    pub trvd_pressure_pct: f64,
    pub system_pressure_pct: f64,
    /// A p99 from fewer samples is thin.
    pub thin: u64,
    /// An early stop over the last 10 s: staleness p99, tick wait p99, ticks dropped of the
    /// updates, disconnects of the players, memory.current of MemoryMax.
    pub early_staleness_ms: f64,
    pub early_tick_wait_ms: f64,
    pub early_ticks_dropped_pct: f64,
    pub early_disconnects_pct: f64,
    pub early_memory_pct: f64,
    /// The run ends with less memory available or disk free than these, in MiB ([`abort`]); a
    /// potato's split takes 256 and 1,024.
    #[serde(default = "abort_memory_mib")]
    pub abort_memory_mib: u64,
    #[serde(default = "abort_disk_mib")]
    pub abort_disk_mib: u64,
}

fn abort_memory_mib() -> u64 {
    6 << 10
}

fn abort_disk_mib() -> u64 {
    10 << 10
}

impl Limits {
    /// The limits of a run on `split`: a potato's guard less memory and disk, and its memory
    /// check is of the potato's trvd cap.
    pub fn of(split: crate::units::Split) -> Self {
        let mut limits = Self::default();
        if split.potato() {
            limits.memory_max = crate::units::Caps::trvd(split).memory_gib.1 << 30;
            (limits.abort_memory_mib, limits.abort_disk_mib) = (256, 1 << 10);
        }
        limits
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            staleness_ms: 1_500.0,
            velocities_pct: 95.0,
            confirm_ms: 50.0,
            tick_wait_ms: 100.0,
            think_late_ms: 40.0,
            ticks_dropped_pct: 0.5,
            lossy_drops_pct: 1.0,
            coverage_pct: 95.0,
            store_busy_pct: 85.0,
            store_busy_p95_pct: 95.0,
            memory_pct: 90.0,
            memory_max: 5 << 30,
            pacing_lag_ms: 50.0,
            bench_busy_pct: 90.0,
            bench_throttled_pct: 5.0,
            bench_busy_outbox_pct: 70.0,
            trvd_wait_pct: 10.0,
            trvd_pressure_pct: 10.0,
            system_pressure_pct: 50.0,
            thin: 300,
            early_staleness_ms: 3_000.0,
            early_tick_wait_ms: 2_000.0,
            early_ticks_dropped_pct: 5.0,
            early_disconnects_pct: 5.0,
            early_memory_pct: 95.0,
            abort_memory_mib: abort_memory_mib(),
            abort_disk_mib: abort_disk_mib(),
        }
    }
}

/// How a step ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    /// Every check held.
    Pass,
    /// One of trvd's checks did not: trvd's limit.
    Fail,
    /// None failed, but one had no samples: no relay pairs, or no streaming in a tier world.
    NoData,
    /// The load generator was the limit, never trvd's.
    Invalid,
    /// The machine was busy, never trvd's limit.
    Contended,
}

/// A check that did not hold: what was measured against its limit, as [`Limits`] counts them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Breach {
    pub check: String,
    pub value: f64,
    pub limit: f64,
}

/// A step's judgement.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Judgement {
    pub outcome: Outcome,
    /// Why, the one that decides first: the bench's, then the machine's, then trvd's checks.
    pub breaches: Vec<Breach>,
    /// trvd's checks that had no samples.
    pub no_data: Vec<String>,
    /// `thin` (a p99 from fewer than [`Limits::thin`] samples), `store-stuck`.
    pub tags: Vec<String>,
}

/// The checks of one kind as they are made.
struct Checks {
    thin_below: u64,
    thin: bool,
    breaches: Vec<Breach>,
    no_data: Vec<String>,
}

impl Checks {
    fn new(thin_below: u64) -> Self {
        Self {
            thin_below,
            thin: false,
            breaches: Vec::new(),
            no_data: Vec::new(),
        }
    }

    /// `check` holds while `value` is at most `limit`; none is no data.
    fn at_most(&mut self, check: &str, value: Option<f64>, limit: f64) {
        self.compare(check, value, limit, |value, limit| value <= limit);
    }

    fn at_least(&mut self, check: &str, value: Option<f64>, limit: f64) {
        self.compare(check, value, limit, |value, limit| value >= limit);
    }

    fn compare(
        &mut self,
        check: &str,
        value: Option<f64>,
        limit: f64,
        holds: fn(f64, f64) -> bool,
    ) {
        match value {
            None => self.no_data.push(check.to_owned()),
            Some(value) if !holds(value, limit) => self.breaches.push(Breach {
                check: check.to_owned(),
                value,
                limit,
            }),
            Some(_) => {}
        }
    }

    /// `check` holds while the p99 of `times` is at most `limit` milliseconds.
    fn p99(&mut self, check: &str, times: &Histogram, limit: f64) {
        self.thin |= times.count > 0 && times.count < self.thin_below;
        let p99 = times.percentile(99.0).map(|time| time as f64 / 1e6);
        self.at_most(check, p99, limit);
    }
}

/// `share` in percent.
fn pct(share: f64) -> f64 {
    share * 100.0
}

/// `part` of `whole` in percent; none of nothing.
fn percent(part: u64, whole: u64) -> Option<f64> {
    share(part, whole).map(pct)
}

/// The outcome of the step that measured `step`, by the limits `limits`.
pub fn judge(step: &Summary, limits: &Limits) -> Judgement {
    let mut checks = Checks::new(limits.thin);
    let lost = (step.failed + step.disconnects) as f64;
    checks.at_most("trvd", Some(f64::from(u8::from(!step.trvd_alive))), 0.0);
    checks.at_most("sessions", Some(lost), 0.0);
    checks.at_most(
        "log",
        Some((step.panics + step.stopped_reading) as f64),
        0.0,
    );
    checks.p99("staleness", &step.staleness, limits.staleness_ms);
    let velocities = percent(step.velocities, step.expected_velocities);
    checks.at_least("velocities", velocities, limits.velocities_pct);
    checks.p99("confirm", &step.confirm, limits.confirm_ms);
    checks.p99("tick wait", &step.tick_wait, limits.tick_wait_ms);
    checks.p99("think lateness", &step.think_late, limits.think_late_ms);
    let ticks_dropped = percent(step.ticks_dropped, step.updates);
    checks.at_most("ticks dropped", ticks_dropped, limits.ticks_dropped_pct);
    let lossy = percent(step.dropped, step.frames);
    checks.at_most("lossy drops", lossy, limits.lossy_drops_pct);
    if step.streams {
        let coverage = step.coverage.map(pct);
        checks.at_least("coverage", coverage, limits.coverage_pct);
    }
    checks.at_most(
        "store busy",
        step.store_busy.map(pct),
        limits.store_busy_pct,
    );
    let busy_p95 = step.store_busy_p95.map(pct);
    checks.at_most("store busy p95", busy_p95, limits.store_busy_p95_pct);
    // A trvd always holds memory: none read is no data.
    let memory = percent(step.memory_max, limits.memory_max).filter(|_| step.memory_max > 0);
    checks.at_most("memory", memory, limits.memory_pct);
    let (failed, no_data, thin) = (
        std::mem::take(&mut checks.breaches),
        std::mem::take(&mut checks.no_data),
        checks.thin,
    );

    // The load generator, then the machine; neither needs a sample to let a step pass, and
    // neither's samples make a step thin.
    checks.p99("pacing lag", &step.pacing_lag, limits.pacing_lag_ms);
    checks.at_most("events dropped", Some(step.events_dropped as f64), 0.0);
    let bench_busy = step.bench_busy.map(pct);
    checks.at_most("bench busy", bench_busy, limits.bench_busy_pct);
    let throttled = step.bench_throttled.map(pct);
    checks.at_most("bench throttled", throttled, limits.bench_throttled_pct);
    if step.dropped + step.replaced > 0 {
        let check = "bench busy while outboxes drop";
        checks.at_most(check, bench_busy, limits.bench_busy_outbox_pct);
    }
    let invalid = std::mem::take(&mut checks.breaches);
    checks.at_most("trvd waited", step.trvd_wait.map(pct), limits.trvd_wait_pct);
    let pressure = Some(step.trvd_pressure);
    checks.at_most("trvd pressure", pressure, limits.trvd_pressure_pct);
    let system = Some(step.cpu_pressure);
    checks.at_most("system pressure", system, limits.system_pressure_pct);
    let contended = std::mem::take(&mut checks.breaches);

    let deciding = [
        (&invalid, Outcome::Invalid),
        (&contended, Outcome::Contended),
        (&failed, Outcome::Fail),
    ];
    let deciding = deciding
        .into_iter()
        .find(|(breaches, _)| !breaches.is_empty());
    let unproven = if no_data.is_empty() {
        Outcome::Pass
    } else {
        Outcome::NoData
    };
    let outcome = deciding.map_or(unproven, |(_, outcome)| outcome);
    let tags = [(thin, "thin"), (step.store_stuck, "store-stuck")];
    Judgement {
        outcome,
        breaches: [invalid, contended, failed].concat(),
        no_data,
        tags: tags
            .iter()
            .filter(|(on, _)| *on)
            .map(|(_, tag)| (*tag).to_owned())
            .collect(),
    }
}

/// Why a step must end at once by `last`, its last 10 s: a limit far past its pass limit.
pub fn early_stop(last: &Summary, limits: &Limits) -> Option<Breach> {
    let mut checks = Checks::new(0);
    checks.p99("staleness", &last.staleness, limits.early_staleness_ms);
    checks.p99("tick wait", &last.tick_wait, limits.early_tick_wait_ms);
    let dropped = percent(last.ticks_dropped, last.updates);
    checks.at_most("ticks dropped", dropped, limits.early_ticks_dropped_pct);
    let lost = percent(last.disconnects, last.players + last.failed);
    checks.at_most("disconnects", lost, limits.early_disconnects_pct);
    let memory = percent(last.memory_max, limits.memory_max);
    checks.at_most("memory", memory, limits.early_memory_pct);
    checks.breaches.into_iter().next()
}

/// Why the run must end now to keep the machine safe, by the sampler's `first` snapshot and its
/// newest, `now`, within `limits`; none while it may go on. The time cap and Ctrl-C are the
/// driver's.
pub fn abort(first: &Snapshot, now: &Snapshot, limits: &Limits) -> Option<String> {
    let machine = now.machine;
    let kills = |snapshot: &Snapshot| {
        let cgroups = [snapshot.trvd_cgroup, snapshot.bench_cgroup];
        let cgroups = cgroups.iter().flatten().map(|cgroup| cgroup.oom_kills);
        snapshot.machine.oom_kills + cgroups.sum::<u64>()
    };
    let mib = |bytes: u64| bytes >> 20;
    let (min_memory, min_disk) = (limits.abort_memory_mib, limits.abort_disk_mib);
    let reasons = [
        (mib(machine.memory_available) < min_memory).then(|| {
            let available = mib(machine.memory_available);
            format!("{available} MiB of memory available, under {min_memory}")
        }),
        (machine.memory_pressure > MAX_MEMORY_PRESSURE).then(|| {
            let pressure = machine.memory_pressure;
            format!("memory pressure {pressure:.1} %, over {MAX_MEMORY_PRESSURE}")
        }),
        (kills(now) > kills(first)).then(|| "the OOM killer ended a process".to_owned()),
        (mib(now.disk_free) < min_disk).then(|| {
            let free = mib(now.disk_free);
            format!("{free} MiB free in the run's folder, under {min_disk}")
        }),
        (now.log.bytes > MAX_LOG).then(|| "trvd's log is over 1 GiB".to_owned()),
        now.process.is_none().then(|| "trvd exited".to_owned()),
        (now.status_silent > MAX_SILENCE).then(|| "trvd's status went 10 s unanswered".to_owned()),
    ];
    reasons.into_iter().flatten().next()
}
