//! The bag's one report to the objectives (C3 of the quest framework,
//! target/agents/notes/quests2/plan.md): every add to and removal from a player's bag, whatever
//! made it, is read from the bag itself ([`libretrv_world::inventory::BagReport`]) and told to its
//! objectives here, with its cause ([`BagCause`]). No system raises `Gained` or `Consumed` of its
//! own, so a new way to fill or empty a bag is counted the moment it exists.
//!
//! The store thread reports after each job, movement tick and think with [`BagCause::Play`]; a
//! request whose moves are no play runs under its own cause ([`WorldHost::moved_by`]): the
//! inventory's own requests (moves, a trash), a trade, a chest's moves, the Marketplace's
//! listings, the Loot Collector, a merchant's sale, an admin's grant; and so do the clocks that
//! take items (a decay). A claim's or a purchase's give runs under its own cause too
//! (`WorldHost::grant_inner`), so that an adventure's completion counts its claim's items toward
//! the step held after it (`WorldHost::items_acquired`).
//!
//! What play counts (ours, from the install's objectives: FACT their `itemconsumed` targets are
//! placeables, keys, boxes, unlockers, recipes, eggs, reliquaries, lures, bombs and the Lesser Gem's
//! unequip cost; their `itemLooted` targets mined ore, harvests and chest drops):
//! - what came is `Gained`, loot where libretrv-world marked it so (a drop picked up or credited,
//!   [`libretrv_world::inventory::Inventory::mark_looted`]), else a give (a claim, a purchase, a
//!   craft's results, a box's contents);
//! - what left is `Consumed`: an item used, opened, unlocked, placed, thrown or put in a station
//!   (the Reliquary Revealer, the Egg Incubator), a cost a use took (a box's key, a vault key, the
//!   gem unequip's powder), a craft's or a forge's materials.

use std::sync::Arc;

use libretrv_world::adventures::Event;

use super::WorldHost;

/// Why a player's bag changed: what its objectives are told of it ([`WorldHost::bag_moved`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum BagCause {
    /// Play (module docs): what came `Gained`, what left `Consumed`.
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
    /// `cause` has it (module docs): the one place `Gained` and `Consumed` are raised.
    pub(crate) fn bag_moved(&mut self, cause: BagCause) {
        let reports = self.registry.take_bag_reports();
        if cause == BagCause::Moved {
            return;
        }
        let content = Arc::clone(self.registry.content());
        for (session, report) in reports {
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
                if looted > 0 {
                    self.adventure_gained(session, prefab, count(looted), true);
                }
                if given > 0 {
                    self.items_acquired(session, &[(prefab.clone(), count(given))]);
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
        self.bag_moved(BagCause::Play);
        let done = request(self);
        self.bag_moved(cause);
        done
    }
}
