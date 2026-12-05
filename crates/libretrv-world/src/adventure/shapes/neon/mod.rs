//! The neon family's shape (design wg2 section 5, survey-neoncity section 4): `neon`, Neon City
//! (biome/neoncity01: its Data Spires, Luminopolis and starting zones, which share one ground; and
//! trvd's own recipes' neoncity). Not rolling ground: a city grid stamped on flat ground.
//! - Plots and raised blocks ([`city`]): squares of 40 blocks, each flat at one of ten levels from
//!   61 to 74, and over them, in clusters, 10-block squares standing 1 to 44 blocks higher, solid
//!   ground to their tops. Both lattices' phases are the world's own. The plots are the field the
//!   blend reads; the blocks rise in `settle`, whole, none within about 20 blocks of another
//!   path's zone or on the spawn's plateau, so no tower leaks into a neighbour's blend.
//! - Plasma channels ([`channels`]): a lattice of 3- and 4-wide lines 26.5625 blocks apart, the
//!   same in every world, its edges on or off whole. Still plasma (kind 70) takes the top cell's
//!   place, flush with the ground wherever the column stands, plot, block or border ramp. Where it
//!   meets lower ground the world's liquid flow spills it as its column first goes out
//!   (adventure::overlay): the falls and the triangles of flowing plasma at plot steps.
//! - Grass over the soil tree's dirt over the neon stone, plain stone in the 3:0 hex-border wedge
//!   (the survey's veins, design wg2 2.2). No caves, no water.
//!
//! A floor that moves a channel's column (a lot, a dungeon's ramp) takes its plasma, as the
//! official's dungeons and lots replace channel cells. The install has no neon terrain beyond the
//! palette: every number is fitted to the capture (OBSERVED statistics, not the official node
//! trees).

mod channels;
mod city;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use self::channels::Channels;
use self::city::{Blocks, City, Plots};
use super::data::{Soil, Wedge};
use super::toolbox::{soil, wedge};
use super::{Build, ComposeAt, Layers, LiquidKind, SettleAt, Settled, Shape, ShapeRow};
use crate::adventure::{PLATEAU_RADIUS, PLATEAU_RAMP, SEA_LEVEL};
use crate::columns::column_origin;

/// Its version in the profile id: a change of this module's code bumps it.
pub(crate) const VERSION: u32 = 1;

/// The shape its row `build.row` names.
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    match build.row.shape.as_str() {
        "neon" => Ok(Arc::new(Neon::new(build)?)),
        other => Err(format!("{}: no neon shape named {other}", build.key)),
    }
}

/// A row's `params` block (data/shapes/neon.yaml).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    /// Where the plateau flattens the ground around a spawn in its zone: a plot's level.
    base: f64,
    plots: Plots,
    blocks: Blocks,
    channels: Channels,
}

/// The shape: Neon City's ground.
#[derive(Debug)]
pub(in crate::adventure::shapes) struct Neon {
    row: &'static ShapeRow,
    base: f64,
    city: City,
    channels: Channels,
    /// The blocks' least depth into the city ([`Blocks::inner`]).
    inner: f64,
    /// The row key's seed: zones of the path share it, and with it their city.
    seed: u64,
    grass: Cell,
    dirt: Cell,
    stone: Cell,
    soil: Soil,
    wedge: Option<Wedge>,
    /// The wedge's seed, the same on both sides of a border.
    world: u64,
}

impl Neon {
    fn new(build: &Build) -> Result<Self, String> {
        let params: Params = build.row.params()?;
        if build.row.soil == Soil::Legacy {
            return Err(format!("{}: Neon City takes the soil tree", build.key));
        }
        let ground = &build.biome.ground;
        let inner = params.blocks.inner;
        let city = City::new(params.plots, params.blocks, build.seeds.key)
            .map_err(|error| format!("{}: {error}", build.key))?;
        Ok(Self {
            row: build.row,
            base: params.base,
            city,
            channels: params.channels,
            inner,
            seed: build.seeds.key,
            grass: ground.surface,
            dirt: ground.soil,
            stone: ground.stone,
            soil: build.row.soil,
            wedge: build.row.wedge,
            world: build.seeds.world,
        })
    }

