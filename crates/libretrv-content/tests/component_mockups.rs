//! The component mockups of tests/fixtures/protocol-map/components.txt (layouts in
//! docs/research/protocol-map/components.md and protocol/components/p1-103-457.yaml): every body parses to
//! its end with the binfab grammar and is written back byte for byte.

use libretrv_content::binfab::{encode_document, parse_sections};

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex"))
        .collect()
}

#[test]
fn component_mockups_round_trip() {
    let fixtures = include_str!("fixtures/protocol-map/components.txt");
    let mut checked = 0;
    for line in fixtures
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
    {
        let (id, hex) = line.split_once(' ').expect("<id> <hex>");
        let body = unhex(hex);
        let doc = parse_sections(&body);
        assert!(doc.is_complete(), "component {id}: {:?}", doc.failure);
        assert_eq!(
            encode_document(&doc),
            body,
            "component {id} is not written back byte for byte"
        );
        checked += 1;
    }
    assert!(checked >= 600, "only {checked} component mockups");
}
