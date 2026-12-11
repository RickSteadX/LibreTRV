//! Biome dressing (D1b; plan §D1b, gap-2-5, gap-2-12 §1, worldgen-biomes §6): what a tier's
//! region holds over its rooms, chosen by its biome's own row (`data/delves/biomes/<key>.yaml`)
//! and the rules every row shares (data/delves/dressing.yaml). Each biome is its own: its chunk
//! colour and tint range, its tag lights and hangers, its liquid pair and value bits, its ore
//! extras, its decor and its own passes (Neon's recoloured dirt, FaeWild's vine curtains). A
//! region is dressed once, when it is made, from the run's seed and its number alone:
//! 1. the kept spans of each block ([`spans`]);
//! 2. the slots: a tag-11 cell a tag light or a particle, a tag-10 cell its still liquid, a
//!    tag-9 cell a hanger grown down from it (the row's colours; ours the shape), or one of the
//!    archive's stalactites where the biome has them (D1c), and a castle room's plugin slot one
//!    of the archive's set pieces;
//! 3. the liquid flowed from its sources ([`liquid`]);
//! 4. the ores in the dirt ([`ores`]) and the row's passes;
//! 5. the coins on span ends ([`coins`]), then the row's decor on span ends by its mount;
//! 6. the light: each emitter's word (a colour's R, G, B nibbles over the sky's), the sky's 15
//!    straight down an open shaft, and less 1 a nibble a step through open cells (OBSERVED: the
//!    word R<<12 | G<<8 | B<<4 | sky; 53-73 % of cave air 0).
//!
//! The chevron markers stand over the dressing. Every column of the region carries the colour
//! and a tint of the row's ranges, value noise over the chunks' corners (ours the noise; OBSERVED
//! the ranges, each height level drawn on its own).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use libretrv_content::kiwi::{Anchor, Cell};
use serde::Deserialize;

use super::coins::{self, Coin, CoinRow, CoinRules};
use super::liquid::{self, FlowRules, LiquidRow, Sheet};
use super::ores::{self, OreRow, OreRules};
use super::spans::{self, Span, SpanRules, VOID};
use super::templates::{EDGE, Face, Slot, Stamp};
use super::{DelveGround, Dice, Mark, Region, hash};
use crate::delves::DelveData;
use crate::delves::plan::{PlanData, Plans, Run};

/// data/delves/dressing.yaml: what every biome's dressing shares. Its file holds each value's
/// source.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct DressingData {
    pub src: String,
    pub spans: SpanRules,
    pub coins: CoinRules,
    pub ores: OreRules,
    pub liquid: FlowRules,
    pub taglights: Taglights,
    pub light: LightRules,
    pub tint_wave: f64,
    pub empty_body: Vec<u16>,
    pub wall_rotation: u32,
}

/// dressing.yaml `taglights`: their kind, prefab stem and colour by name.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Taglights {
    pub kind: u16,
    pub prefab: String,
    pub colours: Vec<(String, u32)>,
}

/// dressing.yaml `light`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct LightRules {
    pub through: Vec<u16>,
    pub sky: u16,
}

/// One biome's dressing, `data/delves/biomes/<key>.yaml`. Its file holds each value's source.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct BiomeRow {
    pub src: String,
    pub key: String,
    pub dressing: Dressed,
    #[serde(default)]
    pub twin: Option<String>,
    pub colour: u32,
    pub tint: [[f64; 2]; 2],
    pub liquid: LiquidRow,
    pub ornaments: Ornaments,
    pub sources: f64,
    pub lights: Lights,
    #[serde(default)]
    pub ores: OreRow,
    #[serde(default)]
    pub decor: Vec<Item>,
    #[serde(default)]
    pub passes: Vec<Pass>,
    #[serde(default)]
    pub coins: Option<CoinRow>,
}

/// Whether a row is the capture's or ours.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dressed {
    /// Read off the capture's tiers.
    Observed,
    /// Ours, on its `twin`'s ranges (gap-2-5 §3-4).
    Placeholder,
}

/// A row's `ornaments`: the tag-9 hangers.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Ornaments {
    pub fill: f64,
    pub size: [u32; 2],
    #[serde(default)]
    pub hangers: Vec<Hanger>,
}

/// A hanger: its cells drawn from its parts.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Hanger {
    pub weight: f64,
    pub parts: Vec<Part>,
}

/// A hanger's part: a kind, its colours, rotation and high bits.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Part {
    pub kind: u16,
    pub colours: Vec<u32>,
    #[serde(default)]
    pub rot: u32,
    #[serde(default)]
    pub high: u32,
}

/// A row's `lights`: the tag-11 picks.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Lights {
    pub fill: f64,
    pub pick: Vec<LightPick>,
}

/// A tag-11 pick: a tag light by colour name, or a particle (its kind and prefab).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct LightPick {
    #[serde(default)]
    pub taglight: Option<String>,
    #[serde(default)]
    pub kind: Option<u16>,
    #[serde(default)]
    pub prefab: Option<String>,
    pub weight: f64,
}

/// Where a decor item stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mount {
    /// A vertical span's bottom end; a stack rises from it.
    Floor,
    /// A vertical span's top end; a stack hangs from it.
    Ceiling,
    /// A horizontal span's end; a stack hangs from it.
    Wall,
    /// Any span end.
    End,
}

/// A decor item of a row: `n` cells (stacks for a stack) a tier, each at a span end of its mount.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Item {
    pub at: Mount,
    pub kind: u16,
    #[serde(default)]
    pub value: u32,
    #[serde(default)]
    pub rot: u32,
    #[serde(default)]
    pub high: u32,
    #[serde(default)]
    pub glow: bool,
    #[serde(default)]
    pub prefab: Option<String>,
    #[serde(default)]
    pub plant: Option<String>,
    #[serde(default)]
    pub stack: Vec<String>,
    #[serde(default)]
    pub mids: [u32; 2],
    #[serde(default)]
    pub ring: bool,
    pub n: u32,
}

/// A row's own pass.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[allow(missing_docs)]
#[serde(tag = "pass", rename_all = "snake_case", deny_unknown_fields)]
pub enum Pass {
    /// `share` of the cells of `kind` take the data `value` (Neon's dirt value 7).
    Recolour { kind: u16, value: u32, share: f64 },
    /// `chains` chains of `kind` hang down a wall, `length` cells each at most, a `ceiling` share of
    /// them from the wall's top under the ceiling, each facing away from its wall and each cell a
    /// value drawn by weight (FaeWild's vines, kind 34 224/225).
    Curtain {
        kind: u16,
        values: Vec<(u32, f64)>,
        high: u32,
        chains: u32,
        length: [u32; 2],
        ceiling: f64,
    },
}

impl DressingData {
    /// The cell light colour of the tag light `name`.
    #[must_use]
    pub fn taglight(&self, name: &str) -> Option<u32> {
        (self.taglights.colours.iter())
            .find(|(n, _)| n == name)
            .map(|&(_, c)| c)
    }
}

/// What a tier's dressing needs of its plan: its biome, zone level and whether it is a vault.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TierLook {
    /// Its biome's key.
    pub biome: String,
    /// Its zone level.
    pub level: u32,
    /// Whether it is a vault tier.
    pub vault: bool,
}

/// Region n's tier look (D2 plugs its plans in; [`DelveGround::with_tiers`]).
pub type Tiers = Arc<dyn Fn(u32) -> TierLook + Send + Sync>;

/// Region n's tier look from tier n's plan (plan.yaml): the ground's [`Tiers`] of `run`, its
/// plans drawn as the world's own are.
#[must_use]
pub fn tiers(data: &'static PlanData, run: Run) -> Tiers {
    let plans = Mutex::new(Plans::new(run));
    Arc::new(move |n| {
        let mut plans = plans.lock().unwrap_or_else(PoisonError::into_inner);
        let plan = plans.get(data, n);
        TierLook {
            biome: plan.biome.clone(),
            level: plan.level,
            vault: plan.vault,
        }
    })
}

/// The row of `key`, else the first observed row (logged once a key).
fn row_of(key: &str) -> &'static BiomeRow {
    static NOTED: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    let rows = &DelveData::builtin().biomes;
    let row = rows.iter().find(|row| row.key == key);
    let noted = NOTED.get_or_init(|| Mutex::new(Vec::new()));
    let mut noted = noted.lock().unwrap_or_else(PoisonError::into_inner);
    if !noted.iter().any(|k| k == key) {
        noted.push(key.to_owned());
        match row {
            Some(row) if row.dressing == Dressed::Placeholder => tracing::info!(
                biome = key,
                twin = row.twin.as_deref().unwrap_or(""),
                "a delve tier is dressed by a placeholder row (data/delves/biomes)"
            ),
            Some(_) => {}
            None => tracing::warn!(
                biome = key,
                "a delve biome has no row: dressed as the first"
            ),
        }
    }
    row.or_else(|| rows.first())
        .expect("data/delves/biomes holds a row")
}

/// A column's share of a dressing: its cells over the rooms', their light, its span anchors.
#[derive(Debug, Default)]
pub(crate) struct ColumnDress {
    /// The dressed cells, with a body where they carry one.
    pub(crate) cells: HashMap<[i32; 3], Mark>,
    /// The light words of its open cells in the blocks, where not 0, by [`local`] key, sorted
    /// (a tier's ~0.6-1.2 million lit cells kept in 4 bytes each).
    pub(crate) light: Vec<(u16, u16)>,
    /// Its span anchors, in its order.
    pub(crate) anchors: Vec<Anchor>,
}

