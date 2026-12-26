//! The light a map column is sent with. The client takes it as it comes and works it out itself
//! only about blocks that change later (`FUN_14092f110`), by one rule (`FUN_14094c100`). A cell
//! has the greatest of what its block gives off and of each of its six neighbours' light less its
//! own opacity, each of three colours by itself. The sky's is 15 over the highest block of opacity
//! 2 or more (`FUN_140927370`), and spreads the same way below it. A chunk without a block mostly
//! goes without cells, which the client takes as air the sky lights whole (`FUN_140930170`), so it
//! lights what is beside it as such, as in the official columns.

use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::Arc;

use libretrv_content::kiwi::{self, CHUNK_CELLS, Cell, KiwiColumn};

use crate::columns::{ColumnData, SKY_LIGHT};

const EDGE: usize = kiwi::CHUNK_EDGE;
const HEIGHT: usize = kiwi::COLUMN_HEIGHT;
const CHUNKS: usize = HEIGHT / EDGE;
/// The edge of the cells a column's light is worked out over, its own and its neighbours'.
const REACH: usize = 3 * EDGE;
/// The least opacity that keeps the sky's light from falling straight down.
const COVERS: u8 = 2;

/// How much light a block of `kind` takes from what passes into it, 0 to 15 (a block type's +0x28,
/// its virtual +0xD8, kept by kind at 0x1413D0B30; the registrations of `FUN_14056eca0`).
#[must_use]
pub fn opacity(kind: u16) -> u8 {
    match kind {
        // Chests, matchmakers, projectors and the other blocks drawn as objects; kinds the client
        // does not register.
        5 | 61 | 77 | 78 | 175 | 177 | 180 | 181 | 0x100.. => 0,
        // Air, prefabs and their like, plants, glass, lava, balefire, pain air, air currents.
        0
        | 4
        | 7..=9
        | 11
        | 12
        | 18
        | 25
        | 34
        | 39
        | 54
        | 56
        | 59
        | 60
        | 62..=64
        | 67
        | 69
        | 73
        | 74
        | 86
        | 87
        | 89
        | 105..=107
        | 159
        | 160
        | 173
        | 174 => 1,
        // Water, chocolate, plugs and sockets, the dungeon gate and an unnamed two.
        19 | 38 | 57 | 58 | 65 | 80 | 81 | 157 | 171 => 4,
        _ => 15,
    }
}

/// The light `cell`'s block gives off, four bits a colour, red highest (a block type's virtual
/// +0xE0). The liquids' is their type's own colour (+8), the prefabs' and the LEDs' their cell's
/// value (0x140564EF0).
#[must_use]
pub fn glow(cell: Cell) -> u16 {
    match cell.kind {
        67 | 69 | 73 => 0x863,
        86 | 87 => 0x151,
        70 | 71 => 0x268,
        83 | 84 => 0x031,
        // The low twelve of the value's bits.
        4 | 7 | 12 | 59 | 60 | 63 | 64 | 89 | 94 | 105 | 107 | 160 | 174 => {
            (cell.data & 0xFFF) as u16
        }
        _ => 0,
    }
}

/// The opacity of a chunk's cells, two to a byte unless all the same.
enum Shades {
    Even(u8),
    Cells(Box<[u8; CHUNK_CELLS / 2]>),
}

/// What a column's blocks do to light, kept small: enough to light the columns around it.
pub(crate) struct Shade {
    chunks: [Shades; CHUNKS],
    /// By local z and x, the lowest height the sky lights straight.
    tops: [u16; EDGE * EDGE],
    /// A bit a chunk without cells.
    empty: u16,
    /// The cells that give off light, by column index, and what.
    lamps: Vec<(u32, u16)>,
}

impl Shade {
    pub(crate) fn of(column: &ColumnData) -> Self {
        let look = |cell: Cell| (opacity(cell.kind), glow(cell));
        Self::made(|k| (column.has_cells(k)).then(|| column.map_chunks(k..k + 1, look)))
    }

