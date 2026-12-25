//! The load test of a running trvd (`bench.set`, `!bench`): a crowd of players trvd plays itself in
//! one world, more or fewer at will, and what they cost.
//!
//! Each is served as a client in game is. Its messages and map columns go through a player's
//! outboxes and through connections of trvd's own, framed, ciphered and compressed, to a client's
//! end on loopback. What is left out is the login and what a client sends beside its moves. The
//! crowd's ends and its walking run on threads of their own ([`THREAD`]), so that what they take is
//! told apart from what serving takes.
//!
//! Those who walk and fight are puppets ([`super::puppets`]), who move as the client moves a player
//! it is shown, blocks in their way and all: another walk would jump about on a real player's
//! screen. Those who ride far out ([`Rider`]) skim the ground at a mount's speed, so no real player
//! is shown them.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::BytesMut;
use futures::future::join_all;
use libretrv_admin::bench::{
    BENCH_MINUTES_DEFAULT, BENCH_SECONDS_DEFAULT, BENCH_SECONDS_MAX, BenchActivity, BenchStatus,
    BenchVerdict, BenchWindow,
};
use libretrv_admin::results::{Histogram, StoreMetrics, WorldMetrics};
use libretrv_codec::RawMessage;
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::typed::Message;
use libretrv_frame::FrameCodec;
use libretrv_store::{AccountId, WorldId};
use libretrv_world::motion::MadeBlocks;
use libretrv_world::{AdventureGround, EntityId, Position, SessionId};
use tokio::io::AsyncReadExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, MissedTickBehavior};
use tokio_util::codec::Decoder;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use super::host::{self, Delivery, OutboxReader, TickGate};
use super::net_event::MovementUpdate;
use super::puppets::{self, Extra, PuppetSpec, Seated};
use super::{game, mapdata};
use crate::admin::admin_world;
use crate::net::{Conn, ConnSettings, lock};
use crate::protocol;
use crate::reading;
use crate::server::Shared;
use crate::store_actor::WorldHandle;
use crate::traffic::Role;

/// The crowd's sessions are numbered from here, above the puppets'.
const SESSION_BASE: u64 = 1 << 49;

/// The threads that play the crowd: their name and how many.
const THREAD: &str = "trvd-bench";
const THREADS: usize = 4;

/// How many players enter or leave at once.
const AT_ONCE: usize = 8;

/// A player's step: the real client's `MovementUpdate` cadence, 5 a second.
const STEP: Duration = Duration::from_millis(200);
/// How fast one walks when its world does not tell its speed, and rides, in blocks a second.
const WALK_SPEED: f32 = 4.0;
const RIDE_SPEED: f32 = 20.0;
/// How near and how far from where it entered a rider goes, in blocks.
const RIDES: [f32; 2] = [400.0, 1_500.0];

/// The class level the crowd plays at, so that its fighters outlast a hit.
const LEVEL: u32 = 30;

/// The draw distance its clients report, in blocks: the game's default.
const DRAW_DISTANCE: u32 = 192;

/// How many times the map stream's hold after an entry ([`super::columns::StreamPacing`]) the crowd
/// settles after the last one entered: 12 s, by when each has its map.
const SETTLE_HOLDS: u32 = 4;

/// The sends of a player still looked up when it arrives at another: 3.2 s of them.
const SENDS: usize = 16;

/// What `bench.set` asks for.
#[derive(Debug, Clone, Default)]
pub(crate) struct Ask {
    pub(crate) players: u32,
    pub(crate) world: Option<WorldId>,
    pub(crate) activity: Option<BenchActivity>,
    pub(crate) hidden: bool,
    pub(crate) minutes: Option<u32>,
    /// Where the players gather when a test starts; about the spawn without.
    pub(crate) at: Option<[f32; 3]>,
}

/// The load test of a running trvd, one at a time ([`crate::server::Shared`]).
#[derive(Default)]
pub(crate) struct Bench {
    run: tokio::sync::Mutex<Option<Run>>,
}

/// A test under way.
struct Run {
    plan: Arc<Plan>,
    goal: watch::Sender<Goal>,
    state: Arc<State>,
    crowd: tokio::task::JoinHandle<()>,
}

/// What a test is, from its start to its end.
struct Plan {
    world: WorldId,
    name: String,
    activity: BenchActivity,
    hidden: bool,
    /// The ground the riders skim; `None` in a world without one of its own making, where they stay
    /// at the height they entered at.
    ground: Option<Arc<AdventureGround>>,
    /// The blocks they walk on ([`Extra::blocks`]).
    blocks: Option<MadeBlocks>,
    host: WorldHandle,
    /// How long those who entered settle before they are measured.
    settle: Duration,
    /// Where they gather ([`Ask::at`]).
    at: Option<[f32; 3]>,
    /// Where those who fight go without that.
    hunt: Option<[f32; 3]>,
}

