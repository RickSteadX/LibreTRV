//! Titles and name colours (migration 0038): the titles an account owns, each with its favourite
//! and seen flags and where it is worn, and the name colours it holds until they expire. The
//! world host keeps the copy that is sent to the client; these rows outlive it.

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::error::Result;
use crate::ids::AccountId;
use crate::items::{self, ItemRow};
use crate::profile::map_account_fk;
use crate::{Store, accounts};

/// Where a title is worn: [`TitleRow::worn`]'s bits.
pub const WORN_PREFIX: i64 = 1;
/// The suffix bit of [`TitleRow::worn`].
pub const WORN_SUFFIX: i64 = 2;

/// One title an account owns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TitleRow {
    /// The title's id, as the world's `TitleService` names it.
    pub title: String,
    /// Whether its player starred it.
    pub favorite: bool,
    /// Whether its player saw it in the Titles window (no longer new).
    pub seen: bool,
    /// Where it is worn: [`WORN_PREFIX`], [`WORN_SUFFIX`], both or neither (0).
    pub worn: i64,
    /// When it was given, Unix milliseconds.
    pub granted_at: i64,
}

/// `account`'s titles and name colours as its canonical profile holds them, each in key order.
pub(crate) fn canonical(conn: &Connection, account: AccountId) -> Result<(Value, Value)> {
    let mut statement = conn.prepare_cached(
        "SELECT title, favorite, seen, worn, granted_at FROM titles WHERE account_id = ?1
         ORDER BY title",
    )?;
    let title = |row: &rusqlite::Row<'_>| {
        let (title, favorite, seen, worn, at): (String, i64, i64, i64, i64) = (
            row.get(0)?,
            row.get(1)?,
            row.get(2)?,
            row.get(3)?,
            row.get(4)?,
        );
        Ok(json!([title, favorite, seen, worn, at]))
    };
    let titles = statement.query_map([account], title)?;
    let titles = titles.collect::<rusqlite::Result<Vec<Value>>>()?;
    Ok((Value::Array(titles), json!(colours(conn, account)?)))
}

