//! The frontier's flat-floored cave layer (survey-frontier 2.5, 3.3, 6.4): broad chambers whose
//! floor lies at an absolute y (61 to 65), their ceiling some 15 blocks over it, where a region
//! noise runs over its level. Over a chamber's rim the floor rises and the ceiling drops, so a
//! chamber ends as a lens; the roof never comes closer than `roof` to the ground over it, which
//! caps the layer under a low plain. No tunnels: every official frontier gap is this layer.

use serde::Deserialize;

use super::Fractal;
use crate::worldgen::smoothstep;

/// The salts of its noises (ours).
const REGION: u64 = 0xF2_0C4E_0001;
const FLOOR: u64 = 0xF2_0C4E_0002;
const CEILING: u64 = 0xF2_0C4E_0003;

/// A row's cave layer.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Caves {
    /// Chambers open where `region + hill_bias * hill` runs over `level`, fully `rise` over it;
    /// `hill` is how high the ground rises over its plain, 0 to 1 (frontier02's ridges hold most
    /// of the layer, OBSERVED).
    region: Fractal,
    level: f64,
    rise: f64,
    #[serde(default)]
    hill_bias: f64,
    /// The floor's top cell: `y + round(relief * noise)`, raised `round(rim * edge²)` toward the
    /// rim.
    floor: Level,
    /// The highest air: `y + round(relief * noise)`, lowered `round(rim * edge²)` toward the rim.
    ceiling: Level,
    /// The least ground over the highest air, in blocks.
    roof: i32,
    /// The least gap a chamber keeps, in blocks.
    least: i32,
}

/// A level of the layer, `lift` higher under the highest ground, and how it bends toward the
/// rim.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Level {
    y: f64,
    relief: f64,
    noise: Fractal,
    #[serde(default)]
    lift: f64,
    rim: f64,
}

impl Caves {
    /// The void of the block column `(x, z)` under ground whose plain lies at `plain`, `hill` 0
    /// to 1: its lowest and highest air `y`, `None` where it holds none.
    pub(super) fn void(
        &self,
        seed: u64,
        x: i32,
        z: i32,
        plain: i32,
        hill: f64,
    ) -> Option<(i32, i32)> {
        let (fx, fz) = (f64::from(x), f64::from(z));
        let c = self.region.at(seed, REGION, fx, fz) + self.hill_bias * hill;
        let open = smoothstep((c - self.level) / self.rise);
        if open <= 0.0 {
            return None;
        }
        let edge = (1.0 - open) * (1.0 - open);
        let level = |level: &Level, salt: u64, toward: f64| {
            let y = level.y
                + (level.relief * level.noise.at(seed, salt, fx, fz) + level.lift * hill).round()
                + toward * (level.rim * edge).round();
            // Within a column's heights: the conversion is exact.
            y as i32
        };
        let floor = level(&self.floor, FLOOR, 1.0);
        let ceiling = level(&self.ceiling, CEILING, -1.0).min(plain - self.roof);
        (ceiling - floor >= self.least).then_some((floor + 1, ceiling))
    }
}
