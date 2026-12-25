//! Puppets: players that trvd runs itself, for testing a world without a game client.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::future::BoxFuture;
use libretrv_admin::results::{MessageCount, PuppetStatus, SeenMob};
use libretrv_admin::{ChatChannel, EntityRef, PuppetAction};
use libretrv_codec::RawMessage;
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::typed::Message;
use libretrv_content::tables::{
    BLINK_USE, BREATH_USE, CHARGED_THROW_USE, CHARGED_USE, FAN_USE, GRAPPLE_USE, MULTISHOT_USE,
    SHOOTER_USE, SUMMON_USE, THROWER_USE, UseKind, prefab_key,
};
use libretrv_entity::{UpdateView, Val, wires};
use libretrv_store::{AccountId, WorldId};
use libretrv_world::motion::MadeBlocks;
use libretrv_world::{EntityId, MobState, ObjectCatalog, SessionId};
use tokio::sync::{OwnedMutexGuard, mpsc, oneshot};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use super::actions::{
    Actions, Answer, Context, EngineAbilities, FIRST_SWING, SWING_PERIOD, WorldClock,
};
use super::host::{self, Join, Seat, Strike, TickGate};
use super::inbox::Inbox;
use super::net_event::{self, MovementUpdate, Param};
use super::walker::{Inputs, Pilot, TURN_STEP, Walker};
use crate::admin::{admin_account, admin_world};
use crate::chat;
use crate::net::lock;
use crate::protocol;
use crate::reading;
use crate::server::Shared;
use crate::store_actor::WorldHandle;
use crate::world::classes::CLASS_NUMBERS;

/// Puppets' sessions are numbered from here, far above the session registry's (which counts from
/// 1), so the two never meet in the world host.
const SESSION_BASE: u64 = 1 << 48;

/// Most puppets trvd runs at once.
pub(crate) const MAX_PUPPETS: usize = 8;

/// How often a puppet acts: steers its walker, swings, looks for its target.
const DRIVE: Duration = Duration::from_millis(50);

/// How often a moving puppet tells the world where it is: the real client's `MovementUpdate`
/// cadence, 5 a second.
const MOVE_PERIOD: Duration = Duration::from_millis(200);

/// A puppet's walking speed, in blocks per second. It's the speed the others' clients move a
/// player of trvd's base stats at from its relayed movement keys. That's its MovementSpeed (stat
/// 8, 80) * 0.1 (`FUN_140775c10`). `FUN_1408f8eb0` smooths a position correction over `error /
/// (1.5 * max(5, stat 8 * 0.1))` seconds. Mobs of stat 68 chase at 6.8, as in S1.
const WALK_SPEED: f32 = 8.0;

/// A fighting or following puppet stops this near its target, in blocks, inside the swing's
/// 3-block reach ([`host::SWING_REACH`]).
const CLOSE_IN: f32 = 1.8;

/// A following puppet that stands sets off again only when its target is this much further than
/// [`CLOSE_IN`], in blocks; a small step of the target is not followed, as a player would
/// not.
const FOLLOW_SLACK: f32 = 1.2;

/// A fighting puppet that stands walks to its mob again when the mob is this much further than
/// [`CLOSE_IN`], in blocks.
const FIGHT_SLACK: f32 = 0.5;

/// A walking or wandering puppet sets off for a goal this far away or more, in blocks.
const ARRIVED: f32 = 0.3;

/// A puppet that stands turns toward the player it follows when the player is this far off its
/// facing, in radians (30 degrees).
const FACE_SLACK: f32 = std::f32::consts::FRAC_PI_6;

/// A fighting puppet seeks mobs this near, in blocks.
const FIGHT_RANGE: f32 = 40.0;

/// A run is stopped when it gets on less than so far, in blocks, in so long.
const STUCK_NEAR: f32 = 2.0;
const STUCK: Duration = Duration::from_secs(3);

/// How long a hunting puppet goes for one mob, and how long after it set out it may come back.
const STINT: Duration = Duration::from_secs(12);
const RETURN: Duration = Duration::from_secs(60);

/// A shot leaves this high above the puppet's feet, in blocks.
const SHOT_HEIGHT: f32 = 1.5;

/// A summon used by path without an aim aims this far ahead of the puppet, in blocks.
const AIM_AHEAD: f32 = 5.0;

/// How far a puppet's charge (a 0x78 of movement 0) moves it each [`RUSH_PERIOD`] after its End,
/// in blocks, a `MovementUpdate` each, 15 blocks a second, as no capture shows a charge's
/// pace yet.
const RUSH_STRIDE: f32 = 1.5;

/// How often a puppet's charge moves it ([`RUSH_STRIDE`]).
const RUSH_PERIOD: Duration = Duration::from_millis(100);

/// How long a ridden use waits for its copy's first move ([`Puppet::ride`]): a grapple's 0.5 s for
/// its origin and 1 s for its bite, and a tick.
const RIDE_WAIT: Duration = Duration::from_millis(1_600);

/// How many still polls of its copy end a ride ([`Puppet::ride`]).
const RIDE_REST: u32 = 4;

/// The longest a puppet rides ([`Puppet::ride`]): a leap's 5 s and a little more.
const RIDE_LONGEST: Duration = Duration::from_secs(6);

/// How long a puppet holds a channel's key (0x184) used by path before its End, clear of the
/// Dracolyte's flame ticks at either rate (0.25 s and 0.2 s from 0.2 s).
const CHANNEL_HOLD: Duration = Duration::from_millis(1_100);

/// The barrel of a shooter's `SetProjectileOrigin` (2 for the ice mage's).
const BARREL: i64 = 2;

/// Most message names a puppet counts; more are counted as `(other)`.
const MAX_NAMES: usize = 256;

/// Commands waiting for a puppet.
const COMMANDS: usize = 8;

/// How long the others are shown a puppet's ability or shot before its `EndInteraction`,
/// within the official holds of 0.02 to 12.6 s.
const ABILITY_SHOWN: Duration = Duration::from_millis(300);

/// How long after a jump's begin its `EndJumpWithId` goes out: the key's release, a median of
/// 160 ms in S1.
const JUMP_KEY: Duration = Duration::from_millis(160);

/// The movement keys of walking forward, bit 0 of `SetInput`'s keys.
const FORWARD: i64 = 1;

/// The key of the basic attack held down, bit 4 of `SetInput`'s keys. The official server relays
/// it to the others with the attacker's input. It rises with each relayed `BeginInteraction` of a
/// held attack and falls mostly with its `EndInteraction`. The others' clients swing the attacker
/// from it.
const ATTACK_KEY: i64 = 16;

/// How often a dead puppet asks to respawn once it may.
const RESPAWN_RETRY: Duration = Duration::from_millis(500);

/// Shortest and longest rest between two legs of a wander, in milliseconds.
const WANDER_REST_MS: (u64, u64) = (1_000, 3_500);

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

/// Why a puppet request failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum PuppetError {
    #[error("no puppet {0}")]
    NotFound(u32),
    #[error("{0}")]
    Refused(String),
    #[error("trvd is shutting down")]
    Gone,
}

/// The puppets of a running trvd, held in [`crate::server::Shared`].
#[derive(Default)]
pub(crate) struct Puppets {
    board: Mutex<BTreeMap<u32, Handle>>,
    next: AtomicU32,
    /// Held to write while a puppet changes worlds, when the board lacks it: whoever looks one up
    /// waits for the change.
    changing: tokio::sync::RwLock<()>,
}

/// How the board reaches one puppet's task.
struct Handle {
    commands: mpsc::Sender<Command>,
    view: Arc<Mutex<View>>,
    /// What it was added as, for a move to another world ([`Puppets::relocate`]).
    spec: PuppetSpec,
}

enum Command {
    Act(
        PuppetAction,
        oneshot::Sender<Result<Option<String>, String>>,
    ),
    Remove(oneshot::Sender<()>),
}

