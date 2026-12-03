//! The legacy shape: the rolling ground of a data/biomes.yaml `ground` row ([`BiomeGround`],
//! [`Hills`](crate::adventure::Hills), [`SubBiome`](crate::adventure::SubBiome)), every zone's
//! until its family's row in `data/shapes/` takes it. Its lakes and caverns keep their code paths
//! in the ground; the blend of a world whose zones are all legacy is the one before the shapes.

use libretrv_content::kiwi::Cell;

use super::{Add, ComposeAt, Layers, Seeds, Shape};
use crate::adventure::{
    BiomeGround, Canopy, SEA_LEVEL, SHORE_BLEND, SOIL_DEPTH, SOIL_SPREAD, SOIL_WAVELENGTH, fractal,
};
use crate::worldgen::{mix, smoothstep};
use crate::worlds::{Biome, BiomeGen};

/// Its version in the profile id.
pub(crate) const VERSION: u32 = 2;

/// How sharply a sub-biome's ground meets its biome's: the noise steps over which the one turns
/// into the other (ours).
const SUB_EDGE: f64 = 0.08;

/// The blocks inside a zone's border over which its sub-biome gives way to its noise (ours): a
/// two-level biome's lower level runs along its zones' borders, where the official one's shows
/// more often too (OBSERVED, docs/worldgen.md section 6).
const SUB_RIM: f64 = 16.0;

/// Over how much of its noise past the level a canopy thickens from its holes' edges (ours).
const CANOPY_EDGE: f64 = 0.12;

/// A data/biomes.yaml row's ground.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Legacy {
    row: &'static BiomeGen,
    seeds: Seeds,
    /// Whether it stands for a zone: off the layout it takes Peaceful's cells, no patch or canopy.
    zoned: bool,
}

impl Legacy {
    /// The ground of `row`, its noises seeded by `seeds.zone`.
    pub(crate) fn new(row: &'static BiomeGen, seeds: Seeds) -> Self {
        Self {
            row,
            seeds,
            zoned: true,
        }
    }

    /// The ground of a column off the zones' layout.
    pub(crate) fn off_layout(world: u64) -> Self {
        Self {
            row: Biome::Peaceful.row(),
            seeds: Seeds {
                world,
                zone: 0,
                key: 0,
                family: 0,
            },
            zoned: false,
        }
    }

    /// Its row's ground.
    pub(crate) fn ground(&self) -> &'static BiomeGround {
        &self.row.ground
    }

    /// Its height field at `(x, z)` before the blend, with how far into its sub-biome the column
    /// lies (0 to 1); `inner` fades a sub-biome in over [`SUB_RIM`] so the blend holds no step.
    pub(crate) fn field_into(&self, x: i32, z: i32, inner: f64) -> (f64, f64) {
        let ground = &self.row.ground;
        let seed = self.seeds.zone;
        let own = ground.base
            + ground.relief * fractal(seed, x, z, ground.wavelength)
            + ground.hills.at(seed, x, z);
        let Some(sub) = ground.sub else {
            return (own, 0.0);
        };
        let level = fractal(mix(seed ^ 0x5B), x, z, sub.wavelength);
        let noise = smoothstep(0.5 - (level - sub.threshold) / SUB_EDGE);
        let rim = 1.0 - smoothstep(inner / (2.0 * SUB_RIM));
        let into = noise.max(rim);
        let lower = sub.base + sub.relief * fractal(mix(seed ^ 0x5C), x, z, sub.wavelength);
        (own + into * (lower - own), into)
    }

    /// The cell of the first of its patches that holds the block column at `at`, its surface at
    /// `height`, if one does.
    fn patch_at(&self, at: &mut ComposeAt<'_, '_>, height: i32) -> Option<Cell> {
        let mut steep = None;
        for (index, patch) in self.row.ground.patches.iter().enumerate() {
            if patch.steep > 0 {
                let step = match steep {
                    Some(step) => step,
                    None => {
                        let mut most = 0;
                        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                            let there = at.height_at(at.x + dx, at.z + dz);
                            most = i32::max(most, (there - height).abs());
                        }
                        *steep.insert(most)
                    }
                };
                if step < patch.steep {
                    continue;
                }
            }
            if patch.level > -1.0 {
                let salt = 0x9A7C_0000 ^ index as u64;
                let noise = fractal(mix(self.seeds.zone ^ salt), at.x, at.z, patch.wave);
                if noise <= patch.level {
                    continue;
                }
            }
            return Some(patch.cell);
        }
        None
    }

    /// Its canopy over the block column `(x, z)`, its ground or water's top at `floor`, where it
    /// is not holed: a `level` run of its cell.
    fn canopy_at(&self, canopy: &Canopy, x: i32, z: i32, floor: i32) -> Option<Add> {
        let seed = self.seeds.zone;
        let holes = fractal(mix(seed ^ 0xCA40), x, z, canopy.wavelength);
        if holes <= canopy.level {
            return None;
        }
        // It thins to its holes' edges.
        let edge = smoothstep((holes - canopy.level) / CANOPY_EDGE);
        let bottom =
            canopy.bottom + canopy.relief * fractal(mix(seed ^ 0xCA41), x, z, canopy.wavelength);
        let thickness = edge
            * (canopy.thickness
                + canopy.relief * fractal(mix(seed ^ 0xCA42), x, z, canopy.wavelength / 2.0));
        // Within the column's height: the conversions are exact.
        let low = (bottom.round() as i32).max(floor + canopy.clear);
        let high = ((bottom + thickness).round() as i32 - 1).min(255);
        Add::of(low, high, canopy.cell, true)
    }
}

