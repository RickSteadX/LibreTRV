//! What grows on an adventure world's ground (docs/worldgen.md section 7, docs/worlds-plan.md step
//! W5): trees, plants and rocks, each one of the install's environment blueprints
//! (`blueprints/e_*.blueprint`), written into the map columns as the cells of its voxels.
//!
//! The official worlds write their trees so (OBSERVED, the captures of 2026-10-19, 2026-10-23 and
//! 2026-10-26, counts only): the cells above their ground are mostly of kind 21, and 99.8 % of
//! the kind-21 cells above S1's highlands hold a colour some `e_` blueprint's voxel has, read as
//! [`voxel_cell`] reads it, 0.1 % the other byte order. Matched by colour and size, the objects
//! there are the blueprints [`Biome::growth`] lists, at the densities it gives.
//!
//! A decoration keeps the voxels of the colour kinds a cell draws by itself ([`KEPT_TYPES`]).
//! Anchors, markers, water and lava go.
//!
//! Plants ([`Plant`], [`Biome::plants`]) are model cells: grass, bushes, flowers and pebbles of
//! the install's `placeable/block/smalldeco/` items (FACT, each item names a kind and a value).
//! The client draws a model cell from an object it makes for the cell's block type when the
//! cell's chunk holds a block entity on it (FACT, the chunk reader `FUN_14094f170` reads each
//! block entity's cell, makes the object by the type's vtable +0x158 and reads the body into it).
//! Every model cell of the official columns has one, its body the empty object `1E` (OBSERVED:
//! all 59,787 model cells of the five goldens' map columns have one, and all but the 72 fishing
//! pools' of kind 179 the empty body).

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use trove_content::Install;
use trove_content::blueprint::{self, Blueprint, Voxel};
use trove_content::kiwi::Cell;

use crate::columns::{FNV_START, SOLID_LIGHT, fnv, marked_cell};
use crate::error::WorldError;
use crate::worlds::Biome;

/// The voxel types a decoration keeps: glass (18), solid (21), tiled glass (54), glowing (55)
/// and glowing glass (56), the colour kinds a map cell holds without an object record (OBSERVED:
/// the official trees' cells, kind 21; the others as `docs/research/s9-map-columns.md` section 3
/// counts them in captured columns).
pub const KEPT_TYPES: [u16; 5] = [18, 21, 54, 55, 56];

/// The cell a voxel writes: its type as the kind and its colour as `0xRRGGBB`, red the high byte
/// (OBSERVED: the official trees' cells match the blueprints' colours so, module docs), light 0,
/// glass and glow with the no-item bit as every official one has it ([`marked_cell`]); `None` for
/// a type outside [`KEPT_TYPES`].
#[must_use]
pub fn voxel_cell(voxel: &Voxel) -> Option<Cell> {
    if !KEPT_TYPES.contains(&voxel.block_type) {
        return None;
    }
    let colour = voxel.colour;
    Some(marked_cell(Cell {
        kind: voxel.block_type,
        data: u32::from(colour.r) << 16 | u32::from(colour.g) << 8 | u32::from(colour.b),
        light: SOLID_LIGHT,
    }))
}

/// A decoration: a blueprint's cells by offset from its origin, the cell its origin stands in.
#[derive(Clone, PartialEq, Eq)]
pub struct Decoration {
    name: String,
    /// Per block column offset `(x, z)`, its cells by `y` offset, rising.
    columns: BTreeMap<(i32, i32), Vec<(i32, Cell)>>,
    cells: usize,
    /// The block column offsets of its lowest layer, at most [`BASE_PROBES`] of them spread
    /// over it.
    base: Vec<(i32, i32)>,
}

/// The most block columns of a decoration's lowest layer its placing reads the ground under
/// (ours): the ground under a wide base is read at that many columns spread over it.
pub const BASE_PROBES: usize = 16;

impl fmt::Debug for Decoration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Decoration")
            .field("name", &self.name)
            .field("cells", &self.cells)
            .finish_non_exhaustive()
    }
}

