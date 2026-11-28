//! Cornerstone saves, versioned per account and kept per slot.
//!
//! A player keeps a build in each of its slots (0 to 3) and may name a slot. A save becomes a new
//! revision of its slot (1, 2, 3, ... per account, never reused), or writes over one it names. After
//! a gameplay save the slot's oldest revisions beyond
//! [`crate::StoreOptions::cornerstone_revisions_kept`] are pruned in the same transaction. An
//! import that brings a cornerstone (admin `remote-wins` with the cornerstone included, or the first
//! import) adds a revision of slot 0 without pruning, so the local revisions it supersedes are kept,
//! and so does an admin's build imported into a slot ([`Cornerstones::import`]).

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;
use tracing::debug;

use crate::Store;
use crate::audit::{self, Actor, AuditRecord};
use crate::encoding::{self, json_column, json_param};
use crate::error::Result;
use crate::ids::AccountId;
use crate::profile::map_account_fk;
use crate::ts::{self, Ts};

/// Longest slot name, in characters (the column's check).
pub const SLOT_NAME_MAX: usize = 256;

/// One saved cornerstone revision.
#[derive(Clone, Debug, PartialEq)]
pub struct Cornerstone {
    /// Account that owns it.
    pub account_id: AccountId,
    /// Revision number, monotonic per account.
    pub revision: u32,
    /// The slot it belongs to, 0 to 3.
    pub slot: u8,
    /// Encoded voxel content (format owned by trvd).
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
    /// Its slot.
    pub slot: u8,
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

const CORNERSTONE_COLUMNS: &str = "account_id, revision, slot, voxel_blob, fixtures_json, saved_at";

fn cornerstone_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Cornerstone> {
    Ok(Cornerstone {
        account_id: row.get(0)?,
        revision: row.get(1)?,
        slot: row.get(2)?,
        voxel_blob: row.get(3)?,
        fixtures: json_column(row, 4)?,
        saved_at: row.get::<_, Ts>(5)?.0,
    })
}

/// The newest revision of an account's cornerstone in `slot`, or in any slot for `None`.
pub(crate) fn latest(
    conn: &Connection,
    account: AccountId,
    slot: Option<u8>,
) -> Result<Option<Cornerstone>> {
    Ok(conn
        .query_row(
            &format!(
                "SELECT {CORNERSTONE_COLUMNS} FROM cornerstones WHERE account_id = ?1 AND (?2 IS NULL OR slot = ?2)
                 ORDER BY revision DESC LIMIT 1"
            ),
            params![account, slot],
            cornerstone_from_row,
        )
        .optional()?)
}

/// Writes a new revision (`max + 1`) of `slot` and, when `keep` is given, prunes all but the
/// slot's newest `keep` revisions. Returns the new revision number.
pub(crate) fn insert_revision(
    conn: &Connection,
    account: AccountId,
    slot: u8,
    voxel_blob: &[u8],
    fixtures: Option<&Value>,
    keep: Option<NonZeroU32>,
) -> Result<u32> {
    let revision: u32 = conn
        .query_row(
            "INSERT INTO cornerstones (account_id, revision, slot, voxel_blob, fixtures_json, saved_at)
             VALUES (?1, (SELECT coalesce(max(revision), 0) + 1 FROM cornerstones WHERE account_id = ?1), ?2, ?3, ?4, ?5)
             RETURNING revision",
            params![account, slot, voxel_blob, json_param(fixtures), Ts(ts::now())],
            |row| row.get(0),
        )
        .map_err(|err| map_account_fk(err, account))?;
    if let Some(keep) = keep {
        let pruned = conn.execute(
            "DELETE FROM cornerstones WHERE account_id = ?1 AND slot = ?2 AND revision NOT IN (
                 SELECT revision FROM cornerstones WHERE account_id = ?1 AND slot = ?2 ORDER BY revision DESC LIMIT ?3)",
            params![account, slot, keep.get()],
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
    /// Saves the account's cornerstone of `slot`: over that slot's revision `over` in place when
    /// one is given and still kept (libretrv-world: a claim's later saves), else as a new revision,
    /// pruning the slot's revisions beyond the configured retention in the same transaction.
    /// Returns the revision written.
    pub fn save(
        &mut self,
        account: AccountId,
        slot: u8,
        over: Option<u32>,
        voxel_blob: &[u8],
        fixtures: Option<&Value>,
    ) -> Result<u32> {
        let keep = self.store.options.cornerstone_revisions_kept;
        let tx = self.store.conn.transaction()?;
        let mut written = None;
        if let Some(revision) = over {
            let updated = tx.execute(
                "UPDATE cornerstones SET voxel_blob = ?4, fixtures_json = ?5, saved_at = ?6
                 WHERE account_id = ?1 AND slot = ?2 AND revision = ?3",
                params![
                    account,
                    slot,
                    revision,
                    voxel_blob,
                    json_param(fixtures),
                    Ts(ts::now())
                ],
            )?;
            written = (updated == 1).then_some(revision);
        }
        let revision = match written {
            Some(revision) => revision,
            None => insert_revision(&tx, account, slot, voxel_blob, fixtures, Some(keep))?,
        };
        tx.commit()?;
        Ok(revision)
    }

    /// Adds an admin's build to the account's `slot` as a new revision without pruning, audited
    /// as `cornerstone.import` with `actor` and `note` in the same transaction. Returns the
    /// revision written.
    pub fn import(
        &mut self,
        actor: Actor,
        account: AccountId,
        slot: u8,
        voxel_blob: &[u8],
        fixtures: Option<&Value>,
        note: &str,
    ) -> Result<u32> {
        let tx = self.store.conn.transaction()?;
        let revision = insert_revision(&tx, account, slot, voxel_blob, fixtures, None)?;
        let note = format!("slot {slot}, revision {revision}; {note}");
        let record = AuditRecord {
            action: "cornerstone.import",
            target: Some(&account.audit_target()),
            note: Some(&note),
            ..AuditRecord::default()
        };
        audit::append(&tx, actor, &record)?;
        tx.commit()?;
        Ok(revision)
    }

    /// Sets each of `extras` in the account's profile `extra` and, when the account has never
    /// saved `slot`, adds `voxel_blob` and `fixtures` as its first revision, audited as
    /// `cornerstone.import` by the server with `note`, all in one transaction: a new account's
    /// start, its marker and its starter build (libretrv-world's `new_start`). Returns the
    /// revision written, `None` when the slot had one.
    pub fn seed(
        &mut self,
        account: AccountId,
        slot: u8,
        (voxel_blob, fixtures): (&[u8], Option<&Value>),
        extras: &[(&str, &Value)],
        note: &str,
    ) -> Result<Option<u32>> {
        let tx = self.store.conn.transaction()?;
        for &(key, value) in extras {
            crate::profile::set_extra(&tx, account, key, value.clone())?;
        }
        let saved = latest(&tx, account, Some(slot))?.is_some();
        let revision = if saved {
            None
        } else {
            let revision = insert_revision(&tx, account, slot, voxel_blob, fixtures, None)?;
            let note = format!("slot {slot}, revision {revision}; {note}");
            let record = AuditRecord {
                action: "cornerstone.import",
                target: Some(&account.audit_target()),
                note: Some(&note),
                ..AuditRecord::default()
            };
            audit::append(&tx, Actor::server(), &record)?;
            Some(revision)
        };
        tx.commit()?;
        Ok(revision)
    }

    /// The newest revision of `slot`, if the account has saved a cornerstone there.
    pub fn latest(&self, account: AccountId, slot: u8) -> Result<Option<Cornerstone>> {
        latest(&self.store.conn, account, Some(slot))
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
            "SELECT revision, slot, saved_at, length(voxel_blob) FROM cornerstones WHERE account_id = ?1 ORDER BY revision",
        )?;
        let revisions = stmt
            .query_map([account], |row| {
                let len: i64 = row.get(3)?;
                Ok(CornerstoneRevision {
                    revision: row.get(0)?,
                    slot: row.get(1)?,
                    saved_at: row.get::<_, Ts>(2)?.0,
                    voxel_len: u64::try_from(len).map_err(|err| {
                        rusqlite::Error::FromSqlConversionFailure(
                            3,
                            rusqlite::types::Type::Integer,
                            Box::new(err),
                        )
                    })?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(revisions)
    }

    /// The names of the account's named slots, by slot.
    pub fn names(&self, account: AccountId) -> Result<BTreeMap<u8, String>> {
        let mut stmt = self
            .store
            .conn
            .prepare("SELECT slot, name FROM cornerstone_slots WHERE account_id = ?1")?;
        let names = stmt
            .query_map([account], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(names)
    }

    /// Names `slot` (at most [`SLOT_NAME_MAX`] characters), or gives it back the client's default
    /// name for `None`.
    pub fn set_name(&mut self, account: AccountId, slot: u8, name: Option<&str>) -> Result<()> {
        let conn = &self.store.conn;
        match name {
            Some(name) => conn.execute(
                "INSERT INTO cornerstone_slots (account_id, slot, name) VALUES (?1, ?2, ?3)
                 ON CONFLICT (account_id, slot) DO UPDATE SET name = excluded.name",
                params![account, slot, name],
            ),
            None => conn.execute(
                "DELETE FROM cornerstone_slots WHERE account_id = ?1 AND slot = ?2",
                params![account, slot],
            ),
        }
        .map_err(|err| map_account_fk(err, account))?;
        Ok(())
    }
}
