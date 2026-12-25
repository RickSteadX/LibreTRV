//! The outboxes that carry the world host's frames to each player's game and map-data
//! connections.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use libretrv_admin::results::{Occupancy, OutboxCounts};
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message, RawMessage, RawValue};
use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TrySendError;
use tokio_util::sync::CancellationToken;

use crate::world::net_event;

/// Most frames one player's outbox holds.
pub(crate) const OUTBOX_MESSAGES: usize = 512;

/// Most bytes (encoded messages) one player's outbox holds: 1 MiB. A transform update is under 64
/// bytes and a class change some kilobytes, not a protocol value.
pub(crate) const OUTBOX_BYTES: usize = 1024 * 1024;

/// Most frames one player's map-data outbox holds ([`map_outbox`]).
pub(crate) const MAP_OUTBOX_FRAMES: usize = 1024;

/// Most bytes one player's map-data outbox holds: a map column is 1.7 to 7.6 KB compressed,
/// so this is a few hundred of them.
pub(crate) const MAP_OUTBOX_BYTES: usize = 2 * 1024 * 1024;

/// Most bytes of the messages a [`Lane`] joins in one frame. The official world frames
/// reached 1.37 MB before deflating (the S1 capture).
pub(crate) const FRAME_BYTES: usize = crate::world::build::MAP_FRAME_BYTES;

/// Most messages a [`Lane`] joins in one frame: the official server sent up to 431 in a world
/// frame and 423 in a map-data frame (the S1 and hub-world captures), under both.
pub(crate) const FRAME_MESSAGES: usize = 400;

/// How a [`Lane`] hands its messages to the outbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct LaneSettings {
    /// Whether what it is given waits for the tick's [`Lane::flush`], so that one think's messages
    /// share one frame, rather than going at once (`network.frame_per_think`).
    pub(crate) per_think: bool,
    /// The most of its connection's measured drain the outbox may hold before messages wait in
    /// the lane, where a newer relay replaces an older one (`network.outbox_latency_ms`); `None`
    /// holds them back only past half the outbox.
    pub(crate) latency: Option<Duration>,
}

/// How a message is delivered to an outbox; a frame goes as its most reliable message, the
/// variants in order of reliability (`Ord`, [`Lane::take_frame`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Delivery {
    /// Movement, block hits: dropped when the client stopped reading.
    Lossy,
    /// Anything the client must not miss: the connection closes rather than drop it.
    Reliable,
}

/// What became of a pushed message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pushed {
    Queued,
    Dropped,
    FellBehind,
    Gone,
}

/// Messages that go to many players, made once: a player's or a mob's move, an effect's change. Each
/// of those who are sent them holds the same ones.
pub(crate) struct SharedFrame {
    messages: Vec<RawMessage>,
    len: usize,
    /// [`only_relays`] and [`repeats_relay`], which a [`Lane`] asks for each player.
    relays: bool,
    repeats: bool,
}

impl SharedFrame {
    pub(crate) fn new(messages: Vec<RawMessage>) -> Arc<Self> {
        Arc::new(Self {
            len: frame_len(&messages),
            relays: only_relays(&messages),
            repeats: repeats_relay(&messages),
            messages,
        })
    }

    pub(crate) fn messages(&self) -> &[RawMessage] {
        &self.messages
    }
}

/// What a pass holds for a player until it ends ([`Lane::send_parts`]).
pub(crate) enum Part {
    One(RawMessage),
    Shared(Arc<SharedFrame>),
}

impl Part {
    pub(crate) fn messages(&self) -> &[RawMessage] {
        match self {
            Self::One(message) => std::slice::from_ref(message),
            Self::Shared(shared) => &shared.messages,
        }
    }

    fn encoded_len(&self) -> usize {
        match self {
            Self::One(message) => message.encoded_len(),
            Self::Shared(shared) => shared.len,
        }
    }

    pub(crate) fn into_messages(self) -> Vec<RawMessage> {
        match self {
            Self::One(message) => vec![message],
            Self::Shared(shared) => shared.messages.clone(),
        }
    }
}

