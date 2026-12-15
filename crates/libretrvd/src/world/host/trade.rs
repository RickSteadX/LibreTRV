//! Trading at a trading post, on the wire: the host finds the post a player uses, hands each trade
//! request to libretrv-world (`libretrv_world::trade`) and tells the players what changed, in the
//! order the client reads it.
//!
//! - **A post** is a hub entry's spawn of [`TRADING_POST`] (`!` before its path, OBSERVED; a whole
//!   entity in the October hub, OBSERVED; none in an adventure world's entry) or a placed object of that prefab, which a placed
//!   `placeable/tradingpost` spawns ([`WorldHost::trading_post_at`]). Its use lists the player
//!   (`Registry::use_post`); the interaction stands, as a chest's does, and a refusal cancels it.
//! - **The post's 0x3C** (FACT) changes only by map deltas, never whole: s1.0 the listed
//!   players, `{0: entity}` under their keys; s1.1 the trades, `{0: [{0: entity, 2: state}; 2],
//!   2: the last change}` under the initiator's key, the time in the recipient's world clock as an
//!   f32. A listing comes with `PendingPlayerAdded (player)` and a removal with
//!   `PendingPlayerRemoved (player)` on the post, field 4 30, ahead of its delta. A placed post's
//!   changes go to the players shown it (its column held); its spawn carries its state then, as a
//!   hub post's goes to a joiner ([`WorldHost::posts_at_join`]).
//! - **A trade's end** is `TradeTerminated (key, reason)` on the post, to each side libretrv-world
//!   names, ahead of the entry's removal; a cancel or a leave sends none, the entry's removal
//!   closing the partner's window (FACT `FUN_1407b2f30`). Every end a removal of a post or a
//!   player made goes out before anything else of the call that made it
//!   ([`WorldHost::send_trade_ends`]): the client's trade window reads its post with no null
//!   check.
//! - **The Escrow's post**, its own 0xE2 s1.0 int64, goes to its player alone (FACT, flag 0x2).
//!
//! | Request | Done | Answer |
//! |---|---|---|
//! | the post's interaction, or `PendingPlayerAdded (own)` on it | at once | the listing; a refusal cancels the interaction |
//! | `InitiateTrade (post, other)`, or `(other)` at the player's post | at once | the two removals and the trade's insertion; a refusal ends the player's listing, as the exe does |
//! | `GiveTo` and `TakeFrom` of the Escrow | after `EQUIP_ANSWER_DELAY` | the containers' change, then the trade's patch: the changer's state 0, a partner's 2 back to 1 (FACT `FUN_1407b4250`) |
//! | `LockInventory ()` | at once | the trade's patch |
//! | `AcceptOffer ()` | after `EQUIP_ANSWER_DELAY` | the trade's patch, or when both accepted the swap and the end |
//! | `CancelTrade ()` | at once | the end with no `TradeTerminated`, the partner listed again; or the listing's removal |
//!
//! **A trade block** (`account.trade_block`, a sanction of kind `trade`) refuses the account's
//! use of a post, its `InitiateTrade` and its Marketplace listings and buys, each with
//! [`trade_blocked_notice`] (`$PleaseContactCSForSupport`); a block made while its player trades
//! ends that trade or listing
//! ([`WorldHost::trade_block_made`]).

use std::time::Instant;

use libretrv_admin::results::{TradePostReport, TradeReport, TradeSideReport};
use libretrv_codec::RawMessage;
use libretrv_entity::{BuildError, Delta, Obj, UpdateBuilder, Val};
use libretrv_store::{AccountId, SanctionKind, Store};
use libretrv_world::inventory::ContainerKind;
use libretrv_world::trade::{
    Accept, PostChange, PostView, Reason, SideState, TRADING_POST, TradeRefusal, Trader,
};
use libretrv_world::{EntityId, SessionId, WorldEvent};
use tracing::{debug, error, trace, warn};

use super::encode::Via;
use super::{WorldHost, id64};
use crate::admin::{admin_account, admin_world};
use crate::protocol;
use crate::world::content::spawn_prefab;
use crate::world::inventory::EscrowMove;
use crate::world::net_event::{self, Param};

