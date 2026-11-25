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
//! | 3 | 3 | the world types it never acts in (FACT `FUN_140623930`, the 0x1F4 as it enters a world): 11 and 17 for the harvester, 0, 1, 10, 12, 13, 14, 20, 100 and 17 for the bulldozer's, the steampunk bull's and the rocket drill's destroyers (OBSERVED the install), so those break blocks only in club worlds (11) and vault clubs' (15) |
//! | 3 | 5 | the world types it acts in, any when empty (FACT, the same; empty in every `Destroyer` of the install, OBSERVED) |
//!
//! `All`'s second f0 lists its clauses, each the sections of a class object whose fields follow
//! its class name and parameters: `Hardness` (f0 to f1) and `Flags` (f0 the flags a cell must
//! hold, always empty; f1 those it must not). A converter with any other clause or mode, such as
//! the withered garden's `Metadata` or a `Transformer`, is not read, so it does not run. A shaped
//! hit's block part (in its s1 or s2, [`BlockPart`]) is the same target, its selector numbered 2
//! (FACT: the same selector holder, vtable `0x14110b0e8`, in `FUN_1408de400` and `FUN_140622a20`).
//!
//! In its `TransformerPrefab` mode ([`BlockTransformer`]; FACT, exe 103-457 `FUN_140623930`,
//! `FUN_1406237b0`, `FUN_1406279d0`) it acts at its start and each action f2 while held, in a world
//! type its f5 lets in (any when empty) and f3 does not refuse, on the cells its Shape's `KShape`
//! meets about its holder plus its offset, air too with the Shape's f2: f0's block, flags f1 set and
//! f2 cleared, for f3 seconds or, negative, for good. The Shape's fields follow its class name and
//! parameters or the selector; the action is in section 2 or 3 (FACT, the install). Read with the
//! `Supported` filter alone (the Spike Walker's four, FACT) or an `All`, which takes a cell every
//! clause takes, of `Supported`, one `BlockType` (f0 the kinds it lets in, any when empty or left
//! out, f1 those it refuses; FACT `FUN_140623ee0`, `FUN_140624200`; the Hydrakken's acid) and one
//! `Flags` as the `Destroyer`'s (Fireborn's ice, without `Supported`),
//! each class name in any case (28 other transformers write `blocktype` or `Blocktype`, FACT the
//! install; INFERRED that the exe's factory ignores case). Not one that lets in kind 179, which the
//! exe judges by an inner kind troved does not keep, nor with what the engine does not run: a cap
//! (the Shape's f3), f4, f5 false, f6 true.

use super::catalog::{float, text};
use super::effects::{whole, wholes};
use super::melee::{MeleeShape, shape};
use crate::binfab::{Document, Object, Value};

/// The block converter's component (FACT, the install).
pub const BLOCK_CONVERTER: u64 = 0x1F4;

/// A block converter in its `Destroyer` mode (module docs).
#[derive(Debug, Clone, PartialEq)]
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
    /// The action's f3: the world types it never acts in.
    pub refused: Vec<i64>,
    /// The action's f5: the world types it acts in, any when empty.
    pub allowed: Vec<i64>,
}

/// A `Shape` target's block part (module docs): a `Destroyer`'s, or a shaped hit's
/// ([`super::ShapedHit::blocks`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockPart {
    /// The block hardness it takes, lowest and highest, both included.
    pub hardness: [u32; 2],
    /// The flags a cell it takes must not hold.
    pub refused_flags: u32,
    /// Its shape.
    pub shape: MeleeShape,
    /// The shape's offset from its holder's feet, turned with it.
    pub offset: [f32; 3],
}

/// A block converter in its `TransformerPrefab` mode (module docs).
#[derive(Debug, Clone, PartialEq)]
pub struct BlockTransformer {
    /// The Shape's `KShape`.
    pub shape: MeleeShape,
    /// The Shape's offset from its holder, turned with it.
    pub offset: [f32; 3],
    /// The Shape's f2: air cells are taken too.
    pub air: bool,
    /// Its `BlockType`'s f0 and f1: the kinds a cell it takes holds, any when empty, and not.
    pub kinds: [Vec<u16>; 2],
    /// Its filter holds `Supported`: it takes only a replaceable cell over a solid one.
    pub supported: bool,
    /// Its `Flags`' f1: the flags a cell it takes must not hold, its stored bits 0 to 2.
    pub refused_flags: u32,
    /// f0: the placeable whose block it puts in a cell.
    pub block: String,
    /// f1 and f2: the flags it sets and clears in a cell, its stored bits 0 to 2 (wire 29 to 31).
    pub flags: [u32; 2],
    /// f3: the seconds before a cell goes back; `None`, negative, for good.
    pub lasts: Option<f32>,
    /// The action's f2: how often it acts again while held, in seconds.
    pub period: f32,
    /// The action's f3: the world types it refuses.
    pub refused: Vec<i64>,
    /// The action's f5: the world types it acts in, any when empty.
    pub allowed: Vec<i64>,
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
    let part = block_part(target)?;
    let period = float(action, 2)?;
    (period > 0.0 && !matches!(part.shape, MeleeShape::Wedge { .. })).then_some(BlockConverter {
        hardness: part.hardness,
        refused_flags: part.refused_flags,
        shape: part.shape,
        offset: part.offset,
        period,
        refused: wholes(action, 3),
        allowed: wholes(action, 5),
    })
}

