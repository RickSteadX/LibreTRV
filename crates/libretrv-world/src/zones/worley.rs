//! Worley's cellular noise as the client runs it for weighted zones (FACT, `FUN_140808c80` and
//! `FUN_140808440`; docs/research/w2-zone-layout-and-map.md section 4.4): Worley's 1996 sample
//! code with a seed added to each cube's hash. The layout takes only the id of the nearest
//! feature point, so that is all this module gives.

/// The feature count of a unit cube by the top byte of its hash, the exe's table at
/// `DAT_14135ECB0` (FACT; Worley's Poisson table, 256 entries summing to 665).
const POISSON: [u8; 256] = [
    4, 3, 1, 1, 1, 2, 4, 2, 2, 2, 5, 1, 0, 2, 1, 2, 2, 0, 4, 3, 2, 1, 2, 1, 3, 2, 2, 4, 2, 2, 5, 1,
    2, 3, 2, 2, 2, 2, 2, 3, 2, 4, 2, 5, 3, 2, 2, 2, 5, 3, 3, 5, 2, 1, 3, 3, 4, 4, 2, 3, 0, 4, 2, 2,
    2, 1, 3, 2, 2, 2, 3, 3, 3, 1, 2, 0, 2, 1, 1, 2, 2, 2, 2, 5, 3, 2, 3, 2, 3, 2, 2, 1, 0, 2, 1, 1,
    2, 1, 2, 2, 1, 3, 4, 2, 2, 2, 5, 4, 2, 4, 2, 2, 5, 4, 3, 2, 2, 5, 4, 3, 3, 3, 5, 2, 2, 2, 2, 2,
    3, 1, 1, 4, 2, 1, 3, 3, 4, 3, 2, 4, 3, 3, 3, 4, 5, 1, 4, 2, 4, 3, 1, 2, 3, 5, 3, 2, 1, 3, 1, 3,
    3, 3, 2, 3, 1, 5, 5, 4, 2, 2, 4, 1, 3, 4, 1, 5, 3, 3, 5, 3, 4, 3, 2, 2, 1, 1, 1, 1, 1, 2, 4, 5,
    4, 5, 4, 2, 1, 5, 1, 1, 2, 3, 3, 3, 2, 5, 2, 3, 3, 2, 0, 2, 1, 1, 4, 2, 1, 3, 2, 1, 2, 2, 3, 2,
    5, 5, 3, 4, 5, 5, 2, 4, 4, 5, 3, 2, 2, 2, 1, 4, 2, 3, 3, 4, 2, 5, 4, 2, 4, 2, 2, 2, 4, 5, 3, 2,
];

/// Worley's density adjustment: the point is scaled by it before the cubes are found.
const DENSITY: f64 = 0.39815;

/// The cube hash's multipliers for x, y and z.
const HASH: [u32; 3] = [702_395_077, 915_488_749, 2_120_969_693];

/// The LCG that steps through a cube's features.
const STEP_MUL: u32 = 1_402_024_253;
const STEP_ADD: u32 = 586_950_981;

/// Half a step of 2⁻³²: a feature coordinate is `(s + 0.5) / 2³²`.
const HALF: f64 = 1.164_153_218_269_348_1e-10;
const UNIT: f64 = 2.328_306_436_538_696_3e-10;

/// The integer part of a coordinate as the exe takes it: truncated, and 1 less when negative
/// (so a negative whole number loses 1 more than a floor would).
fn cube(v: f64) -> i32 {
    let t = v as i32;
    if v < 0.0 { t.wrapping_sub(1) } else { t }
}

/// The id of the feature point nearest to `point` (in noise units, before the density
/// adjustment), for `seed`. Squared Euclidean distance; the first feature wins a tie, and the
/// cubes are visited in the exe's order, the point's own first.
#[must_use]
pub(crate) fn nearest_id(point: [f64; 3], seed: u32) -> u32 {
    let p = [point[0] * DENSITY, point[1] * DENSITY, point[2] * DENSITY];
    let c = [cube(p[0]), cube(p[1]), cube(p[2])];
    let mut best = Nearest {
        dist: 999_999.9,
        id: 0,
    };
    best.cube(c, p, seed);
    let f = [
        p[0] - f64::from(c[0]),
        p[1] - f64::from(c[1]),
        p[2] - f64::from(c[2]),
    ];
    // Squared distances to the faces below (lo) and above (hi) the point, per axis.
    let lo = [f[0] * f[0], f[1] * f[1], f[2] * f[2]];
    let hi = [
        (1.0 - f[0]) * (1.0 - f[0]),
        (1.0 - f[1]) * (1.0 - f[1]),
        (1.0 - f[2]) * (1.0 - f[2]),
    ];
    // The 26 neighbours in the exe's order: the six faces, the twelve edges, the eight corners,
    // each visited only when its nearest face is nearer than the best so far.
    let (x5, y3, z4, x9, y2, z1) = (lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]);
    let faces: [([i32; 3], f64); 6] = [
        ([-1, 0, 0], x5),
        ([0, -1, 0], y3),
        ([0, 0, -1], z4),
        ([1, 0, 0], x9),
        ([0, 1, 0], y2),
        ([0, 0, 1], z1),
    ];
    let edges: [([i32; 3], f64); 12] = [
        ([-1, -1, 0], y3 + x5),
        ([-1, 0, -1], z4 + x5),
        ([0, -1, -1], z4 + y3),
        ([1, 1, 0], y2 + x9),
        ([1, 0, 1], z1 + x9),
        ([0, 1, 1], z1 + y2),
        ([-1, 1, 0], y2 + x5),
        ([-1, 0, 1], z1 + x5),
        ([0, -1, 1], z1 + y3),
        ([1, -1, 0], x9 + y3),
        ([1, 0, -1], x9 + z4),
        ([0, 1, -1], y2 + z4),
    ];
    let corners: [([i32; 3], f64); 8] = [
        ([-1, -1, -1], (y3 + x5) + z4),
        ([-1, -1, 1], (y3 + x5) + z1),
        ([-1, 1, -1], (y2 + x5) + z4),
        ([-1, 1, 1], (y2 + x5) + z1),
        ([1, -1, -1], (x9 + y3) + z4),
        ([1, -1, 1], (x9 + y3) + z1),
        ([1, 1, -1], (y2 + x9) + z4),
        ([1, 1, 1], (y2 + x9) + z1),
    ];
    for (d, face) in faces.into_iter().chain(edges).chain(corners) {
        if face < best.dist {
            best.cube([c[0] + d[0], c[1] + d[1], c[2] + d[2]], p, seed);
        }
    }
    best.id
}

