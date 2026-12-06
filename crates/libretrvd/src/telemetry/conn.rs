//! What one connection counts on its own task ([`ConnTally`]): every call the client makes, by its
//! key, with how trvd met it and its field shape, and the requests the client waits on, from
//! their arrival until trvd's answer goes out. The tally goes to the book every
//! `merge_every_s` and at the connection's end, so that no packet takes the book's lock.
//!
//! A call counts when `Conn::recv` gives its message to the dispatch, one message a call, never
//! at the frame's split. A top-level message counts there by its type, `handled` unless the
//! dispatch says otherwise ([`ConnTally::outcome`]). The envelopes `WORLD_NET_EVENT` and
//! `AUTH_SESSION_DATA` get no key of their own: the dispatch counts the net event and the inner
//! it handles, with the key it holds ([`ConnTally::event`], [`ConnTally::count`]). Names count as
//! the game's own only (the catalogue, [`super::catalog`]); any other client string is
//! `<unlisted:len>`. A shape is the kinds of the fields, never a value, and only after the login.
//!
//! The tally also sees how its connection runs and ends: the frames it sends (the largest by
//! the message that made it, those past `big_frame_bytes`), the gaps between the frames a
//! joined client sends (a stall past `stall_ms`, unless next to a frame that sets the draw
//! distance: the client's settings pause, [`ConnTally::frame_in`]), a world change, and the end's reason
//! ([`ConnTally::ended`], `disconnect`). A world connection the client dropped while in its world
//! is handed to the book as a possible crash ([`Telemetry::world_dropped`]) with its flight: the
//! kinds it last received and sent, never a value.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime};

use libretrv_admin::results::{CallRow, Histogram, ReplyRow};
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message, RawMessage};
use libretrv_world::WorldContent;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::Telemetry;
use super::book::{Delta, Minute};
use super::catalog::{Answer, CallId, Catalog, ITEM_RPC_ANSWER, NoteClass, catalog};
use crate::world::net_event::{self, Param};

/// Requests a connection follows at once; the oldest past it is `untracked`.
const OPEN_MAX: usize = 64;
/// Interaction begins a connection remembers for their cancels.
const BEGINS_MAX: usize = 32;
/// How long a begin is remembered for its cancel: trvd cancels by default at once, so a cancel
/// later than this is the end of a use, not a default (ours).
const BEGIN_KEPT: Duration = Duration::from_secs(5);
/// Call keys a connection keeps between two merges; the rest count under `<overflow>`.
const KEYS_MAX: usize = 512;
/// The longest shape kept, in bytes.
const SHAPE_MAX: usize = 128;
/// An unlisted name's length is kept up to this.
const UNLISTED_LEN_MAX: usize = 64;
/// Messages received and frames sent a connection's flight keeps, each.
const FLIGHT_MAX: usize = 16;
/// How long a frame stays the recent largest of a crash suspect's flight.
const RECENT: Duration = Duration::from_secs(5);
/// Frames from this size on are kept by the message that made them (`frame_max`), ours.
const FRAME_FLOOR: usize = 16 << 10;
/// A gap between a joined client's frames from this long on goes into `rx_gap_ms`.
const GAP_FLOOR: Duration = Duration::from_secs(1);
/// The ends by the client ([`ConnTally::ended`]): a world connection that ends so while its
/// player is in its world may be a crash.
pub(crate) const PEER_CLOSED: &str = "peer_closed";
pub(crate) const PEER_RESET: &str = "peer_reset";

/// The connection a [`ConnTally`] counts for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    As,
    World,
    Map,
}

impl Role {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::As => "as",
            Self::World => "world",
            Self::Map => "map",
        }
    }
}

/// How trvd met a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) enum Outcome {
    /// An arm ran.
    #[default]
    Handled,
    /// A net event that came before the player entered its world, whatever its arm did.
    BeforeEntry,
    /// `note_event`'s reason, classed by data/telemetry.yaml `notes:` at the merge.
    Ignored(&'static str),
    /// Dropped for a reason that is its own class: `ignored:<class>`.
    Dropped(&'static str),
    /// No arm for it.
    Unhandled,
    /// It does not decode.
    Undecodable,
    /// An item RPC no arm serves.
    NotServed,
    /// An interaction trvd cancelled at its begin (`CancelInteractionRPC`): a use it does not
    /// serve.
    Cancelled,
}

impl Outcome {
    fn label(self, catalog: &Catalog) -> Cow<'static, str> {
        match self {
            Self::Handled => "handled".into(),
            Self::BeforeEntry => "before_entry".into(),
            Self::Ignored(reason) => match catalog.note_class(reason) {
                Some(NoteClass::Layout) => "ignored:layout".into(),
                Some(NoteClass::Refused) => "ignored:refused".into(),
                Some(NoteClass::ByDesign) => "ignored:by_design".into(),
                None => "ignored".into(),
            },
            Self::Dropped(class) => format!("ignored:{class}").into(),
            Self::Unhandled => "unhandled".into(),
            Self::Undecodable => "undecodable".into(),
            Self::NotServed => "not_served".into(),
            Self::Cancelled => "cancelled".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum CallKind {
    Message,
    Inner,
    Event,
    Rpc,
}

impl CallKind {
    fn name(self) -> &'static str {
        match self {
            Self::Message => "message",
            Self::Inner => "inner",
            Self::Event => "event",
            Self::Rpc => "rpc",
        }
    }
}

/// A call's name: a known one, a message type the catalogue does not list, or a client string
/// that is none of the game's names, by its length alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum CallName {
    Known(CallId),
    Type(u32),
    Unlisted(usize),
    Missing,
    Overflow,
}

impl CallName {
    fn of(name: &[u8]) -> Self {
        std::str::from_utf8(name)
            .ok()
            .and_then(|name| catalog().id(name))
            .map_or(
                Self::Unlisted(name.len().min(UNLISTED_LEN_MAX + 1)),
                Self::Known,
            )
    }

    fn id(self) -> Option<CallId> {
        match self {
            Self::Known(id) => Some(id),
            _ => None,
        }
    }

    fn text(self, catalog: &Catalog) -> Cow<'static, str> {
        match self {
            Self::Known(id) => catalog.name(id).into(),
            Self::Type(type_id) => match wire::type_name(type_id) {
                Some(name) => name.into(),
                None => libretrv_schema::format_type_id(type_id).into(),
            },
            Self::Unlisted(len) if len > UNLISTED_LEN_MAX => {
                format!("<unlisted:{UNLISTED_LEN_MAX}+>").into()
            }
            Self::Unlisted(len) => format!("<unlisted:{len}>").into(),
            Self::Missing => "<none>".into(),
            Self::Overflow => super::book::OVERFLOW.into(),
        }
    }
}

