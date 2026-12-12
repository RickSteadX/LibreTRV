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
//! the withered garden's `Metadata`, is not read, so it does not run. A shaped
//! hit's block part (in its s1 or s2, [`BlockPart`]) is the same target, its selector numbered 2
//! (FACT: the same selector holder, vtable `0x14110b0e8`, in `FUN_1408de400` and `FUN_140622a20`).
//!
//! In its `TransformerPrefab` mode ([`BlockTransformer`]; FACT, exe 103-457 `FUN_140623930`,
//! `FUN_1406237b0`, `FUN_1406279d0`) it acts at its start and each action f2 while held, in a world
//! type its f5 lets in (any when empty) and f3 does not refuse, on the cells its Shape's `KShape`
//! meets about its holder plus its offset, air too with the Shape's f2: f0's block, flags f1 set and
//! f2 cleared, for f3 seconds or, negative, for good. The Shape's fields follow its class name and
//! parameters or the selector; the action is in section 2 or 3 (FACT, the install). Read, in any
//! of the modes below too, with a bare filter, `Supported` (the Spike Walker's four, FACT),
//! `BlockType` (the chosen block's mounts) or `Flags`, or with an `All`, which takes a cell every
//! clause takes, of `Supported`, one `BlockType` (f0 the kinds it lets in, any when empty or left
//! out, f1 those it refuses; FACT `FUN_140623ee0`, `FUN_140624200`; the Hydrakken's acid) and one
//! `Flags` as the `Destroyer`'s (Fireborn's ice, without `Supported`),
//! each class name in any case (28 other transformers write `blocktype` or `Blocktype`, FACT the
//! install; INFERRED that the exe's factory ignores case). Not one that lets in kind 179, which the
//! exe judges by an inner kind trvd does not keep, nor with what the engine does not run: f4, f5
//! false, f6 true. The Shape's f3, above 0, caps an act at its first cells in (y, x, z) order
//! (OBSERVED the caves' pathpainter and critter milk, gap-2-8; [`BlockTransformer::cap`]).
//!
//! Its `Transformer` mode ([`PutBlock::Kind`]; FACT 457 `FUN_140627750`, its fields 0x30 apart from
//! +0x68) is the same act with a block kind in f0 (`DAT_1413cff30`'s type of it): the cell gets
//! that kind, value 0, flags f1 set and f2 cleared, and keeps its quarter turn (bits 3 and 4 of the
//! exe's word); f4 set spares the cells its holder's box meets (`FUN_1408b94c0`). The ice and
//! shadow mounts' ground, the ice raptor's water and the Ice Comet affix's frost (OBSERVED the
//! install). A let-in kind 179 is dropped from its list (ours, as above), the transformer kept
//! while the list keeps another kind.
//!
//! Its `transformerprefabequipped` mode ([`PutBlock::Chosen`]; FACT 457 `FUN_140627e50`) puts the
//! block of the item in its holder's equipment slot of type f0 (9, the block chosen in build mode;
//! read with 9 alone), when that block's kind is one f5's `BlockType` lets in, through the block
//! placement tool, so from the build bag; f4 spares its holder. The Bovine Buildmaster's and the
//! Seed Sower's, which take its cells from a `groundpath` selector ([`Cells::GroundPath`]; FACT
//! `FUN_140628870`): its filter a bare `BlockType`, the section's f0 the levels it looks down and
//! f1 the row's width, the row 1.5 blocks behind its holder along its velocity, across it, nothing
//! while it stands. Their period and world types come in the section after the action's (OBSERVED
//! the install).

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

/// The cells a transformer looks at (module docs).
#[derive(Debug, Clone, PartialEq)]
pub enum Cells {
    /// A `Shape`: the cells its `KShape` meets about its holder plus its offset, turned with it,
    /// air too with its f2.
    Shape {
        shape: MeleeShape,
        offset: [f32; 3],
        air: bool,
    },
    /// A `groundpath`: the open cells on a row of `width` ground cells of the kinds `ground` lets
    /// in across its holder's way, 1.5 blocks behind it, the ground looked for down to `depth`
    /// cells under its feet.
    GroundPath {
        depth: u32,
        width: u32,
        ground: Vec<u16>,
    },
}