    /// Of the opacity and glow of each chunk's cells, `None` for a chunk without cells.
    fn made(chunk: impl Fn(usize) -> Option<Vec<(u8, u16)>>) -> Self {
        let mut tops = [0; EDGE * EDGE];
        let mut empty = 0;
        let mut lamps = Vec::new();
        let chunks = std::array::from_fn(|k| {
            let Some(cells) = chunk(k) else {
                empty |= 1 << k;
                return Shades::Even(opacity(0));
            };
            let base = k * CHUNK_CELLS;
            for (i, &(shade, light)) in cells.iter().enumerate() {
                if shade >= COVERS {
                    // Rising heights: the last is the highest, below 256.
                    tops[i % (EDGE * EDGE)] = ((base + i) / (EDGE * EDGE)) as u16;
                }
                if light != 0 {
                    // Below a column's 65,536 cells.
                    lamps.push(((base + i) as u32, light));
                }
            }
            let first = cells.first().map_or(0, |cell| cell.0);
            if cells.iter().all(|cell| cell.0 == first) {
                return Shades::Even(first);
            }
            let mut packed = Box::new([0; CHUNK_CELLS / 2]);
            for (byte, pair) in packed.iter_mut().zip(cells.as_chunks::<2>().0) {
                *byte = pair[0].0 | pair[1].0 << 4;
            }
            Shades::Cells(packed)
        });
        Self {
            chunks,
            tops: tops.map(|top| top + 1),
            empty,
            lamps,
        }
    }

    /// This one with the cells `edits` (column index and cell) in place of its own.
    pub(crate) fn with(&self, edits: &[(u32, Cell)]) -> Self {
        let mut shades: [Option<Box<[u8; CHUNK_CELLS / 2]>>; CHUNKS] = Default::default();
        let mut lamps = self.lamps.clone();
        let edited: HashSet<u32> = edits.iter().map(|&(at, _)| at).collect();
        lamps.retain(|(at, _)| !edited.contains(at));
        // Air in a chunk without cells changes nothing, nor gives it any.
        let bare = |k: usize| self.empty >> k & 1 != 0;
        for &(at, cell) in edits {
            let (k, i) = (at as usize / CHUNK_CELLS, at as usize % CHUNK_CELLS);
            if cell.kind == 0 && bare(k.min(CHUNKS - 1)) {
                continue;
            }
            let Some(chunk) = shades.get_mut(k) else {
                continue;
            };
            let chunk = chunk.get_or_insert_with(|| match &self.chunks[k] {
                Shades::Even(shade) => Box::new([shade | shade << 4; CHUNK_CELLS / 2]),
                Shades::Cells(cells) => cells.clone(),
            });
            let shift = i % 2 * 4;
            chunk[i / 2] = chunk[i / 2] & !(0xF << shift) | opacity(cell.kind) << shift;
            let light = glow(cell);
            if light != 0 {
                lamps.push((at, light));
            }
        }
        let mut empty = self.empty;
        let mut kept = shades.into_iter().enumerate();
        let chunks = std::array::from_fn(|_| match kept.next() {
            Some((k, Some(cells))) => {
                empty &= !(1 << k);
                Shades::Cells(cells)
            }
            Some((k, None)) => match &self.chunks[k] {
                Shades::Even(shade) => Shades::Even(*shade),
                Shades::Cells(cells) => Shades::Cells(cells.clone()),
            },
            None => Shades::Even(opacity(0)),
        });
        let mut edited = Self {
            chunks,
            tops: self.tops,
            empty,
            lamps,
        };
        for flat in edits.iter().map(|&(at, _)| at as usize % (EDGE * EDGE)) {
            let covers = |&y: &usize| edited.at(flat % EDGE, y, flat / EDGE) >= COVERS;
            // Below 256.
            edited.tops[flat] = (0..HEIGHT).rev().find(covers).unwrap_or(0) as u16 + 1;
        }
        edited
    }

    /// The opacity at chunk-local `x`, `z` and height `y`.
    fn at(&self, x: usize, y: usize, z: usize) -> u8 {
        match &self.chunks[y / EDGE] {
            Shades::Even(shade) => *shade,
            Shades::Cells(cells) => {
                let i = (y % EDGE * EDGE + z) * EDGE + x;
                cells[i / 2] >> (i % 2 * 4) & 0xF
            }
        }
    }
}

/// The column to light, in the middle, among those around it, by z then x from the minimum corner:
/// `None` for one unknown, which gives no light and lets none by.
pub(crate) type Around = [Option<Arc<Shade>>; 9];

/// The cells a column's light is worked out over: `y << 12 | z << 6 | x`, from the minimum corner
/// of the columns around it.
struct Field<'a> {
    columns: [Option<&'a Shade>; 9],
    /// By z and x, as in a cell's index.
    tops: [u16; LAYER],
}

