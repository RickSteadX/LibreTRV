//! Octaves of trvd's value noise (`crate::worldgen::value_noise`): each octave half the last's
//! wavelength, its weight `gain` times the last's, the sum over the weights' in -1 to 1. Three
//! octaves at gain 1/2 are the legacy ground's `fractal`.

use crate::worldgen::value_noise;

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
