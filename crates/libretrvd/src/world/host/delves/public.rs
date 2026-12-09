//! The Public Delve Queue on the hub (plan D8; public-queue.md §3-§5): the sign's Loot goes to the
//! desk with the class the player is on, its begin left standing (OBSERVED: no cancel, no echo),
//! and the desk's answers come back as one frame each ([`WorldHost::public_queue_frame`]): the
//! matchmaker's notice, then the player's update, the queue effect added (its own id, from the
//! counter, its start on the world clock) or removed, and 0x7D6 f1 (OBSERVED). Those who see the
//! player get the update too, the effect's pointer in the compact form (ours: the official sent
//! them the effect's whole entity, OBSERVED). A frame older than the last one shown is dropped, so
//! a quick join and leave end left. The sign is the hub entry's spawn, never updated (OBSERVED).
//!
//! Also here: a publicly queued player's class switch and leave told to the desk, a queued player's
//! PvP refused, a member's row read at the launch, and a delve's ninth player refused
//! ([`WorldHost::delve_full`]).

use std::collections::HashMap;
use std::time::Instant;

use libretrv_store::{AccountId, Store, WorldId};
use libretrv_world::delves::rating::Pair;
use libretrv_world::delves::store::DelveRecord;
use libretrv_world::delves::{MemberRow, Refusal};
use libretrv_world::{EntityId, SessionId};
use tracing::{debug, warn};

use super::super::{Delivery, WorldHost};
use crate::delves::public::{self as desk, SignLink};
use crate::delves::{Ask, Queue};
use crate::protocol::delves::queue::{self as wire, Shown};

/// The hub's end of the queue: the desk's link, and per account the last frame shown and the
/// queue effect it shows.
#[derive(Debug)]
pub(crate) struct Sign {
    link: SignLink,
    shown: HashMap<AccountId, (u64, Option<u64>)>,
}

/// Whether `prefab` is the sign's, as a spawn or a placed object names it.
fn is_sign(prefab: &str) -> bool {
    let path = prefab
        .trim_start_matches("prefabs/")
        .trim_end_matches(".binfab");
    path.eq_ignore_ascii_case(&desk::data().sign)
}

impl WorldHost {
    /// Sends the sign's uses and the queued players' news to the desk through `link`; none
    /// without `world.delves`, the sign's begin then cancelled as any other's.
    pub(crate) fn set_delve_sign(&mut self, link: Option<SignLink>) {
        self.delve_sign = link.map(|link| Sign {
            link,
            shown: HashMap::new(),
        });
    }

