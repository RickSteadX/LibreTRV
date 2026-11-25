//! Block ids and the block catalog.
//!
//! A [`BlockId`] is a position in the [`BlockCatalog`]: first the client's block palette,
//! `prefabs/blocks/mapping/mapping.binfab` (329 entries on build 103-455, each naming a placeable
//! prefab; docs/research/s6-content-census.md §5.1, read by `libretrv_content::tables::BlockPalette`),
//! whose ids are its indices; then, with [`BlockCatalog::with_items`], the block items of the
//! install that the palette does not list. The wire carries no block id. Persisted blocks are
//! stored by [`BlockKey`], the prefab path and its material, which [`BlockCatalog::find`] maps back
//! to the current id. [`BlockCatalog::nearest`] is the one place that picks a block for a blueprint
//! voxel's material ([`voxel_material`]): the same block type, else its family's nearest colour.
//! The families are the catalog's own groups of materials (OBSERVED on 103-455,
//! docs/research/s9-map-columns.md section 13):
//!
//! | Family | Material | Entries | Stands in for |
//! |---|---|---:|---|
//! | colour | type 24 ([`COLOUR_TYPE`]), flags 0 | 77 (`color/` 70, `primal/` 7) | solid (21), decorative (28) and every other type without entries |
//! | metal | type 24, flags 1 ([`METAL_FLAGS`]) | 31 (`metal/`) | those types with `w` 1, the metal specular (FACT-P4) |
//! | glass | type 18 ([`GLASS_TYPE`]), flags 3 | 36 (`glass/`) | tiled glass (54) |
//! | glow | type 55 ([`GLOW_TYPE`]), flags 0 | 25 (`glow/`) | glowing glass (56) |
//! | textured | type 10, flags 0 | 54 (`textured/`, values are variant numbers) | none |
//! | one per type | dirt 1, grass 2, stone 3, water 19, indestructible 26, ... | 1 to 22 each | none |

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use libretrv_content::blueprint::Voxel;
use libretrv_content::tables::{
    BlockPalette, PlaceableItems, PlacementMaterial, Plants, SPROUT_KIND,
};

use crate::error::WorldError;
use crate::garden;
use crate::voxels;

/// A block palette index (INFERRED representation, see the module notes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockId(pub u32);

impl fmt::Display for BlockId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// The content of one block position.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Block {
    /// Empty space. Not a palette entry; on the wire it is a map cell of kind 0.
    #[default]
    Air,
    /// A block from the palette.
    Palette(BlockId),
}

impl Block {
    /// The palette id, unless the block is air.
    pub fn id(self) -> Option<BlockId> {
        match self {
            Block::Air => None,
            Block::Palette(id) => Some(id),
        }
    }

    /// Whether the block is air.
    pub fn is_air(self) -> bool {
        self == Block::Air
    }
}

impl fmt::Display for Block {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Block::Air => f.write_str("air"),
            Block::Palette(id) => fmt::Display::fmt(id, f),
        }
    }
}

/// What identifies a palette entry across content patches.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BlockKey {
    /// The placeable prefab path, e.g. `placeable/block/color/blue_01`.
    pub path: String,
    /// Fields 0 to 2 of the palette entry as stored (`PaletteEntry::raw`).
    pub raw: [Option<u64>; 3],
}

impl BlockKey {
    /// A key with no stored fields, for fixtures.
    pub fn path(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            raw: [None; 3],
        }
    }

    /// A key whose fields are `material`'s, as the palette stores them.
    pub fn with_material(path: impl Into<String>, material: PlacementMaterial) -> Self {
        Self {
            path: path.into(),
            raw: material.raw().map(Some),
        }
    }

    /// The voxel material the fields hold (zigzag-decoded block type, flags and value), when all
    /// three are stored.
    pub fn material(&self) -> Option<PlacementMaterial> {
        let [block_type, flags, value] = self.raw;
        let decode = libretrv_content::varint::unzigzag;
        Some(PlacementMaterial {
            block_type: decode(block_type?),
            flags: decode(flags?),
            value: decode(value?),
        })
    }
}

/// The path prefix of the block items [`BlockCatalog::with_items`] adds beyond the palette.
pub const BLOCK_ITEM_PREFIX: &str = "placeable/block/";

/// The block type of the colour blocks (`color/`, `primal/`) and the metal blocks: 24, "placeable
/// colour" (OBSERVED on every one of them, 103-455).
pub const COLOUR_TYPE: i64 = 24;

/// The flags of the metal blocks (OBSERVED on 31 of the 34 `metal/` entries), the blueprint `w` of
/// the metal specular on solids (FACT-P4, docs/research/p4-content-formats.md section 5).
pub const METAL_FLAGS: i64 = 1;

