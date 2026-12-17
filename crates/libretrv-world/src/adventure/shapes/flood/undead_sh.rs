//! The Haunted Isles' shallows, its zone's odd-odd hexes (`flood_undead_shallow_01`;
//! notes/water/plan.md D8, notes/water/gen-flood-undead-shallow.md section 15): low domed land on
//! a bed one or two cells under the sea.
//!
//! - **Field.** A seeded simplex at the row's `land.wave` (OBSERVED: about 150 to 200 blocks
//!   across) mapped onto the capture's tops ([`Land`]), over a bed of 99 or 98 by a patch noise
//!   ([`Bed`]; OBSERVED 60 % at 99, the patches about 16 blocks). No deep floor: the world's floor
//!   field is the deep grounds'.
//! - **Caves** as the main ground's ([`Caves`]), on more of the land and sealed under the sea.
//! - **Caps** as the main ground's ([`Caps`]), the grass line at 118.5.

use std::sync::Arc;

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use super::super::toolbox::noise::{Sampler, simplex_sampler};
use super::super::toolbox::quantiles::Quantiles;
use super::super::{Build, ComposeAt, Layers, SettleAt, Settled, Shape, ShapeRow};
use super::Pieces;
use super::highlands::{Caps, CapsRow};
use super::undead::{BAND, CaveRow, Caves, Land, LandRow, offset};

/// The salt of the bed's noise's offset (ours).
const BED: u64 = 0xF1_0D31;

/// The row's `params` block.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    land: LandRow,
    bed: BedRow,
    caves: CaveRow,
    caps: CapsRow,
    #[serde(rename = "src")]
    _src: String,
}

/// The bed: `high` on `share` of the columns by a noise at `wave`, else `high - 1`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct BedRow {
    high: f64,
    share: f64,
    wave: f32,
    #[serde(rename = "src")]
    _src: String,
}

/// The bed of a world ([`BedRow`]).
#[derive(Debug)]
struct Bed {
    row: BedRow,
    noise: Sampler,
    rank: Quantiles,
}

impl Bed {
    fn new(row: BedRow, seed: u64) -> Result<Self, String> {
        let noise = simplex_sampler(1, row.wave, -1.0, 1.0).offset(offset(seed, BED));
        let rank = Quantiles::new(&noise, vec![(0.0, 0.0), (1.0, 1.0)])?;
        Ok(Self { row, noise, rank })
    }

    /// The bed's top at the block column `(x, z)`.
    fn height(&self, x: i32, z: i32) -> f64 {
        // Block coordinates of a world are well within an f32's whole numbers.
        let rank = self.rank.height(self.noise.eval2(x as f32, z as f32));
        if rank < self.row.share {
            self.row.high
        } else {
            self.row.high - 1.0
        }
    }
}

/// The shape of its row (`shape: undead_sh`).
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    Ok(Arc::new(Shallows::new(build)?))
}

/// The shallows.
#[derive(Debug)]
struct Shallows {
    row: &'static ShapeRow,
    pieces: Pieces,
    land: Land,
    bed: Bed,
    caves: Caves,
    caps: Caps,
}

impl Shallows {
    fn new(build: &Build) -> Result<Self, String> {
        let pieces = Pieces::of(build)?;
        let params: Params = build.row.params()?;
        let seed = build.seeds.key;
        Ok(Self {
            row: build.row,
            land: Land::new(params.land, seed)?,
            bed: Bed::new(params.bed, seed)?,
            caves: Caves::new(params.caves, seed)?,
            caps: Caps::new(params.caps, &pieces, build)?,
            pieces,
        })
    }
}

impl Shape for Shallows {
    /// The land's field over the bed.
    fn field(&self, x: i32, z: i32, _: f64) -> f64 {
        self.land.height(x, z).max(self.bed.height(x, z))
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
        super::undead::compose(at, self.row, &self.caps, Some(&self.caves))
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