fn colours(conn: &Connection, account: AccountId) -> Result<Vec<(i64, i64)>> {
    let mut stmt = conn.prepare_cached(
        "SELECT colour, expires_at FROM name_colours WHERE account_id = ?1 ORDER BY colour",
    )?;
    let rows = stmt.query_map([account], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Title and name-colour operations; obtained from [`Store::titles`].
pub struct Titles<'s> {
    pub(crate) store: &'s mut Store,
}

impl Titles<'_> {
    /// The titles `account` owns, oldest first.
    pub fn list(&self, account: AccountId) -> Result<Vec<TitleRow>> {
        let mut stmt = self.store.conn.prepare_cached(
            "SELECT title, favorite, seen, worn, granted_at FROM titles WHERE account_id = ?1
             ORDER BY granted_at, title",
        )?;
        let rows = stmt.query_map([account], |row| {
            Ok(TitleRow {
                title: row.get(0)?,
                favorite: row.get::<_, i64>(1)? != 0,
                seen: row.get::<_, i64>(2)? != 0,
                worn: row.get(3)?,
                granted_at: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Gives `account` the title `title` at `now`, new and unworn; false when it owned it.
    pub fn grant(&mut self, account: AccountId, title: &str, now: i64) -> Result<bool> {
        insert_title(&self.store.conn, account, title, now)
    }

    /// Gives `account` the titles `titles` at `now` with its item slots `filled` and `emptied`
    /// written, in one transaction, all or none: a title item's use. Whether each title was new.
    pub fn grant_with_items(
        &mut self,
        account: AccountId,
        (titles, now): (&[String], i64),
        (filled, emptied): (&[ItemRow], &[(u32, u32)]),
    ) -> Result<Vec<bool>> {
        let tx = self.store.conn.transaction()?;
        accounts::ensure_exists(&tx, account)?;
        let new = (titles.iter())
            .map(|title| insert_title(&tx, account, title, now))
            .collect::<Result<Vec<bool>>>()?;
        items::write(&tx, account, filled, emptied, crate::ItemSource::World)?;
        tx.commit()?;
        Ok(new)
    }

    /// Takes the title `title` from `account`; false when it did not own it.
    pub fn revoke(&mut self, account: AccountId, title: &str) -> Result<bool> {
        let removed = self.store.conn.execute(
            "DELETE FROM titles WHERE account_id = ?1 AND title = ?2",
            params![account, title],
        )?;
        Ok(removed == 1)
    }

    /// Stars or unstars `account`'s title `title`; false when it does not own it.
    pub fn set_favorite(&mut self, account: AccountId, title: &str, on: bool) -> Result<bool> {
        let changed = self.store.conn.execute(
            "UPDATE titles SET favorite = ?3 WHERE account_id = ?1 AND title = ?2",
            params![account, title, i64::from(on)],
        )?;
        Ok(changed == 1)
    }

    /// Marks `account`'s title `title` seen; false when it does not own it.
    pub fn set_seen(&mut self, account: AccountId, title: &str) -> Result<bool> {
        let changed = self.store.conn.execute(
            "UPDATE titles SET seen = 1 WHERE account_id = ?1 AND title = ?2",
            params![account, title],
        )?;
        Ok(changed == 1)
    }

    /// Wears `title` at `slot` ([`WORN_PREFIX`] or [`WORN_SUFFIX`]) in place of the one there,
    /// or, with `None`, wears none there; in one transaction. False when `account` does not own
    /// `title`, and nothing changes then.
    pub fn wear(&mut self, account: AccountId, slot: i64, title: Option<&str>) -> Result<bool> {
        let tx = self.store.conn.transaction()?;
        if let Some(title) = title {
            let owned: Option<i64> = tx
                .query_row(
                    "SELECT 1 FROM titles WHERE account_id = ?1 AND title = ?2",
                    params![account, title],
                    |row| row.get(0),
                )
                .optional()?;
            if owned.is_none() {
                return Ok(false);
            }
        }
        tx.execute(
            "UPDATE titles SET worn = worn & ~?2 WHERE account_id = ?1 AND worn & ?2 <> 0",
            params![account, slot],
        )?;
        if let Some(title) = title {
            tx.execute(
                "UPDATE titles SET worn = worn | ?3 WHERE account_id = ?1 AND title = ?2",
                params![account, title, slot],
            )?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// The name colours `account` holds, each with when it expires (Unix milliseconds), by
    /// colour; expired ones included.
    pub fn colours(&self, account: AccountId) -> Result<Vec<(i64, i64)>> {
        colours(&self.store.conn, account)
    }

    /// Gives `account` the name colour `colour` (1 to 9) until `expires_at`, replacing the
    /// expiry it had.
    pub fn grant_colour(&mut self, account: AccountId, colour: i64, expires_at: i64) -> Result<()> {
        self.store
            .conn
            .execute(
                "INSERT INTO name_colours (account_id, colour, expires_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT (account_id, colour) DO UPDATE SET expires_at = excluded.expires_at",
                params![account, colour, expires_at],
            )
            .map_err(|err| map_account_fk(err, account))?;
        Ok(())
    }

    /// Takes the name colour `colour` from `account`; false when it did not hold it.
    pub fn revoke_colour(&mut self, account: AccountId, colour: i64) -> Result<bool> {
        let removed = self.store.conn.execute(
            "DELETE FROM name_colours WHERE account_id = ?1 AND colour = ?2",
            params![account, colour],
        )?;
        Ok(removed == 1)
    }
}

/// Inserts `account`'s title `title` given at `now`; false when it owned it.
fn insert_title(conn: &Connection, account: AccountId, title: &str, now: i64) -> Result<bool> {
    let added = conn
        .execute(
            "INSERT INTO titles (account_id, title, granted_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (account_id, title) DO NOTHING",
            params![account, title, now],
        )
        .map_err(|err| map_account_fk(err, account))?;
    Ok(added == 1)
}