impl Decoration {
    /// A decoration of the cells `cells`, each at its offset `[x, y, z]` from the origin; a later
    /// cell at an offset an earlier one holds is left out.
    pub fn new(name: impl Into<String>, cells: impl IntoIterator<Item = ([i32; 3], Cell)>) -> Self {
        let mut columns: BTreeMap<(i32, i32), Vec<(i32, Cell)>> = BTreeMap::new();
        let mut count = 0;
        for ([x, y, z], cell) in cells {
            let column = columns.entry((x, z)).or_default();
            if column.iter().any(|&(at, _)| at == y) {
                continue;
            }
            column.push((y, cell));
            count += 1;
        }
        for column in columns.values_mut() {
            column.sort_unstable_by_key(|&(y, _)| y);
        }
        let lowest = columns
            .values()
            .filter_map(|cells| cells.first().map(|&(y, _)| y))
            .min()
            .unwrap_or(0);
        let layer: Vec<(i32, i32)> = columns
            .iter()
            .filter(|(_, cells)| cells.first().is_some_and(|&(y, _)| y == lowest))
            .map(|(&at, _)| at)
            .collect();
        let every = layer.len().div_ceil(BASE_PROBES).max(1);
        let base = layer.into_iter().step_by(every).collect();
        Self {
            name: name.into(),
            columns,
            cells: count,
            base,
        }
    }

    /// The decoration of the blueprint `blueprint`, named `name`: the cells of its voxels of
    /// [`KEPT_TYPES`] ([`voxel_cell`]), at their origin-relative positions.
    #[must_use]
    pub fn from_blueprint(name: impl Into<String>, blueprint: &Blueprint) -> Self {
        Self::new(
            name,
            blueprint
                .voxels
                .iter()
                .filter_map(|voxel| Some((voxel.pos, voxel_cell(voxel)?))),
        )
    }

    /// Its name: the blueprint's, `e_...` without the directory and extension.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// How many cells it writes at most.
    #[must_use]
    pub fn len(&self) -> usize {
        self.cells
    }

    /// Whether it has no cell.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.cells == 0
    }

    /// The cells of the block column at offset `(x, z)`, by `y` offset, rising.
    #[must_use]
    pub fn column(&self, x: i32, z: i32) -> &[(i32, Cell)] {
        self.columns.get(&(x, z)).map_or(&[][..], Vec::as_slice)
    }

    /// The block column offsets of its lowest layer that its placing reads the ground under, at
    /// most [`BASE_PROBES`].
    #[must_use]
    pub fn base(&self) -> &[(i32, i32)] {
        &self.base
    }

    /// The block column offsets it fills.
    pub fn footprint(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        self.columns.keys().copied()
    }

    /// The box of its block column offsets, its lowest x and z and its highest; `None` when it
    /// has no cell.
    #[must_use]
    pub fn bounds(&self) -> Option<([i32; 2], [i32; 2])> {
        let mut keys = self.columns.keys();
        let &(x, z) = keys.next()?;
        let (mut low, mut high) = ([x, z], [x, z]);
        for &(x, z) in keys {
            low = [low[0].min(x), low[1].min(z)];
            high = [high[0].max(x), high[1].max(z)];
        }
        Some((low, high))
    }

    /// How far it reaches from its origin along x or z, in blocks.
    #[must_use]
    pub fn reach(&self) -> i32 {
        self.bounds().map_or(0, |(low, high)| {
            low.into_iter().chain(high).map(i32::abs).max().unwrap_or(0)
        })
    }

    /// Its highest cell's `y` offset.
    #[must_use]
    pub fn top(&self) -> i32 {
        self.columns
            .values()
            .filter_map(|cells| cells.last().map(|&(y, _)| y))
            .max()
            .unwrap_or(0)
    }

    /// FNV-1a over its name and cells, in order.
    fn digest(&self, digest: &mut u64) {
        fnv(digest, self.name.as_bytes());
        for (&(x, z), cells) in &self.columns {
            for &(y, cell) in cells {
                for value in [x, y, z] {
                    fnv(digest, &value.to_le_bytes());
                }
                fnv(digest, &cell.kind.to_le_bytes());
                fnv(digest, &cell.data.to_le_bytes());
            }
        }
    }
}

