//! The persisted voxel format, used for block edits (`chunk_edits.edit_blob`) and cornerstone
//! revisions (`cornerstones.voxel_blob`). libretrv-store leaves both formats to trvd; this module is
//! that format. It is trvd's, not the game's, so it stays stable when the wire mapping changes.
//!
//! ```text
//! blob  = "tvox" version:u8 (1 to 3) dims:uleb x3 nkeys:uleb key x nkeys nvox:uleb voxel x nvox
//!         [version 2 or 3] nwords:uleb word x nwords
//! key   = len:uleb path:utf8[len] mask:u8 field:uleb x popcount(mask)
//! voxel = gap:uleb code:uleb
//! word  = gap:uleb data:uleb
//! ```
//!
//! `uleb` is unsigned LEB128 (at most 10 bytes). `dims` are each in `1..=MAX_DIM`, indices X
//! fastest, then Z, then Y. A key names a block by its prefab path and the fields `mask` lists
//! ([`BlockKey`]), in order of first use. Voxel `k` sits at the sum of the gaps, which strictly
//! increase, `code` 0 air and `k + 1` key `k`. Version 2 adds the data words of some solid voxels
//! (a turned or pressed block's map cell, [`VoxelSet::words`]), at indices that strictly increase
//! the same way. Version 3 is a cornerstone's: its words hold their quarter turns in the lot's
//! frame, where a cornerstone of version 2 holds them as its plot's world showed them
//! ([`VoxelSet::lot_words`]). A blob with no words is written as version 1, so the format older trvd
//! reads is the one it keeps getting. Nothing follows the last voxel or word. Decoding validates everything
//! and never panics or allocates more than the input justifies. A key no current palette entry has
//! is counted in [`VoxelSet::unresolved`], not an error, and a word on no solid voxel is dropped.

use std::collections::{BTreeMap, HashMap};

use crate::block::{Block, BlockCatalog, BlockId, BlockKey};
use crate::geom::volume_of;

/// The first four bytes of every blob.
pub const MAGIC: [u8; 4] = *b"tvox";

/// The format version this module writes for blocks alone, and reads.
pub const VERSION: u8 = 1;

/// The format version with data words ([`encode_with_words`]), which this module also reads.
pub const VERSION_WORDS: u8 = 2;

/// The format version of a cornerstone with data words in its lot's frame ([`encode_lot`]), which
/// this module also reads.
pub const VERSION_LOT_WORDS: u8 = 3;

/// Largest box edge a blob may declare.
const MAX_DIM: u32 = 1024;

/// Most keys a blob may declare.
pub const MAX_KEYS: u64 = 65_536;

/// Longest key path, in bytes.
pub const MAX_PATH_LEN: u64 = 1024;

/// A decoded blob: the voxels of one box.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VoxelSet {
    /// Size of the box, per axis.
    pub dims: [u32; 3],
    /// Block by index inside the box.
    pub voxels: BTreeMap<u32, Block>,
    /// The map cell's whole data word by index, for the solid voxels whose cell carries one other
    /// than its material's (a block's rotation, a pressed block's value).
    pub words: BTreeMap<u32, u32>,
    /// Whether the words hold their quarter turns in a cornerstone lot's own frame, as version 3
    /// does, an unturned block's word among them; else as the world showed them.
    pub lot_words: bool,
    /// Voxels left out because their key names no entry of the current palette.
    pub unresolved: usize,
}

