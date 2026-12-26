//! A box moving over a world's blocks as the client's motion step moves one: swept against the
//! blocks one axis at a time, climbing a step of a block and stepping down one (the client's
//! character motion).

use std::collections::HashMap;
use std::sync::Arc;

use libretrv_content::kiwi::Cell;

use crate::block::{Block, BlockCatalog};
use crate::block_kinds::{self, CellClass};
use crate::columns::{
    COLUMN_EDGE, ColumnClasses, ColumnTerrain, PROTECTED_CELL_BIT, block_cell, column_origin,
};
use crate::cornerstone::Plots;
use crate::edits::EditLayer;
use crate::events::EntityId;
use crate::flow::{Entry, Layer, Liquids};
use crate::geom::BlockPos;
use crate::guard::{self, EditCause, PLACE_DAMAGE_TYPE};
use crate::terrain::TerrainGenerator;
use crate::traps::Transient;
use crate::void_rescue::KillPlane;
use crate::wear::BlockTool;
use crate::worlds::Realm;

/// How high a step a box climbs as it moves into it, in blocks: the client lifts the box by
/// 1.00001, moves it on and sets it down on what it finds (`FUN_1408d8420`).
pub const STEP_UP: f32 = 1.000_01;

/// How far a box that moves off an edge is set down instead of falling, in blocks
/// (`FUN_1408d82b0`).
pub const STEP_DOWN: f32 = 1.01;

/// The client climbs only a move whose slope is below 30 degrees (`FUN_1408d8420`): tan 30 degrees.
pub const STEP_SLOPE: f32 = 0.577_350_3;

/// The least blocked move the client climbs for, in blocks (`FUN_1408d8420`'s 1e-6 squared).
pub const STEP_REST: f32 = 0.001;

/// The fastest fall, in blocks per second (`FUN_140775ce0`'s default, -30; seen as the
/// fastest players' `SetVelocity`, 16 times exactly).
pub const FALL_LIMIT: f32 = -30.0;

/// A player's gravity, in blocks per second squared: the transform's field 3, which the client's
/// motion step pulls the player down with (`FUN_1408d7930`, `FUN_1408fb860`). It is -29 in every
/// player entity of the captures and in the official relay's falls (s10 section 5). The client's
/// default, -10, would make players fall at a third of that speed.
pub const PLAYER_GRAVITY: f32 = -29.0;

/// A little play at a block's face, in blocks; a box resting on a face does not count the
/// cell beyond it as one it is in.
const SKIN: f32 = 1e-4;

/// What a box moves through: the blocks of a world.
pub trait Terrain {
    /// Whether the block in `cell` stops a box, as the client's collision decides
    /// ([`block_kinds::collides`]).
    fn solid(&self, cell: [i32; 3]) -> bool;

    /// Whether nothing is under it: what stands at its lowest cells fell out of the world.
    fn bottomless(&self) -> bool {
        false
    }
}

/// A box's least and greatest corners.
pub type Aabb = ([f32; 3], [f32; 3]);

/// A player's collision box, its width, height and depth in blocks, standing on its position:
/// component 0x2A field 0, the box the client's movement sweeps against the blocks
/// (`FUN_1408fb7b0`, `FUN_1405f28e0`).
pub const PLAYER_BOUNDS: [f32; 3] = [0.43, 1.1, 0.43];

/// The box of `bounds` (width, height, depth) standing on `feet`, as the client puts a body's box
/// on its position (`FUN_1405f28e0`, the bounds of component 0x2A).
#[must_use]
pub fn body_box(feet: [f32; 3], bounds: [f32; 3]) -> Aabb {
    let [width, height, depth] = bounds;
    (
        [feet[0] - width / 2.0, feet[1], feet[2] - depth / 2.0],
        [
            feet[0] + width / 2.0,
            feet[1] + height,
            feet[2] + depth / 2.0,
        ],
    )
}

/// The cells from `low` to `high` on one axis.
fn span(low: f32, high: f32) -> std::ops::RangeInclusive<i32> {
    ((low + SKIN).floor() as i32)..=((high - SKIN).floor() as i32)
}

