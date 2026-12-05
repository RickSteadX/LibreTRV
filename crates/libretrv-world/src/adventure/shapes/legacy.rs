//! The legacy shape: the rolling ground and hills of a data/biomes.yaml `ground` row
//! ([`BiomeGround`], [`Hills`](crate::adventure::Hills)), for the zones no shape family holds: the
//! sea's, and the Radiant Ruins' land of the worlds stored with recipe versions 1 and 2. Off the
//! zones' layout, the peaceful hills' cells.

use libretrv_content::kiwi::Cell;

use super::{ComposeAt, Layers, Seeds, Shape};
use crate::adventure::{
    BiomeGround, SEA_LEVEL, SHORE_BLEND, SOIL_DEPTH, SOIL_SPREAD, SOIL_WAVELENGTH, fractal,
};
use crate::worldgen::mix;
use crate::worlds::{Biome, BiomeGen};

/// Its version in the profile id.
pub(crate) const VERSION: u32 = 2;

/// A data/biomes.yaml row's ground.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Legacy {
    row: &'static BiomeGen,
    seeds: Seeds,
}

impl Legacy {
    /// The ground of `row`, its noises seeded by `seeds.zone`.
    pub(crate) fn new(row: &'static BiomeGen, seeds: Seeds) -> Self {
        Self { row, seeds }
    }

    /// The ground of a column off the zones' layout: the peaceful hills' cells (its height is the
    /// plateau's base, `AdventureGround::field`).
    pub(crate) fn off_layout(world: u64) -> Self {
        let seeds = Seeds {
            world,
            zone: 0,
            key: 0,
            family: 0,
        };
        Self::new(Biome::Peaceful.row(), seeds)
    }

    /// Its row's ground.
    fn ground(&self) -> &'static BiomeGround {
        &self.row.ground
    }
}

impl Shape for Legacy {
    /// Its base, its relief's value noise and its hills.
    fn field(&self, x: i32, z: i32, _: f64) -> f64 {
        let ground = self.ground();
        let seed = self.seeds.zone;
        ground.base
            + ground.relief * fractal(seed, x, z, ground.wavelength)
            + ground.hills.at(seed, x, z)
    }

    /// Its surface, soil and stone; sand on its shore, its soil under water, its stone dry below
    /// the sea.
    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        let ground = self.ground();
        let (height, water) = (at.height, at.water);
        let (mut surface, mut soil) = (ground.surface, ground.soil);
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
        }
        let mut layers = Layers::plain(surface, soil, stone_at, ground.stone);
        layers.plantless = shore;
        layers
    }

    /// Its neighbours reach [`super::DEFAULT_REACH`] into a land row as into the redone rows
    /// (design wg2 3.12, owner question 2, its recommended answer), [`SHORE_BLEND`] into a sea's.
    fn reach(&self) -> f64 {
        if self.ground().shore.is_some() {
            SHORE_BLEND
        } else {
            super::DEFAULT_REACH
        }
    }

    fn base(&self) -> f64 {
        self.ground().base
    }

    fn version(&self) -> u32 {
        VERSION
    }

    fn floods(&self) -> bool {
        self.ground().floods
    }

    fn shore(&self) -> Option<Cell> {
        self.ground().shore
    }

    fn tunnels(&self) -> f64 {
        self.row.caves
    }

    fn legacy(&self) -> Option<&Legacy> {
        Some(self)
    }
}
