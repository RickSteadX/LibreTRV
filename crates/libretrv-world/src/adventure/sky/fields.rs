//! The Skylands' field kit (sky plan U2): pure functions the slab and island grounds share, each
//! taking its numbers as parameters (skylands.yaml's `ground.fields` and `ground.ramps`).
//!
//! - **The family fields** ([`Field`]): the highland stone top S ([`highland`]) and the undead top
//!   H ([`undead`], its stone top H − [`UNDEAD_SOIL`]), world-space and per block column, never
//!   per hex. Each has its own salt: the two families' fields are independent, with no blend at a
//!   family border (OBSERVED, gap-1-4 §5: on 6 of 7 borders the mean difference is independence's).
//! - **The outline distance** d ([`Outline::distance`]): from a column's corner to its hex's
//!   warped outline, positive inside (OBSERVED, gap-1-4 §3: the rims fit it at the corner, not the
//!   centre).
//! - **The foreign-column distance** ([`nearest_column`], [`foreign_distance`]) and the **bridge
//!   test** ([`bridged`]): to the nearest column of another hex, or of another (host, alternate),
//!   and whether a map column lies too far from a foreign zone for its hex borders to ramp
//!   (INFERRED, gap-1-5 §2-§3).
//! - **The ramps**: the slabs' smooth-min rim ([`slab_ramp`]) and the discs' and radiant home's
//!   linear one ([`ramp`]).
//! - **The quantile map** ([`quantile`], [`fractal_rank`]): a smooth noise's uniform rank through
//!   a table of quantiles (gen-radiant_bigisland §10.3, gap-1-5 §5.3).
//! - **cellularisland** ([`cellular_island`], FACT) and the **squares** ([`square`],
//!   [`square_centre`]).
//!
//! d matters only below 21-25 (the ramps) and up to 44 (the bridge): a caller keeps one
//! [`Outline`] per hex and measures near borders only.

use super::super::fractal;
use crate::columns::COLUMN_EDGE;
use crate::worldgen::mix;
use crate::zones::{Hex, ZoneLayout};

/// A family's field (INFERRED form, gap-1-4 §5): `clamp(round(mean + amp·fractal(x, z, wave)),
/// low, high)`, the fractal the adventure ground's (three octaves of value noise, gain 1/2).
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    /// The field's middle, a `y`.
    pub mean: f64,
    /// How far the fractal moves it, in blocks.
    pub amp: f64,
    /// The fractal's longest wavelength, in blocks.
    pub wave: f64,
    /// The lowest and the highest `y` it takes.
    pub clamp: [i32; 2],
}

impl Field {
    /// The field at the block column (x, z), its noise of `seed`.
    #[must_use]
    pub fn at(&self, seed: u64, x: i32, z: i32) -> i32 {
        let v = self.mean + self.amp * fractal(seed, x, z, self.wave);
        // A y: the conversion is exact.
        (v.round() as i32).clamp(self.clamp[0], self.clamp[1])
    }
}

/// The highland field's and the undead field's salts (ours).
const HIGHLAND_SALT: u64 = 0x534B_5948;
const UNDEAD_SALT: u64 = 0x534B_5955;

/// The undead top's cells over its stone (OBSERVED, gap-1-4 §5: the stone top is H − 3).
pub const UNDEAD_SOIL: i32 = 3;

/// The highland stone top S at the block column (x, z) of the world of `seed`. Skylands: 85.15,
/// 21.3, 64, [79, 92], tuned with this fractal to gap-1-4 §5's pooled targets (79 on 19.8 %, 92
/// on 17.2 %, autocorrelation .93/.79/.47 at 8/16/32); the notes' stand-in fit was 85.5, 22, 64.
#[must_use]
pub fn highland(field: &Field, seed: u64, x: i32, z: i32) -> i32 {
    field.at(mix(seed ^ HIGHLAND_SALT), x, z)
}

/// The undead top H at the block column (x, z) of the world of `seed`, isotropic. Skylands: 95.5,
/// 24, 168, [85, 104], tuned the same way (85 on 8.4 %, autocorrelation .99/.97/.865 at
/// 8/16/32); the notes' fit was 95.5, 25, 144, its correlation too short.
#[must_use]
pub fn undead(field: &Field, seed: u64, x: i32, z: i32) -> i32 {
    field.at(mix(seed ^ UNDEAD_SALT), x, z)
}

