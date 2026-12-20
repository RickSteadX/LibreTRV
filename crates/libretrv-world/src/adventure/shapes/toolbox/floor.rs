//! A flood world's deep floor: one seeded
//! world field, continuous across every hex and ground border, which each ground maps onto its
//! own floor heights through quantiles, and the world's cap, which picks the map.

use serde::Deserialize;

use super::noise::simplex2;
use super::quantiles::Quantiles;
use crate::adventure::shapes::{Family, data};
use crate::adventure::underground::unit;
use crate::worldgen::mix;

/// The salts of the cap's draw and of the waves' offsets.
const CAP_SALT: u64 = 0xF100_D0CA;
const OFFSET_SALT: u64 = 0xF100_D0FF;

/// The span the seeded offsets are drawn in, in blocks (wider than any wave).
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
