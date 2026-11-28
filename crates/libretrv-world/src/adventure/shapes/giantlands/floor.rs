//! The Sundered Uplands' floor (survey-giantlands-layers 2.4, 4.3): a smooth rolling field F0
//! about y 66 that the blend takes, dipped under each plate by the plate's thickness; bare
//! giantlands stone with blobs of other stone in it.

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use crate::adventure::shapes::Layers;
use crate::adventure::shapes::toolbox::{detmath, fbm::fbm};
use crate::worldgen::mix;

/// The salts of the floor's noises (ours).
const FIELD: u64 = 0xF_100A;
const PATCH: u64 = 0xF_100B_0000;
const DEPTH: u64 = 0xF_100C_0000;

/// The floor's field: `base + relief·fbm`, octaves of value noise from `wavelength` down.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Field {
    pub(super) base: f64,
    pub(super) relief: f64,
    pub(super) wavelength: f64,
    pub(super) octaves: u32,
    pub(super) gain: f64,
}

/// A blob of another stone in the floor: where a noise of `wavelength` runs over `level`, its
/// `cell` from the floor's top down `depth` blocks, or down the whole column without one.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Patch {
    #[serde(deserialize_with = "crate::adventure::yaml_cell")]
    pub(super) cell: Cell,
    pub(super) wavelength: f64,
    pub(super) level: f64,
    #[serde(default)]
    pub(super) depth: Option<Depth>,
}

/// How deep a patch runs: `median·exp(spread·n)`, `n` a noise of the patch's wavelength, so most
/// run a few blocks and a few run far down (OBSERVED: median 9, 90th percentile 57).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Depth {
    pub(super) median: f64,
    pub(super) spread: f64,
}

/// The floor of one row.
#[derive(Debug, Clone)]
pub(super) struct Floor {
    field: Field,
    patches: Vec<Patch>,
    stone: Cell,
    seed: u64,
}

impl Floor {
    pub(super) fn new(field: Field, patches: Vec<Patch>, stone: Cell, seed: u64) -> Self {
        Self {
            field,
            patches,
            stone,
            seed,
        }
    }

    /// F0's mean: the plateau's base.
    pub(super) fn base(&self) -> f64 {
        self.field.base
    }

    /// F0 at the block column `(x, z)`: the floor without its dips.
    pub(super) fn field(&self, x: i32, z: i32) -> f64 {
        let f = &self.field;
        let noise = fbm(
            mix(self.seed ^ FIELD),
            x,
            z,
            f.wavelength,
            f.octaves,
            f.gain,
        );
        f.base + f.relief * noise
    }

    /// The floor's layers at the block column `(x, z)`, its top at `height`: stone, or the
    /// first patch that holds it.
    pub(super) fn layers(&self, x: i32, z: i32, height: i32) -> Layers {
        for (index, patch) in self.patches.iter().enumerate() {
            let salt = index as u64;
            let noise = fbm(
                mix(self.seed ^ PATCH ^ salt),
                x,
                z,
                patch.wavelength,
                3,
                0.5,
            );
            if noise <= patch.level {
                continue;
            }
            let depth = match patch.depth {
                None => height,
                Some(depth) => {
                    let n = fbm(
                        mix(self.seed ^ DEPTH ^ salt),
                        x,
                        z,
                        patch.wavelength,
                        2,
                        0.5,
                    );
                    // Within the column: the conversion is exact.
                    (depth.median * detmath::exp(depth.spread * n)).round() as i32
                }
            };
            return Layers::plain(patch.cell, patch.cell, depth.max(1), self.stone);
        }
        Layers::plain(self.stone, self.stone, 1, self.stone)
    }
}
