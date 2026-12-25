//! The room templates: a family's cells in its own frame, the eight orientations that place
//! it, its faces and its slot anchors.

use std::collections::HashMap;
use std::fmt;
use std::path::Path;
use std::sync::Arc;

use serde::Deserialize;

/// A template's box: 64 cells each way.
pub const EDGE: i32 = 64;
/// The region a template writes: its box and a one-cell margin, cells -1..=64.
pub const SPAN: i32 = EDGE + 2;
/// Cells of [`SPAN`]^3.
const CELLS: usize = (SPAN * SPAN * SPAN) as usize;
/// The edge of a brick of [`Ids`].
const BRICK: usize = 3;
/// Bricks along the region's edge, 10,648 in all.
const BRICKS: usize = SPAN as usize / BRICK;
/// The index file of the archive.
pub const INDEX: &str = "delve-rooms.jsonl";

/// A face of a 64^3 cell: E x = 63, S z = 63, W x = 0, N z = 0, U y = 63, D y = 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Deserialize)]
pub enum Face {
    /// +x.
    E,
    /// +z.
    S,
    /// -x.
    W,
    /// -z.
    N,
    /// +y.
    U,
    /// -y.
    D,
}

impl Face {
    /// The four side faces in turning order (one turn moves E -> S -> W -> N).
    pub const SIDES: [Face; 4] = [Face::E, Face::S, Face::W, Face::N];

    /// The face of `letter`, one of `ESWNUD`.
    #[must_use]
    pub fn of_letter(letter: char) -> Option<Self> {
        Some(match letter {
            'E' => Self::E,
            'S' => Self::S,
            'W' => Self::W,
            'N' => Self::N,
            'U' => Self::U,
            'D' => Self::D,
            _ => return None,
        })
    }

    #[must_use]
    pub fn letter(self) -> char {
        match self {
            Self::E => 'E',
            Self::S => 'S',
            Self::W => 'W',
            Self::N => 'N',
            Self::U => 'U',
            Self::D => 'D',
        }
    }

    /// The face across the cell.
    #[must_use]
    pub fn opposite(self) -> Self {
        match self {
            Self::E => Self::W,
            Self::W => Self::E,
            Self::S => Self::N,
            Self::N => Self::S,
            Self::U => Self::D,
            Self::D => Self::U,
        }
    }

    /// Where one quarter turn takes it: E -> S -> W -> N -> E; U and D stay.
    #[must_use]
    pub fn turned(self) -> Self {
        match self {
            Self::E => Self::S,
            Self::S => Self::W,
            Self::W => Self::N,
            Self::N => Self::E,
            other => other,
        }
    }

    /// Where the mirror x -> 63 - x takes it: E and W swap.
    #[must_use]
    pub fn mirrored(self) -> Self {
        match self {
            Self::E => Self::W,
            Self::W => Self::E,
            other => other,
        }
    }

    /// The grid step of a move out through it.
    #[must_use]
    pub fn step(self) -> [i32; 3] {
        match self {
            Self::E => [1, 0, 0],
            Self::S => [0, 0, 1],
            Self::W => [-1, 0, 0],
            Self::N => [0, 0, -1],
            Self::U => [0, 1, 0],
            Self::D => [0, -1, 0],
        }
    }

    /// The exit code a marker carries in bits 27-28: +z 0, +x 1, -z 2, -x 3; `None`
    /// for U and D.
    #[must_use]
    pub fn dir(self) -> Option<u32> {
        match self {
            Self::S => Some(0),
            Self::E => Some(1),
            Self::N => Some(2),
            Self::W => Some(3),
            Self::U | Self::D => None,
        }
    }

    /// Whether it is a side face.
    #[must_use]
    pub fn is_side(self) -> bool {
        !matches!(self, Self::U | Self::D)
    }
}

/// One of the 8 orientations that place a family: mirror x (x -> 63 - x) when
/// o >= 4, then o mod 4 quarter turns (x, z) -> (63 - z, x).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Orient(u8);

impl Orient {
    /// All eight, o0 first.
    pub const ALL: [Orient; 8] = [
        Orient(0),
        Orient(1),
        Orient(2),
        Orient(3),
        Orient(4),
        Orient(5),
        Orient(6),
        Orient(7),
    ];

