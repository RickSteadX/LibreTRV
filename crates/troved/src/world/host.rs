//! The world host: trove-world's [`Registry`] with every world instance, plus what troved adds
//! around it: the outbox that carries each player's events to its game connection, the movement
//! relay, and the translation of trove-world's events into wire messages ([`crate::protocol`]).
//!
//! # Threading and flow control
//!
//! The host lives on the store thread ([`crate::store_actor`]) next to the store it writes, so
//! world logic and SQLite never run on the async runtime and one thread owns both (enough for 2 to
//! 10 players). Game connections reach it in two ways:
//!
//! - requests they await (join, class switch, admin operations): one in flight per connection;
//! - movement ticks they post without waiting, at most [`TICKS_IN_FLIGHT`] per session; the
//!   connection drops and counts what does not fit, so one fast client cannot fill the thread's
//!   queue for the others.
//!
//! Events go back through each player's [`Outbox`], bounded at [`OUTBOX_MESSAGES`] messages and
//! [`OUTBOX_BYTES`] bytes. The host never waits on one: a movement relay that does not fit is
//! dropped and counted, and a message the client must not miss (a spawn, a class change) that does
//! not fit closes that client's world connection instead, since its view could no longer be kept
//! right; it reconnects with a fresh one. One slow client therefore never stalls the others.
//!
//! # Movement
//!
//! The real client moves with the `MovementUpdate` net event (OBSERVED,
//! docs/research/s1-gameplay-messages.md section 3.1). Its game connection reads the position and
//! velocity ([`crate::world::net_event::movement_update`]) and posts them as a [`Tick`];
//! trove-world keeps the position (refusing one that is not finite or lies outside the world),
//! applies its interest radius and names who should hear of it. Those players get a transform
//! update of the mover ([`protocol::transform_update`]), the form S1 shows; a player who comes into
//! range of another gets that player's position the same way (a catch-up). The client's velocity
//! goes along only when it is finite and at most [`MAX_SPEED`]; otherwise the update carries the
//! position alone. A tick holds no bytes of the frame it came in.
//!
//! # Events on the wire
//!
//! | trove-world event | Message | Source |
//! |---|---|---|
//! | `PlayerSpawned` | `WORLD_PLAYER_FULL_DATA` ([`protocol::player_full_data`]): an entity with the player's transform and active class | OBSERVED message; the entity inside INFERRED |
//! | `PlayerDespawned` | `WORLD_PLAYER_REMOVED` 0x0AA401B5 ([`protocol::player_removed`]) | OBSERVED |
//! | `PlayerMoved` | `WORLD_ENTITY_UPDATE` with the transform component | OBSERVED |
//! | `ClassChanged` | `WORLD_ENTITY_UPDATE` with the class component ([`protocol::class_update`]); never a `SetClass`. The switcher gets [`protocol::class_switch_reply`] from its connection | OBSERVED messages; the update's content INFERRED |
//! | `Joined` | nothing: the entry sends `WORLD_LOCAL_PLAYER_LOADED` | P1 |
//! | `BlocksChanged`, `CornerstonePlaced`, `CornerstoneRemoved` | nothing yet | S7b, S7c |
//!
//! Block edits, cornerstones and world changes are reachable as domain operations
//! ([`WorldHost::edit_block`] and the methods next to it, exposed through
//! [`crate::world::ops::WorldOps`]) without a wire binding: their messages are unknown until S7b and
//! S7c (docs/flows.md section 7).
//!
//! # Spawned mobs
//!
//! An admin's `!spawn` ([`crate::chat`]) brings mobs into being beside its player
//! ([`WorldHost::spawn_objects`]), each from a captured birth ([`crate::SpawnTemplates`]) with its
//! own position, home block, yaw and ids. The form-A [`protocol::object_spawn`] goes to every
//! player of that world as a message that must not be missed, and the activation update
//! ([`protocol::object_activation`]) follows [`protocol::ACTIVATION_DELAY`] later to the same
//! players ([`WorldHost::activate_objects`]), as the official server sent them
//! (docs/research/s7-spawn-and-chat.md sections 4 and 5). The host keeps both per world, in memory
//! only, so that a player who enters later gets them right after the players present. `!despawn`
//! ([`WorldHost::despawn_objects`]) forgets them and tells the players with
//! [`protocol::object_despawn`]. trove-world knows nothing of the mobs, and they do not survive a
//! restart.
//!
//! # Mobs alive, and combat
//!
//! Every [`crate::world::mobs::TICK`] the store thread runs [`WorldHost::think`]: each mob's
//! [`Brain`] decides what it does (wander, chase, swing, give up, walk home), and the players of
//! its world are told ([`protocol::mob_motion`], [`protocol::mob_state`],
//! [`protocol::mob_attack`]). A mob's swing that lands on a player costs [`MOB_HIT_SHARE`] of the
//! player's health, never below 1 (no player death was captured, docs/research/s8-mob-attacks.md
//! section 7); the player's health comes back by [`REGEN_SHARE`] every [`REGEN_PERIOD`]. Players
//! have health only when the entry content gives their maximum
//! ([`WorldHost::set_player_health`]); without it mobs swing and miss.
//!
//! A player's attacks reach the host as [`Strike`]s from its game connection (the swings of a held
//! basic attack, class abilities, shots; `crate::world::actions`). The server decides every hit
//! itself, as the official one did: no client message names the mob (docs/research/s8-combat.md
//! section 3). Each mob hit loses [`PLAYER_DAMAGE`] health (a critical hit, one in
//! [`CRITICAL_ONE_IN`], half as much again), chases the attacker, and dies at 0: its
//! `PlayDyingEffects` goes out with the killing blow and its removal [`REMOVE_AFTER_DEATH`] later
//! (s8-combat sections 4, 5 and 8).
//!
//! # Game actions
//!
//! What a player's actions show the others (jumps, facing, conveyances, interactions;
//! `crate::world::actions`) is built by its game connection and handed to [`WorldHost::relay`],
//! which delivers it to the other players of its world within trove-world's interest radius. An
//! outbox holds frames, so messages that share a frame on the official wire (a jump's two events)
//! share one here too.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TrySendError;
use tokio_util::sync::CancellationToken;
use tracing::{debug, error, info, trace, warn};
use trove_codec::RawMessage;
use trove_store::{
    Aabb, AccountId, Actor, AreaId, ProtectedArea, Store, StoreError, World, WorldId, WorldKind,
};
use trove_world::{
    Block, BlockPos, ClassId, CornerstonePlacement, CornerstoneRemoval, EditApplied, EntityId,
    FlatWorlds, FlushReport, Outgoing, PlayerSeed, PlayerView, Position, Protection, Registry,
    RegistryOptions, Rotation, SessionId, TransferDecision, WorldContent, WorldError, WorldEvent,
    WorldTarget, provisional,
};

use crate::protocol;
use crate::world::classes::ClassNumbering;
use crate::world::content::spawns::SpawnTemplate;
use crate::world::mobs::{self, Act, Brain};
use crate::world::net_event::MovementUpdate;

/// Most frames one player's outbox holds: messages, each in its own frame, except the few that
/// share one (a relayed jump's two events).
pub(crate) const OUTBOX_MESSAGES: usize = 512;

/// Most bytes (encoded messages) one player's outbox holds. A transform update is under 64 bytes,
/// so this is about a thousand of them; ours, not a protocol value.
pub(crate) const OUTBOX_BYTES: usize = 64 * 1024;

/// Most movement ticks of one session waiting for the store thread; ours.
pub(crate) const TICKS_IN_FLIGHT: usize = 32;

/// Fastest velocity passed on to other players, in blocks per second (the vector's length); ours.
/// S1's falls reached about 25 blocks per second (docs/research/s1-gameplay-messages.md section
/// 7). A client's velocity above it, or not finite, is not passed on.
pub(crate) const MAX_SPEED: f32 = 512.0;

/// Where the mobs of one `!spawn` stand relative to the admin, in blocks: in a row a few blocks to
/// its side (ours), snapped to the block centre at the admin's feet ([`object_place`]).
/// `MovementUpdate` carries no facing, so troved cannot tell what lies in front of the player.
pub(crate) const OBJECT_OFFSETS: [[f32; 3]; 5] = [
    [3.0, 0.0, 0.0],
    [3.0, 0.0, 2.0],
    [3.0, 0.0, -2.0],
    [5.0, 0.0, 1.0],
    [5.0, 0.0, -1.0],
];

/// Most spawned mobs one world keeps (each goes to every player who enters it); ours.
pub(crate) const MAX_OBJECTS_PER_WORLD: usize = 64;

/// A mob's health when its template names none: the level-6 mobs' 1,100 (OBSERVED,
/// docs/research/s8-combat.md section 8.4).
pub(crate) const DEFAULT_MOB_HEALTH: f64 = 1100.0;

/// What one hit of a player costs a mob. Ours: the official amounts killed every mob at once
/// (s8-combat section 6); this takes five hits from a 1,100-health mob.
pub(crate) const PLAYER_DAMAGE: f64 = 230.0;

/// One hit in this many is critical: half as much again, combat text kind 3 (OBSERVED rate 21 %,
/// multiplier ours; s8-combat section 8.4).
pub(crate) const CRITICAL_ONE_IN: u64 = 5;

/// A class ability hits this many times as hard as a swing; ours.
pub(crate) const ABILITY_FACTOR: f64 = 2.0;

/// A dead mob goes away this long after its killing blow (OBSERVED median 77 ms, s8-combat
/// section 5).
pub(crate) const REMOVE_AFTER_DEATH: Duration = Duration::from_millis(80);

/// A player's swing hits mobs this near on the ground plane, this far above or below, and within
/// this angle of its facing or this near at any angle (INFERRED from the hits of S1, s8-combat
/// section 8.4).
pub(crate) const SWING_REACH: f32 = 3.0;
pub(crate) const SWING_HEIGHT: f32 = 2.0;
pub(crate) const SWING_ARC: f32 = std::f32::consts::FRAC_PI_3;
pub(crate) const SWING_CLOSE: f32 = 1.0;

/// A class ability hits every mob this near, at any angle; ours.
pub(crate) const ABILITY_REACH: f32 = 5.0;

/// A shot flies this far, and hits a mob whose axis passes this near its line, in blocks; ours
/// (ice shards flew 170 blocks/s for 0.17 s, s8-combat section 3.4; a mob's hitbox is 0.5 wide).
pub(crate) const SHOT_RANGE: f32 = 30.0;
pub(crate) const SHOT_RADIUS: f32 = 0.9;
/// A mob's body, from its feet up, in blocks; ours (its hitbox half-height is 1.5,
/// s7-spawn-and-chat section 3.4).
pub(crate) const MOB_HEIGHT: f32 = 2.5;
/// A shot whose origin lies farther than this from where trove-world has its shooter is refused,
/// in blocks; ours (the client sends the origin, a hand's height above its feet).
pub(crate) const SHOT_ORIGIN_SLACK: f32 = 4.0;

/// What a mob's hit costs a player, as a share of its maximum health. Ours: the official level-6
/// mobs took under 0.02 %, which would not show (s8-mob-attacks section 6).
pub(crate) const MOB_HIT_SHARE: f64 = 0.03;

/// A hurt player's health comes back by this share of its maximum every [`REGEN_PERIOD`]
/// (OBSERVED 0.5 to 1 % every 1.054 s, s8-mob-attacks section 5).
pub(crate) const REGEN_SHARE: f64 = 0.01;
pub(crate) const REGEN_PERIOD: Duration = Duration::from_millis(1054);

/// How a message is delivered to an outbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Delivery {
    /// Movement: dropped when the outbox is full.
    Lossy,
    /// Anything the client must not miss: a full outbox closes the client's world connection.
    Reliable,
}

/// What became of a pushed message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pushed {
    Queued,
    Dropped,
    FellBehind,
    Gone,
}

