//! One ore generator for every adventure zone and the Sky Realm (docs/worldgen.md section 8): ore
//! lies in nodes, each grown from a seed cell by a star walk of pairs, laid by the ore layers its
//! zone lists ([`OreTable`], data/ore_layers.yaml, keyed by the official layers' names, WORLD_DATA
//! zone f9). The land worlds and the Sky Realm share it; only where a seed may stand
//! ([`OreGround::anchor`]) and which cells of a node show differ.
//!
//! - **Kinds**: a layer is a list of node kinds ([`NodeKind`]), each its own values, shape, place
//!   and rate (OBSERVED, the official nodes: big mounds of one value with a hard cap, small ones of
//!   the fire and ice ores apart, a single cell of a soul or of fire ore in some big ones). No tier
//!   changes a layer; a mix-in may start at a zone level ([`MixIn::from`]).
//! - **Growth** (ours, fitted to the Radiant Ruins capture's 975 nodes, OBSERVED: 460 of exactly
//!   35 cells, none above, 3 or 4 layers, built of horizontal pairs): from the seed, walks of
//!   [`Shape::walk`] steps start at a layer of [`Shape::start`]; each step stamps its cell and one of
//!   its four horizontal neighbours, then moves to one of its 18 face-or-edge neighbours inside the
//!   band [`Shape::band`]. It stops at the node's cap of cells or after its budget of stamps
//!   ([`Shape::budget`] stamps a cell of the cap), so some nodes stop short of the cap, as the
//!   official ones do.
//! - **Size**: a fixed cap, or a geometric draw of a mean up to it ([`NodeSize`]).
//! - **Placement** (the spaced sampler, [`super::spaced`], which the harvest layers share): per
//!   64-block square, candidate seeds at random block columns, a count of a
//!   mean set so that, once a candidate within [`NodeKind::spacing`] of one of higher priority is
//!   dropped, [`NodeKind::rate`] nodes stand per 1,000 eligible columns (OBSERVED for the sky: no
//!   two nodes' centres within 11). The result depends on no order. A seed stands only where its
//!   column's zone lists the layer and the ground takes it ([`OreGround::anchor`]); a layer's
//!   candidates are the same in every zone that lists it, so nodes keep their spacing across a
//!   border.
//! - **Values**: one per node by weight ([`NodeKind::values`]), then the mix-ins' cells, each a
//!   chain of neighbours from a cell of the node ([`NodeKind::mix`]).
//! - **Node size option** ([`NodeScale`], data/tuning.yaml `ore.node_scale`, a world's
//!   `world.ore_node_scale`): at a scale `s` a cap and a mean become `s` times as large; the
//!   walks, the band and the spacing grow by the cube root of `s`, each rounded up by the chance
//!   of its fraction, so the shape stays the official one (ours). Nodes stand as often per area as
//!   at the official size, up to the most their spacing leaves room for, so ore per column grows
//!   with `s`.
//! - **A world's own rows** ([`GroundOre`], an adventure2 file's `ore`): the official worlds lay
//!   one layer at other rates on other grounds (OBSERVED, the Cursed Skylands: `ore_standard` 0.20
//!   per 1,000 land columns on the highland big island, 0.21 to 0.25 in the High Lands), so a
//!   ground may stand a share of a layer's nodes ([`OreGround::rate_scale`]: the candidates drawn
//!   at the world's highest share, then each kept by its ground's share of that) and mix more
//!   cells into its big nodes ([`OreGround::extra_mix`]). The rows in data/ore_layers.yaml stay
//!   every world's.
//!
//! Every draw is an integer hash and every number an `f64` operation exact under IEEE 754, so
//! the ore is the same on every machine.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use super::spaced::{MOST_SPACING, Spaced};
use super::underground::{ore_name, unit};
use crate::worldgen::mix;
use crate::worlds::{Biome, Realm, Recipe, WorldKey, ZoneLevel, ZoneRecipe};

/// data/ore_layers.yaml.
const ORE_LAYERS_YAML: &str = include_str!("../../../../data/ore_layers.yaml");

/// Where a layer name without a slash lies (OBSERVED, the official zones' f9 paths).
const GEN: &str = "biome/gen/";

/// Where a node kind's seeds stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    /// On the ground's top cell: a mound sunk into it.
    Surface,
    /// On a cave's floor: a mound sunk into it, its cells in the cave's air only standing on the
    /// floor or on more of the node.
    Floor,
}

/// How many cells a node holds at most: data/ore_layers.yaml's `{cap: n}` or `{cap: n, mean: m}`.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeSize {
    /// The most cells a node holds.
    pub cap: u32,
    /// The mean of a geometric draw of each node's cap, up to [`NodeSize::cap`]; none for the cap
    /// itself.
    #[serde(default)]
    pub mean: Option<f64>,
}

