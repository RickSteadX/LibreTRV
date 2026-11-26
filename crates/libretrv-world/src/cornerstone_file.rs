//! Cornerstone files, `trv-cornerstone/1`: a build in a lot's own frame ([`LOT_DIMS`]: facing
//! 0, the floor at y [`BAND_BELOW`]) and the objects standing in it, as `trvcap cornerstone` cuts
//! it from a claim of a capture, for trvd to import into a slot.
//!
//! JSON lines, like the other content files; readers ignore keys they do not know.
//!
//! | `type` | Keys | Meaning |
//! |---|---|---|
//! | `meta` | `format` ([`FORMAT`]), `lot` {`dims`, `floor`}, `counts` {`cells`, `fixtures`}, and where the file came from ([`CornerstoneFile::about`]) | first line |
//! | `cell` | `cell` [x, y, z], `kind`, `data` (the map cell's kind and data word; kind 0 is air) | one cell, by `cell` |
//! | `fixture` | `path`, `cell`, `turn`, `item` (absent when unknown) | one object, a [`Fixture`] |
//! | `end` | `cells`, `fixtures` | last line; a file without it is incomplete |
//!
//! [`CornerstoneFile::build`] makes a file a slot's content in the install's terms, which trvd
//! saves as a revision of the slot (`trvctl cornerstone import`); a slot never saved could
//! start from one the same way.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};

use libretrv_content::tables::PlacementMaterial;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::block::Block;
use crate::block_kinds::variant;
use crate::content::WorldContent;
pub use crate::cornerstone::Fixture;
use crate::cornerstone::{BAND_BELOW, LOT_DIMS};
use crate::geom::linear_index;

/// The format name in the `meta` record.
pub const FORMAT: &str = "trv-cornerstone/1";

/// One cell of a build: where it lies in the lot's frame and the map cell it holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LotCell {
    /// Its cell in the lot's frame.
    pub cell: [u32; 3],
    /// The map cell's kind; 0 is air.
    pub kind: u16,
    /// The map cell's data word.
    pub data: u32,
}

/// A cornerstone file as read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CornerstoneFile {
    /// The `meta` record's other keys, kept as they are: where the file came from.
    pub about: Map<String, Value>,
    /// The cells, each cell once.
    pub cells: Vec<LotCell>,
    /// The objects standing in the lot.
    pub fixtures: Vec<Fixture>,
}

/// Why a cornerstone file does not read: the line (from 1) and what is wrong with it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("line {0}: {1}")]
pub struct FileError(pub usize, pub &'static str);

/// A file's build as a slot keeps it ([`CornerstoneFile::build`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LotBuild {
    /// The cells' blocks, by index in [`LOT_DIMS`]; a fixture's cell is air.
    pub voxels: BTreeMap<u32, Block>,
    /// The objects standing in the lot, each with its prefab as the install spells it and the
    /// item it is placed from.
    pub fixtures: Vec<Fixture>,
    /// How many cells took a block of another kind than theirs, one with no blocks of its own.
    pub stand_ins: usize,
    /// The largest [`crate::colour_distance`] from a cell's colour to its block's; 0 when every
    /// cell kept its colour.
    pub farthest_colour: f64,
    /// How many fixtures took their item from the install, the file naming none.
    pub items_found: usize,
}

/// Why a file's build does not fit the install ([`CornerstoneFile::build`]).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BuildError {
    /// No block stands for the cell at this lot cell, of this kind.
    #[error("no block stands for the cell at {0:?}, of kind {1}")]
    NoBlock([u32; 3], u16),
    /// No item places this fixture's prefab.
    #[error("no item places the object {0}")]
    UnknownObject(String),
    /// The fixture's item places another object, or none.
    #[error("the item {item} does not place the object {path}")]
    WrongItem {
        /// The fixture's prefab.
        path: String,
        /// Its item.
        item: String,
    },
}

