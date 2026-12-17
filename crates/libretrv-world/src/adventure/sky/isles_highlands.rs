//! The Cursed Skylands' highland islands (notes/sky/plan.md U6, gems G34): the High Lands (zone 7)
//! and their lakes (zone 6). Their numbers are skylands.yaml's `ground.rows`, their stone top the
//! world's highland field S (`ground.fields.highland_s`, [`fields::highland`]), which the highland
//! slabs share.
//!
//! - **The High Lands** ([`Highlands`]; gen-highlands §3-§6, gap-1-4 §2 and §9.1): a mask of the
//!   exe's two-octave simplex cut at its uniform rank (INFERRED form, its autocorrelation
//!   OBSERVED), the land's share by the distance to the nearest hex border (OBSERVED, gap-1-4 §2:
//!   the same fall in from every border, a zone-7 hex's too); parts under 150 columns dropped.
//!   A column: grass at T = S + s, dirt under it to S, stone from S down k, s and k each a smooth
//!   field's rank through the capture's shares; within 8 of the island's edge its thickness capped
//!   by the rim's medians, a thin column stone through in patches. Clipped at every border, never
//!   below 68; no caves, no water.
//! - **The lakes** ([`Lakes`]; gen-highlands_lakes, gap-1-5 §4-§5): the mask cut at 53.4 %; the
//!   soil min(soil_f, ⌊2(d − 1.75)⌋) at the Euclidean distance d to the nearest void column, the
//!   stone under it filling up to a top that keeps a share of the soil it lost (the edge stone to
//!   the top, the top running on to it); k drawn from P(k | S) through a short noise, the
//!   underside ramped within 9 of the edge. Over them the pond plates ([`Plate`]): flat ellipses
//!   at one level each, still water on their inner part with a grass rim at the same level, stone
//!   under both; the low ground under a plate topped with dirt. The fishing pools stand in their
//!   water through the layer services' hook (U14).
//!
//! A mask's verdicts and edge distances are worked out per map column with a margin round it and
//! kept ([`Isles`]).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use libretrv_content::kiwi::Cell;

use super::super::shapes::toolbox::noise::Simplex;
use super::super::{WATER_KIND, WATER_LIGHT, fractal};
use super::fields::{self, Field, Outline, fractal_rank};
use super::isles_radiant::{Candidate, Run, Scatter, Sites, direction, row, stack, unit};
use super::land::{Cells, Land, Shape, Spec};
use super::slabs::Ranked;
use crate::columns::{COLUMN_EDGE, column_origin};
use crate::worldgen::mix;
use crate::zones::Hex;

/// `islands_highlands_01`'s model (zone 7).
///
/// # Panics
///
/// When skylands.yaml's field or row does not parse (the worlds' tests).
pub(super) fn highlands(spec: Spec<'_>) -> Arc<dyn Shape> {
    Arc::new(Highlands::new(spec.ground))
}

/// `islands_highlands_islandlakes_01`'s model (zone 6).
///
/// # Panics
///
/// As [`highlands`].
pub(super) fn lakes(spec: Spec<'_>) -> Arc<dyn Shape> {
    Arc::new(Lakes::new(spec.ground))
}

/// The field `name` of the file's `ground.fields`.
fn field(ground: &serde_norway::Value, name: &str) -> Field {
    let value = (ground.get("fields").and_then(|fields| fields.get(name)))
        .unwrap_or_else(|| panic!("skylands.yaml ground.fields.{name}"));
    serde_norway::from_value(value.clone())
        .unwrap_or_else(|e| panic!("skylands.yaml ground.fields.{name}: {e}"))
}

/// A mask's noise: the exe's `simplex` node ([`Simplex`]) of `octaves` at `scale` blocks, each
/// octave's frequency `lacunarity` times the last's and its amplitude divided by `divisor` once
/// more.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct MaskRow {
    scale: f32,
    octaves: i32,
    divisor: f32,
    lacunarity: f32,
}

/// The mask's sample: 128 × 128 points at these strides, many wavelengths apart (its values'
/// spread is every offset's; ours).
const SAMPLE: (i32, [i32; 2]) = (128, [97, 61]);

/// A mask: its noise, moved by an offset of the world's seed, and its values over a fixed sample,
/// rising (its uniform rank's table).
struct Mask {
    node: Simplex,
    scale: f32,
    salt: u64,
    sorted: Vec<f32>,
}

impl Mask {
    fn new(row: MaskRow, salt: u64) -> Self {
        let node = Simplex {
            octaves: row.octaves,
            divisor: row.divisor,
            lacunarity: row.lacunarity,
        };
        let (side, [sx, sz]) = SAMPLE;
        let point = |v: i32| v as f32 / row.scale;
        let mut sorted: Vec<f32> = (0..side)
            .flat_map(|i| (0..side).map(move |j| (i * sx, j * sz)))
            .map(|(x, z)| node.eval2(point(x), point(z)))
            .collect();
        sorted.sort_by(f32::total_cmp);
        Self {
            node,
            scale: row.scale,
            salt,
            sorted,
        }
    }

    /// Its offset in the world of `seed`.
    fn offset(&self, seed: u64) -> [f32; 2] {
        // A whole-block offset under 4,096: exact in an f32.
        [1, 2].map(|salt| (unit(mix(seed ^ self.salt ^ salt)) * 4_096.0).floor() as f32)
    }

    /// Its value at the block column (x, z), moved by `offset`.
    fn at(&self, [ox, oz]: [f32; 2], x: i32, z: i32) -> f32 {
        // A world's coordinate: exact in an f32.
        let point = |v: i32, o: f32| (v as f32 + o) / self.scale;
        self.node.eval2(point(x, ox), point(z, oz))
    }

    /// Its value at the block column (x, z) of the world of `seed`.
    fn value(&self, seed: u64, x: i32, z: i32) -> f32 {
        self.at(self.offset(seed), x, z)
    }

    /// The value at or above which `share` of the columns lie.
    fn cut(&self, share: f64) -> f32 {
        let n = self.sorted.len();
        // A sample of thousands: the conversions are exact.
        let at = ((1.0 - share).clamp(0.0, 1.0) * n as f64) as usize;
        self.sorted[at.min(n - 1)]
    }
}

/// The land's share by the distance to the nearest hex border: (distance, share) points, then on
/// in a line to `land` at `reach`.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Fade {
    points: Vec<[f64; 2]>,
    reach: f64,
    land: f64,
}