    /// Orientation `o`, 0 to 7.
    #[must_use]
    pub fn new(o: u8) -> Option<Self> {
        (o < 8).then_some(Self(o))
    }

    /// Its number, 0 to 7.
    #[must_use]
    pub fn index(self) -> u8 {
        self.0
    }

    /// Whether it mirrors.
    #[must_use]
    pub fn mirrors(self) -> bool {
        self.0 >= 4
    }

    /// A family-frame cell placed (cells of the margin, -1 and 64, map as any other).
    #[must_use]
    pub fn place(self, [mut x, y, mut z]: [i32; 3]) -> [i32; 3] {
        if self.mirrors() {
            x = EDGE - 1 - x;
        }
        for _ in 0..self.0 % 4 {
            (x, z) = (EDGE - 1 - z, x);
        }
        [x, y, z]
    }

    /// A placed cell back in the family frame.
    #[must_use]
    pub fn unplace(self, [mut x, y, mut z]: [i32; 3]) -> [i32; 3] {
        for _ in 0..self.0 % 4 {
            (x, z) = (z, EDGE - 1 - x);
        }
        if self.mirrors() {
            x = EDGE - 1 - x;
        }
        [x, y, z]
    }

    /// Where it takes the family-frame face `face`.
    #[must_use]
    pub fn face(self, face: Face) -> Face {
        let mut face = if self.mirrors() {
            face.mirrored()
        } else {
            face
        };
        for _ in 0..self.0 % 4 {
            face = face.turned();
        }
        face
    }

    /// Where it takes the quarter turn `v` (wire bits 27-28, the client's yaw) of a family-frame
    /// cell: a facing turns with its room, mirrored first when the room mirrors.
    #[must_use]
    pub fn yaw(self, v: u32) -> u32 {
        let v = if self.mirrors() {
            (4 - (v & 3)) & 3
        } else {
            v & 3
        };
        (v + 3 * u32::from(self.0 % 4)) & 3
    }

    /// The family-frame face it takes to the placed face `placed`.
    #[must_use]
    pub fn face_from(self, placed: Face) -> Face {
        let all = [Face::E, Face::S, Face::W, Face::N, Face::U, Face::D];
        all.into_iter()
            .find(|&face| self.face(face) == placed)
            .unwrap_or(placed)
    }
}

/// What a family is for, by its faces (the capture cut's classes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    /// A tier's first block: one side face, E.
    Start,
    /// A tier's last block: one side face, W.
    Lair,
    /// Two opposite side faces.
    Straight,
    /// Two side faces at a right angle.
    Turn,
    /// A side face in, the floor (D) out.
    DownExit,
    /// The roof (U) in, a side face out.
    DownEntry,
    /// U in, D out.
    Shaft,
    /// None of these (the capture cut's `other`); never placed.
    Other,
}

impl Class {
    /// The class of `name` as the archive writes it.
    #[must_use]
    pub fn of_name(name: &str) -> Self {
        match name {
            "start" => Self::Start,
            "lair" => Self::Lair,
            "straight" => Self::Straight,
            "turn" => Self::Turn,
            "down_exit" => Self::DownExit,
            "down_entry" => Self::DownEntry,
            "shaft" => Self::Shaft,
            _ => Self::Other,
        }
    }

    /// The class a path block needs for its in and out faces.
    #[must_use]
    pub fn of_faces(inward: Face, out: Face) -> Self {
        match (inward, out) {
            (Face::U, Face::D) => Self::Shaft,
            (Face::U, _) => Self::DownEntry,
            (_, Face::D) => Self::DownExit,
            (a, b) if a.opposite() == b => Self::Straight,
            _ => Self::Turn,
        }
    }
}

/// A family's line in the room folder's index.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// `{class}_{nn}`; its file is `{name}.blueprint`.
    pub name: String,
    /// Its class's name.
    pub class: String,
    /// Its open faces in its frame, of `ESWNUD` in that order.
    pub faces: String,
    /// The instances its cells are the majority of: its weight in the draw.
    pub instances: u32,
    /// Its slot anchors in its frame, `[tag, x, y, z]`.
    pub anchors: Vec<[i32; 4]>,
    /// The instances' labels: session file names, read past and never kept or shown.
    pub seen: serde::de::IgnoredAny,
}

