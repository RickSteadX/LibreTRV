//! A flood world's deep floor (notes/water/gap-1-5.md section 5, gap-2-7.md section 3): one seeded
//! world field, continuous across every hex and ground border, which each ground maps onto its
//! own floor heights through quantiles (D7, D8), and the world's cap, which picks the map.
//!
//! - OBSERVED: two hexes' floors agree within 2 at their border, any two grounds, while their far
//!   floors differ; the same block of two seeds differs (a seeded field); the features are 300
//!   to 500 blocks across (autocorrelation 0.83 at lag 16, 0.42 at 128).
//! - INFERRED substitute (the noise UNKNOWN): the waves of the family's `floor.waves`, each a
//!   simplex at its scale with seed-drawn offsets, weighing the square root of its share of the
//!   variance (74 % at 420 blocks, 26 % at 38, which match the autocorrelation within 0.05 from
//!   lag 16 up).
//! - The cap: some worlds pile their floor at a ground's top level (the ocean at 68, undead at
//!   69), others not, and not by the level (OBSERVED, levels 6, 12, 13). INFERRED: drawn per world
//!   from its seed, `capped.p` of them; whether the seed or the local field decides is UNKNOWN.

use serde::Deserialize;

use super::noise::simplex2;
use super::quantiles::Quantiles;
use crate::adventure::shapes::{Family, data};
use crate::adventure::underground::unit;
use crate::worldgen::mix;

/// The salts of the cap's draw and of the waves' offsets (ours).
const CAP_SALT: u64 = 0xF100_D0CA;
const OFFSET_SALT: u64 = 0xF100_D0FF;

/// The span the seeded offsets are drawn in, in blocks (ours: wider than any wave).
const OFFSET_SPAN: u64 = 1 << 16;

/// A family file's `shared.floor`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FloorRow {
    /// Each wave's scale in blocks and its share of the variance.
    waves: Vec<(f64, f64)>,
    /// Whether the waves' offsets come from the world's seed.
    seeded: bool,
    capped: CapRow,
    #[serde(rename = "src")]
    _src: String,
}

/// The share of the worlds that cap their floor.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct CapRow {
    p: f64,
    #[serde(rename = "src")]
    _src: String,
}

/// One wave of the field.
#[derive(Debug, Clone, Copy)]
struct Wave {
    scale: f64,
    weight: f64,
    offset: [f64; 2],
}

/// The floor field of a world and its cap.
#[derive(Debug, Clone)]
pub(crate) struct Floor {
    waves: Vec<Wave>,
    capped: bool,
}

impl Floor {
    /// The field of `row` in the world whose family seed is `seed` (its flood grounds share it),
    /// `capped` the world's cap ([`drawn`]).
    ///
    /// # Errors
    ///
    /// When a wave's scale or share is not positive.
    pub(crate) fn new(row: &FloorRow, seed: u64, capped: bool) -> Result<Self, String> {
        let mut waves = Vec::new();
        for (at, &(scale, share)) in row.waves.iter().enumerate() {
            if !(scale > 0.0 && share > 0.0) {
                return Err(format!("floor.waves: [{scale}, {share}]: both positive"));
            }
            let offset = |axis: u64| {
                let draw = mix(seed ^ mix(OFFSET_SALT ^ (((at as u64) << 1) | axis)));
                // Under 2^16: the conversion is exact.
                if row.seeded {
                    (draw % OFFSET_SPAN) as f64
                } else {
                    0.0
                }
            };
            waves.push(Wave {
                scale,
                weight: share.sqrt(),
                offset: [offset(0), offset(1)],
            });
        }
        Ok(Self { waves, capped })
    }

    /// Whether its world caps the floor: its grounds map the field through their capped
    /// quantiles.
    pub(crate) fn capped(&self) -> bool {
        self.capped
    }

    /// The field at `(x, z)`.
    pub(crate) fn value(&self, x: f32, z: f32) -> f32 {
        let (x, z) = (f64::from(x), f64::from(z));
        let sum = (self.waves.iter()).fold(0.0, |sum, wave| {
            let at = |v: f64, offset: f64| (v + offset) / wave.scale;
            sum + wave.weight * simplex2(at(x, wave.offset[0]), at(z, wave.offset[1]))
        });
        sum as f32
    }

    /// A ground's map of the field onto its floor heights: `capped`, `(q, height)` rows from `q`
    /// 0 to 1, in a capped world, else `open`.
    ///
    /// # Errors
    ///
    /// As [`Quantiles::new`].
    pub(crate) fn map(
        &self,
        open: Vec<(f64, f64)>,
        capped: Vec<(f64, f64)>,
    ) -> Result<Quantiles, String> {
        let heights = if self.capped { capped } else { open };
        Quantiles::of(|x, z| self.value(x, z), heights)
    }

    /// The floor height `map` ([`Floor::map`]) gives the block column `(x, z)`.
    pub(crate) fn height(&self, map: &Quantiles, x: i32, z: i32) -> f64 {
        // Block coordinates of a world are well within an f32's whole numbers.
        map.height(self.value(x as f32, z as f32))
    }
}

/// Whether the world whose ground seed is `seed` caps its floor, `row` its family's floor.
pub(crate) fn capped(row: &FloorRow, seed: u64) -> bool {
    unit(mix(seed ^ CAP_SALT)) < row.capped.p
}

/// The cap of a world of `family` whose ground seed is `seed`, none where the family's file sets
/// no floor (every family's but the Drowned World's).
pub(crate) fn drawn(family: Family, seed: u64) -> Option<bool> {
    let row = data::file(family).shared.as_ref()?.get("floor")?;
    let row: FloorRow = serde_norway::from_value(row.clone()).ok()?;
    Some(capped(&row, seed))
}
