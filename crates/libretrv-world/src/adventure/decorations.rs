//! What grows on an adventure world's ground (docs/worldgen.md section 7):
//! trees, plants and rocks, each one of the install's environment blueprints
//! (`blueprints/e_*.blueprint`), written into the map columns as the cells of its voxels.
//!
//! The official worlds write their trees so (OBSERVED, three official captures,
//! counts only): the cells above their ground are mostly of kind 21, and 99.8 % of
//! the kind-21 cells above S1's highlands hold a colour some `e_` blueprint's voxel has, read as
//! [`voxel_cell`] reads
//! it; [`Growth`] lists the blueprints and densities. A decoration keeps the voxels of
//! [`KEPT_TYPES`]. Plants ([`Plant`], [`BiomeGen::plants`](crate::worlds::BiomeGen::plants)) are
//! model cells of the install's `placeable/block/smalldeco/` items (FACT), which the client draws
//! from a block entity on the cell (FACT, the chunk reader `FUN_14094f170`), its body the empty
//! object `1E` (OBSERVED: all 59,787 model cells of the five goldens' map columns have one, and all
//! but the 72 fishing pools' of kind 179 the empty body).

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use libretrv_content::Install;
use libretrv_content::blueprint::{self, Blueprint, Voxel};
use libretrv_content::kiwi::Cell;

use super::WATER_KIND;
use super::sky::UPDRAFT_SOURCE;
use crate::columns::{
    FNV_START, NO_ITEM_CELL_BIT, PROTECTED_CELL_BIT, SOLID_LIGHT, fnv, marked_cell,
};
use crate::error::WorldError;
use crate::worlds::Biome;

/// The voxel types a decoration keeps: glass (18), solid (21), tiled glass (54), glowing (55)
/// and glowing glass (56), the colour kinds a map cell holds without an object record (OBSERVED:
/// the official trees' cells, kind 21; the others as `docs/research/s9-map-columns.md` section 3
/// counts them in captured columns); the Radiant pillars' updraft sources (158, OBSERVED in the
/// Radiant Ruins under every air current off its lairs) and the Radiant water rocks' still water
/// (19, OBSERVED: 1,022 of the capture's falls start under still water). No other blueprint any
/// biome grows holds either (FACT, the install).
pub const KEPT_TYPES: [u16; 7] = [18, 21, 54, 55, 56, UPDRAFT_SOURCE, WATER_KIND];

/// The cell a voxel writes: its type as the kind and its colour as `0xRRGGBB`, red the high byte
/// (OBSERVED: the official trees' cells match the blueprints' colours so, module docs), light 0,
/// glass and glow with the no-item bit as every official one has it ([`marked_cell`]); `None` for
/// a type outside [`KEPT_TYPES`]. An updraft source's colour is its strength, and it keeps its
/// voxel's flags (its way and turn, wire bits 24 to 28) with bits 29 and 30, as every official
/// one off a lair (OBSERVED, 4,014 of 4,014). Still water keeps its turn alone, with the sea's
/// light at its top ([`super::WATER_LIGHT`]).
#[must_use]
pub fn voxel_cell(voxel: &Voxel) -> Option<Cell> {
    if !KEPT_TYPES.contains(&voxel.block_type) {
        return None;
    }
    let colour = voxel.colour;
    let rgb = u32::from(colour.r) << 16 | u32::from(colour.g) << 8 | u32::from(colour.b);
    let flags = u32::from(voxel.flags & 0x1F) << 24;
    let (data, light) = match voxel.block_type {
        UPDRAFT_SOURCE => (
            rgb | flags | NO_ITEM_CELL_BIT | PROTECTED_CELL_BIT,
            SOLID_LIGHT,
        ),
        WATER_KIND => (flags & TURNED, super::WATER_LIGHT),
        _ => (rgb, SOLID_LIGHT),
    };
    Some(marked_cell(Cell {
        kind: voxel.block_type,
        data,
        light,
    }))
}

/// A cell's quarter turn, wire bits 27 and 28.
const TURNED: u32 = 3 << 27;

