//! `trv-bench run`, the sweep, in the driver's scope tools/bench.sh
//! made. It puts the slice at idle weight, reads its own caps back and takes the run's lock, then
//! runs each column of the profile on a fresh trvd in a unit of its own: worlds and accounts
//! made, a fresh idle baseline, pre-explore of tier ground, the ladder of steps (ramp, warm-up,
//! steady window, judgement) with at most one refining step after a recovery wait, the logout, a
//! used idle baseline and trvd's stop. Each phase is a line of steps.jsonl, each second a line of
//! the column's samples.jsonl as it comes. A signal, the time cap or an abort ends the run the same
//! way: the players log out, trvd stops, the lock goes, and what was measured stays.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, ensure};
use libretrv_admin::results::{
    AccountSummary, Histogram, Metrics, PuppetStatus, SeenMob, ServerStatus, WorldSummary,
};
use libretrv_admin::{
    AccountAllowParams, AccountId, AccountRef, AdminClient, DisplayName, GlyphAccountId,
    ImportSkipParams, MobName, PUPPET_SPAWN_MAX, PuppetActParams, PuppetAction, PuppetAddParams,
    PuppetParams, Request, WorldAssignParams, WorldCreateParams, WorldId, WorldKind, WorldName,
    WorldRef,
};
use libretrv_client::FramingKeys;
use serde::de::{DeserializeOwned, IgnoredAny};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::time::{Instant, sleep, timeout};

use crate::column::{Column, ColumnSpec};
use crate::folder::{self, RunFolder, RunRecord, SplitFrom};
use crate::judge::{self, Judgement, Limits, Outcome, Summary};
use crate::plan::{
    self, CALIBRATION, ColumnPlan, FIGHTERS, LOGIN_RATE, Ladder, Profile, Series, Step, Windows,
};
use crate::preflight::{self, Facts};
use crate::probe::{self, LogCounts};
use crate::report::{self, Run};
use crate::sampler::{Sampler, Snapshot, Watch};
use crate::swarm::{self, State, Swarm};
use crate::units::{self, Caps, NICE, PREFIX, Split, TrvdUnit};
use crate::walker::Walk;
use crate::{ADDRESS, Ports};

/// The ramp and the explorers hold while the store thread's busy share is over this: each ramp a
/// minute at most, and the explorers a minute of their own. Past that, the load they add is what
/// the step measures.
const STORE_BUSY: f64 = 0.80;
const MOST_HELD: Duration = Duration::from_secs(60);
/// An early stop looks back over the last 10 s: a step's own, once it has had them.
const LOOKBACK: Duration = Duration::from_secs(10);
/// trvd must answer `status` within this of its start, and show no session within this of the
/// logout.
const READY: Duration = Duration::from_secs(30);
const LOGGED_OUT: Duration = Duration::from_secs(15);
/// The longest a setup call of the admin socket may take.
const SETUP_CALL: Duration = Duration::from_secs(30);
/// The longest wait for trvd to recover before a refining step, and the seconds running a
/// warm-up must be settled or trvd recovered.
const RECOVERY: Duration = Duration::from_secs(60);
const RUNNING: usize = 5;

/// What `trv-bench run` was asked.
#[derive(Debug, Clone)]
pub struct Options {
    pub profile: Profile,
    /// Where runs go.
    pub root: PathBuf,
    /// The install's `Live` folder and the repo's `protocol/` folder, read only.
    pub install: PathBuf,
    pub protocol: PathBuf,
    /// The bench's own release trvd.
    pub trvd: PathBuf,
    pub split: Split,
    pub split_from: SplitFrom,
    pub ports: Ports,
    pub walk: Walk,
    pub seed: u64,
    pub limits: Limits,
    /// Refuse a column while the game or another trvd runs.
    pub refuse_if_busy: bool,
}

/// One line of steps.jsonl, `trv-bench-step/1`: a phase of a column. Times are in seconds.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Phase {
    pub schema: String,
    pub column: String,
    pub series: Series,
    pub kind: Kind,
    pub worlds: usize,
    pub players: usize,
    /// A step's judgement.
    pub judgement: Option<Judgement>,
    /// A step's `unsettled`, `after-overload`, `early-stop` or `not-recovered`, a step or setup
    /// not started for the time cap's `past-cap`; a stop's end.
    pub tags: Vec<String>,
    /// How long its parts took, and its admin calls' round trips by method.
    pub times: BTreeMap<String, f64>,
    pub calls: BTreeMap<String, Histogram>,
    /// What its window measured, and a steady window's three thirds.
    pub summary: Option<Summary>,
    pub thirds: Vec<Summary>,
    /// trvd's log lines counted at the stop.
    pub log: Option<LogCounts>,
}

/// What a [`Phase`] was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// trvd's start, its worlds and the accounts.
    Setup,
    /// W fresh worlds, no player in them.
    BaselineFresh,
    /// The explorers hopping over the tier ground.
    Explore,
    Step,
    /// The logout, and the worlds used, no player in them.
    BaselineUsed,
    Stop,
}

