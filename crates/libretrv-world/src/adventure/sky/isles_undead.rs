//! The Cursed Skylands' undead islands (notes/sky/plan.md U7, gems G33): the Fractured Land
//! (zone 8) and the Cursed Islands (zones 9 and 10). Their numbers are skylands.yaml's
//! `ground.rows`, their top the world's undead field H (`ground.fields.undead_h`,
//! [`fields::undead`]).
//!
//! - **The Fractured Land** ([`Undead`]; OBSERVED gen-undead §1-§6, its form INFERRED §17): one
//!   thin holed sheet. A mask of two noises, stretched along x, is cut at its uniform rank: void,
//!   then the stone rim S (top H − 2), the terrace G1 (H − 1 over one dirt) and the ground G2 (H
//!   over two dirt). Stone runs down to H − 2 − s, s 1 to 5 by a field of its own. Towards a
//!   border with another zone-8 cell (a zone-8 hex, or the zone's slab) the land's share fades by
//!   the distance (OBSERVED, gap-1-4 §2's tables; the notes' cellularisland reading INFERRED, so
//!   ours is the tables themselves). Other borders clip flat. No caves.
//! - **The Cursed Islands** ([`Small`]; gen-undead_small §3, gap-1-5 §3), two forms, both the
//!   biome. Discs: the world's list of tilted ellipses ([`Discs`]), soil down to a flat plane P,
//!   stone under it, their hill and depth ramped towards another (zone, alternate)'s columns and
//!   pinched at their own hex borders unless their map column is bridged (INFERRED, gap-1-5 §2,
//!   §3.2). Zone 12 renders the same list ([`super::isles_radiant`]). Sheets: a thresholded noise,
//!   their top H, 1 to 5 thick by the distance to their edge, clipped at every border; written
//!   after the discs, a sheet's dirt kept inside a disc's body.
//!
//! The hexes' edges by what lies across them ([`Edges`]) are measured here, kept per hex.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

use libretrv_content::kiwi::Cell;

use super::super::shapes::toolbox::fbm::fbm_at;
use super::super::{OCTAVES, fractal};
use super::fields::{self, Field, fractal_rank};
use super::isles_radiant::{Candidate, Outline, Run, Scatter, Sites, direction, row, stack, unit};
use super::land::{Cells, Land, Shape, Spec, percentile};
use crate::columns::COLUMN_EDGE;
use crate::worldgen::mix;
use crate::zones::Hex;

/// `islands_undead_01`'s model (zone 8).
///
/// # Panics
///
/// When skylands.yaml's field or row does not parse (the worlds' tests).
pub(super) fn undead(spec: Spec<'_>) -> Arc<dyn Shape> {
    Arc::new(Undead::new(spec.ground))
}

/// `islands_undead_small_01`'s model (zones 9 and 10).
///
/// # Panics
///
/// As [`undead`].
pub(super) fn small(spec: Spec<'_>) -> Arc<dyn Shape> {
    Arc::new(Small::new(spec.ground))
}

/// The world's undead field H: the file's `ground.fields.undead_h`.
fn undead_field(ground: &serde_norway::Value) -> Field {
    let value = (ground
        .get("fields")
        .and_then(|fields| fields.get("undead_h")))
    .expect("skylands.yaml ground.fields.undead_h");
    serde_norway::from_value(value.clone()).expect("skylands.yaml ground.fields.undead_h")
}

/// The block columns' corner offset to the nearest foreign column's, on average (ours): a column
/// δ from a border's line lies about δ + 1/2 from the nearest column labelled across it.
const LATTICE: f64 = 0.5;

/// Zone 8's numbers (module docs).
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct UndeadRow {
    /// The mask's two noises: each its wavelengths along x and z and its weight.
    mask: [[f64; 3]; 2],
    /// The land's share away from every border with another zone-8 cell.
    land: f64,
    /// The shares of the land below which a column is the rim S, and the terrace G1; G2 above.
    terraces: [f64; 2],
    /// The land's share by the distance to a border with another zone-8 cell.
    fade: Fade,
    /// The underside's field s.
    under: Under,
    /// Where the numbers come from (the file's note).
    #[serde(rename = "src")]
    _src: String,
}

/// The land's share near a border with another zone-8 cell: by the distance in blocks to it, a
/// line through the points of `hex` (another zone-8 hex across) or of `slab` (the zone's slab
/// across), the nearer border's, then on to the row's `land` at `reach`.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Fade {
    reach: f64,
    hex: Vec<[f64; 2]>,
    slab: Vec<[f64; 2]>,
}

/// s, the underside's depth under the stone top: its field's wavelength, and the uniform ranks
/// up to which it is 1, 2, ..., one more above the last.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Under {
    wave: f64,
    ranks: Vec<f64>,
}

/// The salts of zone 8's noises (ours).
const MASK_SALTS: [u64; 2] = [0x5544_4D31, 0x5544_4D32];
const UNDER_SALT: u64 = 0x5544_5331;

/// Zone 8's model (module docs).
struct Undead {
    row: UndeadRow,
    field: Field,
    /// The mask's values over a fixed sample, rising: its uniform rank's table.
    ranks: Vec<f64>,
    edges: Edges,
}

impl std::fmt::Debug for Undead {
    // Its numbers only: its memo would make the land's digest wander.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (f.debug_struct("Undead").field("row", &self.row))
            .field("field", &self.field)
            .finish()
    }
}

