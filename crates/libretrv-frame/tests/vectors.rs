//! Known-answer tests from `secrets/framing-p1-vectors.yaml` (git-ignored; skipped when absent).
//!
//! Follows the file's `meta.conventions` and p1-frame-layer.md section 6: decoding the wire
//! bytes must give each frame's messages, and padding plus encrypting each payload from the
//! carried register must give the wire bytes. Compressed payloads come from Python's zlib, so
//! flag-1 frames are encoded from the given zlib bytes (`seal_precompressed`) instead of from
//! flate2's output.

mod support;

use bytes::BytesMut;
use libretrv_frame::{
    Flag, FrameConfig, FrameDecoder, FrameSplitter, FramingKeys, RecvDirection, Role,
    SendDirection, pad16,
};
use support::{SecretKeys, Vector, VectorFile, assert_bytes_eq, hex, load_keys, load_vectors};
use tokio_util::codec::Decoder;

const ALL_VECTORS: [&str; 9] = [
    "p1_selftest_kat",
    "c2s_first_frame_flag0_29_bytes",
    "c2s_first_frame_flag0_9_bytes",
    "c2s_first_frame_flag0_aligned_16_bytes",
    "c2s_first_frame_flag0_empty",
    "c2s_as_session_p1_exact",
    "s2c_session_flag0_and_continuous_deflate",
    "s2c_stored_block_flag1",
    "info_unaligned_cfb_semantics",
];

fn load(test: &str) -> Option<(SecretKeys, VectorFile)> {
    Some((load_keys(test)?, load_vectors(test)?))
}

fn framing(keys: &SecretKeys) -> FramingKeys {
    FramingKeys::new(keys.key, keys.iv)
}

/// The receiving role for a vector's direction.
fn receiver(vector: &Vector) -> Role {
    match vector.direction.as_deref() {
        Some("client_to_server") => Role::Server,
        Some("server_to_client") => Role::Client,
        other => panic!("{}: unexpected direction {other:?}", vector.name),
    }
}

fn sender(vector: &Vector) -> Role {
    match receiver(vector) {
        Role::Server => Role::Client,
        Role::Client => Role::Server,
    }
}

fn frame_vectors(file: &VectorFile) -> impl Iterator<Item = &Vector> {
    file.vectors
        .iter()
        .filter(|vector| !vector.frames.is_empty())
}

/// What a frame's payload must decode to.
fn expected_payload(vector: &Vector, index: usize) -> Vec<u8> {
    let frame = &vector.frames[index];
    let messages: Vec<u8> = frame.messages_hex.iter().flat_map(|m| hex(m)).collect();
    if frame.flag == 1 && !frame.payload_hex.is_empty() {
        let inflated = hex(frame
            .inflated_hex
            .as_deref()
            .expect("flag-1 frames list inflated_hex"));
        assert_bytes_eq(
            &format!("{} frame {index}: inflated", vector.name),
            &messages,
            &inflated,
        );
    }
    messages
}

#[test]
fn file_lists_every_vector() {
    let Some((_, file)) = load("file_lists_every_vector") else {
        return;
    };
    for name in ALL_VECTORS {
        file.vector(name);
    }
}

#[test]
fn vectors_are_self_consistent() {
    let Some((_, file)) = load("vectors_are_self_consistent") else {
        return;
    };
    for vector in frame_vectors(&file) {
        let mut previous_ciphertext: Option<Vec<u8>> = None;
        for (index, frame) in vector.frames.iter().enumerate() {
            let what = format!("{} frame {index}", vector.name);
            let payload = hex(&frame.payload_hex);
            let ciphertext = hex(&frame.ciphertext_hex);
            assert_bytes_eq(
                &format!("{what}: padded"),
                &pad16(&payload),
                &hex(&frame.padded_hex),
            );
            let mut wire = (ciphertext.len() as u32).to_le_bytes().to_vec();
            wire.push(frame.flag);
            wire.extend_from_slice(&ciphertext);
            assert_bytes_eq(&format!("{what}: wire"), &wire, &hex(&frame.wire_hex));
            match &previous_ciphertext {
                None => assert!(
                    frame.register_in == "iv",
                    "{what}: the first frame must start at the IV"
                ),
                Some(previous) => assert_bytes_eq(
                    &format!("{what}: register_in"),
                    &hex(&frame.register_in),
                    &previous[previous.len() - 16..],
                ),
            }
            if frame.flag == 0 {
                assert_bytes_eq(
                    &format!("{what}: messages"),
                    &expected_payload(vector, index),
                    &payload,
                );
            }
            previous_ciphertext = Some(ciphertext);
        }
    }
}

fn check_segments(vector: &Vector, segments: &[libretrv_frame::Segment]) {
    assert_eq!(segments.len(), vector.frames.len(), "{}", vector.name);
    for (index, (segment, frame)) in segments.iter().zip(&vector.frames).enumerate() {
        let what = format!("{} frame {index}", vector.name);
        assert_eq!(segment.flag.to_byte(), frame.flag, "{what}");
        assert_eq!(
            segment.body_len as usize,
            hex(&frame.ciphertext_hex).len(),
            "{what}"
        );
        assert!(
            segment.anomalies.is_empty(),
            "{what}: {:?}",
            segment.anomalies
        );
        assert_bytes_eq(&what, &segment.payload, &expected_payload(vector, index));
        // A flag-1 frame's unpadded body is its zlib bytes; flag-0 frames carry none.
        let zlib = if frame.flag == 1 {
            hex(&frame.payload_hex)
        } else {
            Vec::new()
        };
        assert_bytes_eq(&format!("{what}: compressed"), &segment.compressed, &zlib);
    }
}