/// The messages of one wire frame on their way to a player.
pub(crate) enum Frame {
    Own(Vec<RawMessage>),
    Shared(Arc<SharedFrame>),
    /// Parts, and their messages' encoded bytes.
    Joined(Vec<Part>, usize),
}

impl Frame {
    /// Its messages in order, by where they lie.
    pub(crate) fn parts(&self) -> impl Iterator<Item = &[RawMessage]> {
        let (one, parts) = match self {
            Self::Own(messages) => (Some(&messages[..]), &[][..]),
            Self::Shared(shared) => (Some(&shared.messages[..]), &[][..]),
            Self::Joined(parts, _) => (None, &parts[..]),
        };
        one.into_iter().chain(parts.iter().map(Part::messages))
    }

    /// How many messages it holds.
    pub(crate) fn count(&self) -> usize {
        self.parts().map(<[RawMessage]>::len).sum()
    }

    /// [`frame_len`].
    pub(crate) fn encoded_len(&self) -> usize {
        match self {
            Self::Own(messages) => frame_len(messages),
            Self::Shared(shared) => shared.len,
            Self::Joined(_, len) => *len,
        }
    }

    /// [`only_relays`].
    pub(crate) fn only_relays(&self) -> bool {
        match self {
            Self::Own(messages) => only_relays(messages),
            Self::Shared(shared) => shared.relays,
            Self::Joined(parts, _) => parts.iter().all(|part| match part {
                Part::One(message) => relay_key(message).is_some(),
                Part::Shared(shared) => shared.relays,
            }),
        }
    }

    /// [`repeats_relay`]; a pass's frame may, and its client reads both in order.
    fn repeats_relay(&self) -> bool {
        match self {
            Self::Own(messages) => repeats_relay(messages),
            Self::Shared(shared) => shared.repeats,
            Self::Joined(..) => false,
        }
    }

    /// Its messages, copied where others share them.
    pub(crate) fn into_messages(self) -> Vec<RawMessage> {
        match self {
            Self::Own(messages) => messages,
            Self::Shared(shared) => shared.messages.clone(),
            Self::Joined(parts, _) => parts.into_iter().flat_map(Part::into_messages).collect(),
        }
    }
}

impl From<Vec<RawMessage>> for Frame {
    fn from(messages: Vec<RawMessage>) -> Self {
        Self::Own(messages)
    }
}

/// The sending side of a player's outbox (held by the host). It queues frames: the messages of
/// one go out in one wire frame.
#[derive(Clone)]
pub(crate) struct Outbox {
    tx: mpsc::Sender<Frame>,
    queued_bytes: Arc<AtomicUsize>,
    max_bytes: usize,
    behind: CancellationToken,
    /// Whether `behind` is cancelled, told without its lock: asked at every send.
    fell_behind: Arc<AtomicBool>,
    /// What the connection drains a second, its messages' bytes, while its socket holds it back;
    /// 0 while the socket takes all it is given ([`OutboxReader::wrote`]).
    drain: Arc<AtomicU64>,
}

/// The receiving side (held by the player's game connection).
pub(crate) struct OutboxReader {
    pub(super) rx: mpsc::Receiver<Frame>,
    pub(super) queued_bytes: Arc<AtomicUsize>,
    behind: CancellationToken,
    drain: Arc<AtomicU64>,
    meter: DrainMeter,
}

/// What [`OutboxReader::wrote`] measured in the window under way.
struct DrainMeter {
    since: Instant,
    bytes: u64,
    busy: Duration,
}

/// How often the drain is measured anew ([`OutboxReader::wrote`]).
const DRAIN_WINDOW: Duration = Duration::from_secs(1);

/// The share of a window the connection must spend in its writes for the socket to count as what
/// holds it back, as a divisor: a tenth. Below it the drain counts as unknown and binds
/// nothing.
const DRAIN_BUSY_DIVISOR: u32 = 10;

