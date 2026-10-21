//! The protocol map's message mockups (docs/research/protocol-map/messages.md): every mockup whose wires
//! the codec reads parses and re-encodes byte for byte.

use trove_codec::RawMessage;
use trove_codec::bytes::Bytes;

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex"))
        .collect()
}

#[test]
fn message_mockups_round_trip() {
    let fixtures = include_str!("fixtures/protomap/messages.txt");
    let (mut checked, mut skipped) = (0, 0);
    for line in fixtures
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
    {
        let mut parts = line.split(' ');
        let (id, readable, hex) = (
            parts.next().unwrap(),
            parts.next().unwrap(),
            parts.next().unwrap(),
        );
        if readable != "1" {
            skipped += 1;
            continue;
        }
        let bytes = unhex(hex);
        let raw =
            RawMessage::parse(Bytes::from(bytes.clone())).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(format!("0x{:08X}", raw.type_id), id);
        assert_eq!(
            raw.encode().expect("encodes"),
            bytes,
            "{id} is not re-encoded byte for byte"
        );
        checked += 1;
    }
    assert_eq!(checked + skipped, 429);
    assert!(checked >= 380, "only {checked} message mockups checked");
}
