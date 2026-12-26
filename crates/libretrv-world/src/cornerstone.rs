//! Cornerstones: a player's build, placed on a plot.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;
use std::time::{Duration, Instant};

use libretrv_content::kiwi::Cell;
use libretrv_store::{Aabb, AccountId, OBJECT_ROTATIONS, ObjectId, Store, StoreError, WorldId};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tracing::warn;

use crate::adventure::{LOT_BASE, LOT_DEPTH};
use crate::block::{Block, BlockCatalog};
use crate::columns::{
    COLUMN_EDGE, COLUMN_HEIGHT, block_cell, column_origin, index_in_column, pos_in_column,
};
use crate::content::WorldContent;
use crate::data::Cornerstones;
use crate::dungeons::{inverse, turn};
use crate::events::{BlockChange, EntityId, EntityIds};
use crate::garden::{self, GardenEntry};
use crate::geom::{BlockPos, box_at, linear_index, local_of_index};
use crate::guard::{BlockPermit, EditTarget, PlotPermit, Protection};
use crate::objects::{ObjectSpec, ObjectView, check_object};
use crate::voxels::{self, BlobError, VoxelSet};

/// A lot's edge in blocks: one map column (`FUN_14092bfb0`).
pub const LOT_EDGE: i32 = COLUMN_EDGE;

/// The owner builds from this many layers under the plot's floor (`FUN_140754bb0`:
/// `floor - 50 <= y`).
pub const BAND_BELOW: i32 = 50;

/// ... to below this many over it (the same: `y < floor + 150`).
pub const BAND_ABOVE: i32 = 150;

/// A stored build's box (x, y, z) in the lot's frame: the lot by the band, the floor at y
/// [`BAND_BELOW`].
pub const LOT_DIMS: [u32; 3] = [
    LOT_EDGE as u32,
    (BAND_BELOW + BAND_ABOVE) as u32,
    LOT_EDGE as u32,
];

/// The cornerstone slots a player has (component 0x96 f3 holds four flags,
/// `FUN_140756080`).
pub const SLOTS: usize = 4;

/// The chunks of a lot's column, each relit once its plot is ready (`FUN_140755390`).
pub const LIT_CHUNKS: u32 = (COLUMN_HEIGHT / COLUMN_EDGE) as u32;

/// The key of a player's cornerstone settings in its profile's `extra` (trvd's structure).
pub const SETTINGS_KEY: &str = "cornerstone";

/// A player's cornerstone settings, kept in its profile's `extra` under [`SETTINGS_KEY`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CornerstoneSettings {
    /// The selected slot, below [`SLOTS`] (0x96 f2): a claim places its build and saves into it.
    pub slot: u8,
    /// Whether the owner's hits of every damage type pass in its lot (0x96 f5; off by default).
    pub damageable: bool,
}

impl CornerstoneSettings {
    /// `account`'s settings, the defaults where none are stored or they are unreadable.
    pub fn load(store: &mut Store, account: AccountId) -> Result<Self, StoreError> {
        let stored = store.profile().extra(account, SETTINGS_KEY)?;
        let settings = stored.map_or(Ok(Self::default()), Self::deserialize);
        Ok(settings
            .ok()
            .filter(|settings| usize::from(settings.slot) < SLOTS)
            .unwrap_or_default())
    }
}

/// An object standing in a lot, kept with its cornerstone in the lot's frame.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fixture {
    /// The prefab it is spawned from.
    pub path: String,
    /// Its cell in the lot's frame.
    pub cell: [u32; 3],
    /// Its quarter turns in the lot's frame.
    pub turn: u8,
    /// How it hangs ([`crate::ObjectView::tilt`]).
    #[serde(default, skip_serializing_if = "is_floor")]
    pub tilt: u8,
    /// The held item it was placed from, which its owner gets back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
}

/// Whether a fixture's tilt is a floor's, which a save leaves out.
#[allow(clippy::trivially_copy_pass_by_ref)] // serde's signature
fn is_floor(tilt: &u8) -> bool {
    *tilt == 0
}

impl Fixture {
    /// Whether it fits a lot: a valid object ([`check_object`]) on a cell inside [`LOT_DIMS`].
    pub(crate) fn fits(&self) -> bool {
        check_object(&self.path, self.turn, self.tilt).is_ok()
            && (0..3).all(|axis| self.cell[axis] < LOT_DIMS[axis])
    }
}

/// The fixtures and the garden of a save's fixtures column, and how many of its entries were left
/// out: unreadable, not fitting the lot, or a planted cell `voxels` holds no block on. Each entry
/// is a fixture, as today's trvd reads one, else a planted cell, else left out.
pub(crate) fn fixtures_of(
    saved: Option<&Value>,
    voxels: &BTreeMap<u32, Block>,
) -> (Vec<Fixture>, BTreeMap<u32, GardenEntry>, usize) {
    let entries = saved
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let planted = |entry: &GardenEntry| {
        let fits = (0..3).all(|axis| entry.cell[axis] < LOT_DIMS[axis]);
        let index = linear_index(entry.cell, LOT_DIMS);
        fits && voxels.get(&index).is_some_and(|block| !block.is_air())
    };
    let (mut fixtures, mut garden) = (Vec::new(), BTreeMap::new());
    for entry in entries {
        if let Ok(fixture) = Fixture::deserialize(entry) {
            if fixture.fits() {
                fixtures.push(fixture);
            }
        } else if let Some(planted) = GardenEntry::of_element(entry).filter(planted) {
            garden.insert(linear_index(planted.cell, LOT_DIMS), planted);
        }
    }
    let dropped = entries.len() - fixtures.len() - garden.len();
    (fixtures, garden, dropped)
}

/// The id of the fixture shown as `entity`: its negative ([`ObjectView::is_fixture`]).
pub(crate) fn fixture_id(entity: EntityId) -> ObjectId {
    ObjectId(-(entity.0 as i64))
}

/// What a claim places: a slot's content.
#[derive(Debug, Default)]
pub(crate) struct Content {
    /// The cells by index in [`LOT_DIMS`].
    pub(crate) voxels: BTreeMap<u32, Block>,
    /// The data words of its turned or pressed cells by index ([`voxels::VoxelSet::words`]).
    pub(crate) words: BTreeMap<u32, u32>,
    /// Whether they hold their turns in the lot's frame ([`voxels::VoxelSet::lot_words`]).
    pub(crate) lot_words: bool,
    /// The objects standing in the lot.
    pub(crate) fixtures: Vec<Fixture>,
    /// Its planted cells by index in [`LOT_DIMS`] (crate::garden).
    pub(crate) garden: BTreeMap<u32, GardenEntry>,
    /// The slot it saves into, and whether it is damageable.
    pub(crate) settings: CornerstoneSettings,
    pub(crate) revision: Option<u32>,
    /// Whether it changed since.
    pub(crate) unsaved: bool,
    /// How many saved cells and fixtures could not be restored.
    pub(crate) dropped: usize,
}

