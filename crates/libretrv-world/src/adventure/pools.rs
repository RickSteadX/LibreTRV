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
//!   where the row gives one (an alternate ground's by its own path), on the shared spaced sampler
//!   ([`super::spaced`]), no two within `spacing` (ours, under the observed nearest pools' tenth
//!   percentiles of 9 to 21) or a path's own; the paths of one spacing share a sampler. A path's
//!   `shore` keeps its pools that far from any column without the surface.
//! - **Which pool**: a weighted draw of the path's families, else the layer's, else
//!   `land_pools.pools`, under `placeable/fishingpools/<liquid>/` (ours: the capture masks the
//!   pools' bodies); a family the install lacks lays nothing.
//! - **On**: any surface of the liquid, or a layer's `sea_top` only (OBSERVED, the Drowned World:
//!   every pool in place of the sea's top water cell).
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
use crate::data::{Data, LandPoolsTuning, PoolSurface};
use crate::worldgen::mix;

/// Where a layer name without a slash lies (OBSERVED, the official zones' f9 paths).
const GEN: &str = "biome/gen/";

/// A pool item's cell and body, and its weight in the draw.
type PoolItem = (Cell, Arc<[u8]>, u32);

/// Where a layer lays pools in the zones of one biome path, or of every path it names not.
#[derive(Debug, Clone)]
struct PathRule {
    /// Pools per 10,000 surface columns.
    rate: f64,
    spacing: f64,
    /// The least distance from a column without the surface, 0 for none.
    shore: i32,
    pools: Vec<PoolItem>,
}

impl PathRule {
    /// The pool the draw `draw` picks.
    fn pick(&self, draw: u64) -> Option<&PoolItem> {
        let total: u64 = self.pools.iter().map(|(_, _, w)| u64::from(*w)).sum();
        let mut left = draw % total.max(1);
        self.pools.iter().find(|(_, _, weight)| {
            let here = left < u64::from(*weight);
            left = left.saturating_sub(u64::from(*weight));
            here
        })
    }
}

/// The paths of a layer that share one spacing, and so one sampler.
#[derive(Debug, Clone, Copy)]
struct Sampler {
    spacing: f64,
    /// Their highest rate: the sampler's, which each path thins to its own.
    most: f64,
    salt: u64,
}

/// One layer's pools, bound to the install's pool items.
#[derive(Debug, Clone)]
struct PoolLayer {
    /// Its name, without `biome/gen/`.
    name: String,
    liquid: LiquidKind,
    reach: i32,
    sea_top: bool,
    /// Its rule where a path has none of its own.
    rule: PathRule,
    /// A biome path's own rule, by the path's last part.
    paths: BTreeMap<String, PathRule>,
}

impl PoolLayer {
    /// Its rule in a zone of the biome path `path`.
    fn rule_in(&self, path: &str) -> &PathRule {
        let last = path.rsplit('/').next().unwrap_or(path);
        self.paths.get(last).unwrap_or(&self.rule)
    }

    /// Its samplers, one a spacing its rules lay pools at, the layer's own spacing's taking the
    /// layer's salt `salt`.
    fn samplers(&self, salt: u64) -> Vec<Sampler> {
        let mut samplers: Vec<Sampler> = Vec::new();
        for rule in std::iter::once(&self.rule).chain(self.paths.values()) {
            match samplers.iter_mut().find(|s| s.spacing == rule.spacing) {
                Some(sampler) => sampler.most = sampler.most.max(rule.rate),
                None => samplers.push(Sampler {
                    spacing: rule.spacing,
                    most: rule.rate,
                    salt: if rule.spacing == self.rule.spacing {
                        salt
                    } else {
                        mix(salt ^ rule.spacing.to_bits())
                    },
                }),
            }
        }
        samplers.retain(|sampler| sampler.most > 0.0);
        samplers
    }
}

/// The land worlds' pools: tuning.yaml's `land_pools` bound to the install's pool items.
#[derive(Debug, Clone)]
pub struct LandPools {
    layers: Vec<PoolLayer>,
    digest: u64,
}

impl LandPools {
    /// The rule of `data`'s tuning, its pools the items `blocks` names; a layer none of whose
    /// families the catalog holds lays nothing.
    #[must_use]
    pub fn of(data: &Data, blocks: &BlockCatalog) -> Self {
        Self::from_tuning(&data.tuning().land_pools, |path| {
            let id = blocks.item_block(path)?;
            let cell = material_cell(blocks.material(id)?)?;
            Some((cell, Arc::clone(blocks.body(id)?)))
        })
    }

