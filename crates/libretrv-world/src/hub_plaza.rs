//! The hub's plaza as a blueprint ("The plaza blueprint"): the
//! dungeon archive's [`HUB_PLAZA_BLUEPRINT`], read in place as a one-piece kit and stamped with
//! its origin at [`HUB_PLAZA_ORIGIN`] over the map columns its box covers
//! ([`crate::ColumnSet::with_stamped_plaza`]).

use std::sync::Arc;

use libretrv_content::dungeon::Kit;
use libretrv_content::kiwi::Cell;

use crate::columns::{AIR_CELL, COLUMN_EDGE, NO_ITEM_CELL_BIT, PROTECTED_CELL_BIT, column_origin};
use crate::dungeons::{DungeonCells, Layout, PieceSource, Placed, PlacedDungeon};
use crate::error::WorldError;
use crate::objects::ObjectSpec;

/// The plaza's blueprint in the dungeon archive's `poi` folder, without `.blueprint`, chosen
/// because it lays out the hub with every station of the game.
pub const HUB_PLAZA_BLUEPRINT: &str = "e_g_start_cs";

/// Where the blueprint's own origin stands in the hub.
pub const HUB_PLAZA_ORIGIN: [i32; 3] = [63, 83, 64];

/// The hub's plaza blueprint placed at its origin: its cells, its box and its objects (module
/// docs).
#[derive(Debug, Clone)]
pub struct PlazaStamp {
    name: String,
    /// The world box of its cells, lowest and highest corner.
    low: [i32; 3],
    high: [i32; 3],
    /// The top of its ground, its own y 0.
    ground: i32,
    cells: DungeonCells,
    objects: Vec<ObjectSpec>,
}

impl PlazaStamp {
    /// The one-piece `kit` (`libretrv_content::dungeon::load_poi`, rooted at the blueprint's
    /// origin), its cells from `source`, unturned with its root at `origin`.
    pub fn new(
        kit: Arc<Kit>,
        source: &dyn PieceSource,
        origin: [i32; 3],
    ) -> Result<Self, WorldError> {
        if kit.pieces.len() != 1 {
            return Err(WorldError::InvalidContent(format!(
                "the hub's plaza {} is no one-piece kit",
                kit.name
            )));
        }
        let name = kit.name.clone();
        let bounds = kit.pieces[0].shape.bounds;
        let low = std::array::from_fn(|axis| origin[axis] + bounds.min[axis]);
        let high = std::array::from_fn(|axis| origin[axis] + bounds.max[axis]);
        if low[1] < 0 || high[1] > 255 {
            return Err(WorldError::InvalidContent(format!(
                "the hub's plaza {name} at {origin:?} leaves the world's height"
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
        let placed = PlacedDungeon::new(kit, layout, origin);
        let cells = placed.cells(source, false)?;
        let objects = placed.objects(source)?;
        Ok(Self {
            name,
            low,
            high,
            ground: origin[1],
            cells,
            objects,
        })
    }

    /// The blueprint's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The top of its ground.
    pub fn ground(&self) -> i32 {
        self.ground
    }

    /// The origins of the map columns its box covers, in order.
    pub fn origins(&self) -> Vec<[i32; 2]> {
        let [x0, z0] = column_origin(self.low[0], self.low[2]);
        let [x1, z1] = column_origin(self.high[0], self.high[2]);
        let step = COLUMN_EDGE as usize;
        (x0..=x1)
            .step_by(step)
            .flat_map(|x| (z0..=z1).step_by(step).map(move |z| [x, z]))
            .collect()
    }

    /// Whether the block column `(x, z)` lies in its box.
    pub fn holds(&self, x: i32, z: i32) -> bool {
        (self.low[0]..=self.high[0]).contains(&x) && (self.low[2]..=self.high[2]).contains(&z)
    }

    /// What it writes at `(x, y, z)` of a column it covers, `open` the column's open air (module
    /// docs): `None` where the column keeps its own cell.
    pub fn cell(&self, x: i32, y: i32, z: i32, open: Cell) -> Option<Cell> {
        if !self.holds(x, z) {
            return (y > self.ground).then_some(open);
        }
        if y < self.low[1] {
            return None;
        }
        let own = self.cells.column(x, z).iter().find(|(at, _)| *at == y);
        Some(match own.and_then(|(_, cell)| *cell) {
            Some(cell) if cell.kind != AIR_CELL.kind => Cell {
                data: cell.data | NO_ITEM_CELL_BIT | PROTECTED_CELL_BIT,
                ..cell
            },
            _ => open,
        })
    }

    /// The block entities its cells in the block column `(x, z)` carry, by height.
    pub fn records(&self, x: i32, z: i32) -> &[(i32, Vec<u8>)] {
        self.cells.records(x, z)
    }

    /// The lowest height it writes in the block column `(x, z)` of a column it covers.
    pub fn bottom(&self, x: i32, z: i32) -> i32 {
        if self.holds(x, z) {
            self.low[1]
        } else {
            self.ground + 1
        }
    }

    /// Its markers: the objects its anchors place, each on its cell.
    pub fn objects(&self) -> &[ObjectSpec] {
        &self.objects
    }
}