/// How many players a test should have, and until when.
#[derive(Debug, Clone, Copy)]
struct Goal {
    players: u32,
    ends: Instant,
}

impl Bench {
    /// Starts a test or changes the one under way as `ask` says; no players stops it.
    pub(crate) async fn set(&self, shared: &Arc<Shared>, ask: Ask) -> Result<BenchStatus, String> {
        if ask.players == 0 {
            return Ok(self.stop().await);
        }
        let mut run = self.run.lock().await;
        run.take_if(|run| run.crowd.is_finished());
        let lasts = |minutes: u32| Instant::now() + Duration::from_secs(u64::from(minutes) * 60);
        if let Some(run) = &*run {
            if ask.world.is_some_and(|world| world != run.plan.world)
                || ask.activity.is_some_and(|does| does != run.plan.activity)
                || ask.hidden && !run.plan.hidden
            {
                return Err(format!(
                    "a test runs in {} already; stop it to start another",
                    run.plan.name
                ));
            }
            *lock(&run.state.trouble) = None;
            run.goal.send_modify(|goal| {
                goal.players = ask.players;
                goal.ends = ask.minutes.map_or(goal.ends, lasts);
            });
            return Ok(run.status(BENCH_SECONDS_DEFAULT));
        }
        let world = (ask.world).ok_or_else(|| "name the world to start a test in".to_owned())?;
        let goal = Goal {
            players: ask.players,
            ends: lasts(ask.minutes.unwrap_or(BENCH_MINUTES_DEFAULT)),
        };
        let started = Run::start(shared, world, &ask, goal).await?;
        let status = started.status(BENCH_SECONDS_DEFAULT);
        *run = Some(started);
        Ok(status)
    }

    /// The test under way and what it measured over its last `seconds`.
    pub(crate) async fn show(&self, seconds: Option<u32>) -> BenchStatus {
        let run = self.run.lock().await;
        let live = run.as_ref().filter(|run| !run.crowd.is_finished());
        live.map_or_else(BenchStatus::default, |run| {
            run.status(seconds.unwrap_or(BENCH_SECONDS_DEFAULT))
        })
    }

    /// Ends the test once its players left; what it measured last.
    pub(crate) async fn stop(&self) -> BenchStatus {
        // Held to the end, so that the next test starts on accounts wiped.
        let mut slot = self.run.lock().await;
        let Some(run) = slot.take() else {
            return BenchStatus::default();
        };
        let last = run.status(BENCH_SECONDS_DEFAULT);
        run.goal.send_modify(|goal| goal.players = 0);
        let _ = run.crowd.await;
        BenchStatus {
            wanted: 0,
            seconds_left: 0,
            ..last
        }
    }
}

impl Run {
    async fn start(
        shared: &Arc<Shared>,
        world: WorldId,
        ask: &Ask,
        goal: Goal,
    ) -> Result<Self, String> {
        let instance = {
            let _changing = shared.worlds.idle_lock().read().await;
            let served = crate::travel::serve_named(shared, world).await;
            (served.ok().flatten()).ok_or_else(|| format!("world {world} is not served"))?
        };
        let made = move |host: &host::WorldHost| {
            let instance = host.registry().instance(world);
            let ground = instance.and_then(|instance| instance.adventure_ground());
            let blocks = instance.and_then(|instance| instance.made_blocks());
            let hunt = (instance.zip(ground.as_deref()))
                .and_then(|(instance, ground)| hunting_ground(ground, instance.spawn()));
            (ground, blocks, hunt, host.stream_hold())
        };
        let made = instance.host.call_world(move |_, host| made(host)).await;
        let (ground, blocks, hunt, hold) = made.map_err(|gone| gone.to_string())?;
        let plan = Arc::new(Plan {
            world,
            name: instance.world.name.clone(),
            activity: ask.activity.unwrap_or_default(),
            hidden: ask.hidden,
            ground,
            blocks,
            host: instance.host.clone(),
            settle: hold * SETTLE_HOLDS,
            at: ask.at,
            hunt,
        });
        let state = Arc::new(State::new());
        let started = Arc::clone(&state);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(THREADS)
            .thread_name(THREAD)
            .on_thread_start(move || {
                // `<pid>/task/<tid>`, whose processor time is the crowd's.
                if let Ok(task) = std::fs::read_link("/proc/thread-self") {
                    lock(&started.threads).push(std::path::Path::new("/proc").join(task));
                }
            })
            .enable_all()
            .build()
            .map_err(|error| format!("the crowd's threads do not start: {error}"))?;
        info!(world = %world, activity = %plan.activity, hidden = plan.hidden, "a load test starts");
        let (goal, goals) = watch::channel(goal);
        let crowd = Crowd {
            shared: Arc::clone(shared),
            plan: Arc::clone(&plan),
            state: Arc::clone(&state),
            on: runtime.handle().clone(),
            next: 0,
            players: Vec::new(),
        };
        let crowd = shared.tracker.spawn(async move {
            crowd.play(goals).await;
            runtime.shutdown_background();
        });
        Ok(Self {
            plan,
            goal,
            state,
            crowd,
        })
    }

