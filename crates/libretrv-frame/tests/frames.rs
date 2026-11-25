//! Behaviour of the sans-IO frame layer with synthetic keys (no secrets needed).

use bytes::Bytes;
use flate2::{Compress, Compression, FlushCompress};
use libretrv_frame::{
    Anomaly, BLOCK, ConnectionCrypto, Direction, Flag, FrameConfig, FrameError, FrameSplitter,
    FramingKeys, HEADER_LEN, InflateErrorKind, PaddingError, RawFrame, RawHeader, RecvDirection,
    Role, Segment, SendDirection, Strictness,
};

fn keys() -> FramingKeys {
    FramingKeys::new(
        core::array::from_fn(|i| (i as u8).wrapping_mul(37).wrapping_add(11)),
        core::array::from_fn(|i| (i as u8).wrapping_mul(101).wrapping_add(3)),
    )
}

fn text(len: usize, seed: u32) -> Vec<u8> {
    let mut state = seed;
    (0..len)
        .map(|_| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (state >> 16) as u8
        })
        .collect()
}

fn lenient() -> FrameConfig {
    FrameConfig::lenient()
}

fn strict() -> FrameConfig {
    FrameConfig::default()
}

/// The client's sender and the server's receiver of one connection.
fn c2s(config: &FrameConfig) -> (SendDirection, RecvDirection) {
    let keys = keys();
    let client = ConnectionCrypto::with_config(&keys, Role::Client, config);
    let server = ConnectionCrypto::with_config(&keys, Role::Server, config);
    (client.send, server.recv)
}

/// Splits `wire` into frames and opens them in order.
fn open_all(recv: &mut RecvDirection, wire: &[u8]) -> Vec<Result<Segment, FrameError>> {
    let mut splitter = FrameSplitter::new();
    splitter.push(wire);
    let mut out = Vec::new();
    while let Some(raw) = splitter.next_raw().unwrap() {
        out.push(recv.open(raw));
    }
    assert_eq!(splitter.buffered(), 0);
    out
}

fn open_one(recv: &mut RecvDirection, wire: &[u8]) -> Result<Segment, FrameError> {
    let mut results = open_all(recv, wire);
    assert_eq!(results.len(), 1);
    results.remove(0)
}

/// A frame whose body is `chunk` sealed as plain, with its flag byte replaced: encryption does
/// not depend on the flag, so this crafts deflated or unknown-flag frames with any content.
fn craft(send: &mut SendDirection, flag: u8, chunk: &[u8]) -> Vec<u8> {
    let mut wire = send.seal(Flag::Plain, chunk).unwrap().to_vec();
    wire[4] = flag;
    wire
}

fn body(wire: &[u8]) -> &[u8] {
    &wire[HEADER_LEN..]
}

#[test]
fn plain_and_deflated_round_trip_in_both_roles() {
    let keys = keys();
    for role in [Role::Client, Role::Server] {
        let mut me = ConnectionCrypto::new(&keys, role);
        let peer_role = if role == Role::Client {
            Role::Server
        } else {
            Role::Client
        };
        let mut peer = ConnectionCrypto::new(&keys, peer_role);
        assert_eq!(me.send.direction(), peer.recv.direction());
        let payloads = [
            (Flag::Plain, text(29, 1)),
            (Flag::Deflated, text(500, 2)),
            (Flag::Plain, Vec::new()),
            (Flag::Deflated, b"hello hello hello hello".to_vec()),
            (Flag::Deflated, Vec::new()),
            (Flag::Plain, text(16, 3)),
        ];
        for (flag, payload) in &payloads {
            let wire = me.send.seal(*flag, payload).unwrap();
            let body_len = u32::from_le_bytes(wire[..4].try_into().unwrap());
            assert_eq!(body_len as usize, wire.len() - HEADER_LEN);
            assert!((body_len as usize).is_multiple_of(BLOCK) && body_len as usize >= BLOCK);
            assert_eq!(wire[4], flag.to_byte());
            let segment = open_one(&mut peer.recv, &wire).unwrap();
            assert_eq!(segment.flag, *flag);
            assert_eq!(segment.payload, Bytes::from(payload.clone()));
            assert_eq!(segment.body_len, body_len);
            assert!(segment.anomalies.is_empty());
        }
    }
}

#[test]
fn plain_frames_follow_the_padding_rule() {
    let (mut send, _) = c2s(&strict());
    for (len, body_len) in [(0, 16), (1, 16), (15, 16), (16, 32), (29, 32), (32, 48)] {
        let wire = send.seal(Flag::Plain, &text(len, 9)).unwrap();
        assert_eq!(wire.len(), HEADER_LEN + body_len, "payload {len}");
    }
}