/// The cells of a [`Field`] on one height, some past its edge unused.
const LAYER: usize = 1 << 12;
/// A step along z in a [`Field`].
const ROW: usize = 1 << 6;
/// Where light may come from into the middle column: the field without its outermost ring, whose
/// light does not reach it.
const INNER: std::ops::Range<usize> = 1..REACH - 1;

/// The place of a cell's column among [`Around`].
const fn column_of(index: usize) -> usize {
    (index >> 10 & 3) * 3 + (index >> 4 & 3)
}

impl<'a> Field<'a> {
    fn new(around: &'a Around) -> Self {
        let columns: [Option<&Shade>; 9] = std::array::from_fn(|i| around[i].as_deref());
        let mut tops = [0; LAYER];
        for z in 0..REACH {
            for x in 0..REACH {
                let column = columns[z / EDGE * 3 + x / EDGE];
                tops[z * ROW + x] = column.map_or(HEIGHT as u16, |column| {
                    column.tops[z % EDGE * EDGE + x % EDGE]
                });
            }
        }
        Self { columns, tops }
    }

    fn opacity(&self, index: usize) -> u8 {
        let column = self.columns[column_of(index)];
        let (x, y, z) = (index % EDGE, index / LAYER, index / ROW % EDGE);
        column.map_or(15, |column| column.at(x, y, z))
    }

    /// Whether the chunk `k` of the column `at` has no cells.
    fn is_empty(&self, at: usize, k: usize) -> bool {
        self.columns[at].is_some_and(|column| column.empty >> k & 1 != 0)
    }

    /// Whether the sky doesn't light the cell `index` whole.
    fn is_covered(&self, index: usize) -> bool {
        let y = index / LAYER;
        y < usize::from(self.tops[index % LAYER]) && !self.is_empty(column_of(index), y / EDGE)
    }

    /// The cells beside `index`, by [`INNER`].
    fn beside(index: usize) -> impl Iterator<Item = usize> {
        let (x, z) = (index % ROW, index / ROW % ROW);
        [
            (INNER.contains(&(x + 1)), index + 1),
            (x > 1, index.wrapping_sub(1)),
            (INNER.contains(&(z + 1)), index + ROW),
            (z > 1, index.wrapping_sub(ROW)),
            (index + LAYER < LAYER * HEIGHT, index + LAYER),
            (index >= LAYER, index.wrapping_sub(LAYER)),
        ]
        .into_iter()
        .filter_map(|(inside, index)| inside.then_some(index))
    }

    /// The cells beside the chunks without cells, on their faces, in chunks with cells.
    fn beside_empty(&self) -> impl Iterator<Item = usize> + '_ {
        let chunks = (0..9).flat_map(|at| (0..CHUNKS).map(move |k| (at, k)));
        let empty = chunks.filter(|&(at, k)| self.is_empty(at, k));
        empty.flat_map(move |(at, k)| {
            let corner = [at % 3, k, at / 3].map(|v| v * EDGE);
            // Each face's step out of the chunk, its cells a step past its near or far side.
            let faces = (0..3).flat_map(|axis| [(axis, false), (axis, true)]);
            let faces = faces.filter_map(move |(axis, far)| {
                let mut from = corner;
                from[axis] = if far {
                    from[axis] + EDGE
                } else {
                    from[axis].checked_sub(1)?
                };
                let limit = if axis == 1 { HEIGHT } else { REACH };
                // Between two without cells there is nothing to light.
                let [x, y, z] = from.map(|v| v / EDGE);
                let lights = from[axis] < limit && !self.is_empty(z * 3 + x, y);
                lights.then_some((axis, from))
            });
            faces.flat_map(|(axis, from)| {
                (0..EDGE * EDGE).filter_map(move |i| {
                    let mut at = from;
                    let across = [[1, 2], [0, 2], [0, 1]][axis];
                    at[across[0]] += i % EDGE;
                    at[across[1]] += i / EDGE;
                    let [x, y, z] = at;
                    let inside = INNER.contains(&x) && INNER.contains(&z);
                    inside.then_some(y * LAYER + z * ROW + x)
                })
            })
        })
    }
}

/// The light of the cells of a [`Field`] by its index, kept by its thread between two lightings,
/// dark.
struct Lights<T> {
    lights: Vec<T>,
    /// The cells to spread from, by their brightest colour.
    due: [Vec<u32>; 16],
    /// The cells that have light.
    lit: Vec<u32>,
}