/// A hex's warped outline as the fields measure from it: the client's polygon
/// ([`ZoneLayout::warped_cell_at`]'s), its edges cut into pieces of 20 blocks at most and warped.
/// A caller builds one per hex and keeps it.
#[derive(Debug, Clone, PartialEq)]
pub struct Outline {
    points: Vec<[f64; 2]>,
}

impl Outline {
    /// `hex`'s warped outline in `layout`.
    #[must_use]
    pub fn of(layout: &ZoneLayout, hex: Hex) -> Self {
        let points = (layout.warped_edges(hex).into_iter())
            .flat_map(|(points, _)| points)
            .map(|point| point.map(f64::from))
            .collect();
        Self { points }
    }

    /// The outline through `points`, in order.
    #[must_use]
    pub fn new(points: Vec<[f64; 2]>) -> Self {
        Self { points }
    }

    /// d: the Euclidean distance from the corner (x, z) of the block column (x, z) to the outline,
    /// positive inside it and negative outside (inside as [`ZoneLayout::warped_cell_at`] tests it:
    /// an odd number of edges cross the line towards +x).
    #[must_use]
    pub fn distance(&self, x: i32, z: i32) -> f64 {
        let (px, pz) = (f64::from(x), f64::from(z));
        let (mut nearest, mut inside) = (f64::INFINITY, false);
        let n = self.points.len();
        for at in 0..n {
            let (a, b) = (self.points[at], self.points[(at + 1) % n]);
            if (a[1] > pz) != (b[1] > pz) && px < a[0] + (pz - a[1]) / (b[1] - a[1]) * (b[0] - a[0])
            {
                inside = !inside;
            }
            let (ex, ez) = (b[0] - a[0], b[1] - a[1]);
            let length = ex * ex + ez * ez;
            let t = if length > 0.0 {
                (((px - a[0]) * ex + (pz - a[1]) * ez) / length).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (dx, dz) = (a[0] + t * ex - px, a[1] + t * ez - pz);
            nearest = nearest.min(dx * dx + dz * dz);
        }
        if inside {
            nearest.sqrt()
        } else {
            -nearest.sqrt()
        }
    }
}

/// The Euclidean distance between block columns from the box of columns `low` to `high` (both
/// in) to the nearest column where `foreign` holds, 0 for one in the box; `None` when none lies
/// within `reach`. It reads rings out from the box until no column farther out can be nearer.
#[must_use]
pub fn nearest_column(
    low: [i32; 2],
    high: [i32; 2],
    reach: i32,
    mut foreign: impl FnMut(i32, i32) -> bool,
) -> Option<f64> {
    let gap = |v: i32, low: i32, high: i32| i64::from((low - v).max(v - high).max(0));
    let mut best = i64::MAX;
    for ring in 0..=reach.max(0) {
        let r = i64::from(ring);
        if best <= r * r {
            break;
        }
        for x in low[0] - ring..=high[0] + ring {
            let dx = gap(x, low[0], high[0]);
            let mut visit = |z: i32| {
                let dz = gap(z, low[1], high[1]);
                let squared = dx * dx + dz * dz;
                if squared < best && foreign(x, z) {
                    best = squared;
                }
            };
            if dx == r {
                (low[1] - ring..=high[1] + ring).for_each(&mut visit);
            } else {
                visit(low[1] - ring);
                visit(high[1] + ring);
            }
        }
    }
    let reach = i64::from(reach.max(0));
    // A squared distance of a few thousand: the conversion is exact.
    (best <= reach * reach).then(|| (best as f64).sqrt())
}

/// The distance from the block column (x, z) to the nearest column of another `label`
/// ([`nearest_column`]): gap-1-5's two flavours, another hex (§2, the radiant bridge's ramp) or
/// another (host zone, alternate) (§3.2, the discs'), each column labelled at its corner.
#[must_use]
pub fn foreign_distance<L: PartialEq>(
    x: i32,
    z: i32,
    reach: i32,
    label: impl Fn(i32, i32) -> L,
) -> Option<f64> {
    let own = label(x, z);
    nearest_column([x, z], [x, z], reach, |cx, cz| label(cx, cz) != own)
}

/// Whether the map column with its least corner at (x0, z0) is bridged: whether its box of block
/// columns lies more than `reach` from every column where `foreign` holds (a foreign zone's), so
/// that no hex border in it ramps (INFERRED, gap-1-5 §2: 44 from the box, between the ramped
/// map columns' 42.1 and the full ones' 46.0 at the one streamed radiant bridge; the discs follow
/// it, §3.2).
#[must_use]
pub fn bridged(x0: i32, z0: i32, reach: f64, foreign: impl FnMut(i32, i32) -> bool) -> bool {
    let far = [x0 + COLUMN_EDGE - 1, z0 + COLUMN_EDGE - 1];
    // A reach of tens of blocks: the conversion is exact.
    nearest_column([x0, z0], far, reach.ceil() as i32, foreign).is_none_or(|r| r > reach)
}

/// The polynomial smooth minimum of `a` and `b` with knee `k`: min(a, b) − h²·k/4, with h =
/// max(k − |a − b|, 0)/k.
#[must_use]
pub fn smin(a: f64, b: f64, k: f64) -> f64 {
    if k <= 0.0 {
        return a.min(b);
    }
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k / 4.0
}

/// A slab's thickness at the outline distance `d` (OBSERVED fit, gap-1-4 §3, one curve for the
/// highland and the undead slab, rms 1.22 and 0.49): smin(full·d/width, full, knee·full), 0
/// outside. Skylands: width 20, knee 0.135; full 72.07 highland and 37 undead.
#[must_use]
pub fn slab_ramp(d: f64, full: f64, width: f64, knee: f64) -> f64 {
    (full * smin(d / width, 1.0, knee)).max(0.0)
}

/// The discs' and the radiant home's ramp at the foreign-column distance `d`: clamp((d −
/// start)/width, 0, 1) (OBSERVED, gap-1-5 §3.2: start 0.5 and width 20 within 0.03 of the discs'
/// depth share at every d from 3; INFERRED for the radiant home, §2).
#[must_use]
pub fn ramp(d: f64, start: f64, width: f64) -> f64 {
    ((d - start) / width).clamp(0.0, 1.0)
}

/// The value at the uniform rank `u` of `table`, its quantiles at 0, 1/(n − 1), ..., 1 (the
/// notes' 5 % steps with 21), linear between two (gen-radiant_bigisland §10.3, gap-1-5 §5.3).
#[must_use]
pub fn quantile(u: f64, table: &[f64]) -> f64 {
    let Some(last) = table.len().checked_sub(1).filter(|&last| last > 0) else {
        return table.first().copied().unwrap_or(0.0);
    };
    // A table of tens: the conversions are exact.
    let at = u.clamp(0.0, 1.0) * last as f64;
    let step = (at.floor() as usize).min(last - 1);
    let t = at - step as f64;
    table[step] + (table[step + 1] - table[step]) * t
}

/// The fractal's values at its uniform ranks 0, 1/40, ..., 1 (ours, measured over 1.44 million
/// columns of three seeds at wavelength 64; the ends its bounds).
const FRACTAL_QUANTILES: [f64; 41] = [
    -1.0000, -0.5548, -0.4768, -0.4239, -0.3822, -0.3469, -0.3151, -0.2860, -0.2588, -0.2336,
    -0.2094, -0.1858, -0.1631, -0.1409, -0.1190, -0.0979, -0.0772, -0.0567, -0.0360, -0.0159,
    0.0043, 0.0245, 0.0447, 0.0648, 0.0850, 0.1056, 0.1265, 0.1476, 0.1696, 0.1922, 0.2156, 0.2399,
    0.2654, 0.2925, 0.3213, 0.3527, 0.3875, 0.4282, 0.4794, 0.5532, 1.0000,
];

/// The uniform rank of the fractal's value `v` ([`Field`]'s): the share of its values below `v`,
/// linear between the measured table's steps (`FRACTAL_QUANTILES`).
#[must_use]
pub fn fractal_rank(v: f64) -> f64 {
    let table = &FRACTAL_QUANTILES;
    let last = table.len() - 1;
    let above = table.partition_point(|&q| q <= v);
    if above == 0 {
        return 0.0;
    }
    if above > last {
        return 1.0;
    }
    let (low, high) = (table[above - 1], table[above]);
    // A table of tens: the conversions are exact.
    ((above - 1) as f64 + (v - low) / (high - low)) / last as f64
}

/// cellularisland's value (FACT, the exe's `140800c80`, gap-1-4 §8) from the distances `f1` and
/// `f2` to the nearest and the second nearest feature and the nearest's height `h`: (h·edge −
/// h)·e + h with e = clamp01(2·f1/(f1 + f2)). With the default edge 0, a cone of height h at the
/// feature and 0 on its cell's border. The exe's h is (r − 1)·clamp01(randomness) + 1, r the
/// feature's xorshift draw (randomness 1 by default).
#[must_use]
pub fn cellular_island(f1: f64, f2: f64, h: f64, edge: f64) -> f64 {
    let sum = f1 + f2;
    let e = if sum > 0.0 {
        (2.0 * f1 / sum).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (h * edge - h) * e + h
}

/// The index along one axis of the `size`-block square holding `v`: floor(v/size) (gap-1-1 §3,
/// gap-1-7 §4.1: world-aligned 128-squares).
#[must_use]
pub fn square(v: f64, size: i32) -> i32 {
    // A world's coordinate over a square's edge: the conversion is exact.
    (v / f64::from(size)).floor() as i32
}

/// The middle along one axis of the `size`-block square holding `v`: floor(v/size)·size + size/2
/// (OBSERVED, gap-1-1 §3: a Large's plug on its site's 128-square's middle).
#[must_use]
pub fn square_centre(v: f64, size: i32) -> i32 {
    square(v, size) * size + size / 2
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window's edge (sky plan U2 test 1).
    const WINDOW: i32 = 2_400;

    /// The seeds whose windows the field statistics pool: one window's own spread is about 1 %
    /// at the ends.
    const SEEDS: [u64; 5] = [676_893_758, 1, 2, 3, 4];

    /// A field's shares at its two clamps and its autocorrelation at lags 8, 16 and 32 over
    /// [`SEEDS`]' windows: the Pearson correlation of every pair at the lag along x (every 8th
    /// row) and along z (every 8th line), the mean of the windows'.
    fn statistics(value: impl Fn(u64, i32, i32) -> i32, clamp: [i32; 2]) -> ([f64; 2], [f64; 3]) {
        let (mut ends, mut correlations) = ([0.0; 2], [0.0; 3]);
        let windows = SEEDS.len() as f64;
        for seed in SEEDS {
            let lines = |along_x: bool| -> Vec<Vec<f64>> {
                (0..WINDOW / 8)
                    .map(|line| {
                        (0..WINDOW)
                            .map(|at| {
                                let (x, z) = if along_x {
                                    (at, 8 * line)
                                } else {
                                    (8 * line, at)
                                };
                                f64::from(value(seed, x, z))
                            })
                            .collect()
                    })
                    .collect()
            };
            let (rows, columns) = (lines(true), lines(false));
            let count = rows.iter().flatten().count() as f64;
            for (end, v) in ends.iter_mut().zip(clamp.map(f64::from)) {
                *end += rows.iter().flatten().filter(|&&s| s == v).count() as f64 / count / windows;
            }
            for (correlation, lag) in correlations.iter_mut().zip([8, 16, 32]) {
                let mut sums = [0.0; 5];
                for line in rows.iter().chain(&columns) {
                    for (a, b) in line.iter().zip(&line[lag..]) {
                        sums[0] += a;
                        sums[1] += b;
                        sums[2] += a * a;
                        sums[3] += b * b;
                        sums[4] += a * b;
                    }
                }
                let n = (rows.len() + columns.len()) as f64 * (WINDOW as usize - lag) as f64;
                let [a, b, aa, bb, ab] = sums.map(|s| s / n);
                *correlation += (ab - a * b) / ((aa - a * a) * (bb - b * b)).sqrt() / windows;
            }
        }
        (ends, correlations)
    }

    /// Sky plan U2 test 1: the fields' tuned numbers meet the pooled targets of gap-1-4 §5 within
    /// 1 % at the ends and 0.05 in autocorrelation.
    #[test]
    fn family_fields_match_the_pooled_targets() {
        let near = |got: &[f64], want: &[f64], within: f64| {
            (got.iter().zip(want)).all(|(got, want)| (got - want).abs() <= within)
        };
        let s = Field {
            mean: 85.15,
            amp: 21.3,
            wave: 64.0,
            clamp: [79, 92],
        };
        let (ends, ac) = statistics(|seed, x, z| highland(&s, seed, x, z), s.clamp);
        assert!(near(&ends, &[0.198, 0.172], 0.01), "S ends {ends:?}");
        assert!(
            near(&ac, &[0.93, 0.79, 0.47], 0.05),
            "S autocorrelation {ac:?}"
        );
        let h = Field {
            mean: 95.5,
            amp: 24.0,
            wave: 168.0,
            clamp: [85, 104],
        };
        let (ends, ac) = statistics(|seed, x, z| undead(&h, seed, x, z), h.clamp);
        assert!(near(&ends[..1], &[0.084], 0.01), "H ends {ends:?}");
        assert!(
            near(&ac, &[0.99, 0.97, 0.865], 0.05),
            "H autocorrelation {ac:?}"
        );
    }

    /// Sky plan U2 test 2: the rim table's smooth-min row (gap-1-4 §3), taken at the middle of each
    /// half-block bin of d as the table takes it.
    #[test]
    fn slab_ramp_follows_the_rim_table() {
        let full = 72.07;
        for (d, share) in [(0.0, 0.013), (10.0, 0.514), (20.0, 0.974), (23.0, 1.0)] {
            let got = slab_ramp(d + 0.25, full, 20.0, 0.135) / full;
            assert!((got - share).abs() <= 0.002, "d {d}: {got}");
        }
        assert_eq!(slab_ramp(-3.0, full, 20.0, 0.135), 0.0);
        assert!((ramp(10.5, 0.5, 20.0) - 0.5).abs() < 1e-12);
    }

    /// The outline distance is signed by the outline, and the column distances are Euclidean,
    /// exact within their reach, and `None` beyond it; a map column 44 from a foreign one ramps,
    /// 45 does not.
    #[test]
    fn outline_and_column_distances() {
        let square = Outline::new(vec![[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]]);
        assert_eq!(square.distance(5, 10), 5.0);
        assert_eq!(square.distance(25, 10), -5.0);
        let corner = |x: i32, z: i32| x >= 3 && z >= 4;
        assert_eq!(nearest_column([0, 0], [0, 0], 8, corner), Some(5.0));
        assert_eq!(nearest_column([0, 0], [0, 0], 4, corner), None);
        assert_eq!(foreign_distance(0, 0, 8, |x, _| x >= 7), Some(7.0));
        let foreign = |x: i32, _| x >= 100;
        assert!(!bridged(41, 0, 44.0, foreign));
        assert!(bridged(40, 0, 44.0, foreign));
    }

    /// The fractal's ranks are uniform within 1 % a decile, and a rank maps through a table of
    /// quantiles; the cone and the squares as the notes give them.
    #[test]
    fn ranks_quantiles_cones_and_squares() {
        let mut deciles = [0.0_f64; 10];
        let mut n = 0.0;
        for z in (0..WINDOW).step_by(5) {
            for x in (0..WINDOW).step_by(3) {
                let u = fractal_rank(fractal(mix(7), x, z, 24.0));
                deciles[((u * 10.0) as usize).min(9)] += 1.0;
                n += 1.0;
            }
        }
        assert!(
            deciles.iter().all(|&c| (c / n - 0.1).abs() <= 0.01),
            "{deciles:?}"
        );
        // gen-radiant_bigisland §4's interior stone level S.
        let s = [
            87.0, 92.0, 92.0, 92.0, 92.0, 92.0, 92.0, 92.0, 92.0, 93.0, 94.0, 98.0, 100.0, 101.0,
            101.0, 101.0, 101.0, 101.0, 101.0, 101.0, 102.0,
        ];
        assert_eq!(quantile(0.5, &s), 94.0);
        assert_eq!(quantile(0.025, &s), 89.5);
        assert_eq!(quantile(1.0, &s), 102.0);
        assert_eq!(cellular_island(0.0, 10.0, 0.8, 0.0), 0.8);
        assert_eq!(cellular_island(5.0, 5.0, 0.8, 0.0), 0.0);
        assert_eq!((square(-1.0, 128), square_centre(-1.0, 128)), (-1, -64));
        assert_eq!(square_centre(130.5, 128), 192);
    }
}