impl Phase {
    fn new(plan: &ColumnPlan, kind: Kind, players: usize) -> Self {
        Self {
            schema: "trv-bench-step/1".to_owned(),
            column: plan.name.clone(),
            series: plan.series,
            kind,
            worlds: plan.worlds,
            players,
            judgement: None,
            tags: Vec::new(),
            times: BTreeMap::new(),
            calls: BTreeMap::new(),
            summary: None,
            thirds: Vec::new(),
            log: None,
        }
    }

    fn took(&mut self, part: &str, since: Instant) {
        self.times
            .insert(part.to_owned(), since.elapsed().as_secs_f64());
    }
}

/// A task aborted when this is dropped.
struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// The run's lock, `<root>/.lock`, there until it is dropped: at the run's end, an error or a
/// panic.
struct Lock(PathBuf);

impl Lock {
    fn take(root: &Path) -> Result<Self> {
        let path = folder::lock_path(root);
        std::fs::create_dir(&path).with_context(|| {
            format!(
                "another run holds {}: if none runs, remove that folder",
                path.display()
            )
        })?;
        Ok(Self(path))
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(&self.0);
    }
}

/// Runs the sweep of `options` on the current runtime, which the players share; prints each step
/// and gives the run's folder. Refuses outside a driver scope of the bench's or with its caps off.
pub async fn run(options: Options) -> Result<PathBuf> {
    let cgroup = std::fs::read_to_string("/proc/self/cgroup")?;
    let cgroup = cgroup.lines().find_map(|line| line.strip_prefix("0::"));
    let cgroup = cgroup.context("no cgroup v2")?.trim().to_owned();
    let scope = cgroup.rsplit('/').next().unwrap_or_default();
    let stamp = scope
        .strip_prefix(PREFIX)
        .and_then(|s| s.strip_suffix("-driver.scope"));
    let outside = || format!("{cgroup} is no driver scope of the bench's: run tools/bench.sh");
    let stamp = stamp.with_context(outside)?.to_owned();
    units::idle_slice()?;
    let split = options.split;
    let bench_cgroup = Path::new("/sys/fs/cgroup").join(cgroup.trim_start_matches('/'));
    let bench_caps = Caps::bench(split);
    let mut off = units::read_back(&bench_cgroup, &bench_caps);
    let own = units::read_back_process(Path::new("/proc/self"), &bench_caps.cpus, NICE);
    off.extend(own);
    ensure!(
        off.is_empty(),
        "the driver's caps are off:\n{}",
        off.join("\n")
    );
    folder::private_dir(&options.root, true)?;
    let _lock = Lock::take(&options.root)?;

    let keys = libretrv_hc::keys::load(&libretrv_hc::keys::KeyArgs {
        install: Some(&options.install),
        protocol: &options.protocol,
        secrets: None,
        build: None,
    })?;
    let (commit, dirty) = folder::commit();
    let (trvd_cpus, bench_cpus) = split.cpus();
    let windows = options.profile.windows();
    let binaries = [
        ("trvd", options.trvd.as_path()),
        ("trv-bench", Path::new("/proc/self/exe")),
    ];
    let record = RunRecord {
        schema: "trv-bench-run/1".to_owned(),
        commit,
        dirty,
        profile: format!("{:?}", options.profile).to_lowercase(),
        started: stamp.clone(),
        split: Some(split),
        split_from: Some(options.split_from),
        workers: (split.trvd_workers(), bench_cpus.len()),
        cpus: (trvd_cpus, bench_cpus),
        flags: std::env::args().skip(1).collect(),
        seed: options.seed,
        windows: Some(windows),
        walk: Some(options.walk),
        limits: Some(options.limits.clone()),
        caps: (Caps::trvd(split).properties(), bench_caps.properties()),
        binaries: binaries
            .into_iter()
            .map(|(name, path)| Ok((name.to_owned(), sha256(path)?)))
            .collect::<Result<_>>()?,
        install: keys.profile.build.clone(),
        machine: machine(),
        ..RunRecord::default()
    };
    let mut run = RunFolder::create(&options.root, record)?;
    run.record_unit(&units::driver_unit(&stamp))?;

    let halt = Arc::new(AtomicBool::new(false));
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let flag = Arc::clone(&halt);
    tokio::spawn(async move {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = terminate.recv() => {}
        }
        flag.store(true, Relaxed);
    });
    let mut driver = Driver {
        version: keys.profile.version_check.value,
        keys: keys.keys,
        options,
        windows,
        run,
        stamp,
        bench_cgroup,
        began: Instant::now(),
        halt,
        rows: Vec::new(),
    };
    let swept = driver.sweep().await;
    let record = &mut driver.run.record;
    record.took_s = Some(driver.began.elapsed().as_secs_f64());
    record.end = Some(
        swept
            .as_ref()
            .map_or_else(|error| format!("{error:#}"), |()| "done".to_owned()),
    );
    driver.run.save()?;
    println!("column  players  outcome    staleness p99  store busy  first check off");
    for row in &driver.rows {
        println!("{row}");
    }
    println!("run folder: {}", driver.run.dir.display());
    match Run::open(&driver.run.dir).and_then(|run| report::write(&run)) {
        Ok(path) => println!("report: {}", path.display()),
        Err(error) => println!("no report: {error:#}"),
    }
    swept.map(|()| driver.run.dir)
}

