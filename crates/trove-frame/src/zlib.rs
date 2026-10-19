//! One continuous zlib stream per direction (RFC 1950 header, window bits 15, no dictionary).
//!
//! A sender compresses every [`Flag::Deflated`](crate::Flag::Deflated) payload as the next
//! chunk of its direction's single stream and ends the chunk with a sync flush (`00 00 ff ff`);
//! it never finishes the stream (INFERRED for the official server, p1-frame-layer.md section 4).
//! Back-references cross frames, so a receiver keeps one inflater for the whole connection. It
//! feeds each unpadded chunk in full and treats "all input consumed and no more output" as the
//! end of the chunk; it never waits for `StreamEnd` (p4-content-formats.md section 0.4 describes
//! the flate2 1.1 / miniz_oxide behaviour this relies on).

use std::fmt;

use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};

use crate::error::FrameError;

/// Why a compressed chunk could not be inflated. Carries no data bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum InflateErrorKind {
    /// Not a valid continuation of the stream: bad zlib header, bad block, or an Adler-32
    /// mismatch at a final block.
    Corrupt,
    /// The zlib header asks for a preset dictionary, which this protocol never uses.
    NeedsDictionary,
    /// Compressed data arrived after the stream's final block.
    AfterStreamEnd,
    /// The inflater stopped making progress before consuming its input.
    Stalled,
    /// An earlier failure left this direction's stream unusable.
    StreamBroken,
}

impl fmt::Display for InflateErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Corrupt => "invalid or corrupt zlib data",
            Self::NeedsDictionary => "the zlib stream asks for a preset dictionary",
            Self::AfterStreamEnd => "data after the end of the zlib stream",
            Self::Stalled => "the inflater made no progress",
            Self::StreamBroken => "the zlib stream is unusable after an earlier error",
        })
    }
}

/// An upper bound on the size of one sync-flushed chunk for `len` input bytes, zlib header and
/// flush marker included. Deliberately loose: miniz_oxide falls back to stored blocks (5 bytes
/// of overhead per block) when a block would expand, and blocks under 48 bytes use static
/// Huffman codes (at most 9 bits per byte). A unit test checks the bound at every level.
pub(crate) fn deflate_chunk_bound(len: usize) -> usize {
    len.saturating_add(len / 8).saturating_add(64)
}

/// Smallest step by which the output buffer grows; small frames inflate in one call.
const MIN_ROOM: usize = 4096;

/// Cap on the first output allocation for a chunk, which is guessed from the chunk's size. A
/// large chunk grows its buffer geometrically from here instead of reserving a worst case
/// (that would multiply hostile input by four on every call).
const FIRST_ROOM_MAX: usize = 1 << 20;

/// The sending side of one direction's zlib stream.
pub(crate) struct Deflater {
    level: Compression,
    stream: Option<Compress>,
    broken: bool,
}

impl Deflater {
    /// A deflater that writes the zlib header with its first chunk. Levels above 9 act as 9.
    pub(crate) fn new(level: u32) -> Self {
        Self {
            level: Compression::new(level.min(9)),
            stream: None,
            broken: false,
        }
    }

    /// Refuses all later chunks, because the peer's history no longer matches ours.
    pub(crate) fn mark_broken(&mut self) {
        self.broken = true;
    }

    /// Whether this deflater has begun the direction's stream (written or tried to write a
    /// chunk).
    pub(crate) fn is_started(&self) -> bool {
        self.stream.is_some()
    }