impl Puppets {
    /// Puts a puppet into its world and reports it.
    pub(crate) async fn add(
        &self,
        shared: &Arc<Shared>,
        spec: PuppetSpec,
    ) -> Result<PuppetStatus, PuppetError> {
        if lock(&self.board).len() >= MAX_PUPPETS {
            return Err(PuppetError::Refused(format!(
                "trvd runs at most {MAX_PUPPETS} puppets"
            )));
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        self.add_as(shared, id, spec).await
    }

    /// Moves puppet `id` to `world`, as a world change moves a player: out of its world, then
    /// into `world` at its spawn under the same id, account, name and visibility; reports it. A
    /// puppet `world` does not take goes back to the world it was in.
    pub(crate) async fn relocate(
        &self,
        shared: &Arc<Shared>,
        id: u32,
        world: WorldId,
    ) -> Result<PuppetStatus, PuppetError> {
        let _changing = self.changing.write().await;
        let (spec, view) = lock(&self.board)
            .get(&id)
            .map(|handle| (handle.spec.clone(), Arc::clone(&handle.view)))
            .ok_or(PuppetError::NotFound(id))?;
        let from = lock(&view).identity.map(|(_, _, world, _)| world);
        let to = |world| PuppetSpec {
            world,
            ..spec.clone()
        };
        self.remove(id).await?;
        let moved = self.add_as(shared, id, to(Some(world))).await;
        match &moved {
            Ok(_) => info!(puppet = id, world = %world, "puppet moved to another world"),
            Err(_) => {
                if let Err(error) = self.add_as(shared, id, to(from)).await {
                    warn!(puppet = id, %error, "a puppet could not go back to its world; it is gone");
                }
            }
        }
        moved
    }

    /// [`Puppets::add`] under the id `id`.
    async fn add_as(
        &self,
        shared: &Arc<Shared>,
        id: u32,
        spec: PuppetSpec,
    ) -> Result<PuppetStatus, PuppetError> {
        let kept = spec.clone();
        let session = SessionId(SESSION_BASE + u64::from(id));
        let (account, visible) = (spec.account, spec.visible);
        let (outbox, reader) = host::outbox();
        let seated = seat(shared, session, spec, (outbox, None)).await?;
        let (world, entity) = (seated.world, seated.entity);
        let (commands, inbox) = mpsc::channel(COMMANDS);
        let direct = seated.direct.clone();
        let mut puppet = Puppet::new(shared, (session, account), seated, Feed::Outbox(reader));
        (puppet.id, puppet.visible) = (id, visible);
        puppet.perceive(&direct, Instant::now());
        let view = Arc::clone(&puppet.view);
        shared.tracker.spawn(puppet.run(inbox));
        lock(&self.board).insert(
            id,
            Handle {
                commands,
                view: Arc::clone(&view),
                spec: kept,
            },
        );
        info!(puppet = id, account = %account, world = %world, entity, visible, "puppet added");
        Ok(report(id, account, entity, world, visible, &view))
    }

    /// The puppet playing `account`, if one does.
    pub(crate) fn of_account(&self, account: AccountId) -> Option<u32> {
        let board = lock(&self.board);
        (board.iter()).find_map(|(&id, handle)| (handle.spec.account == account).then_some(id))
    }

    /// Has puppet `id` do `action`, and reports it.
    pub(crate) async fn act(
        &self,
        id: u32,
        action: PuppetAction,
    ) -> Result<PuppetStatus, PuppetError> {
        // Again when a world change took its task before the action's turn came.
        for _ in 0..2 {
            let commands = self.commands(id).await?;
            let (tx, rx) = oneshot::channel();
            if commands
                .send(Command::Act(action.clone(), tx))
                .await
                .is_err()
            {
                continue;
            }
            if let Ok(note) = rx.await {
                note.map_err(PuppetError::Refused)?;
                return self.report(id).await;
            }
        }
        Err(PuppetError::NotFound(id))
    }

    /// Reports puppet `id`.
    pub(crate) async fn report(&self, id: u32) -> Result<PuppetStatus, PuppetError> {
        let _settled = self.changing.read().await;
        let board = lock(&self.board);
        let handle = board.get(&id).ok_or(PuppetError::NotFound(id))?;
        Ok(lock(&handle.view).report(id))
    }

    /// Reports every puppet, by id.
    pub(crate) async fn list(&self) -> Vec<PuppetStatus> {
        let _settled = self.changing.read().await;
        let board = lock(&self.board);
        board
            .iter()
            .map(|(id, handle)| lock(&handle.view).report(*id))
            .collect()
    }

    /// Takes puppet `id` out of its world; reports it as it was last.
    pub(crate) async fn remove(&self, id: u32) -> Result<PuppetStatus, PuppetError> {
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

    async fn commands(&self, id: u32) -> Result<mpsc::Sender<Command>, PuppetError> {
        let _settled = self.changing.read().await;
        lock(&self.board)
            .get(&id)
            .map(|handle| handle.commands.clone())
            .ok_or(PuppetError::NotFound(id))
    }
}

/// Where a puppet reads what its world sends it.
pub(super) enum Feed {
    /// Its outbox itself.
    Outbox(host::OutboxReader),
    /// The far end of a connection its outbox is served on (`super::bench`), which goes on reading
    /// while the puppet waits for the world.
    Line(mpsc::UnboundedReceiver<Vec<RawMessage>>),
}

impl Feed {
    async fn recv(&mut self) -> Option<Vec<RawMessage>> {
        match self {
            Self::Outbox(reader) => reader.recv().await,
            Self::Line(frames) => frames.recv().await,
        }
    }

    /// Cancelled once it fell behind its outbox; one on a line closes its connection for it.
    fn fell_behind(&self) -> CancellationToken {
        match self {
            Self::Outbox(reader) => reader.fell_behind().clone(),
            Self::Line(_) => CancellationToken::new(),
        }
    }
}

/// What a puppet of the load test (`super::bench`) is beside an admin's.
pub(super) struct Extra {
    pub(super) frames: mpsc::UnboundedReceiver<Vec<RawMessage>>,
    /// The blocks it walks on, so that its steps take none of its world's thread; `None` to ask the
    /// world, as an admin's puppet does.
    pub(super) blocks: Option<MadeBlocks>,
    /// The place it goes to at once; where it entered without one.
    pub(super) home: Option<[f32; 3]>,
    /// How far from that it runs before it turns back, and which way, in radians.
    pub(super) reach: f32,
    pub(super) bearing: f32,
    /// Whether it fights on the way, and whether it rides its mount.
    pub(super) fights: bool,
    pub(super) rides: bool,
    /// Told each place it told its world, or `None` for one its world had no room for.
    pub(super) told: Told,
    /// Ends it: it leaves its world.
    pub(super) stop: CancellationToken,
}

/// What [`Extra::told`] calls.
pub(super) type Told = Box<dyn Fn(Option<[f32; 3]>) + Send + Sync>;

/// Lives as a player of the load test until `extra.stop`, then leaves. Boxed, as a puppet's commands
/// can start a load test in turn.
pub(super) fn live(
    shared: Arc<Shared>,
    who: (SessionId, AccountId),
    seated: Seated,
    extra: Extra,
) -> BoxFuture<'static, ()> {
    let home = extra.home.unwrap_or(seated.position);
    let pulse = Pulse {
        home,
        reach: extra.reach,
        bearing: extra.bearing,
        since: Instant::now(),
        got_to: (home, Instant::now()),
        round: None,
    };
    let mut puppet = Puppet::new(&shared, who, seated, Feed::Line(extra.frames));
    puppet.rides = extra.rides;
    puppet.blocks = extra.blocks;
    puppet.told = Some(extra.told);
    puppet.ends = extra.stop;
    if let Some(home) = extra.home {
        puppet.land_at(home, Instant::now());
    }
    puppet.pastime = Some(if extra.fights {
        Mode::Hunt {
            next: Instant::now(),
            pulse,
        }
    } else {
        Mode::Pulse(pulse)
    });
    Box::pin(async move {
        // Held, so that no end of commands ends it.
        let (_commands, inbox) = mpsc::channel(1);
        puppet.run(inbox).await;
    })
}

/// A player trvd runs itself, as its world took it in ([`seat`]).
pub(super) struct Seated {
    pub(super) world: WorldId,
    pub(super) entity: u64,
    /// Its world's thread.
    pub(super) host: WorldHandle,
    /// Its account's seat (`crate::world_threads`), for [`unseat`].
    pub(super) seat: OwnedMutexGuard<()>,
    /// What its join sends it first.
    pub(super) direct: Vec<RawMessage>,
    pub(super) position: [f32; 3],
    max_health: f64,
    /// Its ability bar ([`super::host::WorldHost::usable_bar`]).
    pub(super) bar: Vec<(String, u64)>,
    inbox: Option<Inbox>,
}

/// Puts the player `spec` describes into its world as `session`, what the world sends it going to
/// `outboxes`: its world connection's, and its map-data connection's when it has one.
pub(super) async fn seat(
    shared: &Arc<Shared>,
    session: SessionId,
    spec: PuppetSpec,
    outboxes: (host::Outbox, Option<host::Outbox>),
) -> Result<Seated, PuppetError> {
    let (outbox, map) = outboxes;
    let entity = shared.next_entity_id();
    // Ids for what a built player's entity embeds, as a client's own entity gets them: the
    // others' view of the puppet names them.
    let embedded: Vec<u64> = (0..shared.hub_entry.embedded_entities())
        .map(|_| shared.next_entity_id())
        .collect();
    let (account, visible, shown_name) = (spec.account, spec.visible, spec.name);
    let target = spec
        .world
        .or_else(|| shared.worlds.hub().map(|hub| hub.world.id));
    let Some(target) = target else {
        return Err(PuppetError::Refused("there is no hub".to_owned()));
    };
    if shared.worlds.of_account(account).is_some() {
        return Err(PuppetError::Refused(format!(
            "account {account} is in a world"
        )));
    }
    // A club's world, or one stopped idle, is served on demand; no idle stop lands before the
    // puppet is in (`crate::travel::end_idle_worlds`).
    let _changing = shared.worlds.idle_lock().read().await;
    let instance = match crate::travel::serve_named(shared, target).await {
        Ok(Some(instance)) => instance,
        Ok(None) => {
            return Err(PuppetError::Refused(format!(
                "world {target} is not served"
            )));
        }
        Err(code) => {
            return Err(PuppetError::Refused(format!(
                "world {target} cannot be served again (NM_WORLD_INFO code {code}); see \
                 trvd's log"
            )));
        }
    };
    // As a client's join: the account's seat, until its leave ran (`crate::world_threads`).
    let Some(seat) = shared
        .worlds
        .seats
        .take(account, crate::world_threads::SEAT_WAIT)
        .await
    else {
        return Err(PuppetError::Refused(format!(
            "account {account} is in a world"
        )));
    };
    let world_host = instance.host.clone();
    let joined = world_host
        .call_world(move |store, world| {
            let join = Join {
                world: target,
                session,
                account,
                entity: EntityId(entity),
                outbox,
                map,
                seat: Seat::Puppet { visible },
                embedded,
                shown_name,
                clock: None,
                started: None,
            };
            let direct = world.join_deferred(store, join);
            let direct = direct.map_err(|error| error.to_string())?;
            let position = world
                .registry()
                .instance(target)
                .and_then(|instance| instance.player(session))
                .map(|view| [view.position.x, view.position.y, view.position.z])
                .ok_or_else(|| "the puppet is not in its world".to_owned())?;
            // Its maximum health, the one libretrv-world gave it at the join.
            let max_health = world
                .registry()
                .player_health(session)
                .map(|health| health.max)
                .ok_or_else(|| "the puppet is not in its world".to_owned())?;
            let bar = world.usable_bar(session).unwrap_or_default();
            let ability_inbox = world.inbox(session);
            Ok((target, direct, position, max_health, bar, ability_inbox))
        })
        .await
        .map_err(|_| PuppetError::Gone)?
        .map_err(PuppetError::Refused)?;
    let (world, direct, position, max_health, bar, inbox) = joined;
    shared.worlds.entered(session, account, &instance);
    // The players present are built off the world's thread, as for a client's join. Nothing is
    // awaited from here on, so that a caller that stops waiting leaves no player behind.
    let (mut direct, present) = direct;
    direct.extend(present.into_iter().filter_map(host::Direct::build));
    Ok(Seated {
        world,
        entity,
        host: instance.host.clone(),
        seat,
        direct,
        position,
        max_health,
        bar,
        inbox,
    })
}

/// Takes the player `session` of `account` out of its world on `host`'s thread. Its account's seat
/// goes back once the leave ran, even if the caller stops waiting.
pub(super) async fn unseat(
    shared: &Arc<Shared>,
    host: &WorldHandle,
    (session, account): (SessionId, AccountId),
    seat: Option<OwnedMutexGuard<()>>,
) {
    shared.worlds.left(session);
    let store_thread = WorldHandle::from(shared.store.clone());
    let leave = crate::world_threads::leave_job(store_thread, session, account, seat);
    let _ = host.call_world(leave).await;
}

fn report(
    id: u32,
    account: AccountId,
    entity: u64,
    world: WorldId,
    visible: bool,
    view: &Mutex<View>,
) -> PuppetStatus {
    let mut view = lock(view);
    view.identity = Some((account, entity, world, visible));
    view.report(id)
}

/// The `StartEmote` number of `emote` ([`protocol::EMOTES`]), 0 for one the client has no number for.
fn emote_number(emote: libretrv_admin::Emote) -> i64 {
    protocol::EMOTES
        .iter()
        .find(|(_, name)| *name == emote.name())
        .map_or(0, |(number, _)| *number)
}

/// What a puppet does between commands.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    Idle,
    Walk {
        to: [f32; 3],
    },
    Follow {
        entity: u64,
    },
    Attack {
        until: Instant,
        next: Instant,
    },
    Fight {
        next: Instant,
    },
    /// Walking about.
    Wander(Stroll),
    /// Running out and back with its wave of the load test.
    Pulse(Pulse),
    /// Fighting what mobs are near, else running with its wave.
    Hunt {
        next: Instant,
        pulse: Pulse,
    },
}

/// Where a run had got to, and when.
type Gone = ([f32; 3], Instant);

/// A run from `home` to its end and back, again and again. It turns by the clock alone, so that those
/// who set out together, a wave of the load test, stay together: one held up on the way out has less
/// far to go back.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Pulse {
    home: [f32; 3],
    /// How far its end is, and which way.
    reach: f32,
    bearing: f32,
    /// When it first set out.
    since: Instant,
    /// Where it was when last seen to get on ([`STUCK`]).
    got_to: Gone,
    /// The way round what stopped it, until then.
    round: Option<Gone>,
}

impl Pulse {
    /// Where it runs at `now` at `speed`: out to its end, or back home. A leg is a little shorter
    /// than the way, so that it turns on the run.
    fn goal(&self, speed: f32, now: Instant) -> [f32; 3] {
        let leg = 0.95 * self.reach / speed.max(1.0);
        let legs = now.saturating_duration_since(self.since).as_secs_f32() / leg;
        let [x, y, z] = self.home;
        if (legs as u64).is_multiple_of(2) {
            let (sin, cos) = self.bearing.sin_cos();
            [x + self.reach * sin, y, z + self.reach * cos]
        } else {
            self.home
        }
    }
}

/// A walk about `home` within `radius`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Stroll {
    home: [f32; 3],
    radius: f32,
    /// Where it goes.
    to: Option<[f32; 3]>,
    /// When it sets off again.
    rest: Instant,
}

impl Stroll {
    fn about(home: [f32; 3], radius: f32) -> Self {
        Self {
            home,
            radius,
            to: None,
            rest: Instant::now(),
        }
    }
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Walk { .. } => "walking",
            Self::Follow { .. } => "following",
            Self::Attack { .. } => "attacking",
            Self::Fight { .. } => "fighting",
            Self::Wander(_) => "wandering",
            Self::Pulse(_) => "running",
            Self::Hunt { .. } => "hunting",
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
    /// Its AI state from its last state update, if one came ([`mob_state`]).
    state: Option<MobState>,
    hit: bool,
    /// When a hunter went for it last ([`View::prey`]).
    hunted: Option<Instant>,
}

impl Seen {
    fn position(&self, now: Instant) -> [f32; 3] {
        let elapsed = now.saturating_duration_since(self.at).as_secs_f32();
        let [x, y, z] = self.origin;
        let [vx, vy, vz] = self.velocity;
        [x + vx * elapsed, y + vy * elapsed, z + vz * elapsed]
    }