#[test]
fn register_carries_across_frames() {
    let config = strict();
    let (mut send, mut recv) = c2s(&config);
    let first = send.seal(Flag::Plain, &text(40, 4)).unwrap();
    let second = send.seal(Flag::Plain, &text(40, 5)).unwrap();
    assert!(open_one(&mut recv, &first).is_ok());
    assert_eq!(open_one(&mut recv, &second).unwrap().payload, text(40, 5));

    // CFB128 continues from the previous ciphertext block: a direction resynced to the last
    // 16 ciphertext bytes of the first frame opens the second one on its own.
    let register: [u8; 16] = first[first.len() - 16..].try_into().unwrap();
    let mut joined = RecvDirection::resync(&keys(), Direction::ClientToServer, register, &config);
    assert_eq!(open_one(&mut joined, &second).unwrap().payload, text(40, 5));

    // The same payload sealed twice gives different ciphertext: nothing resets per frame.
    let again = send.seal(Flag::Plain, &text(40, 5)).unwrap();
    assert_ne!(body(&again), body(&second));
}

#[test]
fn frames_out_of_order_do_not_decode() {
    // CFB decrypts each block from the previous ciphertext block, so a frame opened with the
    // wrong register loses exactly its first block; padding in a later block still checks out.
    let (mut send, _) = c2s(&strict());
    let wires: Vec<Bytes> = (0..3)
        .map(|i| send.seal(Flag::Plain, &text(45, 10 + i)).unwrap())
        .collect();
    for order in [[1, 0, 2], [0, 2, 1], [2, 1, 0]] {
        let (_, mut recv) = c2s(&strict());
        for (position, &i) in order.iter().enumerate() {
            let segment = open_one(&mut recv, &wires[i]).unwrap();
            let want = text(45, 10 + i as u32);
            // Frame i was sealed after frame i - 1 (or first, from the IV).
            let in_place = if position == 0 {
                i == 0
            } else {
                order[position - 1] + 1 == i
            };
            if in_place {
                assert_eq!(segment.payload, want, "order {order:?}, frame {i}");
            } else {
                assert_ne!(
                    segment.payload[..16],
                    want[..16],
                    "order {order:?}, frame {i}"
                );
                assert_eq!(
                    segment.payload[16..],
                    want[16..],
                    "order {order:?}, frame {i}"
                );
            }
        }
    }

    // A one-block frame carries its padding in the garbled block: strict mode refuses it.
    let (mut send, _) = c2s(&strict());
    let short: Vec<Bytes> = (0..2)
        .map(|i| send.seal(Flag::Plain, &text(9, 20 + i)).unwrap())
        .collect();
    let (_, mut recv) = c2s(&strict());
    assert!(matches!(
        open_one(&mut recv, &short[1]),
        Err(FrameError::Padding { body_len: 16, .. })
    ));
}

#[test]
fn directions_are_independent() {
    let keys = keys();
    let mut client = ConnectionCrypto::new(&keys, Role::Client);
    let mut server = ConnectionCrypto::new(&keys, Role::Server);
    assert_eq!(client.send.direction(), Direction::ClientToServer);
    assert_eq!(server.send.direction(), Direction::ServerToClient);

    // Both directions start from the same key and IV: equal first frames, equal bytes.
    let hello = text(30, 20);
    let up = client.send.seal(Flag::Plain, &hello).unwrap();
    let down = server.send.seal(Flag::Plain, &hello).unwrap();
    assert_eq!(up, down);

    // Interleaving traffic in one direction does not disturb the other.
    let mut up_wire = up.to_vec();
    let mut down_wire = down.to_vec();
    for i in 0..5u32 {
        up_wire.extend_from_slice(&client.send.seal(Flag::Deflated, &text(200, i)).unwrap());
        down_wire.extend_from_slice(
            &server
                .send
                .seal(Flag::Deflated, &text(300, 100 + i))
                .unwrap(),
        );
        down_wire.extend_from_slice(&server.send.seal(Flag::Plain, &text(10, 200 + i)).unwrap());
    }
    let at_server: Vec<_> = open_all(&mut server.recv, &up_wire)
        .into_iter()
        .map(|r| r.unwrap().payload)
        .collect();
    let at_client: Vec<_> = open_all(&mut client.recv, &down_wire)
        .into_iter()
        .map(|r| r.unwrap().payload)
        .collect();
    assert_eq!(at_server.len(), 6);
    assert_eq!(at_client.len(), 11);
    assert_eq!(at_server[0], hello);
    assert_eq!(at_client[0], hello);
    for i in 0..5usize {
        assert_eq!(at_server[1 + i], text(200, i as u32));
        assert_eq!(at_client[1 + 2 * i], text(300, 100 + i as u32));
        assert_eq!(at_client[2 + 2 * i], text(10, 200 + i as u32));
    }
}

