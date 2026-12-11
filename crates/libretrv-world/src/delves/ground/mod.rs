//! `DelveGround`: the delve's ground, grown region by region (plan §1.2; D1a geometry, D1b
//! dressing). Region n (x from 832·n) holds one tier: a walk of 14 grid cells of 64³
//! ([`walk`]), a room template placed on each in one of 8 orientations ([`templates`]; the dungeon
//! archive's rooms in its tier's biome set ([`archive`], D1c), else [`fallback`]), the exit
//! markers ([`chevrons`]) and the cells around them ([`cells`]). A region is made once, when first asked for, from the run's seed and its number
//! alone, so region n is the same whatever was made before it; [`DelveGround::index`] gives what
//! the other units need of it ([`GroundIndex`]), every cell from the placed template's anchors.

pub mod archive;
pub mod cells;
pub mod chevrons;
pub mod coins;
pub mod dress;
pub mod fallback;
pub mod liquid;
pub mod ores;
pub mod spans;
pub mod templates;
pub mod walk;

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, OnceLock};

use libretrv_content::kiwi::{Anchor, Cell};
use serde::Deserialize;

use self::templates::{Class, Face, Orient, RoomSet, Rooms, Template};
use self::walk::WalkRule;
use super::DelveOrder;
use crate::DelveKind;
use crate::columns::{ColumnData, ShellTemplate};
use crate::error::WorldError;

/// data/delves/ground.yaml. Its file holds each value's source.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct GroundData {
    pub src: String,
    pub entry_columns: Vec<[i32; 2]>,
    pub walk: WalkRule,
    pub contract: Contract,
    pub filler: Filler,
    pub cells: CellRules,
    pub chunk: ChunkRules,
    pub start_variant: StartVariant,
    pub chevrons: ChevronData,
    pub god_strike: GodStrikeData,
}

/// ground.yaml `contract`: the openings every template meets (gap-1-8 §2).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Contract {
    pub side: [i32; 2],
    pub floor_y: i32,
    pub core_y: [i32; 2],
    pub hole: [i32; 2],
    pub hole_core: [i32; 2],
}

/// ground.yaml `filler`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Filler {
    pub stone: u16,
    pub stone_below: i32,
    pub void_data: u32,
    pub origin_columns: [i32; 2],
}

/// ground.yaml `cells`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct CellRules {
    pub valued_kinds: Vec<u16>,
    pub start_two: f64,
    pub sky: u16,
    pub covered: u16,
}

/// ground.yaml `chunk`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct ChunkRules {
    pub t_divisor: u32,
    pub t_max: u32,
    pub flag: u8,
    pub scaled_kinds: Vec<u16>,
}

/// ground.yaml `start_variant`: the start family per run mode.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct StartVariant {
    pub public: String,
    pub private: String,
}

/// ground.yaml `chevrons`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct ChevronData {
    pub square_shade: u8,
    pub default_tuple: [u8; 5],
    pub down_corners: Vec<(u8, u32)>,
    pub chroma_kind: u16,
    pub chroma_data: u32,
    pub chroma_prefab: String,
    pub plain_ring: [i32; 2],
}

/// ground.yaml `god_strike`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct GodStrikeData {
    pub kind: u16,
    pub data: u32,
    pub prefab: String,
}

/// The draws of the ground: splitmix64 of a counter (ours).
#[derive(Clone, Debug)]
pub struct Dice(u64);

impl Dice {
    /// Dice seeded with `seed`.
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// The next word.
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        crate::worldgen::mix(self.0)
    }

    /// A number in 0 to 1.
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// A number below `n` (0 for 0).
    pub fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next_u64() % n }
    }

    /// The index of one of `items` drawn by its weight; `None` for none, or no weight.
    pub fn weighted<T>(&mut self, items: &[(T, f64)]) -> Option<usize> {
        let total: f64 = items.iter().map(|(_, w)| w.max(0.0)).sum();
        if items.is_empty() || total <= 0.0 {
            return None;
        }
        let mut roll = self.unit() * total;
        for (k, (_, w)) in items.iter().enumerate() {
            roll -= w.max(0.0);
            if roll < 0.0 {
                return Some(k);
            }
        }
        items.iter().rposition(|(_, w)| *w > 0.0)
    }
}