/// The block type of the glass blocks (OBSERVED on all 36 `glass/` entries).
pub const GLASS_TYPE: i64 = 18;

/// The block type of the glowing blocks (OBSERVED on all 25 `glow/` entries).
pub const GLOW_TYPE: i64 = 55;

/// Blueprint types that are glass (FACT-P4: 18 glass, 54 tiled glass) and glowing (55 glowing
/// solid, 56 glowing glass).
const GLASS_TYPES: [i64; 2] = [GLASS_TYPE, 54];
const GLOWING_TYPES: [i64; 2] = [GLOW_TYPE, 56];

/// The material of a blueprint voxel: its type, its `w` byte as the flags, and its colour as a
/// `0xRRGGBB` value. FACT-P4: the voxel's colour bytes are b, g, r, w; INFERRED (strong): a
/// material's value is `0xRRGGBB` (`color/blue_01` 0x001638, docs/research/s9-map-columns.md
/// section 12.2).
pub fn voxel_material(voxel: &Voxel) -> PlacementMaterial {
    let colour = voxel.colour;
    PlacementMaterial {
        block_type: i64::from(voxel.block_type),
        flags: i64::from(voxel.flags),
        value: i64::from(u32::from_be_bytes([0, colour.r, colour.g, colour.b])),
    }
}

/// The colour of a material value, `0xRRGGBB` (its low 24 bits).
fn rgb_of(value: i64) -> [u8; 3] {
    let [_, _, _, _, _, r, g, b] = value.to_be_bytes();
    [r, g, b]
}

/// How far apart two colours look: the "redmean" weighted Euclidean distance, 0 for the same
/// colour and about 765 from black to white.
pub fn colour_distance(a: [u8; 3], b: [u8; 3]) -> f64 {
    let [ar, ag, ab] = a.map(f64::from);
    let [br, bg, bb] = b.map(f64::from);
    let mean = (ar + br) / 2.0;
    let (dr, dg, db) = (ar - br, ag - bg, ab - bb);
    ((2.0 + mean / 256.0) * dr * dr + 4.0 * dg * dg + (2.0 + (255.0 - mean) / 256.0) * db * db)
        .sqrt()
}

/// The block [`BlockCatalog::nearest`] picks for a material.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NearestBlock {
    /// The block.
    pub id: BlockId,
    /// [`colour_distance`] from the material's colour to the block's.
    pub distance: f64,
    /// Whether the block has the material's own block type, so its map cell has the same kind.
    pub same_type: bool,
}

/// The family's block type and flags that stand for a block type without catalog entries, step 2
/// of [`BlockCatalog::nearest`] (ours, module docs): glass and tiled glass take the glass blocks,
/// glowing solid and glowing glass the glow blocks, every other type the colour blocks, or the
/// metal blocks with flags [`METAL_FLAGS`].
pub fn stand_in(block_type: i64, flags: i64) -> (i64, i64) {
    if GLASS_TYPES.contains(&block_type) {
        (GLASS_TYPE, flags)
    } else if GLOWING_TYPES.contains(&block_type) {
        (GLOW_TYPE, 0)
    } else if flags == METAL_FLAGS {
        (COLOUR_TYPE, METAL_FLAGS)
    } else {
        (COLOUR_TYPE, 0)
    }
}

/// A catalog entry with a material, as [`BlockCatalog::nearest`] searches it.
#[derive(Clone, Copy, Debug)]
struct Shade {
    id: BlockId,
    flags: i64,
    rgb: [u8; 3],
}

/// One catalog entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockEntry {
    /// The palette index.
    pub id: BlockId,
    /// Its identity.
    pub key: BlockKey,
}

/// The palette, and the block items beyond it, indexed for lookups by id, by key, by path and by
/// held item.
#[derive(Clone, Debug, Default)]
pub struct BlockCatalog {
    entries: Vec<BlockEntry>,
    /// (ASCII-lowercased path, raw fields) to the first id with that key.
    by_key: HashMap<(String, [Option<u64>; 3]), BlockId>,
    /// ASCII-lowercased path to every id with that path, in order.
    by_path: HashMap<String, Vec<BlockId>>,
    /// ASCII-lowercased item path to the block that item places ([`BlockCatalog::with_items`]).
    by_item: HashMap<String, BlockId>,
    /// Block type to the entries with a material of that type, in id order.
    by_type: HashMap<i64, Vec<Shade>>,
    /// The block-entity body a block's cell carries ([`BlockCatalog::with_plants`]).
    bodies: HashMap<BlockId, Arc<[u8]>>,
    /// The block types of the blocks in `bodies` ([`BlockCatalog::bodied`]).
    bodied: HashSet<i64>,
    /// The upkeep interactive a garden plant's body names ([`BlockCatalog::upkeep`]).
    upkeep: HashMap<BlockId, String>,
    /// (ASCII-lowercased seed path, an outcome's place in its sprout row) to the block that
    /// outcome grows into ([`BlockCatalog::grown`]).
    grown: HashMap<(String, usize), BlockId>,
    /// How many entries come from the palette (the rest are block items beyond it).
    palette_len: usize,
}

