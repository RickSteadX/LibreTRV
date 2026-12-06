//! World likes (migration 0042): the club worlds an account liked at their Homeworld Heart. Its
//! Liked Worlds window lists them, and each world shows how many accounts like it.

use rusqlite::params;

use crate::Store;
use crate::error::Result;
use crate::ids::{AccountId, WorldId};
use crate::profile::map_account_fk;

/// World-like operations; obtained from [`Store::likes`].
pub struct Likes<'s> {
    pub(crate) store: &'s mut Store,
}

impl Likes<'_> {
    /// `account` likes `world` from `now` (Unix ms); false when it liked it already.
    pub fn like(&mut self, account: AccountId, world: WorldId, now: i64) -> Result<bool> {
        let added = self
            .store
            .conn
            .execute(
                "INSERT INTO world_likes (account_id, world_id, liked_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT (account_id, world_id) DO NOTHING",
                params![account, world, now],
            )
            .map_err(|err| map_account_fk(err, account))?;
        Ok(added == 1)
    }

    /// `account` no longer likes `world`; false when it did not.
    pub fn unlike(&mut self, account: AccountId, world: WorldId) -> Result<bool> {
        let removed = self.store.conn.execute(
            "DELETE FROM world_likes WHERE account_id = ?1 AND world_id = ?2",
            params![account, world],
        )?;
        Ok(removed == 1)
    }

    /// The worlds `account` likes, each with when it liked it, oldest first.
    pub fn liked(&self, account: AccountId) -> Result<Vec<(WorldId, i64)>> {
        let mut stmt = self.store.conn.prepare_cached(
            "SELECT world_id, liked_at FROM world_likes WHERE account_id = ?1
             ORDER BY liked_at, world_id",
        )?;
        let rows = stmt.query_map([account], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// How many accounts like `world`.
    pub fn count(&self, world: WorldId) -> Result<u32> {
        let count: i64 = self.store.conn.query_row(
            "SELECT COUNT(*) FROM world_likes WHERE world_id = ?1",
            [world],
            |row| row.get(0),
        )?;
        Ok(u32::try_from(count).unwrap_or(u32::MAX))
    }
}
