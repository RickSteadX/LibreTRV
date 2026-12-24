//! Generates the Sky Realm's ground: air of light 15 over the void, with no bedrock, sea, cave or
//! floor; floating islands and the big island's slab ([`land`]); and the arrival island at the
//! spawn.

mod carve;
mod decor;
pub mod fields;
pub(super) mod islands;
mod isles_highlands;
mod isles_radiant;
mod isles_undead;
pub mod land;
mod shafts;
mod slabs;
pub mod water;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use libretrv_content::dungeon::Kit;
use libretrv_content::kiwi::Cell;

use super::ore::{NodeScale, OreField, OreNode};
use super::{
    DECOR_GRID, DECOR_MARGIN, Decorations, LOT_BASE, LOT_DEPTH, PLANT_BODY, Placed as Grown, Plant,
    decorations, ore_cell, turned,
};
use crate::columns::{
    AIR_CELL, COLUMN_EDGE, ColumnData, FNV_START, NO_ITEM_CELL_BIT, PROTECTED_CELL_BIT, SKY_LIGHT,
    ShellTemplate, column_origin, fnv,
};
use crate::dungeons::{KitClass, Layout, PieceSource, Placed, PlacedDungeon, turn};
use crate::error::WorldError;
use crate::objects::ObjectSpec;
use crate::worldgen::{TintField, mix};
use land::Land;

/// The sky ground's version, in its profile id (`sky/5`): a change to what it makes bumps it.
pub const SKY_VERSION: u32 = 5;

/// The air current (the exe's block 159, "Air Current"): what [`lift`] fills above a source.
pub const AIR_CURRENT: u16 = 159;

/// The air current's source (the exe's block 158, the install's
/// `gameplay/air_current_source_up`, `_down` and `_horizontal`, flags 0, 1 and 2): its value its
/// strength, the cells of air current it makes.
pub const UPDRAFT_SOURCE: u16 = 158;

/// The bits of a source's data word that say which way it blows (its flags in wire bits 24
/// to 26): 0 up, the only way [`lift`] follows.
const SOURCE_WAY: u32 = 7 << 24;

/// A cell's quarter turn, wire bits 27 and 28.
const TURN_BITS: u32 = 3 << 27;

/// Whether `cell` is an upward source, which [`lift`] lifts air over.
#[must_use]
pub fn lifts(cell: Cell) -> bool {
    cell.kind == UPDRAFT_SOURCE && cell.data & SOURCE_WAY == 0
}

/// The arrival island's blueprint in the dungeon archive's `poi` folder, without `.blueprint`
/// (the one archive blueprint that fits the capture's arrival island).
pub const ARRIVAL_BLUEPRINT: &str = "e_g_start_adventure_radiant";

/// The blueprint in the dungeon archive's `poi` folder, without `.blueprint`, stamped over a Dark
/// Heart's lair when its quest ends ([`crate::dungeon_runs::end_marks`]; captured: the red and
/// black X of 1,120 cells built at both ends the capture holds).
pub const QUEST_MARKER_BLUEPRINT: &str = "red_x";

/// Where the arrival blueprint's own origin stands in the world (a chunk corner).
pub const ARRIVAL_ORIGIN: [i32; 3] = [64, 76, -64];

/// The arrival blueprint's quarter turns (turned 180 degrees).
pub const ARRIVAL_TURNS: u8 = 2;

/// Where the arrival's outpost record stands on the world map, from its origin (the
/// type-6 record at (63, 107, -65)).
pub const ARRIVAL_RECORD: [i32; 3] = [-1, 31, -1];

/// The stand-in island's top (the arrival island's: its grass at `y` 95 to 98).
pub const STAND_IN_TOP: i32 = 95;

/// The stand-in island's half widths along x and z (an ellipse of about the arrival island's
/// 1,627 captured block columns in its 51 * 43 box).
pub const STAND_IN_RADII: [f64; 2] = [25.5, 20.5];

/// The stand-in island's thickness at its middle and at its rim.
pub const STAND_IN_DEPTH: [f64; 2] = [16.0, 4.0];

/// A cell of the arrival island: protected and with the no-item bit, as the official island's
/// (bits 29 and 30 on all its hard stone and grass).
fn protected(cell: Cell) -> Cell {
    Cell {
        data: cell.data | NO_ITEM_CELL_BIT | PROTECTED_CELL_BIT,
        ..cell
    }
}