/// A new outbox of [`OUTBOX_MESSAGES`] messages and [`OUTBOX_BYTES`] bytes, for a player's world
/// connection.
pub(crate) fn outbox() -> (Outbox, OutboxReader) {
    outbox_with(OUTBOX_MESSAGES, OUTBOX_BYTES)
}

/// A new outbox of [`MAP_OUTBOX_FRAMES`] frames and [`MAP_OUTBOX_BYTES`] bytes, for a player's
/// map-data connection: what the world sends there after the entry's map data (block changes,
/// columns as the player moves).
pub(crate) fn map_outbox() -> (Outbox, OutboxReader) {
    outbox_with(MAP_OUTBOX_FRAMES, MAP_OUTBOX_BYTES)
}

fn outbox_with(frames: usize, max_bytes: usize) -> (Outbox, OutboxReader) {
    let (tx, rx) = mpsc::channel(frames);
    let queued_bytes = Arc::new(AtomicUsize::new(0));
    let behind = CancellationToken::new();
    let drain = Arc::new(AtomicU64::new(0));
    (
        Outbox {
            tx,
            queued_bytes: Arc::clone(&queued_bytes),
            max_bytes,
            behind: behind.clone(),
            fell_behind: Arc::default(),
            drain: Arc::clone(&drain),
        },
        OutboxReader {
            rx,
            queued_bytes,
            behind,
            drain,
            meter: DrainMeter {
                since: Instant::now(),
                bytes: 0,
                busy: Duration::ZERO,
            },
        },
    )
}

impl Outbox {
    /// Queues `message` without waiting, in a frame of its own.
    #[cfg(test)]
    pub(crate) fn push(&self, message: RawMessage, delivery: Delivery) -> Pushed {
        self.push_frame(Frame::Own(vec![message]), delivery)
    }

    /// Queues the messages of one frame without waiting; when they do not fit, drops a lossy frame
    /// and closes the connection on a reliable one (a [`Lane`] pushes only below half).
    pub(crate) fn push_frame(&self, frame: Frame, delivery: Delivery) -> Pushed {
        let len = frame.encoded_len();
        // Reserve the bytes first, and give them back when the frame does not go in.
        let before = self.queued_bytes.fetch_add(len, Ordering::AcqRel);
        let sent = if before.saturating_add(len) <= self.max_bytes {
            self.tx.try_send(frame)
        } else {
            Err(TrySendError::Full(frame))
        };
        match sent {
            Ok(()) => Pushed::Queued,
            Err(TrySendError::Full(_)) => {
                self.queued_bytes.fetch_sub(len, Ordering::AcqRel);
                match delivery {
                    Delivery::Lossy => Pushed::Dropped,
                    Delivery::Reliable => {
                        self.fall_behind();
                        Pushed::FellBehind
                    }
                }
            }
            Err(TrySendError::Closed(_)) => {
                self.queued_bytes.fetch_sub(len, Ordering::AcqRel);
                Pushed::Gone
            }
        }
    }

    /// Closes the connection of a client that stopped reading.
    fn fall_behind(&self) {
        self.fell_behind.store(true, Ordering::Release);
        self.behind.cancel();
    }

    /// Whether nothing sent here goes out any more.
    fn is_gone(&self) -> bool {
        self.tx.is_closed() || self.fell_behind.load(Ordering::Acquire)
    }

    /// Whether at least `frames` frames are free and fewer than `bytes` bytes are queued.
    pub(crate) fn below(&self, frames: usize, bytes: usize) -> bool {
        self.tx.capacity() >= frames && self.queued_bytes.load(Ordering::Acquire) < bytes
    }

    /// Whether what is queued drains within `latency` at the connection's measured rate: always
    /// when nothing is queued or no rate binds ([`OutboxReader::wrote`]).
    fn drains_within(&self, latency: Duration) -> bool {
        let queued = self.queued_bytes.load(Ordering::Acquire) as u64;
        let rate = self.drain.load(Ordering::Acquire);
        let allowed = u128::from(rate) * latency.as_millis() / 1000;
        queued == 0 || rate == 0 || u128::from(queued) <= allowed
    }
}