/// Why a blob could not be encoded or decoded. Messages carry counts and indices only.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum BlobError {
    /// The blob does not start with [`MAGIC`].
    #[error("not a voxel blob")]
    BadMagic,
    /// The version byte is none this module reads.
    #[error("voxel blob version {0} is not supported")]
    UnsupportedVersion(u8),
    /// The blob ends in the middle of a field.
    #[error("voxel blob is truncated")]
    Truncated,
    /// A varint is longer than 10 bytes or exceeds 64 bits.
    #[error("voxel blob holds an over-long varint")]
    VarintOverflow,
    /// An axis of the box is outside `1..=MAX_DIM`.
    #[error("voxel box {0:?} is outside 1..={MAX_DIM} on some axis")]
    BadDims([u64; 3]),
    /// More keys than [`MAX_KEYS`].
    #[error("voxel blob declares {0} block keys, more than {MAX_KEYS}")]
    TooManyKeys(u64),
    /// A key is malformed.
    #[error("block key {index} is malformed: {reason}")]
    BadKey {
        /// Position of the key.
        index: u64,
        /// What is wrong.
        reason: &'static str,
    },
    /// More voxels than the box holds.
    #[error("voxel blob declares {count} voxels for a box of {volume}")]
    TooManyVoxels {
        /// Declared count.
        count: u64,
        /// Blocks in the box.
        volume: u64,
    },
    /// A voxel index lies outside the box.
    #[error("voxel index {index} is outside a box of {volume}")]
    IndexOutOfRange {
        /// The index (saturated at `u64::MAX`).
        index: u64,
        /// Blocks in the box.
        volume: u64,
    },
    /// A gap of 0 after the first voxel.
    #[error("voxel indices do not strictly increase")]
    IndexNotIncreasing,
    /// A voxel code names a key the blob does not declare.
    #[error("voxel code {code} names no key (the blob declares {keys})")]
    BadCode {
        code: u64,
        /// Number of declared keys.
        keys: u64,
    },
    /// Bytes after the last voxel.
    #[error("{0} trailing bytes after the last voxel")]
    TrailingBytes(usize),
    /// Encoding met a block id the catalog does not have.
    #[error("block {0} is not in the block palette")]
    UnknownBlock(BlockId),
}

fn check_dims(dims: [u64; 3]) -> Result<[u32; 3], BlobError> {
    let mut out = [0u32; 3];
    for axis in 0..3 {
        out[axis] = u32::try_from(dims[axis])
            .ok()
            .filter(|edge| (1..=MAX_DIM).contains(edge))
            .ok_or(BlobError::BadDims(dims))?;
    }
    Ok(out)
}

fn write_uleb(mut value: u64, out: &mut Vec<u8>) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

/// Encodes the voxels of a box of `dims`. Every index must lie inside the box and every block be
/// air or a catalog entry. The output is deterministic: equal inputs give equal bytes.
pub fn encode(
    dims: [u32; 3],
    voxels: &BTreeMap<u32, Block>,
    catalog: &BlockCatalog,
) -> Result<Vec<u8>, BlobError> {
    encode_with_words(dims, voxels, &BTreeMap::new(), catalog)
}

/// [`encode`] with the data words `words` of solid voxels: version 2 with them,
/// version 1 without; a word on no solid voxel is left out.
pub fn encode_with_words(
    dims: [u32; 3],
    voxels: &BTreeMap<u32, Block>,
    words: &BTreeMap<u32, u32>,
    catalog: &BlockCatalog,
) -> Result<Vec<u8>, BlobError> {
    encode_as(VERSION_WORDS, dims, voxels, words, catalog)
}

/// [`encode_with_words`] of a cornerstone whose words hold their quarter turns in the lot's frame
/// ([`VoxelSet::lot_words`]): version 3 with them.
pub fn encode_lot(
    dims: [u32; 3],
    voxels: &BTreeMap<u32, Block>,
    words: &BTreeMap<u32, u32>,
    catalog: &BlockCatalog,
) -> Result<Vec<u8>, BlobError> {
    encode_as(VERSION_LOT_WORDS, dims, voxels, words, catalog)
}

