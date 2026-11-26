//! One ore generator for every biome (docs/worldgen.md section 8): ore lies in nodes, each grown
//! from a seed cell by a star walk of pairs, placed by layers each biome's row of data/biomes.yaml
//! names (`ore`, [`OreRow`]). The land worlds and the Sky Realm share it; only where a seed may
//! stand ([`OreGround::anchor`]) and which cells of a node show differ.
//!
//! - **Growth** (ours, fitted to the Radiant Ruins capture's 975 nodes, OBSERVED: 460 of exactly
//!   35 cells, none above, 3 or 4 layers, built of horizontal pairs): from the seed, walks of
//!   [`NodeLayer::walk`] steps start at the layer [`NodeLayer::start`]; each step stamps its cell
//!   and one of its four horizontal neighbours, then moves to one of its 18 face-or-edge
//!   neighbours inside the band [`NodeLayer::band`]. It stops at the node's cap of cells or after
//!   its budget of stamps ([`NodeLayer::budget`] stamps a cell of the cap), so about half the
//!   nodes stop short of the cap, as the official ones do.
//! - **Size**: a fixed cap ([`NodeSize::Cap`], the sky's 35, OBSERVED) or a geometric one of a
//!   mean ([`NodeSize::Mean`], the land's, INFERRED through this model from docs/worldgen.md
//!   section 8's 6-connected clusters).
//! - **Placement**: per 64-block square, candidate seeds at random block columns, a count of a
//!   mean set so that, once a candidate within [`NodeLayer::spacing`] of one of higher priority
//!   is dropped, [`NodeLayer::rate`] nodes stand per 1,000 eligible columns (OBSERVED for the sky:
//!   no two nodes' centres within 11). The result depends on no order. A seed stands only
//!   where its column's biome is the layer's and the ground takes it ([`OreGround::anchor`]).
//! - **Values**: the row's own, or the tier's mix ([`super::underground::ore_values`]); fire ore
//!   mixed into a share of the cells and souls into a few nodes, never in a Novice world
//!   (OBSERVED).
//! - **Node size option** ([`NodeScale`], data/tuning.yaml `ore.node_scale`, a world's
//!   `world.ore_node_scale`): at a scale `s` a cap becomes `s` times as many cells, a mean `s`
//!   times as large; the walks, the band and the spacing grow by the cube root of `s`, each
//!   rounded up by the chance of its fraction, so the shape stays the official one (ours). Nodes
//!   stand as often per area as at the official size, up to the most their spacing leaves room
//!   for, so ore per column grows with `s`.
//!
//! Every draw is an integer hash and every number an `f64` operation exact under IEEE 754, so
//! the ore is the same on every machine.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use super::underground::{FIRE_ORE, SOUL_CHAIN, SOUL_CHANCE, SOUL_MOST, ore_values, unit};
use crate::worldgen::mix;
use crate::worlds::{Biome, ZoneLevel};

/// A biome's ore (data/biomes.yaml `ore`): its values, mix-ins and node layers.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OreRow {
    /// Its nodes' values with their weights; none for the tier's mix
    /// ([`super::underground::ore_values`]).
    #[serde(default)]
    pub values: Option<Vec<(u32, u32)>>,
    /// The share of a node's cells that are fire ore, value 3, above Novice.
    pub fire: f64,
    /// The soul mixed into its nodes above Novice ([`SOUL_CHANCE`]), if any.
    pub soul: Option<u32>,
    /// Its layers of nodes; none for no ore.
    pub nodes: Vec<NodeLayer>,
}

/// Where a layer's seeds stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    /// On the ground's top cell: a mound sunk into it.
    Surface,
    /// Under the surface, by [`NodeLayer::depth`]; its cells only in solid ground.
    Buried,
    /// On a cave's wall, by [`NodeLayer::depth`]; its cells only on the wall.
    Wall,
}