    fn status(&self, seconds: u32) -> BenchStatus {
        let goal = *self.goal.borrow();
        let settling = lock(&self.state.settled).saturating_duration_since(Instant::now());
        BenchStatus {
            world: Some(admin_world(self.plan.world)),
            world_name: Some(self.plan.name.clone()),
            activity: self.plan.activity,
            hidden: self.plan.hidden,
            players: self.state.players.load(Relaxed),
            wanted: goal.players,
            seconds_left: goal
                .ends
                .saturating_duration_since(Instant::now())
                .as_secs(),
            settling: settling.as_secs_f64().ceil() as u64,
            trouble: lock(&self.state.trouble).clone(),
            window: self.state.window(seconds),
        }
    }
}

/// A place a player said it is at, as its bits, and when.
type Sent = ([u32; 3], Instant);

/// What the crowd and the reports share.
struct State {
    players: AtomicU32,
    trouble: Mutex<Option<String>>,
    /// The crowd's threads, as folders of `/proc`.
    threads: Mutex<Vec<std::path::PathBuf>>,
    /// Bytes and map columns its clients' ends got.
    bytes: AtomicU64,
    columns: AtomicU64,
    /// Moves its players could not post, with too many waiting, and connections lost.
    dropped: AtomicU64,
    /// Each player's last sends, by its entity, and how long they took to arrive at the others.
    sends: Mutex<HashMap<u64, VecDeque<Sent>>>,
    relays: Mutex<Histogram>,
    /// When the readings of these players start: not while they enter and load the map, a rush that
    /// says nothing of how the world bears them.
    settled: Mutex<Instant>,
    /// A reading a second since then, the newest last.
    readings: Mutex<VecDeque<Reading>>,
}

/// trvd's own counts at one moment, each since it started.
struct Reading {
    at: Instant,
    /// Processor time of the whole of trvd and of the crowd's threads.
    process: Duration,
    crowd: Duration,
    memory_mb: u64,
    thread: StoreMetrics,
    world: Option<WorldMetrics>,
    bytes: u64,
    columns: u64,
    dropped: u64,
    relays: Histogram,
}

impl State {
    fn new() -> Self {
        Self {
            players: AtomicU32::new(0),
            trouble: Mutex::default(),
            threads: Mutex::default(),
            bytes: AtomicU64::new(0),
            columns: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            sends: Mutex::default(),
            relays: Mutex::default(),
            settled: Mutex::new(Instant::now()),
            readings: Mutex::default(),
        }
    }

    /// Reads trvd's counts, those of the world `name` and its thread among them.
    fn read(&self, shared: &Shared, name: &str) {
        if Instant::now() < *lock(&self.settled) {
            return;
        }
        let metrics = crate::operations::metrics(shared);
        let is = |worlds: &Vec<String>| worlds.iter().any(|world| world == name);
        let thread = metrics.threads.into_iter().find(|row| is(&row.worlds));
        let mut thread = thread.map_or(metrics.store, |row| row.thread);
        thread.jobs.clear();
        let reading = Reading {
            at: Instant::now(),
            process: process_time().unwrap_or_default(),
            crowd: (lock(&self.threads).iter())
                .filter_map(|task| thread_time(task))
                .sum(),
            memory_mb: resident_mb().unwrap_or_default(),
            thread,
            world: metrics.worlds.into_iter().find(|world| world.name == name),
            bytes: self.bytes.load(Relaxed),
            columns: self.columns.load(Relaxed),
            dropped: self.dropped.load(Relaxed),
            relays: lock(&self.relays).clone(),
        };
        let mut readings = lock(&self.readings);
        readings.push_back(reading);
        if readings.len() > BENCH_SECONDS_MAX as usize + 1 {
            readings.pop_front();
        }
    }

    /// What happened over the last `seconds`, or since the players settled when that is less.
    fn window(&self, seconds: u32) -> Option<BenchWindow> {
        let readings = lock(&self.readings);
        let back = readings.len().checked_sub(seconds as usize + 1);
        Some(window(readings.get(back.unwrap_or(0))?, readings.back()?)).flatten()
    }

    /// The player `entity` told its world that it is at `position`; `None` when it had no room.
    fn told(&self, entity: u64, position: Option<[f32; 3]>) {
        let Some(position) = position else {
            self.dropped.fetch_add(1, Relaxed);
            return;
        };
        let mut all = lock(&self.sends);
        let sends = all.entry(entity).or_default();
        if sends.len() == SENDS {
            sends.pop_front();
        }
        sends.push_back((position.map(f32::to_bits), Instant::now()));
    }

