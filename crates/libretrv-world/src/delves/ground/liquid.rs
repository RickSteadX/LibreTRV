//! Liquids in the ground (D1b; gap-1-8 §5.3, gap-2-5 §2.1): a tier's still sources on its tag-10
//! slots, flowed to rest before any column is sent, as the official server sends them (OBSERVED,
//! the capture's 10 tiers):
//! - Each source stands alone in a pool sunk one cell into the floor: no two tag-10 slots lie
//!   within 4 cells of each other, no still cell has a still side, every level-8 cell has exactly
//!   one still side, and the pools are one layer deep (Pirate 24: 44 pools of 5-58 cells, 38 with
//!   one source, 6 with two).
//! - The pools are full: a flowing cell beside cave air at its own height is a level-1 end, or
//!   pours down where the air has none under it (Pirate 0 of 974 sheet cells of level 2-8 beside
//!   dry floor, Graveyard 0 of 1,047). So the flow ran to rest; the flowed counts (860-1,132 a
//!   tier) are what the pools hold, not a cap.
//!
//! The flow is trvd's own rule (`crate::flow` module docs), each cell at its highest form: the
//! falling form under its liquid; the still form between two still sides with no open air under
//! it (it never happens here: the slots lie too far apart); else one level below its highest side
//! (a still side feeds 9, a falling one 8) down to the row's reach. A side that pours down feeds
//! nothing sideways. A source lays at most dressing.yaml's `most` cells (ours, over the capture's
//! largest pool, 62 cells a source), which only trvd's own rooms reach: they sink no pool, so a
//! sheet would run over the floor. A liquid whose bits make it stand (honey) lays nothing. The
//! biome's value bits ride every liquid cell (Pirate's bit 5: still 32, flowing 33-40, falling 56;
//! OBSERVED); a still source draws its bits 27-28, a flowing cell has none, and a still cell under
//! its liquid takes bit 4 (OBSERVED: Pirate's one source under a fall, 0x30).

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use serde::Deserialize;

/// A biome row's `liquid`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct LiquidRow {
    pub still: u16,
    pub flowing: u16,
    #[serde(default)]
    pub bits: u32,
    /// The flowing cells a tier of the biome held in the capture (OBSERVED; a twin's for a
    /// placeholder): what its pools hold flowed to rest, checked by the tests, never a cap.
    pub flowed: u32,
    #[serde(default)]
    pub glow: u32,
}

/// dressing.yaml `liquid`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct FlowRules {
    pub falling: u32,
    pub full: u8,
    pub covered: u32,
    pub most: usize,
}

/// How a liquid's sheet runs (data/liquids.yaml's row of its kinds).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sheet {
    /// Its lowest flowing level, 9 less its reach.
    pub lowest: u8,
    /// Whether a flowing cell's data word carries its level.
    pub levels: bool,
    /// Whether it falls.
    pub falls: bool,
    /// The value bits that make a cell of it stand, feeding no flow (honey's).
    pub stands: u32,
}

/// A wet cell's form.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Form {
    /// Flowing at its level.
    Flowing(u8),
    /// Falling: fed from above.
    Falling,
    /// Still: a source, or a cell between two still sides.
    Still,
}

impl Form {
    /// The level it feeds its sides with.
    fn feed(self, full: u8) -> u8 {
        match self {
            Self::Flowing(level) => level,
            Self::Falling => full,
            Self::Still => 9,
        }
    }
}

/// What the sources lay.
#[derive(Debug, Default, PartialEq)]
pub struct Flowed {
    /// The cells laid, `(cell, kind, data word)`, in the order first laid: flowing and falling
    /// cells of the row's flowing kind, still cells (between two still sides) of its still kind.
    pub cells: Vec<([i32; 3], u16, u32)>,
    /// The sources a liquid lies on, which take `rules.covered`.
    pub covered: Vec<[i32; 3]>,
}

