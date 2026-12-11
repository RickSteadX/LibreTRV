//! Liquid flow: trvd runs it, and the client draws the cells it is sent. The rules, each with its
//! evidence:
//! - The client moves no liquid: its flowing kinds override only their box (FACT `FUN_140559db0`),
//!   and the official server sent each step as a block change (OBSERVED, 485 flow cells). So each
//!   tick's steps go out as one [`WorldEvent::BlocksChanged`].
//! - A flowing cell's data word holds its level, 1 to 8, in bits 0 to 3, and bit 4 when it falls
//!   (0x18); a still cell's bit 4 says a liquid lies on it (FACT `FUN_14055cb20`, `FUN_140585630`;
//!   OBSERVED). A row of data/liquids.yaml without `levels` gives every flowing cell data 0.
//! - A cell takes, of its liquid and in this order, the falling form when the cell above holds the
//!   liquid, the still form between two still sides, the flowing form one level below its highest
//!   side (a still or on source side feeds 9, a falling one 8), down to its row's reach, else
//!   nothing (OBSERVED, the goldens' flow sets; WIKI the reach of 8).
//! - A side that pours down feeds nothing sideways: one with open air below, or a flowing one over
//!   its own liquid (OBSERVED: a 47-cell chocolate fall laid no side cell until it landed; ours
//!   that a still side over its liquid, a lake's top, still feeds).
//! - A sheet of a row with `seeks` runs toward the nearest drop: a cell its liquid has not
//!   reached yet takes it only from a side that spreads its way, to those of the side's open or
//!   flowing neighbours nearest a cell it would fall from (open air or its liquid under it)
//!   within `seeks` blocks, or every way where none lies so near; a cell the liquid holds already
//!   is fed by any side, as above (OBSERVED aw, notes wg2 f.md: re-flowed from their still cells
//!   on the capture's own ground, Dragon's Teeth's lava tops 13.6 % of the block columns with 4,
//!   35.0 % every way, the capture 12.5 %; Neon City's plasma 3.5 and 6.2 %, the capture 2.9 %;
//!   Minecraft's slope search; the client's flowing types hold no flow code, FACT). So a spill
//!   runs down a staircase as a stream and fans out only where no drop lies near.
//! - A liquid never enters another's cell, and a still cell under any liquid takes bit 4
//!   (OBSERVED: plasma over water 90 times).
//! - A changed cell's six neighbours look again a step later, reading their neighbours then
//!   (INFERRED the late read, which settles to the same cells with fewer messages). The step is
//!   the row's `flow_step_ms` for a neighbour that shows the liquid flowing or falling, its
//!   `step_ms` for one that shows it still or an on source, and for an air cell or a plant the
//!   one the changed cell's new form names (OBSERVED aw, data/liquids.yaml's header: water's 7
//!   ticks of 40.5 ms from a flowing cell and 4 from a still one or for a cover; lava's falls 1.5
//!   to 4.5 s; UNKNOWN milk's and balefire's steps and acid's reach). A disturbance's cells take
//!   the step of a change to air.
//! - Flowed cells sit in a layer of their own, never saved, shown over air, a plant or a form of
//!   their liquid they rank at or above: a liquid cell the world holds is raised or covered, never
//!   lowered, and shows again where nothing feeds it (ours). A flow enters a plant's cell as air
//!   (OBSERVED aw: 114 flows into tufts, flowers and reeds, kinds 8, 34, 63 and 106, none after a
//!   hit on the plant), and the plant shows again where the flow recedes (ours: the plant is the
//!   world's own cell, kept under the layer).
//! - Only a disturbance wakes the flow: every change of the world's cells goes out through
//!   `Instance::tell_changes`, which wakes it (`Instance::wake_changes`), and a cornerstone
//!   that stands wakes its lot's liquids (`Instance::wake_lot`; OBSERVED, a cornerstone's source
//!   flowed 0.16 s after its cells arrived); one picked up takes its lot's flowed cells with it
//!   (ours: still cells hold each other up). A map column of generated ground, the first time
//!   its world sends it, wakes the liquid cells of it that a flow can leave
//!   (`Instance::settle_loaded`, [`crate::adventure`]'s overlay module): the official server
//!   settles world-gen liquid as it loads a column (OBSERVED aw, 233,436 changes with no
//!   player's near them, seconds after their column arrived). trvd runs that flow at once, up
//!   to `LOAD_LOOKS` looks a tick, so the column goes out with its flows in it, and the rest
//!   at the ticks as any flow (ours); the flows queued before keep to their ticks. A column
//!   sent once those looks ran out waits, outside the queue, for the next ticks' looks, oldest
//!   first: a full queue never drops a column's settle, which nothing would wake again (ours: a
//!   zone of lava channels sent at once once filled two thirds of the queue). A stored liquid
//!   sits still until a change beside it or its lot standing again.
//! - A block converter's liquid (the Hydrakken's acid, `crate::converters`) wakes the flow as its
//!   holder's patch, and the cells the patch flowed go back in its revert's batch whatever they
//!   show (OBSERVED 103-463: 155 cells in one batch). A new flowed cell belongs to what feeds it,
//!   a flowed cell's disturbance or the patch of a converter's cell, and only else to the change
//!   that woke it (ours), so a patch's liquid never outlives it where another change woke it (the
//!   Uplands' plasma mortars, side by side on a slab, once left a pool that ran for good).
//! - A source shows on, its data word's bit 0 set and every other bit kept, its rotation bits 27
//!   and 28 too (OBSERVED: every golden source on, 0x18000001 and 0x08000001), until a player
//!   presses it: the authority flips bit 0 (FACT `FUN_1405857b0`), so a press turns it off, and
//!   its flow recedes, or on again (`Instance::press_source`). The switch is never saved (ours).
//! - A cell is open to a flow in the world's bounds, where the world shows air, a plant or a
//!   liquid that does not stand (data/liquids.yaml's `stands`: honey), no object stands and no
//!   area is protected, in the lot of the cell it flows from or outside every lot as it is (ours,
//!   so a flow never crosses into a garden from outside its lot).
//! - [`Instance::flow_to_rest`] runs a flow to rest at once, the clock left out, for a caller
//!   that lays liquid before any player sees it.
//! - The budget, data/liquids.yaml's `budget` (ours): evaluations and writes a tick, the queue, the
//!   cells one disturbance lays and the layer's size. A disturbance past the queue's cap is dropped
//!   and its liquid stands, as world-gen liquid does; the flow's own next looks are never dropped,
//!   as the write budget bounds them. The world-gen liquid a column's first send settles is the
//!   world's own, as its ground is: its cells count against their disturbance's `cells_most` and
//!   never the layer's size, which is the flows of changes' (ours: Neon City's spills alone once
//!   filled a tier-6 world's layer, and no flow laid a cell after, a player's water neither).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::kiwi::Cell;
use serde::Deserialize;
use tracing::{debug, info};

use crate::AdventureGround;
use crate::block::Block;
use crate::block_kinds;
use crate::columns::{block_cell, column_origin, index_in_column, pos_in_column};
use crate::data::DataError;
use crate::events::{BlockChange, EntityId, Outgoing, SessionId, WorldEvent};
use crate::geom::{BlockPos, Position};
use crate::guard::EditCause;
use crate::instance::Instance;
use crate::liquids::PROBE_LIFT;

/// A still cell's data bit that says a liquid lies on it (module docs).
const COVERED: u32 = 0x10;

/// A flowing cell's data bit that says it falls (module docs).
const FALLING: u32 = 0x10;

/// A source's data bit that says it is on (FACT `FUN_140585680`).
const SOURCE_ON: u32 = 0x1;

/// The farthest a sheet looks for a drop (data/liquids.yaml's `seeks`): a reach's.
const MOST_SEEKS: u8 = 8;

/// How often the flow's work is logged while it works.
const LOG_EVERY: Duration = Duration::from_secs(60);

/// The most looks the flows of the map columns a world sends for the first time make at once
/// between two ticks, before the columns go ([`Instance::settle_loaded`]); the rest wait for the
/// ticks (ours: 2,048 looks take about 5 ms of a world's thread, a sea that pours over a step
/// some 4,000).
pub(crate) const LOAD_LOOKS: usize = 2_048;

