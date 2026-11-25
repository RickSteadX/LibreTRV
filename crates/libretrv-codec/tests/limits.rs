//! Parse limits through the public API. Every limit ends in a typed error or anomaly that names the limit
//! and quotes nothing from the input. Owned typed decoding moves unknown fields instead of copying them.
//! The strict pre-authentication preset admits every login message with room to spare.

mod common;

use common::{contains, p1};
use libretrv_codec::bytes::Bytes;
use libretrv_codec::generated::p1_103_453::{
    AnyMessage, AuthHandshake, AuthLogin, AuthSessionData, AuthSessionDataInner, NetKeepalive,
    NetNm, SdLoginFollowup, WorldHandshake, WorldHandshakeDone, WorldLogin, WorldPostLoginAck,
    decode_any_owned, decode_any_with,
};
use libretrv_codec::schema::SchemaSet;
use libretrv_codec::{
    Anomaly, FieldBudget, FieldsError, Message, ParseLimits, Pseudonyms, RawField, RawMessage,
    RawValue, Redactor, TypedError, decode_with, mint_local_ticket, parse_fields_with,
    scan_fields_with, split_messages_with,
};
use time::OffsetDateTime;

const ACCOUNT: u64 = 12_345_678;
const EMAIL: &str = "tester@example.invalid";

fn limits(max_fields: usize, max_depth: usize, max_messages: usize) -> ParseLimits {
    ParseLimits {
        max_fields,
        max_depth,
        max_messages,
    }
}

/// `count` one-byte fields (wire 1), as a hostile peer would pack them.
fn ones(count: usize) -> Vec<RawField> {
    vec![RawField::new(7, RawValue::One); count]
}

fn message(type_id: u32, fields: Vec<RawField>) -> RawMessage {
    RawMessage { type_id, fields }
}

/// Every login-stage message a client sends before it is authenticated, with realistic values: a minted
/// ticket, placeholder ids, the login follow-up carrying a nine-byte RESP2 token as trvd issues it.
fn login_messages() -> Vec<RawMessage> {
    let expiry = OffsetDateTime::from_unix_timestamp(4_070_908_800).expect("2099");
    let ticket = mint_local_ticket(ACCOUNT, EMAIL, expiry);
    vec![
        AuthHandshake {
            version: "STABLE-103-455".into(),
            ..AuthHandshake::default()
        }
        .to_raw(),
        AuthLogin {
            ticket_xml: ticket.xml().clone(),
            signature: ticket.signature().clone(),
            account_id: ACCOUNT,
            ..AuthLogin::default()
        }
        .to_raw(),
        AuthSessionData::wrap(SdLoginFollowup {
            account_id: ACCOUNT,
            unknown_fields: vec![RawField::uint(1, 1 << 60)],
            ..SdLoginFollowup::default()
        })
        .to_raw(),
        WorldHandshake {
            version: "STABLE-103-455".into(),
            account_id: ACCOUNT,
            email: EMAIL.into(),
            ..WorldHandshake::default()
        }
        .to_raw(),
        WorldHandshakeDone::default().to_raw(),
        WorldLogin {
            account_id: ACCOUNT,
            resp1_token: 987_654_321,
            session_nonce: -5,
            signature: ticket.signature().clone(),
            ticket_xml: ticket.xml().clone(),
            ..WorldLogin::default()
        }
        .to_raw(),
        WorldPostLoginAck {
            account_id: ACCOUNT,
            session_nonce: -5,
            login_finished_token: 77,
            ..WorldPostLoginAck::default()
        }
        .to_raw(),
        NetKeepalive::default().to_raw(),
    ]
}

