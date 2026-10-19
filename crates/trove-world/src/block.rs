//! Block ids and the block catalog.
//!
//! A [`BlockId`] is an index into the client's block palette,
//! `prefabs/blocks/mapping/mapping.binfab`: 329 entries on build 103-455, each naming a placeable
//! prefab (docs/research/s6-content-census.md §5.1, read by `trove_content::tables::BlockPalette`).
//! Using palette indices as the world's block ids is INFERRED ([`crate::provisional`]); S7b and S7c
//! show what chunk and edit messages carry.
//!
//! Persisted blocks are not stored by index, which a content patch could shift, but by
//! [`BlockKey`]: the entry's prefab path and its fields 0 to 2 as stored (INFERRED by trove-content
//! to be the voxel material, and unique across the 103-455 palette). [`BlockCatalog::find`] maps a
//! key back to the current index.

use std::collections::HashMap;
use std::fmt;

use trove_content::tables::BlockPalette;

use crate::error::WorldError;
use crate::voxels;

/// A block palette index (INFERRED representation, see the module notes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockId(pub u32);

impl fmt::Display for BlockId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// The content of one block position.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Block {
    /// Empty space. Not a palette entry; the wire encoding of air is unknown until S7b.
    #[default]
    Air,
    /// A block from the palette.
    Palette(BlockId),
}

impl Block {
    /// The palette id, unless the block is air.
    pub fn id(self) -> Option<BlockId> {
        match self {
            Block::Air => None,
            Block::Palette(id) => Some(id),
        }
    }

    /// Whether the block is air.
    pub fn is_air(self) -> bool {
        self == Block::Air
    }
}

impl fmt::Display for Block {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Block::Air => f.write_str("air"),
            Block::Palette(id) => fmt::Display::fmt(id, f),
        }
    }
}

/// What identifies a palette entry across content patches.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BlockKey {
    /// The placeable prefab path, e.g. `placeable/block/color/blue_01`.
    pub path: String,
    /// Fields 0 to 2 of the palette entry as stored (`PaletteEntry::raw`).
    pub raw: [Option<u64>; 3],
}

impl BlockKey {
    /// A key with no stored fields, for fixtures.
    pub fn path(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            raw: [None; 3],
        }
    }
}

/// One catalog entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockEntry {
    /// The palette index.
    pub id: BlockId,
    /// Its identity.
    pub key: BlockKey,
}

/// The palette, indexed for lookups by id, by key and by path.
#[derive(Clone, Debug, Default)]
pub struct BlockCatalog {
    entries: Vec<BlockEntry>,
    /// (ASCII-lowercased path, raw fields) to the first id with that key.
    by_key: HashMap<(String, [Option<u64>; 3]), BlockId>,
    /// ASCII-lowercased path to every id with that path, in order.
    by_path: HashMap<String, Vec<BlockId>>,
}

impl BlockCatalog {
    /// The catalog of a parsed palette. The id of an entry is its position, as in
    /// [`BlockPalette::get`]. Fails on an empty palette.
    pub fn from_palette(palette: &BlockPalette) -> Result<Self, WorldError> {
        Self::from_keys(palette.entries.iter().map(|entry| BlockKey {
            path: entry.path.clone(),
            raw: entry.raw,
        }))
    }

    /// A catalog from keys in palette order, for fixtures and tools. Fails when there are none,
    /// when a path is empty or longer than [`voxels::MAX_PATH_LEN`] bytes (so every block can be
    /// persisted), or with more than `u32::MAX` keys.
    pub fn from_keys(keys: impl IntoIterator<Item = BlockKey>) -> Result<Self, WorldError> {
        let mut catalog = Self::default();
        for (position, key) in keys.into_iter().enumerate() {
            if key.path.is_empty() || key.path.len() as u64 > voxels::MAX_PATH_LEN {
                return Err(WorldError::InvalidContent(format!(
                    "block palette entry {position} has an empty or over-long path"
                )));
            }
            let id = BlockId(u32::try_from(position).map_err(|_| {
                WorldError::InvalidContent("block palette has too many entries".into())
            })?);
            let folded = key.path.to_ascii_lowercase();
            catalog
                .by_key
                .entry((folded.clone(), key.raw))
                .or_insert(id);
            catalog.by_path.entry(folded).or_default().push(id);
            catalog.entries.push(BlockEntry { id, key });
        }
        if catalog.entries.is_empty() {
            return Err(WorldError::InvalidContent(
                "the block palette is empty".into(),
            ));
        }
        Ok(catalog)
    }

    /// Number of palette entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the catalog is empty (never true for a catalog built by this module).
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The entry with this id.
    pub fn get(&self, id: BlockId) -> Option<&BlockEntry> {
        self.entries.get(usize::try_from(id.0).ok()?)
    }

    /// Whether the id names a palette entry.
    pub fn contains(&self, id: BlockId) -> bool {
        self.get(id).is_some()
    }

    /// Whether the block is air or a palette entry.
    pub fn is_known(&self, block: Block) -> bool {
        block.id().is_none_or(|id| self.contains(id))
    }

    /// Every entry in palette order.
    pub fn iter(&self) -> impl Iterator<Item = &BlockEntry> {
        self.entries.iter()
    }

