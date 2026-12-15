//! The Shores of the Everdark's shapes (data/everdark.yaml `ground`; notes/geodes/everdark-ground.md):
//! one per biome, each fitted to its own study, none a model of another.
//!
//! - **`plateau`**, the start (`shadow_01_groundclutter`): a raised plateau of short features
//!   whose heights are the capture's quantiles, never under 105 nor over 125; grass its whole soil.
//! - **`flats`**, `shadow_01`: one broad field over the biome stepped onto its three flats (93,
//!   108, 123) with ramps between; grass one cell over dirt.
//! - **`seafloor`**, `flood_ocean_02`: a floor at 76 give or take 3, grass over dirt 1:7.
//! - **`lava`**, `flood_ocean_lava_01`: never seen; a stone floor under lava (INFERRED).
//!
//! Each field maps a one-octave noise through its own distribution onto the biome's observed
//! height quantiles ([`Quantiles`]), so its shares are the capture's whatever the noise's form; the
//! noise's wave sets how wide its features run. The zone blend makes the borders: the start falls
//! to its neighbours over its last 18 blocks, the sea shelves from the shore.
//!
//! Shared by all four (the file's `shared`): one sea level for the world, water filling every
//! natural column under it (OBSERVED: the land's ponds hold the sea's water at its level), and in
//! the two land biomes the spike trenches, one field across their border ([`Trenches`]).

use std::sync::Arc;

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use super::toolbox::noise::{Sampler, simplex_sampler};
use super::toolbox::soil;
use super::{Add, Build, ComposeAt, Layers, LiquidKind, SettleAt, Settled, Shape, ShapeRow};
use crate::columns::{FNV_START, NO_ITEM_CELL_BIT, fnv};
use crate::worldgen::mix;

/// Its version in the profile id: a change of this module's code bumps it. The data's own
/// digest joins it ([`version`]).
const VERSION: u32 = 1;

/// The salts of the noises' offsets (ours).
const FIELD: u64 = 0x5AD0_0001;
const TRENCH: u64 = 0x5AD0_0002;
const DEEP: u64 = 0x5AD0_0003;

/// A trench column's bit in its `Natural`'s `extra`; the second bit, a trench one block deeper.
const IN_TRENCH: u32 = 1;
const DEEPER: u32 = 2;

/// The samples a noise's distribution is read from: a grid of this many a side ([`Quantiles`]).
const SAMPLES: i32 = 96;

/// Their spacing, in blocks (ours: wider than any wave, so the samples are near independent).
const SAMPLE_STEP: f32 = 211.0;

/// The file's `shared` block.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Shared {
    sea_level: i32,
    trenches: TrenchParams,
    #[serde(rename = "src")]
    _src: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct TrenchParams {
    wave: f32,
    deep: f64,
    spike: (u16, u32),
    light: u16,
}

/// A row's `params` block.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    wave: f32,
    heights: Vec<(f64, f64)>,
    #[serde(default)]
    flats: Vec<f64>,
    #[serde(default)]
    hold: f64,
    #[serde(default)]
    trench_share: f64,
    #[serde(rename = "src")]
    _src: String,
}

/// The shape its row `build.row` names.
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    let kind = match build.row.shape.as_str() {
        "plateau" => Kind::Plateau,
        "flats" => Kind::Flats,
        "seafloor" => Kind::SeaFloor,
        "lava" => Kind::Lava,
        other => return Err(format!("{}: no shadow shape named {other}", build.key)),
    };
    Ok(Arc::new(Shadow::new(build, kind)?))
}

/// The version of a shadow shape: the module's and the data's, so that a change to
/// data/everdark.yaml makes the Everdark's ground anew and no other world's.
fn version() -> u32 {
    let mut digest = FNV_START;
    fnv(
        &mut digest,
        crate::worlds::everdark::EVERDARK_YAML.as_bytes(),
    );
    // The digest's low bits, mixed with the code's version.
    VERSION ^ (digest as u32)
}

/// A noise's offset of a world: whole blocks within 32,768 either way.
fn offset(seed: u64, salt: u64) -> [f32; 2] {
    let word = mix(seed ^ salt);
    // 16 bits each: the conversions are exact.
    let along = |bits: u64| (bits & 0xFFFF) as f32 - 32_768.0;
    [along(word), along(word >> 16)]
}

/// The distribution of a noise, read from [`SAMPLES`]² samples, and the heights its quantiles map
/// to: `height(v)` puts a column whose noise is the `q` quantile at the data's `q` height.
#[derive(Debug, Clone)]
struct Quantiles {
    sorted: Vec<f32>,
    heights: Vec<(f64, f64)>,
}

