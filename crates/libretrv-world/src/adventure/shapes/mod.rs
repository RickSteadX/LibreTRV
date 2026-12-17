//! Per-biome ground shapes (the wg2 redo, docs/worldgen.md section 6): each zone's ground comes
//! from a [`Shape`], built from its row of `data/shapes/<family>.yaml` ([`data`]); a zone no
//! family holds (the sea, the Radiant Ruins' land) takes the legacy shape of its data/biomes.yaml
//! `ground` row ([`legacy::Legacy`]).
//!
//! A block column runs: zone (warped) -> blend of the sites' [`Shape::field`]s ->
//! plateau -> [`Shape::settle`] (height, liquid, `extra`, stored in the column's `Natural`) ->
//! floors ([`Pad`]) -> [`Shape::compose`] ([`Layers`]) -> the profile. Whatever plans (dungeons,
//! lots, shrines, [`Shape::spawn_floor`]) reads only the stored `Natural`, through
//! [`Shape::plan_height`] and [`Shape::upper`], never the profile, so planning cannot recurse
//! through the floors it plans.
//!
//! Determinism (as the rest of the ground): integer draws through `mix`, `f64` operations each
//! exactly rounded or [`toolbox::detmath`], no libm transcendental, no hash-map order in any output.

use std::any::Any;
use std::cell::{OnceCell, RefCell};
use std::fmt;
use std::sync::Arc;

use libretrv_content::kiwi::Cell;

use super::{
    AIR_CELL, AdventureGround, CAVE_AIR, Heights, MAX_GROUND, MIN_GROUND, Natural, Plant, PointMap,
    Sites, water,
};
use crate::columns::{FNV_START, column_origin, fnv};
use crate::worldgen::{mix, smoothstep};
use crate::worlds::{Biome, BiomeGen, ZoneRecipe};

pub(crate) mod data;
pub(crate) mod legacy;
pub(crate) mod toolbox;

#[cfg(test)]
mod harness;
#[cfg(test)]
pub(super) mod tests;

mod candy;
mod dino;
mod dragon;
mod fae;
mod flood;
mod frontier;
mod giantlands;
mod highlands;
mod isles;
mod neon;
mod peaceful;
mod shadow;
mod spires;
mod tundra;
mod undead;

pub(crate) use data::ShapeRow;
pub(crate) use legacy::Legacy;

/// How far its neighbours' fields reach into a new shape's side of a border, in blocks, where its
/// row sets no `blend` (design wg2 2.3: the official interior level comes back 16 to 24 blocks in).
pub(crate) const DEFAULT_REACH: f64 = 24.0;

/// How near a border a column's reach mixes with its neighbours' rows', in blocks (ours): past
/// it the column takes its own row's ([`Blend::weights`]).
pub(crate) const MIXED_REACH: f64 = 4.0;

/// How many times a neighbour's weight falls by `e` over the column's reach ([`Blend::weights`]):
/// its scale is a fifth of the reach (ours; the official coasts' logistic has a scale of about 5).
const FALL: f64 = 5.0;

/// `exp(-FALL)`: the weight at the reach, taken off so it ends at 0 there.
const FALL_END: f64 = 0.006_737_946_999_085_467;

/// A shape family: one module under `shapes/`, one file `data/shapes/<name>.yaml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Family {
    Giantlands,
    Highlands,
    Peaceful,
    Undead,
    Fae,
    Frontier,
    Tundra,
    Candy,
    Dragon,
    Dino,
    Isles,
    Spires,
    Neon,
    /// The Shores of the Everdark's, whose rows are data/adventure2/everdark.yaml's `ground`.
    Shadow,
    /// The Drowned World's, whose rows are data/adventure2/drowned.yaml's `ground`.
    Flood,
}

impl Family {
    pub(crate) const ALL: [Self; 15] = [
        Self::Giantlands,
        Self::Highlands,
        Self::Peaceful,
        Self::Undead,
        Self::Fae,
        Self::Frontier,
        Self::Tundra,
        Self::Candy,
        Self::Dragon,
        Self::Dino,
        Self::Isles,
        Self::Spires,
        Self::Neon,
        Self::Shadow,
        Self::Flood,
    ];

    /// Its data file's and module's name.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Giantlands => "giantlands",
            Self::Highlands => "highlands",
            Self::Peaceful => "peaceful",
            Self::Undead => "undead",
            Self::Fae => "fae",
            Self::Frontier => "frontier",
            Self::Tundra => "tundra",
            Self::Candy => "candy",
            Self::Dragon => "dragon",
            Self::Dino => "dino",
            Self::Isles => "isles",
            Self::Spires => "spires",
            Self::Neon => "neon",
            Self::Shadow => "shadow",
            Self::Flood => "flood",
        }
    }

    /// The family of a biome's zones; none for the sea, Radiant Ruins land and the Sky Realm,
    /// which keep their own grounds.
    pub(crate) fn of(biome: Biome) -> Option<Self> {
        Some(match biome {
            Biome::Highlands => Self::Highlands,
            Biome::Peaceful => Self::Peaceful,
            Biome::Undead => Self::Undead,
            Biome::Fae => Self::Fae,
            Biome::Frontier => Self::Frontier,
            Biome::Tundra => Self::Tundra,
            Biome::Candy => Self::Candy,
            Biome::Dragon => Self::Dragon,
            Biome::Dino => Self::Dino,
            Biome::Giantlands => Self::Giantlands,
            Biome::Isles => Self::Isles,
            Biome::Spires => Self::Spires,
            Biome::NeonCity => Self::Neon,
            Biome::ShadowStart | Biome::Shadow | Biome::ShadowSea | Biome::ShadowLava => {
                Self::Shadow
            }
            Biome::FloodOcean
            | Biome::FloodHighlands
            | Biome::FloodUndead
            | Biome::FloodFae
            | Biome::FloodIsles
            | Biome::FloodDragonlair
            | Biome::FloodRegret => Self::Flood,
            Biome::Sea
            | Biome::Radiant
            | Biome::RadiantIslands
            | Biome::RadiantBigIsland
            | Biome::IslandsHighlandsBig
            | Biome::IslandsHighlands
            | Biome::IslandsLakes
            | Biome::IslandsUndeadBig
            | Biome::IslandsUndead
            | Biome::IslandsUndeadSmall
            | Biome::Empty => return None,
        })
    }

    /// The shape its row `build.row` names, built by its module.
    fn build(self, build: &Build) -> Result<Arc<dyn Shape>, String> {
        match self {
            Self::Giantlands => giantlands::build(build),
            Self::Highlands => highlands::build(build),
            Self::Peaceful => peaceful::build(build),
            Self::Undead => undead::build(build),
            Self::Fae => fae::build(build),
            Self::Frontier => frontier::build(build),
            Self::Tundra => tundra::build(build),
            Self::Candy => candy::build(build),
            Self::Dragon => dragon::build(build),
            Self::Dino => dino::build(build),
            Self::Isles => isles::build(build),
            Self::Spires => spires::build(build),
            Self::Neon => neon::build(build),
            Self::Shadow => shadow::build(build),
            Self::Flood => flood::build(build),
        }
    }
}

