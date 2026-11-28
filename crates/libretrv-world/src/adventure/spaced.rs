//! The spaced sampler the ore nodes ([`super::ore`]) and the harvest layers ([`super::harvest`])
//! share: per 64-block square, candidate points at random block columns, a count of a mean set so
//! that, once a candidate within the spacing of one of higher priority is dropped, the wanted
//! number of points stand per block column (OBSERVED: no two official ore nodes' centres within
//! 11, no two plants of one harvest layer within 6). The result depends on no order, and a
//! square's points are the same whichever square asks, so the spacing holds across squares.
//!
//! Every draw is an integer hash and every number an `f64` operation exact under IEEE 754, so the
//! points are the same on every machine.

use super::underground::unit;
use crate::worldgen::mix;

/// The edge of the squares candidates are drawn in, in blocks.
pub const SQUARE: i32 = 64;

/// The slots a square's candidates are drawn in: each holds one by a chance, so a square holds a
/// binomial count, near enough a Poisson one.
const SLOTS: u64 = 128;

/// The farthest a spacing reaches, in blocks: the squares around a square hold every candidate
/// that may drop one of its own.
pub const MOST_SPACING: f64 = SQUARE as f64;

/// A candidate point: its block column, its priority and its seed, from which the user draws the
/// rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Candidate {
    /// Its block column, x and z.
    pub at: [i32; 2],
    /// Its priority: of two within the spacing, the higher stays.
    pub priority: u64,
    /// Its own seed.
    pub seed: u64,
}

/// A layer of spaced points: its salt, its candidates' density per block column and its spacing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spaced {
    salt: u64,
    density: f64,
    spacing: f64,
}

impl Spaced {
    /// The points of salt `salt`, `kept` of them per block column standing no two within
    /// `spacing` blocks (at most [`MOST_SPACING`]; 0 for none).
    #[must_use]
    pub fn new(salt: u64, kept: f64, spacing: f64) -> Self {
        let spacing = spacing.clamp(0.0, MOST_SPACING);
        Self {
            salt,
            density: candidate_density(kept, spacing),
            spacing,
        }
    }

    /// The square holding the block coordinate `v`.
    #[must_use]
    pub fn square_of(v: i32) -> i32 {
        v.div_euclid(SQUARE)
    }

    /// The candidates of the square `(gx, gz)` that no candidate of higher priority within the
    /// spacing drops, those of the squares around it included.
    #[must_use]
    pub fn kept(&self, gx: i32, gz: i32) -> Vec<Candidate> {
        let own = candidates(self.salt, self.density, gx, gz);
        if self.spacing <= 0.0 {
            return own;
        }
        let mut around = Vec::new();
        for ax in gx - 1..=gx + 1 {
            for az in gz - 1..=gz + 1 {
                around.extend(candidates(self.salt, self.density, ax, az));
            }
        }
        let spacing2 = self.spacing * self.spacing;
        own.into_iter()
            .filter(|c| {
                !around.iter().any(|o| {
                    let (dx, dz) = (f64::from(o.at[0] - c.at[0]), f64::from(o.at[1] - c.at[1]));
                    o.priority > c.priority && dx * dx + dz * dz < spacing2
                })
            })
            .collect()
    }
}

/// The candidates of the square `(gx, gz)`, `density` per block column.
fn candidates(salt: u64, density: f64, gx: i32, gz: i32) -> Vec<Candidate> {
    let square = mix(salt ^ mix((gx as u64) ^ mix(gz as u64 ^ 0x5C)));
    let area = f64::from(SQUARE * SQUARE);
    let chance = (density * area / SLOTS as f64).min(1.0);
    (0..SLOTS)
        .map(|slot| mix(square ^ mix(slot ^ 0x5107)))
        .filter(|&seed| unit(seed) < chance)
        .map(|seed| {
            // Within the square: the conversions are exact.
            let along = |salt: u64| (mix(seed ^ salt) % SQUARE as u64) as i32;
            Candidate {
                at: [gx * SQUARE + along(1), gz * SQUARE + along(2)],
                priority: mix(seed ^ 3),
                seed,
            }
        })
        .collect()
}

/// The candidates' density per block column that leaves `kept` per block column once a candidate
/// within `spacing` of one of higher priority is dropped: `(1 - e^(-λA)) / A = kept` for `A` the
/// disc of `spacing`, solved by bisection with a series for the exponential, so every machine
/// gets the same density. Past the most a spacing leaves, the most.
fn candidate_density(kept: f64, spacing: f64) -> f64 {
    let area = std::f64::consts::PI * spacing * spacing;
    if area <= 0.0 || kept <= 0.0 {
        return kept.max(0.0);
    }
    // The mean of the candidates near one, x = λA, solves 1 - e^(-x) = kept A.
    let target = (kept * area).min(0.999_99);
    let (mut low, mut high) = (0.0, 12.0);
    for _ in 0..64 {
        let middle = (low + high) / 2.0;
        if 1.0 - 1.0 / exp(middle) < target {
            low = middle;
        } else {
            high = middle;
        }
    }
    high / area
}

/// `e^x` for `x` in 0 to 12 by its series, in exact operations.
fn exp(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    for n in 1..80 {
        term *= x / f64::from(n);
        sum += term;
    }
    sum
}