/// How many cells a node holds at most: data/biomes.yaml's `{cap: n}` or `{mean: m}`.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum NodeSize {
    /// The same cap for every node.
    Cap {
        /// The cap.
        cap: u32,
    },
    /// A cap drawn per node, geometric of this mean.
    Mean {
        /// The mean.
        mean: f64,
    },
}

/// One layer of a biome's ore nodes (module docs). data/biomes.yaml gives each value's source.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeLayer {
    /// Where its seeds stand.
    pub place: Place,
    /// Nodes per 1,000 eligible block columns.
    pub rate: f64,
    /// How near a seed of higher priority drops a seed, in blocks; at most 64.
    pub spacing: f64,
    /// Its nodes' caps.
    pub size: NodeSize,
    /// The stamps a node takes at most, per cell of its cap.
    pub budget: f64,
    /// The layers below and above the seed's that its cells take, `[-depth, rise]`.
    pub band: [i32; 2],
    /// The layer its walks start from, from the seed's.
    pub start: i32,
    /// The steps of a walk.
    pub walk: f64,
    /// How deep under the surface a buried or wall seed lies, least and most, in blocks.
    #[serde(default)]
    pub depth: Option<[i32; 2]>,
    /// Whether its cells above the ground may hang over air; else each stands on the ground or
    /// on more ore.
    #[serde(default)]
    pub hang: bool,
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

/// The edge of the squares seeds are drawn in, in blocks.
const SQUARE: i32 = 64;

/// The slots a square's candidates are drawn in: each holds one by a chance, so a square holds a
/// binomial count, near enough a Poisson one.
const SLOTS: u64 = 128;

/// The farthest a spacing reaches, in blocks: the squares around a square hold every candidate
/// that may drop one of its own.
const MOST_SPACING: f64 = SQUARE as f64;

/// The longest cap a geometric draw gives, as a factor of its mean (ours: the tail past it holds
/// a share of e⁻¹⁰).
const MEAN_TAIL: f64 = 10.0;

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

/// A cell's six neighbours, which a chain of souls steps by.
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

/// A node's growth, its layer's numbers at the world's scale.
#[derive(Debug, Clone, Copy)]
struct Shape {
    cap: usize,
    budget: usize,
    low: i32,
    high: i32,
    start: i32,
    walk: f64,
}

impl Shape {
    /// The shape of a node of `layer` at `scale`, drawn from `draws`.
    fn draw(layer: &NodeLayer, scale: NodeScale, draws: &mut Draws) -> Self {
        let k = scale.root;
        let cap = match layer.size {
            NodeSize::Cap { cap } => (f64::from(cap) * scale.scale).round().max(1.0),
            NodeSize::Mean { mean } => {
                let mean = (mean * scale.scale).max(1.0);
                let most = (mean * MEAN_TAIL).ceil();
                let mut cap = 1.0;
                while cap < most && unit(draws.draw()) >= 1.0 / mean {
                    cap += 1.0;
                }
                cap
            }
        };
        let low = -draws.round(f64::from(-layer.band[0].min(0)) * k);
        let high = draws.round(f64::from(layer.band[1].max(0)) * k);
        let start = draws.round(f64::from(layer.start) * k).clamp(low, high);
        // Small whole numbers after the rounding: the conversions are exact.
        Self {
            cap: cap as usize,
            budget: (layer.budget * cap * k).round().max(1.0) as usize,
            low,
            high,
            start,
            walk: layer.walk * k,
        }
    }

    /// The cells a node of this shape grows, offsets from its seed, in the order stamped (module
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
        let moves: Vec<[i32; 3]> = R18.to_vec();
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
                let inside: Vec<[i32; 3]> = moves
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

    /// The farthest along x or z a cell of this layer's nodes lies from the seed, at most, its
    /// souls aside.
    fn reach(layer: &NodeLayer, scale: NodeScale) -> i32 {
        // A few blocks: the conversion is exact.
        (layer.walk * scale.root).ceil() as i32 + 1
    }
}

