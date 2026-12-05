//! The fae family's shape: the Fae Forest (biome/faewilds01 Bewitching Wood, faewilds02
//! Spellbound Thicket, faewilds03 Uncanny Valley; design wg2 section 5, survey-fae section 4).
//! Shape `fae`: one smooth surface for all three paths, y 76 to 116 with a broad flat shelf at
//! exactly 96 and low spiral curls on it ([`Surface`], the file's `shared:` block, the family's
//! seed), so fae zones meet with no seam; grass over the soil tree's dirt over fae stone, plain
//! stone in a wedge along hex borders; and under it each path's own void layer ([`voids`]):
//! fae03's caverns at y 50 under a water film, fae01's hall and the scoops cut into its surface,
//! fae02's hall and the gorges cut down to water at y 76, a film of which lies on the hall's
//! floor near them.
//!
//! A void is kept in the column's `extra` (its lowest and highest cell), so compose need not
//! work it out again; a cut is the column's height, and a gorge's water its liquid.

mod stamps;
#[cfg(test)]
mod tests;
mod voids;

use std::sync::Arc;

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use super::data::{Soil, Wedge};
use super::toolbox::noise::{simplex2, smooth_two_step_2x};
use super::toolbox::{soil, wedge};
use super::{
    Band, BandKind, Build, ComposeAt, Layers, LiquidKind, SettleAt, Settled, Shape, ShapeRow,
};
use crate::adventure::{PLATEAU_RADIUS, PLATEAU_RAMP, solid};
use crate::worldgen::smoothstep;
use stamps::{Stamps, StampsRow};
use voids::{Caverns, CavernsRow, Cuts, CutsRow, Hall, HallRow, Void};

/// Its version in the profile id: a change of this module's code bumps it.
pub(crate) const VERSION: u32 = 1;

/// The salts of the surface's and its curls' offsets (ours).
const SURFACE: u64 = 0xFAE0_0000_0000_0001;
const CURLS: u64 = 0xFAE0_0000_0000_0002;

/// How far from the spawn no void runs, in blocks: as far as the legacy caves keep off it, the
/// plateau, its ramp and 16 more (the arrival stands over solid ground).
const SPAWN_CLEAR: f64 = PLATEAU_RADIUS + PLATEAU_RAMP + 16.0;

/// A column's `extra`: bit 16 says it holds a void, its lowest cell in bits 0 to 7 and its
/// highest in bits 8 to 15; bit 17 that water fills the void to the path's level; bit 18 that the
/// void's floor is dirt; bit 19 that the column's top is a gorge's dirt bed.
const VOID: u32 = 1 << 16;
const WET: u32 = 1 << 17;
const DIRT_FLOOR: u32 = 1 << 18;
const GORGE: u32 = 1 << 19;

/// The dirt of fae02's gorge beds and some of its hall's floor (OBSERVED: kind 1, value 1, not the
/// fae dirt's 3).
const BED: Cell = solid(1, 1);

/// The family file's `shared:` block: the surface every fae zone of a world shares.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Shared {
    surface: SurfaceRow,
}

/// The surface (survey 2.1, 4.A): `floor(low + (high − low) · R(t))`, `t` one simplex octave at
/// `scale` mapped to 0..1 and `R` the exe's `smoothtwostep2x`, whose flat middle is the shelf;
/// on the shelf (`t` within `shelf` of 0.5) the curls' stamp field lifts it a block past each of
/// `steps`.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct SurfaceRow {
    scale: f64,
    low: f64,
    high: f64,
    curls: StampsRow,
    shelf: f64,
    steps: [f32; 2],
}

/// The surface of a world.
#[derive(Debug, Clone)]
struct Surface {
    row: SurfaceRow,
    offset: [f64; 2],
    curls: Stamps,
}

impl Surface {
    fn new(row: SurfaceRow, seed: u64) -> Self {
        Self {
            row,
            offset: stamps::offset(seed, SURFACE),
            curls: Stamps::new(row.curls, seed, CURLS),
        }
    }

    /// The surface at the block column `(x, z)`, before its floor.
    fn at(&self, x: i32, z: i32) -> f64 {
        let SurfaceRow {
            scale, low, high, ..
        } = self.row;
        let [ox, oz] = self.offset;
        let s = simplex2((f64::from(x) + ox) / scale, (f64::from(z) + oz) / scale);
        let t = ((s + 1.0) / 2.0).clamp(0.0, 1.0);
        // The ramp in f32, as the exe's sampler; t within 0..1.
        let ramp = f64::from(smooth_two_step_2x(t as f32));
        let mut h = low + (high - low) * ramp;
        if (t - 0.5).abs() < self.row.shelf {
            let b = self.curls.at(x, z);
            h += self.row.steps.iter().filter(|&&step| b > step).count() as f64;
        }
        h
    }
}

