//! The Peaceful Hills' cave lens (survey-peaceful 1.3, 1.4 and 4.2-4.3): one flat void under the
//! hills, its floor clamped at y 58/59 and its ceiling following the surface, in large regions
//! stretched east-west; where it would reach the sky, or a second field lifts it high, it opens
//! into a dell. Seed-free, at absolute block coordinates, as the official caves are (OBSERVED: at
//! the same place in two worlds whose surfaces lay a few blocks apart).

use serde::Deserialize;

use crate::adventure::shapes::toolbox::{detmath, noise::simplex2};

/// One octave of the exe's 2D simplex, `amp · simplex2((x + offset) / scale)` on each axis.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Octave {
    pub(super) scale: [f64; 2],
    pub(super) offset: [f64; 2],
    #[serde(default = "one")]
    pub(super) amp: f64,
}

fn one() -> f64 {
    1.0
}

impl Octave {
    /// Its value at the block column `(x, z)`.
    pub(super) fn at(&self, x: i32, z: i32) -> f64 {
        let ([sx, sz], [ox, oz]) = (self.scale, self.offset);
        self.amp * simplex2((f64::from(x) + ox) / sx, (f64::from(z) + oz) / sz)
    }
}

/// What lifts the lens: `amp · max(0, octave − level)` blocks. Past `open` the void opens where
/// the lens has grown to `gate` of its full height, so closed lens rims a dell as cave mouths.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Lift {
    amp: f64,
    octave: Octave,
    level: f64,
    open: f64,
    gate: f64,
}

/// The floor's clamp: `base + floor(lead + octave)`.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Clamp {
    base: f64,
    lead: f64,
    octave: Octave,
}

/// The lens (a row's `params.lens`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Lens {
    /// The regions: the lens lies where the octaves' sum runs over `level`, which falls by `rise`
    /// a block of surface over `mid`, so that more of the high ground than the low holds it.
    field: Vec<Octave>,
    level: f64,
    rise: f64,
    /// How far over the level the lens reaches its full half height, and the power it eases in by.
    ramp: f64,
    power: f64,
    /// Its half height at full, and an octave that wobbles it.
    half: f64,
    jitter: Octave,
    /// Its centre's `y` under a surface at `mid`, and how much of the surface's rise over `mid`
    /// it follows.
    centre: f64,
    mid: f64,
    follow: f64,
    lift: Lift,
    floor: Clamp,
}

/// The lens at a block column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Void {
    /// Solid ground.
    None,
    /// Air from `floor` to `ceiling` under the surface.
    Closed { floor: i32, ceiling: i32 },
    /// A dell: the void reaches the sky, the column's top its floor's cell under `floor`.
    Open { floor: i32 },
}

impl Lens {
    /// The lens under the block column `(x, z)`, its surface at `top`.
    pub(super) fn at(&self, x: i32, z: i32, top: i32) -> Void {
        let m: f64 = self.field.iter().map(|octave| octave.at(x, z)).sum();
        let level = self.level - self.rise * (f64::from(top) - self.mid);
        if m <= level {
            return Void::None;
        }
        let k = detmath::pow(((m - level) / self.ramp).min(1.0), self.power);
        let half = self.half * k + self.jitter.at(x, z);
        let lift = self.lift.amp * (self.lift.octave.at(x, z) - self.lift.level).max(0.0);
        let centre = self.centre + lift + self.follow * (f64::from(top) - self.mid);
        let clamp = self.floor.base + (self.floor.lead + self.floor.octave.at(x, z)).floor();
        let floor = clamp.max((centre - half + 0.5).floor());
        let ceiling = (centre + half).floor();
        let top = f64::from(top);
        if ceiling < floor || floor > top || floor < 1.0 {
            return Void::None;
        }
        // Whole numbers within the column (the floor at least 1, at most the top): the
        // conversions are exact.
        let floor = floor as i32;
        if (lift > self.lift.open && k >= self.lift.gate) || ceiling >= top {
            Void::Open { floor }
        } else {
            Void::Closed {
                floor,
                ceiling: ceiling as i32,
            }
        }
    }
}
