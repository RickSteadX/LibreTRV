//! The block palette: `prefabs/blocks/mapping/mapping.binfab`.
//!
//! LOCAL (docs/research/s6-content-census.md §5.1): a header-less binfab whose root field 0 is a
//! vector of 329 objects, each naming a placeable prefab in field 3: 315 `placeable/block/...`, the 8
//! player signs `placeable/sign/player/...` and 6 `placeable/mechanical/...` (the census's "329
//! `placeable/block/...` paths" counts these 14 in its categories). The vector position is the
//! palette index. Paths repeat (302 distinct): the music notes appear twice with different field 1,
//! and the game-rule blocks once per variant in field 2.
//!
//! Fields 0 to 2 are even varints, read here zigzag-decoded (doc §4.4). INFERRED from their values in
//! 103-455, they describe the voxel material the block stands for, in the terms of doc §5: field 0 is
//! a block type (24 "placeable colour" on all 70 `color/` blocks, 18 glass on all 36 `glass/`, 55
//! glowing solid on all 25 `glow/`, 10 on all 54 `textured/`), field 1 the voxel `w` byte (1, the
//! metal specular, on 31 of the 34 `metal/` blocks; 3 on every `glass/` block), and field 2 a
//! `0xRRGGBB` colour for colour, glass, glow and metal blocks and a small variant index for the others.
//! The triple of fields 0 to 2 is unique across the 329 entries, consistent with a material to
//! placeable mapping.

use serde::Serialize;

use crate::binfab::{self, Value};
use crate::{Error, Install};

/// Path of the block palette.
pub const BLOCK_MAPPING_PATH: &str = "prefabs/blocks/mapping/mapping.binfab";

/// One palette entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PaletteEntry {
    /// Position in the palette vector.
    pub index: u32,
    /// The block's placeable prefab, e.g. `placeable/block/color/blue_01`.
    pub path: String,
    /// Field 0, zigzag-decoded. INFERRED: the voxel block type (see the module notes).
    pub block_type: Option<i64>,
    /// Field 1, zigzag-decoded. INFERRED: the voxel `w` byte.
    pub flags: Option<i64>,
    /// Field 2, zigzag-decoded. INFERRED: a `0xRRGGBB` colour, or a variant index.
    pub value: Option<i64>,
    /// Fields 0, 1 and 2 as stored, for readings other than the inferred one.
    pub raw: [Option<u64>; 3],
}

/// The block palette in file order: index to placeable prefab path.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct BlockPalette {
    /// Entries by index.
    pub entries: Vec<PaletteEntry>,
}