/// A cornerstone's save, as [`libretrv_store::Cornerstones::save`] writes it.
#[derive(Debug)]
pub(crate) struct Saving {
    pub(crate) slot: u8,
    /// The claim's own revision, written over in place.
    pub(crate) over: Option<u32>,
    pub(crate) blob: Vec<u8>,
    pub(crate) fixtures: Option<Value>,
}

impl Saving {
    /// Writes it for `owner`; returns the revision written.
    pub(crate) fn write(&self, store: &mut Store, owner: AccountId) -> Result<u32, StoreError> {
        let fixtures = self.fixtures.as_ref();
        let mut cornerstones = store.cornerstones();
        cornerstones.save(owner, self.slot, self.over, &self.blob, fixtures)
    }
}

/// Where a data word holds its cell's quarter turn, wire bits 27 and 28.
const TURN_SHIFT: u32 = 27;

/// The cell data word `word` turned `turns` quarter turns more.
fn turned(word: u32, turns: u8) -> u32 {
    let turn = ((word >> TURN_SHIFT) + u32::from(turns)) & 3;
    (word & !(3 << TURN_SHIFT)) | turn << TURN_SHIFT
}

/// The data word of the material of the solid block `block`, `None` for air.
fn own_word(blocks: &BlockCatalog, block: Block) -> Option<u32> {
    let cell = block_cell(blocks, block).filter(|_| !block.is_air());
    cell.map(|cell| cell.data)
}

/// Where a facing's turn puts a lot's cells back over its column, (x, z). The value for 2
/// is a guess.
const TURN_OFFSET: [[i32; 2]; 4] = [[0, 0], [0, 15], [15, 15], [15, 0]];

/// Where a plot of each facing stands over its lot's column, (x, z) (118 plot spawns of
/// the captures, one of the hub's at facing 2).
const STAND: [[f32; 2]; 4] = [[8.0, 0.1], [0.1, 8.0], [8.0, 15.9], [15.9, 8.0]];

/// Where a plot stands (trvd: the hub entry's captured plots).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlotSpec {
    /// Its lot's column, the minimum x and z: multiples of [`LOT_EDGE`].
    pub origin: [i32; 2],
    /// The first air layer over the lot's ground, the plot's own y (`CornerstoneInfo`
    /// f2, the band's base).
    pub floor: i32,
    /// Quarter turns, 0 to 3 (`CornerstoneInfo` f3): the plot stands on the lot's z-min edge at
    /// 0, x-min at 1, z-max at 2 and x-max at 3, facing in.
    pub facing: u8,
}

impl PlotSpec {
    /// The band's box in the world, `None` when it leaves the `i32` range.
    pub fn band(&self) -> Option<Aabb> {
        let [x, z] = self.origin.map(i64::from);
        let bottom = i64::from(self.floor) - i64::from(BAND_BELOW);
        box_at([x, bottom, z], LOT_DIMS)
    }

    /// Where the plot stands: on its floor at the middle of its lot's edge, 0.1 inside.
    pub fn stand(&self) -> [f32; 3] {
        let [x, z] = STAND[usize::from(self.facing & 3)];
        let [ox, oz] = self.origin.map(|v| v as f32);
        [ox + x, self.floor as f32, oz + z]
    }

    /// The heights of its column a cornerstone on it shows: from its base's bottom to the column's
    /// top.
    fn heights(&self) -> Range<i32> {
        let bottom = self.floor.saturating_sub(LOT_DEPTH).clamp(0, COLUMN_HEIGHT);
        bottom..COLUMN_HEIGHT
    }

    /// The layer step that shows height `y`: k for the layer k over the floor and for the layer
    /// k + 1 under it.
    fn step_of(&self, y: i32) -> u32 {
        let over = i64::from(y) - i64::from(self.floor);
        u32::try_from(if over >= 0 { over } else { -1 - over }).unwrap_or(u32::MAX)
    }

    /// The heights of its column layer step `step` shows ([`PlotSpec::step_of`]): the layer over
    /// the floor and the one under it, those within the column.
    fn step_heights(&self, step: u32) -> impl Iterator<Item = i32> {
        let heights = self.heights();
        let step = i64::from(step);
        let floor = i64::from(self.floor);
        [floor + step, floor - 1 - step]
            .into_iter()
            .filter_map(|y| i32::try_from(y).ok())
            .filter(move |y| heights.contains(y))
    }

    /// The world cell of the lot-frame cell `local`.
    fn world_of(&self, local: [u32; 3]) -> Option<BlockPos> {
        let [x, y, z] = local.map(i64::from);
        let [tx, _, tz] = turn([x as i32, 0, z as i32], self.facing);
        let [ox, oz] = TURN_OFFSET[usize::from(self.facing & 3)];
        BlockPos::from_i64(
            i64::from(self.origin[0]) + i64::from(tx + ox),
            i64::from(self.floor) - i64::from(BAND_BELOW) + y,
            i64::from(self.origin[1]) + i64::from(tz + oz),
        )
    }

    /// The quarter turns in the lot's frame of an object turned `rotation` in the world: a turn
    /// gains the facing, as a station's yaw gains 90 degrees a facing and a rotation is -90 degrees.
    pub fn local_turn(&self, rotation: u8) -> u8 {
        (rotation + self.facing) % OBJECT_ROTATIONS
    }

    /// The lot-frame cell of the world cell `pos`, `None` outside the band.
    pub fn local_of(&self, pos: BlockPos) -> Option<[u32; 3]> {
        let [x, y, z] = pos.to_i64();
        let rel = [
            x - i64::from(self.origin[0]),
            y - i64::from(self.floor) + i64::from(BAND_BELOW),
            z - i64::from(self.origin[1]),
        ];
        let inside = (0..3).all(|axis| (0..i64::from(LOT_DIMS[axis])).contains(&rel[axis]));
        if !inside {
            return None;
        }
        // Inside the band, each offset fits an i32 and a u32.
        let [ox, oz] = TURN_OFFSET[usize::from(self.facing & 3)];
        let back = [rel[0] as i32 - ox, 0, rel[2] as i32 - oz];
        let [lx, _, lz] = turn(back, inverse(self.facing));
        Some([lx as u32, rel[1] as u32, lz as u32])
    }
}

/// A plot's state (`KCornerstoneState`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlotState {
    /// Unclaimed (0).
    Free,
    /// Claimed, its build still rising (2).
    Building,
    /// Its cornerstone stands, and the owner may build (1).
    Ready,
}

/// What trvd and tests can see of a plot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlotView {
    /// The entity id it is shown with, fixed for the instance's life.
    pub id: EntityId,
    /// Where it stands.
    pub spec: PlotSpec,
    pub state: PlotState,
    /// The owner of the cornerstone standing on it.
    pub owner: Option<AccountId>,
    /// Whether that cornerstone is damageable ([`CornerstoneSettings::damageable`]).
    pub damageable: bool,
}

/// One plot of an instance, with the cornerstone standing on it.
#[derive(Debug)]
pub(crate) struct Plot {
    pub(crate) id: EntityId,
    pub(crate) spec: PlotSpec,
    /// Placed and taken by [`Plots::stand`] and [`Plots::take`] alone, which keep the index of
    /// the standing ones. Boxed: a world has hundreds of plots and few stand.
    pub(crate) cornerstone: Option<Box<PlacedCornerstone>>,
}

