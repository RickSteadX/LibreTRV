//! Transcendentals the same on every machine (design wg2 3.15): `exp`, `ln`, `pow` on a positive
//! base, `atan2` and the half turn's cosine and sine (`turn`, the giantlands', frontier's and
//! spires' ellipses) in `f64`, each a fixed reduction and polynomial of exactly rounded operations
//! (`+ - * /`, `floor`, bit moves), never libm's, whose last bits differ between platforms. Within
//! a few units in the last place of the true value; a change to one changes worlds, so it bumps
//! `ADVENTURE_VERSION`.

/// ln 2 in two parts, the first with zeros enough at its end that `k * LN2_HI` is exact for
/// `|k| < 2^11` (fdlibm's split).
const LN2_HI: f64 = f64::from_bits(0x3FE6_2E42_FEE0_0000);
const LN2_LO: f64 = f64::from_bits(0x3DEA_39EF_3579_3C76);
const LOG2_E: f64 = std::f64::consts::LOG2_E;
const SQRT_2: f64 = std::f64::consts::SQRT_2;
const PI: f64 = std::f64::consts::PI;
const FRAC_PI_2: f64 = std::f64::consts::FRAC_PI_2;
const FRAC_PI_6: f64 = std::f64::consts::FRAC_PI_6;
/// tan(π/12) and √3: atan's reduction about π/6.
const TAN_PI_12: f64 = 0.267_949_192_431_122_7;
const SQRT_3: f64 = 1.732_050_807_568_877_2;

/// 1/n! for n 0 to 13: exp's Taylor terms on |r| <= ln 2 / 2, the next under 2^-57.
const EXP_TERMS: [f64; 14] = [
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
];

/// 2^k for a `k` an `f64` holds as a normal number's exponent.
fn two_to(k: i32) -> f64 {
    debug_assert!((-1022..=1023).contains(&k));
    // The exponent field of a normal number: the conversion is exact.
    f64::from_bits(((k + 1023) as u64) << 52)
}

/// e^x.
pub(crate) fn exp(x: f64) -> f64 {
    if x.is_nan() {
        return x;
    }
    if x > 709.782_712_893_384 {
        return f64::INFINITY;
    }
    if x < -745.133_219_101_941_1 {
        return 0.0;
    }
    let k = (x * LOG2_E).round();
    let r = (x - k * LN2_HI) - k * LN2_LO;
    let mut p = EXP_TERMS[13];
    for term in EXP_TERMS[..13].iter().rev() {
        p = p * r + term;
    }
    // Within -1075 to 1024 by the bounds above: the conversion is exact.
    let k = k as i32;
    if k > 1023 {
        p * two_to(1023) * two_to(k - 1023)
    } else if k < -1022 {
        p * two_to(-1022) * two_to(k + 1022)
    } else {
        p * two_to(k)
    }
}

/// The natural logarithm of `x`: NaN below 0, −∞ at 0.
pub(crate) fn ln(x: f64) -> f64 {
    if x.is_nan() || x < 0.0 {
        return f64::NAN;
    }
    if x == 0.0 {
        return f64::NEG_INFINITY;
    }
    if x.is_infinite() {
        return x;
    }
    // x = m · 2^e, m in [√½, √2).
    let (mut x, mut e) = (x, 0);
    if x < f64::MIN_POSITIVE {
        x *= two_to(54);
        e -= 54;
    }
    let bits = x.to_bits();
    // Eleven bits: the conversion is exact.
    e += ((bits >> 52) & 0x7FF) as i32 - 1023;
    let mut m = f64::from_bits((bits & 0x000F_FFFF_FFFF_FFFF) | (1023 << 52));
    if m > SQRT_2 {
        m *= 0.5;
        e += 1;
    }
    // ln m = 2 atanh s, s = (m − 1)/(m + 1), |s| <= 0.172: odd powers to s^23.
    let s = (m - 1.0) / (m + 1.0);
    let s2 = s * s;
    let mut p = 1.0 / 23.0;
    for n in (0..11).rev() {
        p = p * s2 + 1.0 / f64::from(2 * n + 1);
    }
    let e = f64::from(e);
    e * LN2_HI + (e * LN2_LO + 2.0 * s * p)
}