/// The sending side of a player's outbox (held by the host). It queues frames: the messages of
/// one go out in one wire frame.
#[derive(Clone)]
pub(crate) struct Outbox {
    tx: mpsc::Sender<Vec<RawMessage>>,
    queued_bytes: Arc<AtomicUsize>,
    behind: CancellationToken,
}

/// The receiving side (held by the player's game connection).
pub(crate) struct OutboxReader {
    rx: mpsc::Receiver<Vec<RawMessage>>,
    queued_bytes: Arc<AtomicUsize>,
    behind: CancellationToken,
}

/// A new outbox of [`OUTBOX_MESSAGES`] messages and [`OUTBOX_BYTES`] bytes.
pub(crate) fn outbox() -> (Outbox, OutboxReader) {
    let (tx, rx) = mpsc::channel(OUTBOX_MESSAGES);
    let queued_bytes = Arc::new(AtomicUsize::new(0));
    let behind = CancellationToken::new();
    (
        Outbox {
            tx,
            queued_bytes: Arc::clone(&queued_bytes),
            behind: behind.clone(),
        },
        OutboxReader {
            rx,
            queued_bytes,
            behind,
        },
    )
}

impl Outbox {
    /// Queues `message` without waiting, in a frame of its own.
    #[cfg(test)]
    pub(crate) fn push(&self, message: RawMessage, delivery: Delivery) -> Pushed {
        self.push_frame(vec![message], delivery)
    }

    /// Queues the messages of one frame without waiting (module docs for what a full outbox
    /// does).
    pub(crate) fn push_frame(&self, frame: Vec<RawMessage>, delivery: Delivery) -> Pushed {
        let len = frame_len(&frame);
        // Reserve the bytes first, and give them back when the frame does not go in.
        let before = self.queued_bytes.fetch_add(len, Ordering::AcqRel);
        let sent = if before.saturating_add(len) <= OUTBOX_BYTES {
            self.tx.try_send(frame)
        } else {
            Err(TrySendError::Full(frame))
        };
        match sent {
            Ok(()) => Pushed::Queued,
            Err(TrySendError::Full(_)) => {
                self.queued_bytes.fetch_sub(len, Ordering::AcqRel);
                match delivery {
                    Delivery::Lossy => Pushed::Dropped,
                    Delivery::Reliable => {
                        self.behind.cancel();
                        Pushed::FellBehind
                    }
                }
            }
            Err(TrySendError::Closed(_)) => {
                self.queued_bytes.fetch_sub(len, Ordering::AcqRel);
                Pushed::Gone
            }
        }
    }
}

/// The bytes a frame's messages take encoded.
fn frame_len(frame: &[RawMessage]) -> usize {
    frame.iter().map(RawMessage::encoded_len).sum()
}

impl OutboxReader {
    /// The next queued frame, its messages to share one wire frame; `None` once the host dropped
    /// its side.
    pub(crate) async fn recv(&mut self) -> Option<Vec<RawMessage>> {
        let frame = self.rx.recv().await?;
        self.queued_bytes
            .fetch_sub(frame_len(&frame), Ordering::AcqRel);
        Some(frame)
    }

    /// Cancelled when a message the client must not miss did not fit: the connection closes.
    pub(crate) fn fell_behind(&self) -> &CancellationToken {
        &self.behind
    }

    /// Bytes queued right now.
    #[cfg(test)]
    pub(crate) fn queued_bytes(&self) -> usize {
        self.queued_bytes.load(Ordering::Acquire)
    }
}

/// One movement tick on its way to the host. Holding it holds one of its session's
/// [`TICKS_IN_FLIGHT`] slots.
pub(crate) struct Tick {
    session: SessionId,
    position: Position,
    /// The client's velocity, if plausible ([`MAX_SPEED`]).
    velocity: Option<[f32; 3]>,
    _slot: TickSlot,
}

struct TickSlot(Arc<AtomicUsize>);

impl Drop for TickSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Counts one session's ticks in flight.
#[derive(Clone, Default)]
pub(crate) struct TickGate(Arc<AtomicUsize>);

impl TickGate {
    /// A tick for the host from a `MovementUpdate`, or `None` when [`TICKS_IN_FLIGHT`] are
    /// already waiting.
    pub(crate) fn tick(&self, session: SessionId, update: &MovementUpdate) -> Option<Tick> {
        if self.0.fetch_add(1, Ordering::AcqRel) >= TICKS_IN_FLIGHT {
            self.0.fetch_sub(1, Ordering::AcqRel);
            return None;
        }
        let [x, y, z] = update.position;
        Some(Tick {
            session,
            position: Position::new(x, y, z),
            velocity: plausible_velocity(update.velocity),
            _slot: TickSlot(Arc::clone(&self.0)),
        })
    }
}

/// `velocity` if it is finite and at most [`MAX_SPEED`] long. trove-world checks the position;
/// the velocity goes to the other players unread, so it is checked here.
fn plausible_velocity(velocity: [f32; 3]) -> Option<[f32; 3]> {
    let [x, y, z] = velocity;
    let speed = (x * x + y * y + z * z).sqrt();
    (speed.is_finite() && speed <= MAX_SPEED).then_some(velocity)
}

/// Who plays a member of a world.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Seat {
    /// A game client.
    Client,
    /// A puppet troved runs itself (`crate::world::puppets`); a hidden one is shown to puppets
    /// only.
    Puppet { visible: bool },
}

/// A player entering a world at its `WORLD_READY`, or a puppet.
pub(crate) struct Join {
    pub(crate) world: WorldId,
    pub(crate) session: SessionId,
    pub(crate) account: AccountId,
    /// The entity id handed out at the world login (unique across worlds).
    pub(crate) entity: EntityId,
    pub(crate) outbox: Outbox,
    pub(crate) seat: Seat,
}

/// A world as the host reports it: its store row and the block players appear on, `None` when
/// it could not be loaded (it is then not served).
#[derive(Debug, Clone)]
pub(crate) struct HostedWorld {
    pub(crate) world: World,
    pub(crate) spawn: Option<[i32; 3]>,
}

/// Why a class switch did not happen. Messages hold local ids and class numbers only.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ClassRefusal {
    #[error("the player is not in a world")]
    NotInWorld,
    #[error("class number {0} is not in the class table")]
    UnknownNumber(i64),
    #[error(transparent)]
    World(#[from] WorldError),
}

/// A class switch that happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClassSwitch {
    pub(crate) class: ClassId,
    /// The class file stem (game vocabulary, safe to log).
    pub(crate) key: String,
    /// Whether the class changed (false when the player already had it).
    pub(crate) changed: bool,
}

/// Where a player stands, as `!where` reports it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Whereabouts {
    pub(crate) world: WorldId,
    /// The world's name (the store's, safe to show).
    pub(crate) name: String,
    pub(crate) position: Position,
    /// Players in the world, this one included.
    pub(crate) players: usize,
    /// Spawned mobs the world keeps.
    pub(crate) objects: usize,
}

/// Why spawned objects were not placed or removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum ObjectRefusal {
    #[error("the player is not in a world")]
    NotInWorld,
    #[error("the world keeps {held} spawned objects, the most it keeps")]
    Full { held: usize },
}

/// The entity ids of one mob: its own, and its ability entities' in the template's order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ObjectIds {
    pub(crate) entity: u64,
    pub(crate) abilities: Vec<u64>,
}

/// Mobs one `!spawn` placed.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ObjectsSpawned {
    pub(crate) world: WorldId,
    /// Each mob's entity id and position.
    pub(crate) entities: Vec<(u64, [f32; 3])>,
    /// The players who were sent them, the admin included: the activation goes to them.
    pub(crate) told: Vec<SessionId>,
}

/// A mob an admin's `!spawn` placed, kept for the players who enter its world later, with its
/// mind.
#[derive(Debug, Clone)]
struct SpawnedObject {
    entity: u64,
    /// Where it was born (its spawn message says so).
    born: [f32; 3],
    /// Its health at birth.
    max_health: f64,
    spawn: RawMessage,
    activation: Option<RawMessage>,
    brain: Brain,
    /// When a dead mob goes away.
    remove_at: Option<Instant>,
}

impl SpawnedObject {
    /// What a player who comes after the birth needs besides the spawn and the activation: where
    /// the mob is and how it moves, when that is no longer where and how it was born, its AI state
    /// when it is not idle, and its health when it is hurt.
    fn catch_up(&self, now: Instant) -> Vec<RawMessage> {
        let position = self.brain.position(now);
        let mut messages = Vec::new();
        if self.brain.moving() || position != self.born {
            messages.extend(protocol::mob_motion(
                self.entity,
                position,
                self.brain.yaw(),
                self.brain.velocity(),
            ));
        }
        if let Some(state) = self.brain.shown_state() {
            messages.push(protocol::mob_state(self.entity, state));
        }
        if self.brain.health() < self.max_health {
            messages.push(protocol::health_update(self.entity, self.brain.health()));
        }
        messages
    }
}

/// A player's attack, as its game connection reports it (module docs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Strike {
    /// A swing of a held basic attack, facing `yaw` (the last `SetInput`'s; `None` before one
    /// came).
    Swing { yaw: Option<f32> },
    /// A class ability: every mob near.
    Ability,
    /// A shot from `origin` along `direction`.
    Shot {
        origin: [f32; 3],
        direction: [f32; 3],
    },
}

/// A player's health, kept by the host while the player is in a world.
#[derive(Debug, Clone, Copy)]
struct Health {
    now: f64,
    max: f64,
    /// When it next comes back by [`REGEN_SHARE`].
    regen_at: Instant,
}

/// Where a mob placed `offset` from a player at `at` stands: on the centre of its block, at the
/// player's feet height (OBSERVED: births stand on a block centre at a whole-number height,
/// docs/research/s7-spawn-and-chat.md section 3.5), its home block (the floor of that, 0x56 f15),
/// and the yaw that faces the player.
///
/// INFERRED: yaw 0 faces +z and grows towards +x (`atan2(dx, dz)`); S1 shows only that a
/// quaternion of 90 degrees goes with a yaw of pi/2 (section 3.2).
pub(crate) fn object_place(at: Position, offset: [f32; 3]) -> ([f32; 3], [i32; 3], f32) {
    let block = |value: f32| f64::from(value).floor();
    let x = block(at.x + offset[0]);
    let y = f64::from(at.y + offset[1]).round();
    let z = block(at.z + offset[2]);
    let position = [(x + 0.5) as f32, y as f32, (z + 0.5) as f32];
    // In the world's bounds, so far inside the `i32` range (`as` saturates anyway).
    let home = [x as i32, y as i32, z as i32];
    let yaw = (at.x - position[0]).atan2(at.z - position[2]);
    (position, home, yaw)
}

/// A player in a world, as the host tracks it.
struct Member {
    account: AccountId,
    entity: EntityId,
    outbox: Outbox,
    /// Movement messages and action relays dropped because this player's outbox was full.
    dropped: u64,
    /// Its health, when the entry content gives the maximum (module docs).
    health: Option<Health>,
    seat: Seat,
}

/// trove-world's registry and troved's delivery around it (module docs).
pub(crate) struct WorldHost {
    registry: Registry,
    classes: ClassNumbering,
    members: HashMap<SessionId, Member>,
    /// Spawned mobs per world, in spawn order (module docs).
    objects: HashMap<WorldId, Vec<SpawnedObject>>,
    /// The players' maximum health, from the entry content (module docs).
    player_health: Option<f64>,
    /// xorshift64 state for critical hits.
    rng: u64,
}

