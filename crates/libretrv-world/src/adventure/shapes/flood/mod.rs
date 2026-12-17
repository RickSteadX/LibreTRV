//! The Drowned World's shapes (data/adventure2/drowned.yaml `ground`; notes/water/plan.md D1b,
//! D4b): one module a ground, each D1b's placeholder until its study lands (D7 to D9b), every path
//! a sea floor at its row's `floor` under the water to the file's sea level. A row names its
//! ground's module as its `shape` once that module builds its own.
//!
//! Shared by every ground (the file's `shared`): the sea level, the sea filling every natural
//! column under it ([`Sea`]), the linear blend at every border ([`super::Blend::Linear`]), the
//! bedrock's top ([`super::toolbox::bedrock`]), and the pieces a ground's module calls
//! ([`Pieces`]): the border band, the world's floor and the caps' noisy lines.

mod dragonlair;
mod fae;
mod fae_sh;
mod highlands;
mod highlands_sh;
mod isles;
mod ocean;
mod regret;
#[cfg(test)]
mod tests;
mod undead;
mod undead_sh;

use std::sync::Arc;

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use super::toolbox::band::{Band, BandRow};
use super::toolbox::caps::{Cuts, CutsRow};
use super::toolbox::floor::{Floor, FloorRow};
use super::toolbox::sea::Sea;
use super::toolbox::soil;
use super::{Build, ComposeAt, Layers, SettleAt, Settled, Shape, ShapeRow};
use crate::columns::{FNV_START, fnv};

/// Its version in the profile id: a change of this module's code bumps it. The data's own
/// digest joins it ([`version`]).
const VERSION: u32 = 2;

/// The file's `shared` block, less the foundation's `blend` and `bedrock` ([`super::data`]).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Shared {
    sea_level: i32,
    band: BandRow,
    floor: FloorRow,
    cuts: CutsRow,
    #[serde(rename = "src")]
    _src: String,
}

/// What every flood ground shares (notes/water/plan.md D4d), built for one ground's row: the sea,
/// the border band, the world's floor field and cap, and the caps' noisy lines, all of one seed
/// across the world's grounds.
#[derive(Debug, Clone)]
pub(super) struct Pieces {
    pub(super) sea: Sea,
    pub(super) band: Band,
    pub(super) floor: Floor,
    pub(super) cuts: Cuts,
}

impl Pieces {
    /// The pieces of the row `build`.
    pub(super) fn of(build: &Build) -> Result<Self, String> {
        let shared = build
            .shared
            .cloned()
            .ok_or("the flood ground has no shared block")?;
        let shared: Shared =
            serde_norway::from_value(shared).map_err(|error| format!("shared: {error}"))?;
        let seed = build.seeds.family;
        Ok(Self {
            sea: Sea::water(shared.sea_level),
            band: Band::new(&shared.band, seed)?,
            floor: Floor::new(&shared.floor, seed, build.floor_capped)?,
            cuts: Cuts::new(&shared.cuts, seed)?,
        })
    }
}

/// A placeholder row's `params` block.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    floor: i32,
    #[serde(rename = "src")]
    _src: String,
}

/// The shape its row `build.row` names: a ground's module, or the placeholder.
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    match build.row.shape.as_str() {
        "placeholder" => placeholder(build),
        "ocean" => ocean::build(build),
        "highlands" => highlands::build(build),
        "highlands_sh" => highlands_sh::build(build),
        "undead" => undead::build(build),
        "undead_sh" => undead_sh::build(build),
        "fae" => fae::build(build),
        "fae_sh" => fae_sh::build(build),
        "isles" => isles::build(build),
        "dragonlair" => dragonlair::build(build),
        "regret" => regret::build(build),
        other => Err(format!("{}: no flood shape named {other}", build.key)),
    }
}

/// D1b's placeholder of the row `build.row`.
fn placeholder(build: &Build) -> Result<Arc<dyn Shape>, String> {
    Ok(Arc::new(Placeholder::new(build)?))
}

/// The version of a flood shape: the module's and the data's, so that a change to
/// data/adventure2/drowned.yaml makes the Drowned World's ground anew and no other world's.
fn version() -> u32 {
    let mut digest = FNV_START;
    fnv(
        &mut digest,
        crate::worlds::adventure2::DROWNED_YAML.as_bytes(),
    );
    // The digest's low bits, mixed with the code's version.
    VERSION ^ (digest as u32)
}

/// The placeholder: a flat floor of its biome's cells under the sea.
#[derive(Debug)]
struct Placeholder {
    row: &'static ShapeRow,
    floor: i32,
    sea: Sea,
    surface: Cell,
    soil: Cell,
    stone: Cell,
}

impl Placeholder {
    fn new(build: &Build) -> Result<Self, String> {
        let pieces = Pieces::of(build)?;
        let params: Params = build.row.params()?;
        let ground = &build.biome.ground;
        Ok(Self {
            row: build.row,
            floor: params.floor,
            sea: pieces.sea,
            surface: ground.surface,
            soil: ground.soil,
            stone: ground.stone,
        })
    }
}

impl Shape for Placeholder {
    fn field(&self, _: i32, _: i32, _: f64) -> f64 {
        f64::from(self.floor)
    }

    /// The floor, the sea over it to the sea level.
    fn settle(&self, at: &SettleAt<'_>) -> Settled {
        let mut settled = Settled::plain(at.blended);
        settled.liquid = self.sea.over(settled.height);
        settled
    }

    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        let depth = soil::depth(self.row.soil, at.x, at.z).unwrap_or(1);
        Layers::plain(self.surface, self.soil, depth.max(1), self.stone)
    }

    fn reach(&self) -> f64 {
        self.row.reach()
    }

    fn base(&self) -> f64 {
        f64::from(self.floor)
    }

    fn version(&self) -> u32 {
        version()
    }

    /// The sea level's water is the shape's own ([`Sea`]), not the adventure seas'.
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