/// The decorations a ground draws from, by name.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Decorations {
    by_name: BTreeMap<String, Arc<Decoration>>,
}

impl fmt::Debug for Decorations {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Decorations")
            .field("decorations", &self.by_name.len())
            .finish()
    }
}

impl Decorations {
    /// No decoration: bare ground.
    #[must_use]
    pub fn none() -> Self {
        Self::default()
    }

    /// The decorations `list`, the empty ones left out; of two with one name the later.
    pub fn new(list: impl IntoIterator<Item = Decoration>) -> Self {
        Self {
            by_name: list
                .into_iter()
                .filter(|decoration| !decoration.is_empty())
                .map(|decoration| (decoration.name.clone(), Arc::new(decoration)))
                .collect(),
        }
    }

    /// Every decoration a biome's growth names ([`Biome::growth`]), read from the install's
    /// `blueprints/<name>.blueprint`. A name the install lacks, or whose blueprint keeps no cell,
    /// is left out, and the biomes grow without it.
    ///
    /// # Errors
    ///
    /// [`WorldError::Content`] when a blueprint the install holds does not read,
    /// [`WorldError::InvalidContent`] when it does not decode.
    pub fn load(install: &Install) -> Result<Self, WorldError> {
        let mut list = Vec::new();
        for name in growth_names() {
            let path = format!("blueprints/{name}.blueprint");
            if install.entry(&path).is_none() {
                continue;
            }
            let data = install.read(&path)?;
            let blueprint = blueprint::decode(&data).map_err(|error| {
                WorldError::InvalidContent(format!("the blueprint {path} does not decode: {error}"))
            })?;
            list.push(Decoration::from_blueprint(name, &blueprint));
        }
        Ok(Self::new(list))
    }

    /// The decoration named `name`.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Arc<Decoration>> {
        self.by_name.get(name)
    }

    /// Every decoration, by name.
    pub fn iter(&self) -> impl Iterator<Item = &Arc<Decoration>> {
        self.by_name.values()
    }

    /// How many there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.by_name.len()
    }

    /// Whether there are none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_name.is_empty()
    }

    /// FNV-1a over every decoration, by name: the terrain's profile id names it, since the
    /// ground's cells change with them.
    #[must_use]
    pub fn digest(&self) -> u64 {
        let mut digest = FNV_START;
        for decoration in self.by_name.values() {
            decoration.digest(&mut digest);
        }
        digest
    }
}

/// The body of a plant's block entity: the empty binfab object (OBSERVED, module docs).
pub const PLANT_BODY: [u8; 1] = [0x1E];

/// A plant: a model cell of `kind` and material value `value` on the surface of a share of a
/// biome's block columns.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plant {
    /// The cell's kind: 8 grass, 9 bushes, 34 flowers and stones, 106 reeds.
    pub kind: u16,
    /// Its material value: which of the kind's models (FACT, the `smalldeco` items).
    pub value: u32,
    /// The share of the biome's block columns it stands on.
    pub share: f64,
}

impl Plant {
    /// Its cell turned `turns` quarter turns: the turn in data bits 27 and 28 (OBSERVED: the
    /// official plants' cells hold the four values there about equally), sky light.
    #[must_use]
    pub fn cell(&self, turns: u8) -> Cell {
        Cell {
            kind: self.kind,
            data: self.value | u32::from(turns & 3) << 27,
            light: crate::columns::SKY_LIGHT,
        }
    }
}

/// What grows in a biome: how many decorations stand per 10,000 block columns, and the
/// blueprints they are, each with its weight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Growth {
    /// Decorations per 10,000 block columns.
    pub density: f64,
    /// Blueprint names and weights.
    pub kinds: &'static [(&'static str, u32)],
}

/// Every name of every biome's growth, sorted, once each.
fn growth_names() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = Biome::ALL
        .iter()
        .flat_map(|biome| biome.growth().kinds.iter().map(|&(name, _)| name))
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