/// Whether any cell the box covers is solid.
#[must_use]
pub fn overlaps((low, high): Aabb, terrain: &impl Terrain) -> bool {
    span(low[0], high[0]).any(|x| {
        span(low[1], high[1]).any(|y| span(low[2], high[2]).any(|z| terrain.solid([x, y, z])))
    })
}

/// How far the box moves along `axis` by `delta` before a block stops it, and whether one did.
/// Only the cells the box moves into count, so a box that touches a block's face slides along it.
#[must_use]
pub fn sweep((low, high): Aabb, axis: usize, delta: f32, terrain: &impl Terrain) -> (f32, bool) {
    if delta == 0.0 {
        return (0.0, false);
    }
    let (a, b) = match axis {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    };
    let stops = |at: i32| {
        span(low[a], high[a]).any(|i| {
            span(low[b], high[b]).any(|j| {
                let mut cell = [0; 3];
                cell[axis] = at;
                cell[a] = i;
                cell[b] = j;
                terrain.solid(cell)
            })
        })
    };
    if delta > 0.0 {
        let first = (high[axis] - SKIN).floor() as i32 + 1;
        let last = (high[axis] + delta - SKIN).floor() as i32;
        for at in first..=last {
            if stops(at) {
                return ((at as f32 - high[axis]).clamp(0.0, delta), true);
            }
        }
    } else {
        let first = (low[axis] + SKIN).floor() as i32 - 1;
        let last = (low[axis] + delta + SKIN).floor() as i32;
        for at in (last..=first).rev() {
            if stops(at) {
                return (((at + 1) as f32 - low[axis]).clamp(delta, 0.0), true);
            }
        }
    }
    (delta, false)
}

/// The longest step [`sweep_line`] tests a box at, in blocks.
const LINE_STEP: f32 = 0.25;

/// How often [`sweep_line`] halves the step it found a block in (1/4096 of a step).
const LINE_HALVINGS: u32 = 12;

/// How far the box moves along `delta` before a block stops it, and whether one did. It is tested
/// at steps of at most a quarter block, then between the last free one and the first blocked one,
/// as a blink's move (`FUN_140885d60`). That one sweeps its holder's box shrunk to 0.99 about its
/// centre. Here the shrink is the caller's. A box that starts in a block does not move.
#[must_use]
pub fn sweep_line((low, high): Aabb, delta: [f32; 3], terrain: &impl Terrain) -> ([f32; 3], bool) {
    let blocked_at = |t: f32| {
        let at = |corner: [f32; 3]| [0, 1, 2].map(|k| corner[k] + delta[k] * t);
        overlaps((at(low), at(high)), terrain)
    };
    let length = delta.iter().map(|k| k * k).sum::<f32>().sqrt();
    if !length.is_finite() || length == 0.0 {
        return ([0.0; 3], false);
    }
    if blocked_at(0.0) {
        return ([0.0; 3], true);
    }
    let steps = (length / LINE_STEP).ceil().max(1.0) as u32;
    let Some(blocked) = (1..=steps).find(|&step| blocked_at(step as f32 / steps as f32)) else {
        return (delta, false);
    };
    let (mut free, mut stopped) = (
        (blocked - 1) as f32 / steps as f32,
        blocked as f32 / steps as f32,
    );
    for _ in 0..LINE_HALVINGS {
        let half = (free + stopped) / 2.0;
        if blocked_at(half) {
            stopped = half;
        } else {
            free = half;
        }
    }
    (delta.map(|k| k * free), true)
}

/// What a blink shrinks its holder's box by about its centre before its sweep
/// (`FUN_140885d60`).
const BLINK_SHRINK: f32 = 0.99;

/// A blink's move no longer than this, in blocks, keeps its holder where it was
/// (`FUN_140885d60`).
const BLINK_REST: f32 = 0.001;