    /// Whether it died, waiting for its removal: its dying effects played or its state is the
    /// dead one, as a client shows either.
    fn is_dead(&self) -> bool {
        self.dying || self.state == Some(MobState::Dead)
    }
}

/// The AI state that a `WORLD_ENTITY_UPDATE` shows of the mob it names, read as a client reads it
/// through libretrv-entity's reader ([`UpdateView`]), as libretrv-world names the states (seen
/// forms); `None` for any other message.
fn mob_state(message: &RawMessage) -> Option<(u64, MobState)> {
    if message.type_id != wire::WorldEntityUpdate::TYPE_ID {
        return None;
    }
    let entity = message
        .field(0)
        .and_then(|field| field.value.as_int())
        .and_then(|value| u64::try_from(value).ok())?;
    let run = message.field(1)?.value.as_bytes()?;
    let update = UpdateView::parse_lenient(run).ok()?;
    let Val::Int(key) = update.component(wires::BEHAVIOUR)?.get(0, 0)? else {
        return None;
    };
    let state = match key {
        1 => MobState::Idle,
        2 => {
            let Val::I64(target) = update.component(wires::AI)?.field(8)? else {
                return None;
            };
            MobState::Chase {
                target: EntityId(u64::try_from(target).ok()?),
            }
        }
        4 => MobState::Dead,
        6 => MobState::GiveUp,
        _ => return None,
    };
    Some((entity, state))
}

/// Where a player is, as a client carries it: from where its last transform put it, along its last
/// relayed velocity.
#[derive(Debug, Clone, Copy)]
struct Carried {
    origin: [f32; 3],
    velocity: [f32; 3],
    at: Instant,
}

impl Carried {
    /// On the ground plane: a client's relayed velocity may hold its fall, which its ground stops
    /// and this does not know of.
    fn position(&self, now: Instant) -> [f32; 3] {
        let elapsed = now
            .saturating_duration_since(self.at)
            .min(CARRY_LIMIT)
            .as_secs_f32();
        let [x, y, z] = self.origin;
        let [vx, _, vz] = self.velocity;
        [x + vx * elapsed, y, z + vz * elapsed]
    }
}

/// Longest a player is carried along its velocity without a new transform or velocity, a
/// little more than the host's transform period.
const CARRY_LIMIT: Duration = Duration::from_millis(1500);

/// What a puppet knows, shared between its task and the board's reports.
struct View {
    identity: Option<(AccountId, u64, WorldId, bool)>,
    position: [f32; 3],
    yaw: f32,
    mode: &'static str,
    /// Its health and the maximum (never reported as values: they come from the entry content's
    /// profile).
    health: f64,
    max_health: f64,
    hits_dealt: u64,
    damage_dealt: i64,
    kills: u64,
    hits_taken: u64,
    energy: Option<i64>,
    mobs: HashMap<u64, Seen>,
    /// The players it was shown, carried along their last relayed velocity between transforms.
    players: HashMap<u64, Carried>,
    received: HashMap<String, u64>,
    note: Option<String>,
    /// When it died, until its `OnPlayerResurrect`.
    died: Option<Instant>,
    /// Where a `TeleportTo` of its own put it, until its driver takes it.
    teleported: Option<[f32; 3]>,
}

impl View {
    fn new(position: [f32; 3], max_health: f64) -> Self {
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
            energy: None,
            mobs: HashMap::new(),
            players: HashMap::new(),
            received: HashMap::new(),
            note: None,
            died: None,
            teleported: None,
        }
    }

    fn report(&self, id: u32) -> PuppetStatus {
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
                    distance: libretrv_world::mobs::distance(self.position, position),
                    health: seen.health,
                    dying: seen.is_dead(),
                }
            })
            .collect();
        mobs.sort_by(|a, b| a.distance.total_cmp(&b.distance));
        let mut received: Vec<MessageCount> = self
            .received
            .iter()
            .map(|(name, count)| MessageCount {
                name: name.clone(),
                count: *count,
            })
            .collect();
        received.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
        let health_percent =
            (self.max_health > 0.0).then(|| (self.health / self.max_health * 100.0) as f32);
        PuppetStatus {
            id,
            account: admin_account(account),
            entity,
            world: admin_world(world),
            visible,
            position: self.position,
            yaw_degrees: self.yaw.to_degrees(),
            mode: if self.died.is_some() {
                "dead"
            } else {
                self.mode
            }
            .to_owned(),
            health_percent,
            hits_dealt: self.hits_dealt,
            damage_dealt: self.damage_dealt,
            kills: self.kills,
            hits_taken: self.hits_taken,
            energy: self.energy,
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
        if let Some(spawned) = reading::parse_object_spawn(message) {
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
                    state: None,
                    hit: false,
                    hunted: None,
                },
            );
        } else if let Some(gone) = reading::parse_object_despawn(message) {
            self.mobs.remove(&gone);
        } else if let Some((entity, position, velocity)) = reading::parse_mob_position(message) {
            if let Some(seen) = self.mobs.get_mut(&entity) {
                seen.origin = position;
                seen.velocity = velocity;
                seen.at = now;
            }
        } else if let Some((entity, health)) = reading::parse_health_update(message) {
            if entity == own {
                self.health = health;
            } else if let Some(seen) = self.mobs.get_mut(&entity) {
                seen.health = Some(health.round() as i64);
            }
        } else if let Some((entity, state)) = mob_state(message) {
            if let Some(seen) = self.mobs.get_mut(&entity) {
                seen.state = Some(state);
            }
        } else if let Some((entity, position, velocity)) = reading::parse_transform_update(message)
        {
            if entity != own {
                let velocity = velocity.unwrap_or_else(|| {
                    self.players
                        .get(&entity)
                        .map_or([0.0; 3], |carried| carried.velocity)
                });
                self.players.insert(
                    entity,
                    Carried {
                        origin: position,
                        velocity,
                        at: now,
                    },
                );
            }
        } else if let Some(shown) = reading::parse_player_full_data(message) {
            if let Some(position) = shown.position {
                self.players.insert(
                    shown.entity,
                    Carried {
                        origin: position,
                        velocity: [0.0; 3],
                        at: now,
                    },
                );
            }
        } else if let Some(gone) = reading::parse_player_removed(message) {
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
                    self.health = health as f64;
                } else if let Some(seen) = self.mobs.get_mut(&actor) {
                    seen.health = Some(health);
                }
            }
            net_event::DAMAGE_RECEIVED if actor == own => self.hits_taken += 1,
            net_event::SET_COMBAT_ENERGY_LOCAL if actor == own => {
                if let Some(Param::Int(energy)) = params.first() {
                    self.energy = Some(*energy);
                }
            }
            net_event::ON_PLAYER_DEATH if actor == own => self.died = Some(now),
            net_event::ON_PLAYER_RESURRECT if actor == own => self.died = None,
            net_event::TELEPORT_TO if actor == own => {
                if let Some(Param::Vec3f(to)) = params.first() {
                    self.teleported = Some(*to);
                }
            }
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
                let Some(Param::Vec3f(velocity)) = params.first() else {
                    return;
                };
                if let Some(seen) = self.mobs.get_mut(&actor) {
                    seen.origin = seen.position(now);
                    seen.velocity = *velocity;
                    seen.at = now;
                } else if let Some(carried) = self.players.get_mut(&actor) {
                    // A player moves along it until its next transform, as a client carries it.
                    carried.origin = carried.position(now);
                    carried.velocity = *velocity;
                    carried.at = now;
                }
            }
            _ => {}
        }
    }

    /// The nearest living mob within `range` of `from`.
    fn nearest_mob(&self, from: [f32; 3], range: f32, now: Instant) -> Option<(u64, [f32; 3])> {
        self.mobs
            .iter()
            .filter(|(_, seen)| !seen.is_dead())
            .map(|(entity, seen)| (*entity, seen.position(now)))
            .map(|(entity, at)| (entity, at, libretrv_world::mobs::distance(from, at)))
            .filter(|(_, _, away)| *away <= range)
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(entity, at, _)| (entity, at))
    }

    /// The nearest of those within `range` of `from` a hunter goes for: one it went for already it
    /// leaves after [`STINT`], an NPC, a mob out of its reach or one too strong for it, and comes
    /// back to after [`RETURN`].
    fn prey(&mut self, from: [f32; 3], range: f32, now: Instant) -> Option<[f32; 3]> {
        let since = |seen: &Seen| seen.hunted.map(|at| now.saturating_duration_since(at));
        let again = |seen: &Seen| since(seen).is_none_or(|since| since >= RETURN);
        let away = |seen: &Seen| libretrv_world::mobs::distance(from, seen.position(now));
        let prey = (self.mobs.values_mut())
            .filter(|seen| !seen.is_dead())
            .filter(|seen| again(seen) || since(seen).is_some_and(|since| since < STINT))
            .map(|seen| (away(seen), seen))
            .filter(|(away, _)| *away <= range)
            .min_by(|a, b| a.0.total_cmp(&b.0))?
            .1;
        if again(prey) {
            prey.hunted = Some(now);
        }
        Some(prey.position(now))
    }

    /// Where the entity `entity` is, as the messages put it: a mob or a player.
    fn whereabouts(&self, entity: u64, now: Instant) -> Option<[f32; 3]> {
        self.mobs
            .get(&entity)
            .filter(|seen| !seen.is_dead())
            .map(|seen| seen.position(now))
            .or_else(|| {
                self.players
                    .get(&entity)
                    .map(|carried| carried.position(now))
            })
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
    /// Its world's thread.
    host: WorldHandle,
    /// Its account's seat (`crate::world_threads`), until its leave ran.
    seat: Option<OwnedMutexGuard<()>>,
    feed: Feed,
    /// The blocks it walks on off its world's thread, when it does ([`Extra::blocks`]).
    blocks: Option<MadeBlocks>,
    /// Ends it: trvd's shutdown, or the end of its load test.
    ends: CancellationToken,
    /// What it does whenever it has nothing else to do.
    pastime: Option<Mode>,
    /// Whether it does so on its mount.
    rides: bool,
    told: Option<Told>,
    gate: TickGate,
    view: Arc<Mutex<View>>,
    mode: Mode,
    /// Its walker and how it steers it ([`super::walker`]): where it is, its velocity, facing
    /// and forward key.
    pilot: Pilot,
    /// Whether the world was last told it moves.
    moving: bool,
    /// When its position last went to the world.
    told_at: Instant,
    started: Instant,
    /// Its ability bar, the unlocked items: each ability's path and the id its entity gives it
    /// ([`super::host::WorldHost::usable_bar`]).
    bar: Vec<(String, u64)>,
    /// The game connection's routing its abilities used by path go through ([`Routing`]).
    routing: Routing,
    /// The ability whose `BeginInteraction` the others were shown last, until its end.
    shown: Option<u64>,
    /// When a shown ability or shot ends, outside the attacking and fighting modes.
    shown_until: Option<Instant>,
    /// Its jumps so far, the counter of `BeginJumpWithId` (from 1, as a client's).
    jumps: i64,
    /// When the last jump's `EndJumpWithId` is due.
    jump_key: Option<Instant>,
    /// Its movement keys: 1 while its walker holds forward, else 0.
    move_keys: i64,
    /// The keys the others were last shown ([`protocol::input_update`]): the movement keys, with
    /// [`ATTACK_KEY`] while its basic attack is shown.
    keys: i64,
    /// The state of its random walk ([`Puppet::random`]).
    seed: u64,
    /// When it last asked to respawn, while it is dead.
    respawn_asked: Option<Instant>,
}

/// Nanoseconds of the wall clock, to seed a wander.
fn nanos_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos() as u64)
}

/// The basic attack of `bar`: the first ability whose path names one, else the first.
pub(super) fn basic_attack(bar: &[(String, u64)]) -> Option<u64> {
    bar.iter()
        .find(|(path, _)| path.contains("basic"))
        .or(bar.first())
        .map(|(_, id)| *id)
}

/// The class ability of `bar` a puppet uses: the first after the basic attack that is a class's
/// own (not passive, not the jump), else the basic attack.
fn class_ability(bar: &[(String, u64)]) -> Option<u64> {
    let basic = basic_attack(bar);
    bar.iter()
        .filter(|(_, id)| Some(*id) != basic)
        .find(|(path, _)| {
            path.starts_with("abilities/")
                && !path.contains("passive")
                && !path.starts_with("abilities/jump/")
        })
        .map(|(_, id)| *id)
        .or(basic)
}

