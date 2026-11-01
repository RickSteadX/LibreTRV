//! The block converter 0x1F4 in its `Destroyer` mode: what a conveyance's 0xA0 f3 effect (the
//! harvester on 1,275 conveyances, the bulldozer's and the drill's destroyers) wears away around
//! its rider (OBSERVED the install; FACT: the exe has no `Destroyer` class and these prefabs are
//! tagged `UseServerPrefab`, so the client predicts nothing of them).
//!
//! | Section | Field | What |
//! |---:|---|---|
//! | 1 | 0 | the target, class `Shape`, whose object holds the filter, class `All` |
//! | 1 | 0 again | its `KShape` ([`super::melee`]; a box's f3 is its whole size, as the trampled plants fit, docs/research/strikes.md section 9) |
//! | 1 | 1 | its offset from the rider's feet |
//! | 3 | 1, 2 | the action, class `Destroyer` (its two numbers UNKNOWN, not read), and its period |
//! | 3 | 3 | world types, INFERRED those it refuses: 11 and 17 (harvester), or 0, 1, 10, 12, 13, 14, 20, 100 and 17 (docs/research/strikes.md section 9); not read |
//!
//! `All`'s second f0 lists its clauses, each the sections of a class object whose fields follow
//! its class name and parameters: `Hardness` (f0 to f1) and `Flags` (f0 the flags a cell must
//! hold, always empty; f1 those it must not). A converter with any other clause or mode, such as
//! the withered garden's `Metadata` or a `Transformer`, is not read, so it does not run.

use super::catalog::{float, text};
use super::melee::{MeleeShape, shape};
use crate::binfab::{Document, Object, Value};

/// The block converter's component (FACT, the install).
pub const BLOCK_CONVERTER: u64 = 0x1F4;

/// A block converter in its `Destroyer` mode (module docs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockConverter {
    /// The block hardness it takes, lowest and highest, both included.
    pub hardness: [u32; 2],
    /// The flags a cell it takes must not hold.
    pub refused_flags: u32,
    /// Its shape.
    pub shape: MeleeShape,
    /// The shape's offset from the rider's feet.
    pub offset: [f32; 3],
    /// How often it acts, in seconds.
    pub period: f32,
}

/// The value of field `number` of `object` after its class name and parameters (module docs).
fn after_class<'a, 'b>(object: &'a Object<'b>, number: u64) -> Option<&'a Value<'b>> {
    let mut fields = object.fields.iter().skip(2);
    fields
        .find(|field| field.number == number)
        .map(|field| &field.value)
}

/// The converter a prefab's 0x1F4 sections hold; `None` for another mode, clause or shape, or a
/// period that is no length of time.
pub(super) fn read(doc: &Document<'_>) -> Option<BlockConverter> {
    let (target, action) = (doc.sections.get(1)?, doc.sections.get(3)?);
    if text(action.get(1)?.as_object()?, 0) != "Destroyer" {
        return None;
    }
    let mut zeros = target.fields.iter().filter(|field| field.number == 0);
    let selector = zeros.next()?.value.as_object()?;
    let box_or_capsule = shape(zeros.next()?.value.as_object()?)?;
    let all = selector.get(1)?.as_object()?.get(0)?.as_object()?;
    if text(selector, 0) != "Shape" || text(all, 0) != "All" {
        return None;
    }
    let (mut hardness, mut refused_flags) = (None, 0);
    for clause in after_class(all, 0)?.as_items()? {
        let clause = clause.as_sections()?.first()?;
        let (low, high) = (after_class(clause, 0)?, after_class(clause, 1)?);
        match text(clause, 0).as_str() {
            "Hardness" => {
                let bound = |value: &Value<'_>| u32::try_from(value.as_zigzag()?).ok();
                hardness = Some([bound(low)?, bound(high)?]);
            }
            "Flags" if low.as_items()?.is_empty() => {
                for flag in high.as_items()? {
                    refused_flags |= u32::try_from(flag.as_zigzag()?).ok()?;
                }
            }
            _ => return None,
        }
    }
    let [x, y, z] = target.items(1)? else {
        return None;
    };
    let period = float(action, 2)?;
    (period > 0.0 && !matches!(box_or_capsule, MeleeShape::Wedge { .. })).then_some(
        BlockConverter {
            hardness: hardness?,
            refused_flags,
            shape: box_or_capsule,
            offset: [x.as_f32()?, y.as_f32()?, z.as_f32()?],
            period,
        },
    )
}