/// Where a blink of `delta` takes a body `bounds` wide and tall standing on `feet`: its box, shrunk
/// to [`BLINK_SHRINK`] about its centre, swept along `delta` to the first block ([`sweep_line`]), a
/// move under [`BLINK_REST`] keeping `feet` (`FUN_140885d60`).
#[must_use]
pub(crate) fn blink_stop(
    feet: [f32; 3],
    bounds: [f32; 3],
    delta: [f32; 3],
    terrain: &impl Terrain,
) -> [f32; 3] {
    let lift = bounds[1] * (1.0 - BLINK_SHRINK) / 2.0;
    let shrunk = body_box(
        [feet[0], feet[1] + lift, feet[2]],
        bounds.map(|side| side * BLINK_SHRINK),
    );
    let (moved, _) = sweep_line(shrunk, delta, terrain);
    let length = moved.iter().map(|axis| axis * axis).sum::<f32>().sqrt();
    if length <= BLINK_REST {
        feet
    } else {
        [0, 1, 2].map(|axis| feet[axis] + moved[axis])
    }
}

/// Where a box of `bounds` stopped at `at` by a block ends up when it climbs onto it. It moves on
/// by `rest` on the ground plane, as the client climbs (`FUN_1408d8420`). It is lifted by
/// [`STEP_UP`] where nothing is above it, moved on without touching a block, and set down on one.
/// `None` when it cannot.
#[must_use]
pub fn climb(
    at: [f32; 3],
    rest: [f32; 2],
    bounds: [f32; 3],
    terrain: &impl Terrain,
) -> Option<[f32; 3]> {
    let mut up = [at[0], at[1] + STEP_UP, at[2]];
    if overlaps(body_box(up, bounds), terrain) {
        return None;
    }
    let (along_x, hit_x) = sweep(body_box(up, bounds), 0, rest[0], terrain);
    up[0] += along_x;
    let (along_z, hit_z) = sweep(body_box(up, bounds), 2, rest[1], terrain);
    up[2] += along_z;
    if hit_x || hit_z {
        return None;
    }
    let (down, found) = sweep(body_box(up, bounds), 1, -STEP_UP, terrain);
    found.then_some([up[0], up[1] + down, up[2]])
}

/// The blocks of an instance as its players are shown them ([`crate::Instance::blocks`]), borrowed
/// from its block fields alone (`Blocks::new`), so that its sim changes beside them
/// (`crate::instance::Sim`).
#[derive(Clone, Copy)]
pub struct Blocks<'a> {
    bounds: &'a libretrv_store::Aabb,
    generator: &'a dyn TerrainGenerator,
    edits: &'a EditLayer,
    plots: &'a Plots,
    transient: &'a Transient,
    /// The cells players' objects hold (crate::objects), over every other.
    anchors: &'a HashMap<BlockPos, Cell>,
    /// The flowed cells ([`crate::flow`]), and the liquids they are of.
    layer: &'a Layer,
    liquids: &'a Liquids,
    catalog: &'a BlockCatalog,
    /// Whether the open variant of the map columns is in force (the protection switch is off): the
    /// variant [`Terrain::solid`] collides with, while [`Blocks::cell_at`] is told its own.
    open: bool,
}

impl<'a> Blocks<'a> {
    /// The blocks of the world within `bounds` that `generator` makes. These change by
    /// `placed`, its edits, the cornerstones on its plots, the cells the server changed and the
    /// flowed cells of `liquids`. The cells its players' objects hold, `anchors`, go over them.
    /// Their cells come from `catalog`, the open variant when `open`.
    pub(crate) fn new(
        bounds: &'a libretrv_store::Aabb,
        generator: &'a dyn TerrainGenerator,
        placed: (&'a EditLayer, &'a Plots, &'a Transient, &'a Layer),
        anchors: &'a HashMap<BlockPos, Cell>,
        (catalog, liquids): (&'a BlockCatalog, &'a Liquids),
        open: bool,
    ) -> Self {
        let (edits, plots, transient, layer) = placed;
        Self {
            bounds,
            generator,
            edits,
            plots,
            transient,
            anchors,
            layer,
            liquids,
            catalog,
            open,
        }
    }

    /// The block visible at `pos` ([`crate::Instance::block_at`]): air where the server made it so.
    pub(crate) fn block_at(&self, pos: BlockPos) -> Block {
        if !pos.is_in(self.bounds) {
            return Block::Air;
        }
        if let Some(block) = self.plots.block_at(pos) {
            return block;
        }
        if self.edits.get(pos).is_none() && self.transient.get(pos).is_some_and(|c| !c.is_solid()) {
            return Block::Air;
        }
        self.world_block_at(pos)
    }