/// The mask's sample: 128 × 128 points at these strides, farther apart than its wavelengths, so
/// near independent, of one seed (its values' spread is every seed's; ours).
const SAMPLE: (i32, [i32; 2], u64) = (128, [67, 41], 0x5A4D);

impl Undead {
    fn new(ground: &serde_norway::Value) -> Self {
        let row: UndeadRow = row(ground, "islands_undead_01");
        let mut ranks = Vec::new();
        let (side, [sx, sz], seed) = SAMPLE;
        for i in 0..side {
            for j in 0..side {
                ranks.push(mask(&row.mask, seed, i * sx, j * sz));
            }
        }
        ranks.sort_by(f64::total_cmp);
        Self {
            field: undead_field(ground),
            row,
            ranks,
            edges: Edges::default(),
        }
    }

    /// The land's share at the block column (x, z) ([`Fade`]).
    fn share(&self, land: &Land, x: i32, z: i32) -> f64 {
        let edges = self.edges.of(land, land.layout().column_hex(x, z));
        let p = [f64::from(x), f64::from(z)];
        let (hex, slab) = (distance(p, &edges.internal), distance(p, &edges.alternate));
        let fade = &self.row.fade;
        let (points, d) = if hex <= slab {
            (&fade.hex, hex)
        } else {
            (&fade.slab, slab)
        };
        if d >= fade.reach {
            return self.row.land;
        }
        let last = [fade.reach, self.row.land];
        let mut before = *points.first().unwrap_or(&last);
        if d <= before[0] {
            return before[1];
        }
        for &after in points.iter().chain(std::iter::once(&last)) {
            if d <= after[0] {
                let t = (d - before[0]) / (after[0] - before[0]).max(f64::EPSILON);
                return before[1] + (after[1] - before[1]) * t;
            }
            before = after;
        }
        self.row.land
    }
}

/// Zone 8's mask at the block column (x, z), its noises of `seed`.
fn mask(noises: &[[f64; 3]; 2], seed: u64, x: i32, z: i32) -> f64 {
    (noises.iter().zip(MASK_SALTS))
        .map(|(&[along_x, along_z, weight], salt)| {
            // Its wavelength along z, the x one's, over the z coordinate stretched.
            let (x, z) = (f64::from(x), f64::from(z) * along_x / along_z.max(1.0));
            weight * fbm_at(mix(seed ^ salt), x, z, along_x, OCTAVES, 0.5)
        })
        .sum()
}

impl Shape for Undead {
    fn column(&self, land: &Land, ground: usize, x: i32, z: i32) -> Vec<(i32, Cell)> {
        let seed = land.seed();
        let value = mask(&self.row.mask, seed, x, z);
        // A sample of thousands: the conversions are exact.
        let rank =
            self.ranks.partition_point(|&v| v <= value) as f64 / self.ranks.len().max(1) as f64;
        let share = self.share(land, x, z);
        let void = 1.0 - share;
        if rank < void {
            return Vec::new();
        }
        let of_land = (rank - void) / share.max(f64::EPSILON);
        let [rim, terrace] = self.row.terraces;
        let drop = if of_land < rim {
            2
        } else if of_land < terrace {
            1
        } else {
            0
        };
        let h = fields::undead(&self.field, seed, x, z);
        let under = fractal_rank(fractal(mix(seed ^ UNDER_SALT), x, z, self.row.under.wave));
        // A handful of ranks: the conversion is exact.
        let s = 1 + self.row.under.ranks.iter().filter(|&&r| r <= under).count() as i32;
        let cells = land.cells(ground);
        let top = h - drop;
        (h - 2 - s..=top)
            .map(|y| {
                let cell = if drop == 2 || y < h - 2 {
                    cells.stone
                } else if y == top {
                    cells.grass
                } else {
                    cells.dirt
                };
                (y, cell)
            })
            .collect()
    }
}

/// Zones 9-10's numbers (module docs).
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SmallRow {
    discs: DiscRow,
    sheets: SheetRow,
    /// Where the numbers come from (the file's note).
    #[serde(rename = "src")]
    _src: String,
}

/// The discs' numbers (OBSERVED gen-undead_small §3.1 and gap-1-5 §3.2 unless the file says
/// ours).
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DiscRow {
    /// Their sites' scatter: the spacing the least seen between two centres.
    scatter: Scatter,
    /// Their area in block columns at the 0th, 10th, ..., 100th percentile.
    area: [f64; 11],
    /// Their ellipse's long over short axis at the same percentiles.
    ratio: [f64; 11],
    /// Their level, the top's middle, at the same percentiles.
    level: [f64; 11],
    /// How far under the level the soil plane P lies.
    soil: f64,
    /// The least and the most the top stands over P.
    hill: [i32; 2],
    /// The least and the most the top's plane rises per block, its direction drawn.
    slope: [f64; 2],
    /// How far the top drops at 0, 1 and 2 or more columns in.
    top: [i32; 3],
    /// How far the bottom lies under P at 0, 1, 2 and 3 columns in.
    bottom: [i32; 4],
    /// How far under P inside, at the 0th, 10th, ..., 100th percentile of a field of this
    /// wavelength (`deep_wave`).
    deep: [f64; 11],
    deep_wave: f64,
    /// The chance a column is stone through at 0, 1, ... columns in, the last for every one
    /// beyond, drawn from a field of `rim_wave` so the ring runs on.
    rim: Vec<f64>,
    rim_wave: f64,
    /// The ramp towards a foreign column: clamp((d − start)/width, 0, 1).
    ramp: [f64; 2],
    /// How far from every foreign column a map column lies for its hex borders not to ramp.
    bridge: f64,
}