impl Shape for Legacy {
    fn field(&self, x: i32, z: i32, inner: f64) -> f64 {
        self.field_into(x, z, inner).0
    }

    /// Its surface (or its sub-biome's), soil and stone; sand on its shore, its soil under water,
    /// its stone dry below the sea, a patch; its canopy.
    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        let ground = &self.row.ground;
        let (height, water) = (at.height, at.water);
        let (mut surface, mut soil) = (ground.surface, ground.soil);
        let sub = ground.sub.filter(|_| at.natural.sub);
        if let Some(sub) = sub {
            (surface, soil) = (sub.surface, sub.soil);
        }
        let soil_noise = fractal(mix(self.seeds.world ^ 0x501), at.x, at.z, SOIL_WAVELENGTH);
        // A few blocks either way: the conversion is exact.
        let mut stone_at = SOIL_DEPTH + (SOIL_SPREAD * soil_noise).round() as i32;
        let mut shore = false;
        if let Some(sand) = ground.shore
            && height <= SEA_LEVEL + 1
            && (height >= SEA_LEVEL || height < water)
        {
            (surface, soil, stone_at, shore) = (sand, sand, crate::adventure::SAND_DEPTH, true);
        } else if height < water {
            // A bed under the water shows the soil.
            surface = soil;
        } else if height < SEA_LEVEL {
            // Dry ground below the sea's level shows its stone (OBSERVED, docs/worldgen.md section
            // 6).
            (surface, soil) = (ground.stone, ground.stone);
        } else if sub.is_none()
            && self.zoned
            && let Some(cell) = self.patch_at(at, height)
        {
            surface = cell;
        }
        let mut layers = Layers::plain(surface, soil, stone_at, ground.stone);
        layers.plantless = shore;
        if self.zoned
            && let Some(canopy) = &ground.canopy
            && let Some(add) = self.canopy_at(canopy, at.x, at.z, height.max(water))
        {
            layers.push_add(add);
        }
        layers
    }

    /// Read only where a world holds a redone zone (design wg2 3.12): there its neighbours reach
    /// [`super::DEFAULT_REACH`] into a land row as into the redone rows (owner question 2, its
    /// recommended answer), [`SHORE_BLEND`] into a sea's. A world of legacy rows alone keeps the
    /// blend before the shapes.
    fn reach(&self) -> f64 {
        if self.row.ground.shore.is_some() {
            SHORE_BLEND
        } else {
            super::DEFAULT_REACH
        }
    }

    fn base(&self) -> f64 {
        self.row.ground.base
    }

    fn version(&self) -> u32 {
        VERSION
    }

    fn floods(&self) -> bool {
        self.row.ground.floods
    }

    fn shore(&self) -> Option<Cell> {
        self.row.ground.shore
    }

    fn tunnels(&self) -> f64 {
        self.row.caves
    }

    fn legacy(&self) -> Option<&Legacy> {
        Some(self)
    }
}
