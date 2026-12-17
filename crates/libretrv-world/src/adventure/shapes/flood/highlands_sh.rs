//! The Leafy Archipelago's shallows, its zone's odd-odd hexes (`flood_highlands_shallow_01`;
//! notes/water/plan.md D7, notes/water/gen-flood-highlands-shallow.md section 14): low land on a
//! shallow bed.
//!
//! - **Field.** One seeded simplex at the row's `wave` (OBSERVED: a wavelength of 100 to 250
//!   blocks) mapped onto the capture's height quantiles ([`Field`]): the bed at 97 to 99 under
//!   1 to 3 cells of water, 99 by the shore where the field rises through it, the beach flat at
//!   100 to 102 and the cap at 150 to 152 are the quantiles' (OBSERVED). No deep floor: the
//!   world's floor field is the deep grounds'.
//! - **Caves.** One lens under tops of 128 or more, floors 117 to 126, roofs at most 135
//!   ([`Void`]).
//! - **Caps** as the main ground's ([`Caps`]), and a dirt top on a share of the slopes (OBSERVED:
//!   dirt tops on 16 to 37 % of the slopes of 2 to 5).

use std::sync::Arc;

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use super::super::toolbox::soil;
use super::super::{Build, ComposeAt, Layers, SettleAt, Settled, Shape, ShapeRow};
use super::Pieces;
use super::highlands::{Cap, Caps, CapsRow, Field, Void, VoidRow};
use crate::adventure::underground::unit;
use crate::worldgen::mix;

/// A band column's bit in its `Natural`'s `extra`.
const BAND: u32 = 1;

/// The salt of the slopes' dirt draw (ours).
const SLOPES: u64 = 0xF1_0D11;

/// The row's `params` block.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    wave: f32,
    heights: Vec<(f64, f64)>,
    void: VoidRow,
    caps: CapsRow,
    slopes: SlopeRow,
    #[serde(rename = "src")]
    _src: String,
}

/// The dirt tops of slopes: `share` of the dry columns whose step to a neighbour is `least` or
/// more.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct SlopeRow {
    least: i32,
    share: f64,
    #[serde(rename = "src")]
    _src: String,
}

/// The shape of its row (`shape: highlands_sh`).
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    Ok(Arc::new(Shallows::new(build)?))
}

/// The shallows.
#[derive(Debug)]
struct Shallows {
    row: &'static ShapeRow,
    pieces: Pieces,
    land: Field,
    void: Void,
    caps: Caps,
    slopes: SlopeRow,
    slope_cap: Cap,
    seed: u64,
}

impl Shallows {
    fn new(build: &Build) -> Result<Self, String> {
        let pieces = Pieces::of(build)?;
        let params: Params = build.row.params()?;
        let seed = build.seeds.key;
        Ok(Self {
            row: build.row,
            land: Field::new(seed, params.wave, params.heights)?,
            void: Void::new(params.void, seed)?,
            caps: Caps::new(params.caps, &pieces, build)?,
            slopes: params.slopes,
            slope_cap: Cap::bare(build.biome.ground.soil),
            seed,
            pieces,
        })
    }

    /// Whether the dry block column `(x, z)` topped `top` takes a dirt top: its steepest step to
    /// a neighbour the slopes' least or more, in their share of such columns.
    fn dirt_top(&self, at: &mut ComposeAt<'_, '_>, top: i32) -> bool {
        let (x, z) = (at.x, at.z);
        let steepest = [(1, 0), (-1, 0), (0, 1), (0, -1)]
            .into_iter()
            .map(|(dx, dz)| (top - at.height_at(x + dx, z + dz)).abs())
            .max()
            .unwrap_or(0);
        // The sign extensions are the hash's own.
        let draw = mix(self.seed ^ mix(SLOPES ^ mix((x as u64) ^ mix(z as u64))));
        steepest >= self.slopes.least && unit(draw) < self.slopes.share
    }
}

impl Shape for Shallows {
    fn field(&self, x: i32, z: i32, _: f64) -> f64 {
        self.land.height(x, z)
    }

    /// The blended height, a wet border band column noted; the sea over it.
    fn settle(&self, at: &SettleAt<'_>) -> Settled {
        let mut settled = Settled::plain(at.blended);
        // Within the column's heights: the conversion is exact.
        let own = self.field(at.x, at.z, 0.0).round() as i32;
        if (self.pieces.band).holds(&at.ctx, at.x, at.z, settled.height, own) {
            settled.extra = BAND;
        }
        settled.liquid = self.pieces.sea.over(settled.height);
        settled
    }

    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        let (x, z, top) = (at.x, at.z, at.height);
        let natural = top == at.natural.height;
        let dry = top >= self.pieces.sea.level;
        let cap = if natural && dry && self.dirt_top(at, top) {
            &self.slope_cap
        } else {
            self.caps.at(x, z, top)
        };
        let depth = soil::depth(self.row.soil, x, z).unwrap_or(1);
        let bare = natural && at.natural.extra & BAND != 0;
        let void = (natural && !at.cleared)
            .then(|| self.void.band(x, z, top))
            .flatten();
        self.caps.layers(at, cap, depth, bare, void)
    }

    fn reach(&self) -> f64 {
        self.row.reach()
    }

    fn base(&self) -> f64 {
        self.land.median()
    }

    fn version(&self) -> u32 {
        super::version()
    }

    /// The sea level's water is the shape's own ([`super::super::toolbox::sea::Sea`]).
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