/// The sheets' numbers (OBSERVED gen-undead_small §3.2 unless the file says ours).
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SheetRow {
    /// The mask's wavelength.
    wave: f64,
    /// The share of the zone's columns it covers.
    cover: f64,
    /// The thickness by the distance to the sheet's edge, 0, 1, ...; the last for every one
    /// beyond (inner columns).
    thickness: Vec<i32>,
    /// The share of inner columns one thicker, and its field's wavelength.
    thick: [f64; 2],
    /// The share of 2-thick columns stone through, and of 3-thick ones with stone under (else
    /// all soil), drawn from a field of `stone_wave`.
    stone: [f64; 2],
    stone_wave: f64,
    /// The share of inner tops dirt, and its field's wavelength.
    bare: [f64; 2],
}

/// The salts of the discs' list and the sheets' noises (ours).
const DISC_SALT: u64 = 0x5553_4431;
const SHEET_SALTS: [u64; 4] = [0x5553_5331, 0x5553_5332, 0x5553_5333, 0x5553_5334];
const DEEP_SALT: u64 = 0x5553_4432;
const RIM_SALT: u64 = 0x5553_4433;

/// The world's discs: one list of sites, world-wide, that zones 9-10 render as discs and zone 12
/// as radiant islands (module docs).
pub(super) struct Discs {
    row: DiscRow,
    sites: Sites<DiscSite>,
    /// The farthest a disc reaches from its centre.
    reach: f64,
}

impl std::fmt::Debug for Discs {
    // Its numbers only: its memo would make the land's digest wander.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Discs").field(&self.row).finish()
    }
}

/// A disc's site.
#[derive(Debug, Clone, Copy)]
pub(super) struct DiscSite {
    /// Its ellipse.
    pub(super) outline: Outline,
    /// Its top's level at its centre.
    level: f64,
    /// Its soil plane P.
    pub(super) plane: i32,
    /// Its top's rise per block along x and along z.
    tilt: [f64; 2],
    /// The seed of its draws.
    pub(super) seed: u64,
}

impl Discs {
    /// The discs of the file's `ground` block (`rows.islands_undead_small_01.discs`).
    ///
    /// # Panics
    ///
    /// When the row does not parse (the worlds' tests).
    pub(super) fn of(ground: &serde_norway::Value) -> Self {
        let row = row::<SmallRow>(ground, "islands_undead_small_01").discs;
        let reach = (row.area[10] * row.ratio[10] / std::f64::consts::PI).sqrt() + 1.0;
        Self {
            sites: Sites::new(row.scatter),
            row,
            reach,
        }
    }

    /// The disc of the candidate `c`.
    fn site(&self, c: Candidate) -> DiscSite {
        let row = &self.row;
        let draw = |salt: u64| unit(mix(c.seed ^ salt));
        let area = percentile(&row.area, draw(10));
        let ratio = percentile(&row.ratio, draw(11)).max(1.0);
        let level = percentile(&row.level, draw(12));
        let a = (area * ratio / std::f64::consts::PI).sqrt();
        let slope = row.slope[0] + (row.slope[1] - row.slope[0]) * draw(14);
        let rise = direction(mix(c.seed ^ 15));
        DiscSite {
            outline: Outline::Ellipse {
                centre: c.at,
                a,
                b: a / ratio,
                axis: direction(mix(c.seed ^ 13)),
            },
            level,
            // A y: the conversion is exact.
            plane: (level - row.soil).round() as i32,
            tilt: rise.map(|v| v * slope),
            seed: c.seed,
        }
    }

    /// The discs of the world of `seed` whose outline holds the block column (x, z), each with
    /// how many columns in.
    pub(super) fn holding(&self, seed: u64, x: i32, z: i32) -> Vec<(DiscSite, i32)> {
        let salt = mix(seed ^ DISC_SALT);
        (self
            .sites
            .around(salt, x, z, self.reach, |c| Some(self.site(c)))
            .into_iter())
        .filter_map(|site| Some((site, site.outline.inside(x, z)?)))
        .collect()
    }
}

/// Zones 9-10's model (module docs).
struct Small {
    sheets: SheetRow,
    discs: Discs,
    field: Field,
    /// The sheets' mask's value above which a column is a sheet's: its rank 1 − cover.
    threshold: f64,
    edges: Edges,
}

impl std::fmt::Debug for Small {
    // Its numbers only: its memo would make the land's digest wander.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (f.debug_struct("Small").field("sheets", &self.sheets))
            .field("discs", &self.discs)
            .field("field", &self.field)
            .finish()
    }
}

impl Small {
    fn new(ground: &serde_norway::Value) -> Self {
        let sheets = row::<SmallRow>(ground, "islands_undead_small_01").sheets;
        // The value of the fractal's rank 1 − cover, by halving.
        let (mut low, mut high) = (-1.0, 1.0);
        for _ in 0..60 {
            let middle = (low + high) / 2.0;
            if fractal_rank(middle) < 1.0 - sheets.cover {
                low = middle;
            } else {
                high = middle;
            }
        }
        Self {
            sheets,
            discs: Discs::of(ground),
            field: undead_field(ground),
            threshold: high,
            edges: Edges::default(),
        }
    }

