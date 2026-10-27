//! What a slot holds: an item entity and its count.

use serde::{Deserialize, Serialize};
use trove_content::tables::{Appearance, Modifier, StatRoll};

use crate::events::EntityId;

/// An item a player holds: an entity of its own, made from its prefab with its own values
/// (docs/research/gear-inventory.md section 2.2). It keeps its id while it stays in its container;
/// a move to another container, a split and a pick-up make a new one (section 3.1).
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Its entity id, from the registry's counter ([`crate::EntityIds`]).
    pub id: EntityId,
    /// Its prefab path, relative to `prefabs/` and without the extension, as the item catalog
    /// names it ([`trove_content::tables::ItemCatalog`]).
    pub prefab: String,
    /// What it holds beyond its prefab's values.
    pub data: ItemData,
}

impl Item {
    /// Whether `other` is the same item, so that their stacks may merge: the same prefab, not
    /// empty, as the client compares them (FACT, `FUN_140768410`), and the same values.
    #[must_use]
    pub fn same_as(&self, prefab: &str, data: &ItemData) -> bool {
        !self.prefab.is_empty() && self.prefab == prefab && self.data == *data
    }

    /// The same item under the id `id`: the clone a move between containers or a split makes
    /// (FACT, `FUN_1408c5e00`).
    #[must_use]
    pub fn clone_as(&self, id: EntityId) -> Self {
        Self { id, ..self.clone() }
    }
}

/// What an item holds beyond its prefab's values. The store keeps it as JSON, `{"gear": ...}` or
/// `{"gem": ...}` (`super::Inventory::fill`), a plain item as nothing.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemData {
    /// Nothing: blocks, materials, consumables, collectables and every prefab's own gear.
    #[default]
    Plain,
    /// A piece of gear made with rolls of its own.
    Gear(GearData),
    /// A gem with rolls of its own.
    Gem(GemData),
}

/// A rolled piece of gear (docs/research/gear-items.md section 2.1).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GearData {
    /// Its rarity, 0x62 field 9 (`trove_content::tables::item_rarity`).
    pub rarity: i64,
    /// Its level, 0x100 field 7.
    pub level: i64,
    /// How many secondary stats it has, 0x100 field 3 (`crate::gear::make`); 0 in rows stored
    /// before it was kept.
    #[serde(default)]
    pub secondaries: i64,
    /// Its rolled stats, 0x100 field 8.
    pub rolls: Vec<StatRoll>,
    /// The modifiers it gives while equipped, 0x82 field 1.
    pub stats: Vec<Modifier>,
    /// The look it was made with, 0x1BA field 0, when it is not its prefab's.
    pub look: Option<Appearance>,
}

/// A rolled gem (docs/research/gear-items.md section 5.2).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GemData {
    /// Its tier, 0x2D2 field 0.
    pub tier: i64,
    /// Its level, from 1 to its tier's highest, 0x2D2 field 4
    /// (`trove_content::tables::GemTiers`).
    pub level: i64,
    /// The modifiers it gives while socketed, 0x82 field 1.
    pub stats: Vec<Modifier>,
    /// How many level steps each of `stats` took (`crate::gems::make`), 0x2D2 field 5's boosts;
    /// none in rows stored before they were kept.
    #[serde(default)]
    pub steps: Vec<i64>,
}

/// A filled slot: an item and how many of it, at least 1 (FACT, `{f0: the item, f1: count}`,
/// docs/research/gear-inventory.md section 2.2).
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    /// The item.
    pub item: Item,
    /// How many.
    pub count: u32,
}
