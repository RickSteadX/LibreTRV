//! Player trading: which items may trade, and the trade's
//! session at a trading post.
//!
//! **What may trade.**
//!
//! - [`transferable`] is the client's `FUN_1407682e0` (FACT): the item's 0x62 f14, [`trade_flag`]: the
//!   prefab's, true for an item data/trading.yaml's `trade.open_categories` or `trade.open_items`
//!   open (ours: the materials tab and the chance boxes), false for one of `trade.closed_item_types`
//!   (ours: all equippable gear), which trvd sends as the item's own f14 ([`flag_override`]);
//!   above rarity 12 (Radiant1) only a piece whose 0x100 f11 is false (trvd's Stellar and higher
//!   gear never trades); no running decay. The Marketplace lists on it ([`crate::market`]).
//! - [`tradable`] is `FUN_1407683a0` (FACT), the trade window's test: transferable and no
//!   `chaosLow` or `chaosHigh` tag.
//! - The trading post, [`TRADING_POST`], needs the TRV mastery its 0x1DE asks
//!   ([`post_mastery`], `MetaLevel` 20 in 103-457); its prefab is no item, so
//!   [`crate::WorldContent::trade_post_mastery`] is read from it directly.
//!
//! **The session** lives on the post's 0x3C (FACT), kept per world in [`Posts`]:
//!
//! - [`Registry::use_post`] lists a player at a post under the post's next key (from 1) and
//!   names the post in its Escrow's s1.0. [`Registry::initiate_trade`] takes two listed
//!   players into one trade under the initiator's key, both states 0.
//! - Each side offers stacks from its bag into its own Escrow ([`Registry::escrow_give`],
//!   [`Registry::escrow_take`]), locked in or accepted too (FACT: the Escrow's add and remove,
//!   `FUN_1406cfe90` and `FUN_1406cff60`, ask only that its player is in a trade at its post,
//!   `FUN_1407b3b00`). A change puts the changer's side to 0 and a partner's ACCEPT back to LOCK
//!   IN (a partner locked in stays so), and stamps the trade with the world clock (FACT
//!   `FUN_1407b4250`, the Escrow's change hook).
//! - [`Registry::lock_trade`] sets a side to LOCK IN, an accepted side too (FACT `FUN_1407b3ba0`);
//!   [`Registry::accept_trade`] accepts once the offers have stood more than
//!   `trade.accept_after_s` (FACT 1.5 s, `FUN_1407b2e20`), with no lock test (FACT
//!   `FUN_1407b2a60`). When both accepted, the two Escrows swap through
//!   [`Registry::commit_held`] with the trade's log and audit rows in one transaction; an
//!   untradable stack, a bag without room or a store failure ends the trade with reason 2 and
//!   changes nothing.
//! - [`Registry::cancel_trade`], and a leave ([`Registry::leave_posts`]), end the trade with no
//!   `TradeTerminated` at all; the partner, listed again under a new key, sees the entry go, which
//!   closes its window (FACT: `FUN_1407b2f30` ends it through `FUN_1407b30b0` with no event; the
//!   client's `FUN_1402a06f0` drops its trade at the entry's removal).
//! - The swap's end tells `TradeTerminated (key, 0 or 2)` to both sides first (FACT), then
//!   removes the trade's entry, clears the Escrows' s1.0
//!   and pours each Escrow back into its owner's bag. [`Registry::use_post`] and
//!   [`Registry::initiate_trade`] pour first too, as the client's session start does, and
//!   refuse with [`TradeRefusal::NoRoom`] while a stack does not fit.
//!
//! **The client must not crash**: its trade window reads the post's 0x3C with no null check
//! when it opens and at every `TradeTerminated` whose reason is not 0. So a post in use is never
//! taken away: its owner's pickup is refused ([`TradeRefusal::PostInUse`]), and every other
//! removal (its cornerstone picked up or moved, an admin's removal or reset) ends its trades first
//! ([`Registry::end_post`]); a world unloads only with no player left. The ends a removal makes
//! wait in [`Registry::take_trade_ends`], which the host sends as a frame of their own before the
//! removal's, and so does a leave's before the leaver's despawn. No nonzero `TradeTerminated` is
//! made for a post that is gone.

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};
use std::time::Instant;

use libretrv_content::tables::{ItemDef, Param, Requirement, item_rarity};
use libretrv_store::{Held, MovedStack, Store, WorldId};
use serde::Deserialize;
use tracing::{debug, warn};

use crate::data::DataError;
use crate::error::WorldError;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::grants::GrantError;
use crate::inventory::{
    ContainerKind, Inventory, InventoryRefusal, InventoryUpdate, Slot, decay_runs, row_data,
};
use crate::item_limits;
use crate::loot::ItemStack;
use crate::market::MarketRules;
use crate::objects::ObjectView;
use crate::registry::Registry;

/// The trading post's interactive, the entity a hub post spawns and a placed post spawns from
/// `placeable/tradingpost` (FACT, the install): the one prefab with the trade
/// session 0x3C.
pub const TRADING_POST: &str = "placeable/tradingpost_interactive";

/// The tags that keep an item out of a trade though it is transferable (FACT `FUN_14004a6e0`).
pub const CHAOS_TAGS: [&str; 2] = ["chaosLow", "chaosHigh"];

/// Whether an item of `def` in `stack` may leave its owner at `wall_ms`, Unix milliseconds: the
/// client's `FUN_1407682e0` (module docs). The rarity is the instance's 0x62 f9, the one trvd
/// sends: the rolled gear's or gem's when the stack holds it, else the prefab's; an item without
/// 0x100 counts as bound. The decay test is [`crate::inventory::decay_runs`].
#[must_use]
pub fn transferable(def: &ItemDef, stack: &ItemStack, wall_ms: i64) -> bool {
    let rarity = stack.data.rarity().unwrap_or(def.rarity);
    let unbound = def.gear.as_ref().is_some_and(|gear| !gear.bound);
    trade_flag(def)
        && (rarity <= item_rarity::RADIANT1 || unbound)
        && !decay_runs(def, &stack.decay, wall_ms)
}