/// A block converter in its `TransformerPrefab` mode (module docs).
#[derive(Debug, Clone, PartialEq)]
pub struct BlockTransformer {
    /// The cells it looks at.
    pub cells: Cells,
    /// Its `BlockType`'s f0 and f1: the kinds a cell it takes holds, any when empty, and not.
    pub kinds: [Vec<u16>; 2],
    /// Its filter holds `Supported`: it takes only a replaceable cell over a solid one.
    pub supported: bool,
    /// Its `Flags`' f1: the flags a cell it takes must not hold, its stored bits 0 to 2.
    pub refused_flags: u32,
    /// f0: what it puts in a cell.
    pub put: PutBlock,
    /// `Transformer`'s f4: it spares the cells its holder's box meets.
    pub spare_holder: bool,
    /// f1 and f2: the flags it sets and clears in a cell, its stored bits 0 to 2 (wire 29 to 31).
    pub flags: [u32; 2],
    /// f3: the seconds before a cell goes back; `None`, negative, for good.
    pub lasts: Option<f32>,
    /// The Shape's f3: the most cells one act puts, its first in (y, x, z) order; `None` for no
    /// cap (0, or a `groundpath`).
    pub cap: Option<u32>,
    /// The action's f2: how often it acts again while held, in seconds.
    pub period: f32,
    /// The action's f3: the world types it refuses.
    pub refused: Vec<i64>,
    /// The action's f5: the world types it acts in, any when empty.
    pub allowed: Vec<i64>,
}

/// What a transformer puts in a cell (module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PutBlock {
    /// `TransformerPrefab`'s f0: the placeable whose block it puts, turned to its holder's facing.
    Placeable(String),
    /// `Transformer`'s f0: a block kind, of value 0, the cell keeping its quarter turn.
    Kind(u16),
    /// `transformerprefabequipped`: the block its holder chose in build mode (f0, slot type 9),
    /// of one of `kinds` (its f5's `BlockType`), from its build bag.
    Chosen { kinds: Vec<u16> },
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
        "supported" | "blocktype" | "flags" => vec![filter],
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
    Some((kinds, supported, flags.unwrap_or(0)))
}

