//! The Permafrost's cave lens (survey-tundra 2.4 and 4.3): a flat-floored void at a fixed height,
//! not tunnels. Where a region noise switches it on, a steep-walled footprint noise opens blobs
//! and networks about 16 blocks wide; inside them the air grows to an inner height of its own. A
//! thin lens is centred on a fixed `y`; as it thickens its floor and ceiling part evenly until the
//! floor reaches the lowest floor, then only the ceiling rises (tundra01, tundra02), or both stay
//! even about the centre (tundra03). The centre and the lowest floor follow the surface by a
//! share of its rise over a middle top: a little in tundra02 (OBSERVED: floors 73 to 77 under
//! tops 94 to 111), more in tundra01 (the lens's middle 89 to 102 under tops 97 to 118), none in
//! tundra03.

use serde::Deserialize;

use crate::adventure::shapes::toolbox::fbm::fbm;
use crate::worldgen::{mix, smoothstep};

/// The salts of its noises (ours).
const REGION: u64 = 0x7D_2A00_0001;
const FOOTPRINT: u64 = 0x7D_2A00_0002;
const INNER: u64 = 0x7D_2A00_0003;

/// Octaves of value noise: the longest wavelength, how many, each next one's weight.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Fbm {
    pub(super) wave: f64,
    pub(super) octaves: u32,
    pub(super) gain: f64,
}

impl Fbm {
    /// Its value of `seed` at the block column `(x, z)`: -1 to 1.
    pub(super) fn at(&self, seed: u64, x: i32, z: i32) -> f64 {
        fbm(seed, x, z, self.wave, self.octaves, self.gain)
    }
}

/// Where the lens runs: the footprint's level rises by `lift` where the region noise is under 0,
/// easing back over `edge` above it, so whole regions hold no cave.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Region {
    noise: Fbm,
    edge: f64,
    lift: f64,
}

/// The lens's footprint: air `steep · (m − level)` blocks high at most, `m` the noise; steep walls.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Footprint {
    noise: Fbm,
    level: f64,
    steep: f64,
}

/// The air's height inside the footprint: `least + span · (v + 1) / 2`, `v` the noise.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Inner {
    noise: Fbm,
    least: f64,
    span: f64,
}

/// The lens (a row's `params.lens`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Lens {
    region: Region,
    footprint: Footprint,
    inner: Inner,
    /// The thin lens's middle `y`.
    centre: f64,
    /// The lowest air: a thick lens's floor.
    floor: i32,
    /// Air from `centre − k` to `centre + k` (an odd height), not floor and ceiling parting from
    /// the centre down to `floor` and then the ceiling alone rising.
    #[serde(default)]
    symmetric: bool,
    /// How much of the surface's rise over `mid` the centre and the lowest floor follow.
    #[serde(default)]
    follow: f64,
    #[serde(default)]
    mid: f64,
}

impl Lens {
    /// The void under the block column `(x, z)` of a path whose noises take `seed`, its surface at
    /// `top`: its lowest and highest air `y`; `None` where there is none.
    pub(super) fn at(&self, seed: u64, x: i32, z: i32, top: i32) -> Option<(i32, i32)> {
        let foot = &self.footprint;
        let m = foot.noise.at(mix(seed ^ FOOTPRINT), x, z);
        // The region only lifts the level: under it no region opens a void, and most columns
        // stop here without reading the region.
        if foot.steep * (m - foot.level) < 1.0 {
            return None;
        }
        let region = self.region.noise.at(mix(seed ^ REGION), x, z);
        let level = foot.level + self.region.lift * (1.0 - smoothstep(region / self.region.edge));
        let walls = foot.steep * (m - level);
        if walls < 1.0 {
            return None;
        }
        let v = self.inner.noise.at(mix(seed ^ INNER), x, z);
        let inner = self.inner.least + self.inner.span * (v + 1.0) / 2.0;
        if inner < 1.0 {
            return None;
        }
        // At least 1 and at most the inner height, a few dozen blocks: the conversion is exact.
        let t = walls.min(inner).floor() as i32;
        let shift = self.follow * (f64::from(top) - self.mid);
        let centre = self.centre + shift;
        // Within the column: the conversions are exact.
        let floor = (f64::from(self.floor) + shift).round() as i32;
        if self.symmetric {
            let (centre, k) = (centre.round() as i32, t / 2);
            Some(((centre - k).max(floor), centre + k))
        } else {
            let low = ((centre - f64::from(t) / 2.0).round() as i32).max(floor);
            Some((low, low + t - 1))
        }
    }
}
