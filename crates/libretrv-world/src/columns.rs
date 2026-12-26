//! Map columns ([`ColumnData`], [`ColumnSet`]) and the terrain read from them ([`ColumnTerrain`]):
//! the cells of the columns a world entry sends where it has them, and a generated column
//! everywhere else.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::hash::BuildHasherDefault;
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError, RwLock};
use std::time::{Duration, Instant};

use libretrv_content::kiwi::{self, Anchor, Cell, ChunkCells, KiwiChunk, KiwiColumn};
use libretrv_content::tables::PlacementMaterial;

use crate::adventure::AdventureGround;
use crate::adventure::lots::{LOT_BASE, LOT_DEPTH};
use crate::block::{Block, BlockCatalog, BlockId};
use crate::block_kinds::{self, CellClass};
use crate::delves::ground::DelveGround;
use crate::error::WorldError;
use crate::geode::ground::CaveGround;
use crate::geom::{BlockPos, Position};
use crate::ground_pool::{GroundPool, Need};
use crate::light::{self, Around, Shade};
use crate::pads::Pads;
use crate::provisional;
use crate::terrain::TerrainGenerator;
use crate::worldgen::{GenSettings, Generator, PlazaSummary, TintField, plaza};

/// Blocks along each horizontal edge of a map column (16, the chunk edge of `kiwic`).
pub const COLUMN_EDGE: i32 = kiwi::CHUNK_EDGE as i32;

/// Height of a map column, from y 0 (16 chunks of 16).
pub const COLUMN_HEIGHT: i32 = kiwi::COLUMN_HEIGHT as i32;

pub(crate) const COLUMN_CELLS: usize = (COLUMN_EDGE * COLUMN_EDGE * COLUMN_HEIGHT) as usize;

/// Chunks of one map column, bottom first.
const CHUNKS: usize = kiwi::COLUMN_CHUNKS;

const CHUNK_CELLS: usize = kiwi::CHUNK_CELLS;

/// A block entity on a column's cell: the cell's column index and the entity's binfab body.
pub(crate) type CellBody = (u32, Arc<[u8]>);

/// Wire bit 30 of a cell's data word: the client damages no cell that has it
/// (the third gate). Only map data sets it; the
/// hub's plaza holds it.
pub const PROTECTED_CELL_BIT: u32 = 0x4000_0000;

/// Wire bit 29 of a cell's data word: the cell gives no item when it breaks. The client's drop
/// stops at it and throws no cube (`FUN_140584cd0`, stored bit 0.1 for the bit order), and the
/// official server gives nothing.
pub const NO_ITEM_CELL_BIT: u32 = 0x2000_0000;

/// The kinds whose every cell in the official worlds carries [`NO_ITEM_CELL_BIT`];
/// dirt, grass, stone, sand, the trees' kind 21, ore and plants
/// are none of them.
pub const MARKED_KINDS: [u16; 30] = [
    4, 7, 10, 11, 18, 23, 29, 50, 51, 54, 55, 56, 59, 76, 79, 82, 92, 94, 105, 121, 150, 151, 152,
    153, 154, 155, 156, 158, 174, 177,
];

/// A generated cell as the official worlds hold one of its kind: with [`NO_ITEM_CELL_BIT`] when
/// its kind is one of [`MARKED_KINDS`], as it is otherwise.
#[must_use]
pub fn marked_cell(cell: Cell) -> Cell {
    if MARKED_KINDS.contains(&cell.kind) {
        Cell {
            data: cell.data | NO_ITEM_CELL_BIT,
            ..cell
        }
    } else {
        cell
    }
}

/// The marks among `marks` ([`NO_ITEM_CELL_BIT`], [`PROTECTED_CELL_BIT`]) that a structure's
/// stamp gives its cell of `kind`. The stamp is a dungeon's, a shrine's or a point of
/// interest's. It gives all of them, but none to the ore ([`block_kinds::RESOURCE_KIND`]). The
/// ore stays breakable and gives its ore as the ground's does.
#[must_use]
pub(crate) fn stamp_marks(kind: u16, marks: u32) -> u32 {
    if kind == block_kinds::RESOURCE_KIND {
        0
    } else {
        marks
    }
}

/// The block kind of the hub's plaza: hardness 500, above the block tool's power of
/// 300.
pub const HARD_PLAZA_KIND: u16 = 23;

/// Whether the client damages a cell no tool can: wire bit 30 in its data word or the plaza's
/// kind 23.
pub(crate) fn is_protected_cell(cell: Cell) -> bool {
    cell.kind == HARD_PLAZA_KIND || cell.data & PROTECTED_CELL_BIT != 0
}

/// What the open variant makes of [`HARD_PLAZA_KIND`]: the player colour block, hardness
/// 200; it takes its colour from data bits 0 to 23, as kind 23 does.
pub const OPEN_PLAZA_KIND: u16 = 24;

/// The light of open air: sky light 15 in the low nibble (seen in most air
/// cells).
pub const SKY_LIGHT: u16 = 0x0F;

/// The light of a cell that holds a block: 0.
pub const SOLID_LIGHT: u16 = 0;

/// Air as a map cell: kind 0 with sky light. A chunk without cells holds it everywhere.
pub const AIR_CELL: Cell = Cell {
    kind: 0,
    data: 0,
    light: SKY_LIGHT,
};

/// Offset of a chunk's cell count in its fixed part, which is not 0 exactly when the chunk has
/// cells.
const CELL_COUNT: usize = kiwi::FIXED_CELLS_WORD;

/// The minimum corner `(x, z)` of the map column holding the block column at `(x, z)`.
pub fn column_origin(x: i32, z: i32) -> [i32; 2] {
    [
        x.div_euclid(COLUMN_EDGE) * COLUMN_EDGE,
        z.div_euclid(COLUMN_EDGE) * COLUMN_EDGE,
    ]
}

/// A cell as the open variant of the protection switch holds it: wire bit 30 cleared, kind 23
/// turned into kind 24, the rest as it was (for what each gate tests; the open variant is
/// trvd's own).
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
        // The kept classes hold for both variants ([`ColumnTerrain::class_at`]).
        debug_assert_eq!(CellClass::of(kind), CellClass::of(OPEN_PLAZA_KIND));
        OPEN_PLAZA_KIND
    } else {
        kind
    }
}

/// The map cell a block of `material` is; the one place of this guess. `None` when the block
/// type does not fit a cell kind.
#[must_use]
pub fn material_cell(material: PlacementMaterial) -> Option<Cell> {
    let kind = u16::try_from(material.block_type)
        .ok()
        .filter(|&k| k != 0)?;
    let value = u32::try_from(material.value).unwrap_or_default() & 0x00FF_FFFF;
    Some(Cell {
        kind,
        data: value,
        light: SOLID_LIGHT,
    })
}

/// The map cell of `block`: [`AIR_CELL`], or its material's cell ([`material_cell`]). `None` for
/// a block whose catalog entry has no material.
#[must_use]
pub fn block_cell(blocks: &BlockCatalog, block: Block) -> Option<Cell> {
    match block {
        Block::Air => Some(AIR_CELL),
        Block::Palette(id) => material_cell(blocks.material(id)?),
    }
}

/// The index of the cell at column-local `(x, y, z)`: `y * 256 + z * 16 + x`, the order of the
/// column's chunks one after the other. `None` outside the column.
#[must_use]
pub fn column_index(x: usize, y: usize, z: usize) -> Option<u32> {
    let edge = kiwi::CHUNK_EDGE;
    (x < edge && z < edge && y < kiwi::COLUMN_HEIGHT)
        .then(|| u32::try_from((y * edge + z) * edge + x).ok())
        .flatten()
}

/// The index in the map column at `origin` of the cell at `pos` ([`column_index`]), `None` outside
/// the column.
pub(crate) fn index_in_column(origin: [i32; 2], pos: BlockPos) -> Option<u32> {
    let [x, y, z] = pos.to_i64();
    column_index(
        usize::try_from(x - i64::from(origin[0])).ok()?,
        usize::try_from(y).ok()?,
        usize::try_from(z - i64::from(origin[1])).ok()?,
    )
}

/// The cell of the map column at `origin` at the index `index` ([`index_in_column`]).
pub(crate) fn pos_in_column(origin: [i32; 2], index: u32) -> BlockPos {
    let edge = COLUMN_EDGE as u32;
    // x and z under 16, y under 2^24: each fits an i32.
    let [x, y, z] = [index % edge, index / (edge * edge), index / edge % edge].map(|v| v as i32);
    BlockPos::new(origin[0] + x, y, origin[1] + z)
}

/// One cell a captured column's field 3 sets: in chunk `chunk` (its override struct's place in
/// field 3, from the bottom), the cell `index` (`y * 256 + z * 16 + x` inside the chunk) holds
/// `cell`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColumnOverride {
    /// The chunk, 0 at the bottom.
    pub chunk: usize,
    /// The cell inside the chunk, below 4,096.
    pub index: u16,
    /// What it holds.
    pub cell: Cell,
}

/// One chunk of a [`KiwiShell`].
#[derive(Clone, PartialEq, Eq)]
struct ShellChunk {
    version: u32,
    fixed: [u8; kiwi::CHUNK_FIXED_LEN],
    /// Whether the chunk was read with cells.
    cells: bool,
    /// Its records, as read (the two counts included).
    tail: Vec<u8>,
}

/// A map column without its cells: the header and, per chunk, the fixed part and the records,
/// kept verbatim.
#[derive(Clone, PartialEq, Eq)]
pub struct KiwiShell {
    version: u32,
    stamp: u32,
    reserved: u32,
    anchors: Vec<Anchor>,
    anchor_pad: [u8; 4],
    chunks: Vec<ShellChunk>,
}

impl fmt::Debug for KiwiShell {
    // Counts only: the records hold bytes of a capture.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KiwiShell")
            .field("stamp", &self.stamp)
            .field("anchors", &self.anchors.len())
            .field("chunks_with_records", &self.chunks_with_records())
            .finish_non_exhaustive()
    }
}

impl KiwiShell {
    fn of(column: &KiwiColumn) -> Self {
        Self {
            version: column.version,
            stamp: column.stamp,
            reserved: column.reserved,
            anchors: column.anchors.clone(),
            anchor_pad: column.anchor_pad,
            chunks: column
                .chunks
                .iter()
                .map(|chunk| ShellChunk {
                    version: chunk.version,
                    fixed: chunk.fixed,
                    cells: chunk.cells.is_some(),
                    tail: chunk.tail.clone(),
                })
                .collect(),
        }
    }

    /// The column's anchors.
    pub fn anchors(&self) -> &[Anchor] {
        &self.anchors
    }

    /// The header's stamp (meaning unknown).
    pub fn stamp(&self) -> u32 {
        self.stamp
    }

    /// How many chunks hold records (block entities or entities).
    pub(crate) fn chunks_with_records(&self) -> usize {
        self.chunks
            .iter()
            .filter(|chunk| chunk.tail != kiwi::NO_RECORDS)
            .count()
    }
}

/// The cells of one chunk with cells, kept small: most chunks hold few distinct cells.
#[derive(Clone, PartialEq, Eq)]
enum ChunkStore {
    /// One cell everywhere.
    Uniform(Cell),
    /// Each cell an index into `palette`, `bits` wide, packed into `words` from the low bits up.
    Paletted {
        palette: Box<[Cell]>,
        bits: u32,
        words: Box<[u64]>,
    },
    /// As the chunk stores them, for a chunk of so many distinct cells that a palette saves
    /// nothing.
    Plain(Box<ChunkCells>),
}

impl ChunkStore {
    fn pack(cells: &ChunkCells) -> Self {
        let mut palette = Palette::default();
        let mut indices: Vec<u16> = Vec::with_capacity(CHUNK_CELLS);
        let mut last = None;
        for i in 0..CHUNK_CELLS {
            let cell = cells.get(i).unwrap_or_default();
            // Runs of one cell are the most common.
            let id = match last {
                Some((was, id)) if was == cell => id,
                _ => palette.id(cell),
            };
            last = Some((cell, id));
            indices.push(id);
        }
        let palette = palette.cells;
        if let [only] = palette.as_slice() {
            return Self::Uniform(*only);
        }
        let bits = [1u32, 2, 4, 8, 16]
            .into_iter()
            .find(|&bits| palette.len() <= 1 << bits)
            .unwrap_or(16);
        let size = palette.len() * std::mem::size_of::<Cell>() + CHUNK_CELLS * bits as usize / 8;
        if size >= kiwi::CELLS_LEN {
            return Self::Plain(Box::new(cells.clone()));
        }
        let per_word = 64 / bits as usize;
        let mut words = vec![0u64; CHUNK_CELLS.div_ceil(per_word)];
        for (i, &id) in indices.iter().enumerate() {
            // `i % per_word` is below 64.
            words[i / per_word] |= u64::from(id) << ((i % per_word) as u32 * bits);
        }
        Self::Paletted {
            palette: palette.into(),
            bits,
            words: words.into(),
        }
    }

    fn get(&self, index: usize) -> Cell {
        match self {
            Self::Uniform(cell) => *cell,
            Self::Paletted {
                palette,
                bits,
                words,
            } => {
                let per_word = (64 / bits) as usize;
                let word = words.get(index / per_word).copied().unwrap_or(0);
                let id = (word >> ((index % per_word) as u32 * bits)) & ((1u64 << bits) - 1);
                usize::try_from(id)
                    .ok()
                    .and_then(|id| palette.get(id))
                    .copied()
                    .unwrap_or_default()
            }
            Self::Plain(cells) => cells.get(index).unwrap_or_default(),
        }
    }

    /// Its cells' classes ([`ChunkClasses`]), one for the chunk where its palette's cells share it.
    fn classes(&self) -> ChunkClasses {
        let class = |cell: Cell| CellClass::of(cell.kind);
        let one = match self {
            Self::Uniform(cell) => Some(class(*cell)),
            Self::Paletted { palette, .. } => {
                let first = palette.first().map_or(CellClass::Free, |&cell| class(cell));
                palette
                    .iter()
                    .all(|&cell| class(cell) == first)
                    .then_some(first)
            }
            Self::Plain(cells) => {
                let first = class(cells.get(0).unwrap_or_default());
                (0..CHUNK_CELLS)
                    .all(|i| class(cells.get(i).unwrap_or_default()) == first)
                    .then_some(first)
            }
        };
        one.map_or_else(
            || ChunkClasses::packed(|i| class(self.get(i))),
            ChunkClasses::Uniform,
        )
    }

    fn unpack(&self) -> ChunkCells {
        match self {
            Self::Uniform(cell) => ChunkCells::filled(*cell),
            Self::Plain(cells) => (**cells).clone(),
            Self::Paletted { .. } => {
                let mut cells = ChunkCells::filled(Cell::default());
                for i in 0..CHUNK_CELLS {
                    cells.set(i, self.get(i));
                }
                cells
            }
        }
    }

    /// Whether a cell passes `test`: a palette holds the chunk's distinct cells, each used.
    fn any(&self, test: &dyn Fn(Cell) -> bool) -> bool {
        match self {
            Self::Uniform(cell) => test(*cell),
            Self::Paletted { palette, .. } => palette.iter().any(|&cell| test(cell)),
            Self::Plain(cells) => (0..CHUNK_CELLS).any(|i| cells.get(i).is_some_and(test)),
        }
    }

    /// Each of its cells through `f`, in index order ([`ChunkCells::index`]), onto `out`: `f`
    /// called once a distinct cell where a palette holds them.
    fn map_onto<T: Copy>(&self, f: &dyn Fn(Cell) -> T, out: &mut Vec<T>) {
        match self {
            Self::Uniform(cell) => out.extend(std::iter::repeat_n(f(*cell), CHUNK_CELLS)),
            Self::Paletted {
                palette,
                bits,
                words,
            } => {
                let mapped: Vec<T> = palette.iter().map(|&cell| f(cell)).collect();
                let unknown = f(Cell::default());
                // `bits` divides 64 and a word's cells divide the chunk's (`pack`).
                for &word in words.iter() {
                    for k in 0..64 / bits {
                        let id = (word >> (k * bits)) & ((1u64 << bits) - 1);
                        let id = usize::try_from(id).unwrap_or(usize::MAX);
                        out.push(mapped.get(id).copied().unwrap_or(unknown));
                    }
                }
            }
            Self::Plain(cells) => {
                out.extend((0..CHUNK_CELLS).map(|i| f(cells.get(i).unwrap_or_default())));
            }
        }
    }

    /// How many cells pass `test`.
    fn count(&self, test: &dyn Fn(Cell) -> bool) -> usize {
        match self {
            Self::Uniform(cell) => {
                if test(*cell) {
                    CHUNK_CELLS
                } else {
                    0
                }
            }
            _ => (0..CHUNK_CELLS).filter(|&i| test(self.get(i))).count(),
        }
    }
}

/// A chunk's distinct cells in the order they first come, each with its id, its index
/// ([`ChunkStore::pack`]): looked up one by one while few, by a map past [`Palette::FEW`].
#[derive(Default)]
struct Palette {
    cells: Vec<Cell>,
    ids: HashMap<Cell, u16, BuildHasherDefault<CellHasher>>,
}

impl Palette {
    /// The cells looked up one by one.
    const FEW: usize = 16;

    /// The id of `cell`, a new one the first time.
    fn id(&mut self, cell: Cell) -> u16 {
        let found = if self.cells.len() <= Self::FEW {
            self.cells.iter().position(|&known| known == cell)
        } else {
            self.ids.get(&cell).map(|&id| usize::from(id))
        };
        // At most 4,096 distinct cells, so an id fits.
        let id = |at: usize| u16::try_from(at).unwrap_or(u16::MAX);
        if let Some(at) = found {
            return id(at);
        }
        self.cells.push(cell);
        if self.cells.len() > Self::FEW {
            if self.ids.is_empty() {
                self.ids = (self.cells.iter().enumerate())
                    .map(|(at, &cell)| (cell, id(at)))
                    .collect();
            } else {
                self.ids.insert(cell, id(self.cells.len() - 1));
            }
        }
        id(self.cells.len() - 1)
    }
}

/// The hasher of [`Palette`]'s map: a multiply and a rotation a word (std's default hasher took
/// a tenth of a generated column's time).
#[derive(Default)]
struct CellHasher(u64);

impl std::hash::Hasher for CellHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.write_u64(u64::from(byte));
        }
    }

    fn write_u16(&mut self, value: u16) {
        self.write_u64(u64::from(value));
    }

    fn write_u32(&mut self, value: u32) {
        self.write_u64(u64::from(value));
    }

    fn write_u64(&mut self, value: u64) {
        self.0 = (self.0.rotate_left(5) ^ value).wrapping_mul(0x517C_C1B7_2722_0A95);
    }
}

/// The classes of one chunk's cells ([`CellClass`]): one for the chunk, or two bits a cell in
/// index order, from the low bits up.
enum ChunkClasses {
    Uniform(CellClass),
    Packed(Box<[u64; CHUNK_CELLS / 32]>),
}

impl ChunkClasses {
    /// The classes `class` gives each cell index.
    fn packed(class: impl Fn(usize) -> CellClass) -> Self {
        let mut words = Box::new([0u64; CHUNK_CELLS / 32]);
        for i in 0..CHUNK_CELLS {
            words[i / 32] |= (class(i) as u64) << (i % 32 * 2);
        }
        Self::Packed(words)
    }

    fn get(&self, index: usize) -> CellClass {
        match self {
            Self::Uniform(class) => *class,
            Self::Packed(words) => {
                let word = words.get(index / 32).copied().unwrap_or(0);
                CellClass::ALL[(word >> (index % 32 * 2)) as usize & 3]
            }
        }
    }
}

/// The classes of a map column's cells ([`ColumnData::classes`]), kept by its terrain
/// ([`ColumnTerrain::class_at`]), and whether a cell's kind refuses a walk
/// ([`block_kinds::refuses_walk`]).
pub(crate) struct ColumnClasses(Vec<ChunkClasses>, bool);

/// A terrain's columns' classes by where they are kept, at most tuning.yaml's
/// `caches.kept_class_columns`.
type KeptClasses = crate::kept::Kept<ClassKey, Arc<ColumnClasses>>;

/// What a terrain keeps to light its columns by their neighbours ([`crate::light`]).
#[derive(Default)]
struct KeptShades {
    /// What each column's blocks do to light, `None` for a column that cannot be made; made once,
    /// by the first thread to ask.
    shades: crate::kept::Kept<[i32; 2], ShadeSlot>,
    /// The columns of generated ground made for their shade, until they are encoded themselves.
    made: crate::kept::Kept<[i32; 2], ColumnData>,
}

type ShadeSlot = Arc<OnceLock<Option<Arc<Shade>>>>;

impl KeptShades {
    /// How many columns' shades a terrain keeps, some 10 KB each, and how many columns whole.
    const CAPS: [usize; 2] = [768, 192];
}

/// The edits of the columns beside one: each column's place in [`Around`] and its edited cells.
pub(crate) type Beside = [(usize, Vec<(u32, Cell)>)];

/// Where a terrain keeps a column's classes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ClassKey {
    /// The flat column beyond a map's, whose classes serve every origin it fills.
    Flat,
    /// The column at this origin.
    Column([i32; 2]),
}

impl ColumnClasses {
    /// The class of the cell at column-local `x`, `z` (0 to 15) and height `y` (0 to 255), as
    /// [`ColumnData::cell`] gives its cell; `None` outside the column.
    pub(crate) fn get(&self, x: usize, y: usize, z: usize) -> Option<CellClass> {
        let edge = kiwi::CHUNK_EDGE;
        let index = ChunkCells::index(x, y % edge, z)?;
        Some(self.0.get(y / edge)?.get(index))
    }

    /// Which of the `count` cells from height `y` up at column-local `x`, `z`, at most 128, a walk
    /// does not stand on ([`CellClass::walk_solid`]): a bit each, the lowest first. `None` where
    /// one lies outside the column.
    pub(crate) fn free_cells(&self, x: usize, y: usize, z: usize, count: usize) -> Option<u128> {
        let edge = kiwi::CHUNK_EDGE;
        // A layer's cells fill whole words, so that a cell lies in the same bits at each height.
        let (index, layer) = (ChunkCells::index(x, 0, z)?, edge * edge / 32);
        let (word, shift) = (index / 32, index % 32 * 2);
        let mut free = 0;
        for y in (y..y + count).rev() {
            let solid = match self.0.get(y / edge)? {
                ChunkClasses::Uniform(class) => class.walk_solid(),
                ChunkClasses::Packed(words) => {
                    let bits = words.get(y % edge * layer + word)? >> shift & 3;
                    CellClass::ALL[bits as usize].walk_solid()
                }
            };
            free = free << 1 | u128::from(!solid);
        }
        Some(free)
    }