impl Fade {
    fn at(&self, d: f64) -> f64 {
        let last = [self.reach, self.land];
        let mut before = *self.points.first().unwrap_or(&last);
        if d <= before[0] {
            return before[1];
        }
        for &after in self.points.iter().chain(std::iter::once(&last)) {
            if d <= after[0] {
                let t = (d - before[0]) / (after[0] - before[0]).max(f64::EPSILON);
                return before[1] + (after[1] - before[1]) * t;
            }
            before = after;
        }
        self.land
    }
}

/// The land's share of a mask: flat, or by the distance to the nearest hex border.
#[derive(Debug)]
enum Share {
    Flat(f64),
    Fade(Fade),
}

/// The margin of block columns round a map column its mask's patch reads (ours): the farthest
/// edge distance a model asks, 9.
const MARGIN: i32 = 10;

/// The patch's edge: a map column and its margin each side.
const SIDE: i32 = COLUMN_EDGE + 2 * MARGIN;

/// A column beyond [`MARGIN`] from every void column.
const INTERIOR: f32 = f32::MAX;

/// The step of the lattice the border distance is read on and drawn between (ours): the distance
/// is smooth, and the warped outline costs tens of segments a point.
const LATTICE: i32 = 4;

/// The patches and outlines kept before each memo starts anew (ours).
const MEMO: usize = 4_096;

/// A model's island mask (module docs) and what it has worked out: each map column's patch, its
/// block columns' edge distances (x-major, negative for void), and the hexes' warped outlines.
struct Isles {
    mask: Mask,
    share: Share,
    /// Parts under this many columns are dropped; 0 keeps every part.
    small: usize,
    /// Whether the edge distance is Euclidean between the columns (the lakes'), else the
    /// 4-neighbour steps to the nearest void column less one (the edge column's 0).
    euclid: bool,
    patches: Mutex<HashMap<[i32; 2], Arc<[f32]>>>,
    outlines: Mutex<HashMap<Hex, Arc<Outline>>>,
}

impl std::fmt::Debug for Isles {
    // Its numbers only: its memos would make the land's digest wander.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (f.debug_struct("Isles").field("share", &self.share))
            .field("small", &self.small)
            .field("euclid", &self.euclid)
            .finish_non_exhaustive()
    }
}

/// Keeps `value` under `key` in `memo`, which starts anew when full.
fn keep<K: std::hash::Hash + Eq, V: ?Sized>(
    memo: &Mutex<HashMap<K, Arc<V>>>,
    key: K,
    value: &Arc<V>,
) {
    let mut memo = memo.lock().unwrap_or_else(PoisonError::into_inner);
    if memo.len() >= MEMO {
        memo.clear();
    }
    memo.insert(key, Arc::clone(value));
}

impl Isles {
    fn new(mask: MaskRow, salt: u64, share: Share, small: usize, euclid: bool) -> Self {
        Self {
            mask: Mask::new(mask, salt),
            share,
            small,
            euclid,
            patches: Mutex::default(),
            outlines: Mutex::default(),
        }
    }

