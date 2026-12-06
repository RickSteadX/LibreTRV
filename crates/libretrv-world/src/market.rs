//! The TRV Marketplace's rules: what may be listed, as the
//! client's own test reads the data trvd sends, and data/trading.yaml's `market`.
//!
//! [`listable`] is the client's `FUN_14054c0c0` (FACT), in its order: an item the
//! install's whitelist names lists (the Credit Pouch, untransferable); then not an item, not
//! [`crate::trade::transferable`], a fish, a player trophy, equipment, and the blacklist's (the
//! Worldlink Portal) do not, each with the client's own code. It has no chaos-tag test: a
//! chaos-tagged item that may not trade may still be listed.
//!
//! [`Registry::list_item`] lists a seller's stack (`AddListingInternal`): the checks
//! in the client's order, each refusal with the code the client shows ([`MarketRefusal::code`]),
//! then one [`Registry::commit_held`] that takes the stack and the fee and inserts the listing in
//! the store's one transaction (`libretrv_store::Market::list`), so that the stack is never both
//! listed and held after a crash.
//!
//! The buy, the cancel and the two claims ([`Registry::buy_listing`],
//! [`Registry::cancel_listing`], [`Registry::claim_listing`], [`Registry::claim_expired`]) are
//! each one [`Registry::commit_held`] in the same way: the currency or the stack moved on the
//! player's clone, and the store's conditional change of the listing in the one transaction that
//! writes the clone's rows. When the listing is no longer what the call needs (bought by another
//! first, revoked by an admin), the store changes nothing and neither does the player.

use std::sync::Arc;
use std::time::Instant;

use libretrv_content::tables::{Auction, FISH_CATCH_COMPONENT, ItemDef, item_type, slot_type};
use libretrv_store::market::{Expect, Listing, ListingState, MarketError, Reclaim};
use libretrv_store::{Currency, Held, Store, StoreError};
use serde::Deserialize;

use crate::error::WorldError;
use crate::events::{Outgoing, SessionId};
use crate::grants::GrantError;
use crate::inventory::{
    ContainerKind, Inventory, InventoryRefusal, InventoryUpdate, ItemData, row_data, row_item,
};
use crate::item_limits;
use crate::loot::ItemStack;
use crate::registry::Registry;
use crate::trade::transferable;

/// The player trophy component (index 0x163), which the client never lists (FACT
/// `FUN_14054c0c0`).
pub const PLAYER_TROPHY_COMPONENT: u64 = 0x2C6;

/// Why an item may not be listed: the client's own return codes of `FUN_14054c0c0` (FACT), each
/// with its `$Marketplace_NotListable*` text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Unlistable {
    /// 1: equipment, an item with a 0x82 whose slot type is not Placeable.
    Equipment = 1,
    /// 2: a fish, item type 19 or a 0x26E catch.
    Fish = 2,
    /// 3: a player trophy, 0x2C6.
    Trophy = 3,
    /// 4: not transferable ([`crate::trade::transferable`]).
    Untransferrable = 4,
    /// 5: the install's blacklist names it.
    Blacklisted = 5,
    /// 6: no item, no 0x62.
    NotAnItem = 6,
}

/// Whether `stack`, an item of `def` (`None`: its prefab is no item of the catalog), may be
/// listed on the Marketplace of `auction` at `wall_ms`, Unix milliseconds. Paths
/// compare with ASCII case ignored.
///
/// # Errors
///
/// The [`Unlistable`] code the client gives it.
pub fn listable(
    def: Option<&ItemDef>,
    stack: &ItemStack,
    auction: &Auction,
    wall_ms: i64,
) -> Result<(), Unlistable> {
    if auction.whitelisted(&stack.prefab) {
        return Ok(());
    }
    let def = def.ok_or(Unlistable::NotAnItem)?;
    if !transferable(def, stack, wall_ms) {
        return Err(Unlistable::Untransferrable);
    }
    let caught = matches!(stack.data, ItemData::Fish(_));
    if def.item_type == item_type::FISH || def.has(FISH_CATCH_COMPONENT) || caught {
        return Err(Unlistable::Fish);
    }
    if def.has(PLAYER_TROPHY_COMPONENT) {
        return Err(Unlistable::Trophy);
    }
    if def
        .equip
        .as_ref()
        .is_some_and(|equip| equip.slot_type != slot_type::PLACEABLE)
    {
        return Err(Unlistable::Equipment);
    }
    if auction.blacklisted(&stack.prefab) {
        return Err(Unlistable::Blacklisted);
    }
    Ok(())
}