impl Biome {
    /// The biome's plants (module docs). Where a capture holds the biome, the official worlds'
    /// plants on their share of its block columns (OBSERVED, docs/worldgen.md section 7);
    /// elsewhere the install's `smalldeco` items of the biome, ours.
    #[must_use]
    pub fn plants(self) -> &'static [Plant] {
        match self {
            // OBSERVED, three worlds: highlands grass 1.24 to 1.33 %, flowers 0.59 to 0.62 %.
            Self::Highlands => &[
                Plant {
                    kind: 8,
                    value: 0,
                    share: 0.013,
                },
                Plant {
                    kind: 34,
                    value: 0,
                    share: 0.006,
                },
            ],
            // OBSERVED, three worlds: peaceful grass 1.49 to 1.54 %, bushes 0.25 to 0.27 %.
            Self::Peaceful => &[
                Plant {
                    kind: 8,
                    value: 10,
                    share: 0.015,
                },
                Plant {
                    kind: 9,
                    value: 1,
                    share: 0.0026,
                },
            ],
            // Ours: the undead grass and skulls as around the hub of Shadows Eve (OBSERVED, 1.3 to
            // 2.1 % and 0.01 to 0.07 %).
            Self::Undead => &[
                Plant {
                    kind: 8,
                    value: 1,
                    share: 0.017,
                },
                Plant {
                    kind: 34,
                    value: 23,
                    share: 0.0004,
                },
            ],
            // Ours: the fae grasses and bushes.
            Self::Fae => &[
                Plant {
                    kind: 8,
                    value: 6,
                    share: 0.005,
                },
                Plant {
                    kind: 8,
                    value: 7,
                    share: 0.005,
                },
                Plant {
                    kind: 8,
                    value: 8,
                    share: 0.005,
                },
                Plant {
                    kind: 34,
                    value: 5,
                    share: 0.002,
                },
                Plant {
                    kind: 34,
                    value: 6,
                    share: 0.002,
                },
            ],
            // OBSERVED, two worlds: pebbles 1.19 to 1.39 %, grass of value 19 0.44 to 0.55 %, the
            // frontier grass and stones 0.02 to 0.06 % each.
            Self::Frontier => &[
                Plant {
                    kind: 34,
                    value: 32,
                    share: 0.012,
                },
                Plant {
                    kind: 8,
                    value: 19,
                    share: 0.0048,
                },
                Plant {
                    kind: 8,
                    value: 2,
                    share: 0.0004,
                },
                Plant {
                    kind: 34,
                    value: 33,
                    share: 0.0004,
                },
            ],
            // OBSERVED, two candy biomes: the candy stones 0.26 to 0.32 % each, the gumdrops 0.02
            // to 0.04 % each.
            Self::Candy => &[
                Plant {
                    kind: 34,
                    value: 24,
                    share: 0.003,
                },
                Plant {
                    kind: 34,
                    value: 25,
                    share: 0.003,
                },
                Plant {
                    kind: 34,
                    value: 26,
                    share: 0.0004,
                },
                Plant {
                    kind: 34,
                    value: 27,
                    share: 0.0003,
                },
                Plant {
                    kind: 34,
                    value: 28,
                    share: 0.0004,
                },
                Plant {
                    kind: 34,
                    value: 29,
                    share: 0.0003,
                },
            ],
            // Ours: the dragon grass, bush and rocks.
            Self::Dragon => &[
                Plant {
                    kind: 34,
                    value: 8,
                    share: 0.006,
                },
                Plant {
                    kind: 34,
                    value: 7,
                    share: 0.002,
                },
                Plant {
                    kind: 34,
                    value: 9,
                    share: 0.001,
                },
                Plant {
                    kind: 34,
                    value: 10,
                    share: 0.001,
                },
            ],
            // Ours: the radiant grass and flowers.
            Self::Radiant => &[
                Plant {
                    kind: 8,
                    value: 11,
                    share: 0.01,
                },
                Plant {
                    kind: 8,
                    value: 12,
                    share: 0.003,
                },
                Plant {
                    kind: 8,
                    value: 13,
                    share: 0.003,
                },
            ],
            // Ours: the dinosaurs' plants.
            Self::Dino => &[
                Plant {
                    kind: 8,
                    value: 23,
                    share: 0.007,
                },
                Plant {
                    kind: 8,
                    value: 24,
                    share: 0.007,
                },
            ],
            // OBSERVED, the Uber 9 world: the radiant grass and flowers 0.40 to 0.41 % each, the
            // giantlands grasses 0.21 to 0.27 % each, on both levels.
            Self::Giantlands => &[
                Plant {
                    kind: 8,
                    value: 11,
                    share: 0.004,
                },
                Plant {
                    kind: 8,
                    value: 12,
                    share: 0.004,
                },
                Plant {
                    kind: 8,
                    value: 13,
                    share: 0.004,
                },
                Plant {
                    kind: 106,
                    value: 4,
                    share: 0.0027,
                },
                Plant {
                    kind: 8,
                    value: 29,
                    share: 0.0023,
                },
                Plant {
                    kind: 8,
                    value: 28,
                    share: 0.0021,
                },
            ],
            // No plant grows on the official tundra's snow (OBSERVED), nor on the sea's floor.
            Self::Sea | Self::Tundra => &[],
        }
    }

    /// What grows in the biome (module docs). Where a capture holds the biome, its blueprints,
    /// weights and density are what grows there in the official worlds: the objects above the
    /// ground matched to a blueprint by colour and size, counted (OBSERVED, docs/worldgen.md
    /// section 7). Elsewhere they are ours, from the install's blueprints of the biome's
    /// family.
    #[must_use]
    pub fn growth(self) -> Growth {
        let (density, kinds): (f64, &'static [(&'static str, u32)]) = match self {
            // OBSERVED: 1,033 objects on 589,468 block columns of three worlds' highlands; the
            // rock `e_f_rock_01` counts the 75 matched to a test piece of its shape and colours.
            Self::Highlands => (
                17.0,
                &[
                    ("e_f_tree_02", 190),
                    ("e_f_rock_01", 185),
                    ("e_f_tree_01", 151),
                    ("e_f_pinetree_01", 121),
                    ("e_f_tree_03", 99),
                    ("e_f_rock_02", 64),
                    ("e_f_pinetree_02", 57),
                    ("e_f_rock_03", 43),
                    ("e_f_tree_small_01", 42),
                    ("e_f_tree_04", 28),
                    ("e_f_tree_05", 24),
                    ("e_f_tree_small_02", 24),
                    ("e_f_tree_06", 4),
                ],
            ),
            // OBSERVED: 73 objects on 116,050 block columns of three worlds' peaceful hills.
            Self::Peaceful => (
                6.0,
                &[
                    ("e_fl_tree_orange_04", 18),
                    ("e_fl_tree_orange_02", 17),
                    ("e_fl_rock_medium_01", 16),
                    ("e_fl_tree_orange_01", 10),
                    ("e_fl_tree_orange_05", 5),
                    ("e_fl_tree_orange_03", 4),
                    ("e_fl_rock_large_01", 3),
                ],
            ),
            // Ours: the install's undead trees, weighted as they stand around the hub of
            // Shadows Eve (OBSERVED, 296 objects on 310,528 block columns of six connections).
            Self::Undead => (
                9.0,
                &[
                    ("e_u_tree_01", 122),
                    ("e_a2_u_tree_02", 28),
                    ("e_u_tree_06", 27),
                    ("e_u_tree_02", 25),
                    ("e_a2_u_tree_04", 25),
                    ("e_u_tree_04", 24),
                    ("e_a2_u_tree_05", 17),
                    ("e_u_tree_03", 11),
                    ("e_a2_u_tree_06", 8),
                    ("e_u_tree_05", 5),
                    ("e_a2_u_tree_03", 4),
                ],
            ),
            // Ours: the install's fae trees, rocks and bushes.
            Self::Fae => (
                14.0,
                &[
                    ("e_fae_tree_med_01", 4),
                    ("e_fae_tree_med_02", 4),
                    ("e_fae_tree_small_01", 3),
                    ("e_fae_tree_small_02", 3),
                    ("e_fae_bush_01", 3),
                    ("e_fae_tree_large_01", 2),
                    ("e_fae_tree_large_02", 2),
                    ("e_fae_rock_02", 2),
                    ("e_fae_rock_03", 2),
                ],
            ),
            // OBSERVED: 158 objects on 298,128 block columns of two worlds' frontier.
            Self::Frontier => (
                5.0,
                &[
                    ("e_d_rock_small", 71),
                    ("e_d_skull_polish", 27),
                    ("e_d_rib_01", 24),
                    ("e_d_rock_small_02", 19),
                    ("e_d_cactus_large", 14),
                    ("e_d_rock_pillar_02", 1),
                    ("e_d_rock_pillar_05", 1),
                    ("e_d_watertower_01", 1),
                ],
            ),
            // Ours, after the one blueprint matched in the captured tundra (OBSERVED, 5 objects;
            // its other objects are of other kinds).
            Self::Tundra => (
                6.0,
                &[
                    ("e_s_ice_plume_01", 5),
                    ("e_s_ice_spike_01", 3),
                    ("e_s_ice_spike_02", 3),
                    ("e_s_ice_spike_03", 2),
                    ("e_s_ice_hill_01", 2),
                    ("e_s_icespire_04", 1),
                ],
            ),
            // OBSERVED: 114 objects on 188,458 block columns of two candy biomes.
            Self::Candy => (
                6.0,
                &[
                    ("e_candy_prop_tree_01", 41),
                    ("e_candy_prop_mint_stick_01", 25),
                    ("e_candy_prop_tree_03", 20),
                    ("e_candy_prop_tree_02", 16),
                    ("e_candy_prop_mint_stick_02", 9),
                    ("e_candy_prop_icecream_02", 3),
                ],
            ),
            // Ours: the install's dragon spikes, pillars and rocks.
            Self::Dragon => (
                8.0,
                &[
                    ("e_dragon_spike_01", 3),
                    ("e_dragon_spike_02", 3),
                    ("e_dragon_med_rock_01", 3),
                    ("e_dragon_med_rock_02", 3),
                    ("e_dragon_rock_01", 3),
                    ("e_dragon_pillar_01", 2),
                    ("e_dragon_pillar_02", 2),
                    ("e_dragon_pillar_03", 2),
                    ("e_dragon_bush_01", 2),
                ],
            ),
            // Ours: the install's radiant trees and rocks.
            Self::Radiant => (
                10.0,
                &[
                    ("e_radiant_tree_01", 3),
                    ("e_radiant_tree_02", 3),
                    ("e_radiant_tree_03", 3),
                    ("e_radiant_tree_04", 3),
                    ("e_radiant_tree_06", 3),
                    ("e_radiant_rock_01", 2),
                    ("e_radiant_tree_05", 1),
                ],
            ),
            // Ours: the install's swamp and forest trees and clutter of the dinosaurs' lands.
            Self::Dino => (
                14.0,
                &[
                    ("e_dino_forest_tree_medium_01", 3),
                    ("e_dino_forest_tree_medium_02", 3),
                    ("e_dino_forest_tree_small_01", 3),
                    ("e_dino_forest_tree_small_02", 3),
                    ("e_dino_forest_tree_small_03", 3),
                    ("e_dino_swamp_clutter_knee_02", 3),
                    ("e_dino_canopy_tree_01", 2),
                    ("e_dino_canopy_tree_02", 2),
                    ("e_dino_canopy_tree_03", 2),
                    ("e_dino_swamp_grass_gymnosperm_01", 2),
                ],
            ),
            // The sea grows nothing above its water; no blueprint matched the two-level biome's
            // objects (OBSERVED), so it stays bare until a capture names them.
            Self::Sea | Self::Giantlands => (0.0, &[]),
        };
        Growth { density, kinds }
    }
}
