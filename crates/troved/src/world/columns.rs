//! The hub's map columns beyond the world entry: what map streaming sends as a player walks
//! (item 3 of docs/showcase.md, step W4).
//!
//! The entry's map data is kept exactly as captured: the manifest and its 64 columns go out on the
//! map-data connection as before (the `mapdata` module). Streaming adds the columns past them.
//! `HubColumns::from_entry` reads the entry's columns once at startup
//! ([`super::content::WorldEntryContent::map_columns`]), in memory only, and builds:
//!
//! - the set of columns the entry already sent, which count as sent to every player;
//! - one generated flat column, whose `WORLD_MAP_DATA` field 2 is the same bytes at every position,
//!   so generated columns differ only in their fields 0 and 1;
//! - the cells the entry gave the client, which a refused block edit puts back
//!   (`HubColumns::native_cells`; `crate::world::build`), with or without streaming;
//! - the terrain trove-world keeps for the hub ([`trove_world::ColumnTerrain`]), with or without
//!   streaming: the entry's columns' cells where they are, the flat column's layers everywhere
//!   else.
//!
//! Without streaming, the server builds them when the entry's columns decode and otherwise keeps
//! the hub flat (`crate::ServerBuilder::start`); with streaming, columns that do not decode stop
//! the start.
//!
//! # Captured columns past the entry
//!
//! With `world.map_columns` (streaming only), [`CapturedColumns`] reads every column a capture's
//! map-data connection received while the player walked the hub (`trovecap map-columns`, format
//! [`MAP_COLUMNS_FORMAT`]) and `HubColumns::add_captured` adds them:
//!
//! - the entry's own columns stay as they are, sent at entry; a captured column at one of their
//!   origins is left out (counted);
//! - streaming sends the captured column where the file has one for an origin, as captured (its
//!   owner included, when the file keeps it), and the flat column only where it has none;
//! - trove-world's terrain and `HubColumns::native_cells` take the captured columns' cells
//!   there, so block edits and refused edits see the real ground;
//! - the flat column's layers stay those of the entry's edge, the hub's ground level.
//!
//! A captured column's field 3 (the overrides a column carries after block edits) goes to the
//! client as captured; the terrain reads the base cells only, as for the entry's columns.
//!
//! # Column owners and the protection switch
//!
//! `WORLD_MAP_DATA` field 4 is the column's owner, an entity id, and field 5 tells the client to
//! apply it; field 5 without field 4 sets the owner to 0 (FACT,
//! docs/research/protocol-map/mining.md section 2.3). The client damages no block of a column
//! owned by another id, no cell whose data word has wire bit 30 ([`PROTECTED_CELL_BIT`]) and no
//! block harder than the tool's power, 300 (section 2.2); the plaza's kind 23 has hardness 500.
//! The captured entry's columns carry owner 1 with field 5, which protects the hub's centre
//! (OBSERVED in 49 of the 62 columns of the 2026-10-21 hub capture's entry, each of them also
//! holding cells with bit 30 or of kind 23; mining.md section 2.4).
//!
//! Every column troved keeps from a capture is held in two variants, both built at startup:
//!
//! - **protected**: the column as captured, its fields 4 and 5 included (re-sends too);
//! - **open** ([`open_column`]): every cell's bit 30 cleared and kind 23 turned into kind 24, the
//!   player colour block (hardness 200, its colour in the same data bits 0 to 23), in the base
//!   cells and in the field-3 overrides alike; field 4 dropped and field 5 set, so that the client
//!   sets the column's owner to 0, a column it holds already included.
//!
//! The flat column has no owner either way; its open variant opens its cells the same way.
//! `HubMap` holds the hub's switch (`trovectl world protection`, `!protection`): the entry's map
//! data (`crate::world::mapdata`), streaming, and the cells a refused edit puts back
//! (`HubColumns::native_cells`) follow the variant in force. trove-world's terrain keeps only
//! which cells hold a block, which both variants share.
//!
//! # The flat column
//!
//! Every part of it is copied from the captured columns rather than invented
//! (docs/research/s9-map-columns.md):
//!
//! - **Its layers.** Among the cell columns (one per `(x, z)`, 256 cells tall) of the entry's edge
//!   columns, those with a side not covered by another entry column, the most common one, cell
//!   for cell: kind, data word and light. A cell column copied whole keeps its layers consistent
//!   (ground, then air with sky light above), which a mode taken per height would not promise; and
//!   taken from the edge, the flat ground meets the captured terrain at the height it has there.
//! - **Its chunks.** A chunk whose 16 layers hold no block has no cells (INFERRED all air, as in
//!   the captured columns above the ground); the others hold the layers in every cell. Each copies
//!   the 78-byte fixed part of a captured chunk at the same height and of the same sort (with or
//!   without cells, no records preferred), from the column the layers came from first. Only the
//!   cell count is set, to the chunk's non-air cells, which is how most captured chunks hold it.
//!   Every chunk ends with empty record lists.
//! - **Its header.** Version 29, stamp 0 (most streamed columns' value), no anchors (their
//!   positions are absolute, so a column shared by every position cannot carry any), no records
//!   (they hold the placeables of one place).
//!
//! The fallback docs/showcase.md names, one flat captured column as the blob everywhere, would
//! carry that column's anchors and placeable records to every position; it stays the next step if
//! the generated chunks render wrong.
//!
//! Nothing read from the entry is logged or kept on disk: [`ColumnsSummary`] holds counts, sizes
//! and heights only, [`CapturedColumnsSummary`] counts, sizes and the bounds of the column
//! origins, [`ProtectionSummary`] counts.

use std::collections::HashMap;
use std::fmt;
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bytes::Bytes;
use serde::Deserialize;
use trove_codec::generated::p1_103_455 as wire;
use trove_codec::typed::Message;
use trove_codec::{ParseLimits, RawMessage};
use trove_content::kiwi::{self, Cell, ChunkCells, KiwiChunk, KiwiColumn};
use trove_store::WorldId;
use trove_world::{BaseColumn, BlockCatalog, COLUMN_EDGE, ColumnTerrain, WorldError, provisional};

use crate::protocol;
use crate::world::content::{decode_base64, json_problem, parse_line};

/// How far around a player map streaming sends columns, in blocks: about 192 (OBSERVED, the
/// official hub streamed to about 192 blocks, docs/showcase.md).
pub const STREAM_RADIUS: u32 = 192;

/// The smallest and largest streaming radius the configuration takes, in blocks; ours.
pub const STREAM_RADIUS_RANGE: std::ops::RangeInclusive<u32> = 16..=512;

/// Columns sent to one player per movement tick, at most; ours (the official server sent 1 to 25
/// per frame, OBSERVED). The real client ticks at about 5 Hz, so a fresh ring of about 600 columns
/// fills in under 8 s.
pub const COLUMNS_PER_FRAME: usize = 16;

/// With unloading on, a column farther than the streaming radius plus this many blocks from the
/// player gets `MAPDATA_COLUMN_NOTICE` and is forgotten (320 at the default radius); ours. The
/// official unload rule is UNKNOWN (capture shot D7).
pub const UNLOAD_MARGIN: u32 = 128;

/// The hub's bounds while streaming is on, inclusive: wide enough to walk out; ours.
pub const HUB_STREAM_BOUNDS: ([i32; 3], [i32; 3]) = ([-4096, 0, -4096], [4095, 255, 4095]);

/// What map streaming does (`world.map_stream`, `world.map_stream_radius`, `world.map_unload`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MapStreamSettings {
    /// Columns within this many blocks of a player (Chebyshev, column centre to the centre of the
    /// player's column) are sent to it.
    pub radius: u32,
    /// Whether columns past the radius plus [`UNLOAD_MARGIN`] are unloaded.
    pub unload: bool,
}

impl Default for MapStreamSettings {
    fn default() -> Self {
        Self {
            radius: STREAM_RADIUS,
            unload: false,
        }
    }
}

/// Why the entry's columns cannot be streamed from. Messages hold counts and kiwi errors only.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ColumnsError {
    /// The entry content sends no map columns.
    #[error(
        "the world entry sends no map columns; map streaming needs a captured entry \
         (world.entry_content) with map data"
    )]
    NoColumns,
    /// A column does not decode.
    #[error("map column {index} of the entry does not decode: {reason}")]
    Undecodable {
        /// Its place among the entry's columns, from 0.
        index: usize,
        /// Why.
        reason: String,
    },
    /// No captured chunk to copy a fixed part from.
    #[error("no captured chunk {what} to copy a fixed part from")]
    NoTemplate {
        /// Which sort was missing.
        what: &'static str,
    },
    /// The flat column does not encode.
    #[error("the flat column does not encode: {0}")]
    Encode(String),
}

impl From<ColumnsError> for WorldError {
    fn from(error: ColumnsError) -> Self {
        WorldError::InvalidContent(error.to_string())
    }
}

/// What the hub's streamed columns hold, by counts, sizes and heights (safe to log).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ColumnsSummary {
    /// Columns the entry sends.
    pub entry_columns: usize,
    /// Of those, the edge columns the flat layers were taken from.
    pub edge_columns: usize,
    /// Cell columns of the edge columns equal to the flat layers.
    pub profile_count: usize,
    /// Cell columns of the edge columns.
    pub profile_of: usize,
    /// The flat column's top solid height.
    pub flat_top: Option<i32>,
    /// Chunks of the flat column with cells.
    pub flat_full_chunks: usize,
    /// Bytes of the flat column's blob.
    pub flat_bytes: usize,
    /// Captured columns past the entry's (`HubColumns::add_captured`), streamed instead of the
    /// flat column.
    pub captured_columns: usize,
    /// Captured columns at an origin of the entry's, left out.
    pub captured_at_entry: usize,
}

impl fmt::Display for ColumnsSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} entry columns, flat layers from {} of {} cell columns of {} edge columns, flat top \
             {}, {} chunks with cells, {} bytes",
            self.entry_columns,
            self.profile_count,
            self.profile_of,
            self.edge_columns,
            self.flat_top
                .map_or_else(|| "none".to_owned(), |y| y.to_string()),
            self.flat_full_chunks,
            self.flat_bytes
        )?;
        if self.captured_columns + self.captured_at_entry > 0 {
            write!(
                f,
                "; {} captured columns past the entry's ({} at the entry's origins left out)",
                self.captured_columns, self.captured_at_entry
            )?;
        }
        Ok(())
    }
}

/// What the official protection of the hub's columns is made of, and so what their open
/// variants change, by counts (module docs; safe to log).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ProtectionSummary {
    /// Columns owned by an id other than 0: field 4 with field 5 set.
    pub owned_columns: usize,
    /// Columns that carry field 4 without field 5: an owner the client does not apply.
    pub unapplied_owners: usize,
    /// Base cells whose data word has wire bit 30.
    pub protected_cells: usize,
    /// Base cells of kind 23.
    pub hard_cells: usize,
    /// Field-3 override cells with bit 30 or of kind 23.
    pub override_cells: usize,
}

