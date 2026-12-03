//! The tundra family's shape: the Permafrost (biome/tundra01 Icy Hills, tundra02 Dead of Winter
//! and the Adept outpost, tundra03 Frozen Wastes; design wg2 section 5, survey-tundra section 4).
//! A plain heightfield, `clamped_fbm`: smooth value-noise octaves mapped linearly onto each path's
//! band of heights and clamped there, so the band's ends lie flat (tundra02 y 94 to 107, tundra01
//! a floor at 92 under hills to 125, tundra03 up to a top near 130); no cliffs, peaks, lakes or
//! water. Under it one cave lens at a fixed height ([`lens`]), under a roof of its own, or in
//! tundra02 opening to the sky as a mouth where it meets the surface. One cell of snow over the
//! soil tree's permafrost over tundra stone, plain stone in a wedge along hex borders.
//!
//! A closed void's floor and ceiling are kept in the column's `extra`, so compose need not work
//! the lens out again; a mouth is the column's height.

mod lens;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use super::data::{Soil, Wedge};
use super::toolbox::{soil, wedge};
use super::{Band, BandKind, Build, ComposeAt, Layers, SettleAt, Settled, Shape, ShapeRow};
use crate::adventure::{PLATEAU_RADIUS, PLATEAU_RAMP};
use crate::worldgen::mix;
use lens::{Fbm, Lens};

/// Its version in the profile id: a change of this module's code bumps it.
pub(crate) const VERSION: u32 = 1;

/// The salt of the surface's noise (ours).
const SURFACE: u64 = 0x7D_2A00_0010;

/// How far from the spawn no void runs, in blocks: as far as the legacy caves keep off it, the
/// plateau, its ramp and 16 more.
const SPAWN_CLEAR: f64 = PLATEAU_RADIUS + PLATEAU_RAMP + 16.0;

/// The bit of a column's `extra` that says it holds a closed void; its floor in bits 0 to 7 and
/// its ceiling in bits 8 to 15.
const VOID: u32 = 1 << 16;

/// A row's `params` block (data/shapes/tundra.yaml).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    surface: Surface,
    lens: Lens,
    /// The least ground over a closed lens, in cells.
    roof: i32,
    /// Where a lens that would come through its roof opens to the sky: this many blocks or more
    /// from another zone's warped outline (nearer, the blend lowers the ground over the lens). It
    /// stays under its roof everywhere where this is left out.
    #[serde(default)]
    mouth_reach: Option<f64>,
}

/// The surface: `u = clamp((n − n[0]) / (n[1] − n[0]), 0, 1)` of the octaves `n`, then the floor
/// of `band[0] + (band[1] + 0.99 − band[0]) · u`: every level of the band, its ends flat.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Surface {
    noise: Fbm,
    n: [f64; 2],
    band: [f64; 2],
    /// The plateau's level at the spawn: the path's median top.
    base: f64,
}

/// The shape its row `build.row` names.
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    match build.row.shape.as_str() {
        "clamped_fbm" => Ok(Arc::new(Tundra::new(build)?)),
        other => Err(format!("{}: no tundra shape named {other}", build.key)),
    }
}

/// A Permafrost path's ground.
#[derive(Debug)]
struct Tundra {
    row: &'static ShapeRow,
    surface: Surface,
    lens: Lens,
    roof: i32,
    mouth_reach: Option<f64>,
    /// The path's seed: every zone of the path shares its surface and lens, so two of them meet
    /// with no seam (OBSERVED: no seam at hex edges inside a zone).
    seed: u64,
    wedge: Option<Wedge>,
    /// The wedge's seed, the same on both sides of a border.
    world: u64,
    snow: Cell,
    permafrost: Cell,
    stone: Cell,
}

