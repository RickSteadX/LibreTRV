//! A creature's parts that come off as its health falls (0x1B2, Shadow Titans step PG2): its f0, a
//! list of `PartEntry` {f0 the attach point, f1 the model once lost, f2 the share, f3 a sound}
//! (FACT class `0x14021dfa0`), each read with the piece its rig 0x50 hangs there, the
//! `PartAttachment` of 0x50 f1 whose f1 is that attach point (FACT `FUN_14077daa0`, which returns
//! its f0, the model). Every mob's entries have an empty f1, so a birth has every part on, and
//! their pieces an empty f2, so a loss erases the piece (FACT, the install; `FUN_14077dd40` keeps
//! a piece that has an f2, its model emptied).

use crate::binfab::{Object, Value};

use super::catalog::{float, objects, text};

/// The part loss component.
pub(super) const PARTS_COMPONENT: u64 = 0x1B2;

/// One entry of a creature's 0x1B2 f0 (module docs).
#[derive(Debug, Clone, PartialEq)]
pub struct PartEntry {
    /// f0: the attach point its piece hangs on, a bone of the skeleton.
    pub attach: String,
    /// f2: below this share of its most health it comes off.
    pub share: f32,
    /// f3: the sound its client plays as it comes off.
    pub sound: String,
    /// The rig's piece at its attach point; `None` where the rig holds none.
    pub piece: Option<RigPiece>,
}

/// A piece of a creature's rig, an entry of 0x50 f1.
#[derive(Debug, Clone, PartialEq)]
pub struct RigPiece {
    /// Its key in the map.
    pub key: u64,
    /// f0: its model.
    pub model: String,
}

/// The entries of `parts`, a 0x1B2's first section, with their pieces in `rig`, a 0x50's; and how
/// many pieces the rig holds.
pub(super) fn read(
    parts: Option<&Object<'_>>,
    rig: Option<&Object<'_>>,
) -> (Vec<PartEntry>, usize) {
    let pieces: Vec<(u64, &Object<'_>)> = match rig.and_then(|rig| rig.get(1)) {
        Some(Value::Map { entries, .. }) => entries
            .iter()
            .filter_map(|(key, piece)| Some((*key, piece.as_sections()?.first()?)))
            .collect(),
        _ => Vec::new(),
    };
    let entry = |entry: &Object<'_>| {
        let attach = text(entry, 0);
        let on = |(_, piece): &&(u64, &Object<'_>)| text(piece, 1).eq_ignore_ascii_case(&attach);
        let piece = pieces.iter().find(on).map(|(key, piece)| RigPiece {
            key: *key,
            model: text(piece, 0),
        });
        PartEntry {
            share: float(entry, 2).unwrap_or(0.0),
            sound: text(entry, 3),
            piece,
            attach,
        }
    };
    let entries = parts.map(|parts| objects(parts, 0).map(entry).collect());
    (entries.unwrap_or_default(), pieces.len())
}