#[test]
fn split_reports_too_many_fields_and_goes_on() {
    let mut payload = Vec::new();
    for fields in [3, 10, 1] {
        message(0x0102_0304, ones(fields))
            .encode_into(&mut payload)
            .expect("encodes");
    }
    let items: Vec<_> = split_messages_with(payload, limits(5, 0, 8)).collect();
    assert_eq!(items.len(), 3);
    assert_eq!(items[0].message.as_ref().map(|m| m.fields.len()), Ok(3));
    let anomaly = items[1].message.as_ref().expect_err("over the limit");
    assert_eq!(
        anomaly,
        &Anomaly::Body {
            offset: 12,
            type_id: 0x0102_0304,
            error: FieldsError::TooManyFields { limit: 5 },
        }
    );
    assert!(!anomaly.ends_payload());
    assert_eq!(
        anomaly.to_string(),
        "message 0x01020304 at offset 12: more fields than the parse limit of 5 per message \
         (offsets from byte 12 + 8)"
    );
    assert_eq!(items[2].message.as_ref().map(|m| m.fields.len()), Ok(1));
}

#[test]
fn split_stops_after_max_messages() {
    let mut payload = Vec::new();
    for _ in 0..5 {
        NetKeepalive::default()
            .to_raw()
            .encode_into(&mut payload)
            .expect("encodes");
    }
    let mut walk = split_messages_with(payload.clone(), limits(usize::MAX, 0, 3));
    let items: Vec<_> = walk.by_ref().collect();
    assert_eq!(items.len(), 4, "three messages, then the rest as one item");
    assert!(items[..3].iter().all(|item| item.message.is_ok()));
    assert_eq!(
        items[3].message,
        Err(Anomaly::Trailing {
            offset: 27,
            len: 18
        })
    );
    assert_eq!(items[3].bytes.len(), 18);
    assert!(walk.stopped_at_limit());
    assert_eq!(walk.limits().max_messages, 3);

    // At the limit exactly, nothing is left over and the walk ends normally.
    let mut walk = split_messages_with(payload, limits(usize::MAX, 0, 5));
    assert_eq!(walk.by_ref().count(), 5);
    assert!(!walk.stopped_at_limit());
}

#[test]
fn flat_parsing_reports_too_many_fields() {
    let bytes = Bytes::from(libretrv_codec::encode_fields(&ones(6)));
    assert_eq!(
        parse_fields_with(&bytes, limits(5, 0, 0)),
        Err(FieldsError::TooManyFields { limit: 5 })
    );
    assert_eq!(
        parse_fields_with(&bytes, limits(6, 0, 0)).map(|f| f.len()),
        Ok(6)
    );
    let scan = scan_fields_with(&bytes, limits(4, 0, 0));
    assert_eq!(scan.fields.len(), 4);
    assert_eq!(scan.consumed, 4);
    assert_eq!(scan.outcome, Err(FieldsError::TooManyFields { limit: 4 }));

    let encoded = message(0x0A0B_0C0D, ones(9)).encode().expect("encodes");
    assert_eq!(
        RawMessage::parse_with(encoded.clone(), limits(8, 0, 0)),
        Err(Anomaly::Body {
            offset: 0,
            type_id: 0x0A0B_0C0D,
            error: FieldsError::TooManyFields { limit: 8 },
        })
    );
    assert_eq!(
        RawMessage::parse_with(encoded, limits(9, 0, 0)).map(|m| m.fields.len()),
        Ok(9)
    );
}

#[test]
fn nested_parsing_reports_depth_and_fields() {
    let inner = Bytes::from(libretrv_codec::encode_fields(&ones(3)));
    let mut budget = FieldBudget::new(limits(4, 1, 0));
    budget.charge(1).expect("the top level fits");
    assert_eq!(budget.parse_nested(&inner).map(|f| f.len()), Ok(3));
    assert_eq!(
        budget.parse_nested(&inner),
        Err(FieldsError::TooManyFields { limit: 4 })
    );
    let deeper = budget.descend(|budget| budget.parse_nested(&Bytes::from_static(&[0x0f])));
    assert_eq!(deeper, Err(FieldsError::TooDeep { limit: 1 }));
    assert_eq!(
        FieldsError::TooDeep { limit: 1 }.to_string(),
        "nested deeper than the parse limit of 1 level(s)"
    );
}

