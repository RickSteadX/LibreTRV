//! The fishing pools of the land worlds (tuning.yaml's `land_pools`): the `fishingpools_*` layers
//! a zone lists (WORLD_DATA zone f9) turn a still liquid's surface cell into a pool item's cell
//! (kind 179) with its body, which [`crate::fishing`] fishes as any placed pool.
//!
//! - **Where**: a cell of the layer's still liquid with air or covered air over it, every column
//!   within the layer's `reach` holding the same liquid's surface at the same height, off the
//!   spawn's plateau, a lot and a dungeon's ground. OBSERVED (aw and na, 103-473, 1,483 pools in
//!   28 worlds): every pool cell stands at a liquid's surface, 1,436 with air over them; 98 % of
//!   the water and chocolate pools in bodies of 100 surface cells or more, the plasma ones in
//!   bodies of any size; the lava ones in dragon03's covered lava.
//! - **How many**: a layer's rate per 10,000 block columns of that surface, a biome path's own
//!   where the row gives one, on the shared spaced sampler ([`super::spaced`]), no two within
//!   `spacing` (ours, under the observed nearest pools' tenth percentiles of 9 to 21).
//! - **Which pool**: a weighted draw of the row's families under
//!   `placeable/fishingpools/<liquid>/` (ours: the capture masks the pools' bodies); a family the
//!   install lacks lays nothing.
//!
//! Every draw is an integer hash, so the pools are the same on every machine and run.

use std::collections::BTreeMap;
use std::sync::Arc;

use libretrv_content::kiwi::Cell;

use super::shapes::LiquidKind;
use super::spaced::{Candidate, Spaced};
use super::underground::unit;
use crate::block::BlockCatalog;
use crate::columns::{FNV_START, fnv, material_cell};
use crate::data::{Data, LandPoolsTuning};
use crate::worldgen::mix;

/// Where a layer name without a slash lies (OBSERVED, the official zones' f9 paths).
const GEN: &str = "biome/gen/";

/// One layer's pools, bound to the install's pool items.
#[derive(Debug, Clone)]
struct PoolLayer {
    /// Its name, without `biome/gen/`.
    name: String,
    liquid: LiquidKind,
    rate: f64,
    /// A biome path's own rate, by the path's last part.
    rates: BTreeMap<String, f64>,
    reach: i32,
    /// Its pools' cells and bodies, each with its weight.
    pools: Vec<(Cell, Arc<[u8]>, u32)>,
}

impl PoolLayer {
    /// Its rate in the zone of the biome path `path`.
    fn rate_in(&self, path: &str) -> f64 {
        let last = path.rsplit('/').next().unwrap_or(path);
        self.rates.get(last).copied().unwrap_or(self.rate)
    }

    /// Its highest rate.
    fn most(&self) -> f64 {
        self.rates.values().copied().fold(self.rate, f64::max)
    }

    /// The pool the draw `draw` picks.
    fn pick(&self, draw: u64) -> Option<&(Cell, Arc<[u8]>, u32)> {
        let total: u64 = self.pools.iter().map(|(_, _, w)| u64::from(*w)).sum();
        let mut left = draw % total.max(1);
        self.pools.iter().find(|(_, _, weight)| {
            let here = left < u64::from(*weight);
            left = left.saturating_sub(u64::from(*weight));
            here
        })
    }
}

/// The land worlds' pools: tuning.yaml's `land_pools` bound to the install's pool items.
#[derive(Debug, Clone)]
pub struct LandPools {
    layers: Vec<PoolLayer>,
    spacing: f64,
    digest: u64,
}

impl LandPools {
    /// The rule of `data`'s tuning, its pools the items `blocks` names; a layer none of whose
    /// families the catalog holds lays nothing.
    #[must_use]
    pub fn of(data: &Data, blocks: &BlockCatalog) -> Self {
        Self::from_tuning(&data.tuning().land_pools, blocks)
    }

    fn from_tuning(tuning: &LandPoolsTuning, blocks: &BlockCatalog) -> Self {
        let mut digest = FNV_START;
        let mut layers = Vec::new();
        for (name, row) in &tuning.layers {
            let Some(liquid) = (LiquidKind::ALL.into_iter()).find(|kind| kind.name() == row.liquid)
            else {
                continue;
            };
            let pools: Vec<(Cell, Arc<[u8]>, u32)> = (tuning.pools.iter())
                .filter_map(|(family, weight)| {
                    let path = format!("placeable/fishingpools/{}/{family}", row.liquid);
                    let id = blocks.item_block(&path)?;
                    let cell = material_cell(blocks.material(id)?)?;
                    Some((cell, Arc::clone(blocks.body(id)?), *weight))
                })
                .collect();
            if pools.is_empty() {
                continue;
            }
            fnv(&mut digest, name.as_bytes());
            fnv(&mut digest, &row.rate.to_bits().to_le_bytes());
            for (path, rate) in &row.rates {
                fnv(&mut digest, path.as_bytes());
                fnv(&mut digest, &rate.to_bits().to_le_bytes());
            }
            for (cell, body, weight) in &pools {
                fnv(&mut digest, &cell.kind.to_le_bytes());
                fnv(&mut digest, body);
                fnv(&mut digest, &weight.to_le_bytes());
            }
            layers.push(PoolLayer {
                name: name.clone(),
                liquid,
                rate: row.rate,
                rates: row.rates.clone(),
                reach: row.reach.unwrap_or(tuning.reach),
                pools,
            });
        }
        fnv(&mut digest, &tuning.spacing.to_bits().to_le_bytes());
        Self {
            layers,
            spacing: tuning.spacing,
            digest,
        }
    }