/// data/liquids.yaml, read and checked ([`crate::data::Data::liquids`]): a row a liquid, in the
/// file's order, the budget, and what a body meeting each liquid is given ([`crate::liquids`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Liquids {
    rows: Vec<Row>,
    budget: Budget,
    contact: Vec<crate::liquids::Contact>,
}

/// A liquid's row of data/liquids.yaml (its comments say what each key is).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    still: u16,
    flowing: u16,
    sources: Vec<u16>,
    reach: u8,
    step_ms: [u64; 2],
    #[serde(default)]
    flow_step_ms: Option<[u64; 2]>,
    levels: bool,
    falls: bool,
    cells_most: Option<usize>,
    #[serde(default)]
    stands: u32,
    #[serde(default)]
    seeks: u8,
    src: String,
}

/// data/liquids.yaml's `budget`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Budget {
    evals_per_tick: usize,
    writes_per_tick: usize,
    queue_most: usize,
    cells_most: usize,
    layer_most: usize,
    src: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LiquidsFile {
    liquids: serde_norway::Mapping,
    #[serde(default)]
    contact: BTreeMap<String, crate::liquids::Contact>,
    budget: Budget,
}

impl Liquids {
    /// The table of `text`, refused unless each row's still and flowing kinds are liquids
    /// ([`block_kinds::liquid`]) and its sources are not, no kind is in two rows, the reach is 1
    /// to 8 and `seeks` at most 8, each step's least is above 0 and at most its most, every count
    /// is above 0 and every row and the budget name their source; and unless each contact row fits
    /// ([`crate::liquids::Contact::fits`]) and no kind is in two of them.
    pub(crate) fn parse(text: &str) -> Result<Self, DataError> {
        let fault = |what: String| DataError(format!("liquids.yaml: {what}"));
        let file: LiquidsFile = serde_norway::from_str(text).map_err(|e| fault(e.to_string()))?;
        let (mut rows, mut kinds) = (Vec::new(), Vec::new());
        for (name, row) in file.liquids {
            let name = name.as_str().unwrap_or("a key").to_owned();
            let row: Row =
                serde_norway::from_value(row).map_err(|e| fault(format!("{name}: {e}")))?;
            let steps_fit = [Some(row.step_ms), row.flow_step_ms]
                .into_iter()
                .flatten()
                .all(|[least, most]| 0 < least && least <= most);
            let fits = block_kinds::liquid(row.still)
                && block_kinds::liquid(row.flowing)
                && row
                    .sources
                    .iter()
                    .all(|&kind| kind != 0 && !block_kinds::liquid(kind))
                && (1..=8).contains(&row.reach)
                && row.seeks <= MOST_SEEKS
                && steps_fit
                && row.cells_most != Some(0)
                && !row.src.is_empty();
            if !fits {
                return Err(fault(format!(
                    "{name}: a kind, the reach, the seek, the step, a count or the src out of range"
                )));
            }
            for kind in [row.still, row.flowing]
                .into_iter()
                .chain(row.sources.iter().copied())
            {
                if kinds.contains(&kind) {
                    return Err(fault(format!("{name}: kind {kind} is in another row")));
                }
                kinds.push(kind);
            }
            rows.push(row);
        }
        let budget = file.budget;
        let counts = [
            budget.evals_per_tick,
            budget.writes_per_tick,
            budget.queue_most,
            budget.cells_most,
            budget.layer_most,
        ];
        if rows.is_empty() || rows.len() > usize::from(u8::MAX) {
            return Err(fault(format!("{} rows", rows.len())));
        }
        if counts.contains(&0) || budget.src.is_empty() {
            return Err(fault("budget: a count of 0 or no src".to_owned()));
        }
        let mut touched = Vec::new();
        for (name, row) in &file.contact {
            if !row.fits() {
                return Err(fault(format!(
                    "contact {name}: a kind, an effect or the src"
                )));
            }
            if let Some(kind) = row.kinds().iter().find(|kind| touched.contains(*kind)) {
                return Err(fault(format!(
                    "contact {name}: kind {kind} is in another row"
                )));
            }
            touched.extend_from_slice(row.kinds());
        }
        let contact = file.contact.into_values().collect();
        Ok(Self {
            rows,
            budget,
            contact,
        })
    }

    fn ids(&self) -> impl Iterator<Item = LiquidId> + use<> {
        // At most 255 rows (Liquids::parse).
        (0..self.rows.len() as u8).map(LiquidId)
    }

    fn row(&self, liquid: LiquidId) -> &Row {
        &self.rows[usize::from(liquid.0)]
    }

    /// The liquid whose still, flowing or source kind `kind` is.
    fn of(&self, kind: u16) -> Option<LiquidId> {
        self.ids().find(|&liquid| self.row(liquid).holds(kind))
    }

    /// The contact row of the liquid cell `kind` ([`crate::liquids`]).
    pub(crate) fn contact(&self, kind: u16) -> Option<&crate::liquids::Contact> {
        self.contact.iter().find(|row| row.kinds().contains(&kind))
    }

    /// Every effect the contact rows give, a player's and a mob's ([`crate::liquids`]).
    #[must_use]
    pub fn contact_effects(&self) -> BTreeSet<&str> {
        self.contact
            .iter()
            .flat_map(crate::liquids::Contact::effects)
            .collect()
    }

    /// Whether `kind` is a form of a row's liquid: its still, flowing or source kind.
    pub(crate) fn wets(&self, kind: u16) -> bool {
        self.of(kind).is_some()
    }

    /// How the sheet of the liquid whose form `kind` is runs (a delve's flow before its columns go
    /// out, `crate::delves::ground::liquid`): its lowest level, whether its flowing cells carry
    /// their level, whether it falls and the bits that make it stand.
    pub(crate) fn sheet(&self, kind: u16) -> Option<crate::delves::ground::liquid::Sheet> {
        let row = self.row(self.of(kind)?);
        Some(crate::delves::ground::liquid::Sheet {
            lowest: row.lowest(),
            levels: row.levels,
            falls: row.falls,
            stands: row.stands,
        })
    }

    /// Whether `kind` is a row's flowing kind, whose data word carries its level.
    pub(crate) fn is_flowing(&self, kind: u16) -> bool {
        self.rows.iter().any(|row| row.flowing == kind)
    }

    /// The lowest flowing level of the liquid whose still, flowing or source kind `kind` is: 9 less
    /// its row's reach (1 for water's 8).
    #[must_use]
    pub fn lowest_level(&self, kind: u16) -> Option<u8> {
        self.of(kind).map(|liquid| self.row(liquid).lowest())
    }

    /// The liquid whose form `block` is, as `blocks` gives its cell.
    fn of_block(&self, blocks: &crate::block::BlockCatalog, block: Block) -> Option<LiquidId> {
        self.of(block_cell(blocks, block)?.kind)
    }

    /// The form `cell` holds of `liquid`, as a feed: none for another kind or an off source.
    fn level(&self, liquid: LiquidId, cell: Cell) -> Option<Level> {
        let row = self.row(liquid);
        let on = cell.data & SOURCE_ON != 0;
        if row.stands_at(cell) {
            None
        } else if cell.kind == row.still || (row.sources.contains(&cell.kind) && on) {
            Some(Level::Still)
        } else if cell.kind != row.flowing {
            None
        } else if !row.levels {
            Some(Level::Flowing(row.lowest()))
        } else if cell.data & FALLING != 0 {
            Some(Level::Falling)
        } else {
            // A level 1 to 8 (OBSERVED); 0 would feed nothing.
            Some(Level::Flowing((cell.data & 0xF).clamp(1, 8) as u8))
        }
    }

    /// Whether `entry` shows over the world's own cell `base` (module docs): over air or a plant,
    /// or over a form of its liquid it ranks at or above.
    pub(crate) fn shows_over(&self, entry: &Entry, base: Cell) -> bool {
        let ranks = |was: Level| entry.level.rank() >= was.rank();
        open_kind(base.kind)
            || (self.row(entry.liquid).holds(base.kind)
                && self.level(entry.liquid, base).is_none_or(ranks))
    }
}