    /// The world's own block at `pos`: its persisted edit, else the generated terrain.
    pub(crate) fn world_block_at(&self, pos: BlockPos) -> Block {
        self.edits
            .get(pos)
            .unwrap_or_else(|| self.generator.block_at(pos))
    }

    /// Whether the block visible at `pos` is the generated terrain's
    /// ([`crate::Instance::is_generated`]).
    pub(crate) fn is_generated(&self, pos: BlockPos) -> bool {
        self.edits.get(pos).is_none() && self.plots.block_at(pos).is_none()
    }

    /// The cell the client is shown at `pos`, the open variant when `open`, whichever variant
    /// these blocks hold in force ([`crate::Instance::cell_at`]): a flowed cell where it shows
    /// over the world's own ([`Liquids::shows_over`]).
    pub(crate) fn cell_at(&self, pos: BlockPos, open: bool) -> Option<Cell> {
        let base = self.base_cell(pos, open);
        match (self.layer.get(pos), base) {
            (Some(entry), Some(base)) if self.liquids.shows_over(&entry, base) => Some(entry.cell),
            _ => base,
        }
    }

    /// The flowed cell shown at `pos` in the variant in force ([`Blocks::cell_at`]).
    pub(crate) fn flowed_at(&self, pos: BlockPos) -> Option<Entry> {
        let entry = self.layer.get(pos)?;
        let base = self.base_cell(pos, self.open)?;
        self.liquids.shows_over(&entry, base).then_some(entry)
    }

    /// The world's own cell at `pos` under its flowed cells, in the open variant when `open`: a
    /// placed object's where one stands, lit as what it covers, else [`Blocks::ground_cell`]. The
    /// official server's station cells in the open hold the air's light.
    pub(crate) fn base_cell(&self, pos: BlockPos, open: bool) -> Option<Cell> {
        let ground = self.ground_cell(pos, open);
        let Some(&cell) = self.anchors.get(&pos) else {
            return ground;
        };
        let light = ground.map_or(cell.light, |ground| ground.light);
        Some(Cell { light, ..cell })
    }

    /// The cell at `pos` under a placed object: a standing cornerstone's in its column, else the
    /// world's.
    fn ground_cell(&self, pos: BlockPos, open: bool) -> Option<Cell> {
        if let Some(shown) = self.plots.shown_at(pos) {
            return shown.cell(self.catalog);
        }
        // No cornerstone shows it: the server's change, else the generated terrain's, but for an
        // edit.
        let edited = self.edits.get(pos).is_some();
        if !edited && let Some(cell) = self.transient.get(pos) {
            return Some(cell);
        }
        if !edited
            && let Some(cell) = self
                .generator
                .columns()
                .and_then(|terrain| terrain.shown_cell(pos, open))
        {
            return Some(cell);
        }
        let cell = block_cell(self.catalog, self.block_at(pos))?;
        // An edit's own data word (a turned or pressed block, crate::instance's cell words).
        Some(
            match self.edits.word(pos).filter(|_| pos.is_in(self.bounds)) {
                Some(data) => Cell { data, ..cell },
                None => cell,
            },
        )
    }

    /// The cell the client is shown at `pos` in the variant in force ([`Blocks::cell_at`]).
    pub(crate) fn shown_cell(&self, pos: BlockPos) -> Option<Cell> {
        self.cell_at(pos, self.open)
    }

    /// Whether something but the generated terrain may hold the cell at `pos`: a player's object, a
    /// cornerstone, an edit, a server change or a flowed cell.
    fn laid_over(&self, pos: BlockPos) -> bool {
        self.anchors.contains_key(&pos)
            || self.plots.shown_at(pos).is_some()
            || self.edits.get(pos).is_some()
            || self.transient.get(pos).is_some()
            || self.layer.get(pos).is_some()
    }

    /// Whether the cell shown at `pos` ([`Blocks::cell_at`]) is surely of none of `kinds`, told for
    /// less than the cell takes ([`ColumnTerrain::lacks`]).
    pub(crate) fn lacks(&self, pos: BlockPos, kinds: &[u16]) -> bool {
        let terrain = self.generator.columns();
        !self.laid_over(pos) && terrain.is_some_and(|terrain| terrain.lacks(pos, kinds))
    }

