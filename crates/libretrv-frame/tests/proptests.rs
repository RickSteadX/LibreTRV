//! Property tests: random payload sequences under random keys, random stream cuts, and
//! lenient decoding of arbitrary frames.

use bytes::Bytes;
use flate2::{Compress, Compression, FlushCompress};
use libretrv_frame::{
    BLOCK, ConnectionCrypto, Flag, FrameConfig, FrameError, FrameSplitter, FramingKeys, HEADER_LEN,
    RecvDirection, Role, Segment, SendDirection, Strictness, pad16, unpad16_strict,
};
use proptest::collection::vec;
use proptest::prelude::*;
use proptest::sample::Index;

#[derive(Debug, Clone)]
enum Item {
    Frame(Flag, Vec<u8>),
    EmptyLead(Flag),
}

fn flag() -> impl Strategy<Value = Flag> {
    prop_oneof![Just(Flag::Plain), Just(Flag::Deflated)]
}

fn payload() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        vec(any::<u8>(), 0..1500),
        // Compressible: few distinct bytes, long runs.
        vec(0u8..4, 0..4000),
        // Repeats of a short pattern, so later frames back-reference earlier ones.
        (vec(any::<u8>(), 1..40), 1usize..80).prop_map(|(unit, n)| unit.repeat(n)),
    ]
}

fn item() -> impl Strategy<Value = Item> {
    prop_oneof![
        4 => (flag(), payload()).prop_map(|(flag, payload)| Item::Frame(flag, payload)),
        1 => flag().prop_map(Item::EmptyLead),
    ]
}

fn role() -> impl Strategy<Value = Role> {
    prop_oneof![Just(Role::Client), Just(Role::Server)]
}

/// One zlib stream holding `payloads` as consecutive sync-flushed chunks, compressed outside
/// this crate.
fn zlib_stream(level: u32, payloads: &[Vec<u8>]) -> Vec<u8> {
    let mut compress = Compress::new(Compression::new(level), true);
    let mut stream = Vec::new();
    for payload in payloads {
        stream.reserve(2 * payload.len() + 64);
        compress
            .compress_vec(payload, &mut stream, FlushCompress::Sync)
            .unwrap();
    }
    stream
}

/// `data` cut at the given points (in any order, repeats allowed, so pieces may be empty).
fn cut<'a>(data: &'a [u8], points: &[Index]) -> Vec<&'a [u8]> {
    let mut at: Vec<usize> = points.iter().map(|p| p.index(data.len() + 1)).collect();
    at.push(0);
    at.push(data.len());
    at.sort_unstable();
    at.windows(2).map(|w| &data[w[0]..w[1]]).collect()
}

