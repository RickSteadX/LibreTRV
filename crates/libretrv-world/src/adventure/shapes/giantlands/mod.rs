//! The giantlands family's shape: the Sundered Uplands (biome/giantlands_01; design wg2 section
//! 4, survey-giantlands-layers section 4). Two layers that never touch: a rolling stone floor
//! about y 50 to 75 everywhere, and a slab of thin domed plates about y 124 to 134 over 60 blocks
//! of air, open along every hex border; the helical ramps ([`helix`]) are the only links.
//!
//! The column's height is the floor; the plate over it is a `level` run, its thickness `T` kept
//! in the column's `extra` (4 bits), so planners read the upper level from the `Natural` alone.
//! The floor dips under a plate by its thickness (OBSERVED: floor = F0 − T).

mod floor;
mod helix;
mod slab;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use super::{
    Add, Build, ComposeAt, GroundCtx, Layers, Level, Pad, SettleAt, Settled, Shape, ShapeRow,
};
use crate::adventure::{Natural, Plant};
use floor::{Field, Floor, Patch};
use slab::{Cuts, Domes, Plates, Slab};

/// Its version in the profile id: a change of this module's code bumps it.
pub(crate) const VERSION: u32 = 1;

/// The bits of a column's `extra` that hold its plate's thickness.
const THICKNESS: u32 = 0xF;

/// A row's `params` block (data/shapes/giantlands.yaml).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    floor: Field,
    #[serde(default)]
    patches: Vec<Patch>,
    slab: Slab,
    domes: Domes,
    borders: Cuts,
}

/// The shape its row `build.row` names.
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    match build.row.shape.as_str() {
        "giantlands" => Ok(Arc::new(Giantlands::new(build)?)),
        other => Err(format!("{}: no giantlands shape named {other}", build.key)),
    }
}

/// The Sundered Uplands' ground.
#[derive(Debug)]
struct Giantlands {
    row: &'static ShapeRow,
    floor: Floor,
    plates: Plates,
    slab: Slab,
    cuts: Cuts,
    grass: Cell,
    stone: Cell,
}

impl Giantlands {
    fn new(build: &Build) -> Result<Self, String> {
        let params: Params = build.row.params()?;
        let ground = &build.biome.ground;
        let slab = params.slab;
        if slab.most < 1 || slab.most > THICKNESS as i32 || slab.arrival > slab.most {
            return Err(format!("{}: slab thickness out of 1 to 15", build.key));
        }
        // One seed for every zone of the path: two zones of it share the floor and the plates.
        let seed = build.seeds.key;
        Ok(Self {
            row: build.row,
            floor: Floor::new(params.floor, params.patches, ground.stone, seed),
            plates: Plates::new(params.domes, seed),
            slab,
            cuts: params.borders,
            grass: ground.surface,
            stone: ground.stone,
        })
    }

    /// A column's plate thickness, as its `extra` keeps it.
    fn thickness(natural: &Natural) -> i32 {
        // Four bits: the conversion is exact.
        (natural.extra & THICKNESS) as i32
    }

    /// The plate thickness of the column `at`: the domes, cut back along the borders, and
    /// eased into the arrival's plate around the spawn (ours: players arrive on a plate
    /// [`Slab::arrival`] cells thick, its top their floor).
    fn settle_thickness(&self, at: &SettleAt<'_>) -> i32 {
        let domes = self.plates.thickness(at.x, at.z);
        // The cuts only take away: where the domes give no cell, the borders need not be read.
        let cut = if domes < 0.5 && at.plateau >= 1.0 {
            0.0
        } else {
            self.cuts.at(at.borders())
        };
        // Under any thickness, so no infinite cut meets the plateau's weight.
        let left = (domes - cut).max(-f64::from(self.slab.most));
        let arrival = f64::from(self.slab.arrival);
        let thickness = arrival + at.plateau * (left - arrival);
        // Within 0 to `most` after the clamp: the conversion is exact.
        (thickness + 0.5)
            .floor()
            .clamp(0.0, f64::from(self.slab.most)) as i32
    }