    /// The rule of `tuning`, `item` the cell and body of a pool item's path, if the install holds
    /// it.
    fn from_tuning(
        tuning: &LandPoolsTuning,
        item: impl Fn(&str) -> Option<(Cell, Arc<[u8]>)>,
    ) -> Self {
        let mut digest = FNV_START;
        let mut layers = Vec::new();
        for (name, row) in &tuning.layers {
            let Some(liquid) = (LiquidKind::ALL.into_iter()).find(|kind| kind.name() == row.liquid)
            else {
                continue;
            };
            let bind = |families: &mut dyn Iterator<Item = (&String, u32)>| -> Vec<PoolItem> {
                families
                    .filter_map(|(family, weight)| {
                        let path = format!("placeable/fishingpools/{}/{family}", row.liquid);
                        item(&path).map(|(cell, body)| (cell, body, weight))
                    })
                    .collect()
            };
            let layer_pools = match &row.families {
                Some(families) => bind(&mut families.iter().map(|(f, &w)| (f, w))),
                None => bind(&mut tuning.pools.iter().map(|(f, w)| (f, *w))),
            };
            let mut paths = BTreeMap::new();
            for (path, own) in &row.rates {
                let pools = match &own.families {
                    Some(families) => bind(&mut families.iter().map(|(f, &w)| (f, w))),
                    None => layer_pools.clone(),
                };
                let rule = PathRule {
                    rate: own.rate,
                    spacing: own.spacing.unwrap_or(tuning.spacing),
                    shore: own.shore.unwrap_or(0),
                    pools,
                };
                paths.insert(path.clone(), rule);
            }
            let rule = PathRule {
                rate: row.rate,
                spacing: tuning.spacing,
                shore: 0,
                pools: layer_pools,
            };
            let rules = || std::iter::once(&rule).chain(paths.values());
            if rules().all(|rule| rule.pools.is_empty()) {
                continue;
            }
            // A row's digest is as it was before the paths' own spacings, families and shores
            // where it sets none.
            fnv(&mut digest, name.as_bytes());
            fnv(&mut digest, &row.rate.to_bits().to_le_bytes());
            for (path, own) in &paths {
                fnv(&mut digest, path.as_bytes());
                fnv(&mut digest, &own.rate.to_bits().to_le_bytes());
                if own.spacing != tuning.spacing || own.shore != 0 {
                    fnv(&mut digest, &own.spacing.to_bits().to_le_bytes());
                    fnv(&mut digest, &own.shore.to_le_bytes());
                }
            }
            let own_pools = (paths.values()).filter(|own| own.pools != rule.pools);
            for pools in std::iter::once(&rule)
                .chain(own_pools)
                .map(|rule| &rule.pools)
            {
                for (cell, body, weight) in pools {
                    fnv(&mut digest, &cell.kind.to_le_bytes());
                    fnv(&mut digest, body);
                    fnv(&mut digest, &weight.to_le_bytes());
                }
            }
            let sea_top = row.on == PoolSurface::SeaTop;
            if sea_top {
                fnv(&mut digest, b"sea_top");
            }
            layers.push(PoolLayer {
                name: name.clone(),
                liquid,
                reach: row.reach.unwrap_or(tuning.reach),
                sea_top,
                rule,
                paths,
            });
        }
        fnv(&mut digest, &tuning.spacing.to_bits().to_le_bytes());
        Self { layers, digest }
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

    /// The top water cell of its sea.
    fn sea_level(&self) -> i32;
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
            let salt = mix(seed ^ mix(0x9001 ^ at as u64) ^ super::salt_of(&layer.name));
            for sampler in layer.samplers(salt) {
                let spaced = Spaced::new(sampler.salt, sampler.most / 10_000.0, sampler.spacing);
                let square = Spaced::square_of;
                for gx in square(low[0])..=square(high[0]) {
                    for gz in square(low[1])..=square(high[1]) {
                        for candidate in spaced.kept(gx, gz) {
                            let [x, z] = candidate.at;
                            let inside =
                                (low[0]..=high[0]).contains(&x) && (low[1]..=high[1]).contains(&z);
                            if inside {
                                found.extend(Self::candidate(ground, layer, sampler, candidate));
                            }
                        }
                    }
                }
            }
        }
        found
    }

    /// The pool the candidate `c` of `layer`'s `sampler` lays: none where its zone does not list
    /// the layer, its path's rule takes another sampler or thins it to its own rate, or no wide
    /// surface of the layer's liquid lies there, as far from a column without it as the rule's
    /// shore.
    fn candidate(
        ground: &impl PoolGround,
        layer: &PoolLayer,
        sampler: Sampler,
        c: Candidate,
    ) -> Option<Pool> {
        let [x, z] = c.at;
        let draw = |salt: u64| mix(c.seed ^ salt);
        let (layers, path) = ground.zone_layers(x, z)?;
        let listed = layers.iter().any(|listed| {
            let name = listed.strip_prefix(GEN).unwrap_or(listed);
            name.eq_ignore_ascii_case(&layer.name)
        });
        let rule = layer.rule_in(path);
        if !listed
            || rule.spacing != sampler.spacing
            || unit(draw(0x7A7E)) >= rule.rate / sampler.most
        {
            return None;
        }
        let y = ground.surface(layer.liquid, x, z)?;
        if layer.sea_top && y != ground.sea_level() {
            return None;
        }
        let reach = layer.reach.max(rule.shore);
        for dx in -reach..=reach {
            for dz in -reach..=reach {
                let near = dx.abs() <= layer.reach && dz.abs() <= layer.reach;
                let ashore = dx * dx + dz * dz <= rule.shore * rule.shore;
                if (dx, dz) != (0, 0)
                    && (near || ashore)
                    && !ground.surface_at(layer.liquid, x + dx, y, z + dz)
                {
                    return None;
                }
            }
        }
        let (cell, body, _) = rule.pick(draw(0x9001))?;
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up Drowned World strip (notes/water/plan.md D4d test 4): fae under x -400, with
    /// square islands of dry land, fae's shallows to 0, the ocean past it; the sea's top at 100.
    struct Strip;

    impl Strip {
        fn dry(x: i32, z: i32) -> bool {
            x < -400 && x.rem_euclid(97) < 15 && z.rem_euclid(89) < 15
        }
    }

    impl PoolGround for Strip {
        fn zone_layers(&self, x: i32, _: i32) -> Option<(&[&'static str], &str)> {
            const LAYERS: &[&str] = &["biome/gen/fishingpools_water_open_levelbanded"];
            let path = match x {
                ..-400 => "biome/adventure2/flood/flood_fae_01",
                -400..0 => "biome/adventure2/flood/flood_fae_shallow_01",
                _ => "biome/adventure2/flood/flood_ocean_01",
            };
            Some((LAYERS, path))
        }

        fn surface(&self, _: LiquidKind, x: i32, z: i32) -> Option<i32> {
            (!Self::dry(x, z)).then_some(100)
        }

        fn surface_at(&self, _: LiquidKind, x: i32, y: i32, z: i32) -> bool {
            y == 100 && !Self::dry(x, z)
        }

        fn sea_level(&self) -> i32 {
            100
        }
    }

    #[test]
    fn the_flood_grounds_lay_their_own_pools() {
        // Every family an item: kind 179, its path for a body.
        let pools = LandPools::from_tuning(&Data::builtin().tuning().land_pools, |path| {
            let cell = Cell {
                kind: 179,
                data: 0,
                light: 0,
            };
            Some((cell, Arc::from(path.as_bytes())))
        });
        let laid = pools.laid_in(&Strip, 5, [-1_200, -800], [1_199, 799]);
        let (fae, rest): (Vec<&Pool>, Vec<&Pool>) = laid.iter().partition(|p| p.at[0] < -400);
        let (shallow, ocean): (Vec<&Pool>, Vec<&Pool>) = rest.iter().partition(|p| p.at[0] < 0);
        // The fae shallows lay none (OBSERVED), the fae and the ocean some, on the sea's top.
        assert!(shallow.is_empty(), "{} in the shallows", shallow.len());
        assert!(
            fae.len() > 40 && ocean.len() > 100,
            "{} {}",
            fae.len(),
            ocean.len()
        );
        assert!(
            laid.iter()
                .all(|pool| pool.at[1] == 100 && pool.cell.kind == 179)
        );
        // A fae pool stands 8 or more from dry land.
        for pool in &fae {
            let [x, _, z] = pool.at;
            let near = (-8..=8).flat_map(|dx| (-8..=8).map(move |dz| (dx, dz)));
            let ashore = near.filter(|(dx, dz)| dx * dx + dz * dz < 64);
            assert!(
                !ashore
                    .into_iter()
                    .any(|(dx, dz)| Strip::dry(x + dx, z + dz)),
                "{:?} near land",
                pool.at
            );
        }
        // No two ocean pools within 20, the ocean's families only.
        for (at, pool) in ocean.iter().enumerate() {
            let near = ocean[at + 1..].iter().any(|other| {
                let (dx, dz) = (other.at[0] - pool.at[0], other.at[2] - pool.at[2]);
                dx * dx + dz * dz < 400
            });
            assert!(!near, "{:?} has a pool within 20", pool.at);
            let family = std::str::from_utf8(&pool.body).unwrap();
            assert!(!family.ends_with("normal_mix"), "{family}");
        }
    }
}
