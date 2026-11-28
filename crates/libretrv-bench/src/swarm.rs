//! The players: a libretrv-client session per player on a task of its own, on the caller's tokio
//! runtime, logging in, walking ([`crate::walker`]) at the real client's cadence and counting
//! what it sees, and a thread of the swarm's own that samples every 200 ms how old each player's
//! view of each other player of its world is.
//!
//! Every transform trvd relays carries the tag of its `MovementUpdate` ([`Walker::movement`]),
//! which the mover's ring of its last 256 sends (about 52 s) resolves to the instant it went. An
//! observer keeps, per mover, the send instant of the newest it received, and its receipt latency
//! is the same match's receive time minus that instant. The sampler reads those instants on its
//! own clock whether receipts come or not, so a backlog or a relay replaced or dropped shows as
//! age: the staleness. `Confirm` and the world `Ping` answers are matched first in, first out.
//! Players are indices: no account id, ticket or health value is kept.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::{Result, ensure};
use libretrv_admin::results::Histogram;
use libretrv_client::{
    ClientConfig, ClientError, Event, FramingKeys, Logout, NetEvent, NetParam, Session,
    TestIdentity, Traffic, Vec3,
};
use libretrv_world::AdventureGround;
use libretrv_world::stream::{STREAM_RADIUS, stream_offsets, within_reach};
use serde::Serialize;
use tokio::sync::{Semaphore, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::walker::{Walk, Walker, tag_of};

/// The client's world ping, `(f64 client clock, f64 0.0)`, and trvd's answer of the same name;
/// `FinishPing` closes the answer. Field 4 of both, 84 (OBSERVED, docs/research/s7-net-events.md
/// section 5.1).
const PING: &str = "Ping";
const FINISH_PING: &str = "FinishPing";
const PING_CONSTANT: u32 = 84;
const PING_PERIOD: Duration = Duration::from_millis(204);
/// The facing and keys, `(f32 0.0, f32 yaw, int keys, f32 1.0, f32 0.0)`, field 4 18, every
/// 0.25 s changed or not (OBSERVED, section 5.3).
const SET_INPUT: &str = "SetInput";
const SET_INPUT_CONSTANT: u32 = 18;
const INPUT_PERIOD: Duration = Duration::from_millis(250);
/// trvd's answer to each `MovementUpdate`, and the velocity it relays of a player, a mob, a
/// bullet or a loot cube.
const CONFIRM: &str = "Confirm";
const SET_VELOCITY: &str = "SetVelocity";
/// What a hit or a move by trvd would bring the player; none is expected while it hovers.
const DAMAGE_RECEIVED: &str = "DamageReceived";
const SET_HEALTH_LOCAL: &str = "SetHealthLocal";
const TELEPORT_TO: &str = "TeleportTo";
/// trvd answers `AUTH_PING` with the client's clock plus this.
const AS_PING_LEAD: f64 = 0.010;

/// Most logins at once.
const LOGINS: usize = 8;
/// Between a failed login and its one retry.
const RETRY: Duration = Duration::from_secs(2);
/// How long a stopped player still reads, so that the last answers arrive.
const SETTLE: Duration = Duration::from_millis(500);
/// How often the sampler looks, and how many pairs of one world at most.
const SAMPLE_PERIOD: Duration = Duration::from_millis(200);
const MAX_PAIRS: usize = 4096;
/// The longest an explorer stands at a hop for its ground.
pub const HOP_WAIT: Duration = Duration::from_secs(30);
/// A pair's view this old counts as silent, in nanoseconds.
const SILENT: u64 = 2_500_000_000;
/// The ticker whose lateness is the players' runtime's own lag.
const TICK: Duration = Duration::from_millis(10);
/// The first Glyph id of the bench's accounts: an obviously made-up range.
const FIRST_GLYPH: u64 = 900_000_000_800_001;

/// The Glyph id of player `index`'s account.
pub fn glyph(index: usize) -> u64 {
    FIRST_GLYPH + index as u64
}

/// What the players log in to and how they walk.
#[derive(Clone)]
pub struct Plan {
    /// The bench trvd's AS: a loopback address.
    pub target: SocketAddr,
    /// The framing keys and version string of its install's profile.
    pub keys: FramingKeys,
    pub version: String,
    /// The world each player was assigned to, by the run's world index.
    pub worlds: Vec<usize>,
    pub walk: Walk,
    /// The run's seed, which each player's walk and the sampled pairs follow.
    pub seed: u64,
    /// The ground of each world by the run's world index, whose edge the rays stop at
    /// ([`Walk::rays`], [`crate::walker::edge_of`]) and whose surface ground walkers stand on
    /// ([`Walk::ground`]); none for a flat world or without either.
    pub grounds: Vec<Option<Arc<AdventureGround>>>,
}

/// Where a player is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    #[default]
    Seated,
    LoggingIn,
    /// In game, hopping over the pre-explore points before it walks.
    Exploring,
    InGame,
    Left,
    Failed,
}