/// The frame that tells the players what the mob `entity` does, and how it is delivered. A swing's
/// hit ([`Act::Hit`]) is the host's to apply ([`WorldHost::think`]).
fn act_frame(entity: u64, act: Act) -> (Vec<RawMessage>, Delivery) {
    match act {
        Act::Move {
            position,
            yaw,
            velocity,
        } => (
            protocol::mob_motion(entity, position, yaw, velocity),
            Delivery::Reliable,
        ),
        Act::Turn { yaw } => (vec![protocol::rotation_local(entity, yaw)], Delivery::Lossy),
        Act::Position {
            position,
            velocity,
            yaw,
        } => (
            vec![protocol::mob_position(entity, position, velocity, yaw)],
            Delivery::Lossy,
        ),
        Act::State(state) => (vec![protocol::mob_state(entity, state)], Delivery::Reliable),
        Act::Swing { .. } => (vec![protocol::mob_attack(entity, 0)], Delivery::Reliable),
        Act::Healed { health } => (
            vec![protocol::health_update(entity, health)],
            Delivery::Reliable,
        ),
        Act::Hit { .. } => (Vec::new(), Delivery::Lossy),
    }
}

/// Whether a swing from `at` facing `yaw` hits a mob at `mob` (module docs). Without a facing, it
/// hits what is within [`SWING_CLOSE`] and twice that at any angle.
fn swing_hits(at: [f32; 3], yaw: Option<f32>, mob: [f32; 3]) -> bool {
    let away = mobs::distance(at, mob);
    if away > SWING_REACH || (mob[1] - at[1]).abs() > SWING_HEIGHT {
        return false;
    }
    match yaw {
        Some(yaw) => {
            away <= SWING_CLOSE || mobs::angle_between(mobs::yaw_to(at, mob), yaw) <= SWING_ARC
        }
        None => away <= 2.0 * SWING_CLOSE,
    }
}

/// The first mob a shot from `origin` along `direction` hits within [`SHOT_RANGE`], if any: the
/// line passes within [`SHOT_RADIUS`] of the mob's axis between its feet and [`MOB_HEIGHT`].
fn shot_hits<'a>(
    origin: [f32; 3],
    direction: [f32; 3],
    objects: impl Iterator<Item = &'a SpawnedObject>,
    now: Instant,
) -> Option<u64> {
    let [dx, dy, dz] = direction;
    let length = (dx * dx + dy * dy + dz * dz).sqrt();
    if !length.is_finite() || length < f32::EPSILON || origin.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let unit = [dx / length, dy / length, dz / length];
    let mut best: Option<(f32, u64)> = None;
    for object in objects {
        let mob = object.brain.position(now);
        // Along the line, the point nearest the mob's axis on the ground plane.
        let along = (mob[0] - origin[0]) * unit[0] + (mob[2] - origin[2]) * unit[2];
        let flat = unit[0].hypot(unit[2]);
        let t = if flat > f32::EPSILON {
            (along / (flat * flat)).clamp(0.0, SHOT_RANGE)
        } else {
            0.0
        };
        let point = [
            origin[0] + unit[0] * t,
            origin[1] + unit[1] * t,
            origin[2] + unit[2] * t,
        ];
        let near = mobs::distance(point, mob) <= SHOT_RADIUS;
        let level = point[1] >= mob[1] - SHOT_RADIUS && point[1] <= mob[1] + MOB_HEIGHT;
        if near && level && best.is_none_or(|(nearest, _)| t < nearest) {
            best = Some((t, object.entity));
        }
    }
    best.map(|(_, entity)| entity)
}

/// The block a position stands in, as spawn coordinates (`[0, 0, 0]` for one outside the `i32`
/// range, which trove-world never lets a player reach).
fn block_of(position: Position) -> [i32; 3] {
    position.block().map_or([0, 0, 0], BlockPos::to_array)
}

/// The player entity an event is about, if it is about one.
fn event_subject(event: &WorldEvent) -> Option<u64> {
    match event {
        WorldEvent::PlayerSpawned(view) => Some(view.entity.0),
        WorldEvent::PlayerDespawned { entity }
        | WorldEvent::PlayerMoved { entity, .. }
        | WorldEvent::ClassChanged { entity, .. } => Some(entity.0),
        _ => None,
    }
}

/// trove-world's event names, for logs (events can hold display names; only kinds are logged).
fn event_kind(event: &WorldEvent) -> &'static str {
    match event {
        WorldEvent::Joined { .. } => "joined",
        WorldEvent::PlayerSpawned(_) => "player spawned",
        WorldEvent::PlayerDespawned { .. } => "player despawned",
        WorldEvent::PlayerMoved { .. } => "player moved",
        WorldEvent::ClassChanged { .. } => "class changed",
        WorldEvent::BlocksChanged(_) => "blocks changed",
        WorldEvent::CornerstonePlaced { .. } => "cornerstone placed",
        WorldEvent::CornerstoneRemoved { .. } => "cornerstone removed",
        _ => "other",
    }
}

/// The name of the hub trove-world looks up: the hub with the lowest world id when one exists
/// (what troved assigned before it hosted trove-world), else `hub`, or `hub-<n>` when another
/// kind of world already took that name.
fn hub_name(store: &mut Store) -> Result<String, StoreError> {
    let worlds = store.worlds().list()?;
    if let Some(hub) = worlds
        .iter()
        .filter(|world| world.kind == WorldKind::Hub)
        .min_by_key(|world| world.id)
    {
        return Ok(hub.name.clone());
    }
    let mut name = provisional::HUB_WORLD_NAME.to_owned();
    let mut suffix = 1;
    while worlds.iter().any(|world| world.name == name) {
        suffix += 1;
        name = format!("{}-{suffix}", provisional::HUB_WORLD_NAME);
    }
    Ok(name)
}

impl WorldHost {
    /// Sets the worlds up: the hub (created on first start, with its protected centre defined
    /// once, both audited as the server), then every other world of the store, loaded now so that
    /// a world whose saved edits cannot be read is found at startup. Such a world is reported with
    /// no spawn and is not served; the hub must load.
    pub(crate) fn start(
        store: &mut Store,
        content: Arc<WorldContent>,
        classes: ClassNumbering,
    ) -> Result<(Self, Vec<HostedWorld>), WorldError> {
        classes
            .check(&content.classes)
            .map_err(|error| WorldError::InvalidConfig(error.to_string()))?;
        let factory = FlatWorlds::new(&content.blocks)?;
        let options = RegistryOptions {
            server: Actor::server(),
            hub_name: hub_name(store)?,
        };
        let mut registry = Registry::new(content, Box::new(factory), options);
        let hub = registry.ensure_hub(store)?;
        let mut worlds = Vec::new();
        for world in store.worlds().list()? {
            let spawn = match registry.load(store, world.id) {
                Ok(()) => registry
                    .instance(world.id)
                    .map(|instance| block_of(instance.spawn())),
                Err(error) if world.id == hub => return Err(error),
                Err(error) => {
                    error!(
                        world = %world.id,
                        name = %world.name,
                        %error,
                        "the world cannot be loaded and is not served; `trovectl world reset` it \
                         and restart troved"
                    );
                    None
                }
            };
            worlds.push(HostedWorld { world, spawn });
        }
        let host = Self {
            registry,
            classes,
            members: HashMap::new(),
            objects: HashMap::new(),
            player_health: None,
            rng: 0x2545_F491_4F6C_DD1D,
        };
        Ok((host, worlds))
    }

    /// Gives players `max` health from their entry on (module docs); `None` takes it away. A value
    /// that is not finite and positive counts as `None`.
    pub(crate) fn set_player_health(&mut self, max: Option<f64>) {
        self.player_health = max.filter(|max| max.is_finite() && *max > 0.0);
    }

    /// The registry, for reads.
    pub(crate) fn registry(&self) -> &Registry {
        &self.registry
    }

    /// The class numbering in force.
    pub(crate) fn classes(&self) -> &ClassNumbering {
        &self.classes
    }

    /// The session of `account`'s player, when it is in a world.
    pub(crate) fn session_of_account(&self, account: AccountId) -> Option<SessionId> {
        self.members
            .iter()
            .find(|(_, member)| member.account == account)
            .map(|(session, _)| *session)
    }

    /// Players in `world` (0 when it is not loaded).
    pub(crate) fn player_count(&self, world: WorldId) -> usize {
        self.registry
            .instance(world)
            .map_or(0, trove_world::Instance::player_count)
    }

    // ----- players ---------------------------------------------------------------------------

    /// Puts a player into its world. Returns the messages for the newcomer (the players already
    /// there, with their classes, then the world's spawned objects), which its connection sends
    /// after `WORLD_LOCAL_PLAYER_LOADED`; the others are told through their outboxes.
    ///
    /// A previous session of the same account still in a world is taken out first: troved's
    /// session registry keeps one session per account, so that one was replaced and its
    /// connection is closing.
    pub(crate) fn join(
        &mut self,
        store: &mut Store,
        join: Join,
    ) -> Result<Vec<RawMessage>, WorldError> {
        if let Some(stale) = self.session_of_account(join.account) {
            info!(
                account = %join.account,
                "the account's replaced session was still in a world; it leaves first"
            );
            self.leave(store, stale);
        }
        let seed = PlayerSeed::new(join.account).with_entity(join.entity);
        let events = self.registry.join(store, join.world, join.session, seed)?;
        let now = Instant::now();
        self.members.insert(
            join.session,
            Member {
                account: join.account,
                entity: join.entity,
                outbox: join.outbox,
                dropped: 0,
                health: self.player_health.map(|max| Health {
                    now: max,
                    max,
                    regen_at: now,
                }),
                seat: join.seat,
            },
        );
        let mut direct = self.route(events, Some(join.session));
        let alive = |object: &&SpawnedObject| object.remove_at.is_none();
        for object in self
            .objects
            .get(&join.world)
            .into_iter()
            .flatten()
            .filter(alive)
        {
            direct.push(object.spawn.clone());
            direct.extend(object.activation.clone());
            direct.extend(object.catch_up(now));
        }
        Ok(direct)
    }

    /// Takes a player out of its world (its connection ended). Saves happen as trove-world does
    /// them on leave; a failed write stays pending for the next flush.
    pub(crate) fn leave(&mut self, store: &mut Store, session: SessionId) {
        let Some(member) = self.members.remove(&session) else {
            return;
        };
        let was_hidden = member.seat == (Seat::Puppet { visible: false });
        match self.registry.leave(store, session) {
            Ok(departure) => {
                if let Err(error) = &departure.saved {
                    warn!(
                        account = %member.account,
                        %error,
                        "saving on leave failed; the next flush retries"
                    );
                }
                let events = departure
                    .events
                    .into_iter()
                    .filter(|outgoing| !was_hidden || self.is_puppet(outgoing.to))
                    .collect();
                self.route(events, None);
            }
            Err(error) => debug!(session = %session, %error, "leave of a player not in a world"),
        }
        if member.dropped > 0 {
            info!(
                account = %member.account,
                dropped = member.dropped,
                "movement updates or action relays for this player were dropped because its \
                 outbox was full"
            );
        }
    }

    /// A movement tick (module docs).
    pub(crate) fn tick(&mut self, tick: Tick) {
        let Tick {
            session,
            position,
            velocity,
            _slot,
        } = tick;
        let Some(mover) = self.members.get(&session).map(|member| member.entity) else {
            return;
        };
        // MovementUpdate carries no facing (s1-gameplay-messages section 3.1).
        let rotation = self.current_rotation(session).unwrap_or_default();
        let events = match self.registry.move_player(session, position, rotation) {
            Ok(events) => events,
            Err(error) => {
                debug!(session = %session, %error, "movement refused by the world");
                return;
            }
        };
        for Outgoing { to, event } in events {
            let WorldEvent::PlayerMoved {
                entity, position, ..
            } = event
            else {
                continue;
            };
            if !self.shown_to(entity.0, to) {
                continue;
            }
            let at = [position.x, position.y, position.z];
            let update = if entity == mover {
                protocol::transform_update(mover.0, at, velocity)
            } else {
                // `to` just came into range of `entity`: where it stands.
                protocol::transform_update(entity.0, at, None)
            };
            self.deliver(to, update, Delivery::Lossy);
        }
    }