/// One number of `parts` (ours).
#[must_use]
pub fn hash(parts: &[u64]) -> u64 {
    parts.iter().fold(0x5DE1_7E00_D1A0_0001, |h, &p| {
        crate::worldgen::mix(h ^ crate::worldgen::mix(p))
    })
}

/// How a tier's exits are marked: D2's tier plan says, from its path modifier (gap-2-7 §2;
/// plan.yaml's `path_mods` `marker`, [`crate::delves::plan::marks`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Marker {
    /// The square and its chevron or corners.
    #[default]
    Chevrons,
    /// NoChevrons ("Directionally Challenged"): plain path where the marker would be.
    NoChevrons,
    /// Chromacycled (`speedblocks`): the chevron and corner cells painted path (kind 175).
    Chroma,
}

/// The marker of region n (D2 plugs its tier plan in; [`DelveGround::with_marks`]).
pub type Marks = Arc<dyn Fn(u32) -> Marker + Send + Sync>;

/// What of a delve's order its ground is made from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DelveRun {
    /// The world's seed.
    pub seed: u64,
    /// The first tier's depth.
    pub depth: u32,
    /// Max Floors: regions 0 to `cap`.
    pub cap: u32,
    /// Its mode: its start variant.
    pub mode: DelveKind,
}

impl DelveRun {
    /// The run of `order` on a world of `seed`.
    #[must_use]
    pub fn of(order: &DelveOrder, seed: i64) -> Self {
        Self {
            seed: seed as u64,
            depth: order.depth,
            cap: order.cap,
            mode: order.mode,
        }
    }
}

/// A template placed on a grid cell of a region.
#[derive(Clone, Debug)]
pub struct Placement {
    /// Its family.
    pub template: Arc<Template>,
    /// Its orientation.
    pub orient: Orient,
    /// Its grid cell, region frame (gx, gy, gz).
    pub cell: [i32; 3],
    /// The world cell of its local (0, 0, 0).
    pub origin: [i32; 3],
    /// Its bits 27-28 value, 0-3.
    pub value: u32,
    /// The face the walk enters it by (none for the start).
    pub inward: Option<Face>,
    /// The face the walk leaves it by (none for the lair).
    pub out: Option<Face>,
}

impl Placement {
    /// The world cell of the family-frame cell `f`.
    #[must_use]
    pub fn world(&self, f: [i32; 3]) -> [i32; 3] {
        let [x, y, z] = self.orient.place(f);
        [x + self.origin[0], y + self.origin[1], z + self.origin[2]]
    }

    /// The family-frame cell of the world cell `p`.
    #[must_use]
    pub fn family(&self, p: [i32; 3]) -> [i32; 3] {
        let o = self.origin;
        self.orient.unplace([p[0] - o[0], p[1] - o[1], p[2] - o[2]])
    }

    /// The cell it writes at the world cell `p` (light 0), its value in bits 27-28 of the kinds that
    /// carry one, any other block's quarter turn turned with the room ([`Orient::yaw`]; air keeps
    /// data 0); `None` where it writes nothing.
    #[must_use]
    pub fn cell_at(&self, p: [i32; 3], data: &GroundData) -> Option<Cell> {
        let o = self.origin;
        let local = [p[0] - o[0], p[1] - o[1], p[2] - o[2]];
        if local.iter().any(|v| !(-1..=templates::EDGE).contains(v)) {
            return None;
        }
        let (kind, word) = self.template.cell(self.orient.unplace(local))?;
        let word = if data.cells.valued_kinds.contains(&kind) {
            (word & !(3 << 27)) | (self.value << 27)
        } else if kind == 0 {
            word
        } else {
            (word & !(3 << 27)) | (self.orient.yaw(word >> 27) << 27)
        };
        Some(Cell {
            kind,
            data: word,
            light: 0,
        })
    }

