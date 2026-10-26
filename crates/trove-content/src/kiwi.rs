//! Map columns (`kiwid`) and their chunks (`kiwic`): the terrain blob of `WORLD_MAP_DATA` field 2.
//!
//! ```text
//! blob    = zlib, sync-flushed and never finished (like the archives), of a column
//! column  = "kiwid" u32 version u32 stamp u32 reserved u32 n
//!           n x anchor { svarint tag (one byte here), svarint x, svarint y, svarint z }
//!           u32 m (kept as pad[4]; m x scheduled change { f64, svarint x y z, cell } in the
//!           client, none observed and not supported here)
//!           16 x chunk, bottom first; chunk k covers y 16k to 16k + 15
//! chunk   = "kiwic" u32 version u8 fixed[78]
//!           u16 kind[4096] u32 data[4096] u16 light[4096], only if fixed's u32 at 74 is not 0
//!           records: varint b, b x { svarint x y z; varint len; binfab body }   (block entities)
//!                    varint e, e x { varint kind; svarint id; varint len; body } (entities)
//! fixed   = u32 word[16]; varint colour (5 bytes in every observed chunk); u8 flag; u32 word;
//!           u32 cell_count
//! cell    = y * 256 + z * 16 + x, with x, y, z local to the chunk
//! ```
//!
//! The chunk layout is FACT for build 103-457: it is what the client's column reader
//! (`FUN_14094f5b0`) and chunk reader (`FUN_14094f170`) read (docs/research/protocol-map/world.md
//! section 2.1). The first version of this module took it from the data alone, with an 80-byte
//! fixed part that read the cells two bytes late and the records as raw bytes.
//!
//! OBSERVED in the official columns of the S1 and s1b captures: version 29 in every column and
//! chunk, and a colour varint of 5 bytes in every chunk. What most parts mean is UNKNOWN or
//! INFERRED and noted on each field; the fixed part and the records are kept as raw bytes, so
//! [`KiwiColumn::encode`] gives back exactly what [`KiwiColumn::decode`] read.
//!
//! The records after the cells (the chunk's "tail") are two counted lists, so their length comes
//! from their structure: block entities, whose body the client reads with the reflection reader
//! into an object of the cell's block type, and entities in the network framing (INFERRED: the
//! placed objects). [`KiwiChunk::tail`] keeps them as raw bytes, counts included;
//! [`KiwiChunk::records`] reads them. The encoder refuses what would not decode back to itself:
//! cells that disagree with the fixed part's cell count, and records that do not parse.
//!
//! Decoding is strict and bounded: every malformed or truncated column gives a [`KiwiError`], never
//! a panic; the anchor count is checked against the bytes left before anything is reserved, and
//! columns, inflated blobs and tails have size limits.

use std::fmt;

use flate2::{Compress, Compression, FlushCompress};
use thiserror::Error;

use crate::inflate::{self, InflateError};
use crate::reader::Reader;
use crate::varint::{self, VarintError};

/// The magic at the start of every column.
pub const COLUMN_MAGIC: &[u8; 5] = b"kiwid";
/// The magic at the start of every chunk.
pub const CHUNK_MAGIC: &[u8; 5] = b"kiwic";
/// The format version of columns and chunks (OBSERVED: 29 in every column and chunk of s1 and s1b).
pub const KIWI_VERSION: u32 = 29;
/// Chunks per column, bottom first.
pub const COLUMN_CHUNKS: usize = 16;
/// Cells along each edge of a chunk.
pub const CHUNK_EDGE: usize = 16;
/// Blocks in a column, from y 0 up: 16 chunks of 16.
pub const COLUMN_HEIGHT: usize = COLUMN_CHUNKS * CHUNK_EDGE;
/// Cells in a chunk.
pub const CHUNK_CELLS: usize = CHUNK_EDGE * CHUNK_EDGE * CHUNK_EDGE;
/// Length of a chunk's fixed part, after its magic and version: sixteen words, the colour varint (5
/// bytes), a byte, a word and the cell count.
pub const CHUNK_FIXED_LEN: usize = 78;
/// The records of a chunk without block entities or entities: two zero counts.
pub const NO_RECORDS: [u8; 2] = [0, 0];
/// Length of a chunk without cells or records: magic, version, fixed part and two zero counts.
pub const EMPTY_CHUNK_LEN: usize = CHUNK_MAGIC.len() + 4 + CHUNK_FIXED_LEN + NO_RECORDS.len();
/// Offset in the fixed part of the cell count, which is non-zero exactly when the chunk has cells
/// (FACT: the chunk reader reads the cells when it is not 0).
pub const FIXED_CELLS_WORD: usize = 74;
/// Offset in the fixed part of the colour varint, which must take exactly 5 bytes here.
const FIXED_COLOUR: usize = 64;
/// A fixed part of zeros for made-up chunks, its colour varint (0) written in 5 bytes.
pub const BLANK_FIXED: [u8; CHUNK_FIXED_LEN] = {
    let mut fixed = [0u8; CHUNK_FIXED_LEN];
    let mut i = 0;
    while i < 4 {
        fixed[FIXED_COLOUR + i] = 0x80;
        i += 1;
    }
    fixed
};
/// Bytes of a chunk before its cells: magic, version and fixed part.
const CHUNK_HEAD_LEN: usize = CHUNK_MAGIC.len() + 4 + CHUNK_FIXED_LEN;
/// Length of a chunk's cells: `u16 kind`, `u32 data` and `u16 light` for each of its 4,096 cells.
pub const CELLS_LEN: usize = CHUNK_CELLS * 8;
/// Upper bound for an inflated column. The largest of the 6,091 in S1 and s1b is 537,958 bytes.
pub const MAX_COLUMN_INFLATED: usize = 1 << 20;
/// Upper bound for one chunk's tail. The longest of the 7,536 in S1 and s1b is 108,784 bytes.
pub const MAX_CHUNK_TAIL: usize = 512 << 10;

/// Magic plus the four `u32` header words.
const COLUMN_HEADER_LEN: usize = COLUMN_MAGIC.len() + 16;
/// What separates chunks: the chunk magic and the version, little-endian.
const CHUNK_MARKER: &[u8; 9] = b"kiwic\x1d\x00\x00\x00";
/// Smallest anchor record: a tag and three one-byte varints.
const MIN_ANCHOR_LEN: usize = 4;

/// A decoded map column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KiwiColumn {
    /// Format version, [`KIWI_VERSION`].
    pub version: u32,
    /// The low half of the column's owner, an entity id: FACT, the client reads this word and
    /// [`KiwiColumn::reserved`] as one `u64` and stores it as the column's owner, which
    /// `WORLD_MAP_DATA` fields 4 and 5 override (docs/research/protocol-map/world.md section 2.4).
    /// OBSERVED: 0 in most columns; 1 in most columns of a world entry, which also carry field 4;
    /// otherwise values from about 5,000 to 350,000 (INFERRED: entity ids). The name is the one this
    /// module gave it before the reader was known.
    pub stamp: u32,
    /// The high half of the owner ([`KiwiColumn::stamp`]). OBSERVED: always 0.
    pub reserved: u32,
    /// Block positions listed before the chunks.
    pub anchors: Vec<Anchor>,
    /// The four bytes after the anchors: FACT, the client reads them as the count of a list of
    /// scheduled cell changes that follows. OBSERVED: always zero; a column with a non-zero count
    /// fails to decode here.
    pub anchor_pad: [u8; 4],
    /// The [`COLUMN_CHUNKS`] chunks, bottom first.
    pub chunks: Vec<KiwiChunk>,
}