/// The nearest feature found so far.
struct Nearest {
    dist: f64,
    id: u32,
}

impl Nearest {
    /// Tests the features of the unit cube `at` against the scaled point `p` (`FUN_140808440`).
    fn cube(&mut self, at: [i32; 3], p: [f64; 3], seed: u32) {
        let mut s = (at[1] as u32)
            .wrapping_mul(HASH[1])
            .wrapping_add((at[2] as u32).wrapping_mul(HASH[2]))
            .wrapping_add(seed)
            .wrapping_add((at[0] as u32).wrapping_mul(HASH[0]));
        let count = POISSON[(s >> 24) as usize];
        for _ in 0..count {
            let id = s.wrapping_mul(STEP_MUL).wrapping_add(STEP_ADD);
            let fx = id.wrapping_mul(STEP_MUL).wrapping_add(STEP_ADD);
            let fy = fx.wrapping_mul(STEP_MUL).wrapping_add(STEP_ADD);
            let fz = fy.wrapping_mul(STEP_MUL).wrapping_add(STEP_ADD);
            s = fz;
            let dx = (f64::from(at[0]) + HALF + f64::from(fx) * UNIT) - p[0];
            let dy = (f64::from(at[1]) + HALF + f64::from(fy) * UNIT) - p[1];
            let dz = (f64::from(at[2]) + HALF + f64::from(fz) * UNIT) - p[2];
            let dist = dy * dy + dx * dx + dz * dz;
            if dist < self.dist {
                self.dist = dist;
                self.id = id;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_poisson_table_is_worleys() {
        assert_eq!(POISSON.iter().map(|&n| u32::from(n)).sum::<u32>(), 665);
        assert_eq!(POISSON[..12], [4, 3, 1, 1, 1, 2, 4, 2, 2, 2, 5, 1]);
        assert_eq!(*POISSON.iter().max().unwrap(), 5);
    }

    /// Every feature of the cubes around a point, by brute force, without the exe's pruning.
    fn brute(point: [f64; 3], seed: u32) -> u32 {
        let p = [point[0] * DENSITY, point[1] * DENSITY, point[2] * DENSITY];
        let c = [cube(p[0]), cube(p[1]), cube(p[2])];
        let mut best = Nearest {
            dist: f64::MAX,
            id: 0,
        };
        for dx in -2..=2 {
            for dy in -2..=2 {
                for dz in -2..=2 {
                    best.cube([c[0] + dx, c[1] + dy, c[2] + dz], p, seed);
                }
            }
        }
        best.id
    }

    #[test]
    fn the_pruned_search_finds_the_nearest_feature() {
        for i in -60..60 {
            for j in -60..60 {
                let point = [f64::from(i) * 0.731 + 0.05, 1.0, f64::from(j) * 0.613 - 0.4];
                for seed in [0, 5, 1_691_916_900u32.wrapping_mul(7)] {
                    assert_eq!(
                        nearest_id(point, seed),
                        brute(point, seed),
                        "{point:?} {seed}"
                    );
                }
            }
        }
    }

    #[test]
    fn nearby_points_share_their_feature_and_seeds_differ() {
        let a = nearest_id([10.0, 1.0, 10.0], 77);
        assert_eq!(nearest_id([10.01, 1.0, 10.0], 77), a);
        let different = (0..20)
            .filter(|&s| nearest_id([10.0, 1.0, 10.0], s) != a)
            .count();
        assert!(different > 10);
    }

    #[test]
    fn a_negative_whole_coordinate_drops_one_more() {
        assert_eq!(cube(-2.0), -3);
        assert_eq!(cube(-1.5), -2);
        assert_eq!(cube(1.5), 1);
        assert_eq!(cube(0.0), 0);
    }
}
