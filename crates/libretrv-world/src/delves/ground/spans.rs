//! Spans across the ground (D1b; gap-2-12 §1.3 and §1.5): the open runs of a block's cave air,
//! closed at both ends, that its coins, plants and decor stand at. A vertical span runs from a
//! floor (its bottom end) to a ceiling (its top end); about 11 % of them are kept (OBSERVED), each
//! listed in its column as anchor 7 at its top and 6 at its bottom. A horizontal span runs along x
//! or z from wall to wall; about 217 a block are kept (OBSERVED), both ends anchor 8. A column
//! lists its slot anchors, then the 7/6 pairs (7 first), then the 8 pairs (the larger x or z
//! first) (OBSERVED). The client reads no anchor: they keep the column bytes the capture's.
//!
//! A span lies in the cave and ends at solid cells: the void no room writes ([`VOID`]) is neither
//! (OBSERVED: every span end of the capture's 10 tiers stands on path or dirt or under dirt, none
//! beside void air).

use std::collections::HashMap;

use libretrv_content::kiwi::Anchor;
use serde::Deserialize;

use super::Dice;
use super::cells::listed;
use super::templates::{EDGE, Face};

/// dressing.yaml `spans`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct SpanRules {
    pub keep_vertical: f64,
    pub horizontal_per_block: u32,
    pub top_tag: u8,
    pub bottom_tag: u8,
    pub side_tag: u8,
}

/// What a block's kinds hold where no room writes a cell: the void between the rooms, air to the
/// client (data 1) but never the cave, so no span, coin or decor stands in it and none ends at it.
pub const VOID: u16 = u16::MAX;

/// Whether a cell of `kind` closes a span: neither cave air nor the void.
#[must_use]
pub fn solid(kind: u16) -> bool {
    kind != 0 && kind != VOID
}

/// A kept span: its two end cells, a vertical one's top then bottom, a horizontal one's larger
/// x or z then the smaller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    /// Its end cells.
    pub ends: [[i32; 3]; 2],
    /// Whether it runs along y.
    pub vertical: bool,
}

impl Span {
    /// The faces of the solid cells past its ends, in `ends`' order: a vertical span's ceiling (U)
    /// and floor (D); a horizontal one's walls, past the larger end +x (E) or +z (S) and past the
    /// smaller −x (W) or −z (N).
    #[must_use]
    pub fn walls(&self) -> [Face; 2] {
        if self.vertical {
            [Face::U, Face::D]
        } else if self.ends[0][0] != self.ends[1][0] {
            [Face::E, Face::W]
        } else {
            [Face::S, Face::N]
        }
    }
}

/// The kept spans of the block whose 64³ box starts at `origin`, its vertical ones then its
/// horizontal ones; `cells` gives the block's cell kinds (y, z, x order; 0 cave air, [`VOID`]
/// unwritten), `outside` the region's anywhere else, `dice` the draws.
#[must_use]
pub fn find(
    origin: [i32; 3],
    cells: &[u16],
    outside: &impl Fn([i32; 3]) -> u16,
    rules: &SpanRules,
    dice: &mut Dice,
) -> (Vec<Span>, Vec<Span>) {
    let [ox, oy, oz] = origin;
    let e = EDGE as usize;
    // The block's offsets: 0 to 63, exact as i32.
    let world = |x: usize, y: usize, z: usize| [ox + x as i32, oy + y as i32, oz + z as i32];
    // Past the block's face: the region's cell there, at offset -1 or 64 on one axis.
    let shut = |[x, y, z]: [i32; 3]| solid(outside([x, y, z]));
    let mut vertical = Vec::new();
    for x in 0..e {
        for z in 0..e {
            let mut y = 0;
            while y < e {
                if cells[(y * e + z) * e + x] != 0 {
                    y += 1;
                    continue;
                }
                let low = y;
                while y + 1 < e && cells[((y + 1) * e + z) * e + x] == 0 {
                    y += 1;
                }
                let high = y;
                y += 1;
                // Within the block a run ends at a cell that is not cave air: closed when solid.
                let [wx, wy, wz] = world(x, low, z);
                let floor = if low > 0 {
                    solid(cells[((low - 1) * e + z) * e + x])
                } else {
                    shut([wx, wy - 1, wz])
                };
                let ceiling = if high + 1 < e {
                    solid(cells[((high + 1) * e + z) * e + x])
                } else {
                    shut([wx, oy + EDGE, wz])
                };
                if floor && ceiling && dice.unit() < rules.keep_vertical {
                    vertical.push(Span {
                        ends: [world(x, high, z), world(x, low, z)],
                        vertical: true,
                    });
                }
            }
        }
    }
    // Every closed run along x and along z of two cells or more, then as many as the rule keeps.
    let mut runs = Vec::new();
    for axis in [0usize, 2] {
        for y in 0..e {
            for across in 0..e {
                // Cell t of the line: along x at z = across, or along z at x = across.
                let index = |t: usize| {
                    if axis == 0 {
                        (y * e + across) * e + t
                    } else {
                        (y * e + t) * e + across
                    }
                };
                let cell = |t: usize| {
                    if axis == 0 {
                        world(t, y, across)
                    } else {
                        world(across, y, t)
                    }
                };
                let mut t = 0;
                while t < e {
                    if cells[index(t)] != 0 {
                        t += 1;
                        continue;
                    }
                    let low = t;
                    while t + 1 < e && cells[index(t + 1)] == 0 {
                        t += 1;
                    }
                    let high = t;
                    t += 1;
                    if high == low {
                        continue;
                    }
                    let step = |[x, y, z]: [i32; 3], by: i32| {
                        if axis == 0 {
                            [x + by, y, z]
                        } else {
                            [x, y, z + by]
                        }
                    };
                    let first = if low > 0 {
                        solid(cells[index(low - 1)])
                    } else {
                        shut(step(cell(low), -1))
                    };
                    let last = if high + 1 < e {
                        solid(cells[index(high + 1)])
                    } else {
                        shut(step(cell(high), 1))
                    };
                    if first && last {
                        runs.push(Span {
                            ends: [cell(high), cell(low)],
                            vertical: false,
                        });
                    }
                }
            }
        }
    }
    let keep = (rules.horizontal_per_block as usize).min(runs.len());
    for k in 0..keep {
        let pick = k + dice.below((runs.len() - k) as u64) as usize;
        runs.swap(k, pick);
    }
    runs.truncate(keep);
    (vertical, runs)
}

/// The anchors of `spans` by the origin of the map column each end lies in, every column's in
/// the order it lists them: the vertical pairs (top first), then the horizontal ends (the larger
/// first), each in the order of `spans`.
#[must_use]
pub fn anchors(spans: &[Span], rules: &SpanRules) -> HashMap<[i32; 2], Vec<Anchor>> {
    let mut columns: HashMap<[i32; 2], Vec<Anchor>> = HashMap::new();
    let ordered = (spans.iter().filter(|span| span.vertical))
        .chain(spans.iter().filter(|span| !span.vertical));
    for span in ordered {
        let tags = if span.vertical {
            [rules.top_tag, rules.bottom_tag]
        } else {
            [rules.side_tag; 2]
        };
        for (end, tag) in span.ends.into_iter().zip(tags) {
            let origin = crate::columns::column_origin(end[0], end[2]);
            columns.entry(origin).or_default().push(listed(tag, end));
        }
    }
    columns
}
