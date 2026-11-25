//! Schema-driven decoding: pretty printer, JSON export, and that neither shows sensitive values.

mod common;

use common::{hex, p1, struct_set, temp_set, varint};
use libretrv_codec::bytes::Bytes;
use libretrv_codec::generated::p1_103_453::{
    AuthLogin, AuthSessionData, SdSetUsername, WorldHandshake, WorldNetEvent,
};
use libretrv_codec::{
    Blob, DecodedValue, F32Bits, F64Bits, Message, ParseLimits, Pseudonyms, RawField, RawMessage,
    RawValue, Redactor, ResultValue, decode, decode_with, mint_local_ticket,
};

const EMAIL: &str = "someone.real@example.com";
const ACCOUNT: u64 = 987_650_000_123;

fn login() -> RawMessage {
    let ticket = mint_local_ticket(
        ACCOUNT,
        EMAIL,
        time::macros::datetime!(2099-01-02 03:04:05 UTC),
    );
    AuthLogin {
        ticket_xml: ticket.xml().clone(),
        signature: ticket.signature().clone(),
        account_id: ACCOUNT,
        ..AuthLogin::default()
    }
    .to_raw()
}

fn assert_masked(text: &str) {
    assert!(!text.contains(EMAIL), "email leaked:\n{text}");
    assert!(
        !text.contains(&ACCOUNT.to_string()),
        "account id leaked:\n{text}"
    );
    assert!(!text.contains("authTicket"), "ticket leaked:\n{text}");
    assert!(!text.contains("U0lHTkFUVVJF"), "signature leaked:\n{text}");
}