/// The 0x62 f14 trvd holds for an item of `def`, whether it may trade and list: false for an item
/// type of data/trading.yaml's `trade.closed_item_types` (all equippable gear); a custom item's own
/// `tradable` (data/custom_items.yaml); true for a category of
/// `trade.open_categories` (the materials tab) or a path that fits one of `trade.open_items` (the
/// chance boxes); else the prefab's.
#[must_use]
pub fn trade_flag(def: &ItemDef) -> bool {
    let rules = &TradingData::builtin().trade;
    if rules.closed_item_types.contains(&def.item_type) {
        return false;
    }
    if let Some(tradable) = crate::custom_items::of(&def.path).and_then(|item| item.tradable) {
        return tradable;
    }
    def.tradable
        || rules.open_categories.contains(&def.category)
        || (rules.open_items.iter()).any(|pattern| crate::data::glob(pattern, &def.path))
}

/// The 0x62 f14 an item of `def` goes to the client with over its prefab's, when [`trade_flag`]
/// differs from it (`libretrvd`'s item overrides), so the client's tests read trvd's rule.
#[must_use]
pub fn flag_override(def: &ItemDef) -> Option<bool> {
    let flag = trade_flag(def);
    (flag != def.tradable).then_some(flag)
}

/// Whether an item of `def` in `stack` may go into a trade at `wall_ms`: [`transferable`] and no
/// tag of [`CHAOS_TAGS`] (ASCII case ignored), the client's `FUN_1407683a0` (FACT).
#[must_use]
pub fn tradable(def: &ItemDef, stack: &ItemStack, wall_ms: i64) -> bool {
    let chaos = |tag: &String| CHAOS_TAGS.iter().any(|c| c.eq_ignore_ascii_case(tag));
    transferable(def, stack, wall_ms) && !def.tags.iter().any(chaos)
}

/// The TRV mastery a post's interaction requirements `requirements` ask: the least bound of the
/// first `MetaLevel` node of the at-least mode (FACT, `{0: "MetaLevel", 0: 20}` in 103-457; the
/// modes are the requirement evaluator's); `None` when they ask none.
#[must_use]
pub fn post_mastery(requirements: &[Requirement]) -> Option<u32> {
    let at_least = |node: &&Requirement| {
        let mode = node.param(2);
        node.kind == "metalevel" && matches!(mode, None | Some(Param::Int(0)))
    };
    match requirements.iter().find(at_least)?.param(0)? {
        Param::Int(level) => u32::try_from(*level).ok(),
        _ => None,
    }
}

/// data/trading.yaml, read: what only the server decides of trading and the Marketplace, and the
/// exe's own constants (each row's source is beside it there).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TradingData {
    /// The trade's.
    pub trade: TradeRules,
    /// The Marketplace's.
    pub market: MarketRules,
}

/// data/trading.yaml's `trade`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TradeRules {
    /// Seconds an offer stands unchanged before ACCEPT counts (client-fixed).
    pub accept_after_s: f64,
    /// A player's Escrow slots, the stacks a side the trade window shows (client-fixed).
    pub escrow_slots: usize,
    /// The 0x62 categories whose items trade though their prefab says not ([`trade_flag`]).
    pub open_categories: Vec<String>,
    /// The prefab paths, `*` standing for any text, whose items trade though their prefab says not
    /// ([`trade_flag`]).
    pub open_items: Vec<String>,
    /// The item types that never trade, whatever their prefab says ([`trade_flag`]).
    pub closed_item_types: Vec<i64>,
}

const TRADING_YAML: &str = include_str!("../../../data/trading.yaml");

impl TradingData {
    /// The data file built into the binary.
    ///
    /// # Panics
    ///
    /// Never: the listing fee's test reads it.
    pub fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<TradingData> =
            LazyLock::new(|| TradingData::parse(TRADING_YAML).expect("built-in trading data"));
        &BUILTIN
    }

    /// The data of the file's text.
    ///
    /// # Errors
    ///
    /// A [`DataError`] for a text that does not parse, or a number past what the client holds:
    /// a negative wait, more listing slots than its 36, a price above 50,000,000, a quantity
    /// above 9,999, a listing of no days.
    pub fn parse(text: &str) -> Result<Self, DataError> {
        let data: Self = serde_norway::from_str(text)
            .map_err(|error| DataError(format!("trading.yaml: {error}")))?;
        let market = &data.market;
        let refused = [
            (
                !(0.0..).contains(&data.trade.accept_after_s),
                "trade.accept_after_s is below 0",
            ),
            (
                market.free_slots + market.granted_slots > MarketRules::LISTING_SLOTS,
                "market: more than 36 listing slots",
            ),
            (
                market.max_price > i64::from(libretrv_content::tables::MAX_PRICE),
                "market.max_price is above 50,000,000",
            ),
            (
                market.max_quantity > 9_999,
                "market.max_quantity is above 9,999",
            ),
            (market.listing_days == 0, "market.listing_days is 0"),
        ];
        match refused.into_iter().find(|(refused, _)| *refused) {
            Some((_, why)) => Err(DataError(format!("trading.yaml: {why}"))),
            None => Ok(data),
        }
    }
}

// the trade's session at a post

/// A side's state in a trade, `KTradeAcceptState` (FACT enum 0x14135c4b0).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Accept {
    /// Still offering.
    #[default]
    None = 0,
    /// LOCK IN pressed.
    LockedIn = 1,
    /// ACCEPT pressed.
    Accepted = 2,
}

/// How a trade ends ([`Registry::end_trade`]).
#[derive(Clone, Copy, Debug)]
enum End {
    /// `by`'s cancel or leave: no `TradeTerminated`, its partner listed again.
    Cancelled { by: SessionId },
    /// The swap, made or failed: `TradeTerminated` with `reason` to both sides, and the
    /// failure's `cause`.
    Swapped {
        reason: Reason,
        cause: Option<TradeRefusal>,
    },
}

