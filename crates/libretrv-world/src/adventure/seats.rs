//! The levels of a block column (design wg2 3.5), in two forms. Whatever plans (dungeons'
//! floors and lairs, lots, shrines) reads [`AdventureGround::levels_planned`], from the column's
//! `Natural` alone: planning runs lazily while the ground is read, and a planner that read the
//! profile would recurse through the floors it is planning (profile -> floors -> the hex's
//! dungeons -> their ground -> profile). Whatever stands on the ground once planned (spawner,
//! harvest, decorations, ore) reads [`AdventureGround::levels`], the profile's, floors included.

use super::AdventureGround;
use super::shapes::Levels;

impl AdventureGround {
    /// The block column `(x, z)`'s levels as planners read them: its shape's plan height and
    /// upper top ([`super::shapes::Shape::plan_height`], [`super::shapes::Shape::upper`]).
    pub(crate) fn levels_planned(&self, x: i32, z: i32) -> Levels {
        let natural = self.natural_at(x, z);
        let shape = self.shape_of(natural.zone);
        Levels {
            base: shape.plan_height(&natural),
            upper: shape.upper(&natural),
        }
    }

    /// The block column `(x, z)`'s levels as they stand: its height with the floors and the top
    /// of its highest level run (a slab, a canopy).
    pub(crate) fn levels(&self, x: i32, z: i32) -> Levels {
        let profile = self.profile_alone(x, z);
        Levels {
            base: profile.height,
            upper: profile.layers.upper_top(),
        }
    }
}
