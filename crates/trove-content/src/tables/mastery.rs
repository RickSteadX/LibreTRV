//! The Trove mastery track, `prefabs/meta/meta.binfab`: the experience each mastery level takes,
//! its rewards, and the power rank they give (docs/gear-plan.md step 9c).
//!
//! FACT, the client: the mastery component (0x1C4, index 0xE2; the geode track 0x360 has the same
//! layout over `geodemeta.binfab`) asks the track for the experience its level takes to the next,
//! the next level's entry (`FUN_1407fab50`), and for its highest level, the number of level
//! entries less one (`FUN_1407face0`). Each level's rewards are the rewards its entry names
//! (`FUN_1407fb070`) and the recurring rewards, those of the track's field 2 up to its cap
//! (field 5) and those of field 6 above it (`FUN_1407fae90`). A reward of kind 2 adds the power
//! rank of its key (`FUN_1406f6200`, `FUN_140814be0`) under the track's label, `metamods` for
//! Trove mastery; a kind 1 reward adds its stat records (`FUN_1406f68e0`). The power rank of a
//! mastery level is the sum over the levels 1 to it (`FUN_1406f63c0`).
//!
//! FACT, the 103-457 file: field 0 the experience each source grants (`{0: source, 1: points}`),
//! field 1 the levels 0 to 1,000 (`{0: the experience to reach it from the level below, 1: its
//! reward ids}`), field 2 the recurring rewards (`MetaLevel`'s power rank and three stat
//! records), field 3 the 219 rewards (`{0: id, 3: kind, 5: stat records, 6: power rank key}`),
//! field 4 display brackets, field 5 the cap, 500, field 6 the recurring rewards above it
//! (`MetaLevelAfterCap`'s power rank and a stat record).
//!
//! OBSERVED, the five goldens of 2026-10 (counts only): every own entity's `metamods` power rank
//! modifier equalled [`MasteryTable::power_rank`] at its 0x1C4 level (13 of 13 that held one), and
//! every other player's (244 of 244).

use std::collections::BTreeMap;

use serde::Serialize;

use crate::binfab::{self, Object, Value};
use crate::tables::PowerRankTable;
use crate::{Error, Install};

/// Where the Trove mastery track lives.
pub const MASTERY_PATH: &str = "prefabs/meta/meta.binfab";

/// A reward's kind, field 3 (FACT, `FUN_1406f68e0`).
pub mod reward_kind {
    /// An unlock (an item, a title, a slot): troved grants none.
    pub const UNLOCK: i64 = 0;
    /// Stat records.
    pub const STATS: i64 = 1;
    /// A power rank, by key.
    pub const POWER_RANK: i64 = 2;
}

/// One reward: its kind and, for a power rank, its key ([`crate::tables::power_rank_key`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct MasteryReward {
    /// [`reward_kind`].
    pub kind: i64,
    /// Field 6, the power rank key of a [`reward_kind::POWER_RANK`] reward.
    pub power_rank_key: i64,
}

/// A mastery track (module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct MasteryTable {
    /// The experience each level takes from the level below, by level from 0.
    pub deltas: Vec<u32>,
    /// The reward ids of each level, by level from 0.
    pub level_rewards: Vec<Vec<u64>>,
    /// Every reward, by id; an id listed twice keeps its last entry (the 103-457 file lists 219
    /// under 210 ids; the goldens' power rank agrees with this reading, OBSERVED).
    pub rewards: BTreeMap<u64, MasteryReward>,
    /// The rewards of every level up to [`MasteryTable::cap`].
    pub recurring: Vec<MasteryReward>,
    /// The rewards of every level above it.
    pub after_cap: Vec<MasteryReward>,
    /// The last level of [`MasteryTable::recurring`].
    pub cap: u32,
    /// The experience each source grants, by source (field 0).
    pub points: BTreeMap<i64, u32>,
}

/// The object of a vector element or map value, of one section or the first of several.
fn object<'a, 'b>(value: &'b Value<'a>) -> Option<&'b Object<'a>> {
    value
        .as_object()
        .or_else(|| value.as_sections().and_then(<[_]>::first))
}

