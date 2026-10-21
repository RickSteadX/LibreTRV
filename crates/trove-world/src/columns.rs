//! Terrain read from map columns ([`ColumnTerrain`]): the cells of the columns a world entry sends
//! where there are some, and one flat vertical profile everywhere else.
//!
//! A map column is the 16 × 256 × 16 block body of `WORLD_MAP_DATA` (a `kiwid` container,
//! [`trove_content::kiwi`]; docs/research/s9-map-columns.md). Its cells hold blueprint voxel types
//! and colours, not palette indices; most of them, the plaza's kind 23 among them, are no block a
//! player can hold (s9 sections 3 and 12). So this terrain keeps only what it can be sure of,
//! whether a cell holds a block, and shows every block as one ground block from the palette. That
//! is enough for what trove-world does with terrain: edits and their guards, cornerstone placement,
//! and the spawn on the floor the client sees. troved puts the captured cell itself back where an
//! edit is refused.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use trove_content::kiwi::{self, KiwiColumn};

use crate::block::{Block, BlockCatalog, BlockId};
use crate::error::WorldError;
use crate::geom::{BlockPos, Position};
use crate::provisional;
use crate::terrain::TerrainGenerator;

/// Blocks along each horizontal edge of a map column (FACT: 16, the chunk edge of `kiwic`).
pub const COLUMN_EDGE: i32 = kiwi::CHUNK_EDGE as i32;

/// Height of a map column, from y 0 (FACT: 16 chunks of 16).
pub const COLUMN_HEIGHT: i32 = kiwi::COLUMN_HEIGHT as i32;

/// Cells of one map column.
const COLUMN_CELLS: usize = (COLUMN_EDGE * COLUMN_EDGE * COLUMN_HEIGHT) as usize;

/// The minimum corner `(x, z)` of the map column holding the block column at `(x, z)`.
pub fn column_origin(x: i32, z: i32) -> [i32; 2] {
    [
        x.div_euclid(COLUMN_EDGE) * COLUMN_EDGE,
        z.div_euclid(COLUMN_EDGE) * COLUMN_EDGE,
    ]
}

/// Which cells of one map column hold a block: any kind other than air (kind 0).
#[derive(Clone, PartialEq, Eq)]
pub struct BaseColumn {
    origin: [i32; 2],
    /// One bit per cell, at `y * 256 + z * 16 + x` (the cell order of the column's chunks).
    solid: Box<[u64]>,
}

impl fmt::Debug for BaseColumn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let solid: u32 = self.solid.iter().map(|word| word.count_ones()).sum();
        f.debug_struct("BaseColumn")
            .field("origin", &self.origin)
            .field("solid", &solid)
            .finish()
    }
}

