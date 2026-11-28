//! Per-direction state of a connection: one CFB register and one zlib stream each way
//! (p1-frame-layer.md sections 3, 4 and 8).

use std::fmt;

use bytes::{Bytes, BytesMut};
use zeroize::Zeroize;

use crate::cfb::{CfbDecryptor, CfbEncryptor};
use crate::error::FrameError;
use crate::header::{BLOCK, Flag, FrameHeader, HEADER_LEN, RawHeader};
use crate::keys::{FramingKeys, KEY_LEN};
use crate::padding::{PaddingError, padded_len, padding_for, unpadded_len};
use crate::splitter::{RawFrame, clamp_max_body_len};
use crate::zlib::{
    ChunkEnd, Deflater, InflateErrorKind, InflateFail, Inflater, deflate_chunk_bound,
};

/// Default bound on what one received frame may inflate to: 64 MiB.
pub const DEFAULT_MAX_INFLATED_LEN: usize = 64 * 1024 * 1024;

/// Default zlib level for sent [`Flag::Deflated`] frames. The official server's level is
/// unknown; P1 writes the header of level 1.
pub const DEFAULT_DEFLATE_LEVEL: u32 = 6;

/// How often lenient mode starts a new zlib stream within one frame after the old one finished:
/// senders never finish theirs (INFERRED), and a frame of tiny finished streams must not buy
/// unbounded work. Past the cap the rest of the chunk is an [`Anomaly::InflateFailed`].
const MAX_RESTARTS_PER_FRAME: usize = 8;

/// Which end of a TCP connection this process plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    /// The game client, or a test client: sends client-to-server frames.
    Client,
    /// A server: sends server-to-client frames.
    Server,
}

impl Role {
    /// The direction this role sends in.
    #[must_use]
    pub const fn send_direction(self) -> Direction {
        match self {
            Self::Client => Direction::ClientToServer,
            Self::Server => Direction::ServerToClient,
        }
    }

    /// The direction this role receives.
    #[must_use]
    pub const fn recv_direction(self) -> Direction {
        match self {
            Self::Client => Direction::ServerToClient,
            Self::Server => Direction::ClientToServer,
        }
    }
}

/// One direction of a TCP connection. Both directions start from the same key and IV, but
/// their CFB registers and zlib streams are independent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    /// Frames sent by the client.
    ClientToServer,
    /// Frames sent by the server.
    ServerToClient,
}

impl fmt::Display for Direction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ClientToServer => "client-to-server",
            Self::ServerToClient => "server-to-client",
        })
    }
}

/// How a [`RecvDirection`] treats frames that break the format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Strictness {
    /// For servers and clients: an unknown flag, a misaligned body, bad padding, or a chunk
    /// that does not inflate (or inflates past the limit) is an error. The direction then
    /// refuses further frames and the connection should be closed.
    #[default]
    Strict,
    /// For capture tooling: the same problems are recorded as [`Anomaly`] values and decoding
    /// continues with whatever can be recovered.
    Lenient,
}

/// Settings for both directions of a connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameConfig {
    /// How received frames that break the format are handled.
    pub strictness: Strictness,
    /// Largest body length received or sent, inclusive; clamped to
    /// `16..=`[`MAX_BODY_LEN`](crate::MAX_BODY_LEN).
    pub max_body_len: u32,
    /// Most bytes one received [`Flag::Deflated`] frame may inflate to.
    pub max_inflated_len: usize,
    /// zlib level for sent [`Flag::Deflated`] frames, 0 to 9 (higher values act as 9).
    pub deflate_level: u32,
}

impl Default for FrameConfig {
    fn default() -> Self {
        Self {
            strictness: Strictness::Strict,
            max_body_len: crate::MAX_BODY_LEN,
            max_inflated_len: DEFAULT_MAX_INFLATED_LEN,
            deflate_level: DEFAULT_DEFLATE_LEVEL,
        }
    }
}

impl FrameConfig {
    /// The default settings with [`Strictness::Lenient`], for capture tooling.
    #[must_use]
    pub fn lenient() -> Self {
        Self {
            strictness: Strictness::Lenient,
            ..Self::default()
        }
    }
}