/// The seeds a shape's noises take (design wg2 3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Seeds {
    /// The ground's own seed (the world's, mixed).
    pub(crate) world: u64,
    /// The zone's row's, as the legacy fields take it: `mix(world ^ FNV(row name))`.
    pub(crate) zone: u64,
    /// The shape row's key's, `mix(world ^ FNV(key))`, so two paths of one family differ.
    pub(crate) key: u64,
    /// The family's, `mix(world ^ FNV(file name))`, for the fields its paths share.
    pub(crate) family: u64,
}

/// What a family's module builds a shape from.
pub(crate) struct Build {
    /// The row's key: a biome path's last part or the family's biome name.
    pub(crate) key: &'static str,
    pub(crate) row: &'static ShapeRow,
    /// The family file's `shared:` block, if it has one.
    pub(crate) shared: Option<&'static serde_norway::Value>,
    /// The zone's data/biomes.yaml row: its cells, plants and look.
    pub(crate) biome: &'static BiomeGen,
    pub(crate) seeds: Seeds,
    /// Whether its world caps a flood floor ([`toolbox::floor`]): drawn from its seed, or set by
    /// a test.
    pub(crate) floor_capped: bool,
}

/// The level of a column a floor, a seat or a plant stands on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Level {
    /// The ground under the column's height.
    Base,
    /// The highest `level` run over it ([`Add::level`]): a slab, a canopy.
    Upper,
}

/// A column's floor from the dungeons, lots and shrines near it (design wg2 3.3 step 7).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Pad {
    /// The level the floors stand on.
    pub(crate) level: Level,
    /// The height the floors ease the column to: its Base height for a Base pad (as before the
    /// shapes), the top a shape flattens its upper run to for an Upper pad.
    pub(crate) y: i32,
    /// How strongly the floors pull, 0 (the column's own ground) to 1 (on a floor).
    pub(crate) ease: f64,
    /// The column's Base height: `y` for a Base pad; under an Upper pad its own height, or the
    /// floors' on its lower ground where one reaches it too.
    pub(crate) floor: i32,
}

impl Pad {
    /// The column's own ground at `y`, no floor near.
    pub(crate) fn none(y: i32) -> Self {
        Self {
            level: Level::Base,
            y,
            ease: 0.0,
            floor: y,
        }
    }
}

/// The levels of a block column: its Base height, the top of its upper run, if it has one, and
/// the floor of its lower level under its ground, if its shape gives it one ([`Shape::lower`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Levels {
    pub(crate) base: i32,
    pub(crate) upper: Option<i32>,
    pub(crate) lower: Option<i32>,
}

/// The kind of a column's liquid top: three bits in the packed `Natural`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum LiquidKind {
    #[default]
    Water,
    Lava,
    Plasma,
    Chocolate,
    /// The Sea of Regret's (notes/water/plan.md D9b): still 68 alone, no flowing kind and no row
    /// of data/liquids.yaml's `liquids`, so no flow moves it or enters it.
    Painwater,
}

impl LiquidKind {
    pub(crate) const ALL: [Self; 5] = [
        Self::Water,
        Self::Lava,
        Self::Plasma,
        Self::Chocolate,
        Self::Painwater,
    ];

    /// Its still kind (FACT, data/liquids.yaml's rows; painwater its `contact` row's).
    pub(crate) fn still(self) -> u16 {
        match self {
            Self::Water => super::WATER_KIND,
            Self::Lava => 67,
            Self::Plasma => 70,
            Self::Chocolate => 80,
            Self::Painwater => 68,
        }
    }

    /// Its cell `depth` blocks under its top: the sea's water ([`water`]); painwater value 0 on
    /// top and 16 under it, light 0 at every depth (OBSERVED, notes/water/gen-endoftheworld.md
    /// section 3.1); the other kinds' still cell, value and light 0 (ours until their units
    /// measure them).
    pub(crate) fn cell(self, depth: i32) -> Cell {
        match self {
            Self::Water => water(depth),
            Self::Painwater => Cell {
                kind: self.still(),
                data: if depth > 0 { super::DEEP_WATER } else { 0 },
                light: 0,
            },
            other => Cell {
                kind: other.still(),
                data: 0,
                light: 0,
            },
        }
    }

    /// Its cell `depth` blocks under its top where another liquid lies on it ([`Layers::under`]):
    /// value 16 on top too (INFERRED from [`crate::flow`]'s OBSERVED rule, a still cell under any
    /// liquid takes bit 4).
    pub(crate) fn covered(self, depth: i32) -> Cell {
        let cell = self.cell(depth);
        Cell {
            data: cell.data | super::DEEP_WATER,
            ..cell
        }
    }

    /// Its name, data/liquids.yaml's row's.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Water => "water",
            Self::Lava => "lava",
            Self::Plasma => "plasma",
            Self::Chocolate => "chocolate",
            Self::Painwater => "painwater",
        }
    }

    pub(crate) fn bits(self) -> u8 {
        match self {
            Self::Water => 0,
            Self::Lava => 1,
            Self::Plasma => 2,
            Self::Chocolate => 3,
            Self::Painwater => 4,
        }
    }

    pub(crate) fn of_bits(bits: u8) -> Self {
        Self::ALL
            .into_iter()
            .find(|kind| kind.bits() == bits & 7)
            .unwrap_or_default()
    }
}

/// A run of another stone under the soil, `from_depth` to `to_depth` blocks under the top, both
/// inclusive: the 3:0 hex-border wedge, a residual band.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct AltStone {
    pub(crate) from_depth: i32,
    pub(crate) to_depth: i32,
    pub(crate) cell: Cell,
}

/// A ground whose stone is strata by absolute `y` (candy's): `cell(height, y)` for every cell under
/// the soil.
pub(crate) struct Strata {
    pub(crate) cell: fn(i32, i32) -> Cell,
}

impl fmt::Debug for Strata {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Strata")
    }
}