/// What a call is counted under: its kind, its name (a wrapper's and its RPC's for an RPC) and
/// its field 4 (an RPC's component). The connection is the tally's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct CallKey {
    kind: CallKind,
    name: CallName,
    rpc: Option<CallName>,
    f4: Option<i64>,
}

impl CallKey {
    /// A top-level message of `type_id`.
    pub(crate) fn message(type_id: u32) -> Self {
        let name = catalog()
            .message(type_id)
            .map_or(CallName::Type(type_id), CallName::Known);
        Self {
            kind: CallKind::Message,
            name,
            rpc: None,
            f4: None,
        }
    }

    /// The inner of an `AUTH_SESSION_DATA`, of `inner_type`.
    pub(crate) fn inner(inner_type: Option<u32>) -> Self {
        let name = inner_type.map_or(CallName::Missing, |type_id| {
            catalog()
                .message(type_id)
                .map_or(CallName::Type(type_id), CallName::Known)
        });
        Self {
            kind: CallKind::Inner,
            name,
            rpc: None,
            f4: None,
        }
    }

    fn name_text(&self, catalog: &Catalog) -> String {
        let name = self.name.text(catalog);
        match self.rpc {
            Some(rpc) => format!("{name}/{}", rpc.text(catalog)),
            None => name.into_owned(),
        }
    }

    /// The reply rule of this request, if the client waits on one.
    fn ask(&self, catalog: &Catalog) -> Option<u16> {
        let rpc = match self.rpc {
            Some(rpc) => Some(rpc.id()?),
            None => None,
        };
        catalog.ask(self.name.id()?, rpc)
    }

    fn overflow(kind: CallKind) -> Self {
        Self {
            kind,
            name: CallName::Overflow,
            rpc: None,
            f4: None,
        }
    }
}

/// One key's counts between two merges.
#[derive(Debug)]
struct CallTally {
    n: u64,
    out: HashMap<Outcome, u64>,
    first: Minute,
    last: Minute,
    /// Its shape the first time it came in the period.
    shape: Option<String>,
}

/// One request kind's answers between two merges.
#[derive(Debug, Default)]
struct ReplyTally {
    answered: u64,
    refused: u64,
    late: u64,
    never: u64,
    untracked: u64,
    ms: Histogram,
}

/// A request waiting for its answer.
#[derive(Debug, Clone, Copy)]
struct Open {
    rule: u16,
    key: CallKey,
    at: Instant,
}

/// A net event the dispatch is about to handle ([`ConnTally::event`]): its key, the RPC inside
/// it, and their shapes when they are new in the period.
#[derive(Debug)]
pub(crate) struct EventCall {
    event: CallKey,
    shape: Option<String>,
    rpc: Option<(CallKey, Option<String>)>,
}

/// What one connection counts on its own task, given to the book every `merge_every_s` and at
/// its end ([`Telemetry::merge_conn`]). `None` in `Conn` when telemetry is off.
#[derive(Debug)]
pub(crate) struct ConnTally {
    telemetry: Arc<Telemetry>,
    role: Role,
    logged_in: bool,
    /// The world's kind and tier ([`super::world_label`]), once in one.
    world: Option<String>,
    /// The player's own entity, in memory only: answers and cancels that may go to others too
    /// count for this connection only when they are about it.
    entity: Option<u64>,
    /// The session's random tag, in memory only: pairs a world connection's end with its
    /// session's logout.
    session: Option<u64>,
    /// When the AS connection's session began: its length goes into `session_s` at the end.
    started: Option<SystemTime>,
    /// The session's end, cancelled before a world connection's end by a clean quit.
    session_end: Option<CancellationToken>,
    /// Why the connection ended: the first reason given ([`ConnTally::ended`]), and whether the
    /// session had ended by then (read then: the connection's own guard may end it after).
    end: Option<(&'static str, bool)>,
    /// When the player entered its world ([`ConnTally::set_joined`]).
    joined: Option<Instant>,
    /// Whether a frame came since the entry: the gap before it is the client's loading.
    armed: bool,
    /// The frame being read set the draw distance (`WORLD_CHANNEL_JOIN2`).
    sets_draw: bool,
    /// A gap past `stall_ms` and its sample, held until the frame that closed it is read.
    held_stall: Option<(u64, Value)>,
    /// A world change is under way: the end is trvd's, and the gaps the client's change.
    transferring: bool,
    /// The kinds last received and sent.
    flight: Flight,
    /// The largest frame sent since the last merge.
    frame_max: u64,
    /// The world's content, which tells a begin's path that is a game key from any other.
    content: Option<Arc<WorldContent>>,
    calls: HashMap<CallKey, CallTally>,
    replies: HashMap<u16, ReplyTally>,
    open: VecDeque<Open>,
    /// The interactions begun, oldest first: when, the counter, the path as the game names it
    /// and the begin's key, until their cancel, their end or [`BEGIN_KEPT`].
    begins: VecDeque<Begin>,
    /// A cancel of the begin being handled went out: the begin counts as `cancelled`.
    cancelling: bool,
    /// The refusals the dispatch recorded ([`ConnTally::refusals`]).
    refusals: Arc<AtomicU32>,
    /// The net event being handled ([`ConnTally::event`]): its key, its RPC's, and the refusals
    /// counted before it began. A refusal counted meanwhile closes its request as refused.
    handling: Option<(CallKey, Option<CallKey>, u32)>,
    /// Its issues and uses.
    delta: Delta,
    merged: Instant,
    every: Duration,
}

impl ConnTally {
    pub(crate) fn new(telemetry: Arc<Telemetry>, role: Role, every: Duration) -> Self {
        Self {
            telemetry,
            role,
            logged_in: false,
            world: None,
            entity: None,
            session: None,
            started: None,
            session_end: None,
            end: None,
            joined: None,
            armed: false,
            sets_draw: false,
            held_stall: None,
            transferring: false,
            flight: Flight::default(),
            frame_max: 0,
            content: None,
            calls: HashMap::new(),
            replies: HashMap::new(),
            open: VecDeque::new(),
            begins: VecDeque::new(),
            cancelling: false,
            refusals: Arc::default(),
            handling: None,
            delta: Delta::default(),
            merged: Instant::now(),
            every,
        }
    }