/// A block position listed in a column's header.
///
/// OBSERVED: absolute block coordinates inside the column, three in four on the terrain's top
/// solid cell or the one below it. Meaning UNKNOWN; they are not the entity anchors of blueprints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Anchor {
    /// The record's first byte, a zigzag varint to the client (FACT), so one byte only while the
    /// tag is below 64. OBSERVED: 8 (mostly on dirt or grass), 6 (mostly on stone) or 14 (mostly
    /// on air), which are 4, 3 and 7; meaning UNKNOWN.
    pub tag: u8,
    /// x, y, z: absolute block coordinates, zigzag varints on the wire.
    pub pos: [i32; 3],
}

/// One 16 x 16 x 16 chunk of a column.
#[derive(Clone, PartialEq, Eq)]
pub struct KiwiChunk {
    /// Format version, [`KIWI_VERSION`].
    pub version: u32,
    /// The fixed part, kept raw (see [`KiwiChunk::fixed_f32`] and [`KiwiChunk::fixed_parts`]). Its
    /// cell count at [`FIXED_CELLS_WORD`] is non-zero exactly when the chunk has cells.
    pub fixed: [u8; CHUNK_FIXED_LEN],
    /// The cells; `None` for a chunk without (INFERRED: all air).
    pub cells: Option<ChunkCells>,
    /// The records after the cells (or after the fixed part in a chunk without cells), raw, their
    /// two counts included: [`NO_RECORDS`] in a chunk without any. See [`KiwiChunk::records`].
    pub tail: Vec<u8>,
}

impl fmt::Debug for KiwiChunk {
    // Lengths only: the tail holds bytes of a capture.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KiwiChunk")
            .field("version", &self.version)
            .field("cells", &self.cells)
            .field("tail", &format_args!("<{} bytes>", self.tail.len()))
            .finish_non_exhaustive()
    }
}

impl KiwiChunk {
    /// A chunk without cells or records, with this fixed part (whose cell count at
    /// [`FIXED_CELLS_WORD`] must be zero for the chunk to encode).
    pub fn empty(fixed: [u8; CHUNK_FIXED_LEN]) -> Self {
        Self {
            version: KIWI_VERSION,
            fixed,
            cells: None,
            tail: NO_RECORDS.to_vec(),
        }
    }

    /// Whether the fixed part says the chunk has cells: its cell count at [`FIXED_CELLS_WORD`] is
    /// not zero. OBSERVED: it is at least the non-air cell count.
    pub fn fixed_says_cells(&self) -> bool {
        fixed_says_cells(&self.fixed)
    }

    /// Whether the chunk has neither block entities nor entities.
    pub fn has_no_records(&self) -> bool {
        self.tail == NO_RECORDS
    }

    /// The block entities and entities of the chunk, read from [`KiwiChunk::tail`].
    pub fn records(&self) -> Result<ChunkRecords, KiwiError> {
        let mut r = Reader::at(&self.tail, 0);
        let records = read_records(&mut r)?;
        if r.remaining() != 0 {
            return Err(KiwiError::Truncated {
                what: "chunk records",
                offset: r.pos(),
            });
        }
        Ok(records)
    }

    /// The fixed part's first 64 bytes as sixteen little-endian `f32`. OBSERVED: all between 0 and
    /// 1, sixteen different values in every chunk, empty ones included; meaning UNKNOWN.
    pub fn fixed_f32(&self) -> [f32; 16] {
        let (words, _) = self.fixed.as_chunks::<4>();
        std::array::from_fn(|i| words.get(i).map_or(0.0, |w| f32::from_le_bytes(*w)))
    }

    /// The fixed part after its sixteen words (FACT, the chunk reader): the colour varint (the
    /// client stores it byte-swapped), a byte, a word and the cell count. OBSERVED in s1b: the
    /// colour is the same in every chunk; the cell count is at least the non-air cell count.
    /// Meanings of the byte and the word UNKNOWN.
    pub fn fixed_parts(&self) -> FixedParts {
        let colour = Reader::at(&self.fixed, FIXED_COLOUR)
            .uleb()
            .ok()
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(0);
        let word = |at: usize| {
            self.fixed
                .get(at..at + 4)
                .and_then(|w| <[u8; 4]>::try_from(w).ok())
                .map_or(0, u32::from_le_bytes)
        };
        FixedParts {
            colour,
            flag: self.fixed[FIXED_COLOUR + 5],
            word: word(FIXED_COLOUR + 6),
            cell_count: word(FIXED_CELLS_WORD),
        }
    }

    /// Encoded length: magic, version, fixed part, the cells and the records.
    pub fn encoded_len(&self) -> usize {
        CHUNK_HEAD_LEN + self.cells.as_ref().map_or(0, |_| CELLS_LEN) + self.tail.len()
    }
}

/// The parts of a chunk's fixed part after its sixteen words ([`KiwiChunk::fixed_parts`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FixedParts {
    /// The colour varint's value.
    pub colour: u32,
    /// The byte after it.
    pub flag: u8,
    /// The word after that.
    pub word: u32,
    /// The cell count: non-zero exactly when the chunk has cells.
    pub cell_count: u32,
}

/// A chunk's records ([`KiwiChunk::records`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChunkRecords {
    /// Block entities: a position and a binfab body.
    pub block_entities: Vec<BlockEntityRecord>,
    /// Entities: kind, id and body.
    pub entities: Vec<EntityRecord>,
}

impl ChunkRecords {
    /// The records as a chunk's tail holds them (FACT, the client's chunk reader,
    /// docs/research/protocol-map/world.md section 2.1): the block entities' count, each as its
    /// position's three zigzag varints, its body's length and its body, then the entities' count,
    /// each as its kind, its zigzag id, its body's length and its body. No records encode as
    /// [`NO_RECORDS`]; [`KiwiChunk::records`] reads them back.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        varint::write_uleb(self.block_entities.len() as u64, &mut out);
        for record in &self.block_entities {
            for value in record.pos {
                varint::write_uleb(u64::from(varint::zigzag32(value)), &mut out);
            }
            varint::write_uleb(record.body.len() as u64, &mut out);
            out.extend_from_slice(&record.body);
        }
        varint::write_uleb(self.entities.len() as u64, &mut out);
        for record in &self.entities {
            varint::write_uleb(record.kind, &mut out);
            varint::write_uleb(varint::zigzag(record.id), &mut out);
            varint::write_uleb(record.body.len() as u64, &mut out);
            out.extend_from_slice(&record.body);
        }
        out
    }
}

/// One block entity of a chunk.
#[derive(Clone, PartialEq, Eq)]
pub struct BlockEntityRecord {
    /// x, y, z (zigzag varints on the wire), the cell's within the chunk, 0 to 15 each (OBSERVED:
    /// every block entity of the capture of 2026-10-26, each on a cell of the chunk).
    pub pos: [i32; 3],
    /// The body, a binfab object (the client reads it with the reflection reader).
    pub body: Vec<u8>,
}

impl fmt::Debug for BlockEntityRecord {
    // Lengths only: the body holds bytes of a capture.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "BlockEntityRecord({:?}, <{} bytes>)",
            self.pos,
            self.body.len()
        )
    }
}

/// One entity of a chunk.
#[derive(Clone, PartialEq, Eq)]
pub struct EntityRecord {
    /// The entity kind (a varint).
    pub kind: u64,
    /// The entity id (a zigzag varint).
    pub id: i64,
    /// The body: the entity's component list.
    pub body: Vec<u8>,
}

impl fmt::Debug for EntityRecord {
    // Lengths only: the body holds bytes of a capture.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "EntityRecord(kind {}, <{} bytes>)",
            self.kind,
            self.body.len()
        )
    }
}