impl PartialEq for Strata {
    /// The same rule: the same static.
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

/// What a band holds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum BandKind {
    /// Covered air: [`CAVE_AIR`], light 0.
    Air,
    /// Liquid of `kind` up to `top`, covered air above it within the band.
    Liquid { top: u8, kind: LiquidKind },
    /// A run of another solid cell.
    Solid(Cell),
}

/// A band of absolute `y`, `low` to `high` inclusive, at or under a column's height: a void (lens,
/// hall, cave layer), a flooded hall, a stratum. The foundation cuts every band under the column's
/// floor ([`Layers::clip_bands`]); a void's floor takes cave plants and floor ore at any depth, and
/// nothing digs a liquid band's cells.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Band {
    pub(crate) low: u8,
    pub(crate) high: u8,
    pub(crate) kind: BandKind,
}

impl Band {
    /// Whether it holds `y`.
    pub(crate) fn holds(&self, y: i32) -> bool {
        (i32::from(self.low)..=i32::from(self.high)).contains(&y)
    }

    fn cell(&self, y: i32) -> Option<Cell> {
        if !self.holds(y) {
            return None;
        }
        Some(match self.kind {
            BandKind::Air => CAVE_AIR,
            BandKind::Liquid { top, kind } if y <= i32::from(top) => kind.cell(i32::from(top) - y),
            BandKind::Liquid { .. } => CAVE_AIR,
            BandKind::Solid(cell) => cell,
        })
    }
}

/// A solid run above a column's height, `low` to `high` inclusive: `top` its highest cell, `body`
/// the rest, air at `low + k` where bit `k` of `holes` is set. A `level` run is walked on: a
/// slab, a canopy, the ground of the column's upper level. A run of model cells (`models`, the
/// Everdark's spikes) carries the empty block entity on each of its cells, which the client draws
/// a model cell from (FACT, the chunk reader `FUN_14094f170`; [`super::PLANT_BODY`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Add {
    pub(crate) low: u8,
    pub(crate) high: u8,
    pub(crate) top: Cell,
    pub(crate) body: Cell,
    pub(crate) holes: u16,
    pub(crate) level: bool,
    pub(crate) models: bool,
}

impl Add {
    /// A run of `cell` from `low` to `high`, `None` where it would be empty or leave the column.
    pub(crate) fn of(low: i32, high: i32, cell: Cell, level: bool) -> Option<Self> {
        let (low, high) = (u8::try_from(low).ok()?, u8::try_from(high).ok()?);
        (high >= low).then_some(Self {
            low,
            high,
            top: cell,
            body: cell,
            holes: 0,
            level,
            models: false,
        })
    }

    /// It as a run of model cells, each with its block entity ([`Add`]).
    pub(crate) fn of_models(self) -> Self {
        Self {
            models: true,
            ..self
        }
    }

    /// The cells it holds, from `low` up.
    pub(crate) fn held(&self) -> impl Iterator<Item = i32> + '_ {
        (i32::from(self.low)..=i32::from(self.high)).filter(|&y| self.holds(y))
    }

    /// Whether it holds a block at `y`.
    pub(crate) fn holds(&self, y: i32) -> bool {
        let (low, high) = (i32::from(self.low), i32::from(self.high));
        if y < low || y > high {
            return false;
        }
        let k = y - low;
        k >= 16 || self.holes & (1 << k) == 0
    }

    fn cell(&self, y: i32) -> Option<Cell> {
        self.holds(y).then_some(if y == i32::from(self.high) {
            self.top
        } else {
            self.body
        })
    }
}

/// What a column is made of besides its height (design wg2 3.4): fixed size and `Copy`, so the
/// profile memo keeps it whole. The plain ground's fields come first and [`Layers::seal`] notes
/// what else it holds, so that a column's cells, read for every `y`, touch one cache line where
/// it holds nothing else (most columns).
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
pub(crate) struct Layers {
    pub(crate) surface: Cell,
    pub(crate) soil: Cell,
    pub(crate) stone: Cell,
    /// The first stone's depth under the top.
    pub(crate) soil_depth: i32,
    /// The kind of the column's liquid top.
    pub(crate) liquid: LiquidKind,
    /// Nothing grows on the column's top (a shore's sand).
    pub(crate) plantless: bool,
    /// What it holds besides the plain ground, bits of `HOLDS_*` ([`Layers::seal`]).
    holds: u8,
    /// A cell that takes the surface's place (plasma, mesa rock, a cover's dirt).
    pub(crate) top: Option<Cell>,
    /// Other stones in depth ranges under the soil, the first that holds a depth taking it.
    pub(crate) alt: [Option<AltStone>; 2],
    pub(crate) strata: Option<&'static Strata>,
    /// Bands at or under the height, the first that holds a `y` taking it.
    pub(crate) bands: [Option<Band>; 3],
    /// Runs above the height, the first that holds a `y` taking it.
    pub(crate) adds: [Option<Add>; 4],
    /// The plant on the upper level, at its top + 1; the foundation sets it ([`Shape::plants`]).
    pub(crate) upper_plant: Option<(Cell, &'static Plant)>,
    /// A second liquid under the column's own, from the height up to its top: its top and kind;
    /// the foundation sets it from the `Natural` ([`Shape::under`], [`Shape::spill`]).
    pub(crate) under: Option<(i32, LiquidKind)>,
}

/// [`Layers::seal`]'s bits: runs, bands, another top or stone under the soil, an upper plant, a
/// second liquid.
const HOLDS_ADDS: u8 = 1;
const HOLDS_BANDS: u8 = 2;
const HOLDS_DEEP: u8 = 4;
const HOLDS_UPPER_PLANT: u8 = 8;
const HOLDS_UNDER: u8 = 16;

impl Layers {
    /// Surface over `soil_depth - 1` cells of soil over stone, nothing else.
    pub(crate) fn plain(surface: Cell, soil: Cell, soil_depth: i32, stone: Cell) -> Self {
        Self {
            surface,
            soil,
            stone,
            soil_depth,
            liquid: LiquidKind::Water,
            plantless: false,
            holds: 0,
            top: None,
            alt: [None; 2],
            strata: None,
            bands: [None; 3],
            adds: [None; 4],
            upper_plant: None,
            under: None,
        }
    }

    /// Notes what it holds besides the plain ground, for [`Layers::cell`]: the foundation seals
    /// a column's layers once they are made.
    pub(crate) fn seal(&mut self) {
        let any = |held: bool, bit: u8| if held { bit } else { 0 };
        let deep =
            self.top.is_some() || self.strata.is_some() || self.alt.iter().any(Option::is_some);
        self.holds = any(self.adds.iter().any(Option::is_some), HOLDS_ADDS)
            | any(self.bands.iter().any(Option::is_some), HOLDS_BANDS)
            | any(deep, HOLDS_DEEP)
            | any(self.upper_plant.is_some(), HOLDS_UPPER_PLANT)
            | any(self.under.is_some(), HOLDS_UNDER);
    }