/// The transformer a prefab's 0x1F4 sections hold (module docs); `None` for another mode or
/// filter, or a field the engine does not run.
pub(super) fn transformer(doc: &Document<'_>) -> Option<BlockTransformer> {
    let target = doc.sections.get(1)?;
    let selector = target.get(0)?.as_object()?;
    let filter = selector.get(1)?.as_object()?.get(0)?.as_object()?;
    let (mut kinds, supported, refused_flags) = filter_of(filter)?;
    let path = match text(selector, 0).as_str() {
        "Shape" => false,
        "groundpath" => true,
        _ => return None,
    };
    let own = |number| {
        let after = target
            .fields
            .iter()
            .skip(1)
            .find(|field| field.number == number);
        after_class(selector, number).or(after.map(|field| &field.value))
    };
    let whole_of = |value: Option<&Value<'_>>| value?.as_zigzag();
    let at = 2 + doc
        .sections
        .iter()
        .skip(2)
        .position(|s| s.get(1).is_some())?;
    let section = &doc.sections[at];
    // Its period and world types follow the action, in the next section where a parameter is an
    // object of two sections (the chosen block's filter; OBSERVED the install).
    let tail = match section.get(2) {
        Some(_) => section,
        None => doc.sections.get(at + 1)?,
    };
    let action = section.get(1)?.as_object()?;
    let params = action.get(1)?.as_object()?;
    let (put, spare_holder, runs) = match text(action, 0).as_str() {
        "TransformerPrefab" => {
            let runs = whole(params, 4)? == 0
                && whole(params, 5)? != 0
                && whole(params, 6)? == 0
                && !kinds[0].contains(&179);
            (PutBlock::Placeable(text(params, 0)), false, runs)
        }
        "Transformer" => {
            let kind = u16::try_from(whole(params, 0)?).ok()?;
            let lets_in = !kinds[0].is_empty();
            kinds[0].retain(|&kind| kind != 179);
            let runs = !lets_in || !kinds[0].is_empty();
            (PutBlock::Kind(kind), whole(params, 4)? != 0, runs)
        }
        "transformerprefabequipped" => {
            let (chosen, ..) = filter_of(params.get(5)?.as_object()?)?;
            let kinds = chosen[0].clone();
            (
                PutBlock::Chosen { kinds },
                whole(params, 4)? != 0,
                whole(params, 0)? == 9,
            )
        }
        _ => return None,
    };
    let mut cap = None;
    let cells = if path {
        let count = |number| u32::try_from(whole_of(own(number))?).ok();
        let ground = std::mem::take(&mut kinds[0]);
        if supported || refused_flags != 0 || !kinds[1].is_empty() {
            return None;
        }
        Cells::GroundPath {
            depth: count(0)?,
            width: count(1)?,
            ground,
        }
    } else {
        let most = whole_of(own(3))?;
        cap = u32::try_from(most).ok().filter(|&most| most > 0);
        if most < 0 {
            return None;
        }
        let [x, y, z] = own(1)?.as_items()? else {
            return None;
        };
        Cells::Shape {
            shape: shape(own(0)?.as_object()?)?,
            offset: [x.as_f32()?, y.as_f32()?, z.as_f32()?],
            air: whole_of(own(2))? != 0,
        }
    };
    if !runs {
        return None;
    }
    let flag = |number| u32::try_from(whole(params, number)?).ok();
    let lasts = float(params, 3)?;
    Some(BlockTransformer {
        cells,
        kinds,
        supported,
        refused_flags,
        put,
        spare_holder,
        flags: [flag(1)?, flag(2)?],
        lasts: (lasts >= 0.0).then_some(lasts),
        cap,
        period: float(tail, 2)?,
        refused: wholes(tail, 3),
        allowed: wholes(tail, 5),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tables::{EffectDetail, Prefab};

    /// The install's mount converters of the `Transformer` and `transformerprefabequipped` modes
    /// read whole (OBSERVED, the 103-475 install): the ice raptor's water turned to ice, and the
    /// Bovine Buildmaster's chosen block and the Seed Sower's seeds laid over a `groundpath`
    /// whose filter is a bare `BlockType`, in club worlds alone.
    #[test]
    fn the_ice_raptors_buildmasters_and_sowers_converters_read_from_the_install() {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            return;
        };
        let install = crate::Install::open(root).unwrap();
        let read = |name: &str| {
            let path = format!("abilities/equipment/{name}");
            let data = install.read(&format!("prefabs/{path}.binfab")).unwrap();
            let effect = Prefab::read(&path, &data).and_then(|prefab| prefab.effect);
            match effect.map(|effect| effect.detail) {
                Some(EffectDetail::Convert(read)) => read,
                _ => panic!("{name} reads no transformer"),
            }
        };
        let period = 1.0 / 60.0;
        let ice = BlockTransformer {
            cells: Cells::Shape {
                shape: MeleeShape::Box {
                    size: [0.25, 1.2, 0.25],
                },
                offset: [0.0, -0.5, 0.0],
                air: false,
            },
            kinds: [vec![19, 65, 68], Vec::new()],
            supported: false,
            refused_flags: 2,
            put: PutBlock::Kind(102),
            spare_holder: true,
            flags: [2, 0],
            lasts: Some(2.0),
            cap: None,
            period,
            refused: vec![11, 17],
            allowed: Vec::new(),
        };
        assert_eq!(read("mount_block_water_ice"), ice);
        let chosen = |width, ground, kinds, refused| BlockTransformer {
            cells: Cells::GroundPath {
                depth: 1,
                width,
                ground,
            },
            kinds: [Vec::new(), Vec::new()],
            supported: false,
            refused_flags: 0,
            put: PutBlock::Chosen { kinds },
            spare_holder: true,
            flags: [0, 0],
            lasts: None,
            cap: None,
            period,
            refused,
            allowed: vec![11],
        };
        let building = vec![
            1, 2, 3, 100, 18, 54, 56, 55, 20, 21, 22, 23, 24, 26, 50, 51, 62, 6, 10, 28, 79, 94,
            172, 161,
        ];
        let buildmaster = chosen(3, building.clone(), building, vec![17]);
        assert_eq!(read("mount_block_equipped"), buildmaster);
        let ground = vec![1, 2, 3, 18, 20, 21, 22, 23, 24, 26, 50, 51];
        let sower = chosen(1, ground, vec![62], Vec::new());
        assert_eq!(read("mount_block_garden_sower"), sower);
    }
}