    /// The edge distance of the block column (x, z) of `land`, if its mask holds it (module docs):
    /// [`INTERIOR`] past [`MARGIN`].
    fn edge(&self, land: &Land, x: i32, z: i32) -> Option<f32> {
        let origin = column_origin(x, z);
        let found = (self.patches.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .get(&origin)
            .cloned();
        let patch = found.unwrap_or_else(|| {
            let patch: Arc<[f32]> = self.patch(land, origin).into();
            keep(&self.patches, origin, &patch);
            patch
        });
        // Within a map column: the conversion is exact.
        let d = patch[((x - origin[0]) * COLUMN_EDGE + z - origin[1]) as usize];
        (d >= 0.0).then_some(d)
    }

    /// The distance from the block column (x, z), its corner, to the nearest hex border.
    fn border_at(&self, land: &Land, x: i32, z: i32) -> f64 {
        let hex = land.layout().column_hex(x, z);
        let found = (self.outlines.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .get(&hex)
            .cloned();
        let outline = found.unwrap_or_else(|| {
            let outline = Arc::new(Outline::of(land.layout(), hex));
            keep(&self.outlines, hex, &outline);
            outline
        });
        // Its own cell's outline is the nearest border.
        outline.distance(x, z).max(0.0)
    }

    /// The patch of the map column at `origin` (module docs).
    fn patch(&self, land: &Land, origin: [i32; 2]) -> Vec<f32> {
        let low = [origin[0] - MARGIN, origin[1] - MARGIN];
        let mut reader = Reader::new(self, land, low);
        // The patch's columns, x-major: the conversions are exact.
        let index = |i: i32, j: i32| (i * SIDE + j) as usize;
        let mut held: Vec<bool> = (0..SIDE)
            .flat_map(|i| (0..SIDE).map(move |j| (i, j)))
            .map(|(i, j)| reader.holds(low[0] + i, low[1] + j))
            .collect();
        if self.small > 0 {
            self.drop_small(&mut reader, low, &mut held);
        }
        // The 4-neighbour steps to the nearest void column, both passes (exact: the nearest void
        // column by steps is reached through held columns).
        let far = 2 * SIDE;
        let mut steps: Vec<i32> = held.iter().map(|&h| if h { far } else { 0 }).collect();
        for i in 0..SIDE {
            for j in 0..SIDE {
                let mut s = steps[index(i, j)];
                if i > 0 {
                    s = s.min(steps[index(i - 1, j)] + 1);
                }
                if j > 0 {
                    s = s.min(steps[index(i, j - 1)] + 1);
                }
                steps[index(i, j)] = s;
            }
        }
        for i in (0..SIDE).rev() {
            for j in (0..SIDE).rev() {
                let mut s = steps[index(i, j)];
                if i + 1 < SIDE {
                    s = s.min(steps[index(i + 1, j)] + 1);
                }
                if j + 1 < SIDE {
                    s = s.min(steps[index(i, j + 1)] + 1);
                }
                steps[index(i, j)] = s;
            }
        }
        let mut out = Vec::with_capacity(256);
        for i in MARGIN..MARGIN + COLUMN_EDGE {
            for j in MARGIN..MARGIN + COLUMN_EDGE {
                let s = steps[index(i, j)];
                let d = if s == 0 {
                    -1.0
                } else if s > MARGIN {
                    // Past the margin by steps; in a line at least s/√2 away.
                    if self.euclid && s * s <= 2 * MARGIN * MARGIN {
                        self.nearest_void(&held, i, j)
                    } else {
                        INTERIOR
                    }
                } else if self.euclid {
                    self.nearest_void(&held, i, j)
                } else {
                    // A few steps: exact in an f32.
                    (s - 1) as f32
                };
                out.push(d);
            }
        }
        out
    }

    /// The Euclidean distance from the patch's column (i, j) to its nearest void column within
    /// [`MARGIN`], [`INTERIOR`] for none.
    fn nearest_void(&self, held: &[bool], i: i32, j: i32) -> f32 {
        let mut best = i32::MAX;
        for di in -MARGIN..=MARGIN {
            for dj in -MARGIN..=MARGIN {
                let squared = di * di + dj * dj;
                // Within the patch: the conversion is exact.
                if squared < best && !held[((i + di) * SIDE + j + dj) as usize] {
                    best = squared;
                }
            }
        }
        if best > MARGIN * MARGIN {
            INTERIOR
        } else {
            // Under a few hundred: exact.
            (best as f32).sqrt()
        }
    }

    /// Drops from `held`, the patch at `low`, every part of fewer than [`Isles::small`] columns:
    /// one whole in the patch by its count there, one that runs out of it by a fill over the
    /// world that stops at that count.
    fn drop_small(&self, reader: &mut Reader<'_>, low: [i32; 2], held: &mut [bool]) {
        let n = held.len();
        let mut seen = vec![false; n];
        // The patch's columns: the conversions are exact.
        let at = |i: i32, j: i32| (i * SIDE + j) as usize;
        for start in 0..n {
            if !held[start] || seen[start] {
                continue;
            }
            seen[start] = true;
            let (mut part, mut queue, mut open) = (vec![start], vec![start], false);
            while let Some(cell) = queue.pop() {
                let (i, j) = (cell as i32 / SIDE, cell as i32 % SIDE);
                for (ni, nj) in [(i + 1, j), (i - 1, j), (i, j + 1), (i, j - 1)] {
                    if !(0..SIDE).contains(&ni) || !(0..SIDE).contains(&nj) {
                        open = true;
                        continue;
                    }
                    let next = at(ni, nj);
                    if held[next] && !seen[next] {
                        seen[next] = true;
                        part.push(next);
                        queue.push(next);
                    }
                }
            }
            if part.len() >= self.small {
                continue;
            }
            let (i, j) = (start as i32 / SIDE, start as i32 % SIDE);
            let start = (low[0] + i, low[1] + j);
            if !open || !self.reaches(reader, start) {
                for cell in part {
                    held[cell] = false;
                }
            }
        }
    }

    /// Whether the part of the mask holding the block column `start` has [`Isles::small`] columns
    /// or more: a fill that stops there.
    fn reaches(&self, reader: &mut Reader<'_>, start: (i32, i32)) -> bool {
        let (mut seen, mut queue) = (HashSet::from([start]), vec![start]);
        while let Some((x, z)) = queue.pop() {
            for next in [(x + 1, z), (x - 1, z), (x, z + 1), (x, z - 1)] {
                if seen.len() >= self.small {
                    return true;
                }
                if !seen.contains(&next) && reader.holds(next.0, next.1) {
                    seen.insert(next);
                    queue.push(next);
                }
            }
        }
        seen.len() >= self.small
    }
}

/// The lattice's points a [`Reader`] keeps in its box: the patch's and one more each way.
const BOX: i32 = SIDE / LATTICE + 2;

/// What a patch reads: its mask, moved by its world's offset, and the border distance on the
/// [`LATTICE`]'s points, each read once (in a box round the patch, a map beyond it).
struct Reader<'a> {
    isles: &'a Isles,
    land: &'a Land,
    offset: [f32; 2],
    /// The box's least point, in lattice steps.
    low: [i32; 2],
    /// The box's points, x-major, NaN until read.
    near: Vec<f64>,
    far: HashMap<[i32; 2], f64>,
}

impl<'a> Reader<'a> {
    fn new(isles: &'a Isles, land: &'a Land, low: [i32; 2]) -> Self {
        Self {
            isles,
            land,
            offset: isles.mask.offset(land.seed()),
            low: low.map(|v| v.div_euclid(LATTICE)),
            // A dozen points a side: the conversion is exact.
            near: vec![f64::NAN; (BOX * BOX) as usize],
            far: HashMap::new(),
        }
    }

    /// The border distance at the lattice's point (i, j).
    fn point(&mut self, i: i32, j: i32) -> f64 {
        let (isles, land) = (self.isles, self.land);
        let read = || isles.border_at(land, i * LATTICE, j * LATTICE);
        let (a, b) = (i - self.low[0], j - self.low[1]);
        if (0..BOX).contains(&a) && (0..BOX).contains(&b) {
            // Within the box: the conversion is exact.
            let at = (a * BOX + b) as usize;
            if self.near[at].is_nan() {
                self.near[at] = read();
            }
            self.near[at]
        } else {
            *self.far.entry([i, j]).or_insert_with(read)
        }
    }

    /// The border distance at the block column (x, z), drawn between the lattice's points round
    /// it.
    fn border(&mut self, x: i32, z: i32) -> f64 {
        let (i, j) = (x.div_euclid(LATTICE), z.div_euclid(LATTICE));
        let step = f64::from(LATTICE);
        let (tx, tz) = (
            f64::from(x - i * LATTICE) / step,
            f64::from(z - j * LATTICE) / step,
        );
        let [a, b, c, d] =
            [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(di, dj)| self.point(i + di, j + dj));
        let (near, far) = (a + (b - a) * tx, c + (d - c) * tx);
        near + (far - near) * tz
    }

    /// Whether the mask alone holds the block column (x, z), before small parts drop.
    fn holds(&mut self, x: i32, z: i32) -> bool {
        let share = match &self.isles.share {
            Share::Flat(share) => *share,
            Share::Fade(fade) => fade.at(self.border(x, z)),
        };
        let mask = &self.isles.mask;
        mask.at(self.offset, x, z) >= mask.cut(share)
    }
}

/// A thin column's chance to be stone through, by its thickness 1, 2, ... (none beyond), drawn
/// from a field of `wave` so the stone runs in patches; its top one down on `drop` of them.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct StoneTops {
    shares: Vec<f64>,
    wave: f64,
    drop: f64,
}