impl BaseColumn {
    /// The column at `origin` (its minimum corner, a multiple of 16 on both axes) from a decoded
    /// `kiwid`. A chunk without cells is read as air (INFERRED, s9 section 3).
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidContent`] when `origin` is not a multiple of 16.
    pub fn from_kiwi(origin: [i32; 2], column: &KiwiColumn) -> Result<Self, WorldError> {
        let mut base = Self::empty(origin)?;
        for (k, chunk) in column.chunks.iter().enumerate().take(kiwi::COLUMN_CHUNKS) {
            let Some(cells) = &chunk.cells else {
                continue;
            };
            for (index, &kind) in cells.kind.iter().enumerate() {
                if kind != 0 {
                    base.set(k * kiwi::CHUNK_CELLS + index);
                }
            }
        }
        Ok(base)
    }

    /// The column at `origin` whose cells are solid where `solid(y)` says, at every `(x, z)`.
    ///
    /// # Errors
    ///
    /// As [`BaseColumn::from_kiwi`].
    pub fn layered(origin: [i32; 2], solid: impl Fn(i32) -> bool) -> Result<Self, WorldError> {
        let mut base = Self::empty(origin)?;
        let layer = (COLUMN_EDGE * COLUMN_EDGE) as usize;
        for y in 0..COLUMN_HEIGHT {
            if solid(y) {
                let start = y as usize * layer;
                for index in start..start + layer {
                    base.set(index);
                }
            }
        }
        Ok(base)
    }

    fn empty(origin: [i32; 2]) -> Result<Self, WorldError> {
        if origin.iter().any(|v| v.rem_euclid(COLUMN_EDGE) != 0) {
            return Err(WorldError::InvalidContent(format!(
                "a map column's origin {},{} is not a multiple of {COLUMN_EDGE}",
                origin[0], origin[1]
            )));
        }
        Ok(Self {
            origin,
            solid: vec![0u64; COLUMN_CELLS / 64].into_boxed_slice(),
        })
    }

    fn set(&mut self, index: usize) {
        if let Some(word) = self.solid.get_mut(index / 64) {
            *word |= 1 << (index % 64);
        }
    }

    /// The column's minimum corner `(x, z)`.
    pub fn origin(&self) -> [i32; 2] {
        self.origin
    }

    /// Whether the cell at column-local `x`, `z` (0 to 15) and height `y` (0 to 255) holds a
    /// block; `false` outside the column.
    pub fn is_solid(&self, x: i32, y: i32, z: i32) -> bool {
        if !(0..COLUMN_EDGE).contains(&x)
            || !(0..COLUMN_EDGE).contains(&z)
            || !(0..COLUMN_HEIGHT).contains(&y)
        {
            return false;
        }
        let index = ((y * COLUMN_EDGE + z) * COLUMN_EDGE + x) as usize;
        self.solid
            .get(index / 64)
            .is_some_and(|word| word & (1 << (index % 64)) != 0)
    }

    /// The highest `y` at column-local `x`, `z` that holds a block.
    pub fn top_solid_y(&self, x: i32, z: i32) -> Option<i32> {
        (0..COLUMN_HEIGHT).rev().find(|&y| self.is_solid(x, y, z))
    }

    /// Feeds the column into an FNV-1a digest.
    fn digest(&self, hash: &mut u64) {
        for value in self.origin {
            fnv(hash, &value.to_le_bytes());
        }
        for word in &self.solid {
            fnv(hash, &word.to_le_bytes());
        }
    }
}

/// 64-bit FNV-1a over `bytes`, continuing from `hash`.
fn fnv(hash: &mut u64, bytes: &[u8]) {
    for &byte in bytes {
        *hash ^= u64::from(byte);
        *hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
    }
}

/// The FNV-1a offset basis.
const FNV_START: u64 = 0xCBF2_9CE4_8422_2325;

/// Terrain from map columns: the given columns' cells where there is one, and the flat profile
/// `beyond` (solid or not, per height, the same at every `(x, z)`) everywhere else. Every solid
/// cell is one ground block of the palette (module docs). Players appear standing on the top
/// solid cell of the spawn column, so trove-world puts them on the floor the client shows.
///
/// Cloning is cheap: the columns are shared.
#[derive(Clone)]
pub struct ColumnTerrain {
    inner: Arc<Inner>,
}

struct Inner {
    columns: HashMap<[i32; 2], BaseColumn>,
    /// Solid or not at each height `0..256`, beyond the columns.
    beyond: Vec<bool>,
    ground: BlockId,
    spawn: Position,
    profile_id: String,
}

impl fmt::Debug for ColumnTerrain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ColumnTerrain")
            .field("columns", &self.inner.columns.len())
            .field("beyond_top", &self.beyond_top())
            .field("spawn", &self.inner.spawn)
            .finish()
    }
}

impl ColumnTerrain {
    /// The terrain of `columns`, `beyond` elsewhere (`beyond[y]` for height `y`; heights past its
    /// end are air), with every block shown as the palette's ground block (picked as
    /// [`crate::FlatTerrain::plain`] picks it) and the spawn on the column `spawn_column`.
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidContent`] for an empty palette or two columns at the same origin.
    pub fn new(
        columns: impl IntoIterator<Item = BaseColumn>,
        beyond: &[bool],
        blocks: &BlockCatalog,
        spawn_column: [i32; 2],
    ) -> Result<Self, WorldError> {
        let ground = blocks
            .pick(provisional::GROUND_BLOCK_PREFIXES)
            .ok_or_else(|| WorldError::InvalidContent("the block palette is empty".into()))?;
        let mut map = HashMap::new();
        for column in columns {
            let origin = column.origin;
            if map.insert(origin, column).is_some() {
                return Err(WorldError::InvalidContent(format!(
                    "two map columns at {},{}",
                    origin[0], origin[1]
                )));
            }
        }
        let beyond: Vec<bool> = beyond
            .iter()
            .copied()
            .take(COLUMN_HEIGHT as usize)
            .collect();
        let mut origins: Vec<[i32; 2]> = map.keys().copied().collect();
        origins.sort_unstable();
        let mut digest = FNV_START;
        for origin in &origins {
            if let Some(column) = map.get(origin) {
                column.digest(&mut digest);
            }
        }
        for &solid in &beyond {
            fnv(&mut digest, &[u8::from(solid)]);
        }
        let mut terrain = Inner {
            columns: map,
            beyond,
            ground,
            spawn: Position::new(0.0, 0.0, 0.0),
            profile_id: String::new(),
        };
        let [sx, sz] = spawn_column;
        let floor = terrain.top_solid_y(sx, sz).unwrap_or(-1);
        terrain.spawn = Position::standing_on(BlockPos::new(sx, floor, sz));
        terrain.profile_id = format!(
            "columns/1 columns={} digest={digest:016x} beyond={} ground={} spawn={sx},{sz}",
            origins.len(),
            top_of(&terrain.beyond).map_or_else(|| "none".to_owned(), |y| y.to_string()),
            ground.0,
        );
        Ok(Self {
            inner: Arc::new(terrain),
        })
    }

    /// The highest solid height of the profile beyond the columns.
    pub fn beyond_top(&self) -> Option<i32> {
        top_of(&self.inner.beyond)
    }

    /// The highest `y` holding a block at the block column `(x, z)`.
    pub fn top_solid_y(&self, x: i32, z: i32) -> Option<i32> {
        self.inner.top_solid_y(x, z)
    }

    /// Whether the map column with minimum corner `origin` is one of the given columns.
    pub fn has_column(&self, origin: [i32; 2]) -> bool {
        self.inner.columns.contains_key(&origin)
    }

    /// How many columns were given.
    pub fn column_count(&self) -> usize {
        self.inner.columns.len()
    }
}

