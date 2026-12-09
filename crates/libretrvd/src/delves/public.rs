//! The Public Delve Queue on the desk (plan D8; public-queue.md §4-§7, gap-1-9 §2, gap-2-4 §6),
//! every value from data/delves/queue.yaml:
//!
//! - **Joining and leaving.** The hub's sign sends a Loot as [`Ask::JoinPublic`] with the class the
//!   player is on. A player in no queue joins, one queued here leaves, one in a private group is
//!   refused [`Refusal::AlreadyQueued`]. The answer is one frame `join_reply_ms` after the Loot
//!   (OBSERVED 316 ms; the leave's the same, ours), the notice and the queue effect, built on the
//!   player's host (`crate::world::host::delves::public`).
//! - **Leaving without a word.** A player who leaves the sign's world or logs out is taken out
//!   silently ([`Ask::HubLeft`], [`Ask::Disconnected`]). A class switch takes it out with the
//!   removal frame ([`Ask::ClassChanged`]; the sign's "Class Changes: Locked", ours to dequeue),
//!   as the queue effect's end does after `effect_life_s` (INFERRED). A depth change of a publicly
//!   queued player is refused [`Refusal::UpdateQueuePublic`] on its hub host (`crate::world::host::delves::gateway`).
//! - **Matching** (plan §3 Q4 default): one bucket, oldest first, a pass every `tick_ms`. The
//!   first `cap` go in once `cap` are queued, else everyone once the oldest has waited
//!   `launch_after_s` (OBSERVED one solo launch after 90.95 s).
//! - **The launch**, per member: the AS line `$Delve_WorldGenerating`, the removal frame
//!   `removal_after_info_ms` later, then the world change `transfer_after_removal_ms` after that
//!   (OBSERVED 4 of 4), once the world is made.
//! - **The group's start.** Each member's public pair of the class it queued on
//!   ([`DelveRecord::pair`]); f28.f0 the group's score less its offset of
//!   round(15(n − 1)/7) depths ([`RatingData::public_start`]), the start depth its floor over 50,
//!   f28.f4 the group's share; f28.f3 a row per member {class, DPD f9, f5, f6, class power rank}
//!   (gap-1-12 §2.3; DPD f9 = Major + 3 until D3c's), f28.f5 the first queued, f28.f9 its world.
//! - **PvP while queued** ([`pvp_refused`]): a queued player's PvP is refused
//!   [`Refusal::PvpWhileQueued`], a PvP that would take a queued player in
//!   [`Refusal::TargetPvpWhileQueued`].
//!
//! Each notice is the matchmaker's `WORLD_LOC_NOTIFICATION` form (`crate::protocol::delves::queue`);
//! the refusals' form is ours, the official's never captured.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use libretrv_store::{AccountId, WorldId};
use libretrv_world::DelveKind;
use libretrv_world::delves::dpd;
use libretrv_world::delves::rating::{Pair, RatingData};
use libretrv_world::delves::store::DelveRecord;
use libretrv_world::delves::{DelveOrder, MemberRow, Refusal};
use serde::Deserialize;
use tokio::sync::mpsc::UnboundedSender;
use tracing::{debug, info, warn};

use super::{Ask, Desk, Members, Queue};
use crate::net::lock;
use crate::protocol::delves::queue as wire;
use crate::server::Shared;
use crate::travel;

/// data/delves/queue.yaml, built into the binary.
const QUEUE_YAML: &str = include_str!("../../../../data/delves/queue.yaml");

/// data/delves/queue.yaml: the Public Delve Queue (D8). Its file holds each value's source.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct QueueData {
    #[allow(dead_code, reason = "the file's provenance line")]
    pub(crate) src: String,
    /// The sign's prefab.
    pub(crate) sign: String,
    /// The queued player's effect.
    pub(crate) effect: String,
    pub(crate) tick_ms: u64,
    pub(crate) launch_after_s: u64,
    pub(crate) cap: usize,
    pub(crate) group_offset: GroupOffset,
    pub(crate) join_reply_ms: u64,
    pub(crate) removal_after_info_ms: [u64; 2],
    pub(crate) transfer_after_removal_ms: [u64; 2],
    pub(crate) effect_life_s: u64,
}

/// queue.yaml `group_offset`: round(depths·(n − 1)/over) depths for a group of n.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GroupOffset {
    pub(crate) depths: u32,
    pub(crate) over: u32,
}

