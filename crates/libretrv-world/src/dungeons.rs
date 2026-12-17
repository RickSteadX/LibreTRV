//! Dungeons (docs/research/w11-dungeons.md): kits of pieces joined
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
//! The draws are ours (splitmix64 of the seed), so a kit and a seed give trvd's layout, the same
//! on every run, not the official one.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use libretrv_content::blueprint::anchor_object_turns;
use libretrv_content::dungeon::{
    COLLISION_HEIGHT, Joint, Kit, KitEntry, KitKind, KitLimits, KitPiece, PieceCell, PieceCells,
    PieceShape, PieceSwitch, TRAP_KINDS, load_piece_cells, with_pieces,
};
use libretrv_content::kiwi::Cell;

use crate::block_kinds;
use crate::columns::{
    HARD_PLAZA_KIND, NO_ITEM_CELL_BIT, PROTECTED_CELL_BIT, SOLID_LIGHT, stamp_marks,
};
use crate::data::KitData;
use crate::error::WorldError;
use crate::geom::BlockPos;
use crate::objects::ObjectSpec;
use crate::tower::TowerData;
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
    /// inclusive. The client puts the plug at (64, 100, 64) in that box, 100 down and 156 up
    /// (FACT, `FUN_140528540`, `FUN_140529ee0`, `FUN_1407e6780`); trvd puts it 96 above the
    /// bottom (ours), so that a Shadow Tower pad's box fits the world's 256 cells. The kits
    /// reach 86 below their root's plug (frozenmines).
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

/// Pieces read from their files, kept within a budget of cells (tuning.yaml's
/// `caches.piece_cells`), the least recently read dropped past it. trvd's kit sources share one.
#[derive(Debug)]
pub struct FilePieces {
    limits: KitLimits,
    budget: usize,
    cache: Mutex<PieceCache>,
}

/// The pieces a [`FilePieces`] keeps, each with when it was last read, and their cells.
#[derive(Debug, Default)]
struct PieceCache {
    pieces: HashMap<PathBuf, (Arc<PieceCells>, u64)>,
    cells: usize,
    clock: u64,
}

impl PieceCache {
    fn get(&mut self, path: &PathBuf) -> Option<Arc<PieceCells>> {
        self.clock += 1;
        let (cells, used) = self.pieces.get_mut(path)?;
        *used = self.clock;
        Some(Arc::clone(cells))
    }

    /// Keeps `cells` under `path`, the least recently read going first while the cells pass
    /// `budget`; a piece larger than the whole budget is not kept.
    fn put(&mut self, path: PathBuf, cells: &Arc<PieceCells>, budget: usize) {
        let size = cells.cells.len() + cells.carves.len();
        if size > budget {
            return;
        }
        while self.cells + size > budget {
            let Some(oldest) = (self.pieces.iter())
                .min_by_key(|(_, (_, used))| *used)
                .map(|(path, _)| path.clone())
            else {
                break;
            };
            if let Some((gone, _)) = self.pieces.remove(&oldest) {
                self.cells -= gone.cells.len() + gone.carves.len();
            }
        }
        self.clock += 1;
        if let Some((old, _)) = (self.pieces).insert(path, (Arc::clone(cells), self.clock)) {
            self.cells -= old.cells.len() + old.carves.len();
        }
        self.cells += size;
    }
}

impl FilePieces {
    /// A source reading within `limits`, keeping tuning.yaml's `caches.piece_cells`.
    #[must_use]
    pub fn new(limits: KitLimits) -> Self {
        Self::with_budget(
            limits,
            crate::data::Data::builtin().tuning().caches.piece_cells,
        )
    }

    /// A source reading within `limits`, keeping at most `budget` cells.
    #[must_use]
    pub fn with_budget(limits: KitLimits, budget: usize) -> Self {
        Self {
            limits,
            budget,
            cache: Mutex::new(PieceCache::default()),
        }
    }

    /// Drops every piece kept: after startup's lair links, which read many a piece no world
    /// may place.
    pub fn forget(&self) {
        *self.cache() = PieceCache::default();
    }

    fn cache(&self) -> std::sync::MutexGuard<'_, PieceCache> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl PieceSource for FilePieces {
    fn cells(&self, shape: &PieceShape) -> Result<Arc<PieceCells>, WorldError> {
        if let Some(cells) = self.cache().get(&shape.path) {
            return Ok(cells);
        }
        let cells = Arc::new(load_piece_cells(shape, &self.limits).map_err(|error| {
            WorldError::InvalidContent(format!("dungeon piece {}: {error}", shape.name))
        })?);
        self.cache().put(shape.path.clone(), &cells, self.budget);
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

/// Pieces whose cells are held in memory (trvd's own lairs, tests).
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
    stats: AssemblyStats,
}

impl Assembly<'_> {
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
        self.stats.queries += 1;
        if self.stats.queries > MAX_QUERIES {
            self.stats.gave_up = true;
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
        let kit = self.kit;
        for (a, b) in Self::volumes(&kit.pieces[placed.piece].shape, &placed) {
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
            if self.stats.gave_up {
                return false;
            }
            let plug = self.kit.pieces[piece].shape.plug;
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
        let kit = self.kit;
        let sockets = &kit.pieces[placed.piece].shape.sockets;
        sockets.iter().all(|socket| {
            self.fill(
                socket.number,
                placed.at(socket.pos),
                (socket.turns + placed.turns) & 3,
            )
        })
    }
}

/// The bounds `kit`'s layouts keep inside: its own, else its kind's ([`Bounds::of`]).
fn bounds_of(kit: &Kit) -> Bounds {
    kit.bounds.map_or(Bounds::of(kit.kind), |own| Bounds {
        min: own.min,
        max: own.max,
    })
}

/// Whether a layout of `kit` may be assembled: one of its roots (a plug-0 piece), turned some way,
/// lies inside its bounds, and a piece's plug answers each of that root's sockets (FACT, the
/// client's solver: a piece outside the bounds does not fit, and one whose socket finds no child
/// is taken out again, w11-dungeons.md section 2). OBSERVED, the archive: `darktemple`'s root
/// holds a socket 16 only a piece its manifest leaves out answers (data/kits.yaml `pieces_added`
/// adds it), and `lair/ncn/conquest/bsodtower`'s one piece rises 86 cells over its plug, the
/// lair's bounds 64.
#[must_use]
pub fn may_assemble(kit: &Kit) -> bool {
    let bounds = bounds_of(kit);
    let answered = |number: u8| {
        kit.pieces
            .iter()
            .any(|piece| piece.shape.plug.number == number)
    };
    (kit.pieces.iter().enumerate())
        .filter(|(_, piece)| piece.shape.plug.number == 0)
        .any(|(index, piece)| {
            let shape = &piece.shape;
            let inside = (0..4).any(|turns| {
                let p = turn(shape.plug.pos, turns);
                let placed = Placed {
                    piece: index,
                    turns,
                    offset: [-p[0], -p[1], -p[2]],
                };
                let (low, high) = placed.bounds(shape);
                bounds.holds(low, high)
            });
            inside && shape.sockets.iter().all(|socket| answered(socket.number))
        })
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
        bounds: bounds_of(kit),
        draws: Draws { state: mix(seed) },
        used: vec![0; kit.pieces.len()],
        placed: Vec::new(),
        volumes: Vec::new(),
        stats: AssemblyStats::default(),
    };
    // The root's facing, drawn (FACT: the client draws 0 to 3 when it is given none).
    let facing = u8::try_from(assembly.draws.next() % 4).unwrap_or(0);
    let found = assembly.fill(0, [0, 0, 0], facing);
    let stats = assembly.stats;
    let layout = Layout {
        placed: assembly.placed,
        queries: stats.queries,
    };
    (found.then_some(layout), stats)
}