#[test]
fn decode_every_frame_vector_strictly() {
    let Some((secret, file)) = load("decode_every_frame_vector_strictly") else {
        return;
    };
    let keys = framing(&secret);
    for vector in frame_vectors(&file) {
        let wire: Vec<u8> = vector
            .frames
            .iter()
            .flat_map(|f| hex(&f.wire_hex))
            .collect();

        // All at once, and one byte at a time, through the splitter.
        for piece in [wire.len(), 1] {
            let mut recv = RecvDirection::new(
                &keys,
                receiver(vector).recv_direction(),
                &FrameConfig::default(),
            );
            let mut splitter = FrameSplitter::new();
            let mut segments = Vec::new();
            for chunk in wire.chunks(piece) {
                splitter.push(chunk);
                while let Some(raw) = splitter.next_raw().unwrap() {
                    segments.push(recv.open(raw).unwrap());
                }
            }
            splitter.finish().unwrap();
            check_segments(vector, &segments);
        }

        // Through the tokio decoder.
        let recv = RecvDirection::new(
            &keys,
            receiver(vector).recv_direction(),
            &FrameConfig::default(),
        );
        let mut decoder = FrameDecoder::new(recv);
        let mut buf = BytesMut::from(&wire[..]);
        let mut segments = Vec::new();
        while let Some(segment) = decoder.decode_eof(&mut buf).unwrap() {
            segments.push(segment);
        }
        check_segments(vector, &segments);
    }
}

#[test]
fn encode_every_frame_vector() {
    let Some((secret, file)) = load("encode_every_frame_vector") else {
        return;
    };
    let keys = framing(&secret);
    for vector in frame_vectors(&file) {
        let mut send = SendDirection::new(
            &keys,
            sender(vector).send_direction(),
            &FrameConfig::default(),
        );
        for (index, frame) in vector.frames.iter().enumerate() {
            let what = format!("{} frame {index}", vector.name);
            let payload = hex(&frame.payload_hex);
            let want = hex(&frame.wire_hex);
            let flag = Flag::try_from(frame.flag).unwrap();
            let got = if payload.is_empty() {
                send.seal_empty(flag)
            } else if flag == Flag::Plain {
                send.seal(Flag::Plain, &payload).unwrap()
            } else {
                // The zlib bytes are given; flate2 would compress differently.
                send.seal_precompressed(&payload).unwrap()
            };
            assert_bytes_eq(&what, &got, &want);
        }
    }
}

#[test]
fn p1_selftest_through_the_public_api() {
    let Some((secret, file)) = load("p1_selftest_through_the_public_api") else {
        return;
    };
    let vector = file.vector("p1_selftest_kat");
    let kat = vector.selftest.as_ref().expect("selftest block");
    let nonce: [u8; 16] = hex(&kat.nonce_hex).try_into().unwrap();
    let plain = hex(&kat.plain_hex);
    let expect = hex(&kat.expect_hex);

    // The reconstruction: nonce and expected output are ciphertext blocks 1 and 2 of the
    // first client-to-server frame.
    let ciphertext = hex(&vector.frames[0].ciphertext_hex);
    assert_bytes_eq("nonce", &nonce, &ciphertext[..16]);
    assert_bytes_eq("expect", &expect, &ciphertext[16..32]);

    // CFB128 continues from the previous ciphertext block, so a direction whose IV is the
    // nonce encrypts block 2 alone. The block is 13 message bytes plus padding 00 00 03.
    assert_eq!(&plain[13..], &[0, 0, 3]);
    let keys = FramingKeys::new(secret.key, nonce);
    let mut send = SendDirection::new(
        &keys,
        Role::Client.send_direction(),
        &FrameConfig::default(),
    );
    let wire = send.seal(Flag::Plain, &plain[..13]).unwrap();
    assert_eq!(&wire[..5], &[16, 0, 0, 0, 0]);
    assert_bytes_eq("selftest", &wire[5..], &expect);
}

#[test]
fn every_server_frame_resyncs_from_the_previous_ciphertext() {
    let Some((secret, file)) = load("every_server_frame_resyncs_from_the_previous_ciphertext")
    else {
        return;
    };
    let keys = framing(&secret);
    for vector in frame_vectors(&file) {
        for (index, frame) in vector.frames.iter().enumerate().skip(1) {
            // Only plain frames: a deflated chunk needs the stream from the start.
            if frame.flag != 0 {
                continue;
            }
            let register: [u8; 16] = hex(&frame.register_in).try_into().unwrap();
            let mut recv = RecvDirection::resync(
                &keys,
                receiver(vector).recv_direction(),
                register,
                &FrameConfig::default(),
            );
            let mut splitter = FrameSplitter::new();
            splitter.push(&hex(&frame.wire_hex));
            let segment = recv.open(splitter.next_raw().unwrap().unwrap()).unwrap();
            assert_bytes_eq(
                &format!("{} frame {index}", vector.name),
                &segment.payload,
                &expected_payload(vector, index),
            );
        }
    }
}