    /// The block-entity body of its cell at the world cell `p`, when its family's carries one.
    #[must_use]
    pub fn body_at(&self, p: [i32; 3]) -> Option<&Arc<[u8]>> {
        if !self.template.has_bodies() {
            return None;
        }
        self.template.body(self.family(p))
    }

    /// Whether its region (box and margin) holds the block column (x, z).
    #[must_use]
    pub fn covers_column(&self, x: i32, z: i32) -> bool {
        let [ox, _, oz] = self.origin;
        (ox - 1..=ox + templates::EDGE).contains(&x) && (oz - 1..=oz + templates::EDGE).contains(&z)
    }

    /// Its slot anchors, placed, in its family's order.
    pub fn anchors(&self) -> impl Iterator<Item = (u8, [i32; 3])> + '_ {
        (self.template.anchors.iter()).map(|&(tag, f)| (tag, self.world(f)))
    }

    /// Its anchors in the map column at `origin`, as the column lists them.
    fn anchors_in(&self, [ox, oz]: [i32; 2]) -> impl Iterator<Item = Anchor> + '_ {
        self.anchors()
            .filter(move |(_, [x, _, z])| (ox..ox + 16).contains(x) && (oz..oz + 16).contains(z))
            .map(|(tag, pos)| cells::listed(tag, pos))
    }
}

/// A marker cell, with a body for painted path.
type Mark = (Cell, Option<Arc<[u8]>>);

/// One tier's region: its placements in chain order and its markers.
pub(crate) struct Region {
    placements: Vec<Placement>,
    /// The marker cells, over the placements' own, with a body for painted path.
    marks: HashMap<[i32; 3], Mark>,
    index: GroundIndex,
    /// Its biome's dressing, when the ground has its tiers ([`DelveGround::with_tiers`]).
    dressing: Option<dress::Dressing>,
}

impl Region {
    /// The placements whose region meets the map column at `origin`, in chain order.
    fn near(&self, [ox, oz]: [i32; 2]) -> impl Iterator<Item = &Placement> + '_ {
        self.placements.iter().filter(move |placement| {
            let [px, _, pz] = placement.origin;
            px - 1 <= ox + 15 && ox <= px + 64 && pz - 1 <= oz + 15 && oz <= pz + 64
        })
    }

    /// The cell at `p` with the markers: (kind, data), light left 0.
    fn shown(&self, p: [i32; 3], data: &GroundData) -> Option<Cell> {
        match self.marks.get(&p) {
            Some((cell, _)) => Some(*cell),
            None => self.written(p, data),
        }
    }
}

/// One block of a region as the other units need it (plan §D1a interface).
#[derive(Clone, Debug, PartialEq)]
pub struct BlockIndex {
    /// Its room id, depth·256 + k (k 0-11 the path, 12 the lair); `None` for the start.
    pub room: Option<u32>,
    /// Its grid cell, region frame.
    pub cell: [i32; 3],
    /// Its family's name.
    pub family: String,
    /// Its family's class.
    pub class: Class,
    /// Its orientation.
    pub orient: Orient,
    /// The faces the walk enters and leaves it by.
    pub inward: Option<Face>,
    /// See `inward`.
    pub out: Option<Face>,
    /// Its bits 27-28 value.
    pub value: u32,
    /// Its 64³ box, both corners inside.
    pub bounds: ([i32; 3], [i32; 3]),
    /// Its room point, the tag-15 cell: the god strike's cell, the lair's respawn point.
    pub room_point: [i32; 3],
    /// Its prop slots, the tag-16 cells, in its family's order.
    pub slots: Vec<[i32; 3]>,
    /// Every slot anchor (tags 9, 10, 11, 14, 15, 16), in its family's order.
    pub anchors: Vec<(u8, [i32; 3])>,
    /// Where its path mobs may be born (gap-1-8 §5.1): cave air over path (weight 4) or dirt
    /// (weight 1), inside its box.
    pub homes: Vec<([i32; 3], u8)>,
}