/// The water of a path: its top; near cuts whose field passes `fringe`, a film of it over a hall
/// floor raised or lowered to `floor` (fae02, OBSERVED: under a roof on 5.8 % of the columns, 85
/// % of the hall within 2 blocks of open water and 6 % past 20, its floor at 75).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Water {
    level: i32,
    #[serde(default)]
    fringe: Option<f32>,
    #[serde(default)]
    floor: Option<i32>,
}

/// A row's `params` block (data/shapes/fae.yaml): its path's void layer, cuts and water, and how
/// far from another zone's warped outline a cut reaches its full depth.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    #[serde(default)]
    caverns: Option<CavernsRow>,
    #[serde(default)]
    hall: Option<HallRow>,
    #[serde(default)]
    scoops: Option<CutsRow>,
    #[serde(default)]
    gorges: Option<CutsRow>,
    #[serde(default)]
    water: Option<Water>,
    fade: f64,
}

/// A path's voids, cuts and water.
#[derive(Debug, Clone)]
enum Under {
    /// fae03: the caverns, a water film over their floor.
    Caverns { caverns: Caverns, water: Water },
    /// fae01: the hall of air, the scoops over it.
    Scooped { hall: Hall, scoops: Cuts },
    /// fae02: the hall and the gorges down to the water.
    Gorged {
        hall: Hall,
        gorges: Cuts,
        water: Water,
    },
}

/// The shape its row `build.row` names.
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    match build.row.shape.as_str() {
        "fae" => Ok(Arc::new(Fae::new(build)?)),
        other => Err(format!("{}: no fae shape named {other}", build.key)),
    }
}

/// A Fae Forest path's ground.
#[derive(Debug)]
struct Fae {
    row: &'static ShapeRow,
    surface: Surface,
    under: Under,
    fade: f64,
    wedge: Option<Wedge>,
    /// The wedge's seed, the same on both sides of a border.
    world: u64,
    grass: Cell,
    dirt: Cell,
    stone: Cell,
}

impl Fae {
    fn new(build: &Build) -> Result<Self, String> {
        let params: Params = build.row.params()?;
        if build.row.soil != Soil::Tree {
            return Err("the fae forest's soil is the soil tree's".to_owned());
        }
        let shared: Shared = (build.shared.cloned())
            .ok_or_else(|| "the fae file has no shared block".to_owned())
            .and_then(|value| {
                serde_norway::from_value(value).map_err(|error| format!("shared: {error}"))
            })?;
        let seed = build.seeds.key;
        let under = match params.clone() {
            Params {
                caverns: Some(caverns),
                water: Some(water),
                hall: None,
                scoops: None,
                gorges: None,
                ..
            } => Under::Caverns {
                caverns: Caverns::new(caverns, seed),
                water,
            },
            Params {
                hall: Some(hall),
                scoops: Some(scoops),
                caverns: None,
                gorges: None,
                water: None,
                ..
            } => Under::Scooped {
                hall: Hall::new(hall, seed),
                scoops: Cuts::new(scoops, seed, voids::SCOOPS)?,
            },
            Params {
                hall: Some(hall),
                gorges: Some(gorges),
                water: Some(water),
                caverns: None,
                scoops: None,
                ..
            } => Under::Gorged {
                hall: Hall::new(hall, seed),
                gorges: Cuts::new(gorges, seed, voids::GORGES)?,
                water,
            },
            _ => {
                return Err(
                    "params: caverns and water, a hall and scoops, or a hall, gorges and water"
                        .to_owned(),
                );
            }
        };
        let ground = &build.biome.ground;
        Ok(Self {
            row: build.row,
            // The family's seed: every fae zone of a world shares one surface, so two of them
            // meet with no seam (survey A.4: 99.5 % of steps across fae borders 0 or 1).
            surface: Surface::new(shared.surface, build.seeds.family),
            under,
            fade: params.fade,
            wedge: build.row.wedge,
            world: build.seeds.world,
            grass: ground.surface,
            dirt: ground.soil,
            stone: ground.stone,
        })
    }

    /// The void a column's `extra` holds: its lowest and highest `y`.
    fn void(extra: u32) -> Option<(u8, u8)> {
        // A byte each: the conversions are exact.
        (extra & VOID != 0).then_some(((extra & 0xFF) as u8, ((extra >> 8) & 0xFF) as u8))
    }

    /// `void` kept in an `extra`.
    fn kept(void: Void) -> u32 {
        // Within 1 to 255 (under the surface's 116): the conversions are exact.
        VOID | void.low as u32 | ((void.high as u32) << 8)
    }

    /// The path's water, if it has any.
    fn water(&self) -> Option<Water> {
        match self.under {
            Under::Caverns { water, .. } | Under::Gorged { water, .. } => Some(water),
            Under::Scooped { .. } => None,
        }
    }
}

impl Shape for Fae {
    /// The surface less a half: the foundation rounds the blend, so a column inside the zone
    /// stands at the floor of the surface.
    fn field(&self, x: i32, z: i32, _: f64) -> f64 {
        self.surface.at(x, z) - 0.5
    }

