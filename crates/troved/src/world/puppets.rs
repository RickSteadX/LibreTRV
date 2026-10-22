//! Puppets: players troved runs itself, for testing a world without a game client.
//!
//! A puppet enters a world through the world host like a real player ([`super::host::WorldHost`]):
//! it has an account, an entity, a position in trove-world and an outbox, so mobs see it, chase it
//! and hit it, and its strikes go through the same [`super::host::Strike`] path as a client's.
//! What the host sends it is read as a client would read it, and kept as a [`PuppetReport`]:
//! message counts by name, its health, the mobs it was shown and what became of them, and the hits
//! it dealt and took. The admin endpoint drives it (`trovectl puppet ...`, [`PuppetAction`]).
//!
//! A puppet is hidden by default: the real players of its world are not told of it, so a test
//! never shows them a player entity troved builds (the entry content's view of it,
//! [`crate::WorldEntryContent::others_entity`]: a built player's projected own entity or the
//! generic profile's others' view, else the minimal entity of [`crate::protocol::player_full_data`],
//! none of them tested on the real client). A visible one is shown
//! and moves for them like another player, under its `puppet.add` name when given, else its
//! account's display name, with the ability ids troved gives it as it gives a client's own entity.
//!
//! A puppet's account must be an allowed local account that is not in a world. Puppets live in
//! troved's memory only and end with it.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;
use tracing::{debug, info};
use trove_codec::RawMessage;
use trove_codec::generated::p1_103_455 as wire;
use trove_codec::typed::Message;
use trove_store::{AccountId, WorldId};
use trove_world::{EntityId, SessionId};

use super::actions::{FIRST_SWING, SWING_PERIOD};
use super::host::{self, Join, Seat, Strike, TickGate};
use super::net_event::{self, MovementUpdate, Param};
use crate::chat;
use crate::net::lock;
use crate::protocol;
use crate::server::Shared;

/// Puppets' sessions are numbered from here, far above the session registry's (which counts from
/// 1), so the two never meet in the world host.
const SESSION_BASE: u64 = 1 << 48;

/// Most puppets troved runs at once; ours.
pub(crate) const MAX_PUPPETS: usize = 8;

/// How often a puppet acts: moves a step, swings, looks for its target; ours.
const DRIVE: Duration = Duration::from_millis(100);

/// How often a moving puppet tells the world where it is: the real client's `MovementUpdate`
/// cadence, 5 a second (OBSERVED, s1-gameplay-messages section 3.1).
const MOVE_PERIOD: Duration = Duration::from_millis(200);

/// A puppet's walking speed, in blocks per second; ours, about a player's run.
const WALK_SPEED: f32 = 5.6;

/// A fighting or following puppet stops this near its target, in blocks; ours, inside the swing's
/// 3-block reach ([`host::SWING_REACH`]).
const CLOSE_IN: f32 = 1.8;

/// A fighting puppet seeks mobs this near, in blocks; ours.
const FIGHT_RANGE: f32 = 40.0;

/// Shortest time between two facings shown for a visible puppet: the client's cadence
/// (s7-net-events section 5.3).
const FACING_INTERVAL: Duration = Duration::from_millis(250);

/// A shot leaves this high above the puppet's feet, in blocks; ours.
const SHOT_HEIGHT: f32 = 1.5;

/// Most message names a puppet counts; more are counted as `(other)`; ours.
const MAX_NAMES: usize = 256;

/// Commands waiting for a puppet; ours.
const COMMANDS: usize = 8;

/// What `puppet.add` asks for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PuppetSpec {
    /// The local account the puppet plays: allowed, and not in a world.
    pub(crate) account: AccountId,
    /// The world it enters; the hub when `None`.
    pub(crate) world: Option<WorldId>,
    /// The name shown to the others when visible; the account's display name when `None`.
    pub(crate) name: Option<String>,
    /// Whether the real players of its world see it.
    pub(crate) visible: bool,
}

