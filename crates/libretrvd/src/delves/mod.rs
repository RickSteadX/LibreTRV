//! The Delves' desk (plan §1.8): every ask that makes a delve's world goes through one queue,
//! answered one at a time, as the Shadow Tower's are (`crate::tower`). It keeps one membership
//! index over the private gateways' groups ([`private`], D7) and the Public Delve Queue
//! ([`public`], D8), so that an account is in one queue at most ([`Refusal::AlreadyQueued`]); the
//! delves it made and their modes; and each account's rolling list of the delve worlds it
//! entered, which the own 0x2F0 of a delve's entry carries (`crate::world::host::delves::touch`).
//!
//! The players reach the Delves only with `world.delves`; an admin's `/delve <depth> [public]`
//! launches one either way, with no stepper ([`Ask::Launch`]).
//!
//! A hub's world host reaches the desk through a [`DeskLink`]: the membership index, which a
//! gateway's group joins and leaves on the host's thread, at once (D7), and the asks.

pub(crate) mod private;
pub(crate) mod public;

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use libretrv_codec::RawMessage;
use libretrv_store::{AccountId, WorldId};
use libretrv_world::DelveKind;
use libretrv_world::EntityId;
use libretrv_world::delves::{DelveOrder, Refusal};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::sync::oneshot;
use tracing::{debug, info};

use crate::net::lock;
use crate::server::Shared;
use crate::travel;

/// One ask of the desk. The sign's asks are D8's. A private gateway's placement, depth and Ready
/// are answered on its hub's world host, which joins the index itself ([`DeskLink`]); its rush
/// comes here (D7).
#[derive(Debug)]
#[allow(
    dead_code,
    reason = "every ask is declared up front (plan §1.8); D7 and D8 send theirs"
)]
pub(crate) enum Ask {
    /// The creator's Rush at a gateway: its group is told the delve generates, and goes in at
    /// the rush's time ([`private::rush`], D7).
    Rush(Box<private::Rush>),
    /// A player joins a gateway's group (D7).
    JoinPrivate {
        account: AccountId,
        gateway: EntityId,
    },
    /// A player leaves its gateway's group (D7).
    LeavePrivate { account: AccountId },
    /// A player's Loot on the Public Delve Queue's sign, on class `class` (wire number, -1 for
    /// none), at `at`: it joins the queue, or leaves it when it is in (D8).
    JoinPublic {
        account: AccountId,
        class: i64,
        at: Instant,
    },
    /// A player leaves the Public Delve Queue (D8).
    LeavePublic { account: AccountId },
    /// A queued player switched class (D8: its rating pair changes).
    ClassChanged { account: AccountId },
    /// A queued player's session ended.
    Disconnected { account: AccountId },
    /// A queued player left the hub.
    HubLeft { account: AccountId },
    /// The public queue's matching pass at `now` (D8; a test's clock may run ahead).
    PublicTick { now: Instant },
    /// A delve of an order made now and its members taken in.
    Launch(Box<Launch>),
}

/// [`Ask::Launch`]: the order, and where the world made, or the refusal's code, goes.
#[derive(Debug)]
pub(crate) struct Launch {
    pub(crate) order: DelveOrder,
    pub(crate) done: Option<oneshot::Sender<Result<WorldId, i32>>>,
}

/// The queue an account is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Queue {
    /// A private gateway's group.
    Private(EntityId),
    /// The Public Delve Queue.
    Public,
}

/// The one membership index over both queues (plan §1.8).
#[derive(Debug, Default)]
pub(crate) struct Members {
    of: HashMap<AccountId, Queue>,
}

impl Members {
    /// Puts `account` in `queue`.
    ///
    /// # Errors
    ///
    /// [`Refusal::AlreadyQueued`] while it is in a queue, this one too.
    pub(crate) fn join(&mut self, account: AccountId, queue: Queue) -> Result<(), Refusal> {
        if self.of.contains_key(&account) {
            return Err(Refusal::AlreadyQueued);
        }
        self.of.insert(account, queue);
        Ok(())
    }

    /// Takes `account` out of its queue; the queue it was in.
    pub(crate) fn leave(&mut self, account: AccountId) -> Option<Queue> {
        self.of.remove(&account)
    }

    /// The queue `account` is in.
    pub(crate) fn queue_of(&self, account: AccountId) -> Option<Queue> {
        self.of.get(&account).copied()
    }
}

/// What a world host holds of the desk (module docs): `world.delves`, the asks, the one
/// membership index and the gateways served.
#[derive(Debug, Clone)]
pub(crate) struct DeskLink {
    /// `world.delves`.
    pub(crate) on: bool,
    asks: UnboundedSender<Ask>,
    members: Arc<Mutex<Members>>,
    /// The gateway items served ([`private::GatewayKinds`]).
    pub(crate) kinds: Arc<private::GatewayKinds>,
}

impl DeskLink {
    /// Queues `ask`; whether the desk still reads its asks.
    pub(crate) fn ask(&self, ask: Ask) -> bool {
        self.asks.send(ask).is_ok()
    }