/// The highest index of `profile` that is `true`.
fn top_of(profile: &[bool]) -> Option<i32> {
    profile
        .iter()
        .rposition(|&solid| solid)
        .and_then(|y| i32::try_from(y).ok())
}

impl Inner {
    fn is_solid(&self, x: i32, y: i32, z: i32) -> bool {
        if !(0..COLUMN_HEIGHT).contains(&y) {
            return false;
        }
        let origin = column_origin(x, z);
        match self.columns.get(&origin) {
            Some(column) => column.is_solid(x - origin[0], y, z - origin[1]),
            None => self.beyond.get(y as usize).copied().unwrap_or_default(),
        }
    }

    fn top_solid_y(&self, x: i32, z: i32) -> Option<i32> {
        (0..COLUMN_HEIGHT).rev().find(|&y| self.is_solid(x, y, z))
    }
}

impl TerrainGenerator for ColumnTerrain {
    fn profile_id(&self) -> String {
        self.inner.profile_id.clone()
    }

    fn block_at(&self, pos: BlockPos) -> Block {
        if self.inner.is_solid(pos.x, pos.y, pos.z) {
            Block::Palette(self.inner.ground)
        } else {
            Block::Air
        }
    }

    fn spawn(&self) -> Position {
        self.inner.spawn
    }
}

#[cfg(test)]
mod tests {
    use trove_content::kiwi::{Cell, ChunkCells, KiwiChunk};

    use super::*;
    use crate::block::BlockKey;

    fn catalog() -> BlockCatalog {
        BlockCatalog::from_keys([
            BlockKey::path("placeable/block/color/b"),
            BlockKey::path("placeable/block/textured/c"),
        ])
        .unwrap()
    }

    /// A synthetic column: ground up to `top` (inclusive) everywhere, and one pillar at local
    /// (3, 5) up to `top + 4`. Chunks above hold no cells.
    fn kiwi_column(top: usize) -> KiwiColumn {
        let chunks = (0..kiwi::COLUMN_CHUNKS)
            .map(|k| {
                let mut cells = ChunkCells::filled(Cell::default());
                let mut solid = 0u32;
                for y in 0..kiwi::CHUNK_EDGE {
                    let world_y = k * kiwi::CHUNK_EDGE + y;
                    for z in 0..kiwi::CHUNK_EDGE {
                        for x in 0..kiwi::CHUNK_EDGE {
                            let pillar = (x, z) == (3, 5) && world_y <= top + 4;
                            if world_y <= top || pillar {
                                let index = ChunkCells::index(x, y, z).unwrap();
                                cells.set(
                                    index,
                                    Cell {
                                        kind: 3,
                                        data: 0,
                                        light: 0,
                                    },
                                );
                                solid += 1;
                            }
                        }
                    }
                }
                let mut fixed = kiwi::BLANK_FIXED;
                if solid == 0 {
                    return KiwiChunk::empty(fixed);
                }
                let word = kiwi::FIXED_CELLS_WORD;
                fixed[word..word + 4].copy_from_slice(&solid.to_le_bytes());
                KiwiChunk {
                    version: kiwi::KIWI_VERSION,
                    fixed,
                    cells: Some(cells),
                    tail: kiwi::NO_RECORDS.to_vec(),
                }
            })
            .collect();
        KiwiColumn {
            version: kiwi::KIWI_VERSION,
            stamp: 0,
            reserved: 0,
            anchors: Vec::new(),
            anchor_pad: [0; 4],
            chunks,
        }
    }