/// Encodes a box, as version `worded` when it has words.
fn encode_as(
    worded: u8,
    dims: [u32; 3],
    voxels: &BTreeMap<u32, Block>,
    words: &BTreeMap<u32, u32>,
    catalog: &BlockCatalog,
) -> Result<Vec<u8>, BlobError> {
    let words: Vec<(u32, u32)> = (words.iter())
        .filter(|(index, _)| voxels.get(index).is_some_and(|block| !block.is_air()))
        .map(|(&index, &word)| (index, word))
        .collect();
    let dims = check_dims(dims.map(u64::from))?;
    let volume = volume_of(dims);
    let mut key_of: HashMap<BlockId, u64> = HashMap::new();
    let mut keys: Vec<&BlockKey> = Vec::new();
    let mut coded: Vec<(u32, u64)> = Vec::with_capacity(voxels.len());
    for (&index, &block) in voxels {
        if u64::from(index) >= volume {
            return Err(BlobError::IndexOutOfRange {
                index: u64::from(index),
                volume,
            });
        }
        let code = match block {
            Block::Air => 0,
            Block::Palette(id) => match key_of.get(&id) {
                Some(&code) => code,
                None => {
                    let entry = catalog.get(id).ok_or(BlobError::UnknownBlock(id))?;
                    keys.push(&entry.key);
                    let code = keys.len() as u64;
                    key_of.insert(id, code);
                    code
                }
            },
        };
        coded.push((index, code));
    }

    if keys.len() as u64 > MAX_KEYS {
        return Err(BlobError::TooManyKeys(keys.len() as u64));
    }
    let mut out = Vec::with_capacity(16 + keys.len() * 48 + coded.len() * 3);
    out.extend_from_slice(&MAGIC);
    out.push(if words.is_empty() { VERSION } else { worded });
    for edge in dims {
        write_uleb(u64::from(edge), &mut out);
    }
    write_uleb(keys.len() as u64, &mut out);
    for key in keys {
        write_uleb(key.path.len() as u64, &mut out);
        out.extend_from_slice(key.path.as_bytes());
        let mask = key.raw.iter().enumerate().fold(0u8, |mask, (bit, field)| {
            mask | (u8::from(field.is_some()) << bit)
        });
        out.push(mask);
        for field in key.raw.iter().flatten() {
            write_uleb(*field, &mut out);
        }
    }
    write_uleb(coded.len() as u64, &mut out);
    let mut previous: Option<u32> = None;
    for (index, code) in coded {
        let gap = match previous {
            None => index,
            // BTreeMap keys are strictly increasing.
            Some(previous) => index - previous,
        };
        write_uleb(u64::from(gap), &mut out);
        write_uleb(code, &mut out);
        previous = Some(index);
    }
    if !words.is_empty() {
        write_uleb(words.len() as u64, &mut out);
        let mut previous: Option<u32> = None;
        for (index, word) in words {
            // The words' indices are a BTreeMap's, strictly increasing.
            write_uleb(u64::from(index - previous.unwrap_or(0)), &mut out);
            write_uleb(u64::from(word), &mut out);
            previous = Some(index);
        }
    }
    Ok(out)
}

struct Reader<'a> {
    data: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], BlobError> {
        if len > self.data.len() {
            return Err(BlobError::Truncated);
        }
        let (head, rest) = self.data.split_at(len);
        self.data = rest;
        Ok(head)
    }

    fn byte(&mut self) -> Result<u8, BlobError> {
        let (&first, rest) = self.data.split_first().ok_or(BlobError::Truncated)?;
        self.data = rest;
        Ok(first)
    }

    fn uleb(&mut self) -> Result<u64, BlobError> {
        let mut value = 0u64;
        for shift in (0..10).map(|n| n * 7) {
            let byte = self.byte()?;
            let bits = u64::from(byte & 0x7f);
            if shift == 63 && bits > 1 {
                return Err(BlobError::VarintOverflow);
            }
            value |= bits << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(BlobError::VarintOverflow)
    }

    fn remaining(&self) -> usize {
        self.data.len()
    }
}

