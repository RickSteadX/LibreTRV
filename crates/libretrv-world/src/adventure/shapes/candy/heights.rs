//! Candoria's three grounds (survey-candy 2 and 4.3-4.5): the height each path's field gives
//! before any carve. The Sugar Steppes rise in flat terraces about 10 blocks apart; the Cupcake
//! Canyon is a flat plain with tilted mesas behind cliffs and sunken floors; the Cocoa Craters a
//! flat plain with flat plateaus about 12 higher. Rare flat-topped cone peaks stand on the
//! Steppes and the Craters. The fits are statistical, not the official node trees.

use serde::Deserialize;

use crate::adventure::shapes::toolbox::fbm::fbm_at;
use crate::adventure::shapes::toolbox::lattice::Lattice;
use crate::worldgen::{mix, smoothstep};

/// `amp` times `octaves` octaves of trvd's value noise, the longest `wave` blocks, each next
/// half the last's wavelength and weight: in `-amp` to `amp`.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Noise {
    pub(super) amp: f64,
    pub(super) wave: f64,
    #[serde(default = "one")]
    pub(super) octaves: u32,
}

fn one() -> u32 {
    1
}

impl Noise {
    /// Its value at `(x, z)`, its lattice drawn from `seed` and `salt`.
    pub(super) fn at(&self, seed: u64, salt: u64, x: f64, z: f64) -> f64 {
        self.amp * fbm_at(mix(seed ^ salt), x, z, self.wave, self.octaves, 0.5)
    }
}

/// The salts of the grounds' noises (ours).
const LEVELS: u64 = 0xCA4D_0001;
const JITTER: u64 = 0xCA4D_0002;
const DETAIL: u64 = 0xCA4D_0003;
const MESAS: u64 = 0xCA4D_0004;
const CLIFFS: u64 = 0xCA4D_0005;
const SUNKEN: u64 = 0xCA4D_0006;
const SWELL: u64 = 0xCA4D_0007;
const PLATEAUS: u64 = 0xCA4D_0008;
const PEAKS: u64 = 0xCA4D_0009;

/// The Sugar Steppes' terraces: level `k` at `base + step k` moved by its own `jitter`, `levels`
/// choosing it (`levels + lift` within 0 to `most`, its fraction past `riser[0]` easing up to the
/// next level by `riser[1]`), and a rounded `detail` over it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Steppes {
    pub(super) base: f64,
    step: f64,
    levels: Noise,
    lift: f64,
    most: f64,
    riser: [f64; 2],
    jitter: Noise,
    detail: Noise,
}

impl Steppes {
    pub(super) fn at(&self, seed: u64, x: f64, z: f64) -> f64 {
        let u = (self.levels.at(seed, LEVELS, x, z) + self.lift).clamp(0.0, self.most);
        let k = u.floor();
        let rise = smoothstep((u - k - self.riser[0]) / (self.riser[1] - self.riser[0]));
        let level = |k: f64| {
            // A level's own jitter: an octave of its own (at most a handful of levels).
            let octave = Noise {
                octaves: 1,
                ..self.jitter
            };
            self.base + self.step * k + octave.at(seed, JITTER ^ k.to_bits(), x, z)
        };
        let (low, high) = (level(k), level(k + 1.0));
        low + rise * (high - low) + self.detail.at(seed, DETAIL, x, z).round()
    }
}

/// The Cupcake Canyon: a `plain` roughened by a rounded `rough`; mesas where `mesas` passes
/// `level`, their tops `rise` a unit higher inward over a `cliff` at their edge; sunken floors
/// `depth` under the plain where `sunken` falls under `low`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Canyon {
    pub(super) plain: f64,
    rough: Noise,
    mesas: Noise,
    level: f64,
    rise: f64,
    /// The cliff: `cliff.amp n + lift`, rounded and within `cliffs`.
    cliff: Noise,
    lift: f64,
    cliffs: [f64; 2],
    sunken: Noise,
    low: f64,
    depth: f64,
}

impl Canyon {
    pub(super) fn at(&self, seed: u64, x: f64, z: f64) -> f64 {
        let mut height = self.plain + self.rough.at(seed, DETAIL, x, z).round();
        let r = self.mesas.at(seed, MESAS, x, z);
        if r > self.level {
            let [least, most] = self.cliffs;
            let cliff = (self.cliff.at(seed, CLIFFS, x, z) + self.lift)
                .round()
                .clamp(least, most);
            height += cliff + self.rise * (r - self.level);
        }
        if self.sunken.at(seed, SUNKEN, x, z) < self.low {
            height -= self.depth;
        }
        height
    }
}