/// The host's end of a player's outbox, with the messages waiting for it.
pub(crate) struct Lane {
    outbox: Outbox,
    settings: LaneSettings,
    /// What waits, in order; `None` where a newer relay replaced the message ([`relay_key`]).
    waiting: VecDeque<Option<(RawMessage, Delivery)>>,
    /// The number of `waiting`'s front: each message that waits takes the next.
    front: usize,
    /// The bytes of what waits ...
    waiting_bytes: usize,
    /// ... and its messages, those replaced left out.
    waiting_messages: usize,
    /// The number of the newest relay of each key that waited, which may since have gone out.
    relays: HashMap<RelayKey, usize>,
    /// What it did since its counts were last taken.
    counts: OutboxCounts,
}

impl Lane {
    /// A lane that sends what it is given at once, held back only past half its outbox.
    pub(crate) fn new(outbox: Outbox) -> Self {
        Self::with(outbox, LaneSettings::default())
    }

    pub(crate) fn with(outbox: Outbox, settings: LaneSettings) -> Self {
        Self {
            outbox,
            settings,
            waiting: VecDeque::new(),
            front: 0,
            waiting_bytes: 0,
            waiting_messages: 0,
            relays: HashMap::new(),
            counts: OutboxCounts::default(),
        }
    }

    /// [`Lane::send`] of the messages of one frame, all delivered as `delivery`. With nothing waiting
    /// and room in the outbox, as for most relays, the frame goes as it is.
    pub(crate) fn send_frame(&mut self, frame: impl Into<Frame>, delivery: Delivery) -> Pushed {
        let frame = frame.into();
        if self.outbox.is_gone() {
            return Pushed::Gone;
        }
        let (messages, len) = (frame.count(), frame.encoded_len());
        let whole = (1..=FRAME_MESSAGES).contains(&messages) && len <= FRAME_BYTES;
        let direct = whole && !self.settings.per_think && self.waiting.is_empty();
        if !direct || !self.takes_more() || delivery == Delivery::Lossy && frame.repeats_relay() {
            let messages = frame.into_messages().into_iter();
            return self.send(messages.map(|m| (m, delivery)).collect());
        }
        self.counts.frames += 1;
        self.counts.bytes += len as u64;
        let pushed = self.outbox.push_frame(frame, delivery);
        self.counts.dropped += match pushed {
            Pushed::Dropped => messages as u64,
            _ => 0,
        };
        self.counts.closed += u64::from(pushed == Pushed::FellBehind);
        pushed
    }

    /// Sends the parts of a pass, joined in one frame where nothing waits before them and one holds
    /// them; else as [`Lane::send`] sends their messages.
    pub(crate) fn send_parts(&mut self, parts: Vec<(Part, Delivery)>) -> Pushed {
        let len: usize = parts.iter().map(|(part, _)| part.encoded_len()).sum();
        let count: usize = parts.iter().map(|(part, _)| part.messages().len()).sum();
        let waits = self.settings.per_think || !self.waiting.is_empty() || !self.takes_more();
        // Past here each goes as its own delivery says, in as many frames as it takes.
        if waits || len > FRAME_BYTES || count > FRAME_MESSAGES {
            let each = |(part, delivery): (Part, Delivery)| {
                let messages = part.into_messages().into_iter();
                messages.map(move |message| (message, delivery))
            };
            return self.send(parts.into_iter().flat_map(each).collect());
        }
        let delivery = parts.iter().map(|(_, delivery)| *delivery).max();
        let parts = parts.into_iter().map(|(part, _)| part).collect();
        self.send_frame(
            Frame::Joined(parts, len),
            delivery.unwrap_or(Delivery::Lossy),
        )
    }

    /// Whether the outbox holds at most half its frames and bytes and drains within
    /// [`LaneSettings::latency`].
    fn takes_more(&self) -> bool {
        let half = (self.outbox.tx.max_capacity() / 2, self.outbox.max_bytes / 2);
        let latency = self.settings.latency;
        self.outbox.below(half.0, half.1)
            && latency.is_none_or(|latency| self.outbox.drains_within(latency))
    }