    /// The cell at `y` of a sealed column whose top lies at `height`, its liquid's at `water` and
    /// whose plant is `plant` (design wg2 3.4): above the height its runs, its liquid, its plant,
    /// its upper level's plant, air; at or under it its bands, then its ground. The floor's layers
    /// are the profile's. Every cell of a column made comes here: the plain ground's inline.
    #[inline]
    pub(crate) fn cell(
        &self,
        height: i32,
        water: i32,
        plant: Option<(Cell, &'static Plant)>,
        y: i32,
    ) -> Cell {
        if self.holds != 0 {
            return self.cell_held(height, water, plant, y);
        }
        if y > height {
            if y <= water {
                return self.liquid.cell(water - y);
            }
            return match plant {
                Some((plant, _)) if y == height + 1 => plant,
                _ => AIR_CELL,
            };
        }
        match height - y {
            0 => self.surface,
            depth if depth < self.soil_depth => self.soil,
            _ => self.stone,
        }
    }

    /// [`Layers::cell`] where the column holds more than the plain ground.
    #[inline(never)]
    fn cell_held(
        &self,
        height: i32,
        water: i32,
        plant: Option<(Cell, &'static Plant)>,
        y: i32,
    ) -> Cell {
        if y > height {
            if self.holds & HOLDS_ADDS != 0
                && let Some(cell) = self.add_cell(y)
            {
                return cell;
            }
            if y <= water {
                if self.holds & HOLDS_UNDER != 0
                    && let Some((top, kind)) = self.under
                    && y <= top
                {
                    return kind.covered(top - y);
                }
                return self.liquid.cell(water - y);
            }
            if y == height + 1
                && let Some((plant, _)) = plant
            {
                return plant;
            }
            if self.holds & HOLDS_UPPER_PLANT != 0
                && let Some((plant, _)) = self.upper_plant
                && Some(y - 1) == self.upper_top()
            {
                return plant;
            }
            return AIR_CELL;
        }
        if self.holds & HOLDS_BANDS != 0
            && let Some(cell) = self.band_cell(y)
        {
            return cell;
        }
        if self.holds & HOLDS_DEEP != 0 {
            return self.ground_cell(height, y);
        }
        match height - y {
            0 => self.surface,
            depth if depth < self.soil_depth => self.soil,
            _ => self.stone,
        }
    }

    /// `add` in the first free slot; `false` when all four are taken.
    pub(crate) fn push_add(&mut self, add: Add) -> bool {
        match self.adds.iter_mut().find(|slot| slot.is_none()) {
            Some(slot) => {
                *slot = Some(add);
                true
            }
            None => false,
        }
    }

    /// `band` in the first free slot; `false` when all three are taken.
    pub(crate) fn push_band(&mut self, band: Band) -> bool {
        match self.bands.iter_mut().find(|slot| slot.is_none()) {
            Some(slot) => {
                *slot = Some(band);
                true
            }
            None => false,
        }
    }

    /// The cell of the first run holding `y`.
    pub(crate) fn add_cell(&self, y: i32) -> Option<Cell> {
        self.adds.iter().flatten().find_map(|add| add.cell(y))
    }

    /// Whether a run holds a block at `y`.
    pub(crate) fn in_add(&self, y: i32) -> bool {
        self.adds.iter().flatten().any(|add| add.holds(y))
    }

    /// The cell of the first band holding `y`.
    pub(crate) fn band_cell(&self, y: i32) -> Option<Cell> {
        self.bands.iter().flatten().find_map(|band| band.cell(y))
    }

    /// Its bands once sealed: none at one test where it holds none (most columns), as the caves
    /// and the ore ask for every cell under a column's top.
    #[inline]
    fn sealed_bands(&self) -> impl Iterator<Item = &Band> {
        let bands: &[Option<Band>] = if self.holds & HOLDS_BANDS != 0 {
            &self.bands
        } else {
            &[]
        };
        bands.iter().flatten()
    }

    /// The kind of the first band holding `y`, of a sealed column.
    #[inline]
    fn band_kind(&self, y: i32) -> Option<BandKind> {
        self.sealed_bands()
            .find(|band| band.holds(y))
            .map(|band| band.kind)
    }

    /// Whether `y` lies in a void band's covered air, of a sealed column.
    #[inline]
    pub(crate) fn band_air(&self, y: i32) -> bool {
        self.band_kind(y) == Some(BandKind::Air)
    }

    /// Whether `y` lies in a liquid band, its liquid or the covered air over it, of a sealed
    /// column: no cave, ore or plant takes those cells.
    #[inline]
    pub(crate) fn in_liquid_band(&self, y: i32) -> bool {
        matches!(self.band_kind(y), Some(BandKind::Liquid { .. }))
    }

    /// Its void bands, of a sealed column.
    #[inline]
    pub(crate) fn air_bands(&self) -> impl Iterator<Item = &Band> {
        self.sealed_bands()
            .filter(|band| band.kind == BandKind::Air)
    }

    /// Its bands cut under a roof at `roof`, each band's highest `y` at most that and a band left
    /// empty dropped; all dropped where the column is `cleared` (design wg2 3.4): a floor that
    /// lowers the column after its shape settled it then opens no void under the floor, nor
    /// under a dungeon's pieces or a lot.
    pub(crate) fn clip_bands(&mut self, roof: i32, cleared: bool) {
        for slot in &mut self.bands {
            let Some(band) = slot else {
                continue;
            };
            if cleared || roof < i32::from(band.low) {
                *slot = None;
            } else if roof < i32::from(band.high) {
                // At least the band's `low` here: it fits.
                band.high = roof as u8;
            }
        }
    }

    /// Whether its top cell is a liquid's, flush with the ground (neon's plasma): no plant grows
    /// on it, no body stands on it.
    pub(crate) fn flush(&self) -> bool {
        self.top
            .is_some_and(|top| crate::block_kinds::liquid(top.kind))
    }

    /// The ground's cell `height - y` blocks under a top at `height`, bands aside.
    pub(crate) fn ground_cell(&self, height: i32, y: i32) -> Cell {
        let depth = height - y;
        if depth == 0 {
            return self.top.unwrap_or(self.surface);
        }
        if depth < self.soil_depth {
            return self.soil;
        }
        let alt = self.alt.iter().flatten();
        if let Some(alt) = alt
            .clone()
            .find(|alt| (alt.from_depth..=alt.to_depth).contains(&depth))
        {
            return alt.cell;
        }
        match self.strata {
            Some(strata) => (strata.cell)(height, y),
            None => self.stone,
        }
    }

    /// The top of the highest `level` run: the upper level's ground (design wg2 3.6).
    pub(crate) fn upper_top(&self) -> Option<i32> {
        (self.adds.iter().flatten())
            .filter(|add| add.level)
            .map(|add| i32::from(add.high))
            .max()
    }

    /// The `level` runs: each upper ground's lowest and highest `y`.
    pub(crate) fn levels(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        (self.adds.iter().flatten())
            .filter(|add| add.level)
            .map(|add| (i32::from(add.low), i32::from(add.high)))
    }

    /// Takes away its `level` runs that meet `low..=high`, and its upper level's plant with the
    /// highest of them: a decoration standing on the floor clears them in its block columns
    /// ([`crate::adventure`]). Whether it took one.
    pub(crate) fn clear_levels(&mut self, low: i32, high: i32) -> bool {
        let top = self.upper_top();
        let mut cleared = false;
        for slot in &mut self.adds {
            if let Some(add) = slot
                && add.level
                && i32::from(add.low) <= high
                && i32::from(add.high) >= low
            {
                *slot = None;
                cleared = true;
            }
        }
        if self.upper_top() != top {
            self.upper_plant = None;
        }
        cleared
    }

    /// The highest `y` any run reaches.
    pub(crate) fn highest_add(&self) -> Option<i32> {
        (self.adds.iter().flatten())
            .map(|add| i32::from(add.high))
            .max()
    }
}

/// A zone's liquid that reaches out of it under its neighbours' liquids (the Sea of Regret's
/// painwater, notes/water/plan.md D9b): in another zone's column within `reach` blocks of the
/// zone's warped outline, it fills from the ground up to `top` under that column's own liquid,
/// where the ground lies under `top` and the own liquid's top over it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Spill {
    pub(crate) top: i32,
    pub(crate) kind: LiquidKind,
    pub(crate) reach: f64,
}

impl Spill {
    /// The second liquid it gives a column of height `height` whose own liquid is `own`, if it
    /// reaches the column.
    pub(crate) fn under(
        self,
        height: i32,
        own: Option<(i32, LiquidKind)>,
    ) -> Option<(i32, LiquidKind)> {
        let over = own.is_some_and(|(top, _)| top > self.top);
        (over && height < self.top).then_some((self.top, self.kind))
    }
}

/// What [`Shape::settle`] gives a column: its height, its liquid top and its shape's own bits,
/// kept in its `Natural`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Settled {
    pub(crate) height: i32,
    /// Its liquid's top and kind: liquid over the height up to the top; a top at the height with
    /// a liquid [`Layers::top`] is a flush one (neon's plasma).
    pub(crate) liquid: Option<(i32, LiquidKind)>,
    pub(crate) extra: u32,
}

impl Settled {
    /// The blended height rounded, no liquid, no bits.
    pub(crate) fn plain(blended: f64) -> Self {
        Self {
            // Within the column's height after the foundation's clamp: the conversion is exact.
            height: blended.round() as i32,
            liquid: None,
            extra: 0,
        }
    }
}

/// The settled cells of a map column whose liquids flowed at generation (design wg2 3.10): neon's
/// spills, dragon02's springs. The column puts them in its air over the ground, under the
/// decorations, the surface ore and the wild plants.
#[derive(Debug, Default)]
pub(crate) struct Overlay {
    /// Cells by world `x`, `y`, `z`, sorted.
    pub(crate) cells: Vec<([i32; 3], Cell)>,
}

impl Overlay {
    /// Its cell at the world's `(x, y, z)`, if it settled one there.
    pub(crate) fn cell(&self, x: i32, y: i32, z: i32) -> Option<Cell> {
        let found = self.cells.binary_search_by(|(at, _)| at.cmp(&[x, y, z]));
        found.ok().map(|index| self.cells[index].1)
    }