/// What a puppet is told to do (`puppet.act`). Angles are in degrees, yaw 0 facing +z and 90
/// facing +x, as the client's `SetInput` yaw.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PuppetAction {
    /// Walk to a point.
    Goto { to: [f32; 3] },
    /// Stand at a point at once.
    Teleport { to: [f32; 3] },
    /// Turn to a yaw.
    Face { yaw_degrees: f32 },
    /// Stop walking, attacking and fighting.
    Stop,
    /// Hold the basic attack for a while, swinging where it faces.
    Attack { seconds: f32 },
    /// Use a class ability once.
    Ability,
    /// Shoot once where it faces.
    Shoot,
    /// Seek the nearest living mob it was shown and fight it, then the next, until told to stop.
    Fight,
    /// Walk after an entity (a player or a mob).
    Follow { entity: u64 },
    /// Spawn mobs beside it, as an admin's `!spawn <mob> <count>`.
    Spawn { mob: String, count: usize },
    /// Remove the spawned mobs of its world, as `!despawn`.
    Despawn,
}

/// A mob as a puppet saw it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SeenMob {
    pub(crate) entity: u64,
    /// `WORLD_SPAWN_ENTITY` field 2.
    pub(crate) asset_path: Option<String>,
    /// Where the messages put it now.
    pub(crate) position: [f32; 3],
    /// Its distance from the puppet on the ground plane.
    pub(crate) distance: f32,
    /// Its health from the last `SetHealthLocal` or health update, if any came.
    pub(crate) health: Option<i64>,
    /// Whether it died (`PlayDyingEffects`), waiting for its removal.
    pub(crate) dying: bool,
}

/// A puppet's state and what it received.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PuppetReport {
    pub(crate) id: u32,
    pub(crate) account: AccountId,
    pub(crate) entity: u64,
    pub(crate) world: WorldId,
    pub(crate) visible: bool,
    pub(crate) position: [f32; 3],
    pub(crate) yaw_degrees: f32,
    /// What it is doing: `idle`, `walking`, `following`, `attacking`, `fighting`.
    pub(crate) mode: &'static str,
    /// Its health as a share of its maximum, in percent, when players have health.
    pub(crate) health_percent: Option<f32>,
    /// Hits it dealt (combat texts it got) and their damage in all.
    pub(crate) hits_dealt: u64,
    pub(crate) damage_dealt: i64,
    /// Mobs that died after it hit them.
    pub(crate) kills: u64,
    /// Hits it took from mobs.
    pub(crate) hits_taken: u64,
    /// The mobs it was shown that are still there, nearest first.
    pub(crate) mobs: Vec<SeenMob>,
    /// Messages received, by name (net events by event name, others by message type), most first.
    pub(crate) received: Vec<(String, u64)>,
    /// What the last action did, when it says more than the state shows.
    pub(crate) note: Option<String>,
}

/// Why a puppet request failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum PuppetError {
    #[error("no puppet {0}")]
    NotFound(u32),
    #[error("{0}")]
    Refused(String),
    #[error("troved is shutting down")]
    Gone,
}

impl fmt::Display for PuppetAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Goto { .. } => "goto",
            Self::Teleport { .. } => "teleport",
            Self::Face { .. } => "face",
            Self::Stop => "stop",
            Self::Attack { .. } => "attack",
            Self::Ability => "ability",
            Self::Shoot => "shoot",
            Self::Fight => "fight",
            Self::Follow { .. } => "follow",
            Self::Spawn { .. } => "spawn",
            Self::Despawn => "despawn",
        })
    }
}

/// The puppets of a running troved, held in [`crate::server::Shared`].
#[derive(Default)]
pub(crate) struct Puppets {
    board: Mutex<BTreeMap<u32, Handle>>,
    next: AtomicU32,
}

/// How the board reaches one puppet's task.
struct Handle {
    commands: mpsc::Sender<Command>,
    view: Arc<Mutex<View>>,
}

