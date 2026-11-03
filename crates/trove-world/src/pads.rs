//! The ground of a world made for one run (Shadow Tower step T2): its rooms on pads, and air
//! everywhere else. Room `i`'s root plug stands on pad `i`, in a row along x; a pad is a dungeon's
//! box ([`Bounds::of`], FACT) rounded up to whole map columns, so no two rooms share a column, its
//! plug as high above `y` 0 as the box reaches below it, so the whole box lies in the world's
//! cells. A room's cells are its placed dungeon's ([`PlacedDungeon::cells`]), and the world places
//! its objects ([`PlacedDungeon::objects`]). The pads are ours. A Shadow Tower run's rooms come
//! with how each runs ([`RoomRun`], step T4).

use std::fmt;
use std::sync::Arc;

use trove_content::dungeon::{Kit, KitKind};
use trove_content::kiwi::Cell;
use trove_store::Aabb;

use crate::columns::{AIR_CELL, COLUMN_EDGE, COLUMN_HEIGHT, ColumnData, ShellTemplate};
use crate::dungeon_runs::{stand, start_of};
use crate::dungeons::{Bounds, DungeonCells, Layout, PieceSource, PlacedDungeon, Spot};
use crate::error::WorldError;
use crate::objects::ObjectSpec;
use crate::skulls::Skulls;
use crate::tower::{Difficulty, FloorType, Next, TowerData};

/// A pad's width along x and z: a dungeon's box, rounded up to whole map columns.
pub const PAD: i32 = {
    let Bounds { min, max } = Bounds::of(KitKind::Dungeon);
    (max[0] - min[0] + COLUMN_EDGE) / COLUMN_EDGE * COLUMN_EDGE
};

/// How a Shadow Tower run's room runs ([`crate::dungeon_runs`]).
#[derive(Debug, Clone, PartialEq)]
pub struct RoomRun {
    /// Where its players arrive and respawn, and where its completion portals take them: beside
    /// the teleporter end of the piece shadow_tower.yaml's `starts` names for its kit, else its
    /// exit spot (tag 11), else beside its next portal, else as [`start_of`] (OBSERVED: of the
    /// owner's 20 kits, 5 have no tag 11 and their cell above the root's plug lies in a wall or
    /// over no floor; three stand their next portal in the part they start in, two past the boss).
    pub start: [f32; 3],
    /// The prefabs of the mobs its enemy spots take, in turn.
    pub mobs: Vec<String>,
    /// Its Cursed Skulls.
    pub skulls: Skulls,
    /// Its floor's zone level.
    pub level: u8,
    /// Its next portal as it stands, closed, and the prefab it opens to at the room's clear.
    pub next: Option<(ObjectSpec, String)>,
}

/// A run's rooms on their pads.
pub struct Pads {
    rooms: Vec<Arc<PlacedDungeon>>,
    cells: Vec<Arc<DungeonCells>>,
    objects: Vec<Vec<ObjectSpec>>,
    runs: Vec<RoomRun>,
    floor: Option<(usize, Difficulty)>,
    class_bonus: Vec<u8>,
    vault: Option<crate::locks::VaultKit>,
}

impl fmt::Debug for Pads {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pads")
            .field("rooms", &self.rooms.len())
            .finish()
    }
}

