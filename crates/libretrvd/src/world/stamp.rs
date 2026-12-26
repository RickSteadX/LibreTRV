//! Blueprint stamps: an admin's `!stamp` places one of the game's blueprints into the world as
//! blocks, and `!unstamp` takes the last one back ([`crate::chat`]).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use libretrv_content::Install;
use libretrv_content::blueprint::{self, Blueprint};
use libretrv_content::tables::ANCHOR_TYPES;
use libretrv_world::{Block, BlockCatalog, BlockChange, BlockPos, ObjectSpec, voxel_material};

/// Most blocks one stamp places: libretrv-world's [`libretrv_world::MAX_STAMP_CELLS`], 65,536.
pub(crate) const MAX_STAMP_VOXELS: usize = libretrv_world::MAX_STAMP_CELLS;

/// Internal blueprint kinds a stamp leaves out besides the anchors: 38 trigger and 39 deco
/// placeholder (P4's names). Both are presumably markers the game doesn't draw.
pub(crate) const MARKER_KINDS: [u16; 2] = [38, 39];

/// How far in front of the admin's feet a stamp begins, in blocks.
pub(crate) const STAMP_GAP: i32 = 2;

/// Where the install keeps its blueprints.
pub(crate) const BLUEPRINT_PATTERN: &str = "blueprints/**/*.blueprint";

/// The file extension of a blueprint.
const EXTENSION: &str = ".blueprint";

/// A turn about the vertical axis, a multiple of 90 degrees. Yaw 0 is taken to face +z and grow
/// towards +x (as `crate::world::host::object_place`), so a quarter turn takes +z to +x.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuarterTurn {
    R0,
    R90,
    R180,
    R270,
}

impl QuarterTurn {
    /// The turn of `degrees`: 0, 90, 180 or 270.
    pub(crate) fn from_degrees(degrees: u32) -> Option<Self> {
        match degrees {
            0 => Some(Self::R0),
            90 => Some(Self::R90),
            180 => Some(Self::R180),
            270 => Some(Self::R270),
            _ => None,
        }
    }

    pub(crate) fn degrees(self) -> u32 {
        match self {
            Self::R0 => 0,
            Self::R90 => 90,
            Self::R180 => 180,
            Self::R270 => 270,
        }
    }

    /// The quarter turn nearest a yaw in radians; 0 for a yaw that is not finite.
    pub(crate) fn of_yaw(yaw: f32) -> Self {
        if !yaw.is_finite() {
            return Self::R0;
        }
        let quarters = (f64::from(yaw) / std::f64::consts::FRAC_PI_2).round();
        // `rem_euclid` of a finite whole number by 4.0 is 0, 1, 2 or 3.
        match quarters.rem_euclid(4.0) as u8 {
            1 => Self::R90,
            2 => Self::R180,
            3 => Self::R270,
            _ => Self::R0,
        }
    }

    /// The turn as a placed object's quarter turns, each -90 degrees of yaw (`crate::protocol::placed_object_yaw`),
    /// while this turn's quarters are +90 degrees.
    pub(crate) fn object_turns(self) -> u8 {
        match self {
            Self::R0 => 0,
            Self::R90 => 3,
            Self::R180 => 2,
            Self::R270 => 1,
        }
    }

    /// `pos` turned about the vertical axis through the origin.
    pub(crate) fn apply(self, [x, y, z]: [i64; 3]) -> [i64; 3] {
        match self {
            Self::R0 => [x, y, z],
            Self::R90 => [z, y, -x],
            Self::R180 => [-x, y, -z],
            Self::R270 => [-z, y, x],
        }
    }
}

/// The blocks of a stamp ([`plan_stamp`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct StampPlan {
    /// Where each block goes, in the blueprint's voxel order.
    pub(crate) cells: Vec<BlockChange>,
    /// Anchor and marker voxels left out.
    pub(crate) skipped: usize,
    /// Voxels no catalog block stands for, left out.
    pub(crate) unmapped: usize,
    /// Voxels placed as a block of their family rather than of their own type.
    pub(crate) stand_ins: usize,
    /// The blueprint's entity records, its placed objects.
    pub(crate) entities: usize,
    /// The records that name a prefab, as objects of the stamp, in record order.
    pub(crate) objects: Vec<ObjectSpec>,
}

/// Why a blueprint cannot be stamped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlanError {
    /// More blocks than [`MAX_STAMP_VOXELS`].
    TooLarge { voxels: usize },
    /// A block would lie outside the coordinate range.
    OutOfRange,
}

/// Whether a stamp leaves out voxels of `kind`.
pub(crate) fn skips(kind: u16) -> bool {
    ANCHOR_TYPES.contains(&i64::from(kind)) || MARKER_KINDS.contains(&kind)
}