    /// The overlays `all` as one, the first's cell where two settled one in the same place.
    pub(crate) fn merged(all: &[Arc<Self>]) -> Self {
        let mut cells: Vec<([i32; 3], Cell)> = (all.iter())
            .flat_map(|overlay| overlay.cells.iter().copied())
            .collect();
        // Stable: of the same place's cells, the first overlay's stays first and is kept.
        cells.sort_by_key(|&(at, _)| at);
        cells.dedup_by_key(|&mut (at, _)| at);
        Self { cells }
    }
}

/// A stamp kept per lattice cell (design wg2 3.9).
pub(crate) type Stamp = Option<Arc<dyn Any + Send + Sync>>;

/// A stamp's key: its lattice's salt and the cell.
pub(crate) type StampKey = (u64, i32, i32);

/// The stamps a reading kept, so that it takes the ground's lock once per lattice cell.
pub(crate) type StampCache = RefCell<PointMap<StampKey, Stamp>>;

/// What a shape may read of the ground besides its own parameters: the zones, the borders, the
/// spawn and the stamps; never a height, a cell, a profile or a floor, so a shape's reads cannot
/// recurse into the column being made.
#[derive(Clone, Copy)]
pub(crate) struct GroundCtx<'a> {
    ground: &'a AdventureGround,
    zone: Option<usize>,
    local: Option<&'a StampCache>,
}

impl<'a> GroundCtx<'a> {
    pub(crate) fn new(ground: &'a AdventureGround, zone: Option<usize>) -> Self {
        Self {
            ground,
            zone,
            local: None,
        }
    }

    /// The zone whose shape asks.
    pub(crate) fn zone(&self) -> Option<usize> {
        self.zone
    }

    /// The ground of the block column `(x, z)` (warped borders, as the client's): its zone's, or
    /// the zone's alternate on a sub-biome hex, as [`Self::zone`] is.
    pub(crate) fn zone_at(&self, x: i32, z: i32) -> Option<usize> {
        self.ground.ground_at(x, z)
    }

    /// The spawn, `x` and `z` in blocks.
    pub(crate) fn spawn(&self) -> [f64; 2] {
        self.ground.spawn
    }

    /// The ground's sea level ([`AdventureGround::sea_level`]).
    pub(crate) fn sea_level(&self) -> i32 {
        self.ground.sea_level()
    }

