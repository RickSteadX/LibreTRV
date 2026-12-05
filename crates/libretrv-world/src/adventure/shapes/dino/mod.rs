//! The dino family's shape: the Jurassic Jungle (biome/dinosaur_swamp_01, the swamp;
//! biome/dinosaur_forest_01, the Primal Preserve; design wg2 section 5, survey-dino section 4).
//! Shape `dino`: one stepped level field for both paths ([`level`], the file's `shared:` block,
//! the family's seed), so the two step alike and meet with no seam but their bases' (the swamp
//! 60, the forest 65): a patchwork of blobs at the base and a block over it, broad swells two or
//! three over, rare domes, and thin curved channels a block under the base where the ground lies
//! at it, which the swamp's water fills to y 60. Grass (the swamp) or dirt (the forest) over the
//! soil tree's dirt over stone; no caves.
//!
//! The forest's canopy ([`canopy`]) is its floor raised, carved with pockets: a `level` run over
//! each column, the upper level its plants and mobs stand on. It stops at the warped zone line,
//! as compose runs by the column's own zone, and where a dungeon or a lot clears the ground.

mod canopy;
mod level;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use super::data::Soil;
use super::toolbox::soil;
use super::{Build, ComposeAt, Layers, Level, LiquidKind, SettleAt, Settled, Shape, ShapeRow};
use crate::adventure::{Natural, Plant};
use crate::worldgen::smoothstep;
use canopy::{Canopy, CanopyRow};
use level::LevelRow;

/// Its version in the profile id: a change of this module's code bumps it.
pub(crate) const VERSION: u32 = 1;

/// The family file's `shared:` block: the level field every dino zone of a world shares.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Shared {
    level: LevelRow,
}

/// A row's `params` block (data/shapes/dino.yaml).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    /// The ground's level at no step: its channels lie under it.
    base: i32,
    /// How far from another zone's warped outline a channel reaches its full depth, in blocks.
    fade: f64,
    /// Its water's top: liquid over the ground under it.
    #[serde(default)]
    water: Option<i32>,
    #[serde(default)]
    canopy: Option<CanopyRow>,
}

/// The shape its row `build.row` names.
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    match build.row.shape.as_str() {
        "dino" => Ok(Arc::new(Dino::new(build)?)),
        other => Err(format!("{}: no dino shape named {other}", build.key)),
    }
}

/// A Jurassic Jungle path's ground.
#[derive(Debug)]
struct Dino {
    row: &'static ShapeRow,
    level: level::Level,
    base: i32,
    fade: f64,
    water: Option<i32>,
    canopy: Option<Canopy>,
    surface: Cell,
    soil: Cell,
    stone: Cell,
}

impl Dino {
    fn new(build: &Build) -> Result<Self, String> {
        let params: Params = build.row.params()?;
        if build.row.soil != Soil::Tree {
            return Err("the dino ground's soil is the soil tree's".to_owned());
        }
        let shared: Shared = (build.shared.cloned())
            .ok_or_else(|| "the dino file has no shared block".to_owned())
            .and_then(|value| {
                serde_norway::from_value(value).map_err(|error| format!("shared: {error}"))
            })?;
        let ground = &build.biome.ground;
        Ok(Self {
            row: build.row,
            // The family's seed: the swamp's and the forest's zones of a world share one field
            // (survey 2.1: the same steps, channels and domes over their two bases).
            level: level::Level::new(shared.level, build.seeds.family)?,
            base: params.base,
            fade: params.fade,
            water: params.water,
            canopy: (params.canopy)
                .map(|row| Canopy::new(row, build.seeds.key))
                .transpose()?,
            surface: ground.surface,
            soil: ground.soil,
            stone: ground.stone,
        })
    }
}

impl Shape for Dino {
    /// The base and the column's steps over it: whole blocks, so a column inside the zone stands
    /// on them as the foundation rounds the blend.
    fn field(&self, x: i32, z: i32, _: f64) -> f64 {
        f64::from(self.base + level::Level::steps(self.level.at(x, z)))
    }

    /// A channel cut into ground the blend leaves at the base, faded toward other zones and the
    /// plateau (design wg2 3.11; survey 4.3: none on the border ramps); the water over ground
    /// under its top.
    fn settle(&self, at: &SettleAt<'_>) -> Settled {
        let mut height = Settled::plain(at.blended).height;
        if height == self.base {
            let depth = self.level.channel(at.x, at.z);
            if depth > 0 {
                let fade = at.plateau * smoothstep(at.border() / self.fade);
                // A block or two: the conversion is exact.
                height -= (f64::from(depth) * fade).round() as i32;
            }
        }
        let liquid = (self.water)
            .filter(|&top| height < top)
            .map(|top| (top, LiquidKind::Water));
        Settled {
            height,
            liquid,
            extra: 0,
        }
    }

    /// The surface over the soil tree's dirt over stone, under water too; the canopy over the
    /// floor where nothing clears it.
    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        // The tree: the build refused any other soil.
        let depth = soil::depth(self.row.soil, at.x, at.z).unwrap_or(1);
        let mut layers = Layers::plain(self.surface, self.soil, depth, self.stone);
        if let Some(canopy) = &self.canopy
            && !at.cleared
            && let Some(run) = canopy.run(at.x, at.z, at.height)
        {
            layers.push_add(run);
        }
        layers
    }

    /// The canopy's top over the natural floor, where the path has one.
    fn upper(&self, natural: &Natural) -> Option<i32> {
        (self.canopy).map(|canopy| natural.height + canopy.top())
    }

    fn canopy(&self) -> bool {
        self.canopy.is_some()
    }

    fn plants(&self, level: Level) -> Option<&'static [Plant]> {
        let plants = self.row.plants.as_ref()?;
        Some(match level {
            Level::Base => &plants.lower,
            Level::Upper => &plants.upper,
        })
    }

    fn reach(&self) -> f64 {
        self.row.reach()
    }

    /// A block over the base: the official floor's median.
    fn base(&self) -> f64 {
        f64::from(self.base + 1)
    }

    fn version(&self) -> u32 {
        VERSION
    }

    /// No: settle lays the swamp's water over the ground under its top, the same cells a flood
    /// to 60 fills (survey 4.4), without a sea over every column, which would keep the dungeons
    /// off the four fifths of the swamp that stand at 61 or under.
    fn floods(&self) -> bool {
        false
    }

    fn shore(&self) -> Option<Cell> {
        None
    }

    fn tunnels(&self) -> f64 {
        self.row.tunnels()
    }
}
