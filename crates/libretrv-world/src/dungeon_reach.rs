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
//!
//! A Shadow Tower room is walked from where its players arrive ([`DungeonReach::walk_room`]), with
//! no ground under it (its run's world is air but its rooms), its gates shut until the quests
//! that open them have ended ([`crate::traps::gated`]) and its totems' bodies standing until their
//! quests have ([`TOTEM_BODY`]): a quest spot's totem is reached when the walk meets the cells
//! beside its body, the boss spot's once every quest spot's has ended, each gate whose quests all
//! ended joins the parts on its sides, and once the boss spot's has ended the portals of the clear
//! carry the walk too.

use std::collections::BTreeSet;

use crate::block_kinds::{CellClass, hardness, variant};
use crate::dungeon_runs::{Gated, Portal, boss_of};
use crate::dungeons::{DungeonCells, PlacedDungeon, Spot};
use crate::geom::BlockPos;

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

/// A cell's six neighbours, where a walk moves (module docs).
/// The cells a Cursed Skulls totem's body takes from its spot's walk until its quest ends
/// ([`crate::skulls`]): a ball of radius 1 on its feet at the spot's centre (FACT, the install's
/// `quest_assault_trigger` capsule; INFERRED standing, `ability_entities::sweep`), which leaves no
/// player room in its cell or the four beside it, at its feet and its head; the diagonal cells
/// pass (ours).
pub const TOTEM_BODY: [[i32; 3]; 10] = [
    [0, 0, 0],
    [1, 0, 0],
    [-1, 0, 0],
    [0, 0, 1],
    [0, 0, -1],
    [0, 1, 0],
    [1, 1, 0],
    [-1, 1, 0],
    [0, 1, 1],
    [0, 1, -1],
];

const SIDES: [[i32; 3]; 6] = [
    [1, 0, 0],
    [-1, 0, 0],
    [0, 1, 0],
    [0, -1, 0],
    [0, 0, 1],
    [0, 0, -1],
];

/// Where a player walks in a dungeon (module docs): its box, a cell wider all round, and what
/// each cell of it is.
pub struct DungeonReach {
    low: [i32; 3],
    size: [i32; 3],
    boss: Option<[i32; 3]>,
    /// Its boss spot (tag 4), where a room's last totem stands.
    boss_spot: Option<[i32; 3]>,
    /// Its quest spots (tag 3), in placing order.
    quests: Vec<[i32; 3]>,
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
    /// By cell: the gate it belongs to, counted from 1 ([`DungeonReach::of_room`]); 0 for none.
    gate: Vec<u32>,
}

/// How the clear of a Shadow Tower room goes for the players who arrive in it
/// ([`DungeonReach::walk_room`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoomWalk {
    /// By part: whether the walk meets it once every quest it reaches has ended.
    carried: Vec<bool>,
    /// The quest spots (tag 3) whose totems its players reach, in the order reached.
    pub ended: Vec<[i32; 3]>,
    /// The quest spots whose totems they never reach.
    pub unreached: Vec<[i32; 3]>,
    /// Whether they reach the boss spot's totem once every quest spot's has ended; `None` for a
    /// room with no boss spot.
    pub boss: Option<bool>,
    /// The gates, by index of the room's, that never open.
    pub shut: Vec<usize>,
}

impl RoomWalk {
    /// Whether its players end every quest of the room: each quest spot's, then its boss spot's.
    #[must_use]
    pub fn clears(&self) -> bool {
        self.unreached.is_empty() && self.boss != Some(false)
    }
}

impl DungeonReach {
    /// Where a player walks in `dungeon`, whose cells are `cells` (module docs), its doors open.
    #[must_use]
    pub fn of(dungeon: &PlacedDungeon, cells: &DungeonCells) -> Self {
        let ground = (!dungeon.in_air()).then(|| dungeon.floor());
        Self::build(dungeon, cells, ground, &[])
    }

    /// Where a player walks in `dungeon`, a Shadow Tower room whose cells are `cells`, whose
    /// gates are `gates` and whose Cursed Skulls' totems stand at `totems`: no ground under it,
    /// its run's world being air but its rooms ([`crate::pads`]), and each gate's cells and each
    /// totem's body ([`TOTEM_BODY`]) a part of their own, which joins the parts on its sides once
    /// it opens or goes ([`DungeonReach::walk_room`]).
    #[must_use]
    pub fn of_room(
        dungeon: &PlacedDungeon,
        cells: &DungeonCells,
        gates: &[Gated],
        totems: &[[i32; 3]],
    ) -> Self {
        let bodies = totems.iter().map(|&at| Gated {
            cells: (TOTEM_BODY.iter())
                .map(|&[dx, dy, dz]| BlockPos::new(at[0] + dx, at[1] + dy, at[2] + dz))
                .collect(),
            quests: vec![at],
        });
        let gates: Vec<Gated> = gates.iter().cloned().chain(bodies).collect();
        Self::build(dungeon, cells, None, &gates)
    }

