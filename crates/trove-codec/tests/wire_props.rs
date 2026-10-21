//! Property tests: wire primitives round-trip, field sequences mixing every wire (doubles, bytes, embedded
//! structs and lists, nested in each other) re-encode byte for byte, and nothing in the raw, decode or
//! redact layers panics on adversarial input.

mod common;

use common::p1;
use proptest::prelude::*;
use trove_codec::bytes::Bytes;
use trove_codec::wire::{self, Reader, Tag, Writer};
use trove_codec::{
    F64Bits, FieldsError, Pseudonyms, RawField, RawMessage, RawValue, Redactor, decode,
    encode_fields, parse_fields, split_messages,
};

fn raw_value() -> impl Strategy<Value = RawValue> {
    let leaf = prop_oneof![
        Just(RawValue::Zero),
        Just(RawValue::One),
        any::<i64>().prop_map(RawValue::Zigzag),
        any::<u64>().prop_map(RawValue::Varint),
        any::<u64>().prop_map(|bits| RawValue::F64(F64Bits::from_bits(bits))),
        proptest::collection::vec(any::<u8>(), 0..40).prop_map(|b| RawValue::Bytes(Bytes::from(b))),
    ];
    leaf.prop_recursive(4, 48, 6, |inner| {
        prop_oneof![
            (
                any::<u32>(),
                proptest::collection::vec((any::<u32>(), inner.clone()), 0..6)
            )
                .prop_map(|(type_id, fields)| RawValue::Struct(RawMessage {
                    type_id,
                    fields: fields
                        .into_iter()
                        .map(|(num, value)| RawField::new(num, value))
                        .collect(),
                })),
            proptest::collection::vec(inner, 0..6).prop_map(RawValue::List),
        ]
    })
}

fn raw_message() -> impl Strategy<Value = RawMessage> {
    (
        any::<u32>(),
        proptest::collection::vec((any::<u32>(), raw_value()), 0..12),
    )
        .prop_map(|(type_id, fields)| RawMessage {
            type_id,
            fields: fields
                .into_iter()
                .map(|(num, value)| RawField::new(num, value))
                .collect(),
        })
}

/// Some real message ids and payload shapes, so that mutations hit the schema-driven paths too.
fn known_payload() -> impl Strategy<Value = Vec<u8>> {
    let ids: Vec<u32> = p1().types().map(|t| t.id).collect();
    (
        proptest::sample::select(ids),
        proptest::collection::vec((0u32..20, raw_value()), 0..8),
    )
        .prop_map(|(type_id, fields)| {
            RawMessage {
                type_id,
                fields: fields
                    .into_iter()
                    .map(|(num, value)| RawField::new(num, value))
                    .collect(),
            }
            .encode()
            .expect("encodes")
        })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn varints_round_trip(value in any::<u64>()) {
        let mut out = Vec::new();
        wire::put_varint(&mut out, value);
        prop_assert!(out.len() <= wire::MAX_VARINT_LEN);
        prop_assert_eq!(out.len(), wire::varint_len(value));
        let mut reader = Reader::new(&out);
        prop_assert_eq!(reader.read_varint(), Ok(value));
        prop_assert!(reader.is_empty());
    }

    #[test]
    fn zigzag_round_trips(value in any::<i64>()) {
        prop_assert_eq!(wire::zigzag_decode(wire::zigzag_encode(value)), value);
        let mut writer = Writer::new();
        writer.zigzag(value);
        prop_assert_eq!(Reader::new(writer.as_slice()).read_zigzag(), Ok(value));
    }

    #[test]
    fn tags_round_trip(field in any::<u32>(), wire in prop_oneof![0u8..=6, Just(7u8), Just(15u8), Just(23u8), Just(31u8), Just(63u8)]) {
        let tag = Tag { field: u64::from(field), wire };
        let mut writer = Writer::new();
        writer.tag(tag).expect("encodable");
        prop_assert_eq!(Reader::new(writer.as_slice()).read_tag(), Ok(tag));
    }

    #[test]
    fn reader_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..64)) {
        let mut reader = Reader::new(&bytes);
        let _ = reader.read_varint();
        let _ = reader.read_tag();
        let _ = reader.read_length_delimited();
        let _ = reader.read_u32_le();
        prop_assert!(reader.position() <= bytes.len());
    }

    #[test]
    fn raw_messages_round_trip_byte_exact(message in raw_message()) {
        let bytes = message.encode().expect("encodes");
        prop_assert_eq!(bytes.len(), message.encoded_len());
        let parsed = RawMessage::parse(bytes.clone()).map_err(|e| TestCaseError::fail(e.to_string()))?;
        prop_assert_eq!(&parsed, &message);
        prop_assert_eq!(parsed.encode().expect("re-encodes"), bytes);
    }

    /// Every strict prefix of a field sequence fails to parse, cleanly: the parse follows the whole
    /// sequence's path until the bytes run out, inside a double, a struct or a list as anywhere else.
    #[test]
    fn truncated_sequences_fail_cleanly(
        fields in proptest::collection::vec((any::<u32>(), raw_value()), 0..8),
    ) {
        let fields: Vec<RawField> = fields
            .into_iter()
            .map(|(num, value)| RawField::new(num, value))
            .collect();
        let bytes = encode_fields(&fields);
        prop_assert_eq!(parse_fields(&Bytes::from(bytes.clone())), Ok(fields));
        for len in 0..bytes.len() {
            let prefix = Bytes::copy_from_slice(&bytes[..len]);
            match parse_fields(&prefix) {
                Ok(_) => prop_assert!(false, "a {}-byte prefix parses", len),
                Err(err) => prop_assert!(
                    matches!(
                        err,
                        FieldsError::Wire(_)
                            | FieldsError::MissingEndMarker
                            | FieldsError::ListOverrun { .. }
                    ),
                    "{}", err
                ),
            }
            prop_assert!(trove_codec::scan_fields(&prefix).consumed <= len);
        }
    }

    #[test]
    fn split_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
        check_split(&bytes)?;
    }

    #[test]
    fn split_never_panics_on_mutated_messages(
        payloads in proptest::collection::vec(known_payload(), 1..4),
        edits in proptest::collection::vec((any::<prop::sample::Index>(), any::<u8>(), 0u8..3), 0..6),
    ) {
        let mut bytes: Vec<u8> = payloads.concat();
        for (index, byte, op) in edits {
            if bytes.is_empty() {
                break;
            }
            let at = index.index(bytes.len());
            match op {
                0 => bytes[at] = byte,
                1 => bytes.insert(at, byte),
                _ => {
                    bytes.remove(at);
                }
            }
        }
        check_split(&bytes)?;
    }

    #[test]
    fn nested_parse_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..256)) {
        let bytes = Bytes::from(bytes);
        let scan = trove_codec::scan_fields(&bytes);
        prop_assert!(scan.consumed <= bytes.len());
        if let Ok(fields) = parse_fields(&bytes) {
            prop_assert_eq!(&fields, &scan.fields);
        }
    }
}