impl<T: Copy + Default + PartialEq> Lights<T> {
    const fn dark() -> Self {
        Self {
            lights: Vec::new(),
            due: [const { Vec::new() }; 16],
            lit: Vec::new(),
        }
    }

    /// Gives the cell `index` the light `light`, to spread at `level`.
    fn set(&mut self, index: usize, light: T, level: usize) {
        if self.lights.is_empty() {
            self.lights.resize(LAYER * HEIGHT, T::default());
        }
        // A field's index is below 2^20.
        let at = index as u32;
        if std::mem::replace(&mut self.lights[index], light) == T::default() {
            self.lit.push(at);
        }
        self.due[level].push(at);
    }

    fn get(&self, index: usize) -> T {
        self.lights.get(index).copied().unwrap_or_default()
    }

    /// All dark again.
    fn clear(&mut self) {
        for at in self.lit.drain(..) {
            self.lights[at as usize] = T::default();
        }
        self.due.iter_mut().for_each(Vec::clear);
    }
}

thread_local! {
    static SKY: RefCell<Lights<u8>> = const { RefCell::new(Lights::dark()) };
    static LAMPS: RefCell<Lights<u16>> = const { RefCell::new(Lights::dark()) };
}

/// Lights `sky` below the heights the sky lights straight.
fn spread_sky(field: &Field<'_>, sky: &mut Lights<u8>) {
    let light = |sky: &mut Lights<u8>, index: usize, from: u8| {
        let held = sky.get(index);
        if from > held && field.is_covered(index) {
            let light = from.saturating_sub(field.opacity(index));
            if light > held {
                sky.set(index, light, usize::from(light));
            }
        }
    };
    for flat in INNER.flat_map(|z| INNER.map(move |x| z * ROW + x)) {
        let top = usize::from(field.tops[flat]);
        light(sky, (top - 1) * LAYER + flat, 15);
        for beside in Field::beside(flat).filter(|&beside| beside < LAYER) {
            for y in top..usize::from(field.tops[beside]) {
                light(sky, y * LAYER + beside, 15);
            }
        }
    }
    for beside in field.beside_empty() {
        light(sky, beside, 15);
    }
    for level in (2..=15u8).rev() {
        while let Some(index) = sky.due[usize::from(level)].pop() {
            let index = index as usize;
            if sky.get(index) == level {
                Field::beside(index).for_each(|beside| light(sky, beside, level));
            }
        }
    }
}

/// The brightest of `light`'s colours.
fn brightest(light: u16) -> usize {
    usize::from((light >> 8 & 0xF).max(light >> 4 & 0xF).max(light & 0xF))
}

/// Lights in `lamps` what the blocks that give off light reach.
fn spread_lamps(field: &Field<'_>, lamps: &mut Lights<u16>) {
    for (i, column) in field.columns.iter().enumerate() {
        for &(at, light) in column.iter().flat_map(|column| &column.lamps) {
            let at = at as usize;
            let (x, z) = (i % 3 * EDGE + at % EDGE, i / 3 * EDGE + at / EDGE % EDGE);
            let index = at / EDGE / EDGE * LAYER + z * ROW + x;
            lamps.set(index, light, brightest(light));
        }
    }
    for level in (2..=15usize).rev() {
        while let Some(index) = lamps.due[level].pop() {
            let index = index as usize;
            let light = lamps.get(index);
            for beside in Field::beside(index) {
                let held = lamps.get(beside);
                if light == held {
                    continue;
                }
                let shade = u16::from(field.opacity(beside));
                let mut now = 0;
                for shift in [0, 4, 8] {
                    let passed = (light >> shift & 0xF).saturating_sub(shade);
                    now |= passed.max(held >> shift & 0xF) << shift;
                }
                if now != held {
                    // A cell brighter than this level is told again at it: nothing is left out.
                    lamps.set(beside, now, brightest(now).min(level));
                }
            }
        }
    }
}

