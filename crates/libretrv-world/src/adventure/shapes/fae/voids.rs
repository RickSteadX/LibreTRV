//! Each fae path's own void layer under the shared surface (survey-fae 2.5-2.7 and 4.E-4.G): a 2D
//! plan extruded between a floor and a roof, so its walls stand vertical (OBSERVED: 95-99 % of
//! the air at one height is air lower down too).
//!
//! - fae03 (Uncanny Valley), [`Caverns`]: spiral caverns floored at exactly y 50 under a water
//!   film at 51, tall ones whose roof rises to 72 inward and low ones 3 to 5 high.
//! - fae01 (Bewitching Wood) and fae02 (Spellbound Thicket), [`Hall`]: a hall whose roof follows
//!   the ground a few cells under it and whose floor lies some ten cells lower, flat under high
//!   ground (fae01: rounded corridors round pillars, floor near y 78, roof rising with the ground
//!   to 97; fae02: thin meandering walls under half the zone, floor 73 to 76, roof near 87). Into
//!   it cut fae01's scoops and fae02's gorges ([`Cuts`]).
//!
//! Every plan is a world's own (seeded offsets), drawn at the column alone: nothing here reads a
//! neighbour, a zone or a plan.

use serde::Deserialize;

use super::stamps::{Fractal, Noise, Octave, Stamps, StampsRow};

/// A void in a column: air (or water to the layer's level) from `low` to `high`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Void {
    pub(super) low: i32,
    pub(super) high: i32,
}

/// The salts of the fae fields' offsets (ours).
const TALL: u64 = 0xFAE0_0000_0003_0001;
const LOW: u64 = 0xFAE0_0000_0003_0002;
const PLAN: u64 = 0xFAE0_0000_0001_0001;
const REGION: u64 = 0xFAE0_0000_0001_0002;
const FLOOR: u64 = 0xFAE0_0000_0001_0003;
const ROOF: u64 = 0xFAE0_0000_0001_0004;
const DIRT: u64 = 0xFAE0_0000_0001_0005;
const LIFT: u64 = 0xFAE0_0000_0001_0007;
pub(super) const SCOOPS: u64 = 0xFAE0_0000_0001_0006;
pub(super) const GORGES: u64 = 0xFAE0_0000_0002_0001;

/// A stamp layer of the caverns: where its field runs over `level`, the void is `profile`'s
/// height at the field's rise over the level (points of rise and height, linear between them,
/// rounded; the last height past the last point).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LayerRow {
    stamps: StampsRow,
    level: f32,
    profile: Vec<[f32; 2]>,
}

impl LayerRow {
    /// The void's height at a rise of `rise` over the level.
    fn height(&self, rise: f32) -> i32 {
        let mut last = [0.0, 0.0];
        for &[at, height] in &self.profile {
            if rise <= at {
                let [from, low] = last;
                let k = if at > from {
                    (rise - from) / (at - from)
                } else {
                    1.0
                };
                // A few cells: the conversion is exact.
                return (low + k * (height - low)).round() as i32;
            }
            last = [at, height];
        }
        last[1].round() as i32
    }
}

/// fae03's caverns (survey 2.5, 4.E): two stamp layers over one floor, the taller holding.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CavernsRow {
    /// The floor's top cell, stone (OBSERVED: exactly y 50 on 98.8 % of world 12's voids).
    floor: i32,
    tall: LayerRow,
    low: LayerRow,
}

/// fae03's caverns of a world.
#[derive(Debug, Clone)]
pub(super) struct Caverns {
    row: CavernsRow,
    tall: Stamps,
    low: Stamps,
}

impl Caverns {
    pub(super) fn new(row: CavernsRow, seed: u64) -> Self {
        Self {
            tall: Stamps::new(row.tall.stamps, seed, TALL),
            low: Stamps::new(row.low.stamps, seed, LOW),
            row,
        }
    }