/// data/trading.yaml's `market` ([`crate::trade::TradingData`]).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarketRules {
    /// The TRV mastery the Marketplace needs (client-fixed).
    pub min_mastery: u32,
    /// The listing slots the files grant free (claim 30010 at mastery 20).
    pub free_slots: usize,
    /// The listing slots trvd adds to them (ours).
    pub granted_slots: usize,
    /// Days a listing stays up.
    pub listing_days: u32,
    /// Seconds before a new listing shows in others' searches.
    pub shows_after_s: u32,
    /// The highest total price (client-fixed).
    pub max_price: i64,
    /// The most of an item in one listing (client-fixed).
    pub max_quantity: u32,
    /// The most records one search answers (ours).
    pub max_results: usize,
}

/// The profile `extra` key of the listing slots an account bought (the store's `MARKETPLACE_SLOT`,
/// `KGrantType` AuctionSlot 24), written in the purchase's commit.
pub const BOUGHT_SLOTS_KEY: &str = "market_slots";

impl MarketRules {
    /// The listing slots of the own 0x290's field 0 (FACT).
    pub const LISTING_SLOTS: usize = 36;

    /// The listing slots a seller that bought `bought` may use: the files' free ones, trvd's and
    /// its own, at most the client's 36.
    #[must_use]
    pub fn open_slots(&self, bought: u32) -> u32 {
        let bought = usize::try_from(bought).unwrap_or(usize::MAX);
        let open = (self.free_slots.saturating_add(self.granted_slots)).saturating_add(bought);
        u32::try_from(open.min(Self::LISTING_SLOTS)).unwrap_or_default()
    }

    /// The most listing slots a seller may buy: those the client's 36 hold beyond the free and
    /// trvd's.
    #[must_use]
    pub fn buyable_slots(&self) -> u32 {
        let all = u32::try_from(Self::LISTING_SLOTS).unwrap_or(u32::MAX);
        all.saturating_sub(self.open_slots(0))
    }

    /// How long a listing stays up, in milliseconds.
    #[must_use]
    pub fn listing_ms(&self) -> i64 {
        i64::from(self.listing_days) * 86_400_000
    }

    /// How long a new listing waits before it shows in others' searches, in milliseconds.
    #[must_use]
    pub fn shows_after_ms(&self) -> i64 {
        i64::from(self.shows_after_s) * 1_000
    }
}

/// Why a Marketplace request changed nothing, each with the code the client shows for it
/// ([`MarketRefusal::code`], FACT `FUN_1402eb890`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MarketRefusal {
    /// Below the Marketplace's TRV mastery (code 1).
    #[error("below the Marketplace's TRV mastery")]
    LowMastery,
    /// A listing slot that is locked or holds a listing already, or holds none to cancel or
    /// claim (code 2).
    #[error("not a listing slot for that")]
    BadSlot,
    /// No item where the request names one (code 2).
    #[error("no item there")]
    NoItem,
    /// The item may not be listed ([`listable`], code 2).
    #[error("the item cannot be listed ({0:?})")]
    Unlistable(Unlistable),
    /// A currency the Marketplace does not take, or the item itself (code 9).
    #[error("not a currency of the Marketplace")]
    BadCurrency,
    /// A price outside 1 to `market.max_price` (code 10).
    #[error("a price out of range")]
    BadPrice,
    /// A count of 0, above the stack or above `market.max_quantity` (code 10).
    #[error("a count out of range")]
    BadQuantity,
    /// The seller lacks the listing fee (code 15).
    #[error("the listing fee is not held")]
    CannotAffordFee,
    /// The buyer lacks the price (code 3).
    #[error("the price is not held")]
    CannotAfford,
    /// No room for what the request gives (code 4).
    #[error("no room")]
    NoRoom,
    /// The buyer would hold more of the item than its carry limit ([`crate::item_limits`];
    /// code 4, the client's own refusal of it, FACT `FUN_1402e7dd0`).
    #[error("past the item's carry limit")]
    OverLimit,
    /// The listing is gone, not shown yet, ended or the buyer's own (code 6).
    #[error("the listing is unavailable")]
    Unavailable,
    /// Another buyer took the listing first (code 8).
    #[error("the listing was taken")]
    Taken,
    /// A claim of a listing not sold (code 7).
    #[error("the listing is not sold")]
    NotSold,
    /// A claim back of a listing not expired or revoked (code 2).
    #[error("the listing has not ended")]
    NotExpired,
    /// The store failed; nothing moved (code 12, "server unavailable").
    #[error("the store failed")]
    Store,
}

