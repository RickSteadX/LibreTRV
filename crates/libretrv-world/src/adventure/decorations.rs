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
/// counts them in captured columns); the Radiant pillars' and the dino air trees' updraft
/// sources (158, OBSERVED in the Radiant Ruins under every air current off its lairs, and over the
/// air trees' trunks in the Prehistoric Forest), the Radiant water rocks' still water (19,
/// OBSERVED: 1,022 of the capture's falls start under still water) and the dragon pools' lava
/// (67, OBSERVED: 58.5 lava cells per 10,000 block columns of dragon01, in the pools'
/// footprints). The other types grown blueprints hold do not show where they stand (OBSERVED:
/// the fake air 39, the neon LEDs 94 and the top devices' 121 and 151, under 10 cells per 10,000
/// block columns of their paths).
pub const KEPT_TYPES: [u16; 8] = [18, 21, 54, 55, 56, LAVA_KIND, UPDRAFT_SOURCE, WATER_KIND];

/// Lava's kind (FACT, the install's `gameplay/lava`, type 67).
const LAVA_KIND: u16 = 67;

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

/// A voxel's raw word: its colour, red the high byte, and its fourth byte from bit 24 (FACT, the
/// blueprint's `w`; [`WordRule::Official`] stamps it).
#[must_use]
pub fn raw_word(voxel: &Voxel) -> u32 {
    let colour = voxel.colour;
    u32::from(colour.r) << 16
        | u32::from(colour.g) << 8
        | u32::from(colour.b)
        | u32::from(voxel.flags) << 24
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

/// How a placed decoration's cells take their words ([`WordRule::cell`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WordRule {
    /// trvd's: [`voxel_cell`]'s cell, turned by [`turned_cell`]. Every world but the Cursed
    /// Skylands' (notes/sky/plan.md question 15).
    #[default]
    Legacy,
    /// The Cursed Skylands' (OBSERVED, notes/sky/gap-1-3.md section 4: 842 of 852 placements): the
    /// voxel's word `w` (its colour and its fourth byte from bit 24) with bits 0 to 26 as they
    /// are, bits 27 and 28 its own turn `b` less the placement's `t`, mod 4, then bit 29 on still
    /// water, glow and the other marked kinds ([`crate::columns::MARKED_KINDS`]; the glass ones
    /// INFERRED) and bits 29 and 30 on an updraft source; kind 21 none.
    Official,
}

impl WordRule {
    /// The cell a decoration's voxel stamps, its legacy cell `cell` and raw word `word`
    /// ([`Decoration::words`]), placed turned `turns` quarter turns, the decoration's own marks
    /// `marks` ([`Decoration::marks`]) on it too under [`WordRule::Official`].
    #[must_use]
    pub fn cell(self, cell: Cell, word: u32, turns: u8, marks: u32) -> Cell {
        match self {
            Self::Legacy => turned_cell(cell, turns),
            Self::Official => {
                let turn = ((word >> 27).wrapping_sub(u32::from(turns))) & 3;
                let marked =
                    crate::columns::MARKED_KINDS.contains(&cell.kind) || cell.kind == WATER_KIND;
                let source = if cell.kind == UPDRAFT_SOURCE {
                    PROTECTED_CELL_BIT
                } else {
                    0
                };
                let bits = if marked { NO_ITEM_CELL_BIT } else { 0 } | source | marks;
                Cell {
                    data: (word & 0x07FF_FFFF) | turn << 27 | bits,
                    ..cell
                }
            }
        }
    }
}