    /// Whether a cell's kind refuses a walk's step onto it ([`block_kinds::refuses_walk`]).
    pub fn refuses_walk(&self) -> bool {
        self.1
    }

    /// The class of the cell at block `pos` of the column at `origin`, which holds it.
    pub(crate) fn at(&self, origin: [i32; 2], pos: BlockPos) -> Option<CellClass> {
        let y = usize::try_from(pos.y).ok()?;
        let x = usize::try_from(pos.x - origin[0]).ok()?;
        let z = usize::try_from(pos.z - origin[1]).ok()?;
        self.get(x, y, z)
    }
}

/// One map column as the model holds it: where it lies, its shell, its cells
/// (`None` for a chunk without cells, which holds [`AIR_CELL`] everywhere), and its owner,
/// `WORLD_MAP_DATA` fields 4 and 5.
#[derive(Clone)]
pub struct ColumnData {
    origin: [i32; 2],
    shell: KiwiShell,
    cells: Vec<Option<ChunkStore>>,
    owner: Option<u64>,
    apply_owner: bool,
    captured: bool,
    /// Whether its cells hold their light: a captured column's as it came. Another is lit as it is
    /// encoded ([`crate::light`]).
    lit: bool,
}

impl fmt::Debug for ColumnData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ColumnData")
            .field("origin", &self.origin)
            .field(
                "chunks_with_cells",
                &self.cells.iter().filter(|c| c.is_some()).count(),
            )
            .field("owner", &self.owner.is_some())
            .field("apply_owner", &self.apply_owner)
            .field("captured", &self.captured)
            .finish_non_exhaustive()
    }
}

/// Refuses an origin that is not a multiple of 16 on both axes.
fn check_origin(origin: [i32; 2]) -> Result<(), WorldError> {
    if origin.iter().any(|v| v.rem_euclid(COLUMN_EDGE) != 0) {
        return Err(WorldError::InvalidContent(format!(
            "a map column's origin {},{} is not a multiple of {COLUMN_EDGE}",
            origin[0], origin[1]
        )));
    }
    Ok(())
}

impl ColumnData {
    /// The column at `origin` (its minimum corner, a multiple of 16 on both axes) from a decoded
    /// `kiwid` and the field-3 `overrides` it came with, which are applied over its cells as the
    /// client applies them.
    pub fn from_kiwi(
        origin: [i32; 2],
        column: &KiwiColumn,
        overrides: &[ColumnOverride],
        owner: Option<u64>,
        apply_owner: bool,
    ) -> Result<Self, WorldError> {
        check_origin(origin)?;
        if column.chunks.len() != CHUNKS {
            return Err(WorldError::InvalidContent(format!(
                "a map column has {} chunks, not {CHUNKS}",
                column.chunks.len()
            )));
        }
        if let Some(bad) = overrides
            .iter()
            .find(|o| o.chunk >= CHUNKS || usize::from(o.index) >= CHUNK_CELLS)
        {
            return Err(WorldError::InvalidContent(format!(
                "a map column's override names cell {} of chunk {}, outside the column",
                bad.index, bad.chunk
            )));
        }
        let mut by_chunk: BTreeMap<usize, Vec<&ColumnOverride>> = BTreeMap::new();
        for o in overrides {
            by_chunk.entry(o.chunk).or_default().push(o);
        }
        let cells = column
            .chunks
            .iter()
            .enumerate()
            .map(|(k, chunk)| match by_chunk.get(&k) {
                None => chunk.cells.as_ref().map(ChunkStore::pack),
                Some(set) => {
                    let mut cells = chunk
                        .cells
                        .clone()
                        .unwrap_or_else(|| ChunkCells::filled(AIR_CELL));
                    for o in set {
                        cells.set(usize::from(o.index), o.cell);
                    }
                    Some(ChunkStore::pack(&cells))
                }
            })
            .collect();
        Ok(Self {
            origin,
            shell: KiwiShell::of(column),
            cells,
            owner,
            apply_owner,
            captured: true,
            lit: true,
        })
    }

    /// The column of generated ground at `origin` whose blob without edits is `blob`
    /// ([`ColumnData::encode`]), its chunks' cells unpacked as [`ColumnData::generated_below`]
    /// keeps them.
    fn of_blob(origin: [i32; 2], blob: &[u8]) -> Result<Self, WorldError> {
        let bad = |error: kiwi::KiwiError| {
            WorldError::InvalidContent(format!("a kept map column does not decode: {error}"))
        };
        let column = kiwi::inflate_column(blob).map_err(bad)?;
        let column = KiwiColumn::decode(&column).map_err(bad)?;
        let shell = KiwiShell::of(&column);
        let unpacked = |cells| ChunkStore::Plain(Box::new(cells));
        let cells = column.chunks.into_iter().map(|chunk| chunk.cells);
        Ok(Self {
            origin,
            shell,
            cells: cells.map(|cells| cells.map(unpacked)).collect(),
            owner: None,
            apply_owner: false,
            captured: false,
            lit: false,
        })
    }

    /// A column that came from no capture, at `origin`, whose cell at column-local `(x, y, z)` is
    /// `cell(x, y, z)`, with a shell from `template`, its corners from `tint`
    /// ([`TintField::chunk_floats`]) when given; it has no owner.
    pub fn generated(
        origin: [i32; 2],
        template: &ShellTemplate,
        tint: Option<&TintField>,
        cell: impl Fn(usize, usize, usize) -> Cell,
    ) -> Result<Self, WorldError> {
        Self::generate(
            origin,
            template,
            tint,
            None,
            COLUMN_HEIGHT - 1,
            ChunkStore::pack,
            cell,
        )
    }

    /// [`ColumnData::generated`] for a delve's ground (`crate::delves::ground`). Each chunk's
    /// sixteen floats and colour varint are as `kept.chunk` gives them. A chunk without a solid
    /// cell is sent with its cells when one of them is not `kept.blank` (kind and data). Its
    /// cell count is at least 1 so that the client reads them. A cell-less chunk shows the
    /// void's air, data 1, where the cave's is 0.
    pub(crate) fn generated_kept(
        origin: [i32; 2],
        template: &ShellTemplate,
        kept: &Kept<'_>,
        cell: impl Fn(usize, usize, usize) -> Cell,
    ) -> Result<Self, WorldError> {
        let top = COLUMN_HEIGHT - 1;
        Self::generate(
            origin,
            template,
            None,
            Some(kept),
            top,
            ChunkStore::pack,
            cell,
        )
    }

    /// [`ColumnData::generated`] for a column encoded once and dropped. Its chunks' cells are
    /// kept as made, unpacked. Every cell above `top` is air (kind 0), as `cell` gives it. So the
    /// chunks wholly above `top` aren't read and hold no cells, as such a chunk does.
    pub(crate) fn generated_below(
        origin: [i32; 2],
        template: &ShellTemplate,
        tint: Option<&TintField>,
        top: i32,
        cell: impl Fn(usize, usize, usize) -> Cell,
    ) -> Result<Self, WorldError> {
        let unpacked = |cells: &ChunkCells| ChunkStore::Plain(Box::new(cells.clone()));
        Self::generate(origin, template, tint, None, top, unpacked, cell)
    }

    /// [`ColumnData::generated_below`] with each chunk's cells kept as `store` keeps them.
    fn generate(
        origin: [i32; 2],
        template: &ShellTemplate,
        tint: Option<&TintField>,
        kept: Option<&Kept<'_>>,
        top: i32,
        store: impl Fn(&ChunkCells) -> ChunkStore,
        cell: impl Fn(usize, usize, usize) -> Cell,
    ) -> Result<Self, WorldError> {
        check_origin(origin)?;
        let edge = kiwi::CHUNK_EDGE;
        let mut chunks = Vec::with_capacity(CHUNKS);
        let mut cells = Vec::with_capacity(CHUNKS);
        let mut chunk = ChunkCells::filled(Cell::default());
        for k in 0..CHUNKS {
            // A chunk's bottom is within the column's height: the conversion is exact.
            let above = (k * edge) as i32 > top;
            if !above {
                for y in 0..edge {
                    for z in 0..edge {
                        for x in 0..edge {
                            if let Some(index) = ChunkCells::index(x, y, z) {
                                chunk.set(index, cell(x, k * edge + y, z));
                            }
                        }
                    }
                }
            }
            let solid = if above { 0 } else { chunk.solid_count() };
            let tinted = |mut fixed: [u8; kiwi::CHUNK_FIXED_LEN]| {
                if let Some(tint) = tint {
                    set_floats(&mut fixed, &tint.chunk_floats(origin, k));
                }
                if let Some(parts) = kept.and_then(|kept| kept.chunk) {
                    let (floats, colour) = parts(k);
                    set_floats(&mut fixed, &floats);
                    set_colour(&mut fixed, colour);
                }
                fixed
            };
            let shown =
                solid > 0 || (!above && kept.is_some_and(|kept| !chunk_is(&chunk, kept.blank)));
            if !shown {
                chunks.push(ShellChunk {
                    version: kiwi::KIWI_VERSION,
                    fixed: tinted(template.fixed(k, false)?),
                    cells: false,
                    tail: kiwi::NO_RECORDS.to_vec(),
                });
                cells.push(None);
            } else {
                let mut fixed = tinted(template.fixed(k, true)?);
                set_cell_count(&mut fixed, solid.max(1));
                chunks.push(ShellChunk {
                    version: kiwi::KIWI_VERSION,
                    fixed,
                    cells: true,
                    tail: kiwi::NO_RECORDS.to_vec(),
                });
                cells.push(Some(store(&chunk)));
            }
        }
        Ok(Self {
            origin,
            shell: KiwiShell {
                version: kiwi::KIWI_VERSION,
                stamp: 0,
                reserved: 0,
                anchors: Vec::new(),
                anchor_pad: [0; 4],
                chunks,
            },
            cells,
            owner: None,
            apply_owner: false,
            captured: false,
            lit: false,
        })
    }

    /// The column's minimum corner `(x, z)`.
    pub fn origin(&self) -> [i32; 2] {
        self.origin
    }

    /// Gives the column the anchors `anchors` in place of its own (a delve's slot anchors,
    /// `crate::delves::ground`).
    pub(crate) fn set_anchors(&mut self, anchors: Vec<Anchor>) {
        self.shell.anchors = anchors;
    }

    /// Gives chunk `k` (0 at the bottom) the records `records` (its block entities and entities,
    /// [`kiwi::ChunkRecords::encode`]) in place of its own.
    pub fn set_records(
        &mut self,
        k: usize,
        records: &kiwi::ChunkRecords,
    ) -> Result<(), WorldError> {
        let chunk =
            self.shell.chunks.get_mut(k).ok_or_else(|| {
                WorldError::InvalidContent(format!("a map column has no chunk {k}"))
            })?;
        chunk.tail = records.encode();
        Ok(())
    }

    /// Gives the column the block entities `bodies`, each at its cell `(x, z, y)` in the column (x
    /// and z 0 to 15, y its height). They go by chunk, in the order of their cells
    /// ([`Self::set_records`]). A chunk without one keeps its records.
    pub(crate) fn set_block_entities(
        &mut self,
        bodies: impl IntoIterator<Item = ((usize, usize, i32), Vec<u8>)>,
    ) -> Result<(), WorldError> {
        let mut chunks: BTreeMap<usize, Vec<_>> = BTreeMap::new();
        for ((x, z, y), body) in bodies {
            let k = usize::try_from(y / COLUMN_EDGE)
                .map_err(|_| WorldError::InvalidContent(format!("a block entity at y {y}")))?;
            // Within the column: the conversions are exact.
            chunks
                .entry(k)
                .or_default()
                .push((y % COLUMN_EDGE, z as i32, x as i32, body));
        }
        for (k, mut cells) in chunks {
            cells.sort_unstable();
            let block_entities = cells
                .into_iter()
                .map(|(y, z, x, body)| kiwi::BlockEntityRecord {
                    pos: [x, y, z],
                    body,
                })
                .collect();
            let records = kiwi::ChunkRecords {
                block_entities,
                entities: Vec::new(),
            };
            self.set_records(k, &records)?;
        }
        Ok(())
    }

    /// The records of chunk `k`, its block entities and entities, as the column holds them;
    /// `None` past the column or when they don't read.
    #[must_use]
    pub fn records(&self, k: usize) -> Option<kiwi::ChunkRecords> {
        let chunk = self.shell.chunks.get(k)?;
        KiwiChunk {
            version: chunk.version,
            fixed: chunk.fixed,
            cells: None,
            tail: chunk.tail.clone(),
        }
        .records()
        .ok()
    }

    /// The sixteen floats of the fixed part of chunk `k` (0 at the bottom), in the order they
    /// come: the tint fields at the chunk's corners ([`TintField`]). `None` past the column.
    pub(crate) fn chunk_floats(&self, k: usize) -> Option<[f32; 16]> {
        let fixed = &self.shell.chunks.get(k)?.fixed;
        Some(std::array::from_fn(|i| {
            f32::from_le_bytes([
                fixed[i * 4],
                fixed[i * 4 + 1],
                fixed[i * 4 + 2],
                fixed[i * 4 + 3],
            ])
        }))
    }

    /// Field 4: the column's owner, an entity id.
    pub fn owner(&self) -> Option<u64> {
        self.owner
    }

    /// Writes `owner` into its `kiwid` header ([`KiwiColumn::stamp`] and
    /// [`KiwiColumn::reserved`], the low and the high half), the owner the client keeps for the
    /// column where `WORLD_MAP_DATA` carries no field 4 or 5.
    pub(crate) fn set_header_owner(&mut self, owner: u64) {
        // The halves of a u64: the conversions are exact.
        self.shell.stamp = owner as u32;
        self.shell.reserved = (owner >> 32) as u32;
    }

    /// Field 5: whether the client applies field 4.
    pub fn applies_owner(&self) -> bool {
        self.apply_owner
    }

    /// Whether the column came from a capture ([`ColumnData::from_kiwi`]).
    #[cfg(test)]
    pub(crate) fn is_captured(&self) -> bool {
        self.captured
    }

    pub fn shell(&self) -> &KiwiShell {
        &self.shell
    }

    /// The cell at column-local `x`, `z` (0 to 15) and height `y` (0 to 255): [`AIR_CELL`] in a
    /// chunk without cells; `None` outside the column.
    pub fn cell(&self, x: usize, y: usize, z: usize) -> Option<Cell> {
        let edge = kiwi::CHUNK_EDGE;
        let index = ChunkCells::index(x, y % edge, z)?;
        match self.cells.get(y / edge)? {
            Some(chunk) => Some(chunk.get(index)),
            None => Some(AIR_CELL),
        }
    }

    /// Makes the column an empty lot with its floor at height `floor`. The cornerstone base
    /// ([`LOT_BASE`]) fills the [`LOT_DEPTH`] cells under the floor, and [`AIR_CELL`] runs from
    /// the floor up. Every free lot of the captures holds it so. A chunk keeps its fixed part, as
    /// for baked cells ([`ColumnData::to_kiwi`]).
    fn empty_lot(&mut self, floor: i32) {
        let edge = kiwi::CHUNK_EDGE;
        let base = floor - LOT_DEPTH;
        for (k, chunk) in self.cells.iter_mut().enumerate() {
            let low = (k * edge) as i32;
            if low + edge as i32 <= base {
                continue;
            }
            let mut cells = match chunk {
                Some(stored) => stored.unpack(),
                None if low >= floor => continue,
                None => ChunkCells::filled(AIR_CELL),
            };
            for y in 0..edge {
                let height = low + y as i32;
                if height < base {
                    continue;
                }
                let cell = if height < floor { LOT_BASE } else { AIR_CELL };
                for z in 0..edge {
                    for x in 0..edge {
                        if let Some(index) = ChunkCells::index(x, y, z) {
                            cells.set(index, cell);
                        }
                    }
                }
            }
            *chunk = Some(ChunkStore::pack(&cells));
        }
    }

    /// Writes `stamp`'s cells over the column's own where it writes them
    /// ([`crate::hub_plaza::PlazaStamp::cell`]). Each block column's open air is the air at its top
    /// (sky air when that holds a block). Each chunk it wrote gets the stamp's block entities in
    /// place of its own on the cells it wrote. A chunk keeps its fixed part, as for an empty lot.
    pub(crate) fn stamp_plaza(&mut self, stamp: &crate::hub_plaza::PlazaStamp) {
        self.lit = false;
        let edge = kiwi::CHUNK_EDGE;
        let [ox, oz] = self.origin;
        let sky = Cell {
            light: SKY_LIGHT,
            ..AIR_CELL
        };
        let mut unpacked: Vec<Option<ChunkCells>> = vec![None; CHUNKS];
        let mut written: Vec<HashSet<[i32; 3]>> = vec![HashSet::new(); CHUNKS];
        let mut added: Vec<Vec<kiwi::BlockEntityRecord>> = vec![Vec::new(); CHUNKS];
        for z in 0..edge {
            for x in 0..edge {
                // Column-local: the conversions are exact.
                let (wx, wz) = (ox + x as i32, oz + z as i32);
                let top = self.cell(x, CHUNKS * edge - 1, z).unwrap_or(sky);
                let open = if top.kind == AIR_CELL.kind { top } else { sky };
                for y in stamp.bottom(wx, wz).max(0)..COLUMN_HEIGHT {
                    let Some(cell) = stamp.cell(wx, y, wz, open) else {
                        continue;
                    };
                    // Within the column: the conversions are exact.
                    let (k, local_y) = (y as usize / edge, y as usize % edge);
                    let Some(index) = ChunkCells::index(x, local_y, z) else {
                        continue;
                    };
                    if unpacked[k].is_none() {
                        if self.cells[k].is_none() && cell.kind == AIR_CELL.kind {
                            continue;
                        }
                        unpacked[k] = Some(
                            self.cells[k]
                                .as_ref()
                                .map_or_else(|| ChunkCells::filled(AIR_CELL), ChunkStore::unpack),
                        );
                    }
                    if let Some(cells) = unpacked[k].as_mut() {
                        cells.set(index, cell);
                        written[k].insert([x as i32, local_y as i32, z as i32]);
                    }
                }
                for (y, body) in stamp.records(wx, wz) {
                    let (Ok(y), Ok(z), Ok(x)) =
                        (usize::try_from(*y), i32::try_from(z), i32::try_from(x))
                    else {
                        continue;
                    };
                    if let Some(list) = added.get_mut(y / edge) {
                        list.push(kiwi::BlockEntityRecord {
                            pos: [x, (y % edge) as i32, z],
                            body: body.clone(),
                        });
                    }
                }
            }
        }
        for (k, cells) in unpacked.into_iter().enumerate() {
            let Some(cells) = cells else {
                continue;
            };
            self.cells[k] = Some(ChunkStore::pack(&cells));
            let gone = &written[k];
            let mut records = self.records(k).unwrap_or_default();
            records.block_entities.retain(|r| !gone.contains(&r.pos));
            records.block_entities.append(&mut added[k]);
            records
                .block_entities
                .sort_by_key(|r| [r.pos[1], r.pos[2], r.pos[0]]);
            // The chunk is the column's own: it exists.
            let _ = self.set_records(k, &records);
        }
    }

    /// Its cells' classes ([`CellClass`]); a chunk without cells is free.
    pub(crate) fn classes(&self) -> ColumnClasses {
        let chunks = self.cells.iter().map(|chunk| match chunk {
            Some(chunk) => chunk.classes(),
            None => ChunkClasses::Uniform(CellClass::of(AIR_CELL.kind)),
        });
        let refuses = |cell: Cell| block_kinds::refuses_walk(cell.kind);
        let refusing = self.cells.iter().flatten().any(|chunk| chunk.any(&refuses));
        ColumnClasses(chunks.collect(), refusing)
    }

    /// Whether chunk `k` holds cells.
    pub fn has_cells(&self, k: usize) -> bool {
        self.cells.get(k).is_some_and(Option::is_some)
    }

    /// How many of the column's cells pass `test`, the cells of chunks without cells
    /// ([`AIR_CELL`]) included.
    pub fn count_cells(&self, test: impl Fn(Cell) -> bool) -> usize {
        self.cells
            .iter()
            .map(|chunk| match chunk {
                Some(chunk) => chunk.count(&test),
                None => {
                    if test(AIR_CELL) {
                        CHUNK_CELLS
                    } else {
                        0
                    }
                }
            })
            .sum()
    }

    /// Whether one of the column's cells passes `test`, the cells of chunks without cells
    /// ([`AIR_CELL`]) included.
    pub(crate) fn any_cell(&self, test: impl Fn(Cell) -> bool) -> bool {
        self.cells.iter().any(|chunk| match chunk {
            Some(chunk) => chunk.any(&test),
            None => test(AIR_CELL),
        })
    }

    /// Whether one of the cells of chunk `k`, heights 16 `k` to 16 `k` + 15, passes `test`
    /// ([`ColumnData::any_cell`]).
    pub(crate) fn chunk_any(&self, k: usize, test: impl Fn(Cell) -> bool) -> bool {
        match self.cells.get(k) {
            Some(Some(chunk)) => chunk.any(&test),
            Some(None) => test(AIR_CELL),
            None => false,
        }
    }

    /// The cells of the chunks `chunks` through `f`, chunk after chunk, each in index order
    /// ([`ChunkCells::index`]): the cell at column-local `x`, `z` and height `y` is at
    /// `((y - 16 chunks.start) 16 + z) 16 + x`.
    pub(crate) fn map_chunks<T: Copy>(
        &self,
        chunks: std::ops::Range<usize>,
        f: impl Fn(Cell) -> T,
    ) -> Vec<T> {
        let mut out = Vec::with_capacity(chunks.len() * CHUNK_CELLS);
        for k in chunks {
            match self.cells.get(k) {
                Some(Some(chunk)) => chunk.map_onto(&f, &mut out),
                _ => out.extend(std::iter::repeat_n(f(AIR_CELL), CHUNK_CELLS)),
            }
        }
        out
    }