/// The trading post's trade session, 0x3C (FACT).
const POST_COMPONENT: u64 = 0x3C;
/// The Escrow, 0xE2 (FACT).
const ESCROW_COMPONENT: u64 = 0xE2;
/// 0x3C s1.0, the listed players.
const PENDING: u64 = 0;
/// 0x3C s1.1, the trades.
const TRADES: u64 = 1;

/// What a trade-blocked account's trading was refused at, for the telemetry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TradeBlockRefusal {
    /// The use of a trading post.
    Post,
    /// An `InitiateTrade`.
    Trade,
    /// A Marketplace listing.
    Listing,
    /// A Marketplace buy.
    Purchase,
}

impl WorldHost {
    /// Whether `session`'s account is blocked from trading now (`account.trade_block`); when it
    /// is, `refusal` is counted and the player told ([`trade_blocked_notice`]). A store that
    /// cannot be read lets the trade go (ours), logged.
    pub(super) fn trade_blocked(
        &mut self,
        store: &mut Store,
        session: SessionId,
        refusal: TradeBlockRefusal,
    ) -> bool {
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return false;
        };
        let now = time::OffsetDateTime::now_utc();
        let blocks = store
            .moderation()
            .in_force(account, SanctionKind::Trade, now);
        match blocks {
            Ok(blocks) if blocks.is_empty() => false,
            Ok(_) => {
                debug!(session = %session, ?refusal, "a trade-blocked account's trading refused");
                self.count_refused(&refusal);
                self.tell_trade_blocked(session);
                true
            }
            Err(error) => {
                warn!(%error, "a trade block could not be read; the trade goes on");
                false
            }
        }
    }

    /// An admin blocked `account` from trading: its trade or its listing at a post in this host
    /// ends, and its player is told. Returns whether its player is here.
    pub(crate) fn trade_block_made(&mut self, account: AccountId) -> bool {
        let Some(session) = self.session_of_account(account) else {
            return false;
        };
        if self.place_of(session).is_some() {
            self.cancel_trade(session, Instant::now());
        }
        self.tell_trade_blocked(session);
        true
    }

    /// Tells `session`'s player it is blocked from trading ([`trade_blocked_notice`]).
    fn tell_trade_blocked(&mut self, session: SessionId) {
        if let Some(own) = self.members.get(&session).map(|member| member.entity) {
            let notice = trade_blocked_notice(own);
            self.deliver_frame(session, vec![notice], super::Delivery::Reliable);
        }
    }

    /// The post `subject` names for `session`'s player: a placed object of [`TRADING_POST`] in
    /// its world, or a spawn of it in its world's entry of either form ([`WorldHost::entry_spawn`],
    /// [`spawn_prefab`], the `merchants` pattern); `None` for anything else.
    pub(super) fn trading_post_at(&self, session: SessionId, subject: i64) -> Option<EntityId> {
        let instance = self.registry.instance(self.registry.world_of(session)?)?;
        let subject = EntityId(u64::try_from(subject).ok()?);
        let is_post = |path: &str| {
            path.trim_start_matches('!')
                .eq_ignore_ascii_case(TRADING_POST)
        };
        if let Some(object) = (instance.objects()).find(|object| object.entity == Some(subject)) {
            return is_post(&object.path).then_some(subject);
        }
        // Form A names the prefab in its asset path, a whole entity (form B, the October hub's
        // posts, OBSERVED) in its own 0x0 f0.
        let spawn = self.entry_spawn(session, subject.0)?;
        spawn_prefab(spawn).filter(|path| is_post(path))?;
        Some(subject)
    }

    /// `session`'s player uses the post `post` (module docs): listed, at its TRV mastery;
    /// `false` when refused, counted.
    pub(super) fn use_post(
        &mut self,
        store: &mut Store,
        session: SessionId,
        post: EntityId,
    ) -> bool {
        let Some(mastery) = self.members.get(&session).map(|m| m.mastery.level) else {
            return false;
        };
        if self.trade_blocked(store, session, TradeBlockRefusal::Post) {
            return false;
        }
        match (self.registry).use_post(session, post, mastery, Instant::now()) {
            Ok(events) => {
                trace!(session = %session, "a trading post used");
                self.route(events, None);
                true
            }
            Err(refusal) => {
                debug!(session = %session, %refusal, "a trading post's use refused");
                self.count_refused(&refusal);
                if refusal == TradeRefusal::NoRoom {
                    let notice = no_room_notice();
                    self.deliver_frame(session, vec![notice], super::Delivery::Reliable);
                }
                false
            }
        }
    }

    /// `session`'s client sent `PendingPlayerAdded` naming its own player on the entity `post`:
    /// a use of it when it is a post the player is not listed at yet.
    pub(crate) fn post_used(&mut self, store: &mut Store, session: SessionId, post: u64) {
        let post = i64::try_from(post).ok();
        match post.and_then(|post| self.trading_post_at(session, post)) {
            Some(post) if self.place_of(session) == Some((post, false)) => {
                trace!(session = %session, "PendingPlayerAdded of a listed player; nothing to do");
            }
            Some(post) => _ = self.use_post(store, session, post),
            None => debug!(session = %session, "PendingPlayerAdded on no trading post; ignored"),
        }
    }

    /// `session`'s player's `InitiateTrade` with the player `other`, at `post` or, when the
    /// request names none, at the post it is listed at. A refusal is counted and ends its
    /// listing, as the authority does (FACT `FUN_1406d01b0`), but not a trade it is in already
    /// (ours: the partner may have picked it first).
    pub(crate) fn initiate_trade(
        &mut self,
        store: &mut Store,
        session: SessionId,
        post: Option<EntityId>,
        other: EntityId,
        now: Instant,
    ) {
        let place = self.place_of(session);
        if self.trade_blocked(store, session, TradeBlockRefusal::Trade) {
            if !place.is_some_and(|(_, trading)| trading) {
                let ended = self.registry.cancel_trade(session, now);
                self.route(ended, None);
            }
            return;
        }
        let post = post.or(place.filter(|(_, trading)| !trading).map(|(post, _)| post));
        let started = post
            .ok_or(TradeRefusal::NotPending)
            .and_then(|post| (self.registry).initiate_trade(session, post, other, now));
        match started {
            Ok(events) => {
                self.route(events, None);
            }
            Err(refusal) => {
                debug!(session = %session, %refusal, "a trade's start refused");
                self.count_refused(&refusal);
                if !place.is_some_and(|(_, trading)| trading) {
                    let ended = self.registry.cancel_trade(session, now);
                    self.route(ended, None);
                }
            }
        }
    }

    /// The post `session`'s player is at, and whether it trades there (else it is listed).
    fn place_of(&self, session: SessionId) -> Option<(EntityId, bool)> {
        let world = self.registry.world_of(session)?;
        let posts = self.registry.trade_posts(world);
        posts.into_iter().find_map(|view| {
            let listed = view.pending.iter().any(|(_, t)| t.session == session);
            let mut sides = view.trades.iter().flat_map(|trade| trade.sides.iter());
            let trading = sides.any(|(t, _)| t.session == session);
            (listed || trading).then_some((view.post, trading))
        })
    }

    /// `session`'s player's offer changes by `request` at `now`.
    ///
    /// # Errors
    ///
    /// The refusal ([`TradeRefusal`]); nothing changed.
    pub(crate) fn escrow_move(
        &mut self,
        session: SessionId,
        request: EscrowMove,
        now: Instant,
    ) -> Result<(), TradeRefusal> {
        let events = match request {
            EscrowMove::In { from, at, count } => {
                (self.registry).escrow_give(session, from, at, count, now)?
            }
            EscrowMove::Out { at, count } => self.registry.escrow_take(session, at, count, now)?,
        };
        self.route(events, None);
        Ok(())
    }

    /// `session`'s player's `LockInventory`; a refusal is counted.
    pub(crate) fn lock_trade(&mut self, session: SessionId) {
        match self.registry.lock_trade(session) {
            Ok(events) => {
                self.route(events, None);
            }
            Err(refusal) => {
                debug!(session = %session, %refusal, "a lock refused");
                self.count_refused(&refusal);
            }
        }
    }

    /// `session`'s player's `AcceptOffer` at `now`; a failed swap's cause is counted as a
    /// refusal of its own.
    ///
    /// # Errors
    ///
    /// The refusal ([`TradeRefusal`]); nothing changed.
    pub(crate) fn accept_trade(
        &mut self,
        store: &mut Store,
        session: SessionId,
        now: Instant,
    ) -> Result<(), TradeRefusal> {
        // What a trade moves between the two bags is no play (`bag`).
        let events = self.moved_by(super::BagCause::Moved, |host| {
            host.registry.accept_trade(store, session, now)
        })?;
        let cause = events.iter().find_map(|out| match out.event {
            WorldEvent::TradeEnded { cause, .. } => cause,
            _ => None,
        });
        if let Some(cause) = cause {
            self.count_refused(&cause);
        }
        self.route(events, None);
        Ok(())
    }

    /// `session`'s player's `CancelTrade` at `now`: its trade or its listing ends.
    pub(crate) fn cancel_trade(&mut self, session: SessionId, now: Instant) {
        let events = self.registry.cancel_trade(session, now);
        self.route(events, None);
    }

    /// Every trading post in use in this host's worlds at `now`, as `trade.list` shows it: its
    /// listed players' count, and each trade's two accounts, states and offered stacks.
    pub(crate) fn trades_report(&self, now: Instant) -> Vec<TradePostReport> {
        let side = |(trader, state): &(Trader, Accept)| TradeSideReport {
            account: (self.members.get(&trader.session))
                .map_or(libretrv_admin::AccountId(0), |member| {
                    admin_account(member.account)
                }),
            state: match state {
                Accept::None => "offering",
                Accept::LockedIn => "locked_in",
                Accept::Accepted => "accepted",
            }
            .to_owned(),
            offered: (self.registry.inventory(trader.session))
                .and_then(|held| held.container(ContainerKind::Escrow))
                .map_or(0, |escrow| escrow.slots().flatten().count())
                .try_into()
                .unwrap_or(u32::MAX),
        };
        let mut posts = Vec::new();
        for instance in self.registry.instances() {
            for view in self.registry.trade_posts(instance.id()) {
                let trades = view.trades.iter().map(|trade| TradeReport {
                    key: trade.key,
                    sides: trade.sides.iter().map(side).collect(),
                    idle_s: now.saturating_duration_since(trade.changed).as_secs(),
                });
                posts.push(TradePostReport {
                    world: admin_world(instance.id()),
                    world_name: instance.world().name.clone(),
                    post: view.post.0,
                    pending: u32::try_from(view.pending.len()).unwrap_or(u32::MAX),
                    trades: trades.collect(),
                });
            }
        }
        posts
    }

    /// Sends the trade ends a removal of a post or a player queued in libretrv-world
    /// (`Registry::take_trade_ends`), each at once and ahead of anything an engine pass holds, so
    /// that they reach the clients before the removal's despawn.
    pub(super) fn send_trade_ends(&mut self) {
        let ends = self.registry.take_trade_ends();
        if ends.is_empty() {
            return;
        }
        let pass = self.pass.take();
        self.route(ends, None);
        self.pass = pass;
    }

    /// The frames that tell `to` of a trade event (the encode table's `TradePost`,
    /// `TradeEnded` and `EscrowPost` rows); `None` for any other event.
    pub(super) fn trade_frames(
        &self,
        event: &WorldEvent,
        to: SessionId,
    ) -> Option<Vec<(Vec<RawMessage>, Via)>> {
        let world = Via::World(super::Delivery::Reliable);
        let frame = match event {
            WorldEvent::TradePost { post, change } if self.post_shown(to, *post) => {
                self.post_change(to, *post, change)
            }
            WorldEvent::TradePost { .. } => Ok(Vec::new()),
            WorldEvent::TradeEnded {
                post, key, reason, ..
            } => {
                // A nonzero reason makes the client read the post with no null check; a
                // client without it is told 0, which ends its trade alone (ours).
                let shown = self.post_shown(to, *post);
                let reason = if shown { *reason } else { Reason::Done };
                Ok(vec![post_event(
                    *post,
                    net_event::TRADE_TERMINATED,
                    &[Param::Int(*key), Param::Int(i64::from(reason.code()))],
                )])
            }
            WorldEvent::EscrowPost { player, post } => {
                let own = self.members.get(&to).map(|member| member.entity);
                if own != Some(*player) {
                    return Some(Vec::new());
                }
                escrow_post(*player, *post).map(|update| vec![update])
            }
            _ => return None,
        };
        let frame = frame.unwrap_or_else(|error| {
            // The deltas are checked by the host's trade test; this is a bug.
            error!(%error, "a trade's change could not be built");
            Vec::new()
        });
        Some(if frame.is_empty() {
            Vec::new()
        } else {
            vec![(frame, world)]
        })
    }

    /// The state of the hub posts in use, one 0x3C update each, for `session`'s player at its
    /// join; a placed post's comes with its spawn ([`WorldHost::post_state`]).
    pub(super) fn posts_at_join(&self, session: SessionId) -> Vec<RawMessage> {
        let Some(world) = self.registry.world_of(session) else {
            return Vec::new();
        };
        let placed = |post: EntityId| {
            let instance = self.registry.instance(world);
            instance.is_some_and(|i| i.objects().any(|object| object.entity == Some(post)))
        };
        let posts = self.registry.trade_posts(world).into_iter();
        let hub = posts.filter(|view| !placed(view.post));
        hub.filter_map(|view| self.post_state(session, &view))
            .collect()
    }

    /// The 0x3C update that inserts every listed player and trade of `post` into `to`'s client,
    /// whose copy holds none (a spawn's, or the captured entry's, empty); `None` for a post
    /// not in use.
    pub(super) fn post_state_of(&self, to: SessionId, post: EntityId) -> Option<RawMessage> {
        let world = self.registry.world_of(to)?;
        let views = self.registry.trade_posts(world);
        let view = views.into_iter().find(|view| view.post == post)?;
        self.post_state(to, &view)
    }

    fn post_state(&self, to: SessionId, view: &PostView) -> Option<RawMessage> {
        let build = || -> Result<RawMessage, BuildError> {
            let mut delta = Delta::new(POST_COMPONENT)?;
            for (key, trader) in &view.pending {
                delta.insert_entry(PENDING, map_key(*key), pending(trader.entity))?;
            }
            for trade in &view.trades {
                let sides = trade.sides.map(|(trader, state)| SideState {
                    entity: trader.entity,
                    state,
                });
                let at = self.world_time_at(to, trade.changed);
                delta.insert_entry(TRADES, map_key(trade.key), trade_entry(&sides, at))?;
            }
            Ok(post_update(view.post, &delta))
        };
        build()
            .inspect_err(|error| error!(%error, "a trading post's state could not be built"))
            .ok()
    }

    /// Whether `to`'s client holds the post `post`: a hub post always, a placed one once its
    /// column is held (`libretrv_world::Instance::has_column`).
    fn post_shown(&self, to: SessionId, post: EntityId) -> bool {
        let Some(instance) = (self.registry.world_of(to)).and_then(|w| self.registry.instance(w))
        else {
            return false;
        };
        let mut placed = instance.objects().filter(|o| o.entity == Some(post));
        placed
            .next()
            .is_none_or(|object| instance.has_column(to, object.cell))
    }

    /// The messages of one change of `post`'s 0x3C, for `to` (module docs).
    fn post_change(
        &self,
        to: SessionId,
        post: EntityId,
        change: &PostChange,
    ) -> Result<Vec<RawMessage>, BuildError> {
        let mut delta = Delta::new(POST_COMPONENT)?;
        let mut frame = Vec::new();
        match change {
            PostChange::Pending { key, entity } => {
                frame.push(player_event(post, net_event::PENDING_PLAYER_ADDED, *entity));
                delta.insert_entry(PENDING, map_key(*key), pending(*entity))?;
            }
            PostChange::Unpending { key, entity } => {
                frame.push(player_event(
                    post,
                    net_event::PENDING_PLAYER_REMOVED,
                    *entity,
                ));
                delta.remove_entry(PENDING, map_key(*key))?;
            }
            PostChange::Started {
                key,
                sides,
                changed,
            } => {
                let at = self.world_time_at(to, *changed);
                delta.insert_entry(TRADES, map_key(*key), trade_entry(sides, at))?;
            }
            PostChange::States {
                key,
                sides,
                changed,
            } => {
                let at = self.world_time_at(to, *changed);
                delta.patch_entry(TRADES, map_key(*key), trade_entry(sides, at))?;
            }
            PostChange::Removed { key } => {
                delta.remove_entry(TRADES, map_key(*key))?;
            }
        }
        frame.push(post_update(post, &delta));
        Ok(frame)
    }
}