/// A decoration: a blueprint's cells by offset from its origin, the cell its origin stands in.
#[derive(Clone, PartialEq, Eq)]
pub struct Decoration {
    name: String,
    /// Per block column offset `(x, z)`, its cells by `y` offset, rising.
    columns: BTreeMap<(i32, i32), Vec<(i32, Cell)>>,
    cells: usize,
    /// The block column offsets of its ground layer ([`Decoration::base`]), at most
    /// [`BASE_PROBES`] of them spread over it.
    base: Vec<(i32, i32)>,
    /// The block column offsets of its top layer, as many: those a hanging one hangs from.
    hold: Vec<(i32, i32)>,
    /// The block entity bodies of its cells that carry one, by offset: a prop's plants'.
    bodies: BTreeMap<[i32; 3], Arc<[u8]>>,
    /// Per block column offset, its cells' raw words ([`Decoration::words`]), as `columns`.
    words: BTreeMap<(i32, i32), Vec<u32>>,
    /// The bits [`WordRule::Official`] sets on every cell of it ([`Decoration::marks`]).
    marks: u32,
}

/// The offsets of the block columns of `columns` whose cells are `held`, at most [`BASE_PROBES`]
/// spread over them.
fn probes(
    columns: &BTreeMap<(i32, i32), Vec<(i32, Cell)>>,
    held: impl Fn(&[(i32, Cell)]) -> bool,
) -> Vec<(i32, i32)> {
    let layer: Vec<(i32, i32)> = (columns.iter())
        .filter(|(_, cells)| held(cells))
        .map(|(&at, _)| at)
        .collect();
    let every = layer.len().div_ceil(BASE_PROBES).max(1);
    layer.into_iter().step_by(every).collect()
}