impl Plot {
    pub(crate) fn state(&self) -> PlotState {
        let state = |cornerstone: &PlacedCornerstone| match cornerstone.stage {
            Stage::Building { .. } => PlotState::Building,
            Stage::Ready { .. } => PlotState::Ready,
        };
        self.cornerstone.as_deref().map_or(PlotState::Free, state)
    }
}

/// The plots of an instance, by their lot's column. An adventure world holds every lot of its
/// zones, often a thousand or more, so what runs often looks a plot up by its id or walks the
/// standing cornerstones alone.
#[derive(Debug, Default)]
pub(crate) struct Plots {
    by_origin: BTreeMap<[i32; 2], Plot>,
    /// Each plot's column by its id, fixed for the instance's life.
    by_id: HashMap<EntityId, [i32; 2]>,
    /// The columns of the plots a cornerstone stands on.
    standing: BTreeSet<[i32; 2]>,
}

impl Plots {
    /// The plots of `specs` in `world`, with ids from `ids`. A plot out of the `i32` range, off
    /// the grid, facing no edge, with its floor off its column's heights, in an earlier plot's
    /// column or touching one of `areas` is left out and logged.
    pub(crate) fn new(
        world: WorldId,
        specs: &[PlotSpec],
        areas: &[Protection],
        ids: &EntityIds,
    ) -> Self {
        let mut plots = BTreeMap::new();
        for &spec in specs {
            let off_grid = spec.origin.iter().any(|v| v.rem_euclid(LOT_EDGE) != 0);
            let refusal = match spec.band() {
                None => Some("out of range"),
                Some(_) if off_grid => Some("off the grid"),
                Some(_) if spec.facing > 3 => Some("facing no edge"),
                Some(_) if !(0..COLUMN_HEIGHT).contains(&spec.floor) => {
                    Some("its floor off the column")
                }
                Some(_) if plots.contains_key(&spec.origin) => Some("in another plot's column"),
                Some(band) if areas.iter().any(|area| area.bounds.intersects(&band)) => {
                    Some("touching a protected area")
                }
                Some(_) => None,
            };
            if let Some(refusal) = refusal {
                warn!(%world, ?spec, refusal, "a plot is left out");
                continue;
            }
            let (id, cornerstone) = (ids.next(), None);
            plots.insert(
                spec.origin,
                Plot {
                    id,
                    spec,
                    cornerstone,
                },
            );
        }
        let by_id = plots
            .values()
            .map(|plot| (plot.id, plot.spec.origin))
            .collect();
        Self {
            by_origin: plots,
            by_id,
            standing: BTreeSet::new(),
        }
    }

    /// The plot whose column holds `pos`.
    pub(crate) fn at(&self, pos: BlockPos) -> Option<&Plot> {
        self.by_origin.get(&column_origin(pos.x, pos.z))
    }

    pub(crate) fn get(&self, id: EntityId) -> Option<&Plot> {
        self.by_origin.get(self.by_id.get(&id)?)
    }

    pub(crate) fn get_mut(&mut self, id: EntityId) -> Option<&mut Plot> {
        self.by_origin.get_mut(self.by_id.get(&id)?)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &Plot> {
        self.by_origin.values()
    }

    /// The plots a cornerstone stands on, by their columns.
    pub(crate) fn standing(&self) -> impl Iterator<Item = &Plot> {
        let plots = self.standing.iter();
        plots.filter_map(|origin| self.by_origin.get(origin))
    }

    /// The cornerstones standing on them.
    pub(crate) fn placed(&self) -> impl Iterator<Item = &PlacedCornerstone> {
        self.standing()
            .filter_map(|plot| plot.cornerstone.as_deref())
    }

    pub(crate) fn placed_mut(&mut self) -> impl Iterator<Item = &mut PlacedCornerstone> {
        self.by_origin
            .values_mut()
            .filter_map(|plot| plot.cornerstone.as_deref_mut())
    }

    /// The plot `owner`'s cornerstone stands on.
    pub(crate) fn of_mut(&mut self, owner: AccountId) -> Option<&mut Plot> {
        let owns = |plot: &&Plot| {
            (plot.cornerstone.as_ref()).is_some_and(|cornerstone| cornerstone.owner == owner)
        };
        let origin = self.standing().find(owns)?.spec.origin;
        self.by_origin.get_mut(&origin)
    }

    /// `cornerstone` stands on the plot `id`; nothing for no such plot.
    pub(crate) fn stand(&mut self, id: EntityId, cornerstone: PlacedCornerstone) {
        if let Some(plot) = self.get_mut(id) {
            plot.cornerstone = Some(Box::new(cornerstone));
            let origin = plot.spec.origin;
            self.standing.insert(origin);
        }
    }

    /// The cornerstone of `owner` taken off its plot, with the plot's id.
    pub(crate) fn take(&mut self, owner: AccountId) -> Option<(EntityId, PlacedCornerstone)> {
        let plot = self.of_mut(owner)?;
        let (id, origin) = (plot.id, plot.spec.origin);
        let cornerstone = plot.cornerstone.take()?;
        self.standing.remove(&origin);
        Some((id, *cornerstone))
    }

    /// What the cornerstone standing in the column of `pos` shows there, if it shows it.
    pub(crate) fn shown_at(&self, pos: BlockPos) -> Option<Shown> {
        self.at(pos)?.cornerstone.as_ref()?.shown(pos)
    }

    /// The block of [`Plots::shown_at`].
    pub(crate) fn block_at(&self, pos: BlockPos) -> Option<Block> {
        self.shown_at(pos).map(Shown::block)
    }
}

/// What a standing cornerstone shows at a cell of its column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shown {
    /// A block the owner stored there, or the air over the floor.
    Block(Block),
    /// The lot's base under the floor, [`LOT_BASE`], solid as this block, the terrain's ground
    /// ([`crate::TerrainGenerator::ground`]).
    Base(Block),
    /// A garden plant's block, its cell carrying this data word ([`garden::Tending::word`]).
    Plant(Block, u32),
    /// A block whose cell carries this data word of its own: turned when placed, or pressed
    /// (`crate::instance`'s cell words).
    Worded(Block, u32),
}

impl Shown {
    pub(crate) fn block(self) -> Block {
        match self {
            Shown::Block(block)
            | Shown::Base(block)
            | Shown::Plant(block, _)
            | Shown::Worded(block, _) => block,
        }
    }

    /// Its map cell, `None` for a block without a material ([`block_cell`]).
    pub(crate) fn cell(self, blocks: &BlockCatalog) -> Option<Cell> {
        match self {
            Shown::Block(block) => block_cell(blocks, block),
            Shown::Base(_) => Some(LOT_BASE),
            Shown::Plant(block, data) | Shown::Worded(block, data) => Some(Cell {
                data,
                ..block_cell(blocks, block)?
            }),
        }
    }
}