#[test]
fn typed_decoding_reports_each_limit() {
    // The message itself.
    let mut login = login_messages()[1].clone();
    login.fields.extend(ones(61));
    let error = AuthLogin::from_raw_with(&login, ParseLimits::PRE_AUTH).expect_err("65 fields");
    assert_eq!(
        error,
        TypedError::TooManyFields {
            type_id: 0x06BC_3345,
            limit: 64
        }
    );
    assert_eq!(
        error.to_string(),
        "message 0x06BC3345 holds more fields than the parse limit of 64"
    );
    assert_eq!(
        AuthLogin::from_raw_owned(login.clone(), ParseLimits::PRE_AUTH),
        Err(error.clone())
    );
    assert_eq!(decode_any_with(&login, ParseLimits::PRE_AUTH), Err(error));
    login.fields.pop();
    assert!(AuthLogin::from_raw_owned(login, ParseLimits::PRE_AUTH).is_ok());

    // An envelope's inner message: too deep, then too many fields together with the envelope's own.
    let envelope = AuthSessionData::wrap(SdLoginFollowup {
        account_id: ACCOUNT,
        unknown_fields: ones(10),
        ..SdLoginFollowup::default()
    });
    assert_eq!(
        envelope.inner_with(limits(64, 0, 1)).map(|i| i.type_id()),
        Err(TypedError::Nested {
            message: "AUTH_SESSION_DATA",
            field: "body",
            error: FieldsError::TooDeep { limit: 0 },
        })
    );
    // Two envelope fields and twelve inner ones: 14 fit, 13 do not.
    assert!(envelope.inner_with(limits(14, 1, 1)).is_ok());
    assert_eq!(
        envelope.inner_with(limits(13, 1, 1)).map(|i| i.type_id()),
        Err(TypedError::Nested {
            message: "AUTH_SESSION_DATA",
            field: "body",
            error: FieldsError::TooManyFields { limit: 13 },
        })
    );
    assert_eq!(
        envelope.inner_with(limits(1, 1, 1)).map(|i| i.type_id()),
        Err(TypedError::TooManyFields {
            type_id: 0x01FD_6BCC,
            limit: 1
        })
    );

    // A type the schema set does not name is held to the same limit, borrowed or owned.
    let unknown = message(0xDEAD_BEEF, ones(3));
    let expected = Err(TypedError::TooManyFields {
        type_id: 0xDEAD_BEEF,
        limit: 2,
    });
    assert_eq!(decode_any_with(&unknown, limits(2, 0, 1)), expected);
    assert_eq!(decode_any_owned(unknown.clone(), limits(2, 0, 1)), expected);
    assert_eq!(
        decode_any_owned(unknown.clone(), limits(3, 0, 1)),
        Ok(AnyMessage::Unknown(unknown))
    );
}