impl GroupOffset {
    /// The offset in depths of a group of `members`: 0 alone, `depths` at `over` + 1.
    #[must_use]
    pub(crate) fn of(self, members: usize) -> u32 {
        let more = u32::try_from(members.saturating_sub(1)).unwrap_or(u32::MAX);
        let over = self.over.max(1);
        (self.depths.saturating_mul(more) + over / 2) / over
    }
}

/// The built-in queue data.
pub(crate) fn data() -> &'static QueueData {
    static DATA: LazyLock<QueueData> = LazyLock::new(|| {
        serde_norway::from_str(QUEUE_YAML).expect("built-in data/delves/queue.yaml")
    });
    &DATA
}

/// One player in the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Queued {
    pub(crate) account: AccountId,
    /// The class it queued on, by wire number; -1 for none.
    pub(crate) class: i64,
    /// When its Loot came.
    pub(crate) at: Instant,
}

/// The queue, oldest first, and the count of its frames, which the hosts show in order
/// (`crate::world::host::delves::public`).
#[derive(Debug, Default)]
pub(crate) struct PublicQueue {
    queued: Vec<Queued>,
    frames: u64,
}

impl PublicQueue {
    /// The next frame's number.
    fn frame(&mut self) -> u64 {
        self.frames += 1;
        self.frames
    }

    /// Takes `account` out; whether it was in.
    fn take(&mut self, account: AccountId) -> bool {
        let before = self.queued.len();
        self.queued.retain(|queued| queued.account != account);
        self.queued.len() < before
    }
}

/// What a world host holds of the desk: where the sign's asks go, and the one membership index,
/// read for the PvP refusals and to tell the desk of a queued player's class switch or leave.
#[derive(Debug, Clone)]
pub(crate) struct SignLink {
    asks: UnboundedSender<Ask>,
    members: Arc<Mutex<Members>>,
}

impl SignLink {
    /// Sends `ask` to the desk.
    pub(crate) fn ask(&self, ask: Ask) {
        let _ = self.asks.send(ask);
    }

    /// The queue `account` is in.
    pub(crate) fn queued(&self, account: AccountId) -> Option<Queue> {
        lock(&self.members).of.get(&account).copied()
    }
}

impl Desk {
    /// The link a world host keeps with `world.delves`; none without.
    pub(crate) fn sign_link(&self) -> Option<SignLink> {
        self.on.then(|| SignLink {
            asks: self.asks.clone(),
            members: Arc::clone(&self.members),
        })
    }

    /// The queue `account` is in.
    pub(crate) fn queued(&self, account: AccountId) -> Option<Queue> {
        lock(&self.members).of.get(&account).copied()
    }
}

/// Sends the desk its matchmaker's pass every `tick_ms` until trvd shuts down.
pub(super) fn tick_every(shared: &Arc<Shared>) {
    let served = Arc::clone(shared);
    shared.tracker.spawn(async move {
        let mut every = tokio::time::interval(Duration::from_millis(data().tick_ms.max(1)));
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = served.shutdown.cancelled() => break,
                _ = every.tick() => {}
            }
            if !served.delves.ask(Ask::PublicTick {
                now: Instant::now(),
            }) {
                break;
            }
        }
    });
}

/// The sign's Loot of `account`'s player, on class `class`, at `at` (module docs).
pub(super) fn sign_used(
    shared: &Arc<Shared>,
    queue: &mut PublicQueue,
    account: AccountId,
    class: i64,
    at: Instant,
) {
    let due = at + Duration::from_millis(data().join_reply_ms);
    match shared.delves.queued(account) {
        Some(Queue::Public) => {
            lock(&shared.delves.members).leave(account);
            queue.take(account);
            info!(%account, "left the Public Delve Queue");
            show(shared, account, queue.frame(), false, due);
        }
        _ => {
            let joined = lock(&shared.delves.members).join(account, Queue::Public);
            if let Err(refusal) = joined {
                return refuse(shared, account, refusal);
            }
            queue.queued.push(Queued { account, class, at });
            info!(%account, class, queued = queue.queued.len(), "joined the Public Delve Queue");
            show(shared, account, queue.frame(), true, due);
        }
    }
}

/// `account` taken out of the queue, told with the removal frame now when `told`; whether it was
/// in it.
pub(super) fn leave(
    shared: &Arc<Shared>,
    queue: &mut PublicQueue,
    account: AccountId,
    told: bool,
) -> bool {
    if !queue.take(account) {
        return false;
    }
    lock(&shared.delves.members).leave(account);
    if told {
        show(shared, account, queue.frame(), false, Instant::now());
    }
    true
}

