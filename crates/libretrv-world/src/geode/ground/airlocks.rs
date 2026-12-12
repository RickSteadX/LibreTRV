//! The airlocks (G3; gen-a §5, install.md): the install's blueprints stamped on the main path's
//! tier steps and on each signed branch's junction face. A stamp turns about its origin cell,
//! (x, z) → (−z, x) a quarter, never mirrored; its cells take the stamp's high bits (an
//! airlock's bit 30, a rock's bit 29) and bits 27-28 = (v + b) mod 4, b = (4 − turns) mod 4
//! (OBSERVED: the LEDs' 0x48 on a tier step, the sign's 0x40 to 0x58, the rocks' 0x20 to 0x38).

use std::collections::HashMap;

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use super::kits::{CaveKits, Stamp};
use super::walk::{self, Layout};
use super::{CaveData, Put};
use crate::delves::ground::templates::Face;
use crate::geode::tiers::SLOT_EDGE;

/// cave_x.yaml `airlocks`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct AirlockData {
    pub tier: String,
    pub branch: String,
    pub bits: u32,
    pub tier_at: Place,
    pub branch_at: Place,
    pub src: String,
}

/// Where a stamp goes in its room: its origin cell and its quarter turns.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Place {
    pub origin: [i32; 3],
    pub turns: u32,
}

/// The cells of `stamp` with its origin at `origin`, turned `turns` quarters, their high bits
/// 29-31 `bits`.
pub fn place(
    stamp: &Stamp,
    origin: [i32; 3],
    turns: u32,
    bits: u32,
) -> impl Iterator<Item = ([i32; 3], Put)> + '_ {
    let b = (4 - turns % 4) % 4;
    stamp.cells.iter().map(move |(p, (kind, word), body)| {
        let ([x, y, z], kind, word) = (*p, *kind, *word);
        let (x, z) = (0..turns % 4).fold((x, z), |(x, z), _| (-z, x));
        let flags = word >> 24;
        let v = (flags >> 3) & 3;
        let hi = bits | (flags & 0x07) | (((v + b) & 3) << 3);
        let cell = Cell {
            kind,
            data: (word & 0x00FF_FFFF) | (hi << 24),
            light: 0,
        };
        let p = [origin[0] + x, origin[1] + y, origin[2] + z];
        (p, (cell, body.clone()))
    })
}

/// The cells of every airlock of `layout`, by world cell.
#[must_use]
pub fn stamp(layout: &Layout, data: &CaveData, kits: &CaveKits) -> HashMap<[i32; 3], Put> {
    let rule = &data.airlocks;
    let mut cells = HashMap::new();
    for airlock in &layout.airlocks {
        let (name, slot, Place { origin, turns }) = match airlock.tier {
            Some(tier) => (format!("{}{tier}", rule.tier), airlock.near, rule.tier_at),
            None => {
                // The +x place turned with the slot: one turn takes +x to +z.
                let t = (0..4)
                    .find(|&t| walk::turn(Face::E, t) == airlock.step)
                    .unwrap_or(0);
                let edge = SLOT_EDGE - 1;
                let [mut x, y, mut z] = rule.branch_at.origin;
                for _ in 0..t {
                    (x, z) = (edge - z, x);
                }
                let place = Place {
                    origin: [x, y, z],
                    turns: (rule.branch_at.turns + t) % 4,
                };
                let far = walk::next(airlock.near, airlock.step);
                (rule.branch.clone(), far, place)
            }
        };
        let Some(stamp) = kits.airlocks.get(&name) else {
            continue;
        };
        let at = [
            slot[0] * SLOT_EDGE + origin[0],
            slot[1] * SLOT_EDGE + origin[1],
            slot[2] * SLOT_EDGE + origin[2],
        ];
        cells.extend(place(stamp, at, turns, rule.bits));
    }
    cells
}