/// What a sweep of a standing garden changed ([`PlacedCornerstone::tend`]).
#[derive(Debug, Default)]
pub(crate) struct GardenChanges {
    /// The upkeep entities of the garden plants that sprouted.
    pub(crate) spawns: Vec<ObjectView>,
    /// The cells that changed, as shown.
    pub(crate) cells: Vec<BlockChange>,
    /// The garden plants whose bodies alone changed, each with its state when that changed.
    pub(crate) plants: Vec<(BlockPos, Option<u32>)>,
}

/// Whether a cornerstone's cell `shown` differs from the world's cell `world` there, as the client
/// holds them: in kind or data (the light is left out).
pub(crate) fn differs(world: Option<Cell>, shown: Option<Cell>) -> bool {
    let key = |cell: Option<Cell>| cell.map(|cell| (cell.kind, cell.data));
    key(world) != key(shown)
}

/// What trvd and tests can see of a placed cornerstone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CornerstoneView {
    pub owner: AccountId,
    /// Its band ([`PlotSpec::band`]).
    pub band: Aabb,
    /// Number of edited positions it holds.
    pub blocks: usize,
    /// Whether it changed since it was last saved or loaded.
    pub unsaved: bool,
    /// The revision it was loaded from or last saved as.
    pub revision: Option<u32>,
}

/// Where a claim's reply stands.
#[derive(Clone, Copy, Debug)]
enum Stage {
    /// `sent` layer steps went out of the `steps` the build needs.
    Building { sent: u32, steps: u32 },
    /// Ready since `at` on the claim's clock, `lit` chunks relit.
    Ready { at: Instant, lit: u32 },
}

/// What a claim's reply sends next ([`PlacedCornerstone::due`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Due {
    /// This layer step.
    Step(u32),
    /// The plot turns ready, at this time on the claim's clock.
    Ready(Instant),
    /// This chunk of the lot's column is relit.
    Lit(u32),
}

/// The cells of one layer of a column.
const LAYER: u32 = (COLUMN_EDGE * COLUMN_EDGE) as u32;

/// A cornerstone standing on a plot.
#[derive(Debug)]
pub(crate) struct PlacedCornerstone {
    owner: AccountId,
    /// The owner's player entity, the actor the client's policy compares.
    entity: EntityId,
    lot: PlotSpec,
    /// Edited cells by index in the lot's frame ([`LOT_DIMS`]).
    voxels: BTreeMap<u32, Block>,
    /// The data words of its cells by index ([`Shown::Worded`]).
    words: BTreeMap<u32, u32>,
    /// Whether they hold their turns in the lot's frame, every solid cell the owner built with one.
    /// An older save holds them as the world showed them on the plot it was built on, none for a
    /// cell unturned there, and does not say how that faced. They are shown as kept until the owner
    /// builds: the plot it builds on is taken for that one ([`PlacedCornerstone::frame_words`]).
    lot_words: bool,
    /// The block the base is solid as ([`Shown::Base`]).
    ground: Block,
    /// The cells of its column, by column index ([`index_in_column`]), this lot does not show:
    /// outside the world, in a protected area, or over a cell the client protects at the claim.
    hidden: BTreeSet<u32>,
    /// The cells of its column, by column index, its claim's raise writes: those that differ from
    /// the world's at the claim.
    writes: BTreeSet<u32>,
    /// The objects standing in the lot, by the ids they are shown with.
    fixtures: BTreeMap<ObjectId, Fixture>,
    /// Those of `fixtures` that live only while the lot is out and are never saved nor moved: the
    /// Delve Gateways, which the lot's next load leaves out.
    live: BTreeSet<ObjectId>,
    /// Its planted cells by index in the lot's frame (crate::garden).
    garden: BTreeMap<u32, GardenEntry>,
    /// The upkeep entities its garden plants are shown with, by index.
    upkeep: BTreeMap<u32, EntityId>,
    /// When its garden is next due a growth, Unix ms ([`PlacedCornerstone::tend`]).
    garden_due: i64,
    /// The slot it saves into.
    slot: u8,
    /// Whether the owner's hits of every damage type pass ([`CornerstoneSettings::damageable`]).
    damageable: bool,
    unsaved: bool,
    /// When a flush first saw it unsaved ([`PlacedCornerstone::save_due`]).
    unsaved_seen: Option<Instant>,
    revision: Option<u32>,
    /// Whether `revision` is this claim's own, which its saves write over.
    own_revision: bool,
    claimed: Instant,
    stage: Stage,
}

impl PlacedCornerstone {
    /// A cornerstone claimed at `claimed` on a checked plot, holding `content` (its fixtures shown
    /// with ids drawn from `ids`, its base solid as `ground`). It shows its column's cells at the
    /// positions `shows` takes. Its build is to rise with the shown cells that `differs` from the
    /// world's.
    pub(crate) fn new(
        permit: PlotPermit,
        content: Content,
        ground: Block,
        ids: &EntityIds,
        claimed: Instant,
        shows: impl Fn(BlockPos) -> bool,
        differs: impl Fn(BlockPos, Shown) -> bool,
    ) -> Self {
        let fixtures = content
            .fixtures
            .into_iter()
            .map(|fixture| (fixture_id(ids.next()), fixture));
        let tended = (content.garden.iter()).filter(|(_, entry)| entry.tending.is_some());
        let upkeep = tended.map(|(&index, _)| (index, ids.next())).collect();
        let mut cornerstone = Self {
            owner: permit.owner(),
            entity: permit.entity(),
            lot: permit.lot(),
            voxels: content.voxels,
            words: content.words,
            lot_words: content.lot_words,
            ground,
            hidden: BTreeSet::new(),
            writes: BTreeSet::new(),
            fixtures: fixtures.collect(),
            live: BTreeSet::new(),
            garden: content.garden,
            upkeep,
            garden_due: i64::MIN,
            slot: content.settings.slot,
            damageable: content.settings.damageable,
            unsaved: content.unsaved,
            unsaved_seen: None,
            revision: content.revision,
            own_revision: false,
            claimed,
            stage: Stage::Building { sent: 0, steps: 0 },
        };
        let hidden = cornerstone.column().filter(|&(_, pos)| !shows(pos));
        cornerstone.hidden = hidden.map(|(index, _)| index).collect();
        let writes: Vec<(u32, BlockPos)> = cornerstone
            .cells()
            .filter(|&(_, pos, shown)| differs(pos, shown))
            .map(|(index, pos, _)| (index, pos))
            .collect();
        let steps = writes
            .iter()
            .map(|&(_, pos)| cornerstone.lot.step_of(pos.y) + 1);
        let steps = steps.max().unwrap_or(0);
        cornerstone.writes = writes.into_iter().map(|(index, _)| index).collect();
        cornerstone.stage = Stage::Building { sent: 0, steps };
        cornerstone
    }

    pub(crate) fn owner(&self) -> AccountId {
        self.owner
    }

    pub(crate) fn entity(&self) -> EntityId {
        self.entity
    }

    pub(crate) fn damageable(&self) -> bool {
        self.damageable
    }

    /// Makes it damageable or not; whether that changed it.
    pub(crate) fn set_damageable(&mut self, damageable: bool) -> bool {
        std::mem::replace(&mut self.damageable, damageable) != damageable
    }

