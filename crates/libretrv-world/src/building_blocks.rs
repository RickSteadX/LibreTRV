//! Building blocks the server changes on their own, by data/building_blocks.yaml (its header says
//! what each row is and where it was read): the monorail's switches, which a press turns
//! ([`switched`], the instance's press), and the mimic block, which becomes a copy of a neighbour
//! as it is placed ([`mimicked`]).

use std::collections::BTreeMap;
use std::sync::LazyLock;

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use crate::columns::{NO_ITEM_CELL_BIT, PROTECTED_CELL_BIT};
use crate::geom::BlockPos;
use crate::worldgen::MATERIAL_BITS;

/// data/building_blocks.yaml.
const BUILDING_BLOCKS_YAML: &str = include_str!("../../../data/building_blocks.yaml");

/// data/building_blocks.yaml, read.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Table {
    track_switches: Vec<TrackSwitches>,
    mimic: Mimic,
}

/// A track kind's switches.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TrackSwitches {
    kind: u16,
    rings: Vec<Vec<u32>>,
    turned: BTreeMap<u32, u32>,
}

/// The mimic block's rule.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mimic {
    kind: u16,
    copies: Vec<u16>,
    copies_with_value: Vec<u16>,
}

fn table() -> &'static Table {
    static TABLE: LazyLock<Table> = LazyLock::new(|| {
        serde_norway::from_str(BUILDING_BLOCKS_YAML)
            .unwrap_or_else(|error| panic!("building_blocks.yaml: {error}"))
    });
    &TABLE
}

/// The data word a press makes of a track cell of `kind` holding `data`: its value the next of
/// its ring, every other bit kept; `None` for a kind or piece with no switch.
#[must_use]
pub fn switched(kind: u16, data: u32) -> Option<u32> {
    let track = table().track_switches.iter().find(|row| row.kind == kind)?;
    let value = data & MATERIAL_BITS;
    let own = track.turned.get(&value).copied().unwrap_or(value);
    let ring = track.rings.iter().find(|ring| ring.contains(&own))?;
    let at = ring.iter().position(|&piece| piece == own)?;
    Some((data & !MATERIAL_BITS) | ring[(at + 1) % ring.len()])
}

/// The mimic block's kind.
#[must_use]
pub fn mimic_kind() -> u16 {
    table().mimic.kind
}

/// The six neighbours a mimic looks at, the four sides first, then above and below (FACT 457,
/// the offsets at 0x141363B50).
const NEIGHBOURS: [(i32, i32, i32); 6] = [
    (0, 0, -1),
    (1, 0, 0),
    (0, 0, 1),
    (-1, 0, 0),
    (0, 1, 0),
    (0, -1, 0),
];

/// What a mimic placed at `pos` holding `own` becomes, by the cells about it (`cell_at`): the
/// neighbour's cell as it shows, with the copy's data word, a protected one's copy giving no item
/// when it breaks (its bit 30 moved to [`NO_ITEM_CELL_BIT`]); `None` when no neighbour can be
/// copied, and it stays a mimic.
pub fn mimicked(
    pos: BlockPos,
    own: Cell,
    cell_at: impl Fn(BlockPos) -> Option<Cell>,
) -> Option<Cell> {
    let mimic = &table().mimic;
    let copies = |kind: u16| {
        mimic.copies.contains(&kind)
            || (own.data & MATERIAL_BITS > 0 && mimic.copies_with_value.contains(&kind))
    };
    let copyable = NEIGHBOURS.map(|(x, y, z)| {
        let at = BlockPos::new(pos.x + x, pos.y + y, pos.z + z);
        cell_at(at).filter(|cell| copies(cell.kind))
    });
    let sides: Vec<_> = copyable[..4].iter().flatten().collect();
    let &cell = match sides.len() {
        0 => copyable[5].as_ref().or(copyable[4].as_ref())?,
        // The client draws one at random; ours, the cell's position.
        n => sides[draw(pos) % n],
    };
    let data = if cell.data & PROTECTED_CELL_BIT != 0 {
        (cell.data & !PROTECTED_CELL_BIT) | NO_ITEM_CELL_BIT
    } else {
        cell.data
    };
    Some(Cell { data, ..cell })
}

/// A number drawn from `pos` (ours).
fn draw(pos: BlockPos) -> usize {
    let mixed = (pos.x as u32).wrapping_mul(73_856_093)
        ^ (pos.y as u32).wrapping_mul(19_349_663)
        ^ (pos.z as u32).wrapping_mul(83_492_791);
    mixed as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_monorail_switches_and_the_mimic_copies_a_neighbour() {
        // The intersections swap, a turned one too, its turn and flags kept; the toggles go round.
        assert_eq!(switched(121, 10), Some(14));
        assert_eq!(
            switched(121, 2 << 29 | 1 << 27 | 12),
            Some(2 << 29 | 1 << 27 | 14)
        );
        assert_eq!(switched(121, 38), Some(30));
        assert_eq!(switched(121, 0), None);
        assert_eq!(switched(120, 10), None);
        let cell = |kind, data| Cell {
            kind,
            data,
            light: 0,
        };
        let mimic = cell(172, 0);
        let at = BlockPos::new(0, 10, 0);
        // A side wins over below; a protected side is copied giving no item instead.
        let side = |pos: BlockPos| match (pos.x, pos.y, pos.z) {
            (1, 10, 0) => Some(cell(3, PROTECTED_CELL_BIT | 5)),
            (0, 9, 0) => Some(cell(1, 0)),
            _ => Some(cell(0, 0)),
        };
        assert_eq!(
            mimicked(at, mimic, side),
            Some(cell(3, NO_ITEM_CELL_BIT | 5))
        );
        // No side: below, then above; a kind it copies only with a value waits for one.
        let below = |pos: BlockPos| (pos.y != 10).then(|| cell(if pos.y == 9 { 10 } else { 2 }, 0));
        assert_eq!(mimicked(at, mimic, below), Some(cell(2, 0)));
        assert_eq!(mimicked(at, cell(172, 1), below), Some(cell(10, 0)));
        assert_eq!(mimicked(at, mimic, |_| Some(cell(0, 0))), None);
    }
}