impl Row {
    fn holds(&self, kind: u16) -> bool {
        kind == self.still || kind == self.flowing || self.sources.contains(&kind)
    }

    /// Whether `cell` is a still or flowing cell of it marked by its `stands` bits (honey), which
    /// feeds no flow and takes none.
    fn stands_at(&self, cell: Cell) -> bool {
        (cell.kind == self.still || cell.kind == self.flowing) && cell.data & self.stands != 0
    }

    /// Its lowest flowing level, `reach` below a still cell's feed (1 to 8, as reach is).
    fn lowest(&self) -> u8 {
        9 - self.reach
    }

    /// The least and most milliseconds of a look ([`Instance::look_step`]): `flow_step_ms` for
    /// one that `flowing` names, else `step_ms`.
    fn steps(&self, flowing: bool) -> [u64; 2] {
        match self.flow_step_ms {
            Some(steps) if flowing => steps,
            _ => self.step_ms,
        }
    }

    /// Its flowing cell at `level`, lit as `light`.
    fn flowing_cell(&self, level: Level, light: u16) -> Cell {
        let data = match level {
            _ if !self.levels => 0,
            Level::Falling => FALLING | 8,
            Level::Flowing(level) => u32::from(level),
            Level::Still => 0,
        };
        Cell {
            kind: self.flowing,
            data,
            light,
        }
    }
}

/// Whether a flow lays its cell over a cell of `kind` as over air (module docs): air, or a plant
/// ([`block_kinds::PLANTS`]).
pub(crate) fn open_kind(kind: u16) -> bool {
    kind == 0 || block_kinds::PLANTS.contains(&kind)
}

/// A liquid of data/liquids.yaml, by its row's place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct LiquidId(u8);

/// A cell's form of its liquid, as it feeds the cells beside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Level {
    /// Flowing at a level, 1 to 8.
    Flowing(u8),
    /// Fed from above.
    Falling,
    /// Still, or an on source.
    Still,
}

impl Level {
    /// What it feeds the cell beside it: one above the level that cell takes.
    fn feed(self) -> u8 {
        match self {
            Self::Still => 9,
            Self::Falling => 8,
            Self::Flowing(level) => level,
        }
    }

    /// Its rank among its liquid's forms: still, then falling, then each level.
    fn rank(self) -> u8 {
        match self {
            Self::Still => 10,
            Self::Falling => 9,
            Self::Flowing(level) => level,
        }
    }
}

/// The disturbance a flowed cell came from, whose cells count against its row's `cells_most`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Origin {
    /// A batch of changes, by its number.
    Batch(u64),
    /// The patch a block converter's holder laid, every act of it ([`crate::converters`]).
    Patch(EntityId),
    /// The world-gen liquid of a map column settled as its world first sent it
    /// ([`Instance::settle_loaded`]), by its number: the world's own, out of the layer's
    /// `layer_most`.
    Load(u64),
}

impl Origin {
    /// Whether it is a map column's settle at load.
    fn loaded(self) -> bool {
        matches!(self, Self::Load(_))
    }
}

/// A flowed cell: the cell it shows, its form, the disturbance it came from and its liquid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) cell: Cell,
    pub(crate) level: Level,
    pub(crate) origin: Origin,
    pub(crate) liquid: LiquidId,
}

/// The flowed cells, never saved, by map column and index in it, as the transient layer keeps its
/// cells ([`crate::traps::Transient`]); [`crate::motion::Blocks::cell_at`] shows them.
#[derive(Debug, Default)]
pub(crate) struct Layer {
    columns: HashMap<[i32; 2], BTreeMap<u32, Entry>>,
    len: usize,
    /// Those of them settled at load ([`Origin::Load`]).
    loaded: usize,
}

impl Layer {
    /// The flowed cell at `pos`, shown or not.
    pub(crate) fn get(&self, pos: BlockPos) -> Option<Entry> {
        if self.len == 0 {
            return None;
        }
        let origin = column_origin(pos.x, pos.z);
        let index = index_in_column(origin, pos)?;
        self.columns.get(&origin)?.get(&index).copied()
    }

    /// The flowed cells in the column at `origin`, by index, rising.
    pub(crate) fn in_column(&self, origin: [i32; 2]) -> impl Iterator<Item = (u32, Entry)> + '_ {
        let cells = self.columns.get(&origin).into_iter().flatten();
        cells.map(|(&index, &entry)| (index, entry))
    }

    /// Whether the column at `origin` holds a flowed cell.
    pub(crate) fn holds_column(&self, origin: [i32; 2]) -> bool {
        self.columns.contains_key(&origin)
    }

    /// Its number of flowed cells.
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// Its number of flowed cells the flows of changes laid, those settled at load left out:
    /// what the budget's `layer_most` bounds.
    fn disturbed(&self) -> usize {
        self.len - self.loaded
    }

    /// Takes away every flowed cell of `origin`: where they were.
    fn drop_origin(&mut self, origin: Origin) -> Vec<BlockPos> {
        let mut dropped = Vec::new();
        self.columns.retain(|&column, cells| {
            cells.retain(|&index, entry| {
                let keep = entry.origin != origin;
                if !keep {
                    dropped.push(pos_in_column(column, index));
                }
                keep
            });
            !cells.is_empty()
        });
        self.len -= dropped.len();
        if origin.loaded() {
            self.loaded -= dropped.len();
        }
        dropped
    }

    fn set(&mut self, pos: BlockPos, entry: Entry) {
        let origin = column_origin(pos.x, pos.z);
        if let Some(index) = index_in_column(origin, pos) {
            let column = self.columns.entry(origin).or_default();
            match column.insert(index, entry) {
                None => self.len += 1,
                Some(had) => self.loaded -= usize::from(had.origin.loaded()),
            }
            self.loaded += usize::from(entry.origin.loaded());
        }
    }

    fn remove(&mut self, pos: BlockPos) {
        let origin = column_origin(pos.x, pos.z);
        let (Some(column), Some(index)) =
            (self.columns.get_mut(&origin), index_in_column(origin, pos))
        else {
            return;
        };
        if let Some(had) = column.remove(&index) {
            self.len -= 1;
            self.loaded -= usize::from(had.origin.loaded());
        }
        if column.is_empty() {
            self.columns.remove(&origin);
        }
    }
}

/// An instance's liquid flow (module docs): its layer, the cells waiting for a look, the cells
/// each disturbance laid, and its counts.
#[derive(Debug, Default)]
pub(crate) struct Flow {
    pub(crate) layer: Layer,
    /// The cells due for a look, by due time.
    queue: BTreeMap<(Instant, BlockPos), Origin>,
    /// The cells woken since the last tick, due a step after it, each with the liquid it was
    /// woken by.
    woken: Vec<(BlockPos, Origin, LiquidId)>,
    /// Every cell in `queue` or `woken`.
    queued: HashSet<BlockPos>,
    /// The flowed cells each disturbance holds.
    laid: HashMap<Origin, usize>,
    /// The sources a player turned off, never saved.
    off: HashSet<BlockPos>,
    /// The map columns whose world-gen liquid was woken as the world first sent them
    /// ([`Instance::settle_loaded`]).
    loaded: HashSet<[i32; 2]>,
    /// Those of them sent once a tick's [`LOAD_LOOKS`] ran out, waiting for the next ticks'
    /// looks, oldest first.
    waiting: VecDeque<[i32; 2]>,
    /// The cells those flows changed beside the columns sent, told to their holders at the next
    /// tick.
    unsent: Vec<BlockPos>,
    /// The looks those flows made at once since the last tick ([`LOAD_LOOKS`]).
    load_looks: usize,
    last_origin: u64,
    counts: FlowCounts,
    window: Window,
}

impl Flow {
    /// Whether no cell waits to flow.
    pub(crate) fn is_settled(&self) -> bool {
        self.queued.is_empty() && self.woken.is_empty()
    }

    /// A new disturbance.
    pub(crate) fn origin(&mut self) -> Origin {
        self.last_origin += 1;
        Origin::Batch(self.last_origin)
    }

