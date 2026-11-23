//! Property tests of the parse limits. Whatever the input, the limits and the hints, no parser allocates
//! more field slots than `crate::limits` promises. A parse that fits the limits gives the same result as
//! one without limits. Slots are counted where parsing allocates them (`limits::field_vec`), per thread.
//!
//! These live inside the crate because the counter is test-only; the generator's fixture types (nested
//! structs, repeated nested structs, an optional envelope) are compiled in here for the same reason.

// The generated fixture, as `tests/gen_fixture.rs` includes it; `::trove_codec` paths resolve to this crate.
#[allow(dead_code)]
#[rustfmt::skip]
mod gen_fixture {
    include!(concat!(env!("OUT_DIR"), "/gen_fixture.rs"));
}

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::OnceLock;

use bytes::Bytes;
use proptest::prelude::*;
use trove_schema::{Catalog, SchemaSet};

use crate::decode::{DecodedMessage, DecodedValue, UnknownField};
use crate::generated::p1_103_453 as p1;
use crate::limits::{FieldBudget, ParseLimits, slots};
use crate::raw::{
    Anomaly, F64Bits, FieldsError, Hint, RawField, RawMessage, RawValue, Split, WireHints,
    parse_fields, parse_fields_hinted, parse_fields_hinted_with, parse_fields_with, scan_fields,
    scan_fields_hinted, scan_fields_hinted_with, scan_fields_with, split_messages,
    split_messages_hinted_with, split_messages_with,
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

/// A field tree: leaf values of every wire, nested sequences (wire 6), structs (wire 23) and lists
/// (wire 31).
#[derive(Debug, Clone)]
enum Tree {
    Leaf(RawValue),
    Nested(Vec<(u32, Tree)>),
    Struct(u32, Vec<(u32, Tree)>),
    List(Vec<Tree>),
}

fn leaf() -> impl Strategy<Value = RawValue> {
    prop_oneof![
        Just(RawValue::Zero),
        Just(RawValue::One),
        any::<i64>().prop_map(RawValue::Zigzag),
        any::<u64>().prop_map(RawValue::Varint),
        any::<u8>().prop_map(RawValue::Byte),
        any::<u64>().prop_map(|bits| RawValue::F64(F64Bits::from_bits(bits))),
        proptest::collection::vec(any::<u8>(), 0..12).prop_map(|b| RawValue::Bytes(Bytes::from(b))),
    ]
}

fn tree() -> impl Strategy<Value = Tree> {
    tree_of(any::<u32>(), 40)
}

/// A field tree whose structs take their type ids from `types`, with field numbers below `nums`.
fn tree_of(
    types: impl Strategy<Value = u32> + Clone + 'static,
    nums: u32,
) -> impl Strategy<Value = Tree> {
    leaf()
        .prop_map(Tree::Leaf)
        .prop_recursive(6, 96, 10, move |inner| {
            prop_oneof![
                proptest::collection::vec((0..nums, inner.clone()), 0..10).prop_map(Tree::Nested),
                (
                    types.clone(),
                    proptest::collection::vec((0..nums, inner.clone()), 0..6)
                )
                    .prop_map(|(type_id, fields)| Tree::Struct(type_id, fields)),
                proptest::collection::vec(inner, 0..6).prop_map(Tree::List),
            ]
        })
}

// Type ids and field numbers few enough that the hints of `hints()` often name them.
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

fn hints() -> impl Strategy<Value = HintMap> {
    proptest::collection::btree_map(
        (0..HINTED_TYPES, 0..HINTED_FIELDS),
        prop_oneof![Just(Hint::Float), Just(Hint::Result)],
        0..16,
    )
    .prop_map(HintMap)
}

/// The top level of a message: up to 24 fields, nested ones among them.
fn top_level() -> impl Strategy<Value = Vec<(u32, Tree)>> {
    proptest::collection::vec((0u32..40, tree()), 0..24)
}

fn to_fields(nodes: &[(u32, Tree)]) -> Vec<RawField> {
    nodes
        .iter()
        .map(|(num, node)| RawField::new(*num, to_value(node)))
        .collect()
}

fn to_value(node: &Tree) -> RawValue {
    match node {
        Tree::Leaf(value) => value.clone(),
        Tree::Nested(children) => {
            RawValue::Bytes(Bytes::from(crate::raw::encode_fields(&to_fields(children))))
        }
        Tree::Struct(type_id, children) => RawValue::Struct(RawMessage {
            type_id: *type_id,
            fields: to_fields(children),
        }),
        Tree::List(items) => RawValue::List(items.iter().map(to_value).collect()),
    }
}

/// Field slots of fields, the contents of their structs and lists included.
fn slots(fields: &[RawField]) -> usize {
    fields.iter().map(RawField::slots).sum()
}

/// Levels of structs and lists inside fields: 0 without any.
fn levels(fields: &[RawField]) -> usize {
    fields
        .iter()
        .map(|f| value_levels(&f.value))
        .max()
        .unwrap_or(0)
}

fn value_levels(value: &RawValue) -> usize {
    match value {
        RawValue::Struct(m) => 1 + levels(&m.fields),
        RawValue::List(items) => 1 + items.iter().map(value_levels).max().unwrap_or(0),
        _ => 0,
    }
}

/// Whether every vector of fields or items holds exactly the slots it allocated.
fn exact(fields: &[RawField]) -> bool {
    fields.iter().all(|f| exact_value(&f.value))
}

fn exact_value(value: &RawValue) -> bool {
    match value {
        RawValue::Struct(m) => m.fields.capacity() == m.fields.len() && exact(&m.fields),
        RawValue::List(items) => items.capacity() == items.len() && items.iter().all(exact_value),
        _ => true,
    }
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
/// (numbers 400 and up), plus the slots typed decoding parses below the top level and the depth it needs.
fn everything() -> impl Strategy<Value = (RawMessage, usize, usize)> {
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
            // Each struct and list among the fixture's own fields needs a level, and the points one.
            let mut depth = levels(&fields).max(1);
            let mut nested = slots(&first);
            depth = depth.max(1 + levels(&first));
            fields.push(RawField::nested(9, &first));
            for point in &repeated {
                nested += slots(point);
                depth = depth.max(1 + levels(point));
                fields.push(RawField::nested(10, point));
            }
            fields.extend(to_fields(&extra));
            (
                RawMessage {
                    type_id: Everything::TYPE_ID,
                    fields,
                },
                nested,
                depth,
            )
        })
}