impl BlockCatalog {
    /// The catalog of a parsed palette. The id of an entry is its position, as in
    /// [`BlockPalette::get`]. Fails on an empty palette.
    pub fn from_palette(palette: &BlockPalette) -> Result<Self, WorldError> {
        Self::from_keys(palette.entries.iter().map(|entry| BlockKey {
            path: entry.path.clone(),
            raw: entry.raw,
        }))
    }

    /// This catalog with the install's placeable items
    /// (`libretrv_content::tables::load_placeable_items`): each names its block
    /// ([`BlockCatalog::item_block`]), and those under [`BLOCK_ITEM_PREFIX`] it lacks join after
    /// the others.
    ///
    /// # Errors
    ///
    /// As [`BlockCatalog::from_keys`], for a path that cannot be persisted.
    pub fn with_items(mut self, items: &PlaceableItems) -> Result<Self, WorldError> {
        for item in &items.items {
            let material = item.material;
            if material.is_anchor() {
                continue;
            }
            let folded = item.path.to_ascii_lowercase();
            let key = BlockKey::with_material(item.path.clone(), material);
            let id = match self.by_path.get(&folded) {
                Some(ids) => self
                    .by_key
                    .get(&(folded.clone(), key.raw))
                    .copied()
                    .or_else(|| ids.first().copied()),
                None if folded.starts_with(BLOCK_ITEM_PREFIX) => Some(self.push(key)?),
                None => None,
            };
            if let Some(id) = id {
                self.by_item.insert(folded, id);
            }
        }
        Ok(self)
    }

    /// This catalog with the seeds of `plants` as block items of [`SPROUT_KIND`], then the blocks
    /// their sprouts grow into, found by key and outcome, never by path ([`BlockCatalog::grown`],
    /// [`BlockCatalog::upkeep`]).
    ///
    /// # Errors
    ///
    /// As [`BlockCatalog::from_keys`], for a path that cannot be persisted.
    pub fn with_plants(
        mut self,
        plants: &Plants,
        items: &PlaceableItems,
    ) -> Result<Self, WorldError> {
        for seed in (plants.items.iter()).filter(|item| item.kind == SPROUT_KIND) {
            let material = PlacementMaterial {
                block_type: seed.kind,
                flags: 0,
                value: seed.value,
            };
            let key = BlockKey::with_material(seed.path.clone(), material);
            let id = self.push_entry(key, false)?;
            self.by_item.insert(seed.path.to_ascii_lowercase(), id);
            self.set_body(id, Arc::from(seed.body.as_slice()));
        }
        for sprout in &plants.sprouts {
            let seed = sprout.seed.to_ascii_lowercase();
            for (at, outcome) in sprout.outcomes.iter().enumerate() {
                let Some((key, body)) = garden::grown_block(sprout, outcome, plants, items) else {
                    continue;
                };
                let kind = key.material().map(|material| material.block_type);
                let tended = kind == Some(garden::GARDEN_PLANT_KIND);
                let upkeep = tended.then(|| garden::interactive(&body)).flatten();
                let id = self.push_grown(key, body)?;
                self.grown.insert((seed.clone(), at), id);
                self.upkeep.extend(upkeep.map(|upkeep| (id, upkeep)));
            }
        }
        Ok(self)
    }

