//! Telemetry: what troved records of the client calls it leaves unanswered, its potential issues
//! and what players use, for the owner's own troved (the owner, 2026-11-24). Nothing of it goes
//! on the wire, so the client sees no difference.
//!
//! Every count ends in one book, keyed by troved's own words and the game's names, never a
//! client string as such, an address, an account, a name or a value of a profile:
//! - rare events off the world thread go straight in under one short lock
//!   (`Telemetry::issue`, `Telemetry::refused`);
//! - a connection counts on its task and a world host on its thread, each into its own tally,
//!   merged every few seconds (`book::ConnTally`, `book::HostTally`);
//! - the process's warnings and panics are counted by callsite ([`layer`]), and the worlds' tick
//!   times, outboxes and dropped work are read from `server.metrics` once a minute (`serve`).
//!
//! The book is written every `flush_every` as one record into a daily file (`files`), read back
//! by `telemetry.report` and `telemetry.export` (`report`) with what is not yet written. The
//! calls the client can send and what it waits for are data/telemetry.yaml (`catalog`).

pub(crate) mod book;
pub(crate) mod catalog;
pub(crate) mod conn;
pub(crate) mod files;
pub mod layer;
pub(crate) mod lists;
pub(crate) mod report;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;
use time::OffsetDateTime;
use tokio::time::sleep;
use tracing::{debug, info, warn};
use trove_admin::results::{StoreMetrics, TelemetryExport, TelemetryReport, WorldTraffic};
use trove_admin::{AdminError, TelemetryExportParams, TelemetryReportParams, TelemetryWindow};

pub(crate) use conn::{CallKey, ConnTally, Outcome, Role};
pub use layer::{CallsiteLayer, install_panic_hook};

use self::book::{Delta, HostTally, MAX_KEYS, Minute, Sum};
use self::catalog::catalog;
use self::conn::ConnDelta;
use self::files::{Dir, Files, Record};
use self::layer::{ProcessTable, Site};
use crate::net::lock;
use crate::server::Shared;

/// The telemetry's limits (data/telemetry.yaml `thresholds:`, ours); a test may lower them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Thresholds {
    /// A think over this many milliseconds is slow.
    pub slow_think_ms: u64,
    /// A gap over this many milliseconds between a joined client's messages is a stall.
    pub stall_ms: u64,
    /// A world connection dropped with no logout within this many milliseconds is a crash
    /// suspect.
    pub crash_hold_ms: u64,
    /// A frame over this many bytes is big.
    pub big_frame_bytes: u64,
    /// Seconds between a connection's merges into the book.
    pub merge_every_s: u64,
    /// Seconds between readings of the worlds' numbers.
    pub sample_every_s: u64,
}

impl Default for Thresholds {
    fn default() -> Self {
        catalog().thresholds
    }
}

/// How the telemetry runs: `telemetry` of troved.yaml ([`crate::Config::telemetry_settings`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelemetrySettings {
    /// Off, nothing is counted and nothing written.
    pub enabled: bool,
    /// The files' directory; `None` keeps the last records in memory (a store in memory).
    pub dir: Option<PathBuf>,
    /// Time between writes.
    pub flush_every: Duration,
    /// Days a file is kept.
    pub keep_days: u32,
    /// The most bytes the files take together.
    pub max_bytes: u64,
    /// The limits of data/telemetry.yaml.
    pub thresholds: Thresholds,
}

impl Default for TelemetrySettings {
    /// On, in memory, with the defaults of troved.yaml.
    fn default() -> Self {
        Self {
            enabled: true,
            dir: None,
            flush_every: Duration::from_secs(600),
            keep_days: 30,
            max_bytes: 200 << 20,
            thresholds: Thresholds::default(),
        }
    }
}

impl TelemetrySettings {
    /// Telemetry off.
    #[must_use]
    pub fn off() -> Self {
        Self {
            enabled: false,
            ..Self::default()
        }
    }
}