#[test]
fn zlib_history_crosses_frames() {
    let config = strict();
    let (mut send, mut recv) = c2s(&config);
    let message = text(1000, 30);
    let first = send.seal(Flag::Deflated, &message).unwrap();
    let second = send.seal(Flag::Deflated, &message).unwrap();
    assert!(body(&first).len() >= 1000, "random text does not compress");
    assert!(
        body(&second).len() <= 32,
        "the repeat is a few back-references"
    );
    assert_eq!(open_one(&mut recv, &first).unwrap().payload, message);
    assert_eq!(open_one(&mut recv, &second).unwrap().payload, message);

    // A direction joined at the second frame decrypts it but cannot inflate it: the chunk has
    // no zlib header and refers to history it never saw.
    let register: [u8; 16] = first[first.len() - 16..].try_into().unwrap();
    let mut joined = RecvDirection::resync(&keys(), Direction::ClientToServer, register, &config);
    assert!(matches!(
        open_one(&mut joined, &second),
        Err(FrameError::Inflate {
            kind: InflateErrorKind::Corrupt,
            ..
        })
    ));
    let mut joined =
        RecvDirection::resync(&keys(), Direction::ClientToServer, register, &lenient());
    let segment = open_one(&mut joined, &second).unwrap();
    assert_ne!(segment.payload, message);
    assert!(matches!(
        segment.anomalies[..],
        [Anomaly::InflateFailed {
            kind: InflateErrorKind::Corrupt,
            ..
        }]
    ));
}

#[test]
fn empty_leads_leave_the_zlib_stream_alone() {
    let (mut send, mut recv) = c2s(&strict());
    let a = text(700, 40);
    let b = text(30, 41);
    let mut wire = Vec::new();
    let mut expected: Vec<(Flag, Vec<u8>)> = Vec::new();
    let mut push = |wire_bytes: Bytes, flag: Flag, payload: &[u8]| {
        wire.extend_from_slice(&wire_bytes);
        expected.push((flag, payload.to_vec()));
    };
    // A flag-1 lead before the stream has started, then P1's login pair and raw pair.
    push(send.seal_empty(Flag::Deflated), Flag::Deflated, b"");
    push(send.seal_empty(Flag::Plain), Flag::Plain, b"");
    push(send.seal(Flag::Deflated, &a).unwrap(), Flag::Deflated, &a);
    push(send.seal_empty(Flag::Deflated), Flag::Deflated, b"");
    push(send.seal(Flag::Plain, &b).unwrap(), Flag::Plain, &b);
    push(send.seal_empty(Flag::Deflated), Flag::Deflated, b"");
    push(send.seal_empty(Flag::Deflated), Flag::Deflated, b"");
    // Back-references into `a` still resolve after the leads.
    let repeat = send.seal(Flag::Deflated, &a).unwrap();
    assert!(
        body(&repeat).len() <= 32,
        "a repeat compresses to back-references"
    );
    push(repeat, Flag::Deflated, &a);
    push(send.seal_empty(Flag::Plain), Flag::Plain, b"");
    push(send.seal(Flag::Deflated, &b).unwrap(), Flag::Deflated, &b);

    let segments: Vec<_> = open_all(&mut recv, &wire)
        .into_iter()
        .map(Result::unwrap)
        .collect();
    assert_eq!(segments.len(), expected.len());
    for (segment, (flag, payload)) in segments.iter().zip(&expected) {
        assert_eq!(segment.flag, *flag);
        assert_eq!(segment.payload, Bytes::from(payload.clone()));
        assert!(segment.anomalies.is_empty());
        if payload.is_empty() {
            assert_eq!(segment.body_len, 16);
        }
    }
}

#[test]
fn empty_lead_bytes_are_one_padding_block() {
    let (mut send, mut recv) = c2s(&strict());
    let lead = send.seal_empty(Flag::Deflated);
    assert_eq!(&lead[..HEADER_LEN], &[16, 0, 0, 0, 1]);
    // Same keystream as a plain frame with an empty payload from a fresh direction.
    let (mut other, _) = c2s(&strict());
    let plain = other.seal(Flag::Plain, &[]).unwrap();
    assert_eq!(body(&lead), body(&plain));
    assert_eq!(&plain[..HEADER_LEN], &[16, 0, 0, 0, 0]);
    let segment = open_one(&mut recv, &lead).unwrap();
    assert!(segment.payload.is_empty() && segment.anomalies.is_empty());
}