impl BlockIndex {
    /// `count` distinct homes drawn by weight with `seed` (fewer when it has fewer).
    #[must_use]
    pub fn draw_homes(&self, count: usize, seed: u64) -> Vec<[i32; 3]> {
        let mut dice = Dice::new(seed);
        let mut left: Vec<([i32; 3], f64)> = (self.homes.iter())
            .map(|&(p, w)| (p, f64::from(w)))
            .collect();
        let mut drawn = Vec::with_capacity(count);
        while drawn.len() < count {
            let Some(k) = dice.weighted(&left) else {
                break;
            };
            drawn.push(left.swap_remove(k).0);
        }
        drawn
    }
}

/// The start block's slots.
#[derive(Clone, Debug, PartialEq)]
pub struct StartIndex {
    /// The block.
    pub block: BlockIndex,
    /// The checkpoint's cell, its tag-14 anchor.
    pub checkpoint: Option<[i32; 3]>,
    /// The deltalith and trophy slots, its tag-16 anchors (gap-1-8 §4.1).
    pub slots: Vec<[i32; 3]>,
    /// The creature deltaliths' places, one a trophy slot (a tag-16 cell on a wall, nothing
    /// under it): the cell one out from its wall, down to the floor, and the step along the wall
    /// to a pair's places. OBSERVED: all 4 runs' 39 creature deltaliths in front of a trophy, one
    /// cell out and one down, a pair beside each other along the wall.
    pub creature_signs: Vec<([i32; 3], [i32; 3])>,
    /// The other deltaliths' places: the tag-16 cells on the floor (OBSERVED: all 4 runs' 15).
    pub other_signs: Vec<[i32; 3]>,
}

/// The lair block's slots (gap-2-12 §1.2, gap-1-8 §4.2).
#[derive(Clone, Debug, PartialEq)]
pub struct LairIndex {
    /// The block.
    pub block: BlockIndex,
    /// P, the lair controller's point: the tag-14 cell with ground under it.
    pub p: [i32; 3],
    /// The other tag-14 cell, the floating one.
    pub floating: Option<[i32; 3]>,
    /// The respawn point, its tag-15 cell.
    pub respawn: [i32; 3],
    /// Deltaliths A to D: its tag-16 cells below the highest, from the highest down (OBSERVED
    /// A y 15, B 14, C 13, D 12 in T01).
    pub deltaliths: Vec<[i32; 3]>,
    /// The boss trophy: its highest tag-16 cell (OBSERVED y 29 in T01).
    pub trophy: Option<[i32; 3]>,
    /// The centre of its cell.
    pub centre: [f32; 3],
}

/// What region n holds for the other units (plan §D1a): pure, made once.
#[derive(Clone, Debug, PartialEq)]
pub struct GroundIndex {
    /// n.
    pub region: u32,
    /// Its tier's depth: the run's first depth + n.
    pub depth: u32,
    /// How its exits are marked.
    pub marker: Marker,
    /// The start.
    pub start: StartIndex,
    /// The 12 path blocks, k 0 to 11.
    pub blocks: Vec<BlockIndex>,
    /// The lair, k 12.
    pub lair: LairIndex,
}

/// A delve's ground.
pub struct DelveGround {
    rooms: Arc<Rooms>,
    data: GroundData,
    run: DelveRun,
    start: Arc<Template>,
    tier: u8,
    marks: Marks,
    tiers: Option<dress::Tiers>,
    regions: Box<[OnceLock<Region>]>,
    /// The regions' stride along x (world.yaml `region_stride`, 832).
    stride: i32,
    /// The chunks' fixed parts: everywhere, then in the origin columns.
    shells: [ShellTemplate; 2],
}

impl fmt::Debug for DelveGround {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DelveGround")
            .field("run", &self.run)
            .field("rooms", self.rooms.source())
            .field("tier", &self.tier)
            .finish_non_exhaustive()
    }
}

