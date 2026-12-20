//! The ground behind the hub's plaza by the season its plaza shows:
//! data/hub_ground.yaml's rows, its header the rules.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, LazyLock};

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use crate::adventure::decorations::{self, Decoration, Decorations};
use crate::adventure::lots::{LOT_BASE, LOT_DEPTH, threshold};
use crate::adventure::underground::unit;
use crate::columns::{COLUMN_EDGE, FNV_START, fnv};
use crate::worldgen::{MATERIAL_BITS, mix, smoothstep, value_noise};

/// data/hub_ground.yaml.
const HUB_GROUND_YAML: &str = include_str!("../../../data/hub_ground.yaml");

/// The row taken when no other's surface is the plaza's.
const DEFAULT_ROW: &str = "default";

/// The grid decorations are drawn on, in blocks, and how far into a square from its edges their
/// spots lie (the adventure ground's, [`crate::adventure::DECOR_GRID`]).
pub(crate) const GROWTH_GRID: i32 = crate::adventure::DECOR_GRID;
const GROWTH_MARGIN: i32 = crate::adventure::DECOR_MARGIN;

/// How far a decoration's base may reach below its origin's ground before it hangs, besides a
/// block: its roots' depth, up to this (the adventure ground's).
const ROOTS_SLACK: i32 = 4;

/// The spots a decoration tries in its grid square before it stands nowhere: with the
/// fitted weights of data/hub_ground.yaml, the big ones stand as often on the hub's slopes as the
/// capture holds them.
const SPOT_TRIES: u64 = 12;

/// The relief (the file's header).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Relief {
    pub amplitude: f64,
    pub wavelength: f64,
    pub octaves: u32,
    pub persistence: f64,
    #[serde(default)]
    pub rise: i32,
    pub ramp: i32,
}

/// What lies between the surface and the deep cell (the file's header).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SoilRule {
    /// The plaza edge's layers by depth.
    #[default]
    Edge,
    /// The exe's soil tree.
    Tree,
}

/// Decorations (the file's header).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrowthRow {
    pub density: f64,
    pub weights: BTreeMap<String, u32>,
}

/// Empty cornerstone lots (the file's header).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LotRow {
    pub share: f64,
    pub reach: i32,
}

/// The tint fields' noise (the file's header).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TintRow {
    pub wavelength: f64,
    pub spread: f64,
    pub ramp: f64,
}

/// A row of data/hub_ground.yaml.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HubGround {
    /// Its key in the file.
    #[serde(skip)]
    pub name: String,
    /// The plaza edge's ground cell it is taken for: kind and material value.
    #[serde(default)]
    pub surface: Option<[u32; 2]>,
    pub relief: Relief,
    #[serde(default)]
    pub soil: SoilRule,
    #[serde(default)]
    pub growth: Option<GrowthRow>,
    #[serde(default)]
    pub lots: Option<LotRow>,
    #[serde(default)]
    pub tint: Option<TintRow>,
}

impl HubGround {
    /// The rows of data/hub_ground.yaml, by name; panics on a row out of its bounds.
    pub fn rows() -> &'static BTreeMap<String, Self> {
        static ROWS: LazyLock<BTreeMap<String, HubGround>> = LazyLock::new(|| {
            let mut rows: BTreeMap<String, HubGround> = serde_norway::from_str(HUB_GROUND_YAML)
                .unwrap_or_else(|error| panic!("hub_ground.yaml: {error}"));
            for (name, row) in &mut rows {
                row.name.clone_from(name);
                if let Err(why) = row.check() {
                    panic!("hub_ground.yaml {name}: {why}");
                }
            }
            assert!(
                rows.contains_key(DEFAULT_ROW),
                "hub_ground.yaml: no default row"
            );
            rows
        });
        &ROWS
    }

    /// The row of a plaza whose edge's ground cell is `surface`: the first by name whose surface
    /// it is, else the default.
    pub fn of(surface: Cell) -> &'static Self {
        let rows = Self::rows();
        let at = [u32::from(surface.kind), surface.data & MATERIAL_BITS];
        (rows.values())
            .find(|row| row.surface == Some(at))
            .unwrap_or_else(|| &rows[DEFAULT_ROW])
    }

    pub fn default_row() -> &'static Self {
        &Self::rows()[DEFAULT_ROW]
    }

    /// The row `name`, the default for a name the file lacks.
    pub fn named(name: &str) -> &'static Self {
        Self::rows().get(name).unwrap_or_else(Self::default_row)
    }

    /// Its surface as a ground cell, which [`HubGround::of`] takes for it.
    pub fn surface_cell(&self) -> Option<Cell> {
        let [kind, data] = self.surface?;
        Some(Cell {
            kind: u16::try_from(kind).ok()?,
            data,
            light: crate::columns::SOLID_LIGHT,
        })
    }

    /// Its values within their bounds, or why not.
    fn check(&self) -> Result<(), String> {
        let r = &self.relief;
        let ok = r.amplitude >= 0.0
            && r.wavelength >= 1.0
            && (1..=8).contains(&r.octaves)
            && r.persistence > 0.0
            && r.persistence <= 1.0
            && (-64..=64).contains(&r.rise)
            && r.ramp >= 1;
        if !ok {
            return Err("relief out of bounds".into());
        }
        if let Some(growth) = &self.growth
            && (!(0.0..=1_000.0).contains(&growth.density)
                || growth.weights.values().any(|&w| w == 0))
        {
            return Err("growth out of bounds".into());
        }
        if let Some(lots) = &self.lots
            && (!(0.0..=0.2).contains(&lots.share) || !(1..=64).contains(&lots.reach))
        {
            return Err("lots out of bounds".into());
        }
        if let Some(tint) = &self.tint
            && (tint.wavelength < 1.0 || !(0.0..=1.0).contains(&tint.spread) || tint.ramp < 1.0)
        {
            return Err("tint out of bounds".into());
        }
        Ok(())
    }

    /// FNV-1a of its name and values, in the generator's profile.
    pub fn digest(&self) -> u64 {
        let mut digest = FNV_START;
        // The Debug form names every value, floats in their shortest exact form.
        fnv(&mut digest, format!("{self:?}").as_bytes());
        digest
    }
}