    /// The class of the cell shown at `pos` in the variant in force ([`crate::Instance::cell_at`],
    /// [`CellClass`]), read from the terrain's classes ([`ColumnTerrain::class_at`]) where no
    /// cornerstone, edit or server change holds the cell, so an edit counts at once.
    pub fn class_at(&self, pos: BlockPos) -> CellClass {
        if !self.laid_over(pos)
            && let Some(class) = self
                .generator
                .columns()
                .and_then(|terrain| terrain.class_at(pos))
        {
            return class;
        }
        self.shown_cell(pos)
            .map_or(CellClass::Free, |cell| CellClass::of(cell.kind))
    }

    /// A reader of [`Blocks::class_at`] for many reads, a walk's. It holds the classes of the
    /// columns it last read, and whether a cornerstone, a server change or an edit stands in
    /// each. So a read in the same columns asks only the kept classes, and the edits where some
    /// stand.
    #[must_use]
    pub fn class_reader(&self) -> ClassReader<'_, 'a> {
        ClassReader {
            blocks: self,
            columns: [const { None }; 4],
        }
    }

    /// The hardness of the block at `pos` when it is one a player's bullet meets. That is one
    /// the client is shown, in the variant in force, of a kind whose type holds the bullets'
    /// flag ([`block_kinds::stops_bullets`]). `None` for any other, and outside the world's
    /// bounds (`crate::ability_entities`).
    pub(crate) fn bullet_block(&self, pos: BlockPos) -> Option<u32> {
        if !pos.is_in(self.bounds) {
            return None;
        }
        let cell = self.cell_at(pos, self.open)?;
        block_kinds::stops_bullets(cell.kind)
            .then(|| block_kinds::hardness(cell.kind, block_kinds::variant(cell.data)))
    }

    /// The hardness of the block at `pos` when it is a liquid ([`block_kinds::liquid`]), which a
    /// projectile with 0xAE f21 meets too (`crate::ability_entities`); `None` for any other.
    pub(crate) fn liquid_block(&self, pos: BlockPos) -> Option<u32> {
        if !pos.is_in(self.bounds) {
            return None;
        }
        let cell = self.cell_at(pos, self.open)?;
        block_kinds::liquid(cell.kind)
            .then(|| block_kinds::hardness(cell.kind, block_kinds::variant(cell.data)))
    }

    /// The maximum health of the block at `pos` when the client's gates let a hit of `tool` by
    /// `hitter` damage it, else `None`. The gates are the tool's power, [`PROTECTED_CELL_BIT`]
    /// and the column's policy ([`guard::plot_allows`]). In a delve it is scaled by its block
    /// tier, as the client scales it.
    pub(crate) fn tool_max_health(
        &self,
        pos: BlockPos,
        hitter: EntityId,
        tool: BlockTool,
    ) -> Option<u32> {
        let cell = self.cell_at(pos, self.open)?;
        let variant = block_kinds::variant(cell.data);
        let hard = block_kinds::hardness(cell.kind, variant) > tool.power;
        if !cell.is_solid() || hard || cell.data & PROTECTED_CELL_BIT != 0 {
            return None;
        }
        let allowed = match self.plots.at(pos) {
            Some(plot) => {
                let cause = EditCause::Damage(tool.damage_type);
                guard::plot_allows(plot, |c| c.entity() == hitter, pos, cause)
            }
            None => {
                let owner = self
                    .generator
                    .columns()
                    .and_then(ColumnTerrain::set)
                    .and_then(|set| set.column(column_origin(pos.x, pos.z)))
                    .filter(|column| column.applies_owner())
                    .map_or(0, |column| column.owner().unwrap_or(0));
                let skips = tool.damage_type == PLACE_DAMAGE_TYPE;
                skips || self.open || owner == 0 || owner == hitter.0
            }
        };
        let base = block_kinds::max_health(cell.kind, variant);
        // A delve's block tier scales dirt, ore and path (crate::delves::ground).
        let delve = (self.generator.columns())
            .and_then(ColumnTerrain::set)
            .and_then(|set| set.beyond().delve());
        allowed.then(|| delve.map_or(base, |ground| ground.max_health(cell.kind, base)))
    }
}

