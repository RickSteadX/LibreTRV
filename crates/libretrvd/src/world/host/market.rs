//! The TRV Marketplace on a world host: a member's own listing slots, its listings and its
//! searches. The market belongs to the server and lives in the store (`libretrv_store::Market`);
//! libretrv-world has the rules (`libretrv_world::market`), and `crate::protocol` the messages.

use std::sync::Arc;
use std::time::Instant;

use libretrv_codec::RawMessage;
use libretrv_content::tables::{Auction, ItemDef, StoreItem, collection_type, item_category};
use libretrv_entity::Val;
use libretrv_store::market::{ListingState, Query};
use libretrv_store::{AccountId, Currency, Store};
use libretrv_world::SessionId;
use libretrv_world::market::{BOUGHT_SLOTS_KEY, ListingAsk, MarketRefusal, PurchaseAsk};
use tracing::{debug, info, trace, warn};

use super::trade::TradeBlockRefusal;
use super::{Delivery, WorldHost};
use crate::protocol::{self, MarketAnswer, MarketRequest};

/// The failure code a trade-blocked account's Marketplace request gets: "general failure"
/// (`FUN_1402eb890`), with the block's notice beside it ([`WorldHost::trade_blocked`]).
const TRADE_BLOCKED_FAILURE: i32 = protocol::MARKET_GENERAL_FAILURE;
use crate::world::inventory::item_place;
use crate::world::net_event::{AddListing, PurchaseListing, SlotAsk};

/// A buy done: whom to tell ([`WorldHost::listing_sold`], in the seller's world).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Sold {
    pub(crate) seller: AccountId,
    /// The listing bought.
    pub(crate) id: String,
}

/// What a member's own listing slots were told ([`WorldHost::market_at_join`]).
#[derive(Debug, Default)]
pub(super) struct MarketView {
    /// The listing slots its account bought, as the store kept them at its join and its buys since.
    bought: u32,
    /// The earliest end of its open listings still up when they were told, Unix milliseconds: at
    /// it they are told again, so that the listing shows expired ([`WorldHost::follow_listings`]).
    next_end: Option<i64>,
}

/// An Item Type of the search's filter (f1), one of the install's categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Category {
    /// A `KItemCategory`, matched on the item's 0x62 field 2 display category by its name.
    Item(&'static str),
    /// A `KCollectionType`, matched on the collectable's collection type (0x1BE).
    Collection(i64),
}

/// The client's name for the collection type `id` in its text key, `$CollectionType_<name>`
/// (`FUN_1405a6c50`).
fn collection_key(id: i64) -> Option<&'static str> {
    use collection_type as kind;
    Some(match id {
        kind::EQUIPMENT_APPEARANCE => "Styles",
        kind::RECIPE => "Recipes",
        kind::MOUNT => "Mounts",
        kind::PET => "Allies",
        kind::SKIN => "Costumes",
        kind::CART => "MagRiders",
        kind::FLASK => "Flasks",
        kind::WINGS => "Wings",
        kind::TOME => "Tomes",
        kind::BOAT => "Ships",
        kind::SAIL => "Sails",
        kind::FISHING_POLE => "FishingPoles",
        kind::FISH => "Fish",
        kind::FLASK_EFFECT => "Emblems",
        kind::BADGE => "Badges",
        kind::AURA => "Auras",
        kind::GEODE_COMPANION => "GeodeCompanions",
        kind::SECONDARY_SKIN => "SecondarySkin",
        kind::MEMENTO => "Memento",
        _ => return None,
    })
}

impl Category {
    /// The Item Type `chosen` names among `auction`'s categories: the client sends the text key it
    /// lists it under (`FUN_14054b980`). `None` for an empty one or any other.
    fn of(auction: &Auction, chosen: &str) -> Option<Self> {
        let (collections, items) = &auction.categories;
        if let Some(named) = chosen.strip_prefix("$AuctionItemCategory_") {
            let mut names = items.iter().filter_map(|&id| item_category::name(id));
            return names.find(|&name| name == named).map(Self::Item);
        }
        let named = chosen.strip_prefix("$CollectionType_")?;
        let mut listed = collections.iter().copied();
        let id = listed.find(|&id| collection_key(id) == Some(named))?;
        Some(Self::Collection(id))
    }

