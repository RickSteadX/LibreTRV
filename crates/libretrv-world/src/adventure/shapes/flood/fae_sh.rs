//! The Magical Atoll's shallows, its zone's odd-odd hexes (`flood_fae_shallow_01`;
//! notes/water/plan.md D8, notes/water/gen-flood-fae-shallow.md section 14): a lagoon at 98 and 99
//! under grassed fae hills.
//!
//! - **Field.** A seeded simplex at the row's `land.wave` (ours: about 150 to 200 blocks across)
//!   mapped onto the capture's interior tops, never under 98 ([`Land`]). No deep floor: the
//!   world's floor field is the deep grounds'.
//! - **Caves** rare, under tops of 116 or more, never under water ([`Caves`]).
//! - **Caps** as the main ground's ([`Caps`]), the grass line at 120. No fishing pools (the
//!   path's rate 0 in data/tuning.yaml `land_pools`).

use std::sync::Arc;

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use super::super::{Build, ComposeAt, Layers, SettleAt, Settled, Shape, ShapeRow};
use super::Pieces;
use super::highlands::{Caps, CapsRow};
use super::undead::{BAND, CaveRow, Caves, Land, LandRow, compose};

/// The row's `params` block.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    land: LandRow,
    caves: CaveRow,
    caps: CapsRow,
    #[serde(rename = "src")]
    _src: String,
}

/// The shape of its row (`shape: fae_sh`).
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    Ok(Arc::new(Shallows::new(build)?))
}

/// The shallows.
#[derive(Debug)]
struct Shallows {
    row: &'static ShapeRow,
    pieces: Pieces,
    land: Land,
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
            caves: Caves::new(params.caves, seed)?,
            caps: Caps::new(params.caps, &pieces, build)?,
            pieces,
        })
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
        compose(at, self.row, &self.caps, Some(&self.caves))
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
