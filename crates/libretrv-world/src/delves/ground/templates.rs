//! The room templates (D1a): a family's cells in its own frame, the eight orientations that place
//! it, its faces and its slot anchors (gap-1-8 §1-2). They come from the dungeon archive's delve
//! rooms (D1c, `world.dungeon_archive`; [`super::archive`]), in a set per biome, with the shapes a
//! capture cut adds (D1t, `world.delve_rooms`; [`Rooms::read`]), or from the fallback recipes
//! ([`super::fallback`]) when there is no archive.
//!
//! Archive form (build-D1t): `delve-rooms.jsonl`, one [`Entry`] per family, and `{name}.blueprint`
//! (kiwib v5) holding its cells at family-frame cells −1..=64, the kind as the voxel type (0 the
//! cave air it writes), the data word `u32::from_be_bytes([flags, r, g, b])` with bits 27-28
//! cleared. A cell without a voxel is not the template's: the filler shows there.

use std::collections::HashMap;
use std::fmt;
use std::path::Path;
use std::sync::Arc;

use serde::Deserialize;

/// A template's box: 64 cells each way (OBSERVED, gap-1-8 §1).
pub const EDGE: i32 = 64;
/// The region a template writes: its box and a one-cell margin, cells −1..=64 (OBSERVED).
pub const SPAN: i32 = EDGE + 2;
/// Cells of [`SPAN`]³.
const CELLS: usize = (SPAN * SPAN * SPAN) as usize;
/// The index file of the archive (D1t).
pub const INDEX: &str = "delve-rooms.jsonl";

/// A face of a 64³ cell: E x = 63, S z = 63, W x = 0, N z = 0, U y = 63, D y = 0 (D1t).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Deserialize)]
pub enum Face {
    /// +x.
    E,
    /// +z.
    S,
    /// −x.
    W,
    /// −z.
    N,
    /// +y.
    U,
    /// −y.
    D,
}

impl Face {
    /// The four side faces in turning order (one turn moves E → S → W → N).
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

    /// Its letter.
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

    /// Where one quarter turn takes it: E → S → W → N → E; U and D stay.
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

    /// Where the mirror x → 63 − x takes it: E and W swap.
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

    /// The exit code a marker carries in bits 27-28 (gap-2-7 §2.2, OBSERVED 2,599 of 2,599):
    /// +z 0, +x 1, −z 2, −x 3; `None` for U and D.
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

/// One of the 8 orientations that place a family (D1t, gap-1-8 §1): mirror x (x → 63 − x) when
/// o ≥ 4, then o mod 4 quarter turns (x, z) → (63 − z, x).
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

    /// A family-frame cell placed (cells of the margin, −1 and 64, map as any other).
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
    /// cell: a facing turns with its room, mirrored first when the room mirrors. `v` faces the face
    /// [`Face::dir`] gives it (OBSERVED: a wall decor faces away from its wall, gap-2-12 §8), so the
    /// mirror swaps +x and −x (1 and 3) and each of our turns (E → S) takes 1 off.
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

/// What a family is for, by its faces (gap-1-8 §2; D1t's classes).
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
    /// None of these (D1t's `other`); never placed.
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

/// A family's line in the archive's index (D1t's `delve_rooms::Entry`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// `{class}_{nn}`; its file is `{name}.blueprint`.
    pub name: String,
    /// Its class's name.
    pub class: String,
    /// Its open faces in its frame, of `ESWNUD` in that order.
    pub faces: String,
    /// The instances its cells are the majority of: its weight in the draw (ours).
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
    /// Its class.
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
    /// Its plugin slots in its frame and their quarter turns (D1c: the castle rooms' `P` anchors).
    pub plugins: Vec<([i32; 3], u8)>,
    /// Per cell of the region, 0 unwritten, else 1 + its index in `palette`.
    cells: Ids,
    /// The (kind, data) of its written cells.
    palette: Vec<(u16, u32)>,
    /// The block-entity bodies of its cells that carry one, in its frame.
    bodies: HashMap<[i32; 3], Arc<[u8]>>,
}