/// What a kit is in the game (docs/worldgen.md section 9): it chooses the draw a kit enters. The
/// kit's [`KitKind`] keeps choosing the assembler's bounds, as in the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KitClass {
    /// A lair: the archive's `lair/`, a kit of type `Lair`, a captured lair.
    Lair,
    /// A recipe lair: the archive's `shrine/<land>/recipe*`.
    Recipe,
    /// The crowd lair: the archive's `shrine/unity`.
    Crowd,
    /// A large dungeon: any other kit of `world.dungeons`.
    Large,
    /// An outpost, never drawn.
    Outpost,
    /// A shrine of no known use, never drawn.
    #[serde(rename = "none")]
    Unused,
    /// A five-star dungeon (the exe's `Dungeon_Master`): a kit holding [`MASTER_QUEST`], never
    /// drawn ([`OutOfDraw::FiveStar`]). Only its world map record takes this class
    /// ([`PlacedDungeon::five_star`]); its draw keeps its kind's, so that [`Kits::digest`] holds.
    #[serde(rename = "five_star")]
    FiveStar,
    /// A trader ship on the sea (the Drowned World's `lair_isletreasure_vendor`): placed by its
    /// layer alone, never drawn, with no map record and no mob, its merchants standing as a
    /// mob-less dungeon's stations (notes/water/plan.md D13b). Listed last for [`Kits::digest`]'s
    /// bytes.
    Ship,
    /// A UGC prop (a zone's `*_ugc_props` layer, the archive's `poi/shrine/*/e_*`): placed by its
    /// layer alone, never drawn, with no map record and no mob (notes/water/plan.md D13a). Listed
    /// last for [`Kits::digest`]'s bytes.
    Prop,
}

impl KitClass {
    /// Whether a dungeon of it has no map record and no mob: a trader ship or a prop.
    #[must_use]
    pub fn unmapped(self) -> bool {
        matches!(self, Self::Ship | Self::Prop)
    }
}

/// Why the adventure placement never picks a kit, which stays placeable by name: the draw rules of
/// docs/worldgen.md section 9, in their order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutOfDraw {
    /// No biome, or a class never drawn.
    NoBiome,
    /// No boss spot (tag 3 or 4), so it could never be cleared.
    NoBoss,
    /// An archive kit with a piece that did not load: the client refuses such a kit (FACT,
    /// `FUN_140529490`, "One or more pieces failed to load").
    PieceMissing,
    /// A five-star kit, holding [`MASTER_QUEST`]: trvd has no five-star mode.
    FiveStar,
    /// data/kits.yaml leaves it out.
    Owner,
    /// A developer's copy, by data/kits.yaml's patterns.
    Test,
    /// An event's kit (data/kits.yaml `events`) while `world.live_events` does not name it.
    Event,
    /// An exact copy of a kit an earlier source holds.
    Copy,
    /// A kit the Shadow Tower places itself (data/shadow_tower.yaml: its rooms, Pinnacles and
    /// lobby), none of which stands in an adventure world. Tested first, listed last
    /// so that the other reasons keep their bytes in [`Kits::digest`].
    Tower,
    /// No layout can be assembled from it ([`may_assemble`]). Listed last for
    /// [`Kits::digest`]'s bytes.
    NoLayout,
}

/// The master quest's tag, which marks a five-star kit (FACT, the exe's tag names).
pub const MASTER_QUEST: u8 = 77;

/// Hard dirt and hard stone, the kinds an adventure dungeon's dirt (1) and stone (3) take
/// (FACT, the exe's block types).
pub const HARD_DIRT_KIND: u16 = 50;
/// See [`HARD_DIRT_KIND`].
pub const HARD_STONE_KIND: u16 = 51;

/// How the adventure placement takes a kit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KitDraw {
    /// The biomes it stands in.
    pub biomes: Vec<Biome>,
    /// What it is in the game.
    pub class: KitClass,
    /// Why the placement never picks it, if so.
    pub out: Option<OutOfDraw>,
    /// The design it is drawn as, before its variation: [`kit_design`], or that of the kit a
    /// captured lair was cut from ([`Kits::linked`]).
    pub design: String,
    /// The live event whose draw holds it (data/kits.yaml `events`), if any
    /// ([`Kits::for_events`]).
    pub event: Option<String>,
}

impl KitDraw {
    /// `kit`'s draw in `biomes`, or its event's (data/kits.yaml `event_biomes`), of `class`, the
    /// draw rules of every source applied, `live` the events on, and an archive's piece rule too.
    fn of(kit: &Kit, biomes: Vec<Biome>, class: KitClass, archive: bool, live: &[String]) -> Self {
        let biomes = KitData::builtin().event_biomes(&kit.name, biomes);
        let tags = || kit.pieces.iter().flat_map(|piece| &piece.shape.tags);
        let boss = |tag: &Joint| matches!(Spot::of(tag.number), Some(Spot::Quest | Spot::Boss));
        let out = if TowerData::builtin().places(&kit.name) {
            Some(OutOfDraw::Tower)
        } else if biomes.is_empty()
            || matches!(class, KitClass::Outpost | KitClass::Unused)
            || class.unmapped()
        {
            Some(OutOfDraw::NoBiome)
        } else if !tags().any(boss) {
            Some(OutOfDraw::NoBoss)
        } else if archive && !kit.skipped.is_empty() {
            Some(OutOfDraw::PieceMissing)
        } else if tags().any(|tag| tag.number == MASTER_QUEST) {
            Some(OutOfDraw::FiveStar)
        } else if !may_assemble(kit) {
            Some(OutOfDraw::NoLayout)
        } else {
            Self::chosen(&kit.name, live)
        };
        Self {
            biomes,
            class,
            out,
            design: kit_design(&kit.name).to_owned(),
            event: KitData::builtin().event_of(&kit.name).map(str::to_owned),
        }
    }

    /// The draw rules of data/kits.yaml for the kit `name`: left out, or an event's that `live`
    /// does not name.
    fn chosen(name: &str, live: &[String]) -> Option<OutOfDraw> {
        let data = KitData::builtin();
        let off = |event: &str| !live.iter().any(|on| on == event);
        let event = || {
            data.event_of(name)
                .is_some_and(off)
                .then_some(OutOfDraw::Event)
        };
        data.left_out_of(name).or_else(event)
    }

    /// A kit of `world.dungeons` or trvd's own: a lair by its type, else a large dungeon.
    fn by_kind(kit: &Kit) -> KitClass {
        match kit.kind {
            KitKind::Lair => KitClass::Lair,
            KitKind::Dungeon => KitClass::Large,
        }
    }
}

/// Whether `a`, whose cells `a_cells` gives, and `b`, whose cells `b_cells` gives, are one kit
/// read twice: one type and the same pieces, each with its name, uses, weight, joints, bounds,
/// collisions and cells, read only where all else is the same.
fn same_kit(a: &Kit, b: &Kit, a_cells: &dyn PieceSource, b_cells: &dyn PieceSource) -> bool {
    fn shape(piece: &KitPiece) -> impl PartialEq + '_ {
        let s = &piece.shape;
        let uses = (piece.quantity, piece.weight.to_bits());
        (
            uses,
            &s.name,
            s.plug,
            &s.sockets,
            &s.tags,
            s.bounds,
            &s.collisions,
            s.cells,
        )
    }
    let cells = |(p, q): (&KitPiece, &KitPiece)| {
        let (p, q) = (a_cells.cells(&p.shape), b_cells.cells(&q.shape));
        matches!((p, q), (Ok(p), Ok(q)) if p == q)
    };
    let pieces = || a.pieces.iter().zip(&b.pieces);
    a.kind == b.kind
        && a.pieces.len() == b.pieces.len()
        && pieces().all(|(p, q)| shape(p) == shape(q))
        && pieces().all(cells)
}

