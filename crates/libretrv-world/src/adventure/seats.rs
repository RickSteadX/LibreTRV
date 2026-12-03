//! The levels of a block column (design wg2 3.5), in two forms. Whatever plans (dungeons'
//! floors and lairs, lots, shrines) reads [`AdventureGround::levels_planned`], from the column's
//! `Natural` alone: planning runs lazily while the ground is read, and a planner that read the
//! profile would recurse through the floors it is planning (profile -> floors -> the hex's
//! dungeons -> their ground -> profile). Whatever stands on the ground once planned (spawner,
//! harvest, decorations, ore) reads [`AdventureGround::levels`], the profile's, floors included.
//!
//! On a column of two levels (the Sundered Uplands' floor and plates, a canopy over a forest
//! floor, a cavern floor under a crust) each of those picks one: the levels that suit it, rising
//! ([`Levels::tops`]), one of them by a draw ([`chosen`]). Where one level suits, the draw is not
//! read, so a column of one level stands everything where it stood before the levels.

use super::shapes::{Level, Levels};
use super::{AdventureGround, Profile};
use crate::worldgen::mix;

/// A top that bodies, plants or ore nodes stand on: the `y` of its top cell and its level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Top {
    pub(crate) y: i32,
    pub(crate) level: Level,
    /// A floor under the column's ground (a cavern's under a crust), with ground over it.
    pub(crate) covered: bool,
}

impl Top {
    /// Whether it is the ground's own top, open to the sky: the top a liquid lies over and a
    /// cave's mouth opens.
    pub(crate) fn open_ground(&self) -> bool {
        self.level == Level::Base && !self.covered
    }
}

impl Levels {
    /// Its tops, rising: its lower level's floor, its ground's top, its upper level's top.
    pub(crate) fn tops(self) -> impl Iterator<Item = Top> {
        let lower = self.lower.map(|y| Top {
            y,
            level: Level::Base,
            covered: true,
        });
        let base = Top {
            y: self.base,
            level: Level::Base,
            covered: false,
        };
        let upper = (self.upper).filter(|&y| y > self.base).map(|y| Top {
            y,
            level: Level::Upper,
            covered: false,
        });
        lower.into_iter().chain([base]).chain(upper)
    }
}

/// One of `tops` that `fits`, `draw` choosing evenly among those that do; none where none does.
/// Where one fits, it, whatever the draw.
pub(crate) fn chosen(
    tops: impl IntoIterator<Item = Top>,
    draw: u64,
    fits: impl Fn(&Top) -> bool,
) -> Option<Top> {
    let mut fitting = [None; 3];
    let mut count = 0;
    for top in tops.into_iter().filter(fits).take(fitting.len()) {
        fitting[count] = Some(top);
        count += 1;
    }
    match count {
        0 => None,
        1 => fitting[0],
        // At most 3: the conversions are exact.
        _ => fitting[(draw % count as u64) as usize],
    }
}

impl Profile {
    /// Its levels as plants and ore stand on them: its height and its shape's upper level's top
    /// ([`Profile::upper`], not a legacy canopy's); no lower floor, as a cavern's floor takes the
    /// cave plants and the floor ore.
    pub(super) fn levels(&self) -> Levels {
        Levels {
            base: self.height,
            upper: self.upper(),
            lower: None,
        }
    }
}

impl AdventureGround {
    /// The block column `(x, z)`'s levels as planners read them: its shape's plan height, upper
    /// top and lower floor ([`super::shapes::Shape::plan_height`],
    /// [`super::shapes::Shape::upper`], [`super::shapes::Shape::lower`]).
    pub(crate) fn levels_planned(&self, x: i32, z: i32) -> Levels {
        let natural = self.natural_at(x, z);
        let shape = self.shape_of(natural.zone);
        Levels {
            base: shape.plan_height(&natural),
            upper: shape.upper(&natural),
            lower: shape.lower(&natural),
        }
    }

    /// The block column `(x, z)`'s levels as they stand: its height with the floors, the top of
    /// its highest level run (a slab, a canopy) and its lower level's floor.
    pub(crate) fn levels(&self, x: i32, z: i32) -> Levels {
        let profile = self.profile_alone(x, z);
        Levels {
            base: profile.height,
            upper: profile.layers.upper_top(),
            lower: self.lower_of(&profile, x, z),
        }
    }

    /// The floor of the lower level of the column of `profile` at `(x, z)`, where its shape gives
    /// it one: its highest void band's floor, while a band is left there (none under a dungeon,
    /// a lot or a floor that lowered the column; design wg2 3.4).
    pub(super) fn lower_of(&self, profile: &Profile, x: i32, z: i32) -> Option<i32> {
        let natural = self.natural_at(x, z);
        self.shape_of(natural.zone).lower(&natural)?;
        (profile.layers.air_bands())
            .map(|band| i32::from(band.low) - 1)
            .max()
    }

    /// The draw that picks a level of the block column `(x, z)` for what has no draw of its own
    /// (a spawn point's spot): the world's, the column's and `salt`'s.
    pub(crate) fn level_draw(&self, x: i32, z: i32, salt: u64) -> u64 {
        mix(self.seed ^ mix(0x1E7E_1500 ^ salt ^ mix((x as u64) ^ mix(z as u64))))
    }
}

#[cfg(test)]
#[path = "seats_tests.rs"]
mod tests;
