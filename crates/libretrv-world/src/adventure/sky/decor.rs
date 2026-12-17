//! The Cursed Skylands' top layer (notes/sky/plan.md section 3.2, stages 4 and 5; U8, gems G37):
//! each ground's plants, then the decoration layers its zones list, by the file's `plants`,
//! `decor` and `layers` rows (data/adventure2/skylands.yaml). A file without a `decor` block keeps
//! the Sky Realm's plants and growth.
//!
//! - **Plants**: a share of each ground's tops (its `on`: grass, else dirt or stone too) grows a
//!   plant of its rows, one cell over the top with a random turn (OBSERVED per ground, the gen
//!   notes, as shares of open-sky tops). A decoration cell over its ground takes it.
//! - **Decorations** (OBSERVED, notes/sky/gap-1-3.md): one rule for every family. A pivot draws
//!   its blueprint from its host zone's f9 decoration layer (an alternate hex its host's), stands
//!   one cell over its column's natural grass top, its blueprint turned a uniform quarter turn
//!   ([`WordRule`]: the file's words). A pivot keeps its tier's radius ([`TIERS`]: S, L, XL) from
//!   every other hex and the larger radius of two from every other pivot; a lot one column west
//!   of it, a pond plate under it (gen-highlands_lakes section 7) or, with `avoid_kits`, a kit on
//!   the ground whose footprints hold the pivot refuses it, its footprint free to meet the kit,
//!   whose cells take their place (OBSERVED, the gap-1-3 placements: 1 of 852 pivots on a kit's
//!   column and 82 footprints meeting kit columns, 23 of the 106 on zone 8's alternates); a spawn
//!   pad or a kit in the air near its footprint refuses it too (ours; OBSERVED none of the start's
//!   77 footprints meets its pad, none of zone 12's 30 its lairs). Its every voxel takes the
//!   place of whatever its cell held; nothing is cleared or clipped.
//!   - The tiers stand in turn, the largest first (ours, INFERRED from the pair minima S–S 6,
//!     S–L 12, L–XL 30). A tier's candidates are drawn at its ground's rate; those within a larger
//!     tier's radius of a standing pivot drop out; of the rest, one within the tier's radius of
//!     one of higher priority drops out (Matérn's hard core); the rest stand where their own tests
//!     pass. Each rate is the one that leaves the tier's share of its ground's density (OBSERVED
//!     per 10,000 grass tops 6 or more from another hex), its losses at the hex edge and under the
//!     larger tiers allowed for ([`candidate_rate`]).
//! - **UGC props**: a zone's `*_ugc_props` layer's prop (the archive's lone blueprint, read as a
//!   pad, [`AdventureGround::ugc_prop`]) at its rate per land column, its pivot over the least of
//!   its column's axis neighbours' tops (OBSERVED 2 of 2), every cell with the no-item bit; the
//!   decorations keep off its footprint (ours).
//!
//! Every draw is an integer hash and every rate an `f64` operation exact under IEEE 754, so the
//! layer is the same on every machine.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use libretrv_content::kiwi::Cell;

use super::land::Land;
use super::{Grown, Made, SkyGround};
use crate::adventure::decorations::{Decoration, WordRule, plant_of};
use crate::adventure::{AdventureGround, Plant, Recent};
use crate::columns::NO_ITEM_CELL_BIT;
use crate::dungeons::PlacedDungeon;
use crate::worldgen::mix;
use crate::worlds::adventure2::Adventure2;
use crate::worlds::{Biome, Realm};

/// How far a warped hex border may lie from the straight one, and a block (zones' `BORDER_REACH`,
/// 15, the warp's reach along both axes with a margin).
const WARP_MARGIN: f64 = 16.0;

/// The tiers, the largest first: their names in the file's `decor.tiers` and `decor.members`.
pub(in crate::adventure) const TIERS: [&str; 3] = ["XL", "L", "S"];

/// The tier of a blueprint the file's `decor.members` does not list (FACT, the plan: every other
/// blueprint is S).
const SMALL: usize = 2;

/// The edge of the squares candidates are drawn in, in blocks: at least the largest radius, so a
/// candidate's rivals lie in the squares around its own.
const SQUARE: i32 = 64;

/// The slots a square's candidates of a tier are drawn in: each holds one by a chance, a binomial
/// count near enough a Poisson one.
const SLOTS: u64 = 256;

/// The square-and-tier entries [`Memo`] keeps a generation (ours: some hundred squares around
/// the players).
const PIVOT_MEMO: usize = 4_096;

/// What a stage of the draw keeps of a square: its candidates its ground's rate keeps, those no
/// larger tier's pivot refuses, the pivots that stand, the props.
#[derive(Clone, Copy)]
enum Stage {
    Drawn = 0,
    Open = 1,
    Standing = 2,
    Props = 3,
}

/// A pivot of a tier: its decoration placed and its tier.
#[derive(Clone)]
pub(in crate::adventure) struct Pivot {
    pub(in crate::adventure) placed: Grown,
    pub(in crate::adventure) tier: usize,
}

/// What a candidate's tests refused it for ([`AdventureGround::refusals`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::adventure) enum Refused {
    /// Its top is no grass, or no natural ground holds it.
    Top,
    /// A pond plate covers it.
    Plate,
    /// A lot holds the column west of it.
    Lot,
    /// Another hex lies within its tier's radius.
    Hex,
    /// Its footprint meets a kit.
    Kit,
    /// Its footprint meets a UGC prop's.
    Prop,
}

/// What the top layer keeps for the next reads; a clone starts empty.
pub(in crate::adventure) struct Memo {
    drawn: Recent<(i32, i32, u8), Arc<[Candidate]>>,
    pivots: Recent<(i32, i32, u8), Arc<[Pivot]>>,
    props: Arc<Mutex<BTreeMap<String, Option<Arc<Decoration>>>>>,
    reach: Arc<OnceLock<i32>>,
}

impl Default for Memo {
    fn default() -> Self {
        Self {
            drawn: Recent::new(PIVOT_MEMO),
            pivots: Recent::new(PIVOT_MEMO),
            props: Arc::default(),
            reach: Arc::default(),
        }
    }
}

impl Clone for Memo {
    fn clone(&self) -> Self {
        Self::default()
    }
}

/// Which tops of a ground a plant grows on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum On {
    Grass,
    Dirt,
    Stone,
}

/// A ground's plants (the file's `plants` row): the rows drawn in order, the tops they grow on.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct GroundPlants {
    rows: Vec<Plant>,
    #[serde(default = "grass_only")]
    on: Vec<On>,
    #[serde(default, rename = "src")]
    _src: String,
}

fn grass_only() -> Vec<On> {
    vec![On::Grass]
}

/// The file's `decor` block.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DecorRow {
    words: WordRule,
    avoid_kits: bool,
    tiers: BTreeMap<String, f64>,
    #[serde(default)]
    edge: BTreeMap<String, f64>,
    members: BTreeMap<String, Vec<String>>,
    #[serde(default, rename = "src")]
    _src: String,
}

/// A decoration layer's row (`layers.<path>.decor`): its density per 10,000 clean grass tops, a
/// ground's own and what a ground's is drawn at for it to come out so, and its blueprints'
/// weights.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LayerRow {
    per_10k: f64,
    #[serde(default)]
    grounds: BTreeMap<String, f64>,
    #[serde(default)]
    tune: BTreeMap<String, f64>,
    weights: BTreeMap<String, u32>,
    #[serde(default, rename = "src")]
    _src: String,
}