    /// The discs' ramp at the block column (x, z) of `land`: by the distance to the nearest
    /// foreign column, or to another hex's where that is nearer and its map column not bridged
    /// (module docs).
    fn ramp(&self, land: &Land, x: i32, z: i32) -> f64 {
        let row = &self.discs.row;
        let edges = self.edges.of(land, land.layout().column_hex(x, z));
        let p = [f64::from(x), f64::from(z)];
        let foreign = [&edges.other, &edges.alternate, &edges.beyond];
        let mut d = (foreign.iter())
            .map(|segments| distance(p, segments))
            .fold(f64::INFINITY, f64::min)
            + LATTICE;
        let internal = distance(p, &edges.internal) + LATTICE;
        if internal < d {
            let low = [x, z].map(|v| f64::from(v.div_euclid(COLUMN_EDGE) * COLUMN_EDGE));
            let high = low.map(|v| v + f64::from(COLUMN_EDGE - 1));
            let far = (foreign.iter())
                .map(|segments| box_distance(low, high, segments))
                .fold(f64::INFINITY, f64::min)
                + LATTICE;
            if far <= row.bridge {
                d = internal;
            }
        }
        fields::ramp(d, row.ramp[0], row.ramp[1])
    }

    /// The disc `site`'s run at the block column (x, z), `d` columns in from its outline, its hill
    /// and depth ramped by `ramp`.
    #[expect(clippy::too_many_arguments, reason = "one column of one disc")]
    fn disc(
        &self,
        site: &DiscSite,
        d: i32,
        ramp: f64,
        cells: &Cells,
        seed: u64,
        x: i32,
        z: i32,
    ) -> Run {
        let row = &self.discs.row;
        let [cx, cz] = site.outline.centre();
        let p = site.plane;
        let rise =
            site.tilt[0] * (f64::from(x) + 0.5 - cx) + site.tilt[1] * (f64::from(z) + 0.5 - cz);
        // 0 to 5 at most: the conversions are exact.
        let at = |most: usize| (d.max(0) as usize).min(most);
        // A y: the conversion is exact.
        let top = ((site.level + rise).round() as i32 - row.top[at(2)])
            .clamp(p + row.hill[0], p + row.hill[1]);
        let deep = if d < 4 {
            f64::from(row.bottom[at(3)])
        } else {
            let field = fractal(mix(seed ^ DEEP_SALT), x, z, row.deep_wave);
            percentile(&row.deep, fractal_rank(field)).round()
        };
        // Its bottom at least 4 under its top on its edge (gen-undead_small §7 step 3).
        let deep = if d == 0 {
            deep.max(f64::from(4 - (top - p)))
        } else {
            deep
        };
        // Within a disc's height: the conversions are exact.
        let hill = (ramp * f64::from(top - p)).round() as i32;
        let depth = (ramp * deep).round() as i32;
        let rim = fractal_rank(fractal(mix(seed ^ RIM_SALT), x, z, row.rim_wave));
        let stone = rim
            < row
                .rim
                .get(at(row.rim.len().saturating_sub(1)))
                .copied()
                .unwrap_or(0.0);
        let cells = (p - depth..=p + hill)
            .map(|y| {
                if stone || y < p {
                    cells.stone
                } else if y == p + hill {
                    cells.grass
                } else {
                    cells.dirt
                }
            })
            .collect();
        Run {
            bottom: p - depth,
            cells,
        }
    }

    /// The sheet's run at the block column (x, z), if a sheet holds it.
    fn sheet(&self, cells: &Cells, seed: u64, x: i32, z: i32) -> Option<Run> {
        let row = &self.sheets;
        let salt = |at: usize| mix(seed ^ SHEET_SALTS[at]);
        let holds = |x: i32, z: i32| fractal(salt(0), x, z, row.wave) >= self.threshold;
        if !holds(x, z) {
            return None;
        }
        let rank = |at: usize, wave: f64| fractal_rank(fractal(salt(at), x, z, wave));
        // The 4-neighbour distance to the nearest column outside, the thickness table's at most.
        let most = i32::try_from(row.thickness.len().saturating_sub(1)).unwrap_or(0);
        let mut d = most;
        'shells: for k in 1..=most {
            for i in 0..k {
                for (dx, dz) in [(i, k - i), (k - i, -i), (-i, i - k), (i - k, i)] {
                    if !holds(x + dx, z + dz) {
                        d = k - 1;
                        break 'shells;
                    }
                }
            }
        }
        let inner = d == most;
        // At most the table's length: the conversion is exact.
        let mut t = row.thickness.get(d as usize).copied().unwrap_or(1).max(1);
        if inner && rank(1, row.thick[1]) < row.thick[0] {
            t += 1;
        }
        let stone = rank(2, row.stone_wave);
        let (g, s, soil) = (cells.grass, cells.stone, cells.dirt);
        // Top down: one grass, soil, one stone at the bottom (gen-undead_small §3.2).
        let mut down = match t {
            1 => vec![s],
            2 if stone < row.stone[0] => vec![s, s],
            2 => vec![g, soil],
            3 if stone < row.stone[1] => vec![g, soil, s],
            3 => vec![g, soil, soil],
            // A sheet's thickness: the conversion is exact.
            _ => [vec![g], vec![soil; (t - 2) as usize], vec![s]].concat(),
        };
        if inner && rank(3, row.bare[1]) >= 1.0 - row.bare[0] && down[0] == g {
            down[0] = soil;
        }
        down.reverse();
        let top = fields::undead(&self.field, seed, x, z) - i32::from(d == 0);
        Some(Run {
            bottom: top - t + 1,
            cells: down,
        })
    }
}