/// Why a trade ended: `TradeTerminated`'s reason (FACT `FUN_140394a10`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// The swap was made; the client shows nothing.
    Done = 0,
    /// `$TradingPost_TradeCanceled`: the post went (ours: a cancel or a leave sends none, FACT).
    Canceled = 1,
    /// `$TradingPost_TradeFailed`: the swap could not be made.
    Failed = 2,
}

impl Reason {
    /// The wire's code.
    #[must_use]
    pub fn code(self) -> i32 {
        self as i32
    }
}

/// Why a trade request changed nothing ([`crate::trade`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TradeRefusal {
    /// No trading post there, or the player is in no world.
    #[error("no trading post there")]
    NotAPost,
    /// The player's TRV mastery is below the post's.
    #[error("below the post's TRV mastery")]
    LowMastery,
    /// The player is not listed at the post.
    #[error("not listed at the post")]
    NotPending,
    /// The other player is not listed at the post.
    #[error("the other player is not listed at the post")]
    PartnerGone,
    /// The player is in no trade.
    #[error("not in a trade")]
    NotInTrade,
    /// The item may not trade ([`tradable`]).
    #[error("the item cannot be traded")]
    NotTradable,
    /// The Escrow's 16 slots are all taken.
    #[error("the offer holds the most stacks it may")]
    EscrowFull,
    /// A stack does not fit in its owner's or its taker's containers.
    #[error("no room for a stack")]
    NoRoom,
    /// The taker would hold more of an item than its carry limit ([`crate::item_limits`]).
    #[error("past an item's carry limit")]
    OverLimit,
    /// ACCEPT before the offers stood `trade.accept_after_s`.
    #[error("the offers changed too recently")]
    TooSoon,
    /// A pickup of a post that has players at it.
    #[error("the trading post is in use")]
    PostInUse,
    /// The store failed; nothing moved.
    #[error("the store failed")]
    Store,
    /// The inventory's own rules refuse the move.
    #[error("refused: {0}")]
    Refused(InventoryRefusal),
}

/// A player at a post: its session and its entity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trader {
    /// The session.
    pub session: SessionId,
    /// The player's entity.
    pub entity: EntityId,
}

/// One side of a trade as the post's s1.1 holds it: `{0: entity, 2: state}` (FACT schema).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SideState {
    /// The player's entity.
    pub entity: EntityId,
    /// Its state.
    pub state: Accept,
}

/// A change of a post's 0x3C, told to every player of its world as a map delta, never the map
/// whole: the client starts and ends trade mode on an entry's add and remove.
#[derive(Clone, Debug, PartialEq)]
pub enum PostChange {
    /// s1.0 gained `key`: `PendingPlayerAdded (entity)` and `{0: entity}`.
    Pending {
        /// The key.
        key: i64,
        /// The player.
        entity: EntityId,
    },
    /// s1.0 lost `key`: `PendingPlayerRemoved (entity)` and the entry's removal.
    Unpending {
        /// The key.
        key: i64,
        /// The player.
        entity: EntityId,
    },
    /// s1.1 gained the trade `key`, its initiator first, stamped `changed` (f2).
    Started {
        /// The key.
        key: i64,
        /// Both sides.
        sides: [SideState; 2],
        /// Its last change.
        changed: Instant,
    },
    /// The trade `key`'s states or stamp changed (its f0 whole, and f2).
    States {
        /// The key.
        key: i64,
        /// Both sides.
        sides: [SideState; 2],
        /// Its last change.
        changed: Instant,
    },
    /// s1.1 lost the trade `key`, after its `TradeTerminated`.
    Removed {
        /// The key.
        key: i64,
    },
}

/// A world's trading posts in use, by the post's entity (module docs).
#[derive(Debug, Default)]
pub struct Posts {
    posts: BTreeMap<EntityId, Post>,
}

/// One post's 0x3C s1: its listed players and its trades, each by its key.
#[derive(Debug)]
struct Post {
    /// The key the next listed player gets: a counter, +1 per add (FACT `FUN_1407b40f0`), from 1
    /// (the captured posts' maps are empty).
    next_key: i64,
    pending: BTreeMap<i64, Trader>,
    trades: BTreeMap<i64, Trade>,
}

impl Default for Post {
    fn default() -> Self {
        Self {
            next_key: 1,
            pending: BTreeMap::new(),
            trades: BTreeMap::new(),
        }
    }
}

impl Post {
    fn in_use(&self) -> bool {
        !self.pending.is_empty() || !self.trades.is_empty()
    }
}

/// A running trade: its initiator first, and its last change (s1.1 f2).
#[derive(Clone, Copy, Debug)]
struct Trade {
    sides: [Side; 2],
    changed: Instant,
}

impl Trade {
    fn shown(&self) -> [SideState; 2] {
        self.sides.map(|side| SideState {
            entity: side.trader.entity,
            state: side.state,
        })
    }
}

#[derive(Clone, Copy, Debug)]
struct Side {
    trader: Trader,
    state: Accept,
}

/// A post in use as an admin or a joiner reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct PostView {
    /// The post's entity.
    pub post: EntityId,
    /// Its listed players by key.
    pub pending: Vec<(i64, Trader)>,
    /// Its trades.
    pub trades: Vec<TradeView>,
}

/// A trade as [`PostView`] shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct TradeView {
    /// Its key.
    pub key: i64,
    /// Its sides, the initiator first, with their states.
    pub sides: [(Trader, Accept); 2],
    /// Its last change.
    pub changed: Instant,
}

impl Posts {
    /// Every post in use.
    #[must_use]
    pub fn views(&self) -> Vec<PostView> {
        let view = |(&post, entry): (&EntityId, &Post)| PostView {
            post,
            pending: entry.pending.iter().map(|(&k, &t)| (k, t)).collect(),
            trades: (entry.trades.iter())
                .map(|(&key, trade)| TradeView {
                    key,
                    sides: trade.sides.map(|side| (side.trader, side.state)),
                    changed: trade.changed,
                })
                .collect(),
        };
        let used = self.posts.iter().filter(|(_, entry)| entry.in_use());
        used.map(view).collect()
    }

