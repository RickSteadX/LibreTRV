//! A player's wallet: its account's credits and cubits, which libretrv-store keeps with their ledger
//! ([`libretrv_store::Wallets`]) and its own entity's 0xA6 shows ([`protocol::wallet_body`]), each
//! change at once to a player in a world; and what it buys, an admin grants it, an item gives it
//! ([`WorldHost::grant_product`], [`WorldHost::grant_from_item`]) or play earns
//! (`WorldHost::pay_mastery`, `WorldHost::chest_rewards`); and its Patron, which lasts as long as
//! the days given ([`WorldHost::expire_patrons`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Instant;

use libretrv_admin::CollectionKindName;
use libretrv_codec::RawMessage;
use libretrv_content::tables::{Modifier, StoreItem};
use libretrv_entity::Delta;
use libretrv_store::claims::CLAIMED;
use libretrv_store::{
    AccountId, CLASS_COLLECTION, ClaimRow, ClaimWrite, CollectionEntry, Currency, Purchase,
    RECIPE_COLLECTION, Store, StoreError, Timed, Wallet,
};
use libretrv_world::inventory::InventoryUpdate;
use libretrv_world::market::BOUGHT_SLOTS_KEY;
use libretrv_world::new_start;
use libretrv_world::stats::Granted;
use libretrv_world::{
    EntityId, GrantError, InventoryRefusal, ItemStack, SessionId, WorldError, WorldEvent,
};
use tracing::{debug, error, warn};

use super::carry;
use super::claims::{AdHoc, new_row};
use super::doublers::Doubled;
use super::{BagCause, ClassSwitch, Delivery, WorldHost};
use crate::protocol;
use crate::world::content::{
    Catalog, Cost, GRANT_AUCTION_SLOT, GRANT_EXPANSION, GRANT_ITEM, GRANT_ITEM_LIMIT_EXPANSION,
    GRANT_PLAYER_CLASS, GRANT_RECIPE, Product, PurchaseRefusal, granted_collectable,
};

/// The reset kind of a day (FACT, `FUN_140758d60`: 1, daily; [`libretrv_world::crafting::next_reset`]).
pub(super) const DAILY: i64 = 1;

/// The reset kind of a week (FACT, `FUN_140758d60`: 2, weekly), turning Monday 11:00 UTC (FACT
/// `FUN_140588a40`).
pub(super) const WEEKLY: i64 = 2;

/// What [`WorldHost::grant_product`] did.
pub(crate) struct Given {
    /// Whether the account's player was in a world, and was told at once.
    pub(crate) online: bool,
    /// A purchase's own update of the buyer's items and wallet, which its answer carries.
    pub(crate) update: Option<RawMessage>,
    /// A purchase's own update that settles the buy-once key its answer's update held pending,
    /// for the frame after the answer's.
    pub(crate) settled: Option<RawMessage>,
    /// What the Dragon Coin Boosts its player holds added to a claim's give, for the end of the
    /// frame that tells it ([`WorldHost::deliver_doubled`]).
    pub(super) doubled: Option<Doubled>,
}

/// Why [`WorldHost::grant_inner`] gave nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GiveError {
    /// The items do not fit.
    NoRoom,
    /// Any other refusal, as a purchase gets it.
    Refused(PurchaseRefusal),
}

/// What [`WorldHost::grant_from_item`] gave.
pub(crate) struct ItemGiven {
    /// The own update of the player's items and wallet.
    pub(crate) update: Option<RawMessage>,
    /// The switch to the class it gave.
    pub(crate) switch: Option<ClassSwitch>,
}

/// What [`WorldHost::buy_class`] did.
pub(crate) struct ClassBought {
    /// The price paid.
    pub(crate) paid: u32,
    /// What the grant told the buyer (the update of its unlocks: the class owned, the old one
    /// still active), held for its connection to send before the switch's.
    pub(crate) told: Vec<RawMessage>,
    /// The own update of the buyer's items (the class's starter weapon) and wallet.
    pub(crate) update: Option<RawMessage>,
    /// The switch to the class bought; `None` when it was given but not switched to.
    pub(crate) switch: Option<ClassSwitch>,
}

