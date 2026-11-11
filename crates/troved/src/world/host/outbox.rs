//! The outboxes that carry the world host's frames to each player's game and map-data
//! connections.
//!
//! Events go back through each player's [`Outbox`], bounded in frames and bytes, which the host
//! fills through a [`Lane`] and never waits on. Past half the outbox's frames or bytes, messages
//! wait in the lane, and go out joined, in order, as soon as it is back under half; the host
//! flushes every lane at each tick. While they wait, a newer movement relay replaces the older one
//! of the same entity ([`relay_key`]): its velocity, its turn, its transform or a health step,
//! nothing else. So a client that keeps reading misses nothing. Only once what waits passes the
//! outbox's byte limit (the client stopped reading) are its lossy messages dropped, and if that is
//! not enough the connection closes; the client reconnects with a fresh view. One slow client
//! therefore never stalls the others. Each lane counts what it did, for `server.metrics`
//! ([`Lane::take_counts`]).

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TrySendError;
use tokio_util::sync::CancellationToken;
use trove_admin::results::{Occupancy, OutboxCounts};
use trove_codec::generated::exe_103_457 as wire;
use trove_codec::{Message, RawMessage, RawValue};

use crate::world::net_event;

/// Most frames one player's outbox holds.
pub(crate) const OUTBOX_MESSAGES: usize = 512;

/// Most bytes (encoded messages) one player's outbox holds: 1 MiB. A transform update is under 64
/// bytes, and a player's arrival and a class change with its ability bar are some kilobytes (the
/// official ones were 10 to 40 KB, s1-gameplay-messages section 4.3), so this holds a few dozen
/// of those besides the movement; ours, not a protocol value.
pub(crate) const OUTBOX_BYTES: usize = 1024 * 1024;

/// Most frames one player's map-data outbox holds ([`map_outbox`]); ours.
pub(crate) const MAP_OUTBOX_FRAMES: usize = 1024;

/// Most bytes one player's map-data outbox holds: a map column is 1.7 to 7.6 KB compressed
/// (OBSERVED), so this is a few hundred of them; ours.
pub(crate) const MAP_OUTBOX_BYTES: usize = 2 * 1024 * 1024;

/// Most bytes of the messages a [`Lane`] joins in one frame (ours). The official world frames
/// reached 1.37 MB before deflating (OBSERVED, the S1 golden).
pub(crate) const FRAME_BYTES: usize = crate::world::build::MAP_FRAME_BYTES;

/// Most messages a [`Lane`] joins in one frame: the official server sent up to 431 in a world
/// frame and 423 in a map-data frame (OBSERVED, the S1 and hub-world goldens); ours, under both.
pub(crate) const FRAME_MESSAGES: usize = 400;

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

/// The sending side of a player's outbox (held by the host). It queues frames: the messages of
/// one go out in one wire frame.
#[derive(Clone)]
pub(crate) struct Outbox {
    tx: mpsc::Sender<Vec<RawMessage>>,
    queued_bytes: Arc<AtomicUsize>,
    max_bytes: usize,
    behind: CancellationToken,
}

/// The receiving side (held by the player's game connection).
pub(crate) struct OutboxReader {
    pub(super) rx: mpsc::Receiver<Vec<RawMessage>>,
    pub(super) queued_bytes: Arc<AtomicUsize>,
    behind: CancellationToken,
}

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
    (
        Outbox {
            tx,
            queued_bytes: Arc::clone(&queued_bytes),
            max_bytes,
            behind: behind.clone(),
        },
        OutboxReader {
            rx,
            queued_bytes,
            behind,
        },
    )
}

impl Outbox {
    /// Queues `message` without waiting, in a frame of its own.
    #[cfg(test)]
    pub(crate) fn push(&self, message: RawMessage, delivery: Delivery) -> Pushed {
        self.push_frame(vec![message], delivery)
    }

    /// Queues the messages of one frame without waiting; when they do not fit, drops a lossy frame
    /// and closes the connection on a reliable one (a [`Lane`] pushes only below half).
    pub(crate) fn push_frame(&self, frame: Vec<RawMessage>, delivery: Delivery) -> Pushed {
        let len = frame_len(&frame);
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
                        self.behind.cancel();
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

    /// Whether at least `frames` frames are free and fewer than `bytes` bytes are queued.
    pub(crate) fn below(&self, frames: usize, bytes: usize) -> bool {
        self.tx.capacity() >= frames && self.queued_bytes.load(Ordering::Acquire) < bytes
    }
}

/// The host's end of a player's outbox, with the messages waiting for it (module docs).
pub(crate) struct Lane {
    outbox: Outbox,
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
    pub(crate) fn new(outbox: Outbox) -> Self {
        Self {
            outbox,
            waiting: VecDeque::new(),
            front: 0,
            waiting_bytes: 0,
            waiting_messages: 0,
            relays: HashMap::new(),
            counts: OutboxCounts::default(),
        }
    }

    /// Queues `messages` after what waits ([`Lane::flush`]); a lossy relay replaces the one of the
    /// same key still waiting ([`relay_key`]).
    pub(crate) fn send(&mut self, messages: Vec<(RawMessage, Delivery)>) -> Pushed {
        if self.outbox.tx.is_closed() || self.outbox.behind.is_cancelled() {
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
        let pushed = self.flush();
        // What waits now ends with these messages.
        self.counts.waited += u64::from(!self.waiting.is_empty());
        pushed
    }

    /// Sends what waits while the outbox holds at most half its frames and bytes, in order
    /// ([`Lane::take_frame`]). When what is left passes the outbox's byte limit, drops the lossy
    /// messages, and closes the connection if that is not enough: the client stopped reading.
    pub(crate) fn flush(&mut self) -> Pushed {
        let pushed = self.push_waiting();
        self.counts.closed += u64::from(pushed == Pushed::FellBehind);
        pushed
    }

    fn push_waiting(&mut self) -> Pushed {
        let half = (self.outbox.tx.max_capacity() / 2, self.outbox.max_bytes / 2);
        while !self.waiting.is_empty() && self.outbox.below(half.0, half.1) {
            let (frame, delivery) = self.take_frame();
            if frame.is_empty() {
                continue;
            }
            let messages = frame.len() as u64;
            match self.outbox.push_frame(frame, delivery) {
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
        self.outbox.behind.cancel();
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

/// `WORLD_NET_EVENT`: field 0 the entity, 2 the event's name.
const NET_EVENT: u32 = wire::WorldNetEvent::TYPE_ID;

/// `WORLD_ENTITY_UPDATE`: field 0 the entity, 1 its components.
const ENTITY_UPDATE: u32 = wire::WorldEntityUpdate::TYPE_ID;

/// The bytes a frame's messages take encoded.
pub(super) fn frame_len(frame: &[RawMessage]) -> usize {
    frame.iter().map(RawMessage::encoded_len).sum()
}

impl OutboxReader {
    /// The next queued frame, its messages to share one wire frame; `None` once the host dropped
    /// its side.
    pub(crate) async fn recv(&mut self) -> Option<Vec<RawMessage>> {
        let frame = self.rx.recv().await?;
        self.queued_bytes
            .fetch_sub(frame_len(&frame), Ordering::AcqRel);
        Some(frame)
    }

    /// Cancelled when the client stopped reading (module docs): the connection closes.
    pub(crate) fn fell_behind(&self) -> &CancellationToken {
        &self.behind
    }

    /// Bytes queued right now.
    #[cfg(test)]
    pub(crate) fn queued_bytes(&self) -> usize {
        self.queued_bytes.load(Ordering::Acquire)
    }
}
