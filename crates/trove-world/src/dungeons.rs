//! Dungeons (docs/worlds-plan.md step W11, docs/research/w11-dungeons.md): kits of pieces joined
//! plug to socket, assembled by the client's generator's rules and placed in adventure worlds.
//!
//! # The assembler
//!
//! [`assemble`] follows the rules of the generator the client ships (FACT, w11 section 2): the
//! root is a piece whose plug is number 0, its plug at the layout's origin, turned a quarter turn
//! drawn at random; then each socket, depth first, takes a piece whose plug has the socket's number,
//! turned so that its plug faces the way the socket does (`turn = socket's turn + inverse(plug's
//! turn)`) and moved so that its plug cell lies on the socket cell. The candidates of a socket are
//! the pieces with uses left, tried in the order of a random draw times their weight, best first;
//! a piece that has sockets only while the layout holds fewer than [`MAX_PIECES`] pieces; the
//! used-up pieces when none has uses left. A candidate fits when its turned box lies inside the
//! kit type's bounds ([`Bounds::of`]) and none of its collision volumes (its tags 5 and 6, radius 2
//! and 9, 8 cells high; FACT `FUN_1407e5180`, `FUN_1407e54e0`) meets one placed before; every one of
//! its sockets must then take a piece, or it is taken out again and the next candidate tried. After [`MAX_QUERIES`] fit tests the assembly
//! gives up, as the client's does.
//!
//! The draws are ours (splitmix64 of the seed), so a kit and a seed give troved's layout, the same
//! on every run, not the official one.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use trove_content::dungeon::{
    COLLISION_HEIGHT, Joint, Kit, KitKind, KitLimits, PieceCell, PieceCells, PieceShape,
    PieceSwitch, TRAP_KINDS, load_piece_cells,
};

use crate::block_kinds;
use crate::columns::{HARD_PLAZA_KIND, NO_ITEM_CELL_BIT, SOLID_LIGHT};
use crate::error::WorldError;
use crate::geom::BlockPos;
use crate::objects::ObjectSpec;
use crate::worldgen::mix;
use crate::worlds::Biome;

/// The most fit tests an assembly makes (FACT, the client's generator: "too many queries").
pub const MAX_QUERIES: u32 = 5_000;

/// The most pieces a layout takes pieces with sockets up to (ours, the stub's; the client's limit
/// is a field of its generator, UNKNOWN).
pub const MAX_PIECES: usize = 60;

/// A quarter turn about the vertical axis, as the client turns a piece (FACT, `FUN_140918cb0`):
/// one maps `(x, z)` to `(z, -x)`, two to `(-x, -z)`, three to `(-z, x)`.
#[must_use]
pub const fn turn(p: [i32; 3], turns: u8) -> [i32; 3] {
    let [x, y, z] = p;
    match turns & 3 {
        1 => [z, y, -x],
        2 => [-x, y, -z],
        3 => [-z, y, x],
        _ => p,
    }
}

/// The turn that undoes `turns` (FACT, `FUN_140918770`).
#[must_use]
pub const fn inverse(turns: u8) -> u8 {
    (4 - (turns & 3)) & 3
}

/// A kit type's bounds around the root's plug, both corners inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    /// The lowest cell.
    pub min: [i32; 3],
    /// The highest cell.
    pub max: [i32; 3],
}

impl Bounds {
    /// A lair: 42 × 96 × 42, 21 either side, 32 down and 64 up (FACT, `FUN_140529ee0`). A dungeon:
    /// 128 × 256 × 128 (FACT), its root's plug at the middle of its floor plan, 64 either side
    /// inclusive, and 96 above its bottom (ours: where the client puts the anchor in that box is
    /// UNKNOWN; the owner's kits reach 71 below their root's plug).
    #[must_use]
    pub const fn of(kind: KitKind) -> Self {
        match kind {
            KitKind::Lair => Self {
                min: [-21, -32, -21],
                max: [21, 64, 21],
            },
            KitKind::Dungeon => Self {
                min: [-64, -96, -64],
                max: [64, 159, 64],
            },
        }
    }

    fn holds(&self, low: [i32; 3], high: [i32; 3]) -> bool {
        (0..3).all(|a| low[a] >= self.min[a] && high[a] <= self.max[a])
    }
}