/// Zone 7's numbers (module docs; skylands.yaml says which are OBSERVED).
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct HighlandsRow {
    /// Its stone top's field, a key of `ground.fields`.
    field: String,
    mask: MaskRow,
    fade: Fade,
    /// The least part kept, in columns.
    small: usize,
    /// s = T − S: the grass and the dirt over the stone.
    soil: Ranked,
    /// k: the stone's cells from S down.
    depth: Ranked,
    /// The thickness's cap at 0, 1, ... columns in from the edge; none beyond.
    rim: Vec<i32>,
    /// How far the cap moves up or down at most, and its field's wavelength.
    jitter: [f64; 2],
    stone: StoneTops,
    /// The lowest `y` a cell takes.
    floor: i32,
    /// Where the numbers come from (the file's note).
    #[serde(rename = "src")]
    _src: String,
}

/// The salts of the models' masks and fields (ours).
const HIGHLANDS_MASK: u64 = 0x484C_4D31;
const SOIL_SALT: u64 = 0x484C_5331;
const DEPTH_SALT: u64 = 0x484C_4B31;
const JITTER_SALT: u64 = 0x484C_4A31;
const STONE_SALT: u64 = 0x484C_5431;
const DROP_SALT: u64 = 0x484C_5432;
const LAKES_MASK: u64 = 0x4C4B_4D31;
const LAKES_SOIL: u64 = 0x4C4B_5331;
const LAKES_DEPTH: u64 = 0x4C4B_4B31;
const PLATE_SALT: u64 = 0x4C4B_5031;
const BEND_SALT: u64 = 0x4C4B_4231;
const RIM_SALT: u64 = 0x4C4B_5231;
const UNDER_SALT: u64 = 0x4C4B_5531;

/// The uniform rank of the world's fractal of `salt` and `wave` at the block column (x, z).
fn rank(seed: u64, salt: u64, wave: f64, x: i32, z: i32) -> f64 {
    fractal_rank(fractal(mix(seed ^ salt), x, z, wave))
}

/// Zone 7's model (module docs).
#[derive(Debug)]
struct Highlands {
    row: HighlandsRow,
    field: Field,
    isles: Isles,
}

impl Highlands {
    fn new(ground: &serde_norway::Value) -> Self {
        let row: HighlandsRow = row(ground, "islands_highlands_01");
        Self {
            field: field(ground, &row.field),
            isles: Isles::new(
                row.mask,
                HIGHLANDS_MASK,
                Share::Fade(row.fade.clone()),
                row.small,
                false,
            ),
            row,
        }
    }
}

impl Shape for Highlands {
    fn column(&self, land: &Land, ground: usize, x: i32, z: i32) -> Vec<(i32, Cell)> {
        let Some(d) = self.isles.edge(land, x, z) else {
            return Vec::new();
        };
        let (row, seed) = (&self.row, land.seed());
        let s = row.soil.at(mix(seed ^ SOIL_SALT), x, z);
        let k = row.depth.at(mix(seed ^ DEPTH_SALT), x, z);
        let stone_top = fields::highland(&self.field, seed, x, z);
        let top = stone_top + s;
        let mut thickness = k + s;
        // Whole steps, or the interior's: the conversion is exact or saturates.
        if let Some(&cap) = row.rim.get(d as usize) {
            let [most, wave] = row.jitter;
            let jitter = most * (2.0 * rank(seed, JITTER_SALT, wave, x, z) - 1.0);
            // A few blocks: the conversion is exact.
            thickness = thickness.min((cap + jitter.round() as i32).max(1));
        }
        let bottom = (top - thickness + 1).max(row.floor);
        let cells = land.cells(ground);
        let stone = &row.stone;
        // At most a few tens: the conversion is exact.
        let through = (stone.shares.get((top - bottom) as usize))
            .is_some_and(|&share| rank(seed, STONE_SALT, stone.wave, x, z) < share);
        if through {
            let down = rank(seed, DROP_SALT, stone.wave, x, z) < stone.drop;
            let top = (top - i32::from(down)).max(bottom);
            return (bottom..=top).map(|y| (y, cells.stone)).collect();
        }
        (bottom..=top)
            .map(|y| {
                let cell = if y == top {
                    cells.grass
                } else if y > stone_top {
                    cells.dirt
                } else {
                    cells.stone
                };
                (y, cell)
            })
            .collect()
    }
}

/// P(k | S): from the stone top `from` up, each a row of the shares of k = `k`, `k` + 1, ...
/// (the last row for every S above), drawn through a field of `wave`.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Depths {
    from: i32,
    k: i32,
    rows: Vec<Vec<f64>>,
    wave: f64,
}

impl Depths {
    /// k under the stone top `s` at the uniform rank `u`.
    fn at(&self, s: i32, u: f64) -> i32 {
        let last = self.rows.len().saturating_sub(1);
        let row = usize::try_from(s - self.from).map_or(&self.rows[0], |i| &self.rows[i.min(last)]);
        let mut left = u * row.iter().sum::<f64>();
        let index = (row.iter())
            .position(|&share| {
                left -= share;
                left < 0.0
            })
            .unwrap_or(row.len().saturating_sub(1));
        // A handful of values: the conversion is exact.
        self.k + index as i32
    }
}

/// The pond plates' numbers (module docs; skylands.yaml says which are OBSERVED).
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PlateRow {
    /// Where their centres fall.
    scatter: Scatter,
    /// The ellipse's long semi-axis, the least and the most.
    size: [f64; 2],
    /// Its long over its short semi-axis, the least and the most.
    ratio: [f64; 2],
    /// How far a noise bends the outline, a share of it, and the noise's wavelength.
    bend: [f64; 2],
    /// The water's level, the least and the most.
    level: [i32; 2],
    /// The least gap from the low ground's top to a plate's bottom.
    clear: i32,
    /// The rim's width, from the plate's edge to its water, as counted along x and z.
    rim: Ranked,
    /// The rim's width across it, a share of `rim`'s: those lines cross it slantwise.
    slant: f64,
    /// The stone's cells under the water.
    under: Ranked,
}

/// Zone 6's numbers (module docs; skylands.yaml says which are OBSERVED).
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LakesRow {
    /// Its stone top's field, a key of `ground.fields`.
    field: String,
    mask: MaskRow,
    /// The mask's share of land.
    land: f64,
    /// The soil T − S inside, the grass with the dirt.
    soil: Ranked,
    /// The soil at the edge distance d at most ⌊2 (d − `edge_soil`)⌋.
    edge_soil: f64,
    /// The share of the soil an edge column loses that its top keeps, stone filling up to it.
    edge_top: f64,
    depth: Depths,
    /// U = S − B within the edge's reach: U_f · min(1, `[0]` + `[1]` · d / `[2]`).
    edge_under: [f64; 3],
    /// The lowest `y` a cell takes.
    floor: i32,
    plates: PlateRow,
    /// Where the numbers come from (the file's note).
    #[serde(rename = "src")]
    _src: String,
}