    /// Where `session` stands: its post, and its pending key or its trade's key and side.
    fn place_of(&self, session: SessionId) -> Option<(EntityId, Place)> {
        self.posts.iter().find_map(|(&post, entry)| {
            let pending = entry.pending.iter().find(|(_, t)| t.session == session);
            if let Some((&key, _)) = pending {
                return Some((post, Place::Pending(key)));
            }
            entry.trades.iter().find_map(|(&key, trade)| {
                let side = trade
                    .sides
                    .iter()
                    .position(|s| s.trader.session == session)?;
                Some((post, Place::Trading { key, side }))
            })
        })
    }
}

/// Where a session stands at a post.
#[derive(Clone, Copy, Debug)]
enum Place {
    Pending(i64),
    Trading { key: i64, side: usize },
}

/// A stack of `count` of `slot`'s item, its data and decay kept.
fn stack_of(slot: &Slot, count: u32) -> ItemStack {
    ItemStack {
        prefab: slot.item.prefab.clone(),
        count,
        data: slot.item.data.clone(),
        decay: slot.item.decay.clone(),
    }
}

/// What an Escrow holds, slot by slot.
fn offered(inventory: &Inventory) -> Vec<Slot> {
    let escrow = inventory.container(ContainerKind::Escrow);
    escrow.map_or_else(Vec::new, |escrow| {
        escrow.slots().flatten().cloned().collect()
    })
}

/// Empties `inventory`'s Escrow, its last slot first.
fn empty_escrow(inventory: &mut Inventory) -> Result<InventoryUpdate, InventoryRefusal> {
    let mut update = InventoryUpdate::default();
    let held: Vec<(usize, u32)> = (inventory.container(ContainerKind::Escrow))
        .map(|escrow| {
            let slots = escrow.slots().enumerate();
            slots
                .filter_map(|(at, slot)| Some((at, slot.as_ref()?.count)))
                .collect()
        })
        .unwrap_or_default();
    for (at, count) in held.into_iter().rev() {
        update.merge(inventory.take_offer(at, count)?);
    }
    Ok(update)
}

/// The refusal a failed swap's `commit_held` error stands for.
fn swap_refusal(error: &GrantError) -> TradeRefusal {
    match error {
        GrantError::Refused(InventoryRefusal::NoRoom) => TradeRefusal::NoRoom,
        GrantError::Refused(refusal) => TradeRefusal::Refused(*refusal),
        GrantError::World(_) => TradeRefusal::Store,
    }
}

impl Registry {
    /// The posts of `world` in use.
    #[must_use]
    pub fn trade_posts(&self, world: WorldId) -> Vec<PostView> {
        self.posts.get(&world).map_or_else(Vec::new, Posts::views)
    }

    /// Whether the post `post` has a listed player or a trade (module docs).
    #[must_use]
    pub fn post_in_use(&self, post: EntityId) -> bool {
        let entry = self.posts.values().find_map(|posts| posts.posts.get(&post));
        entry.is_some_and(Post::in_use)
    }

    /// `session`'s player, at TRV mastery `mastery`, uses the post `post` at `now`: any trade or
    /// listing of its ends first ([`Registry::cancel_trade`]), its Escrow pours back, and it is
    /// listed at the post under the post's next key, its Escrow naming the post. The host
    /// finds the post (a hub entry's spawn or a placed object of [`TRADING_POST`]).
    ///
    /// # Errors
    ///
    /// [`TradeRefusal::NotAPost`] for a player in no world or a placed object of another prefab,
    /// [`TradeRefusal::LowMastery`] below [`crate::WorldContent::trade_post_mastery`], and
    /// [`TradeRefusal::NoRoom`] while a stack of its Escrow does not fit its bag; nothing
    /// changes then.
    pub fn use_post(
        &mut self,
        session: SessionId,
        post: EntityId,
        mastery: u32,
        now: Instant,
    ) -> Result<Vec<Outgoing>, TradeRefusal> {
        let (world, trader) = self.trader(session).ok_or(TradeRefusal::NotAPost)?;
        let instance = self.instance(world).ok_or(TradeRefusal::NotAPost)?;
        let other = |object: &ObjectView| {
            object.entity == Some(post) && !object.path.eq_ignore_ascii_case(TRADING_POST)
        };
        if instance.objects().any(other) {
            return Err(TradeRefusal::NotAPost);
        }
        let need = self.content().trade_post_mastery;
        if need.is_some_and(|need| mastery < need) {
            return Err(TradeRefusal::LowMastery);
        }
        if !self.pours_whole(session, now) {
            return Err(TradeRefusal::NoRoom);
        }
        let mut events = self.cancel_trade(session, now);
        events.extend(self.pour_back(session, now));
        events.extend(self.list_at(world, post, trader));
        let named = WorldEvent::EscrowPost {
            player: trader.entity,
            post: Some(post),
        };
        events.push(Outgoing::new(session, named));
        Ok(events)
    }

    /// `session`'s player, listed at `post`, starts a trade at `now` with the player of entity
    /// `other`, listed there too: both Escrows pour back, both leave the list, and the trade
    /// takes the initiator's key, both states 0.
    ///
    /// # Errors
    ///
    /// [`TradeRefusal::NotPending`] when the player is not listed at `post`,
    /// [`TradeRefusal::PartnerGone`] when `other` is not (or is the player itself), and
    /// [`TradeRefusal::NoRoom`] while a stack of either Escrow does not fit; nothing changes then.
    pub fn initiate_trade(
        &mut self,
        session: SessionId,
        post: EntityId,
        other: EntityId,
        now: Instant,
    ) -> Result<Vec<Outgoing>, TradeRefusal> {
        let world = self.world_of(session).ok_or(TradeRefusal::NotPending)?;
        let entry = (self.posts.get(&world))
            .and_then(|posts| posts.posts.get(&post))
            .ok_or(TradeRefusal::NotPending)?;
        let listed = |pick: &dyn Fn(&Trader) -> bool| {
            let mut pending = entry.pending.iter();
            pending.find(|(_, t)| pick(t)).map(|(&key, &t)| (key, t))
        };
        let (mine, me) = listed(&|t| t.session == session).ok_or(TradeRefusal::NotPending)?;
        let (theirs, partner) = listed(&|t| t.entity == other && t.session != session)
            .ok_or(TradeRefusal::PartnerGone)?;
        if !self.pours_whole(session, now) || !self.pours_whole(partner.session, now) {
            return Err(TradeRefusal::NoRoom);
        }
        let mut events = self.pour_back(session, now);
        events.extend(self.pour_back(partner.session, now));
        let side = |trader| Side {
            trader,
            state: Accept::None,
        };
        let trade = Trade {
            sides: [side(me), side(partner)],
            changed: now,
        };
        if let Some(entry) = self.post_mut(world, post) {
            entry.pending.remove(&mine);
            entry.pending.remove(&theirs);
            entry.trades.insert(mine, trade);
        }
        for (key, trader) in [(mine, me), (theirs, partner)] {
            let entity = trader.entity;
            let gone = PostChange::Unpending { key, entity };
            events.extend(self.tell_post(world, post, gone));
        }
        let started = PostChange::Started {
            key: mine,
            sides: trade.shown(),
            changed: now,
        };
        events.extend(self.tell_post(world, post, started));
        Ok(events)
    }