/// The kits, held for placing: by name.
#[derive(Clone)]
pub struct Kits {
    kits: Vec<Arc<Kit>>,
    /// Per kit, how the placement takes it.
    draws: Vec<KitDraw>,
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
            draws: Vec::new(),
            source: Arc::new(MemoryPieces::new()),
        }
    }

    /// `kits`, those of `world.dungeons`, whose cells `source` gives, each in its official biome
    /// or the one its name says ([`kit_biome`]) or else its parent folder's word (data/kits.yaml
    /// `folders`), `live`
    /// the events on, with the pieces data/kits.yaml's `pieces_added` names for it.
    #[must_use]
    pub fn new(kits: Vec<Kit>, source: Arc<dyn PieceSource>, live: &[String]) -> Self {
        let folders = &KitData::builtin().folders;
        let kits = kits.into_iter().map(with_added_pieces).map(|kit| {
            let parent = kit.folder.rsplit_once('/').map(|(parent, _)| parent);
            let word = parent.and_then(|parent| parent.rsplit('/').next());
            let by_folder = word.and_then(|word| folders.get(word));
            let biomes = match kit_biome(&kit.name) {
                Some(biome) => vec![biome],
                None => by_folder.map_or_else(Vec::new, |biomes| biomes.0.clone()),
            };
            let draw = KitDraw::of(&kit, biomes, KitDraw::by_kind(&kit), false, live);
            (Arc::new(kit), draw)
        });
        Self::of(kits, source)
    }

    /// `kits`, captured lairs whose cells `source` gives, each in the biome its name says
    /// ([`lair_biome`]), `live` the events on.
    #[must_use]
    pub fn lairs(kits: Vec<Kit>, source: Arc<dyn PieceSource>, live: &[String]) -> Self {
        let kits = kits.into_iter().map(|kit| {
            let biomes = lair_biome(&kit.name).into_iter().collect();
            let draw = KitDraw::of(&kit, biomes, KitClass::Lair, false, live);
            (Arc::new(kit), draw)
        });
        Self::of(kits, source)
    }

    /// `kits`, the dungeon archive's (`libretrv_content::dungeon::load_archive`), whose cells
    /// `source` gives, each in the biome of its path's land word and of its path's class
    /// (data/kits.yaml `folders`, `classes`), `live` the events on, with the pieces
    /// data/kits.yaml's `pieces_added` names for it.
    #[must_use]
    pub fn archive(kits: Vec<Kit>, source: Arc<dyn PieceSource>, live: &[String]) -> Self {
        let data = KitData::builtin();
        let kits = kits.into_iter().map(with_added_pieces).map(|kit| {
            let word = kit.name.split('/').nth(1).unwrap_or_default();
            let biomes = data
                .folders
                .get(word)
                .map_or_else(Vec::new, |b| b.0.clone());
            let draw = KitDraw::of(&kit, biomes, data.class_of(&kit.name), true, live);
            (Arc::new(kit), draw)
        });
        Self::of(kits, source)
    }

    /// `kits`, outposts (lone blueprints), each named by its blueprint's path and standing in its
    /// biome, whose cells `source` gives: placed by name ([`KitClass::Outpost`]), never drawn.
    #[must_use]
    pub fn outposts(kits: Vec<(String, Kit, Biome)>, source: Arc<dyn PieceSource>) -> Self {
        let kits = kits.into_iter().map(|(name, mut kit, biome)| {
            kit.name = name;
            let draw = KitDraw::of(&kit, vec![biome], KitClass::Outpost, false, &[]);
            (Arc::new(kit), draw)
        });
        Self::of(kits, source)
    }

    /// These kits and `other`'s, by name; a piece's cells come from this set's source, or else
    /// from `other`'s. A kit of `other` that is one of these read again stays out of the draw and
    /// takes that one's design, so that a captured lair cut from either is drawn as one design.
    #[must_use]
    pub fn join(self, other: Self) -> Self {
        let mut kits: Vec<(Arc<Kit>, KitDraw)> = self.kits.into_iter().zip(self.draws).collect();
        let earlier = kits.len();
        for (kit, mut draw) in other.kits.into_iter().zip(other.draws) {
            let first = kits[..earlier].iter().find(|(first, _)| {
                same_kit(first, &kit, self.source.as_ref(), other.source.as_ref())
            });
            if let Some((_, first)) = first {
                draw.design.clone_from(&first.design);
                draw.out = draw.out.or(Some(OutOfDraw::Copy));
            }
            kits.push((kit, draw));
        }
        Self::of(kits, Arc::new(Joined(self.source, other.source)))
    }

    /// `kits`, whose cells `source` gives, each in the draws of the biomes given, a lair by its
    /// type, else a large dungeon.
    #[must_use]
    pub fn with_biomes(kits: Vec<(Kit, Vec<Biome>)>, source: Arc<dyn PieceSource>) -> Self {
        let kits = kits.into_iter().map(|(kit, biomes)| {
            let (class, out) = (KitDraw::by_kind(&kit), None);
            let design = kit_design(&kit.name).to_owned();
            let draw = KitDraw {
                biomes,
                class,
                out,
                design,
                event: None,
            };
            (Arc::new(kit), draw)
        });
        Self::of(kits, source)
    }

    fn of(
        kits: impl IntoIterator<Item = (Arc<Kit>, KitDraw)>,
        source: Arc<dyn PieceSource>,
    ) -> Self {
        let mut kits: Vec<(Arc<Kit>, KitDraw)> = kits.into_iter().collect();
        kits.sort_by(|a, b| a.0.name.cmp(&b.0.name));
        let (kits, draws) = kits.into_iter().unzip();
        Self {
            kits,
            draws,
            source,
        }
    }

    /// The kits in `biome`'s draws, of every class, by name.
    pub fn in_biome(&self, biome: Biome) -> impl Iterator<Item = &Arc<Kit>> {
        self.draws()
            .filter(move |(_, draw)| draw.out.is_none() && draw.biomes.contains(&biome))
            .map(|(kit, _)| kit)
    }

    /// The kits of `class` in `biome`'s draw, by name.
    pub fn in_draw(&self, biome: Biome, class: KitClass) -> impl Iterator<Item = &Arc<Kit>> {
        self.draws()
            .filter(move |(_, draw)| {
                draw.out.is_none() && draw.class == class && draw.biomes.contains(&biome)
            })
            .map(|(kit, _)| kit)
    }

    /// The first kit named `name`.
    #[must_use]
    pub fn named(&self, name: &str) -> Option<&Arc<Kit>> {
        let first = self
            .kits
            .partition_point(|known| known.name.as_str() < name);
        self.kits.get(first).filter(|kit| kit.name == name)
    }

    /// Where `kit`, one of these, lies among them.
    fn index_of(&self, kit: &Arc<Kit>) -> Option<usize> {
        let first = self.kits.partition_point(|known| known.name < kit.name);
        let mut named = (first..self.kits.len()).take_while(|&i| self.kits[i].name == kit.name);
        named.find(|&i| Arc::ptr_eq(&self.kits[i], kit))
    }

    /// The class of `kit`, one of these ([`KitDraw::class`]), else its type's.
    #[must_use]
    pub fn class_of(&self, kit: &Arc<Kit>) -> KitClass {
        let found = self.index_of(kit);
        found.map_or_else(|| KitDraw::by_kind(kit), |i| self.draws[i].class)
    }

    /// The design `kit`, one of these, is drawn as ([`KitDraw::design`]), else [`kit_design`]'s.
    #[must_use]
    pub fn design_of<'a>(&'a self, kit: &'a Arc<Kit>) -> &'a str {
        let found = self.index_of(kit);
        found.map_or_else(|| kit_design(&kit.name), |i| &self.draws[i].design)
    }

    /// These captured lairs ([`Kits::lairs`]), each joined to the kit of `kits` it was cut from
    /// (docs/worldgen.md section 9; data/kits.yaml's `cut_lairs.share`), drawn as its design's
    /// variation where `live` lets it; with each its link.
    #[must_use]
    pub fn linked(mut self, kits: &Self, live: &[String]) -> (Self, Vec<Link>) {
        let found = cuts::links(&self, kits, &KitData::builtin().cut_lairs);
        let mut links = Vec::new();
        for (index, found) in found {
            let draw = &mut self.draws[index];
            let kit = match found {
                cuts::Found::Kit(i, share) => {
                    let (kit, of) = (&kits.kits[i], &kits.draws[i]);
                    draw.design.clone_from(&of.design);
                    draw.class = of.class;
                    draw.out = draw.out.or_else(|| KitDraw::chosen(&kit.name, live));
                    draw.event = KitData::builtin().event_of(&kit.name).map(str::to_owned);
                    Some((kit.name.clone(), share))
                }
                cuts::Found::Nothing | cuts::Found::GaveUp => None,
            };
            let (lair, gave_up) = (self.kits[index].name.clone(), found == cuts::Found::GaveUp);
            links.push(Link { lair, kit, gave_up });
        }
        (self, links)
    }

    /// These kits with the draws of the events `live` names in and those of the events it does
    /// not name out ([`OutOfDraw::Event`]), whatever events they were read with; a kit left out
    /// for another reason stays out. A world made while an event is on draws its dungeons.
    #[must_use]
    pub fn for_events(&self, live: &[String]) -> Self {
        let mut kits = self.clone();
        for draw in &mut kits.draws {
            if let Some(event) = &draw.event
                && matches!(draw.out, None | Some(OutOfDraw::Event))
            {
                let off = !live.iter().any(|on| on == event);
                draw.out = off.then_some(OutOfDraw::Event);
            }
        }
        kits
    }

    /// The kits, by name.
    #[must_use]
    pub fn list(&self) -> &[Arc<Kit>] {
        &self.kits
    }

    /// The kits, by name, each with how the placement takes it.
    pub fn draws(&self) -> impl Iterator<Item = (&Arc<Kit>, &KitDraw)> {
        self.kits.iter().zip(&self.draws)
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

    /// A digest of the kits' names, types, draws and pieces' shapes, for the terrain's profile:
    /// stored edits sit on the ground they make.
    #[must_use]
    pub fn digest(&self) -> u64 {
        let mut digest = crate::columns::FNV_START;
        let mut seen = HashSet::new();
        for (kit, draw) in self.draws() {
            crate::columns::fnv(&mut digest, kit.name.as_bytes());
            crate::columns::fnv(&mut digest, &[kit.kind as u8]);
            for biome in &draw.biomes {
                crate::columns::fnv(&mut digest, biome.name().as_bytes());
            }
            let out = draw.out.map_or(0, |out| out as u8 + 1);
            crate::columns::fnv(&mut digest, &[draw.class as u8, out]);
            // A link's design; a kit's own leaves the digest as it was.
            if draw.design != kit_design(&kit.name) {
                crate::columns::fnv(&mut digest, draw.design.as_bytes());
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

/// `kit` with the pieces data/kits.yaml's `pieces_added` names for it, read from its folder
/// ([`with_pieces`]), each of its row's weight, else 1 (ours, as a section without one).
fn with_added_pieces(kit: Kit) -> Kit {
    let Some(added) = KitData::builtin().pieces_added.get(&kit.name) else {
        return kit;
    };
    let entries: Vec<KitEntry> = (added.iter())
        .map(|piece| KitEntry {
            section: format!("pieces_added {}", piece.blueprint),
            blueprint: piece.blueprint.clone(),
            quantity: Some(piece.quantity),
            weight: piece.weight.unwrap_or(1.0),
        })
        .collect();
    with_pieces(kit, &entries, &KitLimits::DEFAULT)
}

/// A captured lair's link ([`Kits::linked`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    /// The lair's name.
    pub lair: String,
    /// The kit it was cut from and the share of that kit's piece it holds, if any.
    pub kit: Option<(String, f64)>,
    /// Whether its match gave up, so that it links to none: a piece of it did not read, or it
    /// passed data/kits.yaml's `cut_lairs.box_cells` or `cut_lairs.work`.
    pub gave_up: bool,
}

mod cuts;
#[cfg(test)]
mod tests;

/// The biome `name`'s kit stands in: its official land by its exact name (data/kits.yaml
/// `kit_biomes`, WIKI or OBSERVED), else by the words of its name (`name_words`; ours: the
/// download names no biome), the first word the name holds deciding; a kit neither names stands
/// nowhere.
#[must_use]
pub fn kit_biome(name: &str) -> Option<Biome> {
    let name = name.to_ascii_lowercase();
    let data = KitData::builtin();
    if let Some(&biome) = data.kit_biomes.get(&name) {
        return Some(biome);
    }
    data.name_words
        .iter()
        .find(|(word, _)| name.contains(word.as_str()))
        .map(|&(_, biome)| biome)
}

/// The biome a captured lair stands in by its name, `{biome}_{number}_{letter}` (`trvcap
/// lairs`): its first part a biome's [`Biome::name`] or a word of data/kits.yaml `lair_words`.
/// An outpost (`outpost_...`) or a name of another form stands nowhere, placeable by name only.
#[must_use]
pub fn lair_biome(name: &str) -> Option<Biome> {
    let (word, _) = lair_name(name)?;
    let named = Biome::ALL.into_iter().find(|biome| biome.name() == word);
    named.or_else(|| {
        KitData::builtin()
            .lair_words
            .iter()
            .find(|(lair, _)| lair == word)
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

/// A tag's meaning to trvd: the exe's `KBlockTag` names (FACT, the table at `0x14135a220`: 0
/// Lighting, 1 NPC, 2 Treasure, 3 Quest, 4 BossQuest, 5 SmallBlocker, 6 LargeBlocker, 7 Teleporter,
/// 8 QuestTeleporter, 9 Sign, 10 QuestSpawnLocation, 11 QuestTeleporterOutside); 5 and 6 are
/// collision volumes and mean nothing here. A tag's number is its voxel's blue byte, red and green
/// 0 (OBSERVED, all 1,283 tag-7 voxels of the archive): a portal's link comes from the layout
/// ([`crate::dungeon_runs::PortalPlan`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Spot {
    /// 1 (NPC): a mob stands here.
    Enemy,
    /// 3 (Quest): a lesser boss.
    Quest,
    /// 4 (BossQuest): the dungeon's boss.
    Boss,
    /// 7 (Teleporter): a teleporter stands here.
    Teleporter,
    /// 8 (QuestTeleporter): the "Dungeon Exit Portal" comes here at the quest's end.
    Completion,
    /// 10 (QuestSpawnLocation): a Radiant Ruins prism stands here while its Dark Heart runs
    /// (OBSERVED: 680 of the 680 prism cells in fitted lair pieces lay on tag 10, and each Dark
    /// Heart's prisms were as many as its layout's tag 10).
    Prism,
    /// 11 (QuestTeleporterOutside): the "Dungeon Complete Portal" comes here at the quest's end,
    /// outside the dungeon.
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
            10 => Some(Self::Prism),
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
    /// What it is in the game: its kit's class in the kits a ground placed it from
    /// ([`Kits::class_of`]), else its type's.
    pub class: KitClass,
    /// Its pieces' footprints in the world, and their box.
    boxes: Vec<([i32; 2], [i32; 2])>,
    extent: ([i32; 2], [i32; 2]),
    /// How far around its footprints the ground eases back to the natural ground, in blocks.
    ramp: i32,
    /// Whether it stands in the air ([`PlacedDungeon::at_height`]).
    in_air: bool,
    /// Whether it stands on the sea ([`PlacedDungeon::afloat`]).
    afloat: bool,
    /// Whether its floor lies on its ground's upper level ([`PlacedDungeon::upper`]).
    upper: bool,
    /// Whether its record stands at its union box's centre ([`PlacedDungeon::with_box_record`]).
    box_record: bool,
    /// Whether its cells fill whole spans of its block columns ([`PlacedDungeon::with_whole_spans`]).
    whole_spans: bool,
    /// Whether its carves stand as fake air ([`PlacedDungeon::with_fake_air`]).
    fake_air: bool,
    /// Whether its record stands at its first quest spot ([`PlacedDungeon::with_quest_record`]).
    quest_record: bool,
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
            class: KitDraw::by_kind(&kit),
            kit,
            layout,
            origin,
            boxes,
            extent,
            ramp: 0,
            in_air: false,
            afloat: false,
            upper: false,
            box_record: false,
            whole_spans: false,
            fake_air: false,
            quest_record: false,
        }
    }

    /// This dungeon with its map record at its union box's centre ([`PlacedDungeon::box_centre`]):
    /// an adventure2 world's large dungeons and its pads with `record: box_centre` (OBSERVED,
    /// notes/sky/gap-1-1.md section 4: exact on 9 Skylands and the Drowned World's Larges, the
    /// record not one offset per kit).
    #[must_use]
    pub fn with_box_record(self) -> Self {
        Self {
            box_record: true,
            ..self
        }
    }

    /// This dungeon with its cells filling the whole span of each block column they stand in, from
    /// its lowest cell to its highest, and nothing cleared outside the spans: an adventure2
    /// world's large dungeons and dragon lairs, placed whole, foundations included
    /// (notes/water/plan.md D10; OBSERVED, the Drowned World's crescentisle: air between its cells
    /// under its floor).
    #[must_use]
    pub fn with_whole_spans(self) -> Self {
        Self {
            whole_spans: true,
            ..self
        }
    }

    /// This dungeon with its map record at its first quest spot (tag 3), else its first boss spot
    /// (tag 4): an adventure2 world's lairs (OBSERVED, notes/sky/gap-1-6.md section 3.4: tag 3,
    /// tag 4 in the two kits without one, `radiant/water` and `undead/mushroom`).
    #[must_use]
    pub fn with_quest_record(self) -> Self {
        Self {
            quest_record: true,
            ..self
        }
    }

    /// Whether its record stands at its union box's centre ([`PlacedDungeon::with_box_record`]).
    #[must_use]
    pub fn box_record(&self) -> bool {
        self.box_record
    }

    /// This dungeon with its carves (kind 39) standing as fake air ([`FAKE_AIR`]) in place of plain
    /// air: an adventure2 world's pads (OBSERVED, the Drowned World's start pad's 834 kind-39 cells
    /// sent as kind 0, data `0x60000000`, in the chunks holding other cells, notes/water/gap-2-10.md
    /// section 12).
    #[must_use]
    pub fn with_fake_air(self) -> Self {
        Self {
            fake_air: true,
            ..self
        }
    }

    /// The union of its pieces' boxes in the world, its lowest corner and its highest, the highest
    /// exclusive: each piece's local `[min, max + 1]` with both corners turned as points about the
    /// piece's origin (notes/sky/gap-1-1.md section 4, OBSERVED: the death-knight dungeon's quest
    /// box is exactly this union).
    #[must_use]
    pub fn union_box(&self) -> ([i32; 3], [i32; 3]) {
        let (mut low, mut high) = ([i32::MAX; 3], [i32::MIN; 3]);
        for placed in &self.layout.placed {
            let bounds = self.kit.pieces[placed.piece].shape.bounds;
            let a = placed.at(bounds.min);
            let b = placed.at(bounds.max.map(|v| v + 1));
            for axis in 0..3 {
                low[axis] = low[axis].min(a[axis]).min(b[axis]);
                high[axis] = high[axis].max(a[axis]).max(b[axis]);
            }
        }
        (self.world(low), self.world(high))
    }

    /// The floor of its union box's centre ([`PlacedDungeon::union_box`]), per axis.
    #[must_use]
    pub fn box_centre(&self) -> [i32; 3] {
        let (low, high) = self.union_box();
        [0, 1, 2].map(|axis| (low[axis] + high[axis]).div_euclid(2))
    }

    /// This dungeon as one of `class`.
    #[must_use]
    pub fn with_class(self, class: KitClass) -> Self {
        Self { class, ..self }
    }

    /// This dungeon with its floor ([`PlacedDungeon::floor`]) at `floor`, its root's plug one cell
    /// above it. Its footprints, in x and z only, stay.
    #[must_use]
    pub(crate) fn with_floor(self, floor: i32) -> Self {
        let [x, _, z] = self.origin;
        Self {
            origin: [x, floor + 1, z],
            ..self
        }
    }

    /// This dungeon with its root's plug at the height `y`, in the air: no floor is flattened under
    /// it and no ramp eases around it, and its cells fill whole spans of its block columns
    /// ([`PlacedDungeon::cells`]). Its footprints, in x and z only, stay.
    #[must_use]
    pub(crate) fn at_height(self, y: i32) -> Self {
        let [x, _, z] = self.origin;
        Self {
            origin: [x, y, z],
            ramp: 0,
            in_air: true,
            ..self
        }
    }

    /// This dungeon standing on the sea, whose top cell lies at `top`: its floor there, its root's
    /// plug one cell above it, and no ramp. The ground under it stays its own, under the sea, but
    /// where its cells and the air between them stand ([`PlacedDungeon::cells`]; OBSERVED, the aw
    /// capture: the plugs of the 8 matched roots of the Lost Isles' large dungeons at y 61; under
    /// crescentisle's floor, 2,650 and 2,637 cells of air between its cells and 3 and 16 of
    /// water). Its footprints, in x and z only, stay.
    #[must_use]
    pub(crate) fn on_sea(self, top: i32) -> Self {
        let [x, _, z] = self.origin;
        Self {
            origin: [x, top + 1, z],
            ramp: 0,
            afloat: true,
            ..self
        }
    }

    /// Whether it stands on the sea (`PlacedDungeon::on_sea`): no ground is flattened under it.
    #[must_use]
    pub fn afloat(&self) -> bool {
        self.afloat
    }

    /// The box its pieces fill in the world, its lowest cell and its highest, both inclusive.
    #[must_use]
    pub fn bounds(&self) -> ([i32; 3], [i32; 3]) {
        let (low, high) = self.layout.bounds(&self.kit);
        (self.world(low), self.world(high))
    }

    /// This dungeon standing on its ground's upper level ([`PlacedDungeon::upper`]).
    #[must_use]
    pub(crate) fn on_upper(self) -> Self {
        Self {
            upper: true,
            ..self
        }
    }

    /// Whether its kit is a five-star dungeon's: a piece holds the master quest's tag
    /// [`MASTER_QUEST`] (FACT, the exe's tag names). The draw never picks one
    /// ([`OutOfDraw::FiveStar`]); an admin places one by name (`trvctl world dungeon place`).
    #[must_use]
    pub fn five_star(&self) -> bool {
        let mut tags = self.kit.pieces.iter().flat_map(|piece| &piece.shape.tags);
        tags.any(|tag| tag.number == MASTER_QUEST)
    }

    /// Whether its floor lies on its ground's upper level, a slab over the ground's lower one (the
    /// Sundered Uplands' plates): the world map's record then sets f6 (INFERRED, research w2
    /// section 6: 4 of the 5 records of the two-level zones that set it stood over y 100).
    #[must_use]
    pub fn upper(&self) -> bool {
        self.upper
    }

    /// This dungeon with the ground easing back from its floor over `ramp` blocks around its
    /// footprints ([`PlacedDungeon::ramp`]).
    #[must_use]
    pub(crate) fn with_ramp(self, ramp: i32) -> Self {
        Self { ramp, ..self }
    }

    /// How far around its footprints, in blocks along x or z ([`PlacedDungeon::reach`]), the
    /// ground eases back from its floor to the natural ground: 0, none, but for a ground's.
    #[must_use]
    pub fn ramp(&self) -> i32 {
        self.ramp
    }

    /// The blocks from the block column `(x, z)` to its nearest piece's footprint, the larger of
    /// the gaps along x and along z: 0 inside one.
    #[must_use]
    pub fn reach(&self, x: i32, z: i32) -> i32 {
        let gap = |at: i32, low: i32, high: i32| (low - at).max(at - high).max(0);
        self.boxes
            .iter()
            .map(|(low, high)| gap(x, low[0], high[0]).max(gap(z, low[1], high[1])))
            .min()
            .unwrap_or(i32::MAX)
    }

    /// Where its record on the world map stands (docs/worldgen.md section 9): a large dungeon's at
    /// its root's plug (its official anchor holds no tag or plug, OBSERVED; the rule is UNKNOWN),
    /// an outpost's at its root piece's own origin (OBSERVED aw: 42 of 42 of the Uplands' shroom
    /// outposts' records, 12 or 10 cells under their plugs), any other's at its boss
    /// ([`crate::dungeon_runs::boss_of`]; OBSERVED, the official record is its quest chest's cell,
    /// in 95 of 131 matched lairs their tag 3's), else at its plug.
    /// One with [`PlacedDungeon::with_box_record`] at its box's centre, one with
    /// [`PlacedDungeon::with_quest_record`] at its first quest spot.
    #[must_use]
    pub fn record_spot(&self) -> [i32; 3] {
        if self.box_record {
            return self.box_centre();
        }
        let quest = |(spot, _): &&(Spot, [i32; 3])| *spot == Spot::Quest;
        if self.quest_record
            && let Some(&(_, at)) = self.spots().iter().find(quest)
        {
            return at;
        }
        match self.class {
            KitClass::Large => self.origin,
            KitClass::Outpost => {
                (self.layout.placed.first()).map_or(self.origin, |root| self.world(root.offset))
            }
            _ => crate::dungeon_runs::boss_of(self).unwrap_or(self.origin),
        }
    }

    /// The kit's type.
    #[must_use]
    pub fn kind(&self) -> KitKind {
        self.kit.kind
    }

    /// Whether it stands in the air, with no floor (an admin's placing at a height).
    #[must_use]
    pub fn in_air(&self) -> bool {
        self.in_air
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
    /// quarter turns plus its piece's, each turning +z as [`turn`] does (0 faces +z, 1 +x;
    /// INFERRED: the one reading under which the four Pinnacle kits' Titans face their rooms).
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

    /// Its prism spots (tag 10) in the world, in placing order, each with its quarter turns: its
    /// tag's plus its piece's, as [`PlacedDungeon::boss_spot`]'s.
    #[must_use]
    pub fn prism_spots(&self) -> Vec<([i32; 3], u8)> {
        let tags = self.layout.placed.iter().flat_map(|placed| {
            let tags = self.kit.pieces[placed.piece].shape.tags.iter();
            tags.map(move |tag| (tag, placed))
        });
        let prisms = tags.filter(|(tag, _)| Spot::of(tag.number) == Some(Spot::Prism));
        let prisms = prisms.map(|(tag, placed)| {
            let turns = (tag.turns + placed.turns) & 3;
            (self.world(placed.at(tag.pos)), turns)
        });
        prisms.collect()
    }

    /// Its spots in the world in its pieces named `piece`, in placing order.
    #[must_use]
    pub fn spots_in(&self, piece: &str) -> Vec<(Spot, [i32; 3])> {
        let parts = self.layout.placed.iter().enumerate();
        let named = parts.filter(|(_, placed)| self.kit.pieces[placed.piece].shape.name == piece);
        let spots = named.flat_map(|(part, _)| self.spots_of(part));
        spots.collect()
    }

    /// The box of its first part that holds a spot at `at`, in the world, its lowest cell and its
    /// highest; `None` when no part does.
    #[must_use]
    pub fn part_box(&self, at: [i32; 3]) -> Option<([i32; 3], [i32; 3])> {
        let parts = self.layout.placed.iter().enumerate();
        let (_, placed) = parts
            .into_iter()
            .find(|&(part, _)| self.spots_of(part).iter().any(|&(_, spot)| spot == at))?;
        let (low, high) = placed.bounds(&self.kit.pieces[placed.piece].shape);
        Some((self.world(low), self.world(high)))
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
    /// holds a [`STATIONARY_TAG`] cell, at the centre of its such cell on the column of the part's
    /// boss spot, else of its first, at the cell's own height (ours: the Dreadnought's arena holds
    /// two, both at its centre, FACT; one keeps one bomb). OBSERVED 103-463
    /// capture: its 3 reticles stood on the boss spot's column, 1 over its floor, and
    /// its 4 leaps landed there (INFERRED the kit's cell from the chest's).
    #[must_use]
    pub fn stationary_targets(&self) -> Vec<[f32; 3]> {
        let parts = self.layout.placed.iter().enumerate();
        let marked = parts.filter_map(|(part, placed)| {
            let tags = &self.kit.pieces[placed.piece].shape.tags;
            let cells = tags.iter().filter(|tag| tag.number == STATIONARY_TAG);
            let cells: Vec<[i32; 3]> = cells.map(|tag| self.world(placed.at(tag.pos))).collect();
            let spots = self.spots_of(part);
            let boss = spots.iter().find(|(spot, _)| *spot == Spot::Boss);
            let on_column =
                |cell: &&[i32; 3]| boss.is_some_and(|(_, at)| [cell[0], cell[2]] == [at[0], at[2]]);
            let cell = cells.iter().find(on_column).or(cells.first())?;
            Some(crate::dungeon_runs::stand(*cell))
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
        self.meets([x, z], [x, z], margin)
    }

    /// Whether the box of block columns from `low` to `high`, both inclusive, meets a piece's
    /// footprint, `margin` blocks around it included.
    #[must_use]
    pub fn meets(&self, low: [i32; 2], high: [i32; 2], margin: i32) -> bool {
        let meets = |(at_low, at_high): &([i32; 2], [i32; 2])| {
            (0..2).all(|axis| {
                high[axis] >= at_low[axis] - margin && low[axis] <= at_high[axis] + margin
            })
        };
        meets(&self.extent) && self.boxes.iter().any(meets)
    }

    /// The objects its pieces place ([`libretrv_content::dungeon::PieceObject`]), in the world, each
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
                    // Its facing in the piece, turned with it: a piece's quarter turn is a
                    // stamp's (`turn`), an object's the other way.
                    rotation: (anchor_object_turns(object.turns) + inverse(placed.turns)) & 3,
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
    ) -> Result<Vec<([i32; 3], Cell, PieceSwitch)>, WorldError> {
        let mut switches = Vec::new();
        for placed in &self.layout.placed {
            for switch in &source.cells(&self.kit.pieces[placed.piece].shape)?.switches {
                let at = self.world(placed.at(switch.cell.pos));
                let cell = world_cell(&switch.cell, placed.turns, false);
                switches.push((at, cell, switch.clone()));
            }
        }
        Ok(switches)
    }

    /// Its cells in the world as a POI's stamp writes them, by block column with their records:
    /// every voxel of its own kind and colour, turned with its piece, with the no-item and
    /// protected bits (OBSERVED: a minigame map's 776 columns hold the archive blueprint's kinds
    /// unchanged, each cell with bits 29 and 30), its tags left out, a carve's air kept, and a
    /// record as `record` gives it from the cell's kind and its blueprint body.
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidContent`] when a piece's cells cannot be read.
    pub fn poi_cells(
        &self,
        source: &dyn PieceSource,
        record: impl Fn(u16, &[u8]) -> Vec<u8>,
    ) -> Result<DungeonCells, WorldError> {
        let mut columns: HashMap<(i32, i32), HashMap<i32, Option<Cell>>> = HashMap::new();
        let mut records: HashMap<(i32, i32), HashMap<i32, Vec<u8>>> = HashMap::new();
        for placed in &self.layout.placed {
            let cells = source.cells(&self.kit.pieces[placed.piece].shape)?;
            for carve in &cells.carves {
                let [x, y, z] = self.world(placed.at(*carve));
                columns.entry((x, z)).or_default().entry(y).or_insert(None);
            }
            for cell in &cells.cells {
                let [x, y, z] = self.world(placed.at(cell.pos));
                if !(0..256).contains(&y) {
                    continue;
                }
                let turn = ((cell.data >> 27) + u32::from(placed.turns)) & 3;
                let data = (cell.data & !(3 << 27)) | turn << 27;
                let stamped = Cell {
                    kind: cell.kind,
                    data: data | NO_ITEM_CELL_BIT | PROTECTED_CELL_BIT,
                    light: SOLID_LIGHT,
                };
                columns.entry((x, z)).or_default().insert(y, Some(stamped));
                let column = records.entry((x, z)).or_default();
                match cells.records.get(&cell.pos) {
                    Some(body) => column.insert(y, record(cell.kind, body)),
                    None => column.remove(&y),
                };
            }
        }
        Ok(DungeonCells {
            traps: Vec::new(),
            columns: (columns.into_iter())
                .map(|(at, cells)| (at, rising(cells)))
                .collect(),
            records: (records.into_iter())
                .filter(|(_, column)| !column.is_empty())
                .map(|(at, column)| (at, rising(column)))
                .collect(),
        })
    }

    /// Where its tags of `number` stand in the world, in placing order.
    #[must_use]
    pub fn tagged(&self, number: u8) -> Vec<[i32; 3]> {
        (self.layout.tags(&self.kit).into_iter())
            .filter(|(tag, _)| *tag == number)
            .map(|(_, at)| self.world(at))
            .collect()
    }

    /// Its cells in the world by block column, with their records and where its traps stand, in
    /// which part: `Some` a block, `None` air: a carve's, a spot's (INFERRED: a mob or the boss
    /// stands at its tag) or, `on_ground`, a cell at or under the floor between its block column's
    /// lowest and highest block or carve that no piece writes (not for a [`Kit::captured`] lair). A
    /// later piece's cell or carve takes an earlier one's place, so a carve cuts an earlier piece's
    /// blocks and a block fills an earlier piece's carve. `on_ground` on an
    /// adventure world's ground, where also a kit's dirt and stone stand as hard dirt and hard
    /// stone ([`HARD_DIRT_KIND`], [`HARD_STONE_KIND`]); a Shadow Tower room's keep their kinds.
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidContent`] when a piece's cells cannot be read.
    pub fn cells(
        &self,
        source: &dyn PieceSource,
        on_ground: bool,
    ) -> Result<DungeonCells, WorldError> {
        let mut columns: HashMap<(i32, i32), HashMap<i32, Option<Cell>>> = HashMap::new();
        let mut records: HashMap<[i32; 3], Vec<u8>> = HashMap::new();
        let mut parts: HashMap<[i32; 3], usize> = HashMap::new();
        let mut spots: Vec<[i32; 3]> = Vec::new();
        for (part, placed) in self.layout.placed.iter().enumerate() {
            let shape = &self.kit.pieces[placed.piece].shape;
            let cells = source.cells(shape)?;
            // A prism spot (tag 10) is air only in a lair in the air, the Sky Realm's: other kits
            // of the archive hold tag 10 too (candy, the egg hunt, the snowfest trees), meaning
            // nothing there.
            let tags = shape.tags.iter().filter(|tag| match Spot::of(tag.number) {
                Some(Spot::Prism) => self.in_air,
                Some(_) => true,
                None => false,
            });
            spots.extend(tags.map(|tag| self.world(placed.at(tag.pos))));
            // A carve writes its air as a block writes its cell ([`stamp`]).
            let carved = self.fake_air.then_some(FAKE_AIR);
            for carve in &cells.carves {
                let [x, y, z] = self.world(placed.at(*carve));
                if stamp(columns.entry((x, z)).or_default(), y, carved) {
                    records.remove(&[x, y, z]);
                }
            }
            for cell in &cells.cells {
                let [x, y, z] = self.world(placed.at(cell.pos));
                let written = Some(world_cell(cell, placed.turns, on_ground));
                if !(0..256).contains(&y) || !stamp(columns.entry((x, z)).or_default(), y, written)
                {
                    continue;
                }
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
        // FACT (exe 103-457, `FUN_1408b5040`): the stamper records each block and carve it writes
        // by column, not a tag, and makes air of every cell between them; OBSERVED, 99.3 % of such
        // cells under the official ground are air and none is terrain. Ours: only on a ground, at
        // or under the floor, where nothing else leaves air there, and not for a captured lair,
        // whose air there is all carves. The exe's fill skips the 15/26/60 guard its piece writes
        // keep; `fits` keeps pieces at y 4 and up, so that cannot matter here.
        // In the air the whole span, as the exe's stamper does: no floor stands for the rooms over
        // it, and an island the dungeon meets is cut where its cells stand over and under it
        // (OBSERVED: no Radiant Ruins air current over a lair's source ran into an island's
        // stone).
        if on_ground && !self.kit.captured {
            let whole = self.in_air || self.whole_spans;
            let top = if whole { i32::MAX } else { self.floor() };
            for cells in columns.values_mut() {
                let (Some(&lo), Some(&hi)) = (cells.keys().min(), cells.keys().max()) else {
                    continue;
                };
                for y in lo + 1..hi.min(top.saturating_add(1)) {
                    cells.entry(y).or_insert(None);
                }
            }
        }
        // A spot's air after the fill: a tag stretches no column's span.
        for [x, y, z] in spots {
            columns.entry((x, z)).or_default().entry(y).or_insert(None);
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
/// whatever its kind, but the ore ([`stamp_marks`]). OBSERVED: the official dungeons hold kind-23
/// cells, all with the bit, and no kind 24, where the kits hold types 21 and 24 and no 23; voxel
/// by voxel, 241 kit pieces matched at 140 places of the aw capture stood kind 23 at 96.8 % of
/// their 678,018 type-21 and 98.7 % of their 4,075 type-24 voxels (the client exe maps neither:
/// FACT, its one dungeon stamper is a developer tool that writes them unchanged); inside
/// the dungeons' boxes 66 to 96 % of
/// the grass carries the bit against 0.7 % outside, and snow and ice carry it inside the tundra
/// boxes (docs/research/drops.md section 1). A kit's dirt and stone get it too and, `hardened`,
/// become hard dirt and hard stone, 500 hardness where theirs is 200 ([`block_kinds`]): OBSERVED,
/// 78 % of the kits' dirt and 99.3 % of their stone voxels in 48 matched official lairs stood so,
/// with the bit, and the boxes' plain dirt and stone never carry it; what the official Shadow
/// Tower writes is UNKNOWN.
///
/// Its quarter turn, wire bits 27 and 28, turns with its piece (INFERRED from the captured lairs).
/// Small spikes (value 0) are written hard, as the official dungeons' are (OBSERVED), and a
/// switched trap starts on: being off is a state of the running world, not of a piece
/// ([`block_kinds::SWITCHED_TRAPS`]).
fn world_cell(cell: &PieceCell, turns: u8, hardened: bool) -> Cell {
    let kind = match cell.kind {
        21 | 24 => HARD_PLAZA_KIND,
        1 if hardened => HARD_DIRT_KIND,
        3 if hardened => HARD_STONE_KIND,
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
    Cell {
        kind,
        data: data | stamp_marks(kind, NO_ITEM_CELL_BIT),
        light: SOLID_LIGHT,
    }
}

/// A carve standing as fake air ([`PlacedDungeon::with_fake_air`]): kind 0 with the protected and
/// no-item bits, as the official server sends a pad's kind-39 cells (OBSERVED, module docs of
/// [`PlacedDungeon::with_fake_air`]); a chunk holding nothing else goes without cells, as the
/// packer sends any chunk of no solid cell (`crate::columns`).
pub const FAKE_AIR: Cell = Cell {
    kind: 0,
    data: PROTECTED_CELL_BIT | NO_ITEM_CELL_BIT,
    light: crate::columns::SKY_LIGHT,
};

/// Kinds no later write of a stamp takes the place of: bedrock and the indestructibles (FACT, exe
/// 103-457, `FUN_1408b5540` with the dungeon builder's flags).
const STAMP_KEEPS: [u16; 3] = [15, 26, 60];

/// Writes `cell` (`None` a carve's air) at `y` of a stamp's block column over whatever an earlier
/// piece wrote there, but a kind of [`STAMP_KEEPS`]; whether it wrote. FACT (exe 103-457,
/// `FUN_1408b5540`): the stamper writes a carve (FakeAir, 39) as air by the same write as a block,
/// piece by piece in placing order, root first and each piece before its children, so a later
/// piece's carve cuts an earlier piece's blocks and its block fills an earlier carve. OBSERVED,
/// the aw capture's one Lair_Spire, placed by its joints from its matched root: its boss room cut
/// 3,542 of its 3,743 carves out of the spire, and 169 of the other 200 stand under the room's own
/// later pillars and stalactites; its three rooms' 1,818 carves through the spire are all air.
fn stamp(column: &mut HashMap<i32, Option<Cell>>, y: i32, cell: Option<Cell>) -> bool {
    let kept = column
        .get(&y)
        .is_some_and(|old| old.is_some_and(|old| STAMP_KEEPS.contains(&old.kind)));
    if !kept {
        column.insert(y, cell);
    }
    !kept
}

/// A block column of a dungeon's cells, rising: `Some` a block, `None` a carve's air.
type CellColumn = Vec<(i32, Option<Cell>)>;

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
    pub fn column(&self, x: i32, z: i32) -> &[(i32, Option<Cell>)] {
        self.columns.get(&(x, z)).map_or(&[], Vec::as_slice)
    }

    /// Each block column it holds cells or air in, with the lowest and the highest of them.
    pub fn spans(&self) -> impl Iterator<Item = ((i32, i32), [i32; 2])> + '_ {
        (self.columns.iter())
            .filter_map(|(&at, cells)| Some((at, [cells.first()?.0, cells.last()?.0])))
    }

    /// Where its cells of `kind` stand.
    #[must_use]
    pub fn of_kind(&self, kind: u16) -> Vec<[i32; 3]> {
        let mut found: Vec<[i32; 3]> = (self.columns.iter())
            .flat_map(|(&(x, z), cells)| {
                (cells.iter())
                    .filter(move |(_, cell)| cell.is_some_and(|cell| cell.kind == kind))
                    .map(move |&(y, _)| [x, y, z])
            })
            .collect();
        found.sort_unstable();
        found
    }

    /// The block entities its cells carry in the block column `(x, z)`: height and body.
    #[must_use]
    pub fn records(&self, x: i32, z: i32) -> &[(i32, Vec<u8>)] {
        self.records.get(&(x, z)).map_or(&[], Vec::as_slice)
    }

    /// `cell` standing at `at` with its block entity `record` ([`crate::pads::Pads::with_stations`]).
    pub(crate) fn stand(&mut self, [x, y, z]: [i32; 3], cell: Cell, record: Vec<u8>) {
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
    pub fn at(&self, x: i32, y: i32, z: i32) -> Option<Option<Cell>> {
        let column = self.column(x, z);
        column
            .binary_search_by_key(&y, |(at, _)| *at)
            .ok()
            .map(|index| column[index].1)
    }

    /// Its cells with each block column, rising, as `change` leaves it.
    #[must_use]
    pub(crate) fn map_columns(mut self, mut change: impl FnMut(&mut CellColumn)) -> Self {
        self.columns.values_mut().for_each(&mut change);
        self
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

    /// About the bytes it holds: its maps' slots, its columns' rows, its records and its traps.
    #[must_use]
    pub fn bytes(&self) -> usize {
        use std::mem::size_of;
        // A map's slot: its key, its vector and a control byte.
        let slot = size_of::<(i32, i32)>() + size_of::<Vec<()>>() + 1;
        let rows = |column: &CellColumn| column.capacity() * size_of::<(i32, Option<Cell>)>();
        let records = |column: &RecordColumn| {
            let bodies: usize = column.iter().map(|(_, body)| body.capacity()).sum();
            column.capacity() * size_of::<(i32, Vec<u8>)>() + bodies
        };
        (self.columns.capacity() + self.records.capacity()) * slot
            + self.columns.values().map(rows).sum::<usize>()
            + self.records.values().map(records).sum::<usize>()
            + self.traps.capacity() * size_of::<([i32; 3], usize)>()
    }
}

/// trvd's own lairs, for worlds when no kit folder is configured (ours): one install blueprint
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
const OWN_LAIR_REACH: i32 = 3;

/// One of trvd's own lairs from `blueprint`: its plug at the middle of its lowest layer; the
/// boss and the completion portal on the ground in front of it, four mobs on the ground around
/// it (ours).
///
/// # Errors
///
/// [`WorldError::InvalidContent`] when the blueprint holds no cell.
fn own_lair(
    name: &str,
    path: &str,
    blueprint: &libretrv_content::Blueprint,
) -> Result<(Kit, PieceCells), WorldError> {
    let cells = libretrv_content::dungeon::piece_cells(blueprint);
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
        bounds: libretrv_content::blueprint::BoundingBox {
            min: [low[0] - r, low[1], low[2] - r],
            max: [high[0] + r, high[1], high[2] + r],
        },
        collisions: Vec::new(),
        cells: cells.cells.len(),
    };
    let kit = Kit {
        name: format!("own/{name}"),
        kind: KitKind::Lair,
        pieces: vec![KitPiece {
            shape: Arc::new(shape),
            quantity: 1,
            weight: 1.0,
        }],
        bounds: None,
        skipped: Vec::new(),
        folder: String::new(),
        captured: false,
    };
    Ok((kit, cells))
}

/// trvd's own lairs from the install ([`OWN_LAIRS`]); a blueprint the install lacks or that
/// does not decode is left out.
#[must_use]
pub fn own_lairs(install: &libretrv_content::Install) -> Kits {
    let mut source = MemoryPieces::new();
    let mut kits = Vec::new();
    for (path, biomes) in OWN_LAIRS {
        let Ok(bytes) = install.read(path) else {
            continue;
        };
        let Ok(blueprint) = libretrv_content::blueprint::decode(&bytes) else {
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