/// A pond plate (module docs): its ellipse, its water's level and the seed of its draws.
#[derive(Debug, Clone, Copy)]
struct Plate {
    centre: [f64; 2],
    /// Its semi-axes, `a` along `axis` (a unit vector).
    a: f64,
    b: f64,
    axis: [f64; 2],
    level: i32,
    seed: u64,
}

/// Zone 6's model (module docs).
struct Lakes {
    row: LakesRow,
    field: Field,
    isles: Isles,
    plates: Sites<Plate>,
    /// The farthest a plate reaches from its centre.
    reach: f64,
}

impl std::fmt::Debug for Lakes {
    // Its numbers only: its memo would make the land's digest wander.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (f.debug_struct("Lakes").field("row", &self.row))
            .field("field", &self.field)
            .field("isles", &self.isles)
            .finish_non_exhaustive()
    }
}

impl Lakes {
    fn new(ground: &serde_norway::Value) -> Self {
        let row: LakesRow = row(ground, "islands_highlands_islandlakes_01");
        let plates = &row.plates;
        Self {
            field: field(ground, &row.field),
            isles: Isles::new(row.mask, LAKES_MASK, Share::Flat(row.land), 0, true),
            plates: Sites::new(plates.scatter),
            reach: plates.size[1] * (1.0 + plates.bend[0]) + 1.0,
            row,
        }
    }

    /// The low ground's run at the block column (x, z), if its mask holds it.
    fn low(&self, land: &Land, cells: &Cells, x: i32, z: i32) -> Option<Run> {
        let d = f64::from(self.isles.edge(land, x, z)?);
        let (row, seed) = (&self.row, land.seed());
        let stone_top = fields::highland(&self.field, seed, x, z);
        let full_soil = row.soil.at(mix(seed ^ LAKES_SOIL), x, z);
        // A few blocks, or the interior's: the conversions are exact or saturate.
        let soil = full_soil.min((2.0 * (d - row.edge_soil)).floor().max(0.0) as i32);
        let kept = (row.edge_top * f64::from(full_soil - soil)).round() as i32;
        let k = (row.depth).at(stone_top, rank(seed, LAKES_DEPTH, row.depth.wave, x, z));
        let [least, rise, full] = row.edge_under;
        // At most a dozen: the conversion is exact.
        let under = (f64::from(k - 1) * (least + rise * d / full).min(1.0)).round() as i32;
        let (stone_top, top) = (stone_top + kept, stone_top + kept + soil);
        let bottom = (stone_top - under).max(row.floor);
        let run = (bottom..=top).map(|y| {
            if y <= stone_top {
                cells.stone
            } else if y == top {
                cells.grass
            } else {
                cells.dirt
            }
        });
        Some(Run {
            bottom,
            cells: run.collect(),
        })
    }

    /// The plate of the candidate `c` in the world of `seed`: its level at least
    /// [`PlateRow::clear`] over the low ground's highest top under it (its mask and fields read
    /// every 4 blocks).
    fn plate(&self, seed: u64, c: Candidate) -> Plate {
        let row = &self.row.plates;
        let draw = |salt: u64| unit(mix(c.seed ^ salt));
        let between = |[least, most]: [f64; 2], u: f64| least + (most - least) * u;
        let a = between(row.size, draw(10));
        let b = a / between(row.ratio, draw(11)).max(1.0);
        let axis = direction(mix(c.seed ^ 12));
        let [least, most] = row.level.map(f64::from);
        // A y: the conversion is exact.
        let level = between([least, most + 1.0], draw(13)).floor().min(most) as i32;
        let mut plate = Plate {
            centre: c.at,
            a,
            b,
            axis,
            level,
            seed: c.seed,
        };
        let cut = self.isles.mask.cut(self.row.land);
        let (mut highest, reach) = (i32::MIN, a.ceil() as i32 + 1);
        // The centre's block: the conversions are exact.
        let [cx, cz] = c.at.map(|v| v.floor() as i32);
        for x in (cx - reach..=cx + reach).step_by(4) {
            for z in (cz - reach..=cz + reach).step_by(4) {
                if plate.ellipse(x, z).1 < 1.0 && self.isles.mask.value(seed, x, z) >= cut {
                    let top = fields::highland(&self.field, seed, x, z)
                        + self.row.soil.at(mix(seed ^ LAKES_SOIL), x, z);
                    highest = highest.max(top);
                }
            }
        }
        // The deepest stone under its water: a handful of cells.
        let deepest = row.under.from + row.under.shares.len().saturating_sub(1) as i32;
        plate.level = plate.level.max(highest.saturating_add(row.clear + deepest));
        plate
    }

    /// The plates of `ground` of `land` whose outline may reach the block column (x, z).
    fn plates_near(&self, land: &Land, ground: usize, x: i32, z: i32) -> Vec<Plate> {
        let seed = land.seed();
        let make = |c: Candidate| {
            // Whole blocks of a world's width: the conversions are exact.
            let [cx, cz] = c.at.map(|v| v.floor() as i32);
            (land.ground_at(cx, cz) == Some(ground)).then(|| self.plate(seed, c))
        };
        (self.plates).around(mix(seed ^ PLATE_SALT), x, z, self.reach, make)
    }

    /// `plate`'s run at the block column (x, z), if its outline holds it.
    fn plate_run(&self, plate: &Plate, cells: &Cells, seed: u64, x: i32, z: i32) -> Option<Run> {
        let row = &self.row.plates;
        let (away, rho) = plate.ellipse(x, z);
        let [bend, wave] = row.bend;
        let edge = 1.0 + bend * fractal(mix(seed ^ plate.seed ^ BEND_SALT), x, z, wave);
        if rho >= edge {
            return None;
        }
        // Along the ray from the centre the edge lies at away · edge / rho.
        let into = if rho > 0.0 {
            away * (edge / rho - 1.0)
        } else {
            plate.b * edge
        };
        let width = f64::from(row.rim.at(mix(seed ^ RIM_SALT), x, z)) * row.slant;
        let under = row.under.at(mix(seed ^ UNDER_SALT), x, z);
        let level = plate.level;
        let (stone, top) = if into >= width {
            let water = Cell {
                kind: WATER_KIND,
                data: 0,
                light: WATER_LIGHT,
            };
            (under, water)
        } else {
            // Within a plate: the conversion is exact.
            ((into.floor() as i32 + 1).min(under), cells.grass)
        };
        // A handful of cells: the conversion is exact.
        let mut run = vec![cells.stone; stone.max(0) as usize];
        run.push(top);
        Some(Run {
            bottom: level - stone.max(0),
            cells: run,
        })
    }
}