    /// The cavern under the block column `(x, z)`, if one runs there: its cells over the floor.
    pub(super) fn at(&self, x: i32, z: i32) -> Option<Void> {
        let layer = |row: &LayerRow, stamps: &Stamps| {
            let b = stamps.at(x, z);
            (b > row.level).then(|| row.height(b - row.level))
        };
        let cells = layer(&self.row.tall, &self.tall).max(layer(&self.row.low, &self.low))?;
        let floor = self.row.floor;
        (cells > 0).then_some(Void {
            low: floor + 1,
            high: floor + cells,
        })
    }
}

/// A line of the column's top: `base + slope · top`.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Line {
    base: f64,
    #[serde(default)]
    slope: f64,
}

impl Line {
    fn at(&self, top: i32) -> f64 {
        self.base + self.slope * f64::from(top)
    }
}

/// A hall's plan: where it runs.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(untagged)]
pub(super) enum PlanRow {
    Pillars(PillarsRow),
    Walls(WallsRow),
}

/// Round pillars: the exe's `simplex` of `octaves` octaves at `scale` over `level` (fae01).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PillarsRow {
    octaves: i32,
    scale: f32,
    level: f32,
}

/// Thin walls: within the regions where `region` runs over `level`, open where `walls` runs
/// `width` or more from its zero lines (fae02).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WallsRow {
    region: Octave,
    level: f64,
    walls: Octave,
    width: f64,
}

#[derive(Debug, Clone, Copy)]
enum Plan {
    Pillars(Fractal, f32),
    Walls {
        region: Noise,
        level: f64,
        walls: Noise,
        width: f64,
    },
}

impl Plan {
    fn new(row: PlanRow, seed: u64) -> Self {
        match row {
            PlanRow::Pillars(PillarsRow {
                octaves,
                scale,
                level,
            }) => Self::Pillars(Fractal::new(octaves, scale, seed, PLAN), level),
            PlanRow::Walls(WallsRow {
                region,
                level,
                walls,
                width,
            }) => Self::Walls {
                region: Noise::new(region, seed, REGION),
                level,
                walls: Noise::new(walls, seed, PLAN),
                width,
            },
        }
    }

    /// Whether it holds the block column `(x, z)`, its level raised by `raise`.
    fn holds(&self, x: i32, z: i32, raise: f64) -> bool {
        match self {
            Self::Pillars(plan, level) => f64::from(plan.at(x, z)) > f64::from(*level) + raise,
            Self::Walls {
                region,
                level,
                walls,
                width,
            } => region.at(x, z) > *level + raise && walls.at(x, z).abs() >= *width,
        }
    }
}

/// A hall (survey 2.6, 2.7, 4.F, 4.G; the floors and roofs by the top measured again): where the
/// plan holds (its level raised by `fall` a block of top under `below`, as less of the low ground
/// holds the hall), the roof's lowest cell at `roof` of the top (give or take its wobble,
/// rounded), at most `cap` and `under` cells under the top; the floor's top cell at `floor` of
/// the top, at most `air` under the roof, give or take its wobble (rounded); none where the roof
/// lies fewer than `least` over the floor. Where `lift` runs over its level the roof lies at its
/// `roof` instead (fae02's halls up to 97); the floor is dirt where `dirt` runs over its level
/// (fae02).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct HallRow {
    plan: PlanRow,
    below: i32,
    fall: f64,
    roof: Line,
    #[serde(default)]
    roof_wobble: Option<Octave>,
    cap: i32,
    under: i32,
    floor: Line,
    floor_wobble: Octave,
    air: i32,
    least: i32,
    #[serde(default)]
    lift: Option<Lift>,
    #[serde(default)]
    dirt: Option<Dirt>,
}

/// Where a hall's roof lies higher.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Lift {
    octave: Octave,
    level: f64,
    roof: i32,
}

/// Where a floor is dirt.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Dirt {
    octave: Octave,
    level: f64,
}

