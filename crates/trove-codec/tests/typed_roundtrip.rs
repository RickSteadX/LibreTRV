//! Typed round trips for every generated message: random canonical raw messages built from the schema
//! decode into their generated types and encode back to the same fields and bytes.

mod common;

use common::p1;
use proptest::prelude::*;
use trove_codec::bytes::Bytes;
use trove_codec::generated::p1_103_453::{
    self as proto, AnyMessage, AuthSessionData, NetNm, decode_any,
};
use trove_codec::schema::{
    FieldDef, FieldKind, ForceWire, IntType, MessageDef, MessageRole, SchemaSet,
};
use trove_codec::{
    F32Bits, F64Bits, Message, RawField, RawMessage, RawValue, ResultValue, encode_fields,
};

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
            // Any inner type of the envelope (or garbage the typed layer keeps as opaque bytes).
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
                type_id: rng.next() as u32,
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
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn every_top_level_message_round_trips(seed in any::<u64>()) {
        let set = p1();
        let mut rng = Rng::new(seed);
        for (msg, id) in top_level(set) {
            let raw = RawMessage { type_id: id, fields: fields_for(&mut rng, set, msg, 0) };
            let typed = decode_any(&raw).map_err(|e| TestCaseError::fail(format!("{}: {e}", msg.name)))?;
            prop_assert_eq!(typed.name(), Some(msg.name.as_str()));
            prop_assert_eq!(typed.type_id(), id);
            prop_assert_eq!(&typed.to_raw(), &raw, "{}", msg.name);
            let bytes = raw.encode().expect("encodes");
            let reparsed = RawMessage::parse(bytes.clone()).map_err(|e| TestCaseError::fail(format!("{}: {e}", msg.name)))?;
            prop_assert_eq!(&reparsed, &raw);
            prop_assert_eq!(decode_any(&reparsed).expect("decodes"), typed);
        }
    }

    #[test]
    fn every_inner_message_round_trips(seed in any::<u64>()) {
        let set = p1();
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
                            body: trove_codec::EnvelopePayload::from_fields(&inner_raw.fields),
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
                            body: trove_codec::EnvelopePayload::from_fields(&inner_raw.fields),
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
    let set = p1();
    for (msg, id) in top_level(set) {
        assert_eq!(proto::type_name(id), Some(msg.name.as_str()));
        let empty = RawMessage::empty(id);
        match decode_any(&empty) {
            // Messages with required fields reject an empty body; the others decode.
            Ok(any) => assert!(!matches!(any, AnyMessage::Unknown(_)), "{}", msg.name),
            Err(trove_codec::TypedError::MissingField { message, .. }) => {
                assert_eq!(message, msg.name)
            }
            Err(other) => panic!("{}: {other}", msg.name),
        }
    }
    assert_eq!(proto::type_name(0xDEAD_BEEF), None);
    assert!(matches!(
        decode_any(&RawMessage::empty(0xDEAD_BEEF)),
        Ok(AnyMessage::Unknown(_))
    ));
    assert_eq!(proto::SCHEMA_SET, set.name());
    assert_eq!(<proto::AuthLogin as Message>::TYPE_ID, 0x06BC_3345);
    assert_eq!(<proto::SdLoginFollowup as Message>::TYPE_ID, 0x0B2B_FF4C);
}

#[test]
fn wrong_wires_are_typed_errors() {
    let mut raw = proto::WorldChannelJoin::default().to_raw();
    raw.fields[0] = RawField::text(0, "not a number");
    assert!(matches!(
        decode_any(&raw),
        Err(trove_codec::TypedError::WireMismatch { wire: 6, .. })
    ));
    let mut raw = proto::AuthHandshake::default().to_raw();
    raw.fields.retain(|f| f.num != 0);
    assert!(matches!(
        decode_any(&raw),
        Err(trove_codec::TypedError::MissingField {
            field: "version",
            ..
        })
    ));
}
