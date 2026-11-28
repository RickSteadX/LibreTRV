//! The distance to a noise's zero line, `|n| / |∇n|` (design wg2 3.14): the surveys that give
//! rivers, channels and ridges as bands along a field's zero contour (oxbow rivers, dragon
//! channels and ridges). The frontier02 ridges and the spires rivers keep their own fitted forms in
//! their families.

/// The distance from a point to the zero line of a smooth field whose value there is `n` and
/// gradient `gradient` (per block): `|n| / |∇n|`, exact for a plane and close near the line;
/// infinite where the field is flat and not 0.
pub(crate) fn distance(n: f64, gradient: [f64; 2]) -> f64 {
    let slope = (gradient[0] * gradient[0] + gradient[1] * gradient[1]).sqrt();
    if n == 0.0 {
        0.0
    } else if slope > 0.0 {
        n.abs() / slope
    } else {
        f64::INFINITY
    }
}

/// [`distance`] at `(x, z)` of `field`, its gradient by central differences one block apart (as
/// the surveys measured it): five reads.
pub(crate) fn distance_of(field: impl Fn(f64, f64) -> f64, x: f64, z: f64) -> f64 {
    let gx = (field(x + 1.0, z) - field(x - 1.0, z)) * 0.5;
    let gz = (field(x, z + 1.0) - field(x, z - 1.0)) * 0.5;
    distance(field(x, z), [gx, gz])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_gives_the_distance_to_a_lines_and_a_circles_zero() {
        // A plane at any slope: exact.
        let plane = |x: f64, z: f64| 0.03 * (x - 10.0) - 0.04 * (z + 5.0);
        assert!((distance_of(plane, 10.0 + 40.0, -5.0) - 24.0).abs() < 1e-9);
        assert_eq!(distance_of(plane, 10.0, -5.0), 0.0);
        // A circle of radius 50: close within a few blocks of it.
        let circle = |x: f64, z: f64| (x * x + z * z).sqrt() - 50.0;
        for (x, z, d) in [(56.0, 0.0, 6.0), (0.0, -47.0, 3.0), (30.0, 30.0, 7.573)] {
            assert!((distance_of(circle, x, z) - d).abs() < 0.01, "{x} {z}");
        }
        assert_eq!(distance(1.0, [0.0, 0.0]), f64::INFINITY);
    }
}
