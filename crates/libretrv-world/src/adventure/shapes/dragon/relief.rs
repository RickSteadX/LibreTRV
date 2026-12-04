//! The fields the dragon paths are made of (survey-dragon 7.0): trvd's value-noise fractal
//! ([`Term`], the survey's `V`, which its fits were made with), Voronoi facets ([`Facets`]),
//! ridges and channels along a fractal's zero line ([`Ridges`], [`Channels`]), spikes and the
//! cavern support pillars on lattices ([`Spikes`], [`Supports`]), and a noise ranked into shares
//! of the plane ([`Ranked`]).

use serde::Deserialize;

use crate::adventure::shapes::toolbox::fbm::fbm_at;
use crate::adventure::shapes::toolbox::lattice::Lattice;
use crate::adventure::shapes::toolbox::{contour, worley};
use crate::worldgen::{mix, smoothstep};

/// The most the quintic fade of trvd's value noise changes over a lattice step, times its range
/// of 2: `2 · 30/16`.
const FADE_SLOPE: f64 = 3.75;

fn one() -> f64 {
    1.0
}

fn two() -> u32 {
    2
}

/// `amp` blocks of trvd's value-noise fractal: `octaves` from the wavelength `wave`, each next
/// one at half the wavelength and half the weight, -1 to 1 (the survey's `V(x, z; W, oct)`).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Term {
    #[serde(default = "one")]
    pub(super) amp: f64,
    pub(super) wave: f64,
    #[serde(default = "two")]
    pub(super) octaves: u32,
}

impl Term {
    /// Its noise, -1 to 1, at the point `(x, z)`, its lattice drawn from `seed`.
    pub(super) fn noise(&self, seed: u64, x: f64, z: f64) -> f64 {
        fbm_at(seed, x, z, self.wave, self.octaves, 0.5)
    }

    /// Its value in blocks.
    pub(super) fn at(&self, seed: u64, x: f64, z: f64) -> f64 {
        self.amp * self.noise(seed, x, z)
    }

    /// The most its noise changes a block in any direction: no octave's slope passes
    /// [`FADE_SLOPE`] over its wavelength along an axis, and the fractal weighs them.
    fn slope_bound(&self) -> f64 {
        let (mut sum, mut total, mut weight, mut wave) = (0.0, 0.0, 1.0, self.wave);
        for _ in 0..self.octaves {
            sum += weight * FADE_SLOPE / wave;
            total += weight;
            weight *= 0.5;
            wave *= 0.5;
        }
        std::f64::consts::SQRT_2 * sum / total
    }

    /// The distance from `(x, z)` to its noise's zero line, at least `within` where it lies
    /// further: the noise is read once there, and its gradient only near the line.
    fn contour(&self, seed: u64, x: f64, z: f64, within: f64) -> f64 {
        let n = self.noise(seed, x, z);
        if n.abs() >= within * self.slope_bound() {
            return within;
        }
        contour::distance_of(|x, z| self.noise(seed, x, z), x, z)
    }
}

/// A noise's values as shares of the plane: where it reads `r`, the noise lies lower on a share
/// `r` of the plane (ours: so a row's shares are shares, not noise levels). Its cuts are a
/// sample of the noise drawn once, the same for every seed.
#[derive(Debug, Clone)]
pub(super) struct Ranked {
    term: Term,
    cuts: Vec<f64>,
}

/// The ranked sample's side and the seed it is drawn with (ours).
const RANK_SIDE: usize = 64;
const RANK_SEED: u64 = 0xD5A6_4A4B_0000;

impl Ranked {
    pub(super) fn new(term: Term) -> Self {
        // 0.618 of a wave apart: 40 lattice steps along each side.
        let step = term.wave * 0.618;
        let mut cuts: Vec<f64> = (0..RANK_SIDE * RANK_SIDE)
            .map(|k| {
                // Under 64: the conversions are exact.
                let (i, j) = ((k % RANK_SIDE) as f64, (k / RANK_SIDE) as f64);
                term.noise(RANK_SEED, i * step + 0.31, j * step * 1.13 + 0.77)
            })
            .collect();
        cuts.sort_by(f64::total_cmp);
        Self { term, cuts }
    }

    /// Its share at the point `(x, z)`, 0 to 1, its lattice drawn from `seed`.
    pub(super) fn at(&self, seed: u64, x: f64, z: f64) -> f64 {
        let n = self.term.noise(seed, x, z);
        // A count of 4096 at most: the conversions are exact.
        self.cuts.partition_point(|&c| c < n) as f64 / self.cuts.len() as f64
    }
}

impl<'de> Deserialize<'de> for Ranked {
    fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        Term::deserialize(from).map(Self::new)
    }
}