impl ColumnDress {
    /// The light word of its cell `p` in a block (0 where none is kept).
    pub(crate) fn light_at(&self, p: [i32; 3]) -> u16 {
        let key = local(p);
        (self.light.binary_search_by_key(&key, |&(k, _)| k)).map_or(0, |i| self.light[i].1)
    }
}

/// The key of the cell `p` in its column: y, z and x (each within its column) in 8, 4 and 4
/// bits.
fn local([x, y, z]: [i32; 3]) -> u16 {
    // y is 0 to 255 and x, z 0 to 15 within the column: the conversions are exact.
    (y.clamp(0, 255) as u16) << 8 | (z.rem_euclid(16) as u16) << 4 | x.rem_euclid(16) as u16
}

/// A game object a stamp stands (D1c: a castle plugin's chest, workbench or merchant): its prefab,
/// its cell, and its quarter turns as a blueprint anchor holds them
/// ([`libretrv_content::blueprint::anchor_object_turns`] gives its facing).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroundObject {
    /// Its prefab path.
    pub prefab: String,
    /// Its cell.
    pub at: [i32; 3],
    /// Its quarter turns.
    pub turns: u8,
}

/// A region's dressing ([`DelveGround::dressing`]).
#[derive(Debug)]
pub struct Dressing {
    /// The tier it dresses.
    pub look: TierLook,
    /// The game objects its stamps stand, for the host to place.
    pub objects: Vec<GroundObject>,
    /// By map column origin.
    pub(crate) columns: HashMap<[i32; 2], ColumnDress>,
    /// The coins, in the order they were placed.
    pub coins: Vec<Coin>,
    /// The kept spans of each block, chain order: (vertical, horizontal).
    pub spans: Vec<(Vec<Span>, Vec<Span>)>,
    /// The flowing cells its sources laid.
    pub flowed: usize,
    colour: u32,
    tint: [[f64; 2]; 2],
    seed: u64,
    wave: f64,
}

impl Dressing {
    /// The dressed cell at `p`, if dressed.
    pub(crate) fn cell(&self, p: [i32; 3]) -> Option<&Mark> {
        let origin = crate::columns::column_origin(p[0], p[2]);
        self.columns.get(&origin)?.cells.get(&p)
    }

    /// The light word at `p` in a block.
    pub(crate) fn light(&self, p: [i32; 3]) -> u16 {
        let origin = crate::columns::column_origin(p[0], p[2]);
        self.columns
            .get(&origin)
            .map_or(0, |column| column.light_at(p))
    }

    /// Chunk `k` of the column at `origin`: its sixteen tint floats (the first field at its 8
    /// corners, then the second, [`crate::worldgen::TintField`]'s order) and its colour varint.
    pub(crate) fn chunk(&self, origin: [i32; 2], k: usize) -> ([f32; 16], u32) {
        let edge = crate::columns::COLUMN_EDGE;
        let (cx, cz) = (origin[0].div_euclid(edge), origin[1].div_euclid(edge));
        let mut floats = [0f32; 16];
        for corner in 0..8 {
            let (bx, by, bz) = ((corner >> 2) & 1, (corner >> 1) & 1, corner & 1);
            let y = (k + by) as u64;
            for (field, [low, high]) in self.tint.iter().enumerate() {
                let seed = hash(&[self.seed, field as u64, y]);
                let x = f64::from(cx + bx as i32);
                let z = f64::from(cz + bz as i32);
                let t = 0.5 + 0.5 * crate::worldgen::value_noise(seed, 0, x, z, self.wave);
                // In the row's range: the conversion keeps a value in 0 to 1.
                floats[field * 8 + corner] = (low + (high - low) * t) as f32;
            }
        }
        (floats, self.colour << 8)
    }
}

impl Region {
    /// Whether `p` lies in one of its blocks.
    pub(crate) fn boxed(&self, [x, y, z]: [i32; 3]) -> bool {
        let first = &self.placements[0];
        let x0 = first.origin[0] - first.cell[0] * EDGE;
        let cell = [
            (x - x0).div_euclid(EDGE),
            y.div_euclid(EDGE),
            z.div_euclid(EDGE),
        ];
        self.placements
            .iter()
            .any(|placement| placement.cell == cell)
    }
}

/// The cells per block.
const BLOCK: usize = (EDGE * EDGE * EDGE) as usize;

/// The cell past face `d` (+x, −x, +y, −y, +z, −z) of `p`.
fn step([x, y, z]: [i32; 3], d: usize) -> [i32; 3] {
    match d {
        0 => [x + 1, y, z],
        1 => [x - 1, y, z],
        2 => [x, y + 1, z],
        3 => [x, y - 1, z],
        4 => [x, y, z + 1],
        _ => [x, y, z - 1],
    }
}

/// The quarter turn (wire bits 27-28) of a cell that faces away from its wall `wall` (OBSERVED,
/// every wall decor of the capture's 10 tiers: a wall at +x turns it 3, at −x 1, at +z 2, at −z 0,
/// the turn of the face it looks to, [`Face::dir`]).
fn facing(wall: Face) -> u32 {
    wall.opposite().dir().unwrap_or(0)
}

/// The kinds of a region's blocks, by block and cell: the rooms', the markers' and then the
/// dressing's as it is laid.
struct Grid {
    x0: i32,
    /// Each grid cell's block plus 1 (0 for none), over the blocks' bounds `low` and `size`.
    table: Vec<u8>,
    low: [i32; 3],
    size: [i32; 3],
    origins: Vec<[i32; 3]>,
    kinds: Vec<Vec<u16>>,
}

impl Grid {
    /// The grid of `region` of `ground`.
    fn of(ground: &DelveGround, region: &Region) -> Self {
        let first = &region.placements[0];
        let x0 = first.origin[0] - first.cell[0] * EDGE;
        let filler = &ground.data.filler;
        let origins: Vec<[i32; 3]> = region.placements.iter().map(|p| p.origin).collect();
        // A cell no room writes is the void: neither the cave nor solid.
        let kinds = (origins.iter())
            .map(|o| {
                let mut kinds = vec![VOID; BLOCK];
                for ly in 0..EDGE {
                    if o[1] + ly < filler.stone_below {
                        let at = (ly * EDGE * EDGE) as usize;
                        kinds[at..at + (EDGE * EDGE) as usize].fill(filler.stone);
                    }
                }
                kinds
            })
            .collect();
        let cells = || region.placements.iter().map(|p| p.cell);
        let low: [i32; 3] = std::array::from_fn(|a| cells().map(|c| c[a]).min().unwrap_or(0));
        let high: [i32; 3] = std::array::from_fn(|a| cells().map(|c| c[a]).max().unwrap_or(0));
        let size: [i32; 3] = std::array::from_fn(|a| high[a] - low[a] + 1);
        let mut table = vec![0u8; size.iter().product::<i32>().max(0) as usize];
        for (b, placement) in region.placements.iter().enumerate() {
            let c: [i32; 3] = std::array::from_fn(|a| placement.cell[a] - low[a]);
            // A region holds 14 blocks: the conversions are exact.
            table[((c[1] * size[2] + c[2]) * size[0] + c[0]) as usize] = (b + 1) as u8;
        }
        let mut grid = Self {
            x0,
            table,
            low,
            size,
            origins,
            kinds,
        };
        // As Placement::cell_at, in the chain's order: a column's turn is the same at every height.
        let e = EDGE as usize;
        for (own, placement) in region.placements.iter().enumerate() {
            let [px, py, pz] = placement.origin;
            for z in pz - 1..=pz + EDGE {
                for x in px - 1..=px + EDGE {
                    let [fx, _, fz] = placement.orient.unplace([x - px, 0, z - pz]);
                    let inner = (0..EDGE).contains(&(x - px)) && (0..EDGE).contains(&(z - pz));
                    for y in py - 1..=py + EDGE {
                        // Its own block's cells by index, its margin's by the grid.
                        let slot = if inner && (0..EDGE).contains(&(y - py)) {
                            // Within the block: each offset is 0 to 63.
                            let (lx, ly, lz) =
                                ((x - px) as usize, (y - py) as usize, (z - pz) as usize);
                            Some((own, (ly * e + lz) * e + lx))
                        } else {
                            grid.slot([x, y, z])
                        };
                        if let Some((b, i)) = slot
                            && let Some((kind, _)) = placement.template.cell([fx, y - py, fz])
                        {
                            grid.kinds[b][i] = kind;
                        }
                    }
                }
            }
        }
        for (&p, (cell, _)) in &region.marks {
            grid.set(p, cell.kind);
        }
        grid
    }

    /// The block and cell index of `p`.
    fn slot(&self, [x, y, z]: [i32; 3]) -> Option<(usize, usize)> {
        let cell = [
            (x - self.x0).div_euclid(EDGE) - self.low[0],
            y.div_euclid(EDGE) - self.low[1],
            z.div_euclid(EDGE) - self.low[2],
        ];
        if (0..3).any(|a| cell[a] < 0 || cell[a] >= self.size[a]) {
            return None;
        }
        // Within the bounds: the index is not negative.
        let at = (cell[1] * self.size[2] + cell[2]) * self.size[0] + cell[0];
        let b = usize::from(self.table[at as usize].checked_sub(1)?);
        let [ox, oy, oz] = self.origins[b];
        // Within the block: each offset is 0 to 63.
        let (lx, ly, lz) = ((x - ox) as usize, (y - oy) as usize, (z - oz) as usize);
        Some((b, (ly * EDGE as usize + lz) * EDGE as usize + lx))
    }

