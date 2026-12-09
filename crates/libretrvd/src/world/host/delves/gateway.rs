//! The private Delve Gateways on their hub (D7, plan §D7; hub-flow §3, gap-1-9 §3, gap-2-2 §1.3).
//!
//! A gateway item (one of [`crate::delves::private::GatewayKinds`]) placed in its owner's own
//! Cornerstone lot stands as a live fixture that is never saved, the owner queued at its group's
//! head. The host keeps its 0x3b4 s1 ([`GatewayFields`]) and answers on the world's tick, each
//! answer the data's delay after what it answers (gateways.yaml `replies`):
//!
//! | request | answer |
//! |---|---|
//! | placement | the spawn with its 0x3b4 off the prefab's defaults, own 0x2f0 f1 {now, the level} and the place effects; then `$Matchmaker_Delve_Queued`, the queued effect and own 0x7d6 {1: true} |
//! | `UpdateDepth (id, d)` | from a player in the Public Delve Queue: `$Matchmaker_UpdateQueue_Failure_Public`; else d ≠ s7 within [s16/50, s15/50]: {s2 50·d, s7 d} at the matchmaker's next tick, then `UpdateQueue_Success`; the same depth: nothing; else `$Matchmaker_UpdateQueue_Failure` |
//! | `OnReady (id, d)` | GetReady (without f0) to every member and {s3 true}, a stepped depth in the same update; then `UpdateQueue_Success` to the owner |
//! | `OnRush (id)` | the owner's with s3 set, else `$Matchmaker_ForcedQueueFailure`: {s4 [], s14 true}; the desk's #INFO and launch; {s8 true}, the used cell, RemovedFromQueue to each member and ForcedQueueSuccessful to the rusher, the queued effect off and 0x7d6 {1: false}; the transfer about 2 s after the rush |
//! | the owner's interaction | with the selector (s13) nothing: the client opens it; without, Ready, then Rush |
//! | another's interaction | joins the group (Queued), or leaves it (RemovedFromQueue); the 9th gets `$Matchmaker_Delve_MatchmakerFull`, one queued elsewhere `$Matchmaker_Delve_AlreadyQueued` |
//!
//! Ours (gap-2-2 §1.3): a join or a leave sets s15 to the group's Σ; a depth never stepped
//! follows it, a stepped one is held within it. A gateway placed while its owner's world-creation
//! throttle is full stands bricked (s8 true, s17 1), its sign the throttled text with the minutes
//! the client works out from own 0x2f0; its owner is told `$WorldAccessDenied_Throttled_DelveMatchmaker`
//! with them. A placer whose private Σ is below the gateway's least (s15 < s16) keeps the item and
//! is told the refund's line. The group's members each take +1 on their throttle at the rush.
//! A gateway whose object is gone (its lot picked up, its owner's break) drops its group.

use std::collections::{BTreeMap, HashMap};
use std::time::Instant;

use libretrv_codec::RawMessage;
use libretrv_store::{AccountId, ObjectId, Store, WorldId};
use libretrv_world::delves::rating::RatingData;
use libretrv_world::delves::store::DelveRecord;
use libretrv_world::delves::{DelveOrder, Refusal};
use libretrv_world::{BlockPos, DelveKind, EntityId, ObjectItem};
use tracing::{debug, info, warn};

use super::super::{Delivery, SessionId, WorldHost};
use crate::delves::private::{GatewayData, GatewayKind, Replies, Rush};
use crate::delves::{Ask, DeskLink, Queue};
use crate::protocol::delves::gateway::{self as wire, GatewayFields, field};
use crate::world::net_event::{self, Param};

/// The gateways of one host, their answers due, and the desk.
#[derive(Debug, Default)]
pub(crate) struct Gateways {
    link: Option<DeskLink>,
    by_entity: BTreeMap<EntityId, Gateway>,
    due: Vec<Due>,
}