impl ProtectionSummary {
    fn add(&mut self, other: Self) {
        self.owned_columns += other.owned_columns;
        self.unapplied_owners += other.unapplied_owners;
        self.protected_cells += other.protected_cells;
        self.hard_cells += other.hard_cells;
        self.override_cells += other.override_cells;
    }
}

impl fmt::Display for ProtectionSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} owned columns ({} more with an owner not applied), {} cells with bit 30, {} cells \
             of kind 23, {} override cells",
            self.owned_columns,
            self.unapplied_owners,
            self.protected_cells,
            self.hard_cells,
            self.override_cells
        )
    }
}

/// `WORLD_MAP_DATA` field 4: the column's owner, an entity id (FACT,
/// docs/research/protocol-map/mining.md section 2.3).
pub(crate) const OWNER_FIELD: u32 = 4;

/// `WORLD_MAP_DATA` field 5: the client sets the column's owner to field 4, 0 without it (FACT,
/// mining.md section 2.3).
pub(crate) const SET_OWNER_FIELD: u32 = 5;

/// Wire bit 30 of a cell's data word: the client damages no cell that has it (FACT, mining.md
/// section 2.2, the third gate).
pub const PROTECTED_CELL_BIT: u32 = 0x4000_0000;

/// The block kind of the hub's plaza: hardness 500, above the block tool's power of 300 (FACT,
/// mining.md section 2.1).
pub const HARD_PLAZA_KIND: u16 = 23;

/// What the open variant makes of [`HARD_PLAZA_KIND`]: the player colour block, hardness 200
/// (FACT, mining.md section 2.1); it takes its colour from data bits 0 to 23, as kind 23 does.
pub const OPEN_PLAZA_KIND: u16 = 24;

/// A cell as the open variant holds it: bit 30 cleared, kind 23 turned into kind 24, the rest as
/// it was (module docs).
#[must_use]
pub fn open_cell(cell: Cell) -> Cell {
    Cell {
        kind: open_kind(cell.kind),
        data: cell.data & !PROTECTED_CELL_BIT,
        light: cell.light,
    }
}

fn open_kind(kind: u16) -> u16 {
    if kind == HARD_PLAZA_KIND {
        OPEN_PLAZA_KIND
    } else {
        kind
    }
}

/// Whether the client applies an owner other than 0 to the column `message` carries, and whether
/// it carries field 4 at all: `(owned, has field 4)`.
fn owner_of(message: &RawMessage) -> (bool, bool) {
    let set = message
        .field(SET_OWNER_FIELD)
        .and_then(|field| field.value.as_int())
        == Some(1);
    let owner = message
        .field(OWNER_FIELD)
        .and_then(|field| field.value.as_int());
    (set && owner.is_some_and(|id| id != 0), owner.is_some())
}

/// `message` without field 4, for the typed view: field 4 is an owner's 64-bit entity id, wider
/// than the schema's `u32`.
fn without_owner(message: &RawMessage) -> RawMessage {
    let mut message = message.clone();
    message.fields.retain(|field| field.num != OWNER_FIELD);
    message
}

/// The typed view of a `WORLD_MAP_DATA`, whatever its owner.
fn typed_column(message: &RawMessage) -> Result<wire::WorldMapData, String> {
    wire::WorldMapData::from_raw(&without_owner(message)).map_err(|error| error.to_string())
}

/// The open variant of the `WORLD_MAP_DATA` `message`, whose field 2 decodes to `column` (module
/// docs), and what it changes. The column's blob is built again only when a base cell changes.
///
/// # Errors
///
/// When the message is no `WORLD_MAP_DATA` troved reads or the opened column does not encode
/// (kiwi and codec errors, no values).
pub fn open_column(
    message: &RawMessage,
    column: &KiwiColumn,
) -> Result<(RawMessage, ProtectionSummary), String> {
    let mut data = typed_column(message)?;
    let (owned, has_owner) = owner_of(message);
    let mut summary = ProtectionSummary {
        owned_columns: usize::from(owned),
        unapplied_owners: usize::from(has_owner && !owned),
        ..ProtectionSummary::default()
    };
    for chunk in &column.chunks {
        let Some(cells) = &chunk.cells else {
            continue;
        };
        summary.protected_cells += cells
            .data
            .iter()
            .filter(|&&word| word & PROTECTED_CELL_BIT != 0)
            .count();
        summary.hard_cells += cells
            .kind
            .iter()
            .filter(|&&kind| kind == HARD_PLAZA_KIND)
            .count();
    }
    if summary.protected_cells + summary.hard_cells > 0 {
        let mut opened = column.clone();
        for cells in opened.chunks.iter_mut().filter_map(|c| c.cells.as_mut()) {
            for kind in cells.kind.iter_mut() {
                *kind = open_kind(*kind);
            }
            for word in cells.data.iter_mut() {
                *word &= !PROTECTED_CELL_BIT;
            }
        }
        let encoded = opened.encode().map_err(|error| error.to_string())?;
        data.column =
            Bytes::from(kiwi::deflate_column(&encoded).map_err(|error| error.to_string())?);
    }
    for overrides in data.overrides.iter_mut().flatten() {
        summary.override_cells += open_overrides(overrides);
    }
    data.entry_column = None;
    data.unknown_5 = Some(true);
    Ok((data.to_raw(), summary))
}

/// Opens one chunk's override cells as [`open_cell`] opens a cell, in a column's field 3 or in a
/// `MAPDATA_BLOCK_CHANGE`; returns how many it changed.
fn open_overrides(overrides: &mut wire::MapdataChunkOverrides) -> usize {
    let kinds = overrides.kinds.as_deref().unwrap_or_default();
    let words = overrides.data_high.as_deref().unwrap_or_default();
    let opened = (0..kinds.len().max(words.len()))
        .filter(|&i| {
            kinds.get(i) == Some(&u32::from(HARD_PLAZA_KIND))
                || words
                    .get(i)
                    .is_some_and(|word| word & PROTECTED_CELL_BIT != 0)
        })
        .count();
    for kind in overrides.kinds.iter_mut().flatten() {
        if *kind == u32::from(HARD_PLAZA_KIND) {
            *kind = u32::from(OPEN_PLAZA_KIND);
        }
    }
    for word in overrides.data_high.iter_mut().flatten() {
        *word &= !PROTECTED_CELL_BIT;
    }
    opened
}

/// One column as troved sends it, in both variants (module docs).
#[derive(Clone)]
struct Variants {
    /// As captured, its owner included.
    protected: RawMessage,
    /// [`open_column`]'s.
    open: RawMessage,
}

impl Variants {
    /// The variant `open` names.
    fn get(&self, open: bool) -> &RawMessage {
        if open { &self.open } else { &self.protected }
    }
}

/// The format of a captured map-column file, written by `trovecap map-columns`.
pub const MAP_COLUMNS_FORMAT: &str = "troveps-map-columns/1";

/// Largest captured map-column file read: a walk around the official hub is some thousands of
/// columns of 1.4 to 20 KB each (OBSERVED sizes, docs/research/s9-map-columns.md section 1).
const MAX_COLUMNS_FILE: u64 = 512 << 20;

/// Most captured columns read: 2,048 by 2,048 blocks, far more than the official hub streamed
/// (its farthest columns lay 320 to 351 blocks from the entry, s9 section 8). Each costs 8 KiB of
/// terrain.
pub const MAX_CAPTURED_COLUMNS: usize = 16_384;

/// How each captured column is parsed: a `WORLD_MAP_DATA` with up to 16 override structs of five
/// lists each in its field 3.
const COLUMN_LIMITS: ParseLimits = ParseLimits {
    max_fields: 1 << 16,
    max_depth: 8,
    max_messages: 1,
};

/// Why a captured map-column file cannot be used. Descriptions hold the path, line numbers and
/// counts only, never a value of the file.
#[derive(Debug, thiserror::Error)]
pub enum CapturedColumnsError {
    /// The file cannot be read.
    #[error("{}: {source}", path.display())]
    Io {
        /// The file.
        path: PathBuf,
        /// The error.
        #[source]
        source: std::io::Error,
    },
    /// The file is not a usable `troveps-map-columns/1` file.
    #[error("{}: {reason}", path.display())]
    Format {
        /// The file.
        path: PathBuf,
        /// What is wrong (fixed text, line numbers and counts).
        reason: String,
    },
}

/// What a captured map-column file holds: counts, sizes and the bounds of the column origins
/// (safe to log).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct CapturedColumnsSummary {
    /// Columns in the file.
    pub columns: usize,
    /// Bytes of their messages.
    pub bytes: u64,
    /// The smallest and largest origin x and z of the columns: `[min_x, max_x, min_z, max_z]`.
    pub bounds: Option<[i32; 4]>,
    /// Columns `trovecap map-columns` left out because they did not decode, as its meta line says.
    pub undecodable: Option<u64>,
    /// Block changes the capture sent after a column's kept copy, not in the file, as its meta
    /// line says.
    pub block_changes: Option<u64>,
}

impl fmt::Display for CapturedColumnsSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} columns, {} bytes", self.columns, self.bytes)?;
        if let Some([min_x, max_x, min_z, max_z]) = self.bounds {
            write!(f, ", origins x {min_x} to {max_x}, z {min_z} to {max_z}")?;
        }
        let unknown = |n: Option<u64>| n.map_or_else(|| "?".to_owned(), |n| n.to_string());
        write!(
            f,
            "; left out by trovecap: {} undecodable; {} later block changes not applied",
            unknown(self.undecodable),
            unknown(self.block_changes)
        )
    }
}

/// One captured column.
struct CapturedColumn {
    origin: (i32, i32),
    /// The `WORLD_MAP_DATA` as the file holds it, its owner included when the file keeps it,
    /// and its open variant (module docs).
    variants: Variants,
    /// What the open variant changes.
    protection: ProtectionSummary,
    base: BaseColumn,
}

/// The columns of a `troveps-map-columns/1` file (module docs), checked: every one decodes.
pub struct CapturedColumns {
    /// By origin, as the file lists them.
    columns: Vec<CapturedColumn>,
    summary: CapturedColumnsSummary,
}

impl fmt::Debug for CapturedColumns {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CapturedColumns")
            .field("summary", &self.summary)
            .finish_non_exhaustive()
    }
}

#[derive(Deserialize)]
struct ColumnsMetaLine {
    #[serde(rename = "type")]
    kind: String,
    format: String,
    #[serde(default)]
    counts: Option<ColumnsMetaCounts>,
}

#[derive(Deserialize)]
struct ColumnsMetaCounts {
    #[serde(default)]
    undecodable: Option<u64>,
    #[serde(default)]
    block_changes: Option<u64>,
}