impl DelveGround {
    /// The ground of `run` from `rooms` (the archive's, else [`fallback::rooms`]), its chunks'
    /// fixed parts `shell`'s with the run's chunk byte and word, its exits marked with chevrons
    /// until [`DelveGround::with_marks`].
    #[must_use]
    pub fn new(rooms: Arc<Rooms>, run: DelveRun, shell: &ShellTemplate) -> Self {
        let data = super::DelveData::builtin().ground.clone();
        let chunk = &data.chunk;
        let tier = cells::tier_of(run.depth, chunk.t_divisor, chunk.t_max);
        let word = 16 * u32::from(tier);
        let start = (rooms.default_set().start(run.mode, &data.start_variant))
            .cloned()
            .unwrap_or_else(|| {
                let fallback = fallback::rooms();
                let first = fallback.of_class(Class::Start).next().cloned();
                first.expect("the fallback rooms hold a start")
            });
        let regions = (0..=run.cap).map(|_| OnceLock::new()).collect();
        let stride = super::DelveData::builtin().world.world.region_stride;
        Self {
            stride,
            shells: [shell.stamped(chunk.flag, word), shell.stamped(0, word)],
            rooms,
            data,
            run,
            start,
            tier,
            marks: Arc::new(|_| Marker::Chevrons),
            tiers: None,
            regions,
        }
    }

    /// The ground with region n's exits marked as `marks` says (before any region is made).
    #[must_use]
    pub fn with_marks(mut self, marks: Marks) -> Self {
        self.marks = marks;
        self
    }

    /// The ground with region n dressed as tier n's biome, zone and vault say ([`dress`]; before
    /// any region is made). Without them its rooms stand bare.
    #[must_use]
    pub fn with_tiers(mut self, tiers: dress::Tiers) -> Self {
        self.tiers = Some(tiers);
        self
    }

    /// Region n's dressing, when it has its tiers ([`DelveGround::with_tiers`]); `None` past the
    /// run's cap.
    #[must_use]
    pub fn dressing(&self, n: u32) -> Option<&dress::Dressing> {
        self.region(n)?.dressing.as_ref()
    }

    /// The run it was made for.
    #[must_use]
    pub fn run(&self) -> DelveRun {
        self.run
    }

    /// Its rooms.
    #[must_use]
    pub fn rooms(&self) -> &Arc<Rooms> {
        &self.rooms
    }

    /// Its data (ground.yaml).
    #[must_use]
    pub fn data(&self) -> &GroundData {
        &self.data
    }

    /// Its block tier t (the chunk word is 16·t).
    #[must_use]
    pub fn tier(&self) -> u8 {
        self.tier
    }

    /// The maximum health a block of `kind` whose base is `base` has here: scaled by the tier for
    /// dirt, ore and path ([`cells::tiered_health`]), else `base`.
    #[must_use]
    pub fn max_health(&self, kind: u16, base: u32) -> u32 {
        if self.data.chunk.scaled_kinds.contains(&kind) {
            cells::tiered_health(base, self.tier)
        } else {
            base
        }
    }

    /// The columns its entry sends, in the order its manifest lists them.
    #[must_use]
    pub fn entry_columns(&self) -> &[[i32; 2]] {
        &self.data.entry_columns
    }

    /// What region n holds; `None` past the run's cap.
    #[must_use]
    pub fn index(&self, n: u32) -> Option<&GroundIndex> {
        self.region(n).map(|region| &region.index)
    }

    /// Region n, made the first time it is asked for.
    fn region(&self, n: u32) -> Option<&Region> {
        let slot = self.regions.get(usize::try_from(n).ok()?)?;
        Some(slot.get_or_init(|| self.build(n)))
    }

    /// The region the block column x lies in.
    fn region_at(&self, x: i32) -> Option<&Region> {
        u32::try_from(x.div_euclid(self.stride.max(1)))
            .ok()
            .filter(|_| x >= 0)
            .and_then(|n| self.region(n))
    }

    /// Whether `origin` is one of the 4 origin columns.
    fn is_origin_column(&self, [x, z]: [i32; 2]) -> bool {
        let [lo, hi] = self.data.filler.origin_columns;
        (lo..=hi).contains(&x) && (lo..=hi).contains(&z)
    }