    /// Switches the player's class to the one wire number `wire` names (through
    /// [`ClassNumbering`]); trove-world stores it and the others are told.
    pub(crate) fn set_class(
        &mut self,
        store: &mut Store,
        session: SessionId,
        wire: i64,
    ) -> Result<ClassSwitch, ClassRefusal> {
        if !self.members.contains_key(&session) {
            return Err(ClassRefusal::NotInWorld);
        }
        let class = self
            .classes
            .class(wire)
            .ok_or(ClassRefusal::UnknownNumber(wire))?;
        let events = self.registry.switch_class(store, session, class)?;
        let changed = !events.is_empty();
        self.route(events, None);
        let key = self
            .registry
            .content()
            .classes
            .get(class)
            .map(|entry| entry.key.clone())
            .unwrap_or_default();
        Ok(ClassSwitch {
            class,
            key,
            changed,
        })
    }

    // ----- spawned objects (admin chat commands) ----------------------------------------------

    /// The world and position of `account`'s player, when it is in a world.
    fn locate(&self, account: AccountId) -> Option<(WorldId, Position)> {
        let session = self.session_of_account(account)?;
        let world = self.registry.world_of(session)?;
        let player = self.registry.instance(world)?.player(session)?;
        Some((world, player.position))
    }

    /// Where `account`'s player stands (`!where`).
    pub(crate) fn whereabouts(&self, account: AccountId) -> Option<Whereabouts> {
        let (world, position) = self.locate(account)?;
        let instance = self.registry.instance(world)?;
        Some(Whereabouts {
            world,
            name: instance.world().name.clone(),
            position,
            players: instance.player_count(),
            objects: self.objects.get(&world).map_or(0, Vec::len),
        })
    }

    /// `!spawn`: one mob of `mob` per entry of `ids` (at most [`OBJECT_OFFSETS`]), beside
    /// `account`'s player, from `template`, sent to every player of its world and kept for those
    /// who enter later (module docs). The activation follows with
    /// [`WorldHost::activate_objects`].
    pub(crate) fn spawn_objects(
        &mut self,
        account: AccountId,
        mob: &'static protocol::Mob,
        template: &SpawnTemplate,
        ids: &[ObjectIds],
    ) -> Result<ObjectsSpawned, ObjectRefusal> {
        let (world, at) = self.locate(account).ok_or(ObjectRefusal::NotInWorld)?;
        let held = self.objects.get(&world).map_or(0, Vec::len);
        let count = ids.len().min(OBJECT_OFFSETS.len());
        if held + count > MAX_OBJECTS_PER_WORLD {
            return Err(ObjectRefusal::Full { held });
        }
        let now = Instant::now();
        let max_health = template.health().unwrap_or(DEFAULT_MOB_HEALTH);
        let placed: Vec<SpawnedObject> = ids
            .iter()
            .zip(OBJECT_OFFSETS)
            .map(|(ids, offset)| {
                let (position, home, yaw) = object_place(at, offset);
                let overrides = template.render(&ids.abilities, position, home, yaw);
                SpawnedObject {
                    entity: ids.entity,
                    born: position,
                    max_health,
                    spawn: protocol::object_spawn(ids.entity, mob.asset_path, overrides, position),
                    activation: template
                        .activation()
                        .map(|blob| protocol::object_activation(ids.entity, blob.to_vec())),
                    brain: Brain::new(ids.entity, position, yaw, max_health, now),
                    remove_at: None,
                }
            })
            .collect();
        let messages: Vec<RawMessage> = placed.iter().map(|o| o.spawn.clone()).collect();
        let told = self.sessions_in(world);
        self.tell(&told, &messages);
        let entities = placed
            .iter()
            .map(|object| (object.entity, object.born))
            .collect();
        self.objects.entry(world).or_default().extend(placed);
        Ok(ObjectsSpawned {
            world,
            entities,
            told,
        })
    }

    /// Sends the activation updates of the mobs `entities` of `world` to the players of `told`
    /// still there. A mob despawned meanwhile gets none. Returns how many updates went out.
    pub(crate) fn activate_objects(
        &mut self,
        world: WorldId,
        entities: &[u64],
        told: &[SessionId],
    ) -> usize {
        let messages: Vec<RawMessage> = self
            .objects
            .get(&world)
            .into_iter()
            .flatten()
            .filter(|object| entities.contains(&object.entity))
            .filter_map(|object| object.activation.clone())
            .collect();
        let present = self.sessions_in(world);
        let still: Vec<SessionId> = told
            .iter()
            .copied()
            .filter(|session| present.contains(session))
            .collect();
        self.tell(&still, &messages);
        messages.len() * still.len()
    }

    /// `!despawn`: forgets every spawned mob of `account`'s world and tells its players; returns
    /// how many there were.
    pub(crate) fn despawn_objects(&mut self, account: AccountId) -> Result<usize, ObjectRefusal> {
        let (world, _) = self.locate(account).ok_or(ObjectRefusal::NotInWorld)?;
        let objects = self.objects.remove(&world).unwrap_or_default();
        let now = Instant::now();
        // Dead mobs not yet removed are removed here as well (their removal was still due).
        let messages: Vec<RawMessage> = objects
            .iter()
            .map(|object| protocol::object_despawn(object.entity, object.brain.position(now)))
            .collect();
        let present = self.sessions_in(world);
        self.tell(&present, &messages);
        Ok(objects.len())
    }

    /// The store thread's mob timer ([`crate::world::mobs::TICK`]): every spawned mob thinks and
    /// the players of its world are told what it does, mobs' swings land, dead mobs go away, and
    /// hurt players heal (module docs). A mob's moves, states and swings must not be missed (a
    /// lost stop would leave it walking on in that client); the positions on the way may be.
    pub(crate) fn think(&mut self, now: Instant) {
        let worlds: Vec<WorldId> = self.objects.keys().copied().collect();
        for world in worlds {
            let Some(instance) = self.registry.instance(world) else {
                // Unloaded: nobody is there to be told, and the mobs end with it.
                self.objects.remove(&world);
                continue;
            };
            let players: Vec<(u64, [f32; 3])> = instance
                .players()
                .map(|(_, view)| {
                    let at = view.position;
                    (view.entity.0, [at.x, at.y, at.z])
                })
                .collect();
            let sessions = self.sessions_in(world);
            let mut frames = Vec::new();
            let mut hits = Vec::new();
            let objects = self.objects.entry(world).or_default();
            for object in objects.iter_mut() {
                for act in object.brain.think(now, &players) {
                    match act {
                        Act::Hit { target } => hits.push((object.entity, target)),
                        act => frames.push(act_frame(object.entity, act)),
                    }
                }
            }
            objects.retain(|object| match object.remove_at {
                Some(at) if at <= now => {
                    let position = object.brain.position(now);
                    frames.push((
                        vec![protocol::object_despawn(object.entity, position)],
                        Delivery::Reliable,
                    ));
                    false
                }
                _ => true,
            });
            if objects.is_empty() {
                self.objects.remove(&world);
            }
            for (frame, delivery) in frames {
                for &session in &sessions {
                    self.deliver_frame(session, frame.clone(), delivery);
                }
            }
            for (mob, target) in hits {
                self.mob_hits(&sessions, mob, target, now);
            }
        }
        self.regenerate(now);
    }

    /// The swing of the mob `mob` lands on the player entity `target` (module docs): to the player
    /// and the others of its world `SetHealthLocal`, `DamageReceived` and `CancelFishing` on the
    /// player, and to the player alone the mob's `OnDamageDealt` (OBSERVED forms and receivers,
    /// docs/research/s8-mob-attacks.md section 4).
    fn mob_hits(&mut self, sessions: &[SessionId], mob: u64, target: u64, now: Instant) {
        let Some((&hit, member)) = self
            .members
            .iter_mut()
            .find(|(session, member)| member.entity.0 == target && sessions.contains(session))
        else {
            return;
        };
        let Some(health) = member.health.as_mut() else {
            return;
        };
        let before = health.now;
        health.now = (health.now - health.max * MOB_HIT_SHARE).max(1.0);
        if health.regen_at <= now {
            health.regen_at = now + REGEN_PERIOD;
        }
        let after = health.now;
        let amount = (before - after).round() as i64;
        let shown = vec![
            protocol::set_health_local(target, after.round() as i64),
            protocol::damage_received(target, mob, protocol::HitKind::Other),
            protocol::cancel_fishing(target),
        ];
        for &session in sessions {
            if !self.shown_to(target, session) {
                continue;
            }
            let mut frame = shown.clone();
            if session == hit {
                frame.push(protocol::on_damage_dealt(mob, target, amount));
            }
            self.deliver_frame(session, frame, Delivery::Reliable);
        }
    }

    /// Hurt players heal by [`REGEN_SHARE`] every [`REGEN_PERIOD`] up to their maximum, and the
    /// players of their world see the health bar (OBSERVED cadence, s8-mob-attacks section 5).
    fn regenerate(&mut self, now: Instant) {
        let mut healed = Vec::new();
        for (session, member) in &mut self.members {
            let Some(health) = member.health.as_mut() else {
                continue;
            };
            if health.now >= health.max || health.regen_at > now {
                continue;
            }
            health.now = (health.now + health.max * REGEN_SHARE).min(health.max);
            health.regen_at = now + REGEN_PERIOD;
            healed.push((
                *session,
                member.entity.0,
                health.now,
                health.now >= health.max,
            ));
        }
        for (session, entity, health, full) in healed {
            let Some(world) = self.registry.world_of(session) else {
                continue;
            };
            let update = protocol::health_update(entity, health);
            // The step to full health ends the updates, so it must arrive.
            let delivery = if full {
                Delivery::Reliable
            } else {
                Delivery::Lossy
            };
            for to in self.sessions_in(world) {
                if self.shown_to(entity, to) {
                    self.deliver(to, update.clone(), delivery);
                }
            }
        }
    }

