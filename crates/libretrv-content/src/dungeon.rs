//! Dungeon kits: a `.dungeon` file and the piece blueprints beside it.
//!
//! ```text
//! <folder>/<any>.dungeon   INI: [Dungeon] Type = Dungeon | Lair; [<piece section>] Blueprint, Quantity, Weight
//! <folder>/<name>.blueprint  a piece: kiwib v5 voxels, with the special blocks below
//! ```
//!
//! A piece's special blocks (the client's generator). A plug (type [`PLUG`]) joins the piece to a
//! socket (type [`SOCKET`]) of another one with the same number. A tag (type [`TAG`] or
//! [`TAG_OTHER`]) marks a gameplay spot or, numbered 5 or 6, a collision volume. A carve (type
//! [`CARVE`]) is air the piece cuts. Each one's number is its colour's blue byte and its quarter
//! turn bits 3 and 4 of the fourth byte ([`Joint`]). Every other voxel is the piece's own block,
//! and an entity record standing on it is its block entity. The exception is an anchor of a kind
//! trvd leaves out ([`LEFT_OUT_ANCHORS`]), with a switchable portal's kept aside ([`PieceSwitch`]).
//! A record that names a prefab and stands on no cell kept is an object the piece places
//! ([`PieceObject`]).
//!
//! A lone blueprint holding a plug 0 is a one-piece lair kit ([`load_lairs`]), a folder without a
//! `.dungeon` file a kit rooted at a named piece ([`load_rooted`]), and a `blueprints/poi` layout
//! an archive of kits ([`load_archive`]). The files are untrusted data: every read is bounded
//! ([`KitLimits`]), only regular files directly in the folder are read, and a malformed file is an
//! error, never a panic. A kit holds its pieces' shapes ([`PieceShape`]), not their cells, which
//! [`load_piece_cells`] reads again when a placed dungeon needs them.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use thiserror::Error;

use crate::blueprint::{self, Blueprint, BlueprintEntity, BlueprintError, BoundingBox};
use crate::share::share_out;

/// A plug: the cell where a piece joins a socket of its number.
pub const PLUG: u16 = 57;
/// A socket: where a piece whose plug has its number joins.
pub const SOCKET: u16 = 58;
/// A tag: a gameplay spot (an enemy, the boss, the completion portal...) or a collision volume.
pub const TAG: u16 = 38;
/// The other type the client's generator reads tags of (`FUN_1407e5180`: 37 and 38).
pub const TAG_OTHER: u16 = 37;
/// The tag of a small collision volume, and its radius (`FUN_1407e5180`).
pub const COLLISION_SMALL: (u8, i32) = (5, 2);
/// The tag of a large collision volume, and its radius.
pub const COLLISION_LARGE: (u8, i32) = (6, 9);
/// A collision volume's height from its tag's cell up (`FUN_1407e54e0`).
pub const COLLISION_HEIGHT: i32 = 8;
/// A carve: air the piece cuts out of what lies there.
pub const CARVE: u16 = 39;
/// The trap block types, spikes (150) to the air current source (158) (the client's block
/// registrations).
pub const TRAP_KINDS: std::ops::RangeInclusive<u16> = 150..=158;

/// The anchor kinds a piece leaves out, cell and record together. They are the game-object block
/// (5) and the chest (61), whose records name stations and NPCs. They also include the sign (7),
/// kind 76, the switchable portal (77), whose records hold two sections, the LED (94) and the
/// matchmaker (177), whose record names the hub's Delve Gateway. Until
/// a capture shows them drawn, the unnamed kinds 66, 72 and 82 are left out too. They collide, and
/// a cell the client drew nothing for would be an invisible wall.
pub const LEFT_OUT_ANCHORS: [u16; 10] = [5, 7, 61, 66, 72, 76, 77, 82, 94, MATCHMAKER];

/// The anchor kind whose object spawns in the cell above it.
pub const STANDING_ANCHOR: u16 = 76;

/// The switchable portal (the exe's block 77, `$Block_Portal_Switchable_name`): the Shadow
/// Tower's stations and next portals.
pub const SWITCHABLE_PORTAL: u16 = 77;

/// The matchmaker (the exe's block 177): the hub kits' public Delve Gateway.
pub const MATCHMAKER: u16 = 177;

/// What a kit's reading may take, each well above the kits seen (largest piece
/// 127 * 182 * 126, at most a few hundred piece sections a kit).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KitLimits {
    /// The largest `.dungeon` file.
    pub max_kit_bytes: u64,
    /// The most piece sections a kit names.
    pub max_pieces: usize,
    /// The largest piece file.
    pub max_blueprint_bytes: u64,
    /// The most voxels a piece holds.
    pub max_piece_voxels: usize,
    /// The largest extent of a piece on any axis.
    pub max_piece_extent: u64,
    /// The most kit folders under a root.
    pub max_kits: usize,
    /// The most folders an archive's walk sees ([`load_archive`]).
    pub max_dirs: usize,
}

impl KitLimits {
    /// The limits trvd reads kits with.
    pub const DEFAULT: Self = Self {
        max_kit_bytes: 256 * 1024,
        max_pieces: 1_024,
        max_blueprint_bytes: 16 * 1024 * 1024,
        max_piece_voxels: 4_000_000,
        max_piece_extent: 256,
        max_kits: 4_096,
        max_dirs: 16_384,
    };
}

/// The head of a section that is no piece, whatever it names. The sixth section of thor_crypt,
/// headed `[Peice6]`, names `thor_crypt_boss_room2`, which its folder lacks. The official server's
/// thor_crypts all placed `thor_crypt_boss_room`. No other kit of the archive heads one so.
pub const MISSPELT_PIECE: &str = "Peice";

