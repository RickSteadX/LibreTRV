//! An instance's block edits: held in memory, written to libretrv-store in batches.
//!
//! Edits are grouped in 32-block cubic cells, one `chunk_edits` row per cell holding a
//! [`crate::voxels`] blob of every edited position in the cell (the store keeps the latest blob
//! per cell). The cell size is this crate's own storage choice, independent of the streaming chunk
//! geometry, so a change of [`crate::InstanceConfig::chunk`] needs no data migration.
//! Each blob records the box it was written with, so if this crate's cell size ever changes, rows
//! written with the old size are read back position by position and rewritten in the current
//! cells at the next flush (the old rows stay, older than the rewrite, and loading applies rows
//! oldest first, so the newest value of a position wins).
//!
//! An accepted edit only marks its cell unsaved. Unsaved cells are written by
//! [`EditLayer::flush`] (on leave, on shutdown, before an instance unloads) and by
//! [`EditLayer::flush_due`], which trvd calls on a timer: it writes once the oldest unsaved
//! change has waited [`FlushPolicy::delay`], or at once when [`FlushPolicy::max_dirty_cells`]
//! cells are unsaved. A failed write leaves its cell unsaved for the next attempt.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::{Duration, Instant};

use libretrv_store::{Store, WorldId};
use tracing::{debug, info, warn};

use crate::block::{Block, BlockCatalog};
use crate::error::WorldError;
use crate::geom::{BlockPos, ChunkPos, STORAGE_CELL, local_of_index};
use crate::guard::{BlockPermit, EditTarget};
use crate::provisional;
use crate::voxels;

/// When unsaved edits are written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlushPolicy {
    /// Longest time an edit stays unsaved, give or take one timer period.
    pub delay: Duration,
    /// Number of unsaved cells that triggers a write at the next timer tick.
    pub max_dirty_cells: usize,
}

impl Default for FlushPolicy {
    fn default() -> Self {
        Self {
            delay: provisional::FLUSH_DELAY,
            max_dirty_cells: provisional::FLUSH_MAX_DIRTY_CELLS,
        }
    }
}

/// What loading found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct LoadStats {
    pub(crate) rows: usize,
    pub(crate) edits: usize,
    pub(crate) unresolved: usize,
    pub(crate) regridded: usize,
}

#[derive(Debug, Default)]
pub(crate) struct EditLayer {
    cells: HashMap<ChunkPos, BTreeMap<u32, Block>>,
    /// The map cell's whole data word of edited blocks whose cell carries one other than their
    /// material's (a block's rotation, a pressed block's value), stored with them
    /// ([`voxels::encode_with_words`]).
    words: HashMap<ChunkPos, BTreeMap<u32, u32>>,
    dirty: BTreeSet<ChunkPos>,
    /// When `flush_due` first saw unsaved cells.
    dirty_seen: Option<Instant>,
    len: usize,
}

impl EditLayer {
    /// Reads every persisted edit of `world`, oldest row first.
    pub(crate) fn load(
        store: &mut Store,
        world: WorldId,
        blocks: &BlockCatalog,
    ) -> Result<(Self, LoadStats), WorldError> {
        let mut rows = store.chunk_edits().load_all(world)?;
        rows.sort_by_key(|row| (row.updated_at, row.rev));
        let mut layer = Self::default();
        let mut stats = LoadStats {
            rows: rows.len(),
            ..LoadStats::default()
        };
        for row in rows {
            let cell = [row.cx, row.cy, row.cz];
            let corrupt = |source| WorldError::CorruptChunkEdits {
                world,
                cell,
                source,
            };
            let content = voxels::decode(&row.edit_blob, blocks).map_err(corrupt)?;
            stats.unresolved += content.unresolved;
            let regrid = content.dims != STORAGE_CELL.size();
            let origin =
                [0, 1, 2].map(|axis| i64::from(cell[axis]) * i64::from(content.dims[axis]));
            for (index, block) in content.voxels {
                let pos = local_of_index(index, content.dims).and_then(|local| {
                    BlockPos::from_i64(
                        origin[0] + i64::from(local[0]),
                        origin[1] + i64::from(local[1]),
                        origin[2] + i64::from(local[2]),
                    )
                });
                let Some(pos) = pos else {
                    return Err(WorldError::EditCellOutOfRange { world, cell });
                };
                let target = layer.insert(pos, block);
                if regrid {
                    layer.dirty.insert(target);
                    stats.regridded += 1;
                }
            }
            for (index, word) in content.words {
                let pos = local_of_index(index, content.dims).and_then(|local| {
                    BlockPos::from_i64(
                        origin[0] + i64::from(local[0]),
                        origin[1] + i64::from(local[1]),
                        origin[2] + i64::from(local[2]),
                    )
                });
                if let Some(pos) = pos {
                    layer.put_word(pos, word);
                }
            }
        }
        stats.edits = layer.len;
        if stats.unresolved > 0 {
            warn!(
                world = %world,
                unresolved = stats.unresolved,
                "stored edits name blocks missing from the current palette; those positions show the generated terrain"
            );
        }
        if stats.regridded > 0 {
            info!(world = %world, edits = stats.regridded, "stored edits use another cell size; they are rewritten at the next flush");
        }
        Ok((layer, stats))
    }

