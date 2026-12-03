//! The Desert of Secrets (biome/frontier02, the Master starting zone; survey-frontier 3 and 6.2),
//! shape `ridge_plateau`: a plateau at 87 to 96, and sharp-crested ridges with straight flanks
//! along the zero lines of a slow noise, `height · m · (1 − |f| / width)` where a mask `m` lets
//! them stand, faded out toward the zone's borders (OBSERVED: the surface's q90 rises from 96 at
//! a border to 116 64 blocks in). Its row's short reach keeps its coasts steep. Under it the cave
//! layer ([`Caves`]), under the ridges most of all.

use serde::Deserialize;

use super::caves::Caves;
use super::{Fractal, Ground, Plain, clear_of_spawn};
use crate::adventure::shapes::{Band, BandKind, Build, ComposeAt, Layers, Shape, ShapeRow};
use crate::worldgen::smoothstep;

/// The salts of its noises (ours).
const PLAIN: u64 = 0xF2_02A1_0000;
const CREST: u64 = 0xF2_02C0_0001;
const MASK: u64 = 0xF2_02C0_0002;

/// A row's `params` block (data/shapes/frontier.yaml).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    plain: Plain,
    ridges: Ridges,
    caves: Caves,
}

/// The ridges (survey 3.2, 6.2.2): `height · m · max(0, 1 − |crest| / width)`, `m =
/// smoothstep((mask − level) / rise)`, times `smoothstep(inner / fade)` (`inner` twice the
/// distance into the zone).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ridges {
    height: f64,
    width: f64,
    crest: Fractal,
    mask: Fractal,
    level: f64,
    rise: f64,
    fade: f64,
}

impl Ridges {
    /// How high the ridges stand over the plateau at the block column `(x, z)`.
    fn at(&self, seed: u64, x: i32, z: i32, inner: f64) -> f64 {
        let fade = smoothstep(inner / self.fade);
        if fade <= 0.0 {
            return 0.0;
        }
        let (x, z) = (f64::from(x), f64::from(z));
        let m = smoothstep((self.mask.at(seed, MASK, x, z) - self.level) / self.rise);
        if m <= 0.0 {
            return 0.0;
        }
        let crest = 1.0 - self.crest.at(seed, CREST, x, z).abs() / self.width;
        self.height * m * crest.max(0.0) * fade
    }
}

/// The shape: frontier02's ground.
#[derive(Debug)]
pub(in crate::adventure::shapes) struct RidgePlateau {
    row: &'static ShapeRow,
    plain: Plain,
    ridges: Ridges,
    caves: Caves,
    /// The row key's seed: its noises, the same in every zone of the path.
    seed: u64,
    ground: Ground,
}

impl RidgePlateau {
    pub(super) fn new(build: &Build) -> Result<Self, String> {
        let params: Params = build.row.params()?;
        Ok(Self {
            row: build.row,
            plain: params.plain,
            ridges: params.ridges,
            caves: params.caves,
            seed: build.seeds.key,
            ground: Ground::of(build)?,
        })
    }
}

impl Shape for RidgePlateau {
    /// The plateau with its ridges.
    fn field(&self, x: i32, z: i32, inner: f64) -> f64 {
        self.plain.at(self.seed, PLAIN, x, z) + self.ridges.at(self.seed, x, z, inner)
    }

    /// The frontier's soil, and the cave layer, its chambers more common the higher the ground
    /// over the plateau (OBSERVED: 13 to 19 % of the columns under the plain, 45 to 87 % under
    /// ground at 128 to 143).
    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        let mut layers = self.ground.layers(at);
        let hill = (f64::from(at.height) - self.plain.base) / self.ridges.height;
        let clear = clear_of_spawn(&at.ctx(), f64::from(at.x) + 0.5, f64::from(at.z) + 0.5, 0.0);
        let void = (self.caves).void(self.seed, at.x, at.z, at.height, hill.clamp(0.0, 1.0));
        if clear && let Some((low, high)) = void {
            // Both under 256: the conversions are exact.
            layers.push_band(Band {
                low: low as u8,
                high: high as u8,
                kind: BandKind::Air,
            });
        }
        layers
    }

    fn reach(&self) -> f64 {
        self.row.reach()
    }

    fn base(&self) -> f64 {
        self.plain.base
    }

    fn version(&self) -> u32 {
        super::VERSION
    }

    /// No water of its own (OBSERVED: its water is structures' and neighbours' spill).
    fn floods(&self) -> bool {
        false
    }

    fn shore(&self) -> Option<libretrv_content::kiwi::Cell> {
        None
    }

    fn tunnels(&self) -> f64 {
        self.row.tunnels()
    }
}