/// A hall of a world.
#[derive(Debug, Clone)]
pub(super) struct Hall {
    row: HallRow,
    plan: Plan,
    roof: Option<Noise>,
    floor: Noise,
    lift: Option<Noise>,
    dirt: Option<Noise>,
}

/// A hall in a column: its void and whether its floor is dirt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct HallAt {
    pub(super) void: Void,
    pub(super) dirt: bool,
}

impl Hall {
    pub(super) fn new(row: HallRow, seed: u64) -> Self {
        Self {
            row,
            plan: Plan::new(row.plan, seed),
            roof: row.roof_wobble.map(|octave| Noise::new(octave, seed, ROOF)),
            floor: Noise::new(row.floor_wobble, seed, FLOOR),
            lift: row.lift.map(|lift| Noise::new(lift.octave, seed, LIFT)),
            dirt: row.dirt.map(|dirt| Noise::new(dirt.octave, seed, DIRT)),
        }
    }

    /// The hall under the block column `(x, z)`, its surface at `top`, if it runs there.
    pub(super) fn at(&self, x: i32, z: i32, top: i32) -> Option<HallAt> {
        let row = &self.row;
        let raise = row.fall * f64::from((row.below - top).max(0));
        if !self.plan.holds(x, z, raise) {
            return None;
        }
        let wobble = self.roof.map_or(0.0, |roof| roof.at(x, z));
        // Whole numbers near the column's top: the conversions are exact.
        let lifted = (self.lift.zip(row.lift))
            .filter(|(noise, lift)| noise.at(x, z) > lift.level)
            .map(|(_, lift)| lift.roof);
        let roof = lifted
            .unwrap_or_else(|| (row.roof.at(top) + wobble).round() as i32)
            .min(row.cap)
            .min(top - row.under);
        let floor =
            (row.floor.at(top).min(f64::from(roof - row.air)) + self.floor.at(x, z)).round() as i32;
        let dirt =
            (self.dirt.zip(row.dirt)).is_some_and(|(noise, dirt)| noise.at(x, z) > dirt.level);
        (roof - floor >= row.least).then_some(HallAt {
            void: Void {
                low: floor + 1,
                high: roof - 1,
            },
            dirt,
        })
    }
}

/// Cuts into the surface where a stamp field runs over `level` (survey 4.F.3, 4.G.3): fae01's
/// scoops, `depth · (b − level) / (1 − level)` blocks deep; fae02's gorges, down to `floor`.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CutsRow {
    stamps: StampsRow,
    level: f32,
    #[serde(default)]
    depth: Option<f64>,
    #[serde(default)]
    floor: Option<i32>,
}

/// A path's cuts of a world.
#[derive(Debug, Clone)]
pub(super) struct Cuts {
    row: CutsRow,
    stamps: Stamps,
}

impl Cuts {
    pub(super) fn new(row: CutsRow, seed: u64, salt: u64) -> Result<Self, String> {
        if row.depth.is_some() == row.floor.is_some() {
            return Err("a cut is a depth or a floor, one of them".to_owned());
        }
        Ok(Self {
            row,
            stamps: Stamps::new(row.stamps, seed, salt),
        })
    }

    /// Its stamp field at the block column `(x, z)`.
    pub(super) fn field(&self, x: i32, z: i32) -> f32 {
        self.stamps.at(x, z)
    }

    /// How many blocks the cut takes off a column whose surface is at `top` and field `b`, at full
    /// strength; 0 where none runs.
    pub(super) fn depth(&self, b: f32, top: i32) -> f64 {
        let level = self.row.level;
        if b <= level {
            return 0.0;
        }
        match (self.row.depth, self.row.floor) {
            (Some(depth), _) => (depth * f64::from((b - level) / (1.0 - level))).round(),
            (None, Some(floor)) => f64::from((top - floor).max(0)),
            (None, None) => 0.0,
        }
    }
}