    /// Whether the client protects the column (rule 1): it applies an owner
    /// other than 0 (fields 4 and 5) or holds a cell with wire bit 30 or of
    /// kind 23.
    pub fn is_protected(&self) -> bool {
        (self.apply_owner && self.owner.is_some_and(|owner| owner != 0))
            || self.any_cell(|cell| {
                cell.kind == HARD_PLAZA_KIND || cell.data & PROTECTED_CELL_BIT != 0
            })
    }

    /// The 256 cells of the cell column at local `x`, `z` from y 0, `None` in a chunk without
    /// cells.
    fn cell_column(&self, x: usize, z: usize) -> Vec<Option<Cell>> {
        let edge = kiwi::CHUNK_EDGE;
        self.cells
            .iter()
            .flat_map(|chunk| {
                (0..edge).map(move |y| {
                    let index = ChunkCells::index(x, y, z)?;
                    chunk.as_ref().map(|chunk| chunk.get(index))
                })
            })
            .collect()
    }

    /// The column as the client is sent it, decoded. First the shell with the cells, every cell
    /// opened when `open` ([`open_cell`]). Then the cells of `baked` (column index, as
    /// [`column_index`] gives it, and cell) are put over them as they are. One of another kind
    /// than the block under it takes that block's entity away. What the client draws for a
    /// record on another block or on air is unknown.
    pub fn to_kiwi(&self, open: bool, baked: &[(u32, Cell)]) -> KiwiColumn {
        self.to_kiwi_with(open, baked, &[])
    }

    /// [`ColumnData::to_kiwi`] with the block entities `bodies` (column index and body) in place of
    /// any record on their cells (crate::garden).
    pub(crate) fn to_kiwi_with(
        &self,
        open: bool,
        baked: &[(u32, Cell)],
        bodies: &[CellBody],
    ) -> KiwiColumn {
        let mut by_chunk: Vec<Vec<(usize, Cell)>> = vec![Vec::new(); CHUNKS];
        for &(index, cell) in baked {
            let index = index as usize;
            if let Some(chunk) = by_chunk.get_mut(index / CHUNK_CELLS) {
                chunk.push((index % CHUNK_CELLS, cell));
            }
        }
        let chunks = self
            .shell
            .chunks
            .iter()
            .zip(&self.cells)
            .zip(by_chunk)
            .enumerate()
            .map(|(k, ((shell, stored), baked))| {
                let mut cells = stored.as_ref().map(ChunkStore::unpack);
                let edge = kiwi::CHUNK_EDGE;
                let replaced = |&&(i, cell): &&(usize, Cell)| {
                    let under = cells.as_ref().and_then(|cells| cells.get(i));
                    under.is_some_and(|under| under.is_solid() && under.kind != cell.kind)
                };
                // Chunk-local: each is from 0 to 15.
                let local =
                    |i: usize| [i % edge, i / edge / edge, i / edge % edge].map(|v| v as i32);
                let added: Vec<kiwi::BlockEntityRecord> = bodies
                    .iter()
                    .filter(|(index, _)| *index as usize / CHUNK_CELLS == k)
                    .map(|(index, body)| kiwi::BlockEntityRecord {
                        pos: local(*index as usize % CHUNK_CELLS),
                        body: body.to_vec(),
                    })
                    .collect();
                let gone: Vec<[i32; 3]> = (baked.iter().filter(replaced).map(|&(i, _)| local(i)))
                    .chain(added.iter().map(|record| record.pos))
                    .collect();
                let kept = |record: &kiwi::BlockEntityRecord| !gone.contains(&record.pos);
                let tail = match (!gone.is_empty()).then(|| self.records(k)).flatten() {
                    Some(mut records)
                        if !added.is_empty() || !records.block_entities.iter().all(kept) =>
                    {
                        records.block_entities.retain(kept);
                        records.block_entities.extend(added);
                        records
                            .block_entities
                            .sort_by_key(|r| [r.pos[1], r.pos[2], r.pos[0]]);
                        records.encode()
                    }
                    _ => shell.tail.clone(),
                };
                if open && let Some(cells) = cells.as_mut() {
                    for kind in cells.kind.iter_mut() {
                        *kind = open_kind(*kind);
                    }
                    for word in cells.data.iter_mut() {
                        *word &= !PROTECTED_CELL_BIT;
                    }
                }
                if !baked.is_empty() {
                    let cells = cells.get_or_insert_with(|| ChunkCells::filled(AIR_CELL));
                    for (index, cell) in baked {
                        cells.set(index, cell);
                    }
                }
                let mut fixed = shell.fixed;
                let cells = match cells {
                    Some(cells) if !shell.cells => {
                        let solid = cells.solid_count();
                        (solid > 0).then(|| {
                            set_cell_count(&mut fixed, solid);
                            cells
                        })
                    }
                    cells => cells,
                };
                KiwiChunk {
                    version: shell.version,
                    fixed,
                    cells,
                    tail,
                }
            })
            .collect();
        KiwiColumn {
            version: self.shell.version,
            stamp: self.shell.stamp,
            reserved: self.shell.reserved,
            anchors: self.shell.anchors.clone(),
            anchor_pad: self.shell.anchor_pad,
            chunks,
        }
    }

    /// [`ColumnData::to_kiwi`] as the blob of `WORLD_MAP_DATA` field 2: encoded
    /// ([`KiwiColumn::encode`]) and compressed as the official server sends columns
    /// ([`kiwi::deflate_column`]).
    pub fn encode(&self, open: bool, baked: &[(u32, Cell)]) -> Result<Vec<u8>, WorldError> {
        self.encode_at(open, baked, &[], kiwi::COLUMN_DEFLATE_LEVEL)
    }

    /// [`ColumnData::encode`] of [`ColumnData::to_kiwi_with`] at deflate level `level`
    /// ([`kiwi::deflate_column_at`]), failing as that one does.
    pub(crate) fn encode_at(
        &self,
        open: bool,
        baked: &[(u32, Cell)],
        bodies: &[CellBody],
        level: u32,
    ) -> Result<Vec<u8>, WorldError> {
        self.encode_scheduled(open, (baked, bodies), &[], None, level)
    }

    /// [`ColumnData::encode_at`] with `scheduled` in the blob's scheduled list
    /// ([`with_scheduled`]), its cells lit among the columns `around` it when given
    /// ([`light::light`]), else as the model holds their light.
    pub(crate) fn encode_scheduled(
        &self,
        open: bool,
        (baked, bodies): (&[(u32, Cell)], &[CellBody]),
        scheduled: &[Scheduled],
        around: Option<&Around>,
        level: u32,
    ) -> Result<Vec<u8>, WorldError> {
        let bad = |error: kiwi::KiwiError| {
            WorldError::InvalidContent(format!(
                "the map column at {},{} does not encode: {error}",
                self.origin[0], self.origin[1]
            ))
        };
        let mut column = self.to_kiwi_with(open, baked, bodies);
        if let Some(around) = around {
            light::light(&mut column, around);
        }
        let mut bytes = column.encode().map_err(bad)?;
        if !scheduled.is_empty() {
            with_scheduled(&mut bytes, &column.anchors, scheduled);
        }
        kiwi::deflate_column_at(&bytes, level).map_err(bad)
    }

    /// The column's cells as one bit each (solid or not), 64 to a word, in index order, as
    /// [`BaseColumn`] keeps them; for the terrain's profile id.
    fn solid_words(&self) -> Vec<u64> {
        let mut words = vec![0u64; COLUMN_CELLS / 64];
        for (k, chunk) in self.cells.iter().enumerate() {
            let Some(chunk) = chunk else {
                continue;
            };
            for i in 0..CHUNK_CELLS {
                if chunk.get(i).is_solid() {
                    let index = k * CHUNK_CELLS + i;
                    words[index / 64] |= 1 << (index % 64);
                }
            }
        }
        words
    }
}

/// Writes `floats` as the sixteen floats at the start of a chunk's fixed part.
fn set_floats(fixed: &mut [u8; kiwi::CHUNK_FIXED_LEN], floats: &[f32; 16]) {
    for (i, value) in floats.iter().enumerate() {
        fixed[i * 4..i * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
}

/// Writes `colour` as a chunk's colour varint, LEB128 padded to its 5 bytes.
fn set_colour(fixed: &mut [u8; kiwi::CHUNK_FIXED_LEN], colour: u32) {
    for (i, byte) in fixed[CHUNK_COLOUR..CHUNK_COLOUR + 5].iter_mut().enumerate() {
        // Seven bits a byte: the conversion keeps them.
        let bits = (colour >> (7 * i)) as u8 & 0x7F;
        *byte = if i < 4 { bits | 0x80 } else { bits };
    }
}

/// Whether every cell of `chunk` is `blank` by kind and data.
fn chunk_is(chunk: &ChunkCells, blank: Cell) -> bool {
    (chunk.kind.iter().zip(chunk.data.iter()))
        .all(|(&kind, &data)| kind == blank.kind && data == blank.data)
}

/// What a delve's column keeps of its chunks ([`ColumnData::generated_kept`]).
pub(crate) struct Kept<'a> {
    /// Each chunk's sixteen floats and colour varint, by its index, when the ground gives them.
    pub(crate) chunk: Option<&'a dyn Fn(usize) -> ([f32; 16], u32)>,
    /// The cell a chunk without cells shows.
    pub(crate) blank: Cell,
}

/// Writes `count` as a chunk's cell count into its fixed part.
fn set_cell_count(fixed: &mut [u8; kiwi::CHUNK_FIXED_LEN], count: usize) {
    let count = u32::try_from(count).unwrap_or(u32::MAX);
    fixed[CELL_COUNT..CELL_COUNT + 4].copy_from_slice(&count.to_le_bytes());
}

/// Where a chunk's fixed part holds the byte after its colour varint, then the word
/// ([`kiwi::KiwiChunk::fixed_parts`]: 16 words, the 5-byte colour, the byte, the word).
const CHUNK_FLAG: usize = 16 * 4 + 5;

/// Where a chunk's fixed part holds its colour varint, after its 16 words.
const CHUNK_COLOUR: usize = 16 * 4;

/// The fixed parts a generated column's chunks take ([`ColumnData::generated`]): per chunk
/// height, one of a captured chunk with cells and one of a captured chunk without, the flat
/// column's rule (module docs of trvd's columns).
#[derive(Clone, PartialEq, Eq)]
pub struct ShellTemplate {
    /// Per height: the fixed part of a chunk without cells, then of one with cells.
    chunks: Vec<[Option<[u8; kiwi::CHUNK_FIXED_LEN]>; 2]>,
}

impl fmt::Debug for ShellTemplate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let known = self
            .chunks
            .iter()
            .flat_map(|sorts| sorts.iter())
            .filter(|fixed| fixed.is_some())
            .count();
        f.debug_struct("ShellTemplate")
            .field("fixed_parts", &known)
            .finish()
    }
}

impl ShellTemplate {
    /// The fixed parts of `preference`'s chunks. For each height and sort (with or without cells),
    /// it is that of the first shell with a chunk of that sort at that height. A chunk without
    /// records comes first. When none has one there, it is of any height.
    pub fn from_shells(preference: &[&KiwiShell]) -> Self {
        let pick = |k: usize, with_cells: bool| {
            let fits = |chunk: &&ShellChunk| chunk.cells == with_cells;
            let at_k = || preference.iter().filter_map(|shell| shell.chunks.get(k));
            at_k()
                .filter(fits)
                .find(|chunk| chunk.tail == kiwi::NO_RECORDS)
                .or_else(|| at_k().find(fits))
                .or_else(|| {
                    preference
                        .iter()
                        .flat_map(|shell| shell.chunks.iter())
                        .find(fits)
                })
                .map(|chunk| chunk.fixed)
        };
        Self {
            chunks: (0..CHUNKS)
                .map(|k| [pick(k, false), pick(k, true)])
                .collect(),
        }
    }

    /// Fixed parts without a capture: the blank one ([`kiwi::BLANK_FIXED`], its tint all zeros)
    /// for every chunk of either sort. This is for ground generated where no captured column
    /// gives its fixed parts (trvd's tests, a world served without the hub's map columns).
    pub fn blank() -> Self {
        Self {
            chunks: vec![[Some(kiwi::BLANK_FIXED); 2]; CHUNKS],
        }
    }

    /// These fixed parts with the byte after the colour set to `flag` and the word after it to
    /// `word` ([`kiwi::KiwiChunk::fixed_parts`]): a delve's chunk byte and block-tier word
    /// (`crate::delves::ground`).
    #[must_use]
    pub fn stamped(&self, flag: u8, word: u32) -> Self {
        let stamp = |fixed: &[u8; kiwi::CHUNK_FIXED_LEN]| {
            let mut fixed = *fixed;
            fixed[CHUNK_FLAG] = flag;
            fixed[CHUNK_FLAG + 1..CHUNK_FLAG + 5].copy_from_slice(&word.to_le_bytes());
            fixed
        };
        Self {
            chunks: (self.chunks.iter())
                .map(|sorts| sorts.map(|fixed| fixed.as_ref().map(stamp)))
                .collect(),
        }
    }

    fn fixed(&self, k: usize, with_cells: bool) -> Result<[u8; kiwi::CHUNK_FIXED_LEN], WorldError> {
        self.chunks
            .get(k)
            .and_then(|sorts| sorts[usize::from(with_cells)])
            .ok_or_else(|| {
                WorldError::InvalidContent(format!(
                    "no captured chunk {} to copy a fixed part from",
                    if with_cells {
                        "with cells"
                    } else {
                        "without cells"
                    }
                ))
            })
    }
}

/// How the flat column beyond the captured ones was made ([`ColumnSet::from_entry`]), by counts
/// and heights.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct FlatSummary {
    /// The entry's columns with a side no other entry column covers, the flat layers' source.
    pub edge_columns: usize,
    /// Cell columns of the edge columns equal to the flat layers.
    pub profile_count: usize,
    /// Cell columns of the edge columns.
    pub profile_of: usize,
    /// The flat column's top solid height.
    pub top: Option<i32>,
    /// Chunks of the flat column with cells.
    pub full_chunks: usize,
}

/// What a [`ColumnSet`] shows at every origin it holds no column for.
#[derive(Clone)]
pub enum Beyond {
    /// One flat column, the same at every origin ([`ColumnSet::from_entry`]); its origin is
    /// (0, 0).
    Flat(Arc<ColumnData>),
    /// A column of generated ground per origin, made on demand ([`ColumnSet::with_plaza`],
    /// [`Generator`]).
    Generated(Arc<Generator>),
    /// An adventure world's ground, a column per origin made on demand
    /// ([`ColumnSet::adventure`], [`AdventureGround`]).
    Adventure(Arc<AdventureGround>),
    /// A run's rooms on their pads, a column per origin made on demand ([`ColumnSet::pads`]).
    Pads(Arc<Pads>),
    /// A delve's ground, a column per origin made on demand ([`ColumnSet::delve`]).
    Delve(Arc<DelveGround>),
    /// A cave's ground, a column per origin made on demand ([`ColumnSet::geode`]).
    Geode(Arc<CaveGround>),
}

impl fmt::Debug for Beyond {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Flat(flat) => f.debug_tuple("Flat").field(flat).finish(),
            Self::Generated(generator) => f.debug_tuple("Generated").field(generator).finish(),
            Self::Adventure(ground) => f.debug_tuple("Adventure").field(ground).finish(),
            Self::Pads(pads) => f.debug_tuple("Pads").field(pads).finish(),
            Self::Delve(ground) => f.debug_tuple("Delve").field(ground).finish(),
            Self::Geode(ground) => f.debug_tuple("Geode").field(ground).finish(),
        }
    }
}

impl Beyond {
    /// The flat column, when it is one.
    pub fn flat(&self) -> Option<&Arc<ColumnData>> {
        match self {
            Self::Flat(flat) => Some(flat),
            Self::Generated(_)
            | Self::Adventure(_)
            | Self::Pads(_)
            | Self::Delve(_)
            | Self::Geode(_) => None,
        }
    }

    /// The generator of the ground behind the hub's plaza, when the ground is that.
    pub fn generator(&self) -> Option<&Arc<Generator>> {
        match self {
            Self::Generated(generator) => Some(generator),
            Self::Flat(_)
            | Self::Adventure(_)
            | Self::Pads(_)
            | Self::Delve(_)
            | Self::Geode(_) => None,
        }
    }

    /// The adventure world's ground, when the ground is that.
    pub fn adventure(&self) -> Option<&Arc<AdventureGround>> {
        match self {
            Self::Adventure(ground) => Some(ground),
            Self::Flat(_)
            | Self::Generated(_)
            | Self::Pads(_)
            | Self::Delve(_)
            | Self::Geode(_) => None,
        }
    }

    /// A run's rooms on their pads, when the ground is that.
    pub fn pads(&self) -> Option<&Arc<Pads>> {
        match self {
            Self::Pads(pads) => Some(pads),
            Self::Flat(_)
            | Self::Generated(_)
            | Self::Adventure(_)
            | Self::Delve(_)
            | Self::Geode(_) => None,
        }
    }

    /// A delve's ground, when the ground is that.
    pub fn delve(&self) -> Option<&Arc<DelveGround>> {
        match self {
            Self::Delve(ground) => Some(ground),
            Self::Flat(_)
            | Self::Generated(_)
            | Self::Adventure(_)
            | Self::Pads(_)
            | Self::Geode(_) => None,
        }
    }

    /// A cave's ground, when the ground is that.
    pub fn geode(&self) -> Option<&Arc<CaveGround>> {
        match self {
            Self::Geode(ground) => Some(ground),
            Self::Flat(_)
            | Self::Generated(_)
            | Self::Adventure(_)
            | Self::Pads(_)
            | Self::Delve(_) => None,
        }
    }

    /// Whether every origin beyond the set's columns is generated, not the flat column.
    pub fn is_generated(&self) -> bool {
        !matches!(self, Self::Flat(_))
    }
}

