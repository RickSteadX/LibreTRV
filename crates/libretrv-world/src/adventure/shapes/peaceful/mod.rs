//! The peaceful family's shape: the Peaceful Hills (biome/peacefulhills_falltrees_caves; design
//! wg2 section 5, survey-peaceful section 4). Gentle hills from one simplex octave at scale 100 in
//! a narrow band (y 75 to 90), no cliffs, peaks or water of their own; under them one flat cave
//! lens ([`lens`]) whose floor is clamped at y 58/59 and whose ceiling follows the surface, opening
//! to the sky as dells where it reaches it. The soil is the tree, and the peaceful stone turns to
//! plain stone in a wedge along hex borders. No void runs near the spawn (the Novice arrival
//! stands here), as far as the legacy caves keep off it.
//!
//! The tutorial's start zone (biome/peacefulhills_falltrees) is the same surface with no lens
//! (`simplex`), and its spawn's plateau stands where the official start village's floor does: the
//! official spawn takes the ground where it stands, a place the official peaceful surface holds in
//! every world, while this surface takes a world's own offset (data/shapes/peaceful.yaml).
//!
//! A closed void's floor and ceiling are kept in the column's `extra`, so compose need not work the
//! lens out again; a dell is the column's height.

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
use lens::{Lens, Void};

/// Its version in the profile id: a change of this module's code bumps it.
pub(crate) const VERSION: u32 = 1;

/// The salt of the surface's offset (ours).
const SURFACE: u64 = 0x9EAC_E000_0001;

/// How far from the spawn no void runs, in blocks: as far as the legacy caves keep off it, the
/// plateau, its ramp and 16 more.
const SPAWN_CLEAR: f64 = PLATEAU_RADIUS + PLATEAU_RAMP + 16.0;

/// The bit of a column's `extra` that says it holds a closed void; its floor in bits 0 to 7 and
/// its ceiling in bits 8 to 15.
const VOID: u32 = 1 << 16;

/// A row's `params` block (data/shapes/peaceful.yaml).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    surface: Surface,
    /// The cave lens: `simplex_lens`'s, none for `simplex`.
    #[serde(default)]
    lens: Option<Lens>,
    /// How far from another zone's warped outline a dell reaches its full depth, in blocks: with
    /// the lens.
    #[serde(default)]
    dell_fade: Option<f64>,
    /// The height a spawn's plateau in the row's zone flattens to; the surface's middle unless
    /// given.
    #[serde(default)]
    plateau: Option<f64>,
}

/// The surface: one simplex octave at `scale`, `low` to `high`, floored.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Surface {
    scale: f64,
    low: f64,
    high: f64,
}

/// The shape its row `build.row` names: `simplex_lens`, the hills over their lens, or `simplex`,
/// the hills alone.
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    let lens = match build.row.shape.as_str() {
        "simplex_lens" => true,
        "simplex" => false,
        other => return Err(format!("{}: no peaceful shape named {other}", build.key)),
    };
    Ok(Arc::new(Peaceful::new(build, lens)?))
}

/// The Peaceful Hills' ground.
#[derive(Debug)]
struct Peaceful {
    row: &'static ShapeRow,
    surface: Surface,
    /// The surface's offset, the world's own.
    offset: [f64; 2],
    /// The lens and how far from another zone's warped outline its dells reach their full depth.
    lens: Option<(Lens, f64)>,
    plateau: f64,
    wedge: Option<Wedge>,
    /// The wedge's seed, the same on both sides of a border.
    world: u64,
    grass: Cell,
    dirt: Cell,
    stone: Cell,
}

