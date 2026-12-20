//! The hub's plaza as a blueprint ("The plaza blueprint"): the
//! dungeon archive's [`HUB_PLAZA_BLUEPRINT`], read in place as a one-piece kit and stamped with
//! its origin at [`HUB_PLAZA_ORIGIN`] over the map columns its box covers
//! ([`crate::ColumnSet::with_stamped_plaza`]). Or the whole hub of a seasonal hub kit of the
//! archive: its base with one piece on each socket ([`hub_layout`]), the base's plug at
//! [`HUB_KIT_ORIGIN`] ([`PlazaStamp::assembled`], [`crate::ColumnSet::archive_hub`]).

use std::sync::Arc;

use libretrv_content::dungeon::Kit;
use libretrv_content::kiwi::Cell;

use crate::columns::{AIR_CELL, COLUMN_EDGE, NO_ITEM_CELL_BIT, PROTECTED_CELL_BIT, column_origin};
use crate::dungeons::{DungeonCells, Layout, PieceSource, Placed, PlacedDungeon, inverse, turn};
use crate::error::WorldError;
use crate::objects::ObjectSpec;

/// The plaza's blueprint in the dungeon archive's `poi` folder, without `.blueprint`, chosen
/// because it lays out the hub with every station of the game.
pub const HUB_PLAZA_BLUEPRINT: &str = "e_g_start_cs";

/// Where the blueprint's own origin stands in the hub.
pub const HUB_PLAZA_ORIGIN: [i32; 3] = [63, 83, 64];

/// Where the plug of a seasonal hub kit's base stands: its footprint x and z 2 to 126, its
/// spawn piece over the hub's spawn column, its floor at
/// [`crate::provisional::HUB_SURFACE_Y`].
pub const HUB_KIT_ORIGIN: [i32; 3] = [64, 81, 64];

/// The layout of a seasonal hub kit: its root (piece 0) unturned, and each other piece on the
/// root's socket of its plug's number, turned as the assembler turns a piece onto a socket.
/// A piece no socket takes, or a socket two pieces want, is an error.
pub fn hub_layout(kit: &Kit) -> Result<Layout, WorldError> {
    let invalid =
        |why: String| WorldError::InvalidContent(format!("the hub kit {}: {why}", kit.name));
    let Some(root) = kit.pieces.first() else {
        return Err(invalid("no pieces".to_owned()));
    };
    let plug = root.shape.plug.pos;
    let root = Placed {
        piece: 0,
        turns: 0,
        offset: [-plug[0], -plug[1], -plug[2]],
    };
    let sockets = &kit.pieces[0].shape.sockets;
    let mut placed = vec![root];
    let mut taken = vec![false; sockets.len()];
    for (index, piece) in kit.pieces.iter().enumerate().skip(1) {
        let plug = piece.shape.plug;
        let Some(at) = sockets
            .iter()
            .position(|socket| socket.number == plug.number)
        else {
            return Err(invalid(format!("no socket takes {}", piece.shape.name)));
        };
        if std::mem::replace(&mut taken[at], true) {
            return Err(invalid(format!("two pieces for socket {}", plug.number)));
        }
        let socket = sockets[at];
        let turns = (socket.turns + root.turns + inverse(plug.turns)) & 3;
        let [x, y, z] = root.at(socket.pos);
        let p = turn(plug.pos, turns);
        placed.push(Placed {
            piece: index,
            turns,
            offset: [x - p[0], y - p[1], z - p[2]],
        });
    }
    Ok(Layout { placed, queries: 0 })
}

/// The origins of the map columns the hub kit `kit` covers with its base's plug at `origin`, in
/// order: those of its [`PlazaStamp::assembled`] stamp, without reading its cells.
pub fn hub_origins(kit: &Kit, origin: [i32; 3]) -> Result<Vec<[i32; 2]>, WorldError> {
    let (low, high) = hub_layout(kit)?.bounds(kit);
    let at = |p: [i32; 3]| std::array::from_fn(|axis| origin[axis] + p[axis]);
    Ok(box_origins(at(low), at(high)))
}