/// The contents of structs (wire 23) and lists (wire 31) count against `max_fields` with the message
/// that holds them, and their levels against `max_depth`, in every layer.
#[test]
fn struct_and_list_contents_count_against_the_limits() {
    // {0: struct 2 {two fields}, 1: list [three items]}: two fields, seven slots, contents one level down.
    let raw = message(
        0xDEAD_BEEF,
        vec![
            RawField::embedded(0, message(2, ones(2))),
            RawField::list(1, vec![RawValue::One; 3]),
        ],
    );
    assert_eq!(raw.slots(), 7);
    let encoded = raw.encode().expect("encodes");
    assert_eq!(
        RawMessage::parse_with(encoded.clone(), limits(7, 1, 1)).as_ref(),
        Ok(&raw)
    );
    let body = |error| {
        Err(Anomaly::Body {
            offset: 0,
            type_id: 0xDEAD_BEEF,
            error,
        })
    };
    assert_eq!(
        RawMessage::parse_with(encoded.clone(), limits(6, 1, 1)),
        body(FieldsError::TooManyFields { limit: 6 })
    );
    assert_eq!(
        RawMessage::parse_with(encoded, limits(7, 0, 1)),
        body(FieldsError::TooDeep { limit: 0 })
    );

    // Typed decoding holds the message to the same count.
    assert_eq!(
        decode_any_with(&raw, limits(6, 1, 1)),
        Err(TypedError::TooManyFields {
            type_id: 0xDEAD_BEEF,
            limit: 6
        })
    );
    assert!(decode_any_with(&raw, limits(7, 1, 1)).is_ok());

    // Schema decoding keeps the whole fields that fit, and redaction drops the rest.
    let decoded = decode_with(p1(), &raw, limits(5, 1, 1));
    assert_eq!(decoded.unknown.len(), 1);
    assert!(
        decoded.anomalies.iter().any(|a| a
            == "2 fields (7 with the contents of their structs and lists), more than the parse \
                limit of 5: the fields after the first 1 are not decoded"),
        "{:?}",
        decoded.anomalies
    );
    let (clean, report) =
        Redactor::apply_with_limits(p1(), &raw, &mut Pseudonyms::new(), limits(5, 1, 1));
    assert_eq!(clean.fields, raw.fields[..1]);
    // The list's tag, its count and three one-byte items.
    assert_eq!(report.dropped_bytes, 5, "{report:?}");

    // A struct below the depth limit is dropped by redaction and sealed by decoding.
    let (clean, report) =
        Redactor::apply_with_limits(p1(), &raw, &mut Pseudonyms::new(), limits(7, 0, 1));
    assert!(clean.fields.is_empty(), "{clean:?}");
    assert_eq!(report.dropped_bytes, raw.encoded_len() - 9, "{report:?}");
    assert!(report.notes.iter().any(|n| n.contains("parse limit")));
    let decoded = decode_with(p1(), &raw, limits(7, 0, 1));
    assert!(
        decoded
            .anomalies
            .iter()
            .any(|a| a.contains("#0: struct not decoded")),
        "{:?}",
        decoded.anomalies
    );
}

/// Owned decoding keeps the unknown fields in the message's own vector: no field is copied.
#[test]
fn owned_decoding_moves_unknown_fields() {
    let mut raw = login_messages()[1].clone();
    raw.fields.push(RawField::text(9, "kept"));
    raw.fields.push(RawField::uint(10, 99));
    let before = raw.fields.as_ptr();
    let login = AuthLogin::from_raw_owned(raw.clone(), ParseLimits::UNLIMITED).expect("decodes");
    assert_eq!(
        login.unknown_fields,
        [RawField::text(9, "kept"), RawField::uint(10, 99)]
    );
    // The clone above has its own vector; decode the original to see the allocation reused.
    let original = AuthLogin::from_raw_owned(raw, ParseLimits::UNLIMITED).expect("decodes");
    assert_eq!(original.unknown_fields.as_ptr(), before);
    assert_eq!(original, login);
    assert_eq!(
        AuthLogin::from_raw(&original.to_raw()).expect("decodes"),
        login
    );

    // Without unknown fields the vector is released rather than kept empty.
    let plain = AuthLogin::from_raw_owned(login_messages()[1].clone(), ParseLimits::UNLIMITED)
        .expect("decodes");
    assert_eq!(plain.unknown_fields.capacity(), 0);

    // The envelope's inner message is decoded from the fields parsed for it, so its unknown fields are
    // not copied either; they come back intact.
    let envelope = AuthSessionData::wrap(SdLoginFollowup {
        account_id: ACCOUNT,
        unknown_fields: vec![RawField::uint(1, 1 << 60), RawField::text(3, "echo")],
        ..SdLoginFollowup::default()
    });
    match envelope.inner_with(ParseLimits::PRE_AUTH) {
        Ok(AuthSessionDataInner::SdLoginFollowup(inner)) => assert_eq!(
            inner.unknown_fields,
            [RawField::uint(1, 1 << 60), RawField::text(3, "echo")]
        ),
        other => panic!("{other:?}"),
    }
}