/// A deviation from the expected frame format.
///
/// [`Anomaly::EmptyBody`] and [`Anomaly::ZlibStreamEnded`] are reported in both modes; the
/// others only by a [`Strictness::Lenient`] direction, where strict mode returns an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Anomaly {
    /// The body length is 0. P1 decodes this to an empty payload; the register is untouched.
    EmptyBody,
    /// The flag byte is neither 0 nor 1; the body was decoded as [`Flag::Plain`], as P1 did.
    UnknownFlag {
        /// The flag byte as received.
        value: u8,
    },
    /// The body length is not a multiple of 16. It was decrypted anyway, continuing the
    /// direction's CFB stream with OpenSSL streaming semantics.
    Misaligned {
        /// The body length.
        body_len: u32,
    },
    /// The decrypted body does not end in valid padding; the whole body was kept.
    BadPadding {
        /// Which padding rule was broken.
        reason: PaddingError,
    },
    /// The compressed chunk did not inflate; the payload holds what came out before the error.
    InflateFailed {
        /// What went wrong.
        kind: InflateErrorKind,
        /// Chunk bytes consumed before the failure.
        consumed: usize,
        /// Length of the chunk.
        input_len: usize,
    },
    /// The chunk inflates past the configured limit; the payload is cut at the limit.
    InflateLimit {
        /// The limit in force.
        limit: usize,
    },
    /// The chunk finished the zlib stream (a final block). Senders are expected never to do
    /// this (INFERRED); later compressed data is an error in strict mode.
    ZlibStreamEnded,
    /// Compressed bytes followed the end of the zlib stream. Lenient mode decodes them as a new
    /// stream that starts with its own header, as P1 expected, up to 8 times per frame; past
    /// that the rest of the chunk is an [`Anomaly::InflateFailed`].
    DataAfterStreamEnd {
        /// Bytes of this chunk after the end of the old stream.
        bytes: usize,
    },
}

impl fmt::Display for Anomaly {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyBody => f.write_str("empty frame body"),
            Self::UnknownFlag { value } => write!(f, "unknown flag {value:#04x}, read as plain"),
            Self::Misaligned { body_len } => {
                write!(f, "body length {body_len} is not a multiple of 16")
            }
            Self::BadPadding { reason } => write!(f, "invalid padding ({reason}), body kept"),
            Self::InflateFailed {
                kind,
                consumed,
                input_len,
            } => write!(
                f,
                "inflate failed after {consumed} of {input_len} chunk bytes: {kind}"
            ),
            Self::InflateLimit { limit } => {
                write!(f, "inflated output cut at the {limit}-byte limit")
            }
            Self::ZlibStreamEnded => f.write_str("the zlib stream reached a final block"),
            Self::DataAfterStreamEnd { bytes } => {
                write!(
                    f,
                    "{bytes} compressed bytes after the end of the zlib stream"
                )
            }
        }
    }
}

/// What one received frame contributes to the message stream.
///
/// `Debug` shows lengths only: payloads carry tickets and account data.
#[derive(Clone, PartialEq, Eq)]
pub struct Segment {
    /// The frame's flag. A lenient direction reports an unknown flag as [`Flag::Plain`] and
    /// adds [`Anomaly::UnknownFlag`].
    pub flag: Flag,
    /// Whole messages: the unpadded body of a plain frame, the inflated chunk of a deflated
    /// one. Empty for an empty lead frame or an empty body.
    pub payload: Bytes,
    /// For a [`Flag::Deflated`] frame, the bytes fed to the direction's zlib stream: the
    /// unpadded compressed chunk (the whole body if a lenient direction found bad padding).
    /// Empty for plain frames and empty leads. Capture tooling reads the stream header and the
    /// flush markers here; a relay re-seals it unchanged with
    /// [`SendDirection::seal_precompressed`].
    pub compressed: Bytes,
    /// The body length from the header (the padded ciphertext length).
    pub body_len: u32,
    /// Deviations seen in this frame; empty for a well-formed frame.
    pub anomalies: Vec<Anomaly>,
}

impl fmt::Debug for Segment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Segment")
            .field("flag", &self.flag)
            .field("payload_len", &self.payload.len())
            .field("compressed_len", &self.compressed.len())
            .field("body_len", &self.body_len)
            .field("anomalies", &self.anomalies)
            .finish()
    }
}

