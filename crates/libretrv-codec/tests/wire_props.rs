//! Property tests: wire primitives round-trip, field sequences mixing every wire (bytes, doubles, byte
//! strings, embedded structs and lists, nested in each other, and floats and results under hints)
//! re-encode byte for byte, hints change only the fields they name, and nothing in the raw, decode or
//! redact layers panics on adversarial input.

mod common;

use std::collections::BTreeMap;

use common::p1;
use libretrv_codec::bytes::Bytes;
use libretrv_codec::wire::{self, Reader, Tag, Writer};
use libretrv_codec::{
    F32Bits, F64Bits, FieldsError, Hint, Pseudonyms, RawField, RawMessage, RawValue, Redactor,
    ResultValue, WireHints, decode, encode_fields, parse_fields, parse_fields_hinted,
    scan_fields_hinted, split_messages, split_messages_hinted,
};
use proptest::prelude::*;

fn raw_value() -> impl Strategy<Value = RawValue> {
    values(any::<u32>().boxed(), any::<u32>().boxed())
}

/// Values of every wire a parse without hints reads, whose structs take their type ids from `types`
/// and their field numbers from `nums`.
fn values(types: BoxedStrategy<u32>, nums: BoxedStrategy<u32>) -> impl Strategy<Value = RawValue> {
    let leaf = prop_oneof![
        Just(RawValue::Zero),
        Just(RawValue::One),
        any::<i64>().prop_map(RawValue::Zigzag),
        any::<u64>().prop_map(RawValue::Varint),
        any::<u8>().prop_map(RawValue::Byte),
        any::<u64>().prop_map(|bits| RawValue::F64(F64Bits::from_bits(bits))),
        proptest::collection::vec(any::<u8>(), 0..40).prop_map(|b| RawValue::Bytes(Bytes::from(b))),
    ];
    leaf.prop_recursive(4, 48, 6, move |inner| {
        prop_oneof![
            (
                types.clone(),
                proptest::collection::vec((nums.clone(), inner.clone()), 0..6)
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

// Type ids and field numbers few enough that the hints of `hint_map()` often name them.
const HINTED_TYPES: u32 = 4;
const HINTED_FIELDS: u32 = 8;

/// Hints for a few (type id, field) pairs.
#[derive(Debug, Clone)]
struct HintMap(BTreeMap<(u32, u32), Hint>);

impl WireHints for HintMap {
    fn kind(&self, type_id: u32, field: u32) -> Option<Hint> {
        self.0.get(&(type_id, field)).copied()
    }
}

fn hint_map() -> impl Strategy<Value = HintMap> {
    proptest::collection::btree_map(
        (0..HINTED_TYPES, 0..HINTED_FIELDS),
        prop_oneof![Just(Hint::Float), Just(Hint::Result)],
        0..12,
    )
    .prop_map(HintMap)
}

/// A message over the type ids and field numbers [`hint_map`] draws from.
fn hinted_message() -> impl Strategy<Value = RawMessage> {
    let value = values((0..HINTED_TYPES).boxed(), (0..HINTED_FIELDS).boxed());
    (
        0..HINTED_TYPES,
        proptest::collection::vec((0..HINTED_FIELDS, value), 0..12),
    )
        .prop_map(|(type_id, fields)| RawMessage {
            type_id,
            fields: fields
                .into_iter()
                .map(|(num, value)| RawField::new(num, value))
                .collect(),
        })
}

/// Whether `hint` changes how `value` reads: a wire-5 value under a Float hint, a wire-6 one under a
/// Result hint, or a list holding one (a struct among the items reads as its own type).
fn changed_by(value: &RawValue, hint: Hint) -> bool {
    match (value, hint) {
        (RawValue::F64(_) | RawValue::F32(_), Hint::Float)
        | (RawValue::Bytes(_) | RawValue::Result(_), Hint::Result) => true,
        (RawValue::List(items), _) => items.iter().any(|item| changed_by(item, hint)),
        _ => false,
    }
}

/// `fields` of type `type_id` without those `hints` change, in structs at every level too.
fn unchanged(type_id: u32, fields: &[RawField], hints: &HintMap) -> Vec<RawField> {
    fields
        .iter()
        .filter(|f| {
            !hints
                .kind(type_id, f.num)
                .is_some_and(|hint| changed_by(&f.value, hint))
        })
        .map(|f| RawField::new(f.num, unchanged_value(&f.value, hints)))
        .collect()
}

fn unchanged_value(value: &RawValue, hints: &HintMap) -> RawValue {
    match value {
        RawValue::Struct(m) => RawValue::Struct(RawMessage {
            type_id: m.type_id,
            fields: unchanged(m.type_id, &m.fields, hints),
        }),
        RawValue::List(items) => RawValue::List(
            items
                .iter()
                .map(|item| unchanged_value(item, hints))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// `fields` of type `type_id` as a writer under `hints` sends them: a double under a Float hint is a
/// float (its low 32 bits), bytes under a Result hint the text of a result with the next of `codes`; in
/// structs as their own type says, in lists as the list's field does.
fn conform(
    type_id: u32,
    fields: &[RawField],
    hints: &HintMap,
    codes: &mut dyn Iterator<Item = i64>,
) -> Vec<RawField> {
    fields
        .iter()
        .map(|f| {
            let hint = hints.kind(type_id, f.num);
            RawField::new(f.num, conform_value(&f.value, hint, hints, codes))
        })
        .collect()
}

fn conform_value(
    value: &RawValue,
    hint: Option<Hint>,
    hints: &HintMap,
    codes: &mut dyn Iterator<Item = i64>,
) -> RawValue {
    match (value, hint) {
        (RawValue::F64(v), Some(Hint::Float)) => {
            RawValue::F32(F32Bits::from_bits(v.to_bits() as u32))
        }
        (RawValue::Bytes(text), Some(Hint::Result)) => RawValue::Result(Box::new(ResultValue {
            code: codes.next().unwrap_or_default(),
            text: text.clone(),
        })),
        (RawValue::Struct(m), _) => RawValue::Struct(RawMessage {
            type_id: m.type_id,
            fields: conform(m.type_id, &m.fields, hints, codes),
        }),
        (RawValue::List(items), hint) => RawValue::List(
            items
                .iter()
                .map(|item| conform_value(item, hint, hints, codes))
                .collect(),
        ),
        (other, _) => other.clone(),
    }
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

    /// A hint map is drawn first, and the message is stripped of every field the hints would read
    /// differently: what is left parses the same with the hints as without, as a message, as a bare
    /// sequence of its type and in a split payload.
    #[test]
    fn hints_change_only_the_fields_they_name(hints in hint_map(), message in hinted_message()) {
        let message = RawMessage {
            type_id: message.type_id,
            fields: unchanged(message.type_id, &message.fields, &hints),
        };
        let bytes = message.encode().expect("encodes");
        let plain = RawMessage::parse(bytes.clone());
        prop_assert_eq!(&plain, &Ok(message.clone()));
        prop_assert_eq!(RawMessage::parse_hinted(bytes.clone(), &hints), plain);
        let body = Bytes::from(encode_fields(&message.fields));
        prop_assert_eq!(parse_fields_hinted(&body, message.type_id, &hints), parse_fields(&body));
        prop_assert_eq!(
            scan_fields_hinted(&body, message.type_id, &hints).fields,
            libretrv_codec::scan_fields(&body).fields
        );
        let hinted: Vec<_> = split_messages_hinted(bytes.clone(), &hints).map(|i| i.message).collect();
        let unhinted: Vec<_> = split_messages(bytes).map(|i| i.message).collect();
        prop_assert_eq!(hinted, unhinted);
    }

    /// Under the hints it was written with, a message with floats and results at any depth parses to
    /// itself and re-encodes byte for byte.
    #[test]
    fn hinted_messages_round_trip_byte_exact(
        hints in hint_map(),
        message in hinted_message(),
        codes in proptest::collection::vec(any::<i64>(), 1..8),
    ) {
        let mut codes = codes.into_iter().cycle();
        let message = RawMessage {
            type_id: message.type_id,
            fields: conform(message.type_id, &message.fields, &hints, &mut codes),
        };
        let bytes = message.encode().expect("encodes");
        prop_assert_eq!(bytes.len(), message.encoded_len());
        let parsed = RawMessage::parse_hinted(bytes.clone(), &hints)
            .map_err(|e| TestCaseError::fail(e.to_string()))?;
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
            prop_assert!(libretrv_codec::scan_fields(&prefix).consumed <= len);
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
        let scan = libretrv_codec::scan_fields(&bytes);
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
                let _ = libretrv_codec::generated::p1_103_453::decode_any(message);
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