/// How a node kind's nodes grow (module docs). data/ore_layers.yaml gives each value's source.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shape {
    /// Its nodes' caps.
    pub size: NodeSize,
    /// The stamps a node takes at most, per cell of its cap.
    pub budget: f64,
    /// The layers below and above the seed's that its cells take, `[-depth, rise]`.
    pub band: [i32; 2],
    /// The layers its walks start from, from the seed's, least and most: one drawn a node.
    pub start: [i32; 2],
    /// The steps of a walk.
    pub walk: f64,
    /// How near a seed of higher priority drops a seed, in blocks; at most 64; a kind may set
    /// its own ([`NodeKind::spacing`]).
    pub spacing: f64,
    /// Whether its cells above the ground may hang over air; else each stands on the ground or
    /// on more ore.
    #[serde(default)]
    pub hang: bool,
}

/// Cells of another value mixed into a node (data/ore_layers.yaml `mix`).
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MixIn {
    /// Their value.
    pub value: u32,
    /// The chance a node holds them.
    pub chance: f64,
    /// How many cells, with their weights.
    #[serde(default = "one_cell")]
    pub cells: BTreeMap<u32, u32>,
    /// The least zone level whose nodes hold them.
    #[serde(default)]
    pub from: u8,
}

fn one_cell() -> BTreeMap<u32, u32> {
    BTreeMap::from([(1, 1)])
}

/// One kind of a layer's ore nodes (module docs). data/ore_layers.yaml gives each value's source.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeKind {
    /// How its nodes grow.
    pub shape: Shape,
    /// Where its seeds stand.
    pub place: Place,
    /// Nodes per 1,000 eligible block columns.
    pub rate: f64,
    /// How near a seed of higher priority drops a seed, in blocks: its own, else its shape's.
    pub spacing: f64,
    /// Its nodes' values with their weights.
    pub values: Vec<(u32, u32)>,
    /// The ground tops its seeds stand on, least and past the most; none for any.
    pub heights: Option<[i32; 2]>,
    /// The cells mixed into its nodes.
    pub mix: Vec<MixIn>,
}

/// An ore layer: its name under `biome/gen/` and its node kinds.
#[derive(Debug, Clone, PartialEq)]
pub struct OreLayer {
    /// Its name, `ore_standard`.
    pub name: String,
    /// Its node kinds.
    pub kinds: Vec<NodeKind>,
}

/// data/ore_layers.yaml: every ore layer's node kinds, by the layer's name.
#[derive(Debug, Clone, PartialEq)]
pub struct OreTable {
    layers: BTreeMap<String, OreLayer>,
}

/// data/ore_layers.yaml as written.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct OreFile {
    shapes: BTreeMap<String, Shape>,
    layers: BTreeMap<String, Vec<KindRow>>,
}

/// A node kind as written: its shape by name.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct KindRow {
    shape: String,
    place: Place,
    rate: f64,
    #[serde(default)]
    spacing: Option<f64>,
    values: BTreeMap<u32, u32>,
    #[serde(default)]
    heights: Option<[i32; 2]>,
    #[serde(default)]
    mix: Vec<MixIn>,
}

impl OreTable {
    /// data/ore_layers.yaml, read once.
    ///
    /// # Panics
    ///
    /// Never: the built-in table is read by the tests.
    #[must_use]
    pub fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<OreTable> = LazyLock::new(|| {
            OreTable::parse(ORE_LAYERS_YAML)
                .unwrap_or_else(|error| panic!("ore_layers.yaml: {error}"))
        });
        &BUILTIN
    }

    /// The table `text` holds.
    ///
    /// # Errors
    ///
    /// Its first fault: an unknown shape, a value without an ore model, or a number out of its
    /// range.
    pub fn parse(text: &str) -> Result<Self, String> {
        let file: OreFile = serde_norway::from_str(text).map_err(|error| error.to_string())?;
        for (name, shape) in &file.shapes {
            shape_fault(shape).map_or(Ok(()), |fault| Err(format!("shapes.{name}: {fault}")))?;
        }
        let mut layers = BTreeMap::new();
        for (name, rows) in file.layers {
            let mut kinds = Vec::with_capacity(rows.len());
            for (at, row) in rows.into_iter().enumerate() {
                let fault = |fault: String| format!("{name}[{at}]: {fault}");
                let shape = file.shapes.get(&row.shape).cloned();
                let shape = shape.ok_or_else(|| fault(format!("no shape {}", row.shape)))?;
                let kind = NodeKind {
                    spacing: row.spacing.unwrap_or(shape.spacing),
                    shape,
                    place: row.place,
                    rate: row.rate,
                    values: row.values.into_iter().collect(),
                    heights: row.heights,
                    mix: row.mix,
                };
                kind_fault(&kind).map_or(Ok(()), |error| Err(fault(error)))?;
                kinds.push(kind);
            }
            layers.insert(name.clone(), OreLayer { name, kinds });
        }
        Ok(Self { layers })
    }

    /// The layer a zone's layer path names (`biome/gen/ore_standard`, or the bare name), if it has
    /// a row.
    #[must_use]
    pub fn layer(&self, path: &str) -> Option<&OreLayer> {
        self.layers.get(path.strip_prefix(GEN).unwrap_or(path))
    }

    /// Every layer, by name.
    pub fn layers(&self) -> impl Iterator<Item = &OreLayer> {
        self.layers.values()
    }

    /// The layers `zone` lists that have a row, each once, by name: an official zone's own (f9),
    /// else its row's (data/biomes.yaml `ore`).
    #[must_use]
    pub fn of_zone(&'static self, zone: &ZoneRecipe) -> Vec<&'static OreLayer> {
        let mut found: Vec<&'static OreLayer> = match zone.official {
            Some(_) => (zone.layers.iter())
                .filter_map(|path| self.layer(path))
                .collect(),
            None => (zone.row().ore.iter())
                .filter_map(|name| self.layer(name))
                .collect(),
        };
        found.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        found.dedup_by(|a, b| a.name == b.name);
        found
    }
}