/// The receiving half of one direction: decrypts, unpads and inflates frames in wire order.
///
/// The CFB register starts at the fixed IV and carries across frames; the zlib stream starts
/// at the first non-empty [`Flag::Deflated`] frame. A frame skipped or opened out of order
/// garbles everything after it.
pub struct RecvDirection {
    direction: Direction,
    strictness: Strictness,
    max_body_len: u32,
    max_inflated_len: usize,
    cipher: CfbDecryptor,
    inflater: Inflater,
    frames: u64,
    poisoned: bool,
}

impl RecvDirection {
    /// A direction at the start of a connection: the register holds the fixed IV.
    #[must_use]
    pub fn new(keys: &FramingKeys, direction: Direction, config: &FrameConfig) -> Self {
        Self::with_register(keys, direction, keys.iv(), config)
    }

    /// A direction that joins a stream at a frame boundary, for capture tooling.
    ///
    /// `register` is the last 16 ciphertext bytes of the previous frame of the same direction,
    /// which are on the wire (p1-frame-layer.md section 7, "resync"). The zlib stream cannot
    /// be joined this way: deflated frames only decode with the direction's compressed data
    /// from the start of the connection.
    #[must_use]
    pub fn resync(
        keys: &FramingKeys,
        direction: Direction,
        register: [u8; KEY_LEN],
        config: &FrameConfig,
    ) -> Self {
        Self::with_register(keys, direction, &register, config)
    }

    fn with_register(
        keys: &FramingKeys,
        direction: Direction,
        register: &[u8; KEY_LEN],
        config: &FrameConfig,
    ) -> Self {
        Self {
            direction,
            strictness: config.strictness,
            max_body_len: clamp_max_body_len(config.max_body_len),
            max_inflated_len: config.max_inflated_len,
            cipher: CfbDecryptor::new(keys.key(), register),
            inflater: Inflater::default(),
            frames: 0,
            poisoned: false,
        }
    }

    /// The direction this half receives.
    #[must_use]
    pub fn direction(&self) -> Direction {
        self.direction
    }

    /// How format violations are handled.
    #[must_use]
    pub fn strictness(&self) -> Strictness {
        self.strictness
    }

    /// The body limit to split the byte stream with (see [`FrameSplitter::with_max_body_len`](crate::FrameSplitter::with_max_body_len)).
    #[must_use]
    pub fn max_body_len(&self) -> u32 {
        self.max_body_len
    }

    /// Whether an earlier error made this direction refuse further frames.
    #[must_use]
    pub fn is_poisoned(&self) -> bool {
        self.poisoned
    }

    /// Sets the most bytes one received [`Flag::Deflated`] frame may inflate to, from the next
    /// frame on: a connection keeps it low until its peer has logged in.
    pub fn set_max_inflated_len(&mut self, max_inflated_len: usize) {
        self.max_inflated_len = max_inflated_len;
    }

    /// Opens the next frame of this direction: decrypts the body (continuing the register),
    /// removes the padding, and inflates a [`Flag::Deflated`] chunk into the direction's zlib
    /// stream.
    ///
    /// A zero-length body yields an empty payload with [`Anomaly::EmptyBody`] and leaves the
    /// register alone. A body that is only padding yields an empty payload and, for
    /// [`Flag::Deflated`], does not touch the zlib stream (the "empty lead" of P1's frame
    /// pairs, p1-frame-layer.md section 2).
    ///
    /// # Errors
    ///
    /// In strict mode: [`FrameError::BadFlag`], [`FrameError::Misaligned`],
    /// [`FrameError::Padding`], [`FrameError::Inflate`] or [`FrameError::InflateLimit`], after
    /// which every call returns [`FrameError::Poisoned`]. In both modes:
    /// [`FrameError::LengthMismatch`] for a frame whose body length disagrees with its header.
    pub fn open(&mut self, frame: RawFrame) -> Result<Segment, FrameError> {
        let RawFrame {
            header,
            body,
            stream_offset,
        } = frame;
        let body = body
            .try_into_mut()
            .unwrap_or_else(|shared| BytesMut::from(&shared[..]));
        self.open_parts(header, body, stream_offset)
    }