    pub(crate) fn slot(&self) -> u8 {
        self.slot
    }

    /// Its band ([`PlotSpec::band`]), in range since its plot was checked.
    pub(crate) fn volume(&self) -> Aabb {
        self.lot
            .band()
            .expect("a placed cornerstone's plot is checked")
    }

    pub(crate) fn is_unsaved(&self) -> bool {
        self.unsaved
    }

    pub(crate) fn revision(&self) -> Option<u32> {
        self.revision
    }

    /// Its content, which a move takes along.
    pub(crate) fn into_content(self) -> Content {
        let settings = CornerstoneSettings {
            slot: self.slot,
            damageable: self.damageable,
        };
        Content {
            voxels: self.voxels,
            words: self.words,
            lot_words: self.lot_words,
            fixtures: (self.fixtures.into_iter())
                .filter(|(id, _)| !self.live.contains(id))
                .map(|(_, fixture)| fixture)
                .collect(),
            garden: self.garden,
            settings,
            revision: self.revision,
            unsaved: self.unsaved,
            dropped: 0,
        }
    }

    /// The cells and items of its live fixtures that still have one ([`PlacedCornerstone::set_live`]):
    /// nothing else keeps them when the lot goes.
    pub(crate) fn unspent(&self) -> Vec<(BlockPos, String)> {
        let live = (self.live.iter()).filter_map(|id| self.fixtures.get(id));
        live.filter_map(|fixture| Some((self.lot.world_of(fixture.cell)?, fixture.item.clone()?)))
            .collect()
    }