/// Where the cells of one origin come from ([`ColumnSet::spot`]).
#[derive(Clone, Copy)]
enum Spot<'a> {
    /// A column the model holds: the set's own, or the flat one.
    Column(&'a Arc<ColumnData>),
    /// The generated ground behind the hub's plaza.
    Generated(&'a Generator),
    /// An adventure world's ground.
    Adventure(&'a AdventureGround),
    /// A run's rooms, with the set's template.
    Pads(&'a Pads, &'a ShellTemplate),
    /// A delve's ground.
    Delve(&'a DelveGround),
    /// A cave's ground.
    Geode(&'a CaveGround),
}

/// The flat column's layers as [`ColumnSet::from_entry`] takes them from a world entry's edge.
struct FlatProfile {
    /// Per height from y 0, `None` in a chunk without cells.
    profile: Vec<Option<Cell>>,
    /// The entry's origins, sorted.
    origins: Vec<[i32; 2]>,
    /// The entry's edge columns, those with a side no other entry column covers, sorted.
    edges: Vec<[i32; 2]>,
    /// The column the layers came from.
    source: [i32; 2],
    /// Cell columns of the edge columns equal to the layers.
    count: usize,
    /// Cell columns of the edge columns.
    seen: usize,
}

impl FlatProfile {
    /// The layers of the entry's columns `map` (module docs of trvd's columns, "The flat
    /// column"). Among the cell columns of its edge columns, it's the most common one, cell for
    /// cell, the first seen on a tie.
    fn of(map: &HashMap<[i32; 2], Arc<ColumnData>>) -> Result<Self, WorldError> {
        let mut origins: Vec<[i32; 2]> = map.keys().copied().collect();
        origins.sort_unstable();
        let covered = |x: i32, z: i32| map.contains_key(&[x, z]);
        let step = COLUMN_EDGE;
        let edges: Vec<[i32; 2]> = origins
            .iter()
            .copied()
            .filter(|&[x, z]| {
                [(step, 0), (-step, 0), (0, step), (0, -step)]
                    .iter()
                    .any(|&(dx, dz)| {
                        !(x.checked_add(dx).zip(z.checked_add(dz)))
                            .is_some_and(|(nx, nz)| covered(nx, nz))
                    })
            })
            .collect();
        let mut counts: HashMap<Vec<Option<Cell>>, (usize, usize, [i32; 2])> = HashMap::new();
        let mut seen = 0usize;
        for origin in &edges {
            let column = &map[origin];
            for z in 0..kiwi::CHUNK_EDGE {
                for x in 0..kiwi::CHUNK_EDGE {
                    let entry = counts
                        .entry(column.cell_column(x, z))
                        .or_insert((0, seen, *origin));
                    entry.0 += 1;
                    seen += 1;
                }
            }
        }
        let (profile, (count, _, source)) = counts
            .into_iter()
            .max_by(|(_, a), (_, b)| a.0.cmp(&b.0).then(b.1.cmp(&a.1)))
            .ok_or_else(|| {
                WorldError::InvalidContent("the world entry sends no map columns".to_owned())
            })?;
        Ok(Self {
            profile,
            origins,
            edges,
            source,
            count,
            seen,
        })
    }

    /// The top solid height of the layers.
    fn top(&self) -> Option<i32> {
        self.profile
            .iter()
            .rposition(|cell| cell.is_some_and(|cell| cell.is_solid()))
            .and_then(|y| i32::try_from(y).ok())
    }

    /// The flat column's chunks with a block, which hold cells.
    fn full_chunks(&self) -> usize {
        self.profile
            .chunks(kiwi::CHUNK_EDGE)
            .filter(|layers| layers.iter().any(|cell| cell.is_some_and(|c| c.is_solid())))
            .count()
    }

    /// What [`ColumnSet::flat`] reports of these layers, with the flat column's `full_chunks`.
    fn summary(&self, full_chunks: usize) -> FlatSummary {
        FlatSummary {
            edge_columns: self.edges.len(),
            profile_count: self.count,
            profile_of: self.seen,
            top: self.top(),
            full_chunks,
        }
    }
}

/// The map columns of a world as the model holds them. One form is a world entry's columns
/// and captured columns past them, and beyond them a flat column generated from the entry's
/// edge ([`ColumnSet::from_entry`]). The other is a world entry's plaza and the generated
/// ground behind it ([`ColumnSet::with_plaza`]).
#[derive(Clone)]
pub struct ColumnSet {
    columns: HashMap<[i32; 2], Arc<ColumnData>>,
    /// The entry's origins, sorted.
    entry: Vec<[i32; 2]>,
    beyond: Beyond,
    template: ShellTemplate,
    flat: FlatSummary,
    plaza: Option<Box<PlazaSummary>>,
}

impl fmt::Debug for ColumnSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ColumnSet")
            .field("columns", &self.columns.len())
            .field("entry", &self.entry.len())
            .field("flat", &self.flat)
            .field("plaza", &self.plaza)
            .finish_non_exhaustive()
    }
}

impl ColumnSet {
    /// The set of a world entry's `columns`; when two lie at one origin the later counts, as for
    /// the client.
    pub fn from_entry(columns: impl IntoIterator<Item = ColumnData>) -> Result<Self, WorldError> {
        let mut map: HashMap<[i32; 2], Arc<ColumnData>> = HashMap::new();
        for column in columns {
            map.insert(column.origin, Arc::new(column));
        }
        let flat = FlatProfile::of(&map)?;
        let mut preference: Vec<&KiwiShell> = vec![&map[&flat.source].shell];
        preference.extend(
            flat.edges
                .iter()
                .chain(flat.origins.iter())
                .filter(|origin| **origin != flat.source)
                .map(|origin| &map[origin].shell),
        );
        let template = ShellTemplate::from_shells(&preference);
        let beyond = ColumnData::generated([0, 0], &template, None, |_, y, _| {
            flat.profile.get(y).copied().flatten().unwrap_or_default()
        })?;
        let summary = flat.summary(beyond.cells.iter().filter(|chunk| chunk.is_some()).count());
        Ok(Self {
            columns: map,
            entry: flat.origins,
            beyond: Beyond::Flat(Arc::new(beyond)),
            template,
            flat: summary,
            plaza: None,
        })
    }

    /// The plaza of `entry`'s columns about `spawn` ([`plaza`]), `captured` past it and a
    /// [`Generator`] of `settings` behind it; [`ColumnSet::plaza`] says what was
    /// kept.
    pub fn with_plaza(
        entry: impl IntoIterator<Item = ColumnData>,
        stubs: impl IntoIterator<Item = [i32; 2]>,
        captured: impl IntoIterator<Item = Arc<ColumnData>>,
        spawn: [i32; 2],
        settings: GenSettings,
    ) -> Result<Self, WorldError> {
        Self::plaza_set(entry, stubs, captured, spawn, settings, None)
    }

    /// [`ColumnSet::with_plaza`] whose plaza is `stamp`, the hub's plaza blueprint
    /// ([`crate::hub_plaza`]). Each column its box covers, the entry's or `captured`'s, has the
    /// blueprint written over it. A covered origin no captured column holds is made of the
    /// generated ground first. The generated ground behind meets the captured columns' edge.
    pub fn with_stamped_plaza(
        entry: impl IntoIterator<Item = ColumnData>,
        stubs: impl IntoIterator<Item = [i32; 2]>,
        captured: impl IntoIterator<Item = Arc<ColumnData>>,
        spawn: [i32; 2],
        settings: GenSettings,
        stamp: &crate::hub_plaza::PlazaStamp,
    ) -> Result<Self, WorldError> {
        Self::plaza_set(entry, stubs, captured, spawn, settings, Some(stamp))
    }

    /// [`ColumnSet::with_plaza`], its plaza `stamp`'s when given.
    fn plaza_set(
        entry: impl IntoIterator<Item = ColumnData>,
        stubs: impl IntoIterator<Item = [i32; 2]>,
        captured: impl IntoIterator<Item = Arc<ColumnData>>,
        spawn: [i32; 2],
        settings: GenSettings,
        stamp: Option<&crate::hub_plaza::PlazaStamp>,
    ) -> Result<Self, WorldError> {
        let mut map: HashMap<[i32; 2], Arc<ColumnData>> = HashMap::new();
        for column in entry {
            map.insert(column.origin, Arc::new(column));
        }
        let flat = FlatProfile::of(&map)?;
        let mut origins: BTreeSet<[i32; 2]> = map.keys().copied().collect();
        let mut entry_stubs = 0;
        for origin in stubs {
            check_origin(origin)?;
            if origins.insert(origin) {
                entry_stubs += 1;
            }
        }
        let mut file: BTreeMap<[i32; 2], Arc<ColumnData>> = BTreeMap::new();
        let (mut file_columns, mut file_at_entry) = (0, 0);
        for column in captured {
            file_columns += 1;
            if map.contains_key(&column.origin) {
                file_at_entry += 1;
                continue;
            }
            file.entry(column.origin).or_insert(column);
        }
        let flags: BTreeMap<[i32; 2], bool> = map
            .iter()
            .chain(file.iter())
            .map(|(&origin, column)| (origin, column.is_protected()))
            .collect();
        let cut = plaza(&flags, column_origin(spawn[0], spawn[1]));
        let around_spawn = cut.around_spawn();
        let kept: BTreeSet<[i32; 2]> = match stamp {
            Some(stamp) => (stamp.origins().into_iter())
                .filter(|origin| map.contains_key(origin) || file.contains_key(origin))
                .collect(),
            None if around_spawn => cut.kept.clone(),
            None => map.keys().copied().collect(),
        };
        let mut columns: HashMap<[i32; 2], Arc<ColumnData>> = kept
            .iter()
            .filter_map(|origin| {
                let column = map.get(origin).or_else(|| file.get(origin))?;
                Some((*origin, Arc::clone(column)))
            })
            .collect();
        let generator = Generator::new(settings, &columns, flat.top())?;
        let (mut stamped, mut stamp_generated) = (0, 0);
        for origin in stamp.map(|stamp| stamp.origins()).unwrap_or_default() {
            if let std::collections::hash_map::Entry::Vacant(vacant) = columns.entry(origin) {
                vacant.insert(Arc::new(generator.column(origin)?));
                stamp_generated += 1;
            }
            if let (Some(stamp), Some(column)) = (stamp, columns.get_mut(&origin)) {
                Arc::make_mut(column).stamp_plaza(stamp);
                stamped += 1;
            }
        }
        let edges = generator.seam().edges();
        let seam = |pick: fn(i32, i32) -> i32| {
            edges
                .iter()
                // Heights of the column: the conversion is exact.
                .map(|edge| edge.seam.round() as i32)
                .reduce(pick)
                .unwrap_or(generator.ground())
        };
        let span = |axis: usize| {
            let values = columns.keys().map(|origin| i64::from(origin[axis]));
            let (low, high) = (values.clone().min(), values.max());
            low.zip(high).map_or(0, |(low, high)| {
                usize::try_from((high - low) / i64::from(COLUMN_EDGE) + 1).unwrap_or(0)
            })
        };
        let entry_kept = map.keys().filter(|o| columns.contains_key(*o)).count();
        let file_kept = file.keys().filter(|o| columns.contains_key(*o)).count();
        let summary = PlazaSummary {
            around_spawn,
            entry_columns: map.len(),
            entry_stubs,
            file_columns,
            file_at_entry,
            protected_columns: flags.values().filter(|is| **is).count(),
            components: cut.components.len(),
            away_columns: flags
                .iter()
                .filter(|(origin, is)| **is && !columns.contains_key(*origin))
                .count(),
            plaza_columns: columns.len(),
            holes: cut
                .holes
                .iter()
                .filter(|hole| around_spawn && columns.contains_key(*hole))
                .count(),
            box_columns: [span(0), span(1)],
            entry_kept,
            entry_generated: map.len() - entry_kept,
            file_kept,
            file_dropped: file.len() - file_kept,
            missing: if around_spawn { cut.missing.len() } else { 0 },
            edge_cells: edges.len(),
            edge_ground: edges.iter().filter(|edge| edge.ground.is_some()).count(),
            ground: generator.ground(),
            ground_from_edge: generator.ground_from_edge(),
            seam: [seam(i32::min), seam(i32::max)],
            recipe_sources: generator.recipe().sources,
            stamped,
            stamp_generated,
            row: generator.row().name.as_str(),
            lots: generator.plots().len(),
            decorations: 0,
        };
        let template = generator.template().clone();
        Ok(Self {
            columns,
            entry: origins.into_iter().collect(),
            beyond: Beyond::Generated(Arc::new(generator)),
            template,
            flat: flat.summary(flat.full_chunks()),
            plaza: Some(Box::new(summary)),
        })
    }

    /// The columns of a whole hub stamped from a hub kit ([`crate::hub_plaza::PlazaStamp::assembled`])
    /// with no captured column under it. Each map column `stamp` covers is generated level at its
    /// ground, `surface` (grass without it) over the default layers, and then stamped. A
    /// [`Generator`] of `settings` behind them meets their edge.
    pub fn archive_hub(
        stamp: &crate::hub_plaza::PlazaStamp,
        surface: Option<Cell>,
        settings: GenSettings,
    ) -> Result<Self, WorldError> {
        let ground = stamp.ground();
        let mut recipe = crate::worldgen::Recipe::DEFAULT;
        if let Some(surface) = surface {
            recipe.depths[0] = surface;
        }
        let blank = ShellTemplate::blank();
        let origins = stamp.origins();
        let mut columns: HashMap<[i32; 2], Arc<ColumnData>> = HashMap::new();
        for &origin in &origins {
            check_origin(origin)?;
            // Heights of the column: the conversion is exact.
            let mut column = ColumnData::generated(origin, &blank, None, |_, y, _| {
                recipe.cell(ground, y as i32)
            })?;
            column.stamp_plaza(stamp);
            columns.insert(origin, Arc::new(column));
        }
        let generator = Generator::new(settings, &columns, Some(ground))?;
        let edges = generator.seam().edges();
        let span = |axis: usize| {
            let values = origins.iter().map(|origin| i64::from(origin[axis]));
            let (low, high) = (values.clone().min(), values.max());
            low.zip(high).map_or(0, |(low, high)| {
                usize::try_from((high - low) / i64::from(COLUMN_EDGE) + 1).unwrap_or(0)
            })
        };
        let [sx, sz] = provisional::HUB_SPAWN_COLUMN;
        let summary = PlazaSummary {
            around_spawn: origins.contains(&column_origin(sx, sz)),
            plaza_columns: columns.len(),
            box_columns: [span(0), span(1)],
            edge_cells: edges.len(),
            edge_ground: edges.iter().filter(|edge| edge.ground.is_some()).count(),
            ground: generator.ground(),
            ground_from_edge: generator.ground_from_edge(),
            seam: [ground, ground],
            recipe_sources: generator.recipe().sources,
            stamped: columns.len(),
            stamp_generated: columns.len(),
            row: generator.row().name.as_str(),
            lots: generator.plots().len(),
            ..PlazaSummary::default()
        };
        let template = generator.template().clone();
        Ok(Self {
            columns,
            entry: origins,
            beyond: Beyond::Generated(Arc::new(generator)),
            template,
            flat: FlatSummary {
                top: Some(ground),
                ..FlatSummary::default()
            },
            plaza: Some(Box::new(summary)),
        })
    }

    /// The columns of an adventure world: none of its own, every origin its `ground`'s
    /// ([`AdventureGround`]), and the origins `entry` the entry sends ([`ColumnSet::entry_origins`]).
    pub fn adventure(
        ground: AdventureGround,
        entry: impl IntoIterator<Item = [i32; 2]>,
    ) -> Result<Self, WorldError> {
        let mut origins = BTreeSet::new();
        for origin in entry {
            check_origin(origin)?;
            origins.insert(origin);
        }
        let template = ground.template().clone();
        Ok(Self {
            columns: HashMap::new(),
            entry: origins.into_iter().collect(),
            beyond: Beyond::Adventure(Arc::new(ground)),
            template,
            flat: FlatSummary::default(),
            plaza: None,
        })
    }

    /// The columns of a run's world: none of its own, every origin `pads`' ([`Pads`]), their chunks'
    /// fixed parts from `template`, and the origins `entry` the entry sends.
    pub fn pads(
        pads: Arc<Pads>,
        entry: impl IntoIterator<Item = [i32; 2]>,
        template: ShellTemplate,
    ) -> Result<Self, WorldError> {
        let mut origins = BTreeSet::new();
        for origin in entry {
            check_origin(origin)?;
            origins.insert(origin);
        }
        Ok(Self {
            columns: HashMap::new(),
            entry: origins.into_iter().collect(),
            beyond: Beyond::Pads(pads),
            template,
            flat: FlatSummary::default(),
            plaza: None,
        })
    }

    /// The columns of a delve's world: none of its own, every origin `ground`'s ([`DelveGround`],
    /// which keeps its chunks' fixed parts), `template` the set's, and the origins `entry` the
    /// entry sends.
    pub fn delve(
        ground: Arc<DelveGround>,
        entry: impl IntoIterator<Item = [i32; 2]>,
        template: ShellTemplate,
    ) -> Result<Self, WorldError> {
        let mut origins = BTreeSet::new();
        for origin in entry {
            check_origin(origin)?;
            origins.insert(origin);
        }
        Ok(Self {
            columns: HashMap::new(),
            entry: origins.into_iter().collect(),
            beyond: Beyond::Delve(ground),
            template,
            flat: FlatSummary::default(),
            plaza: None,
        })
    }

    /// The columns of a cave's world: none of its own, every origin `ground`'s ([`CaveGround`]),
    /// `template` the set's, and the origins `entry` the entry sends.
    pub fn geode(
        ground: Arc<CaveGround>,
        entry: impl IntoIterator<Item = [i32; 2]>,
        template: ShellTemplate,
    ) -> Result<Self, WorldError> {
        let mut origins = BTreeSet::new();
        for origin in entry {
            check_origin(origin)?;
            origins.insert(origin);
        }
        Ok(Self {
            columns: HashMap::new(),
            entry: origins.into_iter().collect(),
            beyond: Beyond::Geode(ground),
            template,
            flat: FlatSummary::default(),
            plaza: None,
        })
    }

    /// The columns of a world of flat ground: none of its own, `flat` at every origin, their
    /// chunks' fixed parts from `template`, and the origins `entry` the entry sends (a club's
    /// world, [`crate::club_world`]).
    pub fn flat_ground(
        flat: ColumnData,
        entry: impl IntoIterator<Item = [i32; 2]>,
        template: ShellTemplate,
    ) -> Result<Self, WorldError> {
        let mut origins = BTreeSet::new();
        for origin in entry {
            check_origin(origin)?;
            origins.insert(origin);
        }
        Ok(Self {
            columns: HashMap::new(),
            entry: origins.into_iter().collect(),
            beyond: Beyond::Flat(Arc::new(flat)),
            template,
            flat: FlatSummary::default(),
            plaza: None,
        })
    }

    /// Adds captured columns past the entry's: a column at an origin the set has already is left
    /// out. Returns how many were added and how many left out.
    pub fn add_captured(
        &mut self,
        columns: impl IntoIterator<Item = Arc<ColumnData>>,
    ) -> (usize, usize) {
        let (mut added, mut left_out) = (0, 0);
        let generated = self.beyond.is_generated();
        for column in columns {
            if generated || self.columns.contains_key(&column.origin) {
                left_out += 1;
                continue;
            }
            self.columns.insert(column.origin, column);
            added += 1;
        }
        (added, left_out)
    }

    /// Clears the captured lots (trvd: the hub's): every column whose owner is not `keep` loses
    /// it, and each of `lots`, by origin and floor, becomes an empty lot (`ColumnData::empty_lot`).
    /// Returns how many lost their owner.
    pub fn clear_lots(&mut self, keep: u64, lots: &[([i32; 2], i32)]) -> usize {
        let mut released = 0;
        for column in self.columns.values_mut() {
            if column.owner.is_some_and(|owner| owner != keep) {
                Arc::make_mut(column).owner = None;
                released += 1;
            }
        }
        for &(origin, floor) in lots {
            if let Some(column) = self.columns.get_mut(&origin) {
                Arc::make_mut(column).empty_lot(floor);
            }
        }
        released
    }

    /// The origins of the entry's columns, sorted. With generated ground
    /// ([`ColumnSet::with_plaza`]) they include the entry's origins outside the plaza and those
    /// it sends without a column.
    pub fn entry_origins(&self) -> &[[i32; 2]] {
        &self.entry
    }

    /// The column at `origin`, the entry's or a captured one; the plaza's with generated ground.
    pub fn column(&self, origin: [i32; 2]) -> Option<&Arc<ColumnData>> {
        self.columns.get(&origin)
    }

    /// Every column, the entry's and the captured ones (the plaza's with generated ground), in no
    /// order.
    pub fn columns(&self) -> impl Iterator<Item = &Arc<ColumnData>> + '_ {
        self.columns.values()
    }

    /// How many columns the set holds, the entry's and the captured ones.
    pub fn len(&self) -> usize {
        self.columns.len()
    }

    /// Whether the set holds no column (never, once made).
    pub fn is_empty(&self) -> bool {
        self.columns.is_empty()
    }

    /// What every other origin shows: the flat column or the generated ground.
    pub fn beyond(&self) -> &Beyond {
        &self.beyond
    }

    /// The generator of the ground behind the hub's plaza, when the set's beyond is that.
    pub fn generator(&self) -> Option<&Arc<Generator>> {
        self.beyond.generator()
    }

    /// The set with its generated ground growing its row's decorations of `decorations`
    /// ([`Generator::with_decorations`]); unchanged when the beyond is not generated.
    #[must_use]
    pub fn with_hub_decorations(
        mut self,
        decorations: &crate::adventure::decorations::Decorations,
    ) -> Self {
        if let Beyond::Generated(generator) = &self.beyond {
            let grown = Generator::clone(generator).with_decorations(decorations);
            if let Some(plaza) = &mut self.plaza {
                plaza.decorations = grown.decorations_found();
            }
            self.beyond = Beyond::Generated(Arc::new(grown));
        }
        self
    }

    /// The adventure world's ground, when the set's beyond is that ([`ColumnSet::adventure`]).
    pub fn adventure_ground(&self) -> Option<&Arc<AdventureGround>> {
        self.beyond.adventure()
    }

    /// Whether the column at `origin` is generated ground: the set holds none there and its
    /// beyond is generated, behind a plaza or in an adventure world.
    pub fn generates(&self, origin: [i32; 2]) -> bool {
        self.beyond.is_generated() && !self.columns.contains_key(&origin)
    }

    /// The shell template the ground beyond is made with.
    pub fn template(&self) -> &ShellTemplate {
        &self.template
    }

    /// How the flat column was made; with generated ground, the flat column's layers as
    /// [`ColumnSet::from_entry`] would take them, whose top is `H0`'s fallback.
    pub fn flat(&self) -> FlatSummary {
        self.flat
    }

    /// What [`ColumnSet::with_plaza`] kept and generated, by counts; `None` for a set of
    /// [`ColumnSet::from_entry`].
    pub fn plaza(&self) -> Option<&PlazaSummary> {
        self.plaza.as_deref()
    }

    /// Where the cells of `origin` come from: the set's own column, else the flat one or the
    /// generated ground.
    fn spot(&self, origin: [i32; 2]) -> Spot<'_> {
        match (self.columns.get(&origin), &self.beyond) {
            (Some(column), _) | (None, Beyond::Flat(column)) => Spot::Column(column),
            (None, Beyond::Generated(generator)) => Spot::Generated(generator),
            (None, Beyond::Adventure(ground)) => Spot::Adventure(ground),
            (None, Beyond::Pads(pads)) => Spot::Pads(pads, &self.template),
            (None, Beyond::Delve(ground)) => Spot::Delve(ground),
            (None, Beyond::Geode(ground)) => Spot::Geode(ground),
        }
    }
}

/// A cell change a column's blob lists to come ([`with_scheduled`]): a temporary block's restore.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scheduled {
    /// When, on the world's clock in seconds.
    pub time: f64,
    /// The cell.
    pub pos: [i32; 3],
    /// What it changes to.
    pub cell: Cell,
}

/// `bytes`, the encoded kiwi of a column whose anchors are `anchors`, with `scheduled` in its
/// scheduled list. The u32 count comes after the anchors (the shell's `anchor_pad`, 0 in
/// every column trvd keeps). Then each entry `{f64 time, zz x, zz y, zz z, u16 kind, u32
/// data, u16 light}` follows, in time order (`FUN_1408af240`, a map ordered by time).
fn with_scheduled(bytes: &mut Vec<u8>, anchors: &[Anchor], scheduled: &[Scheduled]) {
    use libretrv_content::varint;
    let zz_len = |v: i32| {
        let mut out = Vec::new();
        varint::write_uleb(u64::from(varint::zigzag32(v)), &mut out);
        out.len()
    };
    let anchors_len: usize = (anchors.iter())
        .map(|anchor| 1 + anchor.pos.iter().map(|&v| zz_len(v)).sum::<usize>())
        .sum();
    let at = kiwi::COLUMN_MAGIC.len() + 16 + anchors_len;
    let Some(count) = bytes.get_mut(at..at + 4) else {
        return;
    };
    let n = u32::try_from(scheduled.len()).unwrap_or(u32::MAX);
    count.copy_from_slice(&n.to_le_bytes());
    let mut sorted = scheduled.to_vec();
    sorted.sort_by(|a, b| a.time.total_cmp(&b.time));
    let mut list = Vec::new();
    for entry in sorted.iter().take(n as usize) {
        list.extend_from_slice(&entry.time.to_le_bytes());
        for v in entry.pos {
            varint::write_uleb(u64::from(varint::zigzag32(v)), &mut list);
        }
        list.extend_from_slice(&entry.cell.kind.to_le_bytes());
        list.extend_from_slice(&entry.cell.data.to_le_bytes());
        list.extend_from_slice(&entry.cell.light.to_le_bytes());
    }
    bytes.splice(at + 4..at + 4, list);
}

/// One map column as the client is sent it ([`ColumnTerrain::encode_column`]): what
/// `WORLD_MAP_DATA` carries in fields 0 to 2, 4 and 5. Field 3 never: overrides are in the cells.
#[derive(Clone, PartialEq, Eq)]
pub struct EncodedColumn {
    /// Field 0, the origin's x.
    pub x: i32,
    /// Field 1, the origin's z.
    pub z: i32,
    /// Field 2, the zlib blob of the `kiwid`.
    pub column: Arc<[u8]>,
    /// Field 4, the column's owner, an entity id; `None` leaves the field out.
    pub owner: Option<u64>,
    /// Field 5: whether the client applies field 4, owner 0 without it.
    pub apply_owner: bool,
}

