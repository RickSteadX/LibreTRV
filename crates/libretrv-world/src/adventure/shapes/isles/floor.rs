//! The isles' sea floor (survey-pirate 2.2 to 2.4, 4.1): two flat floors, a deep one about y 19
//! and a shelf about y 42 to 45, split by a smooth blob mask and joined by steep ease-out walls
//! with a gentle apron at their foot. Each floor's few blocks of texture are a one-octave noise
//! cut at its own quantiles, so the floor levels' shares are the capture's whatever the noise's
//! form.

use serde::Deserialize;

use crate::adventure::shapes::toolbox::noise::{Node, Sampler, Simplex, simplex_sampler};
use crate::worldgen::{mix, smoothstep};

/// The salts of the floor's noises' offsets (ours).
const MASK: u64 = 0x1_51E5_0001;
const DEEP: u64 = 0x1_51E5_0002;
const SHELF: u64 = 0x1_51E5_0003;

/// The shelf mask: the exe's `simplex` of `octaves` octaves in a sampler of `scale`, its value 0
/// to 1; the shelf where it runs over `level` (its quantile for the shelf's share).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::adventure::shapes) struct Mask {
    pub(in crate::adventure::shapes) octaves: i32,
    pub(in crate::adventure::shapes) scale: f32,
    pub(in crate::adventure::shapes) level: f64,
}

/// The wall from the deep floor to the shelf: an ease-out over `width` of the mask's value, its
/// foot `foot` widths under the mask's level, so its steepest step is at its foot and its lip is
/// rounded.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::adventure::shapes) struct Wall {
    pub(in crate::adventure::shapes) width: f64,
    pub(in crate::adventure::shapes) foot: f64,
}

/// The apron under the wall: `share` of the rise from the deep floor to the shelf, a smoothstep
/// over `width` of the mask's value from `lead` under its level.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::adventure::shapes) struct Apron {
    pub(in crate::adventure::shapes) share: f64,
    pub(in crate::adventure::shapes) lead: f64,
    pub(in crate::adventure::shapes) width: f64,
}

/// A floor's level: `base`, one block more for each of `cuts` a one-octave noise of `scale`
/// reaches.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::adventure::shapes) struct Texture {
    pub(in crate::adventure::shapes) base: f64,
    pub(in crate::adventure::shapes) scale: f32,
    pub(in crate::adventure::shapes) cuts: Vec<f32>,
}

/// The floor of one row, its noises moved by its world's offsets.
#[derive(Debug, Clone)]
pub(in crate::adventure::shapes) struct Floor {
    mask: Sampler,
    level: f64,
    wall: Wall,
    apron: Apron,
    deep: (Sampler, Texture),
    shelf: (Sampler, Texture),
}

/// A noise's offset of `seed`'s world: whole blocks, within 32,768 either way on each axis (the
/// mask carries a world offset, OBSERVED: no seedless sampler matches it).
pub(in crate::adventure::shapes) fn offset(seed: u64, salt: u64) -> [f32; 2] {
    let word = mix(seed ^ salt);
    // 16 bits each: the conversions are exact.
    let along = |bits: u64| (bits & 0xFFFF) as f32 - 32_768.0;
    [along(word), along(word >> 16)]
}

impl Floor {
    pub(in crate::adventure::shapes) fn new(
        mask: Mask,
        wall: Wall,
        apron: Apron,
        deep: Texture,
        shelf: Texture,
        seed: u64,
    ) -> Self {
        let texture = |texture: Texture, salt: u64| {
            let noise = simplex_sampler(1, texture.scale, 0.0, 1.0).offset(offset(seed, salt));
            (noise, texture)
        };
        Self {
            mask: Sampler::new(Node::Simplex(Simplex::octaves(mask.octaves)))
                .scale(mask.scale)
                .offset(offset(seed, MASK)),
            level: mask.level,
            wall,
            apron,
            deep: texture(deep, DEEP),
            shelf: texture(shelf, SHELF),
        }
    }

    /// How far toward the shelf the block column `(x, z)` lies: 0 on the deep floor, 1 on the
    /// shelf, the wall and its apron between.
    fn rise(&self, x: f32, z: f32) -> f64 {
        let m = f64::from(self.mask.eval2(x, z));
        let (wall, apron) = (&self.wall, &self.apron);
        let t = ((m - (self.level - wall.foot * wall.width)) / wall.width).clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - t) * (1.0 - t);
        let foot = smoothstep((m - (self.level - apron.lead)) / apron.width);
        (1.0 - apron.share) * eased + apron.share * foot
    }

    /// The floor's height at the block column `(x, z)`, unrounded: between the deep floor's level
    /// and the shelf's.
    pub(in crate::adventure::shapes) fn height(&self, x: i32, z: i32) -> f64 {
        // Block coordinates of a world are well within an f32's whole numbers.
        let (x, z) = (x as f32, z as f32);
        let rise = self.rise(x, z);
        let level = |(noise, texture): &(Sampler, Texture)| {
            let v = noise.eval2(x, z);
            texture.base + texture.cuts.iter().filter(|&&cut| v >= cut).count() as f64
        };
        // Each floor's texture only where it shows.
        let deep = if rise < 1.0 { level(&self.deep) } else { 0.0 };
        let shelf = if rise > 0.0 { level(&self.shelf) } else { 0.0 };
        deep + rise * (shelf - deep)
    }
}
