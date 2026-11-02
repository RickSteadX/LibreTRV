//! The hub's map columns: what the entry's map data and map streaming send (item 3 of
//! docs/showcase.md, step W4), read once at startup into trove-world's model of them
//! ([`trove_world::ColumnSet`], [`trove_world::ColumnTerrain`]; docs/refactor.md step 4.4).
//!
//! The hub's model reads the entry's columns ([`super::content::HubEntry::map_columns`]), in
//! memory only: each column's cells, with the overrides of its field 3 applied over them as the
//! client applies them (FACT, docs/research/protocol-map/world.md section 2.2), its shell (header,
//! fixed parts and records) as captured, and its owner, fields 4 and 5. What lies past them is
//! `world.map_beyond` ([`MapBeyond`]): by default the hub's plaza as captured and generated
//! ground behind it (`HubModel::with_plaza`, below); with `captured`, the entry's columns, the
//! captured columns of `world.map_columns` past them and one generated flat column beyond
//! (`HubModel::from_entry`, as before world generation). The model is the hub's terrain in
//! trove-world, with or without streaming, and the one source of every column troved sends and
//! of the cells a refused block edit puts back (`crate::world::build`):
//!
//! - the entry's map data still goes out on the map-data connection (the `mapdata` module), each of
//!   its columns as the model encodes it, its other messages as captured (`entry_map_data`, which
//!   the world host runs for the connection in the variant trove-world holds in force,
//!   docs/refactor.md step 5.3); the world's stored edits follow at the join;
//! - every column the world host sends later, by streaming or again after a protection switch, is
//!   the column as trove-world's instance encodes it, with the world's edits inside it baked in
//!   ([`trove_world::Instance::column`]);
//! - the cells a refused edit puts back are the instance's ([`trove_world::Instance::cell_at`]).
//!
//! Without streaming, the server uses the model when the entry's columns decode, and otherwise
//! keeps the hub flat and the entry's map data as captured (`crate::ServerBuilder::start`); with
//! streaming, columns that do not decode stop the start. Every column is encoded once at startup,
//! in both variants (`warm`), so that neither the entry's map data nor a first walk waits for it;
//! with generated ground, so is every generated column of the entry and within the streaming
//! radius of the spawn's column, once, since its blob is the same in both variants.
//!
//! # The ground behind the plaza
//!
//! With `world.map_beyond: generated` (the default; docs/worldgen.md), `HubModel::with_plaza`
//! builds the model with [`trove_world::ColumnSet::with_plaza`] from the entry's columns and, with
//! `world.map_columns`, the captured ones:
//!
//! - **The plaza** is the 8-connected block of protected columns around the spawn's column (origin
//!   48, 64 of [`provisional::HUB_SPAWN_COLUMN`]), the holes inside it included: a column is
//!   protected when it applies an owner other than 0 or holds a cell with bit 30 or of kind 23
//!   ([`trove_world::ColumnData::is_protected`]). Its columns go out as captured, as before; when
//!   the spawn's column is not protected (another hub, a synthetic entry), the plaza is the
//!   entry's columns, with a warning.
//! - **Every other origin is generated** ([`trove_world::worldgen`]): a seeded noise heightmap
//!   (`world.map_seed`, 0 by default) that meets the plaza's outer ground at the seam, its layers
//!   and light copied from the plaza's edge. The entry's columns outside the plaza go out
//!   generated too, as does an origin the entry's column manifest lists that no source holds:
//!   `crate::world::content::CapturedEntryContent::fill_manifest` adds a stub for it
//!   (`map_stub`), `WORLD_MAP_DATA {0: x, 1: z}` without a column, which `entry_map_data` fills
//!   from the model, so the client no longer waits for it at "Entering World". The map-data
//!   connection never sends a stub left unfilled (`drop_stubs`).
//! - **The plaza's records stop with its columns**: the entry's captured block changes and the
//!   block-entity updates (field 3, list 4) of generated origins are left out, since they would
//!   write captured cells into generated ground. The file's columns outside the plaza are left
//!   out, counted.
//!
//! A generated column has no owner in either variant and one blob for both (opening changes none
//! of its cells); edits and placed objects are baked into it as into any column. Startup and
//! `troved check-config` print what the cut kept ([`trove_world::PlazaSummary`]).
//!
//! # Captured columns past the entry
//!
//! With `world.map_columns` (streaming only), [`CapturedColumns`] reads every column a capture's
//! map-data connection received while the player walked the hub (`trovecap map-columns`, format
//! [`MAP_COLUMNS_FORMAT`]) into the model. With generated ground they bring the plaza's columns
//! past the entry's (above). With `world.map_beyond: captured`, `HubModel::add_captured` adds them
//! all:
//!
//! - the entry's own columns stay as they are; a captured column at one of their origins is left
//!   out (counted);
//! - streaming sends the captured column where the file has one for an origin, its overrides in
//!   its cells and its owner as captured (when the file keeps it), and the flat column only where
//!   it has none;
//! - trove-world's terrain and the cells refused edits put back take its cells there;
//! - the flat column's layers stay those of the entry's edge, the hub's ground level.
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
//! Every column goes out in one of two variants, which the hub's switch picks (the world row
//! trove-world keeps in force, [`trove_world::Registry::set_protection`]; `trovectl world
//! protection`, `!protection`):
//!
//! - **protected**: the column as captured, its fields 4 and 5 included;
//! - **open** ([`trove_world::open_cell`]): every terrain cell's bit 30 cleared and kind 23 turned
//!   into kind 24, the player colour block (hardness 200, its colour in the same data bits 0 to
//!   23); field 4 dropped and field 5 set, so that the client sets the column's owner to 0, a
//!   column it holds already included.
//!
//! A plot's lot is one column (`trove_world::cornerstone`). The captured lots lose their owner,
//! the captured plot's id (`HubModel::clear_lots`): a plot of the entry's, or of the file's past it
//! ([`CapturedColumns::plots`]), gives its column troved's id instead
//! (`trove_world::Instance::column`), and a lot whose plot neither holds stays plain hub terrain.
//! Every such lot is served empty, the cornerstone base under its floor and air over it, as the
//! goldens' free lots are (the owner's decision of 2026-10-31, and of 2026-11-01 for the base,
//! which held other players' builds under the floor).
//!
//! The flat column and the generated ground have no owner either way; the flat column's open
//! variant opens its cells the same way. The entry's captured block changes
//! (`MAPDATA_BLOCK_CHANGE`; the hub capture's entry has 5) go out as captured, opened the same way
//! in the open variant ([`open_overrides`]), those in generated ground left out. trove-world's
//! terrain keeps only which cells hold a block, which both variants share.
//!
//! # The flat column
//!
//! With `world.map_beyond: captured`, [`trove_world::ColumnSet::from_entry`] makes it; every part
//! of it is copied from the captured columns rather than invented
//! (docs/research/s9-map-columns.md). The generated ground's chunks copy their fixed parts and
//! header by the same rules:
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
//! # The older path
//!
//! Until owner check O7 shows the model on the real client (docs/refactor.md, decision 2), the
//! path it replaced stays compiled but unused: `HubColumns` keeps every column as two captured
//! `WORLD_MAP_DATA` variants ([`open_column`]) and builds the flat column itself. It goes, with
//! trove-world's [`trove_world::BaseColumn`], once O7 has passed.
//!
//! Nothing read from the entry is logged or kept on disk: [`ColumnsSummary`] holds counts, sizes
//! and heights only, [`CapturedColumnsSummary`] counts, sizes and the bounds of the column
//! origins, [`ProtectionSummary`] counts.

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bytes::Bytes;
use serde::Deserialize;
use tracing::{trace, warn};
use trove_codec::generated::exe_103_457 as wire;
use trove_codec::typed::Message;
use trove_codec::{ParseLimits, RawMessage};
use trove_content::kiwi::{self, Cell, ChunkCells, KiwiChunk, KiwiColumn};
use trove_world::{
    BaseColumn, BlockCatalog, COLUMN_EDGE, ColumnData, ColumnOverride, ColumnSet, ColumnTerrain,
    EncodedColumn, GenSettings, PlazaSummary, WorldError, column_origin, provisional,
};
pub use trove_world::{HARD_PLAZA_KIND, OPEN_PLAZA_KIND, PROTECTED_CELL_BIT, open_cell};

use crate::protocol;
use crate::world::content::{CapturedPlot, captured_plot, decode_base64, json_problem, parse_line};

/// How far around a player map streaming sends columns: trove-world's, which decides what streams
/// (docs/refactor.md step 5.3), the official circle of 12 columns.
pub use trove_world::stream::STREAM_RADIUS;

/// What map streaming does (`world.map_stream`, `world.map_stream_radius`): trove-world's settings
/// of the hub's streaming ([`trove_world::InstanceConfig::stream`]).
pub use trove_world::StreamSettings as MapStreamSettings;

/// The smallest and largest streaming radius the configuration takes, in blocks; ours.
pub const STREAM_RADIUS_RANGE: std::ops::RangeInclusive<u32> = 16..=512;

/// Columns sent to one player per movement tick, at most; ours (the official server sent 1 to 25
/// per frame, OBSERVED). The real client ticks at about 5 Hz, so a fresh ring of about 600 columns
/// fills in under 8 s. The world host gives it as the budget of trove-world's decisions
/// ([`trove_world::Registry::columns_due`]).
pub const COLUMNS_PER_FRAME: usize = 16;

/// How map streaming paces the columns past a player's entry (the world host's `send_streamed`):
/// none for `hold` after the player joins, then at most `batch` columns once every `period`, each
/// still in a frame of its own unless the map-data outbox is past half.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamPacing {
    /// How long after the join no column streams.
    pub hold: std::time::Duration,
    /// How long after one streamed batch the next may go.
    pub period: std::time::Duration,
    /// Most columns in one batch.
    pub batch: usize,
}

impl StreamPacing {
    /// The official server's (OBSERVED, the capture of 2026-10-26, its five world entries, the
    /// hub's and the adventure worlds' alike): its first streamed column 6.1 to 6.7 s after the
    /// client's `WORLD_READY`, then a frame of columns about every 0.53 s, most of them 12 to 25
    /// columns, at most 53.
    pub const OFFICIAL: Self = Self {
        hold: std::time::Duration::from_secs(6),
        period: std::time::Duration::from_millis(530),
        batch: 25,
    };

    /// At once and with every movement tick, [`COLUMNS_PER_FRAME`] a tick: troved's own tests.
    pub const IMMEDIATE: Self = Self {
        hold: std::time::Duration::ZERO,
        period: std::time::Duration::ZERO,
        batch: COLUMNS_PER_FRAME,
    };
}

impl Default for StreamPacing {
    fn default() -> Self {
        Self::OFFICIAL
    }
}

/// The hub's bounds while streaming is on, inclusive: wide enough to walk out; ours.
pub const HUB_STREAM_BOUNDS: ([i32; 3], [i32; 3]) = ([-4096, 0, -4096], [4095, 255, 4095]);

/// An adventure world's bounds, inclusive: its land within some 1,200 blocks of the spawn
/// (trove-world's recipes, an edge ring of 9 hexes of 128 blocks) and the sea well past it; ours.
pub const ADVENTURE_STREAM_BOUNDS: ([i32; 3], [i32; 3]) = HUB_STREAM_BOUNDS;

/// How many map columns along each axis an adventure world's entry sends around its spawn: 8 by
/// 8, the 64 columns of the official adventure worlds' first map data (OBSERVED, the capture of
/// 2026-10-26).
pub const ADVENTURE_ENTRY_EDGE: i32 = 8;

/// The origins of the columns an adventure world's entry sends, for its spawn at the block
/// column `spawn`: [`ADVENTURE_ENTRY_EDGE`] by [`ADVENTURE_ENTRY_EDGE`] around the spawn's
/// column, nearest first by their centres' distance from the spawn's centre (ties in x, then z
/// order), the order the manifest lists them in.
#[must_use]
pub fn adventure_entry(spawn: [i32; 2]) -> Vec<[i32; 2]> {
    let [cx, cz] = trove_world::column_origin(spawn[0], spawn[1]);
    let half = ADVENTURE_ENTRY_EDGE / 2;
    let mut origins: Vec<[i32; 2]> = (-half..half)
        .flat_map(|dx| (-half..half).map(move |dz| [cx + 16 * dx, cz + 16 * dz]))
        .collect();
    // In half blocks, so that the centres' distance stays whole.
    let distance = |origin: &[i32; 2]| {
        let (dx, dz) = (
            2 * i64::from(origin[0] + 8) - (2 * i64::from(spawn[0]) + 1),
            2 * i64::from(origin[1] + 8) - (2 * i64::from(spawn[1]) + 1),
        );
        dx * dx + dz * dz
    };
    origins.sort_by_key(|origin| (distance(origin), *origin));
    origins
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
    /// The hub's terrain cannot be made from the columns, or a column does not encode.
    #[error("the hub's terrain cannot be made from its map columns: {0}")]
    Terrain(String),
}

impl From<ColumnsError> for WorldError {
    fn from(error: ColumnsError) -> Self {
        WorldError::InvalidContent(error.to_string())
    }
}

/// What lies past the hub's plaza (`world.map_beyond` and `world.map_seed`; module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapBeyond {
    /// The plaza's columns as captured and the ground behind it generated with these settings
    /// (`generated`, the default; docs/worldgen.md).
    Generated(GenSettings),
    /// The entry's columns, the captured ones of `world.map_columns` past them and the flat column
    /// beyond, as before world generation (`captured`).
    Captured,
}

impl Default for MapBeyond {
    fn default() -> Self {
        Self::Generated(GenSettings::default())
    }
}