/// The blocks that stamp `blueprint` with its model origin at `origin`, turned by `rotation`.
pub(crate) fn plan_stamp(
    blueprint: &Blueprint,
    origin: [i32; 3],
    rotation: QuarterTurn,
    catalog: &BlockCatalog,
) -> Result<StampPlan, PlanError> {
    let placed = blueprint
        .voxels
        .iter()
        .filter(|voxel| !skips(voxel.block_type))
        .count();
    if placed > MAX_STAMP_VOXELS {
        return Err(PlanError::TooLarge { voxels: placed });
    }
    let mut plan = StampPlan {
        cells: Vec::with_capacity(placed),
        skipped: blueprint.voxels.len() - placed,
        entities: blueprint.entities.len(),
        ..StampPlan::default()
    };
    // A blueprint repeats few materials many times.
    let mut memo = BTreeMap::new();
    for voxel in &blueprint.voxels {
        if skips(voxel.block_type) {
            continue;
        }
        let material = voxel_material(voxel);
        let key = (material.block_type, material.flags, material.value);
        let Some(nearest) = *memo.entry(key).or_insert_with(|| catalog.nearest(material)) else {
            plan.unmapped += 1;
            continue;
        };
        if !nearest.same_type {
            plan.stand_ins += 1;
        }
        let [x, y, z] = rotation.apply(voxel.pos.map(i64::from));
        let pos = BlockPos::from_i64(
            i64::from(origin[0]) + x,
            i64::from(origin[1]) + y,
            i64::from(origin[2]) + z,
        )
        .ok_or(PlanError::OutOfRange)?;
        plan.cells.push(BlockChange {
            pos,
            block: Block::Palette(nearest.id),
        });
    }
    // The anchors' `w` bytes, for the objects' turns.
    let anchors: HashMap<[i32; 3], u8> = blueprint
        .voxels
        .iter()
        .filter(|voxel| ANCHOR_TYPES.contains(&i64::from(voxel.block_type)))
        .map(|voxel| (voxel.pos, voxel.flags))
        .collect();
    for entity in &blueprint.entities {
        let Some(path) = entity.prefab_path() else {
            continue;
        };
        let [x, y, z] = rotation.apply(entity.pos.map(i64::from));
        let cell = BlockPos::from_i64(
            i64::from(origin[0]) + x,
            i64::from(origin[1]) + y,
            i64::from(origin[2]) + z,
        )
        .ok_or(PlanError::OutOfRange)?;
        let w = anchors.get(&entity.pos).copied().unwrap_or(0);
        let own = (w >> 3) & 3;
        plan.objects.push(ObjectSpec {
            path: path.to_owned(),
            cell,
            rotation: (blueprint::anchor_object_turns(own) + rotation.object_turns()) % 4,
            tilt: w & 7,
        });
    }
    Ok(plan)
}

/// The box `blueprint`'s voxels fill once turned by `rotation`, relative to its model origin
/// (minimum and maximum, inclusive); `None` without voxels.
pub(crate) fn turned_extent(
    blueprint: &Blueprint,
    rotation: QuarterTurn,
) -> Option<([i64; 3], [i64; 3])> {
    let mut extent: Option<([i64; 3], [i64; 3])> = None;
    for voxel in &blueprint.voxels {
        let pos = rotation.apply(voxel.pos.map(i64::from));
        let (min, max) = extent.get_or_insert((pos, pos));
        for axis in 0..3 {
            min[axis] = min[axis].min(pos[axis]);
            max[axis] = max[axis].max(pos[axis]);
        }
    }
    extent
}

/// The model origin that puts a blueprint whose turned voxels fill `extent` in front of the feet
/// at `feet`, facing `facing`: its origin's height at the feet, its near side
/// [`STAMP_GAP`] blocks ahead, centred across. `None` outside the `i32` range.
pub(crate) fn front_origin(
    feet: [i32; 3],
    facing: QuarterTurn,
    (min, max): ([i64; 3], [i64; 3]),
) -> Option<[i32; 3]> {
    let [fx, fy, fz] = feet.map(i64::from);
    let gap = i64::from(STAMP_GAP);
    let centre = |axis: usize| (min[axis] + max[axis]).div_euclid(2);
    let (x, z) = match facing {
        QuarterTurn::R0 => (fx - centre(0), fz + gap - min[2]),
        QuarterTurn::R90 => (fx + gap - min[0], fz - centre(2)),
        QuarterTurn::R180 => (fx - centre(0), fz - gap - max[2]),
        QuarterTurn::R270 => (fx - gap - max[0], fz - centre(2)),
    };
    Some([
        i32::try_from(x).ok()?,
        i32::try_from(fy).ok()?,
        i32::try_from(z).ok()?,
    ])
}