/// One player's numbers, counted since it was seated; times in nanoseconds.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Numbers {
    /// The world it was assigned to.
    pub world: usize,
    pub state: State,
    /// Logins tried, and how long the one that got in took.
    pub login_attempts: u32,
    pub login: Option<u64>,
    /// `MovementUpdate`s sent, and those with a velocity trvd tells the others (its default
    /// `network.velocity_deadband`).
    pub updates: u64,
    pub moving_updates: u64,
    /// How late each update went against its schedule.
    pub pacing_lag: Histogram,
    /// Round trips of `Confirm`, the world `Ping` and the AS ping.
    pub confirm: Histogram,
    pub world_ping: Histogram,
    pub as_ping: Histogram,
    /// The age of the newest transform it held of each other player when the sampler looked,
    /// and how many of those samples were over 2.5 s.
    pub staleness: Histogram,
    pub silent: u64,
    /// Transforms of other players, their latency when they matched a send, and those that
    /// matched none.
    pub transforms: u64,
    pub receipt: Histogram,
    pub unmatched: u64,
    /// Other players' `SetVelocity`, arrivals, and transforms and `SetVelocity` of players of
    /// another world.
    pub velocities: u64,
    pub arrivals: u64,
    pub foreign: u64,
    /// Entities spawned, and the transforms and `SetVelocity` of entities that are no player:
    /// mobs, bullets, loot.
    pub spawned: u64,
    pub mob_moves: u64,
    pub mob_velocities: u64,
    /// Map columns and their bytes, and the time from in game to the first.
    pub columns: u64,
    pub column_bytes: u64,
    pub first_column: Option<u64>,
    /// Once a second from the first column on: the columns held within stream reach, and the
    /// columns in reach, summed; their ratio is the coverage.
    pub held: u64,
    pub in_reach: u64,
    /// `DamageReceived`, `SetHealthLocal` and `TeleportTo` naming its own entity: counts only.
    pub damage: u64,
    pub health: u64,
    pub teleports: u64,
    /// `Disconnected` events, events the client dropped, and the error that ended it.
    pub disconnects: u64,
    pub events_dropped: u64,
    pub error: Option<String>,
    pub traffic: Traffic,
}

/// Every player's numbers at one moment.
#[derive(Debug, Clone, Serialize)]
pub struct Reading {
    /// When they were read, in nanoseconds since the swarm began.
    pub at: u64,
    pub players: Vec<Numbers>,
    /// How late a 10 ms ticker on the players' runtime woke.
    pub ticker: Histogram,
}

/// A send of a player's, by its tag.
#[derive(Debug, Clone, Copy, Default)]
struct Sent {
    /// Nanoseconds since the swarm began, plus 1; 0 for none.
    at: u64,
    position: [u32; 3],
}

/// What the players' tasks and the sampler share of one player.
struct Seat {
    world: usize,
    /// Its entity once in game, else 0.
    entity: AtomicU64,
    playing: AtomicBool,
    sends: Mutex<[Sent; 256]>,
    /// By other player: the send instant ([`Sent::at`]) of the newest transform of it received.
    newest: Box<[AtomicU64]>,
    numbers: Mutex<Numbers>,
}

struct Board {
    epoch: Instant,
    seats: Vec<Seat>,
    running: AtomicBool,
    /// Holds the explorers at their hops.
    paused: AtomicBool,
    ticker: Mutex<Histogram>,
    /// How many times every player started its ray again from the spawn
    /// ([`Swarm::restart_rays`]).
    rays: AtomicU64,
}