/// A run under way.
struct Driver {
    options: Options,
    windows: Windows,
    run: RunFolder,
    /// The run's stamp, which names its units, and the driver's scope's cgroup.
    stamp: String,
    bench_cgroup: PathBuf,
    keys: FramingKeys,
    version: String,
    began: Instant,
    /// Set by Ctrl-C or SIGTERM.
    halt: Arc<AtomicBool>,
    /// A line of the table for each step.
    rows: Vec<String>,
}

impl Driver {
    /// Each column in turn while its pre-explore and first step fit in the cap; those that do not
    /// are recorded as not started.
    async fn sweep(&mut self) -> Result<()> {
        let mut past_cap = false;
        for plan in self.options.profile.columns() {
            let explore = plan::explore_time(&plan, self.options.walk.radius);
            let elapsed = self.began.elapsed() + self.windows.baseline + explore;
            past_cap |= !self.windows.fits(elapsed, plan.ladder[0]);
            if past_cap {
                println!("{}: not started, past the cap", plan.name);
                let mut phase = Phase::new(&plan, Kind::Setup, 0);
                phase.tags.push("past-cap".to_owned());
                self.record(&phase)?;
                continue;
            }
            self.column(&plan).await?;
        }
        Ok(())
    }

    /// One column on a fresh trvd, stopped by name whatever happened, its database deleted.
    async fn column(&mut self, plan: &ColumnPlan) -> Result<()> {
        self.preflight()?;
        let options = &self.options;
        let spec = ColumnSpec {
            install: &options.install,
            protocol: &options.protocol,
            ports: options.ports,
            players: plan.ladder.iter().copied().max().unwrap_or(0),
        };
        let column = Column::create(&self.run.dir, &plan.name, &spec)?;
        let (stamp, trvd) = (self.stamp.clone(), options.trvd.clone());
        let unit = TrvdUnit {
            stamp: &stamp,
            column: &column,
            split: options.split,
            trvd: &trvd,
            cap: self.windows.cap,
        };
        let checking = Instant::now();
        units::check(&unit, &mut self.run)?;
        let checked = checking.elapsed();
        let began = Instant::now();
        units::start(&unit, &mut self.run)?;
        let served = self.serve(&unit, &column, plan, (checked, began)).await;
        let mut stop = Phase::new(plan, Kind::Stop, 0);
        let stopping = Instant::now();
        let end = units::stop(&unit.name());
        stop.took("stop", stopping);
        stop.tags
            .push(end.unwrap_or_else(|error| format!("{error:#}")));
        stop.log = Some(probe::Log::new(&column.log()).counts());
        for file in ["trvd.db", "trvd.db-wal", "trvd.db-shm"] {
            let _ = std::fs::remove_file(column.dir.join(file));
        }
        let _ = std::fs::remove_dir_all(column.tmp());
        self.record(&stop)?;
        served
    }

    /// The preflight before a column, past what the run holds itself: its own units and lock, and
    /// the CPU pressure its last column left, which each step's contended rule judges instead.
    fn preflight(&mut self) -> Result<()> {
        let options = &self.options;
        let (root, ports) = (&options.root, options.ports);
        let mut facts = Facts::read(root, ports, &options.install, &options.protocol);
        let ours = format!("{PREFIX}{}-", self.stamp);
        if let Ok(units) = &mut facts.units {
            units.retain(|unit| !unit.starts_with(&ours));
        }
        (facts.lock_held, facts.cpu_pressure) = (false, 0.0);
        let verdict = preflight::judge(&facts, ports, options.split, options.refuse_if_busy);
        for neighbour in &facts.neighbours {
            let seen = format!("{} in {}", neighbour.name, neighbour.cgroup);
            if !self.run.record.neighbours.contains(&seen) {
                println!("warning: {seen}");
                self.run.record.neighbours.push(seen);
            }
        }
        let refusals = verdict.refusals.join("; ");
        ensure!(verdict.refusals.is_empty(), "refused: {refusals}");
        Ok(())
    }