    /// The path's cut and void under the blended surface (design wg2 3.11): a cut lowers the
    /// height, faded toward other zones and the plateau, and where it cuts through the void's roof
    /// the ground under it stays, so the void opens into its side (OBSERVED: fae01's scoops bottom
    /// out at 81-90, beside the hall); a void under a roof goes into `extra`. No void near the
    /// spawn, so the arrivals stand over solid ground.
    fn settle(&self, at: &SettleAt<'_>) -> Settled {
        let plain = Settled::plain(at.blended);
        let top = plain.height;
        let [sx, sz] = at.ctx.spawn();
        let (dx, dz) = (f64::from(at.x) + 0.5 - sx, f64::from(at.z) + 0.5 - sz);
        let clear = dx * dx + dz * dz > SPAWN_CLEAR * SPAWN_CLEAR;
        let cut = |depth: f64| {
            if depth <= 0.0 {
                return top;
            }
            let fade = at.plateau * smoothstep(at.border() / self.fade);
            // Between the cut's floor and the top: the conversion is exact.
            (f64::from(top) - fade * depth).round() as i32
        };
        match &self.under {
            Under::Caverns { caverns, .. } => match caverns.at(at.x, at.z).filter(|_| clear) {
                Some(void) => Settled {
                    extra: Self::kept(void) | WET,
                    ..plain
                },
                None => plain,
            },
            Under::Scooped { hall, scoops } => {
                let height = cut(scoops.depth(scoops.field(at.x, at.z), top));
                let hall =
                    (hall.at(at.x, at.z, top)).filter(|hall| clear && height > hall.void.high + 1);
                Settled {
                    height,
                    extra: hall.map_or(0, |hall| Self::kept(hall.void)),
                    ..plain
                }
            }
            Under::Gorged {
                hall,
                gorges,
                water,
            } => {
                let b = gorges.field(at.x, at.z);
                let height = cut(gorges.depth(b, top));
                let wet = |height: i32| {
                    (height < water.level).then_some((water.level, LiquidKind::Water))
                };
                let hall = hall.at(at.x, at.z, top).filter(|_| clear);
                let dirt = |dirt: bool| if dirt { DIRT_FLOOR } else { 0 };
                if height < top {
                    // A gorge's bed, under water to the level, the hall under it where it stays
                    // under a roof.
                    let extra = (hall.filter(|hall| height > hall.void.high + 1))
                        .map_or(0, |hall| Self::kept(hall.void) | dirt(hall.dirt));
                    return Settled {
                        height,
                        liquid: wet(height),
                        extra: GORGE | extra,
                    };
                }
                let Some(hall) = hall else {
                    return plain;
                };
                // Near a gorge a film of its water lies on the hall's floor.
                let fringe = (water.fringe.zip(water.floor))
                    .filter(|&(fringe, floor)| b > fringe && hall.void.high > floor + 1);
                let (void, extra) = match fringe {
                    Some((_, floor)) => (
                        Void {
                            low: floor + 1,
                            ..hall.void
                        },
                        WET,
                    ),
                    None => (hall.void, 0),
                };
                Settled {
                    extra: Self::kept(void) | extra | dirt(hall.dirt),
                    ..plain
                }
            }
        }
    }

    /// Grass over the soil tree's dirt over the fae stone, plain stone in the hex-border wedge;
    /// a gorge's bed dirt; the void as a band, of water to the path's level where it is wet.
    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        let extra = at.natural.extra;
        let mut layers = if extra & GORGE != 0 {
            Layers::plain(BED, BED, 2, self.stone)
        } else {
            // The tree: the build refused any other soil.
            let depth = soil::depth(self.row.soil, at.x, at.z).unwrap_or(1);
            Layers::plain(self.grass, self.dirt, depth, self.stone)
        };
        if let Some(rule) = &self.wedge {
            layers.alt[0] = wedge::of(at, rule, self.world, layers.soil_depth);
        }
        if let Some((low, high)) = Self::void(extra) {
            let kind = match self.water() {
                // The level is y 51 or 76: the conversion is exact.
                Some(water) if extra & WET != 0 => BandKind::Liquid {
                    top: water.level as u8,
                    kind: LiquidKind::Water,
                },
                _ => BandKind::Air,
            };
            layers.push_band(Band { low, high, kind });
            if extra & DIRT_FLOOR != 0 {
                let floor = low - 1;
                layers.push_band(Band {
                    low: floor,
                    high: floor,
                    kind: BandKind::Solid(BED),
                });
            }
        }
        layers
    }

    fn reach(&self) -> f64 {
        self.row.reach()
    }

    /// The shelf.
    fn base(&self) -> f64 {
        let SurfaceRow { low, high, .. } = self.surface.row;
        ((low + high) / 2.0).floor()
    }

    fn version(&self) -> u32 {
        VERSION
    }

    /// No sea of its own (OBSERVED: its only natural water is fae02's and fae03's).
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