/// One cell's three values.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Cell {
    /// The block kind; 0 is air. INFERRED: the voxel type of blueprints (1 dirt, 2 grass, 3 stone,
    /// 21 solid, 18 glass, ...; docs/research/p4-content-formats.md section 5), not an index into
    /// the block palette.
    pub kind: u16,
    /// A colour or variant and a fourth byte. OBSERVED on the terrain kinds: the low three bytes
    /// are a placement material's value (`0xRRGGBB`) with its bytes in the order r, g, b from the
    /// low byte up, and the fourth byte is 0 (docs/research/s9-map-columns.md section 12); types
    /// without a real colour hold a dark placeholder.
    pub data: u32,
    /// OBSERVED: the low nibble is 15 in most air cells and 0 in almost every solid one; INFERRED:
    /// sky light.
    pub light: u16,
}

impl Cell {
    /// Whether the cell holds a block.
    pub fn is_solid(&self) -> bool {
        self.kind != 0
    }
}

/// The cells of a full chunk, as the three arrays the chunk stores, each indexed by
/// [`ChunkCells::index`].
#[derive(Clone, PartialEq, Eq)]
pub struct ChunkCells {
    /// Block kinds.
    pub kind: Box<[u16; CHUNK_CELLS]>,
    /// Data words.
    pub data: Box<[u32; CHUNK_CELLS]>,
    /// Light words.
    pub light: Box<[u16; CHUNK_CELLS]>,
}

impl fmt::Debug for ChunkCells {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ChunkCells(<{} solid>)", self.solid_count())
    }
}

impl ChunkCells {
    /// Every cell set to `cell`.
    pub fn filled(cell: Cell) -> Self {
        Self {
            kind: Box::new([cell.kind; CHUNK_CELLS]),
            data: Box::new([cell.data; CHUNK_CELLS]),
            light: Box::new([cell.light; CHUNK_CELLS]),
        }
    }

    /// The array index of the cell at local `(x, y, z)`: `y * 256 + z * 16 + x` (OBSERVED: entities
    /// and anchors stand on the terrain in this order far more often than with x and z swapped,
    /// docs/research/s9-map-columns.md). `None` unless every
    /// coordinate is below 16.
    pub fn index(x: usize, y: usize, z: usize) -> Option<usize> {
        (x < CHUNK_EDGE && y < CHUNK_EDGE && z < CHUNK_EDGE)
            .then_some((y * CHUNK_EDGE + z) * CHUNK_EDGE + x)
    }

    /// The cell at an array index.
    pub fn get(&self, index: usize) -> Option<Cell> {
        Some(Cell {
            kind: *self.kind.get(index)?,
            data: *self.data.get(index)?,
            light: *self.light.get(index)?,
        })
    }

    /// Sets the cell at an array index; `false` if the index is out of range.
    pub fn set(&mut self, index: usize, cell: Cell) -> bool {
        match (
            self.kind.get_mut(index),
            self.data.get_mut(index),
            self.light.get_mut(index),
        ) {
            (Some(kind), Some(data), Some(light)) => {
                (*kind, *data, *light) = (cell.kind, cell.data, cell.light);
                true
            }
            _ => false,
        }
    }

    /// Cells with a block (kind other than 0).
    pub fn solid_count(&self) -> usize {
        self.kind.iter().filter(|&&k| k != 0).count()
    }

    /// Reads the three arrays from exactly [`CELLS_LEN`] bytes.
    fn read(bytes: &[u8]) -> Option<Self> {
        let kind_end = CHUNK_CELLS * 2;
        let data_end = kind_end + CHUNK_CELLS * 4;
        let (kinds, _) = bytes.get(..kind_end)?.as_chunks::<2>();
        let (datas, _) = bytes.get(kind_end..data_end)?.as_chunks::<4>();
        let (lights, _) = bytes.get(data_end..CELLS_LEN)?.as_chunks::<2>();
        let mut cells = Self::filled(Cell::default());
        for (slot, word) in cells.kind.iter_mut().zip(kinds) {
            *slot = u16::from_le_bytes(*word);
        }
        for (slot, word) in cells.data.iter_mut().zip(datas) {
            *slot = u32::from_le_bytes(*word);
        }
        for (slot, word) in cells.light.iter_mut().zip(lights) {
            *slot = u16::from_le_bytes(*word);
        }
        Some(cells)
    }

    fn write(&self, out: &mut Vec<u8>) {
        out.extend(self.kind.iter().flat_map(|v| v.to_le_bytes()));
        out.extend(self.data.iter().flat_map(|v| v.to_le_bytes()));
        out.extend(self.light.iter().flat_map(|v| v.to_le_bytes()));
    }
}

/// Why a column could not be inflated, decoded or encoded. Offsets count from the start of the
/// inflated column. Messages hold field names, offsets and counts, never column bytes.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum KiwiError {
    /// The blob is not a valid zlib stream, or inflates past [`MAX_COLUMN_INFLATED`].
    #[error("column blob: {0}")]
    Inflate(#[from] InflateError),
    /// Bytes after the end of a finished zlib stream.
    #[error("{0} bytes after the end of the finished zlib stream")]
    TrailingAfterStream(usize),
    /// A column, or an encoded one, longer than [`MAX_COLUMN_INFLATED`].
    #[error("column of {len} bytes exceeds the limit of {limit}")]
    TooLarge {
        /// The column's length.
        len: usize,
        /// The limit.
        limit: usize,
    },
    /// A column that does not start with `kiwid`, or a chunk that does not start with `kiwic`.
    #[error("{what} at byte {offset}: wrong magic")]
    BadMagic {
        /// `"column"` or `"chunk"`.
        what: &'static str,
        /// Where it starts.
        offset: usize,
    },
    /// A version other than [`KIWI_VERSION`].
    #[error("{what} at byte {offset}: unsupported version {version}")]
    UnsupportedVersion {
        /// `"column"` or `"chunk"`.
        what: &'static str,
        /// Where the column or chunk starts.
        offset: usize,
        /// The version read.
        version: u32,
    },
    /// The data ends inside a field.
    #[error("truncated {what} at byte {offset}")]
    Truncated {
        /// The field being read.
        what: &'static str,
        /// Where it starts.
        offset: usize,
    },
    /// A varint is malformed or wider than 32 bits.
    #[error("{what} at byte {offset}: {error}")]
    Varint {
        /// The field being read.
        what: &'static str,
        /// Where it starts.
        offset: usize,
        /// The varint failure.
        error: VarintError,
    },
    /// A varint longer than it needs to be, which would not encode back to the same bytes.
    #[error("{what} at byte {offset}: not the shortest varint encoding")]
    NonCanonicalVarint {
        /// The field being read.
        what: &'static str,
        /// Where it starts.
        offset: usize,
    },
    /// Fewer or more chunks than [`COLUMN_CHUNKS`].
    #[error("{found} chunks; a column has {COLUMN_CHUNKS}")]
    ChunkCount {
        /// Chunks found; with too many, the count up to the first extra one.
        found: usize,
    },
    /// A tail longer than [`MAX_CHUNK_TAIL`].
    #[error("chunk {chunk}: tail of {len} bytes exceeds the limit of {limit}")]
    TailTooLarge {
        /// The chunk, 0 at the bottom.
        chunk: usize,
        /// The tail's length.
        len: usize,
        /// The limit.
        limit: usize,
    },
    /// Encoding only: cells on a chunk whose fixed part says it has none, or none where it says
    /// it has some (see [`KiwiChunk::fixed_says_cells`]).
    #[error("chunk {chunk}: the cells disagree with the fixed part's cell count")]
    CellsMismatch {
        /// The chunk, 0 at the bottom.
        chunk: usize,
    },
    /// Encoding only: records that do not parse as the two counted lists.
    #[error("chunk {chunk}: the records do not parse")]
    BadRecords {
        /// The chunk, 0 at the bottom.
        chunk: usize,
    },
    /// A colour varint of other than 5 bytes, which the fixed-size fixed part cannot hold.
    #[error("chunk at byte {offset}: a colour varint of {len} bytes is not supported")]
    UnsupportedColour {
        /// Where the chunk starts.
        offset: usize,
        /// The varint's length.
        len: usize,
    },
    /// The compressor failed.
    #[error("deflate: {0}")]
    Deflate(String),
}

