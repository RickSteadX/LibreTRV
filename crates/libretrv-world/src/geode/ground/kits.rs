//! The cave kits (G3): the archive's `geode/cave_<x>` rooms by `world.dungeon_archive`, each a
//! [`Kit`] in its slot frame (the archive's frame shifted by the cave data's `kits.shift`), its
//! faces from its name (ARCHIVE: north +z, south −z, east −x, west +x), its marker cells kept
//! aside and never written; the install's blueprints the cave data names (airlocks, rock stamps)
//! as [`Stamp`]s; and the materials of the prefabs it names, read from the install
//! ([`CaveKits::with_materials`]).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use libretrv_content::blueprint::{self, Blueprint};

use super::CaveData;
use crate::delves::ground::templates::{Class, EDGE, Face, Grid, Template};
use crate::geode::data::GeodeData;

/// The kits every cave is laid from.
#[derive(Debug, Clone, Default)]
pub struct CaveKits {
    /// The archive's kits by name (`cave_a_north_south`, ...; `name@folder` where two files of
    /// one cave share a name).
    pub kits: BTreeMap<String, Arc<Kit>>,
    /// The install's stamps by blueprint name (`e_cave_a_airlock_tier2`, the rock stamps, ...).
    pub airlocks: BTreeMap<String, Arc<Stamp>>,
    /// The block material (kind, value) of each prefab the cave data names, by its path
    /// (`placeable/block/gameplay/geode_aimed_flat_turret_wallpurple`).
    pub materials: BTreeMap<String, (u16, u32)>,
}

/// A room kit.
pub struct Kit {
    /// Its file name (`cave_a_north_south`).
    pub name: String,
    /// The faces its name opens.
    pub faces: Vec<Face>,
    /// Its cells in the slot frame, its marker cells by code in [`Template::anchors`].
    pub template: Template,
    /// Its cave air: the empty cells with a room-kind cell below and above in their column.
    air: Vec<u64>,
    /// The cells within the ore reach of its air.
    near: Vec<u64>,
    /// Air cells on a floor (span bottoms, tag 6).
    pub floors: Vec<[i32; 3]>,
    /// Air cells under a ceiling (span tops, tag 7).
    pub ceilings: Vec<[i32; 3]>,
    /// Air cells beside a wall (horizontal span ends, tag 8), and the face they look out of.
    pub walls: Vec<([i32; 3], Face)>,
}

impl std::fmt::Debug for Kit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Kit")
            .field("name", &self.name)
            .field("faces", &self.faces)
            .finish_non_exhaustive()
    }
}

/// A stamp's cell: its place about the origin, its (kind, data word) and its body.
pub type StampCell = ([i32; 3], (u16, u32), Option<Arc<[u8]>>);

/// A stamp: an install blueprint's cells about its origin, its kind-0 cells carving.
#[derive(Debug, Clone, Default)]
pub struct Stamp {
    /// Its cells: position, (kind, data word), body.
    pub cells: Vec<StampCell>,
}

/// The bit of `p` (slot frame, 0 to 63) in a 64³ bit set.
fn bit(p: [i32; 3]) -> Option<usize> {
    p.iter()
        .all(|v| (0..EDGE).contains(v))
        .then(|| (((p[1] * EDGE + p[2]) * EDGE) + p[0]) as usize)
}

/// Whether bit `p` is set in `set`.
fn has(set: &[u64], p: [i32; 3]) -> bool {
    bit(p).is_some_and(|i| set[i / 64] >> (i % 64) & 1 == 1)
}

