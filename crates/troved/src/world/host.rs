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
//! A tick reaches trove-world when its fields read in the layout trove-client sends
//! ([`protocol::movement_position`], INFERRED): trove-world keeps the position, applies its
//! interest radius and names who should hear of it. Those players get the mover's own fields,
//! nested the way docs/flows.md section 4 describes; a player who comes into range gets the other
//! player's last fields (a catch-up). A tick in any other layout, which is what the real client may
//! send until S7b maps it, goes to every other player of the world unread, as troved did before it
//! hosted trove-world. Relayed fields are capped at [`protocol::MAX_RELAYED_MOVEMENT`] bytes by the
//! game connection, and a tick copies them out of the received frame ([`TickGate::tick`]), so
//! neither a tick in flight nor a player's last movement keeps a whole frame alive.
//!
//! # Events on the wire
//!
//! | trove-world event | Message | Source |
//! |---|---|---|
//! | `PlayerSpawned` | `WORLD_SPAWN_ENTITY`, then the player's class as a `SetClass` net event | spawn: PROVISIONAL (docs/flows.md); class: INFERRED |
//! | `ClassChanged` | `SetClass` net event naming the player ([`protocol::set_class_event`]) | INFERRED |
//! | `PlayerMoved` | the movement relay above | PROVISIONAL |
//! | `Joined` | nothing: the entry sends `WORLD_LOCAL_PLAYER_LOADED` | P1 |
//! | `PlayerDespawned` | nothing: the schema has no despawn message | gap (S7a) |
//! | `BlocksChanged`, `CornerstonePlaced`, `CornerstoneRemoved` | nothing yet | S7b, S7c |
//!
//! Block edits, cornerstones and world changes are reachable as domain operations
//! ([`WorldHost::edit_block`] and the methods next to it, exposed through
//! [`crate::world::ops::WorldOps`]) without a wire binding: their messages are unknown until S7b and
//! S7c (docs/flows.md section 7).

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use bytes::Bytes;
use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TrySendError;
use tokio_util::sync::CancellationToken;
use tracing::{debug, error, info, trace, warn};
use trove_codec::{RawField, RawMessage, RawValue};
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

/// Most messages one player's outbox holds.
pub(crate) const OUTBOX_MESSAGES: usize = 512;

/// Most bytes (encoded messages) one player's outbox holds. A relayed tick is under 100 bytes, so
/// this is several hundred ticks; ours, not a protocol value.
pub(crate) const OUTBOX_BYTES: usize = 64 * 1024;

/// Most movement ticks of one session waiting for the store thread; ours.
pub(crate) const TICKS_IN_FLIGHT: usize = 32;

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

/// The sending side of a player's outbox (held by the host).
#[derive(Clone)]
pub(crate) struct Outbox {
    tx: mpsc::Sender<RawMessage>,
    queued_bytes: Arc<AtomicUsize>,
    behind: CancellationToken,
}

