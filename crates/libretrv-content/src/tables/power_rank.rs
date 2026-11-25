//! The power rank table, `prefabs/meta/powerrank.binfab`, and the keys it maps.
//!
//! FACT (docs/research/gear-items.md section 8): the power rank the client shows is stat 25, the
//! sum of the power rank modifiers the authority writes, one per source. Each amount comes from this
//! table, which maps a key ([`power_rank_key`]) to a power rank: the client loads it into a hash
//! map (`FUN_140814da0`) and looks a key up with `FUN_140814be0`, which gives 0 for a key the table
//! lacks. The file's root field 0 is a vector of `{0: key, 1: power rank}`, both zigzag ints; the
//! 103-457 install has 124 rows, key 0 among them at 0.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::binfab::{self, Value};
use crate::{Error, Install};

/// Where the table lives.
pub const POWER_RANK_PATH: &str = "prefabs/meta/powerrank.binfab";

/// The power rank keys (FACT, the exe's table at `0x141355B98`; its name `KPowerRank` is INFERRED,
/// a string beside it). The table's rows use these keys and the gem tiers' upgrade data names them
/// (docs/research/gear-items.md sections 2.2 and 5.4).
pub mod power_rank_key {
    use super::super::item_rarity;

    /// `EquipmentRarityCommon`, the first of the 32 rarity keys: a rarity's key is the rarity + 1
    /// ([`equipment_rarity`]).
    pub const EQUIPMENT_RARITY_COMMON: i64 = 1;
    /// `MetaLevel`.
    pub const META_LEVEL: i64 = 200;
    /// `GeodeMetaLevel`.
    pub const GEODE_META_LEVEL: i64 = 201;
    /// `MetaLevelAfterCap`.
    pub const META_LEVEL_AFTER_CAP: i64 = 202;
    /// `FlaskVialGood`.
    pub const FLASK_VIAL_GOOD: i64 = 300;
    /// `FlaskEmblemGood`: emblems' 0x82 field 3.
    pub const FLASK_EMBLEM_GOOD: i64 = 310;
    /// `AllyCommon`.
    pub const ALLY_COMMON: i64 = 400;
    /// `AllyUncommon`.
    pub const ALLY_UNCOMMON: i64 = 401;
    /// `AllyRare`.
    pub const ALLY_RARE: i64 = 402;
    /// `Dragon`: the dragons' collection bonus.
    pub const DRAGON: i64 = 500;
    /// `GemTier1Stat`, the first of four keys per gem tier 1 to 12, `GemTier<n>Stat`,
    /// `GemTier<n>StatUpgradeMin`, `GemTier<n>StatUpgradeMax` and `GemTier<n>StatUpgradeFixed`,
    /// 600 to 647 in that order.
    pub const GEM_TIER1_STAT: i64 = 600;
    /// `GemAbilityAugment`.
    pub const GEM_ABILITY_AUGMENT: i64 = 699;
    /// `GemTier109Stat`: from here four keys each for the tiers 109, 110, 150, 111 and 112, in
    /// that order (700 to 719).
    pub const GEM_TIER109_STAT: i64 = 700;
    /// `EquipmentBanner01`, the first of 13 banner keys (800 to 812, `EquipmentBanner13`).
    pub const EQUIPMENT_BANNER01: i64 = 800;
    /// `EquipmentBanner13`.
    pub const EQUIPMENT_BANNER13: i64 = 812;
    /// `None`.
    pub const NONE: i64 = -1;

    /// `EquipmentRarity<rarity>`, the key of a `KItemRarity` value: the rarity + 1, `None` outside
    /// Common to Mystic5, where the client takes key 0 (FACT, `FUN_140814aa0`, which gear's power
    /// rank calls with 0x62 field 9, `FUN_14078aa90`).
    #[must_use]
    pub const fn equipment_rarity(rarity: i64) -> Option<i64> {
        if rarity >= item_rarity::COMMON && rarity <= item_rarity::MYSTIC5 {
            Some(rarity + EQUIPMENT_RARITY_COMMON)
        } else {
            None
        }
    }
}

/// The power rank table (module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PowerRankTable {
    /// Key to power rank (the 103-457 file names each key once).
    pub rows: BTreeMap<i64, i64>,
}

impl PowerRankTable {
    /// Parses the table file; `None` when its root has no field 0 vector.
    #[must_use]
    pub fn parse(data: &[u8]) -> Option<Self> {
        let doc = binfab::parse_sections(data);
        let rows = doc
            .root()?
            .items(0)?
            .iter()
            .filter_map(|row| row.as_sections().and_then(<[_]>::first))
            .filter_map(|row| {
                Some((
                    row.get(0).and_then(Value::as_zigzag)?,
                    row.get(1).and_then(Value::as_zigzag).unwrap_or_default(),
                ))
            })
            .collect();
        Some(Self { rows })
    }

    /// Reads [`POWER_RANK_PATH`]; an empty table when the file does not parse.
    ///
    /// # Errors
    ///
    /// [`Error`] when the file is missing or cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        Ok(Self::parse(&install.read(POWER_RANK_PATH)?).unwrap_or_default())
    }

    /// The power rank of `key`: 0 when the table lacks it, as the client's lookup gives.
    #[must_use]
    pub fn get(&self, key: i64) -> i64 {
        self.rows.get(&key).copied().unwrap_or_default()
    }

    /// The power rank of a rarity's key ([`power_rank_key::equipment_rarity`]), 0 outside the
    /// rarities.
    #[must_use]
    pub fn of_rarity(&self, rarity: i64) -> i64 {
        power_rank_key::equipment_rarity(rarity).map_or(0, |key| self.get(key))
    }

    /// Number of rows.
    #[must_use]
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Whether there are none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binfab::{Element, Field, Object, encode_sections};

    fn table(rows: &[(i64, i64)]) -> Vec<u8> {
        let row = |(key, value): (i64, i64)| {
            Value::Object(Object {
                fields: vec![
                    Field {
                        number: 0,
                        value: Value::Varint(crate::varint::zigzag(key)),
                    },
                    Field {
                        number: 1,
                        value: Value::Varint(crate::varint::zigzag(value)),
                    },
                ],
            })
        };
        encode_sections(&[Object {
            fields: vec![Field {
                number: 0,
                value: Value::Vector {
                    items: rows.iter().copied().map(row).collect(),
                    element: Element::Composite(2),
                    header_extra: 0,
                },
            }],
        }])
    }

    #[test]
    fn maps_keys_to_power_rank() {
        let table = PowerRankTable::parse(&table(&[(0, 0), (1, 3), (2, 9), (500, 40)])).unwrap();
        assert_eq!(table.len(), 4);
        assert_eq!(table.get(2), 9);
        assert_eq!(table.get(power_rank_key::DRAGON), 40);
        // A key the table lacks is worth 0.
        assert_eq!(table.get(401), 0);
        // A rarity's key is the rarity + 1.
        assert_eq!(table.of_rarity(1), 9);
        assert_eq!(table.of_rarity(-1), 0);
        assert_eq!(power_rank_key::equipment_rarity(31), Some(32));
        assert_eq!(power_rank_key::equipment_rarity(32), None);
        // Without the vector there is no table.
        assert_eq!(
            PowerRankTable::parse(&encode_sections(&[Object::default()])),
            None
        );
    }
}