    /// The world port's connection turned out to be `role`'s (its first message tells).
    pub(crate) fn set_role(&mut self, role: Role) {
        self.role = role;
    }

    /// The count the dispatch adds a refusal to: a request refused while it is handled closes as
    /// refused, whether trvd answers it (a store purchase's refusal) or not (an unknown class).
    pub(crate) fn refusals(&self) -> Arc<AtomicU32> {
        Arc::clone(&self.refusals)
    }

    /// Counts `n` of issue `class`/`key`: a cap met, a drop, a desync (trvd's own words).
    pub(crate) fn issue(&mut self, class: &'static str, key: &'static str, n: u64) {
        self.delta.issue(class, key, n);
    }

    /// Whether a refusal was counted since the net event being handled began.
    fn refusing(&self) -> bool {
        self.handling
            .is_some_and(|(_, _, before)| self.refusals.load(Ordering::Relaxed) != before)
    }

    /// Whether `key` is the net event being handled or its RPC.
    fn is_handling(&self, key: &CallKey) -> bool {
        self.handling
            .is_some_and(|(event, rpc, _)| event == *key || rpc == Some(*key))
    }

    /// The connection logged in: shapes are taken from now on.
    pub(crate) fn logged_in(&mut self) {
        self.logged_in = true;
    }

    /// The AS connection's session: its tag (in memory only) and when it began.
    pub(crate) fn set_session(&mut self, tag: u64, started: SystemTime) {
        self.session = Some(tag);
        self.started = Some(started);
    }

    /// The client's `AUTH_HANDSHAKE` version, `accepted` or not: kept when it has the form of
    /// a version check (`STABLE-103-457`, an upper-case word and two numbers), else by its
    /// length alone.
    pub(crate) fn client_version(&mut self, version: &str, accepted: bool) {
        let version = version.trim();
        let mut parts = version.split('-');
        let word = parts.next().unwrap_or_default();
        let numbers: Vec<&str> = parts.collect();
        let formed = (1..=16).contains(&word.len())
            && word.bytes().all(|b| b.is_ascii_uppercase())
            && numbers.len() == 2
            && numbers
                .iter()
                .all(|n| (1..=8).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()));
        let key = if formed {
            version.to_owned()
        } else {
            CallName::Unlisted(version.len().min(UNLISTED_LEN_MAX + 1))
                .text(catalog())
                .into_owned()
        };
        let verdict = if accepted { "accepted" } else { "refused" };
        self.delta
            .usage("client_version", format!("{key} {verdict}"), None, 1, 0);
    }

    /// Records `value` into histogram `name` (trvd's own name).
    pub(crate) fn record(&mut self, name: &'static str, value: u64) {
        self.delta.record(name, value);
    }

    /// The connection serves a player in `world` ([`super::world_label`]), its own entity
    /// `entity`, of session `tag`, `content` the world's.
    pub(crate) fn in_world(
        &mut self,
        world: String,
        entity: Option<u64>,
        tag: u64,
        content: Option<Arc<WorldContent>>,
    ) {
        self.world = Some(world);
        self.entity = entity;
        self.session = Some(tag);
        self.content = content;
    }

    /// The session's end, which a clean quit cancels (a world connection's).
    pub(crate) fn watch_session(&mut self, end: CancellationToken) {
        self.session_end = Some(end);
    }

    /// The player entered its world: a `world_entry` of its world, and from its next frame on,
    /// gaps count as stalls.
    pub(crate) fn set_joined(&mut self) {
        self.joined = Some(Instant::now());
        self.armed = false;
        let world = self.world.clone().unwrap_or_else(|| "<none>".to_owned());
        self.delta.usage("world_entry", world, None, 1, 0);
    }

    /// The connection ends for `reason` (trvd's own word), unless one was given before.
    pub(crate) fn ended(&mut self, reason: &'static str) {
        if self.end.is_none() {
            let over = self.session_end.as_ref();
            self.end = Some((reason, over.is_some_and(CancellationToken::is_cancelled)));
        }
    }

    /// A frame came `gap` after the one before: a joined client's gap over `stall_ms` is a
    /// stall, kept with the last frame sent before it. A gap next to a frame that sets the draw
    /// distance, the one before it or the one that closes it, is the client's settings pause
    /// instead: accepting Settings > Video stops the client for 7.7 to 7.9 s around its
    /// `WORLD_CHANNEL_JOIN2` (OBSERVED, R0 rig n=2, 103-457).
    pub(crate) fn frame_in(&mut self, gap: Duration) {
        self.settle_stall();
        let after_draw = std::mem::take(&mut self.sets_draw);
        if self.joined.is_none() || self.transferring || !std::mem::replace(&mut self.armed, true) {
            return;
        }
        if gap < GAP_FLOOR {
            return;
        }
        let ms = millis(gap);
        self.delta.record("rx_gap_ms", ms);
        if ms <= self.telemetry.thresholds().stall_ms {
            return;
        }
        if after_draw {
            self.settings_pause(ms);
            return;
        }
        let now = Instant::now();
        let last = self.flight.tx.back().map(|(at, name, bytes)| {
            json!({"kind": name.text(catalog()), "bytes": bytes, "ms_before": millis(now - *at)})
        });
        let sample = json!({"gap_ms": ms, "world": self.world, "last_sent": last});
        self.held_stall = Some((ms, sample));
    }

    /// The gap held is a stall: its closing frame set no draw distance.
    fn settle_stall(&mut self) {
        if let Some((_, sample)) = self.held_stall.take() {
            self.delta.issue("crash_risk", "stall", 1);
            self.delta.sample("stalls", sample);
        }
    }

    /// A gap of `ms` that the client's own settings made: a use, never a crash risk.
    fn settings_pause(&mut self, ms: u64) {
        let world = self.world.clone().unwrap_or_else(|| "<none>".to_owned());
        self.delta.usage("settings_pause", world, None, 1, ms);
    }

    /// A world change began: the transfer goes out and trvd closes the connection.
    pub(crate) fn transfer_begun(&mut self) {
        self.ended("world_change");
        self.transferring = true;
    }