    /// A new settle at load ([`Origin::Load`]).
    fn load_origin(&mut self) -> Origin {
        self.last_origin += 1;
        Origin::Load(self.last_origin)
    }

    /// Takes away every flowed cell of `origin`, shown or not: where they were.
    pub(crate) fn drop_origin(&mut self, origin: Origin) -> Vec<BlockPos> {
        if self.laid.remove(&origin).is_none() {
            return Vec::new();
        }
        self.layer.drop_origin(origin)
    }
}

/// What an instance's liquid flow holds, and did at its last tick ([`Instance::flow_counts`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FlowCounts {
    /// The cells it looked at at its last tick.
    pub evaluated: usize,
    /// The cells it changed then.
    pub written: usize,
    /// The cells waiting for a look.
    pub queued: usize,
    /// The flowed cells it holds.
    pub layer: usize,
    /// The most flowed cells one disturbance holds.
    pub laid_most: usize,
    /// The cells of the disturbances it dropped, since the world opened.
    pub dropped: usize,
}

/// The flow's work since its log last went out.
#[derive(Debug, Default)]
struct Window {
    since: Option<Instant>,
    ticks: u64,
    evaluated: usize,
    written: usize,
    dropped: usize,
    time: Duration,
    longest: Duration,
}

/// What a look wants a cell to show: a flowed cell, with the cell that feeds it.
struct Want {
    cell: Cell,
    level: Level,
    liquid: LiquidId,
    feeder: BlockPos,
}

/// What a look did.
enum Settled {
    /// Nothing a player sees.
    Unchanged,
    /// A change the tick's write budget holds back.
    Held,
    /// A change, by `liquid`, of the disturbance `origin`.
    Written(LiquidId, Origin),
}

// Neighbours wrap at the edges of the coordinates, far outside every world's bounds, which a
// flow never leaves.

fn up(pos: BlockPos) -> BlockPos {
    BlockPos::new(pos.x, pos.y.wrapping_add(1), pos.z)
}

fn down(pos: BlockPos) -> BlockPos {
    BlockPos::new(pos.x, pos.y.wrapping_sub(1), pos.z)
}

/// The four cells beside `pos` along x and z.
fn sides(pos: BlockPos) -> [BlockPos; 4] {
    let beside =
        |x: i32, z: i32| BlockPos::new(pos.x.wrapping_add(x), pos.y, pos.z.wrapping_add(z));
    [beside(1, 0), beside(-1, 0), beside(0, 1), beside(0, -1)]
}

/// `pos` and its six neighbours.
fn around(pos: BlockPos) -> [BlockPos; 7] {
    let [east, west, south, north] = sides(pos);
    [pos, up(pos), down(pos), east, west, south, north]
}

impl Instance {
    /// What the liquid flow holds, and did at its last tick (module docs).
    pub fn flow_counts(&self) -> FlowCounts {
        let flow = &self.flow;
        FlowCounts {
            queued: flow.queued.len(),
            layer: flow.layer.len(),
            laid_most: flow.laid.values().copied().max().unwrap_or(0),
            ..flow.counts
        }
    }

    /// Wakes the flow at the cells of one batch of changes (module docs), a disturbance of its
    /// own: in a batch of at most the budget's `cells_most`, each cell with its six neighbours
    /// where any of the seven shows a liquid or a source or holds a flowed cell. A larger batch
    /// (an admin's stamp) skips that look, one lookup a cell: only its cells that show a liquid
    /// or a source, hold a flowed cell or held one of `were` (the blocks they showed before, one
    /// for each cell where the caller knows them) wake, with their neighbours. So a stamp that
    /// opens a bank without touching its liquid wakes it at the next change there.
    pub(crate) fn wake_changes(&mut self, cells: &[BlockPos], were: &[Block]) {
        let origin = self.flow.origin();
        let data = Arc::clone(&self.content().data);
        let liquids = data.liquids();
        if cells.len() <= liquids.budget.cells_most {
            self.wake_liquids(cells, origin);
            return;
        }
        let blocks = &self.content().blocks;
        let mut wet = Vec::new();
        for (at, &pos) in cells.iter().enumerate() {
            let shown = self.cell_at(pos, self.is_open());
            let liquid = (shown.and_then(|cell| liquids.of(cell.kind)))
                .or_else(|| self.flow.layer.get(pos).map(|entry| entry.liquid))
                .or_else(|| liquids.of_block(blocks, *were.get(at)?));
            wet.extend(liquid.map(|liquid| (pos, liquid)));
        }
        let woken = self.around_each(wet);
        self.enqueue(woken, origin, liquids);
    }

    /// Tells every player present of `changes`, cells a block converter of `holder` put (module
    /// docs): a liquid of a row wakes the flow as the holder's patch, any other block as a batch
    /// of its own ([`Instance::tell_changes`]).
    pub(crate) fn tell_patch(
        &mut self,
        changes: Vec<BlockChange>,
        holder: EntityId,
    ) -> Vec<Outgoing> {
        let Some(first) = changes.first() else {
            return Vec::new();
        };
        let data = Arc::clone(&self.content().data);
        if data
            .liquids()
            .of_block(&self.content().blocks, first.block)
            .is_none()
        {
            return self.tell_changes(changes, None);
        }
        let cells: Vec<BlockPos> = changes.iter().map(|change| change.pos).collect();
        self.wake_liquids(&cells, Origin::Patch(holder));
        self.to_all(&WorldEvent::BlocksChanged(changes))
    }

    /// Wakes the flow at `cells`, the disturbance `origin` (module docs): each with its six
    /// neighbours where any of the seven shows a liquid or a source or holds a flowed cell, due a
    /// step after the next tick; all of them dropped where they would take the queue past its cap.
    pub(crate) fn wake_liquids(&mut self, cells: &[BlockPos], origin: Origin) {
        let data = Arc::clone(&self.content().data);
        let liquids = data.liquids();
        let mut wet = Vec::new();
        for &pos in cells {
            let near = |at: BlockPos| {
                let shown = self
                    .cell_at(at, self.is_open())
                    .and_then(|c| liquids.of(c.kind));
                shown.or_else(|| self.flow.layer.get(at).map(|entry| entry.liquid))
            };
            wet.extend(
                around(pos)
                    .into_iter()
                    .find_map(near)
                    .map(|liquid| (pos, liquid)),
            );
        }
        let woken = self.around_each(wet);
        self.enqueue(woken, origin, liquids);
    }

    /// Each of `wet` with its six neighbours, by the liquid it wakes, those in the world's bounds
    /// and not queued yet, each once.
    fn around_each(&self, wet: Vec<(BlockPos, LiquidId)>) -> Vec<(BlockPos, LiquidId)> {
        let bounds = self.config().bounds;
        let mut seen = HashSet::new();
        let mut woken = Vec::new();
        for (pos, liquid) in wet {
            let fresh = around(pos).into_iter().filter(|at| at.is_in(&bounds));
            let fresh = fresh.filter(|at| !self.flow.queued.contains(at) && seen.insert(*at));
            woken.extend(fresh.map(|at| (at, liquid)));
        }
        woken
    }

    /// Queues `woken` for the disturbance `origin`, due a step after the next tick, or drops all
    /// of it where it would take the queue past its cap (module docs).
    fn enqueue(&mut self, woken: Vec<(BlockPos, LiquidId)>, origin: Origin, liquids: &Liquids) {
        let world = self.world().id;
        let flow = &mut self.flow;
        if flow.queued.len() + woken.len() > liquids.budget.queue_most {
            let cells = woken.len();
            debug!(%world, cells, "the liquid flow's queue is full; a disturbance dropped");
            flow.counts.dropped += cells;
            flow.window.dropped += cells;
            return;
        }
        flow.queued.extend(woken.iter().map(|&(at, _)| at));
        flow.woken
            .extend(woken.into_iter().map(|(at, liquid)| (at, origin, liquid)));
    }