/// Gives the cells of `column`, the middle one of `around`, their light.
pub(crate) fn light(column: &mut KiwiColumn, around: &Around) {
    let field = Field::new(around);
    SKY.with_borrow_mut(|sky| {
        LAMPS.with_borrow_mut(|lamps| {
            spread_sky(&field, sky);
            spread_lamps(&field, lamps);
            for (k, chunk) in column.chunks.iter_mut().enumerate() {
                let Some(cells) = chunk.cells.as_mut() else {
                    continue;
                };
                for (i, slot) in cells.light.iter_mut().enumerate() {
                    let (x, z, y) = (i % EDGE, i / EDGE % EDGE, k * EDGE + i / EDGE / EDGE);
                    let flat = (EDGE + z) * ROW + EDGE + x;
                    let index = y * LAYER + flat;
                    let straight = y >= usize::from(field.tops[flat]);
                    let sky = if straight {
                        SKY_LIGHT
                    } else {
                        u16::from(sky.get(index))
                    };
                    *slot = sky | lamps.get(index) << 4;
                }
            }
            sky.clear();
            lamps.clear();
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::columns::{AIR_CELL, ShellTemplate, column_index};

    const STONE: Cell = Cell {
        kind: 3,
        data: 0,
        light: 0,
    };
    /// A roof over a room 8 high, a hole in it at x 3 and z 3 of the middle column.
    const ROOF: usize = 40;

    /// The column at `origin`: stone to 31, the room, its roof, open air. `more` holds other cells.
    fn column(origin: [i32; 2], more: &[([usize; 3], Cell)]) -> ColumnData {
        let cell = |x, y, z| {
            let other = more.iter().find(|(at, _)| *at == [x, y, z]);
            match other {
                Some((_, cell)) => *cell,
                None if y < 32 || y == ROOF => STONE,
                None => AIR_CELL,
            }
        };
        ColumnData::generated(origin, &ShellTemplate::blank(), None, cell).unwrap()
    }

    /// The light the middle of nine columns is sent with, a lamp in the one on its lower x side.
    fn lit() -> KiwiColumn {
        let hole = [([3, ROOF, 3], AIR_CELL)];
        let lamp = Cell {
            kind: 94,
            data: 0xA40,
            light: 0,
        };
        let around = std::array::from_fn(|i| {
            let origin = [(i as i32 % 3 - 1) * 16, (i as i32 / 3 - 1) * 16];
            let lamp = [([15, 33, 8], lamp)];
            let more = match i {
                3 => &lamp[..],
                4 => &hole,
                _ => &[],
            };
            Some(Arc::new(Shade::of(&column(origin, more))))
        });
        let mut middle = column([0, 0], &hole).to_kiwi(false, &[]);
        light(&mut middle, &around);
        middle
    }

    #[test]
    fn covered_rooms_take_light_from_holes_and_lamps() {
        let column = lit();
        let at = |x, y, z| column.cell(x, y, z).unwrap().light;
        // The open sky, and straight down the hole to the floor.
        assert_eq!(
            (at(8, ROOF + 1, 8), at(3, ROOF, 3), at(3, 32, 3)),
            (15, 15, 15)
        );
        // Beside it one less a step, the roof and the floor themselves dark.
        assert_eq!((at(4, 36, 3), at(6, 36, 5)), (14, 10));
        assert_eq!((at(4, ROOF, 3), at(4, 31, 3)), (0, 0));
        assert_eq!(at(15, 32, 15) & 0xF, 0, "too far from the hole");
        // The lamp of the next column, each colour by itself: red 10, green 4, one less a step.
        assert_eq!(at(0, 33, 8) >> 4, 0x930);
        assert_eq!(at(4, 33, 8) >> 4, 0x500);
        assert_eq!(at(9, 33, 8) >> 4, 0);
    }

    #[test]
    fn edits_beside_a_column_count() {
        let index = |[x, y, z]: [usize; 3]| column_index(x, y, z).unwrap();
        let lamp = Cell {
            kind: 94,
            data: 0x00F,
            light: 0,
        };
        let edits = [
            (index([3, ROOF, 3]), AIR_CELL),
            (index([5, 100, 5]), lamp),
            (index([6, ROOF, 6]), STONE),
        ];
        let edited = Shade::of(&column([0, 0], &[])).with(&edits);
        let more = [([3, ROOF, 3], AIR_CELL), ([5, 100, 5], lamp)];
        let made = Shade::of(&column([0, 0], &more));
        assert_eq!(edited.tops, made.tops);
        assert_eq!((edited.empty, &edited.lamps), (made.empty, &made.lamps));
        for y in 0..HEIGHT {
            assert_eq!(edited.at(5, y, 5), made.at(5, y, 5), "{y}");
        }
    }
}