    /// trvd's start checked, the worlds and accounts made, and the column's load measured with
    /// the sampler running; the players log out whatever happened. `started` is how long
    /// check-config took and when trvd's start began.
    async fn serve(
        &mut self,
        unit: &TrvdUnit<'_>,
        column: &Column,
        plan: &ColumnPlan,
        started: (Duration, Instant),
    ) -> Result<()> {
        let (checked, began) = started;
        let mut setup = Phase::new(plan, Kind::Setup, 0);
        setup
            .times
            .insert("check-config".to_owned(), checked.as_secs_f64());
        let mut admin = ready(&column.socket()).await?;
        setup.took("trvd start", began);
        let running = units::inspect(unit)?;
        let caps = Caps::trvd(self.options.split);
        let mut off = units::read_back(&running.cgroup, &caps);
        let process = PathBuf::from(format!("/proc/{}", running.pid));
        off.extend(units::read_back_process(&process, &caps.cpus, NICE));
        ensure!(off.is_empty(), "trvd's caps are off:\n{}", off.join("\n"));
        let metrics: Result<Metrics> = timed(&mut admin, &mut setup, Request::ServerMetrics).await;
        metrics.context("trvd has no server.metrics")?;
        let mut worlds = Vec::new();
        for world in 0..plan.worlds {
            self.halted()?;
            let create = Request::WorldCreate(world_params(plan.series, world)?);
            let created: WorldSummary = timed(&mut admin, &mut setup, create).await?;
            worlds.push(created.id);
        }
        let top = plan.ladder.iter().copied().max().unwrap_or(0);
        for index in 0..top {
            self.halted()?;
            account(&mut admin, &mut setup, index, worlds[index % worlds.len()]).await?;
        }
        // The fighters' accounts follow the players'.
        let mut fighters = Vec::new();
        for index in top..top + self.options.profile.fighters() {
            self.halted()?;
            fighters.push(account(&mut admin, &mut setup, index, worlds[0]).await?);
        }
        let fighters = (!fighters.is_empty()).then(|| (column.socket(), fighters, worlds[0]));
        setup.took("setup", began);
        self.record(&setup)?;

        let mut swarm = Swarm::new(swarm::Plan {
            target: SocketAddr::from((ADDRESS, self.options.ports.as_port)),
            keys: self.keys.clone(),
            version: self.version.clone(),
            worlds: (0..top).map(|index| index % plan.worlds).collect(),
            walk: self.options.walk,
            seed: self.options.seed,
            grounds: (0..plan.worlds)
                .map(|world| ground_of(plan.series, world, self.options.walk))
                .collect::<Result<_>>()?,
        })?;
        let watch = Watch {
            pid: running.pid,
            trvd_cgroup: Some(running.cgroup),
            bench_cgroup: Some(self.bench_cgroup.clone()),
            admin: column.socket(),
            log: Some(column.log()),
            database: column.dir.join("trvd.db"),
            run: self.run.dir.clone(),
            samples: Some(column.dir.join("samples.jsonl")),
            bench_cpus: self.options.split.cpus().1.len(),
        };
        let sampler = Sampler::start(watch, swarm.reader(), self.options.limits.clone())?;
        let loaded = self.load(&mut swarm, &sampler, plan, fighters).await;
        let mut used = Phase::new(plan, Kind::BaselineUsed, 0);
        let leaving = Instant::now();
        swarm.stop().await;
        used.took("logout", leaving);
        let gone = timeout(LOGGED_OUT, logged_out(&mut admin)).await.is_ok();
        used.took("no session", leaving);
        if !gone {
            used.tags.push("sessions left".to_owned());
        }
        let measured = match loaded {
            Ok(()) => self.baseline(&sampler, &mut used).await,
            Err(error) => Err(error),
        };
        self.record(&used)?;
        tokio::task::spawn_blocking(move || sampler.stop()).await?;
        measured
    }

    /// The fresh baseline, pre-explore of tier ground, the fighters (their admin socket, accounts
    /// and world) and the ladder.
    async fn load(
        &mut self,
        swarm: &mut Swarm,
        sampler: &Sampler,
        plan: &ColumnPlan,
        fighters: Option<(PathBuf, Vec<AccountId>, WorldId)>,
    ) -> Result<()> {
        let mut fresh = Phase::new(plan, Kind::BaselineFresh, 0);
        self.baseline(sampler, &mut fresh).await?;
        self.record(&fresh)?;
        // The logins that failed, counted from here: an explorer's counts in the first step.
        let (mut joined, mut failures) = (0, failed(swarm));
        if plan.series == Series::Tier {
            joined = self.explore(swarm, sampler, plan).await?;
        }
        // Ended with the ladder; their puppets go with trvd's stop.
        let _fight = fighters.map(|(socket, accounts, world)| {
            let task = tokio::spawn(async move {
                if let Err(error) = fight(socket, accounts, world).await {
                    println!("the fighters stopped: {error:#}");
                }
            });
            AbortOnDrop(task)
        });
        let mut ladder = Ladder::new(plan.ladder.clone(), self.windows.refine);
        let mut last = None;
        while let Some(step) = ladder.next(last) {
            let waits = if step.refining {
                RECOVERY
            } else {
                Duration::ZERO
            };
            let new = step.players.saturating_sub(joined);
            if !self.windows.fits(self.began.elapsed() + waits, new) {
                println!(
                    "{} with {} players: not started, past the cap",
                    plan.name, step.players
                );
                let mut phase = Phase::new(plan, Kind::Step, step.players);
                phase.tags.push("past-cap".to_owned());
                self.record(&phase)?;
                break;
            }
            let counts = (&mut joined, &mut failures);
            let Some(outcome) = self.step(swarm, sampler, plan, step, counts).await? else {
                break;
            };
            last = Some((step.players, outcome));
        }
        Ok(())
    }

