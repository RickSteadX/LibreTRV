//! Where a player walks in a dungeon ([`DungeonReach`]): the parts of the dungeon's cells a walk
//! joins, through what a player passes:
//! - air: a carve's, a spot's, the fill under the floor ([`crate::dungeons::PlacedDungeon::cells`])
//!   and, outside the dungeon's own cells, the open air over its floor (ours: the ground under
//!   the floor stays solid, though a block tool digs it);
//! - a cell that stops no player ([`CellClass::collides`]): plants, decorations, liquids;
//! - a door: a barricade, which opens (data/traps.yaml `gate`), and a vanishing block, which goes
//!   at a touch (`vanish`);
//! - a breakable wall: a cell the block tool breaks, its hardness at most [`BLOCK_TOOL_POWER`] and
//!   not protected (FACT: kind 23 and wire bit 30 take no tool's damage, docs/research/
//!   protocol-map/mining.md section 2; hard dirt and stone are 500 hard). A wall only a bomb breaks,
//!   a dungeon's kind 23 and hard dirt and stone ([`crate::dungeons`]), stays a wall (ours: every
//!   player has the block tool, not bombs).
//!
//! A walk moves to each of a cell's six neighbours, up and down alike: a player jumps, climbs a
//! stair of blocks and glides (ours). The open air is the parts on the box's sides and top; the
//! boss's room is the part where it stands (its spot, or the open cells nearest it), sealed when that is not
//! the open air's. A portal carries a walk from its cell's part to where it takes a player.

use crate::block_kinds::{CellClass, hardness, variant};
use crate::dungeon_runs::{Portal, boss_of};
use crate::dungeons::{DungeonCells, PlacedDungeon};

/// The block tool's power: it breaks a cell whose hardness is at most this (FACT, mining.md
/// section 2.1).
pub const BLOCK_TOOL_POWER: u32 = 300;

/// The barricade's kind, which opens (data/traps.yaml `gate`).
const BARRICADE_KIND: u16 = 157;

/// The vanishing block's kind, which goes at a touch (data/traps.yaml `vanish`).
const VANISHING_KIND: u16 = 154;

/// The fewest blocks, across, between a portal [`DungeonReach::stand_near`] finds and the boss's
/// spot or another portal's cell, where the room has the space (ours: a portal's frame is three
/// wide).
const PORTAL_GAP: i32 = 3;

/// How far from its spot, in each direction, a boss whose spot lies in a block stands (ours).
const BURIED_REACH: i32 = 2;

/// How many blocks across a block of height counts as, choosing the nearest place to stand
/// (ours).
const CLIMB: i32 = 4;

/// Where a player walks in a dungeon (module docs): its box, a cell wider all round, and what
/// each cell of it is.
pub struct DungeonReach {
    low: [i32; 3],
    size: [i32; 3],
    boss: Option<[i32; 3]>,
    /// The cell above the root's plug, its entrance (ours, [`crate::dungeon_runs::start_of`]).
    entrance: [i32; 3],
    /// Whether a player passes the cell.
    passes: Vec<bool>,
    /// Whether it is air, a player's place to stand in.
    air: Vec<bool>,
    /// Whether a player stands on it.
    floor: Vec<bool>,
    /// The part a walk joins it to, counted from 1; 0 where no player passes.
    part: Vec<u32>,
    /// By part: whether it is the open air's.
    open: Vec<bool>,
    /// Where the boss stands ([`DungeonReach::place_of`]).
    stands: Vec<[i32; 3]>,
    /// By part: whether it is the boss's room.
    room: Vec<bool>,
}

