//! The walk a brain asks of the terrain before it takes a target and on its chase (exe 103-457
//! `FUN_140902440` and its helpers). It goes from the mob's cell to its target's cell snapped onto
//! standable ground. The nearer found within the drop below or the climb above is taken, the climb
//! on a tie (`FUN_1407da1e0`).

use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet};
use std::hash::BuildHasherDefault;

use crate::adventure::PointHasher;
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

    /// Which of the `count` cells from `at` up, at most 128, are free: a bit each, `at`'s the
    /// lowest, set where [`WalkCells::walk_solid`] is `Some(false)`.
    fn free_cells(&mut self, [x, y, z]: [i32; 3], count: i32) -> u128 {
        let free = (0..count).filter(|&k| self.walk_solid([x, y + k, z]) == Some(false));
        free.fold(0, |bits, k| bits | 1 << k)
    }
}

/// The heights [`Rules::find`] looks at in one read of its column.
const FIND_SPAN: i32 = 24;

/// The cell that holds the point `at`.
#[must_use]
pub fn cell(at: [f32; 3]) -> [i32; 3] {
    at.map(|v| v.floor() as i32)
}

/// The cell over the first below `at` that stops a player, down to height 1, where a brain's
/// walk aims for a target in the air (`FUN_140583a70`): `at` itself over nothing, or where
/// an unsent cell comes first.
pub fn dropped(cells: &mut impl WalkCells, [x, y, z]: [i32; 3]) -> [i32; 3] {
    let mut below = (1..y)
        .rev()
        .map_while(|h| Some((h, cells.collides([x, h, z])?)));
    (below.find(|&(_, stops)| stops)).map_or([x, y, z], |(h, _)| [x, h + 1, z])
}

/// A walk's rules: its most A* pops, the highest climb and the deepest drop of a move, and the
/// free cells over a standable cell. The last three are 126 at most together, one read of a column
/// ([`WalkCells::free_cells`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Query {
    pub limit: usize,
    pub up: i32,
    pub down: i32,
    pub clearance: i32,
}

impl Query {
    /// Whether a brain may take a target (`FUN_140779bb0`).
    pub const VALIDITY: Self = Self::of(64, 5, 5);

    /// A chase's walk (`FUN_140704b20` over `FUN_1409014d0`'s defaults), whose drop is 1
    /// when its target is off the ground.
    #[must_use]
    pub fn chase(target_grounded: bool) -> Self {
        Self::of(1024, 1, if target_grounded { 5 } else { 1 })
    }

    /// Both queries' clearance is 2 (`FUN_1407da0a0`).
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

/// The points a back-off tries ([`flee_spot`]; `FUN_140704e10`).
pub const FLEE_TRIES: usize = 8;

/// Where a brain at `from` that backs off along the heading `away` goes (`FUN_14080a4e0`, by
/// [`Query::chase`]'s rules). It tries [`FLEE_TRIES`] points `radius` from it at its height,
/// their headings evenly over the half turn round `away` from its left on, the `first` tried
/// first. It takes the first whose snapped cell a straight cell walk from its own reaches and is
/// not its own. It goes to the middle of that cell's foot.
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
    fn free(&mut self, at: [i32; 3], most: i32) -> i32 {
        self.cells.free_cells(at, most).trailing_ones() as i32
    }