    /// A player's attack (module docs): the mobs of its world it hits lose health, chase the
    /// attacker, or die. Returns how many mobs it hit.
    pub(crate) fn strike(&mut self, session: SessionId, strike: Strike, now: Instant) -> usize {
        let Some(attacker) = self.members.get(&session).map(|member| member.entity.0) else {
            return 0;
        };
        let Some(world) = self.registry.world_of(session) else {
            return 0;
        };
        let Some(at) = self
            .registry
            .instance(world)
            .and_then(|instance| instance.player(session))
            .map(|view| [view.position.x, view.position.y, view.position.z])
        else {
            return 0;
        };
        let Some(objects) = self.objects.get(&world) else {
            return 0;
        };
        let alive = objects.iter().filter(|object| object.remove_at.is_none());
        let hit: Vec<usize> = match strike {
            Strike::Swing { yaw } => objects
                .iter()
                .enumerate()
                .filter(|(_, object)| object.remove_at.is_none())
                .filter(|(_, object)| swing_hits(at, yaw, object.brain.position(now)))
                .map(|(index, _)| index)
                .collect(),
            Strike::Ability => objects
                .iter()
                .enumerate()
                .filter(|(_, object)| object.remove_at.is_none())
                .filter(|(_, object)| {
                    let mob = object.brain.position(now);
                    mobs::distance(at, mob) <= ABILITY_REACH
                        && (mob[1] - at[1]).abs() <= SWING_HEIGHT + 1.0
                })
                .map(|(index, _)| index)
                .collect(),
            Strike::Shot { origin, direction } => {
                let [dx, dy, dz] = [origin[0] - at[0], origin[1] - at[1], origin[2] - at[2]];
                if (dx * dx + dy * dy + dz * dz).sqrt() > SHOT_ORIGIN_SLACK {
                    debug!(session = %session, "a shot from away from its shooter; refused");
                    return 0;
                }
                shot_hits(origin, direction, alive, now)
                    .and_then(|entity| objects.iter().position(|object| object.entity == entity))
                    .into_iter()
                    .collect()
            }
        };
        let (factor, kind) = match strike {
            Strike::Swing { .. } => (1.0, protocol::HitKind::Melee),
            Strike::Ability => (ABILITY_FACTOR, protocol::HitKind::Melee),
            Strike::Shot { .. } => (1.0, protocol::HitKind::Other),
        };
        let sessions = self.sessions_in(world);
        let mut frames: Vec<(Vec<RawMessage>, Vec<RawMessage>)> = Vec::new();
        for index in &hit {
            let critical = self.roll().is_multiple_of(CRITICAL_ONE_IN);
            let amount = PLAYER_DAMAGE * factor * if critical { 1.5 } else { 1.0 };
            let Some(object) = self.objects.get_mut(&world).and_then(|o| o.get_mut(*index)) else {
                continue;
            };
            let was_moving = object.brain.moving();
            let Some(hurt) = object.brain.hurt(amount, attacker, now) else {
                continue;
            };
            let mob = object.entity;
            let mut events = vec![
                protocol::set_health_local(mob, hurt.health.round() as i64),
                protocol::damage_received(mob, attacker, kind),
            ];
            let mut updates = Vec::new();
            if hurt.died {
                events.push(protocol::play_dying_effects(mob, object.brain.yaw()));
                if was_moving {
                    // It stops where it fell rather than slide on until its removal.
                    events.push(protocol::set_velocity(mob, [0.0; 3]));
                    updates.push(protocol::mob_position(
                        mob,
                        object.brain.position(now),
                        [0.0; 3],
                        object.brain.yaw(),
                    ));
                }
                updates.push(protocol::mob_state(mob, protocol::MobState::Dead));
                object.remove_at = Some(now + REMOVE_AFTER_DEATH);
            } else {
                if hurt.provoked {
                    updates.push(protocol::mob_state(
                        mob,
                        protocol::MobState::Chase { target: attacker },
                    ));
                }
                updates.push(protocol::health_update(mob, hurt.health));
            }
            let amount = amount.round() as i64;
            let mut own = events.clone();
            own.push(protocol::queue_combat_text(attacker, mob, amount, critical));
            own.push(protocol::on_damage_dealt(attacker, mob, amount));
            own.extend(updates.iter().cloned());
            events.extend(updates);
            frames.push((own, events));
        }
        for (own, others) in frames {
            for &to in &sessions {
                let frame = if to == session {
                    own.clone()
                } else {
                    others.clone()
                };
                self.deliver_frame(to, frame, Delivery::Reliable);
            }
        }
        hit.len()
    }

    /// A number for the dice (xorshift64).
    fn roll(&mut self) -> u64 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        x
    }

    /// The players of `world`.
    fn sessions_in(&self, world: WorldId) -> Vec<SessionId> {
        self.registry
            .instance(world)
            .map(|instance| instance.players().map(|(session, _)| session).collect())
            .unwrap_or_default()
    }

    /// Delivers `messages` to each of `sessions`, as messages the client must not miss.
    fn tell(&mut self, sessions: &[SessionId], messages: &[RawMessage]) {
        for &session in sessions {
            for message in messages {
                self.deliver(session, message.clone(), Delivery::Reliable);
            }
        }
    }

    // ----- persistence -----------------------------------------------------------------------

    /// The store thread's timer: writes the edits that are due.
    pub(crate) fn flush_due(&mut self, store: &mut Store, now: Instant) {
        if let Err(error) = self.registry.flush_due(store, now) {
            warn!(%error, "writing world edits failed; they stay pending");
        }
    }

    /// Writes everything unsaved (shutdown, and the `flush` operation).
    pub(crate) fn flush_all(&mut self, store: &mut Store) -> Result<FlushReport, WorldError> {
        let report = self.registry.flush_all(store);
        match &report {
            Ok(report) => debug!(
                chunks = report.chunks_written,
                cornerstones = report.cornerstones_saved,
                "world state written"
            ),
            Err(error) => error!(%error, "writing world state failed"),
        }
        report
    }

    // ----- admin -----------------------------------------------------------------------------

    /// `world.create`: creates the world (audited with the admin), then loads it.
    pub(crate) fn create_world(
        &mut self,
        store: &mut Store,
        actor: Actor,
        name: &str,
        kind: WorldKind,
        seed: Option<i64>,
    ) -> Result<HostedWorld, WorldError> {
        let world = self
            .registry
            .admin_create_world(store, actor, name, kind, seed)?;
        let spawn = match self.registry.load(store, world.id) {
            Ok(()) => self
                .registry
                .instance(world.id)
                .map(|instance| block_of(instance.spawn())),
            Err(error) => {
                error!(world = %world.id, %error, "the new world cannot be loaded");
                None
            }
        };
        Ok(HostedWorld { world, spawn })
    }

    /// `world.protect`: defines the area and enforces it at once on a loaded world.
    pub(crate) fn protect(
        &mut self,
        store: &mut Store,
        actor: Actor,
        world: WorldId,
        bounds: Aabb,
        label: Option<&str>,
    ) -> Result<AreaId, WorldError> {
        self.registry
            .admin_protect(store, actor, world, bounds, label)
    }

    /// `world.unprotect`: removes the area and lifts it at once on a loaded world.
    pub(crate) fn unprotect(
        &mut self,
        store: &mut Store,
        actor: Actor,
        area: AreaId,
    ) -> Result<ProtectedArea, WorldError> {
        self.registry.admin_unprotect(store, actor, area)
    }

    /// `world.reset`: discards every edit, the unsaved ones in memory included, so the next flush
    /// writes nothing back. Returns the number of edit cells the store discarded.
    pub(crate) fn reset(
        &mut self,
        store: &mut Store,
        actor: Actor,
        world: WorldId,
    ) -> Result<usize, WorldError> {
        let outcome = self.registry.admin_reset(store, actor, world)?;
        self.route(outcome.events, None);
        Ok(outcome.removed_chunks)
    }

    // ----- domain operations without a wire binding (S7b, S7c) -------------------------------

    /// A block edit by the player of `session` (module docs).
    pub(crate) fn edit_block(
        &mut self,
        session: SessionId,
        pos: BlockPos,
        block: Block,
    ) -> Result<EditApplied, WorldError> {
        let applied = self.registry.edit_block(session, pos, block)?;
        self.route(applied.events.clone(), None);
        Ok(applied)
    }

    /// Places the player's cornerstone with its anchor at `anchor`.
    pub(crate) fn place_cornerstone(
        &mut self,
        store: &mut Store,
        session: SessionId,
        anchor: BlockPos,
    ) -> Result<CornerstonePlacement, WorldError> {
        let placement = self.registry.place_cornerstone(store, session, anchor)?;
        self.route(placement.events.clone(), None);
        Ok(placement)
    }

    /// Saves the player's placed cornerstone; returns the revision.
    pub(crate) fn save_cornerstone(
        &mut self,
        store: &mut Store,
        session: SessionId,
    ) -> Result<u32, WorldError> {
        self.registry.save_cornerstone(store, session)
    }

    /// Picks the player's cornerstone up (saving it first if it changed).
    pub(crate) fn remove_cornerstone(
        &mut self,
        store: &mut Store,
        session: SessionId,
    ) -> Result<CornerstoneRemoval, WorldError> {
        let removal = self.registry.remove_cornerstone(store, session)?;
        self.route(removal.events.clone(), None);
        Ok(removal)
    }

    /// Where a world change would send the player (loading the target); nothing moves.
    pub(crate) fn request_world_change(
        &mut self,
        store: &mut Store,
        session: SessionId,
        target: &WorldTarget,
    ) -> Result<TransferDecision, WorldError> {
        self.registry.request_world_change(store, session, target)
    }

    /// The protected areas a loaded world enforces right now.
    pub(crate) fn live_areas(&self, world: WorldId) -> Option<Vec<Protection>> {
        self.registry
            .instance(world)
            .map(|instance| instance.protected_areas().to_vec())
    }

    /// The players of a loaded world.
    pub(crate) fn players(&self, world: WorldId) -> Vec<PlayerView> {
        self.registry
            .instance(world)
            .map(|instance| instance.players().map(|(_, view)| view).collect())
            .unwrap_or_default()
    }

    // ----- game actions (crate::world::actions) ---------------------------------------------

    /// Delivers the frames of an action of `from`'s player to the other players of its world
    /// within the interest radius of where trove-world last placed it (module docs), in order,
    /// each frame whole.
    pub(crate) fn relay(&mut self, from: SessionId, frames: Vec<(Vec<RawMessage>, Delivery)>) {
        let Some(world) = self.registry.world_of(from) else {
            trace!(session = %from, "relay from a player no longer in a world");
            return;
        };
        let Some(instance) = self.registry.instance(world) else {
            return;
        };
        let Some(origin) = instance.player(from).map(|view| view.position) else {
            return;
        };
        let radius = instance.config().interest_radius.map(f64::from);
        let from_entity = self.members.get(&from).map_or(0, |member| member.entity.0);
        let to: Vec<SessionId> = instance
            .players()
            .filter(|(session, view)| {
                *session != from
                    && radius.is_none_or(|radius| {
                        origin.distance_squared(view.position) <= radius * radius
                    })
            })
            .map(|(session, _)| session)
            .filter(|session| self.shown_to(from_entity, *session))
            .collect();
        for (frame, delivery) in frames {
            for &session in &to {
                self.deliver_frame(session, frame.clone(), delivery);
            }
        }
    }

    // ----- delivery --------------------------------------------------------------------------

    /// Encodes trove-world's events and delivers them: those for `newcomer` are returned, the
    /// others go to their players' outboxes.
    fn route(&mut self, events: Vec<Outgoing>, newcomer: Option<SessionId>) -> Vec<RawMessage> {
        let mut direct = Vec::new();
        for Outgoing { to, event } in events {
            if let Some(about) = event_subject(&event)
                && !self.shown_to(about, to)
            {
                continue;
            }
            let messages = self.encode(&event);
            if messages.is_empty() {
                trace!(
                    event = event_kind(&event),
                    "no wire form for this event yet"
                );
                continue;
            }
            if Some(to) == newcomer {
                direct.extend(messages);
            } else {
                for message in messages {
                    self.deliver(to, message, Delivery::Reliable);
                }
            }
        }
        direct
    }

    /// The wire messages of one event (module docs; movement is handled by [`WorldHost::tick`]).
    fn encode(&self, event: &WorldEvent) -> Vec<RawMessage> {
        match event {
            WorldEvent::PlayerSpawned(view) => vec![protocol::player_full_data(
                view.entity.0,
                view.position,
                self.classes.wire(view.class),
            )],
            WorldEvent::PlayerDespawned { entity } => vec![protocol::player_removed(entity.0)],
            WorldEvent::ClassChanged { entity, class } => match self.classes.wire(*class) {
                Some(wire) => vec![protocol::class_update(entity.0, wire)],
                None => {
                    debug!(class = %class, "the class has no wire number; its change is not sent");
                    Vec::new()
                }
            },
            _ => Vec::new(),
        }
    }

    /// Whether the player of `to` is told of the player entity `about`: always, unless `about` is
    /// a hidden puppet's, which only puppets are told of.
    fn shown_to(&self, about: u64, to: SessionId) -> bool {
        let hidden = self.members.values().any(|member| {
            member.entity.0 == about && member.seat == (Seat::Puppet { visible: false })
        });
        !hidden || self.is_puppet(to)
    }

    /// Whether `session` is a puppet's.
    fn is_puppet(&self, session: SessionId) -> bool {
        self.members
            .get(&session)
            .is_some_and(|member| matches!(member.seat, Seat::Puppet { .. }))
    }

    /// The players' maximum health, when they have health (module docs).
    pub(crate) fn player_health(&self) -> Option<f64> {
        self.player_health
    }

    fn deliver(&mut self, to: SessionId, message: RawMessage, delivery: Delivery) {
        self.deliver_frame(to, vec![message], delivery);
    }

    fn deliver_frame(&mut self, to: SessionId, frame: Vec<RawMessage>, delivery: Delivery) {
        let Some(member) = self.members.get_mut(&to) else {
            trace!(session = %to, "event for a player no longer in a world");
            return;
        };
        match member.outbox.push_frame(frame, delivery) {
            Pushed::Queued => {}
            Pushed::Dropped => {
                member.dropped += 1;
                if member.dropped.is_power_of_two() {
                    debug!(
                        account = %member.account,
                        dropped = member.dropped,
                        "outbox full; movement update or action relay dropped"
                    );
                }
            }
            Pushed::FellBehind => info!(
                account = %member.account,
                "the client fell too far behind (its outbox is full); its world connection closes"
            ),
            Pushed::Gone => trace!(session = %to, "outbox closed"),
        }
    }

    fn current_rotation(&self, session: SessionId) -> Option<Rotation> {
        let world = self.registry.world_of(session)?;
        Some(self.registry.instance(world)?.player(session)?.rotation)
    }
}