/// Blueprint names (file stems, case ignored) to their paths, in path order.
#[derive(Debug, Clone, Default)]
pub(crate) struct BlueprintIndex {
    /// Folded stem to the stem as first spelt and every path with it, in path order.
    by_stem: BTreeMap<String, (String, Vec<String>)>,
}

impl BlueprintIndex {
    /// The index of `paths` (install paths ending in `.blueprint`; others are passed over).
    pub(crate) fn from_paths<'a>(paths: impl IntoIterator<Item = &'a str>) -> Self {
        let mut index = Self::default();
        for path in paths {
            let name = path.rsplit('/').next().unwrap_or(path);
            let Some(stem) = strip_extension(name) else {
                continue;
            };
            index
                .by_stem
                .entry(stem.to_ascii_lowercase())
                .or_insert_with(|| (stem.to_owned(), Vec::new()))
                .1
                .push(path.to_owned());
        }
        index
    }

    /// The path of the blueprint `name`, case ignored: its file stem, or the stem behind its
    /// folders as a club fixture's (`fixtures/fixture_armor_01`). Of several with that stem it is
    /// the first in path order that lies in those folders.
    pub(crate) fn find(&self, name: &str) -> Option<&str> {
        let folded = name.to_ascii_lowercase();
        let stem = folded.rsplit('/').next().unwrap_or(&folded);
        let (_, paths) = self.by_stem.get(stem)?;
        let lies_there = |path: &&String| {
            let path = path.to_ascii_lowercase();
            let path = path.strip_suffix(EXTENSION).unwrap_or(&path);
            let before = path.strip_suffix(folded.as_str());
            before.is_some_and(|before| before.is_empty() || before.ends_with('/'))
        };
        paths.iter().find(lies_there).map(String::as_str)
    }

    /// At most `max` names that start with `prefix` (case ignored), in order, and how many do.
    pub(crate) fn names(&self, prefix: &str, max: usize) -> (Vec<String>, usize) {
        let prefix = prefix.to_ascii_lowercase();
        let matching = self
            .by_stem
            .range(prefix.clone()..)
            .take_while(|(folded, _)| folded.starts_with(&prefix));
        let mut names = Vec::new();
        let mut total = 0;
        for (_, (stem, _)) in matching {
            if names.len() < max {
                names.push(stem.clone());
            }
            total += 1;
        }
        (names, total)
    }

    pub(crate) fn len(&self) -> usize {
        self.by_stem.len()
    }
}

/// `name` without its `.blueprint` extension (case ignored), unless that leaves nothing.
fn strip_extension(name: &str) -> Option<&str> {
    let split = name.len().checked_sub(EXTENSION.len())?;
    let (stem, extension) = (name.get(..split)?, name.get(split..)?);
    (extension.eq_ignore_ascii_case(EXTENSION) && !stem.is_empty()).then_some(stem)
}

/// Why a blueprint could not be had.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BlueprintError {
    /// No blueprint has that name.
    NotFound,
    /// The install could not be opened or read (the message, for trvd's log).
    Unavailable(String),
    /// The blueprint does not decode (the message, for trvd's log).
    Undecodable(String),
}

/// The install, opened, and the index of its blueprints.
struct Opened {
    install: Install,
    index: BlueprintIndex,
}

enum Source {
    /// Read from the install at `root`, opened and indexed for each use and dropped after it
    /// ([`Blueprints::hold`] keeps it for several).
    Install {
        root: PathBuf,
        opened: Mutex<Weak<Opened>>,
    },
    /// A fixed set, found as the install's are: the blueprints by the path the index gives.
    Fixed {
        index: BlueprintIndex,
        set: BTreeMap<String, Arc<Blueprint>>,
    },
}

/// Where `!stamp` finds blueprints: the install's, or a fixed set for tests.
pub struct Blueprints {
    source: Source,
}

/// A blueprint read for a framework (`crate::world::build`'s frameworks): the same blueprint
/// compares equal to itself alone.
#[derive(Debug, Clone)]
pub(crate) struct Loaded(pub(crate) Arc<Blueprint>);