/// A shape's first fault.
fn shape_fault(shape: &Shape) -> Option<String> {
    let NodeSize { cap, mean } = shape.size;
    let [low, high] = shape.band;
    if cap == 0 || mean.is_some_and(|mean| !(1.0..=f64::from(cap)).contains(&mean)) {
        return Some(format!("a size of {cap} cells, mean {mean:?}"));
    }
    if !(shape.budget > 0.0 && shape.walk >= 1.0) {
        return Some("a budget above 0 and a walk of a step or more".to_owned());
    }
    let [first, last] = shape.start;
    if low > 0 || high < 0 || first > last || first < low || last > high {
        return Some(format!(
            "a band {:?} and a start {:?}",
            shape.band, shape.start
        ));
    }
    if !(shape.spacing > 0.0 && shape.spacing <= MOST_SPACING) {
        return Some(format!("a spacing above 0 to {MOST_SPACING}"));
    }
    None
}

/// A node kind's first fault.
fn kind_fault(kind: &NodeKind) -> Option<String> {
    let model = |value: u32| ore_name(value).is_some();
    if kind.values.is_empty() || kind.values.iter().any(|&(v, w)| w == 0 || !model(v)) {
        return Some("values of ore models, each weighed above 0".to_owned());
    }
    if !(kind.rate >= 0.0 && kind.rate.is_finite()) {
        return Some(format!("a rate of {}", kind.rate));
    }
    if !(kind.spacing > 0.0 && kind.spacing <= MOST_SPACING) {
        return Some(format!("a spacing above 0 to {MOST_SPACING}"));
    }
    if kind.heights.is_some_and(|[low, high]| low >= high) {
        return Some(format!("heights {:?}", kind.heights));
    }
    if kind.place == Place::Floor && kind.shape.hang {
        return Some("a floor node that hangs".to_owned());
    }
    kind.mix.iter().find_map(mix_fault)
}

/// A mix-in's fault: a value without an ore model, a chance past 0 to 1, no counts, or a zone
/// level past the highest.
fn mix_fault(mix: &MixIn) -> Option<String> {
    let cells = mix.cells.iter().all(|(&n, &w)| n >= 1 && w > 0) && !mix.cells.is_empty();
    if ore_name(mix.value).is_none() || !(0.0..=1.0).contains(&mix.chance) || !cells {
        return Some(format!("a mix-in of value {}", mix.value));
    }
    (mix.from > ZoneLevel::MAX.get()).then(|| format!("a mix-in from zone level {}", mix.from))
}

/// A world's own ore rows (module docs): an adventure2 file's `ore` block, by a ground's biome
/// and a layer's name, `{<biome>: {<layer>: {scale, mix_add, src}}}`.
#[derive(Debug, Clone, PartialEq)]
pub struct GroundOre {
    rows: BTreeMap<Biome, BTreeMap<String, GroundRow>>,
    /// The highest share of its rows, 1 at least.
    most: f64,
}

/// One ground's row of a layer ([`GroundOre`]).
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroundRow {
    /// The share of the layer's nodes that stand on the ground, 0 to [`GroundOre::MOST`].
    pub scale: f64,
    /// Cells mixed into its big nodes, a kind's with mix-ins of its own (OBSERVED: the small
    /// nodes hold one value), beside the kind's.
    #[serde(default)]
    pub mix_add: Vec<MixIn>,
    #[serde(default, rename = "src")]
    _src: Option<String>,
}

impl GroundOre {
    /// The highest share a row gives (ours).
    pub const MOST: f64 = 4.0;

