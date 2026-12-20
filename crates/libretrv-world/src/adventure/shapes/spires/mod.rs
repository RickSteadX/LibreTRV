//! The spires family's shape: `levels`, for both
//! paths with their own parameters. Neither is rolling ground: a few exactly flat levels joined by
//! short ramps and steep walls, with cone domes on the highest ([`levels`]).

mod levels;
#[cfg(test)]
mod tests;
mod water;

use std::sync::Arc;

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use self::levels::Levels;
use self::water::{Carve, Water};
use super::data::Soil;
use super::toolbox::fbm::Fractal;
use super::toolbox::{borders, soil};
use super::{Build, ComposeAt, Layers, LiquidKind, SettleAt, Settled, Shape, ShapeRow};
use crate::adventure::{AdventureGround, MAX_GROUND};
use crate::columns::column_origin;
use crate::worldgen::smoothstep;

/// Its version in the profile id: a change of this module's code bumps it.
pub(crate) const VERSION: u32 = 1;

/// The bit of a column's `extra` that says it is a water's bank: dirt on top.
const BANK: u32 = 1;

/// The shape its row `build.row` names.
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    match build.row.shape.as_str() {
        "levels" => Ok(Arc::new(LevelGround::new(build)?)),
        other => Err(format!("{}: no spires shape named {other}", build.key)),
    }
}

/// A row's `params` block (data/shapes/spires.yaml).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    /// Where the plateau flattens the ground around a spawn in its zone.
    base: f64,
    levels: Levels,
    #[serde(default)]
    water: Option<Water>,
}

/// The shape: a spires path's ground.
#[derive(Debug)]
pub(in crate::adventure::shapes) struct LevelGround {
    row: &'static ShapeRow,
    base: f64,
    levels: Levels,
    water: Option<Water>,
    /// The floor's `y`, where the water is carved.
    floor: i32,
    /// The row key's seed: its noises and lattices, the same in every zone of the path.
    seed: u64,
    grass: Cell,
    dirt: Cell,
    stone: Cell,
    soil: Soil,
}

impl LevelGround {
    fn new(build: &Build) -> Result<Self, String> {
        let params: Params = build.row.params()?;
        if build.row.soil == Soil::Legacy {
            return Err(format!("{}: the spires take the soil tree", build.key));
        }
        let ground = &build.biome.ground;
        Ok(Self {
            row: build.row,
            base: params.base,
            // A level's y: the conversion is exact.
            floor: params.levels.floor as i32,
            levels: params.levels,
            water: params.water,
            seed: build.seeds.key,
            grass: ground.surface,
            dirt: ground.soil,
            stone: ground.stone,
            soil: build.row.soil,
        })
    }

    /// Whether `zone`'s ground is this row's: the same fields, so its borders need no fade.
    fn kin(&self, ground: &AdventureGround, zone: Option<usize>) -> bool {
        zone.is_some_and(|zone| ground.shapes[zone].seeds.key == self.seed)
    }

    /// The distance from the column `at` to another row's zone along the warped outline, in
    /// blocks, infinite where none lies within `within`: zones of its own path share its fields,
    /// so their borders are no borders to its water.
    fn foreign(&self, at: &SettleAt<'_>, within: f64) -> f64 {
        if at.border() >= within {
            return f64::INFINITY;
        }
        let ground = at.ctx.ground;
        let origin = column_origin(at.x, at.z);
        let sites = (at.sites.copied())
            .unwrap_or_else(|| ground.naturals.sites(origin, || ground.sites(origin)));
        let beside = borders::beside(ground, &sites, at.x, at.z, at.ctx.zone(), within);
        (beside.iter())
            .filter(|&(zone, _)| !self.kin(ground, zone))
            .map(|(_, distance)| distance)
            .fold(f64::INFINITY, f64::min)
    }
}

impl Shape for LevelGround {
    /// The dry ground: its levels, ramps, walls and domes.
    fn field(&self, x: i32, z: i32, _inner: f64) -> f64 {
        self.levels.height(self.seed, x, z)
    }

    /// Where the blend leaves a column on the floor, the water carves it: a river's or a
    /// channel's bed under water to the floor's level, or a bank.
    fn settle(&self, at: &SettleAt<'_>) -> Settled {
        let plain = Settled::plain(at.blended);
        let Some(water) = &self.water else {
            return plain;
        };
        if plain.height != self.floor {
            return plain;
        }
        let [near, over] = water.fade;
        let fade = || {
            let far = self.foreign(at, near + over);
            at.plateau * smoothstep((far - near) / over)
        };
        match water.carve(self.seed, at.x, at.z, fade) {
            Carve::Dry => plain,
            Carve::Bank => Settled {
                extra: BANK,
                ..plain
            },
            Carve::Deep(depth) => Settled {
                height: self.floor - depth,
                liquid: Some((self.floor, LiquidKind::Water)),
                extra: 0,
            },
        }
    }

    /// Grass over the soil tree's dirt over stone; dirt on top under water and on a bank where no
    /// floor moved it.
    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        // Soil::Legacy is refused when the shape is built.
        let depth = soil::depth(self.soil, at.x, at.z).unwrap_or(1);
        let bank = at.natural.extra & BANK != 0 && at.height == at.natural.height;
        let surface = if at.height < at.water || bank {
            self.dirt
        } else {
            self.grass
        };
        Layers::plain(surface, self.dirt, depth, self.stone)
    }

    fn reach(&self) -> f64 {
        self.row.reach()
    }

    fn base(&self) -> f64 {
        self.base
    }

    fn ceiling(&self) -> i32 {
        // Within the column: the conversion is exact.
        (self.levels.ceiling().ceil() as i32).min(MAX_GROUND)
    }

    /// Flat levels and walls step by design.
    #[cfg(test)]
    fn stepped(&self) -> bool {
        true
    }

    fn version(&self) -> u32 {
        VERSION
    }

    /// Water only in its carves (none past them, and none in spires02).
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