impl Kit {
    /// Kit `name` of `file`, read by `data`.
    ///
    /// # Errors
    ///
    /// A cell outside the slot's margin, or too many kinds of cell.
    pub fn new(name: &str, file: &Blueprint, data: &CaveData) -> Result<Self, String> {
        let [sx, sy, sz] = data.kits.shift;
        let mut grid = Grid::new();
        let mut anchors = Vec::new();
        let mut written = std::collections::HashSet::new();
        for voxel in &file.voxels {
            let p = [voxel.pos[0] + sx, voxel.pos[1] + sy, voxel.pos[2] + sz];
            if p.iter().any(|v| !(-1..=EDGE).contains(v)) {
                return Err(format!("{name}: a cell outside −1..=64"));
            }
            let c = voxel.colour;
            if voxel.block_type == data.kits.anchor {
                anchors.push((c.b, p));
                continue;
            }
            if data.kits.fake_air.contains(&voxel.block_type) {
                continue;
            }
            let word = u32::from_be_bytes([voxel.flags, c.r, c.g, c.b]);
            grid.set(p, Some((voxel.block_type, word)));
            written.insert(p);
        }
        for entity in &file.entities {
            let p = [entity.pos[0] + sx, entity.pos[1] + sy, entity.pos[2] + sz];
            if written.contains(&p) {
                grid.bodies.insert(p, Arc::from(entity.data.as_slice()));
            }
        }
        let stem = name.split_once('_').map_or(name, |(_, rest)| rest);
        let stem = stem.split_once('_').map_or(stem, |(_, rest)| rest);
        let faces = faces(stem);
        let template = grid.freeze(name.to_owned(), Class::Other, faces.clone(), 1, anchors)?;
        let mut kit = Self {
            name: name.to_owned(),
            faces,
            template,
            air: Vec::new(),
            near: Vec::new(),
            floors: Vec::new(),
            ceilings: Vec::new(),
            walls: Vec::new(),
        };
        kit.survey(&data.blocks.room_kinds, data.ore.near_air);
        Ok(kit)
    }

    /// The kit's air, its ore reach and its span ends.
    fn survey(&mut self, room: &[u16], reach: i32) {
        let rock = |p: [i32; 3]| {
            self.template
                .cell(p)
                .is_some_and(|(kind, _)| room.contains(&kind))
        };
        let words = (EDGE * EDGE * EDGE) as usize / 64;
        let mut air = vec![0u64; words];
        for x in 0..EDGE {
            for z in 0..EDGE {
                let ys: Vec<i32> = (-1..=EDGE).filter(|&y| rock([x, y, z])).collect();
                let (Some(&low), Some(&high)) = (ys.first(), ys.last()) else {
                    continue;
                };
                for y in (low + 1).max(0)..high.min(EDGE) {
                    if self.template.cell([x, y, z]).is_none()
                        && let Some(i) = bit([x, y, z])
                    {
                        air[i / 64] |= 1 << (i % 64);
                    }
                }
            }
        }
        // The reach: the air grown `reach` cells along x (a word is a row of x), then z (the next
        // words), then y (64 words on): a Chebyshev ball.
        let mut near = air.clone();
        for step in [0usize, 1, EDGE as usize] {
            let grown: Vec<u64> = (0..words)
                .map(|i| {
                    (1..=reach as usize).fold(near[i], |acc, d| {
                        if step == 0 {
                            acc | near[i] << d | near[i] >> d
                        } else {
                            // Rows past the slot's z or y edge are none.
                            let row = |j: Option<usize>| {
                                j.filter(|&j| j < words && (step != 1 || j / 64 == i / 64))
                                    .map_or(0, |j| near[j])
                            };
                            acc | row(i.checked_sub(d * step)) | row(Some(i + d * step))
                        }
                    })
                })
                .collect();
            near = grown;
        }
        self.air = air;
        self.near = near;
        for y in 0..EDGE {
            for z in 0..EDGE {
                for x in 0..EDGE {
                    let p = [x, y, z];
                    if !self.is_air(p) {
                        continue;
                    }
                    if rock([x, y - 1, z]) {
                        self.floors.push(p);
                    }
                    if rock([x, y + 1, z]) {
                        self.ceilings.push(p);
                    }
                    for face in Face::SIDES {
                        let [dx, _, dz] = face.step();
                        if rock([x + dx, y, z + dz]) {
                            self.walls.push((p, face.opposite()));
                        }
                    }
                }
            }
        }
    }

    /// Whether the kit leaves cave air at slot-frame cell `p`.
    #[must_use]
    pub fn is_air(&self, p: [i32; 3]) -> bool {
        has(&self.air, p)
    }

    /// Whether `p` lies within the ore reach of the kit's air.
    #[must_use]
    pub fn is_near(&self, p: [i32; 3]) -> bool {
        has(&self.near, p)
    }

    /// Its marker cells of `code`.
    pub fn markers(&self, code: u8) -> impl Iterator<Item = [i32; 3]> + '_ {
        self.template.anchors_of(code)
    }
}

/// The trvd faces a kit's name opens: its leading face words (ARCHIVE gap-1-2 C10).
#[must_use]
pub fn faces(name: &str) -> Vec<Face> {
    let face = |word: &str| {
        Some(match word {
            "north" => Face::S,
            "south" => Face::N,
            "east" => Face::W,
            "west" => Face::E,
            "up" => Face::U,
            "down" => Face::D,
            _ => return None,
        })
    };
    name.split('_').map_while(face).collect()
}