/// The cells the still sources `sources` of `row` lay, flowed to rest (module docs), `open` saying
/// where the liquid may run (cave air, not yet wet).
#[must_use]
pub fn flow(
    sources: &[[i32; 3]],
    row: &LiquidRow,
    sheet: Sheet,
    rules: &FlowRules,
    open: &impl Fn([i32; 3]) -> bool,
) -> Flowed {
    if row.bits & sheet.stands != 0 {
        return Flowed::default();
    }
    // Per wet cell: its form and the source that first wet it.
    let mut wet: HashMap<[i32; 3], (Form, usize)> = (sources.iter().enumerate())
        .map(|(k, &p)| (p, (Form::Still, k)))
        .collect();
    let mut order: Vec<[i32; 3]> = Vec::new();
    let mut laid = vec![0usize; sources.len()];
    // (feed, form, first come, cell): the highest feed first, then the earliest.
    let mut queue: BinaryHeap<(u8, Form, Reverse<u32>, [i32; 3])> = BinaryHeap::new();
    let mut count = 0u32;
    for &p in sources {
        queue.push((9, Form::Still, Reverse(count), p));
        count += 1;
    }
    let still_sides = |wet: &HashMap<[i32; 3], (Form, usize)>, [x, y, z]: [i32; 3]| {
        SIDES
            .iter()
            .filter(|[dx, dz]| matches!(wet.get(&[x + dx, y, z + dz]), Some((Form::Still, _))))
            .count()
    };
    while let Some((_, form, _, at)) = queue.pop() {
        let Some(&(now, owner)) = wet.get(&at) else {
            continue;
        };
        if now != form {
            // Raised since it was queued.
            continue;
        }
        let below = [at[0], at[1] - 1, at[2]];
        let mut news: Vec<([i32; 3], Form)> = Vec::new();
        match wet.get(&below) {
            None if sheet.falls && open(below) => news.push((below, Form::Falling)),
            Some(&(under, _)) if sheet.falls && form != Form::Still => {
                // A flowing cell over its liquid pours on, feeding nothing sideways; the cell it
                // pours on falls.
                if under < Form::Falling {
                    news.push((below, Form::Falling));
                }
            }
            _ => {
                let next = form.feed(rules.full).saturating_sub(1);
                for [dx, dz] in SIDES {
                    let side = [at[0] + dx, at[1], at[2] + dz];
                    let was = wet.get(&side).map(|&(form, _)| form);
                    if was.is_none() && !open(side) {
                        continue;
                    }
                    let side_below = [side[0], side[1] - 1, side[2]];
                    let held = wet.contains_key(&side_below) || !open(side_below);
                    let to = if held && still_sides(&wet, side) >= 2 {
                        Form::Still
                    } else if next >= sheet.lowest.max(1) {
                        Form::Flowing(next)
                    } else {
                        continue;
                    };
                    if was.is_none_or(|was| was < to) {
                        news.push((side, to));
                    }
                }
            }
        }
        for (p, to) in news {
            let first = !wet.contains_key(&p);
            if first {
                if laid[owner] >= rules.most {
                    continue;
                }
                laid[owner] += 1;
                order.push(p);
            }
            let keep = wet.get(&p).map_or(owner, |&(_, k)| k);
            wet.insert(p, (to, keep));
            queue.push((to.feed(rules.full), to, Reverse(count), p));
            count += 1;
        }
    }
    let word = |form: Form| match form {
        _ if !sheet.levels => row.bits,
        Form::Falling => row.bits | rules.falling | u32::from(rules.full),
        Form::Flowing(level) => row.bits | u32::from(level),
        Form::Still => row.bits,
    };
    let cells = (order.iter())
        .map(|&p| {
            let form = wet[&p].0;
            let kind = if form == Form::Still {
                row.still
            } else {
                row.flowing
            };
            (p, kind, word(form))
        })
        .collect();
    let covered = (sources.iter())
        .filter(|&&[x, y, z]| wet.contains_key(&[x, y + 1, z]))
        .copied()
        .collect();
    Flowed { cells, covered }
}

