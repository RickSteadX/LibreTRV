//! The dry ground of both paths (survey-spires 5.1): a level noise picks one of a few flat levels
//! for every column. Under `bands.floor` it stands on the floor, exactly flat (spires01's plain
//! at 60, spires02's basins at 61); over the next `bands.ramp` it rises to the terrace (66) on a
//! ramp that eases out at the top; on to `bands.terrace` it stands on the terrace, exactly flat;
//! past it a steep wall over `bands.wall` lifts it to the upland, a base with cone domes on top
//! that fade in over `bands.cones`. The highest domes are cut flat at `cap.to`.

use serde::Deserialize;

use super::Fractal;
use crate::adventure::shapes::toolbox::detmath::turn;
use crate::worldgen::{mix, smoothstep};

/// The salts of its noises and lattice (ours).
const LEVEL: u64 = 0x5E_1E7E_0001;
const UPLAND: u64 = 0x5E_1E7E_0002;
const CONES: u64 = 0x5E_1E7E_0003;

/// How far a cone's point strays from its square's centre: 0.15 to 0.85 of the square (survey
/// 5.1).
const CONE_JITTER: f64 = 0.7;

/// A row's dry ground (data/shapes/spires.yaml `params`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Levels {
    /// The floor's exact `y`: spires01's plain, spires02's basins.
    pub(super) floor: f64,
    /// The terrace's exact `y`.
    terrace: f64,
    /// The level noise.
    level: Fractal,
    bands: Bands,
    upland: Upland,
    cones: Cones,
    cap: Cap,
}

/// Where the level noise changes level (survey 5.1's `a`, `da`, `b`, `db`, `dd`): the floor
/// under `floor`, the ramp over the next `ramp`, the terrace to `terrace`, the wall over the
/// next `wall`, the cones fading in over the `cones` after it.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bands {
    floor: f64,
    ramp: f64,
    terrace: f64,
    wall: f64,
    cones: f64,
}

/// The upland's base under its cones: `base` plus `relief` blocks of a fractal at `wave`.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Upland {
    base: f64,
    #[serde(default)]
    relief: f64,
    #[serde(default)]
    noise: Option<Fractal>,
}

/// Cone domes (survey 5.1, the exe's `bomb` of cones): at most one per square of a lattice of
/// `cell`, kept at the rate `keep`; its radius `r` drawn uniform in `radius`, its peak in `height`
/// eased by `skew` (uniform at 0, more low cones and a few tall ones toward 1), its outline an
/// ellipse of axis ratio uniform in `aspect` (the same area as the circle of `r`) in any
/// direction. Its value is `peak · ease(t, bowl)`, `t` = `1 − d / r`, `d` the elliptic distance:
/// a straight cone at `bowl` 0, hollow flanks (gentle feet, a steep tip) toward 1. The domes'
/// value is the highest cone's.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cones {
    cell: i32,
    keep: f64,
    radius: [f64; 2],
    height: [f64; 2],
    aspect: [f64; 2],
    #[serde(default)]
    skew: f64,
    #[serde(default)]
    bowl: f64,
}

/// The highest domes cut flat: `from` and over stands at `to`.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cap {
    from: f64,
    to: f64,
}

impl Levels {
    /// The dry height of the block column `(x, z)`, before the blend and rounding; `seed` the
    /// row key's.
    pub(super) fn height(&self, seed: u64, x: i32, z: i32) -> f64 {
        let (fx, fz) = (f64::from(x), f64::from(z));
        let n = self.level.at(seed, LEVEL, fx, fz);
        let b = &self.bands;
        let h = if n < b.floor {
            self.floor
        } else if n < b.floor + b.ramp {
            let t = 1.0 - (n - b.floor) / b.ramp;
            self.floor + (self.terrace - self.floor) * (1.0 - t * t)
        } else if n < b.terrace {
            self.terrace
        } else {
            let rise = n - b.terrace;
            let wall = smoothstep(rise / b.wall);
            let fade = smoothstep((rise - b.wall) / b.cones);
            let mut upland = self.upland.base;
            if let Some(noise) = &self.upland.noise {
                upland += self.upland.relief * fade * noise.at(seed, UPLAND, fx, fz);
            }
            if fade > 0.0 {
                upland += fade * self.cones.at(seed, x, z);
            }
            self.terrace + (upland - self.terrace) * wall
        };
        if h >= self.cap.from { self.cap.to } else { h }
    }

    /// The highest `y` its ground reaches.
    pub(super) fn ceiling(&self) -> f64 {
        let upland = self.upland.base + self.upland.relief + self.cones.height[1];
        upland.min(self.cap.from).max(self.cap.to)
    }
}

impl Cones {
    /// The longest a cone reaches from its point, in blocks.
    fn reach(&self) -> f64 {
        self.radius[1] * self.aspect[1].sqrt()
    }

    /// The domes' value at the block column `(x, z)`: the highest cone over it, 0 where none.
    /// A square's draws come from one hash of it, so the squares too far for their cone to reach
    /// cost one hash each.
    fn at(&self, seed: u64, x: i32, z: i32) -> f64 {
        let salt = mix(seed ^ CONES);
        let side = f64::from(self.cell);
        let p = [f64::from(x) + 0.5, f64::from(z) + 0.5];
        let reach = self.reach();
        // A few dozen blocks: the conversion is exact.
        let span = reach.ceil() as i32;
        let (i0, i1) = (
            (x - span).div_euclid(self.cell),
            (x + span).div_euclid(self.cell),
        );
        let (j0, j1) = (
            (z - span).div_euclid(self.cell),
            (z + span).div_euclid(self.cell),
        );
        let mut best: f64 = 0.0;
        for i in i0..=i1 {
            // The two's complement bits of the square's indices.
            let row = mix(salt ^ i as u64);
            for j in j0..=j1 {
                let hash = mix(row ^ mix(j as u64));
                let [u, v] = [unit(hash >> 40), unit((hash >> 16) & 0xFF_FFFF)];
                let along =
                    |n: i32, draw: f64| (f64::from(n) + 0.5 + CONE_JITTER * (draw - 0.5)) * side;
                let (dx, dz) = (p[0] - along(i, u), p[1] - along(j, v));
                let far = dx * dx + dz * dz;
                if far >= reach * reach {
                    continue;
                }
                let draw = |k: u64| unit(mix(hash ^ k) >> 40);
                if draw(1) >= self.keep {
                    continue;
                }
                let r = self.radius[0] + (self.radius[1] - self.radius[0]) * draw(2);
                let stretch = (self.aspect[0] + (self.aspect[1] - self.aspect[0]) * draw(3)).sqrt();
                if far >= r * r * stretch * stretch {
                    continue;
                }
                let (cos, sin) = turn(draw(4));
                let long = (dx * cos + dz * sin) / stretch;
                let short = (dz * cos - dx * sin) * stretch;
                let d = (long * long + short * short).sqrt();
                if d >= r {
                    continue;
                }
                let peak =
                    self.height[0] + (self.height[1] - self.height[0]) * ease(draw(5), self.skew);
                best = best.max(peak * ease(1.0 - d / r, self.bowl));
            }
        }
        best
    }
}

/// `u` (0 to 1) eased toward `u²` by `k` (0 to 1): `u (1 − k + k u)`.
fn ease(u: f64, k: f64) -> f64 {
    u * (1.0 - k + k * u)
}

/// 24 bits as a fraction, 0 to 1 (exact in an `f64`).
fn unit(bits: u64) -> f64 {
    (bits & 0xFF_FFFF) as f64 / f64::from(1 << 24)
}