    /// The messages of a frame that came at the client's end of a player who was told of the players
    /// `known` before. Its first sight of another tells where that one stood a while ago, so only
    /// the moves after it are timed.
    fn received(&self, known: &mut HashSet<u64>, messages: &[RawMessage]) {
        let now = Instant::now();
        let (mut columns, mut moves) = (0, Vec::new());
        for message in messages {
            if message.type_id == wire::WorldMapData::TYPE_ID {
                columns += 1;
            } else if let Some((entity, at, _)) = reading::parse_transform_update(message)
                && !known.insert(entity)
            {
                moves.push((entity, at.map(f32::to_bits)));
            }
        }
        self.columns.fetch_add(columns, Relaxed);
        if moves.is_empty() {
            return;
        }
        let took: Vec<Duration> = {
            let sends = lock(&self.sends);
            let sent = |&(entity, at): &(u64, [u32; 3])| {
                let sent = sends.get(&entity)?.iter().rev().find(|sent| sent.0 == at)?;
                Some(now.saturating_duration_since(sent.1))
            };
            moves.iter().filter_map(sent).collect()
        };
        let mut relays = lock(&self.relays);
        took.into_iter()
            .for_each(|took| relays.record_duration(took));
    }
}

/// Dry land some way out of `spawn`, which mobs keep away from; `None` where there is none.
fn hunting_ground(ground: &AdventureGround, spawn: Position) -> Option<[f32; 3]> {
    (0..16).find_map(|n| {
        let angle = n as f32 / 16.0 * std::f32::consts::TAU;
        let x = spawn.x + 160.0 * angle.sin();
        let z = spawn.z + 160.0 * angle.cos();
        let (bx, bz) = (x.floor() as i32, z.floor() as i32);
        let height = ground.height(bx, bz);
        (height > ground.water_top(bx, bz)).then_some([x, height as f32 + 2.0, z])
    })
}

/// What trvd did between two readings; `None` when they are the same one.
fn window(from: &Reading, to: &Reading) -> Option<BenchWindow> {
    let seconds = (to.at - from.at).as_secs_f64();
    if seconds <= 0.0 {
        return None;
    }
    let percent = |part: Duration| part.as_secs_f64() / seconds * 100.0;
    let ms = |ns: Option<u64>| ns.map(|ns| ns as f64 / 1e6);
    let crowd = to.crowd.saturating_sub(from.crowd);
    let (was, is) = (&from.thread, &to.thread);
    let busy = is.busy_ns().saturating_sub(was.busy_ns()) as f64;
    let thinks = is.think.since(&was.think);
    let late = is.think_overruns.saturating_sub(was.think_overruns) as f64;
    let relays = to.relays.since(&from.relays);
    let lost = |reading: &Reading| {
        let sent = reading.world.as_ref().map(|world| &world.traffic);
        let sent = sent.map_or(0, |sent| {
            sent.world.dropped + sent.world.closed + sent.map.dropped + sent.map.closed
        });
        reading.dropped + sent
    };
    let world = to.world.as_ref();
    let mut window = BenchWindow {
        seconds,
        verdict: BenchVerdict::Smooth,
        players: world.map_or(0, |world| world.players),
        mobs: world.map_or(0, |world| world.mobs),
        mobs_awake: world.map_or(0, |world| world.mobs_awake),
        cpu_percent: percent(
            to.process
                .saturating_sub(from.process)
                .saturating_sub(crowd),
        ),
        crowd_cpu_percent: percent(crowd),
        world_thread_percent: busy / (is.at_ns.saturating_sub(was.at_ns)).max(1) as f64 * 100.0,
        think_p99_ms: ms(thinks.percentile(99.0)).unwrap_or(0.0),
        late_percent: late / thinks.count.max(1) as f64 * 100.0,
        relay_p50_ms: ms(relays.percentile(50.0)),
        relay_p99_ms: ms(relays.percentile(99.0)),
        sent_kb_s: (to.bytes - from.bytes) as f64 / 1000.0 / seconds,
        columns_s: (to.columns - from.columns) as f64 / seconds,
        dropped: lost(to).saturating_sub(lost(from)),
        memory_mb: to.memory_mb,
    };
    window.verdict = verdict(&window);
    Some(window)
}

/// How the world bore it: a think every 40 ms is what every move, hit and mob waits for.
fn verdict(window: &BenchWindow) -> BenchVerdict {
    let relay = window.relay_p99_ms.unwrap_or(0.0);
    let past = |late: f64, think: f64, busy: f64| {
        window.late_percent > late
            || window.think_p99_ms > think
            || window.world_thread_percent > busy
    };
    // Falling behind shows in every other move, one hitch in the slowest alone.
    let behind = window.relay_p50_ms.is_some_and(|relay| relay > 100.0);
    if window.dropped > 0 || behind || past(5.0, 120.0, 90.0) {
        BenchVerdict::Overloaded
    } else if relay > 100.0 || past(0.5, 40.0, 60.0) {
        BenchVerdict::Strained
    } else {
        BenchVerdict::Smooth
    }
}