#[derive(Deserialize)]
struct ColumnsTypeOnly {
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
struct ColumnLine {
    x: i32,
    z: i32,
    bytes: String,
}

#[derive(Deserialize)]
struct ColumnsEndLine {
    columns: usize,
}

/// A column line read and checked, its column not yet decoded.
struct ReadColumn {
    line: usize,
    origin: (i32, i32),
    message: RawMessage,
    blob: Bytes,
}

impl CapturedColumns {
    /// Reads a file written by `trovecap map-columns`, strictly: every column must decode.
    ///
    /// # Errors
    ///
    /// [`CapturedColumnsError::Io`] when the file cannot be read; [`CapturedColumnsError::Format`]
    /// when it is not a complete `troveps-map-columns/1` file, is larger than 512 MiB, holds more
    /// than 16,384 columns, or a column line's message is not base64 of a `WORLD_MAP_DATA` at the
    /// line's origin that parses within 65,536 fields and re-encodes to its own bytes, two
    /// columns share an origin, an origin is not a multiple of 16, or a column does not inflate
    /// and decode or its open variant does not encode. The reason names the line. Field 4, the
    /// column's owner, is kept where the file has it (older files do not).
    pub fn load(path: &Path) -> Result<Self, CapturedColumnsError> {
        let io = |source| CapturedColumnsError::Io {
            path: path.to_path_buf(),
            source,
        };
        let bad = |reason: String| CapturedColumnsError::Format {
            path: path.to_path_buf(),
            reason,
        };
        let file = File::open(path).map_err(io)?;
        if file.metadata().map_err(io)?.len() > MAX_COLUMNS_FILE {
            return Err(bad(format!("larger than {} MiB", MAX_COLUMNS_FILE >> 20)));
        }
        let mut lines = BufReader::new(file.take(MAX_COLUMNS_FILE))
            .lines()
            .enumerate();
        let mut next = || -> Result<Option<(usize, String)>, CapturedColumnsError> {
            match lines.next() {
                None => Ok(None),
                Some((n, line)) => line.map(|line| Some((n + 1, line))).map_err(io),
            }
        };
        let (_, first) = next()?.ok_or_else(|| bad("empty file".to_owned()))?;
        let meta: ColumnsMetaLine =
            parse_line(&first, "meta").map_err(|e| bad(format!("line 1: {e}")))?;
        if meta.kind != "meta" || meta.format != MAP_COLUMNS_FORMAT {
            return Err(bad(format!("not a {MAP_COLUMNS_FORMAT} file")));
        }
        let mut read: Vec<ReadColumn> = Vec::new();
        let mut origins: HashMap<(i32, i32), usize> = HashMap::new();
        let mut bytes = 0u64;
        let mut ended = false;
        while let Some((n, line)) = next()? {
            if line.trim().is_empty() {
                continue;
            }
            if ended {
                return Err(bad(format!("line {n}: a record after the end record")));
            }
            let kind: ColumnsTypeOnly = serde_json::from_str(&line)
                .map_err(|e| bad(format!("line {n}: {}", json_problem(&e))))?;
            match kind.kind.as_str() {
                "column" => {
                    if read.len() == MAX_CAPTURED_COLUMNS {
                        return Err(bad(format!("more than {MAX_CAPTURED_COLUMNS} columns")));
                    }
                    let record: ColumnLine =
                        parse_line(&line, "column").map_err(|e| bad(format!("line {n}: {e}")))?;
                    let column =
                        read_column(n, record).map_err(|e| bad(format!("line {n}: {e}")))?;
                    if let Some(earlier) = origins.insert(column.origin, n) {
                        return Err(bad(format!(
                            "line {n}: a second column at the origin of line {earlier}"
                        )));
                    }
                    bytes += column.message.encoded_len() as u64;
                    read.push(column);
                }
                "end" => {
                    let end: ColumnsEndLine =
                        parse_line(&line, "end").map_err(|e| bad(format!("line {n}: {e}")))?;
                    if end.columns != read.len() {
                        return Err(bad(format!(
                            "the end record counts {} columns, the file holds {}",
                            end.columns,
                            read.len()
                        )));
                    }
                    ended = true;
                }
                _ => return Err(bad(format!("line {n}: unknown record type"))),
            }
        }
        if !ended {
            return Err(bad("no end record: the file is incomplete".to_owned()));
        }
        let columns = decode_all(read).map_err(|(n, e)| bad(format!("line {n}: {e}")))?;
        let bounds = columns.iter().fold(None, |bounds: Option<[i32; 4]>, c| {
            let (x, z) = c.origin;
            Some(match bounds {
                None => [x, x, z, z],
                Some([a, b, c, d]) => [a.min(x), b.max(x), c.min(z), d.max(z)],
            })
        });
        let counts = meta.counts.as_ref();
        let summary = CapturedColumnsSummary {
            columns: columns.len(),
            bytes,
            bounds,
            undecodable: counts.and_then(|c| c.undecodable),
            block_changes: counts.and_then(|c| c.block_changes),
        };
        Ok(Self { columns, summary })
    }

    /// The captured `WORLD_MAP_DATA` of the column at `origin`, as the file holds it, if the file
    /// has one.
    pub(crate) fn message_at(&self, origin: (i32, i32)) -> Option<&RawMessage> {
        self.columns
            .iter()
            .find(|c| c.origin == origin)
            .map(|c| &c.variants.protected)
    }

    /// What the file holds, by counts and bounds.
    #[must_use]
    pub fn summary(&self) -> CapturedColumnsSummary {
        self.summary
    }
}

/// A column line's message, checked up to its column (which [`decode_all`] decodes).
fn read_column(line: usize, record: ColumnLine) -> Result<ReadColumn, String> {
    let bytes = decode_base64(&record.bytes).ok_or("the column's bytes are not base64")?;
    let message = RawMessage::parse_with(Bytes::from(bytes.clone()), COLUMN_LIMITS)
        .map_err(|anomaly| format!("the message does not parse ({anomaly})"))?;
    if message.type_id != wire::WorldMapData::TYPE_ID {
        return Err("the message is not a WORLD_MAP_DATA".to_owned());
    }
    if message.encode().ok().as_deref() != Some(bytes.as_slice()) {
        return Err("the message does not re-encode to its own bytes".to_owned());
    }
    let data = typed_column(&message)
        .map_err(|_| "the message is not a WORLD_MAP_DATA troved reads".to_owned())?;
    let origin = (data.x.unwrap_or(0), data.z.unwrap_or(0));
    if origin != (record.x, record.z) {
        return Err("the message lies at another origin than the record says".to_owned());
    }
    if origin.0.rem_euclid(COLUMN_EDGE) != 0 || origin.1.rem_euclid(COLUMN_EDGE) != 0 {
        return Err(format!("its origin is not a multiple of {COLUMN_EDGE}"));
    }
    Ok(ReadColumn {
        line,
        origin,
        message,
        blob: data.column,
    })
}

/// Decodes every column, on as many threads as the host offers (up to 8); the error of the
/// earliest line that fails.
fn decode_all(read: Vec<ReadColumn>) -> Result<Vec<CapturedColumn>, (usize, String)> {
    let decode = |column: ReadColumn| -> Result<CapturedColumn, (usize, String)> {
        let fail = |reason: String| (column.line, format!("the column does not decode: {reason}"));
        let inflated = kiwi::inflate_column(&column.blob).map_err(|e| fail(e.to_string()))?;
        let kiwi = KiwiColumn::decode(&inflated).map_err(|e| fail(e.to_string()))?;
        let base = BaseColumn::from_kiwi([column.origin.0, column.origin.1], &kiwi)
            .map_err(|e| fail(e.to_string()))?;
        let (open, protection) = open_column(&column.message, &kiwi).map_err(|e| {
            (
                column.line,
                format!("the column's open variant does not encode: {e}"),
            )
        })?;
        Ok(CapturedColumn {
            origin: column.origin,
            variants: Variants {
                protected: column.message,
                open,
            },
            protection,
            base,
        })
    };
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .clamp(1, 8);
    let per_thread = read.len().div_ceil(threads).max(1);
    let mut parts: Vec<Vec<ReadColumn>> = Vec::new();
    let mut rest = read.into_iter().peekable();
    while rest.peek().is_some() {
        parts.push(rest.by_ref().take(per_thread).collect());
    }
    let results: Vec<Result<Vec<CapturedColumn>, (usize, String)>> = std::thread::scope(|scope| {
        let handles: Vec<_> = parts
            .into_iter()
            .map(|part| scope.spawn(move || part.into_iter().map(decode).collect()))
            .collect();
        handles
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|_| Err((0, "a decoding thread panicked".to_owned())))
            })
            .collect()
    });
    let mut columns = Vec::new();
    let mut first_error: Option<(usize, String)> = None;
    for result in results {
        match result {
            Ok(part) => columns.extend(part),
            Err(error) => {
                if first_error.as_ref().is_none_or(|(line, _)| error.0 < *line) {
                    first_error = Some(error);
                }
            }
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(columns),
    }
}

/// The hub's columns for streaming (module docs).
pub(crate) struct HubColumns {
    /// The entry's columns by origin, in both variants: the protected one as captured, its owner
    /// included, which is also how streaming sends one again after an unload.
    entry: HashMap<(i32, i32), Variants>,
    /// Captured columns past the entry's by origin, in both variants, as streaming sends them
    /// ([`HubColumns::add_captured`]).
    captured: HashMap<(i32, i32), Variants>,
    /// The flat column's field 2.
    flat: Bytes,
    /// The flat column's field 2 in the open variant: the same bytes when opening changes no cell.
    flat_open: Bytes,
    /// The entry's and the captured columns as trove-world's terrain sees them.
    base: Vec<BaseColumn>,
    /// The flat column's layers, solid or not, from y 0.
    beyond: Vec<bool>,
    /// The flat column's cells, from y 0 (`None` in a chunk without cells).
    profile: Vec<Option<Cell>>,
    summary: ColumnsSummary,
    /// What the open variants change, over the entry's and the captured columns.
    protection: ProtectionSummary,
}

impl fmt::Debug for HubColumns {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HubColumns")
            .field("summary", &self.summary)
            .finish_non_exhaustive()
    }
}

/// One cell column (fixed `x`, `z`) of a map column: 256 cells from y 0, `None` in a chunk
/// without cells.
type CellColumn = Vec<Option<Cell>>;