/// The most block columns of a decoration's ground or top layer its placing reads the ground under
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
        Self::with_words(
            name,
            cells.into_iter().map(|(at, cell)| (at, cell, cell.data)),
        )
    }

    /// [`Decoration::new`], each cell with its voxel's raw word beside it ([`Decoration::words`]).
    pub fn with_words(
        name: impl Into<String>,
        cells: impl IntoIterator<Item = ([i32; 3], Cell, u32)>,
    ) -> Self {
        type Held = Vec<(i32, Cell, u32)>;
        let mut held: BTreeMap<(i32, i32), Held> = BTreeMap::new();
        let mut count = 0;
        for ([x, y, z], cell, word) in cells {
            let column = held.entry((x, z)).or_default();
            if column.iter().any(|&(at, ..)| at == y) {
                continue;
            }
            column.push((y, cell, word));
            count += 1;
        }
        let (mut columns, mut words) = (BTreeMap::new(), BTreeMap::new());
        for (at, mut column) in held {
            column.sort_unstable_by_key(|&(y, ..)| y);
            words.insert(at, column.iter().map(|&(.., word)| word).collect());
            columns.insert(
                at,
                column.into_iter().map(|(y, cell, _)| (y, cell)).collect(),
            );
        }
        // The ground layer: its lowest at or over its origin's, else its lowest.
        let first = |cells: &Vec<(i32, Cell)>| {
            (cells.iter().find(|&&(y, _)| y >= 0))
                .or(cells.first())
                .map(|&(y, _)| y)
        };
        let ground = columns.values().filter_map(first).min().unwrap_or(0);
        let top = (columns.values())
            .filter_map(|cells| cells.last().map(|&(y, _)| y))
            .max()
            .unwrap_or(0);
        let base = probes(&columns, |cells| cells.iter().any(|&(y, _)| y == ground));
        let hold = probes(&columns, |cells| {
            cells.last().is_some_and(|&(y, _)| y == top)
        });
        Self {
            name: name.into(),
            columns,
            cells: count,
            base,
            hold,
            bodies: BTreeMap::new(),
            words,
            marks: 0,
        }
    }

    /// A decoration of a lone archive blueprint's cells `cells` (a UGC prop's, read as a pad,
    /// [`libretrv_content::dungeon::PieceCells`]): every cell of its kind with its word, plants
    /// and water under their light, the rest at a solid cell's, each record the block entity of
    /// its cell; `marks` on every cell under [`WordRule::Official`].
    #[must_use]
    pub fn from_piece(
        name: impl Into<String>,
        cells: &libretrv_content::dungeon::PieceCells,
        marks: u32,
    ) -> Self {
        let made = cells.cells.iter().map(|cell| {
            let plant = crate::block_kinds::PLANTS.contains(&cell.kind)
                || cell.kind == super::harvest::RESOURCE_KIND;
            let light = match cell.kind {
                _ if plant => crate::columns::SKY_LIGHT,
                WATER_KIND => super::WATER_LIGHT,
                _ => SOLID_LIGHT,
            };
            let made = Cell {
                kind: cell.kind,
                data: cell.data,
                light,
            };
            (cell.pos, made, cell.data)
        });
        let mut prop = Self::with_words(name, made);
        let held = |pos: [i32; 3]| {
            prop.column(pos[0], pos[2])
                .iter()
                .any(|&(y, _)| y == pos[1])
        };
        let bodies: BTreeMap<[i32; 3], Arc<[u8]>> = (cells.records.iter())
            .filter(|(pos, _)| held(**pos))
            .map(|(pos, body)| (*pos, Arc::from(body.as_slice())))
            .collect();
        prop.bodies = bodies;
        prop.marks = marks;
        prop
    }

    /// The raw words of the cells of the block column at offset `(x, z)`, as
    /// [`Decoration::column`] gives them: a blueprint voxel's colour with its fourth byte from bit
    /// 24, a cell made otherwise its data.
    #[must_use]
    pub fn words(&self, x: i32, z: i32) -> &[u32] {
        self.words.get(&(x, z)).map_or(&[][..], Vec::as_slice)
    }

    /// The bits [`WordRule::Official`] sets on every cell of it: a UGC prop's no-item bit
    /// (OBSERVED, all 2,269 voxels of both updraft houses, notes/sky/gap-1-3.md section 8), else
    /// none.
    #[must_use]
    pub fn marks(&self) -> u32 {
        self.marks
    }

    /// A prop cut from captures (trvcap props): every voxel of `blueprint` as the cell it was,
    /// its type the kind, its colour and flags the data word (red the high byte, the flags from
    /// bit 24), plants under the sky's light and the rest at a solid cell's, and each record the
    /// block entity body of its cell (a plant's, [`prefab_body`]).
    #[must_use]
    pub fn from_prop(name: impl Into<String>, blueprint: &Blueprint) -> Self {
        let cells = blueprint.voxels.iter().map(|voxel| {
            let colour = voxel.colour;
            let rgb = u32::from(colour.r) << 16 | u32::from(colour.g) << 8 | u32::from(colour.b);
            let plant = crate::block_kinds::PLANTS.contains(&voxel.block_type)
                || voxel.block_type == super::harvest::RESOURCE_KIND;
            let light = if plant {
                crate::columns::SKY_LIGHT
            } else {
                SOLID_LIGHT
            };
            let data = rgb | u32::from(voxel.flags) << 24;
            let cell = Cell {
                kind: voxel.block_type,
                data,
                light,
            };
            (voxel.pos, cell)
        });
        let mut prop = Self::new(name, cells);
        let held = |pos: [i32; 3]| {
            prop.column(pos[0], pos[2])
                .iter()
                .any(|&(y, _)| y == pos[1])
        };
        let bodies: BTreeMap<[i32; 3], Arc<[u8]>> = (blueprint.entities.iter())
            .filter(|record| held(record.pos))
            .map(|record| (record.pos, Arc::from(record.data.as_slice())))
            .collect();
        prop.bodies = bodies;
        prop
    }

    /// The block entity body its cell at the offset `at` carries, if it carries one.
    #[must_use]
    pub fn body(&self, at: [i32; 3]) -> Option<&[u8]> {
        self.bodies.get(&at).map(|body| &body[..])
    }

    /// The decoration of the blueprint `blueprint`, named `name`: the cells of its voxels of
    /// [`KEPT_TYPES`] ([`voxel_cell`]), at their origin-relative positions, each voxel's raw word
    /// beside it ([`Decoration::words`]).
    #[must_use]
    pub(crate) fn from_blueprint(name: impl Into<String>, blueprint: &Blueprint) -> Self {
        Self::with_words(
            name,
            blueprint
                .voxels
                .iter()
                .filter_map(|voxel| Some((voxel.pos, voxel_cell(voxel)?, raw_word(voxel)))),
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

    /// The block column offsets of its ground layer that its placing reads the ground under, at
    /// most [`BASE_PROBES`]: its lowest layer at or over its origin's, else its lowest. Its cells
    /// under its origin's are its roots, which stand in the ground.
    #[must_use]
    pub fn base(&self) -> &[(i32, i32)] {
        &self.base
    }

    /// The block column offsets of its top layer that a hanging one's placing reads the run it
    /// hangs from at, at most [`BASE_PROBES`].
    #[must_use]
    pub fn hold(&self) -> &[(i32, i32)] {
        &self.hold
    }

    /// Its lowest cell's `y` offset: under 0 for one with roots.
    #[must_use]
    pub fn low(&self) -> i32 {
        self.columns
            .values()
            .filter_map(|cells| cells.first().map(|&(y, _)| y))
            .min()
            .unwrap_or(0)
    }

    /// Whether it holds an upward updraft source, whose air current rises over it
    /// ([`super::sky::lift`]).
    #[must_use]
    pub fn lifts(&self) -> bool {
        (self.columns.values().flatten()).any(|(_, cell)| super::sky::lifts(*cell))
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
        for (at, body) in &self.bodies {
            for value in at {
                fnv(digest, &value.to_le_bytes());
            }
            fnv(digest, body);
        }
    }
}

/// The decorations a ground draws from, by name.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Decorations {
    by_name: BTreeMap<String, Arc<Decoration>>,
    /// The props cut from captures, by family (data/harvest.yaml `props`).
    props: BTreeMap<String, Vec<Arc<Decoration>>>,
}