impl Tundra {
    fn new(build: &Build) -> Result<Self, String> {
        let params: Params = build.row.params()?;
        if build.row.soil == Soil::Legacy {
            return Err("the tundra's soil is the soil tree's".to_owned());
        }
        let ground = &build.biome.ground;
        Ok(Self {
            row: build.row,
            surface: params.surface,
            lens: params.lens,
            roof: params.roof,
            mouth_reach: params.mouth_reach,
            seed: build.seeds.key,
            wedge: build.row.wedge,
            world: build.seeds.world,
            snow: ground.surface,
            permafrost: ground.soil,
            stone: ground.stone,
        })
    }

    /// The closed void a column's `extra` holds: its lowest and highest `y`.
    fn void(extra: u32) -> Option<(u8, u8)> {
        // A byte each: the conversions are exact.
        (extra & VOID != 0).then_some(((extra & 0xFF) as u8, ((extra >> 8) & 0xFF) as u8))
    }
}

impl Shape for Tundra {
    /// The clamped surface before its floor, less a half: the foundation rounds the blend, so a
    /// column inside the zone stands at the floor of the surface.
    fn field(&self, x: i32, z: i32, _: f64) -> f64 {
        let Surface { noise, n, band, .. } = self.surface;
        let u = ((noise.at(mix(self.seed ^ SURFACE), x, z) - n[0]) / (n[1] - n[0])).clamp(0.0, 1.0);
        band[0] + (band[1] + 0.99 - band[0]) * u - 0.5
    }

    /// The lens under the blended surface: a closed void into `extra`, its ceiling at most under
    /// the roof; or, where the path's lens opens, a mouth where it would come through the roof,
    /// the column's height then the void's floor. Near other zones and the plateau the void stays
    /// under its roof, so the ground keeps its blend there (design wg2 3.11). No void near the
    /// spawn, so the arrivals stand on solid ground.
    fn settle(&self, at: &SettleAt<'_>) -> Settled {
        let plain = Settled::plain(at.blended);
        let top = plain.height;
        let [sx, sz] = at.ctx.spawn();
        let (dx, dz) = (f64::from(at.x) + 0.5 - sx, f64::from(at.z) + 0.5 - sz);
        if dx * dx + dz * dz <= SPAWN_CLEAR * SPAWN_CLEAR {
            return plain;
        }
        let Some((floor, ceiling)) = self.lens.at(self.seed, at.x, at.z, top) else {
            return plain;
        };
        if floor > top || floor < 1 {
            return plain;
        }
        let roof = top - self.roof;
        let opens = |reach: f64| at.plateau >= 1.0 && at.border() >= reach;
        let ceiling = if ceiling <= roof {
            ceiling
        } else if self.mouth_reach.is_some_and(opens) {
            return Settled {
                height: floor - 1,
                ..plain
            };
        } else {
            roof
        };
        if ceiling < floor {
            return plain;
        }
        Settled {
            // Within 1 to 255: the conversions are exact.
            extra: VOID | floor as u32 | ((ceiling as u32) << 8),
            ..plain
        }
    }

    /// Snow over the soil tree's permafrost over tundra stone, plain stone in the hex-border
    /// wedge, and the closed void as a band of covered air.
    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        // The tree: the build refused the legacy soil.
        let depth = soil::depth(self.row.soil, at.x, at.z).unwrap_or(1);
        let mut layers = Layers::plain(self.snow, self.permafrost, depth, self.stone);
        if let Some(rule) = self.wedge {
            // The law gives the wedge's thickness under the soil (survey 4.2: `T` cells down from
            // the stone's top), the toolbox's its depth under the top.
            let under_soil = Wedge {
                depth: [rule.depth[0] + f64::from(depth), rule.depth[1]],
                ..rule
            };
            layers.alt[0] = wedge::of(at, &under_soil, self.world, depth);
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

    fn base(&self) -> f64 {
        self.surface.base
    }

    /// One cell of ground may roof the lens (OBSERVED: roofs from 1 cell in tundra01 and 03); a
    /// path's own roof is its row's.
    fn min_roof(&self) -> i32 {
        1
    }

    fn version(&self) -> u32 {
        VERSION
    }

    /// No water of its own (OBSERVED: every water cell lies in lots, dungeons or a neighbour's
    /// sea at the borders).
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
