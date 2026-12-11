//! The walk a brain asks of the terrain before it takes a target and on its chase (FACT, exe
//! 103-457 `FUN_140902440` and its helpers): from the mob's cell to its
//! target's cell snapped onto standable ground, the nearer found within the drop below or the climb
//! above, the climb on a tie (`FUN_1407da1e0`). Standable is the clearance of free cells over a
//! walk-solid one, an unsent cell being ground below and a stop above (`FUN_1407da480`). A move
//! goes to one of four neighbours, +x, +z, −x, −z (`0x141364260`), onto the first standable cell
//! down within the drop and the first up within the climb, each with the move's room
//! (`FUN_1407da0d0`); none goes straight up. A straight cell walk between the cells' centres comes
//! first (`FUN_140903c60`, `FUN_140902e10`), which alone a kind that refuses a walk stops
//! ([`crate::block_kinds::refuses_walk`]; its struct's +8 is 0, the A*'s 1); else an A* by
//! g + d², a move costing 1 and a step up of one 1 more, block costs 0 (vt+0x138 unread), with no
//! partial path, gives up after the query's limit of pops (`FUN_140901cf0`).
//!
//! A world's walks take at most tuning's `walks.pops_per_tick` A* pops a tick, a birth's aside
//! ([`Budget`]; ours); the straight try counts none.

use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet};

use crate::events::EntityId;

/// The cells a walk reads.
pub trait WalkCells {
    /// Whether the cell at `at` is walk-solid ([`crate::block_kinds::CellClass::walk_solid`]);
    /// `None` for a cell of a column the client was never sent.
    fn walk_solid(&mut self, at: [i32; 3]) -> Option<bool>;

    /// Whether the kind of the cell at `at` refuses a straight step onto it
    /// ([`crate::block_kinds::refuses_walk`]).
    fn refuses_walk(&mut self, at: [i32; 3]) -> bool;

    /// Whether the cell at `at` stops a player ([`crate::block_kinds::CellClass::collides`]),
    /// `None` as [`WalkCells::walk_solid`]; by default where it is walk-solid.
    fn collides(&mut self, at: [i32; 3]) -> Option<bool> {
        self.walk_solid(at)
    }
}

/// The cell that holds the point `at`.
#[must_use]
pub fn cell(at: [f32; 3]) -> [i32; 3] {
    at.map(|v| v.floor() as i32)
}

/// The cell over the first below `at` that stops a player, down to height 1, where a brain's
/// walk aims for a target in the air (FACT `FUN_140583a70`): `at` itself over nothing, or where
/// an unsent cell comes first.
pub fn dropped(cells: &mut impl WalkCells, [x, y, z]: [i32; 3]) -> [i32; 3] {
    let mut below = (1..y)
        .rev()
        .map_while(|h| Some((h, cells.collides([x, h, z])?)));
    (below.find(|&(_, stops)| stops)).map_or([x, y, z], |(h, _)| [x, h + 1, z])
}

/// A walk's rules: its most A* pops, the highest climb and the deepest drop of a move, and the
/// free cells over a standable cell.
#[allow(missing_docs)] // the struct's doc names each field
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Query {
    pub limit: usize,
    pub up: i32,
    pub down: i32,
    pub clearance: i32,
}

impl Query {
    /// Whether a brain may take a target (FACT, `FUN_140779bb0`).
    pub const VALIDITY: Self = Self::of(64, 5, 5);

    /// A chase's walk (FACT, `FUN_140704b20` over `FUN_1409014d0`'s defaults), whose drop is 1
    /// when its target is off the ground.
    #[must_use]
    pub fn chase(target_grounded: bool) -> Self {
        Self::of(1024, 1, if target_grounded { 5 } else { 1 })
    }

    /// Both queries' clearance is 2 (FACT, `FUN_1407da0a0`).
    const fn of(limit: usize, up: i32, down: i32) -> Self {
        let clearance = 2;
        Self {
            limit,
            up,
            down,
            clearance,
        }
    }
}

/// A walk's answer: its path, its start first and its goal last (the straight try's two ends, or
/// every cell of the A*'s), `None` where none was found; and the A* pops it took.
#[allow(missing_docs)] // the struct's doc names each field
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Walked {
    pub path: Option<Vec<[i32; 3]>>,
    pub pops: usize,
}

