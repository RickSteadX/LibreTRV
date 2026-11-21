//! The claims of each account's Claims window (rewards design section 2.3), each under the
//! account's rising `seq`, the key of the client's 0x2E8 map. Every call names the account, and no
//! query reaches another's rows. [`crate::Profiles::reset`] snapshots and removes them.

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Store;
use crate::encoding::{json_column, json_param};
use crate::error::{Result, StoreError};
use crate::ids::AccountId;
use crate::items::ItemRow;
use crate::profile::map_account_fk;

/// A claim that waits for its player's CLAIM (FACT, `KClaimState` 0).
pub const UNCLAIMED: i64 = 0;
/// A claim paid (FACT, 2).
pub const CLAIMED: i64 = 2;
/// A waiting claim past its expiry (FACT, 3).
pub const EXPIRED: i64 = 3;
/// The Claimed and Expired rows an account keeps: as many as the window lists (FACT, 0x15e in
/// `FUN_1401910d0`).
pub const CLAIMS_KEPT: usize = 350;

/// One claim (module docs); its fields are the claim's of the same name (design section 2.1).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ClaimRow {
    /// Its key in the account's 0x2E8 map, from 1; [`Claims::add`] assigns it.
    pub seq: i64,
    /// Its id, f1.
    pub id: String,
    /// Its template's key, f10; `None` for an ad-hoc claim.
    pub template: Option<String>,
    /// An ad-hoc claim's items and text; for a template's, `None` or its own text.
    pub adhoc: Option<Value>,
    /// f2: [`UNCLAIMED`], [`CLAIMED`] or [`EXPIRED`].
    pub state: i64,
    /// f13.
    pub seen: bool,
    /// Whether the window may list it.
    pub shown: bool,
    /// f9, Unix ms.
    pub given_at: i64,
    /// f8, Unix ms.
    pub expires_at: Option<i64>,
}

/// A claim a purchase writes in its commit ([`crate::Purchase::claims`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ClaimWrite<'a> {
    /// A claim stored as [`Claims::add`] stores it.
    Add(&'a ClaimRow),
    /// The waiting claim of this id set to `state` as of `at`, its f9; one that is not waiting
    /// commits nothing.
    Set {
        /// Its id.
        id: &'a str,
        /// Its new state.
        state: i64,
        /// Unix ms.
        at: i64,
    },
}

/// Sets `account`'s waiting claim `id` to `state` as of `at`, in the caller's transaction.
pub(crate) fn set(
    conn: &Connection,
    account: AccountId,
    id: &str,
    state: i64,
    at: i64,
) -> Result<()> {
    let sql = format!(
        "UPDATE claims SET state = ?3, given_at = ?4
         WHERE account_id = ?1 AND id = ?2 AND state = {UNCLAIMED}"
    );
    let changed = conn.execute(&sql, params![account, id, state, at])?;
    if changed == 1 {
        Ok(())
    } else {
        Err(StoreError::InvalidInput("no such waiting claim".into()))
    }
}

/// Stores `claim` under `account`'s next `seq`, in the caller's transaction, then drops the
/// account's Claimed and Expired rows past the newest [`CLAIMS_KEPT`]; returns the `seq`.
pub(crate) fn insert(conn: &Connection, account: AccountId, claim: &ClaimRow) -> Result<i64> {
    let insert = format!(
        "INSERT INTO claims (account_id, {COLUMNS})
         SELECT ?1, coalesce(max(seq), 0) + 1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9
         FROM claims WHERE account_id = ?1 RETURNING seq"
    );
    let adhoc = json_param(claim.adhoc.as_ref());
    let (id, template, state, seen) = (&claim.id, &claim.template, claim.state, claim.seen);
    let (shown, given, expires) = (claim.shown, claim.given_at, claim.expires_at);
    let row = params![
        account, id, template, adhoc, state, seen, shown, given, expires
    ];
    let seq: i64 = conn
        .query_row(&insert, row, |row| row.get(0))
        .map_err(|err| map_account_fk(err, account))?;
    let prune = format!(
        "DELETE FROM claims WHERE account_id = ?1 AND state <> {UNCLAIMED} AND seq NOT IN
         (SELECT seq FROM claims WHERE account_id = ?1 AND state <> {UNCLAIMED}
          ORDER BY seq DESC LIMIT {CLAIMS_KEPT})"
    );
    conn.execute(&prune, [account])?;
    Ok(seq)
}

const COLUMNS: &str = "seq, id, template, adhoc, state, seen, shown, given_at, expires_at";

