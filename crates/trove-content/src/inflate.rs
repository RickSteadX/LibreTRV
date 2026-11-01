// Port recipe from docs/research/p4-content-formats.md §0.4 (this project's own analysis). P4 reads the
// same streams with Python's streaming `decompressobj` and never checks `eof` (P4 = AallynReed/
// BetterTroveTools, MIT, commit 2f9e1a853dc3392aca22ee8a6c75b05c16f340fb: utils/archive_parser.py,
// utils/kiwi_blueprint/codec.py inflate_v5). See THIRD_PARTY_NOTICES.md.

//! Inflating the client's zlib streams, which end in a sync flush and never finish (doc §0.4).
//!
//! Every `.tfa` archive and every v5 blueprint body is a zlib stream that stops after a sync-flush
//! marker (`00 00 FF FF`), with no final block and no Adler-32 trailer. `flate2::read::ZlibDecoder`
//! delivers all the data and then fails with "incomplete deflate stream", and once the miniz_oxide
//! backend has seen `FlushDecompress::Finish` it rejects calls made without it. So this module drives
//! [`flate2::Decompress`] directly with [`FlushDecompress::None`] and treats "all input consumed and no
//! further progress" as the end of the data. A finished stream is accepted too. The caller checks the
//! length against what its container implies (index sizes, blueprint counts). [`deflate_unfinished`]
//! writes such a stream.

use flate2::{
    Compress, CompressError, Compression, Decompress, FlushCompress, FlushDecompress, Status,
};
use thiserror::Error;

/// Most output one input byte can yield: a deflate match codes at most 258 bytes in no fewer than
/// two bits, so no stream inflates to more than 1032 times its length.
const MAX_RATIO: usize = 1032;

/// Why a zlib stream could not be inflated.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum InflateError {
    /// The deflate data (or the zlib header) is invalid.
    #[error("corrupt zlib stream after {consumed} input bytes: {message}")]
    Corrupt {
        /// Input bytes consumed before the error.
        consumed: u64,
        /// The decoder's message.
        message: String,
    },
    /// The output would exceed the caller's limit.
    #[error("inflated data exceeds the limit of {limit} bytes")]
    TooLarge {
        /// The limit in bytes.
        limit: usize,
    },
    /// The decoder stopped making progress before consuming all input.
    #[error("inflater stalled with {remaining} input bytes left")]
    Stalled {
        /// Unconsumed input bytes.
        remaining: usize,
    },
}

/// The result of [`inflate_zlib`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inflated {
    /// The inflated bytes.
    pub data: Vec<u8>,
    /// Whether the stream had a final block (and a matching Adler-32). The client's own streams never do.
    pub finished: bool,
    /// Input bytes left after the end of a finished stream.
    pub trailing: usize,
}

/// Inflates a zlib stream that may or may not be finished.
///
/// `size_hint` is the expected output size, used for the first allocation as far as `input` could
/// possibly inflate (so a hint taken from untrusted data, such as an index record, cannot reserve
/// more than the stream can produce); `limit` bounds the output, so a corrupt or hostile stream
/// cannot exhaust memory.
pub fn inflate_zlib(
    input: &[u8],
    size_hint: usize,
    limit: usize,
) -> Result<Inflated, InflateError> {
    let mut inflater = Decompress::new(true);
    // One byte of room past the limit tells "exactly at the limit" apart from "too large".
    let hard_cap = limit.saturating_add(1);
    let reachable = input.len().saturating_mul(MAX_RATIO).saturating_add(64);
    let mut out: Vec<u8> =
        Vec::with_capacity(size_hint.saturating_add(1).min(hard_cap).min(reachable));
    loop {
        if out.len() > limit {
            return Err(InflateError::TooLarge { limit });
        }
        if out.len() == out.capacity() {
            let room = out.capacity().max(4096).min(hard_cap - out.len());
            out.reserve_exact(room);
        }
        let consumed = usize::try_from(inflater.total_in()).unwrap_or(usize::MAX);
        let rest = input.get(consumed..).unwrap_or_default();
        let (in_before, out_before) = (inflater.total_in(), inflater.total_out());
        let status = inflater
            .decompress_vec(rest, &mut out, FlushDecompress::None)
            .map_err(|err| InflateError::Corrupt {
                consumed: inflater.total_in(),
                message: err.to_string(),
            })?;
        let progressed = inflater.total_in() != in_before || inflater.total_out() != out_before;
        match status {
            Status::StreamEnd => {
                if out.len() > limit {
                    return Err(InflateError::TooLarge { limit });
                }
                let used = usize::try_from(inflater.total_in()).unwrap_or(usize::MAX);
                return Ok(Inflated {
                    data: out,
                    finished: true,
                    trailing: input.len().saturating_sub(used),
                });
            }
            Status::Ok | Status::BufError if progressed => {}
            // No progress because the output is full: grow it on the next turn.
            Status::Ok | Status::BufError if out.len() == out.capacity() => {}
            Status::Ok | Status::BufError => {
                let remaining = input.len().saturating_sub(consumed);
                if remaining > 0 {
                    return Err(InflateError::Stalled { remaining });
                }
                // All input consumed and nothing more comes out: the end of an unfinished stream.
                return Ok(Inflated {
                    data: out,
                    finished: false,
                    trailing: 0,
                });
            }
        }
    }
}