    /// The rows of `recipe`'s world: its adventure2 file's, if it is a built-in one with rows.
    ///
    /// # Panics
    ///
    /// Never: the built-in files' rows are read by the tests.
    #[must_use]
    pub fn of(recipe: &Recipe) -> Option<&'static Self> {
        static FILES: LazyLock<BTreeMap<&'static str, GroundOre>> = LazyLock::new(|| {
            (WorldKey::all())
                .map(|key| {
                    let rows = GroundOre::parse(&key.file().ore);
                    let rows = rows.unwrap_or_else(|error| panic!("{key}.yaml ore: {error}"));
                    (key.as_str(), rows)
                })
                .collect()
        });
        let Realm::Adventure2(key) = recipe.realm else {
            return None;
        };
        FILES.get(key.as_str()).filter(|own| !own.rows.is_empty())
    }

    /// The rows the `ore` block `block` holds (none for a null one).
    ///
    /// # Errors
    ///
    /// Its first fault: a layer data/ore_layers.yaml lacks, a share past 0 to [`GroundOre::MOST`]
    /// or a faulty mix-in.
    pub fn parse(block: &serde_norway::Value) -> Result<Self, String> {
        let mut own = Self {
            rows: BTreeMap::new(),
            most: 1.0,
        };
        if block.is_null() {
            return Ok(own);
        }
        let file: BTreeMap<Biome, BTreeMap<String, GroundRow>> =
            serde_norway::from_value(block.clone()).map_err(|error| error.to_string())?;
        for (biome, layers) in &file {
            for (layer, row) in layers {
                let at = format!("{}.{layer}", biome.name());
                if OreTable::builtin().layer(layer).is_none() {
                    return Err(format!("{at}: no such layer"));
                }
                if !(0.0..=Self::MOST).contains(&row.scale) {
                    return Err(format!("{at}: a scale of {}", row.scale));
                }
                if let Some(fault) = row.mix_add.iter().find_map(mix_fault) {
                    return Err(format!("{at}: {fault}"));
                }
                own.most = own.most.max(row.scale);
            }
        }
        own.rows = file;
        Ok(own)
    }

    /// The row of `layer` on a ground of `biome`, if it has one.
    #[must_use]
    pub fn row(&self, biome: Biome, layer: &OreLayer) -> Option<&GroundRow> {
        self.rows.get(&biome)?.get(&layer.name)
    }

    /// The highest share of its rows, 1 at least.
    #[must_use]
    pub fn most(&self) -> f64 {
        self.most
    }
}

/// The size of a world's ore nodes against the official size, 0.25 to 8 (module docs).
#[derive(Debug, Clone, Copy, serde::Deserialize)]
#[serde(try_from = "f64")]
pub struct NodeScale {
    scale: f64,
    /// Its cube root, by which the walks, the band and the spacing grow.
    root: f64,
}

impl NodeScale {
    /// The official size.
    pub const OFFICIAL: Self = Self {
        scale: 1.0,
        root: 1.0,
    };

    /// The smallest and largest scale (ours).
    pub const RANGE: [f64; 2] = [0.25, 8.0];

    /// The scale.
    #[must_use]
    pub fn get(self) -> f64 {
        self.scale
    }
}

impl Default for NodeScale {
    fn default() -> Self {
        Self::OFFICIAL
    }
}

impl PartialEq for NodeScale {
    fn eq(&self, other: &Self) -> bool {
        self.scale.to_bits() == other.scale.to_bits()
    }
}

impl Eq for NodeScale {}

impl TryFrom<f64> for NodeScale {
    type Error = String;

    fn try_from(scale: f64) -> Result<Self, Self::Error> {
        let [least, most] = Self::RANGE;
        if !(least..=most).contains(&scale) {
            return Err(format!(
                "an ore node scale is {least} to {most}, not {scale}"
            ));
        }
        // Newton's steps from 1: only exact operations, so every machine gets the same root.
        let mut root = 1.0;
        for _ in 0..64 {
            root = (2.0 * root + scale / (root * root)) / 3.0;
        }
        Ok(Self { scale, root })
    }
}

impl std::fmt::Display for NodeScale {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.scale.fmt(f)
    }
}

/// The four horizontal neighbours a stamp's pair takes.
const H4: [[i32; 3]; 4] = [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]];

/// The 18 face-or-edge neighbours a walk steps to.
const R18: [[i32; 3]; 18] = [
    [1, 0, 0],
    [-1, 0, 0],
    [0, 1, 0],
    [0, -1, 0],
    [0, 0, 1],
    [0, 0, -1],
    [1, 1, 0],
    [1, -1, 0],
    [-1, 1, 0],
    [-1, -1, 0],
    [1, 0, 1],
    [1, 0, -1],
    [-1, 0, 1],
    [-1, 0, -1],
    [0, 1, 1],
    [0, 1, -1],
    [0, -1, 1],
    [0, -1, -1],
];

/// A cell's six neighbours, which a mix-in's chain steps by.
const N6: [[i32; 3]; 6] = [
    [1, 0, 0],
    [-1, 0, 0],
    [0, 1, 0],
    [0, -1, 0],
    [0, 0, 1],
    [0, 0, -1],
];

/// A stream of draws from a seed.
struct Draws {
    seed: u64,
    next: u64,
}

impl Draws {
    fn new(seed: u64) -> Self {
        Self { seed, next: 0 }
    }

    fn draw(&mut self) -> u64 {
        self.next += 1;
        mix(self.seed ^ mix(self.next))
    }

    /// A whole number in `0..n`.
    fn below(&mut self, n: usize) -> usize {
        // n is a few dozen at most: the conversions are exact.
        (self.draw() % n as u64) as usize
    }