/// Per block column, rising: its cells' heights and what each holds.
type Columns<T> = HashMap<(i32, i32), Vec<(i32, T)>>;

/// The cells of a block column that are not air, rising.
pub type ColumnCells = Arc<[(i32, Cell)]>;

/// Whether `cell` is a stamped air current, which [`lift`] keeps and lifts air over. That
/// is kind [`AIR_CURRENT`] with the no-item bit, which a blueprint's stamp gives and no
/// run does. In the capture the shafts' seeds and the updraft house's 24 currents carry
/// it, and none of 67,923 lifted cells do.
fn stamped(cell: Cell) -> bool {
    cell.kind == AIR_CURRENT && cell.data & NO_ITEM_CELL_BIT != 0
}

/// The air currents of the block column `cells`, its cells that are not air, rising (module
/// docs). Those it held go, but the stamped ones stay. Each upward source's run and each stamped
/// current's stands anew, stopped by the first cell over it. So a column whose cells changed
/// lifts again.
pub fn lift(cells: &mut Vec<(i32, Cell)>) {
    cells.retain(|&(_, cell)| cell.kind != AIR_CURRENT || stamped(cell));
    let mut runs = Vec::new();
    for (index, &(y, cell)) in cells.iter().enumerate() {
        if !lifts(cell) && !stamped(cell) {
            continue;
        }
        // The strength runs a few hundred at most: the conversion is exact.
        let strength = (cell.data & 0xFF_FFFF).min(256) as i32;
        let above = cells.get(index + 1).map_or(256, |&(at, _)| at);
        let top = above.min(256).min(y + 1 + strength);
        runs.extend((y + 1..top).map(|at| {
            // Below the strength: the conversion is exact.
            let value = (strength - (at - y)) as u32;
            let current = Cell {
                kind: AIR_CURRENT,
                data: value | cell.data & TURN_BITS,
                light: SKY_LIGHT,
            };
            (at, current)
        }));
    }
    if !runs.is_empty() {
        cells.extend(runs);
        cells.sort_unstable_by_key(|(y, _)| *y);
    }
}

/// The Sky Realm's ground.
#[derive(Debug, Clone)]
pub struct SkyGround {
    /// Its natural ground.
    land: Arc<Land>,
    ore: OreField,
    /// Its cornerstone lots' floors, by their map columns' origins.
    lots: HashMap<[i32; 2], i32>,
    /// The arrival island's cells that are not air, by block column, rising; air cells a stamp
    /// carved are left out.
    cells: Columns<Cell>,
    /// The block entities its cells carry, by block column, rising.
    records: Columns<Vec<u8>>,
    /// The arrival island stamped from the archive, if it is.
    arrival: Option<Arc<PlacedDungeon>>,
    /// The decorations it draws from, how far the farthest-reaching of its biomes' reaches from
    /// its origin, and those placed so far by grid square.
    decorations: Arc<Decorations>,
    reach: i32,
    grown: GrownMemo,
    /// The objects the arrival places.
    objects: Vec<ObjectSpec>,
    /// The spawn's block column.
    spawn: [i32; 2],
    /// The block a player arriving stands on, in the spawn's column.
    spawn_floor: i32,
    /// A digest of the arrival island's cells, for the profile id.
    digest: u64,
    /// The block columns read lately.
    read: ColumnMemo,
}

