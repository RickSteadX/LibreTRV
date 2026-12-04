//! The Primal Preserve's canopy (survey-dino 2.2, 4.6): its floor raised, kind 30 from `over[0]`
//! to `over[1]` blocks over each column's floor, so it follows every bump, dip and border ramp of
//! the floor with the same air under it everywhere; pockets carved out of it where the exe's 3D
//! simplex, stretched flat, passes `level`. No noise holes: only decorations pierce it.

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use super::super::Add;
use super::super::toolbox::noise::simplex3;
use crate::adventure::solid;
use crate::worldgen::mix;

/// The salt of the carve's offset (ours: whether the official carve is seeded is UNKNOWN, survey
/// 2.3).
const CARVE: u64 = 0xD140_0000_0000_0010;

/// A row's `canopy` block.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CanopyRow {
    /// Its kind and value.
    cell: [u16; 2],
    /// Its lowest and highest cell over the floor.
    over: [i32; 2],
    /// The carve's scale across and up, in blocks.
    scale: [f64; 2],
    level: f64,
}

/// The canopy of a world.
#[derive(Debug, Clone, Copy)]
pub(super) struct Canopy {
    row: CanopyRow,
    cell: Cell,
    offset: [f64; 3],
}

impl Canopy {
    pub(super) fn new(row: CanopyRow, seed: u64) -> Result<Self, String> {
        let [low, high] = row.over;
        if low < 1 || high < low || high - low >= 16 {
            return Err("canopy: over within 16 cells, over the floor".to_owned());
        }
        let word = mix(seed ^ CARVE);
        // 16 bits each: the conversions are exact.
        let along = |bits: u64| f64::from((bits & 0xFFFF) as u16) - 32_768.0;
        Ok(Self {
            row,
            cell: solid(row.cell[0], u32::from(row.cell[1])),
            offset: [along(word), along(word >> 16), along(word >> 32)],
        })
    }

    /// Its highest cell over the floor.
    pub(super) fn top(&self) -> i32 {
        self.row.over[1]
    }

    /// Its run over the block column `(x, z)` whose floor lies at `floor`: a `level` run from its
    /// lowest cell left to its highest, the carve's cells between them air; none where the carve
    /// takes every cell.
    pub(super) fn run(&self, x: i32, z: i32, floor: i32) -> Option<Add> {
        let [low, high] = self.row.over.map(|over| floor + over);
        let [across, up] = self.row.scale;
        let [ox, oy, oz] = self.offset;
        let (fx, fz) = ((f64::from(x) + ox) / across, (f64::from(z) + oz) / across);
        let mut holes: u16 = 0;
        for y in low..=high {
            if simplex3(fx, (f64::from(y) + oy) / up, fz) > self.row.level {
                holes |= 1 << (y - low);
            }
        }
        let cells = high - low + 1;
        // Within 16 cells: the conversions are exact.
        let solid = !holes & ((1u32 << cells) - 1) as u16;
        if solid == 0 {
            return None;
        }
        let (first, last) = (solid.trailing_zeros(), 15 - solid.leading_zeros());
        let mut add = Add::of(low + first as i32, low + last as i32, self.cell, true)?;
        add.holes = holes >> first;
        Some(add)
    }
}
