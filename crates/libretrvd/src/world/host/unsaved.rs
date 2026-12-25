//! What a leave's writes left unsaved goes with the account's seat to the store thread's host
//! (`crate::world_threads`).

use libretrv_store::{AccountId, Store};
use libretrv_world::{Progress, UnsavedCornerstones, UnsavedItems};
use tracing::warn;

use super::WorldHost;
use crate::world_threads::SeatGuard;

/// What an account's writes left unsaved when its player left a world for good.
pub(crate) struct Unsaved {
    account: AccountId,
    items: Option<UnsavedItems>,
    cornerstones: Option<UnsavedCornerstones>,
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
        let cornerstones = self.registry.take_unsaved_cornerstones(account);
        let classes: Vec<u32> = self.pending_classes(account).collect();
        let progress: Vec<(u32, Progress)> = classes
            .into_iter()
            .filter_map(|class| Some((class, self.progress_due.remove(&(account, class))?)))
            .collect();
        let quests = self.quests_due.remove(&account);
        let written = items.is_none() && cornerstones.is_none();
        (!written || !progress.is_empty() || quests.is_some()).then_some(Unsaved {
            account,
            items,
            cornerstones,
            progress,
            quests,
        })
    }

    /// Takes over `unsaved` with the account's `seat`: written at once, else at
    /// each flush, the seat held until all of it is written.
    pub(crate) fn carry(&mut self, store: &mut Store, unsaved: Unsaved, seat: Option<SeatGuard>) {
        let account = unsaved.account;
        if let Some(items) = unsaved.items {
            self.registry.carry_unsaved_items(account, items);
        }
        if let Some(cornerstones) = unsaved.cornerstones {
            (self.registry).carry_unsaved_cornerstones(store, account, cornerstones);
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

    /// Gives back the seats of the accounts whose writes are all stored now.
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
    /// must not outlive. The reset leaves its cornerstones, so a save of one still waits, with the
    /// seat. Returns whether there were any.
    pub(crate) fn discard_unsaved(&mut self, account: AccountId) -> bool {
        let items = self.registry.discard_unsaved_items(account);
        let classes: Vec<u32> = self.pending_classes(account).collect();
        for class in &classes {
            self.progress_due.remove(&(account, *class));
        }
        let quests = self.quests_due.remove(&account).is_some();
        self.release_seats();
        items || !classes.is_empty() || quests
    }

    /// Forgets `account`'s cornerstone saves not yet written, and gives back the seat they held:
    /// before an admin erases the account.
    pub(crate) fn discard_cornerstones(&mut self, account: AccountId) {
        self.registry.take_unsaved_cornerstones(account);
        self.release_seats();
    }

    /// Whether any of `account`'s changes waits for the store.
    fn holds_unsaved(&self, account: AccountId) -> bool {
        self.registry.holds_unsaved_items(account)
            || self.registry.holds_unsaved_cornerstones(account)
            || self.pending_classes(account).next().is_some()
            || self.quests_due.contains_key(&account)
    }

    /// The classes of `account` whose progress waits for the store, by wire number.
    pub(super) fn pending_classes(&self, account: AccountId) -> impl Iterator<Item = u32> + '_ {
        let range = (account, u32::MIN)..=(account, u32::MAX);
        self.progress_due.range(range).map(|((_, class), _)| *class)
    }
}
