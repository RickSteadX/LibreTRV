//! The walk of a tier region (D1a; gap-1-8 §3): the start at (0, 3, 0) exits E, block 1 is
//! (1, 3, 0), then 12 moves; the last block is the lair. A move goes straight on, turns, or goes
//! down; never up, never onto an earlier cell, never beside one but its predecessor (above and
//! below count), within the band, and never down or west into the lair. A walk that traps itself
//! is walked again.

use serde::Deserialize;

use super::Dice;
use super::templates::Face;

/// ground.yaml `walk`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct WalkRule {
    pub start: [i32; 3],
    pub moves: usize,
    pub straight: f64,
    pub turn: f64,
    pub down: f64,
    pub gy: [i32; 2],
    pub gx: [i32; 2],
    pub gz: [i32; 2],
    pub tries: u32,
}

/// A region's chain of grid cells (region frame): the start, the path blocks, the lair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chain {
    /// The cells in walk order.
    pub cells: Vec<[i32; 3]>,
    /// The move out of each cell but the last, through that face.
    pub moves: Vec<Face>,
}

impl Chain {
    /// The face block `i` is entered by (none for the start).
    #[must_use]
    pub fn inward(&self, i: usize) -> Option<Face> {
        i.checked_sub(1)
            .and_then(|j| self.moves.get(j))
            .map(|face| face.opposite())
    }

    /// The face block `i` is left by (none for the lair).
    #[must_use]
    pub fn out(&self, i: usize) -> Option<Face> {
        self.moves.get(i).copied()
    }
}

fn add(a: [i32; 3], b: [i32; 3]) -> [i32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// Whether `cell` may join `cells` after their last: in the band, new, and beside none of them but
/// the last.
fn free(rule: &WalkRule, cells: &[[i32; 3]], cell: [i32; 3]) -> bool {
    let [x, y, z] = cell;
    let within = |v: i32, [lo, hi]: [i32; 2]| (lo..=hi).contains(&v);
    if !(within(x, rule.gx) && within(y, rule.gy) && within(z, rule.gz)) {
        return false;
    }
    let Some((last, earlier)) = cells.split_last() else {
        return true;
    };
    let touches = |other: &[i32; 3]| {
        let d: i32 = (0..3).map(|i| (other[i] - cell[i]).abs()).sum();
        d <= 1
    };
    *last != cell && !earlier.iter().any(touches)
}

/// The chain of `rule` drawn with `dice`.
#[must_use]
pub fn walk(rule: &WalkRule, dice: &mut Dice) -> Chain {
    for _ in 0..rule.tries.max(1) {
        if let Some(chain) = try_walk(rule, dice) {
            return chain;
        }
    }
    // Never seen: a straight run east, then north into the lair.
    let mut cells = vec![rule.start];
    let mut moves = Vec::new();
    for k in 0..=rule.moves {
        let face = if k == rule.moves { Face::N } else { Face::E };
        let next = add(*cells.last().unwrap_or(&rule.start), face.step());
        cells.push(next);
        moves.push(face);
    }
    Chain { cells, moves }
}

/// One try: `None` when the walk traps itself.
fn try_walk(rule: &WalkRule, dice: &mut Dice) -> Option<Chain> {
    let mut cells = vec![rule.start, add(rule.start, Face::E.step())];
    let mut moves = vec![Face::E];
    let mut heading = Face::E;
    for m in 0..rule.moves {
        let last = m + 1 == rule.moves;
        let here = *cells.last()?;
        let side = rule.turn / 2.0;
        let options = [
            (heading, rule.straight),
            (heading.turned(), side),
            (heading.turned().turned().turned(), side),
            (Face::D, rule.down),
        ];
        let open: Vec<(Face, f64)> = options
            .into_iter()
            .filter(|&(face, _)| !(last && matches!(face, Face::D | Face::W)))
            .filter(|&(face, _)| free(rule, &cells, add(here, face.step())))
            .collect();
        let k = dice.weighted(&open)?;
        let face = open[k].0;
        cells.push(add(here, face.step()));
        moves.push(face);
        if face.is_side() {
            heading = face;
        }
    }
    Some(Chain { cells, moves })
}
