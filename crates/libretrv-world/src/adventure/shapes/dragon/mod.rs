//! The dragon family's shapes: the Dragonfire Peaks' three paths. None is a rolling heightfield.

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
    /// the dragon stone, plain stone in the wedge. Dirt where a liquid lies on it. In captures
    /// grass becomes dirt under anything.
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
