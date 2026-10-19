//! Property tests of the parse limits. Whatever the input and the limits, no parser allocates more field
//! slots than `crate::limits` promises. A parse that fits the limits gives the same result as one without
//! limits. Slots are counted where parsing allocates them (`limits::field_vec`), per thread.
//!
//! These live inside the crate because the counter is test-only; the generator's fixture types (nested
//! structs, repeated nested structs, an optional envelope) are compiled in here for the same reason.

// The generated fixture, as `tests/gen_fixture.rs` includes it; `::trove_codec` paths resolve to this crate.
#[allow(dead_code)]
#[rustfmt::skip]
#[path = "../tests/generated/gen_fixture.rs"]
mod gen_fixture;

use std::path::PathBuf;
use std::sync::OnceLock;

use bytes::Bytes;
use proptest::prelude::*;
use trove_schema::{Catalog, SchemaSet};

use crate::decode::{DecodedMessage, DecodedValue, UnknownField};
use crate::generated::p1_103_453 as p1;
use crate::limits::{FieldBudget, ParseLimits, slots};
use crate::raw::{
    Anomaly, ExtWire, FieldsError, RawField, RawMessage, RawValue, Split, parse_fields,
    parse_fields_with, scan_fields, scan_fields_with, split_messages, split_messages_with,
};
use crate::typed::{EnvelopePayload, FieldSet, Message, TypedError};
use crate::{Pseudonyms, Redactor, decode, decode_with};
use gen_fixture::{Box as Envelope, BoxInner, Everything, Point};

// ------------------------------------------------------------------------------------- fixtures

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn p1_set() -> &'static SchemaSet {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG
        .get_or_init(
            || match Catalog::load(manifest_dir().join("../../protocol")) {
                Ok(catalog) => catalog,
                Err(err) => panic!("protocol/ does not load:\n{err}"),
            },
        )
        .schema_set("p1-103-453")
        .expect("schema set p1-103-453")
}

fn fixture_set() -> &'static SchemaSet {
    static SET: OnceLock<SchemaSet> = OnceLock::new();
    SET.get_or_init(
        || match SchemaSet::load(manifest_dir().join("tests/fixtures/gen-fixture")) {
            Ok(set) => set,
            Err(err) => panic!("the generator fixture does not load:\n{err}"),
        },
    )
}

/// Runs `f` and returns its result with the field slots it allocated.
fn counted<R>(f: impl FnOnce() -> R) -> (R, usize) {
    slots::take();
    let result = f();
    (result, slots::take())
}

// ------------------------------------------------------------------------------------- strategies

/// A field tree: leaf values of every wire, and nested sequences.
#[derive(Debug, Clone)]
enum Tree {
    Leaf(RawValue),
    Nested(Vec<(u32, Tree)>),
}

fn leaf() -> impl Strategy<Value = RawValue> {
    prop_oneof![
        Just(RawValue::Zero),
        Just(RawValue::One),
        any::<i64>().prop_map(RawValue::Zigzag),
        any::<u64>().prop_map(RawValue::Varint),
        proptest::collection::vec(any::<u8>(), 0..12).prop_map(|b| RawValue::Bytes(Bytes::from(b))),
        any::<u64>().prop_map(|payload| RawValue::Extended {
            wire: ExtWire::EXT23,
            payload,
        }),
    ]
}

fn tree() -> impl Strategy<Value = Tree> {
    leaf()
        .prop_map(Tree::Leaf)
        .prop_recursive(6, 96, 10, |inner| {
            proptest::collection::vec((0u32..40, inner), 0..10).prop_map(Tree::Nested)
        })
}

/// The top level of a message: up to 24 fields, nested ones among them.
fn top_level() -> impl Strategy<Value = Vec<(u32, Tree)>> {
    proptest::collection::vec((0u32..40, tree()), 0..24)
}