impl fmt::Debug for EncodedColumn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EncodedColumn")
            .field("x", &self.x)
            .field("z", &self.z)
            .field("column", &format_args!("<{} bytes>", self.column.len()))
            .field("owner", &self.owner)
            .field("apply_owner", &self.apply_owner)
            .finish()
    }
}

/// Which cells hold a block (kind other than air) of one map column: the older form of a column.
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
    /// `kiwid`. A chunk without cells is read as air.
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
    #[cfg(test)]
    pub(crate) fn layered(
        origin: [i32; 2],
        solid: impl Fn(i32) -> bool,
    ) -> Result<Self, WorldError> {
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
        check_origin(origin)?;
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
}

/// 64-bit FNV-1a over `bytes`, continuing from `hash`.
pub(crate) fn fnv(hash: &mut u64, bytes: &[u8]) {
    for &byte in bytes {
        *hash ^= u64::from(byte);
        *hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
    }
}

/// The FNV-1a offset basis.
pub(crate) const FNV_START: u64 = 0xCBF2_9CE4_8422_2325;

/// The memo of encoded columns: one per origin, variant and whether edits are baked. Each is
/// kept while the baked cells stay the same. The least recently used is dropped past its
/// budget, tuning.yaml's `caches.column_memo_mib`. By default that is some thousands of
/// columns of 2 to 20 KB, every column of the hub capture in both variants (seen sizes).
struct Memo {
    entries: HashMap<MemoKey, MemoEntry>,
    bytes: usize,
    clock: u64,
    budget: usize,
    counts: MemoCounts,
}

impl Default for Memo {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            bytes: 0,
            clock: 0,
            budget: crate::data::Data::builtin()
                .tuning()
                .caches
                .column_memo_bytes(),
            counts: MemoCounts::default(),
        }
    }
}

/// What a terrain's columns cost it since it was made ([`ColumnTerrain::memo_counts`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemoCounts {
    /// Columns encoded from the memo.
    pub kept: u64,
    /// Columns made and encoded anew: not kept, or with block entities.
    pub made: u64,
    /// The time those took, generation included.
    pub made_time: Duration,
    /// Of those made, the ones the ground pool made ahead of the stream
    /// ([`ColumnTerrain::warm`]); the others were made on the world's thread.
    pub warmed: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct MemoKey {
    /// `None` for the flat column without edits, which is the same blob at every origin.
    origin: Option<[i32; 2]>,
    /// Always false for generated ground, which is the same in both variants.
    open: bool,
    edited: bool,
}

struct MemoEntry {
    baked: Vec<(u32, Cell)>,
    beside: Vec<(usize, Vec<(u32, Cell)>)>,
    blob: Arc<[u8]>,
    used: u64,
    /// Kept for good, outside the budget: a column of the set without edits.
    fixed: bool,
}

impl MemoEntry {
    /// What it counts against the memo's budget: its blob and its baked cells; nothing when fixed.
    fn bytes(&self) -> usize {
        if self.fixed {
            return 0;
        }
        let edits = self.beside.iter().map(|(_, cells)| cells.len());
        let cells = self.baked.len() + edits.sum::<usize>();
        self.blob.len() + cells * std::mem::size_of::<(u32, Cell)>()
    }
}

impl Memo {
    fn get(
        &mut self,
        key: &MemoKey,
        (baked, beside): (&[(u32, Cell)], &Beside),
    ) -> Option<Arc<[u8]>> {
        self.clock += 1;
        let clock = self.clock;
        let entry = self.entries.get_mut(key)?;
        if entry.baked != baked || entry.beside != beside {
            return None;
        }
        entry.used = clock;
        Some(Arc::clone(&entry.blob))
    }

    fn put(
        &mut self,
        key: MemoKey,
        (baked, beside): (&[(u32, Cell)], &Beside),
        blob: &Arc<[u8]>,
        fixed: bool,
    ) {
        self.clock += 1;
        let entry = MemoEntry {
            baked: baked.to_vec(),
            beside: beside.to_vec(),
            blob: Arc::clone(blob),
            used: self.clock,
            fixed,
        };
        self.bytes += entry.bytes();
        if let Some(old) = self.entries.insert(key, entry) {
            self.bytes -= old.bytes();
        }
        while self.bytes > self.budget && self.entries.len() > 1 {
            let Some(oldest) = self
                .entries
                .iter()
                .filter(|(k, entry)| **k != key && !entry.fixed)
                .min_by_key(|(_, entry)| entry.used)
                .map(|(k, _)| *k)
            else {
                break;
            };
            if let Some(old) = self.entries.remove(&oldest) {
                self.bytes -= old.bytes();
            }
        }
    }
}

/// Terrain from map columns: the columns' cells where there is one, the flat column or the
/// generated ground ([`Beyond`]) everywhere else.
#[derive(Clone)]
pub struct ColumnTerrain {
    inner: Arc<Inner>,
}

struct Inner {
    source: Source,
    ground: BlockId,
    spawn: Position,
    profile_id: String,
    memo: Mutex<Memo>,
    /// Its columns' cell classes ([`ColumnTerrain::class_at`]).
    classes: RwLock<KeptClasses>,
    /// What its columns do to their neighbours' light.
    shades: Mutex<KeptShades>,
    /// The threads that make its generated columns ahead of the stream
    /// ([`ColumnTerrain::attach_pool`]); none in tests.
    pool: OnceLock<Arc<GroundPool>>,
    /// The columns the pool is making, and those it failed to make.
    warming: Mutex<Warming>,
    /// Told each time a column leaves [`Warming::making`].
    settled: Condvar,
    /// The deflate level of the columns it encodes ([`ColumnTerrain::set_deflate_level`]).
    level: OnceLock<u32>,
}

/// The pool's columns of a terrain ([`ColumnTerrain::warm`]).
#[derive(Default)]
struct Warming {
    /// Being made.
    making: HashSet<[i32; 2]>,
    /// Whose making failed or panicked: ready, so the stream makes it when it sends it and logs
    /// why it cannot, as without a pool, instead of asking the pool again at every call.
    failed: HashSet<[i32; 2]>,
    /// When the stream last asked for each column being made ahead of it.
    asked: HashMap<[i32; 2], Instant>,
}

/// How long the stream may leave a column it asked the pool for unasked before the pool drops it
/// unmade: the stream asks again at each think while a player wants it.
const STALE_AFTER: Duration = Duration::from_secs(2);

/// A ground thread's place for work beside the columns it makes ([`ColumnTerrain::queue`]): past
/// those of the stream's next frame.
const BESIDE_RANK: u64 = 33;

/// Takes a column out of [`Warming::making`] when the pool's job ends, panic or not, into
/// [`Warming::failed`] unless it was made or dropped as stale.
struct Warmed {
    terrain: ColumnTerrain,
    origin: [i32; 2],
    made: bool,
    stale: bool,
}

impl Drop for Warmed {
    fn drop(&mut self) {
        let mut warming = self.terrain.warming();
        warming.making.remove(&self.origin);
        warming.asked.remove(&self.origin);
        if !self.made && !self.stale {
            warming.failed.insert(self.origin);
        }
        drop(warming);
        self.terrain.inner.settled.notify_all();
    }
}

/// What the terrain was made from.
enum Source {
    /// The older form ([`ColumnTerrain::new`]): which cells are solid, in the columns and, per
    /// height, beyond them.
    Solid {
        columns: HashMap<[i32; 2], BaseColumn>,
        beyond: Vec<bool>,
    },
    /// The model ([`ColumnTerrain::from_set`]).
    Cells(ColumnSet),
}

impl fmt::Debug for ColumnTerrain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ColumnTerrain")
            .field("columns", &self.column_count())
            .field("cells", &self.set().is_some())
            .field("beyond_top", &self.beyond_top())
            .field("spawn", &self.inner.spawn)
            .finish()
    }
}

impl ColumnTerrain {
    /// The terrain of `columns`, `beyond` elsewhere (`beyond[y]` for height `y`; heights past its
    /// end are air), with every block shown as the palette's ground block (picked as
    /// [`crate::FlatTerrain::plain`] picks it) and the spawn on the column `spawn_column`.
    pub fn new(
        columns: impl IntoIterator<Item = BaseColumn>,
        beyond: &[bool],
        blocks: &BlockCatalog,
        spawn_column: [i32; 2],
    ) -> Result<Self, WorldError> {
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
        Self::finish(
            Source::Solid {
                columns: map,
                beyond,
            },
            blocks,
            spawn_column,
            None,
        )
    }

    /// The terrain of the model `set`, with every block shown as the palette's ground block (picked
    /// as [`crate::FlatTerrain::plain`] picks it) and the spawn on the column `spawn_column`.
    pub fn from_set(
        set: ColumnSet,
        blocks: &BlockCatalog,
        spawn_column: [i32; 2],
    ) -> Result<Self, WorldError> {
        Self::finish(Source::Cells(set), blocks, spawn_column, None)
    }

    /// [`ColumnTerrain::from_set`] with the spawn at `spawn` itself rather than on its column's
    /// top block: a captured hub under a roof, whose top block is no floor, where its capture
    /// names the point its players stand on.
    pub fn from_set_at(
        set: ColumnSet,
        blocks: &BlockCatalog,
        spawn: Position,
    ) -> Result<Self, WorldError> {
        let column = spawn.block().map_or([0, 0], |block| [block.x, block.z]);
        Self::finish(Source::Cells(set), blocks, column, Some(spawn))
    }

    fn finish(
        source: Source,
        blocks: &BlockCatalog,
        spawn_column: [i32; 2],
        at: Option<Position>,
    ) -> Result<Self, WorldError> {
        let ground = blocks
            .pick(provisional::GROUND_BLOCK_PREFIXES)
            .ok_or_else(|| WorldError::InvalidContent("the block palette is empty".into()))?;
        /// What lies beyond the columns, for the profile id.
        enum Past {
            /// Per height, whether the flat profile's cell is solid.
            Layers(Vec<bool>),
            /// The generator's part of the id.
            Generated(String),
        }
        let mut digest = FNV_START;
        let (count, past) = match &source {
            Source::Solid { columns, beyond } => {
                let mut origins: Vec<&[i32; 2]> = columns.keys().collect();
                origins.sort_unstable();
                for origin in origins {
                    for value in origin {
                        fnv(&mut digest, &value.to_le_bytes());
                    }
                    for word in &columns[origin].solid {
                        fnv(&mut digest, &word.to_le_bytes());
                    }
                }
                (columns.len(), Past::Layers(beyond.clone()))
            }
            Source::Cells(set) => {
                let mut origins: Vec<&[i32; 2]> = set.columns.keys().collect();
                origins.sort_unstable();
                for origin in origins {
                    for value in origin {
                        fnv(&mut digest, &value.to_le_bytes());
                    }
                    for word in set.columns[origin].solid_words() {
                        fnv(&mut digest, &word.to_le_bytes());
                    }
                }
                let past = match &set.beyond {
                    Beyond::Flat(flat) => Past::Layers(
                        (0..kiwi::COLUMN_HEIGHT)
                            .map(|y| flat.cell(0, y, 0).is_some_and(|cell| cell.is_solid()))
                            .collect(),
                    ),
                    Beyond::Generated(generator) => Past::Generated(generator.profile()),
                    Beyond::Adventure(ground) => Past::Generated(ground.profile()),
                    Beyond::Pads(pads) => Past::Generated(pads.profile()),
                    Beyond::Delve(ground) => Past::Generated(ground.profile()),
                    Beyond::Geode(ground) => Past::Generated(ground.profile()),
                };
                (set.columns.len(), past)
            }
        };
        if let Past::Layers(beyond) = &past {
            for &solid in beyond {
                fnv(&mut digest, &[u8::from(solid)]);
            }
        }
        let mut inner = Inner {
            source,
            ground,
            spawn: Position::new(0.0, 0.0, 0.0),
            profile_id: String::new(),
            memo: Mutex::new(Memo::default()),
            classes: RwLock::default(),
            shades: Mutex::default(),
            pool: OnceLock::new(),
            warming: Mutex::new(Warming::default()),
            settled: Condvar::new(),
            level: OnceLock::new(),
        };
        // On the top block of the spawn's column. Over an adventure world's spawn shrine that's
        // its beam (kind 59), which stops no player. The arrival falls onto the shrine's floor,
        // as the official one does. The beam's height is a guess
        // (`libretrv_world::adventure::shrines`). The respawn and the void's rescue go to the
        // same spawn, the recall to the hub. The column is read only for a spawn not given: a
        // delve's region isn't made here.
        let [sx, sz] = spawn_column;
        let spawn = match at {
            Some(at) => at,
            None => {
                let floor = inner.top_solid_y(sx, sz).unwrap_or(-1);
                Position::standing_on(BlockPos::new(sx, floor, sz))
            }
        };
        inner.spawn = spawn;
        // A room's start may lie under its roof.
        if let Source::Cells(ColumnSet {
            beyond: Beyond::Pads(pads),
            ..
        }) = &inner.source
        {
            let [x, y, z] = pads.spawn();
            inner.spawn = Position::new(x, y, z);
        }
        inner.profile_id = match &past {
            Past::Layers(beyond) => format!(
                "columns/1 columns={count} digest={digest:016x} beyond={} ground={} \
                 spawn={sx},{sz}",
                top_of(beyond).map_or_else(|| "none".to_owned(), |y| y.to_string()),
                ground.0,
            ),
            Past::Generated(generated) => format!(
                "columns/2 columns={count} digest={digest:016x} beyond={generated} ground={} \
                 spawn={sx},{sz}",
                ground.0,
            ),
        };
        let terrain = Self {
            inner: Arc::new(inner),
        };
        if let Some(set) = terrain.set() {
            for (&origin, column) in &set.columns {
                terrain.keep_classes(ClassKey::Column(origin), column);
            }
            if let Beyond::Flat(flat) = &set.beyond {
                terrain.keep_classes(ClassKey::Flat, flat);
            }
        }
        Ok(terrain)
    }

    /// The class of the cell [`ColumnTerrain::shown_cell`] gives at `pos` in either variant
    /// ([`CellClass`]; opening keeps every kind's class). It comes from the classes the terrain
    /// keeps of its column. A map's columns have them from the start. Generated ground's have them
    /// once it is made ([`ColumnTerrain::encode_column`]), by the pool or at send, else at this
    /// first read.
    pub fn class_at(&self, pos: BlockPos) -> Option<CellClass> {
        let origin = column_origin(pos.x, pos.z);
        self.classes(origin)?.at(origin, pos)
    }

    /// Whether the terrain keeps the cell classes of the column at `origin` already
    /// ([`ColumnTerrain::class_at`]).
    pub fn has_classes(&self, origin: [i32; 2]) -> bool {
        self.class_key(origin)
            .is_some_and(|key| self.kept_classes().contains_key(&key))
    }

    /// The cell classes of the column at `origin`, made from its cells when none are kept; `None`
    /// for the older form and a column that cannot be made.
    pub(crate) fn classes(&self, origin: [i32; 2]) -> Option<Arc<ColumnClasses>> {
        let key = self.class_key(origin)?;
        if let Some(kept) = self.kept_classes().get(&key) {
            return Some(Arc::clone(kept));
        }
        let data = self.column_data(origin)?.ok()?;
        Some(self.keep_classes(key, &data))
    }

    /// Where the classes of the column at `origin` are kept (`Inner::classes`); `None` for the
    /// older form, which keeps none.
    fn class_key(&self, origin: [i32; 2]) -> Option<ClassKey> {
        let set = self.set()?;
        let flat = matches!(set.beyond, Beyond::Flat(_)) && !set.columns.contains_key(&origin);
        Some(if flat {
            ClassKey::Flat
        } else {
            ClassKey::Column(origin)
        })
    }

    /// Keeps the classes of `data` under `key` unless some are kept already, and gives the kept.
    fn keep_classes(&self, key: ClassKey, data: &ColumnData) -> Arc<ColumnClasses> {
        if let Some(kept) = self.kept_classes().get(&key) {
            return Arc::clone(kept);
        }
        let classes = Arc::new(data.classes());
        let mut kept = self
            .inner
            .classes
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let cap = crate::data::Data::builtin()
            .tuning()
            .caches
            .kept_class_columns;
        Arc::clone(kept.keep(key, classes, cap))
    }

    fn kept_classes(&self) -> std::sync::RwLockReadGuard<'_, KeptClasses> {
        self.inner
            .classes
            .read()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The highest solid height of the profile beyond the columns; with generated ground, its
    /// base height `H0` ([`Generator::ground`]); in an adventure world, its spawn plateau's
    /// ([`AdventureGround::plateau`]).
    pub fn beyond_top(&self) -> Option<i32> {
        match &self.inner.source {
            Source::Solid { beyond, .. } => top_of(beyond),
            Source::Cells(set) => match &set.beyond {
                Beyond::Flat(flat) => (0..COLUMN_HEIGHT).rev().find(|&y| {
                    usize::try_from(y)
                        .ok()
                        .and_then(|y| flat.cell(0, y, 0))
                        .is_some_and(|cell| cell.is_solid())
                }),
                Beyond::Generated(generator) => Some(generator.ground()),
                Beyond::Adventure(ground) => Some(ground.plateau()),
                Beyond::Pads(_) | Beyond::Delve(_) | Beyond::Geode(_) => None,
            },
        }
    }

    /// The highest `y` holding a block at the block column `(x, z)`.
    pub fn top_solid_y(&self, x: i32, z: i32) -> Option<i32> {
        self.inner.top_solid_y(x, z)
    }

    /// Whether the map column with minimum corner `origin` is one of the given columns.
    pub fn has_column(&self, origin: [i32; 2]) -> bool {
        match &self.inner.source {
            Source::Solid { columns, .. } => columns.contains_key(&origin),
            Source::Cells(set) => set.columns.contains_key(&origin),
        }
    }

    /// How many columns were given.
    pub fn column_count(&self) -> usize {
        match &self.inner.source {
            Source::Solid { columns, .. } => columns.len(),
            Source::Cells(set) => set.columns.len(),
        }
    }

    /// The model the terrain was made from ([`ColumnTerrain::from_set`]); `None` for the older
    /// form.
    pub fn set(&self) -> Option<&ColumnSet> {
        match &self.inner.source {
            Source::Solid { .. } => None,
            Source::Cells(set) => Some(set),
        }
    }

    /// The cell the client holds at `pos` as the model has it: the column's there, the flat
    /// column's or the generated ground's beyond the columns. `None` above or below
    /// the columns and for the older form.
    pub fn cell_at(&self, pos: BlockPos) -> Option<Cell> {
        self.inner.cell_at(pos)
    }

    /// Whether the cell at `pos` is generated ground surely of none of `kinds`, told for less than
    /// the cell takes ([`crate::AdventureGround::lacks`]).
    pub(crate) fn lacks(&self, pos: BlockPos, kinds: &[u16]) -> bool {
        let Source::Cells(set) = &self.inner.source else {
            return false;
        };
        let inside = (0..kiwi::COLUMN_HEIGHT as i32).contains(&pos.y);
        match set.spot(column_origin(pos.x, pos.z)) {
            Spot::Adventure(ground) if inside => ground.lacks(pos.to_array(), kinds),
            _ => false,
        }
    }

    /// The cell the client holds at `pos` in the open variant when `open`, as
    /// [`ColumnTerrain::encode_column`] sends it: [`ColumnTerrain::cell_at`], opened
    /// ([`open_cell`]) in a column the model holds; generated ground is the same in both.
    pub fn shown_cell(&self, pos: BlockPos, open: bool) -> Option<Cell> {
        let cell = self.inner.cell_at(pos)?;
        let opens = open && self.inner.generated_at(pos.x, pos.z).is_none();
        Some(if opens { open_cell(cell) } else { cell })
    }