/// `base` to the power `power`, for a base of 0 or more.
pub(crate) fn pow(base: f64, power: f64) -> f64 {
    if power == 0.0 || base == 1.0 {
        return 1.0;
    }
    if base == 0.0 {
        return if power > 0.0 { 0.0 } else { f64::INFINITY };
    }
    exp(power * ln(base))
}

/// atan of `t` in 0 to 1.
fn atan_unit(t: f64) -> f64 {
    // Within tan(π/12) of 0 by atan t = π/6 + atan((t√3 − 1)/(t + √3)).
    let (offset, u) = if t > TAN_PI_12 {
        (FRAC_PI_6, (t * SQRT_3 - 1.0) / (t + SQRT_3))
    } else {
        (0.0, t)
    };
    // |u| <= 0.268: odd powers to u^31.
    let u2 = u * u;
    let mut p = 0.0;
    for n in (0..16).rev() {
        let term = 1.0 / f64::from(2 * n + 1);
        p = p * u2 + if n % 2 == 0 { term } else { -term };
    }
    offset + u * p
}

/// The angle of the point `(x, y)` from the x axis, in −π to π, as `f64::atan2(y, x)`.
pub(crate) fn atan2(y: f64, x: f64) -> f64 {
    if x.is_nan() || y.is_nan() {
        return f64::NAN;
    }
    let (ay, ax) = (y.abs(), x.abs());
    let first = if ay == 0.0 && ax == 0.0 {
        0.0
    } else if ay.is_infinite() && ax.is_infinite() {
        FRAC_PI_2 / 2.0
    } else if ay > ax {
        FRAC_PI_2 - atan_unit(ax / ay)
    } else {
        atan_unit(ay / ax)
    };
    let half = if x < 0.0 { PI - first } else { first };
    if y < 0.0 { -half } else { half }
}

/// The cosine and sine of the turn `π·(u − ½)`, an ellipse's axis anywhere in a half turn, by
/// their Taylor polynomials (within 5e-7 over the half turn; exactly rounded operations only).
pub(crate) fn turn(u: f64) -> (f64, f64) {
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

    /// Values over many magnitudes, both signs.
    fn spread() -> impl Iterator<Item = f64> {
        (-400..=400).map(|i| f64::from(i) * 0.137 + f64::from(i % 7) * 1e-3)
    }

    #[test]
    fn they_match_the_true_values_within_a_few_ulps() {
        let close = |ours: f64, truth: f64, tolerance: f64| {
            ours == truth || (ours - truth).abs() <= tolerance * truth.abs().max(f64::MIN_POSITIVE)
        };
        for x in spread().chain([-745.0, -700.0, 0.0, 1e-300, 700.0, 709.7]) {
            assert!(
                close(exp(x), x.exp(), 4e-16),
                "exp {x}: {} {}",
                exp(x),
                x.exp()
            );
        }
        for x in spread()
            .map(f64::abs)
            .chain([1e-310, 1e-300, 0.5, 1.0, 2.0, 1e300])
        {
            if x > 0.0 {
                assert!(
                    (ln(x) - x.ln()).abs() <= 4e-16 * x.ln().abs().max(1.0),
                    "ln {x}"
                );
            }
        }
        for (base, power) in [
            (2.0, 0.5),
            (0.3, 1.4),
            (17.0, -2.25),
            (1e-3, 3.3),
            (99.5, 0.07),
        ] {
            let truth = f64::powf(base, power);
            assert!(close(pow(base, power), truth, 1e-14), "pow {base} {power}");
        }
        for y in spread() {
            for x in [-3.0, -0.9, -1e-9, 0.0, 1e-9, 0.25, 1.0, 50.0] {
                let (ours, truth) = (atan2(y, x), y.atan2(x));
                assert!(
                    (ours - truth).abs() <= 4e-16 * truth.abs().max(1.0),
                    "atan2 {y} {x}"
                );
            }
        }
        assert_eq!(atan2(0.0, -1.0), PI);
        assert_eq!(atan2(-2.0, 0.0), -FRAC_PI_2);
    }

    #[test]
    fn a_turn_is_a_unit_vector_over_the_half_turn() {
        for k in 0..=1_000 {
            let u = f64::from(k) / 1_000.0;
            let (cos, sin) = turn(u);
            let t = PI * (u - 0.5);
            assert!(
                (cos - t.cos()).abs() < 5e-7 && (sin - t.sin()).abs() < 5e-7,
                "{u}"
            );
        }
    }
}