/// One family: its cells in its frame and what places it.
pub struct Template {
    /// Its name (`straight_03`, `fallback_turn`).
    pub name: String,
    pub class: Class,
    /// Its open faces in its frame.
    pub faces: Vec<Face>,
    /// Its weight in its class's draw.
    pub weight: u32,
    /// Its slot anchors (tags 9, 10, 11, 14, 15, 16) in its frame, in its order.
    pub anchors: Vec<(u8, [i32; 3])>,
    /// Its marker's chevron shades (apex, inner, inner, outer, outer) as its own square holds
    /// them, when the square shows a chevron (`chevrons::tuple_of`).
    pub chevron: Option<[u8; 5]>,
    /// Its plugin slots in its frame and their quarter turns (the castle rooms' `P` anchors).
    pub plugins: Vec<([i32; 3], u8)>,
    /// Per cell of the region, 0 unwritten, else 1 + its index in `palette`.
    cells: Ids,
    /// The (kind, data) of its written cells.
    palette: Vec<(u16, u32)>,
    /// The block-entity bodies of its cells that carry one, in its frame.
    bodies: HashMap<[i32; 3], Arc<[u8]>>,
}

/// A template's palette ids in bricks of [`BRICK`] cells an edge, each brick the template repeats
/// held once: a room is mostly solid, open and flat, and comes to a quarter of its cells.
struct Ids {
    /// Each brick's place in `held`.
    bricks: Box<[u16]>,
    held: Held,
}

/// The different bricks' ids: a byte a cell, two past 255 pairs.
enum Held {
    Narrow(Box<[u8]>),
    Wide(Box<[u16]>),
}

impl Ids {
    /// Cells a brick.
    const VOLUME: usize = BRICK * BRICK * BRICK;

    /// The brick of the region's cell `cell` ([`inside`]) and its place in the brick.
    fn split(cell: [usize; 3]) -> (usize, usize) {
        let brick = index(cell.map(|v| v / BRICK), BRICKS);
        (brick, index(cell.map(|v| v % BRICK), BRICK))
    }

    /// The bricks of `cells`, the region's ids by [`slot`].
    fn new(cells: &[u16]) -> Self {
        let span = SPAN as usize;
        let mut held: Vec<u16> = Vec::new();
        let mut hold = |brick: &[u16]| {
            held.extend(brick);
            // At most the region's bricks, some ten thousand: the conversion is exact.
            (held.len() / Self::VOLUME - 1) as u16
        };
        // Most bricks are of one id: those are found by it, the others by their cells.
        let (mut plain, mut places) = (HashMap::new(), HashMap::new());
        let mut bricks = vec![0u16; BRICKS * BRICKS * BRICKS];
        for by in 0..BRICKS {
            for bz in 0..BRICKS {
                for bx in 0..BRICKS {
                    let mut brick = [0u16; Self::VOLUME];
                    for (at, id) in brick.iter_mut().enumerate() {
                        let (x, z, y) = (at % BRICK, at / BRICK % BRICK, at / (BRICK * BRICK));
                        let cell = [bx * BRICK + x, by * BRICK + y, bz * BRICK + z];
                        *id = cells[index(cell, span)];
                    }
                    let first = brick[0];
                    let place = if brick.iter().all(|&id| id == first) {
                        *plain.entry(first).or_insert_with(|| hold(&brick))
                    } else {
                        *places.entry(brick).or_insert_with(|| hold(&brick))
                    };
                    bricks[index([bx, by, bz], BRICKS)] = place;
                }
            }
        }
        let bricks = bricks.into_boxed_slice();
        // A byte a cell while the palette fits one (every room but the richest lairs).
        let narrow: Result<Vec<u8>, _> = held.iter().map(|&id| u8::try_from(id)).collect();
        let held = match narrow {
            Ok(narrow) => Held::Narrow(narrow.into_boxed_slice()),
            Err(_) => Held::Wide(held.into_boxed_slice()),
        };
        Self { bricks, held }
    }

