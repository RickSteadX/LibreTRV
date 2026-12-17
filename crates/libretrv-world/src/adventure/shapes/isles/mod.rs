//! The isles family's shape: the Lost Isles (biome/pirate01; design wg2 section 5,
//! survey-pirate section 4). Three things stacked by `max`: two flat sea floors split by a smooth
//! mask and joined by steep walls ([`floor`]), elliptical islands with a beach and a flank
//! ([`islands`]), and coasts made by the zone blend alone.
//!
//! Every isles zone of a world takes the family's seed, so two of them meet with one sea floor
//! and one set of islands. The cells: sand two deep under the water and on the beach, grass on
//! the land, then the soil tree's dirt and stone.

pub(super) mod floor;
pub(super) mod islands;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use super::data::Soil;
use super::toolbox::noise::{Sampler, simplex_sampler};
use super::toolbox::soil;
use super::{AltStone, Build, ComposeAt, Layers, Shape, ShapeRow};
use crate::adventure::SAND_DEPTH;
use floor::{Apron, Floor, Mask, Texture, Wall};
use islands::Islands;

/// Its version in the profile id: a change of this module's code bumps it.
pub(crate) const VERSION: u32 = 2;

/// The salt of the beach's noise's offset (ours).
const BEACH: u64 = 0x1_51E5_0020;

/// A row's `params` block (data/shapes/isles.yaml).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    mask: Mask,
    wall: Wall,
    apron: Apron,
    deep: Texture,
    shelf: Texture,
    islands: islands::Params,
    beach: Beach,
}

/// Which land tops are sand: a one-octave noise of `scale`, 0 to 1, and per top `[y, cut]` the
/// value from which it is sand. Tops under the first are sand, tops over the last grass.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Beach {
    scale: f32,
    sand: Vec<[f32; 2]>,
}

/// The shape its row `build.row` names.
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    match build.row.shape.as_str() {
        "isles" => Ok(Arc::new(Isles::new(build)?)),
        other => Err(format!("{}: no isles shape named {other}", build.key)),
    }
}

/// The Lost Isles' ground.
#[derive(Debug)]
struct Isles {
    row: &'static ShapeRow,
    floor: Floor,
    islands: Islands,
    beach: Sampler,
    /// From which noise value each top from `beach_from` up is sand.
    sand_cuts: Vec<f32>,
    beach_from: i32,
    grass: Cell,
    dirt: Cell,
    stone: Cell,
    sand: Cell,
}

impl Isles {
    fn new(build: &Build) -> Result<Self, String> {
        let params: Params = build.row.params()?;
        let ground = &build.biome.ground;
        let sand = ground
            .shore
            .ok_or("the isles' biomes.yaml row has no shore")?;
        if build.row.soil == Soil::Legacy {
            return Err("the isles' soil is the soil tree's".to_owned());
        }
        let beach = params.beach;
        let ys: Vec<f32> = beach.sand.iter().map(|&[y, _]| y).collect();
        let first = ys.first().copied().ok_or("beach: no sand cut")?;
        if ys.windows(2).any(|pair| pair[1] != pair[0] + 1.0) {
            return Err("beach: the sand cuts' tops one after another".to_owned());
        }
        // The family's seed: every isles zone of a world holds the same sea.
        let seed = build.seeds.family;
        Ok(Self {
            row: build.row,
            floor: Floor::new(
                params.mask,
                params.wall,
                params.apron,
                params.deep,
                params.shelf,
                seed,
            ),
            islands: Islands::new(params.islands, seed)?,
            beach: simplex_sampler(1, beach.scale, 0.0, 1.0).offset(floor::offset(seed, BEACH)),
            sand_cuts: beach.sand.iter().map(|&[_, cut]| cut).collect(),
            // A sea's height: the conversion is exact.
            beach_from: first as i32,
            grass: ground.surface,
            dirt: ground.soil,
            stone: ground.stone,
            sand,
        })
    }

    /// Whether the top of the block column `(x, z)` at `height` is sand: under the beach's tops,
    /// and on them where its noise reaches the top's cut.
    fn sandy(&self, x: i32, z: i32, height: i32) -> bool {
        let Ok(at) = usize::try_from(height - self.beach_from) else {
            return true;
        };
        let Some(&cut) = self.sand_cuts.get(at) else {
            return false;
        };
        // Block coordinates of a world are well within an f32's whole numbers.
        self.beach.eval2(x as f32, z as f32) >= cut
    }
}

impl Shape for Isles {
    /// The sea floor, an island over it where one reaches.
    fn field(&self, x: i32, z: i32, _: f64) -> f64 {
        let floor = self.floor.height(x, z);
        self.islands
            .height(x, z)
            .map_or(floor, |island| island.max(floor))
    }

    /// Sand two deep then the soil tree's dirt on the beach and under the water, grass then the
    /// dirt on the land; stone under both.
    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        let (x, z, height) = (at.x, at.z, at.height);
        let depth = soil::depth(self.row.soil, x, z).unwrap_or(SAND_DEPTH);
        if !self.sandy(x, z, height) {
            return Layers::plain(self.grass, self.dirt, depth, self.stone);
        }
        let mut layers = Layers::plain(self.sand, self.sand, SAND_DEPTH, self.stone);
        if depth > SAND_DEPTH {
            layers.alt[0] = Some(AltStone {
                from_depth: SAND_DEPTH,
                to_depth: depth - 1,
                cell: self.dirt,
            });
        }
        layers.plantless = true;
        layers
    }

    fn reach(&self) -> f64 {
        self.row.reach()
    }

    /// An island's grass.
    fn base(&self) -> f64 {
        f64::from(self.beach_from + 2)
    }

    /// Two flat floors with walls between (OBSERVED: a block or none between 91.5 % of
    /// neighbours, nine or more between 1.3 %).
    #[cfg(test)]
    fn stepped(&self) -> bool {
        true
    }

    fn version(&self) -> u32 {
        VERSION
    }

    fn floods(&self) -> bool {
        true
    }

    fn shore(&self) -> Option<Cell> {
        Some(self.sand)
    }

    fn tunnels(&self) -> f64 {
        self.row.tunnels()
    }
}