/// Where a piece's cells come from when a layout needs them.
pub trait PieceSource: Send + Sync {
    /// The piece's cells.
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidContent`] when they cannot be read.
    fn cells(&self, shape: &PieceShape) -> Result<Arc<PieceCells>, WorldError>;
}

/// Pieces read from their files, kept while their bytes stay under a budget (ours).
#[derive(Debug)]
pub struct FilePieces {
    limits: KitLimits,
    budget: usize,
    cache: Mutex<(HashMap<PathBuf, Arc<PieceCells>>, usize)>,
}

impl FilePieces {
    /// The cells kept at most, in cells (16 bytes each), before the cache starts over (ours).
    pub const BUDGET: usize = 16_000_000;

    /// A source reading within `limits`.
    #[must_use]
    pub fn new(limits: KitLimits) -> Self {
        Self {
            limits,
            budget: Self::BUDGET,
            cache: Mutex::new((HashMap::new(), 0)),
        }
    }
}

impl PieceSource for FilePieces {
    fn cells(&self, shape: &PieceShape) -> Result<Arc<PieceCells>, WorldError> {
        if let Some(cells) = self
            .cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .0
            .get(&shape.path)
        {
            return Ok(Arc::clone(cells));
        }
        let cells = Arc::new(load_piece_cells(shape, &self.limits).map_err(|error| {
            WorldError::InvalidContent(format!("dungeon piece {}: {error}", shape.name))
        })?);
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        let size = cells.cells.len() + cells.carves.len();
        if cache.1 + size > self.budget {
            cache.0.clear();
            cache.1 = 0;
        }
        cache.1 += size;
        cache.0.insert(shape.path.clone(), Arc::clone(&cells));
        Ok(cells)
    }
}

/// Two sources' pieces: the first's, else the second's ([`Kits::join`]); the first's error when
/// neither has them.
struct Joined(Arc<dyn PieceSource>, Arc<dyn PieceSource>);

impl PieceSource for Joined {
    fn cells(&self, shape: &PieceShape) -> Result<Arc<PieceCells>, WorldError> {
        let second = |first| self.1.cells(shape).map_err(|_| first);
        self.0.cells(shape).or_else(second)
    }
}

/// Pieces whose cells are held in memory (troved's own lairs, tests).
#[derive(Debug, Default)]
pub struct MemoryPieces {
    pieces: HashMap<PathBuf, Arc<PieceCells>>,
}

impl MemoryPieces {
    /// A source of no piece.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds the cells of the piece whose shape names `path`.
    pub fn insert(&mut self, path: PathBuf, cells: PieceCells) {
        self.pieces.insert(path, Arc::new(cells));
    }
}

impl PieceSource for MemoryPieces {
    fn cells(&self, shape: &PieceShape) -> Result<Arc<PieceCells>, WorldError> {
        self.pieces.get(&shape.path).cloned().ok_or_else(|| {
            WorldError::InvalidContent(format!("dungeon piece {} not held", shape.name))
        })
    }
}

/// A piece in a layout: which of the kit's pieces, its turn and where its own origin lies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placed {
    /// Its index in [`Kit::pieces`].
    pub piece: usize,
    /// Its quarter turns.
    pub turns: u8,
    /// Where its own origin lies, from the root's plug.
    pub offset: [i32; 3],
}

impl Placed {
    /// Where a cell of the piece lies, from the root's plug.
    #[must_use]
    pub fn at(&self, p: [i32; 3]) -> [i32; 3] {
        let t = turn(p, self.turns);
        [
            t[0] + self.offset[0],
            t[1] + self.offset[1],
            t[2] + self.offset[2],
        ]
    }

    /// The piece's box, from the root's plug.
    #[must_use]
    pub fn bounds(&self, shape: &PieceShape) -> ([i32; 3], [i32; 3]) {
        let a = self.at(shape.bounds.min);
        let b = self.at(shape.bounds.max);
        (
            [a[0].min(b[0]), a[1].min(b[1]), a[2].min(b[2])],
            [a[0].max(b[0]), a[1].max(b[1]), a[2].max(b[2])],
        )
    }
}

/// An assembled dungeon: its pieces in the order they were placed, the root first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    /// The pieces.
    pub placed: Vec<Placed>,
    /// The fit tests the assembly took.
    pub queries: u32,
}

impl Layout {
    /// The tags of the layout: number and cell, from the root's plug, in placing order.
    #[must_use]
    pub fn tags(&self, kit: &Kit) -> Vec<(u8, [i32; 3])> {
        self.placed
            .iter()
            .flat_map(|placed| {
                kit.pieces[placed.piece]
                    .shape
                    .tags
                    .iter()
                    .map(|tag| (tag.number, placed.at(tag.pos)))
            })
            .collect()
    }

    /// The box of the whole layout, from the root's plug.
    #[must_use]
    pub fn bounds(&self, kit: &Kit) -> ([i32; 3], [i32; 3]) {
        let mut low = [i32::MAX; 3];
        let mut high = [i32::MIN; 3];
        for placed in &self.placed {
            let (a, b) = placed.bounds(&kit.pieces[placed.piece].shape);
            for axis in 0..3 {
                low[axis] = low[axis].min(a[axis]);
                high[axis] = high[axis].max(b[axis]);
            }
        }
        (low, high)
    }
}

/// The draws of an assembly: splitmix64 of a counter (ours).
struct Draws {
    state: u64,
}

impl Draws {
    fn next(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        mix(self.state)
    }

    /// In `[0, 1)`.
    #[allow(clippy::cast_precision_loss)]
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// What an assembly met: why candidates did not fit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AssemblyStats {
    /// Fit tests.
    pub queries: u32,
    /// Candidates past the bounds.
    pub out_of_bounds: u32,
    /// Candidates that met a placed cell.
    pub collisions: u32,
    /// Sockets no piece's plug answers.
    pub unanswered: u32,
    /// Whether the query cap ended it.
    pub gave_up: bool,
}

struct Assembly<'a> {
    kit: &'a Kit,
    bounds: Bounds,
    draws: Draws,
    used: Vec<u32>,
    placed: Vec<Placed>,
    /// The placed pieces' collision volumes, half open, and the placement each belongs to.
    volumes: Vec<([i32; 3], [i32; 3], usize)>,
    queries: u32,
    gave_up: bool,
    stats: AssemblyStats,
}

impl Assembly<'_> {
    fn shape(&self, piece: usize) -> &PieceShape {
        &self.kit.pieces[piece].shape
    }

    /// The candidates of a socket of `number`, in the order they are tried.
    fn candidates(&mut self, number: u8) -> Vec<usize> {
        let room = self.placed.len() < MAX_PIECES;
        let fits = |kit: &Kit, piece: usize| {
            let shape = &kit.pieces[piece].shape;
            shape.plug.number == number && (room || shape.sockets.is_empty())
        };
        let mut with_uses: Vec<usize> = (0..self.kit.pieces.len())
            .filter(|&piece| {
                fits(self.kit, piece) && self.used[piece] < self.kit.pieces[piece].quantity
            })
            .collect();
        if with_uses.is_empty() {
            with_uses = (0..self.kit.pieces.len())
                .filter(|&piece| fits(self.kit, piece))
                .collect();
        }
        let mut scored: Vec<(f64, usize)> = with_uses
            .into_iter()
            .map(|piece| {
                (
                    self.draws.unit() * f64::from(self.kit.pieces[piece].weight),
                    piece,
                )
            })
            .collect();
        scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        scored.into_iter().map(|(_, piece)| piece).collect()
    }

    /// A placed piece's collision volumes, half open (FACT, `FUN_1407e54e0`: `x - r` to `x + r`,
    /// `y` to `y + 8`, `z - r` to `z + r`, at the tag's turned cell).
    fn volumes(shape: &PieceShape, placed: &Placed) -> Vec<([i32; 3], [i32; 3])> {
        shape
            .collisions
            .iter()
            .map(|&(pos, r)| {
                let [x, y, z] = placed.at(pos);
                (
                    [x - r, y, z - r],
                    [x + r + 1, y + COLLISION_HEIGHT, z + r + 1],
                )
            })
            .collect()
    }

    /// Whether `placed` fits: inside the bounds, none of its collision volumes on a placed one.
    fn fits(&mut self, placed: &Placed) -> bool {
        self.queries += 1;
        if self.queries > MAX_QUERIES {
            self.gave_up = true;
            return false;
        }
        let shape = &self.kit.pieces[placed.piece].shape;
        let (low, high) = placed.bounds(shape);
        if !self.bounds.holds(low, high) {
            self.stats.out_of_bounds += 1;
            return false;
        }
        let meets = Self::volumes(shape, placed).iter().any(|(a, b)| {
            self.volumes
                .iter()
                .any(|(c, d, _)| (0..3).all(|axis| a[axis] < d[axis] && c[axis] < b[axis]))
        });
        if meets {
            self.stats.collisions += 1;
        }
        !meets
    }

    fn place(&mut self, placed: Placed) {
        let index = self.placed.len();
        let shape = Arc::clone(&self.kit.pieces[placed.piece].shape);
        for (a, b) in Self::volumes(&shape, &placed) {
            self.volumes.push((a, b, index));
        }
        self.used[placed.piece] += 1;
        self.placed.push(placed);
    }

    /// Takes out every placement from `keep` on.
    fn undo(&mut self, keep: usize) {
        for placed in self.placed.drain(keep..) {
            self.used[placed.piece] -= 1;
        }
        self.volumes.retain(|(_, _, index)| *index < keep);
    }

    /// Fills the socket at `at`, facing `facing`, with a piece of plug `number` and its subtree.
    fn fill(&mut self, number: u8, at: [i32; 3], facing: u8) -> bool {
        let candidates = self.candidates(number);
        if candidates.is_empty() {
            self.stats.unanswered += 1;
        }
        for piece in candidates {
            if self.gave_up {
                return false;
            }
            let plug = self.shape(piece).plug;
            let turns = (facing + inverse(plug.turns)) & 3;
            let p = turn(plug.pos, turns);
            let placed = Placed {
                piece,
                turns,
                offset: [at[0] - p[0], at[1] - p[1], at[2] - p[2]],
            };
            if !self.fits(&placed) {
                continue;
            }
            let keep = self.placed.len();
            self.place(placed);
            if self.fill_sockets(&placed) {
                return true;
            }
            self.undo(keep);
        }
        false
    }

    fn fill_sockets(&mut self, placed: &Placed) -> bool {
        let sockets: Vec<Joint> = self.shape(placed.piece).sockets.clone();
        sockets.iter().all(|socket| {
            self.fill(
                socket.number,
                placed.at(socket.pos),
                (socket.turns + placed.turns) & 3,
            )
        })
    }
}

/// Assembles `kit` with the draws of `seed` (module docs); `None` when no layout was found within
/// [`MAX_QUERIES`] fit tests.
#[must_use]
pub fn assemble(kit: &Kit, seed: u64) -> Option<Layout> {
    assemble_with_stats(kit, seed).0
}

/// [`assemble`], with what the assembly met.
#[must_use]
pub fn assemble_with_stats(kit: &Kit, seed: u64) -> (Option<Layout>, AssemblyStats) {
    let mut assembly = Assembly {
        kit,
        bounds: kit.bounds.map_or(Bounds::of(kit.kind), |own| Bounds {
            min: own.min,
            max: own.max,
        }),
        draws: Draws { state: mix(seed) },
        used: vec![0; kit.pieces.len()],
        placed: Vec::new(),
        volumes: Vec::new(),
        queries: 0,
        gave_up: false,
        stats: AssemblyStats::default(),
    };
    // The root's facing, drawn (FACT: the client draws 0 to 3 when it is given none).
    let facing = u8::try_from(assembly.draws.next() % 4).unwrap_or(0);
    let found = assembly.fill(0, [0, 0, 0], facing);
    let stats = AssemblyStats {
        queries: assembly.queries,
        gave_up: assembly.gave_up,
        ..assembly.stats
    };
    (
        found.then_some(Layout {
            placed: assembly.placed,
            queries: assembly.queries,
        }),
        stats,
    )
}

/// The kits, held for placing: by name.
#[derive(Clone)]
pub struct Kits {
    kits: Vec<Arc<Kit>>,
    /// Per kit, the biomes it stands in.
    biomes: Vec<Vec<Biome>>,
    source: Arc<dyn PieceSource>,
}

impl std::fmt::Debug for Kits {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Kits")
            .field("kits", &self.kits.len())
            .finish_non_exhaustive()
    }
}

impl Default for Kits {
    fn default() -> Self {
        Self::none()
    }
}

impl Kits {
    /// No kit: worlds without dungeons.
    #[must_use]
    pub fn none() -> Self {
        Self {
            kits: Vec::new(),
            biomes: Vec::new(),
            source: Arc::new(MemoryPieces::new()),
        }
    }

    /// `kits`, whose cells `source` gives, each in the biome its name says ([`kit_biome`]).
    #[must_use]
    pub fn new(kits: Vec<Kit>, source: Arc<dyn PieceSource>) -> Self {
        let kits = kits
            .into_iter()
            .map(|kit| {
                let biomes = kit_biome(&kit.name).into_iter().collect();
                (kit, biomes)
            })
            .collect();
        Self::with_biomes(kits, source)
    }

    /// `kits`, captured lairs whose cells `source` gives, each in the biome its name says
    /// ([`lair_biome`]).
    #[must_use]
    pub fn lairs(kits: Vec<Kit>, source: Arc<dyn PieceSource>) -> Self {
        let kits = kits
            .into_iter()
            .map(|kit| {
                let biomes = lair_biome(&kit.name).into_iter().collect();
                (kit, biomes)
            })
            .collect();
        Self::with_biomes(kits, source)
    }

    /// These kits and `other`'s, by name; a piece's cells come from this set's source, or else
    /// from `other`'s.
    #[must_use]
    pub fn join(self, other: Self) -> Self {
        let mut kits: Vec<(Arc<Kit>, Vec<Biome>)> =
            self.kits.into_iter().zip(self.biomes).collect();
        kits.extend(other.kits.into_iter().zip(other.biomes));
        kits.sort_by(|a, b| a.0.name.cmp(&b.0.name));
        let (kits, biomes) = kits.into_iter().unzip();
        Self {
            kits,
            biomes,
            source: Arc::new(Joined(self.source, other.source)),
        }
    }

    /// `kits`, whose cells `source` gives, each in the biomes given.
    #[must_use]
    pub fn with_biomes(kits: Vec<(Kit, Vec<Biome>)>, source: Arc<dyn PieceSource>) -> Self {
        let mut kits: Vec<(Arc<Kit>, Vec<Biome>)> = kits
            .into_iter()
            .map(|(kit, biomes)| (Arc::new(kit), biomes))
            .collect();
        kits.sort_by(|a, b| a.0.name.cmp(&b.0.name));
        let (kits, biomes) = kits.into_iter().unzip();
        Self {
            kits,
            biomes,
            source,
        }
    }

    /// The kits standing in `biome`, by name.
    pub fn in_biome(&self, biome: Biome) -> impl Iterator<Item = &Arc<Kit>> {
        self.kits
            .iter()
            .zip(&self.biomes)
            .filter(move |(_, biomes)| biomes.contains(&biome))
            .map(|(kit, _)| kit)
    }

    /// The kits, by name.
    #[must_use]
    pub fn list(&self) -> &[Arc<Kit>] {
        &self.kits
    }

    /// Where their cells come from.
    #[must_use]
    pub fn source(&self) -> &Arc<dyn PieceSource> {
        &self.source
    }

    /// Whether there is none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.kits.is_empty()
    }

    /// A digest of the kits' names, types and pieces' shapes, for the terrain's profile: stored
    /// edits sit on the ground they make.
    #[must_use]
    pub fn digest(&self) -> u64 {
        let mut digest = crate::columns::FNV_START;
        let mut seen = HashSet::new();
        for (kit, biomes) in self.kits.iter().zip(&self.biomes) {
            crate::columns::fnv(&mut digest, kit.name.as_bytes());
            crate::columns::fnv(&mut digest, &[kit.kind as u8]);
            for biome in biomes {
                crate::columns::fnv(&mut digest, biome.name().as_bytes());
            }
            for piece in &kit.pieces {
                let shape = &piece.shape;
                crate::columns::fnv(&mut digest, shape.name.as_bytes());
                crate::columns::fnv(&mut digest, &piece.quantity.to_le_bytes());
                crate::columns::fnv(&mut digest, &piece.weight.to_le_bytes());
                if seen.insert(Arc::as_ptr(shape)) {
                    crate::columns::fnv(&mut digest, &(shape.cells as u64).to_le_bytes());
                    for v in shape.bounds.min.iter().chain(&shape.bounds.max) {
                        crate::columns::fnv(&mut digest, &v.to_le_bytes());
                    }
                }
            }
        }
        digest
    }
}

#[cfg(test)]
mod tests;

/// Which biome a kit of the owner's download stands in, by the words of its name (ours: the
/// download names no biome). The first rule whose word the name holds decides; a kit no rule
/// names stands nowhere.
pub const KIT_BIOMES: &[(&str, Biome)] = &[
    ("snowfest", Biome::Tundra),
    ("candy", Biome::Candy),
    ("muffin", Biome::Candy),
    ("lollipop", Biome::Candy),
    ("bunfest", Biome::Candy),
    ("dino", Biome::Dino),
    ("alligator", Biome::Dino),
    ("tarpit", Biome::Dino),
    ("fae", Biome::Fae),
    ("thorvian", Biome::Fae),
    ("natura", Biome::Fae),
    ("frog", Biome::Fae),
    ("dragon", Biome::Dragon),
    ("lava", Biome::Dragon),
    ("volcano", Biome::Dragon),
    ("forge", Biome::Dragon),
    ("ashen", Biome::Dragon),
    ("spires", Biome::Dragon),
    ("frigid", Biome::Tundra),
    ("ice", Biome::Tundra),
    ("frozen", Biome::Tundra),
    ("lich", Biome::Undead),
    ("catacomb", Biome::Undead),
    ("bone", Biome::Undead),
    ("haunted", Biome::Undead),
    ("darktemple", Biome::Undead),
    ("nighttemple", Biome::Undead),
    ("ziggurat", Biome::Undead),
    ("thorn", Biome::Undead),
    ("shadowdungeon", Biome::Undead),
    ("cactus", Biome::Frontier),
    ("desert", Biome::Frontier),
    ("gulch", Biome::Frontier),
    ("pueblo", Biome::Frontier),
    ("wildwest", Biome::Frontier),
    ("sandworm", Biome::Frontier),
    ("ancient", Biome::Frontier),
    ("cityofstone", Biome::Frontier),
    ("kingtomb", Biome::Frontier),
    ("castle", Biome::Highlands),
    ("highlands", Biome::Highlands),
    ("regal", Biome::Highlands),
    ("mansion", Biome::Highlands),
    ("hedgemaze", Biome::Highlands),
    ("bathhouse", Biome::Highlands),
    ("cottage", Biome::Highlands),
    ("coliseum", Biome::Highlands),
    ("colosseum", Biome::Highlands),
    ("treefort", Biome::Peaceful),
    ("rainbow", Biome::Peaceful),
    ("cloud", Biome::Peaceful),
    ("skystones", Biome::Peaceful),
    ("lighthouse", Biome::Peaceful),
    ("cove", Biome::Peaceful),
    ("pirate", Biome::Peaceful),
    ("luminopolis", Biome::Radiant),
    ("luminsquare", Biome::Radiant),
    ("arcanium", Biome::Radiant),
    ("cybercore", Biome::Radiant),
    ("giantlands", Biome::Giantlands),
];

/// The biome `name`'s kit stands in ([`KIT_BIOMES`]).
#[must_use]
pub fn kit_biome(name: &str) -> Option<Biome> {
    let name = name.to_ascii_lowercase();
    KIT_BIOMES
        .iter()
        .find(|(word, _)| name.contains(word))
        .map(|&(_, biome)| biome)
}

/// The biomes of the words captured lairs' names hold that name none of troved's (ours, as
/// [`KIT_BIOMES`] places the download's kits of those lands): the Lost Isles, Neon City and the
/// Forbidden Spires.
pub const LAIR_BIOMES: &[(&str, Biome)] = &[
    ("pirate", Biome::Peaceful),
    ("neoncity", Biome::Radiant),
    ("spires", Biome::Dragon),
];

/// The biome a captured lair stands in by its name, `{biome}_{number}_{letter}` (`trovecap
/// lairs`): its first part a biome's [`Biome::name`] or a word of [`LAIR_BIOMES`]. An outpost
/// (`outpost_...`) or a name of another form stands nowhere, placeable by name only.
#[must_use]
pub fn lair_biome(name: &str) -> Option<Biome> {
    let (word, _) = lair_name(name)?;
    let named = Biome::ALL.into_iter().find(|biome| biome.name() == word);
    named.or_else(|| {
        LAIR_BIOMES
            .iter()
            .find(|(lair, _)| *lair == word)
            .map(|&(_, biome)| biome)
    })
}

/// The design a kit is drawn as: a captured lair's name without its letter, so that its
/// variations share one draw; any other kit's whole name.
#[must_use]
pub fn kit_design(name: &str) -> &str {
    lair_name(name).map_or(name, |(_, design)| design)
}

/// A captured lair's biome word and design, from its kit's name, `{biome}_{number}_{letter}` in
/// lower case.
fn lair_name(name: &str) -> Option<(&str, &str)> {
    let (design, letter) = name.rsplit_once('_')?;
    let (word, number) = design.rsplit_once('_')?;
    let letter = letter.len() == 1 && letter.bytes().all(|b| b.is_ascii_lowercase());
    let number = !number.is_empty()
        && !number.starts_with('0')
        && number.bytes().all(|b| b.is_ascii_digit());
    (letter && number && !word.is_empty()).then_some((word, design))
}

/// The block tag of a stationary target (FACT: `BlockTag_Stationary_Target`, 63, in the exe's
/// block-tag table; INFERRED that a server entity stood at it).
pub const STATIONARY_TAG: u8 = 63;

/// A tag's meaning to troved (the stub's numbers, w11 section 1, INFERRED; 5 and 6 are FACT
/// collision volumes and mean nothing here).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Spot {
    /// 1: a mob stands here.
    Enemy,
    /// 3: a lesser boss (the stub's "quest").
    Quest,
    /// 4: the dungeon's boss.
    Boss,
    /// 7: one end of a teleporter pair.
    Teleporter,
    /// 8: the completion portal comes here.
    Completion,
    /// 11: the way out.
    Exit,
}