/// The lot a file is in: [`LOT_DIMS`], the floor at [`BAND_BELOW`].
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Lot {
    dims: [u32; 3],
    floor: i32,
}

const LOT: Lot = Lot {
    dims: LOT_DIMS,
    floor: BAND_BELOW,
};

/// One line of a file.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Record {
    Meta {
        format: String,
        lot: Lot,
        #[serde(flatten)]
        about: Map<String, Value>,
    },
    Cell(LotCell),
    Fixture(Fixture),
    End {
        cells: usize,
        fixtures: usize,
    },
}

impl CornerstoneFile {
    /// Reads `text`. Refuses a file of another format or lot, a cell outside the lot's frame or
    /// given twice, a fixture that is no valid object in the lot or on a cell another fixture
    /// holds, and a file without its `end`.
    pub fn read(text: &str) -> Result<Self, FileError> {
        let mut file = Self::default();
        let (mut cells, mut fixture_cells) = (BTreeSet::new(), BTreeSet::new());
        let mut ended = false;
        let mut lines = 0;
        for (index, line) in text.lines().enumerate() {
            lines = index + 1;
            let fail = |reason| Err(FileError(lines, reason));
            let Ok(record) = serde_json::from_str::<Record>(line) else {
                return fail("not a record of a cornerstone file");
            };
            match (index, record) {
                _ if ended => return fail("a record after the end"),
                (0, Record::Meta { format, lot, about })
                    if libretrv_content::current_format(&format) == FORMAT && lot == LOT =>
                {
                    file.about = about;
                    file.about.remove("counts");
                }
                (0, _) => return fail("not the meta record of a file of this format and lot"),
                (_, Record::Cell(cell)) if inside(cell.cell) && cells.insert(cell.cell) => {
                    file.cells.push(cell);
                }
                (_, Record::Fixture(fixture))
                    if fixture.fits() && fixture_cells.insert(fixture.cell) =>
                {
                    file.fixtures.push(fixture);
                }
                (_, Record::End { cells, fixtures })
                    if (cells, fixtures) == (file.cells.len(), file.fixtures.len()) =>
                {
                    ended = true;
                }
                _ => return fail("a record out of place, outside the lot, twice or miscounted"),
            }
        }
        let incomplete = FileError(lines, "no end record: the file is incomplete");
        ended.then_some(file).ok_or(incomplete)
    }

    /// Its build in `content`'s terms. A cell of kind 0 is air, any other the block
    /// [`crate::BlockCatalog::nearest`] picks for its material, read as `crate::drops` reads a
    /// cell's: its kind, wire bits 24 to 26 as the flags and its variant as the value. A fixture
    /// keeps the item it names, which must place its object, else takes the one that does
    /// ([`crate::ObjectCatalog::placing`]), and its cell is air, as a fixture placed in a lot
    /// leaves it. Reports the stand-ins and how far the colours moved.
    pub fn build(&self, content: &WorldContent) -> Result<LotBuild, BuildError> {
        let mut build = LotBuild::default();
        for cell in &self.cells {
            let block = if cell.kind == 0 {
                Block::Air
            } else {
                let material = PlacementMaterial {
                    block_type: i64::from(cell.kind),
                    flags: i64::from(cell.data >> 24 & 0x7),
                    value: i64::from(variant(cell.data)),
                };
                let nearest = content.blocks.nearest(material);
                let nearest = nearest.ok_or(BuildError::NoBlock(cell.cell, cell.kind))?;
                build.stand_ins += usize::from(!nearest.same_type);
                build.farthest_colour = build.farthest_colour.max(nearest.distance);
                Block::Palette(nearest.id)
            };
            build
                .voxels
                .insert(linear_index(cell.cell, LOT_DIMS), block);
        }
        for fixture in &self.fixtures {
            let placed = match &fixture.item {
                Some(item) => content
                    .objects
                    .item(item)
                    .filter(|placed| placed.spawn.eq_ignore_ascii_case(&fixture.path)),
                None => content.objects.placing(&fixture.path),
            };
            let placed = placed.ok_or_else(|| match &fixture.item {
                Some(item) => BuildError::WrongItem {
                    path: fixture.path.clone(),
                    item: item.clone(),
                },
                None => BuildError::UnknownObject(fixture.path.clone()),
            })?;
            build.items_found += usize::from(fixture.item.is_none());
            build.fixtures.push(Fixture {
                path: placed.spawn.clone(),
                cell: fixture.cell,
                turn: fixture.turn,
                item: Some(placed.item.clone()),
            });
            let index = linear_index(fixture.cell, LOT_DIMS);
            build.voxels.insert(index, Block::Air);
        }
        Ok(build)
    }

