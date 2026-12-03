//! Schema set exe-103-457 on the protocol map's message mockups and on random
//! messages. Every mockup parses and re-encodes byte for byte under the set's hints, the schema set's and
//! the generated `HINTS` alike; once it follows the set's conventions it decodes with no anomaly and no
//! unknown field and round-trips through the generated types, and so do random canonical messages of
//! every type. A payload of the set's messages keeps its Floats and Results through redaction. All
//! values are fake.

mod common;

use std::collections::BTreeMap;
use std::sync::OnceLock;

use common::catalog;
use libretrv_codec::bytes::Bytes;
use libretrv_codec::generated::exe_103_457::{
    self as proto, AnyMessage, AuthSessionData, HINTS, NetNm, decode_any, net_events,
};
use libretrv_codec::schema::{
    BlobTransform, ConstValue, FieldDef, FieldKind, ForceWire, IntType, MessageDef, MessageRole,
    SchemaSet,
};
use libretrv_codec::{
    DecodedMessage, DecodedValue, EnvelopePayload, F32Bits, F64Bits, Hint, Message, Pseudonyms,
    RawField, RawMessage, RawValue, Redactor, ResultValue, WireHints, decode, encode_fields,
    parse_fields, split_messages, split_messages_hinted,
};
use proptest::prelude::*;

const MOCKUPS: &str = include_str!("fixtures/protocol-map/messages.txt");

/// What the mockup generator (protocol-map pipeline, outside this repository) puts in every Class
/// field: an empty WORLD_READY, a registered type without fields.
const PLACEHOLDER: u32 = 0x01FD_6115;

/// WORLD_ZONE_STATE: its field 0 is a list of structs that name no type, so each item is laid out by
/// the type its id names.
const ZONE_STATE: u32 = 0x0878_37A2;

fn set() -> &'static SchemaSet {
    catalog()
        .schema_set("exe-103-457")
        .expect("schema set exe-103-457")
}

/// The mockups, one per type the 103-457 exe registers, and their bytes.
fn mockup_lines() -> Vec<(u32, Vec<u8>)> {
    MOCKUPS
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(|line| {
            let mut parts = line.split(' ');
            let id = parts
                .next()
                .and_then(|id| id.strip_prefix("0x"))
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .expect("a type id");
            // The generator's flag for a mockup read whole without hints.
            parts.next();
            let bytes = hex::decode(parts.next().expect("hex")).expect("hex");
            (id, bytes)
        })
        .collect()
}

/// The mockup of type `id`, parsed under the set's generated hints.
fn mockup(id: u32) -> &'static RawMessage {
    static PARSED: OnceLock<BTreeMap<u32, RawMessage>> = OnceLock::new();
    PARSED
        .get_or_init(|| {
            mockup_lines()
                .into_iter()
                .map(|(id, bytes)| {
                    let raw = RawMessage::parse_hinted(Bytes::from(bytes), &HINTS)
                        .unwrap_or_else(|e| panic!("0x{id:08X}: {e}"));
                    (id, raw)
                })
                .collect()
        })
        .get(&id)
        .unwrap_or_else(|| panic!("no mockup of 0x{id:08X}"))
}

/// An entity as S1 lays them out (as in tests/p1_103_455.rs): component 0 with a fake name as field 2 of
/// its second section, then one more component.
fn entity(name: &str) -> Vec<u8> {
    let mut body = vec![
        0x08, 0x00, 0x20, 0x04, 0x1E, 0x0C, 0x30, 1, 2, 3, 0x10, 0x07, 0x28,
    ];
    body.push(u8::try_from(name.len()).expect("short name"));
    body.extend_from_slice(name.as_bytes());
    body.push(0x36);
    body.extend_from_slice(&1.5f64.to_le_bytes());
    body.push(0x1E);
    let mut components = vec![0x00, u8::try_from(body.len()).expect("short body")];
    components.extend_from_slice(&body);
    components.extend_from_slice(&[0x2E, 0x02, 0x00, 0x1E]);
    let mut out = vec![
        0x00,
        0x84,
        0x42,
        u8::try_from(components.len()).expect("short"),
    ];
    out.extend_from_slice(&components);
    out
}

/// A blob of `codec`, whose layout marks an entity's name: an entity, compressed when the layout says so.
fn entity_blob(set: &SchemaSet, codec: &str) -> Bytes {
    let entity = entity("Zqmock");
    match set.blob(codec).and_then(|b| b.transform) {
        Some(BlobTransform::Zlib) => {
            use flate2::{Compress, Compression, FlushCompress};
            let mut z = Compress::new(Compression::fast(), true);
            let mut out = Vec::with_capacity(entity.len() + 64);
            z.compress_vec(&entity, &mut out, FlushCompress::Sync)
                .expect("compresses");
            Bytes::from(out)
        }
        None => Bytes::from(entity),
    }
}