/// An empty cornerstone lot of the generated ground: the top of its base and its plot's facing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HubLot {
    pub(crate) top: i32,
    pub(crate) facing: u8,
}

impl HubLot {
    /// The cell of its base at `y`, if it holds one there.
    pub(crate) fn base(self, y: i32) -> Option<Cell> {
        (y <= self.top && y > self.top - LOT_DEPTH).then_some(LOT_BASE)
    }
}

/// The facings in the order a tie of the ground outside goes (the adventure lots').
const FACINGS: [u8; 4] = [1, 3, 0, 2];

/// Where a lot's ground just outside is read, along each side: its quarters and middle.
const SAMPLES: [i32; 3] = [4, 8, 11];

/// The lots of `row` around the plaza `plaza` (map column origins) of ground `height`, by origin.
/// A map column within the row's reach of the plaza and outside it is one by a draw of `seed`
/// under the row's share's threshold. Of two that share an edge, the lower alone is one
/// ([`threshold`]). Its base's top is the median of the ground just outside it, at most a block
/// over its lowest side. The top less the median is 0 at 33 of the hub's 74 lots, and -1 to -7 at
/// the rest. Less the lowest side's, it is 0 or 1 at 55. Its plot faces that side.
pub(crate) fn lots(
    row: &HubGround,
    seed: u64,
    plaza: &BTreeSet<[i32; 2]>,
    height: impl Fn(i32, i32) -> i32,
) -> BTreeMap<[i32; 2], HubLot> {
    let Some(rule) = &row.lots else {
        return BTreeMap::new();
    };
    let edge = COLUMN_EDGE;
    let limit = threshold(rule.share);
    let mut near = BTreeSet::new();
    for &[x, z] in plaza {
        for dx in -rule.reach..=rule.reach {
            for dz in -rule.reach..=rule.reach {
                let origin = [x + dx * edge, z + dz * edge];
                if !plaza.contains(&origin) {
                    near.insert(origin);
                }
            }
        }
    }
    let draw = |[x, z]: [i32; 2]| {
        unit(mix(
            seed ^ mix(0x4B5F_1075 ^ mix((x as u64) ^ mix(z as u64)))
        ))
    };
    let drawn: HashMap<[i32; 2], f64> = (near.iter())
        .map(|&origin| (origin, draw(origin)))
        .filter(|&(_, d)| d < limit)
        .collect();
    let beside = |[x, z]: [i32; 2]| [[x - edge, z], [x + edge, z], [x, z - edge], [x, z + edge]];
    let median = |mut values: Vec<i32>| {
        values.sort_unstable();
        values[values.len() / 2]
    };
    let (out, end) = (-1, edge);
    let mut lots = BTreeMap::new();
    for (&origin, &d) in &drawn {
        if !beside(origin)
            .iter()
            .all(|n| drawn.get(n).is_none_or(|&o| o > d))
        {
            continue;
        }
        let [x, z] = origin;
        let sides = FACINGS.map(|facing| {
            SAMPLES.map(|i| match facing {
                0 => height(x + i, z + out),
                1 => height(x + out, z + i),
                2 => height(x + i, z + end),
                _ => height(x + end, z + i),
            })
        });
        let lows = sides.map(|side| median(side.to_vec()));
        let Some((side, &low)) = lows.iter().enumerate().min_by_key(|&(_, &y)| y) else {
            continue;
        };
        let top = median(sides.concat()).min(low + 1);
        lots.insert(
            origin,
            HubLot {
                top,
                facing: FACINGS[side],
            },
        );
    }
    lots
}

