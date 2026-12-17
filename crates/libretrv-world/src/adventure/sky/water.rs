//! The Sky Realm's water (docs/worldgen.md section 11): at generation the still water of its water
//! rocks and lairs pours as the run-time flow pours a liquid ([`crate::flow`]'s rules, settled at
//! once), so its ponds and falls stand in the columns as the official world sends them.
//!
//! - **Springs.** Each still water cell (kind 19) a decoration or a lair leaves standing in the
//!   ground is a spring, but a share of them (tuning.yaml's `sky_water.pool_share`) that is a
//!   fishing pool instead: the pool item's cell with its body. OBSERVED: 6 pools (kind 179) among
//!   6,335 still cells, each in a rock's water beside still water; their bodies masked, so which
//!   pool is ours.
//! - **The pour** of one rock's or lair's springs: a cell over open air pours down, the cells under
//!   it falling ([`FALLING`]) to the first block, or out of the world under `y` 0; a cell that rests
//!   feeds each open cell beside it one level below its own feed (a spring 9, a falling cell 8, a
//!   flowing cell its level), down to the liquid's lowest level (1, water's reach of 8 in
//!   data/liquids.yaml); each cell takes its highest feed. OBSERVED: 1,022 of the 1,022 cells under
//!   a still cell over air falling, a cell deep onto the ground beside the rocks; the flowing cells
//!   on the ground of levels 1 to 7 in like numbers (3,599 to 2,818); 97 % of the flowing cells in
//!   pours fed by still water. Ours: no still cell forms between two still sides as the run-time
//!   flow forms one, and two pours do not meet: where they cross, the higher form stands.
//! - **Bounds** (tuning.yaml's `sky_water`): a pour lays cells within `reach` of the box of its
//!   rock's or lair's springs, and `cells_most` at most.
//! - The water fills air and air currents only, and the currents lift anew over it
//!   ([`super::lift`]).
//! - **The Skylands** pour by the same rule over their own block columns through their kits, their
//!   springs their own decorations' (`super::islands`); after the pour, where their layer services
//!   run, the land worlds' fishing pools stand in its still water's surface (the pools' hook,
//!   `AdventureGround::sky_surface`).

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use libretrv_content::kiwi::Cell;

use super::{AIR_CURRENT, Made, SkyGround};
use crate::adventure::shapes::LiquidKind;
use crate::adventure::{AdventureGround, WATER_KIND, WATER_LIGHT};
use crate::block::BlockCatalog;
use crate::columns::{COLUMN_EDGE, FNV_START, column_origin, fnv, material_cell};
use crate::data::Data;
use crate::worldgen::mix;

/// Flowing water's kind (FACT, data/liquids.yaml's water row).
pub const FLOWING_WATER: u16 = 65;

/// A falling cell's data word: level 8 with the falling bit (FACT, [`crate::flow`]; OBSERVED on
/// 76,755 of the capture's flowing cells).
pub const FALLING: u32 = 0x18;

/// The feed of a spring, a still cell (as [`crate::flow`]'s).
const SPRING_FEED: u8 = 9;

/// The feed of a falling cell.
const FALLING_FEED: u8 = 8;

/// The pours and the map columns' water kept before each memo starts anew (ours).
const MEMO: usize = 4_096;

/// How the Sky Realm's water pours (module docs).
#[derive(Debug, Clone)]
pub struct WaterRule {
    /// How far from its springs' box a pour lays cells.
    pub reach: i32,
    /// The cells one pour lays at most.
    pub cells_most: usize,
    /// The share of the springs that are a fishing pool instead.
    pub pool_share: f64,
    /// The lowest flowing level.
    pub lowest: u8,
    /// How far a resting cell looks for a drop to flow toward.
    pub seek: i32,
    /// The pool's cell and its body; none lays no pool.
    pub pool: Option<(Cell, Arc<[u8]>)>,
}

impl WaterRule {
    /// The rule of `data`'s tuning (`sky_water`) and water's row, its pool the item `blocks` names
    /// so; a name the catalog lacks lays no pool.
    #[must_use]
    pub fn of(data: &Data, blocks: &BlockCatalog) -> Self {
        let tuning = &data.tuning().sky_water;
        let pool = blocks.item_block(&tuning.pool).and_then(|id| {
            let cell = material_cell(blocks.material(id)?)?;
            Some((cell, Arc::clone(blocks.body(id)?)))
        });
        Self {
            reach: tuning.reach,
            cells_most: tuning.cells_most,
            pool_share: tuning.pool_share,
            lowest: data.liquids().lowest_level(WATER_KIND).unwrap_or(1),
            seek: tuning.seek,
            pool,
        }
    }