fn constant(value: &ConstValue, force: Option<ForceWire>) -> RawValue {
    match value {
        ConstValue::Int(v) => force
            .and_then(|f| RawValue::forced(*v, f))
            .or_else(|| RawValue::from_int(*v))
            .expect("the constant fits"),
        ConstValue::Bool(true) => RawValue::One,
        ConstValue::Bool(false) => RawValue::Zero,
        ConstValue::Str(s) => RawValue::Bytes(Bytes::copy_from_slice(s.as_bytes())),
        ConstValue::Bytes(b) => RawValue::Bytes(Bytes::copy_from_slice(b)),
    }
}

/// The mockup of `def`'s type as the set's conventions have it, which the mockup generator does not
/// know: a struct field that names its type carries that type's mockup instead of the placeholder, a
/// field with a constant carries the constant, a blob that marks an entity's name carries an entity,
/// and an envelope carries the mockup of its inner type `inner` (else its first).
fn fitted(set: &SchemaSet, def: &MessageDef, inner: Option<&str>) -> RawMessage {
    let mut raw = mockup(def.type_id().expect("a type")).clone();
    for field in &mut raw.fields {
        let Some(fd) = def.field(field.num) else {
            continue;
        };
        let value = match (&fd.const_value, &fd.kind) {
            (Some(value), _) => constant(value, fd.force_wire),
            (None, FieldKind::Blob { codec }) if !set.blob_marks(codec).is_empty() => {
                RawValue::Bytes(entity_blob(set, codec))
            }
            (None, kind) => fit_value(set, kind, field.value.clone()),
        };
        *field = RawField::new(field.num, value);
    }
    if let Some(env) = &def.envelope {
        let name = inner.unwrap_or(env.inner[0].as_str());
        let inner = fitted(set, set.message(name).expect("inner type"), None);
        for field in &mut raw.fields {
            if field.num == env.payload_field {
                *field = RawField::nested(field.num, &inner.fields);
            } else if field.num == env.type_field {
                *field = RawField::uint(field.num, u64::from(inner.type_id));
            }
        }
    }
    raw
}

fn fit_value(set: &SchemaSet, kind: &FieldKind, value: RawValue) -> RawValue {
    match (kind, value) {
        (
            FieldKind::Struct {
                message: Some(name),
            },
            RawValue::Struct(placeholder),
        ) => {
            assert_eq!(placeholder.type_id, PLACEHOLDER);
            RawValue::Struct(fitted(set, set.message(name).expect("struct type"), None))
        }
        (FieldKind::List { items }, RawValue::List(values)) => RawValue::List(
            values
                .into_iter()
                .map(|value| fit_value(set, items, value))
                .collect(),
        ),
        (_, value) => value,
    }
}

/// The envelopes that carry the inner type `name`.
fn carriers<'s>(set: &'s SchemaSet, name: &str) -> Vec<&'s MessageDef> {
    set.messages()
        .filter(|m| {
            m.envelope
                .as_ref()
                .is_some_and(|env| env.inner.iter().any(|n| n == name))
        })
        .collect()
}

/// `raw` as the only item of WORLD_ZONE_STATE's list of structs, where its own id picks its layout.
fn embedded_in_zone_state(raw: RawMessage) -> RawMessage {
    RawMessage {
        type_id: ZONE_STATE,
        fields: vec![RawField::list(0, vec![RawValue::Struct(raw)])],
    }
}

/// Fields the schema does not name, in `decoded` and every struct, list and inner message in it.
fn unknown_fields(decoded: &DecodedMessage) -> usize {
    decoded.unknown.len()
        + decoded
            .fields
            .iter()
            .map(|f| unknown_in(&f.value))
            .sum::<usize>()
}

fn unknown_in(value: &DecodedValue) -> usize {
    match value {
        DecodedValue::Embedded(m) | DecodedValue::Inner(m) => unknown_fields(m),
        DecodedValue::Struct {
            fields, unknown, ..
        } => unknown.len() + fields.iter().map(|f| unknown_in(&f.value)).sum::<usize>(),
        DecodedValue::List(items) => items.iter().map(unknown_in).sum(),
        _ => 0,
    }
}

