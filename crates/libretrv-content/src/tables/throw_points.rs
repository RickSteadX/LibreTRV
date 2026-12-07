//! Where each class's throws leave its model: the skeleton's [`THROW_BONE`] at rest, the first
//! frame of [`REST_STATE`] (a skeleton's bind pose may be in other units: the bard's is 100 times
//! larger, OBSERVED), and in the release pose, the first frame of [`THROW_STATE`]
//! (docs/research/strikes.md section 6). The client throws from that bone under the player's world
//! matrix (FACT `FUN_140765830`); the frame is the model's own, as in `super::swing`: y up, +z the
//! facing, +x the thrower's left, one model unit one block before the player's scale.

use std::collections::BTreeMap;

use crate::{Error, Install};

use super::class_look;
use super::swing::class_rig;

/// The bone a throw leaves from (FACT `FUN_140765830`).
pub const THROW_BONE: &str = "VFX_spawn";

/// The animation state whose first frame is the rest pose (OBSERVED: every class's bone stands
/// there as in its other animations but the throws).
pub const REST_STATE: &str = "idle";

/// The animation state whose first frame is the release pose (OBSERVED: it equals the hold pose
/// in every class).
pub const THROW_STATE: &str = "throw_end";

/// Where a class with no entry throws from: the bone's rest, and its release pose, in 13 of the 18
/// classes (OBSERVED, 103-457).
pub const DEFAULT_THROW_POINT: [f32; 3] = [0.0, 1.0, 1.5];

/// One class's throw bone, in its model's frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThrowPoint {
    /// At rest: where a moving thrower's throw leaves (OBSERVED, the rig's lancer).
    pub rest: [f32; 3],
    /// In the release pose: where a standing thrower's throw leaves (OBSERVED, as `rest`'s).
    pub release: [f32; 3],
}

impl Default for ThrowPoint {
    fn default() -> Self {
        Self {
            rest: DEFAULT_THROW_POINT,
            release: DEFAULT_THROW_POINT,
        }
    }
}

/// Every class's [`ThrowPoint`], by class file stem, and a conveyance form's look's, by the look's
/// prefab ([`ThrowPoints::insert_look`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ThrowPoints {
    by_class: BTreeMap<String, ThrowPoint>,
    by_look: BTreeMap<String, ThrowPoint>,
}

impl ThrowPoints {
    /// The throw bone of the class `stem`; the default for a class with none.
    #[must_use]
    pub fn get(&self, stem: &str) -> ThrowPoint {
        self.by_class.get(stem).copied().unwrap_or_default()
    }

    /// The throw bone of the look at `look`, a conveyance form's ([`ThrowPoints::insert_look`]).
    #[must_use]
    pub fn look(&self, look: &str) -> Option<ThrowPoint> {
        self.by_look.get(look).copied()
    }

    /// This table with `point` for the look at the prefab `look`.
    pub fn insert_look(&mut self, look: &str, point: ThrowPoint) {
        self.by_look.insert(look.to_owned(), point);
    }

    /// Reads, for every class prefab, its skeleton's [`THROW_BONE`] at the start of its animation
    /// set's [`REST_STATE`] and [`THROW_STATE`], each its first variant ([`ThrowPoints::of_rig`]).
    /// A class whose skeleton cannot be read, lacks the bone or has no rest state keeps the
    /// default.
    ///
    /// # Errors
    ///
    /// [`Error`] when an archive entry cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        let mut by_class = BTreeMap::new();
        for (entry, data) in install.scan(install.entries("prefabs/class/*.binfab")?) {
            let Some(look) = class_look(&data?) else {
                continue;
            };
            let Some(Some(point)) = Self::of_rig(install, &look.skeleton, &look.animation_set)
            else {
                continue;
            };
            let stem = entry.name().strip_suffix(".binfab").unwrap_or(entry.name());
            by_class.insert(stem.to_owned(), point);
        }
        Ok(Self {
            by_class,
            by_look: BTreeMap::new(),
        })
    }

    /// The [`THROW_BONE`] of the skeleton and animation set (under `models/`) at the start of the
    /// set's [`REST_STATE`] and [`THROW_STATE`], each its first variant, one with no throw state
    /// throwing from its rest pose: `Some(None)` when the skeleton lacks the bone, `None` when the
    /// rig cannot be read or has no rest state.
    #[must_use]
    pub fn of_rig(install: &Install, skeleton: &str, set: &str) -> Option<Option<ThrowPoint>> {
        let rig = class_rig(install, skeleton, set).ok()?;
        let Some(bone) = rig.skeleton.bone(THROW_BONE) else {
            return Some(None);
        };
        let at = |state: &str| Some(rig.first_pose(install, state)?[bone].translation());
        let rest = at(REST_STATE)?;
        let release = at(THROW_STATE).unwrap_or(rest);
        Some(Some(ThrowPoint { rest, release }))
    }
}

impl FromIterator<(String, ThrowPoint)> for ThrowPoints {
    /// The table of these classes' points, by class file stem.
    fn from_iter<I: IntoIterator<Item = (String, ThrowPoint)>>(points: I) -> Self {
        Self {
            by_class: points.into_iter().collect(),
            by_look: BTreeMap::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_installs_throw_points() {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            return;
        };
        let points = ThrowPoints::load(&Install::open(root).unwrap()).unwrap();
        let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-3);
        // OBSERVED, 103-457 (the rig read the same at the client's throws).
        let ice = points.get("icemage");
        assert!(near(ice.rest, DEFAULT_THROW_POINT) && near(ice.release, DEFAULT_THROW_POINT));
        let bard = points.get("bard");
        assert!(near(bard.rest, DEFAULT_THROW_POINT), "{bard:?}");
        let lancer = points.get("lunarlancer");
        assert!(near(lancer.rest, DEFAULT_THROW_POINT), "{lancer:?}");
        assert!(near(lancer.release, [-0.456, 1.921, -0.664]), "{lancer:?}");
    }
}
