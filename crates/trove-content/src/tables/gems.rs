//! The gem slots a class has, `prefabs/gems/meta/gem_gemuserinfo.binfab`, and the levels of each
//! gem tier, `prefabs/gems/meta/gem_upgradedata.binfab`.
//!
//! FACT, the 103-457 install: the root's field 0 is a list of groups, each `{0: slot definitions}`,
//! four groups of three slots. A slot's index counts through the groups in order (FACT,
//! `FUN_1407e1490`), so group 0 holds slots 0 to 2; a gem slot's id in the gem inventory is
//! `class × 0x10000 + index` (docs/research/gear-inventory.md section 2.5).
//!
//! FACT, the socket check `FUN_140691180` (0x2D6's vtable +0xC8) and `FUN_140692580`: a slot takes a
//! gem whose tier lies in its field 0 to field 1 (below: `$GemDialog_RequiresNormalSlot`, above:
//! `$GemDialog_RequiresEmpoweredSlot`), that lists the slot's colour, field 6, among its own (unless
//! the slot's is −1), and only once the active class's level reaches field 2 (`$GemDialog_SlotLocked`;
//! a slot with field 3 set also needs a condition of `FUN_140698aa0`, UNKNOWN). Fields 4 and 5 are
//! UNKNOWN and left out.
//!
//! FACT, the 103-457 install and `FUN_1407e1cb0`: the upgrade table's root field 0 is a map from a
//! gem's tier (0x2D2 field 0) to its record, 27 tiers in 103-457, the same 27 the gem prefabs
//! carry. A record's field 2 is a map keyed by level, from 1; the client keeps its highest key
//! (`FUN_1407e1f10`) and shows it as the gem's highest level, "Level 3 / 8" (`FUN_1407e1700` in the
//! inventory's details, `FUN_140327a50`). The records' other fields (upgrade costs and stat
//! steps, INFERRED) are left out, as are `gem_upgradematerialslist` and `gem_insurancedata`.

use std::collections::BTreeMap;

use serde::Serialize;

use super::catalog::{int, objects};
use crate::binfab;
use crate::{Error, Install};

/// Where the slot definitions live.
pub const GEM_SLOTS_PATH: &str = "prefabs/gems/meta/gem_gemuserinfo.binfab";

/// Where the gem tiers live.
pub const GEM_TIERS_PATH: &str = "prefabs/gems/meta/gem_upgradedata.binfab";

/// One gem slot (module docs).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GemSlot {
    /// Field 0: the lowest tier it takes.
    pub min_tier: i64,
    /// Field 1: the highest tier it takes.
    pub max_tier: i64,
    /// Field 2: the class level it unlocks at.
    pub unlock_level: i64,
    /// Field 3: whether it also needs the condition of `FUN_140698aa0` (UNKNOWN).
    pub needs_unlock: bool,
    /// Field 6: the colour a gem must list, −1 for any.
    pub colour: i64,
}

/// The gem slots, in index order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct GemSlots {
    /// The groups' slots, group by group.
    pub groups: Vec<Vec<GemSlot>>,
}

impl GemSlots {
    /// Parses the slot file; `None` when its root has no groups field.
    #[must_use]
    pub fn parse(data: &[u8]) -> Option<Self> {
        let doc = binfab::parse_sections(data);
        let root = doc.root()?;
        root.items(0)?;
        let groups = objects(root, 0)
            .map(|group| {
                objects(group, 0)
                    .map(|slot| GemSlot {
                        min_tier: int(slot, 0).unwrap_or_default(),
                        max_tier: int(slot, 1).unwrap_or_default(),
                        unlock_level: int(slot, 2).unwrap_or_default(),
                        needs_unlock: int(slot, 3).is_some_and(|v| v != 0),
                        colour: int(slot, 6).unwrap_or(-1),
                    })
                    .collect()
            })
            .collect();
        Some(Self { groups })
    }

    /// Reads [`GEM_SLOTS_PATH`]; no slots when the file does not parse.
    ///
    /// # Errors
    ///
    /// [`Error`] when the file is missing or cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        Ok(Self::parse(&install.read(GEM_SLOTS_PATH)?).unwrap_or_default())
    }

    /// Every slot in index order.
    pub fn slots(&self) -> impl Iterator<Item = &GemSlot> {
        self.groups.iter().flatten()
    }

    /// The slot at `index`.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<&GemSlot> {
        self.slots().nth(index)
    }

    /// Number of slots.
    #[must_use]
    pub fn len(&self) -> usize {
        self.groups.iter().map(Vec::len).sum()
    }

    /// Whether there are none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The gem tiers and the highest level of each (module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct GemTiers {
    /// Each tier's highest level, by tier.
    pub highest_level: BTreeMap<i64, i64>,
}

