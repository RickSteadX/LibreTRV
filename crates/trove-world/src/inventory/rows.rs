//! An inventory as the store keeps it (`trove_store::items`): a row per filled slot, naming its
//! container by registry index and its slot by number (a gem slot by the client's gem slot id),
//! and the quick slots under [`QUICK_SLOTS_KEY`] of the profile's `extra`. A row of the Deleted
//! list keeps, besides its item's data, when the item came and why (`{"item": …, "trashed":
//! {"at": …, "reason": …}}`), which decides what a full list gives up, as a row keeps its item's
//! lock (`"locked"`, [`Item::locked`]) and decay statuses (`"decay"`, [`Item::decay`]). Entity ids
//! are not kept: loaded items take new ones.

use serde_json::{Map, Value};
use trove_store::ItemRow;

use super::container::{ContainerKind, Trashed};
use super::item::{Item, ItemData, Slot};
use super::slots::{GEM_SLOTS, QuickSlotMode, gem_slot, gem_slot_id};
use super::{Inventory, InventoryUpdate};
use crate::events::EntityIds;

/// The key of `profile_meta`'s `extra` under which the quick slots are kept: an object from each
/// mode's number, as text, to its global slots.
pub const QUICK_SLOTS_KEY: &str = "quick_slots";

/// The keys of a row that keeps more than its item's data, any of them: the data then under
/// `item`.
const WRAPPED: [&str; 4] = ["item", "locked", "trashed", "decay"];

/// Why a stored row was left out of an inventory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum RowRefusal {
    /// It names a container the inventory does not have.
    #[error("a container the inventory does not have")]
    NoContainer,
    /// Its slot lies past the container's size.
    #[error("a slot past the container's size")]
    PastCapacity,
    /// Its data does not read as an item's.
    #[error("item data that does not read")]
    BadData,
}

/// The slot number the store keeps for local slot `at` of `kind`: for the gem inventory the gem
/// slot's id, `class × 0x10000 + index` ([`gem_slot_id`]), else `at`.
#[must_use]
pub fn stored_slot(kind: ContainerKind, at: usize) -> Option<u32> {
    let stored = if kind == ContainerKind::Gems {
        gem_slot_id(at / GEM_SLOTS, at % GEM_SLOTS)?
    } else {
        i64::try_from(at).ok()?
    };
    u32::try_from(stored).ok()
}

/// The local slot of the stored slot number `stored` of `kind` ([`stored_slot`]).
#[must_use]
pub fn local_slot(kind: ContainerKind, stored: u32) -> Option<usize> {
    if kind == ContainerKind::Gems {
        gem_slot((stored >> 16) as usize, (stored & 0xFFFF) as usize)
    } else {
        usize::try_from(stored).ok()
    }
}

/// The row of the filled slot `at` of `kind`, with `trashed`, the Deleted list's note of it.
#[must_use]
pub fn row_of(
    kind: ContainerKind,
    at: usize,
    slot: &Slot,
    trashed: Option<Trashed>,
) -> Option<ItemRow> {
    Some(ItemRow {
        container: kind.index(),
        slot: stored_slot(kind, at)?,
        prefab: slot.item.prefab.clone(),
        count: slot.count,
        data: row_data(&slot.item, trashed)?,
    })
}

/// What a row keeps of `item` beside its prefab, with `trashed`, the Deleted list's note of it
/// (module docs): its data, none for a plain item, or the wrapped form when it keeps more; `None`
/// when a note or a status does not become JSON.
pub(crate) fn row_data(item: &Item, trashed: Option<Trashed>) -> Option<Option<Value>> {
    let data = match &item.data {
        ItemData::Plain => None,
        // Item data holds no map with keys other than text, so it always becomes JSON.
        data => serde_json::to_value(data).ok(),
    };
    let decay = &item.decay;
    Some(match (trashed, item.locked) {
        (None, None) if decay.is_empty() => data,
        (trashed, locked) => {
            let mut row = Map::new();
            if let Some(data) = data {
                row.insert("item".to_owned(), data);
            }
            if let Some(locked) = locked {
                row.insert("locked".to_owned(), Value::Bool(locked));
            }
            if let Some(note) = trashed {
                row.insert("trashed".to_owned(), serde_json::to_value(note).ok()?);
            }
            if !decay.is_empty() {
                row.insert("decay".to_owned(), serde_json::to_value(decay).ok()?);
            }
            Some(Value::Object(row))
        }
    })
}