/// Decodes a blob, resolving its keys against `catalog` (see the module notes).
pub fn decode(bytes: &[u8], catalog: &BlockCatalog) -> Result<VoxelSet, BlobError> {
    if bytes.get(..MAGIC.len()) != Some(&MAGIC[..]) {
        return Err(BlobError::BadMagic);
    }
    let mut reader = Reader {
        data: &bytes[MAGIC.len()..],
    };
    let version = reader.byte()?;
    if !(VERSION..=VERSION_LOT_WORDS).contains(&version) {
        return Err(BlobError::UnsupportedVersion(version));
    }
    let dims = check_dims([reader.uleb()?, reader.uleb()?, reader.uleb()?])?;
    let volume = volume_of(dims);

    let key_count = reader.uleb()?;
    if key_count > MAX_KEYS {
        return Err(BlobError::TooManyKeys(key_count));
    }
    // A key takes at least three bytes (length, one path byte, mask).
    if key_count > (reader.remaining() / 3) as u64 {
        return Err(BlobError::Truncated);
    }
    let mut keys: Vec<Option<BlockId>> = Vec::with_capacity(key_count as usize);
    for index in 0..key_count {
        let bad = |reason| BlobError::BadKey { index, reason };
        let len = reader.uleb()?;
        if len == 0 || len > MAX_PATH_LEN {
            return Err(bad("path length outside 1..=1024"));
        }
        let path = std::str::from_utf8(reader.take(len as usize)?)
            .map_err(|_| bad("path is not UTF-8"))?;
        let mask = reader.byte()?;
        if mask & !0b111 != 0 {
            return Err(bad("reserved mask bits are set"));
        }
        let mut raw = [None; 3];
        for (bit, field) in raw.iter_mut().enumerate() {
            if mask & (1 << bit) != 0 {
                *field = Some(reader.uleb()?);
            }
        }
        keys.push(catalog.find(&BlockKey {
            path: path.to_owned(),
            raw,
        }));
    }

    let count = reader.uleb()?;
    if count > volume {
        return Err(BlobError::TooManyVoxels { count, volume });
    }
    // A voxel takes at least two bytes.
    if count > (reader.remaining() / 2) as u64 {
        return Err(BlobError::Truncated);
    }
    let mut voxels = BTreeMap::new();
    let mut unresolved = 0;
    let mut previous: Option<u64> = None;
    for _ in 0..count {
        let gap = reader.uleb()?;
        let code = reader.uleb()?;
        let index = match previous {
            None => gap,
            Some(_) if gap == 0 => return Err(BlobError::IndexNotIncreasing),
            Some(previous) => previous.saturating_add(gap),
        };
        if index >= volume {
            return Err(BlobError::IndexOutOfRange { index, volume });
        }
        previous = Some(index);
        let block = match code {
            0 => Some(Block::Air),
            code => match usize::try_from(code - 1).ok().and_then(|key| keys.get(key)) {
                Some(resolved) => resolved.map(Block::Palette),
                None => {
                    return Err(BlobError::BadCode {
                        code,
                        keys: key_count,
                    });
                }
            },
        };
        match block {
            // index < volume <= 2^30, so it fits u32.
            Some(block) => {
                voxels.insert(index as u32, block);
            }
            None => unresolved += 1,
        }
    }
    let words = if version == VERSION {
        BTreeMap::new()
    } else {
        read_words(&mut reader, volume, &voxels)?
    };
    if reader.remaining() > 0 {
        return Err(BlobError::TrailingBytes(reader.remaining()));
    }
    Ok(VoxelSet {
        dims,
        voxels,
        words,
        lot_words: version == VERSION_LOT_WORDS,
        unresolved,
    })
}