    /// The cell of block `b` at index `i`.
    fn at(&self, b: usize, i: usize) -> [i32; 3] {
        let e = EDGE as usize;
        let [ox, oy, oz] = self.origins[b];
        // Below 64 each: the conversions are exact.
        [
            ox + (i % e) as i32,
            oy + (i / (e * e)) as i32,
            oz + (i / e % e) as i32,
        ]
    }

    /// The block and index of the cell past face `d` (+x, −x, +y, −y, +z, −z) of block `b`'s cell
    /// `i`: within the block by index, else by the grid; `None` outside the blocks.
    fn next(&self, b: usize, i: usize, d: usize) -> Option<(usize, usize)> {
        let e = EDGE as usize;
        let ee = e * e;
        let (lx, lz, ly) = (i % e, i / e % e, i / ee);
        match d {
            0 if lx + 1 < e => Some((b, i + 1)),
            1 if lx > 0 => Some((b, i - 1)),
            2 if ly + 1 < e => Some((b, i + ee)),
            3 if ly > 0 => Some((b, i - ee)),
            4 if lz + 1 < e => Some((b, i + e)),
            5 if lz > 0 => Some((b, i - e)),
            _ => self.slot(step(self.at(b, i), d)),
        }
    }

    /// The cells of `host` within `most` face steps of an open cell (`open` of its kind), by
    /// depth: the first list those beside an open cell, the next those beside the first, each
    /// step through `host` alone.
    fn depths(&self, host: u16, open: impl Fn(u16) -> bool, most: usize) -> Vec<Vec<[i32; 3]>> {
        let mut seen: Vec<Vec<bool>> = self.kinds.iter().map(|k| vec![false; k.len()]).collect();
        let mut ring: Vec<(usize, usize)> = Vec::new();
        for (b, kinds) in self.kinds.iter().enumerate() {
            for (i, &kind) in kinds.iter().enumerate() {
                let beside = |d| (self.next(b, i, d)).is_some_and(|(c, j)| open(self.kinds[c][j]));
                if kind == host && (0..6).any(beside) {
                    seen[b][i] = true;
                    ring.push((b, i));
                }
            }
        }
        let mut out = Vec::with_capacity(most);
        while !ring.is_empty() && out.len() < most {
            let mut next = Vec::new();
            for &(b, i) in &ring {
                for d in 0..6 {
                    if let Some((c, j)) = self.next(b, i, d)
                        && self.kinds[c][j] == host
                        && !seen[c][j]
                    {
                        seen[c][j] = true;
                        next.push((c, j));
                    }
                }
            }
            out.push(ring.iter().map(|&(b, i)| self.at(b, i)).collect());
            ring = next;
        }
        out
    }

    fn get(&self, p: [i32; 3]) -> Option<u16> {
        self.slot(p).map(|(b, i)| self.kinds[b][i])
    }

    fn set(&mut self, p: [i32; 3], kind: u16) {
        if let Some((b, i)) = self.slot(p) {
            self.kinds[b][i] = kind;
        }
    }

    fn air(&self, p: [i32; 3]) -> bool {
        self.get(p) == Some(0)
    }

    /// The cells of `kind` in its blocks.
    fn count(&self, kind: u16) -> usize {
        self.kinds.iter().flatten().filter(|&&k| k == kind).count()
    }

    /// A cell of `kind` drawn at random; `None` after many misses.
    fn draw(&self, kind: u16, dice: &mut Dice) -> Option<[i32; 3]> {
        for _ in 0..4096 {
            let b = dice.below(self.kinds.len() as u64) as usize;
            let i = dice.below(BLOCK as u64) as usize;
            if self.kinds[b][i] == kind {
                return Some(self.at(b, i));
            }
        }
        None
    }
}

/// A region's dressing as it is laid.
struct Laying<'a> {
    ground: &'a DelveGround,
    region: &'a Region,
    data: &'a DressingData,
    grid: Grid,
    cells: HashMap<[i32; 3], Mark>,
    /// Cells that give light, with their word.
    glows: Vec<([i32; 3], u16)>,
    /// The kinds a wall is not, past air and the void: the row's liquid and the kinds light
    /// passes (the decor's among them).
    open: Vec<u16>,
    dice: Dice,
}