/// The processor time trvd took so far; `None` where the system does not tell.
fn process_time() -> Option<Duration> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    // Past the name, which may hold spaces: user and system time, in hundredths of a second.
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace().skip(11);
    let mut ticks = || fields.next()?.parse::<u64>().ok();
    Some(Duration::from_millis((ticks()? + ticks()?) * 10))
}

/// The processor time the thread of the folder `task` took so far.
fn thread_time(task: &std::path::Path) -> Option<Duration> {
    let ran = std::fs::read_to_string(task.join("schedstat")).ok()?;
    Some(Duration::from_nanos(ran.split(' ').next()?.parse().ok()?))
}

fn resident_mb() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))?;
    Some(line.split_whitespace().next()?.parse::<u64>().ok()? / 1024)
}

/// The players of a test and the task that brings them and takes them away.
struct Crowd {
    shared: Arc<Shared>,
    plan: Arc<Plan>,
    state: Arc<State>,
    /// The crowd's own threads.
    on: Handle,
    /// How many sessions it numbered.
    next: u64,
    players: Vec<Player>,
}

/// One of them, in the world.
struct Player {
    account: AccountId,
    /// Ends it.
    stop: CancellationToken,
    /// What it does until then; over once it left.
    life: tokio::task::JoinHandle<()>,
}

impl Crowd {
    /// Keeps the world at the goal's players until none are wanted, the time is up or trvd stops.
    async fn play(mut self, mut goals: watch::Receiver<Goal>) {
        let mut second = tokio::time::interval(Duration::from_secs(1));
        second.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let shutdown = self.shared.shutdown.clone();
        loop {
            let goal = *goals.borrow_and_update();
            let over = shutdown.is_cancelled() || Instant::now() >= goal.ends;
            let wanted = if over { 0 } else { goal.players as usize };
            let (here, stuck) = (self.players.len(), lock(&self.state.trouble).is_some());
            if wanted == 0 {
                // All stop at once, so that a world they overloaded lets them go.
                self.players.iter().for_each(|player| player.stop.cancel());
            }
            if here > wanted {
                self.shrink(here - (here - wanted).min(AT_ONCE)).await;
            } else if here < wanted && !stuck {
                self.grow(wanted.min(here + AT_ONCE)).await;
            } else if wanted == 0 {
                break;
            } else {
                tokio::select! {
                    _ = goals.changed() => {}
                    () = shutdown.cancelled() => {}
                    _ = second.tick() => self.state.read(&self.shared, &self.plan.name),
                }
                continue;
            }
            // Another head count, another measurement, once those who came have settled.
            let came = self.players.len() > here;
            let settle = if came {
                self.plan.settle
            } else {
                Duration::ZERO
            };
            *lock(&self.state.settled) = Instant::now() + settle;
            let here = u32::try_from(self.players.len()).unwrap_or(u32::MAX);
            self.state.players.store(here, Relaxed);
            lock(&self.state.readings).clear();
        }
        let wiped = (self.shared.store).call(|store| store.wipe_bench_accounts());
        match wiped.await {
            Ok(Ok(wiped)) => info!(world = %self.plan.world, wiped, "the load test is over"),
            Ok(Err(error)) => warn!(%error, "the load test's accounts were not wiped"),
            Err(_) => {}
        }
    }

    /// Brings players in until there are `wanted`; one that cannot come is the test's trouble, and
    /// none follow it.
    async fn grow(&mut self, wanted: usize) {
        let count = u32::try_from(wanted).unwrap_or(u32::MAX);
        let accounts = self
            .shared
            .store
            .call(move |store| store.bench_accounts(count));
        let accounts = match accounts.await {
            Ok(Ok(accounts)) => accounts,
            Ok(Err(error)) => return self.trouble(format!("no accounts for it: {error}")),
            Err(gone) => return self.trouble(gone.to_string()),
        };
        // Those here hold the first accounts, or others when some left out of turn.
        let held: Vec<AccountId> = self.players.iter().map(|player| player.account).collect();
        let free = accounts.into_iter().enumerate();
        let free: Vec<_> = free
            .filter(|(_, account)| !held.contains(account))
            .collect();
        let entries: Vec<_> = (free.into_iter())
            .map(|(n, account)| {
                self.next += 1;
                let session = SessionId(SESSION_BASE + self.next);
                self.enter(n, session, account)
            })
            .collect();
        for entered in join_all(entries).await {
            match entered {
                Ok(player) => self.players.push(player),
                Err(error) => self.trouble(error),
            }
        }
    }