fn to_fields(nodes: &[(u32, Tree)]) -> Vec<RawField> {
    nodes
        .iter()
        .map(|(num, node)| match node {
            Tree::Leaf(value) => RawField::new(*num, value.clone()),
            Tree::Nested(children) => RawField::nested(*num, &to_fields(children)),
        })
        .collect()
}

/// Small limits, so that every one of them is hit often.
fn limits() -> impl Strategy<Value = ParseLimits> {
    (0usize..40, 0usize..6, 0usize..8).prop_map(|(max_fields, max_depth, max_messages)| {
        ParseLimits {
            max_fields,
            max_depth,
            max_messages,
        }
    })
}

/// Edits a few bytes: overwrites, inserts and removals.
fn mutate(mut bytes: Vec<u8>, edits: &[(prop::sample::Index, u8, u8)]) -> Vec<u8> {
    for (index, byte, op) in edits {
        if bytes.is_empty() {
            break;
        }
        let at = index.index(bytes.len());
        match op {
            0 => bytes[at] = *byte,
            1 => bytes.insert(at, *byte),
            _ => {
                bytes.remove(at);
            }
        }
    }
    bytes
}

fn edits() -> impl Strategy<Value = Vec<(prop::sample::Index, u8, u8)>> {
    proptest::collection::vec((any::<prop::sample::Index>(), any::<u8>(), 0u8..3), 0..4)
}

/// A payload of whole messages, a few of them edited, junk at the end.
fn payload() -> impl Strategy<Value = Vec<u8>> {
    (
        proptest::collection::vec((any::<u32>(), top_level()), 0..6),
        edits(),
        proptest::collection::vec(any::<u8>(), 0..10),
    )
        .prop_map(|(messages, edits, junk)| {
            let mut bytes = Vec::new();
            for (type_id, nodes) in messages {
                let message = RawMessage {
                    type_id,
                    fields: to_fields(&nodes),
                };
                message.encode_into(&mut bytes).expect("encodes");
            }
            let mut bytes = mutate(bytes, &edits);
            bytes.extend(junk);
            bytes
        })
}

/// A valid `POINT` body with extra unknown fields (numbers 10 and up, which `POINT` does not name).
fn point() -> impl Strategy<Value = Vec<RawField>> {
    (
        any::<i32>(),
        any::<i32>(),
        proptest::collection::vec((10u32..40, tree()), 0..6),
    )
        .prop_map(|(x, y, extra)| {
            let mut fields = Point {
                x,
                y,
                ..Point::default()
            }
            .to_fields();
            fields.extend(to_fields(&extra));
            fields
        })
}

/// An `EVERYTHING` message whose nested points carry extra fields, with extra top-level unknown fields
/// (numbers 400 and up), plus how many fields typed decoding parses below the top level.
fn everything() -> impl Strategy<Value = (RawMessage, usize)> {
    (
        point(),
        proptest::collection::vec(point(), 0..4),
        proptest::collection::vec((400u32..420, tree()), 0..12),
    )
        .prop_map(|(first, repeated, extra)| {
            let mut fields: Vec<RawField> = Everything::default()
                .to_fields()
                .into_iter()
                .filter(|f| f.num != 9 && f.num != 10)
                .collect();
            let mut nested = first.len();
            fields.push(RawField::nested(9, &first));
            for point in &repeated {
                nested += point.len();
                fields.push(RawField::nested(10, point));
            }
            fields.extend(to_fields(&extra));
            (
                RawMessage {
                    type_id: Everything::TYPE_ID,
                    fields,
                },
                nested,
            )
        })
}

// ------------------------------------------------------------------------------------- oracles

/// Whether a typed error is one of the parse limits.
fn is_limit_error(error: &TypedError) -> bool {
    match error {
        TypedError::TooManyFields { .. } => true,
        TypedError::Nested { error, .. } => matches!(
            error,
            FieldsError::TooManyFields { .. } | FieldsError::TooDeep { .. }
        ),
        TypedError::NestedField { inner, .. } => is_limit_error(inner),
        _ => false,
    }
}