/// A key of the post's maps: a counter from 1, never negative.
fn map_key(key: i64) -> u64 {
    u64::try_from(key).unwrap_or_default()
}

/// s1.0's element, `{0: entity}`.
fn pending(entity: EntityId) -> Val {
    Val::Obj(Obj::new().with(0, Val::I64(id64(entity))))
}

/// s1.1's element, `class_1407b2680 {0: [{0: entity, 2: state}; 2], 2: the last change}` (FACT
/// schema; `at` the world clock's seconds).
fn trade_entry(sides: &[SideState; 2], at: f64) -> Val {
    let side = |side: &SideState| {
        let state = Val::Int(side.state as i64);
        Val::Obj(
            Obj::new()
                .with(0, Val::I64(id64(side.entity)))
                .with(2, state),
        )
    };
    let at = Val::F32(at as f32);
    Val::Obj(
        Obj::new()
            .with(0, Val::List(sides.iter().map(side).collect()))
            .with(2, at),
    )
}

/// A `WORLD_ENTITY_UPDATE` of the post with its 0x3C delta.
fn post_update(post: EntityId, delta: &Delta) -> RawMessage {
    let mut run = UpdateBuilder::new();
    run.push_delta(delta);
    protocol::entity_update(post.0, &[run.bytes()])
}