/// `session`'s player logged out: out of its delve queue, silently.
pub(crate) fn logged_out(shared: &Shared, session: &crate::sessions::Session) {
    let account = session.account.id;
    if shared.delves.queued(account).is_some() {
        shared.delves.ask(Ask::Disconnected { account });
    }
}

/// The matchmaker's pass at `now`: the queue effect's end, then the launch (module docs).
pub(super) fn tick(shared: &Arc<Shared>, queue: &mut PublicQueue, now: Instant) {
    let data = data();
    let life = Duration::from_secs(data.effect_life_s);
    let ended: Vec<AccountId> = (queue.queued.iter())
        .filter(|queued| queued.at + life <= now)
        .map(|queued| queued.account)
        .collect();
    for account in ended {
        info!(%account, "the Public Delve Queue's effect ended");
        leave(shared, queue, account, true);
    }
    let waited = Duration::from_secs(data.launch_after_s);
    let full = queue.queued.len() >= data.cap;
    let due = queue
        .queued
        .first()
        .is_some_and(|oldest| oldest.at + waited <= now);
    if !full && !due {
        return;
    }
    let count = queue.queued.len().min(data.cap);
    let group: Vec<Queued> = queue.queued.drain(..count).collect();
    {
        let mut members = lock(&shared.delves.members);
        for queued in &group {
            members.leave(queued.account);
        }
    }
    let frames: Vec<u64> = group.iter().map(|_| queue.frame()).collect();
    info!(
        players = group.len(),
        full, "the Public Delve Queue launches a delve"
    );
    let served = Arc::clone(shared);
    shared
        .tracker
        .spawn(async move { launch(&served, group, frames).await });
}

/// The launch of `group`, its removal frames numbered `frames` (module docs).
async fn launch(shared: &Arc<Shared>, group: Vec<Queued>, frames: Vec<u64>) {
    let data = data();
    let info_at = Instant::now();
    let mut removed_at = HashMap::new();
    for (queued, frame) in group.iter().zip(frames) {
        if let Some(session) = shared.registry.in_world(queued.account) {
            session.post_line(crate::protocol::system_line(session.id, wire::GENERATING));
        }
        let at = info_at + draw(data.removal_after_info_ms);
        removed_at.insert(queued.account, at);
        show(shared, queued.account, frame, false, at);
    }
    let Some(order) = order_of(shared, &group).await else {
        warn!("a public delve's group had nobody left in a world");
        return;
    };
    let members = order.members.clone();
    let world = match super::make(shared, order).await {
        Ok(world) => world,
        Err(code) => {
            warn!(code, "a public delve could not be made");
            for account in members {
                notify(shared, account, wire::notice(wire::GENERATION_FAILED));
            }
            return;
        }
    };
    for account in members {
        let removed = removed_at.get(&account).copied().unwrap_or(info_at);
        let transfer_at = removed + draw(data.transfer_after_removal_ms);
        let served = Arc::clone(shared);
        shared.tracker.spawn(async move {
            tokio::time::sleep_until(transfer_at.into()).await;
            travel::into_delve(&served, account, world).await;
        });
    }
}

/// The order of `group`: each member's pair and row read where it is, those in no world left out
/// (module docs); `None` when nobody is left.
async fn order_of(shared: &Arc<Shared>, group: &[Queued]) -> Option<DelveOrder> {
    let mut read: Vec<(Pair, MemberRow)> = Vec::new();
    for &Queued { account, class, .. } in group {
        let host = shared.host_of(account);
        let row = host.call_world(move |store, host| host.public_member(store, account, class));
        if let Ok(Some(row)) = row.await {
            read.push(row);
        }
    }
    let first = read.first()?.1.account;
    let hub = shared.worlds.of_account(first).map(|(_, at)| at.world.id);
    let cap = shared.delves.sign_cap();
    Some(public_order(read, hub, cap))
}