/// Every mockup parses under the schema set's hints and under the generated `HINTS` to the same fields,
/// and re-encodes byte for byte.
#[test]
fn every_mockup_parses_under_both_hints() {
    let set = set();
    let mut checked = 0;
    for (id, bytes) in mockup_lines() {
        let by_set = RawMessage::parse_hinted(Bytes::from(bytes.clone()), set)
            .unwrap_or_else(|e| panic!("0x{id:08X}: {e}"));
        let by_table = RawMessage::parse_hinted(Bytes::from(bytes.clone()), &HINTS)
            .unwrap_or_else(|e| panic!("0x{id:08X}: {e}"));
        assert_eq!(by_set, by_table, "0x{id:08X}");
        assert_eq!(by_set.type_id, id);
        assert_eq!(by_set.encode().expect("encodes"), bytes, "0x{id:08X}");
        checked += 1;
    }
    assert_eq!(checked, 429);
}

/// The schema set's hints and the generated table agree on every field of every type: 61 Floats and 18
/// Results, all at the top of their types.
#[test]
fn the_set_and_the_generated_table_agree() {
    let set = set();
    let mut hinted = BTreeMap::new();
    for t in set.types().chain(set.inner_types()) {
        let last = set
            .message(&t.name)
            .and_then(|m| m.fields.last())
            .map_or(0, |f| f.num);
        for num in 0..=last + 8 {
            let ours = WireHints::kind(set, t.id, num);
            assert_eq!(ours, HINTS.kind(t.id, num), "{} field {num}", t.name);
            if let Some(hint) = ours {
                *hinted.entry(format!("{hint:?}")).or_insert(0) += 1;
            }
        }
    }
    assert_eq!(
        hinted,
        BTreeMap::from([("Float".to_owned(), 61), ("Result".to_owned(), 18)])
    );
    assert_eq!(WireHints::kind(set, 0xDEAD_BEEF, 0), None);
    assert_eq!(HINTS.kind(0xDEAD_BEEF, 0), None);
    assert_eq!(
        WireHints::kind(set, 0x0354_E120, 6),
        Some(Hint::Float),
        "SD_ATLAS_JOIN, an inner type"
    );
}

/// The encoding.md section 2 regression under the set's own hints: a 0x004DBA16 (f0 Int64, f1 a
/// 0x008C7CE0 struct, f2 bytes) parses to its end marker with its declared fields only when the struct's
/// Floats are read as four bytes, and then decodes with no anomaly.
#[test]
fn the_004dba16_regression() {
    let set = set();
    let inner = mockup(0x008C_7CE0).encode().expect("encodes");
    let contents = &inner[8..];
    let mut body = vec![0x03, 0x92, 0x21, 0x57];
    libretrv_codec::wire::put_varint(&mut body, 0x008C_7CE0);
    body.extend_from_slice(contents);
    body.extend_from_slice(&[0x16, 0x04, 0x7a, 0x71, 0x00, 0x01, 0x0f]);
    let mut bytes = ((4 + body.len()) as u32).to_le_bytes().to_vec();
    bytes.extend_from_slice(&0x004D_BA16u32.to_le_bytes());
    bytes.extend_from_slice(&body);

    let by_set = RawMessage::parse_hinted(Bytes::from(bytes.clone()), set).expect("parses");
    let raw = RawMessage::parse_hinted(Bytes::from(bytes.clone()), &HINTS).expect("parses");
    assert_eq!(by_set, raw);
    assert_eq!(raw.encode().expect("encodes"), bytes);
    assert_eq!(
        raw.fields.iter().map(|f| f.num).collect::<Vec<_>>(),
        [0, 1, 2]
    );
    let nested = raw.fields[1].value.as_struct().expect("a struct");
    assert_eq!(nested.fields, mockup(0x008C_7CE0).fields);
    assert_eq!(
        nested.field(1).map(|f| &f.value),
        Some(&RawValue::F32(F32Bits::from_f32(10.5)))
    );

    let decoded = decode(set, &raw);
    assert!(decoded.anomalies.is_empty(), "{:?}", decoded.anomalies);
    assert_eq!(unknown_fields(&decoded), 0);
    match decoded.field("unknown_1") {
        Some(DecodedValue::Embedded(m)) => {
            assert_eq!(m.name.as_deref(), Some("EXE_008C7CE0"));
            assert!(matches!(m.field("unknown_1"), Some(DecodedValue::F32(v)) if *v == 10.5));
            assert!(matches!(m.field("unknown_0"), Some(DecodedValue::F64(v)) if *v == 20.25));
        }
        other => panic!("{other:?}"),
    }
    // The bytes are personal: never shown.
    assert!(matches!(
        decoded.field("unknown_2"),
        Some(DecodedValue::Sensitive(_))
    ));

    // Without hints the message does not parse, and the struct's fields run into field 8.
    assert!(RawMessage::parse(Bytes::from(bytes)).is_err());
    assert!(parse_fields(&Bytes::copy_from_slice(contents)).is_err());
}