impl MapBeyond {
    /// Whether the ground past the plaza is generated.
    #[must_use]
    pub fn is_generated(&self) -> bool {
        matches!(self, Self::Generated(_))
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
    /// Entries of the entry's columns' field 3 the model cannot take, left out
    /// (`OverrideCounts::left_out`; none observed).
    pub overrides_left_out: usize,
    /// With generated ground ([`MapBeyond::Generated`]): what the plaza cut kept and generated.
    pub plaza: Option<PlazaSummary>,
    /// With generated ground: the block-entity updates (field 3, list 4) of the entry's columns
    /// generated over and of the file's columns left out, which no column sends any more.
    pub block_entities_left_out: usize,
}

impl fmt::Display for ColumnsSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(plaza) = &self.plaza {
            write!(f, "{plaza}")?;
            if self.block_entities_left_out > 0 {
                write!(
                    f,
                    "; {} block-entity updates in generated ground left out",
                    self.block_entities_left_out
                )?;
            }
            if self.overrides_left_out > 0 {
                write!(
                    f,
                    "; {} override entries the model cannot take left out",
                    self.overrides_left_out
                )?;
            }
            return Ok(());
        }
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
        if self.overrides_left_out > 0 {
            write!(
                f,
                "; {} override entries the model cannot take left out",
                self.overrides_left_out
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
    /// Cells whose data word has wire bit 30: the base cells for the older path, the model's
    /// cells (the field-3 overrides applied) for the model.
    pub protected_cells: usize,
    /// Cells of kind 23, counted as [`ProtectionSummary::protected_cells`] are.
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

/// The owner of the hub's centre's columns (OBSERVED: 49 of the 62 columns of the 2026-10-21 hub
/// capture's entry). Every other owner of the goldens names one column, a lot's, its plot's id
/// (OBSERVED, every plot of the goldens).
pub(crate) const CENTRE_OWNER: u64 = 1;

/// `WORLD_MAP_DATA` field 4: the column's owner, an entity id (FACT,
/// docs/research/protocol-map/mining.md section 2.3).
pub(crate) const OWNER_FIELD: u32 = 4;

/// `WORLD_MAP_DATA` field 5: the client sets the column's owner to field 4, 0 without it (FACT,
/// mining.md section 2.3).
pub(crate) const SET_OWNER_FIELD: u32 = 5;

/// [`HARD_PLAZA_KIND`] as the open variant holds it ([`open_cell`]).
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

/// What a column's field 3 holds that the model takes or leaves out ([`column_overrides`]), by
/// counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct OverrideCounts {
    /// Cells the model takes.
    pub(crate) cells: usize,
    /// Of those, cells with bit 30 or of kind 23.
    pub(crate) protected: usize,
    /// Cells outside their chunk (a y above 15 in the index), left out.
    pub(crate) outside: usize,
    /// Override structs whose lists 0 to 3 differ in length, left out whole.
    pub(crate) misaligned: usize,
    /// Block-entity updates (list 4), which the model does not hold: they go out as captured, in
    /// field 3 ([`block_entity_overrides`]).
    pub(crate) block_entities: usize,
}

impl OverrideCounts {
    /// What the model leaves out (none observed in the hub capture of 2026-10-21's 993 columns).
    pub(crate) fn left_out(&self) -> usize {
        self.outside + self.misaligned
    }
}

/// The block-entity updates of captured columns by origin: per column, field 3's structs with
/// list 4 alone ([`block_entity_overrides`]), which every `WORLD_MAP_DATA` of that column carries
/// ([`protocol::encoded_column_with`]).
pub(crate) type BlockEntities = HashMap<(i32, i32), Arc<[wire::MapdataChunkOverrides]>>;

/// The block-entity updates of `data`'s field 3: its structs in their order, each with list 4
/// (and any field the schema does not name) as captured and lists 0 to 3 left out, whose cells
/// the model holds; `None` when no struct has an update. The client applies them after the
/// cells (FACT, docs/research/protocol-map/world.md section 2.2). OBSERVED in the hub capture of
/// 2026-10-21: 1 update in the entry's 62 columns, 891 in the 931 columns streamed past them;
/// docs/research/s9-map-columns.md section 6 saw none in S1, whose redaction dropped many map-data
/// payloads.
pub(crate) fn block_entity_overrides(
    data: &wire::WorldMapData,
) -> Option<Arc<[wire::MapdataChunkOverrides]>> {
    let structs = data.overrides.as_ref()?;
    if structs
        .iter()
        .all(|overrides| overrides.unknown_4.as_ref().is_none_or(Vec::is_empty))
    {
        return None;
    }
    Some(
        structs
            .iter()
            .map(|overrides| wire::MapdataChunkOverrides {
                cells: None,
                kinds: None,
                data_high: None,
                light: None,
                unknown_4: overrides.unknown_4.clone(),
                unknown_fields: overrides.unknown_fields.clone(),
            })
            .collect(),
    )
}

/// The cells `data`'s field 3 sets, for the model ([`ColumnOverride`]), and what it leaves out.
/// FACT (docs/research/protocol-map/world.md section 2.2): for the chunk of each struct's place,
/// list 0 holds the cell's index, list 1 its kind (low 16 bits), list 2 its data word and list 3
/// its light (low 16 bits); list 4 updates block entities.
pub(crate) fn column_overrides(data: &wire::WorldMapData) -> (Vec<ColumnOverride>, OverrideCounts) {
    let mut counts = OverrideCounts::default();
    let mut cells = Vec::new();
    for (chunk, overrides) in data.overrides.iter().flatten().enumerate() {
        counts.block_entities += overrides.unknown_4.as_ref().map_or(0, Vec::len);
        let list = |list: &Option<Vec<u32>>| list.clone().unwrap_or_default();
        let (index, kind, word, light) = (
            list(&overrides.cells),
            list(&overrides.kinds),
            list(&overrides.data_high),
            list(&overrides.light),
        );
        if [kind.len(), word.len(), light.len()] != [index.len(); 3] {
            counts.misaligned += 1;
            continue;
        }
        for (j, &at) in index.iter().enumerate() {
            let Some(at) = u16::try_from(at)
                .ok()
                .filter(|&at| usize::from(at) < kiwi::CHUNK_CELLS && chunk < kiwi::COLUMN_CHUNKS)
            else {
                counts.outside += 1;
                continue;
            };
            let cell = Cell {
                // The low 16 bits, as the client takes them.
                kind: (kind[j] & 0xFFFF) as u16,
                data: word[j],
                light: (light[j] & 0xFFFF) as u16,
            };
            counts.cells += 1;
            if cell.kind == HARD_PLAZA_KIND || cell.data & PROTECTED_CELL_BIT != 0 {
                counts.protected += 1;
            }
            cells.push(ColumnOverride {
                chunk,
                index: at,
                cell,
            });
        }
    }
    (cells, counts)
}

/// The column of the `WORLD_MAP_DATA` `message` (`data` its typed view) at `origin` as the model
/// holds it (module docs), what of the official protection it carries, and what of its field 3
/// the model took. Errors hold kiwi's reasons, no values.
fn model_column(
    message: &RawMessage,
    data: &wire::WorldMapData,
    origin: [i32; 2],
) -> Result<(ColumnData, ProtectionSummary, OverrideCounts), String> {
    let inflated = kiwi::inflate_column(&data.column).map_err(|error| error.to_string())?;
    let kiwi = KiwiColumn::decode(&inflated).map_err(|error| error.to_string())?;
    let (overrides, counts) = column_overrides(data);
    let owner = message
        .field(OWNER_FIELD)
        .and_then(|field| field.value.as_int())
        .and_then(|owner| u64::try_from(owner).ok());
    let apply_owner = message
        .field(SET_OWNER_FIELD)
        .and_then(|field| field.value.as_int())
        == Some(1);
    let column = ColumnData::from_kiwi(origin, &kiwi, &overrides, owner, apply_owner)
        .map_err(|error| error.to_string())?;
    let (owned, has_owner) = owner_of(message);
    let protection = ProtectionSummary {
        owned_columns: usize::from(owned),
        unapplied_owners: usize::from(has_owner && !owned),
        protected_cells: column.count_cells(|cell| cell.data & PROTECTED_CELL_BIT != 0),
        hard_cells: column.count_cells(|cell| cell.kind == HARD_PLAZA_KIND),
        override_cells: counts.protected,
    };
    Ok((column, protection, counts))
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
/// `MAPDATA_BLOCK_CHANGE` of the entry's map data; returns how many it changed.
pub fn open_overrides(overrides: &mut wire::MapdataChunkOverrides) -> usize {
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

/// One column as troved sent it on the older path, in both variants (module docs).
#[derive(Clone)]
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the older path, kept compiled until owner check O7 (docs/refactor.md decision 2)"
    )
)]
struct Variants {
    /// As captured, its owner included.
    protected: RawMessage,
    /// [`open_column`]'s.
    open: RawMessage,
}

#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the older path, kept compiled until owner check O7 (docs/refactor.md decision 2)"
    )
)]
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
/// (its farthest columns lay 320 to 351 blocks from the entry, s9 section 8). Each costs its cells
/// in the model, packed (some tens of KiB), and its encoded blobs, which
/// [`trove_world::ENCODED_COLUMNS_BYTES`] bounds.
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
    /// Entries of the columns' field 3 the model cannot take, left out
    /// (`OverrideCounts::left_out`; none observed).
    pub overrides_left_out: usize,
    /// The plots the file holds ([`CapturedColumns::plots`]).
    pub plots: usize,
    /// Plot spawns left out: standing elsewhere than their lot's edge, or on a lot an earlier one
    /// took.
    pub plots_left_out: usize,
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
        )?;
        if self.overrides_left_out > 0 {
            write!(
                f,
                "; {} override entries the model cannot take left out",
                self.overrides_left_out
            )?;
        }
        write!(f, "; {} plots", self.plots)?;
        if self.plots_left_out > 0 {
            write!(f, " ({} left out)", self.plots_left_out)?;
        }
        Ok(())
    }
}

/// One captured column.
struct CapturedColumn {
    origin: (i32, i32),
    /// The `WORLD_MAP_DATA` as the file holds it, its owner included when the file keeps it.
    message: RawMessage,
    /// The column as the model holds it (module docs).
    data: Arc<ColumnData>,
    /// What of the official protection it carries.
    protection: ProtectionSummary,
    /// What of its field 3 the model left out.
    overrides_left_out: usize,
    /// Its block-entity updates, sent with it ([`block_entity_overrides`]).
    block_entities: Option<Arc<[wire::MapdataChunkOverrides]>>,
}