impl MarketRefusal {
    /// The client's error code for it (FACT).
    #[must_use]
    pub const fn code(self) -> i32 {
        match self {
            Self::LowMastery => 1,
            Self::BadSlot | Self::NoItem | Self::Unlistable(_) | Self::NotExpired => 2,
            Self::CannotAfford => 3,
            Self::NoRoom | Self::OverLimit => 4,
            Self::Unavailable => 6,
            Self::NotSold => 7,
            Self::Taken => 8,
            Self::BadCurrency => 9,
            Self::BadPrice | Self::BadQuantity => 10,
            Self::Store => 12,
            Self::CannotAffordFee => 15,
        }
    }
}

/// A seller's `AddListingInternal` (FACT, its sender `FUN_140204820`), its item's
/// place resolved by the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ListingAsk<'a> {
    /// The listing slot, from 0.
    pub slot: u32,
    /// The item's container and slot in it; `None` when the request names none of the player's.
    pub item: Option<(ContainerKind, usize)>,
    /// How many of the stack.
    pub count: u32,
    /// The currency's item path.
    pub currency: &'a str,
    /// The total price.
    pub price: i64,
}

/// Takes `count` of the stack in slot `at` of `from` and `fee` of `currency` from `inventory`,
/// the stack's quick slots cleared (as an offer's are).
fn take_listed(
    inventory: &mut Inventory,
    (from, at, count): (ContainerKind, usize, u32),
    (currency, fee): (&str, i64),
    items: &libretrv_content::tables::ItemCatalog,
) -> Result<InventoryUpdate, GrantError> {
    let mut update = inventory.take(from, at, count)?;
    let fee = u64::try_from(fee).unwrap_or_default();
    if fee > 0 {
        update.merge(inventory.take_prefab(currency, fee, items)?);
    }
    Ok(update)
}