impl Shape for Small {
    fn column(&self, land: &Land, ground: usize, x: i32, z: i32) -> Vec<(i32, Cell)> {
        let seed = land.seed();
        let cells = land.cells(ground);
        let holding = self.discs.holding(seed, x, z);
        let ramp = if holding.is_empty() {
            1.0
        } else {
            self.ramp(land, x, z)
        };
        let discs = (holding.iter())
            .map(|(site, d)| self.disc(site, *d, ramp, &cells, seed, x, z))
            .collect();
        let discs = stack(discs);
        let Some(sheet) = self.sheet(&cells, seed, x, z) else {
            return discs;
        };
        // The sheet after the discs: in a disc's body its soil stays, as dirt.
        let mut out: BTreeMap<i32, Cell> = discs.into_iter().collect();
        for (y, &cell) in (sheet.bottom..).zip(&sheet.cells) {
            (out.entry(y))
                .and_modify(|held| {
                    if cell != cells.stone {
                        *held = cells.dirt;
                    }
                })
                .or_insert(cell);
        }
        out.into_iter().collect()
    }
}

/// A piece of a hex's warped edge.
type Segment = [[f64; 2]; 2];

/// A hex's warped edges by what lies across them ([`Edges`]).
#[derive(Debug, Default)]
struct HexEdges {
    /// To another zone.
    other: Vec<Segment>,
    /// To another ground of the same zone (an alternate's hex, or the zone's own from one).
    alternate: Vec<Segment>,
    /// To another hex of the same ground.
    internal: Vec<Segment>,
    /// The hexes' across `internal`: their edges to another ground.
    beyond: Vec<Segment>,
}

/// The hexes' edges by what lies across them, each hex's made once and kept (some thousands,
/// then anew; ours).
#[derive(Default)]
struct Edges {
    memo: Mutex<HashMap<Hex, Arc<HexEdges>>>,
}

impl Edges {
    /// `hex`'s edges in `land`.
    fn of(&self, land: &Land, hex: Hex) -> Arc<HexEdges> {
        let lock = || self.memo.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(found) = lock().get(&hex) {
            return Arc::clone(found);
        }
        let layout = land.layout();
        let own = land.ground_of(hex);
        let mut made = HexEdges::default();
        for (across, segments) in sides(land, hex) {
            let list = if land.ground_of(across) == own {
                &mut made.internal
            } else if layout.zone_of(across) == layout.zone_of(hex) {
                &mut made.alternate
            } else {
                &mut made.other
            };
            list.extend(segments);
            if land.ground_of(across) == own {
                for (theirs, segments) in sides(land, across) {
                    if land.ground_of(theirs) != own {
                        made.beyond.extend(segments);
                    }
                }
            }
        }
        let made = Arc::new(made);
        let mut memo = lock();
        if memo.len() >= 4_096 {
            memo.clear();
        }
        memo.insert(hex, Arc::clone(&made));
        made
    }
}

/// `hex`'s warped edges in `land`, each the hex across it and its pieces.
fn sides(land: &Land, hex: Hex) -> Vec<(Hex, Vec<Segment>)> {
    let edges = land.layout().warped_edges(hex);
    let n = edges.len();
    (0..n)
        .filter_map(|at| {
            let (points, across) = &edges[at];
            // Each edge's far corner is the next one's first point.
            let next = edges[(at + 1) % n].0.first()?;
            let points: Vec<[f64; 2]> = (points.iter().chain(std::iter::once(next)))
                .map(|p| p.map(f64::from))
                .collect();
            Some((
                across.as_ref().copied()?,
                points.windows(2).map(|w| [w[0], w[1]]).collect(),
            ))
        })
        .collect()
}

/// The distance from the point `p` to the nearest of `segments`, infinite for none.
fn distance(p: [f64; 2], segments: &[Segment]) -> f64 {
    (segments.iter())
        .map(|&segment| to_segment(p, segment))
        .fold(f64::INFINITY, f64::min)
}