    /// The cell at `(x, y, z)`, as its column holds it.
    #[must_use]
    pub fn cell(&self, x: i32, y: i32, z: i32) -> Cell {
        cells::cell(self, [x, y, z])
    }

    /// The plant prefab the cell at `(x, y, z)` is, by the body its column carries
    /// ([`crate::adventure::decorations::body_prefab`]): a dressing's resource plant
    /// (`plant/geode_cave_*`, kind 63) or a room's; `None` for any other cell. Its break gives
    /// that plant's loot tag (`prefabs/blocks/plants` f5).
    #[must_use]
    pub fn plant_at(&self, x: i32, y: i32, z: i32) -> Option<String> {
        if i64::from(self.cell(x, y, z).kind) != crate::garden::RESOURCE_PLANT_KIND {
            return None;
        }
        let body = cells::body(self, [x, y, z])?;
        crate::adventure::decorations::body_prefab(&body).map(str::to_owned)
    }

    /// The map column at `origin`.
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidContent`] for an origin off the grid.
    pub fn column(&self, origin: [i32; 2]) -> Result<ColumnData, WorldError> {
        cells::column(self, origin)
    }

    /// The terrain's profile id.
    #[must_use]
    pub fn profile(&self) -> String {
        let source = match self.rooms.source() {
            templates::RoomSource::Archive => "archive",
            templates::RoomSource::Capture => "capture",
            templates::RoomSource::Fallback => "fallback",
        };
        format!(
            "delve/1 seed={:016x} depth={} cap={} t={} rooms={source} start={}",
            self.run.seed, self.run.depth, self.run.cap, self.tier, self.start.name
        )
    }

    /// The room set of region n: its tier's biome's ([`Rooms::set_for`]), the default without
    /// its tiers.
    #[must_use]
    pub fn set_of(&self, n: u32) -> &RoomSet {
        match &self.tiers {
            Some(tiers) => self.rooms.set_for(&tiers(n).biome),
            None => self.rooms.default_set(),
        }
    }

    /// The family of `class` in `set` and its orientation for the faces `faces`, drawn by weight;
    /// the fallback's when none of its rooms fits.
    fn choose(
        set: &RoomSet,
        class: Class,
        faces: &[Face],
        dice: &mut Dice,
    ) -> (Arc<Template>, Orient) {
        let fitting = |set: &RoomSet| -> Vec<(Arc<Template>, Vec<Orient>)> {
            (set.of_class(class))
                .map(|t| (Arc::clone(t), t.fits(faces)))
                .filter(|(_, orients)| !orients.is_empty())
                .collect()
        };
        let mut options = fitting(set);
        if options.is_empty() {
            options = fitting(fallback::rooms().default_set());
        }
        let weights: Vec<((), f64)> = (options.iter())
            .map(|(t, _)| ((), f64::from(t.weight)))
            .collect();
        let k = dice.weighted(&weights).unwrap_or(0);
        let (template, orients) = options.swap_remove(k);
        let o = orients[dice.below(orients.len() as u64) as usize];
        (template, o)
    }

    /// Region n made.
    fn build(&self, n: u32) -> Region {
        let data = &self.data;
        let base = hash(&[self.run.seed, u64::from(n)]);
        // The tier's biome picks its room set (D1c), and its set may walk flat.
        let look = self.tiers.as_ref().map(|tiers| tiers(n));
        let set = match &look {
            Some(look) => self.rooms.set_for(&look.biome),
            None => self.rooms.default_set(),
        };
        let start = (set.start(self.run.mode, &data.start_variant))
            .cloned()
            .unwrap_or_else(|| Arc::clone(&self.start));
        let mut rule = data.walk.clone();
        if let Some(down) = set.down {
            rule.down = down;
        }
        let chain = walk::walk(&rule, &mut Dice::new(hash(&[base, 1])));
        let mut dice = Dice::new(hash(&[base, 2]));
        let x0 = i32::try_from(n)
            .unwrap_or(i32::MAX)
            .saturating_mul(self.stride);
        let last = chain.cells.len() - 1;
        let mut placements = Vec::with_capacity(chain.cells.len());
        for (i, &cell) in chain.cells.iter().enumerate() {
            let (inward, out) = (chain.inward(i), chain.out(i));
            let (template, orient) = match (inward, out) {
                (None, _) => {
                    let fits = start.fits(&[Face::E]);
                    let o = fits.get(dice.below(fits.len() as u64) as usize);
                    (Arc::clone(&start), o.copied().unwrap_or(Orient::ALL[0]))
                }
                (Some(inward), None) => Self::choose(set, Class::Lair, &[inward], &mut dice),
                (Some(inward), Some(out)) => {
                    Self::choose(set, Class::of_faces(inward, out), &[inward, out], &mut dice)
                }
            };
            let value = if i == 0 {
                if dice.unit() < data.cells.start_two {
                    2
                } else {
                    0
                }
            } else {
                dice.below(4) as u32
            };
            let edge = templates::EDGE;
            placements.push(Placement {
                template,
                orient,
                cell,
                origin: [x0 + cell[0] * edge, cell[1] * edge, cell[2] * edge],
                value,
                inward,
                out,
            });
        }
        let marker = (self.marks)(n);
        let mut marks = HashMap::new();
        let mut mark_dice = Dice::new(hash(&[base, 3]));
        for placement in &placements[..last] {
            if let Some(exit) = placement.out {
                let painted =
                    chevrons::paint(placement, exit, marker, &data.chevrons, &mut mark_dice);
                for (at, cell, body) in painted {
                    marks.insert(at, (cell, body));
                }
            }
        }
        let mut region = Region {
            placements,
            marks,
            index: GroundIndex {
                region: n,
                depth: self.run.depth + n,
                marker,
                start: StartIndex {
                    block: placeholder(),
                    checkpoint: None,
                    slots: Vec::new(),
                    creature_signs: Vec::new(),
                    other_signs: Vec::new(),
                },
                blocks: Vec::new(),
                lair: LairIndex {
                    block: placeholder(),
                    p: [0; 3],
                    floating: None,
                    respawn: [0; 3],
                    deltaliths: Vec::new(),
                    trophy: None,
                    centre: [0.0; 3],
                },
            },
            dressing: None,
        };
        region.index = self.index_of(&region, n);
        if let Some(look) = look {
            let dressing = dress::dress(self, &region, n, look, hash(&[base, 9]));
            // A mob is born in cave air: none in a cell the dressing filled.
            let index = &mut region.index;
            let blocks =
                (index.blocks.iter_mut()).chain([&mut index.start.block, &mut index.lair.block]);
            for block in blocks {
                block.homes.retain(|(p, _)| dressing.cell(*p).is_none());
            }
            region.dressing = Some(dressing);
        }
        region
    }

    /// What `region`, region n, holds ([`GroundIndex`]).
    fn index_of(&self, region: &Region, n: u32) -> GroundIndex {
        let depth = self.run.depth + n;
        let count = region.placements.len();
        let block = |i: usize| {
            let room = (i > 0).then(|| depth * 256 + (i as u32 - 1));
            self.block_index(region, &region.placements[i], room)
        };
        let start = block(0);
        let tagged = |b: &BlockIndex, tag: u8| -> Vec<[i32; 3]> {
            (b.anchors.iter())
                .filter(|(t, _)| *t == tag)
                .map(|&(_, p)| p)
                .collect()
        };
        let lair = block(count - 1);
        let objects = tagged(&lair, 14);
        let grounded = |p: &&[i32; 3]| {
            let [x, y, z] = **p;
            (region.shown([x, y - 1, z], &self.data)).is_some_and(|cell| cell.is_solid())
        };
        let p = objects.iter().find(grounded).or(objects.first()).copied();
        // The start's sign places (StartIndex docs): a tag-16 cell on the floor is one; a trophy
        // slot's is the cell out from its one wall, down to the floor.
        let solid = |p: [i32; 3]| (region.shown(p, &self.data)).is_some_and(|cell| cell.is_solid());
        let (mut creature_signs, mut other_signs) = (Vec::new(), Vec::new());
        for [x, y, z] in tagged(&start, 16) {
            if solid([x, y - 1, z]) {
                other_signs.push([x, y, z]);
                continue;
            }
            let walls = [[1, 0], [-1, 0], [0, 1], [0, -1]];
            let mut walls = walls
                .into_iter()
                .filter(|[dx, dz]| solid([x + dx, y, z + dz]));
            let (Some([dx, dz]), None) = (walls.next(), walls.next()) else {
                continue;
            };
            let mut at = [x - dx, y, z - dz];
            let floor = y - templates::EDGE;
            while at[1] > floor && !solid([at[0], at[1] - 1, at[2]]) {
                at[1] -= 1;
            }
            creature_signs.push((at, [dz.abs(), 0, dx.abs()]));
        }
        let floating = objects.iter().find(|q| Some(**q) != p).copied();
        let mut props = tagged(&lair, 16);
        props.sort_by_key(|q| std::cmp::Reverse(q[1]));
        let trophy = props.first().copied();
        let [cx, cy, cz] = lair.bounds.0;
        GroundIndex {
            region: n,
            depth,
            marker: region.index.marker,
            start: StartIndex {
                checkpoint: tagged(&start, 14).first().copied(),
                slots: tagged(&start, 16),
                creature_signs,
                other_signs,
                block: start,
            },
            blocks: (1..count - 1).map(block).collect(),
            lair: LairIndex {
                p: p.unwrap_or(lair.room_point),
                floating,
                respawn: lair.room_point,
                deltaliths: props.iter().skip(1).copied().collect(),
                trophy,
                centre: [cx, cy, cz].map(|v| v as f32 + 32.0),
                block: lair,
            },
        }
    }

    /// One placement's [`BlockIndex`].
    fn block_index(&self, region: &Region, placement: &Placement, room: Option<u32>) -> BlockIndex {
        let anchors: Vec<(u8, [i32; 3])> = placement.anchors().collect();
        let of = |tag: u8| {
            anchors
                .iter()
                .filter(move |(t, _)| *t == tag)
                .map(|&(_, p)| p)
        };
        let room_point = of(15).next().unwrap_or(placement.origin);
        let slots = of(16).collect();
        let o = placement.origin;
        let edge = templates::EDGE;
        let template = &placement.template;
        // Its cave air over path or dirt in its own frame, kept where the region shows it so
        // (a later neighbour's margin may write over its faces).
        let mut homes = Vec::new();
        for y in 1..edge {
            for z in 0..edge {
                for x in 0..edge {
                    let f = [x, y, z];
                    if !matches!(template.cell(f), Some((0, _))) {
                        continue;
                    }
                    let weight = match template.cell([x, y - 1, z]) {
                        Some((36, _)) => 4,
                        Some((1, _)) => 1,
                        _ => continue,
                    };
                    let p = placement.world(f);
                    let shown = |q: [i32; 3]| region.shown(q, &self.data);
                    let air = shown(p).is_some_and(|cell| cell.kind == 0);
                    let under = shown([p[0], p[1] - 1, p[2]]).map(|cell| cell.kind);
                    if air && matches!(under, Some(1 | 36)) {
                        homes.push((p, weight));
                    }
                }
            }
        }
        homes.sort_unstable();
        BlockIndex {
            room,
            cell: placement.cell,
            family: template.name.clone(),
            class: template.class,
            orient: placement.orient,
            inward: placement.inward,
            out: placement.out,
            value: placement.value,
            bounds: (o, [o[0] + edge - 1, o[1] + edge - 1, o[2] + edge - 1]),
            room_point,
            slots,
            anchors,
            homes,
        }
    }
}

#[cfg(test)]
mod tests;

/// A block index to fill in.
fn placeholder() -> BlockIndex {
    BlockIndex {
        room: None,
        cell: [0; 3],
        family: String::new(),
        class: Class::Other,
        orient: Orient::ALL[0],
        inward: None,
        out: None,
        value: 0,
        bounds: ([0; 3], [0; 3]),
        room_point: [0; 3],
        slots: Vec::new(),
        anchors: Vec::new(),
        homes: Vec::new(),
    }
}