/// A public order of `rows`, in queue order, from the hub `hub` (module docs): the group's start,
/// its depth and share, its rows, the first queued its creator; the sign's cap `cap` (0x3B4
/// s1.18, the install's), world.yaml's without one.
fn public_order(
    rows: Vec<(Pair, MemberRow)>,
    hub: Option<WorldId>,
    cap: Option<u32>,
) -> DelveOrder {
    let world = crate::world::host::delves::data();
    let rating = RatingData::builtin();
    let pairs: Vec<Pair> = rows.iter().map(|(pair, _)| *pair).collect();
    let offset = data().group_offset.of(pairs.len());
    let score = rating.public_start(&pairs, offset).unwrap_or(0.0);
    let members = rows.iter().map(|(_, row)| row.account).collect();
    let mut order = DelveOrder::private(world, rating.depth(score), members);
    order.mode = DelveKind::Public;
    order.score = score;
    order.share = rating
        .group_share(&pairs)
        .unwrap_or(world.creation.private_f4);
    order.ratings = rows.into_iter().map(|(_, row)| row).collect();
    order.hub = hub;
    if let Some(cap) = cap {
        order.cap = cap;
    }
    order
}

/// A member's pair and f28.f3 row from its `record`, queued on `class` at `power_rank` (module
/// docs).
pub(crate) fn member_row(
    record: &DelveRecord,
    account: AccountId,
    class: i64,
    power_rank: i64,
) -> (Pair, MemberRow) {
    let rating = RatingData::builtin();
    let pair =
        (record.pair(DelveKind::Public, class, rating)).unwrap_or_else(|| rating.default_pair());
    let done = record.completions;
    let row = MemberRow {
        account,
        class,
        // DelvePlayerData f9 at entry (D3c's).
        plain: u64::try_from(dpd::f9(i64::from(done.major))).unwrap_or(0),
        f2: i64::from(done.minor),
        f3: i64::from(done.major),
        power_rank,
    };
    (pair, row)
}

/// `account`'s queue frame number `frame`, `queued` or removed, shown at `due` on its host; a
/// queued one only while the player still is.
fn show(shared: &Arc<Shared>, account: AccountId, frame: u64, queued: bool, due: Instant) {
    let served = Arc::clone(shared);
    shared.tracker.spawn(async move {
        tokio::time::sleep_until(due.into()).await;
        if queued && served.delves.queued(account) != Some(Queue::Public) {
            return;
        }
        let host = served.host_of(account);
        host.post_world(move |_, host| host.public_queue_frame(account, frame, queued));
    });
}

/// `refusal` of `account`'s player, counted and told as a matchmaker notice (ours).
pub(crate) fn refuse(shared: &Shared, account: AccountId, refusal: Refusal) {
    debug!(%account, %refusal, "a Public Delve Queue ask refused");
    shared.telemetry.refused(&refusal);
    if let Some(key) = refusal.key() {
        notify(shared, account, wire::notice(key));
    }
}

/// A delve's seat refused to `account`'s player (`crate::travel`'s delve seat), counted: shown by
/// `OnRequestDenied (reason, false)` on its own 0x2F0 where the client has a reason for it
/// ([`Refusal::denied_reason`]: `$EnterWorldFail_ClosedDelve`, `_PlayerAlreadyInDelve`), else as
/// [`refuse`]'s notice.
pub(crate) fn seat_refused(shared: &Shared, account: AccountId, refusal: Refusal) {
    let Some(reason) = refusal.denied_reason() else {
        return refuse(shared, account, refusal);
    };
    debug!(%account, %refusal, reason, "a delve's seat refused");
    shared.telemetry.refused(&refusal);
    let host = shared.host_of(account);
    host.post_world(move |_, host| host.delve_denied(account, reason));
}

/// `notice` on `account`'s world connection.
fn notify(shared: &Shared, account: AccountId, notice: libretrv_codec::RawMessage) {
    let host = shared.host_of(account);
    host.post_world(move |_, host| host.club_notices(account, vec![notice]));
}

/// A PvP of `account`'s player, with `target`'s when it takes one in: refused while either is in a
/// delve queue (module docs); whether it was.
pub(crate) fn pvp_refused(shared: &Shared, account: AccountId, target: Option<AccountId>) -> bool {
    let refusal = if shared.delves.queued(account).is_some() {
        Refusal::PvpWhileQueued
    } else if target.is_some_and(|target| shared.delves.queued(target).is_some()) {
        Refusal::TargetPvpWhileQueued
    } else {
        return false;
    };
    refuse(shared, account, refusal);
    true
}

/// A draw between `low` and `high` ms, both in.
fn draw([low, high]: [u64; 2]) -> Duration {
    let mut bytes = [0u8; 8];
    let random = match crate::token::fill_random(&mut bytes) {
        Ok(()) => u64::from_le_bytes(bytes),
        Err(_) => std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| u64::from(since.subsec_nanos())),
    };
    let span = high.saturating_sub(low).saturating_add(1);
    Duration::from_millis(low + random % span)
}
