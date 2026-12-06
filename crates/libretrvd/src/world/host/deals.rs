//! A player's store books and its purchases, by one clock, the registry's wall clock: its books
//! ([`WorldHost::product_list`]), its Deals tab's list from the deals the store keeps for it
//! ([`DEALS_KEY`]), rolled when it looks ([`WorldHost::deals`]); a purchase of what its books list,
//! a deal's claim marked in the purchase's commit ([`WorldHost::buy`]) at its price then, a sale's
//! ([`crate::world::content::Sales`]); the flash deal its own 0xA6 f14 shows while it is live
//! ([`WorldHost::tell_flash`]); and `HandleMTXScheduledEvent` when the books change
//! ([`WorldHost::tell_store`]).

use std::time::Instant;

use bytes::Bytes;
use libretrv_codec::RawMessage;
use libretrv_store::{AccountId, Store};
use libretrv_world::SessionId;
use tracing::warn;

use super::{Delivery, WorldHost};
use crate::protocol;
use crate::world::content::{Catalog, Cost, DEALS, DealView, Deals, PurchaseRefusal};
use crate::world::shop::{self, Bought, Request};

/// The key of `profile_meta`'s `extra` under which trvd keeps a player's deals ([`Deals`]).
pub(crate) const DEALS_KEY: &str = "deals";

impl WorldHost {
    /// The answer to `session`'s player, of entity `own` and account `account`, asking at `now`
    /// for the book of `tab`: its own Deals tab ([`WorldHost::deals`]) or the catalogue's
    /// ([`shop::answer`]).
    pub(crate) fn product_list(
        &mut self,
        store: &mut Store,
        (session, own, account): (SessionId, u64, AccountId),
        tab: Bytes,
        now: Instant,
    ) -> Option<Vec<RawMessage>> {
        if tab.as_ref() == DEALS.as_bytes() {
            return self.deals(store, session, now);
        }
        let catalog = self.catalog.as_deref()?;
        let list = Request::ProductList { category: tab };
        let wall = self.registry.wall_ms(now);
        Some(shop::answer(&list, catalog, own, account, wall))
    }

    /// The answer to `session`'s player's `RequestProductList` of the Deals tab at `now`: in one
    /// frame `HandleDealsExpirations`, then the book of what its list holds then; `None` for a
    /// player in no world.
    pub(crate) fn deals(
        &mut self,
        store: &mut Store,
        session: SessionId,
        now: Instant,
    ) -> Option<Vec<RawMessage>> {
        let catalog = self.catalog.clone()?;
        let member = self.members.get(&session)?;
        let (account, own) = (member.account, member.entity.0);
        let (stored, view) = self.deal_view(store, &catalog, account, now);
        let rolled = view
            .state
            .as_ref()
            .filter(|state| Some(*state) != stored.as_ref());
        if let Some(state) = rolled
            && let Err(error) = self.store_extra(store, account, DEALS_KEY, state)
        {
            warn!(account = %account, %error, "a player's deals not kept");
        }
        let answer = catalog.deals().answer(&view);
        let (expirations, book) = answer
            .inspect_err(|error| warn!(%error, "the Deals tab did not build"))
            .ok()?;
        Some(vec![
            protocol::deals_expirations(own, expirations),
            protocol::product_book_response(own, book),
        ])
    }