    /// Queues `messages` after what waits and sends it ([`Lane::flush`]), or with
    /// [`LaneSettings::per_think`] leaves it for the tick's flush; a lossy relay replaces the one
    /// of the same key still waiting ([`relay_key`]).
    pub(crate) fn send(&mut self, messages: Vec<(RawMessage, Delivery)>) -> Pushed {
        if self.outbox.is_gone() {
            return Pushed::Gone;
        }
        self.counts.frames += 1;
        for (message, delivery) in messages {
            let number = self.front + self.waiting.len();
            let key = (delivery == Delivery::Lossy)
                .then(|| relay_key(&message))
                .flatten();
            let older = key.and_then(|key| self.relays.insert(key, number));
            // An older number below the front has gone out already.
            let replaced = older
                .and_then(|older| older.checked_sub(self.front))
                .and_then(|at| self.waiting.get_mut(at)?.take());
            if let Some((old, _)) = replaced {
                self.waiting_bytes -= old.encoded_len();
                self.waiting_messages -= 1;
                self.counts.replaced += 1;
            }
            let len = message.encoded_len();
            self.waiting_bytes += len;
            self.waiting_messages += 1;
            self.counts.bytes += len as u64;
            self.waiting.push_back(Some((message, delivery)));
        }
        if self.settings.per_think {
            let pushed = self.limit_waiting();
            self.counts.closed += u64::from(pushed == Pushed::FellBehind);
            return pushed;
        }
        let pushed = self.flush();
        // What waits now ends with these messages.
        self.counts.waited += u64::from(!self.waiting.is_empty());
        pushed
    }

    /// Sends what waits while the outbox takes more ([`Lane::takes_more`]), in order
    /// ([`Lane::take_frame`]).
    pub(crate) fn flush(&mut self) -> Pushed {
        let pushed = self.push_waiting();
        if self.settings.per_think {
            // What the outbox's limits held back past the tick.
            self.counts.waited += u64::from(!self.waiting.is_empty());
        }
        self.counts.closed += u64::from(pushed == Pushed::FellBehind);
        pushed
    }

    fn push_waiting(&mut self) -> Pushed {
        while !self.waiting.is_empty() && self.takes_more() {
            let (frame, delivery) = self.take_frame();
            if frame.is_empty() {
                continue;
            }
            let messages = frame.len() as u64;
            match self.outbox.push_frame(Frame::Own(frame), delivery) {
                Pushed::Queued => {}
                Pushed::Dropped => {
                    self.counts.dropped += messages;
                    return Pushed::Dropped;
                }
                other => return other,
            }
        }
        if self.waiting.is_empty() {
            self.relays.clear();
        }
        self.limit_waiting()
    }

    /// When what waits passes the outbox's byte limit, drops its lossy messages, and closes the
    /// connection if that is not enough ([`Lane::flush`]).
    fn limit_waiting(&mut self) -> Pushed {
        if self.waiting_bytes <= self.outbox.max_bytes {
            return Pushed::Queued;
        }
        // Every relay is lossy, so none is left to replace, and the numbers start again.
        self.waiting
            .retain(|entry| matches!(entry, Some((_, Delivery::Reliable))));
        self.relays.clear();
        let left = self.waiting.iter().flatten();
        self.waiting_bytes = left.map(|(message, _)| message.encoded_len()).sum();
        self.counts.dropped += (self.waiting_messages - self.waiting.len()) as u64;
        self.waiting_messages = self.waiting.len();
        if self.waiting_bytes <= self.outbox.max_bytes {
            return Pushed::Dropped;
        }
        self.waiting.clear();
        self.waiting_bytes = 0;
        self.waiting_messages = 0;
        self.outbox.fall_behind();
        Pushed::FellBehind
    }