/// A block column made: its cells that are not air, rising; the block entities they carry, but
/// for its plant's and its air currents'; and the plant on it with its height.
#[derive(Debug, Clone, Default)]
pub(super) struct Made {
    pub(super) cells: ColumnCells,
    pub(super) records: Arc<[(i32, Vec<u8>)]>,
    pub(super) plant: Option<(i32, &'static Plant)>,
}

impl Made {
    /// The column with `built`'s cells in place of its own at their heights, `None` air. The
    /// block entities `records` take the place of its own there, and its air currents are lifted
    /// anew. It is the column of a structure that takes the place of whatever it meets.
    pub(super) fn built(&self, built: &[(i32, Option<Cell>)], records: &[(i32, Vec<u8>)]) -> Self {
        let taken = |y: &i32| built.binary_search_by_key(y, |(at, _)| *at).is_ok();
        let mut cells: Vec<(i32, Cell)> = (self.cells.iter())
            .filter(|(y, _)| !taken(y))
            .copied()
            .collect();
        let new = built.iter().filter_map(|&(y, cell)| Some((y, cell?)));
        cells.extend(new.filter(|(y, _)| (0..256).contains(y)));
        cells.sort_unstable_by_key(|(y, _)| *y);
        lift(&mut cells);
        let mut kept: Vec<(i32, Vec<u8>)> = (self.records.iter())
            .filter(|(y, _)| !taken(y))
            .cloned()
            .collect();
        kept.extend(records.iter().cloned());
        kept.sort_by_key(|(y, _)| *y);
        Self {
            cells: cells.into(),
            records: kept.into(),
            plant: self.plant.filter(|(y, _)| !taken(y)),
        }
    }

    /// The highest `y` holding a block, its plant, its water and its air currents aside, -1 for
    /// none.
    pub(super) fn top_solid(&self) -> i32 {
        let plant = self.plant.map(|(y, _)| y);
        let block = |cell: Cell| {
            cell.kind != AIR_CURRENT
                && cell.kind != super::WATER_KIND
                && cell.kind != water::FLOWING_WATER
        };
        (self.cells.iter().rev())
            .find(|&&(y, cell)| Some(y) != plant && block(cell))
            .map_or(-1, |(y, _)| *y)
    }

    /// The cell at `y`: its own, else air.
    pub(super) fn cell(&self, y: i32) -> Cell {
        (self.cells)
            .binary_search_by_key(&y, |(at, _)| *at)
            .map_or(AIR_CELL, |at| self.cells[at].1)
    }
}

/// The block columns [`SkyGround::column_cells`] made lately, in two generations.
#[derive(Debug, Default)]
struct ColumnMemo(Mutex<[HashMap<(i32, i32), Made>; 2]>);

/// The block columns of each of [`ColumnMemo`]'s generations: some dozens of map columns'
/// worth around the players and the mobs.
const COLUMN_MEMO: usize = 16_384;

impl Clone for ColumnMemo {
    fn clone(&self) -> Self {
        Self::default()
    }
}

/// The decorations placed so far, by grid square ([`SkyGround::grown`]).
#[derive(Default)]
struct GrownMemo(Mutex<HashMap<(i32, i32), Option<Grown>>>);

/// The grid squares [`GrownMemo`] keeps before it starts anew: some hundred map columns'
/// worth.
const GROWN_MEMO: usize = 16_384;

impl Clone for GrownMemo {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl std::fmt::Debug for GrownMemo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("GrownMemo")
    }
}

impl SkyGround {
    /// The ground of `land` and `ore` with the stand-in island ([`stand_in`]) of `surface` over
    /// `stone`, the spawn's block column `spawn`.
    #[must_use]
    pub fn new(land: Land, ore: OreField, surface: Cell, stone: Cell, spawn: [i32; 2]) -> Self {
        let mut ground = Self::bare(land, ore, spawn);
        for (x, z, depth) in stand_in() {
            let cells = (STAND_IN_TOP - depth + 1..=STAND_IN_TOP)
                .map(|y| {
                    let cell = if y == STAND_IN_TOP { surface } else { stone };
                    (y, protected(cell))
                })
                .collect();
            ground.put(x, z, cells);
        }
        ground.finish();
        ground
    }

    /// The ground of `land` and `ore` with no island at the spawn's block column `spawn`: the
    /// Skylands', whose starts stand on their own ground.
    #[must_use]
    pub fn bare(land: Land, ore: OreField, spawn: [i32; 2]) -> Self {
        Self {
            land: Arc::new(land),
            ore,
            lots: HashMap::new(),
            cells: HashMap::new(),
            records: HashMap::new(),
            arrival: None,
            decorations: Arc::new(Decorations::none()),
            reach: 0,
            grown: GrownMemo::default(),
            objects: Vec::new(),
            spawn,
            spawn_floor: 0,
            digest: FNV_START,
            read: ColumnMemo::default(),
        }
    }