    fn holds(self, def: &ItemDef) -> bool {
        match self {
            Self::Item(name) => def.category.eq_ignore_ascii_case(name),
            // Every kind a collectable gives or may draw (`FUN_14064c9a0`).
            Self::Collection(id) => {
                let drawn = def.random_unlock.as_ref();
                drawn.is_some_and(|draw| draw.kinds.contains(&id))
                    || def.unlocks.iter().any(|unlock| unlock.kind == id)
            }
        }
    }
}

impl WorldHost {
    /// The own 0x290 f0 update of `session`'s player at `now` ([`WorldHost::own_slots`]).
    fn own_listings_update(
        &mut self,
        store: &mut Store,
        session: SessionId,
        now: Instant,
    ) -> Option<RawMessage> {
        let own = self.members.get(&session)?.entity.0;
        let slots = self.own_slots(store, session, now)?;
        protocol::market_update(own, 0, slots)
            .inspect_err(|error| warn!(%error, "the own listing slots could not be built"))
            .ok()
    }

    /// The own 0x290 f0 of `session`'s player at `now`, its next end kept; `None`,
    /// logged, when the store fails, and no end kept then (the next listing or join tells them).
    fn own_slots(&mut self, store: &mut Store, session: SessionId, now: Instant) -> Option<Val> {
        let account = self.members.get(&session)?.account;
        let wall = self.registry.wall_ms(now);
        let listings = match store.market().of_seller(account) {
            Ok(listings) => listings,
            Err(error) => {
                warn!(%error, "a player's listings did not read; its slots are not told");
                if let Some(member) = self.members.get_mut(&session) {
                    member.market.next_end = None;
                }
                return None;
            }
        };
        let up = listings.iter().filter(|l| l.state == ListingState::Open);
        let next_end = up.map(|l| l.ends_at).filter(|&end| end > wall).min();
        if let Some(member) = self.members.get_mut(&session) {
            member.market.next_end = next_end;
        }
        let bought = self
            .members
            .get(&session)
            .map_or(0, |member| member.market.bought);
        let open = self.registry.content().trading.market.open_slots(bought);
        Some(protocol::own_listings(open, &listings, wall))
    }