/// A piece section's uses when its `Quantity` is absent (`FUN_140528640`) or not a whole
/// number (until `FUN_140a00e40`, which converts the value, is read).
pub const DEFAULT_QUANTITY: u32 = 100;

/// The longest kit name trvd takes: the store keeps placed kits' names of 1 to 64 bytes.
pub const NAME_MAX: usize = 64;

/// The folder levels under an archive's root its walk reaches ([`load_archive`]): `lair`,
/// `luminopolis`, `combat`, `blimp`.
pub const ARCHIVE_DEPTH: usize = 4;

/// Why a kit could not be read.
#[derive(Debug, Error)]
pub enum KitError {
    /// A file could not be read.
    #[error("{path}: {source}")]
    Io {
        /// The file.
        path: PathBuf,
        /// The failure.
        source: std::io::Error,
    },
    /// The folder holds no `.dungeon` file.
    #[error("no .dungeon file")]
    NoKitFile,
    /// A file is over its limit.
    #[error("{what} over its limit ({size} > {limit})")]
    TooLarge {
        what: &'static str,
        size: u64,
        limit: u64,
    },
    /// The `.dungeon` file is not text the reader takes.
    #[error("line {line}: {reason}")]
    Syntax {
        /// The line, from 1.
        line: usize,
        /// Why.
        reason: &'static str,
    },
    /// A piece file does not decode.
    #[error("piece {name}: {source}")]
    Blueprint {
        /// The piece.
        name: String,
        /// The failure.
        source: BlueprintError,
    },
    /// A piece holds no plug, so nothing can join it.
    #[error("piece {0} has no plug")]
    NoPlug(String),
    /// No piece of the kit has a plug of number 0, so the kit has no root.
    #[error("no piece with plug 0")]
    NoRoot,
    /// A kit's name is not 1 to [`NAME_MAX`] bytes of printable ASCII without spaces, its
    /// folder's is not UTF-8, or another kit of the archive took it.
    #[error("a kit name trvd does not take: {0:?}")]
    Name(String),
}

/// The `.dungeon` file: the kit's type and its piece sections.
#[derive(Debug, Clone, PartialEq)]
pub struct KitFile {
    /// `[Dungeon] Type`, as written.
    pub kind: Option<String>,
    /// The piece sections in file order.
    pub pieces: Vec<KitEntry>,
}

/// One piece section.
#[derive(Debug, Clone, PartialEq)]
pub struct KitEntry {
    pub section: String,
    /// `Blueprint`: the piece file's name without `.blueprint`.
    pub blueprint: String,
    /// `Quantity`: how often the piece may be used; `None` when absent or not a whole number.
    pub quantity: Option<u32>,
    /// `Weight`, 1 when absent or not a finite number at least 0 (the client's default is
    /// Unknown).
    pub weight: f32,
}

/// Reads a `.dungeon` file: `[section]` lines and `key = value` lines, keys without regard to
/// case, `;` and `#` comments. A section that names no blueprint is no piece, nor is one headed
/// [`MISSPELT_PIECE`]; `[Dungeon]` holds the type.
pub fn parse_kit(text: &str, limits: &KitLimits) -> Result<KitFile, KitError> {
    let mut kind = None;
    let mut sections: Vec<(String, BTreeMap<String, String>)> = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            let name = rest.strip_suffix(']').ok_or(KitError::Syntax {
                line: index + 1,
                reason: "a section without its ]",
            })?;
            if sections.len() >= limits.max_pieces {
                return Err(KitError::TooLarge {
                    what: "piece sections",
                    size: sections.len() as u64 + 1,
                    limit: limits.max_pieces as u64,
                });
            }
            sections.push((name.trim().to_owned(), BTreeMap::new()));
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(KitError::Syntax {
                line: index + 1,
                reason: "neither a section nor key = value",
            });
        };
        let Some((_, keys)) = sections.last_mut() else {
            return Err(KitError::Syntax {
                line: index + 1,
                reason: "a key before any section",
            });
        };
        keys.insert(key.trim().to_ascii_lowercase(), value.trim().to_owned());
    }
    let mut pieces = Vec::new();
    for (section, keys) in sections {
        if section.eq_ignore_ascii_case("dungeon") {
            kind = keys.get("type").cloned();
            continue;
        }
        let misspelt = section.get(..MISSPELT_PIECE.len());
        if misspelt.is_some_and(|head| head.eq_ignore_ascii_case(MISSPELT_PIECE)) {
            continue;
        }
        let Some(blueprint) = keys.get("blueprint").filter(|name| !name.is_empty()) else {
            continue;
        };
        let quantity = keys.get("quantity").and_then(|q| q.parse::<u32>().ok());
        let weight = keys
            .get("weight")
            .and_then(|w| w.parse::<f32>().ok())
            .filter(|w| w.is_finite() && *w >= 0.0)
            .unwrap_or(1.0);
        pieces.push(KitEntry {
            section,
            blueprint: blueprint.clone(),
            quantity,
            weight,
        });
    }
    Ok(KitFile { kind, pieces })
}

/// A plug, socket or tag: its number, its quarter turn and its cell in the piece.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Joint {
    /// The colour's blue byte.
    pub number: u8,
    /// Bits 3 and 4 of the fourth byte: quarter turns, 0 to 3.
    pub turns: u8,
    /// The cell, in the piece's own coordinates.
    pub pos: [i32; 3],
}