    /// The next frame of what waits: its messages in order, at most [`FRAME_MESSAGES`] and
    /// [`FRAME_BYTES`] (a longer message goes alone), and the delivery of its most reliable one.
    /// Replaced messages are skipped.
    fn take_frame(&mut self) -> (Vec<RawMessage>, Delivery) {
        let (mut frame, mut bytes, mut delivery) = (Vec::new(), 0, Delivery::Lossy);
        while frame.len() < FRAME_MESSAGES {
            let Some(next) = self.waiting.front() else {
                break;
            };
            let len = next.as_ref().map_or(0, |(m, _)| m.encoded_len());
            if !frame.is_empty() && bytes + len > FRAME_BYTES {
                break;
            }
            self.front += 1;
            if let Some((message, how)) = self.waiting.pop_front().flatten() {
                bytes += len;
                delivery = delivery.max(how);
                frame.push(message);
            }
        }
        self.waiting_bytes -= bytes;
        self.waiting_messages -= frame.len();
        (frame, delivery)
    }

    /// [`Outbox::below`], with nothing waiting.
    pub(crate) fn below(&self, frames: usize, bytes: usize) -> bool {
        self.waiting.is_empty() && self.outbox.below(frames, bytes)
    }

    /// What it counted since the last call.
    pub(crate) fn take_counts(&mut self) -> OutboxCounts {
        std::mem::take(&mut self.counts)
    }

    /// What its outbox holds now, and what waits behind it.
    pub(crate) fn occupancy(&self) -> Occupancy {
        let tx = &self.outbox.tx;
        Occupancy {
            frames: (tx.max_capacity() - tx.capacity()) as u64,
            bytes: self.outbox.queued_bytes.load(Ordering::Acquire) as u64,
            waiting: self.waiting_messages as u64,
        }
    }
}

/// The entity a movement relay is of, and which relay it is ([`relay_key`]).
type RelayKey = (u64, Relay);

/// A movement relay whose newer copy makes an older one that waits needless.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Relay {
    /// `SetVelocity`.
    Velocity,
    /// `SetRotationLocal`.
    Turn,
    /// An entity update of a transform (0x2E) or of health (0x02) first, by that byte and the
    /// update's length, so that a transform that turned is never replaced by one that did not.
    Update(u8, usize),
}

/// The key of `message` when it is a movement relay ([`Relay`]): a newer lossy message of the same
/// key replaces it while it waits. Any other message (an interaction, a jump, an emote, the wings)
/// has none and is never replaced.
fn relay_key(message: &RawMessage) -> Option<RelayKey> {
    let bytes = |num| match message.field(num).map(|field| &field.value) {
        Some(RawValue::Bytes(bytes)) => Some(bytes.as_ref()),
        _ => None,
    };
    let relay = match message.type_id {
        NET_EVENT => match bytes(2)? {
            name if name == net_event::SET_VELOCITY.as_bytes() => Relay::Velocity,
            name if name == net_event::SET_ROTATION_LOCAL.as_bytes() => Relay::Turn,
            _ => return None,
        },
        ENTITY_UPDATE => match bytes(1)? {
            components @ [lead @ (0x2E | 0x02), ..] => Relay::Update(*lead, components.len()),
            _ => return None,
        },
        _ => return None,
    };
    match message.field(0).map(|field| &field.value) {
        Some(RawValue::Varint(entity)) => Some((*entity, relay)),
        _ => None,
    }
}

/// Whether `frame` holds movement relays alone ([`relay_key`]).
pub(crate) fn only_relays(frame: &[RawMessage]) -> bool {
    !frame.is_empty() && frame.iter().all(|message| relay_key(message).is_some())
}

/// Whether a message of `frame` is a relay that a later one of it replaces ([`relay_key`]).
fn repeats_relay(frame: &[RawMessage]) -> bool {
    (1..frame.len()).any(|at| {
        relay_key(&frame[at]).is_some_and(|key| {
            let mut before = frame[..at].iter();
            before.any(|message| relay_key(message) == Some(key))
        })
    })
}

/// `WORLD_NET_EVENT`: field 0 the entity, 2 the event's name.
const NET_EVENT: u32 = wire::WorldNetEvent::TYPE_ID;

/// `WORLD_ENTITY_UPDATE`: field 0 the entity, 1 its components.
const ENTITY_UPDATE: u32 = wire::WorldEntityUpdate::TYPE_ID;