    /// A cornerstone stood on the plot `lot` (module docs): its stored liquids and sources woken,
    /// under the caps, and the flowed cells in its lot's column taken away, as they came from
    /// outside it, which the lot rule forbids. Their change to every player present.
    pub(crate) fn wake_lot(&mut self, lot: EntityId) -> Vec<Outgoing> {
        let Some(column) = self.lot_column(lot) else {
            return Vec::new();
        };
        let stored = self.lot_stored(lot);
        let data = Arc::clone(&self.content().data);
        let liquids = data.liquids();
        let blocks = &self.content().blocks;
        let wet = stored
            .into_iter()
            .filter(|&(_, block)| liquids.of_block(blocks, block).is_some());
        let mut cells: Vec<BlockPos> = wet.map(|(pos, _)| pos).collect();
        let (inside, shown) = self.unlay_column(column);
        cells.extend(&inside);
        let origin = self.flow.origin();
        self.wake_liquids(&cells, origin);
        if shown.is_empty() {
            return Vec::new();
        }
        let changes = shown.into_iter().map(|pos| BlockChange {
            pos,
            block: self.block_at(pos),
        });
        self.to_all(&WorldEvent::BlocksChanged(changes.collect()))
    }

    /// The world sends the map columns at `origins` (module docs): each of generated ground it
    /// never sent before wakes the liquid cells of it a flow can leave
    /// ([`crate::AdventureGround::loose_liquids`]) as a disturbance of its own, run to rest at
    /// once while the tick's [`LOAD_LOOKS`] last, the rest of its flow at the ticks after; once
    /// they ran out, it waits for the next ticks' ([`Instance::settle_waiting`]). The cells it
    /// changed outside `origins` go to the players who hold their columns at the next tick; those
    /// inside go with the columns.
    pub(crate) fn settle_loaded(&mut self, origins: &[[i32; 2]]) {
        let Some(ground) = self.adventure_ground() else {
            return;
        };
        for &origin in origins {
            if !self.flow.loaded.insert(origin) {
                continue;
            }
            if self.flow.load_looks >= LOAD_LOOKS {
                self.flow.waiting.push_back(origin);
                continue;
            }
            let changed = self.settle_column(&ground, origin);
            let sent = |pos: &BlockPos| origins.contains(&column_origin(pos.x, pos.z));
            let beside = changed.into_iter().filter(|pos| !sent(pos));
            self.flow.unsent.extend(beside);
        }
    }

    /// The map columns sent while no load looks were left, settled at the start of a tick,
    /// oldest first, while its [`LOAD_LOOKS`] last. They went out without their flows, so every
    /// cell changed goes to the players who hold it.
    fn settle_waiting(&mut self) {
        let Some(ground) = self.adventure_ground() else {
            return;
        };
        while self.flow.load_looks < LOAD_LOOKS
            && let Some(origin) = self.flow.waiting.pop_front()
        {
            let changed = self.settle_column(&ground, origin);
            self.flow.unsent.extend(changed);
        }
    }

    /// The flow of the map column at `origin`'s loose liquid run to rest at once, within the
    /// load looks left: the cells it changed.
    fn settle_column(&mut self, ground: &AdventureGround, origin: [i32; 2]) -> Vec<BlockPos> {
        let loose = ground.loose_liquids(origin);
        if loose.is_empty() {
            return Vec::new();
        }
        let cells: Vec<BlockPos> = (loose.iter())
            .map(|&[x, y, z]| BlockPos::new(x, y, z))
            .collect();
        let left = LOAD_LOOKS.saturating_sub(self.flow.load_looks);
        let origin = self.flow.load_origin();
        let (changed, looks) = self.run_to_rest(&cells, origin, left);
        self.flow.load_looks += looks;
        changed
    }

    /// The cells the flows of newly sent columns changed beside them
    /// ([`Instance::settle_loaded`]), each to the players who hold its column, and the liquid
    /// state of those standing in them.
    fn tell_unsent(&mut self, now: Instant) -> Vec<Outgoing> {
        let unsent = std::mem::take(&mut self.flow.unsent);
        if unsent.is_empty() {
            return Vec::new();
        }
        let sessions: Vec<SessionId> = self.sessions().collect();
        let mut events = Vec::new();
        for session in sessions {
            let held = unsent.iter().filter(|&&pos| self.has_column(session, pos));
            let changes: Vec<BlockChange> = held
                .map(|&pos| BlockChange {
                    pos,
                    block: self.block_at(pos),
                })
                .collect();
            if !changes.is_empty() {
                let event = WorldEvent::BlocksChanged(changes);
                events.push(Outgoing::new(session, event));
            }
        }
        events.extend(self.follow_flooded(&unsent, now));
        events
    }

    /// Takes every flowed cell in the map column `column` away: those cells, and those of them
    /// that showed. A cornerstone that stands or goes drops its lot's ([`Instance::wake_lot`],
    /// `Instance::take_cornerstone`): still cells hold each other up, so they would stay.
    pub(crate) fn unlay_column(&mut self, column: [i32; 2]) -> (Vec<BlockPos>, Vec<BlockPos>) {
        let inside: Vec<BlockPos> = (self.flow.layer.in_column(column))
            .map(|(index, _)| pos_in_column(column, index))
            .collect();
        let shown: Vec<BlockPos> = (inside.iter().copied())
            .filter(|&pos| self.blocks().flowed_at(pos).is_some())
            .collect();
        for &pos in &inside {
            self.unlay(pos);
        }
        (inside, shown)
    }

    /// Takes the flowed cell shown at `pos` away, as a sponge does ([`Instance::soak`]): whether
    /// one showed there.
    pub(crate) fn take_flowed(&mut self, pos: BlockPos) -> bool {
        let shown = self.blocks().flowed_at(pos).is_some();
        self.unlay(pos);
        shown
    }

    /// `session`'s player pressed the liquid source at `pos` at `now` (module docs; INFERRED that
    /// the press is the client's `InteractWithBlock` at its cell, as the toggle runs on the
    /// authority alone, FACT `FUN_1405857b0`): turned off where it shows on and on where it shows
    /// off, its cell told to every player present at once and the cells beside it woken, so its
    /// flow recedes or runs again. Where the player may not build there (a placement's rules,
    /// ours) its cell as shown goes to that player again, nothing changed. A transmute block there
    /// turns instead ([`Instance::press_transmute`]). `None` where no source or transmute block
    /// shows there, or the player is not here.
    pub(crate) fn press_source(
        &mut self,
        session: SessionId,
        pos: BlockPos,
        now: Instant,
    ) -> Option<Vec<Outgoing>> {
        if let Some(turned) = self.press_transmute(session, pos) {
            return Some(turned);
        }
        let account = self.sim.players.get(&session)?.account;
        let base = self.blocks().base_cell(pos, self.is_open())?;
        let data = Arc::clone(&self.content().data);
        let liquids = data.liquids();
        let liquid = liquids.of(base.kind)?;
        if !liquids.row(liquid).sources.contains(&base.kind) {
            return None;
        }
        let world = self.world().id;
        let allowed = crate::guard::authorize_block(&self.rules(), account, pos, EditCause::Place);
        if allowed.is_err() {
            debug!(%world, "a liquid source pressed where its player may not build; sent again");
            let change = BlockChange {
                pos,
                block: self.block_at(pos),
            };
            let event = WorldEvent::BlocksChanged(vec![change]);
            return Some(vec![Outgoing::new(session, event)]);
        }
        // By what it shows: a placed source no change has woken since its world opened shows its
        // own cell, off.
        let on = (self.cell_at(pos, self.is_open())).is_some_and(|cell| cell.data & SOURCE_ON != 0);
        if on {
            self.flow.off.insert(pos);
        } else {
            self.flow.off.remove(&pos);
        }
        let origin = self.flow.origin();
        if let Settled::Written(liquid, origin) = self.settle(pos, origin, liquids, true) {
            self.queue_around(pos, liquid, origin, now, liquids);
        }
        debug!(%world, on = !on, "a liquid source turned");
        let change = BlockChange {
            pos,
            block: self.block_at(pos),
        };
        Some(self.to_all(&WorldEvent::BlocksChanged(vec![change])))
    }

