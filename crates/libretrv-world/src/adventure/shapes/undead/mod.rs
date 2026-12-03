//! The undead family's shape: the Cursed Vale (biome/highlands_undead; design wg2 section 5,
//! survey-undead section 3). Shape `vale`: a flat plain at y 82 to 95 and broad tablelands at 108
//! to 117 joined by long even ramps, no hills, ridges or cliffs; under them one flat cave band
//! ([`lens`]) whose floor stays near y 58 and whose ceiling follows the ground, in networks of
//! passages and halls with near vertical walls, open to the sky in places as pits with a soil ramp
//! down one side and the roof's edge over the other; and soil dells with a cliff and a lip on one
//! side ([`Dells`]). The soil is the tree; the undead stone turns to plain stone in a wedge along
//! hex borders.
//!
//! The plateaus, the caves, their mouths and the dells lie at absolute positions (OBSERVED: caves
//! 99 % co-located in two worlds, the surfaces the same large shape); the plain's and the
//! tablelands' detail is each world's own, shared by every undead zone of it, so two undead zones
//! meet with no seam. A void under a roof or a lip is kept in the column's `extra` (its floor and
//! ceiling), so compose need not work it out again; a mouth's floor is the column's height.

mod lens;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use super::data::{Soil, Wedge};
use super::toolbox::noise::simplex2;
use super::toolbox::{soil, wedge};
use super::{Band, BandKind, Build, ComposeAt, Layers, SettleAt, Settled, Shape, ShapeRow};
use crate::adventure::{PLATEAU_RADIUS, PLATEAU_RAMP};
use crate::worldgen::{mix, smoothstep};
use lens::{Cave, Lens, Void};

/// Its version in the profile id: a change of this module's code bumps it.
pub(crate) const VERSION: u32 = 1;

/// The salt of the plain's and the tablelands' offsets (ours).
const SURFACE: u64 = 0x0DEA_D000_0001;

/// How far from the spawn no void, mouth or lip runs, in blocks: as far as the legacy caves keep
/// off it, the plateau, its ramp and 16 more.
const SPAWN_CLEAR: f64 = PLATEAU_RADIUS + PLATEAU_RAMP + 16.0;

/// The bit of a column's `extra` that says it holds a closed void; its lowest air `y` in bits 0
/// to 7 and its highest in bits 8 to 15.
const VOID: u32 = 1 << 16;

/// Octaves of the exe's 2D simplex: `octaves` of them from the wavelength `wave` (blocks), each
/// next one at half the wavelength and half the weight, the sum over the weights' (-1 to 1),
/// moved by `offset` blocks (survey-undead 3's `fbm`).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Fbm {
    wave: f64,
    #[serde(default = "one")]
    octaves: u32,
    offset: [f64; 2],
}

fn one() -> u32 {
    1
}

impl Fbm {
    /// Its value, -1 to 1, at the point `(x, z)` in blocks.
    pub(super) fn at(&self, x: f64, z: f64) -> f64 {
        let (x, z) = (x + self.offset[0], z + self.offset[1]);
        let (mut sum, mut weight, mut total, mut wave) = (0.0, 1.0, 0.0, self.wave);
        for octave in 0..self.octaves {
            // Each octave moved off the others', so they do not all pass 0 at one point (ours).
            let shift = 0.618_034 * f64::from(octave);
            sum += weight * simplex2(x / wave + shift, z / wave - shift);
            total += weight;
            weight *= 0.5;
            wave *= 0.5;
        }
        sum / total
    }

    /// It moved by `by` blocks more.
    fn moved(self, by: [f64; 2]) -> Self {
        Self {
            offset: [self.offset[0] + by[0], self.offset[1] + by[1]],
            ..self
        }
    }
}

/// A level: `mean` give or take each term's `relief` by its `fbm`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Level {
    mean: f64,
    terms: Vec<Term>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Term {
    relief: f64,
    fbm: Fbm,
}

impl Level {
    fn at(&self, x: f64, z: f64) -> f64 {
        (self.terms.iter()).fold(self.mean, |level, term| {
            level + term.relief * term.fbm.at(x, z)
        })
    }