/// `account`'s claims, by `seq`.
pub(crate) fn load(conn: &Connection, account: AccountId) -> Result<Vec<ClaimRow>> {
    let sql = format!("SELECT {COLUMNS} FROM claims WHERE account_id = ?1 ORDER BY seq");
    let mut statement = conn.prepare_cached(&sql)?;
    let rows = statement.query_map([account], read)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The claim of a row of [`COLUMNS`].
fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<ClaimRow> {
    Ok(ClaimRow {
        seq: row.get(0)?,
        id: row.get(1)?,
        template: row.get(2)?,
        adhoc: json_column(row, 3)?,
        state: row.get(4)?,
        seen: row.get(5)?,
        shown: row.get(6)?,
        given_at: row.get(7)?,
        expires_at: row.get(8)?,
    })
}

/// The account's claims; obtained from [`Store::claims`].
pub struct Claims<'s> {
    pub(crate) store: &'s mut Store,
}

impl Claims<'_> {
    /// Stores `claim` under `account`'s next `seq` (its own is not read), then drops the
    /// account's Claimed and Expired rows past the newest [`CLAIMS_KEPT`]; returns the `seq`.
    pub fn add(&mut self, account: AccountId, claim: &ClaimRow) -> Result<i64> {
        let tx = self.store.conn.transaction()?;
        let seq = insert(&tx, account, claim)?;
        tx.commit()?;
        Ok(seq)
    }

    /// Stores `claims` as [`Claims::add`] does, with the profile `extra` keys and values `marks`
    /// and the item slots `spent` changes ([`crate::Items::write`]'s filled and emptied: a leaflet
    /// its fill uses up), in one transaction; returns their `seq`s.
    pub fn add_marked(
        &mut self,
        account: AccountId,
        claims: &[ClaimRow],
        marks: &[(&str, &Value)],
        spent: (&[ItemRow], &[(u32, u32)]),
    ) -> Result<Vec<i64>> {
        let tx = self.store.conn.transaction()?;
        let seqs = claims.iter().map(|claim| insert(&tx, account, claim));
        let seqs = seqs.collect::<Result<Vec<_>>>()?;
        for &(key, value) in marks {
            crate::profile::set_extra(&tx, account, key, value.clone())?;
        }
        crate::items::write(&tx, account, spent.0, spent.1)?;
        tx.commit()?;
        Ok(seqs)
    }

    /// `account`'s claims, by `seq`.
    pub fn list(&self, account: AccountId) -> Result<Vec<ClaimRow>> {
        load(&self.store.conn, account)
    }

    /// `account`'s claim `id`; `None` for none, or an id longer than a claim's 36 characters.
    pub fn get(&self, account: AccountId, id: &str) -> Result<Option<ClaimRow>> {
        if id.len() > 36 {
            return Ok(None);
        }
        let sql = format!("SELECT {COLUMNS} FROM claims WHERE account_id = ?1 AND id = ?2");
        let mut statement = self.store.conn.prepare_cached(&sql)?;
        Ok(statement.query_row(params![account, id], read).optional()?)
    }

    /// Sets `account`'s waiting claim `id` to `state` as of `at`.
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidInput`] when it has no such waiting claim.
    pub fn set_state(&mut self, account: AccountId, id: &str, state: i64, at: i64) -> Result<()> {
        set(&self.store.conn, account, id, state, at)
    }

    /// Sets `account`'s waiting claims whose expiry is `now` or before to [`EXPIRED`]; returns
    /// their `seq`s.
    pub fn expire(&mut self, account: AccountId, now: i64) -> Result<Vec<i64>> {
        let sql = format!(
            "UPDATE claims SET state = {EXPIRED}
             WHERE account_id = ?1 AND state = {UNCLAIMED} AND expires_at <= ?2 RETURNING seq"
        );
        let mut statement = self.store.conn.prepare_cached(&sql)?;
        let seqs = statement.query_map(params![account, now], |row| row.get(0))?;
        Ok(seqs.collect::<rusqlite::Result<_>>()?)
    }

    /// Marks `account`'s claims of `seqs` seen, in one write.
    pub fn see(&mut self, account: AccountId, seqs: &[i64]) -> Result<()> {
        let tx = self.store.conn.transaction()?;
        {
            let mut statement =
                tx.prepare_cached("UPDATE claims SET seen = 1 WHERE account_id = ?1 AND seq = ?2")?;
            for seq in seqs {
                statement.execute(params![account, seq])?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}