impl Board {
    /// `at` as [`Sent::at`] counts it.
    fn ns(&self, at: Instant) -> u64 {
        nanos(at.saturating_duration_since(self.epoch)) + 1
    }
}

/// The players of one run.
pub struct Swarm {
    plan: Arc<Plan>,
    board: Arc<Board>,
    logins: Arc<Semaphore>,
    /// Each joined player's stop and task, by index.
    players: BTreeMap<usize, (watch::Sender<bool>, JoinHandle<()>)>,
    sampler: Option<std::thread::JoinHandle<()>>,
}

impl Swarm {
    /// Seats the plan's players, none logged in yet, and starts the sampler's thread and the
    /// ticker. Call it on the runtime the players are to run on. Refuses a target that is not
    /// loopback, or the live server's AS port 6560.
    pub fn new(plan: Plan) -> Result<Self> {
        let target = plan.target;
        ensure!(
            target.ip().is_loopback() && target.port() != 6560,
            "the players log in to the bench's own trvd on loopback only, not {target}"
        );
        let runtime = tokio::runtime::Handle::try_current()?;
        let players = plan.worlds.len();
        let seats = plan.worlds.iter().map(|&world| Seat {
            world,
            entity: AtomicU64::new(0),
            playing: AtomicBool::new(false),
            sends: Mutex::new([Sent::default(); 256]),
            newest: (0..players).map(|_| AtomicU64::new(0)).collect(),
            numbers: Mutex::new(Numbers {
                world,
                ..Numbers::default()
            }),
        });
        let board = Arc::new(Board {
            epoch: Instant::now(),
            seats: seats.collect(),
            running: AtomicBool::new(true),
            paused: AtomicBool::new(false),
            ticker: Mutex::default(),
            rays: AtomicU64::new(0),
        });
        let sampled = Arc::clone(&board);
        let seed = plan.seed;
        let sampler = std::thread::Builder::new()
            .name("bench-sampler".to_owned())
            .spawn(move || sample(&sampled, seed))?;
        runtime.spawn(tick(Arc::clone(&board)));
        Ok(Self {
            plan: Arc::new(plan),
            board,
            logins: Arc::new(Semaphore::new(LOGINS)),
            players: BTreeMap::new(),
            sampler: Some(sampler),
        })
    }

    /// Logs player `index` in and walks it until [`Swarm::stop`], on a task of its own; at most
    /// 8 players log in at once. Each player joins once.
    pub fn join(&mut self, index: usize) {
        self.explore(index, Vec::new());
    }

    /// Logs player `index` in as [`Swarm::join`] does, but has it hop first over `hops`, offsets
    /// from its world's spawn, for trvd to make their ground: it stands at each until 95 % of
    /// the columns in stream reach have come, or 30 s, and goes on only while the swarm is not
    /// paused. Then it walks.
    pub fn explore(&mut self, index: usize, hops: Vec<[f32; 2]>) {
        let (plan, board) = (Arc::clone(&self.plan), Arc::clone(&self.board));
        let (logins, (stop, stopped)) = (Arc::clone(&self.logins), watch::channel(false));
        let task = tokio::spawn(play(plan, board, index, logins, stopped, hops.into()));
        self.players.insert(index, (stop, task));
    }

    /// Has every player in game start its ray again from its world's spawn at once
    /// ([`crate::walker::Walk::rays`]): a step's players all move together.
    pub fn restart_rays(&self) {
        self.board.rays.fetch_add(1, Relaxed);
    }

    /// Holds the explorers at their hops while `paused`: the store thread is busy.
    pub fn pause(&self, paused: bool) {
        self.board.paused.store(paused, Relaxed);
    }

    /// Each player's state now.
    pub fn states(&self) -> Vec<State> {
        let seats = self.board.seats.iter();
        seats.map(|seat| lock(&seat.numbers).state).collect()
    }

    /// Stops the players of `indices` as [`Swarm::stop`] stops them all, all at once.
    pub async fn leave(&mut self, indices: std::ops::Range<usize>) {
        let leaving: Vec<_> = indices
            .filter_map(|index| self.players.remove(&index))
            .collect();
        for (stop, _) in &leaving {
            stop.send_replace(true);
        }
        for (_, task) in leaving {
            let _ = task.await;
        }
    }