#[test]
fn zero_length_body_is_an_anomaly_and_keeps_the_register() {
    for config in [strict(), lenient()] {
        let (mut send, mut recv) = c2s(&config);
        let mut wire = send.seal(Flag::Plain, b"before").unwrap().to_vec();
        wire.extend_from_slice(&[0, 0, 0, 0, 0]);
        wire.extend_from_slice(&[0, 0, 0, 0, 1]);
        wire.extend_from_slice(&send.seal(Flag::Deflated, b"after").unwrap());
        let segments: Vec<_> = open_all(&mut recv, &wire)
            .into_iter()
            .map(Result::unwrap)
            .collect();
        assert_eq!(segments[0].payload, &b"before"[..]);
        for (segment, flag) in segments[1..3].iter().zip([Flag::Plain, Flag::Deflated]) {
            assert_eq!(segment.flag, flag);
            assert_eq!(segment.body_len, 0);
            assert!(segment.payload.is_empty());
            assert_eq!(segment.anomalies, [Anomaly::EmptyBody]);
        }
        assert_eq!(segments[3].payload, &b"after"[..]);
        assert!(segments[3].anomalies.is_empty());
    }
}

#[test]
fn unknown_flag() {
    let (mut send, mut recv) = c2s(&strict());
    let wire = craft(&mut send, 7, b"payload");
    assert!(matches!(
        open_one(&mut recv, &wire),
        Err(FrameError::BadFlag { value: 7 })
    ));
    assert!(recv.is_poisoned());

    let (mut send, mut recv) = c2s(&lenient());
    let wire = craft(&mut send, 0x80, b"payload");
    let segment = open_one(&mut recv, &wire).unwrap();
    assert_eq!(segment.flag, Flag::Plain);
    assert_eq!(segment.payload, &b"payload"[..]);
    assert_eq!(segment.anomalies, [Anomaly::UnknownFlag { value: 0x80 }]);
    let next = send.seal(Flag::Plain, b"next").unwrap();
    assert_eq!(open_one(&mut recv, &next).unwrap().payload, &b"next"[..]);
}

#[test]
fn misaligned_bodies() {
    // Two sealed frames (32 + 16 body bytes) re-cut into bodies of 20 and 28 bytes: the CFB
    // stream over the concatenated bodies is unchanged.
    let mut first = text(20, 50);
    first[19] = 0xaa; // never valid padding, so lenient mode keeps the 20-byte body whole
    let second = text(5, 51);
    let (mut send, _) = c2s(&strict());
    let mut stream = body(&send.seal(Flag::Plain, &first).unwrap()).to_vec();
    stream.extend_from_slice(body(&send.seal(Flag::Plain, &second).unwrap()));
    assert_eq!(stream.len(), 48);
    let mut wire = Vec::new();
    for part in [&stream[..20], &stream[20..]] {
        wire.extend_from_slice(&(part.len() as u32).to_le_bytes());
        wire.push(0);
        wire.extend_from_slice(part);
    }

    let (_, mut recv) = c2s(&strict());
    assert!(matches!(
        open_all(&mut recv, &wire)[0],
        Err(FrameError::Misaligned { body_len: 20 })
    ));

    let (_, mut recv) = c2s(&lenient());
    let segments: Vec<_> = open_all(&mut recv, &wire)
        .into_iter()
        .map(Result::unwrap)
        .collect();
    assert_eq!(segments[0].payload, first);
    assert_eq!(
        segments[0].anomalies,
        [
            Anomaly::Misaligned { body_len: 20 },
            Anomaly::BadPadding {
                reason: PaddingError::BadLength
            }
        ]
    );
    // Bytes 20..32 of the first padded body, then the second payload, unpadded.
    let mut tail = libretrv_frame::pad16(&first)[20..].to_vec();
    tail.extend_from_slice(&second);
    assert_eq!(segments[1].payload, tail);
    assert_eq!(
        segments[1].anomalies,
        [Anomaly::Misaligned { body_len: 28 }]
    );
}