/// The four sides, +x, −x, +z, −z.
const SIDES: [[i32; 2]; 4] = [[1, 0], [-1, 0], [0, 1], [0, -1]];

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use super::*;

    /// Pirate's row: water with bit 5.
    fn pirate() -> LiquidRow {
        LiquidRow {
            still: 19,
            flowing: 65,
            bits: 32,
            flowed: 1004,
            glow: 0,
        }
    }

    fn rules(most: usize) -> FlowRules {
        FlowRules {
            falling: 16,
            full: 8,
            covered: 16,
            most,
        }
    }

    const WATER: Sheet = Sheet {
        lowest: 1,
        levels: true,
        falls: true,
        stands: 0,
    };

    /// The cells laid, by cell: (kind, data).
    fn by_cell(flowed: &Flowed) -> HashMap<[i32; 3], (u16, u32)> {
        (flowed.cells.iter())
            .map(|&(p, kind, word)| (p, (kind, word)))
            .collect()
    }

    /// The owner's "liquid pools are not filled": the official pools are sunk one cell into the
    /// floor, one source each, and flowed to rest (OBSERVED, module docs). A pool fills to its
    /// walls whatever its size, each cell one level below its highest side, the bits on every
    /// cell; two sources two apart make the cell between them still (the live flow's rule, which
    /// no delve slot pair is near enough for); a pool on open floor stops at the guard; a fall
    /// lands and spreads, and a source under it takes bit 4; honey lays nothing.
    #[test]
    fn a_sunk_pool_fills_to_its_walls_and_the_other_rules_hold() {
        // A pool 1 × 12 at y 10 from x 0 to 11, the source at x 0: 11 cells, 8 down to 1, then
        // the wall at x 12 (no level 0 laid).
        let pool: HashSet<[i32; 3]> = (0..13).map(|x| [x, 10, 0]).collect();
        let open = |p: [i32; 3]| pool.contains(&p) && p[0] != 12;
        let flowed = flow(&[[0, 10, 0]], &pirate(), WATER, &rules(64), &open);
        let laid = by_cell(&flowed);
        assert_eq!(laid.len(), 8, "levels 8 to 1");
        for x in 1..=8 {
            assert_eq!(laid[&[x, 10, 0]], (65, 32 | (9 - x) as u32), "x {x}");
        }
        // A 5 × 5 basin, the source in a corner: every cell wet, the far corner at 9 − 8 = 1.
        let basin = |p: [i32; 3]| p[1] == 10 && (0..5).contains(&p[0]) && (0..5).contains(&p[2]);
        let laid = by_cell(&flow(&[[0, 10, 0]], &pirate(), WATER, &rules(64), &basin));
        assert_eq!(laid.len(), 24, "the whole basin but the source");
        assert_eq!(laid[&[4, 10, 4]], (65, 32 | 1));
        assert_eq!(laid[&[1, 10, 1]], (65, 32 | 7));
        // Two sources two apart: the cell between them still, its sides fed 9.
        let row = |p: [i32; 3]| p[1] == 10 && p[2] == 0 && (-6..9).contains(&p[0]);
        let laid = by_cell(&flow(
            &[[0, 10, 0], [2, 10, 0]],
            &pirate(),
            WATER,
            &rules(64),
            &row,
        ));
        assert_eq!(laid[&[1, 10, 0]], (19, 32));
        assert_eq!(laid[&[3, 10, 0]], (65, 32 | 8));
        // Open floor: the guard stops each source's sheet.
        let floor = |p: [i32; 3]| p[1] == 10;
        let laid = flow(&[[0, 10, 0]], &pirate(), WATER, &rules(64), &floor);
        assert_eq!(laid.cells.len(), 64);
        // A ledge: the source at x 0 by a drop at x 2 to a floor at y 6; the fall lands and
        // spreads at 7, and a source under the fall is covered.
        let ledge = |p: [i32; 3]| matches!(p, [0..=1, 10, 0] | [2, 7..=10, 0] | [2..=6, 6, 0]);
        let flowed = flow(
            &[[0, 10, 0], [4, 6, 0]],
            &pirate(),
            WATER,
            &rules(64),
            &ledge,
        );
        let laid = by_cell(&flowed);
        assert_eq!(laid[&[2, 10, 0]], (65, 32 | 7));
        for y in 6..10 {
            assert_eq!(laid[&[2, y, 0]], (65, 32 | 16 | 8), "y {y}");
        }
        assert_eq!(laid[&[3, 6, 0]], (65, 32 | 8), "fed by the source");
        assert!(flowed.covered.is_empty());
        let over = |p: [i32; 3]| matches!(p, [0, 11..=12, 0] | [1, 12, 0]);
        let flowed = flow(
            &[[1, 12, 0], [0, 10, 0]],
            &pirate(),
            WATER,
            &rules(64),
            &over,
        );
        assert_eq!(flowed.covered, vec![[0, 10, 0]]);
        // Honey stands: nothing.
        let honey = LiquidRow {
            still: 80,
            flowing: 81,
            bits: 32,
            flowed: 0,
            glow: 0,
        };
        let stands = Sheet {
            stands: 0x20,
            ..WATER
        };
        assert_eq!(
            flow(&[[0, 10, 0]], &honey, stands, &rules(64), &floor),
            Flowed::default()
        );
    }
}