/// What a player whose offer a full bag kept in its Escrow sees at a refused post use:
/// `WORLD_LOC_NOTIFICATION {1: "$TradingPost_InsufficientSpace", 3: -65536}`, "You do not have
/// enough room in your inventory to receive these items." (the key FACT, the client's own accept
/// check; its use here and the crafting notice's form ours).
/// What a trade-blocked account is told: `TradeLimitChanged (1, 0, code)` on its own player
/// `own`'s 0x7FE, which the client shows as `$PleaseContactCSForSupport`, "Error {0} ... your
/// account has been blocked from trading", in a notice and a chat line (FACT
/// [`net_event::TRADE_LIMIT_CHANGED`]). `SendBlockedMessage ()` shows the same from the
/// component's own fields, which trvd does not keep.
pub(crate) fn trade_blocked_notice(own: EntityId) -> RawMessage {
    let params = [
        Param::Int(TRADE_BLOCKED_KIND),
        Param::Int(0),
        Param::Int(TRADE_BLOCKED_CODE),
    ];
    protocol::net_event_message(
        own.0,
        net_event::TRADE_LIMIT_CHANGED,
        &params,
        net_event::TRADE_LIMITS_COMPONENT_ID,
    )
}

/// [`net_event::TRADE_LIMIT_CHANGED`]'s kind that shows the block (FACT).
pub(crate) const TRADE_BLOCKED_KIND: i64 = 1;