/// Every mockup decodes with no anomaly and no unknown field once it follows the set's conventions
/// ([`fitted`]): a top-level type's as a message, an inner type's inside each envelope that carries it,
/// and a struct type's as an embedded struct. An envelope's payload decodes under the set's hints for
/// its inner type, so SD_ATLAS_JOIN, whose field 6 is a Float, decodes inside its envelope
/// too: 3 embedded.
#[test]
fn every_mockup_decodes_cleanly() {
    let set = set();
    let mut decoded_as = BTreeMap::new();
    for (id, _) in mockup_lines() {
        let def = set
            .embedded_message(id)
            .unwrap_or_else(|| panic!("0x{id:08X} is not in the set"));
        let mut messages = Vec::new();
        let how = match def.role {
            MessageRole::TopLevel(_) => {
                messages.push(fitted(set, def, None));
                "message"
            }
            _ if carriers(set, &def.name).is_empty() => {
                messages.push(embedded_in_zone_state(fitted(set, def, None)));
                "embedded"
            }
            _ => {
                for envelope in carriers(set, &def.name) {
                    messages.push(fitted(set, envelope, Some(&def.name)));
                }
                "in an envelope"
            }
        };
        for raw in messages {
            let bytes = raw.encode().expect("encodes");
            let reparsed = RawMessage::parse_hinted(Bytes::from(bytes), &HINTS).expect("parses");
            assert_eq!(reparsed, raw, "{}", def.name);
            let decoded = decode(set, &raw);
            assert!(
                decoded.anomalies.is_empty(),
                "{} ({how}): {:?}",
                def.name,
                decoded.anomalies
            );
            assert_eq!(unknown_fields(&decoded), 0, "{} ({how})", def.name);
        }
        *decoded_as.entry(how).or_insert(0) += 1;
    }
    assert_eq!(
        decoded_as,
        BTreeMap::from([("embedded", 3), ("in an envelope", 15), ("message", 411)])
    );
}

/// Every mockup, following the set's conventions, decodes into its generated type and encodes back to
/// the same fields: a top-level type through `decode_any`, an inner type through each envelope that
/// carries it (its struct types travel inside their holders).
#[test]
fn every_mockup_round_trips_typed() {
    let set = set();
    let (mut top, mut inner) = (0, 0);
    for msg in set.messages() {
        match msg.role {
            MessageRole::TopLevel(id) => {
                let raw = fitted(set, msg, None);
                let typed = decode_any(&raw).unwrap_or_else(|e| panic!("{}: {e}", msg.name));
                assert_eq!(typed.name(), Some(msg.name.as_str()));
                assert_eq!(typed.type_id(), id);
                assert_eq!(typed.to_raw(), raw, "{}", msg.name);
                top += 1;
            }
            MessageRole::Inner(id) => {
                for envelope in carriers(set, &msg.name) {
                    let raw = fitted(set, envelope, Some(&msg.name));
                    let back = match decode_any(&raw) {
                        Ok(AnyMessage::AuthSessionData(e)) => e.inner().map(|i| i.to_raw()),
                        Ok(AnyMessage::NetNm(e)) => e.inner().map(|i| i.to_raw()),
                        other => panic!("{}: {:?}", envelope.name, other.map(|m| m.type_id())),
                    }
                    .unwrap_or_else(|e| panic!("{} in {}: {e}", msg.name, envelope.name));
                    assert_eq!(back.type_id, id);
                    assert_eq!(back, fitted(set, msg, None), "{}", msg.name);
                    inner += 1;
                }
            }
            MessageRole::Struct => panic!("{} has no id", msg.name),
        }
    }
    assert_eq!((top, inner), (411, 16));
}