/// The souls mixed into a node: their ore and their cells, each beside the last.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Souls {
    /// Their ore's value.
    pub value: u32,
    /// Their cells, a chain of neighbours from the node's cell nearest its middle.
    pub cells: Vec<[i32; 3]>,
}

/// An ore node: its seed, its layer's rules for which cells show, and its cells.
#[derive(Debug, Clone)]
pub struct OreNode {
    /// Its seed's cell.
    pub seed: [i32; 3],
    /// Where its seed stands.
    pub place: Place,
    /// Whether its cells above the ground may hang over air.
    pub hang: bool,
    /// Its cells with their values, by x, then z, then y.
    cells: Vec<([i32; 3], u32)>,
    /// Its souls.
    pub souls: Souls,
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
    /// The world's tier, which sets the values, fire and souls.
    fn tier(&self) -> ZoneLevel;

    /// The biome of the block column `(x, z)`, if it lies in a zone.
    fn biome_at(&self, x: i32, z: i32) -> Option<Biome>;

    /// Every biome a block column within some hundred blocks of `(x, z)` may lie in.
    fn biomes_near(&self, x: i32, z: i32) -> Vec<Biome>;

    /// The `y` of a seed of `layer` in the block column `(x, z)`, if one may stand there; `draw`
    /// for its depth.
    fn anchor(&self, layer: &NodeLayer, draw: u64, x: i32, z: i32) -> Option<i32>;
}

/// A candidate seed: its block column, its priority and its seed.
#[derive(Debug, Clone, Copy)]
struct Candidate {
    at: [i32; 2],
    priority: u64,
    seed: u64,
}