impl Laying<'_> {
    /// The kind at `p`: its block's, else the region's rooms' or the filler's ([`VOID`] where
    /// nothing is written).
    fn kind(&self, p: [i32; 3]) -> u16 {
        self.grid.get(p).unwrap_or_else(|| {
            let filler = &self.ground.data.filler;
            match self.region.shown(p, &self.ground.data) {
                Some(cell) => cell.kind,
                None if p[1] < filler.stone_below => filler.stone,
                None => VOID,
            }
        })
    }

    /// Whether the cell at `p` is solid: neither cave air nor the void.
    fn solid(&self, p: [i32; 3]) -> bool {
        spans::solid(self.kind(p))
    }

    /// Whether a cell of `kind` is a wall: solid, not liquid, nothing light passes (no decor).
    fn wall(&self, kind: u16) -> bool {
        spans::solid(kind) && !self.open.contains(&kind)
    }

    /// The faces of the walls beside `p` along x and z.
    fn walls(&self, p: [i32; 3]) -> Vec<Face> {
        (Face::SIDES.into_iter())
            .filter(|face| {
                let [dx, _, dz] = face.step();
                self.wall(self.kind([p[0] + dx, p[1], p[2] + dz]))
            })
            .collect()
    }

    /// Random bits 27-28.
    fn bits(&mut self) -> u32 {
        (self.dice.below(4) as u32) << 27
    }

    /// Lays `cell` at `p`, with `body`, giving light `glow` when not 0.
    fn put(&mut self, p: [i32; 3], kind: u16, data: u32, body: Option<Arc<[u8]>>, glow: u16) {
        self.grid.set(p, kind);
        self.cells.insert(
            p,
            (
                Cell {
                    kind,
                    data,
                    light: 0,
                },
                body,
            ),
        );
        if glow != 0 {
            self.glows.push((p, glow));
        }
    }

    /// The body of a cell of `kind` naming `prefab` or `plant`: none, else empty for the kinds
    /// that carry one.
    fn body(&self, kind: u16, prefab: Option<&str>, plant: Option<&str>) -> Option<Arc<[u8]>> {
        if let Some(prefab) = prefab {
            let mut body = record(0x68, &format!("placeable/{prefab}"));
            body.push(0x1E);
            return Some(Arc::from(body));
        }
        if let Some(plant) = plant {
            let body = crate::adventure::decorations::prefab_body(&format!("plant/{plant}"));
            return Some(Arc::from(body));
        }
        self.data
            .empty_body
            .contains(&kind)
            .then(|| Arc::from(&[0x1Eu8][..]))
    }

    /// `stamp` turned `turns` quarters (the client's turn, [`crate::dungeons::turn`]) about the
    /// cell `at`, never mirrored: its blocks over air, dirt and the void but never over a kind
    /// stamps keep, its carves as air, every cell's bits 27-28 turned with it (as a kit's stamp
    /// turns them), bit 29 on the kinds `high`; its objects pushed to `objects`, turned with it.
    fn stamp(
        &mut self,
        stamp: &Stamp,
        turns: u8,
        at: [i32; 3],
        high: &[u16],
        objects: &mut Vec<GroundObject>,
    ) {
        let place = |o: [i32; 3]| [at[0] + o[0], at[1] + o[1], at[2] + o[2]];
        let keeps = &DelveData::builtin().rooms.keeps;
        let turn_bits = |word: u32, by: u8| {
            let t = ((word >> 27) + u32::from(by)) & 3;
            (word & !(3 << 27)) | t << 27
        };
        for (offset, cell, body) in &stamp.cells {
            let p = place(crate::dungeons::turn(*offset, turns));
            let Some(kind) = self.grid.get(p) else {
                continue;
            };
            if keeps.contains(&kind) {
                continue;
            }
            match cell {
                None => self.put(p, 0, 0, None, 0),
                Some((kind, word)) => {
                    let mut word = turn_bits(*word, turns);
                    if high.contains(kind) {
                        word |= 1 << 29;
                    }
                    self.put(p, *kind, word, body.clone(), 0);
                }
            }
        }
        for (offset, prefab, own) in &stamp.objects {
            objects.push(GroundObject {
                prefab: prefab.clone(),
                at: place(crate::dungeons::turn(*offset, turns)),
                turns: (own + turns) & 3,
            });
        }
    }

    /// A hanger of `row` grown down from the tag-9 cell `at`.
    fn hang(&mut self, at: [i32; 3], row: &BiomeRow) {
        let ornaments = &row.ornaments;
        let weights: Vec<((), f64)> = ornaments.hangers.iter().map(|h| ((), h.weight)).collect();
        let Some(k) = self.dice.weighted(&weights) else {
            return;
        };
        let hanger = &ornaments.hangers[k];
        let [low, high] = ornaments.size;
        let size = low + self.dice.below(u64::from(high.saturating_sub(low)) + 1) as u32;
        let bits = self.bits();
        let mut cells = vec![at];
        let mut tries = 0;
        while (cells.len() as u32) < size && tries < size * 8 {
            tries += 1;
            let from = cells[self.dice.below(cells.len() as u64) as usize];
            let next = match self.dice.below(5) {
                0 | 1 => [from[0], from[1] - 1, from[2]],
                2 => [from[0] + 1, from[1], from[2]],
                3 => [from[0] - 1, from[1], from[2]],
                _ => [
                    from[0],
                    from[1],
                    from[2] + if self.dice.below(2) == 0 { 1 } else { -1 },
                ],
            };
            // Near its slot, and held by a cell above it.
            let near = (next[0] - at[0]).abs() <= 2 && (next[2] - at[2]).abs() <= 2;
            let above = [next[0], next[1] + 1, next[2]];
            let held = cells.contains(&above) || self.solid(above);
            if near && held && self.grid.air(next) && !cells.contains(&next) {
                cells.push(next);
            }
        }
        for p in cells {
            let part = &hanger.parts[self.dice.below(hanger.parts.len() as u64) as usize];
            let colour = part.colours[self.dice.below(part.colours.len() as u64) as usize];
            let data = colour | part.rot << 24 | bits | part.high << 29;
            self.put(p, part.kind, data, None, 0);
        }
    }

    /// The tag-11 pick of `row` at `at`.
    fn light_slot(&mut self, at: [i32; 3], row: &BiomeRow) {
        let weights: Vec<((), f64)> = row.lights.pick.iter().map(|l| ((), l.weight)).collect();
        let Some(k) = self.dice.weighted(&weights) else {
            return;
        };
        let pick = &row.lights.pick[k];
        let bits = self.bits();
        if let Some(name) = &pick.taglight {
            let colour = self.data.taglight(name).unwrap_or(0);
            let kind = self.data.taglights.kind;
            let prefab = format!("{}{name}", self.data.taglights.prefab);
            let body = self.body(kind, Some(&prefab), None);
            let glow = u16::try_from(colour << 4).unwrap_or(0);
            self.put(at, kind, colour | bits, body, glow);
        } else if let (Some(kind), Some(prefab)) = (pick.kind, &pick.prefab) {
            let body = self.body(kind, Some(prefab), None);
            self.put(at, kind, bits, body, 0);
        }
    }

    /// Item `item` at the span end `end` of mount `mount` (floor rises, the rest hang), `wall` the
    /// wall past a wall end: `true` when its first cell was laid. An item against a wall (at a wall
    /// end, or a wall model, rotation `wall_rotation`, beside one) faces away from it; a wall model
    /// with no wall beside it stands elsewhere (OBSERVED: every rotation-1 decor of the capture
    /// stands against a wall). One object, one turn: a stack of distinct pieces and a ring share
    /// theirs, a pile of one piece is a pile of objects (OBSERVED, every stack). No cell of it
    /// takes a cell of `slotted`.
    fn item(
        &mut self,
        item: &Item,
        end: [i32; 3],
        (mount, wall): (Mount, Option<Face>),
        slotted: &HashSet<[i32; 3]>,
    ) -> bool {
        let against = match wall {
            Some(face) => Some(face),
            None if item.rot == self.data.wall_rotation => {
                let walls = self.walls(end);
                if walls.is_empty() {
                    return false;
                }
                Some(walls[self.dice.below(walls.len() as u64) as usize])
            }
            None => None,
        };
        let step = if mount == Mount::Floor { 1 } else { -1 };
        let [low, high] = item.mids;
        let mids = low + self.dice.below(u64::from(high.saturating_sub(low)) + 1) as u32;
        let pieces: Vec<Option<&str>> = match item.stack.as_slice() {
            [] => vec![item.prefab.as_deref()],
            [one] => vec![Some(one.as_str()); 1 + mids as usize],
            [first, last] => vec![Some(first.as_str()), Some(last.as_str())],
            [first, mid, rest @ ..] => std::iter::once(Some(first.as_str()))
                .chain(std::iter::repeat_n(Some(mid.as_str()), mids as usize))
                .chain(rest.iter().map(|s| Some(s.as_str())))
                .collect(),
        };
        let one_object = item.stack.len() != 1;
        let layers: Vec<Vec<([i32; 3], Option<String>)>> = (pieces.into_iter().enumerate())
            .map(|(k, piece)| {
                let at = [end[0], end[1] + step * k as i32, end[2]];
                if item.ring {
                    (RING.iter())
                        .map(|&(dx, dz, part)| {
                            let p = [at[0] + dx, at[1], at[2] + dz];
                            (p, piece.map(|stem| format!("{stem}_{part}")))
                        })
                        .collect()
                } else {
                    vec![(at, piece.map(str::to_owned))]
                }
            })
            .collect();
        // A stack stands whole or not at all; a pile keeps the pieces that fit.
        let fits = (layers.iter())
            .take_while(|layer| {
                (layer.iter()).all(|(p, _)| self.grid.air(*p) && !slotted.contains(p))
            })
            .count();
        if one_object && fits < layers.len() {
            return false;
        }
        let mut turn = against.map_or_else(|| self.dice.below(4) as u32, facing);
        for (k, layer) in layers.into_iter().take(fits).enumerate() {
            if k > 0 && !one_object && against.is_none() {
                turn = self.dice.below(4) as u32;
            }
            for (p, prefab) in layer {
                let data = item.value | item.rot << 24 | turn << 27 | item.high << 29;
                let body = self.body(item.kind, prefab.as_deref(), item.plant.as_deref());
                let glow = if item.glow {
                    u16::try_from((item.value & 0xFFF) << 4).unwrap_or(0)
                } else {
                    0
                };
                self.put(p, item.kind, data, body, glow);
            }
        }
        fits > 0
    }
}

/// A ring layer's cells: (dx, dz, part), the centre, then the edges and corners by number (ours
/// the numbering).
const RING: [(i32, i32, &str); 9] = [
    (0, 0, "center"),
    (1, 0, "edge_0"),
    (0, 1, "edge_1"),
    (-1, 0, "edge_2"),
    (0, -1, "edge_3"),
    (1, 1, "corner_0"),
    (-1, 1, "corner_1"),
    (-1, -1, "corner_2"),
    (1, -1, "corner_3"),
];

/// `tag`, the length of `text` (LEB128) and its bytes: a block entity's prefab record.
pub(crate) fn record(tag: u8, text: &str) -> Vec<u8> {
    let mut out = vec![tag];
    let mut length = text.len();
    loop {
        // Seven bits a byte: the conversion keeps them.
        let byte = (length & 0x7F) as u8;
        length >>= 7;
        if length == 0 {
            out.push(byte);
            break;
        }
        out.push(byte | 0x80);
    }
    out.extend_from_slice(text.as_bytes());
    out
}

/// The bytes of the hex text `text` (pairs; an odd last digit dropped).
pub(crate) fn hex(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .filter_map(|i| u8::from_str_radix(text.get(2 * i..2 * i + 2)?, 16).ok())
        .collect()
}

