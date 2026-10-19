//! Thin `tokio_util::codec` adapters over [`RecvDirection`] and [`SendDirection`].
//!
//! Use [`FrameCodec`] with `Framed`, or split it into a [`FrameDecoder`] for a `FramedRead`
//! and a [`FrameEncoder`] for a `FramedWrite`, so that one writer task owns the send state.

use std::fmt;

use bytes::{Bytes, BytesMut};
use tokio_util::codec::{Decoder, Encoder};

use crate::direction::{
    ConnectionCrypto, FrameConfig, RecvDirection, Role, Segment, SendDirection,
};
use crate::error::FrameError;
use crate::header::{Flag, HEADER_LEN};
use crate::keys::FramingKeys;
use crate::splitter::split_frame;

/// A frame to send through a [`FrameEncoder`].
///
/// `Debug` shows the flag and the payload length only.
#[derive(Clone, PartialEq, Eq)]
pub struct OutFrame {
    flag: Flag,
    body: OutBody,
}

#[derive(Clone, PartialEq, Eq)]
enum OutBody {
    Payload(Bytes),
    EmptyLead,
    Precompressed(Bytes),
}

impl OutFrame {
    /// A frame carrying `payload` (whole messages), compressed when `flag` is
    /// [`Flag::Deflated`]. See [`SendDirection::seal_into`].
    pub fn new(flag: Flag, payload: impl Into<Bytes>) -> Self {
        Self {
            flag,
            body: OutBody::Payload(payload.into()),
        }
    }

    /// A [`Flag::Plain`] frame carrying `payload`.
    pub fn plain(payload: impl Into<Bytes>) -> Self {
        Self::new(Flag::Plain, payload)
    }

    /// A [`Flag::Deflated`] frame carrying `payload`.
    pub fn deflated(payload: impl Into<Bytes>) -> Self {
        Self::new(Flag::Deflated, payload)
    }

    /// The 16-byte padding-only lead frame of P1's frame pairs. See
    /// [`SendDirection::seal_empty`]; with [`Flag::Deflated`] it does not touch the zlib
    /// stream, unlike `OutFrame::deflated(Bytes::new())`.
    #[must_use]
    pub fn empty_lead(flag: Flag) -> Self {
        Self {
            flag,
            body: OutBody::EmptyLead,
        }
    }

    /// A [`Flag::Deflated`] frame around `chunk`, a piece of the direction's zlib stream
    /// compressed elsewhere (a relayed [`Segment::compressed`]), sent without recompressing.
    /// See [`SendDirection::seal_precompressed`].
    pub fn precompressed(chunk: impl Into<Bytes>) -> Self {
        Self {
            flag: Flag::Deflated,
            body: OutBody::Precompressed(chunk.into()),
        }
    }

    /// The frame's flag.
    #[must_use]
    pub fn flag(&self) -> Flag {
        self.flag
    }

    /// The payload: empty for an empty lead, the compressed chunk for a precompressed frame.
    #[must_use]
    pub fn payload(&self) -> &[u8] {
        match &self.body {
            OutBody::Payload(payload) | OutBody::Precompressed(payload) => payload,
            OutBody::EmptyLead => &[],
        }
    }

    /// Whether this is an empty lead frame.
    #[must_use]
    pub fn is_empty_lead(&self) -> bool {
        matches!(self.body, OutBody::EmptyLead)
    }

    /// Whether this frame carries a chunk compressed elsewhere.
    #[must_use]
    pub fn is_precompressed(&self) -> bool {
        matches!(self.body, OutBody::Precompressed(_))
    }
}

impl fmt::Debug for OutFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut s = f.debug_struct("OutFrame");
        s.field("flag", &self.flag);
        match &self.body {
            OutBody::Payload(payload) => s.field("payload_len", &payload.len()),
            OutBody::EmptyLead => s.field("empty_lead", &true),
            OutBody::Precompressed(chunk) => s.field("precompressed_len", &chunk.len()),
        };
        s.finish()
    }
}

/// Decodes one direction of a byte stream into [`Segment`]s.
pub struct FrameDecoder {
    recv: RecvDirection,
    stream_offset: u64,
}

impl FrameDecoder {
    /// Wraps the receiving half of a connection.
    #[must_use]
    pub fn new(recv: RecvDirection) -> Self {
        Self {
            recv,
            stream_offset: 0,
        }
    }

    /// The receiving half.
    #[must_use]
    pub fn recv(&self) -> &RecvDirection {
        &self.recv
    }