    /// The players in game now.
    pub fn playing(&self) -> usize {
        let seats = self.board.seats.iter();
        seats.filter(|seat| seat.playing.load(Relaxed)).count()
    }

    /// Every player's numbers now.
    pub fn reading(&self) -> Reading {
        self.reader().reading()
    }

    /// What reads the players' numbers from another thread: the sampler's.
    pub fn reader(&self) -> Reader {
        Reader(Arc::clone(&self.board))
    }

    /// Stops every player: one still logging in gives up, and one in game sends nothing more,
    /// reads on for 0.5 s so that the last answers arrive, and logs out as the game's exit does.
    /// Then the sampler stops; returns the last reading.
    pub async fn stop(mut self) -> Reading {
        self.leave(0..self.board.seats.len()).await;
        self.board.running.store(false, Relaxed);
        if let Some(sampler) = self.sampler.take() {
            let _ = tokio::task::spawn_blocking(move || sampler.join()).await;
        }
        self.reading()
    }
}

/// Reads the players' numbers, from any thread ([`Swarm::reader`]).
#[derive(Clone)]
pub struct Reader(Arc<Board>);

impl Reader {
    /// Every player's numbers now.
    pub fn reading(&self) -> Reading {
        let board = &self.0;
        Reading {
            at: board.ns(Instant::now()) - 1,
            players: board
                .seats
                .iter()
                .map(|seat| lock(&seat.numbers).clone())
                .collect(),
            ticker: lock(&board.ticker).clone(),
        }
    }
}

impl Drop for Swarm {
    fn drop(&mut self) {
        self.board.running.store(false, Relaxed);
    }
}

/// One player's task: logs in, walks until the swarm stops, then leaves.
async fn play(
    plan: Arc<Plan>,
    board: Arc<Board>,
    index: usize,
    logins: Arc<Semaphore>,
    mut stop: watch::Receiver<bool>,
    hops: VecDeque<[f32; 2]>,
) {
    let seat = &board.seats[index];
    lock(&seat.numbers).state = State::LoggingIn;
    // A stop gives up a login under way, and its session is dropped, as libretrv-client asks.
    let session = tokio::select! {
        biased;
        _ = stop.changed() => return,
        session = log_in(&plan, seat, index, &logins) => session,
    };
    let session = match session {
        Ok(session) => session,
        Err(error) => return fail(seat, &error),
    };
    let Some(mut player) = Player::new(&plan, &board, index, session, hops) else {
        return fail(seat, &ClientError::Ended);
    };
    match player.walk(&mut stop).await {
        Ok(()) => player.leave().await,
        Err(error) => fail(seat, &error),
    }
}

/// Logs player `index` in while it holds one of the `logins` permits, once more after 2 s if the
/// first try fails; it waits those 2 s without one.
async fn log_in(
    plan: &Plan,
    seat: &Seat,
    index: usize,
    logins: &Semaphore,
) -> Result<Session, ClientError> {
    let config = ClientConfig::new(TestIdentity::new(glyph(index))?, plan.version.clone());
    let target = plan.target.to_string();
    let mut attempt = 0;
    loop {
        attempt += 1;
        let permit = logins.acquire().await;
        lock(&seat.numbers).login_attempts = attempt;
        let began = Instant::now();
        let session = async {
            let mut session = Session::connect(&target, plan.keys.clone(), config.clone()).await?;
            session.login().await?;
            Ok(session)
        };
        match session.await {
            Ok(session) => {
                lock(&seat.numbers).login = Some(nanos(began.elapsed()));
                return Ok(session);
            }
            Err(error) if attempt > 1 => return Err(error),
            Err(_) => {
                drop(permit);
                tokio::time::sleep(RETRY).await;
            }
        }
    }
}

fn fail(seat: &Seat, error: &ClientError) {
    seat.playing.store(false, Relaxed);
    let mut numbers = lock(&seat.numbers);
    numbers.state = State::Failed;
    numbers.error = Some(error.to_string());
}

