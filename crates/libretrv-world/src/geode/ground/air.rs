//! The air rule (G3; gap-2-2 §3, gap-2-7 §12): a cell no room writes is the cave's air (data 0,
//! light 0) when a room cell of a room kind (dirt, shell, path: not ore, not a turret) lies both
//! below and above it in its world column; else stone up to the stone's top, the void's air above
//! it (data 1, the sky's light under nothing written). OBSERVED: 2.44 M enclosed cells all air,
//! none stone; the mixed class above the kit's top is kept stone (INFERRED, 1.2 % wrong).

use libretrv_content::kiwi::{COLUMN_HEIGHT, Cell};

use super::{Laid, Put};

/// The void's air, under something written (`covered`) or under the open sky.
pub(super) fn void(laid: &Laid, covered: bool) -> Cell {
    Cell {
        kind: 0,
        data: laid.air.void,
        light: if covered { 0 } else { laid.air.sky },
    }
}

/// The cell for `p` that no room writes, with a room-kind cell below it (`below`), above it
/// (`above`), and anything written above it (`covered`).
fn unwritten(laid: &Laid, y: i32, below: bool, above: bool, covered: bool) -> Cell {
    if below && above {
        Cell::default()
    } else if y <= laid.stone.top {
        Cell {
            kind: laid.stone.kind,
            data: 0,
            light: 0,
        }
    } else {
        void(laid, covered)
    }
}

/// Every cell of the world column (x, z), from y 0 up.
pub(super) fn column(laid: &Laid, [x, z]: [i32; 2]) -> Vec<Put> {
    let height = COLUMN_HEIGHT as i32;
    let base: Vec<(Option<Put>, Option<u16>)> = (0..height).map(|y| laid.base([x, y, z])).collect();
    let room = |kind: Option<u16>| kind.is_some_and(|kind| laid.room_kinds.contains(&kind));
    let low = base.iter().position(|(_, kind)| room(*kind));
    let high = base.iter().rposition(|(_, kind)| room(*kind));
    let mut out = vec![(Cell::default(), None); base.len()];
    let mut covered = false;
    for (y, (put, _)) in base.into_iter().enumerate().rev() {
        out[y] = match put {
            Some(put) => {
                covered |= put.0.kind != 0;
                put
            }
            None => {
                let below = low.is_some_and(|low| low < y);
                let above = high.is_some_and(|high| high > y);
                let cell = unwritten(laid, y as i32, below, above, covered);
                (cell, None)
            }
        };
    }
    out
}

/// The cell at `p` and its body.
pub(super) fn cell(laid: &Laid, p: [i32; 3]) -> Put {
    let [x, y, z] = p;
    if !(0..COLUMN_HEIGHT as i32).contains(&y) {
        return (void(laid, false), None);
    }
    let (put, _) = laid.base(p);
    if let Some(put) = put {
        return put;
    }
    let room = |q: i32| {
        laid.base([x, q, z])
            .1
            .is_some_and(|kind| laid.room_kinds.contains(&kind))
    };
    let below = (0..y).rev().any(room);
    let mut above = false;
    let mut covered = false;
    for q in y + 1..COLUMN_HEIGHT as i32 {
        let (put, kind) = laid.base([x, q, z]);
        covered |= put.is_some_and(|put| put.0.kind != 0);
        if kind.is_some_and(|kind| laid.room_kinds.contains(&kind)) {
            above = true;
            break;
        }
    }
    (unwritten(laid, y, below, above, covered), None)
}
