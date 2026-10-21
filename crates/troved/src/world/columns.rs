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
//! and heights only.

use std::collections::HashMap;
use std::fmt;

use bytes::Bytes;
use trove_codec::RawMessage;
use trove_codec::generated::p1_103_455 as wire;
use trove_codec::typed::Message;
use trove_content::kiwi::{self, Cell, ChunkCells, KiwiChunk, KiwiColumn};
use trove_world::{BaseColumn, BlockCatalog, COLUMN_EDGE, ColumnTerrain, WorldError, provisional};

use crate::protocol;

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
        )
    }
}

/// The hub's columns for streaming (module docs).
pub(crate) struct HubColumns {
    /// The entry's columns by origin, as streaming re-sends one after an unload: the captured
    /// message without field 4, which marks a connection's first batch only (OBSERVED).
    entry: HashMap<(i32, i32), RawMessage>,
    /// The flat column's field 2.
    flat: Bytes,
    /// The entry's columns as trove-world's terrain sees them.
    base: Vec<BaseColumn>,
    /// The flat column's layers, solid or not, from y 0.
    beyond: Vec<bool>,
    /// The flat column's cells, from y 0 (`None` in a chunk without cells).
    profile: Vec<Option<Cell>>,
    summary: ColumnsSummary,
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
    /// Reads the entry's columns (`WORLD_MAP_DATA` messages) and builds the flat column (module
    /// docs). When the entry sends a column twice, the later one counts, as for the client.
    pub(crate) fn from_entry(columns: &[RawMessage]) -> Result<Self, ColumnsError> {
        let mut decoded: HashMap<(i32, i32), (KiwiColumn, RawMessage, BaseColumn)> = HashMap::new();
        for (index, message) in columns.iter().enumerate() {
            let bad = |reason: String| ColumnsError::Undecodable { index, reason };
            let data = wire::WorldMapData::from_raw(message).map_err(|e| bad(e.to_string()))?;
            let (x, z) = (data.x.unwrap_or(0), data.z.unwrap_or(0));
            if x.rem_euclid(COLUMN_EDGE) != 0 || z.rem_euclid(COLUMN_EDGE) != 0 {
                return Err(bad(format!(
                    "its position is not a multiple of {COLUMN_EDGE}"
                )));
            }
            let inflated = kiwi::inflate_column(&data.column).map_err(|e| bad(e.to_string()))?;
            let column = KiwiColumn::decode(&inflated).map_err(|e| bad(e.to_string()))?;
            let base = BaseColumn::from_kiwi([x, z], &column).map_err(|e| bad(e.to_string()))?;
            let mut resend = message.clone();
            resend.fields.retain(|field| field.num != 4);
            decoded.insert((x, z), (column, resend, base));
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
            let (column, _, _) = &decoded[origin];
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
        let encoded = flat
            .encode()
            .map_err(|error| ColumnsError::Encode(error.to_string()))?;
        let blob = kiwi::deflate_column(&encoded)
            .map_err(|error| ColumnsError::Encode(error.to_string()))?;
        let beyond: Vec<bool> = profile
            .iter()
            .map(|cell| cell.is_some_and(|cell| cell.is_solid()))
            .collect();
        let base = origins
            .iter()
            .map(|origin| decoded[origin].2.clone())
            .collect();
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
        };
        let entry = decoded
            .into_iter()
            .map(|(origin, (_, resend, _))| (origin, resend))
            .collect();
        Ok(Self {
            entry,
            flat: Bytes::from(blob),
            base,
            beyond,
            profile,
            summary,
        })
    }

    /// The cells the client was given at `positions` (block coordinates): the entry's columns'
    /// cells where they are, the flat column's elsewhere, for block edits that put a cell back
    /// (`crate::world::build`). A cell in a chunk without cells is air with sky light (INFERRED,
    /// s9 section 3). Positions below 0 or above the column are left out. Each entry column needed
    /// is decoded once per call.
    pub(crate) fn native_cells(&self, positions: &[[i32; 3]]) -> HashMap<[i32; 3], Cell> {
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
            let cell = match self.entry.get(&origin) {
                Some(message) => {
                    let column = decoded
                        .entry(origin)
                        .or_insert_with(|| decode_column(message));
                    let Some(column) = column else {
                        continue;
                    };
                    // Within the column: 0 to 15.
                    let (lx, lz) = ((x - ox) as usize, (z - oz) as usize);
                    column.cell(lx, height, lz).unwrap_or(air)
                }
                None => self.profile.get(height).copied().flatten().unwrap_or(air),
            };
            cells.insert(pos, cell);
        }
        cells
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

    /// The `WORLD_MAP_DATA` that streams the column at `origin`: the entry's own column there,
    /// else the flat one.
    pub(crate) fn column(&self, origin: (i32, i32)) -> RawMessage {
        match self.entry.get(&origin) {
            Some(captured) => captured.clone(),
            None => protocol::map_column(origin.0, origin.1, self.flat.clone(), None, false),
        }
    }

    /// The hub's terrain for trove-world: the entry's columns, the flat layers beyond, the spawn
    /// on the hub's spawn column ([`provisional::HUB_SPAWN_COLUMN`]).
    pub(crate) fn terrain(&self, blocks: &BlockCatalog) -> Result<ColumnTerrain, WorldError> {
        ColumnTerrain::new(
            self.base.iter().cloned(),
            &self.beyond,
            blocks,
            provisional::HUB_SPAWN_COLUMN,
        )
    }
}

/// The light of open air: sky light 15 (OBSERVED in most air cells, s9 section 3).
const SKY_LIGHT: u16 = 0x0F;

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

        // Streaming: the entry's own columns as captured but for field 4, the rest flat.
        let mut origins: Vec<(i32, i32)> = columns.entry_origins().collect();
        origins.sort_unstable();
        assert_eq!(origins, [(48, 48), (48, 64), (64, 48), (64, 64)]);
        let own = columns.column((64, 48));
        assert!(own.field(4).is_none());
        assert_eq!(own.field(2), sample_entry()[1].field(2));
        let generated = wire::WorldMapData::from_raw(&columns.column((-32, 1024))).unwrap();
        assert_eq!((generated.x, generated.z), (Some(-32), Some(1024)));
        assert_eq!(&generated.column, columns.flat_blob());
        assert_eq!((generated.overrides, generated.entry_column), (None, None));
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
        let cells = columns.native_cells(&positions);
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
