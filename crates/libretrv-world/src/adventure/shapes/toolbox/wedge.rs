//! The 3:0 hex-border wedge (design wg2 2.2): under the soil, a biome's stone turns to plain stone
//! 3:0 in a V along hex borders, down to `depth[0] − depth[1] · e` blocks under the top, `e` the
//! distance to the straight bisector between the column's site and the other's (OBSERVED, the
//! surveys: 87 to 100 % of columns at `e < 8` on zone borders, about none by `e` 24 to 28). A
//! border between two zones always carries it; a border inside one zone carries it at the row's
//! `same_zone` rate, drawn once per site pair, so a whole border has it or not. A row's `least`
//! lifts the depth to at least that wherever the law reaches (peaceful's `max(12, 30 − 1.3 e)`).
//! Off unless a row asks for it (`wedge:` in its data block).

use libretrv_content::kiwi::Cell;

use crate::adventure::shapes::data::Wedge;
use crate::adventure::shapes::{AltStone, ComposeAt};
use crate::adventure::{Sites, solid};
use crate::columns::column_origin;
use crate::worldgen::mix;

/// Plain stone, the wedge's cell (OBSERVED).
pub(crate) const STONE: Cell = solid(3, 0);

/// A hex border near a block column.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Seam {
    /// The distance from the column's centre to the straight bisector between its nearest site
    /// and the other, in blocks.
    pub(crate) e: f64,
    /// Whether the two sites are of different zones.
    pub(crate) zones: bool,
    /// The site pair's key, the same from either side.
    pub(crate) pair: u64,
}

/// The borders of the block column `(x, z)` with each other site of its map column's `sites`.
pub(crate) fn seams(sites: &Sites, x: i32, z: i32) -> impl Iterator<Item = Seam> + '_ {
    let p = [f64::from(x) + 0.5, f64::from(z) + 0.5];
    let squared = move |a: [f64; 2]| (a[0] - p[0]) * (a[0] - p[0]) + (a[1] - p[1]) * (a[1] - p[1]);
    let nearest = (0..sites.len())
        .min_by(|&a, &b| squared(sites[a].at).total_cmp(&squared(sites[b].at)))
        .unwrap_or_default();
    let own = sites[nearest];
    (sites.iter().enumerate())
        .filter(move |&(at, _)| at != nearest)
        .map(move |(_, site)| {
            let (dx, dz) = (site.at[0] - own.at[0], site.at[1] - own.at[1]);
            Seam {
                e: (squared(site.at) - squared(own.at)) / (2.0 * (dx * dx + dz * dz).sqrt()),
                zones: site.zone != own.zone,
                pair: pair(own.at, site.at),
            }
        })
}

/// The key of the pair of sites at `a` and `b`, in either order.
fn pair(a: [f64; 2], b: [f64; 2]) -> u64 {
    let key = |at: [f64; 2]| mix(at[0].to_bits() ^ mix(at[1].to_bits()));
    let (ka, kb) = (key(a), key(b));
    mix(ka.min(kb) ^ mix(ka.max(kb)))
}

/// How deep `seam`'s wedge reaches under the top by `rule`, its deepest 3:0 cell's depth; `None`
/// where it carries none. `seed` is the same on both sides of a border (the world's).
pub(crate) fn depth(seam: &Seam, rule: &Wedge, seed: u64) -> Option<i32> {
    let law = rule.depth[0] - rule.depth[1] * seam.e;
    if law <= 0.0 {
        return None;
    }
    if !seam.zones {
        let draw = (mix(seed ^ seam.pair) >> 11) as f64 / (1u64 << 53) as f64;
        if draw >= rule.same_zone {
            return None;
        }
    }
    // Within the column: the conversion is exact.
    Some(law.max(rule.least).floor() as i32)
}

/// The wedge of the block column `(x, z)`: the deepest of its seams', from `from_depth` (its
/// first stone's depth under the top) down; `None` where no seam carries one below the soil.
pub(crate) fn wedge(
    sites: &Sites,
    [x, z]: [i32; 2],
    rule: &Wedge,
    seed: u64,
    from_depth: i32,
) -> Option<AltStone> {
    let to_depth = (seams(sites, x, z))
        .filter_map(|seam| depth(&seam, rule, seed))
        .max()?;
    (to_depth >= from_depth).then_some(AltStone {
        from_depth,
        to_depth,
        cell: STONE,
    })
}

/// [`wedge`] of the column `at` composes, its map column's sites as the reading keeps them.
pub(crate) fn of(
    at: &mut ComposeAt<'_, '_>,
    rule: &Wedge,
    seed: u64,
    from_depth: i32,
) -> Option<AltStone> {
    let (x, z) = (at.x, at.z);
    let sites = at.heights.sites(column_origin(x, z));
    wedge(sites, [x, z], rule, seed, from_depth)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adventure::Site;

    /// Sites on a line along x every 100 blocks (as many as a map column has), zone 0 up to x 100
    /// and zone 1 past it, so the borders are the lines x = 50, 150 (zones), 250, ...
    fn row() -> Sites {
        std::array::from_fn(|n| Site {
            zone: Some(usize::from(n >= 2)),
            at: [100.0 * n as f64, 0.0],
        })
    }

    #[test]
    fn the_wedge_deepens_toward_zone_borders_and_same_zone_ones_follow_their_rate() {
        let sites = row();
        let rule = |same_zone| Wedge {
            depth: [41.0, 2.25],
            same_zone,
            least: 0.0,
        };
        let depth_at = |x: i32, same_zone: f64| {
            wedge(&sites, [x, 0], &rule(same_zone), 7, 8).map(|alt| alt.to_depth)
        };
        // The zone border at x 150: 41 at the line, 2.25 less a block out, none past 41 / 2.25.
        assert_eq!(depth_at(149, 0.0), Some(39));
        assert_eq!(depth_at(150, 0.0), Some(39));
        assert_eq!(depth_at(140, 0.0), Some(19));
        assert_eq!(depth_at(130, 0.0), None, "e 19.5, past 41 / 2.25");
        assert_eq!(depth_at(110, 0.0), None);
        // Same-zone borders (x 50, 250): never at rate 0, always at rate 1.
        assert_eq!(depth_at(50, 0.0), None);
        assert_eq!(depth_at(50, 1.0), Some(39));
        assert_eq!(depth_at(250, 1.0), Some(39));
        // At a rate between, a border is drawn whole: both sides of it and all along it agree.
        let mut drawn = 0;
        for seed in 0..64 {
            let sides = [45, 54].map(|x| wedge(&sites, [x, 0], &rule(0.5), seed, 8).is_some());
            assert_eq!(sides[0], sides[1], "seed {seed}");
            drawn += usize::from(sides[0]);
        }
        assert!((16..=48).contains(&drawn), "{drawn} of 64 at rate 0.5");
        // `least` lifts the depth where the law reaches, not past it.
        let peaceful = Wedge {
            depth: [30.0, 1.3],
            same_zone: 0.0,
            least: 12.0,
        };
        let at = |x: i32| wedge(&sites, [x, 0], &peaceful, 7, 8).map(|alt| alt.to_depth);
        assert_eq!(at(150), Some(29));
        assert_eq!(at(130), Some(12));
        assert_eq!(at(125), None);
    }
}