    /// The ground with its arrival island stamped from `kit`, the archive's [`ARRIVAL_BLUEPRINT`]
    /// read as a one-piece kit, its cells from `source`, in place of the stand-in.
    pub fn with_arrival(self, kit: Arc<Kit>, source: &dyn PieceSource) -> Result<Self, WorldError> {
        let shape = &kit
            .pieces
            .first()
            .ok_or_else(|| WorldError::InvalidContent("the arrival kit has no piece".into()))?
            .shape;
        // The root's plug at its place: the blueprint's origin at ARRIVAL_ORIGIN.
        let plug = turn(shape.plug.pos, ARRIVAL_TURNS);
        let at = |axis: usize| ARRIVAL_ORIGIN[axis] + plug[axis];
        let layout = Layout {
            placed: vec![Placed {
                piece: 0,
                turns: ARRIVAL_TURNS,
                offset: plug.map(|v| -v),
            }],
            queries: 0,
        };
        let dungeon =
            PlacedDungeon::new(kit, layout, [at(0), at(1), at(2)]).with_class(KitClass::Outpost);
        let stamped = dungeon.cells(source, true)?;
        let ([x0, z0], [x1, z1]) = dungeon.extent();
        let mut ground = Self {
            cells: HashMap::new(),
            records: HashMap::new(),
            read: ColumnMemo::default(),
            ..self
        };
        for x in x0..=x1 {
            for z in z0..=z1 {
                let solid = stamped.column(x, z).iter().filter_map(|&(y, cell)| {
                    cell.filter(|cell| cell.kind != 0)
                        .map(|cell| (y, protected(cell)))
                });
                ground.put(x, z, solid.collect());
                let records = stamped.records(x, z);
                if !records.is_empty() {
                    ground.records.insert((x, z), records.to_vec());
                }
            }
        }
        ground.objects = dungeon.objects(source)?;
        ground.arrival = Some(Arc::new(dungeon));
        ground.finish();
        Ok(ground)
    }

    /// The ground with its ore nodes at `scale`.
    #[must_use]
    pub fn with_ore_scale(self, scale: NodeScale) -> Self {
        Self {
            ore: self.ore.rescaled(scale),
            read: ColumnMemo::default(),
            ..self
        }
    }

    /// The ground with cornerstone lots on the map columns of `lots`, each origin with its plot's
    /// floor: [`LOT_DEPTH`] cells of [`LOT_BASE`] under the floor and air over it.
    #[must_use]
    pub fn with_lots(self, lots: HashMap<[i32; 2], i32>) -> Self {
        Self {
            lots,
            read: ColumnMemo::default(),
            grown: GrownMemo::default(),
            ..self
        }
    }

    /// The ground with `decorations` standing on it: those its biomes' growth
    /// names; a name `decorations` lacks does not grow.
    #[must_use]
    pub fn with_decorations(self, decorations: Arc<Decorations>, reach: i32) -> Self {
        Self {
            decorations,
            reach,
            read: ColumnMemo::default(),
            grown: GrownMemo::default(),
            ..self
        }
    }

    /// The decoration of the grid square `(gx, gz)`, if one stands there.
    fn grown(&self, gx: i32, gz: i32) -> Option<Grown> {
        let lock = || self.grown.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(found) = lock().get(&(gx, gz)) {
            return found.clone();
        }
        let placed = self.grow(gx, gz);
        let mut memo = lock();
        if memo.len() >= GROWN_MEMO {
            memo.clear();
        }
        memo.insert((gx, gz), placed.clone());
        placed
    }