#[cfg(test)]
mod tests {
    use trove_codec::generated::p1_103_455 as wire;
    use trove_codec::typed::Message;
    use trove_store::Store;

    use super::*;
    use crate::world::content::spawns;
    use crate::world::tables;

    struct Fixture {
        store: Store,
        host: WorldHost,
        hub: WorldId,
        spawn: [f32; 3],
    }

    impl Fixture {
        fn new() -> Self {
            let mut store = Store::open_in_memory().unwrap();
            let content = tables::placeholder();
            let classes = ClassNumbering::observed(&content.classes);
            let (host, worlds) = WorldHost::start(&mut store, content, classes).unwrap();
            assert_eq!(worlds.len(), 1);
            let hub = worlds[0].world.id;
            let spawn = host.registry().instance(hub).unwrap().spawn();
            Self {
                store,
                host,
                hub,
                spawn: [spawn.x, spawn.y, spawn.z],
            }
        }

        fn account(&mut self, name: &str) -> AccountId {
            let admin = Actor::Admin { uid: 1, pid: 1 };
            let glyph = format!("test-glyph-{name}");
            self.store
                .accounts()
                .allow(admin, &glyph, Some(name))
                .unwrap()
                .id
        }

        fn join(
            &mut self,
            session: u64,
            account: AccountId,
            entity: u64,
        ) -> (OutboxReader, Vec<RawMessage>) {
            self.join_seat(session, account, entity, Seat::Client)
        }

        fn join_seat(
            &mut self,
            session: u64,
            account: AccountId,
            entity: u64,
            seat: Seat,
        ) -> (OutboxReader, Vec<RawMessage>) {
            let (outbox, reader) = outbox();
            let direct = self
                .host
                .join(
                    &mut self.store,
                    Join {
                        world: self.hub,
                        session: SessionId(session),
                        account,
                        entity: EntityId(entity),
                        outbox,
                        seat,
                    },
                )
                .unwrap();
            (reader, direct)
        }

        /// A `MovementUpdate` of `session`'s player to `at`, relative to the spawn.
        fn step(&mut self, session: u64, at: [f32; 3]) {
            let position = [
                self.spawn[0] + at[0],
                self.spawn[1] + at[1],
                self.spawn[2] + at[2],
            ];
            self.moved(session, position);
        }

        fn moved(&mut self, session: u64, position: [f32; 3]) {
            self.moved_at(session, position, update(position).velocity);
        }

        fn moved_at(&mut self, session: u64, position: [f32; 3], velocity: [f32; 3]) {
            let gate = TickGate::default();
            let update = MovementUpdate {
                velocity,
                ..update(position)
            };
            let tick = gate.tick(SessionId(session), &update).unwrap();
            self.host.tick(tick);
        }
    }

    fn update(position: [f32; 3]) -> MovementUpdate {
        MovementUpdate {
            position,
            velocity: [1.0, 0.0, -1.0],
            time: 100.0,
            interval: 0.2,
        }
    }

    fn drain(reader: &mut OutboxReader) -> Vec<RawMessage> {
        drain_frames(reader).into_iter().flatten().collect()
    }

    fn drain_frames(reader: &mut OutboxReader) -> Vec<Vec<RawMessage>> {
        let mut out = Vec::new();
        while let Ok(frame) = reader.rx.try_recv() {
            reader
                .queued_bytes
                .fetch_sub(frame_len(&frame), Ordering::AcqRel);
            out.push(frame);
        }
        out
    }

    #[test]
    fn players_arrive_move_within_the_interest_radius_and_leave() {
        let mut f = Fixture::new();
        let (alice, bob) = (f.account("Alice"), f.account("Bob"));
        let (mut to_alice, direct) = f.join(1, alice, 41);
        assert!(direct.is_empty(), "alone in the hub");
        let (mut to_bob, direct) = f.join(2, bob, 42);
        // Bob is shown Alice on the hub's spawn, as WORLD_PLAYER_FULL_DATA with her class: a fresh
        // account's, the adventurer, 9 on the wire.
        assert_eq!(direct.len(), 1);
        assert_eq!(
            protocol::parse_player_full_data(&direct[0]),
            Some(protocol::ShownPlayer {
                entity: 41,
                position: Some(f.spawn),
                class: Some(9),
            })
        );
        // Alice is told about Bob through her outbox.
        let told = drain(&mut to_alice);
        assert_eq!(told.len(), 1);
        assert_eq!(
            protocol::parse_player_full_data(&told[0]).unwrap().entity,
            42
        );

        // Bob moves within the radius: Alice gets his transform, with his velocity.
        f.step(2, [3.0, 0.0, -1.0]);
        let moved = drain(&mut to_alice);
        assert_eq!(moved.len(), 1);
        assert_eq!(moved[0].type_id, wire::WorldEntityUpdate::TYPE_ID);
        let (entity, at, velocity) = protocol::parse_transform_update(&moved[0]).unwrap();
        assert_eq!((entity, velocity), (42, Some([1.0, 0.0, -1.0])));
        assert_eq!(at, [f.spawn[0] + 3.0, f.spawn[1], f.spawn[2] - 1.0]);
        assert!(drain(&mut to_bob).is_empty(), "nothing back to the mover");

        // Bob walks far away: Alice gets the last update, then nothing.
        f.step(2, [190.0, 0.0, 0.0]);
        assert_eq!(drain(&mut to_alice).len(), 1);
        f.step(2, [191.0, 0.0, 0.0]);
        assert!(drain(&mut to_alice).is_empty(), "out of range");
        // Alice moves meanwhile; Bob, out of range, hears nothing.
        f.step(1, [1.0, 0.0, 1.0]);
        assert!(drain(&mut to_bob).is_empty());
        // Bob comes back: Alice sees him, and Bob catches up on where Alice stands.
        f.step(2, [2.0, 0.0, 2.0]);
        assert_eq!(
            protocol::parse_transform_update(&drain(&mut to_alice)[0])
                .unwrap()
                .0,
            42
        );
        let caught_up = drain(&mut to_bob);
        assert_eq!(
            protocol::parse_transform_update(&caught_up[0]),
            Some((41, [f.spawn[0] + 1.0, f.spawn[1], f.spawn[2] + 1.0], None))
        );

        // A position outside the world is refused and reaches no one.
        f.moved(1, [f32::NAN, 0.0, 0.0]);
        f.moved(1, [1e9, 0.0, 0.0]);
        assert!(drain(&mut to_bob).is_empty());

        // Bob leaves: Alice is told with WORLD_PLAYER_REMOVED.
        f.host.leave(&mut f.store, SessionId(2));
        let left = drain(&mut to_alice);
        assert_eq!(left.len(), 1);
        assert_eq!(protocol::parse_player_removed(&left[0]), Some(42));
    }

    #[test]
    fn a_velocity_that_is_not_plausible_is_not_passed_on() {
        let mut f = Fixture::new();
        let (alice, bob) = (f.account("Alice"), f.account("Bob"));
        let (mut to_alice, _) = f.join(1, alice, 41);
        let (_to_bob, _) = f.join(2, bob, 42);
        drain(&mut to_alice);
        // A valid position with a velocity that is not finite or too fast: Alice gets the
        // position alone.
        let spawn = f.spawn;
        let at = |step: f32| [spawn[0] + step, spawn[1], spawn[2]];
        let bad = [
            [f32::NAN, 0.0, 0.0],
            [0.0, f32::INFINITY, 0.0],
            [-1e38, 0.0, 0.0],
            [MAX_SPEED, 1.0, 0.0],
        ];
        for (step, velocity) in bad.into_iter().enumerate() {
            f.moved_at(2, at(step as f32 + 1.0), velocity);
            let moved = drain(&mut to_alice);
            assert_eq!(moved.len(), 1, "{velocity:?}");
            let (entity, _, sent) = protocol::parse_transform_update(&moved[0]).unwrap();
            assert_eq!((entity, sent), (42, None), "{velocity:?}");
        }
        // A fall as fast as S1's goes along.
        f.moved_at(2, at(9.0), [0.0, -24.5, 0.0]);
        let moved = drain(&mut to_alice);
        assert_eq!(
            protocol::parse_transform_update(&moved[0]).unwrap().2,
            Some([0.0, -24.5, 0.0])
        );
    }

    #[test]
    fn class_switches_are_stored_and_told_as_entity_updates() {
        let mut f = Fixture::new();
        let (alice, bob) = (f.account("Alice"), f.account("Bob"));
        let (_to_alice, _) = f.join(1, alice, 7);
        let (mut to_bob, _) = f.join(2, bob, 8);
        // Wire number 6 is the icemage (class enum). Bob learns of it through an update of Alice's
        // entity, never a SetClass.
        let switch = f.host.set_class(&mut f.store, SessionId(1), 6).unwrap();
        assert_eq!(switch.key, "icemage");
        assert!(switch.changed);
        let told = drain(&mut to_bob);
        assert_eq!(told.len(), 1);
        assert_eq!(protocol::parse_class_update(&told[0]), Some((7, 6)));
        let stored = f.store.profile().load(alice).unwrap().meta.unwrap().value;
        assert_eq!(stored.active_class_id, Some(switch.class.0));
        let again = f.host.set_class(&mut f.store, SessionId(1), 6).unwrap();
        assert!(!again.changed);
        assert!(
            drain(&mut to_bob).is_empty(),
            "nothing changed, nothing told"
        );
        // Numbers outside the class enum are refused.
        for number in [-1, 18, 20, i64::MAX] {
            assert!(matches!(
                f.host.set_class(&mut f.store, SessionId(1), number),
                Err(ClassRefusal::UnknownNumber(n)) if n == number
            ));
        }
        assert!(matches!(
            f.host.set_class(&mut f.store, SessionId(9), 0),
            Err(ClassRefusal::NotInWorld)
        ));
        assert!(drain(&mut to_bob).is_empty());
    }

