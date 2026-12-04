//! The city's heights (survey-neoncity 2.2 and 2.3): flat plots on a 40-block lattice and raised
//! blocks on a 10-block one, each lattice's phase the world's own.
//!
//! - A plot is flat at one of ten levels (OBSERVED: 98 % of the official squares' modes in 61,
//!   62, 64, 65, 67, 68, 69, 71, 72, 74), picked by the exe's two-octave simplex read at its
//!   centre and cut at the level shares' quantiles; equal neighbours make larger flat areas.
//! - A raised block stands where a faster simplex at its centre, jittered by a draw, passes a
//!   level: a tenth of the squares, in clusters (OBSERVED: 9.5 % of them 2 or more over their
//!   plot, a raised square's neighbour raised 56 to 59 % of the time). Its top is the plot at its
//!   centre plus a rise drawn from the official's quantiles (1 to 44, median 10), one height over
//!   the whole square, as 92 of the 102 official squares across a plot's edge keep.

use serde::Deserialize;

use crate::adventure::shapes::toolbox::noise::Simplex;
use crate::worldgen::mix;

/// The salts of the world's draws (ours).
const PHASES: u64 = 0x0E0_C17E_0001;
const OFFSETS: u64 = 0x0E0_C17E_0002;
const DRAWS: u64 = 0x0E0_C17E_0003;

/// Octaves of the exe's simplex at its defaults, read at `(x + offset) / scale` for a point `x`
/// in blocks.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Noise {
    scale: f32,
    #[serde(default = "one")]
    octaves: i32,
}

fn one() -> i32 {
    1
}

impl Noise {
    /// Its value at the block point `at` moved by `offset`.
    fn at(&self, offset: [f32; 2], at: [i32; 2]) -> f32 {
        // Points within a world's few hundred thousand blocks: whole numbers an f32 holds exactly.
        let read = |n: usize| (at[n] as f32 + offset[n]) / self.scale;
        Simplex::octaves(self.octaves).eval2(read(0), read(1))
    }
}

/// The plots (data/shapes/neon.yaml `plots`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Plots {
    /// Their side, in blocks.
    cell: i32,
    /// Their levels, low to high.
    levels: Vec<i32>,
    noise: Noise,
    /// The noise's values from which each next level holds: one fewer than the levels, rising.
    steps: Vec<f32>,
}

/// The raised blocks (data/shapes/neon.yaml `blocks`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Blocks {
    /// Their side, in blocks.
    cell: i32,
    noise: Noise,
    /// How far a draw moves the noise, either way.
    jitter: f64,
    /// The level the jittered noise passes where a block stands.
    above: f64,
    /// The rise over the plot by a draw: `[share, blocks]` points of its inverse distribution,
    /// from share 0 to 1, read linearly and rounded.
    rise: Vec<[f64; 2]>,
    /// The highest top a block reaches.
    top: i32,
    /// How far into the city a block's centre lies at least: the straight distance to its
    /// nearest site of another path's zone less that to its nearest of the city's, in blocks
    /// (twice the distance to that border; the blend's band, survey 4.1).
    pub(super) inner: f64,
}

/// The city of one world: its plots and blocks with the world's phases and offsets.
#[derive(Debug, Clone)]
pub(super) struct City {
    plots: Plots,
    blocks: Blocks,
    /// The plots' and the blocks' lattice phases, in blocks.
    plot_phase: [i32; 2],
    block_phase: [i32; 2],
    /// Where the plots' and the blocks' noises are read from.
    plot_offset: [f32; 2],
    block_offset: [f32; 2],
    seed: u64,
}