/// Region n of `ground`, `region`, dressed as the tier `look` (its seed `seed`).
pub(crate) fn dress(
    ground: &DelveGround,
    region: &Region,
    n: u32,
    look: TierLook,
    seed: u64,
) -> Dressing {
    let all = DelveData::builtin();
    let data = &all.dressing;
    let row = row_of(&look.biome);
    let depth = ground.run.depth + n;
    let mut lay = Laying {
        ground,
        region,
        data,
        grid: Grid::of(ground, region),
        cells: HashMap::new(),
        glows: Vec::new(),
        open: ([row.liquid.still, row.liquid.flowing].into_iter())
            .chain(data.light.through.iter().copied())
            .collect(),
        dice: Dice::new(hash(&[seed, 4])),
    };
    // 1. Spans, on the bare rooms.
    let mut kept = Vec::with_capacity(region.placements.len());
    for placement in &region.placements {
        let b = kept.len();
        let mut dice = Dice::new(hash(&[seed, 5, b as u64]));
        let outside = |p: [i32; 3]| lay.kind(p);
        let cells = &lay.grid.kinds[b];
        kept.push(spans::find(
            placement.origin,
            cells,
            &outside,
            &data.spans,
            &mut dice,
        ));
    }
    // 2. Slots: lights and sources first, then the hangers around them.
    let slots: Vec<(u8, [i32; 3])> = region.placements.iter().flat_map(|p| p.anchors()).collect();
    let mut sources = Vec::new();
    for &(tag, at) in &slots {
        if !lay.grid.air(at) {
            continue;
        }
        if tag == 11 && lay.dice.unit() < row.lights.fill {
            lay.light_slot(at, row);
        } else if tag == 10 && lay.dice.unit() < row.sources {
            let bits = lay.bits();
            let glow = u16::try_from(row.liquid.glow << 4).unwrap_or(0);
            lay.put(at, row.liquid.still, row.liquid.bits | bits, None, glow);
            sources.push(at);
        }
    }
    // The biome's stalactites from the archive in place of the grown hangers, where it has them;
    // each turned a random quarter (ours).
    let rooms = ground.rooms();
    let stalactites = rooms.stamps(&look.biome, Slot::Hanger);
    let high = rooms.high_kinds(&look.biome, Slot::Hanger);
    let mut objects = Vec::new();
    for &(tag, at) in &slots {
        if tag == 9 && lay.grid.air(at) && lay.dice.unit() < row.ornaments.fill {
            if stalactites.is_empty() {
                lay.hang(at, row);
            } else {
                let stamp = &stalactites[lay.dice.below(stalactites.len() as u64) as usize];
                let turns = lay.dice.below(4) as u8;
                lay.stamp(stamp, turns, at, high, &mut objects);
            }
        }
    }
    // A plugin on every plugin slot of the castle rooms, facing as its anchor faces in the placed
    // room (mirrored with a mirrored room), the piece itself turned, never mirrored.
    let plugins = rooms.stamps(&look.biome, Slot::Plugin);
    for placement in region.placements.iter().filter(|_| !plugins.is_empty()) {
        for &(slot, own) in &placement.template.plugins {
            let stamp = &plugins[lay.dice.below(plugins.len() as u64) as usize];
            // A quarter turn, 0 to 3: the conversion is exact.
            let turns = placement.orient.yaw(u32::from(own)) as u8;
            lay.stamp(stamp, turns, placement.world(slot), &[], &mut objects);
        }
    }
    // 3. The liquid, flowed.
    let liquids = crate::data::Data::builtin().liquids();
    let sheet = liquids.sheet(row.liquid.still).unwrap_or(Sheet {
        lowest: 1,
        levels: true,
        falls: true,
        stands: 0,
    });
    let open = |p: [i32; 3]| lay.grid.air(p);
    let flowed = liquid::flow(&sources, &row.liquid, sheet, &data.liquid, &open);
    let glow = u16::try_from(row.liquid.glow << 4).unwrap_or(0);
    for &(p, kind, word) in &flowed.cells {
        lay.put(p, kind, word, None, glow);
    }
    for p in &flowed.covered {
        if let Some((cell, _)) = lay.cells.get_mut(p) {
            cell.data |= data.liquid.covered;
        }
    }
    // 4. Ores. A node starts in the dirt a few cells from the cave, at a depth drawn by the rule's
    // weights (OBSERVED), and grows from there.
    let host = data.ores.host;
    let dirt = lay.grid.count(host);
    let mut dice = Dice::new(hash(&[seed, 6]));
    let open = |kind: u16| kind == 0 || lay.open.contains(&kind);
    let depths = lay.grid.depths(host, open, data.ores.seed_depth.len());
    // The depths the dirt reaches, each its weight (a list per depth, none empty).
    let weights: Vec<((), f64)> = (data.ores.seed_depth.iter().zip(&depths))
        .map(|(&w, _)| ((), w))
        .collect();
    let is_dirt = |p: [i32; 3]| lay.grid.get(p) == Some(host);
    let grid = &lay.grid;
    let mut draw = |dice: &mut Dice| match dice.weighted(&weights) {
        Some(d) => {
            let ring = &depths[d];
            Some(ring[dice.below(ring.len() as u64) as usize])
        }
        None => grid.draw(host, dice),
    };
    let ores = ores::place(
        depth, &row.ores, &data.ores, dirt, &mut draw, &is_dirt, &mut dice,
    );
    for (p, value) in ores {
        lay.put(p, data.ores.kind, value, None, 0);
    }
    // 5. Coins on the 13 coined blocks' spans, then the decor on every block's.
    // A slot cell left empty stays so (OBSERVED: no coin or decor on a slot).
    let slotted: HashSet<[i32; 3]> = slots.iter().map(|&(_, p)| p).collect();
    let blocks: Vec<Vec<Span>> = kept.iter().skip(1).map(|(v, _)| v.clone()).collect();
    let free = |p: [i32; 3]| lay.grid.air(p) && !slotted.contains(&p);
    let mut dice = Dice::new(hash(&[seed, 7]));
    let coins = coins::place(
        look.level,
        look.vault,
        &data.coins,
        row.coins.as_ref(),
        &blocks,
        &free,
        &mut dice,
    );
    for coin in &coins {
        let rules: &CoinRules = &data.coins;
        let bits = lay.bits();
        let word = rules.data | rules.high << 29 | bits;
        lay.put(
            coin.at,
            rules.kind,
            word,
            Some(rules.body(&coin.name)),
            rules.light,
        );
    }
    decorate(&mut lay, row, &kept, &slotted);
    // The row's passes last, around the coins and decor: no vine cuts a stack short or takes a
    // coin's end (OBSERVED: FaeWild's tier carries its whole row of decor, every stack whole, among
    // its 18,000 vine cells).
    for pass in &row.passes {
        run_pass(&mut lay, pass);
    }
    // 6. Light.
    let light = light(&lay, row);
    let mut columns: HashMap<[i32; 2], ColumnDress> = HashMap::new();
    let flat: Vec<Span> = (kept.iter())
        .flat_map(|(v, h)| v.iter().chain(h.iter()).copied())
        .collect();
    for (origin, anchors) in spans::anchors(&flat, &data.spans) {
        columns.entry(origin).or_default().anchors = anchors;
    }
    for (p, mark) in lay.cells {
        let origin = crate::columns::column_origin(p[0], p[2]);
        columns.entry(origin).or_default().cells.insert(p, mark);
    }
    for (origin, list) in light {
        columns.entry(origin).or_default().light = list;
    }
    Dressing {
        look,
        objects,
        columns,
        coins,
        spans: kept,
        flowed: flowed.cells.len(),
        colour: row.colour,
        tint: row.tint,
        seed: hash(&[seed, 8]),
        wave: data.tint_wave,
    }
}

/// The row's pass `pass`.
fn run_pass(lay: &mut Laying<'_>, pass: &Pass) {
    match pass {
        Pass::Recolour { kind, value, share } => {
            // A count of cells: the conversion rounds a share of them.
            let count = (lay.grid.count(*kind) as f64 * share).round() as usize;
            for _ in 0..count {
                let Some(p) = lay.grid.draw(*kind, &mut lay.dice) else {
                    break;
                };
                if !lay.cells.contains_key(&p) {
                    lay.put(p, *kind, *value, None, 0);
                }
            }
        }
        Pass::Curtain {
            kind,
            values,
            high,
            chains,
            length,
            ceiling,
        } => {
            // Chain tops: cave cells against a wall, under a ceiling or not, with the walls beside
            // each as bits of Face::SIDES (OBSERVED: FaeWild's vines hang down the walls, 2,378 of
            // 2,393 chains, 1,752 from under a ceiling, every chain facing away from its wall).
            let sides = [(0, Face::E), (4, Face::S), (1, Face::W), (5, Face::N)];
            let kind_past = |lay: &Laying<'_>, b: usize, i: usize, d: usize| {
                (lay.grid.next(b, i, d)).map_or_else(
                    || lay.kind(step(lay.grid.at(b, i), d)),
                    |(c, j)| lay.grid.kinds[c][j],
                )
            };
            let mut tops: [Vec<([i32; 3], u8)>; 2] = Default::default();
            for (b, kinds) in lay.grid.kinds.iter().enumerate() {
                for (i, &k) in kinds.iter().enumerate() {
                    if k != 0 {
                        continue;
                    }
                    let mut walls = 0u8;
                    for (bit, &(d, _)) in sides.iter().enumerate() {
                        if lay.wall(kind_past(lay, b, i, d)) {
                            walls |= 1 << bit;
                        }
                    }
                    if walls != 0 {
                        let under = lay.wall(kind_past(lay, b, i, 2));
                        tops[usize::from(!under)].push((lay.grid.at(b, i), walls));
                    }
                }
            }
            let weights: Vec<((), f64)> = values.iter().map(|&(_, w)| ((), w)).collect();
            for _ in 0..*chains {
                let mut pool = usize::from(lay.dice.unit() >= *ceiling);
                if tops[pool].is_empty() {
                    pool = 1 - pool;
                }
                if tops[pool].is_empty() {
                    break;
                }
                let pick = lay.dice.below(tops[pool].len() as u64) as usize;
                let (top, walls) = tops[pool].swap_remove(pick);
                let beside: Vec<Face> = (sides.iter().enumerate())
                    .filter(|(bit, _)| walls & (1 << bit) != 0)
                    .map(|(_, &(_, face))| face)
                    .collect();
                let wall = beside[lay.dice.below(beside.len() as u64) as usize];
                let turn = facing(wall);
                let [low, most] = *length;
                let size = low + lay.dice.below(u64::from(most.saturating_sub(low)) + 1) as u32;
                for k in 0..size as i32 {
                    let p = [top[0], top[1] - k, top[2]];
                    if !lay.grid.air(p) {
                        break;
                    }
                    let pick = lay.dice.weighted(&weights).unwrap_or(0);
                    let data = values[pick].0 | turn << 27 | high << 29;
                    let body = lay.body(*kind, None, None);
                    lay.put(p, *kind, data, body, 0);
                }
            }
        }
    }
}