impl DungeonReach {
    /// Where a player walks in `dungeon`, whose cells are `cells` (module docs).
    #[must_use]
    pub fn of(dungeon: &PlacedDungeon, cells: &DungeonCells) -> Self {
        let (low, high) = dungeon.bounds();
        let low = [low[0] - 1, (low[1] - 1).max(0), low[2] - 1];
        let high = [high[0] + 1, (high[1] + 1).min(255), high[2] + 1];
        let size: [i32; 3] = std::array::from_fn(|axis| high[axis] - low[axis] + 1);
        let total = size
            .iter()
            .map(|&v| usize::try_from(v).unwrap_or(0))
            .product();
        let [origin_x, origin_y, origin_z] = dungeon.origin;
        let mut reach = Self {
            low,
            size,
            boss: boss_of(dungeon),
            entrance: [origin_x, origin_y + 1, origin_z],
            passes: vec![false; total],
            air: vec![false; total],
            floor: vec![false; total],
            part: vec![0; total],
            open: Vec::new(),
            stands: Vec::new(),
            room: Vec::new(),
        };
        let ground = (!dungeon.in_air()).then(|| dungeon.floor());
        for x in low[0]..=high[0] {
            for z in low[2]..=high[2] {
                // Outside the column's cells, the open air over the floor.
                for y in low[1]..=high[1] {
                    let over = ground.is_none_or(|floor| y > floor);
                    reach.set([x, y, z], over, over, false);
                }
                for &(y, cell) in cells.column(x, z) {
                    let (passes, air, floor) = match cell {
                        None => (true, true, false),
                        Some(cell) => {
                            let class = CellClass::of(cell.kind);
                            let opens = matches!(cell.kind, BARRICADE_KIND | VANISHING_KIND);
                            let breaks = hardness(cell.kind, variant(cell.data))
                                <= BLOCK_TOOL_POWER
                                && !crate::columns::is_protected_cell(cell);
                            (
                                !class.collides() || opens || breaks,
                                false,
                                class.walk_solid(),
                            )
                        }
                    };
                    reach.set([x, y, z], passes, air, floor);
                }
            }
        }
        let parts = reach.join();
        reach.open = reach.parts_of(&reach.sides(), parts);
        if let Some(boss) = reach.boss {
            reach.stands = reach.place_of(boss);
            reach.room = reach.parts_of(&reach.stands, parts);
        }
        reach
    }

    /// Marks each passing cell with the part a walk joins it to; the number of parts.
    fn join(&mut self) -> usize {
        let [sx, sy, sz] = self.size;
        let mut parts = 0;
        let mut stack: Vec<[i32; 3]> = Vec::new();
        for start in 0..self.part.len() {
            if !self.passes[start] || self.part[start] != 0 {
                continue;
            }
            parts += 1;
            self.part[start] = parts;
            stack.push(self.at(start));
            while let Some([x, y, z]) = stack.pop() {
                for [dx, dy, dz] in [
                    [1, 0, 0],
                    [-1, 0, 0],
                    [0, 1, 0],
                    [0, -1, 0],
                    [0, 0, 1],
                    [0, 0, -1],
                ] {
                    let next = [x + dx, y + dy, z + dz];
                    let d: [i32; 3] = std::array::from_fn(|axis| next[axis] - self.low[axis]);
                    if d[0] < 0 || d[1] < 0 || d[2] < 0 || d[0] >= sx || d[1] >= sy || d[2] >= sz {
                        continue;
                    }
                    let index = usize::try_from((d[2] * sy + d[1]) * sx + d[0]).unwrap_or(0);
                    if self.passes[index] && self.part[index] == 0 {
                        self.part[index] = parts;
                        stack.push(next);
                    }
                }
            }
        }
        usize::try_from(parts).unwrap_or(0)
    }

    /// By part, of `parts`: whether one of `cells` is in it.
    fn parts_of(&self, cells: &[[i32; 3]], parts: usize) -> Vec<bool> {
        let mut of = vec![false; parts + 1];
        for part in cells.iter().filter_map(|&at| self.part_at(at)) {
            of[part] = true;
        }
        of
    }

    /// The part of `at`, if a player passes it.
    fn part_at(&self, at: [i32; 3]) -> Option<usize> {
        let part = self.part[self.index(at)?];
        (part != 0).then(|| usize::try_from(part).unwrap_or(0))
    }

