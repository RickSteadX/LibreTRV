//! The admin's restat of stored gear (`gear.restat`).

use libretrv_content::tables::{GemTiers, ItemCatalog};
use libretrv_store::{Actor, ItemHolder, Store, StoreError};

use crate::data::Gear;
use crate::events::EntityIds;
use crate::inventory::{GearData, ItemData, row_data, row_item};

/// The audit action of a restat that wrote.
pub const RESTAT_ACTION: &str = "gear.restat";

/// A stored piece the restat raised, or would raise.
#[derive(Clone, Debug, PartialEq)]
pub struct Restatted {
    /// Whose storage it lies in.
    pub holder: ItemHolder,
    /// Its slot there.
    pub slot: u32,
    pub prefab: String,
    pub rarity: i64,
    /// Each stat it gives, before and after: its stat, operation and the two amounts.
    pub stats: Vec<(i64, i64, f32, f32)>,
}

/// Raises every stored piece from Radiant up whose rolls lie below their rows, or
/// with `apply` false only finds them.
pub fn restat_stored(
    store: &mut Store,
    (items, tiers, tuning): (&ItemCatalog, &GemTiers, &Gear),
    actor: Actor,
    apply: bool,
) -> Result<Vec<Restatted>, StoreError> {
    let ids = EntityIds::new(1);
    let mut found = Vec::new();
    let raised = store
        .items()
        .rewrite_data(actor, RESTAT_ACTION, apply, |stored| {
            let item_type = items.get(&stored.prefab)?.item_type;
            let (mut item, trashed) = row_item(&stored.prefab, Some(&stored.data), &ids)?;
            item.data.settle(tiers);
            let ItemData::Gear(gear) = &mut item.data else {
                return None;
            };
            let before = gear.clone();
            if !gear.raise_to_rows(item_type, tuning) {
                return None;
            }
            let piece = Restatted {
                holder: stored.holder,
                slot: stored.slot,
                prefab: stored.prefab.clone(),
                rarity: gear.rarity,
                stats: amounts(&before, gear),
            };
            let data = row_data(&item, trashed).flatten()?;
            found.push(piece);
            Some(data)
        })?;
    debug_assert_eq!(raised.len(), found.len());
    Ok(found)
}

/// Each stat of `after`, with its amount in `before` (0 when it had none) and in `after`.
fn amounts(before: &GearData, after: &GearData) -> Vec<(i64, i64, f32, f32)> {
    (after.stats.iter())
        .map(|stat| {
            let old = (before.stats.iter())
                .find(|old| (old.stat, old.op) == (stat.stat, stat.op))
                .map_or(0.0, |old| old.amount);
            (stat.stat, stat.op, old, stat.amount)
        })
        .collect()
}