    /// The block column `(x, z)`'s distances to its borders ([`toolbox::borders`]).
    pub(crate) fn borders(&self, x: i32, z: i32) -> toolbox::borders::Borders {
        let origin = column_origin(x, z);
        let ground = self.ground;
        let sites = ground.naturals.sites(origin, || ground.sites(origin));
        toolbox::borders::of(ground, &sites, x, z)
    }

    /// The stamp of the lattice `salt`'s cell `cell`, `make` deciding it the first time; kept for
    /// the ground's next reads (design wg2 3.9 rule 1). `None` where the cell holds none.
    pub(crate) fn stamp<T: Any + Send + Sync>(
        &self,
        salt: u64,
        cell: [i32; 2],
        make: impl FnOnce() -> Option<T>,
    ) -> Option<Arc<T>> {
        let key = (salt, cell[0], cell[1]);
        let local = self
            .local
            .and_then(|local| local.borrow().get(&key).cloned());
        let stamp = match local.or_else(|| self.ground.stamps.get(&key)) {
            Some(stamp) => stamp,
            None => {
                let made: Stamp = make().map(|value| Arc::new(value) as Arc<dyn Any + Send + Sync>);
                self.ground.stamps.put(key, made.clone());
                made
            }
        };
        if let Some(local) = self.local {
            local.borrow_mut().insert(key, stamp.clone());
        }
        stamp.and_then(|stamp| stamp.downcast::<T>().ok())
    }
}

/// What [`Shape::settle`] reads of a block column.
pub(crate) struct SettleAt<'a> {
    pub(crate) x: i32,
    pub(crate) z: i32,
    /// The blended height, flattened toward the plateau, before rounding.
    pub(crate) blended: f64,
    /// The plateau's weight: 0 on it, 1 past its ramp.
    pub(crate) plateau: f64,
    pub(crate) ctx: GroundCtx<'a>,
    sites: Option<&'a Sites>,
    borders: OnceCell<toolbox::borders::Borders>,
}

impl<'a> SettleAt<'a> {
    pub(crate) fn new(
        ctx: GroundCtx<'a>,
        sites: Option<&'a Sites>,
        [x, z]: [i32; 2],
        blended: f64,
        plateau: f64,
    ) -> Self {
        Self {
            x,
            z,
            blended,
            plateau,
            ctx,
            sites,
            borders: OnceCell::new(),
        }
    }

    /// The column's border distances, worked out once when asked.
    pub(crate) fn borders(&self) -> &toolbox::borders::Borders {
        self.borders.get_or_init(|| match self.sites {
            Some(sites) => toolbox::borders::of(self.ctx.ground, sites, self.x, self.z),
            None => self.ctx.borders(self.x, self.z),
        })
    }

    /// The distance to the column's warped zone outline, infinite far from it (design wg2 3.11):
    /// what a settle's changes fade to 0 toward.
    pub(crate) fn border(&self) -> f64 {
        self.borders().warped_zone
    }
}

/// What [`Shape::compose`] reads of a block column.
pub(crate) struct ComposeAt<'a, 'b> {
    pub(crate) x: i32,
    pub(crate) z: i32,
    pub(crate) natural: Natural,
    /// The padded Base height: the profile's height.
    pub(crate) height: i32,
    /// The Upper pad, where floors stand on the upper level.
    pub(crate) upper: Option<Pad>,
    /// The column's liquid top (`DRY` for none).
    pub(crate) water: i32,
    /// Within a dungeon's clear margin or in a lot: nothing natural grows or digs there.
    pub(crate) cleared: bool,
    pub(crate) heights: &'a mut Heights<'b>,
}

impl ComposeAt<'_, '_> {
    /// What the shape may read of the ground ([`GroundCtx`]), the reading's stamps kept with it.
    pub(crate) fn ctx(&self) -> GroundCtx<'_> {
        GroundCtx {
            ground: self.heights.ground,
            zone: self.natural.zone,
            local: Some(&self.heights.stamps),
        }
    }

    /// The padded Base height of the block column `(x, z)`, a neighbour's as the reading has it.
    pub(crate) fn height_at(&mut self, x: i32, z: i32) -> i32 {
        self.heights.get(x, z)
    }

    /// The ground's sea level ([`AdventureGround::sea_level`]).
    pub(crate) fn sea_level(&self) -> i32 {
        self.heights.ground.sea_level()
    }
}

/// A zone's ground (design wg2 3.2).
pub(crate) trait Shape: Send + Sync + fmt::Debug {
    /// The blend's scalar at `(x, z)`, `inner` how far into the zone (negative outside): cheap,
    /// independent of the column's zone, defined within twice the reach of the zone's cells.
    fn field(&self, x: i32, z: i32, inner: f64) -> f64;

    /// Its field where the open sea pulls its land down ([`Coast`]): [`Shape::field`] with its
    /// land's quantile `kept` times its own; none for a ground that does not fall.
    fn fallen(&self, x: i32, z: i32, kept: f64) -> Option<f64> {
        let _ = (x, z, kept);
        None
    }

    /// For a column whose warped zone is this one: its height, liquid and `extra` from the
    /// blended, plateau-flattened height. Every change fades to 0 toward the warped border
    /// ([`SettleAt::border`]) and the plateau; it never reads a neighbour's `Natural`.
    fn settle(&self, at: &SettleAt<'_>) -> Settled {
        Settled::plain(at.blended)
    }

    /// For a column whose warped zone is this one, `settled` its [`Shape::settle`]: a second
    /// liquid under the settled one, its top and kind, from the height up (the Sea of Regret's
    /// painwater under its neighbours' water); none by default.
    fn under(&self, at: &SettleAt<'_>, settled: &Settled) -> Option<(i32, LiquidKind)> {
        let _ = (at, settled);
        None
    }

    /// Its liquid that lies under its neighbours' own past its border ([`Spill`]); none by
    /// default.
    fn spill(&self) -> Option<Spill> {
        None
    }

    /// The column's layers from its `Natural`, its padded height and its Upper pad.
    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers;

    /// The Base height planners read (dungeons, lots, shrines): a pure function of the `Natural`.
    fn plan_height(&self, natural: &Natural) -> i32 {
        natural.height
    }

    /// The top of the upper level as planners read it, if the column has one.
    fn upper(&self, natural: &Natural) -> Option<i32> {
        let _ = natural;
        None
    }

    /// The floor of a lower level under the column's ground as planners read it, if the column
    /// has one: a void band's floor that bodies stand on as on a level of its own (dragon03's
    /// cavern floor under its crust), not a cave's. Its top cell is the band's lowest `y` - 1.
    fn lower(&self, natural: &Natural) -> Option<i32> {
        let _ = natural;
        None
    }