    /// Its cells, the air outside the dungeon's own cells over `ground` (everywhere without one).
    fn build(
        dungeon: &PlacedDungeon,
        cells: &DungeonCells,
        ground: Option<i32>,
        gates: &[Gated],
    ) -> Self {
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
            boss_spot: dungeon.boss_spot().map(|(at, _)| at),
            quests: (dungeon.spots().into_iter())
                .filter(|(spot, _)| *spot == Spot::Quest)
                .map(|(_, at)| at)
                .collect(),
            entrance: [origin_x, origin_y + 1, origin_z],
            passes: vec![false; total],
            air: vec![false; total],
            floor: vec![false; total],
            part: vec![0; total],
            open: Vec::new(),
            stands: Vec::new(),
            room: Vec::new(),
            gate: vec![0; total],
        };
        for (number, gated) in (1..).zip(gates) {
            for at in &gated.cells {
                if let Some(index) = reach.index(at.to_array()) {
                    reach.gate[index] = number;
                }
            }
        }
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
                for [dx, dy, dz] in SIDES {
                    let next = [x + dx, y + dy, z + dz];
                    let d: [i32; 3] = std::array::from_fn(|axis| next[axis] - self.low[axis]);
                    if d[0] < 0 || d[1] < 0 || d[2] < 0 || d[0] >= sx || d[1] >= sy || d[2] >= sz {
                        continue;
                    }
                    let index = usize::try_from((d[2] * sy + d[1]) * sx + d[0]).unwrap_or(0);
                    let same = self.gate[index] == self.gate[start];
                    if self.passes[index] && self.part[index] == 0 && same {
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
        self.part_of_index(self.index(at)?)
    }

    /// The part of the cell at `index`, if a player passes it.
    fn part_of_index(&self, index: usize) -> Option<usize> {
        let part = *self.part.get(index)?;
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

    /// How the clear of this room ([`DungeonReach::of_room`] with `gates`) goes for players who
    /// arrive at `arrival` (module docs): from the parts where they stand, carried by
    /// `teleporters`, each quest spot (tag 3) whose place the walk meets ends, then the boss
    /// spot's once all have, a gate whose quests all ended joins the parts on its sides, and once
    /// the boss spot's has ended (or the room has none) its clear's `exits` carry it too.
    #[must_use]
    pub fn walk_room(
        &self,
        arrival: [f32; 3],
        gates: &[Gated],
        totems: &[[i32; 3]],
        teleporters: &[Portal],
        exits: &[Portal],
    ) -> RoomWalk {
        let parts = self.open.len();
        let mut carried = vec![false; parts];
        for part in self.place_of(cell_of(arrival)).into_iter() {
            if let Some(part) = self.part_at(part) {
                carried[part] = true;
            }
        }
        // Each gate's part, and a part beside it, by the gate's index.
        let mut sides: BTreeSet<(usize, usize, usize)> = BTreeSet::new();
        for (index, &gate) in self.gate.iter().enumerate() {
            let (Some(gate), Some(part)) = (gate.checked_sub(1), self.part_of_index(index)) else {
                continue;
            };
            let [x, y, z] = self.at(index);
            for [dx, dy, dz] in SIDES {
                let beside = self.part_at([x + dx, y + dy, z + dz]);
                if let Some(beside) = beside.filter(|&beside| beside != part) {
                    sides.insert((usize::try_from(gate).unwrap_or(0), part, beside));
                }
            }
        }
        let quests: Vec<[i32; 3]> = self.quests.clone();
        let mut ended: Vec<[i32; 3]> = Vec::new();
        let mut open = vec![false; gates.len() + totems.len()];
        let mut boss = false;
        // A spot's totem is met beside its body, else at its place.
        let meets = |carried: &[bool], at: [i32; 3]| {
            let totem = totems.iter().position(|&totem| totem == at);
            let body = totem.map(|totem| gates.len() + totem);
            let beside = sides.iter().filter(|side| Some(side.0) == body);
            let places = self.place_of(at).into_iter();
            let mut places = places.filter_map(|at| self.part_at(at));
            beside.clone().any(|side| carried[side.2])
                || (beside.count() == 0 && places.any(|part| carried[part]))
        };
        loop {
            let mut grew = false;
            let cleared = boss || self.boss_spot.is_none();
            let exits = exits.iter().filter(|_| cleared);
            for portal in teleporters.iter().chain(exits) {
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
            for &(gate, part, beside) in &sides {
                if open[gate] && carried[part] != carried[beside] {
                    (carried[part], carried[beside]) = (true, true);
                    grew = true;
                }
            }
            for &at in &quests {
                if !ended.contains(&at) && meets(&carried, at) {
                    ended.push(at);
                    grew = true;
                }
            }
            let all = ended.len() == quests.len();
            if let Some(at) = self.boss_spot.filter(|_| all && !boss)
                && meets(&carried, at)
            {
                boss = true;
                grew = true;
            }
            for (gate, gated) in gates.iter().enumerate() {
                let due =
                    !gated.quests.is_empty() && gated.quests.iter().all(|at| ended.contains(at));
                if due && !open[gate] {
                    open[gate] = true;
                    grew = true;
                }
            }
            // A totem goes at its quest's end.
            for (index, at) in totems.iter().enumerate() {
                let gone = ended.contains(at) || (boss && self.boss_spot == Some(*at));
                if gone && !open[gates.len() + index] {
                    open[gates.len() + index] = true;
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        }
        let unreached = quests
            .iter()
            .filter(|at| !ended.contains(at))
            .copied()
            .collect();
        let shut = (0..gates.len()).filter(|&gate| !open[gate]).collect();
        RoomWalk {
            carried,
            ended,
            unreached,
            boss: self.boss_spot.map(|_| boss),
            shut,
        }
    }

    /// Whether `walk`, of this room, meets the place `at` once it has ended every quest it
    /// reaches: its cell's part, or in a block the open cells nearest it.
    #[must_use]
    pub fn walked(&self, walk: &RoomWalk, at: [f32; 3]) -> bool {
        let places = self.place_of(cell_of(at)).into_iter();
        let mut parts = places.filter_map(|at| self.part_at(at));
        parts.any(|part| walk.carried.get(part).copied().unwrap_or(false))
    }

    /// Whether a player passes the cell of the place `at`: it lies in no block.
    #[must_use]
    pub fn passes(&self, at: [f32; 3]) -> bool {
        self.part_at(cell_of(at)).is_some()
    }

    /// Whether a player stands at `at`: air at its feet and head, and a floor one or two blocks
    /// under its feet (as [`crate::pads`]'s arrivals stand).
    #[must_use]
    pub fn stands(&self, at: [f32; 3]) -> bool {
        let [x, y, z] = cell_of(at);
        let air = |y| self.index([x, y, z]).is_some_and(|index| self.air[index]);
        let floor = |y| self.index([x, y, z]).is_some_and(|index| self.floor[index]);
        air(y) && air(y + 1) && (floor(y - 1) || floor(y - 2))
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

    /// The cells to stand a portal on, nearest `near` first as [`DungeonReach::stand_by_boss`]
    /// weighs them, those 3 blocks (`PORTAL_GAP`) from `taken` before those beside it, in any
    /// part but a gate's or a totem's body ([`DungeonReach::of_room`]): a room's ways in
    /// ([`crate::pads`]).
    #[must_use]
    pub fn stands_near(&self, near: [i32; 3], taken: &[[i32; 3]]) -> Vec<[i32; 3]> {
        let across = |a: [i32; 3], b: [i32; 3]| (a[0] - b[0]).abs().max((a[2] - b[2]).abs());
        let fits = |at: [i32; 3], gap: i32| taken.iter().all(|&other| across(at, other) >= gap);
        let cells = 0..self.part.len();
        let cells = cells.filter(|&index| self.part[index] != 0 && self.gate[index] == 0);
        let stands = cells.filter_map(|index| {
            let at = self.at(index);
            let up = self.index([at[0], at[1] + 1, at[2]])?;
            let down = self.index([at[0], at[1] - 1, at[2]])?;
            (self.air[index] && self.air[up] && self.floor[down] && fits(at, 1)).then_some(at)
        });
        let distance = |at: &[i32; 3]| {
            let [dx, dy, dz] = std::array::from_fn(|axis| at[axis] - near[axis]);
            dx * dx + (CLIMB * dy).pow(2) + dz * dz
        };
        let mut stands: Vec<[i32; 3]> = stands.collect();
        stands.sort_by_key(|&at| (!fits(at, PORTAL_GAP), distance(&at), at));
        stands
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
