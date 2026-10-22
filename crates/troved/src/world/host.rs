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
//! | `PlayerSpawned` | `WORLD_PLAYER_FULL_DATA` ([`protocol::player_full_data_of`]) with the entity the entry content gives the others of the player ([`crate::WorldEntryContent::others_entity`]: a built player's own entity without what only its owner gets, or the generic profile's others' view), for its name, class, position, facing, current health, the ability ids its own entity got and the local account id it carries; otherwise, and for a class without a wire number, troved's minimal entity, transform and active class ([`protocol::player_full_data`]) | OBSERVED message; the entity inside INFERRED |
//! | `PlayerDespawned` | `WORLD_PLAYER_REMOVED` 0x0AA401B5 ([`protocol::player_removed`]) | OBSERVED |
//! | `PlayerMoved` | `WORLD_ENTITY_UPDATE` with the transform component | OBSERVED |
//! | `ClassChanged` | `WORLD_ENTITY_UPDATE` ([`protocol::entity_update`]) with the components the entry content gives the others for the switch ([`crate::WorldEntryContent::class_change_components`]: a built player's class switch without what only its owner gets, or the generic profile's ability bar, the starter's, and class component), the abilities with the ids its own entity holds, in the order of the official update ([`class_switch_update`], [`CLASS_CHANGE_ORDER`]); otherwise the class component alone ([`protocol::class_update`]); never a `SetClass`. A switch and a class bought in the store go alike ([`WorldHost::switch_class`], [`WorldHost::purchase_class`]). For a built player's new class every entity its own entity embeds gets a fresh id from the counter, the class's abilities and weapon among them, and the switch reports the ids for the switcher's own update ([`ClassSwitch::ids`]). The switcher gets [`protocol::class_switch_reply`] and its own update from its connection (`crate::world::game`) | OBSERVED messages and order; the update's content INFERRED |
//! | `Joined` | nothing: the entry sends `WORLD_LOCAL_PLAYER_LOADED` | P1 |
//! | `BlocksChanged` | `MAPDATA_BLOCK_CHANGE` per chunk on the map-data connection ([`build::block_changes`]), the cells as the world holds them ([`WorldHost::cells_at`]) | OBSERVED message; the lists INFERRED (H-A) |
//! | `CornerstonePlaced`, `CornerstoneRemoved` | nothing yet | S7c |
//! | `ObjectPlaced` | the form-A `WORLD_SPAWN_ENTITY` of a placed object, its transform alone ([`protocol::placed_object_spawn`]), with an entity id from the shared counter ([`EntityIds`]), to the players who have its map column | OBSERVED form (one placement in S1); the prefab rule, docs/research/s9-map-columns.md section 14 |
//! | `ObjectRemoved` | `WORLD_ENTITY_POSITION` with the object's cell ([`protocol::object_despawn`]), and the cell as air on the map-data connection | OBSERVED form for mobs; INFERRED for objects (D5) |
//!
//! Cornerstones and world changes are reachable as domain operations
//! ([`WorldHost::place_cornerstone`] and the methods next to it, exposed through
//! [`crate::world::ops::WorldOps`]) without a wire binding: their messages are unknown until S7c
//! (docs/flows.md section 7).
//!
//! # Block edits
//!
//! A player's build requests ([`build::BuildRequest`], from its item RPCs) reach
//! [`WorldHost::build`]: a block placed or taken away is trove-world's edit, and every player of
//! the world gets the block change on its map-data connection, the editor too; a refused edit
//! (protected area, another's cornerstone, bounds, out of reach, a cell not free, an item that
//! places no block) sends the editor alone the cell as the world holds it. Damage and its
//! regrowth go to every player of the world ([`build::BlockWear`], from [`WorldHost::think`]).
//! Where the world shows its generated terrain, the cell sent is the entry's own map cell when the
//! hub has the entry's columns ([`MapStream`], with or without streaming), so a refused edit in the
//! captured hub puts back exactly what the client had. The captured map data holds none of the
//! world's stored edits, so a player entering gets them after it, nearest first, at most
//! [`build::MAX_ENTRY_EDITS`], and a column streamed later is followed by the edits inside it.
//! Block changes share map-data frames up to [`build::MAP_FRAME_BYTES`] ([`build::frames`]).
//!
//! # Placed objects
//!
//! A held item that places an object (`trove_world::ObjectCatalog`) reaches [`WorldHost::build`]
//! as [`BuildRequest::PlaceObject`]: trove-world places the object spawned from the prefab the item
//! names, through the guard, on a free cell within reach, and stores it at once; every player of
//! the world gets its spawn on the world connection, the placer too (OBSERVED: the official server
//! spawned the placed station for its placer). Each object gets an entity id from the shared
//! counter when it is first shown and keeps it while troved runs. Objects follow their map
//! column, as stored edits do: a player entering a world gets those in the columns its entry sent
//! right after the players present, and the others as their columns stream in (a client that
//! holds an object already ignores its spawn again); they survive a restart. When an object goes,
//! every player gets its cell as air too, for a client that drew the item's block there when it
//! placed it (the client's building tool writes the cell itself). Until capture D5 shows
//! the official pick-up, the block tool picks an object up on its cell, for its owner or an admin
//! (`admin.chat_accounts`; audited as the server naming the account), and an admin's `!pickup`
//! takes the nearest within reach ([`WorldHost::pickup`]). The inventory is neither debited on a
//! placement nor credited on a pick-up: the delta's form is unknown (D5).
//!
//! # Blueprint stamps
//!
//! An admin's `!stamp` ([`crate::chat`]) reaches [`WorldHost::stamp`] with a decoded blueprint:
//! [`stamp::plan_stamp`] picks a block for each voxel and places the blueprint in front of the
//! admin, and trove-world's [`Registry::admin_stamp`] writes the blocks through its guard as
//! world edits, audited as the server with a note naming the account. The blueprint's entities
//! become placed objects of the server ([`stamp::plan_stamp`], [`Registry::admin_place_objects`]),
//! through the same guard. Every player of the world gets the changes as for an edit. The admin's
//! last stamp is kept in memory for `!unstamp`
//! ([`WorldHost::unstamp`], [`Registry::admin_unstamp`]), which puts back what each block held
//! where nobody changed it since: the entry's own map cell where the terrain shows again, and
//! removes the stamp's objects still there.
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
//!
//! # Map streaming
//!
//! With [`MapStream`] given at [`WorldHost::start`], the hub's terrain is the entry's map columns
//! and a flat column beyond them ([`crate::world::columns`]). With its streaming settings too, the
//! hub's bounds are [`columns::HUB_STREAM_BOUNDS`], and each client in the hub has a
//! [`ColumnView`]: the columns it
//! was sent, the entry's from the start. After every movement tick ([`WorldHost::stream_columns`];
//! the real client ticks at about 5 Hz, moving or not, so the first comes right after the entry),
//! the columns within the streaming radius of the player's column
//! that it has not been sent go to its map-data outbox, nearest first, at most
//! [`columns::COLUMNS_PER_FRAME`] per tick, each `WORLD_MAP_DATA` in a frame of its own (as the
//! entry's columns go), as messages it must not miss. A tick sends none while the outbox holds more
//! than [`MAP_STREAM_LOW_WATER_BYTES`] or has fewer than [`MAP_STREAM_LOW_WATER_FRAMES`] frames
//! free, so streaming never fills it. With unloading on, a column past the radius plus
//! [`columns::UNLOAD_MARGIN`] gets `MAPDATA_COLUMN_NOTICE` ([`protocol::column_unload`]) and is
//! forgotten, so it is sent again when the player comes back (the entry's own columns as
//! captured, their owner included).
//!
//! # The protection switch
//!
//! Each world has a protection switch (the store's `worlds.protection`, on by default;
//! [`WorldHost::set_protection`], `trovectl world protection`, `!protection`). For the hub with
//! columns of its own it picks the variant of every captured column troved sends
//! ([`columns::HubMap`]): protected, as captured with its owner, or open, which the client lets
//! every player mine. The map-data connection sends the entry's columns in the variant in force
//! and records which on the map-data outbox; streaming and the cells a refused edit puts back
//! follow it too. When the switch changes, every player of the hub gets every column it holds
//! again ([`WorldHost::resend_columns`]): at most [`columns::COLUMNS_PER_FRAME`] per movement
//! tick, nearest first, under the same low-water marks as streaming, each followed by the stored
//! edits and placed objects in it. A player whose entry went out in the other variant (the switch
//! came while it entered) gets its columns again at its join. In other worlds the switch is only
//! stored.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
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
    Block, BlockPos, COLUMN_EDGE, ClassId, CornerstonePlacement, CornerstoneRemoval, EditApplied,
    EntityId, FlatWorlds, FlushReport, ObjectId, ObjectView, Outgoing, PlayerSeed, PlayerView,
    Position, Protection, Registry, RegistryOptions, Rotation, SessionId, StampedCell,
    TransferDecision, WorldContent, WorldError, WorldEvent, WorldFactory, WorldSpec, WorldTarget,
    column_origin, provisional,
};

use trove_content::blueprint::Blueprint;
use trove_content::kiwi::Cell;
use trove_entity::UpdateBuilder;

use crate::protocol;
use crate::world::build::{self, BlockWear, BuildRequest};
use crate::world::classes::ClassNumbering;
use crate::world::columns::{self, HubColumns, HubMap, MapStreamSettings};
use crate::world::content::spawns::SpawnTemplate;
use crate::world::content::{OwnIds, PlayerProfile, WorldEntryContent};
use crate::world::mobs::{self, Act, Brain};
use crate::world::net_event::MovementUpdate;
use crate::world::stamp::{self, PlanError, QuarterTurn};

/// Most frames one player's outbox holds: messages, each in its own frame, except the few that
/// share one (a relayed jump's two events).
pub(crate) const OUTBOX_MESSAGES: usize = 512;

/// Most bytes (encoded messages) one player's outbox holds: 1 MiB. A transform update is under 64
/// bytes, a player's arrival with the generic profile 10 to 20 KB deflated and a class change with
/// its ability bar about as much again (the official ones were 10 to 40 KB, s1-gameplay-messages
/// section 4.3), so this holds a few dozen of those besides the movement; ours, not a protocol
/// value.
pub(crate) const OUTBOX_BYTES: usize = 1024 * 1024;

/// Most frames one player's map-data outbox holds ([`map_outbox`]); ours.
pub(crate) const MAP_OUTBOX_FRAMES: usize = 1024;

/// Most bytes one player's map-data outbox holds: a map column is 1.7 to 7.6 KB compressed
/// (OBSERVED), so this is a few hundred of them; ours.
pub(crate) const MAP_OUTBOX_BYTES: usize = 2 * 1024 * 1024;

/// Map streaming sends columns to a player only while its map-data outbox holds fewer bytes than
/// this (a quarter of [`MAP_OUTBOX_BYTES`]) ...
pub(crate) const MAP_STREAM_LOW_WATER_BYTES: usize = MAP_OUTBOX_BYTES / 4;

/// ... and has at least this many frames free (half of [`MAP_OUTBOX_FRAMES`]); ours. The rest
/// stays for block changes and the like.
pub(crate) const MAP_STREAM_LOW_WATER_FRAMES: usize = MAP_OUTBOX_FRAMES / 2;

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

/// Share of a player's maximum health one hit of another player takes in a PvP world, before
/// [`ABILITY_FACTOR`] and critical hits; ours (no PvP hit was captured; docs/showcase.md, D10).
pub(crate) const PVP_HIT_SHARE: f64 = 0.08;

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
    max_bytes: usize,
    behind: CancellationToken,
    entry: EntryVariant,
}

/// The receiving side (held by the player's game connection).
pub(crate) struct OutboxReader {
    rx: mpsc::Receiver<Vec<RawMessage>>,
    queued_bytes: Arc<AtomicUsize>,
    behind: CancellationToken,
    entry: EntryVariant,
}

/// For a map-data outbox: which variant of the hub's columns the entry's map data went out in,
/// once it went out (`crate::world::mapdata`, [`columns::HubMap`]): 0 not yet (or not the hub),
/// 1 protected, 2 open. The host reads it at the join, so that a switch during the player's
/// entry still reaches it.
#[derive(Clone, Default)]
struct EntryVariant(Arc<std::sync::atomic::AtomicU8>);

/// A new outbox of [`OUTBOX_MESSAGES`] messages and [`OUTBOX_BYTES`] bytes, for a player's world
/// connection.
pub(crate) fn outbox() -> (Outbox, OutboxReader) {
    outbox_with(OUTBOX_MESSAGES, OUTBOX_BYTES)
}

/// A new outbox of [`MAP_OUTBOX_FRAMES`] frames and [`MAP_OUTBOX_BYTES`] bytes, for a player's
/// map-data connection: what the world sends there after the entry's map data (block changes,
/// columns as the player moves).
pub(crate) fn map_outbox() -> (Outbox, OutboxReader) {
    outbox_with(MAP_OUTBOX_FRAMES, MAP_OUTBOX_BYTES)
}