/// The row's decor at the kept spans' ends, each item from a shuffled pool of its mount's.
fn decorate(
    lay: &mut Laying<'_>,
    row: &BiomeRow,
    kept: &[(Vec<Span>, Vec<Span>)],
    slotted: &HashSet<[i32; 3]>,
) {
    // Floor ends, ceiling ends, and wall ends with the wall past each.
    let mut pools: [Vec<([i32; 3], Option<Face>)>; 3] = Default::default();
    for (vertical, horizontal) in kept {
        for span in vertical {
            pools[0].push((span.ends[1], None));
            pools[1].push((span.ends[0], None));
        }
        for span in horizontal {
            let ends = span.ends.into_iter().zip(span.walls());
            pools[2].extend(ends.map(|(end, wall)| (end, Some(wall))));
        }
    }
    for pool in &mut pools {
        for i in 0..pool.len() {
            let j = i + lay.dice.below((pool.len() - i) as u64) as usize;
            pool.swap(i, j);
        }
    }
    let mut next = [0usize; 3];
    for item in &row.decor {
        let mut placed = 0;
        while placed < item.n {
            let k = match item.at {
                Mount::Floor => 0,
                Mount::Ceiling => 1,
                Mount::Wall => 2,
                Mount::End => lay.dice.below(3) as usize,
            };
            let Some(&(end, wall)) = pools[k].get(next[k]) else {
                if (0..3).all(|k| next[k] >= pools[k].len()) || item.at != Mount::End {
                    break;
                }
                continue;
            };
            next[k] += 1;
            if !lay.grid.air(end) || slotted.contains(&end) {
                continue;
            }
            let mount = [Mount::Floor, Mount::Ceiling, Mount::Wall][k];
            if lay.item(item, end, (mount, wall), slotted) {
                placed += 1;
            }
        }
    }
}

/// The light words of the region's open block cells that are not 0, by column and [`local`]
/// key, sorted: every emitter's and the sky's straight down an open shaft, less 1 a nibble a
/// step.
fn light(lay: &Laying<'_>, row: &BiomeRow) -> HashMap<[i32; 2], Vec<(u16, u16)>> {
    let grid = &lay.grid;
    let rules = &lay.data.light;
    let mut pass = vec![false; 1 << 16];
    let kinds = [0, row.liquid.still, row.liquid.flowing];
    // The void between the rooms is air to the client: the sky reaches down through it.
    for kind in (kinds.into_iter().chain([VOID])).chain(rules.through.iter().copied()) {
        pass[usize::from(kind)] = true;
    }
    let through = |kind: u16| pass[usize::from(kind)];
    let e = EDGE as usize;
    // Block b's cell i at b·BLOCK + i.
    let kinds: Vec<u16> = grid.kinds.concat();
    let mut words = vec![0u16; kinds.len()];
    let mut buckets: Vec<Vec<usize>> = vec![Vec::new(); 16];
    // The sky: blocks from the highest down, each column open while nothing stops it.
    let mut order: Vec<usize> = (0..grid.origins.len()).collect();
    order.sort_by_key(|&b| std::cmp::Reverse(grid.origins[b][1]));
    let placements = &lay.region.placements;
    let roof = (placements.iter())
        .map(|p| p.origin[1] + EDGE)
        .max()
        .unwrap_or(0);
    let filler = &lay.ground.data.filler;
    let mut open_below: Vec<Vec<bool>> = vec![Vec::new(); grid.kinds.len()];
    for &b in &order {
        let [ox, oy, oz] = grid.origins[b];
        let mut below = vec![false; e * e];
        for lz in 0..e {
            for lx in 0..e {
                let (x, z) = (ox + lx as i32, oz + lz as i32);
                let over = [x, oy + EDGE, z];
                let mut open = match grid.slot(over) {
                    Some((a, _)) => open_below[a].get(lz * e + lx).copied().unwrap_or(false),
                    None => {
                        // Outside the blocks a room writes only its margin; the filler elsewhere.
                        let near: Vec<[i32; 2]> = (placements.iter())
                            .filter(|p| p.covers_column(x, z))
                            .map(|p| [p.origin[1] - 1, p.origin[1] + EDGE])
                            .collect();
                        (oy + EDGE..=roof).all(|y| {
                            let kind = if near.iter().any(|&[lo, hi]| (lo..=hi).contains(&y)) {
                                lay.kind([x, y, z])
                            } else if y < filler.stone_below {
                                filler.stone
                            } else {
                                0
                            };
                            through(kind)
                        })
                    }
                };
                for ly in (0..e).rev() {
                    let g = b * BLOCK + (ly * e + lz) * e + lx;
                    open = open && through(kinds[g]);
                    if open {
                        words[g] = rules.sky;
                    }
                }
                below[lz * e + lx] = open;
            }
        }
        open_below[b] = below;
    }
    // A sky cell spreads only where a neighbour is open and not sky: the shafts' borders (and
    // every block's faces) start the spread, the rest give nothing.
    let ee = e * e;
    for g in 0..words.len() {
        if words[g] != rules.sky || rules.sky == 0 {
            continue;
        }
        let i = g % BLOCK;
        let (lx, lz, ly) = (i % e, i / e % e, i / ee);
        let face = lx == 0 || lx + 1 == e || lz == 0 || lz + 1 == e || ly == 0 || ly + 1 == e;
        // Above a sky cell is sky, or its block's face.
        let spreads = |n: usize| words[n] != rules.sky && through(kinds[n]);
        let border = face || spreads(g + 1) || spreads(g - 1) || spreads(g + e) || spreads(g - e);
        let border = border || spreads(g - ee);
        if border {
            buckets[usize::from(nibble_top(rules.sky))].push(g);
        }
    }
    for &(p, word) in &lay.glows {
        if let Some((b, i)) = grid.slot(p) {
            let g = b * BLOCK + i;
            let new = nibble_max(words[g], word);
            words[g] = new;
            buckets[usize::from(nibble_top(new))].push(g);
        }
    }
    for level in (1..16).rev() {
        while let Some(g) = buckets[level].pop() {
            let word = words[g];
            if usize::from(nibble_top(word)) != level {
                continue;
            }
            let less = nibble_less(word);
            if less == 0 {
                continue;
            }
            let (b, i) = (g / BLOCK, g % BLOCK);
            let (lx, lz, ly) = (i % e, i / e % e, i / ee);
            // +x, -x, +y, -y, +z, -z: within the block by index, else by the grid.
            for d in 0..6 {
                let next = match d {
                    0 if lx + 1 < e => g + 1,
                    1 if lx > 0 => g - 1,
                    2 if ly + 1 < e => g + ee,
                    3 if ly > 0 => g - ee,
                    4 if lz + 1 < e => g + e,
                    5 if lz > 0 => g - e,
                    _ => {
                        let [x, y, z] = grid.at(b, i);
                        let q = match d {
                            0 => [x + 1, y, z],
                            1 => [x - 1, y, z],
                            2 => [x, y + 1, z],
                            3 => [x, y - 1, z],
                            4 => [x, y, z + 1],
                            _ => [x, y, z - 1],
                        };
                        let Some((c, j)) = grid.slot(q) else {
                            continue;
                        };
                        c * BLOCK + j
                    }
                };
                if !through(kinds[next]) {
                    continue;
                }
                let old = words[next];
                let new = nibble_max(old, less);
                if new != old {
                    words[next] = new;
                    buckets[usize::from(nibble_top(new))].push(next);
                }
            }
        }
    }
    // By column, the blocks from the lowest up and each in key order: each list sorted.
    let mut out: HashMap<[i32; 2], Vec<(u16, u16)>> = HashMap::new();
    let mut order: Vec<usize> = (0..grid.origins.len()).collect();
    order.sort_by_key(|&b| grid.origins[b][1]);
    for &b in &order {
        let [ox, oy, oz] = grid.origins[b];
        for lz in (0..e).step_by(16) {
            for lx in (0..e).step_by(16) {
                let (x, z) = (ox + lx as i32, oz + lz as i32);
                let list = out.entry(crate::columns::column_origin(x, z)).or_default();
                for ly in 0..e {
                    // Heights 0 to 255 and offsets 0 to 15 in the column: the keys are exact.
                    let key_y = ((oy + ly as i32) as u16) << 8;
                    for dz in 0..16 {
                        let key_z = key_y | (((z + dz as i32) & 15) as u16) << 4;
                        let base = b * BLOCK + (ly * e + lz + dz) * e + lx;
                        for dx in 0..16 {
                            let word = words[base + dx];
                            if word != 0 && through(kinds[base + dx]) {
                                list.push((key_z | ((x + dx as i32) & 15) as u16, word));
                            }
                        }
                    }
                }
            }
        }
    }
    for &(p, word) in &lay.glows {
        if let Some((b, i)) = grid.slot(p)
            && !through(kinds[b * BLOCK + i])
        {
            let list = out
                .entry(crate::columns::column_origin(p[0], p[2]))
                .or_default();
            let key = local(p);
            let word = nibble_max(words[b * BLOCK + i], word);
            match list.binary_search_by_key(&key, |&(k, _)| k) {
                Ok(at) => list[at].1 = word,
                Err(at) => list.insert(at, (key, word)),
            }
        }
    }
    out
}

/// Each nibble the larger of `a`'s and `b`'s.
fn nibble_max(a: u16, b: u16) -> u16 {
    let mut word = 0;
    for shift in [0, 4, 8, 12] {
        word |= ((a >> shift) & 0xF).max((b >> shift) & 0xF) << shift;
    }
    word
}

/// Each nibble 1 less, at least 0: a nibble not 0 gives up its low bit's 1.
fn nibble_less(word: u16) -> u16 {
    word - ((word | word >> 1 | word >> 2 | word >> 3) & 0x1111)
}

/// The largest nibble.
fn nibble_top(word: u16) -> u16 {
    (word & 0xF)
        .max(word >> 4 & 0xF)
        .max(word >> 8 & 0xF)
        .max(word >> 12)
}

