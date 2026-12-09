//! Liquids in the ground (D1b; gap-1-8 §5.3, gap-2-5 §2.1): a tier's still sources on its tag-10
//! slots, flowed out before any column is sent, so the column bytes hold the 860-1,132 flowing
//! cells of its biome (OBSERVED). The flow is trvd's own rule (`crate::flow` module docs) run to
//! a budget: a cell takes the falling form under its liquid, else one level below its highest
//! side (a still side feeds 9, a falling one 8) down to the row's reach, and a side that pours
//! down feeds nothing sideways. Each source flows in turn, highest level first, until its share
//! of the biome's flowed count is laid (ours: the official sheets stop short of a settled flow,
//! levels 8-4 holding 98 % of them, OBSERVED). The biome's value bits ride every liquid cell
//! (Pirate's bit 5: still 32, flowing 33-40, falling 56; OBSERVED); a still source draws its
//! bits 27-28, a flowing cell has none (OBSERVED).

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
}

/// The flowing cells, `(cell, data word)`, that the still sources `sources` of `row` lay to its
/// budget, `open` saying where the liquid may run (cave air, not yet wet). The data words carry
/// the row's bits; a falling cell is `rules.falling | full`.
#[must_use]
pub fn flow(
    sources: &[[i32; 3]],
    row: &LiquidRow,
    sheet: Sheet,
    rules: &FlowRules,
    open: &impl Fn([i32; 3]) -> bool,
) -> Vec<([i32; 3], u32)> {
    // Per wet cell: its level (9 for a still source) and whether it falls.
    let mut wet: HashMap<[i32; 3], (u8, bool)> = sources.iter().map(|&p| (p, (9, false))).collect();
    let mut laid: Vec<([i32; 3], u32)> = Vec::new();
    // Each source's queue, (level, order, cell): the highest level first, then the earliest.
    let mut queues: Vec<BinaryHeap<(u8, u32, [i32; 3])>> = (sources.iter())
        .map(|&p| BinaryHeap::from([(9u8, u32::MAX, p)]))
        .collect();
    let mut order = 0u32;
    // Rounds: each source flows to its share of what is left, a source short of room passing
    // the rest to the others in the next round.
    loop {
        let before = laid.len();
        let mut active = queues.iter().filter(|queue| !queue.is_empty()).count();
        for queue in &mut queues {
            if queue.is_empty() {
                continue;
            }
            let left = (row.flowed as usize).saturating_sub(laid.len());
            let budget = left.div_ceil(active.max(1));
            active -= 1;
            let mut this = 0;
            while this < budget {
                let Some((level, _, at)) = queue.pop() else {
                    break;
                };
                let falling = wet.get(&at).is_some_and(|&(_, falls)| falls);
                let below = [at[0], at[1] - 1, at[2]];
                let mut news: Vec<([i32; 3], u8, bool)> = Vec::new();
                if sheet.falls && !wet.contains_key(&below) && open(below) {
                    news.push((below, rules.full, true));
                } else if sheet.falls && wet.contains_key(&below) && level < 9 {
                    // A flowing cell over its liquid pours on.
                } else {
                    let feed = if falling { rules.full } else { level };
                    let next = feed.saturating_sub(1);
                    if next >= sheet.lowest.max(1) {
                        for [dx, dz] in [[1, 0], [-1, 0], [0, 1], [0, -1]] {
                            let side = [at[0] + dx, at[1], at[2] + dz];
                            if !wet.contains_key(&side) && open(side) {
                                news.push((side, next, false));
                            }
                        }
                    }
                }
                let mut short = false;
                for (p, level, falls) in news {
                    if this >= budget {
                        short = true;
                        break;
                    }
                    wet.insert(p, (level, falls));
                    let word = if !sheet.levels {
                        row.bits
                    } else if falls {
                        row.bits | rules.falling | u32::from(rules.full)
                    } else {
                        row.bits | u32::from(level)
                    };
                    laid.push((p, word));
                    this += 1;
                    order += 1;
                    queue.push((if falls { rules.full } else { level }, u32::MAX - order, p));
                }
                if short {
                    // Looked at again in a later round, for the sides it did not lay.
                    queue.push((level, u32::MAX - order, at));
                }
            }
        }
        if laid.len() == before || laid.len() >= row.flowed as usize {
            break;
        }
    }
    laid
}