    /// The flow's part of the tick at `now` (module docs): the cells due looked at, within the
    /// budget, those that changed told to every player present, and the liquid state and touches
    /// of each whose feet or the cell below them changed.
    pub(crate) fn tick_liquids(&mut self, now: Instant) -> Vec<Outgoing> {
        self.flow.counts.evaluated = 0;
        self.flow.counts.written = 0;
        self.flow.load_looks = 0;
        self.settle_waiting();
        let mut events = self.tell_unsent(now);
        if self.flow.queued.is_empty() {
            return events;
        }
        let began = Instant::now();
        let data = Arc::clone(&self.content().data);
        let liquids = data.liquids();
        let budget = &liquids.budget;
        for (pos, origin, liquid) in std::mem::take(&mut self.flow.woken) {
            let due = now + self.look_step(liquids, liquid, pos, false);
            self.flow.queue.insert((due, pos), origin);
        }
        let (mut evaluated, mut written) = (0, Vec::new());
        while evaluated < budget.evals_per_tick {
            let Some(next) = self.flow.queue.first_entry().filter(|e| e.key().0 <= now) else {
                break;
            };
            let ((_, pos), origin) = next.remove_entry();
            self.flow.queued.remove(&pos);
            evaluated += 1;
            let may_write = written.len() < budget.writes_per_tick;
            match self.settle(pos, origin, liquids, may_write) {
                Settled::Unchanged => {}
                Settled::Held => {
                    // Due at the next tick, alone.
                    self.flow
                        .queue
                        .insert((now + Duration::from_nanos(1), pos), origin);
                    self.flow.queued.insert(pos);
                }
                Settled::Written(liquid, origin) => {
                    written.push(pos);
                    self.queue_around(pos, liquid, origin, now, liquids);
                }
            }
        }
        if !written.is_empty() {
            let changes = written.iter().map(|&pos| BlockChange {
                pos,
                block: self.block_at(pos),
            });
            events.extend(self.to_all(&WorldEvent::BlocksChanged(changes.collect())));
            events.extend(self.follow_flooded(&written, now));
        }
        self.flow.counts.evaluated = evaluated;
        self.flow.counts.written = written.len();
        self.note_flow(now, began.elapsed());
        events
    }

    /// Runs the flow at `cells` to rest at once, the clock left out (module docs): `cells` woken
    /// as one disturbance, as `Instance::wake_liquids` wakes them, then every look due, those
    /// woken before too, made in due order until none is left, under the budget's caps but the
    /// writes a tick, and at most `queue_most` × 16 looks. So a whole flow lies before a player
    /// sees it: a column sent after it carries its cells. Nothing is told; the cells that
    /// changed, each once, in the order they first changed.
    pub fn flow_to_rest(&mut self, cells: &[BlockPos]) -> Vec<BlockPos> {
        let most = self.content().data.liquids().budget.queue_most;
        let most = most.saturating_mul(16);
        let origin = self.flow.origin();
        let (changed, looks) = self.run_to_rest(cells, origin, most);
        if looks >= most {
            let world = self.world().id;
            info!(%world, looks, "a flow run to rest stopped at its cap; the rest waits for ticks");
        }
        changed
    }

    /// [`Instance::flow_to_rest`] of `cells` woken as the disturbance `origin`, within `most`
    /// looks; a settle at load ([`Origin::Load`]) leaves the cells woken before to their ticks,
    /// out of its queue's count: the cells changed, and the looks made.
    fn run_to_rest(
        &mut self,
        cells: &[BlockPos],
        origin: Origin,
        most: usize,
    ) -> (Vec<BlockPos>, usize) {
        let flow = &mut self.flow;
        let (before, pending) = if origin.loaded() {
            flow.queued.clear();
            (
                std::mem::take(&mut flow.queue),
                std::mem::take(&mut flow.woken),
            )
        } else {
            Default::default()
        };
        self.wake_liquids(cells, origin);
        let data = Arc::clone(&self.content().data);
        let liquids = data.liquids();
        let mut now = Instant::now();
        for (pos, origin, liquid) in std::mem::take(&mut self.flow.woken) {
            let due = now + self.look_step(liquids, liquid, pos, false);
            self.flow.queue.insert((due, pos), origin);
        }
        let (mut looks, mut changed, mut seen) = (0, Vec::new(), HashSet::new());
        while let Some(((due, pos), origin)) = self.flow.queue.pop_first() {
            self.flow.queued.remove(&pos);
            now = now.max(due);
            looks += 1;
            if let Settled::Written(liquid, origin) = self.settle(pos, origin, liquids, true) {
                if seen.insert(pos) {
                    changed.push(pos);
                }
                self.queue_around(pos, liquid, origin, now, liquids);
            }
            if looks >= most {
                break;
            }
        }
        // Back to their ticks, but those cells the run left a look of its own for.
        let flow = &mut self.flow;
        for ((due, pos), origin) in before {
            if flow.queued.insert(pos) {
                flow.queue.insert((due, pos), origin);
            }
        }
        for (pos, origin, liquid) in pending {
            if flow.queued.insert(pos) {
                flow.woken.push((pos, origin, liquid));
            }
        }
        (changed, looks)
    }

    /// The liquid state and touches of each player present whose feet cell or the cell below it is
    /// among `changed` ([`Instance::follow_liquid`], [`Instance::follow_touches`]), and the
    /// liquids each whose box meets one of them wades in ([`Instance::follow_wading`]).
    fn follow_flooded(&mut self, changed: &[BlockPos], now: Instant) -> Vec<Outgoing> {
        let changed: HashSet<BlockPos> = changed.iter().copied().collect();
        let flooded = |feet: Position| {
            let probe = Position::new(feet.x, feet.y + PROBE_LIFT, feet.z).block();
            probe.is_some_and(|at| changed.contains(&at) || changed.contains(&down(at)))
        };
        let players = self.sim.players.iter();
        let sessions: Vec<SessionId> = players
            .filter(|(_, player)| flooded(player.position))
            .map(|(&session, _)| session)
            .collect();
        let mut events = Vec::new();
        for session in sessions {
            events.extend(self.follow_liquid(session, now));
            events.extend(self.follow_touches(session, now));
        }
        for session in self.wading_into(&changed) {
            events.extend(self.follow_wading(session, now));
        }
        events
    }

    /// Queues the six neighbours of `pos`, which `liquid` just changed for the disturbance
    /// `origin`, each a look's step after `now` ([`Instance::look_step`]) and each once.
    fn queue_around(
        &mut self,
        pos: BlockPos,
        liquid: LiquidId,
        origin: Origin,
        now: Instant,
        liquids: &Liquids,
    ) {
        let flowing = (self.blocks().flowed_at(pos)).is_some_and(|e| e.level != Level::Still);
        let bounds = self.config().bounds;
        for at in around(pos).into_iter().skip(1) {
            if at.is_in(&bounds) && self.flow.queued.insert(at) {
                let due = now + self.look_step(liquids, liquid, at, flowing);
                self.flow.queue.insert((due, at), origin);
            }
        }
    }

    /// How long the look at `at` for `liquid` waits (module docs): the row's `flow_step_ms` where
    /// the cell shows the liquid flowing or falling, its `step_ms` where it shows it still or an
    /// on source, and for any other cell the one of the change that woke it, `by_flowing` where
    /// that change left a flowing or falling cell; drawn from the world's dice where its least and
    /// most differ.
    fn look_step(
        &mut self,
        liquids: &Liquids,
        liquid: LiquidId,
        at: BlockPos,
        by_flowing: bool,
    ) -> Duration {
        let blocks = self.blocks();
        let shown = match blocks.flowed_at(at) {
            Some(entry) => (entry.liquid == liquid).then_some(entry.level),
            None => (blocks.base_cell(at, self.is_open())).and_then(|c| liquids.level(liquid, c)),
        };
        let flowing = shown.map_or(by_flowing, |level| level != Level::Still);
        let [least, most] = liquids.row(liquid).steps(flowing);
        let unit = if least == most {
            0.0
        } else {
            self.sim.dice.unit()
        };
        Duration::from_millis(least + ((most - least) as f32 * unit) as u64)
    }

