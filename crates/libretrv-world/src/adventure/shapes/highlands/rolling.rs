//! The Medieval Highlands' ground (biome/highlands02; survey-highlands 1 and 4.1): broad swells
//! and basins over a regional swell, skewed up (a soft floor near 90, a long tail to 150), no
//! ridge, terrace or cliff; under it a single cave band whose floor is flat at y 72 to 75, whose
//! roof stays some 10 blocks under the surface, and which whole regions lack.

use serde::Deserialize;

use super::{Ground, octaves};
use crate::adventure::shapes::{Band, BandKind, Build, ComposeAt, Layers, Shape, ShapeRow};
use crate::worldgen::{mix, smoothstep, value_noise};

/// The salts of its noises (ours).
const SURFACE: u64 = 0x41_6000_0001;
const REGION: u64 = 0x41_6000_0002;
const FOOTPRINT: u64 = 0x41_6000_0003;
const JITTER: u64 = 0x41_6000_0004;
const FLOOR: u64 = 0x41_6000_0005;

/// A row's `params` block (data/shapes/highlands.yaml).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    surface: Surface,
    caves: Caves,
}

/// The surface: `base + f` where the sum of octaves `f` is up, `base + low_side · f` where it is
/// down.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Surface {
    base: f64,
    low_side: f64,
    /// `[weight, wavelength]` of each octave of value noise.
    octaves: Vec<[f64; 2]>,
}

/// The cave band (survey 1.3, 4.1.3): a void from an absolute floor to a roof under the surface,
/// where regions hold caves and a fine noise carves their chambers.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Caves {
    /// The regions: a noise eased in from `level` over `rise`, its octaves' sum over their
    /// weights'.
    region: Noise,
    /// The chambers: carved `e` 0 to 1 over `edge` where the noise passes `cut` times how far the
    /// column lies outside a region.
    footprint: Footprint,
    /// The first air: `round(y + rise · (1 - e)² + jitter[0] · v(jitter[1]))`, a chamber's rim
    /// higher than its middle.
    floor: Floor,
    roof: Roof,
    /// No cave within `clear[0]` blocks of the spawn, easing in over `clear[1]` more (ours, as
    /// the legacy caves keep off the plateau).
    clear: [f64; 2],
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Noise {
    octaves: Vec<[f64; 2]>,
    level: f64,
    rise: f64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Footprint {
    octaves: Vec<[f64; 2]>,
    cut: f64,
    edge: f64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Floor {
    y: f64,
    rise: f64,
    jitter: [f64; 2],
}

/// The last air: `min(h - cover, y + min(most, lift · max(0, h - from)))`, lowered by
/// `round(pinch · (1 - e))` toward a chamber's rim, moved by `round(jitter[0] · v(jitter[1]))`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Roof {
    y: f64,
    from: f64,
    lift: f64,
    most: f64,
    pinch: f64,
    cover: f64,
    jitter: [f64; 2],
}

/// `octaves` of `seed`'s value noise over the sum of their weights: -1 to 1.
fn normalised(seed: u64, list: &[[f64; 2]], x: f64, z: f64) -> f64 {
    let total: f64 = list.iter().map(|[weight, _]| weight).sum();
    octaves(seed, list, x, z) / total
}

/// The Medieval Highlands' shape.
#[derive(Debug)]
pub(super) struct Rolling {
    row: &'static ShapeRow,
    ground: Ground,
    surface: Surface,
    caves: Caves,
    seed: u64,
}

impl Rolling {
    pub(super) fn new(build: &Build) -> Result<Self, String> {
        let params: Params = build.row.params()?;
        Ok(Self {
            row: build.row,
            ground: Ground::of(build)?,
            surface: params.surface,
            caves: params.caves,
            // Every zone of the path shares its ground: two of them meet without a seam.
            seed: build.seeds.key,
        })
    }

    /// The cave band's first and last air under the block column `(x, z)`, its surface at
    /// `height` and `away` blocks from the spawn, where it has one.
    fn void(&self, x: i32, z: i32, height: i32, away: f64) -> Option<(i32, i32)> {
        let caves = &self.caves;
        let roof = &caves.roof;
        // The roof at its highest and the floor at its lowest: no air under lower ground.
        if f64::from(height) - roof.cover + roof.jitter[0] < caves.floor.y + 1.0 {
            return None;
        }
        let clear = smoothstep((away - caves.clear[0]) / caves.clear[1]);
        if clear <= 0.0 {
            return None;
        }
        let (fx, fz) = (f64::from(x), f64::from(z));
        let region = normalised(mix(self.seed ^ REGION), &caves.region.octaves, fx, fz);
        let active = clear * smoothstep((region - caves.region.level) / caves.region.rise);
        let foot = &caves.footprint;
        let chamber = normalised(mix(self.seed ^ FOOTPRINT), &foot.octaves, fx, fz);
        let e = ((chamber - foot.cut * (1.0 - active)) / foot.edge).clamp(0.0, 1.0);
        if e <= 0.0 {
            return None;
        }
        let rim = 1.0 - e;
        let noise = |salt: u64, wave: f64| value_noise(mix(self.seed ^ salt), 0, fx, fz, wave);
        let floor = &caves.floor;
        let low =
            floor.y + floor.rise * rim * rim + floor.jitter[0] * noise(FLOOR, floor.jitter[1]);
        let lift = (roof.lift * (f64::from(height) - roof.from).max(0.0)).min(roof.most);
        let high = (f64::from(height) - roof.cover).min(roof.y + lift).round()
            - (roof.pinch * rim).round()
            + (roof.jitter[0] * noise(JITTER, roof.jitter[1])).round();
        // Within the column's height: the conversions are exact.
        let (low, high) = (low.round() as i32, high as i32);
        (high > low).then_some((low, high))
    }
}

impl Shape for Rolling {
    fn field(&self, x: i32, z: i32, _: f64) -> f64 {
        let s = &self.surface;
        let f = octaves(
            mix(self.seed ^ SURFACE),
            &s.octaves,
            f64::from(x),
            f64::from(z),
        );
        s.base + if f >= 0.0 { f } else { s.low_side * f }
    }

    /// Grass, the tree's dirt and stone; the cave band's void under it, none where floors clear
    /// the ground.
    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        let (x, z, height) = (at.x, at.z, at.height);
        let mut layers = self.ground.layers(x, z, height, at.water);
        if at.cleared {
            return layers;
        }
        let [sx, sz] = at.ctx().spawn();
        let (dx, dz) = (f64::from(x) + 0.5 - sx, f64::from(z) + 0.5 - sz);
        if let Some((low, high)) = self.void(x, z, height, (dx * dx + dz * dz).sqrt())
            && let (Ok(low), Ok(high)) = (u8::try_from(low), u8::try_from(high))
        {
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

    fn version(&self) -> u32 {
        super::VERSION
    }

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