/// A player in game.
struct Player<'a> {
    plan: &'a Plan,
    board: &'a Board,
    seat: &'a Seat,
    session: Session,
    walker: Walker,
    own: u64,
    tag: u8,
    /// The velocity trvd last told the others of this player ([`velocity_due`]).
    told: Option<Vec3>,
    entered: Instant,
    /// When each update and each world ping still unanswered went.
    confirms: VecDeque<Instant>,
    pings: VecDeque<Instant>,
    /// The seat of each entity seen moving, until it leaves; `None` for one that is no player.
    seats: HashMap<u64, Option<usize>>,
    /// The map columns held, by origin, and how many lie in stream reach.
    held: HashSet<[i32; 2]>,
    in_reach: u64,
    /// The pre-explore hops left after the one it stands at, and when it got there.
    hops: VecDeque<[f32; 2]>,
    hopped: Instant,
    /// The ray restarts it followed ([`Swarm::restart_rays`]).
    rays: u64,
}

impl<'a> Player<'a> {
    /// Puts the player on the board; `None` without its entity.
    fn new(
        plan: &'a Plan,
        board: &'a Board,
        index: usize,
        session: Session,
        mut hops: VecDeque<[f32; 2]>,
    ) -> Option<Self> {
        let own = session.own_entity_id()?;
        let spawn = session.own_position().unwrap_or_default();
        let seat = &board.seats[index];
        seat.entity.store(own, Relaxed);
        seat.playing.store(true, Relaxed);
        let ground = plan.grounds.get(plan.worlds[index]).and_then(Option::clone);
        let mut walker =
            Walker::new(plan.walk, plan.seed, index, spawn).with_ground(ground.clone());
        // The world's players are dealt round the worlds: this one is its world's `nth`.
        let nth = index / plan.grounds.len().max(1);
        if plan.walk.rays && plan.walk.fresh && ground.is_some() {
            walker.fresh_out(nth, crate::plan::explore_reach(plan.walk.radius));
        } else if plan.walk.rays {
            let bearing = crate::walker::ray_bearing(nth);
            let from = [spawn.x, spawn.z];
            let stop = ground.as_deref().map_or(plan.walk.radius, |ground| {
                crate::walker::edge_of(ground, from, bearing)
            });
            walker.ray_out(bearing, stop);
        }
        let state = match hops.pop_front() {
            Some(first) => {
                walker.hop(first);
                State::Exploring
            }
            None => State::InGame,
        };
        lock(&seat.numbers).state = state;
        // The entry's columns came while the player entered, before the client hands out map
        // events; trvd holds them sent from the join on, so they count as held here too.
        let held = session
            .column_manifest()
            .unwrap_or_default()
            .iter()
            .map(|&(x, z)| [x, z])
            .collect();
        Some(Self {
            plan,
            board,
            seat,
            session,
            walker,
            own,
            tag: 0,
            told: None,
            entered: Instant::now(),
            confirms: VecDeque::new(),
            pings: VecDeque::new(),
            seats: HashMap::new(),
            held,
            in_reach: stream_offsets(STREAM_RADIUS).len() as u64,
            hops,
            hopped: Instant::now(),
            rays: board.rays.load(Relaxed),
        })
    }

