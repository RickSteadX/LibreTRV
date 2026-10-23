//! The outboxes that carry the world host's frames to each player's game and map-data
//! connections.
//!
//! Events go back through each player's [`Outbox`], bounded at [`OUTBOX_MESSAGES`] messages and
//! [`OUTBOX_BYTES`] bytes. The host never waits on one: a movement relay that does not fit is
//! dropped and counted, and a message the client must not miss (a spawn, a class change) that does
//! not fit closes that client's world connection instead, since its view could no longer be kept
//! right; it reconnects with a fresh one. One slow client therefore never stalls the others.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TrySendError;
use tokio_util::sync::CancellationToken;
use trove_codec::RawMessage;

/// Most frames one player's outbox holds: messages, each in its own frame, except the few that
/// share one (a relayed jump's two events).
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

/// How a message is delivered to an outbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Delivery {
    /// Movement: dropped when the outbox is full.
    Lossy,
    /// Anything the client must not miss: a full outbox closes the client's world connection.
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

    /// Queues the messages of one frame without waiting (module docs for what a full outbox
    /// does).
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

    /// Cancelled when a message the client must not miss did not fit: the connection closes.
    pub(crate) fn fell_behind(&self) -> &CancellationToken {
        &self.behind
    }

    /// Bytes queued right now.
    #[cfg(test)]
    pub(crate) fn queued_bytes(&self) -> usize {
        self.queued_bytes.load(Ordering::Acquire)
    }
}