fn outbox_with(frames: usize, max_bytes: usize) -> (Outbox, OutboxReader) {
    let (tx, rx) = mpsc::channel(frames);
    let queued_bytes = Arc::new(AtomicUsize::new(0));
    let behind = CancellationToken::new();
    let entry = EntryVariant::default();
    (
        Outbox {
            tx,
            queued_bytes: Arc::clone(&queued_bytes),
            max_bytes,
            behind: behind.clone(),
            entry: entry.clone(),
        },
        OutboxReader {
            rx,
            queued_bytes,
            behind,
            entry,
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
        let sent = if before.saturating_add(len) <= self.max_bytes {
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

    /// Whether at least `frames` frames are free and fewer than `bytes` bytes are queued.
    pub(crate) fn below(&self, frames: usize, bytes: usize) -> bool {
        self.tx.capacity() >= frames && self.queued_bytes.load(Ordering::Acquire) < bytes
    }

    /// For a map-data outbox: whether the entry's map data went out in the hub's open variant
    /// (`Some(true)`), the protected one, or not yet or not for the hub (`None`).
    pub(crate) fn entry_variant(&self) -> Option<bool> {
        match self.entry.0.load(Ordering::Acquire) {
            1 => Some(false),
            2 => Some(true),
            _ => None,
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

    /// For a map-data outbox: the entry's map data for the hub goes out in the open variant
    /// (`true`) or the protected one ([`Outbox::entry_variant`]).
    pub(crate) fn entry_sent(&self, open: bool) {
        self.entry.0.store(1 + u8::from(open), Ordering::Release);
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
    /// The map-data connection's outbox ([`map_outbox`]); `None` for a puppet.
    pub(crate) map: Option<Outbox>,
    pub(crate) seat: Seat,
    /// The ids of the entities its own entity embeds (the abilities of a generic profile, a built
    /// player's abilities, weapon and blocks), as its own entity got them: the others' entity of
    /// it names the same ([`crate::WorldEntryContent::others_entity`]) until a class switch gives
    /// a built player's new abilities fresh ones ([`ClassSwitch::ids`]). Empty for content whose
    /// own entity embeds none.
    pub(crate) embedded: Vec<u64>,
    /// The name the others' view shows instead of the account's display name (a puppet's
    /// `puppet.add` name); `None` for a client.
    pub(crate) shown_name: Option<String>,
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
    #[error("the product names a class that is not in the class table or has no class number")]
    UnknownKey,
    #[error(transparent)]
    World(#[from] WorldError),
}

/// A class switch that happened, or a class bought in the store and made active.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClassSwitch {
    pub(crate) class: ClassId,
    /// Its wire number ([`ClassNumbering`]).
    pub(crate) wire: i64,
    /// The class file stem (game vocabulary, safe to log).
    pub(crate) key: String,
    /// Whether the class changed (false when the player already had it).
    pub(crate) changed: bool,
    /// The ids of the player's own entity from the switch on: its entity id and those of the
    /// entities it embeds. The others' view of the switch names them ([`WorldHost::class_change`]),
    /// and so must the switcher's own update (`crate::world::game`). They are fresh from the
    /// counter when the class changed and the content's class switch rebuilds the player's
    /// abilities ([`crate::WorldEntryContent::builds_players`]); otherwise they are the ones the
    /// player had.
    pub(crate) ids: OwnIds,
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

/// Why `!pvp` or `!protection` did not answer or switch.
#[derive(Debug, thiserror::Error)]
pub(crate) enum SwitchRefusal {
    #[error("the player is not in a world")]
    NotInWorld,
    #[error("the switch could not be stored: {0}")]
    Store(StoreError),
}

/// The one counter of entity ids troved hands out (players, the entities their own entities
/// embed, mobs, placed objects), shared by the async side and the store thread: never 0, above
/// every id the entry content gives entities of its own, each handed out once.
#[derive(Debug, Clone)]
pub(crate) struct EntityIds(Arc<AtomicU64>);

impl EntityIds {
    /// Ids from `first` on (at least 1).
    pub(crate) fn new(first: u64) -> Self {
        Self(Arc::new(AtomicU64::new(first.max(1))))
    }

    /// The next id.
    pub(crate) fn next(&self) -> u64 {
        self.0.fetch_add(1, Ordering::Relaxed)
    }
}

/// Where a host's own entity ids start until troved gives it the shared counter
/// ([`WorldHost::set_entity_ids`]); far above the ids tests give players.
const OWN_ENTITY_IDS: u64 = 1 << 40;

/// An admin's last blueprint stamp, kept for `!unstamp` ([`WorldHost::stamp`]).
#[derive(Debug, Clone)]
struct LastStamp {
    world: WorldId,
    /// The blueprint's name as the admin gave it (it passed the chat command's name check).
    name: String,
    /// What each changed block held before.
    cells: Vec<StampedCell>,
    /// The objects it placed.
    objects: Vec<ObjectId>,
}

/// What a `!stamp` did ([`WorldHost::stamp`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stamped {
    /// Where the blueprint's model origin went.
    pub(crate) origin: [i32; 3],
    pub(crate) rotation: QuarterTurn,
    /// Blocks placed.
    pub(crate) changed: usize,
    /// Positions that held their block already.
    pub(crate) unchanged: usize,
    /// Blocks refused: protected, outside the world, or in a cornerstone.
    pub(crate) refused: usize,
    /// Anchor and marker voxels left out.
    pub(crate) skipped: usize,
    /// Voxels no block stands for.
    pub(crate) unmapped: usize,
    /// The blueprint's entities placed as objects.
    pub(crate) objects: usize,
    /// Its entities not placed: refused by the guard or on a taken cell, or naming no prefab.
    pub(crate) objects_left: usize,
    /// Players of the world who were sent the blocks, the admin included.
    pub(crate) players: usize,
}

/// What a `!unstamp` did ([`WorldHost::unstamp`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unstamped {
    /// The blueprint's name as the admin gave it.
    pub(crate) name: String,
    /// Blocks put back.
    pub(crate) restored: usize,
    /// Blocks changed since the stamp, left as they are.
    pub(crate) kept: usize,
    /// Earlier blocks the guard now refuses.
    pub(crate) refused: usize,
    /// The stamp's objects removed.
    pub(crate) objects: usize,
}

/// What a `!pickup` took ([`WorldHost::pickup`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PickedUp {
    /// The prefab the object was spawned from (the game's content path, safe to show).
    pub(crate) path: String,
    /// The cell it stood on.
    pub(crate) cell: [i32; 3],
}

/// Why `!pickup` took nothing.
#[derive(Debug, thiserror::Error)]
pub(crate) enum PickupRefusal {
    #[error("the player is not in a world")]
    NotInWorld,
    #[error("no placed object is within reach")]
    NothingNear,
    #[error("the world refused: {0}")]
    World(WorldError),
}

/// Why `!stamp` or `!unstamp` did nothing.
#[derive(Debug, thiserror::Error)]
pub(crate) enum StampRefusal {
    #[error("the player is not in a world")]
    NotInWorld,
    #[error("the blueprint has no blocks or objects to place")]
    Empty,
    #[error("the blueprint has {voxels} blocks to place, more than a stamp takes")]
    TooLarge { voxels: usize },
    #[error("the stamp would lie outside the coordinate range")]
    OutOfRange,
    #[error("there is no stamp to take back")]
    NothingToTakeBack,
    #[error("the world of the last stamp is not loaded")]
    NotLoaded,
    #[error("the world refused: {0}")]
    World(WorldError),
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
/// Another player as a target of an attack in a PvP world.
struct PlayerTarget {
    session: SessionId,
    entity: u64,
    position: [f32; 3],
}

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
    /// The yaw its last movement update carried (`f32` bits), so a turn goes out once.
    told_yaw: Option<u32>,
    /// Its map-data connection's outbox, `None` for a puppet.
    map: Option<Outbox>,
    /// The map columns it was sent, when columns are streamed to it (module docs).
    columns: Option<ColumnView>,
    /// The ids of the entities its own entity embeds ([`Join::embedded`]), renewed when a class
    /// switch rebuilds a built player's abilities ([`ClassSwitch::ids`]).
    embedded: Vec<u64>,
    /// The name the others see instead of the display name ([`Join::shown_name`]).
    shown_name: Option<String>,
    /// The map columns it holds that go to it again in the variant in force, after a protection
    /// switch ([`WorldHost::set_protection`]): the farthest first, so the nearest pops first.
    resend: Vec<(i32, i32)>,
}

/// The map columns one client was sent (module docs), by origin.
#[derive(Debug, Default)]
struct ColumnView {
    sent: HashSet<(i32, i32)>,
    /// The column the player stood in when every column it wants had been sent: nothing to do
    /// until it stands in another.
    settled: Option<(i32, i32)>,
}

/// The hub's map columns for [`WorldHost::start`] (module docs): the hub's terrain, the cells
/// block edits put back, and map streaming when it is on.
pub(crate) struct MapStream {
    /// The entry's columns and the flat one beyond.
    pub(crate) columns: Arc<HubColumns>,
    /// Radius and unloading; `None` streams nothing past the entry's columns.
    pub(crate) settings: Option<MapStreamSettings>,
}

/// Map streaming as the host runs it.
struct Streaming {
    hub: WorldId,
    columns: Arc<HubColumns>,
    /// [`columns::stream_offsets`] of the radius.
    offsets: Vec<(i32, i32)>,
    /// Columns farther than this, in blocks, are unloaded; `None` keeps them.
    unload: Option<u64>,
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
    /// The worlds where every player can damage every other ([`WorldHost::set_pvp`]).
    pvp: HashSet<WorldId>,
    /// The worlds whose official protection is off ([`WorldHost::set_protection`]).
    unprotected: HashSet<WorldId>,
    /// Map streaming, when on (module docs).
    stream: Option<Streaming>,
    /// The hub, its map columns and its protection switch, when the entry sends columns that
    /// decode: the cells block edits put back ([`build`]), the variant columns go out in.
    hub_map: Option<Arc<HubMap>>,
    /// The damaged blocks per world ([`build::BlockWear`]).
    wear: HashMap<WorldId, BlockWear>,
    /// The entry content: how the players see each other and each other's class switches
    /// ([`WorldHost::arrival`], [`WorldHost::class_change`]).
    content: Arc<dyn WorldEntryContent>,
    /// Each admin's last blueprint stamp, for `!unstamp`; in memory only ([`WorldHost::stamp`]).
    stamps: HashMap<AccountId, LastStamp>,
    /// Where entity ids come from ([`WorldHost::set_entity_ids`]).
    entity_ids: EntityIds,
    /// The entity id each placed object was shown with (module docs).
    object_entities: HashMap<ObjectId, u64>,
    /// The accounts that may take any placed object away (`admin.chat_accounts`).
    admins: HashSet<AccountId>,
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

/// The first of `targets` (entity, feet position) a shot from `origin` along `direction` hits
/// within [`SHOT_RANGE`], if any, and how far along the line: the line passes within
/// [`SHOT_RADIUS`] of the target's axis between its feet and [`MOB_HEIGHT`].
fn shot_hits(
    origin: [f32; 3],
    direction: [f32; 3],
    targets: impl Iterator<Item = (u64, [f32; 3])>,
) -> Option<(f32, u64)> {
    let [dx, dy, dz] = direction;
    let length = (dx * dx + dy * dy + dz * dz).sqrt();
    if !length.is_finite() || length < f32::EPSILON || origin.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let unit = [dx / length, dy / length, dz / length];
    let mut best: Option<(f32, u64)> = None;
    for (entity, mob) in targets {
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
            best = Some((t, entity));
        }
    }
    best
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
        WorldEvent::ObjectPlaced(_) => "object placed",
        WorldEvent::ObjectRemoved { .. } => "object removed",
        _ => "other",
    }
}

/// The components the official update of a class switch leads with, in its order: the ability bar
/// 0x194, the class inventory 0x1C0, the animation player 0x52, the model rig 0x50, the equipment
/// 0x84 and the class progression 0x14, to the switcher and to the others alike (OBSERVED,
/// docs/research/s1-gameplay-messages.md section 4.3).
const CLASS_CHANGE_ORDER: [u64; 6] = [0x194, 0x1c0, 0x52, 0x50, 0x84, 0x14];

/// `components` in the order of [`CLASS_CHANGE_ORDER`], those it does not name after them in the
/// order they came: in the official update they follow the leading ones, in an order nobody
/// recorded (INFERRED).
fn in_class_change_order(mut components: Vec<(u64, Vec<u8>)>) -> Vec<(u64, Vec<u8>)> {
    components.sort_by_key(|(wire, _)| {
        CLASS_CHANGE_ORDER
            .iter()
            .position(|leading| leading == wire)
            .unwrap_or(CLASS_CHANGE_ORDER.len())
    });
    components
}

/// `WORLD_ENTITY_UPDATE` of `entity` with the `(wire, body)` pairs of a class switch, framed in
/// the order of the official update ([`CLASS_CHANGE_ORDER`]): what the others get of a switch
/// ([`WorldHost::class_change`]), and the update a built player's own entity gets with it
/// (`crate::world::game`).
pub(crate) fn class_switch_update(entity: u64, components: Vec<(u64, Vec<u8>)>) -> RawMessage {
    let mut run = UpdateBuilder::new();
    for (component, body) in in_class_change_order(components) {
        run.push_raw(component, body);
    }
    protocol::entity_update(entity, &[run.bytes()])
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
    ///
    /// The worlds run with `world_content`'s blocks, objects and classes. Players see each other,
    /// and each other's class switches, as the entry content `content` gives them (module docs).
    /// Movement reaches the players within `interest_radius` blocks, or everyone in the world with
    /// `None`, as the official server replicates players at any distance (s1-gameplay-messages
    /// section 3.5). With `map`, the hub's terrain is the entry's columns', and with its settings
    /// they are streamed (module docs). With `starter_class` (the entry content's), classes are
    /// owned: a player owns the starter from its first join and switches only to classes it owns
    /// ([`RegistryOptions::starter_class`]).
    pub(crate) fn start(
        store: &mut Store,
        world_content: Arc<WorldContent>,
        content: Arc<dyn WorldEntryContent>,
        classes: ClassNumbering,
        interest_radius: Option<f32>,
        map: Option<MapStream>,
        starter_class: Option<ClassId>,
    ) -> Result<(Self, Vec<HostedWorld>), WorldError> {
        classes
            .check(&world_content.classes)
            .map_err(|error| WorldError::InvalidConfig(error.to_string()))?;
        let mut flat = FlatWorlds::new(&world_content.blocks)?;
        flat.hub.config.interest_radius = interest_radius;
        flat.adventure.config.interest_radius = interest_radius;
        let factory: Box<dyn WorldFactory> = match &map {
            None => Box::new(flat),
            Some(map) => {
                let terrain = map.columns.terrain(&world_content.blocks)?;
                if map.settings.is_some() {
                    let (min, max) = columns::HUB_STREAM_BOUNDS;
                    flat.hub.config.bounds = Aabb::from_corners(min, max);
                }
                Box::new(move |spec: &WorldSpec<'_>| {
                    let mut setup = flat.setup(spec)?;
                    if spec.kind == WorldKind::Hub {
                        setup.generator = Box::new(terrain.clone());
                    }
                    Ok(setup)
                })
            }
        };
        let options = RegistryOptions {
            server: Actor::server(),
            hub_name: hub_name(store)?,
            starter_class,
        };
        let mut registry = Registry::new(world_content, factory, options);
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
            pvp: worlds
                .iter()
                .filter(|hosted| hosted.world.pvp)
                .map(|hosted| hosted.world.id)
                .collect(),
            unprotected: worlds
                .iter()
                .filter(|hosted| !hosted.world.protection)
                .map(|hosted| hosted.world.id)
                .collect(),
            stream: map.as_ref().and_then(|map| {
                let settings = map.settings?;
                Some(Streaming {
                    hub,
                    columns: Arc::clone(&map.columns),
                    offsets: columns::stream_offsets(settings.radius),
                    unload: settings
                        .unload
                        .then(|| u64::from(settings.radius) + u64::from(columns::UNLOAD_MARGIN)),
                })
            }),
            hub_map: map.map(|map| {
                let protection = worlds
                    .iter()
                    .find(|hosted| hosted.world.id == hub)
                    .is_none_or(|hosted| hosted.world.protection);
                Arc::new(HubMap::new(hub, map.columns, protection))
            }),
            wear: HashMap::new(),
            content,
            stamps: HashMap::new(),
            entity_ids: EntityIds::new(OWN_ENTITY_IDS),
            object_entities: HashMap::new(),
            admins: HashSet::new(),
        };
        Ok((host, worlds))
    }

    /// Whether every player of `world` can damage every other.
    pub(crate) fn pvp(&self, world: WorldId) -> bool {
        self.pvp.contains(&world)
    }

    /// Turns PvP on or off for `world`: stored first (audited as `world.pvp` with `note`), then in
    /// force for the next hit. Returns whether it changed.
    pub(crate) fn set_pvp(
        &mut self,
        store: &mut Store,
        actor: Actor,
        world: WorldId,
        on: bool,
        note: Option<&str>,
    ) -> Result<bool, StoreError> {
        let changed = store.worlds().set_pvp(actor, world, on, note)?;
        if on {
            self.pvp.insert(world);
        } else {
            self.pvp.remove(&world);
        }
        Ok(changed)
    }

    /// `!pvp`: the PvP switch of `account`'s player's world, set to `on` when given, audited as the
    /// server with a note naming the account. Returns the world's name and its switch.
    pub(crate) fn pvp_command(
        &mut self,
        store: &mut Store,
        account: AccountId,
        on: Option<bool>,
    ) -> Result<(String, bool), SwitchRefusal> {
        let (world, _) = self.locate(account).ok_or(SwitchRefusal::NotInWorld)?;
        let name = self
            .registry
            .instance(world)
            .map(|instance| instance.world().name.clone())
            .ok_or(SwitchRefusal::NotInWorld)?;
        if let Some(on) = on {
            // The store's form for an account in the audit log.
            let note = format!("asked in chat by account:{}", account.0);
            self.set_pvp(store, Actor::server(), world, on, Some(&note))
                .map_err(SwitchRefusal::Store)?;
        }
        Ok((name, self.pvp(world)))
    }

    /// Whether the official protection of `world` holds.
    pub(crate) fn protection(&self, world: WorldId) -> bool {
        !self.unprotected.contains(&world)
    }

    /// The hub's columns and its protection switch, for the map-data connections; `None` when
    /// the hub has no columns of its own.
    pub(crate) fn hub_map(&self) -> Option<Arc<HubMap>> {
        self.hub_map.clone()
    }

    /// Turns the official protection of `world` on or off: stored first (audited as
    /// `world.protection` with `note`), then in force. For the hub, its columns go out in the
    /// variant the switch names from now on (module docs): the entry's map data of a player who
    /// enters later, the columns streamed, the cells a refused edit puts back. Every player of
    /// the hub gets every column it holds again, a few each movement tick
    /// ([`WorldHost::resend_columns`]), each followed by the stored edits and placed objects in
    /// it. Elsewhere only the stored switch changes: troved's generated terrain carries no
    /// protection. Returns whether it changed.
    pub(crate) fn set_protection(
        &mut self,
        store: &mut Store,
        actor: Actor,
        world: WorldId,
        on: bool,
        note: Option<&str>,
    ) -> Result<bool, StoreError> {
        let changed = store.worlds().set_protection(actor, world, on, note)?;
        let was_on = self.protection(world);
        if on {
            self.unprotected.remove(&world);
        } else {
            self.unprotected.insert(world);
        }
        let Some(hub_map) = self.hub_map.clone().filter(|map| map.hub() == world) else {
            return Ok(changed);
        };
        hub_map.set_open(!on);
        if was_on != on {
            let sessions = self.sessions_in(world);
            let mut players = 0;
            for &session in &sessions {
                if self.queue_resend(session) {
                    players += 1;
                    self.resend_columns(session);
                }
            }
            info!(
                world = %world,
                on,
                players,
                "the hub's protection switched; its players get their map columns again"
            );
        }
        Ok(changed)
    }

    /// `!protection`: the protection switch of `account`'s player's world, set to `on` when
    /// given, audited as the server with a note naming the account. Returns the world's name and
    /// its switch.
    pub(crate) fn protection_command(
        &mut self,
        store: &mut Store,
        account: AccountId,
        on: Option<bool>,
    ) -> Result<(String, bool), SwitchRefusal> {
        let (world, _) = self.locate(account).ok_or(SwitchRefusal::NotInWorld)?;
        let name = self
            .registry
            .instance(world)
            .map(|instance| instance.world().name.clone())
            .ok_or(SwitchRefusal::NotInWorld)?;
        if let Some(on) = on {
            let note = format!("asked in chat by account:{}", account.0);
            self.set_protection(store, Actor::server(), world, on, Some(&note))
                .map_err(SwitchRefusal::Store)?;
        }
        Ok((name, self.protection(world)))
    }

    /// Queues every map column the player of `session` holds to go to it again in the hub's
    /// variant in force, the nearest first: the columns streamed to it, the entry's among them,
    /// or without streaming the entry's. Returns whether anything was queued: not for a player
    /// outside the hub or without a map-data connection.
    fn queue_resend(&mut self, session: SessionId) -> bool {
        let Some(hub_map) = &self.hub_map else {
            return false;
        };
        let hub = hub_map.hub();
        if self.registry.world_of(session) != Some(hub) {
            return false;
        }
        let here = self
            .registry
            .instance(hub)
            .and_then(|instance| instance.player(session))
            .and_then(|view| view.position.block())
            .map_or((0, 0), |block| {
                let [x, z] = column_origin(block.x, block.z);
                (x, z)
            });
        let Some(member) = self.members.get_mut(&session) else {
            return false;
        };
        if member.map.is_none() {
            return false;
        }
        let mut held: Vec<(i32, i32)> = match &member.columns {
            Some(view) => view.sent.iter().copied().collect(),
            None => hub_map.columns().entry_origins().collect(),
        };
        held.sort_unstable_by_key(|&origin| {
            std::cmp::Reverse((columns::column_distance(origin, here), origin))
        });
        member.resend = held;
        true
    }

    /// Sends the player of `session` the next columns its protection switch queued
    /// ([`WorldHost::queue_resend`]) in the variant in force: at most
    /// [`columns::COLUMNS_PER_FRAME`], none while its map-data outbox is above the streaming
    /// low-water marks, each in a frame of its own and followed by the stored edits and the
    /// placed objects in it, as a streamed column is. A column unloaded since is left to
    /// streaming.
    fn resend_columns(&mut self, session: SessionId) {
        let Some(hub_map) = self.hub_map.clone() else {
            return;
        };
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        if member.resend.is_empty() {
            return;
        }
        let Some(map) = &member.map else {
            member.resend.clear();
            return;
        };
        if !map.below(MAP_STREAM_LOW_WATER_FRAMES, MAP_STREAM_LOW_WATER_BYTES) {
            return;
        }
        let open = hub_map.is_open();
        let mut frames = Vec::new();
        let mut origins = HashSet::new();
        while frames.len() < columns::COLUMNS_PER_FRAME {
            let Some(origin) = member.resend.pop() else {
                break;
            };
            if member
                .columns
                .as_ref()
                .is_some_and(|view| !view.sent.contains(&origin))
            {
                continue;
            }
            frames.push(hub_map.columns().column(origin, open));
            origins.insert(origin);
        }
        if frames.is_empty() {
            return;
        }
        trace!(
            session = %session,
            columns = frames.len(),
            left = member.resend.len(),
            open,
            "map columns sent again after a protection switch"
        );
        for message in frames {
            self.send_map(session, vec![message], Delivery::Reliable);
        }
        self.send_stored_edits(session, hub_map.hub(), Some(&origins));
        self.send_objects(session, hub_map.hub(), &origins);
    }

    /// Gives players `max` health from their entry on (module docs); `None` takes it away. A value
    /// that is not finite and positive counts as `None`.
    pub(crate) fn set_player_health(&mut self, max: Option<f64>) {
        self.player_health = max.filter(|max| max.is_finite() && *max > 0.0);
    }

    /// Draws the entity ids of placed objects from `ids`, the counter the players' and mobs' come
    /// from (module docs).
    pub(crate) fn set_entity_ids(&mut self, ids: EntityIds) {
        self.entity_ids = ids;
    }

    /// The accounts that may take any placed object away (`admin.chat_accounts`).
    pub(crate) fn set_admins(&mut self, admins: impl IntoIterator<Item = AccountId>) {
        self.admins = admins.into_iter().collect();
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
        // The entry's map data went out before the join: its columns count as sent.
        let columns = match &self.stream {
            Some(stream) if stream.hub == join.world && join.map.is_some() => Some(ColumnView {
                sent: stream.columns.entry_origins().collect(),
                settled: None,
            }),
            _ => None,
        };
        // It went out in the variant then in force: a protection switch since (while the player
        // was entering) sends its columns again.
        let stale_entry = self
            .hub_map
            .as_ref()
            .filter(|hub_map| hub_map.hub() == join.world)
            .zip(join.map.as_ref().and_then(Outbox::entry_variant))
            .is_some_and(|(hub_map, sent_open)| sent_open != hub_map.is_open());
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
                told_yaw: None,
                map: join.map,
                columns,
                embedded: join.embedded,
                shown_name: join.shown_name,
                resend: Vec::new(),
            },
        );
        if stale_entry && self.queue_resend(join.session) {
            debug!(
                session = %join.session,
                "the hub's protection switched while the player entered; its columns go again"
            );
            self.resend_columns(join.session);
        }
        let mut direct = self.route(events, Some(join.session));
        // The captured map data holds none of the world's edits: they follow it.
        if self
            .members
            .get(&join.session)
            .is_some_and(|member| member.map.is_some())
        {
            let origins = self
                .members
                .get(&join.session)
                .and_then(|member| member.columns.as_ref())
                .map(|view| view.sent.clone());
            self.send_stored_edits(join.session, join.world, origins.as_ref());
        }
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

    /// The player of `session` as its own entity shows it, once [`WorldHost::join`] took it in:
    /// the name trove-world gave it (the account's display name, from the accounts table), its
    /// class (stored in `profile_meta`, or the starter) and position, and the classes its account
    /// owns, as wire numbers. `None` when it is in no world or its class has no wire number.
    pub(crate) fn player_profile(
        &self,
        store: &mut Store,
        session: SessionId,
    ) -> Option<PlayerProfile> {
        let world = self.registry.world_of(session)?;
        let view = self.registry.instance(world)?.player(session)?;
        let active = self.classes.wire(view.class)?;
        let catalog = &self.registry.content().classes;
        let owned: Vec<i64> = match store.profile().owned_classes(view.account) {
            Ok(keys) => keys
                .iter()
                .filter_map(|key| catalog.by_key(key))
                .filter_map(|class| self.classes.wire(class.id))
                .collect(),
            Err(error) => {
                warn!(
                    account = %view.account,
                    %error,
                    "the owned classes could not be read; the own entity shows the active one only"
                );
                Vec::new()
            }
        };
        let at = view.position;
        Some(
            PlayerProfile::new(view.name.unwrap_or_default(), active, [at.x, at.y, at.z])
                .with_owned(owned),
        )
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
        // MovementUpdate carries no facing (s1-gameplay-messages section 3.1): the one
        // `SetInput` gave ([`WorldHost::face`]).
        let rotation = self.current_rotation(session).unwrap_or_default();
        let events = match self.registry.move_player(session, position, rotation) {
            Ok(events) => events,
            Err(error) => {
                debug!(session = %session, %error, "movement refused by the world");
                return;
            }
        };
        // A turn goes out with the next update, as S1's rotation-carrying updates did.
        let turned = self.members.get_mut(&session).is_some_and(|member| {
            member.told_yaw.replace(rotation.yaw.to_bits()) != Some(rotation.yaw.to_bits())
        });
        for Outgoing { to, event } in events {
            let WorldEvent::PlayerMoved {
                entity,
                position,
                rotation,
            } = event
            else {
                continue;
            };
            if !self.shown_to(entity.0, to) {
                continue;
            }
            let at = [position.x, position.y, position.z];
            let update = if entity == mover {
                protocol::transform_update(mover.0, at, velocity, turned.then_some(rotation.yaw))
            } else {
                // `to` just came into range of `entity`: where it stands and faces.
                protocol::transform_update(entity.0, at, None, Some(rotation.yaw))
            };
            self.deliver(to, update, Delivery::Lossy);
        }
        self.resend_columns(session);
        self.stream_columns(session);
    }

    /// Sends the player of `session` the map columns around it that it has not been sent, and
    /// unloads the far ones when unloading is on (module docs). Does nothing without streaming,
    /// outside the hub, or for a player without a map-data connection.
    pub(crate) fn stream_columns(&mut self, session: SessionId) {
        let Some(stream) = &self.stream else {
            return;
        };
        if self.registry.world_of(session) != Some(stream.hub) {
            return;
        }
        let open = self
            .hub_map
            .as_ref()
            .is_some_and(|hub_map| hub_map.is_open());
        let Some(instance) = self.registry.instance(stream.hub) else {
            return;
        };
        let Some(block) = instance
            .player(session)
            .and_then(|view| view.position.block())
        else {
            return;
        };
        let [hx, hz] = column_origin(block.x, block.z);
        let here = (hx, hz);
        let bounds = instance.config().bounds;
        let (min, max) = (bounds.min(), bounds.max());
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        let (Some(map), Some(view)) = (member.map.as_ref(), member.columns.as_mut()) else {
            return;
        };
        if view.settled == Some(here) {
            return;
        }
        let mut frames = Vec::new();
        if let Some(unload) = stream.unload {
            let mut far: Vec<(i32, i32)> = view
                .sent
                .iter()
                .copied()
                .filter(|&origin| columns::column_distance(origin, here) > unload)
                .collect();
            far.sort_unstable();
            for origin in far {
                view.sent.remove(&origin);
                frames.push(protocol::column_unload(origin.0, origin.1));
            }
        }
        let unloaded = frames.len();
        let mut streamed = HashSet::new();
        let mut left = !map.below(MAP_STREAM_LOW_WATER_FRAMES, MAP_STREAM_LOW_WATER_BYTES);
        if !left {
            let edge = COLUMN_EDGE;
            // Columns wholly outside the world's bounds stay unsent.
            let inside = |at: i32, low: i32, high: i32| {
                at <= high && at.checked_add(edge - 1).is_none_or(|end| end >= low)
            };
            for &(dx, dz) in &stream.offsets {
                let Some(origin) = dx
                    .checked_mul(edge)
                    .and_then(|dx| hx.checked_add(dx))
                    .zip(dz.checked_mul(edge).and_then(|dz| hz.checked_add(dz)))
                else {
                    continue;
                };
                if !inside(origin.0, min[0], max[0]) || !inside(origin.1, min[2], max[2]) {
                    continue;
                }
                if view.sent.contains(&origin) {
                    continue;
                }
                if frames.len() - unloaded == columns::COLUMNS_PER_FRAME {
                    left = true;
                    break;
                }
                view.sent.insert(origin);
                streamed.insert(origin);
                frames.push(stream.columns.column(origin, open));
            }
        }
        let hub = stream.hub;
        view.settled = (!left).then_some(here);
        if !frames.is_empty() {
            trace!(
                session = %session,
                columns = frames.len() - unloaded,
                unloaded,
                settled = !left,
                "map columns streamed"
            );
        }
        for message in frames {
            self.send_map(session, vec![message], Delivery::Reliable);
        }
        // A column streamed again (or for the first time) shows the edits made in it and the
        // objects placed in it.
        if !streamed.is_empty() {
            self.send_stored_edits(session, hub, Some(&streamed));
            self.send_objects(session, hub, &streamed);
        }
    }

    /// The spawns of the placed objects of `world` that stand in the columns `origins`, which the
    /// player of `session` was just sent (module docs). A client that holds an object already
    /// ignores its spawn (docs/research/protocol-map/entities.md section 8).
    fn send_objects(&mut self, session: SessionId, world: WorldId, origins: &HashSet<(i32, i32)>) {
        let Some(instance) = self.registry.instance(world) else {
            return;
        };
        let objects: Vec<ObjectView> = instance
            .objects()
            .filter(|object| {
                let [x, _, z] = object.cell.to_array();
                let [ox, oz] = column_origin(x, z);
                origins.contains(&(ox, oz))
            })
            .cloned()
            .collect();
        if objects.is_empty() {
            return;
        }
        debug!(session = %session, objects = objects.len(), "placed objects sent with their columns");
        for object in &objects {
            let spawn = self.object_spawn(object);
            self.deliver(session, spawn, Delivery::Reliable);
        }
    }

    /// Whether the player of `session` was sent the map column of `cell`: always when its columns
    /// are not streamed (module docs).
    fn has_column(&self, session: SessionId, cell: BlockPos) -> bool {
        let [x, _, z] = cell.to_array();
        let [ox, oz] = column_origin(x, z);
        self.members
            .get(&session)
            .and_then(|member| member.columns.as_ref())
            .is_none_or(|view| view.sent.contains(&(ox, oz)))
    }

    /// A player's facing from its `SetInput` ([`super::actions`]): kept by trove-world, so the
    /// player's next movement update and its arrival elsewhere carry it. The others already saw the
    /// turn as `SetRotationLocal`, so the events of the turn itself are not sent.
    pub(crate) fn face(&mut self, session: SessionId, yaw: f32) {
        if !yaw.is_finite() {
            return;
        }
        let pitch = self
            .current_rotation(session)
            .map_or(0.0, |rotation| rotation.pitch);
        if let Err(error) = self
            .registry
            .rotate_player(session, Rotation::new(yaw, pitch))
        {
            trace!(session = %session, %error, "facing not kept");
        }
    }

    /// Switches the player's class to the one wire number `wire` names (through
    /// [`ClassNumbering`]): trove-world stores it and the others are told as of every class change
    /// ([`WorldHost::class_change`]). The switch reports the ids the player's own entity has from
    /// now on ([`ClassSwitch::ids`]), for the switcher's own update (`crate::world::game`).
    pub(crate) fn switch_class(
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
        self.switch_to(store, session, class, wire)
    }

    /// A class bought in the store (docs/showcase.md P6): the class of file stem `key` is granted
    /// to the player of `session` and made active, the others told and the ids reported as for a
    /// switch ([`WorldHost::switch_class`]). `None` when the player owned the class already:
    /// nothing changes.
    pub(crate) fn purchase_class(
        &mut self,
        store: &mut Store,
        session: SessionId,
        key: &str,
    ) -> Result<Option<ClassSwitch>, ClassRefusal> {
        if !self.members.contains_key(&session) {
            return Err(ClassRefusal::NotInWorld);
        }
        let class = self
            .registry
            .content()
            .classes
            .by_key(key)
            .map(|entry| entry.id)
            .ok_or(ClassRefusal::UnknownKey)?;
        let wire = self.classes.wire(class).ok_or(ClassRefusal::UnknownKey)?;
        if !self.registry.grant_class(store, session, class)? {
            return Ok(None);
        }
        self.switch_to(store, session, class, wire).map(Some)
    }

    /// Makes `class` (wire number `wire`) the class of `session`'s player in trove-world and tells
    /// the others. When the class changes and the content's class switch rebuilds a built player's
    /// abilities and weapon, every entity its own entity embeds gets a fresh id from the counter
    /// first: the others' view of the switch, every later arrival and the switcher's own update
    /// then name the same new entities, and no client gets an id it holds for another entity. The
    /// other contents keep theirs, which their own entities and the others' view of them name (the
    /// generic profile's bar is the starter's in every class).
    fn switch_to(
        &mut self,
        store: &mut Store,
        session: SessionId,
        class: ClassId,
        wire: i64,
    ) -> Result<ClassSwitch, ClassRefusal> {
        let entity = self
            .members
            .get(&session)
            .map(|member| member.entity)
            .ok_or(ClassRefusal::NotInWorld)?;
        // trove-world tells nobody of a switch when the player is alone, so the class it had
        // tells whether this one is new.
        let before = self
            .registry
            .world_of(session)
            .and_then(|world| self.registry.instance(world)?.player(session))
            .map(|view| view.class);
        let events = self.registry.switch_class(store, session, class)?;
        let changed = before != Some(class);
        if changed && self.content.builds_players() {
            let ids = &self.entity_ids;
            let fresh: Vec<u64> = (0..self.content.embedded_entities())
                .map(|_| ids.next())
                .collect();
            if let Some(member) = self.members.get_mut(&session) {
                member.embedded = fresh;
            }
        }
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
            wire,
            key,
            changed,
            ids: self.own_ids(entity),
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
        self.regrow_blocks(now);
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
        let none = Vec::new();
        let objects = self.objects.get(&world).unwrap_or(&none);
        // In a PvP world, the other players the attacker sees are targets too.
        let players = if self.pvp(world) {
            self.player_targets(world, session)
        } else {
            Vec::new()
        };
        let mobs_where = |hits: &dyn Fn([f32; 3]) -> bool| -> Vec<usize> {
            objects
                .iter()
                .enumerate()
                .filter(|(_, object)| object.remove_at.is_none())
                .filter(|(_, object)| hits(object.brain.position(now)))
                .map(|(index, _)| index)
                .collect()
        };
        let players_where = |hits: &dyn Fn([f32; 3]) -> bool| -> Vec<SessionId> {
            players
                .iter()
                .filter(|target| hits(target.position))
                .map(|target| target.session)
                .collect()
        };
        let (hit, victims): (Vec<usize>, Vec<SessionId>) = match strike {
            Strike::Swing { yaw } => {
                let reaches = |target: [f32; 3]| swing_hits(at, yaw, target);
                (mobs_where(&reaches), players_where(&reaches))
            }
            Strike::Ability => {
                let reaches = |target: [f32; 3]| {
                    mobs::distance(at, target) <= ABILITY_REACH
                        && (target[1] - at[1]).abs() <= SWING_HEIGHT + 1.0
                };
                (mobs_where(&reaches), players_where(&reaches))
            }
            Strike::Shot { origin, direction } => {
                let [dx, dy, dz] = [origin[0] - at[0], origin[1] - at[1], origin[2] - at[2]];
                if (dx * dx + dy * dy + dz * dz).sqrt() > SHOT_ORIGIN_SLACK {
                    debug!(session = %session, "a shot from away from its shooter; refused");
                    return 0;
                }
                let mob = shot_hits(
                    origin,
                    direction,
                    objects
                        .iter()
                        .filter(|object| object.remove_at.is_none())
                        .map(|object| (object.entity, object.brain.position(now))),
                );
                let player = shot_hits(
                    origin,
                    direction,
                    players
                        .iter()
                        .map(|target| (target.entity, target.position)),
                );
                // A shot stops at the first target along its line.
                let mob_index = |entity: u64| -> Vec<usize> {
                    objects
                        .iter()
                        .position(|object| object.entity == entity)
                        .into_iter()
                        .collect()
                };
                let victim = |entity: u64| -> Vec<SessionId> {
                    players
                        .iter()
                        .filter(|target| target.entity == entity)
                        .map(|target| target.session)
                        .collect()
                };
                match (mob, player) {
                    (Some((to_mob, mob)), Some((to_player, _))) if to_mob <= to_player => {
                        (mob_index(mob), Vec::new())
                    }
                    (_, Some((_, player))) => (Vec::new(), victim(player)),
                    (Some((_, mob)), None) => (mob_index(mob), Vec::new()),
                    (None, None) => (Vec::new(), Vec::new()),
                }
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
        for &victim in &victims {
            self.hurt_player(world, session, attacker, victim, factor, kind, now);
        }
        hit.len() + victims.len()
    }

    /// The other players of `world` that `attacker` sees, as targets of its attack.
    fn player_targets(&self, world: WorldId, attacker: SessionId) -> Vec<PlayerTarget> {
        let Some(instance) = self.registry.instance(world) else {
            return Vec::new();
        };
        self.sessions_in(world)
            .into_iter()
            .filter(|&session| session != attacker)
            .filter_map(|session| {
                let entity = self.members.get(&session)?.entity.0;
                let view = instance.player(session)?;
                self.shown_to(entity, attacker).then_some(PlayerTarget {
                    session,
                    entity,
                    position: [view.position.x, view.position.y, view.position.z],
                })
            })
            .collect()
    }

    /// A player's hit on another player of a PvP world: the victim loses [`PVP_HIT_SHARE`] of
    /// its maximum health times `factor` (half again on a critical hit), and the players who see
    /// it get the forms of a mob's hit ([`WorldHost::mob_hits`]), the attacker its combat text as
    /// after hitting a mob. A hit that would take the victim to 0 is a knockout instead: its
    /// health shows 1, then comes back in full and the victim is sent to the spawn, until a capture
    /// shows how the official server kills a player (docs/showcase.md, D11).
    #[allow(clippy::too_many_arguments)]
    fn hurt_player(
        &mut self,
        world: WorldId,
        attacker_session: SessionId,
        attacker: u64,
        victim: SessionId,
        factor: f64,
        kind: protocol::HitKind,
        now: Instant,
    ) {
        let critical = self.roll().is_multiple_of(CRITICAL_ONE_IN);
        let Some(member) = self.members.get_mut(&victim) else {
            return;
        };
        let target = member.entity.0;
        let Some(health) = member.health.as_mut() else {
            // No maximum health known (no entry content gives one): nothing to take.
            return;
        };
        let share = PVP_HIT_SHARE * factor * if critical { 1.5 } else { 1.0 };
        let before = health.now;
        let knocked_out = before - health.max * share < 1.0;
        let after = if knocked_out {
            1.0
        } else {
            before - health.max * share
        };
        let amount = (before - after).round() as i64;
        let max = health.max;
        if knocked_out {
            health.now = max;
        } else {
            health.now = after;
            if health.regen_at <= now {
                health.regen_at = now + REGEN_PERIOD;
            }
        }
        let shown = vec![
            protocol::set_health_local(target, after.round() as i64),
            protocol::damage_received(target, attacker, kind),
            protocol::cancel_fishing(target),
        ];
        let spawn = self
            .registry
            .instance(world)
            .map(|instance| instance.spawn());
        for to in self.sessions_in(world) {
            if !self.shown_to(target, to) && to != attacker_session {
                continue;
            }
            let mut frame = shown.clone();
            if to == attacker_session {
                frame.push(protocol::queue_combat_text(
                    attacker, target, amount, critical,
                ));
                frame.push(protocol::on_damage_dealt(attacker, target, amount));
            }
            self.deliver_frame(to, frame, Delivery::Reliable);
            if knocked_out {
                let mut back = vec![protocol::health_update(target, max)];
                if to == victim {
                    back.push(protocol::set_health_local(target, max.round() as i64));
                    if let Some(spawn) = spawn {
                        back.push(protocol::teleport_to(target, [spawn.x, spawn.y, spawn.z]));
                    }
                }
                self.deliver_frame(to, back, Delivery::Reliable);
            }
        }
        if knocked_out {
            debug!(
                attacker = attacker,
                victim = target,
                "PvP knockout; the victim goes to the spawn"
            );
        }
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
    /// writes nothing back, and every placed object, which its players see go. Returns the number
    /// of edit cells and of objects the store discarded.
    pub(crate) fn reset(
        &mut self,
        store: &mut Store,
        actor: Actor,
        world: WorldId,
    ) -> Result<(usize, usize), WorldError> {
        let outcome = self.registry.admin_reset(store, actor, world)?;
        self.route(outcome.events, None);
        Ok((outcome.removed_chunks, outcome.removed_objects))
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

    // ----- block edits (crate::world::build) -------------------------------------------------

    /// A player's build request ([`build`]): a block placed or taken away goes through
    /// trove-world's edit (bounds, protected areas, cornerstones), and every player of the world
    /// with a map-data connection gets the block change, the editor included (OBSERVED: the
    /// change reaches the editor too); a refused or impossible one gives the editor alone the block
    /// back as the world holds it. Damage wears blocks down and is shown to every player of the
    /// world. Requests beyond [`build::BUILD_REACH`] of where trove-world has the player are
    /// refused the same way. A held object is placed, and the block tool picks a placed object up
    /// (module docs).
    pub(crate) fn build(
        &mut self,
        store: &mut Store,
        session: SessionId,
        request: BuildRequest,
        now: Instant,
    ) {
        let Some(world) = self.registry.world_of(session) else {
            return;
        };
        let Some(actor) = self.members.get(&session).map(|member| member.entity.0) else {
            return;
        };
        let Some(at) = self
            .registry
            .instance(world)
            .and_then(|instance| instance.player(session))
            .map(|view| [view.position.x, view.position.y, view.position.z])
        else {
            return;
        };
        trace!(session = %session, request = request.name(), "build request");
        match request {
            BuildRequest::Place { pos, item } => {
                let block = build::item_block(&self.registry.content().blocks, &item);
                let free = self
                    .registry
                    .instance(world)
                    .is_some_and(|instance| instance.block_at(build::block_pos(pos)).is_air());
                match block {
                    Some(block) if free && build::within_reach(at, pos) => {
                        self.edit(world, session, pos, Block::Palette(block));
                    }
                    _ => {
                        debug!(
                            session = %session,
                            places_a_block = block.is_some(),
                            free,
                            "block placement refused; the editor gets the cell back"
                        );
                        self.show_cells(&[session], world, &[pos]);
                    }
                }
            }
            BuildRequest::PlaceObject {
                pos,
                item,
                orientation,
            } => self.place_object(store, world, session, at, pos, &item, orientation),
            BuildRequest::Destroy { pos } => {
                if !build::within_break_reach(at, pos) {
                    debug!(session = %session, "block removal out of reach; the editor gets it back");
                    self.show_cells(&[session], world, &[pos]);
                } else if self.object_at(world, pos).is_some() {
                    self.break_object(store, world, session, pos);
                } else {
                    self.edit(world, session, pos, Block::Air);
                }
            }
            BuildRequest::Damage { positions } => {
                let (objects, blocks): (Vec<[i32; 3]>, Vec<[i32; 3]>) = positions
                    .into_iter()
                    .partition(|&pos| self.object_at(world, pos).is_some());
                self.damage_blocks(world, actor, at, &blocks, now);
                self.wear_objects(store, world, session, actor, at, &objects, now);
            }
        }
    }

    /// The placed object standing on `pos` in `world`.
    fn object_at(&self, world: WorldId, pos: [i32; 3]) -> Option<&ObjectView> {
        self.registry
            .instance(world)?
            .object_at(build::block_pos(pos))
    }

    /// A held item's object placed on `pos` ([`BuildRequest::PlaceObject`]): spawned from the prefab
    /// the item names, through trove-world's guard; every player of the world is shown it (route).
    /// A refused one gives the placer the cell back, as a refused block does. The inventory is not
    /// debited (module docs).
    #[allow(clippy::too_many_arguments)]
    fn place_object(
        &mut self,
        store: &mut Store,
        world: WorldId,
        session: SessionId,
        at: [f32; 3],
        pos: [i32; 3],
        item: &[u8],
        orientation: i64,
    ) {
        let spawn = std::str::from_utf8(item).ok().and_then(|item| {
            self.registry
                .content()
                .objects
                .item(item)
                .map(|object| object.spawn.clone())
        });
        let Some(spawn) = spawn else {
            debug!(session = %session, "the held item places no object; the placer gets the cell back");
            self.show_cells(&[session], world, &[pos]);
            return;
        };
        if !build::within_reach(at, pos) {
            debug!(session = %session, "object placement out of reach; the placer gets the cell back");
            self.show_cells(&[session], world, &[pos]);
            return;
        }
        let rotation = build::quarter_turns(orientation);
        match self
            .registry
            .place_object(store, session, &spawn, build::block_pos(pos), rotation)
        {
            Ok(placement) => {
                if let Some(wear) = self.wear.get_mut(&world) {
                    wear.forget(pos);
                }
                debug!(session = %session, object = %placement.object.id, "object placed");
                self.route(placement.events, None);
            }
            Err(error) => {
                match &error {
                    WorldError::EditRejected(rejection) => debug!(
                        session = %session,
                        reason = %rejection.reason,
                        "object placement refused; the placer gets the cell back"
                    ),
                    other => warn!(session = %session, error = %other, "object placement failed"),
                }
                self.show_cells(&[session], world, &[pos]);
            }
        }
    }

    /// Whether `account` may take `object` away: its owner, or an admin.
    fn may_take(&self, account: AccountId, object: &ObjectView) -> bool {
        object.owner == Some(account) || self.admins.contains(&account)
    }

    /// The block tool broke the placed object on `pos` (module docs): its owner takes it away
    /// (not audited); an admin takes anyone's, audited as the server naming the account. Anyone
    /// else's break leaves it. No inventory delta follows (D5).
    fn break_object(
        &mut self,
        store: &mut Store,
        world: WorldId,
        session: SessionId,
        pos: [i32; 3],
    ) {
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return;
        };
        let Some(object) = self.object_at(world, pos).cloned() else {
            return;
        };
        if let Some(wear) = self.wear.get_mut(&world) {
            wear.forget(pos);
        }
        if object.owner == Some(account) {
            match self
                .registry
                .remove_object(store, session, build::block_pos(pos))
            {
                Ok(removal) => {
                    debug!(session = %session, object = %object.id, "object picked up by its owner");
                    self.route(removal.events, None);
                    return;
                }
                Err(error) => {
                    debug!(session = %session, %error, "the owner's pick-up was refused");
                }
            }
        }
        if self.admins.contains(&account) {
            // The store's form for an account in the audit log.
            let note = format!("broken with the block tool by account:{}", account.0);
            match self.registry.admin_remove_objects(
                store,
                Actor::server(),
                world,
                &[object.id],
                Some(&note),
            ) {
                Ok(removed) => {
                    debug!(session = %session, object = %object.id, "object taken by an admin");
                    self.route(removed.events, None);
                }
                Err(error) => warn!(%error, "an admin's pick-up failed"),
            }
        } else {
            debug!(session = %session, "not the player's object; it stays");
        }
    }

    /// `DamageBlocks` on placed objects' cells: those the hitter may take wear down as a block
    /// does, shown to every player of the world, and go when worn out ([`build::BLOCK_MAX_HEALTH`]);
    /// others' are not touched.
    #[allow(clippy::too_many_arguments)]
    fn wear_objects(
        &mut self,
        store: &mut Store,
        world: WorldId,
        session: SessionId,
        actor: u64,
        at: [f32; 3],
        positions: &[[i32; 3]],
        now: Instant,
    ) {
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return;
        };
        let mut hits = Vec::new();
        let mut worn_out = Vec::new();
        for &pos in positions {
            let takes = self
                .object_at(world, pos)
                .is_some_and(|object| self.may_take(account, object));
            if !takes || !build::within_break_reach(at, pos) {
                continue;
            }
            let wear = self.wear.entry(world).or_default();
            let amount = wear.hit(pos, now);
            if wear.damage(pos) >= build::BLOCK_MAX_HEALTH {
                worn_out.push(pos);
            }
            if let Ok(amount) = i32::try_from(amount)
                && amount > 0
            {
                hits.push(protocol::block_damage(
                    pos,
                    amount,
                    Some((build::BLOCK_MAX_HEALTH, actor)),
                ));
            }
        }
        for session in self.sessions_in(world) {
            for hit in &hits {
                self.send_map(session, vec![hit.clone()], Delivery::Lossy);
            }
        }
        for pos in worn_out {
            self.break_object(store, world, session, pos);
        }
    }

    /// `!pickup`: the placed object nearest `account`'s player within [`build::BUILD_REACH`] of
    /// its feet is taken away, whoever placed it, audited as the server naming the account
    /// ([`Registry::admin_remove_objects`]). The inventory is not credited (module docs).
    pub(crate) fn pickup(
        &mut self,
        store: &mut Store,
        account: AccountId,
    ) -> Result<PickedUp, PickupRefusal> {
        let (world, at) = self.locate(account).ok_or(PickupRefusal::NotInWorld)?;
        let at = [at.x, at.y, at.z];
        let instance = self
            .registry
            .instance(world)
            .ok_or(PickupRefusal::NotInWorld)?;
        let away = |object: &ObjectView| {
            let pos = object.cell.to_array();
            (0..3)
                .map(|i| {
                    let d = f64::from(pos[i]) + 0.5 - f64::from(at[i]);
                    d * d
                })
                .sum::<f64>()
        };
        let nearest = instance
            .objects()
            .filter(|object| build::within_reach(at, object.cell.to_array()))
            .min_by(|a, b| away(a).total_cmp(&away(b)).then(a.id.cmp(&b.id)))
            .cloned()
            .ok_or(PickupRefusal::NothingNear)?;
        // The store's form for an account in the audit log.
        let note = format!("picked up in chat by account:{}", account.0);
        let removed = self
            .registry
            .admin_remove_objects(store, Actor::server(), world, &[nearest.id], Some(&note))
            .map_err(PickupRefusal::World)?;
        if let Some(wear) = self.wear.get_mut(&world) {
            wear.forget(nearest.cell.to_array());
        }
        self.route(removed.events, None);
        Ok(PickedUp {
            path: nearest.path,
            cell: nearest.cell.to_array(),
        })
    }

    /// The block edit of a build request: the others learn of a change through trove-world's
    /// events ([`WorldHost::route`]), the editor gets the cell as the world now holds it, whether
    /// the edit changed it, changed nothing or was refused.
    fn edit(&mut self, world: WorldId, session: SessionId, pos: [i32; 3], block: Block) {
        match self
            .registry
            .edit_block(session, build::block_pos(pos), block)
        {
            Ok(applied) => {
                if applied.change.is_some()
                    && let Some(wear) = self.wear.get_mut(&world)
                {
                    wear.forget(pos);
                }
                self.route(applied.events, None);
            }
            Err(WorldError::EditRejected(rejection)) => debug!(
                session = %session,
                reason = %rejection.reason,
                "block edit refused; the editor gets the block back"
            ),
            Err(error) => debug!(session = %session, %error, "block edit not done"),
        }
        self.show_cells(&[session], world, &[pos]);
    }

    /// `DamageBlocks`: each block within reach that holds a block wears down, and every player of
    /// the world sees the hit, with the block's maximum health and the hitter ([`build`]).
    fn damage_blocks(
        &mut self,
        world: WorldId,
        actor: u64,
        at: [f32; 3],
        positions: &[[i32; 3]],
        now: Instant,
    ) {
        let Some(instance) = self.registry.instance(world) else {
            return;
        };
        let solid: Vec<[i32; 3]> = positions
            .iter()
            .copied()
            .filter(|&pos| {
                build::within_break_reach(at, pos)
                    && !instance.block_at(build::block_pos(pos)).is_air()
            })
            .collect();
        let wear = self.wear.entry(world).or_default();
        let hits: Vec<RawMessage> = solid
            .into_iter()
            .filter_map(|pos| {
                let amount = i32::try_from(wear.hit(pos, now)).ok()?;
                (amount > 0).then(|| {
                    protocol::block_damage(pos, amount, Some((build::BLOCK_MAX_HEALTH, actor)))
                })
            })
            .collect();
        if wear.is_empty() {
            self.wear.remove(&world);
        }
        for session in self.sessions_in(world) {
            for hit in &hits {
                self.send_map(session, vec![hit.clone()], Delivery::Lossy);
            }
        }
    }

    /// Worn blocks that were not hit for [`build::REGROW_AFTER`] regrow, shown to the players of
    /// their world as a negative damage (from [`WorldHost::think`]).
    fn regrow_blocks(&mut self, now: Instant) {
        let worlds: Vec<WorldId> = self.wear.keys().copied().collect();
        for world in worlds {
            let Some(wear) = self.wear.get_mut(&world) else {
                continue;
            };
            let due = wear.regrown(now);
            if wear.is_empty() {
                self.wear.remove(&world);
            }
            let regrowths: Vec<RawMessage> = due
                .into_iter()
                .filter_map(|(pos, damage)| {
                    let amount = i32::try_from(damage).ok()?;
                    Some(protocol::block_damage(pos, -amount, None))
                })
                .collect();
            if regrowths.is_empty() {
                continue;
            }
            for session in self.sessions_in(world) {
                for regrowth in &regrowths {
                    self.send_map(session, vec![regrowth.clone()], Delivery::Lossy);
                }
            }
        }
    }

    /// The cells the players of `world` should see at `positions`, as the world holds them: the
    /// map columns' own cell, in the variant in force, where the terrain was never edited (the
    /// hub with its columns), else the block's cell ([`build::block_cell`]). A block without a
    /// material is left out.
    fn cells_at(&self, world: WorldId, positions: &[[i32; 3]]) -> Vec<([i32; 3], Cell)> {
        let Some(instance) = self.registry.instance(world) else {
            return Vec::new();
        };
        let blocks = &self.registry.content().blocks;
        let native = match &self.hub_map {
            Some(hub_map) if hub_map.hub() == world => {
                let generated: Vec<[i32; 3]> = positions
                    .iter()
                    .copied()
                    .filter(|&pos| instance.is_generated(build::block_pos(pos)))
                    .collect();
                hub_map
                    .columns()
                    .native_cells(&generated, hub_map.is_open())
            }
            _ => HashMap::new(),
        };
        positions
            .iter()
            .filter_map(|&pos| {
                let cell = native.get(&pos).copied().or_else(|| {
                    build::block_cell(blocks, instance.block_at(build::block_pos(pos)))
                });
                if cell.is_none() {
                    trace!("a block without a material has no map cell; not shown");
                }
                cell.map(|cell| (pos, cell))
            })
            .collect()
    }

    /// Sends the players of `sessions` the block changes that show `positions` of `world` as the
    /// world holds them ([`WorldHost::cells_at`]), on their map-data connections.
    /// The changes share frames of up to [`build::MAP_FRAME_BYTES`] ([`build::frames`]), as the
    /// official server batched its map data, so that a stamp's hundreds of chunks take few of
    /// the outbox's frames.
    fn show_cells(&mut self, sessions: &[SessionId], world: WorldId, positions: &[[i32; 3]]) {
        let frames = build::frames(build::block_changes(self.cells_at(world, positions)));
        for &session in sessions {
            for frame in &frames {
                self.send_map(session, frame.clone(), Delivery::Reliable);
            }
        }
    }

    /// The stored edits of `world` the player of `session` has not seen: those in the columns it
    /// was sent (all of them without streaming), nearest first, at most
    /// [`build::MAX_ENTRY_EDITS`] (module docs). The captured map columns do not hold them.
    fn send_stored_edits(
        &mut self,
        session: SessionId,
        world: WorldId,
        origins: Option<&HashSet<(i32, i32)>>,
    ) {
        let Some(instance) = self.registry.instance(world) else {
            return;
        };
        if instance.edit_count() == 0 {
            return;
        }
        let Some(at) = instance.player(session).map(|view| view.position) else {
            return;
        };
        let mut positions: Vec<[i32; 3]> = instance
            .edits()
            .into_iter()
            .map(|change| change.pos.to_array())
            .filter(|&[x, _, z]| {
                origins.is_none_or(|origins| {
                    let [ox, oz] = column_origin(x, z);
                    origins.contains(&(ox, oz))
                })
            })
            .collect();
        if positions.is_empty() {
            return;
        }
        let away = |pos: &[i32; 3]| {
            (0..3)
                .map(|i| {
                    let d = f64::from(pos[i]) + 0.5 - f64::from([at.x, at.y, at.z][i]);
                    d * d
                })
                .sum::<f64>()
        };
        positions.sort_by(|a, b| away(a).total_cmp(&away(b)).then(a.cmp(b)));
        positions.truncate(build::MAX_ENTRY_EDITS);
        debug!(
            session = %session,
            edits = positions.len(),
            "stored block edits sent with the map data"
        );
        self.show_cells(&[session], world, &positions);
    }

    /// `!probe`: a block change of one cell, `cell`, 2 blocks in front of the player of `account`
    /// and 1 above its feet, to that player alone (to see a cell the override lists carry in game,
    /// [`protocol::override_lists`]). Returns where, `None` when the player is not in a world.
    pub(crate) fn probe(&mut self, account: AccountId, cell: Cell) -> Option<[i32; 3]> {
        let session = self.session_of_account(account)?;
        let world = self.registry.world_of(session)?;
        let view = self.registry.instance(world)?.player(session)?;
        let (at, yaw) = (view.position, f64::from(view.rotation.yaw));
        // INFERRED: yaw 0 faces +z and grows towards +x (as `object_place`).
        let x = (f64::from(at.x) + 2.0 * yaw.sin()).floor();
        let z = (f64::from(at.z) + 2.0 * yaw.cos()).floor();
        let y = f64::from(at.y).floor() + 1.0;
        // Inside the world's bounds, so far inside the `i32` range (`as` saturates anyway).
        let pos = [x as i32, y as i32, z as i32];
        for change in build::block_changes([(pos, cell)]) {
            self.send_map(session, vec![change], Delivery::Reliable);
        }
        Some(pos)
    }

    // ----- blueprint stamps (crate::world::stamp) ---------------------------------------------

    /// `!stamp`: `blueprint`, named `name`, stamped at the feet of `account`'s player, turned by
    /// `rotation` or else with the player's facing, in front of it ([`stamp`] module docs).
    /// trove-world places the blocks through its guard, audited as the server with a note naming
    /// the blueprint, where it went and the account ([`Registry::admin_stamp`]); every player of
    /// the world gets the block changes on its map-data connection. The blueprint's entities whose
    /// prefab `spawnable` accepts (the install has it) become objects of the server through the
    /// same guard ([`Registry::admin_place_objects`], audited the same way) and are shown to every
    /// player. The stamp is kept, in memory only, as the admin's last for [`WorldHost::unstamp`].
    pub(crate) fn stamp(
        &mut self,
        store: &mut Store,
        account: AccountId,
        name: &str,
        blueprint: &Blueprint,
        rotation: Option<QuarterTurn>,
        spawnable: &dyn Fn(&str) -> bool,
    ) -> Result<Stamped, StampRefusal> {
        let session = self
            .session_of_account(account)
            .ok_or(StampRefusal::NotInWorld)?;
        let world = self
            .registry
            .world_of(session)
            .ok_or(StampRefusal::NotInWorld)?;
        let view = self
            .registry
            .instance(world)
            .and_then(|instance| instance.player(session))
            .ok_or(StampRefusal::NotInWorld)?;
        let facing = QuarterTurn::of_yaw(view.rotation.yaw);
        let rotation = rotation.unwrap_or(facing);
        let extent = stamp::turned_extent(blueprint, rotation).ok_or(StampRefusal::Empty)?;
        let origin = stamp::front_origin(block_of(view.position), facing, extent)
            .ok_or(StampRefusal::OutOfRange)?;
        let mut plan =
            stamp::plan_stamp(blueprint, origin, rotation, &self.registry.content().blocks)
                .map_err(|error| match error {
                    PlanError::TooLarge { voxels } => StampRefusal::TooLarge { voxels },
                    PlanError::OutOfRange => StampRefusal::OutOfRange,
                })?;
        plan.objects.retain(|object| spawnable(&object.path));
        if plan.cells.is_empty() && plan.objects.is_empty() {
            return Err(StampRefusal::Empty);
        }
        let [x, y, z] = origin;
        // The store's form for an account in the audit log.
        let note = format!(
            "{name} at {x}, {y}, {z} turned {}; asked in chat by account:{}",
            rotation.degrees(),
            account.0
        );
        let outcome = self
            .registry
            .admin_stamp(store, Actor::server(), world, &plan.cells, Some(&note))
            .map_err(StampRefusal::World)?;
        if let Some(wear) = self.wear.get_mut(&world) {
            for cell in &outcome.previous {
                wear.forget(cell.pos.to_array());
            }
        }
        let players = outcome.events.len();
        self.route(outcome.events, None);
        // The blueprint's entities as the server's objects, through the same guard.
        let objects = if plan.objects.is_empty() {
            Vec::new()
        } else {
            match self.registry.admin_place_objects(
                store,
                Actor::server(),
                world,
                &plan.objects,
                None,
                Some(&note),
            ) {
                Ok(placed) => {
                    self.route(placed.events, None);
                    placed.placed.iter().map(|object| object.id).collect()
                }
                Err(error) => {
                    warn!(%error, "the stamp's objects could not be placed; its blocks stay");
                    Vec::new()
                }
            }
        };
        debug!(
            account = %account,
            stand_ins = plan.stand_ins,
            unmapped = plan.unmapped,
            entities = plan.entities,
            objects = objects.len(),
            "blueprint stamp planned and placed"
        );
        let objects_placed = objects.len();
        if !outcome.previous.is_empty() || !objects.is_empty() {
            self.stamps.insert(
                account,
                LastStamp {
                    world,
                    name: name.to_owned(),
                    cells: outcome.previous,
                    objects,
                },
            );
        }
        Ok(Stamped {
            origin,
            rotation,
            changed: outcome.changed,
            unchanged: outcome.unchanged,
            refused: outcome.refused,
            skipped: plan.skipped,
            unmapped: plan.unmapped,
            objects: objects_placed,
            objects_left: plan.entities - objects_placed,
            players,
        })
    }

    /// `!unstamp`: takes back the last stamp of `account` ([`Registry::admin_unstamp`]), audited
    /// like the stamp, and shows every player of its world the blocks as they are now: the
    /// entry's own map cells where the terrain shows again. The stamp is forgotten unless the
    /// world refused.
    pub(crate) fn unstamp(
        &mut self,
        store: &mut Store,
        account: AccountId,
    ) -> Result<Unstamped, StampRefusal> {
        let last = self
            .stamps
            .remove(&account)
            .ok_or(StampRefusal::NothingToTakeBack)?;
        if self.registry.instance(last.world).is_none() {
            self.stamps.insert(account, last);
            return Err(StampRefusal::NotLoaded);
        }
        let note = format!(
            "{} taken back; asked in chat by account:{}",
            last.name, account.0
        );
        match self.registry.admin_unstamp(
            store,
            Actor::server(),
            last.world,
            &last.cells,
            Some(&note),
        ) {
            Ok(outcome) => {
                if let Some(wear) = self.wear.get_mut(&last.world) {
                    for cell in &last.cells {
                        wear.forget(cell.pos.to_array());
                    }
                }
                self.route(outcome.events, None);
                let objects = if last.objects.is_empty() {
                    0
                } else {
                    match self.registry.admin_remove_objects(
                        store,
                        Actor::server(),
                        last.world,
                        &last.objects,
                        Some(&note),
                    ) {
                        Ok(removed) => {
                            let count = removed.removed.len();
                            self.route(removed.events, None);
                            count
                        }
                        Err(error) => {
                            warn!(%error, "the stamp's objects could not be removed");
                            0
                        }
                    }
                };
                Ok(Unstamped {
                    name: last.name,
                    restored: outcome.restored,
                    kept: outcome.kept,
                    refused: outcome.refused,
                    objects,
                })
            }
            Err(error) => {
                self.stamps.insert(account, last);
                Err(StampRefusal::World(error))
            }
        }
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
        let mut gone = Vec::new();
        for Outgoing { to, event } in events {
            if let Some(about) = event_subject(&event)
                && !self.shown_to(about, to)
            {
                continue;
            }
            // Block changes travel on the map-data connection ([`build`]).
            if let WorldEvent::BlocksChanged(changes) = &event {
                if let Some(world) = self.registry.world_of(to) {
                    let positions: Vec<[i32; 3]> =
                        changes.iter().map(|change| change.pos.to_array()).collect();
                    self.show_cells(&[to], world, &positions);
                }
                continue;
            }
            let messages = match &event {
                // Placed objects travel as spawns with an entity id of the shared counter, to the
                // players who have their column; the others get them as it streams in.
                WorldEvent::ObjectPlaced(object) => {
                    if !self.has_column(to, object.cell) {
                        continue;
                    }
                    vec![self.object_spawn(object)]
                }
                WorldEvent::ObjectRemoved { id, cell } => {
                    gone.push(*id);
                    // The cell as the world holds it, air, for a client that drew the item's
                    // block there when it placed the object (module docs).
                    if let Some(world) = self.registry.world_of(to) {
                        self.show_cells(&[to], world, &[cell.to_array()]);
                    }
                    // An object nobody was shown has nothing to take away.
                    self.object_entities
                        .get(id)
                        .map(|&entity| {
                            protocol::object_despawn(
                                entity,
                                protocol::placed_object_position(cell.to_array()),
                            )
                        })
                        .into_iter()
                        .collect()
                }
                _ => self.encode(&event),
            };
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
        for id in gone {
            self.object_entities.remove(&id);
        }
        direct
    }

    /// The entity id placed object `id` is shown with: drawn from the shared counter the first
    /// time it is shown, then kept (module docs).
    fn object_entity(&mut self, id: ObjectId) -> u64 {
        let ids = &self.entity_ids;
        *self.object_entities.entry(id).or_insert_with(|| ids.next())
    }

    /// The form-A spawn of a placed object ([`protocol::placed_object_spawn`]).
    fn object_spawn(&mut self, object: &ObjectView) -> RawMessage {
        let entity = self.object_entity(object.id);
        protocol::placed_object_spawn(
            entity,
            &object.path,
            object.cell.to_array(),
            object.rotation,
        )
    }

    /// The wire messages of one event (module docs; movement is handled by [`WorldHost::tick`]).
    fn encode(&self, event: &WorldEvent) -> Vec<RawMessage> {
        match event {
            WorldEvent::PlayerSpawned(view) => vec![self.arrival(view)],
            WorldEvent::PlayerDespawned { entity } => vec![protocol::player_removed(entity.0)],
            WorldEvent::ClassChanged { entity, class } => match self.classes.wire(*class) {
                Some(wire) => vec![self.class_change(*entity, wire)],
                None => {
                    debug!(class = %class, "the class has no wire number; its change is not sent");
                    Vec::new()
                }
            },
            _ => Vec::new(),
        }
    }

    /// The member whose player is `entity`.
    fn member_of(&self, entity: EntityId) -> Option<&Member> {
        self.members.values().find(|member| member.entity == entity)
    }

    /// The ids the own entity of `entity`'s player got: its entity id and those of what it embeds.
    fn own_ids(&self, entity: EntityId) -> OwnIds {
        OwnIds {
            entity: entity.0,
            embedded: self
                .member_of(entity)
                .map(|member| member.embedded.clone())
                .unwrap_or_default(),
        }
    }

    /// trove-world's view of `entity`'s player, when it is in a world.
    fn view_of(&self, entity: EntityId) -> Option<PlayerView> {
        let (session, _) = self
            .members
            .iter()
            .find(|(_, member)| member.entity == entity)?;
        let world = self.registry.world_of(*session)?;
        self.registry.instance(world)?.player(*session)
    }

    /// The player `view` as the others see it, in the class `class` (a wire number): the name
    /// they are shown ([`Join::shown_name`], else the one trove-world gave it), where it stands
    /// and faces, and its current health when it has health. Of the classes it owns the profile
    /// names the active one: the host does not read them here, and only their owner gets them.
    fn shown_profile(&self, view: &PlayerView, class: i64) -> PlayerProfile {
        let member = self.member_of(view.entity);
        let health = member
            .and_then(|member| member.health.as_ref())
            .map(|health| health.now);
        let name = member
            .and_then(|member| member.shown_name.clone())
            .or_else(|| view.name.clone())
            .unwrap_or_default();
        let at = view.position;
        PlayerProfile::new(name, class, [at.x, at.y, at.z])
            .facing(view.rotation.yaw)
            .with_health(health)
    }

    /// `WORLD_PLAYER_FULL_DATA` of the player `view`: the entity the entry content gives the
    /// others ([`crate::WorldEntryContent::others_entity`]) of the player as they see it
    /// ([`WorldHost::shown_profile`]), with the ids its own entity got and, as the social id, the
    /// local account id its own entity carries (trove-world's [`PlayerView::account`], the
    /// account it joined with: a client's `EntryContext::account_id`). Otherwise, or for a class
    /// without a wire number, troved's minimal entity (module docs).
    fn arrival(&self, view: &PlayerView) -> RawMessage {
        let class = self.classes.wire(view.class);
        let shown = class.and_then(|class| {
            self.content.others_entity(
                &self.shown_profile(view, class),
                &self.own_ids(view.entity),
                view.account.0,
            )
        });
        match shown {
            Some(entity) => protocol::player_full_data_of(view.entity.0, &entity),
            None => {
                protocol::player_full_data(view.entity.0, view.position, view.rotation.yaw, class)
            }
        }
    }

    /// What the other players get when `entity`'s player switches to the class `wire`: an update
    /// of its entity with the components the entry content gives the others for the switch
    /// ([`crate::WorldEntryContent::class_change_components`]) of the player as they see it
    /// ([`WorldHost::shown_profile`]), the abilities with the ids its own entity holds (fresh for
    /// a built player's new class, [`ClassSwitch::ids`]), framed in the order of the official
    /// update ([`class_switch_update`]); without them the class component alone
    /// ([`protocol::class_update`]).
    fn class_change(&self, entity: EntityId, wire: i64) -> RawMessage {
        let profile = self.view_of(entity).map_or_else(
            || PlayerProfile::new("", wire, [0.0; 3]),
            |view| self.shown_profile(&view, wire),
        );
        let Some(components) = self
            .content
            .class_change_components(&profile, &self.own_ids(entity))
            .filter(|components| !components.is_empty())
        else {
            return protocol::class_update(entity.0, wire);
        };
        class_switch_update(entity.0, components)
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

    /// Queues `frame` for the map-data connection of `to`'s player, after the entry's map data.
    /// Puppets have none, and a frame for them is dropped.
    pub(crate) fn send_map(&mut self, to: SessionId, frame: Vec<RawMessage>, delivery: Delivery) {
        let Some(member) = self.members.get_mut(&to) else {
            trace!(session = %to, "map data for a player no longer in a world");
            return;
        };
        let Some(map) = &member.map else {
            return;
        };
        match map.push_frame(frame, delivery) {
            Pushed::Queued => {}
            Pushed::Dropped => {
                member.dropped += 1;
                if member.dropped.is_power_of_two() {
                    debug!(
                        account = %member.account,
                        dropped = member.dropped,
                        "map-data outbox full; a map message dropped"
                    );
                }
            }
            Pushed::FellBehind => info!(
                account = %member.account,
                "the client fell too far behind on map data (its outbox is full); its map-data \
                 connection closes"
            ),
            Pushed::Gone => trace!(session = %to, "map-data outbox closed"),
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
    use crate::world::content::{MinimalEntryContent, OWN_COMPONENTS, spawns};
    use crate::world::tables;

    struct Fixture {
        store: Store,
        host: WorldHost,
        hub: WorldId,
        spawn: [f32; 3],
        /// The map-data outboxes of the clients joined, by session.
        maps: HashMap<u64, OutboxReader>,
    }

    impl Fixture {
        fn new() -> Self {
            Self::start(None)
        }

        /// A host streaming the hub's columns: the synthetic 2 x 2 entry of
        /// [`columns::tests::sample_entry`] around the spawn, ground at 40.
        fn streaming(settings: MapStreamSettings) -> Self {
            Self::with_entry(&columns::tests::sample_entry(), Some(settings))
        }

        /// A host whose hub has the entry columns `entry`, streamed past them with `settings`.
        fn with_entry(entry: &[RawMessage], settings: Option<MapStreamSettings>) -> Self {
            let columns = HubColumns::from_entry(entry).unwrap();
            Self::start(Some(MapStream {
                columns: Arc::new(columns),
                settings,
            }))
        }

        fn start(map: Option<MapStream>) -> Self {
            Self::start_with(map, minimal(), None)
        }

        /// A host whose players see each other as `content` gives them; with `starter` (a wire
        /// number) classes are owned, as troved starts the host for content with a starter class.
        fn with_content(content: Arc<dyn WorldEntryContent>, starter: Option<i64>) -> Self {
            Self::start_with(None, content, starter)
        }

        fn start_with(
            map: Option<MapStream>,
            content: Arc<dyn WorldEntryContent>,
            starter: Option<i64>,
        ) -> Self {
            let mut store = Store::open_in_memory().unwrap();
            let world_content = tables::placeholder();
            let classes = ClassNumbering::observed(&world_content.classes);
            let radius = Some(trove_world::provisional::DEFAULT_INTEREST_RADIUS);
            let starter = starter.map(|wire| classes.class(wire).unwrap());
            let (host, worlds) = WorldHost::start(
                &mut store,
                world_content,
                content,
                classes,
                radius,
                map,
                starter,
            )
            .unwrap();
            assert_eq!(worlds.len(), 1);
            let hub = worlds[0].world.id;
            let spawn = host.registry().instance(hub).unwrap().spawn();
            Self {
                store,
                host,
                hub,
                spawn: [spawn.x, spawn.y, spawn.z],
                maps: HashMap::new(),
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
            // A client's map-data connection; its reader is kept for the test to look at.
            let map = (seat == Seat::Client).then(|| {
                let (map, map_reader) = map_outbox();
                self.maps.insert(session, map_reader);
                map
            });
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
                        map,
                        seat,
                        // Ability ids as troved's counter would give them, after the entity's.
                        embedded: (1..=3).map(|n| entity * 1000 + n).collect(),
                        shown_name: None,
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

    /// The entry content of most tests, which shows players as troved's minimal entity.
    fn minimal() -> Arc<dyn WorldEntryContent> {
        Arc::new(MinimalEntryContent)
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
                yaw: Some(0.0),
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
    fn map_frames_reach_only_the_players_map_data_connection() {
        let mut f = Fixture::new();
        let (alice, bob) = (f.account("Alice"), f.account("Bob"));
        let (mut to_alice, _) = f.join(1, alice, 41);
        let (mut to_bob, _) = f.join_seat(2, bob, 42, Seat::Puppet { visible: true });
        drain(&mut to_alice);
        drain(&mut to_bob);
        let change = protocol::block_change([16, 80, 112], &[]);
        f.host
            .send_map(SessionId(1), vec![change.clone()], Delivery::Reliable);
        let mut map = f.maps.remove(&1).unwrap();
        assert_eq!(drain_frames(&mut map), vec![vec![change.clone()]]);
        assert!(
            drain(&mut to_alice).is_empty(),
            "not on the world connection"
        );
        // A puppet has no map-data connection: nothing goes anywhere.
        f.host
            .send_map(SessionId(2), vec![change.clone()], Delivery::Reliable);
        assert!(drain(&mut to_bob).is_empty());
        // A frame that must not be missed and does not fit closes the map-data connection; a
        // lossy one is dropped.
        let big = protocol::map_column(0, 0, bytes::Bytes::from(vec![0; 64 * 1024]), None, false);
        let fits = MAP_OUTBOX_BYTES / big.encoded_len();
        for _ in 0..fits {
            f.host
                .send_map(SessionId(1), vec![big.clone()], Delivery::Lossy);
        }
        assert!(!map.fell_behind().is_cancelled());
        // What is left is less than one more such frame.
        f.host
            .send_map(SessionId(1), vec![big.clone()], Delivery::Lossy);
        assert!(
            !map.fell_behind().is_cancelled(),
            "lossy frames are dropped"
        );
        f.host.send_map(SessionId(1), vec![big], Delivery::Reliable);
        assert!(map.fell_behind().is_cancelled());
        assert!(map.queued_bytes() <= MAP_OUTBOX_BYTES);
    }

    /// The columns of the `WORLD_MAP_DATA` frames in `frames`, in order, each frame holding one
    /// message; the unload notices go to `unloaded`.
    fn streamed(frames: Vec<Vec<RawMessage>>, unloaded: &mut Vec<(i32, i32)>) -> Vec<(i32, i32)> {
        let mut columns = Vec::new();
        for frame in frames {
            assert_eq!(frame.len(), 1, "one message per frame");
            let message = &frame[0];
            if message.type_id == wire::MapdataColumnNotice::TYPE_ID {
                let notice = wire::MapdataColumnNotice::from_raw(message).unwrap();
                unloaded.push((notice.x.unwrap_or(0), notice.z.unwrap_or(0)));
                continue;
            }
            let column = wire::WorldMapData::from_raw(message).unwrap();
            let origin = (column.x.unwrap_or(0), column.z.unwrap_or(0));
            assert!(
                column.entry_column.is_none() || ENTRY.contains(&origin),
                "only the entry's columns carry an owner"
            );
            columns.push(origin);
        }
        columns
    }

    const ENTRY: [(i32, i32); 4] = [(48, 48), (64, 48), (48, 64), (64, 64)];

    #[test]
    fn columns_stream_nearest_first_within_the_budget_and_the_radius() {
        let settings = MapStreamSettings {
            radius: 64,
            unload: false,
        };
        let mut f = Fixture::streaming(settings);
        // The hub's spawn is on the entry's ground, in the column (48, 64).
        assert_eq!(f.spawn, [63.5, 41.0, 64.5]);
        let alice = f.account("Alice");
        let (_to_alice, _) = f.join(1, alice, 41);
        let mut map = f.maps.remove(&1).unwrap();
        let mut unloaded = Vec::new();
        // Nothing at the join: the entry's map data is on its way.
        assert!(drain_frames(&mut map).is_empty());
        // The first movement tick sends the first batch: the nearest columns the entry did not
        // send.
        f.step(1, [0.0, 0.0, 0.0]);
        let first = streamed(drain_frames(&mut map), &mut unloaded);
        assert_eq!(first.len(), columns::COLUMNS_PER_FRAME);
        let here = (48, 64);
        let distance = |c: &(i32, i32)| columns::column_distance(*c, here);
        assert!(first.windows(2).all(|w| distance(&w[0]) <= distance(&w[1])));
        assert_eq!(distance(&first[0]), 16);
        // Ring 1 holds 8 columns, 3 of them the entry's.
        assert_eq!(first.iter().filter(|c| distance(c) == 16).count(), 5);
        assert!(first.iter().all(|c| !ENTRY.contains(c)));

        // Standing still, each movement tick sends the next batch until the radius is covered.
        let mut all = first;
        for _ in 0..10 {
            f.step(1, [0.0, 0.0, 0.0]);
            all.extend(streamed(drain_frames(&mut map), &mut unloaded));
        }
        let wanted = 9 * 9 - ENTRY.len();
        assert_eq!(all.len(), wanted);
        let distinct: HashSet<(i32, i32)> = all.iter().copied().collect();
        assert_eq!(distinct.len(), wanted, "no column twice");
        assert!(all.iter().all(|c| distance(c) <= 64));
        assert!(all.iter().all(|c| c.0 % 16 == 0 && c.1 % 16 == 0));
        assert!(unloaded.is_empty(), "unloading is off");
        f.step(1, [-0.5, 0.0, 0.5]);
        assert!(drain_frames(&mut map).is_empty(), "settled");

        // A step into the next column east brings its new edge: 9 columns at x 48 + 16 + 64.
        f.step(1, [16.0, 0.0, 0.0]);
        let east = streamed(drain_frames(&mut map), &mut unloaded);
        assert_eq!(east.len(), 9);
        assert!(east.iter().all(|c| c.0 == 128 && !distinct.contains(c)));
    }

    #[test]
    fn the_hub_widens_and_its_terrain_is_the_columns() {
        let mut f = Fixture::streaming(MapStreamSettings::default());
        let instance = f.host.registry().instance(f.hub).unwrap();
        let (min, max) = columns::HUB_STREAM_BOUNDS;
        assert_eq!(instance.config().bounds, Aabb::from_corners(min, max));
        // The entry's ground and the flat ground beyond it.
        assert!(!instance.block_at(BlockPos::new(60, 40, 60)).is_air());
        assert!(instance.block_at(BlockPos::new(60, 41, 60)).is_air());
        assert!(!instance.block_at(BlockPos::new(3000, 40, -3000)).is_air());
        assert!(instance.block_at(BlockPos::new(3000, 41, -3000)).is_air());
        // A player walks far out; a puppet gets no columns.
        let (alice, bob) = (f.account("Alice"), f.account("Bob"));
        f.join(1, alice, 41);
        f.join_seat(2, bob, 42, Seat::Puppet { visible: true });
        f.moved(1, [3000.5, 41.0, 64.5]);
        let at = f
            .host
            .registry()
            .instance(f.hub)
            .unwrap()
            .player(SessionId(1));
        assert_eq!(at.unwrap().position.x, 3000.5);
        f.moved(2, [100.0, 41.0, 64.5]);
    }

    #[test]
    fn a_full_map_outbox_holds_streaming_back() {
        let mut f = Fixture::streaming(MapStreamSettings::default());
        let alice = f.account("Alice");
        f.join(1, alice, 41);
        let mut map = f.maps.remove(&1).unwrap();
        f.step(1, [0.0, 0.0, 0.0]);
        drain_frames(&mut map);
        // Something big waits on the map-data connection: no columns join it.
        let big = protocol::map_column(0, 0, bytes::Bytes::from(vec![0; 600 * 1024]), None, false);
        f.host.send_map(SessionId(1), vec![big], Delivery::Reliable);
        f.step(1, [0.0, 0.0, 0.0]);
        let mut unloaded = Vec::new();
        assert_eq!(streamed(drain_frames(&mut map), &mut unloaded).len(), 1);
        // Once it went out, streaming goes on.
        f.step(1, [0.0, 0.0, 0.0]);
        assert_eq!(
            streamed(drain_frames(&mut map), &mut unloaded).len(),
            columns::COLUMNS_PER_FRAME
        );
        assert!(!map.fell_behind().is_cancelled());
    }

    #[test]
    fn far_columns_unload_and_come_back_when_unloading_is_on() {
        let settings = MapStreamSettings {
            radius: 32,
            unload: true,
        };
        let mut f = Fixture::streaming(settings);
        let alice = f.account("Alice");
        f.join(1, alice, 41);
        let mut map = f.maps.remove(&1).unwrap();
        let mut unloaded = Vec::new();
        let mut got = Vec::new();
        for _ in 0..4 {
            f.step(1, [0.0, 0.0, 0.0]);
            got.extend(streamed(drain_frames(&mut map), &mut unloaded));
        }
        assert_eq!(got.len(), 5 * 5 - ENTRY.len());
        assert!(unloaded.is_empty());
        // 32 + 128 = 160 blocks: a walk of 400 east leaves every column so far behind.
        let before: HashSet<(i32, i32)> = got.iter().copied().chain(ENTRY).collect();
        f.step(1, [400.0, 0.0, 0.0]);
        let far = streamed(drain_frames(&mut map), &mut unloaded);
        assert_eq!(far.len(), columns::COLUMNS_PER_FRAME);
        let gone: HashSet<(i32, i32)> = unloaded.iter().copied().collect();
        assert_eq!(gone, before, "every column sent, the entry's included");
        assert_eq!(gone.len(), unloaded.len(), "each once");
        // Back at the spawn the entry's columns come again, as captured, their owner included.
        unloaded.clear();
        let mut back = Vec::new();
        for _ in 0..4 {
            f.step(1, [0.0, 0.0, 0.0]);
            for frame in drain_frames(&mut map) {
                if frame[0].type_id == wire::WorldMapData::TYPE_ID
                    && ENTRY.contains(&{
                        let c = wire::WorldMapData::from_raw(&frame[0]).unwrap();
                        (c.x.unwrap_or(0), c.z.unwrap_or(0))
                    })
                {
                    back.push(frame[0].clone());
                }
                streamed(vec![frame], &mut unloaded);
            }
        }
        assert_eq!(back.len(), ENTRY.len());
        let captured = columns::tests::sample_entry();
        for message in &back {
            assert!(captured.contains(message));
        }
        assert!(!unloaded.is_empty(), "the far columns went in turn");
    }

    #[test]
    fn a_kept_facing_rides_once_in_the_next_movement_update() {
        let mut f = Fixture::new();
        let (alice, bob) = (f.account("Alice"), f.account("Bob"));
        let (mut to_alice, _) = f.join(1, alice, 41);
        let (mut to_bob, _) = f.join(2, bob, 42);
        drain(&mut to_alice);
        let yaw_of = |message: &RawMessage| {
            protocol::parse_transform_yaw(message.field(1).unwrap().value.as_bytes().unwrap())
        };
        // The first update tells the facing troved holds, the default until a SetInput.
        f.step(1, [1.0, 0.0, 1.0]);
        assert_eq!(yaw_of(&drain(&mut to_bob)[0]), Some(0.0));
        // Alice turns: the next update carries the new facing, the one after it none.
        f.host.face(SessionId(1), 1.25);
        f.step(1, [2.0, 0.0, 2.0]);
        let turned = yaw_of(&drain(&mut to_bob)[0]).unwrap();
        assert!((turned - 1.25).abs() < 1e-5, "{turned}");
        f.step(1, [3.0, 0.0, 3.0]);
        assert_eq!(yaw_of(&drain(&mut to_bob)[0]), None);
        assert_eq!(
            f.host.current_rotation(SessionId(1)).map(|r| r.yaw),
            Some(1.25)
        );
        // Not a number, or a player not in a world: nothing kept, nothing sent.
        f.host.face(SessionId(1), f32::NAN);
        f.host.face(SessionId(9), 2.0);
        assert_eq!(
            f.host.current_rotation(SessionId(1)).map(|r| r.yaw),
            Some(1.25)
        );
        assert!(drain(&mut to_bob).is_empty());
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
        let switch = f.host.switch_class(&mut f.store, SessionId(1), 6).unwrap();
        assert_eq!((switch.wire, switch.key.as_str()), (6, "icemage"));
        assert!(switch.changed);
        // The minimal content rebuilds no abilities: the own entity keeps the ids it got.
        assert_eq!(
            switch.ids,
            OwnIds {
                entity: 7,
                embedded: vec![7_001, 7_002, 7_003]
            }
        );
        let told = drain(&mut to_bob);
        assert_eq!(told.len(), 1);
        assert_eq!(protocol::parse_class_update(&told[0]), Some((7, 6)));
        let stored = f.store.profile().load(alice).unwrap().meta.unwrap().value;
        assert_eq!(stored.active_class_id, Some(switch.class.0));
        let again = f.host.switch_class(&mut f.store, SessionId(1), 6).unwrap();
        assert!(!again.changed);
        assert!(
            drain(&mut to_bob).is_empty(),
            "nothing changed, nothing told"
        );
        // Numbers outside the class enum are refused.
        for number in [-1, 18, 20, i64::MAX] {
            assert!(matches!(
                f.host.switch_class(&mut f.store, SessionId(1), number),
                Err(ClassRefusal::UnknownNumber(n)) if n == number
            ));
        }
        assert!(matches!(
            f.host.switch_class(&mut f.store, SessionId(9), 0),
            Err(ClassRefusal::NotInWorld)
        ));
        assert!(drain(&mut to_bob).is_empty());
        // Alone, a switch tells nobody and is still a change.
        f.host.leave(&mut f.store, SessionId(2));
        let alone = f.host.switch_class(&mut f.store, SessionId(1), 0).unwrap();
        assert!(alone.changed);
    }

    /// The synthetic generic profile on its shared entry, its others' view's 0x84 cut to a
    /// stranger's stub.
    fn generic_profile() -> Arc<dyn WorldEntryContent> {
        use crate::world::content::testing::assembled;
        let stub = (0x84, vec![0x00, 0x01, 0x1e], true);
        Arc::new(assembled::content(b"zq.template.marker.host", &[stub]))
    }

    /// An arrival's entity, inflated.
    fn shown_blob(message: &RawMessage) -> Vec<u8> {
        let stream = message.field(1).unwrap().value.as_bytes().unwrap();
        protocol::read_zlib_unfinished(stream).unwrap()
    }

    /// An arrival's entity, parsed.
    fn shown_entity(message: &RawMessage) -> trove_content::binfab::Entity {
        trove_content::binfab::parse_entity(&shown_blob(message))
            .unwrap()
            .into_owned()
    }

    /// The ids of the entities a body embeds, depth first.
    fn embedded_in(body: &[u8]) -> Vec<i64> {
        use trove_content::binfab::{Pointer, Value, parse_sections};
        fn walk(value: &Value<'_>, ids: &mut Vec<i64>) {
            match value {
                Value::Pointer(Pointer::Entity(entity)) => {
                    ids.push(entity.id);
                    for (_, body) in &entity.components {
                        ids.extend(embedded_in(body));
                    }
                }
                Value::Vector { items, .. } => items.iter().for_each(|item| walk(item, ids)),
                Value::Object(object) => object.fields.iter().for_each(|f| walk(&f.value, ids)),
                _ => {}
            }
        }
        let mut ids = Vec::new();
        for field in parse_sections(body).sections.iter().flat_map(|s| &s.fields) {
            walk(&field.value, &mut ids);
        }
        ids
    }

    /// The name, class, health and embedded ids an arrival shows.
    fn shown_profile(entity: &trove_content::binfab::Entity) -> (String, i64, f64, Vec<i64>) {
        use trove_content::binfab::parse_sections;
        let name = parse_sections(entity.component(0x00).unwrap());
        let class = parse_sections(entity.component(0x14).unwrap());
        let health = parse_sections(entity.component(0x02).unwrap());
        (
            name.sections[1].str(2).unwrap().to_owned(),
            class.root().unwrap().get(2).unwrap().as_zigzag().unwrap(),
            health
                .sections
                .iter()
                .find_map(|section| section.get(22)?.as_f64())
                .unwrap(),
            embedded_in(entity.component(0x194).unwrap()),
        )
    }

    /// The components of an entity update, in order.
    fn update_components(message: &RawMessage) -> Vec<(u64, Vec<u8>)> {
        let run = message.field(1).unwrap().value.as_bytes().unwrap();
        // Framed as an entity, the run parses as one.
        let mut blob = vec![0x00, 0x00];
        trove_content::varint::write_uleb(run.len() as u64, &mut blob);
        blob.extend_from_slice(run);
        let entity = trove_content::binfab::parse_entity(&blob).unwrap();
        entity
            .components
            .iter()
            .map(|(kind, body)| (*kind, body.to_vec()))
            .collect()
    }

    #[test]
    fn with_a_generic_profile_players_see_each_others_full_entity() {
        let mut f = Fixture::with_content(generic_profile(), None);
        f.host.set_player_health(Some(1000.0));
        let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
        let (mut to_alice, _) = f.join(1, alice, 41);
        let (mut to_bob, direct) = f.join(2, bob, 42);

        // Bob is shown Alice: her name, class (a fresh account's adventurer, 9), position,
        // facing, health and the ability ids her own entity got.
        assert_eq!(direct.len(), 1);
        let shown = protocol::parse_player_full_data(&direct[0]).unwrap();
        assert_eq!(
            (shown.entity, shown.position, shown.yaw, shown.class),
            (41, Some(f.spawn), Some(0.0), Some(9))
        );
        let entity = shown_entity(&direct[0]);
        assert_eq!(entity.id, 41);
        assert_eq!(
            shown_profile(&entity),
            ("Alice".to_owned(), 9, 1000.0, vec![41_001, 41_002, 41_003])
        );
        assert_eq!(
            entity.component(0x84),
            Some(&[0x00, 0x01, 0x1e][..]),
            "the stub"
        );
        // Alice is shown Bob the same way.
        let told = drain(&mut to_alice);
        assert_eq!(told.len(), 1);
        assert_eq!(
            shown_profile(&shown_entity(&told[0])),
            ("Bob".to_owned(), 9, 1000.0, vec![42_001, 42_002, 42_003])
        );

        // Alice switches class and turns: Bob gets the ability bar with her ids, then the class.
        // The generic profile's bar is the starter's in every class: her ids stay the entry's.
        f.host.face(SessionId(1), 1.25);
        let switch = f.host.switch_class(&mut f.store, SessionId(1), 6).unwrap();
        assert_eq!(switch.ids.embedded, [41_001, 41_002, 41_003]);
        let told = drain(&mut to_bob);
        assert_eq!(told.len(), 1);
        assert_eq!(protocol::parse_class_update(&told[0]), Some((41, 6)));
        let components = update_components(&told[0]);
        let kinds: Vec<u64> = components.iter().map(|(kind, _)| *kind).collect();
        assert_eq!(kinds, [0x194, 0x14]);
        assert_eq!(components[0].1, entity.component(0x194).unwrap());

        // Alice is hurt; a newcomer sees her current health, class and facing.
        f.host
            .members
            .get_mut(&SessionId(1))
            .unwrap()
            .health
            .as_mut()
            .unwrap()
            .now = 400.0;
        let (_to_carol, direct) = f.join(3, carol, 43);
        let alice_shown = direct
            .iter()
            .find(|m| protocol::parse_player_full_data(m).unwrap().entity == 41)
            .unwrap();
        let shown = protocol::parse_player_full_data(alice_shown).unwrap();
        assert!((shown.yaw.unwrap() - 1.25).abs() < 1e-5, "{shown:?}");
        assert_eq!(
            shown_profile(&shown_entity(alice_shown)),
            ("Alice".to_owned(), 6, 400.0, vec![41_001, 41_002, 41_003])
        );
    }

    #[test]
    fn players_see_each_others_built_entity() {
        use crate::world::content::testing::built;
        use trove_entity::{ComponentView, EntityView, Val};

        // Players troved builds, knights or ice mages of the fixture's body; new ones start as
        // knights and own that class alone, as troved starts the host for built content.
        let content = Arc::new(built::content(built::builder_of(&[0, 6])));
        let mut f =
            Fixture::with_content(Arc::clone(&content) as Arc<dyn WorldEntryContent>, Some(0));
        f.host.set_player_health(Some(1000.0));
        let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
        let (_to_alice, _) = f.join(1, alice, 41);
        let (mut to_bob, direct) = f.join(2, bob, 42);

        // Bob is shown Alice as her own entity without what only she gets: the 130 components in
        // the official order, read whole.
        assert_eq!(direct.len(), 1);
        let blob = shown_blob(&direct[0]);
        let shown = EntityView::parse(&blob).unwrap();
        assert_eq!((shown.kind(), shown.id()), (0, 41));
        let wires: Vec<u64> = OWN_COMPONENTS.iter().map(|(wire, _)| *wire).collect();
        assert_eq!(shown.wires().collect::<Vec<_>>(), wires);
        // 0x14 holds the active class alone: strangers get f2 and f6 of it, and the builder sets
        // no f6 in the own entity either.
        let class = shown.component(0x14).unwrap();
        assert_eq!(
            (class.fields(0), class.field(2)),
            (vec![2], Some(Val::Int(0)))
        );
        // 0x02 holds the current health, not the energy (f5, the owner's alone).
        let health = shown.component(0x02).unwrap();
        assert_eq!(
            (health.fields(0), health.field(22)),
            (vec![22], Some(Val::F64(1000.0)))
        );
        // The name and the social id, the local account id her own entity carries.
        let own = shown.component(0x00).unwrap();
        assert_eq!(own.get(1, 2), Some(Val::Str("Alice".into())));
        assert_eq!(own.get(1, 3), Some(Val::I64(alice.0)));
        // All of it is what the content builds of Alice as the host sees her, with the ids her
        // own entity got.
        let profile = PlayerProfile::new("Alice", 0, f.spawn).with_health(Some(1000.0));
        let ids = OwnIds {
            entity: 41,
            embedded: vec![41_001, 41_002, 41_003],
        };
        assert_eq!(content.others_entity(&profile, &ids, alice.0), Some(blob));

        // The ids of the entities the slots of a bar or class inventory build from prefabs.
        let prefab_ids = |wire: u64, body: &[u8]| -> Vec<u64> {
            let Some(Val::List(slots)) = ComponentView::parse(wire, body).unwrap().field(0) else {
                return Vec::new();
            };
            slots
                .iter()
                .filter_map(|slot| match slot {
                    Val::Obj(obj) => match obj.get(0, 0) {
                        Some(Val::Prefab { id, .. }) => u64::try_from(*id).ok(),
                        _ => None,
                    },
                    _ => None,
                })
                .collect()
        };

        // Alice buys the ice mage. Every entity her own entity embeds gets a fresh id from the
        // counter, as many as the content's players embed, and the purchase reports them.
        f.host.set_entity_ids(EntityIds::new(900_000));
        let bought = f
            .host
            .purchase_class(&mut f.store, SessionId(1), "icemage")
            .unwrap()
            .expect("granted: she owned the knight alone");
        let embedded = content.embedded_entities() as u64;
        let fresh: Vec<u64> = (900_000..900_000 + embedded).collect();
        assert_eq!(
            (bought.wire, bought.key.as_str(), bought.changed),
            (6, "icemage", true)
        );
        assert_eq!(
            bought.ids,
            OwnIds {
                entity: 41,
                embedded: fresh.clone()
            }
        );
        // Bob gets the class switch's components, the ability bar first and the class
        // progression after the class inventory, the animation, the rig and the equipment, as the
        // official update has them; the head's scale last. The bar's five abilities and the
        // weapon are the new entities.
        let told = drain(&mut to_bob);
        assert_eq!(told.len(), 1);
        assert_eq!(protocol::parse_class_update(&told[0]), Some((41, 6)));
        let components = update_components(&told[0]);
        let kinds: Vec<u64> = components.iter().map(|(kind, _)| *kind).collect();
        assert_eq!(kinds, [0x194, 0x1c0, 0x52, 0x50, 0x84, 0x14, 0x178]);
        let named = [
            prefab_ids(0x194, &components[0].1),
            prefab_ids(0x1c0, &components[1].1),
        ]
        .concat();
        assert_eq!(named, fresh[..6]);
        let class = ComponentView::parse(0x14, &components[5].1).unwrap();
        assert_eq!(
            (class.fields(0), class.field(2)),
            (vec![2], Some(Val::Int(6)))
        );
        // Bought again: owned, nothing changes and nobody is told.
        assert_eq!(
            f.host
                .purchase_class(&mut f.store, SessionId(1), "icemage")
                .unwrap(),
            None
        );
        assert!(drain(&mut to_bob).is_empty());
        // A switch back to the knight goes the same way, with fresh ids again.
        let switch = f.host.switch_class(&mut f.store, SessionId(1), 0).unwrap();
        let again: Vec<u64> = (900_000 + embedded..900_000 + 2 * embedded).collect();
        assert_eq!(switch.ids.embedded, again);
        let told = drain(&mut to_bob);
        assert_eq!(told.len(), 1);
        assert_eq!(protocol::parse_class_update(&told[0]), Some((41, 0)));
        let components = update_components(&told[0]);
        let switched: Vec<u64> = components.iter().map(|(kind, _)| *kind).collect();
        assert_eq!(switched, kinds);
        assert_eq!(prefab_ids(0x194, &components[0].1), again[..5]);
        // A switch to the class she has changes nothing: her ids stay, nobody is told.
        let same = f.host.switch_class(&mut f.store, SessionId(1), 0).unwrap();
        assert!(!same.changed);
        assert_eq!(same.ids, switch.ids);
        assert!(drain(&mut to_bob).is_empty());

        // Alice is hurt and turns; a newcomer sees her current health and facing, and the bodies
        // the switch told Bob.
        f.host.face(SessionId(1), 1.25);
        f.host
            .members
            .get_mut(&SessionId(1))
            .unwrap()
            .health
            .as_mut()
            .unwrap()
            .now = 400.0;
        let (_to_carol, direct) = f.join(3, carol, 43);
        let alice_shown = direct
            .iter()
            .find(|m| protocol::parse_player_full_data(m).unwrap().entity == 41)
            .unwrap();
        let shown = protocol::parse_player_full_data(alice_shown).unwrap();
        assert!((shown.yaw.unwrap() - 1.25).abs() < 1e-5, "{shown:?}");
        assert_eq!(shown.class, Some(0));
        let blob = shown_blob(alice_shown);
        let entity = EntityView::parse(&blob).unwrap();
        assert_eq!(
            entity.component(0x02).unwrap().field(22),
            Some(Val::F64(400.0))
        );
        for (kind, body) in &components {
            assert_eq!(
                entity.component(*kind).unwrap().body(),
                body.as_slice(),
                "{kind:#x}"
            );
        }
    }

    #[test]
    fn a_built_player_alone_gets_fresh_ids_for_its_new_class() {
        use crate::world::content::testing::built;

        // Nobody is told of the switch, and the switcher's own update still needs new entities.
        let content = Arc::new(built::content(built::builder_of(&[0, 6])));
        let embedded = content.embedded_entities() as u64;
        let mut f = Fixture::with_content(content, None);
        f.host.set_entity_ids(EntityIds::new(500));
        let alice = f.account("Alice");
        f.join(1, alice, 41);
        let switch = f.host.switch_class(&mut f.store, SessionId(1), 6).unwrap();
        assert!(switch.changed);
        assert_eq!(
            switch.ids,
            OwnIds {
                entity: 41,
                embedded: (500..500 + embedded).collect()
            }
        );
    }

    #[test]
    fn a_full_outbox_drops_movement_and_closes_on_what_must_not_be_missed() {
        let (outbox, mut reader) = outbox();
        let tick = protocol::transform_update(1, [0.0; 3], Some([0.0; 3]), None);
        let mut queued = 0;
        while outbox.push(tick.clone(), Delivery::Lossy) == Pushed::Queued {
            queued += 1;
            assert!(queued <= OUTBOX_MESSAGES, "bounded in messages");
        }
        assert!(reader.queued_bytes() <= OUTBOX_BYTES, "bounded in bytes");
        assert!(!reader.fell_behind().is_cancelled(), "movement is lossy");
        assert_eq!(
            outbox.push(
                protocol::player_full_data(2, Position::new(0.0, 0.0, 0.0), 0.0, None),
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
        // Movement is small enough for the message bound to come first; arrivals and class changes
        // of a generic profile (16 KiB here) meet the byte bound after a few dozen.
        let (outbox, reader) = outbox();
        let large = RawMessage {
            type_id: wire::WorldEntityUpdate::TYPE_ID,
            fields: vec![trove_codec::RawField::bytes(1, vec![0; 16 * 1024])],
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
        f.host.switch_class(&mut f.store, SessionId(2), 7).unwrap();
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
    fn in_a_pvp_world_players_hit_each_other_down_to_a_knockout() {
        let mut f = Fixture::new();
        f.host.set_player_health(Some(1000.0));
        let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
        let (mut to_alice, _) = f.join(1, alice, 41);
        let (mut to_bob, _) = f.join(2, bob, 42);
        // A hidden puppet beside Alice too: never a target of a client's attack.
        let (mut to_carol, _) = f.join_seat(3, carol, 43, Seat::Puppet { visible: false });
        f.step(2, [2.0, 0.0, 0.0]);
        f.step(3, [0.0, 0.0, 2.0]);
        drain(&mut to_alice);
        drain(&mut to_bob);
        drain(&mut to_carol);
        let now = Instant::now();
        // PvE: an ability within reach of Bob does nothing to him.
        assert_eq!(f.host.strike(SessionId(1), Strike::Ability, now), 0);
        assert!(drain(&mut to_bob).is_empty());

        // PvP on: the ability costs Bob twice PVP_HIT_SHARE, half again on a critical hit.
        let hub = f.hub;
        assert!(
            f.host
                .set_pvp(&mut f.store, Actor::server(), hub, true, Some("test"))
                .unwrap()
        );
        assert_eq!(f.host.strike(SessionId(1), Strike::Ability, now), 1);
        let hit = drain_frames(&mut to_bob).remove(0);
        assert_eq!(
            names(&hit),
            ["SetHealthLocal", "DamageReceived", "CancelFishing"]
        );
        let (entity, health) = set_health(&hit[0]).unwrap();
        assert_eq!(entity, 42);
        assert!(health == 840 || health == 760, "{health}");
        assert_eq!(
            names(&drain_frames(&mut to_alice).remove(0)),
            [
                "SetHealthLocal",
                "DamageReceived",
                "CancelFishing",
                "QueueCombatText",
                "OnDamageDealt"
            ]
        );
        // The hidden puppet sees Bob's hit, as puppets see everyone, but takes none.
        assert!(
            drain(&mut to_carol)
                .iter()
                .all(|message| set_health(message).is_none_or(|(entity, _)| entity != 43)),
            "the hidden puppet was not hit"
        );

        // More hits until a knockout: Bob's health shows 1, then comes back in full, and he is
        // sent to the spawn.
        let mut knocked_out = false;
        for _ in 0..10 {
            f.host.strike(SessionId(1), Strike::Ability, now);
            let frames = drain_frames(&mut to_bob);
            if frames.len() == 2 {
                assert_eq!(set_health(&frames[0][0]), Some((42, 1)));
                let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
                assert_eq!(
                    names(&frames[1]),
                    [update.as_str(), "SetHealthLocal", "TeleportTo"]
                );
                assert_eq!(set_health(&frames[1][1]), Some((42, 1000)));
                knocked_out = true;
                break;
            }
        }
        assert!(knocked_out, "no knockout within ten hits");

        // The switch is stored: a restarted host has it; switched off, hits stop.
        let content = tables::placeholder();
        let classes = ClassNumbering::observed(&content.classes);
        let (again, _) =
            WorldHost::start(&mut f.store, content, minimal(), classes, None, None, None).unwrap();
        assert!(again.pvp(hub));
        assert!(
            f.host
                .set_pvp(&mut f.store, Actor::server(), hub, false, None)
                .unwrap()
        );
        drain(&mut to_bob);
        assert_eq!(f.host.strike(SessionId(1), Strike::Ability, now), 0);
        assert!(drain(&mut to_bob).is_empty());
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

    // ----- block edits ---------------------------------------------------------------------

    /// The placeholder palette's colour block, as a held item names it.
    const PLAZA_ITEM: &str = "placeable/block/color/placeholder_plaza";

    fn place(pos: [i32; 3]) -> BuildRequest {
        BuildRequest::Place {
            pos,
            item: bytes::Bytes::from_static(PLAZA_ITEM.as_bytes()),
        }
    }

    /// The cells of the block changes on `session`'s map-data connection: (block, override).
    fn changed(f: &mut Fixture, session: u64) -> Vec<([i32; 3], CellOverride)> {
        let map = f.maps.get_mut(&session).unwrap();
        drain(map)
            .iter()
            .filter_map(protocol::parse_block_change)
            .flat_map(|(corner, cells)| {
                cells.into_iter().map(move |cell| {
                    let i = i32::from(cell.cell);
                    let pos = [
                        corner[0] + i % 16,
                        corner[1] + i / 256,
                        corner[2] + i / 16 % 16,
                    ];
                    (pos, cell)
                })
            })
            .collect()
    }

    /// One `MAPDATA_BLOCK_DAMAGE`: block, amount, maximum health, hitter.
    type Damage = ([i32; 3], i32, Option<u32>, Option<u64>);

    /// The block damage on `session`'s map-data connection.
    fn damaged(f: &mut Fixture, session: u64) -> Vec<Damage> {
        let map = f.maps.get_mut(&session).unwrap();
        drain(map)
            .iter()
            .filter_map(|message| wire::MapdataBlockDamage::from_raw(message).ok())
            .map(|d| {
                let pos = [d.x, d.y, d.z].map(|v| v.unwrap_or(0));
                (pos, d.amount.unwrap_or(0), d.max_health, d.actor_entity_id)
            })
            .collect()
    }

    use crate::protocol::CellOverride;

    /// A cell as the test reads it back: kind, whole data word, light.
    fn cell_of(change: &CellOverride) -> (u16, u32, u16) {
        (change.kind, change.data, change.light)
    }

    #[test]
    fn placed_and_broken_blocks_reach_every_player_and_refusals_only_the_editor() {
        let mut f = Fixture::new();
        let (alice, bob) = (f.account("Alice"), f.account("Bob"));
        f.join(1, alice, 41);
        f.join(2, bob, 42);
        let now = Instant::now();
        // Outside the protected plaza (x 47 to 79), on the flat ground (top at y 84).
        f.step(1, [40.0, 0.0, 0.0]);
        let target = [105, 85, 64];
        f.host.build(&mut f.store, SessionId(1), place(target), now);
        for session in [1, 2] {
            let cells = changed(&mut f, session);
            assert_eq!(cells.len(), 1, "session {session}");
            assert_eq!(cells[0].0, target);
            // The whole data word: the colour block's value 0x808080.
            assert_eq!((cells[0].1.kind, cells[0].1.data), (24, 0x80_8080));
        }
        // Placing into a block is refused: the editor gets the block back, Bob nothing.
        f.host.build(&mut f.store, SessionId(1), place(target), now);
        let cells = changed(&mut f, 1);
        assert_eq!(cells.len(), 1);
        assert_eq!(
            cell_of(&cells[0].1),
            (24, 0x80_8080, 0),
            "the whole data word"
        );
        assert!(changed(&mut f, 2).is_empty());
        // The block tool takes it away: air with sky light for both.
        f.host.build(
            &mut f.store,
            SessionId(1),
            BuildRequest::Destroy { pos: target },
            now,
        );
        for session in [1, 2] {
            let cells = changed(&mut f, session);
            assert_eq!(cells.len(), 1);
            assert_eq!(cell_of(&cells[0].1), (0, 0, build::AIR_LIGHT));
        }
        // Inside the plaza: refused, the editor alone gets the cell back.
        f.step(1, [0.0, 0.0, 0.0]);
        let plaza = [64, 85, 66];
        f.host.build(&mut f.store, SessionId(1), place(plaza), now);
        let cells = changed(&mut f, 1);
        assert_eq!(cells.len(), 1);
        assert_eq!((cells[0].0, cells[0].1.kind), (plaza, 0));
        assert!(changed(&mut f, 2).is_empty());
        let floor = [64, 84, 66];
        f.host.build(
            &mut f.store,
            SessionId(1),
            BuildRequest::Destroy { pos: floor },
            now,
        );
        let cells = changed(&mut f, 1);
        assert_eq!(cells.len(), 1);
        assert_ne!(cells[0].1.kind, 0, "the plaza's floor comes back");
        assert!(changed(&mut f, 2).is_empty());
        // Out of reach, or an item that places no block: refused alike.
        f.host
            .build(&mut f.store, SessionId(1), place([63 + 30, 85, 64]), now);
        f.host.build(
            &mut f.store,
            SessionId(1),
            BuildRequest::Place {
                pos: [64, 85, 66],
                item: bytes::Bytes::from_static(b"placeable/crafting/forge_basic"),
            },
            now,
        );
        assert_eq!(changed(&mut f, 1).len(), 2);
        assert!(changed(&mut f, 2).is_empty());
        assert_eq!(f.host.registry().instance(f.hub).unwrap().edit_count(), 1);
    }

    #[test]
    fn damaged_blocks_regrow_unless_they_go() {
        let mut f = Fixture::new();
        let (alice, bob) = (f.account("Alice"), f.account("Bob"));
        f.join(1, alice, 41);
        f.join(2, bob, 42);
        f.step(1, [40.0, 0.0, 0.0]);
        let start = Instant::now();
        let ground = [104, 84, 64];
        let air = [104, 90, 64];
        f.host.build(
            &mut f.store,
            SessionId(1),
            BuildRequest::Damage {
                positions: vec![ground, air],
            },
            start,
        );
        let hit = (
            ground,
            build::HIT_DAMAGE as i32,
            Some(build::BLOCK_MAX_HEALTH),
            Some(41),
        );
        for session in [1, 2] {
            assert_eq!(damaged(&mut f, session), [hit], "air takes no damage");
        }
        // Another hit 3 s later, then 5 s of quiet: the whole damage regrows in one step, to
        // both, without maximum or hitter.
        let later = start + Duration::from_secs(3);
        f.host.build(
            &mut f.store,
            SessionId(1),
            BuildRequest::Damage {
                positions: vec![ground],
            },
            later,
        );
        for session in [1, 2] {
            assert_eq!(damaged(&mut f, session).len(), 1);
        }
        f.host.think(start + build::REGROW_AFTER);
        assert!(
            damaged(&mut f, 1).is_empty(),
            "five seconds after the last hit"
        );
        f.host.think(later + build::REGROW_AFTER);
        let regrowth = (ground, -2 * build::HIT_DAMAGE as i32, None, None);
        for session in [1, 2] {
            assert_eq!(damaged(&mut f, session), [regrowth]);
        }
        // A block hit and then taken away does not regrow.
        f.host.build(
            &mut f.store,
            SessionId(1),
            BuildRequest::Damage {
                positions: vec![ground],
            },
            later,
        );
        f.host.build(
            &mut f.store,
            SessionId(1),
            BuildRequest::Destroy { pos: ground },
            later,
        );
        damaged(&mut f, 1);
        f.host.think(later + 2 * build::REGROW_AFTER);
        assert!(damaged(&mut f, 1).is_empty());
        assert_eq!(changed(&mut f, 2).len(), 1, "Bob saw it go");
    }

    #[test]
    fn stored_edits_reach_players_who_enter_after_a_restart() {
        let mut f = Fixture::new();
        let alice = f.account("Alice");
        f.join(1, alice, 41);
        f.step(1, [40.0, 0.0, 0.0]);
        let now = Instant::now();
        let (kept, gone) = ([105, 85, 64], [104, 84, 64]);
        f.host.build(&mut f.store, SessionId(1), place(kept), now);
        f.host.build(
            &mut f.store,
            SessionId(1),
            BuildRequest::Destroy { pos: gone },
            now,
        );
        f.host.leave(&mut f.store, SessionId(1));
        f.host.flush_all(&mut f.store).unwrap();
        // A new host on the same store, as after a restart.
        let content = tables::placeholder();
        let classes = ClassNumbering::observed(&content.classes);
        let (host, _) =
            WorldHost::start(&mut f.store, content, minimal(), classes, None, None, None).unwrap();
        f.host = host;
        let bob = f.account("Bob");
        f.join(2, bob, 42);
        let mut cells = changed(&mut f, 2);
        cells.sort_by_key(|(pos, _)| *pos);
        assert_eq!(cells.len(), 2);
        assert_eq!((cells[0].0, cells[0].1.kind), (gone, 0));
        assert_eq!(
            (cells[1].0, cell_of(&cells[1].1)),
            (kept, (24, 0x80_8080, 0))
        );
    }

    #[test]
    fn with_the_entrys_columns_a_refusal_puts_the_captured_cell_back() {
        let columns = HubColumns::from_entry(&columns::tests::sample_entry()).unwrap();
        let mut f = Fixture::start(Some(MapStream {
            columns: Arc::new(columns),
            settings: None,
        }));
        // Without streaming the hub keeps its bounds, and stands on the columns' ground.
        let instance = f.host.registry().instance(f.hub).unwrap();
        let (min, max) = trove_world::provisional::HUB_BOUNDS;
        assert_eq!(instance.config().bounds, Aabb::from_corners(min, max));
        assert_eq!(f.spawn[1], 41.0);
        let alice = f.account("Alice");
        f.join(1, alice, 41);
        let now = Instant::now();
        // The plaza's grass: refused, the captured grass comes back (kind 2, its data).
        f.host.build(
            &mut f.store,
            SessionId(1),
            BuildRequest::Destroy { pos: [63, 40, 64] },
            now,
        );
        let cells = changed(&mut f, 1);
        assert_eq!(cells.len(), 1);
        assert_eq!(cell_of(&cells[0].1), (2, 0x0001_0000, 0));
        // Air above it, and the stone below, the same way.
        f.host
            .build(&mut f.store, SessionId(1), place([63, 41, 64]), now);
        f.host.build(
            &mut f.store,
            SessionId(1),
            BuildRequest::Destroy { pos: [62, 38, 64] },
            now,
        );
        let cells = changed(&mut f, 1);
        assert_eq!(cell_of(&cells[0].1), (0, 0, build::AIR_LIGHT));
        // The captured stone comes back whole (the synthetic column's word 0x0001_0203).
        assert_eq!(cell_of(&cells[1].1), (3, 0x0001_0203, 0));
    }

    #[test]
    fn a_probe_reaches_its_player_alone_in_front_of_it() {
        let mut f = Fixture::new();
        let (alice, bob) = (f.account("Alice"), f.account("Bob"));
        f.join(1, alice, 41);
        f.join(2, bob, 42);
        let probe = Cell {
            kind: 2,
            data: 1 << 16,
            light: 0,
        };
        // Facing +z (yaw 0): 2 blocks ahead, 1 up.
        let at = f.host.probe(alice, probe).unwrap();
        let [sx, sy, sz] = f.spawn.map(|v| v.floor() as i32);
        assert_eq!(at, [sx, sy + 1, sz + 2]);
        let cells = changed(&mut f, 1);
        assert_eq!(cells.len(), 1);
        assert_eq!((cells[0].0, cell_of(&cells[0].1)), (at, (2, 1 << 16, 0)));
        assert!(changed(&mut f, 2).is_empty());
        // Facing +x.
        f.host.face(SessionId(1), std::f32::consts::FRAC_PI_2);
        assert_eq!(f.host.probe(alice, probe), Some([sx + 2, sy + 1, sz]));
        assert_eq!(f.host.registry().instance(f.hub).unwrap().edit_count(), 0);
        f.host.leave(&mut f.store, SessionId(1));
        assert_eq!(f.host.probe(alice, probe), None);
    }

    // ----- placed objects (W7) ---------------------------------------------------------------

    /// The placeholder's crafting station item, the prefab its object is spawned from, and its
    /// decoration item, spawned from itself.
    const STATION_ITEM: &str = tables::PLACEHOLDER_OBJECTS[0].0;
    const STATION: &str = tables::PLACEHOLDER_OBJECTS[0].1;
    const PLANT_ITEM: &str = tables::PLACEHOLDER_OBJECTS[1].0;

    fn place_object(item: &'static str, pos: [i32; 3], orientation: i64) -> BuildRequest {
        BuildRequest::PlaceObject {
            pos,
            item: bytes::Bytes::from_static(item.as_bytes()),
            orientation,
        }
    }

    /// The placed objects shown and taken away in `messages`: their spawns, and the entities
    /// taken away.
    fn objects_in(messages: &[RawMessage]) -> (Vec<protocol::ShownObject>, Vec<u64>) {
        let spawns = messages
            .iter()
            .filter_map(protocol::parse_object_spawn)
            .collect();
        let gone = messages
            .iter()
            .filter_map(protocol::parse_object_despawn)
            .collect();
        (spawns, gone)
    }

    /// The audit rows of world actions, oldest first: action and note.
    fn world_audit(store: &mut Store) -> Vec<(String, String)> {
        store
            .audit()
            .tail(100, Some("world."))
            .unwrap()
            .into_iter()
            .map(|row| (row.action, row.note.unwrap_or_default()))
            .collect()
    }

    /// A blueprint entity record naming `path` in its field 6, the usual form.
    fn record(pos: [i32; 3], path: &str) -> trove_content::blueprint::BlueprintEntity {
        let mut data = vec![0x68, u8::try_from(path.len()).unwrap()];
        data.extend_from_slice(path.as_bytes());
        data.push(0x1E);
        trove_content::blueprint::BlueprintEntity { pos, data }
    }

    #[test]
    fn placed_objects_reach_every_player_and_their_owner_breaks_them() {
        let mut f = Fixture::new();
        let (alice, bob) = (f.account("Alice"), f.account("Bob"));
        let (mut to_alice, _) = f.join(1, alice, 41);
        let (mut to_bob, _) = f.join(2, bob, 42);
        // Outside the protected plaza (x 47 to 79), on the flat ground (top at y 84).
        f.step(1, [40.0, 0.0, 0.0]);
        drain(&mut to_alice);
        drain(&mut to_bob);
        let now = Instant::now();
        let cell = [105, 85, 64];
        f.host.build(
            &mut f.store,
            SessionId(1),
            place_object(STATION_ITEM, cell, 1),
            now,
        );
        // Its spawn reaches both, the placer too: the station's world entity on the cell's floor
        // centre, turned a quarter.
        let (spawns, _) = objects_in(&drain(&mut to_alice));
        assert_eq!(spawns.len(), 1);
        let station = spawns[0].clone();
        assert_eq!(station.asset_path.as_deref(), Some(STATION));
        assert_eq!(station.position, Some([105.5, 85.0, 64.5]));
        let yaw = station.yaw.unwrap().rem_euclid(std::f32::consts::TAU);
        assert!(
            (yaw - 3.0 * std::f32::consts::FRAC_PI_2).abs() < 1e-5,
            "{yaw}"
        );
        assert_eq!(
            objects_in(&drain(&mut to_bob)).0,
            std::slice::from_ref(&station)
        );
        assert!(
            changed(&mut f, 1).is_empty(),
            "no block change for an object"
        );
        let stored = f.store.objects().list(f.hub).unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(
            (stored[0].pos, stored[0].rotation, stored[0].owner),
            (cell, 1, Some(alice))
        );

        // Its cell is taken: a block placed there is refused, the editor gets air back.
        f.host.build(&mut f.store, SessionId(1), place(cell), now);
        let cells = changed(&mut f, 1);
        assert_eq!(cells.len(), 1);
        assert_eq!((cells[0].0, cells[0].1.kind), (cell, 0));
        // Out of reach, in the plaza, or an item that places no object: refused alike, the
        // placer gets the cell back, nobody a spawn.
        for (item, pos) in [
            (STATION_ITEM, [140, 85, 64]),
            (STATION_ITEM, [64, 85, 66]),
            ("placeable/crafting/forge_basic", [106, 85, 64]),
        ] {
            f.host
                .build(&mut f.store, SessionId(1), place_object(item, pos, 0), now);
            let cells = changed(&mut f, 1);
            assert_eq!((cells.len(), cells[0].0), (1, pos), "{item}");
        }
        assert!(objects_in(&drain(&mut to_alice)).0.is_empty());

        // Bob may not take it: his break and his hit leave it.
        f.step(2, [41.0, 0.0, 1.0]);
        drain(&mut to_alice);
        drain(&mut to_bob);
        f.host.build(
            &mut f.store,
            SessionId(2),
            BuildRequest::Destroy { pos: cell },
            now,
        );
        f.host.build(
            &mut f.store,
            SessionId(2),
            BuildRequest::Damage {
                positions: vec![cell],
            },
            now,
        );
        assert!(objects_in(&drain(&mut to_alice)).1.is_empty());
        assert!(damaged(&mut f, 1).is_empty());
        assert_eq!(f.store.objects().list(f.hub).unwrap().len(), 1);

        // Alice wears it down with the block tool, both see the hits, and it goes when worn out:
        // a despawn on the world connections, air on the map-data ones.
        for _ in 0..3 {
            f.host.build(
                &mut f.store,
                SessionId(1),
                BuildRequest::Damage {
                    positions: vec![cell],
                },
                now,
            );
            for session in [1, 2] {
                let hits = damaged(&mut f, session);
                assert_eq!(hits, [(cell, 60, Some(200), Some(41))]);
            }
        }
        f.host.build(
            &mut f.store,
            SessionId(1),
            BuildRequest::Damage {
                positions: vec![cell],
            },
            now,
        );
        for session in [1, 2] {
            let map = drain(f.maps.get_mut(&session).unwrap());
            assert!(
                map.iter()
                    .any(|m| m.type_id == wire::MapdataBlockDamage::TYPE_ID)
            );
            let kinds: Vec<u16> = map
                .iter()
                .filter_map(protocol::parse_block_change)
                .flat_map(|(_, cells)| cells.into_iter().map(|cell| cell.kind))
                .collect();
            assert_eq!(kinds, [0], "the cell as air");
        }
        for reader in [&mut to_alice, &mut to_bob] {
            assert_eq!(objects_in(&drain(reader)).1, [station.entity]);
        }
        assert!(f.store.objects().list(f.hub).unwrap().is_empty());
        assert_eq!(f.host.registry().instance(f.hub).unwrap().object_count(), 0);
        // A player's placement and pick-up are not audited.
        assert!(
            world_audit(&mut f.store)
                .iter()
                .all(|(action, _)| !action.contains("objects"))
        );
        // The cell is free again.
        f.host.build(&mut f.store, SessionId(1), place(cell), now);
        assert_eq!(changed(&mut f, 2).len(), 1);
    }

    #[test]
    fn objects_outlive_a_restart_reach_newcomers_and_admins_take_anyones() {
        let mut f = Fixture::new();
        let (alice, bob) = (f.account("Alice"), f.account("Bob"));
        f.join(1, alice, 41);
        f.step(1, [40.0, 0.0, 0.0]);
        let now = Instant::now();
        let plant = [105, 85, 64];
        f.host.build(
            &mut f.store,
            SessionId(1),
            place_object(PLANT_ITEM, plant, 0),
            now,
        );
        f.host.leave(&mut f.store, SessionId(1));
        // A new host on the same store, as after a restart; Bob is an admin.
        let content = tables::placeholder();
        let classes = ClassNumbering::observed(&content.classes);
        let (host, _) =
            WorldHost::start(&mut f.store, content, minimal(), classes, None, None, None).unwrap();
        f.host = host;
        f.host.set_admins([bob]);
        f.host.set_entity_ids(EntityIds::new(500_000));
        assert!(matches!(
            f.host.pickup(&mut f.store, bob),
            Err(PickupRefusal::NotInWorld)
        ));
        // Entering, Bob is shown the plant after the players present: unturned, from its item.
        let (mut to_bob, direct) = f.join(2, bob, 42);
        let (spawns, _) = objects_in(&direct);
        assert_eq!(spawns.len(), 1);
        assert_eq!(spawns[0].asset_path.as_deref(), Some(PLANT_ITEM));
        assert_eq!(spawns[0].position, Some([105.5, 85.0, 64.5]));
        assert_eq!(spawns[0].yaw, None);
        assert_eq!(spawns[0].entity, 500_000, "from the shared counter");

        // !pickup takes the nearest within reach, audited as the server naming the account.
        assert!(matches!(
            f.host.pickup(&mut f.store, bob),
            Err(PickupRefusal::NothingNear)
        ));
        f.step(2, [40.0, 0.0, 2.0]);
        drain(&mut to_bob);
        let picked = f.host.pickup(&mut f.store, bob).unwrap();
        assert_eq!(
            picked,
            PickedUp {
                path: PLANT_ITEM.to_owned(),
                cell: plant,
            }
        );
        assert_eq!(objects_in(&drain(&mut to_bob)).1, [500_000]);
        assert!(f.store.objects().list(f.hub).unwrap().is_empty());
        let picked_note = format!(
            "picked up in chat by account:{}; 1 removed, 0 missing",
            bob.0
        );
        assert_eq!(
            world_audit(&mut f.store).pop(),
            Some(("world.remove_objects".to_owned(), picked_note))
        );

        // Alice places a station again; Bob, an admin, breaks it with the block tool.
        let (mut to_alice, _) = f.join(1, alice, 43);
        f.step(1, [40.0, 0.0, 0.0]);
        f.host.build(
            &mut f.store,
            SessionId(1),
            place_object(STATION_ITEM, plant, 2),
            now,
        );
        let (spawns, _) = objects_in(&drain(&mut to_alice));
        assert_eq!(spawns.len(), 1);
        assert_eq!(spawns[0].entity, 500_001, "a new id for a new object");
        f.host.build(
            &mut f.store,
            SessionId(2),
            BuildRequest::Destroy { pos: plant },
            now,
        );
        assert_eq!(objects_in(&drain(&mut to_alice)).1, [500_001]);
        let broken_note = format!(
            "broken with the block tool by account:{}; 1 removed, 0 missing",
            bob.0
        );
        assert_eq!(
            world_audit(&mut f.store).pop(),
            Some(("world.remove_objects".to_owned(), broken_note))
        );
    }

    #[test]
    fn objects_in_columns_not_yet_sent_follow_their_column() {
        let settings = MapStreamSettings {
            radius: 64,
            unload: false,
        };
        let mut f = Fixture::streaming(settings);
        let (alice, bob) = (f.account("Alice"), f.account("Bob"));
        let (mut to_alice, _) = f.join(1, alice, 41);
        let (mut to_bob, _) = f.join(2, bob, 42);
        // Alice streams every column within 64 blocks and walks east, out of the plaza.
        for _ in 0..12 {
            f.step(1, [0.0, 0.0, 0.0]);
        }
        f.step(1, [25.0, 0.0, 0.0]);
        drain(&mut to_alice);
        drain(&mut to_bob);
        // On the entry's ground (top at 40), in the column (80, 64): Bob has only the entry's.
        let cell = [90, 41, 64];
        f.host.build(
            &mut f.store,
            SessionId(1),
            place_object(STATION_ITEM, cell, 0),
            Instant::now(),
        );
        let (spawns, _) = objects_in(&drain(&mut to_alice));
        assert_eq!(spawns.len(), 1);
        assert!(
            objects_in(&drain(&mut to_bob)).0.is_empty(),
            "not Bob's column yet"
        );
        // Bob's columns stream in: the station follows its column.
        let mut shown = Vec::new();
        for _ in 0..12 {
            f.step(2, [0.0, 0.0, 0.0]);
            shown.extend(objects_in(&drain(&mut to_bob)).0);
        }
        assert_eq!(shown, spawns);
    }

    #[test]
    fn a_stamps_entities_become_objects_and_unstamp_takes_them_away() {
        let mut f = Fixture::new();
        let alice = f.account("Alice");
        let (mut to_alice, _) = f.join(1, alice, 41);
        f.step(1, [40.0, 0.0, 0.0]);
        drain(&mut to_alice);
        let voxel = |pos, block_type, flags| trove_content::blueprint::Voxel {
            pos,
            block_type,
            colour: trove_content::blueprint::Colour {
                r: 200,
                g: 30,
                b: 30,
            },
            flags,
        };
        let hut = Blueprint {
            version: 5,
            origin: Some([0, 0, 0]),
            bounds: None,
            voxels: vec![
                voxel([0, 0, 0], 21, 0),
                voxel([1, 0, 0], 5, 8),
                voxel([0, 0, 1], 4, 0),
            ],
            entities: vec![
                record([1, 0, 0], STATION),
                record([0, 0, 1], "placeable/deco/not_installed"),
                trove_content::blueprint::BlueprintEntity {
                    pos: [0, 0, 0],
                    data: vec![0x1E],
                },
            ],
        };
        let installed = |path: &str| path != "placeable/deco/not_installed";
        let stamped = f
            .host
            .stamp(
                &mut f.store,
                alice,
                "hut",
                &hut,
                Some(QuarterTurn::R0),
                &installed,
            )
            .unwrap();
        // The admin's feet at (103, 85, 64): the hut 2 blocks ahead, from (103, 85, 66).
        assert_eq!(stamped.origin, [103, 85, 66]);
        assert_eq!(
            (stamped.changed, stamped.objects, stamped.objects_left),
            (1, 1, 2)
        );
        let (spawns, _) = objects_in(&drain(&mut to_alice));
        assert_eq!(spawns.len(), 1);
        assert_eq!(spawns[0].asset_path.as_deref(), Some(STATION));
        // On its anchor's cell, turned by the anchor's w bits 3 and 4 (1).
        assert_eq!(spawns[0].position, Some([104.5, 85.0, 66.5]));
        assert!(spawns[0].yaw.is_some());
        let stored = f.store.objects().list(f.hub).unwrap();
        assert_eq!((stored.len(), stored[0].owner), (1, None), "the server's");

        let unstamped = f.host.unstamp(&mut f.store, alice).unwrap();
        assert_eq!((unstamped.restored, unstamped.objects), (1, 1));
        assert_eq!(objects_in(&drain(&mut to_alice)).1, [spawns[0].entity]);
        assert!(f.store.objects().list(f.hub).unwrap().is_empty());
        let actions: Vec<String> = world_audit(&mut f.store)
            .into_iter()
            .map(|(action, _)| action)
            .filter(|action| action.contains("stamp") || action.contains("objects"))
            .collect();
        assert_eq!(
            actions,
            [
                "world.stamp",
                "world.place_objects",
                "world.unstamp",
                "world.remove_objects"
            ]
        );
    }

    /// The synthetic entry with the plaza column of [`columns::tests::plaza_message`] at the
    /// spawn's (48, 64): owned by 1, kind 23 and bit 30 on its ground layer.
    fn plaza_entry() -> Vec<RawMessage> {
        let mut entry = columns::tests::sample_entry();
        entry[2] = columns::tests::plaza_message(48, 64);
        entry
    }

    /// Movement ticks of `session`'s player at `at` (from the spawn) until streaming settles;
    /// the columns it was sent.
    fn stream_at(f: &mut Fixture, session: u64, at: [f32; 3]) -> Vec<(i32, i32)> {
        let mut got = Vec::new();
        let mut unloaded = Vec::new();
        for _ in 0..8 {
            f.step(session, at);
            let frames = drain_frames(f.maps.get_mut(&session).unwrap());
            got.extend(streamed(frames, &mut unloaded));
        }
        got
    }

    /// Map columns by origin, in the order they came.
    type SentColumns = Vec<((i32, i32), RawMessage)>;

    /// The map columns in `frames`, in order, and the blocks of the block changes, each with how
    /// many columns came before it.
    fn columns_and_edits(frames: Vec<Vec<RawMessage>>) -> (SentColumns, Vec<(usize, [i32; 3])>) {
        let (mut columns, mut edits) = (Vec::new(), Vec::new());
        for message in frames.into_iter().flatten() {
            if let Ok(column) = wire::WorldMapData::from_raw(&without_owner(&message)) {
                columns.push(((column.x.unwrap_or(0), column.z.unwrap_or(0)), message));
            } else if let Some((corner, cells)) = protocol::parse_block_change(&message) {
                for cell in cells {
                    let i = i32::from(cell.cell);
                    let pos = [
                        corner[0] + i % 16,
                        corner[1] + i / 256,
                        corner[2] + i / 16 % 16,
                    ];
                    edits.push((columns.len(), pos));
                }
            }
        }
        (columns, edits)
    }

    /// A `WORLD_MAP_DATA` without its owner, for the typed view.
    fn without_owner(message: &RawMessage) -> RawMessage {
        let mut message = message.clone();
        message.fields.retain(|field| field.num != 4);
        message
    }

    #[test]
    fn a_protection_switch_sends_every_held_column_again_with_its_edits() {
        let entry = plaza_entry();
        let settings = MapStreamSettings {
            radius: 32,
            unload: false,
        };
        let mut f = Fixture::with_entry(&entry, Some(settings));
        let (alice, bob) = (f.account("Alice"), f.account("Bob"));
        f.join(1, alice, 41);
        f.join_seat(2, bob, 42, Seat::Puppet { visible: true });
        // Alice walks east, places a block there and comes back: she holds every column within
        // 32 blocks of both places.
        let mut held: HashSet<(i32, i32)> = ENTRY.into_iter().collect();
        held.extend(stream_at(&mut f, 1, [40.0, 0.0, 0.0]));
        let placed = [105, 41, 64];
        f.host
            .build(&mut f.store, SessionId(1), place(placed), Instant::now());
        assert_eq!(changed(&mut f, 1).len(), 1);
        held.extend(stream_at(&mut f, 1, [0.0, 0.0, 0.0]));
        assert!(held.contains(&(96, 64)) && held.contains(&(48, 64)));
        assert_eq!(
            held.len(),
            25 + 15,
            "two squares of 5 x 5 columns, two apart"
        );

        // Protection off: stored, and the nearest columns go out at once.
        let hub = f.hub;
        assert!(
            f.host
                .set_protection(&mut f.store, Actor::server(), hub, false, None)
                .unwrap()
        );
        assert!(!f.host.protection(hub));
        let map = f.maps.get_mut(&1).unwrap();
        let (first, mut edits) = columns_and_edits(drain_frames(map));
        assert_eq!(first.len(), columns::COLUMNS_PER_FRAME);
        assert_eq!(first[0].0, (48, 64), "her own column first");
        // The rest with the next movement ticks, a batch each, until every one came once.
        let mut again = first;
        for _ in 0..6 {
            f.step(1, [0.0, 0.0, 0.0]);
            let (columns, more) = columns_and_edits(drain_frames(f.maps.get_mut(&1).unwrap()));
            edits.extend(more.into_iter().map(|(at, pos)| (at + again.len(), pos)));
            again.extend(columns);
        }
        let origins: Vec<(i32, i32)> = again.iter().map(|(origin, _)| *origin).collect();
        let distinct: HashSet<(i32, i32)> = origins.iter().copied().collect();
        assert_eq!(origins.len(), distinct.len(), "each once");
        assert_eq!(distinct, held);
        // In the open variant: no owner anywhere, the plaza opened.
        let hub_map = f.host.hub_map().unwrap();
        for (origin, message) in &again {
            assert_eq!(
                message,
                &hub_map.columns().column(*origin, true),
                "{origin:?}"
            );
            assert!(message.field(4).is_none());
        }
        assert_ne!(again[0].1, entry[2]);
        // The stored edit came again after its column (96, 64).
        let column = origins.iter().position(|&o| o == (96, 64)).unwrap();
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].1, placed);
        assert!(edits[0].0 > column, "{edits:?} after {column}");

        // Protection on again: the protected variant, the plaza column as captured.
        assert!(
            f.host
                .set_protection(&mut f.store, Actor::server(), hub, true, None)
                .unwrap()
        );
        let (back, _) = columns_and_edits(drain_frames(f.maps.get_mut(&1).unwrap()));
        assert_eq!(back[0], ((48, 64), entry[2].clone()));
        for _ in 0..6 {
            f.step(1, [0.0, 0.0, 0.0]);
        }
        drain_frames(f.maps.get_mut(&1).unwrap());
        // The same switch again changes nothing and sends nothing.
        assert!(
            !f.host
                .set_protection(&mut f.store, Actor::server(), hub, true, None)
                .unwrap()
        );
        f.step(1, [0.0, 0.0, 0.0]);
        assert!(drain_frames(f.maps.get_mut(&1).unwrap()).is_empty());
        let actions: Vec<String> = world_audit(&mut f.store)
            .into_iter()
            .map(|(action, note)| format!("{action}: {note}"))
            .filter(|row| row.starts_with("world.protection"))
            .collect();
        assert_eq!(
            actions,
            [
                "world.protection: protection off",
                "world.protection: protection on"
            ]
        );
    }

    #[test]
    fn without_streaming_the_entrys_columns_come_again_and_refusals_follow_the_switch() {
        let entry = plaza_entry();
        let mut f = Fixture::with_entry(&entry, None);
        let alice = f.account("Alice");
        f.join(1, alice, 41);
        // A refused edit on the plaza (the protected centre) puts its captured cell back.
        let plaza = [55, 40, 66];
        let destroy = BuildRequest::Destroy { pos: plaza };
        f.host
            .build(&mut f.store, SessionId(1), destroy.clone(), Instant::now());
        assert_eq!(cell_of(&changed(&mut f, 1)[0].1), (23, 0x6012_3456, 0));

        // Protection off: the entry's four columns come again at once, opened.
        let hub = f.hub;
        f.host
            .set_protection(&mut f.store, Actor::server(), hub, false, None)
            .unwrap();
        let (again, edits) = columns_and_edits(drain_frames(f.maps.get_mut(&1).unwrap()));
        let origins: HashSet<(i32, i32)> = again.iter().map(|(origin, _)| *origin).collect();
        assert_eq!(origins, ENTRY.into_iter().collect());
        assert!(edits.is_empty(), "no stored edits");
        assert!(again.iter().all(|(_, message)| message.field(4).is_none()));
        // The same refusal now puts the plaza back opened.
        f.host
            .build(&mut f.store, SessionId(1), destroy, Instant::now());
        assert_eq!(cell_of(&changed(&mut f, 1)[0].1), (24, 0x2012_3456, 0));
    }

    #[test]
    fn a_switch_while_a_player_entered_reaches_it_at_its_join() {
        let mut f = Fixture::with_entry(&plaza_entry(), None);
        let hub = f.hub;
        f.host
            .set_protection(&mut f.store, Actor::server(), hub, false, None)
            .unwrap();
        // Alice's entry went out protected, before the switch; Bob's after it, opened.
        let joined = |f: &mut Fixture, session: u64, name: &str, sent_open: bool| {
            let account = f.account(name);
            let (outbox, _reader) = outbox();
            let (map, mut map_reader) = map_outbox();
            map_reader.entry_sent(sent_open);
            f.host
                .join(
                    &mut f.store,
                    Join {
                        world: hub,
                        session: SessionId(session),
                        account,
                        entity: EntityId(40 + session),
                        outbox,
                        map: Some(map),
                        seat: Seat::Client,
                        embedded: Vec::new(),
                        shown_name: None,
                    },
                )
                .unwrap();
            columns_and_edits(drain_frames(&mut map_reader)).0
        };
        let again = joined(&mut f, 1, "Alice", false);
        assert_eq!(again.len(), ENTRY.len());
        assert!(again.iter().all(|(_, message)| message.field(4).is_none()));
        assert!(joined(&mut f, 2, "Bob", true).is_empty());
    }

    #[test]
    fn the_protection_command_reports_and_switches_the_players_world() {
        let mut f = Fixture::new();
        let alice = f.account("Alice");
        assert!(matches!(
            f.host.protection_command(&mut f.store, alice, None),
            Err(SwitchRefusal::NotInWorld)
        ));
        f.join(1, alice, 41);
        let name = |on: bool| (String::from("hub"), on);
        assert_eq!(
            f.host
                .protection_command(&mut f.store, alice, None)
                .unwrap(),
            name(true)
        );
        assert_eq!(
            f.host
                .protection_command(&mut f.store, alice, Some(false))
                .unwrap(),
            name(false)
        );
        // Without columns of its own the hub has nothing to send again; the switch is stored.
        assert!(!f.host.protection(f.hub));
        assert!(!f.store.worlds().get(f.hub).unwrap().unwrap().protection);
        let note = format!("protection off; asked in chat by account:{}", alice.0);
        assert!(
            world_audit(&mut f.store).contains(&("world.protection".to_owned(), note)),
            "audited as the server, naming the account"
        );
    }
}
