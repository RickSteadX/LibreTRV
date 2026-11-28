//! Worley cells over a jittered lattice ([`Lattice`]: one feature point per square), as the
//! surveys specify them (spires' channels `F2 − F1` on a 150-block lattice, jitter 0.9; dragon's
//! facets, the feature point of the cell holding a column, on a jittered grid): the distances to
//! the nearest and second nearest points, and the nearest one's square and place. The exe's
//! Poisson Worley (`crate::zones`' weighted-zone pick) gives only the nearest id in its own
//! units, so this works on the toolbox's lattice instead. Exact: squares further out are read
//! until none can hold a nearer point.

use super::lattice::Lattice;

/// What [`cells`] finds about a point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Cells {
    /// The distance to the nearest feature point, in blocks.
    pub(crate) f1: f64,
    /// The distance to the second nearest.
    pub(crate) f2: f64,
    /// The square of the nearest point (its draws from 2 up are the cell's own values).
    pub(crate) cell: [i32; 2],
    /// The nearest point.
    pub(crate) point: [f64; 2],
}

/// The Worley cells of `lattice` at the point `(x, z)` in blocks.
pub(crate) fn cells(lattice: &Lattice, x: f64, z: f64) -> Cells {
    let side = f64::from(lattice.cell);
    let jitter = lattice.jitter.clamp(0.0, 1.0);
    let centre = [(x / side).floor(), (z / side).floor()];
    // Within an i32 for a world's coordinates: the conversions are exact.
    let home = [centre[0] as i32, centre[1] as i32];
    // A point lies in the middle `jitter` of its square: the distance to that box bounds it.
    let margin = (1.0 - jitter) * 0.5 * side;
    let bound = |at: [i32; 2]| {
        let gap = |n: i32, v: f64| {
            let low = f64::from(n) * side + margin;
            let high = f64::from(n + 1) * side - margin;
            (low - v).max(v - high).max(0.0)
        };
        let (gx, gz) = (gap(at[0], x), gap(at[1], z));
        (gx * gx + gz * gz).sqrt()
    };
    let mut found = Cells {
        f1: f64::INFINITY,
        f2: f64::INFINITY,
        cell: home,
        point: [x, z],
    };
    for ring in 0.. {
        // Every square of this ring lies at least this far.
        if ring > 0 && f64::from(ring - 1) * side + margin >= found.f2 {
            break;
        }
        for at in ring_of(home, ring) {
            if bound(at) >= found.f2 {
                continue;
            }
            let point = lattice.point(at);
            let distance =
                ((point[0] - x) * (point[0] - x) + (point[1] - z) * (point[1] - z)).sqrt();
            if distance < found.f1 {
                found.f2 = found.f1;
                (found.f1, found.cell, found.point) = (distance, at, point);
            } else if distance < found.f2 {
                found.f2 = distance;
            }
        }
    }
    found
}

/// The squares at Chebyshev distance `ring` from `home`, in a fixed order.
fn ring_of(home: [i32; 2], ring: i32) -> impl Iterator<Item = [i32; 2]> {
    (-ring..=ring).flat_map(move |di| {
        (-ring..=ring)
            .filter(move |&dj| di.abs() == ring || dj.abs() == ring)
            .map(move |dj| [home[0] + di, home[1] + dj])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_two_points_are_those_a_wide_search_finds() {
        for jitter in [0.0, 0.5, 0.9, 1.0] {
            let lattice = Lattice {
                cell: 150,
                jitter,
                salt: 0xC4A7,
            };
            for i in -40..40 {
                for j in -40..40 {
                    let (x, z) = (f64::from(i) * 37.3 + 0.5, f64::from(j) * 41.9 - 0.5);
                    let found = cells(&lattice, x, z);
                    let home = lattice.cell_of(x.floor() as i32, z.floor() as i32);
                    let mut all: Vec<(f64, [i32; 2])> = (-4..=4)
                        .flat_map(|di| (-4..=4).map(move |dj| [home[0] + di, home[1] + dj]))
                        .map(|at| {
                            let p = lattice.point(at);
                            (((p[0] - x).powi(2) + (p[1] - z).powi(2)).sqrt(), at)
                        })
                        .collect();
                    all.sort_by(|a, b| a.0.total_cmp(&b.0));
                    assert_eq!((found.f1, found.f2), (all[0].0, all[1].0), "{x} {z}");
                    assert_eq!(found.cell, all[0].1);
                    assert_eq!(found.point, lattice.point(found.cell));
                }
            }
        }
    }
}