    /// Compresses `input` as the next chunk of the stream and appends it to `out`. The chunk
    /// ends with a sync flush, so the peer can inflate all of it without waiting for more.
    pub(crate) fn chunk(&mut self, input: &[u8], out: &mut Vec<u8>) -> Result<(), FrameError> {
        if self.broken {
            return Err(FrameError::Poisoned);
        }
        let level = self.level;
        let stream = self
            .stream
            .get_or_insert_with(|| Compress::new(level, true));
        let start = out.len();
        let mut consumed = 0;
        loop {
            out.reserve(deflate_chunk_bound(input.len() - consumed));
            let room = out.capacity() - out.len();
            let (in_before, out_before) = (stream.total_in(), stream.total_out());
            let result = stream.compress_vec(&input[consumed..], out, FlushCompress::Sync);
            let used = (stream.total_in() - in_before) as usize;
            let made = (stream.total_out() - out_before) as usize;
            consumed += used;
            if result.is_err() || (used == 0 && made == 0) {
                self.broken = true;
                out.truncate(start);
                return Err(FrameError::Deflate {
                    input_len: input.len(),
                });
            }
            // miniz_oxide emits a fresh flush marker on every Sync call, so stop as soon as
            // the flush is complete: all input taken and output room left over.
            if consumed == input.len() && made < room {
                return Ok(());
            }
        }
    }
}

/// How a chunk ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChunkEnd {
    /// All input was consumed and the stream is still open (the normal case).
    Open,
    /// The stream's final block ended after `consumed` input bytes; any bytes after it were
    /// not used.
    StreamEnded { consumed: usize },
}

/// Why a chunk was not inflated in full. The output buffer keeps what was produced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InflateFail {
    /// Decoding failed after `consumed` input bytes.
    Error {
        kind: InflateErrorKind,
        consumed: usize,
    },
    /// The output would exceed the limit.
    Limit,
}

/// The receiving side of one direction's zlib stream.
#[derive(Default)]
pub(crate) struct Inflater {
    stream: Option<Decompress>,
    ended: bool,
    broken: bool,
}

impl Inflater {
    /// Forgets a finished stream so that the next chunk must start with a new zlib header. A
    /// broken stream stays broken.
    pub(crate) fn restart(&mut self) {
        self.stream = None;
        self.ended = false;
    }