    /// Stream offset of the next frame's header.
    #[must_use]
    pub fn stream_offset(&self) -> u64 {
        self.stream_offset
    }

    /// Unwraps the receiving half.
    #[must_use]
    pub fn into_inner(self) -> RecvDirection {
        self.recv
    }
}

impl Decoder for FrameDecoder {
    type Item = Segment;
    type Error = FrameError;

    fn decode(&mut self, src: &mut BytesMut) -> Result<Option<Segment>, FrameError> {
        let Some((header, body)) = split_frame(src, self.recv.max_body_len())? else {
            return Ok(None);
        };
        let stream_offset = self.stream_offset;
        self.stream_offset += (HEADER_LEN + body.len()) as u64;
        self.recv.open_parts(header, body, stream_offset).map(Some)
    }

    fn decode_eof(&mut self, src: &mut BytesMut) -> Result<Option<Segment>, FrameError> {
        match self.decode(src)? {
            Some(segment) => Ok(Some(segment)),
            None if src.is_empty() => Ok(None),
            None => Err(FrameError::Truncated {
                buffered: src.len(),
            }),
        }
    }
}

impl fmt::Debug for FrameDecoder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FrameDecoder")
            .field("recv", &self.recv)
            .field("stream_offset", &self.stream_offset)
            .finish()
    }
}

/// Encodes [`OutFrame`]s for one direction.
pub struct FrameEncoder {
    send: SendDirection,
}

impl FrameEncoder {
    /// Wraps the sending half of a connection.
    #[must_use]
    pub fn new(send: SendDirection) -> Self {
        Self { send }
    }

    /// The sending half.
    #[must_use]
    pub fn send(&self) -> &SendDirection {
        &self.send
    }

    /// Unwraps the sending half.
    #[must_use]
    pub fn into_inner(self) -> SendDirection {
        self.send
    }
}

impl Encoder<OutFrame> for FrameEncoder {
    type Error = FrameError;

    fn encode(&mut self, frame: OutFrame, dst: &mut BytesMut) -> Result<(), FrameError> {
        match frame.body {
            OutBody::Payload(payload) => self.send.seal_into(frame.flag, &payload, dst),
            OutBody::EmptyLead => {
                self.send.seal_empty_into(frame.flag, dst);
                Ok(())
            }
            OutBody::Precompressed(chunk) => self.send.seal_precompressed_into(&chunk, dst),
        }
    }
}

impl fmt::Debug for FrameEncoder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FrameEncoder")
            .field("send", &self.send)
            .finish()
    }
}

/// Both directions of one side of a connection, as a single codec for `Framed`.
#[derive(Debug)]
pub struct FrameCodec {
    decoder: FrameDecoder,
    encoder: FrameEncoder,
}

impl FrameCodec {
    /// Fresh state for `role`'s end of a new connection, with the default (strict) settings.
    #[must_use]
    pub fn new(keys: &FramingKeys, role: Role) -> Self {
        Self::with_config(keys, role, &FrameConfig::default())
    }

    /// Fresh state for `role`'s end of a new connection.
    #[must_use]
    pub fn with_config(keys: &FramingKeys, role: Role, config: &FrameConfig) -> Self {
        let (send, recv) = ConnectionCrypto::with_config(keys, role, config).into_split();
        Self::from_directions(send, recv)
    }

    /// A codec over existing halves.
    #[must_use]
    pub fn from_directions(send: SendDirection, recv: RecvDirection) -> Self {
        Self {
            decoder: FrameDecoder::new(recv),
            encoder: FrameEncoder::new(send),
        }
    }

    /// The decoder and the encoder, for a `FramedRead` and a `FramedWrite` on the two halves
    /// of a socket.
    #[must_use]
    pub fn into_split(self) -> (FrameDecoder, FrameEncoder) {
        (self.decoder, self.encoder)
    }
}

impl Decoder for FrameCodec {
    type Item = Segment;
    type Error = FrameError;

    fn decode(&mut self, src: &mut BytesMut) -> Result<Option<Segment>, FrameError> {
        self.decoder.decode(src)
    }

    fn decode_eof(&mut self, src: &mut BytesMut) -> Result<Option<Segment>, FrameError> {
        self.decoder.decode_eof(src)
    }
}

impl Encoder<OutFrame> for FrameCodec {
    type Error = FrameError;

    fn encode(&mut self, frame: OutFrame, dst: &mut BytesMut) -> Result<(), FrameError> {
        self.encoder.encode(frame, dst)
    }
}
