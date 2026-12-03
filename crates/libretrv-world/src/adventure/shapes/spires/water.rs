//! spires01's water (survey 5.2), carved into the plain only and filled to the sea's level, 60,
//! flush with the plain:
//! - rivers along a noise's zero line: `m = width − |f|`, the depth `bank + slope · m` blocks
//!   (a 2-block step at the bank, then about 0.45 a block), at most `deepest`;
//! - shallow channels along Worley cell edges (`F2 − F1` under `width`, 1 deep, 2 on the edge
//!   itself), where a slow mask lets them, so they come in patches and meet the rivers.
//!
//! Each leaves a bank of dirt as wide as its `margin` on the plain beside it (OBSERVED: the
//! plain's columns 1 and 2 blocks from the water are dirt on 90 and 77 %, 0.1 % farther).

use serde::Deserialize;

use super::Fractal;
use crate::adventure::shapes::toolbox::lattice::Lattice;
use crate::adventure::shapes::toolbox::worley;
use crate::worldgen::mix;

/// The salts of its noises and lattice (ours).
const RIVERS: u64 = 0x5E_1A7E_0001;
const CHANNELS: u64 = 0x5E_1A7E_0002;
const MASK: u64 = 0x5E_1A7E_0003;

/// A row's water (data/shapes/spires.yaml `params.water`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Water {
    rivers: Rivers,
    channels: Channels,
    /// How far from another path's zone no water is carved, and over how many blocks more it
    /// comes to its full width (survey 5.2: none in the last 16 blocks before a border).
    pub(super) fade: [f64; 2],
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Rivers {
    noise: Fractal,
    width: f64,
    bank: f64,
    slope: f64,
    deepest: i32,
    margin: f64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Channels {
    cell: i32,
    jitter: f64,
    /// `F2 − F1` under which a channel runs, in blocks.
    width: f64,
    /// Under which it is 2 deep.
    deep: f64,
    mask: Fractal,
    level: f64,
    margin: f64,
}

/// What the water does to a plain column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Carve {
    /// Nothing: the plain's grass.
    Dry,
    /// The water's bank: dirt at the plain's level.
    Bank,
    /// Water this many blocks deep over a bed of dirt.
    Deep(i32),
}

impl Water {
    /// What the water does to the plain's block column `(x, z)`: `fade()` how wide the water runs
    /// there, 0 (none) to 1 (its full width), read only where it may run.
    pub(super) fn carve(&self, seed: u64, x: i32, z: i32, fade: impl FnOnce() -> f64) -> Carve {
        let (fx, fz) = (f64::from(x), f64::from(z));
        let (rv, ch) = (&self.rivers, &self.channels);
        let off = rv.noise.at(seed, RIVERS, fx, fz).abs();
        let edge = (ch.mask.at(seed, MASK, fx, fz) > ch.level).then(|| {
            let lattice = Lattice {
                cell: ch.cell,
                jitter: ch.jitter,
                salt: mix(seed ^ CHANNELS),
            };
            let cells = worley::cells(&lattice, fx + 0.5, fz + 0.5);
            cells.f2 - cells.f1
        });
        let river = off < rv.width + rv.margin;
        let channel = edge.is_some_and(|e| e < ch.width + ch.margin);
        if !river && !channel {
            return Carve::Dry;
        }
        let fade = fade();
        if fade <= 0.0 {
            return Carve::Dry;
        }
        let m = rv.width * fade - off;
        let river = if m > 0.0 {
            // A few blocks: the conversion is exact.
            ((rv.bank + rv.slope * m).floor() as i32).min(rv.deepest)
        } else {
            0
        };
        let channel = match edge {
            Some(e) if e < ch.deep * fade => 2,
            Some(e) if e < ch.width * fade => 1,
            _ => 0,
        };
        let depth = river.max(channel);
        if depth >= 1 {
            Carve::Deep(depth)
        } else if m > -rv.margin * fade || edge.is_some_and(|e| e < (ch.width + ch.margin) * fade) {
            Carve::Bank
        } else {
            Carve::Dry
        }
    }
}