/// The columns of a `troveps-map-columns/1` file (module docs), checked: every one decodes. With
/// them the plots the file holds, spawned past the entry.
pub struct CapturedColumns {
    /// By origin, as the file lists them.
    columns: Vec<CapturedColumn>,
    plots: Vec<CapturedPlot>,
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
struct PlotLine {
    bytes: String,
}

#[derive(Deserialize)]
struct ColumnsEndLine {
    columns: usize,
    #[serde(default)]
    plots: Option<usize>,
}

/// A column line read and checked, its column not yet decoded.
struct ReadColumn {
    line: usize,
    origin: (i32, i32),
    message: RawMessage,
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
    /// and decode into the model, or a plot line's message is not base64 of a plot's
    /// `WORLD_SPAWN_ENTITY`. The reason names the line. Field 4, the column's owner, is kept
    /// where the file has it (older files do not). A plot that stands elsewhere than its lot's
    /// edge, or on a lot an earlier one took, is left out and logged.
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
        let (mut plots, mut plot_lines, mut plots_left_out) = (Vec::<CapturedPlot>::new(), 0, 0);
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
                "plot" => {
                    let record: PlotLine =
                        parse_line(&line, "plot").map_err(|e| bad(format!("line {n}: {e}")))?;
                    plot_lines += 1;
                    match read_plot(&record).map_err(|e| bad(format!("line {n}: {e}")))? {
                        Ok(plot) if plots.iter().all(|p| p.spec.origin != plot.spec.origin) => {
                            plots.push(plot);
                        }
                        Ok(_) => {
                            plots_left_out += 1;
                            warn!(line = n, "a captured plot on a lot an earlier one took");
                        }
                        Err(reason) => {
                            plots_left_out += 1;
                            warn!(line = n, reason, "a captured plot is left out");
                        }
                    }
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
                    if end.plots.is_some_and(|counted| counted != plot_lines) {
                        return Err(bad(format!(
                            "the end record counts {:?} plots, the file holds {plot_lines}",
                            end.plots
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
            overrides_left_out: columns.iter().map(|c| c.overrides_left_out).sum(),
            plots: plots.len(),
            plots_left_out,
        };
        Ok(Self {
            columns,
            plots,
            summary,
        })
    }

    /// The plots the file holds, spawned past the entry, which troved spawns itself
    /// ([`HubEntry::with_plots`](crate::HubEntry::with_plots)).
    #[must_use]
    pub fn plots(&self) -> &[CapturedPlot] {
        &self.plots
    }

    /// The captured `WORLD_MAP_DATA` of the column at `origin`, as the file holds it, if the file
    /// has one.
    pub(crate) fn message_at(&self, origin: (i32, i32)) -> Option<&RawMessage> {
        self.columns
            .iter()
            .find(|c| c.origin == origin)
            .map(|c| &c.message)
    }

    /// What the file holds, by counts and bounds.
    #[must_use]
    pub fn summary(&self) -> CapturedColumnsSummary {
        self.summary
    }
}

/// The plot a plot line's spawn brings ([`captured_plot`]), or why it is left out.
fn read_plot(record: &PlotLine) -> Result<Result<CapturedPlot, &'static str>, String> {
    let bytes = decode_base64(&record.bytes).ok_or("the plot's bytes are not base64")?;
    let message = RawMessage::parse_hinted(Bytes::from(bytes), &wire::HINTS)
        .map_err(|anomaly| format!("the message does not parse ({anomaly})"))?;
    let spawn = wire::WorldSpawnEntity::from_raw(&message)
        .map_err(|_| "the message is not a WORLD_SPAWN_ENTITY troved reads".to_owned())?;
    captured_plot(&spawn).ok_or_else(|| "the spawn is no plot's".to_owned())
}

/// A column line's message, checked up to its column (which [`decode_all`] decodes).
fn read_column(line: usize, record: ColumnLine) -> Result<ReadColumn, String> {
    let bytes = decode_base64(&record.bytes).ok_or("the column's bytes are not base64")?;
    let message =
        RawMessage::parse_hinted_with(Bytes::from(bytes.clone()), &wire::HINTS, COLUMN_LIMITS)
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
    })
}

/// Decodes every column into the model, on as many threads as the host offers (up to 8); the
/// error of the earliest line that fails.
fn decode_all(read: Vec<ReadColumn>) -> Result<Vec<CapturedColumn>, (usize, String)> {
    let decode = |column: ReadColumn| -> Result<CapturedColumn, (usize, String)> {
        let fail = |reason: String| (column.line, format!("the column does not decode: {reason}"));
        let data = typed_column(&column.message).map_err(fail)?;
        let (model, protection, counts) =
            model_column(&column.message, &data, [column.origin.0, column.origin.1])
                .map_err(fail)?;
        Ok(CapturedColumn {
            origin: column.origin,
            block_entities: block_entity_overrides(&data),
            message: column.message,
            data: Arc::new(model),
            protection,
            overrides_left_out: counts.left_out(),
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

/// The hub's map columns as trove-world's model (module docs): the entry's, the captured ones past
/// them and the flat column beyond, read once at startup.
pub(crate) struct HubModel {
    set: ColumnSet,
    /// The block-entity updates of the entry's and the captured columns, which the model does
    /// not hold ([`block_entity_overrides`]).
    block_entities: BlockEntities,
    summary: ColumnsSummary,
    protection: ProtectionSummary,
}

impl fmt::Debug for HubModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HubModel")
            .field("summary", &self.summary)
            .finish_non_exhaustive()
    }
}

/// One entry column read into the model ([`decode_entry`]): the column, what of the official
/// protection it carries, the entries of its field 3 the model left out, its block-entity
/// updates.
type Decoded = (
    ColumnData,
    ProtectionSummary,
    usize,
    Option<Arc<[wire::MapdataChunkOverrides]>>,
);

/// The entry's columns (`WORLD_MAP_DATA` messages) read into the model by origin; when the entry
/// sends a column twice, the later one counts, as for the client.
fn decode_entry(columns: &[RawMessage]) -> Result<HashMap<(i32, i32), Decoded>, ColumnsError> {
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
        let (column, protection, counts) = model_column(message, &data, [x, z]).map_err(bad)?;
        let updates = block_entity_overrides(&data);
        decoded.insert((x, z), (column, protection, counts.left_out(), updates));
    }
    if decoded.is_empty() {
        return Err(ColumnsError::NoColumns);
    }
    Ok(decoded)
}

/// How many block-entity updates (field 3, list 4) `updates` hold.
fn updates_in(updates: Option<&Arc<[wire::MapdataChunkOverrides]>>) -> usize {
    updates
        .iter()
        .flat_map(|structs| structs.iter())
        .map(|overrides| overrides.unknown_4.as_ref().map_or(0, Vec::len))
        .sum()
}

impl HubModel {
    /// Reads the entry's columns (`WORLD_MAP_DATA` messages) into the model, with the flat column
    /// beyond them (module docs): `world.map_beyond: captured`. When the entry sends a column
    /// twice, the later one counts, as for the client.
    pub(crate) fn from_entry(columns: &[RawMessage]) -> Result<Self, ColumnsError> {
        let decoded = decode_entry(columns)?;
        let mut protection = ProtectionSummary::default();
        let mut overrides_left_out = 0;
        let mut block_entities = BlockEntities::new();
        let mut entry = Vec::with_capacity(decoded.len());
        for (origin, (column, opened, left_out, updates)) in decoded {
            protection.add(opened);
            overrides_left_out += left_out;
            if let Some(updates) = updates {
                block_entities.insert(origin, updates);
            }
            entry.push(column);
        }
        let set = ColumnSet::from_entry(entry)
            .map_err(|error| ColumnsError::Encode(error.to_string()))?;
        let flat = set.flat();
        let flat_bytes = set
            .beyond()
            .flat()
            .map(|flat| flat.encode(false, &[]))
            .transpose()
            .map_err(|error| ColumnsError::Encode(error.to_string()))?
            .map_or(0, |blob| blob.len());
        let summary = ColumnsSummary {
            entry_columns: set.entry_origins().len(),
            edge_columns: flat.edge_columns,
            profile_count: flat.profile_count,
            profile_of: flat.profile_of,
            flat_top: flat.top,
            flat_full_chunks: flat.full_chunks,
            flat_bytes,
            captured_columns: 0,
            captured_at_entry: 0,
            overrides_left_out,
            plaza: None,
            block_entities_left_out: 0,
        };
        Ok(Self {
            set,
            block_entities,
            summary,
            protection,
        })
    }

    /// Reads the entry's columns (`WORLD_MAP_DATA` messages) and the captured ones of `captured`
    /// into the model of the hub's plaza and the ground generated with `settings` behind it
    /// (module docs, "The ground behind the plaza"): `world.map_beyond: generated`. `stubs` are
    /// the origins the entry sends without a column ([`super::content::HubEntry::map_stubs`]),
    /// generated. When the entry sends a column twice, the later one counts, as for the client.
    /// The block-entity updates of the columns generated over are left out, counted.
    pub(crate) fn with_plaza(
        columns: &[RawMessage],
        stubs: &[[i32; 2]],
        captured: Option<&CapturedColumns>,
        settings: GenSettings,
    ) -> Result<Self, ColumnsError> {
        let decoded = decode_entry(columns)?;
        let mut entry = Vec::with_capacity(decoded.len());
        let mut parts = Vec::with_capacity(decoded.len());
        for ((x, z), (column, protection, left_out, updates)) in decoded {
            entry.push(column);
            parts.push(([x, z], protection, left_out, updates));
        }
        let file: Vec<&CapturedColumn> = captured
            .map(|captured| captured.columns.iter().collect())
            .unwrap_or_default();
        let set = ColumnSet::with_plaza(
            entry,
            stubs.iter().copied(),
            file.iter().map(|column| Arc::clone(&column.data)),
            provisional::HUB_SPAWN_COLUMN,
            settings,
        )
        .map_err(|error| ColumnsError::Terrain(error.to_string()))?;
        let mut protection = ProtectionSummary::default();
        let mut block_entities = BlockEntities::new();
        let (mut overrides_left_out, mut block_entities_left_out) = (0, 0);
        for (origin, opened, left_out, updates) in parts {
            overrides_left_out += left_out;
            if set.column(origin).is_some() {
                protection.add(opened);
                if let Some(updates) = updates {
                    block_entities.insert((origin[0], origin[1]), updates);
                }
            } else {
                block_entities_left_out += updates_in(updates.as_ref());
            }
        }
        for column in file {
            let origin = [column.origin.0, column.origin.1];
            match set.column(origin) {
                // The file's own column, kept in the plaza.
                Some(kept) if Arc::ptr_eq(kept, &column.data) => {
                    protection.add(column.protection);
                    if let Some(updates) = &column.block_entities {
                        block_entities.insert(column.origin, Arc::clone(updates));
                    }
                }
                // The entry's column at its origin, which counts.
                Some(_) => {}
                None if set.entry_origins().binary_search(&origin).is_ok() => {}
                None => block_entities_left_out += updates_in(column.block_entities.as_ref()),
            }
        }
        let flat = set.flat();
        let plaza = set.plaza().copied().unwrap_or_default();
        let summary = ColumnsSummary {
            entry_columns: plaza.entry_columns,
            edge_columns: flat.edge_columns,
            profile_count: flat.profile_count,
            profile_of: flat.profile_of,
            flat_top: flat.top,
            flat_full_chunks: flat.full_chunks,
            flat_bytes: 0,
            captured_columns: plaza.file_kept,
            captured_at_entry: plaza.file_at_entry,
            overrides_left_out,
            plaza: Some(plaza),
            block_entities_left_out,
        };
        Ok(Self {
            set,
            block_entities,
            summary,
            protection,
        })
    }

    /// Adds the captured columns past the entry's (module docs): streamed instead of the flat
    /// column, and in the terrain. A captured column at an origin of the entry's is left out, and
    /// counted in the summary.
    pub(crate) fn add_captured(&mut self, columns: &CapturedColumns) {
        for column in &columns.columns {
            if self
                .set
                .column([column.origin.0, column.origin.1])
                .is_some()
            {
                self.summary.captured_at_entry += 1;
                continue;
            }
            self.set.add_captured([Arc::clone(&column.data)]);
            if let Some(updates) = &column.block_entities {
                self.block_entities
                    .insert(column.origin, Arc::clone(updates));
            }
            self.protection.add(column.protection);
            self.summary.captured_columns += 1;
        }
    }

    /// What the columns hold, by counts.
    pub(crate) fn summary(&self) -> ColumnsSummary {
        self.summary
    }

    /// What of the official protection the columns carry, over the entry's and the captured
    /// columns.
    pub(crate) fn protection(&self) -> ProtectionSummary {
        self.protection
    }

    /// The block-entity updates the columns carry, by origin, for the messages troved sends of
    /// them (module docs).
    pub(crate) fn block_entities(&self) -> BlockEntities {
        self.block_entities.clone()
    }

    /// Clears the captured lots (module docs): every owner but the centre's
    /// ([`CENTRE_OWNER`]) goes, and the lot of each of the entry's `plots` is an empty lot, its
    /// base under the floor and air over it, without its block-entity updates. Returns how many
    /// columns lost their owner.
    pub(crate) fn clear_lots(&mut self, plots: &[CapturedPlot]) -> usize {
        let lots: Vec<([i32; 2], i32)> = plots
            .iter()
            .map(|plot| (plot.spec.origin, plot.spec.floor))
            .collect();
        for ([x, z], _) in &lots {
            self.block_entities.remove(&(*x, *z));
        }
        self.set.clear_lots(CENTRE_OWNER, &lots)
    }

    /// The hub's terrain for trove-world: the model, the spawn on the hub's spawn column
    /// ([`provisional::HUB_SPAWN_COLUMN`]).
    pub(crate) fn terrain(self, blocks: &BlockCatalog) -> Result<ColumnTerrain, WorldError> {
        ColumnTerrain::from_set(self.set, blocks, provisional::HUB_SPAWN_COLUMN)
    }
}

/// Encodes every column of `terrain` in both variants, the flat column included, without edits,
/// as the map-data connections and the world host ask for them (module docs), on as many threads
/// as the host offers (up to 8); the terrain keeps them. With generated ground it also encodes,
/// once each since both variants share their blob, the entry's generated origins and every
/// generated origin within `radius` blocks of the spawn's column (the streaming radius; about 525
/// columns at 192). Returns how many it encoded.
pub(crate) fn warm(terrain: &ColumnTerrain, radius: Option<u32>) -> Result<usize, ColumnsError> {
    let Some(set) = terrain.set() else {
        return Ok(0);
    };
    let mut origins: Vec<[i32; 2]> = set.columns().map(|column| column.origin()).collect();
    origins.sort_unstable();
    let mut ground: BTreeSet<[i32; 2]> = BTreeSet::new();
    if set.generator().is_some() {
        ground.extend(
            set.entry_origins()
                .iter()
                .copied()
                .filter(|&origin| set.generates(origin)),
        );
        let [sx, sz] = provisional::HUB_SPAWN_COLUMN;
        let [ox, oz] = column_origin(sx, sz);
        for [dx, dz] in radius
            .map(trove_world::stream::stream_offsets)
            .unwrap_or_default()
        {
            let origin = [
                ox.saturating_add(dx.saturating_mul(COLUMN_EDGE)),
                oz.saturating_add(dz.saturating_mul(COLUMN_EDGE)),
            ];
            if set.generates(origin) {
                ground.insert(origin);
            }
        }
    } else {
        // Any origin without a column of its own stands for the flat column, which is the same
        // at every one.
        let flat = [0, i32::MIN];
        if set.column(flat).is_none() {
            origins.push(flat);
        }
    }
    let jobs: Vec<([i32; 2], bool)> = origins
        .iter()
        .flat_map(|&origin| [(origin, false), (origin, true)])
        .chain(ground.into_iter().map(|origin| (origin, false)))
        .collect();
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .clamp(1, 8);
    let per_thread = jobs.len().div_ceil(threads).max(1);
    let results: Vec<Result<usize, String>> = std::thread::scope(|scope| {
        let handles: Vec<_> = jobs
            .chunks(per_thread)
            .map(|part| {
                scope.spawn(move || {
                    for &(origin, open) in part {
                        terrain
                            .encode_column(origin, open, &[])
                            .map_err(|error| error.to_string())?;
                    }
                    Ok(part.len())
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|_| Err("an encoding thread panicked".to_owned()))
            })
            .collect()
    });
    let mut encoded = 0;
    for result in results {
        encoded += result.map_err(ColumnsError::Terrain)?;
    }
    Ok(encoded)
}

/// The hub's columns for streaming on the older path (module docs).
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the older path, kept compiled until owner check O7 (docs/refactor.md decision 2)"
    )
)]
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
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the older path, kept compiled until owner check O7 (docs/refactor.md decision 2)"
    )
)]
type CellColumn = Vec<Option<Cell>>;

#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the older path, kept compiled until owner check O7 (docs/refactor.md decision 2)"
    )
)]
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
            overrides_left_out: 0,
            plaza: None,
            block_entities_left_out: 0,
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
            // Every captured column decoded once at load, so none fails here in practice.
            let Some(kiwi) = typed_column(&column.message)
                .ok()
                .and_then(|data| kiwi::inflate_column(&data.column).ok())
                .and_then(|inflated| KiwiColumn::decode(&inflated).ok())
            else {
                continue;
            };
            let (Ok((open, protection)), Ok(base)) = (
                open_column(&column.message, &kiwi),
                BaseColumn::from_kiwi([column.origin.0, column.origin.1], &kiwi),
            ) else {
                continue;
            };
            self.captured.insert(
                column.origin,
                Variants {
                    protected: column.message.clone(),
                    open,
                },
            );
            self.base.push(base);
            self.protection.add(protection);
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

/// The block-entity updates every message of the column at `origin` carries, if it has any
/// ([`block_entity_overrides`]).
pub(crate) fn block_entities_at(
    block_entities: &BlockEntities,
    origin: [i32; 2],
) -> Option<&[wire::MapdataChunkOverrides]> {
    block_entities
        .get(&(origin[0], origin[1]))
        .map(|updates| &updates[..])
}

/// `messages`, the hub entry's map data, in the variant `open` names, the open one when the hub's
/// protection is off (module docs): each of the entry's own `WORLD_MAP_DATA` replaced by its
/// column as `encode` gives it from `terrain`, the hub's model (the hub's own
/// [`trove_world::Instance::entry_column`]: a lot with its plot's id), with its block-entity
/// updates of `block_entities` and without the world's edits, which follow at the join
/// (`crate::world::host::WorldHost::join`); each `MAPDATA_BLOCK_CHANGE` opened in the open variant
/// (the hub capture's entry has 5); every other message as it is. With generated ground (the
/// hub's behind its plaza, an adventure world's, a run's or the lobby's pads) every entry origin
/// goes out from the model, a stub ([`map_stub`]) included, and a block change in
/// generated ground is left out (module docs, "The ground behind the plaza"); otherwise an origin
/// the model lacks goes out as captured. A column that does not encode (none does at startup,
/// `warm`) goes out as captured. The world host makes it for the map-data connections
/// (`crate::world::host::WorldHost::entry_map_data`).
pub(crate) fn entry_map_data(
    terrain: &ColumnTerrain,
    encode: impl Fn([i32; 2]) -> Option<Result<EncodedColumn, WorldError>>,
    block_entities: &BlockEntities,
    open: bool,
    messages: Vec<RawMessage>,
) -> Vec<RawMessage> {
    // The hub's ground behind its plaza, an adventure world's, or a run's or the Shadow Tower
    // lobby's rooms on their pads: every origin beyond the set's own columns the model's.
    let generated = terrain.set().is_some_and(|set| set.beyond().is_generated());
    let mut sent = Vec::with_capacity(messages.len());
    let mut left_out = 0usize;
    for mut message in messages {
        if message.type_id == wire::MapdataBlockChange::TYPE_ID {
            let change = wire::MapdataBlockChange::from_raw(&message);
            if generated
                && let Ok(change) = &change
                && !terrain.has_column(column_origin(
                    change.chunk_x.unwrap_or(0),
                    change.chunk_z.unwrap_or(0),
                ))
            {
                left_out += 1;
                continue;
            }
            if open
                && let Ok(mut change) = change
                && open_overrides(&mut change.overrides) > 0
            {
                message = change.to_raw();
            }
            sent.push(message);
            continue;
        }
        let origin = if message.type_id != wire::WorldMapData::TYPE_ID {
            None
        } else if message.field(2).is_some() {
            typed_column(&message)
                .ok()
                .map(|data| [data.x.unwrap_or(0), data.z.unwrap_or(0)])
        } else if generated {
            stub_origin(&message)
        } else {
            None
        };
        if let Some(origin) = origin
            && (generated || terrain.has_column(origin))
        {
            match encode(origin) {
                Some(Ok(column)) => {
                    let updates = block_entities_at(block_entities, origin);
                    message = protocol::encoded_column_with(&column, updates);
                }
                Some(Err(error)) => {
                    warn!(%error, "an entry column does not encode; it goes out as captured");
                }
                None => {}
            }
        }
        sent.push(message);
    }
    if left_out > 0 {
        trace!(
            block_changes = left_out,
            "the entry's captured block changes in generated ground left out"
        );
    }
    sent
}