/// A piece's shape: what the assembler needs, without the cells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PieceShape {
    /// The piece file's name without `.blueprint`, lower case.
    pub name: String,
    /// The file it was read from.
    pub path: PathBuf,
    /// The plug (the first, where a piece has two).
    pub plug: Joint,
    /// The sockets, in file order.
    pub sockets: Vec<Joint>,
    /// The tags, in file order.
    pub tags: Vec<Joint>,
    /// The box of its cells, carves and tags.
    pub bounds: BoundingBox,
    /// Its collision volumes: the cell of a tag [`COLLISION_SMALL`] or [`COLLISION_LARGE`] and the
    /// radius; each covers `x +/- r`, `z +/- r` and [`COLLISION_HEIGHT`] cells from `y` up.
    pub collisions: Vec<([i32; 3], i32)>,
    /// How many cells it writes.
    pub cells: usize,
}

/// A cell a piece writes: its block type and its colour as the column's data, red the high byte
/// (as `crate`'s decorations write theirs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PieceCell {
    /// The cell, in the piece's own coordinates.
    pub pos: [i32; 3],
    /// The voxel's type.
    pub kind: u16,
    /// `0xRRGGBB`, and the fourth byte's bits 0 to 4 in bits 24 to 28, its quarter turn in 27
    /// and 28. That's how the official map's cells hold them.
    pub data: u32,
}

/// An object a piece places: an entity record that names a prefab, on its anchor's cell, turned
/// by the anchor's `w` bits 3 and 4 ([`blueprint::anchor_object_turns`] reads them as a facing).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PieceObject {
    /// The cell it is born in, in the piece's own coordinates: its anchor's, the one over it for
    /// an anchor of kind [`STANDING_ANCHOR`].
    pub pos: [i32; 3],
    /// The prefab ([`blueprint::BlueprintEntity::prefab_path`]).
    pub prefab: String,
    /// Its anchor's quarter-turn bits, as the blueprint holds them.
    pub turns: u8,
    /// Its anchor's tilt, the three bits under them.
    pub tilt: u8,
}

/// A switchable portal's anchor, which a piece leaves out and keeps aside: its cell, colour and
/// turn as [`PieceCell`] holds them, and its record. The record's first section names the open
/// prefab and the base item, its second the closed prefab (the exe's record of block 77).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PieceSwitch {
    pub cell: PieceCell,
    pub record: Vec<u8>,
}

impl PieceSwitch {
    /// The closed prefab: the record's second section's field 0.
    #[must_use]
    pub fn closed(&self) -> Option<&str> {
        let record = crate::binfab::parse_sections(&self.record);
        let closed = record.sections.get(1)?.str(0);
        closed.filter(|path| !path.is_empty())
    }
}

/// A piece's cells, carves and objects.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PieceCells {
    /// The blocks it writes.
    pub cells: Vec<PieceCell>,
    /// The air it cuts.
    pub carves: Vec<[i32; 3]>,
    /// The entity records its cells carry, by cell: each one's block entity body.
    pub records: BTreeMap<[i32; 3], Vec<u8>>,
    pub objects: Vec<PieceObject>,
    /// Its switchable portals' anchors, left out of its cells.
    pub switches: Vec<PieceSwitch>,
}

fn joint(voxel: &blueprint::Voxel) -> Joint {
    Joint {
        number: voxel.colour.b,
        turns: (voxel.flags >> 3) & 3,
        pos: voxel.pos,
    }
}

/// A blueprint's records by place. A walk over its voxels, which are in the same order, passes
/// each record once.
struct Records<'a> {
    /// By (y, z, x), the voxels' order in a file.
    by: Vec<([i32; 3], &'a [u8])>,
    /// How many lie before the voxel asked for last.
    at: usize,
}

impl<'a> Records<'a> {
    fn of(entities: &'a [BlueprintEntity]) -> Self {
        let records = entities.iter().rev();
        let mut by: Vec<_> = (records.map(|e| (Self::key(e.pos), e.data.as_slice()))).collect();
        // Of two at one place the later in the file stands.
        by.sort_by_key(|&(key, _)| key);
        by.dedup_by_key(|&mut (key, _)| key);
        Self { by, at: 0 }
    }

    fn key([x, y, z]: [i32; 3]) -> [i32; 3] {
        [y, z, x]
    }

    /// The record on the cell `pos`.
    fn on(&mut self, pos: [i32; 3]) -> Option<&'a [u8]> {
        let key = Self::key(pos);
        if self.at > 0 && self.by[self.at - 1].0 >= key {
            self.at = self.by.partition_point(|&(at, _)| at < key);
        }
        while self.by.get(self.at).is_some_and(|&(at, _)| at < key) {
            self.at += 1;
        }
        let &(at, record) = self.by.get(self.at)?;
        (at == key).then_some(record)
    }
}

