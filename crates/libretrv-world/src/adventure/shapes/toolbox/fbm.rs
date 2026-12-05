//! Octaves of trvd's value noise (`crate::worldgen::value_noise`): each octave half the last's
//! wavelength, its weight `gain` times the last's, the sum over the weights' in -1 to 1. Three
//! octaves at gain 1/2 are the legacy ground's `fractal`. With them, a family's data row of such
//! a fractal ([`Fractal`], the frontier's and the spires'), and an octave's gradient
//! ([`value_noise_grad`], the candy caves' and the fjord's rivers').

use serde::Deserialize;

use crate::worldgen::{mix, value_noise};

/// `octaves` octaves of value noise of `seed` at the block column `(x, z)`, the longest wavelength
/// `wave`, each next octave's weight `gain` times the last's; in -1 to 1.
pub(crate) fn fbm(seed: u64, x: i32, z: i32, wave: f64, octaves: u32, gain: f64) -> f64 {
    fbm_at(seed, f64::from(x), f64::from(z), wave, octaves, gain)
}

/// [`fbm`] at any point, a warped one too.
pub(crate) fn fbm_at(seed: u64, x: f64, z: f64, wave: f64, octaves: u32, gain: f64) -> f64 {
    let (mut sum, mut weight, mut total, mut wave) = (0.0, 1.0, 0.0, wave);
    for octave in 0..octaves {
        sum += weight * value_noise(seed, octave, x, z, wave);
        total += weight;
        weight *= gain;
        wave *= 0.5;
    }
    sum / total
}

/// One octave of trvd's value noise ([`value_noise`], the same value bit for bit) and its
/// gradient per block, through its quintic fade.
pub(crate) fn value_noise_grad(
    seed: u64,
    octave: u32,
    x: f64,
    z: f64,
    wave: f64,
) -> (f64, [f64; 2]) {
    let lattice = |ix: i64, iz: i64| {
        // The two's complement bits of the coordinates.
        let hash = mix(seed ^ mix(u64::from(octave) ^ mix(ix as u64 ^ mix(iz as u64))));
        (hash >> 11) as f64 / (1u64 << 52) as f64 - 1.0
    };
    let fade = |t: f64| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let slope = |t: f64| 30.0 * t * t * (t - 1.0) * (t - 1.0);
    let (fx, fz) = (x / wave, z / wave);
    let (cx, cz) = (fx.floor(), fz.floor());
    let (sx, sz) = (fx - cx, fz - cz);
    let (tx, tz) = (fade(sx), fade(sz));
    // Whole numbers far inside the range of an i64: the conversion is exact.
    let (ix, iz) = (cx as i64, cz as i64);
    let (a, b) = (lattice(ix, iz), lattice(ix + 1, iz));
    let (c, d) = (lattice(ix, iz + 1), lattice(ix + 1, iz + 1));
    let near = a + (b - a) * tx;
    let far = c + (d - c) * tx;
    let value = near + (far - near) * tz;
    let along_x = ((b - a) + ((d - c) - (b - a)) * tz) * slope(sx) / wave;
    let along_z = (far - near) * slope(sz) / wave;
    (value, [along_x, along_z])
}

/// One of trvd's value-noise fractals as a family's data row gives it: `octaves` octaves (3 when
/// it leaves them out) from the wavelength `wave` (blocks), each next one at half the wavelength
/// and half the weight, the sum over the weights' (-1 to 1; three octaves are the legacy ground's
/// `fractal`).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Fractal {
    pub(crate) wave: f64,
    #[serde(default = "three")]
    pub(crate) octaves: u32,
}

/// A fractal's octaves where its row leaves them out.
pub(crate) fn three() -> u32 {
    3
}

impl Fractal {
    /// Its value at the point `(x, z)` in blocks, its lattice drawn from `seed` and `salt`.
    pub(crate) fn at(&self, seed: u64, salt: u64, x: f64, z: f64) -> f64 {
        fbm_at(mix(seed ^ salt), x, z, self.wave, self.octaves, 0.5)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_octaves_gradient_matches_its_values_and_trvds_noise() {
        for (x, z) in [(0.0, 0.0), (17.5, -300.25), (-1234.0, 987.0), (55.5, 55.5)] {
            let (v, [gx, gz]) = value_noise_grad(42, 3, x, z, 72.0);
            assert_eq!(v, value_noise(42, 3, x, z, 72.0));
            let at = |x: f64, z: f64| value_noise(42, 3, x, z, 72.0);
            let h = 1e-4;
            assert!((gx - (at(x + h, z) - at(x - h, z)) / (2.0 * h)).abs() < 1e-6);
            assert!((gz - (at(x, z + h) - at(x, z - h)) / (2.0 * h)).abs() < 1e-6);
        }
    }
}