impl PartialEq for Loaded {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Loaded {}

/// The stamp turn of a framework placed with `SetPlacement`'s `rotation`, as the client draws its
/// preview: +90 degrees a quarter (`FUN_140133910` with the turns of `FUN_1409187a0`).
pub(crate) fn framework_turn(rotation: i64) -> QuarterTurn {
    match super::build::quarter_turns(rotation) {
        1 => QuarterTurn::R90,
        2 => QuarterTurn::R180,
        3 => QuarterTurn::R270,
        _ => QuarterTurn::R0,
    }
}

/// The blueprint `name` of `blueprints`, read off the async runtime for a framework; `None` when
/// there are none or it doesn't read (logged).
pub(crate) async fn load_framework(
    blueprints: Option<Arc<Blueprints>>,
    name: String,
) -> Option<Loaded> {
    let blueprints = blueprints?;
    let read = tokio::task::spawn_blocking(move || match blueprints.load(&name) {
        Ok(blueprint) => Some(Loaded(blueprint)),
        Err(error) => {
            tracing::warn!(?error, name, "a framework's blueprint does not read");
            None
        }
    });
    read.await.ok().flatten()
}

/// The install of a [`Blueprints`], kept open while this lives ([`Blueprints::hold`]).
pub(crate) struct Held {
    _opened: Option<Arc<Opened>>,
}

impl std::fmt::Debug for Blueprints {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.source {
            Source::Install { root, opened } => f
                .debug_struct("Blueprints")
                .field("install", root)
                .field("open", &Self::open_now(opened))
                .finish(),
            Source::Fixed { set, .. } => f
                .debug_struct("Blueprints")
                .field("fixed", &set.len())
                .finish(),
        }
    }
}

impl Blueprints {
    /// The blueprints of the install at `root` (read-only), opened and indexed at each use, so
    /// that its index is not kept between an admin's commands.
    #[must_use]
    pub fn from_install(root: impl AsRef<Path>) -> Self {
        Self {
            source: Source::Install {
                root: root.as_ref().to_owned(),
                opened: Mutex::new(Weak::new()),
            },
        }
    }

    /// A fixed set of decoded blueprints by name (for tests); a name given twice keeps the
    /// first.
    #[must_use]
    pub fn from_blueprints(
        blueprints: impl IntoIterator<Item = (impl Into<String>, Blueprint)>,
    ) -> Self {
        let mut set = BTreeMap::new();
        let mut paths = Vec::new();
        for (name, blueprint) in blueprints {
            let path = format!("blueprints/{}{EXTENSION}", name.into());
            paths.push(path.clone());
            set.entry(path).or_insert_with(|| Arc::new(blueprint));
        }
        let index = BlueprintIndex::from_paths(paths.iter().map(String::as_str));
        Self {
            source: Source::Fixed { index, set },
        }
    }

    /// Keeps the install open, for several uses in a row (a stamp's blueprint, then its
    /// prefabs), until the result is dropped. Blocking: it may open the install.
    pub(crate) fn hold(&self) -> Result<Held, BlueprintError> {
        let opened = match &self.source {
            Source::Fixed { .. } => None,
            Source::Install { root, opened } => Some(Self::opened(root, opened)?),
        };
        Ok(Held { _opened: opened })
    }

    /// The install open now, else opened and indexed: kept only while a use holds it.
    fn opened(root: &Path, opened: &Mutex<Weak<Opened>>) -> Result<Arc<Opened>, BlueprintError> {
        let mut weak = opened.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(open) = weak.upgrade() {
            return Ok(open);
        }
        let unavailable =
            |error: libretrv_content::Error| BlueprintError::Unavailable(error.to_string());
        let install = Install::open(root).map_err(unavailable)?;
        let paths = install.entries(BLUEPRINT_PATTERN).map_err(unavailable)?;
        let index = BlueprintIndex::from_paths(paths.map(libretrv_content::Entry::path));
        tracing::debug!(
            blueprints = index.len(),
            "blueprint index built from the install"
        );
        let open = Arc::new(Opened { install, index });
        *weak = Arc::downgrade(&open);
        Ok(open)
    }

    /// Whether a use holds the install open now.
    fn open_now(opened: &Mutex<Weak<Opened>>) -> bool {
        opened
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .strong_count()
            > 0
    }

    /// The blueprint `name` (its file stem, case ignored), decoded. Blocking: it opens the
    /// install unless a [`Blueprints::hold`] keeps it, and reads an archive.
    pub(crate) fn load(&self, name: &str) -> Result<Arc<Blueprint>, BlueprintError> {
        match &self.source {
            Source::Fixed { index, set } => (index.find(name))
                .and_then(|path| set.get(path))
                .map(Arc::clone)
                .ok_or(BlueprintError::NotFound),
            Source::Install { root, opened } => {
                let opened = Self::opened(root, opened)?;
                let path = opened.index.find(name).ok_or(BlueprintError::NotFound)?;
                let bytes = opened
                    .install
                    .read(path)
                    .map_err(|error| BlueprintError::Unavailable(error.to_string()))?;
                blueprint::decode(&bytes)
                    .map(Arc::new)
                    .map_err(|error| BlueprintError::Undecodable(error.to_string()))
            }
        }
    }