impl HubColumns {
    /// Reads the entry's columns (`WORLD_MAP_DATA` messages), builds their open variants and the
    /// flat column (module docs). When the entry sends a column twice, the later one counts, as
    /// for the client.
    pub(crate) fn from_entry(columns: &[RawMessage]) -> Result<Self, ColumnsError> {
        type Decoded = (KiwiColumn, Variants, ProtectionSummary, BaseColumn);
        let mut decoded: HashMap<(i32, i32), Decoded> = HashMap::new();
        for (index, message) in columns.iter().enumerate() {
            let bad = |reason: String| ColumnsError::Undecodable { index, reason };
            let data = typed_column(message).map_err(bad)?;
            let (x, z) = (data.x.unwrap_or(0), data.z.unwrap_or(0));
            if x.rem_euclid(COLUMN_EDGE) != 0 || z.rem_euclid(COLUMN_EDGE) != 0 {
                return Err(bad(format!(
                    "its position is not a multiple of {COLUMN_EDGE}"
                )));
            }
            let inflated = kiwi::inflate_column(&data.column).map_err(|e| bad(e.to_string()))?;
            let column = KiwiColumn::decode(&inflated).map_err(|e| bad(e.to_string()))?;
            let base = BaseColumn::from_kiwi([x, z], &column).map_err(|e| bad(e.to_string()))?;
            let (open, protection) = open_column(message, &column)
                .map_err(|e| bad(format!("its open variant does not encode: {e}")))?;
            let variants = Variants {
                protected: message.clone(),
                open,
            };
            decoded.insert((x, z), (column, variants, protection, base));
        }
        if decoded.is_empty() {
            return Err(ColumnsError::NoColumns);
        }
        let mut origins: Vec<(i32, i32)> = decoded.keys().copied().collect();
        origins.sort_unstable();
        let step = COLUMN_EDGE;
        let covered = |x: i32, z: i32| decoded.contains_key(&(x, z));
        let edges: Vec<(i32, i32)> = origins
            .iter()
            .copied()
            .filter(|&(x, z)| {
                [(step, 0), (-step, 0), (0, step), (0, -step)]
                    .iter()
                    .any(|&(dx, dz)| {
                        !(x.checked_add(dx).zip(z.checked_add(dz)))
                            .is_some_and(|(nx, nz)| covered(nx, nz))
                    })
            })
            .collect();
        // The most common cell column of the edge, the first seen on a tie.
        let mut counts: HashMap<CellColumn, (usize, usize, (i32, i32))> = HashMap::new();
        let mut seen = 0usize;
        for origin in &edges {
            let column = &decoded[origin].0;
            for z in 0..kiwi::CHUNK_EDGE {
                for x in 0..kiwi::CHUNK_EDGE {
                    let entry = counts
                        .entry(cell_column(column, x, z))
                        .or_insert((0, seen, *origin));
                    entry.0 += 1;
                    seen += 1;
                }
            }
        }
        let (profile, (count, _, source)) = counts
            .into_iter()
            .max_by(|(_, a), (_, b)| a.0.cmp(&b.0).then(b.1.cmp(&a.1)))
            .ok_or(ColumnsError::NoColumns)?;
        // Fixed parts: the profile's own column first, then the edge, then the rest.
        let mut preference: Vec<&KiwiColumn> = vec![&decoded[&source].0];
        preference.extend(
            edges
                .iter()
                .chain(origins.iter())
                .filter(|origin| **origin != source)
                .map(|origin| &decoded[origin].0),
        );
        let flat = flat_column(&profile, &preference)?;
        let full = flat.chunks.iter().filter(|c| c.cells.is_some()).count();
        let blob = Bytes::from(encode_flat(&flat)?);
        let open_profile: Vec<Option<Cell>> = profile.iter().map(|c| c.map(open_cell)).collect();
        let flat_open = if open_profile == profile {
            blob.clone()
        } else {
            Bytes::from(encode_flat(&flat_column(&open_profile, &preference)?)?)
        };
        let beyond: Vec<bool> = profile
            .iter()
            .map(|cell| cell.is_some_and(|cell| cell.is_solid()))
            .collect();
        let base = origins
            .iter()
            .map(|origin| decoded[origin].3.clone())
            .collect();
        let mut protection = ProtectionSummary::default();
        for (_, _, opened, _) in decoded.values() {
            protection.add(*opened);
        }
        let summary = ColumnsSummary {
            entry_columns: origins.len(),
            edge_columns: edges.len(),
            profile_count: count,
            profile_of: seen,
            flat_top: beyond
                .iter()
                .rposition(|&solid| solid)
                .and_then(|y| i32::try_from(y).ok()),
            flat_full_chunks: full,
            flat_bytes: blob.len(),
            captured_columns: 0,
            captured_at_entry: 0,
        };
        let entry = decoded
            .into_iter()
            .map(|(origin, (_, variants, _, _))| (origin, variants))
            .collect();
        Ok(Self {
            entry,
            captured: HashMap::new(),
            flat: blob,
            flat_open,
            base,
            beyond,
            profile,
            summary,
            protection,
        })
    }

    /// Adds the captured columns past the entry's (module docs): streamed instead of the flat
    /// column, and in the terrain and the native cells. A captured column at an origin of the
    /// entry's is left out, and counted in the summary.
    pub(crate) fn add_captured(&mut self, columns: &CapturedColumns) {
        for column in &columns.columns {
            if self.entry.contains_key(&column.origin) || self.captured.contains_key(&column.origin)
            {
                self.summary.captured_at_entry += 1;
                continue;
            }
            self.captured.insert(column.origin, column.variants.clone());
            self.base.push(column.base.clone());
            self.protection.add(column.protection);
        }
        self.summary.captured_columns = self.captured.len();
    }

    /// The column the client is sent at `origin`, in both variants, when it is not the flat one.
    fn sent_column(&self, origin: (i32, i32)) -> Option<&Variants> {
        self.entry
            .get(&origin)
            .or_else(|| self.captured.get(&origin))
    }

    /// The cells the client was given at `positions` (block coordinates) in the variant `open`
    /// names: the entry's and the captured columns' cells where they are, the flat column's
    /// elsewhere, for block edits that put a cell back (`crate::world::build`). A cell in a chunk
    /// without cells is air with sky light (INFERRED, s9 section 3). Positions below 0 or above
    /// the column are left out. Each column needed is decoded once per call.
    pub(crate) fn native_cells(
        &self,
        positions: &[[i32; 3]],
        open: bool,
    ) -> HashMap<[i32; 3], Cell> {
        let air = Cell {
            kind: 0,
            data: 0,
            light: SKY_LIGHT,
        };
        let mut decoded: HashMap<(i32, i32), Option<KiwiColumn>> = HashMap::new();
        let mut cells = HashMap::new();
        for &pos in positions {
            let [x, y, z] = pos;
            let Ok(height) = usize::try_from(y) else {
                continue;
            };
            if height >= kiwi::COLUMN_HEIGHT {
                continue;
            }
            let [ox, oz] = trove_world::column_origin(x, z);
            let origin = (ox, oz);
            let cell = match self.sent_column(origin) {
                Some(variants) => {
                    let column = decoded
                        .entry(origin)
                        .or_insert_with(|| decode_column(&variants.protected));
                    let Some(column) = column else {
                        continue;
                    };
                    // Within the column: 0 to 15.
                    let (lx, lz) = ((x - ox) as usize, (z - oz) as usize);
                    column.cell(lx, height, lz).unwrap_or(air)
                }
                None => self.profile.get(height).copied().flatten().unwrap_or(air),
            };
            // The open variant is the protected one with every cell opened.
            cells.insert(pos, if open { open_cell(cell) } else { cell });
        }
        cells
    }

    /// What the open variants change, over the entry's and the captured columns.
    pub(crate) fn protection(&self) -> ProtectionSummary {
        self.protection
    }

    /// What the columns hold, by counts.
    pub(crate) fn summary(&self) -> ColumnsSummary {
        self.summary
    }

    /// The origins of the entry's columns.
    pub(crate) fn entry_origins(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        self.entry.keys().copied()
    }

    /// The flat column's field 2.
    #[cfg(test)]
    pub(crate) fn flat_blob(&self) -> &Bytes {
        &self.flat
    }

    /// The `WORLD_MAP_DATA` that streams the column at `origin` in the variant `open` names: the
    /// entry's own column there, else a captured one, else the flat one (without an owner either
    /// way).
    pub(crate) fn column(&self, origin: (i32, i32), open: bool) -> RawMessage {
        match self.sent_column(origin) {
            Some(variants) => variants.get(open).clone(),
            None => {
                let flat = if open { &self.flat_open } else { &self.flat };
                protocol::map_column(origin.0, origin.1, flat.clone(), None, false)
            }
        }
    }

    /// `messages`, the entry's map data, in the variant `open` names: when `open`, each of the
    /// entry's own `WORLD_MAP_DATA` replaced by its open variant, by origin, and the cells of each
    /// `MAPDATA_BLOCK_CHANGE` opened the same way (the hub capture's entry has 5); every other
    /// message as it is.
    pub(crate) fn entry_map_data(
        &self,
        mut messages: Vec<RawMessage>,
        open: bool,
    ) -> Vec<RawMessage> {
        if !open {
            return messages;
        }
        for message in &mut messages {
            if message.type_id == wire::MapdataBlockChange::TYPE_ID {
                if let Ok(mut change) = wire::MapdataBlockChange::from_raw(message)
                    && open_overrides(&mut change.overrides) > 0
                {
                    *message = change.to_raw();
                }
                continue;
            }
            if message.type_id != wire::WorldMapData::TYPE_ID || message.field(2).is_none() {
                continue;
            }
            let Ok(data) = typed_column(message) else {
                continue;
            };
            if let Some(variants) = self.entry.get(&(data.x.unwrap_or(0), data.z.unwrap_or(0))) {
                *message = variants.open.clone();
            }
        }
        messages
    }

    /// The hub's terrain for trove-world: the entry's and the captured columns, the flat layers
    /// beyond, the spawn on the hub's spawn column ([`provisional::HUB_SPAWN_COLUMN`]).
    pub(crate) fn terrain(&self, blocks: &BlockCatalog) -> Result<ColumnTerrain, WorldError> {
        ColumnTerrain::new(
            self.base.iter().cloned(),
            &self.beyond,
            blocks,
            provisional::HUB_SPAWN_COLUMN,
        )
    }
}

/// The hub's columns and its protection switch, shared by the world host, which switches it
/// (`crate::world::host::WorldHost::set_protection`), and the map-data connections, which send
/// the entry's map data in the variant in force (module docs).
pub(crate) struct HubMap {
    hub: WorldId,
    columns: Arc<HubColumns>,
    /// Whether the open variant is in force: the hub's protection is off.
    open: AtomicBool,
}

impl fmt::Debug for HubMap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HubMap")
            .field("hub", &self.hub)
            .field("open", &self.is_open())
            .finish_non_exhaustive()
    }
}

impl HubMap {
    /// The columns of `hub`, whose protection is `protection` (the store's switch).
    pub(crate) fn new(hub: WorldId, columns: Arc<HubColumns>, protection: bool) -> Self {
        Self {
            hub,
            columns,
            open: AtomicBool::new(!protection),
        }
    }

    /// The hub these columns are.
    pub(crate) fn hub(&self) -> WorldId {
        self.hub
    }

    /// The columns.
    pub(crate) fn columns(&self) -> &HubColumns {
        &self.columns
    }

    /// Whether the open variant is in force.
    pub(crate) fn is_open(&self) -> bool {
        self.open.load(Ordering::Acquire)
    }

    /// Puts the open (`true`) or the protected variant in force.
    pub(crate) fn set_open(&self, open: bool) {
        self.open.store(open, Ordering::Release);
    }

