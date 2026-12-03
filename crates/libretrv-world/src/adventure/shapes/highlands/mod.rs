//! The highlands family's shapes (design wg2 section 5, survey-highlands section 4): two paths
//! that share a palette and nothing else.
//! - `rolling_band` ([`rolling`]), the Medieval Highlands (biome/highlands02, the Novice
//!   highlands): smooth rolling ground, skewed up, over a flat-floored cave band at y 72 to 90
//!   that regions switch on and off, its roof held under the surface.
//! - `hexfjord` ([`fjord`]), Frigga's Fjord (biome/highlands_oxbow): a flat plain at 110 to 112,
//!   uplands of flat-topped hexagonal columns whose offsets grow with their height, and rivers
//!   at a fixed water level in vaulted channels, tunnels under the uplands.
//!
//! Both take the soil tree (grass one cell, dirt to the tree's depth, stone), no wedge (their
//! stone is 3:0 already) and no tunnels.

mod fjord;
mod rolling;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use libretrv_content::kiwi::Cell;

use super::data::Soil;
use super::toolbox::soil;
use super::{Build, Layers, Shape};
use crate::adventure::SEA_LEVEL;
use crate::worlds::BiomeGen;

/// Its version in the profile id: a change of this module's code bumps it.
pub(crate) const VERSION: u32 = 1;

/// The shape its row `build.row` names.
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    match build.row.shape.as_str() {
        "rolling_band" => Ok(Arc::new(rolling::Rolling::new(build)?)),
        "hexfjord" => Ok(Arc::new(fjord::Fjord::new(build)?)),
        other => Err(format!("{}: no highlands shape named {other}", build.key)),
    }
}

/// The highlands' cells: grass over dirt over stone (the install's natural blocks), the dirt as
/// deep as the soil tree says.
#[derive(Debug, Clone, Copy)]
struct Ground {
    grass: Cell,
    dirt: Cell,
    stone: Cell,
    soil: Soil,
}

impl Ground {
    fn of(build: &Build) -> Result<Self, String> {
        let BiomeGen { ground, .. } = build.biome;
        if build.row.soil == Soil::Legacy {
            return Err(format!("{}: the highlands take the soil tree", build.key));
        }
        Ok(Self {
            grass: ground.surface,
            dirt: ground.soil,
            stone: ground.stone,
            soil: build.row.soil,
        })
    }

    /// The first stone's depth under the top of the block column `(x, z)`.
    fn depth(&self, x: i32, z: i32) -> i32 {
        // Soil::Legacy is refused when the shape is built.
        soil::depth(self.soil, x, z).unwrap_or(1)
    }

    /// The column's cells under a top at `height` with its liquid's top at `water`: grass, the
    /// tree's dirt, stone; a bed under the water shows its dirt, dry ground under the sea's level
    /// its stone, as the legacy ground's (OBSERVED, docs/worldgen.md section 6).
    fn layers(&self, x: i32, z: i32, height: i32, water: i32) -> Layers {
        let depth = self.depth(x, z);
        if height < water {
            Layers::plain(self.dirt, self.dirt, depth, self.stone)
        } else if height < SEA_LEVEL {
            Layers::plain(self.stone, self.stone, depth, self.stone)
        } else {
            Layers::plain(self.grass, self.dirt, depth, self.stone)
        }
    }

    /// The cells of a river's bed at `height`, carved down from a top at `uncarved`: dirt down to
    /// `deep + 1` (OBSERVED: the shallow beds are dirt to y 101, survey-highlands 2.2), or as deep
    /// as the uncarved column's soil reaches; stone under it.
    fn carved(&self, x: i32, z: i32, uncarved: i32, height: i32, deep: i32) -> Layers {
        let left = (self.depth(x, z) - (uncarved - height)).max(height - deep);
        if left > 0 {
            Layers::plain(self.dirt, self.dirt, left, self.stone)
        } else {
            Layers::plain(self.stone, self.stone, 1, self.stone)
        }
    }
}

/// `Σ weight · v_k(wavelength)` over `octaves` (`[weight, wavelength]`), octave `k` its own
/// lattice of `seed`'s value noise: the survey's fitted sums (amplitudes in blocks, not
/// normalised).
fn octaves(seed: u64, octaves: &[[f64; 2]], x: f64, z: f64) -> f64 {
    (octaves.iter().enumerate())
        .map(|(k, &[weight, wave])| {
            // At most a handful of octaves: the conversion is exact.
            weight * crate::worldgen::value_noise(seed, k as u32, x, z, wave)
        })
        .sum()
}