    fn trouble(&self, error: String) {
        warn!(world = %self.plan.world, %error, "a load test's player cannot enter");
        *lock(&self.state.trouble) = Some(error);
    }

    /// Takes the last players out until `left` are left.
    async fn shrink(&mut self, left: usize) {
        let leaving = self.players.split_off(left);
        leaving.iter().for_each(|player| player.stop.cancel());
        let leaving = leaving.into_iter().map(|player| player.life);
        join_all(leaving).await;
    }

    /// Puts the `n`th player into the world on `account`, with its two connections, and sets it off.
    fn enter(
        &self,
        n: usize,
        session: SessionId,
        account: AccountId,
    ) -> impl Future<Output = Result<Player, String>> + use<> {
        let (shared, plan) = (Arc::clone(&self.shared), Arc::clone(&self.plan));
        let (state, on) = (Arc::clone(&self.state), self.on.clone());
        async move {
            let does = match plan.activity {
                BenchActivity::Mix if n % 4 < 2 => BenchActivity::Fight,
                BenchActivity::Mix if n % 4 == 2 => BenchActivity::Walk,
                BenchActivity::Mix => BenchActivity::Roam,
                all => all,
            };
            let level = move |store: &mut _, host: &mut host::WorldHost| {
                host.preset_level(store, account, LEVEL);
            };
            let gone = |gone: crate::store_actor::StoreGone| gone.to_string();
            shared.store.call_host(level).await.map_err(gone)?;
            let stop = CancellationToken::new();
            let line = Line {
                shared: &shared,
                on: &on,
                state: &state,
                stop: &stop,
            };
            let (outbox, reader) = host::outbox();
            let (map_outbox, map_reader) = host::map_outbox();
            let (feed, frames) = mpsc::unbounded_channel();
            let feed = (does != BenchActivity::Roam).then_some(feed);
            let lines =
                async { Ok::<_, io::Error>((line.open(feed).await?, line.open(None).await?)) };
            let (game_line, map_line) =
                (lines.await).map_err(|error| format!("no connection to itself: {error}"))?;
            let spec = PuppetSpec {
                account,
                world: Some(plan.world),
                name: Some(format!("Bench {}", n + 1)),
                visible: !plan.hidden && does != BenchActivity::Roam,
            };
            let seated = puppets::seat(&shared, session, spec, (outbox, Some(map_outbox))).await;
            let seated = seated.map_err(|error| {
                stop.cancel();
                error.to_string()
            })?;
            let (world, entity) = (plan.world, EntityId(seated.entity));
            plan.host
                .post_world(move |_, host| host.draw_distance(world, entity, DRAW_DISTANCE));
            let first = seated.direct.clone();
            shared.tracker.spawn(serve_game(
                game_line,
                (first, reader),
                (Arc::clone(&state), stop.clone()),
            ));
            let deflate = shared.map_deflate;
            shared.tracker.spawn(serve_map(
                map_line,
                (deflate, map_reader),
                (Arc::clone(&state), stop.clone()),
            ));
            let who = (session, account);
            let life = if does == BenchActivity::Roam {
                let rider = Rider::new(&seated, n, plan.ground.clone());
                on.spawn(rider.live(shared, who, seated, state, stop.clone()))
            } else {
                let speed = plan
                    .host
                    .call_world(move |_, host| host.foot_speed(session));
                let fights = does == BenchActivity::Fight;
                let extra = Extra {
                    frames,
                    blocks: plan.blocks.clone(),
                    speed: speed.await.ok().flatten().unwrap_or(WALK_SPEED),
                    home: plan.at.or(plan.hunt.filter(|_| fights)),
                    radius: 48.0,
                    fights,
                    told: Box::new(move |at| state.told(entity.0, at)),
                    stop: stop.clone(),
                };
                on.spawn(puppets::live(shared, who, seated, extra))
            };
            Ok(Player {
                account,
                stop,
                life,
            })
        }
    }
}

/// Where a client's end hands on the messages of each frame.
type Frames = mpsc::UnboundedSender<Vec<RawMessage>>;

/// What a player's connections are made of.
struct Line<'a> {
    shared: &'a Shared,
    on: &'a Handle,
    state: &'a Arc<State>,
    stop: &'a CancellationToken,
}

impl Line<'_> {
    /// A connection of trvd's to a client's end on loopback, which the crowd's threads read until
    /// the player leaves, and hand on to the player at `feed`.
    async fn open(&self, feed: Option<Frames>) -> io::Result<Conn> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let client = self.on.spawn(TcpStream::connect(listener.local_addr()?));
        let (server, from) = listener.accept().await?;
        let client = client.await.map_err(io::Error::other)??;
        if client.local_addr()? != from {
            return Err(io::Error::other("someone else connected"));
        }
        server.set_nodelay(true)?;
        let settings = ConnSettings {
            traffic: None,
            ..self.shared.conn.clone()
        };
        let codec = FrameCodec::new(&settings.keys.get(), libretrv_frame::Role::Client);
        let (state, stop) = (Arc::clone(self.state), self.stop.clone());
        self.on.spawn(async move {
            tokio::select! {
                () = stop.cancelled() => {}
                () = read(client, codec, &state, feed) => {}
            }
        });
        Ok(Conn::new(server, &settings, Role::World, None))
    }
}