/// Inflates a `WORLD_MAP_DATA` field 2 blob, finished or not, into at most
/// [`MAX_COLUMN_INFLATED`] bytes.
pub fn inflate_column(blob: &[u8]) -> Result<Vec<u8>, KiwiError> {
    let inflated = inflate::inflate_zlib(blob, blob.len().saturating_mul(8), MAX_COLUMN_INFLATED)?;
    if inflated.trailing > 0 {
        return Err(KiwiError::TrailingAfterStream(inflated.trailing));
    }
    Ok(inflated.data)
}

/// Compresses a column the way the official server sends it (OBSERVED): a zlib stream ending in a
/// sync flush, without a final block. Level 6, the `78 9c` header.
pub fn deflate_column(column: &[u8]) -> Result<Vec<u8>, KiwiError> {
    let mut compressor = Compress::new(Compression::default(), true);
    let mut out = Vec::with_capacity(column.len() / 4 + 64);
    loop {
        if out.len() == out.capacity() {
            out.reserve(out.capacity().max(4096));
        }
        let consumed = usize::try_from(compressor.total_in()).unwrap_or(usize::MAX);
        let rest = column.get(consumed..).unwrap_or_default();
        compressor
            .compress_vec(rest, &mut out, FlushCompress::Sync)
            .map_err(|e| KiwiError::Deflate(e.to_string()))?;
        // Done once every byte is in and the flush stopped with room to spare.
        if usize::try_from(compressor.total_in()) == Ok(column.len()) && out.len() < out.capacity()
        {
            return Ok(out);
        }
    }
}

impl KiwiColumn {
    /// Decodes an inflated column.
    pub fn decode(data: &[u8]) -> Result<Self, KiwiError> {
        if data.len() > MAX_COLUMN_INFLATED {
            return Err(KiwiError::TooLarge {
                len: data.len(),
                limit: MAX_COLUMN_INFLATED,
            });
        }
        let magic_len = data.len().min(COLUMN_MAGIC.len());
        if data[..magic_len] != COLUMN_MAGIC[..magic_len] {
            return Err(KiwiError::BadMagic {
                what: "column",
                offset: 0,
            });
        }
        let mut r = Reader::at(data, COLUMN_MAGIC.len());
        let header = |r: &mut Reader<'_>| {
            r.u32_le().ok_or(KiwiError::Truncated {
                what: "column header",
                offset: 0,
            })
        };
        let version = header(&mut r)?;
        if version != KIWI_VERSION {
            return Err(KiwiError::UnsupportedVersion {
                what: "column",
                offset: 0,
                version,
            });
        }
        let stamp = header(&mut r)?;
        let reserved = header(&mut r)?;
        let count = header(&mut r)? as usize;
        if count > r.remaining() / MIN_ANCHOR_LEN {
            return Err(KiwiError::Truncated {
                what: "anchors",
                offset: r.pos(),
            });
        }
        let mut anchors = Vec::with_capacity(count);
        for _ in 0..count {
            let at = r.pos();
            let tag = r
                .take(1)
                .and_then(|b| b.first().copied())
                .ok_or(KiwiError::Truncated {
                    what: "anchor",
                    offset: at,
                })?;
            let pos = [
                svarint(&mut r, "anchor x")?,
                svarint(&mut r, "anchor y")?,
                svarint(&mut r, "anchor z")?,
            ];
            anchors.push(Anchor { tag, pos });
        }
        let at = r.pos();
        let anchor_pad = r.array::<4>().ok_or(KiwiError::Truncated {
            what: "anchor pad",
            offset: at,
        })?;
        let mut chunks = Vec::with_capacity(COLUMN_CHUNKS);
        let mut pos = r.pos();
        for k in 0..COLUMN_CHUNKS {
            let (chunk, next) = decode_chunk(data, pos, k)?;
            chunks.push(chunk);
            pos = next;
        }
        Ok(Self {
            version,
            stamp,
            reserved,
            anchors,
            anchor_pad,
            chunks,
        })
    }

    /// Encodes the column, byte for byte as [`KiwiColumn::decode`] read it.
    ///
    /// Refused, so that the result always decodes back to `self`: a version other than
    /// [`KIWI_VERSION`], a chunk count other than [`COLUMN_CHUNKS`], cells that disagree with the
    /// fixed part, a tail longer than [`MAX_CHUNK_TAIL`] or holding the chunk marker, and a result
    /// longer than [`MAX_COLUMN_INFLATED`].
    pub fn encode(&self) -> Result<Vec<u8>, KiwiError> {
        if self.version != KIWI_VERSION {
            return Err(KiwiError::UnsupportedVersion {
                what: "column",
                offset: 0,
                version: self.version,
            });
        }
        if self.chunks.len() != COLUMN_CHUNKS {
            return Err(KiwiError::ChunkCount {
                found: self.chunks.len(),
            });
        }
        let len = self.encoded_len();
        if len > MAX_COLUMN_INFLATED {
            return Err(KiwiError::TooLarge {
                len,
                limit: MAX_COLUMN_INFLATED,
            });
        }
        let mut out = Vec::with_capacity(len);
        out.extend_from_slice(COLUMN_MAGIC);
        let count = u32::try_from(self.anchors.len()).map_err(|_| KiwiError::TooLarge {
            len,
            limit: MAX_COLUMN_INFLATED,
        })?;
        for word in [self.version, self.stamp, self.reserved, count] {
            out.extend_from_slice(&word.to_le_bytes());
        }
        for anchor in &self.anchors {
            out.push(anchor.tag);
            for c in anchor.pos {
                varint::write_uleb(u64::from(varint::zigzag32(c)), &mut out);
            }
        }
        out.extend_from_slice(&self.anchor_pad);
        for (k, chunk) in self.chunks.iter().enumerate() {
            let at = out.len();
            if chunk.version != KIWI_VERSION {
                return Err(KiwiError::UnsupportedVersion {
                    what: "chunk",
                    offset: at,
                    version: chunk.version,
                });
            }
            if chunk.tail.len() > MAX_CHUNK_TAIL {
                return Err(KiwiError::TailTooLarge {
                    chunk: k,
                    len: chunk.tail.len(),
                    limit: MAX_CHUNK_TAIL,
                });
            }
            let colour = colour_len(&chunk.fixed);
            if colour != 5 {
                return Err(KiwiError::UnsupportedColour {
                    offset: at,
                    len: colour,
                });
            }
            if chunk.cells.is_some() != chunk.fixed_says_cells() {
                return Err(KiwiError::CellsMismatch { chunk: k });
            }
            if chunk.records().is_err() {
                return Err(KiwiError::BadRecords { chunk: k });
            }
            out.extend_from_slice(CHUNK_MARKER);
            out.extend_from_slice(&chunk.fixed);
            if let Some(cells) = &chunk.cells {
                cells.write(&mut out);
            }
            out.extend_from_slice(&chunk.tail);
        }
        Ok(out)
    }

    /// Encoded length.
    pub fn encoded_len(&self) -> usize {
        let anchors: usize = self
            .anchors
            .iter()
            .map(|a| {
                1 + a
                    .pos
                    .iter()
                    .map(|&c| uleb_len(u64::from(varint::zigzag32(c))))
                    .sum::<usize>()
            })
            .sum();
        COLUMN_HEADER_LEN
            + anchors
            + 4
            + self
                .chunks
                .iter()
                .map(KiwiChunk::encoded_len)
                .sum::<usize>()
    }

    /// The cell at column-local `(x, z)` (0 to 15) and height `y` (0 to 255). `None` outside the
    /// column or in an empty chunk.
    pub fn cell(&self, x: usize, y: usize, z: usize) -> Option<Cell> {
        let chunk = self.chunks.get(y / CHUNK_EDGE)?;
        let index = ChunkCells::index(x, y % CHUNK_EDGE, z)?;
        chunk.cells.as_ref()?.get(index)
    }

    /// The highest `y` at column-local `(x, z)` that holds a block.
    pub fn top_solid_y(&self, x: usize, z: usize) -> Option<usize> {
        (0..COLUMN_HEIGHT)
            .rev()
            .find(|&y| self.cell(x, y, z).is_some_and(|c| c.is_solid()))
    }
}