/// Flat polygons with 1-block steps over a slow undulation (survey 4.1, 7.0): the cells of a
/// jittered lattice of `cell` blocks, each at its feature point's `feature` and its own draw of
/// `step`, plus the column's `contour` and `long` terms.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Facets {
    cell: i32,
    feature: Term,
    step: f64,
    contour: Term,
    long: Term,
}

/// The salts of the facets' lattice and terms (ours).
const FACETS: u64 = 0xD5A6_FAC0_0000;

impl Facets {
    /// Its height in blocks at the block column `(x, z)`.
    pub(super) fn at(&self, seed: u64, x: i32, z: i32) -> f64 {
        let lattice = Lattice {
            cell: self.cell,
            jitter: 1.0,
            salt: mix(seed ^ FACETS),
        };
        let (fx, fz) = (f64::from(x) + 0.5, f64::from(z) + 0.5);
        let found = worley::cells(&lattice, fx, fz);
        let [px, pz] = found.point;
        let own = self.step * (2.0 * lattice.draw(found.cell, 2) - 1.0);
        self.feature.at(mix(seed ^ FACETS ^ 1), px, pz) + own + self.detail(seed, x, z)
    }

    /// Its terms that follow the column, not its cell: the contour steps and the undulation.
    pub(super) fn detail(&self, seed: u64, x: i32, z: i32) -> f64 {
        let (fx, fz) = (f64::from(x), f64::from(z));
        self.contour.at(mix(seed ^ FACETS ^ 2), fx, fz)
            + self.long.at(mix(seed ^ FACETS ^ 3), fx, fz)
    }
}

/// Sharp-crested ridges (survey 4.2, 5.3, 7.0): `amp` blocks on a fractal's zero line, falling
/// linearly to 0 at `half_width` blocks from it, where the gate's noise passes `threshold`
/// (smoothed over `gate_width`).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Ridges {
    line: Term,
    half_width: f64,
    amp: f64,
    gate: Term,
    threshold: f64,
    gate_width: f64,
}

/// The salts of the ridges' fields (ours).
const RIDGES: u64 = 0xD5A6_41D6_0000;

impl Ridges {
    /// Its height in blocks at the block column `(x, z)`.
    pub(super) fn at(&self, seed: u64, x: i32, z: i32) -> f64 {
        let (fx, fz) = (f64::from(x), f64::from(z));
        let gate = self.gate.noise(mix(seed ^ RIDGES ^ 1), fx, fz);
        let g = smoothstep((gate - self.threshold) / self.gate_width);
        if g <= 0.0 {
            return 0.0;
        }
        let d = (self.line).contour(mix(seed ^ RIDGES), fx, fz, self.half_width);
        self.amp * g * (1.0 - d / self.half_width).max(0.0)
    }

    /// Its crest's height.
    pub(super) fn amp(&self) -> f64 {
        self.amp
    }
}

/// A network of channels (survey 3.2, 5.2, 7.0): within `half_width` blocks of either of two
/// fractals' zero lines, the width moved by `widen` (a share of it) and `rough` (blocks), and
/// none where the `gate`'s noise falls under its level (the network's open ends).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Channels {
    line: Term,
    half_width: f64,
    widen: Term,
    rough: Term,
    #[serde(default)]
    gate: Option<Gate>,
}

/// Where a noise of `wave` lies under `level`, a feature stops.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Gate {
    wave: f64,
    level: f64,
}

/// The salts of the channels' fields (ours).
const CHANNELS: u64 = 0xD5A6_C4A2_0000;

impl Channels {
    /// The distance from the block column `(x, z)` to the network's nearest line, at least
    /// `within` where it lies further; toward the gate's closed side it grows to `within`.
    pub(super) fn distance(&self, seed: u64, x: i32, z: i32, within: f64) -> f64 {
        let (fx, fz) = (f64::from(x), f64::from(z));
        let open = self.gate.map_or(1.0, |gate| {
            let noise = Term {
                amp: 1.0,
                wave: gate.wave,
                octaves: 2,
            };
            smoothstep((noise.noise(mix(seed ^ CHANNELS ^ 5), fx, fz) - gate.level) / GATE_EDGE)
        });
        if open <= 0.0 {
            return within;
        }
        let near = (0..2u64)
            .map(|k| self.line.contour(mix(seed ^ CHANNELS ^ k), fx, fz, within))
            .fold(within, f64::min);
        within - open * (within - near)
    }

    /// Whether the block column `(x, z)` lies in a channel, its width times `fade` (0 to 1).
    pub(super) fn holds(&self, seed: u64, x: i32, z: i32, fade: f64) -> bool {
        if fade <= 0.0 {
            return false;
        }
        let (fx, fz) = (f64::from(x), f64::from(z));
        let width = self.half_width * (1.0 + self.widen.at(mix(seed ^ CHANNELS ^ 3), fx, fz))
            + self.rough.at(mix(seed ^ CHANNELS ^ 4), fx, fz);
        let width = width * fade;
        width > 0.0 && self.distance(seed, x, z, width) < width
    }
}