    /// The current id of a persisted key: the entry with the same path (ASCII case ignored) and
    /// fields, else the only entry with that path. `None` when the key matches no entry or
    /// several entries share the path but none has the same fields.
    pub fn find(&self, key: &BlockKey) -> Option<BlockId> {
        let folded = key.path.to_ascii_lowercase();
        if let Some(&id) = self.by_key.get(&(folded.clone(), key.raw)) {
            return Some(id);
        }
        match self.by_path.get(&folded).map(Vec::as_slice) {
            Some(&[only]) => Some(only),
            _ => None,
        }
    }

    /// Ids of the entries whose path is `path` (ASCII case ignored), in palette order.
    pub fn ids_of_path(&self, path: &str) -> &[BlockId] {
        self.by_path
            .get(&path.to_ascii_lowercase())
            .map_or(&[], Vec::as_slice)
    }

    /// The first entry whose path starts with `prefix` (ASCII case ignored).
    pub fn first_with_prefix(&self, prefix: &str) -> Option<BlockId> {
        let prefix = prefix.to_ascii_lowercase();
        self.entries
            .iter()
            .find(|entry| entry.key.path.to_ascii_lowercase().starts_with(&prefix))
            .map(|entry| entry.id)
    }

    /// The first entry matching one of `prefixes`, tried in order, else the first entry.
    pub(crate) fn pick(&self, prefixes: &[&str]) -> Option<BlockId> {
        prefixes
            .iter()
            .find_map(|prefix| self.first_with_prefix(prefix))
            .or_else(|| self.entries.first().map(|entry| entry.id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use trove_content::tables::PaletteEntry;

    fn entry(index: u32, path: &str, raw: [Option<u64>; 3]) -> PaletteEntry {
        PaletteEntry {
            index,
            path: path.into(),
            block_type: None,
            flags: None,
            value: None,
            raw,
        }
    }

    fn palette() -> BlockPalette {
        BlockPalette {
            entries: vec![
                entry(
                    0,
                    "placeable/block/color/blue_01",
                    [Some(48), Some(0), Some(1)],
                ),
                entry(
                    1,
                    "placeable/block/music/note",
                    [Some(10), Some(2), Some(0)],
                ),
                entry(
                    2,
                    "placeable/block/music/note",
                    [Some(10), Some(4), Some(0)],
                ),
                entry(
                    3,
                    "placeable/block/textured/stone_01",
                    [Some(20), Some(0), Some(7)],
                ),
            ],
        }
    }

    #[test]
    fn ids_are_palette_positions() {
        let catalog = BlockCatalog::from_palette(&palette()).unwrap();
        assert_eq!(catalog.len(), 4);
        assert_eq!(
            catalog.get(BlockId(3)).map(|e| e.key.path.as_str()),
            Some("placeable/block/textured/stone_01")
        );
        assert!(catalog.get(BlockId(4)).is_none());
        assert!(catalog.get(BlockId(u32::MAX)).is_none());
        assert!(catalog.is_known(Block::Air));
        assert!(catalog.is_known(Block::Palette(BlockId(0))));
        assert!(!catalog.is_known(Block::Palette(BlockId(4))));
    }

    #[test]
    fn find_prefers_exact_keys_and_falls_back_to_a_unique_path() {
        let catalog = BlockCatalog::from_palette(&palette()).unwrap();
        let note = |flags| BlockKey {
            path: "Placeable/Block/Music/Note".into(),
            raw: [Some(10), Some(flags), Some(0)],
        };
        assert_eq!(catalog.find(&note(4)), Some(BlockId(2)));
        assert_eq!(catalog.find(&note(2)), Some(BlockId(1)));
        // Same path twice, fields changed: ambiguous.
        assert_eq!(catalog.find(&note(9)), None);
        // A unique path survives a change of its fields.
        let moved = BlockKey {
            path: "placeable/block/textured/stone_01".into(),
            raw: [Some(99), None, None],
        };
        assert_eq!(catalog.find(&moved), Some(BlockId(3)));
        assert_eq!(catalog.find(&BlockKey::path("placeable/block/gone")), None);
        assert_eq!(
            catalog.ids_of_path("placeable/block/music/NOTE"),
            &[BlockId(1), BlockId(2)]
        );
    }

    #[test]
    fn prefix_lookup_and_pick() {
        let catalog = BlockCatalog::from_palette(&palette()).unwrap();
        assert_eq!(
            catalog.first_with_prefix("placeable/block/textured/"),
            Some(BlockId(3))
        );
        assert_eq!(catalog.first_with_prefix("placeable/sign/"), None);
        assert_eq!(
            catalog.pick(&["placeable/sign/", "placeable/block/music/"]),
            Some(BlockId(1))
        );
        assert_eq!(catalog.pick(&["nothing/"]), Some(BlockId(0)));
    }

    #[test]
    fn empty_palettes_and_paths_are_rejected() {
        assert!(matches!(
            BlockCatalog::from_palette(&BlockPalette::default()),
            Err(WorldError::InvalidContent(_))
        ));
        assert!(BlockCatalog::from_keys([BlockKey::path("")]).is_err());
        let long = "p".repeat(voxels::MAX_PATH_LEN as usize + 1);
        assert!(BlockCatalog::from_keys([BlockKey::path(long)]).is_err());
    }
}