/// A piece's cells and carves from its blueprint: every voxel but the special ones and the
/// anchors left out ([`LEFT_OUT_ANCHORS`]), a switchable portal's kept aside. Also its
/// objects, the records that name a prefab and stand on no cell kept.
#[must_use]
pub fn piece_cells(blueprint: &Blueprint) -> PieceCells {
    let mut records = Records::of(&blueprint.entities);
    let mut turns = BTreeMap::new();
    let mut standing = BTreeSet::new();
    let mut out = PieceCells::default();
    for voxel in &blueprint.voxels {
        let record = records.on(voxel.pos);
        let cell = PieceCell {
            pos: voxel.pos,
            kind: voxel.block_type,
            data: u32::from(voxel.flags & 0x1F) << 24
                | u32::from(voxel.colour.r) << 16
                | u32::from(voxel.colour.g) << 8
                | u32::from(voxel.colour.b),
        };
        match voxel.block_type {
            PLUG | SOCKET | TAG | TAG_OTHER => {}
            CARVE => out.carves.push(voxel.pos),
            kind if record.is_some() && LEFT_OUT_ANCHORS.contains(&kind) => {
                turns.insert(voxel.pos, voxel.flags);
                if kind == STANDING_ANCHOR {
                    standing.insert(voxel.pos);
                }
                if let Some(record) = record.filter(|_| kind == SWITCHABLE_PORTAL) {
                    let record = record.to_vec();
                    out.switches.push(PieceSwitch { cell, record });
                }
            }
            _ => {
                if let Some(record) = record {
                    out.records.insert(voxel.pos, record.to_vec());
                }
                out.cells.push(cell);
            }
        }
    }
    // A record kept with its cell is that block's entity, drawn by the client, not an object.
    let kept = &out.records;
    let objects = blueprint
        .entities
        .iter()
        .filter(|entity| !kept.contains_key(&entity.pos))
        .filter_map(|entity| {
            let [x, y, z] = entity.pos;
            let over = i32::from(standing.contains(&entity.pos));
            let flags = turns.get(&entity.pos).copied().unwrap_or(0);
            Some(PieceObject {
                pos: [x, y + over, z],
                prefab: entity.prefab_path()?.to_owned(),
                turns: (flags >> 3) & 3,
                tilt: flags & 7,
            })
        })
        .collect();
    out.objects = objects;
    // The pieces read are kept, millions of cells of them.
    out.cells.shrink_to_fit();
    out.carves.shrink_to_fit();
    out
}

/// A piece's shape from its blueprint.
pub fn piece_shape(name: &str, path: &Path, blueprint: &Blueprint) -> Result<PieceShape, KitError> {
    let mut shaping = Shaping::of(&blueprint.entities);
    for voxel in &blueprint.voxels {
        shaping.take(voxel);
    }
    shaping.shape(name, path)
}

/// A piece's shape in the making: its joints, and the box and the count of what [`piece_cells`]
/// gives, without the cells.
struct Shaping<'a> {
    plug: Option<Joint>,
    sockets: Vec<Joint>,
    tags: Vec<Joint>,
    low: [i32; 3],
    high: [i32; 3],
    cells: usize,
    records: Records<'a>,
}

impl<'a> Shaping<'a> {
    fn of(entities: &'a [BlueprintEntity]) -> Self {
        Self {
            plug: None,
            sockets: Vec::new(),
            tags: Vec::new(),
            low: [i32::MAX; 3],
            high: [i32::MIN; 3],
            cells: 0,
            records: Records::of(entities),
        }
    }

    /// Adds the next voxel.
    fn take(&mut self, voxel: &blueprint::Voxel) {
        match voxel.block_type {
            PLUG if self.plug.is_none() => self.plug = Some(joint(voxel)),
            PLUG => return,
            SOCKET => self.sockets.push(joint(voxel)),
            TAG | TAG_OTHER => self.tags.push(joint(voxel)),
            CARVE => {}
            kind if self.records.on(voxel.pos).is_some() && LEFT_OUT_ANCHORS.contains(&kind) => {
                return;
            }
            _ => self.cells += 1,
        }
        for axis in 0..3 {
            self.low[axis] = self.low[axis].min(voxel.pos[axis]);
            self.high[axis] = self.high[axis].max(voxel.pos[axis]);
        }
    }

    /// The shape of the voxels taken.
    fn shape(self, name: &str, path: &Path) -> Result<PieceShape, KitError> {
        let plug = (self.plug).ok_or_else(|| KitError::NoPlug(name.to_owned()))?;
        let collisions = (self.tags.iter())
            .filter_map(|tag| match tag.number {
                n if n == COLLISION_SMALL.0 => Some((tag.pos, COLLISION_SMALL.1)),
                n if n == COLLISION_LARGE.0 => Some((tag.pos, COLLISION_LARGE.1)),
                _ => None,
            })
            .collect();
        Ok(PieceShape {
            name: name.to_owned(),
            path: path.to_owned(),
            plug,
            sockets: self.sockets,
            tags: self.tags,
            bounds: BoundingBox {
                min: self.low,
                max: self.high,
            },
            collisions,
            cells: self.cells,
        })
    }
}

/// A kit's type, one of the two the client's generator uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum KitKind {
    /// `Lair`: 42 * 96 * 42.
    Lair,
    /// `Dungeon`, and the client's default: 128 * 256 * 128.
    Dungeon,
}

impl KitKind {
    /// The kind a `Type` names, the client's way: `lair` without regard to case is a lair, any other
    /// value or none a dungeon.
    #[must_use]
    pub fn of(kind: Option<&str>) -> Self {
        match kind {
            Some(kind) if kind.trim().eq_ignore_ascii_case("lair") => Self::Lair,
            _ => Self::Dungeon,
        }
    }
}

/// A piece of a kit, with its section's use limit and weight.
#[derive(Debug, Clone, PartialEq)]
pub struct KitPiece {
    /// The piece.
    pub shape: Arc<PieceShape>,
    /// How often it may be used ([`DEFAULT_QUANTITY`] when the section gives no whole number).
    pub quantity: u32,
    pub weight: f32,
}

/// A kit: its name (the folder's), its type and its pieces.
#[derive(Debug, Clone, PartialEq)]
pub struct Kit {
    /// The folder's name, lower case.
    pub name: String,
    /// Its type.
    pub kind: KitKind,
    /// Its pieces in the file's order; a piece two sections name is shared.
    pub pieces: Vec<KitPiece>,
    /// The bounds its layout keeps within around the root's plug where they are its own, not its
    /// type's ([`load_lairs`]: a lair's own box under every quarter turn).
    pub bounds: Option<BoundingBox>,
    /// Sections whose piece could not be read, with why (the kit goes on without them).
    pub skipped: Vec<(String, String)>,
    /// Its folder's path under the root a walk read it from, in lower case with `/` between the
    /// parts (`giantlands/larvaeparty`, `lair/candy/cookie`); empty for a kit read alone.
    pub folder: String,
    /// A lair cut from a captured official world ([`load_lairs`]): its air under the floor is all
    /// carves already.
    pub captured: bool,
}