/// A UGC layer's row (`layers.<path>.ugc`).
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct UgcRow {
    per_10k_land: f64,
    #[serde(default)]
    props: Vec<String>,
    #[serde(default)]
    margin: f64,
    #[serde(default, rename = "src")]
    _src: String,
}

/// A decoration layer: its f9 path, its blueprints by tier with their weights, and its candidate
/// rates per block column by tier, a ground's own.
#[derive(Debug)]
struct DecorLayer {
    path: String,
    kinds: [Vec<(String, u32)>; 3],
    rates: [f64; 3],
    grounds: Vec<(Biome, [f64; 3])>,
}

impl DecorLayer {
    fn rates(&self, biome: Biome) -> [f64; 3] {
        (self.grounds.iter())
            .find(|(own, _)| *own == biome)
            .map_or(self.rates, |(_, rates)| *rates)
    }
}

/// A UGC layer: its f9 path, its props' paths, its rate per land column and how far its pivot
/// keeps from another hex.
#[derive(Debug)]
struct UgcLayer {
    path: String,
    props: Vec<String>,
    rate: f64,
    margin: f64,
}

/// The file's top layer, read once.
#[derive(Debug)]
pub(in crate::adventure) struct TopLayer {
    rule: WordRule,
    avoid_kits: bool,
    /// The tiers' radii, the largest first ([`TIERS`]).
    radii: [f64; 3],
    layers: Vec<DecorLayer>,
    ugc: Vec<UgcLayer>,
    plants: Vec<(Biome, GroundPlants)>,
    /// Per tier, the highest candidate rate of any layer and ground: the draw's own.
    most: [f64; 3],
    ugc_most: f64,
}

/// The biome named `name` ([`Biome::name`]).
fn biome_named(name: &str) -> Biome {
    (Biome::ALL.into_iter())
        .find(|biome| biome.name() == name)
        .unwrap_or_else(|| panic!("top layer: no biome {name}"))
}

/// `e^x` for `x` in 0 to 12 by its series, in exact operations (as the spaced sampler's).
fn exp(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    for n in 1..80 {
        term *= x / f64::from(n);
        sum += term;
    }
    sum
}

/// The most a hard-core draw of radius `r` keeps of the disc's area (ours: short of the draw's
/// limit, where the candidates it needs grow without bound).
const KEPT_MOST: f64 = 0.95;

/// The candidates per block column a hard-core draw of radius `radius` needs to keep `kept` per
/// block column: `(1 - e^(-λA)) / A = kept` for `A` the disc's area (Matérn's first kind), solved by
/// bisection; at most [`KEPT_MOST`] of the disc.
fn candidate_rate(kept: f64, radius: f64) -> f64 {
    let area = std::f64::consts::PI * radius * radius;
    if area <= 0.0 || kept <= 0.0 {
        return kept.max(0.0);
    }
    let target = (kept * area).min(KEPT_MOST);
    let (mut low, mut high) = (0.0, 12.0);
    for _ in 0..64 {
        let middle = (low + high) / 2.0;
        if 1.0 - 1.0 / exp(middle) < target {
            low = middle;
        } else {
            high = middle;
        }
    }
    high / area
}

impl TopLayer {
    /// The top layer of `file`'s `plants`, `decor` and `layers` blocks; none where its `decor`
    /// block is empty.
    ///
    /// # Panics
    ///
    /// When a row does not read: the built-in file's tests read it.
    fn of(file: &Adventure2) -> Option<Self> {
        if file
            .decor
            .as_mapping()
            .is_none_or(serde_norway::Mapping::is_empty)
        {
            return None;
        }
        let decor: DecorRow = serde_norway::from_value(file.decor.clone())
            .unwrap_or_else(|e| panic!("{} decor: {e}", file.key));
        let radius = |tier: &str| {
            *decor
                .tiers
                .get(tier)
                .unwrap_or_else(|| panic!("{} decor.tiers.{tier}", file.key))
        };
        let radii = TIERS.map(radius);
        let mut members = BTreeMap::new();
        for (at, tier) in TIERS.iter().enumerate() {
            for name in decor.members.get(*tier).into_iter().flatten() {
                members.insert(name.clone(), at);
            }
        }
        // The share of a ground's clean tops (6 or more from another hex) a tier's pivot may stand
        // on, its radius or more from one.
        let edge = |at: usize| {
            decor
                .edge
                .get(TIERS[at])
                .copied()
                .unwrap_or(1.0)
                .clamp(0.05, 1.0)
        };
        let (mut layers, mut ugc) = (Vec::new(), Vec::new());
        let rows = file.layers.as_mapping().into_iter().flatten();
        for (path, row) in rows {
            let path = path
                .as_str()
                .unwrap_or_else(|| panic!("{} layers: a key", file.key));
            if let Some(row) = row.get("decor") {
                let row: LayerRow = serde_norway::from_value(row.clone())
                    .unwrap_or_else(|e| panic!("{} layers.{path}.decor: {e}", file.key));
                let total: u32 = row.weights.values().sum();
                let mut kinds: [Vec<(String, u32)>; 3] = Default::default();
                for (name, &weight) in &row.weights {
                    let at = members.get(name).copied().unwrap_or(SMALL);
                    kinds[at].push((name.clone(), weight));
                }
                let shares = kinds.each_ref().map(|kinds| {
                    let weight: u32 = kinds.iter().map(|(_, w)| w).sum();
                    f64::from(weight) / f64::from(total.max(1))
                });
                // Per tier: its kept density on the ground's clean tops, over the share of them it
                // may stand on (its hex edge, the larger tiers' radii), as a candidate rate.
                let rates = |per_10k: f64| {
                    let mut free = 1.0;
                    std::array::from_fn(|at| {
                        let kept = per_10k / 10_000.0 * shares[at];
                        let rate = candidate_rate(kept / (edge(at) * free), radii[at]);
                        let area = std::f64::consts::PI * radii[at] * radii[at];
                        free *= (1.0 - kept * area).max(0.1);
                        rate
                    })
                };
                let tune = |name: &str| row.tune.get(name).copied().unwrap_or(1.0);
                let grounds = (row.grounds.iter())
                    .map(|(name, &per_10k)| (biome_named(name), rates(per_10k * tune(name))))
                    .collect();
                layers.push(DecorLayer {
                    path: path.to_owned(),
                    kinds,
                    rates: rates(row.per_10k),
                    grounds,
                });
            }
            if let Some(row) = row.get("ugc") {
                let row: UgcRow = serde_norway::from_value(row.clone())
                    .unwrap_or_else(|e| panic!("{} layers.{path}.ugc: {e}", file.key));
                ugc.push(UgcLayer {
                    path: path.to_owned(),
                    props: row.props,
                    rate: row.per_10k_land / 10_000.0,
                    margin: row.margin,
                });
            }
        }
        let plants = (file.plants.as_mapping().into_iter().flatten())
            .map(|(name, row)| {
                let name = name
                    .as_str()
                    .unwrap_or_else(|| panic!("{} plants: a key", file.key));
                let row: GroundPlants = serde_norway::from_value(row.clone())
                    .unwrap_or_else(|e| panic!("{} plants.{name}: {e}", file.key));
                (biome_named(name), row)
            })
            .collect();
        let mut most = [0.0_f64; 3];
        for layer in &layers {
            let all = std::iter::once(&layer.rates).chain(layer.grounds.iter().map(|(_, r)| r));
            for rates in all {
                for (most, rate) in most.iter_mut().zip(rates) {
                    *most = most.max(*rate);
                }
            }
        }
        let ugc_most = ugc.iter().map(|layer| layer.rate).fold(0.0, f64::max);
        Some(Self {
            rule: decor.words,
            avoid_kits: decor.avoid_kits,
            radii,
            layers,
            ugc,
            plants,
            most,
            ugc_most,
        })
    }