    fn numbers(&self) -> MutexGuard<'a, Numbers> {
        lock(&self.seat.numbers)
    }

    /// Walks until the swarm stops: a `MovementUpdate` on its schedule, with the cadence a world
    /// `Ping` and a `SetInput` on theirs, reading every event in between.
    async fn walk(&mut self, stop: &mut watch::Receiver<bool>) -> Result<(), ClientError> {
        let cadence = self.plan.walk.cadence;
        let now = Instant::now();
        let never = now + Duration::from_secs(365 * 24 * 3600);
        let (mut walked, mut step) = (now, now + self.walker.interval(true));
        let mut ping = if cadence { now + PING_PERIOD } else { never };
        let mut input = now;
        let mut second = now + Duration::from_secs(1);
        loop {
            let due = step.min(ping).min(input).min(second);
            let polled = tokio::select! {
                biased;
                _ = stop.changed() => return Ok(()),
                polled = self.session.poll_event(due) => polled?,
            };
            if let Some(event) = polled {
                self.on_event(event).await?;
            }
            let now = Instant::now();
            let rays = self.board.rays.load(Relaxed);
            if rays != self.rays {
                self.rays = rays;
                self.walker.restart_ray();
            }
            if now >= step {
                let began = self.walker.advance(now - walked);
                self.step(now - step).await?;
                if began && !cadence {
                    self.input().await?;
                }
                walked = now;
                step = next_due(step, self.walker.interval(false), now);
            }
            if now >= ping {
                let ping_event = ping_form(PING, self.session.clock());
                self.session.send_net_event(&ping_event).await?;
                self.pings.push_back(now);
                ping = next_due(ping, PING_PERIOD, now);
            }
            if now >= input {
                self.input().await?;
                input = if cadence {
                    next_due(input, INPUT_PERIOD, now)
                } else {
                    never
                };
            }
            if now >= second {
                self.count_reach();
                self.hop_on(now);
                second = next_due(second, Duration::from_secs(1), now);
            }
        }
    }

    /// Sends the walk's step, its send on the ring first.
    async fn step(&mut self, lag: Duration) -> Result<(), ClientError> {
        let movement = self.walker.movement(self.tag);
        let now = Instant::now();
        lock(&self.seat.sends)[usize::from(self.tag)] = Sent {
            at: self.board.ns(now),
            position: bits(movement.position),
        };
        self.session.send_movement(&movement).await?;
        self.confirms.push_back(now);
        self.tag = self.tag.wrapping_add(1);
        let mut numbers = self.numbers();
        numbers.updates += 1;
        let due = velocity_due(self.told, movement.velocity);
        if due {
            self.told = Some(movement.velocity);
        }
        numbers.moving_updates += u64::from(due && movement.velocity != Vec3::default());
        numbers.pacing_lag.record_duration(lag);
        Ok(())
    }

    async fn input(&mut self) -> Result<(), ClientError> {
        let event = NetEvent {
            name: SET_INPUT.to_owned(),
            params: vec![
                NetParam::F32(0.0),
                NetParam::F32(self.walker.yaw()),
                NetParam::Int(self.walker.keys()),
                NetParam::F32(1.0),
                NetParam::F32(0.0),
            ],
            constant: Some(SET_INPUT_CONSTANT),
        };
        self.session.send_net_event(&event).await
    }

    async fn on_event(&mut self, event: Event) -> Result<(), ClientError> {
        let now = Instant::now();
        match event {
            Event::EntityMoved {
                entity_id,
                position: Some(position),
                is_self: false,
                ..
            } => self.moved(entity_id, position, now),
            Event::NetEvent {
                entity_id,
                name: Some(name),
                ..
            } => return self.net_event(entity_id, &name, now).await,
            Event::PingAnswered { clock: Some(clock) } => {
                let trip = self.session.clock() - (clock - AS_PING_LEAD);
                let trip = Duration::from_secs_f64(trip.max(0.0));
                self.numbers().as_ping.record_duration(trip);
            }
            Event::MapColumn { x, z, column, .. } => {
                self.held.insert([x, z]);
                let mut numbers = self.numbers();
                numbers.columns += 1;
                numbers.column_bytes += column.len() as u64;
                numbers
                    .first_column
                    .get_or_insert(nanos(now - self.entered));
            }
            Event::PlayerArrived { is_self: false, .. } => self.numbers().arrivals += 1,
            Event::EntitySpawned { is_self: false, .. } => self.numbers().spawned += 1,
            Event::EntityLeft { entity_id, .. } | Event::PlayerLeft { entity_id, .. } => {
                self.seats.remove(&entity_id);
            }
            Event::Disconnected { .. } => self.numbers().disconnects += 1,
            Event::EventsDropped { count } => self.numbers().events_dropped += count,
            _ => {}
        }
        Ok(())
    }

    /// The seat of `entity`, `None` for an entity that is no player. A player's entity is on the
    /// board before its first step, so before any transform or velocity of it.
    fn seat_of(&mut self, entity: u64) -> Option<usize> {
        let board = self.board;
        *self.seats.entry(entity).or_insert_with(|| {
            let mut seats = board.seats.iter();
            seats.position(|seat| seat.entity.load(Relaxed) == entity)
        })
    }

    /// Another entity's transform: a player's is matched to its send by the tag it carries.
    fn moved(&mut self, entity: u64, position: Vec3, now: Instant) {
        let board = self.board;
        let seat = self.seat_of(entity);
        let mut numbers = self.numbers();
        let Some(mover) = seat else {
            numbers.mob_moves += 1;
            return;
        };
        numbers.transforms += 1;
        numbers.foreign += u64::from(board.seats[mover].world != self.seat.world);
        let sent = lock(&board.seats[mover].sends)[usize::from(tag_of(position))];
        if sent.at == 0 || sent.position != bits(position) {
            numbers.unmatched += 1;
            return;
        }
        numbers
            .receipt
            .record(board.ns(now).saturating_sub(sent.at));
        self.seat.newest[mover].fetch_max(sent.at, Relaxed);
    }

    /// A net event of `entity`: the player's own answers matched to its sends, another player's
    /// `SetVelocity` told from a mob's.
    async fn net_event(
        &mut self,
        entity: Option<u64>,
        name: &str,
        now: Instant,
    ) -> Result<(), ClientError> {
        let own = entity == Some(self.own);
        let velocity = entity.filter(|_| name == SET_VELOCITY && !own);
        let mover = velocity.and_then(|entity| self.seat_of(entity));
        {
            let mut numbers = self.numbers();
            match name {
                CONFIRM if own => {
                    if let Some(sent) = self.confirms.pop_front() {
                        numbers.confirm.record_duration(now - sent);
                    }
                }
                PING if own => {
                    if let Some(sent) = self.pings.pop_front() {
                        numbers.world_ping.record_duration(now - sent);
                    }
                }
                SET_VELOCITY if !own => match mover {
                    Some(mover) => {
                        numbers.velocities += 1;
                        let world = self.board.seats[mover].world;
                        numbers.foreign += u64::from(world != self.seat.world);
                    }
                    None => numbers.mob_velocities += 1,
                },
                DAMAGE_RECEIVED if own => numbers.damage += 1,
                SET_HEALTH_LOCAL if own => numbers.health += 1,
                TELEPORT_TO if own => numbers.teleports += 1,
                _ => return Ok(()),
            }
        }
        if name == PING && own {
            // trvd reads neither value; the real client's are the server's clock and an idle
            // time, which no event hands out.
            let finish = ping_form(FINISH_PING, 0.0);
            return self.session.send_net_event(&finish).await;
        }
        Ok(())
    }

    /// Once a second, from the first column on: the columns held within stream reach of where
    /// the player stands. Those past the client's drop distance for the draw distance it reported
    /// are forgotten, as the real client drops them and trvd counts them dropped
    /// ([`libretrv_world::stream::drop_limit`]); those between are kept, not counted.
    fn count_reach(&mut self) {
        let traffic = self.session.traffic();
        let here = self.here();
        let limit = libretrv_world::stream::drop_limit(STREAM_RADIUS);
        self.held.retain(|&origin| {
            let (dx, dz) = (
                i64::from(origin[0]) - i64::from(here[0]),
                i64::from(origin[1]) - i64::from(here[1]),
            );
            dx * dx + dz * dz <= limit
        });
        let held = self.held_in_reach(here);
        let mut numbers = self.numbers();
        numbers.traffic = traffic;
        if numbers.first_column.is_some() {
            numbers.held += held;
            numbers.in_reach += self.in_reach;
        }
    }

    /// The origin of the column the player stands in.
    fn here(&self) -> [i32; 2] {
        let at = self.walker.movement(0).position;
        libretrv_world::column_origin(at.x.floor() as i32, at.z.floor() as i32)
    }

    /// How many of the columns held lie within stream reach of the column at `here`.
    fn held_in_reach(&self, here: [i32; 2]) -> u64 {
        let reach = |origin: &&[i32; 2]| within_reach(here, **origin, STREAM_RADIUS);
        self.held.iter().filter(reach).count() as u64
    }

    /// At a hop: on to the next once 95 % of the columns in reach have come, or 30 s passed, while
    /// the swarm is not paused; after the last one, the walk.
    fn hop_on(&mut self, now: Instant) {
        if !self.walker.hopping() || self.board.paused.load(Relaxed) {
            return;
        }
        let fetched = self.held_in_reach(self.here()) as f64 >= 0.95 * self.in_reach as f64;
        if !fetched && now - self.hopped < HOP_WAIT {
            return;
        }
        self.hopped = now;
        match self.hops.pop_front() {
            Some(next) => self.walker.hop(next),
            None => {
                self.walker.walk_on();
                self.numbers().state = State::InGame;
            }
        }
    }

    /// Leaves the sampled pairs, sends nothing more, reads on for [`SETTLE`], and logs out as the
    /// game's exit does.
    async fn leave(mut self) {
        self.seat.playing.store(false, Relaxed);
        let until = Instant::now() + SETTLE;
        while let Ok(Some(event)) = self.session.poll_event(until).await {
            if self.on_event(event).await.is_err() {
                break;
            }
        }
        let (seat, traffic) = (self.seat, self.session.traffic());
        self.session.logout(Logout::Exit).await;
        let mut numbers = lock(&seat.numbers);
        numbers.traffic = traffic;
        numbers.state = State::Left;
    }
}