    /// Its fixtures as placed objects in the world, each with the entity id its id names.
    pub(crate) fn fixture_views(&self) -> impl Iterator<Item = ObjectView> + '_ {
        self.fixtures.iter().filter_map(|(&id, fixture)| {
            Some(ObjectView {
                id,
                path: fixture.path.clone(),
                cell: self.lot.world_of(fixture.cell)?,
                rotation: (fixture.turn + OBJECT_ROTATIONS - self.lot.facing) % OBJECT_ROTATIONS,
                tilt: fixture.tilt,
                owner: Some(self.owner),
                entity: Some(EntityId(id.0.unsigned_abs())),
            })
        })
    }

    pub(crate) fn fixture(&self, id: ObjectId) -> Option<&Fixture> {
        self.fixtures.get(&id)
    }

    /// Keeps the object `spec`, placed in its band from `item`, as a fixture shown as `entity`, its
    /// cell air in the build so that it stays clear on any plot. `None` (and nothing
    /// changes) outside the band.
    pub(crate) fn add_fixture(
        &mut self,
        spec: ObjectSpec,
        item: Option<String>,
        entity: EntityId,
    ) -> Option<ObjectView> {
        let cell = self.lot.local_of(spec.cell)?;
        let fixture = Fixture {
            path: spec.path.clone(),
            cell,
            turn: self.lot.local_turn(spec.rotation),
            tilt: spec.tilt,
            item,
        };
        self.voxels
            .entry(linear_index(cell, LOT_DIMS))
            .or_insert(Block::Air);
        let id = fixture_id(entity);
        self.fixtures.insert(id, fixture);
        self.unsaved = true;
        Some(ObjectView {
            id,
            path: spec.path,
            cell: spec.cell,
            rotation: spec.rotation,
            tilt: spec.tilt,
            owner: Some(self.owner),
            entity: Some(entity),
        })
    }

    /// Keeps the cell `pos` of its band, which holds the seed `seed` now, as planted at `planted`
    /// (Unix ms).
    pub(crate) fn plant(&mut self, pos: BlockPos, seed: &str, planted: i64) {
        if let Some(cell) = self.lot.local_of(pos) {
            let (seed, grown, tending) = (seed.to_owned(), None, None);
            let entry = GardenEntry {
                cell,
                seed,
                planted,
                grown,
                tending,
            };
            let index = linear_index(cell, LOT_DIMS);
            // What grows there is no turned block.
            self.words.remove(&index);
            self.garden.insert(index, entry);
            self.unsaved = true;
        }
    }

    /// Grows its garden to `now`, Unix ms, when it is due or the build changed since
    /// ([`garden::grow`]), each garden plant that sprouted shown with an upkeep entity drawn from
    /// `ids`. Returns what changed of what it shows.
    pub(crate) fn tend(
        &mut self,
        now: i64,
        content: &WorldContent,
        ids: &EntityIds,
    ) -> GardenChanges {
        if now < self.garden_due {
            return GardenChanges::default();
        }
        let owner = self.owner;
        let tended = garden::grow(&mut self.voxels, &mut self.garden, owner, now, content);
        self.garden_due = tended.next;
        self.unsaved |= tended.changed();
        // Every garden plant that sprouted is shown with an upkeep entity, as at a claim
        // (`PlacedCornerstone::new`); only cells it shows go out.
        let mut changes = GardenChanges::default();
        for &index in &tended.cells {
            let cell = local_of_index(index, LOT_DIMS);
            let Some(pos) = cell.and_then(|cell| self.lot.world_of(cell)) else {
                continue;
            };
            let entry = self.garden.get(&index);
            if entry.is_some_and(|entry| entry.tending.is_some()) {
                self.upkeep.insert(index, ids.next());
                let upkeep = self.upkeep_view(pos, &content.blocks);
                changes.spawns.extend(upkeep);
            }
            if let Some(shown) = self.shown(pos) {
                let block = shown.block();
                changes.cells.push(BlockChange { pos, block });
            }
        }
        let shown = |index| {
            let pos = self.lot.world_of(local_of_index(index, LOT_DIMS)?)?;
            self.shown(pos).map(|_| pos)
        };
        let plants = tended.plants.into_iter();
        let plants = plants.filter_map(|(index, stage)| Some((shown(index)?, stage)));
        changes.plants = plants.collect();
        changes
    }

    /// Waters at `now`, Unix ms, with `source` each garden plant it shows whose cell `meets`
    /// takes and whose upkeep interactive takes `source`, by an amount where `allowed` names it
    /// ([`garden::gives`], [`garden::Tending::water`]).
    pub(crate) fn water(
        &mut self,
        meets: impl Fn(BlockPos) -> bool,
        source: &str,
        allowed: &[String],
        now: i64,
        content: &WorldContent,
    ) -> Vec<(BlockPos, Option<u32>)> {
        let cell = |index| self.lot.world_of(local_of_index(index, LOT_DIMS)?);
        let reached = (self.upkeep.keys()).filter_map(|&index| Some((index, cell(index)?)));
        let reached: Vec<(u32, BlockPos)> = reached
            .filter(|&(_, pos)| meets(pos) && self.shown(pos).is_some())
            .collect();
        let mut watered = Vec::new();
        for (index, pos) in reached {
            let upkeep =
                (self.voxels.get(&index)).and_then(|block| content.blocks.upkeep(block.id()?));
            let give =
                upkeep.and_then(|upkeep| garden::gives(upkeep, source, &content.plants, allowed));
            let Some(GardenEntry {
                grown: Some(plant),
                tending: Some(tending),
                ..
            }) = self.garden.get_mut(&index)
            else {
                continue;
            };
            let (row, state) = (content.plants.garden(plant), tending.state);
            if let Some((row, give)) = row.zip(give)
                && tending.water(row, give, now)
            {
                watered.push((pos, (tending.state != state).then_some(tending.state)));
            }
        }
        if !watered.is_empty() {
            // Its next roll is due a period on (garden::Tending::tend).
            self.garden_due = i64::MIN;
            self.unsaved = true;
        }
        watered
    }

    /// Harvests at `now`, Unix ms, each ready garden plant it shows whose cell and upkeep entity
    /// `meets` takes and whose upkeep interactive `allowed` names ([`garden::Tending::harvest`]).
    /// Returns those harvested.
    pub(crate) fn harvest(
        &mut self,
        meets: impl Fn(BlockPos, EntityId) -> bool,
        allowed: &[String],
        now: i64,
        content: &WorldContent,
    ) -> Vec<garden::Harvested> {
        let cell = |index| self.lot.world_of(local_of_index(index, LOT_DIMS)?);
        let shown = (self.upkeep.iter()).filter_map(|(&i, &entity)| Some((i, cell(i)?, entity)));
        let reached: Vec<(u32, BlockPos)> = shown
            .filter(|&(_, pos, entity)| meets(pos, entity) && self.shown(pos).is_some())
            .map(|(index, pos, _)| (index, pos))
            .collect();
        let mut harvested = Vec::new();
        for (index, pos) in reached {
            let upkeep =
                (self.voxels.get(&index)).and_then(|block| content.blocks.upkeep(block.id()?));
            let upkeep = upkeep.and_then(|upkeep| content.plants.upkeep(upkeep));
            if !upkeep.is_some_and(|upkeep| allowed.contains(&upkeep.path)) {
                continue;
            }
            let Some(GardenEntry {
                grown: Some(plant),
                tending: Some(tending),
                ..
            }) = self.garden.get_mut(&index)
            else {
                continue;
            };
            let row = content.plants.garden(plant);
            if let Some(tag) = row.and_then(|row| tending.harvest(row, now)) {
                let (plant, state) = (plant.clone(), tending.state);
                harvested.push(garden::Harvested {
                    pos,
                    plant,
                    tag,
                    state,
                });
            }
        }
        if !harvested.is_empty() {
            self.garden_due = i64::MIN;
            self.unsaved = true;
        }
        harvested
    }

    /// Makes due at `now`, Unix ms, each sprout of the block kind `kind` whose cell `meets` takes
    /// and that grows into something there ([`garden::fits`]), as if planted its sprout row's time
    /// before (the Insta-Grower): its next sweep grows it.
    pub(crate) fn hasten(
        &mut self,
        meets: impl Fn(BlockPos) -> bool,
        kind: i64,
        now: i64,
        content: &WorldContent,
    ) -> usize {
        let mut hastened = 0;
        for (index, entry) in self.garden.iter_mut().filter(|(_, e)| e.grown.is_none()) {
            let block = self.voxels.get(index).and_then(|block| block.id());
            let material = block.and_then(|id| content.blocks.material(id));
            let sprout = content.plants.sprout(&entry.seed);
            let pos = self.lot.world_of(entry.cell);
            let (Some(material), Some(sprout), Some(pos)) = (material, sprout, pos) else {
                continue;
            };
            let due = now.saturating_sub(sprout.seconds.saturating_mul(1000));
            let grows = || garden::fits(sprout, entry.cell, &self.voxels, content);
            if material.block_type == kind && meets(pos) && entry.planted > due && grows() {
                entry.planted = due;
                hastened += 1;
            }
        }
        if hastened > 0 {
            self.garden_due = i64::MIN;
            self.unsaved = true;
        }
        hastened
    }

    /// The upkeep entity of the garden plant at `pos` ([`garden::upkeep_view`]), unless this lot
    /// does not show its cell (`hidden`): an entity only for a cell it shows or will raise.
    pub(crate) fn upkeep_view(&self, pos: BlockPos, blocks: &BlockCatalog) -> Option<ObjectView> {
        let index = self.index_of(pos)?;
        let at = self.column_index_of(pos);
        let hidden = at.is_none_or(|at| self.hidden.contains(&at));
        let (entry, &entity) = (self.garden.get(&index)?, self.upkeep.get(&index)?);
        let upkeep = blocks.upkeep(self.voxels.get(&index)?.id()?)?;
        let tending = entry.tending.as_ref().filter(|_| !hidden)?;
        let view = garden::upkeep_view(upkeep, pos, tending, self.owner, entity);
        Some(view)
    }

    /// The upkeep interactives of its garden plants it shows whose cell and upkeep entity `meets`
    /// takes ([`BlockCatalog::upkeep`]), each once.
    pub(crate) fn upkeeps(
        &self,
        meets: impl Fn(BlockPos, EntityId) -> bool,
        blocks: &BlockCatalog,
    ) -> BTreeSet<String> {
        let cell = |index| self.lot.world_of(local_of_index(index, LOT_DIMS)?);
        let reached = (self.upkeep.iter()).filter_map(|(&index, &entity)| {
            let pos = cell(index)?;
            (meets(pos, entity) && self.shown(pos).is_some()).then_some(index)
        });
        let upkeep = |index| blocks.upkeep(self.voxels.get(&index)?.id()?);
        reached.filter_map(upkeep).map(str::to_owned).collect()
    }

    /// The upkeep entities of its garden plants ([`PlacedCornerstone::upkeep_view`]).
    pub(crate) fn upkeep_views<'a>(
        &'a self,
        blocks: &'a BlockCatalog,
    ) -> impl Iterator<Item = ObjectView> + 'a {
        let cell = |&index| self.lot.world_of(local_of_index(index, LOT_DIMS)?);
        let cells = self.upkeep.keys().filter_map(cell);
        cells.filter_map(|pos| self.upkeep_view(pos, blocks))
    }

    /// The garden plant at `pos` and the upkeep entity it is shown with.
    pub(crate) fn plant_at(&self, pos: BlockPos) -> Option<(&GardenEntry, EntityId)> {
        let index = self.index_of(pos)?;
        Some((self.garden.get(&index)?, *self.upkeep.get(&index)?))
    }

    /// Moves every time of its garden `ms` back (`garden.age`); its next sweep grows what is due
    /// then. Returns how many plants it holds.
    pub(crate) fn age_garden(&mut self, ms: i64) -> usize {
        for entry in self.garden.values_mut() {
            entry.planted = entry.planted.saturating_sub(ms);
            if let Some(tending) = &mut entry.tending {
                tending.grow = tending.grow.saturating_sub(ms);
                tending.stamp = tending.stamp.saturating_sub(ms);
            }
        }
        self.garden_due = i64::MIN;
        self.unsaved |= !self.garden.is_empty();
        self.garden.len()
    }

    /// The planted cell at `pos`.
    pub(crate) fn garden_at(&self, pos: BlockPos) -> Option<&GardenEntry> {
        self.garden.get(&self.index_of(pos)?)
    }

    /// Its planted cells.
    pub(crate) fn garden(&self) -> impl Iterator<Item = &GardenEntry> {
        self.garden.values()
    }

    /// Takes the fixture `id` away.
    pub(crate) fn set_live(&mut self, id: ObjectId, keep_item: bool) -> bool {
        let Some(fixture) = self.fixtures.get_mut(&id) else {
            return false;
        };
        if !keep_item {
            fixture.item = None;
        }
        self.live.insert(id);
        true
    }

    pub(crate) fn take_fixture(&mut self, id: ObjectId) -> Option<Fixture> {
        self.live.remove(&id);
        let fixture = self.fixtures.remove(&id)?;
        self.unsaved = true;
        Some(fixture)
    }

    /// Whether `pos` lies in its band.
    pub(crate) fn holds(&self, pos: BlockPos) -> bool {
        self.lot.local_of(pos).is_some()
    }

    pub(crate) fn view(&self) -> CornerstoneView {
        CornerstoneView {
            owner: self.owner,
            band: self.volume(),
            blocks: self.voxels.len(),
            unsaved: self.unsaved,
            revision: self.revision,
        }
    }

    fn index_of(&self, pos: BlockPos) -> Option<u32> {
        Some(linear_index(self.lot.local_of(pos)?, LOT_DIMS))
    }

    /// The layer steps shown: every one once the plot is ready.
    fn steps_shown(&self) -> u32 {
        match self.stage {
            Stage::Building { sent, .. } => sent,
            Stage::Ready { .. } => u32::MAX,
        }
    }

    /// The column index of `pos`, if its column holds `pos` at a height it shows.
    fn column_index_of(&self, pos: BlockPos) -> Option<u32> {
        let index = index_in_column(self.lot.origin, pos)?;
        self.lot.heights().contains(&pos.y).then_some(index)
    }

    /// Every cell of its column at the heights it shows, by column index, in index order.
    fn column(&self) -> impl Iterator<Item = (u32, BlockPos)> + '_ {
        let heights = self.lot.heights();
        // From 0 to 256: each fits a u32.
        let indices = heights.start as u32 * LAYER..heights.end as u32 * LAYER;
        indices.map(|index| (index, pos_in_column(self.lot.origin, index)))
    }

    /// What it holds at `pos` of its column: the owner's block (a garden plant's with its data
    /// word), else the base under the floor and air over it.
    fn content_at(&self, pos: BlockPos) -> Shown {
        let index = self.index_of(pos);
        let stored = index.and_then(|index| self.voxels.get(&index));
        let tending = || self.garden.get(&index?)?.tending.as_ref();
        match stored {
            Some(&block) => match tending() {
                Some(tending) => Shown::Plant(block, tending.word()),
                None => match index.and_then(|index| self.words.get(&index)) {
                    Some(&word) => {
                        let facing = if self.lot_words { self.lot.facing } else { 0 };
                        Shown::Worded(block, turned(word, facing))
                    }
                    None => Shown::Block(block),
                },
            },
            None if pos.y < self.lot.floor => Shown::Base(self.ground),
            None => Shown::Block(Block::Air),
        }
    }

    /// What it shows at `pos`, if its column holds `pos`, this lot shows it and its layer is shown.
    pub(crate) fn shown(&self, pos: BlockPos) -> Option<Shown> {
        let index = self.column_index_of(pos)?;
        let visible = self.lot.step_of(pos.y) < self.steps_shown() && !self.hidden.contains(&index);
        visible.then(|| self.content_at(pos))
    }

    /// Records an owner's edit, the block unturned as the world shows it. Returns false (and
    /// changes nothing) for a permit that is not for this cornerstone.
    pub(crate) fn set(
        &mut self,
        permit: &BlockPermit,
        block: Block,
        blocks: &BlockCatalog,
    ) -> bool {
        if permit.target() != EditTarget::Cornerstone(self.owner) {
            return false;
        }
        let Some(index) = self.index_of(permit.pos()) else {
            return false;
        };
        self.frame_words(blocks);
        self.voxels.insert(index, block);
        self.keep_word(index, block, None, blocks);
        // An edit ends a planted cell and may let a waiting sprout grow (crate::garden).
        self.garden.remove(&index);
        self.upkeep.remove(&index);
        self.garden_due = i64::MIN;
        if let Some(index) = self.column_index_of(permit.pos()) {
            self.hidden.remove(&index);
        }
        self.unsaved = true;
        true
    }

    /// Sets the data word of the solid cell the owner stored at `pos` to `word`, as the world shows
    /// it, or back to its material's with `None` (`crate::instance`'s cell words). Returns false
    /// (and changes nothing) where it stores no solid block.
    pub(crate) fn set_word(
        &mut self,
        pos: BlockPos,
        word: Option<u32>,
        blocks: &BlockCatalog,
    ) -> bool {
        let Some(index) = self.index_of(pos) else {
            return false;
        };
        let stored = self.voxels.get(&index).copied();
        let Some(block) = stored.filter(|block| !block.is_air()) else {
            return false;
        };
        self.frame_words(blocks);
        self.keep_word(index, block, word, blocks);
        self.unsaved = true;
        true
    }

    /// Keeps in the lot's frame the word `word` the world shows `block` with at `index`, its
    /// material's own where that is `None`: a plot facing another way turns that one too. Air has
    /// none.
    fn keep_word(&mut self, index: u32, block: Block, word: Option<u32>, blocks: &BlockCatalog) {
        let word = word.or_else(|| own_word(blocks, block));
        match word.map(|word| turned(word, inverse(self.lot.facing))) {
            Some(word) => _ = self.words.insert(index, word),
            None => _ = self.words.remove(&index),
        }
    }

    /// Turns the words of an older save into the lot's frame, as this plot shows them. A block it
    /// kept without one, as every block of the oldest saves, gets its material's own, or it would
    /// not turn with the others. What grows in the garden is no turned block.
    fn frame_words(&mut self, blocks: &BlockCatalog) {
        if std::mem::replace(&mut self.lot_words, true) {
            return;
        }
        let back = inverse(self.lot.facing);
        for word in self.words.values_mut() {
            *word = turned(*word, back);
        }
        for (index, &block) in &self.voxels {
            if !self.garden.contains_key(index)
                && let Some(own) = own_word(blocks, block)
            {
                self.words.entry(*index).or_insert(turned(own, back));
            }
        }
    }

    /// Every cell of its column this lot shows, by column index, with what it holds there, in
    /// index order.
    fn cells(&self) -> impl Iterator<Item = (u32, BlockPos, Shown)> + '_ {
        let shown = self
            .column()
            .filter(|(index, _)| !self.hidden.contains(index));
        shown.map(|(index, pos)| (index, pos, self.content_at(pos)))
    }

    /// Every cell of its column shown in the world and what it shows there, in index order.
    pub(crate) fn shown_cells(&self) -> impl Iterator<Item = (BlockPos, Shown)> + '_ {
        let steps = self.steps_shown();
        self.cells()
            .filter(move |&(_, pos, _)| self.lot.step_of(pos.y) < steps)
            .map(|(_, pos, shown)| (pos, shown))
    }

    /// The blocks the owner stored, where they stand in the world ([`crate::flow`]'s lot wake).
    pub(crate) fn stored(&self) -> impl Iterator<Item = (BlockPos, Block)> + '_ {
        let cell = |index| self.lot.world_of(local_of_index(index, LOT_DIMS)?);
        (self.voxels.iter()).filter_map(move |(&index, &block)| Some((cell(index)?, block)))
    }

    /// The cells layer step `step` writes, and their blocks.
    pub(crate) fn step_cells(&self, step: u32) -> impl Iterator<Item = (BlockPos, Block)> + '_ {
        // From 0 to 256: each fits a u32.
        let layers = self.lot.step_heights(step).map(|y| y as u32);
        let indices = layers.flat_map(|y| self.writes.range(y * LAYER..(y + 1) * LAYER));
        indices.map(|&index| {
            let pos = pos_in_column(self.lot.origin, index);
            (pos, self.content_at(pos).block())
        })
    }

    /// What its claim's reply sends next, if that is due by `now` on `timing`.
    pub(crate) fn due(&self, timing: &Cornerstones, now: Instant) -> Option<Due> {
        let (at, due) = self.next(timing)?;
        (at <= now).then_some(due)
    }

    /// When its next reply falls due, and which it is; `None` once its every chunk is lit.
    pub(crate) fn next(&self, timing: &Cornerstones) -> Option<(Instant, Due)> {
        let step_at = |step: u32| self.claimed + timing.layer_step * step;
        let next = match self.stage {
            Stage::Building { sent, steps } if sent < steps => (step_at(sent), Due::Step(sent)),
            Stage::Building { steps, .. } => {
                let ready = step_at(steps).max(self.claimed + timing.ready_after);
                (ready, Due::Ready(ready))
            }
            Stage::Ready { at, lit } if lit < LIT_CHUNKS => {
                (at + timing.light_step * (lit + 1), Due::Lit(lit))
            }
            Stage::Ready { .. } => return None,
        };
        Some(next)
    }

    /// When its garden is next due to grow, Unix ms: `i64::MIN` at the next sweep, `i64::MAX`
    /// for never ([`PlacedCornerstone::tend`]).
    pub(crate) fn garden_due(&self) -> i64 {
        self.garden_due
    }

    /// Records that `due` went out.
    pub(crate) fn advance(&mut self, due: Due) {
        self.stage = match (self.stage, due) {
            (Stage::Building { sent, steps }, Due::Step(_)) => Stage::Building {
                sent: sent + 1,
                steps,
            },
            (_, Due::Ready(at)) => Stage::Ready { at, lit: 0 },
            (Stage::Ready { at, lit }, Due::Lit(_)) => Stage::Ready { at, lit: lit + 1 },
            (stage, _) => stage,
        };
        if matches!(due, Due::Ready(_)) {
            self.writes.clear();
        }
    }

    /// Its save: the voxel blob in the lot's frame, the fixtures and the planted cells
    /// ([`crate::garden`]) as the fixtures column, into its slot and over this claim's own revision
    /// once it has one.
    pub(crate) fn saving(&self, blocks: &BlockCatalog) -> Result<Saving, BlobError> {
        let kept = self
            .fixtures
            .iter()
            .filter(|(id, _)| !self.live.contains(id));
        let fixtures = kept.map(|(_, fixture)| json!(fixture));
        let elements: Vec<Value> = fixtures
            .chain(self.garden.values().map(GardenEntry::element))
            .collect();
        let encode = if self.lot_words {
            voxels::encode_lot
        } else {
            voxels::encode_with_words
        };
        Ok(Saving {
            slot: self.slot,
            over: self.revision.filter(|_| self.own_revision),
            blob: encode(LOT_DIMS, &self.voxels, &self.words, blocks)?,
            fixtures: (!elements.is_empty()).then_some(Value::Array(elements)),
        })
    }

    /// Whether it is due a save at `now`: unsaved since a flush first saw it `delay` ago.
    pub(crate) fn save_due(&mut self, delay: Duration, now: Instant) -> bool {
        if !self.unsaved {
            return false;
        }
        let seen = *self.unsaved_seen.get_or_insert(now);
        now.saturating_duration_since(seen) >= delay
    }

    /// Records a successful save as `revision`, this claim's own from now on.
    pub(crate) fn mark_saved(&mut self, revision: u32) {
        self.revision = Some(revision);
        self.own_revision = true;
        self.unsaved = false;
        self.unsaved_seen = None;
    }
}