    /// The own 0x290 of `session`'s player at its join, when it has the Marketplace's TRV mastery:
    /// f0 and f2 true; below it the player's own entity keeps the client's defaults.
    pub(super) fn market_at_join(
        &mut self,
        store: &mut Store,
        session: SessionId,
        now: Instant,
    ) -> Vec<RawMessage> {
        let need = self.registry.content().trading.market.min_mastery;
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return Vec::new();
        };
        let bought: u32 = self.stored_extra(store, account, BOUGHT_SLOTS_KEY);
        let Some(member) = self.members.get_mut(&session) else {
            return Vec::new();
        };
        member.market.bought = bought;
        let (own, level) = (member.entity.0, member.mastery.level);
        if level < need {
            return Vec::new();
        }
        let Some(slots) = self.own_slots(store, session, now) else {
            return Vec::new();
        };
        protocol::market_at_entry(own, slots)
            .inspect_err(
                |error| warn!(%error, "the own Marketplace at the entry could not be built"),
            )
            .into_iter()
            .collect()
    }

    /// `account` bought listing slots, `bought` in all now: its player in this world, with the
    /// Marketplace's TRV mastery, is told its slots again, the new ones unlocked (the client
    /// shows each with `setSellSlotUnlocked`, `FUN_1402ec320`).
    pub(super) fn slots_bought(&mut self, store: &mut Store, account: AccountId, bought: u32) {
        let Some(session) = self.session_of_account(account) else {
            return;
        };
        if let Some(member) = self.members.get_mut(&session) {
            member.market.bought = bought;
        }
        self.listings_changed(store, account);
    }

    /// `session`'s player's TRV mastery went from `before` to `after` levels: reaching the
    /// Marketplace's, its slots are told at the next think ([`WorldHost::follow_listings`]).
    pub(super) fn market_opened(&mut self, session: SessionId, (before, after): (u32, u32)) {
        let need = self.registry.content().trading.market.min_mastery;
        if before < need
            && after >= need
            && let Some(member) = self.members.get_mut(&session)
        {
            member.market.next_end = Some(i64::MIN);
        }
    }

    /// Tells each member whose earliest open listing ended by `now` its slots again, so that the
    /// listing shows expired and may be claimed back.
    pub(super) fn follow_listings(&mut self, store: &mut Store, now: Instant) {
        let wall = self.registry.wall_ms(now);
        let due = self.members.iter();
        let due = due.filter(|(_, member)| member.market.next_end.is_some_and(|end| end <= wall));
        let due: Vec<SessionId> = due.map(|(session, _)| *session).collect();
        for session in due {
            if let Some(update) = self.own_listings_update(store, session, now) {
                trace!(session = %session, "a listing ended; the slots told again");
                self.deliver_frame(session, vec![update], Delivery::Reliable);
            }
        }
    }

    /// `session`'s player's `AddListingInternal` at `now`: listed by
    /// `Registry::list_item`, answered either way.
    pub(crate) fn add_listing(
        &mut self,
        store: &mut Store,
        session: SessionId,
        asked: &AddListing,
        now: Instant,
    ) -> Result<(), MarketRefusal> {
        let Some(member) = self.members.get(&session) else {
            return Ok(());
        };
        let (own, mastery, bought) = (member.entity.0, member.mastery.level, member.market.bought);
        // A trade-blocked seller (`account.trade_block`; `trade`): told, and the request failed.
        if self.trade_blocked(store, session, TradeBlockRefusal::Listing) {
            let kind = MarketRequest::AddListing;
            let failed = protocol::market_failure(own, kind, asked.request, TRADE_BLOCKED_FAILURE);
            self.deliver_frame(session, vec![failed], Delivery::Reliable);
            return Ok(());
        }
        let ask = ListingAsk {
            slot: u32::try_from(asked.slot).unwrap_or(u32::MAX),
            item: item_place(asked.container, asked.item_slot),
            count: u32::try_from(asked.count).unwrap_or_default(),
            currency: &asked.currency,
            price: asked.price,
        };
        let id = protocol::claim_id(self.registry.wall_ms(now));
        // An item put up for sale is no use of it (`bag`).
        let listed = self.moved_by(super::BagCause::Moved, |host| {
            (host.registry).list_item(store, session, &ask, (mastery, bought), id, now)
        });
        match listed {
            Ok((listing, events)) => {
                debug!(session = %session, slot = listing.slot, "an item listed");
                self.route(events, None);
                let mut frame: Vec<RawMessage> = self
                    .own_listings_update(store, session, now)
                    .into_iter()
                    .collect();
                let listed = MarketAnswer::Listed {
                    id: &listing.id,
                    item: &listing.prefab,
                };
                frame.push(protocol::market_success(own, asked.request, &listed));
                self.deliver_frame(session, frame, Delivery::Reliable);
                Ok(())
            }
            Err(refusal) => {
                let kind = MarketRequest::AddListing;
                let failed = protocol::market_failure(own, kind, asked.request, refusal.code());
                self.deliver_frame(session, vec![failed], Delivery::Reliable);
                Err(refusal)
            }
        }
    }

    /// `session`'s player's search `request` with the filter object `filter` at `now`.
    pub(crate) fn search(
        &mut self,
        store: &mut Store,
        session: SessionId,
        request: i64,
        filter: &[u8],
        now: Instant,
    ) {
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let (own, account) = (member.entity.0, member.account);
        let failed = |code| {
            let kind = MarketRequest::GetListings;
            vec![protocol::market_failure(own, kind, request, code)]
        };
        let Some(filter) = protocol::search_filter(filter) else {
            debug!(session = %session, "a search's filter does not read; refused");
            let frame = failed(protocol::MARKET_GENERAL_FAILURE);
            self.deliver_frame(session, frame, Delivery::Reliable);
            return;
        };
        let content = Arc::clone(self.registry.content());
        let rules = &content.trading.market;
        let wall = self.registry.wall_ms(now);
        // Typed text that names no item finds nothing. The client sends f8 empty for a name
        // no item has, which read as "any" would show every listing.
        if filter.items.is_empty() && !filter.text.trim().is_empty() {
            let answer = protocol::market_listings(request, account.0, &[], filter.collected);
            self.deliver_frame(session, vec![answer], Delivery::Reliable);
            return;
        }
        // The Item Type narrows f8, or names the items itself when f8 is empty.
        let mut items = filter.items;
        if let Some(category) = Category::of(&content.auction, &filter.category) {
            let held = |path: &String| content.items.get(path).is_some_and(|d| category.holds(d));
            items = if items.is_empty() {
                let all = content.items.under("").filter(|def| category.holds(def));
                let mut all: Vec<String> = all.map(|def| def.path.clone()).collect();
                all.sort();
                all
            } else {
                items.into_iter().filter(held).collect()
            };
            if items.is_empty() {
                let answer = protocol::market_listings(request, account.0, &[], filter.collected);
                self.deliver_frame(session, vec![answer], Delivery::Reliable);
                return;
            }
        }
        let query = Query {
            currency: Some(filter.currency.as_str()).filter(|currency| !currency.is_empty()),
            items: &items,
            shown_before: wall.saturating_sub(rules.shows_after_ms()),
            now: wall,
            viewer: account,
            limit: rules.max_results,
        };
        let frame = match store.market().search(&query) {
            Ok(records) => {
                // f8's order (the items' as narrowed), then cheapest first (the store's).
                // f1 is the account value of the entry's WORLD_PERMISSION_STATE f0.
                let answer =
                    protocol::market_listings(request, account.0, &records, filter.collected);
                vec![answer]
            }
            Err(error) => {
                warn!(%error, "a search did not read the market");
                failed(protocol::MARKET_SERVER_UNAVAILABLE)
            }
        };
        self.deliver_frame(session, frame, Delivery::Reliable);
    }

    /// `session`'s player's sell tab compares `item` in `currency` (request `request`) at `now`:
    /// the others' shown listings of it, all 0 when there are none.
    pub(crate) fn listing_details(
        &mut self,
        store: &mut Store,
        session: SessionId,
        request: i64,
        (item, currency): (&str, &str),
        now: Instant,
    ) {
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let (own, account) = (member.entity.0, member.account);
        let rules = &self.registry.content().trading.market;
        let wall = self.registry.wall_ms(now);
        let items = [item.to_owned()];
        let query = Query {
            currency: Some(currency),
            items: &items,
            shown_before: wall.saturating_sub(rules.shows_after_ms()),
            now: wall,
            viewer: account,
            limit: rules.max_results,
        };
        let found = store.market().prices(&query).unwrap_or_else(|error| {
            warn!(%error, "a price comparison did not read the market; none told");
            None
        });
        let (count, prices) = found.map_or((0, [0.0; 3]), |(count, prices)| {
            (count, prices.map(|price| price as f32))
        });
        let answer = protocol::listing_details(own, request, (item, currency), prices, count);
        self.deliver_frame(session, vec![answer], Delivery::Reliable);
    }

    /// `session`'s player saved a search filter (`field` 1) or a sell filter (`field` 3):
    /// echoed in its own 0x290 as it came; one that doesn't read isn't.
    pub(crate) fn set_market_filter(&mut self, session: SessionId, field: u64, filter: &[u8]) {
        let Some(own) = self.members.get(&session).map(|member| member.entity.0) else {
            return;
        };
        let Some(value) = protocol::filter_echo(field, filter) else {
            debug!(session = %session, field, "a Marketplace filter does not read; not echoed");
            return;
        };
        match protocol::market_update(own, field, value) {
            Ok(update) => self.deliver_frame(session, vec![update], Delivery::Reliable),
            Err(error) => warn!(%error, "a Marketplace filter's echo could not be built"),
        }
    }

    /// The credits a bought `prefab` is instead of an item (the Credit Pouch): an
    /// unlocker whose product in trvd's catalog gives credits and nothing else, once per item;
    /// `None` for any other. An unlocker the catalog lacks is delivered as an item, logged.
    fn pouch_credit(&self, prefab: &str, count: u32) -> Option<(Currency, i64)> {
        let content = self.registry.content();
        let Some(StoreItem::Unlocker { product, .. }) =
            content.items.get(prefab)?.store_item.as_ref()
        else {
            return None;
        };
        let Some(product) = self
            .catalog
            .as_deref()
            .and_then(|c| c.unlock(product, None))
        else {
            info!(
                prefab,
                "a bought unlocker's product is not in the catalog; given as an item"
            );
            return None;
        };
        let credits_alone = product.grants.is_empty()
            && product.collectables.is_empty()
            && product.gives_cubits == 0
            && product.patron_days == 0
            && product.once.is_none();
        let credits = i64::from(product.gives_credits) * i64::from(count);
        (credits_alone && credits > 0).then_some((Currency::Credits, credits))
    }

    /// `session`'s player's `PurchaseListingInternal` at `now`: bought by
    /// `Registry::buy_listing`, answered either way. Returns whom to tell of the sale.
    pub(crate) fn buy_listing(
        &mut self,
        store: &mut Store,
        session: SessionId,
        asked: &PurchaseListing,
        now: Instant,
    ) -> Result<Option<Sold>, MarketRefusal> {
        let Some(member) = self.members.get(&session) else {
            return Ok(None);
        };
        let (own, mastery, buyer) = (member.entity.0, member.mastery.level, member.account);
        if self.trade_blocked(store, session, TradeBlockRefusal::Purchase) {
            let kind = MarketRequest::Purchase;
            let failed = protocol::market_failure(own, kind, asked.request, TRADE_BLOCKED_FAILURE);
            self.deliver_frame(session, vec![failed], Delivery::Reliable);
            return Ok(None);
        }
        let ask = PurchaseAsk {
            id: &asked.id,
            currency: &asked.currency,
            price: asked.price,
            item: &asked.item,
            count: u32::try_from(asked.count).unwrap_or_default(),
        };
        let credit = self.pouch_credit(&asked.item, ask.count);
        // The goods are gained, their price no use (`bag`).
        let bought = self.moved_by(super::BagCause::Exchanged, |host| {
            (host.registry).buy_listing(store, session, &ask, mastery, credit, now)
        });
        let (listing, events) = match bought {
            Ok(bought) => bought,
            Err(refusal) => {
                let kind = MarketRequest::Purchase;
                let failed = protocol::market_failure(own, kind, asked.request, refusal.code());
                self.deliver_frame(session, vec![failed], Delivery::Reliable);
                return Err(refusal);
            }
        };
        debug!(session = %session, pouch = credit.is_some(), "a listing bought");
        self.route(events, None);
        let mut frame = Vec::with_capacity(2);
        let bought = MarketAnswer::Bought {
            id: &listing.id,
            currency: &listing.currency,
            price: listing.price,
            item: &listing.prefab,
            count: listing.count,
        };
        frame.push(protocol::market_success(own, asked.request, &bought));
        if credit.is_some() {
            let wallet = store.wallets().get(buyer);
            let update = wallet
                .ok()
                .map(|wallet| protocol::wallet_update(own, &wallet));
            match update {
                Some(Ok(update)) => frame.push(update),
                _ => warn!("a Credit Pouch's wallet update did not build; told at the next entry"),
            }
        }
        self.deliver_frame(session, frame, Delivery::Reliable);
        self.count_market_purchase(session);
        Ok(Some(Sold {
            seller: listing.seller,
            id: listing.id,
        }))
    }

    /// The seller `seller`'s listing `id` was bought: when its player is in this world, its own
    /// 0x290 f0 again and `OnListingPurchased (id)`, in one frame; nothing
    /// when it is not here.
    pub(crate) fn listing_sold(&mut self, store: &mut Store, seller: AccountId, id: &str) {
        let Some(session) = self.session_of_account(seller) else {
            return;
        };
        let Some(own) = self.members.get(&session).map(|member| member.entity.0) else {
            return;
        };
        let now = Instant::now();
        let mut frame: Vec<RawMessage> = self
            .own_listings_update(store, session, now)
            .into_iter()
            .collect();
        frame.push(protocol::listing_purchased(own, id));
        self.deliver_frame(session, frame, Delivery::Reliable);
    }

    /// The seller `seller`'s listing slots told again, its own 0x290 f0, when its player is in
    /// this world with the Marketplace's TRV mastery (an admin's cancel); returns whether they
    /// were.
    pub(crate) fn listings_changed(&mut self, store: &mut Store, seller: AccountId) -> bool {
        let need = self.registry.content().trading.market.min_mastery;
        let Some(session) = self.session_of_account(seller) else {
            return false;
        };
        let opened = self.members.get(&session);
        if opened.is_none_or(|member| member.mastery.level < need) {
            return false;
        }
        let Some(update) = self.own_listings_update(store, session, Instant::now()) else {
            return false;
        };
        self.deliver_frame(session, vec![update], Delivery::Reliable);
        true
    }

    /// `session`'s player's cancel or claim `kind` of its listing slot `slot` (request
    /// `request`) at `now`, answered either way.
    pub(crate) fn listing_slot(
        &mut self,
        store: &mut Store,
        session: SessionId,
        (kind, request, slot): (SlotAsk, i64, i64),
        now: Instant,
    ) -> Result<(), MarketRefusal> {
        let Some(own) = self.members.get(&session).map(|member| member.entity.0) else {
            return Ok(());
        };
        let slot = u32::try_from(slot).unwrap_or(u32::MAX);
        // A listing taken down or claimed back, its price claimed: no play (`bag`).
        let (done, request_kind) = self.moved_by(super::BagCause::Moved, |host| {
            let registry = &mut host.registry;
            match kind {
                SlotAsk::Cancel => (
                    registry.cancel_listing(store, session, slot, now),
                    MarketRequest::Cancel,
                ),
                SlotAsk::Claim => (
                    registry.claim_listing(store, session, slot, now),
                    MarketRequest::Claim,
                ),
                SlotAsk::ClaimExpired => (
                    registry.claim_expired(store, session, slot, now),
                    MarketRequest::ClaimExpired,
                ),
            }
        });
        let (listing, events) = match done {
            Ok(done) => done,
            Err(refusal) => {
                let code = refusal.code();
                let failed = protocol::market_failure(own, request_kind, request, code);
                self.deliver_frame(session, vec![failed], Delivery::Reliable);
                return Err(refusal);
            }
        };
        debug!(session = %session, slot, ?kind, "a listing slot freed");
        self.route(events, None);
        let mut frame: Vec<RawMessage> = self
            .own_listings_update(store, session, now)
            .into_iter()
            .collect();
        let answer = match kind {
            SlotAsk::Cancel => MarketAnswer::Cancelled { id: &listing.id },
            // All it owed: the price less the cut plus the fee.
            SlotAsk::Claim => MarketAnswer::Claimed {
                id: &listing.id,
                amount: listing.owed,
            },
            SlotAsk::ClaimExpired => MarketAnswer::Reclaimed { id: &listing.id },
        };
        frame.push(protocol::market_success(own, request, &answer));
        self.deliver_frame(session, frame, Delivery::Reliable);
        if kind == SlotAsk::Claim {
            // A sale counts at its claim, where the seller's counters are.
            self.count_market_sale(session);
        }
        Ok(())
    }
}