    /// The level a floor at `floor` over this column stands on.
    fn pad_level(&self, natural: &Natural, floor: i32) -> Level {
        let _ = (natural, floor);
        Level::Base
    }

    /// How far around a footprint its floor eases from [`Shape::plan_height`] instead of the
    /// column's height (design wg2 3.9), in blocks; 0 for none.
    fn keep_out(&self) -> i32 {
        0
    }

    /// How far its neighbours' fields reach into its side of a border, in blocks (design wg2 3.12).
    fn reach(&self) -> f64;

    /// The height the plateau flattens toward when the spawn stands in its zone.
    fn base(&self) -> f64;

    /// Where an arrival stands when the spawn stands in its zone, if not on the plateau's base.
    fn spawn_floor(&self, at: &SettleAt<'_>) -> Option<i32> {
        let _ = at;
        None
    }

    /// Its plants on `level`; `None` takes its biomes.yaml row's, on any level.
    fn plants(&self, level: Level) -> Option<&'static [Plant]> {
        let _ = level;
        None
    }

    /// Whether the box from `low` to `high` is kept clear of lots (a ramp's disc).
    fn reserved(&self, ctx: &GroundCtx<'_>, low: [i32; 2], high: [i32; 2]) -> bool {
        let _ = (ctx, low, high);
        false
    }

    /// The settled liquid cells of the map column at `origin` (design wg2 3.10), of its own zone
    /// or flowed out of it: asked once per map column of every zone near it and kept.
    fn overlay(&self, origin: [i32; 2], ctx: &GroundCtx<'_>) -> Option<Arc<Overlay>> {
        let _ = (origin, ctx);
        None
    }

    /// The highest `y` it puts a cell at.
    fn ceiling(&self) -> i32 {
        MAX_GROUND
    }

    /// The lowest height its settle may give a column: [`MIN_GROUND`] (ours) unless its ground
    /// lies deeper (the Sea of Regret's floor at 4, OBSERVED).
    fn lowest(&self) -> i32 {
        MIN_GROUND
    }

    /// Whether its ground steps by design (flat levels, lattices): the generic smoothness tests
    /// skip it.
    #[cfg(test)]
    fn stepped(&self) -> bool {
        false
    }

    /// The least ground over a band, in blocks: the foundation cuts every band this far under the
    /// column's floor ([`Layers::clip_bands`]).
    fn min_roof(&self) -> i32 {
        2
    }

    /// Its family module's `VERSION`, in the ground's profile id: a change of its code bumps it.
    fn version(&self) -> u32;

    /// Whether water fills its ground to the sea's level, and its neighbours' as far as it reaches.
    fn floods(&self) -> bool;

    /// The sand of its shore, a sea's ground: its field reaches less far into land.
    fn shore(&self) -> Option<Cell>;

    /// The radius of its tunnels in the cave fields' units, 0 for none.
    fn tunnels(&self) -> f64;

    /// Whether its upper level is a canopy over the ground: a harvest layer's top spots stand on
    /// it (OBSERVED, the Primal Preserve's resource plants on its canopy, data/harvest.yaml).
    fn canopy(&self) -> bool {
        false
    }

    /// The legacy shape behind it, which the ground calls without dispatch.
    fn legacy(&self) -> Option<&Legacy> {
        None
    }
}

/// A zone's ground: its shape, the seeds it was given, and what the blend and the profile read of
/// it for every column, read once (its legacy shape's code is then called without dispatch).
#[derive(Debug, Clone)]
pub(crate) struct ZoneShape {
    pub(crate) shape: Arc<dyn Shape>,
    pub(crate) legacy: Option<Legacy>,
    pub(crate) seeds: Seeds,
    pub(crate) floods: bool,
    pub(crate) reach: f64,
    pub(crate) tunnels: f64,
    /// Its liquid under its neighbours' ([`Shape::spill`]).
    pub(crate) spill: Option<Spill>,
    /// How its neighbours weigh in its columns' blend: its family file's ([`Blend`]).
    pub(crate) blend: Blend,
    /// Whether its bedrock reaches `y` 2: its family file's rule
    /// ([`toolbox::bedrock::Bedrock`]).
    pub(crate) bedrock: toolbox::bedrock::Bedrock,
    /// How land falls toward a sea's ground in its columns' blend: its family file's ([`Coast`]).
    pub(crate) coast: Option<Coast>,
    /// Whether its ground is one of its family file's seas ([`Coast`]).
    pub(crate) sea: bool,
    /// The share of its land's quantile its field keeps on a sea's outline, if it falls
    /// ([`Coast`]).
    pub(crate) keep: Option<f64>,
}

impl ZoneShape {
    /// `shape` with `seeds`, its blend the exponential law, its bedrock the hash.
    pub(crate) fn new(shape: Arc<dyn Shape>, seeds: Seeds) -> Self {
        Self {
            legacy: shape.legacy().copied(),
            seeds,
            floods: shape.floods(),
            reach: shape.reach(),
            tunnels: shape.tunnels(),
            spill: shape.spill(),
            blend: Blend::default(),
            bedrock: toolbox::bedrock::Bedrock::default(),
            coast: None,
            sea: false,
            keep: None,
            shape,
        }
    }
}

/// The shape of a zone (design wg2 3.1): its path's row of its family's file, else its family's
/// row, else the legacy shape of `row`, its data/biomes.yaml row; `seeds` its world's and its
/// row's, the shape row's key's and its family's added; `floor_capped` its world's floor cap.
///
/// # Panics
///
/// When its row names a shape its family does not build: the data is the crate's own, and the
/// shapes' tests build every row.
pub(crate) fn shape_of(
    zone: &ZoneRecipe,
    row: &'static BiomeGen,
    seeds: Seeds,
    floor_capped: bool,
) -> ZoneShape {
    let legacy = || ZoneShape::new(Arc::new(Legacy::new(row, seeds)), seeds);
    let Some(family) = Family::of(zone.biome) else {
        return legacy();
    };
    let file = data::file(family);
    let path = zone
        .official
        .and_then(|official| official.path.rsplit('/').next());
    let found = path
        .and_then(|key| file.rows.get_key_value(key))
        .or_else(|| file.rows.get_key_value(zone.biome.name()));
    let Some((key, shape_row)) = found else {
        return legacy();
    };
    let build = Build {
        key: key.as_str(),
        row: shape_row,
        shared: file.shared.as_ref(),
        biome: row,
        seeds: Seeds {
            key: mix(seeds.world ^ salt(key)),
            family: mix(seeds.world ^ salt(family.name())),
            ..seeds
        },
        floor_capped,
    };
    let shape = (family.build(&build))
        .unwrap_or_else(|error| panic!("data/shapes/{}.yaml: {key}: {error}", family.name()));
    let coast = file.coast.as_ref();
    ZoneShape {
        blend: file.blend,
        bedrock: file.bedrock,
        coast: coast.map(|row| Coast { reach: row.reach }),
        sea: coast.is_some_and(|row| row.seas.iter().any(|sea| sea == key)),
        keep: coast.and_then(|row| row.keep.get(key).copied()),
        ..ZoneShape::new(shape, build.seeds)
    }
}

