//! The spires family's shape (design wg2 section 5, survey-spires section 5): `levels`, for both
//! paths with their own parameters. Neither is rolling ground: a few exactly flat levels joined by
//! short ramps and steep walls, with cone domes on the highest ([`levels`]).
//! - The Forbidden Spires (biome/spires01, and trvd's own recipes' spires): half the land a flat
//!   plain at 60, flush with the sea's level, cut by rivers and a net of shallow channels
//!   ([`water`]); a terrace at 66 over an 8-block ramp; lens-shaped mesas at about 74 to 80 over
//!   a 5-block wall, with cone domes to 95-107.
//! - The Forbidden Mountains (biome/spires02): the same turned upside down, an upland of cone
//!   domes at about 92 to 126 cut by a few flat basins at 61 and 66; the tallest cut flat at
//!   138; no water.
//!
//! Grass over dirt (the soil tree's offset variant, design wg2 2.1) over stone; no caves, no
//! stone tops, no 3:0 wedge (the stone is 3:0 already). The spires themselves are decorations.
//! The install has no spires terrain beyond the palette: every number is fitted to the capture
//! (OBSERVED statistics, not the official node trees).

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
use super::toolbox::fbm::fbm_at;
use super::toolbox::{borders, soil};
use super::{Build, ComposeAt, Layers, LiquidKind, SettleAt, Settled, Shape, ShapeRow};
use crate::adventure::{AdventureGround, MAX_GROUND};
use crate::columns::column_origin;
use crate::worldgen::{mix, smoothstep};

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

/// One of trvd's value-noise fractals: `octaves` octaves from the wavelength `wave` (blocks),
/// each next one at half the wavelength and half the weight, the sum over the weights' (-1 to 1;
/// three octaves are the legacy ground's `fractal`, the survey's).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Fractal {
    wave: f64,
    #[serde(default = "three")]
    octaves: u32,
}

fn three() -> u32 {
    3
}

impl Fractal {
    /// Its value at the point `(x, z)` in blocks, its lattice drawn from `seed` and `salt`.
    fn at(&self, seed: u64, salt: u64, x: f64, z: f64) -> f64 {
        fbm_at(mix(seed ^ salt), x, z, self.wave, self.octaves, 0.5)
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
    /// channel's bed under water to the floor's level, or a bank. None on the plateau, nor near
    /// another path's zone, as the official leaves the last 16 blocks before a border dry (the
    /// carve narrows to nothing toward them).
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
    fn stepped(&self) -> bool {
        true
    }

    fn version(&self) -> u32 {
        VERSION
    }

    /// Water only in its carves (OBSERVED: none past them, and none in spires02).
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

/// The cosine and sine of the turn `π·(u − ½)`, an ellipse's axis anywhere in a half turn, by
/// their Taylor polynomials (within 5e-7 over the half turn; exactly rounded operations only).
/// A copy of the frontier's (design wg2 section 5: shared code stays the family's).
fn turn(u: f64) -> (f64, f64) {
    let t = std::f64::consts::PI * (u - 0.5);
    let t2 = t * t;
    let sin = t
        * (1.0
            - t2 / 6.0
                * (1.0 - t2 / 20.0 * (1.0 - t2 / 42.0 * (1.0 - t2 / 72.0 * (1.0 - t2 / 110.0)))));
    let cos = 1.0
        - t2 / 2.0 * (1.0 - t2 / 12.0 * (1.0 - t2 / 30.0 * (1.0 - t2 / 56.0 * (1.0 - t2 / 90.0))));
    (cos, sin)
}