fn svarint(r: &mut Reader<'_>, what: &'static str) -> Result<i32, KiwiError> {
    let at = r.pos();
    let value = r.svarint32().map_err(|error| KiwiError::Varint {
        what,
        offset: at,
        error,
    })?;
    if r.pos() - at != uleb_len(u64::from(varint::zigzag32(value))) {
        return Err(KiwiError::NonCanonicalVarint { what, offset: at });
    }
    Ok(value)
}

/// Bytes the shortest uleb of `value` takes.
fn uleb_len(value: u64) -> usize {
    (64 - value.leading_zeros() as usize).div_ceil(7).max(1)
}

/// Decodes chunk `k` starting at `start`; returns it and where the next one starts.
fn decode_chunk(data: &[u8], start: usize, k: usize) -> Result<(KiwiChunk, usize), KiwiError> {
    let last = k + 1 == COLUMN_CHUNKS;
    let rest = data.get(start..).unwrap_or_default();
    if rest.is_empty() {
        return Err(KiwiError::ChunkCount { found: k });
    }
    if !rest.starts_with(CHUNK_MARKER) {
        let magic_len = rest.len().min(CHUNK_MAGIC.len());
        if rest[..magic_len] != CHUNK_MAGIC[..magic_len] {
            return Err(KiwiError::BadMagic {
                what: "chunk",
                offset: start,
            });
        }
        return match Reader::at(rest, CHUNK_MAGIC.len()).u32_le() {
            Some(version) => Err(KiwiError::UnsupportedVersion {
                what: "chunk",
                offset: start,
                version,
            }),
            None => Err(KiwiError::Truncated {
                what: "chunk header",
                offset: start,
            }),
        };
    }
    let mut r = Reader::at(data, start + CHUNK_MARKER.len());
    let fixed = r.array::<CHUNK_FIXED_LEN>().ok_or(KiwiError::Truncated {
        what: "chunk fixed part",
        offset: r.pos(),
    })?;
    let colour = colour_len(&fixed);
    if colour != 5 {
        return Err(KiwiError::UnsupportedColour {
            offset: start,
            len: colour,
        });
    }
    let body = r.pos();
    let cells = if fixed_says_cells(&fixed) {
        let cells = r
            .take(CELLS_LEN)
            .and_then(ChunkCells::read)
            .ok_or(KiwiError::Truncated {
                what: "chunk cells",
                offset: body,
            })?;
        Some(cells)
    } else {
        None
    };
    let tail_start = r.pos();
    read_records(&mut r)?;
    let tail_len = r.pos() - tail_start;
    if tail_len > MAX_CHUNK_TAIL {
        return Err(KiwiError::TailTooLarge {
            chunk: k,
            len: tail_len,
            limit: MAX_CHUNK_TAIL,
        });
    }
    let next = r.pos();
    let rest = data.get(next..).unwrap_or_default();
    match (last, rest.is_empty()) {
        (true, false) => {
            return Err(KiwiError::ChunkCount {
                found: COLUMN_CHUNKS + 1,
            });
        }
        (false, true) => return Err(KiwiError::ChunkCount { found: k + 1 }),
        _ => {}
    }
    let tail = data[tail_start..next].to_vec();
    Ok((
        KiwiChunk {
            version: KIWI_VERSION,
            fixed,
            cells,
            tail,
        },
        next,
    ))
}

/// Reads a chunk's records: block entities, then entities, each list behind its varint count.
fn read_records(r: &mut Reader<'_>) -> Result<ChunkRecords, KiwiError> {
    fn count(r: &mut Reader<'_>, what: &'static str) -> Result<usize, KiwiError> {
        let at = r.pos();
        let n = r.uleb().map_err(|error| KiwiError::Varint {
            what,
            offset: at,
            error,
        })?;
        usize::try_from(n)
            .ok()
            .filter(|&n| n <= r.remaining())
            .ok_or(KiwiError::Truncated { what, offset: at })
    }
    fn body(r: &mut Reader<'_>, what: &'static str) -> Result<Vec<u8>, KiwiError> {
        let len = count(r, what)?;
        let at = r.pos();
        r.take(len)
            .map(<[u8]>::to_vec)
            .ok_or(KiwiError::Truncated { what, offset: at })
    }
    let mut records = ChunkRecords::default();
    for _ in 0..count(r, "block entity count")? {
        let pos = [
            svarint(r, "block entity x")?,
            svarint(r, "block entity y")?,
            svarint(r, "block entity z")?,
        ];
        let body = body(r, "block entity body")?;
        records.block_entities.push(BlockEntityRecord { pos, body });
    }
    for _ in 0..count(r, "entity count")? {
        let at = r.pos();
        let kind = r.uleb().map_err(|error| KiwiError::Varint {
            what: "entity kind",
            offset: at,
            error,
        })?;
        let at = r.pos();
        let raw = r.uleb().map_err(|error| KiwiError::Varint {
            what: "entity id",
            offset: at,
            error,
        })?;
        let id = varint::unzigzag(raw);
        let body = body(r, "entity body")?;
        records.entities.push(EntityRecord { kind, id, body });
    }
    Ok(records)
}

/// Bytes of the fixed part's colour varint; 6 when the five it has room for do not end it.
fn colour_len(fixed: &[u8; CHUNK_FIXED_LEN]) -> usize {
    fixed[FIXED_COLOUR..FIXED_COLOUR + 5]
        .iter()
        .position(|b| b & 0x80 == 0)
        .map_or(6, |i| i + 1)
}

