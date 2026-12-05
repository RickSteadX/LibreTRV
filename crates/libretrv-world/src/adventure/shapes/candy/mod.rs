//! The candy family's shapes: Candoria's three paths (design wg2 section 5, survey-candy section
//! 4). Under every candy ground lie the strata ([`strata`], exact): coloured bands by absolute `y`
//! from the ground's height, under the soil tree's dirt and a grass top. Each path has its own
//! ground ([`heights`]):
//! - `steppes`, the Sugar Steppes (candy01, and trvd's own recipes' candy zones): flat terraces
//!   about 10 blocks apart, rare broad peaks, a cave band ([`caves`]);
//! - `canyon`, the Cupcake Canyon (candy02): a flat plain, tilted mesas behind cliffs, sunken
//!   floors, a cave band;
//! - `craters`, the Cocoa Craters (candy03): a flat plain and plateaus, flat-topped cone peaks,
//!   chocolate crater lakes and frosting on the high ground ([`lakes`]).
//!
//! No wedge, no tunnels. A carve or the frosting changes a column after the blend, in settle; the
//! zone blend sees only the uncarved ground.

mod caves;
mod heights;
mod lakes;
mod strata;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use libretrv_content::kiwi::Cell;
use serde::Deserialize;
use serde::de::DeserializeOwned;

use super::data::Soil;
use super::toolbox::soil;
use super::{
    Add, AltStone, Band, BandKind, Build, ComposeAt, Layers, LiquidKind, SettleAt, Settled, Shape,
    ShapeRow,
};
use crate::worldgen::smoothstep;
use caves::Caves;
use heights::{Canyon, Craters, Peaks, Steppes};
use lakes::{Frosting, Lakes};
use strata::Divisor;

/// Its version in the profile id: a change of this module's code bumps it.
pub(crate) const VERSION: u32 = 1;

/// The frosting's colour (OBSERVED, kind 21).
const FROST: u32 = 0xE1_A9DE;

/// A column's `extra`: bit 16 frosted (its height one over its grass), bit 17 an open lake's bed
/// (its uncarved height in bits 0 to 7), bit 18 a roofed lake (the void's top in bits 8 to 15).
const FROSTED: u32 = 1 << 16;
const OPEN: u32 = 1 << 17;
const ROOFED: u32 = 1 << 18;

/// A row's `params` block (data/shapes/candy.yaml), `G` its shape's ground.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params<G> {
    /// The strata's divisor: 2 or 10.
    strata: Divisor,
    ground: G,
    #[serde(default)]
    peaks: Option<Peaks>,
    #[serde(default)]
    caves: Option<Caves>,
    #[serde(default)]
    lakes: Option<Lakes>,
    #[serde(default)]
    frosting: Option<Frosting>,
}

/// The shape its row `build.row` names.
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    let candy = match build.row.shape.as_str() {
        "steppes" => Candy::new(build, Ground::Steppes)?,
        "canyon" => Candy::new(build, Ground::Canyon)?,
        "craters" => Candy::new(build, Ground::Craters)?,
        other => return Err(format!("{}: no candy shape named {other}", build.key)),
    };
    Ok(Arc::new(candy))
}

/// A path's ground before any carve.
#[derive(Debug)]
enum Ground {
    Steppes(Steppes),
    Canyon(Canyon),
    Craters(Craters),
}

impl Ground {
    fn at(&self, seed: u64, x: f64, z: f64) -> f64 {
        match self {
            Self::Steppes(steppes) => steppes.at(seed, x, z),
            Self::Canyon(canyon) => canyon.at(seed, x, z),
            Self::Craters(craters) => craters.at(seed, x, z),
        }
    }

    /// Its plain: where the plateau flattens toward.
    fn base(&self) -> f64 {
        match self {
            Self::Steppes(steppes) => steppes.base,
            Self::Canyon(canyon) => canyon.plain,
            Self::Craters(craters) => craters.base,
        }
    }
}