    /// `v` rounded down, or up by the chance of its fraction.
    fn round(&mut self, v: f64) -> i32 {
        let floor = v.floor();
        // Small and whole: the conversion is exact.
        floor as i32 + i32::from(unit(self.draw()) < v - floor)
    }
}

/// A node's growth, its shape's numbers at the world's scale.
#[derive(Debug, Clone, Copy)]
struct Growth {
    cap: usize,
    budget: usize,
    low: i32,
    high: i32,
    start: i32,
    walk: f64,
}

impl Growth {
    /// The growth of a node of `shape` at `scale`, drawn from `draws`.
    fn draw(shape: &Shape, scale: NodeScale, draws: &mut Draws) -> Self {
        let k = scale.root;
        let most = (f64::from(shape.size.cap) * scale.scale).round().max(1.0);
        let cap = match shape.size.mean {
            None => most,
            Some(mean) => {
                let mean = (mean * scale.scale).max(1.0);
                let mut cap = 1.0;
                while cap < most && unit(draws.draw()) >= 1.0 / mean {
                    cap += 1.0;
                }
                cap
            }
        };
        let low = -draws.round(f64::from(-shape.band[0].min(0)) * k);
        let high = draws.round(f64::from(shape.band[1].max(0)) * k);
        let [first, last] = shape.start;
        // A few layers: the conversions are exact.
        let start = match last - first {
            0 => first,
            span => first + draws.below(span as usize + 1) as i32,
        };
        let start = draws.round(f64::from(start) * k).clamp(low, high);
        // Small whole numbers after the rounding: the conversions are exact.
        Self {
            cap: cap as usize,
            budget: (shape.budget * cap * k).round().max(1.0) as usize,
            low,
            high,
            start,
            walk: shape.walk * k,
        }
    }

    /// The cells a node of this growth takes, offsets from its seed, in the order stamped (module
    /// docs).
    fn grow(&self, draws: &mut Draws) -> Vec<[i32; 3]> {
        let mut cells: Vec<[i32; 3]> = Vec::with_capacity(self.cap);
        let mut stamps = 0;
        let band = self.low..=self.high;
        let put = |cells: &mut Vec<[i32; 3]>, at: [i32; 3]| {
            if cells.len() < self.cap && band.contains(&at[1]) && !cells.contains(&at) {
                cells.push(at);
            }
        };
        while cells.len() < self.cap && stamps < self.budget {
            let mut at = [0, self.start, 0];
            let steps = draws.round(self.walk).max(1);
            for step in 0..steps {
                put(&mut cells, at);
                let [dx, _, dz] = H4[draws.below(H4.len())];
                put(&mut cells, [at[0] + dx, at[1], at[2] + dz]);
                stamps += 1;
                if stamps >= self.budget || cells.len() >= self.cap || step + 1 == steps {
                    break;
                }
                let inside: Vec<[i32; 3]> = R18
                    .iter()
                    .filter(|d| band.contains(&(at[1] + d[1])))
                    .copied()
                    .collect();
                let [dx, dy, dz] = inside[draws.below(inside.len())];
                at = [at[0] + dx, at[1] + dy, at[2] + dz];
            }
        }
        cells
    }

    /// The farthest along x or z a cell of a node of `shape` lies from its seed, at most.
    fn reach(shape: &Shape, scale: NodeScale) -> i32 {
        // A few blocks: the conversion is exact.
        (shape.walk * scale.root).ceil() as i32 + 1
    }
}

/// An ore node: its seed, its kind's rules for which cells show, and its cells.
#[derive(Debug, Clone)]
pub struct OreNode {
    /// Its seed's cell.
    pub seed: [i32; 3],
    /// Where its seed stands.
    pub place: Place,
    /// Whether its cells above the ground may hang over air.
    pub hang: bool,
    /// Its value, which its cells hold but the mixed-in ones.
    pub value: u32,
    /// Its cells with their values, by x, then z, then y.
    cells: Vec<([i32; 3], u32)>,
    /// Its footprint's box, x and z.
    low: [i32; 2],
    high: [i32; 2],
}

impl OreNode {
    /// The value of its cell at `(x, y, z)`, if it holds the cell.
    #[must_use]
    pub fn at(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        self.cells
            .binary_search_by_key(&(x, z, y), |&([cx, cy, cz], _)| (cx, cz, cy))
            .ok()
            .map(|at| self.cells[at].1)
    }

