//! Persisted block edits, one row per edited chunk.
//!
//! The edit blob format and chunk size belong to trvd; the store keeps the latest blob per
//! chunk and a revision that increases by one with every upsert (it restarts at 1 after
//! [`crate::worlds::Worlds::reset`]). Protected areas are enforced by trvd before it writes.

use rusqlite::params;
use time::OffsetDateTime;

use crate::Store;
use crate::encoding;
use crate::error::{Result, StoreError};
use crate::ids::WorldId;
use crate::ts::{self, Ts};
use crate::worlds;

/// The persisted edits of one chunk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChunkEdit {
    /// World the chunk belongs to.
    pub world_id: WorldId,
    /// Chunk x coordinate.
    pub cx: i32,
    /// Chunk y coordinate.
    pub cy: i32,
    /// Chunk z coordinate.
    pub cz: i32,
    /// Encoded edits (format owned by trvd).
    pub edit_blob: Vec<u8>,
    /// Revision, starting at 1 and bumped by every upsert.
    pub rev: i64,
    /// When the blob was last written.
    pub updated_at: OffsetDateTime,
}

/// Stores a chunk's blob and bumps its revision, which it returns.
const UPSERT: &str = "INSERT INTO chunk_edits (world_id, cx, cy, cz, edit_blob, rev, updated_at)
     VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6)
     ON CONFLICT (world_id, cx, cy, cz) DO UPDATE SET
         edit_blob = excluded.edit_blob, rev = chunk_edits.rev + 1, updated_at = excluded.updated_at
     RETURNING rev";

/// A failed upsert's error: a world that is not there as such.
fn upsert_error(err: rusqlite::Error, world: WorldId) -> StoreError {
    if encoding::is_foreign_key_violation(&err) {
        StoreError::WorldNotFound(world)
    } else {
        err.into()
    }
}

/// Chunk edit operations; obtained from [`Store::chunk_edits`].
pub struct ChunkEdits<'s> {
    pub(crate) store: &'s mut Store,
}

impl ChunkEdits<'_> {
    /// Stores the edit blob of a chunk, replacing the previous one, and returns the new revision.
    pub fn upsert(
        &mut self,
        world: WorldId,
        cx: i32,
        cy: i32,
        cz: i32,
        edit_blob: &[u8],
    ) -> Result<i64> {
        self.store
            .conn
            .prepare_cached(UPSERT)?
            .query_row(
                params![world, cx, cy, cz, edit_blob, Ts(ts::now())],
                |row| row.get(0),
            )
            .map_err(|err| upsert_error(err, world))
    }

    /// [`ChunkEdits::upsert`] of each `(cx, cy, cz, blob)` of `edits`, in one transaction:
    /// all are written, or none when one fails.
    pub fn upsert_all<'b>(
        &mut self,
        world: WorldId,
        edits: impl IntoIterator<Item = (i32, i32, i32, &'b [u8])>,
    ) -> Result<()> {
        let tx = self.store.conn.transaction()?;
        {
            let mut put = tx.prepare_cached(UPSERT)?;
            for (cx, cy, cz, blob) in edits {
                put.query_row(params![world, cx, cy, cz, blob, Ts(ts::now())], |row| {
                    row.get::<_, i64>(0)
                })
                .map_err(|err| upsert_error(err, world))?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Every edited chunk of a world, ordered by `(cx, cy, cz)`.
    pub fn load_all(&self, world: WorldId) -> Result<Vec<ChunkEdit>> {
        worlds::load_world(&self.store.conn, world)?;
        let mut stmt = self.store.conn.prepare(
            "SELECT world_id, cx, cy, cz, edit_blob, rev, updated_at
             FROM chunk_edits WHERE world_id = ?1 ORDER BY cx, cy, cz",
        )?;
        let edits = stmt
            .query_map([world], |row| {
                Ok(ChunkEdit {
                    world_id: row.get(0)?,
                    cx: row.get(1)?,
                    cy: row.get(2)?,
                    cz: row.get(3)?,
                    edit_blob: row.get(4)?,
                    rev: row.get(5)?,
                    updated_at: row.get::<_, Ts>(6)?.0,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(edits)
    }
}