enum Command {
    Act(
        PuppetAction,
        oneshot::Sender<Result<Option<String>, String>>,
    ),
    Remove(oneshot::Sender<()>),
}

impl Puppets {
    /// Puts a puppet into its world (module docs) and reports it.
    pub(crate) async fn add(
        &self,
        shared: &Arc<Shared>,
        spec: PuppetSpec,
    ) -> Result<PuppetReport, PuppetError> {
        if lock(&self.board).len() >= MAX_PUPPETS {
            return Err(PuppetError::Refused(format!(
                "troved runs at most {MAX_PUPPETS} puppets"
            )));
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let session = SessionId(SESSION_BASE + u64::from(id));
        let entity = shared.next_entity_id();
        // Ids for what a generic profile's entity embeds, as a client's own entity gets them: the
        // others' view of the puppet names them.
        let embedded: Vec<u64> = (0..shared.content.embedded_entities())
            .map(|_| shared.next_entity_id())
            .collect();
        let account = spec.account;
        let visible = spec.visible;
        let shown_name = spec.name;
        let (outbox, reader) = host::outbox();
        let joined = shared
            .store
            .call_world(move |store, world| {
                let target = spec.world.or_else(|| world.registry().hub());
                let Some(target) = target else {
                    return Err("there is no hub".to_owned());
                };
                if world.session_of_account(account).is_some() {
                    return Err(format!("account {account} is in a world"));
                }
                let join = Join {
                    world: target,
                    session,
                    account,
                    entity: EntityId(entity),
                    outbox,
                    map: None,
                    seat: Seat::Puppet { visible },
                    embedded,
                    shown_name,
                };
                let direct = world.join(store, join).map_err(|error| error.to_string())?;
                let position = world
                    .registry()
                    .instance(target)
                    .and_then(|instance| instance.player(session))
                    .map(|view| [view.position.x, view.position.y, view.position.z])
                    .ok_or_else(|| "the puppet is not in its world".to_owned())?;
                Ok((target, direct, position, world.player_health()))
            })
            .await
            .map_err(|_| PuppetError::Gone)?
            .map_err(PuppetError::Refused)?;
        let (world, direct, position, max_health) = joined;
        let view = Arc::new(Mutex::new(View::new(position, max_health)));
        let now = Instant::now();
        {
            let mut seen = lock(&view);
            for message in &direct {
                seen.perceive(message, entity, now);
            }
        }
        let (commands, inbox) = mpsc::channel(COMMANDS);
        let puppet = Puppet {
            id,
            session,
            entity,
            account,
            visible,
            shared: Arc::clone(shared),
            reader,
            gate: TickGate::default(),
            view: Arc::clone(&view),
            mode: Mode::Idle,
            position,
            yaw: 0.0,
            moving: false,
            told_at: now,
            facing_told: None,
            started: now,
        };
        shared.tracker.spawn(puppet.run(inbox));
        lock(&self.board).insert(
            id,
            Handle {
                commands,
                view: Arc::clone(&view),
            },
        );
        info!(puppet = id, account = %account, world = %world, entity, visible, "puppet added");
        Ok(report(id, account, entity, world, visible, &view))
    }

    /// Has puppet `id` do `action`, and reports it.
    pub(crate) async fn act(
        &self,
        id: u32,
        action: PuppetAction,
    ) -> Result<PuppetReport, PuppetError> {
        let commands = self.commands(id)?;
        let (tx, rx) = oneshot::channel();
        commands
            .send(Command::Act(action, tx))
            .await
            .map_err(|_| PuppetError::NotFound(id))?;
        let note = rx.await.map_err(|_| PuppetError::NotFound(id))?;
        if let Err(refusal) = &note {
            return Err(PuppetError::Refused(refusal.clone()));
        }
        let report = self.report(id).await?;
        Ok(report)
    }

    /// Reports puppet `id`.
    pub(crate) async fn report(&self, id: u32) -> Result<PuppetReport, PuppetError> {
        let board = lock(&self.board);
        let handle = board.get(&id).ok_or(PuppetError::NotFound(id))?;
        Ok(lock(&handle.view).report(id))
    }

    /// Reports every puppet, by id.
    pub(crate) async fn list(&self) -> Vec<PuppetReport> {
        let board = lock(&self.board);
        board
            .iter()
            .map(|(id, handle)| lock(&handle.view).report(*id))
            .collect()
    }

    /// Takes puppet `id` out of its world; reports it as it was last.
    pub(crate) async fn remove(&self, id: u32) -> Result<PuppetReport, PuppetError> {
        let handle = lock(&self.board)
            .remove(&id)
            .ok_or(PuppetError::NotFound(id))?;
        let (tx, rx) = oneshot::channel();
        if handle.commands.send(Command::Remove(tx)).await.is_ok() {
            let _ = rx.await;
        }
        let report = lock(&handle.view).report(id);
        info!(puppet = id, "puppet removed");
        Ok(report)
    }

    fn commands(&self, id: u32) -> Result<mpsc::Sender<Command>, PuppetError> {
        lock(&self.board)
            .get(&id)
            .map(|handle| handle.commands.clone())
            .ok_or(PuppetError::NotFound(id))
    }
}

fn report(
    id: u32,
    account: AccountId,
    entity: u64,
    world: WorldId,
    visible: bool,
    view: &Mutex<View>,
) -> PuppetReport {
    let mut view = lock(view);
    view.identity = Some((account, entity, world, visible));
    view.report(id)
}

/// What a puppet does between commands.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    Idle,
    Walk { to: [f32; 3] },
    Follow { entity: u64 },
    Attack { until: Instant, next: Instant },
    Fight { next: Instant },
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Walk { .. } => "walking",
            Self::Follow { .. } => "following",
            Self::Attack { .. } => "attacking",
            Self::Fight { .. } => "fighting",
        }
    }
}

