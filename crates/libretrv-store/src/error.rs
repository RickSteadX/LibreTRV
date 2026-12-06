//! Error type for every store operation.

use std::path::PathBuf;

use crate::audit::Actor;
use crate::ids::{AccountId, AreaId, ClubId, ObjectId, WorldId};
use crate::import::{ImportAction, ImportState};
use crate::market::MarketError;
use crate::shop::Currency;

/// Result alias used throughout the crate.
pub type Result<T, E = StoreError> = std::result::Result<T, E>;

/// Everything that can go wrong in the store.
///
/// Display output never contains a Glyph account id, email, ticket or token: accounts are named by
/// their local [`AccountId`] only.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StoreError {
    /// SQLite reported an error (I/O, constraint violation, busy timeout, ...).
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),

    /// The database file could not be created with private permissions.
    #[error("cannot create database file {}", path.display())]
    CreateFile {
        /// Path that was being created.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },

    /// `PRAGMA journal_mode=WAL` did not take effect (for example on a filesystem without shared
    /// memory support).
    #[error("journal_mode=WAL could not be enabled; SQLite reports {0:?}")]
    WalUnavailable(String),

    /// `PRAGMA foreign_keys=ON` did not take effect.
    #[error("foreign key enforcement could not be enabled")]
    ForeignKeysUnavailable,

    /// The database was written by a newer build than this one.
    #[error("database schema version {found} is newer than this build supports ({supported})")]
    SchemaTooNew {
        /// `PRAGMA user_version` found in the file.
        found: u32,
        /// Newest migration embedded in this build.
        supported: u32,
    },

    /// A migration left rows that violate a foreign key.
    #[error("migration {version} left {violations} foreign key violation(s)")]
    MigrationIntegrity {
        /// Migration version that was being applied.
        version: u32,
        /// Number of rows reported by `PRAGMA foreign_key_check`.
        violations: i64,
    },

    /// No account has this local id.
    #[error("account {0} not found")]
    AccountNotFound(AccountId),

    /// No world has this id.
    #[error("world {0} not found")]
    WorldNotFound(WorldId),

    /// World names are unique.
    #[error("a world named {0:?} already exists")]
    WorldNameTaken(String),

    /// No live club has this id.
    #[error("club {0} not found")]
    ClubNotFound(ClubId),

    /// A live club holds the name already (names are unique without regard to case; the name
    /// itself is player data and stays out of the error).
    #[error("a live club holds that name already")]
    ClubNameTaken,

    /// No protected area has this id.
    #[error("protected area {0} not found")]
    AreaNotFound(AreaId),

    /// No placed object has this id.
    #[error("placed object {0} not found")]
    ObjectNotFound(ObjectId),

    /// No spam report has this id.
    #[error("spam report {0} not found")]
    ReportNotFound(i64),

    /// The spam report was resolved already.
    #[error("spam report {0} is resolved already")]
    ReportResolved(i64),

    /// No address ban has this id.
    #[error("address ban {0} not found")]
    AddressBanNotFound(i64),

    /// A backup could not be written or kept.
    #[error("backup: {0}")]
    Backup(String),

    /// The placed object holds items in its own storage (a community chest's): it stays.
    #[error("placed object {0} holds items")]
    ObjectHoldsItems(ObjectId),

    /// A placed object already stands on this cell of the world (one per cell).
    #[error("a placed object already stands at {pos:?} in world {world}")]
    ObjectCellTaken {
        /// The world.
        world: WorldId,
        /// The cell.
        pos: [i32; 3],
    },

    /// The import state machine does not allow this action in the account's current state.
    #[error("account {account}: import action {action} is not allowed in state {from}")]
    InvalidTransition {
        /// Account the action was attempted on.
        account: AccountId,
        /// State the account was in (unchanged).
        from: ImportState,
        /// Rejected action.
        action: ImportAction,
    },

    /// Re-import actions (arm, apply, cancel) are admin-only.
    #[error("import action {action} requires an admin actor, got {actor}")]
    AdminRequired {
        /// Rejected action.
        action: ImportAction,
        /// Actor that attempted it.
        actor: Actor,
    },

    /// A debit the balance does not hold.
    #[error("account {account}: its {currency} balance does not hold the debit")]
    InsufficientFunds {
        /// The account.
        account: AccountId,
        /// The balance.
        currency: Currency,
    },

    /// A credit would take a balance past [`crate::BALANCE_MAX`].
    #[error("account {account}: the credit would take its {currency} balance past its top")]
    BalanceOutOfRange {
        /// The account.
        account: AccountId,
        /// The balance.
        currency: Currency,
    },

    /// A Marketplace listing is missing, taken or not in the state the call needs
    /// ([`crate::Market`]).
    #[error(transparent)]
    Market(#[from] MarketError),

    /// The rows handed to `stage` (or found in staging) are not a valid profile.
    #[error("invalid staging set: {0}")]
    InvalidStaging(String),

    /// An argument failed validation before anything was written.
    #[error("invalid input: {0}")]
    InvalidInput(String),

    /// A sign-up or a code was refused ([`crate::auth`]).
    #[error(transparent)]
    Auth(#[from] crate::auth::AuthRefusal),

    /// A stored value could not be decoded (only possible after manual edits of the file).
    #[error("stored data could not be decoded: {0}")]
    Corrupt(String),
}

/// What kind of failure an error is, for whoever answers the request that met it: a request that
/// names nothing there, a request that is wrong, a refusal by the state of things, an action that
/// needs an admin, or a failure of the server itself. Only the last is the server's fault; the
/// others are answers to the asker, and nothing for an operator's log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorClass {
    /// The request names something that does not exist.
    NotFound,
    /// The request is malformed or out of range.
    Invalid,
    /// The request is sound, but the state of things refuses it now (a world with players in
    /// it, a name already taken).
    Refused,
    /// The request needs an admin actor.
    AdminOnly,
    /// The server failed (the database, stored data, an exhausted resource).
    Failure,
}

impl StoreError {
    /// What kind of failure this is ([`ErrorClass`]). The match names every variant, so a new
    /// one must be classed where it is added.
    #[must_use]
    pub fn class(&self) -> ErrorClass {
        match self {
            Self::AccountNotFound(_)
            | Self::WorldNotFound(_)
            | Self::AreaNotFound(_)
            | Self::ClubNotFound(_)
            | Self::ObjectNotFound(_)
            | Self::ReportNotFound(_)
            | Self::AddressBanNotFound(_)
            | Self::Market(MarketError::NotFound) => ErrorClass::NotFound,
            Self::InvalidInput(_) => ErrorClass::Invalid,
            Self::WorldNameTaken(_)
            | Self::ClubNameTaken
            | Self::ObjectHoldsItems(_)
            | Self::ObjectCellTaken { .. }
            | Self::InvalidTransition { .. }
            | Self::InsufficientFunds { .. }
            | Self::BalanceOutOfRange { .. }
            | Self::InvalidStaging(_)
            | Self::ReportResolved(_)
            | Self::Auth(_)
            | Self::Market(MarketError::Taken | MarketError::WrongState) => ErrorClass::Refused,
            Self::AdminRequired { .. } => ErrorClass::AdminOnly,
            Self::Sqlite(_)
            | Self::CreateFile { .. }
            | Self::WalUnavailable(_)
            | Self::ForeignKeysUnavailable
            | Self::SchemaTooNew { .. }
            | Self::MigrationIntegrity { .. }
            | Self::Backup(_)
            | Self::Corrupt(_) => ErrorClass::Failure,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals_are_told_apart_from_failures() {
        assert_eq!(
            StoreError::WorldNameTaken("x".into()).class(),
            ErrorClass::Refused
        );
        assert_eq!(
            StoreError::WorldNotFound(WorldId(9)).class(),
            ErrorClass::NotFound
        );
        assert_eq!(
            StoreError::InvalidInput("x".into()).class(),
            ErrorClass::Invalid
        );
        assert_eq!(StoreError::Corrupt("x".into()).class(), ErrorClass::Failure);
    }
}