fn fixed_says_cells(fixed: &[u8; CHUNK_FIXED_LEN]) -> bool {
    fixed[FIXED_CELLS_WORD..FIXED_CELLS_WORD + 4] != [0; 4]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fixed part like the observed ones: sixteen floats, the colour varint (0x1234_5678 in 5
    /// bytes), a zero byte, the word 11 and the cell count.
    fn fixed(seed: u32, solid: u16) -> [u8; CHUNK_FIXED_LEN] {
        let mut out = [0u8; CHUNK_FIXED_LEN];
        for i in 0..16 {
            let value = 0.3 + ((seed as usize + i * 7) % 13) as f32 * 0.05;
            out[i * 4..i * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        out[64..69].copy_from_slice(&[0xF8, 0xAC, 0xD1, 0x91, 0x01]);
        out[70..74].copy_from_slice(&11u32.to_le_bytes());
        out[74..78].copy_from_slice(&u32::from(solid).to_le_bytes());
        out
    }

    /// Records: block entities `(x, y, z, body)`, then entities `(kind, id, body)`.
    fn records(blocks: &[([i32; 3], &[u8])], entities: &[(u64, i64, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        varint::write_uleb(blocks.len() as u64, &mut out);
        for (pos, body) in blocks {
            for c in pos {
                varint::write_uleb(u64::from(varint::zigzag32(*c)), &mut out);
            }
            varint::write_uleb(body.len() as u64, &mut out);
            out.extend_from_slice(body);
        }
        varint::write_uleb(entities.len() as u64, &mut out);
        for (kind, id, body) in entities {
            varint::write_uleb(*kind, &mut out);
            varint::write_uleb(varint::zigzag(*id), &mut out);
            varint::write_uleb(body.len() as u64, &mut out);
            out.extend_from_slice(body);
        }
        out
    }

    /// Ground up to `top` (exclusive), air above, in chunk-local layers.
    fn ground(top: usize) -> ChunkCells {
        let mut cells = ChunkCells::filled(Cell {
            kind: 0,
            data: 0,
            light: 0x0F,
        });
        for y in 0..top {
            for z in 0..CHUNK_EDGE {
                for x in 0..CHUNK_EDGE {
                    let index = ChunkCells::index(x, y, z).expect("in range");
                    let cell = Cell {
                        kind: 21 + (x % 3) as u16,
                        data: 0x00A0_0001 + ((z as u32) << 16),
                        light: 0x30,
                    };
                    assert!(cells.set(index, cell));
                }
            }
        }
        cells
    }

    fn full(seed: u32, cells: ChunkCells, tail: &[u8]) -> KiwiChunk {
        let solid = u16::try_from(cells.solid_count()).expect("fits");
        KiwiChunk {
            version: KIWI_VERSION,
            fixed: fixed(seed, solid),
            cells: Some(cells),
            tail: tail.to_vec(),
        }
    }

    fn column(anchors: Vec<Anchor>, mut make: impl FnMut(usize) -> KiwiChunk) -> KiwiColumn {
        KiwiColumn {
            version: KIWI_VERSION,
            stamp: 1,
            reserved: 0,
            anchors,
            anchor_pad: [0; 4],
            chunks: (0..COLUMN_CHUNKS).map(&mut make).collect(),
        }
    }

    fn empty_column() -> KiwiColumn {
        column(Vec::new(), |k| KiwiChunk::empty(fixed(k as u32, 0)))
    }

    /// Two full chunks at the bottom (the second half filled, with a tail), one with a tail in the
    /// middle, a tail without cells above, empty chunks elsewhere, and anchors of every observed
    /// tag.
    fn mixed_column() -> KiwiColumn {
        let anchors = vec![
            Anchor {
                tag: 8,
                pos: [48, 85, 64],
            },
            Anchor {
                tag: 6,
                pos: [-17, 0, 70_000],
            },
            Anchor {
                tag: 14,
                pos: [i32::MIN, 255, i32::MAX],
            },
        ];
        column(anchors, |k| match k {
            0 => full(0, ground(16), &NO_RECORDS),
            1 => full(
                1,
                ground(8),
                &records(&[([3, 18, 4], b"\x0e\x05place\x1e")], &[]),
            ),
            5 => full(
                5,
                ground(1),
                &records(&[([0, 80, 0], &[0x1E; 300])], &[(27, -5, b"\x00\x01\x1e")]),
            ),
            // Records on a chunk without cells (OBSERVED twice in s1).
            9 => KiwiChunk {
                tail: records(&[], &[(0x36, 7, b"\x62\x01\x1e")]),
                ..KiwiChunk::empty(fixed(9, 0))
            },
            _ => KiwiChunk::empty(fixed(k as u32, 0)),
        })
    }

    /// [`mixed_column`] with one full chunk, small enough to cut at every byte.
    fn small_column() -> KiwiColumn {
        let mut column = mixed_column();
        for k in [0, 5] {
            column.chunks[k] = KiwiChunk::empty(fixed(k as u32, 0));
        }
        column
    }

    fn round_trip(column: &KiwiColumn) -> Vec<u8> {
        let bytes = column.encode().expect("encode");
        assert_eq!(bytes.len(), column.encoded_len());
        let back = KiwiColumn::decode(&bytes).expect("decode");
        assert_eq!(&back, column);
        assert_eq!(back.encode().expect("re-encode"), bytes);
        bytes
    }

    #[test]
    fn marker_is_magic_and_version() {
        let mut marker = CHUNK_MAGIC.to_vec();
        marker.extend_from_slice(&KIWI_VERSION.to_le_bytes());
        assert_eq!(marker, CHUNK_MARKER);
        assert_eq!(EMPTY_CHUNK_LEN, 89);
        assert_eq!(CELLS_LEN, 32_768);
        assert_eq!(COLUMN_HEIGHT, 256);
    }

    #[test]
    fn round_trips() {
        let empty = round_trip(&empty_column());
        assert_eq!(empty.len(), COLUMN_HEADER_LEN + 4 + 16 * EMPTY_CHUNK_LEN);
        assert!(empty.starts_with(b"kiwid\x1d\0\0\0\x01\0\0\0\0\0\0\0\0\0\0\0"));

        let solid = column(Vec::new(), |k| full(k as u32, ground(16), &NO_RECORDS));
        let bytes = round_trip(&solid);
        assert_eq!(
            bytes.len(),
            COLUMN_HEADER_LEN + 4 + 16 * (EMPTY_CHUNK_LEN + CELLS_LEN)
        );

        let mixed = mixed_column();
        let bytes = round_trip(&mixed);
        // Records on the top chunk, with or without cells.
        let mut top = mixed.clone();
        top.chunks[15] = full(15, ground(3), &records(&[([1, 2, 3], b"\x1e")], &[]));
        round_trip(&top);
        top.chunks[15].cells = None;
        top.chunks[15].fixed = fixed(15, 0);
        round_trip(&top);
        // The anchors: tag, then zigzag x, y, z (48 -> 96, 85 -> 170 = aa 01, 64 -> 128 = 80 01).
        assert_eq!(&bytes[17..21], &3u32.to_le_bytes());
        assert_eq!(&bytes[21..27], &[8, 96, 0xaa, 0x01, 0x80, 0x01]);
        // The array layout: kinds, data, light, each little-endian.
        let chunks: usize = mixed.chunks.iter().map(KiwiChunk::encoded_len).sum();
        let chunk0 = bytes.len() - chunks;
        assert_eq!(&bytes[chunk0 - 4..chunk0 + 5], b"\0\0\0\0kiwic");
        let cells_at = chunk0 + CHUNK_HEAD_LEN;
        assert_eq!(&bytes[cells_at..cells_at + 2], &21u16.to_le_bytes());
        let data_at = cells_at + 2 * CHUNK_CELLS;
        assert_eq!(&bytes[data_at..data_at + 4], &0x00A0_0001u32.to_le_bytes());
        let light_at = data_at + 4 * CHUNK_CELLS;
        assert_eq!(&bytes[light_at..light_at + 2], &0x30u16.to_le_bytes());
    }

    #[test]
    fn cells_and_lookups() {
        assert_eq!(ChunkCells::index(0, 0, 0), Some(0));
        assert_eq!(ChunkCells::index(1, 0, 0), Some(1));
        assert_eq!(ChunkCells::index(0, 0, 1), Some(16));
        assert_eq!(ChunkCells::index(0, 1, 0), Some(256));
        assert_eq!(ChunkCells::index(15, 15, 15), Some(4095));
        assert_eq!(ChunkCells::index(16, 0, 0), None);
        assert_eq!(ChunkCells::index(0, 16, 0), None);
        assert_eq!(ChunkCells::index(0, 0, 16), None);

        let column = mixed_column();
        // Chunk 0 is solid, chunk 1 solid up to its local y 8, chunk 5 one layer.
        assert_eq!(column.top_solid_y(0, 0), Some(5 * 16));
        assert_eq!(column.cell(2, 23, 4).map(|c| c.kind), Some(23));
        assert_eq!(column.cell(2, 24, 4).map(|c| c.kind), Some(0));
        assert_eq!(column.cell(0, 40, 0), None);
        assert_eq!(column.cell(16, 0, 0), None);
        assert_eq!(column.cell(0, COLUMN_HEIGHT, 0), None);
        assert_eq!(empty_column().top_solid_y(3, 3), None);

        let cells = ground(8);
        assert_eq!(cells.solid_count(), 8 * 256);
        assert_eq!(cells.get(CHUNK_CELLS), None);
        let mut cells = cells;
        assert!(!cells.set(CHUNK_CELLS, Cell::default()));
        assert_eq!(format!("{cells:?}"), "ChunkCells(<2048 solid>)");

        let chunk = &column.chunks[1];
        assert_eq!(
            chunk.fixed_parts(),
            FixedParts {
                colour: 0x1234_5678,
                flag: 0,
                word: 11,
                cell_count: 2048
            }
        );
        let floats = chunk.fixed_f32();
        assert!(floats.iter().all(|f| (0.3..1.0).contains(f)));
        assert_eq!(format!("{chunk:?}").matches("tail: <14 bytes>").count(), 1);
        let recs = chunk.records().expect("records");
        assert_eq!(recs.block_entities.len(), 1);
        assert_eq!(recs.block_entities[0].pos, [3, 18, 4]);
        assert!(recs.entities.is_empty());
        let recs = column.chunks[5].records().expect("records");
        assert_eq!((recs.entities[0].kind, recs.entities[0].id), (27, -5));
        assert!(column.chunks[2].has_no_records());
    }

    #[test]
    fn records_encode_as_the_chunk_reads_them() {
        assert_eq!(ChunkRecords::default().encode(), NO_RECORDS);
        let records = ChunkRecords {
            block_entities: vec![
                BlockEntityRecord {
                    pos: [3, 15, 0],
                    body: vec![0x1E],
                },
                BlockEntityRecord {
                    pos: [-1, 200, 7],
                    body: vec![0x0C, 0x1E],
                },
            ],
            entities: vec![EntityRecord {
                kind: 27,
                id: -5,
                body: vec![1, 2, 3],
            }],
        };
        let chunk = KiwiChunk {
            tail: records.encode(),
            ..KiwiChunk::empty(BLANK_FIXED)
        };
        assert_eq!(chunk.records().expect("records"), records);
    }

    #[test]
    fn every_truncation_is_an_error() {
        let bytes = small_column().encode().expect("encode");
        for cut in 0..bytes.len() {
            assert!(KiwiColumn::decode(&bytes[..cut]).is_err(), "cut at {cut}");
        }
        let bytes = empty_column().encode().expect("encode");
        for cut in 0..bytes.len() {
            assert!(KiwiColumn::decode(&bytes[..cut]).is_err(), "cut at {cut}");
        }
    }

    #[test]
    fn top_records_have_a_length() {
        // The records carry their own counts and lengths, so a cut inside them is an error.
        let mut column = empty_column();
        column.chunks[15] = full(
            15,
            ground(2),
            &records(&[([0, 0, 0], b"\x04\x06\x1e")], &[]),
        );
        let bytes = column.encode().expect("encode");
        for cut in 1..12 {
            assert!(
                KiwiColumn::decode(&bytes[..bytes.len() - cut]).is_err(),
                "cut {cut}"
            );
        }
    }

    #[test]
    fn header_errors() {
        let good = mixed_column().encode().expect("encode");
        assert_eq!(
            KiwiColumn::decode(b"kiwib\x1d\0\0\0"),
            Err(KiwiError::BadMagic {
                what: "column",
                offset: 0
            })
        );
        assert_eq!(
            KiwiColumn::decode(b""),
            Err(KiwiError::Truncated {
                what: "column header",
                offset: 0
            })
        );
        let mut version = good.clone();
        version[5] = 30;
        assert_eq!(
            KiwiColumn::decode(&version),
            Err(KiwiError::UnsupportedVersion {
                what: "column",
                offset: 0,
                version: 30
            })
        );
        // An anchor count larger than the bytes could hold.
        let mut count = good.clone();
        count[17..21].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(matches!(
            KiwiColumn::decode(&count),
            Err(KiwiError::Truncated {
                what: "anchors",
                ..
            })
        ));
        // The pad is kept raw; a count one too high reads it as an anchor and misses the first
        // chunk.
        let mut no_anchors = empty_column();
        no_anchors.anchor_pad = [1, 0, 0, 0];
        let bytes = no_anchors.encode().expect("encode");
        let mut extra = bytes.clone();
        extra[17] = 1;
        assert!(KiwiColumn::decode(&extra).is_err());
        assert_eq!(
            KiwiColumn::decode(&bytes).expect("decodes").anchor_pad,
            [1, 0, 0, 0]
        );
        // A non-canonical varint (0 as 0x80 0x00) would not encode back.
        let mut long = b"kiwid\x1d\0\0\0\0\0\0\0\0\0\0\0\x01\0\0\0\x08\x80\x00\x02\x02".to_vec();
        long.extend_from_slice(&[0; 4]);
        long.extend(empty_column().encode().expect("encode")[COLUMN_HEADER_LEN + 4..].iter());
        assert_eq!(
            KiwiColumn::decode(&long),
            Err(KiwiError::NonCanonicalVarint {
                what: "anchor x",
                offset: 22
            })
        );
        long.remove(22);
        let short = KiwiColumn::decode(&long).expect("canonical");
        assert_eq!(
            short.anchors,
            [Anchor {
                tag: 8,
                pos: [0, 1, 1]
            }]
        );
        let mut wide =
            b"kiwid\x1d\0\0\0\0\0\0\0\0\0\0\0\x01\0\0\0\x08\xff\xff\xff\xff\x1f".to_vec();
        wide.extend_from_slice(&[0; 8]);
        assert!(matches!(
            KiwiColumn::decode(&wide),
            Err(KiwiError::Varint {
                what: "anchor x",
                ..
            })
        ));
    }

    #[test]
    fn chunk_errors() {
        let column = empty_column();
        let bytes = column.encode().expect("encode");
        let first = COLUMN_HEADER_LEN + 4;
        let mut magic = bytes.clone();
        magic[first + 4] = b'b';
        assert_eq!(
            KiwiColumn::decode(&magic),
            Err(KiwiError::BadMagic {
                what: "chunk",
                offset: first
            })
        );
        let mut version = bytes.clone();
        version[first + 5] = 28;
        assert_eq!(
            KiwiColumn::decode(&version),
            Err(KiwiError::UnsupportedVersion {
                what: "chunk",
                offset: first,
                version: 28
            })
        );
        // Fifteen chunks, and seventeen.
        assert_eq!(
            KiwiColumn::decode(&bytes[..bytes.len() - EMPTY_CHUNK_LEN]),
            Err(KiwiError::ChunkCount { found: 15 })
        );
        let mut seventeen = bytes.clone();
        seventeen.extend_from_slice(&bytes[first..first + EMPTY_CHUNK_LEN]);
        assert!(KiwiColumn::decode(&seventeen).is_err());
        let mut full_top = empty_column();
        full_top.chunks[15] = full(15, ground(1), &NO_RECORDS);
        let mut bytes = full_top.encode().expect("encode");
        bytes.extend_from_slice(CHUNK_MARKER);
        bytes.extend_from_slice(&[0; CHUNK_FIXED_LEN]);
        assert_eq!(
            KiwiColumn::decode(&bytes),
            Err(KiwiError::ChunkCount { found: 17 })
        );
        // A fixed part that says cells, with fewer bytes left than cells take.
        let mut short = empty_column().encode().expect("encode");
        short[first + 9 + FIXED_CELLS_WORD] = 1;
        assert_eq!(
            KiwiColumn::decode(&short),
            Err(KiwiError::Truncated {
                what: "chunk cells",
                offset: first + CHUNK_HEAD_LEN
            })
        );
        // Records after a fixed part that says no cells.
        let mut tailed = empty_column().encode().expect("encode");
        let entity = records(&[], &[(1, 2, &[0x1E; 100])]);
        tailed.splice(
            first + CHUNK_HEAD_LEN..first + EMPTY_CHUNK_LEN,
            entity.clone(),
        );
        let column = KiwiColumn::decode(&tailed).expect("decodes");
        assert_eq!(column.chunks[0].tail, entity);
        assert!(column.chunks[0].cells.is_none());
        // A colour varint of other than 5 bytes.
        let mut colour = empty_column().encode().expect("encode");
        colour[first + 9 + 64] = 0x01;
        assert_eq!(
            KiwiColumn::decode(&colour),
            Err(KiwiError::UnsupportedColour {
                offset: first,
                len: 1
            })
        );
    }

    #[test]
    fn encoder_refusals() {
        let mut wrong = empty_column();
        wrong.chunks.pop();
        assert_eq!(wrong.encode(), Err(KiwiError::ChunkCount { found: 15 }));
        let mut wrong = empty_column();
        wrong.version = 30;
        assert!(matches!(
            wrong.encode(),
            Err(KiwiError::UnsupportedVersion { what: "column", .. })
        ));
        let mut wrong = empty_column();
        wrong.chunks[3].version = 28;
        assert!(matches!(
            wrong.encode(),
            Err(KiwiError::UnsupportedVersion { what: "chunk", .. })
        ));
        // Cells and the fixed part's cell count must agree.
        let mut wrong = empty_column();
        wrong.chunks[2].cells = Some(ground(1));
        assert_eq!(wrong.encode(), Err(KiwiError::CellsMismatch { chunk: 2 }));
        let mut wrong = mixed_column();
        wrong.chunks[0].cells = None;
        assert_eq!(wrong.encode(), Err(KiwiError::CellsMismatch { chunk: 0 }));
        // Records must parse.
        let mut wrong = empty_column();
        wrong.chunks[4] = full(4, ground(2), b"abc");
        assert_eq!(wrong.encode(), Err(KiwiError::BadRecords { chunk: 4 }));
        wrong.chunks[4] = KiwiChunk {
            tail: Vec::new(),
            ..KiwiChunk::empty(fixed(4, 0))
        };
        assert_eq!(wrong.encode(), Err(KiwiError::BadRecords { chunk: 4 }));
        // Cells holding the marker are fine: their length comes from the fixed part.
        let mut cells = ground(0);
        let marker: Vec<u16> = CHUNK_MARKER
            .chunks(2)
            .map(|p| u16::from_le_bytes([p[0], p.get(1).copied().unwrap_or(0)]))
            .collect();
        cells.kind[..5].copy_from_slice(&marker);
        cells.kind[4090..4095].copy_from_slice(&marker);
        let mut odd = empty_column();
        odd.chunks[6] = full(6, cells, &NO_RECORDS);
        round_trip(&odd);
        let mut wrong = empty_column();
        wrong.chunks[1] = full(1, ground(1), &vec![0; MAX_CHUNK_TAIL + 1]);
        assert!(matches!(
            wrong.encode(),
            Err(KiwiError::TailTooLarge { chunk: 1, .. })
        ));
        // Tails within their own limit can still take the column past its limit.
        let mut big = column(Vec::new(), |k| full(k as u32, ground(1), &NO_RECORDS));
        for chunk in big.chunks.iter_mut().take(3) {
            chunk.tail = vec![0x1E; MAX_CHUNK_TAIL];
        }
        assert!(matches!(big.encode(), Err(KiwiError::TooLarge { .. })));
    }

    #[test]
    fn oversize_columns_are_refused() {
        let huge = vec![0u8; MAX_COLUMN_INFLATED + 1];
        assert_eq!(
            KiwiColumn::decode(&huge),
            Err(KiwiError::TooLarge {
                len: MAX_COLUMN_INFLATED + 1,
                limit: MAX_COLUMN_INFLATED
            })
        );
        let blob = deflate_column(&huge).expect("deflate");
        assert_eq!(
            inflate_column(&blob),
            Err(KiwiError::Inflate(InflateError::TooLarge {
                limit: MAX_COLUMN_INFLATED
            }))
        );
        // The longest records the encoder allows, and one byte more, on the top chunk: two counts,
        // the kind, the id and a three-byte length, then the body.
        let body_len = MAX_CHUNK_TAIL - 7;
        let mut top = empty_column();
        let body = vec![0x1E; body_len];
        top.chunks[15] = full(15, ground(1), &records(&[], &[(1, 1, &body)]));
        assert_eq!(top.chunks[15].tail.len(), MAX_CHUNK_TAIL);
        let mut bytes = top.encode().expect("within limits");
        assert_eq!(KiwiColumn::decode(&bytes).as_ref(), Ok(&top));
        let len_at = bytes.len() - body_len - 3;
        let mut longer = Vec::new();
        varint::write_uleb(body_len as u64 + 1, &mut longer);
        bytes.splice(len_at..len_at + 3, longer);
        bytes.push(0x1E);
        assert_eq!(
            KiwiColumn::decode(&bytes),
            Err(KiwiError::TailTooLarge {
                chunk: 15,
                len: MAX_CHUNK_TAIL + 1,
                limit: MAX_CHUNK_TAIL
            })
        );
    }

    #[test]
    fn blobs_round_trip() {
        for column in [empty_column(), mixed_column()] {
            let bytes = column.encode().expect("encode");
            let blob = deflate_column(&bytes).expect("deflate");
            assert_eq!(&blob[..2], &[0x78, 0x9c]);
            assert!(blob.ends_with(&[0x00, 0x00, 0xFF, 0xFF]), "sync flush");
            assert_eq!(inflate_column(&blob).expect("inflate"), bytes);
        }
        // A finished stream is accepted; bytes after it are not.
        use std::io::Write;
        let bytes = empty_column().encode().expect("encode");
        let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), Compression::fast());
        enc.write_all(&bytes).expect("write");
        let mut finished = enc.finish().expect("finish");
        assert_eq!(inflate_column(&finished).expect("inflate"), bytes);
        finished.push(0);
        assert_eq!(
            inflate_column(&finished),
            Err(KiwiError::TrailingAfterStream(1))
        );
        assert!(matches!(
            inflate_column(&[0x12, 0x34]),
            Err(KiwiError::Inflate(_))
        ));
    }

    #[test]
    fn arbitrary_bytes_never_panic() {
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let good = small_column().encode().expect("encode");
        for round in 0..1000 {
            // Noise behind a valid header, and single-byte damage to a valid column.
            let len = (next() % 160) as usize;
            let mut noise = good[..COLUMN_HEADER_LEN].to_vec();
            noise.extend((0..len).map(|_| next() as u8));
            let _ = KiwiColumn::decode(&noise);
            let mut damaged = good.clone();
            let at = (next() as usize) % damaged.len();
            damaged[at] = next() as u8;
            if let Ok(column) = KiwiColumn::decode(&damaged) {
                assert_eq!(
                    column.encode().expect("re-encode"),
                    damaged,
                    "round {round}"
                );
            }
            let _ = inflate_column(&noise);
        }
    }
}
