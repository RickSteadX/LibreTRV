//! The dragon family's shapes: the Dragonfire Peaks' three paths (design wg2 section 5,
//! survey-dragon section 7). None is a rolling heightfield:
//! - `ember`, the Blazing Emberlands (biome/dragon01): a near-flat grass plain cut by a network of
//!   lava channels at a fixed level, and hexagonal stone pillars on a lattice that repeats every
//!   100 blocks ([`ember`]);
//! - `teeth`, Dragon's Teeth (biome/dragon02, and trvd's own recipes' dragon zones): a faceted
//!   plain with stone hills, a dark colour-block cover by height with spikes on it, single lava
//!   springs on the hills and cave lenses under the plain ([`teeth`]);
//! - `volcanic`, the Volcanic Fields (biome/dragon03): a faceted crust with ridges over a cavern
//!   whose flat floor carries the same lava channels as a groove at a fixed height, a tunnel
//!   where it runs through solid ground; where the floor rises the crust ends in an overhang
//!   ([`volcanic`]).
//!
//! The soil is the tree's, grass one cell over dirt, and the dragon stone turns to plain stone
//! in the hex-border wedge (design wg2 2.1, 2.2). No tunnels and no water of their own: their
//! liquid is lava, still at its fixed levels; S's load settle (flow.rs) runs it over lower
//! ground as the official's arrives already flowed. Every number is fitted to the capture's
//! statistics (OBSERVED), not to the official node trees, which are unknown.

mod ember;
mod relief;
mod teeth;
#[cfg(test)]
mod tests;
mod volcanic;

use std::sync::Arc;

use libretrv_content::kiwi::Cell;

use super::data::{Soil, Wedge};
use super::toolbox::{soil, wedge};
use super::{Build, ComposeAt, Layers, Shape};

/// Its version in the profile id: a change of this module's code bumps it.
pub(crate) const VERSION: u32 = 2;

/// The shape its row `build.row` names.
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    match build.row.shape.as_str() {
        "ember" => Ok(Arc::new(ember::Ember::new(build)?)),
        "teeth" => Ok(Arc::new(teeth::Teeth::new(build)?)),
        "volcanic" => Ok(Arc::new(volcanic::Volcanic::new(build)?)),
        other => Err(format!("{}: no dragon shape named {other}", build.key)),
    }
}

/// The dragon ground's cells and its soil and wedge rules.
#[derive(Debug, Clone, Copy)]
struct Ground {
    grass: Cell,
    dirt: Cell,
    stone: Cell,
    soil: Soil,
    wedge: Option<Wedge>,
    /// The wedge's seed, the same on both sides of a border.
    world: u64,
}

impl Ground {
    fn of(build: &Build) -> Result<Self, String> {
        if build.row.soil == Soil::Legacy {
            return Err(format!(
                "{}: the dragon paths take the soil tree",
                build.key
            ));
        }
        let ground = &build.biome.ground;
        Ok(Self {
            grass: ground.surface,
            dirt: ground.soil,
            stone: ground.stone,
            soil: build.row.soil,
            wedge: build.row.wedge,
            world: build.seeds.world,
        })
    }

    /// The first stone's depth under the top of the block column `(x, z)`.
    fn depth(&self, x: i32, z: i32) -> i32 {
        // Soil::Legacy is refused when the shape is built.
        soil::depth(self.soil, x, z).unwrap_or(1)
    }

    /// The cells of the column `at` under a top at its height: grass over the tree's dirt over
    /// the dragon stone, plain stone in the wedge; dirt where a liquid lies on it (OBSERVED:
    /// grass becomes dirt under anything, survey 2).
    fn layers(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        let depth = self.depth(at.x, at.z);
        let surface = if at.height < at.water {
            self.dirt
        } else {
            self.grass
        };
        let mut layers = Layers::plain(surface, self.dirt, depth, self.stone);
        if let Some(rule) = &self.wedge {
            layers.alt[0] = wedge::of(at, rule, self.world, depth);
        }
        layers
    }
}
