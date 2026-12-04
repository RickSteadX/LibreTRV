//! Candoria's strata (survey-candy 1.2, EXACT on 99.2 to 99.8 % of the official cells under the
//! soil): every cell between the floor and the soil is a colour block (kind 21) whose colour
//! follows from the column's ground height `H` and its own `y` alone. Bands 6 thick, red, plum,
//! mauve, each with 2 of white over it, repeating every 24 blocks; one plum band is skipped where
//! the rule changes phase. The bands sit one block higher for every `divisor` blocks of `H`: 2 in
//! the Sugar Steppes (candy01), so they tilt with the ground at half its slope; 10 in the Cupcake
//! Canyon and the Cocoa Craters, so they lie flat and step once in 10.

use libretrv_content::kiwi::Cell;

use crate::adventure::shapes::Strata;
use crate::columns::SOLID_LIGHT;

/// The colours (kind 21, value the RGB; OBSERVED).
const RED: u32 = 0xFF_6089;
const WHITE: u32 = 0xED_EDED;
const PLUM: u32 = 0xDD_64E1;
const MAUVE: u32 = 0xD5_8CB7;

/// The sequence the bands repeat (OBSERVED): 6 red, 2 white, 6 plum, 2 white, 6 mauve, 2 white.
const SEQUENCE: [u32; 24] = [
    RED, RED, RED, RED, RED, RED, WHITE, WHITE, PLUM, PLUM, PLUM, PLUM, PLUM, PLUM, WHITE, WHITE,
    MAUVE, MAUVE, MAUVE, MAUVE, MAUVE, MAUVE, WHITE, WHITE,
];

/// The kind of colour blocks.
pub(super) const COLOUR_KIND: u16 = 21;

/// A colour block of `rgb`.
pub(super) const fn colour(rgb: u32) -> Cell {
    Cell {
        kind: COLOUR_KIND,
        data: rgb,
        light: SOLID_LIGHT,
    }
}

/// The colour at `y` under a ground whose height `H` gives `q = floor(H / divisor)`: with
/// `s = y - (q - 11)`, the sequence at `s - 20` from `s = 12` up and at `s - 4` under it, so the
/// plum band at `s = 12` is skipped.
pub(super) fn rgb(q: i32, y: i32) -> u32 {
    let s = y - (q - 11);
    let t = if s >= 12 { s - 20 } else { s - 4 };
    // In 0 to 23: the conversion is exact.
    SEQUENCE[t.rem_euclid(24) as usize]
}

/// The strata of a column whose ground height is its top `height` plus `K`, by divisor `M`.
fn banded<const M: i32, const K: i32>(height: i32, y: i32) -> Cell {
    colour(rgb((height + K).div_euclid(M), y))
}

/// How far a column's ground height may lie from its top, below and above: a frosted column's
/// ground is one under its frosting, an open lake's up to 15 over its bed.
pub(super) const OFFSETS: std::ops::RangeInclusive<i32> = -1..=15;

macro_rules! offsets {
    ($m:literal: $($k:literal)*) => {
        [$(Strata { cell: banded::<$m, $k> }),*]
    };
}

/// The strata by divisor 2 and 10, at each offset of [`OFFSETS`].
static HALVES: [Strata; 17] = offsets!(2: -1 0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15);
static TENTHS: [Strata; 17] = offsets!(10: -1 0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15);

/// The bands' step: one block for every 2 or every 10 blocks of the ground's height.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(try_from = "i32")]
pub(super) enum Divisor {
    Halves,
    Tenths,
}

impl TryFrom<i32> for Divisor {
    type Error = String;

    fn try_from(divisor: i32) -> Result<Self, String> {
        match divisor {
            2 => Ok(Self::Halves),
            10 => Ok(Self::Tenths),
            other => Err(format!("a strata divisor of 2 or 10, not {other}")),
        }
    }
}

/// The strata of a column whose ground's height lies `offset` blocks over its top (in
/// [`OFFSETS`]).
///
/// # Panics
///
/// For an offset outside [`OFFSETS`]: the shape keeps its offsets in that range.
pub(super) fn of(divisor: Divisor, offset: i32) -> &'static Strata {
    let table = match divisor {
        Divisor::Halves => &HALVES,
        Divisor::Tenths => &TENTHS,
    };
    let at = usize::try_from(offset - OFFSETS.start()).ok();
    at.and_then(|at| table.get(at))
        .unwrap_or_else(|| panic!("a strata offset in {OFFSETS:?}, not {offset}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bands_repeat_every_24_skip_one_plum_band_and_step_with_the_ground() {
        // q = 10 (H 100 to 109 by tenths): s = y + 1. From y 19 (s 20) a whole period from the
        // sequence's start: 6 red, 2 white, 6 plum, 2 white, 6 mauve, 2 white.
        let period: Vec<u32> = (19..43).map(|y| rgb(10, y)).collect();
        assert_eq!(period, SEQUENCE);
        // Under s = 12 the phase is 16 behind: red at y 3 to 8, white at 9 and 10, then mauve
        // from y 11 = q + 1, where plum would come: the skipped band.
        assert_eq!((3..9).map(|y| rgb(10, y)).collect::<Vec<_>>(), [RED; 6]);
        assert_eq!([rgb(10, 9), rgb(10, 10)], [WHITE; 2]);
        assert_eq!((11..17).map(|y| rgb(10, y)).collect::<Vec<_>>(), [MAUVE; 6]);
        // Ten blocks higher ground lifts every band by one.
        for y in 4..200 {
            assert_eq!(rgb(11, y + 1), rgb(10, y));
        }
        // The table's entries read the ground `K` over the top: a frosted column's one under it.
        let cell = |strata: &Strata, height: i32, y: i32| (strata.cell)(height, y);
        assert_eq!(cell(of(Divisor::Tenths, -1), 110, 50), colour(rgb(10, 50)));
        assert_eq!(cell(of(Divisor::Tenths, 0), 110, 50), colour(rgb(11, 50)));
        assert_eq!(cell(of(Divisor::Tenths, 12), 99, 50), colour(rgb(11, 50)));
        assert_eq!(cell(of(Divisor::Halves, 0), 101, 50), colour(rgb(50, 50)));
    }
}