// ------------------------------------------------------------------------------------- oracles

/// Whether a typed error is one of the parse limits.
fn is_limit_error(error: &TypedError) -> bool {
    match error {
        TypedError::TooManyFields { .. } => true,
        TypedError::Nested { error, .. } => error.is_limit(),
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
        DecodedValue::Inner(inner) | DecodedValue::Embedded(inner) => decoded_fields(inner),
        DecodedValue::Fields(fields) => unknown(fields),
        DecodedValue::List(items) => items.len() + items.iter().map(below).sum::<usize>(),
        _ => 0,
    }
}

/// Walks every wire-6 value that parses as a field sequence, and the contents of every struct and list,
/// depth first, through `budget`, as a decoder that knows no schema would. Returns the deepest level
/// reached.
fn walk(fields: &[RawField], budget: &mut FieldBudget) -> usize {
    let mut deepest = budget.depth();
    for field in fields {
        deepest = deepest.max(walk_value(&field.value, budget));
    }
    deepest
}

fn walk_value(value: &RawValue, budget: &mut FieldBudget) -> usize {
    match value {
        RawValue::Bytes(bytes) => match budget.parse_nested(bytes) {
            Ok(children) => budget.descend(|budget| walk(&children, budget)),
            Err(_) => budget.depth(),
        },
        RawValue::Struct(m) if budget.check_child_depth().is_ok() => {
            budget.descend(|budget| walk(&m.fields, budget))
        }
        RawValue::List(items) if budget.check_child_depth().is_ok() => budget.descend(|budget| {
            let mut deepest = budget.depth();
            for item in items {
                deepest = deepest.max(walk_value(item, budget));
            }
            deepest
        }),
        _ => budget.depth(),
    }
}