impl Spot {
    /// The spot a tag number marks.
    #[must_use]
    pub const fn of(tag: u8) -> Option<Self> {
        match tag {
            1 => Some(Self::Enemy),
            3 => Some(Self::Quest),
            4 => Some(Self::Boss),
            7 => Some(Self::Teleporter),
            8 => Some(Self::Completion),
            11 => Some(Self::Exit),
            _ => None,
        }
    }
}

/// A dungeon placed in a world: its kit's layout with the root's plug at `origin`.
#[derive(Debug, Clone)]
pub struct PlacedDungeon {
    /// The kit.
    pub kit: Arc<Kit>,
    /// Its layout.
    pub layout: Layout,
    /// Where the root's plug lies in the world: the cell above the ground the dungeon stands on.
    pub origin: [i32; 3],
    /// Its pieces' footprints in the world, and their box.
    boxes: Vec<([i32; 2], [i32; 2])>,
    extent: ([i32; 2], [i32; 2]),
}

impl PlacedDungeon {
    /// `kit`'s `layout` with the root's plug at `origin`.
    #[must_use]
    pub fn new(kit: Arc<Kit>, layout: Layout, origin: [i32; 3]) -> Self {
        let shift = |p: [i32; 3]| [p[0] + origin[0], p[2] + origin[2]];
        let boxes = layout
            .placed
            .iter()
            .map(|placed| {
                let (low, high) = placed.bounds(&kit.pieces[placed.piece].shape);
                (shift(low), shift(high))
            })
            .collect();
        let (low, high) = layout.bounds(&kit);
        let extent = (shift(low), shift(high));
        Self {
            kit,
            layout,
            origin,
            boxes,
            extent,
        }
    }