#[test]
fn bad_padding() {
    for (flip_from_end, bit, reason) in [
        (1, 0x40, PaddingError::BadLength),   // pad length 3 becomes 0x43
        (1, 0x03, PaddingError::BadLength),   // pad length 3 becomes 0
        (2, 0x01, PaddingError::NonZeroFill), // a fill byte becomes 1
    ] {
        let (mut send, _) = c2s(&strict());
        let mut wire = send.seal(Flag::Plain, &text(13, 60)).unwrap().to_vec();
        let at = wire.len() - flip_from_end;
        // CFB: flipping a ciphertext bit flips the same plaintext bit of that block.
        wire[at] ^= bit;

        let (_, mut recv) = c2s(&strict());
        assert!(matches!(
            open_one(&mut recv, &wire),
            Err(FrameError::Padding { body_len: 16, reason: r }) if r == reason
        ));
        assert!(matches!(
            open_one(&mut recv, &wire),
            Err(FrameError::Poisoned)
        ));

        let (_, mut recv) = c2s(&lenient());
        let segment = open_one(&mut recv, &wire).unwrap();
        assert_eq!(segment.payload.len(), 16, "the whole body is kept");
        assert_eq!(&segment.payload[..13], &text(13, 60)[..]);
        assert_eq!(segment.anomalies, [Anomaly::BadPadding { reason }]);
    }
}

#[test]
fn inflate_errors() {
    let garbage = [0x12, 0x34, 0x56, 0x78];
    let (mut send, mut recv) = c2s(&strict());
    let wire = craft(&mut send, 1, &garbage);
    assert!(matches!(
        open_one(&mut recv, &wire),
        Err(FrameError::Inflate {
            kind: InflateErrorKind::Corrupt,
            input_len: 4,
            ..
        })
    ));
    assert!(matches!(
        open_one(&mut recv, &send.seal(Flag::Plain, b"x").unwrap()),
        Err(FrameError::Poisoned)
    ));

    // Lenient: recorded, the zlib stream stays broken, plain frames still decode.
    let (mut send, mut recv) = c2s(&lenient());
    let mut wire = craft(&mut send, 1, &garbage);
    wire.extend_from_slice(&send.seal(Flag::Deflated, b"compressed").unwrap());
    wire.extend_from_slice(&send.seal(Flag::Plain, b"plain").unwrap());
    let segments: Vec<_> = open_all(&mut recv, &wire)
        .into_iter()
        .map(Result::unwrap)
        .collect();
    assert!(segments[0].payload.is_empty());
    assert!(matches!(
        segments[0].anomalies[..],
        [Anomaly::InflateFailed {
            kind: InflateErrorKind::Corrupt,
            input_len: 4,
            ..
        }]
    ));
    assert!(segments[1].payload.is_empty());
    assert!(matches!(
        segments[1].anomalies[..],
        [Anomaly::InflateFailed {
            kind: InflateErrorKind::StreamBroken,
            consumed: 0,
            ..
        }]
    ));
    assert_eq!(segments[2].payload, &b"plain"[..]);
    assert!(segments[2].anomalies.is_empty());
}

#[test]
fn inflate_limit() {
    let config = FrameConfig {
        max_inflated_len: 1000,
        ..strict()
    };
    let zeros = vec![0u8; 5000];
    let (mut send, mut recv) = c2s(&config);
    let wire = send.seal(Flag::Deflated, &zeros).unwrap();
    assert!(matches!(
        open_one(&mut recv, &wire),
        Err(FrameError::InflateLimit { limit: 1000 })
    ));

    let config = FrameConfig {
        strictness: Strictness::Lenient,
        ..config
    };
    let (mut send, mut recv) = c2s(&config);
    let fits = send.seal(Flag::Deflated, &zeros[..1000]).unwrap();
    assert_eq!(open_one(&mut recv, &fits).unwrap().payload.len(), 1000);
    let wire = send.seal(Flag::Deflated, &zeros).unwrap();
    let segment = open_one(&mut recv, &wire).unwrap();
    assert_eq!(segment.payload, vec![0u8; 1000]);
    assert_eq!(segment.anomalies, [Anomaly::InflateLimit { limit: 1000 }]);
}

fn finished_stream(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 64);
    let mut compress = Compress::new(Compression::new(6), true);
    compress
        .compress_vec(data, &mut out, FlushCompress::Finish)
        .unwrap();
    out
}

/// Consecutive sync-flushed chunks of one zlib stream, compressed outside this crate.
fn sync_flushed(level: u32, payloads: &[&[u8]]) -> Vec<Vec<u8>> {
    let mut compress = Compress::new(Compression::new(level), true);
    payloads
        .iter()
        .map(|payload| {
            let mut out = Vec::with_capacity(2 * payload.len() + 64);
            compress
                .compress_vec(payload, &mut out, FlushCompress::Sync)
                .unwrap();
            out
        })
        .collect()
}

fn payloads_of(recv: &mut RecvDirection, wire: &[u8]) -> Vec<Vec<u8>> {
    open_all(recv, wire)
        .into_iter()
        .map(|segment| segment.unwrap().payload.to_vec())
        .collect()
}