    /// The world change's connection closed after `waited`, by the client (`client_closed`) or
    /// by trvd at its bound; the session's next world connection knows when it changed.
    pub(crate) fn transferred(&mut self, waited: Duration, client_closed: bool) {
        if client_closed {
            self.delta.issue("crash_risk", "transfer_closed", 1);
            self.delta.record("transfer_waited_ms", millis(waited));
        } else {
            self.delta.issue("crash_risk", "transfer_kept", 1);
        }
        if let Some(tag) = self.session {
            self.telemetry.changed(tag);
        }
    }

    /// A message `Conn::recv` gives the dispatch: counted `handled` under its type, unless it is
    /// an envelope, whose inner the dispatch counts. The tally goes to the book first when due.
    pub(crate) fn received(&mut self, message: &RawMessage) {
        if self.merged.elapsed() >= self.every {
            self.merge();
        }
        if message.type_id == wire::WorldChannelJoin2::TYPE_ID {
            self.sets_draw = true;
            if let Some((ms, _)) = self.held_stall.take() {
                self.settings_pause(ms);
            }
        }
        if matches!(
            message.type_id,
            wire::WorldNetEvent::TYPE_ID | wire::AuthSessionData::TYPE_ID
        ) {
            return;
        }
        let key = CallKey::message(message.type_id);
        self.arrived(key);
        let logged_in = self.logged_in;
        self.add(key, Outcome::Handled, || {
            logged_in.then(|| fields_shape(message))
        });
    }

    /// A message after the login whose fields do not parse (it never reaches the dispatch).
    pub(crate) fn undecodable(&mut self, type_id: u32) {
        self.count(CallKey::message(type_id), Outcome::Undecodable);
    }

    /// The dispatch met the message of `type_id` it was given with `outcome`: one of its
    /// `handled` counts moves there (an envelope, which has none, is counted).
    pub(crate) fn outcome(&mut self, type_id: u32, outcome: Outcome) {
        let key = CallKey::message(type_id);
        if !self.moved(&key, outcome) {
            self.count(key, outcome);
        }
    }

    /// Moves one of `key`'s `handled` counts of the period to `outcome`, if it holds one.
    fn moved(&mut self, key: &CallKey, outcome: Outcome) -> bool {
        self.calls
            .get_mut(key)
            .is_some_and(|call| match call.out.get_mut(&Outcome::Handled) {
                Some(handled) if *handled > 0 => {
                    *handled -= 1;
                    *call.out.entry(outcome).or_default() += 1;
                    true
                }
                _ => false,
            })
    }

    /// A request of `key` arrived: it waits for its answer if the client waits on one.
    pub(crate) fn arrived(&mut self, key: CallKey) {
        if key.kind != CallKind::Rpc {
            self.flight.received(key.name);
        }
        let Some(rule) = key.ask(catalog()) else {
            return;
        };
        if self.open.len() >= OPEN_MAX
            && let Some(oldest) = self.open.pop_front()
        {
            self.replies.entry(oldest.rule).or_default().untracked += 1;
        }
        self.open.push_back(Open {
            rule,
            key,
            at: Instant::now(),
        });
    }

    /// Counts one call of `key` met with `outcome`.
    pub(crate) fn count(&mut self, key: CallKey, outcome: Outcome) {
        self.add(key, outcome, || None);
    }

    fn add(&mut self, key: CallKey, outcome: Outcome, shape: impl FnOnce() -> Option<String>) {
        let key = self.bounded(key);
        let now = Minute::now();
        let call = self.calls.entry(key).or_insert_with(|| CallTally {
            n: 0,
            out: HashMap::new(),
            first: now,
            last: now,
            shape: shape(),
        });
        call.n += 1;
        call.last = now;
        *call.out.entry(outcome).or_default() += 1;
    }

    /// `key`, or its kind's overflow once the tally holds [`KEYS_MAX`] keys.
    fn bounded(&self, key: CallKey) -> CallKey {
        if self.calls.len() >= KEYS_MAX && !self.calls.contains_key(&key) {
            CallKey::overflow(key.kind)
        } else {
            key
        }
    }

    /// Whether a shape of `key` is to be taken: after the login, the first time in the period.
    fn fresh(&self, key: &CallKey) -> bool {
        self.logged_in && !self.calls.contains_key(key)
    }

    /// A `WORLD_NET_EVENT` the dispatch is about to handle, read from its raw fields: its key by
    /// name and field 4, an RPC wrapper's RPC, the interaction a `BeginOrQueueInteraction`
    /// begins, and the requests they are. [`ConnTally::event_done`] counts them.
    pub(crate) fn event(&mut self, message: &RawMessage) -> EventCall {
        let event = event_key(message);
        let name = event.name;
        let blob = message
            .field(1)
            .and_then(|field| field.value.as_bytes())
            .map_or(&[][..], |bytes| &bytes[..]);
        let shape = self.fresh(&event).then(|| params_shape(blob));
        let named = name.id().map(|id| catalog().name(id));
        let params = match named {
            Some(net_event::BEGIN_OR_QUEUE_INTERACTION | net_event::END_OR_QUEUE_INTERACTION)
            | Some(RPC_ITEM | RPC_EFFECT | RPC_BEHAVIOUR) => {
                net_event::parse_params(blob).unwrap_or_default()
            }
            _ => Vec::new(),
        };
        match named {
            Some(net_event::BEGIN_OR_QUEUE_INTERACTION) => self.begun(&params, event),
            Some(net_event::END_OR_QUEUE_INTERACTION) => self.ended_use(&params),
            _ => {}
        }
        match named {
            Some(LOG_BANDWIDTH) => self.bandwidth(blob),
            Some(LOG_MEMORY) => self.memory(blob),
            _ => {}
        }
        let rpc = named
            .and_then(|wrapper| rpc_of(wrapper, &params))
            .map(|(rpc, f4, payload)| {
                let key = CallKey {
                    kind: CallKind::Rpc,
                    name,
                    rpc: Some(rpc),
                    f4,
                };
                let shape = self
                    .fresh(&key)
                    .then(|| params_shape(payload.strip_suffix(&[0x00]).unwrap_or(payload)));
                (key, shape)
            });
        self.arrived(event);
        if let Some((key, _)) = &rpc {
            self.arrived(*key);
        }
        let before = self.refusals.load(Ordering::Relaxed);
        self.handling = Some((event, rpc.as_ref().map(|(key, _)| *key), before));
        EventCall { event, shape, rpc }
    }