    /// [`open`](Self::open) on a body already split off the receive buffer; decrypts in place.
    pub(crate) fn open_parts(
        &mut self,
        header: RawHeader,
        body: BytesMut,
        stream_offset: u64,
    ) -> Result<Segment, FrameError> {
        if self.poisoned {
            return Err(FrameError::Poisoned);
        }
        let index = self.frames;
        self.frames += 1;
        let mut anomalies = Vec::new();
        match self.open_inner(header, body, &mut anomalies) {
            Ok((flag, payload, compressed)) => {
                for anomaly in &anomalies {
                    self.log_anomaly(anomaly, index, stream_offset, header.body_len);
                }
                tracing::trace!(
                    direction = %self.direction,
                    frame = index,
                    stream_offset,
                    body_len = header.body_len,
                    ?flag,
                    payload_len = payload.len(),
                    "opened frame"
                );
                Ok(Segment {
                    flag,
                    payload,
                    compressed,
                    body_len: header.body_len,
                    anomalies,
                })
            }
            Err(error) => {
                if self.strictness == Strictness::Strict {
                    self.poisoned = true;
                }
                tracing::debug!(
                    direction = %self.direction,
                    frame = index,
                    stream_offset,
                    body_len = header.body_len,
                    %error,
                    "frame rejected"
                );
                Err(error)
            }
        }
    }

    /// Returns the flag, the payload and the compressed chunk (see [`Segment`]).
    fn open_inner(
        &mut self,
        header: RawHeader,
        mut body: BytesMut,
        anomalies: &mut Vec<Anomaly>,
    ) -> Result<(Flag, Bytes, Bytes), FrameError> {
        let body_len = header.body_len;
        if body.len() as u64 != u64::from(body_len) {
            return Err(FrameError::LengthMismatch {
                header: body_len,
                actual: body.len(),
            });
        }
        let flag = match Flag::try_from(header.flag) {
            Ok(flag) => flag,
            Err(error) => {
                self.fail_or_record(
                    error,
                    Anomaly::UnknownFlag { value: header.flag },
                    anomalies,
                )?;
                Flag::Plain
            }
        };
        if body.is_empty() {
            anomalies.push(Anomaly::EmptyBody);
            return Ok((flag, Bytes::new(), Bytes::new()));
        }
        if !body.len().is_multiple_of(BLOCK) {
            self.fail_or_record(
                FrameError::Misaligned { body_len },
                Anomaly::Misaligned { body_len },
                anomalies,
            )?;
        }
        self.cipher.decrypt(&mut body);
        let kept = match unpadded_len(&body) {
            Ok(kept) => kept,
            Err(reason) => {
                self.fail_or_record(
                    FrameError::Padding { body_len, reason },
                    Anomaly::BadPadding { reason },
                    anomalies,
                )?;
                body.len()
            }
        };
        body.truncate(kept);
        Ok(match flag {
            Flag::Plain => (flag, body.freeze(), Bytes::new()),
            // Padding only: nothing is fed to the zlib stream.
            Flag::Deflated if body.is_empty() => (flag, Bytes::new(), Bytes::new()),
            Flag::Deflated => {
                let mut inflated = match self.inflate(&body, anomalies) {
                    Ok(inflated) => inflated,
                    Err(error) => {
                        // A refused frame may hold a login's ticket: what was decrypted goes.
                        body.zeroize();
                        return Err(error);
                    }
                };
                let chunk = body.freeze();
                // The buffer grows ahead of the output, and `Bytes` would keep all of it alive
                // for as long as the payload lives.
                inflated.shrink_to_fit();
                (flag, Bytes::from(inflated), chunk)
            }
        })
    }

    /// Strict mode returns `error`; lenient mode records `anomaly` and carries on.
    fn fail_or_record(
        &self,
        error: FrameError,
        anomaly: Anomaly,
        anomalies: &mut Vec<Anomaly>,
    ) -> Result<(), FrameError> {
        match self.strictness {
            Strictness::Strict => Err(error),
            Strictness::Lenient => {
                anomalies.push(anomaly);
                Ok(())
            }
        }
    }