#[test]
fn schema_decoding_reports_limits_as_anomalies() {
    let set = p1();
    let mut login = login_messages()[1].clone();
    login.fields.extend(ones(6));
    let decoded = decode_with(set, &login, limits(5, 4, 1));
    assert_eq!(decoded.fields.len() + decoded.unknown.len(), 5);
    assert_eq!(
        decoded.anomalies,
        ["10 fields, more than the parse limit of 5: the fields after the first 5 are not decoded"]
    );

    let envelope = login_messages()[2].clone();
    let decoded = decode_with(set, &envelope, limits(64, 0, 1));
    assert_eq!(
        decoded.anomalies,
        [
            "body: inner field sequence does not parse: nested deeper than the parse limit of 0 \
          level(s)"
        ]
    );
    // The inner message holds an account id: kept as bytes, it stays sealed.
    let shown = decoded.to_string();
    assert!(shown.contains("<secret"), "{shown}");
    assert!(!shown.contains("ce c2 f1 05"), "{shown}");
    assert!(
        decode_with(set, &envelope, limits(64, 1, 1))
            .anomalies
            .is_empty()
    );
}

#[test]
fn redaction_drops_what_does_not_fit() {
    let set = p1();
    let login = login_messages()[1].clone();
    let ticket = login.fields[0].value.as_bytes().expect("ticket").clone();

    // Top-level fields beyond the limit are dropped, the rest redacted as usual.
    let mut crowded = login.clone();
    crowded.fields.extend(ones(70));
    let mut pseudonyms = Pseudonyms::new();
    let (clean, report) =
        Redactor::apply_with_limits(set, &crowded, &mut pseudonyms, ParseLimits::PRE_AUTH);
    assert_eq!(clean.fields.len(), 64);
    assert_eq!(report.dropped_bytes, 10, "{report:?}");
    assert!(
        report.notes.iter().any(|n| n.contains("parse limit of 64")),
        "{report:?}"
    );
    let bytes = clean.encode().expect("encodes");
    assert!(!contains(&bytes, &ticket));
    assert!(!contains(&bytes, b"tester@example.invalid"));

    // A nested sequence that may hold sensitive fields and does not fit loses its unparsed tail.
    let envelope = login_messages()[2].clone();
    let mut pseudonyms = Pseudonyms::new();
    let (clean, report) =
        Redactor::apply_with_limits(set, &envelope, &mut pseudonyms, limits(64, 0, 1));
    assert!(report.dropped_bytes > 0, "{report:?}");
    let bytes = clean.encode().expect("encodes");
    let mut account = Vec::new();
    libretrv_codec::wire::put_varint(&mut account, ACCOUNT);
    assert!(!contains(&bytes, &account), "the account id survives");

    // Messages beyond max_messages are dropped and reported, never copied through.
    let mut payload = Vec::new();
    for message in login_messages() {
        message.encode_into(&mut payload).expect("encodes");
    }
    let mut pseudonyms = Pseudonyms::new();
    let (out, report) =
        Redactor::apply_payload_with_limits(set, payload, &mut pseudonyms, limits(64, 4, 1));
    assert_eq!(libretrv_codec::split_messages(out).count(), 1);
    assert!(report.dropped_bytes > 0);
    assert!(
        report.notes.iter().all(|n| !n.contains("example.invalid")),
        "{report:?}"
    );
}