fn reward_list(list: Option<&[Value<'_>]>) -> Vec<MasteryReward> {
    list.unwrap_or_default()
        .iter()
        .filter_map(object)
        .map(reward)
        .collect()
}

fn reward(object: &Object<'_>) -> MasteryReward {
    MasteryReward {
        kind: object.get(3).and_then(Value::as_zigzag).unwrap_or_default(),
        power_rank_key: object.get(6).and_then(Value::as_zigzag).unwrap_or_default(),
    }
}

impl MasteryTable {
    /// Parses a track file; `None` when its root has no level map in field 1.
    #[must_use]
    pub fn parse(data: &[u8]) -> Option<Self> {
        let doc = binfab::parse_sections(data);
        let root = doc.root()?;
        let Some(Value::Map { entries, .. }) = root.get(1) else {
            return None;
        };
        let count = entries
            .iter()
            .map(|(level, _)| usize::try_from(*level).unwrap_or(usize::MAX))
            .max()
            .map_or(0, |top| top.saturating_add(1))
            .min(1 << 16);
        let mut deltas = vec![0; count];
        let mut level_rewards = vec![Vec::new(); count];
        for (level, value) in entries {
            let (Ok(at), Some(entry)) = (usize::try_from(*level), object(value)) else {
                continue;
            };
            if at >= count {
                continue;
            }
            deltas[at] = entry
                .get(0)
                .and_then(Value::as_zigzag)
                .and_then(|delta| u32::try_from(delta).ok())
                .unwrap_or_default();
            level_rewards[at] = entry
                .items(1)
                .unwrap_or_default()
                .iter()
                .filter_map(|id| match id {
                    Value::Fixed64(id) => Some(*id),
                    _ => None,
                })
                .collect();
        }
        let rewards = root
            .items(3)
            .unwrap_or_default()
            .iter()
            .filter_map(object)
            .filter_map(|entry| match entry.get(0) {
                Some(Value::Fixed64(id)) => Some((*id, reward(entry))),
                _ => None,
            })
            .collect();
        let points = root
            .items(0)
            .unwrap_or_default()
            .iter()
            .filter_map(object)
            .filter_map(|entry| {
                let points = entry.get(1).and_then(Value::as_zigzag)?;
                Some((entry.get(0)?.as_zigzag()?, u32::try_from(points).ok()?))
            })
            .collect();
        Some(Self {
            deltas,
            level_rewards,
            rewards,
            points,
            recurring: reward_list(root.items(2)),
            after_cap: reward_list(root.items(6)),
            cap: root
                .get(5)
                .and_then(Value::as_zigzag)
                .and_then(|cap| u32::try_from(cap).ok())
                .unwrap_or_default(),
        })
    }

    /// Reads [`MASTERY_PATH`]; an empty table when the file does not parse.
    ///
    /// # Errors
    ///
    /// [`Error`] when the file is missing or cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        Ok(Self::parse(&install.read(MASTERY_PATH)?).unwrap_or_default())
    }

    /// The highest level: the number of level entries less one, 0 for an empty table.
    #[must_use]
    pub fn max_level(&self) -> u32 {
        u32::try_from(self.deltas.len().saturating_sub(1)).unwrap_or(u32::MAX)
    }

    /// The experience `level` takes to the next; `None` at [`MasteryTable::max_level`] and past it.
    #[must_use]
    pub fn needed(&self, level: u32) -> Option<u32> {
        let next = usize::try_from(level).ok()?.checked_add(1)?;
        self.deltas.get(next).copied()
    }

    /// The experience gathered in all to reach `level`.
    #[must_use]
    pub fn total_to(&self, level: u32) -> u64 {
        self.deltas
            .iter()
            .take(
                usize::try_from(level)
                    .unwrap_or(usize::MAX)
                    .saturating_add(1),
            )
            .map(|delta| u64::from(*delta))
            .sum()
    }

    /// The reward ids of every level from 1 to `level`, in order (0x1C4 field 0, OBSERVED).
    #[must_use]
    pub fn rewards_to(&self, level: u32) -> Vec<u64> {
        self.rewards_above(0, level)
    }

    /// The reward ids of the levels above `from` up to `level`, level by level.
    #[must_use]
    pub fn rewards_above(&self, from: u32, level: u32) -> Vec<u64> {
        let at = |level: u32| {
            usize::try_from(level)
                .unwrap_or(usize::MAX)
                .saturating_add(1)
        };
        let levels = self.level_rewards.iter().take(at(level)).skip(at(from));
        levels.flatten().copied().collect()
    }

    /// The power rank mastery `level` gives (module docs): every power rank reward of the levels
    /// 1 to it, each the power rank of its key in `ranks`.
    #[must_use]
    pub fn power_rank(&self, level: u32, ranks: &PowerRankTable) -> i64 {
        let of = |reward: &MasteryReward| {
            if reward.kind == reward_kind::POWER_RANK {
                ranks.get(reward.power_rank_key)
            } else {
                0
            }
        };
        (1..=level.min(self.max_level()))
            .map(|at| {
                let named: i64 = self.level_rewards[at as usize]
                    .iter()
                    .filter_map(|id| self.rewards.get(id))
                    .map(of)
                    .sum();
                let recurring = if at > self.cap {
                    &self.after_cap
                } else {
                    &self.recurring
                };
                named + recurring.iter().map(of).sum::<i64>()
            })
            .sum()
    }

    /// Number of levels, 0 included.
    #[must_use]
    pub fn len(&self) -> usize {
        self.deltas.len()
    }

    /// Whether there are none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.deltas.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binfab::{Element, Field, encode_sections};
    use crate::varint::zigzag;

    fn int(number: u64, value: i64) -> Field<'static> {
        Field {
            number,
            value: Value::Varint(zigzag(value)),
        }
    }

    fn obj(fields: Vec<Field<'static>>) -> Value<'static> {
        Value::Object(Object { fields })
    }

    fn vector(items: Vec<Value<'static>>, element: Element) -> Value<'static> {
        Value::Vector {
            items,
            element,
            header_extra: 0,
        }
    }

    fn reward_value(id: u64, kind: i64, key: i64) -> Value<'static> {
        obj(vec![
            Field {
                number: 0,
                value: Value::Fixed64(id),
            },
            int(3, kind),
            int(6, key),
        ])
    }

    /// Levels 0 to 4 taking 0, 0, 25, 25 and 50, level 3 naming rewards 7 (200's power rank) and
    /// 8 (an unlock), the cap at 2: 200's power rank to it, 202's above.
    fn track() -> Vec<u8> {
        let level = |delta: i64, ids: &[u64]| {
            obj(vec![
                int(0, delta),
                Field {
                    number: 1,
                    value: vector(
                        ids.iter().map(|id| Value::Fixed64(*id)).collect(),
                        Element::Scalar(6),
                    ),
                },
            ])
        };
        let levels = [(0, &[][..]), (0, &[]), (25, &[]), (25, &[7, 8]), (50, &[])];
        encode_sections(&[Object {
            fields: vec![
                Field {
                    number: 1,
                    value: Value::Map {
                        entries: levels
                            .iter()
                            .enumerate()
                            .map(|(at, (delta, ids))| (at as u64, level(*delta, ids)))
                            .collect(),
                        element: Element::Composite(2),
                        header_extra: 0,
                    },
                },
                Field {
                    number: 2,
                    value: vector(vec![reward_value(0, 2, 200)], Element::Composite(2)),
                },
                Field {
                    number: 3,
                    value: vector(
                        vec![reward_value(7, 2, 200), reward_value(8, 0, 0)],
                        Element::Composite(2),
                    ),
                },
                int(5, 2),
                Field {
                    number: 6,
                    value: vector(vec![reward_value(0, 2, 202)], Element::Composite(2)),
                },
            ],
        }])
    }

    #[test]
    fn a_track_gives_its_levels_rewards_and_power_rank() {
        let table = MasteryTable::parse(&track()).unwrap();
        assert_eq!(table.deltas, [0, 0, 25, 25, 50]);
        assert_eq!(table.max_level(), 4);
        assert_eq!(
            (table.needed(1), table.needed(3), table.needed(4)),
            (Some(25), Some(50), None)
        );
        assert_eq!((table.total_to(1), table.total_to(4)), (0, 100));
        assert_eq!(table.rewards_to(2), Vec::<u64>::new());
        assert_eq!(table.rewards_to(4), [7, 8]);
        let ranks = PowerRankTable {
            rows: [(200, 4), (202, 1)].into_iter().collect(),
        };
        // Levels 1 and 2: 4 each; 3: 1 above the cap and 4 for reward 7; 4: 1.
        let ranks_at: Vec<i64> = (0..=5).map(|at| table.power_rank(at, &ranks)).collect();
        assert_eq!(ranks_at, [0, 4, 8, 13, 14, 14]);
    }

    #[test]
    fn the_installs_track_when_one_is_named() {
        let Some(root) = std::env::var_os("TROVE_INSTALL") else {
            return;
        };
        let install = Install::open(root).unwrap();
        let table = MasteryTable::load(&install).unwrap();
        let ranks = PowerRankTable::load(&install).unwrap();
        // FACT, 103-457: levels 0 to 1,000, the cap at 500, 219 rewards under 210 ids.
        assert_eq!((table.max_level(), table.cap), (1_000, 500));
        assert_eq!(table.rewards.len(), 210);
        assert_eq!(table.needed(0), Some(0));
        assert!(table.needed(1).is_some_and(|need| need > 0));
        assert!(table.power_rank(1, &ranks) > 0);
        assert!(table.power_rank(1_000, &ranks) > table.power_rank(500, &ranks));
    }
}