/// What the book holds besides its counts.
#[derive(Debug, Default)]
struct Book {
    sum: Sum,
    /// Since when `sum` counts.
    from: Option<Minute>,
    /// The process table's counts as last taken.
    process_seen: HashMap<Site, u64>,
    /// Sessions that logged out, with when, for `crash_hold_ms` (in memory only).
    logged_out: HashMap<u64, Instant>,
    /// World connections the client dropped while in its world, held for `crash_hold_ms`: a
    /// logout of their session in that time clears them, else they are crash suspects.
    suspects: VecDeque<Suspect>,
    /// Sessions that changed worlds, with when, for [`CHANGE_KEPT`] (in memory only).
    changes: HashMap<u64, Instant>,
    /// The long lists' counts past their bound as last taken ([`lists`]).
    lists_over: [u64; lists::LISTS],
    /// The unanswered calls already logged, once per kind and process.
    logged: HashSet<String>,
}

/// A world connection the client dropped, in memory until it resolves: its session's random tag,
/// when, and its sample (kinds and milliseconds only, no tag).
#[derive(Debug)]
struct Suspect {
    tag: u64,
    at: Instant,
    sample: serde_json::Value,
}

/// Suspects held at once; past it the oldest is counted at once.
const SUSPECTS_MAX: usize = 64;
/// How long a session's world change is known to its next world connection.
const CHANGE_KEPT: Duration = Duration::from_secs(60);

impl Book {
    /// Counts the suspects held past `hold` as `crash_risk`/`crash_suspect`, with their samples.
    fn promote(&mut self, hold: Duration) {
        while let Some(suspect) = self.suspects.front()
            && (suspect.at.elapsed() > hold || self.suspects.len() > SUSPECTS_MAX)
        {
            let Some(suspect) = self.suspects.pop_front() else {
                break;
            };
            let now = Minute::now();
            self.sum.issue("crash_risk", "crash_suspect", 1, now, now);
            self.sum.add_sample("crash_suspects", suspect.sample);
        }
    }
}

/// The last readings of the worlds' numbers, for their differences.
#[derive(Debug, Default)]
struct Readings {
    threads: HashMap<String, StoreMetrics>,
    traffic: HashMap<String, WorldTraffic>,
    ticks_dropped: u64,
    relays_dropped: u64,
    pending_dropped: u64,
}

/// One server's telemetry ([`Shared`]); every method is a no-op when it is off.
#[derive(Debug)]
pub(crate) struct Telemetry {
    on: bool,
    settings: TelemetrySettings,
    /// A random tag drawn once per process run: the only run id the files hold.
    run: String,
    profile: Option<String>,
    files: Files,
    process: Arc<ProcessTable>,
    book: Mutex<Book>,
    readings: Mutex<Readings>,
}

impl Telemetry {
    /// Telemetry by `settings`, for protocol profile `profile`.
    pub(crate) fn new(settings: TelemetrySettings, profile: Option<String>) -> Arc<Self> {
        if !settings.enabled {
            return Arc::clone(Self::off());
        }
        let mut tag = [0u8; 8];
        if crate::token::fill_random(&mut tag).is_err() {
            warn!("telemetry: no random run tag; the run is tagged by its start time");
            tag = OffsetDateTime::now_utc()
                .unix_timestamp_nanos()
                .to_le_bytes()[..8]
                .try_into()
                .unwrap_or_default();
        }
        let files = match &settings.dir {
            Some(path) => Files::Dir(Dir {
                path: path.clone(),
                keep_days: settings.keep_days,
                max_bytes: settings.max_bytes,
            }),
            None => Files::Memory(Mutex::default()),
        };
        info!(
            every_s = settings.flush_every.as_secs(),
            keep_days = settings.keep_days,
            max_mb = settings.max_bytes >> 20,
            in_memory = settings.dir.is_none(),
            "telemetry on (telemetry.enabled): its own files, read with trovectl telemetry"
        );
        Arc::new(Self {
            on: true,
            run: tag.iter().map(|byte| format!("{byte:02x}")).collect(),
            profile,
            files,
            process: Arc::clone(layer::process()),
            book: Mutex::new(Book {
                from: Some(Minute::now()),
                ..Book::default()
            }),
            readings: Mutex::default(),
            settings,
        })
    }