    /// Notes a tick's work, which goes out in a log once a minute while the flow works.
    fn note_flow(&mut self, now: Instant, took: Duration) {
        let FlowCounts {
            evaluated, written, ..
        } = self.flow.counts;
        let window = &mut self.flow.window;
        let since = *window.since.get_or_insert(now);
        window.ticks += 1;
        window.evaluated += evaluated;
        window.written += written;
        window.time += took;
        window.longest = window.longest.max(took);
        if now.saturating_duration_since(since) < LOG_EVERY {
            return;
        }
        let window = std::mem::take(&mut self.flow.window);
        info!(
            world = %self.world().id,
            ticks = window.ticks,
            evaluated = window.evaluated,
            written = window.written,
            dropped = window.dropped,
            queued = self.flow.queued.len(),
            layer = self.flow.layer.len(),
            ms = window.time.as_secs_f64() * 1000.0,
            longest_ms = window.longest.as_secs_f64() * 1000.0,
            "the liquid flow's work over the last minute"
        );
    }

    /// One look at `pos`, woken by `origin` (module docs): the cell it wants, written when
    /// a player would see a change and `may_write`, and a new flowed cell only under its
    /// disturbance's and the layer's caps.
    fn settle(
        &mut self,
        pos: BlockPos,
        origin: Origin,
        liquids: &Liquids,
        may_write: bool,
    ) -> Settled {
        if self.flow.off.contains(&pos) && !self.holds_source(pos, liquids) {
            // A source turned off and taken away: one placed there again shows on.
            self.flow.off.remove(&pos);
        }
        let blocks = self.blocks();
        let had = self.flow.layer.get(pos);
        let before = (
            self.cell_at(pos, self.is_open()),
            blocks.flowed_at(pos).map(|e| e.level),
        );
        let want = self.evaluate(pos, liquids);
        let base = blocks.base_cell(pos, self.is_open());
        let after = want.map(|want| Entry {
            cell: want.cell,
            level: want.level,
            origin: had.map_or_else(
                || self.feed_origin(want.feeder).unwrap_or(origin),
                |had| had.origin,
            ),
            liquid: want.liquid,
        });
        let shown = (
            after.map_or(base, |entry| Some(entry.cell)),
            after.map(|e| e.level),
        );
        if shown == before {
            if after.is_none() && had.is_some() {
                // A flowed cell a block hides goes unseen.
                self.unlay(pos);
            }
            return Settled::Unchanged;
        }
        if let (None, Some(entry)) = (had, after) {
            let row = liquids.row(entry.liquid);
            let most = row.cells_most.unwrap_or(liquids.budget.cells_most);
            let laid = self.flow.laid.get(&entry.origin).copied().unwrap_or(0);
            let full = self.flow.layer.disturbed() >= liquids.budget.layer_most;
            if laid >= most || (full && !entry.origin.loaded()) {
                return Settled::Unchanged;
            }
        }
        if !may_write {
            return Settled::Held;
        }
        let by = after.or(had);
        let liquid = by
            .map(|entry| entry.liquid)
            .or_else(|| liquids.of(base?.kind));
        let liquid = liquid.unwrap_or(LiquidId(0));
        match after {
            Some(entry) => {
                if had.is_none() {
                    *self.flow.laid.entry(entry.origin).or_default() += 1;
                }
                self.flow.layer.set(pos, entry);
            }
            None => self.unlay(pos),
        }
        Settled::Written(liquid, by.map_or(origin, |entry| entry.origin))
    }

    /// Whether the world's own cell at `pos` is a source of a row.
    fn holds_source(&self, pos: BlockPos, liquids: &Liquids) -> bool {
        let base = self.blocks().base_cell(pos, self.is_open());
        let source = |cell: Cell| {
            liquids
                .ids()
                .any(|l| liquids.row(l).sources.contains(&cell.kind))
        };
        base.is_some_and(source)
    }

    /// The disturbance a new flowed cell fed by `feeder` belongs to (module docs): a flowed
    /// feeder's, or the patch of the converter whose cell it is; else none, and the cell takes
    /// the disturbance that woke it.
    fn feed_origin(&self, feeder: BlockPos) -> Option<Origin> {
        let flowed = self.flow.layer.get(feeder).map(|entry| entry.origin);
        flowed.or_else(|| self.patch_at(feeder).map(Origin::Patch))
    }

    /// Takes the flowed cell at `pos` away, and off its disturbance's count.
    fn unlay(&mut self, pos: BlockPos) {
        let Some(entry) = self.flow.layer.get(pos) else {
            return;
        };
        self.flow.layer.remove(pos);
        if let Some(laid) = self.flow.laid.get_mut(&entry.origin) {
            *laid -= 1;
            if *laid == 0 {
                self.flow.laid.remove(&entry.origin);
            }
        }
    }

    /// The flowed cell `pos` wants (module docs): none where it may hold none, or
    /// where the world's own cell there shows.
    fn evaluate(&self, pos: BlockPos, liquids: &Liquids) -> Option<Want> {
        let base = self.flowable(pos, liquids)?;
        let of_base = liquids.of(base.kind);
        if let Some(liquid) = of_base
            && base.kind != liquids.row(liquid).flowing
        {
            return self.covered(pos, base, liquid, liquids);
        }
        // A liquid never enters another's cell.
        let only = of_base.or_else(|| self.flow.layer.get(pos).map(|entry| entry.liquid));
        let lot = self.lot_at(pos);
        let mut candidates = liquids
            .ids()
            .filter(|&liquid| only.is_none_or(|only| only == liquid));
        let want = candidates.find_map(|liquid| self.fed(pos, lot, liquid, liquids))?;
        // A liquid cell of the world's own is raised, never lowered.
        let was = of_base.and_then(|liquid| liquids.level(liquid, base));
        was.is_none_or(|was| want.level.rank() > was.rank())
            .then_some(want)
    }

    /// The world's own cell at `pos` where a flow may lay a cell (module docs): in the world's
    /// bounds, a cell the world shows that is air, a plant or a form of a liquid but one that
    /// stands, with no object and in no protected area.
    fn flowable(&self, pos: BlockPos, liquids: &Liquids) -> Option<Cell> {
        let free = pos.is_in(&self.config().bounds)
            && self.object_at(pos).is_none()
            && self.protection_at(pos).is_none();
        let base = self
            .blocks()
            .base_cell(pos, self.is_open())
            .filter(|_| free)?;
        let liquid = liquids.of(base.kind);
        let open = liquid.is_some_and(|liquid| !liquids.row(liquid).stands_at(base));
        (open_kind(base.kind) || open).then_some(base)
    }

    /// A still cell of `liquid` the world holds at `pos`, with bit 4 while any liquid shows above
    /// it, or a source, on unless a player turned it off, every other bit kept (module docs).
    fn covered(
        &self,
        pos: BlockPos,
        base: Cell,
        liquid: LiquidId,
        liquids: &Liquids,
    ) -> Option<Want> {
        let data = if base.kind == liquids.row(liquid).still {
            let above = self.cell_at(up(pos), self.is_open());
            let covered = above.is_some_and(|cell| block_kinds::liquid(cell.kind));
            base.data | if covered { COVERED } else { 0 }
        } else if self.flow.off.contains(&pos) {
            base.data & !SOURCE_ON
        } else {
            base.data | SOURCE_ON
        };
        let cell = Cell { data, ..base };
        (cell != base).then_some(Want {
            cell,
            level: Level::Still,
            liquid,
            feeder: up(pos),
        })
    }