/// The decorations a row grows, with the install's blueprints (the file's header).
#[derive(Debug)]
pub(crate) struct HubGrowth {
    kinds: Vec<(Arc<Decoration>, u32)>,
    total: u64,
    density: f64,
    /// The farthest a placed decoration's cells reach from its origin, sideways.
    pub(crate) reach: i32,
}

impl HubGrowth {
    /// `row`'s growth of the blueprints of `decorations` it names; `None` without one.
    pub(crate) fn new(row: &HubGround, decorations: &Decorations) -> Option<Self> {
        let growth = row.growth.as_ref()?;
        let kinds: Vec<(Arc<Decoration>, u32)> = (growth.weights.iter())
            .filter_map(|(name, &weight)| Some((Arc::clone(decorations.get(name)?), weight)))
            .collect();
        let total = kinds.iter().map(|&(_, w)| u64::from(w)).sum();
        let reach = kinds.iter().map(|(d, _)| d.reach()).max().unwrap_or(0);
        (total > 0 && growth.density > 0.0).then_some(Self {
            kinds,
            total,
            density: growth.density,
            reach,
        })
    }

    /// The blueprints it found, of those its row names.
    pub(crate) fn found(&self) -> usize {
        self.kinds.len()
    }

    /// The decorations standing from the grid square `(gx, gz)`. Its candidates are as many as
    /// its mean rounded up. Each draws whether it stands at the mean's share, a blueprint by
    /// weight and its turns. Then it draws up to [`SPOT_TRIES`] spots and takes the first it may
    /// stand on. `stand` gives its origin's `y` where it may, and none stands within
    /// [`GROWTH_MARGIN`] of an earlier one.
    pub(crate) fn square(
        &self,
        seed: u64,
        gx: i32,
        gz: i32,
        stand: impl Fn(i32, i32, &Decoration, u8) -> Option<i32>,
    ) -> Vec<HubPlaced> {
        let chance = self.density * f64::from(GROWTH_GRID * GROWTH_GRID) / 10_000.0;
        // A few at most: the conversion is exact.
        let many = chance.ceil().clamp(0.0, 64.0) as u32;
        let square = mix(seed ^ mix(0x4B0B_DEC0 ^ mix((gx as u64) ^ mix(gz as u64))));
        let span = (GROWTH_GRID - 2 * GROWTH_MARGIN) as u64;
        let mut placed: Vec<HubPlaced> = Vec::new();
        for nth in 0..many {
            let draws = mix(square ^ mix(u64::from(nth)));
            let draw = |salt: u64| mix(draws ^ salt);
            if unit(draw(3)) * f64::from(many) >= chance {
                continue;
            }
            let mut pick = draw(4) % self.total;
            let mut chosen = &self.kinds[0].0;
            for (decoration, weight) in &self.kinds {
                if pick < u64::from(*weight) {
                    chosen = decoration;
                    break;
                }
                pick -= u64::from(*weight);
            }
            // Two bits: the conversion is exact.
            let turns = (draw(5) & 3) as u8;
            for spot in 0..SPOT_TRIES {
                // Within the square: the conversions are exact.
                let x = gx * GROWTH_GRID + GROWTH_MARGIN + (draw(16 * spot + 1) % span) as i32;
                let z = gz * GROWTH_GRID + GROWTH_MARGIN + (draw(16 * spot + 2) % span) as i32;
                let near = |held: &HubPlaced| {
                    (held.origin[0] - x).abs().max((held.origin[2] - z).abs()) <= GROWTH_MARGIN
                };
                if placed.iter().any(near) {
                    continue;
                }
                if let Some(y) = stand(x, z, chosen, turns) {
                    placed.push(HubPlaced {
                        origin: [x, y, z],
                        turns,
                        decoration: Arc::clone(chosen),
                    });
                    break;
                }
            }
        }
        placed
    }

    /// The `y` its decoration `chosen` turned `turns` stands its origin at on the block column
    /// `(x, z)` of ground `height`, if it may. It is a block over the ground there, with none of
    /// its base's ground more than a block higher or lower. For one with roots it is its roots'
    /// depth lower. The hub's ice spikes stand on ground within a block or two under their
    /// lowest layer, 69 % of the 243-cell one within one.
    pub(crate) fn origin_y(
        x: i32,
        z: i32,
        chosen: &Decoration,
        turns: u8,
        height: impl Fn(i32, i32) -> i32,
    ) -> Option<i32> {
        let ground = height(x, z);
        let slack = 1 + (-chosen.low()).clamp(0, ROOTS_SLACK);
        let hangs = chosen.base().iter().any(|&(bx, bz)| {
            let (ox, oz) = turned(bx, bz, turns);
            let under = height(x + ox, z + oz);
            under < ground - slack || under > ground + 1
        });
        (!hangs).then_some(ground + 1)
    }
}