impl WorldHost {
    /// Shows `account`'s player in a world its `wallet`, an own update of 0xA6; whether it is in
    /// one (else its next entry shows it).
    pub(crate) fn show_wallet(&mut self, account: AccountId, wallet: &Wallet) -> bool {
        let session = self
            .session_of_account(account)
            .filter(|session| self.registry.world_of(*session).is_some());
        let Some(session) = session else {
            return false;
        };
        let Some(entity) = self.members.get(&session).map(|member| member.entity.0) else {
            return false;
        };
        match protocol::wallet_update(entity, wallet) {
            Ok(update) => self.deliver_frame(session, vec![update], Delivery::Reliable),
            Err(error) => warn!(%error, "a wallet update did not build"),
        }
        true
    }

    /// Gives `account` what of `product` it lacks for `cost`: the items,
    /// each prefab's counts summed, the recipes, classes (each new one with its starter weapon in
    /// its empty weapon slot, `Registry::grant_class`), collectables (`super::collections`),
    /// credits and Patron days, in one store transaction or not at all; a player in a world is
    /// told, an account in no world finds it at its next entry.
    ///
    /// # Errors
    ///
    /// The [`PurchaseRefusal`] the purchase gets: `AlreadyOwn` for a buy-once key held or when it
    /// gives nothing, `CurrentlyActive` for a boost bought while one of its kind runs,
    /// `NotAllowed` when the buyer is not the account's player in a world, the items
    /// do not fit, the credits it gives would pass the balance's top or the store fails,
    /// `InsufficientFunds` when the balance does not hold the price.
    pub(crate) fn grant_product(
        &mut self,
        store: &mut Store,
        account: AccountId,
        product: &Product,
        cost: Cost,
    ) -> Result<Given, PurchaseRefusal> {
        self.grant_marked(store, account, product, cost, &[])
    }

    /// [`WorldHost::grant_product`], with the profile `extra` keys and values `marks` written in
    /// its commit: a deal's claim ([`WorldHost::buy`]).
    ///
    /// # Errors
    ///
    /// As [`WorldHost::grant_product`].
    pub(super) fn grant_marked(
        &mut self,
        store: &mut Store,
        account: AccountId,
        product: &Product,
        cost: Cost,
        marks: &[(&str, &serde_json::Value)],
    ) -> Result<Given, PurchaseRefusal> {
        let given = self.grant_inner(store, account, product, cost, marks, &[]);
        given.map_err(|error| match error {
            GiveError::NoRoom => PurchaseRefusal::NotAllowed,
            GiveError::Refused(refusal) => refusal,
        })
    }