/// The schema examples kept from p1-103-455 parse under the set's hints, re-encode byte for byte, decode
/// with the anomalies their `clean` flag announces, and re-encode typed to the same bytes.
#[test]
fn schema_examples_round_trip() {
    let set = set();
    let mut checked = 0;
    for msg in set.messages() {
        for example in &msg.examples {
            let raw = RawMessage::parse_hinted(example.bytes.clone(), &HINTS)
                .unwrap_or_else(|e| panic!("{}: {e}", msg.name));
            assert_eq!(Some(raw.type_id), msg.type_id(), "{}", msg.name);
            assert_eq!(
                raw.encode().expect("encodes"),
                example.bytes,
                "{}",
                msg.name
            );
            let decoded = decode(set, &raw);
            assert_eq!(decoded.name.as_deref(), Some(msg.name.as_str()));
            assert_eq!(
                decoded.anomalies.is_empty(),
                example.clean,
                "{}: {} -> {:?}",
                msg.name,
                example.note,
                decoded.anomalies
            );
            match decode_any(&raw) {
                Ok(typed) => {
                    assert_eq!(typed.name(), Some(msg.name.as_str()));
                    assert_eq!(
                        typed.to_raw().encode().expect("encodes"),
                        example.bytes,
                        "{}: {}",
                        msg.name,
                        example.note
                    );
                }
                // WORLD_004DBA16's fake example puts its Int64 on wire 5.
                Err(err) => assert!(!example.clean, "{}: {err}", msg.name),
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 45);
}

/// The Floats, Doubles and Results' codes among `fields`, by field number.
fn numbers_in(fields: &[RawField]) -> Vec<(u32, RawValue)> {
    fields
        .iter()
        .filter_map(|f| match &f.value {
            RawValue::F32(_) | RawValue::F64(_) => Some((f.num, f.value.clone())),
            RawValue::Result(r) => Some((f.num, RawValue::Varint(r.code as u64))),
            _ => None,
        })
        .collect()
}

/// The inner message of an envelope of the set, its payload parsed under the generated hints for the
/// inner type its type field names.
fn envelope_inner(set: &SchemaSet, raw: &RawMessage) -> Option<RawMessage> {
    let env = set.message_by_id(raw.type_id)?.envelope.as_ref()?;
    let type_id = raw
        .field(env.type_field)
        .and_then(|f| f.value.as_int())
        .and_then(|v| u32::try_from(v).ok())?;
    let payload = raw.field(env.payload_field)?.value.as_bytes()?;
    let fields = EnvelopePayload(payload.clone())
        .parse_hinted(type_id, &HINTS)
        .expect("the payload parses under the hints");
    Some(RawMessage { type_id, fields })
}

/// Redaction splits a payload under the set's hints, and parses an envelope's payload under them for
/// the inner type its type field names: the top-level mockups, and every inner type's inside each
/// envelope that carries it, are all kept, their Floats, Doubles and Results' codes unchanged, inner ones
/// included. Without hints a split loses 31 of the 425 messages, and SD_ATLAS_JOIN's payload, whose field
/// 6 is a Float, does not parse.
#[test]
fn redaction_keeps_floats_and_results() {
    let set = set();
    let mut messages: Vec<RawMessage> = set
        .messages()
        .filter(|m| matches!(m.role, MessageRole::TopLevel(_)) && m.envelope.is_none())
        .map(|m| fitted(set, m, None))
        .collect();
    for inner in set
        .messages()
        .filter(|m| matches!(m.role, MessageRole::Inner(_)))
    {
        for envelope in carriers(set, &inner.name) {
            messages.push(fitted(set, envelope, Some(&inner.name)));
        }
    }
    assert_eq!(messages.len(), 425);
    let mut payload = Vec::new();
    for raw in &messages {
        raw.encode_into(&mut payload).expect("encodes");
    }
    let unhinted_failures = split_messages(payload.clone())
        .filter(|item| item.message.is_err())
        .count();
    assert_eq!(unhinted_failures, 31);
    let atlas = messages
        .iter()
        .find(|raw| envelope_inner(set, raw).is_some_and(|inner| inner.type_id == 0x0354_E120))
        .expect("SD_ATLAS_JOIN in an envelope");
    let env = set
        .message_by_id(atlas.type_id)
        .and_then(|m| m.envelope.as_ref())
        .expect("an envelope");
    let atlas_payload = atlas
        .field(env.payload_field)
        .and_then(|f| f.value.as_bytes())
        .expect("a payload");
    assert!(parse_fields(atlas_payload).is_err());

    let mut pseudonyms = Pseudonyms::new();
    let (out, report) = Redactor::apply_payload(set, payload, &mut pseudonyms);
    assert_eq!(report.dropped_bytes, 0, "{:?}", report.notes);
    let back: Vec<RawMessage> = split_messages_hinted(out, &HINTS)
        .map(|item| item.message.expect("parses"))
        .collect();
    assert_eq!(back.len(), messages.len());
    let (mut kept, mut inner_kept) = (0, 0);
    for (before, after) in messages.iter().zip(&back) {
        assert_eq!(before.type_id, after.type_id);
        let numbers = numbers_in(&before.fields);
        assert_eq!(
            numbers,
            numbers_in(&after.fields),
            "0x{:08X}",
            before.type_id
        );
        kept += numbers.len();
        if let Some(inner) = envelope_inner(set, before) {
            let again = envelope_inner(set, after).expect("still an envelope");
            assert_eq!(inner.type_id, again.type_id);
            let numbers = numbers_in(&inner.fields);
            assert_eq!(
                numbers,
                numbers_in(&again.fields),
                "0x{:08X}",
                inner.type_id
            );
            inner_kept += numbers.len();
        }
    }
    // 60 Floats, 13 Doubles and 17 Results at the top level; inside the envelopes, SD_ATLAS_JOIN's Float.
    assert_eq!((kept, inner_kept), (90, 1));
}

/// The generated `net_events` module holds the set's 439 events, their components and parameter lists.
#[test]
fn net_events_are_generated() {
    let set = set();
    assert_eq!(net_events::SIGNATURES.len(), 439);
    assert_eq!(set.net_events().count(), 439);
    for (signature, def) in net_events::SIGNATURES.iter().zip(set.net_events()) {
        assert_eq!(signature.name, def.name);
        assert_eq!(signature.component, def.component, "{}", def.name);
        let lists = |lists: &[&[libretrv_codec::schema::ParamKind]]| -> Vec<Vec<_>> {
            lists.iter().map(|l| l.to_vec()).collect()
        };
        assert_eq!(lists(signature.handled), def.params_handled, "{}", def.name);
        assert_eq!(lists(signature.sent), def.params_sent, "{}", def.name);
    }
    for (name, component) in [
        (net_events::names::SET_CLASS, Some(10)),
        (net_events::names::SET_INPUT, Some(18)),
        (net_events::names::FINISH_PING, Some(84)),
        (net_events::names::MOVEMENT_UPDATE, Some(28)),
        // One component each: the owners of overlapping vtables are dropped.
        (net_events::names::SET_ROTATION_LOCAL, Some(23)),
        (net_events::names::SET_MODE, Some(47)),
        (net_events::names::COOLDOWN_COMPLETE, None),
    ] {
        assert_eq!(net_events::component(name), component, "{name}");
    }
    assert_eq!(net_events::component("Ping"), None, "S7 only");
    // The trade and market signatures read again by hand, where the exe export was wrong.
    use libretrv_codec::schema::ParamKind::{Int, Int64, String};
    let signature = |name: &str| {
        let event = net_events::SIGNATURES.iter().find(|e| e.name == name);
        let event = event.unwrap_or_else(|| panic!("{name}"));
        (event.component, event.handled, event.sent)
    };
    let none: &[&[libretrv_codec::schema::ParamKind]] = &[];
    assert_eq!(
        signature("GetSpecificListingDetailsInternal"),
        (None, none, &[&[Int64, String, String][..]][..])
    );
    assert_eq!(
        signature("InitiateTrade"),
        (Some(113), &[&[][..]][..], &[&[Int64, Int64][..]][..])
    );
    assert_eq!(
        signature("TradeTerminated"),
        (Some(30), &[&[Int, Int][..]][..], none)
    );
}

// random canonical messages

/// A small deterministic generator (xorshift64*) driven by a proptest seed.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
}

fn int_value(rng: &mut Rng, ty: IntType) -> i128 {
    let (min, max) = (ty.min(), ty.max());
    match rng.below(6) {
        0 => 0,
        1 => 1,
        2 => min,
        3 => max,
        4 if ty.is_signed() => -1,
        _ => {
            let span = (max - min) as u128;
            let pick = (u128::from(rng.next()) << 64 | u128::from(rng.next())) % (span + 1);
            min + pick as i128
        }
    }
}

fn int_raw(value: i128, force: Option<ForceWire>) -> RawValue {
    force
        .and_then(|f| RawValue::forced(value, f))
        .or_else(|| RawValue::from_int(value))
        .expect("int fits")
}

fn text(rng: &mut Rng) -> String {
    const CHARS: &[&str] = &["a", "Z", "0", " ", "-", "é", "語", "\u{1F600}", "<", "&"];
    (0..rng.below(12))
        .map(|_| CHARS[rng.below(CHARS.len() as u64) as usize])
        .collect()
}

fn bytes(rng: &mut Rng) -> Bytes {
    (0..rng.below(24))
        .map(|_| rng.next() as u8)
        .collect::<Vec<u8>>()
        .into()
}

fn any_value(rng: &mut Rng) -> RawValue {
    match rng.below(6) {
        0 => RawValue::Zero,
        1 => RawValue::One,
        2 => RawValue::Zigzag(rng.next() as i64),
        3 => RawValue::Varint(rng.next()),
        4 => RawValue::Bytes(bytes(rng)),
        _ => RawValue::F64(F64Bits::from_bits(rng.next())),
    }
}

/// A type id no type of the set has, so that a struct of it reads without hints.
fn unknown_type_id(rng: &mut Rng, set: &SchemaSet) -> u32 {
    loop {
        let id = rng.next() as u32;
        if set.embedded_message(id).is_none() {
            return id;
        }
    }
}

/// A canonical value for one occurrence of `fd`.
fn field_value(
    rng: &mut Rng,
    set: &SchemaSet,
    msg: &MessageDef,
    fd: &FieldDef,
    depth: usize,
) -> RawValue {
    kind_value(rng, set, msg, &fd.kind, fd.force_wire, depth)
}

/// A canonical value of `kind`: a field's, or a list item's.
fn kind_value(
    rng: &mut Rng,
    set: &SchemaSet,
    msg: &MessageDef,
    kind: &FieldKind,
    force: Option<ForceWire>,
    depth: usize,
) -> RawValue {
    match kind {
        FieldKind::Int { ty, .. } => int_raw(int_value(rng, *ty), force),
        FieldKind::Bool => {
            if rng.chance(50) {
                RawValue::One
            } else {
                RawValue::Zero
            }
        }
        FieldKind::String => RawValue::Bytes(Bytes::from(text(rng))),
        FieldKind::Bytes | FieldKind::Blob { .. } => RawValue::Bytes(bytes(rng)),
        FieldKind::Message { name } => {
            let nested = set.message(name).expect("nested message");
            RawValue::Bytes(Bytes::from(encode_fields(&fields_for(
                rng,
                set,
                nested,
                depth + 1,
            ))))
        }
        FieldKind::EnvelopePayload => {
            let env = msg.envelope.as_ref().expect("envelope");
            let inner = &env.inner[rng.below(env.inner.len() as u64) as usize];
            let inner = set.message(inner).expect("inner message");
            RawValue::Bytes(Bytes::from(encode_fields(&fields_for(
                rng,
                set,
                inner,
                depth + 1,
            ))))
        }
        // Canonical as typed encoding writes them: 0 and 1 (bit for bit) as wires 0 and 1.
        FieldKind::F32 => match rng.below(4) {
            0 => RawValue::Zero,
            1 => RawValue::One,
            _ => match rng.next() as u32 {
                bits if bits == 0 || bits == 1.0f32.to_bits() => {
                    RawValue::F32(F32Bits::from_f32(-0.0))
                }
                bits => RawValue::F32(F32Bits::from_bits(bits)),
            },
        },
        FieldKind::F64 => match rng.below(4) {
            0 => RawValue::Zero,
            1 => RawValue::One,
            _ => match rng.next() {
                bits if bits == 0 || bits == 1.0f64.to_bits() => {
                    RawValue::F64(F64Bits::from_f64(-0.0))
                }
                bits => RawValue::F64(F64Bits::from_bits(bits)),
            },
        },
        FieldKind::Byte => match rng.next() as u8 {
            0 => RawValue::Zero,
            1 => RawValue::One,
            byte => RawValue::Byte(byte),
        },
        FieldKind::Result => RawValue::Result(Box::new(ResultValue {
            code: rng.next() as i64,
            text: bytes(rng),
        })),
        FieldKind::Struct { message } => match message.as_deref().and_then(|n| set.message(n)) {
            Some(def) => RawValue::Struct(RawMessage {
                type_id: def.type_id().expect("an embedded message has a type id"),
                fields: fields_for(rng, set, def, depth + 1),
            }),
            None => RawValue::Struct(RawMessage {
                type_id: unknown_type_id(rng, set),
                fields: vec![RawField::new(rng.below(8) as u32, any_value(rng))],
            }),
        },
        FieldKind::List { items } => RawValue::List(
            (0..rng.below(4))
                .map(|_| kind_value(rng, set, msg, items, None, depth + 1))
                .collect(),
        ),
        FieldKind::Any => any_value(rng),
    }
}

/// Canonical fields for `msg`: schema order, every required field, some optional and repeated ones, then
/// a few fields the schema does not name.
fn fields_for(rng: &mut Rng, set: &SchemaSet, msg: &MessageDef, depth: usize) -> Vec<RawField> {
    let mut fields = Vec::new();
    for fd in &msg.fields {
        let count = if fd.repeated {
            rng.below(4)
        } else if fd.optional {
            u64::from(rng.chance(60))
        } else {
            1
        };
        for _ in 0..count {
            fields.push(RawField::new(fd.num, field_value(rng, set, msg, fd, depth)));
        }
    }
    if depth == 0 {
        let unknown_base = msg.fields.iter().map(|f| f.num).max().map_or(0, |m| m + 1);
        for i in 0..rng.below(3) {
            fields.push(RawField::new(unknown_base + 100 + i as u32, any_value(rng)));
        }
    }
    fields
}

fn top_level(set: &SchemaSet) -> impl Iterator<Item = (&MessageDef, u32)> {
    set.messages().filter_map(|m| match m.role {
        MessageRole::TopLevel(id) => Some((m, id)),
        _ => None,
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn every_top_level_message_round_trips(seed in any::<u64>()) {
        let set = set();
        let mut rng = Rng::new(seed);
        for (msg, id) in top_level(set) {
            let raw = RawMessage { type_id: id, fields: fields_for(&mut rng, set, msg, 0) };
            let typed = decode_any(&raw).map_err(|e| TestCaseError::fail(format!("{}: {e}", msg.name)))?;
            prop_assert_eq!(typed.name(), Some(msg.name.as_str()));
            prop_assert_eq!(typed.type_id(), id);
            prop_assert_eq!(&typed.to_raw(), &raw, "{}", msg.name);
            let bytes = raw.encode().expect("encodes");
            let reparsed = RawMessage::parse_hinted(bytes, &HINTS)
                .map_err(|e| TestCaseError::fail(format!("{}: {e}", msg.name)))?;
            prop_assert_eq!(&reparsed, &raw);
            prop_assert_eq!(decode_any(&reparsed).expect("decodes"), typed);
        }
    }

    #[test]
    fn every_inner_message_round_trips(seed in any::<u64>()) {
        let set = set();
        let mut rng = Rng::new(seed);
        for envelope_name in ["AUTH_SESSION_DATA", "NET_NM"] {
            let envelope = set.message(envelope_name).expect("envelope");
            let env = envelope.envelope.as_ref().expect("envelope def");
            for inner_name in &env.inner {
                let inner = set.message(inner_name).expect("inner");
                let inner_id = inner.type_id().expect("inner id");
                let inner_raw = RawMessage { type_id: inner_id, fields: fields_for(&mut rng, set, inner, 0) };
                match envelope_name {
                    "AUTH_SESSION_DATA" => {
                        let wrapped = AuthSessionData {
                            body: EnvelopePayload::from_fields(&inner_raw.fields),
                            inner_type: Some(inner_id),
                            ..AuthSessionData::default()
                        };
                        let back = wrapped.inner().map_err(|e| TestCaseError::fail(format!("{inner_name}: {e}")))?;
                        prop_assert_eq!(back.type_id(), inner_id);
                        prop_assert_eq!(&back.to_raw(), &inner_raw, "{}", inner_name);
                        prop_assert_eq!(AuthSessionData::wrap(back), wrapped);
                    }
                    _ => {
                        let wrapped = NetNm {
                            body: EnvelopePayload::from_fields(&inner_raw.fields),
                            inner_type: inner_id,
                            ..NetNm::default()
                        };
                        let back = wrapped.inner().map_err(|e| TestCaseError::fail(format!("{inner_name}: {e}")))?;
                        prop_assert_eq!(&back.to_raw(), &inner_raw, "{}", inner_name);
                        prop_assert_eq!(NetNm::wrap(back), wrapped);
                    }
                }
            }
        }
    }
}

#[test]
fn every_type_has_a_generated_variant() {
    let set = set();
    let mut checked = 0;
    for (msg, id) in top_level(set) {
        assert_eq!(proto::type_name(id), Some(msg.name.as_str()));
        let empty = RawMessage::empty(id);
        match decode_any(&empty) {
            // Messages with required fields reject an empty body; the others decode.
            Ok(any) => assert!(!matches!(any, AnyMessage::Unknown(_)), "{}", msg.name),
            Err(libretrv_codec::TypedError::MissingField { message, .. }) => {
                assert_eq!(message, msg.name)
            }
            Err(other) => panic!("{}: {other}", msg.name),
        }
        checked += 1;
    }
    assert_eq!(checked, 411);
    assert_eq!(proto::type_name(0xDEAD_BEEF), None);
    assert_eq!(proto::SCHEMA_SET, set.name());
    assert_eq!(<proto::Exe008c7ce0 as Message>::TYPE_ID, 0x008C_7CE0);
    assert_eq!(<proto::World004dba16 as Message>::TYPE_ID, 0x004D_BA16);
    assert_eq!(<proto::SdAtlasJoin as Message>::TYPE_ID, 0x0354_E120);
}

#[test]
fn wrong_wires_are_typed_errors() {
    let mut raw = proto::WorldChannelJoin::default().to_raw();
    raw.fields = vec![RawField::text(0, "not a number")];
    assert!(matches!(
        decode_any(&raw),
        Err(libretrv_codec::TypedError::WireMismatch { wire: 6, .. })
    ));
    let mut raw = proto::AuthHandshake::default().to_raw();
    raw.fields.retain(|f| f.num != 0);
    assert!(matches!(
        decode_any(&raw),
        Err(libretrv_codec::TypedError::MissingField {
            field: "version",
            ..
        })
    ));
}
