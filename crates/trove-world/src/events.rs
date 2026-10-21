//! Outgoing events, addressed to sessions.
//!
//! Every state change returns the events it causes as [`Outgoing`] values; troved encodes each one
//! for the session it names, once the wire messages are known (S7b for presence and chunks, S7c for
//! edits, cornerstones and class changes). An event never names a session of another instance.
//!
//! Who receives what:
//!
//! | Cause | Event | Recipients |
//! |---|---|---|
//! | join | [`WorldEvent::Joined`], then [`WorldEvent::PlayerSpawned`] per present player, [`WorldEvent::CornerstonePlaced`] per placed cornerstone and [`WorldEvent::ObjectPlaced`] per placed object | the newcomer |
//! | join | [`WorldEvent::PlayerSpawned`] | every other player |
//! | leave | [`WorldEvent::PlayerDespawned`] | every other player |
//! | move | [`WorldEvent::PlayerMoved`] | other players within the interest radius (and the mover, for players that just came into range) |
//! | class switch | [`WorldEvent::ClassChanged`] | every other player |
//! | block edit | [`WorldEvent::BlocksChanged`] | every other player |
//! | cornerstone placed or removed, admin reset | [`WorldEvent::BlocksChanged`], [`WorldEvent::CornerstonePlaced`], [`WorldEvent::CornerstoneRemoved`] | every player present, the owner included (its client cannot know the saved content) |
//! | admin stamp, taking it back | [`WorldEvent::BlocksChanged`] | every player present, the admin included |
//! | object placed or removed (by a player, an admin, a stamp, an admin reset) | [`WorldEvent::ObjectPlaced`], [`WorldEvent::ObjectRemoved`] | every player present, the one who acted included (its client does not spawn the object itself) |
//!
//! The acting player learns the outcome of its own edit, move or class switch from the return
//! value, not from an event.

use std::fmt;

use trove_store::{Aabb, AccountId, ObjectId, WorldId, WorldKind};

use crate::block::Block;
use crate::class::ClassId;
use crate::geom::{BlockPos, Position, Rotation};
use crate::objects::ObjectView;

/// troved's handle for one connected client. Opaque to this crate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionId(pub u64);

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// A player's entity id inside one instance, unique for the instance's lifetime and never 0
/// ([`crate::provisional::FIRST_ENTITY_ID`]). A player gets a new id in every instance it joins:
/// the instance's next one, or the one the host chose ([`crate::PlayerSeed::entity`]; troved draws
/// its ids from one counter for the whole process).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntityId(pub u64);

impl fmt::Display for EntityId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// One block that now holds a different value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BlockChange {
    /// Where.
    pub pos: BlockPos,
    /// The block now visible there.
    pub block: Block,
}

/// What other players see of a player.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerView {
    /// Entity id in this instance.
    pub entity: EntityId,
    /// Local account id (safe to log; never a Glyph id).
    pub account: AccountId,
    /// In-game display name, when known (never an email: trove-store refuses `@` in names).
    pub name: Option<String>,
    /// Current class.
    pub class: ClassId,
    /// Current position.
    pub position: Position,
    /// Current facing.
    pub rotation: Rotation,
}

/// A replication event (see the module table for recipients).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum WorldEvent {
    /// The recipient joined this world: its own entity, where it stands and its class.
    Joined {
        /// The world.
        world: WorldId,
        /// Hub or adventure.
        kind: WorldKind,
        /// The recipient's entity id.
        entity: EntityId,
        /// Where the recipient appears.
        position: Position,
        /// Its facing.
        rotation: Rotation,
        /// Its class.
        class: ClassId,
    },
    /// Another player is present.
    PlayerSpawned(PlayerView),
    /// A player left the instance.
    PlayerDespawned {
        /// Its entity id.
        entity: EntityId,
    },
    /// A player moved or turned.
    PlayerMoved {
        /// Its entity id.
        entity: EntityId,
        /// New position.
        position: Position,
        /// New facing.
        rotation: Rotation,
    },
    /// A player switched class.
    ClassChanged {
        /// Its entity id.
        entity: EntityId,
        /// The new class.
        class: ClassId,
    },
    /// Blocks changed, in position order.
    BlocksChanged(Vec<BlockChange>),
    /// A cornerstone is placed (sent before or with its blocks).
    CornerstonePlaced {
        /// Owner's account.
        owner: AccountId,
        /// Its volume.
        volume: Aabb,
    },
    /// A cornerstone was picked up; its blocks reverted in the accompanying
    /// [`WorldEvent::BlocksChanged`].
    CornerstoneRemoved {
        /// Owner's account.
        owner: AccountId,
        /// Its volume.
        volume: Aabb,
    },
    /// A placed object is there: just placed, or present when the recipient joined.
    ObjectPlaced(ObjectView),
    /// A placed object went away.
    ObjectRemoved {
        /// Its id.
        id: ObjectId,
        /// The cell it stood on.
        cell: BlockPos,
    },
}

/// An event for one session.
#[derive(Clone, Debug, PartialEq)]
pub struct Outgoing {
    /// Recipient.
    pub to: SessionId,
    /// What happened.
    pub event: WorldEvent,
}

impl Outgoing {
    /// An event for `to`.
    pub fn new(to: SessionId, event: WorldEvent) -> Self {
        Self { to, event }
    }
}