impl fmt::Debug for Decorations {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Decorations")
            .field("decorations", &self.by_name.len())
            .field("props", &self.props.values().map(Vec::len).sum::<usize>())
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
            props: BTreeMap::new(),
        }
    }

    /// The decorations with the props `props` too, each with its family; the empty ones left
    /// out.
    #[must_use]
    pub fn with_props(mut self, props: impl IntoIterator<Item = (String, Decoration)>) -> Self {
        for (family, prop) in props.into_iter().filter(|(_, prop)| !prop.is_empty()) {
            self.props.entry(family).or_default().push(Arc::new(prop));
        }
        self
    }

    /// The props of the family `family`, in the order given.
    #[must_use]
    pub fn props(&self, family: &str) -> &[Arc<Decoration>] {
        self.props.get(family).map_or(&[], Vec::as_slice)
    }

    /// The props of a folder `trvcap props` wrote (config `world.props`): each line of its index
    /// [`PROPS_INDEX`] names a prop and its family, its blueprint `{name}.blueprint` beside it.
    /// Read as untrusted data: a blueprint past [`PROP_LIMITS`] or that does not decode is left
    /// out and named in the second list with why.
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidContent`] when the index cannot be read or a line of it is not an
    /// entry.
    pub fn load_props(dir: &std::path::Path) -> Result<LoadedProps, WorldError> {
        #[derive(serde::Deserialize)]
        struct Entry {
            name: String,
            family: String,
        }
        let index = dir.join(PROPS_INDEX);
        let text = std::fs::read_to_string(&index)
            .map_err(|error| WorldError::InvalidContent(format!("{}: {error}", index.display())))?;
        let (mut props, mut failed) = (Vec::new(), Vec::new());
        for (n, line) in text
            .lines()
            .enumerate()
            .filter(|(_, line)| !line.trim().is_empty())
        {
            let entry: Entry = serde_json::from_str(line).map_err(|error| {
                WorldError::InvalidContent(format!("{} line {}: {error}", index.display(), n + 1))
            })?;
            let safe = |part: &str| {
                !part.is_empty()
                    && part.len() <= 64
                    && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            };
            if !safe(&entry.name) || !safe(&entry.family) {
                failed.push((entry.name, "not a prop's name".to_owned()));
                continue;
            }
            let path = dir.join(format!("{}.blueprint", entry.name));
            let read = std::fs::metadata(&path)
                .map_err(|error| error.to_string())
                .and_then(|meta| {
                    (meta.len() <= PROP_LIMITS.bytes)
                        .then_some(())
                        .ok_or_else(|| format!("over {} bytes", PROP_LIMITS.bytes))
                })
                .and_then(|()| std::fs::read(&path).map_err(|error| error.to_string()))
                .and_then(|bytes| blueprint::decode(&bytes).map_err(|error| error.to_string()))
                .and_then(|read| PROP_LIMITS.check(&read).map(|()| read));
            match read {
                Ok(read) => props.push((entry.family, Decoration::from_prop(entry.name, &read))),
                Err(why) => failed.push((entry.name, why)),
            }
        }
        Ok((props, failed))
    }

    /// Every decoration a biome's or a biome path's growth names
    /// ([`BiomeGen::growth`](crate::worlds::BiomeGen::growth)), read from the install's
    /// `blueprints/<name>.blueprint`, else a blueprint of that name in a folder under it. A name
    /// the install lacks, or whose blueprint keeps no cell, is left out, and the biomes grow
    /// without it.
    ///
    /// # Errors
    ///
    /// [`WorldError::Content`] when a blueprint the install holds does not read,
    /// [`WorldError::InvalidContent`] when it does not decode.
    pub fn load(install: &Install) -> Result<Self, WorldError> {
        let mut list = Vec::new();
        for name in growth_names() {
            // The blueprints folder's own, else one in a folder under it (the giantlands' sit in
            // `blueprints/2022/giantlands/environment/`, FACT).
            let file = format!("{name}.blueprint");
            let top = format!("blueprints/{file}");
            let path = match install.entry(&top) {
                Some(_) => top,
                None => match (install.entries_named(&file))
                    .find(|entry| entry.path().starts_with("blueprints/"))
                {
                    Some(entry) => entry.path().to_owned(),
                    None => continue,
                },
            };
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

    /// Whether there are none, props aside.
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
        for (family, props) in &self.props {
            fnv(&mut digest, family.as_bytes());
            for prop in props {
                prop.digest(&mut digest);
            }
        }
        digest
    }
}

/// The body of a plant's block entity: the empty binfab object (OBSERVED, module docs).
pub const PLANT_BODY: [u8; 1] = [0x1E];

/// The props a props folder holds, each with its family, and those it does not read, each with
/// why ([`Decorations::load_props`]).
pub type LoadedProps = (Vec<(String, Decoration)>, Vec<(String, String)>);

/// The index of a props folder (`trvcap props`), a line a prop: `{"name", "family", "seen"}`.
pub const PROPS_INDEX: &str = "props.jsonl";

/// What a prop read from a props folder may hold at most (ours: a giant sunflower is some 26 by
/// 26 blocks, 42 high and 15,000 cells).
pub const PROP_LIMITS: PropLimits = PropLimits {
    bytes: 4 << 20,
    cells: 100_000,
    reach: 48,
    height: 128,
};

/// The limits a prop is read within ([`PROP_LIMITS`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PropLimits {
    /// Its file's bytes.
    pub bytes: u64,
    /// Its voxels and records.
    pub cells: usize,
    /// How far from its origin along x or z a voxel lies.
    pub reach: i32,
    /// Its voxels' `y` from its origin, 0 up to this.
    pub height: i32,
}

impl PropLimits {
    /// Whether `blueprint` lies within them.
    ///
    /// # Errors
    ///
    /// What it passes.
    pub fn check(&self, blueprint: &Blueprint) -> Result<(), String> {
        if blueprint.voxels.len() + blueprint.entities.len() > self.cells {
            return Err(format!("over {} cells", self.cells));
        }
        let within = |[x, y, z]: [i32; 3]| {
            x.abs() <= self.reach && z.abs() <= self.reach && (0..self.height).contains(&y)
        };
        let positions = (blueprint.voxels.iter().map(|voxel| voxel.pos))
            .chain(blueprint.entities.iter().map(|record| record.pos));
        if !positions.into_iter().all(within) {
            return Err(format!(
                "a cell past {} blocks or {} high",
                self.reach, self.height
            ));
        }
        Ok(())
    }
}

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
        self.prefab
            .as_deref()
            .map_or_else(|| PLANT_BODY.to_vec(), prefab_body)
    }
}

/// The block entity body of a resource plant or a prop's plant naming its prefab `prefab`: `08`,
/// the path's length and bytes, `10 00 1E` (OBSERVED: every kind-63 cell of the adventure worlds'
/// capture, its length 1 + 1 + the path's + 3; 38 of 38 moon bulbs of the Radiant Ruins).
#[must_use]
pub fn prefab_body(prefab: &str) -> Vec<u8> {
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

/// The prefab a resource plant's body ([`prefab_body`]) names.
#[must_use]
pub fn body_prefab(body: &[u8]) -> Option<&str> {
    let doc = libretrv_content::binfab::parse_sections(body);
    match doc.sections.first()?.get(0)? {
        libretrv_content::binfab::Value::Bytes(path) => std::str::from_utf8(path).ok(),
        _ => None,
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

/// What grows in a biome: how many decorations stand per 10,000 block columns on its ground,
/// and the blueprints they are, each with its weight; and the same of those that stand on its
/// upper level and hang under it, where its shape gives it one.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct Growth {
    /// Decorations per 10,000 block columns.
    pub density: f64,
    /// Blueprint names and weights, in the order the draw takes them.
    pub kinds: Vec<(String, u32)>,
    /// Those standing on its upper level's top.
    #[serde(default)]
    pub upper: Option<GrowthLayer>,
    /// Those hanging under its upper level's run, their top layer against its lowest cell.
    #[serde(default)]
    pub hanging: Option<GrowthLayer>,
    /// The blueprints whose origin stands this many blocks lower on the ground than another's.
    #[serde(default)]
    pub sunk: BTreeMap<String, i32>,
}

/// One level's growth ([`Growth::upper`], [`Growth::hanging`]): per 10,000 of the zone's block
/// columns, those drawn where the level is not losing theirs.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrowthLayer {
    /// Decorations per 10,000 block columns.
    pub density: f64,
    /// Blueprint names and weights, in the order the draw takes them.
    pub kinds: Vec<(String, u32)>,
}

/// A growth's layer ([`Growth::layers`]): where it stands, its density and its blueprints.
pub type LayerOf<'a> = (GrowthLevel, f64, &'a [(String, u32)]);

/// Where a growth's decorations stand ([`Growth::layers`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrowthLevel {
    /// On the ground.
    Ground,
    /// On the upper level's top.
    Upper,
    /// Under the upper level's run.
    Hanging,
}

impl Growth {
    /// Its layers with what grows in them, the ground's first.
    pub fn layers(&self) -> impl Iterator<Item = LayerOf<'_>> {
        fn level(level: GrowthLevel, layer: Option<&GrowthLayer>) -> Option<LayerOf<'_>> {
            layer.map(|layer| (level, layer.density, &layer.kinds[..]))
        }
        std::iter::once((GrowthLevel::Ground, self.density, &self.kinds[..]))
            .chain(level(GrowthLevel::Upper, self.upper.as_ref()))
            .chain(level(GrowthLevel::Hanging, self.hanging.as_ref()))
    }

    /// Every blueprint name of its layers.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        (self.layers()).flat_map(|(_, _, kinds)| kinds.iter().map(|(name, _)| name.as_str()))
    }
}

/// Every name of every biome's and biome path's growth, sorted, once each.
pub(super) fn growth_names() -> Vec<&'static str> {
    let rows = (Biome::ALL.iter().map(|biome| biome.row()))
        .chain(crate::worlds::BiomeGen::paths().map(|(_, _, row)| row));
    let mut names: Vec<&'static str> = rows.flat_map(|row| row.growth.names()).collect();
    names.sort_unstable();
    names.dedup();
    names
}