    fn get(&self, cell: [usize; 3]) -> Option<usize> {
        let (brick, at) = Self::split(cell);
        let at = usize::from(*self.bricks.get(brick)?) * Self::VOLUME + at;
        match &self.held {
            Held::Narrow(ids) => ids.get(at).map(|&id| usize::from(id)),
            Held::Wide(ids) => ids.get(at).map(|&id| usize::from(id)),
        }
    }
}

impl fmt::Debug for Template {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Template")
            .field("name", &self.name)
            .field("class", &self.class)
            .field("faces", &self.faces)
            .field("anchors", &self.anchors.len())
            .finish_non_exhaustive()
    }
}

/// Family-frame cell `p` from the region's corner, `None` outside -1..=64.
fn inside(p: [i32; 3]) -> Option<[usize; 3]> {
    let inside = p.iter().all(|v| (-1..=EDGE).contains(v));
    inside.then(|| p.map(|v| (v + 1) as usize))
}

/// The index of cell `[x, y, z]` in a cube of `edge` cells an edge.
fn index([x, y, z]: [usize; 3], edge: usize) -> usize {
    (y * edge + z) * edge + x
}

/// The index of family-frame cell `p` in a region, `None` outside -1..=64.
fn slot(p: [i32; 3]) -> Option<usize> {
    Some(index(inside(p)?, SPAN as usize))
}

impl Template {
    /// The (kind, data) the template writes at family-frame cell `p`, `None` where it writes
    /// nothing.
    #[must_use]
    pub fn cell(&self, p: [i32; 3]) -> Option<(u16, u32)> {
        let id = self.cells.get(inside(p)?)?;
        (id != 0).then(|| self.palette[id - 1])
    }

    /// The block-entity body of its cell at family-frame cell `p`, if it carries one.
    #[must_use]
    pub fn body(&self, p: [i32; 3]) -> Option<&Arc<[u8]>> {
        self.bodies.get(&p)
    }

    /// Whether any of its cells carries a body.
    #[must_use]
    pub fn has_bodies(&self) -> bool {
        !self.bodies.is_empty()
    }

    /// Its anchors of tag `tag`, in its frame.
    pub fn anchors_of(&self, tag: u8) -> impl Iterator<Item = [i32; 3]> + '_ {
        self.anchors
            .iter()
            .filter(move |(t, _)| *t == tag)
            .map(|&(_, p)| p)
    }

    /// The orientations that place its faces on `faces` (as a set).
    #[must_use]
    pub fn fits(&self, faces: &[Face]) -> Vec<Orient> {
        let mut want = faces.to_vec();
        want.sort_unstable();
        Orient::ALL
            .into_iter()
            .filter(|&o| {
                let mut placed: Vec<Face> = self.faces.iter().map(|&f| o.face(f)).collect();
                placed.sort_unstable();
                placed == want
            })
            .collect()
    }
}

/// A template's cells as they are made (the archive's reader and the fallback's carver), then
/// frozen into a [`Template`].
pub(crate) struct Grid {
    cells: Vec<Option<(u16, u32)>>,
    /// The bodies of the cells that carry one.
    pub(crate) bodies: HashMap<[i32; 3], Arc<[u8]>>,
    /// The plugin slots and their quarter turns.
    pub(crate) plugins: Vec<([i32; 3], u8)>,
}

impl Grid {
    /// Nothing written.
    pub(crate) fn new() -> Self {
        Self {
            cells: vec![None; CELLS],
            bodies: HashMap::new(),
            plugins: Vec::new(),
        }
    }

    /// The cell at `p`.
    pub(crate) fn get(&self, p: [i32; 3]) -> Option<(u16, u32)> {
        self.cells.get(slot(p)?).copied().flatten()
    }

    /// Writes `cell` at `p` (nothing outside the region).
    pub(crate) fn set(&mut self, p: [i32; 3], cell: Option<(u16, u32)>) {
        if let Some(i) = slot(p) {
            self.cells[i] = cell;
        }
    }