    #[test]
    fn a_full_outbox_drops_movement_and_closes_on_what_must_not_be_missed() {
        let (outbox, mut reader) = outbox();
        let tick = protocol::transform_update(1, [0.0; 3], Some([0.0; 3]));
        let mut queued = 0;
        while outbox.push(tick.clone(), Delivery::Lossy) == Pushed::Queued {
            queued += 1;
            assert!(queued <= OUTBOX_MESSAGES, "bounded in messages");
        }
        assert!(reader.queued_bytes() <= OUTBOX_BYTES, "bounded in bytes");
        assert!(!reader.fell_behind().is_cancelled(), "movement is lossy");
        assert_eq!(
            outbox.push(
                protocol::player_full_data(2, Position::new(0.0, 0.0, 0.0), None),
                Delivery::Reliable
            ),
            Pushed::FellBehind
        );
        assert!(reader.fell_behind().is_cancelled());
        // Taking messages out frees their bytes.
        let before = reader.queued_bytes();
        let taken = reader.rx.try_recv().unwrap();
        reader
            .queued_bytes
            .fetch_sub(frame_len(&taken), Ordering::AcqRel);
        assert_eq!(reader.queued_bytes(), before - frame_len(&taken));
        drop(reader);
        assert_eq!(outbox.push(tick, Delivery::Lossy), Pushed::Gone);
    }

    #[test]
    fn the_outbox_is_bounded_in_bytes_as_well() {
        // Today's updates are small enough for the message bound to come first; larger messages
        // (a block-edit form, say) meet the byte bound.
        let (outbox, reader) = outbox();
        let large = RawMessage {
            type_id: wire::WorldEntityUpdate::TYPE_ID,
            fields: vec![trove_codec::RawField::bytes(1, vec![0; 4096])],
        };
        let mut queued = 0;
        while outbox.push(large.clone(), Delivery::Lossy) == Pushed::Queued {
            queued += 1;
            assert!(queued <= OUTBOX_MESSAGES, "bounded in messages only");
        }
        assert_eq!(queued, OUTBOX_BYTES / large.encoded_len());
        assert!(reader.queued_bytes() <= OUTBOX_BYTES);
        assert_eq!(outbox.push(large, Delivery::Reliable), Pushed::FellBehind);
        assert!(reader.fell_behind().is_cancelled());
    }

    #[test]
    fn an_arrival_a_departure_or_a_class_change_that_does_not_fit_makes_the_player_fall_behind() {
        // Alice reads nothing; Bob's movement fills her outbox. Dropped movement alone does not
        // close her connection.
        let fill = |f: &mut Fixture, mover: u64| {
            for step in 0..OUTBOX_MESSAGES + 8 {
                let x = (step % 32) as f32;
                f.step(mover, [x, 0.0, 0.5]);
            }
        };

        // A newcomer's arrival that does not fit: Alice must not miss it.
        let mut f = Fixture::new();
        let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
        let (to_alice, _) = f.join(1, alice, 41);
        let (_to_bob, _) = f.join(2, bob, 42);
        fill(&mut f, 2);
        assert!(!to_alice.fell_behind().is_cancelled(), "movement is lossy");
        let (_to_carol, _) = f.join(3, carol, 43);
        assert!(to_alice.fell_behind().is_cancelled(), "an arrival");

        // A departure that does not fit: the same.
        let mut f = Fixture::new();
        let (alice, bob) = (f.account("Alice"), f.account("Bob"));
        let (to_alice, _) = f.join(1, alice, 41);
        let (_to_bob, _) = f.join(2, bob, 42);
        fill(&mut f, 2);
        assert!(!to_alice.fell_behind().is_cancelled(), "movement is lossy");
        f.host.leave(&mut f.store, SessionId(2));
        assert!(to_alice.fell_behind().is_cancelled(), "a departure");

        // A class change that does not fit: the same.
        let mut f = Fixture::new();
        let (alice, bob) = (f.account("Alice"), f.account("Bob"));
        let (to_alice, _) = f.join(1, alice, 41);
        let (_to_bob, _) = f.join(2, bob, 42);
        fill(&mut f, 2);
        f.host.set_class(&mut f.store, SessionId(2), 7).unwrap();
        assert!(to_alice.fell_behind().is_cancelled(), "a class change");
    }

    #[test]
    fn ticks_in_flight_are_bounded_per_session() {
        let gate = TickGate::default();
        let still = update([0.0; 3]);
        let held: Vec<Tick> = (0..TICKS_IN_FLIGHT)
            .map(|_| gate.tick(SessionId(1), &still).unwrap())
            .collect();
        assert!(gate.tick(SessionId(1), &still).is_none());
        drop(held);
        assert!(gate.tick(SessionId(1), &still).is_some());
    }

    /// One mob's ids: entity `entity`, its ability `entity + 1` (as the official server
    /// numbered them).
    fn ids(entity: u64) -> ObjectIds {
        ObjectIds {
            entity,
            abilities: vec![entity + 1],
        }
    }

    #[test]
    fn mobs_stand_on_block_centres_facing_the_player() {
        let (position, home, yaw) = object_place(Position::new(63.5, 85.0, 64.5), [3.0, 0.0, 0.0]);
        assert_eq!(position, [66.5, 85.0, 64.5]);
        assert_eq!(home, [66, 85, 64]);
        assert!((yaw + std::f32::consts::FRAC_PI_2).abs() < 1e-6, "{yaw}");
        // A player a hair below a whole height, off centre and at negative coordinates.
        let (position, home, _) =
            object_place(Position::new(-0.2, 40.9999, -7.9), [3.0, 0.0, -2.0]);
        assert_eq!(position, [2.5, 41.0, -9.5]);
        assert_eq!(home, [2, 41, -10]);
    }

    #[test]
    fn spawned_mobs_reach_the_world_and_later_arrivals_until_despawned() {
        let mut f = Fixture::new();
        let (alice, bob) = (f.account("Alice"), f.account("Bob"));
        let (carol, dave) = (f.account("Carol"), f.account("Dave"));
        let templates = spawns::testing::templates();
        let template = templates.get(protocol::FAE).unwrap();
        let tortoise = protocol::mob("tortoise").unwrap();
        // Nobody is in a world yet.
        assert_eq!(f.host.whereabouts(alice), None);
        assert_eq!(
            f.host
                .spawn_objects(alice, tortoise, &template, &[ids(100)]),
            Err(ObjectRefusal::NotInWorld)
        );
        assert_eq!(
            f.host.despawn_objects(alice),
            Err(ObjectRefusal::NotInWorld)
        );

        let (mut to_alice, _) = f.join(1, alice, 41);
        let (mut to_bob, _) = f.join(2, bob, 42);
        f.step(1, [1.0, 0.0, -1.0]);
        drain(&mut to_alice);
        drain(&mut to_bob);
        let at = [f.spawn[0] + 1.0, f.spawn[1], f.spawn[2] - 1.0];
        assert_eq!(
            f.host.whereabouts(alice),
            Some(Whereabouts {
                world: f.hub,
                name: "hub".to_owned(),
                position: Position::new(at[0], at[1], at[2]),
                players: 2,
                objects: 0,
            })
        );

        // Two tortoises beside Alice, from the fae's template, sent to both players as messages
        // they must not miss; the activations come only when asked for.
        let spawned = f
            .host
            .spawn_objects(alice, tortoise, &template, &[ids(100), ids(102)])
            .unwrap();
        assert_eq!(spawned.told, [SessionId(1), SessionId(2)]);
        let at = Position::new(at[0], at[1], at[2]);
        let expected: Vec<(u64, [f32; 3])> = [(100, OBJECT_OFFSETS[0]), (102, OBJECT_OFFSETS[1])]
            .into_iter()
            .map(|(entity, offset)| (entity, object_place(at, offset).0))
            .collect();
        assert_eq!(spawned.entities, expected);
        for reader in [&mut to_alice, &mut to_bob] {
            let shown: Vec<(u64, [f32; 3])> = drain(reader)
                .iter()
                .map(|message| {
                    let object = protocol::parse_object_spawn(message).unwrap();
                    assert_eq!(object.asset_path.as_deref(), Some("npc/tortoise_giant"));
                    (object.entity, object.position.unwrap())
                })
                .collect();
            assert_eq!(shown, expected);
        }
        // The override list is the template's with this mob's place and ids.
        let (position, home, yaw) = object_place(at, OBJECT_OFFSETS[0]);
        let rendered = template.render(&[101], position, home, yaw);
        let first = &f.host.objects[&f.hub][0];
        assert_eq!(
            first.spawn.field(1).unwrap().value.as_bytes().unwrap(),
            &rendered
        );
        assert_eq!(f.host.whereabouts(bob).unwrap().objects, 2);

        // The activations go to the players told, Bob gone meanwhile.
        f.host.leave(&mut f.store, SessionId(2));
        assert_eq!(
            f.host.activate_objects(f.hub, &[100, 102], &spawned.told),
            2
        );
        let activated: Vec<u64> = drain(&mut to_alice)
            .iter()
            .filter_map(|message| protocol::parse_object_activation(message).map(|(e, _)| e))
            .collect();
        assert_eq!(activated, [100, 102]);
        assert!(drain(&mut to_bob).is_empty());
        let (mut to_bob, _) = f.join(5, bob, 45);
        drain(&mut to_alice);

        // Carol enters later: the players present, then each mob's birth and activation.
        let (_to_carol, direct) = f.join(3, carol, 43);
        let kinds: Vec<u32> = direct.iter().map(|message| message.type_id).collect();
        let (full, spawn, update) = (
            wire::WorldPlayerFullData::TYPE_ID,
            wire::WorldSpawnEntity::TYPE_ID,
            wire::WorldEntityUpdate::TYPE_ID,
        );
        assert_eq!(kinds, [full, full, spawn, update, spawn, update]);
        assert_eq!(
            protocol::parse_object_activation(&direct[5]).unwrap().0,
            102
        );
        drain(&mut to_alice);
        drain(&mut to_bob);

        // Mobs outlive the admin's stay; despawning tells everyone, and the next arrival gets
        // none. A late activation of a despawned mob sends nothing.
        f.host.leave(&mut f.store, SessionId(1));
        drain(&mut to_bob);
        assert_eq!(f.host.despawn_objects(bob), Ok(2));
        let gone: Vec<u64> = drain(&mut to_bob)
            .iter()
            .map(|message| protocol::parse_object_despawn(message).unwrap())
            .collect();
        assert_eq!(gone, [100, 102]);
        assert_eq!(f.host.activate_objects(f.hub, &[100], &[SessionId(5)]), 0);
        assert_eq!(f.host.despawn_objects(bob), Ok(0));
        let (_to_dave, direct) = f.join(4, dave, 44);
        assert!(
            direct
                .iter()
                .all(|message| message.type_id == wire::WorldPlayerFullData::TYPE_ID)
        );
    }

    #[test]
    fn a_world_keeps_a_bounded_number_of_mobs() {
        let mut f = Fixture::new();
        let alice = f.account("Alice");
        let (mut to_alice, _) = f.join(1, alice, 41);
        let templates = spawns::testing::templates();
        let template = templates.get(protocol::SPIDER).unwrap();
        let spider = protocol::mob("spider").unwrap();
        // One spawn places at most one mob per offset.
        let many: Vec<ObjectIds> = (0..10).map(|n| ids(1000 + 2 * n)).collect();
        let spawned = f
            .host
            .spawn_objects(alice, spider, &template, &many)
            .unwrap();
        assert_eq!(spawned.entities.len(), OBJECT_OFFSETS.len());
        let mut next = 2000;
        while f.host.whereabouts(alice).unwrap().objects + OBJECT_OFFSETS.len()
            <= MAX_OBJECTS_PER_WORLD
        {
            let five: Vec<ObjectIds> = (0..5).map(|n| ids(next + 2 * n)).collect();
            f.host
                .spawn_objects(alice, spider, &template, &five)
                .unwrap();
            next += 10;
            drain(&mut to_alice);
        }
        let held = f.host.whereabouts(alice).unwrap().objects;
        assert!(held <= MAX_OBJECTS_PER_WORLD);
        let five: Vec<ObjectIds> = (0..5).map(|n| ids(next + 2 * n)).collect();
        assert_eq!(
            f.host.spawn_objects(alice, spider, &template, &five),
            Err(ObjectRefusal::Full { held })
        );
        assert_eq!(f.host.whereabouts(alice).unwrap().objects, held);
    }