impl Registry {
    /// `session`'s player, at TRV mastery `mastery` with `bought` listing slots bought, lists what
    /// `ask` names under the id `id` at `now`. The checks, in order: the mastery; a listing slot
    /// open to it ([`MarketRules::open_slots`]) and free; the item there, not in the Escrow or the Deleted list, and a count
    /// within it and `market.max_quantity`; [`listable`]; a currency of the install's auction
    /// files, not the item; a price from 1 to `market.max_price`; and the fee of the client's
    /// curve for it held in the crafting containers. Then one commit: the stack and the fee
    /// taken, the listing inserted (open, up `market.listing_days`) with the stack's data and
    /// decay clocks, and its `listed` log row. Returns the listing and what the players present
    /// are told.
    ///
    /// # Errors
    ///
    /// The [`MarketRefusal`] of the first check that fails, [`MarketRefusal::BadSlot`] when the
    /// store finds the slot taken, [`MarketRefusal::Store`] when the store fails; nothing changes
    /// then.
    pub fn list_item(
        &mut self,
        store: &mut Store,
        session: SessionId,
        ask: &ListingAsk<'_>,
        (mastery, bought): (u32, u32),
        id: String,
        now: Instant,
    ) -> Result<(Listing, Vec<Outgoing>), MarketRefusal> {
        let content = Arc::clone(self.content());
        let rules = &content.trading.market;
        let wall = self.wall_ms(now);
        if mastery < rules.min_mastery {
            return Err(MarketRefusal::LowMastery);
        }
        let player = self.player(session).ok_or(MarketRefusal::NoItem)?;
        let seller = player.account;
        if ask.slot >= rules.open_slots(bought) {
            return Err(MarketRefusal::BadSlot);
        }
        let listed = store.market().of_seller(seller);
        let listed = listed.map_err(|_| MarketRefusal::Store)?;
        if listed.iter().any(|listing| listing.slot == ask.slot) {
            return Err(MarketRefusal::BadSlot);
        }
        let (from, at) = ask
            .item
            .filter(|(from, _)| ![ContainerKind::Escrow, ContainerKind::Deleted].contains(from))
            .ok_or(MarketRefusal::NoItem)?;
        let held = (player.inventory.container(from))
            .filter(|container| container.is_open())
            .and_then(|container| container.get(at))
            .ok_or(MarketRefusal::NoItem)?;
        if ask.count < 1 || ask.count > held.count || ask.count > rules.max_quantity {
            return Err(MarketRefusal::BadQuantity);
        }
        let stack = ItemStack {
            prefab: held.item.prefab.clone(),
            count: ask.count,
            data: held.item.data.clone(),
            decay: held.item.decay.clone(),
        };
        let def = content.items.get(&stack.prefab);
        listable(def, &stack, &content.auction, wall).map_err(MarketRefusal::Unlistable)?;
        let currency = (content.auction.currencies.iter())
            .find(|currency| currency.eq_ignore_ascii_case(ask.currency))
            .filter(|currency| !currency.eq_ignore_ascii_case(&stack.prefab))
            .ok_or(MarketRefusal::BadCurrency)?;
        if !(1..=rules.max_price).contains(&ask.price) {
            return Err(MarketRefusal::BadPrice);
        }
        let fee = if self.bonuses().free_listing {
            0
        } else {
            content.auction.tax.fee(ask.price).max(0)
        };
        let fee_held = player.inventory.crafting_count(currency);
        if fee_held < u64::try_from(fee).unwrap_or(u64::MAX) {
            return Err(MarketRefusal::CannotAffordFee);
        }
        let listing = Listing {
            id,
            seller,
            slot: ask.slot,
            prefab: stack.prefab.clone(),
            count: ask.count,
            data: row_data(&held.item, None).flatten(),
            currency: currency.clone(),
            price: ask.price,
            fee,
            listed_at: wall,
            ends_at: wall.saturating_add(rules.listing_ms()),
            state: ListingState::Open,
            buyer: None,
            sold_at: None,
            owed: 0,
        };
        let change = |sides: &mut [&mut Inventory]| {
            let mut updates = Vec::with_capacity(1);
            for side in sides.iter_mut() {
                let taken = (from, at, ask.count);
                updates.push(take_listed(side, taken, (currency, fee), &content.items)?);
            }
            Ok(updates)
        };
        let commit = |store: &mut Store, held: &libretrv_store::Held<'_>| {
            let listed = store.market().list(held, &listing);
            Ok(listed.map_err(WorldError::from)?)
        };
        match self.commit_held(store, &[session], change, commit) {
            Ok((changes, ())) => {
                let events = changes.into_iter().flat_map(|change| change.events);
                Ok((listing, events.collect()))
            }
            Err(GrantError::World(WorldError::Store(StoreError::Market(MarketError::Taken)))) => {
                Err(MarketRefusal::BadSlot)
            }
            Err(GrantError::Refused(_)) => Err(MarketRefusal::NoItem),
            Err(error) => {
                tracing::warn!(%error, "a listing was not stored; nothing moved");
                Err(MarketRefusal::Store)
            }
        }
    }
}

/// A buyer's `PurchaseListingInternal (req, id, currency, price, item, quantity)` (FACT): the
/// listing as the buyer saw it in a search's record, which the buy must still match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PurchaseAsk<'a> {
    /// The listing's id.
    pub id: &'a str,
    /// The currency's item path.
    pub currency: &'a str,
    /// The total price.
    pub price: i64,
    /// The item's path.
    pub item: &'a str,
    /// How many.
    pub count: u32,
}

/// The tag of the items one of which a Marketplace buy uses at once (FACT, 27 mysticism potions
/// of 103-457; `$Marketplace_PurchaseConfirmAutoConsumeTagged`, `FUN_1402e7dd0`).
pub const AUTO_CONSUME: &str = "auctionautoconsume";

/// The stack a listing holds, as it was listed: its data and decay clocks kept;
/// `None` when its stored data does not read.
fn listed_stack(listing: &Listing, ids: &crate::events::EntityIds) -> Option<ItemStack> {
    let (item, _) = row_item(&listing.prefab, listing.data.as_ref(), ids)?;
    Some(ItemStack {
        prefab: listing.prefab.clone(),
        count: listing.count,
        data: item.data,
        decay: item.decay,
    })
}

/// `owed` of the listing's currency as a stack; none when it owes nothing.
fn owed_stack(listing: &Listing) -> Option<ItemStack> {
    let owed = u32::try_from(listing.owed).ok().filter(|&owed| owed > 0)?;
    Some(ItemStack::new(listing.currency.clone(), owed))
}