    /// [`SkyGround::grown`], worked out.
    fn grow(&self, gx: i32, gz: i32) -> Option<Grown> {
        let square = mix(self.land.seed() ^ mix(0xDEC0 ^ mix((gx as u64) ^ mix(gz as u64))));
        let draw = |salt: u64| mix(square ^ salt);
        let span = (DECOR_GRID - 2 * DECOR_MARGIN) as u64;
        // Within the square: the conversions are exact.
        let x = gx * DECOR_GRID + DECOR_MARGIN + (draw(1) % span) as i32;
        let z = gz * DECOR_GRID + DECOR_MARGIN + (draw(2) % span) as i32;
        let growth = &self.land.biome_at(x, z)?.row().growth;
        let kinds: Vec<(&Arc<super::Decoration>, u32)> = (growth.kinds.iter())
            .filter_map(|(name, weight)| Some((self.decorations.get(name)?, *weight)))
            .collect();
        let total: u64 = kinds.iter().map(|&(_, weight)| u64::from(weight)).sum();
        let chance = growth.density * f64::from(DECOR_GRID * DECOR_GRID) / 10_000.0;
        // The top 53 bits as a fraction, exact in an f64.
        let roll = (draw(3) >> 11) as f64 / (1u64 << 53) as f64;
        if total == 0 || roll >= chance {
            return None;
        }
        let mut pick = draw(4) % total;
        let mut chosen = kinds[0].0;
        for &(decoration, weight) in &kinds {
            if pick < u64::from(weight) {
                chosen = decoration;
                break;
            }
            pick -= u64::from(weight);
        }
        let (top, true) = self.land.natural_top(x, z)? else {
            return None;
        };
        // Two bits: the conversion is exact.
        let turns = (draw(5) & 3) as u8;
        let base: Vec<(i32, i32)> = (chosen.base().iter())
            .map(|&(bx, bz)| turned(bx, bz, turns))
            .chain([(0, 0)])
            .collect();
        let zone = self.land.zone_at(x, z);
        for (ox, oz) in base {
            let (bx, bz) = (x + ox, z + oz);
            let ground = self.land.natural_top(bx, bz).map_or(-1, |(y, _)| y);
            let in_lot = self.lots.contains_key(&column_origin(bx, bz));
            if ground < top - 1 || in_lot || self.land.zone_at(bx, bz) != zone {
                return None;
            }
        }
        // Open sky over all of it: no island's ground over a column it fills.
        let covered = (chosen.footprint())
            .map(|(fx, fz)| turned(fx, fz, turns))
            .any(|(ox, oz)| {
                self.land
                    .natural_top(x + ox, z + oz)
                    .is_some_and(|(y, _)| y > top + 1)
            });
        if covered {
            return None;
        }
        Some(Grown {
            origin: [x, top + 1, z],
            turns,
            decoration: Arc::clone(chosen),
            floor: true,
        })
    }

    /// The decorations whose footprints reach the box from `low` to `high` (block columns, both
    /// inclusive), in grid order.
    fn grown_in(&self, low: [i32; 2], high: [i32; 2]) -> Vec<Grown> {
        if self.decorations.is_empty() {
            return Vec::new();
        }
        let reach = self.reach + DECOR_GRID;
        let square = |v: i32| v.div_euclid(DECOR_GRID);
        let mut found = Vec::new();
        for gx in square(low[0].saturating_sub(reach))..=square(high[0].saturating_add(reach)) {
            for gz in square(low[1].saturating_sub(reach))..=square(high[1].saturating_add(reach)) {
                let Some(placed) = self.grown(gx, gz) else {
                    continue;
                };
                let ([x0, z0], [x1, z1]) = placed.bounds();
                if x1 >= low[0] && x0 <= high[0] && z1 >= low[1] && z0 <= high[1] {
                    found.push(placed);
                }
            }
        }
        found
    }

    /// The decorations whose footprints reach the block column `(x, z)`, in grid order.
    fn grown_at(&self, x: i32, z: i32) -> Vec<Grown> {
        self.grown_in([x, z], [x, z])
    }

    /// The decorations whose footprints reach the box from `low` to `high` (block columns, both
    /// inclusive), in grid order.
    #[must_use]
    pub fn decorations_in(&self, low: [i32; 2], high: [i32; 2]) -> Vec<super::PlacedDecoration> {
        (self.grown_in(low, high).into_iter())
            .map(|placed| super::PlacedDecoration {
                name: placed.decoration.name().to_owned(),
                origin: placed.origin,
                turns: placed.turns,
            })
            .collect()
    }

    /// The ore nodes whose cells may lie in the box from `low` to `high` (block columns, both
    /// inclusive).
    #[must_use]
    pub fn ore_nodes_near(&self, low: [i32; 2], high: [i32; 2]) -> Vec<Arc<OreNode>> {
        self.ore.nodes_near(&*self.land, low, high)
    }

    /// The top of the natural ground at the block column `(x, z)`, before its ore, plants and
    /// lots; -1 for none.
    #[must_use]
    pub fn land_top(&self, x: i32, z: i32) -> i32 {
        self.land.column(x, z).last().map_or(-1, |&(y, _)| y)
    }

