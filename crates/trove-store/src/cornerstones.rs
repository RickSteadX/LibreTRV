//! Cornerstone saves, versioned per account.
//!
//! Every save becomes a new revision (1, 2, 3, ... per account, never reused). After a gameplay
//! save the oldest revisions beyond [`crate::StoreOptions::cornerstone_revisions_kept`] are pruned
//! in the same transaction. An import that brings a cornerstone (admin `remote-wins` with the
//! cornerstone included, or the first import) adds a revision without pruning, so the local
//! revisions it supersedes are kept.

use std::num::NonZeroU32;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;
use tracing::debug;

use crate::Store;
use crate::encoding::{self, json_column, json_param};
use crate::error::{Result, StoreError};
use crate::ids::AccountId;
use crate::ts::{self, Ts};

/// One saved cornerstone revision.
#[derive(Clone, Debug, PartialEq)]
pub struct Cornerstone {
    /// Account that owns it.
    pub account_id: AccountId,
    /// Revision number, monotonic per account.
    pub revision: u32,
    /// Encoded voxel content (format owned by troved).
    pub voxel_blob: Vec<u8>,
    /// Placed fixtures and other non-voxel state.
    pub fixtures: Option<Value>,
    /// When the revision was written.
    pub saved_at: OffsetDateTime,
}

/// Revision metadata without the voxel payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CornerstoneRevision {
    /// Revision number.
    pub revision: u32,
    /// When it was written.
    pub saved_at: OffsetDateTime,
    /// Size of the voxel blob in bytes.
    pub voxel_len: u64,
}

/// A cornerstone captured by an import, before it becomes a revision.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StagedCornerstone {
    /// Encoded voxel content.
    #[serde(with = "encoding::hex_bytes")]
    pub voxel_blob: Vec<u8>,
    /// Placed fixtures and other non-voxel state.
    pub fixtures: Option<Value>,
}

const CORNERSTONE_COLUMNS: &str = "account_id, revision, voxel_blob, fixtures_json, saved_at";

fn cornerstone_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Cornerstone> {
    Ok(Cornerstone {
        account_id: row.get(0)?,
        revision: row.get(1)?,
        voxel_blob: row.get(2)?,
        fixtures: json_column(row, 3)?,
        saved_at: row.get::<_, Ts>(4)?.0,
    })
}

/// Latest revision of an account's cornerstone.
pub(crate) fn latest(conn: &Connection, account: AccountId) -> Result<Option<Cornerstone>> {
    Ok(conn
        .query_row(
            &format!(
                "SELECT {CORNERSTONE_COLUMNS} FROM cornerstones WHERE account_id = ?1 ORDER BY revision DESC LIMIT 1"
            ),
            [account],
            cornerstone_from_row,
        )
        .optional()?)
}

/// Writes a new revision (`max + 1`) and, when `keep` is given, prunes all but the newest `keep`
/// revisions. Returns the new revision number.
pub(crate) fn insert_revision(
    conn: &Connection,
    account: AccountId,
    voxel_blob: &[u8],
    fixtures: Option<&Value>,
    keep: Option<NonZeroU32>,
) -> Result<u32> {
    let revision: u32 = conn
        .query_row(
            "INSERT INTO cornerstones (account_id, revision, voxel_blob, fixtures_json, saved_at)
             VALUES (?1, (SELECT coalesce(max(revision), 0) + 1 FROM cornerstones WHERE account_id = ?1), ?2, ?3, ?4)
             RETURNING revision",
            params![account, voxel_blob, json_param(fixtures), Ts(ts::now())],
            |row| row.get(0),
        )
        .map_err(|err| {
            if encoding::is_foreign_key_violation(&err) {
                StoreError::AccountNotFound(account)
            } else {
                err.into()
            }
        })?;
    if let Some(keep) = keep {
        let pruned = conn.execute(
            "DELETE FROM cornerstones WHERE account_id = ?1 AND revision NOT IN (
                 SELECT revision FROM cornerstones WHERE account_id = ?1 ORDER BY revision DESC LIMIT ?2)",
            params![account, keep.get()],
        )?;
        if pruned > 0 {
            debug!(account = %account, revision, pruned, "pruned old cornerstone revisions");
        }
    }
    Ok(revision)
}

/// Cornerstone operations; obtained from [`Store::cornerstones`].
pub struct Cornerstones<'s> {
    pub(crate) store: &'s mut Store,
}

impl Cornerstones<'_> {
    /// Saves a new revision of the account's cornerstone and prunes revisions beyond the
    /// configured retention in the same transaction. Returns the new revision number.
    pub fn save(
        &mut self,
        account: AccountId,
        voxel_blob: &[u8],
        fixtures: Option<&Value>,
    ) -> Result<u32> {
        let keep = self.store.options.cornerstone_revisions_kept;
        let tx = self.store.conn.transaction()?;
        let revision = insert_revision(&tx, account, voxel_blob, fixtures, Some(keep))?;
        tx.commit()?;
        Ok(revision)
    }

    /// The newest revision, if the account has saved a cornerstone.
    pub fn latest(&self, account: AccountId) -> Result<Option<Cornerstone>> {
        latest(&self.store.conn, account)
    }

    /// A specific revision, if it still exists.
    pub fn get(&self, account: AccountId, revision: u32) -> Result<Option<Cornerstone>> {
        Ok(self
            .store
            .conn
            .query_row(
                &format!("SELECT {CORNERSTONE_COLUMNS} FROM cornerstones WHERE account_id = ?1 AND revision = ?2"),
                params![account, revision],
                cornerstone_from_row,
            )
            .optional()?)
    }

    /// Metadata of every retained revision, oldest first.
    pub fn revisions(&self, account: AccountId) -> Result<Vec<CornerstoneRevision>> {
        let mut stmt = self.store.conn.prepare(
            "SELECT revision, saved_at, length(voxel_blob) FROM cornerstones WHERE account_id = ?1 ORDER BY revision",
        )?;
        let revisions = stmt
            .query_map([account], |row| {
                let len: i64 = row.get(2)?;
                Ok(CornerstoneRevision {
                    revision: row.get(0)?,
                    saved_at: row.get::<_, Ts>(1)?.0,
                    voxel_len: u64::try_from(len).map_err(|err| {
                        rusqlite::Error::FromSqlConversionFailure(
                            2,
                            rusqlite::types::Type::Integer,
                            Box::new(err),
                        )
                    })?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(revisions)
    }
}