/// The refusal of a commit that failed: `inventory`'s refusal of the change mapped by
/// `refused`, the store's market refusal ([`MarketError`]) by `raced`, any other store error
/// [`MarketRefusal::Store`], logged.
fn commit_refusal(
    error: &GrantError,
    refused: impl Fn(InventoryRefusal) -> MarketRefusal,
    raced: impl Fn(MarketError) -> MarketRefusal,
) -> MarketRefusal {
    match error {
        GrantError::Refused(refusal) => refused(*refusal),
        GrantError::World(WorldError::Store(StoreError::Market(market))) => raced(*market),
        error => {
            tracing::warn!(%error, "a Marketplace change was not stored; nothing moved");
            MarketRefusal::Store
        }
    }
}

/// What may not be added to a bag: no room, or an item the catalog no longer holds.
fn no_room(refusal: InventoryRefusal) -> MarketRefusal {
    match refusal {
        InventoryRefusal::UnknownItem => MarketRefusal::Unavailable,
        _ => MarketRefusal::NoRoom,
    }
}

impl Registry {
    /// `session`'s player's listing in its listing slot `slot`.
    fn listing_in(
        &self,
        store: &mut Store,
        session: SessionId,
        slot: u32,
    ) -> Result<Listing, MarketRefusal> {
        let seller = self.player(session).ok_or(MarketRefusal::BadSlot)?.account;
        let listed = store.market().of_seller(seller);
        let listed = listed.map_err(|_| MarketRefusal::Store)?;
        let found = listed.into_iter().find(|listing| listing.slot == slot);
        found.ok_or(MarketRefusal::BadSlot)
    }