impl Peaceful {
    fn new(build: &Build, lensed: bool) -> Result<Self, String> {
        let params: Params = build.row.params()?;
        if build.row.soil == Soil::Legacy {
            return Err("the peaceful hills' soil is the soil tree's".to_owned());
        }
        let lens = match (lensed, params.lens, params.dell_fade) {
            (true, Some(lens), Some(fade)) => Some((lens, fade)),
            (false, None, None) => None,
            (true, ..) => return Err("simplex_lens takes a lens and its dell_fade".to_owned()),
            (false, ..) => return Err("simplex takes no lens".to_owned()),
        };
        let Surface { low, high, .. } = params.surface;
        let ground = &build.biome.ground;
        // The family's seed: every peaceful zone of a world shares one surface, so two of them
        // meet with no seam.
        let word = mix(build.seeds.family ^ SURFACE);
        // 16 bits each: the conversions are exact.
        let along = |bits: u64| f64::from((bits & 0xFFFF) as u16) - 32_768.0;
        Ok(Self {
            row: build.row,
            surface: params.surface,
            offset: [along(word), along(word >> 16)],
            lens,
            plateau: params.plateau.unwrap_or((low + high) / 2.0 - 0.5),
            wedge: build.row.wedge,
            world: build.seeds.world,
            grass: ground.surface,
            dirt: ground.soil,
            stone: ground.stone,
        })
    }

    /// The closed void a column's `extra` holds: its lowest and highest `y`.
    fn void(extra: u32) -> Option<(u8, u8)> {
        // A byte each: the conversions are exact.
        (extra & VOID != 0).then_some(((extra & 0xFF) as u8, ((extra >> 8) & 0xFF) as u8))
    }
}

impl Shape for Peaceful {
    /// The surface before its floor, less a half: the foundation rounds the blend, so a column
    /// inside the zone stands at the floor of the surface (OBSERVED: 75 to 90, the floor of a
    /// linear map to 75..90.5).
    fn field(&self, x: i32, z: i32, _: f64) -> f64 {
        let Surface { scale, low, high } = self.surface;
        let s = simplex2(
            (f64::from(x) + self.offset[0]) / scale,
            (f64::from(z) + self.offset[1]) / scale,
        );
        low + (high - low) * (s + 1.0) / 2.0 - 0.5
    }

    /// The lens under the blended surface: a closed void into `extra`, or a dell as the height,
    /// faded toward other zones and the plateau (design wg2 3.11). No void near the spawn, so the
    /// arrivals stand on solid ground.
    fn settle(&self, at: &SettleAt<'_>) -> Settled {
        let plain = Settled::plain(at.blended);
        let Some((lens, dell_fade)) = &self.lens else {
            return plain;
        };
        let top = plain.height;
        let [sx, sz] = at.ctx.spawn();
        let (dx, dz) = (f64::from(at.x) + 0.5 - sx, f64::from(at.z) + 0.5 - sz);
        let clear = dx * dx + dz * dz > SPAWN_CLEAR * SPAWN_CLEAR;
        match lens.at(at.x, at.z, top) {
            Void::None => plain,
            Void::Closed { floor, ceiling } if clear => Settled {
                // Within 1 to 255: the conversions are exact.
                extra: VOID | floor as u32 | ((ceiling as u32) << 8),
                ..plain
            },
            Void::Closed { .. } => plain,
            Void::Open { floor } => {
                let fade = at.plateau * smoothstep(at.border() / dell_fade);
                let depth = f64::from(top - floor + 1);
                // Between the floor and the top: the conversion is exact.
                let height = (f64::from(top) - fade * depth).round() as i32;
                Settled { height, ..plain }
            }
        }
    }

    /// Grass over the soil tree's dirt over the peaceful stone, plain stone in the hex-border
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

    /// The row's plateau, else the surface's middle.
    fn base(&self) -> f64 {
        self.plateau
    }

    /// One cell of grass may roof a void (OBSERVED: roofs from 1 cell, the mouths' 1 to 5).
    fn min_roof(&self) -> i32 {
        1
    }

    fn version(&self) -> u32 {
        VERSION
    }

    /// No water of its own (OBSERVED: none in 47 k dell columns, none inside the zone).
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