impl Pads {
    /// `rooms`, each a kit's layout, on pads 0, 1 and on, their cells read from `source`.
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidContent`] for no room, too many, or a piece whose cells cannot be
    /// read.
    pub fn new(
        rooms: impl IntoIterator<Item = (Arc<Kit>, Layout)>,
        source: &dyn PieceSource,
    ) -> Result<Self, WorldError> {
        let Bounds { min, .. } = Bounds::of(KitKind::Dungeon);
        let (mut placed, mut cells, mut objects) = (Vec::new(), Vec::new(), Vec::new());
        for (pad, (kit, layout)) in rooms.into_iter().enumerate() {
            let x = i32::try_from(pad).ok().and_then(|pad| pad.checked_mul(PAD));
            let x = x.ok_or_else(|| WorldError::InvalidContent("too many rooms".into()))?;
            let room = PlacedDungeon::new(kit, layout, [x - min[0], -min[1], -min[2]]);
            cells.push(Arc::new(room.cells(source)?));
            objects.push(room.objects(source)?);
            placed.push(Arc::new(room));
        }
        if placed.is_empty() {
            return Err(WorldError::InvalidContent("a run has no room".into()));
        }
        Ok(Self {
            rooms: placed,
            cells,
            objects,
            runs: Vec::new(),
            floor: None,
            class_bonus: Vec::new(),
            vault: None,
        })
    }

    /// These rooms as floor `floor`'s run at `difficulty` of `tower`'s data, which its last room's
    /// clear clears ([`crate::dungeon_runs`]), leaving its vault ([`Pads::vault`]), and whose
    /// members' damage takes the difficulty's class bonus ([`Pads::class_bonus`]).
    #[must_use]
    pub fn of_floor(self, floor: usize, difficulty: Difficulty, tower: &TowerData) -> Self {
        let vault = crate::locks::VaultKit::of(tower, floor, difficulty);
        let floor = Some((floor, difficulty));
        let class_bonus = tower.class_bonus[difficulty as usize].clone();
        Self {
            floor,
            class_bonus,
            vault,
            ..self
        }
    }

    /// What the vault of a floor's run ([`Pads::of_floor`]) takes and gives.
    #[must_use]
    pub fn vault(&self) -> Option<&crate::locks::VaultKit> {
        self.vault.as_ref()
    }

    /// The factor on the damage of a member of a floor's run ([`Pads::of_floor`]) whose class
    /// `sharing` of its players have, themselves among them (step T11; WIKI ST): 1 plus its
    /// difficulty's percent, 1 past the data's list and outside a floor's run.
    #[must_use]
    pub fn class_bonus(&self, sharing: usize) -> f32 {
        let at = sharing.checked_sub(1);
        let percent = at.and_then(|at| self.class_bonus.get(at)).copied();
        1.0 + f32::from(percent.unwrap_or(0)) / 100.0
    }

    /// The difficulty of a floor's run ([`Pads::of_floor`]).
    #[must_use]
    pub fn difficulty(&self) -> Option<Difficulty> {
        self.floor.map(|(_, difficulty)| difficulty)
    }

    /// The floor and difficulty that the clear of room `room` clears: of a floor's run
    /// ([`Pads::of_floor`]), the last room's.
    #[must_use]
    pub fn cleared_by(&self, room: usize) -> Option<(usize, Difficulty)> {
        self.floor.filter(|_| room + 1 == self.runs.len())
    }

    /// These rooms as a Shadow Tower run's of `tower`'s data ([`RoomRun`]), at zone level
    /// `level`: room `i` of the floor type `kinds[i]` (by its index in the data; `None` for a
    /// Pinnacle), its enemy spots taking its mobs in turn, each as many times as its count, with its
    /// Cursed Skulls; its objects of a prefab the data leaves out go, and its first open next portal
    /// stands as the closed one.
    #[must_use]
    pub fn with_runs(mut self, level: u8, kinds: Vec<Option<usize>>, tower: &TowerData) -> Self {
        let Next { closed, open } = &tower.next;
        let rooms = self.rooms.iter().zip(&self.cells);
        let rooms = rooms.zip(&mut self.objects).zip(kinds);
        let is = |object: &ObjectSpec, prefab: &str| object.path.eq_ignore_ascii_case(prefab);
        for (((room, cells), objects), kind) in rooms {
            let kind = kind.and_then(|kind| tower.floor_types.get(kind));
            let [mobs, _] = kind.map(FloorType::waves).unwrap_or_default();
            objects.retain(|object| !tower.left_out.iter().any(|out| is(object, out)));
            let portal = objects.iter_mut().find(|object| is(object, open));
            let next = portal.map(|portal| {
                closed.clone_into(&mut portal.path);
                (portal.clone(), open.clone())
            });
            let piece = tower.starts.get(&room.kit.name);
            let spots = piece.map(|piece| room.spots_in(piece)).unwrap_or_default();
            let teleporter = spots.iter().find(|(spot, _)| *spot == Spot::Teleporter);
            let exit = room.spots().iter().any(|(spot, _)| *spot == Spot::Exit);
            let portal = next.as_ref().map(|(portal, _)| portal.cell.to_array());
            let start = match (teleporter, portal) {
                (Some(&(_, at)), _) => beside(cells, objects, at),
                (None, Some(at)) if !exit => beside(cells, objects, at),
                _ => start_of(room),
            };
            let run = RoomRun {
                start,
                mobs,
                skulls: Skulls::of(kind, tower),
                level,
                next,
            };
            self.runs.push(run);
        }
        self
    }

    /// The rooms, by pad.
    #[must_use]
    pub fn rooms(&self) -> &[Arc<PlacedDungeon>] {
        &self.rooms
    }

    /// The world's extent: every pad, the columns' whole height.
    #[must_use]
    pub fn bounds(&self) -> Aabb {
        let pads = i32::try_from(self.rooms.len()).unwrap_or(i32::MAX);
        Aabb::from_corners([0, 0, 0], [pads * PAD - 1, COLUMN_HEIGHT - 1, PAD - 1])
    }

    /// How a Shadow Tower run's rooms run, by pad; none for the lobby.
    #[must_use]
    pub fn runs(&self) -> &[RoomRun] {
        &self.runs
    }

    /// The run's room whose pad holds `x`.
    #[must_use]
    pub fn run_at(&self, x: f32) -> Option<&RoomRun> {
        self.runs.get(self.room_at(x)?)
    }

    /// The pad of the run's room that holds `x`.
    #[must_use]
    #[allow(clippy::cast_possible_truncation)]
    pub fn room_at(&self, x: f32) -> Option<usize> {
        let pad = usize::try_from((x.floor() as i32).div_euclid(PAD)).ok()?;
        (pad < self.runs.len()).then_some(pad)
    }

    /// The cells of room `room`'s placed dungeon.
    #[must_use]
    pub fn cells(&self, room: usize) -> Option<&Arc<DungeonCells>> {
        self.cells.get(room)
    }

    /// The objects the rooms place, room by room.
    #[must_use]
    pub fn objects(&self) -> Vec<ObjectSpec> {
        self.objects.concat()
    }

    /// Where players appear: the first room's start ([`RoomRun::start`], else [`start_of`]).
    #[must_use]
    pub fn spawn(&self) -> [f32; 3] {
        let run = self.runs.first();
        run.map_or_else(|| start_of(&self.rooms[0]), |run| run.start)
    }

    /// The block column `spawn` stands in.
    #[must_use]
    #[allow(clippy::cast_possible_truncation)]
    pub fn spawn_column(&self) -> [i32; 2] {
        let [x, _, z] = self.spawn();
        [x.floor() as i32, z.floor() as i32]
    }

    /// The cell at `(x, y, z)`: the room's on its pad, else air.
    #[must_use]
    pub fn cell(&self, x: i32, y: i32, z: i32) -> Cell {
        let pad = usize::try_from(x.div_euclid(PAD)).ok();
        let room = pad.and_then(|pad| self.cells.get(pad));
        let cell = room.and_then(|room| room.at(x, y, z));
        cell.flatten().unwrap_or(AIR_CELL)
    }

    /// The map column at `origin`, its chunks' fixed parts from `template`, with the block entities
    /// its room's cells carry (its traps, decorations and plants; a column lies on one pad, since
    /// a pad is whole columns).
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidContent`] as [`ColumnData::generated`] gives it.
    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
    pub fn column(
        &self,
        origin: [i32; 2],
        template: &ShellTemplate,
    ) -> Result<ColumnData, WorldError> {
        let mut column = ColumnData::generated(origin, template, None, |x, y, z| {
            self.cell(origin[0] + x as i32, y as i32, origin[1] + z as i32)
        })?;
        let pad = usize::try_from(origin[0].div_euclid(PAD)).ok();
        if let Some(room) = pad.and_then(|pad| self.cells.get(pad)) {
            let edge = COLUMN_EDGE as usize;
            let bodies = (0..edge).flat_map(|x| (0..edge).map(move |z| (x, z)));
            let bodies = bodies.flat_map(|(x, z)| {
                let at = room.records(origin[0] + x as i32, origin[1] + z as i32);
                at.iter().map(move |(y, body)| ((x, z, *y), body.clone()))
            });
            column.set_block_entities(bodies)?;
        }
        Ok(column)
    }

    /// The terrain's profile id: the rooms' kits.
    #[must_use]
    pub fn profile(&self) -> String {
        let kits = self.rooms.iter().map(|room| room.kit.name.as_str());
        format!("pads/1 rooms={}", kits.collect::<Vec<_>>().join(","))
    }
}

/// Where a player stands beside the cell `at` of a room of `cells`: the first cell beside it in x
/// and z, else on a diagonal, with a block under it, air at its feet and head and none of
/// `objects` (ours: an object's collision is unknown), else `at` itself.
fn beside(cells: &DungeonCells, objects: &[ObjectSpec], at: [i32; 3]) -> [f32; 3] {
    let [x, y, z] = at;
    let solid = |x, y, z| matches!(cells.at(x, y, z), Some(Some(cell)) if cell.is_solid());
    let taken = |cell: [i32; 3]| objects.iter().any(|object| object.cell.to_array() == cell);
    let free = |&[x, z]: &[i32; 2]| {
        solid(x, y - 1, z) && !solid(x, y, z) && !solid(x, y + 1, z) && !taken([x, y, z])
    };
    let axes = [[1, 0], [-1, 0], [0, 1], [0, -1]];
    let diagonals = [[1, 1], [1, -1], [-1, 1], [-1, -1]];
    let mut sides = axes
        .iter()
        .chain(&diagonals)
        .map(|[dx, dz]| [x + dx, z + dz]);
    let [x, z] = sides.find(free).unwrap_or([x, z]);
    stand([x, y, z])
}