    /// `session`'s player, in a trade, offers `count` of the item in slot `at` of `from` at `now`:
    /// into its Escrow ([`Inventory::into_escrow`]), noted as any move of its own; the trade's
    /// states and stamp change as the module docs say. How the client names `from` and `at` is
    /// the host's.
    ///
    /// # Errors
    ///
    /// [`TradeRefusal::NotInTrade`], [`TradeRefusal::NotTradable`] for an item that may not trade
    /// ([`tradable`]), [`TradeRefusal::EscrowFull`] with its 16 stacks offered, and the
    /// inventory's own refusals ([`TradeRefusal::Refused`]: no item there, a count of 0, above the
    /// stack or above 9,999); nothing changes then.
    pub fn escrow_give(
        &mut self,
        session: SessionId,
        from: ContainerKind,
        at: usize,
        count: u32,
        now: Instant,
    ) -> Result<Vec<Outgoing>, TradeRefusal> {
        let (world, post, key, _) = self.trading(session)?;
        if count > ContainerKind::Escrow.stack_limit() {
            return Err(TradeRefusal::Refused(InventoryRefusal::BadCount));
        }
        let content = Arc::clone(self.content());
        let ids = self.entity_ids().clone();
        let wall = self.wall_ms(now);
        let player = self.player(session).ok_or(TradeRefusal::NotInTrade)?;
        let slot = (player.inventory.container(from))
            .and_then(|container| container.get(at))
            .ok_or(TradeRefusal::Refused(InventoryRefusal::NoItem))?;
        let stack = stack_of(slot, count);
        let def = content.items.get(&stack.prefab);
        if !def.is_some_and(|def| tradable(def, &stack, wall)) {
            return Err(TradeRefusal::NotTradable);
        }
        let player = self.player_mut(session).ok_or(TradeRefusal::NotInTrade)?;
        let update = (player.inventory)
            .into_escrow(from, at, count, &content.items, &ids)
            .map_err(|refusal| match refusal {
                InventoryRefusal::NoRoom => TradeRefusal::EscrowFull,
                refusal => TradeRefusal::Refused(refusal),
            })?;
        Ok(self.offer_changed(world, post, key, session, update, now))
    }

    /// `session`'s player, in a trade, takes `count` of its Escrow's slot `at` back at `now`, into
    /// the container its category names ([`Inventory::out_of_escrow`]); the trade's states and
    /// stamp change as the module docs say. How the client asks it is the host's.
    ///
    /// # Errors
    ///
    /// [`TradeRefusal::NotInTrade`], [`TradeRefusal::NoRoom`], and the inventory's own refusals
    /// ([`TradeRefusal::Refused`]); nothing changes then.
    pub fn escrow_take(
        &mut self,
        session: SessionId,
        at: usize,
        count: u32,
        now: Instant,
    ) -> Result<Vec<Outgoing>, TradeRefusal> {
        let (world, post, key, _) = self.trading(session)?;
        let content = Arc::clone(self.content());
        let ids = self.entity_ids().clone();
        let wall = self.wall_ms(now);
        let player = self.player_mut(session).ok_or(TradeRefusal::NotInTrade)?;
        let update = (player.inventory)
            .out_of_escrow(at, count, &content.items, &ids, wall)
            .map_err(|refusal| match refusal {
                InventoryRefusal::NoRoom => TradeRefusal::NoRoom,
                refusal => TradeRefusal::Refused(refusal),
            })?;
        Ok(self.offer_changed(world, post, key, session, update, now))
    }

    /// `session`'s player locks its offer in (`LockInventory`), an accepted side too (FACT
    /// `FUN_1407b3ba0`); a side locked in already changes nothing.
    ///
    /// # Errors
    ///
    /// [`TradeRefusal::NotInTrade`].
    pub fn lock_trade(&mut self, session: SessionId) -> Result<Vec<Outgoing>, TradeRefusal> {
        let (world, post, key, side) = self.trading(session)?;
        let Some(trade) = self.trade_mut(world, post, key) else {
            return Err(TradeRefusal::NotInTrade);
        };
        let mine = &mut trade.sides[side].state;
        if *mine == Accept::LockedIn {
            return Ok(Vec::new());
        }
        *mine = Accept::LockedIn;
        let (sides, changed) = (trade.shown(), trade.changed);
        let states = PostChange::States {
            key,
            sides,
            changed,
        };
        Ok(self.tell_post(world, post, states))
    }