/// Compresses `data` into a zlib stream in the client's form: it ends in a sync flush and is never
/// finished. Levels above 9 act as 9.
pub fn deflate_unfinished(data: &[u8], level: u32) -> Result<Vec<u8>, CompressError> {
    let mut compressor = Compress::new(Compression::new(level.min(9)), true);
    let mut out = Vec::with_capacity(data.len() / 4 + 64);
    loop {
        if out.len() == out.capacity() {
            out.reserve(out.capacity().max(4096));
        }
        let consumed = usize::try_from(compressor.total_in()).unwrap_or(usize::MAX);
        let rest = data.get(consumed..).unwrap_or_default();
        compressor.compress_vec(rest, &mut out, FlushCompress::Sync)?;
        // Done once every input byte is in and the flush stopped with room to spare.
        if usize::try_from(compressor.total_in()) == Ok(data.len()) && out.len() < out.capacity() {
            return Ok(out);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A zlib stream ending in a sync flush, never finished: the layout of every `.tfa` and v5 body.
    pub(crate) fn sync_flushed(data: &[u8], level: u32) -> Vec<u8> {
        let out = deflate_unfinished(data, level).expect("compress");
        assert!(
            out.ends_with(&[0x00, 0x00, 0xFF, 0xFF]),
            "sync-flush marker"
        );
        out
    }

    fn sample(len: usize) -> Vec<u8> {
        (0..len).map(|i| ((i * 7 + i / 13) % 251) as u8).collect()
    }

    #[test]
    fn unfinished_stream_decodes_in_full() {
        for len in [0, 1, 4, 1000, 70_000, 300_001] {
            let data = sample(len);
            for level in [0, 1, 6, 9] {
                let stream = sync_flushed(&data, level);
                let inflated = inflate_zlib(&stream, 16, usize::MAX).expect("inflate");
                assert_eq!(inflated.data, data, "len {len} level {level}");
                assert!(!inflated.finished);
                assert_eq!(inflated.trailing, 0);
            }
        }
    }

    #[test]
    fn finished_stream_is_accepted() {
        use std::io::Write;
        let data = sample(10_000);
        let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(&data).expect("write");
        let mut stream = enc.finish().expect("finish");
        stream.extend_from_slice(b"junk");
        let inflated = inflate_zlib(&stream, 0, usize::MAX).expect("inflate");
        assert_eq!(inflated.data, data);
        assert!(inflated.finished);
        assert_eq!(inflated.trailing, 4);
    }

    #[test]
    fn limit_and_corruption() {
        let data = sample(5000);
        let stream = sync_flushed(&data, 6);
        assert_eq!(
            inflate_zlib(&stream, 0, 5000).map(|i| i.data.len()),
            Ok(5000)
        );
        assert_eq!(
            inflate_zlib(&stream, 0, 4999),
            Err(InflateError::TooLarge { limit: 4999 })
        );
        assert!(matches!(
            inflate_zlib(&[0x78, 0x01, 0xFF, 0xFF, 0xFF], 0, 100),
            Err(InflateError::Corrupt { .. })
        ));
        assert!(matches!(
            inflate_zlib(&[0x12, 0x34], 0, 100),
            Err(InflateError::Corrupt { .. })
        ));
        // A truncated stream yields a prefix; containers catch it with their length checks.
        let cut = inflate_zlib(&stream[..stream.len() / 2], 0, usize::MAX).expect("prefix");
        assert!(cut.data.len() < data.len());
        assert_eq!(cut.data, data[..cut.data.len()]);
    }

    #[test]
    fn untrusted_size_hints_do_not_drive_the_allocation() {
        // An index record can claim an offset near 4 GiB; the hint used to be reserved as is,
        // which panicked ("capacity overflow") or tried to allocate gigabytes.
        let data = sample(3000);
        let stream = sync_flushed(&data, 9);
        for hint in [usize::MAX, usize::MAX / 2, 8 << 30] {
            let inflated = inflate_zlib(&stream, hint, usize::MAX).expect("inflate");
            assert_eq!(inflated.data, data);
            assert!(inflated.data.capacity() <= stream.len() * MAX_RATIO + 64);
        }
        // An accurate hint still gives one allocation of the right size.
        let exact = inflate_zlib(&stream, data.len(), usize::MAX).expect("inflate");
        assert_eq!(exact.data.capacity(), data.len() + 1);
        // A stream near the maximum ratio still decodes in full, growing from a hint of 0.
        let zeros = vec![0u8; 1 << 20];
        let stream = sync_flushed(&zeros, 9);
        let inflated = inflate_zlib(&stream, 0, usize::MAX).expect("inflate");
        assert_eq!(inflated.data, zeros);
    }
}
