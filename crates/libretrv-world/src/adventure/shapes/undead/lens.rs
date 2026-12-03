//! The Cursed Vale's cave band (survey-undead 1.3 and 3.4): flat-floored halls and passages in
//! one band, their floor near y 58 and their ceiling following the ground, in networks along the
//! zero lines of a noise (`|f| < width`) inside regions a slower noise gates (about half the
//! land). Near their walls they thin to a lens about y 67.5, so the walls are near vertical;
//! under the high tablelands the floor rises a little. Where a third noise runs high the band
//! opens to the sky ([`Mouths`]). Seed-free, at absolute block positions, as the official caves
//! are.

use serde::Deserialize;

use super::Fbm;
use crate::adventure::shapes::toolbox::contour;
use crate::worldgen::smoothstep;

/// The steepest the passages' noise runs, in its units a block (ours: over its two octaves at a
/// wavelength of 96, with room to spare): how far past a passage a ramp may reach is worked out
/// from it before the noise's gradient is.
const STEEPEST: f64 = 0.08;

/// Where the noise `fbm` runs over `level`.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Gate {
    fbm: Fbm,
    level: f64,
}

/// Where `|fbm|` runs under `width`: the passages along its zero lines.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Passages {
    fbm: Fbm,
    width: f64,
}

/// The floor's `y`: `round(base + amp · noise)`, lifted by `lift[1]` a block of the top over
/// `lift[0]`.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Floor {
    base: f64,
    noise: Fbm,
    amp: f64,
    lift: [f64; 2],
}

/// The ground over the ceiling, in blocks: `slope · (top − from)` within `least` and `most`, give
/// or take `amp · noise`.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Roof {
    from: f64,
    slope: f64,
    least: f64,
    most: f64,
    noise: Fbm,
    amp: f64,
}

/// The cave mouths (survey-undead 1.4): where `fbm` runs over `level` (fully `ramp` over it) the
/// band opens to the sky along its passages, as pits whose floor is the cave's. Their roof thins
/// to a `lip` of cells before it opens, so a pit's edge overhangs; on one side of a passage it
/// opens less (`undercut`), so the roof's edge stands there over the cave running on under it,
/// and on the other side the ground falls to the pit's floor as a ramp of `slope`, its top
/// `overhang` blocks under the lip of the ground over it.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Mouths {
    fbm: Fbm,
    level: f64,
    ramp: f64,
    /// The opening's strength (0 to 1) past which the roof is gone, and the share of it past
    /// which the roof thins.
    open: f64,
    thin: f64,
    lip: f64,
    undercut: f64,
    slope: f64,
    overhang: f64,
}

/// The lens (a row's `params.lens`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Lens {
    gate: Gate,
    passages: Passages,
    /// The share of its full height a void reaches `e` blocks from its plan's edge:
    /// `min(1, (e + wall[0]) / wall[1])`.
    wall: [f64; 2],
    /// The `y` a thin void is centred on, and how far over it a full one may reach.
    centre: f64,
    upper: f64,
    floor: Floor,
    roof: Roof,
    mouths: Mouths,
}

/// A column's void: its `floor` (the top of the ground under it) and `ceiling` (the lowest cell
/// of the ground over it); air between them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Void {
    pub(super) floor: i32,
    pub(super) ceiling: i32,
}

/// What the lens makes of a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Cave {
    /// Solid ground under its top.
    None,
    /// A void under its roof.
    Closed(Void),
    /// The ground lowered to this height: a mouth's floor or its ramp.
    Lowered(i32),
}