    /// The top layer of the built-in file `file`, read once.
    fn of_file(file: &'static Adventure2) -> Option<&'static Self> {
        type Read = Vec<(&'static Adventure2, Option<&'static TopLayer>)>;
        static READ: OnceLock<Mutex<Read>> = OnceLock::new();
        let mut read =
            (READ.get_or_init(Mutex::default).lock()).unwrap_or_else(PoisonError::into_inner);
        if let Some(&(_, top)) = read.iter().find(|(at, _)| std::ptr::eq(*at, file)) {
            return top;
        }
        // A file or two, read once a process: kept for the process's life.
        let top: Option<&'static Self> = Self::of(file).map(|top| &*Box::leak(Box::new(top)));
        read.push((file, top));
        top
    }

    /// The first decoration layer of `layers` (a zone's f9) it has a row of.
    fn decor_of(&self, layers: &[&str]) -> Option<&DecorLayer> {
        (layers.iter()).find_map(|path| self.layers.iter().find(|layer| layer.path == *path))
    }

    /// The first UGC layer of `layers` it has a row of with a rate.
    fn ugc_of(&self, layers: &[&str]) -> Option<&UgcLayer> {
        (layers.iter()).find_map(|path| {
            (self.ugc.iter()).find(|layer| layer.path == *path && layer.rate > 0.0)
        })
    }
}

/// A candidate of a square: its block column, its priority and its seed.
#[derive(Clone, Copy)]
struct Candidate {
    at: [i32; 2],
    priority: u64,
    seed: u64,
}

/// The draw's fraction of `hash`, in `[0, 1)`: its top 53 bits, exact in an f64.
fn unit(hash: u64) -> f64 {
    (hash >> 11) as f64 / (1u64 << 53) as f64
}

/// The candidates of the square `(gx, gz)` drawn at `rate` per block column, salted by `salt`.
fn candidates(seed: u64, salt: u64, rate: f64, gx: i32, gz: i32) -> Vec<Candidate> {
    let square = mix(seed ^ mix(salt ^ mix((gx as u64) ^ mix(gz as u64 ^ 0x5C))));
    let chance = (rate * f64::from(SQUARE * SQUARE) / SLOTS as f64).min(1.0);
    (0..SLOTS)
        .map(|slot| mix(square ^ mix(slot ^ 0xDEC0)))
        .filter(|&seed| unit(seed) < chance)
        .map(|seed| {
            // Within the square: the conversions are exact.
            let along = |salt: u64| (mix(seed ^ salt) % SQUARE as u64) as i32;
            Candidate {
                at: [gx * SQUARE + along(1), gz * SQUARE + along(2)],
                priority: mix(seed ^ 3),
                seed,
            }
        })
        .collect()
}

/// The memo's entry `(gx, gz, stage, tier)`, worked out by `make` when it holds none.
fn memoized<T: ?Sized>(
    kept: &Recent<(i32, i32, u8), Arc<T>>,
    (gx, gz): (i32, i32),
    stage: Stage,
    tier: usize,
    make: impl FnOnce() -> Arc<T>,
) -> Arc<T> {
    // A few stages and tiers: the conversion is exact.
    let key = (gx, gz, (stage as u8) << 2 | tier as u8);
    if let Some(found) = kept.get(&key) {
        return found;
    }
    let found = make();
    kept.put(key, Arc::clone(&found));
    found
}

/// The square holding the block coordinate `v`.
fn square_of(v: i32) -> i32 {
    v.div_euclid(SQUARE)
}

/// Whether the pivots at `a` and `b` stand nearer than `radius`.
fn within(a: [i32; 3], b: [i32; 3], radius: f64) -> bool {
    let (dx, dz) = (f64::from(a[0] - b[0]), f64::from(a[2] - b[2]));
    dx * dx + dz * dz < radius * radius
}

/// Whether the boxes `a` and `b` (lowest and highest block columns) meet.
fn meets(a: ([i32; 2], [i32; 2]), b: ([i32; 2], [i32; 2])) -> bool {
    (0..2).all(|axis| a.1[axis] >= b.0[axis] && a.0[axis] <= b.1[axis])
}

/// Whether every block column within `radius` of the block column `(x, z)` lies in its hex
/// (module docs): far inside its straight cell no warp reaches, else each column of the disc.
fn clear_of_hexes(land: &Land, x: i32, z: i32, radius: f64) -> bool {
    let layout = land.layout();
    let hex = layout.column_hex(x, z);
    let [px, pz] = layout.column_point(x, z);
    if layout.border_distance(hex, px, pz) > radius + WARP_MARGIN {
        return true;
    }
    // A few tens of blocks: the conversion is exact.
    let reach = radius.ceil() as i32;
    for dx in -reach..=reach {
        for dz in -reach..=reach {
            let near = f64::from(dx * dx + dz * dz) < radius * radius;
            if near && layout.column_hex(x + dx, z + dz) != hex {
                return false;
            }
        }
    }
    true
}

impl AdventureGround {
    /// The props of its file's UGC layer `list` (a zone's f9 path), where it stands any: read as
    /// pads by the shrines ([`AdventureGround::ugc_prop`]).
    pub(in crate::adventure) fn ugc_props_of(&self, list: &str) -> Option<&'static [String]> {
        let ugc = self.top_layer()?.ugc_of(&[list])?;
        Some(ugc.props.as_slice())
    }