/// The walk from the cell `from` to the cell `to`, snapped, by `query`'s rules.
pub fn walk(cells: &mut impl WalkCells, from: [i32; 3], to: [i32; 3], query: Query) -> Walked {
    let pops = 0;
    let mut rules = Rules { cells, query, pops };
    let goal = rules.snap(to);
    let path = goal.and_then(|goal| {
        let straight = rules.straight(from, goal);
        straight
            .then(|| vec![from, goal])
            .or_else(|| rules.search(from, goal))
    });
    let pops = rules.pops;
    Walked { path, pops }
}

/// The points a back-off tries ([`flee_spot`]; FACT `FUN_140704e10`).
pub const FLEE_TRIES: usize = 8;

/// Where a brain at `from` that backs off along the heading `away` goes (FACT `FUN_14080a4e0`, by
/// [`Query::chase`]'s rules): of [`FLEE_TRIES`] points `radius` from it at its height, their
/// headings evenly over the half turn round `away` from its left on, the `first` tried first,
/// the first whose snapped cell a straight cell walk from its own reaches and is not its own; the
/// middle of that cell's foot.
#[must_use]
pub fn flee_spot(
    cells: &mut impl WalkCells,
    from: [f32; 3],
    away: f32,
    radius: f32,
    first: usize,
) -> Option<[f32; 3]> {
    if radius.is_nan() || radius < 1.0 {
        return None;
    }
    let start = cell(from);
    let mut rules = Rules {
        cells,
        query: Query::chase(true),
        pops: 0,
    };
    let step = std::f32::consts::PI / FLEE_TRIES as f32;
    (0..FLEE_TRIES).find_map(|k| {
        let heading = away - std::f32::consts::FRAC_PI_2 + ((k + first) % FLEE_TRIES) as f32 * step;
        let to = [
            from[0] + heading.sin() * radius,
            from[1],
            from[2] + heading.cos() * radius,
        ];
        let goal = rules.snap(cell(to))?;
        let reached = goal != start && rules.straight(start, goal);
        reached.then(|| [goal[0] as f32 + 0.5, goal[1] as f32, goal[2] as f32 + 0.5])
    })
}

/// The four moves on the ground plane, in the exe's order.
const MOVES: [(i32, i32); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];

struct Rules<'c, C> {
    cells: &'c mut C,
    query: Query,
    pops: usize,
}