/// The Cocoa Craters' ground before its lakes: a `base` plain with a `swell` and a `detail`, and
/// plateaus `rise` higher where `plateaus` passes from `edge[0]` to `edge[1]`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Craters {
    pub(super) base: f64,
    swell: Noise,
    detail: Noise,
    plateaus: Noise,
    edge: [f64; 2],
    rise: f64,
}

impl Craters {
    pub(super) fn at(&self, seed: u64, x: f64, z: f64) -> f64 {
        let p = self.plateaus.at(seed, PLATEAUS, x, z);
        let plateau = smoothstep((p - self.edge[0]) / (self.edge[1] - self.edge[0]));
        self.base
            + self.swell.at(seed, SWELL, x, z)
            + self.detail.at(seed, DETAIL, x, z)
            + self.rise * plateau
    }
}

/// Flat-topped cone peaks (survey-candy 2.3, 4.5.2): one per `cell`-block square at most, with
/// chance `chance`; its top `top[0] + top[1] u`, its flat top's radius `flat[0] + flat[1] u`, its
/// foot `flank[0] ± flank[1]` further out, `u` a draw each.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Peaks {
    cell: i32,
    jitter: f64,
    chance: f64,
    top: [f64; 2],
    flat: [f64; 2],
    flank: [f64; 2],
}

/// A peak: its centre, top, flat top's radius and foot's.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Peak {
    centre: [f64; 2],
    top: f64,
    flat: f64,
    foot: f64,
}

impl Peaks {
    fn lattice(&self, seed: u64) -> Lattice {
        Lattice {
            cell: self.cell,
            jitter: self.jitter,
            salt: mix(seed ^ PEAKS),
        }
    }

    /// The farthest a peak's foot reaches from its centre.
    fn reach(&self) -> f64 {
        self.flat[0] + self.flat[1] + self.flank[0] + self.flank[1]
    }

    /// The peak of the square `at`, if it holds one.
    fn peak(&self, lattice: &Lattice, at: [i32; 2]) -> Option<Peak> {
        if lattice.draw(at, 2) >= self.chance {
            return None;
        }
        let flat = self.flat[0] + self.flat[1] * lattice.draw(at, 4);
        Some(Peak {
            centre: lattice.point(at),
            top: self.top[0] + self.top[1] * lattice.draw(at, 3),
            flat,
            foot: flat + self.flank[0] + self.flank[1] * (2.0 * lattice.draw(at, 5) - 1.0),
        })
    }

    /// The ground at the block column `(x, z)` with the peaks over `under`, the ground there
    /// without them; a peak whose centre `refused` holds stands nowhere.
    pub(super) fn over(
        &self,
        seed: u64,
        x: i32,
        z: i32,
        under: f64,
        refused: impl Fn([f64; 2]) -> bool,
    ) -> f64 {
        let lattice = self.lattice(seed);
        // A few dozen blocks: the conversion is exact.
        let reach = self.reach().ceil() as i32;
        let mut height = under;
        for at in lattice.cells_near(x, z, reach) {
            let Some(peak) = self.peak(&lattice, at) else {
                continue;
            };
            let over = peak.over(f64::from(x), f64::from(z), under);
            if over > height && !refused(peak.centre) {
                height = over;
            }
        }
        height
    }
}

impl Peak {
    /// The ground at `(x, z)` with the peak over `under`, the ground there without it: its flat
    /// top within its radius, a flank down to `under` at its foot, eased in and out by the
    /// quintic fade (OBSERVED: the flank's middle falls 3 to 4 a block, its shoulders round).
    fn over(&self, x: f64, z: f64, under: f64) -> f64 {
        let (dx, dz) = (x + 0.5 - self.centre[0], z + 0.5 - self.centre[1]);
        let r = (dx * dx + dz * dz).sqrt();
        if r >= self.foot {
            return under;
        }
        let t = ((r - self.flat) / (self.foot - self.flat)).clamp(0.0, 1.0);
        let fall = t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
        under.max(under + (self.top - under) * (1.0 - fall))
    }
}