/// An answer due at `at`.
#[derive(Debug, Clone, Copy)]
struct Due {
    at: Instant,
    gateway: EntityId,
    step: Step,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// The owner's queued frame after the placement.
    Queued,
    /// A stepped depth shown.
    Depth,
    /// Its `UpdateQueue_Success`.
    DepthSuccess,
    /// GetReady and s3.
    Ready,
    /// Its `UpdateQueue_Success`.
    ReadySuccess,
    /// {s4 [], s14 true}.
    Rush,
    /// The desk told: #INFO and the launch.
    Generating,
    /// {s8 true}, the used cell and the members' removal.
    Removed,
}

/// One gateway.
#[derive(Debug)]
struct Gateway {
    world: WorldId,
    object: ObjectId,
    cell: BlockPos,
    kind: GatewayKind,
    fields: GatewayFields,
    /// A depth stepped but not shown yet.
    pending: Option<i64>,
    /// Whether the owner ever stepped the depth (ours: then a regroup holds it).
    stepped: bool,
    /// When its rush was asked, from then on.
    rushed_at: Option<Instant>,
    /// The group at the rush, whom the delve takes in.
    launching: Vec<AccountId>,
    /// The queued effect each member wears.
    effects: HashMap<AccountId, EntityId>,
}

impl Gateway {
    fn owner(&self) -> AccountId {
        AccountId(self.fields.owner)
    }

    fn holds(&self, account: AccountId) -> bool {
        self.fields.members.contains(&account.0)
    }

    /// The depths the selector allows: (int)(s16·0.02) to (int)(s15·0.02) (FACT `FUN_1401413f0`).
    fn range(&self) -> (i64, i64) {
        let rating = RatingData::builtin();
        (
            i64::from(rating.depth(self.fields.min)),
            i64::from(rating.depth(self.fields.max)),
        )
    }
}

/// The data's score per depth (50).
fn per_depth() -> f32 {
    super::data().creation.score_per_depth
}

/// The private Σ of `accounts`, each its record's private pair (D0c), the data's default for one
/// never rated: one member's own score, a group's [`RatingData::group_score`] (ours, gap-2-2).
fn private_score(store: &mut Store, accounts: &[AccountId]) -> f32 {
    let rating = RatingData::builtin();
    let pairs: Vec<_> = (accounts.iter())
        .map(|&account| {
            let record = DelveRecord::load(store, account).unwrap_or_else(|error| {
                warn!(%account, %error, "a delve record could not be read; the default pair");
                DelveRecord::default()
            });
            (record.pair(DelveKind::Private, -1, rating)).unwrap_or_else(|| rating.default_pair())
        })
        .collect();
    match pairs.as_slice() {
        [] => 0.0,
        [one] => rating.score(*one),
        group => rating.group_score(group).unwrap_or_default(),
    }
}

impl WorldHost {
    /// Lets this host's hubs serve the Delve Gateways through `link`.
    pub(crate) fn set_delves(&mut self, link: DeskLink) {
        self.gateways.link = Some(link);
    }

    /// The gateway the held item `item` places, with `world.delves` on.
    fn gateway_kind(&self, item: &str) -> Option<GatewayKind> {
        let link = self.gateways.link.as_ref().filter(|link| link.on)?;
        link.kinds.get(item).cloned()
    }