#[test]
fn finished_zlib_stream() {
    let done = finished_stream(b"final words");
    let next_stream = finished_stream(b"new stream");

    let (mut send, mut recv) = c2s(&strict());
    let segment = open_one(&mut recv, &craft(&mut send, 1, &done)).unwrap();
    assert_eq!(segment.payload, &b"final words"[..]);
    assert_eq!(segment.anomalies, [Anomaly::ZlibStreamEnded]);
    assert!(matches!(
        open_one(&mut recv, &craft(&mut send, 1, &next_stream)),
        Err(FrameError::Inflate {
            kind: InflateErrorKind::AfterStreamEnd,
            consumed: 0,
            ..
        })
    ));

    // Trailing bytes in the same chunk: strict refuses them, lenient starts a new stream.
    let mut both = done.clone();
    both.extend_from_slice(&next_stream);
    let (mut send, mut recv) = c2s(&strict());
    assert!(matches!(
        open_one(&mut recv, &craft(&mut send, 1, &both)),
        Err(FrameError::Inflate {
            kind: InflateErrorKind::AfterStreamEnd,
            consumed,
            ..
        }) if consumed == done.len()
    ));

    let (mut send, mut recv) = c2s(&lenient());
    let segment = open_one(&mut recv, &craft(&mut send, 1, &both)).unwrap();
    assert_eq!(segment.payload, &b"final wordsnew stream"[..]);
    assert_eq!(
        segment.anomalies,
        [
            Anomaly::ZlibStreamEnded,
            Anomaly::DataAfterStreamEnd {
                bytes: next_stream.len()
            },
            Anomaly::ZlibStreamEnded
        ]
    );
    // A later frame after the end also starts over in lenient mode.
    let later = finished_stream(b"later");
    let segment = open_one(&mut recv, &craft(&mut send, 1, &later)).unwrap();
    assert_eq!(segment.payload, &b"later"[..]);
    assert_eq!(
        segment.anomalies,
        [
            Anomaly::DataAfterStreamEnd { bytes: later.len() },
            Anomaly::ZlibStreamEnded
        ]
    );
}

#[test]
fn lenient_restarts_are_bounded_per_frame() {
    // Many tiny finished streams in one chunk: header, empty final block, Adler-32 of nothing.
    let tiny = [0x78, 0x9c, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01];
    let chunk = tiny.repeat(5000);

    let (mut send, mut recv) = c2s(&strict());
    assert!(matches!(
        open_one(&mut recv, &craft(&mut send, 1, &chunk)),
        Err(FrameError::Inflate {
            kind: InflateErrorKind::AfterStreamEnd,
            consumed: 8,
            ..
        })
    ));

    // Lenient mode starts over a bounded number of times, then gives up on the rest.
    let (mut send, mut recv) = c2s(&lenient());
    let segment = open_one(&mut recv, &craft(&mut send, 1, &chunk)).unwrap();
    assert!(segment.payload.is_empty());
    let count =
        |wanted: fn(&Anomaly) -> bool| segment.anomalies.iter().filter(|a| wanted(a)).count();
    assert_eq!(count(|a| matches!(a, Anomaly::ZlibStreamEnded)), 9);
    assert_eq!(
        count(|a| matches!(a, Anomaly::DataAfterStreamEnd { .. })),
        8
    );
    assert!(matches!(
        segment.anomalies.last(),
        Some(Anomaly::InflateFailed {
            kind: InflateErrorKind::AfterStreamEnd,
            consumed: 72,
            input_len,
        }) if *input_len == chunk.len()
    ));
    assert_eq!(segment.anomalies.len(), 18);

    // The cap is per frame: the next frame starts a new stream again.
    let next = open_one(&mut recv, &craft(&mut send, 1, &finished_stream(b"next"))).unwrap();
    assert_eq!(next.payload, &b"next"[..]);
}