    /// It moved by `by` blocks more, each term by a quarter of `by` more than the last.
    fn moved(mut self, by: [f64; 2]) -> Self {
        for (k, term) in self.terms.iter_mut().enumerate() {
            let k = 1.0 + 0.25 * k as f64;
            term.fbm = term.fbm.moved([by[0] * k, by[1] * k]);
        }
        self
    }
}

/// The surface (survey 3.1): the plain `floor`, the tablelands' `top`, and the mask between them,
/// `p = smoothstep((m - level) / width)`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Surface {
    mask: Fbm,
    level: f64,
    width: f64,
    floor: Level,
    top: Level,
}

/// The sinkholes with no cave under them (survey-undead 1.4: 43 % of its pits): soil-covered
/// dells where `fbm` runs over `level`, `depth` deep where it runs `ramp` over it, their sides
/// straight. Where `sides` runs over `rim` the rim stands unlowered until the dell is `cliff`
/// deep, and over it a `lip` of cells overhangs the dell's side (OBSERVED: one side a slope, the
/// other a cliff with a lip of 1 to 3 cells over the drop).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Dells {
    fbm: Fbm,
    level: f64,
    ramp: f64,
    depth: f64,
    sides: Fbm,
    rim: f64,
    cliff: f64,
    lip: i32,
}

impl Dells {
    /// How far a dell lowers the block column `(x, z)`, in blocks.
    fn drop(&self, x: i32, z: i32) -> f64 {
        let n = self.fbm.at(f64::from(x), f64::from(z));
        self.depth * ((n - self.level) / self.ramp).clamp(0.0, 1.0)
    }

    /// Whether the block column `(x, z)`, a dell lowering it by `drop`, stands on a cliff's rim.
    fn rim(&self, x: i32, z: i32, drop: f64) -> bool {
        drop < self.cliff && self.sides.at(f64::from(x), f64::from(z)) > self.rim
    }
}

/// A row's `params` block (data/shapes/undead.yaml).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    surface: Surface,
    lens: Lens,
    dells: Dells,
    /// How far from another zone's warped outline the dells, the voids and their mouths reach their full
    /// depth, in blocks.
    fade: f64,
}

/// The shape its row `build.row` names.
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    match build.row.shape.as_str() {
        "vale" => Ok(Arc::new(Vale::new(build)?)),
        other => Err(format!("{}: no undead shape named {other}", build.key)),
    }
}

/// The Cursed Vale's ground.
#[derive(Debug)]
struct Vale {
    row: &'static ShapeRow,
    /// The surface, its plain and tablelands moved by the world's own offsets.
    surface: Surface,
    lens: Lens,
    dells: Dells,
    fade: f64,
    wedge: Option<Wedge>,
    /// The wedge's seed, the same on both sides of a border.
    world: u64,
    grass: Cell,
    dirt: Cell,
    stone: Cell,
}

impl Vale {
    fn new(build: &Build) -> Result<Self, String> {
        let params: Params = build.row.params()?;
        if build.row.soil == Soil::Legacy {
            return Err("the cursed vale's soil is the soil tree's".to_owned());
        }
        let ground = &build.biome.ground;
        // The family's seed: every undead zone of a world shares one surface.
        let word = mix(build.seeds.family ^ SURFACE);
        // 16 bits each: the conversions are exact.
        let along = |bits: u64| f64::from((bits & 0xFFFF) as u16) - 32_768.0;
        let mut surface = params.surface;
        surface.floor = surface.floor.moved([along(word), along(word >> 16)]);
        surface.top = surface.top.moved([along(word >> 32), along(word >> 48)]);
        Ok(Self {
            row: build.row,
            surface,
            lens: params.lens,
            dells: params.dells,
            fade: params.fade,
            wedge: build.row.wedge,
            world: build.seeds.world,
            grass: ground.surface,
            dirt: ground.soil,
            stone: ground.stone,
        })
    }