    /// A message read and dropped with `outcome` (during a world change): counted under its key,
    /// a net event by its name and field 4, and no request of it waits for an answer.
    pub(crate) fn dropped(&mut self, message: &RawMessage, outcome: Outcome) {
        if message.type_id == wire::WorldNetEvent::TYPE_ID {
            self.count(event_key(message), outcome);
            return;
        }
        let key = CallKey::message(message.type_id);
        if let Some(at) = self.open.iter().rposition(|open| open.key == key) {
            self.open.remove(at);
        }
        self.outcome(message.type_id, outcome);
    }

    /// Counts the net event `call` met with `outcome`, and its RPC with `rpc`. A request refused
    /// while it was handled that got no answer closes as refused.
    pub(crate) fn event_done(&mut self, call: EventCall, outcome: Outcome, rpc: Outcome) {
        let EventCall {
            event,
            shape,
            rpc: inner,
        } = call;
        if self.refusing() {
            for key in inner
                .as_ref()
                .map(|(key, _)| *key)
                .into_iter()
                .chain([event])
            {
                self.close_refused(key);
            }
        }
        self.handling = None;
        let cancelled = std::mem::take(&mut self.cancelling);
        let outcome = if cancelled && outcome == Outcome::Handled {
            Outcome::Cancelled
        } else {
            outcome
        };
        self.add(event, outcome, || shape);
        if let Some((key, shape)) = inner {
            self.add(key, rpc, || shape);
        }
    }

    /// `LogBandwidth (int, int)`: its first number, a figure of the client's (INFERRED a byte
    /// rate, s7-net-events.md), goes into the `bandwidth` histogram; any other shape is not read.
    fn bandwidth(&mut self, blob: &[u8]) {
        if let Ok([Param::Int(figure), Param::Int(_)]) = net_event::parse_params(blob).as_deref() {
            self.delta
                .record("bandwidth", u64::try_from(*figure).unwrap_or(0));
        }
    }

    /// `LogMemory`'s figure (FACT: one string parameter), into the `memory` histogram when it is
    /// a whole number, its unit the client's (INFERRED: MB); any other text is not kept.
    fn memory(&mut self, blob: &[u8]) {
        let params = net_event::parse_params(blob).unwrap_or_default();
        let figure = match params.as_slice() {
            [param] => param
                .as_i64()
                .and_then(|n| u64::try_from(n).ok())
                .or_else(|| {
                    let text = std::str::from_utf8(param.as_text()?).ok()?;
                    text.trim().parse::<u64>().ok()
                }),
            _ => None,
        };
        if let Some(figure) = figure {
            self.delta.record("memory", figure);
        }
    }

    /// `BeginOrQueueInteraction (subject, counter, path)` of `key`: its path counts as an ability
    /// used, as the game names it ([`game_path`]), and is remembered by counter for a cancel.
    fn begun(&mut self, params: &[Param], key: CallKey) {
        let [_, counter, path, ..] = params else {
            return;
        };
        let (Some(counter), Some(path)) = (counter.as_i64(), path.as_text()) else {
            return;
        };
        let path = game_path(self.content.as_deref(), path);
        self.delta.usage(
            "ability",
            path.clone(),
            self.world.clone().map(Cow::Owned),
            1,
            0,
        );
        self.forget_begins();
        if self.begins.len() >= BEGINS_MAX {
            self.begins.pop_front();
        }
        self.begins.push_back(Begin {
            at: Instant::now(),
            counter,
            path,
            key,
        });
    }

    /// `EndOrQueueInteraction (counter, path)`: the client ended the use, no cancel follows.
    fn ended_use(&mut self, params: &[Param]) {
        if let Some(counter) = params.first().and_then(Param::as_i64) {
            self.begins.retain(|begin| begin.counter != counter);
        }
    }

    /// Forgets the begins older than [`BEGIN_KEPT`].
    fn forget_begins(&mut self) {
        while self
            .begins
            .front()
            .is_some_and(|begin| begin.at.elapsed() > BEGIN_KEPT)
        {
            self.begins.pop_front();
        }
    }

    /// A frame of the messages of `parts`, `bytes` long, goes out on the connection: its kind and
    /// size, the answers it holds to requests that wait, and the cancels of interactions begun
    /// here.
    pub(crate) fn sent(&mut self, parts: &[&[RawMessage]], bytes: usize) {
        self.frame_out(parts, bytes);
        self.forget_begins();
        if self.open.is_empty() && self.begins.is_empty() {
            return;
        }
        for message in parts.iter().flat_map(|part| part.iter()) {
            self.sent_one(message);
        }
    }

    /// The frame's kind, its first message's, into the flight; a frame from [`FRAME_FLOOR`] on
    /// by its largest message, the most bytes kept, and one past `big_frame_bytes` counted.
    fn frame_out(&mut self, parts: &[&[RawMessage]], bytes: usize) {
        let messages = || parts.iter().flat_map(|part| part.iter());
        let Some(first) = messages().next() else {
            return;
        };
        let size = u64::try_from(bytes).unwrap_or(u64::MAX);
        self.frame_max = self.frame_max.max(size);
        self.flight.sent(sent_name(first), size);
        if bytes < FRAME_FLOOR {
            return;
        }
        let largest = messages().max_by_key(|message| message.encoded_len());
        let name = largest.map_or_else(|| sent_name(first), sent_name);
        let name = name.text(catalog()).into_owned();
        if size > self.telemetry.thresholds().big_frame_bytes {
            self.delta
                .issue("crash_risk", format!("big_frame/{name}"), 1);
        }
        let world = self.world.clone().map(Cow::Owned);
        self.delta.usage("frame_max", name, world, 1, size);
    }