    /// A digest of the rule, for the ground's profile id.
    #[must_use]
    pub fn digest(&self) -> u64 {
        self.digest
    }

    /// The layers of its rule a zone of `layers` lists.
    fn listed<'a>(&'a self, layers: &'a [&str]) -> impl Iterator<Item = &'a PoolLayer> + 'a {
        self.layers.iter().filter(move |layer| {
            layers.iter().any(|path| {
                path.strip_prefix(GEN)
                    .unwrap_or(path)
                    .eq_ignore_ascii_case(&layer.name)
            })
        })
    }
}

/// A pool laid: its cell's place, its cell and its body.
#[derive(Debug, Clone, PartialEq)]
pub struct Pool {
    /// Its cell.
    pub at: [i32; 3],
    /// Its cell's kind and value.
    pub cell: Cell,
    /// Its block entity's body.
    pub body: Arc<[u8]>,
}

/// What the pools ask of the ground they stand in.
pub(super) trait PoolGround {
    /// The generation layers and biome path of the zone of the block column `(x, z)`, where it
    /// copies an official zone.
    fn zone_layers(&self, x: i32, z: i32) -> Option<(&[&'static str], &str)>;

    /// The `y` of the block column `(x, z)`'s highest surface of `liquid`: its still cell with
    /// air or covered air over it; none off the plateau's, a lot's or a dungeon's ground.
    fn surface(&self, liquid: LiquidKind, x: i32, z: i32) -> Option<i32>;

    /// Whether the block column `(x, z)` holds a surface of `liquid` at `y`.
    fn surface_at(&self, liquid: LiquidKind, x: i32, y: i32, z: i32) -> bool;
}

impl LandPools {
    /// The pools of `ground`, whose world's seed is `seed`, in the box from `low` to `high`
    /// (block columns, both inclusive).
    pub(super) fn laid_in(
        &self,
        ground: &impl PoolGround,
        seed: u64,
        low: [i32; 2],
        high: [i32; 2],
    ) -> Vec<Pool> {
        let mut found = Vec::new();
        for (at, layer) in self.layers.iter().enumerate() {
            let most = layer.most();
            if most <= 0.0 {
                continue;
            }
            let salt = mix(seed ^ mix(0x9001 ^ at as u64) ^ super::salt_of(&layer.name));
            let spaced = Spaced::new(salt, most / 10_000.0, self.spacing);
            let square = Spaced::square_of;
            for gx in square(low[0])..=square(high[0]) {
                for gz in square(low[1])..=square(high[1]) {
                    for candidate in spaced.kept(gx, gz) {
                        let [x, z] = candidate.at;
                        let inside =
                            (low[0]..=high[0]).contains(&x) && (low[1]..=high[1]).contains(&z);
                        if inside {
                            found.extend(Self::candidate(ground, layer, most, candidate));
                        }
                    }
                }
            }
        }
        found
    }

    /// The pool the candidate `c` of `layer`, laid at its highest rate `most`, lays: none where
    /// its zone does not list the layer or thins it to its own rate, or no wide surface of the
    /// layer's liquid lies there.
    fn candidate(
        ground: &impl PoolGround,
        layer: &PoolLayer,
        most: f64,
        c: Candidate,
    ) -> Option<Pool> {
        let [x, z] = c.at;
        let draw = |salt: u64| mix(c.seed ^ salt);
        let (layers, path) = ground.zone_layers(x, z)?;
        let listed = layers.iter().any(|listed| {
            let name = listed.strip_prefix(GEN).unwrap_or(listed);
            name.eq_ignore_ascii_case(&layer.name)
        });
        if !listed || unit(draw(0x7A7E)) >= layer.rate_in(path) / most {
            return None;
        }
        let y = ground.surface(layer.liquid, x, z)?;
        let reach = layer.reach;
        for dx in -reach..=reach {
            for dz in -reach..=reach {
                if (dx, dz) != (0, 0) && !ground.surface_at(layer.liquid, x + dx, y, z + dz) {
                    return None;
                }
            }
        }
        let (cell, body, _) = layer.pick(draw(0x9001))?;
        Some(Pool {
            at: [x, y, z],
            cell: *cell,
            body: Arc::clone(body),
        })
    }

    /// Whether any zone of `zones` (their layers) lists one of its layers.
    pub(super) fn lists_any<'a>(
        &self,
        mut zones: impl Iterator<Item = &'a [&'static str]>,
    ) -> bool {
        zones.any(|layers| self.listed(layers).next().is_some())
    }

    /// The liquids of the layers a zone of `layers` lists.
    pub(super) fn liquids(&self, layers: &[&str]) -> Vec<LiquidKind> {
        self.listed(layers).map(|layer| layer.liquid).collect()
    }
}