    /// Feeds one unpadded chunk to the direction's zlib stream.
    fn inflate(
        &mut self,
        chunk: &[u8],
        anomalies: &mut Vec<Anomaly>,
    ) -> Result<Vec<u8>, FrameError> {
        let limit = self.max_inflated_len;
        let lenient = self.strictness == Strictness::Lenient;
        let mut out = Vec::new();
        // Start of the part of `chunk` not yet handed to an inflater. Lenient mode restarts the
        // stream after a final block, so a chunk may be fed in more than one piece.
        let mut offset = 0;
        let mut restarts = 0;
        loop {
            let rest = &chunk[offset..];
            let may_restart = lenient && restarts < MAX_RESTARTS_PER_FRAME;
            let failure = match self.inflater.inflate(rest, &mut out, limit) {
                Ok(ChunkEnd::Open) => return Ok(out),
                Ok(ChunkEnd::StreamEnded { consumed }) => {
                    anomalies.push(Anomaly::ZlibStreamEnded);
                    offset += consumed;
                    if offset == chunk.len() {
                        return Ok(out);
                    }
                    // `consumed > 0` guarantees progress before starting over.
                    if may_restart && consumed > 0 {
                        restarts += 1;
                        anomalies.push(Anomaly::DataAfterStreamEnd {
                            bytes: chunk.len() - offset,
                        });
                        self.inflater.restart();
                        continue;
                    }
                    // The unusable bytes start at `offset`, already advanced.
                    InflateFail::Error {
                        kind: InflateErrorKind::AfterStreamEnd,
                        consumed: 0,
                    }
                }
                Err(InflateFail::Error {
                    kind: InflateErrorKind::AfterStreamEnd,
                    consumed: 0,
                }) if may_restart => {
                    // An earlier frame finished the stream: expect a new header, like P1.
                    restarts += 1;
                    anomalies.push(Anomaly::DataAfterStreamEnd { bytes: rest.len() });
                    self.inflater.restart();
                    continue;
                }
                Err(failure) => failure,
            };
            return match failure {
                InflateFail::Error { kind, consumed } => {
                    let consumed = offset + consumed;
                    if lenient {
                        anomalies.push(Anomaly::InflateFailed {
                            kind,
                            consumed,
                            input_len: chunk.len(),
                        });
                        Ok(out)
                    } else {
                        out.zeroize();
                        Err(FrameError::Inflate {
                            kind,
                            consumed,
                            input_len: chunk.len(),
                        })
                    }
                }
                InflateFail::Limit => {
                    if lenient {
                        out.truncate(limit);
                        anomalies.push(Anomaly::InflateLimit { limit });
                        Ok(out)
                    } else {
                        out.zeroize();
                        Err(FrameError::InflateLimit { limit })
                    }
                }
            };
        }
    }

    fn log_anomaly(&self, anomaly: &Anomaly, frame: u64, stream_offset: u64, body_len: u32) {
        // Unexpected on a live connection; routine input for capture tooling, which reads
        // `Segment::anomalies` itself.
        match self.strictness {
            Strictness::Strict => tracing::warn!(
                direction = %self.direction,
                frame,
                stream_offset,
                body_len,
                %anomaly,
                "frame anomaly"
            ),
            Strictness::Lenient => tracing::debug!(
                direction = %self.direction,
                frame,
                stream_offset,
                body_len,
                %anomaly,
                "frame anomaly"
            ),
        }
    }
}

impl fmt::Debug for RecvDirection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecvDirection")
            .field("direction", &self.direction)
            .field("strictness", &self.strictness)
            .field("frames", &self.frames)
            .field("poisoned", &self.poisoned)
            .finish_non_exhaustive()
    }
}

/// The sending half of one direction: compresses, pads and encrypts frames in wire order.
///
/// Own it from a single writer task per connection (p1-frame-layer.md section 7): the CFB
/// register and the zlib stream must see frames in exactly the order they go on the wire.
pub struct SendDirection {
    direction: Direction,
    max_body_len: u32,
    cipher: CfbEncryptor,
    deflater: Deflater,
    /// Whether [`seal_precompressed`](Self::seal_precompressed) has put chunks into this
    /// direction's zlib stream; the own deflater must then stay unused.
    precompressed: bool,
    frames: u64,
}

impl SendDirection {
    /// A direction at the start of a connection: the register holds the fixed IV.
    #[must_use]
    pub fn new(keys: &FramingKeys, direction: Direction, config: &FrameConfig) -> Self {
        Self {
            direction,
            max_body_len: clamp_max_body_len(config.max_body_len),
            cipher: CfbEncryptor::new(keys.key(), keys.iv()),
            deflater: Deflater::new(config.deflate_level),
            precompressed: false,
            frames: 0,
        }
    }

