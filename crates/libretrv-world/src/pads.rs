//! The ground of a world made for one run: its rooms on pads, and air
//! everywhere else. Room `i`'s root plug stands on pad `i`, in a row along x; a pad is a dungeon's
//! box ([`Bounds::of`], FACT) rounded up to whole map columns, so no two rooms share a column, its
//! plug as high above `y` 0 as the box reaches below it, so the whole box lies in the world's
//! cells. A room's cells are its placed dungeon's ([`PlacedDungeon::cells`]), and the world places
//! its objects ([`PlacedDungeon::objects`]). The pads are ours. A Shadow Tower run's rooms come
//! with how each runs ([`RoomRun`]), and its lobby with its stations ([`Station`]).

use std::fmt;
use std::sync::Arc;

use libretrv_content::dungeon::{Kit, KitKind};
use libretrv_content::kiwi::Cell;
use libretrv_store::{Aabb, TowerArrival};

use crate::columns::{AIR_CELL, COLUMN_EDGE, COLUMN_HEIGHT, ColumnData, ShellTemplate};
use crate::dungeon_runs::{stand, start_of};
use crate::dungeons::{Bounds, DungeonCells, Layout, PieceSource, Placed, PlacedDungeon, Spot};
use crate::dungeons::{inverse, turn};
use crate::error::WorldError;
use crate::geom::BlockPos;
use crate::objects::ObjectSpec;
use crate::skulls::Skulls;
use crate::tower::{Difficulty, FloorType, Next, RoomKind, TowerData};

/// A pad's width along x and z: a dungeon's box, rounded up to whole map columns.
pub const PAD: i32 = {
    let Bounds { min, max } = Bounds::of(KitKind::Dungeon);
    (max[0] - min[0] + COLUMN_EDGE) / COLUMN_EDGE * COLUMN_EDGE
};

/// How a Shadow Tower run's room runs ([`crate::dungeon_runs`]).
#[derive(Debug, Clone, PartialEq)]
pub struct RoomRun {
    /// Where its players arrive and come back, and the previous room's next portal leads:
    /// its kit's [`TowerArrival`], else beside the teleporter end (tag 7, INFERRED the
    /// purple portals) of a quiet part, with no tag 1, 3 or 4, or of the part with its exit
    /// spot or next portal, the nearest the developers' spawn point if several (WIKI LDC, DC101;
    /// OBSERVED: 22 of the 24 kits have one), else its exit.
    pub arrival: [f32; 3],
    /// Where its completion portals lead, and its chest stands without a boss spot: its exit spot
    /// (tag 11), else beside its next portal, else its arrival.
    pub exit: [f32; 3],
    /// Its completion spots (tag 8) in quiet parts, whose portals lead to its arrival (ours: "to
    /// the start of this dungeon", FACT, their text).
    pub quiet: Vec<[i32; 3]>,
    /// The prefabs of the mobs its enemy spots take, in turn.
    pub mobs: Vec<String>,
    /// Its Cursed Skulls.
    pub skulls: Skulls,
    /// Its floor's zone level.
    pub level: u8,
    /// Its next portal as it stands, closed, and the prefab it opens to at the room's clear.
    pub next: Option<(ObjectSpec, String)>,
}

/// A lobby's station: a switchable portal's cell, standing with its
/// record under an object of its closed prefab, and the prefab of its open form (FACT, the exe's
/// block 77: the client opens its tower window there).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Station {
    /// Its cell.
    pub cell: BlockPos,
    /// The open prefab: the one its kit places there, its open form.
    pub open: String,
    /// The closed prefab, its record's second section's.
    pub closed: String,
}