    /// The kit's type.
    #[must_use]
    pub fn kind(&self) -> KitKind {
        self.kit.kind
    }

    /// The floor's height: the ground under it is flattened to this `y` within its pieces'
    /// footprints.
    #[must_use]
    pub fn floor(&self) -> i32 {
        self.origin[1] - 1
    }

    fn world(&self, p: [i32; 3]) -> [i32; 3] {
        [
            p[0] + self.origin[0],
            p[1] + self.origin[1],
            p[2] + self.origin[2],
        ]
    }

    /// Its spots in the world, in placing order.
    #[must_use]
    pub fn spots(&self) -> Vec<(Spot, [i32; 3])> {
        self.layout
            .tags(&self.kit)
            .into_iter()
            .filter_map(|(tag, at)| Some((Spot::of(tag)?, self.world(at))))
            .collect()
    }

    /// Its first boss spot (tag 4) in the world, in placing order, and the yaw it faces: its tag's
    /// quarter turns plus its piece's, each turning +z as [`turn`] does (0 faces +z, 1 +x; step
    /// T7, INFERRED: the one reading under which the four Pinnacle kits' Titans face their rooms).
    #[must_use]
    pub fn boss_spot(&self) -> Option<([i32; 3], f32)> {
        let tags = self.layout.placed.iter().flat_map(|placed| {
            let tags = self.kit.pieces[placed.piece].shape.tags.iter();
            tags.map(move |tag| (tag, placed))
        });
        let mut bosses = tags.filter(|(tag, _)| Spot::of(tag.number) == Some(Spot::Boss));
        let (tag, placed) = bosses.next()?;
        let turns = (tag.turns + placed.turns) & 3;
        let yaw = f32::from(turns) * std::f32::consts::FRAC_PI_2;
        Some((self.world(placed.at(tag.pos)), yaw))
    }