impl Lens {
    /// The lens under the block column `(x, z)`, its top at `top`; `fade()` (0 to 1) thins its
    /// voids toward a border as toward a wall, and closes its mouths there.
    pub(super) fn at(&self, x: i32, z: i32, top: i32, fade: impl FnOnce() -> f64) -> Cave {
        let (px, pz) = (f64::from(x), f64::from(z));
        let Gate { fbm: gate, level } = &self.gate;
        let g = gate.at(px, pz) - level;
        if g <= 0.0 {
            return Cave::None;
        }
        let Passages {
            fbm: passages,
            width,
        } = &self.passages;
        let f = passages.at(px, pz);
        let mouths = &self.mouths;
        let inside = f.abs() < *width;
        let reach = STEEPEST * (f64::from(top) - self.centre).max(0.0) / mouths.slope;
        if !inside && (f < 0.0 || f - width >= reach) {
            return Cave::None;
        }
        let open = smoothstep((mouths.fbm.at(px, pz) - mouths.level) / mouths.ramp);
        if !inside && open <= 0.0 {
            return Cave::None;
        }
        // Blocks to the plan's edge: to the nearer of the gate's and the passage's.
        let across = |fbm: &Fbm, value: f64, n: f64| {
            let gradient = [fbm.at(px + 1.0, pz) - value, fbm.at(px, pz + 1.0) - value];
            contour::distance(n, gradient)
        };
        let fade = fade();
        let floor = self.floor(x, z, top);
        if !inside {
            // The ramp down to a mouth, on its passage's open side.
            let lowest = self.void_floor(floor, self.wall[0] / self.wall[1]);
            let out = across(passages, f, f - width);
            let lift = (1.0 - open * fade / mouths.open).max(0.0) * f64::from(top - lowest);
            let ramp = f64::from(lowest) + mouths.slope * out + lift;
            let under = f64::from(top) - mouths.lip;
            // Between the floor and the top: the conversions are exact.
            return if ramp + mouths.slope * mouths.overhang < under {
                Cave::Lowered(ramp.round() as i32)
            } else if ramp + 2.0 < under {
                Cave::Closed(Void {
                    floor: ramp.round() as i32,
                    ceiling: under.round() as i32 + 1,
                })
            } else {
                Cave::None
            };
        }
        let e = across(passages, f, width - f.abs()).min(across(gate, g + level, g));
        let k = ((e + self.wall[0]) / self.wall[1]).min(1.0) * fade;
        let Roof {
            from,
            slope,
            least,
            most,
            noise,
            amp,
        } = &self.roof;
        let roof = (slope * (f64::from(top) - from)).clamp(*least, *most) + amp * noise.at(px, pz);
        // The mouth's strength here, less on its passage's undercut side; the roof thins to the
        // lip as it nears the opening.
        let side = (1.0 - mouths.undercut * (1.0 - f / width) / 2.0) * open * fade;
        let thinned = smoothstep((side / mouths.open - mouths.thin) / (1.0 - mouths.thin));
        let roof = roof + thinned * (mouths.lip - roof);
        let upper = self.upper + thinned * (f64::from(top) - self.centre);
        let high = (f64::from(top) - roof).min(self.centre + k * upper);
        // Within the column: the conversion is exact.
        let void = Void {
            floor: self.void_floor(floor, k),
            ceiling: high.round() as i32,
        };
        if void.ceiling - void.floor < 2 {
            Cave::None
        } else if side >= mouths.open {
            Cave::Lowered(void.floor)
        } else {
            Cave::Closed(void)
        }
    }

    /// The floor's `y` under the block column `(x, z)`, its top at `top`, void or not.
    fn floor(&self, x: i32, z: i32, top: i32) -> i32 {
        let Floor {
            base,
            noise,
            amp,
            lift,
        } = &self.floor;
        let rise = (lift[1] * (f64::from(top) - lift[0])).max(0.0);
        let level = base + amp * noise.at(f64::from(x), f64::from(z));
        // Near the base: the conversion is exact.
        (level.round() + rise.round()) as i32
    }

    /// A void's floor where it reaches `k` of its full height, over the lens's `floor`: the lens
    /// about its centre thinned toward its walls.
    fn void_floor(&self, floor: i32, k: f64) -> i32 {
        let low = self.centre - k * (self.centre - f64::from(floor) + 1.0);
        // Near the centre: the conversion is exact.
        floor.max(low.round() as i32)
    }
}