/// How far past its level a gate's noise opens a network fully (ours).
const GATE_EDGE: f64 = 0.15;

/// Spikes (survey 4.2): straight crests at the rate `rate` per cell of a lattice of `cell` blocks,
/// each `length` blocks long either side of its point along a drawn direction and `crest` blocks
/// high, falling `slope` blocks a block from the crest (OBSERVED: mounds 8 to 24 high, 9 to 18
/// across, flanks 2 to 3 a block).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Spikes {
    cell: i32,
    rate: f64,
    length: [f64; 2],
    crest: [f64; 2],
    slope: f64,
}

/// The salt of the spikes' lattice (ours).
const SPIKES: u64 = 0xD5A6_5B1C_0000;

impl Spikes {
    /// The highest spike over the block column `(x, z)`, in blocks, 0 for none.
    pub(super) fn at(&self, seed: u64, x: i32, z: i32) -> f64 {
        let lattice = Lattice {
            cell: self.cell,
            jitter: 1.0,
            salt: mix(seed ^ SPIKES),
        };
        let (fx, fz) = (f64::from(x) + 0.5, f64::from(z) + 0.5);
        let lerp = |[low, high]: [f64; 2], t: f64| low + t * (high - low);
        // A few dozen blocks: the conversion is exact.
        let reach = (self.length[1] + self.crest[1] / self.slope).ceil() as i32;
        lattice
            .cells_near(x, z, reach)
            .filter(|&cell| lattice.draw(cell, 2) < self.rate)
            .map(|cell| {
                let [px, pz] = lattice.point(cell);
                let (ux, uz) = (
                    2.0 * lattice.draw(cell, 3) - 1.0,
                    2.0 * lattice.draw(cell, 4) - 1.0,
                );
                let norm = (ux * ux + uz * uz).sqrt().max(1e-9);
                let (ux, uz) = (ux / norm, uz / norm);
                let half = lerp(self.length, lattice.draw(cell, 5));
                let crest = lerp(self.crest, lattice.draw(cell, 6));
                let along = ((fx - px) * ux + (fz - pz) * uz).clamp(-half, half);
                let (dx, dz) = (fx - px - along * ux, fz - pz - along * uz);
                crest - self.slope * (dx * dx + dz * dz).sqrt()
            })
            .fold(0.0, f64::max)
    }
}

/// Solid pillars from a cavern's floor to its roof (survey 4.4, 5.1): at the rate `rate` per
/// cell of a lattice of `cell` blocks, `radius[0]` to `radius[1]` blocks across.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Supports {
    cell: i32,
    rate: f64,
    radius: [f64; 2],
}

/// The salt of the supports' lattice (ours).
const SUPPORTS: u64 = 0xD5A6_5099_0000;

impl Supports {
    /// Whether a support stands at the block column `(x, z)`.
    pub(super) fn at(&self, seed: u64, x: i32, z: i32) -> bool {
        let lattice = Lattice {
            cell: self.cell,
            jitter: 1.0,
            salt: mix(seed ^ SUPPORTS),
        };
        let (fx, fz) = (f64::from(x) + 0.5, f64::from(z) + 0.5);
        // Within a radius of a few blocks: the conversion is exact.
        let reach = self.radius[1].ceil() as i32;
        lattice.cells_near(x, z, reach).any(|cell| {
            if lattice.draw(cell, 2) >= self.rate {
                return false;
            }
            let [px, pz] = lattice.point(cell);
            let r = self.radius[0] + lattice.draw(cell, 3) * (self.radius[1] - self.radius[0]);
            (px - fx) * (px - fx) + (pz - fz) * (pz - fz) <= r * r
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_contour_read_far_from_the_line_stops_at_its_bound_and_near_it_measures() {
        let term = Term {
            amp: 1.0,
            wave: 64.0,
            octaves: 2,
        };
        let bound = term.slope_bound();
        // The bound holds every block step of the noise.
        let mut worst: f64 = 0.0;
        for x in -300..300 {
            for z in (-300..300).step_by(7) {
                let (fx, fz) = (f64::from(x), f64::from(z));
                let n = term.noise(9, fx, fz);
                worst = worst.max((term.noise(9, fx + 1.0, fz) - n).abs());
                worst = worst.max((term.noise(9, fx, fz + 1.0) - n).abs());
                let d = term.contour(9, fx, fz, 4.0);
                let exact = contour::distance_of(|x, z| term.noise(9, x, z), fx, fz);
                assert!(
                    d == 4.0 && exact >= 4.0 || (d - exact).abs() < 1e-12,
                    "{x} {z}"
                );
            }
        }
        assert!(worst <= bound, "{worst} over {bound}");
    }
}