/// Every decoded field of a message, nested ones included.
fn decoded_fields(message: &DecodedMessage) -> usize {
    message.fields.len()
        + message.unknown.len()
        + message
            .fields
            .iter()
            .map(|f| below(&f.value))
            .sum::<usize>()
        + message
            .unknown
            .iter()
            .map(|f| below(&f.value))
            .sum::<usize>()
}

/// The decoded fields below a value.
fn below(value: &DecodedValue) -> usize {
    let unknown = |fields: &[UnknownField]| {
        fields.len() + fields.iter().map(|f| below(&f.value)).sum::<usize>()
    };
    match value {
        DecodedValue::Struct {
            fields,
            unknown: rest,
            ..
        } => fields.len() + fields.iter().map(|f| below(&f.value)).sum::<usize>() + unknown(rest),
        DecodedValue::Inner(inner) => decoded_fields(inner),
        DecodedValue::Fields(fields) => unknown(fields),
        _ => 0,
    }
}

/// Walks every wire-6 value that parses as a field sequence, depth first, through `budget`, as a decoder
/// that knows no schema would. Returns the deepest level parsed.
fn walk(fields: &[RawField], budget: &mut FieldBudget) -> usize {
    let mut deepest = budget.depth();
    for field in fields {
        if let RawValue::Bytes(bytes) = &field.value
            && let Ok(children) = budget.parse_nested(bytes)
        {
            deepest = deepest.max(budget.descend(|budget| walk(&children, budget)));
        }
    }
    deepest
}

// ------------------------------------------------------------------------------------- properties