/// `WORLD_MAP_DATA {0: x, 1: z}` without a column: the stub
/// `crate::world::content::CapturedEntryContent::fill_manifest` adds to the entry's map data for
/// an origin its column manifest lists and no source holds, with generated ground. Fields 0 and 1
/// are always there, 0 too, so that it never reads as the empty `WORLD_MAP_DATA` an entry
/// without columns ends with; [`entry_map_data`] fills it from the model.
pub(crate) fn map_stub(x: i32, z: i32) -> RawMessage {
    let mut message = wire::WorldMapData {
        x: Some(x),
        z: Some(z),
        column: Bytes::new(),
        overrides: None,
        entry_column: None,
        unknown_5: None,
        unknown_fields: Vec::new(),
    }
    .to_raw();
    message.fields.retain(|field| field.num != 2);
    message
}

/// The origin of a stub ([`map_stub`]): a `WORLD_MAP_DATA` without field 2 that has fields 0 and
/// 1.
pub(crate) fn stub_origin(message: &RawMessage) -> Option<[i32; 2]> {
    if message.type_id != wire::WorldMapData::TYPE_ID || message.field(2).is_some() {
        return None;
    }
    let int = |n| {
        message
            .field(n)
            .and_then(|field| field.value.as_int())
            .and_then(|value| i32::try_from(value).ok())
    };
    Some([int(0)?, int(1)?])
}

/// `messages` without the stubs ([`map_stub`]) that nothing filled: the map-data connection's
/// last step, so that the client never gets a `WORLD_MAP_DATA` without its column. Map data left
/// without a `WORLD_MAP_DATA` ends with an empty one, as an entry without columns does
/// ([`super::content::HubEntry::map_data_messages`]). Returns how many it took out.
pub(crate) fn drop_stubs(messages: &mut Vec<RawMessage>) -> usize {
    let before = messages.len();
    messages.retain(|message| stub_origin(message).is_none());
    let dropped = before - messages.len();
    if dropped > 0
        && !messages
            .iter()
            .any(|message| message.type_id == wire::WorldMapData::TYPE_ID)
    {
        messages.push(RawMessage::empty(wire::WorldMapData::TYPE_ID));
    }
    dropped
}

/// The light of open air: sky light 15 (OBSERVED in most air cells, s9 section 3).
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the older path, kept compiled until owner check O7 (docs/refactor.md decision 2)"
    )
)]
const SKY_LIGHT: u16 = 0x0F;

/// The zlib blob of the flat column `flat`.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the older path, kept compiled until owner check O7 (docs/refactor.md decision 2)"
    )
)]
fn encode_flat(flat: &KiwiColumn) -> Result<Vec<u8>, ColumnsError> {
    let encoded = flat
        .encode()
        .map_err(|error| ColumnsError::Encode(error.to_string()))?;
    kiwi::deflate_column(&encoded).map_err(|error| ColumnsError::Encode(error.to_string()))
}

/// The column a `WORLD_MAP_DATA` carries, decoded; `None` when it does not decode (it did once at
/// startup, so never in practice).
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the older path, kept compiled until owner check O7 (docs/refactor.md decision 2)"
    )
)]
fn decode_column(message: &RawMessage) -> Option<KiwiColumn> {
    let data = wire::WorldMapData::from_raw(message).ok()?;
    let inflated = kiwi::inflate_column(&data.column).ok()?;
    KiwiColumn::decode(&inflated).ok()
}

/// The cell column at local `x`, `z` of `column`.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the older path, kept compiled until owner check O7 (docs/refactor.md decision 2)"
    )
)]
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
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the older path, kept compiled until owner check O7 (docs/refactor.md decision 2)"
    )
)]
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
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the older path, kept compiled until owner check O7 (docs/refactor.md decision 2)"
    )
)]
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

/// The column offsets (in columns) within `radius` blocks, nearest first, as `(dx, dz)` pairs:
/// trove-world's ([`trove_world::stream::stream_offsets`]), in the form of the tests.
#[cfg(test)]
pub(crate) fn stream_offsets(radius: u32) -> Vec<(i32, i32)> {
    trove_world::stream::stream_offsets(radius)
        .into_iter()
        .map(|[dx, dz]| (dx, dz))
        .collect()
}

