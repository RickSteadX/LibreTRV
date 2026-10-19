//! Frame layer of the Trove game protocol: framing, AES-128-CFB128 and per-direction zlib.
//!
//! Every game connection (auth server, world, map data) carries frames in both directions:
//!
//! ```text
//! frame = body_len:u32le  flag:u8  body[body_len]      5-byte header in clear, body encrypted
//! body  = AES-128-CFB128(pad16(p))                     one CFB stream per direction per connection
//! p     = whole messages                               flag 0, Flag::Plain
//! p     = next sync-flushed chunk of the direction's   flag 1, Flag::Deflated
//!         single, never-finished zlib stream
//! pad16 = p ++ [0x00; n-1] ++ [n]                      n = 16 - len(p) % 16, so 1..=16 bytes
//! ```
//!
//! Each direction owns one CFB register, seeded with the fixed IV when the connection opens and
//! carried across every frame of that direction, and one zlib stream (RFC 1950 header, sent
//! once) that starts at the direction's first non-empty flag-1 frame. Nothing resets per frame,
//! so frames are sealed and opened strictly in wire order. A 16-byte frame holding only padding
//! (an "empty lead") may carry either flag and never touches the zlib stream. Receivers strip
//! the padding strictly before inflating. Splitting payloads into messages is the job of the
//! message codec, not of this crate.
//!
//! The core is sans-IO: [`FrameSplitter`] cuts a byte stream into [`RawFrame`]s,
//! [`RecvDirection::open`] turns each into a [`Segment`], and [`SendDirection::seal`] builds
//! frames; [`ConnectionCrypto`] creates both halves for one side of a connection.
//! [`FrameCodec`], [`FrameDecoder`] and [`FrameEncoder`] adapt them to `tokio_util::codec`.
//! A relay or a replay that must keep the original sender's zlib stream passes each received
//! [`Segment::compressed`] chunk to [`SendDirection::seal_precompressed`] instead of
//! recompressing it.
//!
//! # Provenance
//!
//! Specification: `docs/research/p1-frame-layer.md` (verified 2026-10-18). Its port guidance
//! (sections 8 and 9) supersedes P1's quirks: an oversized length fails instead of stalling,
//! padding is checked strictly and removed before inflating, unknown flags are rejected, the
//! cipher follows OpenSSL's streaming CFB128 rather than P1's partial-block rule, and each
//! direction keeps one continuous deflater and inflater. The behaviour follows prior art P1,
//! NepoOwen/trove-network-client at commit `aa286acc11c8436e4ac7015558404b04848be644` (MIT,
//! Copyright (c) 2026 NepoOwen; see `THIRD_PARTY_NOTICES.md`). This is a re-implementation from
//! that specification; no P1 source is copied, and the crate holds no key material (see
//! [`FramingKeys`]).
//!
//! Points the specification marks INFERRED or UNVERIFIED, and how they are isolated here:
//!
//! - The 103-455 client contains an optional RSA key exchange that would replace the fixed key
//!   and IV after connect (UNVERIFIED, believed off by default). It is not implemented: every
//!   direction starts at the fixed IV, and S2 must confirm that on a real capture.
//! - That senders sync-flush every chunk and never finish their zlib stream is INFERRED. A
//!   finished stream is reported as [`Anomaly::ZlibStreamEnded`]; later compressed data is an
//!   error in strict mode and starts a new stream in lenient mode.
//! - [`MAX_BODY_LEN`] is P1's 16 MiB cap, a placeholder until S2 has measured real traffic;
//!   [`FrameConfig::max_body_len`] can only tighten it.
//! - The official server's zlib level is unknown; [`FrameConfig::deflate_level`] defaults to
//!   [`DEFAULT_DEFLATE_LEVEL`].
//! - The research pseudocode only logs misaligned bodies. Strict mode rejects them, as no
//!   conforming sender produces one; lenient mode decrypts them with OpenSSL semantics and
//!   records [`Anomaly::Misaligned`].

mod cfb;
mod codec;
mod direction;
mod error;
mod header;
mod keys;
mod padding;
mod splitter;
mod zlib;

#[cfg(test)]
#[path = "../tests/support/mod.rs"]
mod test_support;

pub use codec::{FrameCodec, FrameDecoder, FrameEncoder, OutFrame};
pub use direction::{
    Anomaly, ConnectionCrypto, DEFAULT_DEFLATE_LEVEL, DEFAULT_MAX_INFLATED_LEN, Direction,
    FrameConfig, RecvDirection, Role, Segment, SendDirection, Strictness,
};
pub use error::FrameError;
pub use header::{BLOCK, Flag, FrameHeader, HEADER_LEN, MAX_BODY_LEN, RawHeader};
pub use keys::{FramingKeys, KEY_LEN, KeyMaterialError};
pub use padding::{PaddingError, pad16, padded_len, unpad16_strict};
pub use splitter::{FrameSplitter, RawFrame};
pub use zlib::InflateErrorKind;