proptest! {
    #![proptest_config(ProptestConfig::with_cases(384))]

    /// Splitting allocates exactly the slots of the messages it returns, never more than `max_fields` per
    /// message and `max_messages` messages, and agrees item by item with an unlimited walk.
    #[test]
    fn split_allocates_within_the_limits(payload in payload(), limits in limits()) {
        let reference: Vec<Split> = split_messages(payload.clone()).collect();
        let mut walk = split_messages_with(payload.clone(), limits);
        let (items, allocated): (Vec<Split>, usize) = counted(|| walk.by_ref().collect());

        let mut held = 0;
        for item in &items {
            if let Ok(message) = &item.message {
                prop_assert!(message.fields.len() <= limits.max_fields);
                prop_assert_eq!(message.fields.capacity(), message.fields.len());
                held += message.fields.len();
            }
        }
        prop_assert_eq!(allocated, held, "slots of dropped or refused messages");
        prop_assert!(items.len() <= limits.max_messages.saturating_add(1));
        prop_assert!(allocated <= limits.max_fields.saturating_mul(limits.max_messages));

        for (index, item) in items.iter().enumerate() {
            if index == limits.max_messages {
                prop_assert!(walk.stopped_at_limit());
                prop_assert_eq!(&item.message, &Err(Anomaly::Trailing {
                    offset: item.offset,
                    len: payload.len() - item.offset,
                }));
                continue;
            }
            let expected = &reference[index];
            prop_assert_eq!(item.offset, expected.offset);
            prop_assert_eq!(&item.bytes, &expected.bytes);
            match (&expected.message, &item.message) {
                (Ok(full), Ok(limited)) => prop_assert_eq!(full, limited),
                (_, Err(Anomaly::Body { error: FieldsError::TooManyFields { limit }, .. })) => {
                    prop_assert_eq!(*limit, limits.max_fields);
                    // Over the limit: more fields parse before the end or the first error.
                    let before = scan_fields(&expected.bytes.slice(8..)).fields.len();
                    prop_assert!(before > limits.max_fields, "{} fields, limit {}", before, limits.max_fields);
                }
                (expected, got) => prop_assert_eq!(expected, got),
            }
        }
        // The walk stops at the limit exactly when an unlimited walk yields more items than it allows.
        let stopped = reference.len() > limits.max_messages;
        prop_assert_eq!(walk.stopped_at_limit(), stopped);
        prop_assert_eq!(items.len(), reference.len().min(limits.max_messages.saturating_add(1)));
    }

    /// One flat sequence: never more than `max_fields` slots, exactly the fields kept, and the same
    /// fields as without limits whenever they fit.
    #[test]
    fn flat_sequences_allocate_within_the_limit(
        nodes in top_level(),
        edits in edits(),
        limits in limits(),
    ) {
        let bytes = Bytes::from(mutate(crate::raw::encode_fields(&to_fields(&nodes)), &edits));
        let full = scan_fields(&bytes);

        let (scan, allocated) = counted(|| scan_fields_with(&bytes, limits));
        prop_assert!(allocated <= limits.max_fields);
        prop_assert_eq!(allocated, scan.fields.len());
        if full.fields.len() <= limits.max_fields {
            prop_assert_eq!(&scan.fields, &full.fields);
            prop_assert_eq!(scan.consumed, full.consumed);
            prop_assert_eq!(&scan.outcome, &full.outcome);
        } else {
            prop_assert_eq!(&scan.fields[..], &full.fields[..limits.max_fields]);
            prop_assert_eq!(scan.outcome, Err(FieldsError::TooManyFields { limit: limits.max_fields }));
        }

        let (parsed, allocated) = counted(|| parse_fields_with(&bytes, limits));
        match parsed {
            Ok(fields) => {
                prop_assert_eq!(allocated, fields.len());
                prop_assert_eq!(Ok(fields), parse_fields(&bytes));
            }
            Err(_) => prop_assert_eq!(allocated, 0, "a refused sequence allocates nothing"),
        }
    }

    /// A schema-free walker parsing every nested sequence through one budget never allocates more than the
    /// budget allows across all levels, never parses below `max_depth`, and charges what it allocates.
    #[test]
    fn nested_parsing_stays_within_the_budget(nodes in top_level(), limits in limits()) {
        let fields = to_fields(&nodes);
        let mut budget = FieldBudget::new(limits);
        if budget.charge(fields.len()).is_err() {
            prop_assert!(fields.len() > limits.max_fields);
            prop_assert_eq!(budget.used(), 0);
            return Ok(());
        }
        let (deepest, allocated) = counted(|| walk(&fields, &mut budget));
        prop_assert!(fields.len() + allocated <= limits.max_fields);
        prop_assert_eq!(fields.len() + allocated, budget.used());
        prop_assert!(deepest <= limits.max_depth);
        prop_assert_eq!(budget.depth(), 0);
    }

    /// Typed decoding of a message with nested structs stays within `max_fields` slots, top level
    /// included, and spends none on an owned message's top level. A message that fits decodes as without
    /// limits; one that does not gives a limit error.
    #[test]
    fn typed_decoding_allocates_within_the_limits(
        (raw, nested) in everything(),
        limits in limits(),
    ) {
        let unlimited = Everything::from_raw(&raw).expect("the fixture decodes");
        let fits = raw.fields.len() + nested <= limits.max_fields && limits.max_depth >= 1;

        let (borrowed, allocated) = counted(|| Everything::from_raw_with(&raw, limits));
        prop_assert!(allocated <= limits.max_fields, "borrowed: {} slots", allocated);
        let (owned, allocated_owned) = counted(|| Everything::from_raw_owned(raw.clone(), limits));
        prop_assert!(
            raw.fields.len() + allocated_owned <= limits.max_fields || allocated_owned == 0,
            "owned: {} slots", allocated_owned
        );
        prop_assert!(allocated_owned <= nested, "an owned top level is never copied");
        match (borrowed, owned) {
            (Ok(borrowed), Ok(owned)) => {
                prop_assert!(fits);
                // A borrowed message's unknown fields are copied into exactly as many slots.
                prop_assert_eq!(borrowed.unknown_fields.capacity(), borrowed.unknown_fields.len());
                prop_assert_eq!(&borrowed, &unlimited);
                prop_assert_eq!(&owned, &unlimited);
                prop_assert_eq!(owned.to_raw(), unlimited.to_raw());
            }
            (Err(borrowed), Err(owned)) => {
                prop_assert!(!fits);
                prop_assert!(is_limit_error(&borrowed), "{}", borrowed);
                prop_assert_eq!(borrowed, owned);
            }
            (borrowed, owned) => {
                prop_assert!(false, "borrowed {:?}, owned {:?}", borrowed.map(|_| ()), owned.map(|_| ()));
            }
        }
    }

    /// An envelope's inner message is decoded within the budget left by the envelope's own fields.
    #[test]
    fn envelope_inner_messages_allocate_within_the_limits(
        inner in proptest::collection::vec((1u32..40, tree()), 0..20),
        known in any::<bool>(),
        limits in limits(),
    ) {
        let fields = to_fields(&inner);
        let envelope = Envelope {
            payload: Some(EnvelopePayload::from_fields(&fields)),
            kind: Some(if known { 0x0000_0202 } else { 0x0000_0999 }),
            unknown_fields: Vec::new(),
        };
        let fits = 2 + fields.len() <= limits.max_fields && limits.max_depth >= 1;
        let (decoded, allocated) = counted(|| envelope.inner_with(limits));
        prop_assert!(2 + allocated <= limits.max_fields || allocated == 0);
        match decoded {
            Ok(decoded) => {
                prop_assert!(fits);
                prop_assert_eq!(Ok(decoded), envelope.inner());
            }
            Err(error) => {
                prop_assert!(!fits);
                prop_assert!(is_limit_error(&error), "{}", error);
            }
        }
        if known && fits {
            match envelope.inner_with(limits).expect("fits") {
                BoxInner::BoxB(inner) => prop_assert_eq!(inner.unknown_fields, fields),
                other => prop_assert!(false, "{:?}", other.type_id()),
            }
        }
    }

    /// Typed decoding of the protocol's own messages from arbitrary fields: within the limit, borrowed
    /// or owned, and the same as without limits when nothing was refused.
    #[test]
    fn any_message_decodes_within_the_limits(
        index in any::<prop::sample::Index>(),
        nodes in top_level(),
        limits in limits(),
    ) {
        let ids: Vec<u32> = p1_set().types().map(|t| t.id).chain([0xDEAD_BEEF]).collect();
        let raw = RawMessage { type_id: ids[index.index(ids.len())], fields: to_fields(&nodes) };
        let (with, allocated) = counted(|| p1::decode_any_with(&raw, limits));
        prop_assert!(allocated <= limits.max_fields);
        let (owned, allocated) = counted(|| p1::decode_any_owned(raw.clone(), limits));
        prop_assert!(allocated <= limits.max_fields.saturating_sub(raw.fields.len()));
        let unlimited = p1::decode_any(&raw);
        match (&with, &owned) {
            (Ok(with), Ok(owned)) => {
                prop_assert_eq!(with, owned);
                prop_assert_eq!(Ok(with), unlimited.as_ref());
            }
            (Err(with), Err(owned)) => {
                prop_assert_eq!(with, owned);
                if !is_limit_error(with) {
                    prop_assert_eq!(Err(with), unlimited.as_ref());
                }
            }
            _ => prop_assert!(false, "borrowed and owned decoding disagree"),
        }
        if let Ok(p1::AnyMessage::AuthSessionData(envelope)) = &with {
            let (_, allocated) = counted(|| envelope.inner_with(limits));
            prop_assert!(allocated <= limits.max_fields);
        }
        if let Ok(p1::AnyMessage::NetNm(envelope)) = &with {
            let (_, allocated) = counted(|| envelope.inner_with(limits));
            prop_assert!(allocated <= limits.max_fields);
        }
    }

    /// Schema decoding decodes at most `max_fields` fields, nested ones included, and allocates no more
    /// than that. A decode no limit stopped (no anomaly names a parse limit) equals the unlimited one.
    #[test]
    fn schema_decoding_stays_within_the_limits(
        (raw, _) in everything(),
        other in top_level(),
        limits in limits(),
    ) {
        for (set, raw) in [
            (fixture_set(), raw),
            (p1_set(), RawMessage { type_id: p1::WorldNetEvent::TYPE_ID, fields: to_fields(&other) }),
            (p1_set(), RawMessage { type_id: p1::AuthSessionData::TYPE_ID, fields: to_fields(&other) }),
        ] {
            let (decoded, allocated) = counted(|| decode_with(set, &raw, limits));
            prop_assert!(allocated <= limits.max_fields);
            prop_assert!(decoded_fields(&decoded) <= limits.max_fields);
            if !decoded.anomalies.iter().any(|a| a.contains("parse limit")) {
                let full = decode(set, &raw);
                prop_assert_eq!(decoded.to_string(), full.to_string());
                prop_assert_eq!(decoded.to_json(), full.to_json());
            }
        }
    }

    /// The learning pass alone parses within `max_fields`, the top level it keeps included: what it
    /// reads below the top level fits in the room the kept top level leaves.
    #[test]
    fn learning_stays_within_the_limits(
        (everything, _) in everything(),
        body in proptest::collection::vec((0u32..40, tree()), 0..30),
        extra in top_level(),
        limits in limits(),
    ) {
        // The pass descends into AUTH_SESSION_DATA's body (an envelope payload) and into EVERYTHING's
        // points (nested structs).
        let mut fields = vec![
            RawField::nested(1, &to_fields(&body)),
            RawField::uint(2, u64::from(p1::SdLoginFollowup::TYPE_ID)),
        ];
        fields.extend(to_fields(&extra));
        let session = RawMessage { type_id: p1::AuthSessionData::TYPE_ID, fields };
        for (set, raw) in [(p1_set(), &session), (fixture_set(), &everything)] {
            let mut pseudonyms = Pseudonyms::new();
            let ((), allocated) =
                counted(|| Redactor::learn_with_limits(set, raw, &mut pseudonyms, limits));
            let kept = raw.fields.len().min(limits.max_fields);
            prop_assert!(kept + allocated <= limits.max_fields, "{} kept, {} slots", kept, allocated);
        }
    }

    /// Redaction allocates at most three times `max_fields` slots per message: what each of its two
    /// passes parses, and the rewritten copies. Its output still parses. A redaction no limit stopped
    /// (no note names a parse limit) equals the unlimited one, report included.
    #[test]
    fn redaction_stays_within_the_limits(
        index in any::<prop::sample::Index>(),
        nodes in top_level(),
        limits in limits(),
    ) {
        let set = p1_set();
        let ids: Vec<u32> = set.types().map(|t| t.id).collect();
        let raw = RawMessage { type_id: ids[index.index(ids.len())], fields: to_fields(&nodes) };
        let mut pseudonyms = Pseudonyms::new();
        let ((clean, report), allocated) =
            counted(|| Redactor::apply_with_limits(set, &raw, &mut pseudonyms, limits));
        prop_assert!(allocated <= limits.max_fields.saturating_mul(3), "{} slots", allocated);
        prop_assert!(clean.fields.len() <= limits.max_fields);
        if raw.fields.len() > limits.max_fields {
            prop_assert!(report.dropped_bytes > 0);
        }
        if !report.notes.iter().any(|n| n.contains("parse limit")) {
            let (full, full_report) = Redactor::apply_with_report(set, &raw, &mut Pseudonyms::new());
            prop_assert_eq!(&clean, &full);
            prop_assert_eq!(&report, &full_report);
        }
        let bytes = clean.encode().expect("encodes");
        prop_assert_eq!(RawMessage::parse(bytes).expect("redacted parses"), clean);
    }
}