    /// The template of these cells.
    pub(crate) fn freeze(
        self,
        name: String,
        class: Class,
        faces: Vec<Face>,
        weight: u32,
        anchors: Vec<(u8, [i32; 3])>,
    ) -> Result<Template, String> {
        let mut palette: Vec<(u16, u32)> = Vec::new();
        let mut ids: HashMap<(u16, u32), u16> = HashMap::new();
        let mut cells = Vec::with_capacity(CELLS);
        // Most cells hold what the one before them does.
        let (mut before, mut id) = (None, 0);
        for cell in self.cells {
            if cell == before {
                cells.push(id);
                continue;
            }
            before = cell;
            id = match cell {
                None => 0,
                Some(pair) => match ids.get(&pair) {
                    Some(&id) => id,
                    None => {
                        let id = u16::try_from(palette.len() + 1)
                            .map_err(|_| format!("{name}: more than 65,535 kinds of cell"))?;
                        palette.push(pair);
                        ids.insert(pair, id);
                        id
                    }
                },
            };
            cells.push(id);
        }
        let mut template = Template {
            name,
            class,
            faces,
            weight,
            anchors,
            chevron: None,
            plugins: self.plugins,
            cells: Ids::new(&cells),
            palette,
            bodies: self.bodies,
        };
        template.chevron = super::chevrons::tuple_of(&template);
        Ok(template)
    }
}

/// Where a set of rooms came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoomSource {
    /// The dungeon archive's delve rooms ([`super::archive`]; its path comes from the config and
    /// is shown in logs only), with any shapes a capture cut adds.
    Archive,
    /// A capture cut alone ([`Rooms::read`]).
    Capture,
    /// trvd's own rooms ([`super::fallback`]).
    Fallback,
}

/// The start family of each run mode, by name.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Starts {
    pub public: String,
    pub private: String,
    pub challenge: String,
}

/// The families one biome's tiers draw from: the archive's `delve_*` rooms for most biomes,
/// `castle_*` for CastleCatastra, `depths_*` for TheDepths.
#[derive(Debug)]
pub struct RoomSet {
    /// Its key (rooms.yaml).
    pub key: String,
    /// The biomes whose tiers stand on it; empty for the default set.
    pub biomes: Vec<String>,
    /// The walk's down weight on it, in place of ground.yaml's (0 a flat walk).
    pub down: Option<f64>,
    /// Its starts; `None` for ground.yaml's `start_variant`.
    pub starts: Option<Starts>,
    templates: Vec<Arc<Template>>,
}

impl RoomSet {
    /// A set of `templates`.
    #[must_use]
    pub fn new(key: &str, biomes: Vec<String>, templates: Vec<Arc<Template>>) -> Self {
        Self {
            key: key.to_owned(),
            biomes,
            down: None,
            starts: None,
            templates,
        }
    }

    /// Every family.
    #[must_use]
    pub fn templates(&self) -> &[Arc<Template>] {
        &self.templates
    }

    /// The family called `name`.
    #[must_use]
    pub fn named(&self, name: &str) -> Option<&Arc<Template>> {
        self.templates.iter().find(|t| t.name == name)
    }

    /// The families of `class`, in their order.
    pub fn of_class(&self, class: Class) -> impl Iterator<Item = &Arc<Template>> + '_ {
        self.templates.iter().filter(move |t| t.class == class)
    }

    /// The start of a run of `mode`: its own, else `variant`'s (ground.yaml), else its first.
    #[must_use]
    pub fn start(
        &self,
        mode: crate::DelveKind,
        variant: &super::StartVariant,
    ) -> Option<&Arc<Template>> {
        use crate::DelveKind;
        let name = match (&self.starts, mode) {
            (Some(starts), DelveKind::Public) => &starts.public,
            (Some(starts), DelveKind::Private) => &starts.private,
            (Some(starts), DelveKind::Challenge) => &starts.challenge,
            (None, DelveKind::Public) => &variant.public,
            (None, _) => &variant.private,
        };
        (self.named(name)).or_else(|| self.of_class(Class::Start).next())
    }

    /// Whether a run can be made of them: a start, a lair, a tag-15 anchor in every family, and
    /// every path class.
    pub fn check(&self) -> Result<(), String> {
        for class in [
            Class::Start,
            Class::Lair,
            Class::Straight,
            Class::Turn,
            Class::DownExit,
            Class::DownEntry,
            Class::Shaft,
        ] {
            if self.of_class(class).next().is_none() {
                return Err(format!("{}: no {class:?} family", self.key));
            }
        }
        // One room point (140 of 140 blocks); a room with two (castle_east_west_swirl)
        // has its first.
        if let Some(template) = self
            .templates
            .iter()
            .find(|t| t.class != Class::Other && t.anchors_of(15).next().is_none())
        {
            return Err(format!("{}: no tag-15 anchor", template.name));
        }
        Ok(())
    }
}