/// The game connection's routing a puppet's abilities used by path go through: each event a real
/// client sends for a use goes to [`Actions::on_event`], and each answer is carried out as a
/// client's.
struct Routing {
    /// The puppet's entity id.
    entity: u64,
    actions: Actions,
    engine: Arc<EngineAbilities>,
    /// A game connection's world clock, which none of these events reads.
    clock: WorldClock,
    /// Its ability inbox, which the world host drains (`crate::world::inbox`).
    inbox: Option<Inbox>,
    /// Its last interaction counter: from 1, up by 1 with each use, as a client's on a world
    /// connection.
    counter: i64,
}

/// The item RPC a use sends between its begin and its end.
#[derive(Debug, Clone, Copy, PartialEq)]
enum UseRpc {
    /// A shooter's (0xBA): `SetProjectileOrigin (vec3f origin, vec3f direction, int barrel)`.
    Shot {
        origin: [f32; 3],
        direction: [f32; 3],
    },
    /// A summon's (0x16E): `SetDirection (vec3f horizontal direction, vec3f target point)`.
    Aim {
        direction: [f32; 3],
        target: [f32; 3],
    },
    /// A thrower's (0x72): `SetAimDirectionAndFire (vec3f aim)`.
    Throw { direction: [f32; 3] },
    /// A charged throw's (0x2F8): a thrower's on its own component, once the key has been held
    /// `hold`.
    ChargedThrow { direction: [f32; 3], hold: Duration },
    /// A fan's (0x2FC): `SetProjectileOrigin` as a shot's, on its own component.
    Fan {
        origin: [f32; 3],
        direction: [f32; 3],
    },
    /// A multishot's (0x7E0): a fan's on its own component, one a volley.
    Multishot {
        origin: [f32; 3],
        direction: [f32; 3],
    },
    /// A charged shooter's (0xBE): `SetProjectileOrigin (vec3f origin, vec3f direction)`
    /// (`FUN_1406432c0`), once the key has been held `hold`.
    Charged {
        origin: [f32; 3],
        direction: [f32; 3],
        hold: Duration,
    },
    /// A channel's (0x184): none, its key held `hold` before the End (no 0x184 function
    /// sends).
    Held { hold: Duration },
    /// A familiar breath's (0x198): `SetProjectileOriginAndFire (vec3f origin, vec3f direction)`
    /// (`FUN_140658dc0`).
    Breath {
        origin: [f32; 3],
        direction: [f32; 3],
    },
    /// A charge's (a 0x78 of movement 0): `SetPositionTarget (vec3f target, vec3f position)` on
    /// the dash (`FUN_14075cb10`, mode 2), its line then walked ([`Puppet::rush`]).
    Rush {
        target: [f32; 3],
        position: [f32; 3],
    },
    /// A blink's (0xE6): `SetDirection (vec3f direction)` on 115 (`FUN_1407a4550`), its own
    /// move then made to where the world's blink put it ([`Puppet::blink`]).
    Blink { direction: [f32; 3] },
    /// A grapple's (0x27C): `SetProjectileOrigin (vec3f origin, vec3f direction)` on 318 in its
    /// release's frame, then the pull ridden ([`Puppet::ride`]).
    Grapple {
        origin: [f32; 3],
        direction: [f32; 3],
    },
    /// A leap's (a 0x78 of movement 2): a charge's `SetPositionTarget` alone
    /// (`FUN_14075c820`), then the flight ridden ([`Puppet::ride`]).
    Leap {
        target: [f32; 3],
        position: [f32; 3],
    },
}

/// What a picker plays, as the bar's 0x144 tells a client ([`WorldHost::picked_item`]).
#[derive(Debug, Clone, PartialEq)]
struct Played {
    path: String,
    item: u64,
    slot: i64,
}