/// The origins of the map columns the box `low` to `high` covers, in order.
fn box_origins(low: [i32; 3], high: [i32; 3]) -> Vec<[i32; 2]> {
    let [x0, z0] = column_origin(low[0], low[2]);
    let [x1, z1] = column_origin(high[0], high[2]);
    let step = COLUMN_EDGE as usize;
    (x0..=x1)
        .step_by(step)
        .flat_map(|x| (z0..=z1).step_by(step).map(move |z| [x, z]))
        .collect()
}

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
        let layout = Layout {
            placed: vec![Placed {
                piece: 0,
                turns: 0,
                offset: [0, 0, 0],
            }],
            queries: 0,
        };
        Self::placed(kit, layout, source, origin, |_| Some(origin[1]))
    }

    /// The hub kit `kit` laid out by [`hub_layout`], its cells from `source`, the root's plug at
    /// `origin`. Its ground is the top of its cells in the block column `floor`.
    pub fn assembled(
        kit: Arc<Kit>,
        source: &dyn PieceSource,
        origin: [i32; 3],
        floor: [i32; 2],
    ) -> Result<Self, WorldError> {
        let layout = hub_layout(&kit)?;
        Self::placed(kit, layout, source, origin, |cells| {
            let column = cells.column(floor[0], floor[1]);
            (column.iter())
                .filter(|(_, cell)| cell.is_some_and(|cell| cell.kind != AIR_CELL.kind))
                .map(|(y, _)| *y)
                .max()
        })
    }

    /// `kit`'s `layout` with the root's plug at `origin`, its ground where `ground` finds it in
    /// its cells.
    fn placed(
        kit: Arc<Kit>,
        layout: Layout,
        source: &dyn PieceSource,
        origin: [i32; 3],
        ground: impl Fn(&DungeonCells) -> Option<i32>,
    ) -> Result<Self, WorldError> {
        let name = kit.name.clone();
        let (low, high) = layout.bounds(&kit);
        let low: [i32; 3] = std::array::from_fn(|axis| origin[axis] + low[axis]);
        let high: [i32; 3] = std::array::from_fn(|axis| origin[axis] + high[axis]);
        if low[1] < 0 || high[1] > 255 {
            return Err(WorldError::InvalidContent(format!(
                "the hub's plaza {name} at {origin:?} leaves the world's height"
            )));
        }
        let placed = PlacedDungeon::new(kit, layout, origin);
        let cells = placed.cells(source, false)?;
        let objects = placed.objects(source)?;
        let Some(ground) = ground(&cells) else {
            return Err(WorldError::InvalidContent(format!(
                "the hub's plaza {name} has no floor at its spawn"
            )));
        };
        Ok(Self {
            name,
            low,
            high,
            ground,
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
        box_origins(self.low, self.high)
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

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use libretrv_content::blueprint::BoundingBox;
    use libretrv_content::dungeon::{
        Joint, KitKind, KitPiece, PieceCell, PieceCells, PieceObject, PieceShape,
    };

    use super::*;
    use crate::GenSettings;
    use crate::columns::ColumnSet;
    use crate::dungeons::MemoryPieces;

    /// A piece `name` of `plug`, `sockets` and `bounds`, its `cells` (kind by cell) and `objects`
    /// in `source`.
    fn piece(
        source: &mut MemoryPieces,
        name: &str,
        (plug, sockets): (Joint, Vec<Joint>),
        bounds: ([i32; 3], [i32; 3]),
        cells: &[([i32; 3], u16)],
        objects: &[([i32; 3], &str)],
    ) -> KitPiece {
        let path = PathBuf::from(format!("{name}.blueprint"));
        source.insert(
            path.clone(),
            PieceCells {
                cells: (cells.iter())
                    .map(|&(pos, kind)| PieceCell { pos, kind, data: 0 })
                    .collect(),
                objects: (objects.iter())
                    .map(|&(pos, prefab)| PieceObject {
                        pos,
                        prefab: prefab.into(),
                        turns: 0,
                    })
                    .collect(),
                ..PieceCells::default()
            },
        );
        let shape = PieceShape {
            name: name.into(),
            path,
            plug,
            sockets,
            tags: Vec::new(),
            bounds: BoundingBox {
                min: bounds.0,
                max: bounds.1,
            },
            collisions: Vec::new(),
            cells: cells.len(),
        };
        KitPiece {
            shape: Arc::new(shape),
            quantity: 1,
            weight: 1.0,
        }
    }

    fn joint(number: u8, pos: [i32; 3]) -> Joint {
        Joint {
            number,
            turns: 2,
            pos,
        }
    }

    #[test]
    fn a_hub_kit_stamps_its_pieces_on_their_sockets() {
        // A base with its plug at (0, 2, 0) and sockets 1 and 2 five blocks east and west, its
        // floor cell under the plug; piece 1 a block and a marker, piece 2 a block. Every joint
        // has turns 2, as the archive's hub kits.
        let mut source = MemoryPieces::new();
        let base = piece(
            &mut source,
            "zq_base",
            (
                joint(0, [0, 2, 0]),
                vec![joint(1, [5, 1, 0]), joint(2, [-5, 1, 0])],
            ),
            ([-8, 0, -3], [8, 2, 3]),
            &[([0, 1, 0], 3)],
            &[],
        );
        let east = piece(
            &mut source,
            "zq_east",
            (joint(1, [0, 1, 0]), Vec::new()),
            ([0, 1, 0], [0, 2, 1]),
            &[([0, 2, 0], 1)],
            &[([0, 2, 1], "npc/zq_east")],
        );
        let west = piece(
            &mut source,
            "zq_west",
            (joint(2, [1, 1, 0]), Vec::new()),
            ([1, 1, 0], [1, 2, 0]),
            &[([1, 2, 0], 51)],
            &[],
        );
        let kit = Kit {
            name: "zq_hub".into(),
            kind: KitKind::Dungeon,
            pieces: vec![base, east, west],
            bounds: None,
            skipped: Vec::new(),
            folder: String::new(),
            captured: false,
        };
        let layout = hub_layout(&kit).unwrap();
        let offsets: Vec<_> = (layout.placed.iter())
            .map(|p| (p.turns, p.offset))
            .collect();
        assert_eq!(
            offsets,
            [(0, [0, -2, 0]), (0, [5, -2, 0]), (0, [-6, -2, 0])]
        );
        let stamp =
            PlazaStamp::assembled(Arc::new(kit.clone()), &source, [64, 81, 64], [64, 64]).unwrap();
        // The base's origin is at (64, 79, 64): its floor at 80, the pieces' blocks at 81.
        assert_eq!(stamp.ground(), 80);
        let air = AIR_CELL;
        let kind = |x, y, z| stamp.cell(x, y, z, air).map(|cell| cell.kind);
        assert_eq!(kind(64, 80, 64), Some(3));
        assert_eq!(kind(69, 81, 64), Some(1));
        assert_eq!(kind(59, 81, 64), Some(51));
        assert_eq!(kind(60, 81, 64), Some(0));
        let marker: Vec<_> = (stamp.objects().iter())
            .map(|object| (object.path.as_str(), object.cell.to_array()))
            .collect();
        assert_eq!(marker, [("npc/zq_east", [69, 81, 65])]);
        assert_eq!(stamp.origins(), [[48, 48], [48, 64], [64, 48], [64, 64]]);
        assert_eq!(hub_origins(&kit, [64, 81, 64]).unwrap(), stamp.origins());
        // No captured column under it: its columns are generated level at its floor, then
        // stamped, with generated ground behind.
        let set = ColumnSet::archive_hub(&stamp, None, GenSettings::default()).unwrap();
        let at = |x: i32, y: i32, z: i32| {
            let [ox, oz] = column_origin(x, z);
            let column = set.column([ox, oz]).expect("a stamped column");
            column
                .cell((x - ox) as usize, y as usize, (z - oz) as usize)
                .unwrap()
        };
        assert_eq!(at(69, 81, 64).kind, 1);
        assert_ne!(at(69, 81, 64).data & PROTECTED_CELL_BIT, 0);
        assert_eq!((at(50, 80, 50).kind, at(50, 81, 50).kind), (2, 0));
        assert_eq!(set.entry_origins(), stamp.origins());
        assert_eq!(
            set.generator().map(|generator| generator.ground()),
            Some(80)
        );
        // A piece no socket takes is refused.
        let mut extra = kit;
        let lone = extra.pieces[1].clone();
        extra.pieces.push(lone);
        assert!(hub_layout(&extra).is_err());
    }
}