impl Plate {
    /// The block column (x, z)'s distance from the centre and its ellipse radius (1 on the edge).
    fn ellipse(&self, x: i32, z: i32) -> (f64, f64) {
        let [cx, cz] = self.centre;
        let (dx, dz) = (f64::from(x) + 0.5 - cx, f64::from(z) + 0.5 - cz);
        let along = dx * self.axis[0] + dz * self.axis[1];
        let across = dz * self.axis[0] - dx * self.axis[1];
        let (u, v) = (along / self.a, across / self.b);
        ((dx * dx + dz * dz).sqrt(), (u * u + v * v).sqrt())
    }
}

impl Shape for Lakes {
    fn column(&self, land: &Land, ground: usize, x: i32, z: i32) -> Vec<(i32, Cell)> {
        let (cells, seed) = (land.cells(ground), land.seed());
        let plates: Vec<Run> = (self.plates_near(land, ground, x, z).iter())
            .filter_map(|plate| self.plate_run(plate, &cells, seed, x, z))
            .collect();
        let mut runs = Vec::with_capacity(plates.len() + 1);
        if let Some(mut low) = self.low(land, &cells, x, z) {
            // Covered by a plate: no grass grows (OBSERVED dirt on 74 % of covered tops).
            if !plates.is_empty()
                && let Some(top) = low.cells.last_mut()
                && *top == cells.grass
            {
                *top = cells.dirt;
            }
            runs.push(low);
        }
        runs.extend(plates);
        stack(runs)
    }