/// How land falls toward the open sea (a family file's `shared.coast`; the Drowned World's): in
/// a column within `reach` blocks of a sea's warped outline, each zone in its blend whose row
/// falls ([`ZoneShape::keep`]) reads its field with its land's quantile cut to its share on the
/// outline, all of it at the reach, in a straight line between ([`Shape::fallen`]); a sea's own
/// columns read the share. A cut quantile keeps the land's own profile (its shelf, beach and
/// rise), so the coast it draws is as gentle as an inland one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Coast {
    pub(crate) reach: f64,
}

impl Coast {
    /// The share of a land's quantile kept `shore` blocks from the nearest sea's outline, `keep`
    /// on it.
    pub(crate) fn kept(self, keep: f64, shore: f64) -> f64 {
        keep + (1.0 - keep) * (shore / self.reach).min(1.0)
    }
}

/// The sea level `family`'s file sets, its `shared:` block's `sea_level` (the Everdark's 90, the
/// Drowned World's 100), none where it sets none: a ground of its zones then has
/// [`crate::adventure::SEA_LEVEL`].
pub(crate) fn sea_level(family: Family) -> Option<i32> {
    let level = data::file(family)
        .shared
        .as_ref()?
        .get("sea_level")?
        .as_i64()?;
    i32::try_from(level).ok()
}

/// FNV-1a of `name`, as the ground salts its rows.
pub(crate) fn salt(name: &str) -> u64 {
    let mut digest = FNV_START;
    fnv(&mut digest, name.as_bytes());
    digest
}

/// The shapes' part of the profile id: the 13 data files and each zone's shape's version.
pub(crate) fn digest(shapes: &[ZoneShape]) -> u64 {
    let mut digest = FNV_START;
    fnv(&mut digest, &data::digest().to_le_bytes());
    for zone in shapes {
        fnv(&mut digest, &zone.shape.version().to_le_bytes());
    }
    digest
}

/// How the zones beside a column weigh in its blend: its family file's `shared.blend`, the
/// exponential law where it sets none (notes/water/plan.md D4b). The kind is per family file, and
/// a world's zones are of one family or of none (the Everdark's all Shadow, the Drowned World's
/// all Flood), so no border mixes kinds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Blend {
    /// A weight falls from 1 on the outline as `exp(-fall d / reach)`, ending at the reach
    /// ([`Blend::weights`]); `end` is `exp(-fall)`. Every family's but the Drowned World's.
    Exponential { fall: f64, end: f64 },
    /// A neighbour's share of a two-zone border falls in a straight line from half on the outline
    /// to none `half` blocks in: `(half - d) / 2 half`, a weight `(half - d) / (half + d)` beside
    /// the column's own 1. The Drowned World's (its file's `shared.blend`).
    Linear { half: f64 },
}

impl Default for Blend {
    /// The exponential law with [`FALL`].
    fn default() -> Self {
        Self::Exponential {
            fall: FALL,
            end: FALL_END,
        }
    }
}

impl Blend {
    /// The exponential law falling `fall` times by `e` over the reach.
    pub(crate) fn exponential(fall: f64) -> Self {
        Self::Exponential {
            fall,
            end: toolbox::detmath::exp(-fall),
        }
    }

    /// The weights of the zones beside a column, its own weighing 1: `others` each one's distance
    /// from the column along the warped outline ([`toolbox::borders::beside`]) and its row's
    /// reach, `own` the column's own row's. The linear law reads no reach.
    pub(crate) fn weights(
        self,
        own: f64,
        others: impl Iterator<Item = (f64, f64)> + Clone,
    ) -> [f64; crate::zones::NEIGHBOURHOOD] {
        match self {
            Self::Exponential { fall, end } => exponential_weights(fall, end, own, others),
            Self::Linear { half } => {
                let mut weights = [0.0; crate::zones::NEIGHBOURHOOD];
                for ((distance, _), weight) in others.zip(&mut weights) {
                    if distance < half {
                        *weight = (half - distance) / (half + distance);
                    }
                }
                weights
            }
        }
    }
}

/// The exponential law's weights (design wg2 3.12, as the owner took wave 2's proposal), its own
/// zone weighing 1: `others` each one's distance from the column along the warped outline
/// ([`toolbox::borders::beside`]) and its row's reach, `own` its own row's. Neighbours reach into a
/// zone as far as its own row says, its reach mixing with theirs only within [`MIXED_REACH`] of a
/// border, so a zone that comes back to its own level soon keeps a tall neighbour out whatever that
/// one's reach. A weight falls from 1 on the outline as `exp(-fall d / reach)`, ending at the reach
/// (`end` is `exp(-fall)`): a border's profile is then a logistic about the outline, steepest on
/// it, as the official ones (OBSERVED, the aw capture: the Lost Isles' side of a coast 62, 59, 55,
/// 49, 45, 42 at 1, 2, 4, 8, 12, 16 blocks, a logistic of scale 4.7; steps of 3 or more between
/// neighbouring columns most common on the outline and fewer every block in). Every weight is a
/// continuous function of the position: the distances are, and on an outline both sides mix their
/// reaches alike.
fn exponential_weights(
    fall: f64,
    end: f64,
    own: f64,
    others: impl Iterator<Item = (f64, f64)> + Clone,
) -> [f64; crate::zones::NEIGHBOURHOOD] {
    let (mut provisional, mut weighed) = (1.0, own);
    for (distance, reach) in others.clone() {
        if distance < MIXED_REACH {
            let p = smoothstep(1.0 - distance / MIXED_REACH);
            provisional += p;
            weighed += p * reach;
        }
    }
    let reach = weighed / provisional;
    let mut weights = [0.0; crate::zones::NEIGHBOURHOOD];
    for ((distance, _), weight) in others.zip(&mut weights) {
        if distance < reach {
            let falling = toolbox::detmath::exp(-fall * distance / reach);
            *weight = ((falling - end) / (1.0 - end)).max(0.0);
        }
    }
    weights
}
