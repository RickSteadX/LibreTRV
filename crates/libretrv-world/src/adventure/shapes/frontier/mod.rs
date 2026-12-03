//! The frontier family's shapes: the Desert Frontier (design wg2 section 5, survey-frontier
//! section 6). Two paths that share a palette, a cave layer and the 3:0 hex-border wedge:
//! - `mesa_plain` ([`mesa`]), Alkali Flats and the Abandoned Boneyard (biome/frontier01): a
//!   near-flat plain at y 73 to 86 with shallow closed bowls, studded with flat-topped mesas of
//!   desert rock whose tops stand at an absolute 100 to 108, over a patchy desert-rock stratum
//!   that shows where the ground dips to it, at the coast most.
//! - `ridge_plateau` ([`ridge`]), the Desert of Secrets (biome/frontier02, the Master starting
//!   zone, and trvd's own recipes' frontier): a plateau at 87 to 96 with sharp straight-flanked
//!   ridges up to 150 that keep off the zone's borders, and steep coasts.
//!
//! Under both lies a flat-floored cave layer ([`caves`]). The soil is the tree, grass one cell
//! over dirt; the frontier stone turns to plain stone in a wedge along hex borders. No tunnels,
//! no water of their own. The install has no frontier terrain beyond the palette: every shape
//! number is fitted to the capture (OBSERVED statistics, not the official node trees).

mod caves;
mod mesa;
mod ridge;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use super::data::{Soil, Wedge};
use super::toolbox::fbm::fbm_at;
use super::toolbox::{soil, wedge};
use super::{Build, ComposeAt, GroundCtx, Layers, Shape};
use crate::adventure::{AdventureGround, PLATEAU_RADIUS, PLATEAU_RAMP, SEA_LEVEL, Sites, solid};
use crate::worldgen::mix;

/// Its version in the profile id: a change of this module's code bumps it.
pub(crate) const VERSION: u32 = 1;

/// Desert rock, the mesas' and the stratum's cell (FACT: kind 22 value 0, the exe's "desert
/// rock"; OBSERVED, survey 2.2 and 2.3).
const ROCK: Cell = solid(22, 0);

/// How far from the spawn no mesa stands and no cave runs, in blocks: the plateau, its ramp and
/// 16 more, as far as the legacy caves keep off it (ours).
const SPAWN_CLEAR: f64 = PLATEAU_RADIUS + PLATEAU_RAMP + 16.0;

/// The shape its row `build.row` names.
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    match build.row.shape.as_str() {
        "mesa_plain" => Ok(Arc::new(mesa::MesaPlain::new(build)?)),
        "ridge_plateau" => Ok(Arc::new(ridge::RidgePlateau::new(build)?)),
        other => Err(format!("{}: no frontier shape named {other}", build.key)),
    }
}

/// One of trvd's value-noise fractals: `octaves` octaves from the wavelength `wave` (blocks),
/// each next one at half the wavelength and half the weight, the sum over the weights' (-1 to 1;
/// three octaves are the legacy ground's `fractal`, the survey's `f`).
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

/// A level: `base` plus each term's `amp` times its fractal (survey 6.1.1, 6.2.1).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plain {
    base: f64,
    terms: Vec<Term>,
}

/// A term: `amp` blocks of a fractal at `wave` of `octaves`.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Term {
    amp: f64,
    wave: f64,
    #[serde(default = "three")]
    octaves: u32,
}

impl Plain {
    /// Its height at the block column `(x, z)`, each term on its own lattice of `seed`'s.
    fn at(&self, seed: u64, salt: u64, x: i32, z: i32) -> f64 {
        let (x, z) = (f64::from(x), f64::from(z));
        (self.terms.iter().zip(0u64..)).fold(self.base, |h, (term, k)| {
            let noise = Fractal {
                wave: term.wave,
                octaves: term.octaves,
            };
            h + term.amp * noise.at(seed, salt.wrapping_add(k), x, z)
        })
    }
}

/// The frontier's cells and its soil and wedge rules.
#[derive(Debug, Clone, Copy)]
struct Ground {
    grass: Cell,
    dirt: Cell,
    stone: Cell,
    soil: Soil,
    wedge: Option<Wedge>,
    /// The wedge's seed, the same on both sides of a border.
    world: u64,
}

impl Ground {
    fn of(build: &Build) -> Result<Self, String> {
        if build.row.soil == Soil::Legacy {
            return Err(format!("{}: the frontier takes the soil tree", build.key));
        }
        let ground = &build.biome.ground;
        Ok(Self {
            grass: ground.surface,
            dirt: ground.soil,
            stone: ground.stone,
            soil: build.row.soil,
            wedge: build.row.wedge,
            world: build.seeds.world,
        })
    }

    /// The first stone's depth under the top of the block column `(x, z)`.
    fn depth(&self, x: i32, z: i32) -> i32 {
        // Soil::Legacy is refused when the shape is built.
        soil::depth(self.soil, x, z).unwrap_or(1)
    }

    /// The cells of the column `at` under a top at its height: grass over the tree's dirt over
    /// the frontier stone, plain stone in the wedge. A bed under a liquid shows its dirt and dry
    /// ground under the sea's level its stone, as the legacy ground's.
    fn layers(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        let depth = self.depth(at.x, at.z);
        let mut layers = if at.height < at.water {
            Layers::plain(self.dirt, self.dirt, depth, self.stone)
        } else if at.height < SEA_LEVEL {
            Layers::plain(self.stone, self.stone, depth, self.stone)
        } else {
            Layers::plain(self.grass, self.dirt, depth, self.stone)
        };
        if let Some(rule) = &self.wedge {
            layers.alt[0] = wedge::of(at, rule, self.world, depth);
        }
        layers
    }
}

/// Whether the point `(x, z)` lies more than [`SPAWN_CLEAR`] and `more` blocks from the spawn.
fn clear_of_spawn(ctx: &GroundCtx<'_>, x: f64, z: f64, more: f64) -> bool {
    let [sx, sz] = ctx.spawn();
    let (dx, dz) = (x - sx, z - sz);
    let clear = SPAWN_CLEAR + more;
    dx * dx + dz * dz > clear * clear
}

/// The distance from the block column `(x, z)` to its nearest straight border with the sea, in
/// blocks: with a site of no zone (the ring past the world) or of a zone whose ground floods;
/// infinite where none of its map column's `sites` is one.
fn sea_distance(ground: &AdventureGround, sites: &Sites, x: i32, z: i32) -> f64 {
    let sea = |zone: Option<usize>| zone.is_none_or(|zone| ground.shapes[zone].floods);
    let p = [f64::from(x) + 0.5, f64::from(z) + 0.5];
    let squared = |a: [f64; 2]| (a[0] - p[0]) * (a[0] - p[0]) + (a[1] - p[1]) * (a[1] - p[1]);
    let Some(own) = (sites.iter()).min_by(|a, b| squared(a.at).total_cmp(&squared(b.at))) else {
        return f64::INFINITY;
    };
    if sea(own.zone) {
        return 0.0;
    }
    (sites.iter())
        .filter(|site| sea(site.zone))
        .map(|site| {
            let (dx, dz) = (site.at[0] - own.at[0], site.at[1] - own.at[1]);
            (squared(site.at) - squared(own.at)) / (2.0 * (dx * dx + dz * dz).sqrt())
        })
        .fold(f64::INFINITY, f64::min)
}