    /// A digest of the rule, for the ground's profile id.
    #[must_use]
    pub fn digest(&self) -> u64 {
        let mut digest = FNV_START;
        fnv(&mut digest, &self.reach.to_le_bytes());
        fnv(&mut digest, &(self.cells_most as u64).to_le_bytes());
        fnv(&mut digest, &self.pool_share.to_bits().to_le_bytes());
        fnv(&mut digest, &[self.lowest]);
        fnv(&mut digest, &self.seek.to_le_bytes());
        if let Some((cell, body)) = &self.pool {
            fnv(&mut digest, &cell.kind.to_le_bytes());
            fnv(&mut digest, &cell.data.to_le_bytes());
            fnv(&mut digest, body);
        }
        digest
    }
}

/// A poured cell's form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    /// Flowing at a level, 1 to 8.
    Flowing(u8),
    /// Fed from above.
    Falling,
}

impl Form {
    /// What it feeds the cell beside it.
    fn feed(self) -> u8 {
        match self {
            Self::Falling => FALLING_FEED,
            Self::Flowing(level) => level,
        }
    }

    /// Its cell.
    fn cell(self) -> Cell {
        let data = match self {
            Self::Falling => FALLING,
            Self::Flowing(level) => u32::from(level),
        };
        Cell {
            kind: FLOWING_WATER,
            data,
            light: WATER_LIGHT,
        }
    }
}

/// The rank of a poured cell's form, the higher standing where two pours cross.
fn rank(cell: Cell) -> u32 {
    if cell.data & 0x10 != 0 {
        9
    } else {
        cell.data & 0xF
    }
}

/// The four cells beside `at`.
fn sides([x, y, z]: [i32; 3]) -> [[i32; 3]; 4] {
    [[x + 1, y, z], [x - 1, y, z], [x, y, z + 1], [x, y, z - 1]]
}

/// How many steps from the open cell `from`, at most `seek`, the nearest drop lies, over open
/// cells resting on a block and not back through `back`: 0 when `from` itself has open air under
/// it. `None` for none within `seek`.
fn drop_within(
    from: [i32; 3],
    back: [i32; 3],
    seek: i32,
    inside: &impl Fn([i32; 3]) -> bool,
    open: &mut impl FnMut([i32; 3]) -> bool,
) -> Option<i32> {
    let mut seen = HashSet::from([back, from]);
    let mut ring = vec![from];
    for steps in 0..=seek {
        let mut next = Vec::new();
        for at in ring {
            if open([at[0], at[1] - 1, at[2]]) {
                return Some(steps);
            }
            for side in sides(at) {
                if seen.insert(side) && inside(side) && open(side) {
                    next.push(side);
                }
            }
        }
        ring = next;
    }
    None
}

/// The cells `springs` pour (module docs) within `reach` of the box from `low` to `high`, `most`
/// at most, down to `lowest`; `air` says whether the ground's cell at a position in `0..256` is
/// open.
fn pour(
    springs: &[[i32; 3]],
    (low, high): ([i32; 2], [i32; 2]),
    rule: &WaterRule,
    mut air: impl FnMut([i32; 3]) -> bool,
) -> HashMap<[i32; 3], Form> {
    let reach = rule.reach;
    let inside = |[x, y, z]: [i32; 3]| {
        (0..256).contains(&y)
            && (low[0] - reach..=high[0] + reach).contains(&x)
            && (low[1] - reach..=high[1] + reach).contains(&z)
    };
    // Under y 0 lies the void.
    let mut open = |at: [i32; 3]| at[1] < 0 || (at[1] < 256 && air(at));
    let mut wet: HashMap<[i32; 3], Form> = HashMap::new();
    let mut queue: BinaryHeap<(u8, Reverse<[i32; 3]>)> = springs
        .iter()
        .map(|&spring| (SPRING_FEED, Reverse(spring)))
        .collect();
    while let Some((feed, Reverse(at))) = queue.pop() {
        if wet.len() >= rule.cells_most {
            break;
        }
        if wet.get(&at).is_some_and(|form| form.feed() != feed) {
            continue;
        }
        let [x, y, z] = at;
        if open([x, y - 1, z]) {
            // It pours: the cells under it fall to the first block, which the last one rests on.
            let mut fall = y - 1;
            let rests = loop {
                let cell = [x, fall, z];
                if wet.len() >= rule.cells_most || !inside(cell) {
                    break false;
                }
                if !open(cell) {
                    break fall < y - 1;
                }
                if wet.get(&cell) == Some(&Form::Falling) {
                    break false;
                }
                wet.insert(cell, Form::Falling);
                fall -= 1;
            };
            if rests {
                queue.push((FALLING_FEED, Reverse([x, fall + 1, z])));
            }
            continue;
        }
        let Some(level) = feed.checked_sub(1).filter(|&level| level >= rule.lowest) else {
            continue;
        };
        // The open sides, those nearest a drop when one lies within `seek`.
        let mut open_sides = Vec::new();
        for side in sides(at) {
            if inside(side) && open(side) {
                open_sides.push((side, drop_within(side, at, rule.seek, &inside, &mut open)));
            }
        }
        let nearest = open_sides.iter().filter_map(|&(_, steps)| steps).min();
        for (side, steps) in open_sides {
            if nearest.is_some() && steps != nearest {
                continue;
            }
            let higher = wet.get(&side).is_some_and(|form| match form {
                Form::Falling => true,
                Form::Flowing(was) => *was >= level,
            });
            if !higher {
                wet.insert(side, Form::Flowing(level));
                queue.push((level, Reverse(side)));
            }
        }
    }
    wet
}