/// Under limits the redactor never copies through what it could not parse within them. Here an
/// unmarked nested sequence holds a known account id as an integer. Without limits the id becomes its
/// pseudonym; with limits, the part of the sequence beyond them is dropped.
#[test]
fn redaction_drops_unmarked_sequences_beyond_the_limits() {
    let set = p1();
    let mut pseudonyms = Pseudonyms::new();
    Redactor::learn(set, &login_messages()[1], &mut pseudonyms);
    let unmarked = message(
        NetKeepalive::TYPE_ID,
        vec![RawField::nested(
            30,
            &[RawField::uint(1, 5), RawField::uint(2, ACCOUNT)],
        )],
    );
    let account = common::varint(ACCOUNT);
    let clean = Redactor::apply(set, &unmarked, &mut pseudonyms);
    assert!(!contains(&clean.encode().expect("encodes"), &account));

    // Room for the top level and one nested field; then no nesting at all.
    for limits in [limits(2, 8, 1), limits(64, 0, 1)] {
        let (clean, report) = Redactor::apply_with_limits(set, &unmarked, &mut pseudonyms, limits);
        let bytes = clean.encode().expect("encodes");
        assert!(
            !contains(&bytes, &account),
            "{limits:?}: the account id survives"
        );
        assert!(report.dropped_bytes > 0, "{limits:?}: {report:?}");
        assert!(
            report.notes.iter().any(|n| n.contains("parse limit")),
            "{limits:?}: {report:?}"
        );
        assert_eq!(RawMessage::parse(bytes).expect("parses"), clean);
    }
}

/// Schema decoding never shows what the limits left unparsed. An email in an unmarked field of a nested
/// sequence is sealed field by field without limits. Read whole, the `.` of the next field's tag glues
/// onto the email's host name and hides it from the email heuristic. So a sequence the limits refuse is
/// sealed, whatever it looks like. The sequence is an unknown field's value, an envelope payload whose
/// inner type the schema does not know, and a nested struct whose layout holds nothing sensitive.
#[test]
fn schema_decoding_seals_what_the_limits_leave_unparsed() {
    let email = "player@example.com";
    // The field after the email is number 5 on wire 6: its tag byte is `.`.
    let sequence = |first: u32| [RawField::text(first, email), RawField::text(5, "zz")];
    let unknown_field = message(
        NetKeepalive::TYPE_ID,
        vec![RawField::nested(30, &sequence(0))],
    );
    let envelope = message(
        NetNm::TYPE_ID,
        vec![
            RawField::nested(1, &sequence(0)),
            RawField::new(2, RawValue::Varint(0xDEAD_BEEF)),
        ],
    );
    let fixture = SchemaSet::load(
        common::workspace().join("crates/libretrv-codec/tests/fixtures/gen-fixture"),
    )
    .unwrap_or_else(|err| panic!("{err}"));
    // POINT {x, y} with the email in field 9, which POINT does not name.
    let mut point = vec![RawField::int(0, 3), RawField::int(1, 4)];
    point.extend(sequence(9));
    let nested_struct = message(0x0000_0101, vec![RawField::nested(9, &point)]);

    let hidden = |decoded: &libretrv_codec::DecodedMessage| {
        let shown = format!("{decoded}{}", decoded.to_json());
        !shown.contains(email) && !shown.contains(&hex::encode(email))
    };
    for (set, raw) in [
        (p1(), &unknown_field),
        (p1(), &envelope),
        (&fixture, &nested_struct),
    ] {
        let full = libretrv_codec::decode(set, raw);
        assert!(hidden(&full), "{full}");
        let top = raw.fields.len();
        for limits in [limits(top, 8, 1), limits(64, 0, 1)] {
            let decoded = decode_with(set, raw, limits);
            assert!(
                decoded.anomalies.iter().any(|a| a.contains("parse limit")),
                "{limits:?}: {decoded}"
            );
            assert!(hidden(&decoded), "{limits:?}: {decoded}");
        }
    }
}

