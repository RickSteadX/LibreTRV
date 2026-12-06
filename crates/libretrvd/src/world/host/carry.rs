//! Carry limit expansions (`libretrv_world::item_limits`): what each account's grants of
//! `KGrantType` 29, ItemLimitExpansion, added to an item's carry limit. A Mana Maximizer's use is
//! one: its product (data/store.yaml's `limits:`) adds 100 or 1,000 to the wild mana's 1,000, up
//! to the hub entry row's most, 99,000 more (FACT `FUN_140769ed0`; OBSERVED the row).
//!
//! The expansions are kept with the account ([`EXPANSIONS_KEY`], in the grant's own commit), told
//! to the world at its join and at each change, and shown in its own 0x3C4 f0
//! (`protocol::item_expansions_body`), at the entry and as an update after the grant.

use libretrv_store::{AccountId, Store};
use libretrv_world::item_limits::Expansions;
use libretrv_world::{EntityId, SessionId};
use tracing::warn;

use super::{Delivery, WorldHost};
use crate::protocol;

/// The profile key of an account's expansions, item path to amount.
pub(super) const EXPANSIONS_KEY: &str = "item_expansions";

impl WorldHost {
    /// The world learns `account`'s expansions at its join.
    pub(super) fn join_expansions(&mut self, store: &mut Store, account: AccountId) {
        let expansions: Expansions = self.stored_extra(store, account, EXPANSIONS_KEY);
        self.registry.set_expansions(account, expansions);
    }

    /// `account`'s expansions once a grant adds `adding`, each item path's amount, each stopping
    /// at its row's most (`ItemLimits::expanded`); `None` when none changes (an item without a
    /// limit, or one at its most).
    pub(super) fn expanded<'a>(
        &self,
        store: &mut Store,
        account: AccountId,
        adding: impl IntoIterator<Item = (&'a str, u32)>,
    ) -> Option<Expansions> {
        let mut expansions: Expansions = self.stored_extra(store, account, EXPANSIONS_KEY);
        let limits = self.registry.item_limits();
        let mut changed = false;
        for (path, amount) in adding {
            let path = path.to_ascii_lowercase();
            let had = expansions.get(&path).copied().unwrap_or(0);
            if let Some(now) = limits.expanded(&path, had, amount)
                && now != had
            {
                expansions.insert(path, now);
                changed = true;
            }
        }
        changed.then_some(expansions)
    }

    /// After a grant's commit kept `account`'s `expansions`: the world's, and the own 0x3C4 of
    /// its player in a world, `shown`.
    pub(super) fn expansions_changed(
        &mut self,
        account: AccountId,
        expansions: Expansions,
        shown: Option<(SessionId, EntityId)>,
    ) {
        if let Some((session, entity)) = shown {
            match protocol::item_expansions_update(entity.0, &expansions) {
                Ok(update) => self.deliver_frame(session, vec![update], Delivery::Reliable),
                Err(error) => warn!(%error, "a carry limit expansion's update did not build"),
            }
        }
        self.registry.set_expansions(account, expansions);
    }
}