impl<C: WalkCells> Rules<'_, C> {
    /// The free cells from `at` up, at most `most`, stopped by a walk-solid or unsent one.
    fn free(&mut self, [x, y, z]: [i32; 3], most: i32) -> i32 {
        let mut k = 0;
        while k < most && self.cells.walk_solid([x, y + k, z]) == Some(false) {
            k += 1;
        }
        k
    }

    fn standable(&mut self, [x, y, z]: [i32; 3]) -> bool {
        let height = self.query.clearance;
        self.cells.walk_solid([x, y - 1, z]) != Some(false)
            && self.free([x, y, z], height) == height
    }

    /// The first standable height of the column `x`, `z` from `y` on, `steps` up at most, or down
    /// when it is below 0.
    fn find(&mut self, x: i32, y: i32, z: i32, steps: i32) -> Option<i32> {
        (0..=steps.abs())
            .map(|k| y + k * steps.signum())
            .find(|&h| self.standable([x, h, z]))
    }

    fn snap(&mut self, [x, y, z]: [i32; 3]) -> Option<[i32; 3]> {
        let below = self.find(x, y, z, -self.query.down);
        let above = self.find(x, y, z, self.query.up);
        let height = match (below, above) {
            (Some(below), Some(above)) if (below - y).abs() < (above - y).abs() => below,
            (_, Some(above)) => above,
            (below, None) => below?,
        };
        Some([x, height, z])
    }

    /// Whether a move from `at` to `to` in a neighbouring column has room: the clearance at `at`'s
    /// height there, else for a climb free cells over the walker's head as high as it, for a drop
    /// a free column from `to` up to the walker's head; in a straight try (`kinds`), `to`'s kind
    /// must not refuse a walk.
    fn room(&mut self, at: [i32; 3], to: [i32; 3], kinds: bool) -> bool {
        if kinds && self.cells.refuses_walk(to) {
            return false;
        }
        let height = self.query.clearance;
        if self.free([to[0], at[1], to[2]], height) == height {
            return true;
        }
        match to[1].cmp(&at[1]) {
            Ordering::Greater => {
                self.free([at[0], at[1] + height, at[2]], self.query.up) >= to[1] - at[1]
            }
            Ordering::Less => self.free(to, height + self.query.down) >= at[1] - to[1] + height,
            Ordering::Equal => false,
        }
    }

    /// Whether the cell walk along the line between the centres of `from` and `goal` takes the
    /// walker to `goal` (`FUN_140903c60`, its ties to z, then y).
    fn straight(&mut self, from: [i32; 3], goal: [i32; 3]) -> bool {
        if from == goal {
            return true;
        }
        let way = [0, 1, 2].map(|k| (goal[k] - from[k]) as f32);
        let length = way.iter().map(|d| d * d).sum::<f32>().sqrt();
        let dir = way.map(|d| d / length);
        let step = dir.map(|d| if d >= 0.0 { 1 } else { -1 });
        let mut cell = from;
        let along = |k: usize, by: f32| if dir[k] == 0.0 { f32::MAX } else { by / dir[k] };
        let mut next = [0, 1, 2].map(|k| along(k, f32::from(i8::from(step[k] > 0)) - 0.5));
        let delta = [0, 1, 2].map(|k| along(k, step[k] as f32));
        let (mut at, mut ground) = (from, from[1]);
        loop {
            if !self.visit(&mut at, &mut ground, cell) {
                return false;
            }
            let axis = match (next[0] < next[1], next[2]) {
                (true, z) if z <= next[0] => 2,
                (true, _) => 0,
                (false, z) if z <= next[1] => 2,
                (false, _) => 1,
            };
            next[axis] += delta[axis];
            cell[axis] += step[axis];
            if (cell[axis] - goal[axis]) * step[axis] > 0 {
                return at == goal;
            }
        }
    }

    /// The straight walk's step into `cell` (`FUN_140902e10`), which moves the walker `at` and its
    /// `ground`: in its own column within the climb above its ground or the drop below it, or at
    /// its ground; into a new column onto the first standable cell searching up within what is
    /// left of the climb, else down within the drop, with the move's room.
    fn visit(&mut self, at: &mut [i32; 3], ground: &mut i32, cell: [i32; 3]) -> bool {
        let (query, [x, y, z]) = (self.query, cell);
        if x == at[0] && z == at[2] {
            let climbs = *ground < y && y - *ground <= query.up;
            let drops = y < at[1] && *ground - y <= query.down;
            let passes = climbs || drops || y == *ground;
            if passes {
                *at = cell;
            }
            return passes;
        }
        let found = (self.find(x, at[1], z, query.up - (y - *ground)))
            .or_else(|| self.find(x, at[1], z, -query.down));
        let Some(height) = found.filter(|&height| self.room(*at, [x, height, z], true)) else {
            return false;
        };
        (*at, *ground) = ([x, height, z], height);
        true
    }

    fn search(&mut self, from: [i32; 3], goal: [i32; 3]) -> Option<Vec<[i32; 3]>> {
        let score = |c: [i32; 3]| {
            (0..3)
                .map(|k| i64::from(c[k] - goal[k]).pow(2))
                .sum::<i64>()
        };
        let mut open = BinaryHeap::from([Reverse((score(from), 0, from))]);
        let mut came: HashMap<[i32; 3], (i64, [i32; 3])> = HashMap::from([(from, (0, from))]);
        let mut closed = HashSet::new();
        while let Some(Reverse((_, cost, at))) = open.pop() {
            if !closed.insert(at) {
                continue;
            }
            self.pops += 1;
            if at == goal {
                let (mut path, mut cell) = (vec![goal], goal);
                while cell != from {
                    cell = came[&cell].1;
                    path.push(cell);
                }
                path.reverse();
                return Some(path);
            }
            if self.pops >= self.query.limit {
                break;
            }
            for (dx, dz) in MOVES {
                for steps in [-self.query.down, self.query.up] {
                    let Some(height) = self.find(at[0] + dx, at[1], at[2] + dz, steps) else {
                        continue;
                    };
                    let to = [at[0] + dx, height, at[2] + dz];
                    if closed.contains(&to) || !self.room(at, to, false) {
                        continue;
                    }
                    let cost = cost + 1 + i64::from(height == at[1] + 1);
                    if came.get(&to).is_none_or(|&(best, _)| best > cost) {
                        came.insert(to, (cost, at));
                        open.push(Reverse((cost + score(to), cost, to)));
                    }
                }
            }
        }
        None
    }
}