/// The distance from the point `p` to the segment `[a, b]`.
fn to_segment(p: [f64; 2], [a, b]: Segment) -> f64 {
    let (ex, ez) = (b[0] - a[0], b[1] - a[1]);
    let length = ex * ex + ez * ez;
    let t = if length > 0.0 {
        (((p[0] - a[0]) * ex + (p[1] - a[1]) * ez) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (dx, dz) = (a[0] + t * ex - p[0], a[1] + t * ez - p[1]);
    (dx * dx + dz * dz).sqrt()
}

/// The distance from the box `low` to `high` to the nearest of `segments`: 0 for one that meets
/// it, infinite for none.
fn box_distance(low: [f64; 2], high: [f64; 2], segments: &[Segment]) -> f64 {
    let to_box = |p: [f64; 2]| {
        let gap = |axis: usize| (low[axis] - p[axis]).max(p[axis] - high[axis]).max(0.0);
        let (gx, gz) = (gap(0), gap(1));
        (gx * gx + gz * gz).sqrt()
    };
    let corners = [low, [high[0], low[1]], high, [low[0], high[1]]];
    (segments.iter())
        .map(|&[a, b]| {
            if meets(low, high, a, b) {
                return 0.0;
            }
            (corners.iter())
                .map(|&corner| to_segment(corner, [a, b]))
                .fold(to_box(a).min(to_box(b)), f64::min)
        })
        .fold(f64::INFINITY, f64::min)
}

/// Whether the segment from `a` to `b` meets the box `low` to `high` (Liang and Barsky).
fn meets(low: [f64; 2], high: [f64; 2], a: [f64; 2], b: [f64; 2]) -> bool {
    let (mut enter, mut leave) = (0.0_f64, 1.0_f64);
    for axis in 0..2 {
        let step = b[axis] - a[axis];
        for (p, q) in [(-step, a[axis] - low[axis]), (step, high[axis] - a[axis])] {
            if p == 0.0 {
                if q < 0.0 {
                    return false;
                }
            } else if p < 0.0 {
                enter = enter.max(q / p);
            } else {
                leave = leave.min(q / p);
            }
        }
    }
    enter <= leave
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::worlds::adventure2::SKYLANDS;
    use crate::worlds::{TierWorld, WorldKey, ZoneLevel};
    use crate::zones::ZoneLayout;

    /// The Cursed Skylands' captured seed (OBSERVED, conn 4 world f4).
    const SEED: u32 = 676_893_758;

    /// The Skylands' land at level 8 of the captured seed, and its layout.
    fn world() -> (Land, ZoneLayout) {
        let key = WorldKey::of(SKYLANDS).unwrap();
        let world = TierWorld::adventure2(key, ZoneLevel::new(8).unwrap(), SEED);
        let (recipe, layout) = (world.recipe().unwrap(), world.layout().unwrap());
        (Land::new(&recipe, layout.clone(), u64::from(SEED)), layout)
    }

    /// The hexes of rings 0 to 15 (the world inside the Abyss) whose ground is one of `grounds`.
    fn hexes(land: &Land, grounds: &[usize]) -> Vec<Hex> {
        (0..=15)
            .flat_map(|ring| Hex::ORIGIN.ring(ring))
            .filter(|&hex| land.ground_of(hex).is_some_and(|g| grounds.contains(&g)))
            .collect()
    }

    /// `hex`'s block columns on a grid of `stride`.
    fn columns(layout: &ZoneLayout, hex: Hex, stride: usize) -> Vec<(i32, i32)> {
        let [sx, sz] = layout.site(hex).map(|v| v.floor() as i32);
        let span = -136..=136;
        (span.clone().step_by(stride))
            .flat_map(|dx| {
                span.clone()
                    .step_by(stride)
                    .map(move |dz| (sx + dx, sz + dz))
            })
            .filter(|&(x, z)| layout.column_hex(x, z) == hex)
            .collect()
    }

    /// The pairs of 4-neighbour block columns along the warped border of `hex` with each hex
    /// across where `across` holds: (`hex`'s column, the one across).
    fn border_pairs(
        land: &Land,
        hex: Hex,
        across: impl Fn(Hex) -> bool,
    ) -> Vec<((i32, i32), (i32, i32))> {
        let own = land.ground_of(hex);
        let mut grounds: HashMap<(i32, i32), Option<usize>> = HashMap::new();
        let mut ground = |x: i32, z: i32| {
            *grounds
                .entry((x, z))
                .or_insert_with(|| land.ground_at(x, z))
        };
        let mut pairs = HashSet::new();
        for (other, segments) in sides(land, hex)
            .into_iter()
            .filter(|(other, _)| across(*other))
        {
            let theirs = land.ground_of(other);
            for [a, b] in segments {
                let steps = (a[0] - b[0]).hypot(a[1] - b[1]).ceil() as i32;
                for step in 0..=steps {
                    let t = f64::from(step) / f64::from(steps.max(1));
                    let [x, z] = [0, 1].map(|i| (a[i] + (b[i] - a[i]) * t).floor() as i32);
                    for (cx, cz) in
                        (x - 1..=x + 1).flat_map(|cx| (z - 1..=z + 1).map(move |cz| (cx, cz)))
                    {
                        if ground(cx, cz) != own {
                            continue;
                        }
                        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                            if ground(cx + dx, cz + dz) == theirs {
                                pairs.insert(((cx, cz), (cx + dx, cz + dz)));
                            }
                        }
                    }
                }
            }
        }
        let mut pairs: Vec<_> = pairs.into_iter().collect();
        pairs.sort_unstable();
        pairs
    }

    /// Sky plan U7 test 1, the Fractured Land (zone 8) at the captured seed: its land share 0.618
    /// ± 0.03; by the straight distance to a border with another zone-8 cell (the bands 0-3 /
    /// 4-7 / 8-15 / 16-25 / 26-40) its share within 0.08 of gap-1-4 §2's tables, next to a zone-8
    /// hex and next to the zone's slab; the top across from it in zones 9-10 a median 0 off its
    /// base H (OBSERVED, gap-1-4 §9.3; the slab's −2 is the slabs' unit's, G32).
    #[test]
    fn the_fractured_land_fades_at_its_own_borders() {
        let (land, layout) = world();
        let bands = [4.0, 8.0, 16.0, 26.0, 41.0];
        let want = [
            [0.10, 0.13, 0.19, 0.29, 0.48],
            [0.30, 0.34, 0.53, 0.79, 0.90],
        ];
        let (mut all, mut held) = (0.0, 0.0);
        let mut got = [[[0.0_f64; 2]; 5]; 2];
        for hex in hexes(&land, &[8]) {
            for (x, z) in columns(&layout, hex, 9) {
                let has = f64::from(u8::from(!land.column(x, z).is_empty()));
                (all, held) = (all + 1.0, held + has);
                // The straight distance from the column's corner to the bisector with each
                // zone-8 cell around: the nearest's, another hex (0) or the slab (1).
                let ([sx, sz], [px, pz]) = (layout.site(hex).map(f64::from), [x, z].map(f64::from));
                let nearest = (hex.ring(1).into_iter())
                    .filter(|&other| layout.zone_of(other) == Some(8))
                    .map(|other| {
                        let [ox, oz] = layout.site(other).map(f64::from);
                        let squared = |dx: f64, dz: f64| dx * dx + dz * dz;
                        let d = (squared(px - ox, pz - oz) - squared(px - sx, pz - sz))
                            / (2.0 * squared(ox - sx, oz - sz).sqrt());
                        (usize::from(land.ground_of(other) != Some(8)), d)
                    })
                    .min_by(|a, b| a.1.total_cmp(&b.1));
                if let Some((kind, d)) = nearest
                    && let Some(band) = bands.iter().position(|&end| d < end)
                {
                    got[kind][band][0] += 1.0;
                    got[kind][band][1] += has;
                }
            }
        }
        assert!((held / all - 0.618).abs() <= 0.03, "land {}", held / all);
        for (kind, rows) in got.iter().enumerate() {
            let shares = rows.map(|[n, land]| land / n);
            assert!(
                (shares.iter().zip(want[kind])).all(|(got, want)| (got - want).abs() <= 0.08),
                "fade {kind}: {shares:?}"
            );
        }
        // Zone 8's base H at a column: its top, + 2 on the rim S, + 1 on the terrace G1 (gen-undead
        // §4), told by its soil's depth.
        let stone = land.cells(8).stone;
        let base = |column: &[(i32, Cell)]| {
            let &(top, _) = column.last()?;
            let soil = column
                .iter()
                .rev()
                .take_while(|(_, cell)| *cell != stone)
                .count();
            Some(top + [2, 2, 1, 0][soil.min(3)])
        };
        let mut steps: Vec<i32> = Vec::new();
        for hex in hexes(&land, &[8]) {
            let small = |other: Hex| matches!(land.ground_of(other), Some(9 | 10));
            for ((x, z), (nx, nz)) in border_pairs(&land, hex, small) {
                if let (Some(own), Some(&(theirs, _))) =
                    (base(&land.column(x, z)), land.column(nx, nz).last())
                {
                    steps.push(theirs - own);
                }
            }
        }
        steps.sort_unstable();
        assert!(steps.len() >= 200, "{} pairs", steps.len());
        assert_eq!(steps[steps.len() / 2], 0, "{} pairs", steps.len());
        // The undead slab's top across from it a median 2 under its base H (OBSERVED UDALT10,
        // gap-1-4 §9.3).
        let mut steps: Vec<i32> = Vec::new();
        for hex in hexes(&land, &[8]) {
            let slab =
                |other: Hex| layout.zone_of(other) == Some(8) && land.ground_of(other) != Some(8);
            for ((x, z), (nx, nz)) in border_pairs(&land, hex, slab) {
                if let (Some(own), Some(&(theirs, _))) =
                    (base(&land.column(x, z)), land.column(nx, nz).last())
                {
                    steps.push(theirs - own);
                }
            }
        }
        steps.sort_unstable();
        assert!(steps.len() >= 100, "{} slab pairs", steps.len());
        assert_eq!(steps[steps.len() / 2], -2, "{} slab pairs", steps.len());
    }

    /// Sky plan U7 test 2, the Cursed Islands (zones 9-10) at the captured seed: ground on 43.6
    /// %, discs on 10.8 % and sheets on 35.7 % of their columns, ± 3 points; a disc's depth under
    /// its plane by the distance to the nearest column of another (zone, alternate), its share of
    /// the depth from 22 on, within 0.05 of .07/.17/.39/.60/.80/.97 at d 2/4/8/12/16/20
    /// (OBSERVED, gap-1-5 §3.2), over discs with no other hex of their ground near.
    #[test]
    fn the_cursed_islands_taper_their_discs() {
        let (land, layout) = world();
        let small = Small::new(&WorldKey::of(SKYLANDS).unwrap().file().ground);
        let (seed, cells) = (land.seed(), land.cells(10));
        let mut shares = [0.0_f64; 4];
        let mut sites: Vec<DiscSite> = Vec::new();
        for hex in hexes(&land, &[9, 10]) {
            for (x, z) in columns(&layout, hex, 10) {
                let holding = small.discs.holding(seed, x, z);
                let sheet = small.sheet(&cells, seed, x, z).is_some();
                let ground = !land.column(x, z).is_empty();
                for (at, holds) in [true, ground, !holding.is_empty(), sheet]
                    .into_iter()
                    .enumerate()
                {
                    shares[at] += f64::from(u8::from(holds));
                }
                sites.extend(holding.into_iter().map(|(site, _)| site));
            }
        }
        let [all, ground, discs, sheets] = shares;
        for (got, want) in [(ground, 0.436), (discs, 0.108), (sheets, 0.357)] {
            assert!((got / all - want).abs() <= 0.03, "{shares:?}");
        }
        sites.sort_unstable_by_key(|site| site.seed);
        sites.dedup_by_key(|site| site.seed);
        // Per int(d): columns and their depths summed; and from 22 on.
        let (margin, mut bins, mut far, mut used) = (22, [[0.0_f64; 2]; 22], [0.0_f64; 2], 0);
        for site in sites {
            let Outline::Ellipse { centre, a, .. } = site.outline else {
                continue;
            };
            let [cx, cz] = centre.map(|v| v.floor() as i32);
            let reach = a.ceil() as i32 + margin;
            let side = 2 * reach + 1;
            let labels: Vec<(Option<usize>, Hex)> = (cx - reach..=cx + reach)
                .flat_map(|x| (cz - reach..=cz + reach).map(move |z| (x, z)))
                .map(|(x, z)| (land.ground_at(x, z), layout.column_hex(x, z)))
                .collect();
            let at = |x: i32, z: i32| labels[((x - cx + reach) * side + z - cz + reach) as usize];
            let (own, home) = at(cx, cz);
            if !matches!(own, Some(9 | 10)) || labels.iter().any(|&(g, h)| g == own && h != home) {
                continue;
            }
            let inside = |x: i32, z: i32| (x - cx).abs() <= reach && (z - cz).abs() <= reach;
            // The foreign columns with a 4-neighbour of the disc's ground: the nearest foreign
            // column to any of the disc's is one of them.
            let rim: Vec<(i32, i32)> = (cx - reach..=cx + reach)
                .flat_map(|x| (cz - reach..=cz + reach).map(move |z| (x, z)))
                .filter(|&(x, z)| {
                    at(x, z).0 != own
                        && [(1, 0), (-1, 0), (0, 1), (0, -1)]
                            .iter()
                            .any(|(dx, dz)| inside(x + dx, z + dz) && at(x + dx, z + dz).0 == own)
                })
                .collect();
            if rim.is_empty() {
                continue;
            }
            used += 1;
            for (x, z) in (cx - reach + margin..=cx + reach - margin)
                .flat_map(|x| (cz - reach + margin..=cz + reach - margin).map(move |z| (x, z)))
            {
                let holding = small.discs.holding(seed, x, z);
                let alone = matches!(holding[..], [(only, d)] if only.seed == site.seed && d >= 6);
                if at(x, z).0 != own || !alone || small.sheet(&cells, seed, x, z).is_some() {
                    continue;
                }
                // The disc's run: from its plane down while the cells run on.
                let column = land.column(x, z);
                let Some(mut low) = column.iter().position(|&(y, _)| y == site.plane) else {
                    continue;
                };
                while low > 0 && column[low - 1].0 == column[low].0 - 1 {
                    low -= 1;
                }
                let depth = f64::from(site.plane - column[low].0);
                let d = (rim.iter())
                    .map(|&(rx, rz)| f64::from((rx - x).pow(2) + (rz - z).pow(2)).sqrt())
                    .fold(f64::INFINITY, f64::min);
                let bin = if d >= f64::from(margin) {
                    &mut far
                } else {
                    &mut bins[d as usize]
                };
                bin[0] += 1.0;
                bin[1] += depth;
            }
            if used == 32 {
                break;
            }
        }
        let full = far[1] / far[0];
        let ratios: Vec<f64> = [2, 4, 8, 12, 16, 20]
            .map(|d| bins[d][1] / bins[d][0] / full)
            .to_vec();
        let want = [0.07, 0.17, 0.39, 0.60, 0.80, 0.97];
        assert!(
            (ratios.iter().zip(want)).all(|(got, want)| (got - want).abs() <= 0.05),
            "{ratios:?} of {full} over {used} discs"
        );
    }

    /// Sky plan U7 test 3 at the captured seed: along the borders of zone 12 with zones 9-10,
    /// each disc of a zone-10 or zone-9 column that runs on across stands at its plane P there,
    /// and the column across holds the same body at P, its cap's soil from P and no grass under
    /// it (OBSERVED 121 of 121 border disc columns with a body across at their plane, gap-1-5
    /// §3.3).
    #[test]
    fn a_body_across_10_12_keeps_one_plane() {
        let (land, _) = world();
        let small = Small::new(&WorldKey::of(SKYLANDS).unwrap().file().ground);
        let radiant = land.cells(12);
        let soil = [Some(radiant.grass), Some(radiant.dirt)];
        let (mut checked, mut kept, mut bodies) = (0, 0, HashSet::new());
        for hex in hexes(&land, &[9, 10]) {
            let across = |other: Hex| land.ground_of(other) == Some(12);
            for ((x, z), (nx, nz)) in border_pairs(&land, hex, across) {
                let (own, theirs) = (land.column(x, z), land.column(nx, nz));
                let cell = |column: &[(i32, Cell)], y: i32| {
                    column
                        .iter()
                        .find(|&&(at, _)| at == y)
                        .map(|&(_, cell)| cell)
                };
                for (site, _) in small.discs.holding(land.seed(), x, z) {
                    // The column across within the body's outline: the body runs on there.
                    if site.outline.inside(nx, nz).is_none() {
                        continue;
                    }
                    let p = site.plane;
                    checked += 1;
                    bodies.insert(site.seed);
                    let ok = cell(&own, p).is_some()
                        && soil.contains(&cell(&theirs, p))
                        && cell(&theirs, p - 1) != soil[0];
                    kept += usize::from(ok);
                }
            }
        }
        assert!(
            bodies.len() >= 3 && kept * 100 >= checked * 95,
            "{kept} of {checked}, {} bodies",
            bodies.len()
        );
    }
}