    /// Its spots in the world in its pieces named `piece`, in placing order.
    #[must_use]
    pub fn spots_in(&self, piece: &str) -> Vec<(Spot, [i32; 3])> {
        let parts = self.layout.placed.iter().enumerate();
        let named = parts.filter(|(_, placed)| self.kit.pieces[placed.piece].shape.name == piece);
        let spots = named.flat_map(|(part, _)| self.spots_of(part));
        spots.collect()
    }

    /// Its spots in the world in its part `part`, the layout's piece of that index.
    #[must_use]
    pub fn spots_of(&self, part: usize) -> Vec<(Spot, [i32; 3])> {
        let placed = self.layout.placed.get(part).into_iter();
        let tags = placed.flat_map(|placed| {
            let tags = self.kit.pieces[placed.piece].shape.tags.iter();
            tags.map(|tag| (tag.number, placed.at(tag.pos)))
        });
        let spots = tags.filter_map(|(tag, at)| Some((Spot::of(tag)?, self.world(at))));
        spots.collect()
    }

    /// Where its stationary targets stand ([`crate::ability_entities::finder`]): one a part that
    /// holds a [`STATIONARY_TAG`] cell, at its first such cell's centre, at the height of the
    /// part's boss spot, else the cell's own (ours: the Dreadnought's arena holds two, both at its
    /// centre, FACT; one keeps one bomb, Shadow Titans step DN4).
    #[must_use]
    pub fn stationary_targets(&self) -> Vec<[f32; 3]> {
        let parts = self.layout.placed.iter().enumerate();
        let marked = parts.filter_map(|(part, placed)| {
            let tags = &self.kit.pieces[placed.piece].shape.tags;
            let tag = tags.iter().find(|tag| tag.number == STATIONARY_TAG)?;
            let [x, y, z] = self.world(placed.at(tag.pos));
            let spots = self.spots_of(part);
            let boss = spots.iter().find(|(spot, _)| *spot == Spot::Boss);
            let y = boss.map_or(y, |(_, at)| at[1]);
            Some(crate::dungeon_runs::stand([x, y, z]))
        });
        marked.collect()
    }