/// `cell`, of a decoration turned `turns` quarter turns: an updraft source's or still water's
/// turn (wire bits 27 and 28) turned with it, as a kit's cells turn with their piece; any other
/// cell as it is.
#[must_use]
pub fn turned_cell(cell: Cell, turns: u8) -> Cell {
    if cell.kind != UPDRAFT_SOURCE && cell.kind != WATER_KIND {
        return cell;
    }
    let turn = ((cell.data >> 27) + u32::from(turns)) & 3;
    Cell {
        data: (cell.data & !(3 << 27)) | turn << 27,
        ..cell
    }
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
    pub(crate) fn from_blueprint(name: impl Into<String>, blueprint: &Blueprint) -> Self {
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

    /// Every decoration a biome's growth names
    /// ([`BiomeGen::growth`](crate::worlds::BiomeGen::growth)), read from the install's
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
/// biome's block columns, its block entity's body [`PLANT_BODY`] or its prefab's. data/biomes.yaml
/// gives one as `[kind, value, share]`, or `[kind, value, share, prefab]`.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(from = "PlantRow")]
pub struct Plant {
    /// The cell's kind: 8 grass, 9 bushes, 34 flowers and stones, 63 a plant prefab, 106 reeds.
    pub kind: u16,
    /// Its material value: which of the kind's models (FACT, the `smalldeco` items).
    pub value: u32,
    /// The share of the biome's block columns it stands on.
    pub share: f64,
    /// The prefab its block entity names, for a kind-63 plant.
    pub prefab: Option<String>,
}

/// A plant as data/biomes.yaml gives it.
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum PlantRow {
    Model(u16, u32, f64),
    Prefab(u16, u32, f64, String),
}

impl From<PlantRow> for Plant {
    fn from(row: PlantRow) -> Self {
        let (kind, value, share, prefab) = match row {
            PlantRow::Model(kind, value, share) => (kind, value, share, None),
            PlantRow::Prefab(kind, value, share, prefab) => (kind, value, share, Some(prefab)),
        };
        Self {
            kind,
            value,
            share,
            prefab,
        }
    }
}

impl From<(u16, u32, f64)> for Plant {
    fn from((kind, value, share): (u16, u32, f64)) -> Self {
        Self::from(PlantRow::Model(kind, value, share))
    }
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

    /// Its block entity's body: [`PLANT_BODY`], or for a prefab's plant the binfab object naming
    /// it, `08`, the path's length and bytes, `10 00 1E` (OBSERVED: 38 of 38 moon bulbs of the
    /// Radiant Ruins carry `plant/bulb_moon` so).
    #[must_use]
    pub fn body(&self) -> Vec<u8> {
        let Some(prefab) = &self.prefab else {
            return PLANT_BODY.to_vec();
        };
        let mut body = vec![0x08];
        let mut length = prefab.len();
        loop {
            // Seven bits a byte, the high bit for more: the conversion is exact.
            let byte = (length & 0x7F) as u8;
            length >>= 7;
            if length == 0 {
                body.push(byte);
                break;
            }
            body.push(byte | 0x80);
        }
        body.extend_from_slice(prefab.as_bytes());
        body.extend_from_slice(&[0x10, 0x00, 0x1E]);
        body
    }
}

/// The plant of `plants` a block column whose draw is `draw` grows, with its cell turned by the
/// draw: the first whose shares, added in order, pass the draw's fraction; none past them all.
pub(crate) fn plant_of(plants: &'static [Plant], draw: u64) -> Option<(Cell, &'static Plant)> {
    // The top 53 bits as a fraction, exact in an f64.
    let roll = (draw >> 11) as f64 / (1u64 << 53) as f64;
    let mut reach = 0.0;
    for plant in plants {
        reach += plant.share;
        if roll < reach {
            // Two bits: the conversion is exact.
            return Some((plant.cell((draw & 3) as u8), plant));
        }
    }
    None
}

/// What grows in a biome: how many decorations stand per 10,000 block columns, and the
/// blueprints they are, each with its weight.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct Growth {
    /// Decorations per 10,000 block columns.
    pub density: f64,
    /// Blueprint names and weights, in the order the draw takes them.
    pub kinds: Vec<(String, u32)>,
}

/// Every name of every biome's growth, sorted, once each.
pub(super) fn growth_names() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = Biome::ALL
        .iter()
        .flat_map(|biome| {
            biome
                .row()
                .growth
                .kinds
                .iter()
                .map(|(name, _)| name.as_str())
        })
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}