/// `name (f64 value, f64 0.0)` with field 4 84: the world `Ping`'s form, and `FinishPing`'s.
fn ping_form(name: &str, value: f64) -> NetEvent {
    NetEvent {
        name: name.to_owned(),
        params: vec![NetParam::F64(value), NetParam::F64(0.0)],
        constant: Some(PING_CONSTANT),
    }
}

/// The deadline `period` after `due`, or `period` after `now` when the wake came that late: a
/// late wake sends once, not again at once to catch up.
pub(crate) fn next_due(due: Instant, period: Duration, now: Instant) -> Instant {
    let next = due + period;
    if next > now { next } else { now + period }
}

/// Every [`SAMPLE_PERIOD`] on its own clock until the swarm stops: for every pair of players of
/// a world, or [`MAX_PAIRS`] of them spread evenly when it has more, the age of the newest
/// transform the observer received of the mover.
fn sample(board: &Board, seed: u64) {
    let mut next = Instant::now();
    while board.running.load(Relaxed) {
        next = next_due(next, SAMPLE_PERIOD, Instant::now());
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
        let now = board.ns(Instant::now());
        let mut worlds: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (index, seat) in board.seats.iter().enumerate() {
            if seat.playing.load(Relaxed) {
                worlds.entry(seat.world).or_default().push(index);
            }
        }
        for players in worlds.values() {
            let pairs = players.len() * players.len().saturating_sub(1);
            let stride = pairs.div_ceil(MAX_PAIRS).max(1);
            let (offset, mut pair) = (seed as usize % stride, 0);
            for &observer in players {
                let seat = &board.seats[observer];
                let mut numbers = lock(&seat.numbers);
                for &mover in players.iter().filter(|&&mover| mover != observer) {
                    pair += 1;
                    if pair % stride != offset {
                        continue;
                    }
                    // From the observer's first transform of the mover on.
                    let sent = seat.newest[mover].load(Relaxed);
                    if sent == 0 {
                        continue;
                    }
                    let age = now.saturating_sub(sent);
                    numbers.staleness.record(age);
                    numbers.silent += u64::from(age > SILENT);
                }
            }
        }
    }
}

/// A 10 ms ticker on the players' runtime, its lateness counted, until the swarm stops.
async fn tick(board: Arc<Board>) {
    let mut next = Instant::now();
    while board.running.load(Relaxed) {
        next += TICK;
        tokio::time::sleep_until(next).await;
        lock(&board.ticker).record_duration(next.elapsed());
    }
}

/// Whether trvd tells the others a moving player's velocity `now`, `told` the last it told: at
/// the first, and past 1 block a second of difference (trvd's default
/// `network.velocity_deadband`; a smaller one tells more, so the count stays a floor).
fn velocity_due(told: Option<Vec3>, now: Vec3) -> bool {
    let Some(told) = told else {
        return true;
    };
    if now == Vec3::default() {
        return told != now;
    }
    let [dx, dy, dz] = [now.x - told.x, now.y - told.y, now.z - told.z];
    dx * dx + dy * dy + dz * dz > 1.0
}

fn bits(position: Vec3) -> [u32; 3] {
    [position.x, position.y, position.z].map(f32::to_bits)
}

pub(crate) fn nanos(time: Duration) -> u64 {
    u64::try_from(time.as_nanos()).unwrap_or(u64::MAX)
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