    /// Inflates one chunk into `out`, which must not grow beyond `limit` bytes.
    ///
    /// On failure the stream is unusable from then on and `out` keeps the bytes produced
    /// before the failure: at most `limit` of them, except with [`InflateFail::Limit`], which
    /// leaves `limit + 1`.
    pub(crate) fn inflate(
        &mut self,
        input: &[u8],
        out: &mut Vec<u8>,
        limit: usize,
    ) -> Result<ChunkEnd, InflateFail> {
        if self.broken {
            return Err(InflateFail::Error {
                kind: InflateErrorKind::StreamBroken,
                consumed: 0,
            });
        }
        if self.ended {
            return Err(InflateFail::Error {
                kind: InflateErrorKind::AfterStreamEnd,
                consumed: 0,
            });
        }
        let stream = self.stream.get_or_insert_with(|| Decompress::new(true));
        // Output may reach limit + 1 bytes, which is how an oversized chunk is noticed without
        // inflating any further.
        let ceiling = limit.saturating_add(1);
        let mut consumed = 0;
        // Whether the previous call used up all of its output space.
        let mut filled = false;
        loop {
            let start = out.len();
            if start >= ceiling {
                self.broken = true;
                return Err(InflateFail::Limit);
            }
            let spare = out.capacity() - start;
            let wanted = if filled {
                // Out of space: grow geometrically.
                start.max(MIN_ROOM)
            } else if spare > 0 {
                // Space is already allocated, as for the call that confirms the end of a chunk:
                // never double the buffer just to learn that nothing more comes out.
                spare
            } else {
                (input.len() - consumed)
                    .saturating_mul(4)
                    .clamp(MIN_ROOM, FIRST_ROOM_MAX)
            };
            let room = wanted.min(ceiling - start);
            out.reserve_exact(room);
            out.resize(start + room, 0);
            let (in_before, out_before) = (stream.total_in(), stream.total_out());
            let result =
                stream.decompress(&input[consumed..], &mut out[start..], FlushDecompress::None);
            let used = (stream.total_in() - in_before) as usize;
            let made = (stream.total_out() - out_before) as usize;
            out.truncate(start + made);
            consumed += used;
            filled = made == room;
            // Before the error check, so that only `Limit` ever leaves more than `limit` bytes:
            // a corrupt chunk may produce the excess byte and then fail in the same call.
            if out.len() > limit {
                self.broken = true;
                return Err(InflateFail::Limit);
            }
            let status = match result {
                Ok(status) => status,
                Err(err) => {
                    self.broken = true;
                    let kind = if err.needs_dictionary().is_some() {
                        InflateErrorKind::NeedsDictionary
                    } else {
                        InflateErrorKind::Corrupt
                    };
                    return Err(InflateFail::Error { kind, consumed });
                }
            };
            match status {
                Status::StreamEnd => {
                    self.ended = true;
                    self.stream = None;
                    return Ok(ChunkEnd::StreamEnded { consumed });
                }
                // BufError only means "no progress possible right now": either all input is
                // in and nothing is pending (done), or it is a stall.
                Status::Ok | Status::BufError => {
                    if consumed == input.len() && made == 0 {
                        return Ok(ChunkEnd::Open);
                    }
                    if used == 0 && made == 0 {
                        self.broken = true;
                        return Err(InflateFail::Error {
                            kind: InflateErrorKind::Stalled,
                            consumed,
                        });
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SYNC_MARKER: [u8; 4] = [0x00, 0x00, 0xff, 0xff];

    fn text(len: usize, seed: u32) -> Vec<u8> {
        // Pseudo-random bytes from a small LCG: barely compressible on their own.
        let mut state = seed;
        (0..len)
            .map(|_| {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (state >> 16) as u8
            })
            .collect()
    }

    fn deflate(deflater: &mut Deflater, input: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        deflater.chunk(input, &mut out).unwrap();
        out
    }

    fn inflate(inflater: &mut Inflater, chunk: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        assert_eq!(
            inflater.inflate(chunk, &mut out, usize::MAX - 1),
            Ok(ChunkEnd::Open)
        );
        out
    }

    #[test]
    fn chunks_are_sync_flushed_with_one_header() {
        let mut deflater = Deflater::new(6);
        let first = deflate(&mut deflater, b"hello hello hello");
        assert_eq!(&first[..2], &[0x78, 0x9c], "zlib header, level 6");
        assert!(first.ends_with(&SYNC_MARKER));
        let second = deflate(&mut deflater, b"world");
        assert!(second.ends_with(&SYNC_MARKER));
        assert_ne!(&second[..2], &[0x78, 0x9c]);

        let mut inflater = Inflater::default();
        assert_eq!(inflate(&mut inflater, &first), b"hello hello hello");
        assert_eq!(inflate(&mut inflater, &second), b"world");
    }

    #[test]
    fn every_level_round_trips_and_writes_a_valid_header() {
        for level in 0..=12 {
            let mut deflater = Deflater::new(level);
            let mut inflater = Inflater::default();
            for round in 0..4u32 {
                let input = text(3000, round);
                let chunk = deflate(&mut deflater, &input);
                if round == 0 {
                    let header = u16::from_be_bytes([chunk[0], chunk[1]]);
                    assert_eq!(chunk[0], 0x78, "level {level}");
                    assert_eq!(header % 31, 0, "level {level}");
                    assert_eq!(chunk[1] & 0x20, 0, "no FDICT, level {level}");
                }
                assert!(chunk.ends_with(&SYNC_MARKER), "level {level}");
                assert_eq!(inflate(&mut inflater, &chunk), input, "level {level}");
            }
        }
    }

    #[test]
    fn history_crosses_chunks() {
        let message = text(600, 7);
        let mut deflater = Deflater::new(6);
        let first = deflate(&mut deflater, &message);
        let second = deflate(&mut deflater, &message);
        assert!(first.len() > 500, "random text barely compresses");
        assert!(
            second.len() <= 32,
            "repeat is a few back-references, got {} bytes",
            second.len()
        );

        let mut inflater = Inflater::default();
        assert_eq!(inflate(&mut inflater, &first), message);
        assert_eq!(inflate(&mut inflater, &second), message);

        // Without the first chunk there is no header and no history.
        let mut fresh = Inflater::default();
        let mut out = Vec::new();
        assert!(matches!(
            fresh.inflate(&second, &mut out, usize::MAX - 1),
            Err(InflateFail::Error {
                kind: InflateErrorKind::Corrupt,
                ..
            })
        ));
    }

    #[test]
    fn empty_and_marker_only_chunks() {
        let mut deflater = Deflater::new(6);
        let mut inflater = Inflater::default();
        let header_and_marker = deflate(&mut deflater, b"");
        assert!(header_and_marker.ends_with(&SYNC_MARKER));
        assert_eq!(inflate(&mut inflater, &header_and_marker), b"");
        let marker_only = deflate(&mut deflater, b"");
        assert_eq!(inflate(&mut inflater, &marker_only), b"");
        // A chunk can also end mid-way through the header without producing output.
        let mut split = Inflater::default();
        let chunk = Deflater::new(1).chunk_for_test(b"abc");
        assert_eq!(inflate(&mut split, &chunk[..1]), b"");
        assert_eq!(inflate(&mut split, &chunk[1..]), b"abc");
        assert_eq!(inflate(&mut inflater, &deflate(&mut deflater, b"x")), b"x");
    }

    #[test]
    fn output_grows_beyond_the_first_allocation() {
        let input = vec![0u8; 3 << 20];
        let chunk = Deflater::new(9).chunk_for_test(&input);
        assert!(chunk.len() < 8192);
        let mut inflater = Inflater::default();
        assert_eq!(inflate(&mut inflater, &chunk), input);
    }

    #[test]
    fn output_buffer_stays_close_to_the_output() {
        // A small chunk inflates in one call, and confirming its end does not grow the buffer.
        let small = Deflater::new(6).chunk_for_test(&text(300, 3));
        let mut out = Vec::new();
        assert_eq!(
            Inflater::default().inflate(&small, &mut out, usize::MAX - 1),
            Ok(ChunkEnd::Open)
        );
        assert_eq!(out.len(), 300);
        assert!(out.capacity() <= MIN_ROOM, "capacity {}", out.capacity());

        // A highly compressed chunk grows geometrically from a bounded first guess.
        for len in [MIN_ROOM, 3 << 20, (5 << 20) + 17] {
            let chunk = Deflater::new(9).chunk_for_test(&vec![0u8; len]);
            let mut out = Vec::new();
            assert_eq!(
                Inflater::default().inflate(&chunk, &mut out, usize::MAX - 1),
                Ok(ChunkEnd::Open)
            );
            assert_eq!(out.len(), len);
            assert!(
                out.capacity() <= 2 * len + MIN_ROOM,
                "len {len}: capacity {}",
                out.capacity()
            );
        }

        // A large chunk does not reserve four times its size up front.
        let random = text(3 << 20, 4);
        let chunk = Deflater::new(0).chunk_for_test(&random);
        let mut out = Vec::new();
        assert_eq!(
            Inflater::default().inflate(&chunk, &mut out, usize::MAX - 1),
            Ok(ChunkEnd::Open)
        );
        assert_eq!(out, random);
        assert!(
            out.capacity() <= 2 * random.len(),
            "capacity {}",
            out.capacity()
        );
    }

    #[test]
    fn output_limit_is_inclusive() {
        let chunk = Deflater::new(6).chunk_for_test(&[7u8; 10_000]);
        let mut exact = Inflater::default();
        let mut out = Vec::new();
        assert_eq!(exact.inflate(&chunk, &mut out, 10_000), Ok(ChunkEnd::Open));
        assert_eq!(out.len(), 10_000);

        let mut short = Inflater::default();
        let mut out = Vec::new();
        assert_eq!(
            short.inflate(&chunk, &mut out, 9_999),
            Err(InflateFail::Limit)
        );
        assert_eq!(out.len(), 10_000, "stops one byte past the limit");
        // The stream is unusable afterwards.
        assert!(matches!(
            short.inflate(&chunk, &mut Vec::new(), usize::MAX - 1),
            Err(InflateFail::Error {
                kind: InflateErrorKind::StreamBroken,
                ..
            })
        ));
    }

    #[test]
    fn a_failure_never_leaves_more_than_the_limit() {
        // A stored block of 137 bytes, then a block of the reserved type 3: the inflater
        // produces the data and fails in the same call.
        let mut chunk = vec![0x78, 0x01, 0x00]; // header, then BFINAL 0 and BTYPE 00, aligned
        chunk.extend_from_slice(&137u16.to_le_bytes());
        chunk.extend_from_slice(&(!137u16).to_le_bytes());
        chunk.extend_from_slice(&[0x41; 137]);
        chunk.push(0b110); // BFINAL 0, BTYPE 11

        let mut out = Vec::new();
        assert!(matches!(
            Inflater::default().inflate(&chunk, &mut out, 137),
            Err(InflateFail::Error {
                kind: InflateErrorKind::Corrupt,
                ..
            })
        ));
        assert_eq!(out.len(), 137);

        // One byte over the limit is reported as the limit, not as the corruption behind it.
        let mut out = Vec::new();
        assert_eq!(
            Inflater::default().inflate(&chunk, &mut out, 136),
            Err(InflateFail::Limit)
        );
        assert_eq!(out.len(), 137);
    }

    #[test]
    fn finished_streams_and_trailing_data() {
        let mut finished = Vec::with_capacity(256);
        let mut compress = Compress::new(Compression::new(6), true);
        compress
            .compress_vec(b"the end", &mut finished, FlushCompress::Finish)
            .unwrap();
        let mut inflater = Inflater::default();
        let mut out = Vec::new();
        assert_eq!(
            inflater.inflate(&finished, &mut out, 1000),
            Ok(ChunkEnd::StreamEnded {
                consumed: finished.len()
            })
        );
        assert_eq!(out, b"the end");
        assert_eq!(
            inflater.inflate(b"\x78\x9c", &mut out, 1000),
            Err(InflateFail::Error {
                kind: InflateErrorKind::AfterStreamEnd,
                consumed: 0
            })
        );
        // After a restart a new stream, with its own header, decodes.
        inflater.restart();
        let next = Deflater::new(6).chunk_for_test(b"again");
        assert_eq!(inflate(&mut inflater, &next), b"again");

        // Trailing bytes after the final block are reported, not consumed.
        let mut trailing = finished.clone();
        trailing.extend_from_slice(b"junk");
        let mut out = Vec::new();
        assert_eq!(
            Inflater::default().inflate(&trailing, &mut out, 1000),
            Ok(ChunkEnd::StreamEnded {
                consumed: finished.len()
            })
        );
    }

    #[test]
    fn garbage_and_dictionaries_are_errors() {
        for chunk in [
            &[0x12, 0x34, 0x56][..],      // compression method 2
            &[0x78, 0x9d, 0x00],          // header checksum wrong
            &[0x78, 0x9c, 0xff, 0xff],    // reserved block type
            &[0x78, 0x20, 0, 0, 0, 1, 0], // FDICT set
        ] {
            let mut out = Vec::new();
            let result = Inflater::default().inflate(chunk, &mut out, 1000);
            assert!(
                matches!(
                    result,
                    Err(InflateFail::Error {
                        kind: InflateErrorKind::Corrupt | InflateErrorKind::NeedsDictionary,
                        ..
                    })
                ),
                "{chunk:02x?}: {result:?}"
            );
        }
    }

    #[test]
    fn deflate_bound_holds_at_every_level() {
        for level in 0..=9 {
            let mut deflater = Deflater::new(level);
            for (round, len) in [0usize, 1, 15, 47, 48, 100, 1000, 40_000, 140_000]
                .into_iter()
                .enumerate()
            {
                let input = text(len, round as u32 + level);
                let chunk = deflate(&mut deflater, &input);
                assert!(
                    chunk.len() <= deflate_chunk_bound(len),
                    "level {level}, len {len}: {} > {}",
                    chunk.len(),
                    deflate_chunk_bound(len)
                );
            }
        }
    }

    #[test]
    fn broken_deflater_refuses_more_chunks() {
        let mut deflater = Deflater::new(6);
        deflater.mark_broken();
        assert!(matches!(
            deflater.chunk(b"x", &mut Vec::new()),
            Err(FrameError::Poisoned)
        ));
    }

    impl Deflater {
        fn chunk_for_test(mut self, input: &[u8]) -> Vec<u8> {
            let mut out = Vec::new();
            self.chunk(input, &mut out).unwrap();
            out
        }
    }
}
