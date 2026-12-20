//! The forges' tables (the 103-457 exe and install).

use std::collections::BTreeMap;

use serde::Serialize;

use super::catalog::{int, objects, text};
use super::enums::{item_rarity, upgrade_station, upgrade_type};
use super::gems::int_map;
use crate::binfab::{self, Object};
use crate::{Error, Install};

pub const UPGRADE_STATION_COMPONENT: u64 = 0x124;

/// Where the gear upgrade costs live.
pub const ITEM_UPGRADES_PATH: &str = "prefabs/crafting/upgrade.binfab";

/// One material of a cost, the exe's `PrefabWithQuantity`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Material {
    /// Field 0: the item prefab, relative to `prefabs/`.
    pub prefab: String,
    /// Field 1: how many.
    pub count: i64,
}

/// What an upgrade station holds for one upgrade type, 0x124 field 1's `MaterialCost`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Offer {
    /// Field 0: its materials; empty where a table gives the cost.
    pub materials: Vec<Material>,
    /// Field 2: whether the station offers the type.
    pub offered: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct UpgradeStation {
    /// Field 0, [`upgrade_station`].
    pub kind: i64,
    /// Field 1, by [`upgrade_type`].
    pub offers: Vec<Offer>,
}

impl UpgradeStation {
    pub(super) fn read(object: &Object<'_>) -> Self {
        let offer = |offer: &Object<'_>| Offer {
            materials: materials(offer, 0),
            offered: int(offer, 2).is_some_and(|flag| flag != 0),
        };
        Self {
            kind: int(object, 0).unwrap_or_default(),
            offers: objects(object, 1).map(offer).collect(),
        }
    }

    /// Its offer of `upgrade`, an [`upgrade_type`], when its flag is set; PickNewStats only at a
    /// Chaos Forge. Whether its cost is empty is the caller's.
    #[must_use]
    pub fn offer(&self, upgrade: i64) -> Option<&Offer> {
        let chaos =
            upgrade != upgrade_type::PICK_NEW_STATS || self.kind == upgrade_station::CHAOS_FORGE;
        let offer = self.offers.get(usize::try_from(upgrade).ok()?)?;
        (offer.offered && chaos).then_some(offer)
    }
}

/// The gear upgrade costs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ItemUpgrades {
    /// Each rarity's costs by key.
    pub costs: BTreeMap<i64, BTreeMap<i64, Vec<Material>>>,
    /// Root field 1: the rarity IncreaseRarity starts from, [`item_rarity::NONE`] for none.
    pub rarity_from: i64,
}

impl Default for ItemUpgrades {
    fn default() -> Self {
        Self {
            costs: BTreeMap::new(),
            rarity_from: item_rarity::NONE,
        }
    }
}

impl ItemUpgrades {
    /// Parses the table; `None` when its root does not parse.
    #[must_use]
    pub fn parse(data: &[u8]) -> Option<Self> {
        let doc = binfab::parse_sections(data);
        let root = doc.root()?;
        let record = |record: &Object<'_>| {
            let keys = record.get(1).and_then(int_map).unwrap_or_default().iter();
            let keys = keys.filter_map(|(key, cost)| {
                Some((i64::try_from(*key).ok()?, materials(cost.as_object()?, 0)))
            });
            (int(record, 0).unwrap_or_default(), keys.collect())
        };
        Some(Self {
            costs: objects(root, 0).map(record).collect(),
            rarity_from: int(root, 1).unwrap_or(item_rarity::NONE),
        })
    }

    /// Reads [`ITEM_UPGRADES_PATH`]; no costs when the file does not parse.
    pub fn load(install: &Install) -> Result<Self, Error> {
        Ok(Self::parse(&install.read(ITEM_UPGRADES_PATH)?).unwrap_or_default())
    }

    /// The cost under `key` of `rarity`'s record; empty when it has none.
    #[must_use]
    pub fn cost(&self, rarity: i64, key: i64) -> &[Material] {
        let cost = self.costs.get(&rarity).and_then(|keys| keys.get(&key));
        cost.map_or(&[], Vec::as_slice)
    }
}

/// The materials of field `number`, a `MaterialCost`'s or a cost record's 0.
pub(super) fn materials(object: &Object<'_>, number: u64) -> Vec<Material> {
    let material = |material: &Object<'_>| Material {
        prefab: text(material, 0),
        count: int(material, 1).unwrap_or_default(),
    };
    objects(object, number).map(material).collect()
}