/// A candy path's ground.
#[derive(Debug)]
struct Candy {
    row: &'static ShapeRow,
    ground: Ground,
    divisor: Divisor,
    peaks: Option<Peaks>,
    caves: Option<Caves>,
    lakes: Option<Lakes>,
    frosting: Option<Frosting>,
    /// The noises' seed: the row's key's, so the three paths differ.
    seed: u64,
    grass: Cell,
    dirt: Cell,
    stone: Cell,
}

impl Candy {
    fn new<G: DeserializeOwned>(build: &Build, ground: fn(G) -> Ground) -> Result<Self, String> {
        let params: Params<G> = build.row.params()?;
        if build.row.soil != Soil::Tree {
            return Err("Candoria's soil is the soil tree's (survey-candy 1.3)".to_owned());
        }
        if let Some(lakes) = &params.lakes {
            // An open lake's ground stands at most the void's top over its bed, one under the
            // chocolate: within the strata's offsets.
            let over = lakes.void + lakes.most - (lakes.surface - 1);
            if !strata::OFFSETS.contains(&over) || lakes.surface < 2 {
                return Err(format!("lakes: a void top {over} over the bed"));
            }
        }
        let cells = &build.biome.ground;
        Ok(Self {
            row: build.row,
            ground: ground(params.ground),
            divisor: params.strata,
            peaks: params.peaks,
            caves: params.caves,
            lakes: params.lakes,
            frosting: params.frosting,
            seed: build.seeds.key,
            grass: cells.surface,
            dirt: cells.soil,
            stone: cells.stone,
        })
    }

    /// Whether a lake lies at `(x, z)`, as far from any border as it may.
    fn in_lake(&self, [x, z]: [f64; 2]) -> bool {
        (self.lakes.as_ref()).is_some_and(|lakes| lakes.field_at(self.seed, x, z) > lakes.level)
    }

    /// The layers of an open lake's bed at `height`, carved down from a ground at `uncarved`:
    /// what that ground held there, its dirt where its soil reaches, else its strata.
    fn bed(&self, mut layers: Layers, height: i32, uncarved: i32, soil: i32) -> Layers {
        let over = uncarved - height;
        let strata = strata::of(self.divisor, over);
        layers.strata = Some(strata);
        if over < soil {
            layers.surface = self.dirt;
            layers.soil_depth = soil - over;
        } else {
            layers.surface = (strata.cell)(height, height);
            layers.soil_depth = 1;
        }
        layers
    }

    /// A bank of dirt up to the chocolate where a column beside a lake lies under it (a floor's
    /// ease, a low neighbour's blend), so no lake runs out of its carve. Most columns stand over
    /// the chocolate and read no neighbour.
    fn bank(&self, at: &mut ComposeAt<'_, '_>, layers: &mut Layers) {
        let Some(lakes) = &self.lakes else {
            return;
        };
        if at.height >= lakes.surface || at.natural.extra & OPEN != 0 {
            return;
        }
        let zone = at.natural.zone;
        let beside = [(1, 0), (-1, 0), (0, 1), (0, -1)]
            .into_iter()
            .any(|(dx, dz)| {
                let near = at.heights.natural(at.x + dx, at.z + dz);
                near.zone == zone && near.extra & (OPEN | ROOFED) != 0
            });
        if beside && let Some(mut add) = Add::of(at.height + 1, lakes.surface, self.dirt, false) {
            add.top = self.grass;
            layers.push_add(add);
            layers.plantless = true;
        }
    }
}

impl Shape for Candy {
    /// The path's ground and its peaks: no carve, no frosting.
    fn field(&self, x: i32, z: i32, _: f64) -> f64 {
        let (fx, fz) = (f64::from(x), f64::from(z));
        let under = self.ground.at(self.seed, fx, fz);
        match &self.peaks {
            // None stands in a lake (survey-candy 4.5.2).
            Some(peaks) => peaks.over(self.seed, x, z, under, |centre| self.in_lake(centre)),
            None => under,
        }
    }