impl BlockPalette {
    /// Parses the palette binfab. The file must parse to the end and every element must name a path:
    /// a partial palette would silently shift block indices.
    pub fn parse(data: &[u8]) -> Result<Self, Error> {
        let malformed = |reason: String| Error::Malformed {
            path: BLOCK_MAPPING_PATH.to_owned(),
            reason,
        };
        let doc = binfab::parse_sections(data);
        if let Some(failure) = doc.failure {
            return Err(malformed(format!("binfab grammar stopped at {failure}")));
        }
        let items = doc
            .root()
            .and_then(|root| root.items(0))
            .ok_or_else(|| malformed("root field 0 is not a vector".to_owned()))?;
        let mut entries = Vec::with_capacity(items.len());
        for (index, item) in items.iter().enumerate() {
            let object = item
                .as_object()
                .ok_or_else(|| malformed(format!("element {index} is not an object")))?;
            let path = object
                .str(3)
                .filter(|path| !path.is_empty())
                .ok_or_else(|| malformed(format!("element {index} has no path in field 3")))?;
            let zigzag = |n: u64| object.get(n).and_then(Value::as_zigzag);
            entries.push(PaletteEntry {
                index: u32::try_from(index)
                    .map_err(|_| malformed("too many entries".to_owned()))?,
                path: path.to_owned(),
                block_type: zigzag(0),
                flags: zigzag(1),
                value: zigzag(2),
                raw: [0, 1, 2].map(|n| object.get(n).and_then(Value::as_varint)),
            });
        }
        Ok(Self { entries })
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the palette is empty.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The entry at a palette index.
    pub fn get(&self, index: u32) -> Option<&PaletteEntry> {
        self.entries.get(usize::try_from(index).ok()?)
    }

    /// The indices whose placeable path is `path` (ASCII case ignored), in order. A path can have
    /// several (see the module notes).
    pub fn indices_of<'a>(&'a self, path: &'a str) -> impl Iterator<Item = u32> + 'a {
        self.entries
            .iter()
            .filter(move |entry| entry.path.eq_ignore_ascii_case(path))
            .map(|entry| entry.index)
    }

    /// The entry for a material, by the zigzag-decoded fields 0 to 2 (INFERRED: block type, `w`
    /// byte and colour or variant; unique in 103-455).
    pub fn by_material(&self, block_type: i64, flags: i64, value: i64) -> Option<&PaletteEntry> {
        self.entries.iter().find(|entry| {
            (entry.block_type, entry.flags, entry.value)
                == (Some(block_type), Some(flags), Some(value))
        })
    }
}

/// Reads and parses [`BLOCK_MAPPING_PATH`].
pub fn load_block_palette(install: &Install) -> Result<BlockPalette, Error> {
    BlockPalette::parse(&install.read(BLOCK_MAPPING_PATH)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::varint::write_uleb;

    /// A palette binfab in the 103-455 layout: entries of (f0, f1, f2, path).
    fn palette_file(entries: &[(u64, u64, u64, &str)]) -> Vec<u8> {
        let mut out = vec![0x3E];
        write_uleb(((entries.len() as u64) << 7) | 0x2E, &mut out);
        out.push(0x00);
        for (i, (f0, f1, f2, path)) in entries.iter().enumerate() {
            write_uleb(((i as u64) << 4) | 4, &mut out);
            for (token, value) in [(0x00, f0), (0x10, f1), (0x20, f2)] {
                out.push(token);
                write_uleb(*value, &mut out);
            }
            out.push(0x38);
            write_uleb(path.len() as u64, &mut out);
            out.extend_from_slice(path.as_bytes());
            out.push(0x1E);
        }
        out.extend([0x08, 0x1E]);
        out
    }

    #[test]
    fn parses_entries_in_order() {
        let data = palette_file(&[
            (48, 0, 11376, "placeable/block/color/blue_01"),
            (36, 6, 0, "placeable/block/glass/black_01"),
        ]);
        let palette = BlockPalette::parse(&data).expect("palette");
        assert_eq!(palette.len(), 2);
        let blue = palette.get(0).expect("entry 0");
        assert_eq!(blue.path, "placeable/block/color/blue_01");
        assert_eq!(
            (blue.block_type, blue.flags, blue.value),
            (Some(24), Some(0), Some(0x1638))
        );
        assert_eq!(blue.raw, [Some(48), Some(0), Some(11376)]);
        assert_eq!(
            palette.get(1).map(|e| (e.block_type, e.flags)),
            Some((Some(18), Some(3)))
        );
        assert_eq!(
            palette
                .indices_of("Placeable/Block/Glass/Black_01")
                .collect::<Vec<_>>(),
            [1]
        );
        assert_eq!(palette.by_material(24, 0, 0x1638).map(|e| e.index), Some(0));
        assert_eq!(palette.by_material(24, 1, 0x1638), None);
        assert_eq!(palette.get(2), None);
    }

    #[test]
    fn rejects_partial_palettes() {
        let mut data = palette_file(&[
            (48, 0, 1, "placeable/block/color/a"),
            (48, 0, 2, "placeable/block/color/b"),
        ]);
        data.truncate(data.len() - 3);
        assert!(matches!(
            BlockPalette::parse(&data),
            Err(Error::Malformed { .. })
        ));
        let no_path = palette_file(&[(48, 0, 1, "")]);
        assert!(matches!(
            BlockPalette::parse(&no_path),
            Err(Error::Malformed { .. })
        ));
        assert!(matches!(
            BlockPalette::parse(&[0x00, 0x01, 0x1E]),
            Err(Error::Malformed { .. })
        ));
    }
}