/// Where a stamp goes (rooms.yaml `stamps`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Slot {
    /// A tag-9 ceiling-ornament slot: the biome's stalactites in place of the dressing's hangers.
    Hanger,
    /// A plugin slot (`P`): a castle set piece.
    Plugin,
}

/// A stamp's cell: its offset, its (kind, data) (`None` a carve's air) and its body.
pub type StampCell = ([i32; 3], Option<(u16, u32)>, Option<Arc<[u8]>>);

/// A prop of the archive written at a slot: its cells about its origin.
#[derive(Debug)]
pub struct Stamp {
    /// Its file's name.
    pub name: String,
    pub cells: Vec<StampCell>,
    /// The game objects it stands (its kind-5 records): (offset, prefab, quarter turns).
    pub objects: Vec<([i32; 3], String, u8)>,
}

/// The stamps of some biomes at one slot.
#[derive(Debug)]
pub struct StampSet {
    pub biomes: Vec<String>,
    pub slot: Slot,
    /// The stamps, drawn evenly.
    pub stamps: Vec<Arc<Stamp>>,
    /// The kinds that take bit 29 where they are written.
    pub high: Vec<u16>,
}

/// The families a delve's ground draws from: a default set and the biome sets, and the stamps.
#[derive(Debug)]
pub struct Rooms {
    sets: Vec<RoomSet>,
    stamps: Vec<StampSet>,
    source: RoomSource,
}

impl Rooms {
    /// `templates` from `source`, one set for every biome.
    #[must_use]
    pub fn new(templates: Vec<Template>, source: RoomSource) -> Self {
        let templates = templates.into_iter().map(Arc::new).collect();
        Self::of_sets(
            vec![RoomSet::new("default", Vec::new(), templates)],
            Vec::new(),
            source,
        )
    }

    /// `sets`, the first the default, and `stamps`, from `source`.
    #[must_use]
    pub fn of_sets(sets: Vec<RoomSet>, stamps: Vec<StampSet>, source: RoomSource) -> Self {
        Self {
            sets,
            stamps,
            source,
        }
    }

    /// The room folder `dir` (`world.delve_rooms`): its index, then each
    /// family's blueprint.
    pub fn read(dir: &Path) -> Result<Self, String> {
        let index = dir.join(INDEX);
        let text = std::fs::read_to_string(&index).map_err(|error| format!("{INDEX}: {error}"))?;
        let mut templates = Vec::new();
        for (number, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let entry: Entry = serde_json::from_str(line)
                .map_err(|error| format!("{INDEX} line {}: {error}", number + 1))?;
            templates.push(Self::family(dir, entry)?);
        }
        let rooms = Self::new(templates, RoomSource::Capture);
        rooms.check()?;
        Ok(rooms)
    }