    /// Its cells in the block column `(x, z)`, rising: their heights and values.
    pub fn column(&self, x: i32, z: i32) -> impl Iterator<Item = (i32, u32)> + '_ {
        let from = self
            .cells
            .partition_point(|&([cx, _, cz], _)| (cx, cz) < (x, z));
        self.cells[from..]
            .iter()
            .take_while(move |&&([cx, _, cz], _)| (cx, cz) == (x, z))
            .map(|&([_, y, _], value)| (y, value))
    }

    /// Its cells with their values.
    pub fn cells(&self) -> impl Iterator<Item = ([i32; 3], u32)> + '_ {
        self.cells.iter().copied()
    }

    /// How many cells it holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.cells.len()
    }

    /// Whether it holds no cell.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// Whether its footprint meets the box from `low` to `high` (block columns, inclusive).
    fn meets(&self, low: [i32; 2], high: [i32; 2]) -> bool {
        self.high[0] >= low[0]
            && self.low[0] <= high[0]
            && self.high[1] >= low[1]
            && self.low[1] <= high[1]
    }
}

/// What the ore asks of the ground it lies in.
pub trait OreGround {
    /// The world's tier, from which a mix-in may start ([`MixIn::from`]).
    fn tier(&self) -> ZoneLevel;

    /// Whether the zone of the block column `(x, z)` lists `layer`.
    fn lists(&self, layer: &OreLayer, x: i32, z: i32) -> bool;

    /// Every ore layer a zone within some hundred blocks of `(x, z)` lists.
    fn layers_near(&self, x: i32, z: i32) -> Vec<&'static OreLayer>;

    /// The `y` of a seed of `kind` in the block column `(x, z)`, if one may stand there; `draw`
    /// to choose among its places.
    fn anchor(&self, kind: &NodeKind, draw: u64, x: i32, z: i32) -> Option<i32>;

    /// The share of `layer`'s nodes seeded in the block column `(x, z)` that stand: 1 but where
    /// the world's own rows say ([`GroundOre`]).
    fn rate_scale(&self, _layer: &OreLayer, _x: i32, _z: i32) -> f64 {
        1.0
    }

    /// The highest [`OreGround::rate_scale`] anywhere, 1 at least: the candidates are drawn at
    /// it.
    fn most_rate_scale(&self) -> f64 {
        1.0
    }

    /// The cells mixed into a big node of `layer` seeded in the block column `(x, z)` beside its
    /// kind's ([`GroundRow::mix_add`]): none but where the world's own rows say.
    fn extra_mix(&self, _layer: &OreLayer, _x: i32, _z: i32) -> &[MixIn] {
        &[]
    }
}

