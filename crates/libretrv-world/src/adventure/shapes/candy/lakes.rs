//! The Cocoa Craters' chocolate lakes and frosting (survey-candy 2.3, 4.5.3 and 4.5.4).
//!
//! A lake is a carve: where its field passes its level, everything from the chocolate's `y` 100 up
//! to a void top `T` (108 at the rim, up to 113 inward) is taken out of the ground, and the cell
//! at 100 is still chocolate. Where the ground stands no higher than `T` the lake lies open, its
//! banks the plain's vertical walls; where it stands higher (the plateaus) a roof stays over the
//! chocolate, an overhanging rim. The ground keeps its strata, soil and frosting as before the
//! carve, so a lake's bed is the dirt or the strata the column held at 99.
//!
//! Frosting is one colour cell on the grass of the high ground, in patches: where it lies, more of
//! the ground is frosted the higher it stands, up to about two thirds of the highest.

use serde::Deserialize;

use super::heights::Noise;

/// The salts of the lakes' and the frosting's noises (ours).
const LAKES: u64 = 0xCA4F_0001;
const FROSTING: u64 = 0xCA4F_0002;

/// The lakes (a row's `params.lakes`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Lakes {
    /// Lakes where `field` passes `level`.
    pub(super) field: Noise,
    pub(super) level: f64,
    /// The chocolate's `y`, one cell deep.
    pub(super) surface: i32,
    /// The void's top: `void` at the rim, one higher for every `deepen` the field runs over its
    /// level, at most `most` higher.
    pub(super) void: i32,
    deepen: f64,
    pub(super) most: i32,
    /// How far from another zone's warped outline and from the plateau a lake reaches its full
    /// size, in blocks: none touches either.
    pub(super) fade: f64,
}

impl Lakes {
    /// The lake field at `(x, z)`.
    pub(super) fn field_at(&self, seed: u64, x: f64, z: f64) -> f64 {
        self.field.at(seed, LAKES, x, z)
    }

    /// The void's top over a column whose field is `l`, `fade` 0 at another zone's outline or the
    /// plateau to 1 from `fade` blocks off; `None` where no lake lies. Toward the outline the
    /// level rises, so a lake shrinks away from it rather than being cut by it.
    pub(super) fn void_at(&self, l: f64, fade: f64) -> Option<i32> {
        let level = self.level + (1.0 - fade) * self.field.amp;
        if l <= level {
            return None;
        }
        // A handful of steps: the conversion is exact.
        let steps = ((l - self.level) / self.deepen).floor() as i32;
        Some(self.void + steps.min(self.most))
    }
}

/// The frosting (a row's `params.frosting`): on grass at `from + noise` (rounded) or higher, where
/// that lies no higher than `top`: the patches where it lies over `top` hold none at any height
/// (OBSERVED: by the grass's `y` the share rises from 3 % at 110 to 68 % at 118, and stays there).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Frosting {
    from: f64,
    noise: Noise,
    top: f64,
}

impl Frosting {
    /// Whether the grass at `height` of the block column `(x, z)` is frosted.
    pub(super) fn on(&self, seed: u64, x: i32, z: i32, height: i32) -> bool {
        let from = self.from
            + self
                .noise
                .at(seed, FROSTING, f64::from(x), f64::from(z))
                .round();
        from <= self.top && f64::from(height) >= from
    }
}