    fn family(dir: &Path, entry: Entry) -> Result<Template, String> {
        let name = entry.name;
        let file = format!("{name}.blueprint");
        let bytes = std::fs::read(dir.join(&file)).map_err(|error| format!("{file}: {error}"))?;
        let read = libretrv_content::blueprint::decode(&bytes)
            .map_err(|error| format!("{file}: {error}"))?;
        let mut grid = Grid::new();
        for voxel in &read.voxels {
            if slot(voxel.pos).is_none() {
                return Err(format!("{file}: a cell outside −1..=64"));
            }
            let c = voxel.colour;
            let data = u32::from_be_bytes([voxel.flags, c.r, c.g, c.b]);
            grid.set(voxel.pos, Some((voxel.block_type, data)));
        }
        let faces = entry
            .faces
            .chars()
            .map(|letter| Face::of_letter(letter).ok_or_else(|| format!("{name}: face {letter}")))
            .collect::<Result<Vec<_>, _>>()?;
        let anchors = entry
            .anchors
            .iter()
            .map(|&[tag, x, y, z]| {
                u8::try_from(tag)
                    .map(|tag| (tag, [x, y, z]))
                    .map_err(|_| format!("{name}: anchor tag {tag}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let class = Class::of_name(&entry.class);
        grid.freeze(name, class, faces, entry.instances.max(1), anchors)
    }

    /// Whether a run can be made of every set ([`RoomSet::check`]).
    pub fn check(&self) -> Result<(), String> {
        if self.sets.is_empty() {
            return Err("no room set".to_owned());
        }
        self.sets.iter().try_for_each(RoomSet::check)
    }

    /// Where they came from.
    #[must_use]
    pub fn source(&self) -> &RoomSource {
        &self.source
    }

    #[must_use]
    pub fn default_set(&self) -> &RoomSet {
        &self.sets[0]
    }

    /// Every set, the default first.
    #[must_use]
    pub fn sets(&self) -> &[RoomSet] {
        &self.sets
    }

    /// The set of `biome`'s tiers: the one naming it, else the default.
    #[must_use]
    pub fn set_for(&self, biome: &str) -> &RoomSet {
        (self.sets.iter())
            .find(|set| set.biomes.iter().any(|b| b == biome))
            .unwrap_or(&self.sets[0])
    }

    /// The stamps of `biome` at `slot` (none for most).
    #[must_use]
    pub fn stamps(&self, biome: &str, slot: Slot) -> &[Arc<Stamp>] {
        (self.stamps.iter())
            .find(|set| set.slot == slot && set.biomes.iter().any(|b| b == biome))
            .map_or(&[], |set| &set.stamps)
    }

    /// The kinds `biome`'s stamps at `slot` write with bit 29.
    #[must_use]
    pub fn high_kinds(&self, biome: &str, slot: Slot) -> &[u16] {
        (self.stamps.iter())
            .find(|set| set.slot == slot && set.biomes.iter().any(|b| b == biome))
            .map_or(&[], |set| &set.high)
    }

    /// Every stamp set.
    #[must_use]
    pub fn stamp_sets(&self) -> &[StampSet] {
        &self.stamps
    }

    /// The default set's families.
    #[must_use]
    pub fn templates(&self) -> &[Arc<Template>] {
        self.default_set().templates()
    }

    /// The default set's family called `name`.
    #[must_use]
    pub fn named(&self, name: &str) -> Option<&Arc<Template>> {
        self.default_set().named(name)
    }

    /// The default set's families of `class`, in their order.
    pub fn of_class(&self, class: Class) -> impl Iterator<Item = &Arc<Template>> + '_ {
        self.default_set().of_class(class)
    }

    /// Adds `extra`'s families to the default set where none of the archive's rooms has their
    /// shape (`shapes`: each archive room's anchors, its frame). Returns how many it added and
    /// the names of the ones it left out. A capture adds only what the archive lacks, never in
    /// place of one of its rooms.
    pub fn add_missing(
        &mut self,
        extra: &Rooms,
        shapes: &[Vec<(u8, [i32; 3])>],
    ) -> (usize, Vec<String>) {
        let mut added = 0;
        let mut left = Vec::new();
        for template in extra.templates() {
            if shapes
                .iter()
                .any(|shape| same_shape(&template.anchors, shape))
            {
                left.push(template.name.clone());
            } else {
                self.sets[0].templates.push(Arc::clone(template));
                added += 1;
            }
        }
        (added, left)
    }
}

/// Whether the anchors `a` are those of `b` under one of the 8 orientations (as sets).
#[must_use]
pub fn same_shape(a: &[(u8, [i32; 3])], b: &[(u8, [i32; 3])]) -> bool {
    orient_onto(a, b).is_some()
}

/// The orientation that places the anchors `b` on `a` (as sets), if one does.
#[must_use]
pub fn orient_onto(a: &[(u8, [i32; 3])], b: &[(u8, [i32; 3])]) -> Option<Orient> {
    if a.len() != b.len() || a.is_empty() {
        return None;
    }
    let mut want = a.to_vec();
    want.sort_unstable();
    Orient::ALL.into_iter().find(|&o| {
        let mut placed: Vec<(u8, [i32; 3])> = b.iter().map(|&(tag, p)| (tag, o.place(p))).collect();
        placed.sort_unstable();
        placed == want
    })
}