    /// `session`'s player's begin on an entity of `prefab`: whether it was the sign's, sent to the
    /// desk with the class the player is on.
    pub(in crate::world::host) fn delve_sign_use(
        &self,
        session: SessionId,
        prefab: Option<&str>,
    ) -> bool {
        let Some(sign) = &self.delve_sign else {
            return false;
        };
        if !prefab.is_some_and(is_sign) {
            return false;
        }
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return true;
        };
        let class = (self.registry.world_of(session))
            .and_then(|world| self.registry.instance(world)?.player(session))
            .and_then(|view| self.classes.wire(view.class))
            .unwrap_or(-1);
        let at = Instant::now();
        sign.link.ask(Ask::JoinPublic { account, class, at });
        true
    }

    /// The desk's frame `frame` for `account`'s player: queued, or out of the queue (module
    /// docs). Nothing for a player not here or a frame older than the last shown.
    pub(crate) fn public_queue_frame(&mut self, account: AccountId, frame: u64, queued: bool) {
        let Some(session) = self.session_of_account(account) else {
            return;
        };
        let Some(entity) = self.members.get(&session).map(|member| member.entity) else {
            return;
        };
        let Some(sign) = &self.delve_sign else {
            return;
        };
        let last = sign.shown.get(&account).copied();
        if last.is_some_and(|(shown, _)| shown >= frame) {
            debug!(%account, frame, "a queue frame older than the one shown; dropped");
            return;
        }
        let held = last.and_then(|(_, effect)| effect);
        let (change, kept) = match (queued, held) {
            (true, Some(id)) => (Shown::Unchanged, Some(id)),
            (true, None) => match self.queue_effect(session, entity) {
                Some((id, add)) => (Shown::Added(Box::new(add)), Some(id)),
                None => (Shown::Unchanged, None),
            },
            (false, held) => (held.map_or(Shown::Unchanged, Shown::Removed), None),
        };
        let update = match wire::queue_update(entity.0, change, queued) {
            Ok(update) => update,
            Err(error) => return warn!(%error, "a queue update could not be built"),
        };
        let key = if queued { wire::QUEUED } else { wire::REMOVED };
        let frame_out = vec![wire::notice(key), update.clone()];
        self.deliver_frame(session, frame_out, Delivery::Reliable);
        self.deliver_to_mates(session, &[update], Delivery::Reliable);
        if let Some(sign) = &mut self.delve_sign {
            sign.shown.insert(account, (frame, kept));
        }
    }

    /// The queue effect on `session`'s player `entity`, from now (module docs): its id and its
    /// add; none when the install has no such effect.
    fn queue_effect(
        &self,
        session: SessionId,
        entity: EntityId,
    ) -> Option<(u64, crate::protocol::EffectAdd<'static>)> {
        let path = desk::data().effect.as_str();
        let found = self.registry.content().prefabs.get(path);
        let Some(component) = found.and_then(|prefab| Some(prefab.effect.as_ref()?.component))
        else {
            debug!(path, "no queue effect in the install; the queue shows none");
            return None;
        };
        let id = self.registry.next_entity_id().0;
        let add = crate::protocol::EffectAdd {
            id,
            prefab: path,
            component,
            holder: entity.0,
            source: None,
            start: self.world_time_at(session, Instant::now()),
            next_tick: None,
            swapped_from: None,
            slot_types: &[],
            transient: false,
            caster: None,
            rode: false,
            look_of: None,
            factor: None,
            shown: None,
        };
        Some((id, add))
    }

    /// `session`'s player leaves its world: out of the public queue, silently.
    pub(in crate::world::host) fn delve_queue_left(&mut self, session: SessionId) {
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return;
        };
        let Some(sign) = &mut self.delve_sign else {
            return;
        };
        sign.shown.remove(&account);
        if sign.link.queued(account) == Some(Queue::Public) {
            sign.link.ask(Ask::HubLeft { account });
        }
    }

    /// `session`'s player switched class: out of the public queue, told (module docs).
    pub(in crate::world::host) fn delve_class_changed(&self, session: SessionId) {
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return;
        };
        let Some(sign) = &self.delve_sign else {
            return;
        };
        if sign.link.queued(account) == Some(Queue::Public) {
            sign.link.ask(Ask::ClassChanged { account });
        }
    }

    /// A PvP use of `session`'s player: refused [`Refusal::PvpWhileQueued`] while it is in a delve
    /// queue, told as a matchmaker notice (ours); whether it was.
    pub(in crate::world::host) fn delve_queued_refuses_pvp(&mut self, session: SessionId) -> bool {
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return false;
        };
        let queued = (self.delve_sign.as_ref()).and_then(|sign| sign.link.queued(account));
        if queued.is_none() {
            return false;
        }
        let refusal = Refusal::PvpWhileQueued;
        self.count_refused(&refusal);
        if let Some(key) = refusal.key() {
            self.deliver_frame(session, vec![wire::notice(key)], Delivery::Reliable);
        }
        true
    }

    /// `account`'s pair and f28.f3 row for a public delve, queued on class `class` (wire number):
    /// its record's, the class's power rank (`crate::delves::public`); none when it is not here.
    pub(crate) fn public_member(
        &self,
        store: &mut Store,
        account: AccountId,
        class: i64,
    ) -> Option<(Pair, MemberRow)> {
        let session = self.session_of_account(account)?;
        let record = DelveRecord::load(store, account).unwrap_or_else(|error| {
            warn!(%account, %error, "a delve record unread; the defaults stand");
            DelveRecord::default()
        });
        let power_rank = (self.classes.class(class))
            .and_then(|class| self.registry.class_power_rank(session, class))
            .or_else(|| self.registry.power_rank(session))
            .unwrap_or(0);
        Some(desk::member_row(&record, account, class, power_rank))
    }

    /// Whether the delve `world` is full for `account`'s player: as many players as a delve takes
    /// in it, the player not among them (FACT `$EnterWorldFail_FullDelve`, 8).
    pub(crate) fn delve_full(&self, world: WorldId, account: AccountId) -> bool {
        let max = super::data().world.members_max;
        let here = (self.members.iter())
            .filter(|(session, _)| self.registry.world_of(**session) == Some(world));
        let (count, present) = here.fold((0, false), |(count, present), (_, member)| {
            (count + 1, present || member.account == account)
        });
        count >= max && !present
    }
}
