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
//! [`protocol::object_despawn`]. trove-world knows nothing of the mobs: troved sends nothing that
//! moves them, so they stand where they were born, and they do not survive a restart.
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
use std::time::Instant;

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

/// A player entering a world at its `WORLD_READY`.
pub(crate) struct Join {
    pub(crate) world: WorldId,
    pub(crate) session: SessionId,
    pub(crate) account: AccountId,
    /// The entity id handed out at the world login (unique across worlds).
    pub(crate) entity: EntityId,
    pub(crate) outbox: Outbox,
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

/// A mob an admin's `!spawn` placed, kept for the players who enter its world later.
#[derive(Debug, Clone)]
struct SpawnedObject {
    entity: u64,
    position: [f32; 3],
    spawn: RawMessage,
    activation: Option<RawMessage>,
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
}

/// trove-world's registry and troved's delivery around it (module docs).
pub(crate) struct WorldHost {
    registry: Registry,
    classes: ClassNumbering,
    members: HashMap<SessionId, Member>,
    /// Spawned mobs per world, in spawn order (module docs).
    objects: HashMap<WorldId, Vec<SpawnedObject>>,
}

/// The block a position stands in, as spawn coordinates (`[0, 0, 0]` for one outside the `i32`
/// range, which trove-world never lets a player reach).
fn block_of(position: Position) -> [i32; 3] {
    position.block().map_or([0, 0, 0], BlockPos::to_array)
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
        };
        Ok((host, worlds))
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
        self.members.insert(
            join.session,
            Member {
                account: join.account,
                entity: join.entity,
                outbox: join.outbox,
                dropped: 0,
            },
        );
        let mut direct = self.route(events, Some(join.session));
        for object in self.objects.get(&join.world).into_iter().flatten() {
            direct.push(object.spawn.clone());
            direct.extend(object.activation.clone());
        }
        Ok(direct)
    }

    /// Takes a player out of its world (its connection ended). Saves happen as trove-world does
    /// them on leave; a failed write stays pending for the next flush.
    pub(crate) fn leave(&mut self, store: &mut Store, session: SessionId) {
        let Some(member) = self.members.remove(&session) else {
            return;
        };
        match self.registry.leave(store, session) {
            Ok(departure) => {
                if let Err(error) = &departure.saved {
                    warn!(
                        account = %member.account,
                        %error,
                        "saving on leave failed; the next flush retries"
                    );
                }
                self.route(departure.events, None);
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
        let placed: Vec<SpawnedObject> = ids
            .iter()
            .zip(OBJECT_OFFSETS)
            .map(|(ids, offset)| {
                let (position, home, yaw) = object_place(at, offset);
                let overrides = template.render(&ids.abilities, position, home, yaw);
                SpawnedObject {
                    entity: ids.entity,
                    position,
                    spawn: protocol::object_spawn(ids.entity, mob.asset_path, overrides, position),
                    activation: template
                        .activation()
                        .map(|blob| protocol::object_activation(ids.entity, blob.to_vec())),
                }
            })
            .collect();
        let messages: Vec<RawMessage> = placed.iter().map(|o| o.spawn.clone()).collect();
        let told = self.sessions_in(world);
        self.tell(&told, &messages);
        let entities = placed
            .iter()
            .map(|object| (object.entity, object.position))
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
        let messages: Vec<RawMessage> = objects
            .iter()
            .map(|object| protocol::object_despawn(object.entity, object.position))
            .collect();
        let present = self.sessions_in(world);
        self.tell(&present, &messages);
        Ok(objects.len())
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
        let to: Vec<SessionId> = instance
            .players()
            .filter(|(session, view)| {
                *session != from
                    && radius.is_none_or(|radius| {
                        origin.distance_squared(view.position) <= radius * radius
                    })
            })
            .map(|(session, _)| session)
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
        // Wire number 6 is the icemage (S1). Bob learns of it through an update of Alice's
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
        // Numbers S1 did not show, and table positions, are refused.
        for number in [-1, 2, 20, i64::MAX] {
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
