//! The dungeon archive's delve rooms (D1c; notes/delves/blueprints.md): the `geode/delve` folder of
//! `world.dungeon_archive` read as the ground's room sets, and its `props` as the stamps of the
//! biomes that have them (data/delves/rooms.yaml says which).
//!
//! A room blueprint holds its box at x and z −32 to 32 and y 0 to 63 (OBSERVED: every one of the
//! capture's 36 families is a blueprint moved by (32, 0, 32), anchor for anchor). It writes no cave
//! air: the cave is the air its anchors reach inside the 64³ box (`flood`), as the capture shows
//! it. Its anchors are type-38 cells whose colour's blue byte names the tag; its shell carries the
//! protected bits the capture shows on every shell cell. The archive has no licence: its files stay
//! the owner's, read in place as untrusted data, never copied.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::Path;
use std::sync::Arc;

use libretrv_content::blueprint::{self, Blueprint};
use serde::Deserialize;

use super::Contract;
use super::templates::{
    Class, EDGE, Face, Grid, RoomSet, RoomSource, Rooms, Slot, Stamp, StampSet, Starts, Template,
};

/// data/delves/rooms.yaml. Its file holds each value's source.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct RoomsData {
    pub src: String,
    pub folder: String,
    pub props: String,
    pub max_bytes: u64,
    pub shift: [i32; 3],
    pub anchors: AnchorCodes,
    pub carve: u16,
    pub game_object: u16,
    pub keeps: Vec<u16>,
    pub protected: Protected,
    pub sets: Vec<SetRow>,
    pub stamps: Vec<StampRow>,
    pub objects: BTreeMap<String, ObjectRole>,
}

/// rooms.yaml `objects`: what a plugin's game object stands as (`crate::delves::objects`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectRole {
    /// A crafting station the host serves.
    Station,
    /// A chest that breaks and pays as a dungeon chest.
    Chest,
}

/// rooms.yaml `anchors`: the anchor kind, its codes (the colour's blue byte) by tag, the plugin's.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct AnchorCodes {
    pub kind: u16,
    pub tags: Vec<(u8, u8)>,
    pub plugin: u8,
}

/// rooms.yaml `protected`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Protected {
    pub kinds: Vec<u16>,
    pub bits: u32,
}

/// rooms.yaml `sets`: one room set, its rooms and their weights (0: read, never drawn).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct SetRow {
    pub key: String,
    pub biomes: Vec<String>,
    #[serde(default)]
    pub down: Option<f64>,
    pub starts: Starts,
    pub lairs: Vec<(String, u32)>,
    pub rooms: Vec<(String, u32)>,
}

/// rooms.yaml `stamps`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct StampRow {
    pub biomes: Vec<String>,
    pub slot: Slot,
    pub names: Vec<String>,
    #[serde(default)]
    pub high: Vec<u16>,
}

/// What [`read`] makes of an archive.
#[derive(Debug)]
pub struct Archive {
    /// The room sets and stamps.
    pub rooms: Rooms,
    /// The anchors of every room in the folder, drawn or not, in its frame: what a capture's
    /// families are matched against ([`Rooms::add_missing`]).
    pub shapes: Vec<Vec<(u8, [i32; 3])>>,
    /// The room files read.
    pub files: usize,
}