    fn sent_one(&mut self, message: &RawMessage) {
        let catalog = catalog();
        let (id, own) = if message.type_id == wire::WorldNetEvent::TYPE_ID {
            let Some(name) = message.field(2).and_then(|field| field.value.as_bytes()) else {
                return;
            };
            let own = self.entity.is_some_and(|entity| {
                message.field(0).and_then(|field| field.value.as_int()) == Some(entity.into())
            });
            if own && name[..] == *net_event::CANCEL_INTERACTION_RPC.as_bytes() {
                self.cancelled(message);
            }
            if self.open.is_empty() {
                return;
            }
            let Some(id) = std::str::from_utf8(name)
                .ok()
                .and_then(|name| catalog.id(name))
            else {
                return;
            };
            (id, own)
        } else {
            if self.open.is_empty() {
                return;
            }
            let Some(id) = catalog.message(message.type_id) else {
                return;
            };
            // A message on this connection is this client's own.
            (id, true)
        };
        // An item RPC's answer by its param 1, read only while such a request waits.
        let inner = (catalog.name(id) == ITEM_RPC_ANSWER
            && self.open.iter().any(|open| {
                catalog
                    .rule(open.rule)
                    .is_some_and(|(_, rule)| rule.wants_item_rpc())
            }))
        .then(|| item_rpc_name(message))
        .flatten();
        let answers = |answers: &[Answer]| {
            answers.iter().any(|answer| match *answer {
                Answer::Name(name) => name == id,
                Answer::ItemRpc(rpc) => inner == Some(rpc),
            })
        };
        let found = self.open.iter().enumerate().find_map(|(at, open)| {
            let (row, rule) = catalog.rule(open.rule)?;
            if row.shared && !own {
                return None;
            }
            if answers(&rule.answers) {
                Some((at, false))
            } else if answers(&rule.refused) {
                Some((at, true))
            } else {
                None
            }
        });
        if let Some((at, refused)) = found
            && let Some(open) = self.open.remove(at)
        {
            let refused = refused || (self.refusing() && self.is_handling(&open.key));
            self.close(open, refused);
        }
    }

    fn close(&mut self, open: Open, refused: bool) {
        let ms = millis(open.at.elapsed());
        let late_ms = catalog()
            .rule(open.rule)
            .map_or(u64::MAX, |(row, _)| row.late_ms);
        let reply = self.replies.entry(open.rule).or_default();
        reply.ms.record(ms);
        if refused {
            reply.refused += 1;
        } else {
            reply.answered += 1;
            if ms > late_ms {
                reply.late += 1;
            }
        }
    }

    /// Closes the request of `key` that waits as refused.
    pub(crate) fn close_refused(&mut self, key: CallKey) {
        if let Some(at) = self.open.iter().position(|open| open.key == key)
            && let Some(open) = self.open.remove(at)
        {
            self.close(open, true);
        }
    }

    /// A `CancelInteractionRPC (counter)` of the own entity: the begin it cancels counts by its
    /// path (`data_miss`/`cancelled:<path>`) and as a `cancelled` call. One counted already moves
    /// a `handled` to it; one whose period was merged counts the outcome alone, the call having
    /// counted then.
    fn cancelled(&mut self, message: &RawMessage) {
        let params = message
            .field(1)
            .and_then(|field| field.value.as_bytes())
            .and_then(|blob| net_event::parse_params(blob).ok())
            .unwrap_or_default();
        let Some(counter) = params.first().and_then(Param::as_i64) else {
            return;
        };
        let Some(at) = self
            .begins
            .iter()
            .position(|begin| begin.counter == counter)
        else {
            return;
        };
        let Some(Begin { path, key, .. }) = self.begins.remove(at) else {
            return;
        };
        self.delta
            .issue("data_miss", format!("cancelled:{path}"), 1);
        if self.is_handling(&key) {
            self.cancelling = true;
        } else if !self.moved(&key, Outcome::Cancelled) {
            let key = self.bounded(key);
            let now = Minute::now();
            let call = self.calls.entry(key).or_insert_with(|| CallTally {
                n: 0,
                out: HashMap::new(),
                first: now,
                last: now,
                shape: None,
            });
            call.last = now;
            *call.out.entry(Outcome::Cancelled).or_default() += 1;
        }
    }

    /// Requests open past their never bound, or all of them (`all`), count as never answered.
    fn expire(&mut self, all: bool) {
        let catalog = catalog();
        let replies = &mut self.replies;
        self.open.retain(|open| {
            let never = catalog
                .rule(open.rule)
                .map_or(u64::MAX, |(row, _)| row.never_ms);
            let gone = all || open.at.elapsed() >= Duration::from_millis(never);
            if gone {
                replies.entry(open.rule).or_default().never += 1;
            }
            !gone
        });
    }

    /// Gives what the tally counted since its last merge to the book.
    pub(crate) fn merge(&mut self) {
        self.expire(false);
        self.merged = Instant::now();
        let largest = std::mem::take(&mut self.frame_max);
        if largest > 0 {
            self.delta.usage("frame_max", "<any>", None, 0, largest);
        }
        let delta = ConnDelta {
            role: self.role,
            world: self.world.clone(),
            calls: std::mem::take(&mut self.calls),
            replies: std::mem::take(&mut self.replies),
            delta: std::mem::take(&mut self.delta),
        };
        self.telemetry.merge_conn(delta);
    }

    /// The connection ended: by its reason, `disconnect`/`<role>/<reason>`; a world connection
    /// the client dropped while in its world goes to the book as a possible crash; every request
    /// still open was never answered.
    pub(crate) fn finish(&mut self) {
        self.settle_stall();
        let (reason, session_over) = self.end.unwrap_or(if self.logged_in {
            ("unknown", false)
        } else {
            ("before_login", false)
        });
        let key = format!("{}/{reason}", self.role.name());
        self.delta.issue("disconnect", key, 1);
        if let Some(started) = self.started.filter(|_| self.role == Role::As) {
            let length = started.elapsed().map_or(0, |length| length.as_secs());
            self.delta.record("session_s", length);
            self.delta.usage("session", "ended", None, 1, 0);
        }
        let dropped = self.dropped_by_client(reason) && !session_over;
        if let Some(tag) = self.session.filter(|_| dropped) {
            self.telemetry.world_dropped(tag, self.flight_sample());
        }
        self.expire(true);
        self.merge();
    }

    /// Whether the client dropped this world connection while its player was in its world,
    /// with no world change under way. One whose session had ended first was a clean quit.
    fn dropped_by_client(&self, reason: &str) -> bool {
        self.role == Role::World
            && self.joined.is_some()
            && !self.transferring
            && matches!(reason, PEER_CLOSED | PEER_RESET)
    }