/// The nodes of each square worked out, by biome, layer and square.
type SquareMemo = HashMap<(Biome, usize, i32, i32), Arc<[Arc<OreNode>]>>;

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

    /// The highest any cell of a node of `layers` stands above its seed's layer, at most.
    #[must_use]
    pub fn rise(&self, layers: &[NodeLayer]) -> i32 {
        layers
            .iter()
            // A few blocks: the conversion is exact.
            .map(|layer| (f64::from(layer.band[1].max(0)) * self.scale.root).ceil() as i32)
            .max()
            .unwrap_or(0)
    }

    /// The deepest any cell of a node of `layers` lies under its seed's layer, at most.
    #[must_use]
    pub fn sink(&self, layers: &[NodeLayer]) -> i32 {
        layers
            .iter()
            // A few blocks: the conversion is exact.
            .map(|layer| (f64::from(-layer.band[0].min(0)) * self.scale.root).ceil() as i32)
            .max()
            .unwrap_or(0)
    }

    /// The nodes of `ground` whose cells may lie in the box from `low` to `high` (block columns,
    /// both inclusive), by biome, layer and square.
    pub fn nodes_near(
        &self,
        ground: &impl OreGround,
        low: [i32; 2],
        high: [i32; 2],
    ) -> Vec<Arc<OreNode>> {
        let middle = [low[0] / 2 + high[0] / 2, low[1] / 2 + high[1] / 2];
        let mut found = Vec::new();
        for biome in ground.biomes_near(middle[0], middle[1]) {
            // A chain of souls may step past a small node's cells, a cell a soul.
            let souls = if biome.row().ore.soul.is_some() {
                SOUL_MOST as i32
            } else {
                0
            };
            for (index, layer) in biome.row().ore.nodes.iter().enumerate() {
                let reach = Shape::reach(layer, self.scale) + souls;
                let square = |v: i32| v.div_euclid(SQUARE);
                for gx in square(low[0] - reach)..=square(high[0] + reach) {
                    for gz in square(low[1] - reach)..=square(high[1] + reach) {
                        let nodes = self.square(ground, biome, index, gx, gz);
                        found.extend(nodes.iter().filter(|n| n.meets(low, high)).cloned());
                    }
                }
            }
        }
        found
    }

    /// The nodes of `biome`'s layer `index` seeded in the square `(gx, gz)`.
    fn square(
        &self,
        ground: &impl OreGround,
        biome: Biome,
        index: usize,
        gx: i32,
        gz: i32,
    ) -> Arc<[Arc<OreNode>]> {
        let key = (biome, index, gx, gz);
        let lock = || self.memo.lock().unwrap_or_else(PoisonError::into_inner);
        {
            let memo = lock();
            if let Some(found) = memo[0].get(&key).or_else(|| memo[1].get(&key)) {
                return Arc::clone(found);
            }
        }
        let layer = &biome.row().ore.nodes[index];
        let salt = mix(self.seed ^ mix(super::salt_of(biome) ^ mix(index as u64)));
        let spacing = (layer.spacing * self.scale.root).min(MOST_SPACING);
        let density = candidate_density(layer.rate / 1_000.0, spacing);
        let mut around = Vec::new();
        for ax in gx - 1..=gx + 1 {
            for az in gz - 1..=gz + 1 {
                around.extend(candidates(salt, density, ax, az));
            }
        }
        let spacing2 = spacing * spacing;
        let nodes: Arc<[Arc<OreNode>]> = candidates(salt, density, gx, gz)
            .into_iter()
            .filter(|c| {
                !around.iter().any(|o| {
                    let (dx, dz) = (f64::from(o.at[0] - c.at[0]), f64::from(o.at[1] - c.at[1]));
                    o.priority > c.priority && dx * dx + dz * dz < spacing2
                })
            })
            .filter(|c| ground.biome_at(c.at[0], c.at[1]) == Some(biome))
            .filter_map(|c| self.node(ground, biome, layer, c))
            .map(Arc::new)
            .collect();
        let mut memo = lock();
        if memo[0].len() >= MEMO {
            memo[1] = std::mem::take(&mut memo[0]);
        }
        memo[0].insert(key, Arc::clone(&nodes));
        nodes
    }

    /// The node of `biome`'s `layer` from the candidate `c`, if the ground takes its seed.
    fn node(
        &self,
        ground: &impl OreGround,
        biome: Biome,
        layer: &NodeLayer,
        c: Candidate,
    ) -> Option<OreNode> {
        let row = &biome.row().ore;
        let [x, z] = c.at;
        let y = ground.anchor(layer, mix(c.seed ^ 0xDE), x, z)?;
        let mut draws = Draws::new(mix(c.seed ^ 0x6E0));
        let shape = Shape::draw(layer, self.scale, &mut draws);
        let offsets = shape.grow(&mut draws);
        let tier = ground.tier();
        let novice = tier == ZoneLevel::NOVICE;
        let values = row
            .values
            .clone()
            .unwrap_or_else(|| ore_values(tier, biome));
        let value = pick(&values, mix(c.seed ^ 0x7A1));
        let fire = if novice { 0.0 } else { row.fire };
        let mut cells: Vec<([i32; 3], u32)> = offsets
            .iter()
            .map(|&[dx, dy, dz]| {
                let at = [x + dx, y + dy, z + dz];
                let cell = mix(c.seed ^ mix(at[0] as u64 ^ mix(at[1] as u64 ^ mix(at[2] as u64))));
                let value = if unit(mix(cell ^ 0xF1)) < fire {
                    FIRE_ORE
                } else {
                    value
                };
                (at, value)
            })
            .collect();
        let souls = match row.soul.filter(|_| !novice) {
            Some(soul) => souls(&mut cells, soul, soul_count(mix(c.seed ^ 0x5001))),
            None => Souls::default(),
        };
        cells.sort_unstable_by_key(|&([cx, cy, cz], _)| (cx, cz, cy));
        let xs = cells.iter().map(|(at, _)| at[0]);
        let zs = cells.iter().map(|(at, _)| at[2]);
        let low = [xs.clone().min().unwrap_or(x), zs.clone().min().unwrap_or(z)];
        let high = [xs.max().unwrap_or(x), zs.max().unwrap_or(z)];
        Some(OreNode {
            seed: [x, y, z],
            place: layer.place,
            hang: layer.hang,
            cells,
            souls,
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

/// How many souls a node whose draw is `draw` holds: none but by [`SOUL_CHANCE`], then one more
/// by [`SOUL_CHAIN`] each, at most [`SOUL_MOST`].
fn soul_count(draw: u64) -> usize {
    if unit(draw) >= SOUL_CHANCE {
        return 0;
    }
    let mut count = 1;
    while count < SOUL_MOST && unit(mix(draw ^ count as u64)) < SOUL_CHAIN {
        count += 1;
    }
    count
}

/// `count` souls of `value` mixed into a node's `cells`: from its cell nearest its middle, each
/// next one a neighbour of the last, a cell of the node where one is free, else the cell beside
/// (ours; OBSERVED, a golden soul lies inside a cluster of other ore in 43 of 46 cases).
fn souls(cells: &mut Vec<([i32; 3], u32)>, value: u32, count: usize) -> Souls {
    if count == 0 || cells.is_empty() {
        return Souls::default();
    }
    let n = cells.len() as i64;
    let sum = |axis: usize| cells.iter().map(|(at, _)| i64::from(at[axis])).sum::<i64>();
    let middle = [sum(0), sum(1), sum(2)];
    // Distances times the count, to stay whole.
    let away = |at: [i32; 3]| -> i64 {
        (0..3)
            .map(|k| (i64::from(at[k]) * n - middle[k]).pow(2))
            .sum()
    };
    let first = cells
        .iter()
        .map(|&(at, _)| at)
        .min_by_key(|&at| (away(at), at))
        .unwrap_or([0, 0, 0]);
    let mut chain = vec![first];
    while chain.len() < count {
        let [x, y, z] = chain[chain.len() - 1];
        let free = |at: &[i32; 3]| !chain.contains(at);
        let beside: Vec<[i32; 3]> = N6
            .iter()
            .map(|d| [x + d[0], y + d[1], z + d[2]])
            .filter(free)
            .collect();
        let held = beside
            .iter()
            .find(|at| cells.iter().any(|(cell, _)| cell == *at));
        let Some(&next) = held.or_else(|| beside.first()) else {
            break;
        };
        chain.push(next);
    }
    for &at in &chain {
        match cells.iter_mut().find(|(cell, _)| *cell == at) {
            Some(cell) => cell.1 = value,
            None => cells.push((at, value)),
        }
    }
    Souls {
        value,
        cells: chain,
    }
}

/// The candidates of the square `(gx, gz)`, `density` per block column.
fn candidates(salt: u64, density: f64, gx: i32, gz: i32) -> Vec<Candidate> {
    let square = mix(salt ^ mix((gx as u64) ^ mix(gz as u64 ^ 0x5C)));
    let area = f64::from(SQUARE * SQUARE);
    let chance = (density * area / SLOTS as f64).min(1.0);
    (0..SLOTS)
        .map(|slot| mix(square ^ mix(slot ^ 0x5107)))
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

/// The candidates' density per block column that leaves `kept` per block column once a candidate
/// within `spacing` of one of higher priority is dropped: `(1 - e^(-λA)) / A = kept` for `A` the
/// disc of `spacing`, solved by bisection with a series for the exponential, so every machine
/// gets the same density. Past the most a spacing leaves, the most.
fn candidate_density(kept: f64, spacing: f64) -> f64 {
    let area = std::f64::consts::PI * spacing * spacing;
    if area <= 0.0 || kept <= 0.0 {
        return kept.max(0.0);
    }
    // The mean of the candidates near one, x = λA, solves 1 - e^(-x) = kept A.
    let target = (kept * area).min(0.999_99);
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

/// `e^x` for `x` in 0 to 12 by its series, in exact operations.
fn exp(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    for n in 1..80 {
        term *= x / f64::from(n);
        sum += term;
    }
    sum
}
