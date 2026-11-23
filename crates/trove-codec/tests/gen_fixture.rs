//! The generator's fixture schema (`tests/fixtures/gen-fixture/`), generated at build time by `build.rs`
//! into `OUT_DIR`: every field kind and modifier compiles and round-trips, including those the
//! protocol's own schema set does not use yet (nested structs, repeated fields, bools, enums, keyword
//! field names, field names equal to the generated code's own locals, optional envelope payloads, forced
//! zigzag, doubles, floats, bytes and results, defaults, embedded structs named and unnamed, lists of
//! every kind, lists of lists, an envelope carrying a top-level type), the set's `HINTS` and its net
//! events.

// Included as a private module, so the generated API the tests do not call would count as dead code.
#[allow(dead_code)]
#[rustfmt::skip]
mod gen_fixture {
    include!(concat!(env!("OUT_DIR"), "/gen_fixture.rs"));
}

use std::collections::BTreeSet;
use std::path::PathBuf;

use gen_fixture::{
    AnyMessage, Box as Envelope, BoxA, BoxB, BoxInner, Empty, Everything, HINTS, Point, Tagged,
    decode_any, enums, net_events,
};
use trove_codec::bytes::Bytes;
use trove_codec::schema::{ParamKind, SchemaSet};
use trove_codec::{
    Blob, DecodedValue, F32Bits, F64Bits, FieldSet, Hint, Message, Pseudonyms, RawField,
    RawMessage, RawValue, Redactor, ResultValue, Secret, TypedError, WireHints, decode,
};

fn fixture_set() -> SchemaSet {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/gen-fixture");
    SchemaSet::load(dir).unwrap_or_else(|err| panic!("{err}"))
}

fn result(code: i64, text: &'static str) -> ResultValue {
    ResultValue {
        code,
        text: Bytes::from_static(text.as_bytes()),
    }
}

fn sample() -> Everything {
    Everything {
        count: 255,
        delta: i16::MIN,
        flag: false,
        label: "x".into(),
        blob_data: Blob::new("Opaque", vec![1, 2, 3]),
        raw: vec![9].into(),
        secret_raw: Secret::new(b"topsecret".to_vec()),
        who: "Alice Example".into(),
        owner: 1,
        point: Point {
            x: -1,
            y: i32::MAX,
            note: Some("n".into()),
            // Named like the generated code's own locals; must still decode into the right slots.
            field: Some(9),
            fields: Some("f".into()),
            ..Point::default()
        },
        points: vec![
            Point::default(),
            Point {
                x: 3,
                ..Point::default()
            },
        ],
        maybe: Some(1),
        tags: vec!["a".into(), "b".into()],
        whatever: RawValue::F64(F64Bits::from_f64(2.5)),
        mode: enums::mode::AUTO_SELECT,
        r#type: Some(0),
        ratio: F64Bits::from_f64(0.527),
        maybe_ratio: Some(F64Bits::from_bits(0x7FF8_0000_0000_0001)),
        tagged: Tagged {
            name: Secret::new("Bob Example".into()),
            id: Some(300),
            score: Some(F64Bits::from_f64(-1.5)),
            // A float inside an embedded struct, hinted under the struct's own id.
            heading: Some(F32Bits::from_f32(1.25)),
            ..Tagged::default()
        },
        opaque_struct: RawMessage {
            type_id: 0x0C4F_BF93,
            fields: vec![RawField::text(0, "opaque"), RawField::uint(1, 7)],
        },
        numbers: vec![-1, 0, 1, i32::MAX],
        tagged_list: Some(vec![
            Tagged::default(),
            Tagged {
                name: Secret::new("Carol Example".into()),
                unknown_fields: vec![RawField::uint(9, 2)],
                ..Tagged::default()
            },
        ]),
        names: vec![Secret::new("Dave Example".into())],
        grid: vec![vec![vec![F64Bits::from_f64(1.0)], Vec::new()], Vec::new()],
        point_list: vec![Point {
            y: -7,
            ..Point::default()
        }],
        private_tag: Some(Tagged {
            name: Secret::new("Erin Example".into()),
            ..Tagged::default()
        }),
        private_tags: vec![
            Tagged {
                name: Secret::new("Frank Example".into()),
                ..Tagged::default()
            },
            Tagged::default(),
        ],
        speed: F32Bits::from_f32(2.5),
        // Negative zero is no 0.0 to the exe's rule: it stays four bytes on wire 5.
        maybe_speed: Some(F32Bits::from_f32(-0.0)),
        level: 200,
        outcome: result(-3, "zq mock error"),
        private_outcome: Some(result(9, "Grace Example")),
        speeds: vec![
            F32Bits::from_f32(0.0),
            F32Bits::from_f32(1.0),
            F32Bits::from_f32(0.75),
        ],
        outcomes: Some(vec![ResultValue::default(), result(1, "Heidi Example")]),
        levels: vec![0, 1, 2, 255],
        // The schema's default, written all the same.
        scale: F32Bits::from_f32(1.5),
        retries: 7,
        greeting: "hi there".into(),
        tier: 2,
        weight: F64Bits::from_f64(0.25),
        enabled: false,
        magic: Bytes::from_static(&[1]),
        hush: Secret::new("Ivan Example".into()),
        zero_scale: F32Bits::from_f32(3.0),
        big_num: Some(true),
        unknown_fields: vec![RawField::uint(400, 1)],
    }
}

