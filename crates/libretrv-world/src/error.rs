//! Errors and refusals.
//!
//! Messages name local ids only: accounts by their local [`AccountId`] (never a Glyph id or an
//! email), worlds, areas, sessions and positions. This crate handles no ticket, token or password.

use libretrv_store::{AccountId, Actor, AreaId, ErrorClass, StoreError, WorldId, WorldKind};

use crate::block::{Block, BlockId};
use crate::class::ClassId;
use crate::events::{EntityId, SessionId};
use crate::geom::BlockPos;
use crate::voxels::BlobError;

/// Why a block edit was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum RejectReason {
    /// The position lies outside the world's bounds.
    #[error("outside the world's bounds")]
    OutOfBounds,
    /// The block is not in the block palette.
    #[error("block {0} is not in the block palette")]
    UnknownBlock(BlockId),
    /// The position lies inside a protected area.
    #[error("inside protected area {0}")]
    Protected(AreaId),
    /// The position lies in this plot's column, which the client's policy closes to the change
    /// ([`crate::EditCause`]).
    #[error("in the lot of plot {0}")]
    Lot(EntityId),
    /// A block or a placed object is there already: a block is not placed where an object
    /// stands, and an object only where air is and no other object stands.
    #[error("a block or an object is there already")]
    Occupied,
    /// No placed object stands there.
    #[error("no placed object stands there")]
    NoObject,
    /// The placed object there is not the player's own.
    #[error("the object there belongs to someone else")]
    NotOwner,
    /// The object's prefab path or rotation cannot be stored.
    #[error("not a prefab path or rotation an object can have")]
    InvalidObject,
    /// The world holds [`crate::MAX_WORLD_OBJECTS`] objects already.
    #[error("the world holds the most objects it may")]
    TooManyObjects,
    /// The player's build bag holds none of the item that places it.
    #[error("the build bag holds none of the item")]
    NotHeld,
    /// A seed goes only into the player's own lot (crate::garden).
    #[error("a seed goes only into the player's own lot")]
    NotPlantable,
    /// A club's world, whose policy closes the zone to the editor's rank or the change
    /// ([`crate::clubs::Book::builds`]).
    #[error("the club's rank or zone forbids it")]
    Club,
    /// A club's world whose garden holds its most planted cells (crate::club_garden).
    #[error("the club's garden holds the most plants it may")]
    GardenFull,
    /// A zone of an adventure world whose file makes it unmodifiable (the Drowned World's Sea
    /// of Regret, [`crate::AdventureGround::unmodifiable`]).
    #[error("the zone may not be changed")]
    Unmodifiable,
}

/// A refused block edit or object placement or removal. It carries the block the position really
/// holds, so trvd can correct a client that applied the edit before asking.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("block edit at {pos} refused: {reason}")]
pub struct EditRejection {
    /// Where the edit was aimed.
    pub pos: BlockPos,
    /// Why it was refused.
    pub reason: RejectReason,
    /// The block visible at `pos` (air outside the world's bounds).
    pub current: Block,
}

/// Why a cornerstone operation was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CornerstoneRejection {
    /// The world has no such plot.
    #[error("no plot {0} in this world")]
    NoPlot(EntityId),
    /// The account's cornerstone is still rising from its last claim.
    #[error("the cornerstone is under construction")]
    Building,
    /// The plot's band overlaps a protected area.
    #[error("the plot's band overlaps protected area {0}")]
    Protected(AreaId),
    /// The cornerstone of this account stands on the plot.
    #[error("the plot holds the cornerstone of account {0}")]
    Taken(AccountId),
    /// The account has no cornerstone placed in this world.
    #[error("no cornerstone is placed")]
    NotPlaced,
    /// A player has no such cornerstone slot (crate::SLOTS).
    #[error("no cornerstone slot {0}")]
    NoSlot(u8),
    /// The cornerstone of this slot stands in a world.
    #[error("the cornerstone of slot {0} stands in a world; pick it up first")]
    Standing(u8),
    /// A failed save of this slot waits for the next flush.
    #[error("a save of slot {0} waits for the next flush; try again after it")]
    SavePending(u8),
}