impl GemTiers {
    /// Parses the upgrade table; `None` when its root has no tier map.
    #[must_use]
    pub fn parse(data: &[u8]) -> Option<Self> {
        let doc = binfab::parse_sections(data);
        let highest_level = int_map(doc.root()?.get(0)?)?
            .iter()
            .filter_map(|(tier, record)| {
                let levels = int_map(record.as_object()?.get(2)?)?;
                let highest = levels.iter().map(|&(level, _)| level).max()?;
                Some((i64::try_from(*tier).ok()?, i64::try_from(highest).ok()?))
            })
            .collect();
        Some(Self { highest_level })
    }

    /// Reads [`GEM_TIERS_PATH`]; no tiers when the file does not parse.
    ///
    /// # Errors
    ///
    /// [`Error`] when the file is missing or cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        Ok(Self::parse(&install.read(GEM_TIERS_PATH)?).unwrap_or_default())
    }

    /// The highest level of a gem of `tier`; `None` for a tier the game lacks.
    #[must_use]
    pub fn highest_level(&self, tier: i64) -> Option<i64> {
        self.highest_level.get(&tier).copied()
    }

    /// Number of tiers.
    #[must_use]
    pub fn len(&self) -> usize {
        self.highest_level.len()
    }

    /// Whether there are none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.highest_level.is_empty()
    }
}

/// A map's entries, keyed by integers.
fn int_map<'v, 'a>(value: &'v binfab::Value<'a>) -> Option<&'v [(u64, binfab::Value<'a>)]> {
    match value {
        binfab::Value::Map { entries, .. } | binfab::Value::IntMap { entries, .. } => Some(entries),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binfab::{Element, Field, Object, Value, encode_sections};
    use crate::varint::zigzag;

    fn objects_of(items: Vec<Value<'static>>) -> Value<'static> {
        Value::Vector {
            items,
            element: Element::Composite(2),
            header_extra: 0,
        }
    }

    fn slot(min: i64, max: i64, level: i64, colour: i64) -> Value<'static> {
        let int = |number, value| Field {
            number,
            value: Value::Varint(zigzag(value)),
        };
        Value::Object(Object {
            fields: vec![
                int(0, min),
                int(1, max),
                int(2, level),
                int(3, 0),
                int(4, -1),
                Field {
                    number: 5,
                    value: Value::Fixed32(0),
                },
                int(6, colour),
            ],
        })
    }

    #[test]
    fn slots_count_through_the_groups() {
        let group = |slots| {
            Value::Object(Object {
                fields: vec![Field {
                    number: 0,
                    value: objects_of(slots),
                }],
            })
        };
        let file = encode_sections(&[Object {
            fields: vec![Field {
                number: 0,
                value: objects_of(vec![
                    group(vec![slot(0, 9, 2, 1), slot(10, 99, 5, 1)]),
                    group(vec![slot(0, 9, 3, -1)]),
                ]),
            }],
        }]);
        let slots = GemSlots::parse(&file).expect("slots");
        assert_eq!(slots.len(), 3);
        let third = slots.get(2).expect("slot 2");
        assert_eq!((third.min_tier, third.max_tier), (0, 9));
        assert_eq!((third.unlock_level, third.colour), (3, -1));
        assert_eq!(slots.get(1).map(|s| s.min_tier), Some(10));
        assert!(!slots.get(0).unwrap().needs_unlock);
        assert!(slots.get(3).is_none());
        assert_eq!(
            GemSlots::parse(&encode_sections(&[Object::default()])),
            None
        );
    }

    #[test]
    fn a_tier_s_highest_level_is_its_level_map_s_highest_key() {
        let map = |entries: Vec<(u64, Value<'static>)>| Value::Map {
            entries,
            element: Element::Composite(2),
            header_extra: 0,
        };
        let record = |levels: &[u64]| {
            Value::Object(Object {
                fields: vec![Field {
                    number: 2,
                    value: map(levels
                        .iter()
                        .map(|&level| (level, Value::Object(Object::default())))
                        .collect()),
                }],
            })
        };
        let file = encode_sections(&[Object {
            fields: vec![Field {
                number: 0,
                value: map(vec![
                    (3, record(&[1, 2, 7])),
                    (104, record(&[2, 1, 12])),
                    (5, Value::Object(Object::default())),
                ]),
            }],
        }]);
        let tiers = GemTiers::parse(&file).expect("tiers");
        assert_eq!(tiers.len(), 2);
        assert_eq!(tiers.highest_level(3), Some(7));
        assert_eq!(tiers.highest_level(104), Some(12));
        assert_eq!(tiers.highest_level(5), None);
        assert_eq!(
            GemTiers::parse(&encode_sections(&[Object::default()])),
            None
        );
    }
}