    /// `session`'s player, at TRV mastery `mastery`, buys what `ask` names at `now`.
    /// The checks, in order: the mastery; the listing there, open, shown to others
    /// (`market.shows_after_s`), not ended, not the buyer's own and as `ask` saw it; the
    /// price held in the crafting containers. Then one commit: the price taken, the stack added
    /// with its data and decay clocks, and the listing sold in the store (its seller owed the
    /// price less the install's cut plus the fee back, ours), with its `sold` log row. With
    /// `credit` (the Credit Pouch, which the host finds in its catalog) the stack is
    /// not added and the wallet gains the credit in the same transaction instead. A stack of an
    /// [`AUTO_CONSUME`] item is added less one, which is used at once: its use's effects go on the
    /// buyer, as a boost's use puts its effect on. The buy feeds no `item_gained`. Returns the
    /// listing as sold and what the players present are told.
    ///
    /// # Errors
    ///
    /// The [`MarketRefusal`] of the first check that fails, [`MarketRefusal::OverLimit`] past the
    /// item's carry limit, [`MarketRefusal::NoRoom`] when the stack does not fit, [`MarketRefusal::Taken`] when another buyer took it first,
    /// [`MarketRefusal::Store`] when the store fails or the credit would pass the wallet's top;
    /// nothing changes then.
    pub fn buy_listing(
        &mut self,
        store: &mut Store,
        session: SessionId,
        ask: &PurchaseAsk<'_>,
        mastery: u32,
        credit: Option<(Currency, i64)>,
        now: Instant,
    ) -> Result<(Listing, Vec<Outgoing>), MarketRefusal> {
        let content = Arc::clone(self.content());
        let rules = &content.trading.market;
        let wall = self.wall_ms(now);
        if mastery < rules.min_mastery {
            return Err(MarketRefusal::LowMastery);
        }
        let player = self.player(session).ok_or(MarketRefusal::Unavailable)?;
        let buyer = player.account;
        let listing = store
            .market()
            .get(ask.id)
            .map_err(|_| MarketRefusal::Store)?;
        let listing = listing.ok_or(MarketRefusal::Unavailable)?;
        let shown = listing.listed_at.saturating_add(rules.shows_after_ms()) <= wall;
        let seen = listing.prefab == ask.item
            && listing.count == ask.count
            && listing.price == ask.price
            && listing.currency == ask.currency;
        let up = listing.state == ListingState::Open && !listing.expired(wall);
        if !(up && shown && seen) || listing.seller == buyer {
            return Err(MarketRefusal::Unavailable);
        }
        let price = u64::try_from(listing.price).unwrap_or(u64::MAX);
        if player.inventory.crafting_count(&listing.currency) < price {
            return Err(MarketRefusal::CannotAfford);
        }
        if credit.is_none() && !self.unlimited(buyer) {
            let held = item_limits::held(store, buyer, &player.inventory, &listing.prefab);
            let held = held.map_err(|_| MarketRefusal::Store)?;
            let limits = self.item_limits();
            let expansion = self.expansion(buyer, &listing.prefab);
            if !limits.admits(&listing.prefab, held, u64::from(listing.count), expansion) {
                return Err(MarketRefusal::OverLimit);
            }
        }
        let def = content.items.get(&listing.prefab);
        let tagged = def.is_some_and(|def| def.tags.iter().any(|tag| tag == AUTO_CONSUME));
        let used = (credit.is_none() && tagged).then(|| def.map(|def| def.spawns.clone()));
        let used = used.flatten();
        let ids = self.entity_ids().clone();
        let mut stack = listed_stack(&listing, &ids).ok_or(MarketRefusal::Unavailable)?;
        stack.count -= u32::from(used.is_some());
        let cut = content
            .auction
            .tax
            .cut(listing.price)
            .clamp(0, listing.price);
        let change = |sides: &mut [&mut Inventory]| {
            let mut updates = Vec::with_capacity(1);
            for side in sides.iter_mut() {
                let mut update = side.take_prefab(&listing.currency, price, &content.items)?;
                if credit.is_none() && stack.count > 0 {
                    update.merge(side.add(&stack, &content.items, &ids, wall)?);
                }
                updates.push(update);
            }
            Ok(updates)
        };
        let expect = Expect {
            buyer,
            prefab: &listing.prefab,
            count: listing.count,
            price: listing.price,
            currency: &listing.currency,
        };
        let commit = |store: &mut Store, held: &Held<'_>| {
            let sold = store
                .market()
                .buy(held, &listing.id, &expect, cut, wall, credit);
            Ok(sold.map_err(WorldError::from)?)
        };
        match self.commit_held(store, &[session], change, commit) {
            Ok((changes, sold)) => {
                let events = changes.into_iter().flat_map(|change| change.events);
                let mut events: Vec<Outgoing> = events.collect();
                if let Some(spawns) = used {
                    events.extend(self.use_effects(session, &spawns, now));
                }
                Ok((sold, events))
            }
            Err(error) => Err(commit_refusal(
                &error,
                |refusal| match refusal {
                    InventoryRefusal::NoItem => MarketRefusal::CannotAfford,
                    refusal => no_room(refusal),
                },
                |_| MarketRefusal::Taken,
            )),
        }
    }

    /// `session`'s player cancels its open listing in listing slot `slot` at `now`:
    /// the stack back with its data and decay clocks, the listing's row deleted with its
    /// `cancelled` log row, the fee kept (WIKI, "returned if sold"), in one commit.
    ///
    /// # Errors
    ///
    /// [`MarketRefusal::BadSlot`] when the slot holds no listing up, [`MarketRefusal::NoRoom`]
    /// when the stack does not fit, [`MarketRefusal::Store`] when the store fails; nothing
    /// changes then.
    pub fn cancel_listing(
        &mut self,
        store: &mut Store,
        session: SessionId,
        slot: u32,
        now: Instant,
    ) -> Result<(Listing, Vec<Outgoing>), MarketRefusal> {
        let wall = self.wall_ms(now);
        let listing = self.listing_in(store, session, slot)?;
        if listing.state != ListingState::Open || listing.expired(wall) {
            return Err(MarketRefusal::BadSlot);
        }
        let stack = listed_stack(&listing, self.entity_ids());
        let stack = stack.ok_or(MarketRefusal::Unavailable)?;
        self.take_back(store, session, &listing, &[stack], Reclaim::Cancel, now)
    }

    /// `session`'s player claims the pay of its sold listing in listing slot `slot` at
    /// `now`: all it owes, the price less the cut plus the fee (ours), into the currency's
    /// container, or nothing (ours; AuctionInventory 0x2CA is not used); the
    /// listing's row deleted with its `claimed` log row, in one commit. The claim feeds no
    /// `item_gained`.
    ///
    /// # Errors
    ///
    /// [`MarketRefusal::BadSlot`] when the slot holds no listing, [`MarketRefusal::NotSold`]
    /// when it is not sold, [`MarketRefusal::NoRoom`] when the pay does not fit,
    /// [`MarketRefusal::Store`] when the store fails; nothing changes then.
    pub fn claim_listing(
        &mut self,
        store: &mut Store,
        session: SessionId,
        slot: u32,
        now: Instant,
    ) -> Result<(Listing, Vec<Outgoing>), MarketRefusal> {
        let listing = self.listing_in(store, session, slot)?;
        if listing.state != ListingState::Sold {
            return Err(MarketRefusal::NotSold);
        }
        let content = Arc::clone(self.content());
        let ids = self.entity_ids().clone();
        let wall = self.wall_ms(now);
        let pay = owed_stack(&listing);
        let change = |sides: &mut [&mut Inventory]| {
            let mut updates = Vec::with_capacity(1);
            for side in sides.iter_mut() {
                let mut update = InventoryUpdate::default();
                if let Some(stack) = &pay {
                    update.merge(side.add(stack, &content.items, &ids, wall)?);
                }
                updates.push(update);
            }
            Ok(updates)
        };
        let seller = listing.seller;
        let commit = |store: &mut Store, held: &Held<'_>| {
            let claimed = store
                .market()
                .claim(held, seller, &listing.id, listing.owed);
            Ok(claimed.map_err(WorldError::from)?)
        };
        match self.commit_held(store, &[session], change, commit) {
            Ok((changes, claimed)) => {
                let events = changes.into_iter().flat_map(|change| change.events);
                Ok((claimed, events.collect()))
            }
            Err(error) => Err(commit_refusal(&error, no_room, |_| MarketRefusal::NotSold)),
        }
    }

    /// `session`'s player claims back its expired or revoked listing in listing slot `slot` at
    /// `now`: the stack with its data and decay clocks, and for a revoked one the fee
    /// it owes; the listing's row deleted with its `reclaimed` log row, in one commit.
    ///
    /// # Errors
    ///
    /// [`MarketRefusal::BadSlot`] when the slot holds no listing, [`MarketRefusal::NotExpired`]
    /// when it is still up or sold, [`MarketRefusal::NoRoom`] when it does not fit,
    /// [`MarketRefusal::Store`] when the store fails; nothing changes then.
    pub fn claim_expired(
        &mut self,
        store: &mut Store,
        session: SessionId,
        slot: u32,
        now: Instant,
    ) -> Result<(Listing, Vec<Outgoing>), MarketRefusal> {
        let wall = self.wall_ms(now);
        let listing = self.listing_in(store, session, slot)?;
        if !(listing.expired(wall) || listing.state == ListingState::Revoked) {
            return Err(MarketRefusal::NotExpired);
        }
        let stack = listed_stack(&listing, self.entity_ids());
        let stack = stack.ok_or(MarketRefusal::Unavailable)?;
        let stacks: Vec<ItemStack> = [stack].into_iter().chain(owed_stack(&listing)).collect();
        self.take_back(store, session, &listing, &stacks, Reclaim::Expired, now)
    }

    /// `session`'s player takes `listing` back as `how` says, `stacks` added to its bag, in one
    /// commit with the store's `reclaim`.
    fn take_back(
        &mut self,
        store: &mut Store,
        session: SessionId,
        listing: &Listing,
        stacks: &[ItemStack],
        how: Reclaim,
        now: Instant,
    ) -> Result<(Listing, Vec<Outgoing>), MarketRefusal> {
        let content = Arc::clone(self.content());
        let ids = self.entity_ids().clone();
        let wall = self.wall_ms(now);
        let change = |sides: &mut [&mut Inventory]| {
            let mut updates = Vec::with_capacity(1);
            for side in sides.iter_mut() {
                let mut update = InventoryUpdate::default();
                for stack in stacks {
                    update.merge(side.add(stack, &content.items, &ids, wall)?);
                }
                updates.push(update);
            }
            Ok(updates)
        };
        let commit = |store: &mut Store, held: &Held<'_>| {
            let back = store
                .market()
                .reclaim(held, listing.seller, &listing.id, how, wall);
            Ok(back.map_err(WorldError::from)?)
        };
        let raced = match how {
            Reclaim::Cancel => MarketRefusal::BadSlot,
            Reclaim::Expired => MarketRefusal::NotExpired,
        };
        match self.commit_held(store, &[session], change, commit) {
            Ok((changes, back)) => {
                let events = changes.into_iter().flat_map(|change| change.events);
                Ok((back, events.collect()))
            }
            Err(error) => Err(commit_refusal(&error, no_room, |_| raced)),
        }
    }
}