    /// `session`'s player accepts at `now` (`AcceptOffer`) once the offers have stood more than
    /// `trade.accept_after_s`, locked in or not (FACT `FUN_1407b2a60`). When both have
    /// accepted, the two Escrows swap in one commit with the trade's log and audit rows
    /// ([`libretrv_store::Trades::commit`]), and the trade ends with reason 0; a stack no
    /// longer tradable, a side past an item's carry limit ([`crate::item_limits`]), a bag
    /// without room for the other's offer, or a store failure ends it with reason 2, nothing
    /// moved and each offer poured back. An accepted side's repeat changes nothing.
    ///
    /// # Errors
    ///
    /// [`TradeRefusal::NotInTrade`] and [`TradeRefusal::TooSoon`]; nothing changes then.
    pub fn accept_trade(
        &mut self,
        store: &mut Store,
        session: SessionId,
        now: Instant,
    ) -> Result<Vec<Outgoing>, TradeRefusal> {
        let (world, post, key, side) = self.trading(session)?;
        let wait = self.content().trading.trade.accept_after_s;
        let Some(trade) = self.trade_mut(world, post, key) else {
            return Err(TradeRefusal::NotInTrade);
        };
        let theirs = trade.sides[1 - side].state;
        if trade.sides[side].state == Accept::Accepted {
            return Ok(Vec::new());
        }
        if now.saturating_duration_since(trade.changed).as_secs_f64() <= wait {
            return Err(TradeRefusal::TooSoon);
        }
        trade.sides[side].state = Accept::Accepted;
        if theirs == Accept::Accepted {
            return Ok(self.swap(store, world, post, key, now));
        }
        let (sides, changed) = (trade.shown(), trade.changed);
        let states = PostChange::States {
            key,
            sides,
            changed,
        };
        Ok(self.tell_post(world, post, states))
    }

    /// `session`'s player cancels at `now` (`CancelTrade`): in a trade, the trade ends with no
    /// `TradeTerminated` (FACT `FUN_1407b2f30`), the partner listed again under a new key; only
    /// listed, it leaves the list. Its Escrow names no post then. Nothing for a player at no post.
    pub fn cancel_trade(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        let Some(world) = self.world_of(session) else {
            return Vec::new();
        };
        let place = self
            .posts
            .get(&world)
            .and_then(|posts| posts.place_of(session));
        match place {
            Some((post, Place::Trading { key, .. })) => {
                self.end_trade(world, post, key, End::Cancelled { by: session }, now)
            }
            Some((post, Place::Pending(key))) => {
                let trader = self
                    .post_mut(world, post)
                    .and_then(|entry| entry.pending.remove(&key));
                let Some(trader) = trader else {
                    return Vec::new();
                };
                let entity = trader.entity;
                let mut events = self.tell_post(world, post, PostChange::Unpending { key, entity });
                events.push(Outgoing::new(
                    session,
                    WorldEvent::EscrowPost {
                        player: entity,
                        post: None,
                    },
                ));
                events
            }
            None => Vec::new(),
        }
    }

    /// What `session`'s leave at `now` does at its post, as [`Registry::cancel_trade`]. The host
    /// sends it before the leaver's despawn and before [`Registry::leave`] writes the leaver's
    /// rows; a leave without it calls it first, into [`Registry::take_trade_ends`].
    pub fn leave_posts(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        self.cancel_trade(session, now)
    }

    /// Cancels at `now`, as [`Registry::cancel_trade`], `session`'s trade or listing at a placed
    /// post whose column its client no longer holds (ours: whether the client closes the
    /// window by distance first is unread). A nonzero `TradeTerminated` later, the post's
    /// removal's (1) or a failed swap's (2), would make that client read a post it lacks; its own
    /// cancel sends it none, and the entry's removal does not reach it.
    pub(crate) fn leave_posts_out_of_view(
        &mut self,
        session: SessionId,
        now: Instant,
    ) -> Vec<Outgoing> {
        let Some(world) = self.world_of(session) else {
            return Vec::new();
        };
        let Some((post, _)) = self.posts.get(&world).and_then(|p| p.place_of(session)) else {
            return Vec::new();
        };
        let instance = self.instance(world);
        let placed = instance.and_then(|i| i.objects().find(|o| o.entity == Some(post)));
        let held = (placed.zip(instance)).is_none_or(|(o, i)| i.has_column(session, o.cell));
        if held {
            return Vec::new();
        }
        debug!(%session, post = post.0, "a trader's view left its post; its trade is cancelled");
        self.cancel_trade(session, now)
    }

    /// Ends every trade and listing at the post `post` before it goes at `now`: reason 1 to both
    /// sides of each trade, each listed player's removal, each entry's removal, every Escrow
    /// naming no post, and each offer poured back. The caller sends these before the post's
    /// despawn, in a frame of their own. Nothing for a post not in use.
    pub fn end_post(&mut self, post: EntityId, now: Instant) -> Vec<Outgoing> {
        let found = self
            .posts
            .iter()
            .find_map(|(&world, posts)| posts.posts.contains_key(&post).then_some(world));
        let Some(world) = found else {
            return Vec::new();
        };
        let Some(entry) = self
            .posts
            .get_mut(&world)
            .and_then(|p| p.posts.remove(&post))
        else {
            return Vec::new();
        };
        let mut events = Vec::new();
        for (&key, trade) in &entry.trades {
            let ended = WorldEvent::TradeEnded {
                post,
                key,
                reason: Reason::Canceled,
                cause: None,
            };
            let sides = trade.sides.iter().map(|side| side.trader.session);
            events.extend(Outgoing::each(sides, &ended));
        }
        for (&key, trader) in &entry.pending {
            let entity = trader.entity;
            events.extend(self.tell_post(world, post, PostChange::Unpending { key, entity }));
        }
        for &key in entry.trades.keys() {
            events.extend(self.tell_post(world, post, PostChange::Removed { key }));
        }
        let traders: Vec<Trader> = (entry.pending.values().copied())
            .chain(
                entry
                    .trades
                    .values()
                    .flat_map(|t| t.sides.map(|s| s.trader)),
            )
            .collect();
        for trader in &traders {
            let cleared = WorldEvent::EscrowPost {
                player: trader.entity,
                post: None,
            };
            events.push(Outgoing::new(trader.session, cleared));
        }
        for trader in &traders {
            events.extend(self.pour_back(trader.session, now));
        }
        debug!(world = %world, post = post.0, "a trading post's trades ended before it goes");
        events
    }