    /// Records `block` at `pos`, the word of the block it replaces gone; returns its storage
    /// cell.
    fn insert(&mut self, pos: BlockPos, block: Block) -> ChunkPos {
        let (cell, index) = STORAGE_CELL.locate(pos);
        let previous = self.cells.entry(cell).or_default().insert(index, block);
        if previous.is_none() {
            self.len += 1;
        }
        self.take_word(cell, index);
        cell
    }

    /// Keeps `word` as the data word of the solid edit at `pos`, as loading does.
    fn put_word(&mut self, pos: BlockPos, word: u32) {
        let (cell, index) = STORAGE_CELL.locate(pos);
        self.words.entry(cell).or_default().insert(index, word);
    }

    fn take_word(&mut self, cell: ChunkPos, index: u32) {
        if let Some(words) = self.words.get_mut(&cell) {
            words.remove(&index);
            if words.is_empty() {
                self.words.remove(&cell);
            }
        }
    }

    /// The data word the edit at `pos` carries, if it carries its own.
    pub(crate) fn word(&self, pos: BlockPos) -> Option<u32> {
        let (cell, index) = STORAGE_CELL.locate(pos);
        self.words.get(&cell)?.get(&index).copied()
    }

    /// Sets the data word of the solid edit at `pos` to `word`, or back to its material's with
    /// `None`, and marks its cell unsaved. Returns false (and changes nothing) where no solid
    /// edit stands.
    pub(crate) fn set_word(&mut self, pos: BlockPos, word: Option<u32>) -> bool {
        if self.get(pos).is_none_or(Block::is_air) {
            return false;
        }
        let (cell, index) = STORAGE_CELL.locate(pos);
        match word {
            Some(word) => self.put_word(pos, word),
            None => self.take_word(cell, index),
        }
        self.dirty.insert(cell);
        true
    }

    /// The edited block at `pos`, if any.
    pub(crate) fn get(&self, pos: BlockPos) -> Option<Block> {
        let (cell, index) = STORAGE_CELL.locate(pos);
        self.cells.get(&cell)?.get(&index).copied()
    }

    /// Records an authorised world edit. Returns false (and changes nothing) for a permit aimed at
    /// a cornerstone.
    pub(crate) fn apply(&mut self, permit: &BlockPermit, block: Block) -> bool {
        if permit.target() != EditTarget::World {
            return false;
        }
        let cell = self.insert(permit.pos(), block);
        self.dirty.insert(cell);
        true
    }

    /// Takes the edit at `pos` away, so the generated terrain shows there again, and marks its
    /// cell unsaved: the next flush writes the cell without it. No permit is needed, as for an
    /// admin reset (module `guard`). Returns whether there was an edit.
    pub(crate) fn remove(&mut self, pos: BlockPos) -> bool {
        let (cell, index) = STORAGE_CELL.locate(pos);
        let Some(edits) = self.cells.get_mut(&cell) else {
            return false;
        };
        if edits.remove(&index).is_none() {
            return false;
        }
        self.len -= 1;
        self.take_word(cell, index);
        self.dirty.insert(cell);
        true
    }