    /// A frame's messages by name: net events by their event name, the others by type id.
    fn names(frame: &[RawMessage]) -> Vec<String> {
        frame
            .iter()
            .map(|message| match wire::WorldNetEvent::from_raw(message) {
                Ok(event) => event.event_name,
                Err(_) => format!("0x{:08X}", message.type_id),
            })
            .collect()
    }

    /// The `(actor, i64)` of a `SetHealthLocal`.
    fn set_health(message: &RawMessage) -> Option<(u64, i64)> {
        let event = wire::WorldNetEvent::from_raw(message).ok()?;
        (event.event_name == "SetHealthLocal").then_some(())?;
        let params = crate::world::net_event::parse_params(&event.params.bytes).ok()?;
        let [crate::world::net_event::Param::Int64(health)] = params[..] else {
            return None;
        };
        Some((event.entity_id, health))
    }

    /// A fae spawned beside Alice (session 1, entity 41) and where it stands.
    fn fae_beside(f: &mut Fixture, alice: AccountId) -> [f32; 3] {
        let templates = spawns::testing::templates();
        let template = templates.get(protocol::FAE).unwrap();
        let fae = protocol::mob("fae").unwrap();
        f.host
            .spawn_objects(alice, fae, &template, &[ids(100)])
            .unwrap();
        f.host.objects[&f.hub][0].born
    }

    #[test]
    fn swings_wear_a_mob_down_kill_it_and_it_goes_away() {
        let mut f = Fixture::new();
        let (alice, bob) = (f.account("Alice"), f.account("Bob"));
        let (mut to_alice, _) = f.join(1, alice, 41);
        let (mut to_bob, _) = f.join(2, bob, 42);
        let mob = fae_beside(&mut f, alice);
        // Alice steps west of it, within reach.
        f.moved(1, [mob[0] - 1.5, mob[1], mob[2]]);
        drain(&mut to_alice);
        drain(&mut to_bob);
        let now = Instant::now();
        let (east, west) = (std::f32::consts::FRAC_PI_2, -std::f32::consts::FRAC_PI_2);
        // Facing away it misses; a class ability hits at any angle; a shot along +x hits.
        assert_eq!(
            f.host
                .strike(SessionId(1), Strike::Swing { yaw: Some(west) }, now),
            0
        );
        assert!(drain(&mut to_alice).is_empty());
        let mut hits = 0;
        let mut damage = 0.0;
        loop {
            let strike = match hits {
                0 => Strike::Ability,
                1 => Strike::Shot {
                    origin: [mob[0] - 1.5, mob[1] + 1.5, mob[2]],
                    direction: [1.0, 0.0, 0.0],
                },
                _ => Strike::Swing { yaw: Some(east) },
            };
            assert_eq!(f.host.strike(SessionId(1), strike, now), 1);
            hits += 1;
            damage += match strike {
                Strike::Ability => PLAYER_DAMAGE * ABILITY_FACTOR,
                _ => PLAYER_DAMAGE,
            };
            let (own, seen) = (drain_frames(&mut to_alice), drain_frames(&mut to_bob));
            assert_eq!((own.len(), seen.len()), (1, 1));
            let (own, seen) = (names(&own[0]), names(&seen[0]));
            let died = own.contains(&"PlayDyingEffects".to_owned());
            let shown: &[&str] = if died {
                &["SetHealthLocal", "DamageReceived", "PlayDyingEffects"]
            } else {
                &["SetHealthLocal", "DamageReceived"]
            };
            // The attacker gets the numbers, the others only the mob's events; updates last.
            assert_eq!(&seen[..shown.len()], shown);
            assert_eq!(&own[..shown.len()], shown);
            assert_eq!(
                own[shown.len()..shown.len() + 2],
                ["QueueCombatText", "OnDamageDealt"]
            );
            assert_eq!(own.len(), seen.len() + 2);
            let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
            assert!(seen[shown.len()..].iter().all(|name| *name == update));
            if died {
                break;
            }
            assert!(hits < 10, "{damage} damage and still alive");
        }
        assert!(
            damage >= DEFAULT_MOB_HEALTH - PLAYER_DAMAGE * 1.5,
            "{damage}"
        );
        // A dead mob takes no more hits and goes away REMOVE_AFTER_DEATH after the blow.
        assert_eq!(f.host.strike(SessionId(1), Strike::Ability, now), 0);
        f.host.think(now + REMOVE_AFTER_DEATH / 2);
        assert!(drain(&mut to_alice).is_empty());
        f.host.think(now + REMOVE_AFTER_DEATH);
        for reader in [&mut to_alice, &mut to_bob] {
            let gone: Vec<u64> = drain(reader)
                .iter()
                .filter_map(protocol::parse_object_despawn)
                .collect();
            assert_eq!(gone, [100]);
        }
        assert_eq!(f.host.whereabouts(alice).unwrap().objects, 0);
    }

    #[test]
    fn a_mobs_hits_cost_a_player_health_that_comes_back() {
        let mut f = Fixture::new();
        f.host.set_player_health(Some(1000.0));
        let alice = f.account("Alice");
        let (mut to_alice, _) = f.join(1, alice, 41);
        let mob = fae_beside(&mut f, alice);
        f.moved(1, [mob[0] - 1.0, mob[1], mob[2]]);
        drain(&mut to_alice);
        // Three seconds next to it: it swings, and each hit costs 3 % of the maximum.
        let start = Instant::now();
        let mut now = start;
        let mut healths = Vec::new();
        while now < start + Duration::from_secs(3) {
            now += mobs::TICK;
            f.host.think(now);
            for frame in drain_frames(&mut to_alice) {
                let at = names(&frame);
                if let Some((41, health)) = frame.first().and_then(set_health) {
                    assert_eq!(
                        at,
                        [
                            "SetHealthLocal",
                            "DamageReceived",
                            "CancelFishing",
                            "OnDamageDealt"
                        ]
                    );
                    healths.push(health);
                }
            }
        }
        assert!(healths.len() >= 2, "{healths:?}");
        assert_eq!(healths[0], 970);
        assert!(healths.windows(2).all(|pair| pair[1] < pair[0]));
        // Far away, health comes back by 1 % every REGEN_PERIOD up to the maximum, then rests.
        f.moved(1, [mob[0] + 200.0, mob[1], mob[2]]);
        let mut regen = Vec::new();
        let until = now + REGEN_PERIOD * 20;
        while now < until {
            now += mobs::TICK;
            f.host.think(now);
            regen.extend(
                drain(&mut to_alice)
                    .iter()
                    .filter_map(protocol::parse_health_update)
                    .filter(|(entity, _)| *entity == 41)
                    .map(|(_, health)| health),
            );
        }
        assert!(regen.windows(2).all(|pair| pair[1] > pair[0]), "{regen:?}");
        assert_eq!(regen.last(), Some(&1000.0));
        assert!(regen.len() <= 10);
    }

    #[test]
    fn a_hidden_puppet_is_shown_to_puppets_only() {
        let mut f = Fixture::new();
        f.host.set_player_health(Some(1000.0));
        let (alice, robot, shown) = (f.account("Alice"), f.account("Robot"), f.account("Shown"));
        let (mut to_alice, _) = f.join(1, alice, 41);
        // The hidden puppet sees Alice; Alice is told nothing of it, not even its arrival.
        let (mut to_robot, direct) = f.join_seat(2, robot, 42, Seat::Puppet { visible: false });
        let kinds: Vec<u32> = direct.iter().map(|message| message.type_id).collect();
        assert_eq!(kinds, [wire::WorldPlayerFullData::TYPE_ID]);
        assert!(drain(&mut to_alice).is_empty());
        // A visible puppet is shown to both, and is told of the hidden one.
        let (mut to_shown, direct) = f.join_seat(3, shown, 43, Seat::Puppet { visible: true });
        assert_eq!(direct.len(), 2, "Alice and the hidden puppet");
        assert_eq!(drain(&mut to_alice).len(), 1);
        assert_eq!(drain(&mut to_robot).len(), 1);
        // Its moves, relays and the hits it takes stay hidden too.
        f.step(2, [1.0, 0.0, 0.0]);
        f.host.relay(
            SessionId(2),
            vec![(vec![protocol::rotation_local(42, 1.0)], Delivery::Lossy)],
        );
        assert!(drain(&mut to_alice).is_empty());
        assert_eq!(drain(&mut to_shown).len(), 2);
        let mob = fae_beside(&mut f, robot);
        drain(&mut to_alice);
        drain(&mut to_shown);
        f.moved(1, [mob[0] + 60.0, mob[1], mob[2]]);
        f.moved(3, [mob[0] + 60.0, mob[1], mob[2] + 2.0]);
        f.moved(2, [mob[0] - 1.0, mob[1], mob[2]]);
        let start = Instant::now();
        let mut now = start;
        let mut robot_hit = false;
        while now < start + Duration::from_secs(2) {
            now += mobs::TICK;
            f.host.think(now);
            robot_hit |= drain(&mut to_robot)
                .iter()
                .filter_map(set_health)
                .any(|(entity, _)| entity == 42);
            assert!(
                !drain(&mut to_alice)
                    .iter()
                    .filter_map(set_health)
                    .any(|(e, _)| e == 42)
            );
            drain(&mut to_shown);
        }
        assert!(robot_hit, "the mob hit the puppet");
        // It leaves unseen.
        f.host.leave(&mut f.store, SessionId(2));
        assert!(
            drain(&mut to_alice)
                .iter()
                .all(|message| message.type_id != wire::WorldPlayerRemoved::TYPE_ID)
        );
        assert!(
            drain(&mut to_shown)
                .iter()
                .any(|message| message.type_id == wire::WorldPlayerRemoved::TYPE_ID)
        );
    }

    #[test]
    fn a_replaced_session_leaves_before_the_new_one_joins() {
        let mut f = Fixture::new();
        let alice = f.account("Alice");
        let (_old, _) = f.join(1, alice, 3);
        let (_new, _) = f.join(2, alice, 4);
        assert_eq!(f.host.session_of_account(alice), Some(SessionId(2)));
        assert_eq!(f.host.player_count(f.hub), 1);
        // The old connection's own leave comes later and changes nothing.
        f.host.leave(&mut f.store, SessionId(1));
        assert_eq!(f.host.player_count(f.hub), 1);
    }

    #[test]
    fn action_relays_reach_the_others_in_range_frame_by_frame() {
        let mut f = Fixture::new();
        let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
        let (mut to_alice, _) = f.join(1, alice, 41);
        let (mut to_bob, _) = f.join(2, bob, 42);
        let (mut to_carol, _) = f.join(3, carol, 43);
        drain(&mut to_alice);
        drain(&mut to_bob);
        // Carol walks out of Alice's range; Bob stays on the spawn.
        f.step(3, [190.0, 0.0, 0.0]);
        drain(&mut to_alice);
        drain(&mut to_bob);
        drain(&mut to_carol);

        let jump = protocol::jump_begin_relay(41, 7);
        let end = protocol::jump_end_relay(41, 7);
        f.host.relay(
            SessionId(1),
            vec![
                (jump.clone(), Delivery::Lossy),
                (vec![end.clone()], Delivery::Lossy),
            ],
        );
        // Bob gets both frames whole and in order; Alice herself and Carol, out of range, nothing.
        assert_eq!(drain_frames(&mut to_bob), [jump, vec![end]]);
        assert!(drain(&mut to_alice).is_empty());
        assert!(drain(&mut to_carol).is_empty());
        // A player no longer in a world relays nothing.
        f.host.leave(&mut f.store, SessionId(1));
        drain(&mut to_bob);
        f.host.relay(
            SessionId(1),
            vec![(vec![protocol::end_interaction(41)], Delivery::Reliable)],
        );
        assert!(drain(&mut to_bob).is_empty());
    }
}