    fn plated(&self, land: &Land, ground: usize, x: i32, z: i32) -> bool {
        let (cells, seed) = (land.cells(ground), land.seed());
        (self.plates_near(land, ground, x, z).iter())
            .any(|plate| self.plate_run(plate, &cells, seed, x, z).is_some())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use libretrv_content::tables::{
        BlockPalette, PaletteEntry, PlaceableItem, PlaceableItems, PlacementMaterial,
    };

    use super::*;
    use crate::adventure::AdventureGround;
    use crate::adventure::pools::LandPools;
    use crate::block::BlockCatalog;
    use crate::columns::ShellTemplate;
    use crate::data::Data;
    use crate::worlds::adventure2::SKYLANDS;
    use crate::worlds::{TierWorld, WorldKey, ZoneLevel};
    use crate::zones::ZoneLayout;

    /// The Cursed Skylands' captured seed (OBSERVED, conn 4 world f4).
    const SEED: u32 = 676_893_758;

    /// The captured world at level 8.
    fn tier_world() -> TierWorld {
        let key = WorldKey::of(SKYLANDS).unwrap();
        TierWorld::adventure2(key, ZoneLevel::new(8).unwrap(), SEED)
    }

    /// Its land and layout.
    fn world() -> (Land, ZoneLayout) {
        let world = tier_world();
        let (recipe, layout) = (world.recipe().unwrap(), world.layout().unwrap());
        (Land::new(&recipe, layout.clone(), u64::from(SEED)), layout)
    }

    /// The first `n` hexes from the centre out whose ground is `ground`, within ring 15 (the
    /// world inside the Abyss).
    fn hexes(land: &Land, ground: usize, n: usize) -> Vec<Hex> {
        (0..=15)
            .flat_map(|ring| Hex::ORIGIN.ring(ring))
            .filter(|&hex| land.ground_of(hex) == Some(ground))
            .take(n)
            .collect()
    }

    /// The least corner and the edge of the square of `reach` round `hex`'s site.
    fn square(layout: &ZoneLayout, hex: Hex, reach: i32) -> ([i32; 2], i32) {
        let [sx, sz] = layout.site(hex).map(|v| v.floor() as i32);
        ([sx - reach, sz - reach], 2 * reach + 1)
    }

    /// The segments of `hex`'s warped outline along the hexes across whose ground is not
    /// `ground`.
    fn foreign_sides(land: &Land, hex: Hex, ground: usize) -> Vec<[[f32; 2]; 2]> {
        let edges = land.layout().warped_edges(hex);
        let mut segments = Vec::new();
        for (k, (points, across)) in edges.iter().enumerate() {
            if across.is_some_and(|other| land.ground_of(other) == Some(ground)) {
                continue;
            }
            let next = edges[(k + 1) % edges.len()].0[0];
            let line: Vec<[f32; 2]> = points.iter().copied().chain([next]).collect();
            segments.extend(line.windows(2).map(|pair| [pair[0], pair[1]]));
        }
        segments
    }

    /// The 4-neighbour steps from the point `p` to beyond the segment from `a` to `b`: its L1
    /// distance to it, up.
    fn steps_to([px, pz]: [f32; 2], [[ax, az], [bx, bz]]: [[f32; 2]; 2]) -> i32 {
        let (dx, dz) = (bx - ax, bz - az);
        let at = |t: f32| (px - ax - t * dx).abs() + (pz - az - t * dz).abs();
        let mut ts = vec![0.0, 1.0];
        ts.extend((dx != 0.0).then(|| (px - ax) / dx));
        ts.extend((dz != 0.0).then(|| (pz - az) / dz));
        let least = ts.into_iter().map(|t| at(t.clamp(0.0, 1.0)));
        least.fold(f32::INFINITY, f32::min).ceil().max(1.0) as i32
    }

    /// Sky plan U6 test 1, the High Lands (zone 7) at the captured seed: by the 4-neighbour
    /// steps into the zone from its border, the land's share within 0.05 of gap-1-4 §2's
    /// 0.59 / 0.61 / 0.61 / 0.57 / 0.55 / 0.49 (+0, +1-3, +4-10, +11-20, +21-30, +31-40); the
    /// stone top S at its ends 79 and 92 on 19.8 and 17.2 % of the grass-topped columns, ± 3
    /// points (OBSERVED, gen-highlands §4). Every third map column each way, 16 columns of each.
    #[test]
    fn the_high_lands_keep_their_share_in_from_the_border() {
        let (land, layout) = world();
        let cells = land.cells(7);
        let ends = [1, 4, 11, 21, 31, 41];
        let want = [0.59, 0.61, 0.61, 0.57, 0.55, 0.49];
        let (mut bands, mut tops) = ([[0.0_f64; 2]; 6], [0.0_f64; 3]);
        let step = 3 * COLUMN_EDGE;
        for hex in hexes(&land, 7, usize::MAX) {
            let sides = foreign_sides(&land, hex, 7);
            let points = layout
                .warped_edges(hex)
                .into_iter()
                .flat_map(|(points, _)| points);
            let (low, high) = points.fold(([f32::MAX; 2], [f32::MIN; 2]), |(low, high), p| {
                (
                    [low[0].min(p[0]), low[1].min(p[1])],
                    [high[0].max(p[0]), high[1].max(p[1])],
                )
            });
            let [lx, lz] = low.map(|v| (v.floor() as i32).div_euclid(step) * step);
            let [hx, hz] = high.map(|v| v.ceil() as i32);
            for ox in (lx..=hx).step_by(step as usize) {
                for oz in (lz..=hz).step_by(step as usize) {
                    for (x, z) in (0..16).map(|n| (ox + 2 + 4 * (n / 4), oz + 2 + 4 * (n % 4))) {
                        if layout.column_hex(x, z) != hex {
                            continue;
                        }
                        let p = layout.column_point(x, z);
                        let d = sides.iter().map(|&side| steps_to(p, side)).min();
                        let column = land.column(x, z);
                        if let Some(band) = d.and_then(|d| ends.iter().position(|&end| d <= end)) {
                            bands[band][0] += 1.0;
                            bands[band][1] += f64::from(u8::from(!column.is_empty()));
                        }
                        let stone = column.iter().rev().find(|(_, cell)| *cell == cells.stone);
                        if column.last().is_some_and(|&(_, cell)| cell == cells.grass)
                            && let Some(&(s, _)) = stone
                        {
                            tops[0] += 1.0;
                            tops[1] += f64::from(u8::from(s == 79));
                            tops[2] += f64::from(u8::from(s == 92));
                        }
                    }
                }
            }
        }
        let shares = bands.map(|[n, held]| held / n);
        assert!(
            (shares.iter().zip(want)).all(|(got, want)| (got - want).abs() <= 0.05),
            "bands {shares:?} of {bands:?}"
        );
        let [n, low, high] = tops;
        assert!(n >= 2_000.0, "{n} grass tops");
        assert!(
            (low / n - 0.198).abs() <= 0.03 && (high / n - 0.172).abs() <= 0.03,
            "S 79 on {}, 92 on {}",
            low / n,
            high / n
        );
    }

    /// The Pearson autocorrelation of `values` (lines of 0 or 1, `None` off the zone) at `lag`,
    /// over the pairs both on it.
    fn autocorrelation(lines: &[Vec<Option<bool>>], lag: usize) -> f64 {
        let pairs: Vec<(f64, f64)> = (lines.iter())
            .flat_map(|line| line.iter().zip(&line[lag..]))
            .filter_map(|(a, b)| Some((f64::from(u8::from((*a)?)), f64::from(u8::from((*b)?)))))
            .collect();
        let n = pairs.len() as f64;
        let (ma, mb) = pairs
            .iter()
            .fold((0.0, 0.0), |(a, b), p| (a + p.0, b + p.1));
        let (ma, mb) = (ma / n, mb / n);
        let (mut cov, mut va, mut vb) = (0.0, 0.0, 0.0);
        for (a, b) in pairs {
            (cov, va, vb) = (
                cov + (a - ma) * (b - mb),
                va + (a - ma).powi(2),
                vb + (b - mb).powi(2),
            );
        }
        cov / (va * vb).sqrt()
    }

    /// Sky plan U6 test 2, the lakes' low ground (zone 6) at the captured seed: on 53.4 % ± 3
    /// points of the zone's columns, its autocorrelation along x and z within 0.07 of .75 / .54
    /// / .14 at 8 / 16 / 32 (OBSERVED, gap-1-5 §5.1, one footprint's), over the 16 hexes nearest
    /// the centre.
    #[test]
    fn the_lakes_low_ground_matches_its_mask() {
        let (land, layout) = world();
        let mut lines: Vec<Vec<Option<bool>>> = Vec::new();
        for hex in hexes(&land, 6, 16) {
            let ([lx, lz], side) = square(&layout, hex, 136);
            let low = |x: i32, z: i32| {
                (land.ground_at(x, z) == Some(6))
                    .then(|| land.column(x, z).first().is_some_and(|&(y, _)| y < 120))
            };
            for k in (0..side).step_by(16) {
                lines.push((0..side).map(|i| low(lx + i, lz + k)).collect());
                lines.push((0..side).map(|j| low(lx + k, lz + j)).collect());
            }
        }
        let held: Vec<bool> = lines.iter().flatten().filter_map(|&v| v).collect();
        let share = held.iter().filter(|&&v| v).count() as f64 / held.len() as f64;
        assert!(held.len() >= 20_000, "{} columns", held.len());
        assert!((share - 0.534).abs() <= 0.03, "low ground on {share}");
        let ac = [8, 16, 32].map(|lag| autocorrelation(&lines, lag));
        assert!(
            (ac.iter().zip([0.75, 0.54, 0.14])).all(|(got, want)| (got - want).abs() <= 0.07),
            "autocorrelation {ac:?}"
        );
    }

    /// The lakes' low ground runs on to its edge (OBSERVED, gen-highlands_lakes §5-§6: the edge
    /// stone to its top, the top rising 2.17 over the ten columns in): within 5 of the edge, steps
    /// of 2 or more between 4-neighbour tops on 8 % of the pairs at most (the capture's 1-4 %), and
    /// stone over 92 somewhere at the edge. Every 8th line of the 8 hexes nearest the centre.
    #[test]
    fn the_lakes_tops_run_on_to_their_edges() {
        let (land, layout) = world();
        let lakes = Lakes::new(&WorldKey::of(SKYLANDS).unwrap().file().ground);
        let cells = land.cells(6);
        let (mut pairs, mut steep, mut over) = (0_u32, 0_u32, 0);
        for hex in hexes(&land, 6, 8) {
            let ([lx, lz], side) = square(&layout, hex, 136);
            let at = |x: i32, z: i32| {
                let d = lakes.isles.edge(&land, x, z)?;
                (land.ground_at(x, z) == Some(6))
                    .then(|| lakes.low(&land, &cells, x, z))
                    .flatten()
                    .map(|run| (d, run))
            };
            for k in (0..side).step_by(8) {
                let line: Vec<_> = (0..side).map(|i| at(lx + i, lz + k)).collect();
                for pair in line.windows(2) {
                    if let [Some((a, one)), Some((b, other))] = pair
                        && a.min(*b) <= 5.0
                    {
                        pairs += 1;
                        steep += u32::from(one.top().abs_diff(other.top()) >= 2);
                    }
                }
                over += (line.iter().flatten())
                    .filter(|(d, run)| {
                        *d < 1.5 && run.top() > 92 && run.cells.last() == Some(&cells.stone)
                    })
                    .count();
            }
        }
        assert!(pairs >= 2_000, "{pairs} pairs");
        let share = f64::from(steep) / f64::from(pairs);
        assert!(
            share <= 0.08 && over > 0,
            "steps of 2+ on {share:.3}, {over} edge stone over 92"
        );
    }

    /// A catalog of the water pools' five families (each a made-up placed item).
    fn pool_catalog() -> BlockCatalog {
        let paths = ["mix", "coral", "frog", "slug", "shark_rare"]
            .map(|family| format!("placeable/fishingpools/water/normal_{family}"));
        let items = PlaceableItems {
            items: (paths.iter())
                .map(|path| PlaceableItem {
                    path: path.clone(),
                    material: PlacementMaterial {
                        block_type: 179,
                        flags: 0,
                        value: 0,
                    },
                    places: None,
                })
                .collect(),
        };
        let bodies: Vec<Vec<u8>> = (paths.iter())
            .map(|path| crate::adventure::decorations::prefab_body(path))
            .collect();
        let palette = BlockPalette {
            entries: vec![PaletteEntry {
                index: 0,
                path: "blocks/stone".to_owned(),
                block_type: None,
                flags: None,
                value: None,
                raw: [Some(0), Some(0), Some(0)],
            }],
        };
        let blocks = BlockCatalog::from_palette(&palette).unwrap();
        let blocks = blocks.with_items(&items).unwrap();
        let bodied = paths.iter().zip(&bodies).map(|(p, b)| (p.as_str(), &b[..]));
        blocks.with_bodies(bodied, &items).unwrap()
    }

    /// Sky plan U6 test 3, the lakes' pond plates at the captured seed: one a 7,600 zone-6
    /// columns ± 30 % (OBSERVED 1.31 a 10,000, 4 plates); still water on 74-84 % of the
    /// columns of a plate wholly in the zone, the rest its grass rim at the water's level
    /// (OBSERVED 79 %, gen-highlands_lakes §7), plated (no ore seeds there); and at least one fishing pool in their water,
    /// at its level with air over it (U14's hook).
    #[test]
    fn the_lakes_hold_pond_plates_with_pools() {
        let (land, layout) = world();
        let lakes = Lakes::new(&WorldKey::of(SKYLANDS).unwrap().file().ground);
        let hexes = hexes(&land, 6, 16);
        let (mut columns, mut plates) = (0.0, HashMap::new());
        for &hex in &hexes {
            let ([lx, lz], side) = square(&layout, hex, 136);
            let ours = |x: i32, z: i32| {
                let square = |v: i32, low: i32| (low..low + side).contains(&v);
                square(x, lx) && square(z, lz) && layout.column_hex(x, z) == hex
            };
            for i in (0..side).step_by(4) {
                for j in (0..side).step_by(4) {
                    if ours(lx + i, lz + j) {
                        columns += 16.0;
                    }
                }
            }
            for i in (0..side).step_by(64) {
                for j in (0..side).step_by(64) {
                    for plate in lakes.plates_near(&land, 6, lx + i, lz + j) {
                        let [cx, cz] = plate.centre.map(|v| v.floor() as i32);
                        if ours(cx, cz) {
                            plates.insert(plate.seed, plate);
                        }
                    }
                }
            }
        }
        let density = plates.len() as f64 / columns * 10_000.0;
        assert!(
            (density - 1.31).abs() <= 0.4,
            "{} plates, {density} a 10,000",
            plates.len()
        );
        let water = |x: i32, y: i32, z: i32| {
            land.column(x, z)
                .iter()
                .find(|&&(at, _)| at == y)
                .map(|(_, c)| c.kind == WATER_KIND)
        };
        let (mut wet, mut rim, mut whole) = (0.0, 0.0, Vec::new());
        let mut sorted: Vec<&Plate> = plates.values().collect();
        sorted.sort_unstable_by_key(|plate| plate.seed);
        for plate in sorted.into_iter().take(40) {
            let [cx, cz] = plate.centre.map(|v| v.floor() as i32);
            let reach = (plate.a * 1.2).ceil() as i32;
            let span = || (-reach..=reach).step_by(2);
            let inside = span()
                .flat_map(|dx| span().map(move |dz| (cx + dx, cz + dz)))
                .filter(|&(x, z)| plate.ellipse(x, z).1 < 1.2);
            let inside: Vec<(i32, i32)> = inside.collect();
            if inside.iter().any(|&(x, z)| land.ground_at(x, z) != Some(6)) {
                continue;
            }
            whole.push(*plate);
            for (x, z) in inside {
                match water(x, plate.level, z) {
                    Some(true) => wet += 1.0,
                    Some(false) => {
                        rim += 1.0;
                        assert!(land.plated(x, z), "an unplated rim at {x}, {z}");
                    }
                    None => {}
                }
            }
        }
        assert!(whole.len() >= 10, "{} whole plates", whole.len());
        let share = wet / (wet + rim);
        assert!((0.74..=0.84).contains(&share), "water on {share}");
        let ground = AdventureGround::new(tier_world(), ShellTemplate::blank()).unwrap();
        let ground = ground.with_pools(LandPools::of(Data::builtin(), &pool_catalog()));
        let mut pools = 0;
        for plate in &whole {
            let [cx, cz] = plate.centre.map(|v| v.floor() as i32);
            let reach = plate.a.ceil() as i32;
            for pool in ground.pools_in([cx - reach, cz - reach], [cx + reach, cz + reach]) {
                let [x, y, z] = pool.at;
                let stone = land.cells(6).stone.kind;
                assert!(plates.values().any(|p| p.level == y), "{:?}", pool.at);
                assert_eq!(ground.cell(x, y - 1, z).kind, stone, "{:?}", pool.at);
                assert_eq!(ground.cell(x, y, z).kind, 179, "{:?}", pool.at);
                assert_eq!(ground.cell(x, y + 1, z).kind, 0, "{:?}", pool.at);
                pools += 1;
            }
        }
        assert!(pools >= 1, "no pool on {} plates", whole.len());
    }
}