/// The bytes a frame's messages take encoded.
pub(crate) fn frame_len(frame: &[RawMessage]) -> usize {
    frame.iter().map(RawMessage::encoded_len).sum()
}

impl OutboxReader {
    /// The next queued frame, its messages to share one wire frame; `None` once the host dropped
    /// its side.
    pub(crate) async fn recv(&mut self) -> Option<Vec<RawMessage>> {
        self.recv_frame().await.map(Frame::into_messages)
    }

    /// The next queued frame if one is there now ([`OutboxReader::recv`]).
    pub(crate) fn try_recv(&mut self) -> Option<Vec<RawMessage>> {
        self.try_recv_frame().map(Frame::into_messages)
    }

    /// [`OutboxReader::recv`], a shared frame left shared.
    pub(crate) async fn recv_frame(&mut self) -> Option<Frame> {
        let frame = self.rx.recv().await?;
        Some(self.taken(frame))
    }

    /// [`OutboxReader::try_recv`], a shared frame left shared.
    pub(crate) fn try_recv_frame(&mut self) -> Option<Frame> {
        let frame = self.rx.try_recv().ok()?;
        Some(self.taken(frame))
    }

    fn taken(&self, frame: Frame) -> Frame {
        self.queued_bytes
            .fetch_sub(frame.encoded_len(), Ordering::AcqRel);
        frame
    }

    /// How many frames are queued now.
    pub(crate) fn len(&self) -> usize {
        self.rx.len()
    }

    /// The connection wrote frames of `bytes` (their messages' bytes, as the outbox counts them)
    /// in `took`: what the host's lane measures [`LaneSettings::latency`] against.
    pub(crate) fn wrote(&mut self, bytes: usize, took: Duration) {
        let meter = &mut self.meter;
        meter.bytes = meter.bytes.saturating_add(bytes as u64);
        meter.busy += took;
        let window = meter.since.elapsed();
        if window < DRAIN_WINDOW {
            return;
        }
        let busy = meter.busy.as_micros().max(1);
        let rate = if meter.busy * DRAIN_BUSY_DIVISOR >= window {
            u64::try_from(u128::from(meter.bytes) * 1_000_000 / busy).unwrap_or(u64::MAX)
        } else {
            0
        };
        self.drain.store(rate, Ordering::Release);
        *meter = DrainMeter {
            since: Instant::now(),
            bytes: 0,
            busy: Duration::ZERO,
        };
    }

    /// Cancelled when the client stopped reading: the connection closes.
    pub(crate) fn fell_behind(&self) -> &CancellationToken {
        &self.behind
    }