    /// `messages`, the hub entry's map data, in the variant in force, and which it is
    /// ([`HubColumns::entry_map_data`]).
    pub(crate) fn entry_map_data(&self, messages: Vec<RawMessage>) -> (Vec<RawMessage>, bool) {
        let open = self.is_open();
        (self.columns.entry_map_data(messages, open), open)
    }
}

/// The light of open air: sky light 15 (OBSERVED in most air cells, s9 section 3).
const SKY_LIGHT: u16 = 0x0F;

/// The zlib blob of the flat column `flat`.
fn encode_flat(flat: &KiwiColumn) -> Result<Vec<u8>, ColumnsError> {
    let encoded = flat
        .encode()
        .map_err(|error| ColumnsError::Encode(error.to_string()))?;
    kiwi::deflate_column(&encoded).map_err(|error| ColumnsError::Encode(error.to_string()))
}

/// The column a `WORLD_MAP_DATA` carries, decoded; `None` when it does not decode (it did once at
/// startup, so never in practice).
fn decode_column(message: &RawMessage) -> Option<KiwiColumn> {
    let data = wire::WorldMapData::from_raw(message).ok()?;
    let inflated = kiwi::inflate_column(&data.column).ok()?;
    KiwiColumn::decode(&inflated).ok()
}

/// The cell column at local `x`, `z` of `column`.
fn cell_column(column: &KiwiColumn, x: usize, z: usize) -> CellColumn {
    column
        .chunks
        .iter()
        .flat_map(|chunk| {
            (0..kiwi::CHUNK_EDGE).map(move |y| {
                let index = ChunkCells::index(x, y, z)?;
                chunk.cells.as_ref()?.get(index)
            })
        })
        .collect()
}

/// The flat column of `profile`'s layers, with fixed parts copied from `preference` (module docs).
fn flat_column(
    profile: &[Option<Cell>],
    preference: &[&KiwiColumn],
) -> Result<KiwiColumn, ColumnsError> {
    let mut chunks = Vec::with_capacity(kiwi::COLUMN_CHUNKS);
    for k in 0..kiwi::COLUMN_CHUNKS {
        let layers: Vec<Cell> = (0..kiwi::CHUNK_EDGE)
            .map(|y| {
                profile
                    .get(k * kiwi::CHUNK_EDGE + y)
                    .copied()
                    .flatten()
                    .unwrap_or_default()
            })
            .collect();
        let solid_layers = layers.iter().filter(|cell| cell.is_solid()).count();
        if solid_layers == 0 {
            let fixed = template_fixed(preference, k, false).ok_or(ColumnsError::NoTemplate {
                what: "without cells",
            })?;
            chunks.push(KiwiChunk::empty(fixed));
            continue;
        }
        let mut fixed = template_fixed(preference, k, true)
            .ok_or(ColumnsError::NoTemplate { what: "with cells" })?;
        let per_layer = kiwi::CHUNK_EDGE * kiwi::CHUNK_EDGE;
        let solid = u32::try_from(solid_layers * per_layer).unwrap_or(u32::MAX);
        let word = kiwi::FIXED_CELLS_WORD;
        fixed[word..word + 4].copy_from_slice(&solid.to_le_bytes());
        let mut cells = ChunkCells::filled(Cell::default());
        for (y, cell) in layers.iter().enumerate() {
            for z in 0..kiwi::CHUNK_EDGE {
                for x in 0..kiwi::CHUNK_EDGE {
                    if let Some(index) = ChunkCells::index(x, y, z) {
                        cells.set(index, *cell);
                    }
                }
            }
        }
        chunks.push(KiwiChunk {
            version: kiwi::KIWI_VERSION,
            fixed,
            cells: Some(cells),
            tail: kiwi::NO_RECORDS.to_vec(),
        });
    }
    Ok(KiwiColumn {
        version: kiwi::KIWI_VERSION,
        stamp: 0,
        reserved: 0,
        anchors: Vec::new(),
        anchor_pad: [0; 4],
        chunks,
    })
}

/// The fixed part of a captured chunk `k` with or without cells, from the first column of
/// `preference` that has one, a chunk without records first; any height when none has one at `k`.
fn template_fixed(
    preference: &[&KiwiColumn],
    k: usize,
    with_cells: bool,
) -> Option<[u8; kiwi::CHUNK_FIXED_LEN]> {
    let fits = |chunk: &&KiwiChunk| chunk.cells.is_some() == with_cells;
    let at_k = || preference.iter().filter_map(|column| column.chunks.get(k));
    at_k()
        .filter(fits)
        .find(|chunk| chunk.has_no_records())
        .or_else(|| at_k().find(fits))
        .or_else(|| {
            preference
                .iter()
                .flat_map(|column| column.chunks.iter())
                .find(fits)
        })
        .map(|chunk| chunk.fixed)
}

/// The column offsets (in columns) within `radius` blocks, Chebyshev, nearest first: by
/// Chebyshev distance, then straight-line distance, then x and z.
pub(crate) fn stream_offsets(radius: u32) -> Vec<(i32, i32)> {
    let reach = i32::try_from(radius).unwrap_or(i32::MAX) / COLUMN_EDGE;
    let mut offsets: Vec<(i32, i32)> = (-reach..=reach)
        .flat_map(|dx| (-reach..=reach).map(move |dz| (dx, dz)))
        .collect();
    offsets.sort_by_key(|&(dx, dz)| (dx.abs().max(dz.abs()), dx * dx + dz * dz, dx, dz));
    offsets
}

/// Chebyshev distance in blocks between two column origins.
pub(crate) fn column_distance(a: (i32, i32), b: (i32, i32)) -> u64 {
    let dx = (i64::from(a.0) - i64::from(b.0)).unsigned_abs();
    let dz = (i64::from(a.1) - i64::from(b.1)).unsigned_abs();
    dx.max(dz)
}

#[cfg(test)]
pub(crate) mod tests {
    use trove_codec::RawField;

    use super::*;

    /// The light of an open-air cell and of a solid one (s9 section 3).
    const SKY: u16 = 0x0F;