    /// The column at `origin` as the model holds it, its cells [`ColumnTerrain::cell_at`]'s: the
    /// set's or the flat one, else made of the generated ground. `None` for the older form.
    pub(crate) fn column_data(
        &self,
        origin: [i32; 2],
    ) -> Option<Result<Cow<'_, ColumnData>, WorldError>> {
        let Source::Cells(set) = &self.inner.source else {
            return None;
        };
        Some(match set.spot(origin) {
            Spot::Column(data) => Ok(Cow::Borrowed(&**data)),
            Spot::Generated(generator) => generator.column(origin).map(Cow::Owned),
            Spot::Adventure(ground) => ground.column(origin).map(Cow::Owned),
            Spot::Pads(pads, template) => pads.column(origin, template).map(Cow::Owned),
            Spot::Delve(ground) => ground.column(origin).map(Cow::Owned),
            Spot::Geode(ground) => crate::geode::ground::column(ground, origin).map(Cow::Owned),
        })
    }

    /// The map column at `origin` as the client is sent it, opened when `open`, `baked` (sorted by
    /// index) over it ([`ColumnData::to_kiwi`]); the blob is kept per origin, variant and `baked`.
    pub fn encode_column(
        &self,
        origin: [i32; 2],
        open: bool,
        baked: &[(u32, Cell)],
    ) -> Result<EncodedColumn, WorldError> {
        self.encode_column_with(origin, open, baked, (&[], &[]), &[])
    }

    /// [`ColumnTerrain::encode_column`] with the block entities `bodies`
    /// ([`ColumnData::to_kiwi_with`]) and the restores to come `scheduled` ([`with_scheduled`]),
    /// failing as that one does. It is lit ([`crate::light`]), by the edits `beside` it too, but a
    /// captured column without edits, which keeps its own light.
    pub(crate) fn encode_column_with(
        &self,
        origin: [i32; 2],
        open: bool,
        baked: &[(u32, Cell)],
        (bodies, scheduled): (&[CellBody], &[Scheduled]),
        beside: &Beside,
    ) -> Result<EncodedColumn, WorldError> {
        check_origin(origin)?;
        let Source::Cells(set) = &self.inner.source else {
            return Err(WorldError::InvalidContent(
                "this terrain keeps no map cells to encode".to_owned(),
            ));
        };
        let spot = set.spot(origin);
        let edited = !baked.is_empty() || !beside.is_empty();
        let key = match spot {
            Spot::Column(_) => {
                let shared = !set.columns.contains_key(&origin) && !edited;
                MemoKey {
                    origin: (!shared).then_some(origin),
                    open,
                    edited,
                }
            }
            Spot::Generated(_)
            | Spot::Adventure(_)
            | Spot::Pads(..)
            | Spot::Delve(_)
            | Spot::Geode(_) => MemoKey {
                origin: Some(origin),
                open: false,
                edited,
            },
        };
        // The set's own columns without edits never change: compressed at zlib's best level once
        // (trvd encodes them all at startup) and kept for good.
        let fixed = matches!(spot, Spot::Column(_)) && !edited && bodies.is_empty();
        // A column with block entities or restores to come is made anew each time.
        let fresh = bodies.is_empty() && scheduled.is_empty();
        let kept = {
            let mut memo = self.memo();
            let kept = memo.get(&key, (baked, beside)).filter(|_| fresh);
            memo.counts.kept += u64::from(kept.is_some());
            kept
        };
        let blob = match kept {
            Some(blob) => blob,
            None => {
                let began = Instant::now();
                let official = kiwi::COLUMN_DEFLATE_LEVEL;
                // The flat column is the same everywhere, under the open sky.
                let lit = match spot {
                    Spot::Column(data) => edited || !(data.lit || key.origin.is_none()),
                    _ => true,
                };
                let around = lit.then(|| self.around(origin, baked, beside));
                let encode = |data: &ColumnData, open, level| {
                    data.encode_scheduled(open, (baked, bodies), scheduled, around.as_ref(), level)
                };
                // Generated ground keeps its classes as it is made, at the terrain's level; the
                // set's own columns without edits go at zlib's best level, once.
                let made = |data: ColumnData| {
                    self.keep_classes(ClassKey::Column(origin), &data);
                    encode(&data, false, *self.inner.level.get().unwrap_or(&official))
                };
                // A column of generated ground is kept without its edits as it was sent: its cells
                // come from there, not from the ground made again.
                let plain = MemoKey {
                    edited: false,
                    ..key
                };
                let edited = key.edited || !fresh;
                let sent = (edited && !matches!(spot, Spot::Column(_)))
                    .then(|| self.memo().get(&plain, (&[], &[])));
                let ready = self.shades().made.take(&origin);
                let blob: Arc<[u8]> = match (sent.flatten(), spot) {
                    (Some(sent), _) => made(ColumnData::of_blob(origin, &sent)?)?,
                    (_, Spot::Column(data)) => {
                        encode(data, open, if fixed { 9 } else { official })?
                    }
                    _ if let Some(ready) = ready => made(ready)?,
                    (_, Spot::Generated(generator)) => made(generator.column(origin)?)?,
                    (_, Spot::Adventure(ground)) => made(ground.column(origin)?)?,
                    (_, Spot::Pads(pads, template)) => made(pads.column(origin, template)?)?,
                    (_, Spot::Delve(ground)) => made(ground.column(origin)?)?,
                    (_, Spot::Geode(ground)) => {
                        made(crate::geode::ground::column(ground, origin)?)?
                    }
                }
                .into();
                let mut memo = self.memo();
                memo.counts.made += 1;
                memo.counts.made_time += began.elapsed();
                if fresh {
                    memo.put(key, (baked, beside), &blob, fixed);
                }
                blob
            }
        };
        let (owner, apply_owner) = match spot {
            Spot::Column(data) if open => (None, data.captured),
            Spot::Column(data) => (data.owner, data.apply_owner),
            Spot::Generated(_)
            | Spot::Adventure(_)
            | Spot::Pads(..)
            | Spot::Delve(_)
            | Spot::Geode(_) => (None, false),
        };
        Ok(EncodedColumn {
            x: origin[0],
            z: origin[1],
            column: blob,
            owner,
            apply_owner,
        })
    }

    /// What the blocks of the column at `origin`, its cells `baked` over it, and of those about it
    /// do to its light, the edits `beside` in them.
    fn around(&self, origin: [i32; 2], baked: &[(u32, Cell)], beside: &Beside) -> Around {
        std::array::from_fn(|i| {
            // Below 9.
            let [x, z] = [i as i32 % 3 - 1, i as i32 / 3 - 1].map(|step| step * COLUMN_EDGE);
            let shade = self.shade([origin[0] + x, origin[1] + z])?;
            let edits = match beside.iter().find(|(at, _)| *at == i) {
                Some((_, edits)) => edits,
                None if i == 4 => baked,
                None => &[],
            };
            Some(match edits {
                [] => shade,
                edits => Arc::new(shade.with(edits)),
            })
        })
    }

    /// What the column at `origin` does to light; a column of generated ground made for it is kept
    /// for its own encoding. `None` for one that cannot be made.
    fn shade(&self, origin: [i32; 2]) -> Option<Arc<Shade>> {
        let [cap, made_cap] = KeptShades::CAPS;
        let slot = {
            let mut kept = self.shades();
            Arc::clone(kept.shades.keep(origin, ShadeSlot::default(), Some(cap)))
        };
        let shade = slot.get_or_init(|| {
            let data = self.column_data(origin)?.ok()?;
            let shade = Arc::new(Shade::of(&data));
            if let Cow::Owned(data) = data
                && !self.is_encoded(origin)
            {
                self.shades().made.keep(origin, data, Some(made_cap));
            }
            Some(shade)
        });
        shade.clone()
    }

    fn shades(&self) -> std::sync::MutexGuard<'_, KeptShades> {
        let shades = self.inner.shades.lock();
        shades.unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the memo holds the column of generated ground at `origin`, without its edits.
    fn is_encoded(&self, origin: [i32; 2]) -> bool {
        let key = MemoKey {
            origin: Some(origin),
            open: false,
            edited: false,
        };
        self.memo().entries.contains_key(&key)
    }

    /// Has the columns of generated ground this terrain sends made by `pool`, ahead of the stream
    /// ([`crate::ground_pool`]). Every clone shares it; a second pool is ignored.
    pub fn attach_pool(&self, pool: &Arc<GroundPool>) {
        let _ = self.inner.pool.set(Arc::clone(pool));
    }

    /// Compresses the columns of generated ground this terrain encodes at deflate level `level`,
    /// 1 to 9, from now on (`world.column_deflate_level`): higher sends fewer bytes for more work
    /// once per column.
    pub fn set_deflate_level(&self, level: u32) {
        let _ = self.inner.level.set(level.clamp(1, 9));
    }

    /// Whether the stream may send the column at `origin` without making it now: always without a
    /// pool, for the columns of the model, once the pool made it ([`ColumnTerrain::warm`]) and
    /// once it failed to.
    pub fn is_ready(&self, origin: [i32; 2]) -> bool {
        if self.inner.pool.get().is_none() || self.warming().failed.contains(&origin) {
            return true;
        }
        let Source::Cells(set) = &self.inner.source else {
            return true;
        };
        match set.spot(origin) {
            Spot::Column(_) => true,
            Spot::Generated(_)
            | Spot::Adventure(_)
            | Spot::Pads(..)
            | Spot::Delve(_)
            | Spot::Geode(_) => self.is_encoded(origin),
        }
    }

    /// Has the pool make the columns at `origins` that are not ready and not already being made
    /// ([`ColumnTerrain::is_ready`]), ahead of the stream, the first first ([`Need::Ahead`]);
    /// nothing without a pool.
    pub fn warm(&self, origins: &[[i32; 2]]) {
        let Some(pool) = self.inner.pool.get() else {
            return;
        };
        let world = self.world();
        let now = Instant::now();
        for (rank, &origin) in (0u64..).zip(origins) {
            if self.is_ready(origin) {
                continue;
            }
            let mut warming = self.warming();
            warming.asked.insert(origin, now);
            if !warming.making.insert(origin) {
                continue;
            }
            drop(warming);
            let terrain = Arc::downgrade(&self.inner);
            pool.queue(Need::Ahead { world, rank }, move || {
                if let Some(inner) = terrain.upgrade() {
                    ColumnTerrain { inner }.make_queued(origin, true);
                }
            });
        }
    }

    /// Whether ground threads make its generated columns ([`ColumnTerrain::attach_pool`]).
    pub(crate) fn is_pooled(&self) -> bool {
        self.inner.pool.get().is_some()
    }

    /// Has the pool run `job` beside the columns it makes ahead of the stream
    /// ([`ColumnTerrain::warm`]), at [`BESIDE_RANK`]; nothing without a pool.
    pub(crate) fn queue(&self, job: impl FnOnce() + Send + 'static) {
        if let Some(pool) = self.inner.pool.get() {
            let (world, rank) = (self.world(), BESIDE_RANK);
            pool.queue(Need::Ahead { world, rank }, job);
        }
    }

    /// The terrain's address, which tells the worlds apart to the pool.
    fn world(&self) -> usize {
        Arc::as_ptr(&self.inner) as usize
    }

    /// Makes the columns at `origins` that are neither ready nor being made now, on the pool's
    /// threads and this one ([`Need::Now`]), and waits for them; without a pool, nothing: they
    /// are made when sent.
    pub fn make_now(&self, origins: &[[i32; 2]]) {
        let Some(pool) = self.inner.pool.get() else {
            return;
        };
        let mut queued = Vec::new();
        for &origin in origins {
            if self.is_ready(origin) || !self.warming().making.insert(origin) {
                continue;
            }
            let terrain = self.clone();
            pool.spawn(move || terrain.make_queued(origin, false));
            queued.push(origin);
        }
        pool.help();
        let mut warming = self.warming();
        while queued.iter().any(|origin| warming.making.contains(origin)) {
            warming = (self.inner.settled.wait(warming)).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// The pool's job of making the column at `origin`, unless made `ahead` of the stream and no
    /// longer asked for.
    fn make_queued(&self, origin: [i32; 2], ahead: bool) {
        let mut done = Warmed {
            terrain: self.clone(),
            origin,
            made: false,
            stale: false,
        };
        let asked = self.warming().asked.get(&origin).copied();
        if ahead && asked.is_none_or(|at| at.elapsed() > STALE_AFTER) {
            done.stale = true;
            return;
        }
        match self.encode_column(origin, false, &[]) {
            Ok(_) => {
                self.memo().counts.warmed += 1;
                done.made = true;
                self.plan_dungeons(origin);
            }
            Err(error) => {
                tracing::warn!(?origin, %error, "a column of ground could not be made");
            }
        }
    }

    /// Has the pool plan the portals of the dungeons in the map column at `origin`, once each: the
    /// walks through a big one take tens of milliseconds, which the world's thread would spend as
    /// a player comes near.
    fn plan_dungeons(&self, origin: [i32; 2]) {
        let Some(ground) = self.set().and_then(ColumnSet::adventure_ground) else {
            return;
        };
        for dungeon in ground.dungeons_to_plan(origin) {
            let ground = Arc::clone(ground);
            self.queue(move || {
                ground.dungeon_portals(&dungeon);
            });
        }
    }

    fn warming(&self) -> std::sync::MutexGuard<'_, Warming> {
        self.inner
            .warming
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Lets go of what it keeps to serve again faster, a resting world's (`crate::Instance::shed`):
    /// its encoded columns, its columns' cell classes and its adventure ground's memos, each made
    /// again the same when asked again. Its counts stay.
    pub(crate) fn shed(&self) {
        let memo = &mut *self.memo();
        (memo.entries, memo.bytes) = (HashMap::new(), 0);
        let classes = self.inner.classes.write();
        *classes.unwrap_or_else(PoisonError::into_inner) = KeptClasses::default();
        *self.shades() = KeptShades::default();
        if let Some(ground) = self.set().and_then(ColumnSet::adventure_ground) {
            ground.shed();
        }
    }

    /// What its columns cost it since it was made ([`ColumnTerrain::encode_column`]).
    pub fn memo_counts(&self) -> MemoCounts {
        self.memo().counts
    }

    fn memo(&self) -> std::sync::MutexGuard<'_, Memo> {
        self.inner
            .memo
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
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
    fn cell_at(&self, pos: BlockPos) -> Option<Cell> {
        let Source::Cells(set) = &self.source else {
            return None;
        };
        let y = usize::try_from(pos.y).ok()?;
        let [ox, oz] = column_origin(pos.x, pos.z);
        // Inside the column: 0 to 15.
        let (x, z) = ((pos.x - ox) as usize, (pos.z - oz) as usize);
        match set.spot([ox, oz]) {
            Spot::Column(column) => column.cell(x, y, z),
            Spot::Generated(generator) => {
                (y < kiwi::COLUMN_HEIGHT).then(|| generator.cell(pos.x, pos.y, pos.z))
            }
            Spot::Adventure(ground) => {
                (y < kiwi::COLUMN_HEIGHT).then(|| ground.cell(pos.x, pos.y, pos.z))
            }
            Spot::Pads(pads, _) => {
                (y < kiwi::COLUMN_HEIGHT).then(|| pads.cell(pos.x, pos.y, pos.z))
            }
            Spot::Delve(ground) => {
                (y < kiwi::COLUMN_HEIGHT).then(|| ground.cell(pos.x, pos.y, pos.z))
            }
            Spot::Geode(ground) => (y < kiwi::COLUMN_HEIGHT)
                .then(|| crate::geode::ground::cell(ground, [pos.x, pos.y, pos.z])),
        }
    }

    /// The generated ground at the block column `(x, z)`, when it is generated there.
    fn generated_at(&self, x: i32, z: i32) -> Option<Spot<'_>> {
        match &self.source {
            Source::Cells(set) => match set.spot(column_origin(x, z)) {
                Spot::Column(_) => None,
                spot => Some(spot),
            },
            Source::Solid { .. } => None,
        }
    }

    fn is_solid(&self, x: i32, y: i32, z: i32) -> bool {
        if !(0..COLUMN_HEIGHT).contains(&y) {
            return false;
        }
        match self.generated_at(x, z) {
            // The ground's cells, its lots' and its decorations'.
            Some(Spot::Generated(generator)) => return generator.is_solid(x, y, z),
            // The ground's and its decorations' cells; water is no block.
            Some(Spot::Adventure(ground)) => return ground.solid(x, y, z),
            Some(Spot::Column(_) | Spot::Pads(..) | Spot::Delve(_) | Spot::Geode(_)) | None => {}
        }
        match &self.source {
            Source::Solid { columns, beyond } => {
                let origin = column_origin(x, z);
                match columns.get(&origin) {
                    Some(column) => column.is_solid(x - origin[0], y, z - origin[1]),
                    None => beyond.get(y as usize).copied().unwrap_or_default(),
                }
            }
            Source::Cells(_) => self
                .cell_at(BlockPos::new(x, y, z))
                .is_some_and(|cell| cell.is_solid()),
        }
    }

    fn top_solid_y(&self, x: i32, z: i32) -> Option<i32> {
        match self.generated_at(x, z) {
            Some(Spot::Generated(generator)) => return Some(generator.top_solid(x, z)),
            Some(Spot::Adventure(ground)) => return Some(ground.top_solid(x, z)),
            Some(Spot::Column(_) | Spot::Pads(..) | Spot::Delve(_) | Spot::Geode(_)) | None => {}
        }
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

    fn ground(&self) -> Block {
        Block::Palette(self.inner.ground)
    }

    fn columns(&self) -> Option<&ColumnTerrain> {
        Some(self)
    }
}

#[cfg(test)]
mod tests {
    use libretrv_content::kiwi::{Cell, ChunkCells, KiwiChunk};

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

    /// A fixed part like the observed ones: sixteen floats of `seed`, the colour varint in 5
    /// bytes, the word 11, and a cell count of `cells`.
    fn fixed(seed: usize, cells: u32) -> [u8; kiwi::CHUNK_FIXED_LEN] {
        let mut out = kiwi::BLANK_FIXED;
        for i in 0..16 {
            let value = 0.25 + ((seed + i * 5) % 11) as f32 * 0.05;
            out[i * 4..i * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        out[64..69].copy_from_slice(&[0x8D, 0xE0, 0xB7, 0xDD, 0x00]);
        out[70..74].copy_from_slice(&11u32.to_le_bytes());
        out[74..78].copy_from_slice(&cells.to_le_bytes());
        out
    }

    /// Records of one block entity and one entity, as the chunk reader reads them.
    const RECORDS: [u8; 12] = [
        0x01, 0x02, 0x04, 0x06, 0x02, 0x2E, 0x1E, 0x01, 0x36, 0x02, 0x01, 0x1E,
    ];

    /// A column of everything the shell keeps: anchors, a stamp, fixed parts of their own per
    /// chunk, records in chunks with and without cells. Its cells are stone up to `top` with
    /// varied data and light, sky above. A plaza layer lies at `top` (kind 23 with bit 30 at x
    /// below 8, grass with bits 30 and 29 elsewhere). There are many distinct cells in chunk 1.
    fn rich_column(top: usize) -> KiwiColumn {
        let chunks = (0..kiwi::COLUMN_CHUNKS)
            .map(|k| {
                let low = k * kiwi::CHUNK_EDGE;
                let tail = if k % 3 == 0 {
                    RECORDS.to_vec()
                } else {
                    kiwi::NO_RECORDS.to_vec()
                };
                if low > top {
                    return KiwiChunk {
                        version: kiwi::KIWI_VERSION,
                        fixed: fixed(k, 0),
                        cells: None,
                        tail,
                    };
                }
                let mut cells = ChunkCells::filled(AIR_CELL);
                for y in 0..kiwi::CHUNK_EDGE {
                    for z in 0..kiwi::CHUNK_EDGE {
                        for x in 0..kiwi::CHUNK_EDGE {
                            let world_y = low + y;
                            let cell = if world_y == top {
                                if x < 8 {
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
                                }
                            } else if world_y < top {
                                Cell {
                                    kind: 3,
                                    data: (x + z) as u32 % 3,
                                    light: if k == 1 { (x * 16 + z) as u16 } else { 0 },
                                }
                            } else {
                                Cell {
                                    kind: 0,
                                    data: 0,
                                    light: SKY_LIGHT | ((y as u16) << 4),
                                }
                            };
                            cells.set(ChunkCells::index(x, y, z).unwrap(), cell);
                        }
                    }
                }
                let solid = cells.solid_count() as u32;
                KiwiChunk {
                    version: kiwi::KIWI_VERSION,
                    // At least the blocks, as the observed counts are.
                    fixed: fixed(k, solid + 7),
                    cells: Some(cells),
                    tail,
                }
            })
            .collect();
        KiwiColumn {
            version: kiwi::KIWI_VERSION,
            stamp: 353_301,
            reserved: 0,
            anchors: vec![
                Anchor {
                    tag: 8,
                    pos: [16, top as i32, 33],
                },
                Anchor {
                    tag: 6,
                    pos: [31, 2, 47],
                },
            ],
            anchor_pad: [0; 4],
            chunks,
        }
    }

    fn decode_blob(blob: &[u8]) -> KiwiColumn {
        KiwiColumn::decode(&kiwi::inflate_column(blob).unwrap()).unwrap()
    }

    /// A cave column's restores to come follow its anchors (`FUN_1408af240`). Their count comes
    /// where the shell keeps 0, then each `{f64 time, zz x, zz y, zz z, u16 kind, u32 data, u16
    /// light}`, earliest first. The rest of the column is unchanged.
    #[test]
    fn restores_follow_anchors_earliest_first() {
        let column = rich_column(40);
        let data = ColumnData::from_kiwi([16, 32], &column, &[], Some(1), true).unwrap();
        let plain = kiwi::inflate_column(&data.encode(false, &[]).unwrap()).unwrap();
        let cell = Cell {
            kind: 1,
            data: 0x10,
            light: 0,
        };
        let entry = |time, x| Scheduled {
            time,
            pos: [x, -3, 40],
            cell,
        };
        let level = kiwi::COLUMN_DEFLATE_LEVEL;
        let later = [entry(9.5, 17), entry(2.25, 16)];
        let blob = data.encode_scheduled(false, (&[], &[]), &later, None, level);
        let listed = kiwi::inflate_column(&blob.unwrap()).unwrap();
        let at = plain.iter().zip(&listed).position(|(a, b)| a != b).unwrap();
        assert!(!column.anchors.is_empty() && plain[at..at + 4] == [0; 4]);
        assert_eq!(listed[at..at + 4], [2, 0, 0, 0]);
        let mut list = Vec::new();
        for (time, x) in [(2.25f64, 0x20u8), (9.5, 0x22)] {
            list.extend_from_slice(&time.to_le_bytes());
            list.extend_from_slice(&[x, 0x05, 0x50, 1, 0, 0x10, 0, 0, 0, 0, 0]);
        }
        assert_eq!(listed[at + 4..at + 4 + list.len()], list);
        assert_eq!(listed[at + 4 + list.len()..], plain[at + 4..]);
    }

    #[test]
    fn column_round_trips_model() {
        let column = rich_column(40);
        let encoded = column.encode().unwrap();
        // Read back and encoded again, unchanged: byte for byte, its fixed parts, records,
        // anchors and stamp included, and the blob inflates to the same bytes.
        let data = ColumnData::from_kiwi([16, 32], &column, &[], Some(1), true).unwrap();
        assert_eq!(data.to_kiwi(false, &[]), column);
        assert_eq!(data.to_kiwi(false, &[]).encode().unwrap(), encoded);
        let blob = data.encode(false, &[]).unwrap();
        assert_eq!(kiwi::inflate_column(&blob).unwrap(), encoded);
        assert_eq!(blob, kiwi::deflate_column(&encoded).unwrap());
        assert_eq!(data.cell(3, 40, 7), column.cell(3, 40, 7));
        assert_eq!(data.cell(15, 17, 15), column.cell(15, 17, 15));
        assert_eq!(
            data.cell(0, 200, 0),
            Some(AIR_CELL),
            "a chunk without cells"
        );
        assert_eq!(data.cell(16, 0, 0), None);
        assert_eq!(data.cell(0, 256, 0), None);
        assert_eq!((data.owner(), data.applies_owner()), (Some(1), true));
        assert!(data.is_captured());
        assert_eq!(data.shell().anchors().len(), 2);
        assert_eq!(data.shell().stamp(), 353_301);

        // Overrides go into the cells, a chunk without cells gets cells around one, and the
        // column then encodes as the base with the overrides applied.
        let overrides = [
            ColumnOverride {
                chunk: 2,
                index: 5,
                cell: Cell {
                    kind: 1,
                    data: 1,
                    light: 0,
                },
            },
            ColumnOverride {
                chunk: 2,
                index: 6,
                cell: AIR_CELL,
            },
            ColumnOverride {
                chunk: 9,
                index: 4095,
                cell: Cell {
                    kind: 2,
                    data: 0x0001_0000,
                    light: 0,
                },
            },
        ];
        let data = ColumnData::from_kiwi([16, 32], &column, &overrides, None, false).unwrap();
        let mut expected = column.clone();
        for o in &overrides {
            let chunk = &mut expected.chunks[o.chunk];
            let cells = chunk
                .cells
                .get_or_insert_with(|| ChunkCells::filled(AIR_CELL));
            cells.set(usize::from(o.index), o.cell);
        }
        // The chunk that got cells counts its one block.
        expected.chunks[9].fixed[74..78].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(data.to_kiwi(false, &[]), expected);
        assert_eq!(decode_blob(&data.encode(false, &[]).unwrap()), expected);
        // An override of air in a chunk without cells leaves it without cells.
        let air = [ColumnOverride {
            chunk: 12,
            index: 0,
            cell: AIR_CELL,
        }];
        let data = ColumnData::from_kiwi([16, 32], &column, &air, None, false).unwrap();
        assert_eq!(data.to_kiwi(false, &[]), column);

        // Refused: an origin off the grid, an override outside the column.
        assert!(ColumnData::from_kiwi([8, 0], &column, &[], None, false).is_err());
        let outside = [ColumnOverride {
            chunk: 16,
            index: 0,
            cell: AIR_CELL,
        }];
        assert!(ColumnData::from_kiwi([0, 0], &column, &outside, None, false).is_err());
        let mut short = column.clone();
        short.chunks.pop();
        assert!(ColumnData::from_kiwi([0, 0], &short, &[], None, false).is_err());
    }

    #[test]
    fn opening_flips_only_bit_30() {
        let column = rich_column(40);
        let data = ColumnData::from_kiwi([48, 64], &column, &[], Some(1), true).unwrap();
        let protected = data.to_kiwi(false, &[]);
        let open = data.to_kiwi(true, &[]);
        assert_eq!(
            (open.stamp, &open.anchors, open.reserved),
            (protected.stamp, &protected.anchors, protected.reserved)
        );
        let mut changed = 0;
        for (got, was) in open.chunks.iter().zip(&protected.chunks) {
            assert_eq!((got.fixed, &got.tail), (was.fixed, &was.tail));
            let (Some(got), Some(was)) = (&got.cells, &was.cells) else {
                assert_eq!(got.cells.is_none(), was.cells.is_none());
                continue;
            };
            for i in 0..CHUNK_CELLS {
                let (now, before) = (got.get(i).unwrap(), was.get(i).unwrap());
                assert_eq!(now, open_cell(before));
                if now != before {
                    assert!(
                        before.kind == HARD_PLAZA_KIND || before.data & PROTECTED_CELL_BIT != 0
                    );
                    changed += 1;
                }
            }
        }
        // The plaza layer: 256 cells, each with bit 30.
        assert_eq!(changed, 256);
        assert_eq!(
            open.cell(3, 40, 7),
            Some(Cell {
                kind: OPEN_PLAZA_KIND,
                data: 0x2012_3456,
                light: 0
            })
        );
        assert_eq!(
            open.cell(12, 40, 7),
            Some(Cell {
                kind: 2,
                data: 0x2000_0001,
                light: 0
            })
        );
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

        // On the terrain: the owner as the official server sends it, or released
        // in the open variant.
        let set = ColumnSet::from_entry([data]).unwrap();
        let terrain = ColumnTerrain::from_set(set, &catalog(), [63, 64]).unwrap();
        let captured = terrain.encode_column([48, 64], false, &[]).unwrap();
        assert_eq!((captured.owner, captured.apply_owner), (Some(1), true));
        assert_eq!(decode_blob(&captured.column), protected);
        let opened = terrain.encode_column([48, 64], true, &[]).unwrap();
        assert_eq!((opened.owner, opened.apply_owner), (None, true));
        assert_eq!(decode_blob(&opened.column), open);
        // The flat column beyond has no owner either way.
        let flat = terrain.encode_column([1024, -512], true, &[]).unwrap();
        assert_eq!(
            (flat.x, flat.z, flat.owner, flat.apply_owner),
            (1024, -512, None, false)
        );
    }

    #[test]
    fn cells_are_packed_and_read_back() {
        let mut cells = ChunkCells::filled(AIR_CELL);
        assert!(matches!(ChunkStore::pack(&cells), ChunkStore::Uniform(c) if c == AIR_CELL));
        for distinct in [2usize, 3, 17, 255, 256, 257, 3000, 4096] {
            for i in 0..CHUNK_CELLS {
                let n = (i * 7919) % distinct;
                cells.set(
                    i,
                    Cell {
                        kind: (n % 5) as u16,
                        data: n as u32,
                        light: (n / 5) as u16,
                    },
                );
            }
            let store = ChunkStore::pack(&cells);
            assert_eq!(store.unpack(), cells, "{distinct} distinct cells");
            for i in [0, 1, 63, 64, 4095] {
                assert_eq!(Some(store.get(i)), cells.get(i));
            }
            let plain = matches!(store, ChunkStore::Plain(_));
            assert_eq!(plain, distinct > 3000, "{distinct} distinct cells");
        }
    }

    #[test]
    fn the_flat_column_copies_the_edge() {
        let bumped = |bump: usize| {
            let mut column = rich_column(40);
            if bump > 0 {
                let cells = column.chunks[2].cells.as_mut().unwrap();
                for y in 9..9 + bump {
                    cells.set(
                        ChunkCells::index(5, y, 5).unwrap(),
                        Cell {
                            kind: 3,
                            data: 0,
                            light: 0,
                        },
                    );
                }
            }
            column
        };
        let entry: Vec<ColumnData> = [((48, 48), 0), ((64, 48), 3), ((48, 64), 0), ((64, 64), 6)]
            .into_iter()
            .map(|((x, z), bump)| {
                ColumnData::from_kiwi([x, z], &bumped(bump), &[], Some(1), false).unwrap()
            })
            .collect();
        let set = ColumnSet::from_entry(entry).unwrap();
        let flat = set.flat();
        assert_eq!(flat.edge_columns, 4);
        assert_eq!(flat.profile_of, 4 * 256);
        // The data words of the stone vary with x + z, so the most common cell column is one of
        // a third of them. It's the first seen on a tie: local (0, 0) of (48, 48).
        assert!(flat.profile_count > 1, "{flat:?}");
        assert_eq!(flat.top, Some(40));
        assert_eq!(flat.full_chunks, 3);
        assert_eq!(
            set.entry_origins(),
            [[48, 48], [48, 64], [64, 48], [64, 64]]
        );

        // The flat column: the cell column at (0, 0) of (48, 48) at every (x, z), without anchors
        // or records, its fixed parts those of the captured chunks of its height without records.
        let beyond = set.beyond().flat().unwrap().to_kiwi(false, &[]);
        let source = rich_column(40);
        assert_eq!((beyond.stamp, beyond.anchors.len()), (0, 0));
        for x in [0, 7, 15] {
            for z in [0, 9, 15] {
                for y in [0, 20, 39, 40, 41, 47] {
                    assert_eq!(beyond.cell(x, y, z), source.cell(0, y, 0), "{x} {y} {z}");
                }
            }
        }
        for (k, chunk) in beyond.chunks.iter().enumerate() {
            assert!(chunk.has_no_records());
            match &chunk.cells {
                Some(cells) => {
                    assert_eq!(chunk.fixed_parts().cell_count, cells.solid_count() as u32);
                    assert_eq!(chunk.fixed[..74], fixed(k, 0)[..74], "chunk {k}");
                }
                None => assert_eq!(chunk.fixed, fixed(k, 0), "chunk {k}"),
            }
        }
        // It encodes and decodes back to the same column, as a generated one.
        let blob = set.beyond().flat().unwrap().encode(false, &[]).unwrap();
        assert_eq!(decode_blob(&blob), beyond);
        assert!(!set.beyond().flat().unwrap().is_captured());
        assert!(ColumnSet::from_entry(Vec::new()).is_err());

        // Captured columns past the entry's: one at an entry origin is left out.
        let mut set = set;
        let more = |x: i32, z: i32| {
            Arc::new(ColumnData::from_kiwi([x, z], &kiwi_column(50), &[], None, false).unwrap())
        };
        assert_eq!(
            set.add_captured([more(80, 48), more(64, 64), more(-16, 0)]),
            (2, 1)
        );
        assert_eq!(set.len(), 6);
        assert_eq!(set.entry_origins().len(), 4);
        assert!(set.column([80, 48]).is_some() && set.column([96, 48]).is_none());
    }

    #[test]
    fn generated_column_takes_template_parts() {
        let column = rich_column(40);
        let data = ColumnData::from_kiwi([0, 0], &column, &[], None, false).unwrap();
        let template = ShellTemplate::from_shells(&[data.shell()]);
        // A hill: blocks up to y 70 at x below 4, air elsewhere above 40.
        let hill = ColumnData::generated([32, -16], &template, None, |x, y, _| {
            if y <= 40 || (x < 4 && y <= 70) {
                Cell {
                    kind: 1,
                    data: 1,
                    light: 0,
                }
            } else {
                AIR_CELL
            }
        })
        .unwrap();
        assert_eq!(hill.origin(), [32, -16]);
        assert_eq!((hill.owner(), hill.applies_owner()), (None, false));
        let kiwi = hill.to_kiwi(false, &[]);
        for (k, chunk) in kiwi.chunks.iter().enumerate() {
            assert_eq!(chunk.cells.is_some(), k <= 4, "chunk {k}");
            if let Some(cells) = &chunk.cells {
                assert_eq!(chunk.fixed_parts().cell_count, cells.solid_count() as u32);
            }
        }
        // Chunk 3 has no captured chunk with cells at its height: one of another height.
        assert_eq!(kiwi.chunks[3].fixed[..74], fixed(0, 0)[..74]);
        assert_eq!(hill.cell(2, 70, 9).map(|c| c.kind), Some(1));
        assert_eq!(hill.cell(5, 70, 9), Some(AIR_CELL));
        let decoded = decode_blob(&hill.encode(false, &[]).unwrap());
        assert_eq!(decoded, kiwi);
        // A template with no chunk of the sort a column needs refuses it.
        let empty = ShellTemplate::from_shells(&[]);
        assert!(ColumnData::generated([0, 0], &empty, None, |_, _, _| AIR_CELL).is_err());
    }

    #[test]
    fn terrain_keeps_encoded_cells() {
        let entry: Vec<ColumnData> = [(48, 48), (64, 48), (48, 64), (64, 64)]
            .into_iter()
            .map(|(x, z)| ColumnData::from_kiwi([x, z], &rich_column(40), &[], Some(1), true))
            .collect::<Result<_, _>>()
            .unwrap();
        let set = ColumnSet::from_entry(entry).unwrap();
        let terrain = ColumnTerrain::from_set(set, &catalog(), [63, 64]).unwrap();
        assert_eq!(terrain.column_count(), 4);
        assert!(terrain.has_column([48, 64]) && !terrain.has_column([80, 64]));
        assert_eq!(terrain.beyond_top(), Some(40));
        assert_eq!(terrain.top_solid_y(70, 70), Some(40));
        assert_eq!(terrain.top_solid_y(-700, 7000), Some(40), "the flat column");
        assert_eq!(terrain.spawn(), Position::new(63.5, 41.0, 64.5));
        let plaza = terrain.cell_at(BlockPos::new(50, 40, 70)).unwrap();
        assert_eq!((plaza.kind, plaza.data), (HARD_PLAZA_KIND, 0x6012_3456));
        assert_eq!(
            terrain.cell_at(BlockPos::new(50, 41, 70)).map(|c| c.kind),
            Some(0)
        );
        assert_eq!(terrain.cell_at(BlockPos::new(50, -1, 70)), None);
        assert_eq!(terrain.cell_at(BlockPos::new(50, 256, 70)), None);
        assert_eq!(
            terrain.block_at(BlockPos::new(-3000, 40, 3000)),
            Block::Palette(BlockId(1))
        );
        assert_eq!(terrain.block_at(BlockPos::new(-3000, 41, 3000)), Block::Air);
        assert!(terrain.set().is_some());
        assert!(terrain.columns().is_some());

        // Encoded once per origin and variant while the baked cells stay the same.
        let first = terrain.encode_column([48, 64], false, &[]).unwrap();
        let again = terrain.encode_column([48, 64], false, &[]).unwrap();
        assert!(Arc::ptr_eq(&first.column, &again.column));
        let stone = Cell {
            kind: 3,
            data: 0,
            light: 0,
        };
        let index = column_index(2, 41, 2).unwrap();
        let edited = terrain
            .encode_column([48, 64], false, &[(index, stone)])
            .unwrap();
        assert_eq!(decode_blob(&edited.column).cell(2, 41, 2), Some(stone));
        assert!(!Arc::ptr_eq(&first.column, &edited.column));
        // The unedited one is still kept beside the edited one.
        let unedited = terrain.encode_column([48, 64], false, &[]).unwrap();
        assert!(Arc::ptr_eq(&first.column, &unedited.column));
        // The flat column is one blob at every origin.
        let a = terrain.encode_column([160, 0], false, &[]).unwrap();
        let b = terrain.encode_column([-32, 4096], false, &[]).unwrap();
        assert!(Arc::ptr_eq(&a.column, &b.column));
        assert_eq!((b.x, b.z), (-32, 4096));
        assert!(terrain.encode_column([8, 0], false, &[]).is_err());

        // The profile id is the older form's for the same solid cells.
        let entry: Vec<ColumnData> = [(48, 48), (64, 48), (48, 64), (64, 64)]
            .into_iter()
            .map(|(x, z)| ColumnData::from_kiwi([x, z], &rich_column(40), &[], None, false))
            .collect::<Result<_, _>>()
            .unwrap();
        let set = ColumnSet::from_entry(entry).unwrap();
        let beyond: Vec<bool> = (0..256)
            .map(|y| {
                set.beyond()
                    .flat()
                    .unwrap()
                    .cell(0, y, 0)
                    .is_some_and(|c| c.is_solid())
            })
            .collect();
        let bases = [(48, 48), (64, 48), (48, 64), (64, 64)]
            .map(|(x, z)| BaseColumn::from_kiwi([x, z], &rich_column(40)).unwrap());
        let old = ColumnTerrain::new(bases, &beyond, &catalog(), [63, 64]).unwrap();
        let new = ColumnTerrain::from_set(set, &catalog(), [63, 64]).unwrap();
        assert_eq!(old.profile_id(), new.profile_id());
        assert_eq!(old.spawn(), new.spawn());
        // The older form keeps no cells.
        assert_eq!(old.cell_at(BlockPos::new(50, 40, 70)), None);
        assert!(old.encode_column([48, 64], false, &[]).is_err());
        assert!(old.set().is_none());
    }

    #[test]
    fn materials_become_cells_verbatim() {
        let blue = PlacementMaterial {
            block_type: 24,
            flags: 0,
            value: 0x00_16_38,
        };
        assert_eq!(
            material_cell(blue),
            Some(Cell {
                kind: 24,
                data: 0x00_16_38,
                light: SOLID_LIGHT
            })
        );
        // A dirt item's dark value 0x000001 is the captured dirt's data word, 1, as in the captured
        // overrides (s9 section 6).
        let dirt = PlacementMaterial {
            block_type: 1,
            flags: 0,
            value: 1,
        };
        assert_eq!(material_cell(dirt).unwrap().data, 1);
        // Flags do not reach the cell; air and odd types make none.
        let glass = PlacementMaterial {
            block_type: 18,
            flags: 3,
            value: 0x2d_3b_92,
        };
        assert_eq!(material_cell(glass).unwrap().data >> 24, 0);
        for block_type in [0, -1, 70_000] {
            assert_eq!(
                material_cell(PlacementMaterial {
                    block_type,
                    flags: 0,
                    value: 0
                }),
                None
            );
        }
        assert_eq!(block_cell(&catalog(), Block::Air), Some(AIR_CELL));
        // The fixture's keys hold no material.
        assert_eq!(block_cell(&catalog(), Block::Palette(BlockId(0))), None);
        assert_eq!(column_index(1, 2, 3), Some(2 * 256 + 3 * 16 + 1));
        assert_eq!(column_index(15, 255, 15), Some(65_535));
        assert_eq!(column_index(16, 0, 0), None);
        assert_eq!(column_index(0, 256, 0), None);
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

    #[test]
    fn hub_plaza_matches_blueprint() {
        use std::path::PathBuf;

        use libretrv_content::blueprint::BoundingBox;
        use libretrv_content::dungeon::{
            Joint, Kit, KitKind, KitPiece, PieceCell, PieceCells, PieceObject, PieceShape,
        };

        use crate::dungeons::MemoryPieces;
        use crate::hub_plaza::PlazaStamp;
        use crate::worldgen::tests::{captured, plaza_floor};

        // A captured plaza of 2 x 2 columns, x 48 to 79 and z 64 to 95, its floor at 40.
        let entry: Vec<ColumnData> = [[48, 64], [64, 64], [48, 80], [64, 80]]
            .into_iter()
            .map(|origin| captured(origin, Some(1), true, plaza_floor(40)))
            .collect();
        // A blueprint of x -2 to 20, y -3 to 4 and z -2 to 3 about its origin: a colour voxel at
        // the origin, a trim voxel 3 east, grass over the origin, and a merchant's marker.
        let path = PathBuf::from("zq_plaza.blueprint");
        let mut source = MemoryPieces::new();
        let cell = |pos, kind| PieceCell {
            pos,
            kind,
            data: 0x0011_2233,
        };
        source.insert(
            path.clone(),
            PieceCells {
                cells: vec![cell([0, 0, 0], 21), cell([3, 0, 0], 24), cell([0, 1, 0], 2)],
                objects: vec![PieceObject {
                    pos: [2, 1, 1],
                    prefab: "npc/zq_merchant".into(),
                    turns: 0,
                    tilt: 0,
                }],
                ..PieceCells::default()
            },
        );
        let shape = PieceShape {
            name: "zq_plaza".into(),
            path,
            plug: Joint {
                number: 0,
                turns: 0,
                pos: [0, 0, 0],
            },
            sockets: Vec::new(),
            tags: Vec::new(),
            bounds: BoundingBox {
                min: [-2, -3, -2],
                max: [20, 4, 3],
            },
            collisions: Vec::new(),
            cells: 3,
        };
        let kit = Arc::new(Kit {
            name: "zq_plaza".into(),
            kind: KitKind::Lair,
            pieces: vec![KitPiece {
                shape: Arc::new(shape),
                quantity: 1,
                weight: 1.0,
            }],
            bounds: None,
            skipped: Vec::new(),
            folder: String::new(),
            captured: false,
        });
        // At (55, 40, 70) its box is x 53 to 75, y 37 to 44 and z 68 to 73: the columns (48, 64)
        // and (64, 64).
        let stamp = PlazaStamp::new(kit, &source, [55, 40, 70]).unwrap();
        assert_eq!(stamp.origins(), vec![[48, 64], [64, 64]]);
        let set =
            ColumnSet::with_stamped_plaza(entry, [], [], [55, 70], GenSettings::default(), &stamp)
                .unwrap();
        let cell = |x: i32, y: i32, z: i32| {
            let [ox, oz] = column_origin(x, z);
            let column = set.column([ox, oz]).expect("a plaza column");
            column
                .cell((x - ox) as usize, y as usize, (z - oz) as usize)
                .unwrap()
        };
        let marks = PROTECTED_CELL_BIT | NO_ITEM_CELL_BIT;
        // Its voxels, colour and trim as the plaza's kind, its grass as grass, each protected.
        for (at, kind) in [
            ([55, 40, 70], HARD_PLAZA_KIND),
            ([58, 40, 70], HARD_PLAZA_KIND),
            ([55, 41, 70], 2),
        ] {
            let got = cell(at[0], at[1], at[2]);
            assert_eq!(got.kind, kind, "{at:?}");
            assert_eq!(got.data & marks, marks, "{at:?}");
        }
        // Air in its box where it holds nothing, the captured floor gone; the captured ground
        // under its box kept; outside its box in a column it covers, air over the ground and the
        // captured floor at it.
        assert_eq!(cell(56, 40, 70).kind, 0);
        assert_eq!(cell(70, 40, 72).kind, 0);
        assert_eq!(cell(55, 36, 70).kind, 3);
        assert_eq!(cell(55, 41, 75).kind, 0);
        assert_eq!(cell(55, 40, 75).kind, HARD_PLAZA_KIND);
        // The plaza is the columns its box covers; the other captured columns are generated over.
        assert!(set.column([48, 80]).is_none());
        let summary = set.plaza().unwrap();
        assert_eq!((summary.stamped, summary.plaza_columns), (2, 2));
        // Its marker stands where it marks.
        let marker = &stamp.objects()[0];
        assert_eq!(
            (marker.path.as_str(), marker.cell),
            ("npc/zq_merchant", BlockPos::new(57, 41, 71))
        );
    }

    /// The set of the plaza tests: an entry of 3 x 3 columns around the spawn's column (48, 64),
    /// ground at 40. Of these, (48, 64) and (48, 80) have plaza floors (kind 23 with bit 30) and
    /// (64, 64) an owner. The others carry an owner not applied.
    fn plaza_set(seed: u64) -> ColumnSet {
        use crate::worldgen::tests::{captured, layered, plaza_floor};
        let mut entry = Vec::new();
        for x in [32, 48, 64] {
            for z in [48, 64, 80] {
                entry.push(match [x, z] {
                    origin @ ([48, 64] | [48, 80]) => {
                        captured(origin, None, false, plaza_floor(40))
                    }
                    origin @ [64, 64] => captured(origin, Some(1), true, layered(40)),
                    origin => captured(origin, Some(1), false, layered(40)),
                });
            }
        }
        let file = [
            captured([80, 64], None, false, plaza_floor(40)),
            captured([96, 96], None, false, layered(50)),
            captured([48, 64], None, false, layered(70)),
            captured([160, 160], None, false, plaza_floor(40)),
        ]
        .map(Arc::new);
        ColumnSet::with_plaza(entry, [[32, 96]], file, [63, 64], GenSettings { seed }).unwrap()
    }

    #[test]
    fn set_keeps_plaza_generates_rest() {
        use crate::worldgen::tests::{captured, layered, plaza_floor};
        let set = plaza_set(0);
        let summary = *set.plaza().unwrap();
        assert!(summary.around_spawn);
        assert_eq!(
            (
                summary.entry_columns,
                summary.entry_stubs,
                summary.file_columns,
                summary.file_at_entry
            ),
            (9, 1, 4, 1)
        );
        assert_eq!(
            (
                summary.protected_columns,
                summary.components,
                summary.away_columns
            ),
            (5, 2, 1),
            "the island is generated over"
        );
        assert_eq!(
            (summary.plaza_columns, summary.holes, summary.box_columns),
            (4, 0, [3, 2])
        );
        assert_eq!(
            (
                summary.entry_kept,
                summary.entry_generated,
                summary.file_kept,
                summary.file_dropped
            ),
            (3, 6, 1, 2)
        );
        // The plaza runs into eight origins the capture lacks: three north of (64, 64) and
        // (80, 64), three east of (80, 64), three south of (48, 80), the stub among them; the
        // corner (80, 48) counts once.
        assert_eq!(summary.missing, 8);
        // Of the 155 edge cells, the owned column's 32 have ground; the plaza floors do not.
        assert_eq!(
            (
                summary.edge_cells,
                summary.edge_ground,
                summary.ground,
                summary.ground_from_edge,
                summary.seam,
                summary.recipe_sources
            ),
            (155, 32, 40, true, [40, 40], 32)
        );
        let text = summary.to_string();
        assert!(
            text.starts_with("plaza of 4 columns around the spawn (3 by 2 columns, 0 holes kept)"),
            "{text}"
        );
        assert!(text.contains("H0 40 (the edge's median)"), "{text}");

        // The set holds the plaza's columns only; every entry origin goes out at the entry.
        assert_eq!(set.len(), 4);
        assert!(set.column([80, 64]).is_some() && set.column([32, 48]).is_none());
        let mut entry: Vec<[i32; 2]> = [32, 48, 64]
            .into_iter()
            .flat_map(|x| [48, 64, 80].map(|z| [x, z]))
            .collect();
        entry.push([32, 96]);
        entry.sort_unstable();
        assert_eq!(set.entry_origins(), entry);
        assert!(set.generates([32, 48]) && set.generates([5000, -16]));
        assert!(!set.generates([48, 64]) && !set.generates([80, 64]));
        assert!(set.beyond().flat().is_none() && set.generator().is_some());
        assert_eq!(
            set.flat().top,
            Some(40),
            "H0's fallback, as from_entry has it"
        );
        // Captured columns come only when the set is made.
        let mut more = set.clone();
        let extra = Arc::new(captured([400, 400], None, false, layered(40)));
        assert_eq!(more.add_captured([extra]), (0, 1));

        // The terrain: the spawn on the plaza, the profile id naming the generator.
        let terrain = ColumnTerrain::from_set(set, &catalog(), [63, 64]).unwrap();
        assert_eq!(terrain.spawn(), Position::new(63.5, 41.0, 64.5));
        assert_eq!(terrain.beyond_top(), Some(40));
        let id = terrain.profile_id();
        assert!(id.starts_with("columns/2 columns=4 digest="), "{id}");
        assert!(
            id.contains(" beyond=gen/2 seed=0 h0=40 row=default:"),
            "{id}"
        );
        assert!(id.ends_with(" ground=1 spawn=63,64"), "{id}");
        let again = ColumnTerrain::from_set(plaza_set(0), &catalog(), [63, 64]).unwrap();
        assert_eq!(again.profile_id(), id);
        let other = ColumnTerrain::from_set(plaza_set(9), &catalog(), [63, 64]).unwrap();
        assert_ne!(other.profile_id(), id);
        assert!(other.profile_id().contains(" beyond=gen/2 seed=9 h0=40 "));

        // A spawn whose column is not protected: the plaza is the entry's columns.
        let entry = [[48, 48], [64, 48], [48, 64], [64, 64]]
            .map(|origin| captured(origin, Some(1), false, layered(40)));
        let file = [Arc::new(captured([80, 64], None, false, plaza_floor(40)))];
        let set = ColumnSet::with_plaza(entry, [], file, [63, 64], GenSettings::default()).unwrap();
        let summary = *set.plaza().unwrap();
        assert!(!summary.around_spawn);
        assert_eq!(
            (
                summary.plaza_columns,
                summary.entry_kept,
                summary.file_dropped,
                summary.missing,
                summary.holes
            ),
            (4, 4, 1, 0, 0)
        );
        assert!(set.column([80, 64]).is_none());
        assert_eq!((summary.ground, summary.ground_from_edge), (40, true));
        assert!(
            summary.to_string().starts_with(
                "plaza of the entry's 4 columns (the spawn's column is not protected)"
            )
        );
        // Refused: no entry columns, a stub off the grid.
        let none = ColumnSet::with_plaza([], [], [], [63, 64], GenSettings::default());
        assert!(none.is_err());
        let one = || [captured([48, 64], None, false, plaza_floor(40))];
        assert!(
            ColumnSet::with_plaza(one(), [[8, 0]], [], [63, 64], GenSettings::default()).is_err()
        );
        assert!(
            ColumnSet::with_plaza(one(), [[16, 0]], [], [63, 64], GenSettings::default()).is_ok()
        );
    }

    #[test]
    fn ownerless_blob_in_both_variants() {
        let terrain = ColumnTerrain::from_set(plaza_set(0), &catalog(), [63, 64]).unwrap();
        for origin in [[32, 48], [-512, 96]] {
            let protected = terrain.encode_column(origin, false, &[]).unwrap();
            let open = terrain.encode_column(origin, true, &[]).unwrap();
            assert!(Arc::ptr_eq(&protected.column, &open.column), "{origin:?}");
            assert_eq!(
                (
                    protected.owner,
                    protected.apply_owner,
                    open.owner,
                    open.apply_owner
                ),
                (None, false, None, false)
            );
        }
        // Each origin its own column.
        let a = terrain.encode_column([-512, 96], false, &[]).unwrap();
        let b = terrain.encode_column([-528, 96], false, &[]).unwrap();
        assert_ne!(a.column, b.column);
        // The plaza's columns keep their owners and their two variants.
        let owned = terrain.encode_column([64, 64], false, &[]).unwrap();
        assert_eq!((owned.owner, owned.apply_owner), (Some(1), true));
        let released = terrain.encode_column([64, 64], true, &[]).unwrap();
        assert_eq!((released.owner, released.apply_owner), (None, true));
        let floor = terrain.encode_column([48, 64], false, &[]).unwrap();
        let opened = terrain.encode_column([48, 64], true, &[]).unwrap();
        assert_eq!(
            decode_blob(&floor.column).cell(2, 40, 2).map(|c| c.kind),
            Some(HARD_PLAZA_KIND)
        );
        assert_eq!(
            decode_blob(&opened.column).cell(2, 40, 2).map(|c| c.kind),
            Some(OPEN_PLAZA_KIND)
        );
    }

    #[test]
    fn generated_ground_bakes_edits() {
        let terrain = ColumnTerrain::from_set(plaza_set(0), &catalog(), [63, 64]).unwrap();
        let origin = [-64, 160];
        let (lx, lz) = (3usize, 9usize);
        let (wx, wz) = (origin[0] + 3, origin[1] + 9);
        let top = usize::try_from(terrain.top_solid_y(wx, wz).unwrap()).unwrap();
        let stone = Cell {
            kind: 3,
            data: 0,
            light: 0,
        };
        // A hole dug in the ground and a block put on it, over the column's own cells.
        let baked = [
            (column_index(lx, top, lz).unwrap(), AIR_CELL),
            (column_index(lx, top + 1, lz).unwrap(), stone),
        ];
        let plain = terrain.encode_column(origin, false, &[]).unwrap();
        let edited = terrain.encode_column(origin, false, &baked).unwrap();
        let edited_open = terrain.encode_column(origin, true, &baked).unwrap();
        assert!(Arc::ptr_eq(&edited.column, &edited_open.column));
        assert!(!Arc::ptr_eq(&plain.column, &edited.column));
        let (base, column) = (decode_blob(&plain.column), decode_blob(&edited.column));
        // The light is worked out over both (crate::light).
        let unlit = |cell: Option<Cell>| Cell {
            light: 0,
            ..cell.unwrap_or(AIR_CELL)
        };
        assert_eq!(column.cell(lx, top, lz).unwrap().kind, 0);
        assert_eq!(column.cell(lx, top + 1, lz), Some(stone));
        for (x, z) in [(lx, lz), (0, 0), (lx + 1, lz)] {
            for y in 0..256 {
                if (x, z) == (lx, lz) && (y == top || y == top + 1) {
                    continue;
                }
                assert_eq!(
                    unlit(column.cell(x, y, z)),
                    unlit(base.cell(x, y, z)),
                    "{x},{y},{z}"
                );
            }
        }
        // The unedited blob is still kept beside the edited one.
        let unedited = terrain.encode_column(origin, true, &[]).unwrap();
        assert!(Arc::ptr_eq(&plain.column, &unedited.column));
    }

    /// The terrain of an adventure world of tier 3 and seed 77, with fixed parts from a synthetic
    /// captured column.
    fn adventure_terrain() -> (ColumnTerrain, crate::AdventureGround) {
        adventure_terrain_of(3, 77)
    }

    /// The terrain of the world of `tier` and `seed`.
    fn adventure_terrain_of(tier: u8, seed: u32) -> (ColumnTerrain, crate::AdventureGround) {
        terrain_over(adventure_ground_of(tier, seed))
    }

    /// The ground of the world of `tier` and `seed`.
    fn adventure_ground_of(tier: u8, seed: u32) -> crate::AdventureGround {
        use crate::worlds::{TierWorld, ZoneLevel};
        adventure_ground_in(TierWorld::new(ZoneLevel::new(tier).unwrap(), seed))
    }

    /// The ground of `world`.
    fn adventure_ground_in(world: crate::worlds::TierWorld) -> crate::AdventureGround {
        let column = crate::worldgen::tests::captured(
            [0, 0],
            None,
            false,
            crate::worldgen::tests::layered(40),
        );
        let template = ShellTemplate::from_shells(&[column.shell()]);
        crate::AdventureGround::new(world, template).unwrap()
    }

    /// The streamed terrain of `ground`, and the ground.
    fn terrain_over(ground: crate::AdventureGround) -> (ColumnTerrain, crate::AdventureGround) {
        let set = ColumnSet::adventure(ground.clone(), [[0, 0], [-16, 0]]).unwrap();
        assert!(set.is_empty());
        assert_eq!(set.entry_origins(), [[-16, 0], [0, 0]]);
        assert!(set.generates([0, 0]) && set.generates([4_096, -4_096]));
        assert!(set.generator().is_none() && set.adventure_ground().is_some());
        let terrain = ColumnTerrain::from_set(set, &catalog(), ground.spawn_column()).unwrap();
        (terrain, ground)
    }

    #[test]
    fn adventure_world_streams_own_ground() {
        let (terrain, ground) = adventure_terrain();
        // The spawn stands on the plateau.
        let plateau = ground.plateau();
        let [x, z] = ground.spawn_column();
        assert_eq!(
            terrain.spawn(),
            Position::standing_on(BlockPos::new(x, plateau, z))
        );
        assert_eq!(terrain.beyond_top(), Some(plateau));
        assert!(
            terrain.profile_id().contains(&format!(
                " beyond=adventure/{} tier=3 seed=77 recipe=4 decor=",
                crate::adventure::ADVENTURE_VERSION
            )),
            "{}",
            terrain.profile_id()
        );
        let block = Block::Palette(BlockId(1));
        // The spawn's column, a biome's and the sea's past the edge.
        for origin in [[0, 0], [400, -416], [3_008, 0]] {
            let plain = terrain.encode_column(origin, false, &[]).unwrap();
            let open = terrain.encode_column(origin, true, &[]).unwrap();
            assert!(Arc::ptr_eq(&plain.column, &open.column), "{origin:?}");
            assert_eq!((plain.owner, plain.apply_owner), (None, false));
            let column = decode_blob(&plain.column);
            assert_eq!(column, ground.column(origin).unwrap().to_kiwi(false, &[]));
            for (x, z) in [(0, 0), (5, 11), (15, 15)] {
                let (wx, wz) = (origin[0] + x as i32, origin[1] + z as i32);
                let height = ground.height(wx, wz);
                for y in 0..256 {
                    let held = column.cell(x, y, z).unwrap_or(AIR_CELL);
                    let pos = BlockPos::new(wx, y as i32, wz);
                    assert_eq!(terrain.cell_at(pos), Some(held), "{pos:?}");
                }
                // The ground is solid, the water and the air above it are not; a plant or ore
                // on it is, and the top is the highest of them.
                let solid = |y: i32| {
                    terrain
                        .cell_at(BlockPos::new(wx, y, wz))
                        .is_some_and(|cell| cell.kind != 0 && cell.kind != 19)
                };
                let top = (0..256).rev().find(|&y| solid(y));
                assert!(top.is_some_and(|top| top >= height), "({wx}, {wz})");
                assert_eq!(terrain.top_solid_y(wx, wz), top);
                for y in [height, height + 1, height + 2] {
                    let expected = if solid(y) { block } else { Block::Air };
                    assert_eq!(terrain.block_at(BlockPos::new(wx, y, wz)), expected);
                }
            }
        }
    }

    #[test]
    fn adventure_caves_air_ore_block() {
        // A world whose caves open some hillsides near the spawn: tier 3's of trvd's first recipe,
        // whose Radiant Ruins keep the legacy shape and its tunnels.
        use crate::worlds::{TierWorld, ZoneLevel};
        let world = TierWorld {
            recipe: 1,
            ..TierWorld::new(ZoneLevel::new(3).unwrap(), 16)
        };
        let (terrain, ground) = terrain_over(adventure_ground_in(world));
        let block = Block::Palette(BlockId(1));
        let (mut cave, mut ore, mut opening) = (None, None, None);
        for i in 0..400 {
            if cave.is_some() && ore.is_some() && opening.is_some() {
                break;
            }
            let origin = [(i % 20) * 128 - 1_280, (i / 20) * 128 - 1_280];
            let column = ground.column(origin).unwrap();
            for x in 0..16usize {
                for z in 0..16usize {
                    let (wx, wz) = (origin[0] + x as i32, origin[1] + z as i32);
                    let height = ground.height(wx, wz);
                    if opening.is_none() && ground.open(wx, wz) {
                        opening = Some((wx, wz, height));
                    }
                    for y in 4..height {
                        let pos = BlockPos::new(wx, y, wz);
                        match column.cell(x, y as usize, z) {
                            Some(cell) if cell == crate::adventure::CAVE_AIR => {
                                cave.get_or_insert(pos);
                            }
                            Some(cell) if cell.kind == crate::adventure::ORE_KIND => {
                                ore.get_or_insert((pos, cell));
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        // A cave's cell is air to the world, as the column the client holds has it.
        let cave = cave.expect("a cave");
        assert_eq!(terrain.cell_at(cave), Some(crate::adventure::CAVE_AIR));
        assert_eq!(terrain.block_at(cave), Block::Air);
        // Ore is a block.
        let (at, cell) = ore.expect("ore");
        assert_eq!(terrain.cell_at(at), Some(cell));
        assert_eq!(terrain.block_at(at), block);
        // An opening's top lies under its surface, which is air.
        let (x, z, height) = opening.expect("an opening");
        let top = terrain.top_solid_y(x, z).unwrap();
        assert!(top < height, "({x}, {z}): {top} under {height}");
        assert_eq!(terrain.block_at(BlockPos::new(x, height, z)), Block::Air);
        assert_eq!(terrain.block_at(BlockPos::new(x, top, z)), block);
        assert_eq!(terrain.cell_at(BlockPos::new(x, height, z)), Some(AIR_CELL));
    }

    #[test]
    fn terrain_compresses_at_its_level() {
        let (terrain, ground) = adventure_terrain();
        terrain.set_deflate_level(9);
        let raw = ground
            .column([0, 0])
            .unwrap()
            .to_kiwi(false, &[])
            .encode()
            .unwrap();
        let blob = terrain.encode_column([0, 0], false, &[]).unwrap().column;
        assert_eq!(*blob, *kiwi::deflate_column_at(&raw, 9).unwrap());
        assert!(blob.len() <= kiwi::deflate_column(&raw).unwrap().len());
        assert_eq!(kiwi::inflate_column(&blob).unwrap(), raw);
    }

    /// An edited column of generated ground is the same bytes from its kept blob as from its
    /// ground, with an edit in a chunk of air too and with a block entity.
    #[test]
    fn edited_columns_reuse_their_blob() {
        let origin = [64, -96];
        let cell = |kind| Cell { kind, ..AIR_CELL };
        let floor = adventure_terrain().0.top_solid_y(70, -90).unwrap() as usize;
        let at = |y| column_index(6, y, 6).unwrap();
        let baked = [
            (at(floor), cell(3)),
            (at(floor + 1), cell(0)),
            (at(240), cell(2)),
        ];
        let body: CellBody = (at(floor), Arc::from(&[30u8][..]));
        let bodies = [body];
        let encoded = |plain: bool, bodies: &[CellBody]| {
            let (terrain, _) = adventure_terrain();
            if plain {
                terrain.encode_column(origin, false, &[]).unwrap();
            }
            let column = terrain.encode_column_with(origin, false, &baked, (bodies, &[]), &[]);
            let made = terrain.memo_counts().made;
            (column.unwrap().column, made)
        };
        for bodies in [&[][..], &bodies[..]] {
            let (anew, kept) = (encoded(false, bodies), encoded(true, bodies));
            assert_eq!((anew.1, kept.1), (1, 2));
            assert_eq!(anew.0, kept.0);
            let column = decode_blob(&kept.0);
            assert_eq!(column.cell(6, 240, 6).map(|cell| cell.kind), Some(2));
        }
    }

    #[test]
    fn pool_drops_unrequested_columns() {
        let (terrain, _) = adventure_terrain();
        let pool = GroundPool::new(2).unwrap();
        terrain.attach_pool(&pool);
        let entry = [[0, 0], [-16, 0], [0, 16], [16, 16]];
        assert!(!entry.iter().any(|&origin| terrain.is_ready(origin)));
        terrain.make_now(&entry);
        assert!(entry.iter().all(|&origin| terrain.is_ready(origin)));
        assert!(terrain.warming().making.is_empty());
        // A column the stream asked for long ago is dropped unmade when its turn comes, and is
        // asked for again later, not taken as failed.
        let far = [1_600, 1_600];
        let long_ago = Instant::now() - 2 * STALE_AFTER;
        terrain.warming().making.insert(far);
        terrain.warming().asked.insert(far, long_ago);
        terrain.make_queued(far, true);
        let warming = terrain.warming();
        assert!(!warming.making.contains(&far) && !warming.failed.contains(&far));
        drop(warming);
        assert!(!terrain.is_ready(far));
    }

    #[test]
    fn adventure_memo_within_budget() {
        let (terrain, _) = adventure_terrain();
        let first = terrain.encode_column([1_024, 1_024], false, &[]).unwrap();
        let budget = first.column.len() * 6;
        terrain
            .inner
            .memo
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .budget = budget;
        for i in 0..20 {
            terrain
                .encode_column([1_024 + 16 * i, 2_048], false, &[])
                .unwrap();
        }
        let memo = terrain
            .inner
            .memo
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        assert!(memo.bytes <= budget, "{} of {budget}", memo.bytes);
        assert!(memo.entries.len() < 20);
    }

    #[test]
    fn an_adventure_worlds_decorations_are_blocks() {
        use crate::adventure::{Decoration, Decorations};
        let (_, bare) = adventure_terrain();
        let trunk = Cell {
            kind: 21,
            data: 0x12_3456,
            light: 0,
        };
        let tree = Decoration::new("e_fl_tree_orange_04", (0..6).map(|y| ([0, y, 0], trunk)));
        let ground = bare.with_decorations(Arc::new(Decorations::new([tree])));
        let placed = ground.decorations_in([-1_200, -1_200], [1_200, 1_200]);
        let [x, y, z] = placed
            .first()
            .expect("a tree in the starting region")
            .origin;
        let set = ColumnSet::adventure(ground, []).unwrap();
        let terrain = ColumnTerrain::from_set(set, &catalog(), [0, 0]).unwrap();
        let block = Block::Palette(BlockId(1));
        assert_eq!(terrain.cell_at(BlockPos::new(x, y + 5, z)), Some(trunk));
        assert_eq!(terrain.block_at(BlockPos::new(x, y + 5, z)), block);
        assert_eq!(terrain.block_at(BlockPos::new(x, y + 6, z)), Block::Air);
        assert_eq!(terrain.top_solid_y(x, z), Some(y + 5));
        let column = decode_blob(
            &terrain
                .encode_column(column_origin(x, z), false, &[])
                .unwrap()
                .column,
        );
        let origin = column_origin(x, z);
        let at = ((x - origin[0]) as usize, (z - origin[1]) as usize);
        assert_eq!(column.cell(at.0, (y + 5) as usize, at.1), Some(trunk));
    }

    /// A delve's column keeps a chunk of cave air (data 0) with its cells, its count 1, where
    /// `generated` drops it as before. A column no chunk of which differs from the blank is the
    /// same bytes either way. So other worlds' columns are as they were.
    #[test]
    fn kept_cave_chunk_spares_others() {
        let shell = ShellTemplate::blank();
        let cell = |kind: u16, data: u32| Cell {
            kind,
            data,
            light: 0,
        };
        let cave = |_: usize, y: usize, _: usize| match y {
            0..16 => cell(3, 0),
            16..32 => cell(0, 0),
            _ => cell(0, 1),
        };
        let blank = cell(0, 1);
        let kept = Kept { chunk: None, blank };
        let plain = ColumnData::generated([0, 0], &shell, None, cave).unwrap();
        assert!(plain.has_cells(0) && !plain.has_cells(1));
        let delve = ColumnData::generated_kept([0, 0], &shell, &kept, cave).unwrap();
        assert!(delve.has_cells(1) && !delve.has_cells(2));
        assert_eq!(
            delve.to_kiwi(false, &[]).chunks[1].fixed_parts().cell_count,
            1
        );
        assert_eq!(delve.cell(3, 20, 3).map(|c| c.data), Some(0));
        let ground = |_: usize, y: usize, _: usize| if y < 40 { cell(3, 0) } else { blank };
        let plain = ColumnData::generated([16, 0], &shell, None, ground).unwrap();
        let delve = ColumnData::generated_kept([16, 0], &shell, &kept, ground).unwrap();
        assert_eq!(
            plain.encode(false, &[]).unwrap(),
            delve.encode(false, &[]).unwrap()
        );
    }
}