/// Chebyshev distance in blocks between two column origins given as `(x, z)` pairs:
/// trove-world's ([`trove_world::stream::column_distance`]), in the form of the tests.
#[cfg(test)]
pub(crate) fn column_distance(a: (i32, i32), b: (i32, i32)) -> u64 {
    trove_world::stream::column_distance([a.0, a.1], [b.0, b.1])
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
    fn an_adventure_entry_sends_the_eight_by_eight_columns_around_its_spawn() {
        for spawn in [[0, 0], [37, -5], [-200, 1_000]] {
            let origins = adventure_entry(spawn);
            assert_eq!(origins.len(), 64, "{spawn:?}");
            let unique: std::collections::BTreeSet<[i32; 2]> = origins.iter().copied().collect();
            assert_eq!(unique.len(), 64);
            // The spawn's own column first, every origin on the grid, within 64 blocks of it.
            let home = trove_world::column_origin(spawn[0], spawn[1]);
            assert_eq!(origins[0], home);
            assert!(origins.iter().all(|&[x, z]| x % 16 == 0 && z % 16 == 0));
            assert!(
                origins
                    .iter()
                    .all(|&[x, z]| (x - home[0]).abs() <= 64 && (z - home[1]).abs() <= 64)
            );
            // Nearest first.
            let distance = |[x, z]: [i32; 2]| {
                let (dx, dz) = (
                    f64::from(x) + 8.0 - f64::from(spawn[0]) - 0.5,
                    f64::from(z) + 8.0 - f64::from(spawn[1]) - 0.5,
                );
                dx * dx + dz * dz
            };
            assert!(
                origins
                    .windows(2)
                    .all(|pair| distance(pair[0]) <= distance(pair[1]))
            );
        }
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
    /// too, the hub's model built from both. Skipped without the variable.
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
        let mut model = HubModel::from_entry(&content.map_columns()).unwrap();
        model.add_captured(&captured);
        println!("hub: {}", model.summary());
        println!("hub protection: {}", model.protection());
        let blocks = crate::world::tables::placeholder();
        let terrain = model.terrain(&blocks.blocks).unwrap();
        let started = std::time::Instant::now();
        let encoded = warm(&terrain, None).unwrap();
        use trove_world::TerrainGenerator;
        println!(
            "terrain: {} columns, spawn height {}; {encoded} encodings in {:.1} s",
            terrain.column_count(),
            terrain.spawn().y,
            started.elapsed().as_secs_f64()
        );
    }

    /// The base of the client's rule for overrides (FACT, docs/research/protocol-map/world.md
    /// section 2.2), applied to a decoded column by hand: each cell set in its chunk, a chunk
    /// without cells filled with air around it, which counts its blocks then.
    fn apply_overrides(column: &mut KiwiColumn, overrides: &[ColumnOverride]) {
        let had: Vec<bool> = column.chunks.iter().map(|c| c.cells.is_some()).collect();
        for o in overrides {
            let cells = column.chunks[o.chunk]
                .cells
                .get_or_insert_with(|| ChunkCells::filled(trove_world::AIR_CELL));
            cells.set(usize::from(o.index), o.cell);
        }
        for (chunk, had) in column.chunks.iter_mut().zip(had) {
            if had {
                continue;
            }
            match chunk.cells.as_ref().map(ChunkCells::solid_count) {
                Some(0) => chunk.cells = None,
                Some(solid) => {
                    let word = kiwi::FIXED_CELLS_WORD;
                    chunk.fixed[word..word + 4].copy_from_slice(&(solid as u32).to_le_bytes());
                }
                None => {}
            }
        }
    }

    /// What one captured column's round trip through the model gives, added to `add` by counts
    /// (the real-data checks below): `captured` the `WORLD_MAP_DATA` as captured at `origin`,
    /// `column` what the model made of it.
    fn round_trip(
        captured: &RawMessage,
        column: &ColumnData,
        origin: (i32, i32),
        add: &mut impl FnMut(&'static str, usize),
    ) {
        add("columns read", 1);
        let data = typed_column(captured).unwrap();
        let base_bytes = kiwi::inflate_column(&data.column).unwrap();
        let base = KiwiColumn::decode(&base_bytes).unwrap();
        let (overrides, facts) = column_overrides(&data);
        add(
            "columns with field 3",
            usize::from(data.overrides.is_some()),
        );
        add("override cells taken", facts.cells);
        add(
            "override cells outside their chunk, left out",
            facts.outside,
        );
        add(
            "override structs whose lists do not line up, left out",
            facts.misaligned,
        );
        add(
            "block-entity updates (list 4), sent in field 3",
            facts.block_entities,
        );
        let changing = overrides
            .iter()
            .filter(|o| {
                let k = o.chunk * kiwi::CHUNK_EDGE;
                let index = usize::from(o.index);
                let (x, y, z) = (index % 16, index / 256, index / 16 % 16);
                base.cell(x, k + y, z).unwrap_or(trove_world::AIR_CELL) != o.cell
            })
            .count();
        add("override cells that change a cell", changing);
        add(
            "chunks that gain cells from field 3",
            (0..kiwi::COLUMN_CHUNKS)
                .filter(|&k| base.chunks[k].cells.is_none() && column.has_cells(k))
                .count(),
        );
        let model = column.to_kiwi(false, &[]);
        let encoded = model.encode().unwrap();
        if encoded == base_bytes {
            add("encoded byte for byte as the base", 1);
        } else {
            add("encoded otherwise than the base", 1);
            let mut expected = base.clone();
            apply_overrides(&mut expected, &overrides);
            if changing > 0 && model == expected {
                add("  of those: field 3 baked in as the client applies it", 1);
            } else if changing > 0 {
                add("  of those: field 3 baked in otherwise (a bug)", 1);
            } else {
                add("  of those: without a cell field 3 changes (a bug)", 1);
            }
        }
        // The message as troved sends it in the protected variant, against the captured one.
        let blob: Arc<[u8]> = kiwi::deflate_column(&encoded).unwrap().into();
        let updates = block_entity_overrides(&data);
        let message = protocol::encoded_column_with(
            &trove_world::EncodedColumn {
                x: origin.0,
                z: origin.1,
                column: Arc::clone(&blob),
                owner: column.owner(),
                apply_owner: column.applies_owner(),
            },
            updates.as_deref(),
        );
        add(
            "messages byte for byte as captured",
            usize::from(message == *captured),
        );
        add(
            "blobs byte for byte as captured",
            usize::from(*blob == *data.column),
        );
        for (number, what) in [
            (0, "field 0 differs"),
            (1, "field 1 differs"),
            (4, "field 4 differs"),
            (5, "field 5 differs"),
        ] {
            add(
                what,
                usize::from(message.field(number) != captured.field(number)),
            );
        }
        add(
            "field 3 not sent: its cells in the column, no block-entity update",
            usize::from(captured.field(3).is_some() && message.field(3).is_none()),
        );
        let sent = typed_column(&message).ok().and_then(|sent| sent.overrides);
        let lists_4 = |structs: &Option<Vec<wire::MapdataChunkOverrides>>| -> Vec<_> {
            structs
                .iter()
                .flatten()
                .map(|s| s.unknown_4.clone())
                .collect()
        };
        add(
            "field 3 sent with the block-entity updates alone, as captured",
            usize::from(
                updates.is_some()
                    && lists_4(&sent) == lists_4(&data.overrides)
                    && sent.iter().flatten().all(|s| {
                        s.cells.is_none()
                            && s.kinds.is_none()
                            && s.data_high.is_none()
                            && s.light.is_none()
                    }),
            ),
        );
        let others = captured.fields.iter().filter(|f| f.num > 5).count();
        add("fields above 5 not sent", others);
    }

    /// Prints the counts of [`round_trip`] and fails on a column whose field 3 the model bakes in
    /// otherwise than the client's rule.
    fn report_round_trip(counts: &std::collections::BTreeMap<&str, usize>) {
        for (what, n) in counts {
            println!("{what}: {n}");
        }
        assert_eq!(
            counts.get("  of those: field 3 baked in otherwise (a bug)"),
            None
        );
        assert_eq!(
            counts.get("  of those: without a cell field 3 changes (a bug)"),
            None
        );
    }

    /// The real-data check of the model (docs/refactor.md step 4.4): reads the private map-column
    /// file `TROVEPS_PRIVATE_MAP_COLUMNS` names, in place, decodes every column into the model as
    /// troved does and encodes it back, and prints counts only, never a cell, a byte or a position.
    /// A column without field 3 must come back byte for byte; one with field 3 as its base with
    /// the overrides applied by the client's rule. Skipped without the variable.
    #[test]
    fn private_map_columns_round_trip_through_the_model() {
        let Some(path) = std::env::var_os("TROVEPS_PRIVATE_MAP_COLUMNS") else {
            return;
        };
        let captured = CapturedColumns::load(std::path::Path::new(&path)).unwrap();
        let mut counts: std::collections::BTreeMap<&str, usize> = Default::default();
        let mut add = |what: &'static str, n: usize| *counts.entry(what).or_default() += n;
        for column in &captured.columns {
            round_trip(&column.message, &column.data, column.origin, &mut add);
        }
        report_round_trip(&counts);
    }

    /// The same check on the hub entry's own columns, which every player entering gets: reads the
    /// private entry file `TROVEPS_PRIVATE_ENTRY` names, in place, and decodes its columns into
    /// the model as troved does at startup. Counts only. Skipped without the variable.
    #[test]
    fn private_entry_columns_round_trip_through_the_model() {
        let Some(path) = std::env::var_os("TROVEPS_PRIVATE_ENTRY") else {
            return;
        };
        let content =
            crate::world::content::CapturedEntryContent::load(std::path::Path::new(&path)).unwrap();
        let mut counts: std::collections::BTreeMap<&str, usize> = Default::default();
        let mut add = |what: &'static str, n: usize| *counts.entry(what).or_default() += n;
        for message in content.map_columns() {
            let data = typed_column(&message).unwrap();
            let origin = (data.x.unwrap_or(0), data.z.unwrap_or(0));
            let (model, _, _) = model_column(&message, &data, [origin.0, origin.1]).unwrap();
            round_trip(&message, &model, origin, &mut add);
        }
        report_round_trip(&counts);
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
        let messages = content.map_columns();
        let model = HubModel::from_entry(&messages).unwrap();
        println!("summary: {}", model.summary());
        println!("protection: {}", model.protection());
        // Columns by owner (field 4 absent, 1 or another id) and field 5, and by whether their
        // cells hold bit 30 or kind 23: counts only.
        let mut owners: std::collections::BTreeMap<(&str, bool, bool), usize> = Default::default();
        for message in &messages {
            let owner = match message.field(OWNER_FIELD).and_then(|f| f.value.as_int()) {
                None => "absent",
                Some(1) => "1",
                Some(_) => "other",
            };
            let set = message.field(SET_OWNER_FIELD).is_some();
            let data = typed_column(message).unwrap();
            let origin = [data.x.unwrap_or(0), data.z.unwrap_or(0)];
            let (_, opened, _) = model_column(message, &data, origin).unwrap();
            let protected = opened.protected_cells + opened.hard_cells > 0;
            *owners.entry((owner, set, protected)).or_default() += 1;
        }
        println!("entry columns by (field 4, field 5, protected cells): {owners:?}");
        let flat = model.set.beyond().flat().unwrap().to_kiwi(false, &[]);
        let inflated = flat.encode().unwrap();
        assert_eq!(
            KiwiColumn::decode(&inflated).unwrap(),
            flat,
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
        let flat_top = model.summary().flat_top.unwrap_or(-1);
        let origins: std::collections::HashSet<[i32; 2]> =
            model.set.entry_origins().iter().copied().collect();
        let mut seam: std::collections::BTreeMap<i64, usize> = Default::default();
        for &[x, z] in &origins {
            let Some(column) = model.set.column([x, z]) else {
                continue;
            };
            for (dx, dz) in [(16, 0), (-16, 0), (0, 16), (0, -16)] {
                if origins.contains(&[x + dx, z + dz]) {
                    continue;
                }
                for i in 0..kiwi::CHUNK_EDGE {
                    let (cx, cz) = match (dx, dz) {
                        (16, _) => (15, i),
                        (-16, _) => (0, i),
                        (_, 16) => (i, 15),
                        _ => (i, 0),
                    };
                    let top = (0..kiwi::COLUMN_HEIGHT)
                        .rev()
                        .find(|&y| column.cell(cx, y, cz).is_some_and(|c| c.is_solid()))
                        .map_or(-1, |y| y as i64);
                    *seam.entry(top - i64::from(flat_top)).or_default() += 1;
                }
            }
        }
        println!("edge side tops minus the flat top (difference: cells): {seam:?}");
        // The cell count against cells and records, over every chunk of the entry.
        let mut by: std::collections::BTreeMap<(bool, bool, bool), usize> = Default::default();
        let mut values = std::collections::BTreeSet::new();
        for message in &messages {
            let data = typed_column(message).unwrap();
            let column = KiwiColumn::decode(&kiwi::inflate_column(&data.column).unwrap()).unwrap();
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
        let terrain = model.terrain(&blocks.blocks).unwrap();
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
        use crate::protocol::CellOverride;
        use crate::reading::parse_override_lists;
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

    /// [`HubModel`]'s terrain of `entry`, the placeholder content's ground block.
    fn model_terrain(entry: &[RawMessage]) -> ColumnTerrain {
        let blocks = crate::world::tables::placeholder();
        HubModel::from_entry(entry)
            .unwrap()
            .terrain(&blocks.blocks)
            .unwrap()
    }

    /// The column of a `WORLD_MAP_DATA`, decoded, whatever its owner.
    fn column_of(message: &RawMessage) -> KiwiColumn {
        let data = typed_column(message).unwrap();
        KiwiColumn::decode(&kiwi::inflate_column(&data.column).unwrap()).unwrap()
    }

    #[test]
    fn the_entry_goes_out_from_the_model_in_the_variant_named() {
        let mut entry = sample_entry();
        entry[2] = plaza_message(48, 64);
        let terrain = model_terrain(&entry);
        let mut origins = terrain.set().unwrap().entry_origins().to_vec();
        origins.sort_unstable();
        assert_eq!(origins, [[48, 48], [48, 64], [64, 48], [64, 64]]);
        let none = BlockEntities::new();
        let manifest = protocol::column_manifest(&[(48, 64), (48, 48)]);
        let plaza_cell = |cell, data| protocol::CellOverride {
            cell,
            kind: HARD_PLAZA_KIND,
            data,
            light: 0,
        };
        let change = protocol::block_change([48, 32, 64], &[plaza_cell(5, 0x4012_3456)]);
        let phase = vec![
            manifest.clone(),
            entry[2].clone(),
            entry[0].clone(),
            change.clone(),
        ];
        // Protected: a column without field 3 byte for byte as captured; the plaza without field
        // 3, its overrides in its cells, its owner as captured; the rest as it is.
        let encode = |origin| Some(terrain.encode_column(origin, false, &[]));
        let sent = entry_map_data(&terrain, encode, &none, false, phase.clone());
        assert_eq!(
            (&sent[0], &sent[2], &sent[3]),
            (&manifest, &entry[0], &change)
        );
        let plaza = &sent[1];
        assert!(plaza.field(3).is_none());
        let int = |message: &RawMessage, n| message.field(n).and_then(|f| f.value.as_int());
        assert_eq!((int(plaza, 4), int(plaza, 5)), (Some(1), Some(1)));
        let cells = column_of(plaza);
        assert_eq!(cells.cell(5, 32, 0), Some(plaza_cell_of(0x4000_00FF)));
        assert_eq!(
            cells.cell(3, 40, 7),
            Some(Cell {
                kind: HARD_PLAZA_KIND,
                data: 0x6012_3456,
                light: 0
            })
        );
        // Open: no owner, field 5 set, the plaza's cells and the block change opened.
        let encode = |origin| Some(terrain.encode_column(origin, true, &[]));
        let sent = entry_map_data(&terrain, encode, &none, true, phase);
        assert!(sent.iter().all(|m| m.field(OWNER_FIELD).is_none()));
        assert_eq!(int(&sent[1], 5), Some(1));
        let cells = column_of(&sent[1]);
        assert_eq!(
            cells.cell(5, 32, 0),
            Some(open_cell(plaza_cell_of(0x4000_00FF)))
        );
        assert_eq!(
            cells.cell(3, 40, 7),
            Some(Cell {
                kind: OPEN_PLAZA_KIND,
                data: 0x2012_3456,
                light: 0
            })
        );
        let opened = protocol::block_change(
            [48, 32, 64],
            &[protocol::CellOverride {
                kind: OPEN_PLAZA_KIND,
                ..plaza_cell(5, 0x0012_3456)
            }],
        );
        assert_eq!(sent[3], opened);
        assert_eq!(sent[2], open_message(&entry[0]));
    }

    /// [`plaza_overrides`]'s kind-23 cell with the data word `data`.
    fn plaza_cell_of(data: u32) -> Cell {
        Cell {
            kind: HARD_PLAZA_KIND,
            data,
            light: 0,
        }
    }

    /// The open variant of a captured column without cells to open: field 4 dropped, field 5 set.
    fn open_message(message: &RawMessage) -> RawMessage {
        let mut data = typed_column(message).unwrap();
        data.entry_column = None;
        data.unknown_5 = Some(true);
        data.to_raw()
    }

    #[test]
    fn block_entity_updates_go_out_with_their_column() {
        // The plaza column with a made-up block-entity update in chunk 2's struct, beside its
        // cells: the cells go into the model, the update alone into field 3 of every message of
        // the column.
        let mut entry = sample_entry();
        let mut data = typed_column(&plaza_message(48, 64)).unwrap();
        let update = trove_codec::RawValue::Varint(7);
        data.overrides.as_mut().unwrap()[2].unknown_4 = Some(vec![update.clone()]);
        entry[2] = data.to_raw();
        let model = HubModel::from_entry(&entry).unwrap();
        let block_entities = model.block_entities();
        assert_eq!(block_entities.len(), 1);
        let updates = &block_entities[&(48, 64)];
        assert_eq!(updates.len(), kiwi::COLUMN_CHUNKS);
        assert_eq!(updates[2].unknown_4, Some(vec![update]));
        assert!(
            updates
                .iter()
                .all(|s| s.cells.is_none() && s.kinds.is_none())
        );
        assert_eq!(model.summary().overrides_left_out, 0);
        // Without an update, a column gets none.
        assert!(block_entity_overrides(&typed_column(&plaza_message(48, 64)).unwrap()).is_none());
        // The entry's map data: the plaza column with field 3 of the update alone, in both
        // variants, the cells in the column.
        let blocks = crate::world::tables::placeholder();
        let terrain = model.terrain(&blocks.blocks).unwrap();
        for protection in [true, false] {
            let encode = |origin| Some(terrain.encode_column(origin, !protection, &[]));
            let sent = entry_map_data(
                &terrain,
                encode,
                &block_entities,
                !protection,
                entry.clone(),
            );
            let plaza = typed_column(&sent[2]).unwrap();
            assert_eq!(plaza.overrides.as_deref(), Some(&updates[..]));
            assert_eq!(
                column_of(&sent[2]).cell(5, 32, 0).map(|cell| cell.kind),
                Some(if protection {
                    HARD_PLAZA_KIND
                } else {
                    OPEN_PLAZA_KIND
                })
            );
            // The other columns carry none.
            assert!(typed_column(&sent[0]).unwrap().overrides.is_none());
        }
    }

    #[test]
    fn the_model_reads_the_entry_as_the_older_path_did() {
        let mut entry = sample_entry();
        entry[2] = plaza_message(48, 64);
        let model = HubModel::from_entry(&entry).unwrap();
        let older = HubColumns::from_entry(&entry).unwrap();
        // The same summary, flat bytes included, and the same protection but for the plaza's
        // override cells, which the model holds in its cells.
        assert_eq!(model.summary(), older.summary());
        let (new, old) = (model.protection(), older.protection());
        assert_eq!(
            (new.owned_columns, new.unapplied_owners, new.override_cells),
            (old.owned_columns, old.unapplied_owners, old.override_cells)
        );
        assert_eq!(
            (new.protected_cells, new.hard_cells),
            (old.protected_cells + 1, old.hard_cells + 1),
            "the override of a stone cell with a kind-23 one"
        );
        let blocks = crate::world::tables::placeholder();
        let old_terrain = older.terrain(&blocks.blocks).unwrap();
        let terrain = model.terrain(&blocks.blocks).unwrap();
        use trove_world::TerrainGenerator;
        assert_eq!(terrain.spawn(), old_terrain.spawn());
        assert_eq!(terrain.beyond_top(), old_terrain.beyond_top());
        // Byte for byte as the older path where field 3 changes nothing: the plain columns in
        // both variants, and the flat column at any origin.
        for (i, &origin) in [(48, 48), (64, 48), (64, 64)].iter().enumerate() {
            let at = [origin.0, origin.1];
            for open in [false, true] {
                let column =
                    protocol::encoded_column(&terrain.encode_column(at, open, &[]).unwrap());
                assert_eq!(
                    column,
                    older.column(origin, open),
                    "{origin:?} {open} ({i})"
                );
            }
        }
        for open in [false, true] {
            let flat = terrain.encode_column([-32, 1024], open, &[]).unwrap();
            assert_eq!(
                protocol::encoded_column(&flat),
                older.column((-32, 1024), open)
            );
        }
        // The refused edit's cell: the older path's native cells where field 3 set none.
        let positions = [[50, 40, 70], [60, 40, 70], [50, 39, 70], [500, 40, -7]];
        for open in [false, true] {
            let native = older.native_cells(&positions, open);
            for pos in positions {
                let cell = terrain
                    .cell_at(trove_world::BlockPos::from(pos))
                    .map(|cell| if open { open_cell(cell) } else { cell });
                assert_eq!(cell.as_ref(), native.get(&pos), "{pos:?} {open}");
            }
        }
        assert!(
            warm(&terrain, None).unwrap() >= 2 * 5,
            "four columns and the flat one"
        );
    }

    #[test]
    fn the_model_takes_captured_columns_past_the_entry() {
        let mut model = HubModel::from_entry(&sample_entry()).unwrap();
        let mut owned = captured(80, 48, 40);
        owned.fields.push(trove_codec::RawField::uint(4, 1 << 40));
        owned.fields.push(trove_codec::RawField::uint(5, 1));
        let file = load_captured(&[
            CAPTURED_META.to_owned(),
            column_line(-16, 0, &captured(-16, 0, 30)),
            column_line(64, 64, &captured(64, 64, 70)),
            column_line(80, 48, &owned),
            r#"{"type":"end","columns":3,"bytes":0}"#.to_owned(),
        ])
        .unwrap();
        assert_eq!(file.summary().overrides_left_out, 0);
        model.add_captured(&file);
        let summary = model.summary();
        assert_eq!(
            (summary.captured_columns, summary.captured_at_entry),
            (2, 1)
        );
        assert_eq!(summary.flat_top, Some(40), "the entry edge's");
        assert_eq!(model.protection().owned_columns, 1);
        let terrain = {
            let blocks = crate::world::tables::placeholder();
            model.terrain(&blocks.blocks).unwrap()
        };
        assert_eq!(terrain.top_solid_y(-9, 3), Some(30), "captured at (-16, 0)");
        assert_eq!(
            terrain.top_solid_y(69, 69),
            Some(46),
            "the entry's (64, 64)"
        );
        assert_eq!(terrain.top_solid_y(500, -500), Some(40), "flat beyond");
        // Streamed as captured, the wide owner included; released when open.
        let protected =
            protocol::encoded_column(&terrain.encode_column([80, 48], false, &[]).unwrap());
        assert_eq!(protected, owned);
        let open = protocol::encoded_column(&terrain.encode_column([80, 48], true, &[]).unwrap());
        assert!(open.field(OWNER_FIELD).is_none());
        assert_eq!(open.field(2), owned.field(2), "nothing to open");
        assert_eq!(
            protocol::encoded_column(&terrain.encode_column([-16, 0], false, &[]).unwrap()),
            captured(-16, 0, 30)
        );
    }

    #[test]
    fn the_model_refuses_entries_without_usable_columns() {
        assert!(matches!(
            HubModel::from_entry(&[]),
            Err(ColumnsError::NoColumns)
        ));
        let broken = RawMessage {
            type_id: wire::WorldMapData::TYPE_ID,
            fields: vec![RawField::uint(0, 16), RawField::bytes(2, vec![0x78, 0x01])],
        };
        let error = HubModel::from_entry(&[broken]).unwrap_err();
        assert!(
            matches!(error, ColumnsError::Undecodable { index: 0, .. }),
            "{error}"
        );
        let off_grid = entry_column(8, 0, &synthetic_column(40, 0));
        assert!(matches!(
            HubModel::from_entry(&[off_grid]),
            Err(ColumnsError::Undecodable { index: 0, .. })
        ));
    }

    #[test]
    fn field_3_reaches_the_model_as_the_client_reads_it() {
        let message = plaza_message(48, 64);
        let data = typed_column(&message).unwrap();
        let (cells, counts) = column_overrides(&data);
        assert_eq!(
            cells,
            [
                ColumnOverride {
                    chunk: 2,
                    index: 5,
                    cell: plaza_cell_of(0x4000_00FF)
                },
                ColumnOverride {
                    chunk: 2,
                    index: 6,
                    cell: Cell {
                        kind: 3,
                        data: 0x0001_0203,
                        light: 0
                    }
                },
            ]
        );
        assert_eq!(
            counts,
            OverrideCounts {
                cells: 2,
                protected: 1,
                ..OverrideCounts::default()
            }
        );
        // What the model cannot take is counted and left out.
        let mut odd = data.clone();
        let overrides = odd.overrides.as_mut().unwrap();
        overrides[0].cells = Some(vec![4096, 1]);
        overrides[0].kinds = Some(vec![2, 0x1_0002]);
        overrides[0].data_high = Some(vec![1, 1]);
        overrides[0].light = Some(vec![0, 0x2_000F]);
        overrides[1].cells = Some(vec![7]);
        overrides[1].kinds = None;
        let (cells, counts) = column_overrides(&odd);
        assert_eq!(counts.outside, 1);
        assert_eq!(counts.misaligned, 1);
        assert_eq!(counts.left_out(), 2);
        assert_eq!(
            cells[0],
            ColumnOverride {
                chunk: 0,
                index: 1,
                cell: Cell {
                    kind: 2,
                    data: 1,
                    light: 0x000F
                }
            },
            "the low 16 bits of kind and light"
        );
    }

    #[test]
    fn offsets_run_nearest_first() {
        // The official circle of 12 columns: the 441 integer points within 12 of the origin.
        let offsets = stream_offsets(192);
        assert_eq!(offsets.len(), 441);
        assert_eq!(offsets[0], (0, 0));
        let square = |&(dx, dz): &(i32, i32)| dx * dx + dz * dz;
        assert!(offsets.windows(2).all(|w| square(&w[0]) <= square(&w[1])));
        // The sides before the corners.
        assert_eq!(square(&offsets[1]), 1);
        assert_eq!(offsets[1].0.abs() + offsets[1].1.abs(), 1);
        assert_eq!(offsets[8], (1, 1));
        assert_eq!(stream_offsets(15), [(0, 0)]);
        assert_eq!(column_distance((-16, 32), (48, 0)), 64);
    }

    /// 64-bit FNV-1a over the encoded bytes of `messages`, each after its length.
    fn messages_digest(messages: &[RawMessage]) -> u64 {
        let mut hash: u64 = 0xCBF2_9CE4_8422_2325;
        for message in messages {
            let bytes = message.encode().unwrap();
            for byte in (bytes.len() as u64).to_le_bytes().iter().chain(&bytes) {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
            }
        }
        hash
    }

    /// What the captured path sends and shows for the synthetic hub of these tests: the entry's
    /// map data in both variants, each column streamed at the entry's, a file's and the flat
    /// origins in both variants, with and without an edit, and the cells a refused edit puts back;
    /// with the model's summaries, the terrain's profile id and the spawn.
    fn captured_path(model: HubModel) -> (u64, String) {
        let summary = model.summary();
        let protection = model.protection();
        let block_entities = model.block_entities();
        let blocks = crate::world::tables::placeholder();
        let terrain = model.terrain(&blocks.blocks).unwrap();
        let manifest = protocol::column_manifest(&[(48, 64), (48, 48), (64, 48), (64, 64)]);
        let change = protocol::block_change(
            [48, 32, 64],
            &[protocol::CellOverride {
                cell: 5,
                kind: HARD_PLAZA_KIND,
                data: 0x4012_3456,
                light: 0,
            }],
        );
        let mut phase = vec![manifest];
        phase.extend(pinned_entry());
        phase.push(change);
        phase.push(RawMessage::empty(wire::WorldMapData::TYPE_ID));
        let mut sent = Vec::new();
        for open in [false, true] {
            sent.extend(entry_map_data(
                &terrain,
                |origin| Some(terrain.encode_column(origin, open, &[])),
                &block_entities,
                open,
                phase.clone(),
            ));
        }
        let stone = Cell {
            kind: 3,
            data: 0,
            light: 0,
        };
        let baked = [(trove_world::column_index(2, 41, 2).unwrap(), stone)];
        let origins = [
            [48, 48],
            [48, 64],
            [64, 48],
            [64, 64],
            [80, 48],
            [-16, 0],
            [96, 48],
            [-32, 1024],
        ];
        for origin in origins {
            for open in [false, true] {
                for edits in [&[][..], &baked[..]] {
                    let column = terrain.encode_column(origin, open, edits).unwrap();
                    let updates = block_entities_at(&block_entities, origin);
                    sent.push(protocol::encoded_column_with(&column, updates));
                }
            }
        }
        let cells: Vec<Option<Cell>> = [
            [50, 40, 70],
            [50, 41, 70],
            [53, 32, 64],
            [85, 50, 50],
            [-9, 30, 3],
            [500, 40, -7],
            [500, 41, -7],
            [0, 200, 0],
        ]
        .into_iter()
        .map(|pos| terrain.cell_at(trove_world::BlockPos::from(pos)))
        .collect();
        use trove_world::TerrainGenerator;
        let text = format!(
            "{summary} | {protection} | {} | {:?} | {cells:?}",
            terrain.profile_id(),
            terrain.spawn()
        );
        (messages_digest(&sent), text)
    }

    /// The entry of the pin: [`sample_entry`] with the plaza at (48, 64), a block-entity update in
    /// its chunk 2's struct.
    fn pinned_entry() -> Vec<RawMessage> {
        let mut entry = sample_entry();
        let mut data = typed_column(&plaza_message(48, 64)).unwrap();
        data.overrides.as_mut().unwrap()[2].unknown_4 =
            Some(vec![trove_codec::RawValue::Varint(7)]);
        entry[2] = data.to_raw();
        entry
    }

    /// The file of the pin: columns at (-16, 0) and (80, 48), the latter with a wide owner, and
    /// one at the entry's (64, 64).
    fn pinned_file() -> CapturedColumns {
        let mut owned = captured(80, 48, 50);
        owned.fields.push(trove_codec::RawField::uint(4, 1 << 40));
        owned.fields.push(trove_codec::RawField::uint(5, 1));
        load_captured(&[
            CAPTURED_META.to_owned(),
            column_line(-16, 0, &captured(-16, 0, 30)),
            column_line(64, 64, &captured(64, 64, 70)),
            column_line(80, 48, &owned),
            r#"{"type":"end","columns":3,"bytes":0}"#.to_owned(),
        ])
        .unwrap()
    }

    /// The text [`captured_path`] gave on the tree before world generation (79e6875).
    const PINNED_TEXT: &str = "4 entry columns, flat layers from 766 of 1024 cell columns of 4 \
        edge columns, flat top 40, 3 chunks with cells, 538 bytes; 2 captured columns past the \
        entry's (1 at the entry's origins left out) | 1 owned columns (3 more with an owner not \
        applied), 257 cells with bit 30, 129 cells of kind 23, 1 override cells | columns/1 \
        columns=6 digest=b74bfea41a06c0ff beyond=40 ground=1 spawn=63,64 | Position { x: 63.5, \
        y: 41.0, z: 64.5 } | [Some(Cell { kind: 23, data: 1611805782, light: 0 }), Some(Cell { \
        kind: 0, data: 0, light: 15 }), Some(Cell { kind: 23, data: 1073742079, light: 0 }), \
        Some(Cell { kind: 2, data: 65536, light: 0 }), Some(Cell { kind: 2, data: 65536, light: \
        0 }), Some(Cell { kind: 2, data: 65536, light: 0 }), Some(Cell { kind: 0, data: 0, \
        light: 15 }), Some(Cell { kind: 0, data: 0, light: 15 })]";

    #[test]
    fn the_captured_path_sends_what_it_sent_before_world_generation() {
        // world.map_beyond: captured builds the model as before world generation came: the
        // entry's columns, the file's past them and the flat column beyond.
        let mut model = HubModel::from_entry(&pinned_entry()).unwrap();
        model.add_captured(&pinned_file());
        let (digest, text) = captured_path(model);
        // On the tree before world generation (79e6875): every message byte for byte.
        assert_eq!(format!("{digest:016x}"), "3dcd823a689f60a4");
        assert_eq!(text, PINNED_TEXT);
    }

    /// The model of the generated-ground tests: [`sample_entry`] with the plaza of
    /// [`plaza_message`] at the spawn's (48, 64), which carries a block-entity update, and one at
    /// (64, 48) too, generated over; a stub at (96, 96); and the file of [`pinned_file`], whose
    /// columns lie outside the plaza.
    fn generated_model() -> (Vec<RawMessage>, HubModel) {
        let mut entry = sample_entry();
        let with_update = |message: RawMessage| {
            let owner = message.field(OWNER_FIELD).cloned();
            let mut data = typed_column(&message).unwrap();
            let structs = data
                .overrides
                .get_or_insert_with(|| (0..16).map(|_| protocol::override_lists(&[])).collect());
            structs[2].unknown_4 = Some(vec![trove_codec::RawValue::Varint(7)]);
            // The typed view leaves the owner out: it goes back in its place.
            let mut message = data.to_raw();
            if let Some(owner) = owner {
                let at = message
                    .fields
                    .iter()
                    .position(|field| field.num > OWNER_FIELD)
                    .unwrap_or(message.fields.len());
                message.fields.insert(at, owner);
            }
            message
        };
        entry[2] = with_update(plaza_message(48, 64));
        entry[1] = with_update(entry[1].clone());
        let model = HubModel::with_plaza(
            &entry,
            &[[96, 96]],
            Some(&pinned_file()),
            GenSettings::default(),
        )
        .unwrap();
        (entry, model)
    }

    #[test]
    fn the_model_keeps_the_plaza_and_generates_behind_it() {
        let (_, model) = generated_model();
        let summary = model.summary();
        let plaza = summary.plaza.unwrap();
        assert!(plaza.around_spawn);
        assert_eq!(
            (
                plaza.plaza_columns,
                plaza.entry_kept,
                plaza.entry_generated,
                plaza.entry_stubs
            ),
            (1, 1, 3, 1)
        );
        assert_eq!(
            (plaza.file_kept, plaza.file_dropped, plaza.file_at_entry),
            (0, 2, 1)
        );
        // The plaza's kind 23 and bit-30 ground has no edge ground: H0 is the flat column's top.
        assert_eq!((plaza.ground, plaza.ground_from_edge), (40, false));
        assert_eq!(summary.block_entities_left_out, 1, "the update at (64, 48)");
        assert_eq!(summary.captured_columns, 0);
        let text = summary.to_string();
        assert!(
            text.starts_with("plaza of 1 columns around the spawn (1 by 1 columns, 0 holes kept)"),
            "{text}"
        );
        assert!(
            text.ends_with("; 1 block-entity updates in generated ground left out"),
            "{text}"
        );
        // Only the plaza's block entities and protection remain.
        let block_entities = model.block_entities();
        assert_eq!(
            block_entities.keys().copied().collect::<Vec<_>>(),
            [(48, 64)]
        );
        assert_eq!(
            model.protection(),
            ProtectionSummary {
                owned_columns: 1,
                unapplied_owners: 0,
                protected_cells: 257,
                hard_cells: 129,
                override_cells: 1,
            }
        );
        let blocks = crate::world::tables::placeholder();
        let terrain = model.terrain(&blocks.blocks).unwrap();
        use trove_world::TerrainGenerator;
        assert_eq!(
            terrain.spawn(),
            trove_world::Position::new(63.5, 41.0, 64.5)
        );
        assert!(terrain.has_column([48, 64]) && !terrain.has_column([64, 48]));
        let set = terrain.set().unwrap();
        assert!(set.generates([64, 48]) && set.generates([96, 96]));
        assert_eq!(set.entry_origins().len(), 5);
        let far = terrain.top_solid_y(-3000, 2000).unwrap();
        assert!((24..=56).contains(&far), "{far}");
        assert!(terrain.profile_id().starts_with("columns/2 columns=1 "));
        // The captured path is unchanged beside it.
        assert!(
            HubModel::from_entry(&sample_entry())
                .unwrap()
                .summary()
                .plaza
                .is_none()
        );
        assert!(matches!(
            HubModel::with_plaza(&[], &[], None, GenSettings::default()),
            Err(ColumnsError::NoColumns)
        ));
    }

    /// A run's or the lobby's rooms on their pads are generated ground: a stub of the entry goes
    /// out as the ground's column, since the client waits at its loading screen for every column
    /// of its manifest (OBSERVED on rig 2, 2026-11-02, before this held).
    #[test]
    fn a_pads_worlds_entry_goes_out_from_its_ground() {
        use trove_world::ShellTemplate;
        use trove_world::pads::Pads;

        let kits = crate::world::host::tests::one_room_kits();
        let kit = Arc::clone(&kits.list()[0]);
        let layout = trove_world::dungeons::assemble(&kit, 0).unwrap();
        let pads = Arc::new(Pads::new([(kit, layout)], kits.source().as_ref()).unwrap());
        let column = pads.spawn_column();
        let entry = adventure_entry(column);
        let set = ColumnSet::pads(pads, entry.clone(), ShellTemplate::blank()).unwrap();
        let blocks = crate::world::tables::placeholder();
        let terrain = ColumnTerrain::from_set(set, &blocks.blocks, column).unwrap();
        let [x, z] = entry[0];
        let encode = |origin| Some(terrain.encode_column(origin, false, &[]));
        let none = BlockEntities::new();
        let sent = entry_map_data(&terrain, encode, &none, false, vec![map_stub(x, z)]);
        assert_eq!(sent.len(), 1);
        assert!(typed_column(&sent[0]).is_ok(), "a column, not the stub");
    }

    #[test]
    fn the_entry_goes_out_generated_behind_the_plaza() {
        let (entry, model) = generated_model();
        let block_entities = model.block_entities();
        let blocks = crate::world::tables::placeholder();
        let terrain = model.terrain(&blocks.blocks).unwrap();
        let manifest = protocol::column_manifest(&[(48, 64), (48, 48), (96, 96)]);
        let cell = |kind| protocol::CellOverride {
            cell: 5,
            kind,
            data: 0x4012_3456,
            light: 0,
        };
        let in_plaza = protocol::block_change([48, 32, 64], &[cell(HARD_PLAZA_KIND)]);
        let in_ground = protocol::block_change([64, 32, 48], &[cell(3)]);
        let mut phase = vec![manifest.clone()];
        phase.extend(entry.iter().cloned());
        phase.push(map_stub(96, 96));
        phase.extend([in_plaza.clone(), in_ground]);
        phase.push(RawMessage::empty(wire::WorldMapData::TYPE_ID));
        let generated = |origin: [i32; 2], open| {
            protocol::encoded_column(&terrain.encode_column(origin, open, &[]).unwrap())
        };
        for open in [false, true] {
            let encode = |origin| Some(terrain.encode_column(origin, open, &[]));
            let sent = entry_map_data(&terrain, encode, &block_entities, open, phase.clone());
            // The block change in generated ground is left out; everything else goes.
            assert_eq!(sent.len(), phase.len() - 1, "{open}");
            assert_eq!(sent[0], manifest);
            // The plaza as the model encodes it, its block entities in field 3, its owner.
            let plaza = &sent[3];
            let typed = typed_column(plaza).unwrap();
            assert_eq!((typed.x, typed.z), (Some(48), Some(64)));
            assert_eq!(
                typed.overrides.as_deref(),
                Some(&block_entities[&(48, 64)][..])
            );
            let owner = plaza.field(OWNER_FIELD).and_then(|f| f.value.as_int());
            assert_eq!(owner, if open { None } else { Some(1) });
            // The others generated, the same in both variants, without an owner or field 3, the
            // update at (64, 48) included; the stub filled.
            for (at, origin) in [(1, [48, 48]), (2, [64, 48]), (4, [64, 64]), (5, [96, 96])] {
                assert_eq!(sent[at], generated(origin, false), "{origin:?} {open}");
                assert!(sent[at].field(3).is_none() && sent[at].field(4).is_none());
                assert!(stub_origin(&sent[at]).is_none());
            }
            let change = if open {
                let mut change = wire::MapdataBlockChange::from_raw(&in_plaza).unwrap();
                open_overrides(&mut change.overrides);
                change.to_raw()
            } else {
                in_plaza.clone()
            };
            assert_eq!(sent[6], change);
            assert_eq!(
                sent[7],
                RawMessage::empty(wire::WorldMapData::TYPE_ID),
                "the end"
            );
            let mut sent = sent;
            assert_eq!(drop_stubs(&mut sent), 0);
        }
        // Unfilled stubs never reach the client.
        let mut raw = phase;
        assert_eq!(drop_stubs(&mut raw), 1);
        assert!(raw.iter().all(|message| stub_origin(message).is_none()));
    }

    #[test]
    fn warm_covers_the_generated_ring_around_the_spawn() {
        let (_, model) = generated_model();
        let blocks = crate::world::tables::placeholder();
        let terrain = model.terrain(&blocks.blocks).unwrap();
        // The plaza's column in both variants, the entry's three generated columns and the stub.
        assert_eq!(warm(&terrain, None).unwrap(), 2 + 4);
        // Within 32 blocks of the spawn's column (48, 64): the circle of two columns, 13, less the
        // plaza's; the stub (96, 96) lies past them.
        assert_eq!(warm(&terrain, Some(32)).unwrap(), 2 + 12 + 1);
    }

    #[test]
    fn stubs_carry_their_origin_and_no_column() {
        for (x, z) in [(0, 0), (-16, 4096), (32, 0)] {
            let stub = map_stub(x, z);
            assert_eq!(stub.type_id, wire::WorldMapData::TYPE_ID);
            assert_eq!(
                stub.fields.iter().map(|f| f.num).collect::<Vec<_>>(),
                [0, 1]
            );
            assert_eq!(stub_origin(&stub), Some([x, z]));
        }
        assert_eq!(
            stub_origin(&RawMessage::empty(wire::WorldMapData::TYPE_ID)),
            None
        );
        assert_eq!(stub_origin(&sample_entry()[0]), None, "a column");
        let other = protocol::column_owner(16, 0, None);
        assert_eq!(stub_origin(&other), None);
        // Map data of stubs alone keeps its end: an empty WORLD_MAP_DATA.
        let mut only = vec![protocol::column_manifest(&[(0, 0)]), map_stub(0, 0)];
        assert_eq!(drop_stubs(&mut only), 1);
        assert_eq!(
            only,
            [
                protocol::column_manifest(&[(0, 0)]),
                RawMessage::empty(wire::WorldMapData::TYPE_ID)
            ]
        );
    }

    /// Quantiles of `values` (sorted here): minimum, p10, median, p90 and maximum.
    fn quantiles(values: &mut [i32]) -> String {
        values.sort_unstable();
        let Some(&last) = values.last() else {
            return "none".to_owned();
        };
        let at = |q: usize| values[(values.len() - 1) * q / 100];
        format!(
            "min {} p10 {} median {} p90 {} max {last}",
            values[0],
            at(10),
            at(50),
            at(90)
        )
    }

    /// Counts of the cells one recipe slot of docs/worldgen.md is taken over (M6): by kind, data
    /// word (material bits) and light, never printed but as counts.
    #[derive(Default)]
    struct SlotCount(std::collections::BTreeMap<(u16, u32, u16), usize>);

    impl SlotCount {
        fn add(&mut self, cell: Cell) {
            *self
                .0
                .entry((cell.kind, cell.data, cell.light))
                .or_default() += 1;
        }

        /// The kind of the most common cell, how many there are, of how many, and how many share
        /// its data word: counts and a kind only.
        fn line(&self) -> String {
            let total: usize = self.0.values().sum();
            let Some((&(kind, data, _), &count)) = self
                .0
                .iter()
                .max_by_key(|(key, count)| (**count, std::cmp::Reverse(**key)))
            else {
                return "no cells".to_owned();
            };
            let same_data: usize = self
                .0
                .iter()
                .filter(|((_, d, _), _)| *d == data)
                .map(|(_, n)| n)
                .sum();
            format!(
                "kind {kind}: {count} of {total} cells; {same_data} of {total} share its data word"
            )
        }
    }

    /// The private measurements M1 to M10 and M12 of docs/worldgen.md section 5 on the owner's hub
    /// capture: reads the entry file `TROVEPS_PRIVATE_ENTRY` names and, with
    /// `TROVEPS_PRIVATE_MAP_COLUMNS`, the map-column file, in place, cuts the plaza as troved does
    /// with `world.map_beyond: generated` and seed 0, and prints what [`plaza_measurements`]
    /// gives: counts, heights, kinds, light values and distances in columns only, no position,
    /// no data word, nothing of the account. Skipped without `TROVEPS_PRIVATE_ENTRY`. Run by
    /// hand, release for the timings of a served hub:
    ///
    /// ```text
    /// TROVEPS_PRIVATE_ENTRY=<entry file> TROVEPS_PRIVATE_MAP_COLUMNS=<map-column file> \
    ///     cargo test --release -p troved --lib private_plaza_measurements -- --nocapture
    /// ```
    #[test]
    fn private_plaza_measurements() {
        let Some(entry_path) = std::env::var_os("TROVEPS_PRIVATE_ENTRY") else {
            return;
        };
        let file = std::env::var_os("TROVEPS_PRIVATE_MAP_COLUMNS")
            .map(|path| CapturedColumns::load(Path::new(&path)).unwrap());
        let content =
            crate::world::content::CapturedEntryContent::load(Path::new(&entry_path)).unwrap();
        for line in plaza_measurements(content, file.as_ref()) {
            println!("{line}");
        }
    }

    /// M1 to M10 and M12 of docs/worldgen.md section 5 for the hub entry `content` and the captured
    /// columns `file`, as lines of counts, heights, kinds, light values and distances in columns:
    /// never a position, a data word or a value of the account.
    fn plaza_measurements(
        mut content: crate::world::content::CapturedEntryContent,
        file: Option<&CapturedColumns>,
    ) -> Vec<String> {
        use std::collections::{BTreeMap, HashSet};
        let mut lines = Vec::new();
        macro_rules! out {
            ($($arg:tt)*) => {
                lines.push(format!($($arg)*))
            };
        }
        // M4 before anything else: what the manifest lists that no source holds.
        let fill = content.fill_manifest(file, false);
        out!(
            "M4 manifest origins: {} taken from the file, {} no source holds",
            fill.added,
            fill.missing
        );
        let messages = content.map_columns();
        let (spawns, changes) = content.spawn_columns_and_block_changes();

        // M1: columns by source, owner and protected cells.
        let mut by: BTreeMap<(&str, &str, bool), usize> = BTreeMap::new();
        let mut entry_columns: HashMap<[i32; 2], Arc<ColumnData>> = HashMap::new();
        for message in &messages {
            let data = typed_column(message).unwrap();
            let origin = [data.x.unwrap_or(0), data.z.unwrap_or(0)];
            let (column, protection, _) = model_column(message, &data, origin).unwrap();
            let (owned, _) = owner_of(message);
            let owner = if owned { "applied, not 0" } else { "not" };
            let cells = protection.protected_cells + protection.hard_cells > 0;
            *by.entry(("entry", owner, cells)).or_default() += 1;
            entry_columns.insert(origin, Arc::new(column));
        }
        let mut file_columns: HashMap<[i32; 2], Arc<ColumnData>> = HashMap::new();
        let mut file_at_entry = 0;
        for column in file.iter().flat_map(|file| file.columns.iter()) {
            let origin = [column.origin.0, column.origin.1];
            let (owned, has_owner) = owner_of(&column.message);
            let applies = column.message.field(SET_OWNER_FIELD).is_some();
            let owner = match (owned, has_owner || applies) {
                (true, _) => "applied, not 0",
                (false, true) => "not",
                (false, false) => "unknown (no field 4 or 5)",
            };
            let cells = column.protection.protected_cells + column.protection.hard_cells > 0;
            *by.entry(("file", owner, cells)).or_default() += 1;
            if entry_columns.contains_key(&origin) {
                file_at_entry += 1;
            } else {
                file_columns.insert(origin, Arc::clone(&column.data));
            }
        }
        for ((source, owner, cells), n) in &by {
            out!("M1 {source} columns, owner {owner}, protected cells {cells}: {n}");
        }
        out!("M1 file columns at an entry origin, left out: {file_at_entry}");

        // M2: protected components around the spawn's column.
        let flags: BTreeMap<[i32; 2], bool> = entry_columns
            .iter()
            .chain(file_columns.iter())
            .map(|(&origin, column)| (origin, column.is_protected()))
            .collect();
        let [sx, sz] = provisional::HUB_SPAWN_COLUMN;
        let cut = trove_world::plaza(&flags, column_origin(sx, sz));
        out!(
            "M2 {} protected components; the spawn's column {}",
            cut.components.len(),
            if cut.around_spawn() {
                "is protected"
            } else {
                "is not protected: the plaza falls back to the entry's columns"
            }
        );
        for (i, component) in cut.components.iter().enumerate().take(24) {
            out!(
                "M2 component {i}: {} columns, {} columns from the spawn's{}",
                component.columns,
                component.distance,
                if component.spawn { " (the plaza)" } else { "" }
            );
        }
        let lacking = cut
            .kept
            .iter()
            .filter(|&&[x, z]| {
                [-16, 0, 16].iter().any(|&dx| {
                    [-16, 0, 16]
                        .iter()
                        .any(|&dz| (dx, dz) != (0, 0) && !flags.contains_key(&[x + dx, z + dz]))
                })
            })
            .count();
        out!(
            "M2 plaza columns with a neighbour origin the capture lacks: {lacking} of {}",
            cut.kept.len()
        );

        // The model troved builds, timed.
        let started = std::time::Instant::now();
        let model = HubModel::with_plaza(&messages, &[], file, GenSettings::default()).unwrap();
        let built = started.elapsed();
        let summary = model.summary();
        let plaza = summary.plaza.unwrap();
        // M3: what the cut kept and replaced.
        out!(
            "M3 holes kept {}, box {} by {} columns, plaza columns {}, entry columns generated {}, \
             file columns left out {} (and {} at entry origins)",
            plaza.holes,
            plaza.box_columns[0],
            plaza.box_columns[1],
            plaza.plaza_columns,
            plaza.entry_generated,
            plaza.file_dropped,
            plaza.file_at_entry
        );
        out!("M3 {summary}");

        // M5: the edge and its ground.
        let set = &model.set;
        let generator = set.generator().unwrap();
        let cell_at = |x: i32, y: i32, z: i32| -> Option<Cell> {
            let origin = column_origin(x, z);
            let column = set.column(origin)?;
            column.cell(
                usize::try_from(x - origin[0]).ok()?,
                usize::try_from(y).ok()?,
                usize::try_from(z - origin[1]).ok()?,
            )
        };
        let edges = generator.seam().edges();
        let mut grounds: Vec<i32> = edges.iter().filter_map(|edge| edge.ground).collect();
        out!(
            "M5 edge cells {}, with ground {}; ground heights {}; flat top {:?}; H0 {} ({})",
            edges.len(),
            grounds.len(),
            quantiles(&mut grounds),
            set.flat().top,
            generator.ground(),
            if generator.ground_from_edge() {
                "the edge's median"
            } else {
                "the fallback"
            }
        );
        let mut wall_kinds: BTreeMap<u16, usize> = BTreeMap::new();
        let mut wall_tops = Vec::new();
        for edge in edges.iter().filter(|edge| edge.ground.is_none()) {
            let top = (0..256).rev().find_map(|y| {
                let cell = cell_at(edge.x, y, edge.z)?;
                let skip =
                    cell.kind == 0 || trove_world::worldgen::DECORATION_KINDS.contains(&cell.kind);
                (!skip).then_some((y, cell.kind))
            });
            match top {
                Some((y, kind)) => {
                    *wall_kinds.entry(kind).or_default() += 1;
                    wall_tops.push(y);
                }
                None => *wall_kinds.entry(0).or_default() += 1,
            }
        }
        out!(
            "M5 edge cells without ground: top kinds {wall_kinds:?}; top heights {}",
            quantiles(&mut wall_tops)
        );

        // M6: the recipe's slots, by kind and counts.
        let protected =
            |cell: Cell| cell.kind == HARD_PLAZA_KIND || cell.data & PROTECTED_CELL_BIT != 0;
        let normal = |cell: Cell| Cell {
            kind: cell.kind,
            data: cell.data & trove_world::worldgen::MATERIAL_BITS,
            light: if cell.kind == 0 { cell.light } else { 0 },
        };
        let mut depths: Vec<SlotCount> = (0..9).map(|_| SlotCount::default()).collect();
        let mut bottom: Vec<SlotCount> = (0..4).map(|_| SlotCount::default()).collect();
        let (mut deep, mut air) = (SlotCount::default(), SlotCount::default());
        let mut air_nibbles: BTreeMap<u16, usize> = BTreeMap::new();
        for edge in edges {
            let Some(ground) = edge.ground else {
                continue;
            };
            let solid = |y: i32| {
                cell_at(edge.x, y, edge.z)
                    .filter(|cell| cell.is_solid() && !protected(*cell))
                    .map(normal)
            };
            for (k, slot) in (0i32..).zip(depths.iter_mut()) {
                if let Some(cell) = solid(ground - k) {
                    slot.add(cell);
                }
            }
            for k in 9..=30 {
                if let Some(cell) = solid(ground - k) {
                    deep.add(cell);
                }
            }
            for (y, slot) in (0i32..).zip(bottom.iter_mut()) {
                if let Some(cell) = solid(y) {
                    slot.add(cell);
                }
            }
            for up in 1..=8 {
                if let Some(cell) = cell_at(edge.x, ground + up, edge.z).filter(|c| c.kind == 0) {
                    air.add(normal(cell));
                    *air_nibbles.entry(cell.light & 0x0F).or_default() += 1;
                }
            }
        }
        for (k, slot) in depths.iter().enumerate() {
            out!("M6 depth {k}: {}", slot.line());
        }
        out!("M6 depths 9 to 30 (the deep cell): {}", deep.line());
        for (y, slot) in bottom.iter().enumerate() {
            out!("M6 y {y}: {}", slot.line());
        }
        let recipe = generator.recipe();
        out!(
            "M6 air 1 to 8 above the ground: {} cells, low nibbles {air_nibbles:?}; the recipe's \
             air light low nibble {} high bits {}",
            air.0.values().sum::<usize>(),
            recipe.air.light & 0x0F,
            recipe.air.light >> 4
        );
        out!(
            "M6 the recipe's kinds: depths {:?}, deep {}, bottom {:?}, from {} edge cells, \
             bottom layers {}",
            recipe.depths.map(|cell| cell.kind),
            recipe.deep.kind,
            recipe.bottom.map(|cell| cell.kind),
            recipe.sources,
            recipe.bottom_layers()
        );

        // M7: covered air (a solid above it) in the plaza's columns, by its light.
        let mut nibbles: BTreeMap<u16, usize> = BTreeMap::new();
        let mut high: BTreeMap<u16, usize> = BTreeMap::new();
        let mut open: BTreeMap<u16, usize> = BTreeMap::new();
        for column in set.columns() {
            for x in 0..16 {
                for z in 0..16 {
                    let mut covered = false;
                    for y in (0..256).rev() {
                        let Some(cell) = column.cell(x, y, z) else {
                            continue;
                        };
                        if cell.is_solid() {
                            covered = true;
                        } else if covered {
                            *nibbles.entry(cell.light & 0x0F).or_default() += 1;
                            *high.entry(cell.light >> 4).or_default() += 1;
                        } else {
                            *open.entry(cell.light & 0x0F).or_default() += 1;
                        }
                    }
                }
            }
        }
        let mut common: Vec<(u16, usize)> = high.iter().map(|(&h, &n)| (h, n)).collect();
        common.sort_by_key(|&(h, n)| (std::cmp::Reverse(n), h));
        common.truncate(6);
        out!(
            "M7 covered air: {} cells, low nibbles {nibbles:?}; {} distinct high bits, the most \
             common {common:?}; open air low nibbles {open:?}",
            nibbles.values().sum::<usize>(),
            high.len()
        );

        // M8: per plaza edge column, the cell columns the outside reaches without crossing one
        // that holds a protected cell.
        let mut reached_per_column = Vec::new();
        for column in set.columns() {
            let [ox, oz] = column.origin();
            let sides = [
                (set.generates([ox - 16, oz]), 0usize),
                (set.generates([ox + 16, oz]), 1),
                (set.generates([ox, oz - 16]), 2),
                (set.generates([ox, oz + 16]), 3),
            ];
            if sides.iter().all(|(open, _)| !open) {
                continue;
            }
            let free = |x: usize, z: usize| {
                (0..256).all(|y| column.cell(x, y, z).is_none_or(|cell| !protected(cell)))
            };
            let mut reached = [[false; 16]; 16];
            let mut queue = Vec::new();
            for &(open, side) in &sides {
                if !open {
                    continue;
                }
                for i in 0..16 {
                    let (x, z) = match side {
                        0 => (0, i),
                        1 => (15, i),
                        2 => (i, 0),
                        _ => (i, 15),
                    };
                    if !reached[x][z] && free(x, z) {
                        reached[x][z] = true;
                        queue.push((x, z));
                    }
                }
            }
            let mut next = 0;
            while let Some(&(x, z)) = queue.get(next) {
                next += 1;
                let steps = [
                    (x.wrapping_sub(1), z),
                    (x + 1, z),
                    (x, z.wrapping_sub(1)),
                    (x, z + 1),
                ];
                for (nx, nz) in steps {
                    if nx < 16 && nz < 16 && !reached[nx][nz] && free(nx, nz) {
                        reached[nx][nz] = true;
                        queue.push((nx, nz));
                    }
                }
            }
            reached_per_column.push(i32::try_from(queue.len()).unwrap_or(i32::MAX));
        }
        let total: i32 = reached_per_column.iter().sum();
        let mut buckets: BTreeMap<&str, usize> = BTreeMap::new();
        for &n in &reached_per_column {
            let bucket = match n {
                0 => "a 0",
                1..=63 => "b 1 to 63",
                64..=127 => "c 64 to 127",
                128..=191 => "d 128 to 191",
                192..=255 => "e 192 to 255",
                _ => "f 256",
            };
            *buckets.entry(bucket).or_default() += 1;
        }
        out!(
            "M8 plaza edge columns {}, cell columns reached from outside {total}; per column {}; \
             by size {buckets:?}",
            reached_per_column.len(),
            quantiles(&mut reached_per_column)
        );

        // M9: what lies in generated columns.
        let in_ground = changes
            .iter()
            .filter_map(|message| wire::MapdataBlockChange::from_raw(message).ok())
            .filter(|change| {
                set.generates(column_origin(
                    change.chunk_x.unwrap_or(0),
                    change.chunk_z.unwrap_or(0),
                ))
            })
            .count();
        let updates: usize = messages
            .iter()
            .filter_map(|message| typed_column(message).ok())
            .map(|data| updates_in(block_entity_overrides(&data).as_ref()))
            .sum::<usize>()
            + file
                .iter()
                .flat_map(|file| file.columns.iter())
                .map(|column| updates_in(column.block_entities.as_ref()))
                .sum::<usize>();
        let spawned_in_ground = spawns
            .iter()
            .filter(|origin| origin.is_some_and(|origin| set.generates(origin)))
            .count();
        let without = spawns.iter().filter(|origin| origin.is_none()).count();
        out!(
            "M9 block changes in generated ground {in_ground} of {}; block-entity updates left out \
             {} of {updates}; spawn-burst entities in generated columns {spawned_in_ground} of {} \
             ({without} name no cell)",
            changes.len(),
            summary.block_entities_left_out,
            spawns.len()
        );

        // M10: the plaza's chunks per height.
        /// One height's chunks of the plaza.
        #[derive(Default)]
        struct Height {
            cells: usize,
            empty: usize,
            records: usize,
            colours: HashSet<u32>,
            words: HashSet<u32>,
        }
        let mut heights: BTreeMap<usize, Height> = BTreeMap::new();
        for column in set.columns() {
            let kiwi = column.to_kiwi(false, &[]);
            for (k, chunk) in kiwi.chunks.iter().enumerate() {
                let row = heights.entry(k).or_default();
                if chunk.cells.is_some() {
                    row.cells += 1;
                } else {
                    row.empty += 1;
                }
                if !chunk.has_no_records() {
                    row.records += 1;
                }
                let parts = chunk.fixed_parts();
                row.colours.insert(parts.colour);
                row.words.insert(parts.word);
            }
        }
        for (k, row) in &heights {
            out!(
                "M10 chunk {k}: {} with cells, {} without, {} with records; {} distinct colours, \
                 {} distinct words",
                row.cells,
                row.empty,
                row.records,
                row.colours.len(),
                row.words.len()
            );
        }

        // M12: the tint at the chunks' corners (trove_world::TintField): plaza chunks side by
        // side and stacked that agree at their shared corners, and the generated ground's side of
        // every plaza face against it.
        /// A chunk corner's bits along x, y and z.
        type Bits = (usize, usize, usize);
        let corner = |floats: &[f32; 16], field: usize, bits: Bits| {
            floats[field * 8 + bits.0 * 4 + bits.1 * 2 + bits.2].to_bits()
        };
        // The corners of a face, (bits on this side, bits on the other) for both fields: along
        // axis 0 (x), 1 (y) or 2 (z).
        let face = |axis: usize| -> Vec<(Bits, Bits)> {
            let mut pairs = Vec::new();
            for a in 0..2 {
                for b in 0..2 {
                    let (near, far) = match axis {
                        0 => ((1, a, b), (0, a, b)),
                        1 => ((a, 1, b), (a, 0, b)),
                        _ => ((a, b, 1), (a, b, 0)),
                    };
                    pairs.push((near, far));
                }
            }
            pairs
        };
        let agree = |near: &[f32; 16], far: &[f32; 16], axis: usize| {
            face(axis)
                .iter()
                .all(|&(n, f)| (0..2).all(|field| corner(near, field, n) == corner(far, field, f)))
        };
        let (mut sideways, mut sideways_agree, mut stacked, mut stacked_agree) = (0, 0, 0, 0);
        let (mut faces, mut generated_agree) = (0, 0);
        let mut plaza_origins: Vec<[i32; 2]> = set.columns().map(|c| c.origin()).collect();
        plaza_origins.sort_unstable();
        for &origin in &plaza_origins {
            let column = set.column(origin).unwrap();
            for k in 0..16 {
                let floats = column.chunk_floats(k).unwrap();
                if let Some(above) = column.chunk_floats(k + 1) {
                    stacked += 1;
                    stacked_agree += usize::from(agree(&floats, &above, 1));
                }
                for (axis, step) in [(0, [COLUMN_EDGE, 0]), (2, [0, COLUMN_EDGE])] {
                    let next = [origin[0] + step[0], origin[1] + step[1]];
                    let back = [origin[0] - step[0], origin[1] - step[1]];
                    if let Some(neighbour) = set.column(next) {
                        sideways += 1;
                        let theirs = neighbour.chunk_floats(k).unwrap();
                        sideways_agree += usize::from(agree(&floats, &theirs, axis));
                    }
                    if set.generates(next) {
                        faces += 1;
                        let theirs = generator.column(next).unwrap().chunk_floats(k).unwrap();
                        generated_agree += usize::from(agree(&floats, &theirs, axis));
                    }
                    if set.generates(back) {
                        faces += 1;
                        let theirs = generator.column(back).unwrap().chunk_floats(k).unwrap();
                        generated_agree += usize::from(agree(&theirs, &floats, axis));
                    }
                }
            }
        }
        out!(
            "M12 plaza chunks agreeing at their shared corners: side by side {sideways_agree} of \
             {sideways}, stacked {stacked_agree} of {stacked}"
        );
        out!(
            "M12 plaza chunk faces against generated ground: {faces}, the generated side agreeing \
             {generated_agree}"
        );

        // The cost (U9): the model, the terrain and the columns around the spawn.
        let blocks = crate::world::tables::placeholder();
        let terrain = model.terrain(&blocks.blocks).unwrap();
        let started = std::time::Instant::now();
        let encoded = warm(&terrain, Some(STREAM_RADIUS)).unwrap();
        out!(
            "cost: the model in {:.2} s; {encoded} encodings within {STREAM_RADIUS} blocks of \
             the spawn in {:.2} s",
            built.as_secs_f64(),
            started.elapsed().as_secs_f64()
        );
        use trove_world::TerrainGenerator;
        out!("spawn height {}", terrain.spawn().y);
        lines
    }

    #[test]
    fn the_plaza_measurements_run_on_a_synthetic_hub() {
        use crate::world::content::spawns::testing::base64;
        // A shared entry file of the synthetic hub: the plaza at (48, 64), a manifest that lists
        // (96, 96) too, which no source holds, a block change and a spawned entity in generated
        // ground and in the plaza each.
        let line = |phase: &str, message: &RawMessage, subst: &str| {
            format!(
                r#"{{"type":"message","phase":"{phase}","type_id":"0x{:08X}","bytes":"{}","subst":[{subst}]}}"#,
                message.type_id,
                base64(&message.encode().unwrap())
            )
        };
        let mut entry = sample_entry();
        entry[2] = plaza_message(48, 64);
        let manifest =
            protocol::column_manifest(&[(48, 48), (64, 48), (48, 64), (64, 64), (96, 96)]);
        let change = |corner| {
            let cell = protocol::CellOverride {
                cell: 5,
                kind: 3,
                data: 0x0001_0203,
                light: 0,
            };
            protocol::block_change(corner, &[cell])
        };
        let spawn = |x, z| {
            wire::WorldSpawnEntity {
                entity_id: Some(9_000),
                entity: Bytes::from_static(&[0x04, 0x02]),
                cell_x: Some(x),
                cell_y: Some(32),
                cell_z: Some(z),
                ..wire::WorldSpawnEntity::default()
            }
            .to_raw()
        };
        let world = RawMessage {
            type_id: wire::WorldData::TYPE_ID,
            fields: vec![RawField::int(0, -81_000)],
        };
        let loaded = RawMessage {
            type_id: wire::WorldLocalPlayerLoaded::TYPE_ID,
            fields: vec![RawField::uint(0, 424_242)],
        };
        let mut lines = vec![
            r#"{"type":"meta","format":"troveps-world-entry/2","own_entity":424242,"own_entity_source":"built","complete":true,"missing":[]}"#
                .to_owned(),
            line("map_data", &manifest, ""),
        ];
        lines.extend(entry.iter().map(|message| line("map_data", message, "")));
        lines.push(line("map_data", &change([64, 32, 48]), ""));
        lines.push(line("map_data", &change([48, 32, 64]), ""));
        lines.push(line("world_data", &world, r#"{"field":0,"kind":"world"}"#));
        lines.push(line("world_data", &spawn(64, 48), ""));
        lines.push(line("world_data", &spawn(48, 64), ""));
        let mut own = line("player_loaded", &loaded, r#"{"field":0,"kind":"entity"}"#);
        own.pop();
        own.push_str(r#","own_entity":"built"}"#);
        lines.push(own);
        lines.push(format!(
            r#"{{"type":"end","messages":{},"bytes":0}}"#,
            lines.len() - 1
        ));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("entry.world-shared.jsonl");
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        let content = crate::world::content::CapturedEntryContent::load(&path).unwrap();

        let out = plaza_measurements(content, Some(&pinned_file()));
        let text = out.join("\n");
        println!("{text}");
        for wanted in [
            "M1 ", "M2 ", "M3 ", "M4 ", "M5 ", "M6 ", "M7 ", "M8 ", "M9 ", "M10 ", "M12 ", "cost: ",
        ] {
            assert!(
                out.iter().any(|l| l.starts_with(wanted)),
                "{wanted}\n{text}"
            );
        }
        for wanted in [
            "M4 manifest origins: 0 taken from the file, 1 no source holds",
            "M1 entry columns, owner applied, not 0, protected cells true: 1",
            "M1 entry columns, owner not, protected cells false: 3",
            "M1 file columns at an entry origin, left out: 1",
            "M2 2 protected components; the spawn's column is protected",
            "M2 plaza columns with a neighbour origin the capture lacks: 1 of 1",
            "M3 holes kept 0, box 1 by 1 columns, plaza columns 1, entry columns generated 3",
            "M5 edge cells 60, with ground 0",
            "M8 plaza edge columns 1, cell columns reached from outside 0",
            "M9 block changes in generated ground 1 of 2",
            "spawn-burst entities in generated columns 1 of 2 (0 name no cell)",
        ] {
            assert!(text.contains(wanted), "{wanted}\n{text}");
        }
    }
}