    /// An idle baseline into `phase`: the profile's baseline with no player walking.
    async fn baseline(&self, sampler: &Sampler, phase: &mut Phase) -> Result<()> {
        let start = latest(sampler).await;
        self.hold(sampler, self.windows.baseline).await?;
        phase.summary = Some(sampler.window(&start, &latest(sampler).await));
        Ok(())
    }

    /// The explorers of each world log in and hop over the grid, held while the store is busy,
    /// until each has made its ground; they walk on as the first step's first players. Gives how
    /// many there are.
    async fn explore(
        &mut self,
        swarm: &mut Swarm,
        sampler: &Sampler,
        plan: &ColumnPlan,
    ) -> Result<usize> {
        let each = plan::explorers(plan.ladder[0], plan.worlds).max(1);
        let points = plan::explore_points(self.options.walk.radius);
        // Player k explores world k mod W, as its explorer k / W: every `each`-th point.
        let explorers = each * plan.worlds;
        let hops = (0..explorers).map(|k| {
            let mine = points.iter().skip(k / plan.worlds).step_by(each);
            (k, mine.copied().collect())
        });
        let mut phase = Phase::new(plan, Kind::Explore, explorers);
        let (began, start) = (Instant::now(), latest(sampler).await);
        self.ramp(swarm, sampler, hops.collect()).await?;
        let mut held = Duration::ZERO;
        while swarm.states()[..explorers].contains(&State::Exploring) {
            let busy = busy(sampler) && held < MOST_HELD;
            swarm.pause(busy);
            held += Duration::from_secs(u64::from(busy));
            self.hold(sampler, Duration::from_secs(1)).await?;
        }
        swarm.pause(false);
        phase.took("explore", began);
        phase.summary = Some(sampler.window(&start, &latest(sampler).await));
        self.record(&phase)?;
        Ok(explorers)
    }

    /// Logs `players` in, each with its hops, at most 8 starts a second, holding while the store
    /// thread is busy (a minute at most); waits until each is in game or failed.
    async fn ramp(
        &self,
        swarm: &mut Swarm,
        sampler: &Sampler,
        players: Vec<(usize, Vec<[f32; 2]>)>,
    ) -> Result<()> {
        let indices: Vec<usize> = players.iter().map(|(index, _)| *index).collect();
        let mut held = Duration::ZERO;
        for (index, hops) in players {
            while busy(sampler) && held < MOST_HELD {
                self.hold(sampler, Duration::from_secs(1)).await?;
                held += Duration::from_secs(1);
            }
            swarm.explore(index, hops);
            sleep(Duration::from_secs(1) / LOGIN_RATE as u32).await;
        }
        loop {
            self.go_on(sampler)?;
            let states = swarm.states();
            let waiting =
                |&index: &usize| matches!(states[index], State::Seated | State::LoggingIn);
            if !indices.iter().any(waiting) {
                return Ok(());
            }
            sleep(Duration::from_millis(100)).await;
        }
    }

