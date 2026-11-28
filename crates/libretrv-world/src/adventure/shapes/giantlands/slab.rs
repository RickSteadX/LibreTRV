//! The Sundered Uplands' slab (survey-giantlands-layers 2.2, 4.1, 4.2): thin plates floating some
//! 60 blocks over the floor. A plate's thickness is a sum of warped elliptical domes, one per cell
//! of a jittered lattice, cut back along every hex border; its cells follow the capture's exact
//! vertical rule, a third of the thickness under the mid-plane and two thirds over it.

use serde::Deserialize;

use crate::adventure::shapes::toolbox::borders::Borders;
use crate::adventure::shapes::toolbox::{detmath, fbm::fbm_at};
use crate::worldgen::mix;

/// The salts of the slab's draws and noises (ours).
const DOMES: u64 = 0x5_1AB0_D0E5;
const WARP_X: u64 = 0x5_1AB0_3A9A;
const WARP_Z: u64 = 0x5_1AB0_3A9B;

/// Where the slab lies and how thick it may grow.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Slab {
    /// The mid-plane: a plate one cell thick is one cell at this `y`.
    pub(super) mid: i32,
    /// The thickest a plate grows, in cells.
    pub(super) most: i32,
    /// The thickness of the plate an arrival stands on (ours: the spawn's plate, forced).
    pub(super) arrival: i32,
}

impl Slab {
    /// The lowest cell of a plate `thickness` cells thick: a third of it hangs under the
    /// mid-plane (OBSERVED, exact on the capture's slab columns).
    pub(super) fn bottom(&self, thickness: i32) -> i32 {
        self.mid - thickness / 3
    }

    /// Its top cell.
    pub(super) fn top(&self, thickness: i32) -> i32 {
        self.bottom(thickness) + thickness - 1
    }

    /// The least thickness whose top reaches `y`, at most [`Slab::most`].
    pub(super) fn thickness_to(&self, y: i32) -> i32 {
        (1..=self.most)
            .find(|&thickness| self.top(thickness) >= y)
            .unwrap_or(self.most)
    }
}

/// The domes the plates are summed from (survey 4.1).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Domes {
    /// The lattice's side, in blocks: one dome per cell, anywhere in it.
    pub(super) cell: f64,
    /// The mean radius, in blocks, and its spread either way as a share of it.
    pub(super) radius: f64,
    pub(super) radius_spread: f64,
    /// How elongated a dome may be: its axes `radius·√a` and `radius/√a`, `a` up to 1 + this.
    pub(super) aspect: f64,
    /// The mean peak thickness, in cells, and its spread either way as a share of it.
    pub(super) height: f64,
    pub(super) height_spread: f64,
    /// The profile's power: `height·(1 − ρ^shape)` at the normalised distance `ρ`.
    pub(super) shape: f64,
    /// The domain warp's reach, in blocks, and its longest wavelength.
    pub(super) warp: f64,
    pub(super) warp_wavelength: f64,
}

/// How far a border cuts the plates back: no plate at all within `core` blocks of it, `cut`
/// within `within`, then `cut·exp(−(d − within)/fade)`.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Cut {
    #[serde(default)]
    pub(super) core: f64,
    pub(super) within: f64,
    pub(super) cut: f64,
    pub(super) fade: f64,
}

impl Cut {
    /// The thickness taken off at `d` blocks from the border.
    fn at(&self, d: f64) -> f64 {
        if d < self.core {
            return f64::INFINITY;
        }
        if d < self.within {
            return self.cut;
        }
        if d.is_infinite() {
            return 0.0;
        }
        self.cut * detmath::exp(-(d - self.within) / self.fade)
    }
}

/// The borders' cuts: along borders with another zone, and between two hexes of one zone.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Cuts {
    pub(super) zone: Cut,
    pub(super) hex: Cut,
}

impl Cuts {
    /// The larger cut at a column of these border distances (the larger, never the sum): an
    /// open corridor along every zone border, a leaky one between a zone's hexes.
    pub(super) fn at(&self, borders: &Borders) -> f64 {
        self.zone
            .at(borders.warped_zone)
            .max(self.hex.at(borders.warped_hex))
    }
}

/// The plate field of one row: its domes and their seed.
#[derive(Debug, Clone, Copy)]
pub(super) struct Plates {
    domes: Domes,
    seed: u64,
}

impl Plates {
    pub(super) fn new(domes: Domes, seed: u64) -> Self {
        Self { domes, seed }
    }