    /// Places the gateway `object` (module docs) at `cell`, `rotation`, for `session`'s player;
    /// `false`, and nothing done, when its item is none.
    pub(in crate::world::host) fn place_gateway(
        &mut self,
        store: &mut Store,
        world: WorldId,
        session: SessionId,
        (object, cell, rotation): (&ObjectItem, BlockPos, u8),
    ) -> bool {
        let Some(kind) = self.gateway_kind(&object.item) else {
            return false;
        };
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return true;
        };
        let (now, data) = (Instant::now(), GatewayData::builtin());
        // Seen only in the owner's own Cornerstone lot (O 3 of 3): elsewhere it is not placed (ours).
        let stone =
            (self.registry.instance(world)).and_then(|instance| instance.cornerstone(account));
        if !stone.is_some_and(|stone| stone.band.contains(cell.x, cell.y, cell.z)) {
            debug!(%session, "a gateway outside its placer's own lot; the cell back");
            self.show_cells(&[session], world, &[cell.to_array()]);
            return true;
        }
        let link = self
            .gateways
            .link
            .clone()
            .expect("a gateway kind came from the link");
        if link.queue_of(account).is_some() {
            self.show_cells(&[session], world, &[cell.to_array()]);
            self.refuse_gateway(session, Refusal::AlreadyQueued, &[]);
            return true;
        }
        let max = private_score(store, &[account]);
        let min_depth = kind.min_depth.max(0);
        let min = per_depth() * min_depth as f32;
        if max < min {
            debug!(%session, item = kind.item, "a gateway past its placer's depth; the item stays");
            self.show_cells(&[session], world, &[cell.to_array()]);
            let refund = wire::notice(data.refund_key(kind.tier), &[], true);
            self.deliver_frame(session, vec![refund], Delivery::Reliable);
            return true;
        }
        // The world-creation throttle, checked and settled at the placement (gap-1-9 §3.2).
        let (now_ms, bucket) = (crate::tower::now_ms(), data.throttle.bucket());
        let mut record = DelveRecord::load(store, account).unwrap_or_default();
        let allowed = record.throttle.allows(now_ms, bucket);
        let wait_s = record.throttle.wait_s(now_ms, bucket);
        record.throttle.settle(now_ms, bucket);
        if let Err(error) = record.save(store, account) {
            warn!(%account, %error, "the delve throttle could not be saved");
        }
        let placed = self
            .registry
            .place_held_object(store, session, object, cell, rotation);
        let placement = match placed {
            Ok(placement) => placement,
            Err(error) => {
                debug!(%session, %error, "a gateway's placement refused; the cell back");
                self.show_cells(&[session], world, &[cell.to_array()]);
                return true;
            }
        };
        self.registry.forget_wear(world, cell);
        let (id, entity) = (placement.object.id, placement.object.entity);
        if !self.registry.live_fixture(world, id, true) {
            warn!(%session, "a gateway outside a cornerstone's fixtures: it will be saved");
        }
        let Some(entity) = entity else {
            warn!(%session, "a placed gateway has no entity");
            self.route(placement.events, None);
            return true;
        };
        let name = self
            .shown_owner(account)
            .map(|(_, name)| name)
            .unwrap_or_default();
        let rating = RatingData::builtin();
        let depth = if kind.selector {
            i64::from(rating.depth(max))
        } else {
            min_depth
        };
        let fields = GatewayFields {
            owner: account.0,
            score: if kind.selector {
                max
            } else {
                per_depth() * depth as f32
            },
            ready: false,
            members: if allowed { vec![account.0] } else { Vec::new() },
            name: name.clone(),
            min_depth: kind.min_depth,
            depth,
            launched: !allowed,
            forced: kind.forced.clone(),
            sign: data.sign_lines(&kind.forced),
            tier: kind.tier,
            rushed: false,
            max,
            min,
            permission: i64::from(!allowed),
            cap: i64::from(kind.cap),
        };
        info!(%account, item = kind.item, depth, allowed, "a delve gateway placed");
        let gateway = Gateway {
            world,
            object: id,
            cell,
            kind,
            fields,
            pending: None,
            stepped: false,
            rushed_at: None,
            launching: Vec::new(),
            effects: HashMap::new(),
        };
        self.gateways.by_entity.insert(entity, gateway);
        // The spawn carries the state ([`WorldHost::gateway_state_of`]).
        self.route(placement.events, None);
        if let Some(own) = self.members.get(&session).map(|member| member.entity.0) {
            let at = crate::protocol::filetime(now_ms);
            let throttle = wire::throttle_placed(own, at, record.throttle.level);
            self.deliver_frame(session, vec![throttle], Delivery::Reliable);
        }
        let effects = self.registry.placed_object_effects(session, now);
        self.route(effects, None);
        if allowed {
            let _ = link.join(account, Queue::Private(entity));
            self.gateway_due(
                entity,
                now + Replies::wait(data.replies.queued),
                Step::Queued,
            );
        } else {
            // The minutes of the owner's sign (FACT `FUN_140258d30`), told too (ours).
            let minutes = (wait_s / 60.0).ceil().max(0.0) as u64;
            self.refuse_gateway(session, Refusal::Throttled, &[name, minutes.to_string()]);
        }
        true
    }

    /// The 0x3b4 a player shown the gateway `entity` gets after its spawn: every field off the
    /// prefab's defaults; none for an entity that is no gateway.
    pub(in crate::world::host) fn gateway_state_of(
        &self,
        entity: Option<EntityId>,
    ) -> Option<RawMessage> {
        let entity = entity?;
        let gateway = self.gateways.by_entity.get(&entity)?;
        let fields = &gateway.fields;
        Some(wire::gateway_update(entity.0, fields, &fields.placed()))
    }

    /// `session`'s interaction with `entity` at `now` (module docs); `false` for an entity that is
    /// no gateway.
    pub(in crate::world::host) fn gateway_interaction(
        &mut self,
        store: &mut Store,
        session: SessionId,
        entity: EntityId,
        now: Instant,
    ) -> bool {
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return self.gateways.by_entity.contains_key(&entity);
        };
        let Some(gateway) = self.gateways.by_entity.get(&entity) else {
            return false;
        };
        if gateway.fields.launched || gateway.rushed_at.is_some() {
            return true;
        }
        if account == gateway.owner() {
            if !gateway.kind.selector {
                if gateway.fields.ready {
                    self.gateway_rush(entity, session, now);
                } else {
                    self.gateway_ready(entity, session, None, now);
                }
            }
            return true;
        }
        if gateway.holds(account) {
            self.leave_gateway(store, entity, account, true);
        } else {
            self.join_gateway(store, entity, session, account, now);
        }
        true
    }

    /// The gateway request `name` with `params` from `session`'s player at `now` (the 0x7d6
    /// events, module docs).
    pub(crate) fn gateway_event(
        &mut self,
        session: SessionId,
        name: &str,
        params: &[Param],
        now: Instant,
    ) {
        let Some((gateway, depth)) = net_event::gateway_request(params) else {
            debug!(%session, event = name, "a gateway request in another layout; ignored");
            return;
        };
        let gateway = EntityId(gateway);
        match name {
            net_event::UPDATE_DEPTH => match depth {
                Some(depth) => self.step_depth(gateway, session, depth, now),
                None => debug!(%session, "an UpdateDepth with no depth; ignored"),
            },
            net_event::ON_READY => self.gateway_ready(gateway, session, depth, now),
            net_event::ON_RUSH => self.gateway_rush(gateway, session, now),
            _ => debug!(%session, event = name, "no gateway request; ignored"),
        }
    }

    /// The owner of `entity`, `session`'s player, whose gateway it is and is still open; else
    /// `refusal` told.
    fn owned_open(
        &mut self,
        entity: EntityId,
        session: SessionId,
        refusal: Refusal,
    ) -> Option<&mut Gateway> {
        let account = self.members.get(&session).map(|member| member.account);
        let open = self.gateways.by_entity.get(&entity).is_some_and(|gateway| {
            Some(gateway.owner()) == account
                && !gateway.fields.launched
                && gateway.rushed_at.is_none()
        });
        if !open {
            self.refuse_gateway(session, refusal, &[]);
            return None;
        }
        self.gateways.by_entity.get_mut(&entity)
    }

    fn step_depth(&mut self, entity: EntityId, session: SessionId, depth: i64, now: Instant) {
        // A player in the Public Delve Queue steps no depth (`crate::delves::public`).
        let account = self.members.get(&session).map(|member| member.account);
        let link = self.gateways.link.as_ref();
        let public = account
            .zip(link)
            .and_then(|(account, link)| link.queue_of(account));
        if public == Some(Queue::Public) {
            self.refuse_gateway(session, Refusal::UpdateQueuePublic, &[]);
            return;
        }
        let Some(gateway) = self.owned_open(entity, session, Refusal::UpdateQueue) else {
            return;
        };
        let current = gateway.pending.unwrap_or(gateway.fields.depth);
        if depth == current {
            return;
        }
        let (low, high) = gateway.range();
        if gateway.fields.ready || !gateway.kind.selector || depth < low || depth > high {
            self.refuse_gateway(session, Refusal::UpdateQueue, &[]);
            return;
        }
        gateway.pending = (depth != gateway.fields.depth).then_some(depth);
        let tick = std::time::Duration::from_millis(GatewayData::builtin().matchmaker_tick_ms);
        let due =
            (self.gateways.due.iter()).any(|due| due.gateway == entity && due.step == Step::Depth);
        if !due {
            self.gateway_due(entity, now + tick, Step::Depth);
        }
    }

    fn gateway_ready(
        &mut self,
        entity: EntityId,
        session: SessionId,
        depth: Option<i64>,
        now: Instant,
    ) {
        let Some(gateway) = self.owned_open(entity, session, Refusal::UpdateQueue) else {
            return;
        };
        let (low, high) = gateway.range();
        if let Some(depth) = depth.filter(|depth| (low..=high).contains(depth)) {
            let changed = gateway.kind.selector && !gateway.fields.ready;
            if changed && depth != gateway.fields.depth {
                gateway.pending = Some(depth);
            }
        }
        let ready = GatewayData::builtin().replies.ready;
        self.gateway_due(entity, now + Replies::wait(ready), Step::Ready);
    }

    fn gateway_rush(&mut self, entity: EntityId, session: SessionId, now: Instant) {
        let ready = self
            .gateways
            .by_entity
            .get(&entity)
            .is_some_and(|g| g.fields.ready);
        if !ready {
            self.refuse_gateway(session, Refusal::ForcedQueue, &[]);
            return;
        }
        let Some(gateway) = self.owned_open(entity, session, Refusal::ForcedQueue) else {
            return;
        };
        gateway.rushed_at = Some(now);
        let replies = GatewayData::builtin().replies;
        self.gateway_due(entity, now + Replies::wait(replies.rush), Step::Rush);
        let generating = now + Replies::wait(replies.generating);
        self.gateway_due(entity, generating, Step::Generating);
        self.gateway_due(entity, now + Replies::wait(replies.removed), Step::Removed);
    }

    /// `account` (`session`'s player) joins the group of `entity` (module docs).
    fn join_gateway(
        &mut self,
        store: &mut Store,
        entity: EntityId,
        session: SessionId,
        account: AccountId,
        now: Instant,
    ) {
        let full = super::data().world.members_max;
        let held = self
            .gateways
            .by_entity
            .get(&entity)
            .map(|g| g.fields.members.len());
        if held.is_some_and(|held| held >= full) {
            self.refuse_gateway(session, Refusal::MatchmakerFull, &[]);
            return;
        }
        let link = self.gateways.link.clone();
        let joined = link.map(|link| link.join(account, Queue::Private(entity)));
        if let Some(Err(refusal)) = joined {
            self.refuse_gateway(session, refusal, &[]);
            return;
        }
        if let Some(gateway) = self.gateways.by_entity.get_mut(&entity) {
            gateway.fields.members.push(account.0);
        }
        self.regroup(store, entity);
        self.queue_member(entity, account, now);
    }

    /// `account` leaves the group of `entity`, told when `told`.
    fn leave_gateway(
        &mut self,
        store: &mut Store,
        entity: EntityId,
        account: AccountId,
        told: bool,
    ) {
        let Some(gateway) = self.gateways.by_entity.get_mut(&entity) else {
            return;
        };
        gateway.fields.members.retain(|&member| member != account.0);
        if let Some(link) = &self.gateways.link {
            link.leave(account);
        }
        if told {
            self.unqueue_member(entity, account, false);
        }
        self.regroup(store, entity);
    }

    /// The group of `entity` changed: s15 its Σ, s2 and s7 after it (module docs), and s4, to
    /// every player of its world.
    fn regroup(&mut self, store: &mut Store, entity: EntityId) {
        let Some(gateway) = self.gateways.by_entity.get(&entity) else {
            return;
        };
        let accounts: Vec<AccountId> = gateway
            .fields
            .members
            .iter()
            .copied()
            .map(AccountId)
            .collect();
        let max = if accounts.is_empty() {
            gateway.fields.max
        } else {
            private_score(store, &accounts)
        };
        let Some(gateway) = self.gateways.by_entity.get_mut(&entity) else {
            return;
        };
        let mut nums = vec![field::MEMBERS];
        if max.to_bits() != gateway.fields.max.to_bits() {
            gateway.fields.max = max;
            nums.push(field::MAX);
            if gateway.kind.selector {
                let (low, high) = gateway.range();
                if gateway.stepped {
                    gateway.fields.depth = gateway.fields.depth.clamp(low, high.max(low));
                    gateway.fields.score = per_depth() * gateway.fields.depth as f32;
                } else {
                    gateway.fields.depth = high.max(low);
                    gateway.fields.score = max;
                }
                nums.extend([field::SCORE, field::DEPTH]);
            }
        }
        nums.sort_unstable();
        let update = wire::gateway_update(entity.0, &gateway.fields, &nums);
        let world = gateway.world;
        self.tell_world(world, &update);
    }

    /// `account`'s queued frame (module docs).
    fn queue_member(&mut self, entity: EntityId, account: AccountId, now: Instant) {
        let Some((session, own)) = self.present(entity, account) else {
            return;
        };
        let path = GatewayData::builtin().queued_effect.clone();
        let (effect, events) = self.registry.put_system_effect(session, &path, now);
        if let (Some(effect), Some(gateway)) = (effect, self.gateways.by_entity.get_mut(&entity)) {
            gateway.effects.insert(account, effect);
        }
        let queued = wire::notice(wire::QUEUED, &[], true);
        let frame = vec![queued, wire::queue_flag(own, true)];
        self.deliver_frame(session, frame, Delivery::Reliable);
        self.route(events, None);
    }

    /// `account`'s removal from the group of `entity`, with ForcedQueueSuccessful for the rusher
    /// (`rusher`), its queued effect off.
    fn unqueue_member(&mut self, entity: EntityId, account: AccountId, rusher: bool) {
        let effect = (self.gateways.by_entity.get_mut(&entity))
            .and_then(|gateway| gateway.effects.remove(&account));
        let Some((session, own)) = self.present(entity, account) else {
            return;
        };
        let mut frame = vec![wire::notice(wire::REMOVED, &[], true)];
        if rusher {
            frame.push(wire::notice(wire::FORCED, &[], true));
        }
        frame.push(wire::queue_flag(own, false));
        self.deliver_frame(session, frame, Delivery::Reliable);
        if let Some(effect) = effect {
            let events = self.registry.end_system_effect(session, effect);
            self.route(events, None);
        }
    }

    /// `account`'s session and own entity while it is in the world of `entity`.
    fn present(&self, entity: EntityId, account: AccountId) -> Option<(SessionId, u64)> {
        let world = self.gateways.by_entity.get(&entity)?.world;
        let session = self.session_of_account(account)?;
        (self.registry.world_of(session) == Some(world)).then_some(())?;
        Some((session, self.members.get(&session)?.entity.0))
    }

    /// `message` to every player of `world`.
    fn tell_world(&mut self, world: WorldId, message: &RawMessage) {
        let sessions: Vec<SessionId> = (self.registry.instance(world))
            .map(|instance| instance.players().map(|(session, _)| session).collect())
            .unwrap_or_default();
        for session in sessions {
            self.deliver_frame(session, vec![message.clone()], Delivery::Reliable);
        }
    }

    /// `refusal`'s line to `session`'s player, with `args`, counted.
    fn refuse_gateway(&mut self, session: SessionId, refusal: Refusal, args: &[String]) {
        self.count_refused(&refusal);
        if let Some(key) = refusal.key() {
            let line = wire::notice(key, args, true);
            self.deliver_frame(session, vec![line], Delivery::Reliable);
        }
    }

    fn gateway_due(&mut self, gateway: EntityId, at: Instant, step: Step) {
        self.gateways.due.push(Due { at, gateway, step });
    }

    /// The gateways' answers due by `now`, in time order, then their groups' players gone and
    /// the gateways whose object is gone (module docs): on the world's tick.
    pub(in crate::world::host) fn tend_gateways(&mut self, store: &mut Store, now: Instant) {
        if self.gateways.by_entity.is_empty() {
            return;
        }
        let mut due: Vec<Due> = Vec::new();
        self.gateways.due.retain(|item| {
            let ready = item.at <= now;
            if ready {
                due.push(*item);
            }
            !ready
        });
        due.sort_by_key(|item| item.at);
        for item in due {
            self.gateway_step(store, item, now);
        }
        self.sweep_gateways(store);
    }

    fn gateway_step(&mut self, store: &mut Store, due: Due, now: Instant) {
        let entity = due.gateway;
        let replies = GatewayData::builtin().replies;
        let Some(gateway) = self.gateways.by_entity.get_mut(&entity) else {
            return;
        };
        let (world, owner) = (gateway.world, gateway.owner());
        match due.step {
            Step::Queued => self.queue_member(entity, owner, now),
            Step::Depth => {
                let Some(depth) = gateway.pending.take() else {
                    return;
                };
                gateway.fields.depth = depth;
                gateway.fields.score = per_depth() * depth as f32;
                gateway.stepped = true;
                let nums = [field::SCORE, field::DEPTH];
                let update = wire::gateway_update(entity.0, &gateway.fields, &nums);
                self.tell_world(world, &update);
                let success = now + Replies::wait(replies.depth_success);
                self.gateway_due(entity, success, Step::DepthSuccess);
            }
            Step::DepthSuccess | Step::ReadySuccess => {
                if let Some((session, _)) = self.present(entity, owner) {
                    let line = wire::notice(wire::UPDATE_SUCCESS, &[], true);
                    self.deliver_frame(session, vec![line], Delivery::Reliable);
                }
            }
            Step::Ready => {
                let mut nums = vec![field::READY];
                if let Some(depth) = gateway.pending.take() {
                    gateway.fields.depth = depth;
                    gateway.fields.score = per_depth() * depth as f32;
                    gateway.stepped = true;
                    nums.extend([field::SCORE, field::DEPTH]);
                }
                gateway.fields.ready = true;
                nums.sort_unstable();
                let update = wire::gateway_update(entity.0, &gateway.fields, &nums);
                let count = gateway.fields.members.len().to_string();
                let get_ready = wire::notice(
                    wire::GET_READY,
                    &[gateway.fields.name.clone(), count],
                    false,
                );
                let members: Vec<AccountId> = gateway
                    .fields
                    .members
                    .iter()
                    .copied()
                    .map(AccountId)
                    .collect();
                self.tell_world(world, &update);
                for member in members {
                    if let Some((session, _)) = self.present(entity, member) {
                        self.deliver_frame(session, vec![get_ready.clone()], Delivery::Reliable);
                    }
                }
                self.gateways
                    .due
                    .retain(|due| !(due.gateway == entity && due.step == Step::Depth));
                let success = now + Replies::wait(replies.ready_success);
                self.gateway_due(entity, success, Step::ReadySuccess);
            }
            Step::Rush => {
                let mut launching: Vec<AccountId> = gateway
                    .fields
                    .members
                    .iter()
                    .copied()
                    .map(AccountId)
                    .collect();
                // The rusher goes in, queued or not.
                if !launching.contains(&owner) {
                    launching.insert(0, owner);
                }
                gateway.launching = launching;
                gateway.fields.members.clear();
                gateway.fields.rushed = true;
                let nums = [field::MEMBERS, field::RUSHED];
                let update = wire::gateway_update(entity.0, &gateway.fields, &nums);
                self.tell_world(world, &update);
            }
            Step::Generating => {
                let order = self.gateway_order(entity);
                let at = gateway_transfer(self.gateways.by_entity.get(&entity), now);
                let Some((order, link)) = order.zip(self.gateways.link.clone()) else {
                    return;
                };
                let rush = Rush {
                    order,
                    transfer_at: tokio::time::Instant::from_std(at),
                };
                if !link.ask(Ask::Rush(Box::new(rush))) {
                    warn!("the delve desk is gone: a gateway's rush is lost");
                }
            }
            Step::Removed => self.gateway_launched(store, entity, now),
        }
    }

    /// The delve order of the rushed gateway `entity` (plan §D7 Launch): depth s7, score s2, cap
    /// s18, the gateway and its hub, its owner, the group at the rush, the forced entries.
    fn gateway_order(&self, entity: EntityId) -> Option<DelveOrder> {
        let gateway = self.gateways.by_entity.get(&entity)?;
        let fields = &gateway.fields;
        let depth = u32::try_from(fields.depth).unwrap_or_default();
        let mut order = DelveOrder::private(super::data(), depth, gateway.launching.clone());
        order.score = fields.score;
        order.cap = u32::try_from(fields.cap).unwrap_or(order.cap);
        order.gateway = Some(entity);
        order.hub = Some(gateway.world);
        order.creator = Some(gateway.owner());
        order.forced = fields.forced.clone();
        Some(order)
    }

    /// The removal (module docs): s8, the used cell, the group's lines and flags, the index left,
    /// each member's throttle +1.
    fn gateway_launched(&mut self, store: &mut Store, entity: EntityId, now: Instant) {
        let Some(gateway) = self.gateways.by_entity.get_mut(&entity) else {
            return;
        };
        gateway.fields.launched = true;
        let (world, cell, object, owner) =
            (gateway.world, gateway.cell, gateway.object, gateway.owner());
        let launching = gateway.launching.clone();
        let update = wire::gateway_update(entity.0, &gateway.fields, &[field::LAUNCHED]);
        self.tell_world(world, &update);
        let used = self.registry.mark_used(world, cell);
        self.route(used, None);
        // Its owner takes it away for nothing now (ours).
        self.registry.live_fixture(world, object, false);
        let data = GatewayData::builtin();
        let (now_ms, bucket) = (crate::tower::now_ms(), data.throttle.bucket());
        for member in launching {
            if let Some(link) = &self.gateways.link {
                link.leave(member);
            }
            self.unqueue_member(entity, member, member == owner);
            let mut record = DelveRecord::load(store, member).unwrap_or_default();
            record.throttle.touch(now_ms, bucket);
            if let Err(error) = record.save(store, member) {
                warn!(account = %member, %error, "the delve throttle could not be saved");
            }
        }
        debug!(gateway = entity.0, ?now, "a gateway launched");
    }

    /// The groups' players who left their gateway's world leave the group; a gateway whose
    /// object is gone goes, its group told.
    fn sweep_gateways(&mut self, store: &mut Store) {
        let entities: Vec<EntityId> = self.gateways.by_entity.keys().copied().collect();
        for entity in entities {
            let Some(gateway) = self.gateways.by_entity.get(&entity) else {
                continue;
            };
            let instance = self.registry.instance(gateway.world);
            let object = instance.and_then(|instance| instance.object_at(gateway.cell));
            if object.is_none_or(|object| object.id != gateway.object) {
                let members: Vec<AccountId> = gateway
                    .fields
                    .members
                    .iter()
                    .copied()
                    .map(AccountId)
                    .collect();
                for member in members {
                    if let Some(link) = &self.gateways.link {
                        link.leave(member);
                    }
                    self.unqueue_member(entity, member, false);
                }
                self.gateways.by_entity.remove(&entity);
                self.gateways.due.retain(|due| due.gateway != entity);
                debug!(
                    gateway = entity.0,
                    "a gateway's object is gone; its group with it"
                );
                continue;
            }
            let gone: Vec<AccountId> = (gateway.fields.members.iter().copied().map(AccountId))
                .filter(|&member| self.present(entity, member).is_none())
                .collect();
            for member in gone {
                self.leave_gateway(store, entity, member, false);
            }
        }
    }
}

/// When the rushed `gateway`'s members go in: the data's delay after its rush.
fn gateway_transfer(gateway: Option<&Gateway>, now: Instant) -> Instant {
    let rushed = gateway.and_then(|gateway| gateway.rushed_at).unwrap_or(now);
    rushed + Replies::wait(GatewayData::builtin().replies.transfer)
}

#[cfg(test)]
impl WorldHost {
    /// The 0x3b4 s1 of the gateway `entity`, while it stands.
    pub(in crate::world::host) fn gateway_fields(
        &self,
        entity: EntityId,
    ) -> Option<&GatewayFields> {
        self.gateways
            .by_entity
            .get(&entity)
            .map(|gateway| &gateway.fields)
    }
}
