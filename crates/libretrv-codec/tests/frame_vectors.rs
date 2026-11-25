//! Cross-check with the frame-layer vectors in `secrets/framing-p1-vectors.yaml` (git-ignored; skipped when
//! absent). Only the synthetic plaintext messages (`messages_hex`) are read; the file's key-derived fields are
//! ignored and nothing from it is printed.

mod common;

use common::{p1, workspace};
use libretrv_codec::{RawMessage, decode};
use serde_norway::Value;

#[test]
fn vector_messages_round_trip() {
    let path = workspace().join("secrets/framing-p1-vectors.yaml");
    let Ok(text) = std::fs::read_to_string(&path) else {
        eprintln!("skipped: no secrets/framing-p1-vectors.yaml");
        return;
    };
    let doc: Value = serde_norway::from_str(&text).expect("vectors parse");
    let vectors = doc
        .get("vectors")
        .and_then(Value::as_sequence)
        .expect("vectors list");
    let mut checked = 0;
    for vector in vectors {
        let name = vector.get("name").and_then(Value::as_str).unwrap_or("?");
        let frames = vector
            .get("frames")
            .and_then(Value::as_sequence)
            .cloned()
            .unwrap_or_default();
        for frame in &frames {
            let messages = frame
                .get("messages_hex")
                .and_then(Value::as_sequence)
                .cloned()
                .unwrap_or_default();
            for message in messages {
                let Some(hex_text) = message.as_str() else {
                    continue;
                };
                let bytes =
                    hex::decode(hex_text.split_whitespace().collect::<String>()).expect("hex");
                let raw =
                    RawMessage::parse(bytes.clone()).unwrap_or_else(|e| panic!("{name}: {e}"));
                assert!(
                    raw.encode().expect("encodes") == bytes,
                    "{name}: not byte-exact"
                );
                let decoded = decode(p1(), &raw);
                assert!(
                    decoded.name.is_some(),
                    "{name}: unknown type 0x{:08X}",
                    raw.type_id
                );
                checked += 1;
            }
        }
    }
    assert!(checked > 0, "no messages found in the vectors");
}