/// The strict preset admits every login message whole, typed, nested and redacted, all in one payload.
#[test]
fn the_pre_auth_preset_admits_every_login_message() {
    let set = p1();
    let strict = ParseLimits::PRE_AUTH;
    let mut payload = Vec::new();
    for message in login_messages() {
        message.encode_into(&mut payload).expect("encodes");
    }
    let mut walk = split_messages_with(payload, strict);
    let messages: Vec<RawMessage> = walk
        .by_ref()
        .map(|item| item.message.expect("parses within the preset"))
        .collect();
    assert_eq!(messages, login_messages());
    assert!(!walk.stopped_at_limit());
    for raw in messages {
        let name = libretrv_codec::generated::p1_103_453::type_name(raw.type_id).expect("named");
        assert!(
            decode_with(set, &raw, strict).anomalies.is_empty(),
            "{name}"
        );
        let (_, report) = Redactor::apply_with_limits(set, &raw, &mut Pseudonyms::new(), strict);
        assert_eq!(report.dropped_bytes, 0, "{name}: {report:?}");
        match decode_any_owned(raw, strict).unwrap_or_else(|e| panic!("{name}: {e}")) {
            AnyMessage::AuthSessionData(envelope) => {
                assert!(matches!(
                    envelope.inner_with(strict),
                    Ok(AuthSessionDataInner::SdLoginFollowup(_))
                ));
            }
            AnyMessage::Unknown(_) => panic!("{name} is not typed"),
            _ => {}
        }
    }
}

/// The preset leaves at least eight times the fields and twice the nesting the schema's login messages
/// need (INFERRED numbers; see `ParseLimits::PRE_AUTH`). A schema change that eats the headroom fails
/// here and calls for a new look at the preset.
#[test]
fn the_pre_auth_preset_leaves_headroom_over_the_schema() {
    let set = p1();
    // Login-stage messages a client sends before trvd has authenticated it, with the inner type the
    // login carries for envelopes (docs/flows.md sections 1 to 3).
    let login: [(&str, Option<&str>); 7] = [
        ("AUTH_HANDSHAKE", None),
        ("AUTH_LOGIN", None),
        ("AUTH_SESSION_DATA", Some("SD_LOGIN_FOLLOWUP")),
        ("WORLD_HANDSHAKE", None),
        ("WORLD_HANDSHAKE_DONE", None),
        ("WORLD_LOGIN", None),
        ("WORLD_POST_LOGIN_ACK", None),
    ];
    let fields = |name: &str| {
        let def = set.message(name).unwrap_or_else(|| panic!("{name}"));
        def.fields.len() + def.unnumbered_fields.len()
    };
    let strict = ParseLimits::PRE_AUTH;
    for (name, inner) in login {
        let needed = fields(name) + inner.map_or(0, fields);
        let depth = usize::from(inner.is_some());
        assert!(
            needed * 8 <= strict.max_fields,
            "{name}: {needed} fields, preset {}",
            strict.max_fields
        );
        assert!(depth * 2 <= strict.max_depth, "{name}: depth {depth}");
    }
    assert!(login.len() * 2 <= strict.max_messages);
}

/// Limit errors and anomalies name numbers only, never input bytes.
#[test]
fn limit_errors_quote_nothing_from_the_input() {
    let mut login = login_messages()[1].clone();
    login.fields.extend(ones(64));
    let signature = login.fields[1].value.as_bytes().expect("signature").clone();
    let encoded = login.encode().expect("encodes");
    let anomaly = RawMessage::parse_with(encoded, ParseLimits::PRE_AUTH).expect_err("too many");
    let typed = AuthLogin::from_raw_with(&login, ParseLimits::PRE_AUTH).expect_err("too many");
    for text in [
        anomaly.to_string(),
        format!("{anomaly:?}"),
        typed.to_string(),
        format!("{typed:?}"),
    ] {
        assert!(!contains(text.as_bytes(), &signature), "{text}");
        assert!(!text.contains("authTicket"), "{text}");
        assert!(!text.contains(&ACCOUNT.to_string()), "{text}");
        assert!(!text.contains("example.invalid"), "{text}");
    }
}