/// One rock's or lair's pour: its cells and its fishing pools, by block column.
#[derive(Debug, Default)]
struct Poured {
    cells: HashMap<(i32, i32), Vec<(i32, Cell)>>,
    pools: HashMap<(i32, i32), Vec<i32>>,
}

/// A map column's water, by block column ([`AdventureGround::with_water`]).
#[derive(Debug, Default)]
pub(crate) struct ColumnWater {
    cells: HashMap<(i32, i32), Vec<(i32, Cell)>>,
    pools: HashMap<(i32, i32), Vec<i32>>,
}

/// The Sky Realm's water: its rule and the pours worked out lately.
#[derive(Debug)]
pub(crate) struct Water {
    rule: WaterRule,
    poured: Mutex<HashMap<[i32; 3], Arc<Poured>>>,
    columns: Mutex<HashMap<[i32; 2], Arc<ColumnWater>>>,
}

impl Water {
    /// No pour worked out yet.
    pub(crate) fn new(rule: WaterRule) -> Self {
        Self {
            rule,
            poured: Mutex::default(),
            columns: Mutex::default(),
        }
    }

    /// Its rule.
    pub(crate) fn rule(&self) -> &WaterRule {
        &self.rule
    }
}

/// Keeps `value` under `key` in `memo`, which starts anew when full.
fn keep<K: std::hash::Hash + Eq, V>(memo: &Mutex<HashMap<K, Arc<V>>>, key: K, value: &Arc<V>) {
    let mut memo = memo.lock().unwrap_or_else(PoisonError::into_inner);
    if memo.len() >= MEMO {
        memo.clear();
    }
    memo.insert(key, Arc::clone(value));
}

impl Made {
    /// The column with `water`'s cells in its air and air currents, its cells at the heights
    /// `pools` the fishing pool `pool` with its body, and its air currents lifted anew.
    pub(super) fn poured(
        &self,
        water: &[(i32, Cell)],
        pools: &[i32],
        pool: Option<&(Cell, Arc<[u8]>)>,
    ) -> Self {
        if water.is_empty() && pools.is_empty() {
            return self.clone();
        }
        let mut cells = self.cells.to_vec();
        for &(y, cell) in water {
            match cells.binary_search_by_key(&y, |(at, _)| *at) {
                Ok(at) if cells[at].1.kind == AIR_CURRENT => cells[at].1 = cell,
                Err(at) => cells.insert(at, (y, cell)),
                Ok(_) => {}
            }
        }
        let mut records = self.records.to_vec();
        if let Some((pool, body)) = pool {
            for &y in pools {
                if let Ok(at) = cells.binary_search_by_key(&y, |(at, _)| *at) {
                    cells[at].1 = *pool;
                    records.retain(|(at, _)| *at != y);
                    records.push((y, body.to_vec()));
                }
            }
            records.sort_by_key(|(y, _)| *y);
        }
        super::lift(&mut cells);
        Self {
            cells: cells.into(),
            records: records.into(),
            plant: self.plant,
        }
    }
}

impl AdventureGround {
    /// The ground with the Sky Realm's water poured by `rule` (module docs); a land world's ground
    /// is left as it is.
    #[must_use]
    pub fn with_water(mut self, rule: WaterRule) -> Self {
        if self.sky.is_some() {
            self.water = Some(Arc::new(Water::new(rule)));
            self.isles = self.isles.clone();
        }
        self
    }

