//! The protocol map's message mockups (docs/research/protocol-map/messages.md): every mockup parses under
//! the hints of schema set exe-103-457 and re-encodes byte for byte, and those without Floats and Results
//! parse the same without hints; mockups with Floats also parse under hints given by hand.

use trove_codec::bytes::Bytes;
use trove_codec::generated::exe_103_457::HINTS;
use trove_codec::wire::put_varint;
use trove_codec::{
    F32Bits, F64Bits, Hint, RawField, RawMessage, RawValue, WireHints, parse_fields, scan_fields,
};

const FIXTURES: &str = include_str!("fixtures/protomap/messages.txt");

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex"))
        .collect()
}

/// The bytes of the mockup of type `id` (`0x` and eight upper-case hex digits).
fn mockup(id: &str) -> Vec<u8> {
    let line = FIXTURES
        .lines()
        .find(|l| l.split(' ').next() == Some(id))
        .unwrap_or_else(|| panic!("no mockup of {id}"));
    unhex(line.rsplit(' ').next().expect("hex"))
}

/// The hints known here by hand: fields 1 and 4 of 0x008C7CE0 are Floats (FACT, its descriptors in the
/// exe; docs/research/protocol-map/messages.md).
struct ByHand;

impl WireHints for ByHand {
    fn kind(&self, type_id: u32, field: u32) -> Option<Hint> {
        (type_id == 0x008C_7CE0 && matches!(field, 1 | 4)).then_some(Hint::Float)
    }
}

#[test]
fn message_mockups_round_trip() {
    let (mut checked, mut unhinted) = (0, 0);
    for line in FIXTURES
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
    {
        let mut parts = line.split(' ');
        let (id, readable, hex) = (
            parts.next().unwrap(),
            parts.next().unwrap(),
            parts.next().unwrap(),
        );
        let bytes = unhex(hex);
        let raw = RawMessage::parse_hinted(Bytes::from(bytes.clone()), &HINTS)
            .unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(format!("0x{:08X}", raw.type_id), id);
        assert_eq!(
            raw.encode().expect("encodes"),
            bytes,
            "{id} is not re-encoded byte for byte"
        );
        // A mockup the generator flags as free of Floats, Bytes and Results reads the same without hints.
        if readable == "1" {
            let plain =
                RawMessage::parse(Bytes::from(bytes)).unwrap_or_else(|e| panic!("{id}: {e}"));
            assert_eq!(plain, raw, "{id}");
            unhinted += 1;
        }
        checked += 1;
    }
    assert_eq!(checked, 429);
    assert_eq!(unhinted, 387);
}

/// 0x008C7CE0's mockup (f0 Double, f1 Float, f2 Int32, f3 Double, f4 Float) reads, under its hints, as
/// its five declared fields and re-encodes byte for byte. Without them it does not parse.
#[test]
fn a_mockup_with_floats_round_trips_under_its_hints() {
    let bytes = mockup("0x008C7CE0");
    let raw = RawMessage::parse_hinted(Bytes::from(bytes.clone()), &ByHand).expect("parses");
    let double = || RawField::new(0, RawValue::F64(F64Bits::from_f64(20.25)));
    let float = |num| RawField::new(num, RawValue::F32(F32Bits::from_f32(10.5)));
    assert_eq!(
        raw.fields,
        vec![
            double(),
            float(1),
            RawField::uint(2, 7),
            RawField { num: 3, ..double() },
            float(4),
        ]
    );
    assert_eq!(raw.encode().expect("encodes"), bytes);
    assert!(RawMessage::parse(Bytes::from(bytes)).is_err());
}

/// The encoding.md section 2 regression, on synthetic bytes: a 0x004DBA16 (f0 Int64, f1 a 0x008C7CE0
/// struct, f2 bytes) parses to its end marker with its declared fields only when the struct's Floats are
/// read as four bytes. Read as eight, the struct runs into an undeclared field 8.
#[test]
fn a_struct_with_floats_parses_whole_under_its_hints() {
    let inner = mockup("0x008C7CE0");
    let contents = &inner[8..];
    let mut body = vec![0x03, 0x92, 0x21, 0x57];
    put_varint(&mut body, 0x008C_7CE0);
    body.extend_from_slice(contents);
    body.extend_from_slice(&[0x16, 0x04, 0x7a, 0x71, 0x00, 0x01, 0x0f]);
    let mut bytes = ((4 + body.len()) as u32).to_le_bytes().to_vec();
    bytes.extend_from_slice(&0x004D_BA16u32.to_le_bytes());
    bytes.extend_from_slice(&body);

    let raw = RawMessage::parse_hinted(Bytes::from(bytes.clone()), &ByHand).expect("parses");
    let numbers = |fields: &[RawField]| fields.iter().map(|f| f.num).collect::<Vec<_>>();
    assert_eq!(numbers(&raw.fields), [0, 1, 2]);
    assert_eq!(raw.fields[0], RawField::uint(0, 4242));
    let nested = raw.fields[1].value.as_struct().expect("a struct");
    assert_eq!(nested.type_id, 0x008C_7CE0);
    assert_eq!(numbers(&nested.fields), [0, 1, 2, 3, 4]);
    let expected = RawMessage::parse_hinted(Bytes::from(inner.clone()), &ByHand).expect("parses");
    assert_eq!(nested.fields, expected.fields);
    assert_eq!(
        raw.fields[2],
        RawField::bytes(2, &[0x7a, 0x71, 0x00, 0x01][..])
    );
    assert_eq!(raw.encode().expect("encodes"), bytes);

    // Without the hints the message does not parse, and the struct's fields run into field 8.
    assert!(RawMessage::parse(Bytes::from(bytes)).is_err());
    let contents = Bytes::copy_from_slice(contents);
    assert!(parse_fields(&contents).is_err());
    let scan = scan_fields(&contents);
    assert!(scan.fields.iter().any(|f| f.num == 8), "{scan:?}");
}