    /// Whether the prefab `path` (relative to `prefabs/`, no extension) is in the install, so that
    /// a stamp's object can be spawned from it: always for a fixed set, and when the install
    /// does not open. Blocking, like [`Blueprints::load`].
    pub(crate) fn has_prefab(&self, path: &str) -> bool {
        match &self.source {
            Source::Fixed { .. } => true,
            Source::Install { root, opened } => Self::opened(root, opened).map_or(true, |opened| {
                opened
                    .install
                    .entry(&format!("prefabs/{path}.binfab"))
                    .is_some()
            }),
        }
    }

    /// At most `max` names starting with `prefix` (case ignored), in order, and how many do.
    /// Blocking, like [`Blueprints::load`].
    pub(crate) fn names(
        &self,
        prefix: &str,
        max: usize,
    ) -> Result<(Vec<String>, usize), BlueprintError> {
        match &self.source {
            Source::Fixed { index, .. } => Ok(index.names(prefix, max)),
            Source::Install { root, opened } => {
                Ok(Self::opened(root, opened)?.index.names(prefix, max))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use libretrv_content::blueprint::{BlueprintEntity, Colour, Voxel};
    use libretrv_content::tables::PlacementMaterial;
    use libretrv_world::{BlockId, BlockKey};

    use super::*;

    fn voxel(pos: [i32; 3], block_type: u16, [r, g, b]: [u8; 3], flags: u8) -> Voxel {
        Voxel {
            pos,
            block_type,
            colour: Colour { r, g, b },
            flags,
        }
    }

    fn blueprint(voxels: Vec<Voxel>, entities: usize) -> Blueprint {
        Blueprint {
            version: 5,
            origin: Some([0, 0, 0]),
            bounds: None,
            voxels,
            entities: (0..entities)
                .map(|_| BlueprintEntity {
                    pos: [0, 0, 0],
                    data: vec![0x1E],
                })
                .collect(),
        }
    }

    /// Red and blue colour blocks, a grey metal, a glass.
    fn catalog() -> BlockCatalog {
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
            key("placeable/block/glass/clear", 18, 3, 0xE0_E0_E0),
        ])
        .unwrap()
    }

    const RED: Block = Block::Palette(BlockId(0));
    const BLUE: Block = Block::Palette(BlockId(1));
    const GREY: Block = Block::Palette(BlockId(2));
    const GLASS: Block = Block::Palette(BlockId(3));

    fn at(cells: &[BlockChange]) -> Vec<([i32; 3], Block)> {
        cells
            .iter()
            .map(|cell| (cell.pos.to_array(), cell.block))
            .collect()
    }

    #[test]
    fn voxels_map_to_nearest_blocks() {
        let shape = blueprint(
            vec![
                voxel([0, 0, 0], 21, [250, 0, 0], 0),
                voxel([1, 0, 0], 21, [0, 0, 240], 0),
                voxel([2, 0, 0], 21, [120, 120, 130], 1),
                voxel([0, 1, 0], 18, [255, 255, 255], 6),
                voxel([0, 2, 0], 24, [0, 0, 255], 0),
                voxel([1, 1, 0], 5, [0, 0, 0], 8),  // an anchor
                voxel([2, 1, 0], 39, [0, 0, 0], 0), // a deco placeholder
                voxel([2, 2, 0], 38, [0, 0, 0], 0), // a trigger
            ],
            2,
        );
        let plan = plan_stamp(&shape, [100, 85, 200], QuarterTurn::R0, &catalog()).unwrap();
        assert_eq!(
            at(&plan.cells),
            [
                ([100, 85, 200], RED),
                ([101, 85, 200], BLUE),
                ([102, 85, 200], GREY),
                ([100, 86, 200], GLASS),
                ([100, 87, 200], BLUE),
            ]
        );
        assert_eq!(
            (plan.skipped, plan.unmapped, plan.stand_ins, plan.entities),
            (3, 0, 3, 2)
        );
        // A catalog without the family places nothing of it.
        let bare = BlockCatalog::from_keys([BlockKey::path("placeable/block/x")]).unwrap();
        let plan = plan_stamp(&shape, [0, 0, 0], QuarterTurn::R0, &bare).unwrap();
        assert!(plan.cells.is_empty());
        assert_eq!(plan.unmapped, 5);
    }

    /// A blueprint entity record naming `path` in its field 6, the usual form.
    fn record(pos: [i32; 3], path: &str) -> BlueprintEntity {
        let mut data = vec![0x68, u8::try_from(path.len()).unwrap()];
        data.extend_from_slice(path.as_bytes());
        data.push(0x1E);
        BlueprintEntity { pos, data }
    }

    #[test]
    fn entities_become_turned_objects() {
        let mut shape = blueprint(
            vec![
                voxel([0, 0, 0], 21, [250, 0, 0], 0),
                voxel([1, 1, 0], 5, [0, 0, 0], 8), // an anchor, w bits 3 and 4 = 1
                voxel([0, 1, 2], 4, [0, 0, 0], 0), // an anchor, unturned
            ],
            1, // a bare record
        );
        shape
            .entities
            .push(record([1, 1, 0], "placeable/crafting/a_interactive"));
        shape.entities.push(record([0, 1, 2], "placeable/deco/b"));
        let spec = |path: &str, cell: [i32; 3], rotation| ObjectSpec {
            path: path.to_owned(),
            cell: BlockPos::new(cell[0], cell[1], cell[2]),
            rotation,
            tilt: 0,
        };
        let plan = plan_stamp(&shape, [100, 85, 200], QuarterTurn::R0, &catalog()).unwrap();
        assert_eq!((plan.entities, plan.skipped), (3, 2));
        assert_eq!(
            plan.objects,
            [
                // An anchor's turn 1 faces 270 degrees, one object quarter; its turn 0 faces 180.
                spec("placeable/crafting/a_interactive", [101, 86, 200], 1),
                spec("placeable/deco/b", [100, 86, 202], 2),
            ]
        );
        // A quarter turn takes (x, y, z) to (z, y, -x), and turns each object three of its
        // quarters (each -90 degrees of yaw) more.
        let plan = plan_stamp(&shape, [100, 85, 200], QuarterTurn::R90, &catalog()).unwrap();
        assert_eq!(
            plan.objects,
            [
                spec("placeable/crafting/a_interactive", [100, 86, 199], 0),
                spec("placeable/deco/b", [102, 86, 200], 1),
            ]
        );
        assert_eq!(
            [
                QuarterTurn::R0,
                QuarterTurn::R90,
                QuarterTurn::R180,
                QuarterTurn::R270
            ]
            .map(QuarterTurn::object_turns),
            [0, 3, 2, 1]
        );
    }

    #[test]
    fn yaw_snaps_to_nearest_turn() {
        let arrow = blueprint(
            vec![
                voxel([0, 0, 0], 21, [255, 0, 0], 0),
                voxel([0, 0, 2], 21, [255, 0, 0], 0),
                voxel([1, 3, 0], 21, [255, 0, 0], 0),
            ],
            0,
        );
        let turned = |rotation| {
            let plan = plan_stamp(&arrow, [10, 0, 10], rotation, &catalog()).unwrap();
            at(&plan.cells)
                .into_iter()
                .map(|(pos, _)| pos)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            turned(QuarterTurn::R0),
            [[10, 0, 10], [10, 0, 12], [11, 3, 10]]
        );
        // A quarter turn takes +z (forward) to +x.
        assert_eq!(
            turned(QuarterTurn::R90),
            [[10, 0, 10], [12, 0, 10], [10, 3, 9]]
        );
        assert_eq!(
            turned(QuarterTurn::R180),
            [[10, 0, 10], [10, 0, 8], [9, 3, 10]]
        );
        assert_eq!(
            turned(QuarterTurn::R270),
            [[10, 0, 10], [8, 0, 10], [10, 3, 11]]
        );
        for degrees in [0, 90, 180, 270] {
            assert_eq!(
                QuarterTurn::from_degrees(degrees).map(QuarterTurn::degrees),
                Some(degrees)
            );
        }
        assert_eq!(QuarterTurn::from_degrees(45), None);
        use std::f32::consts::{FRAC_PI_2, PI};
        assert_eq!(QuarterTurn::of_yaw(0.0), QuarterTurn::R0);
        assert_eq!(QuarterTurn::of_yaw(0.7), QuarterTurn::R0);
        assert_eq!(QuarterTurn::of_yaw(FRAC_PI_2 + 0.3), QuarterTurn::R90);
        assert_eq!(QuarterTurn::of_yaw(PI), QuarterTurn::R180);
        assert_eq!(QuarterTurn::of_yaw(-PI), QuarterTurn::R180);
        assert_eq!(QuarterTurn::of_yaw(-FRAC_PI_2), QuarterTurn::R270);
        assert_eq!(QuarterTurn::of_yaw(5.0 * FRAC_PI_2), QuarterTurn::R90);
        assert_eq!(QuarterTurn::of_yaw(f32::NAN), QuarterTurn::R0);
    }

    #[test]
    fn stamp_lands_in_front() {
        // A 5 wide (x), 3 deep (z) footprint from x -2 and z 0.
        let extent = ([-2, 0, 0], [2, 4, 2]);
        let feet = [100, 85, 50];
        // Facing +z: from z 52 on, centred on x 100.
        assert_eq!(
            front_origin(feet, QuarterTurn::R0, extent),
            Some([100, 85, 52])
        );
        // Facing +x: from x 102 on.
        let origin = front_origin(feet, QuarterTurn::R90, extent).unwrap();
        assert_eq!(origin[0] + extent.0[0] as i32, 102);
        assert_eq!(origin, [104, 85, 49]);
        // Facing -z: ending at z 48.
        let origin = front_origin(feet, QuarterTurn::R180, extent).unwrap();
        assert_eq!(origin[2] + extent.1[2] as i32, 48);
        // Facing -x: ending at x 98.
        let origin = front_origin(feet, QuarterTurn::R270, extent).unwrap();
        assert_eq!(origin[0] + extent.1[0] as i32, 98);
        assert_eq!(
            front_origin([i32::MAX, 0, 0], QuarterTurn::R90, extent),
            None
        );

        let shape = blueprint(
            vec![
                voxel([-2, 0, 0], 21, [255, 0, 0], 0),
                voxel([2, 4, 2], 21, [255, 0, 0], 0),
            ],
            0,
        );
        assert_eq!(turned_extent(&shape, QuarterTurn::R0), Some(extent));
        assert_eq!(
            turned_extent(&shape, QuarterTurn::R90),
            Some(([0, 0, -2], [2, 4, 2]))
        );
        assert_eq!(
            turned_extent(&blueprint(Vec::new(), 1), QuarterTurn::R0),
            None
        );
    }

    #[test]
    fn large_blueprints_are_refused_whole() {
        let side = 256; // 256 x 257 voxels, one more row than the cap
        let mut voxels: Vec<Voxel> = (0..side * (side + 1))
            .map(|i| voxel([i % side, 0, i / side], 21, [255, 0, 0], 0))
            .collect();
        assert_eq!(
            plan_stamp(
                &blueprint(voxels.clone(), 0),
                [0, 0, 0],
                QuarterTurn::R0,
                &catalog()
            ),
            Err(PlanError::TooLarge {
                voxels: MAX_STAMP_VOXELS + 256
            })
        );
        // Anchors do not count.
        voxels.truncate(MAX_STAMP_VOXELS);
        voxels.push(voxel([0, 1, 0], 5, [0, 0, 0], 0));
        let plan = plan_stamp(
            &blueprint(voxels, 0),
            [0, 0, 0],
            QuarterTurn::R0,
            &catalog(),
        )
        .unwrap();
        assert_eq!(plan.cells.len(), MAX_STAMP_VOXELS);
        // Beyond the coordinate range.
        let far = blueprint(vec![voxel([5, 0, 0], 21, [255, 0, 0], 0)], 0);
        assert_eq!(
            plan_stamp(&far, [i32::MAX, 0, 0], QuarterTurn::R0, &catalog()),
            Err(PlanError::OutOfRange)
        );
    }

    #[test]
    fn index_finds_stems_any_case() {
        let index = BlueprintIndex::from_paths([
            "blueprints/a/e_f_castle_01.blueprint",
            "blueprints/b/E_F_Castle_01.blueprint",
            "blueprints/e_f_castle_02.blueprint",
            "blueprints/e_f_tower.blueprint",
            "blueprints/e_g_hut.blueprint",
            "blueprints/readme.txt",
            "blueprints/.blueprint",
        ]);
        assert_eq!(index.len(), 4);
        assert_eq!(
            index.find("E_F_CASTLE_01"),
            Some("blueprints/a/e_f_castle_01.blueprint"),
            "the first in path order"
        );
        assert_eq!(
            index.find("B/e_f_castle_01"),
            Some("blueprints/b/E_F_Castle_01.blueprint"),
            "the one in the folder named"
        );
        assert_eq!(index.find("c/e_f_castle_01"), None);
        assert_eq!(index.find("castle"), None);
        assert_eq!(index.find("readme"), None);
        assert_eq!(
            index.names("E_F", 2),
            (
                vec!["e_f_castle_01".to_owned(), "e_f_castle_02".to_owned()],
                3
            )
        );
        assert_eq!(index.names("e_g", 10), (vec!["e_g_hut".to_owned()], 1));
        assert_eq!(index.names("zzz", 10), (Vec::new(), 0));
        assert_eq!(strip_extension("x.BLUEPRINT"), Some("x"));
        assert_eq!(strip_extension("blueprint"), None);
    }

    /// The user's install (`TRV_INSTALL`, else `<workspace>/Trove/Games/Trove/Live`), if there.
    fn install_root() -> Option<PathBuf> {
        let root = std::env::var_os("TRV_INSTALL").map_or_else(
            || {
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .ancestors()
                    .nth(2)
                    .map(|workspace| workspace.join("Trove/Games/Trove/Live"))
            },
            |root| Some(PathBuf::from(root)),
        )?;
        if root.join("manifest.txt").is_file() {
            Some(root)
        } else {
            eprintln!("no TRV install at {}: skipped", root.display());
            None
        }
    }

    #[test]
    fn club_fixtures_found_in_install() {
        let Some(root) = install_root() else {
            return;
        };
        let blueprints = Blueprints::from_install(&root);
        let _held = blueprints.hold().unwrap();
        for def in &libretrv_world::club_fixtures::data().fixtures {
            for tier in 0..3 {
                let name = def.blueprint(tier);
                assert!(blueprints.load(&name).is_ok(), "{name}");
            }
        }
    }

    #[test]
    fn owner_castle_plans_from_install() {
        let Some(root) = install_root() else {
            return;
        };
        let install = Install::open(&root).unwrap();
        let content = libretrv_world::WorldContent::from_install(&install, "en").unwrap();
        let blueprints = Blueprints::from_install(&root);
        let (names, total) = blueprints
            .names("E_F_CASTLE_", crate::chat::MAX_LISTED)
            .unwrap();
        assert!(
            names.iter().any(|name| name == "e_f_castle_01"),
            "{names:?}"
        );
        assert!(total >= 2);
        let castle = blueprints.load("e_f_castle_01").unwrap();
        let rotation = QuarterTurn::R90;
        let extent = turned_extent(&castle, rotation).unwrap();
        let origin = front_origin([100, 85, 100], QuarterTurn::R0, extent).unwrap();
        let plan = plan_stamp(&castle, origin, rotation, &content.blocks).unwrap();
        // Counts only (on 103-455: 38,292 solid voxels, all colour blocks).
        assert_eq!(
            plan.cells.len() + plan.skipped + plan.unmapped,
            castle.voxels.len()
        );
        assert_eq!(plan.unmapped, 0);
        assert!(plan.cells.len() <= MAX_STAMP_VOXELS);
        let nearest_z = plan.cells.iter().map(|cell| cell.pos.z).min().unwrap();
        assert_eq!(nearest_z, 100 + STAMP_GAP, "it begins in front of the feet");
    }

    #[test]
    fn fixed_set_lists_by_name() {
        let set = Blueprints::from_blueprints([
            ("Tower", blueprint(Vec::new(), 0)),
            ("tower", blueprint(Vec::new(), 3)),
            ("hut", blueprint(Vec::new(), 1)),
        ]);
        assert_eq!(
            set.load("TOWER").unwrap().entities.len(),
            0,
            "the first kept"
        );
        assert_eq!(set.load("barn"), Err(BlueprintError::NotFound));
        assert_eq!(set.names("t", 10).unwrap(), (vec!["Tower".to_owned()], 1));
        assert_eq!(set.names("", 1).unwrap(), (vec!["hut".to_owned()], 2));
        // An install that is not there fails on use, not before, and says so each time.
        let missing = Blueprints::from_install("/nonexistent/trv-install");
        assert!(matches!(
            missing.load("tower"),
            Err(BlueprintError::Unavailable(_))
        ));
        assert!(matches!(
            missing.names("t", 10),
            Err(BlueprintError::Unavailable(_))
        ));
    }

    #[test]
    fn install_open_only_while_used() {
        use libretrv_content::{inflate, trv_hash, varint};
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("blueprints");
        std::fs::create_dir_all(&folder).unwrap();
        let body = b"not decoded".to_vec();
        let name = b"hut.blueprint";
        let mut index = Vec::new();
        varint::write_uleb(name.len() as u64, &mut index);
        index.extend_from_slice(name);
        for value in [0, 0, body.len() as u64, u64::from(trv_hash(&body))] {
            varint::write_uleb(value, &mut index);
        }
        std::fs::write(folder.join("index.tfi"), index).unwrap();
        let stream = inflate::deflate_unfinished(&body, 0).unwrap();
        std::fs::write(folder.join("archive0.tfa"), stream).unwrap();
        let blueprints = Blueprints::from_install(dir.path());
        let open = || match &blueprints.source {
            Source::Install { opened, .. } => Blueprints::open_now(opened),
            Source::Fixed { .. } => true,
        };
        assert_eq!(blueprints.names("h", 10), Ok((vec!["hut".to_owned()], 1)));
        assert!(!open(), "dropped after the use");
        let held = blueprints.hold().unwrap();
        assert!(open());
        assert!(!blueprints.has_prefab("nothing/here") && open());
        drop(held);
        assert!(!open());
    }
}