    /// The plate of a column of natural thickness `natural`, where floors stand on the upper
    /// level (`pad`): its top the floors' on their footprints, its thickness eased back to the
    /// natural one over their ramps. Its lowest and highest `y`, none where it has no cell.
    fn plate(&self, natural: i32, pad: Option<Pad>) -> Option<(i32, i32)> {
        let Some(pad) = pad.filter(|pad| pad.ease > 0.0) else {
            return (natural > 0).then(|| (self.slab.bottom(natural), self.slab.top(natural)));
        };
        let padded = self.slab.thickness_to(pad.y);
        if pad.ease >= 1.0 {
            return Some((self.slab.bottom(padded).min(pad.y), pad.y));
        }
        let eased = f64::from(natural) + pad.ease * f64::from(padded - natural);
        // Between the two thicknesses: the conversion is exact.
        let thickness = eased.round() as i32;
        (thickness > 0).then(|| (self.slab.bottom(thickness), self.slab.top(thickness)))
    }

    /// The plate's run from `low` to `high`, grass on top where it reaches the plates' mid-plane.
    fn run(&self, low: i32, high: i32) -> Option<Add> {
        let mut add = Add::of(low, high, self.stone, true)?;
        if high >= self.slab.mid {
            add.top = self.grass;
        }
        Some(add)
    }
}

impl Shape for Giantlands {
    /// F0, the floor without its dips: the plates never enter the blend.
    fn field(&self, x: i32, z: i32, _: f64) -> f64 {
        self.floor.field(x, z)
    }

    /// The plate's thickness `T` in `extra` and the floor `T` under the blended F0.
    fn settle(&self, at: &SettleAt<'_>) -> Settled {
        let thickness = self.settle_thickness(at);
        let plain = Settled::plain(at.blended);
        Settled {
            height: plain.height - thickness,
            // Within 0 to 15: the conversion is exact.
            extra: thickness as u32,
            ..plain
        }
    }

    /// The floor's stone and patches; the plate over it as a `level` run, levelled at the
    /// floors standing on it and cut away in a ramp's shaft; the ramp's treads.
    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        let (x, z) = (at.x, at.z);
        let mut layers = self.floor.layers(x, z, at.height);
        let helix = helix::helix_at(&at.ctx(), x, z);
        let shaft = helix.is_some_and(|helix| helix.shaft(x, z));
        let plate = self.plate(Self::thickness(&at.natural), at.upper);
        if let Some((low, high)) = plate.filter(|_| !shaft)
            && let Some(add) = self.run(low, high)
        {
            layers.push_add(add);
        }
        if let Some(helix) = helix {
            let treads = helix.adds(x, z, at.height, self.stone, self.grass);
            for add in treads.into_iter().flatten() {
                layers.push_add(add);
            }
        }
        layers
    }

    fn upper(&self, natural: &Natural) -> Option<i32> {
        let thickness = Self::thickness(natural);
        (thickness > 0).then(|| self.slab.top(thickness))
    }

    /// The upper level for a floor at plate height or over it, the floor's below.
    fn pad_level(&self, _: &Natural, floor: i32) -> Level {
        if floor >= self.slab.bottom(self.slab.most) {
            Level::Upper
        } else {
            Level::Base
        }
    }

    fn reach(&self) -> f64 {
        self.row.reach()
    }

    fn base(&self) -> f64 {
        self.floor.base()
    }

    /// The top of the arrival's plate.
    fn spawn_floor(&self, _: &SettleAt<'_>) -> Option<i32> {
        Some(self.slab.top(self.slab.arrival))
    }

    fn plants(&self, level: Level) -> Option<&'static [Plant]> {
        let plants = self.row.plants.as_ref()?;
        Some(match level {
            Level::Base => &plants.lower,
            Level::Upper => &plants.upper,
        })
    }

    /// Lots keep off the ramps' discs.
    fn reserved(&self, ctx: &GroundCtx<'_>, low: [i32; 2], high: [i32; 2]) -> bool {
        helix::reserved(ctx, low, high)
    }

    fn version(&self) -> u32 {
        VERSION
    }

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