    /// Writes it, its cells by `cell`.
    pub fn write(&self, out: &mut impl Write) -> io::Result<()> {
        let mut about = self.about.clone();
        let (cells, fixtures) = (self.cells.len(), self.fixtures.len());
        let counts = json!({"cells": cells, "fixtures": fixtures});
        about.insert("counts".into(), counts);
        let (format, lot) = (FORMAT.to_owned(), LOT);
        line(out, &Record::Meta { format, lot, about })?;
        let mut sorted = self.cells.clone();
        sorted.sort_unstable();
        for &cell in &sorted {
            line(out, &Record::Cell(cell))?;
        }
        for fixture in &self.fixtures {
            line(out, &Record::Fixture(fixture.clone()))?;
        }
        line(out, &Record::End { cells, fixtures })
    }
}

/// Whether `cell` lies in the lot's frame.
fn inside(cell: [u32; 3]) -> bool {
    (0..3).all(|axis| cell[axis] < LOT_DIMS[axis])
}

fn line(out: &mut impl Write, record: &Record) -> io::Result<()> {
    serde_json::to_writer(&mut *out, record).map_err(io::Error::other)?;
    out.write_all(b"\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_written_file_reads_back_and_a_broken_one_is_refused() {
        let cell = |cell, kind, data| LotCell { cell, kind, data };
        let path = "placeable/crafting/forge_basic_interactive".to_owned();
        let file = CornerstoneFile {
            about: Map::from_iter([("tool".to_owned(), json!("test"))]),
            cells: vec![cell([4, 60, 12], 21, 0x0012_3456), cell([0, 70, 0], 0, 0)],
            fixtures: vec![Fixture {
                path,
                cell: [0, 70, 0],
                turn: 3,
                item: None,
            }],
        };
        let mut written = Vec::new();
        file.write(&mut written).unwrap();
        let written = String::from_utf8(written).unwrap();
        let mut sorted = file;
        sorted.cells.reverse();
        assert_eq!(CornerstoneFile::read(&written), Ok(sorted));

        // Lines: meta, the cells at (0, 70, 0) and (4, 60, 12), the fixture, the end.
        let line_of = |broken: String| CornerstoneFile::read(&broken).unwrap_err().0;
        let edit = |from: &str, to: &str| written.replacen(from, to, 1);
        assert_eq!(line_of(edit(FORMAT, "trv-cornerstone/2")), 1);
        assert_eq!(line_of(edit("[16,200,16]", "[16,40,16]")), 1);
        assert_eq!(line_of(edit("[4,60,12]", "[0,200,0]")), 3, "above the band");
        assert_eq!(line_of(edit("[4,60,12]", "[0,70,0]")), 3, "twice");
        assert_eq!(line_of(edit(r#""turn":3"#, r#""turn":4"#)), 4);
        let lines: Vec<&str> = written.lines().collect();
        let twice = format!("{}\n{}", lines[3], lines[3]);
        assert_eq!(line_of(edit(lines[3], &twice)), 5, "a fixture twice");
        assert_eq!(line_of(lines[..4].join("\n")), 4, "no end");
        assert_eq!(line_of(format!("{written}{}", lines[1])), 6);
    }
}
