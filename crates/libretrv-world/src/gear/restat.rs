//! The admin's restat of stored gear (`gear.restat`, the owner's decision D10 of backlog 2).
//!
//! New pieces from Radiant up roll data/gear_values.yaml's official values, but pieces stored
//! before those rows keep trvd's old ones, a quarter (hats) to about a thirty-fifth (Mystic rings)
//! of a new piece's. The restat raises each such roll to its row ([`GearData::raise_to_rows`]) in
//! every store of items: the players' containers and the community and club chests (the
//! Marketplace lists no gear, the trade rules lock it). A dry run reports what would change and
//! writes nothing; the run writes every change in one transaction, audited.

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
    /// Its prefab.
    pub prefab: String,
    /// Its rarity.
    pub rarity: i64,
    /// Each stat it gives, before and after: its stat, operation and the two amounts.
    pub stats: Vec<(i64, i64, f32, f32)>,
}

/// Raises every stored piece from Radiant up whose rolls lie below their rows (module docs), or
/// with `apply` false only finds them. `items` names each piece's item type, `tiers` settles a row
/// stored in an older form first, and `tuning` gives a raised roll its 5-star value. Returns the
/// pieces.
///
/// # Errors
///
/// The store's; nothing is written then.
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
