//! The level field the two dino paths share (survey-dino 4.1, 4.2): a fine noise and broad swells
//! over a mean, and rare domes, whose floor is the column's steps over its path's base; and the
//! channels, thin curved cuts a block under the base (two in their middles) where the ground lies
//! at it. At the family's seed, so the swamp and the forest step alike across their borders.

use serde::Deserialize;

use super::super::toolbox::lattice::Lattice;
use super::super::toolbox::noise::simplex2;
use crate::worldgen::{mix, smoothstep};

/// The salts of the noises' offsets and of the domes' lattice (ours).
const FINE: u64 = 0xD140_0000_0000_0001;
const SWELLS: u64 = 0xD140_0000_0000_0002;
const CHANNELS: u64 = 0xD140_0000_0000_0003;
const DOMES: u64 = 0xD140_0000_0000_0004;

/// A world's offset of a noise, `salt` its own: two whole numbers of blocks within ±32,768, so two
/// worlds' fields differ and one world's fields do not line up (ours: the official offsets are
/// UNKNOWN, survey 2.3).
fn offset(seed: u64, salt: u64) -> [f64; 2] {
    let word = mix(seed ^ salt);
    // 16 bits each: the conversions are exact.
    let along = |bits: u64| f64::from((bits & 0xFFFF) as u16) - 32_768.0;
    [along(word), along(word >> 16)]
}

/// The fine noise: `octaves` octaves of the exe's 2D simplex from `scale` blocks, each at twice the
/// last's frequency and half its weight, their mean `amp` times.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Fine {
    scale: f64,
    octaves: u32,
    amp: f64,
}

/// The swells: one octave at `scale` blocks over `level`, `amp` times.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Swells {
    scale: f64,
    level: f64,
    amp: f64,
}

/// The domes: on a lattice of `cell` blocks a dome in a share `chance` of its squares, its centre
/// in the middle `jitter` of its square, its radius and height between the pairs' values; it
/// rises `height · smoothstep((radius − r) / (flank · radius))` at `r` from its centre.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DomesRow {
    cell: i32,
    jitter: f64,
    chance: f64,
    radius: [f64; 2],
    height: [f64; 2],
    flank: f64,
}

/// The channels: where one octave at `scale` blocks lies within `width` of 0 and the field under
/// `below`, the ground at the base lies a block lower, two within `deep`.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ChannelsRow {
    scale: f64,
    width: f64,
    deep: f64,
    below: f64,
}

/// The family file's `level` block.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LevelRow {
    mean: f64,
    fine: Fine,
    swells: Swells,
    domes: DomesRow,
    channels: ChannelsRow,
}

/// The level field of a world.
#[derive(Debug, Clone)]
pub(super) struct Level {
    row: LevelRow,
    fine: Vec<[f64; 2]>,
    swells: [f64; 2],
    channels: [f64; 2],
    domes: Lattice,
    /// How far a dome reaches, in whole blocks.
    reach: i32,
}

impl Level {
    pub(super) fn new(row: LevelRow, seed: u64) -> Result<Self, String> {
        let d = row.domes;
        if d.cell <= 0 || d.radius[1] < d.radius[0] || 2.0 * d.radius[1] >= f64::from(d.cell) {
            return Err("level: a dome's radius within half its cell".to_owned());
        }
        Ok(Self {
            row,
            fine: (0..u64::from(row.fine.octaves))
                .map(|octave| offset(seed, FINE + octave))
                .collect(),
            swells: offset(seed, SWELLS),
            channels: offset(seed, CHANNELS),
            domes: Lattice {
                cell: d.cell,
                jitter: d.jitter,
                salt: mix(seed ^ DOMES),
            },
            // Under half the cell: the conversion is exact.
            reach: d.radius[1].ceil() as i32,
        })
    }

    /// The field at the block column `(x, z)`: its floor is the column's steps over the base.
    pub(super) fn at(&self, x: i32, z: i32) -> f64 {
        let (x, z) = (f64::from(x), f64::from(z));
        let Fine { scale, amp, .. } = self.row.fine;
        let (mut sum, mut weight, mut weights) = (0.0, 1.0, 0.0);
        let mut wave = scale;
        for &[ox, oz] in &self.fine {
            sum += weight * simplex2((x + ox) / wave, (z + oz) / wave);
            weights += weight;
            weight /= 2.0;
            wave /= 2.0;
        }
        let Swells {
            scale,
            level,
            amp: rise,
        } = self.row.swells;
        let [sx, sz] = self.swells;
        let swell = simplex2((x + sx) / scale, (z + sz) / scale);
        self.row.mean + amp * sum / weights + rise * (swell - level).max(0.0) + self.dome(x, z)
    }

    /// The domes' rise at the block column whose centre is `(x, z)`: the highest near it.
    fn dome(&self, x: f64, z: f64) -> f64 {
        let d = self.row.domes;
        // A world's block columns: the conversions are exact.
        let cells = self.domes.cells_near(x as i32, z as i32, self.reach);
        let mut rise: f64 = 0.0;
        for cell in cells {
            if self.domes.draw(cell, 2) >= d.chance {
                continue;
            }
            let [px, pz] = self.domes.point(cell);
            let (dx, dz) = (x + 0.5 - px, z + 0.5 - pz);
            let r = (dx * dx + dz * dz).sqrt();
            let radius = d.radius[0] + (d.radius[1] - d.radius[0]) * self.domes.draw(cell, 3);
            if r >= radius {
                continue;
            }
            let height = d.height[0] + (d.height[1] - d.height[0]) * self.domes.draw(cell, 4);
            rise = rise.max(height * smoothstep((radius - r) / (d.flank * radius)));
        }
        rise
    }

    /// The steps over the base of a column whose field is `f`.
    pub(super) fn steps(f: f64) -> i32 {
        // A few blocks: the conversion is exact.
        f.floor().max(0.0) as i32
    }

    /// How deep a channel cuts the block column `(x, z)` under its base: 0, 1 or 2 (survey 4.2:
    /// on base-level ground only, where the field stays under its `below`).
    pub(super) fn channel(&self, x: i32, z: i32) -> i32 {
        let c = self.row.channels;
        let [ox, oz] = self.channels;
        let n = simplex2((f64::from(x) + ox) / c.scale, (f64::from(z) + oz) / c.scale).abs();
        if n >= c.width || self.at(x, z) >= c.below {
            0
        } else if n < c.deep {
            2
        } else {
            1
        }
    }
}