/// A client's end: reads and takes apart all it is sent, as a client must.
async fn read(mut stream: TcpStream, mut codec: FrameCodec, state: &State, feed: Option<Frames>) {
    let mut buffer = BytesMut::with_capacity(64 * 1024);
    let mut known = HashSet::new();
    while let Ok(read @ 1..) = stream.read_buf(&mut buffer).await {
        state.bytes.fetch_add(read as u64, Relaxed);
        loop {
            match codec.decode(&mut buffer) {
                Ok(Some(segment)) => {
                    let split = libretrv_codec::split_messages(segment.payload);
                    let messages: Vec<RawMessage> =
                        split.filter_map(|split| split.message.ok()).collect();
                    state.received(&mut known, &messages);
                    if let Some(feed) = &feed {
                        // Nobody reads it any more once its player left.
                        let _ = feed.send(messages);
                    }
                }
                Ok(None) => break,
                Err(error) => {
                    warn!(%error, "a load test's client cannot read its connection");
                    return;
                }
            }
        }
    }
}

/// Sends a player what the world has for it, as the game connection of one in game does
/// ([`game::send_outbox`]): `first`, its join's own messages, then its outbox.
async fn serve_game(
    mut conn: Conn,
    (first, mut inbox): (Vec<RawMessage>, OutboxReader),
    (state, stop): (Arc<State>, CancellationToken),
) {
    conn.deflate_sends();
    let behind = inbox.fell_behind().clone();
    let serve = async {
        conn.send_packed(&first).await?;
        conn.in_game();
        let mut after = None;
        while let Some(frame) = game::next_frame(&mut inbox, after).await {
            game::send_outbox(&mut conn, &mut inbox, frame, &mut after).await?;
        }
        Ok::<_, crate::net::ConnError>(())
    };
    tokio::select! {
        () = stop.cancelled() => {}
        () = behind.cancelled() => state.lost(),
        served = serve => if served.is_err() { state.lost() },
    }
}

/// Sends a player its map columns, as its map-data connection does ([`mapdata::ready_frames`]).
async fn serve_map(
    mut conn: Conn,
    (deflate, mut inbox): (bool, OutboxReader),
    (state, stop): (Arc<State>, CancellationToken),
) {
    if deflate {
        conn.deflate_sends();
    }
    let behind = inbox.fell_behind().clone();
    let serve = async {
        while let Some(frame) = inbox.recv().await {
            let frames = mapdata::ready_frames(frame, Some(&mut inbox));
            let frames: Vec<&[RawMessage]> = frames.iter().map(Vec::as_slice).collect();
            conn.send_frames(&frames).await?;
        }
        Ok::<_, crate::net::ConnError>(())
    };
    tokio::select! {
        () = stop.cancelled() => {}
        () = behind.cancelled() => state.lost(),
        served = serve => if served.is_err() { state.lost() },
    }
}

impl State {
    /// A player's connection ended before the player left.
    fn lost(&self) {
        self.dropped.fetch_add(1, Relaxed);
    }
}

/// A player who rides far out, its own way, for the map it has made and sent.
struct Rider {
    ground: Option<Arc<AdventureGround>>,
    /// Where it entered.
    home: [f32; 3],
    at: [f32; 3],
    yaw: f32,
    goal: [f32; 2],
    seed: u64,
}

impl Rider {
    fn new(seated: &Seated, n: usize, ground: Option<Arc<AdventureGround>>) -> Self {
        let home = seated.position;
        Self {
            ground,
            home,
            at: home,
            yaw: 0.0,
            goal: [home[0], home[2]],
            seed: (n as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15),
        }
    }

    /// The next number of its random way in `[0, 1)`, xorshift64*.
    fn unit(&mut self) -> f32 {
        let mut x = self.seed;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.seed = x;
        (x.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 40) as f32 / (1u64 << 24) as f32
    }