    /// Telemetry off: every method a no-op.
    pub(crate) fn off() -> &'static Arc<Self> {
        static OFF: LazyLock<Arc<Telemetry>> = LazyLock::new(|| {
            Arc::new(Telemetry {
                on: false,
                settings: TelemetrySettings::off(),
                run: String::new(),
                profile: None,
                files: Files::Memory(Mutex::default()),
                process: Arc::default(),
                book: Mutex::default(),
                readings: Mutex::default(),
            })
        });
        &OFF
    }

    pub(crate) fn is_on(&self) -> bool {
        self.on
    }

    /// The limits it runs with.
    pub(crate) fn thresholds(&self) -> &Thresholds {
        &self.settings.thresholds
    }

    /// Counts one of issue `class`/`key`: a rare event off the world thread.
    pub(crate) fn issue(&self, class: &str, key: &str) {
        if self.on {
            let now = Minute::now();
            lock(&self.book).sum.issue(class, key, 1, now, now);
        }
    }

    /// Counts a refusal by its type and variant ([`book::refusal_key`]), classed by
    /// data/telemetry.yaml `refusals:`. Never on the world thread: the host counts its own
    /// ([`HostTally::refused`]).
    pub(crate) fn refused<T: std::fmt::Debug>(&self, refusal: &T) {
        if self.on {
            let key = book::refusal_key(refusal);
            self.issue(catalog().refusal_class(&key), &key);
        }
    }

    fn hold(&self) -> Duration {
        Duration::from_millis(self.settings.thresholds.crash_hold_ms)
    }

    /// Notes that session `tag` logged out, for the crash-suspect pairing (in memory only): a
    /// world connection of it dropped within `crash_hold_ms` before or after was a clean quit.
    pub(crate) fn logged_out(&self, tag: u64) {
        if self.on {
            let hold = self.hold();
            let mut book = lock(&self.book);
            book.logged_out
                .retain(|_, at| at.elapsed() <= hold.saturating_mul(2));
            book.logged_out.insert(tag, Instant::now());
            book.suspects.retain(|suspect| suspect.tag != tag);
            book.promote(hold);
        }
    }

    /// Session `tag`'s client dropped its world connection while in its world (`sample`, its
    /// flight): a clean quit if the session logged out within `crash_hold_ms`, else held that
    /// long for its logout, then a crash suspect. Order-free: the logout may come first or
    /// after.
    pub(crate) fn world_dropped(&self, tag: u64, mut sample: serde_json::Value) {
        if !self.on {
            return;
        }
        let hold = self.hold();
        let mut book = lock(&self.book);
        if book
            .logged_out
            .get(&tag)
            .is_some_and(|at| at.elapsed() <= hold)
        {
            return;
        }
        if let Some(at) = book
            .changes
            .get(&tag)
            .filter(|at| at.elapsed() <= CHANGE_KEPT)
        {
            let ms = u64::try_from(at.elapsed().as_millis()).unwrap_or(u64::MAX);
            sample["ms_since_change"] = ms.into();
        }
        book.suspects.push_back(Suspect {
            tag,
            at: Instant::now(),
            sample,
        });
        book.promote(hold);
    }

    /// Session `tag` changed worlds now: its next world connection's suspect says how long ago.
    pub(crate) fn changed(&self, tag: u64) {
        if self.on {
            let mut book = lock(&self.book);
            book.changes.retain(|_, at| at.elapsed() <= CHANGE_KEPT);
            book.changes.insert(tag, Instant::now());
        }
    }

    /// A new connection's tally; `None` when telemetry is off.
    pub(crate) fn conn_tally(self: &Arc<Self>, role: Role) -> Option<ConnTally> {
        let every = Duration::from_secs(self.settings.thresholds.merge_every_s);
        self.on
            .then(|| ConnTally::new(Arc::clone(self), role, every))
    }

    /// A world host's tally; `None` when telemetry is off.
    pub(crate) fn host_tally(&self) -> Option<HostTally> {
        self.on.then(HostTally::default)
    }

    /// Takes what a connection counted since its last merge into the book, and logs each call
    /// left unanswered the first time the process meets its kind (names and kinds only).
    pub(crate) fn merge_conn(&self, delta: ConnDelta) {
        if !self.on || delta.is_empty() {
            return;
        }
        let catalog = catalog();
        let (calls, replies, delta) = delta.rows(catalog);
        let mut first = Vec::new();
        {
            let mut book = lock(&self.book);
            let book = &mut *book;
            for row in &calls {
                if report::unanswered(row) {
                    let call = match row.f4 {
                        Some(f4) => format!("{} {} {} f4={f4}", row.role, row.kind, row.name),
                        None => format!("{} {} {}", row.role, row.kind, row.name),
                    };
                    if book.logged.len() < MAX_KEYS && book.logged.insert(call.clone()) {
                        let kinds = row.shapes.first().cloned().unwrap_or_default();
                        first.push((call, row.area.clone(), kinds));
                    }
                }
                book.sum.add_call(row);
            }
            for row in &replies {
                let call = format!("never {}", row.ask);
                if row.never > 0 && book.logged.len() < MAX_KEYS && book.logged.insert(call) {
                    first.push((
                        format!("{} (never answered)", row.ask),
                        String::new(),
                        String::new(),
                    ));
                }
                book.sum.add_reply(row);
            }
            book.sum.add_delta(delta, catalog);
            book.promote(self.hold());
        }
        for (call, area, kinds) in first {
            info!(
                %call,
                %area,
                %kinds,
                "telemetry: a client call troved leaves unanswered (logged once per kind)"
            );
        }
    }

    /// Takes what a world host counted since its last merge into the book.
    pub(crate) fn merge_host(&self, tally: &mut HostTally) {
        self.merge(std::mem::take(&mut tally.delta));
    }

    /// Adds `delta`, and counts the suspects whose hold ended.
    fn merge(&self, delta: Delta) {
        if self.on {
            let mut book = lock(&self.book);
            if !delta.is_empty() {
                book.sum.add_delta(delta, catalog());
            }
            book.promote(self.hold());
        }
    }

    /// Takes the process's new warnings, panics and long lists into the book, and counts the
    /// suspects whose hold ended.
    fn take_process(&self) {
        let sites = self.process.snapshot();
        let now = Minute::now();
        let mut book = lock(&self.book);
        let book = &mut *book;
        for (site, n) in sites {
            let seen = book.process_seen.entry(site.clone()).or_default();
            let new = n.saturating_sub(*seen);
            *seen = n;
            book.sum.issue(site.class, &site.key, new, now, now);
        }
        for (at, (list, longest, over)) in lists::take().into_iter().enumerate() {
            if longest > 0 {
                book.sum.add_usage(&trove_admin::results::UsageRow {
                    what: "long_list".to_owned(),
                    key: list.to_owned(),
                    world: None,
                    n: 0,
                    peak: longest,
                });
            }
            let new = over.saturating_sub(book.lists_over[at]);
            book.lists_over[at] = over;
            book.sum
                .issue("crash_risk", &format!("long_list/{list}"), new, now, now);
        }
        book.promote(self.hold());
    }

    /// A record's head: this run, the window and the build.
    fn head(&self, from: Minute, to: Minute) -> Record {
        Record {
            run: self.run.clone(),
            from: from.to_string(),
            to: to.to_string(),
            troved: env!("CARGO_PKG_VERSION").to_owned(),
            schema_set: catalog().schema_set.clone(),
            profile: self.profile.clone(),
            ..Record::default()
        }
    }

    /// Writes what the book counted since the last write as one record, off the async workers.
    pub(crate) async fn flush(self: &Arc<Self>) {
        if !self.on {
            return;
        }
        self.take_process();
        let now = OffsetDateTime::now_utc();
        let record = {
            let mut book = lock(&self.book);
            let to = Minute::at(now);
            let from = book.from.replace(to).unwrap_or(to);
            let sum = std::mem::take(&mut book.sum);
            Record::new(self.head(from, to), sum.rows())
        };
        let telemetry = Arc::clone(self);
        let written =
            tokio::task::spawn_blocking(move || telemetry.files.write(&record.line(), now.date()))
                .await;
        match written {
            Ok(Ok(())) => debug!("telemetry record written"),
            Ok(Err(error)) => warn!(%error, "telemetry: a record could not be written; it is lost"),
            Err(error) => warn!(%error, "telemetry: the write did not finish; its record is lost"),
        }
    }

    /// The report of `params`' window: its records, read off the async workers, and what the
    /// book holds that is not yet written.
    pub(crate) async fn report(
        self: &Arc<Self>,
        params: TelemetryReportParams,
    ) -> Result<TelemetryReport, AdminError> {
        let (sum, coverage, from, to) = self.window(params.window).await?;
        Ok(report::build(&sum, &coverage, params, from, to, catalog()))
    }

    /// The export of `params`' window: all of the report, times to the hour, runs numbered.
    pub(crate) async fn export(
        self: &Arc<Self>,
        params: TelemetryExportParams,
    ) -> Result<TelemetryExport, AdminError> {
        let (sum, coverage, from, to) = self.window(params.window).await?;
        let head = report::Head {
            troved: env!("CARGO_PKG_VERSION").to_owned(),
            commit: build_commit(option_env!("TROVED_COMMIT")),
            schema_set: catalog().schema_set.clone(),
            profile: self.profile.clone(),
        };
        let window = (from, to);
        Ok(report::export(
            &sum,
            &coverage,
            params.window,
            window,
            catalog(),
            head,
        ))
    }

    /// `window`'s records summed with what the book holds that is not yet written, what they
    /// cover, and the window's start (`None` for all) and end.
    async fn window(
        self: &Arc<Self>,
        window: TelemetryWindow,
    ) -> Result<(Sum, report::Coverage, Option<Minute>, Minute), AdminError> {
        if !self.on {
            return Err(AdminError::invalid_state(
                "telemetry is off (telemetry.enabled)",
            ));
        }
        self.take_process();
        let now = OffsetDateTime::now_utc();
        let from = window.seconds().map(|seconds| {
            let seconds = i64::try_from(seconds).unwrap_or(i64::MAX);
            Minute::at(now - time::Duration::seconds(seconds))
        });
        let telemetry = Arc::clone(self);
        let since = from.map(|from| from.to_string());
        let (records, skipped) =
            tokio::task::spawn_blocking(move || telemetry.files.read(since.as_deref()))
                .await
                .map_err(|error| AdminError::internal(format!("telemetry read: {error}")))?;
        let mut sum = Sum::default();
        let mut coverage = report::Coverage {
            skipped,
            ..report::Coverage::default()
        };
        for record in &records {
            sum.add_rows(&record.rows());
            let span = (record.from.as_str(), record.to.as_str());
            coverage.add(&record.run, span, &record.troved, record.profile.as_deref());
        }
        let to = Minute::at(now);
        {
            let book = lock(&self.book);
            sum.add(&book.sum);
            let since = book.from.unwrap_or(to).to_string();
            let span = (since.as_str(), &*to.to_string());
            let troved = env!("CARGO_PKG_VERSION");
            coverage.add_unwritten(&self.run, span, troved, self.profile.as_deref());
        }
        Ok((sum, coverage, from, to))
    }

    /// Reads the worlds' numbers and books their differences since the last reading: tick
    /// times, outbox drops and waits, the work connections did not queue and the unknown
    /// logins the pending list dropped.
    fn observe(
        &self,
        threads: Vec<(String, StoreMetrics)>,
        worlds: Vec<(String, WorldTraffic)>,
        dropped: (u64, u64, u64),
    ) {
        if !self.on {
            return;
        }
        let mut delta = Delta::default();
        let mut readings = lock(&self.readings);
        let mut seen = HashMap::new();
        for (key, now) in threads {
            let last = readings.threads.remove(&key).unwrap_or_default();
            let think = now.think.since(&last.think);
            delta.merge_hist("think_ns", &think);
            delta.merge_hist("think_late_ns", &now.think_late.since(&last.think_late));
            delta.merge_hist("tick_wait_ns", &now.tick_wait.since(&last.tick_wait));
            let overruns = now.think_overruns.saturating_sub(last.think_overruns);
            delta.usage("ticks", "think_overruns", None, overruns, 0);
            let worst = think.percentile(99.0).unwrap_or(0);
            delta.usage("ticks", "think_p99_worst_ns", None, 0, worst);
            seen.insert(key, now);
        }
        readings.threads = seen;
        let mut seen = HashMap::new();
        for (name, now) in worlds {
            let last = readings.traffic.remove(&name).unwrap_or_default();
            let new = |count: fn(&trove_admin::results::OutboxCounts) -> u64| {
                let all = count(&now.world) + count(&now.map);
                all.saturating_sub(count(&last.world) + count(&last.map))
            };
            delta.issue("outbox", "dropped", new(|c| c.dropped));
            delta.issue("outbox", "replaced", new(|c| c.replaced));
            delta.issue("outbox", "waited", new(|c| c.waited));
            delta.issue("outbox", "closed", new(|c| c.closed));
            delta.issue(
                "outbox",
                "map_held_back",
                now.held_back.saturating_sub(last.held_back),
            );
            seen.insert(name, now);
        }
        readings.traffic = seen;
        let (ticks, relays, pending) = dropped;
        delta.issue(
            "pressure",
            "ticks_throttled",
            ticks.saturating_sub(readings.ticks_dropped),
        );
        delta.issue(
            "pressure",
            "relays_dropped",
            relays.saturating_sub(readings.relays_dropped),
        );
        delta.issue(
            "misuse",
            "pending_full",
            pending.saturating_sub(readings.pending_dropped),
        );
        (
            readings.ticks_dropped,
            readings.relays_dropped,
            readings.pending_dropped,
        ) = (ticks, relays, pending);
        drop(readings);
        self.merge(delta);
    }
}