    #[test]
    fn columns_where_given_the_profile_beyond() {
        let column = BaseColumn::from_kiwi([48, 64], &kiwi_column(40)).unwrap();
        assert_eq!(column.top_solid_y(0, 0), Some(40));
        assert_eq!(column.top_solid_y(3, 5), Some(44));
        assert!(!column.is_solid(16, 0, 0));
        let beyond: Vec<bool> = (0..256).map(|y| y <= 30).collect();
        let terrain = ColumnTerrain::new([column], &beyond, &catalog(), [51, 69]).unwrap();
        assert_eq!(terrain.column_count(), 1);
        assert!(terrain.has_column([48, 64]));
        assert_eq!(terrain.beyond_top(), Some(30));
        // In the column: its cells, as the ground block (the textured one).
        let ground = Block::Palette(BlockId(1));
        assert_eq!(terrain.block_at(BlockPos::new(48, 40, 64)), ground);
        assert_eq!(terrain.block_at(BlockPos::new(63, 41, 79)), Block::Air);
        assert_eq!(terrain.block_at(BlockPos::new(51, 44, 69)), ground);
        // Beyond, on every side: the profile.
        for (x, z) in [(47, 64), (64, 64), (48, 63), (48, 80), (-1000, 3000)] {
            assert_eq!(terrain.block_at(BlockPos::new(x, 30, z)), ground, "{x},{z}");
            assert_eq!(
                terrain.block_at(BlockPos::new(x, 31, z)),
                Block::Air,
                "{x},{z}"
            );
            assert_eq!(terrain.top_solid_y(x, z), Some(30));
        }
        assert_eq!(terrain.block_at(BlockPos::new(0, -1, 0)), Block::Air);
        assert_eq!(terrain.block_at(BlockPos::new(0, 256, 0)), Block::Air);
        // The spawn stands on the pillar of the spawn column.
        assert_eq!(terrain.spawn(), Position::new(51.5, 45.0, 69.5));
        assert!(terrain.profile_id().starts_with("columns/1 columns=1 "));
    }

    #[test]
    fn the_profile_id_follows_the_cells() {
        let beyond: Vec<bool> = (0..256).map(|y| y <= 30).collect();
        let make = |top| {
            let column = BaseColumn::from_kiwi([0, 0], &kiwi_column(top)).unwrap();
            ColumnTerrain::new([column], &beyond, &catalog(), [0, 0]).unwrap()
        };
        assert_eq!(make(40).profile_id(), make(40).profile_id());
        assert_ne!(make(40).profile_id(), make(41).profile_id());
    }

    #[test]
    fn bad_columns_are_refused() {
        assert!(BaseColumn::from_kiwi([8, 0], &kiwi_column(1)).is_err());
        let a = BaseColumn::layered([-16, 32], |y| y < 4).unwrap();
        assert_eq!(a.top_solid_y(15, 15), Some(3));
        assert!(ColumnTerrain::new([a.clone(), a], &[], &catalog(), [0, 0]).is_err());
        let empty = BlockCatalog::from_keys(Vec::<BlockKey>::new());
        if let Ok(empty) = empty {
            assert!(ColumnTerrain::new([], &[], &empty, [0, 0]).is_err());
        }
    }

    #[test]
    fn origins_round_down() {
        assert_eq!(column_origin(0, 15), [0, 0]);
        assert_eq!(column_origin(-1, 16), [-16, 16]);
        assert_eq!(column_origin(-16, -17), [-16, -32]);
        assert_eq!(column_origin(i32::MIN, i32::MAX), [i32::MIN, i32::MAX - 15]);
        // Without columns or a profile, the spawn stands at the bottom and nothing is solid.
        let terrain = ColumnTerrain::new([], &[], &catalog(), [i32::MAX, i32::MIN]).unwrap();
        assert!(terrain.spawn().is_finite());
        assert_eq!(terrain.top_solid_y(5, 5), None);
        assert_eq!(terrain.beyond_top(), None);
    }
}
