//! Cutting one direction of a TCP byte stream into frames (p1-frame-layer.md section 1).

use std::fmt;

use bytes::{Bytes, BytesMut};

use crate::error::FrameError;
use crate::header::{BLOCK, HEADER_LEN, MAX_BODY_LEN, RawHeader};

/// One frame cut from the byte stream, body still encrypted.
///
/// `Debug` shows lengths and the offset, never body bytes.
#[derive(Clone, PartialEq, Eq)]
pub struct RawFrame {
    /// The header as sent (flag not yet validated).
    pub header: RawHeader,
    /// The encrypted body; its length equals `header.body_len`.
    pub body: Bytes,
    /// Offset of the frame's first header byte within this direction of the TCP stream.
    pub stream_offset: u64,
}

impl RawFrame {
    /// Number of bytes the frame occupies on the wire, header included.
    #[must_use]
    pub fn wire_len(&self) -> usize {
        HEADER_LEN + self.body.len()
    }
}

impl fmt::Debug for RawFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RawFrame")
            .field("header", &self.header)
            .field("body_len", &self.body.len())
            .field("stream_offset", &self.stream_offset)
            .finish()
    }
}

/// Splits one direction of a TCP stream into [`RawFrame`]s.
///
/// Push received bytes in any pieces, then call [`next_raw`](Self::next_raw) until it returns
/// `Ok(None)`. Frames come out whole and in order; nothing is decrypted here, so the frames
/// must reach a [`RecvDirection`](crate::RecvDirection) in that order.
pub struct FrameSplitter {
    buf: BytesMut,
    offset: u64,
    max_body_len: u32,
}

impl FrameSplitter {
    /// A splitter that accepts bodies up to [`MAX_BODY_LEN`].
    #[must_use]
    pub fn new() -> Self {
        Self::with_max_body_len(MAX_BODY_LEN)
    }

    /// A splitter with a tighter body limit (inclusive), clamped to `16..=MAX_BODY_LEN`.
    #[must_use]
    pub fn with_max_body_len(max_body_len: u32) -> Self {
        Self {
            buf: BytesMut::new(),
            offset: 0,
            max_body_len: clamp_max_body_len(max_body_len),
        }
    }

    /// Appends received bytes.
    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    /// The next whole frame, or `None` until more bytes arrive.
    ///
    /// # Errors
    ///
    /// [`FrameError::Oversized`] when the next header announces a body above the limit. The
    /// header stays buffered, so every later call fails the same way: close the connection.
    pub fn next_raw(&mut self) -> Result<Option<RawFrame>, FrameError> {
        let Some((header, body)) = split_frame(&mut self.buf, self.max_body_len)? else {
            return Ok(None);
        };
        let stream_offset = self.offset;
        self.offset += (HEADER_LEN + body.len()) as u64;
        Ok(Some(RawFrame {
            header,
            body: body.freeze(),
            stream_offset,
        }))
    }

    /// Bytes buffered that do not yet form a whole frame (or that follow one not yet taken).
    #[must_use]
    pub fn buffered(&self) -> usize {
        self.buf.len()
    }

    /// Stream offset of the first byte not yet returned as part of a frame.
    #[must_use]
    pub fn stream_offset(&self) -> u64 {
        self.offset
    }

    /// The body limit in force.
    #[must_use]
    pub fn max_body_len(&self) -> u32 {
        self.max_body_len
    }

    /// Checks that the stream ended on a frame boundary.
    ///
    /// # Errors
    ///
    /// [`FrameError::Truncated`] when bytes of an incomplete frame remain.
    pub fn finish(&self) -> Result<(), FrameError> {
        if self.buf.is_empty() {
            Ok(())
        } else {
            Err(FrameError::Truncated {
                buffered: self.buf.len(),
            })
        }
    }
}

impl Default for FrameSplitter {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for FrameSplitter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FrameSplitter")
            .field("buffered", &self.buf.len())
            .field("stream_offset", &self.offset)
            .field("max_body_len", &self.max_body_len)
            .finish()
    }
}

/// Limits below one block would refuse even the empty lead frame.
pub(crate) fn clamp_max_body_len(max_body_len: u32) -> u32 {
    max_body_len.clamp(BLOCK as u32, MAX_BODY_LEN)
}

/// Most bytes reserved ahead for a frame still arriving. A five-byte header may announce up to
/// [`MAX_BODY_LEN`]; reserving all of it up front would let a peer make the receiver allocate
/// 16 MiB per header it sends. Larger bodies grow the buffer as their bytes arrive.
const MAX_RESERVE_AHEAD: usize = 64 * 1024;

