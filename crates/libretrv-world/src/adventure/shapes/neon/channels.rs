//! The plasma channels (survey-neoncity 2.4 and 4.3): a lattice of lines in world coordinates,
//! the same in every world, whose edges are on or off whole.
//!
//! - A block column lies on a line of `x` where `16 x mod 425` is in 80 to 132 (OBSERVED: the
//!   fitted period 26.55 to 26.58 blocks and centre phase 6.0 to 7.2 in all four worlds, both
//!   axes, negative coordinates alike; 99 % of the still plasma on it), so the lines are 3 or 4
//!   wide, and alike for `z`.
//! - An edge, a line's run between two crossings, is on at a chance of about a half, each by an
//!   unseeded draw of its own (OBSERVED: P(on) 0.48 to 0.54, the next edge on a line independent,
//!   the edges shared by two worlds agreeing 90 to 100 %). A crossing none of whose four edges
//!   drew on takes one of them, so few crossings stand alone (OBSERVED: 1 % of them against 7 %
//!   at independent edges).
//! - A crossing's square is wet where any of its edges is on: a dead end holds it.

use serde::Deserialize;

use crate::worldgen::mix;

/// The salt of the edges' draws, no world's seed: the network is the same in every world.
const EDGES: u64 = 0x0E0_C1A7_0001;

/// The channels (data/shapes/neon.yaml `channels`).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Channels {
    /// The lattice's period in sixteenths of a block.
    period: i64,
    /// The band of each period that lies on a line, in sixteenths: `16 c mod period` in it.
    wet: [i64; 2],
    /// An edge's chance to be on.
    on: f64,
}

/// An edge: a line of `x` (along `z`) or of `z` (along `x`), its index and the run's: the index
/// of the crossing line before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Edge {
    AlongZ { line: i64, run: i64 },
    AlongX { line: i64, run: i64 },
}

impl Channels {
    /// Whether the block column `(x, z)` holds still plasma.
    pub(super) fn wet(&self, x: i32, z: i32) -> bool {
        match (self.line(x), self.line(z)) {
            (Some(i), None) => self.edge_on(Edge::AlongZ {
                line: i,
                run: self.run(z),
            }),
            (None, Some(j)) => self.edge_on(Edge::AlongX {
                line: j,
                run: self.run(x),
            }),
            (Some(i), Some(j)) => Self::crossing(i, j).iter().any(|&edge| self.edge_on(edge)),
            (None, None) => false,
        }
    }

    /// Whether the coordinate `c` lies on the line `run(c)`.
    fn line(&self, c: i32) -> Option<i64> {
        let u = 16 * i64::from(c) - self.wet[0];
        (u.rem_euclid(self.period) <= self.wet[1] - self.wet[0]).then(|| u.div_euclid(self.period))
    }

    /// The line at or before the coordinate `c`.
    fn run(&self, c: i32) -> i64 {
        (16 * i64::from(c) - self.wet[0]).div_euclid(self.period)
    }

    /// The four edges of the crossing of the line `i` of `x` with the line `j` of `z`.
    fn crossing(i: i64, j: i64) -> [Edge; 4] {
        [
            Edge::AlongZ { line: i, run: j },
            Edge::AlongZ {
                line: i,
                run: j - 1,
            },
            Edge::AlongX { line: j, run: i },
            Edge::AlongX {
                line: j,
                run: i - 1,
            },
        ]
    }

    /// The two crossings `edge` joins.
    fn ends(edge: Edge) -> [[i64; 2]; 2] {
        match edge {
            Edge::AlongZ { line, run } => [[line, run], [line, run + 1]],
            Edge::AlongX { line, run } => [[run, line], [run + 1, line]],
        }
    }

    /// Whether `edge` is on: by its own draw, or taken by a crossing it ends that drew none.
    fn edge_on(&self, edge: Edge) -> bool {
        self.drawn(edge)
            || Self::ends(edge).into_iter().any(|[i, j]| {
                let four = Self::crossing(i, j);
                !four.iter().any(|&other| self.drawn(other)) && four[Self::pick(i, j)] == edge
            })
    }

    /// Whether `edge` draws on.
    fn drawn(&self, edge: Edge) -> bool {
        let (kind, line, run) = match edge {
            Edge::AlongZ { line, run } => (1u64, line, run),
            Edge::AlongX { line, run } => (2u64, line, run),
        };
        // The two's complement bits of the indices.
        let word = mix(EDGES ^ mix(kind ^ mix(line as u64 ^ mix(run as u64))));
        ((word >> 11) as f64 / (1u64 << 53) as f64) < self.on
    }

    /// Which of its four edges a lone crossing takes.
    fn pick(i: i64, j: i64) -> usize {
        // Below 4: the conversion is exact.
        (mix(EDGES ^ 3 ^ mix(i as u64 ^ mix(j as u64))) % 4) as usize
    }
}