    /// The direction this half sends in.
    #[must_use]
    pub fn direction(&self) -> Direction {
        self.direction
    }

    /// The largest body this half will produce.
    #[must_use]
    pub fn max_body_len(&self) -> u32 {
        self.max_body_len
    }

    /// Builds the next frame carrying `payload` (whole messages; never split a message across
    /// frames) and returns its wire bytes.
    ///
    /// # Errors
    ///
    /// See [`seal_into`](Self::seal_into).
    pub fn seal(&mut self, flag: Flag, payload: &[u8]) -> Result<Bytes, FrameError> {
        let mut dst = BytesMut::new();
        self.seal_into(flag, payload, &mut dst)?;
        Ok(dst.freeze())
    }

    /// Builds the next frame carrying `payload` and appends its wire bytes to `dst`.
    ///
    /// [`Flag::Plain`] pads and encrypts the payload. [`Flag::Deflated`] first compresses it
    /// as the next sync-flushed chunk of this direction's zlib stream (the first chunk carries
    /// the zlib header). An empty payload is legal with either flag; with
    /// [`Flag::Deflated`] it still adds a flush marker to the stream, unlike
    /// [`seal_empty`](Self::seal_empty).
    ///
    /// # Errors
    ///
    /// [`FrameError::PayloadTooLarge`] when the body could exceed the limit; for
    /// [`Flag::Deflated`] this is decided from a worst-case bound before compressing, so the
    /// zlib stream stays usable. [`FrameError::Deflate`] if the compressor fails, and
    /// [`FrameError::Poisoned`] for any later [`Flag::Deflated`] frame after that.
    /// [`FrameError::MixedZlibSources`] for [`Flag::Deflated`] once
    /// [`seal_precompressed`](Self::seal_precompressed) has sent a chunk. Nothing is written to
    /// `dst` on error, and the CFB register only advances on success.
    pub fn seal_into(
        &mut self,
        flag: Flag,
        payload: &[u8],
        dst: &mut BytesMut,
    ) -> Result<(), FrameError> {
        let (payload_len, max) = (payload.len(), self.max_body_len);
        let too_large = move || FrameError::PayloadTooLarge { payload_len, max };
        match flag {
            Flag::Plain => {
                let body_len = self.body_len_for(payload.len()).ok_or_else(too_large)?;
                self.write_frame(flag, payload, body_len, dst);
            }
            Flag::Deflated => {
                if self.precompressed {
                    return Err(FrameError::MixedZlibSources);
                }
                // Refuse before compressing: a chunk that is compressed but never sent would
                // leave the peer's zlib history behind ours.
                let bound = deflate_chunk_bound(payload.len());
                if self.body_len_for(bound).is_none() {
                    return Err(too_large());
                }
                let mut chunk = Vec::with_capacity(bound);
                self.deflater.chunk(payload, &mut chunk)?;
                let Some(body_len) = self.body_len_for(chunk.len()) else {
                    // Only if the bound were wrong; the chunk is already in our history.
                    self.deflater.mark_broken();
                    return Err(too_large());
                };
                self.write_frame(flag, &chunk, body_len, dst);
            }
        }
        Ok(())
    }

    /// Builds a 16-byte frame holding only padding (15 zero bytes and `0x10` before
    /// encryption) and returns its wire bytes.
    ///
    /// The lead frame of P1's frame pairs (p1-frame-layer.md section 2): it advances the CFB
    /// register by one block and never touches the zlib stream.
    pub fn seal_empty(&mut self, flag: Flag) -> Bytes {
        let mut dst = BytesMut::with_capacity(HEADER_LEN + BLOCK);
        self.seal_empty_into(flag, &mut dst);
        dst.freeze()
    }

    /// [`seal_empty`](Self::seal_empty), appending to `dst`.
    pub fn seal_empty_into(&mut self, flag: Flag, dst: &mut BytesMut) {
        self.write_frame(flag, &[], BLOCK as u32, dst);
    }