    /// Its pieces' footprints in the world, the lowest x and z and the highest, both inclusive.
    #[must_use]
    pub fn footprints(&self) -> &[([i32; 2], [i32; 2])] {
        &self.boxes
    }

    /// Its whole footprint's box in the world.
    #[must_use]
    pub fn extent(&self) -> ([i32; 2], [i32; 2]) {
        self.extent
    }

    /// Whether the block column `(x, z)` lies in a piece's footprint, `margin` blocks around
    /// it included.
    #[must_use]
    pub fn covers(&self, x: i32, z: i32, margin: i32) -> bool {
        let (low, high) = self.extent;
        if x < low[0] - margin
            || x > high[0] + margin
            || z < low[1] - margin
            || z > high[1] + margin
        {
            return false;
        }
        self.boxes.iter().any(|(low, high)| {
            x >= low[0] - margin
                && x <= high[0] + margin
                && z >= low[1] - margin
                && z <= high[1] + margin
        })
    }

    /// The objects its pieces place ([`trove_content::dungeon::PieceObject`]), in the world, each
    /// turned with its piece.
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidContent`] when a piece's cells cannot be read.
    pub fn objects(&self, source: &dyn PieceSource) -> Result<Vec<ObjectSpec>, WorldError> {
        let mut objects = Vec::new();
        for placed in &self.layout.placed {
            for object in &source.cells(&self.kit.pieces[placed.piece].shape)?.objects {
                let [x, y, z] = self.world(placed.at(object.pos));
                objects.push(ObjectSpec {
                    path: object.prefab.clone(),
                    cell: BlockPos::new(x, y, z),
                    // A piece's quarter turn is a stamp's (`turn`), an object's the other way.
                    rotation: (object.turns + inverse(placed.turns)) & 3,
                });
            }
        }
        Ok(objects)
    }

    /// Its pieces' switchable portals ([`PieceSwitch`]), each where it stands in the world, as the
    /// cell [`PlacedDungeon::cells`] would write turned with its piece.
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidContent`] when a piece's cells cannot be read.
    pub fn switches(
        &self,
        source: &dyn PieceSource,
    ) -> Result<Vec<([i32; 3], trove_content::kiwi::Cell, PieceSwitch)>, WorldError> {
        let mut switches = Vec::new();
        for placed in &self.layout.placed {
            for switch in &source.cells(&self.kit.pieces[placed.piece].shape)?.switches {
                let at = self.world(placed.at(switch.cell.pos));
                let cell = world_cell(&switch.cell, placed.turns);
                switches.push((at, cell, switch.clone()));
            }
        }
        Ok(switches)
    }

    /// Its cells in the world by block column, with their records and where its traps stand, in
    /// which part: `Some` a block, `None` a carve's air or a spot's (INFERRED: a mob or the boss
    /// stands at its tag). A later piece's cell takes an earlier one's place; a cell takes a carve's.
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidContent`] when a piece's cells cannot be read.
    pub fn cells(&self, source: &dyn PieceSource) -> Result<DungeonCells, WorldError> {
        let mut columns: HashMap<(i32, i32), HashMap<i32, Option<trove_content::kiwi::Cell>>> =
            HashMap::new();
        let mut records: HashMap<[i32; 3], Vec<u8>> = HashMap::new();
        let mut parts: HashMap<[i32; 3], usize> = HashMap::new();
        for (part, placed) in self.layout.placed.iter().enumerate() {
            let shape = &self.kit.pieces[placed.piece].shape;
            let cells = source.cells(shape)?;
            let spots = shape
                .tags
                .iter()
                .filter(|tag| Spot::of(tag.number).is_some());
            for carve in cells.carves.iter().chain(spots.map(|tag| &tag.pos)) {
                let [x, y, z] = self.world(placed.at(*carve));
                columns.entry((x, z)).or_default().entry(y).or_insert(None);
            }
            for cell in &cells.cells {
                let [x, y, z] = self.world(placed.at(cell.pos));
                if !(0..256).contains(&y) {
                    continue;
                }
                columns
                    .entry((x, z))
                    .or_default()
                    .insert(y, Some(world_cell(cell, placed.turns)));
                if TRAP_KINDS.contains(&cell.kind) {
                    parts.insert([x, y, z], part);
                }
                // A cell's record goes with it, so a later piece's cell takes the earlier one's.
                match cells.records.get(&cell.pos) {
                    Some(record) => records.insert([x, y, z], record.clone()),
                    None => records.remove(&[x, y, z]),
                };
            }
        }
        let mut carried: HashMap<(i32, i32), RecordColumn> = HashMap::new();
        for ([x, y, z], record) in records {
            carried.entry((x, z)).or_default().push((y, record));
        }
        let mut traps: Vec<([i32; 3], usize)> = columns
            .iter()
            .flat_map(|(&(x, z), cells)| cells.iter().map(move |(&y, cell)| ([x, y, z], *cell)))
            .filter(|(_, cell)| cell.is_some_and(|cell| TRAP_KINDS.contains(&cell.kind)))
            .filter_map(|(at, _)| Some((at, *parts.get(&at)?)))
            .collect();
        traps.sort_unstable();
        Ok(DungeonCells {
            traps,
            columns: columns
                .into_iter()
                .map(|(at, cells)| {
                    (
                        at,
                        rising(cells.into_iter().filter(|(y, _)| (0..256).contains(y))),
                    )
                })
                .collect(),
            records: carried
                .into_iter()
                .map(|(at, records)| (at, rising(records)))
                .collect(),
        })
    }
}

/// `cells` by height, rising.
fn rising<T>(cells: impl IntoIterator<Item = (i32, T)>) -> Vec<(i32, T)> {
    let mut cells: Vec<(i32, T)> = cells.into_iter().collect();
    cells.sort_unstable_by_key(|(y, _)| *y);
    cells
}

/// The cell a piece's voxel writes in the world, its piece turned `turns`: a colour voxel (21, 24)
/// as a structure, kind 23, so that only a blast breaks it, and every cell with the no-item bit,
/// whatever its kind. OBSERVED: the official dungeons hold kind-23 cells, all with the bit, and no
/// kind 24, where the kits hold types 21 and 24 and no 23; inside the dungeons' boxes 66 to 96 % of
/// the grass carries the bit against 0.7 % outside, and snow and ice carry it inside the tundra
/// boxes (docs/research/drops.md section 1). A kit's dirt and stone get it too (INFERRED: the
/// boxes' dirt and stone never carry it, but the terrain's mixes in, so their official form is
/// UNKNOWN).
///
/// Its quarter turn, wire bits 27 and 28, turns with its piece (INFERRED from the captured lairs,
/// the traps research of 2026-11-02). Small spikes (value 0) are written hard, as the official
/// dungeons' are (OBSERVED; the owner's choice of 2026-11-02), and a switched trap starts on:
/// being off is a state of the running world, not of a piece ([`block_kinds::SWITCHED_TRAPS`]).
fn world_cell(cell: &PieceCell, turns: u8) -> trove_content::kiwi::Cell {
    let kind = match cell.kind {
        21 | 24 => HARD_PLAZA_KIND,
        kind => kind,
    };
    let turn = ((cell.data >> 27) + u32::from(turns)) & 3;
    let mut data = (cell.data & !(3 << 27)) | turn << 27;
    if kind == block_kinds::SPIKES_KIND && block_kinds::variant(data) == 0 {
        data |= block_kinds::HARD_SPIKES;
    }
    if block_kinds::SWITCHED_TRAPS.contains(&kind) {
        data &= !block_kinds::SWITCHED_OFF;
    }
    trove_content::kiwi::Cell {
        kind,
        data: data | NO_ITEM_CELL_BIT,
        light: SOLID_LIGHT,
    }
}

/// A block column of a dungeon's cells, rising: `Some` a block, `None` a carve's air.
type CellColumn = Vec<(i32, Option<trove_content::kiwi::Cell>)>;

/// A block column of the block entities a dungeon's cells carry, rising: height and body.
type RecordColumn = Vec<(i32, Vec<u8>)>;

/// A placed dungeon's cells and the block entities they carry, by block column, rising.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DungeonCells {
    columns: HashMap<(i32, i32), CellColumn>,
    records: HashMap<(i32, i32), RecordColumn>,
    traps: Vec<([i32; 3], usize)>,
}

impl DungeonCells {
    /// Where its trap cells stand ([`TRAP_KINDS`]), in order, and the part each is of
    /// ([`PlacedDungeon::spots_of`]).
    #[must_use]
    pub fn traps(&self) -> &[([i32; 3], usize)] {
        &self.traps
    }

    /// The cells of the block column `(x, z)`: `Some` a block, `None` air.
    #[must_use]
    pub fn column(&self, x: i32, z: i32) -> &[(i32, Option<trove_content::kiwi::Cell>)] {
        self.columns.get(&(x, z)).map_or(&[], Vec::as_slice)
    }

    /// The block entities its cells carry in the block column `(x, z)`: height and body.
    #[must_use]
    pub fn records(&self, x: i32, z: i32) -> &[(i32, Vec<u8>)] {
        self.records.get(&(x, z)).map_or(&[], Vec::as_slice)
    }

    /// `cell` standing at `at` with its block entity `record` ([`crate::pads::Pads::with_stations`]).
    pub(crate) fn stand(
        &mut self,
        [x, y, z]: [i32; 3],
        cell: trove_content::kiwi::Cell,
        record: Vec<u8>,
    ) {
        let column = self.columns.entry((x, z)).or_default();
        column.retain(|(at, _)| *at != y);
        column.push((y, Some(cell)));
        column.sort_unstable_by_key(|(at, _)| *at);
        let records = self.records.entry((x, z)).or_default();
        records.retain(|(at, _)| *at != y);
        records.push((y, record));
        records.sort_unstable_by_key(|(at, _)| *at);
    }

    /// The cell at `(x, y, z)`, if the dungeon holds one there.
    #[must_use]
    pub fn at(&self, x: i32, y: i32, z: i32) -> Option<Option<trove_content::kiwi::Cell>> {
        let column = self.column(x, z);
        column
            .binary_search_by_key(&y, |(at, _)| *at)
            .ok()
            .map(|index| column[index].1)
    }

    /// How many cells and carves it holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.columns.values().map(Vec::len).sum()
    }

    /// Whether it holds none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.columns.is_empty()
    }
}

/// troved's own lairs, for worlds when no kit folder is configured (ours): one install blueprint
/// each, standing in the biomes given.
pub const OWN_LAIRS: [(&str, &[Biome]); 2] = [
    (
        "blueprints/lair_grave_yard_base.blueprint",
        &[
            Biome::Highlands,
            Biome::Peaceful,
            Biome::Undead,
            Biome::Fae,
            Biome::Frontier,
            Biome::Tundra,
            Biome::Dragon,
            Biome::Dino,
            Biome::Giantlands,
        ],
    ),
    (
        "blueprints/frameworks/fw_candy_lair_cake.blueprint",
        &[Biome::Candy],
    ),
];

/// How far in front of an own lair its boss stands, and how far around it its mobs, in blocks
/// past its footprint (ours).
pub const OWN_LAIR_REACH: i32 = 3;

/// One of troved's own lairs from `blueprint`: its plug at the middle of its lowest layer; the
/// boss and the completion portal on the ground in front of it, four mobs on the ground around
/// it (ours).
///
/// # Errors
///
/// [`WorldError::InvalidContent`] when the blueprint holds no cell.
pub fn own_lair(
    name: &str,
    path: &str,
    blueprint: &trove_content::Blueprint,
) -> Result<(Kit, PieceCells), WorldError> {
    let cells = trove_content::dungeon::piece_cells(blueprint);
    let empty = || WorldError::InvalidContent(format!("own lair {name}: no cell"));
    let low = cells.cells.iter().fold([i32::MAX; 3], |m, c| {
        [m[0].min(c.pos[0]), m[1].min(c.pos[1]), m[2].min(c.pos[2])]
    });
    let high = cells.cells.iter().fold([i32::MIN; 3], |m, c| {
        [m[0].max(c.pos[0]), m[1].max(c.pos[1]), m[2].max(c.pos[2])]
    });
    if cells.cells.is_empty() {
        return Err(empty());
    }
    let (cx, cz) = (
        (low[0] + high[0]).div_euclid(2),
        (low[2] + high[2]).div_euclid(2),
    );
    let floor = low[1];
    let r = OWN_LAIR_REACH;
    let tag = |number: u8, x: i32, z: i32| Joint {
        number,
        turns: 0,
        pos: [x, floor, z],
    };
    let tags = vec![
        tag(4, cx, low[2] - r),
        tag(8, cx + 3, low[2] - r),
        tag(1, low[0] - r, cz),
        tag(1, high[0] + r, cz),
        tag(1, cx, high[2] + r),
        tag(1, low[0] - r, high[2] + r),
    ];
    let shape = PieceShape {
        name: name.to_owned(),
        path: PathBuf::from(path),
        plug: Joint {
            number: 0,
            turns: 0,
            pos: [cx, floor, cz],
        },
        sockets: Vec::new(),
        tags,
        bounds: trove_content::blueprint::BoundingBox {
            min: [low[0] - r, low[1], low[2] - r],
            max: [high[0] + r, high[1], high[2] + r],
        },
        collisions: Vec::new(),
        cells: cells.cells.len(),
    };
    let kit = Kit {
        name: format!("own/{name}"),
        kind: KitKind::Lair,
        pieces: vec![trove_content::dungeon::KitPiece {
            shape: Arc::new(shape),
            quantity: 1,
            weight: 1.0,
        }],
        bounds: None,
        skipped: Vec::new(),
    };
    Ok((kit, cells))
}

/// troved's own lairs from the install ([`OWN_LAIRS`]); a blueprint the install lacks or that
/// does not decode is left out.
#[must_use]
pub fn own_lairs(install: &trove_content::Install) -> Kits {
    let mut source = MemoryPieces::new();
    let mut kits = Vec::new();
    for (path, biomes) in OWN_LAIRS {
        let Ok(data) = install.read(path) else {
            continue;
        };
        let Ok(blueprint) = trove_content::blueprint::decode(&data) else {
            continue;
        };
        let name = path
            .rsplit('/')
            .next()
            .unwrap_or(path)
            .trim_end_matches(".blueprint");
        if let Ok((kit, cells)) = own_lair(name, path, &blueprint) {
            source.insert(PathBuf::from(path), cells);
            kits.push((kit, biomes.to_vec()));
        }
    }
    Kits::with_biomes(kits, Arc::new(source))
}
