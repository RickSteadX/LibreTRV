//! `f32` transcendentals the same on every machine (design wg2 3.14, 3.15) for the port of the
//! exe's noise nodes ([`super::noise`]), which calls `sinf`, `cosf`, `atan2f`, `powf`, `expf` and
//! `logf` from the C runtime. Each is worked out in `f64` from exactly rounded operations (the
//! `f64` set of [`super::detmath`], and a sine and cosine of our own here) and rounded once to
//! `f32`: within an `f32` unit in the last place of the true value, and never libm's, whose last
//! bits differ between platforms. So the nodes that call them are no longer bit-exact with the
//! exe's (no official seed exists to compare with anyway); a change here changes worlds.

use super::detmath;

/// π/2 in two parts, the first with zeros enough at its end that `k * PIO2_HI` is exact for
/// `|k| < 2^20` (fdlibm's `pio2_1` and `pio2_1t`).
const PIO2_HI: f64 = f64::from_bits(0x3FF9_21FB_5440_0000);
const PIO2_LO: f64 = f64::from_bits(0x3DD0_B461_1A62_6331);

/// 1/n! for n 0 to 17: the Taylor terms of sine (odd n) and cosine (even n) on |r| <= π/4, the
/// next under 2^-55.
const TERMS: [f64; 18] = [
    1.0,
    1.0,
    1.0 / 2.0,
    1.0 / 6.0,
    1.0 / 24.0,
    1.0 / 120.0,
    1.0 / 720.0,
    1.0 / 5_040.0,
    1.0 / 40_320.0,
    1.0 / 362_880.0,
    1.0 / 3_628_800.0,
    1.0 / 39_916_800.0,
    1.0 / 479_001_600.0,
    1.0 / 6_227_020_800.0,
    1.0 / 87_178_291_200.0,
    1.0 / 1_307_674_368_000.0,
    1.0 / 20_922_789_888_000.0,
    1.0 / 355_687_428_096_000.0,
];

/// The sine and cosine of `x`: `x` less the nearest multiple `k` of π/2, the Taylor sums on the
/// rest, swapped and signed by `k`'s quadrant. Accurate where `|x| < 2^20 · π/2`; beyond it still
/// the same on every machine.
fn sin_cos(x: f64) -> (f64, f64) {
    if !x.is_finite() {
        return (f64::NAN, f64::NAN);
    }
    let k = (x * std::f64::consts::FRAC_2_PI).round();
    let r = (x - k * PIO2_HI) - k * PIO2_LO;
    let r2 = r * r;
    let (mut sin, mut cos) = (TERMS[17], TERMS[16]);
    for n in (0..8).rev() {
        let sign = if n % 2 == 0 { 1.0 } else { -1.0 };
        sin = sin * r2 + sign * TERMS[2 * n + 1];
        cos = cos * r2 + sign * TERMS[2 * n];
    }
    let sin = sin * r;
    // The quadrant: two bits of a whole number, its sign aside.
    match (k.rem_euclid(4.0)) as u8 {
        0 => (sin, cos),
        1 => (cos, -sin),
        2 => (-sin, -cos),
        _ => (-cos, sin),
    }
}

/// `sinf(x)`.
pub(crate) fn sinf(x: f32) -> f32 {
    sin_cos(f64::from(x)).0 as f32
}

/// `cosf(x)`.
pub(crate) fn cosf(x: f32) -> f32 {
    sin_cos(f64::from(x)).1 as f32
}

/// `atan2f(y, x)`: the angle of `(x, y)` from the x axis, in −π to π.
pub(crate) fn atan2f(y: f32, x: f32) -> f32 {
    detmath::atan2(f64::from(y), f64::from(x)) as f32
}

/// `powf(base, power)` for a base of 0 or more; NaN for a negative base.
pub(crate) fn powf(base: f32, power: f32) -> f32 {
    detmath::pow(f64::from(base), f64::from(power)) as f32
}

/// `expf(x)`.
pub(crate) fn expf(x: f32) -> f32 {
    detmath::exp(f64::from(x)) as f32
}

/// `logf(x)`: NaN below 0, −∞ at 0.
pub(crate) fn logf(x: f32) -> f32 {
    detmath::ln(f64::from(x)) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Within one `f32` unit in the last place of `truth`, or `floor` of it near 0.
    fn close(ours: f32, truth: f32, floor: f32) -> bool {
        ours == truth || (ours - truth).abs() <= f32::EPSILON * truth.abs().max(floor)
    }

    #[test]
    fn they_match_the_true_values_within_an_f32_ulp() {
        let spread = (-2_000..=2_000).map(|i| i as f32 * 0.0137 + (i % 11) as f32 * 1e-4);
        for x in spread
            .clone()
            .chain([0.0, 1e-30, std::f32::consts::TAU, 100.0, -1_000.5])
        {
            assert!(
                close(sinf(x), x.sin(), 1.0),
                "sin {x}: {} {}",
                sinf(x),
                x.sin()
            );
            assert!(
                close(cosf(x), x.cos(), 1.0),
                "cos {x}: {} {}",
                cosf(x),
                x.cos()
            );
        }
        for y in spread.clone().step_by(7) {
            for x in [-3.0, -0.25, -1e-6, 0.0, 1e-6, 0.5, 2.0, 70.0] {
                let (ours, truth) = (atan2f(y, x), y.atan2(x));
                assert!(close(ours, truth, 1.0), "atan2 {y} {x}: {ours} {truth}");
            }
        }
        for x in spread.clone().map(|x| x * 2.9) {
            assert!(close(expf(x), x.exp(), f32::MIN_POSITIVE), "exp {x}");
            let positive = x.abs() + 1e-3;
            assert!(close(logf(positive), positive.ln(), 1.0), "ln {positive}");
            for power in [0.4, 1.0, 1.4, 2.0, 7.5] {
                let base = x.abs() * 0.1;
                let (ours, truth) = (powf(base, power), base.powf(power));
                assert!(close(ours, truth, f32::MIN_POSITIVE), "pow {base} {power}");
            }
        }
        assert_eq!(sinf(0.0), 0.0);
        assert_eq!(cosf(0.0), 1.0);
        assert_eq!(powf(0.0, 1.4), 0.0);
        assert!(powf(-1.0, 0.5).is_nan());
        assert_eq!(logf(0.0), f32::NEG_INFINITY);
    }
}
