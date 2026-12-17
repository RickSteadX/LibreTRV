//! A ground's height-banded caps with noisy cuts (notes/water/gap-2-7.md section 4): its top's
//! cell switches where the top crosses a line `T + amp · simplex2` of the family's `shared.cuts`,
//! one seeded noise for every line of the world. OBSERVED lines: highlands and highlands_sh's
//! grass at 119 ± 4, undead_sh's at 118.5, fae's near 150, highlands' sand at 102.5 ± 1; their
//! agreement falls from 0.94 at a block apart to chance by 16 to 32, and no seed-free simplex
//! fits. INFERRED: a simplex at scale 24 to 32 with seed-drawn offsets.

use serde::Deserialize;

use super::noise::simplex2;
use crate::worldgen::mix;

/// The salt of the cuts' offsets (ours).
const OFFSET_SALT: u64 = 0xCA95_C075;

/// The span the seeded offsets are drawn in, in blocks (ours).
const OFFSET_SPAN: u64 = 1 << 16;

/// A family file's `shared.cuts`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CutsRow {
    /// The noise's scale, in blocks.
    scale: f64,
    /// How far it moves a line, in blocks.
    amp: f64,
    /// Whether its offsets come from the world's seed.
    seeded: bool,
    #[serde(rename = "src")]
    _src: String,
}

/// The noisy lines of a world.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Cuts {
    scale: f64,
    amp: f64,
    offset: [f64; 2],
}

impl Cuts {
    /// The cuts of `row` in the world whose family seed is `seed`.
    ///
    /// # Errors
    ///
    /// When the scale is not positive or the amplitude negative.
    pub(crate) fn new(row: &CutsRow, seed: u64) -> Result<Self, String> {
        if !(row.scale > 0.0 && row.amp >= 0.0) {
            return Err("cuts: a positive scale and an amplitude of 0 or more".to_owned());
        }
        let offset = |axis: u64| {
            // Under 2^16: the conversion is exact.
            if row.seeded {
                (mix(seed ^ mix(OFFSET_SALT ^ axis)) % OFFSET_SPAN) as f64
            } else {
                0.0
            }
        };
        Ok(Self {
            scale: row.scale,
            amp: row.amp,
            offset: [offset(0), offset(1)],
        })
    }

    /// The line of the threshold `t` at the block column `(x, z)`.
    pub(crate) fn line(&self, t: f64, x: i32, z: i32) -> f64 {
        let at = |v: i32, offset: f64| (f64::from(v) + offset) / self.scale;
        t + self.amp * simplex2(at(x, self.offset[0]), at(z, self.offset[1]))
    }
}
