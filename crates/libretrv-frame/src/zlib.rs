//! One continuous zlib stream per direction (RFC 1950 header, window bits 15, no dictionary).

use std::fmt;

use flate2::{Decompress, FlushDecompress, Status};
use zlib_rs::{Deflate, DeflateFlush};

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

/// The window of every stream sent: 32 KiB, zlib's largest and the official one.
const WINDOW_BITS: u8 = 15;

/// A loose upper bound on the size of one sync-flushed chunk for `len` input bytes, zlib header and
/// flush marker included (stored blocks when a block would expand); a unit test checks it.
pub(crate) fn deflate_chunk_bound(len: usize) -> usize {
    len.saturating_add(len / 8).saturating_add(64)
}

/// Smallest step by which the output buffer grows; small frames inflate in one call.
const MIN_ROOM: usize = 4096;

/// Cap on the first output allocation for a chunk, which is guessed from the chunk's size. A
/// large chunk grows its buffer geometrically from here instead of reserving a worst case
/// (that would multiply hostile input by four on every call).
const FIRST_ROOM_MAX: usize = 1 << 20;

/// An empty stored block, what a sync flush ends with: a whole chunk of no data.
const EMPTY_BLOCK: [u8; 5] = [0x00, 0x00, 0x00, 0xff, 0xff];

/// The two bytes a zlib stream begins with (RFC 1950): deflate over [`WINDOW_BITS`], then the class
/// of `level` with the check that makes the pair a multiple of 31.
fn stream_header(level: i32) -> [u8; 2] {
    let class = match level {
        0 | 1 => 0x01,
        2..=5 => 0x5e,
        6 => 0x9c,
        _ => 0xda,
    };
    [0x78, class]
}

/// The sending side of one direction's zlib stream.
pub(crate) struct Deflater {
    level: i32,
    /// Compresses the stream's blocks, made with the first chunk, which [`stream_header`] leads.
    stream: Option<Deflate>,
    broken: bool,
}

impl Deflater {
    /// A deflater that writes the zlib header with its first chunk. Levels above 9 act as 9.
    pub(crate) fn new(level: u32) -> Self {
        Self {
            level: level.min(9) as i32,
            stream: None,
            broken: false,
        }
    }

    /// Compresses from the next chunk on at `level`, without the history of the chunks before. Each
    /// ended on a whole byte and the stream is never finished, so the next blocks go on from there;
    /// their matches never reach back past them.
    pub(crate) fn set_level(&mut self, level: u32) {
        let level = level.min(9) as i32;
        if level == self.level {
            return;
        }
        self.level = level;
        if let Some(stream) = &mut self.stream {
            // It takes another level only with nothing compressed since its start.
            stream.reset();
            self.broken |= stream.set_level(level).is_err();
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
        if input.is_empty() && self.is_started() {
            // zlib writes nothing for a second flush without input between them.
            out.extend_from_slice(&EMPTY_BLOCK);
            return Ok(());
        }
        let (level, start) = (self.level, out.len());
        let stream = self.stream.get_or_insert_with(|| {
            out.extend_from_slice(&stream_header(level));
            Deflate::new(level, false, WINDOW_BITS)
        });
        let (mut consumed, mut end) = (0, out.len());
        loop {
            let room = deflate_chunk_bound(input.len() - consumed);
            out.resize(end + room, 0);
            let (in_before, out_before) = (stream.total_in(), stream.total_out());
            let result =
                stream.compress(&input[consumed..], &mut out[end..], DeflateFlush::SyncFlush);
            let used = (stream.total_in() - in_before) as usize;
            let made = (stream.total_out() - out_before) as usize;
            consumed += used;
            end += made;
            if result.is_err() || (used == 0 && made == 0) {
                self.broken = true;
                out.truncate(start);
                return Err(FrameError::Deflate {
                    input_len: input.len(),
                });
            }
            // The flush is complete once all input is taken and output room is left over.
            if consumed == input.len() && made < room {
                out.truncate(end);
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
    use flate2::{Compress, Compression, FlushCompress};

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
    fn chunks_sync_flush_one_header() {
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
    fn every_level_round_trips() {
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
    fn a_level_change_goes_on_in_the_stream() {
        let mut deflater = Deflater::new(6);
        let mut inflater = Inflater::default();
        for (round, level) in [6, 6, 1, 1, 9, 0, 1].into_iter().enumerate() {
            deflater.set_level(level);
            for input in [&text(40_000, 9)[..], b"", b"a short one"] {
                let chunk = deflate(&mut deflater, input);
                assert_eq!(
                    chunk.starts_with(&[0x78, 0x9c]),
                    round == 0 && input.len() > 100
                );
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
    fn output_buffer_stays_tight() {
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
    fn failure_stays_within_limit() {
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
            deflate(&mut self, input)
        }
    }
}