impl Quantiles {
    fn new(noise: &Sampler, heights: Vec<(f64, f64)>) -> Result<Self, String> {
        let ordered = heights
            .windows(2)
            .all(|w| w[0].0 < w[1].0 && w[0].1 <= w[1].1);
        let ends =
            heights.first().map(|h| h.0) == Some(0.0) && heights.last().map(|h| h.0) == Some(1.0);
        if !ordered || !ends {
            return Err("heights: quantiles 0 to 1, rising, their heights not falling".to_owned());
        }
        let mut sorted = Vec::new();
        for i in 0..SAMPLES {
            for j in 0..SAMPLES {
                // Within an f32's whole numbers: the conversions are exact.
                sorted.push(noise.eval2(i as f32 * SAMPLE_STEP, j as f32 * SAMPLE_STEP));
            }
        }
        sorted.sort_by(f32::total_cmp);
        Ok(Self { sorted, heights })
    }

    /// The share of the samples under `v`, between neighbouring samples linearly.
    fn rank(&self, v: f32) -> f64 {
        let at = self.sorted.partition_point(|&s| s < v);
        let n = self.sorted.len();
        if at == 0 {
            return 0.0;
        }
        if at >= n {
            return 1.0;
        }
        let (low, high) = (self.sorted[at - 1], self.sorted[at]);
        let within = if high > low {
            f64::from((v - low) / (high - low))
        } else {
            0.0
        };
        // Fewer than 2^32 samples: the conversions are exact.
        ((at - 1) as f64 + within) / (n - 1) as f64
    }

    /// The noise value at the quantile `q` of the samples.
    fn value_at(&self, q: f64) -> f32 {
        let n = self.sorted.len();
        // 0 to n - 1: the conversion is exact after the clamp.
        let at = (q.clamp(0.0, 1.0) * (n - 1) as f64).round() as usize;
        self.sorted[at.min(n - 1)]
    }

    /// The height of a column whose noise is `v`.
    fn height(&self, v: f32) -> f64 {
        let q = self.rank(v);
        let at = self.heights.partition_point(|&(p, _)| p < q).max(1);
        let ((q0, h0), (q1, h1)) = (
            self.heights[at - 1],
            self.heights[at.min(self.heights.len() - 1)],
        );
        if q1 <= q0 {
            return h1;
        }
        h0 + (h1 - h0) * ((q - q0) / (q1 - q0)).clamp(0.0, 1.0)
    }
}

/// The spike trenches: the band about the middle of one noise, of the family's seed so that it
/// crosses the land biomes' border, as wide as the biome's share asks.
#[derive(Debug, Clone)]
struct Trenches {
    noise: Sampler,
    deep_noise: Sampler,
    /// How far from the noise's middle a trench reaches: the `share` quantile of the distance.
    half: f32,
    deep: f64,
    spike: Cell,
}

impl Trenches {
    fn new(params: &TrenchParams, share: f64, seed: u64) -> Self {
        let noise = simplex_sampler(1, params.wave, 0.0, 1.0).offset(offset(seed, TRENCH));
        let deep_noise = simplex_sampler(1, 8.0, 0.0, 1.0).offset(offset(seed, DEEP));
        let mut distances = Vec::new();
        for i in 0..SAMPLES {
            for j in 0..SAMPLES {
                // Within an f32's whole numbers: the conversions are exact.
                let v = noise.eval2(i as f32 * 37.0, j as f32 * 37.0);
                distances.push((v - 0.5).abs());
            }
        }
        distances.sort_by(f32::total_cmp);
        let half = if share > 0.0 {
            // 0 to the last: the conversion is exact after the clamp.
            let at = (share.clamp(0.0, 1.0) * (distances.len() - 1) as f64).round() as usize;
            distances[at]
        } else {
            -1.0
        };
        let (kind, value) = params.spike;
        Self {
            noise,
            deep_noise,
            half,
            deep: params.deep,
            spike: Cell {
                kind,
                data: value | NO_ITEM_CELL_BIT,
                light: params.light,
            },
        }
    }