    /// [`Members::join`] of the one index.
    ///
    /// # Errors
    ///
    /// [`Refusal::AlreadyQueued`] while `account` is in a queue.
    pub(crate) fn join(&self, account: AccountId, queue: Queue) -> Result<(), Refusal> {
        lock(&self.members).join(account, queue)
    }

    /// [`Members::leave`] of the one index.
    pub(crate) fn leave(&self, account: AccountId) -> Option<Queue> {
        lock(&self.members).leave(account)
    }

    /// [`Members::queue_of`] of the one index.
    pub(crate) fn queue_of(&self, account: AccountId) -> Option<Queue> {
        lock(&self.members).queue_of(account)
    }
}

/// The desk trvd keeps ([`Shared`]'s `delves`).
#[derive(Debug)]
pub(crate) struct Desk {
    /// `world.delves`.
    on: bool,
    asks: UnboundedSender<Ask>,
    /// The one membership index, shared with the world hosts' links ([`DeskLink`]) and read by
    /// the sign and the PvP refusals ([`public::SignLink`], [`public::pvp_refused`]).
    members: Arc<Mutex<Members>>,
    /// The gateway items served.
    kinds: Arc<private::GatewayKinds>,
    /// The delves made and served, by world, with their modes.
    worlds: Mutex<HashMap<WorldId, DelveKind>>,
    /// Each account's delve worlds entered, on the wire, the newest last (gap-1-9 §3).
    entered: Mutex<HashMap<AccountId, VecDeque<i64>>>,
}

impl Desk {
    /// The desk, with `world.delves` `on` and the gateways `kinds`, and where its asks are read.
    pub(crate) fn new(
        on: bool,
        kinds: Arc<private::GatewayKinds>,
    ) -> (Self, UnboundedReceiver<Ask>) {
        let (asks, asked) = tokio::sync::mpsc::unbounded_channel();
        let desk = Self {
            on,
            asks,
            members: Arc::default(),
            kinds,
            worlds: Mutex::new(HashMap::new()),
            entered: Mutex::new(HashMap::new()),
        };
        (desk, asked)
    }

    /// Queues `ask`; whether the desk still reads its asks.
    pub(crate) fn ask(&self, ask: Ask) -> bool {
        self.asks.send(ask).is_ok()
    }

    /// The link a world host keeps ([`DeskLink`]).
    pub(crate) fn link(&self) -> DeskLink {
        DeskLink {
            on: self.on,
            asks: self.asks.clone(),
            members: Arc::clone(&self.members),
            kinds: Arc::clone(&self.kinds),
        }
    }

    /// The Public Delve Queue sign's cap, read from the install ([`private::GatewayKinds`]).
    pub(crate) fn sign_cap(&self) -> Option<u32> {
        self.kinds.sign_cap()
    }

    /// The mode of the delve `world`, none for a world that is no delve the desk made.
    pub(crate) fn mode_of(&self, world: WorldId) -> Option<DelveKind> {
        let worlds = self.worlds.lock().unwrap_or_else(PoisonError::into_inner);
        worlds.get(&world).copied()
    }

    /// The delve worlds ended ([`crate::travel::end_idle_delves`]).
    pub(crate) fn ended(&self, worlds: &[WorldId]) {
        let mut made = self.worlds.lock().unwrap_or_else(PoisonError::into_inner);
        for world in worlds {
            made.remove(world);
        }
    }

    /// `account`'s rolling list as it stands, the newest last ([`DelveDesk::entered`]).
    pub(crate) fn recent(&self, account: AccountId) -> Vec<i64> {
        let entered = self.entered.lock().unwrap_or_else(PoisonError::into_inner);
        (entered.get(&account)).map_or_else(Vec::new, |list| list.iter().copied().collect())
    }

    /// `account` entered the world of `wire`, its id on the wire, made for it (a delve, an
    /// adventure2 world): its rolling list with it last, at most `len` long.
    pub(crate) fn entered(&self, account: AccountId, wire: i64, len: usize) -> Vec<i64> {
        let mut entered = self.entered.lock().unwrap_or_else(PoisonError::into_inner);
        let list = entered.entry(account).or_default();
        list.push_back(wire);
        while list.len() > len {
            list.pop_front();
        }
        list.iter().copied().collect()
    }
}

/// The own 0x2F0 of `account`'s entry into the served `instance` as its entity `own`, the frame
/// after `WORLD_LOCAL_PLAYER_LOADED`, with its throttle `throttle` as its record keeps it
/// (`WorldHost::delve_throttle`); none for a world that is no delve the desk made.
pub(crate) fn entry_touch(
    shared: &Shared,
    instance: &crate::world::Instance,
    account: AccountId,
    own: u64,
    throttle: Option<(i64, f32)>,
) -> Option<RawMessage> {
    // A cave's own update instead (`crate::world::host::geode::entry::touch`).
    if instance.world.kind == libretrv_store::WorldKind::GeodeCave {
        return Some(cave_touch(shared, instance, account, own));
    }
    let mode = shared.delves.mode_of(instance.world.id)?;
    let data = crate::world::host::delves::data();
    let len = data.throttle_touch.list_len;
    let worlds = (shared.delves).entered(account, instance.wire_world_id(), len);
    let now = crate::tower::now_ms();
    Some(crate::world::host::delves::touch(
        own, mode, &worlds, now, throttle,
    ))
}