    #[cfg(test)]
    pub(crate) fn queued_bytes(&self) -> usize {
        self.queued_bytes.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol;

    fn drain(reader: &mut OutboxReader) -> Vec<Vec<RawMessage>> {
        std::iter::from_fn(|| reader.try_recv()).collect()
    }

    fn step(x: f32) -> (RawMessage, Delivery) {
        let update = protocol::transform_update(42, [x; 3], None, None);
        (update, Delivery::Lossy)
    }

    /// `network.frame_per_think`: what a think gives a lane goes at the tick's flush, in one
    /// frame, a newer relay of an entity in place of the older one.
    #[test]
    fn think_lane_sends_one_frame() {
        let (outbox, mut reader) = outbox();
        let settings = LaneSettings {
            per_think: true,
            latency: None,
        };
        let mut lane = Lane::with(outbox, settings);
        let gone = protocol::player_removed(43);
        assert_eq!(lane.send(vec![step(1.0)]), Pushed::Queued);
        assert_eq!(
            lane.send(vec![(gone.clone(), Delivery::Reliable)]),
            Pushed::Queued
        );
        assert_eq!(lane.send(vec![step(2.0)]), Pushed::Queued);
        assert!(drain(&mut reader).is_empty(), "nothing before the flush");
        assert_eq!(lane.flush(), Pushed::Queued);
        assert_eq!(drain(&mut reader), [vec![gone, step(2.0).0]]);
        let counts = lane.take_counts();
        assert_eq!((counts.frames, counts.replaced, counts.waited), (3, 1, 0));
    }

    /// A frame with nothing before it goes whole; behind what waits, or repeating a relay, it goes
    /// as [`Lane::send`] sends its messages; the same for one made for many.
    #[test]
    fn frame_goes_whole_or_waits() {
        goes_whole_or_waits(Frame::Own);
        goes_whole_or_waits(|messages| Frame::Shared(SharedFrame::new(messages)));
    }

    fn goes_whole_or_waits(made: fn(Vec<RawMessage>) -> Frame) {
        let (outbox, mut reader) = outbox();
        let mut lane = Lane::new(outbox);
        let gone = protocol::player_removed(43);
        let frame = vec![gone.clone(), step(1.0).0];
        assert_eq!(
            lane.send_frame(made(frame.clone()), Delivery::Lossy),
            Pushed::Queued
        );
        assert_eq!(drain(&mut reader), [frame]);
        let twice = vec![step(1.0).0, step(2.0).0];
        assert_eq!(
            lane.send_frame(made(twice.clone()), Delivery::Lossy),
            Pushed::Queued
        );
        assert_eq!(drain(&mut reader), [vec![step(2.0).0]]);
        assert_eq!(
            lane.send_frame(made(Vec::new()), Delivery::Reliable),
            Pushed::Queued
        );
        assert!(drain(&mut reader).is_empty());
        for x in 0..OUTBOX_MESSAGES {
            lane.send_frame(made(vec![step(x as f32).0]), Delivery::Lossy);
        }
        assert_eq!(
            lane.occupancy().waiting,
            1,
            "the newest relay past half the outbox"
        );
        lane.send_frame(made(vec![gone.clone()]), Delivery::Reliable);
        drain(&mut reader);
        lane.flush();
        let last = step((OUTBOX_MESSAGES - 1) as f32).0;
        assert_eq!(drain(&mut reader), [vec![last, gone]]);
        let counts = lane.take_counts();
        assert_eq!((counts.dropped, counts.closed), (0, 0));
        assert_eq!(counts.frames as usize, OUTBOX_MESSAGES + 4);
    }

    /// `network.outbox_latency_ms`: past a quarter second of what the connection drains, relays
    /// wait in the lane, where a newer one replaces the older; nothing reliable is lost, and once
    /// the connection took what was queued, what waits goes.
    #[test]
    fn late_relays_are_replaced() {
        let (outbox, mut reader) = outbox();
        let settings = LaneSettings {
            per_think: false,
            latency: Some(Duration::from_millis(250)),
        };
        let mut lane = Lane::with(outbox, settings);
        // The socket held the connection to 4,000 bytes a second: a quarter second is 1,000.
        reader.meter.since = Instant::now() - DRAIN_WINDOW;
        reader.wrote(4000, DRAIN_WINDOW);
        let len = step(0.0).0.encoded_len();
        let gone = protocol::player_removed(43);
        for x in 0..100 {
            lane.send(vec![step(x as f32)]);
            if x == 50 {
                lane.send(vec![(gone.clone(), Delivery::Reliable)]);
            }
        }
        let held = lane.occupancy();
        assert!(held.bytes <= 1000 + len as u64, "{held:?}");
        assert_eq!(held.waiting, 2, "the reliable message and the newest relay");
        assert!(lane.take_counts().replaced > 0);
        let queued = drain(&mut reader);
        lane.flush();
        let after = drain(&mut reader).concat();
        assert_eq!(after, [gone, step(99.0).0]);
        assert!(queued.len() < 100);
        // A socket that takes everything binds nothing.
        reader.meter.since = Instant::now() - DRAIN_WINDOW;
        reader.wrote(4000, Duration::from_millis(1));
        for x in 0..100 {
            lane.send(vec![step(x as f32)]);
        }
        assert_eq!(
            (lane.occupancy().waiting, drain(&mut reader).len()),
            (0, 100)
        );
    }
}