    /// Whether `at` lies in one of the parts `parts` marks.
    fn within(&self, parts: &[bool], at: [i32; 3]) -> bool {
        self.part_at(at).is_some_and(|part| parts[part])
    }

    /// Where the boss whose spot is `boss` stands: the spot, or, in a block, the open cells nearest
    /// it within [`BURIED_REACH`] (ours: a layout's later piece may write a block over a spot).
    fn place_of(&self, boss: [i32; 3]) -> Vec<[i32; 3]> {
        let passes = |at: [i32; 3]| self.index(at).is_some_and(|index| self.passes[index]);
        if passes(boss) {
            return vec![boss];
        }
        let r = BURIED_REACH;
        let mut near: Vec<(i32, [i32; 3])> = Vec::new();
        for dx in -r..=r {
            for dy in -r..=r {
                for dz in -r..=r {
                    let at = [boss[0] + dx, boss[1] + dy, boss[2] + dz];
                    if passes(at) {
                        near.push((dx * dx + dy * dy + dz * dz, at));
                    }
                }
            }
        }
        let nearest = near.iter().map(|&(d, _)| d).min();
        let at_nearest = near.into_iter().filter(|&(d, _)| Some(d) == nearest);
        at_nearest.map(|(_, at)| at).collect()
    }

    fn set(&mut self, at: [i32; 3], passes: bool, air: bool, floor: bool) {
        if let Some(index) = self.index(at) {
            self.passes[index] = passes;
            self.air[index] = air;
            self.floor[index] = floor;
        }
    }

    /// The boss's spot, if the dungeon has one.
    #[must_use]
    pub fn boss(&self) -> Option<[i32; 3]> {
        self.boss
    }

    /// Whether its boss is buried: its spot lies in a block with no open cell within 2 blocks
    /// (ours), so that it has no room to walk to or stand a portal in.
    #[must_use]
    pub fn buried(&self) -> bool {
        self.boss.is_some() && self.stands.is_empty()
    }

    /// Whether its boss's room is sealed: no walk from the open air meets the boss's spot. `None`
    /// for a dungeon with no boss spot.
    #[must_use]
    pub fn sealed(&self) -> Option<bool> {
        self.boss?;
        Some(!self.stands.iter().any(|&at| self.within(&self.open, at)))
    }

    /// Whether a linked portal leads into its sealed boss room: a walk from the open air, carried
    /// by `portals`, meets the boss's spot. `None` for a dungeon with no boss spot, `false` for one
    /// whose room is open.
    #[must_use]
    pub fn linked(&self, portals: &[Portal]) -> Option<bool> {
        let sealed = self.sealed()?;
        let mut carried = self.open.clone();
        let mut grew = true;
        while grew {
            grew = false;
            for portal in portals {
                let from = self.part_at(cell_of(portal.at));
                let to = self.part_at(cell_of(portal.to));
                if let (Some(from), Some(to)) = (from, to)
                    && carried[from]
                    && !carried[to]
                {
                    carried[to] = true;
                    grew = true;
                }
            }
        }
        Some(sealed && self.stands.iter().any(|&at| self.within(&carried, at)))
    }

    /// Whether a walk from the open air meets `at`.
    #[must_use]
    pub fn from_open(&self, at: [f32; 3]) -> bool {
        self.within(&self.open, cell_of(at))
    }

    /// Whether a walk from the boss's spot meets `at`, no portal taken.
    #[must_use]
    pub fn from_boss(&self, at: [f32; 3]) -> bool {
        self.within(&self.room, cell_of(at))
    }

    /// Whether one of `quest`, its quest portals, takes a player at its boss out: it stands in the
    /// boss's room and leads to another place, which a walk from the open air meets.
    #[must_use]
    pub fn exits(&self, quest: &[Portal]) -> bool {
        quest.iter().any(|portal| {
            portal.to != portal.at && self.from_boss(portal.at) && self.from_open(portal.to)
        })
    }