    /// The trench bits of the block column `(x, z)`: none outside a trench.
    fn at(&self, x: i32, z: i32) -> u32 {
        // Block coordinates of a world are well within an f32's whole numbers.
        let (x, z) = (x as f32, z as f32);
        if (self.noise.eval2(x, z) - 0.5).abs() >= self.half {
            return 0;
        }
        let deeper = f64::from(self.deep_noise.eval2(x, z)) < self.deep;
        IN_TRENCH | if deeper { DEEPER } else { 0 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Plateau,
    Flats,
    SeaFloor,
    Lava,
}

/// One of the Everdark's grounds.
#[derive(Debug)]
struct Shadow {
    kind: Kind,
    row: &'static ShapeRow,
    field: Sampler,
    quantiles: Quantiles,
    flats: Vec<f64>,
    hold: f64,
    trenches: Option<Trenches>,
    sea_level: i32,
    surface: Cell,
    soil: Cell,
    stone: Cell,
}

impl Shadow {
    fn new(build: &Build, kind: Kind) -> Result<Self, String> {
        let shared: Shared = serde_norway::from_value(
            build
                .shared
                .cloned()
                .ok_or("the everdark ground has no shared block")?,
        )
        .map_err(|error| format!("shared: {error}"))?;
        let params: Params = build.row.params()?;
        let field =
            simplex_sampler(1, params.wave, 0.0, 1.0).offset(offset(build.seeds.key, FIELD));
        let quantiles = Quantiles::new(&field, params.heights)?;
        let land = matches!(kind, Kind::Plateau | Kind::Flats);
        let trenches = (land && params.trench_share > 0.0)
            .then(|| Trenches::new(&shared.trenches, params.trench_share, build.seeds.family));
        if soil::depth(build.row.soil, 0, 0).is_none() {
            return Err("the everdark's soil is the soil tree's".to_owned());
        }
        let ground = &build.biome.ground;
        Ok(Self {
            kind,
            row: build.row,
            field,
            quantiles,
            flats: params.flats,
            hold: params.hold.clamp(0.0, 0.95),
            trenches,
            sea_level: shared.sea_level,
            surface: ground.surface,
            soil: ground.soil,
            stone: ground.stone,
        })
    }

    /// `h` stepped onto the flats: between two flats, the middle `1 - hold` of the step a ramp
    /// and the rest flat at its ends.
    fn onto_flats(&self, h: f64) -> f64 {
        let below = self.flats.iter().rev().find(|&&flat| flat <= h);
        let above = self.flats.iter().find(|&&flat| flat > h);
        let (Some(&low), Some(&high)) = (below, above) else {
            return h;
        };
        let t = (h - low) / (high - low);
        let edge = self.hold / 2.0;
        let ramp = ((t - edge) / (1.0 - self.hold)).clamp(0.0, 1.0);
        low + (high - low) * crate::worldgen::smoothstep(ramp)
    }

    /// The liquid over the ground at `height`: the sea's, to its level, where the ground lies
    /// under it.
    fn liquid(&self, height: i32) -> Option<(i32, LiquidKind)> {
        let kind = match self.kind {
            Kind::Lava => LiquidKind::Lava,
            _ => LiquidKind::Water,
        };
        (height < self.sea_level).then_some((self.sea_level, kind))
    }

    /// The quantile height of the block column `(x, z)`'s noise.
    fn natural(&self, x: i32, z: i32) -> f64 {
        // Block coordinates of a world are well within an f32's whole numbers.
        let v = self.field.eval2(x as f32, z as f32);
        let h = self.quantiles.height(v);
        match self.kind {
            Kind::Flats => self.onto_flats(h),
            _ => h,
        }
    }
}

impl Shape for Shadow {
    fn field(&self, x: i32, z: i32, _: f64) -> f64 {
        self.natural(x, z)
    }

    /// The blended height; a trench set into it with its spike; the sea over it where it lies
    /// under the sea level.
    fn settle(&self, at: &SettleAt<'_>) -> Settled {
        let mut settled = Settled::plain(at.blended);
        if let Some(trenches) = &self.trenches
            && at.plateau > 0.0
        {
            let bits = trenches.at(at.x, at.z);
            if bits & IN_TRENCH != 0 {
                // The spike 1 (or 2) under the ground's top, on the trench's floor.
                let depth = if bits & DEEPER != 0 { 2 } else { 1 };
                settled.height -= depth + 1;
                settled.extra = bits;
            }
        }
        settled.liquid = self.liquid(settled.height);
        settled
    }

    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        let depth = soil::depth(self.row.soil, at.x, at.z).unwrap_or(1);
        let mut layers = match self.kind {
            // Grass the whole soil.
            Kind::Plateau => Layers::plain(self.surface, self.soil, depth.max(1), self.stone),
            // One grass cell over the dirt.
            Kind::Flats | Kind::SeaFloor => {
                Layers::plain(self.surface, self.soil, depth.max(0) + 1, self.stone)
            }
            Kind::Lava => Layers::plain(self.stone, self.stone, 1, self.stone),
        };
        if at.natural.extra & IN_TRENCH != 0
            && let Some(trenches) = &self.trenches
        {
            // The grass cut away over the dirt in shadow_01 (OBSERVED: dirt under 4,255 spikes),
            // the start's soil grass all through (grass under 1,925).
            if self.kind == Kind::Flats {
                layers.surface = self.soil;
            }
            // A model cell, with its block entity (OBSERVED: 6,379 of 6,379 carry the empty one).
            if let Some(spike) = Add::of(at.height + 1, at.height + 1, trenches.spike, false) {
                layers.push_add(spike.of_models());
            }
            layers.plantless = true;
        }
        layers
    }

    fn reach(&self) -> f64 {
        self.row.reach()
    }

    /// The quantile height at the middle of the distribution.
    fn base(&self) -> f64 {
        self.quantiles.height(self.quantiles.value_at(0.5))
    }

    #[cfg(test)]
    fn stepped(&self) -> bool {
        true
    }

    fn version(&self) -> u32 {
        version()
    }

    /// The sea level's water is the shape's own ([`Shadow::liquid`]), not the adventure seas'.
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