fn read_bounded(path: &Path, limit: u64, what: &'static str) -> Result<Vec<u8>, KitError> {
    let io = |source| KitError::Io {
        path: path.to_owned(),
        source,
    };
    let meta = fs::symlink_metadata(path).map_err(io)?;
    if !meta.file_type().is_file() {
        return Err(io(std::io::Error::other("not a regular file")));
    }
    if meta.len() > limit {
        return Err(KitError::TooLarge {
            what,
            size: meta.len(),
            limit,
        });
    }
    let mut data = Vec::new();
    fs::File::open(path)
        .map_err(io)?
        .take(limit + 1)
        .read_to_end(&mut data)
        .map_err(io)?;
    if data.len() as u64 > limit {
        return Err(KitError::TooLarge {
            what,
            size: data.len() as u64,
            limit,
        });
    }
    Ok(data)
}

/// The kits a walk read, and the folders or files it could not read, with why.
type KitsRead = (Vec<Kit>, Vec<(PathBuf, KitError)>);

/// A folder's regular files, by lower-case name.
type Files = BTreeMap<String, PathBuf>;

/// The regular files directly in `folder`, by lower-case name.
fn files_in(folder: &Path) -> Result<Files, KitError> {
    let io = |source| KitError::Io {
        path: folder.to_owned(),
        source,
    };
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(folder).map_err(io)? {
        let entry = entry.map_err(io)?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if entry.file_type().map_err(io)?.is_file() {
            files.insert(name.to_ascii_lowercase(), entry.path());
        }
    }
    Ok(files)
}

/// Reads a blueprint within the limits.
fn read_blueprint(path: &Path, name: &str, limits: &KitLimits) -> Result<Blueprint, KitError> {
    let data = read_bounded(path, limits.max_blueprint_bytes, "piece file")?;
    let blueprint = blueprint::decode(&data).map_err(|source| KitError::Blueprint {
        name: name.to_owned(),
        source,
    })?;
    check_size(blueprint.voxels.len(), blueprint.bounds, limits)?;
    Ok(blueprint)
}

/// [`KitError::TooLarge`] for a piece of `voxels` voxels in `bounds` past `limits`.
fn check_size(
    voxels: usize,
    bounds: Option<BoundingBox>,
    limits: &KitLimits,
) -> Result<(), KitError> {
    if voxels > limits.max_piece_voxels {
        return Err(KitError::TooLarge {
            what: "piece voxels",
            size: voxels as u64,
            limit: limits.max_piece_voxels as u64,
        });
    }
    let longest = bounds.map_or(0, |bounds| bounds.size().into_iter().max().unwrap_or(0));
    if longest > limits.max_piece_extent {
        return Err(KitError::TooLarge {
            what: "piece extent",
            size: longest,
            limit: limits.max_piece_extent,
        });
    }
    Ok(())
}

/// The [`piece_shape`] of the blueprint file at `path`, its voxels walked and not kept.
fn read_shape(path: &Path, name: &str, limits: &KitLimits) -> Result<PieceShape, KitError> {
    let data = read_bounded(path, limits.max_blueprint_bytes, "piece file")?;
    let unread = |source| KitError::Blueprint {
        name: name.to_owned(),
        source,
    };
    if blueprint::version(&data).map_err(unread)? != 5 {
        return piece_shape(name, path, &read_blueprint(path, name, limits)?);
    }
    let payload = blueprint::v5_payload(&data).map_err(unread)?;
    let Some(packed) = blueprint::Packed::read(&payload).map_err(unread)? else {
        return Err(KitError::NoPlug(name.to_owned()));
    };
    check_size(packed.len(), Some(packed.bounds), limits)?;
    let mut shaping = Shaping::of(&packed.entities);
    (packed.walk(|voxel| shaping.take(&voxel))).map_err(unread)?;
    shaping.shape(name, path)
}

/// Reads the kits in `folder`: one per `.dungeon` file, named after the folder, or after the
/// folder and the file where the folder holds several (they share its pieces). A piece that cannot
/// be read is skipped and listed in [`Kit::skipped`].
pub fn load_kit(folder: &Path, limits: &KitLimits) -> Result<Vec<Result<Kit, KitError>>, KitError> {
    let files = files_in(folder)?;
    let kit_files = files
        .keys()
        .filter(|name| name.ends_with(".dungeon"))
        .count();
    if kit_files == 0 {
        return Err(KitError::NoKitFile);
    }
    let folder_name = folder.file_name().unwrap_or_default();
    let Some(folder_name) = folder_name.to_str() else {
        return Err(KitError::Name(folder_name.to_string_lossy().into_owned()));
    };
    let several = kit_files > 1;
    Ok(read_kits(
        &folder_name.to_ascii_lowercase(),
        &files,
        several,
        limits,
    ))
}

/// The kits of the `.dungeon` files among `files`, named `base`, or `base/<stem>` where `stems`
/// says so; they share the folder's pieces.
fn read_kits(
    base: &str,
    files: &Files,
    stems: bool,
    limits: &KitLimits,
) -> Vec<Result<Kit, KitError>> {
    let mut shapes: BTreeMap<String, Result<Arc<PieceShape>, String>> = BTreeMap::new();
    files
        .iter()
        .filter_map(|(file_name, path)| Some((file_name.strip_suffix(".dungeon")?, path)))
        .map(|(stem, kit_path)| {
            let name = if stems {
                format!("{base}/{stem}")
            } else {
                base.to_owned()
            };
            read_kit(name, kit_path, files, &mut shapes, limits)
        })
        .collect()
}