    /// The Sky Realm's block column `(x, z)` with its water ([`AdventureGround::sky_dry`] without
    /// any); the Skylands' through their pour (stage 8, `super::islands`).
    pub(in crate::adventure) fn sky_wet(&self, sky: &SkyGround, x: i32, z: i32) -> Made {
        let made = self.sky_dry(sky, x, z);
        let Some(water) = &self.water else {
            return made;
        };
        let column = self.column_water(water, sky, column_origin(x, z));
        let cells = column.cells.get(&(x, z)).map_or(&[][..], Vec::as_slice);
        let pools = column.pools.get(&(x, z)).map_or(&[][..], Vec::as_slice);
        made.poured(cells, pools, water.rule.pool.as_ref())
    }

    /// The water of the map column at `origin`: every pour that reaches it, the higher form where
    /// two cross.
    fn column_water(&self, water: &Water, sky: &SkyGround, origin: [i32; 2]) -> Arc<ColumnWater> {
        let memo = || water.columns.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(found) = memo().get(&origin) {
            return Arc::clone(found);
        }
        let edge = COLUMN_EDGE - 1;
        let reach = water.rule.reach;
        let (low, high) = (
            [origin[0] - reach, origin[1] - reach],
            [origin[0] + edge + reach, origin[1] + edge + reach],
        );
        let mut found = ColumnWater::default();
        for (key, springs) in self.springs_in(sky, low, high) {
            let poured = self.poured(water, sky, key, &springs);
            for x in origin[0]..=origin[0] + edge {
                for z in origin[1]..=origin[1] + edge {
                    if let Some(cells) = poured.cells.get(&(x, z)) {
                        found.cells.entry((x, z)).or_default().extend(cells);
                    }
                    if let Some(pools) = poured.pools.get(&(x, z)) {
                        found.pools.entry((x, z)).or_default().extend(pools);
                    }
                }
            }
        }
        for cells in found.cells.values_mut() {
            // Each height once, the higher form first.
            cells.sort_by_key(|&(y, cell)| (y, Reverse(rank(cell))));
            cells.dedup_by_key(|(y, _)| *y);
        }
        let found = Arc::new(found);
        keep(&water.columns, origin, &found);
        found
    }

    /// The still water cells of each decoration and lair whose box meets the box from `low` to
    /// `high` (block columns), by its origin.
    fn springs_in(
        &self,
        sky: &SkyGround,
        low: [i32; 2],
        high: [i32; 2],
    ) -> Vec<([i32; 3], Vec<[i32; 3]>)> {
        let mut found = Vec::new();
        let grown = if self.islands() {
            self.decor_in(sky, low, high)
        } else {
            sky.grown_in(low, high)
        };
        for placed in grown {
            let ([x0, z0], [x1, z1]) = placed.bounds();
            let mut springs = Vec::new();
            for x in x0..=x1 {
                for z in z0..=z1 {
                    let still = placed
                        .column(x, z)
                        .filter(|(_, cell)| cell.kind == WATER_KIND);
                    springs.extend(still.map(|(y, _)| [x, y, z]));
                }
            }
            if !springs.is_empty() {
                found.push((placed.origin, springs));
            }
        }
        if self.dungeons.is_empty() {
            return found;
        }
        let mut seen = HashSet::new();
        let step = |from: i32, to: i32| from.div_euclid(COLUMN_EDGE)..=to.div_euclid(COLUMN_EDGE);
        for cx in step(low[0], high[0]) {
            for cz in step(low[1], high[1]) {
                let near = self.dungeons_by_column([cx * COLUMN_EDGE, cz * COLUMN_EDGE]);
                for lair in near.iter() {
                    let ([x0, z0], [x1, z1]) = lair.extent();
                    let meets = x1 >= low[0] && x0 <= high[0] && z1 >= low[1] && z0 <= high[1];
                    if !meets || !seen.insert(lair.origin) {
                        continue;
                    }
                    let springs = self.dungeon_cells(lair).of_kind(WATER_KIND);
                    if !springs.is_empty() {
                        found.push((lair.origin, springs));
                    }
                }
            }
        }
        found
    }

    /// The pools' hook (module docs): the `y` of the highest surface of `liquid` in the sky's
    /// block column `(x, z)` as its water left it, its still cell with air over it.
    pub(in crate::adventure) fn sky_surface(
        &self,
        sky: &SkyGround,
        liquid: LiquidKind,
        x: i32,
        z: i32,
    ) -> Option<i32> {
        let made = self.sky_wet(sky, x, z);
        let still = liquid.still();
        (made.cells.iter().rev())
            .filter(|&&(y, cell)| (1..255).contains(&y) && cell.kind == still)
            .find(|&&(y, _)| made.cell(y + 1).kind == 0)
            .map(|&(y, _)| y)
    }