    /// Rides on by a step, to another point of its ring once it is at one; its velocity.
    fn step(&mut self) -> [f32; 3] {
        let seconds = STEP.as_secs_f32();
        let way = |to: [f32; 2], at: [f32; 3]| [to[0] - at[0], to[1] - at[2]];
        if way(self.goal, self.at).map(f32::abs).iter().sum::<f32>() <= RIDE_SPEED * seconds {
            let angle = self.unit() * std::f32::consts::TAU;
            // Evenly over the ring's area.
            let [near, far] = RIDES.map(|reach| reach * reach);
            let away = (near + (far - near) * self.unit()).sqrt();
            self.goal = [
                self.home[0] + away * angle.sin(),
                self.home[2] + away * angle.cos(),
            ];
        }
        let way = way(self.goal, self.at);
        let left = way[0].hypot(way[1]).max(f32::EPSILON);
        let [vx, vz] = way.map(|k| k / left * RIDE_SPEED);
        self.yaw = vx.atan2(vz);
        let (x, z) = (self.at[0] + vx * seconds, self.at[2] + vz * seconds);
        let y = self.ground.as_ref().map_or(self.at[1], |ground| {
            let (x, z) = (x.floor() as i32, z.floor() as i32);
            (ground.height(x, z).max(ground.water_top(x, z)) + 1) as f32
        });
        self.at = [x, y, z];
        [vx, 0.0, vz]
    }

    /// Rides in its world until `stop`, telling where it is each step as a client does, then leaves.
    async fn live(
        mut self,
        shared: Arc<Shared>,
        (session, account): (SessionId, AccountId),
        seated: Seated,
        state: Arc<State>,
        stop: CancellationToken,
    ) {
        let (gate, entity, host) = (TickGate::default(), seated.entity, seated.host);
        // The crowd's steps spread over the period.
        let first = Instant::now() + STEP.mul_f32(self.unit());
        let mut steps = tokio::time::interval_at(first, STEP);
        steps.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = stop.cancelled() => break,
                _ = steps.tick() => {}
            }
            let was = self.yaw;
            let update = MovementUpdate {
                velocity: self.step(),
                position: self.at,
                time: first.elapsed().as_secs_f64(),
                interval: STEP.as_secs_f32(),
            };
            let tick = gate.tick(session, &update);
            state.told(entity, tick.is_some().then_some(self.at));
            if let Some(tick) = tick {
                host.post_tick(tick);
            }
            if self.yaw != was {
                let yaw = self.yaw;
                let turn = vec![protocol::rotation_local(entity, yaw)];
                host.post_world(move |_, world| {
                    world.face(session, yaw);
                    world.relay(session, vec![(turn, Delivery::Reliable)]);
                });
            }
        }
        puppets::unseat(&shared, &host, (session, account), Some(seated.seat)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each rides at its speed within the ring it goes to, never resting.
    #[test]
    fn riders_keep_to_their_ring() {
        for n in 0..8 {
            let home = [100.0, 41.0, -50.0];
            let mut rider = Rider {
                ground: None,
                home,
                at: home,
                yaw: 0.0,
                goal: [home[0], home[2]],
                seed: n + 1,
            };
            let mut out = 0.0_f32;
            for _ in 0..3_000 {
                let was = rider.at;
                rider.step();
                let went = (rider.at[0] - was[0]).hypot(rider.at[2] - was[2]);
                assert!(
                    (went - RIDE_SPEED * STEP.as_secs_f32()).abs() < 0.01,
                    "{went}"
                );
                let away = (rider.at[0] - home[0]).hypot(rider.at[2] - home[2]);
                assert!(away <= RIDES[1] + RIDE_SPEED, "{away}");
                out = out.max(away);
            }
            assert!(out > RIDES[0], "{out}");
        }
    }

    /// The verdict turns with each of its signs.
    #[test]
    fn verdict_follows_the_worst_sign() {
        let calm = BenchWindow {
            seconds: 10.0,
            verdict: BenchVerdict::Smooth,
            players: 8,
            mobs: 0,
            mobs_awake: 0,
            cpu_percent: 300.0,
            crowd_cpu_percent: 100.0,
            world_thread_percent: 30.0,
            think_p99_ms: 10.0,
            late_percent: 0.0,
            relay_p50_ms: Some(5.0),
            relay_p99_ms: Some(20.0),
            sent_kb_s: 100.0,
            columns_s: 0.0,
            dropped: 0,
            memory_mb: 500,
        };
        assert_eq!(verdict(&calm), BenchVerdict::Smooth);
        let of = |change: fn(&mut BenchWindow)| {
            let mut window = calm.clone();
            change(&mut window);
            verdict(&window)
        };
        assert_eq!(of(|w| w.think_p99_ms = 45.0), BenchVerdict::Strained);
        assert_eq!(
            of(|w| w.world_thread_percent = 70.0),
            BenchVerdict::Strained
        );
        assert_eq!(of(|w| w.late_percent = 6.0), BenchVerdict::Overloaded);
        assert_eq!(of(|w| w.relay_p99_ms = Some(300.0)), BenchVerdict::Strained);
        assert_eq!(
            of(|w| w.relay_p50_ms = Some(300.0)),
            BenchVerdict::Overloaded
        );
        assert_eq!(of(|w| w.dropped = 1), BenchVerdict::Overloaded);
    }
}