fn read_kit(
    name: String,
    kit_path: &Path,
    files: &Files,
    shapes: &mut BTreeMap<String, Result<Arc<PieceShape>, String>>,
    limits: &KitLimits,
) -> Result<Kit, KitError> {
    if name.is_empty() || name.len() > NAME_MAX || !name.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(KitError::Name(name));
    }
    let text = read_bounded(kit_path, limits.max_kit_bytes, "kit file")?;
    let file = parse_kit(&String::from_utf8_lossy(&text), limits)?;
    let mut pieces = Vec::new();
    let mut skipped = Vec::new();
    for entry in &file.pieces {
        let piece = entry.blueprint.to_ascii_lowercase();
        let shape = shapes
            .entry(piece.clone())
            .or_insert_with(|| read_piece(files, &piece, limits))
            .clone();
        match shape {
            Ok(shape) => pieces.push(KitPiece {
                shape,
                quantity: entry.quantity.unwrap_or(DEFAULT_QUANTITY),
                weight: entry.weight,
            }),
            Err(why) => skipped.push((entry.section.clone(), why)),
        }
    }
    if !pieces.iter().any(|piece| piece.shape.plug.number == 0) {
        return Err(KitError::NoRoot);
    }
    Ok(Kit {
        name,
        kind: KitKind::of(file.kind.as_deref()),
        pieces,
        bounds: None,
        skipped,
        folder: String::new(),
        captured: false,
    })
}

/// The shape of the piece `piece` (a lower-case name without `.blueprint`) among `files`, or why
/// it does not read.
fn read_piece(files: &Files, piece: &str, limits: &KitLimits) -> Result<Arc<PieceShape>, String> {
    let file_name = format!("{piece}.blueprint");
    let path = files
        .get(&file_name)
        .ok_or_else(|| format!("no file {file_name}"))?;
    read_shape(path, piece, limits)
        .map(Arc::new)
        .map_err(|error| error.to_string())
}

/// `kit` with the pieces of `entries`, which its `.dungeon` file leaves out. They're read as its
/// sections would be, from the folder its first piece was read from (the caller's data names
/// them). A piece that doesn't read is listed in [`Kit::skipped`] under its entry's section.
#[must_use]
pub fn with_pieces(mut kit: Kit, entries: &[KitEntry], limits: &KitLimits) -> Kit {
    let folder = kit
        .pieces
        .first()
        .and_then(|piece| piece.shape.path.parent());
    let files = folder.map_or_else(|| Ok(Files::new()), files_in);
    for entry in entries {
        let piece = entry.blueprint.to_ascii_lowercase();
        let shape = match &files {
            _ if kit.pieces.len() >= limits.max_pieces => Err("past max_pieces".to_owned()),
            Ok(files) => read_piece(files, &piece, limits),
            Err(error) => Err(error.to_string()),
        };
        match shape {
            Ok(shape) => kit.pieces.push(KitPiece {
                shape,
                quantity: entry.quantity.unwrap_or(DEFAULT_QUANTITY),
                weight: entry.weight,
            }),
            Err(why) => kit.skipped.push((entry.section.clone(), why)),
        }
    }
    kit
}

/// Reads every kit folder under `root` (its subfolders, and theirs, at most two levels down), in
/// name order. Folders that hold no `.dungeon` file are passed over; a kit that cannot be read is
/// returned with why.
pub fn load_kits(root: &Path, limits: &KitLimits) -> Result<KitsRead, KitError> {
    let mut folders = Vec::new();
    let mut walk = vec![(root.to_owned(), 0u8)];
    while let Some((folder, depth)) = walk.pop() {
        let io = |source| KitError::Io {
            path: folder.clone(),
            source,
        };
        for entry in fs::read_dir(&folder).map_err(io)? {
            let entry = entry.map_err(io)?;
            if !entry.file_type().map_err(io)?.is_dir() {
                continue;
            }
            let path = entry.path();
            let holds_kit = files_in(&path)
                .map(|files| files.keys().any(|name| name.ends_with(".dungeon")))
                .unwrap_or(false);
            if holds_kit {
                folders.push(path.clone());
            }
            if depth < 1 {
                walk.push((path, depth + 1));
            }
            if folders.len() > limits.max_kits {
                return Err(KitError::TooLarge {
                    what: "kit folders",
                    size: folders.len() as u64,
                    limit: limits.max_kits as u64,
                });
            }
        }
    }
    folders.sort();
    let mut kits = Vec::new();
    let mut failed = Vec::new();
    let read = share_out(&folders, |folder| load_kit(folder, limits));
    for (folder, read) in folders.into_iter().zip(read) {
        let under = folder.strip_prefix(root).unwrap_or(&folder).iter();
        let under: Vec<String> = under
            .map(|part| part.to_string_lossy().to_ascii_lowercase())
            .collect();
        match read {
            Ok(read) => {
                for kit in read {
                    match kit {
                        Ok(kit) => kits.push(Kit {
                            folder: under.join("/"),
                            ..kit
                        }),
                        Err(error) => failed.push((folder.clone(), error)),
                    }
                }
            }
            Err(error) => failed.push((folder, error)),
        }
    }
    Ok((kits, failed))
}