/// A world's A* pops for a tick (ours: tuning's `walks.pops_per_tick`), served first
/// to the brains whose walks have waited longest, mobs and minions alike, so that none starves
/// whichever phase of the tick it asks in.
#[derive(Debug, Clone)]
pub struct Budget {
    per_tick: usize,
    left: usize,
    tick: u64,
    /// The brains whose walks wait, kept while they wait.
    waiting: BTreeMap<EntityId, Waiting>,
    /// The brain born fighting at this tick ([`Budget::birth`]).
    born: Option<EntityId>,
}

/// A brain whose walk waits: the tick it first waited at and the most pops its walks ask, held for
/// it until it walks at this tick.
#[derive(Debug, Clone, Copy)]
struct Waiting {
    since: u64,
    limit: usize,
    walked: bool,
    waits: bool,
}

impl Budget {
    /// `per_tick` pops a tick.
    #[must_use]
    pub fn new(per_tick: usize) -> Self {
        Self {
            per_tick,
            left: per_tick,
            tick: 0,
            waiting: BTreeMap::new(),
            born: None,
        }
    }

    /// The next tick: its pops whole; a brain whose walk waited at the last waits on, the rest are
    /// served.
    pub fn tick(&mut self) {
        self.tick += 1;
        self.left = self.per_tick;
        self.born = None;
        self.waiting.retain(|_, waiting| {
            waiting.walked = false;
            std::mem::take(&mut waiting.waits)
        });
    }

    /// The pops its walks took at this tick.
    #[must_use]
    pub fn spent(&self) -> usize {
        self.per_tick - self.left
    }

    /// The brain `brain`, born fighting, walks on what is left at this tick, so that it takes its
    /// target in its birth's frame (`crate::mobs`).
    pub fn birth(&mut self, brain: EntityId) {
        self.born = Some(brain);
    }