    /// A crash suspect's sample: the world, how long the player was in it, and the kinds last
    /// received and sent with their milliseconds before the end.
    fn flight_sample(&self) -> Value {
        let catalog = catalog();
        let now = Instant::now();
        let received: Vec<Value> = self
            .flight
            .rx
            .iter()
            .map(|(at, name)| json!({"kind": name.text(catalog), "ms_before": millis(now - *at)}))
            .collect();
        let sent: Vec<Value> = self
            .flight
            .tx
            .iter()
            .map(|(at, name, bytes)| {
                let ms = millis(now - *at);
                json!({"kind": name.text(catalog), "bytes": bytes, "ms_before": ms})
            })
            .collect();
        let largest = self
            .flight
            .largest
            .filter(|(at, ..)| at.elapsed() <= RECENT)
            .map(|(at, name, bytes)| {
                let ms = millis(now - at);
                json!({"kind": name.text(catalog), "bytes": bytes, "ms_before": ms})
            });
        json!({
            "world": self.world,
            "ms_in_world": self.joined.map(|at| millis(at.elapsed())),
            "received": received,
            "sent": sent,
            "largest_recent": largest,
        })
    }
}

/// An interaction begun on the connection, remembered for its cancel ([`ConnTally::cancelled`]).
#[derive(Debug)]
struct Begin {
    at: Instant,
    counter: i64,
    /// Its path as the game names it ([`game_path`]).
    path: String,
    /// The `BeginOrQueueInteraction` call it came in.
    key: CallKey,
}

/// A begin's `path` as `content` names it, an item's or a prefab's key ([`Prefabs::get`] folds
/// the case and drops `prefabs/` and the extension); `<world interactive>` for none, `<other>`
/// for anything not a game key, which may be a client string.
///
/// [`Prefabs::get`]: libretrv_content::tables::Prefabs::get
fn game_path(content: Option<&WorldContent>, path: &[u8]) -> String {
    if path.is_empty() {
        return "<world interactive>".to_owned();
    }
    std::str::from_utf8(path)
        .ok()
        .zip(content)
        .and_then(|(path, content)| {
            let item = content.items.get(path).map(|item| item.path.clone());
            item.or_else(|| content.prefabs.get(path).map(|prefab| prefab.path.clone()))
        })
        .unwrap_or_else(|| "<other>".to_owned())
}

/// The last kinds a connection received and sent, each with when, and the largest frame of the
/// last [`RECENT`].
#[derive(Debug, Default)]
struct Flight {
    rx: VecDeque<(Instant, CallName)>,
    tx: VecDeque<(Instant, CallName, u64)>,
    largest: Option<(Instant, CallName, u64)>,
}

impl Flight {
    fn received(&mut self, name: CallName) {
        if self.rx.len() >= FLIGHT_MAX {
            self.rx.pop_front();
        }
        self.rx.push_back((Instant::now(), name));
    }

    fn sent(&mut self, name: CallName, bytes: u64) {
        let now = Instant::now();
        if self.tx.len() >= FLIGHT_MAX {
            self.tx.pop_front();
        }
        self.tx.push_back((now, name, bytes));
        let replace = self
            .largest
            .is_none_or(|(at, _, most)| bytes >= most || now - at > RECENT);
        if replace {
            self.largest = Some((now, name, bytes));
        }
    }
}

/// A `WORLD_NET_EVENT`'s key: its name and field 4.
fn event_key(message: &RawMessage) -> CallKey {
    let name = message
        .field(2)
        .and_then(|field| field.value.as_bytes())
        .map_or(CallName::Missing, |name| CallName::of(name));
    let f4 = message
        .field(4)
        .and_then(|field| field.value.as_int())
        .and_then(|f4| i64::try_from(f4).ok());
    CallKey {
        kind: CallKind::Event,
        name,
        rpc: None,
        f4,
    }
}

/// What a sent message is known by: a net event by its name, any other by its type.
fn sent_name(message: &RawMessage) -> CallName {
    if message.type_id == wire::WorldNetEvent::TYPE_ID {
        message
            .field(2)
            .and_then(|field| field.value.as_bytes())
            .map_or(CallName::Missing, |name| CallName::of(name))
    } else {
        CallKey::message(message.type_id).name
    }
}

fn millis(time: Duration) -> u64 {
    u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
}

/// The client's figure the telemetry keeps in a histogram ([`ConnTally::bandwidth`]).
const LOG_BANDWIDTH: &str = "LogBandwidth";

/// The client's memory report ([`ConnTally::memory`]).
const LOG_MEMORY: &str = "LogMemory";
/// The RPC wrappers the client sends.
const RPC_ITEM: &str = net_event::RECEIVE_ITEM_RPC_FROM_CLIENT;
const RPC_EFFECT: &str = "ReceiveEffectRPCFromClient";
const RPC_BEHAVIOUR: &str = "ReceiveBehaviorRPCFromClient";

/// The RPC inside wrapper `wrapper`'s `params`, counted from 0: its name, its component (the
/// key's field 4) and its payload. The item and effect wrappers are `(i64 item, string rpc, int
/// component, i64 counter, string payload)`, the behaviour wrapper `(int, string rpc, string
/// payload)` with no component (calls.md 4.0).
fn rpc_of<'a>(wrapper: &str, params: &'a [Param]) -> Option<(CallName, Option<i64>, &'a [u8])> {
    match wrapper {
        RPC_ITEM | RPC_EFFECT => {
            let rpc = params.get(1)?.as_text()?;
            let component = params.get(2).and_then(Param::as_i64);
            let payload = params.get(4).and_then(Param::as_text).unwrap_or_default();
            Some((CallName::of(rpc), component, payload))
        }
        RPC_BEHAVIOUR => {
            let rpc = params.get(1)?.as_text()?;
            let payload = params.get(2).and_then(Param::as_text).unwrap_or_default();
            Some((CallName::of(rpc), None, payload))
        }
        _ => None,
    }
}

/// The RPC a `ReceiveItemRPC` answers with, its param 1, if it is a known name.
fn item_rpc_name(message: &RawMessage) -> Option<CallId> {
    let blob = message.field(1)?.value.as_bytes()?;
    let params = net_event::parse_params(blob).ok()?;
    let name = std::str::from_utf8(params.get(1)?.as_text()?).ok()?;
    catalog().id(name)
}

