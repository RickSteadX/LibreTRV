//! The border band of the flood grounds (notes/water/gap-1-5.md section 3, gap-2-7.md section 5;
//! plan rule R2): a wet column near another hex whose soil's dirt is missing. A land ground lays
//! its sand straight on its stone there, the ocean bare stone down to kind 35. The family file's
//! `shared.band` sets its reach and fade.
//!
//! A column is band when all of these hold:
//!
//! - its natural ground is wet (OBSERVED: 0.0 to 1.9 % of the dry columns band on land, cause
//!   UNKNOWN; none here);
//! - its warped hex X is not its home hex G, the plain hex at its map column's centre ([`home`]):
//!   OBSERVED, 8 of 122,196 home columns band, so a side switches at the 16-block map column
//!   edges where G changes;
//! - it lies within the reach of another hex, thinning past it as `fade` (OBSERVED shares 62 % at
//!   7.5, 42 at 8, 17 at 8.5, 4 at 9, none from 10; here relative to the share at the reach);
//! - X's ground (zone and slot, its generator) is not G's (OBSERVED 89 % of such sides band), or,
//!   on a side of one generator, the column's blended top lies under X's own unblended top
//!   (OBSERVED 71 % band a block under, 7 % level; INFERRED: the dirt is laid against the
//!   column's own surface, and the blend cuts it away where it lowers the column).

use serde::Deserialize;

use super::super::GroundCtx;
use crate::adventure::AdventureGround;
use crate::adventure::underground::unit;
use crate::columns::{COLUMN_EDGE, column_origin};
use crate::worldgen::mix;
use crate::zones::Hex;

/// The salt of a column's draw in the fade (ours).
const FADE_SALT: u64 = 0xBA2D_FADE;

/// A family file's `shared.band`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BandRow {
    /// How far from another hex every column of a banding side bands, in blocks.
    reach: f64,
    /// Past the reach, `[d, share]`: the share of the columns `d` from another hex that band, from
    /// the reach's share down to 0.
    fade: Vec<(f64, f64)>,
    #[serde(rename = "src")]
    _src: String,
}

/// The band's rule in a world.
#[derive(Debug, Clone)]
pub(crate) struct Band {
    reach: f64,
    fade: Vec<(f64, f64)>,
    seed: u64,
}

impl Band {
    /// The band of `row` in the world whose family seed is `seed`.
    ///
    /// # Errors
    ///
    /// When the fade does not start at the reach with a share over 0, its distances rising and
    /// its shares not, down to 0.
    pub(crate) fn new(row: &BandRow, seed: u64) -> Result<Self, String> {
        let fade = &row.fade;
        let starts = fade
            .first()
            .is_some_and(|&(d, share)| d == row.reach && share > 0.0);
        let falls = (fade.windows(2)).all(|w| w[0].0 < w[1].0 && w[0].1 >= w[1].1);
        let ends = fade.last().is_some_and(|&(_, share)| share == 0.0);
        if !(starts && falls && ends) {
            return Err("band.fade: from the reach down to a share of 0".to_owned());
        }
        Ok(Self {
            reach: row.reach,
            fade: fade.clone(),
            seed,
        })
    }

    /// The chance a column `d` blocks from another hex bands, where its side bands.
    fn chance(&self, d: f64) -> f64 {
        if d <= self.reach {
            return 1.0;
        }
        let at = self.fade.partition_point(|&(fd, _)| fd < d);
        let Some(&(d1, share1)) = self.fade.get(at) else {
            return 0.0;
        };
        let (d0, share0) = self.fade[at - 1];
        let share = share0 + (share1 - share0) * (d - d0) / (d1 - d0);
        share / self.fade[0].1
    }

    /// Whether the block column `(x, z)` of `ctx`'s ground bands, its blended top `top` and its
    /// own shape's unblended top there `own`.
    pub(crate) fn holds(&self, ctx: &GroundCtx<'_>, x: i32, z: i32, top: i32, own: i32) -> bool {
        if top >= ctx.sea_level() {
            return false;
        }
        let ground = ctx.ground;
        let (hex, home) = (ground.layout.column_hex(x, z), home(ground, x, z));
        if hex == home {
            return false;
        }
        if ground.ground_of(hex) == ground.ground_of(home) && top >= own {
            return false;
        }
        // INFERRED: the outline runs between columns, half a block from the nearest one across.
        let chance = self.chance(ctx.borders(x, z).warped_hex + 0.5);
        let column = mix(FADE_SALT ^ mix((x as u64) ^ mix(z as u64)));
        chance >= 1.0 || unit(mix(self.seed ^ column)) < chance
    }
}

/// The home hex of the block column `(x, z)`: the plain hex, neither jittered nor warped, at its
/// map column's centre (OBSERVED: `hex_round((x0 + 8) / 170, (z0 + 8) / 170)` decides the
/// band's side).
pub(crate) fn home(ground: &AdventureGround, x: i32, z: i32) -> Hex {
    let [x0, z0] = column_origin(x, z);
    let half = COLUMN_EDGE / 2;
    // Within a world's coordinates: the conversions are exact.
    Hex::at(
        (x0 + half) as f32,
        (z0 + half) as f32,
        ground.layout.hex_size(),
    )
}
