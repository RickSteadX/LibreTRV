//! Carves the Cursed Skylands' lots and kits (pipeline stages 6 and 7), in this order.

use std::borrow::Cow;
use std::collections::BTreeSet;

use libretrv_content::kiwi::Cell;

use super::{LOT_BASE, LOT_DEPTH, Made, SkyGround, lift};
use crate::adventure::{AdventureGround, Plant, holds_block};
use crate::columns::column_origin;
use crate::dungeons::{PlacedDungeon, Spot};

impl AdventureGround {
    /// Stages 6 and 7 of the Skylands' block column `(x, z)`, whose cells through its decorations
    /// are `cells` with `plant` on it: its lot, its pad, then its kits.
    pub(in crate::adventure) fn lots_and_kits(
        &self,
        sky: &SkyGround,
        mut cells: Vec<(i32, Cell)>,
        mut plant: Option<(i32, &'static Plant)>,
        x: i32,
        z: i32,
    ) -> Made {
        if let Some(&floor) = sky.lots.get(&column_origin(x, z)) {
            carve_lot(&mut cells, &mut plant, &sky.natural(x, z), floor);
        }
        let shrines = self.shrine_column(x, z);
        if let Some(floor) = self.shrine_floor(x, z) {
            cells.retain(|&(y, _)| y <= floor);
            plant = plant.filter(|&(y, _)| y <= floor);
        }
        cells.retain(|(y, _)| (0..256).contains(y));
        lift(&mut cells);
        let made = Made {
            cells: cells.into(),
            records: Vec::new().into(),
            plant,
        };
        let made = made.built(&shrines.0, &shrines.1);
        let kits = self.dungeons_covering(x, z, 0);
        kits.iter().fold(made, |made, kit| {
            let cells = self.dungeon_cells(kit);
            let column = with_head_room(kit, cells.column(x, z), &made, x, z);
            made.built(&column, cells.records(x, z))
        })
    }
}

/// `column`, the cells of `kit` in the block column `(x, z)`, with air over a portal's spot on
/// its top where `made` holds a block there, so that a player taken there has room for his head.
fn with_head_room<'a>(
    kit: &PlacedDungeon,
    column: &'a [(i32, Option<Cell>)],
    made: &Made,
    x: i32,
    z: i32,
) -> Cow<'a, [(i32, Option<Cell>)]> {
    let Some(&(top, None)) = column.last() else {
        return Cow::Borrowed(column);
    };
    let portal = |spot: Spot| matches!(spot, Spot::Teleporter | Spot::Completion | Spot::Exit);
    if !holds_block(made.cell(top + 1))
        || !(kit.spots().iter()).any(|&(spot, at)| portal(spot) && at == [x, top, z])
    {
        return Cow::Borrowed(column);
    }
    let mut room = column.to_vec();
    room.push((top + 1, None));
    Cow::Owned(room)
}

/// The lot whose floor is `floor` carved in the block column whose cells are `cells`, rising, with
/// `plant` on it, `natural` its natural cells and ore.
fn carve_lot(
    cells: &mut Vec<(i32, Cell)>,
    plant: &mut Option<(i32, &'static Plant)>,
    natural: &[(i32, Cell)],
    floor: i32,
) {
    let base = floor - LOT_DEPTH..floor;
    let natural: BTreeSet<i32> = natural.iter().map(|&(y, _)| y).collect();
    let grown = plant.take().map(|(y, _)| y);
    cells.retain(|&(y, _)| {
        !base.contains(&y) && !(y >= floor && natural.contains(&y)) && Some(y) != grown
    });
    cells.extend(base.map(|y| (y, LOT_BASE)));
    cells.sort_unstable_by_key(|(y, _)| *y);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adventure::solid;

    /// A lot's base takes the place of the ground and a root under its floor. The natural cells
    /// over it go, a plate's too, and its plant. A decoration's cells over it stay, as the
    /// stone under its base does.
    #[test]
    fn lot_clears_ground_keeps_decor() {
        let (stone, grass, wood) = (solid(3, 0), solid(2, 0), solid(21, 7));
        // Stone 10..=89, grass 90, a plate 130..=132; a root at 80, a trunk 95..=99.
        let natural: Vec<(i32, Cell)> = (10..90)
            .map(|y| (y, stone))
            .chain([(90, grass)])
            .chain((130..133).map(|y| (y, stone)))
            .collect();
        let mut cells = natural.clone();
        cells.retain(|&(y, _)| y != 80);
        cells.push((80, wood));
        cells.extend((95..100).map(|y| (y, wood)));
        cells.sort_unstable_by_key(|(y, _)| *y);
        let mut plant = None;
        carve_lot(&mut cells, &mut plant, &natural, 86);
        let at = |y: i32| cells.iter().find(|(at, _)| *at == y).map(|&(_, cell)| cell);
        assert_eq!(at(34), Some(stone));
        assert!((35..86).all(|y| at(y) == Some(LOT_BASE)));
        assert!([86, 90, 130, 132].into_iter().all(|y| at(y).is_none()));
        assert!((95..100).all(|y| at(y) == Some(wood)));
    }
}