#[test]
fn sensitive_values_never_show() {
    let decoded = decode(p1(), &login());
    assert_eq!(decoded.name.as_deref(), Some("AUTH_LOGIN"));
    assert!(decoded.anomalies.is_empty(), "{:?}", decoded.anomalies);
    let display = decoded.to_string();
    let debug = format!("{decoded:?}");
    let json = decoded.to_json().to_string();
    for text in [&display, &debug, &json] {
        assert_masked(text);
    }
    assert!(display.contains("0 ticket_xml: <secret "), "{display}");
    assert!(display.contains("2 account_id: <account_id>"), "{display}");
    assert!(display.contains("4 unknown_4: 1"), "{display}");
    assert!(json.contains(r#""redacted":"account_id""#), "{json}");

    // Code that needs the value can still get it, explicitly.
    match decoded.field("account_id") {
        Some(DecodedValue::Sensitive(s)) => assert_eq!(s.expose_int(), Some(i128::from(ACCOUNT))),
        other => panic!("{other:?}"),
    }

    let handshake = WorldHandshake {
        version: "STABLE-103-455".into(),
        account_id: ACCOUNT,
        email: EMAIL.into(),
        ..WorldHandshake::default()
    }
    .to_raw();
    let decoded = decode(p1(), &handshake);
    assert_masked(&decoded.to_string());
    assert!(decoded.to_string().contains("3 email: <personal 24 bytes>"));
}

#[test]
fn unknown_fields_that_look_sensitive_are_masked() {
    let raw = RawMessage {
        type_id: 0x0C0F_1766, // WORLD_LOCALIZED_NOTICE: no fields known
        fields: vec![
            RawField::text(1, "en_US"),
            RawField::text(2, EMAIL),
            RawField::uint(3, 5),
            RawField::nested(4, &[RawField::uint(0, 2), RawField::text(1, "hi")]),
        ],
    };
    let decoded = decode(p1(), &raw);
    let display = decoded.to_string();
    assert!(display.contains("1 ?(wire 6): \"en_US\""), "{display}");
    assert!(
        display.contains("2 ?(wire 6): <personal 24 bytes>"),
        "{display}"
    );
    assert!(display.contains("3 ?(wire 3): 5 (wire 3)"), "{display}");
    assert!(
        display.contains("fields?"),
        "nested guess shown:\n{display}"
    );
    assert!(!display.contains(EMAIL));
}

/// A `0x40` byte in binary data is no email: such values stay visible to the tools, and a guessed nested
/// sequence masks only the field that looks sensitive, not its siblings.
#[test]
fn binary_values_with_an_at_byte_stay_visible() {
    let mut embedded = vec![0x00, 0x01];
    embedded.extend_from_slice(EMAIL.as_bytes());
    embedded.push(0xff);
    let raw = RawMessage {
        type_id: 0x0C0F_1766, // WORLD_LOCALIZED_NOTICE: no fields known
        fields: vec![
            RawField::bytes(1, vec![0x01, 0x40, 0x02]),
            RawField::nested(2, &[RawField::uint(0, 64), RawField::text(1, EMAIL)]),
            RawField::bytes(3, embedded),
        ],
    };
    let display = decode(p1(), &raw).to_string();
    assert!(
        display.contains("1 ?(wire 6): <3 bytes> 01 40 02"),
        "{display}"
    );
    assert!(display.contains("0 ?(wire 3): 64 (wire 3)"), "{display}");
    assert!(
        display.contains("1 ?(wire 6): <personal 24 bytes>"),
        "{display}"
    );
    // An address inside binary bytes still masks the whole value.
    assert!(
        display.contains("3 ?(wire 6): <personal 27 bytes>"),
        "{display}"
    );
    assert!(!display.contains(EMAIL), "{display}");
}

/// A nested struct that does not parse must not show its bytes when the struct holds a sensitive field.
#[test]
fn unparseable_sensitive_structs_stay_hidden() {
    let dir = tempfile::tempdir().expect("tempdir");
    let set = temp_set(
        dir.path(),
        &["HOLDER"],
        &[],
        "HOLDER:\n  fields:\n    - {num: 1, name: who, kind: message, message: PERSON}\n\
         PERSON:\n  fields:\n    - {num: 0, name: account, kind: int, int: u64, sensitive: account_id}\n",
    );
    // The account id field without the struct's end marker.
    let mut truncated = vec![0x03];
    truncated.extend(varint(ACCOUNT));
    let raw = RawMessage {
        type_id: 1,
        fields: vec![RawField::bytes(1, truncated.clone())],
    };
    let decoded = decode(&set, &raw);
    assert!(
        decoded
            .anomalies
            .iter()
            .any(|a| a.contains("does not parse")),
        "{:?}",
        decoded.anomalies
    );
    let hex_text: Vec<String> = truncated.iter().map(|b| format!("{b:02x}")).collect();
    for text in [
        decoded.to_string(),
        format!("{decoded:?}"),
        decoded.to_json().to_string(),
    ] {
        assert!(!text.contains(&hex_text[1..].join(" ")), "{text}");
        assert!(!text.contains(&hex_text.concat()), "{text}");
        assert!(text.contains("secret"), "{text}");
    }
}

/// A schema may let an envelope carry itself (nothing forbids it); hostile input nesting it a hundred
/// thousand times must not recurse a hundred thousand times.
#[test]
fn self_nesting_envelopes_stop_at_a_depth_limit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let envelope = "  envelope: {payload_field: 1, type_field: 2, inner: [NEST]}\n  fields:\n    - {num: 1, name: body, kind: envelope_payload}\n    - {num: 2, name: inner_type, kind: int, int: u32}\n";
    let set = temp_set(
        dir.path(),
        &["OUTER"],
        &["NEST"],
        &format!("OUTER:\n{envelope}NEST:\n{envelope}"),
    );

    // Level i is `0e <len of level i-1> <level i-1> 13 80 02 0f` (inner type 0x100), level 0 a bare `0f`;
    // built in linear time.
    let levels = 100_000;
    let mut lens = vec![1usize];
    for i in 0..levels {
        let prev = lens[i];
        lens.push(1 + varint(prev as u64).len() + prev + 4);
    }
    let mut body = Vec::with_capacity(lens[levels]);
    for i in (1..=levels).rev() {
        body.push(0x0e);
        body.extend(varint(lens[i - 1] as u64));
    }
    body.push(0x0f);
    for _ in 0..levels {
        body.extend([0x13, 0x80, 0x02, 0x0f]);
    }
    let raw = RawMessage {
        type_id: 1,
        fields: vec![RawField::bytes(1, body), RawField::uint(2, 0x100)],
    };
    let decoded = decode(&set, &raw);
    assert!(
        decoded.anomalies.iter().any(|a| a.contains("levels deep")),
        "{:?}",
        decoded.anomalies
    );
    let _ = decoded.to_string();
    let _ = decoded.to_json();
    let mut pseudonyms = Pseudonyms::new();
    let redacted = Redactor::apply(&set, &raw, &mut pseudonyms);
    assert!(redacted.encode().is_ok());
}

#[test]
fn envelopes_decode_their_inner_message() {
    let raw = AuthSessionData::wrap(SdSetUsername {
        name: "pd12345".into(),
        ..SdSetUsername::default()
    })
    .to_raw();
    let decoded = decode(p1(), &raw);
    assert!(decoded.anomalies.is_empty(), "{:?}", decoded.anomalies);
    let inner = decoded.inner().expect("inner message");
    assert_eq!(inner.name.as_deref(), Some("SD_SET_USERNAME"));
    assert_eq!(inner.type_id, 0x087E_D254);
    let display = decoded.to_string();
    assert!(
        display.contains("1 body: SD_SET_USERNAME 0x087ED254"),
        "{display}"
    );
    assert!(display.contains("0 name: <personal 7 bytes>"), "{display}");
    assert!(!display.contains("pd12345"));
    let json = decoded.to_json();
    assert_eq!(json["fields"][0]["value"]["name"], "SD_SET_USERNAME");

    // An inner type the envelope does not list is reported, and its fields are kept.
    let mut odd = raw.clone();
    odd.fields[1] = RawField::uint(2, 0x0102_0304);
    let decoded = decode(p1(), &odd);
    assert_eq!(decoded.inner().map(|m| m.name.clone()), Some(None));
    assert_eq!(decoded.anomalies.len(), 1, "{:?}", decoded.anomalies);
}

#[test]
fn anomalies_are_reported_not_fatal() {
    let raw = RawMessage {
        type_id: 0x0644_CC1E, // WORLD_HANDSHAKE
        fields: vec![
            RawField::uint(0, 5),     // version as an integer: wire mismatch
            RawField::text(1, "2"),   // const "1" differs
            RawField::f64(2, 9.0),    // a double where an integer belongs
            RawField::text(0, "dup"), // repeat of a non-repeated field
        ],
    };
    let decoded = decode(p1(), &raw);
    let all = decoded.anomalies.join("\n");
    assert!(
        all.contains("version: wire 3 does not fit kind string"),
        "{all}"
    );
    assert!(
        all.contains("unknown_1: expected the constant \"1\""),
        "{all}"
    );
    assert!(
        all.contains("account_id: wire 5 does not fit kind int"),
        "{all}"
    );
    assert!(all.contains("appears more than once"), "{all}");
    assert!(all.contains("email: required field 3 is missing"), "{all}");
    assert_eq!(decoded.fields.len(), 4);

    let unknown = decode(p1(), &RawMessage::empty(0x1234_5678));
    assert_eq!(unknown.name, None);
    assert!(unknown.anomalies[0].contains("0x12345678 is not in schema set p1-103-453"));
    assert!(unknown.to_string().starts_with("UNKNOWN 0x12345678"));
}

#[test]
fn blobs_and_json_values() {
    let raw = WorldNetEvent {
        entity_id: 77,
        params: Blob::new("NetEventParams", hex("00 16 02 00")),
        event_name: "SetClass".into(),
        event_constant: Some(10),
        ..WorldNetEvent::default()
    }
    .to_raw();
    let decoded = decode(p1(), &raw);
    let display = decoded.to_string();
    assert!(
        display.contains("1 params: NetEventParams <4 bytes> 00 16 02 00"),
        "{display}"
    );
    assert!(display.contains("2 event_name: \"SetClass\""), "{display}");
    let json = decoded.to_json();
    assert_eq!(json["type_id"], "0x06A9613B");
    assert_eq!(json["fields"][0]["value"], 77);
    assert_eq!(json["fields"][1]["value"]["hex"], "00160200");
    assert_eq!(json["fields"][2]["value"], "SetClass");
}

/// Names and ids in the struct tests; none of them is real.
const NAMES: [&str; 5] = ["hello secret world", "Mallory", "Trent", "Peggy", "Victor"];

fn chat(text: &str, channel: Option<u64>) -> RawMessage {
    let mut fields = vec![RawField::text(1, text)];
    fields.extend(channel.map(|c| RawField::uint(4, c)));
    RawMessage {
        type_id: 0x100,
        fields,
    }
}

/// A `HOLDER` (see `common::struct_set`) with every kind filled, plus a CHAT and a list in unknown fields.
fn holder() -> RawMessage {
    RawMessage {
        type_id: 1,
        fields: vec![
            RawField::embedded(0, chat(NAMES[0], Some(7))),
            RawField::list(
                1,
                vec![
                    RawValue::Struct(chat(NAMES[1], None)),
                    RawValue::Struct(chat(NAMES[2], None)),
                ],
            ),
            RawField::f64(2, 110_000.25),
            RawField::embedded(
                3,
                RawMessage {
                    type_id: 0x999,
                    fields: vec![RawField::text(0, NAMES[3]), RawField::uint(1, 42)],
                },
            ),
            RawField::list(4, vec![RawValue::Varint(ACCOUNT), RawValue::Varint(5)]),
            RawField::embedded(9, chat(NAMES[4], None)),
            RawField::list(
                10,
                vec![
                    RawValue::Varint(3),
                    RawValue::Bytes(libretrv_codec::bytes::Bytes::from_static(b"visible")),
                ],
            ),
        ],
    }
}

#[test]
fn structs_lists_and_doubles_decode_with_their_marks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let set = struct_set(dir.path());
    let raw = holder();
    let decoded = decode(&set, &raw);
    assert!(decoded.anomalies.is_empty(), "{:?}", decoded.anomalies);
    let display = decoded.to_string();
    for needle in [
        "0 chat: embedded CHAT 0x00000100",
        "    1 text: <personal 18 bytes>",
        "    4 channel: 7",
        "1 entries: list of 2",
        "    [1]: embedded CHAT 0x00000100",
        "      1 text: <personal 5 bytes>",
        "2 clock: 110000.25",
        // Marked personal: the struct keeps its shape, every value in it is sealed.
        "3 private: embedded UNKNOWN 0x00000999",
        "    0 ?(wire 6): <personal 5 bytes>",
        "    1 ?(wire 3): <personal>",
        "4 ids: list of 2",
        "    [0]: <account_id>",
        // Unknown fields: a struct is laid out by its type id, a list item by its look.
        "9 ?(wire 23): embedded CHAT 0x00000100",
        "    1 text: <personal 6 bytes>",
        "10 ?(wire 31): list of 2",
        "    [0]: 3 (wire 3)",
        "    [1]: \"visible\"",
    ] {
        assert!(
            display.contains(needle),
            "missing {needle:?} in:\n{display}"
        );
    }
    let json = decoded.to_json().to_string();
    let debug = format!("{decoded:?}");
    for text in [&display, &json, &debug] {
        for name in NAMES {
            assert!(!text.contains(name), "{name} in {text}");
        }
        assert!(!text.contains(&ACCOUNT.to_string()), "{text}");
    }
    assert!(json.contains(r#""value":110000.25"#), "{json}");
    // Code that needs a value inside still gets it, explicitly.
    match decoded.field("ids") {
        Some(DecodedValue::List(items)) => match &items[0] {
            DecodedValue::Sensitive(s) => assert_eq!(s.expose_int(), Some(i128::from(ACCOUNT))),
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
}

#[test]
fn struct_and_list_anomalies() {
    let dir = tempfile::tempdir().expect("tempdir");
    let set = struct_set(dir.path());
    let raw = RawMessage {
        type_id: 1,
        fields: vec![
            // Another type than the field names: laid out by its own id (none in this set).
            RawField::embedded(0, RawMessage::empty(0x999)),
            RawField::uint(2, 5),
            RawField::f64(4, 1.0),
        ],
    };
    let decoded = decode(&set, &raw);
    let all = decoded.anomalies.join("\n");
    for needle in [
        "chat: embedded type 0x00000999 is not CHAT",
        "clock: wire 3 does not fit kind f64",
        "ids: wire 5 does not fit kind list",
    ] {
        assert!(all.contains(needle), "missing {needle:?} in {all}");
    }
    // Below the depth limit, a struct or list is sealed whole and the limit named.
    let decoded = decode_with(
        &set,
        &holder(),
        ParseLimits {
            max_depth: 0,
            ..ParseLimits::UNLIMITED
        },
    );
    let all = decoded.anomalies.join("\n");
    assert!(
        all.contains("chat: struct not decoded: nested deeper than the parse limit of 0 level(s)"),
        "{all}"
    );
    assert!(all.contains("entries: list not decoded"), "{all}");
    let display = decoded.to_string();
    assert!(display.contains("0 chat: <secret>"), "{display}");
    for name in NAMES {
        assert!(!display.contains(name), "{name}");
    }
    // A double that is no number in JSON.
    let raw = RawMessage {
        type_id: 1,
        fields: vec![
            RawField::embedded(0, chat("x", None)),
            RawField::new(2, RawValue::F64(F64Bits::from_f64(f64::NEG_INFINITY))),
        ],
    };
    let json = decode(&set, &raw).to_json().to_string();
    assert!(json.contains(r#""value":"-inf""#), "{json}");
}

/// A byte (wire 4), and a float and a result as a hinted parse gives them, in fields the schema does not
/// name: the byte and the float print as numbers, the result as its code and the size of its text.
#[test]
fn bytes_floats_and_results_print_without_the_text() {
    let raw = RawMessage {
        type_id: WorldHandshake::TYPE_ID,
        fields: vec![
            RawField::new(20, RawValue::Byte(200)),
            RawField::new(21, RawValue::F32(F32Bits::from_f32(10.5))),
            RawField::new(
                22,
                RawValue::Result(Box::new(ResultValue {
                    code: -3,
                    text: Bytes::from_static(b"hidden reason"),
                })),
            ),
        ],
    };
    let decoded = decode(p1(), &raw);
    let display = decoded.to_string();
    for shown in [
        "200 (wire 4)",
        "10.5 (wire 5)",
        "result -3 with <13 bytes> of text (wire 6)",
    ] {
        assert!(display.contains(shown), "{display}");
    }
    let json = decoded.to_json().to_string();
    for shown in [
        r#""value":200"#,
        r#""value":10.5"#,
        r#""code":-3"#,
        r#""text_len":13"#,
    ] {
        assert!(json.contains(shown), "{json}");
    }
    assert!(!display.contains("hidden") && !json.contains("hidden"));
}

/// Fields of kind f32, byte and result: numbers print as numbers and wires 0 and 1 as 0 and 1; a result
/// shows its code and text where unmarked, as an unmarked string shows its text, and is sealed whole
/// where marked, in text, JSON and Debug alike. An absent field with a default is not missing, and a
/// float or result parsed without hints is reported.
#[test]
fn floats_bytes_and_results_decode_by_kind() {
    let dir = tempfile::tempdir().expect("tempdir");
    let set = temp_set(
        dir.path(),
        &["NUMBERS"],
        &[],
        "NUMBERS:
  fields:
    - {num: 0, name: speed, kind: f32}
    - {num: 1, name: level, kind: byte}
    - {num: 2, name: outcome, kind: result}
    - {num: 3, name: reason, kind: result, sensitive: secret, optional: true}
    - {num: 4, name: who, kind: result, sensitive: personal, optional: true}
    - {num: 5, name: clock, kind: f64, optional: true}
    - {num: 6, name: odd, kind: result, optional: true}
    - {num: 7, name: speeds, kind: list, items: {kind: f32}, optional: true}
    - {num: 8, name: scale, kind: f32, default: 2}
",
    );
    let result = |code, text: &'static [u8]| {
        RawValue::Result(Box::new(ResultValue {
            code,
            text: Bytes::from_static(text),
        }))
    };
    let raw = RawMessage {
        type_id: 1,
        fields: vec![
            RawField::new(0, RawValue::F32(F32Bits::from_f32(-4.5))),
            RawField::new(1, RawValue::Byte(7)),
            RawField::new(2, result(0, b"all good")),
            RawField::new(3, result(-1, b"hidden reason")),
            RawField::new(4, result(2, b"Mallory")),
            RawField::new(5, RawValue::One),
            RawField::new(6, result(5, &[0xff, 0x00])),
            RawField::list(
                7,
                vec![RawValue::Zero, RawValue::F32(F32Bits::from_f32(0.5))],
            ),
        ],
    };
    let decoded = decode(&set, &raw);
    assert!(decoded.anomalies.is_empty(), "{:?}", decoded.anomalies);
    let display = decoded.to_string();
    for needle in [
        "0 speed: -4.5",
        "1 level: 7",
        "2 outcome: result 0, text \"all good\"",
        "3 reason: <secret 13 bytes>",
        "4 who: <personal 7 bytes>",
        "5 clock: 1.0",
        "6 odd: result 5, text <2 bytes> ff 00",
        "7 speeds: list of 2",
        "    [0]: 0.0",
        "    [1]: 0.5",
    ] {
        assert!(
            display.contains(needle),
            "missing {needle:?} in:\n{display}"
        );
    }
    let json = decoded.to_json().to_string();
    for needle in [
        r#""value":-4.5"#,
        r#""value":7"#,
        r#"{"code":0,"text":"all good"}"#,
        r#"{"len":13,"redacted":"secret"}"#,
        r#"{"len":7,"redacted":"personal"}"#,
        r#"{"code":5,"hex":"ff00","len":2}"#,
        r#"{"list":[0.0,0.5]}"#,
    ] {
        assert!(json.contains(needle), "missing {needle} in {json}");
    }
    let debug = format!("{decoded:?}");
    for text in [&display, &json, &debug] {
        assert!(
            !text.contains("hidden") && !text.contains("Mallory"),
            "{text}"
        );
    }
    // Code that needs the text still gets it, explicitly.
    match decoded.field("reason") {
        Some(DecodedValue::Sensitive(s)) => assert_eq!(s.expose_text(), Some("hidden reason")),
        other => panic!("{other:?}"),
    }

    let unhinted = RawMessage {
        type_id: 1,
        fields: vec![
            RawField::f64(0, 2.0),
            RawField::uint(1, 300),
            RawField::bytes(2, vec![0x04, 0x01]),
            RawField::new(5, RawValue::Zero),
        ],
    };
    let decoded = decode(&set, &unhinted);
    let all = decoded.anomalies.join("\n");
    for needle in [
        "speed: kind f32 on wire 5 was parsed without hints",
        "outcome: kind result on wire 6 was parsed without hints",
        "level: wire 3 does not fit kind byte",
    ] {
        assert!(all.contains(needle), "missing {needle:?} in {all}");
    }
    assert_eq!(decoded.anomalies.len(), 3, "{all}");
    assert!(decoded.to_string().contains("5 clock: 0.0"));
}