/// A message's shape: `number:wire` of each field, never a value.
fn fields_shape(message: &RawMessage) -> String {
    let mut shape = String::new();
    for field in &message.fields {
        if !shape.is_empty() {
            shape.push(' ');
        }
        let _ = write!(shape, "{}:{}", field.num, field.wire);
        if shape.len() > SHAPE_MAX {
            break;
        }
    }
    if shape.is_empty() {
        "none".to_owned()
    } else {
        capped(shape)
    }
}

/// A parameter blob's shape: its kinds in brackets, never a value.
fn params_shape(blob: &[u8]) -> String {
    capped(format!("({})", net_event::describe_kinds(blob)))
}

fn capped(mut shape: String) -> String {
    if shape.len() > SHAPE_MAX {
        let mut at = SHAPE_MAX;
        while !shape.is_char_boundary(at) {
            at -= 1;
        }
        shape.truncate(at);
        shape.push_str("...");
    }
    shape
}

/// What a [`ConnTally`] counted between two merges.
#[derive(Debug)]
pub(crate) struct ConnDelta {
    role: Role,
    world: Option<String>,
    calls: HashMap<CallKey, CallTally>,
    replies: HashMap<u16, ReplyTally>,
    delta: Delta,
}

impl ConnDelta {
    pub(crate) fn is_empty(&self) -> bool {
        self.calls.is_empty() && self.replies.is_empty() && self.delta.is_empty()
    }

    /// Its calls and replies as rows, and its issues and uses.
    /// A `note_event` reason of the `layout` class also counts as `desync`/`layout`.
    pub(crate) fn rows(self, catalog: &Catalog) -> (Vec<CallRow>, Vec<ReplyRow>, Delta) {
        let role = self.role.name();
        let world = self.world;
        let mut delta = self.delta;
        let calls = self
            .calls
            .into_iter()
            .map(|(key, call)| {
                let name = key.name_text(catalog);
                let mut out = BTreeMap::new();
                let mut reasons = BTreeMap::new();
                for (outcome, n) in call.out.into_iter().filter(|(_, n)| *n > 0) {
                    *out.entry(outcome.label(catalog).into_owned()).or_default() += n;
                    if let Outcome::Ignored(reason) = outcome {
                        *reasons.entry(reason.to_owned()).or_default() += n;
                        if catalog.note_class(reason) == Some(NoteClass::Layout) {
                            delta.issue("desync", "layout", n);
                        }
                    }
                }
                let area = catalog.area(&name, key.f4.and_then(|f4| u32::try_from(f4).ok()));
                CallRow {
                    role: role.to_owned(),
                    kind: key.kind.name().to_owned(),
                    expects: catalog.expects(&name).name().to_owned(),
                    officially_answered: false,
                    name,
                    f4: key.f4,
                    area,
                    n: call.n,
                    out,
                    first: call.first.to_string(),
                    last: call.last.to_string(),
                    worlds: world.iter().map(|world| (world.clone(), call.n)).collect(),
                    shapes: call.shape.into_iter().collect(),
                    shapes_more: 0,
                    reasons,
                }
            })
            .collect();
        let replies = self
            .replies
            .into_iter()
            .filter_map(|(at, reply)| {
                let (row, _) = catalog.rule(at)?;
                Some(ReplyRow {
                    ask: row.ask.clone(),
                    answered: reply.answered,
                    refused: reply.refused,
                    late: reply.late,
                    never: reply.never,
                    untracked: reply.untracked,
                    ms: reply.ms,
                })
            })
            .collect();
        (calls, replies, delta)
    }
}

#[cfg(test)]
mod tests {
    use libretrv_content::tables::{Prefab, Prefabs};

    use super::*;

    /// An answer trvd holds back (`timeouts.hold_answer`) counts as never given at the client's
    /// own clock for its step: 120 s for a login step, 240 s for the world's data, since the map
    /// load asks for the hub at 120 s and fails only at its second expiry (FACT, 103-457).
    #[test]
    fn a_held_answer_times_out_at_the_clock_the_exe_reads() {
        let mut tally = ConnTally::new(Arc::clone(Telemetry::off()), Role::World, Duration::MAX);
        for asked in [wire::WorldChannelJoin::TYPE_ID, wire::WorldReady::TYPE_ID] {
            tally.received(&RawMessage::empty(asked));
        }
        let never = |tally: &ConnTally, ask: &str| {
            let replies = tally.replies.iter();
            let replies = replies.filter(|(rule, _)| catalog().rule(**rule).unwrap().0.ask == ask);
            replies.map(|(_, reply)| reply.never).sum::<u64>()
        };
        let waited = |tally: &mut ConnTally, secs: u64| {
            for open in &mut tally.open {
                open.at = Instant::now()
                    .checked_sub(Duration::from_secs(secs))
                    .unwrap();
            }
            tally.expire(false);
        };
        waited(&mut tally, 119);
        assert_eq!((never(&tally, "WORLD_READY"), tally.open.len()), (0, 2));
        waited(&mut tally, 121);
        assert_eq!(never(&tally, "WORLD_READY"), 1);
        assert_eq!(never(&tally, "WORLD_CHANNEL_JOIN"), 0);
        waited(&mut tally, 239);
        assert_eq!(never(&tally, "WORLD_CHANNEL_JOIN"), 0);
        waited(&mut tally, 241);
        assert_eq!(never(&tally, "WORLD_CHANNEL_JOIN"), 1);
        assert_eq!(
            crate::protocol::login_answer("WORLD_DATA"),
            Some(wire::WorldData::TYPE_ID)
        );
    }

    #[test]
    fn a_begins_path_counts_by_its_game_key_and_any_other_text_as_other() {
        let content = Arc::unwrap_or_clone(crate::world::tables::placeholder());
        let ability = Prefab {
            path: "abilities/zqprobe/use".to_owned(),
            ..Prefab::default()
        };
        let content = content.with_prefabs(Prefabs::from_prefabs([ability]));
        let path = |path: &[u8]| game_path(Some(&content), path);
        // The key as the client may write it: the prefab folder, the case and the extension.
        assert_eq!(
            path(b"prefabs/Abilities/ZQprobe/use.binfab"),
            "abilities/zqprobe/use"
        );
        assert_eq!(path(b"abilities/zqprobe/use"), "abilities/zqprobe/use");
        assert_eq!(path(b"ZQ a player's text"), "<other>");
        assert_eq!(path(b""), "<world interactive>");
        assert_eq!(game_path(None, b"abilities/zqprobe/use"), "<other>");
    }
}