    /// Whether the sky's block column `(x, z)` holds a surface of `liquid` at `y` as its water
    /// left it ([`AdventureGround::sky_surface`]).
    pub(in crate::adventure) fn sky_surface_at(
        &self,
        sky: &SkyGround,
        liquid: LiquidKind,
        x: i32,
        y: i32,
        z: i32,
    ) -> bool {
        let made = self.sky_wet(sky, x, z);
        made.cell(y).kind == liquid.still() && made.cell(y + 1).kind == 0
    }

    /// The pour of the springs `springs` of the rock or lair at `key` (module docs): those still
    /// standing in the ground, a share of them fishing pools.
    fn poured(
        &self,
        water: &Water,
        sky: &SkyGround,
        key: [i32; 3],
        springs: &[[i32; 3]],
    ) -> Arc<Poured> {
        if let Some(found) = (water.poured.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
        {
            return Arc::clone(found);
        }
        let mut dry: HashMap<(i32, i32), Made> = HashMap::new();
        let mut cell_at = |[x, y, z]: [i32; 3]| {
            dry.entry((x, z))
                .or_insert_with(|| self.sky_dry(sky, x, z))
                .cell(y)
        };
        let standing: Vec<[i32; 3]> = (springs.iter().copied())
            .filter(|&at| cell_at(at).kind == WATER_KIND)
            .collect();
        let rule = &water.rule;
        let is_pool = |[x, y, z]: [i32; 3]| {
            let draw =
                mix(self.seed ^ mix(0xF15A ^ mix((x as u64) ^ mix((y as u64) ^ mix(z as u64)))));
            // The top 53 bits as a fraction, exact in an f64.
            rule.pool.is_some() && ((draw >> 11) as f64 / (1u64 << 53) as f64) < rule.pool_share
        };
        let (pools, springs): (Vec<[i32; 3]>, Vec<[i32; 3]>) =
            standing.into_iter().partition(|&at| is_pool(at));
        let low = [0, 2].map(|axis| springs.iter().map(|at| at[axis]).min().unwrap_or(0));
        let high = [0, 2].map(|axis| springs.iter().map(|at| at[axis]).max().unwrap_or(0));
        let forms = pour(&springs, (low, high), rule, |at| {
            let cell = cell_at(at);
            cell.kind == 0 || cell.kind == AIR_CURRENT
        });
        let mut poured = Poured::default();
        for ([x, y, z], form) in forms {
            poured
                .cells
                .entry((x, z))
                .or_default()
                .push((y, form.cell()));
        }
        for [x, y, z] in pools {
            poured.pools.entry((x, z)).or_default().push(y);
        }
        let poured = Arc::new(poured);
        keep(&water.poured, key, &poured);
        poured
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule() -> WaterRule {
        WaterRule {
            reach: 40,
            cells_most: 4_096,
            pool_share: 0.0,
            lowest: 1,
            seek: 4,
            pool: None,
        }
    }

    /// A spring a block over a floor at `y` 10: a fall under it, then on a floor without a drop
    /// near the levels 7 down to 1 every way; with a drop 4 blocks off, a channel to it and a fall
    /// over the edge to the void.
    #[test]
    fn a_spring_falls_spreads_and_pours_off_an_edge() {
        let spring = [[0, 12, 0]];
        let flat = pour(&spring, ([0, 0], [0, 0]), &rule(), |[_, y, _]| y > 10);
        assert_eq!(flat.get(&[0, 11, 0]), Some(&Form::Falling));
        assert_eq!(flat.get(&[-1, 11, 0]), Some(&Form::Flowing(7)));
        assert_eq!(flat.get(&[0, 11, 3]), Some(&Form::Flowing(5)));
        assert_eq!(flat.get(&[0, 11, 7]), Some(&Form::Flowing(1)));
        assert_eq!(flat.get(&[0, 11, 8]), None, "past the lowest level");
        let edge = |[x, y, _]: [i32; 3]| !(y <= 10 && x < 4);
        let wet = pour(&spring, ([0, 0], [0, 0]), &rule(), edge);
        let levels: Vec<_> = (1..=4).map(|x| wet.get(&[x, 11, 0]).copied()).collect();
        let channel = [7, 6, 5, 4].map(|level| Some(Form::Flowing(level)));
        assert_eq!(levels, channel);
        assert!((0..=10).all(|y| wet.get(&[4, y, 0]) == Some(&Form::Falling)));
        assert_eq!(wet.get(&[0, 11, 1]), None, "only toward the drop");
        assert_eq!(wet.get(&[5, 11, 0]), None, "a pouring cell feeds no side");
    }
}