/// A cave's own update of the frame after `WORLD_LOCAL_PLAYER_LOADED`: 0x36, with the 0x2F0 of
/// the made worlds for the account the cave was made for, f2 0.21-0.24 s before now
/// (`crate::world::host::geode::entry::touch`).
fn cave_touch(
    shared: &Shared,
    instance: &crate::world::Instance,
    account: AccountId,
    own: u64,
) -> RawMessage {
    use crate::world::host::geode::entry;
    let made = shared.caves.take_touch(instance.world.id, account);
    let made = made.as_ref().map(|(worlds, level)| {
        let [low, high] = entry::data().transfer.touch_before_s;
        let span = ((high - low) * 1000.0).max(0.0) as u64;
        let before = (low * 1000.0) as i64
            + i64::try_from(libretrv_world::geode::visits::within([0, span], own)).unwrap_or(0);
        let at = crate::protocol::filetime(crate::tower::now_ms() - before);
        (worlds.as_slice(), at, *level)
    });
    entry::touch(own, made)
}

/// Answers `asks` one at a time until trvd shuts down. Without `world.delves` the players' asks
/// are dropped; an admin's launch is answered either way.
pub(crate) fn serve(shared: &Arc<Shared>, mut asks: UnboundedReceiver<Ask>) {
    let served = Arc::clone(shared);
    if shared.delves.on {
        public::tick_every(shared);
    }
    shared.tracker.spawn(async move {
        let members = Arc::clone(&served.delves.members);
        let mut queue = public::PublicQueue::default();
        loop {
            let ask = tokio::select! {
                () = served.shutdown.cancelled() => break,
                ask = asks.recv() => ask,
            };
            match ask {
                Some(Ask::Launch(launch)) => {
                    let Launch { order, done } = *launch;
                    let made = launch_order(&served, order, None).await;
                    if let Some(done) = done {
                        let _ = done.send(made);
                    }
                }
                // Its members wait about 2 s; the desk reads on meanwhile.
                Some(Ask::Rush(rush)) => {
                    let rushed = Arc::clone(&served);
                    served.tracker.spawn(async move {
                        let _ = private::rush(&rushed, *rush).await;
                    });
                }
                Some(Ask::LeavePublic { account }) => {
                    public::leave(&served, &mut queue, account, true);
                }
                Some(Ask::LeavePrivate { account })
                | Some(Ask::Disconnected { account } | Ask::HubLeft { account }) => {
                    // Silent: the player is gone from the sign's world (D8).
                    public::leave(&served, &mut queue, account, false);
                    lock(&members).leave(account);
                }
                Some(ask) if !served.delves.on => {
                    debug!(
                        ?ask,
                        "the Delves are off (world.delves): the ask is dropped"
                    );
                }
                Some(Ask::JoinPrivate { account, gateway }) => {
                    joined(
                        &served,
                        &mut lock(&members),
                        account,
                        Queue::Private(gateway),
                    );
                }
                Some(Ask::JoinPublic { account, class, at }) => {
                    public::sign_used(&served, &mut queue, account, class, at)
                }
                Some(Ask::ClassChanged { account }) => {
                    public::leave(&served, &mut queue, account, true);
                }
                Some(Ask::PublicTick { now }) => public::tick(&served, &mut queue, now),
                None => break,
            }
        }
    });
}

/// `account` put in `queue` when it is in none; a refusal is counted (its answer to the player is
/// D7's and D8's).
fn joined(shared: &Shared, members: &mut Members, account: AccountId, queue: Queue) {
    if let Err(refusal) = members.join(account, queue) {
        debug!(%account, ?queue, %refusal, "a delve queue's join refused");
        shared.telemetry.refused(&refusal);
    }
}

/// Serves a delve of `order` and takes its members in, not before `at` when given; the world, or
/// the refusal's code.
async fn launch_order(
    shared: &Arc<Shared>,
    order: DelveOrder,
    at: Option<tokio::time::Instant>,
) -> Result<WorldId, i32> {
    let members = order.members.clone();
    let world = make(shared, order).await?;
    if let Some(at) = at {
        tokio::time::sleep_until(at).await;
    }
    for member in members {
        travel::into_delve(shared, member, world).await;
    }
    Ok(world)
}

/// Serves a delve of `order`, kept with its mode; the world, or the refusal's code.
async fn make(shared: &Arc<Shared>, order: DelveOrder) -> Result<WorldId, i32> {
    let (members, mode) = (order.members.len(), order.mode);
    let instance = travel::serve_delve(shared, order).await?;
    let world = instance.world.id;
    (shared.delves.worlds.lock())
        .unwrap_or_else(PoisonError::into_inner)
        .insert(world, mode);
    info!(%world, port = instance.port, ?mode, members, "a delve is served");
    Ok(world)
}