/// Reads the kits of an archive laid out as the game's `blueprints/poi` folder, untrusted data.
/// It reads those under its folders `kinds` down to [`ARCHIVE_DEPTH`] levels, following no
/// link, in name order. Each is named by its folder's path (and stem where it holds several).
pub fn load_archive(
    root: &Path,
    kinds: &[String],
    limits: &KitLimits,
) -> Result<KitsRead, KitError> {
    let mut failed = Vec::new();
    let mut walk: Vec<(PathBuf, String)> = kinds
        .iter()
        .map(|kind| (root.join(kind), kind.to_ascii_lowercase()))
        .filter(|(path, _)| fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir()))
        .collect();
    let mut seen = walk.len();
    // The kit folders, and the folders above one.
    let (mut folders, mut above) = (Vec::new(), HashSet::new());
    while let Some((folder, name)) = walk.pop() {
        let (inner, files) = match archive_folder(&folder, &name, &mut seen, limits, &mut failed) {
            // A folder below `lair` or `shrine` that cannot be listed is passed over.
            Err(error @ KitError::Io { .. }) if name.contains('/') => {
                failed.push((folder, error));
                continue;
            }
            listed => listed?,
        };
        if name.split('/').count() < ARCHIVE_DEPTH {
            walk.extend(inner);
        }
        let manifests = files
            .keys()
            .filter(|file| file.ends_with(".dungeon"))
            .count();
        if manifests > 0 {
            let mut up = name.as_str();
            while let Some((parent, _)) = up.rsplit_once('/') {
                above.insert(parent.to_owned());
                up = parent;
            }
            folders.push((name, folder, files, manifests));
            if folders.len() > limits.max_kits {
                return Err(KitError::TooLarge {
                    what: "kit folders",
                    size: folders.len() as u64,
                    limit: limits.max_kits as u64,
                });
            }
        }
    }
    folders.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    let read = share_out(&folders, |(base, _, files, manifests)| {
        let stems = *manifests > 1 || above.contains(base);
        read_kits(base, files, stems, limits)
    });
    let (mut kits, mut names) = (Vec::new(), HashSet::new());
    for ((base, folder, ..), read) in folders.into_iter().zip(read) {
        for kit in read {
            match kit {
                Ok(kit) if !names.insert(kit.name.clone()) => {
                    failed.push((folder.clone(), KitError::Name(kit.name)));
                }
                Ok(kit) => kits.push(Kit {
                    folder: base.clone(),
                    ..kit
                }),
                Err(error) => failed.push((folder.clone(), error)),
            }
        }
    }
    Ok((kits, failed))
}

/// The folders directly in the archive's `folder`, named `name`, each named `<name>/<its name>`
/// in lower case, and its files ([`files_in`]'s); a folder whose name is not UTF-8 is refused
/// into `failed`. Each folder counts towards `seen`.
fn archive_folder(
    folder: &Path,
    name: &str,
    seen: &mut usize,
    limits: &KitLimits,
    failed: &mut Vec<(PathBuf, KitError)>,
) -> Result<(Vec<(PathBuf, String)>, Files), KitError> {
    let io = |source| KitError::Io {
        path: folder.to_owned(),
        source,
    };
    let (mut inner, mut files) = (Vec::new(), BTreeMap::new());
    for entry in fs::read_dir(folder).map_err(io)? {
        let entry = entry.map_err(io)?;
        let kind = entry.file_type().map_err(io)?;
        let part = entry.file_name().into_string();
        if kind.is_file() {
            if let Ok(part) = part {
                files.insert(part.to_ascii_lowercase(), entry.path());
            }
            continue;
        }
        if !kind.is_dir() {
            continue;
        }
        *seen += 1;
        if *seen > limits.max_dirs {
            return Err(KitError::TooLarge {
                what: "folders",
                size: *seen as u64,
                limit: limits.max_dirs as u64,
            });
        }
        match part {
            Ok(part) => inner.push((
                entry.path(),
                format!("{name}/{}", part.to_ascii_lowercase()),
            )),
            Err(part) => {
                failed.push((entry.path(), KitError::Name(part.to_string_lossy().into())));
            }
        }
    }
    Ok((inner, files))
}

/// Reads the lone lair blueprints in `folder`, in name order. Each regular file directly in it
/// whose name ends in `.blueprint` and that holds a plug of number 0 is a one-piece lair kit. The
/// kit is named by its stem, in lower case, and held by its own box. A file that cannot be read is
/// returned with why.
pub fn load_lairs(folder: &Path, limits: &KitLimits) -> Result<KitsRead, KitError> {
    let files = files_in(folder)?;
    let lairs: Vec<(&str, &PathBuf)> = files
        .iter()
        .filter_map(|(name, path)| Some((name.strip_suffix(".blueprint")?, path)))
        .collect();
    if lairs.len() > limits.max_kits {
        return Err(KitError::TooLarge {
            what: "lair files",
            size: lairs.len() as u64,
            limit: limits.max_kits as u64,
        });
    }
    let mut kits = Vec::new();
    let mut failed = Vec::new();
    for (name, path) in lairs {
        let shape = read_shape(path, name, limits);
        match shape {
            Ok(shape) if shape.plug.number == 0 => kits.push(lair_kit(shape)),
            Ok(_) => failed.push((path.clone(), KitError::NoRoot)),
            Err(error) => failed.push((path.clone(), error)),
        }
    }
    Ok((kits, failed))
}

/// Reads the lone blueprint at `path` as a one-piece kit, as [`load_lairs`] reads each of its
/// folder's: named by its stem in lower case, held by its own box.
pub fn load_lone(path: &Path, limits: &KitLimits) -> Result<Kit, KitError> {
    let stem = path.file_stem().unwrap_or_default();
    let Some(name) = stem.to_str() else {
        return Err(KitError::Name(stem.to_string_lossy().into_owned()));
    };
    let name = name.to_ascii_lowercase();
    let shape = read_shape(path, &name, limits)?;
    if shape.plug.number != 0 {
        return Err(KitError::NoRoot);
    }
    Ok(lair_kit(shape))
}