/// Seals each piece as the next flag-1 frame and opens it on the other side, in wire order.
fn send_chunks(
    send: &mut SendDirection,
    recv: &mut RecvDirection,
    pieces: &[&[u8]],
) -> Vec<Result<Segment, FrameError>> {
    let mut splitter = FrameSplitter::new();
    let mut out = Vec::new();
    for piece in pieces {
        splitter.push(&send.seal_precompressed(piece).unwrap());
        let raw = splitter.next_raw().unwrap().unwrap();
        out.push(recv.open(raw));
    }
    out
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn sealed_frames_open_to_the_same_payloads(
        key in any::<[u8; 16]>(),
        iv in any::<[u8; 16]>(),
        level in 0u32..=9,
        sender in role(),
        items in vec(item(), 0..16),
        cuts in vec(1usize..200, 1..32),
    ) {
        let keys = FramingKeys::new(key, iv);
        let config = FrameConfig { deflate_level: level, ..FrameConfig::default() };
        let receiver = if sender == Role::Client { Role::Server } else { Role::Client };
        let mut send = ConnectionCrypto::with_config(&keys, sender, &config).send;
        let mut recv = ConnectionCrypto::with_config(&keys, receiver, &config).recv;

        let mut wire = Vec::new();
        for item in &items {
            let frame = match item {
                Item::Frame(flag, payload) => send.seal(*flag, payload).unwrap(),
                Item::EmptyLead(flag) => send.seal_empty(*flag),
            };
            let body_len = frame.len() - HEADER_LEN;
            prop_assert_eq!(u32::from_le_bytes(frame[..4].try_into().unwrap()) as usize, body_len);
            prop_assert!(body_len >= BLOCK && body_len.is_multiple_of(BLOCK));
            wire.extend_from_slice(&frame);
        }

        // Feed the stream in pieces of the generated sizes, cycling through them.
        let mut splitter = FrameSplitter::new();
        let mut segments = Vec::new();
        let mut rest = &wire[..];
        for &cut in cuts.iter().cycle() {
            if rest.is_empty() {
                break;
            }
            let (piece, tail) = rest.split_at(cut.min(rest.len()));
            rest = tail;
            splitter.push(piece);
            while let Some(raw) = splitter.next_raw().unwrap() {
                segments.push(recv.open(raw).unwrap());
            }
        }
        splitter.finish().unwrap();

        prop_assert_eq!(segments.len(), items.len());
        for (segment, item) in segments.iter().zip(&items) {
            let (flag, payload): (Flag, &[u8]) = match item {
                Item::Frame(flag, payload) => (*flag, payload),
                Item::EmptyLead(flag) => (*flag, &[]),
            };
            prop_assert_eq!(segment.flag, flag);
            prop_assert_eq!(&segment.payload, &Bytes::copy_from_slice(payload));
            prop_assert!(segment.anomalies.is_empty());
        }
    }

    #[test]
    fn a_zlib_stream_decodes_wherever_frames_cut_it(
        key in any::<[u8; 16]>(),
        iv in any::<[u8; 16]>(),
        level in 0u32..=9,
        payloads in vec(payload(), 1..6),
        points in vec(any::<Index>(), 0..12),
    ) {
        // The receiver keeps one inflater per direction: chunk boundaries, even inside the
        // zlib header or a block, and empty pieces do not change what comes out.
        let stream = zlib_stream(level, &payloads);
        let pieces = cut(&stream, &points);
        let keys = FramingKeys::new(key, iv);
        let mut send = ConnectionCrypto::new(&keys, Role::Server).send;
        let mut recv = ConnectionCrypto::new(&keys, Role::Client).recv;
        let mut inflated = Vec::new();
        for (segment, piece) in send_chunks(&mut send, &mut recv, &pieces).into_iter().zip(&pieces) {
            let segment = segment.unwrap();
            prop_assert_eq!(segment.flag, Flag::Deflated);
            prop_assert_eq!(&segment.compressed[..], *piece);
            prop_assert!(segment.anomalies.is_empty());
            inflated.extend_from_slice(&segment.payload);
        }
        prop_assert_eq!(inflated, payloads.concat());
    }

    #[test]
    fn corrupted_zlib_streams_never_panic(
        key in any::<[u8; 16]>(),
        iv in any::<[u8; 16]>(),
        payloads in vec(payload(), 1..6),
        flips in vec((any::<Index>(), 1u8..=255), 1..6),
        points in vec(any::<Index>(), 0..8),
        max_inflated_len in 0usize..20_000,
        lenient in any::<bool>(),
    ) {
        let mut stream = zlib_stream(6, &payloads);
        for (at, mask) in &flips {
            let at = at.index(stream.len());
            stream[at] ^= mask;
        }
        let pieces = cut(&stream, &points);
        let strictness = if lenient { Strictness::Lenient } else { Strictness::Strict };
        let config = FrameConfig { strictness, max_inflated_len, ..FrameConfig::default() };
        let keys = FramingKeys::new(key, iv);
        let mut send = ConnectionCrypto::new(&keys, Role::Client).send;
        let mut recv = ConnectionCrypto::with_config(&keys, Role::Server, &config).recv;
        let mut failed = false;
        for result in send_chunks(&mut send, &mut recv, &pieces) {
            match result {
                Ok(segment) => {
                    prop_assert!(!failed, "a strict direction opened a frame after an error");
                    prop_assert!(segment.payload.len() <= max_inflated_len);
                }
                Err(error) => {
                    prop_assert!(!lenient, "lenient mode failed: {}", error);
                    if failed {
                        prop_assert!(matches!(error, FrameError::Poisoned), "{}", error);
                    }
                    failed = true;
                }
            }
        }
    }

    #[test]
    fn pad_unpad_round_trip(payload in vec(any::<u8>(), 0..100)) {
        let padded = pad16(&payload);
        prop_assert_eq!(padded.len() % BLOCK, 0);
        prop_assert!(padded.len() > payload.len() && padded.len() <= payload.len() + BLOCK);
        prop_assert_eq!(unpad16_strict(&padded).unwrap(), &payload[..]);
    }

    #[test]
    fn arbitrary_frames_never_panic(
        key in any::<[u8; 16]>(),
        iv in any::<[u8; 16]>(),
        frames in vec((any::<u8>(), vec(any::<u8>(), 0..80)), 0..12),
        max_inflated_len in 0usize..2000,
    ) {
        let keys = FramingKeys::new(key, iv);
        let mut wire = Vec::new();
        for (flag, body) in &frames {
            wire.extend_from_slice(&(body.len() as u32).to_le_bytes());
            wire.push(*flag % 4);
            wire.extend_from_slice(body);
        }
        for lenient in [false, true] {
            let config = FrameConfig {
                max_inflated_len,
                ..if lenient { FrameConfig::lenient() } else { FrameConfig::default() }
            };
            let mut recv = ConnectionCrypto::with_config(&keys, Role::Server, &config).recv;
            let mut splitter = FrameSplitter::new();
            splitter.push(&wire);
            let mut opened = 0;
            while let Some(raw) = splitter.next_raw().unwrap() {
                let body_len = raw.header.body_len;
                match recv.open(raw) {
                    Ok(segment) => {
                        prop_assert_eq!(segment.body_len, body_len);
                        prop_assert!(segment.payload.len() <= max_inflated_len.max(body_len as usize));
                    }
                    Err(error) => prop_assert!(!lenient, "lenient mode failed: {}", error),
                }
                opened += 1;
            }
            prop_assert_eq!(opened, frames.len());
        }
    }
}
