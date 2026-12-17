//! The bedrock's top (notes/water/gap-1-5.md section 1): `y` 0 and 1 are bedrock in every column
//! and `y` 2 by its ground's rule, a family file's `shared.bedrock`; kind 35 lies on the top
//! bedrock cell, stone over it.

use serde::Deserialize;

use super::noise::simplex2;
use crate::worldgen::mix;

/// The grid the `simplex50` rule samples its noise on, in blocks, and the noise's scale.
const GRID: i32 = 4;
const SCALE: f32 = 50.0;

/// How a ground decides whether its bedrock reaches `y` 2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Bedrock {
    /// A seeded coin per column (ours): every ground no capture checked yet (plan Q6).
    #[default]
    Hash,
    /// `simplex2(x/50, z/50) ≥ 0` sampled on a 4-block world grid and interpolated bilinearly,
    /// every step in `f32`, no seed. OBSERVED on every flood ground: 99.997 to 99.999 % of the
    /// columns of 3 seeds, each miss within 1e-5 of the contour; the grid INFERRED, the server's
    /// interpolator with step 4 (step 2 or 8, or the noise read directly, fit worse).
    Simplex50,
}

impl Bedrock {
    /// Whether the bedrock of the block column `(x, z)` reaches `y` 2, `seed` the ground's.
    pub(crate) fn deep(self, seed: u64, x: i32, z: i32) -> bool {
        match self {
            // The sign extensions are the hash's own.
            Self::Hash => mix(seed ^ mix((x as u64) ^ mix(z as u64))) & 1 == 1,
            Self::Simplex50 => simplex50(x, z) >= 0.0,
        }
    }
}

/// The noise at the grid point `(i, j)`: `f32(simplex2(f32(4 i / 50), f32(4 j / 50)))`.
fn lattice(i: i32, j: i32) -> f32 {
    // Grid coordinates of a world are well within an f32's whole numbers.
    let at = |v: i32| f64::from((GRID * v) as f32 / SCALE);
    simplex2(at(i), at(j)) as f32
}

/// The `simplex50` rule's value at the block column `(x, z)`, in `f32` as the server works it.
pub(crate) fn simplex50(x: i32, z: i32) -> f32 {
    let (i, j) = (x >> 2, z >> 2);
    // 0 to 3 quarters: the conversions are exact.
    let fx = (x & 3) as f32 * 0.25;
    let fz = (z & 3) as f32 * 0.25;
    let (g00, g10) = (lattice(i, j), lattice(i + 1, j));
    let (g01, g11) = (lattice(i, j + 1), lattice(i + 1, j + 1));
    let a = g00 + (g10 - g00) * fx;
    let b = g01 + (g11 - g01) * fx;
    a + (b - a) * fz
}