/// The nodes of each square worked out, by layer, kind and square.
type SquareMemo = HashMap<(&'static str, usize, i32, i32), Arc<[Arc<OreNode>]>>;

/// The squares of each of [`OreField`]'s memo's generations (ours): some thousands around the
/// players.
const MEMO: usize = 4_096;

/// A world's ore: its nodes, a pure function of its seed, its scale and the ground
/// ([`OreGround`]).
#[derive(Debug)]
pub struct OreField {
    seed: u64,
    scale: NodeScale,
    memo: Mutex<[SquareMemo; 2]>,
}

impl Clone for OreField {
    fn clone(&self) -> Self {
        self.rescaled(self.scale)
    }
}

impl OreField {
    /// The ore of the world whose noise seed is `seed`, its nodes at `scale`.
    #[must_use]
    pub fn new(seed: u64, scale: NodeScale) -> Self {
        Self {
            seed: mix(seed ^ 0xE5EF_1E1D),
            scale,
            memo: Mutex::default(),
        }
    }

    /// Its nodes' scale.
    #[must_use]
    pub fn scale(&self) -> NodeScale {
        self.scale
    }

    /// The same world's ore at `scale`.
    #[must_use]
    pub fn rescaled(&self, scale: NodeScale) -> Self {
        Self {
            seed: self.seed,
            scale,
            memo: Mutex::default(),
        }
    }

    /// The highest any cell of a node of `kinds` stands above its seed's layer, at most.
    #[must_use]
    pub fn rise<'a>(&self, kinds: impl IntoIterator<Item = &'a NodeKind>) -> i32 {
        kinds
            .into_iter()
            // A few blocks: the conversion is exact.
            .map(|kind| (f64::from(kind.shape.band[1].max(0)) * self.scale.root).ceil() as i32)
            .max()
            .unwrap_or(0)
    }

    /// The deepest any cell of a node of `kinds` lies under its seed's layer, at most.
    #[must_use]
    pub fn sink<'a>(&self, kinds: impl IntoIterator<Item = &'a NodeKind>) -> i32 {
        kinds
            .into_iter()
            // A few blocks: the conversion is exact.
            .map(|kind| (f64::from(-kind.shape.band[0].min(0)) * self.scale.root).ceil() as i32)
            .max()
            .unwrap_or(0)
    }

    /// The nodes of `ground` whose cells may lie in the box from `low` to `high` (block columns,
    /// both inclusive), by layer, kind and square.
    pub fn nodes_near(
        &self,
        ground: &impl OreGround,
        low: [i32; 2],
        high: [i32; 2],
    ) -> Vec<Arc<OreNode>> {
        let middle = [low[0] / 2 + high[0] / 2, low[1] / 2 + high[1] / 2];
        let mut found = Vec::new();
        for layer in ground.layers_near(middle[0], middle[1]) {
            for (index, kind) in layer.kinds.iter().enumerate() {
                let reach = Growth::reach(&kind.shape, self.scale);
                let square = Spaced::square_of;
                for gx in square(low[0] - reach)..=square(high[0] + reach) {
                    for gz in square(low[1] - reach)..=square(high[1] + reach) {
                        let nodes = self.square(ground, layer, index, gx, gz);
                        found.extend(nodes.iter().filter(|n| n.meets(low, high)).cloned());
                    }
                }
            }
        }
        found
    }

    /// The nodes of `layer`'s kind `index` seeded in the square `(gx, gz)`.
    fn square(
        &self,
        ground: &impl OreGround,
        layer: &'static OreLayer,
        index: usize,
        gx: i32,
        gz: i32,
    ) -> Arc<[Arc<OreNode>]> {
        let key = (layer.name.as_str(), index, gx, gz);
        let lock = || self.memo.lock().unwrap_or_else(PoisonError::into_inner);
        {
            let memo = lock();
            if let Some(found) = memo[0].get(&key).or_else(|| memo[1].get(&key)) {
                return Arc::clone(found);
            }
        }
        let kind = &layer.kinds[index];
        let salt = mix(self.seed ^ mix(super::salt_of(&layer.name) ^ mix(index as u64)));
        let spacing = (kind.spacing * self.scale.root).min(MOST_SPACING);
        // Drawn at the world's highest share, each kept by its ground's share of that.
        let most = ground.most_rate_scale();
        let spaced = Spaced::new(salt, kind.rate * most / 1_000.0, spacing);
        let kept = |c: &super::spaced::Candidate| {
            let share = ground.rate_scale(layer, c.at[0], c.at[1]) / most;
            share >= 1.0 || unit(mix(c.seed ^ 0x5CA1E)) < share
        };
        let nodes: Arc<[Arc<OreNode>]> = (spaced.kept(gx, gz).into_iter())
            .filter(|c| ground.lists(layer, c.at[0], c.at[1]) && kept(c))
            .filter_map(|c| self.node(ground, layer, kind, c))
            .map(Arc::new)
            .collect();
        let mut memo = lock();
        if memo[0].len() >= MEMO {
            memo[1] = std::mem::take(&mut memo[0]);
        }
        memo[0].insert(key, Arc::clone(&nodes));
        nodes
    }

    /// The node of `layer`'s `kind` from the candidate `c`, if the ground takes its seed.
    fn node(
        &self,
        ground: &impl OreGround,
        layer: &OreLayer,
        kind: &NodeKind,
        c: super::spaced::Candidate,
    ) -> Option<OreNode> {
        let [x, z] = c.at;
        let y = ground.anchor(kind, mix(c.seed ^ 0xDE), x, z)?;
        let mut draws = Draws::new(mix(c.seed ^ 0x6E0));
        let growth = Growth::draw(&kind.shape, self.scale, &mut draws);
        let value = pick(&kind.values, mix(c.seed ^ 0x7A1));
        let mut cells: Vec<([i32; 3], u32)> = (growth.grow(&mut draws).into_iter())
            .map(|[dx, dy, dz]| ([x + dx, y + dy, z + dz], value))
            .collect();
        let level = ground.tier().get();
        // A big node's (one whose kind mixes cells in) beside its kind's, the ground's own.
        let extra = if kind.mix.is_empty() {
            &[][..]
        } else {
            ground.extra_mix(layer, x, z)
        };
        for (at, mixed) in kind.mix.iter().chain(extra).enumerate() {
            let draw = mix(c.seed ^ mix(0x5001 ^ at as u64));
            if level < mixed.from || unit(draw) >= mixed.chance {
                continue;
            }
            let counts: Vec<(u32, u32)> = mixed.cells.iter().map(|(&n, &w)| (n, w)).collect();
            let count = pick(&counts, mix(draw ^ 1)) as usize;
            mix_in(&mut cells, value, mixed.value, count, mix(draw ^ 2));
        }
        cells.sort_unstable_by_key(|&([cx, cy, cz], _)| (cx, cz, cy));
        let xs = cells.iter().map(|(at, _)| at[0]);
        let zs = cells.iter().map(|(at, _)| at[2]);
        let low = [xs.clone().min().unwrap_or(x), zs.clone().min().unwrap_or(z)];
        let high = [xs.max().unwrap_or(x), zs.max().unwrap_or(z)];
        Some(OreNode {
            seed: [x, y, z],
            place: kind.place,
            hang: kind.shape.hang,
            value,
            cells,
            low,
            high,
        })
    }
}

/// The value of `values` (with their weights) that `draw` picks.
fn pick(values: &[(u32, u32)], draw: u64) -> u32 {
    let total: u64 = values.iter().map(|&(_, w)| u64::from(w)).sum();
    let mut left = draw % total.max(1);
    for &(value, weight) in values {
        if left < u64::from(weight) {
            return value;
        }
        left -= u64::from(weight);
    }
    values.first().map_or(0, |&(value, _)| value)
}