    /// This catalog with the placeable items `bodied` (path and body) as block items whose cell
    /// carries that block-entity body ([`BlockCatalog::body`]): the fishing pools (kind 179), whose
    /// 0x64 material's field 2 is their cell's body as a seed's is (INFERRED, the official pool
    /// cells carry one; crate::fishing). Each places its 0x64 material ([`PlaceableItems`]); an
    /// item `items` lacks is left out.
    ///
    /// # Errors
    ///
    /// As [`BlockCatalog::from_keys`], for a path that cannot be persisted.
    pub fn with_bodies<'a>(
        mut self,
        bodied: impl IntoIterator<Item = (&'a str, &'a [u8])>,
        items: &PlaceableItems,
    ) -> Result<Self, WorldError> {
        for (path, body) in bodied {
            let Some(item) = items.get(path) else {
                continue;
            };
            let key = BlockKey::with_material(item.path.clone(), item.material);
            let folded = (item.path.to_ascii_lowercase(), key.raw);
            let id = match self.by_key.get(&folded) {
                Some(&id) => id,
                None => self.push_entry(key, false)?,
            };
            self.by_item.insert(folded.0, id);
            self.set_body(id, Arc::from(body));
        }
        Ok(self)
    }

    /// The block the outcome at `at` of `seed`'s sprout row grows into
    /// ([`BlockCatalog::with_plants`]); `None` for one trvd does not grow.
    pub fn grown(&self, seed: &str, at: usize) -> Option<BlockId> {
        self.grown.get(&(seed.to_ascii_lowercase(), at)).copied()
    }

    /// The block-entity body the cell of the block `id` carries, as its item places it.
    pub fn body(&self, id: BlockId) -> Option<&Arc<[u8]>> {
        self.bodies.get(&id)
    }

    /// Whether a block of `kind`'s cell may carry a block-entity body ([`BlockCatalog::body`]), so
    /// a column's cells need a look for one only where this holds.
    pub fn bodied(&self, kind: u16) -> bool {
        self.bodied.contains(&i64::from(kind))
    }

    /// Gives the block `id` its cell's body `body`.
    fn set_body(&mut self, id: BlockId, body: Arc<[u8]>) {
        let kind = self.material(id).map(|material| material.block_type);
        self.bodied.extend(kind);
        self.bodies.insert(id, body);
    }

    /// The upkeep interactive the body of the garden plant `id` names (its s0 f0), worked out once
    /// ([`BlockCatalog::with_plants`]).
    pub fn upkeep(&self, id: BlockId) -> Option<&str> {
        self.upkeep.get(&id).map(String::as_str)
    }

    /// Appends `key` as the next entry.
    fn push(&mut self, key: BlockKey) -> Result<BlockId, WorldError> {
        self.push_entry(key, true)
    }

    /// Appends `key` as the next entry, one [`BlockCatalog::nearest`] may pick when `shaded`.
    fn push_entry(&mut self, key: BlockKey, shaded: bool) -> Result<BlockId, WorldError> {
        let id = self.next_id(&key)?;
        let folded = key.path.to_ascii_lowercase();
        self.by_key.entry((folded.clone(), key.raw)).or_insert(id);
        self.by_path.entry(folded).or_default().push(id);
        if let Some(material) = key.material().filter(|_| shaded) {
            self.by_type
                .entry(material.block_type)
                .or_default()
                .push(Shade {
                    id,
                    flags: material.flags,
                    rgb: rgb_of(material.value),
                });
        }
        self.entries.push(BlockEntry { id, key });
        Ok(id)
    }

    /// Appends `key`, a block a sprout grows into whose cell carries `body`, as the next entry
    /// found by its key alone ([`BlockCatalog::with_plants`]), unless the catalog has that key.
    fn push_grown(&mut self, key: BlockKey, body: Arc<[u8]>) -> Result<BlockId, WorldError> {
        let folded = (key.path.to_ascii_lowercase(), key.raw);
        if let Some(&id) = self.by_key.get(&folded) {
            return Ok(id);
        }
        let id = self.next_id(&key)?;
        self.by_key.insert(folded, id);
        self.entries.push(BlockEntry { id, key });
        self.set_body(id, body);
        Ok(id)
    }

    /// The id the entry `key` gets appended: refused for an empty or over-long path, or past
    /// `u32::MAX` entries.
    fn next_id(&self, key: &BlockKey) -> Result<BlockId, WorldError> {
        let position = self.entries.len();
        if key.path.is_empty() || key.path.len() as u64 > voxels::MAX_PATH_LEN {
            return Err(WorldError::InvalidContent(format!(
                "block entry {position} has an empty or over-long path"
            )));
        }
        let id = u32::try_from(position).map_err(|_| {
            WorldError::InvalidContent("the block catalog has too many entries".into())
        })?;
        Ok(BlockId(id))
    }

    /// A catalog from keys in palette order, for fixtures and tools. Fails when there are none,
    /// when a path is empty or longer than [`voxels::MAX_PATH_LEN`] bytes (so every block can be
    /// persisted), or with more than `u32::MAX` keys.
    pub fn from_keys(keys: impl IntoIterator<Item = BlockKey>) -> Result<Self, WorldError> {
        let mut catalog = Self::default();
        for key in keys {
            catalog.push(key)?;
        }
        if catalog.entries.is_empty() {
            return Err(WorldError::InvalidContent(
                "the block palette is empty".into(),
            ));
        }
        catalog.palette_len = catalog.entries.len();
        Ok(catalog)
    }

    /// Number of entries: the palette's, and the block items' beyond it.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Number of entries that come from the palette; their ids are the palette's indices.
    pub fn palette_len(&self) -> usize {
        self.palette_len
    }

    /// The block the held item at `path` places (a prefab path relative to `prefabs/`, as
    /// `BeginOrQueueInteraction` names it, ASCII case ignored): the one
    /// [`BlockCatalog::with_items`] recorded, else the only entry with that path. `None` for an
    /// item that places no block.
    pub fn item_block(&self, path: &str) -> Option<BlockId> {
        let folded = path.to_ascii_lowercase();
        self.by_item.get(&folded).copied().or_else(|| {
            match self.by_path.get(&folded).map(Vec::as_slice) {
                Some(&[only]) => Some(only),
                _ => None,
            }
        })
    }

    /// The voxel material of the block `id`, when its key stores one ([`BlockKey::material`]).
    pub fn material(&self, id: BlockId) -> Option<PlacementMaterial> {
        self.get(id)?.key.material()
    }

    /// The block that best stands for `material`, a blueprint voxel's ([`voxel_material`]); the
    /// one place of this rule (module docs for the families):
    ///
    /// 1. The entries of the material's own block type, so the map cell keeps its kind: those with
    ///    its flags, else those with flags 0, else all of them. INFERRED: a cell's kind is the
    ///    block type (docs/research/s9-map-columns.md section 12.2), and the flags are the `w`
    ///    byte (metal specular, glass opacity), which the cell does not carry.
    /// 2. Without entries of that type, the same steps over its family's type ([`stand_in`]):
    ///    glass for tiled glass, glow for glowing glass, the colour blocks for solid and every
    ///    other type, the metal blocks for those with flags [`METAL_FLAGS`]. Ours.
    /// 3. Among those, the nearest colour by [`colour_distance`], the lowest id on a tie. For
    ///    types whose values are variant numbers (terrain, textured) the voxel's dark placeholder
    ///    colour then picks the variant with the nearest number (INFERRED: P4's rule that the game
    ///    tints such voxels, docs/research/p4-content-formats.md section 5).
    ///
    /// `None` when neither the type nor its family has an entry with a material.
    pub fn nearest(&self, material: PlacementMaterial) -> Option<NearestBlock> {
        let rgb = rgb_of(material.value);
        if let Some(found) = self.nearest_of_type(material.block_type, material.flags, rgb) {
            return Some(found);
        }
        let (block_type, flags) = stand_in(material.block_type, material.flags);
        self.nearest_of_type(block_type, flags, rgb)
            .map(|found| NearestBlock {
                same_type: false,
                ..found
            })
    }

    /// Step 1 and 3 of [`BlockCatalog::nearest`] for one block type.
    fn nearest_of_type(&self, block_type: i64, flags: i64, rgb: [u8; 3]) -> Option<NearestBlock> {
        let shades = self.by_type.get(&block_type)?;
        [Some(flags), Some(0), None].into_iter().find_map(|wanted| {
            shades
                .iter()
                .filter(|shade| wanted.is_none_or(|flags| shade.flags == flags))
                .map(|shade| (colour_distance(rgb, shade.rgb), shade.id))
                .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
                .map(|(distance, id)| NearestBlock {
                    id,
                    distance,
                    same_type: true,
                })
        })
    }

    /// The palette entry whose material is `block_type`, `flags` and `value` (its low 24 bits),
    /// exactly: the client's mapping table, which holds the palette and none of the block items
    /// beyond it (FACT, `FUN_1405AF770`; `crate::drops::block_item` tries its keys).
    #[must_use]
    pub fn palette_block(&self, block_type: i64, flags: i64, value: i64) -> Option<BlockId> {
        self.by_type
            .get(&block_type)?
            .iter()
            .find(|shade| {
                (shade.id.0 as usize) < self.palette_len
                    && shade.flags == flags
                    && shade.rgb == rgb_of(value)
            })
            .map(|shade| shade.id)
    }

    /// Whether the catalog is empty (never true for a catalog built by this module).
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The entry with this id.
    pub fn get(&self, id: BlockId) -> Option<&BlockEntry> {
        self.entries.get(usize::try_from(id.0).ok()?)
    }

    /// Whether the id names a palette entry.
    pub fn contains(&self, id: BlockId) -> bool {
        self.get(id).is_some()
    }

    /// Whether the block is air or a palette entry.
    pub fn is_known(&self, block: Block) -> bool {
        block.id().is_none_or(|id| self.contains(id))
    }

    /// Every entry in palette order.
    pub fn iter(&self) -> impl Iterator<Item = &BlockEntry> {
        self.entries.iter()
    }

    /// The current id of a persisted key: the entry with the same path (ASCII case ignored) and
    /// fields, else the only entry with that path. `None` when the key matches no entry or
    /// several entries share the path but none has the same fields.
    pub fn find(&self, key: &BlockKey) -> Option<BlockId> {
        let folded = key.path.to_ascii_lowercase();
        if let Some(&id) = self.by_key.get(&(folded.clone(), key.raw)) {
            return Some(id);
        }
        match self.by_path.get(&folded).map(Vec::as_slice) {
            Some(&[only]) => Some(only),
            _ => None,
        }
    }

    /// Ids of the entries whose path is `path` (ASCII case ignored), in palette order.
    pub fn ids_of_path(&self, path: &str) -> &[BlockId] {
        self.by_path
            .get(&path.to_ascii_lowercase())
            .map_or(&[], Vec::as_slice)
    }

    /// The first entry whose path starts with `prefix` (ASCII case ignored).
    pub(crate) fn first_with_prefix(&self, prefix: &str) -> Option<BlockId> {
        let prefix = prefix.to_ascii_lowercase();
        self.entries
            .iter()
            .find(|entry| entry.key.path.to_ascii_lowercase().starts_with(&prefix))
            .map(|entry| entry.id)
    }

    /// The first entry matching one of `prefixes`, tried in order, else the first entry.
    pub(crate) fn pick(&self, prefixes: &[&str]) -> Option<BlockId> {
        prefixes
            .iter()
            .find_map(|prefix| self.first_with_prefix(prefix))
            .or_else(|| self.entries.first().map(|entry| entry.id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use libretrv_content::tables::{PaletteEntry, PlaceableItem};

    fn entry(index: u32, path: &str, raw: [Option<u64>; 3]) -> PaletteEntry {
        PaletteEntry {
            index,
            path: path.into(),
            block_type: None,
            flags: None,
            value: None,
            raw,
        }
    }

    fn palette() -> BlockPalette {
        BlockPalette {
            entries: vec![
                entry(
                    0,
                    "placeable/block/color/blue_01",
                    [Some(48), Some(0), Some(1)],
                ),
                entry(
                    1,
                    "placeable/block/music/note",
                    [Some(10), Some(2), Some(0)],
                ),
                entry(
                    2,
                    "placeable/block/music/note",
                    [Some(10), Some(4), Some(0)],
                ),
                entry(
                    3,
                    "placeable/block/textured/stone_01",
                    [Some(20), Some(0), Some(7)],
                ),
            ],
        }
    }

    #[test]
    fn ids_are_palette_positions() {
        let catalog = BlockCatalog::from_palette(&palette()).unwrap();
        assert_eq!(catalog.len(), 4);
        assert_eq!(
            catalog.get(BlockId(3)).map(|e| e.key.path.as_str()),
            Some("placeable/block/textured/stone_01")
        );
        assert!(catalog.get(BlockId(4)).is_none());
        assert!(catalog.get(BlockId(u32::MAX)).is_none());
        assert!(catalog.is_known(Block::Air));
        assert!(catalog.is_known(Block::Palette(BlockId(0))));
        assert!(!catalog.is_known(Block::Palette(BlockId(4))));
    }

    #[test]
    fn find_prefers_exact_keys_and_falls_back_to_a_unique_path() {
        let catalog = BlockCatalog::from_palette(&palette()).unwrap();
        let note = |flags| BlockKey {
            path: "Placeable/Block/Music/Note".into(),
            raw: [Some(10), Some(flags), Some(0)],
        };
        assert_eq!(catalog.find(&note(4)), Some(BlockId(2)));
        assert_eq!(catalog.find(&note(2)), Some(BlockId(1)));
        // Same path twice, fields changed: ambiguous.
        assert_eq!(catalog.find(&note(9)), None);
        // A unique path survives a change of its fields.
        let moved = BlockKey {
            path: "placeable/block/textured/stone_01".into(),
            raw: [Some(99), None, None],
        };
        assert_eq!(catalog.find(&moved), Some(BlockId(3)));
        assert_eq!(catalog.find(&BlockKey::path("placeable/block/gone")), None);
        assert_eq!(
            catalog.ids_of_path("placeable/block/music/NOTE"),
            &[BlockId(1), BlockId(2)]
        );
    }

    #[test]
    fn prefix_lookup_and_pick() {
        let catalog = BlockCatalog::from_palette(&palette()).unwrap();
        assert_eq!(
            catalog.first_with_prefix("placeable/block/textured/"),
            Some(BlockId(3))
        );
        assert_eq!(catalog.first_with_prefix("placeable/sign/"), None);
        assert_eq!(
            catalog.pick(&["placeable/sign/", "placeable/block/music/"]),
            Some(BlockId(1))
        );
        assert_eq!(catalog.pick(&["nothing/"]), Some(BlockId(0)));
    }

    fn item(path: &str, block_type: i64, flags: i64, value: i64) -> PlaceableItem {
        PlaceableItem {
            path: path.into(),
            material: PlacementMaterial {
                block_type,
                flags,
                value,
            },
            places: None,
        }
    }

    #[test]
    fn items_name_their_blocks_and_add_the_ones_beyond_the_palette() {
        let items = PlaceableItems {
            items: vec![
                // At a palette path: the palette's entry.
                item("placeable/block/color/blue_01", 24, 0, 0),
                // At a path the palette has twice: the entry with its material.
                item("placeable/block/music/note", 10, 2, 0),
                // Beyond the palette: new entries, in order.
                item("placeable/block/primal/red_01", 24, 0, 0x7F_1010),
                item("placeable/block/natural/dirt", 1, 0, 1),
                // An object, and a placeable outside the block items: no block.
                item("placeable/block/banner/flag", 5, 0, 0),
                item("placeable/plant/bush", 11, 0, 0),
            ],
        };
        let catalog = BlockCatalog::from_palette(&palette())
            .unwrap()
            .with_items(&items)
            .unwrap();
        assert_eq!((catalog.palette_len(), catalog.len()), (4, 6));
        assert_eq!(
            catalog.item_block("placeable/block/color/blue_01"),
            Some(BlockId(0))
        );
        assert_eq!(
            catalog.item_block("Placeable/Block/Music/Note"),
            Some(BlockId(1))
        );
        assert_eq!(
            catalog.item_block("placeable/block/primal/red_01"),
            Some(BlockId(4))
        );
        assert_eq!(
            catalog.item_block("placeable/block/natural/dirt"),
            Some(BlockId(5))
        );
        assert_eq!(catalog.item_block("placeable/block/banner/flag"), None);
        assert_eq!(catalog.item_block("placeable/plant/bush"), None);
        assert_eq!(catalog.item_block("ability_delete_block"), None);
        // A palette path without an item still places its only entry.
        assert_eq!(
            catalog.item_block("placeable/block/textured/stone_01"),
            Some(BlockId(3))
        );
        // The new entries carry their material, and their keys find them again.
        let red = catalog.material(BlockId(4)).unwrap();
        assert_eq!((red.block_type, red.flags, red.value), (24, 0, 0x7F_1010));
        let key = catalog.get(BlockId(4)).unwrap().key.clone();
        assert_eq!(catalog.find(&key), Some(BlockId(4)));
        assert_eq!(
            catalog.material(BlockId(0)).map(|m| m.block_type),
            Some(24),
            "palette entries carry their stored fields"
        );
        assert_eq!(
            BlockCatalog::from_keys([BlockKey::path("placeable/block/x")])
                .unwrap()
                .material(BlockId(0)),
            None
        );
    }

    fn shades() -> BlockCatalog {
        let key = |path: &str, block_type, flags, value| {
            BlockKey::with_material(
                path,
                PlacementMaterial {
                    block_type,
                    flags,
                    value,
                },
            )
        };
        BlockCatalog::from_keys([
            key("placeable/block/color/red", 24, 0, 0xFF_00_00),
            key("placeable/block/color/blue", 24, 0, 0x00_00_FF),
            key("placeable/block/metal/grey", 24, 1, 0x80_80_80),
            key("placeable/block/glass/blue", 18, 3, 0x2D_3B_92),
            key("placeable/block/glow/green", 55, 0, 0x00_FF_00),
            key("placeable/block/natural/dirt_a", 1, 0, 1),
            key("placeable/block/natural/dirt_b", 1, 0, 0x13),
            key("placeable/block/textured/bars", 10, 0, 0x39),
            // A path without a material takes no part.
            BlockKey::path("placeable/block/color/nothing"),
        ])
        .unwrap()
    }

    fn voxel(block_type: u16, [r, g, b]: [u8; 3], flags: u8) -> PlacementMaterial {
        voxel_material(&Voxel {
            pos: [0, 0, 0],
            block_type,
            colour: libretrv_content::blueprint::Colour { r, g, b },
            flags,
        })
    }

    fn pick(catalog: &BlockCatalog, material: PlacementMaterial) -> (u32, bool) {
        let found = catalog.nearest(material).expect("a block");
        (found.id.0, found.same_type)
    }

    #[test]
    fn a_voxel_is_a_material_with_its_colour_as_rrggbb() {
        let material = voxel(21, [0x12, 0x34, 0x56], 7);
        assert_eq!(
            material,
            PlacementMaterial {
                block_type: 21,
                flags: 7,
                value: 0x12_34_56
            }
        );
        assert_eq!(rgb_of(0x12_34_56), [0x12, 0x34, 0x56]);
        assert_eq!(rgb_of(-1), [0xFF; 3]);
    }

    #[test]
    fn colour_distance_is_the_redmean() {
        assert_eq!(colour_distance([10, 20, 30], [10, 20, 30]), 0.0);
        let (a, b) = ([200, 10, 40], [30, 90, 250]);
        assert_eq!(colour_distance(a, b), colour_distance(b, a));
        let full = colour_distance([0, 0, 0], [255, 255, 255]);
        assert!((764.0..=766.0).contains(&full), "{full}");
        // Green weighs most: the same step in green is farther than in red or blue.
        let green = colour_distance([0, 0, 0], [0, 50, 0]);
        assert!(green > colour_distance([0, 0, 0], [50, 0, 0]));
        assert!(green > colour_distance([0, 0, 0], [0, 0, 50]));
    }

    #[test]
    fn a_material_takes_its_own_type_first_then_its_family() {
        let catalog = shades();
        // Placeable colour: its own type, nearest colour; unknown flags fall back to flags 0.
        assert_eq!(pick(&catalog, voxel(24, [0, 0, 200], 0)), (1, true));
        assert_eq!(pick(&catalog, voxel(24, [250, 10, 10], 7)), (0, true));
        assert_eq!(pick(&catalog, voxel(24, [120, 120, 120], 1)), (2, true));
        // Solid has no entries: the colour blocks, or metal with the metal specular.
        assert_eq!(pick(&catalog, voxel(21, [250, 10, 10], 0)), (0, false));
        assert_eq!(pick(&catalog, voxel(21, [250, 10, 10], 1)), (2, false));
        assert_eq!(pick(&catalog, voxel(28, [0, 0, 255], 1)), (2, false));
        assert_eq!(pick(&catalog, voxel(53, [0, 0, 255], 0)), (1, false));
        // Glass of any opacity is glass; tiled glass stands in as glass, glowing glass as glow.
        assert_eq!(pick(&catalog, voxel(18, [255, 255, 255], 6)), (3, true));
        assert_eq!(pick(&catalog, voxel(54, [255, 255, 255], 2)), (3, false));
        assert_eq!(pick(&catalog, voxel(56, [255, 0, 0], 5)), (4, false));
        assert_eq!(pick(&catalog, voxel(55, [255, 0, 0], 0)), (4, true));
        // Terrain keeps its kind; its dark colour picks the nearest variant number.
        assert_eq!(pick(&catalog, voxel(1, [0, 0, 1], 0)), (5, true));
        assert_eq!(pick(&catalog, voxel(1, [0, 0, 0x12], 0)), (6, true));
        assert_eq!(pick(&catalog, voxel(10, [200, 30, 30], 8)), (7, true));
        let exact = catalog.nearest(voxel(1, [0, 0, 1], 0)).unwrap();
        assert_eq!(exact.distance, 0.0);
        // A tie goes to the lower id.
        let tied = BlockCatalog::from_keys([
            BlockKey::with_material(
                "placeable/block/color/a",
                PlacementMaterial {
                    block_type: 24,
                    flags: 0,
                    value: 0x10_10_10,
                },
            ),
            BlockKey::with_material(
                "placeable/block/color/b",
                PlacementMaterial {
                    block_type: 24,
                    flags: 0,
                    value: 0x10_10_10,
                },
            ),
        ])
        .unwrap();
        assert_eq!(pick(&tied, voxel(21, [0, 0, 0], 0)), (0, false));
        // Without the family's entries there is no block.
        let bare = BlockCatalog::from_keys([BlockKey::path("placeable/block/x")]).unwrap();
        assert_eq!(bare.nearest(voxel(21, [1, 2, 3], 0)), None);
        assert_eq!(stand_in(54, 4), (GLASS_TYPE, 4));
        assert_eq!(stand_in(56, 4), (GLOW_TYPE, 0));
        assert_eq!(stand_in(21, METAL_FLAGS), (COLOUR_TYPE, METAL_FLAGS));
        assert_eq!(stand_in(21, 7), (COLOUR_TYPE, 0));
    }

    #[test]
    fn empty_palettes_and_paths_are_rejected() {
        assert!(matches!(
            BlockCatalog::from_palette(&BlockPalette::default()),
            Err(WorldError::InvalidContent(_))
        ));
        assert!(BlockCatalog::from_keys([BlockKey::path("")]).is_err());
        let long = "p".repeat(voxels::MAX_PATH_LEN as usize + 1);
        assert!(BlockCatalog::from_keys([BlockKey::path(long)]).is_err());
    }
}