/// The item a row of `prefab` keeps in `data` ([`row_data`]), under a new id from `ids`, and the
/// Deleted list's note of it; `None` when its data does not read.
pub(crate) fn row_item(
    prefab: &str,
    data: Option<&Value>,
    ids: &EntityIds,
) -> Option<(Item, Option<Trashed>)> {
    fn read<T: serde::de::DeserializeOwned>(value: &Value) -> Option<T> {
        serde_json::from_value(value.clone()).ok()
    }
    let wrapped = |value: &Value| WRAPPED.iter().any(|key| value.get(key).is_some());
    let (data, trashed, locked, decay) = match data {
        None => (Some(ItemData::Plain), None, None, None),
        Some(value) if wrapped(value) => (
            value.get("item").map_or(Some(ItemData::Plain), read),
            value.get("trashed").and_then(read),
            value.get("locked").and_then(Value::as_bool),
            value.get("decay").and_then(read),
        ),
        Some(value) => (read(value), None, None, None),
    };
    let data = data?;
    let item = Item {
        id: ids.next(),
        prefab: prefab.to_owned(),
        data,
        locked,
        decay: decay.unwrap_or_default(),
    };
    Some((item, trashed))
}

impl Inventory {
    /// Puts the store's rows into this inventory, each item under a new id from `ids`, over what
    /// its slot held. A row for a container the inventory lacks, a slot past its container's
    /// size or data that does not read is left out and returned with the reason; it stays in the
    /// store.
    pub fn fill(&mut self, rows: Vec<ItemRow>, ids: &EntityIds) -> Vec<(ItemRow, RowRefusal)> {
        let mut refused = Vec::new();
        for row in rows {
            let Some(kind) = ContainerKind::from_index(row.container) else {
                refused.push((row, RowRefusal::NoContainer));
                continue;
            };
            let Some(container) = self.container_mut(kind) else {
                refused.push((row, RowRefusal::NoContainer));
                continue;
            };
            let Some(at) = local_slot(kind, row.slot).filter(|&at| container.valid(at)) else {
                refused.push((row, RowRefusal::PastCapacity));
                continue;
            };
            let Some((item, trashed)) = row_item(&row.prefab, row.data.as_ref(), ids) else {
                refused.push((row, RowRefusal::BadData));
                continue;
            };
            let count = row.count;
            container.put(at, Some(Slot { item, count }));
            if let Some(note) = trashed {
                container.note_trashed(at, note);
            }
        }
        refused
    }

    /// The quick slots as the profile's `extra` keeps them under [`QUICK_SLOTS_KEY`].
    #[must_use]
    pub fn quick_slots_json(&self) -> Value {
        let modes: Map<String, Value> = QuickSlotMode::ALL
            .into_iter()
            .map(|mode| {
                let slots = self.quick_slots().of(mode).iter().copied().map(Value::from);
                (mode.number().to_string(), Value::Array(slots.collect()))
            })
            .collect();
        Value::Object(modes)
    }

    /// Sets the quick slots from what the profile's `extra` keeps under [`QUICK_SLOTS_KEY`]; an
    /// index that is not a number, or past its mode's, is left as it is.
    pub fn read_quick_slots(&mut self, value: &Value) {
        let Some(modes) = value.as_object() else {
            return;
        };
        for (number, slots) in modes {
            let Some(mode) = number.parse().ok().and_then(QuickSlotMode::from_number) else {
                continue;
            };
            for (index, global) in slots.as_array().into_iter().flatten().enumerate() {
                if let Some(global) = global.as_i64() {
                    self.quick_slots_mut().set(mode, index, global);
                }
            }
        }
    }
}