impl Terrain for Blocks<'_> {
    /// Solid below the world's floor, and wherever the cell the players are shown, in the variant
    /// the world's protection switch puts in force, is one the client collides with.
    fn solid(&self, [x, y, z]: [i32; 3]) -> bool {
        y < 0
            || self
                .cell_at(BlockPos::new(x, y, z), self.open)
                .is_some_and(|cell| block_kinds::collides(cell.kind))
    }

    /// A world whose players die below its kill plane.
    fn bottomless(&self) -> bool {
        let ground = (self.generator.columns())
            .and_then(ColumnTerrain::set)
            .and_then(|set| set.adventure_ground());
        ground.is_some_and(|ground| match ground.recipe().realm {
            Realm::Adventure2(key) => KillPlane::of_file(key.file()).is_some(),
            _ => false,
        })
    }
}

/// The blocks a world's map columns are made of, whatever was built, broken or flowed since: for
/// bodies moved off the world's own thread ([`crate::Instance::made_blocks`]).
#[derive(Clone)]
pub struct MadeBlocks(pub(crate) ColumnTerrain);

impl Terrain for MadeBlocks {
    fn solid(&self, [x, y, z]: [i32; 3]) -> bool {
        y < 0 || (self.0.class_at(BlockPos::new(x, y, z))).is_some_and(CellClass::collides)
    }
}

/// [`Blocks::class_reader`]'s reader.
pub struct ClassReader<'b, 'a> {
    blocks: &'b Blocks<'a>,
    /// The columns last read, each where the last bits of its place say, so that a walk over the
    /// corner of four keeps them all.
    columns: [Option<ReadColumn>; 4],
}

/// A column a [`ClassReader`] read.
struct ReadColumn {
    origin: [i32; 2],
    /// Its kept classes, `None` where none are or a cornerstone or a server change stands in it.
    classes: Option<Arc<ColumnClasses>>,
    /// Whether an edit may stand in it.
    edited: bool,
}

impl ReadColumn {
    /// The kept class of the cell at `pos`, which it holds; `None` where `blocks` say it.
    fn class_at(&self, blocks: &Blocks<'_>, pos: BlockPos) -> Option<CellClass> {
        let classes = self.classes.as_ref()?;
        if self.edited && blocks.edits.get(pos).is_some() {
            return None;
        }
        classes.at(self.origin, pos)
    }
}

impl ClassReader<'_, '_> {
    /// The column of the block column `x`, `z`, read now where it is not held.
    fn column(&mut self, x: i32, z: i32) -> &ReadColumn {
        let origin = column_origin(x, z);
        let blocks = self.blocks;
        let slot = origin.map(|v| (v / COLUMN_EDGE) as usize & 1);
        let held = &mut self.columns[slot[0] * 2 + slot[1]];
        if held.as_ref().is_some_and(|held| held.origin != origin) {
            *held = None;
        }
        held.get_or_insert_with(|| {
            let plot = blocks.plots.at(BlockPos::new(x, 0, z));
            let layered = plot.is_some_and(|plot| plot.cornerstone.is_some())
                || blocks.transient.in_column(origin).next().is_some()
                || blocks.layer.holds_column(origin);
            // Read even where it is layered: a walk's first read of a column keeps its classes.
            let classes = (blocks.generator.columns()).and_then(|terrain| terrain.classes(origin));
            ReadColumn {
                origin,
                classes: classes.filter(|_| !layered),
                edited: blocks.edits.near_column(origin),
            }
        })
    }

    /// The class [`Blocks::class_at`] gives at `pos`.
    pub fn class_at(&mut self, pos: BlockPos) -> CellClass {
        let blocks = self.blocks;
        let kept = self.column(pos.x, pos.z).class_at(blocks, pos);
        kept.unwrap_or_else(|| blocks.class_at(pos))
    }
}

impl crate::walks::WalkCells for ClassReader<'_, '_> {
    /// A cell outside the world's bounds, whose columns the client is never sent, is the exe's
    /// unsent cell.
    fn walk_solid(&mut self, [x, y, z]: [i32; 3]) -> Option<bool> {
        let pos = BlockPos::new(x, y, z);
        pos.is_in(self.blocks.bounds)
            .then(|| self.class_at(pos).walk_solid())
    }