    /// Keeps `cells`, rising, as the block column `(x, z)`'s, unless there are none.
    fn put(&mut self, x: i32, z: i32, mut cells: Vec<(i32, Cell)>) {
        cells.retain(|(y, _)| (0..256).contains(y));
        cells.sort_unstable_by_key(|(y, _)| *y);
        if !cells.is_empty() {
            self.cells.insert((x, z), cells);
        }
    }

    /// Works out the spawn's floor and the digest once the arrival's cells stand.
    fn finish(&mut self) {
        // The highest block of the spawn's column that carries no block entity: the arrival's
        // beam marker stands high above its ground.
        let [sx, sz] = self.spawn;
        let records = self.records.get(&(sx, sz)).map_or(&[][..], Vec::as_slice);
        let marked = |y: i32| records.iter().any(|(at, _)| *at == y);
        self.spawn_floor = (self.cells.get(&(sx, sz)).into_iter().flatten())
            .rev()
            .map(|(y, _)| *y)
            .find(|&y| !marked(y))
            .unwrap_or(STAND_IN_TOP);
        let mut columns: Vec<_> = self.cells.iter().collect();
        columns.sort_unstable_by_key(|(at, _)| **at);
        let mut digest = FNV_START;
        for ((x, z), cells) in columns {
            for &(y, cell) in cells {
                for word in [*x, y, *z, i32::from(cell.kind), cell.data.cast_signed()] {
                    fnv(&mut digest, &word.to_le_bytes());
                }
            }
        }
        self.digest = digest;
    }

    /// The cells of the block column `(x, z)` that are not air, rising: the arrival island's
    /// where it has one, the natural ground's elsewhere, with its ore, its plant, its
    /// decorations, its lot and its air currents.
    #[must_use]
    pub fn column_cells(&self, x: i32, z: i32) -> ColumnCells {
        self.made(x, z).cells
    }

    /// The block column `(x, z)`, made or read from the memo.
    pub(super) fn made(&self, x: i32, z: i32) -> Made {
        let lock = || self.read.0.lock().unwrap_or_else(PoisonError::into_inner);
        {
            let memo = lock();
            if let Some(made) = memo[0].get(&(x, z)).or_else(|| memo[1].get(&(x, z))) {
                return made.clone();
            }
        }
        let made = self.make(x, z);
        let mut memo = lock();
        if memo[0].len() >= COLUMN_MEMO {
            memo[1] = std::mem::take(&mut memo[0]);
        }
        memo[0].insert((x, z), made.clone());
        made
    }

    /// The block column `(x, z)` worked out ([`SkyGround::column_cells`]): its natural cells and
    /// ore, its plant, its decorations, its lot, then its arrival island's cells.
    fn make(&self, x: i32, z: i32) -> Made {
        let mut cells = self.natural(x, z);
        let mut plant = self.plant_on(&mut cells, x, z);
        self.decorate(&mut cells, &mut plant, x, z);
        self.lot(&mut cells, &mut plant, x, z);
        if let Some(arrival) = self.cells.get(&(x, z)) {
            cells.retain(|(y, _)| arrival.binary_search_by_key(y, |(at, _)| *at).is_err());
            cells.extend(arrival.iter().copied());
            cells.sort_unstable_by_key(|(y, _)| *y);
            plant = plant.filter(|(y, _)| arrival.binary_search_by_key(y, |(at, _)| *at).is_err());
        }
        cells.retain(|(y, _)| (0..256).contains(y));
        lift(&mut cells);
        let records = self.records.get(&(x, z)).cloned().unwrap_or_default();
        Made {
            cells: cells.into(),
            records: records.into(),
            plant,
        }
    }

    /// The natural cells of the block column `(x, z)` that are not air, rising, with its ore over
    /// them, each node's rising; a cell of a node that does not hang only on a block.
    pub(super) fn natural(&self, x: i32, z: i32) -> Vec<(i32, Cell)> {
        let mut cells = self.land.column(x, z);
        let put = |cells: &mut Vec<(i32, Cell)>, y: i32, cell: Cell| match cells
            .binary_search_by_key(&y, |(at, _)| *at)
        {
            Ok(at) => cells[at].1 = cell,
            Err(at) => cells.insert(at, (y, cell)),
        };
        for node in self.ore.nodes_near(&*self.land, [x, z], [x, z]) {
            for (y, value) in node.column(x, z) {
                let held = |y: i32| cells.binary_search_by_key(&y, |(at, _)| *at).is_ok();
                if (0..256).contains(&y) && (node.hang || held(y) || held(y - 1)) {
                    put(&mut cells, y, ore_cell(value));
                }
            }
        }
        cells
    }