    /// Its file's top layer, where its file gives one (the Skylands').
    fn top_layer(&self) -> Option<&'static TopLayer> {
        match self.recipe.realm {
            Realm::Adventure2(key) => TopLayer::of_file(key.file()),
            _ => None,
        }
    }

    /// Stages 4 and 5 of the Skylands' block column `(x, z)`, whose natural cells and ore are
    /// `cells`: its plant, then its decorations and props (module docs); the plant left on it,
    /// with its height.
    pub(in crate::adventure) fn decorated(
        &self,
        sky: &SkyGround,
        cells: &mut Vec<(i32, Cell)>,
        x: i32,
        z: i32,
    ) -> Option<(i32, &'static Plant)> {
        let Some(top) = self.top_layer() else {
            let mut plant = sky.plant_on(cells, x, z);
            sky.decorate(cells, &mut plant, x, z);
            return plant;
        };
        let mut plant = plant_on(sky.land(), top, cells, x, z);
        let placed = self.decor_in(sky, [x, z], [x, z]);
        let mut written = Vec::new();
        // The first one's cell where two meet: the last stamped first.
        for grown in placed.iter().rev() {
            let (lx, lz) = grown.local(x, z);
            let decoration = &grown.decoration;
            let words = decoration.words(lx, lz);
            for (&(dy, cell), &word) in decoration.column(lx, lz).iter().zip(words) {
                let y = grown.origin[1] + dy;
                if !(0..256).contains(&y) {
                    continue;
                }
                let cell = top.rule.cell(cell, word, grown.turns, decoration.marks());
                match cells.binary_search_by_key(&y, |(at, _)| *at) {
                    Ok(at) => cells[at].1 = cell,
                    Err(at) => cells.insert(at, (y, cell)),
                }
                written.push(y);
            }
        }
        // A plant stands under the open sky: a decoration cell over its ground takes it.
        if let Some((at, _)) = plant.filter(|(at, _)| written.iter().any(|y| *y >= at - 1)) {
            if !written.contains(&at) {
                cells.retain(|(y, _)| *y != at);
            }
            plant = None;
        }
        plant
    }

    /// The Skylands' decorations and props whose footprints reach the box from `low` to `high`
    /// (block columns, both inclusive): the props first, then the tiers, the largest first, each
    /// in square order. What [`AdventureGround::decorated`] stands, the springs of the water's
    /// pour.
    pub(in crate::adventure) fn decor_in(
        &self,
        sky: &SkyGround,
        low: [i32; 2],
        high: [i32; 2],
    ) -> Vec<Grown> {
        let Some(top) = self.top_layer() else {
            return sky.grown_in(low, high);
        };
        let reach = self.decor_reach(top);
        let (xs, zs) = (
            square_of(low[0].saturating_sub(reach))..=square_of(high[0].saturating_add(reach)),
            square_of(low[1].saturating_sub(reach))..=square_of(high[1].saturating_add(reach)),
        );
        let reaches = |grown: &Grown| meets(grown.bounds(), (low, high));
        let mut found = Vec::new();
        for gx in xs.clone() {
            for gz in zs.clone() {
                let props = self.props_of(sky, top, gx, gz);
                found.extend(
                    props
                        .iter()
                        .map(|p| &p.placed)
                        .filter(|g| reaches(g))
                        .cloned(),
                );
            }
        }
        for tier in 0..TIERS.len() {
            for gx in xs.clone() {
                for gz in zs.clone() {
                    let standing = self.standing(sky, top, gx, gz, tier);
                    found.extend(
                        standing
                            .iter()
                            .map(|p| &p.placed)
                            .filter(|g| reaches(g))
                            .cloned(),
                    );
                }
            }
        }
        found
    }

    /// `made`, the block column `(x, z)` through its kits, with the block entities its props'
    /// cells carry where those cells still stand (a decoration's cells carry none).
    pub(in crate::adventure) fn with_decor_records(
        &self,
        sky: &SkyGround,
        made: Made,
        x: i32,
        z: i32,
    ) -> Made {
        let Some(top) = self.top_layer().filter(|top| top.ugc_most > 0.0) else {
            return made;
        };
        let reach = self.decor_reach(top);
        let mut records = made.records.to_vec();
        let mut added = false;
        for gx in square_of(x - reach)..=square_of(x + reach) {
            for gz in square_of(z - reach)..=square_of(z + reach) {
                for prop in self.props_of(sky, top, gx, gz).iter() {
                    let grown = &prop.placed;
                    let (lx, lz) = grown.local(x, z);
                    for &(dy, cell) in grown.decoration.column(lx, lz) {
                        let y = grown.origin[1] + dy;
                        let Some(body) = grown.body(x, y, z) else {
                            continue;
                        };
                        let standing = made.cell(y).kind == cell.kind;
                        if standing && !records.iter().any(|(at, _)| *at == y) {
                            records.push((y, body.to_vec()));
                            added = true;
                        }
                    }
                }
            }
        }
        if !added {
            return made;
        }
        records.sort_by_key(|(y, _)| *y);
        Made {
            records: records.into(),
            ..made
        }
    }

    /// How far a footprint of the file's decorations and props reaches from its pivot.
    fn decor_reach(&self, top: &TopLayer) -> i32 {
        *self.isles.decor.reach.get_or_init(|| {
            let kinds = (top.layers.iter()).flat_map(|layer| layer.kinds.iter().flatten());
            let decorations = kinds.filter_map(|(name, _)| self.decorations.get(name));
            let props = (top.ugc.iter()).flat_map(|layer| layer.props.iter());
            let props = props.filter_map(|path| self.ugc_prop(path));
            (decorations.map(|d| d.reach()))
                .chain(props.map(|p| p.reach()))
                .fold(0, i32::max)
        })
    }

    /// The UGC prop of the archive's lone blueprint `path` (a pad's, data/kits.yaml), read once:
    /// a decoration of that name where the ground's decorations hold one, else the kits' or the
    /// pads' blueprint of that name, every cell with the no-item bit ([`Decoration::from_piece`]);
    /// none where neither holds it.
    pub(in crate::adventure) fn ugc_prop(&self, path: &str) -> Option<Arc<Decoration>> {
        let lock = || (self.isles.decor.props.lock()).unwrap_or_else(PoisonError::into_inner);
        if let Some(found) = lock().get(path) {
            return found.clone();
        }
        let read = || {
            if let Some(own) = self.decorations.get(path) {
                return Some(Arc::clone(own));
            }
            let kits = self.kits();
            let (kit, source) = match kits.named(path) {
                Some(kit) => (kit, kits.source()),
                None => {
                    let pads = self.shrines.outposts.as_ref()?;
                    (pads.named(path)?, pads.source())
                }
            };
            let cells = source.cells(&kit.pieces.first()?.shape).ok()?;
            Some(Arc::new(Decoration::from_piece(
                path,
                &cells,
                NO_ITEM_CELL_BIT,
            )))
        };
        let found = read();
        lock().insert(path.to_owned(), found.clone());
        found
    }

    /// The candidates of `tier` in the square `(gx, gz)` that its ground's rate keeps: drawn at the
    /// file's highest rate, each kept by its own's share of it.
    fn drawn(
        &self,
        sky: &SkyGround,
        top: &TopLayer,
        gx: i32,
        gz: i32,
        tier: usize,
    ) -> Arc<[Candidate]> {
        memoized(
            &self.isles.decor.drawn,
            (gx, gz),
            Stage::Drawn,
            tier,
            || {
                let land = sky.land();
                let drawn = candidates(
                    land.seed(),
                    0xDEC0_0000 ^ tier as u64,
                    top.most[tier],
                    gx,
                    gz,
                );
                let rate = |c: &Candidate| {
                    let [x, z] = c.at;
                    let zone = land.zone_at(x, z)?;
                    let layer = top.decor_of(&self.recipe.zones[zone].layers)?;
                    Some(layer.rates(land.biome_at(x, z)?)[tier])
                };
                (drawn.into_iter())
                    .filter(|c| {
                        rate(c).is_some_and(|rate| unit(mix(c.seed ^ 1)) * top.most[tier] < rate)
                    })
                    .collect()
            },
        )
    }

    /// The drawn candidates of `tier` in the square `(gx, gz)` that no standing pivot of a larger
    /// tier holds within its radius.
    fn open_in(
        &self,
        sky: &SkyGround,
        top: &TopLayer,
        gx: i32,
        gz: i32,
        tier: usize,
    ) -> Arc<[Candidate]> {
        memoized(&self.isles.decor.drawn, (gx, gz), Stage::Open, tier, || {
            let drawn = self.drawn(sky, top, gx, gz, tier);
            let mut larger = Vec::new();
            for at in 0..tier {
                for ax in gx - 1..=gx + 1 {
                    for az in gz - 1..=gz + 1 {
                        larger.extend(self.standing(sky, top, ax, az, at).iter().cloned());
                    }
                }
            }
            (drawn.iter())
                .filter(|c| {
                    let at = [c.at[0], 0, c.at[1]];
                    !(larger.iter()).any(|o| within(at, o.placed.origin, top.radii[o.tier]))
                })
                .copied()
                .collect()
        })
    }

    /// The pivots of `tier` standing in the square `(gx, gz)`: its open candidates that no open one
    /// of higher priority holds within the tier's radius, the squares around it's included, and
    /// that pass every test of their own ([`AdventureGround::pivot`]).
    fn standing(
        &self,
        sky: &SkyGround,
        top: &TopLayer,
        gx: i32,
        gz: i32,
        tier: usize,
    ) -> Arc<[Pivot]> {
        memoized(
            &self.isles.decor.pivots,
            (gx, gz),
            Stage::Standing,
            tier,
            || {
                self.kept(sky, top, gx, gz, tier)
                    .into_iter()
                    .filter_map(|c| self.pivot(sky, top, tier, c).ok())
                    .collect()
            },
        )
    }

    /// The open candidates of `tier` in the square `(gx, gz)` that no open one of higher priority
    /// holds within the tier's radius.
    fn kept(
        &self,
        sky: &SkyGround,
        top: &TopLayer,
        gx: i32,
        gz: i32,
        tier: usize,
    ) -> Vec<Candidate> {
        let own = self.open_in(sky, top, gx, gz, tier);
        let mut rivals = Vec::new();
        for ax in gx - 1..=gx + 1 {
            for az in gz - 1..=gz + 1 {
                rivals.extend(self.open_in(sky, top, ax, az, tier).iter().copied());
            }
        }
        let radius = top.radii[tier];
        let at = |c: &Candidate| [c.at[0], 0, c.at[1]];
        (own.iter())
            .filter(|c| {
                !(rivals.iter()).any(|o| o.priority > c.priority && within(at(c), at(o), radius))
            })
            .copied()
            .collect()
    }

    /// The UGC props standing from the square `(gx, gz)` (module docs).
    fn props_of(&self, sky: &SkyGround, top: &TopLayer, gx: i32, gz: i32) -> Arc<[Pivot]> {
        memoized(&self.isles.decor.pivots, (gx, gz), Stage::Props, 0, || {
            if top.ugc_most <= 0.0 {
                return Arc::default();
            }
            let seed = sky.land().seed();
            let drawn = candidates(seed, 0x09C_0000, top.ugc_most, gx, gz);
            drawn
                .into_iter()
                .filter_map(|c| self.prop(sky, top, c))
                .collect()
        })
    }

    /// The UGC prop the candidate `c` stands, if one does (module docs).
    fn prop(&self, sky: &SkyGround, top: &TopLayer, c: Candidate) -> Option<Pivot> {
        let land = sky.land();
        let [x, z] = c.at;
        let zone = land.zone_at(x, z)?;
        let layer = top.ugc_of(&self.recipe.zones[zone].layers)?;
        if unit(mix(c.seed ^ 1)) * top.ugc_most >= layer.rate || layer.props.is_empty() {
            return None;
        }
        // A few props: the conversion is exact.
        let path = &layer.props[(mix(c.seed ^ 2) % layer.props.len() as u64) as usize];
        let prop = self.ugc_prop(path)?;
        let tops = [(x, z), (x - 1, z), (x + 1, z), (x, z - 1), (x, z + 1)]
            .map(|(ax, az)| land.natural_top(ax, az).map(|(y, _)| y));
        let least = tops[1..].iter().copied().min()??;
        if tops[0].is_none() || land.plated(x, z) || self.lot_of(x - 1, z).is_some() {
            return None;
        }
        if !clear_of_hexes(land, x, z, layer.margin) {
            return None;
        }
        // Two bits: the conversion is exact.
        let turns = (mix(c.seed ^ 3) & 3) as u8;
        let placed = Grown {
            origin: [x, least + 1, z],
            turns,
            decoration: prop,
            floor: true,
        };
        let bounds = placed.bounds();
        let on_lot = (bounds.0[0]..=bounds.1[0])
            .step_by(4)
            .chain([bounds.1[0]])
            .any(|lx| {
                (bounds.0[1]..=bounds.1[1])
                    .step_by(4)
                    .chain([bounds.1[1]])
                    .any(|lz| self.lot_of(lx, lz).is_some())
            });
        if on_lot || (top.avoid_kits && self.meets_dungeon(bounds.0, bounds.1)) {
            return None;
        }
        Some(Pivot { placed, tier: 0 })
    }

    /// The decoration of `tier` the candidate `c` stands, if every test of its own passes it
    /// (module docs).
    fn pivot(
        &self,
        sky: &SkyGround,
        top: &TopLayer,
        tier: usize,
        c: Candidate,
    ) -> Result<Pivot, Refused> {
        let land = sky.land();
        let [x, z] = c.at;
        let zone = land.zone_at(x, z).ok_or(Refused::Top)?;
        let layer = top
            .decor_of(&self.recipe.zones[zone].layers)
            .ok_or(Refused::Top)?;
        let kinds: Vec<(&Arc<Decoration>, u32)> = (layer.kinds[tier].iter())
            .filter_map(|(name, weight)| Some((self.decorations.get(name)?, *weight)))
            .collect();
        let total: u64 = kinds.iter().map(|&(_, weight)| u64::from(weight)).sum();
        if total == 0 {
            return Err(Refused::Top);
        }
        let mut pick = mix(c.seed ^ 2) % total;
        let mut chosen = kinds[0].0;
        for &(decoration, weight) in &kinds {
            if pick < u64::from(weight) {
                chosen = decoration;
                break;
            }
            pick -= u64::from(weight);
        }
        let ground = land.ground_at(x, z).ok_or(Refused::Top)?;
        let column = land.column(x, z);
        let &(y, cell) = column.last().ok_or(Refused::Top)?;
        if cell != land.cells(ground).grass {
            return Err(Refused::Top);
        }
        if land.plated(x, z) {
            return Err(Refused::Plate);
        }
        if self.lot_of(x - 1, z).is_some() {
            return Err(Refused::Lot);
        }
        if !clear_of_hexes(land, x, z, top.radii[tier]) {
            return Err(Refused::Hex);
        }
        // Two bits: the conversion is exact.
        let turns = (mix(c.seed ^ 3) & 3) as u8;
        let placed = Grown {
            origin: [x, y + 1, z],
            turns,
            decoration: Arc::clone(chosen),
            floor: true,
        };
        let bounds = placed.bounds();
        if top.avoid_kits && self.kit_refuses([x, z], bounds) {
            return Err(Refused::Kit);
        }
        let (gx, gz) = (square_of(x), square_of(z));
        for ax in gx - 1..=gx + 1 {
            for az in gz - 1..=gz + 1 {
                let props = self.props_of(sky, top, ax, az);
                if props.iter().any(|p| meets(p.placed.bounds(), bounds)) {
                    return Err(Refused::Prop);
                }
            }
        }
        Ok(Pivot { placed, tier })
    }

    /// Whether a kit refuses a pivot at `(x, z)` whose footprint runs from `low` to `high` (module
    /// docs): a kit on the ground whose footprints hold the pivot, a spawn pad or a kit in the air
    /// near the footprint.
    fn kit_refuses(&self, [x, z]: [i32; 2], (low, high): ([i32; 2], [i32; 2])) -> bool {
        self.meets_shrine(low, high)
            || !self.dungeons_covering(x, z, 0).is_empty()
            || self.meets_kit(low, high, PlacedDungeon::in_air)
    }

    /// How many of the candidates of `tier` the draw keeps in the square `(gx, gz)` each test of
    /// their own refused, and how many passed them all (the tests' measure).
    #[cfg(test)]
    pub(in crate::adventure) fn refusals(
        &self,
        gx: i32,
        gz: i32,
        tier: usize,
    ) -> (BTreeMap<Refused, usize>, usize) {
        let (sky, top) = (self.sky.as_ref().unwrap(), self.top_layer().unwrap());
        let (mut refused, mut passed) = (BTreeMap::new(), 0);
        for c in self.kept(sky, top, gx, gz, tier) {
            match self.pivot(sky, top, tier, c) {
                Ok(_) => passed += 1,
                Err(why) => *refused.entry(why).or_default() += 1,
            }
        }
        (refused, passed)
    }

    /// The pivots standing whose pivot lies in the box from `low` to `high` (block columns, both
    /// inclusive), with their tiers, the props' tier 3 (the tests' measure).
    #[cfg(test)]
    pub(in crate::adventure) fn pivots_in(&self, low: [i32; 2], high: [i32; 2]) -> Vec<Pivot> {
        let (sky, top) = (self.sky.as_ref().unwrap(), self.top_layer().unwrap());
        let inside = |p: &Pivot| {
            let [x, _, z] = p.placed.origin;
            (low[0]..=high[0]).contains(&x) && (low[1]..=high[1]).contains(&z)
        };
        let mut found = Vec::new();
        for gx in square_of(low[0])..=square_of(high[0]) {
            for gz in square_of(low[1])..=square_of(high[1]) {
                for p in self.props_of(sky, top, gx, gz).iter().filter(|p| inside(p)) {
                    found.push(Pivot {
                        tier: 3,
                        ..p.clone()
                    });
                }
                for tier in 0..TIERS.len() {
                    let standing = self.standing(sky, top, gx, gz, tier);
                    found.extend(standing.iter().filter(|p| inside(p)).cloned());
                }
            }
        }
        found
    }
}