/// The delve rooms of the archive whose `poi` folder is `root`.
///
/// # Errors
///
/// A folder, a room or a stamp that does not read, a set short of a class, or a start or lair
/// with other than one side face.
pub fn read(root: &Path, data: &RoomsData, contract: &Contract) -> Result<Archive, String> {
    let folder = root.join(&data.folder);
    let names = room_files(&folder)?;
    // What each drawn room is: a start, a lair, or a path room of its faces' class.
    let mut wants: HashMap<&str, (Option<Class>, u32)> = HashMap::new();
    for row in &data.sets {
        let starts = [
            &row.starts.public,
            &row.starts.private,
            &row.starts.challenge,
        ];
        let rows = (starts.into_iter().map(|n| (n, 1, Some(Class::Start))))
            .chain(row.lairs.iter().map(|(n, w)| (n, *w, Some(Class::Lair))))
            .chain(row.rooms.iter().map(|(n, w)| (n, *w, None)));
        for (name, weight, class) in rows.filter(|(_, w, _)| *w > 0) {
            wants.insert(name, (class, weight));
        }
    }
    let mut shapes = Vec::with_capacity(names.len());
    let mut read: HashMap<&str, Arc<Template>> = HashMap::new();
    for name in &names {
        let file = load(&folder, name, data)?;
        let Some(&(class, weight)) = wants.get(name.as_str()) else {
            shapes.push(anchors_of(&file, data));
            continue;
        };
        let mut template = room(name, &file, data, contract, class)?;
        let one_side = template.faces.len() == 1 && template.faces[0].is_side();
        match template.class {
            Class::Start | Class::Lair if !one_side => {
                return Err(format!(
                    "{name}: a {:?} open on {:?}",
                    template.class, template.faces
                ));
            }
            Class::Other => return Err(format!("{name}: no path room on {:?}", template.faces)),
            _ => {}
        }
        template.weight = weight;
        shapes.push(template.anchors.clone());
        read.insert(name, Arc::new(template));
    }
    let mut sets = Vec::with_capacity(data.sets.len());
    for row in &data.sets {
        let starts = [
            &row.starts.public,
            &row.starts.private,
            &row.starts.challenge,
        ];
        let mut names: Vec<&String> = Vec::new();
        let drawn = (row.lairs.iter().chain(&row.rooms)).filter(|(_, w)| *w > 0);
        for name in starts.into_iter().chain(drawn.map(|(n, _)| n)) {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        let templates = (names.into_iter())
            .map(|name| {
                (read.get(name.as_str()).cloned())
                    .ok_or_else(|| format!("{}: no room {name} in {}", row.key, data.folder))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut set = RoomSet::new(&row.key, row.biomes.clone(), templates);
        set.down = row.down;
        set.starts = Some(row.starts.clone());
        sets.push(set);
    }
    let mut stamps = Vec::with_capacity(data.stamps.len());
    for row in &data.stamps {
        let props = root.join(&data.props);
        let mut set = Vec::with_capacity(row.names.len());
        for name in &row.names {
            set.push(Arc::new(stamp(name, &load(&props, name, data)?, data)));
        }
        stamps.push(StampSet {
            biomes: row.biomes.clone(),
            slot: row.slot,
            stamps: set,
            high: row.high.clone(),
        });
    }
    let rooms = Rooms::of_sets(sets, stamps, RoomSource::Archive);
    rooms.check()?;
    Ok(Archive {
        rooms,
        shapes,
        files: names.len(),
    })
}

/// Every room of the archive's folder as a template, its class from its faces (one side face:
/// [`Class::Other`]), in name order: the research's and the tests' view.
///
/// # Errors
///
/// As [`read`].
pub fn read_all(
    root: &Path,
    data: &RoomsData,
    contract: &Contract,
) -> Result<Vec<Template>, String> {
    let folder = root.join(&data.folder);
    (room_files(&folder)?.iter())
        .map(|name| room(name, &load(&folder, name, data)?, data, contract, None))
        .collect()
}

/// The room files of `folder` by name, without `.blueprint`, sorted.
fn room_files(folder: &Path) -> Result<Vec<String>, String> {
    let entries =
        std::fs::read_dir(folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            name.strip_suffix(".blueprint").map(str::to_owned)
        })
        .collect();
    names.sort();
    Ok(names)
}

/// The blueprint `{name}.blueprint` of `folder`, read within rooms.yaml's limit.
fn load(folder: &Path, name: &str, data: &RoomsData) -> Result<Blueprint, String> {
    let file = format!("{name}.blueprint");
    let path = folder.join(&file);
    let size = std::fs::metadata(&path)
        .map_err(|error| format!("{file}: {error}"))?
        .len();
    if size > data.max_bytes {
        return Err(format!("{file}: {size} bytes, past {}", data.max_bytes));
    }
    let bytes = std::fs::read(&path).map_err(|error| format!("{file}: {error}"))?;
    blueprint::decode(&bytes).map_err(|error| format!("{file}: {error}"))
}

/// The tag of an anchor voxel's code, if it is a slot anchor.
fn tag_of(data: &RoomsData, code: u8) -> Option<u8> {
    (data.anchors.tags.iter())
        .find(|(c, _)| *c == code)
        .map(|&(_, tag)| tag)
}

/// The slot anchors of `file`, moved into the template frame.
fn anchors_of(file: &Blueprint, data: &RoomsData) -> Vec<(u8, [i32; 3])> {
    let s = data.shift;
    (file.voxels.iter())
        .filter(|v| v.block_type == data.anchors.kind)
        .filter_map(|v| {
            let tag = tag_of(data, v.colour.b)?;
            Some((tag, [v.pos[0] + s[0], v.pos[1] + s[1], v.pos[2] + s[2]]))
        })
        .collect()
}

/// Room `name` of `file` as a template: its cells moved into the template frame, its cave
/// flooded, its faces where the cave meets the contract's core, its class `class` or by its faces.
fn room(
    name: &str,
    file: &Blueprint,
    data: &RoomsData,
    contract: &Contract,
    class: Option<Class>,
) -> Result<Template, String> {
    let s = data.shift;
    let mut grid = Grid::new();
    let mut anchors = Vec::new();
    let mut seeds = Vec::new();
    let mut cells: HashMap<[i32; 3], u16> = HashMap::with_capacity(file.voxels.len());
    for voxel in &file.voxels {
        let p = [
            voxel.pos[0] + s[0],
            voxel.pos[1] + s[1],
            voxel.pos[2] + s[2],
        ];
        if p.iter().any(|v| !(-1..=EDGE).contains(v)) {
            return Err(format!("{name}: a cell outside −1..=64"));
        }
        let kind = voxel.block_type;
        cells.insert(p, kind);
        if kind == data.anchors.kind {
            let code = voxel.colour.b;
            if let Some(tag) = tag_of(data, code) {
                anchors.push((tag, p));
            } else if code == data.anchors.plugin {
                grid.plugins.push((p, (voxel.flags >> 3) & 3));
            }
            seeds.push(p);
            continue;
        }
        let c = voxel.colour;
        let mut word = u32::from_be_bytes([voxel.flags, c.r, c.g, c.b]);
        let cell = if kind == data.carve || kind == 0 {
            (0, 0)
        } else {
            if data.protected.kinds.contains(&kind) {
                word |= data.protected.bits;
            }
            (kind, word)
        };
        grid.set(p, Some(cell));
    }
    for entity in &file.entities {
        let p = [
            entity.pos[0] + s[0],
            entity.pos[1] + s[1],
            entity.pos[2] + s[2],
        ];
        let kind = cells.get(&p).copied();
        if kind.is_some_and(|kind| kind != data.anchors.kind && kind != data.carve) {
            grid.bodies.insert(p, Arc::from(entity.data.as_slice()));
        }
    }
    let cave = flood(&grid, &seeds);
    for (i, &reached) in cave.iter().enumerate() {
        let p = unbox(i);
        if reached && grid.get(p).is_none() {
            grid.set(p, Some((0, 0)));
        }
    }
    let faces = faces_of(&cave, contract);
    let class = class.unwrap_or_else(|| classify(&faces));
    grid.freeze(name.to_owned(), class, faces, 1, anchors)
}

/// The class of a room open on `faces`: two make a path room, else [`Class::Other`].
fn classify(faces: &[Face]) -> Class {
    match *faces {
        [a, b] if a.is_side() && b.is_side() => {
            if a.opposite() == b {
                Class::Straight
            } else {
                Class::Turn
            }
        }
        [a, b] if !a.is_side() && !b.is_side() => Class::Shaft,
        [a, b] if a == Face::U || b == Face::U => Class::DownEntry,
        [_, _] => Class::DownExit,
        _ => Class::Other,
    }
}

/// The index of box cell `p` (0 to 63 each way), `None` outside.
fn boxed([x, y, z]: [i32; 3]) -> Option<usize> {
    let inside = |v: i32| (0..EDGE).contains(&v);
    (inside(x) && inside(y) && inside(z)).then(|| (((y * EDGE + z) * EDGE) + x) as usize)
}

/// The box cell of index `i`.
fn unbox(i: usize) -> [i32; 3] {
    let e = EDGE as usize;
    // Below 64³: the conversions are exact.
    [(i % e) as i32, (i / (e * e)) as i32, (i / e % e) as i32]
}

/// The cave: the box cells its anchors reach through cells that hold no block (unwritten, air or a
/// carve), six ways (OBSERVED: the capture's cave air, within 0 to 26 cells a room).
fn flood(grid: &Grid, seeds: &[[i32; 3]]) -> Vec<bool> {
    let open = |p: [i32; 3]| matches!(grid.get(p), None | Some((0, _)));
    let mut reached = vec![false; (EDGE * EDGE * EDGE) as usize];
    let mut queue = VecDeque::new();
    for &p in seeds {
        if let Some(i) = boxed(p)
            && !reached[i]
            && open(p)
        {
            reached[i] = true;
            queue.push_back(p);
        }
    }
    while let Some([x, y, z]) = queue.pop_front() {
        let around = [
            [x + 1, y, z],
            [x - 1, y, z],
            [x, y + 1, z],
            [x, y - 1, z],
            [x, y, z + 1],
            [x, y, z - 1],
        ];
        for q in around {
            if let Some(i) = boxed(q)
                && !reached[i]
                && open(q)
            {
                reached[i] = true;
                queue.push_back(q);
            }
        }
    }
    reached
}

/// The faces whose plane the cave meets on all of the contract's core: a side's window rows, a
/// hole's core.
fn faces_of(cave: &[bool], c: &Contract) -> Vec<Face> {
    let at = |p: [i32; 3]| boxed(p).is_some_and(|i| cave[i]);
    let last = EDGE - 1;
    [Face::E, Face::S, Face::W, Face::N, Face::U, Face::D]
        .into_iter()
        .filter(|&face| {
            let plane = |a: i32, b: i32| match face {
                Face::E => [last, b, a],
                Face::W => [0, b, a],
                Face::S => [a, b, last],
                Face::N => [a, b, 0],
                Face::U => [a, last, b],
                Face::D => [a, 0, b],
            };
            if face.is_side() {
                (c.side[0] + 1..c.side[1])
                    .all(|a| (c.core_y[0]..=c.core_y[1]).all(|y| at(plane(a, y))))
            } else {
                let core = c.hole_core[0]..=c.hole_core[1];
                core.clone().all(|a| core.clone().all(|b| at(plane(a, b))))
            }
        })
        .collect()
}

/// Prop `name` of `file` as a stamp: its cells about its origin, a carve as `None`; its kind-5
/// records the objects it stands (cell and record left out, as a kit's game-object blocks are).
fn stamp(name: &str, file: &Blueprint, data: &RoomsData) -> Stamp {
    let records: HashMap<[i32; 3], &[u8]> = (file.entities.iter())
        .map(|entity| (entity.pos, entity.data.as_slice()))
        .collect();
    let prefabs: HashMap<[i32; 3], &str> = (file.entities.iter())
        .filter_map(|entity| Some((entity.pos, entity.prefab_path()?)))
        .collect();
    let mut cells = Vec::with_capacity(file.voxels.len());
    let mut objects = Vec::new();
    for voxel in &file.voxels {
        let p = voxel.pos;
        let kind = voxel.block_type;
        let turns = (voxel.flags >> 3) & 3;
        if kind == data.anchors.kind {
            continue;
        }
        if kind == data.game_object {
            if let Some(prefab) = prefabs.get(&p) {
                objects.push((p, (*prefab).to_owned(), turns));
            }
            continue;
        }
        if kind == data.carve {
            cells.push((p, None, None));
            continue;
        }
        let c = voxel.colour;
        let word = u32::from_be_bytes([voxel.flags, c.r, c.g, c.b]);
        let body = records.get(&p).map(|body| Arc::from(*body));
        cells.push((p, Some((kind, word)), body));
    }
    Stamp {
        name: name.to_owned(),
        cells,
        objects,
    }
}