/// A mob as a puppet keeps it.
#[derive(Debug, Clone)]
struct Seen {
    asset_path: Option<String>,
    /// Where it was at `at`, and how it moved since.
    origin: [f32; 3],
    velocity: [f32; 3],
    at: Instant,
    health: Option<i64>,
    dying: bool,
    /// Whether this puppet hit it.
    hit: bool,
}

impl Seen {
    fn position(&self, now: Instant) -> [f32; 3] {
        let elapsed = now.saturating_duration_since(self.at).as_secs_f32();
        let [x, y, z] = self.origin;
        let [vx, vy, vz] = self.velocity;
        [x + vx * elapsed, y + vy * elapsed, z + vz * elapsed]
    }
}

/// What a puppet knows, shared between its task and the board's reports.
struct View {
    identity: Option<(AccountId, u64, WorldId, bool)>,
    position: [f32; 3],
    yaw: f32,
    mode: &'static str,
    /// Its health (never reported as a value: it comes from the entry content's profile).
    health: Option<f64>,
    max_health: Option<f64>,
    hits_dealt: u64,
    damage_dealt: i64,
    kills: u64,
    hits_taken: u64,
    mobs: HashMap<u64, Seen>,
    players: HashMap<u64, [f32; 3]>,
    received: HashMap<String, u64>,
    note: Option<String>,
}

impl View {
    fn new(position: [f32; 3], max_health: Option<f64>) -> Self {
        Self {
            identity: None,
            position,
            yaw: 0.0,
            mode: Mode::Idle.name(),
            health: max_health,
            max_health,
            hits_dealt: 0,
            damage_dealt: 0,
            kills: 0,
            hits_taken: 0,
            mobs: HashMap::new(),
            players: HashMap::new(),
            received: HashMap::new(),
            note: None,
        }
    }