    /// A cell to stand a portal on in the boss's room, nearest its spot (a block of height counting
    /// as 4 across): air with air over it and a floor under it, 3 blocks across from the spot and
    /// from each of `taken` where the room has such a cell (ours).
    #[must_use]
    pub fn stand_by_boss(&self, taken: &[[i32; 3]]) -> Option<[i32; 3]> {
        let boss = self.boss?;
        self.stand_near(&self.room, boss, taken)
    }

    /// A cell to stand a portal on that a walk from the open air meets, nearest the dungeon's
    /// entrance (the cell above its root's plug), as [`DungeonReach::stand_by_boss`] picks one.
    #[must_use]
    pub fn stand_at_entrance(&self, taken: &[[i32; 3]]) -> Option<[i32; 3]> {
        self.stand_near(&self.open, self.entrance, taken)
    }

    fn stand_near(&self, parts: &[bool], near: [i32; 3], taken: &[[i32; 3]]) -> Option<[i32; 3]> {
        let mut avoid: Vec<[i32; 3]> = taken.to_vec();
        avoid.extend(self.boss);
        let across = |a: [i32; 3], b: [i32; 3]| (a[0] - b[0]).abs().max((a[2] - b[2]).abs());
        let fits = |at: [i32; 3], gap: i32| avoid.iter().all(|&other| across(at, other) >= gap);
        let stands = (0..self.part.len())
            .filter(|&index| {
                self.part[index] != 0 && parts[usize::try_from(self.part[index]).unwrap_or(0)]
            })
            .filter_map(|index| {
                let at = self.at(index);
                let up = self.index([at[0], at[1] + 1, at[2]])?;
                let down = self.index([at[0], at[1] - 1, at[2]])?;
                (self.air[index] && self.air[up] && self.floor[down]).then_some(at)
            });
        let stands: Vec<[i32; 3]> = stands.collect();
        // A climb costs more than a walk: a player jumps a block at a time (ours).
        let distance = |at: &[i32; 3]| {
            let [dx, dy, dz] = std::array::from_fn(|axis| at[axis] - near[axis]);
            dx * dx + (CLIMB * dy).pow(2) + dz * dz
        };
        [PORTAL_GAP, 1].into_iter().find_map(|gap| {
            let free = stands.iter().filter(|&&at| fits(at, gap));
            free.min_by_key(|at| (distance(at), **at)).copied()
        })
    }

    fn index(&self, at: [i32; 3]) -> Option<usize> {
        let d: [i32; 3] = std::array::from_fn(|axis| at[axis] - self.low[axis]);
        if (0..3).any(|axis| d[axis] < 0 || d[axis] >= self.size[axis]) {
            return None;
        }
        let [sx, sy, _] = self.size;
        usize::try_from((d[2] * sy + d[1]) * sx + d[0]).ok()
    }

    fn at(&self, index: usize) -> [i32; 3] {
        let [sx, sy, _] = self.size.map(|v| usize::try_from(v).unwrap_or(0));
        let (x, rest) = (index % sx, index / sx);
        let (y, z) = (rest % sy, rest / sy);
        let [x, y, z] = [x, y, z].map(|v| i32::try_from(v).unwrap_or(0));
        [x + self.low[0], y + self.low[1], z + self.low[2]]
    }

    /// The cells on the box's sides and top: the open air around the dungeon.
    fn sides(&self) -> Vec<[i32; 3]> {
        let [sx, sy, sz] = self.size;
        let mut sides = Vec::new();
        for z in 0..sz {
            for y in 0..sy {
                for x in 0..sx {
                    if x == 0 || z == 0 || x == sx - 1 || z == sz - 1 || y == sy - 1 {
                        sides.push([x + self.low[0], y + self.low[1], z + self.low[2]]);
                    }
                }
            }
        }
        sides
    }
}

/// The cell a place stands in.
fn cell_of(at: [f32; 3]) -> [i32; 3] {
    at.map(|v| v.floor() as i32)
}