    /// Every edited position inside the map column at `origin` (its minimum corner): x and z
    /// within [`crate::COLUMN_EDGE`] blocks of it, y from 0 to the column's top.
    pub(crate) fn positions_in_column(&self, origin: [i32; 2]) -> Vec<BlockPos> {
        let [sx, sy, sz] = STORAGE_CELL.size().map(i64::from);
        let edge = i64::from(crate::COLUMN_EDGE);
        let (ox, oz) = (i64::from(origin[0]), i64::from(origin[1]));
        let cells = |low: i64, size: i64| low.div_euclid(size)..=(low + edge - 1).div_euclid(size);
        let layers = 0..=(i64::from(crate::COLUMN_HEIGHT) - 1).div_euclid(sy);
        let mut positions = Vec::new();
        for cx in cells(ox, sx) {
            for cz in cells(oz, sz) {
                for cy in layers.clone() {
                    let (Ok(x), Ok(y), Ok(z)) =
                        (i32::try_from(cx), i32::try_from(cy), i32::try_from(cz))
                    else {
                        continue;
                    };
                    let cell = ChunkPos { x, y, z };
                    let Some(edits) = self.cells.get(&cell) else {
                        continue;
                    };
                    positions.extend(
                        edits
                            .keys()
                            .filter_map(|&index| STORAGE_CELL.position(cell, index))
                            .filter(|pos| {
                                let [x, y, z] = pos.to_i64();
                                (0..edge).contains(&(x - ox))
                                    && (0..edge).contains(&(z - oz))
                                    && (0..i64::from(crate::COLUMN_HEIGHT)).contains(&y)
                            }),
                    );
                }
            }
        }
        positions
    }

    /// Every edited position, sorted.
    pub(crate) fn positions(&self) -> Vec<BlockPos> {
        let mut positions = Vec::with_capacity(self.len);
        for (&cell, edits) in &self.cells {
            positions.extend(
                edits
                    .keys()
                    .filter_map(|&index| STORAGE_CELL.position(cell, index)),
            );
        }
        positions.sort_unstable();
        positions
    }

    /// Drops every edit, saved or not (after the store discarded them).
    pub(crate) fn clear(&mut self) {
        self.cells.clear();
        self.words.clear();
        self.dirty.clear();
        self.dirty_seen = None;
        self.len = 0;
    }

    /// Number of edited positions.
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// Number of cells with unsaved edits.
    pub(crate) fn dirty_cells(&self) -> usize {
        self.dirty.len()
    }

    /// Writes every unsaved cell, in one transaction. Returns the number written; on error none
    /// is, and every one stays unsaved.
    pub(crate) fn flush(
        &mut self,
        store: &mut Store,
        world: WorldId,
        blocks: &BlockCatalog,
    ) -> Result<usize, WorldError> {
        let (empty, no_words) = (BTreeMap::new(), BTreeMap::new());
        let blobs = (self.dirty.iter())
            .map(|cell| {
                let edits = self.cells.get(cell).unwrap_or(&empty);
                let words = self.words.get(cell).unwrap_or(&no_words);
                let blob = voxels::encode_with_words(STORAGE_CELL.size(), edits, words, blocks);
                Ok((*cell, blob.map_err(WorldError::Encode)?))
            })
            .collect::<Result<Vec<_>, WorldError>>()?;
        let rows = blobs
            .iter()
            .map(|(c, blob)| (c.x, c.y, c.z, blob.as_slice()));
        store.chunk_edits().upsert_all(world, rows)?;
        let written = blobs.len();
        self.dirty.clear();
        self.dirty_seen = None;
        if written > 0 {
            debug!(world = %world, cells = written, "block edits written");
        }
        Ok(written)
    }

    /// Writes the unsaved cells if the policy says it is time (see the module notes).
    pub(crate) fn flush_due(
        &mut self,
        store: &mut Store,
        world: WorldId,
        blocks: &BlockCatalog,
        policy: &FlushPolicy,
        now: Instant,
    ) -> Result<usize, WorldError> {
        if self.dirty.is_empty() {
            self.dirty_seen = None;
            return Ok(0);
        }
        let seen = *self.dirty_seen.get_or_insert(now);
        if self.dirty.len() >= policy.max_dirty_cells
            || now.saturating_duration_since(seen) >= policy.delay
        {
            self.flush(store, world, blocks)
        } else {
            Ok(0)
        }
    }
}