    /// Whether a raised block centred on the block column `centre` stands whole off the spawn's
    /// plateau and its ramp and [`Neon::inner`] into the city: the straight distance from its
    /// centre to its nearest site of another path's zone, less that to its nearest of a zone of
    /// this path, as the column `at`'s map column's sites lie.
    fn clear(&self, at: &SettleAt<'_>, centre: [i32; 2]) -> bool {
        let p = centre.map(|v| f64::from(v) + 0.5);
        let squared = |a: [f64; 2]| (a[0] - p[0]) * (a[0] - p[0]) + (a[1] - p[1]) * (a[1] - p[1]);
        let [sx, sz] = at.ctx.spawn();
        // The block's corners lie within a cell's half-diagonal of its centre, under a cell.
        let plateau = PLATEAU_RADIUS + PLATEAU_RAMP + 10.0;
        if squared([sx, sz]) < plateau * plateau {
            return false;
        }
        let ground = at.ctx.ground;
        let origin = column_origin(at.x, at.z);
        let sites = (at.sites.copied())
            .unwrap_or_else(|| ground.naturals.sites(origin, || ground.sites(origin)));
        let kin =
            |zone: Option<usize>| zone.is_some_and(|z| ground.shapes[z].seeds.key == self.seed);
        let (mut own, mut other) = (f64::INFINITY, f64::INFINITY);
        for site in &sites {
            let d = squared(site.at);
            if kin(site.zone) {
                own = own.min(d);
            } else {
                other = other.min(d);
            }
        }
        other.is_infinite() || other.sqrt() - own.sqrt() >= self.inner
    }
}

impl Shape for Neon {
    /// The plot's level: what the blend reads, the city's and its neighbours'.
    fn field(&self, x: i32, z: i32, _inner: f64) -> f64 {
        f64::from(self.city.plot(x, z))
    }

    /// The column's height, a raised block's top where one stands, and its channel's plasma: a
    /// top at the height, flush (none on the plateau, nor under the sea's level).
    fn settle(&self, at: &SettleAt<'_>) -> Settled {
        let mut settled = Settled::plain(at.blended);
        if let Some(top) = self
            .city
            .raised(at.x, at.z, |centre| self.clear(at, centre))
        {
            settled.height = top;
        }
        let wet = at.plateau >= 1.0 && settled.height > SEA_LEVEL;
        if wet && self.channels.wet(at.x, at.z) {
            settled.liquid = Some((settled.height, LiquidKind::Plasma));
        }
        settled
    }

    /// Grass over the soil tree's dirt over the neon stone, plain stone in the wedge; plasma in
    /// the top cell's place where the column's floor is its own; dirt on top under the sea's water
    /// by a flooding neighbour.
    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        // Soil::Legacy is refused when the shape is built.
        let depth = soil::depth(self.soil, at.x, at.z).unwrap_or(1);
        let surface = if at.height < at.water {
            self.dirt
        } else {
            self.grass
        };
        let mut layers = Layers::plain(surface, self.dirt, depth, self.stone);
        if let Some(rule) = &self.wedge {
            layers.alt[0] = wedge::of(at, rule, self.world, depth);
        }
        let natural = at.natural;
        let plasma = (natural.wet.liquid)
            .is_some_and(|(top, kind)| kind == LiquidKind::Plasma && top == natural.height);
        if plasma && at.water == at.height {
            layers.top = Some(LiquidKind::Plasma.cell(0));
        }
        layers
    }

    fn reach(&self) -> f64 {
        self.row.reach()
    }

    fn base(&self) -> f64 {
        self.base
    }

    fn ceiling(&self) -> i32 {
        self.city.ceiling()
    }

    /// Plots and blocks step by design.
    #[cfg(test)]
    fn stepped(&self) -> bool {
        true
    }

    fn version(&self) -> u32 {
        VERSION
    }

    /// No water of its own (OBSERVED: 0.17 % of its columns).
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