    fn report(&self, id: u32) -> PuppetReport {
        let now = Instant::now();
        let (account, entity, world, visible) =
            self.identity
                .unwrap_or((AccountId(0), 0, WorldId(0), false));
        let mut mobs: Vec<SeenMob> = self
            .mobs
            .iter()
            .map(|(entity, seen)| {
                let position = seen.position(now);
                SeenMob {
                    entity: *entity,
                    asset_path: seen.asset_path.clone(),
                    position,
                    distance: super::mobs::distance(self.position, position),
                    health: seen.health,
                    dying: seen.dying,
                }
            })
            .collect();
        mobs.sort_by(|a, b| a.distance.total_cmp(&b.distance));
        let mut received: Vec<(String, u64)> = self
            .received
            .iter()
            .map(|(name, count)| (name.clone(), *count))
            .collect();
        received.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let health_percent = match (self.health, self.max_health) {
            (Some(health), Some(max)) if max > 0.0 => Some((health / max * 100.0) as f32),
            _ => None,
        };
        PuppetReport {
            id,
            account,
            entity,
            world,
            visible,
            position: self.position,
            yaw_degrees: self.yaw.to_degrees(),
            mode: self.mode,
            health_percent,
            hits_dealt: self.hits_dealt,
            damage_dealt: self.damage_dealt,
            kills: self.kills,
            hits_taken: self.hits_taken,
            mobs,
            received,
            note: self.note.clone(),
        }
    }

    fn count(&mut self, name: String) {
        let name = if self.received.len() < MAX_NAMES || self.received.contains_key(&name) {
            name
        } else {
            "(other)".to_owned()
        };
        *self.received.entry(name).or_default() += 1;
    }

    /// Reads one message the host sent the puppet `own`, as a client would.
    fn perceive(&mut self, message: &RawMessage, own: u64, now: Instant) {
        if message.type_id == wire::WorldNetEvent::TYPE_ID {
            let Ok(event) = wire::WorldNetEvent::from_raw(message) else {
                self.count("WORLD_NET_EVENT (undecodable)".to_owned());
                return;
            };
            let name = if event.event_name.len() <= 64
                && event
                    .event_name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            {
                event.event_name.clone()
            } else {
                "(odd name)".to_owned()
            };
            self.count(name);
            let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
            self.event(&event.event_name, event.entity_id, &params, own, now);
            return;
        }
        self.count(crate::type_name(message.type_id));
        if let Some(spawned) = protocol::parse_object_spawn(message) {
            let origin = spawned.position.unwrap_or([0.0; 3]);
            self.mobs.insert(
                spawned.entity,
                Seen {
                    asset_path: spawned.asset_path,
                    origin,
                    velocity: [0.0; 3],
                    at: now,
                    health: None,
                    dying: false,
                    hit: false,
                },
            );
        } else if let Some(gone) = protocol::parse_object_despawn(message) {
            self.mobs.remove(&gone);
        } else if let Some((entity, position, velocity)) = protocol::parse_mob_position(message) {
            if let Some(seen) = self.mobs.get_mut(&entity) {
                seen.origin = position;
                seen.velocity = velocity;
                seen.at = now;
            }
        } else if let Some((entity, health)) = protocol::parse_health_update(message) {
            if entity == own {
                self.health = Some(health);
            } else if let Some(seen) = self.mobs.get_mut(&entity) {
                seen.health = Some(health.round() as i64);
            }
        } else if let Some((entity, position, _)) = protocol::parse_transform_update(message) {
            if entity != own {
                self.players.insert(entity, position);
            }
        } else if let Some(shown) = protocol::parse_player_full_data(message) {
            if let Some(position) = shown.position {
                self.players.insert(shown.entity, position);
            }
        } else if let Some(gone) = protocol::parse_player_removed(message) {
            self.players.remove(&gone);
        }
    }