/// The error number its `{0}` shows; ours.
pub(crate) const TRADE_BLOCKED_CODE: i64 = 1;

fn no_room_notice() -> RawMessage {
    use libretrv_codec::Message;
    libretrv_codec::generated::exe_103_457::WorldLocNotification {
        key: "$TradingPost_InsufficientSpace".to_owned(),
        unknown_3: Some(-65_536),
        ..Default::default()
    }
    .to_raw()
}

/// A net event of the post's 0x3C, field 4 30 (FACT; OBSERVED for the pending events).
fn post_event(post: EntityId, name: &str, params: &[Param]) -> RawMessage {
    protocol::net_event_message(post.0, name, params, net_event::TRADE_POST_COMPONENT_ID)
}

/// `PendingPlayerAdded` or `PendingPlayerRemoved (i64 player)` on the post.
fn player_event(post: EntityId, name: &str, player: EntityId) -> RawMessage {
    post_event(post, name, &[Param::Int64(id64(player))])
}

/// The player's own 0xE2 s1.0: the post its Escrow names, 0 for none (FACT).
fn escrow_post(player: EntityId, post: Option<EntityId>) -> Result<RawMessage, BuildError> {
    let mut delta = Delta::new(ESCROW_COMPONENT)?;
    delta.set_in(1, 0, Val::I64(post.map_or(0, id64)))?;
    let mut run = UpdateBuilder::new();
    run.push_delta(&delta);
    Ok(protocol::entity_update(player.0, &[run.bytes()]))
}