    /// The first standable height of the column `x`, `z` from `y` on, `steps` up at most, or down
    /// when it is below 0: one with free cells of the clearance over a cell that is not.
    fn find(&mut self, x: i32, y: i32, z: i32, steps: i32) -> Option<i32> {
        let (way, clearance) = (steps.signum(), self.query.clearance);
        (0..=steps.abs()).step_by(FIND_SPAN as usize).find_map(|k| {
            let span = (steps.abs() - k).min(FIND_SPAN - 1);
            // The cell under the lowest height looked at.
            let low = (y + k * way).min(y + (k + span) * way) - 1;
            let free = self.cells.free_cells([x, low, z], span + 1 + clearance);
            let room = (1..=clearance).fold(!free, |room, over| room & free >> over);
            let stands = room & ((1 << (span + 1)) - 1);
            let first = if way < 0 {
                127u32.checked_sub(stands.leading_zeros())
            } else {
                (stands != 0).then(|| stands.trailing_zeros())
            };
            first.map(|bit| low + 1 + bit as i32)
        })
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

    /// Whether a move from `at` to `to` in a neighbouring column has room. That is the clearance
    /// at `at`'s height there. Else, for a climb, free cells over the walker's head as high as it,
    /// and for a drop a free column from `to` up to the walker's head.
    fn room(&mut self, at: [i32; 3], to: [i32; 3]) -> bool {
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
    /// `ground`. In its own column it moves within the climb above its ground or the drop below
    /// it, or at its ground. Into a new column it goes onto the first standable cell searching up
    /// within what is left of the climb, else down within the drop, with the move's room, of a
    /// kind that does not refuse a walk.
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
        let mut goes = |to: [i32; 3]| !self.cells.refuses_walk(to) && self.room(*at, to);
        let Some(height) = found.filter(|&height| goes([x, height, z])) else {
            return false;
        };
        (*at, *ground) = ([x, height, z], height);
        true
    }

    /// The heights a move from `at` may take in its neighbouring column at `x`, `z`: the first
    /// standable down, then the first up, each with the move's room as [`Rules::room`] says it,
    /// the free cells over the walker's head being `climb`. One read of the column says it all.
    fn steps(
        &mut self,
        at: [i32; 3],
        [x, z]: [i32; 2],
        climb: i32,
    ) -> impl Iterator<Item = i32> + use<C> {
        let Query {
            up,
            down,
            clearance,
            ..
        } = self.query;
        // The cell under the deepest drop is bit 0, `at`'s height bit `here`.
        let (low, here) = (at[1] - down - 1, down + 1);
        let free = self.cells.free_cells([x, low, z], here + up + clearance);
        let is_free = move |bits: std::ops::Range<i32>| {
            let mask = (1u128 << bits.end) - (1 << bits.start);
            free & mask == mask
        };
        let stands = move |bit: i32| free & 1 << (bit - 1) == 0 && is_free(bit..bit + clearance);
        let level = is_free(here..here + clearance);
        let below = (1..=here).rev().find(|&bit| stands(bit));
        let above = (here..=here + up).find(|&bit| stands(bit));
        let roomy = move |&bit: &i32| match bit.cmp(&here) {
            _ if level => true,
            Ordering::Greater => climb >= bit - here,
            Ordering::Less => is_free(bit..here + clearance),
            Ordering::Equal => false,
        };
        let found = below.into_iter().chain(above).filter(roomy);
        found.map(move |bit| low + bit)
    }

    fn search(&mut self, from: [i32; 3], goal: [i32; 3]) -> Option<Vec<[i32; 3]>> {
        let score = |c: [i32; 3]| {
            (0..3)
                .map(|k| i64::from(c[k] - goal[k]).pow(2))
                .sum::<i64>()
        };
        let mut open = BinaryHeap::from([Reverse((score(from), 0, from))]);
        type Hasher = BuildHasherDefault<PointHasher>;
        // A cell as a tuple, whose axes hash a word each.
        type Point = (i32, i32, i32);
        let point = |[x, y, z]: [i32; 3]| (x, y, z);
        let mut came: HashMap<Point, (i64, [i32; 3]), Hasher> = HashMap::default();
        came.insert(point(from), (0, from));
        let mut closed: HashSet<Point, Hasher> = HashSet::default();
        while let Some(Reverse((_, cost, at))) = open.pop() {
            if !closed.insert(point(at)) {
                continue;
            }
            self.pops += 1;
            if at == goal {
                let (mut path, mut cell) = (vec![goal], goal);
                while cell != from {
                    cell = came[&point(cell)].1;
                    path.push(cell);
                }
                path.reverse();
                return Some(path);
            }
            if self.pops >= self.query.limit {
                break;
            }
            // How far up it may climb from here.
            let climb = self.free([at[0], at[1] + self.query.clearance, at[2]], self.query.up);
            for (dx, dz) in MOVES {
                for height in self.steps(at, [at[0] + dx, at[2] + dz], climb) {
                    let to = [at[0] + dx, height, at[2] + dz];
                    if closed.contains(&point(to)) {
                        continue;
                    }
                    let cost = cost + 1 + i64::from(height == at[1] + 1);
                    if came.get(&point(to)).is_none_or(|&(best, _)| best > cost) {
                        came.insert(point(to), (cost, at));
                        open.push(Reverse((cost + score(to), cost, to)));
                    }
                }
            }
        }
        None
    }
}

/// A world's A* pops for a tick (tuning's `walks.pops_per_tick`), served first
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
    /// tick past the pops held for those that have waited longer. `None` when it waits for the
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
    fn walk_routes_round_walls() {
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

        // Off a tower 40 high, past a wall on the line: by a drop that deep alone.
        let mut high = solid(Cells::default(), [-1, 1, -1], [1, 40, 1]);
        high = solid(high, [1, 41, 0], [1, 45, 0]);
        let deep = Query { down: 64, ..chase };
        assert!(!finds(&mut high, [0, 41, 0], [6, 1, 0], chase).0);
        let (found, pops) = finds(&mut high, [0, 41, 0], [6, 1, 0], deep);
        assert!(found && pops > 0, "off the tower: {pops}");
    }

    #[test]
    fn pops_serve_longest_wait_first() {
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