/// The block part of the `Shape` target `target`, whose first field is its selector (module
/// docs); `None` for another clause.
pub(super) fn block_part(target: &Object<'_>) -> Option<BlockPart> {
    let mut fields = target.fields.iter();
    let selector = fields.next()?.value.as_object()?;
    let kshape = fields.find(|field| field.number == 0)?.value.as_object()?;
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
            "Flags" => refused_flags |= refused(low, high)?,
            _ => return None,
        }
    }
    let [x, y, z] = target.items(1)? else {
        return None;
    };
    Some(BlockPart {
        hardness: hardness?,
        refused_flags,
        shape: shape(kshape)?,
        offset: [x.as_f32()?, y.as_f32()?, z.as_f32()?],
    })
}

/// A shaped hit's block part ([`super::ShapedHit::blocks`]): its field 2 of class `Shape` and
/// the fields after it, in s1 or s2 of `sections`, where the binfab puts a class object's later
/// fields after its finder's (FACT, the install), up to the first that is not one of its own 0 to
/// 3 or repeats one; `None` with the `Shape`'s f2 or f3 set.
pub(super) fn shaped_part(sections: [&Object<'_>; 2]) -> Option<BlockPart> {
    let target = sections.iter().find_map(|section| {
        let fields = &section.fields;
        let at = fields.iter().position(|field| {
            let class = field.value.as_object().map(|object| text(object, 0));
            field.number == 2 && class.as_deref() == Some("Shape")
        })?;
        let mut seen = [false; 4];
        let own = fields[at + 1..].iter().take_while(|field| {
            let fresh = usize::try_from(field.number)
                .ok()
                .filter(|&n| n < 4 && !seen[n]);
            fresh.inspect(|&n| seen[n] = true).is_some()
        });
        Some(Object {
            fields: fields[at..=at + own.count()].to_vec(),
        })
    })?;
    let own = |number| {
        target
            .fields
            .iter()
            .skip(1)
            .find(|field| field.number == number)
    };
    let set = |number| own(number).is_some_and(|field| field.value.as_zigzag() != Some(0));
    block_part(&target).filter(|_| !set(2) && !set(3))
}

/// The flags a `Flags` clause of fields `low` and `high` refuses (module docs); `None` for one
/// that asks for a flag.
fn refused(low: &Value<'_>, high: &Value<'_>) -> Option<u32> {
    if !low.as_items()?.is_empty() {
        return None;
    }
    (high.as_items()?.iter()).try_fold(0, |all, flag| {
        Some(all | u32::try_from(flag.as_zigzag()?).ok()?)
    })
}

/// What a transformer's `filter` takes (module docs): the kinds it lets in and refuses, whether it
/// holds `Supported`, and the flags it refuses; `None` for a filter not read.
fn filter_of(filter: &Object<'_>) -> Option<([Vec<u16>; 2], bool, u32)> {
    let class = |object: &Object<'_>| text(object, 0).to_ascii_lowercase();
    let clauses = match class(filter).as_str() {
        "supported" => vec![filter],
        "all" => (after_class(filter, 0)?.as_items()?.iter())
            .map(|clause| clause.as_sections()?.first())
            .collect::<Option<Vec<_>>>()?,
        _ => return None,
    };
    let mut kinds = [Vec::new(), Vec::new()];
    let (mut supported, mut typed, mut flags) = (false, false, None);
    for clause in clauses {
        match class(clause).as_str() {
            "supported" => supported = true,
            "blocktype" if !typed => {
                typed = true;
                for (into, number) in kinds.iter_mut().zip([0, 1]) {
                    let listed = after_class(clause, number).and_then(Value::as_items);
                    for kind in listed.unwrap_or_default() {
                        into.push(u16::try_from(kind.as_zigzag()?).ok()?);
                    }
                }
            }
            "flags" if flags.is_none() => {
                flags = Some(refused(after_class(clause, 0)?, after_class(clause, 1)?)?);
            }
            _ => return None,
        }
    }
    (!kinds[0].contains(&179)).then_some((kinds, supported, flags.unwrap_or(0)))
}

/// The transformer a prefab's 0x1F4 sections hold (module docs); `None` for another mode or
/// filter, or a field the engine does not run.
pub(super) fn transformer(doc: &Document<'_>) -> Option<BlockTransformer> {
    let target = doc.sections.get(1)?;
    let selector = target.get(0)?.as_object()?;
    let filter = selector.get(1)?.as_object()?.get(0)?.as_object()?;
    let (kinds, supported, refused_flags) = filter_of(filter)?;
    if text(selector, 0) != "Shape" {
        return None;
    }
    let own = |number| {
        let after = target
            .fields
            .iter()
            .skip(1)
            .find(|field| field.number == number);
        after_class(selector, number).or(after.map(|field| &field.value))
    };
    let whole_of = |value: Option<&Value<'_>>| value?.as_zigzag();
    let [x, y, z] = own(1)?.as_items()? else {
        return None;
    };
    let section = doc.sections.iter().skip(2).find(|s| s.get(1).is_some())?;
    let action = section.get(1)?.as_object()?;
    let params = action.get(1)?.as_object()?;
    let runs = whole_of(own(3))? == 0
        && whole(params, 4)? == 0
        && whole(params, 5)? != 0
        && whole(params, 6)? == 0;
    if text(action, 0) != "TransformerPrefab" || !runs {
        return None;
    }
    let flag = |number| u32::try_from(whole(params, number)?).ok();
    let lasts = float(params, 3)?;
    Some(BlockTransformer {
        shape: shape(own(0)?.as_object()?)?,
        offset: [x.as_f32()?, y.as_f32()?, z.as_f32()?],
        air: whole_of(own(2))? != 0,
        kinds,
        supported,
        refused_flags,
        block: text(params, 0),
        flags: [flag(1)?, flag(2)?],
        lasts: (lasts >= 0.0).then_some(lasts),
        period: float(section, 2)?,
        refused: wholes(section, 3),
        allowed: wholes(section, 5),
    })
}
