//! A block column's distances to its borders (design wg2 3.11, 3.14): straight, to the bisectors
//! between its nearest site and the others of its map column's sites; warped, to the outline the
//! client tests positions against (`ZoneLayout::warped_cell_at`: every edge cut every 20 blocks
//! and each point moved up to 10 blocks), which is where the zone's cells switch. A settle fades
//! its changes to 0 at the warped zone border, so no feature is cut into a wall there.

use std::sync::Arc;

use crate::adventure::{AdventureGround, Sites};
use crate::zones::Hex;

/// How far from the straight border the warped distances are worked out, in blocks: past it they
/// are infinite. The warp moves a border up to 10 blocks, and a giantlands cut still shows a
/// block at 25 (design wg2 3.14).
pub(crate) const WARPED_WITHIN: f64 = 35.0;

/// A block column's border distances, in blocks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Borders {
    /// To the straight border of its nearest site's cell.
    pub(crate) hex: f64,
    /// To the straight border with another zone's cell, infinite where no site near is one.
    pub(crate) zone: f64,
    /// To its warped hex cell's outline, infinite where [`Borders::hex`] is [`WARPED_WITHIN`] or
    /// more.
    pub(crate) warped_hex: f64,
    /// To the warped border between its zone and another, infinite where [`Borders::zone`] is
    /// [`WARPED_WITHIN`] or more.
    pub(crate) warped_zone: f64,
}

/// A hex cell's warped outline as segments, each with the hex across it.
#[derive(Debug)]
pub(crate) struct Pieces {
    segments: Vec<([f64; 2], [f64; 2], Option<Hex>)>,
}

impl Pieces {
    /// The outline of `hex`'s cell in `ground`'s layout.
    fn of(ground: &AdventureGround, hex: Hex) -> Self {
        let edges = ground.layout.warped_edges(hex);
        let points: Vec<([f64; 2], Option<Hex>)> = (edges.iter())
            .flat_map(|(points, across)| {
                (points.iter()).map(move |p| ([f64::from(p[0]), f64::from(p[1])], *across))
            })
            .collect();
        let segments = (0..points.len())
            .map(|at| {
                let (a, across) = points[at];
                (a, points[(at + 1) % points.len()].0, across)
            })
            .collect();
        Self { segments }
    }

    /// The distance from `p` to its segments whose hex across `counts`.
    fn distance(&self, p: [f64; 2], counts: impl Fn(Hex) -> bool) -> f64 {
        (self.segments.iter())
            .filter(|(_, _, across)| across.is_some_and(&counts))
            .map(|&(a, b, _)| to_segment(p, a, b))
            .fold(f64::INFINITY, f64::min)
    }

    /// The hexes across it.
    fn across(&self) -> impl Iterator<Item = Hex> + '_ {
        self.segments.iter().filter_map(|&(_, _, across)| across)
    }
}

/// The distance from `p` to the segment from `a` to `b`.
fn to_segment(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
    let length = dx * dx + dz * dz;
    let t = if length > 0.0 {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dz) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (ex, ez) = (a[0] + t * dx - p[0], a[1] + t * dz - p[1]);
    (ex * ex + ez * ez).sqrt()
}

/// The warped outline of `hex`'s cell, kept by `ground` for the next reads.
fn pieces(ground: &AdventureGround, hex: Hex) -> Arc<Pieces> {
    if let Some(found) = ground.outlines.get(&hex) {
        return found;
    }
    let made = Arc::new(Pieces::of(ground, hex));
    ground.outlines.put(hex, Arc::clone(&made));
    made
}

/// The border distances of the block column `(x, z)`, `sites` its map column's.
pub(crate) fn of(ground: &AdventureGround, sites: &Sites, x: i32, z: i32) -> Borders {
    let p = [f64::from(x) + 0.5, f64::from(z) + 0.5];
    let squared = |a: [f64; 2]| (a[0] - p[0]) * (a[0] - p[0]) + (a[1] - p[1]) * (a[1] - p[1]);
    let nearest = (0..sites.len())
        .min_by(|&a, &b| squared(sites[a].at).total_cmp(&squared(sites[b].at)))
        .unwrap_or_default();
    let (own, mine) = (sites[nearest].at, sites[nearest].zone);
    let (mut hex, mut zone) = (f64::INFINITY, f64::INFINITY);
    for (at, site) in sites.iter().enumerate() {
        if at == nearest {
            continue;
        }
        let apart = squared(site.at) - squared(own);
        let (dx, dz) = (site.at[0] - own[0], site.at[1] - own[1]);
        let to_bisector = apart / (2.0 * (dx * dx + dz * dz).sqrt());
        hex = hex.min(to_bisector);
        if site.zone != mine {
            zone = zone.min(to_bisector);
        }
    }
    let mut borders = Borders {
        hex,
        zone,
        warped_hex: f64::INFINITY,
        warped_zone: f64::INFINITY,
    };
    if hex >= WARPED_WITHIN && zone >= WARPED_WITHIN {
        return borders;
    }
    // The cell the client gives the column, as `AdventureGround::zone_at` takes it.
    let cell = ground.layout.warped_cell_at(x as f32 + 0.5, z as f32 + 0.5);
    let own_zone = ground.zone_of(cell);
    let outline = pieces(ground, cell);
    if hex < WARPED_WITHIN {
        borders.warped_hex = outline.distance(p, |_| true);
    }
    if zone < WARPED_WITHIN {
        let other = |across: Hex| ground.zone_of(across) != own_zone;
        let mut nearest = outline.distance(p, other);
        // The zone runs on into the cells of its own across the outline: their borders with
        // other zones near a shared corner may lie nearer.
        let mut kin: Vec<Hex> = outline.across().filter(|&h| !other(h)).collect();
        kin.sort_unstable();
        kin.dedup();
        for hex in kin {
            nearest = nearest.min(pieces(ground, hex).distance(p, other));
        }
        borders.warped_zone = nearest;
    }
    borders
}