/// Reads the lone POI blueprint at `path` as a one-piece kit, as [`load_lone`] does. It is
/// rooted at the blueprint's own origin when it holds no plug. A minigame map has none, and
/// the game stamps it at an offset from that origin.
pub fn load_poi(path: &Path, limits: &KitLimits) -> Result<Kit, KitError> {
    let stem = path.file_stem().unwrap_or_default();
    let Some(name) = stem.to_str() else {
        return Err(KitError::Name(stem.to_string_lossy().into_owned()));
    };
    let name = name.to_ascii_lowercase();
    let mut blueprint = read_blueprint(path, &name, limits)?;
    if !blueprint
        .voxels
        .iter()
        .any(|voxel| voxel.block_type == PLUG)
    {
        let origin = blueprint::Voxel {
            pos: [0, 0, 0],
            block_type: PLUG,
            colour: blueprint::Colour { r: 0, g: 0, b: 0 },
            flags: 0,
        };
        blueprint.voxels.insert(0, origin);
    }
    let shape = piece_shape(&name, path, &blueprint)?;
    if shape.plug.number != 0 {
        return Err(KitError::NoRoot);
    }
    Ok(lair_kit(shape))
}

/// The one-piece lair kit of `shape`, its bounds the piece's box about its plug under every
/// quarter turn.
fn lair_kit(shape: PieceShape) -> Kit {
    let [px, py, pz] = shape.plug.pos;
    let BoundingBox { min, max } = shape.bounds;
    let r = [min[0] - px, max[0] - px, min[2] - pz, max[2] - pz]
        .into_iter()
        .map(i32::abs)
        .max()
        .unwrap_or(0);
    Kit {
        name: shape.name.clone(),
        kind: KitKind::Lair,
        pieces: vec![KitPiece {
            shape: Arc::new(shape),
            quantity: 1,
            weight: 1.0,
        }],
        bounds: Some(BoundingBox {
            min: [-r, min[1] - py, -r],
            max: [r, max[1] - py, r],
        }),
        skipped: Vec::new(),
        folder: String::new(),
        captured: true,
    }
}

/// Reads a folder without a `.dungeon` file as a dungeon kit rooted at its piece `root` (the
/// Shadow Tower boss rooms). Each blueprint directly in it is a piece of one use. Of the pieces
/// with plug 0 only `root` is kept, so the others join on its sockets by plug number.
pub fn load_rooted(folder: &Path, root: &str, limits: &KitLimits) -> Result<Kit, KitError> {
    let files = files_in(folder)?;
    let blueprints: Vec<(&str, &PathBuf)> = files
        .iter()
        .filter_map(|(name, path)| Some((name.strip_suffix(".blueprint")?, path)))
        .collect();
    if blueprints.len() > limits.max_pieces {
        return Err(KitError::TooLarge {
            what: "piece files",
            size: blueprints.len() as u64,
            limit: limits.max_pieces as u64,
        });
    }
    let root = root.to_ascii_lowercase();
    let mut pieces = Vec::new();
    let mut skipped = Vec::new();
    for (name, path) in blueprints {
        let shape = read_shape(path, name, limits);
        match shape {
            Ok(shape) if shape.plug.number == 0 && name != root => {}
            Ok(shape) => pieces.push(KitPiece {
                shape: Arc::new(shape),
                quantity: 1,
                weight: 1.0,
            }),
            Err(error) => skipped.push((name.to_owned(), error.to_string())),
        }
    }
    if !pieces.iter().any(|piece| piece.shape.plug.number == 0) {
        return Err(KitError::NoRoot);
    }
    Ok(Kit {
        name: folder
            .file_name()
            .map(|name| name.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default(),
        kind: KitKind::Dungeon,
        pieces,
        bounds: None,
        skipped,
        folder: String::new(),
        captured: false,
    })
}

/// Reads the blueprints `names` of `folder` (each without `.blueprint`, case ignored) as one
/// dungeon kit, its pieces in the order named, each of one use. The first is the root and must
/// hold plug 0. Unlike [`load_rooted`], no other blueprint of the folder competes.
pub fn load_named(folder: &Path, names: &[String], limits: &KitLimits) -> Result<Kit, KitError> {
    if names.len() > limits.max_pieces {
        return Err(KitError::TooLarge {
            what: "piece files",
            size: names.len() as u64,
            limit: limits.max_pieces as u64,
        });
    }
    let files = files_in(folder)?;
    let mut pieces = Vec::with_capacity(names.len());
    for name in names {
        let name = name.to_ascii_lowercase();
        let Some(path) = files.get(&format!("{name}.blueprint")) else {
            return Err(KitError::Io {
                path: folder.join(format!("{name}.blueprint")),
                source: std::io::Error::from(std::io::ErrorKind::NotFound),
            });
        };
        let blueprint = read_blueprint(path, &name, limits)?;
        pieces.push(KitPiece {
            shape: Arc::new(piece_shape(&name, path, &blueprint)?),
            quantity: 1,
            weight: 1.0,
        });
    }
    if pieces
        .first()
        .is_none_or(|root| root.shape.plug.number != 0)
    {
        return Err(KitError::NoRoot);
    }
    Ok(Kit {
        name: folder
            .file_name()
            .map(|name| name.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default(),
        kind: KitKind::Dungeon,
        pieces,
        bounds: None,
        skipped: Vec::new(),
        folder: String::new(),
        captured: false,
    })
}

/// Reads a piece's cells again from its file (the kit keeps shapes only).
pub fn load_piece_cells(shape: &PieceShape, limits: &KitLimits) -> Result<PieceCells, KitError> {
    let blueprint = read_blueprint(&shape.path, &shape.name, limits)?;
    Ok(piece_cells(&blueprint))
}

#[cfg(test)]
mod tests;
