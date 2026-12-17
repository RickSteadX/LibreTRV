//! The Cursed Skylands' lots and kits (notes/sky/plan.md section 3.2, stages 6 and 7; U9, gems
//! G38), in this order:
//!
//! - **A lot** ([`crate::adventure::lots`]): its base, [`LOT_DEPTH`] cells of [`LOT_BASE`] under
//!   its floor, in place of whatever stands there (kind 6 wins over a root); the natural cells over
//!   it gone, a pond plate's too, and its plant; a decoration's cells over it stay, as the natural
//!   ground under its base does (OBSERVED, notes/sky/gen-radiant_bigisland.md section 6: everything
//!   natural above a lot's top gone, its stone deeper than the base kept, decorations, currents and
//!   water over lots).
//! - **A spawn pad** ([`crate::adventure::shrines`]): every cell over its floor within its
//!   footprints carved (OBSERVED, notes/sky/gap-1-6.md section 3.8: the ground under the pad flat
//!   at its origin − 1), then its cells, as a structure's.
//! - **The kits**, Larges and lairs, stamped as structure, which takes the place of whatever it
//!   meets ([`Made::built`]; OBSERVED: no levelling under a Large, boss rooms hanging under thin
//!   islands). Over a portal's spot (a teleporter's, a completion's, an exit's) on the top of its
//!   block column the cell over it is air too, natural ground or a decoration there cleared: a
//!   player taken there stands (ours, INFERRED: OBSERVED none of the 65 seen exits of the lair
//!   roots notes/sky/gap-1-6.md fits under natural ground, where 6 % of all 152,414 captured kit
//!   columns hold natural ground over their highest kit cell; the official rule UNKNOWN).
//!
//! The air currents are lifted anew after each.

use std::borrow::Cow;
use std::collections::BTreeSet;

use libretrv_content::kiwi::Cell;

use super::{LOT_BASE, LOT_DEPTH, Made, SkyGround, lift};
use crate::adventure::{AdventureGround, Plant, holds_block};
use crate::columns::column_origin;
use crate::dungeons::{PlacedDungeon, Spot};

impl AdventureGround {
    /// Stages 6 and 7 of the Skylands' block column `(x, z)`, whose cells through its decorations
    /// are `cells` with `plant` on it: its lot, its pad, then its kits (module docs).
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
/// its top where `made` holds a block there, so that a player taken there has room for his head
/// (module docs).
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
/// `plant` on it, `natural` its natural cells and ore (module docs).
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

    /// U9 test 2's carve: a lot's base takes the place of the ground and a root under its floor,
    /// the natural cells over it go, a plate's too, and its plant; a decoration's cells over it
    /// stay, as the stone under its base does.
    #[test]
    fn a_lot_clears_the_natural_ground_over_it_and_keeps_the_decorations() {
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