    /// What `liquid` gives the cell at `pos` in the lot `lot` (module docs): falling from
    /// above, still between two still sides, flowing from the side, or nothing.
    fn fed(
        &self,
        pos: BlockPos,
        lot: Option<EntityId>,
        liquid: LiquidId,
        liquids: &Liquids,
    ) -> Option<Want> {
        let row = liquids.row(liquid);
        let want = |level, cell, feeder| Want {
            cell,
            level,
            liquid,
            feeder,
        };
        if row.falls
            && let Some((_, cell)) = self.feeding(up(pos), lot, liquid, liquids)
        {
            let falling = row.flowing_cell(Level::Falling, cell.light);
            return Some(want(Level::Falling, falling, up(pos)));
        }
        let rests = if row.falls {
            !self.open_to(down(pos), lot, liquids)
        } else {
            self.supported(pos)
        };
        let mut still_sides = 0;
        let mut best: Option<(Level, Cell, BlockPos)> = None;
        // The sides that would lay a cell here, for the drop they seek.
        let mut pushers = [None; 4];
        for (at, side) in sides(pos).into_iter().enumerate() {
            let Some((level, cell)) = self.feeding(side, lot, liquid, liquids) else {
                continue;
            };
            if self.pours(side, level, lot, liquid, liquids) {
                continue;
            }
            still_sides += usize::from(level.feed() == 9);
            if best.is_none_or(|(most, ..)| level.feed() > most.feed()) {
                best = Some((level, cell, side));
            }
            pushers[at] = (level.feed() > row.lowest()).then_some(side);
        }
        let (most, cell, side) = best?;
        if row.seeks > 0
            && !self.reached(pos, liquid, liquids)
            && !(pushers.into_iter().flatten())
                .any(|from| self.spreads_to(from, pos, liquid, liquids))
        {
            return None;
        }
        if still_sides >= 2 && rests {
            let still = Cell {
                kind: row.still,
                data: 0,
                light: cell.light,
            };
            return Some(want(Level::Still, still, side));
        }
        let level = Level::Flowing(most.feed() - 1);
        (most.feed() > row.lowest() && (row.falls || rests))
            .then(|| want(level, row.flowing_cell(level, cell.light), side))
    }

    /// The form of `liquid` the cell at `at` shows and feeds a cell of the lot `lot` with, and the
    /// cell: a flowed cell's, else the world's own.
    fn feeding(
        &self,
        at: BlockPos,
        lot: Option<EntityId>,
        liquid: LiquidId,
        liquids: &Liquids,
    ) -> Option<(Level, Cell)> {
        if !at.is_in(&self.config().bounds) || self.lot_at(at) != lot {
            return None;
        }
        let blocks = self.blocks();
        if let Some(entry) = blocks.flowed_at(at) {
            // An off source's cell feeds nothing.
            let feeds = entry.liquid == liquid && liquids.level(liquid, entry.cell).is_some();
            return feeds.then_some((entry.level, entry.cell));
        }
        let base = blocks.base_cell(at, self.is_open())?;
        liquids.level(liquid, base).map(|level| (level, base))
    }

    /// Whether the cell at `at`, holding `liquid` at `level`, pours down rather than feeding the
    /// cells beside it (module docs): open air below it, or, flowing, its liquid below it.
    fn pours(
        &self,
        at: BlockPos,
        level: Level,
        lot: Option<EntityId>,
        liquid: LiquidId,
        liquids: &Liquids,
    ) -> bool {
        let below = down(at);
        liquids.row(liquid).falls
            && (self.open_to(below, lot, liquids)
                || (level != Level::Still && self.feeding(below, lot, liquid, liquids).is_some()))
    }

    /// Whether a flow from the lot `lot` may lay a cell at `at`, which shows air or a plant.
    fn open_to(&self, at: BlockPos, lot: Option<EntityId>, liquids: &Liquids) -> bool {
        self.lot_at(at) == lot
            && self.flowable(at, liquids).is_some()
            && self
                .cell_at(at, self.is_open())
                .is_some_and(|cell| open_kind(cell.kind))
    }

    /// Whether `liquid` holds the cell at `pos` already: a flowed cell of it, or the world's own.
    fn reached(&self, pos: BlockPos, liquid: LiquidId, liquids: &Liquids) -> bool {
        let flowed = self
            .flow
            .layer
            .get(pos)
            .is_some_and(|entry| entry.liquid == liquid);
        flowed
            || (self.blocks().base_cell(pos, self.is_open()))
                .is_some_and(|base| liquids.of(base.kind) == Some(liquid))
    }

    /// Whether a sheet of `liquid` at `from` spreads to `to`, a cell beside it (module docs): `to`
    /// is among the cells beside `from` it runs through nearest a drop, breadth first within the
    /// row's `seeks` blocks, or none of them lies so near one.
    fn spreads_to(
        &self,
        from: BlockPos,
        to: BlockPos,
        liquid: LiquidId,
        liquids: &Liquids,
    ) -> bool {
        // The search's cells at `from`'s height, by their offset from it: the sides of `from`
        // that first reached each (a bit a side), 0 where none did.
        const SPAN: i32 = 2 * (MOST_SEEKS as i32 + 1) + 1;
        let blocks = self.blocks();
        let open = self.is_open();
        let bounds = self.config().bounds;
        let shows = |at: BlockPos| blocks.cell_at(at, open);
        let row = liquids.row(liquid);
        // Open air or a plant, or the liquid flowing: a cell the sheet runs through.
        let runs = |at: BlockPos| {
            at.is_in(&bounds)
                && shows(at).is_some_and(|cell| {
                    open_kind(cell.kind)
                        || (cell.kind == row.flowing && liquids.level(liquid, cell).is_some())
                })
        };
        // A cell the liquid would fall from: open air or a plant below it, or the liquid.
        let drops = |at: BlockPos| {
            let below = down(at);
            below.is_in(&bounds)
                && shows(below).is_some_and(|cell| open_kind(cell.kind) || row.holds(cell.kind))
        };
        let ways = sides(from);
        let Some(to_bit) = ways.iter().position(|&at| at == to).map(|at| 1u8 << at) else {
            return false;
        };
        if drops(to) {
            return true;
        }
        let mut marks = [0u8; (SPAN * SPAN) as usize];
        let reach = i32::from(MOST_SEEKS) + 1;
        let index =
            |at: BlockPos| ((at.x - from.x + reach) * SPAN + at.z - from.z + reach) as usize;
        marks[index(from)] = 0x10;
        let mut ring = Vec::with_capacity(4);
        for (at, &side) in ways.iter().enumerate() {
            if side == to || runs(side) {
                marks[index(side)] = 1 << at;
                ring.push(side);
            }
        }
        if ring.len() <= 1 {
            return true;
        }
        let mut next = Vec::new();
        for depth in 0..=i32::from(row.seeks) {
            let hit = (ring.iter())
                .filter(|&&at| drops(at))
                .fold(0, |hit, &at| hit | marks[index(at)]);
            if hit != 0 {
                return hit & to_bit != 0;
            }
            if depth == i32::from(row.seeks) {
                break;
            }
            next.clear();
            for &at in &ring {
                let bits = marks[index(at)];
                for side in sides(at) {
                    let mark = &mut marks[index(side)];
                    if *mark == 0 && runs(side) {
                        *mark = bits;
                        next.push(side);
                    } else if next.contains(&side) {
                        // Reached at the same distance from two of `from`'s sides.
                        *mark |= bits;
                    }
                }
            }
            if next.is_empty() {
                break;
            }
            std::mem::swap(&mut ring, &mut next);
        }
        true
    }

    /// Whether the cell at `pos` stands on a block that stops a player, as a liquid that does not
    /// fall needs ([`block_kinds::supported`]).
    fn supported(&self, pos: BlockPos) -> bool {
        let open = self.is_open();
        let (cell, below) = (self.cell_at(pos, open), self.cell_at(down(pos), open));
        cell.zip(below)
            .is_some_and(|(cell, below)| block_kinds::supported(cell.kind, below.kind, down(pos).y))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Honey, chocolate with its `stands` bit, feeds no flow, as still chocolate does.
    #[test]
    fn honey_feeds_no_flow() {
        let liquids = crate::data::Data::builtin().liquids();
        let chocolate = liquids.of(80).unwrap();
        let cell = |kind, data| Cell {
            kind,
            data,
            light: 0,
        };
        assert_eq!(liquids.level(chocolate, cell(80, 0)), Some(Level::Still));
        assert_eq!(liquids.level(chocolate, cell(80, 0x20)), None);
        assert_eq!(liquids.level(chocolate, cell(81, 0x25)), None);
        assert_eq!(
            liquids.level(chocolate, cell(81, 5)),
            Some(Level::Flowing(5))
        );
    }
}