    /// The `extra` of a column holding `void`: air from its floor + 1 to its ceiling - 1.
    fn extra(void: Void) -> u32 {
        // Within 1 to 255: the conversions are exact.
        VOID | (void.floor + 1) as u32 | (((void.ceiling - 1) as u32) << 8)
    }

    /// The closed void a column's `extra` holds: its lowest and highest air `y`.
    fn void(extra: u32) -> Option<(u8, u8)> {
        // A byte each: the conversions are exact.
        (extra & VOID != 0).then_some(((extra & 0xFF) as u8, ((extra >> 8) & 0xFF) as u8))
    }
}

impl Shape for Vale {
    /// The plain, rising to the tablelands where the mask runs over its level, less a half: the
    /// foundation rounds the blend, so a column stands at the floor of the surface.
    fn field(&self, x: i32, z: i32, _: f64) -> f64 {
        let Surface {
            mask,
            level,
            width,
            floor,
            top,
        } = &self.surface;
        let (x, z) = (f64::from(x), f64::from(z));
        let p = smoothstep((mask.at(x, z) - level) / width);
        let plain = floor.at(x, z);
        if p <= 0.0 {
            return plain - 0.5;
        }
        plain + (top.at(x, z) - plain) * p - 0.5
    }

    /// The dells lower the blended top, or stand as a cliff's rim with a lip over the dell's
    /// side; the lens under the top gives a closed void, kept in `extra`, or lowers the column to
    /// a mouth's floor or its ramp. All of it fades toward other zones and the plateau (design wg2
    /// 3.11); no void or mouth near the spawn.
    fn settle(&self, at: &SettleAt<'_>) -> Settled {
        let fade = || smoothstep(at.border() / self.fade);
        let [sx, sz] = at.ctx.spawn();
        let (dx, dz) = (f64::from(at.x) + 0.5 - sx, f64::from(at.z) + 0.5 - sz);
        let clear = dx * dx + dz * dz > SPAWN_CLEAR * SPAWN_CLEAR;
        let mut plain = Settled::plain(at.blended);
        let dell = self.dells.drop(at.x, at.z);
        if dell > 0.0 {
            let drop = dell * at.plateau * fade();
            let ground = Settled::plain(at.blended - drop).height;
            if !(clear && self.dells.rim(at.x, at.z, drop)) {
                plain.height = ground;
            } else if plain.height - self.dells.lip - ground >= 3 {
                let void = Void {
                    floor: ground,
                    ceiling: plain.height - self.dells.lip + 1,
                };
                return Settled {
                    extra: Self::extra(void),
                    ..plain
                };
            }
        }
        if !clear {
            return plain;
        }
        match self.lens.at(at.x, at.z, plain.height, fade) {
            Cave::None => plain,
            Cave::Lowered(height) => Settled { height, ..plain },
            Cave::Closed(void) => Settled {
                extra: Self::extra(void),
                ..plain
            },
        }
    }

    /// Grass over the soil tree's dirt over the undead stone, plain stone in the hex-border
    /// wedge, and the closed void as a band of covered air.
    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        // The tree or its offset: the build refused the legacy soil.
        let depth = soil::depth(self.row.soil, at.x, at.z).unwrap_or(1);
        let mut layers = Layers::plain(self.grass, self.dirt, depth, self.stone);
        if let Some(rule) = &self.wedge {
            layers.alt[0] = wedge::of(at, rule, self.world, depth);
        }
        if let Some((low, high)) = Self::void(at.natural.extra) {
            layers.push_band(Band {
                low,
                high,
                kind: BandKind::Air,
            });
        }
        layers
    }

    fn reach(&self) -> f64 {
        self.row.reach()
    }

    /// The plain's mean.
    fn base(&self) -> f64 {
        self.surface.floor.mean
    }

    /// One cell of ground may roof a void at a mouth's edge (OBSERVED: the mouths' lips).
    fn min_roof(&self) -> i32 {
        1
    }

    fn version(&self) -> u32 {
        VERSION
    }

    /// No water of its own (OBSERVED: 0.04 % of the columns, in mouths under 60; its water is
    /// the isles' at their borders).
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
