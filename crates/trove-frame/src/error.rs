//! Errors of the frame layer. Messages carry lengths, offsets and header values only, never
//! payload, plaintext or key bytes.

use crate::padding::PaddingError;
use crate::zlib::InflateErrorKind;

/// A frame could not be split, opened or sealed.
///
/// On a connection in [`Strictness::Strict`](crate::Strictness::Strict) mode every error is
/// fatal: the direction refuses further frames ([`FrameError::Poisoned`]) and the connection
/// should be closed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum FrameError {
    /// A received header announces a body above the limit. P1 stalled on this; the port fails.
    #[error("frame body length {body_len} exceeds the limit of {max} bytes")]
    Oversized {
        /// The announced body length.
        body_len: u32,
        /// The limit in force.
        max: u32,
    },
    /// A payload to send would not fit a frame body within the limit.
    #[error("a {payload_len}-byte payload does not fit a frame body of at most {max} bytes")]
    PayloadTooLarge {
        /// Length of the payload passed in.
        payload_len: usize,
        /// The limit in force.
        max: u32,
    },
    /// The flag byte is neither 0 nor 1.
    #[error("unknown frame flag {value:#04x}")]
    BadFlag {
        /// The flag byte as received.
        value: u8,
    },
    /// The body length is not a multiple of 16, which no conforming sender produces.
    #[error("frame body length {body_len} is not a multiple of 16")]
    Misaligned {
        /// The body length.
        body_len: u32,
    },
    /// The decrypted body does not end in valid X9.23 padding.
    #[error("invalid padding in a {body_len}-byte frame body: {reason}")]
    Padding {
        /// The body length.
        body_len: u32,
        /// Which padding rule was broken.
        reason: PaddingError,
    },
    /// The compressed chunk of a [`Flag::Deflated`](crate::Flag::Deflated) frame did not
    /// inflate.
    #[error("zlib inflate failed after {consumed} of {input_len} chunk bytes: {kind}")]
    Inflate {
        /// What went wrong.
        kind: InflateErrorKind,
        /// Chunk bytes consumed before the failure.
        consumed: usize,
        /// Length of the unpadded chunk.
        input_len: usize,
    },
    /// A frame inflates to more than the configured maximum.
    #[error("frame inflates to more than {limit} bytes")]
    InflateLimit {
        /// The limit in force.
        limit: usize,
    },
    /// The compressor failed; the direction's zlib stream is unusable afterwards.
    #[error("zlib deflate failed on a {input_len}-byte payload")]
    Deflate {
        /// Length of the payload passed in.
        input_len: usize,
    },
    /// A sent direction would mix chunks of its own deflater
    /// ([`SendDirection::seal`](crate::SendDirection::seal) with
    /// [`Flag::Deflated`](crate::Flag::Deflated)) with chunks compressed elsewhere
    /// ([`SendDirection::seal_precompressed`](crate::SendDirection::seal_precompressed)). The
    /// peer inflates one stream per direction, so it could not decode the mix. Nothing was
    /// sent.
    #[error("a direction's zlib chunks must all come from one compressor")]
    MixedZlibSources,
    /// A hand-built [`RawFrame`](crate::RawFrame) whose header disagrees with its body.
    #[error("frame header announces {header} body bytes but {actual} were supplied")]
    LengthMismatch {
        /// The body length in the header.
        header: u32,
        /// The number of body bytes supplied.
        actual: usize,
    },
    /// The byte stream ended inside a frame.
    #[error("stream ended inside a frame with {buffered} bytes buffered")]
    Truncated {
        /// Bytes left over that do not form a whole frame.
        buffered: usize,
    },
    /// An earlier error left this direction (or its zlib stream) unusable.
    #[error("frame direction unusable after an earlier error")]
    Poisoned,
    /// An I/O error from the transport (tokio adapters only).
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
}
