//! Item carry limits: how many of an item a player may hold. The limits are the hub entry's
//! `ItemRestrictionService` rows (0x3C2 `ItemRestrictionData`, the same 25 `ItemLimit` rows in
//! every official entry, seen 10 na and 16 aw), which the client reads from the same entry.

use std::collections::BTreeMap;

use libretrv_store::market::ListingState;
use libretrv_store::{AccountId, Store, StoreError};

use crate::inventory::{ContainerKind, Inventory};

/// The privilege level from which an addition passes every limit (`FUN_14076a080`: staff).
pub const UNLIMITED_PRIVILEGE: i64 = 400;

/// One row's numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Row {
    /// f0: what a player holds without an expansion.
    limit: u32,
    /// f2: the most the expansions add, all together.
    most: u32,
}

/// An account's expansions, each item path (ASCII case folded) to what it adds to the item's
/// limit: its 0x3C4 f0.
pub type Expansions = BTreeMap<String, u32>;

/// The carry limits by item path, ASCII case folded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ItemLimits {
    by_path: BTreeMap<String, Row>,
}

impl ItemLimits {
    /// The limits of `rows`, each `(item path, f0, f2)`: a row without a limit (below 0) is left
    /// out, and the first row of a path is kept.
    #[must_use]
    pub fn new(rows: impl IntoIterator<Item = (String, i64, i64)>) -> Self {
        let mut by_path = BTreeMap::new();
        for (path, limit, most) in rows {
            if let Ok(limit) = u32::try_from(limit) {
                let most = u32::try_from(most).unwrap_or(0);
                let row = Row { limit, most };
                by_path.entry(path.to_ascii_lowercase()).or_insert(row);
            }
        }
        Self { by_path }
    }

    /// How many limits there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.by_path.len()
    }

    /// Whether there are none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_path.is_empty()
    }

    /// The limit of `prefab` before any expansion, f0; `None` for an item without one.
    #[must_use]
    pub fn limit(&self, prefab: &str) -> Option<u32> {
        self.row(prefab).map(|row| row.limit)
    }

    fn row(&self, prefab: &str) -> Option<&Row> {
        self.by_path.get(&prefab.to_ascii_lowercase())
    }

    /// How many more of `prefab` a player counting `held` may take, with `expansion` over its
    /// limit (`FUN_14076a170`); `None` for an item without a limit.
    #[must_use]
    pub fn room(&self, prefab: &str, held: u64, expansion: u32) -> Option<u64> {
        let limit = self.limit(prefab)?.saturating_add(expansion);
        Some(u64::from(limit).saturating_sub(held))
    }

    /// Whether a player counting `held` of `prefab`, with `expansion` over its limit, may take
    /// `adding` more (`FUN_14076a080`): within a positive limit, never under a limit of 0,
    /// always without one.
    #[must_use]
    pub fn admits(&self, prefab: &str, held: u64, adding: u64, expansion: u32) -> bool {
        match self
            .limit(prefab)
            .map(|limit| limit.saturating_add(expansion))
        {
            None => true,
            Some(0) => false,
            Some(limit) => held.saturating_add(adding) <= u64::from(limit),
        }
    }

    /// The expansion of `prefab` after a grant adds `adding` to `expansion`, stopping at its row's
    /// f2 (`FUN_140769ed0`); `None` for an item without a limit, which a grant leaves alone.
    #[must_use]
    pub fn expanded(&self, prefab: &str, expansion: u32, adding: u32) -> Option<u32> {
        let row = self.row(prefab)?;
        Some(expansion.saturating_add(adding).min(row.most))
    }
}

/// How many of `prefab` (ASCII case ignored) count in `inventory`: its stacks in every container
/// but the Deleted list.
#[must_use]
pub fn kept(inventory: &Inventory, prefab: &str) -> u64 {
    let same = |path: &str| path.eq_ignore_ascii_case(prefab);
    let items = inventory.items();
    let kept =
        items.filter(|(kind, _, slot)| *kind != ContainerKind::Deleted && same(&slot.item.prefab));
    kept.map(|(_, _, slot)| u64::from(slot.count)).sum()
}

/// How many of `prefab` (ASCII case ignored) count toward its limit for `account`, whose live
/// inventory is `inventory`: its stacks in every container but the Deleted list, and in its
/// listings not sold, which come back to it.
pub fn held(
    store: &mut Store,
    account: AccountId,
    inventory: &Inventory,
    prefab: &str,
) -> Result<u64, StoreError> {
    let same = |path: &str| path.eq_ignore_ascii_case(prefab);
    let kept = kept(inventory, prefab);
    let listings = store.market().of_seller(account)?;
    let listed = listings
        .iter()
        .filter(|l| l.state != ListingState::Sold && same(&l.prefab));
    let listed: u64 = listed.map(|listing| u64::from(listing.count)).sum();
    Ok(kept + listed)
}