    /// The sum of the domes over the block column `(x, z)`, before the borders' cuts: a smooth
    /// thickness in cells, 0 in the channels between plates.
    pub(super) fn thickness(&self, x: i32, z: i32) -> f64 {
        let d = &self.domes;
        let (px, pz) = (f64::from(x) + 0.5, f64::from(z) + 0.5);
        let warp = |salt: u64| fbm_at(mix(self.seed ^ salt), px, pz, d.warp_wavelength, 2, 0.5);
        let (wx, wz) = (px + d.warp * warp(WARP_X), pz + d.warp * warp(WARP_Z));
        // The longest semi-axis a dome may have: no dome centred farther away reaches the point,
        // and none centred three cells off or more does.
        let longest = d.radius * (1.0 + d.radius_spread) * (1.0 + d.aspect).sqrt();
        debug_assert!(longest < 2.0 * d.cell, "domes reach past the cells summed");
        // Within the world: the conversions are exact after the floor.
        let (ci, cj) = ((wx / d.cell).floor() as i32, (wz / d.cell).floor() as i32);
        let mut sum = 0.0;
        for i in ci - 2..=ci + 2 {
            for j in cj - 2..=cj + 2 {
                let draws = Draws::of(self.seed ^ DOMES, i, j);
                let (ex, ez) = (
                    wx - (f64::from(i) + draws.at(0)) * d.cell,
                    wz - (f64::from(j) + draws.at(1)) * d.cell,
                );
                if ex * ex + ez * ez >= longest * longest {
                    continue;
                }
                let radius = d.radius * (1.0 + d.radius_spread * (2.0 * draws.at(2) - 1.0));
                let stretch = (1.0 + d.aspect * draws.at(3)).sqrt();
                let (cos, sin) = turn(draws.at(4));
                let along = (ex * cos + ez * sin) / (radius * stretch);
                let across = (ez * cos - ex * sin) * stretch / radius;
                let rho2 = along * along + across * across;
                if rho2 >= 1.0 {
                    continue;
                }
                let peak = d.height * (1.0 + d.height_spread * (2.0 * draws.at(5) - 1.0));
                // ρ^shape as (ρ²)^(shape/2); a dome's very centre has none.
                let fall = if rho2 > 0.0 {
                    detmath::pow(rho2, d.shape / 2.0)
                } else {
                    0.0
                };
                sum += peak * (1.0 - fall);
            }
        }
        sum
    }
}

/// The draws of one lattice cell: the cell's word mixed once, each draw one `mix` more.
struct Draws(u64);

impl Draws {
    fn of(seed: u64, i: i32, j: i32) -> Self {
        // The two's complement bits of the cell's indices.
        Self(mix(seed ^ mix(i as u64 ^ mix(j as u64))))
    }

    /// The `k`th draw, in 0 to 1 (the top 53 bits, exact in an `f64`).
    fn at(&self, k: u64) -> f64 {
        let word = mix(self.0 ^ k.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        (word >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// The cosine and sine of the turn `π·(u − ½)`, an ellipse's axis anywhere in a half turn, by
/// their Taylor polynomials (within 5e-7 over the half turn; exactly rounded operations only).
fn turn(u: f64) -> (f64, f64) {
    let t = std::f64::consts::PI * (u - 0.5);
    let t2 = t * t;
    let sin = t
        * (1.0
            - t2 / 6.0
                * (1.0 - t2 / 20.0 * (1.0 - t2 / 42.0 * (1.0 - t2 / 72.0 * (1.0 - t2 / 110.0)))));
    let cos = 1.0
        - t2 / 2.0 * (1.0 - t2 / 12.0 * (1.0 - t2 / 30.0 * (1.0 - t2 / 56.0 * (1.0 - t2 / 90.0))));
    (cos, sin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_vertical_rule_hangs_a_third_under_the_mid_plane() {
        let slab = Slab {
            mid: 127,
            most: 14,
            arrival: 8,
        };
        // OBSERVED, survey 2.2: the median bottom and top by thickness 1 to 12.
        let bottoms = [127, 127, 126, 126, 126, 125, 125, 125, 124, 124, 124, 123];
        let tops = [127, 128, 128, 129, 130, 130, 131, 132, 132, 133, 134, 134];
        for t in 1..=12 {
            let k = (t - 1) as usize;
            assert_eq!((slab.bottom(t), slab.top(t)), (bottoms[k], tops[k]), "{t}");
            assert!(slab.top(slab.thickness_to(tops[k])) == tops[k]);
        }
        assert_eq!(slab.top(slab.arrival), 132);
    }

    #[test]
    fn a_turn_is_a_unit_vector_over_the_half_turn() {
        for k in 0..=1_000 {
            let u = f64::from(k) / 1_000.0;
            let (cos, sin) = turn(u);
            let t = std::f64::consts::PI * (u - 0.5);
            assert!(
                (cos - t.cos()).abs() < 5e-7 && (sin - t.sin()).abs() < 5e-7,
                "{u}"
            );
        }
    }
}