#[cfg(test)]
mod tests {
    //! D1b's behaviour (plan §D1b tests): each dressed biome's tier lays its own slots, liquid,
    //! colour, tint, passes and ores; the coins keep their totals, types and span ends.
    //! `TRV_DELVE_ROOMS`, the owner's archive folder, runs them on its rooms; `TRV_DUNGEON_ARCHIVE`
    //! measures the archive's tiers against the capture's.

    use std::collections::{HashMap, HashSet};
    use std::sync::{Arc, LazyLock};

    use super::super::templates::Rooms;
    use super::super::{DelveGround, DelveRun, archive, fallback};
    use super::*;
    use crate::columns::{ColumnData, ShellTemplate, column_origin};

    /// The archive's rooms when `TRV_DELVE_ROOMS` names it, else trvd's own.
    fn rooms() -> Arc<Rooms> {
        static ARCHIVE: LazyLock<Option<Arc<Rooms>>> = LazyLock::new(|| {
            let dir = std::env::var_os("TRV_DELVE_ROOMS")?;
            Some(Arc::new(Rooms::read(std::path::Path::new(&dir)).unwrap()))
        });
        ARCHIVE.clone().unwrap_or_else(fallback::rooms)
    }

    /// A one-tier run at `depth` of seed `seed`, its tier `biome`, a vault when `vault`.
    fn ground(biome: &str, depth: u32, vault: bool, seed: u64) -> DelveGround {
        ground_on(rooms(), biome, depth, vault, seed)
    }

    /// [`ground`] on `rooms`.
    fn ground_on(
        rooms: Arc<Rooms>,
        biome: &str,
        depth: u32,
        vault: bool,
        seed: u64,
    ) -> DelveGround {
        let run = DelveRun {
            seed,
            depth,
            cap: 0,
            mode: crate::DelveKind::Private,
        };
        let look = TierLook {
            biome: biome.to_owned(),
            level: crate::delves::births::level(depth),
            vault,
        };
        DelveGround::new(rooms, run, &ShellTemplate::blank())
            .with_tiers(Arc::new(move |_| look.clone()))
    }