impl InventoryUpdate {
    /// The store writes of this update: the row of each slot it filled, and each slot it emptied
    /// as `(container, slot)`.
    #[must_use]
    pub fn rows(&self) -> (Vec<ItemRow>, Vec<(u32, u32)>) {
        let mut filled = Vec::new();
        let mut emptied = Vec::new();
        for change in &self.changes {
            for (at, slot) in &change.slots {
                match slot {
                    Some(slot) => {
                        let trashed = change
                            .trashed
                            .iter()
                            .find(|(noted, _)| noted == at)
                            .map(|(_, note)| *note);
                        filled.extend(row_of(change.container, *at, slot, trashed));
                    }
                    None => emptied.extend(
                        stored_slot(change.container, *at)
                            .map(|stored| (change.container.index(), stored)),
                    ),
                }
            }
        }
        (filled, emptied)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use trove_content::tables::{Modifier, StatRoll};

    use super::*;
    use crate::events::EntityId;
    use crate::inventory::{Container, GearData};

    fn gear() -> ItemData {
        ItemData::Gear(GearData {
            rarity: 13,
            level: 2,
            secondaries: 0,
            rolls: vec![StatRoll {
                stat: 22,
                op: 1,
                boosts: 1,
                value: 31.5,
                top: 40.0,
            }],
            stats: vec![Modifier {
                stat: 22,
                op: 1,
                amount: 31.5,
                label: String::new(),
                flags: 3,
                depth_factor: 0.0,
                depth_mode: 0,
                added: 0.0,
            }],
            look: None,
            ..GearData::default()
        })
    }

    #[test]
    fn rows_name_gem_slots_by_the_clients_id() {
        assert_eq!(
            stored_slot(ContainerKind::Gems, 2 * GEM_SLOTS + 5),
            Some(0x2_0005)
        );
        assert_eq!(
            local_slot(ContainerKind::Gems, 0x2_0005),
            Some(2 * GEM_SLOTS + 5)
        );
        assert_eq!(
            local_slot(ContainerKind::Gems, 0x2_000C),
            None,
            "past the class's twelve"
        );
        assert_eq!(stored_slot(ContainerKind::Adventure, 149), Some(149));
        assert_eq!(local_slot(ContainerKind::Adventure, 149), Some(149));
    }

    #[test]
    fn an_inventory_goes_into_rows_and_back() {
        let ids = EntityIds::new(10);
        let mut inventory = Inventory::new();
        let bag = inventory.container_mut(ContainerKind::Adventure).unwrap();
        let held = |prefab: &str, count, data| Slot {
            item: Item {
                id: EntityId(1),
                prefab: prefab.into(),
                data,
                locked: None,
                decay: Vec::new(),
            },
            count,
        };
        bag.put(3, Some(held("equipment/zq_hat", 1, gear())));
        bag.put(7, Some(held("item/zq_potion", 40, ItemData::Plain)));
        inventory.container_mut(ContainerKind::Gems).unwrap().put(
            GEM_SLOTS + 2,
            Some(held("item/gem/zq_gem", 1, ItemData::Plain)),
        );
        // A piece of gear in the Deleted list, with when it came and why.
        let note = Trashed {
            at: 1_000_000,
            reason: 2,
        };
        let deleted = inventory.container_mut(ContainerKind::Deleted).unwrap();
        deleted.put(4, Some(held("equipment/zq_sword", 1, gear())));
        deleted.note_trashed(4, note);
        let rows: Vec<ItemRow> = inventory
            .items()
            .filter_map(|(kind, at, slot)| {
                let trashed = inventory.container(kind).and_then(|c| c.trashed(at));
                row_of(kind, at, slot, trashed)
            })
            .collect();
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].data.as_ref().unwrap()["gear"]["rarity"], json!(13));
        assert_eq!(rows[1].data, None);
        assert_eq!((rows[2].container, rows[2].slot), (364, 0x1_0002));
        let kept = rows[3].data.as_ref().unwrap();
        assert_eq!(rows[3].container, 341);
        assert_eq!(kept["item"]["gear"]["rarity"], json!(13));
        assert_eq!(kept["trashed"], json!({"at": 1_000_000, "reason": 2}));
        let mut loaded = Inventory::new();
        assert!(loaded.fill(rows, &ids).is_empty());
        assert_eq!(
            loaded.container(ContainerKind::Deleted).unwrap().trashed(4),
            Some(note)
        );
        // The same items in the same slots, under new ids.
        let held: Vec<_> = loaded
            .items()
            .map(|(kind, at, slot)| {
                (
                    kind,
                    at,
                    slot.item.prefab.clone(),
                    slot.count,
                    slot.item.data.clone(),
                )
            })
            .collect();
        let before: Vec<_> = inventory
            .items()
            .map(|(kind, at, slot)| {
                (
                    kind,
                    at,
                    slot.item.prefab.clone(),
                    slot.count,
                    slot.item.data.clone(),
                )
            })
            .collect();
        assert_eq!(held, before);
        assert!(loaded.items().all(|(_, _, slot)| slot.item.id.0 >= 10));
    }

    #[test]
    fn rows_the_layout_does_not_take_are_refused() {
        let ids = EntityIds::new(10);
        let row = |container, slot, data| ItemRow {
            container,
            slot,
            prefab: "item/zq_potion".into(),
            count: 1,
            data,
        };
        let mut small = Inventory::empty().with(Container::new(ContainerKind::Adventure, 45));
        let refused = small.fill(
            vec![
                row(203, 44, None),
                row(203, 45, None),
                row(201, 0, None),
                row(999, 0, None),
                row(203, 1, Some(json!({ "gear": "not gear" }))),
            ],
            &ids,
        );
        let reasons: Vec<RowRefusal> = refused.iter().map(|(_, reason)| *reason).collect();
        assert_eq!(
            reasons,
            [
                RowRefusal::PastCapacity,
                RowRefusal::NoContainer,
                RowRefusal::NoContainer,
                RowRefusal::BadData
            ]
        );
        assert_eq!(small.count_of("item/zq_potion"), 1);
    }

    #[test]
    fn quick_slots_go_into_the_profile_and_back() {
        let mut inventory = Inventory::new();
        inventory
            .quick_slots_mut()
            .set(QuickSlotMode::Build, 3, 205);
        inventory
            .quick_slots_mut()
            .set(QuickSlotMode::Adventure, 1, 12);
        let value = inventory.quick_slots_json();
        assert_eq!(value["1"][3], json!(205));
        assert_eq!(value["2"], json!([]));
        let mut loaded = Inventory::new();
        loaded.read_quick_slots(&value);
        assert_eq!(loaded.quick_slots(), inventory.quick_slots());
        // Nonsense is left alone.
        loaded.read_quick_slots(&json!({ "9": [1], "x": [1], "0": ["a", 4, 5] }));
        assert_eq!(loaded.quick_slots().of(QuickSlotMode::Adventure), [-1, 4]);
    }
}