    fn collides(&mut self, [x, y, z]: [i32; 3]) -> Option<bool> {
        let pos = BlockPos::new(x, y, z);
        pos.is_in(self.blocks.bounds)
            .then(|| self.class_at(pos).collides())
    }

    /// The column is looked up once for all of them.
    fn free_cells(&mut self, [x, y, z]: [i32; 3], count: i32) -> u128 {
        let blocks = self.blocks;
        let (min, max) = (blocks.bounds.min(), blocks.bounds.max());
        if !(min[0]..=max[0]).contains(&x) || !(min[2]..=max[2]).contains(&z) {
            return 0;
        }
        let column = self.column(x, z);
        let inside = |y: i32| (min[1]..=max[1]).contains(&y);
        if let Some(classes) = column.classes.as_deref().filter(|_| !column.edited)
            && inside(y)
            && inside(y + count - 1)
            && let [Ok(dx), Ok(y), Ok(dz)] =
                [x - column.origin[0], y, z - column.origin[1]].map(usize::try_from)
            && let Some(free) = classes.free_cells(dx, y, dz, count as usize)
        {
            return free;
        }
        let class = |y: i32| {
            let pos = BlockPos::new(x, y, z);
            let kept = column.class_at(blocks, pos);
            kept.unwrap_or_else(|| blocks.class_at(pos))
        };
        let free = |&k: &i32| inside(y + k) && !class(y + k).walk_solid();
        (0..count).filter(free).fold(0, |bits, k| bits | 1 << k)
    }

    /// The shown cell's kind is read only where the column's kept classes do not give its cell or
    /// say it holds none that refuses.
    fn refuses_walk(&mut self, [x, y, z]: [i32; 3]) -> bool {
        let (blocks, pos) = (self.blocks, BlockPos::new(x, y, z));
        let column = self.column(x, z);
        let kept = blocks.edits.get(pos).is_none()
            && (column.classes.as_ref()).is_some_and(|classes| !classes.refuses_walk());
        !kept && (blocks.shown_cell(pos)).is_some_and(|cell| block_kinds::refuses_walk(cell.kind))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Solid below `floor`, and in `walls`.
    struct Ground {
        floor: i32,
        walls: Vec<[i32; 3]>,
    }

    impl Terrain for Ground {
        fn solid(&self, cell: [i32; 3]) -> bool {
            cell[1] < self.floor || self.walls.contains(&cell)
        }
    }

    const BOUNDS: [f32; 3] = [0.5, 1.5, 0.5];

    #[test]
    fn box_falls_and_slides() {
        let ground = Ground {
            floor: 10,
            walls: vec![[3, 10, 0]],
        };
        let (fall, hit) = sweep(body_box([0.5, 12.0, 0.5], BOUNDS), 1, -5.0, &ground);
        assert!(hit);
        assert!((fall + 2.0).abs() < 1e-5);
        // Moving +x into the wall stops at its face; moving +z beside it does not.
        let (along, hit) = sweep(body_box([2.0, 10.0, 0.5], BOUNDS), 0, 1.0, &ground);
        assert!(hit);
        assert!((along - 0.75).abs() < 1e-5);
        let (along, hit) = sweep(body_box([2.0, 10.0, 1.5], BOUNDS), 0, 1.0, &ground);
        assert!(!hit);
        assert!((along - 1.0).abs() < 1e-6);
    }

    #[test]
    fn box_climbs_one_block_step() {
        let step = Ground {
            floor: 10,
            walls: vec![[3, 10, 0]],
        };
        let onto = climb([2.74, 10.0, 0.5], [0.5, 0.0], BOUNDS, &step).unwrap();
        assert!((onto[1] - 11.0).abs() < 1e-4, "{onto:?}");
        let wall = Ground {
            floor: 10,
            walls: vec![[3, 10, 0], [3, 11, 0]],
        };
        assert_eq!(climb([2.74, 10.0, 0.5], [0.5, 0.0], BOUNDS, &wall), None);
    }
}