    /// `session`'s player's purchase of the product `id` in the currency `code` at `now`: one of
    /// its books' ([`crate::world::content::Catalog::resolve`]), given for its price then. Returns
    /// the product's tab and the answer.
    ///
    /// # Errors
    ///
    /// The [`PurchaseRefusal`] the purchase gets: the catalogue's, `InvalidCurrency` for a currency
    /// it is not priced in, [`WorldHost::grant_product`]'s.
    pub(crate) fn buy(
        &mut self,
        store: &mut Store,
        session: SessionId,
        (id, code): (&[u8], &[u8]),
        now: Instant,
    ) -> Result<(String, Bought), PurchaseRefusal> {
        let catalog = self.catalog.clone();
        let catalog = catalog.ok_or(PurchaseRefusal::ProductNotFound)?;
        let member = self.members.get(&session);
        let account = member.ok_or(PurchaseRefusal::NotAllowed)?.account;
        let (_, view) = self.deal_view(store, &catalog, account, now);
        let sold = catalog.resolve(id, &view)?;
        let cost = catalog.cost(sold, code, view.now);
        let (currency, paid) = cost.ok_or(PurchaseRefusal::InvalidCurrency)?;
        let claimed = catalog.deals().claim(&view, &sold.id);
        let claimed = claimed.map(|state| serde_json::to_value(state).unwrap_or_default());
        let tab = sold.tab.clone().unwrap_or_default();
        // An NPC store's product: its merchant's limit, and its count kept with the purchase.
        let counted = self.npc_sale(session, (&sold.id, &tab), view.now)?;
        let counts = counted
            .as_ref()
            .map(|c| serde_json::to_value(c).unwrap_or_default());
        let mark = claimed.as_ref().map(|state| (DEALS_KEY, state));
        let counts_mark = counts
            .as_ref()
            .map(|counts| (super::merchants::NPC_PURCHASES_KEY, counts));
        let marks: Vec<_> = mark.into_iter().chain(counts_mark).collect();
        let cost = Cost::Paid(session, currency, paid);
        let given = self.grant_marked(store, account, sold, cost, &marks)?;
        if let Some(counts) = counted {
            self.npc_sold(session, counts);
        }
        let (update, settled) = (given.update, given.settled);
        Ok((
            tab,
            Bought::Paid {
                paid,
                update,
                settled,
            },
        ))
    }

    /// `account`'s deals as the store keeps them, `None` when they do not read, and its list of
    /// `catalog`'s Deals tab at `now`.
    fn deal_view(
        &self,
        store: &mut Store,
        catalog: &Catalog,
        account: AccountId,
        now: Instant,
    ) -> (Option<Deals>, DealView) {
        let stored: Option<Deals> = self.read_extra(store, account, DEALS_KEY);
        let now = self.registry.wall_ms(now);
        let view = catalog.deals().view(stored.as_ref(), now);
        (stored, view)
    }

    /// Tells each player in a world whether a flash deal is live at `now`, its own 0xA6 f14, when
    /// that changed since it was last told.
    pub(super) fn tell_flash(&mut self, now: Instant) {
        let wall = self.registry.wall_ms(now);
        let live = self.catalog.as_deref();
        let live = live.is_some_and(|catalog| catalog.deals().flash_live(wall));
        if live == self.flash {
            return;
        }
        self.flash = live;
        for (session, entity) in self.in_worlds() {
            match protocol::deal_update(entity, live) {
                Ok(update) => self.deliver_frame(session, vec![update], Delivery::Reliable),
                Err(error) => warn!(%error, "a flash deal's update did not build"),
            }
        }
    }

    /// Tells each player in a world `HandleMTXScheduledEvent`, on which an open store asks for its
    /// page again (FACT), when a sale or a product's window began or ended since the last tick
    /// (its use ours). The first tick only counts.
    pub(super) fn tell_store(&mut self, now: Instant) {
        let wall = self.registry.wall_ms(now);
        let catalog = self.catalog.as_deref();
        let changes = catalog.map_or(0, |catalog| catalog.changes(wall));
        let told = self.store_changes.replace(changes);
        if told.is_none_or(|told| told == changes) {
            return;
        }
        for (session, entity) in self.in_worlds() {
            let event = protocol::scheduled_event(entity);
            self.deliver_frame(session, vec![event], Delivery::Reliable);
        }
    }

    /// The sessions of the players in a world, and their entities.
    fn in_worlds(&self) -> Vec<(SessionId, u64)> {
        let told = self.members.iter();
        let told = told.filter(|(session, _)| self.registry.world_of(**session).is_some());
        told.map(|(s, member)| (*s, member.entity.0)).collect()
    }
}