/// Fits decoded content into a box of `size`: content saved with another size keeps the
/// positions that still fit (relative to the minimum corner). Returns the voxels, their data
/// words and how many voxels were left out.
pub(crate) fn fit(
    content: VoxelSet,
    size: [u32; 3],
) -> (BTreeMap<u32, Block>, BTreeMap<u32, u32>, usize) {
    if content.dims == size {
        return (content.voxels, content.words, 0);
    }
    let fitted = |index| {
        let local = local_of_index(index, content.dims)?;
        (0..3)
            .all(|axis| local[axis] < size[axis])
            .then(|| linear_index(local, size))
    };
    let mut voxels = BTreeMap::new();
    let mut dropped = 0;
    for (&index, &block) in &content.voxels {
        match fitted(index) {
            Some(at) => _ = voxels.insert(at, block),
            None => dropped += 1,
        }
    }
    let words = (content.words.iter())
        .filter_map(|(&index, &word)| Some((fitted(index)?, word)))
        .collect();
    (voxels, words, dropped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::BlockId;

    #[test]
    fn fit_keeps_what_still_fits() {
        let content = VoxelSet {
            dims: [4, 4, 4],
            voxels: BTreeMap::from([
                (linear_index([0, 0, 0], [4, 4, 4]), Block::Air),
                (
                    linear_index([1, 2, 1], [4, 4, 4]),
                    Block::Palette(BlockId(1)),
                ),
                (
                    linear_index([3, 0, 0], [4, 4, 4]),
                    Block::Palette(BlockId(2)),
                ),
            ]),
            words: BTreeMap::from([
                (linear_index([1, 2, 1], [4, 4, 4]), 7),
                (linear_index([3, 0, 0], [4, 4, 4]), 9),
            ]),
            lot_words: false,
            unresolved: 0,
        };
        let (same, _, dropped) = fit(content.clone(), [4, 4, 4]);
        assert_eq!((same.len(), dropped), (3, 0));
        let (smaller, words, dropped) = fit(content, [2, 3, 2]);
        assert_eq!(dropped, 1);
        assert_eq!(
            words,
            BTreeMap::from([(linear_index([1, 2, 1], [2, 3, 2]), 7)])
        );
        assert_eq!(
            smaller,
            BTreeMap::from([
                (linear_index([0, 0, 0], [2, 3, 2]), Block::Air),
                (
                    linear_index([1, 2, 1], [2, 3, 2]),
                    Block::Palette(BlockId(1))
                ),
            ])
        );
    }
}