impl City {
    /// The city of the world whose row seed is `seed` (OBSERVED: the official phases and plots
    /// differ from world to world).
    pub(super) fn new(plots: Plots, blocks: Blocks, seed: u64) -> Result<Self, String> {
        let rising = plots.steps.windows(2).all(|pair| pair[0] < pair[1]);
        if plots.levels.is_empty() || plots.steps.len() + 1 != plots.levels.len() || !rising {
            return Err("plots: one rising step fewer than the levels".to_owned());
        }
        let first = blocks.rise.first().map(|point| point[0]);
        let last = blocks.rise.last().map(|point| point[0]);
        if first != Some(0.0) || last != Some(1.0) || plots.cell <= 0 || blocks.cell <= 0 {
            return Err("blocks: a rise from share 0 to 1, cells of a block or more".to_owned());
        }
        let draw = |salt: u64| mix(seed ^ salt);
        let phase = |salt: u64, cell: i32| {
            // Within the cell: the conversion is exact.
            [0, 1].map(|n| (draw(salt + n) % cell.unsigned_abs() as u64) as i32)
        };
        // Up to 65,535 blocks: whole numbers an f32 holds exactly.
        let offset = |salt: u64| [0, 1].map(|n| (draw(salt + n) >> 48) as f32);
        Ok(Self {
            plot_phase: phase(PHASES, plots.cell),
            block_phase: phase(PHASES + 2, blocks.cell),
            plot_offset: offset(OFFSETS),
            block_offset: offset(OFFSETS + 2),
            plots,
            blocks,
            seed,
        })
    }

    /// The level of the plot that holds the block column `(x, z)`.
    pub(super) fn plot(&self, x: i32, z: i32) -> i32 {
        let cell = self.plots.cell;
        let square = |n: usize, v: i32| (v - self.plot_phase[n]).div_euclid(cell);
        let centre = |n: usize, i: i32| i * cell + self.plot_phase[n] + cell / 2;
        let at = [centre(0, square(0, x)), centre(1, square(1, z))];
        let n = self.plots.noise.at(self.plot_offset, at);
        let k = self.plots.steps.iter().filter(|&&step| n >= step).count();
        self.plots.levels[k]
    }

    /// The top of the raised block over the block column `(x, z)`, if one stands there and
    /// `clear(centre)` holds for its centre's block column.
    pub(super) fn raised(
        &self,
        x: i32,
        z: i32,
        clear: impl FnOnce([i32; 2]) -> bool,
    ) -> Option<i32> {
        let blocks = &self.blocks;
        let cell = blocks.cell;
        let square = [
            (x - self.block_phase[0]).div_euclid(cell),
            (z - self.block_phase[1]).div_euclid(cell),
        ];
        let low = [0, 1].map(|n| square[n] * cell + self.block_phase[n]);
        let centre = low.map(|v| v + cell / 2);
        let jitter = blocks.jitter * (2.0 * self.draw(square, 0) - 1.0);
        let lifted = f64::from(blocks.noise.at(self.block_offset, centre)) + jitter;
        if lifted <= blocks.above || !clear(centre) {
            return None;
        }
        let rise = self.rise(self.draw(square, 1));
        Some((self.plot(centre[0], centre[1]) + rise).min(blocks.top))
    }

    /// The rise over its plot of a block whose draw is `u`.
    fn rise(&self, u: f64) -> i32 {
        let rise = &self.blocks.rise;
        let at = (rise.windows(2)).find(|pair| u <= pair[1][0]).map_or(
            rise[rise.len() - 1][1],
            |pair| {
                let ([p0, d0], [p1, d1]) = (pair[0], pair[1]);
                d0 + (d1 - d0) * (u - p0) / (p1 - p0)
            },
        );
        // 1 to 44 blocks: the conversion is exact.
        at.round() as i32
    }

    /// The `k`th draw of the block square `square`, 0 to 1.
    fn draw(&self, [i, j]: [i32; 2], k: u64) -> f64 {
        // The two's complement bits of the square's indices.
        let word = mix(self.seed ^ DRAWS ^ mix(k ^ mix(i as u64 ^ mix(j as u64))));
        (word >> 11) as f64 / (1u64 << 53) as f64
    }

    /// The highest top a block reaches.
    pub(super) fn ceiling(&self) -> i32 {
        let highest = self.plots.levels.iter().copied().max().unwrap_or_default();
        highest.max(self.blocks.top)
    }
}