    /// One step: its players added, or for a refining step logged out and trvd given time to
    /// recover; the warm-up; the steady window; the judgement, an early stop cutting either.
    /// `counts` are the players joined and the failed logins counted before it, both brought up
    /// to date. Gives the outcome; none when trvd did not recover.
    async fn step(
        &mut self,
        swarm: &mut Swarm,
        sampler: &Sampler,
        plan: &ColumnPlan,
        step: Step,
        counts: (&mut usize, &mut u64),
    ) -> Result<Option<Outcome>> {
        let (joined, failures) = counts;
        let mut phase = Phase::new(plan, Kind::Step, step.players);
        let (began, ramped) = (Instant::now(), latest(sampler).await);
        if step.refining {
            swarm.leave(step.players..*joined).await;
            let recovered = self.recover(sampler).await?;
            phase.took("recovery", began);
            if !recovered {
                phase.tags.push("not-recovered".to_owned());
                println!(
                    "{} with {} players: trvd did not recover within 60 s",
                    plan.name, step.players
                );
                self.record(&phase)?;
                return Ok(None);
            }
            phase.tags.push("after-overload".to_owned());
        } else {
            let new = (*joined..step.players).map(|index| (index, Vec::new()));
            self.ramp(swarm, sampler, new.collect()).await?;
            phase.took("ramp", began);
        }
        *joined = step.players;
        // On rays, every player of the step sets off from the spawn together.
        if self.options.walk.rays {
            swarm.restart_rays();
        }

        let warming = Instant::now();
        let mut marks = vec![latest(sampler).await];
        let mut early = None;
        let early_stop = || {
            sampler
                .early_stop()
                .filter(|_| warming.elapsed() >= LOOKBACK)
        };
        while early.is_none() {
            self.hold(sampler, Duration::from_secs(1)).await?;
            early = early_stop();
            let elapsed = warming.elapsed();
            if elapsed >= self.windows.warmup.1 {
                phase.tags.push("unsettled".to_owned());
                break;
            }
            if elapsed >= self.windows.warmup.0 && settled(&sampler.seconds(RUNNING), step.players)
            {
                break;
            }
        }
        phase.took("warm-up", warming);
        if early.is_none() {
            // The steady window, in three thirds.
            let seconds = self.windows.steady.as_secs();
            marks = vec![latest(sampler).await];
            for second in 1..=seconds {
                self.hold(sampler, Duration::from_secs(1)).await?;
                early = early_stop();
                if early.is_some() || second % (seconds / 3).max(1) == 0 {
                    marks.push(latest(sampler).await);
                }
                if early.is_some() {
                    break;
                }
            }
        } else {
            marks.push(latest(sampler).await);
        }
        let (first, last) = (&marks[0], &marks[marks.len() - 1]);
        let mut summary = sampler.window(first, last);
        if early.is_none() {
            phase.thirds = marks
                .windows(2)
                .map(|pair| sampler.window(&pair[0], &pair[1]))
                .collect();
        }
        // The ramp's logins came before the window, and one that failed there, or in pre-explore,
        // counts too.
        summary.logins = last.clients.logins.since(&ramped.clients.logins);
        let failed_now = failed(swarm);
        summary.failed = summary.failed.max(failed_now.saturating_sub(*failures));
        *failures = failed_now;
        let mut judgement = judge::judge(&summary, &self.options.limits);
        if let Some(breach) = early {
            phase.tags.push("early-stop".to_owned());
            judgement.breaches.push(breach);
            if matches!(judgement.outcome, Outcome::Pass | Outcome::NoData) {
                judgement.outcome = Outcome::Fail;
            }
        }
        let outcome = judgement.outcome;
        if self.options.profile == Profile::Smoke && plan.worlds == 1 && step.players == CALIBRATION
        {
            let split = plan::recommend(summary.bench_cpu, summary.tokio_cpu);
            println!(
                "calibration: the players used {:.2} cores, trvd's tokio {:.2}: {split} recommended",
                summary.bench_cpu, summary.tokio_cpu
            );
            self.run.record.recommended_split = Some(split);
            self.run.save()?;
        }
        let p99 = summary.staleness.percentile(99.0);
        let p99 = p99.map_or("-".to_owned(), |time| format!("{} ms", time / 1_000_000));
        let busy = summary
            .store_busy
            .map_or("-".to_owned(), |busy| format!("{:.0} %", 100.0 * busy));
        let why = judgement
            .breaches
            .first()
            .map_or("", |breach| breach.check.as_str());
        let name = serde_json::to_value(outcome)?;
        let name = name.as_str().unwrap_or_default();
        let row = format!(
            "{:<7} {:>7}  {name:<9}  {p99:>13}  {busy:>10}  {why}",
            plan.name, step.players
        );
        println!("{row}");
        self.rows.push(row);
        phase.judgement = Some(judgement);
        phase.summary = Some(summary);
        self.record(&phase)?;
        Ok(Some(outcome))
    }