/// An event of a use: its name and parameters.
type UseEvent = (&'static str, Vec<Param>);

impl Routing {
    fn new(entity: u64, engine: Arc<EngineAbilities>, inbox: Option<Inbox>) -> Self {
        Self {
            entity,
            actions: Actions::default(),
            engine,
            clock: WorldClock::new(std::time::Instant::now()),
            inbox,
            counter: 0,
        }
    }

    /// The answer to the event `name` with `params` at `now`, as the game connection asks it.
    fn route(
        &mut self,
        objects: &ObjectCatalog,
        now: Instant,
        name: &str,
        params: &[Param],
    ) -> Option<Answer> {
        let context = Context {
            entity: self.entity,
            clock: &self.clock,
            home: None,
            now,
            objects,
            blocks: &libretrv_world::BlockCatalog::default(),
            keys: &[],
            items: &libretrv_content::tables::ItemCatalog::default(),
            prefabs: &libretrv_content::tables::Prefabs::default(),
            lootboxes: &libretrv_world::lootbox::LootboxBook::default(),
            recipes: &libretrv_content::tables::RecipeBook::default(),
            loot_tags: libretrv_world::loot_tags::LootTags::builtin(),
            engine: &self.engine,
            component: None,
            catalog: None,
            kind: libretrv_store::WorldKind::Hub,
        };
        self.actions.on_event(&context, name, params)
    }

    /// Routes its client's `SetInput (f32 0, f32 yaw, int keys, f32 1, f32 0)`,
    /// so that its strikes go where it faces; the answer is dropped.
    fn face(&mut self, yaw: f32, keys: i64, objects: &ObjectCatalog, now: Instant) {
        let input = [
            Param::F32(0.0),
            Param::F32(yaw),
            Param::Int(keys),
            Param::F32(1.0),
            Param::F32(0.0),
        ];
        self.route(objects, now, net_event::SET_INPUT, &input);
    }

    /// One use of the ability `path` of `bar`: its interaction counter and the events to route, its
    /// begin on the bar's item, then `rpc`, then its end ([`use_events`]). An error when `path` is
    /// not on the bar.
    fn use_ability(
        &mut self,
        bar: &[(String, u64)],
        path: &str,
        played: Option<&Played>,
        rpc: Option<UseRpc>,
    ) -> Result<(i64, Vec<UseEvent>), String> {
        let key = prefab_key(path);
        let Some((held, item)) = bar.iter().find(|(held, _)| prefab_key(held) == key) else {
            return Err(format!("the puppet's bar has no {path}"));
        };
        self.counter += 1;
        // The id's eight bytes as they are, as the routing reads them back.
        Ok((
            self.counter,
            use_events(*item as i64, self.counter, held, played, rpc),
        ))
    }

    /// Carries out `answer` as the game connection does ([`Actions::carry_out`]), with the
    /// puppet's inbox; the puppet's own frames back.
    async fn carry_out(
        &mut self,
        shared: &Shared,
        host: &WorldHandle,
        session: SessionId,
        answer: Answer,
        now: Instant,
    ) -> Vec<Vec<RawMessage>> {
        let inbox = self.inbox.as_ref();
        self.actions
            .carry_out(shared, host, session, inbox, answer, now)
            .await
    }

    /// Hands the world its jump numbered `jump` at `now` as the game connection hands a client's
    /// `BeginJumpWithId`: the inputs alone, the puppet relaying the jump itself (the world's
    /// jump triggers).
    fn jumped(
        &mut self,
        (host, session): (&WorldHandle, SessionId),
        jump: i64,
        objects: &ObjectCatalog,
        now: Instant,
    ) {
        let params = [Param::Int64(jump)];
        let answer = self.route(objects, now, net_event::BEGIN_JUMP_WITH_ID, &params);
        if let (Some(answer), Some(inbox)) = (answer, &self.inbox) {
            (self.actions).post_inputs(host, session, inbox, answer.inputs, now);
        }
    }

    /// Posts the strikes of its uses that fell due by `now`, as the game connection posts a
    /// client's, facing `yaw` with `keys` ([`Routing::face`]); nothing before its first use.
    fn post_due(
        &mut self,
        (shared, host): (&Shared, &WorldHandle),
        session: SessionId,
        yaw: f32,
        keys: i64,
        now: Instant,
    ) {
        if self.counter == 0 {
            return;
        }
        self.face(yaw, keys, &shared.world_content.get().objects, now);
        let attacks = self.actions.attacks(now);
        self.actions.post_strikes(shared, host, session, attacks);
    }
}

/// The events a real client sends for one use of the bar item `item` at `path` on interaction
/// `counter`: `BeginOrQueueInteraction`, the RPC as `ReceiveItemRPCFromClient` on the component's
/// index, then `EndOrQueueInteraction`; a
/// picker's with `VerifySlot` after the begin.
fn use_events(
    item: i64,
    counter: i64,
    path: &str,
    played: Option<&Played>,
    rpc: Option<UseRpc>,
) -> Vec<UseEvent> {
    let mut events = vec![(
        net_event::BEGIN_OR_QUEUE_INTERACTION,
        vec![Param::Int64(item), Param::Int64(counter), Param::text(path)],
    )];
    let item_rpc = |item: i64, name: &str, component: i64, params: &[Param]| {
        let mut payload = net_event::encode_params(params);
        payload.push(0x00);
        (
            net_event::RECEIVE_ITEM_RPC_FROM_CLIENT,
            vec![
                Param::Int64(item),
                Param::text(name),
                Param::Int(component),
                Param::Int64(counter),
                Param::text(payload),
            ],
        )
    };
    if let Some(played) = played {
        let slot = [Param::Int(played.slot)];
        events.push(item_rpc(
            item,
            net_event::VERIFY_SLOT,
            net_event::PICKER_COMPONENT,
            &slot,
        ));
    }
    // A hold sends nothing between its Begin and End.
    let sent = rpc.and_then(|rpc| match rpc {
        UseRpc::Shot { origin, direction }
        | UseRpc::Fan { origin, direction }
        | UseRpc::Multishot { origin, direction } => Some((
            net_event::SET_PROJECTILE_ORIGIN,
            match rpc {
                UseRpc::Fan { .. } => FAN_USE,
                UseRpc::Multishot { .. } => MULTISHOT_USE,
                _ => SHOOTER_USE,
            } / 2,
            vec![
                Param::Vec3f(origin),
                Param::Vec3f(direction),
                Param::Int(BARREL),
            ],
        )),
        UseRpc::Charged {
            origin, direction, ..
        } => Some((
            net_event::SET_PROJECTILE_ORIGIN,
            CHARGED_USE / 2,
            vec![Param::Vec3f(origin), Param::Vec3f(direction)],
        )),
        UseRpc::Aim { direction, target } => Some((
            net_event::SET_DIRECTION,
            SUMMON_USE / 2,
            vec![Param::Vec3f(direction), Param::Vec3f(target)],
        )),
        UseRpc::Throw { direction } => Some((
            net_event::SET_AIM_DIRECTION_AND_FIRE,
            THROWER_USE / 2,
            vec![Param::Vec3f(direction)],
        )),
        UseRpc::ChargedThrow { direction, .. } => Some((
            net_event::SET_AIM_DIRECTION_AND_FIRE,
            CHARGED_THROW_USE / 2,
            vec![Param::Vec3f(direction)],
        )),
        UseRpc::Breath { origin, direction } => Some((
            net_event::SET_PROJECTILE_ORIGIN_AND_FIRE,
            BREATH_USE / 2,
            vec![Param::Vec3f(origin), Param::Vec3f(direction)],
        )),
        UseRpc::Rush { target, position } | UseRpc::Leap { target, position } => Some((
            net_event::SET_POSITION_TARGET,
            u64::from(net_event::LEAP_COMPONENT),
            vec![Param::Vec3f(target), Param::Vec3f(position)],
        )),
        UseRpc::Blink { direction } => Some((
            net_event::SET_DIRECTION,
            BLINK_USE / 2,
            vec![Param::Vec3f(direction)],
        )),
        UseRpc::Grapple { origin, direction } => Some((
            net_event::SET_PROJECTILE_ORIGIN,
            GRAPPLE_USE / 2,
            vec![Param::Vec3f(origin), Param::Vec3f(direction)],
        )),
        UseRpc::Held { .. } => None,
    });
    if let Some((name, component, params)) = sent {
        let component = i64::try_from(component).unwrap_or(0);
        let item = played.map_or(item, |played| played.item as i64);
        events.push(item_rpc(item, name, component, &params));
    }
    let path = played.map_or(path, |played| played.path.as_str());
    events.push((
        net_event::END_OR_QUEUE_INTERACTION,
        vec![Param::Int64(counter), Param::text(path)],
    ));
    events
}

/// The RPC a puppet at `position` facing `yaw` (radians) sends for an ability of `kind`: a
/// shot, throw, aim, target or hold as the kind's client sends it, along its facing or towards
/// `aim`; none for another use.
fn use_rpc(kind: &UseKind, position: [f32; 3], yaw: f32, aim: Option<[f32; 3]>) -> Option<UseRpc> {
    let [x, y, z] = position;
    let facing = [yaw.sin(), 0.0, yaw.cos()];
    let origin = [x, y + SHOT_HEIGHT, z];
    let towards_aim = aim
        .and_then(|[ax, ay, az]| normalized([ax - x, ay - origin[1], az - z]))
        .unwrap_or(facing);
    match kind {
        UseKind::Shooter(_) => Some(UseRpc::Shot {
            origin,
            direction: towards_aim,
        }),
        UseKind::Thrower(throw) => Some(match &throw.charge {
            Some(charge) => UseRpc::ChargedThrow {
                direction: towards_aim,
                hold: Duration::try_from_secs_f32(charge.full).unwrap_or(Duration::ZERO) + DRIVE,
            },
            None => UseRpc::Throw {
                direction: towards_aim,
            },
        }),
        UseKind::Fan(_) => Some(UseRpc::Fan {
            origin,
            direction: towards_aim,
        }),
        UseKind::Multishot(_) => Some(UseRpc::Multishot {
            origin,
            direction: towards_aim,
        }),
        UseKind::Charged(charged) => Some(UseRpc::Charged {
            origin,
            direction: towards_aim,
            hold: Duration::try_from_secs_f32(charged.full).unwrap_or(Duration::ZERO) + DRIVE,
        }),
        UseKind::Breath(_) => Some(UseRpc::Breath {
            origin,
            direction: towards_aim,
        }),
        UseKind::Grapple(_) => Some(UseRpc::Grapple {
            origin,
            direction: towards_aim,
        }),
        UseKind::Channel(_) => Some(UseRpc::Held { hold: CHANNEL_HOLD }),
        UseKind::Blink(blink) => Some(UseRpc::Blink {
            direction: if blink.aim_3d { towards_aim } else { facing },
        }),
        UseKind::Summon(_) | UseKind::Rush(_) | UseKind::Leap(_) => {
            let direction = aim
                .and_then(|[ax, _, az]| normalized([ax - x, 0.0, az - z]))
                .unwrap_or(facing);
            let ahead = [
                x + direction[0] * AIM_AHEAD,
                y,
                z + direction[2] * AIM_AHEAD,
            ];
            let target = aim.unwrap_or(ahead);
            Some(match kind {
                UseKind::Rush(_) => UseRpc::Rush { target, position },
                UseKind::Leap(_) => UseRpc::Leap { target, position },
                _ => UseRpc::Aim { direction, target },
            })
        }
        _ => None,
    }
}

/// `v` scaled to length 1; `None` for a vector too short to give a direction.
fn normalized(v: [f32; 3]) -> Option<[f32; 3]> {
    let length = v.iter().map(|c| c * c).sum::<f32>().sqrt();
    (length.is_finite() && length > 1e-6).then(|| v.map(|c| c / length))
}

impl Puppet {
    /// The player `seated`, `session` of `account`, reading `feed`: visible, idle and numberless.
    fn new(
        shared: &Arc<Shared>,
        (session, account): (SessionId, AccountId),
        seated: Seated,
        feed: Feed,
    ) -> Self {
        let now = Instant::now();
        let walker = Walker::new(seated.position, WALK_SPEED);
        Self {
            id: 0,
            session,
            entity: seated.entity,
            account,
            visible: true,
            shared: Arc::clone(shared),
            host: seated.host,
            seat: Some(seated.seat),
            feed,
            blocks: None,
            ends: shared.shutdown.clone(),
            pastime: None,
            rides: false,
            told: None,
            gate: TickGate::default(),
            view: Arc::new(Mutex::new(View::new(seated.position, seated.max_health))),
            mode: Mode::Idle,
            pilot: Pilot::new(walker, DRIVE.as_secs_f32(), now),
            moving: false,
            told_at: now,
            started: now,
            bar: seated.bar,
            routing: Routing::new(seated.entity, shared.engine_abilities(), seated.inbox),
            shown: None,
            shown_until: None,
            jumps: 0,
            jump_key: None,
            move_keys: 0,
            keys: 0,
            seed: session.0.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ nanos_now(),
            respawn_asked: None,
        }
    }

    async fn run(mut self, mut inbox: mpsc::Receiver<Command>) {
        let mut drive = tokio::time::interval(DRIVE);
        drive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let ends = self.ends.clone();
        let behind = self.feed.fell_behind();
        loop {
            tokio::select! {
                () = ends.cancelled() => break,
                () = behind.cancelled() => {
                    info!(puppet = self.id, "the puppet fell behind its outbox; it leaves");
                    break;
                }
                frame = self.feed.recv() => {
                    let Some(frame) = frame else {
                        // As a client whose connection ended.
                        if matches!(self.feed, Feed::Line(_)) {
                            break;
                        }
                        // The host took it out (its account entered as a player).
                        info!(puppet = self.id, "the world let the puppet go");
                        lock(&self.view).mode = "gone";
                        return;
                    };
                    self.perceive(&frame, Instant::now());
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
        let who = (self.session, self.account);
        unseat(&self.shared, &self.host, who, self.seat.take()).await;
        lock(&self.view).mode = "gone";
    }

    /// Stands at `to` at once, as a teleport puts it: still, in the air until its walker lands.
    fn land_at(&mut self, to: [f32; 3], now: Instant) {
        self.pilot.walker.position = to;
        self.pilot.walker.velocity = [0.0; 3];
        self.pilot.walker.grounded = false;
        self.moving = false;
        self.tell_position([0.0; 3], now);
    }

    /// A drive while it is dead (it died at `at`). It does nothing, as a dead player cannot. Once
    /// the data's `respawn_delay` (data/tuning.yaml's `combat`) has passed, it asks to respawn
    /// every [`RESPAWN_RETRY`], as a client's death screen does when its key is pressed.
    async fn dead(&mut self, at: Instant, now: Instant) {
        if !matches!(self.mode, Mode::Idle) {
            self.set_mode(Mode::Idle);
            self.end_shown();
            let inputs = self.pilot.halt();
            self.send_inputs(inputs);
        }
        let delay = self
            .shared
            .world_content
            .get()
            .data
            .tuning()
            .combat
            .respawn_delay;
        let due = now.saturating_duration_since(at) >= delay;
        if !due
            || self
                .respawn_asked
                .is_some_and(|asked| now - asked < RESPAWN_RETRY)
        {
            return;
        }
        self.respawn_asked = Some(now);
        let session = self.session;
        let _ = self
            .host
            .call_world(move |_, world| world.respawn(session))
            .await;
    }

    /// Carries out a command; `Ok` with a note worth reporting, `Err` with a refusal.
    async fn act(&mut self, action: PuppetAction) -> Result<Option<String>, String> {
        let now = Instant::now();
        // Style, costume and choose put on what unstyle, uncostume and unchoose take off.
        let on = !matches!(
            action,
            PuppetAction::Unstyle { .. }
                | PuppetAction::Uncostume { .. }
                | PuppetAction::Unchoose { .. }
        );
        match action {
            PuppetAction::Goto { x, y, z } => self.set_mode(Mode::Walk { to: [x, y, z] }),
            PuppetAction::Teleport { x, y, z } => {
                self.set_mode(Mode::Idle);
                self.advance(now).await;
                let inputs = self.pilot.halt();
                self.send_inputs(inputs);
                // Where it lands, if the point is in the air, its next moves tell.
                self.land_at([x, y, z], now);
            }
            PuppetAction::Face { yaw_degrees } => {
                let yaw = self.pilot.face(yaw_degrees.to_radians(), 0.0);
                self.send_inputs(Inputs {
                    yaw,
                    ..Inputs::default()
                });
            }
            PuppetAction::Stop => {
                self.set_mode(Mode::Idle);
                let inputs = self.pilot.release();
                self.send_inputs(inputs);
            }
            PuppetAction::Attack { seconds } => {
                let until = now + Duration::from_secs_f32(seconds.clamp(0.1, 60.0));
                self.set_mode(Mode::Attack {
                    until,
                    next: now + FIRST_SWING,
                });
                let inputs = self.pilot.release();
                self.send_inputs(inputs);
                self.show_begin(basic_attack(&self.bar));
            }
            PuppetAction::Ability {
                path: Some(path),
                aim,
            } => return self.use_ability(path.as_str(), aim, now).await.map(Some),
            // libretrv-admin's check refuses it first; a guard.
            PuppetAction::Ability {
                path: None,
                aim: Some(_),
            } => return Err("an aim goes with an ability's path".to_owned()),
            PuppetAction::Ability { path: None, .. } => {
                self.show_begin(class_ability(&self.bar));
                self.shown_until = Some(now + ABILITY_SHOWN);
                let hits = self.strike(Strike::Ability).await;
                return Ok(Some(format!("the ability hit {hits} mob(s)")));
            }
            PuppetAction::Shoot => {
                self.show_begin(basic_attack(&self.bar));
                self.shown_until = Some(now + ABILITY_SHOWN);
                let [x, y, z] = self.pilot.walker.position;
                let yaw = self.pilot.walker.yaw;
                let strike = Strike::Shot {
                    origin: [x, y + SHOT_HEIGHT, z],
                    direction: [yaw.sin(), 0.0, yaw.cos()],
                };
                let hits = self.strike(strike).await;
                return Ok(Some(format!("the shot hit {hits} mob(s)")));
            }
            PuppetAction::Fight => self.set_mode(Mode::Fight { next: now }),
            PuppetAction::Follow { entity } => {
                let entity = match entity {
                    EntityRef::Id(entity) => entity,
                    EntityRef::Name(name) => {
                        let (session, name) = (self.session, String::from(name));
                        self.host
                            .call_world(move |_, world| world.player_named(session, &name))
                            .await
                            .map_err(|_| "trvd is shutting down".to_owned())??
                    }
                };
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
            PuppetAction::Titan { floor, difficulty } => {
                let line = format!("!titan {floor} {difficulty}");
                return Ok(Some(
                    chat::run_line(&self.shared, self.account, &line).await,
                ));
            }
            PuppetAction::Say { text, channel } => {
                let world = channel == ChatChannel::World;
                return self.say(text.as_str(), world).await.map(Some);
            }
            PuppetAction::Jump => {
                self.advance(now).await;
                if !self.pilot.walker.jump() {
                    return Err("the puppet is in the air".to_owned());
                }
                self.send_inputs(Inputs {
                    jump: true,
                    ..Inputs::default()
                });
            }
            PuppetAction::Emote { emote } => {
                self.set_mode(Mode::Idle);
                let inputs = self.pilot.release();
                self.send_inputs(inputs);
                let number = emote_number(emote);
                self.relay(vec![protocol::start_emote(self.entity, number)]);
            }
            PuppetAction::Class { class } => {
                return self.switch_class(class.as_str()).await.map(Some);
            }
            PuppetAction::Wander { radius } => {
                let home = self.pilot.walker.position;
                self.set_mode(Mode::Wander(Stroll::about(home, radius.clamp(0.5, 32.0))));
            }
            PuppetAction::Equip { prefab } => {
                let (session, prefab) = (self.session, prefab.as_str().to_owned());
                return self
                    .host
                    .call_world(move |store, world| world.equip_prefab(store, session, &prefab))
                    .await
                    .map_err(|_| "trvd is shutting down".to_owned())?
                    .map(Some);
            }
            PuppetAction::Style { style } | PuppetAction::Unstyle { style } => {
                let (session, style) = (self.session, style.as_str().to_owned());
                return self
                    .host
                    .call_world(move |store, world| world.style(store, session, &style, on))
                    .await
                    .map_err(|_| "trvd is shutting down".to_owned())?
                    .map(|()| Some(if on { "style on" } else { "style off" }.to_owned()))
                    .map_err(|refusal| refusal.to_string());
            }
            PuppetAction::Costume { costume: skin } | PuppetAction::Uncostume { costume: skin } => {
                let (session, skin) = (self.session, skin.as_str().to_owned());
                return self
                    .host
                    .call_world(move |store, world| world.costume(store, session, &skin, on))
                    .await
                    .map_err(|_| "trvd is shutting down".to_owned())?
                    .map(|()| Some(if on { "costume on" } else { "costume off" }.to_owned()))
                    .map_err(|refusal| refusal.to_string());
            }
            PuppetAction::Choose { collection, prefab }
            | PuppetAction::Unchoose { collection, prefab } => {
                let (session, kind, key) =
                    (self.session, collection.kind(), prefab.as_str().to_owned());
                return self
                    .host
                    .call_world(move |store, world| {
                        if kind == crate::world::content::EMBLEM_KIND {
                            world.choose_emblem(store, session, &key, on)
                        } else if on {
                            world.equip(store, session, kind, &key)
                        } else {
                            world.unequip_collectable(store, session, kind, &key)
                        }
                    })
                    .await
                    .map_err(|_| "trvd is shutting down".to_owned())?
                    .map(|()| Some(if on { "chosen" } else { "taken off" }.to_owned()))
                    .map_err(|refusal| refusal.to_string());
            }
            // The admin endpoint moves it through the board first ([`Puppets::relocate`]); a guard.
            PuppetAction::World { .. } => {
                return Err("the board moves a puppet to another world".to_owned());
            }
        }
        Ok(None)
    }

    /// `ability <path>`: the inputs of the ability `path` of its bar, or of what that picker plays
    /// on its weapon ([`Played`]). They are aimed at `aim` or ahead, through the game connection's
    /// routing ([`Routing`]). Returns a note of the interaction, or why it was refused.
    async fn use_ability(
        &mut self,
        path: &str,
        aim: Option<[f32; 3]>,
        now: Instant,
    ) -> Result<String, String> {
        let shared = Arc::clone(&self.shared);
        let content = shared.world_content.get();
        // Its bar as it is now: a held swap may have put another item on it (the Bard's Crystal
        // Pop).
        let session = self.session;
        if let Ok(Some(bar)) = self
            .host
            .call_world(move |_, host| host.usable_bar(session))
            .await
        {
            self.bar = bar;
        }
        let played = if content.abilities.picker(path).is_some() {
            let (session, path) = (self.session, path.to_owned());
            self.host
                .call_world(move |_, host| host.picked_item(session, &path))
                .await
                .map_err(|_| "trvd is shutting down".to_owned())?
                .map(|(path, item, slot)| Played { path, item, slot })
        } else {
            None
        };
        let walker = &self.pilot.walker;
        let used = played.as_ref().map_or(path, |played| played.path.as_str());
        let rpc = content
            .abilities
            .get(used)
            .and_then(|ability| use_rpc(&ability.kind, walker.position, walker.yaw, aim));
        self.routing
            .face(walker.yaw, self.keys, &content.objects, now);
        let (counter, events) = self
            .routing
            .use_ability(&self.bar, path, played.as_ref(), rpc)?;
        // The others see the use as the routing shows it, not as one shown before.
        self.end_shown();
        // A charged use's RPC, the one before the end, and a held one's end wait for its hold.
        let hold_at = match rpc {
            Some(UseRpc::Charged { hold, .. } | UseRpc::ChargedThrow { hold, .. }) => {
                Some((events.len() - 2, hold))
            }
            Some(UseRpc::Held { hold }) => Some((events.len() - 1, hold)),
            _ => None,
        };
        let mut now = now;
        for (at, (name, params)) in events.into_iter().enumerate() {
            if let Some((rpc_at, hold)) = hold_at
                && rpc_at == at
            {
                now = self.hold(hold).await;
            }
            let Some(answer) = self.routing.route(&content.objects, now, name, &params) else {
                continue;
            };
            let own = self
                .routing
                .carry_out(&self.shared, &self.host, self.session, answer, now)
                .await;
            self.perceive(own.iter().flatten(), now);
        }
        match rpc {
            Some(UseRpc::Rush { target, .. }) => self.rush(target).await,
            Some(UseRpc::Blink { .. }) => self.blink().await,
            Some(UseRpc::Grapple { .. } | UseRpc::Leap { .. }) => self.ride().await,
            _ => {}
        }
        Ok(format!("used {path} on interaction {counter}"))
    }

    /// Moves itself where the world's blink put it, as its own client moves after its
    /// `SetDirection`, and tells where it stands; nowhere when the world refused the blink.
    async fn blink(&mut self) {
        let (session, feet) = (self.session, self.pilot.walker.position);
        let stop = (self.host).call_world(move |_, host| host.moved_to(session, feet));
        if let Ok(Some(to)) = stop.await {
            self.land_at(to, Instant::now());
        }
    }

    /// Rides a grapple's pull or a leap's flight as its own client moves itself, telling nothing
    /// then tells where it stands.
    async fn ride(&mut self) {
        let session = self.session;
        let (start, mut at, mut rest) = (Instant::now(), self.pilot.walker.position, 0);
        let mut moved = false;
        while rest < RIDE_REST && (moved || start.elapsed() < RIDE_WAIT) {
            self.hold(DRIVE).await;
            let feet = at;
            let to = (self.host).call_world(move |_, host| host.moved_to(session, feet));
            match to.await {
                Ok(Some(to)) => (at, moved, rest) = (to, true, 0),
                _ => rest += u32::from(moved),
            }
            if start.elapsed() > RIDE_LONGEST {
                break;
            }
        }
        if moved {
            self.land_at(at, Instant::now());
        }
    }

    /// Walks a charge's line from where it stands to `target` by [`RUSH_STRIDE`]s, telling each as
    /// its client's `MovementUpdate`s do, since trvd moves nobody on a charge.
    /// It walks the whole way to `target`, past where trvd clamps the flight and stops it.
    async fn rush(&mut self, target: [f32; 3]) {
        let (step, period) = (RUSH_STRIDE, RUSH_PERIOD);
        let from = self.pilot.walker.position;
        let way = [0, 1, 2].map(|k| target[k] - from[k]);
        let length = way.iter().map(|k| k * k).sum::<f32>().sqrt();
        let steps = (length / step).ceil().max(1.0);
        let velocity = way.map(|k| k / length * step / period.as_secs_f32());
        let mut now = Instant::now();
        for at in 1..=steps as u32 {
            now = self.hold(period).await;
            let done = at as f32 / steps;
            self.pilot.walker.position = [0, 1, 2].map(|k| from[k] + way[k] * done);
            self.tell_position(velocity, now);
        }
        self.land_at(target, now);
    }

    /// Waits `hold`, its frames read meanwhile as its client reads them; the time after.
    async fn hold(&mut self, hold: Duration) -> Instant {
        let until = Instant::now() + hold;
        while let Ok(Some(frame)) = tokio::time::timeout_at(until, self.feed.recv()).await {
            self.perceive(&frame, Instant::now());
        }
        tokio::time::sleep_until(until).await;
        Instant::now()
    }

    /// Reads `messages` the host sent the puppet at `now`, as its client would.
    fn perceive<'a>(&self, messages: impl IntoIterator<Item = &'a RawMessage>, now: Instant) {
        let mut view = lock(&self.view);
        for message in messages {
            view.perceive(message, self.entity, now);
        }
    }

    /// Says `text` to the real players it is shown to; a note of how many.
    async fn say(&self, text: &str, world: bool) -> Result<String, String> {
        let session = self.session;
        let listeners = self
            .host
            .call_world(move |_, host| host.listeners(session))
            .await
            .map_err(|_| "trvd is shutting down".to_owned())?
            .ok_or_else(|| "the puppet is not in a world".to_owned())?;
        let (class, channel) = if world {
            (protocol::WORLD_CHANNEL, "world")
        } else {
            (protocol::SAY_CHANNEL, "say")
        };
        if listeners.accounts.is_empty() {
            return Ok(if self.visible {
                format!("nobody heard it on the {channel} channel: no player is here")
            } else {
                "nobody heard it: the real players are not shown a hidden puppet".to_owned()
            });
        }
        let mut heard = 0;
        for account in listeners.accounts {
            let Some(listener) = self.shared.registry.in_world(account) else {
                continue;
            };
            let name = protocol::world_channel_name(
                class,
                protocol::wire_world_id(listener.assignment().world.0),
            );
            let line = protocol::player_line(listener.id, &listeners.name, text, &name);
            if listener.post_line(line) {
                heard += 1;
            }
        }
        debug!(puppet = self.id, heard, channel, "puppet said a line");
        Ok(format!(
            "said a line on the {channel} channel to {heard} player(s){}",
            if world {
                ""
            } else {
                "; it shows over its head within 40 blocks"
            }
        ))
    }

    /// Switches to the class of file stem `class` as a client's `SetClass` does; a note.
    async fn switch_class(&mut self, class: &str) -> Result<String, String> {
        let Some(wire) = CLASS_NUMBERS
            .iter()
            .find(|(_, stem)| *stem == class)
            .map(|(wire, _)| *wire)
        else {
            let names: Vec<&str> = CLASS_NUMBERS.iter().map(|(_, stem)| *stem).collect();
            return Err(format!(
                "no class {class}; the classes are {}",
                names.join(", ")
            ));
        };
        let session = self.session;
        let stem = class.to_owned();
        let switched = self
            .host
            .call_world(move |store, host| {
                // A class the account does not own is granted first, free, and made active; an
                // owned one is switched to.
                let (switch, granted) = match host
                    .purchase_class(store, session, &stem)
                    .map_err(|refusal| refusal.to_string())?
                {
                    Some(switch) => (switch, true),
                    None => (
                        host.switch_class(store, session, wire)
                            .map_err(|refusal| refusal.to_string())?,
                        false,
                    ),
                };
                let health = host.registry().player_health(session);
                let bar = host.usable_bar(session);
                Ok::<_, String>((
                    switch.changed,
                    granted,
                    bar,
                    health.map(|health| health.max),
                ))
            })
            .await
            .map_err(|_| "trvd is shutting down".to_owned())??;
        let (changed, granted, bar, max_health) = switched;
        // The new class's abilities have new ids: a swing shown under the old one ends.
        self.end_shown();
        self.bar = bar.unwrap_or_default();
        // Its health's share of the class's maximum at its level, read at the join and here
        // alone: a level set or gear that moves the maximum without a switch leaves the share
        // against the old one.
        if let Some(max_health) = max_health {
            lock(&self.view).max_health = max_health;
        }
        Ok(match (granted, changed) {
            (true, _) => format!("granted {class} and switched to it"),
            (false, true) => format!("switched to {class}"),
            (false, false) => format!("already {class}"),
        })
    }

    fn set_mode(&mut self, mode: Mode) {
        if !matches!(
            mode,
            Mode::Attack { .. } | Mode::Fight { .. } | Mode::Hunt { .. }
        ) {
            self.end_shown();
        }
        self.mode = mode;
        lock(&self.view).mode = mode.name();
    }

    /// Shows the others the begin of the ability `subject` (its entity id), as a client's
    /// `BeginOrQueueInteraction` is relayed; the one shown before ends first.
    fn show_begin(&mut self, subject: Option<u64>) {
        let Some(subject) = subject else { return };
        if self.shown == Some(subject) {
            return;
        }
        self.end_shown();
        self.shown = Some(subject);
        self.shown_until = None;
        let subject = i64::try_from(subject).unwrap_or(i64::MAX);
        // The attack key goes with the begin, in its frame, as the official relay sent them.
        self.send(
            vec![protocol::begin_interaction(self.entity, subject)],
            None,
        );
    }

    /// Shows the others the basic attack held, unless an ability or a shot is shown.
    fn hold_basic_attack(&mut self) {
        if self.shown_until.is_none() {
            self.show_begin(basic_attack(&self.bar));
        }
    }

    /// Shows the others the end of the ability shown, if one is.
    fn end_shown(&mut self) {
        self.shown_until = None;
        if self.shown.take().is_some() {
            self.send(vec![protocol::end_interaction(self.entity)], None);
        }
    }

    /// Relays `frame` to the others in range, as a client's actions are, when it is visible.
    fn relay(&self, frame: Vec<RawMessage>) {
        self.relay_as(frame, host::Delivery::Lossy);
    }

    fn relay_as(&self, frame: Vec<RawMessage>, delivery: host::Delivery) {
        if !self.visible {
            return;
        }
        let session = self.session;
        self.host.post_relay(move |world| {
            world.relay_held(session, vec![(frame, delivery)]);
        });
    }

    /// The next number of its random walk, xorshift64*.
    fn random(&mut self) -> u64 {
        let mut x = self.seed.max(1);
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.seed = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// A random number in `[0, 1)`.
    fn unit(&mut self) -> f32 {
        (self.random() >> 40) as f32 / (1u64 << 24) as f32
    }

    /// One step of what the puppet is doing: its walker moved on to now, then steered, then its
    /// moves told to the world ([`Puppet::tell_moves`]).
    async fn drive(&mut self) {
        let now = Instant::now();
        let (died, teleported) = {
            let mut view = lock(&self.view);
            (view.died, view.teleported.take())
        };
        if let Some(to) = teleported {
            self.land_at(to, now);
        }
        if let Some(at) = died {
            self.dead(at, now).await;
            return;
        }
        self.advance(now).await;
        // The strikes of its uses by path that fell due, where it faces now.
        let yaw = self.pilot.walker.yaw;
        self.routing.post_due(
            (&self.shared, &self.host),
            self.session,
            yaw,
            self.keys,
            now,
        );
        if self.jump_key.is_some_and(|due| now >= due) {
            self.jump_key = None;
            self.relay(vec![protocol::jump_end_relay(self.entity, self.jumps)]);
        }
        if self.shown_until.is_some_and(|due| now >= due) {
            self.end_shown();
        }
        match self.mode {
            Mode::Idle => {
                if let Some(pastime) = self.pastime {
                    self.set_off(self.rides, now).await;
                    self.set_mode(pastime);
                }
            }
            Mode::Walk { to } => {
                let inputs = self.pilot.steer(to, 0.0, ARRIVED);
                self.send_inputs(inputs);
                if self.pilot.stands() {
                    self.set_mode(Mode::Idle);
                }
            }
            Mode::Follow { entity } => {
                let target = lock(&self.view).whereabouts(entity, now);
                match target {
                    Some(at) => {
                        let mut inputs = self.pilot.steer(at, CLOSE_IN, FOLLOW_SLACK);
                        // Standing, it looks at the player when the player is well off its facing.
                        if !self.pilot.walker.forward && inputs.yaw.is_none() {
                            inputs.yaw = self.pilot.face_towards(at, FACE_SLACK);
                        }
                        self.send_inputs(inputs);
                    }
                    None => {
                        lock(&self.view).note = Some(format!("entity {entity} is gone"));
                        self.set_mode(Mode::Idle);
                        let inputs = self.pilot.release();
                        self.send_inputs(inputs);
                    }
                }
            }
            Mode::Wander(stroll) => self.mode = Mode::Wander(self.stroll(stroll, now)),
            Mode::Pulse(pulse) => self.mode = Mode::Pulse(self.pulse(pulse, now)),
            Mode::Attack { until, next } => {
                if now > until {
                    self.set_mode(Mode::Idle);
                } else if now >= next {
                    self.mode = Mode::Attack {
                        until,
                        next: next + SWING_PERIOD,
                    };
                    self.hold_basic_attack();
                    self.strike(Strike::Swing {
                        yaw: Some(self.pilot.walker.yaw),
                    })
                    .await;
                }
            }
            Mode::Fight { next } => match self.fight(next, now, false).await {
                Some(next) => self.mode = Mode::Fight { next },
                None => {
                    let inputs = self.pilot.release();
                    self.send_inputs(inputs);
                }
            },
            Mode::Hunt { next, pulse } => {
                self.mode = match self.fight(next, now, true).await {
                    Some(next) => Mode::Hunt { next, pulse },
                    None => Mode::Hunt {
                        next,
                        pulse: self.pulse(pulse, now),
                    },
                };
            }
        }
        self.tell_moves(now);
    }

    /// A step of its walk about: to a point of it, a rest there, then to another.
    fn stroll(&mut self, stroll: Stroll, now: Instant) -> Stroll {
        if let Some(to) = stroll.to {
            let inputs = self.pilot.steer(to, 0.0, ARRIVED);
            self.send_inputs(inputs);
            if !self.pilot.stands() {
                return stroll;
            }
            let (low, high) = WANDER_REST_MS;
            let pause = low + self.random() % (high - low);
            return Stroll {
                to: None,
                rest: now + Duration::from_millis(pause),
                ..stroll
            };
        }
        if now < stroll.rest {
            return stroll;
        }
        let angle = self.unit() * std::f32::consts::TAU;
        let away = stroll.radius * self.unit().sqrt();
        let [x, y, z] = stroll.home;
        Stroll {
            to: Some([x + away * angle.sin(), y, z + away * angle.cos()]),
            ..stroll
        }
    }

    /// A step of its run out and back ([`Pulse::goal`]). What stops it for [`STUCK`] it goes round,
    /// to one side for a while.
    fn pulse(&mut self, pulse: Pulse, now: Instant) -> Pulse {
        let at = self.pilot.walker.position;
        let away = |to: [f32; 3]| (to[0] - at[0]).hypot(to[2] - at[2]);
        let goal = pulse.goal(self.pilot.walker.speed, now);
        let round = pulse.round.filter(|(_, until)| now < *until);
        let (to, _) = round.unwrap_or((goal, now));
        let inputs = self.pilot.steer(to, 0.0, ARRIVED);
        self.send_inputs(inputs);
        let (was, seen) = pulse.got_to;
        if away(was) >= STUCK_NEAR || away(goal) < STUCK_NEAR {
            let got_to = (at, now);
            return Pulse {
                got_to,
                round,
                ..pulse
            };
        }
        if now.saturating_duration_since(seen) < STUCK {
            return Pulse { round, ..pulse };
        }
        let side = if self.random().is_multiple_of(2) {
            1.0
        } else {
            -1.0
        };
        let turn = (goal[0] - at[0]).atan2(goal[2] - at[2]) + side * std::f32::consts::FRAC_PI_2;
        let aside = [at[0] + 20.0 * turn.sin(), at[1], at[2] + 20.0 * turn.cos()];
        Pulse {
            got_to: (at, now),
            round: Some((aside, now + STUCK)),
            ..pulse
        }
    }

    /// Sets off as a player of the load test: on its mount when it `rides`, as its client mounts it
    /// (`SetClientMounted`), and at the speed its stats then give it, at which the others' clients
    /// move it.
    async fn set_off(&mut self, rides: bool, now: Instant) {
        if rides {
            let objects = &self.shared.world_content.get().objects;
            let mount = [Param::Uint(2), Param::Int(protocol::MOUNT_SLOT)];
            let answer = (self.routing).route(objects, now, net_event::SET_CLIENT_MOUNTED, &mount);
            if let Some(answer) = answer {
                let own = (self.routing)
                    .carry_out(&self.shared, &self.host, self.session, answer, now)
                    .await;
                self.perceive(own.iter().flatten(), now);
            }
        }
        let session = self.session;
        let speed = self
            .host
            .call_world(move |_, host| host.move_speed(session));
        if let Ok(Some(speed)) = speed.await {
            self.pilot.walker.speed = speed;
        }
    }

    /// A step of its fight with the nearest mob in reach of a walk: to it, or a swing at it when
    /// `next` has come; one that `hunts` leaves what it cannot hit ([`View::prey`]). When the next
    /// swing is due; `None` without a mob, its attack ended.
    async fn fight(&mut self, next: Instant, now: Instant, hunts: bool) -> Option<Instant> {
        let position = self.pilot.walker.position;
        let target = {
            let mut view = lock(&self.view);
            if hunts {
                view.prey(position, FIGHT_RANGE, now)
            } else {
                let nearest = view.nearest_mob(position, FIGHT_RANGE, now);
                nearest.map(|(_, at)| at)
            }
        };
        let Some(at) = target else {
            self.end_shown();
            return None;
        };
        let away = (at[0] - position[0]).hypot(at[2] - position[2]);
        if self.pilot.walker.forward || away > CLOSE_IN + FIGHT_SLACK {
            // Walking, it holds no attack.
            self.end_shown();
            let inputs = self.pilot.steer(at, CLOSE_IN, FIGHT_SLACK);
            self.send_inputs(inputs);
            // The first swing comes FIRST_SWING after it lets go, as after a begin.
            return Some(now + FIRST_SWING);
        }
        let yaw = self.pilot.face_towards(at, TURN_STEP);
        self.send_inputs(Inputs {
            yaw,
            ..Inputs::default()
        });
        self.hold_basic_attack();
        if now < next {
            return Some(next);
        }
        self.strike(Strike::Swing {
            yaw: Some(self.pilot.walker.yaw),
        })
        .await;
        Some(now + SWING_PERIOD)
    }

    /// Tells the world where it is, as a client's `MovementUpdate`s do: every [`MOVE_PERIOD`]
    /// while its walker moves, sliding to a stop too, and once when it stands again.
    fn tell_moves(&mut self, now: Instant) {
        lock(&self.view).position = self.pilot.walker.position;
        if !self.pilot.walker.is_still() {
            self.moving = true;
            if now.saturating_duration_since(self.told_at) >= MOVE_PERIOD {
                self.tell_position(self.pilot.walker.velocity, now);
            }
        } else if self.moving {
            self.moving = false;
            self.tell_position([0.0; 3], now);
        }
    }

    /// Moves its walker on to `now` over its world's blocks, which the store thread holds
    /// ([`host::WorldHost::walk`]); it stays where it is when the world cannot be asked.
    async fn advance(&mut self, now: Instant) {
        let seconds = self.pilot.elapse(now);
        if seconds <= 0.0 {
            return;
        }
        if let Some(blocks) = &self.blocks {
            self.pilot.walker.advance(seconds, blocks);
            return;
        }
        let (session, walker) = (self.session, self.pilot.walker);
        if let Ok(Some(walker)) = self
            .host
            .call_world(move |_, world| world.walk(session, walker, seconds))
            .await
        {
            self.pilot.walker = walker;
        }
    }

    /// Shows the others its new inputs at once, in one frame ([`Puppet::send`]): a new facing as
    /// `SetRotationLocal`, forward as its movement keys, and a jump as a client's is relayed, its
    /// rise to the world at once.
    fn send_inputs(&mut self, inputs: Inputs) {
        if let Some(forward) = inputs.forward {
            self.move_keys = if forward { FORWARD } else { 0 };
        }
        let mut frame = Vec::new();
        if let Some(yaw) = inputs.yaw {
            lock(&self.view).yaw = yaw;
            frame.push(protocol::rotation_local(self.entity, yaw));
        }
        let now = Instant::now();
        if inputs.jump {
            self.jumps += 1;
            frame.extend(protocol::jump_begin_relay(self.entity, self.jumps));
            self.jump_key = Some(now + JUMP_KEY);
            let objects = &self.shared.world_content.get().objects;
            (self.routing).jumped((&self.host, self.session), self.jumps, objects, now);
        }
        self.send(frame, inputs.yaw);
        if inputs.jump {
            self.moving = true;
            self.tell_position(self.pilot.walker.velocity, now);
        }
    }

    /// Relays `frame` (a facing, an interaction's begin or end), followed in the same frame by its
    /// keys when they changed, reliably: the others' clients walk, turn and swing it from them.
    fn send(&mut self, mut frame: Vec<RawMessage>, yaw: Option<f32>) {
        let attacking = self.shown.is_some() && self.shown == basic_attack(&self.bar);
        let keys = self.move_keys | if attacking { ATTACK_KEY } else { 0 };
        if self.keys != keys {
            self.keys = keys;
            frame.push(protocol::input_update(self.entity, keys));
        }
        if !self.visible || frame.is_empty() {
            return;
        }
        let session = self.session;
        self.host.post_relay(move |world| {
            if let Some(yaw) = yaw {
                world.face(session, yaw);
            }
            world.relay_held(session, vec![(frame, host::Delivery::Reliable)]);
        });
    }

    /// Posts its position as a `MovementUpdate` would (the same bounded path).
    fn tell_position(&mut self, velocity: [f32; 3], now: Instant) {
        self.told_at = now;
        let position = self.pilot.walker.position;
        lock(&self.view).position = position;
        let update = MovementUpdate {
            position,
            velocity,
            time: now.saturating_duration_since(self.started).as_secs_f64(),
            interval: MOVE_PERIOD.as_secs_f32(),
        };
        let tick = self.gate.tick(self.session, &update);
        if let Some(told) = &self.told {
            told(tick.is_some().then_some(position));
        }
        if let Some(tick) = tick {
            self.host.post_tick(tick);
        }
    }

    /// Strikes and returns how many mobs it hit.
    async fn strike(&mut self, strike: Strike) -> usize {
        let session = self.session;
        self.host
            .call_world(move |store, world| {
                world.strike(store, session, strike, None, std::time::Instant::now())
            })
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::content::{HUB_TAG, MobCatalog};

    /// The mob 70,000 as its birth shows it to a puppet, with its ability 70,001.
    fn shown_mob(view: &mut View, now: Instant) {
        let data = libretrv_world::data::Data::builtin();
        let fae = data.find("fae").unwrap();
        let at = [10.5, 41.0, 20.5];
        let birth = MobCatalog::synthetic()
            .birth(fae, 70_001, at, [10, 41, 20], 0.5, HUB_TAG)
            .unwrap();
        let spawn = protocol::object_spawn(70_000, &data.mob(fae).prefab, birth, at);
        view.perceive(&spawn, 41, now);
    }

    /// A wave runs out together, turns before its end, comes back, and sets out again.
    #[test]
    fn pulse_turns_back_and_out_again() {
        let since = Instant::now();
        let pulse = |bearing| Pulse {
            home: [100.0, 41.0, -50.0],
            reach: 40.0,
            bearing,
            since,
            got_to: ([0.0; 3], since),
            round: None,
        };
        let (east, north) = (pulse(std::f32::consts::FRAC_PI_2), pulse(0.0));
        // Ten seconds at 4 blocks a second would take it there; it turns after 9.5.
        let goal = |pulse: &Pulse, s: f32| pulse.goal(4.0, since + Duration::from_secs_f32(s));
        for start in [0.0, 19.0, 190.0] {
            for s in [0.1, 9.4] {
                let end = goal(&east, start + s);
                assert!(
                    (end[0] - 140.0).abs() < 0.01 && (end[2] + 50.0).abs() < 0.01,
                    "{end:?}"
                );
                assert!((goal(&north, start + s)[2] + 10.0).abs() < 0.01);
            }
            for s in [9.6, 18.9] {
                assert_eq!(goal(&east, start + s), east.home);
                assert_eq!(goal(&north, start + s), north.home);
            }
        }
    }

    /// A hunter goes for a mob a while, leaves it, and comes back to it later.
    #[test]
    fn hunter_leaves_and_returns() {
        let now = Instant::now();
        let mut view = View::new([0.0; 3], 100.0);
        shown_mob(&mut view, now);
        let from = [10.5, 41.0, 22.0];
        let mut hunts = |after: Duration| view.prey(from, FIGHT_RANGE, now + after).is_some();
        let short = Duration::from_millis(1);
        assert!(hunts(Duration::ZERO) && hunts(STINT - short));
        assert!(!hunts(STINT) && !hunts(RETURN - short));
        assert!(hunts(RETURN) && hunts(RETURN + STINT - short) && !hunts(RETURN + STINT));
        assert!(
            view.prey([90.0, 41.0, 22.0], FIGHT_RANGE, now + 3 * RETURN)
                .is_none()
        );
    }

    /// Every emote the admin API names has the client's `StartEmote` number, 10 for the bow.
    #[test]
    fn admin_emotes_match_client() {
        assert_eq!(emote_number(libretrv_admin::Emote::Bow), 10);
        for emote in libretrv_admin::Emote::ALL {
            assert_ne!(emote_number(emote), 0, "{emote}");
        }
    }

    /// An ability by path is routed as a client's inputs, one counter a use.
    #[test]
    fn path_ability_routes_like_client() {
        use libretrv_world::abilities::AbilityInput;
        use libretrv_world::ability_entities::ShotHit;
        const SHARDS: &str = "abilities/test/engine_shards";
        const CRASH: &str = "abilities/test/engine_crash";
        const SEEDS: &str = "abilities/test/engine_seeds";
        const BASIC: &str = "abilities/test/basic_attack";
        let bar = vec![
            (SHARDS.to_owned(), 4_242),
            (CRASH.to_owned(), 4_243),
            (SEEDS.to_owned(), 4_245),
            (BASIC.to_owned(), 4_244),
        ];
        let engine = EngineAbilities::from_paths([
            (SHARDS, ShotHit::Full),
            (CRASH, ShotHit::Full),
            (SEEDS, ShotHit::Full),
        ]);
        let mut routing = Routing::new(41, Arc::new(engine), None);
        let objects = ObjectCatalog::default();
        let now = Instant::now();
        let mut inputs = |path: &str, rpc: UseRpc| -> Vec<AbilityInput> {
            let (_, events) = routing.use_ability(&bar, path, None, Some(rpc)).unwrap();
            events
                .iter()
                .filter_map(|(name, params)| routing.route(&objects, now, name, params))
                .flat_map(|answer| answer.inputs)
                .collect()
        };
        let (origin, direction) = ([1.0, 2.5, 3.0], [0.0, 0.0, 1.0]);
        let path = SHARDS.to_owned();
        assert_eq!(
            inputs(SHARDS, UseRpc::Shot { origin, direction }),
            [
                AbilityInput::Begin {
                    item: 4_242,
                    counter: 1,
                    path: path.clone(),
                    hit: ShotHit::Full,
                },
                AbilityInput::Shot {
                    counter: 1,
                    origin,
                    direction,
                },
                AbilityInput::End {
                    counter: 1,
                    path,
                    until: None
                },
            ]
        );
        let (direction, target) = ([1.0, 0.0, 0.0], [6.0, 1.0, 3.0]);
        let path = CRASH.to_owned();
        assert_eq!(
            inputs(CRASH, UseRpc::Aim { direction, target }),
            [
                AbilityInput::Begin {
                    item: 4_243,
                    counter: 2,
                    path: path.clone(),
                    hit: ShotHit::Full,
                },
                AbilityInput::Aim {
                    counter: 2,
                    direction,
                    target,
                },
                AbilityInput::End {
                    counter: 2,
                    path,
                    until: None
                },
            ]
        );
        let direction = [0.0, -0.6, 0.8];
        let path = SEEDS.to_owned();
        assert_eq!(
            inputs(SEEDS, UseRpc::Throw { direction }),
            [
                AbilityInput::Begin {
                    item: 4_245,
                    counter: 3,
                    path: path.clone(),
                    hit: ShotHit::Full,
                },
                AbilityInput::Throw {
                    item: 4_245,
                    counter: 3,
                    direction,
                    container: 0,
                },
                AbilityInput::End {
                    counter: 3,
                    path,
                    until: None
                },
            ]
        );
        let refused = routing.use_ability(&bar, "abilities/test/other", None, None);
        assert_eq!(
            refused.err().as_deref(),
            Some("the puppet's bar has no abilities/test/other")
        );
        routing.face(1.25, 0, &objects, now);
        let (counter, events) = routing.use_ability(&bar, BASIC, None, None).unwrap();
        assert_eq!(counter, 4, "a refused use takes no counter");
        for (name, params) in &events {
            routing.route(&objects, now, name, params);
        }
        assert_eq!(
            routing.actions.strikes(now + FIRST_SWING),
            [Strike::Swing { yaw: Some(1.25) }]
        );
    }

    /// A picker's use as a client sends it: the begin and `VerifySlot` name the picker, the RPC its
    /// own item on the fan's component, the end what it plays.
    #[test]
    fn picker_use_names_picker_first() {
        let played = Played {
            path: "abilities/test/fan".to_owned(),
            item: 7,
            slot: 23,
        };
        let shot = UseRpc::Fan {
            origin: [1.0, 2.5, 3.0],
            direction: [0.0, 0.0, 1.0],
        };
        let events = use_events(4, 18, "abilities/test/picker", Some(&played), Some(shot));
        let [begin, verify, shoot, end] = &events[..] else {
            panic!("not four events");
        };
        assert_eq!(begin.1[2], Param::text("abilities/test/picker"));
        assert_eq!(verify.1[0], Param::Int64(4));
        assert_eq!(verify.1[1], Param::text(net_event::VERIFY_SLOT));
        assert_eq!(verify.1[2], Param::Int(net_event::PICKER_COMPONENT));
        assert_eq!(shoot.1[0], Param::Int64(7));
        assert_eq!(shoot.1[2], Param::Int(net_event::FAN_COMPONENT));
        assert_eq!(end.1[1], Param::text("abilities/test/fan"));
    }

    #[test]
    fn puppet_carries_player_on_ground() {
        let start = Instant::now();
        let mut view = View::new([0.0; 3], 1000.0);
        view.perceive(
            &protocol::transform_update(42, [10.0, 85.0, 10.0], None, None),
            41,
            start,
        );
        assert_eq!(view.whereabouts(42, start), Some([10.0, 85.0, 10.0]));
        // Its velocity, with a fall the ground stops: carried along x and z only.
        let velocity = protocol::set_velocity(42, [4.0, -9.8, 0.0]);
        view.perceive(&velocity, 41, start);
        let later = start + Duration::from_millis(500);
        assert_eq!(view.whereabouts(42, later), Some([12.0, 85.0, 10.0]));
        // Never past CARRY_LIMIT without news.
        let much_later = start + Duration::from_secs(10);
        assert_eq!(view.whereabouts(42, much_later), Some([16.0, 85.0, 10.0]));
        // A transform puts it where it is.
        view.perceive(
            &protocol::transform_update(42, [11.0, 85.0, 10.0], Some([0.0; 3]), None),
            41,
            later,
        );
        assert_eq!(view.whereabouts(42, much_later), Some([11.0, 85.0, 10.0]));
    }

    #[test]
    fn puppet_reads_mob_ai_state() {
        let data = libretrv_world::data::Data::builtin();
        let now = Instant::now();
        let mut view = View::new([0.0; 3], 1000.0);
        shown_mob(&mut view, now);
        let state = |view: &View| view.mobs[&70_000].state;
        assert_eq!(state(&view), None, "a birth names no state");
        // The activation leaves it idle; a chase names its target, the puppet's own entity.
        let activation = protocol::object_activation(70_000, MobCatalog::activation(data));
        view.perceive(&activation, 41, now);
        assert_eq!(state(&view), Some(MobState::Idle));
        let shown = [
            (
                protocol::MobState::Chase { target: 41 },
                MobState::Chase {
                    target: EntityId(41),
                },
            ),
            (
                protocol::MobState::GiveUp {
                    slow: data.tuning().ai.walk_slow,
                },
                MobState::GiveUp,
            ),
            (protocol::MobState::Idle, MobState::Idle),
        ];
        for (sent, read) in shown {
            view.perceive(&protocol::mob_state(70_000, sent), 41, now);
            assert_eq!(state(&view), Some(read));
        }
        let near = [10.0, 41.0, 20.0];
        assert_eq!(
            view.nearest_mob(near, 5.0, now).map(|(mob, _)| mob),
            Some(70_000)
        );
        // Dead: no target any more, and the report says it died.
        view.perceive(
            &protocol::mob_state(70_000, protocol::MobState::Dead),
            41,
            now,
        );
        assert_eq!(state(&view), Some(MobState::Dead));
        assert!(view.nearest_mob(near, 5.0, now).is_none());
        assert!(view.report(1).mobs[0].dying);
        // Another update says nothing of the state: a player's transform, a health bar.
        let walked = protocol::transform_update(42, [1.0, 2.0, 3.0], None, None);
        view.perceive(&walked, 41, now);
        assert_eq!(state(&view), Some(MobState::Dead));
        assert_eq!(mob_state(&protocol::health_update(70_000, 5.0)), None);
        assert_eq!(mob_state(&activation), Some((70_000, MobState::Idle)));
    }
}
