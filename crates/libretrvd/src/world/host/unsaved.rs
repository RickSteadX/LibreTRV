//! What a leave's writes left unsaved goes with the account's seat to the store thread's host
//! (`crate::world_threads`).
//!
//! A leave writes the player's inventory changes, class progress and quest record
//! (`quest_ledger`); a write that fails keeps them pending. Left on the world's thread, they would be retried there after the player joined
//! another world on another thread: the new world would load the store's older rows, and the
//! retry would later write the old rows over the new world's. So once the player has left a world
//! for good, its world hands what is still unsaved over ([`WorldHost::hand_over`]) to the store
//! thread's host, together with the account's seat ([`WorldHost::carry`]). That host writes them
//! at each flush and gives the seat back once all is written; the account's next join waits for
//! the seat, so it reads what was written. While the store keeps refusing, the account stays out
//! of the worlds.

use libretrv_store::{AccountId, Store};
use libretrv_world::{Progress, UnsavedItems};
use tracing::warn;

use super::WorldHost;
use crate::world_threads::SeatGuard;

/// What an account's writes left unsaved when its player left a world for good.
pub(crate) struct Unsaved {
    account: AccountId,
    items: Option<UnsavedItems>,
    /// Class progress by class wire number.
    progress: Vec<(u32, Progress)>,
    /// Its quest record (`quest_ledger`).
    quests: Option<libretrv_world::adventures::Adventurer>,
}

impl WorldHost {
    /// Takes what `account`'s writes left unsaved out of this host, for the store thread's host
    /// to write ([`WorldHost::carry`]); `None` when all is written or its player is still here.
    pub(crate) fn hand_over(&mut self, account: AccountId) -> Option<Unsaved> {
        if self.session_of_account(account).is_some() {
            return None;
        }
        let items = self.registry.take_unsaved_items(account);
        let classes: Vec<u32> = self.pending_classes(account).collect();
        let progress: Vec<(u32, Progress)> = classes
            .into_iter()
            .filter_map(|class| Some((class, self.progress_due.remove(&(account, class))?)))
            .collect();
        let quests = self.quests_due.remove(&account);
        (items.is_some() || !progress.is_empty() || quests.is_some()).then_some(Unsaved {
            account,
            items,
            progress,
            quests,
        })
    }

    /// Takes over `unsaved` with the account's `seat` (module docs): written at once, else at
    /// each flush, the seat held until all of it is written.
    pub(crate) fn carry(&mut self, store: &mut Store, unsaved: Unsaved, seat: Option<SeatGuard>) {
        let account = unsaved.account;
        if let Some(items) = unsaved.items {
            self.registry.carry_unsaved_items(account, items);
        }
        for (class, progress) in unsaved.progress {
            self.progress_due.insert((account, class), progress);
        }
        if let Some(quests) = unsaved.quests {
            self.quests_due.insert(account, quests);
        }
        if let Err(error) = self.registry.write_items(store, account) {
            warn!(%account, %error, "a player's inventory is still not stored; it waits out of the worlds");
        }
        self.write_progress(store, Some(account));
        self.checkpoint_quests(store, None);
        match seat {
            Some(seat) if self.holds_unsaved(account) => {
                self.held_seats.insert(account, seat);
            }
            _ => {}
        }
    }

    /// Gives back the seats of the accounts whose writes are all stored now (module docs).
    pub(super) fn release_seats(&mut self) {
        let written: Vec<AccountId> = (self.held_seats.keys())
            .filter(|account| !self.holds_unsaved(**account))
            .copied()
            .collect();
        for account in written {
            self.held_seats.remove(&account);
        }
    }

    /// Forgets every change of `account` not yet written, inventory, class progress and quests, and
    /// gives back its seat if this host held it: before an admin resets its profile, which they
    /// must not outlive. Returns whether there were any.
    pub(crate) fn discard_unsaved(&mut self, account: AccountId) -> bool {
        let items = self.registry.discard_unsaved_items(account);
        let classes: Vec<u32> = self.pending_classes(account).collect();
        for class in &classes {
            self.progress_due.remove(&(account, *class));
        }
        let quests = self.quests_due.remove(&account).is_some();
        self.held_seats.remove(&account);
        items || !classes.is_empty() || quests
    }

    /// Whether any of `account`'s changes waits for the store.
    fn holds_unsaved(&self, account: AccountId) -> bool {
        self.registry.holds_unsaved_items(account)
            || self.pending_classes(account).next().is_some()
            || self.quests_due.contains_key(&account)
    }

    /// The classes of `account` whose progress waits for the store, by wire number.
    pub(super) fn pending_classes(&self, account: AccountId) -> impl Iterator<Item = u32> + '_ {
        let range = (account, u32::MIN)..=(account, u32::MAX);
        self.progress_due.range(range).map(|((_, class), _)| *class)
    }
}