/// A version 2 or 3 blob's words, those on a solid voxel of `voxels` kept.
fn read_words(
    reader: &mut Reader<'_>,
    volume: u64,
    voxels: &BTreeMap<u32, Block>,
) -> Result<BTreeMap<u32, u32>, BlobError> {
    let count = reader.uleb()?;
    if count > volume {
        return Err(BlobError::TooManyVoxels { count, volume });
    }
    // A word takes at least two bytes.
    if count > (reader.remaining() / 2) as u64 {
        return Err(BlobError::Truncated);
    }
    let mut words = BTreeMap::new();
    let mut previous: Option<u64> = None;
    for _ in 0..count {
        let gap = reader.uleb()?;
        let word = u32::try_from(reader.uleb()?).map_err(|_| BlobError::VarintOverflow)?;
        let index = match previous {
            None => gap,
            Some(_) if gap == 0 => return Err(BlobError::IndexNotIncreasing),
            Some(previous) => previous.saturating_add(gap),
        };
        if index >= volume {
            return Err(BlobError::IndexOutOfRange { index, volume });
        }
        previous = Some(index);
        // index < volume <= 2^30, so it fits u32.
        let index = index as u32;
        if voxels.get(&index).is_some_and(|block| !block.is_air()) {
            words.insert(index, word);
        }
    }
    Ok(words)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn catalog() -> BlockCatalog {
        BlockCatalog::from_keys([
            BlockKey {
                path: "placeable/block/color/blue_01".into(),
                raw: [Some(48), Some(0), Some(11376)],
            },
            BlockKey::path("placeable/block/textured/stone_01"),
            BlockKey {
                path: "placeable/block/glass/black_01".into(),
                raw: [Some(36), None, Some(u64::MAX)],
            },
        ])
        .unwrap()
    }

    fn sample() -> BTreeMap<u32, Block> {
        BTreeMap::from([
            (0, Block::Palette(BlockId(1))),
            (1, Block::Air),
            (7, Block::Palette(BlockId(0))),
            (300, Block::Palette(BlockId(2))),
            (32767, Block::Palette(BlockId(1))),
        ])
    }

    #[test]
    fn round_trips_and_is_deterministic() {
        let catalog = catalog();
        let blob = encode([32, 32, 32], &sample(), &catalog).unwrap();
        assert_eq!(blob, encode([32, 32, 32], &sample(), &catalog).unwrap());
        assert_eq!(&blob[..4], b"tvox");
        let decoded = decode(&blob, &catalog).unwrap();
        assert_eq!(decoded.dims, [32, 32, 32]);
        assert_eq!(decoded.voxels, sample());
        assert_eq!(decoded.unresolved, 0);

        let empty = encode([1, 1, 1], &BTreeMap::new(), &catalog).unwrap();
        let decoded = decode(&empty, &catalog).unwrap();
        assert!(decoded.voxels.is_empty());
        assert_eq!(decoded.dims, [1, 1, 1]);
    }

    #[test]
    fn words_only_on_solid_v2() {
        let catalog = catalog();
        let words = BTreeMap::from([(0, 0x0300_2c70), (1, 5), (300, 0x0100_0000), (301, 9)]);
        let blob = encode_with_words([32, 32, 32], &sample(), &words, &catalog).unwrap();
        assert_eq!(blob[4], VERSION_WORDS);
        let decoded = decode(&blob, &catalog).unwrap();
        assert_eq!(decoded.voxels, sample());
        // 1 is air and 301 holds nothing: left out.
        let kept = BTreeMap::from([(0, 0x0300_2c70), (300, 0x0100_0000)]);
        assert_eq!(decoded.words, kept);
        // No words: version 1, as before.
        let plain = encode_with_words([32, 32, 32], &sample(), &BTreeMap::new(), &catalog);
        assert_eq!(
            plain.unwrap(),
            encode([32, 32, 32], &sample(), &catalog).unwrap()
        );
        // A truncated words section doesn't read.
        assert!(decode(&blob[..blob.len() - 1], &catalog).is_err());
    }

    #[test]
    fn keys_survive_a_reordered_palette() {
        let blob = encode([4, 4, 4], &sample_small(), &catalog()).unwrap();
        // The same blocks in another order, plus a new one: ids shift, paths do not.
        let patched = BlockCatalog::from_keys([
            BlockKey::path("placeable/block/new/thing"),
            BlockKey {
                path: "placeable/block/glass/black_01".into(),
                raw: [Some(36), None, Some(u64::MAX)],
            },
            BlockKey::path("placeable/block/textured/stone_01"),
        ])
        .unwrap();
        let decoded = decode(&blob, &patched).unwrap();
        assert_eq!(
            decoded.voxels,
            BTreeMap::from([(0, Block::Palette(BlockId(2))), (5, Block::Air)])
        );
        // blue_01 is gone from the patched palette.
        assert_eq!(decoded.unresolved, 1);
    }

    fn sample_small() -> BTreeMap<u32, Block> {
        BTreeMap::from([
            (0, Block::Palette(BlockId(1))),
            (3, Block::Palette(BlockId(0))),
            (5, Block::Air),
        ])
    }

    #[test]
    fn encode_rejects_bad_input() {
        let catalog = catalog();
        assert_eq!(
            encode([0, 1, 1], &BTreeMap::new(), &catalog),
            Err(BlobError::BadDims([0, 1, 1]))
        );
        assert_eq!(
            encode([MAX_DIM + 1, 1, 1], &BTreeMap::new(), &catalog),
            Err(BlobError::BadDims([u64::from(MAX_DIM) + 1, 1, 1]))
        );
        assert_eq!(
            encode([2, 2, 2], &BTreeMap::from([(8, Block::Air)]), &catalog),
            Err(BlobError::IndexOutOfRange {
                index: 8,
                volume: 8
            })
        );
        assert_eq!(
            encode(
                [2, 2, 2],
                &BTreeMap::from([(0, Block::Palette(BlockId(3)))]),
                &catalog
            ),
            Err(BlobError::UnknownBlock(BlockId(3)))
        );
    }

    /// Builds a blob by hand: header, then `rest`.
    fn blob(dims: [u64; 3], rest: &[u8]) -> Vec<u8> {
        let mut out = b"tvox\x01".to_vec();
        for edge in dims {
            write_uleb(edge, &mut out);
        }
        out.extend_from_slice(rest);
        out
    }

    #[test]
    fn decode_rejects_malformed_blobs() {
        let catalog = catalog();
        let cases: Vec<(Vec<u8>, BlobError)> = vec![
            (Vec::new(), BlobError::BadMagic),
            (b"tvo".to_vec(), BlobError::BadMagic),
            (b"TVOX\x01".to_vec(), BlobError::BadMagic),
            (b"tvox".to_vec(), BlobError::Truncated),
            (b"tvox\x04".to_vec(), BlobError::UnsupportedVersion(4)),
            (blob([0, 1, 1], &[0, 0]), BlobError::BadDims([0, 1, 1])),
            (
                blob([2000, 1, 1], &[0, 0]),
                BlobError::BadDims([2000, 1, 1]),
            ),
            (
                blob(
                    [1, 1, 1],
                    &[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x02],
                ),
                BlobError::VarintOverflow,
            ),
            (
                blob(
                    [1, 1, 1],
                    &[
                        0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0,
                    ],
                ),
                BlobError::VarintOverflow,
            ),
            (
                blob([1, 1, 1], &[0x81, 0x80, 0x04]),
                BlobError::TooManyKeys(65_537),
            ),
            (blob([1, 1, 1], &[5, 1]), BlobError::Truncated),
            (
                blob([1, 1, 1], &[1, 0, 0, 0]),
                BlobError::BadKey {
                    index: 0,
                    reason: "path length outside 1..=1024",
                },
            ),
            (
                blob([1, 1, 1], &[1, 1, 0xff, 0, 0]),
                BlobError::BadKey {
                    index: 0,
                    reason: "path is not UTF-8",
                },
            ),
            (
                blob([1, 1, 1], &[1, 1, b'a', 0x08, 0]),
                BlobError::BadKey {
                    index: 0,
                    reason: "reserved mask bits are set",
                },
            ),
            (
                blob([2, 1, 1], &[0, 3, 0, 0, 0, 0, 0, 0]),
                BlobError::TooManyVoxels {
                    count: 3,
                    volume: 2,
                },
            ),
            (blob([2, 1, 1], &[0, 2, 0, 0]), BlobError::Truncated),
            (
                blob([2, 1, 1], &[0, 2, 1, 0, 0, 0]),
                BlobError::IndexNotIncreasing,
            ),
            (
                blob([2, 1, 1], &[0, 1, 2, 0]),
                BlobError::IndexOutOfRange {
                    index: 2,
                    volume: 2,
                },
            ),
            (
                blob([2, 1, 1], &[0, 1, 0, 1]),
                BlobError::BadCode { code: 1, keys: 0 },
            ),
            (
                blob([2, 1, 1], &[0, 1, 0, 0, 9]),
                BlobError::TrailingBytes(1),
            ),
        ];
        for (bytes, expected) in cases {
            assert_eq!(
                decode(&bytes, &catalog),
                Err(expected.clone()),
                "{expected}"
            );
        }
    }

    #[test]
    fn decode_resolves_key_paths() {
        let catalog = catalog();
        // One key: textured/stone_01 with no fields; voxel 0 uses it.
        let path = b"placeable/block/textured/stone_01";
        let mut rest = vec![1, path.len() as u8];
        rest.extend_from_slice(path);
        rest.extend_from_slice(&[0, 1, 0, 1]);
        let decoded = decode(&blob([1, 1, 1], &rest), &catalog).unwrap();
        assert_eq!(
            decoded.voxels,
            BTreeMap::from([(0, Block::Palette(BlockId(1)))])
        );
    }

    proptest! {
        #[test]
        fn decode_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..256)) {
            let _ = decode(&bytes, &catalog());
        }

        #[test]
        fn decode_tail_never_panics(tail in proptest::collection::vec(any::<u8>(), 0..256)) {
            let _ = decode(&blob([32, 32, 32], &tail), &catalog());
        }

        #[test]
        fn round_trip(
            dims in [1u32..=40, 1u32..=40, 1u32..=40],
            raw in proptest::collection::btree_map(any::<u32>(), 0u32..4, 0..200),
        ) {
            let catalog = catalog();
            let volume = volume_of(dims) as u32;
            let voxels: BTreeMap<u32, Block> = raw
                .into_iter()
                .map(|(index, block)| {
                    let block = if block == 3 { Block::Air } else { Block::Palette(BlockId(block)) };
                    (index % volume, block)
                })
                .collect();
            let blob = encode(dims, &voxels, &catalog).unwrap();
            let decoded = decode(&blob, &catalog).unwrap();
            prop_assert_eq!(decoded.dims, dims);
            prop_assert_eq!(decoded.voxels, voxels);
            prop_assert_eq!(decoded.unresolved, 0);
        }
    }
}