/// A decoration placed on the generated ground: its origin's cell, its quarter turns and its
/// blueprint.
#[derive(Debug, Clone)]
pub(crate) struct HubPlaced {
    pub(crate) origin: [i32; 3],
    pub(crate) turns: u8,
    pub(crate) decoration: Arc<Decoration>,
}

/// The offset `(x, z)` turned `turns` quarter turns (the adventure ground's).
pub(crate) fn turned(x: i32, z: i32, turns: u8) -> (i32, i32) {
    match turns & 3 {
        0 => (x, z),
        1 => (-z, x),
        2 => (-x, -z),
        _ => (z, -x),
    }
}

impl HubPlaced {
    /// Its cells in the world's block column `(x, z)`, by `y`, rising, each turned with it.
    pub(crate) fn column(&self, x: i32, z: i32) -> impl Iterator<Item = (i32, Cell)> + '_ {
        let (dx, dz) = (x - self.origin[0], z - self.origin[2]);
        let (lx, lz) = turned(dx, dz, (4 - (self.turns & 3)) & 3);
        let base = self.origin[1];
        (self.decoration.column(lx, lz).iter())
            .map(move |&(dy, cell)| (base + dy, decorations::turned_cell(cell, self.turns)))
    }

    /// The block columns its footprint spans, both corners inclusive.
    pub(crate) fn bounds(&self) -> ([i32; 2], [i32; 2]) {
        footprint(
            [self.origin[0], self.origin[2]],
            &self.decoration,
            self.turns,
        )
    }

    /// Its highest cell's `y`.
    pub(crate) fn top(&self) -> i32 {
        self.origin[1] + self.decoration.top()
    }
}

/// The block columns `decoration` turned `turns` spans with its origin on the block column `at`,
/// both corners inclusive.
pub(crate) fn footprint(at: [i32; 2], decoration: &Decoration, turns: u8) -> ([i32; 2], [i32; 2]) {
    let Some((low, high)) = decoration.bounds() else {
        return (at, at);
    };
    let corners = [
        turned(low[0], low[1], turns),
        turned(low[0], high[1], turns),
        turned(high[0], low[1], turns),
        turned(high[0], high[1], turns),
    ];
    let xs = corners.map(|(x, _)| x + at[0]);
    let zs = corners.map(|(_, z)| z + at[1]);
    let (min, max) = (
        |v: [i32; 4]| v.into_iter().min().unwrap_or(0),
        |v: [i32; 4]| v.into_iter().max().unwrap_or(0),
    );
    ([min(xs), min(zs)], [max(xs), max(zs)])
}

/// The tint fields' noise of a row ([`TintRow`]), for [`crate::worldgen::TintField`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TintNoise {
    seed: u64,
    wavelength: f64,
    spread: f64,
    /// The squared ramp, in corners.
    ramp2: f64,
}

impl TintNoise {
    /// `row`'s, of `seed`.
    pub(crate) fn new(row: &TintRow, seed: u64) -> Self {
        Self {
            seed: mix(seed ^ 0x7147_0000),
            wavelength: row.wavelength,
            spread: row.spread,
            ramp2: row.ramp * row.ramp,
        }
    }

    /// The two values at the corner `(x, y, z)`: the first's noise of its height alone, the
    /// second's between lattice heights two apart.
    pub(crate) fn at(&self, x: i64, y: usize, z: i64) -> [f64; 2] {
        // Corners of a world within +/-2^40: exact in an f64.
        let (fx, fz) = (x as f64, z as f64);
        // Heights 0 to 16: the conversions are exact.
        let layer = |field: u32, at: usize| {
            value_noise(self.seed, field * 64 + at as u32, fx, fz, self.wavelength)
        };
        let first = layer(0, y);
        let (low, odd) = (y - y % 2, y % 2 == 1);
        let second = if odd {
            (layer(1, low) + layer(1, low + 2)) / 2.0
        } else {
            layer(1, low)
        };
        [first, second].map(|n| (0.5 + self.spread * n).clamp(0.0, 1.0))
    }

    /// How much of the noise a corner `d2` (squared corners) from the plaza's nearest takes.
    pub(crate) fn share(&self, d2: f64) -> f64 {
        smoothstep(d2 / self.ramp2)
    }
}