/// A template's palette ids: a byte a cell, two past 255 pairs.
enum Ids {
    Narrow(Box<[u8]>),
    Wide(Box<[u16]>),
}

impl Ids {
    fn get(&self, i: usize) -> Option<usize> {
        match self {
            Self::Narrow(ids) => ids.get(i).map(|&id| usize::from(id)),
            Self::Wide(ids) => ids.get(i).map(|&id| usize::from(id)),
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

/// The index of family-frame cell `p` in a region, `None` outside −1..=64.
fn slot(p: [i32; 3]) -> Option<usize> {
    let inside = |v: i32| (-1..=EDGE).contains(&v);
    p.iter().all(|&v| inside(v)).then(|| {
        let [x, y, z] = p.map(|v| (v + 1) as usize);
        let span = SPAN as usize;
        (y * span + z) * span + x
    })
}

impl Template {
    /// The (kind, data) the template writes at family-frame cell `p`, `None` where it writes
    /// nothing.
    #[must_use]
    pub fn cell(&self, p: [i32; 3]) -> Option<(u16, u32)> {
        let id = self.cells.get(slot(p)?)?;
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
    ///
    /// # Errors
    ///
    /// When it holds more than 65,535 different (kind, data) pairs.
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
        for cell in self.cells {
            let id = match cell {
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
        // A byte a cell while the palette fits one (every room but the richest lairs).
        let cells = match cells
            .iter()
            .map(|&id| u8::try_from(id))
            .collect::<Result<Vec<_>, _>>()
        {
            Ok(narrow) => Ids::Narrow(narrow.into_boxed_slice()),
            Err(_) => Ids::Wide(cells.into_boxed_slice()),
        };
        let mut template = Template {
            name,
            class,
            faces,
            weight,
            anchors,
            chevron: None,
            plugins: self.plugins,
            cells,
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
    /// The dungeon archive's delve rooms ([`super::archive`]; its path is the owner's: shown in
    /// logs only), with any shapes a capture cut adds.
    Archive,
    /// A capture cut alone (D1t, [`Rooms::read`]).
    Capture,
    /// trvd's own rooms ([`super::fallback`]).
    Fallback,
}

/// The start family of each run mode, by name.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Starts {
    pub public: String,
    pub private: String,
    pub challenge: String,
}

/// The families one biome's tiers draw from (D1c): the archive's `delve_*` rooms for most biomes,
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
    ///
    /// # Errors
    ///
    /// The first class missing, or a family without its room point.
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
        // One room point (OBSERVED 140 of 140 blocks); a room with two (castle_east_west_swirl)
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
    /// A tag-9 ceiling-ornament slot: the biome's stalactites in place of D1b's hangers.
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
    /// Its cells.
    pub cells: Vec<StampCell>,
    /// The game objects it stands (its kind-5 records): (offset, prefab, quarter turns).
    pub objects: Vec<([i32; 3], String, u8)>,
}

/// The stamps of some biomes at one slot.
#[derive(Debug)]
pub struct StampSet {
    /// The biomes.
    pub biomes: Vec<String>,
    /// The slot.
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

    /// The capture cut in `dir` (D1t's form, `world.delve_rooms`): its index, then each family's
    /// blueprint.
    ///
    /// # Errors
    ///
    /// A line, a blueprint or a face that does not read, a cell outside the region, or a cut
    /// without the classes a run needs (a start, a lair, and the path classes).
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

    /// One family of the archive.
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
    ///
    /// # Errors
    ///
    /// The first set's error.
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

    /// The default set.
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
    /// shape (`shapes`: each archive room's anchors, its frame), and returns how many it added
    /// and the names of the ones it left out (D1c: a capture adds only what the archive lacks,
    /// never in place of one of its rooms).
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
