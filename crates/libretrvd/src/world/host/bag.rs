//! The bag's single report to the objectives.

use std::sync::Arc;
use std::time::Instant;

use libretrv_store::Store;
use libretrv_world::adventures::Event;
use libretrv_world::inventory::BagReport;
use libretrv_world::used_on_grant::{Use, use_of};
use libretrv_world::{ItemStack, SessionId};
use tracing::debug;

use super::WorldHost;

/// How many rounds of uses one report runs at most: what a use gives is reported and used in
/// the next (a box that gives a box), and no install item chains further.
const USE_ROUNDS: usize = 4;

/// Why a player's bag changed: what its objectives are told of it ([`WorldHost::bag_moved`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum BagCause {
    /// Play: what came `Gained`, what left `Consumed`.
    #[default]
    Play,
    /// An exchange: what came `Gained`, what it gave for it no use (the Loot Collector's yields
    /// for the items it took, a merchant's or the Marketplace's goods for their price).
    Exchanged,
    /// A move that is no play: nothing is told (the inventory's own requests, a trade, a chest's
    /// moves, a listing put up, taken down or claimed back, the Loot Collector's buy-back, an
    /// admin's grant).
    Moved,
}

impl WorldHost {
    /// Tells every player's objectives what reached or left its bag since the last report, as
    /// `cause` has it: the one place `Gained` and `Consumed` are raised.
    pub(crate) fn bag_moved(&mut self, store: &mut Store, cause: BagCause) {
        for _ in 0..USE_ROUNDS {
            let reports = self.registry.take_bag_reports();
            if reports.is_empty() {
                return;
            }
            if cause != BagCause::Moved {
                self.tell_moved(&reports, cause);
            }
            for (session, report) in reports {
                for stack in &report.used {
                    self.use_granted(store, session, stack);
                }
            }
        }
    }

    /// [`WorldHost::bag_moved`]'s telling of `reports` under `cause`.
    fn tell_moved(&mut self, reports: &[(SessionId, BagReport)], cause: BagCause) {
        let content = Arc::clone(self.registry.content());
        for (session, report) in reports {
            let session = *session;
            for (prefab, by) in &report.moved {
                let tags = (content.items.get(prefab)).map_or(&[][..], |item| &item.tags[..]);
                let Ok(came) = u64::try_from(*by) else {
                    if cause == BagCause::Play {
                        let count = by.saturating_neg();
                        let used = Event::Consumed {
                            prefab,
                            tags,
                            count,
                        };
                        self.adventure_event(session, &used);
                    }
                    continue;
                };
                // An admin's drop looted is no play; loot is told as loot.
                let unplayed = report.unplayed.get(prefab).copied().unwrap_or(0);
                let looted = report.looted.get(prefab).copied().unwrap_or(0);
                let looted = looted.min(came - unplayed);
                let given = came - unplayed - looted;
                let count = |n: u64| u32::try_from(n).unwrap_or(u32::MAX);
                let rarity = report.rarities.get(prefab).copied();
                if looted > 0 {
                    self.adventure_gained(session, (prefab, rarity), count(looted), true);
                }
                if given > 0 {
                    self.adventure_gained(session, (prefab, rarity), count(given), false);
                }
            }
        }
    }

    /// Uses `stack`, items used on grant that reached `session`'s player's bag and took no slot
    /// (`libretrv_world::used_on_grant`), each of it once: an adventure crystal's adventure held,
    /// a welcome-back crate opened, an unlocker's product given; the rest the world's use
    /// ([`libretrv_world::Registry::use_on_grant`]).
    fn use_granted(&mut self, store: &mut Store, session: SessionId, stack: &ItemStack) {
        let content = Arc::clone(self.registry.content());
        let Some(def) = content.items.get(&stack.prefab) else {
            return;
        };
        for _ in 0..stack.count {
            match use_of(&content, def) {
                Use::Adventure(source) => self.hold_granted(store, session, source),
                Use::Crate(pool) => self.open_granted_crate(store, session, pool),
                Use::Product(product) => self.give_granted_product(store, session, product),
                Use::Unserved(paths) => {
                    debug!(prefab = %def.path, ?paths, "an item used on grant trvd serves no use of");
                }
                Use::Pick(_) | Use::Ring | Use::Puts { .. } | Use::Gone => {
                    let events = self
                        .registry
                        .use_on_grant(session, &def.path, Instant::now());
                    self.route(events, None);
                }
            }
        }
    }

    /// Runs `request`, whose moves in the bags are `cause`'s: what moved before it is play, told
    /// first, then what it moved as `cause` has it ([`WorldHost::bag_moved`]).
    pub(crate) fn moved_by<T>(
        &mut self,
        cause: BagCause,
        request: impl FnOnce(&mut Self) -> T,
    ) -> T {
        self.tell_bag(BagCause::Play);
        let done = request(self);
        self.tell_bag(cause);
        done
    }

    /// [`WorldHost::moved_by`]'s report: told as `cause` has it, its items used on grant handed
    /// back to their bags' next report.
    fn tell_bag(&mut self, cause: BagCause) {
        let reports = self.registry.take_bag_reports();
        if cause != BagCause::Moved {
            self.tell_moved(&reports, cause);
        }
        for (session, report) in reports {
            if !report.used.is_empty() {
                self.registry.keep_used(session, report.used);
            }
        }
    }
}