/// The build commit an export names: `TROVED_COMMIT` of the build when it reads as one (up to
/// 64 letters, digits, `.`, `_` and `-`), else none.
fn build_commit(commit: Option<&str>) -> Option<String> {
    commit
        .filter(|commit| {
            (1..=64).contains(&commit.len())
                && commit
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
        })
        .map(str::to_owned)
}

/// A world as telemetry names it: its kind, and an adventure world's tier (`adventure t3`),
/// never its name or id.
pub(crate) fn world_label(world: &trove_store::World) -> String {
    use trove_store::WorldKind;
    match (world.kind, world.tier) {
        (WorldKind::Adventure, Some(tier)) => format!("adventure t{tier}"),
        (WorldKind::TowerLobby, _) => "tower lobby".to_owned(),
        (kind, _) => kind.as_str().to_owned(),
    }
}

/// Reads `shared`'s numbers as `server.metrics` does, queueing no job, into the telemetry.
fn observe(shared: &Shared) {
    let metrics = shared.store.metrics();
    let mut threads = vec![("store".to_owned(), metrics.store)];
    let mut worlds: Vec<(String, WorldTraffic)> = metrics
        .worlds
        .into_iter()
        .map(|world| (world.name, world.traffic))
        .collect();
    if shared.threads.threaded() {
        for host in shared.worlds.hosts() {
            let thread = host.metrics();
            if thread.worlds.is_empty() {
                continue;
            }
            let names: Vec<&str> = thread
                .worlds
                .iter()
                .map(|world| world.name.as_str())
                .collect();
            threads.push((names.join(","), thread.store));
            worlds.extend(
                thread
                    .worlds
                    .into_iter()
                    .map(|world| (world.name, world.traffic)),
            );
        }
    }
    let read =
        |count: &std::sync::atomic::AtomicU64| count.load(std::sync::atomic::Ordering::Relaxed);
    let dropped = (
        read(&shared.counted.ticks_dropped),
        read(&shared.counted.relays_dropped),
        shared.pending.dropped(),
    );
    // World names key the differences in memory only; none reaches the book.
    shared.telemetry.observe(threads, worlds, dropped);
}

/// Runs the telemetry's timers on `shared`'s tracker until shutdown: a reading of the worlds
/// every `sample_every_s`, a write every `flush_every`.
pub(crate) fn serve(shared: &Arc<Shared>) {
    let telemetry = Arc::clone(&shared.telemetry);
    if !telemetry.is_on() {
        return;
    }
    let task_shared = Arc::clone(shared);
    shared.tracker.spawn(async move {
        let shared = task_shared;
        let every = Duration::from_secs(telemetry.settings.thresholds.sample_every_s.max(1));
        let flush_every = telemetry.settings.flush_every.max(Duration::from_secs(1));
        let mut next_flush = tokio::time::Instant::now() + flush_every;
        loop {
            tokio::select! {
                () = shared.shutdown.cancelled() => break,
                () = sleep(every) => observe(&shared),
            }
            if tokio::time::Instant::now() >= next_flush {
                telemetry.flush().await;
                next_flush = tokio::time::Instant::now() + flush_every;
            }
        }
    });
}

/// The last reading and write, at shutdown, after the connections ended.
pub(crate) async fn finish(shared: &Arc<Shared>) {
    if shared.telemetry.is_on() {
        observe(shared);
        shared.telemetry.flush().await;
    }
}