/// The plant drawn on the top of the block column `(x, z)` of `land` whose cells are `cells`, put
/// over it: its ground's row's (`top.plants`) where its top is one it grows on.
fn plant_on(
    land: &Land,
    top: &'static TopLayer,
    cells: &mut Vec<(i32, Cell)>,
    x: i32,
    z: i32,
) -> Option<(i32, &'static Plant)> {
    let &(y, cell) = cells.last()?;
    let biome = land.biome_at(x, z)?;
    let ground = land.ground_at(x, z)?;
    let (_, row) = top.plants.iter().find(|(own, _)| *own == biome)?;
    let own = land.cells(ground);
    let on = |on: &On| match on {
        On::Grass => cell == own.grass,
        On::Dirt => cell == own.dirt,
        On::Stone => cell == own.stone,
    };
    if !row.on.iter().any(on) || y + 1 >= 256 {
        return None;
    }
    let draw = mix(land.seed() ^ mix(0x9_1A48 ^ mix((x as u64) ^ mix(z as u64))));
    let (cell, plant) = plant_of(&row.rows, draw)?;
    cells.push((y + 1, cell));
    Some((y + 1, plant))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use libretrv_content::dungeon::{PieceCell, PieceCells};
    use libretrv_content::kiwi::Cell;

    use super::{TIERS, TopLayer};
    use crate::adventure::sky::{SkyGround, UPDRAFT_SOURCE};
    use crate::adventure::tests::template;
    use crate::adventure::{AdventureGround, Decoration, Decorations, WATER_KIND};
    use crate::columns::NO_ITEM_CELL_BIT;
    use crate::worlds::adventure2::SKYLANDS;
    use crate::worlds::{Biome, TierWorld, WorldKey, ZoneLevel};
    use crate::zones::Hex;

    /// The UGC prop of zone 7.
    const PROP: &str = "shrine/highlands/e_higlands_updrafthouse_succoz";

    /// Made-up blueprints of every name the file's layers weigh: a trunk of kind 21 from a cell
    /// under the pivot under a crown as wide as its tier's (S 3, L 5, XL 9), each turn of word
    /// `b` 0; a tower an updraft source on its crown (`b` 1), a water rock a still water cell on
    /// it. And the UGC prop, a 5 × 5 hut read as a pad.
    fn made_up(top: &TopLayer) -> Arc<Decorations> {
        let wood = |y| {
            (
                [0, y, 0],
                Cell {
                    kind: 21,
                    data: 0x0060_4020,
                    light: 0,
                },
            )
        };
        let mut made: Vec<Decoration> = Vec::new();
        for (tier, kinds) in top
            .layers
            .iter()
            .flat_map(|layer| layer.kinds.iter().enumerate())
        {
            for (name, _) in kinds {
                let reach = [4, 2, 1][tier];
                let mut cells: Vec<([i32; 3], Cell)> = (-1..4).map(wood).collect();
                for (x, z) in (-reach..=reach).flat_map(|x| (-reach..=reach).map(move |z| (x, z))) {
                    cells.push((
                        [x, 4, z],
                        Cell {
                            kind: 21,
                            data: 0x0030_8030,
                            light: 0,
                        },
                    ));
                }
                if name.contains("tower") {
                    let source = Cell {
                        kind: UPDRAFT_SOURCE,
                        data: 0x0800_00A2,
                        light: 0,
                    };
                    cells.push(([0, 5, 0], source));
                }
                if name.contains("water") {
                    cells.push((
                        [1, 5, 0],
                        Cell {
                            kind: WATER_KIND,
                            data: 0x0010_2030,
                            light: 0,
                        },
                    ));
                }
                made.push(Decoration::new(name.clone(), cells));
            }
        }
        let hut = (-2..=2)
            .flat_map(|x| (-2..=2).flat_map(move |z| (0..4).map(move |y| [x, y, z])))
            .map(|pos| PieceCell {
                pos,
                kind: 24,
                data: 0x0050_5050,
            });
        let cells = PieceCells {
            cells: hut.collect(),
            ..PieceCells::default()
        };
        made.push(Decoration::from_piece(PROP, &cells, NO_ITEM_CELL_BIT));
        Arc::new(Decorations::new(made))
    }

    /// Made-up lairs: a Radiant air lair of the radiant islands, a 7 × 7 deck about its plug, and
    /// an undead land lair, a 25 × 25 one.
    fn lairs() -> crate::dungeons::Kits {
        use libretrv_content::blueprint::BoundingBox;
        use libretrv_content::dungeon::{Joint, Kit, KitKind, KitPiece, PieceShape};
        let mut source = crate::dungeons::MemoryPieces::new();
        // The kit `name` of the one piece `deck`, a deck `reach` about its plug.
        let mut deck = |name: &str, deck: &str, reach: i32| {
            let cells = (-reach..=reach)
                .flat_map(|x| {
                    (-reach..=reach).map(move |z| PieceCell {
                        pos: [x, 0, z],
                        kind: 21,
                        data: 0,
                    })
                })
                .collect();
            let path = std::path::PathBuf::from(format!("{deck}.blueprint"));
            source.insert(
                path.clone(),
                PieceCells {
                    cells,
                    ..PieceCells::default()
                },
            );
            let joint = |number, pos| Joint {
                number,
                turns: 0,
                pos,
            };
            let shape = PieceShape {
                name: deck.into(),
                path,
                plug: joint(0, [0, 0, 0]),
                sockets: Vec::new(),
                tags: vec![joint(4, [0, 1, 0])],
                bounds: BoundingBox {
                    min: [-reach, 0, -reach],
                    max: [reach, 1, reach],
                },
                collisions: Vec::new(),
                // A small deck: the conversion is exact.
                cells: ((2 * reach + 1) * (2 * reach + 1)) as usize,
            };
            Kit {
                name: name.into(),
                kind: KitKind::Lair,
                pieces: vec![KitPiece {
                    shape: Arc::new(shape),
                    quantity: 1,
                    weight: 1.0,
                }],
                bounds: None,
                skipped: Vec::new(),
                folder: String::new(),
                captured: false,
            }
        };
        // Of the kits zone 12's and zone 8's lair pools draw (data/kits.yaml
        // `adventure2/lair_radiant`, `adventure2/lair_undead`).
        let kits = vec![
            (
                deck("lair/radiant/water", "deck", 3),
                vec![Biome::RadiantIslands],
            ),
            (
                deck("lair/undead/altar", "altar", 12),
                vec![Biome::IslandsUndead],
            ),
        ];
        crate::dungeons::Kits::with_biomes(kits, Arc::new(source))
    }

    /// The Skylands of `seed` with the made-up blueprints and lairs.
    fn skylands(seed: u32) -> AdventureGround {
        let key = WorldKey::of(SKYLANDS).unwrap();
        let world = TierWorld::adventure2(key, ZoneLevel::new(8).unwrap(), seed);
        let top = TopLayer::of_file(key.file()).unwrap();
        AdventureGround::new(world, template())
            .unwrap()
            .with_decorations(made_up(top))
            .with_dungeons(lairs())
    }

    /// The hexes within ten rings whose site's ground is `biome` and whose zone lists the layer
    /// ending `layer`.
    fn hexes_of(g: &AdventureGround, biome: Biome, layer: &str) -> Vec<Hex> {
        let land = g.sky.as_ref().unwrap().land();
        let all = (-10..=10).flat_map(|q| (-10..=10).map(move |r| Hex::new(q, r)));
        all.filter(|&hex| {
            let [x, z] = g.layout().site(hex).map(|v| v.floor() as i32);
            let zone = land.zone_at(x, z).map(|zone| &g.recipe.zones[zone]);
            g.layout().column_hex(x, z) == hex
                && land.biome_at(x, z) == Some(biome)
                && zone.is_some_and(|zone| zone.layers.iter().any(|l| l.ends_with(layer)))
        })
        .collect()
    }

    /// One hex's window: its columns' hexes, its clean grass tops (no lot or kit, 6 or more from
    /// another hex), its pivots, its open tops and their plants by row.
    struct Window {
        clean: usize,
        pivots: Vec<super::Pivot>,
        open: usize,
        plants: BTreeMap<(u16, u32), usize>,
        /// Each pivot's distance to the nearest column of another hex.
        clear: Vec<(usize, f64)>,
    }

    fn window(g: &AdventureGround, sky: &SkyGround, hex: Hex, plants_too: bool) -> Window {
        const HALF: i32 = 100;
        let land = sky.land();
        let [cx, cz] = g.layout().site(hex).map(|v| v.floor() as i32);
        let side = (2 * HALF + 1) as usize;
        let at = |x: i32, z: i32| ((x - cx + HALF) as usize) * side + (z - cz + HALF) as usize;
        let mut hexes = vec![hex; side * side];
        for x in cx - HALF..=cx + HALF {
            for z in cz - HALF..=cz + HALF {
                hexes[at(x, z)] = g.layout().column_hex(x, z);
            }
        }
        // The distance to the nearest column of another hex, up to `most`.
        let border = |x: i32, z: i32, most: i32| {
            let mut best = f64::from(most);
            for dx in -most..=most {
                for dz in -most..=most {
                    let (ax, az) = (x + dx, z + dz);
                    let inside = (ax - cx).abs() <= HALF && (az - cz).abs() <= HALF;
                    if inside && hexes[at(ax, az)] != hex {
                        best = best.min(f64::from(dx * dx + dz * dz).sqrt());
                    }
                }
            }
            best
        };
        let biome = land.biome_at(cx, cz);
        let (mut clean, mut open, mut plants) = (0, 0, BTreeMap::new());
        for x in cx - HALF + 8..=cx + HALF - 8 {
            for z in cz - HALF + 8..=cz + HALF - 8 {
                if hexes[at(x, z)] != hex || land.biome_at(x, z) != biome {
                    continue;
                }
                let Some(ground) = land.ground_at(x, z) else {
                    continue;
                };
                let grass = land.cells(ground).grass;
                let column = land.column(x, z);
                let lot = g.lot_of(x, z).is_some() || !g.dungeons_covering(x, z, 0).is_empty();
                let top = column.last().is_some_and(|&(_, cell)| cell == grass);
                if top && !lot && !land.plated(x, z) && border(x, z, 6) >= 6.0 {
                    clean += 1;
                }
                if !plants_too {
                    continue;
                }
                let made = g.islands_dry(sky, x, z);
                let cell = made.cell(made.top_solid());
                let row = super::TopLayer::of_file(WorldKey::of(SKYLANDS).unwrap().file());
                let row = row
                    .unwrap()
                    .plants
                    .iter()
                    .find(|(own, _)| Some(*own) == biome);
                let own = land.cells(ground);
                let on = |on: &super::On| match on {
                    super::On::Grass => cell == own.grass,
                    super::On::Dirt => cell == own.dirt,
                    super::On::Stone => cell == own.stone,
                };
                if row.is_some_and(|(_, row)| row.on.iter().any(on)) {
                    open += 1;
                    if let Some((_, plant)) = made.plant {
                        *plants.entry((plant.kind, plant.value)).or_default() += 1;
                    }
                }
            }
        }
        let low = [cx - HALF + 8, cz - HALF + 8];
        let high = [cx + HALF - 8, cz + HALF - 8];
        let pivots: Vec<super::Pivot> = (g.pivots_in(low, high).into_iter())
            .filter(|p| p.tier < TIERS.len())
            .filter(|p| {
                let [x, _, z] = p.placed.origin;
                hexes[at(x, z)] == hex && land.biome_at(x, z) == biome
            })
            .collect();
        let clear = (pivots.iter())
            .map(|p| {
                let [x, _, z] = p.placed.origin;
                (p.tier, border(x, z, 40))
            })
            .collect();
        Window {
            clean,
            pivots,
            open,
            plants,
            clear,
        }
    }

    /// The seeds the checks read: the capture's and two more.
    const SEEDS: [u32; 3] = [676_893_758, 0x5eed, 31];

    /// U8 test 1 (gems G37): on the highland start slabs, zone 8's alternates (the undead big
    /// island) and the radiant big island, the decorations stand at the capture's density per
    /// clean grass top (± 15 %, gap-1-3 section 6.1); no two pivots nearer than the larger of their
    /// tiers' radii, none nearer its tier's radius to another hex, none in a land kit's footprint
    /// and some footprints meeting one; each lone one's cells with the file's words (kind 21 its
    /// turn `(4 - t) mod 4` and no bit over 28, an updraft source `(1 - t) mod 4` with bits 29 and
    /// 30) and a prop's with the no-item bit; and on the radiant islands no footprint meets a lair
    /// that stands, some refused for one, and no lair's cells or air meet an island's ground. The
    /// Radiant Ruins keep theirs (`the_radiant_ruins_columns_stay_byte_identical`).
    #[test]
    fn decorations_keep_the_capture_density_tiers_words_and_kits() {
        let key = WorldKey::of(SKYLANDS).unwrap();
        let top = TopLayer::of_file(key.file()).unwrap();
        let wanted = [
            (Biome::IslandsHighlandsBig, "/islands_highlands", 13.0),
            (Biome::IslandsUndeadBig, "/islands_undead", 13.03),
            (Biome::RadiantBigIsland, "/radiant01", 25.54),
        ];
        let (mut lone, mut refused, mut lairs, mut beside) = (0usize, 0usize, 0usize, 0usize);
        for (biome, layer, per_10k) in wanted {
            let (mut clean, mut pivots) = (0, 0);
            for seed in SEEDS {
                let g = skylands(seed);
                let sky = Arc::clone(g.sky.as_ref().unwrap());
                for hex in hexes_of(&g, biome, layer).into_iter().take(3) {
                    let w = window(&g, &sky, hex, false);
                    clean += w.clean;
                    for &(tier, clear) in &w.clear {
                        assert!(clear >= top.radii[tier], "{biome:?} {hex:?} {tier} {clear}");
                    }
                    for (i, a) in w.pivots.iter().enumerate() {
                        for b in &w.pivots[i + 1..] {
                            let (pa, pb) = (a.placed.origin, b.placed.origin);
                            let d = f64::from((pa[0] - pb[0]).pow(2) + (pa[2] - pb[2]).pow(2));
                            let least = top.radii[a.tier].max(top.radii[b.tier]);
                            assert!(d.sqrt() >= least, "{pa:?} {pb:?}");
                        }
                    }
                    lone += words_hold(&g, &sky, &w.pivots);
                    pivots += w.pivots.len();
                    // A land kit refuses the pivot its footprints hold, not a footprint near it.
                    for p in &w.pivots {
                        let [x, _, z] = p.placed.origin;
                        let held = g.dungeons_covering(x, z, 0);
                        assert!(held.iter().all(|kit| kit.in_air()), "{x} {z}");
                        let (low, high) = p.placed.bounds();
                        beside += usize::from(g.meets_kit(low, high, |kit| !kit.in_air()));
                    }
                }
            }
            let density = pivots as f64 * 10_000.0 / clean as f64;
            assert!(
                (density / per_10k - 1.0).abs() < 0.15,
                "{biome:?} {density} of {clean}"
            );
        }
        assert!(lone > 100 && beside > 0, "{lone} {beside}");
        // Zone 7's props: every cell with the no-item bit.
        let mut props = 0;
        for seed in SEEDS {
            let g = skylands(seed);
            let sky = Arc::clone(g.sky.as_ref().unwrap());
            for hex in hexes_of(&g, Biome::IslandsHighlands, "/highlands_ugc_props") {
                let [cx, cz] = g.layout().site(hex).map(|v| v.floor() as i32);
                let found = g.pivots_in([cx - 100, cz - 100], [cx + 100, cz + 100]);
                for prop in found.iter().filter(|p| p.tier == TIERS.len()) {
                    props += 1;
                    let (low, high) = prop.placed.bounds();
                    if g.decor_in(&sky, low, high).len() > 1 {
                        continue;
                    }
                    for (x, z) in
                        (low[0]..=high[0]).flat_map(|x| (low[1]..=high[1]).map(move |z| (x, z)))
                    {
                        for (y, _) in prop.placed.column(x, z) {
                            assert_ne!(g.cell(x, y, z).data & NO_ITEM_CELL_BIT, 0, "{x} {y} {z}");
                        }
                    }
                }
            }
        }
        assert!(props > 0);
        // The radiant islands' lairs: no footprint meets one, and none meets an island (gems G40's
        // portals into island stone).
        for seed in SEEDS {
            let g = skylands(seed);
            let sky = Arc::clone(g.sky.as_ref().unwrap());
            let hexes = hexes_of(&g, Biome::RadiantIslands, "/radiant01");
            for lair in hexes
                .into_iter()
                .flat_map(|hex| g.dungeons_of(hex).to_vec())
            {
                lairs += 1;
                for ((x, z), [low, high]) in g.dungeon_cells(&lair).spans() {
                    let natural = sky.natural(x, z);
                    let meets = natural
                        .iter()
                        .any(|&(y, _)| (low - 1..=high + 1).contains(&y));
                    assert!(!meets, "{:?} at {x} {z}", lair.origin);
                }
                let ([x0, z0], [x1, z1]) = lair.extent();
                let near = g.decor_in(&sky, [x0 - 40, z0 - 40], [x1 + 40, z1 + 40]);
                for grown in near {
                    let (low, high) = grown.bounds();
                    assert!(
                        !lair.meets(low, high, 0),
                        "{:?} {low:?} {high:?}",
                        lair.origin
                    );
                }
                let squares = |a: i32, b: i32| super::square_of(a)..=super::square_of(b);
                for gx in squares(x0 - 3, x1 + 3) {
                    for gz in squares(z0 - 3, z1 + 3) {
                        for tier in 0..TIERS.len() {
                            let (why, _) = g.refusals(gx, gz, tier);
                            refused += why.get(&super::Refused::Kit).copied().unwrap_or(0);
                        }
                    }
                }
            }
        }
        assert!(lairs > 10 && refused > 0, "{lairs} {refused}");
    }

    /// How many of `pivots` meet no other footprint, a lot or a kit; each one's cells hold the
    /// file's words (U8 test 1).
    fn words_hold(g: &AdventureGround, sky: &SkyGround, pivots: &[super::Pivot]) -> usize {
        let mut lone = 0;
        for p in pivots {
            let (low, high) = p.placed.bounds();
            let others = g.decor_in(sky, low, high).len() > 1;
            let lot = (low[0] - 1..=high[0])
                .any(|x| (low[1]..=high[1]).any(|z| g.lot_of(x, z).is_some()));
            if others || lot || g.meets_dungeon(low, high) {
                continue;
            }
            lone += 1;
            let t = u32::from(p.placed.turns);
            for x in low[0]..=high[0] {
                for z in low[1]..=high[1] {
                    for (y, _) in p.placed.column(x, z) {
                        let cell = g.cell(x, y, z);
                        let turn = (cell.data >> 27) & 3;
                        match cell.kind {
                            21 => {
                                assert_eq!((turn, cell.data >> 29), ((4 - t) % 4, 0), "{x} {y} {z}")
                            }
                            UPDRAFT_SOURCE => {
                                assert_eq!(
                                    (turn, cell.data >> 29),
                                    ((5 - t) % 4, 3),
                                    "{x} {y} {z}"
                                );
                            }
                            24 => assert_ne!(cell.data & NO_ITEM_CELL_BIT, 0, "{x} {y} {z}"),
                            _ => {}
                        }
                    }
                }
            }
        }
        lone
    }

    /// U8 test 2 (gems G37): on the highland start slabs and zone 7's islands each plant row
    /// grows on its share of the open tops it grows on (± 15 %).
    #[test]
    fn plants_grow_at_the_capture_rates_on_the_slab_and_zone_seven() {
        let key = WorldKey::of(SKYLANDS).unwrap();
        let top = TopLayer::of_file(key.file()).unwrap();
        for biome in [Biome::IslandsHighlandsBig, Biome::IslandsHighlands] {
            let (mut open, mut plants) = (0, BTreeMap::new());
            for seed in SEEDS {
                let g = skylands(seed);
                let sky = Arc::clone(g.sky.as_ref().unwrap());
                for hex in hexes_of(&g, biome, "/islands_highlands")
                    .into_iter()
                    .take(2)
                {
                    let w = window(&g, &sky, hex, true);
                    open += w.open;
                    for (row, n) in w.plants {
                        *plants.entry(row).or_insert(0usize) += n;
                    }
                }
            }
            let (_, rows) = top.plants.iter().find(|(own, _)| *own == biome).unwrap();
            for row in &rows.rows {
                let grown = plants.get(&(row.kind, row.value)).copied().unwrap_or(0);
                let share = grown as f64 / open as f64;
                assert!(
                    (share / row.share - 1.0).abs() < 0.15,
                    "{biome:?} {row:?} {share} of {open}"
                );
            }
        }
    }
}
