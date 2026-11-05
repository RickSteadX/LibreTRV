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
//! inventory's details, `FUN_140327a50`).
//!
//! FACT, the install: a record's field 0 lists the stats of the tier, each `{0: stat, 1: the
//! operation of its modifier, 2: 0, 3: {0: low, 1: high, 2: step}}`, every stat a gem's pool names
//! (`super::Gem::pool`) with health regeneration, and light and dark for the cosmic tiers; its
//! field 5 is 3 for every tier but 150's 2, which lists two stats. INFERRED: a gem rolls field 5's
//! number of stats, each from low to high, and a level up adds a step to one of them.
//!
//! FACT, the install and the gem power rank (`FUN_140682b00`, `FUN_1407ddde0`, which read the
//! record's field 4 at `FUN_1407e1720`'s +0x3A0): field 4's fields 0 to 4 are power rank keys,
//! a `GemTier<n>Stat`, `…StatUpgradeMin`, `…StatUpgradeMax`, `…StatUpgradeFixed` and the tier's
//! own key (tier 1: 600, 601, 602, 603, 600; tier 3: 604, 609, 610, 611, 604)
//! ([`GemTier::power_rank_keys`]). The
//! records' other fields (upgrade costs, field 4's fields 5 to 9) are left out, as are
//! `gem_upgradematerialslist` and `gem_insurancedata`.

use std::collections::BTreeMap;

use serde::Serialize;

use super::catalog::{float, int, objects};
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

/// The range of one stat of a gem tier (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct GemStatRange {
    /// Field 0: the stat.
    pub stat: i64,
    /// Field 1: the operation of its modifier.
    pub op: i64,
    /// Field 3, field 0: the lowest roll.
    pub low: f32,
    /// Field 3, field 1: the highest roll.
    pub high: f32,
    /// Field 3, field 2: what a level up adds (INFERRED).
    pub step: f32,
}

/// One gem tier's record (module docs).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct GemTier {
    /// Field 2's highest key: the highest level.
    pub highest_level: i64,
    /// Field 5: how many stats a gem of the tier rolls (INFERRED).
    pub stat_count: i64,
    /// Field 0: the stats' ranges.
    pub ranges: Vec<GemStatRange>,
    /// Field 4's fields 0 to 4: the power rank keys of the gem power rank (module docs).
    pub power_rank_keys: [i64; 5],
}

impl GemTier {
    /// The range of `stat` with the operation `op`.
    #[must_use]
    pub fn range(&self, stat: i64, op: i64) -> Option<&GemStatRange> {
        self.ranges
            .iter()
            .find(|range| range.stat == stat && range.op == op)
    }
}

/// The gem tiers (module docs).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct GemTiers {
    /// Each tier's record, by tier.
    pub tiers: BTreeMap<i64, GemTier>,
}

impl GemTiers {
    /// Parses the upgrade table; `None` when its root has no tier map. A record without levels is
    /// left out.
    #[must_use]
    pub fn parse(data: &[u8]) -> Option<Self> {
        let doc = binfab::parse_sections(data);
        let tiers = int_map(doc.root()?.get(0)?)?
            .iter()
            .filter_map(|(tier, record)| {
                let record = record.as_object()?;
                let levels = int_map(record.get(2)?)?;
                let highest = levels.iter().map(|&(level, _)| level).max()?;
                let ranges = objects(record, 0)
                    .map(|entry| {
                        let range = entry.get(3).and_then(binfab::Value::as_object);
                        let bound = |number| range.and_then(|range| float(range, number));
                        GemStatRange {
                            stat: int(entry, 0).unwrap_or_default(),
                            op: int(entry, 1).unwrap_or(1),
                            low: bound(0).unwrap_or_default(),
                            high: bound(1).unwrap_or_default(),
                            step: bound(2).unwrap_or_default(),
                        }
                    })
                    .collect();
                Some((
                    i64::try_from(*tier).ok()?,
                    GemTier {
                        highest_level: i64::try_from(highest).ok()?,
                        stat_count: int(record, 5).unwrap_or_default(),
                        ranges,
                        power_rank_keys: record
                            .get(4)
                            .and_then(binfab::Value::as_object)
                            .map(|keys| {
                                std::array::from_fn(|n| int(keys, n as u64).unwrap_or_default())
                            })
                            .unwrap_or_default(),
                    },
                ))
            })
            .collect();
        Some(Self { tiers })
    }

    /// Tiers of the given highest levels, without stats: for tests.
    #[must_use]
    pub fn from_levels(levels: impl IntoIterator<Item = (i64, i64)>) -> Self {
        Self {
            tiers: levels
                .into_iter()
                .map(|(tier, highest_level)| {
                    (
                        tier,
                        GemTier {
                            highest_level,
                            ..GemTier::default()
                        },
                    )
                })
                .collect(),
        }
    }

    /// The record of `tier`; `None` for a tier the game lacks.
    #[must_use]
    pub fn get(&self, tier: i64) -> Option<&GemTier> {
        self.tiers.get(&tier)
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
        self.get(tier).map(|record| record.highest_level)
    }

    /// Number of tiers.
    #[must_use]
    pub fn len(&self) -> usize {
        self.tiers.len()
    }

    /// Whether there are none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tiers.is_empty()
    }
}

/// A map's entries, keyed by integers.
pub(super) fn int_map<'v, 'a>(
    value: &'v binfab::Value<'a>,
) -> Option<&'v [(u64, binfab::Value<'a>)]> {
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
        let float = |number, value: f32| Field {
            number,
            value: Value::Fixed32(value.to_bits()),
        };
        let int = |number, value| Field {
            number,
            value: Value::Varint(zigzag(value)),
        };
        let mut with_stats = record(&[1, 2]);
        if let Value::Object(object) = &mut with_stats {
            object.fields.push(Field {
                number: 0,
                value: objects_of(vec![Value::Object(Object {
                    fields: vec![
                        int(0, 22),
                        int(1, 1),
                        float(2, 0.0),
                        Field {
                            number: 3,
                            value: Value::Object(Object {
                                fields: vec![float(0, 3.0), float(1, 4.0), float(2, 0.5)],
                            }),
                        },
                    ],
                })]),
            });
            object.fields.push(int(5, 3));
        }
        let file = encode_sections(&[Object {
            fields: vec![Field {
                number: 0,
                value: map(vec![
                    (3, record(&[1, 2, 7])),
                    (104, record(&[2, 1, 12])),
                    (5, Value::Object(Object::default())),
                    (9, with_stats),
                ]),
            }],
        }]);
        let tiers = GemTiers::parse(&file).expect("tiers");
        assert_eq!(tiers.len(), 3);
        assert_eq!(tiers.highest_level(3), Some(7));
        assert_eq!(tiers.highest_level(104), Some(12));
        assert_eq!(tiers.highest_level(5), None);
        // A record's stats and how many a gem rolls.
        let nine = tiers.get(9).expect("tier 9");
        assert_eq!((nine.highest_level, nine.stat_count), (2, 3));
        assert_eq!(
            nine.range(22, 1),
            Some(&GemStatRange {
                stat: 22,
                op: 1,
                low: 3.0,
                high: 4.0,
                step: 0.5
            })
        );
        assert_eq!(nine.range(22, 0), None);
        assert_eq!(tiers.get(3).map(|record| record.stat_count), Some(0));
        assert_eq!(GemTiers::from_levels([(3, 7)]).highest_level(3), Some(7));
        assert_eq!(
            GemTiers::parse(&encode_sections(&[Object::default()])),
            None
        );
    }
}