/// Errors of world operations.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum WorldError {
    /// The store failed; nothing in memory changed unless the method says otherwise.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// Reading the client's content failed.
    #[error(transparent)]
    Content(#[from] libretrv_content::Error),
    /// The content tables are unusable (empty palette or class table, duplicates).
    #[error("invalid content: {0}")]
    InvalidContent(String),
    /// A configuration value is out of range.
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),

    /// The recipe of a world of a tier cannot make it ([`crate::worlds::Recipe::validate`]), or the
    /// store names a recipe version this build lacks.
    #[error(transparent)]
    Recipe(#[from] crate::worlds::RecipeError),
    /// No world has this id.
    #[error("world {0} not found")]
    UnknownWorld(WorldId),
    /// No world has this name.
    #[error("no world is named {0:?}")]
    UnknownWorldName(String),
    /// The world exists but its kind cannot be instanced here.
    #[error("world {world} is a {kind} world, which does not run as an instance")]
    UnsupportedKind {
        /// The world.
        world: WorldId,
        /// Its kind.
        kind: WorldKind,
    },
    /// No hub world has been set up ([`crate::Registry::ensure_hub`]).
    #[error("no hub world is set up")]
    NoHub,
    /// The world still has players.
    #[error("world {world} still has {players} player(s)")]
    WorldBusy {
        /// The world.
        world: WorldId,
        /// Players present.
        players: usize,
    },
    /// The session is not in any world.
    #[error("session {0} is not in a world")]
    UnknownSession(SessionId),
    /// The session is already in a world.
    #[error("session {session} is already in world {world}")]
    SessionInUse {
        /// The session.
        session: SessionId,
        /// Where it is.
        world: WorldId,
    },
    /// The account is already in a world through another session.
    #[error("account {account} is already in world {world}")]
    AccountOnline {
        /// The account.
        account: AccountId,
        /// Where it is.
        world: WorldId,
    },
    /// The account is not in the store.
    #[error("account {0} not found")]
    UnknownAccount(AccountId),
    /// The account is not on the allow-list.
    #[error("account {0} is not allowed to log in")]
    AccountDenied(AccountId),
    /// An in-game name was refused (blank, too long, an `@` or a control character). The name is
    /// not repeated, since it may be an email.
    #[error("in-game name refused: 1 to 64 characters, no '@', no control characters")]
    InvalidName,
    /// A player's or a mob's maximum health (stat 2 of [`crate::PlayerSeed::base_stats`] and of
    /// the player's stats, [`crate::MobSeed::max_health`]) is not finite or not above 0. The value
    /// is not repeated.
    #[error("a maximum health must be finite and above 0")]
    InvalidMaxHealth,
    /// A spawn would leave the world with more than tuning.yaml's `world.max_mobs` mobs; none
    /// was spawned.
    #[error("world {world} keeps {held} spawned mobs, the most it keeps")]
    TooManyMobs {
        /// The world.
        world: WorldId,
        /// The mobs it keeps.
        held: usize,
    },
    /// A world change to the world the player is in.
    #[error("the player is already in world {0}")]
    AlreadyInWorld(WorldId),
    /// A transfer decision no longer matches the player's world.
    #[error("transfer decision is stale: session {session} is no longer in world {expected}")]
    StaleTransfer {
        /// The session.
        session: SessionId,
        /// The world the decision started from.
        expected: WorldId,
    },
    /// The class is not in the class table.
    #[error("class {0} is not in the class table")]
    UnknownClass(ClassId),
    /// The player does not own the class ([`crate::RegistryOptions::starter_class`]).
    #[error("class {0} is not owned")]
    ClassNotOwned(ClassId),
    /// A position is not finite or too far outside the world.
    #[error("position is not finite or too far outside world {0}")]
    InvalidPosition(WorldId),
    /// A block edit was refused.
    #[error(transparent)]
    EditRejected(#[from] EditRejection),
    /// A cornerstone operation was refused.
    #[error(transparent)]
    Cornerstone(#[from] CornerstoneRejection),
    /// A trade at a post was refused, or a pickup of a post in use ([`crate::trade`]).
    #[error(transparent)]
    Trade(#[from] crate::trade::TradeRefusal),
    /// Persisted edits of a world could not be read; the instance is not loaded.
    #[error("stored edits of world {world}, cell {cell:?}, are unreadable: {source}")]
    CorruptChunkEdits {
        /// The world.
        world: WorldId,
        /// The `chunk_edits` row's `(cx, cy, cz)`.
        cell: [i32; 3],
        /// What is wrong.
        #[source]
        source: BlobError,
    },
    /// A `chunk_edits` row's cell coordinates put its edits outside the `i32` range; the instance
    /// is not loaded.
    #[error("stored edits of world {world}, cell {cell:?}, lie outside the coordinate range")]
    EditCellOutOfRange {
        /// The world.
        world: WorldId,
        /// The row's `(cx, cy, cz)`.
        cell: [i32; 3],
    },
    /// A saved cornerstone could not be read; nothing was placed.
    #[error("cornerstone revision {revision} of account {account} is unreadable: {source}")]
    CorruptCornerstone {
        /// The owner.
        account: AccountId,
        /// The revision (0 for a save that failed earlier and waits in memory).
        revision: u32,
        /// What is wrong.
        #[source]
        source: BlobError,
    },
    /// Voxels could not be encoded (an internal invariant broke).
    #[error("voxels could not be encoded: {0}")]
    Encode(#[source] BlobError),
    /// The registry's entity ids ([`crate::EntityIds`]) are exhausted; the world is the one a
    /// player was to join.
    #[error("world {0} has run out of entity ids")]
    EntityIdsExhausted(WorldId),
    /// A host-chosen entity id ([`crate::PlayerSeed::entity`]) is 0 or held by a player present.
    #[error("entity id {entity} cannot be used in world {world}: it is 0 or already in use")]
    EntityInUse {
        /// The world.
        world: WorldId,
        /// The refused id.
        entity: EntityId,
    },
    /// An admin operation was attempted by another actor.
    #[error("{action} requires an admin actor, got {actor}")]
    AdminRequired {
        /// The operation.
        action: &'static str,
        /// Who attempted it.
        actor: Actor,
    },
    /// A stamp names more blocks than [`crate::MAX_STAMP_CELLS`]; nothing changed.
    #[error("a stamp of {cells} blocks is more than the {max} one stamp may place")]
    StampTooLarge {
        /// The blocks it named.
        cells: usize,
        /// The most one stamp may place.
        max: usize,
    },
}

impl WorldError {
    /// What kind of failure this is ([`ErrorClass`]): a refusal the asker is told of, or a
    /// failure of the server. The match names every variant, so a new one must be classed where
    /// it is added.
    #[must_use]
    pub fn class(&self) -> ErrorClass {
        match self {
            Self::Store(error) => error.class(),
            Self::UnknownWorld(_)
            | Self::UnknownWorldName(_)
            | Self::UnknownAccount(_)
            | Self::UnknownClass(_) => ErrorClass::NotFound,
            Self::InvalidConfig(_)
            | Self::InvalidName
            | Self::InvalidMaxHealth
            | Self::InvalidPosition(_)
            | Self::StampTooLarge { .. } => ErrorClass::Invalid,
            Self::UnsupportedKind { .. }
            | Self::WorldBusy { .. }
            | Self::UnknownSession(_)
            | Self::SessionInUse { .. }
            | Self::AccountOnline { .. }
            | Self::AccountDenied(_)
            | Self::TooManyMobs { .. }
            | Self::AlreadyInWorld(_)
            | Self::StaleTransfer { .. }
            | Self::ClassNotOwned(_)
            | Self::EditRejected(_)
            | Self::Cornerstone(_)
            | Self::Trade(_) => ErrorClass::Refused,
            Self::AdminRequired { .. } => ErrorClass::AdminOnly,
            Self::Content(_)
            | Self::InvalidContent(_)
            | Self::Recipe(_)
            | Self::NoHub
            | Self::CorruptChunkEdits { .. }
            | Self::EditCellOutOfRange { .. }
            | Self::CorruptCornerstone { .. }
            | Self::Encode(_)
            | Self::EntityIdsExhausted(_)
            | Self::EntityInUse { .. } => ErrorClass::Failure,
        }
    }
}