    /// Builds the next [`Flag::Deflated`] frame around `chunk`, a piece of this direction's
    /// zlib stream compressed elsewhere, and returns its wire bytes.
    ///
    /// For relays and replays: a received frame's compressed bytes ([`Segment::compressed`]) go out
    /// unchanged, so the frame equals the original while the register matches.
    ///
    /// # Errors
    ///
    /// See [`seal_precompressed_into`](Self::seal_precompressed_into).
    pub fn seal_precompressed(&mut self, chunk: &[u8]) -> Result<Bytes, FrameError> {
        let mut dst = BytesMut::new();
        self.seal_precompressed_into(chunk, &mut dst)?;
        Ok(dst.freeze())
    }

    /// [`seal_precompressed`](Self::seal_precompressed), appending to `dst`.
    ///
    /// A direction has a single zlib stream, so its chunks must all come from one compressor:
    /// once a non-empty chunk went out this way, [`seal`](Self::seal) with [`Flag::Deflated`]
    /// is refused, and the other way round. An empty chunk adds nothing to the stream; its
    /// frame equals [`seal_empty`](Self::seal_empty) with [`Flag::Deflated`].
    ///
    /// # Errors
    ///
    /// [`FrameError::PayloadTooLarge`] when the padded chunk exceeds the body limit, and
    /// [`FrameError::MixedZlibSources`] for a non-empty chunk after this direction's own
    /// deflater was used. Nothing is written to `dst` on error, and the CFB register only
    /// advances on success.
    pub fn seal_precompressed_into(
        &mut self,
        chunk: &[u8],
        dst: &mut BytesMut,
    ) -> Result<(), FrameError> {
        if !chunk.is_empty() && self.deflater.is_started() {
            return Err(FrameError::MixedZlibSources);
        }
        let body_len = self
            .body_len_for(chunk.len())
            .ok_or(FrameError::PayloadTooLarge {
                payload_len: chunk.len(),
                max: self.max_body_len,
            })?;
        self.precompressed |= !chunk.is_empty();
        self.write_frame(Flag::Deflated, chunk, body_len, dst);
        Ok(())
    }

    /// The body length for a `chunk_len`-byte chunk, if within the limit.
    fn body_len_for(&self, chunk_len: usize) -> Option<u32> {
        u32::try_from(padded_len(chunk_len))
            .ok()
            .filter(|&body_len| body_len <= self.max_body_len)
    }

    fn write_frame(&mut self, flag: Flag, chunk: &[u8], body_len: u32, dst: &mut BytesMut) {
        let (pad, pad_len) = padding_for(chunk.len());
        dst.reserve(HEADER_LEN + chunk.len() + pad_len);
        dst.extend_from_slice(&FrameHeader { body_len, flag }.to_bytes());
        let body_start = dst.len();
        dst.extend_from_slice(chunk);
        dst.extend_from_slice(&pad[..pad_len]);
        self.cipher.encrypt(&mut dst[body_start..]);
        tracing::trace!(
            direction = %self.direction,
            frame = self.frames,
            ?flag,
            body_len,
            "sealed frame"
        );
        self.frames += 1;
    }
}

impl fmt::Debug for SendDirection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SendDirection")
            .field("direction", &self.direction)
            .field("frames", &self.frames)
            .finish_non_exhaustive()
    }
}

/// Both halves of one side of a connection, each starting at the fixed IV.
///
/// Create one per TCP connection (never share or reuse one: P1 resets both registers and the
/// zlib state for every connection, including retries).
#[derive(Debug)]
pub struct ConnectionCrypto {
    /// Frames this side sends.
    pub send: SendDirection,
    /// Frames this side receives.
    pub recv: RecvDirection,
}

impl ConnectionCrypto {
    /// Fresh state for `role`'s end of a new connection, with the default (strict) settings.
    #[must_use]
    pub fn new(keys: &FramingKeys, role: Role) -> Self {
        Self::with_config(keys, role, &FrameConfig::default())
    }

    /// Fresh state for `role`'s end of a new connection.
    #[must_use]
    pub fn with_config(keys: &FramingKeys, role: Role, config: &FrameConfig) -> Self {
        Self {
            send: SendDirection::new(keys, role.send_direction(), config),
            recv: RecvDirection::new(keys, role.recv_direction(), config),
        }
    }

    /// The two halves, for a writer task and a reader task.
    #[must_use]
    pub fn into_split(self) -> (SendDirection, RecvDirection) {
        (self.send, self.recv)
    }
}