    /// [`Registry::end_post`] at `now` for every post of `world` among its placed objects `pick`
    /// takes.
    pub(crate) fn end_posts_where(
        &mut self,
        world: WorldId,
        now: Instant,
        pick: impl Fn(&ObjectView) -> bool,
    ) -> Vec<Outgoing> {
        let Some(instance) = self.instance(world) else {
            return Vec::new();
        };
        let posts: Vec<EntityId> = instance
            .objects()
            .filter(|object| pick(object))
            .filter_map(|object| object.entity)
            .filter(|&entity| self.post_in_use(entity))
            .collect();
        posts
            .into_iter()
            .flat_map(|post| self.end_post(post, now))
            .collect()
    }

    // the session's parts

    /// The swap of the trade `key` at `post`, then its end.
    fn swap(
        &mut self,
        store: &mut Store,
        world: WorldId,
        post: EntityId,
        key: i64,
        now: Instant,
    ) -> Vec<Outgoing> {
        let Some(trade) = self.trade_mut(world, post, key).copied() else {
            return Vec::new();
        };
        let traders = trade.sides.map(|side| side.trader);
        let content = Arc::clone(self.content());
        let ids = self.entity_ids().clone();
        let wall = self.wall_ms(now);
        let offers = traders.map(|t| self.inventory(t.session).map(offered).unwrap_or_default());
        let accounts = traders.map(|t| self.player(t.session).map(|p| p.account));
        let may_trade = |slot: &Slot| {
            let stack = stack_of(slot, slot.count);
            let def = content.items.get(&stack.prefab);
            def.is_some_and(|def| tradable(def, &stack, wall))
        };
        let cause = match accounts {
            _ if !offers.iter().flatten().all(may_trade) => TradeRefusal::NotTradable,
            _ if self.over_limit(store, &traders, &offers) => TradeRefusal::OverLimit,
            [Some(a), Some(b)] => {
                let gave = offers.each_ref().map(|slots| {
                    let moved = |slot: &Slot| MovedStack {
                        prefab: slot.item.prefab.clone(),
                        count: slot.count,
                        data: row_data(&slot.item, None).flatten(),
                    };
                    slots.iter().map(moved).collect::<Vec<_>>()
                });
                let change = |sides: &mut [&mut Inventory]| {
                    let mut updates = Vec::with_capacity(sides.len());
                    for side in sides.iter_mut() {
                        updates.push(empty_escrow(side)?);
                    }
                    for (to, from) in [(0, 1), (1, 0)] {
                        for slot in &offers[from] {
                            let stack = stack_of(slot, slot.count);
                            let (Some(side), Some(update)) =
                                (sides.get_mut(to), updates.get_mut(to))
                            else {
                                continue;
                            };
                            update.merge(side.add(&stack, &content.items, &ids, wall)?);
                        }
                    }
                    Ok(updates)
                };
                let commit = |store: &mut Store, held: &Held<'_>| {
                    let gave: [&[MovedStack]; 2] = [&gave[0], &gave[1]];
                    let id = store.trades().commit(held, [a, b], gave);
                    Ok(id.map_err(WorldError::from)?)
                };
                let sessions = traders.map(|t| t.session);
                match self.commit_held(store, &sessions, change, commit) {
                    Ok((changes, log)) => {
                        debug!(world = %world, log, "a trade swapped");
                        let done = End::Swapped {
                            reason: Reason::Done,
                            cause: None,
                        };
                        let mut events = self.end_trade(world, post, key, done, now);
                        events.extend(changes.into_iter().flat_map(|change| change.events));
                        return events;
                    }
                    Err(error) => {
                        warn!(world = %world, %error, "a trade's swap failed; nothing moved");
                        swap_refusal(&error)
                    }
                }
            }
            _ => TradeRefusal::Store,
        };
        let failed = End::Swapped {
            reason: Reason::Failed,
            cause: Some(cause),
        };
        self.end_trade(world, post, key, failed, now)
    }

    /// Whether either side of `traders` would hold more of an item the other offers than its
    /// carry limit once their Escrows, `offers`, swap ([`crate::item_limits`]): its count less its
    /// own offer of the item, and the other's; a side of a privilege past the limits is not asked.
    /// A store failure counts as past it.
    fn over_limit(
        &self,
        store: &mut Store,
        traders: &[Trader; 2],
        offers: &[Vec<Slot>; 2],
    ) -> bool {
        let limits = self.item_limits();
        let of = |slots: &[Slot], prefab: &str| -> u64 {
            let same = slots
                .iter()
                .filter(|s| s.item.prefab.eq_ignore_ascii_case(prefab));
            same.map(|slot| u64::from(slot.count)).sum()
        };
        for (to, from) in [(0, 1), (1, 0)] {
            let Some(taker) = self.player(traders[to].session) else {
                continue;
            };
            if self.unlimited(taker.account) {
                continue;
            }
            let limited = offers[from].iter().map(|slot| &slot.item.prefab);
            for prefab in limited.filter(|prefab| limits.limit(prefab).is_some()) {
                let held = item_limits::held(store, taker.account, &taker.inventory, prefab);
                let Ok(held) = held else {
                    return true;
                };
                let kept = held.saturating_sub(of(&offers[to], prefab));
                let expansion = self.expansion(taker.account, prefab);
                if !limits.admits(prefab, kept, of(&offers[from], prefab), expansion) {
                    debug!(prefab = %prefab, "a trade past a carry limit; refused");
                    return true;
                }
            }
        }
        false
    }

    /// Ends the trade `key` at `post` at `now` as `end` says: a swap's end tells both sides
    /// `TradeTerminated` first (FACT; the exe broadcasts it, and any other client drops a key not
    /// its own, `FUN_1402a0620`), a cancel none (FACT `FUN_1407b2f30`). Then the
    /// entry's removal; the canceller's partner listed again; the Escrows' s1.0 cleared but the
    /// relisted partner's (ours: it is at the post again); each Escrow poured back.
    fn end_trade(
        &mut self,
        world: WorldId,
        post: EntityId,
        key: i64,
        end: End,
        now: Instant,
    ) -> Vec<Outgoing> {
        let trade = self
            .post_mut(world, post)
            .and_then(|entry| entry.trades.remove(&key));
        let Some(trade) = trade else {
            return Vec::new();
        };
        let traders = trade.sides.map(|side| side.trader);
        let mut events = Vec::new();
        let by = match end {
            End::Cancelled { by } => Some(by),
            End::Swapped { reason, cause } => {
                let ended = WorldEvent::TradeEnded {
                    post,
                    key,
                    reason,
                    cause,
                };
                events.extend(Outgoing::each(traders.map(|t| t.session), &ended));
                None
            }
        };
        events.extend(self.tell_post(world, post, PostChange::Removed { key }));
        let relisted = by.and_then(|by| traders.into_iter().find(|t| t.session != by));
        if let Some(partner) = relisted {
            events.extend(self.list_at(world, post, partner));
        }
        for trader in traders.iter().filter(|t| Some(**t) != relisted) {
            let cleared = WorldEvent::EscrowPost {
                player: trader.entity,
                post: None,
            };
            events.push(Outgoing::new(trader.session, cleared));
        }
        for trader in &traders {
            events.extend(self.pour_back(trader.session, now));
        }
        events
    }

    /// Lists `trader` at `post` under the post's next key.
    fn list_at(&mut self, world: WorldId, post: EntityId, trader: Trader) -> Vec<Outgoing> {
        let entry = self.posts.entry(world).or_default();
        let entry = entry.posts.entry(post).or_default();
        let key = entry.next_key;
        entry.next_key += 1;
        entry.pending.insert(key, trader);
        let entity = trader.entity;
        self.tell_post(world, post, PostChange::Pending { key, entity })
    }

    /// `change` of `post`, to every player of `world`.
    fn tell_post(&self, world: WorldId, post: EntityId, change: PostChange) -> Vec<Outgoing> {
        let Some(instance) = self.instance(world) else {
            return Vec::new();
        };
        let event = WorldEvent::TradePost { post, change };
        Outgoing::each(instance.sessions(), &event).collect()
    }

    /// An offer of `session`'s changed by `update` at `now`: noted as its own move, told as one;
    /// its side back to 0, the partner's ACCEPT back to LOCK IN, the trade stamped (FACT
    /// `FUN_1407b4250`).
    fn offer_changed(
        &mut self,
        world: WorldId,
        post: EntityId,
        key: i64,
        session: SessionId,
        update: InventoryUpdate,
        now: Instant,
    ) -> Vec<Outgoing> {
        let mut events = self.note_own_move(session, update);
        if let Some(trade) = self.trade_mut(world, post, key) {
            for side in &mut trade.sides {
                side.state = match side.state {
                    _ if side.trader.session == session => Accept::None,
                    Accept::Accepted => Accept::LockedIn,
                    state => state,
                };
            }
            trade.changed = now;
            let sides = trade.shown();
            let states = PostChange::States {
                key,
                sides,
                changed: now,
            };
            events.extend(self.tell_post(world, post, states));
        }
        events
    }

    /// `update` of `session`'s live inventory, noted for the flush and told as any move of its
    /// own ([`Registry::grant_items`]).
    fn note_own_move(&mut self, session: SessionId, update: InventoryUpdate) -> Vec<Outgoing> {
        let Some(player) = self.player(session) else {
            return Vec::new();
        };
        let quick_slots =
            (!update.quick_slots.is_empty()).then(|| player.inventory.quick_slots_json());
        let account = player.account;
        self.note_inventory(account, &update, quick_slots);
        self.gear_outcome(session, update, &[])
    }

    /// Pours `session`'s Escrow back into its containers at `now`, noted; a stack
    /// that does not fit stays.
    fn pour_back(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        let content = Arc::clone(self.content());
        let ids = self.entity_ids().clone();
        let wall = self.wall_ms(now);
        let Some(player) = self.player_mut(session) else {
            return Vec::new();
        };
        let (update, stayed) = player.inventory.pour_escrow(&content.items, &ids, wall);
        if stayed > 0 {
            debug!(%session, stayed, "an offer stays in its Escrow: no room in the bag");
        }
        if update.is_empty() {
            return Vec::new();
        }
        self.note_own_move(session, update)
    }

    /// Whether `session`'s Escrow would pour back whole at `now`.
    fn pours_whole(&self, session: SessionId, now: Instant) -> bool {
        let Some(player) = self.player(session) else {
            return false;
        };
        let content = self.content();
        let mut tried = player.inventory.clone();
        let (_, stayed) = tried.pour_escrow(&content.items, self.entity_ids(), self.wall_ms(now));
        stayed == 0
    }

    /// `session`'s world and the player as a post lists it.
    fn trader(&self, session: SessionId) -> Option<(WorldId, Trader)> {
        let world = self.world_of(session)?;
        let entity = self.instance(world)?.player(session)?.entity;
        Some((world, Trader { session, entity }))
    }

    /// `session`'s trade: its world, post, key and side.
    fn trading(&self, session: SessionId) -> Result<(WorldId, EntityId, i64, usize), TradeRefusal> {
        let world = self.world_of(session).ok_or(TradeRefusal::NotInTrade)?;
        let place = self
            .posts
            .get(&world)
            .and_then(|posts| posts.place_of(session));
        match place {
            Some((post, Place::Trading { key, side })) => Ok((world, post, key, side)),
            _ => Err(TradeRefusal::NotInTrade),
        }
    }

    fn post_mut(&mut self, world: WorldId, post: EntityId) -> Option<&mut Post> {
        self.posts.get_mut(&world)?.posts.get_mut(&post)
    }

    fn trade_mut(&mut self, world: WorldId, post: EntityId, key: i64) -> Option<&mut Trade> {
        self.post_mut(world, post)?.trades.get_mut(&key)
    }
}

#[cfg(test)]
mod tests {
    use super::TradingData;
    use crate::inventory::{ContainerKind, ESCROW_SLOTS};

    #[test]
    fn the_escrow_holds_the_stacks_the_data_names() {
        let slots = TradingData::builtin().trade.escrow_slots;
        assert_eq!(slots, ESCROW_SLOTS);
        assert_eq!(ContainerKind::Escrow.default_size(), slots);
    }
}