/// Takes one whole frame off the front of `buf`: its header and its (encrypted) body.
pub(crate) fn split_frame(
    buf: &mut BytesMut,
    max_body_len: u32,
) -> Result<Option<(RawHeader, BytesMut)>, FrameError> {
    let Some(&header_bytes) = buf.first_chunk::<HEADER_LEN>() else {
        return Ok(None);
    };
    let header = RawHeader::from_bytes(header_bytes);
    if header.body_len > max_body_len {
        return Err(FrameError::Oversized {
            body_len: header.body_len,
            max: max_body_len,
        });
    }
    let frame_len = HEADER_LEN + header.body_len as usize;
    if buf.len() < frame_len {
        buf.reserve((frame_len - buf.len()).min(MAX_RESERVE_AHEAD));
        return Ok(None);
    }
    let mut frame = buf.split_to(frame_len);
    let body = frame.split_off(HEADER_LEN);
    Ok(Some((header, body)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_come_out_whole_with_offsets() {
        let mut wire = Vec::new();
        wire.extend_from_slice(&[16, 0, 0, 0, 0]);
        wire.extend_from_slice(&[0xaa; 16]);
        wire.extend_from_slice(&[0, 0, 0, 0, 1]);
        wire.extend_from_slice(&[32, 0, 0, 0, 9]);
        wire.extend_from_slice(&[0xbb; 32]);
        wire.extend_from_slice(&[16, 0]);

        let mut splitter = FrameSplitter::new();
        let mut frames = Vec::new();
        for &byte in &wire {
            splitter.push(&[byte]);
            while let Some(frame) = splitter.next_raw().unwrap() {
                frames.push(frame);
            }
        }
        let summary: Vec<_> = frames
            .iter()
            .map(|f| {
                (
                    f.header.body_len,
                    f.header.flag,
                    f.body.len(),
                    f.stream_offset,
                )
            })
            .collect();
        assert_eq!(summary, [(16, 0, 16, 0), (0, 1, 0, 21), (32, 9, 32, 26)]);
        assert!(frames[2].body.iter().all(|&b| b == 0xbb));
        assert_eq!(frames[2].wire_len(), 37);
        assert_eq!(splitter.stream_offset(), 63);
        assert_eq!(splitter.buffered(), 2);
        assert!(matches!(
            splitter.finish(),
            Err(FrameError::Truncated { buffered: 2 })
        ));
        assert!(!format!("{:?}", frames[2]).contains("187"), "no body bytes");
    }

    #[test]
    fn body_limit_is_inclusive() {
        let mut splitter = FrameSplitter::new();
        splitter.push(&MAX_BODY_LEN.to_le_bytes());
        splitter.push(&[0]);
        assert!(splitter.next_raw().unwrap().is_none(), "waits for the body");

        let mut splitter = FrameSplitter::new();
        splitter.push(&(MAX_BODY_LEN + 1).to_le_bytes());
        splitter.push(&[0]);
        for _ in 0..2 {
            assert!(matches!(
                splitter.next_raw(),
                Err(FrameError::Oversized { body_len, max: MAX_BODY_LEN })
                    if body_len == MAX_BODY_LEN + 1
            ));
        }

        let mut tight = FrameSplitter::with_max_body_len(64);
        tight.push(&[80, 0, 0, 0, 0]);
        assert!(matches!(
            tight.next_raw(),
            Err(FrameError::Oversized {
                body_len: 80,
                max: 64
            })
        ));
        assert_eq!(FrameSplitter::with_max_body_len(0).max_body_len(), 16);
        assert_eq!(
            FrameSplitter::with_max_body_len(u32::MAX).max_body_len(),
            MAX_BODY_LEN
        );
    }

    #[test]
    fn a_header_alone_does_not_reserve_its_body() {
        // Five bytes announcing the largest legal body must not cost 16 MiB.
        let mut buf = BytesMut::new();
        buf.extend_from_slice(&MAX_BODY_LEN.to_le_bytes());
        buf.extend_from_slice(&[0]);
        assert!(split_frame(&mut buf, MAX_BODY_LEN).unwrap().is_none());
        assert!(
            buf.capacity() <= HEADER_LEN + 2 * MAX_RESERVE_AHEAD,
            "reserved {} bytes",
            buf.capacity()
        );

        // That frame still comes out whole when its body trickles in.
        let mut splitter = FrameSplitter::new();
        splitter.push(&buf);
        let piece = vec![0x5a; 1 << 20];
        for _ in 0..MAX_BODY_LEN as usize / piece.len() {
            assert!(splitter.next_raw().unwrap().is_none());
            splitter.push(&piece);
        }
        let frame = splitter.next_raw().unwrap().unwrap();
        assert_eq!(frame.body.len(), MAX_BODY_LEN as usize);
        assert_eq!(splitter.buffered(), 0);
    }
}