/// The receiving side (held by the player's game connection).
pub(crate) struct OutboxReader {
    rx: mpsc::Receiver<RawMessage>,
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
    /// Queues `message` without waiting (module docs for what a full outbox does).
    pub(crate) fn push(&self, message: RawMessage, delivery: Delivery) -> Pushed {
        let len = message.encoded_len();
        // Reserve the bytes first, and give them back when the message does not go in.
        let before = self.queued_bytes.fetch_add(len, Ordering::AcqRel);
        let sent = if before.saturating_add(len) <= OUTBOX_BYTES {
            self.tx.try_send(message)
        } else {
            Err(TrySendError::Full(message))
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

impl OutboxReader {
    /// The next queued message; `None` once the host dropped its side.
    pub(crate) async fn recv(&mut self) -> Option<RawMessage> {
        let message = self.rx.recv().await?;
        self.queued_bytes
            .fetch_sub(message.encoded_len(), Ordering::AcqRel);
        Some(message)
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

/// Which movement message a tick came in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TickKind {
    /// `WORLD_POSITION_UPDATE`.
    Position,
    /// `WORLD_ROTATION_UPDATE`.
    Rotation,
}

/// One movement tick on its way to the host. Holding it holds one of its session's
/// [`TICKS_IN_FLIGHT`] slots.
pub(crate) struct Tick {
    session: SessionId,
    kind: TickKind,
    fields: Vec<RawField>,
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
    /// A tick for the host, or `None` when [`TICKS_IN_FLIGHT`] are already waiting.
    ///
    /// The fields are copied out of the frame they arrived in: a parsed field's bytes are a slice
    /// of the whole received frame (up to `limits.max_client_frame` once inflated), and a tick
    /// outlives that frame, in the store thread's queue and then as the player's last movement.
    pub(crate) fn tick(
        &self,
        session: SessionId,
        kind: TickKind,
        fields: Vec<RawField>,
    ) -> Option<Tick> {
        if self.0.fetch_add(1, Ordering::AcqRel) >= TICKS_IN_FLIGHT {
            self.0.fetch_sub(1, Ordering::AcqRel);
            return None;
        }
        Some(Tick {
            session,
            kind,
            fields: detached(fields),
            _slot: TickSlot(Arc::clone(&self.0)),
        })
    }
}

/// `fields` with every byte value in an allocation of its own (movement fields are at most
/// [`protocol::MAX_RELAYED_MOVEMENT`] bytes, so the copy is small).
fn detached(mut fields: Vec<RawField>) -> Vec<RawField> {
    for field in &mut fields {
        if let RawValue::Bytes(bytes) = &mut field.value {
            *bytes = Bytes::copy_from_slice(bytes);
        }
    }
    fields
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
    /// Players told about it (0 when the player already had that class).
    pub(crate) told: usize,
}

/// A player in a world, as the host tracks it.
struct Member {
    account: AccountId,
    entity: EntityId,
    outbox: Outbox,
    /// The fields of the last position and rotation ticks that reached trove-world, for players
    /// who come into range.
    last_position: Option<Vec<RawField>>,
    last_rotation: Option<Vec<RawField>>,
    /// Movement messages dropped because this player's outbox was full.
    dropped: u64,
}

/// trove-world's registry and troved's delivery around it (module docs).
pub(crate) struct WorldHost {
    registry: Registry,
    classes: ClassNumbering,
    members: HashMap<SessionId, Member>,
}

/// What a decoded tick tells trove-world.
enum Moved {
    Position(Position),
    Rotation(Rotation),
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
    /// there, with their classes), which its connection sends after `WORLD_LOCAL_PLAYER_LOADED`;
    /// the others are told through their outboxes.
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
                last_position: None,
                last_rotation: None,
                dropped: 0,
            },
        );
        Ok(self.route(events, Some(join.session)))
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
                "movement updates for this player were dropped because its outbox was full"
            );
        }
    }

    /// A movement tick (module docs).
    pub(crate) fn tick(&mut self, tick: Tick) {
        let Tick {
            session,
            kind,
            fields,
            _slot,
        } = tick;
        let Some(mover) = self.members.get(&session).map(|member| member.entity) else {
            return;
        };
        let relay = match kind {
            TickKind::Position => protocol::relay_position(mover.0, &fields),
            TickKind::Rotation => protocol::relay_rotation(mover.0, &fields),
        };
        let decoded = match kind {
            TickKind::Position => protocol::movement_position(&fields).map(Moved::Position),
            TickKind::Rotation => protocol::movement_rotation(&fields).map(Moved::Rotation),
        };
        let Some(decoded) = decoded else {
            // Not our layout: to everyone else in the world, unread.
            let others: Vec<SessionId> = self.others_in_world(session);
            for other in others {
                self.deliver(other, relay.clone(), Delivery::Lossy);
            }
            return;
        };
        let moved = match decoded {
            Moved::Position(position) => {
                let rotation = self.current_rotation(session).unwrap_or_default();
                self.registry.move_player(session, position, rotation)
            }
            Moved::Rotation(rotation) => self.registry.rotate_player(session, rotation),
        };
        let events = match moved {
            Ok(events) => events,
            Err(error) => {
                debug!(session = %session, %error, "movement refused by the world");
                return;
            }
        };
        if let Some(member) = self.members.get_mut(&session) {
            match kind {
                TickKind::Position => member.last_position = Some(fields),
                TickKind::Rotation => member.last_rotation = Some(fields),
            }
        }
        for Outgoing { to, event } in events {
            let WorldEvent::PlayerMoved { entity, .. } = event else {
                continue;
            };
            if entity == mover {
                self.deliver(to, relay.clone(), Delivery::Lossy);
            } else {
                for message in self.catch_up(entity) {
                    self.deliver(to, message, Delivery::Lossy);
                }
            }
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
        let told = events.len();
        self.route(events, None);
        let key = self
            .registry
            .content()
            .classes
            .get(class)
            .map(|entry| entry.key.clone())
            .unwrap_or_default();
        Ok(ClassSwitch { class, key, told })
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

    /// The wire messages of one event (module docs; movement is relayed by [`WorldHost::tick`]).
    fn encode(&self, event: &WorldEvent) -> Vec<RawMessage> {
        match event {
            WorldEvent::PlayerSpawned(view) => {
                let mut messages = vec![protocol::spawn_player(
                    view.entity.0,
                    block_of(view.position),
                )];
                messages.extend(self.class_message(view.entity, view.class));
                messages
            }
            WorldEvent::ClassChanged { entity, class } => {
                self.class_message(*entity, *class).into_iter().collect()
            }
            _ => Vec::new(),
        }
    }

    fn class_message(&self, entity: EntityId, class: ClassId) -> Option<RawMessage> {
        match self.classes.wire(class) {
            Some(wire) => Some(protocol::set_class_event(entity.0, wire)),
            None => {
                debug!(class = %class, "the class has no wire number; its change is not sent");
                None
            }
        }
    }

    fn deliver(&mut self, to: SessionId, message: RawMessage, delivery: Delivery) {
        let Some(member) = self.members.get_mut(&to) else {
            trace!(session = %to, "event for a player no longer in a world");
            return;
        };
        match member.outbox.push(message, delivery) {
            Pushed::Queued => {}
            Pushed::Dropped => {
                member.dropped += 1;
                if member.dropped.is_power_of_two() {
                    debug!(
                        account = %member.account,
                        dropped = member.dropped,
                        "outbox full; movement update dropped"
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

    fn others_in_world(&self, session: SessionId) -> Vec<SessionId> {
        let Some(world) = self.registry.world_of(session) else {
            return Vec::new();
        };
        self.registry
            .instance(world)
            .map(|instance| {
                instance
                    .players()
                    .map(|(other, _)| other)
                    .filter(|other| *other != session)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn current_rotation(&self, session: SessionId) -> Option<Rotation> {
        let world = self.registry.world_of(session)?;
        Some(self.registry.instance(world)?.player(session)?.rotation)
    }

    /// What a player coming into range gets about `entity`: its last relayed fields.
    fn catch_up(&self, entity: EntityId) -> Vec<RawMessage> {
        let Some(member) = self.members.values().find(|member| member.entity == entity) else {
            return Vec::new();
        };
        let mut messages = Vec::new();
        if let Some(fields) = &member.last_position {
            messages.push(protocol::relay_position(entity.0, fields));
        }
        if let Some(fields) = &member.last_rotation {
            messages.push(protocol::relay_rotation(entity.0, fields));
        }
        messages
    }
}

#[cfg(test)]
mod tests {
    use trove_codec::generated::p1_103_453 as wire;
    use trove_codec::typed::Message;
    use trove_store::Store;

    use super::*;
    use crate::world::net_event;
    use crate::world::tables;

    struct Fixture {
        store: Store,
        host: WorldHost,
        hub: WorldId,
    }

    impl Fixture {
        fn new() -> Self {
            let mut store = Store::open_in_memory().unwrap();
            let content = tables::placeholder();
            let classes = ClassNumbering::table_positions(&content.classes);
            let (host, worlds) = WorldHost::start(&mut store, content, classes).unwrap();
            assert_eq!(worlds.len(), 1);
            let hub = worlds[0].world.id;
            assert_eq!(worlds[0].spawn, Some([0, 32, 0]));
            Self { store, host, hub }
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

        fn tick(&mut self, session: u64, kind: TickKind, fields: Vec<RawField>) {
            let gate = TickGate::default();
            let tick = gate.tick(SessionId(session), kind, fields).unwrap();
            self.host.tick(tick);
        }
    }

    fn drain(reader: &mut OutboxReader) -> Vec<RawMessage> {
        let mut out = Vec::new();
        while let Ok(message) = reader.rx.try_recv() {
            reader
                .queued_bytes
                .fetch_sub(message.encoded_len(), Ordering::AcqRel);
            out.push(message);
        }
        out
    }

    fn position(entity: u64, at: [f32; 3]) -> Vec<RawField> {
        let mut bytes = Vec::new();
        for value in at {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        vec![RawField::uint(0, entity), RawField::bytes(1, bytes)]
    }

    #[test]
    fn joins_spawn_with_classes_and_moves_follow_the_interest_radius() {
        let mut f = Fixture::new();
        let (alice, bob) = (f.account("Alice"), f.account("Bob"));
        let (mut to_alice, direct) = f.join(1, alice, 41);
        assert!(direct.is_empty(), "alone in the hub");
        let (mut to_bob, direct) = f.join(2, bob, 42);
        // Bob is shown Alice: her spawn at the hub's spawn block, then her class.
        let types: Vec<u32> = direct.iter().map(|m| m.type_id).collect();
        assert_eq!(
            types,
            [
                wire::WorldSpawnEntity::TYPE_ID,
                wire::WorldNetEvent::TYPE_ID
            ]
        );
        assert_eq!(
            protocol::parse_spawn(&direct[0]),
            Some((41, protocol::PLAYER_ENTITY_TYPE.to_owned()))
        );
        let class = wire::WorldNetEvent::from_raw(&direct[1]).unwrap();
        assert_eq!(class.event_name, net_event::SET_CLASS);
        assert_eq!(class.entity_id, 41);
        let params = net_event::parse_params(&class.params.bytes).unwrap();
        assert_eq!(
            net_event::set_class_number(&params),
            Some(0),
            "the default class"
        );
        // Alice is told about Bob through her outbox.
        let told = drain(&mut to_alice);
        assert_eq!(told.len(), 2);
        assert_eq!(protocol::parse_spawn(&told[0]).unwrap().0, 42);

        // Bob moves within the radius: Alice gets his own fields, nested.
        let near = position(42, [3.5, 32.0, -1.0]);
        f.tick(2, TickKind::Position, near.clone());
        let relayed = drain(&mut to_alice);
        assert_eq!(relayed.len(), 1);
        assert_eq!(relayed[0].type_id, wire::WorldEntityPosition::TYPE_ID);
        assert_eq!(
            protocol::parse_relayed_movement(&relayed[0]),
            Some((42, near))
        );
        assert!(drain(&mut to_bob).is_empty(), "nothing back to the mover");

        // Bob walks far away: Alice gets the last update, then nothing.
        f.tick(2, TickKind::Position, position(42, [200.0, 32.0, 200.0]));
        assert_eq!(drain(&mut to_alice).len(), 1);
        f.tick(2, TickKind::Position, position(42, [201.0, 32.0, 200.0]));
        assert!(drain(&mut to_alice).is_empty(), "out of range");
        // Alice moves meanwhile; Bob, out of range, hears nothing.
        let alice_moved = position(41, [1.0, 32.0, 1.0]);
        f.tick(1, TickKind::Position, alice_moved.clone());
        assert!(drain(&mut to_bob).is_empty());
        // Bob comes back: Alice sees him, and Bob catches up on Alice's last position.
        let back = position(42, [2.0, 32.0, 2.0]);
        f.tick(2, TickKind::Position, back.clone());
        assert_eq!(
            protocol::parse_relayed_movement(&drain(&mut to_alice)[0]),
            Some((42, back))
        );
        let caught_up = drain(&mut to_bob);
        assert_eq!(
            protocol::parse_relayed_movement(&caught_up[0]),
            Some((41, alice_moved))
        );

        // A tick in another layout reaches everyone else in the world, unread.
        let other_layout = vec![RawField::int(0, -12), RawField::int(1, 70)];
        f.tick(1, TickKind::Rotation, other_layout.clone());
        assert_eq!(
            protocol::parse_relayed_movement(&drain(&mut to_bob)[0]),
            Some((41, other_layout))
        );
        // A position outside the world is refused and relayed to no one.
        f.tick(1, TickKind::Position, position(41, [f32::NAN, 0.0, 0.0]));
        f.tick(1, TickKind::Position, position(41, [1e9, 0.0, 0.0]));
        assert!(drain(&mut to_bob).is_empty());
    }

    #[test]
    fn class_switches_are_told_to_the_others_and_stored() {
        let mut f = Fixture::new();
        let (alice, bob) = (f.account("Alice"), f.account("Bob"));
        let (_to_alice, _) = f.join(1, alice, 7);
        let (mut to_bob, _) = f.join(2, bob, 8);
        let switch = f.host.set_class(&mut f.store, SessionId(1), 11).unwrap();
        assert_eq!(switch.key, "icemage");
        assert_eq!(switch.told, 1);
        let told = drain(&mut to_bob);
        let event = wire::WorldNetEvent::from_raw(&told[0]).unwrap();
        assert_eq!((event.entity_id, event.event_constant), (7, Some(10)));
        let params = net_event::parse_params(&event.params.bytes).unwrap();
        assert_eq!(net_event::set_class_number(&params), Some(11));
        // The actor travels as a wire-3 varint, the only form P1 reads (msg §3.2).
        assert_eq!(told[0].field(0).unwrap().wire, 3);
        let stored = f.store.profile().load(alice).unwrap().meta.unwrap().value;
        assert_eq!(stored.active_class_id, Some(11));
        // Out of range: refused, nothing told.
        for number in [-1, 20, i64::MAX] {
            assert!(matches!(
                f.host.set_class(&mut f.store, SessionId(1), number),
                Err(ClassRefusal::UnknownNumber(n)) if n == number
            ));
        }
        assert!(matches!(
            f.host.set_class(&mut f.store, SessionId(9), 1),
            Err(ClassRefusal::NotInWorld)
        ));
        assert!(drain(&mut to_bob).is_empty());
    }

    #[test]
    fn a_full_outbox_drops_movement_and_closes_on_what_must_not_be_missed() {
        let (outbox, mut reader) = outbox();
        let tick = protocol::relay_position(1, &[RawField::bytes(1, vec![0; 12])]);
        let mut queued = 0;
        while outbox.push(tick.clone(), Delivery::Lossy) == Pushed::Queued {
            queued += 1;
            assert!(queued <= OUTBOX_MESSAGES, "bounded in messages");
        }
        assert!(reader.queued_bytes() <= OUTBOX_BYTES, "bounded in bytes");
        assert!(!reader.fell_behind().is_cancelled(), "movement is lossy");
        assert_eq!(
            outbox.push(protocol::spawn_player(2, [0, 0, 0]), Delivery::Reliable),
            Pushed::FellBehind
        );
        assert!(reader.fell_behind().is_cancelled());
        // Taking messages out frees their bytes.
        let before = reader.queued_bytes();
        let taken = reader.rx.try_recv().unwrap();
        reader
            .queued_bytes
            .fetch_sub(taken.encoded_len(), Ordering::AcqRel);
        assert_eq!(reader.queued_bytes(), before - taken.encoded_len());
        drop(reader);
        assert_eq!(outbox.push(tick, Delivery::Lossy), Pushed::Gone);
    }

    #[test]
    fn the_outbox_is_bounded_in_bytes_as_well() {
        // Today's relays are small enough for the message bound to come first; larger messages
        // (a block-edit form, say) meet the byte bound.
        let (outbox, reader) = outbox();
        let large = RawMessage {
            type_id: wire::WorldEntityPosition::TYPE_ID,
            fields: vec![RawField::bytes(1, vec![0; 4096])],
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
    fn a_spawn_or_class_change_that_does_not_fit_makes_the_player_fall_behind() {
        let other_layout = vec![RawField::int(0, -12), RawField::int(1, 70)];
        // Alice reads nothing; Bob's unread ticks fill her outbox. Dropped movement alone does not
        // close her connection.
        let fill = |f: &mut Fixture, mover: u64| {
            for _ in 0..OUTBOX_MESSAGES + 8 {
                f.tick(mover, TickKind::Rotation, other_layout.clone());
            }
        };

        // A class change of Bob's that does not fit: Alice must not miss it.
        let mut f = Fixture::new();
        let (alice, bob) = (f.account("Alice"), f.account("Bob"));
        let (to_alice, _) = f.join(1, alice, 41);
        let (_to_bob, _) = f.join(2, bob, 42);
        fill(&mut f, 2);
        assert!(!to_alice.fell_behind().is_cancelled(), "movement is lossy");
        f.host.set_class(&mut f.store, SessionId(2), 5).unwrap();
        assert!(to_alice.fell_behind().is_cancelled(), "a class change");

        // A newcomer's spawn that does not fit: the same.
        let mut f = Fixture::new();
        let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
        let (to_alice, _) = f.join(1, alice, 41);
        let (_to_bob, _) = f.join(2, bob, 42);
        fill(&mut f, 2);
        assert!(!to_alice.fell_behind().is_cancelled(), "movement is lossy");
        let (_to_carol, _) = f.join(3, carol, 43);
        assert!(to_alice.fell_behind().is_cancelled(), "a spawn");
    }

    #[test]
    fn a_tick_keeps_nothing_of_the_frame_it_came_in() {
        // A parsed field's bytes are a slice of the whole received frame. The host keeps a tick's
        // fields (the player's last movement, for players who come into range), and that must not
        // keep the frame alive: here 64 KiB carried by a 25-byte position tick.
        let mut f = Fixture::new();
        let (alice, bob) = (f.account("Alice"), f.account("Bob"));
        let (_to_alice, _) = f.join(1, alice, 41);
        let (_to_bob, _) = f.join(2, bob, 42);
        let at = [1.5, 32.0, -2.0];
        let mut frame = RawMessage {
            type_id: wire::WorldPositionUpdate::TYPE_ID,
            fields: position(41, at),
        }
        .encode()
        .unwrap();
        frame.extend(
            RawMessage {
                type_id: wire::WorldPlayerFullData::TYPE_ID,
                fields: vec![RawField::bytes(1, vec![0x5a; 64 * 1024])],
            }
            .encode()
            .unwrap(),
        );
        let frame = bytes::Bytes::from(frame);
        let tick = trove_codec::split_messages(frame.clone())
            .next()
            .and_then(|split| split.message.ok())
            .unwrap();
        f.tick(1, TickKind::Position, tick.fields);
        let player = f.host.players(f.hub);
        let alice_view = player.iter().find(|view| view.entity == EntityId(41));
        assert_eq!(
            alice_view.map(|view| view.position),
            Some(Position::new(at[0], at[1], at[2])),
            "the tick reached the world"
        );
        assert!(
            frame.try_into_mut().is_ok(),
            "the host still holds a slice of the frame the tick came in"
        );
    }

    #[test]
    fn ticks_in_flight_are_bounded_per_session() {
        let gate = TickGate::default();
        let held: Vec<Tick> = (0..TICKS_IN_FLIGHT)
            .map(|_| {
                gate.tick(SessionId(1), TickKind::Position, Vec::new())
                    .unwrap()
            })
            .collect();
        assert!(
            gate.tick(SessionId(1), TickKind::Position, Vec::new())
                .is_none()
        );
        drop(held);
        assert!(
            gate.tick(SessionId(1), TickKind::Position, Vec::new())
                .is_some()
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
}