/// A run's rooms on their pads.
pub struct Pads {
    rooms: Vec<Arc<PlacedDungeon>>,
    cells: Vec<Arc<DungeonCells>>,
    objects: Vec<Vec<ObjectSpec>>,
    stations: Vec<Station>,
    runs: Vec<RoomRun>,
    floor: Option<usize>,
    difficulty: Option<Difficulty>,
    class_bonus: Vec<u8>,
    vault: Option<crate::locks::VaultKit>,
    /// Where players appear when no room run says it ([`Pads::poi`]).
    arrival: Option<[f32; 3]>,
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
            cells.push(Arc::new(room.cells(source, false)?));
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
            stations: Vec::new(),
            runs: Vec::new(),
            floor: None,
            difficulty: None,
            class_bonus: Vec::new(),
            vault: None,
            arrival: None,
        })
    }

    /// The POI `kit`, a one-piece kit unturned ([`libretrv_content::dungeon::load_poi`]), stamped
    /// with its root at `origin`, as a minigame's map stands: on pad 0, its cells as
    /// [`PlacedDungeon::poi_cells`] writes them with their records as `record` gives them, and its
    /// objects; its players appear at `arrival`.
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidContent`] for a kit of more than one piece, a map that leaves pad 0 or
    /// the column's height, or a piece whose cells cannot be read.
    pub fn poi(
        kit: Arc<Kit>,
        origin: [i32; 3],
        source: &dyn PieceSource,
        record: impl Fn(u16, &[u8]) -> Vec<u8>,
    ) -> Result<Self, WorldError> {
        if kit.pieces.len() != 1 {
            return Err(WorldError::InvalidContent(format!(
                "{} is no one-piece kit",
                kit.name
            )));
        }
        let layout = Layout {
            placed: vec![Placed {
                piece: 0,
                turns: 0,
                offset: [0, 0, 0],
            }],
            queries: 0,
        };
        let room = PlacedDungeon::new(kit, layout, origin);
        let (low, high) = room.layout.bounds(&room.kit);
        let inside = (0..3).all(|axis| {
            let (low, high) = (low[axis] + origin[axis], high[axis] + origin[axis]);
            let top = if axis == 1 { COLUMN_HEIGHT } else { PAD };
            low >= 0 && high < top
        });
        if !inside {
            return Err(WorldError::InvalidContent(format!(
                "{} stamped at {origin:?} leaves its pad",
                room.kit.name
            )));
        }
        let cells = room.poi_cells(source, record)?;
        let objects = room.objects(source)?;
        Ok(Self {
            rooms: vec![Arc::new(room)],
            cells: vec![Arc::new(cells)],
            objects: vec![objects],
            stations: Vec::new(),
            runs: Vec::new(),
            floor: None,
            difficulty: None,
            class_bonus: Vec::new(),
            vault: None,
            arrival: None,
        })
    }

    /// These rooms with their players appearing at `at`, where no room run says otherwise.
    #[must_use]
    pub fn arriving_at(self, at: [f32; 3]) -> Self {
        Self {
            arrival: Some(at),
            ..self
        }
    }

    /// These rooms with the switchable portals of room `from` and those after it standing as cells
    /// with their records, each under an object of its closed prefab ([`Station`]), as a lobby's
    /// and a run's Pinnacle's; the other rooms and adventure worlds' dungeons leave
    /// them out.
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidContent`] when a piece's cells cannot be read.
    pub fn with_stations(
        mut self,
        source: &dyn PieceSource,
        from: usize,
    ) -> Result<Self, WorldError> {
        let rooms = self
            .rooms
            .iter()
            .zip(&mut self.cells)
            .zip(&mut self.objects);
        for ((room, cells), objects) in rooms.skip(from) {
            for (at, cell, switch) in room.switches(source)? {
                let object = objects
                    .iter_mut()
                    .find(|object| object.cell.to_array() == at);
                let closed = switch.closed().map(str::to_owned);
                let (Some(object), Some(closed)) = (object, closed) else {
                    continue;
                };
                let open = std::mem::replace(&mut object.path, closed.clone());
                Arc::make_mut(cells).stand(at, cell, switch.record);
                let cell = object.cell;
                self.stations.push(Station { cell, open, closed });
            }
        }
        Ok(self)
    }

    /// Its stations ([`Pads::with_stations`]).
    #[must_use]
    pub fn stations(&self) -> &[Station] {
        &self.stations
    }

    /// Its station at `cell`.
    #[must_use]
    pub fn station(&self, cell: BlockPos) -> Option<&Station> {
        self.stations.iter().find(|station| station.cell == cell)
    }

    /// These rooms as floor `floor`'s run at `difficulty` of `tower`'s data
    /// ([`Pads::at_difficulty`]), which its last room's clear clears ([`crate::dungeon_runs`]),
    /// leaving its vault ([`Pads::vault`]).
    #[must_use]
    pub fn of_floor(self, floor: usize, difficulty: Difficulty, tower: &TowerData) -> Self {
        let vault = crate::locks::VaultKit::of(tower, floor, difficulty);
        Self {
            floor: Some(floor),
            vault,
            ..self.at_difficulty(difficulty, tower)
        }
    }

    /// These rooms at `difficulty` of `tower`'s data ([`Pads::difficulty`]), whose members' damage
    /// takes the difficulty's class bonus ([`Pads::class_bonus`]); alone, as an admin's run of a
    /// kit, its clear clears no floor and leaves no vault.
    #[must_use]
    pub fn at_difficulty(self, difficulty: Difficulty, tower: &TowerData) -> Self {
        let class_bonus = tower.class_bonus[difficulty as usize].clone();
        Self {
            difficulty: Some(difficulty),
            class_bonus,
            ..self
        }
    }

    /// What the vault of a floor's run ([`Pads::of_floor`]) takes and gives.
    #[must_use]
    pub fn vault(&self) -> Option<&crate::locks::VaultKit> {
        self.vault.as_ref()
    }

    /// The factor on the damage of a member of a run at a difficulty ([`Pads::at_difficulty`])
    /// whose class `sharing` of its players have, themselves among them (WIKI ST): 1 plus
    /// its difficulty's percent, 1 past the data's list and outside such a run.
    #[must_use]
    pub fn class_bonus(&self, sharing: usize) -> f32 {
        let at = sharing.checked_sub(1);
        let percent = at.and_then(|at| self.class_bonus.get(at)).copied();
        1.0 + f32::from(percent.unwrap_or(0)) / 100.0
    }

    /// The difficulty of a run at one ([`Pads::at_difficulty`]), whose elites drop its key's
    /// fragments.
    #[must_use]
    pub fn difficulty(&self) -> Option<Difficulty> {
        self.difficulty
    }

    /// The floor and difficulty that the clear of room `room` clears: of a floor's run
    /// ([`Pads::of_floor`]), the last room's.
    #[must_use]
    pub fn cleared_by(&self, room: usize) -> Option<(usize, Difficulty)> {
        let floor = self.floor.zip(self.difficulty);
        floor.filter(|_| room + 1 == self.runs.len())
    }

    /// These rooms as a Shadow Tower run's of `tower`'s data ([`RoomRun`]), at zone level
    /// `level`: room `i` of the kind `kinds[i]`, a dungeon's enemy spots taking its floor type's
    /// mobs in turn, each as many times as its count, with its Cursed Skulls; its objects of a
    /// prefab the data leaves out go, and its first open next portal stands as the closed one.
    /// `marks`, then the data's, name kits' arrivals.
    #[must_use]
    pub fn with_runs(
        mut self,
        level: u8,
        kinds: Vec<RoomKind>,
        tower: &TowerData,
        marks: &[TowerArrival],
    ) -> Self {
        let Next { closed, open } = &tower.next;
        let rooms = self.rooms.iter().zip(&self.cells);
        let rooms = rooms.zip(&mut self.objects).zip(kinds);
        let is = |object: &ObjectSpec, prefab: &str| object.path.eq_ignore_ascii_case(prefab);
        for (((room, cells), objects), kind) in rooms {
            let [mobs, _] = kind
                .floor_type(tower)
                .map(FloorType::waves)
                .unwrap_or_default();
            objects.retain(|object| !tower.left_out.iter().any(|out| is(object, out)));
            let portal = objects.iter_mut().find(|object| is(object, open));
            let next = portal.map(|portal| {
                closed.clone_into(&mut portal.path);
                (portal.clone(), open.clone())
            });
            let portal = next.as_ref().map(|(portal, _)| portal.cell.to_array());
            let exit = match portal {
                _ if room.spots().iter().any(|(spot, _)| *spot == Spot::Exit) => {
                    Some(start_of(room))
                }
                Some(at) => Some(beside(cells, objects, at).unwrap_or(stand(at))),
                None => None,
            };
            let (ends, quiet) = entrances(room, portal);
            let [x, y, z] = room.origin;
            let spawn = [x, y + tower.spawn_height, z];
            let away = |at: &[i32; 3]| (0..3).map(|i| (at[i] - spawn[i]).pow(2)).sum::<i32>();
            let end = ends.into_iter().min_by_key(away);
            let mut marks = marks.iter().chain(&tower.arrivals);
            let mark = marks.find(|mark| mark.kit.eq_ignore_ascii_case(&room.kit.name));
            let arrival = mark.and_then(|mark| marked(room, mark));
            let arrival = arrival.or_else(|| beside(cells, objects, end?)).or(exit);
            let arrival = arrival.unwrap_or_else(|| start_of(room));
            let run = RoomRun {
                arrival,
                exit: exit.unwrap_or(arrival),
                quiet,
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

    /// The pad of its last room when that room is one of `tower`'s Pinnacles, with the zone name
    /// its floor gives it ([`crate::tower::Floor::zone`]).
    #[must_use]
    pub fn pinnacle_zone<'t>(&self, tower: &'t TowerData) -> Option<(usize, &'t str)> {
        let last = self.rooms.len().checked_sub(1)?;
        let kit = &self.rooms[last].kit.name;
        let mut floors = tower.floors.iter();
        let floor = floors.find(|floor| floor.pinnacle.kit.eq_ignore_ascii_case(kit))?;
        Some((last, floor.zone.as_str()))
    }

    /// The run's room whose pad holds `x`.
    #[must_use]
    pub fn run_at(&self, x: f32) -> Option<&RoomRun> {
        self.runs.get(self.room_at(x)?)
    }

    /// The pad of the run's room that holds `x`.
    #[must_use]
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

    /// Where players appear: the first room's arrival ([`RoomRun::arrival`], else [`start_of`]).
    #[must_use]
    pub fn spawn(&self) -> [f32; 3] {
        let run = self.runs.first().map(|run| run.arrival);
        let arrival = run.or(self.arrival);
        arrival.unwrap_or_else(|| start_of(&self.rooms[0]))
    }

    /// The arrival a player at `at` in a run's room marks ([`TowerArrival`]), its pieces' cells
    /// read from `source`: the cell of its feet in the part whose block it stands on, one or two
    /// under them (the last part with a cell there, whose cell [`PlacedDungeon::cells`] keeps),
    /// else in the last part whose box holds it. `Err` names that part's piece when the room places
    /// it more than once, since a mark takes its first ([`Pads::with_runs`]).
    #[must_use]
    pub fn mark(
        &self,
        at: [f32; 3],
        source: &dyn PieceSource,
    ) -> Option<Result<TowerArrival, String>> {
        let pad = self.room_at(at[0])?;
        let (room, cells) = (&self.rooms[pad], &self.cells[pad]);
        // Its feet stand on the cell's floor.
        let cell @ [x, y, z] = [at[0].floor(), at[1].round(), at[2].floor()].map(|at| at as i32);
        let parts = &room.layout.placed;
        let local = |placed: &Placed, at: [i32; 3]| {
            let offset = [0, 1, 2].map(|i| at[i] - room.origin[i] - placed.offset[i]);
            turn(offset, inverse(placed.turns))
        };
        let solid = |y| matches!(cells.at(x, y, z), Some(Some(cell)) if cell.is_solid());
        let floor = [y - 1, y - 2].into_iter().find(|&y| solid(y));
        let writes = |placed: &&Placed, y| {
            let at = local(placed, [x, y, z]);
            let piece = source.cells(&room.kit.pieces[placed.piece].shape);
            piece.is_ok_and(|piece| piece.cells.iter().any(|cell| cell.pos == at))
        };
        let on = floor.and_then(|y| parts.iter().rev().find(|placed| writes(placed, y)));
        let boxed = || parts.iter().rev().find(|placed| holds(room, placed, cell));
        let placed = on.or_else(boxed)?;
        let piece = &room.kit.pieces[placed.piece].shape.name;
        let named = |other: &&Placed| room.kit.pieces[other.piece].shape.name == *piece;
        if parts.iter().filter(named).count() > 1 {
            return Some(Err(piece.clone()));
        }
        Some(Ok(TowerArrival {
            kit: room.kit.name.clone(),
            piece: piece.clone(),
            cell: local(placed, cell),
        }))
    }

    /// The block column `spawn` stands in.
    #[must_use]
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

/// The teleporter ends (tag 7) of `room` its players may arrive beside, and its completion spots
/// (tag 8) in quiet parts ([`RoomRun`]); `portal` its next portal's cell.
fn entrances(room: &PlacedDungeon, portal: Option<[i32; 3]>) -> (Vec<[i32; 3]>, Vec<[i32; 3]>) {
    let (mut ends, mut quiet) = (Vec::new(), Vec::new());
    for (part, placed) in room.layout.placed.iter().enumerate() {
        let spots = room.spots_of(part);
        let has = |kinds: &[Spot]| spots.iter().any(|(spot, _)| kinds.contains(spot));
        let of = |kind: Spot| spots.iter().filter(move |(spot, _)| *spot == kind);
        let calm = !has(&[Spot::Enemy, Spot::Quest, Spot::Boss]);
        let portal = portal.is_some_and(|at| holds(room, placed, at));
        if calm || portal || has(&[Spot::Exit]) {
            ends.extend(of(Spot::Teleporter).map(|&(_, at)| at));
        }
        if calm {
            quiet.extend(of(Spot::Completion).map(|&(_, at)| at));
        }
    }
    (ends, quiet)
}

/// Whether the box of `placed`, a part of `room`, holds the world's cell `at`.
fn holds(room: &PlacedDungeon, placed: &Placed, at: [i32; 3]) -> bool {
    let (low, high) = placed.bounds(&room.kit.pieces[placed.piece].shape);
    (0..3).all(|i| (low[i]..=high[i]).contains(&(at[i] - room.origin[i])))
}

/// Where `mark` takes `room`'s players in: its cell in the first part of its piece.
fn marked(room: &PlacedDungeon, mark: &TowerArrival) -> Option<[f32; 3]> {
    let mut parts = room.layout.placed.iter();
    let placed = parts.find(|placed| room.kit.pieces[placed.piece].shape.name == mark.piece)?;
    let at = placed.at(mark.cell);
    Some(stand([0, 1, 2].map(|i| at[i] + room.origin[i])))
}

/// Where a player stands beside the cell `at` of a room of `cells`: the first cell beside it in x
/// and z, else on a diagonal, with a block one or two under it (OBSERVED: two kits' teleporter
/// ends stand that high), air at its feet and head and none of `objects` (ours: an object's
/// collision is unknown); `None` when none does.
fn beside(cells: &DungeonCells, objects: &[ObjectSpec], at: [i32; 3]) -> Option<[f32; 3]> {
    let [x, y, z] = at;
    let solid = |x, y, z| matches!(cells.at(x, y, z), Some(Some(cell)) if cell.is_solid());
    let taken = |cell: [i32; 3]| objects.iter().any(|object| object.cell.to_array() == cell);
    let free = |&[x, z]: &[i32; 2]| {
        let floor = solid(x, y - 1, z) || solid(x, y - 2, z);
        floor && !solid(x, y, z) && !solid(x, y + 1, z) && !taken([x, y, z])
    };
    let axes = [[1, 0], [-1, 0], [0, 1], [0, -1]];
    let diagonals = [[1, 1], [1, -1], [-1, 1], [-1, -1]];
    let mut sides = axes
        .iter()
        .chain(&diagonals)
        .map(|[dx, dz]| [x + dx, z + dz]);
    sides.find(free).map(|[x, z]| stand([x, y, z]))
}