impl Stamp {
    /// Blueprint `file` as a stamp.
    #[must_use]
    pub fn new(file: &Blueprint) -> Self {
        let bodies: BTreeMap<[i32; 3], &[u8]> = (file.entities.iter())
            .map(|entity| (entity.pos, entity.data.as_slice()))
            .collect();
        let cells = (file.voxels.iter())
            .map(|voxel| {
                let c = voxel.colour;
                let word = u32::from_be_bytes([voxel.flags, c.r, c.g, c.b]);
                let body = bodies.get(&voxel.pos).map(|body| Arc::from(*body));
                (voxel.pos, (voxel.block_type, word), body)
            })
            .collect();
        Self { cells }
    }
}

impl CaveKits {
    /// The kits of the archive whose `poi` folder is `root` for each cave whose data names a
    /// folder, and the stamps its data names by `airlock`'s lookup of a blueprint name.
    ///
    /// # Errors
    ///
    /// A folder or a kit that does not read.
    pub fn read(
        root: &Path,
        airlock: &dyn Fn(&str) -> Option<Arc<Blueprint>>,
    ) -> Result<Self, String> {
        let mut kits = Self::default();
        for data in &GeodeData::builtin().caves {
            if data.kits.folder.is_empty() {
                continue;
            }
            let mut files = Vec::new();
            blueprints(&root.join(&data.kits.folder), &mut files)?;
            let stem = |path: &Path| path.file_stem().and_then(|s| s.to_str()).map(str::to_owned);
            let mut stems: BTreeMap<String, u32> = BTreeMap::new();
            for name in files.iter().filter_map(|path| stem(path)) {
                *stems.entry(name).or_default() += 1;
            }
            for path in files {
                let Some(stem) = stem(&path) else {
                    continue;
                };
                // Two files of one name in one cave (ARCHIVE: B's lair/gears_00 and
                // lair/gears_01 both hold a south_lair_gears) are told apart by their folder.
                let name = if stems.get(&stem).is_some_and(|&n| n > 1) {
                    let folder = (path.parent().and_then(Path::file_name))
                        .and_then(|folder| folder.to_str())
                        .unwrap_or_default();
                    format!("{stem}@{folder}")
                } else {
                    stem
                };
                let bytes =
                    std::fs::read(&path).map_err(|error| format!("{name}.blueprint: {error}"))?;
                let file = blueprint::decode(&bytes)
                    .map_err(|error| format!("{name}.blueprint: {error}"))?;
                let kit = Kit::new(&name, &file, data)?;
                kits.kits.insert(name, Arc::new(kit));
            }
            for name in data.stamp_names() {
                if let Some(file) = airlock(&name) {
                    kits.airlocks.insert(name, Arc::new(Stamp::new(&file)));
                }
            }
        }
        Ok(kits)
    }

    /// The same kits with the materials of the prefabs every cave's data names, each read by
    /// `prefab` (a prefab path to its `.binfab` bytes) and its component 0x64.
    #[must_use]
    pub fn with_materials(mut self, prefab: &dyn Fn(&str) -> Option<Vec<u8>>) -> Self {
        for data in &GeodeData::builtin().caves {
            for path in data.prefabs() {
                let material = prefab(&path)
                    .and_then(|bytes| libretrv_content::tables::placement_material(&bytes));
                if let Some(material) = material
                    && let (Ok(kind), Ok(value)) = (
                        u16::try_from(material.block_type),
                        u32::try_from(material.value),
                    )
                {
                    self.materials.insert(path, (kind, value));
                }
            }
        }
        self
    }

    /// The kits of cave `letter`, by name without the `cave_<x>_` prefix.
    pub fn of(&self, letter: char) -> impl Iterator<Item = (&str, &Arc<Kit>)> + '_ {
        let prefix = format!("cave_{letter}_");
        self.kits
            .iter()
            .filter_map(move |(name, kit)| Some((name.strip_prefix(&prefix)?, kit)))
    }
}

/// The `.blueprint` files under `folder`, its sub-folders included, in name order.
fn blueprints(folder: &Path, out: &mut Vec<std::path::PathBuf>) -> Result<(), String> {
    let entries =
        std::fs::read_dir(folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    let mut paths: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            blueprints(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "blueprint") {
            out.push(path);
        }
    }
    Ok(())
}