/// `count` cells of `value` mixed into a node's `cells` of `main`: from one of its cells `draw`
/// picks, each next one a neighbour of the last that the node holds and nothing has mixed into,
/// until none is left (ours; OBSERVED, a soul lies inside its node, 43 of 46 golden ones, and
/// the somber soul's two or three cells side by side).
fn mix_in(cells: &mut [([i32; 3], u32)], main: u32, value: u32, count: usize, draw: u64) {
    let free: Vec<usize> = (0..cells.len()).filter(|&i| cells[i].1 == main).collect();
    if free.is_empty() {
        return;
    }
    // Draws are reduced below a few dozen: the conversions are exact.
    let mut at = free[(draw % free.len() as u64) as usize];
    cells[at].1 = value;
    for step in 1..count {
        let [x, y, z] = cells[at].0;
        let beside: Vec<usize> = N6
            .iter()
            .filter_map(|d| {
                let next = [x + d[0], y + d[1], z + d[2]];
                cells
                    .iter()
                    .position(|&(cell, v)| cell == next && v == main)
            })
            .collect();
        if beside.is_empty() {
            break;
        }
        at = beside[(mix(draw ^ step as u64) % beside.len() as u64) as usize];
        cells[at].1 = value;
    }
}

#[cfg(test)]
mod tests {
    use super::super::AdventureGround;
    use super::super::tests::template;
    use super::GroundOre;
    use crate::worlds::adventure2::SKYLANDS;
    use crate::worlds::{Biome, TierWorld, WorldKey, ZoneLevel};
    use crate::zones::Hex;

    /// The Cursed Skylands' captured seed (OBSERVED, conn 4 world f4).
    const SEED: u32 = 676_893_758;

    /// Sky plan U12 test 1, the Cursed Skylands at level 8 of the captured seed: no node on the
    /// starts or zone 11, whose zones list no ore layer; 0.20 ± 0.05 nodes per 1,000 land columns
    /// on the highland alternates and 0.42 ± 0.08 on zone 8's islands (OBSERVED 0.204 and 0.40,
    /// notes/sky/gen-highlands_bigisland.md section 8, gen-undead.md section 10). Every built-in
    /// file's ore rows read. The prime worlds and the Sky Realm keep their ore (their ground pins).
    #[test]
    fn the_skylands_ore_stands_by_its_ground() {
        for key in WorldKey::all() {
            GroundOre::parse(&key.file().ore).unwrap_or_else(|error| panic!("{key}: {error}"));
        }
        let key = WorldKey::of(SKYLANDS).unwrap();
        let world = TierWorld::adventure2(key, ZoneLevel::new(8).unwrap(), SEED);
        let g = AdventureGround::new(world, template()).unwrap();
        let (land, layout) = (g.sky().unwrap().land(), g.layout());
        // Land columns (every 6th along x and z, so 36 each) and nodes seeded, alternates and
        // zone 8's islands.
        let stride = 6;
        let mut got = [[0_u32; 2]; 2];
        for hex in (0..=15).flat_map(|ring| Hex::ORIGIN.ring(ring)) {
            let Some(zone) = layout.zone_of(hex) else {
                continue;
            };
            let [sx, sz] = layout.site(hex).map(|v| v.floor() as i32);
            let (low, high) = ([sx - 140, sz - 140], [sx + 140, sz + 140]);
            let columns: Vec<(i32, i32)> = (low[0]..=high[0])
                .step_by(stride)
                .flat_map(|x| (low[1]..=high[1]).step_by(stride).map(move |z| (x, z)))
                .filter(|&(x, z)| layout.column_hex(x, z) == hex)
                .collect();
            let biome = columns.iter().find_map(|&(x, z)| land.biome_at(x, z));
            let row = match (zone, biome) {
                (6 | 7, Some(Biome::IslandsHighlandsBig)) => 0,
                (8, Some(Biome::IslandsUndead)) => 1,
                (0..=5 | 11, _) => 2,
                _ => continue,
            };
            let nodes = g.ore_nodes_near(low, high);
            let seeded = nodes
                .iter()
                .filter(|node| layout.column_hex(node.seed[0], node.seed[2]) == hex);
            let seeded = u32::try_from(seeded.count()).unwrap();
            if row == 2 {
                assert_eq!(seeded, 0, "zone {zone}: {seeded} nodes in {hex:?}");
                continue;
            }
            let land_columns = columns
                .iter()
                .filter(|&&(x, z)| !land.column(x, z).is_empty());
            got[row][0] += u32::try_from(land_columns.count() * stride * stride).unwrap();
            got[row][1] += seeded;
        }
        let rate = |[columns, nodes]: [u32; 2]| f64::from(nodes) * 1_000.0 / f64::from(columns);
        let [alternates, zone_8] = got.map(rate);
        assert!(
            (alternates - 0.20).abs() <= 0.05,
            "alternates {alternates} ({got:?})"
        );
        assert!((zone_8 - 0.42).abs() <= 0.08, "zone 8 {zone_8} ({got:?})");
    }
}