/// The top-level fields whose slots fit `max_fields`, as the decoder and the redactor keep them.
fn kept(fields: &[RawField], max_fields: usize) -> usize {
    let mut total = 0usize;
    fields
        .iter()
        .map(RawField::slots)
        .take_while(|slots| {
            total = total.saturating_add(*slots);
            total <= max_fields
        })
        .sum()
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
                prop_assert!(message.slots() <= limits.max_fields);
                prop_assert!(levels(&message.fields) <= limits.max_depth);
                prop_assert_eq!(message.fields.capacity(), message.fields.len());
                prop_assert!(exact(&message.fields));
                held += message.slots();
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
                (expected, Err(Anomaly::Body { error, .. })) if error.is_limit() => {
                    // A limit was passed before the end or the first error: a message that parses
                    // whole holds more slots or levels than the limits allow.
                    match error {
                        FieldsError::TooManyFields { limit } => {
                            prop_assert_eq!(*limit, limits.max_fields);
                            if let Ok(full) = expected {
                                prop_assert!(full.slots() > limits.max_fields);
                            }
                        }
                        FieldsError::TooDeep { limit } => {
                            prop_assert_eq!(*limit, limits.max_depth);
                            if let Ok(full) = expected {
                                prop_assert!(levels(&full.fields) > limits.max_depth);
                            }
                        }
                        other => prop_assert!(false, "{}", other),
                    }
                }
                (expected, got) => prop_assert_eq!(expected, got),
            }
        }
        // The walk stops at the limit exactly when an unlimited walk yields more items than it allows.
        let stopped = reference.len() > limits.max_messages;
        prop_assert_eq!(walk.stopped_at_limit(), stopped);
        prop_assert_eq!(items.len(), reference.len().min(limits.max_messages.saturating_add(1)));
    }

    /// One flat sequence (level 0, its structs and lists below it): never more than `max_fields` slots,
    /// exactly the slots kept, and the same fields as without limits whenever they fit.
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
        prop_assert_eq!(allocated, slots(&scan.fields));
        prop_assert!(exact(&scan.fields));
        // The fields kept are those without limits, up to where a limit stopped the scan.
        prop_assert!(scan.fields.len() <= full.fields.len());
        prop_assert_eq!(&scan.fields[..], &full.fields[..scan.fields.len()]);
        let fits = slots(&full.fields) <= limits.max_fields && levels(&full.fields) <= limits.max_depth;
        if full.outcome.is_ok() && fits {
            prop_assert_eq!(scan.fields.len(), full.fields.len());
        }
        if scan.fields.len() == full.fields.len() && scan.outcome == full.outcome {
            prop_assert_eq!(scan.consumed, full.consumed);
        } else {
            prop_assert!(scan.outcome.as_ref().is_err_and(FieldsError::is_limit), "{:?}", scan.outcome);
        }

        let (parsed, allocated) = counted(|| parse_fields_with(&bytes, limits));
        match parsed {
            Ok(fields) => {
                prop_assert_eq!(allocated, slots(&fields));
                prop_assert!(exact(&fields));
                prop_assert_eq!(Ok(fields), parse_fields(&bytes));
            }
            Err(_) => prop_assert_eq!(allocated, 0, "a refused sequence allocates nothing"),
        }
    }

    /// Whatever hints make of the bytes (a Float's four bytes, a Result's code and text, or a misread),
    /// a hinted parse allocates within the limits as a plain one does: as a flat sequence, through a
    /// budget and as a message body, and a hinted parse that fits equals the unlimited hinted parse.
    #[test]
    fn hinted_parsing_allocates_within_the_limits(
        hints in hints(),
        type_id in 0..HINTED_TYPES,
        nodes in proptest::collection::vec((0..HINTED_FIELDS, tree_of(0..HINTED_TYPES, HINTED_FIELDS)), 0..24),
        edits in edits(),
        limits in limits(),
    ) {
        let bytes = Bytes::from(mutate(crate::raw::encode_fields(&to_fields(&nodes)), &edits));
        let unlimited = parse_fields_hinted(&bytes, type_id, &hints);

        let full = scan_fields_hinted(&bytes, type_id, &hints);
        let (scan, allocated) = counted(|| scan_fields_hinted_with(&bytes, type_id, &hints, limits));
        prop_assert!(allocated <= limits.max_fields);
        prop_assert_eq!(allocated, slots(&scan.fields));
        prop_assert!(exact(&scan.fields));
        prop_assert!(scan.fields.len() <= full.fields.len());
        prop_assert_eq!(&scan.fields[..], &full.fields[..scan.fields.len()]);

        let (parsed, allocated) = counted(|| parse_fields_hinted_with(&bytes, type_id, &hints, limits));
        match parsed {
            Ok(fields) => {
                prop_assert_eq!(allocated, slots(&fields));
                prop_assert!(exact(&fields));
                prop_assert_eq!(Ok(fields), unlimited.clone());
            }
            Err(_) => prop_assert_eq!(allocated, 0, "a refused sequence allocates nothing"),
        }

        let mut budget = FieldBudget::new(limits);
        let (nested, allocated) = counted(|| budget.parse_nested_hinted(&bytes, type_id, &hints));
        prop_assert!(allocated <= limits.max_fields);
        prop_assert_eq!(allocated, budget.used());
        if let Ok(fields) = nested {
            prop_assert_eq!(Ok(fields), unlimited.clone());
        }
        let mut budget = FieldBudget::new(limits);
        let (scan, allocated) = counted(|| budget.scan_nested_hinted(&bytes, type_id, &hints));
        prop_assert_eq!(allocated, slots(&scan.fields));
        prop_assert_eq!(allocated, budget.used());
        prop_assert!(scan.fields.len() <= full.fields.len());
        prop_assert_eq!(&scan.fields[..], &full.fields[..scan.fields.len()]);

        let mut payload = ((4 + bytes.len()) as u32).to_le_bytes().to_vec();
        payload.extend_from_slice(&type_id.to_le_bytes());
        payload.extend_from_slice(&bytes);
        let (items, allocated): (Vec<Split>, usize) =
            counted(|| split_messages_hinted_with(payload, &hints, limits).collect());
        let held: usize = items.iter().filter_map(|i| i.message.as_ref().ok()).map(RawMessage::slots).sum();
        prop_assert!(allocated <= limits.max_fields);
        prop_assert_eq!(allocated, held);
        if let Some(Ok(message)) = items.first().map(|item| &item.message) {
            prop_assert_eq!(Ok(message.fields.clone()), unlimited);
        }
    }

    /// A schema-free walker parsing every nested sequence through one budget never allocates more than the
    /// budget allows across all levels, never parses below `max_depth`, and charges what it allocates.
    #[test]
    fn nested_parsing_stays_within_the_budget(nodes in top_level(), limits in limits()) {
        let fields = to_fields(&nodes);
        let own = slots(&fields);
        let mut budget = FieldBudget::new(limits);
        if budget.charge(own).is_err() {
            prop_assert!(own > limits.max_fields);
            prop_assert_eq!(budget.used(), 0);
            return Ok(());
        }
        let (deepest, allocated) = counted(|| walk(&fields, &mut budget));
        prop_assert!(own + allocated <= limits.max_fields);
        prop_assert_eq!(own + allocated, budget.used());
        prop_assert!(deepest <= limits.max_depth);
        prop_assert_eq!(budget.depth(), 0);
    }

    /// Typed decoding of a message with nested structs stays within `max_fields` slots, top level
    /// included, and spends none on an owned message's top level. A message that fits decodes as without
    /// limits; one that does not gives a limit error.
    #[test]
    fn typed_decoding_allocates_within_the_limits(
        (raw, nested, depth) in everything(),
        limits in limits(),
    ) {
        let unlimited = Everything::from_raw(&raw).expect("the fixture decodes");
        let fits = raw.slots() + nested <= limits.max_fields && limits.max_depth >= depth;

        let (borrowed, allocated) = counted(|| Everything::from_raw_with(&raw, limits));
        prop_assert!(allocated <= limits.max_fields, "borrowed: {} slots", allocated);
        let (owned, allocated_owned) = counted(|| Everything::from_raw_owned(raw.clone(), limits));
        prop_assert!(
            raw.slots() + allocated_owned <= limits.max_fields || allocated_owned == 0,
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
        let fits = 2 + slots(&fields) <= limits.max_fields && limits.max_depth > levels(&fields);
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
        prop_assert!(allocated <= limits.max_fields.saturating_sub(raw.slots()));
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
        (raw, _, _) in everything(),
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
        (everything, _, _) in everything(),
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
            let kept = kept(&raw.fields, limits.max_fields);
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
        prop_assert!(clean.slots() <= limits.max_fields);
        if raw.slots() > limits.max_fields {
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