#[test]
fn relay_reseals_received_frames_byte_for_byte() {
    // A relay that opens each frame and seals it again from its own register reproduces the
    // wire bytes, compressed frames included, when it re-seals the compressed chunk instead of
    // recompressing the payload (p1-frame-layer.md section 7).
    let (mut send, mut recv) = c2s(&strict());
    let login = text(700, 90);
    let mut wire = Vec::new();
    for frame in [
        send.seal(Flag::Plain, &text(29, 91)).unwrap(),
        send.seal_empty(Flag::Plain),
        send.seal(Flag::Deflated, &login).unwrap(),
        send.seal_empty(Flag::Deflated),
        send.seal(Flag::Plain, &text(9, 92)).unwrap(),
        send.seal(Flag::Deflated, &login).unwrap(),
        send.seal(Flag::Deflated, &[]).unwrap(),
    ] {
        wire.extend_from_slice(&frame);
    }

    let segments: Vec<Segment> = open_all(&mut recv, &wire)
        .into_iter()
        .map(Result::unwrap)
        .collect();
    let compressed: Vec<usize> = segments.iter().map(|s| s.compressed.len()).collect();
    assert_eq!(
        compressed[..2],
        [0, 0],
        "plain frames and leads carry no chunk"
    );
    assert_eq!(
        compressed[3..5],
        [0, 0],
        "plain frames and leads carry no chunk"
    );
    let first = &segments[2].compressed;
    assert_eq!(
        first[..2],
        [0x78, 0x9c],
        "the first chunk holds the zlib header"
    );
    for segment in [&segments[2], &segments[5], &segments[6]] {
        assert!(segment.compressed.ends_with(&[0x00, 0x00, 0xff, 0xff]));
    }
    assert!(segments[5].compressed.len() <= 32, "back-references");

    let (mut relay, _) = c2s(&strict());
    let mut resealed = Vec::new();
    for segment in &segments {
        let frame = match segment.flag {
            Flag::Plain => relay.seal(Flag::Plain, &segment.payload).unwrap(),
            Flag::Deflated => relay.seal_precompressed(&segment.compressed).unwrap(),
        };
        resealed.extend_from_slice(&frame);
    }
    assert_eq!(resealed, wire);
}

#[test]
fn own_and_precompressed_chunks_do_not_mix() {
    let chunks = sync_flushed(1, &[b"first message", b"first message, again"]);
    assert_eq!(chunks[0][..2], [0x78, 0x01], "P1's zlib header");

    // Chunks compressed elsewhere go out unchanged; the own deflater would start a second
    // stream inside the same direction, so it is refused and nothing is sent.
    let (mut send, mut recv) = c2s(&strict());
    let mut wire = send.seal_precompressed(&chunks[0]).unwrap().to_vec();
    assert!(matches!(
        send.seal(Flag::Deflated, b"mine"),
        Err(FrameError::MixedZlibSources)
    ));
    wire.extend_from_slice(&send.seal(Flag::Plain, b"plain").unwrap());
    wire.extend_from_slice(&send.seal_empty(Flag::Deflated));
    wire.extend_from_slice(&send.seal_precompressed(&[]).unwrap());
    wire.extend_from_slice(&send.seal_precompressed(&chunks[1]).unwrap());
    assert_eq!(
        payloads_of(&mut recv, &wire),
        [
            &b"first message"[..],
            b"plain",
            b"",
            b"",
            b"first message, again"
        ]
    );

    // The other way round; an empty chunk adds nothing to the stream and is allowed.
    let (mut send, mut recv) = c2s(&strict());
    let mut wire = send.seal(Flag::Deflated, b"mine").unwrap().to_vec();
    assert!(matches!(
        send.seal_precompressed(&chunks[0]),
        Err(FrameError::MixedZlibSources)
    ));
    wire.extend_from_slice(&send.seal_precompressed(&[]).unwrap());
    wire.extend_from_slice(&send.seal(Flag::Deflated, b"mine again").unwrap());
    assert_eq!(
        payloads_of(&mut recv, &wire),
        [&b"mine"[..], b"", b"mine again"]
    );

    // The body limit applies to the padded chunk.
    let config = FrameConfig {
        max_body_len: 64,
        ..strict()
    };
    let (mut send, mut recv) = c2s(&config);
    assert!(matches!(
        send.seal_precompressed(&[0u8; 64]),
        Err(FrameError::PayloadTooLarge {
            payload_len: 64,
            max: 64
        })
    ));
    let wire = send.seal_precompressed(&chunks[0]).unwrap();
    assert_eq!(payloads_of(&mut recv, &wire), [b"first message"]);
}

#[test]
fn strict_errors_poison_the_direction() {
    let (mut send, mut recv) = c2s(&strict());
    let bad = craft(&mut send, 9, b"x");
    assert!(open_one(&mut recv, &bad).is_err());
    assert!(recv.is_poisoned());
    let good = send.seal(Flag::Plain, b"fine").unwrap();
    assert!(matches!(
        open_one(&mut recv, &good),
        Err(FrameError::Poisoned)
    ));
}

#[test]
fn length_mismatch_is_refused() {
    for config in [strict(), lenient()] {
        let (_, mut recv) = c2s(&config);
        let frame = RawFrame {
            header: RawHeader {
                body_len: 32,
                flag: 0,
            },
            body: Bytes::from_static(&[0u8; 16]),
            stream_offset: 0,
        };
        assert!(matches!(
            recv.open(frame),
            Err(FrameError::LengthMismatch {
                header: 32,
                actual: 16
            })
        ));
    }
}