    /// The cells the client gets, read column by column.
    struct Columns<'a> {
        ground: &'a DelveGround,
        read: HashMap<[i32; 2], ColumnData>,
    }

    impl Columns<'_> {
        fn cell(&mut self, [x, y, z]: [i32; 3]) -> Cell {
            let o = column_origin(x, z);
            let column = (self.read.entry(o)).or_insert_with(|| self.ground.column(o).unwrap());
            let at = (
                (x - o[0]) as usize,
                y.clamp(0, 255) as usize,
                (z - o[1]) as usize,
            );
            column.cell(at.0, at.1, at.2).unwrap_or_default()
        }
    }

    /// A tier on the archive's rooms as the client reads its columns, against the capture's tier
    /// of its biome and depth: its ores show to the cave as many as the capture's, its plants and
    /// stacked decor are the capture's, none of its decor stands by the void, every wall model
    /// faces away from a wall beside it, and its liquid pools hold the capture's flowing cells and
    /// are full (the owner's "barely any ore, plant and decoration", "decorations sometimes have
    /// incorrect rotation" and "liquid pools are not filled with full blocks").
    #[test]
    fn archive_tiers_show_the_captures_ores_plants_decor_and_pools() {
        let Some(root) = std::env::var_os("TRV_DUNGEON_ARCHIVE") else {
            return eprintln!("TRV_DUNGEON_ARCHIVE is not set: skipped");
        };
        let all = DelveData::builtin();
        let read = archive::read(
            std::path::Path::new(&root),
            &all.rooms,
            &all.ground.contract,
        );
        let rooms = Arc::new(read.unwrap().rooms);
        let through = &all.dressing.light.through;
        // The capture's tiers (OBSERVED, the first copy of each column): biome, depth, vault, ore
        // cells, those beside a cave cell, plants (kind 63), cells of kind 59, flowing cells.
        let tiers = [
            ("Graveyard", 23, false, 906, 234, 40, 61, 1059),
            ("Pirate", 24, false, 914, 206, 58, 78, 1004),
            ("Volcano", 25, true, 661, 141, 25, 0, 1132),
            ("Neon", 63, false, 755, 166, 37, 0, 1040),
            ("SaurianSwamp", 64, false, 801, 153, 132, 0, 962),
            ("Candoria", 65, true, 683, 173, 23, 0, 860),
            ("Outrageous", 126, false, 862, 170, 142, 1162, 919),
            ("Neon", 114, false, 813, 177, 39, 0, 1012),
            ("FaeWild", 115, false, 840, 164, 149, 2626, 914),
            ("Graveyard", 116, true, 441, 122, 45, 34, 1006),
        ];
        let mut sums = [[0usize; 5]; 2];
        // Sheet cells (flowing, not falling) and those of level 2 or more beside dry cave air at
        // their height while on a floor: a pool not filled (OBSERVED 12 of 9,705; Pirate 24 laid
        // 151 of 1,004 when the flow stopped at a budget).
        let mut sheet = [0usize; 2];
        for (biome, depth, vault, ores, showing, plants, k59, flowing) in tiers {
            let ground = ground_on(Arc::clone(&rooms), biome, depth, vault, 0xF0 + depth as u64);
            let liquid = &row_of(biome).liquid;
            let open = |c: Cell| {
                (c.kind == 0 && c.data == 0)
                    || (c.kind != 0 && through.contains(&c.kind))
                    || c.kind == liquid.still
                    || c.kind == liquid.flowing
            };
            let void = |c: Cell| c.kind == 0 && c.data != 0;
            let mut cols = Columns {
                ground: &ground,
                read: HashMap::new(),
            };
            let mut ours = [0usize; 5];
            let region = ground.region(0).unwrap();
            for o in region.placements.iter().map(|p| p.origin) {
                for i in 0..EDGE * EDGE * EDGE {
                    let p = [
                        o[0] + i % EDGE,
                        o[1] + i / (EDGE * EDGE),
                        o[2] + i / EDGE % EDGE,
                    ];
                    let c = cols.cell(p);
                    let near: Vec<Cell> = (0..6).map(|d| cols.cell(step(p, d))).collect();
                    match c.kind {
                        27 => {
                            ours[0] += 1;
                            ours[1] += usize::from(near.iter().any(|&n| open(n)));
                        }
                        63 => ours[2] += 1,
                        59 => ours[3] += 1,
                        kind if kind == liquid.flowing => ours[4] += 1,
                        _ => {}
                    }
                    if c.kind == liquid.flowing && c.data & 0x10 == 0 {
                        let cave = |n: Cell| n.kind == 0 && n.data == 0;
                        let wet = |n: Cell| n.kind == liquid.still || n.kind == liquid.flowing;
                        let dry = [0, 1, 4, 5].iter().any(|&d| cave(near[d]));
                        sheet[0] += 1;
                        sheet[1] += usize::from(dry && !wet(near[3]) && c.data & 0xF >= 2);
                    }
                    if c.kind == 0 || !through.contains(&c.kind) {
                        continue;
                    }
                    assert!(
                        !near.iter().any(|&n| void(n)),
                        "{biome}{depth}: by the void {p:?}"
                    );
                    // +x, −x, +z, −z: a wall model looks away from one of the walls beside it.
                    let walls: Vec<Face> =
                        ([(0, Face::E), (1, Face::W), (4, Face::S), (5, Face::N)])
                            .into_iter()
                            .filter(|&(d, _)| !open(near[d]) && !void(near[d]))
                            .map(|(_, face)| face)
                            .collect();
                    if c.data >> 24 & 7 == all.dressing.wall_rotation && !walls.is_empty() {
                        let turn = c.data >> 27 & 3;
                        let facing = walls.iter().any(|&wall| facing(wall) == turn);
                        assert!(facing, "{biome}{depth}: {c:?} at {p:?}, walls {walls:?}");
                    }
                }
            }
            let capture = [ores, showing, plants, k59, flowing];
            eprintln!(
                "{biome}{depth}: ores, showing, plants, kind 59, flowing {ours:?}, the capture's {capture:?}"
            );
            let share = ours[4] as f64 / flowing as f64;
            assert!((0.7..=1.3).contains(&share), "{biome}{depth}: {ours:?}");
            assert!(2 * ours[1] >= showing, "{biome}{depth}: {ours:?}");
            for (k, n) in capture.into_iter().enumerate() {
                sums[0][k] += ours[k];
                sums[1][k] += n;
            }
        }
        // Across the ten: ores showing within a quarter, about a fifth of them; the plants within
        // 5 %; the stacked decor of kind 59 within 15 %.
        let share = |k: usize| sums[0][k] as f64 / sums[1][k] as f64;
        assert!((share(1) - 1.0).abs() <= 0.25, "{sums:?}");
        let showing = sums[0][1] as f64 / sums[0][0] as f64;
        assert!((0.15..=0.3).contains(&showing), "{sums:?}");
        assert!((share(2) - 1.0).abs() <= 0.05, "{sums:?}");
        assert!((share(3) - 1.0).abs() <= 0.15, "{sums:?}");
        // The pools flowed to rest: their flowing cells within 10 % of the capture's, and full.
        assert!((share(4) - 1.0).abs() <= 0.1, "{sums:?}");
        assert!(sheet[1] * 200 <= sheet[0], "{sheet:?}");
    }

    /// Every dressed cell of `dress`.
    fn dressed(dress: &Dressing) -> impl Iterator<Item = ([i32; 3], Cell)> + '_ {
        (dress.columns.values()).flat_map(|column| column.cells.iter().map(|(&p, m)| (p, m.0)))
    }

    #[test]
    fn each_dressed_biome_lays_its_own_slots_liquid_colour_tint_passes_and_ores() {
        let data = &DelveData::builtin().dressing;
        let tiers = [
            ("Graveyard", 23),
            ("Pirate", 24),
            ("Volcano", 25),
            ("Neon", 63),
            ("SaurianSwamp", 64),
            ("Candoria", 65),
            ("FaeWild", 115),
            ("Outrageous", 126),
        ];
        for (biome, depth) in tiers {
            let row = row_of(biome);
            assert_eq!((row.key.as_str(), row.dressing), (biome, Dressed::Observed));
            let ground = ground(biome, depth, false, 0xD1B0 + u64::from(depth));
            let dress = ground.dressing(0).unwrap();
            let region = ground.region(0).unwrap();
            let liquid = [row.liquid.still, row.liquid.flowing];
            // Each slot tag takes its own kinds: hangers, the still liquid, the tag lights.
            let hangers: Vec<u16> = (row.ornaments.hangers.iter())
                .flat_map(|h| h.parts.iter().map(|p| p.kind))
                .collect();
            let lights: Vec<u16> = (row.lights.pick.iter())
                .map(|pick| pick.kind.unwrap_or(data.taglights.kind))
                .collect();
            let colours: Vec<u32> = (row.lights.pick.iter())
                .filter_map(|pick| data.taglight(pick.taglight.as_deref()?))
                .collect();
            // A pass's cells may fall on an empty slot (OBSERVED: a FaeWild vine on a tag-9 cell).
            let passes: Vec<u16> = (row.passes.iter())
                .filter_map(|pass| match pass {
                    Pass::Curtain { kind, .. } => Some(*kind),
                    Pass::Recolour { .. } => None,
                })
                .collect();
            let mut filled = [0; 3];
            for (tag, at) in region.placements.iter().flat_map(|p| p.anchors()) {
                let Some((cell, body)) = dress.cell(at) else {
                    continue;
                };
                let k = match tag {
                    9 => 0,
                    10 => 1,
                    11 => 2,
                    _ => continue,
                };
                let own = match k {
                    0 => hangers.contains(&cell.kind),
                    1 => cell.kind == row.liquid.still,
                    _ => lights.contains(&cell.kind),
                };
                let other = liquid.contains(&cell.kind) || passes.contains(&cell.kind);
                assert!(own || other, "{biome} tag {tag}: {cell:?}");
                if own {
                    filled[k] += 1;
                }
                if k == 2 && cell.kind == data.taglights.kind {
                    assert!(colours.contains(&(cell.data & 0xFFF)), "{biome}: {cell:?}");
                    let body = body.as_deref().unwrap();
                    assert_eq!(body[0], 0x68);
                    assert!(String::from_utf8_lossy(body).contains("taglight_"));
                }
            }
            assert!(filled.iter().all(|&n| n > 0), "{biome}: {filled:?}");
            // The liquid pair, its value bits on every cell, the flowed count within 15 %.
            let wet: Vec<Cell> = dressed(dress)
                .filter(|(_, c)| liquid.contains(&c.kind))
                .map(|(_, c)| c)
                .collect();
            assert!(
                wet.iter().all(|c| c.data & 0x60 == row.liquid.bits & 0x60),
                "{biome}"
            );
            if biome == "Pirate" {
                assert!(wet.iter().all(|c| c.data & 32 == 32));
            }
            // On the capture's rooms, whose pools are sunk, the flow to rest lays the capture's
            // count within 15 %; trvd's own rooms sink none, so there each source stops at the guard.
            let laid = dress.flowed as f64;
            if std::env::var_os("TRV_DELVE_ROOMS").is_some() {
                let want = f64::from(row.liquid.flowed);
                assert!(
                    (laid - want).abs() <= 0.15 * want,
                    "{biome}: {laid} of {want}"
                );
            } else {
                let sources = wet.iter().filter(|c| c.kind == row.liquid.still).count();
                assert!(dress.flowed > 0 && dress.flowed <= sources * data.liquid.most);
            }
            // The colour and the tint in every chunk of a block's column.
            let [x, _, z] = region.placements[1].origin;
            let column = ground.column(crate::columns::column_origin(x, z)).unwrap();
            let kiwi = column.to_kiwi(false, &[]);
            // Its chunks with cells hold the cells, light and all, the ground gives one by one.
            let [cx, cz] = crate::columns::column_origin(x, z);
            for ly in (0..256).filter(|&y| column.has_cells(y / 16)) {
                for (lx, lz) in (0..16).flat_map(|x| (0..16).map(move |z| (x, z))) {
                    let one = ground.cell(cx + lx as i32, ly as i32, cz + lz as i32);
                    assert_eq!(
                        column.cell(lx, ly, lz),
                        Some(one),
                        "{biome} ({lx}, {ly}, {lz})"
                    );
                }
            }
            for (k, chunk) in kiwi.chunks.iter().enumerate() {
                assert_eq!(chunk.fixed_parts().colour, row.colour << 8, "{biome}");
                let floats = column.chunk_floats(k).unwrap();
                for (i, &v) in floats.iter().enumerate() {
                    let [low, high] = row.tint[i / 8];
                    let v = f64::from(v);
                    assert!(v >= low - 1e-6 && v <= high + 1e-6, "{biome} {v}");
                }
            }
            // The row's passes.
            let cells: Vec<Cell> = dressed(dress).map(|(_, c)| c).collect();
            if biome == "FaeWild" {
                let vine =
                    |v: u32| (cells.iter().filter(|c| c.kind == 34 && c.data & 0xFF == v)).count();
                assert!(vine(0xE0) + vine(0xE1) >= 2400 && vine(0xE0) > vine(0xE1));
            }
            if biome == "Neon" {
                let seven = cells.iter().filter(|c| c.kind == 1 && c.data == 7).count();
                assert!(seven > 0);
            }
            // Ores of the depth's band and the row's extras.
            let ores = &data.ores;
            let mut allowed = ores.values(depth, &row.ores);
            allowed.extend(ores.builders(depth));
            let found: HashSet<u32> = (cells.iter().filter(|c| c.kind == ores.kind))
                .map(|c| c.data)
                .collect();
            assert!(
                !found.is_empty() && found.iter().all(|v| allowed.contains(v)),
                "{biome}"
            );
            if !row.ores.extra.is_empty() {
                assert!(row.ores.extra.iter().any(|v| found.contains(v)), "{biome}");
            }
        }
    }

    #[test]
    fn coins_keep_their_totals_types_and_span_ends() {
        let rules = &DelveData::builtin().dressing.coins;
        for (depth, vault) in [
            (23, false),
            (63, true),
            (116, false),
            (116, true),
            (126, false),
        ] {
            let ground = ground("Graveyard", depth, vault, 0xC014 + u64::from(depth));
            let dress = ground.dressing(0).unwrap();
            let region = ground.region(0).unwrap();
            let deep = crate::delves::births::level(depth) >= rules.zone_from;
            let ends: HashSet<[i32; 3]> = (dress.spans.iter())
                .flat_map(|(vertical, _)| vertical.iter().flat_map(|span| span.ends))
                .collect();
            let total = dress.coins.len() as u32;
            let names: HashSet<&str> = dress.coins.iter().map(|c| c.name.as_str()).collect();
            match (deep, vault) {
                (true, true) => {
                    assert_eq!((total, names), (7, HashSet::from([rules.large.as_str()])));
                }
                (true, false) => {
                    assert!(
                        (rules.from[0]..=rules.from[1]).contains(&total),
                        "{depth}: {total}"
                    );
                    assert_eq!(names, HashSet::from([rules.deep_small.as_str()]));
                }
                (false, _) => {
                    assert!(
                        (rules.below[0]..=rules.below[1]).contains(&total),
                        "{depth}: {total}"
                    );
                    assert_eq!(names, HashSet::from([rules.small.as_str()]));
                }
            }
            let start = region.placements[0].origin;
            for coin in &dress.coins {
                assert!(ends.contains(&coin.at), "{depth}: {coin:?}");
                let inside = (0..3).all(|i| (start[i]..start[i] + EDGE).contains(&coin.at[i]));
                assert!(!inside, "a coin in the start: {coin:?}");
                let cell = ground.cell(coin.at[0], coin.at[1], coin.at[2]);
                assert_eq!((cell.kind, cell.data & 0xFF_FFFF), (160, 2));
                assert_eq!(cell.data >> 29 & 3, 2);
                assert!(cell.light >> 4 & 0xF >= rules.light >> 4 & 0xF, "{cell:?}");
            }
            // The first coin's body in its column: the pickup's prefab and the observed tail.
            let at = dress.coins[0].at;
            let column = ground
                .column(crate::columns::column_origin(at[0], at[2]))
                .unwrap();
            let records = column.records((at[1] / 16) as usize).unwrap();
            let body = &(records.block_entities.iter())
                .find(|r| r.pos == [at[0].rem_euclid(16), at[1] % 16, at[2].rem_euclid(16)])
                .unwrap()
                .body;
            assert_eq!(body[..], rules.body(&dress.coins[0].name)[..]);
        }
    }
}
