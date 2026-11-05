//! What a slot holds: an item entity and its count.

use serde::{Deserialize, Serialize};
use trove_content::tables::{Appearance, Modifier, StatRoll};

use crate::events::EntityId;
use crate::gear::LEVEL_MAX;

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
#[allow(clippy::large_enum_variant)] // a player's few hundred slots: the size costs little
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
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GearData {
    /// Its rarity, 0x62 field 9 (`trove_content::tables::item_rarity`).
    pub rarity: i64,
    /// Its level, 0x100 field 7.
    pub level: i64,
    /// How many secondary stats it has, 0x100 field 3 (`crate::gear::make`), which
    /// [`ItemData::settle`] counts for rows stored before it was kept.
    #[serde(default)]
    pub secondaries: i64,
    /// Its rolled stats, 0x100 field 8, each with its 0-star and 5-star values
    /// ([`GearData::restat`]).
    pub rolls: Vec<StatRoll>,
    /// The modifiers it gives while equipped, 0x82 field 1.
    pub stats: Vec<Modifier>,
    /// The look it was made with, 0x1BA field 0, when it is not its prefab's.
    pub look: Option<Appearance>,
    /// 1 for the official form of `rolls`; 0 in rows stored before it, whose values were the
    /// amounts at the piece's level ([`ItemData::settle`]).
    #[serde(default)]
    pub form: u8,
    /// Its own 0x100 field 1, added to its rarity's level requirement; `None` for its prefab's.
    #[serde(default)]
    pub level_requirement: Option<i64>,
    /// Its own 0x100 field 9, the particles of its aura; `None` for its prefab's.
    #[serde(default)]
    pub effects: Option<String>,
    /// Its own 0x100 field 10, its aura's collectable; `None` for its prefab's.
    #[serde(default)]
    pub aura: Option<String>,
}

/// The value a level added to a roll of gear stored before the official form: a tenth of its
/// 0-star value (troved's rule then, a value at level L its 0-star value × (10 + L)/10).
const LEGACY_LEVEL_GAIN: f64 = 0.1;

impl ItemData {
    /// Puts values stored in an older form into the current one, keeping every amount: the
    /// store's loads run it on each item they read. A piece's secondaries are its rolls after the
    /// leading ones, which rows stored before they were kept count as 0. A piece stored before
    /// the official form held as each roll's value its amount at the piece's level L: its 0-star
    /// value is value × 10/(10 + L) and its 5-star value value × 15/(10 + L), its stats staying
    /// as stored.
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)] // levels 0 to 5, f32s
    pub fn settle(&mut self) {
        let Self::Gear(gear) = self else {
            return;
        };
        gear.secondaries = i64::try_from(gear.rolls.len() - gear.leading()).unwrap_or_default();
        if gear.form == 0 {
            let at_level = 1.0 + gear.level.clamp(0, LEVEL_MAX) as f64 * LEGACY_LEVEL_GAIN;
            let at_top = 1.0 + LEVEL_MAX as f64 * LEGACY_LEVEL_GAIN;
            for roll in &mut gear.rolls {
                let value = f64::from(roll.value);
                roll.value = (value / at_level) as f32;
                roll.top = (value * at_top / at_level) as f32;
            }
            gear.form = 1;
        }
    }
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