#[test]
fn stream_fed_one_byte_at_a_time() {
    let (mut send, mut recv) = c2s(&strict());
    let payloads: Vec<(Flag, Vec<u8>)> = (0..12u32)
        .map(|i| {
            let flag = if i % 3 == 0 {
                Flag::Plain
            } else {
                Flag::Deflated
            };
            (flag, text((i as usize * 37) % 300, 70 + i))
        })
        .collect();
    let mut wire = Vec::new();
    let mut offsets = Vec::new();
    for (flag, payload) in &payloads {
        offsets.push(wire.len() as u64);
        wire.extend_from_slice(&send.seal(*flag, payload).unwrap());
    }

    let mut splitter = FrameSplitter::new();
    let mut seen = Vec::new();
    for (position, byte) in wire.iter().enumerate() {
        splitter.push(&[*byte]);
        while let Some(raw) = splitter.next_raw().unwrap() {
            // A frame is released exactly when its last byte arrives.
            assert_eq!(
                raw.stream_offset + raw.wire_len() as u64,
                position as u64 + 1
            );
            seen.push((raw.stream_offset, recv.open(raw).unwrap()));
        }
    }
    splitter.finish().unwrap();
    assert_eq!(seen.len(), payloads.len());
    for ((offset, segment), ((flag, payload), expected_offset)) in
        seen.iter().zip(payloads.iter().zip(&offsets))
    {
        assert_eq!(offset, expected_offset);
        assert_eq!(segment.flag, *flag);
        assert_eq!(segment.payload, Bytes::from(payload.clone()));
    }
}

#[test]
fn oversized_frames_are_refused() {
    let config = FrameConfig {
        max_body_len: 256,
        ..strict()
    };
    let (mut send, mut recv) = c2s(&config);
    assert_eq!(send.max_body_len(), 256);
    assert_eq!(recv.max_body_len(), 256);

    // 255 payload bytes pad to 256; 256 pad to 272.
    let fits = send.seal(Flag::Plain, &text(255, 80)).unwrap();
    assert!(matches!(
        send.seal(Flag::Plain, &text(256, 81)),
        Err(FrameError::PayloadTooLarge {
            payload_len: 256,
            max: 256
        })
    ));
    // Deflated payloads are judged by the worst-case chunk size before compressing, so a
    // refusal leaves the zlib stream in step with the peer, even for compressible data.
    assert!(matches!(
        send.seal(Flag::Deflated, &[0u8; 1000]),
        Err(FrameError::PayloadTooLarge {
            payload_len: 1000,
            max: 256
        })
    ));
    let small = send.seal(Flag::Deflated, b"small").unwrap();

    let mut splitter = FrameSplitter::with_max_body_len(recv.max_body_len());
    splitter.push(&fits);
    splitter.push(&small);
    for want in [&text(255, 80)[..], b"small"] {
        let raw = splitter.next_raw().unwrap().unwrap();
        assert_eq!(recv.open(raw).unwrap().payload, want);
    }
    splitter.push(&[0x10, 0x01, 0, 0, 0]);
    assert!(matches!(
        splitter.next_raw(),
        Err(FrameError::Oversized {
            body_len: 272,
            max: 256
        })
    ));
}

#[test]
fn debug_output_never_shows_payload_bytes() {
    let secret = b"<ticket>SECRET-TICKET</ticket>";
    let (mut send, mut recv) = c2s(&strict());
    let wire = send.seal(Flag::Plain, secret).unwrap();
    let mut splitter = FrameSplitter::new();
    splitter.push(&wire);
    let raw = splitter.next_raw().unwrap().unwrap();
    let raw_debug = format!("{raw:?}");
    let segment = recv.open(raw).unwrap();
    // A stored-block chunk keeps the secret readable inside `Segment::compressed`.
    let stored = sync_flushed(0, &[&secret[..]]).remove(0);
    let deflated = open_one(&mut recv, &send.seal_precompressed(&stored).unwrap()).unwrap();
    assert_eq!(deflated.payload, &secret[..]);
    let shown = format!(
        "{raw_debug} {segment:?} {deflated:?} {send:?} {recv:?} {:?} {:?} {:?}",
        keys(),
        libretrv_frame::OutFrame::plain(Bytes::from_static(secret)),
        libretrv_frame::OutFrame::precompressed(stored.clone()),
    );
    assert!(!shown.contains("SECRET"), "{shown}");
    assert!(!shown.contains("83, 69, 67"), "{shown}"); // "SEC" as decimal bytes
    assert!(shown.contains("payload_len: 30"), "{shown}");
    assert!(
        shown.contains(&format!("compressed_len: {}", stored.len())),
        "{shown}"
    );
}
