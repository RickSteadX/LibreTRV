//! The ground of a world made for one run (Shadow Tower step T2): its rooms on pads, and air
//! everywhere else. Room `i`'s root plug stands on pad `i`, in a row along x; a pad is a dungeon's
//! box ([`Bounds::of`], FACT) rounded up to whole map columns, so no two rooms share a column, its
//! plug as high above `y` 0 as the box reaches below it, so the whole box lies in the world's
//! cells. A room's cells are its placed dungeon's ([`PlacedDungeon::cells`]). The pads are ours.

use std::fmt;
use std::sync::Arc;

use trove_content::dungeon::{Kit, KitKind};
use trove_content::kiwi::Cell;
use trove_store::Aabb;

use crate::columns::{AIR_CELL, COLUMN_EDGE, COLUMN_HEIGHT, ColumnData, ShellTemplate};
use crate::dungeon_runs::start_of;
use crate::dungeons::{Bounds, DungeonCells, Layout, PieceSource, PlacedDungeon};
use crate::error::WorldError;

/// A pad's width along x and z: a dungeon's box, rounded up to whole map columns.
pub const PAD: i32 = {
    let Bounds { min, max } = Bounds::of(KitKind::Dungeon);
    (max[0] - min[0] + COLUMN_EDGE) / COLUMN_EDGE * COLUMN_EDGE
};

/// A run's rooms on their pads.
pub struct Pads {
    rooms: Vec<Arc<PlacedDungeon>>,
    cells: Vec<DungeonCells>,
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
        let (mut placed, mut cells) = (Vec::new(), Vec::new());
        for (pad, (kit, layout)) in rooms.into_iter().enumerate() {
            let x = i32::try_from(pad).ok().and_then(|pad| pad.checked_mul(PAD));
            let x = x.ok_or_else(|| WorldError::InvalidContent("too many rooms".into()))?;
            let room = PlacedDungeon::new(kit, layout, [x - min[0], -min[1], -min[2]]);
            cells.push(room.cells(source)?);
            placed.push(Arc::new(room));
        }
        if placed.is_empty() {
            return Err(WorldError::InvalidContent("a run has no room".into()));
        }
        Ok(Self {
            rooms: placed,
            cells,
        })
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

    /// Where players appear: the first room's start ([`start_of`]).
    #[must_use]
    pub fn spawn(&self) -> [f32; 3] {
        start_of(&self.rooms[0])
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