    /// A fixed part like the observed ones: sixteen floats, the colour varint (0x0BAD_F00D in 5
    /// bytes), a zero byte, the word 11 and the cell count; `cells` sets the count.
    pub(crate) fn fixed(seed: u32, cells: bool) -> [u8; kiwi::CHUNK_FIXED_LEN] {
        let mut out = [0u8; kiwi::CHUNK_FIXED_LEN];
        for i in 0..16 {
            let value = 0.25 + ((seed as usize + i * 5) % 11) as f32 * 0.05;
            out[i * 4..i * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        out[64..69].copy_from_slice(&[0x8D, 0xE0, 0xB7, 0xDD, 0x00]);
        out[70..74].copy_from_slice(&11u32.to_le_bytes());
        if cells {
            out[74..78].copy_from_slice(&1u32.to_le_bytes());
        }
        out
    }

    /// A synthetic captured column: stone to `top - 1`, grass at `top`, sky above; `bump` raises
    /// the cell column at local (5, 5) by that many blocks (something standing on the ground).
    pub(crate) fn synthetic_column(top: usize, bump: usize) -> KiwiColumn {
        let height = |x: usize, z: usize| if (x, z) == (5, 5) { top + bump } else { top };
        let chunks = (0..kiwi::COLUMN_CHUNKS)
            .map(|k| {
                let low = k * kiwi::CHUNK_EDGE;
                if low > top + bump {
                    return KiwiChunk::empty(fixed(k as u32, false));
                }
                let mut cells = ChunkCells::filled(Cell {
                    kind: 0,
                    data: 0,
                    light: SKY,
                });
                for y in 0..kiwi::CHUNK_EDGE {
                    for z in 0..kiwi::CHUNK_EDGE {
                        for x in 0..kiwi::CHUNK_EDGE {
                            let world_y = low + y;
                            let ground = height(x, z);
                            let cell = if world_y < ground {
                                Cell {
                                    kind: 3,
                                    data: 0x0001_0203,
                                    light: 0,
                                }
                            } else if world_y == ground {
                                Cell {
                                    kind: 2,
                                    data: 0x0001_0000,
                                    light: 0,
                                }
                            } else {
                                continue;
                            };
                            cells.set(ChunkCells::index(x, y, z).unwrap(), cell);
                        }
                    }
                }
                let mut fixed = fixed(k as u32, true);
                let solid = cells.solid_count() as u32;
                fixed[74..78].copy_from_slice(&solid.to_le_bytes());
                KiwiChunk {
                    version: kiwi::KIWI_VERSION,
                    fixed,
                    cells: Some(cells),
                    tail: vec![0x00, 0x01, 0x36, 0x02, 0x01, 0x1E],
                }
            })
            .collect();
        KiwiColumn {
            version: kiwi::KIWI_VERSION,
            stamp: 1,
            reserved: 0,
            anchors: vec![kiwi::Anchor {
                tag: 8,
                pos: [0, top as i32, 0],
            }],
            anchor_pad: [0; 4],
            chunks,
        }
    }

    /// A `WORLD_MAP_DATA` of `column` at `(x, z)`, marked as an entry column (field 4).
    pub(crate) fn entry_column(x: i32, z: i32, column: &KiwiColumn) -> RawMessage {
        let blob = kiwi::deflate_column(&column.encode().unwrap()).unwrap();
        protocol::map_column(x, z, Bytes::from(blob), None, true)
    }

    /// A 2 x 2 entry around (63, 64): ground at 40, one column bumped.
    pub(crate) fn sample_entry() -> Vec<RawMessage> {
        vec![
            entry_column(48, 48, &synthetic_column(40, 0)),
            entry_column(64, 48, &synthetic_column(40, 3)),
            entry_column(48, 64, &synthetic_column(40, 0)),
            entry_column(64, 64, &synthetic_column(40, 6)),
        ]
    }

    #[test]
    fn the_flat_column_copies_the_edge() {
        let columns = HubColumns::from_entry(&sample_entry()).unwrap();
        let summary = columns.summary();
        assert_eq!(summary.entry_columns, 4);
        assert_eq!(summary.edge_columns, 4);
        assert_eq!(summary.profile_of, 4 * 256);
        // Every cell column but the two bumped ones.
        assert_eq!(summary.profile_count, 4 * 256 - 2);
        assert_eq!(summary.flat_top, Some(40));
        assert_eq!(summary.flat_full_chunks, 3);
        let text = summary.to_string();
        assert!(text.contains("flat top 40"), "{text}");

        let flat = KiwiColumn::decode(&kiwi::inflate_column(columns.flat_blob()).unwrap()).unwrap();
        assert_eq!((flat.stamp, flat.anchors.len()), (0, 0));
        for x in [0, 7, 15] {
            for z in [0, 9, 15] {
                assert_eq!(flat.top_solid_y(x, z), Some(40));
                assert_eq!(flat.cell(x, 40, z).unwrap().kind, 2);
                assert_eq!(flat.cell(x, 39, z).unwrap().kind, 3);
                assert_eq!(flat.cell(x, 41, z).unwrap().light & 0x0F, 15);
                assert_eq!(flat.cell(x, 39, z).unwrap().light & 0x0F, 0);
            }
        }
        for (k, chunk) in flat.chunks.iter().enumerate() {
            assert!(chunk.has_no_records());
            let parts = chunk.fixed_parts();
            assert_eq!(parts.word, 11, "chunk {k}: copied from a captured chunk");
            match &chunk.cells {
                Some(cells) => assert_eq!(parts.cell_count, cells.solid_count() as u32),
                None => assert_eq!(parts.cell_count, 0),
            }
            // The floats are a captured chunk's of the same height.
            assert_eq!(chunk.fixed[..64], fixed(k as u32, false)[..64], "chunk {k}");
        }

        // Streaming: the entry's own columns as captured, their owner included, the rest flat.
        let mut origins: Vec<(i32, i32)> = columns.entry_origins().collect();
        origins.sort_unstable();
        assert_eq!(origins, [(48, 48), (48, 64), (64, 48), (64, 64)]);
        assert_eq!(columns.column((64, 48), false), sample_entry()[1]);
        let generated = wire::WorldMapData::from_raw(&columns.column((-32, 1024), false)).unwrap();
        assert_eq!((generated.x, generated.z), (Some(-32), Some(1024)));
        assert_eq!(&generated.column, columns.flat_blob());
        assert_eq!(
            (
                generated.overrides,
                generated.entry_column,
                generated.unknown_5
            ),
            (None, None, None)
        );
        // Nothing to open in this ground: the open flat column is the same.
        assert_eq!(
            columns.column((-32, 1024), true),
            columns.column((-32, 1024), false)
        );
    }

    #[test]
    fn the_terrain_follows_the_columns_and_the_flat_layers() {
        let columns = HubColumns::from_entry(&sample_entry()).unwrap();
        let content = crate::world::tables::placeholder();
        let terrain = columns.terrain(&content.blocks).unwrap();
        assert_eq!(terrain.column_count(), 4);
        assert_eq!(terrain.beyond_top(), Some(40));
        assert_eq!(
            terrain.top_solid_y(69, 69),
            Some(46),
            "the bump in (64, 64)"
        );
        assert_eq!(terrain.top_solid_y(500, -500), Some(40));
        // The spawn column (63, 64) is plain ground in (48, 64).
        use trove_world::TerrainGenerator;
        assert_eq!(
            terrain.spawn(),
            trove_world::Position::new(63.5, 41.0, 64.5)
        );
    }

    #[test]
    fn native_cells_are_the_entrys_and_the_flat_layers() {
        let columns = HubColumns::from_entry(&sample_entry()).unwrap();
        let positions = [
            [63, 40, 64],
            [63, 41, 64],
            [62, 38, 64],
            [69, 46, 69],
            [5000, 40, -7],
            [5000, 41, -7],
            [0, 200, 0],
            [0, -1, 0],
            [0, 256, 0],
        ];
        let cells = columns.native_cells(&positions, false);
        let kind = |pos: [i32; 3]| cells.get(&pos).map(|cell| (cell.kind, cell.light & 0xF));
        // The entry's grass, the air above it, the stone below, the bumped column's top.
        assert_eq!(kind([63, 40, 64]), Some((2, 0)));
        assert_eq!(kind([63, 41, 64]), Some((0, SKY)));
        assert_eq!(cells[&[62, 38, 64]].data, 0x0001_0203);
        assert_eq!(kind([69, 46, 69]), Some((2, 0)));
        // Beyond the entry, the flat layers; air in a chunk without cells.
        assert_eq!(kind([5000, 40, -7]), Some((2, 0)));
        assert_eq!(kind([5000, 41, -7]), Some((0, SKY)));
        assert_eq!(kind([0, 200, 0]), Some((0, SKY)));
        // Outside the column's height: nothing.
        assert_eq!(cells.len(), positions.len() - 2);
    }

    #[test]
    fn entries_without_usable_columns_are_refused() {
        assert_eq!(
            HubColumns::from_entry(&[]).unwrap_err(),
            ColumnsError::NoColumns
        );
        let broken = RawMessage {
            type_id: wire::WorldMapData::TYPE_ID,
            fields: vec![RawField::uint(0, 16), RawField::bytes(2, vec![0x78, 0x01])],
        };
        let error = HubColumns::from_entry(&[broken]).unwrap_err();
        assert!(
            matches!(error, ColumnsError::Undecodable { index: 0, .. }),
            "{error}"
        );
    }

    /// The meta line of a synthetic captured-column file.
    const CAPTURED_META: &str = r#"{"type":"meta","format":"troveps-map-columns/1","counts":{"columns":3,"undecodable":1,"block_changes":2}}"#;

    /// The `column` line of `message` at `(x, z)`, as `trovecap map-columns` writes it.
    fn column_line(x: i32, z: i32, message: &RawMessage) -> String {
        format!(
            r#"{{"type":"column","x":{x},"z":{z},"bytes":"{}"}}"#,
            crate::world::content::spawns::testing::base64(&message.encode().unwrap())
        )
    }

    /// A captured column at `(x, z)`: ground at `top`, no field 4.
    fn captured(x: i32, z: i32, top: usize) -> RawMessage {
        let blob = kiwi::deflate_column(&synthetic_column(top, 0).encode().unwrap()).unwrap();
        protocol::map_column(x, z, Bytes::from(blob), None, false)
    }

    fn load_captured(lines: &[String]) -> Result<CapturedColumns, CapturedColumnsError> {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hub.map-columns.jsonl");
        let mut file = File::create(&path).unwrap();
        for line in lines {
            writeln!(file, "{line}").unwrap();
        }
        CapturedColumns::load(&path)
    }

    /// A captured-column file: columns at (80, 48) and (-16, 0) with ground at 50 and 30, and one
    /// at the entry's (64, 64) with ground at 70.
    fn sample_captured() -> Vec<String> {
        vec![
            CAPTURED_META.to_owned(),
            column_line(-16, 0, &captured(-16, 0, 30)),
            column_line(64, 64, &captured(64, 64, 70)),
            column_line(80, 48, &captured(80, 48, 50)),
            r#"{"type":"end","columns":3,"bytes":0}"#.to_owned(),
        ]
    }

    #[test]
    fn captured_columns_load_with_counts_and_bounds() {
        let columns = load_captured(&sample_captured()).unwrap();
        let summary = columns.summary();
        assert_eq!(summary.columns, 3);
        assert_eq!(summary.bounds, Some([-16, 80, 0, 64]));
        assert_eq!(
            (summary.undecodable, summary.block_changes),
            (Some(1), Some(2))
        );
        assert!(summary.bytes > 0);
        let text = summary.to_string();
        assert!(
            text.starts_with("3 columns, ") && text.contains("origins x -16 to 80, z 0 to 64"),
            "{text}"
        );
        assert!(
            text.contains("1 undecodable; 2 later block changes not applied"),
            "{text}"
        );
    }

    #[test]
    fn captured_columns_stream_instead_of_flat_ones() {
        let mut columns = HubColumns::from_entry(&sample_entry()).unwrap();
        let flat = columns.flat_blob().clone();
        columns.add_captured(&load_captured(&sample_captured()).unwrap());
        let summary = columns.summary();
        assert_eq!(
            (summary.captured_columns, summary.captured_at_entry),
            (2, 1)
        );
        assert!(
            summary.to_string().ends_with(
                "; 2 captured columns past the entry's (1 at the entry's origins left out)"
            ),
            "{summary}"
        );
        // The flat layers stay the entry edge's.
        assert_eq!(summary.flat_top, Some(40));
        assert_eq!(columns.flat_blob(), &flat);

        // A captured column goes out as the file holds it.
        assert_eq!(columns.column((80, 48), false), captured(80, 48, 50));
        assert_eq!(columns.column((-16, 0), false), captured(-16, 0, 30));
        // The entry's own column keeps its origin.
        assert_eq!(columns.column((64, 64), false), sample_entry()[3]);
        // Elsewhere the flat column.
        let generated = wire::WorldMapData::from_raw(&columns.column((96, 48), false)).unwrap();
        assert_eq!(&generated.column, &flat);
        // Only the entry's columns count as sent at entry.
        assert_eq!(columns.entry_origins().count(), 4);
    }

    #[test]
    fn the_terrain_and_the_native_cells_see_captured_columns() {
        let mut columns = HubColumns::from_entry(&sample_entry()).unwrap();
        columns.add_captured(&load_captured(&sample_captured()).unwrap());
        let content = crate::world::tables::placeholder();
        let terrain = columns.terrain(&content.blocks).unwrap();
        assert_eq!(terrain.column_count(), 6);
        assert_eq!(
            terrain.top_solid_y(85, 50),
            Some(50),
            "captured at (80, 48)"
        );
        assert_eq!(terrain.top_solid_y(-9, 3), Some(30), "captured at (-16, 0)");
        assert_eq!(
            terrain.top_solid_y(69, 69),
            Some(46),
            "the entry's (64, 64)"
        );
        assert_eq!(terrain.top_solid_y(500, -500), Some(40), "flat beyond");
        assert_eq!(terrain.beyond_top(), Some(40));

        let cells = columns.native_cells(
            &[
                [85, 50, 50],
                [85, 49, 50],
                [85, 51, 50],
                [-9, 30, 3],
                [69, 70, 69],
                [96, 40, 48],
            ],
            false,
        );
        let kind = |pos: [i32; 3]| cells.get(&pos).map(|cell| (cell.kind, cell.light & 0xF));
        assert_eq!(kind([85, 50, 50]), Some((2, 0)), "captured grass");
        assert_eq!(kind([85, 49, 50]), Some((3, 0)), "captured stone");
        assert_eq!(kind([85, 51, 50]), Some((0, SKY)), "captured air");
        assert_eq!(kind([-9, 30, 3]), Some((2, 0)));
        assert_eq!(
            kind([69, 70, 69]),
            Some((0, SKY)),
            "the entry's, not the file's"
        );
        assert_eq!(kind([96, 40, 48]), Some((2, 0)), "the flat layers");
    }

    #[test]
    fn captured_column_files_are_refused_by_line() {
        let refused = |lines: Vec<String>, wanted: &str| {
            let error = load_captured(&lines).map(|_| ()).unwrap_err().to_string();
            assert!(error.contains(wanted), "{wanted:?} not in {error:?}");
        };
        let end = |n: usize| format!(r#"{{"type":"end","columns":{n},"bytes":0}}"#);
        let meta = CAPTURED_META.to_owned();
        let good = |x: i32, z: i32| column_line(x, z, &captured(x, z, 40));

        refused(Vec::new(), "empty file");
        refused(
            vec![
                r#"{"type":"meta","format":"troveps-world-entry/1"}"#.to_owned(),
                end(0),
            ],
            "not a troveps-map-columns/1 file",
        );
        refused(vec![meta.clone(), good(0, 0)], "no end record");
        refused(
            vec![meta.clone(), good(0, 0), end(2)],
            "the end record counts 2 columns, the file holds 1",
        );
        refused(
            vec![meta.clone(), end(0), good(0, 0)],
            "line 3: a record after the end record",
        );
        refused(
            vec![meta.clone(), r#"{"type":"chunk"}"#.to_owned(), end(0)],
            "line 2: unknown record type",
        );
        refused(
            vec![
                meta.clone(),
                r#"{"type":"column","x":0,"z":0,"bytes":"A*AA"}"#.to_owned(),
                end(1),
            ],
            "line 2: the column's bytes are not base64",
        );
        // An owner is kept, even one wider than the schema's u32.
        let mut owned = captured(16, 0, 40);
        owned.fields.push(RawField::uint(4, 1 << 40));
        owned.fields.push(RawField::uint(5, 1));
        let kept = load_captured(&[meta.clone(), column_line(16, 0, &owned), end(1)]).unwrap();
        assert_eq!(kept.message_at((16, 0)), Some(&owned));
        refused(
            vec![meta.clone(), good(0, 0), good(32, 16), good(0, 0), end(3)],
            "line 4: a second column at the origin of line 2",
        );
        refused(
            vec![
                meta.clone(),
                column_line(16, 0, &captured(32, 0, 40)),
                end(1),
            ],
            "line 2: the message lies at another origin",
        );
        refused(
            vec![meta.clone(), column_line(8, 0, &captured(8, 0, 40)), end(1)],
            "line 2: its origin is not a multiple of 16",
        );
        let other = RawMessage {
            type_id: wire::WorldData::TYPE_ID,
            fields: vec![RawField::int(0, -5)],
        };
        refused(
            vec![meta.clone(), column_line(0, 0, &other), end(1)],
            "line 2: the message is not a WORLD_MAP_DATA",
        );
        // A column that does not decode: the earliest such line is named, whatever thread found it.
        let broken = |x: i32| RawMessage {
            type_id: wire::WorldMapData::TYPE_ID,
            fields: vec![
                RawField::int(0, i64::from(x)),
                RawField::bytes(2, vec![0x78, 0x01]),
            ],
        };
        let mut lines = vec![meta.clone()];
        for i in 0..40 {
            let x = i * 16 + 16;
            lines.push(if i == 17 || i == 31 {
                column_line(x, 0, &broken(x))
            } else {
                good(x, 0)
            });
        }
        lines.push(end(40));
        refused(lines, "line 19: the column does not decode");

        // More columns than troved takes: refused before any is decoded.
        let mut lines = vec![meta];
        for i in 0..=MAX_CAPTURED_COLUMNS {
            let x = i32::try_from(i).unwrap() * 16;
            lines.push(column_line(x, 0, &broken(x)));
        }
        lines.push(end(MAX_CAPTURED_COLUMNS + 1));
        refused(lines, "more than 16384 columns");
    }

    /// Reads the private map-column file `TROVEPS_PRIVATE_MAP_COLUMNS` names (written by `trovecap
    /// map-columns`), in place, and prints counts and bounds only; with `TROVEPS_PRIVATE_ENTRY`
    /// too, the hub's columns built from both. Skipped without the variable.
    #[test]
    fn private_map_columns() {
        let Some(path) = std::env::var_os("TROVEPS_PRIVATE_MAP_COLUMNS") else {
            return;
        };
        let started = std::time::Instant::now();
        let captured = CapturedColumns::load(std::path::Path::new(&path)).unwrap();
        println!(
            "captured: {} (loaded in {:.1} s)",
            captured.summary(),
            started.elapsed().as_secs_f64()
        );
        let Some(entry) = std::env::var_os("TROVEPS_PRIVATE_ENTRY") else {
            return;
        };
        let content =
            crate::world::content::CapturedEntryContent::load(std::path::Path::new(&entry))
                .unwrap();
        use crate::world::content::WorldEntryContent;
        let mut columns = HubColumns::from_entry(&content.map_columns()).unwrap();
        columns.add_captured(&captured);
        println!("hub: {}", columns.summary());
        println!("hub protection: {}", columns.protection());
        let blocks = crate::world::tables::placeholder();
        let terrain = columns.terrain(&blocks.blocks).unwrap();
        use trove_world::TerrainGenerator;
        println!(
            "terrain: {} columns, spawn height {}",
            terrain.column_count(),
            terrain.spawn().y
        );
    }

    /// Reads the private entry file `TROVEPS_PRIVATE_ENTRY` names, in place, and prints aggregates
    /// only (heights, kinds, counts; no positions, no data words): the flat column's layers, its
    /// chunks, and how the edge's tops compare with it. Skipped without the variable.
    #[test]
    fn private_entry_columns() {
        let Some(path) = std::env::var_os("TROVEPS_PRIVATE_ENTRY") else {
            return;
        };
        let content =
            crate::world::content::CapturedEntryContent::load(std::path::Path::new(&path)).unwrap();
        use crate::world::content::WorldEntryContent;
        let messages = content.map_columns();
        let columns = HubColumns::from_entry(&messages).unwrap();
        println!("summary: {}", columns.summary());
        println!("protection: {}", columns.protection());
        // Columns by owner (field 4 absent, 1 or another id) and field 5, and by whether their
        // base cells hold bit 30 or kind 23: counts only.
        let mut owners: std::collections::BTreeMap<(&str, bool, bool), usize> = Default::default();
        for message in &messages {
            let owner = match message.field(OWNER_FIELD).and_then(|f| f.value.as_int()) {
                None => "absent",
                Some(1) => "1",
                Some(_) => "other",
            };
            let set = message.field(SET_OWNER_FIELD).is_some();
            let data = typed_column(message).unwrap();
            let column = KiwiColumn::decode(&kiwi::inflate_column(&data.column).unwrap()).unwrap();
            let (_, opened) = open_column(message, &column).unwrap();
            let protected = opened.protected_cells + opened.hard_cells > 0;
            *owners.entry((owner, set, protected)).or_default() += 1;
        }
        println!("entry columns by (field 4, field 5, protected cells): {owners:?}");
        let inflated = kiwi::inflate_column(&columns.flat).unwrap();
        let flat = KiwiColumn::decode(&inflated).unwrap();
        assert_eq!(
            flat.encode().unwrap(),
            inflated,
            "the flat column round-trips"
        );
        // The layers as runs of (kind, light nibble, light high bits, data zero or not).
        type Layer = (u16, u16, u16, bool);
        let mut runs: Vec<(usize, usize, Layer)> = Vec::new();
        for y in 0..kiwi::COLUMN_HEIGHT {
            let key = flat.cell(0, y, 0).map_or((0, 15, 0, false), |c| {
                (c.kind, c.light & 0x0F, c.light >> 4, c.data != 0)
            });
            match runs.last_mut() {
                Some((_, end, last)) if *last == key => *end = y,
                _ => runs.push((y, y, key)),
            }
        }
        for (start, end, (kind, sky, high, data)) in runs {
            println!(
                "layers y {start}..={end}: kind {kind}, sky light {sky}, light high {high}, data {}",
                if data { "set" } else { "0" }
            );
        }
        for (k, chunk) in flat.chunks.iter().enumerate() {
            let parts = chunk.fixed_parts();
            println!(
                "chunk {k}: cells {}, colour {}, byte {}, word {}, cell count {}",
                chunk.cells.is_some(),
                if parts.colour == 0 { "0" } else { "set" },
                parts.flag,
                parts.word,
                parts.cell_count
            );
        }
        // The tops of the edge's sides that face streamed ground, against the flat top.
        let flat_top = columns.summary().flat_top.unwrap_or(-1);
        let mut decoded = HashMap::new();
        for message in &messages {
            let data = wire::WorldMapData::from_raw(message).unwrap();
            let column = KiwiColumn::decode(&kiwi::inflate_column(&data.column).unwrap()).unwrap();
            decoded.insert((data.x.unwrap_or(0), data.z.unwrap_or(0)), column);
        }
        let mut seam: std::collections::BTreeMap<i64, usize> = Default::default();
        for (&(x, z), column) in &decoded {
            for (dx, dz) in [(16, 0), (-16, 0), (0, 16), (0, -16)] {
                if decoded.contains_key(&(x + dx, z + dz)) {
                    continue;
                }
                for i in 0..kiwi::CHUNK_EDGE {
                    let (cx, cz) = match (dx, dz) {
                        (16, _) => (15, i),
                        (-16, _) => (0, i),
                        (_, 16) => (i, 15),
                        _ => (i, 0),
                    };
                    let top = column.top_solid_y(cx, cz).map_or(-1, |y| y as i64);
                    *seam.entry(top - i64::from(flat_top)).or_default() += 1;
                }
            }
        }
        println!("edge side tops minus the flat top (difference: cells): {seam:?}");
        // The cell count against cells and records, over every chunk of the entry.
        let mut by: std::collections::BTreeMap<(bool, bool, bool), usize> = Default::default();
        let mut values = std::collections::BTreeSet::new();
        for column in decoded.values() {
            for chunk in &column.chunks {
                let count = chunk.fixed_parts().cell_count;
                values.insert(count);
                *by.entry((chunk.cells.is_some(), !chunk.has_no_records(), count != 0))
                    .or_default() += 1;
            }
        }
        println!(
            "chunks by (cells, records, cell count set): {by:?}; {} distinct cell counts",
            values.len()
        );
        let blocks = crate::world::tables::placeholder();
        let terrain = columns.terrain(&blocks.blocks).unwrap();
        use trove_world::TerrainGenerator;
        println!("spawn height {}", terrain.spawn().y);
    }

    /// [`synthetic_column`] with a plaza on its ground layer: kind 23 with the data word
    /// 0x6012_3456 at local x below 8, grass with 0x6000_0001 elsewhere (bits 30 and 29 set, as
    /// in the plaza's 0x60xxxxxx words).
    pub(crate) fn plaza_column(top: usize) -> KiwiColumn {
        let mut column = synthetic_column(top, 0);
        let (k, y) = (top / kiwi::CHUNK_EDGE, top % kiwi::CHUNK_EDGE);
        let cells = column.chunks[k].cells.as_mut().unwrap();
        for z in 0..kiwi::CHUNK_EDGE {
            for x in 0..kiwi::CHUNK_EDGE {
                let cell = if x < 8 {
                    Cell {
                        kind: HARD_PLAZA_KIND,
                        data: 0x6012_3456,
                        light: 0,
                    }
                } else {
                    Cell {
                        kind: 2,
                        data: 0x6000_0001,
                        light: 0,
                    }
                };
                cells.set(ChunkCells::index(x, y, z).unwrap(), cell);
            }
        }
        column
    }

    /// The overrides of [`plaza_message`]: in chunk 2, one kind-23 cell with bit 30 and one stone.
    fn plaza_overrides() -> Vec<wire::MapdataChunkOverrides> {
        use crate::protocol::{CellOverride, override_lists};
        let mut overrides: Vec<_> = (0..kiwi::COLUMN_CHUNKS)
            .map(|_| override_lists(&[]))
            .collect();
        overrides[2] = override_lists(&[
            CellOverride {
                cell: 5,
                kind: HARD_PLAZA_KIND,
                data: 0x4000_00FF,
                light: 0,
            },
            CellOverride {
                cell: 6,
                kind: 3,
                data: 0x0001_0203,
                light: 0,
            },
        ]);
        overrides
    }

    /// [`plaza_column`] at `(x, z)` with ground at 40, as the official entry sends the plaza: owned
    /// by 1 (fields 4 and 5) and with overrides.
    pub(crate) fn plaza_message(x: i32, z: i32) -> RawMessage {
        let blob = kiwi::deflate_column(&plaza_column(40).encode().unwrap()).unwrap();
        protocol::map_column(x, z, Bytes::from(blob), Some(plaza_overrides()), true)
    }

    #[test]
    fn the_open_variant_clears_bit_30_turns_23_into_24_and_releases_the_owner() {
        use crate::protocol::{CellOverride, parse_override_lists};
        let message = plaza_message(48, 64);
        let column = plaza_column(40);
        assert_eq!(
            message.field(SET_OWNER_FIELD).unwrap().value.as_int(),
            Some(1)
        );
        let (open, summary) = open_column(&message, &column).unwrap();
        assert_eq!(
            summary,
            ProtectionSummary {
                owned_columns: 1,
                unapplied_owners: 0,
                protected_cells: 256,
                hard_cells: 128,
                override_cells: 1,
            }
        );
        // The owner goes and field 5 stays set: the client sets the column's owner to 0.
        assert!(open.field(OWNER_FIELD).is_none());
        assert_eq!(open.field(SET_OWNER_FIELD).unwrap().value.as_int(), Some(1));
        let data = wire::WorldMapData::from_raw(&open).unwrap();
        assert_eq!((data.x, data.z), (Some(48), Some(64)));
        let opened = KiwiColumn::decode(&kiwi::inflate_column(&data.column).unwrap()).unwrap();
        // The plaza: kind 24 with its colour, bit 30 gone and the other bits kept.
        assert_eq!(
            opened.cell(3, 40, 7),
            Some(Cell {
                kind: OPEN_PLAZA_KIND,
                data: 0x2012_3456,
                light: 0
            })
        );
        assert_eq!(
            opened.cell(12, 40, 7),
            Some(Cell {
                kind: 2,
                data: 0x2000_0001,
                light: 0
            })
        );
        // Everything else as it was.
        assert_eq!(opened.cell(3, 39, 7), column.cell(3, 39, 7));
        assert_eq!(opened.cell(3, 41, 7), column.cell(3, 41, 7));
        assert_eq!(
            (opened.stamp, &opened.anchors),
            (column.stamp, &column.anchors)
        );
        for (got, was) in opened.chunks.iter().zip(&column.chunks) {
            assert_eq!((got.fixed, &got.tail), (was.fixed, &was.tail));
        }
        // The overrides the same way, the other chunks' as they were.
        let overrides = data.overrides.unwrap();
        assert_eq!(overrides.len(), 16);
        assert_eq!(
            parse_override_lists(&overrides[2]).unwrap(),
            [
                CellOverride {
                    cell: 5,
                    kind: OPEN_PLAZA_KIND,
                    data: 0xFF,
                    light: 0
                },
                CellOverride {
                    cell: 6,
                    kind: 3,
                    data: 0x0001_0203,
                    light: 0
                },
            ]
        );
        assert_eq!(overrides[0], plaza_overrides()[0]);
        assert_eq!(
            open_cell(Cell {
                kind: 23,
                data: 0xE0FF_FFFF,
                light: 7
            }),
            Cell {
                kind: 24,
                data: 0xA0FF_FFFF,
                light: 7
            }
        );

        // A column with nothing to open keeps its blob; its owner without field 5 goes too.
        let plain = sample_entry().remove(0);
        let (open, summary) = open_column(&plain, &synthetic_column(40, 0)).unwrap();
        assert_eq!(
            summary,
            ProtectionSummary {
                unapplied_owners: 1,
                ..ProtectionSummary::default()
            }
        );
        assert_eq!(open.field(2), plain.field(2), "the blob as it was");
        assert!(open.field(OWNER_FIELD).is_none());
        assert_eq!(open.field(SET_OWNER_FIELD).unwrap().value.as_int(), Some(1));
    }

    #[test]
    fn hub_columns_serve_both_variants() {
        let mut entry = sample_entry();
        entry[2] = plaza_message(48, 64);
        let mut columns = HubColumns::from_entry(&entry).unwrap();
        let summary = columns.protection();
        assert_eq!((summary.owned_columns, summary.unapplied_owners), (1, 3));
        assert_eq!(
            (
                summary.protected_cells,
                summary.hard_cells,
                summary.override_cells
            ),
            (256, 128, 1)
        );
        // Protected: as captured, the owner included; open: the open variant.
        assert_eq!(columns.column((48, 64), false), entry[2]);
        let open = columns.column((48, 64), true);
        assert_eq!(open, open_column(&entry[2], &plaza_column(40)).unwrap().0);
        assert!(columns.column((48, 48), true).field(OWNER_FIELD).is_none());

        // The entry's map data: its own columns replaced by origin when open, its block changes
        // opened, the rest as it is.
        let manifest = protocol::column_manifest(&[(48, 64), (48, 48)]);
        let plaza_cell = |cell, data| protocol::CellOverride {
            cell,
            kind: HARD_PLAZA_KIND,
            data,
            light: 0,
        };
        let protected_change = protocol::block_change([48, 32, 64], &[plaza_cell(5, 0x4012_3456)]);
        let plain_change = protocol::block_change(
            [48, 32, 48],
            &[protocol::CellOverride {
                cell: 6,
                kind: 3,
                data: 0x0001_0203,
                light: 0,
            }],
        );
        let phase = vec![
            manifest.clone(),
            entry[2].clone(),
            entry[0].clone(),
            protected_change,
            plain_change.clone(),
        ];
        assert_eq!(columns.entry_map_data(phase.clone(), false), phase);
        let opened_change = protocol::block_change(
            [48, 32, 64],
            &[protocol::CellOverride {
                kind: OPEN_PLAZA_KIND,
                ..plaza_cell(5, 0x0012_3456)
            }],
        );
        assert_eq!(
            columns.entry_map_data(phase, true),
            [
                manifest,
                open,
                columns.column((48, 48), true),
                opened_change,
                plain_change
            ]
        );

        // The cells a refused edit puts back follow the variant.
        let positions = [[50, 40, 70], [60, 40, 70], [50, 39, 70]];
        let protected = columns.native_cells(&positions, false);
        let opened = columns.native_cells(&positions, true);
        assert_eq!(
            (protected[&[50, 40, 70]].kind, protected[&[50, 40, 70]].data),
            (23, 0x6012_3456)
        );
        assert_eq!(
            (opened[&[50, 40, 70]].kind, opened[&[50, 40, 70]].data),
            (24, 0x2012_3456)
        );
        assert_eq!(opened[&[60, 40, 70]].data, 0x2000_0001);
        assert_eq!(opened[&[50, 39, 70]], protected[&[50, 39, 70]]);

        // Captured columns past the entry's get their open variant too.
        let mut owned = captured(80, 48, 40);
        owned.fields.push(trove_codec::RawField::uint(4, 1 << 40));
        owned.fields.push(trove_codec::RawField::uint(5, 1));
        let file = load_captured(&[
            CAPTURED_META.to_owned(),
            column_line(80, 48, &owned),
            r#"{"type":"end","columns":1,"bytes":0}"#.to_owned(),
        ])
        .unwrap();
        columns.add_captured(&file);
        assert_eq!(columns.protection().owned_columns, 2);
        assert_eq!(columns.column((80, 48), false), owned);
        let open = columns.column((80, 48), true);
        assert!(open.field(OWNER_FIELD).is_none());
        assert_eq!(open.field(2), owned.field(2), "nothing else to open");
    }

    #[test]
    fn a_flat_column_of_protected_ground_opens_too() {
        // An entry of plaza columns only: the flat layers are a plaza cell column.
        let entry: Vec<RawMessage> = [(48, 48), (64, 48), (48, 64), (64, 64)]
            .iter()
            .map(|&(x, z)| plaza_message(x, z))
            .collect();
        let columns = HubColumns::from_entry(&entry).unwrap();
        let cells_of = |message: &RawMessage| {
            let data = wire::WorldMapData::from_raw(message).unwrap();
            let column = KiwiColumn::decode(&kiwi::inflate_column(&data.column).unwrap()).unwrap();
            assert!(
                data.entry_column.is_none() && data.unknown_5.is_none(),
                "no owner"
            );
            column.cell(0, 40, 0).unwrap()
        };
        let protected = cells_of(&columns.column((1024, -512), false));
        let opened = cells_of(&columns.column((1024, -512), true));
        assert!(protected.data & PROTECTED_CELL_BIT != 0, "{protected:?}");
        assert_eq!(opened, open_cell(protected));
        // trove-world's terrain keeps which cells are solid: the same in both variants.
        let content = crate::world::tables::placeholder();
        assert_eq!(
            columns.terrain(&content.blocks).unwrap().beyond_top(),
            Some(40)
        );
    }

    #[test]
    fn the_hub_map_holds_the_switch() {
        let mut entry = sample_entry();
        entry[2] = plaza_message(48, 64);
        let columns = Arc::new(HubColumns::from_entry(&entry).unwrap());
        let map = HubMap::new(WorldId(3), Arc::clone(&columns), true);
        assert!(!map.is_open());
        assert_eq!(map.entry_map_data(entry.clone()), (entry.clone(), false));
        map.set_open(true);
        let (sent, open) = map.entry_map_data(entry.clone());
        assert!(open);
        assert_eq!(sent[2], columns.column((48, 64), true));
        assert!(sent.iter().all(|m| m.field(OWNER_FIELD).is_none()));
        assert_eq!(map.hub(), WorldId(3));
        assert!(
            HubMap::new(WorldId(3), columns, false).is_open(),
            "protection off"
        );
    }

    #[test]
    fn offsets_run_nearest_first() {
        let offsets = stream_offsets(192);
        assert_eq!(offsets.len(), 25 * 25);
        assert_eq!(offsets[0], (0, 0));
        let ring = |&(dx, dz): &(i32, i32)| dx.abs().max(dz.abs());
        assert!(offsets.windows(2).all(|w| ring(&w[0]) <= ring(&w[1])));
        // Within a ring, the sides before the corners.
        assert_eq!(ring(&offsets[1]), 1);
        assert_eq!(offsets[1].0.abs() + offsets[1].1.abs(), 1);
        assert_eq!(offsets[8], (1, 1));
        assert_eq!(stream_offsets(15), [(0, 0)]);
        assert_eq!(column_distance((-16, 32), (48, 0)), 64);
    }
}