    /// The walk the brain `brain` asks ([`walk`]), run while the query's whole limit is left this
    /// tick past the pops held for those that have waited longer; `None` when it waits for the
    /// next, its brain keeping its last answer.
    pub fn walk(
        &mut self,
        brain: EntityId,
        cells: &mut impl WalkCells,
        from: [i32; 3],
        to: [i32; 3],
        query: Query,
    ) -> Option<Walked> {
        let since = self
            .waiting
            .get(&brain)
            .map_or(self.tick, |waiting| waiting.since);
        let older = self
            .waiting
            .values()
            .filter(|w| w.since < since && !w.walked);
        let held: usize = older.map(|waiting| waiting.limit).sum();
        if self.born != Some(brain) && self.left < held + query.limit {
            let limit = query.limit;
            let waiting = self.waiting.entry(brain).or_insert(Waiting {
                since,
                limit,
                walked: false,
                waits: false,
            });
            // A brain that waits for a chase walk and a validity walk holds the larger.
            (waiting.waits, waiting.limit) = (true, waiting.limit.max(limit));
            return None;
        }
        if let Some(waiting) = self.waiting.get_mut(&brain) {
            waiting.walked = true;
        }
        let walked = walk(cells, from, to, query);
        self.left = self.left.saturating_sub(walked.pops);
        Some(walked)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ground at height 0 and below, the cells of `.0` solid besides and those of `.1` refusing.
    #[derive(Default)]
    struct Cells(HashSet<[i32; 3]>, HashSet<[i32; 3]>);

    impl WalkCells for Cells {
        fn walk_solid(&mut self, at: [i32; 3]) -> Option<bool> {
            Some(at[1] <= 0 || self.0.contains(&at))
        }

        fn refuses_walk(&mut self, at: [i32; 3]) -> bool {
            self.1.contains(&at)
        }
    }

    /// `cells` solid from `low` to `high`, each corner included.
    fn solid(mut cells: Cells, low: [i32; 3], high: [i32; 3]) -> Cells {
        for x in low[0]..=high[0] {
            for y in low[1]..=high[1] {
                cells.0.extend((low[2]..=high[2]).map(|z| [x, y, z]));
            }
        }
        cells
    }

    /// Whether the walk finds a path, and its pops.
    fn finds(cells: &mut Cells, from: [i32; 3], to: [i32; 3], query: Query) -> (bool, usize) {
        let walked = walk(cells, from, to, query);
        (walked.path.is_some(), walked.pops)
    }

    const START: [i32; 3] = [0, 1, 0];
    const VALID: Query = Query::VALIDITY;

    #[test]
    fn a_walk_goes_straight_round_walls_and_up_ramps_never_into_a_sealed_room_or_the_air() {
        let (mut open, far) = (Cells::default(), [12, 1, 5]);
        let straight = walk(&mut open, START, far, VALID);
        assert_eq!(straight.path, Some(vec![START, far]), "open ground, 13 off");
        assert_eq!(straight.pops, 0);
        // A goal 7 above the ground, nothing within the drop: the snap fails.
        assert_eq!(finds(&mut open, START, [8, 8, 0], VALID), (false, 0));
        open.1.insert([6, 1, 2]);
        let (found, pops) = finds(&mut open, START, far, VALID);
        assert!(found && pops > 0, "a refusing cell on the line: the A*");

        let mut walled = solid(Cells::default(), [3, 1, -3], [3, 6, 3]);
        let (found, pops) = finds(&mut walled, START, [6, 1, 0], VALID);
        assert!(found && (1..=64).contains(&pops), "round a wall: {pops}");

        let mut room = solid(Cells::default(), [7, 1, -3], [13, 7, 3]);
        room.0.retain(|c| c[0].abs_diff(10) > 2 || c[2].abs() > 2);
        assert_eq!(finds(&mut room, START, [10, 1, 0], VALID), (false, 64));

        let mut tower = solid(Cells::default(), [5, 1, -1], [7, 7, 1]);
        assert_eq!(finds(&mut tower, START, [6, 8, 0], VALID), (false, 64));
        for k in 0..7 {
            tower = solid(tower, [4 - k, 1, 0], [4 - k, 7 - k, 0]);
        }
        assert!(finds(&mut tower, [-6, 1, 0], [6, 8, 0], VALID).0);

        let ledge = solid(Cells::default(), [3, 1, -1], [5, 2, 1]);
        let mut ledges = solid(ledge, [3, 1, 5], [5, 1, 7]);
        let chase = Query::chase(true);
        // 2 up and 1 up.
        assert!(finds(&mut ledges, START, [4, 3, 0], VALID).0);
        assert_eq!(finds(&mut ledges, START, [4, 3, 0], chase), (false, 1024));
        assert!(finds(&mut ledges, [0, 1, 6], [4, 2, 6], chase).0);
    }

    #[test]
    fn a_world_spends_its_pops_a_tick_and_serves_the_longest_waiting_brain_first() {
        let mut block = solid(Cells::default(), [7, 1, -3], [13, 7, 3]);
        let mut budget = Budget::new(100);
        let mut ask = |budget: &mut Budget, brain| {
            let asked = budget.walk(EntityId(brain), &mut block, START, [10, 8, 0], VALID);
            asked.map(|walked| walked.pops)
        };
        // A mob walks; a minion, asking after the mobs, waits.
        assert_eq!(ask(&mut budget, 1), Some(64));
        assert_eq!(ask(&mut budget, 2), None);
        budget.tick();
        // The mobs ask first again, yet the minion walks before them.
        assert_eq!(ask(&mut budget, 1), None);
        assert_eq!(ask(&mut budget, 3), None);
        assert_eq!(ask(&mut budget, 2), Some(64));
        // One born fighting walks on what is left.
        budget.birth(EntityId(4));
        assert_eq!(ask(&mut budget, 4), Some(64));
        budget.tick();
        assert_eq!(ask(&mut budget, 3), Some(64));
        assert_eq!(ask(&mut budget, 2), None);
    }
}