    /// The plant drawn on the grass top of the block column `(x, z)` whose cells are `cells`, put
    /// over it: the plant with its height, if one grows.
    pub(super) fn plant_on(
        &self,
        cells: &mut Vec<(i32, Cell)>,
        x: i32,
        z: i32,
    ) -> Option<(i32, &'static Plant)> {
        let (Some(&(top, cell)), Some(biome)) = (cells.last(), self.land.biome_at(x, z)) else {
            return None;
        };
        if cell != biome.row().ground.surface || top + 1 >= 256 {
            return None;
        }
        let draw = mix(self.land.seed() ^ mix(0x9_1A47 ^ mix((x as u64) ^ mix(z as u64))));
        let (cell, row) = decorations::plant_of(&biome.row().plants, draw)?;
        cells.push((top + 1, cell));
        Some((top + 1, row))
    }

    /// The decorations' cells in the air of the block column `(x, z)` whose cells are `cells`, the
    /// first one's where two meet, its plant's place taken.
    pub(super) fn decorate(
        &self,
        cells: &mut Vec<(i32, Cell)>,
        plant: &mut Option<(i32, &'static Plant)>,
        x: i32,
        z: i32,
    ) {
        for placed in self.grown_at(x, z) {
            for (y, cell) in placed.column(x, z) {
                let at = cells.binary_search_by_key(&y, |(at, _)| *at);
                match at {
                    Err(at) if (0..256).contains(&y) => cells.insert(at, (y, cell)),
                    Ok(at) if plant.is_some_and(|(top, _)| top == y) => {
                        cells[at] = (y, cell);
                        *plant = None;
                    }
                    _ => {}
                }
            }
        }
    }

    /// The lot of the block column `(x, z)` whose cells are `cells`, where one lies: its base
    /// under its floor, air over it, no plant.
    pub(super) fn lot(
        &self,
        cells: &mut Vec<(i32, Cell)>,
        plant: &mut Option<(i32, &'static Plant)>,
        x: i32,
        z: i32,
    ) {
        if let Some(&floor) = self.lots.get(&column_origin(x, z)) {
            cells.retain(|&(y, _)| y < floor - LOT_DEPTH);
            cells.extend((floor - LOT_DEPTH..floor).map(|y| (y, LOT_BASE)));
            *plant = None;
        }
    }

    /// The cell at `(x, y, z)`: its column's, else air.
    #[must_use]
    pub fn cell(&self, x: i32, y: i32, z: i32) -> Cell {
        self.made(x, z).cell(y)
    }

    /// The highest `y` holding a block at the block column `(x, z)`, its plant and its air
    /// currents aside, -1 for none.
    #[must_use]
    pub fn top_solid(&self, x: i32, z: i32) -> i32 {
        self.made(x, z).top_solid()
    }

    /// Its natural ground.
    #[must_use]
    pub fn land(&self) -> &Land {
        &self.land
    }

    /// The block a player arriving stands on, in the spawn's column.
    #[must_use]
    pub fn spawn_floor(&self) -> i32 {
        self.spawn_floor
    }

    /// The arrival island stamped from the archive, if it is.
    #[must_use]
    pub fn arrival_island(&self) -> Option<&Arc<PlacedDungeon>> {
        self.arrival.as_ref()
    }

    /// Where the arrival's map record stands ([`ARRIVAL_RECORD`]).
    #[must_use]
    pub fn arrival_record(&self) -> [i32; 3] {
        std::array::from_fn(|axis| ARRIVAL_ORIGIN[axis] + ARRIVAL_RECORD[axis])
    }

    /// The objects the arrival places: its stations.
    #[must_use]
    pub fn objects(&self) -> &[ObjectSpec] {
        &self.objects
    }

    /// The ground's part of the profile id: its version, the world's seed and recipe, a digest of
    /// the natural ground's numbers and one of the arrival island's cells (its lots and ore
    /// scale the adventure ground's, [`super::AdventureGround::profile`]).
    #[must_use]
    pub fn profile(&self, seed: u32, recipe: u32) -> String {
        let island = if self.arrival.is_some() {
            "arrival"
        } else if self.cells.is_empty() {
            "bare"
        } else {
            "stand-in"
        };
        format!(
            "sky/{SKY_VERSION} seed={seed} recipe={recipe} land={:016x} {island}={:016x}",
            self.land.digest(),
            self.digest
        )
    }

    /// The column at `origin`, its chunks' fixed parts from `template`, with `tint`.
    pub fn column(
        &self,
        origin: [i32; 2],
        template: &ShellTemplate,
        tint: &TintField,
    ) -> Result<ColumnData, WorldError> {
        column_of(origin, template, tint, |x, z| self.made(x, z))
    }
}

/// The column at `origin`, its chunks' fixed parts from `template`, with `tint`, its block columns
/// as `made` gives them: their cells, and the block entities their cells, their plants and their
/// air currents carry.
pub(super) fn column_of(
    origin: [i32; 2],
    template: &ShellTemplate,
    tint: &TintField,
    made: impl Fn(i32, i32) -> Made,
) -> Result<ColumnData, WorldError> {
    let edge = COLUMN_EDGE as usize;
    // Within a map column: the conversions are exact.
    let made: Vec<Made> = (0..edge * edge)
        .map(|at| {
            made(
                origin[0] + (at / edge) as i32,
                origin[1] + (at % edge) as i32,
            )
        })
        .collect();
    let held = || made.iter().flat_map(|made| made.cells.iter());
    let highest = held().map(|&(y, _)| y).max().unwrap_or(0).clamp(0, 255);
    // Every cell up to the highest at its place: most are air, and a read finds it at once.
    let mut cells = vec![AIR_CELL; edge * edge * (highest as usize + 1)];
    for (at, made) in made.iter().enumerate() {
        for &(y, cell) in made.cells.iter().filter(|(y, _)| (0..=highest).contains(y)) {
            cells[y as usize * edge * edge + at] = cell;
        }
    }
    let mut column =
        ColumnData::generated_below(origin, template, Some(tint), highest, |x, y, z| {
            let at = y * edge * edge + x * edge + z;
            cells.get(at).copied().unwrap_or(AIR_CELL)
        })?;
    let mut carried = Vec::new();
    for x in 0..edge {
        for z in 0..edge {
            let made = &made[x * edge + z];
            for (y, body) in made.records.iter() {
                if (0..256).contains(y) {
                    carried.push(((x, z, *y), body.clone()));
                }
            }
            if let Some((y, plant)) = made.plant {
                carried.push(((x, z, y), plant.body()));
            }
            let currents = made
                .cells
                .iter()
                .filter(|(_, cell)| cell.kind == AIR_CURRENT);
            carried.extend(currents.map(|&(y, _)| ((x, z, y), PLANT_BODY.to_vec())));
        }
    }
    column.set_block_entities(carried)?;
    Ok(column)
}

/// The stand-in island's block columns and their depths: an ellipse of [`STAND_IN_RADII`]
/// about the arrival's origin, a bowl from [`STAND_IN_DEPTH`]'s middle to its rim.
#[must_use]
pub fn stand_in() -> Vec<(i32, i32, i32)> {
    let [cx, _, cz] = ARRIVAL_ORIGIN;
    let [rx, rz] = STAND_IN_RADII;
    let [middle, rim] = STAND_IN_DEPTH;
    let mut columns = Vec::new();
    // Within the radii: the conversions are exact.
    let (ax, az) = (rx.ceil() as i32, rz.ceil() as i32);
    for x in cx - ax..=cx + ax {
        for z in cz - az..=cz + az {
            let dx = (f64::from(x - cx) + 0.5) / rx;
            let dz = (f64::from(z - cz) + 0.5) / rz;
            let r2 = dx * dx + dz * dz;
            if r2 <= 1.0 {
                let depth = (rim + (middle - rim) * (1.0 - r2)).round() as i32;
                columns.push((x, z, depth));
            }
        }
    }
    columns
}