    fn event(&mut self, name: &str, actor: u64, params: &[Param], own: u64, now: Instant) {
        let int64 = |index: usize| match params.get(index) {
            Some(Param::Int64(value)) => Some(*value),
            _ => None,
        };
        match name {
            net_event::SET_HEALTH_LOCAL => {
                let Some(health) = int64(0) else { return };
                if actor == own {
                    self.health = Some(health as f64);
                } else if let Some(seen) = self.mobs.get_mut(&actor) {
                    seen.health = Some(health);
                }
            }
            net_event::DAMAGE_RECEIVED if actor == own => self.hits_taken += 1,
            net_event::QUEUE_COMBAT_TEXT if actor == own => {
                self.hits_dealt += 1;
                self.damage_dealt += int64(2).unwrap_or(0);
                if let Some(target) = int64(1).and_then(|id| u64::try_from(id).ok())
                    && let Some(seen) = self.mobs.get_mut(&target)
                {
                    seen.hit = true;
                }
            }
            net_event::PLAY_DYING_EFFECTS => {
                if let Some(seen) = self.mobs.get_mut(&actor) {
                    seen.dying = true;
                    if seen.hit {
                        self.kills += 1;
                    }
                }
            }
            net_event::SET_VELOCITY => {
                if let (Some(seen), Some(Param::Vec3f(velocity))) =
                    (self.mobs.get_mut(&actor), params.first())
                {
                    seen.origin = seen.position(now);
                    seen.velocity = *velocity;
                    seen.at = now;
                }
            }
            _ => {}
        }
    }

    /// The nearest living mob within `range` of `from`.
    fn nearest_mob(&self, from: [f32; 3], range: f32, now: Instant) -> Option<(u64, [f32; 3])> {
        self.mobs
            .iter()
            .filter(|(_, seen)| !seen.dying)
            .map(|(entity, seen)| (*entity, seen.position(now)))
            .map(|(entity, at)| (entity, at, super::mobs::distance(from, at)))
            .filter(|(_, _, away)| *away <= range)
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(entity, at, _)| (entity, at))
    }

    /// Where the entity `entity` is, as the messages put it: a mob or a player.
    fn whereabouts(&self, entity: u64, now: Instant) -> Option<[f32; 3]> {
        self.mobs
            .get(&entity)
            .filter(|seen| !seen.dying)
            .map(|seen| seen.position(now))
            .or_else(|| self.players.get(&entity).copied())
    }
}

/// One puppet's task: it reads its outbox, takes commands and acts every [`DRIVE`].
struct Puppet {
    id: u32,
    session: SessionId,
    entity: u64,
    account: AccountId,
    visible: bool,
    shared: Arc<Shared>,
    reader: host::OutboxReader,
    gate: TickGate,
    view: Arc<Mutex<View>>,
    mode: Mode,
    position: [f32; 3],
    yaw: f32,
    moving: bool,
    /// When its position last went to the world.
    told_at: Instant,
    /// The yaw last shown to the others, and when.
    facing_told: Option<(f32, Instant)>,
    started: Instant,
}

impl Puppet {
    async fn run(mut self, mut inbox: mpsc::Receiver<Command>) {
        let mut drive = tokio::time::interval(DRIVE);
        drive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let shutdown = self.shared.shutdown.clone();
        let behind = self.reader.fell_behind().clone();
        loop {
            tokio::select! {
                () = shutdown.cancelled() => break,
                () = behind.cancelled() => {
                    info!(puppet = self.id, "the puppet fell behind its outbox; it leaves");
                    break;
                }
                frame = self.reader.recv() => {
                    let Some(frame) = frame else {
                        // The host took it out (its account entered as a player).
                        info!(puppet = self.id, "the world let the puppet go");
                        lock(&self.view).mode = "gone";
                        return;
                    };
                    let now = Instant::now();
                    let mut view = lock(&self.view);
                    for message in &frame {
                        view.perceive(message, self.entity, now);
                    }
                }
                command = inbox.recv() => match command {
                    Some(Command::Act(action, reply)) => {
                        let name = action.to_string();
                        let note = self.act(action).await;
                        debug!(puppet = self.id, action = %name, ok = note.is_ok(), "puppet action");
                        if let Ok(Some(text)) = &note {
                            lock(&self.view).note = Some(text.clone());
                        }
                        let _ = reply.send(note);
                    }
                    Some(Command::Remove(done)) => {
                        self.leave().await;
                        let _ = done.send(());
                        return;
                    }
                    None => break,
                },
                _ = drive.tick() => self.drive().await,
            }
        }
        self.leave().await;
    }