    /// [`WorldHost::grant_marked`], which also writes the claims `claims` in its commit, told
    /// [`GiveError::NoRoom`] apart.
    ///
    /// # Errors
    ///
    /// [`GiveError::NoRoom`] when the items do not fit, else as [`WorldHost::grant_product`].
    pub(super) fn grant_inner(
        &mut self,
        store: &mut Store,
        account: AccountId,
        product: &Product,
        cost: Cost,
        marks: &[(&str, &serde_json::Value)],
        claims: &[ClaimWrite<'_>],
    ) -> Result<Given, GiveError> {
        // What it puts in the bag moves the objectives at once, a claim's toward an adventure's
        // next step (`bag`); a purchase's price is no use, an admin's grant no play.
        let cause = match cost {
            Cost::Admin(_) => BagCause::Moved,
            Cost::Paid(..) => BagCause::Exchanged,
            Cost::Item(..) | Cost::Claimed(_) | Cost::Claim => BagCause::Play,
        };
        self.moved_by(cause, |host| {
            host.give_product(store, account, product, cost, (marks, claims))
        })
    }

    /// [`WorldHost::grant_inner`]'s give.
    fn give_product(
        &mut self,
        store: &mut Store,
        account: AccountId,
        product: &Product,
        cost: Cost,
        (marks, claims): (&[(&str, &serde_json::Value)], &[ClaimWrite<'_>]),
    ) -> Result<Given, GiveError> {
        use GiveError::Refused;
        use PurchaseRefusal::NotAllowed;
        let content = Arc::clone(self.registry.content());
        let in_world = |host: &Self, session: SessionId| {
            let member = host.members.get(&session)?;
            let here = member.account == account && host.registry.world_of(session).is_some();
            here.then_some((session, member.entity))
        };
        let (shown, price, spent) = match cost {
            Cost::Paid(session, currency, price) => {
                let buyer = in_world(self, session).ok_or(Refused(NotAllowed))?;
                (Some(buyer), (currency, price), None)
            }
            Cost::Item(session, item) => {
                let user = in_world(self, session).ok_or(Refused(NotAllowed))?;
                (Some(user), (Currency::Credits, 0), Some(item))
            }
            Cost::Claimed(session) => {
                let player = in_world(self, session).ok_or(Refused(NotAllowed))?;
                (Some(player), (Currency::Credits, 0), None)
            }
            Cost::Admin(_) | Cost::Claim => {
                let session = self.session_of_account(account);
                let shown = session.and_then(|session| in_world(self, session));
                (shown, (Currency::Credits, 0), None)
            }
        };
        let admin = if let Cost::Admin(actor) = cost {
            Some(actor)
        } else {
            None
        };
        let claim = matches!(cost, Cost::Claim | Cost::Claimed(_));
        let known = self.stored_recipes(store, account);
        let held = store.wallets().entitlements(account);
        let held = held.map_err(|_| Refused(NotAllowed))?;
        if product.once.as_ref().is_some_and(|key| held.contains(key)) {
            return Err(Refused(PurchaseRefusal::AlreadyOwn));
        }
        let owned = store.profile().owned_classes(account);
        let owned = owned.map_err(|_| Refused(NotAllowed))?;
        let entry = |kind: &str, key: &str| CollectionEntry {
            kind: kind.to_owned(),
            key: key.to_owned(),
            unlocked_at: Some(time::OffsetDateTime::now_utc()),
        };
        let (mut items, mut unlocks) = (BTreeMap::<&str, u32>::new(), Vec::new());
        // A class new to the account brings its starter weapon (`Registry::grant_class`).
        let mut weapons = Vec::new();
        let players = self.entry.players();
        let mut given: Vec<(i64, &str)> = (product.collectables.iter())
            .map(|(kind, key)| (*kind, key.as_str()))
            .collect();
        let (mut expansions, mut slots) = (0_u32, 0_u32);
        let mut limits = BTreeMap::<&str, u32>::new();
        for (kind, target, count) in &product.grants {
            let recipe = content.recipes.get(target);
            let lacked = recipe.filter(|r| r.needs_unlock && !known.contains(&r.id));
            let class = target.to_ascii_lowercase();
            match *kind {
                GRANT_ITEM => *items.entry(target).or_default() += count,
                GRANT_RECIPE if lacked.is_some() => unlocks.push(entry(RECIPE_COLLECTION, target)),
                GRANT_EXPANSION => expansions = expansions.saturating_add(*count),
                GRANT_AUCTION_SLOT => slots = slots.saturating_add(*count),
                GRANT_ITEM_LIMIT_EXPANSION => *limits.entry(target).or_default() += count,
                GRANT_PLAYER_CLASS if !owned.contains(&class) => {
                    unlocks.push(entry(CLASS_COLLECTION, &class));
                    let id = content.classes.by_key(&class).map(|class| class.id);
                    weapons.extend(id.and_then(|id| self.starter_weapon(id)));
                }
                // A recipe the account knows, a class it owns: nothing more to give.
                GRANT_RECIPE | GRANT_PLAYER_CLASS => {}
                _ => match granted_collectable(players, *kind, target) {
                    Some(found) => given.push(found),
                    // The load check leaves such a product out (`Catalog::load`); never silent.
                    None => {
                        warn!(product = %product.id, kind = *kind, %target, "a store grant trvd cannot give, left out")
                    }
                },
            }
        }
        // The collectables it gives the account has not earned, kept as rows in its commit.
        let earned = self.stored_collected(store, account);
        let collected = players.collectables_given(given).into_iter();
        let collected: Vec<(i64, String)> = collected
            .filter(|(kind, key)| !players.earned_of(&earned, *kind, key))
            .collect();
        let names = collected
            .iter()
            .filter_map(|(kind, key)| Some(entry(CollectionKindName::of(*kind)?.as_str(), key)));
        unlocks.extend(names);
        // A claim pays more by the Dragon Coin Boosts its player holds (`doublers`).
        let doubled = (shown.filter(|_| claim))
            .and_then(|(session, _)| self.doubled(store, session, account, &items));
        for (item, extra) in doubled.iter().flat_map(|doubled| &doubled.extra) {
            *items.entry(item).or_default() += extra;
        }
        let doubled_marks = doubled.iter().flat_map(|doubled| &doubled.marks);
        // A bag expansion grows a new account's bags a step, its size kept with the purchase
        // (libretrv_world::new_start); bags at their largest take none.
        let bags = self.registry.expanded_bags(store, account, expansions);
        let bags = bags.map_err(|_| Refused(NotAllowed))?;
        let bag_mark = bags.map(|size| serde_json::json!(size));
        let bag_marks = bag_mark.iter().map(|size| (new_start::BAG_SLOTS_KEY, size));
        // Listing slots bought, their total kept with the purchase; none past the client's 36.
        let slot_total = (slots > 0)
            .then(|| {
                let had: u32 = self.stored_extra(store, account, BOUGHT_SLOTS_KEY);
                let most = content.trading.market.buyable_slots();
                (had < most).then(|| had.saturating_add(slots).min(most))
            })
            .flatten();
        let slot_mark = slot_total.map(|total| serde_json::json!(total));
        let slot_marks = slot_mark.iter().map(|total| (BOUGHT_SLOTS_KEY, total));
        // Carry limits expanded, the account's expansions kept with the grant (`carry`); none
        // past a row's most.
        let expanded = (!limits.is_empty())
            .then(|| self.expanded(store, account, limits.iter().map(|(p, n)| (*p, *n))))
            .flatten();
        let limit_mark = expanded
            .as_ref()
            .map(|expanded| serde_json::json!(expanded));
        let limit_marks = limit_mark.iter().map(|kept| (carry::EXPANSIONS_KEY, kept));
        let marks: Vec<(&str, &serde_json::Value)> = (marks.iter().copied())
            .chain(bag_marks)
            .chain(slot_marks)
            .chain(limit_marks)
            .chain(doubled_marks.map(|(key, value)| (*key, value)))
            .collect();
        // A boost bought while one of its kind runs (FACT reason 12).
        if let Cost::Paid(session, ..) = cost
            && items
                .keys()
                .any(|item| self.registry.boosting(session, item, Instant::now()))
        {
            return Err(Refused(PurchaseRefusal::CurrentlyActive));
        }
        let catalog = self.catalog.clone();
        let patron = catalog.as_deref().and_then(Catalog::patron);
        let now_ms = self.registry.wall_ms(Instant::now());
        let days = product.patron_days;
        let timed = patron.filter(|_| days > 0);
        let timed = timed.map(|(key, _)| Timed { key, days, now_ms });
        let gives_money = product.gives_credits > 0 || product.gives_cubits > 0;
        let nothing = items.is_empty()
            && unlocks.is_empty()
            && bags.is_none()
            && slot_total.is_none()
            && expanded.is_none();
        if nothing && !gives_money && timed.is_none() {
            return Err(Refused(PurchaseRefusal::AlreadyOwn));
        }
        let receipt = matches!(cost, Cost::Paid(..)) && !items.is_empty();
        let receipt = receipt.then(|| {
            let items = items
                .iter()
                .map(|(&item, &n)| (item.to_owned(), n))
                .collect();
            let text = protocol::PURCHASE_TEXT.to_owned();
            let adhoc = AdHoc { items, text };
            ClaimRow {
                adhoc: serde_json::to_value(adhoc).ok(),
                state: CLAIMED,
                ..new_row(now_ms)
            }
        });
        let mut claims = claims.to_vec();
        claims.extend(receipt.as_ref().map(ClaimWrite::Add));
        let stacks: Vec<ItemStack> = items
            .into_iter()
            .map(|(p, n)| ItemStack::new(p, n))
            .collect();
        // A purchase's buy-once key passes a pending stage: 0xA6 f12 in its answer's frame, then f8
        // in the next, f12 emptied (OBSERVED, na's free class coin deal). The unlocks' update
        // leaves it out.
        let pending: BTreeSet<String> = (product.once.clone())
            .filter(|_| matches!(cost, Cost::Paid(..)))
            .into_iter()
            .collect();
        let before = shown.and_then(|(session, entity)| {
            let mut before = self.player_profile(store, session)?;
            before.entitlements.extend(pending.iter().cloned());
            Some((before, self.own_ids(entity)))
        });
        let starter = self.entry.starter_items();
        let commit = |store: &mut Store, filled: &[_], emptied: &[_]| {
            let purchase = Purchase {
                unlocks: &unlocks,
                filled,
                emptied,
                credits: product.gives_credits,
                cubits: product.gives_cubits,
                once: product.once.as_deref(),
                timed,
                admin,
                used: spent.is_some(),
                claim,
                marks: &marks,
                claims: &claims,
            };
            let wallet = store.wallets().buy(account, &product.id, price, &purchase);
            wallet.map_err(|error| GrantError::World(WorldError::Store(error)))
        };
        let stacks = (spent, &stacks[..], &weapons[..], bags);
        let granted = self
            .registry
            .grant_items_with(store, account, stacks, &starter, commit);
        let (change, wallet) = match granted {
            Ok(granted) => granted,
            Err(GrantError::World(WorldError::Store(StoreError::InsufficientFunds { .. }))) => {
                return Err(Refused(PurchaseRefusal::InsufficientFunds));
            }
            Err(GrantError::World(WorldError::Store(error))) => {
                warn!(account = %account, %error, "a store product not given");
                return Err(Refused(NotAllowed));
            }
            Err(GrantError::Refused(InventoryRefusal::NoRoom)) => return Err(GiveError::NoRoom),
            Err(error) => {
                debug!(account = %account, %error, "a store product not given");
                return Err(Refused(NotAllowed));
            }
        };
        if let Cost::Paid(session, ..) = cost {
            self.count_purchase(session);
        }
        let began = timed.is_some_and(|timed| self.lengthened(store, account, timed.key));
        if let Some(total) = slot_total {
            self.slots_bought(store, account, total);
        }
        if let Some(expanded) = expanded {
            self.expansions_changed(account, expanded, shown);
        }
        let Some((session, entity)) = shown else {
            return Ok(Given {
                online: false,
                update: None,
                settled: None,
                doubled,
            });
        };
        let own = |out: &libretrv_world::Outgoing| {
            out.to == session && matches!(out.event, WorldEvent::InventoryChanged { .. })
        };
        let others = change.events.into_iter().filter(|out| !own(out)).collect();
        self.route(others, None);
        let build = |wallet: &Wallet, claims: Option<&Delta>| {
            let items = &content.items;
            let shown = (wallet, &pending);
            let update = protocol::bought_update(entity.0, &change.update, shown, items, claims);
            update
                .inspect_err(|error| error!(%error, "a purchase's own update did not build"))
                .ok()
        };
        // An admin's grant has no answer to carry its update, so it is told here, before what it
        // unlocks.
        let told = admin.is_some();
        if told && let Some(update) = build(&wallet, None) {
            self.deliver_frame(session, vec![update], Delivery::Reliable);
        }
        if let Some((before, ids)) =
            before.filter(|_| !unlocks.is_empty() || product.once.is_some() || began)
        {
            let learnt: Vec<String> = (unlocks.iter())
                .filter(|unlock| unlock.kind == RECIPE_COLLECTION)
                .filter_map(|unlock| Some(content.recipes.get(&unlock.key)?.id.clone()))
                .collect();
            // What an admin grants pays no mastery.
            let play = admin.is_none();
            let earned = (&learnt[..], &collected[..]);
            self.show_unlocked(store, session, (&before, &ids), earned, play);
        }
        if unlocks.iter().any(|unlock| unlock.kind == CLASS_COLLECTION) {
            self.class_badges_due(session);
        }
        if let Some((_, level)) = patron.filter(|_| began) {
            self.tell_patron(session, level);
        }
        // The wallet after the mastery rewards the unlocks may have paid (`WorldHost::pay_mastery`).
        let wallet = store.wallets().get(account).unwrap_or(wallet);
        // Listed after any claims the unlocks gave, which their own updates told.
        let receipt = receipt.and_then(|receipt| self.list_new(store, account, vec![receipt]));
        let held = (!pending.is_empty())
            .then(|| self.player_profile(store, session))
            .flatten();
        let settled = held.and_then(|profile| {
            let settled = protocol::entitlements_settled(entity.0, &profile.entitlements);
            settled
                .inspect_err(|error| error!(%error, "a purchase's entitlements did not settle"))
                .ok()
        });
        Ok(Given {
            online: true,
            update: build(&wallet, receipt.as_ref()).filter(|_| !told),
            settled,
            doubled,
        })
    }

    /// `session`'s player's `Grant` of its item `item`: the product of
    /// the catalogue a coin's `pick` names on its page, or an unlocker's own; `None`, nothing
    /// changed, for an item that gives nothing.
    pub(crate) fn grant_from_item(
        &mut self,
        store: &mut Store,
        session: SessionId,
        item: i64,
        pick: Option<&str>,
    ) -> Option<ItemGiven> {
        let catalog = self.catalog.clone()?;
        let account = self.members.get(&session)?.account;
        let item = EntityId(u64::try_from(item).ok()?);
        let (_, _, slot) = self.registry.inventory(session)?.usable(item)?;
        let content = Arc::clone(self.registry.content());
        let def = content.items.get(&slot.item.prefab)?;
        let product = match (def.store_item.as_ref()?, pick) {
            (StoreItem::Coin(page), Some(pick)) => catalog.unlock(pick, Some(page)),
            (StoreItem::Unlocker { product, .. }, None) => catalog.unlock(product, None),
            _ => None,
        }?;
        let given = self.grant_product(store, account, &product, Cost::Item(session, item));
        let given = given
            .inspect_err(|reason| debug!(?reason, "an item's grant refused"))
            .inspect_err(|reason| self.count_refused(reason))
            .ok()?;
        let grants = &product.grants;
        let class = grants.iter().find(|(kind, ..)| *kind == GRANT_PLAYER_CLASS);
        let class = class.and_then(|(_, name, _)| {
            let class = content.classes.by_key(&name.to_ascii_lowercase())?.id;
            Some((class, self.classes.wire(class)?))
        });
        let switch = class.and_then(|(class, wire)| {
            let switch = self.switch_to(store, session, class, wire, &InventoryUpdate::default());
            switch
                .inspect_err(|error| warn!(%error, "a class an item gave not switched to"))
                .ok()
        });
        Some(ItemGiven {
            update: given.update,
            switch,
        })
    }

    /// Gives `session`'s player the store product `id` of an unlocker used on grant (`bag`), free,
    /// as its use from the bag gives it ([`WorldHost::grant_from_item`]); nothing without a
    /// catalog or for a product it does not hold.
    pub(super) fn give_granted_product(&mut self, store: &mut Store, session: SessionId, id: &str) {
        let Some(catalog) = self.catalog.clone() else {
            return;
        };
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return;
        };
        let Some(product) = catalog.unlock(id, None) else {
            debug!(
                product = id,
                "an unlocker used on grant names no product the store holds"
            );
            return;
        };
        if let Err(reason) = self.grant_product(store, account, &product, Cost::Claimed(session)) {
            debug!(
                ?reason,
                product = id,
                "an unlocker used on grant gave nothing"
            );
            self.count_refused(&reason);
        }
    }

    /// `session`'s player's purchase of the class product `id` of the class page in the currency
    /// `code`: its price there taken and the class given as an item gives it
    /// ([`WorldHost::grant_product`]: in one store transaction, the starter weapon in its empty
    /// slot), then made active as a switch makes it ([`WorldHost::switch_class`]). What the grant
    /// tells the buyer is held for its connection ([`ClassBought::told`]), which sends it before
    /// the switch's own update: it shows the old class still active, and after the switch's
    /// update it would undo it. `None`, nothing taken, when the account owns the class already.
    ///
    /// # Errors
    ///
    /// The [`PurchaseRefusal`] the purchase gets, nothing taken and nothing given:
    /// `ProductNotFound` for a product that is no class of the page, `InvalidCurrency` for a
    /// currency it has no price in, [`WorldHost::grant_product`]'s (`InsufficientFunds` when the
    /// balance does not hold the price).
    pub(crate) fn buy_class(
        &mut self,
        store: &mut Store,
        session: SessionId,
        (id, code): (&[u8], &[u8]),
    ) -> Result<Option<ClassBought>, PurchaseRefusal> {
        use PurchaseRefusal::{InvalidCurrency, NotAllowed, ProductNotFound};
        let catalog = self.catalog.clone().ok_or(ProductNotFound)?;
        let (product, key) = catalog.class_sale(id).ok_or(ProductNotFound)?;
        let account = self.members.get(&session).ok_or(NotAllowed)?.account;
        let classes = &self.registry.content().classes;
        let class = classes.by_key(key).map(|class| class.id);
        let class = class.ok_or(ProductNotFound)?;
        let wire = self.classes.wire(class).ok_or(ProductNotFound)?;
        let owned = store
            .profile()
            .owned_classes(account)
            .map_err(|_| NotAllowed)?;
        if owned.iter().any(|owned| owned == key) {
            return Ok(None);
        }
        let (currency, paid) = product.cost(code).ok_or(InvalidCurrency)?;
        let cost = Cost::Paid(session, currency, paid);
        // The grant as one pass, the buyer's part of it held; the others' goes now.
        self.end_pass();
        self.pass = Some(BTreeMap::new());
        let given = self.grant_product(store, account, &product, cost);
        let held = self.pass.as_mut().and_then(|pass| pass.get_mut(&session));
        let told = held.map(|held| std::mem::take(&mut held.world));
        self.end_pass();
        let given = given?;
        let switch = self.switch_to(store, session, class, wire, &InventoryUpdate::default());
        let switch = switch
            .inspect_err(|error| warn!(%error, "a bought class not switched to"))
            .ok();
        let told = told.unwrap_or_default().into_iter();
        Ok(Some(ClassBought {
            paid,
            told: told.map(|(message, _)| message).collect(),
            update: given.update,
            switch,
        }))
    }
}

impl WorldHost {
    /// When `account`'s Patron ends, Unix milliseconds, for its player
    /// entering a world: one that ended goes from the store first; `None` when it is no Patron or
    /// the store's row does not read.
    pub(super) fn patron_at_join(&self, store: &mut Store, account: AccountId) -> Option<i64> {
        let (key, _) = self.catalog.as_deref()?.patron()?;
        let now = self.registry.wall_ms(Instant::now());
        let ends = store.wallets().ends(account, key);
        let ends = ends.inspect_err(|error| warn!(%error, "a Patron did not read"));
        let ends = ends.ok()??;
        if ends > now {
            return Some(ends);
        }
        if let Err(error) = store.wallets().expire(account, key, now) {
            warn!(account = %account, %error, "an ended Patron not removed");
        }
        None
    }

    /// `session`'s player's Patron level, which its own 0x00 f26 shows: the data's while its
    /// Patron lasts, else 0.
    pub(super) fn patron_level(&self, session: SessionId) -> i64 {
        let patron = self.members.get(&session).and_then(|member| member.patron);
        let catalog = patron.and(self.catalog.as_deref());
        let patron = catalog.and_then(Catalog::patron);
        patron.map_or(0, |(_, level)| level)
    }

    /// Keeps for `account`'s player the end of its Patron `key` as the store has it now; whether
    /// its Patron began, its player no Patron before.
    fn lengthened(&mut self, store: &mut Store, account: AccountId, key: &str) -> bool {
        let ends = store.wallets().ends(account, key).ok().flatten();
        let session = self.session_of_account(account);
        let Some(member) = session.and_then(|session| self.members.get_mut(&session)) else {
            return false;
        };
        let began = member.patron.is_none() && ends.is_some();
        member.patron = ends;
        // Patron may meet a title's rule (`titles`).
        if let Some(tally) = member.tally.as_mut().filter(|_| began) {
            tally.due = true;
        }
        began
    }

    /// The modifiers a player's Patron gives its stats while it lasts, `on`; none
    /// otherwise.
    pub(super) fn patron_stats(&self, on: bool) -> Vec<Modifier> {
        let catalog = self.catalog.as_deref().filter(|_| on);
        catalog.map(Catalog::patron_stats).unwrap_or_default()
    }

    /// Tells `session`'s player its Patron level is now `level`, after the own update of its 0x00
    /// f26: `HandlePatronLevelChange`, then its stats and Daily Bonus.
    fn tell_patron(&mut self, session: SessionId, level: i64) {
        let Some(entity) = self.members.get(&session).map(|member| member.entity.0) else {
            return;
        };
        let told = protocol::patron_level_change(entity, level);
        self.deliver_frame(session, vec![told], Delivery::Reliable);
        self.tell_star_bar_patron(session, level > 0);
        let (weekday, patron) = (self.weekday(), level > 0);
        let given = vec![
            (Granted::Patron, self.patron_stats(patron)),
            (Granted::DailyBonus, self.daily_bonus_stats(weekday, patron)),
        ];
        match self.registry.set_granted_all(session, given) {
            Ok(events) => {
                self.route(events, None);
            }
            Err(error) => debug!(session = %session, %error, "no stats to set"),
        }
        if let Some(member) = self.members.get_mut(&session) {
            member.bonus_day = weekday;
        }
    }

    /// Ends the Patron of each player whose Patron ended by `now`, the registry's wall clock,
    /// as its next join would; a Patron the store still holds stays.
    pub(super) fn expire_patrons(&mut self, store: &mut Store, now: Instant) {
        let wall = self.registry.wall_ms(now);
        let ended = self.members.iter();
        let ended = ended.filter(|(_, member)| member.patron.is_some_and(|end| end <= wall));
        let ended: Vec<SessionId> = ended.map(|(session, _)| *session).collect();
        let catalog = self.catalog.clone().filter(|_| !ended.is_empty());
        let Some((key, level)) = catalog.as_deref().and_then(Catalog::patron) else {
            return;
        };
        for session in ended {
            let Some((account, entity)) = self.members.get(&session).map(|m| (m.account, m.entity))
            else {
                continue;
            };
            let ends = match store.wallets().expire(account, key, wall) {
                Ok(true) => Ok(None),
                // Its end moved since it was read.
                Ok(false) => store.wallets().ends(account, key),
                Err(error) => Err(error),
            };
            let ends = match ends {
                Ok(ends) => ends,
                Err(error) => {
                    warn!(account = %account, %error, "an ended Patron not removed");
                    continue;
                }
            };
            if let Some(member) = self.members.get_mut(&session) {
                member.patron = ends;
            }
            if ends.is_some() {
                continue;
            }
            let Some(after) = self.player_profile(store, session) else {
                continue;
            };
            let mut held = after.entitlements.clone();
            held.insert(key.to_owned());
            let chaos_factor = crate::world::content::ChaosFactorShown {
                bonus: catalog.as_deref().map_or(0, |c| c.patron_chaos_factor().0),
                ..after.chaos_factor
            };
            let before = after.clone().with_patron(level).with_entitlements(held);
            let before = before.with_chaos_factor(chaos_factor);
            self.send_changes(session, &before, &self.own_ids(entity), &after);
            self.tell_patron(session, 0);
        }
    }
}