/// Walks a payload and runs every parsed message through decode, the redactor and the typed decoder.
fn check_split(bytes: &[u8]) -> Result<(), TestCaseError> {
    let set = p1();
    let mut pseudonyms = Pseudonyms::new();
    let mut last_end = 0;
    let mut count = 0;
    for item in split_messages(bytes.to_vec()) {
        count += 1;
        prop_assert!(item.offset >= last_end, "items overlap");
        prop_assert!(item.offset + item.bytes.len() <= bytes.len());
        prop_assert_eq!(
            &bytes[item.offset..item.offset + item.bytes.len()],
            &item.bytes[..]
        );
        last_end = item.offset + item.bytes.len();
        match &item.message {
            Ok(message) => {
                // Parse then encode is byte-exact whenever the varints were minimal.
                let encoded = message.encode().expect("encodes");
                if encoded != item.bytes {
                    prop_assert_eq!(
                        &RawMessage::parse(encoded).expect("canonical form parses"),
                        message
                    );
                }
                let decoded = decode(set, message);
                let _ = decoded.to_string();
                let _ = decoded.to_json();
                let redacted = Redactor::apply(set, message, &mut pseudonyms);
                let redacted_bytes = redacted.encode().expect("redacted encodes");
                prop_assert_eq!(
                    &RawMessage::parse(redacted_bytes).expect("redacted parses"),
                    &redacted
                );
                let _ = trove_codec::generated::p1_103_453::decode_any(message);
            }
            Err(anomaly) => {
                let _ = anomaly.to_string();
                if anomaly.ends_payload() {
                    prop_assert_eq!(
                        last_end,
                        bytes.len(),
                        "a payload-ending anomaly must cover the rest"
                    );
                }
            }
        }
    }
    prop_assert!(
        count <= bytes.len() / 5 + 1,
        "too many items for {} bytes",
        bytes.len()
    );
    // Whatever the input, a redacted payload holds only well-formed messages.
    let (redacted, _) = Redactor::apply_payload(set, bytes.to_vec(), &mut pseudonyms);
    for item in split_messages(redacted) {
        prop_assert!(item.message.is_ok(), "redacted payload: {:?}", item.message);
    }
    Ok(())
}