    async fn leave(&mut self) {
        let session = self.session;
        let _ = self
            .shared
            .store
            .call_world(move |store, world| world.leave(store, session))
            .await;
        lock(&self.view).mode = "gone";
    }

    /// Carries out a command; `Ok` with a note worth reporting, `Err` with a refusal.
    async fn act(&mut self, action: PuppetAction) -> Result<Option<String>, String> {
        let now = Instant::now();
        match action {
            PuppetAction::Goto { to } => self.set_mode(Mode::Walk { to }),
            PuppetAction::Teleport { to } => {
                self.set_mode(Mode::Idle);
                self.position = to;
                self.moving = false;
                self.tell_position([0.0; 3], now);
            }
            PuppetAction::Face { yaw_degrees } => {
                self.yaw = yaw_degrees.to_radians();
                self.show_facing(now);
            }
            PuppetAction::Stop => {
                self.set_mode(Mode::Idle);
                self.halt(now);
            }
            PuppetAction::Attack { seconds } => {
                let until = now + Duration::from_secs_f32(seconds.clamp(0.1, 60.0));
                self.set_mode(Mode::Attack {
                    until,
                    next: now + FIRST_SWING,
                });
            }
            PuppetAction::Ability => {
                let hits = self.strike(Strike::Ability).await;
                return Ok(Some(format!("the ability hit {hits} mob(s)")));
            }
            PuppetAction::Shoot => {
                let [x, y, z] = self.position;
                let strike = Strike::Shot {
                    origin: [x, y + SHOT_HEIGHT, z],
                    direction: [self.yaw.sin(), 0.0, self.yaw.cos()],
                };
                let hits = self.strike(strike).await;
                return Ok(Some(format!("the shot hit {hits} mob(s)")));
            }
            PuppetAction::Fight => self.set_mode(Mode::Fight { next: now }),
            PuppetAction::Follow { entity } => {
                if lock(&self.view).whereabouts(entity, now).is_none() {
                    return Err(format!("the puppet was shown no entity {entity}"));
                }
                self.set_mode(Mode::Follow { entity });
            }
            PuppetAction::Spawn { mob, count } => {
                let line = format!("!spawn {mob} {count}");
                return Ok(Some(
                    chat::run_line(&self.shared, self.account, &line).await,
                ));
            }
            PuppetAction::Despawn => {
                return Ok(Some(
                    chat::run_line(&self.shared, self.account, "!despawn").await,
                ));
            }
        }
        Ok(None)
    }

    fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        lock(&self.view).mode = mode.name();
    }

    /// One step of what the puppet is doing.
    async fn drive(&mut self) {
        let now = Instant::now();
        match self.mode {
            Mode::Idle => {}
            Mode::Walk { to } => {
                if self.step_towards(to, 0.0, now) {
                    self.set_mode(Mode::Idle);
                }
            }
            Mode::Follow { entity } => {
                let target = lock(&self.view).whereabouts(entity, now);
                match target {
                    Some(at) => {
                        self.step_towards(at, CLOSE_IN, now);
                    }
                    None => {
                        lock(&self.view).note = Some(format!("entity {entity} is gone"));
                        self.set_mode(Mode::Idle);
                        self.halt(now);
                    }
                }
            }
            Mode::Attack { until, next } => {
                if now > until {
                    self.set_mode(Mode::Idle);
                } else if now >= next {
                    self.mode = Mode::Attack {
                        until,
                        next: next + SWING_PERIOD,
                    };
                    self.strike(Strike::Swing {
                        yaw: Some(self.yaw),
                    })
                    .await;
                }
            }
            Mode::Fight { next } => {
                let target = lock(&self.view).nearest_mob(self.position, FIGHT_RANGE, now);
                let Some((_, at)) = target else {
                    self.halt(now);
                    return;
                };
                if super::mobs::distance(self.position, at) > CLOSE_IN {
                    self.step_towards(at, CLOSE_IN, now);
                    // The first swing comes FIRST_SWING after it stops, as after a begin.
                    self.mode = Mode::Fight {
                        next: now + FIRST_SWING,
                    };
                    return;
                }
                self.halt(now);
                self.face(at, now);
                if now >= next {
                    self.mode = Mode::Fight {
                        next: now + SWING_PERIOD,
                    };
                    self.strike(Strike::Swing {
                        yaw: Some(self.yaw),
                    })
                    .await;
                }
            }
        }
    }

    /// Moves a step towards `to`, stopping `stop` short of it on the ground plane; `true` when it
    /// is there.
    fn step_towards(&mut self, to: [f32; 3], stop: f32, now: Instant) -> bool {
        let [x, y, z] = self.position;
        let (dx, dz) = (to[0] - x, to[2] - z);
        let away = dx.hypot(dz);
        if away <= stop + 0.05 {
            self.halt(now);
            return true;
        }
        let step = (WALK_SPEED * DRIVE.as_secs_f32()).min(away - stop);
        let (ux, uz) = (dx / away, dz / away);
        // Height follows the target where it is near, so a puppet on the plaza stays on it.
        let dy = (to[1] - y).clamp(-step, step);
        self.position = [x + ux * step, y + dy, z + uz * step];
        self.yaw = dx.atan2(dz);
        self.moving = true;
        if now.saturating_duration_since(self.told_at) >= MOVE_PERIOD {
            self.tell_position([ux * WALK_SPEED, 0.0, uz * WALK_SPEED], now);
        }
        self.show_facing(now);
        false
    }

    /// Stops where it is, telling the world once.
    fn halt(&mut self, now: Instant) {
        if self.moving {
            self.moving = false;
            self.tell_position([0.0; 3], now);
        }
    }

    fn face(&mut self, at: [f32; 3], now: Instant) {
        self.yaw = (at[0] - self.position[0]).atan2(at[2] - self.position[2]);
        self.show_facing(now);
    }

    /// Posts its position as a `MovementUpdate` would (the same bounded path).
    fn tell_position(&mut self, velocity: [f32; 3], now: Instant) {
        self.told_at = now;
        lock(&self.view).position = self.position;
        let update = MovementUpdate {
            position: self.position,
            velocity,
            time: now.saturating_duration_since(self.started).as_secs_f64(),
            interval: MOVE_PERIOD.as_secs_f32(),
        };
        if let Some(tick) = self.gate.tick(self.session, &update) {
            self.shared.store.post_tick(tick);
        }
    }

    /// Shows a visible puppet's facing to the others, as a client's `SetInput` is relayed.
    fn show_facing(&mut self, now: Instant) {
        lock(&self.view).yaw = self.yaw;
        if !self.visible {
            return;
        }
        let due = match self.facing_told {
            Some((yaw, _)) if yaw.to_bits() == self.yaw.to_bits() => false,
            Some((_, at)) => now.saturating_duration_since(at) >= FACING_INTERVAL,
            None => true,
        };
        if !due {
            return;
        }
        self.facing_told = Some((self.yaw, now));
        let frame = vec![protocol::rotation_local(self.entity, self.yaw)];
        let (session, yaw) = (self.session, self.yaw);
        self.shared.store.post_world(move |_, world| {
            world.face(session, yaw);
            world.relay(session, vec![(frame, host::Delivery::Lossy)]);
        });
    }

    /// Strikes and returns how many mobs it hit.
    async fn strike(&mut self, strike: Strike) -> usize {
        let session = self.session;
        self.shared
            .store
            .call_world(move |_, world| world.strike(session, strike, std::time::Instant::now()))
            .await
            .unwrap_or(0)
    }
}

impl fmt::Debug for Puppets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Puppets")
            .field("puppets", &lock(&self.board).len())
            .finish()
    }
}