    /// Waits up to 60 s for trvd to recover: under 100 items waiting, the store under 80 % busy
    /// and no frame waiting in any lane, by trvd's own numbers of that second, each for 5 of the
    /// sampler's seconds running.
    async fn recover(&self, sampler: &Sampler) -> Result<bool> {
        let (began, mut running, mut seen) = (Instant::now(), 0, None);
        while began.elapsed() < RECOVERY {
            self.hold(sampler, Duration::from_secs(1)).await?;
            let Some((snapshot, second)) = sampler.last() else {
                continue;
            };
            // A sampler running late has no new second yet.
            if seen.replace(second.at) == Some(second.at) {
                continue;
            }
            let fresh = second.metrics_missed == 0;
            let calm = snapshot.metrics.filter(|_| fresh).is_some_and(|metrics| {
                let mut outboxes = metrics.worlds.iter().flat_map(|world| &world.outboxes);
                metrics.store.queue_depth < 100
                    && outboxes.all(|outbox| outbox.world.waiting + outbox.map.waiting == 0)
            });
            let busy = second.store_busy.is_some_and(|busy| busy > STORE_BUSY);
            running = if calm && !busy { running + 1 } else { 0 };
            if running >= RUNNING {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Why the run must end now, as an error: a signal, the time cap or the sampler's abort.
    fn go_on(&self, sampler: &Sampler) -> Result<()> {
        self.halted()?;
        sampler.abort().map_or(Ok(()), |reason| {
            Err(anyhow!("the run ended early: {reason}"))
        })
    }

    /// A signal or the time cap, as an error.
    fn halted(&self) -> Result<()> {
        let reason = if self.halt.load(Relaxed) {
            "a signal stopped it"
        } else if self.began.elapsed() > self.windows.cap {
            "the time cap"
        } else {
            return Ok(());
        };
        Err(anyhow!("the run ended early: {reason}"))
    }

    /// Waits `time`, a second at a time, unless the run must end first.
    async fn hold(&self, sampler: &Sampler, time: Duration) -> Result<()> {
        let until = Instant::now() + time;
        loop {
            self.go_on(sampler)?;
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            sleep(left.min(Duration::from_secs(1))).await;
        }
    }

    fn record(&self, phase: &Phase) -> Result<()> {
        folder::append_line(&self.run.dir.join("steps.jsonl"), phase)
    }
}

/// The newest snapshot, once there is one.
async fn latest(sampler: &Sampler) -> Snapshot {
    loop {
        if let Some(snapshot) = sampler.latest() {
            return snapshot;
        }
        sleep(Duration::from_millis(100)).await;
    }
}

/// Whether the store thread was over 80 % busy in the last second.
fn busy(sampler: &Sampler) -> bool {
    let last = sampler.seconds(1);
    last.first()
        .and_then(|second| second.store_busy)
        .is_some_and(|busy| busy > STORE_BUSY)
}

/// The players whose login failed.
fn failed(swarm: &Swarm) -> u64 {
    swarm
        .states()
        .iter()
        .filter(|&&state| state == State::Failed)
        .count() as u64
}

/// Whether the last 5 seconds `last` were settled for `players`: under max(2, 5 % of them)
/// columns made each second, coverage 95 % on average where ground streams, and the store's busy
/// share moving less than 10 points.
fn settled(last: &[Summary], players: usize) -> bool {
    let misses = (0.05 * players as f64).max(2.0);
    let made = |second: &Summary| {
        second
            .worlds
            .iter()
            .map(|world| world.columns_made)
            .sum::<u64>()
    };
    let streaming = last.iter().filter(|second| second.streams);
    let coverage: Vec<f64> = streaming
        .map(|second| second.coverage.unwrap_or(0.0))
        .collect();
    let busy: Vec<f64> = last.iter().filter_map(|second| second.store_busy).collect();
    let range = (f64::INFINITY, f64::NEG_INFINITY);
    let (low, high) =
        (busy.iter()).fold(range, |(low, high), &busy| (low.min(busy), high.max(busy)));
    last.len() >= RUNNING
        && last.iter().all(|second| (made(second) as f64) < misses)
        && coverage.iter().sum::<f64>() >= 0.95 * coverage.len() as f64
        && !busy.is_empty()
        && high - low < 0.10
}

/// An admin connection to trvd once its `status` answers, within 30 s of its start; an attempt
/// that hangs is given up at that time.
async fn ready(socket: &Path) -> Result<AdminClient> {
    let until = Instant::now() + READY;
    loop {
        let attempt = timeout(until.saturating_duration_since(Instant::now()), async {
            let mut admin = AdminClient::connect(socket).await.ok()?;
            let status = admin.call_as::<IgnoredAny>(&Request::Status).await;
            status.ok().map(|_| admin)
        });
        if let Ok(Some(admin)) = attempt.await {
            return Ok(admin);
        }
        ensure!(
            Instant::now() < until,
            "trvd did not answer status within 30 s"
        );
        sleep(Duration::from_millis(100)).await;
    }
}

/// Waits until `status` shows no session.
async fn logged_out(admin: &mut AdminClient) {
    loop {
        let status = admin.call_as::<ServerStatus>(&Request::Status).await;
        if status.is_ok_and(|status| status.sessions.is_empty()) {
            return;
        }
        sleep(Duration::from_millis(500)).await;
    }
}

/// `request`'s answer within 30 s, its round trip counted in `phase` by method.
async fn timed<T: DeserializeOwned>(
    admin: &mut AdminClient,
    phase: &mut Phase,
    request: Request,
) -> Result<T> {
    let (began, method) = (Instant::now(), request.method());
    let answer = timeout(SETUP_CALL, admin.call_as(&request)).await;
    let calls = phase.calls.entry(method.to_owned()).or_default();
    calls.record_duration(began.elapsed());
    let answer = answer.map_err(|_| anyhow!("{method} took over 30 s"))?;
    Ok(answer?)
}

/// The ground of the world `world` of a column of `series` as trvd makes it, from the same tier
/// and seed ([`world_params`]), for the rays' stops ([`Walk::rays`]) and the ground walkers'
/// height ([`Walk::ground`]); none for a flat world or without either. Its zones and heights are
/// all they read, so its fixed parts are blank.
fn ground_of(
    series: Series,
    world: usize,
    walk: Walk,
) -> Result<Option<Arc<libretrv_world::AdventureGround>>> {
    if series != Series::Tier || !(walk.rays || walk.ground) {
        return Ok(None);
    }
    let params = world_params(series, world)?;
    let tier = params.tier.and_then(libretrv_world::worlds::ZoneLevel::new);
    let tier = tier.ok_or_else(|| anyhow!("world {world} has no tier"))?;
    let seed = u32::try_from(params.seed.unwrap_or_default() & u64::from(u32::MAX))?;
    let made = libretrv_world::worlds::TierWorld::new(tier, seed);
    let ground =
        libretrv_world::AdventureGround::new(made, libretrv_world::ShellTemplate::blank())?;
    Ok(Some(Arc::new(ground)))
}

/// The world `world` of a column of `series`: the adventure world of tier `world`, or the flat
/// world `bench-flat-NN` counted from 1, each with a fixed seed.
fn world_params(series: Series, world: usize) -> Result<WorldCreateParams> {
    let n = world as u64;
    Ok(match series {
        Series::Tier => WorldCreateParams {
            name: None,
            kind: WorldKind::Adventure,
            seed: Some(0x7B00 + n),
            tier: Some(u8::try_from(world)?),
        },
        Series::Flat => WorldCreateParams {
            name: Some(WorldName::new(format!("bench-flat-{:02}", n + 1))?),
            kind: WorldKind::Adventure,
            seed: Some(0x7C00 + n + 1),
            tier: None,
        },
    })
}

/// Allows player `index`'s made-up account, skips its import and assigns it to `world`; gives its
/// local id. A failure names the player by index only, never its account.
async fn account(
    admin: &mut AdminClient,
    phase: &mut Phase,
    index: usize,
    world: WorldId,
) -> Result<AccountId> {
    let failed = |method: &str| anyhow!("{method} of player {} failed", index + 1);
    let allow = Request::AccountAllow(AccountAllowParams {
        glyph_account_id: GlyphAccountId::new(swarm::glyph(index).to_string())?,
        display_name: Some(DisplayName::new(format!("bench-{:04}", index + 1))?),
    });
    let account: AccountSummary = timed(admin, phase, allow)
        .await
        .map_err(|_| failed("account.allow"))?;
    let skip = Request::ImportSkip(ImportSkipParams {
        account: AccountRef::Id(account.id),
        confirm: true,
    });
    let _: IgnoredAny = timed(admin, phase, skip)
        .await
        .map_err(|_| failed("import.skip"))?;
    let assign = Request::WorldAssign(WorldAssignParams {
        account: AccountRef::Id(account.id),
        world: Some(WorldRef::Id(world)),
    });
    let _: IgnoredAny = timed(admin, phase, assign)
        .await
        .map_err(|_| failed("world.assign"))?;
    Ok(account.id)
}

/// The fight profile's mob: the hub's fae, which every install's `!spawn` builds.
const FIGHT_MOB: &str = "fae";
/// A fighter is given 5 more mobs beside it when it sees fewer than 2 alive within 24 blocks,
/// looked at every 5 s.
const FIGHT_FEW: usize = 2;
const FIGHT_REACH: f32 = 24.0;
const FIGHT_CHECK: Duration = Duration::from_secs(5);
/// The fighters stand on a ring this far round the spawn.
const FIGHT_RING: f32 = 12.0;

/// The fighters of `world` ([`Profile::fighters`]): a puppet of each of `accounts`, shown to the
/// players, on a ring round the spawn, fighting the fae it spawns beside it, supplied with more
/// every 5 s until the task ends. Errors end it, and the steps then measure no fight.
async fn fight(socket: PathBuf, accounts: Vec<AccountId>, world: WorldId) -> Result<()> {
    let mut admin = ready(&socket).await?;
    let mob = MobName::new(FIGHT_MOB.to_owned())?;
    let act =
        |puppet: u32, action: PuppetAction| Request::PuppetAct(PuppetActParams { puppet, action });
    let mut puppets = Vec::new();
    for (k, account) in accounts.into_iter().enumerate() {
        let add = Request::PuppetAdd(PuppetAddParams {
            account: AccountRef::Id(account),
            world: Some(WorldRef::Id(world)),
            name: None,
            visible: true,
        });
        let added: PuppetStatus = admin.call_as(&add).await?;
        let angle = std::f32::consts::TAU * k as f32 / FIGHTERS as f32;
        let [x, y, z] = added.position;
        let (x, z) = (x + FIGHT_RING * angle.sin(), z + FIGHT_RING * angle.cos());
        let _: IgnoredAny = admin
            .call_as(&act(added.id, PuppetAction::Teleport { x, y, z }))
            .await?;
        puppets.push(added.id);
    }
    loop {
        for &puppet in &puppets {
            let status: PuppetStatus = admin
                .call_as(&Request::PuppetStatus(PuppetParams { puppet }))
                .await?;
            let near = |seen: &&SeenMob| !seen.dying && seen.distance <= FIGHT_REACH;
            if status.mobs.iter().filter(near).count() < FIGHT_FEW {
                let spawn = PuppetAction::Spawn {
                    mob: mob.clone(),
                    count: PUPPET_SPAWN_MAX,
                };
                let _: IgnoredAny = admin.call_as(&act(puppet, spawn)).await?;
            }
            if status.mode != "fighting" {
                let _: IgnoredAny = admin.call_as(&act(puppet, PuppetAction::Fight)).await?;
            }
        }
        sleep(FIGHT_CHECK).await;
    }
}

/// The sha256 of the file at `path`, in hex.
fn sha256(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// The CPU's model, the logical CPUs and the memory, from /proc.
fn machine() -> String {
    let cpuinfo = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let model = cpuinfo
        .lines()
        .find_map(|line| line.strip_prefix("model name"));
    let model = model
        .and_then(|rest| rest.split_once(':'))
        .map_or("unknown", |(_, model)| model.trim());
    let cpus = cpuinfo
        .lines()
        .filter(|line| line.starts_with("processor"))
        .count();
    let meminfo = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let memory = probe::value(&meminfo, "MemTotal") >> 20;
    format!("{model}, {cpus} logical CPUs, {memory} GiB")
}