#[test]
fn defaults_use_the_constants() {
    let e = Everything::default();
    assert_eq!(
        (e.count, e.delta, e.flag, e.label.as_str()),
        (7, -3, true, "hi")
    );
    assert_eq!(e.blob_data.codec, "Opaque");
    assert!(e.points.is_empty() && e.tags.is_empty());
    assert_eq!((e.maybe, e.r#type, e.big_num), (None, None, None));
    assert_eq!(e.whatever, RawValue::Zero);
    assert_eq!(Point::default().note, None);
    assert_eq!(e.ratio.to_f64(), 0.0);
    assert_eq!(e.opaque_struct, RawMessage::empty(0));
    assert!(e.numbers.is_empty() && e.grid.is_empty() && e.tagged_list.is_none());
    // The new kinds without a default start empty; those with one start from it.
    assert_eq!((e.speed.to_bits(), e.level), (0, 0));
    assert_eq!(e.outcome, ResultValue::default());
    assert!(e.speeds.is_empty() && e.outcomes.is_none());
    assert_defaults(&e);
}

/// The fixture's schema defaults (fields 35 to 43).
fn assert_defaults(e: &Everything) {
    assert_eq!(
        (e.scale.to_f32(), e.retries, e.greeting.as_str(), e.tier),
        (1.5, -3, "hello", 2)
    );
    assert_eq!((e.weight.to_f64(), e.enabled), (0.25, true));
    assert_eq!(e.magic.as_ref(), &[0x0a, 0x0b]);
    assert_eq!(e.hush.expose(), "quiet");
    assert_eq!(e.zero_scale.to_bits(), 0);
}

#[test]
fn everything_round_trips() {
    let e = sample();
    let raw = e.to_raw();
    // Forced wires hold even for the values the value rule would send as wires 0 and 1.
    assert_eq!(
        raw.field(8).map(|f| f.value.clone()),
        Some(RawValue::Varint(1))
    );
    assert_eq!(
        raw.field(11).map(|f| f.value.clone()),
        Some(RawValue::Zigzag(1))
    );
    assert_eq!(raw.field(15).map(|f| f.value.clone()), Some(RawValue::Zero));
    assert_eq!(raw.fields.iter().filter(|f| f.num == 10).count(), 2);
    assert_eq!(raw.fields.iter().filter(|f| f.num == 12).count(), 2);
    assert_eq!(raw.fields.iter().filter(|f| f.num == 23).count(), 2);
    assert_eq!(raw.fields.last(), Some(&RawField::uint(400, 1)));
    // The new wires: a double, embedded structs (named and not) and lists.
    let wire = |num: u32| raw.field(num).map(|f| f.wire);
    assert_eq!(
        [16, 18, 19, 20, 22, 24].map(wire),
        [5, 23, 23, 31, 31, 31].map(Some)
    );
    assert_eq!(
        raw.field(18)
            .and_then(|f| f.value.as_struct())
            .map(|m| m.type_id),
        Some(<Tagged as Message>::TYPE_ID)
    );
    assert_eq!(
        raw.field(20).and_then(|f| f.value.as_list()),
        Some(
            &[
                RawValue::Zigzag(-1),
                RawValue::Zero,
                RawValue::One,
                RawValue::Varint(i32::MAX as u64),
            ][..]
        )
    );
    let bytes = raw.encode().expect("encodes");
    // Field 300, wire 1: tag 300 << 3 | 1 = 2401, the varint 0xe1 0x12.
    assert!(bytes.windows(2).any(|w| w == [0xe1, 0x12]));
    // The floats and results read back only with the set's hints.
    let back = RawMessage::parse_hinted(bytes, &HINTS).expect("parses");
    assert_eq!(back, raw);
    let back = Everything::from_raw(&back).expect("typed");
    assert_eq!(back, e);
    assert_eq!(back.to_fields(), raw.fields);
    match decode_any(&raw).expect("decodes") {
        AnyMessage::Everything(any) => assert_eq!(any, e),
        other => panic!("{:?}", other.name()),
    }
}

#[test]
fn nested_struct_errors_name_the_path() {
    let mut raw = sample().to_raw();
    let at = raw.fields.iter().position(|f| f.num == 9).expect("point");
    raw.fields[at] = RawField::nested(
        9,
        &[RawField::text(0, "not a number"), RawField::uint(1, 2)],
    );
    let err = Everything::from_raw(&raw).expect_err("bad nested field");
    assert_eq!(
        err.to_string(),
        "EVERYTHING.point: POINT.x: wire 6 does not carry an integer"
    );
    raw.fields[at] = RawField::bytes(9, vec![0xff]);
    assert!(matches!(
        Everything::from_raw(&raw),
        Err(trove_codec::TypedError::Nested { .. })
    ));
}

#[test]
fn embedded_struct_errors() {
    let mut raw = sample().to_raw();
    let at = raw.fields.iter().position(|f| f.num == 18).expect("tagged");
    // Another type id than the field's message.
    raw.fields[at] = RawField::embedded(18, RawMessage::empty(0x0000_0103));
    assert_eq!(
        Everything::from_raw(&raw)
            .expect_err("wrong type")
            .to_string(),
        "EVERYTHING.tagged: expected type 0x00000104, got 0x00000103"
    );
    // A struct whose fields do not fit its type.
    raw.fields[at] = RawField::embedded(
        18,
        RawMessage {
            type_id: 0x0000_0104,
            fields: vec![RawField::uint(0, 5)],
        },
    );
    assert_eq!(
        Everything::from_raw(&raw)
            .expect_err("bad field")
            .to_string(),
        "EVERYTHING.tagged: TAGGED.name: wire 3 does not carry a length-delimited value"
    );
    // Wrong wires for each new kind.
    for (num, kind) in [
        (16, "an f64"),
        (18, "an embedded struct"),
        (19, "an embedded struct"),
        (20, "a list"),
        (27, "a four-byte f32"),
        (29, "a byte"),
        (30, "a result"),
    ] {
        let mut raw = sample().to_raw();
        let at = raw.fields.iter().position(|f| f.num == num).expect("field");
        raw.fields[at] = RawField::bytes(num, vec![1]);
        match Everything::from_raw(&raw) {
            Err(TypedError::WireMismatch {
                wire: 6, kind: k, ..
            }) => assert_eq!(k, kind),
            other => panic!("field {num}: {other:?}"),
        }
    }
    // A list item that does not fit the item kind.
    let mut raw = sample().to_raw();
    let at = raw
        .fields
        .iter()
        .position(|f| f.num == 20)
        .expect("numbers");
    raw.fields[at] = RawField::list(20, vec![RawValue::One, RawValue::Varint(1 << 40)]);
    assert!(matches!(
        Everything::from_raw(&raw),
        Err(TypedError::OutOfRange {
            field: "numbers",
            ty: "i32",
            ..
        })
    ));
}

#[test]
fn embedded_structs_and_lists_respect_the_depth_limit() {
    let raw = sample().to_raw();
    let limits = |max_depth| trove_codec::ParseLimits {
        max_depth,
        ..trove_codec::ParseLimits::UNLIMITED
    };
    // The list of lists needs two levels below the body, the list of points two as well.
    assert!(Everything::from_raw_with(&raw, limits(2)).is_ok());
    let err = Everything::from_raw_with(&raw, limits(1)).expect_err("too deep");
    assert!(err.to_string().contains("parse limit of 1 level"), "{err}");
    let err = Everything::from_raw_with(&raw, limits(0)).expect_err("too deep");
    assert!(err.to_string().contains("parse limit of 0 level"), "{err}");
}

#[test]
fn debug_masks_sensitive_fields() {
    let debug = format!("{:?}", sample());
    assert!(!debug.contains("Alice"), "{debug}");
    assert!(!debug.contains("topsecret"), "{debug}");
    assert!(debug.contains("who: <personal 13 bytes>"), "{debug}");
    assert!(debug.contains("owner: <account_id>"), "{debug}");
    assert!(debug.contains("secret_raw: <secret 9 bytes>"), "{debug}");
    // Inside embedded structs and lists too; a marked struct or list prints one placeholder per value:
    // `None` when absent, one per element when repeated.
    for name in ["Bob", "Carol", "Dave", "Erin", "Frank"] {
        assert!(!debug.contains(name), "{name} in {debug}");
    }
    assert!(debug.contains("name: <personal 11 bytes>"), "{debug}");
    assert!(debug.contains("names: <personal>"), "{debug}");
    assert!(debug.contains("private_tag: Some(<personal>)"), "{debug}");
    assert!(
        debug.contains("private_tags: [<personal>, <personal>]"),
        "{debug}"
    );
    let absent = format!(
        "{:?}",
        Everything {
            private_tag: None,
            private_tags: Vec::new(),
            ..sample()
        }
    );
    assert!(absent.contains("private_tag: None"), "{absent}");
    assert!(absent.contains("private_tags: []"), "{absent}");
    assert!(debug.contains("ratio: 0.527"), "{debug}");
    // The new kinds: numbers print, an unmarked result shows its code and the size of its text, a marked
    // result one placeholder.
    for name in ["Grace", "Heidi", "Ivan", "quiet"] {
        assert!(!debug.contains(name), "{name} in {debug}");
    }
    for shown in [
        "speed: 2.5",
        "maybe_speed: Some(-0.0)",
        "level: 200",
        "outcome: ResultValue { code: -3, text: <13 bytes> }",
        "private_outcome: Some(<secret 13 bytes>)",
        "outcomes: Some(<personal>)",
        "hush: <secret 12 bytes>",
        "heading: Some(1.25)",
    ] {
        assert!(debug.contains(shown), "missing {shown:?} in {debug}");
    }
    let inner = format!(
        "{:?}",
        BoxA {
            secret_text: "hush".into(),
            ..BoxA::default()
        }
    );
    assert!(
        !inner.contains("hush") && inner.contains("<secret 4 bytes>"),
        "{inner}"
    );
}

#[test]
fn optional_envelope_payload() {
    match Envelope::default()
        .inner()
        .expect("an absent payload is an empty sequence")
    {
        BoxInner::Unknown(raw) => assert_eq!((raw.type_id, raw.fields.len()), (0, 0)),
        other => panic!("{:?}", other.type_id()),
    }
    let wrapped = Envelope::wrap(BoxA {
        secret_text: "s".into(),
        ..BoxA::default()
    });
    assert_eq!(wrapped.kind, Some(0x0000_0201));
    assert!(wrapped.payload.is_some());
    assert!(matches!(wrapped.inner(), Ok(BoxInner::BoxA(_))));
    assert!(format!("{wrapped:?}").contains("EnvelopePayload(<"));

    let b = Envelope::wrap(BoxB {
        unknown_fields: vec![RawField::uint(3, 9)],
    });
    match b.inner().expect("decodes") {
        BoxInner::BoxB(inner) => assert_eq!(inner.unknown_fields, vec![RawField::uint(3, 9)]),
        other => panic!("{:?}", other.type_id()),
    }
    let raw = b.to_raw();
    assert_eq!(Envelope::from_raw(&raw).expect("decodes"), b);
}

#[test]
fn enums_and_names() {
    assert_eq!(
        (enums::mode::OFF, enums::mode::ON, enums::mode::AUTO_SELECT),
        (0, 1, 7)
    );
    assert_eq!(enums::mode::name(7), Some("auto_select"));
    assert_eq!(enums::mode::name(3), None);
    assert_eq!(gen_fixture::type_name(0x0000_0101), Some("EVERYTHING"));
    assert_eq!(gen_fixture::SCHEMA_SET, "gen-fixture");
    assert_eq!(<Empty as Message>::NAME, "EMPTY");
}

#[test]
fn schema_decode_of_every_kind() {
    let set = fixture_set();
    let decoded = decode(&set, &sample().to_raw());
    // The sample overrides the constants: the decoder reports all four and still decodes everything.
    assert_eq!(
        decoded.anomalies,
        [
            "count: expected the constant 7, got 255",
            "delta: expected the constant -3, got -32768",
            "flag: expected the constant true",
            "label: expected the constant \"hi\"",
        ]
    );
    let display = decoded.to_string();
    for needle in [
        "0 count: 255",
        "1 delta: -32768",
        "2 flag: false",
        "4 blob_data: Opaque <3 bytes> 01 02 03",
        "6 secret_raw: <secret 9 bytes>",
        "7 who: <personal 13 bytes>",
        "8 owner: <account_id>",
        "9 point: POINT",
        "    0 x: -1",
        "    2 note: \"n\"",
        "    3 field: 9",
        "    4 fields: \"f\"",
        "13 whatever: 2.5 (wire 5)",
        "14 mode: 7 (auto_select)",
        "16 ratio: 0.527",
        "17 maybe_ratio: NaN",
        "18 tagged: embedded TAGGED 0x00000104",
        "    0 name: <personal 11 bytes>",
        "    1 id: 300",
        "    2 score: -1.5",
        "19 opaque_struct: embedded UNKNOWN 0x0C4FBF93",
        "    0 ?(wire 6): \"opaque\"",
        "    1 ?(wire 3): 7 (wire 3)",
        "20 numbers: list of 4",
        "    [0]: -1",
        "    [3]: 2147483647",
        "21 tagged_list: list of 2",
        "    [1]: embedded TAGGED 0x00000104",
        "      0 name: <personal 13 bytes>",
        "      9 ?(wire 3): 2 (wire 3)",
        "22 names: list of 1",
        "    [0]: <personal 12 bytes>",
        "23 grid: list of 2",
        "      [0]: 1.0",
        "23 grid: list of 0",
        "24 point_list: list of 1",
        "    [0]: POINT",
        "      1 y: -7",
        "25 private_tag: embedded TAGGED 0x00000104",
        "    0 name: <personal 12 bytes>",
        "    3 heading: 1.25",
        "27 speed: 2.5",
        "28 maybe_speed: -0.0",
        "29 level: 200",
        "30 outcome: result -3, text \"zq mock error\"",
        "31 private_outcome: <secret 13 bytes>",
        "32 speeds: list of 3",
        "    [1]: 1.0",
        "    [2]: 0.75",
        "33 outcomes: list of 2",
        "    [1]: <personal 13 bytes>",
        "34 levels: list of 4",
        "    [3]: 255",
        "35 scale: 1.5",
        "36 retries: 7",
        "39 weight: 0.25",
        "41 magic: <1 bytes> 01",
        "42 hush: <secret 12 bytes>",
        "43 zero_scale: 3.0",
        "300 big_num: true",
        "400 ?(wire 1): 1 (wire 1)",
    ] {
        assert!(
            display.contains(needle),
            "missing {needle:?} in:\n{display}"
        );
    }
    const NAMES: [&str; 8] = [
        "Alice", "Bob", "Carol", "Dave", "Erin", "Grace", "Heidi", "Ivan",
    ];
    for name in NAMES {
        assert!(!display.contains(name), "{name}");
    }
    let json = decoded.to_json().to_string();
    for name in NAMES {
        assert!(!json.contains(name), "{name}");
    }
    for needle in [
        r#""value":0.527"#,
        r#""value":"NaN""#,
        r#""embedded":"TAGGED""#,
        r#""type_id":"0x00000104""#,
        r#""embedded":null"#,
        r#""type_id":"0x0C4FBF93""#,
        r#""list":[-1,0,1,2147483647]"#,
        r#"{"len":12,"redacted":"personal"}"#,
        r#""name":"speed","num":27,"value":2.5"#,
        r#""name":"level","num":29,"value":200"#,
        r#""name":"outcome","num":30,"value":{"code":-3,"text":"zq mock error"}"#,
        r#""name":"private_outcome","num":31,"value":{"len":13,"redacted":"secret"}"#,
        r#""list":[0.0,1.0,0.75]"#,
    ] {
        assert!(json.contains(needle), "missing {needle} in {json}");
    }
    // The private tag keeps its shape; every value in it is sealed, its unmarked id included.
    let private = decoded.field("private_tag").expect("private_tag");
    match private {
        DecodedValue::Embedded(m) => {
            assert_eq!(m.name.as_deref(), Some("TAGGED"));
            assert!(
                m.fields
                    .iter()
                    .all(|f| matches!(f.value, DecodedValue::Sensitive(_)))
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn empty_example() {
    let set = fixture_set();
    let example = &set.message("EMPTY").expect("EMPTY").examples[0];
    assert_eq!(
        Empty::default().to_raw().encode().expect("encodes"),
        example.bytes
    );
}

/// The new kinds on the wire: a float is four bytes on wire 5, a byte one on wire 4, a result its code,
/// length and text on wire 6; 0 and 1 of a float, a double or a byte go as wires 0 and 1 (the exe's
/// rule, bit for bit: negative zero stays wire 5). Only a parse with the set's hints reads them back.
#[test]
fn floats_bytes_and_results_take_their_wires() {
    let e = sample();
    let raw = e.to_raw();
    let value = |raw: &RawMessage, num: u32| raw.field(num).map(|f| f.value.clone());
    assert_eq!(value(&raw, 27), Some(RawValue::F32(F32Bits::from_f32(2.5))));
    assert_eq!(
        value(&raw, 28),
        Some(RawValue::F32(F32Bits::from_bits(0x8000_0000)))
    );
    assert_eq!(value(&raw, 29), Some(RawValue::Byte(200)));
    assert_eq!(
        value(&raw, 32),
        Some(RawValue::List(vec![
            RawValue::Zero,
            RawValue::One,
            RawValue::F32(F32Bits::from_f32(0.75)),
        ]))
    );
    assert_eq!(
        value(&raw, 34),
        Some(RawValue::List(vec![
            RawValue::Zero,
            RawValue::One,
            RawValue::Byte(2),
            RawValue::Byte(255),
        ]))
    );
    let zeros_and_ones = Everything {
        speed: F32Bits::from_f32(1.0),
        level: 0,
        weight: F64Bits::from_f64(0.0),
        ratio: F64Bits::from_f64(1.0),
        maybe_speed: Some(F32Bits::from_f32(0.0)),
        ..sample()
    }
    .to_raw();
    assert_eq!(
        [27, 28, 29, 39, 16].map(|num| value(&zeros_and_ones, num)),
        [
            RawValue::One,
            RawValue::Zero,
            RawValue::Zero,
            RawValue::Zero,
            RawValue::One
        ]
        .map(Some)
    );

    let bytes = raw.encode().expect("encodes");
    let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
    // Field 27, wire 5 (tag dd 01): 2.5 in four bytes, then field 28's tag (e5 01).
    assert!(has(&[0xdd, 0x01, 0x00, 0x00, 0x20, 0x40, 0xe5, 0x01]));
    // Field 29, wire 4 (ec 01): one byte.
    assert!(has(&[0xec, 0x01, 0xc8]));
    // Field 30, wire 6 (f6 01): the code -3 as zigzag 5, the text's length 13, the text.
    assert!(has(b"\xf6\x01\x05\x0dzq mock error"));
    assert_eq!(
        RawMessage::parse_hinted(bytes.clone(), &HINTS).expect("parses"),
        raw
    );
    assert!(!RawMessage::parse(bytes).is_ok_and(|unhinted| unhinted == raw));
}

/// On receipt, wires 0 and 1 are 0 and 1 for floats, doubles and bytes, as a sender that follows the
/// exe's rule writes them; a result has no such form.
#[test]
fn wires_0_and_1_read_as_zero_and_one() {
    let mut raw = sample().to_raw();
    for (num, value) in [
        (27, RawValue::One),
        (29, RawValue::One),
        (39, RawValue::Zero),
        (16, RawValue::One),
    ] {
        let at = raw.fields.iter().position(|f| f.num == num).expect("field");
        raw.fields[at] = RawField::new(num, value);
    }
    let e = Everything::from_raw(&raw).expect("typed");
    assert_eq!(
        (
            e.speed.to_f32(),
            e.level,
            e.weight.to_f64(),
            e.ratio.to_f64()
        ),
        (1.0, 1, 0.0, 1.0)
    );
    let at = raw
        .fields
        .iter()
        .position(|f| f.num == 30)
        .expect("outcome");
    raw.fields[at] = RawField::new(30, RawValue::Zero);
    match Everything::from_raw(&raw) {
        Err(TypedError::WireMismatch {
            field: "outcome",
            wire: 0,
            kind: "a result",
            ..
        }) => {}
        other => panic!("{other:?}"),
    }
}

/// An absent field with a schema default takes it, and the schema decoder does not count it missing;
/// encoding writes it all the same (leaving defaults out is a sender's policy). A required field without
/// a default stays required.
#[test]
fn absent_fields_take_their_defaults() {
    let mut raw = sample().to_raw();
    raw.fields.retain(|f| !(35..=43).contains(&f.num));
    let e = Everything::from_raw(&raw).expect("absent defaults are not missing");
    assert_defaults(&e);
    let again = e.to_raw();
    assert!((35..=43).all(|num| again.field(num).is_some()), "{again:?}");
    let decoded = decode(&fixture_set(), &raw);
    assert!(
        decoded.anomalies.iter().all(|a| !a.contains("missing")),
        "{:?}",
        decoded.anomalies
    );
    raw.fields.retain(|f| f.num != 27);
    assert!(matches!(
        Everything::from_raw(&raw),
        Err(TypedError::MissingField { field: "speed", .. })
    ));
}

/// `HINTS` names every float and result field of every type with an id, in embedded structs and inner
/// types by their own ids and on the list field for a list of them; nothing else.
#[test]
fn hints_name_every_float_and_result() {
    let float = Some(Hint::Float);
    let result = Some(Hint::Result);
    for (type_id, field, hint) in [
        (0x0101, 27, float),
        (0x0101, 28, float),
        (0x0101, 32, float),
        (0x0101, 35, float),
        (0x0101, 43, float),
        (0x0101, 30, result),
        (0x0101, 31, result),
        (0x0101, 33, result),
        (0x0104, 3, float),
        (0x0201, 1, result),
        (0x0201, 2, float),
        // A double, a byte, a list of bytes, another type's field number.
        (0x0101, 16, None),
        (0x0101, 29, None),
        (0x0101, 34, None),
        (0x0104, 2, None),
        (0x0102, 1, None),
        (0x0999, 27, None),
    ] {
        assert_eq!(
            HINTS.kind(type_id, field),
            hint,
            "0x{type_id:08X} field {field}"
        );
    }
}

/// An envelope parses its payload with the set's hints, so an inner type's float and result read back;
/// the same payload parsed without them does not.
#[test]
fn envelope_payloads_parse_with_hints() {
    let inner = BoxA {
        secret_text: "s".into(),
        status: Some(result(4, "busy")),
        ratio: Some(F32Bits::from_f32(0.5)),
        ..BoxA::default()
    };
    let wrapped = Envelope::wrap(inner.clone());
    match wrapped.inner().expect("decodes") {
        BoxInner::BoxA(back) => assert_eq!(back, inner),
        other => panic!("{:?}", other.type_id()),
    }
    let payload = wrapped.payload.as_ref().expect("payload");
    assert!(!trove_codec::parse_fields(&payload.0).is_ok_and(|fields| fields == inner.to_fields()));
}

/// Schema decoding and redaction read an envelope's payload as the inner type its type field names,
/// under the set's hints: BOX_A's float and result decode with no anomaly and come out of redaction with
/// their bits and code, its secret text replaced and nothing dropped. `EnvelopePayload::parse_hinted`
/// reads the payload the same way, by the set's hints and by the generated table.
#[test]
fn decode_and_redaction_read_an_envelopes_floats_and_results() {
    let set = fixture_set();
    let inner = BoxA {
        secret_text: "not-a-real-secret".into(),
        status: Some(result(4, "busy")),
        ratio: Some(F32Bits::from_f32(0.5)),
        ..BoxA::default()
    };
    let wrapped = Envelope::wrap(inner.clone());
    let payload = wrapped.payload.as_ref().expect("payload");
    for hints in [&HINTS as &dyn WireHints, &set] {
        assert_eq!(
            payload.parse_hinted(BoxA::TYPE_ID, hints).expect("parses"),
            inner.to_fields()
        );
    }
    let raw = wrapped.to_raw();

    let decoded = decode(&set, &raw);
    assert!(decoded.anomalies.is_empty(), "{:?}", decoded.anomalies);
    let body = decoded.inner().expect("an inner message");
    assert_eq!(body.name.as_deref(), Some("BOX_A"));
    assert!(matches!(body.field("ratio"), Some(DecodedValue::F32(v)) if *v == 0.5));
    assert!(matches!(
        body.field("status"),
        Some(DecodedValue::Result { code: 4, .. })
    ));

    let mut pseudonyms = Pseudonyms::new();
    let (clean, report) = Redactor::apply_with_report(&set, &raw, &mut pseudonyms);
    assert_eq!(report.dropped_bytes, 0, "{:?}", report.notes);
    assert_eq!(report.replaced, 1, "{:?}", report.notes);
    let back = match Envelope::from_raw(&clean)
        .expect("decodes")
        .inner()
        .expect("decodes")
    {
        BoxInner::BoxA(back) => back,
        other => panic!("{:?}", other.type_id()),
    };
    assert_eq!((&back.status, back.ratio), (&inner.status, inner.ratio));
    assert_ne!(back.secret_text.expose(), inner.secret_text.expose());
}

/// The `net_events` module: a constant per name, the component by name, and the signatures of
/// `netevents.yaml` sorted by name, every parameter kind among them.
#[test]
fn net_events_by_name() {
    use net_events::{SIGNATURES, component, names};

    assert_eq!(
        (names::ALPHA_EVENT, names::BETA_EVENT, names::GAMMA2),
        ("AlphaEvent", "Beta_event", "Gamma2")
    );
    assert_eq!(component(names::ALPHA_EVENT), Some(23));
    assert_eq!(component(names::GAMMA2), Some(0));
    assert_eq!(component(names::BETA_EVENT), None);
    assert_eq!(component("NoSuchEvent"), None);
    let set = fixture_set();
    assert_eq!(SIGNATURES.len(), set.net_events().count());
    for (generated, def) in SIGNATURES.iter().zip(set.net_events()) {
        let lists = |lists: &[&[ParamKind]]| -> Vec<Vec<ParamKind>> {
            lists.iter().map(|list| list.to_vec()).collect()
        };
        assert_eq!(generated.name, def.name);
        assert_eq!(generated.component, def.component, "{}", def.name);
        assert_eq!(lists(generated.handled), def.params_handled, "{}", def.name);
        assert_eq!(lists(generated.sent), def.params_sent, "{}", def.name);
    }
    let used: BTreeSet<ParamKind> = SIGNATURES
        .iter()
        .flat_map(|event| event.handled.iter().chain(event.sent))
        .flat_map(|list| list.iter().copied())
        .collect();
    assert_eq!(used.len(), ParamKind::ALL.len());
}