    /// The Cocoa Craters' carve and frosting on the blended ground; the other paths' ground as
    /// blended. A lake shrinks away from other zones and the plateau (design wg2 3.11).
    fn settle(&self, at: &SettleAt<'_>) -> Settled {
        let plain = Settled::plain(at.blended);
        let uncarved = plain.height;
        let mut void = None;
        if let Some(lakes) = &self.lakes {
            let l = lakes.field_at(self.seed, f64::from(at.x), f64::from(at.z));
            if l > lakes.level && at.plateau > 0.0 {
                let fade = at.plateau * smoothstep(at.border() / lakes.fade);
                void = lakes.void_at(l, fade);
            }
        }
        if let (Some(top), Some(lakes)) = (void, &self.lakes)
            && uncarved <= top
        {
            // The bed and the uncarved height within a column, 8 bits: the conversion is exact.
            return Settled {
                height: uncarved.min(lakes.surface - 1),
                liquid: Some((lakes.surface, LiquidKind::Chocolate)),
                extra: OPEN | (uncarved as u32 & 0xFF),
            };
        }
        let mut settled = plain;
        if let Some(top) = void {
            // Within a column, 8 bits: the conversion is exact.
            settled.extra |= ROOFED | ((top as u32 & 0xFF) << 8);
        }
        if (self.frosting).is_some_and(|frosting| frosting.on(self.seed, at.x, at.z, uncarved)) {
            settled.height += 1;
            settled.extra |= FROSTED;
        }
        settled
    }

    /// The strata under the soil tree's dirt and a grass top (frosting over it where frosted);
    /// an open lake's bed as its uncarved ground held it, a roofed lake's chocolate as a band
    /// under its roof; the cave band. A column a floor moved keeps the plain stack at its floor.
    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        // The tree: the build refused any other soil.
        let soil = soil::depth(self.row.soil, at.x, at.z).unwrap_or(4);
        let mut layers = Layers::plain(self.grass, self.dirt, soil, self.stone);
        let own = at.height == at.natural.height;
        let extra = if own { at.natural.extra } else { 0 };
        if extra & OPEN != 0 {
            // Eight bits: the conversion is exact.
            return self.bed(layers, at.height, (extra & 0xFF) as i32, soil);
        }
        let mut ground = at.height;
        if extra & FROSTED != 0 && !at.cleared {
            ground -= 1;
            layers.surface = strata::colour(FROST);
            layers.soil = self.grass;
            layers.soil_depth = 2;
            layers.alt[0] = Some(AltStone {
                from_depth: 2,
                to_depth: soil,
                cell: self.dirt,
            });
        }
        layers.strata = Some(strata::of(self.divisor, ground - at.height));
        if extra & ROOFED != 0
            && let Some(lakes) = &self.lakes
            && let (Ok(low), Ok(high)) = (
                u8::try_from(lakes.surface),
                u8::try_from((extra >> 8) & 0xFF),
            )
        {
            layers.push_band(Band {
                low,
                high,
                kind: BandKind::Liquid {
                    top: low,
                    kind: LiquidKind::Chocolate,
                },
            });
        }
        if let Some(caves) = &self.caves
            && !at.cleared
            && let Some((low, high)) = caves.at(self.seed, at.x, at.z, ground, soil)
            && let (Ok(low), Ok(high)) = (u8::try_from(low), u8::try_from(high))
        {
            layers.push_band(Band {
                low,
                high,
                kind: BandKind::Air,
            });
        }
        self.bank(at, &mut layers);
        layers
    }

    fn reach(&self) -> f64 {
        self.row.reach()
    }

    fn base(&self) -> f64 {
        self.ground.base()
    }

    /// Mesa cliffs, terrace risers and lake banks step by whole walls.
    #[cfg(test)]
    fn stepped(&self) -> bool {
        true
    }

    /// One cell of grass may roof a lake's chocolate (OBSERVED: roofs 1 to 9 thick).
    fn min_roof(&self) -> i32 {
        1
    }

    fn version(&self) -> u32 {
        VERSION
    }

    /// No water of its own: the Craters' chocolate is its lakes' (OBSERVED, survey-candy 1.4).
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
