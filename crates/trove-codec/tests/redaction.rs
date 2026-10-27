//! Redaction removes every original sensitive value from a whole (fake) session, keeps pseudonyms
//! consistent across messages and connections, and leaves messages that still decode.

mod common;

use common::{contains, p1, struct_set, varint};
use trove_codec::bytes::Bytes;
use trove_codec::generated::p1_103_453::{
    AuthHandshake, AuthLogin, AuthResp1, AuthSessionData, AuthSessionDataInner, NetNm, NmUsername,
    SdLoginFollowup, SdSetUsername, WorldHandshake, WorldLogin, WorldLoginFinished,
    WorldPostLoginAck, WorldReady,
};
use trove_codec::{
    F32Bits, F64Bits, GlyphTicket, Message, Pseudonyms, RawField, RawMessage, RawValue,
    RedactionReport, Redactor, ResultValue, Scope, decode, encode_fields, split_messages, wire,
};

// Fake but realistic-looking originals; none of them is a real account.
const ACCOUNT_ID: u64 = 123_456_789_012_345;
const EMAIL: &str = "jane.player@example.com";
const SIGNATURE: &str = "c2lnbmF0dXJlLWJ5dGVzLXRoYXQtbG9vay1yZWFsLWJ1dC1hcmUtZmFrZS0xMjM0";
const TICKET_TOKEN: &str = "GLYPH_SESSION_TOKEN_7f3a9c";
const IP: &str = "203.0.113.77";
const RESP1_TOKEN: i64 = 987_654_321_987;
const FINISHED_TOKEN: i64 = 444_444_444_444;
const NONCE: i32 = -1_234_567;
const RESP2_SECRET: u64 = 555_555_555;

fn ticket_xml() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><authTicket><ticket expiration=\"2026-10-20T10:00:00Z\">\
<channelId>131</channelId><token>{TICKET_TOKEN}</token><loginDate>2026-10-18T10:00:00Z</loginDate>\
<ticketModifiedDate>2026-10-18T10:00:00Z</ticketModifiedDate><mobileKeyAvailable>false</mobileKeyAvailable>\
<authenticatedWithMobileKey>false</authenticatedWithMobileKey><ipAddress>{IP}</ipAddress>\
<ipSensitivity>0</ipSensitivity><platformServerId>0</platformServerId></ticket><account>\
<accountId>{ACCOUNT_ID}</accountId><email>{EMAIL}</email><accountStatus>ACTIVE</accountStatus>\
<accountCurrency>USD</accountCurrency><accountModifiedDate>2020-01-01T00:00:00Z</accountModifiedDate>\
<channelHandle>131</channelHandle></account></authTicket>"
    )
}

fn session() -> Vec<RawMessage> {
    let xml = ticket_xml();
    let unknown_type = RawMessage {
        type_id: 0x01AE_72B3,
        fields: vec![
            RawField::text(1, &format!("hello {EMAIL}")),
            RawField::text(2, &format!("Signature: {SIGNATURE}\n{xml}")),
            RawField::uint(3, ACCOUNT_ID),
            RawField::text(4, "harmless text"),
        ],
    };
    // An NM inner message of a known type with fields the schema does not name.
    let world_info_payload = trove_codec::EnvelopePayload::from_fields(&[
        RawField::uint(0, 7),
        RawField::text(1, EMAIL),
        RawField::uint(2, ACCOUNT_ID),
        RawField::text(3, &format!("pd{ACCOUNT_ID}")),
    ]);
    vec![
        AuthHandshake {
            version: "STABLE-103-455".into(),
            ..AuthHandshake::default()
        }
        .to_raw(),
        AuthLogin {
            ticket_xml: xml.clone().into(),
            signature: SIGNATURE.into(),
            account_id: ACCOUNT_ID,
            ..AuthLogin::default()
        }
        .to_raw(),
        AuthResp1 {
            resp1_token: RESP1_TOKEN,
            ..AuthResp1::default()
        }
        .to_raw(),
        RawMessage {
            type_id: 0x07C6_70F6, // AUTH_RESP2: layout unknown, all fields secret
            fields: vec![
                RawField::uint(1, RESP2_SECRET),
                RawField::bytes(2, b"resp2-token-bytes".to_vec()),
            ],
        },
        AuthSessionData::wrap(SdLoginFollowup {
            account_id: ACCOUNT_ID,
            unknown_fields: vec![
                RawField::uint(1, RESP2_SECRET),
                RawField::bytes(2, b"resp2-token-bytes".to_vec()),
            ],
            ..SdLoginFollowup::default()
        })
        .to_raw(),
        AuthSessionData::wrap(SdSetUsername {
            name: format!("pd{ACCOUNT_ID}").into(),
            ..SdSetUsername::default()
        })
        .to_raw(),
        NetNm {
            body: world_info_payload,
            inner_type: 0x0AB9_13FB,
            ..NetNm::default()
        }
        .to_raw(),
        WorldHandshake {
            version: "STABLE-103-455".into(),
            account_id: ACCOUNT_ID,
            email: EMAIL.into(),
            ..WorldHandshake::default()
        }
        .to_raw(),
        WorldLogin {
            account_id: ACCOUNT_ID,
            resp1_token: RESP1_TOKEN,
            session_nonce: NONCE,
            signature: SIGNATURE.into(),
            // The ticket text with its signature line, as a launcher hands it over.
            ticket_xml: format!("Signature: {SIGNATURE}\n{xml}").into(),
            ..WorldLogin::default()
        }
        .to_raw(),
        WorldLoginFinished {
            login_finished_token: FINISHED_TOKEN,
            ..WorldLoginFinished::default()
        }
        .to_raw(),
        WorldPostLoginAck {
            account_id: ACCOUNT_ID,
            session_nonce: NONCE,
            login_finished_token: FINISHED_TOKEN,
            ..WorldPostLoginAck::default()
        }
        .to_raw(),
        unknown_type,
    ]
}

fn forbidden() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("email", EMAIL.as_bytes().to_vec()),
        ("account id digits", ACCOUNT_ID.to_string().into_bytes()),
        ("account id varint", varint(ACCOUNT_ID)),
        ("signature", SIGNATURE.as_bytes().to_vec()),
        ("ticket token", TICKET_TOKEN.as_bytes().to_vec()),
        ("ticket ip", IP.as_bytes().to_vec()),
        ("ticket xml", ticket_xml().into_bytes()),
        ("resp1 token varint", varint(RESP1_TOKEN as u64)),
        ("finished token varint", varint(FINISHED_TOKEN as u64)),
        (
            "nonce zigzag",
            varint(wire::zigzag_encode(i64::from(NONCE))),
        ),
        ("resp2 secret varint", varint(RESP2_SECRET)),
        ("resp2 bytes", b"resp2-token-bytes".to_vec()),
    ]
}

#[test]
fn originals_are_present_before_redaction() {
    // Guards the test itself: every forbidden value really is in the unredacted session.
    let mut all = Vec::new();
    for message in session() {
        all.extend(message.encode().expect("encodes"));
    }
    for (what, needle) in forbidden() {
        assert!(contains(&all, &needle), "fixture lacks the {what}");
    }
}

#[test]
fn redaction_removes_every_original_and_stays_decodable() {
    let set = p1();
    let mut pseudonyms = Pseudonyms::new();
    let mut output = Vec::new();
    let mut redacted = Vec::new();
    for message in session() {
        let (clean, report) = Redactor::apply_with_report(set, &message, &mut pseudonyms);
        let bytes = clean.encode().expect("redacted message encodes");
        for (what, needle) in forbidden() {
            assert!(
                !contains(&bytes, &needle),
                "the {what} survives in message 0x{:08X} (report: {:?})",
                message.type_id,
                report.notes
            );
        }
        output.extend_from_slice(&bytes);
        redacted.push(clean);
    }

    // The redacted session still splits and decodes; only the deliberately unknown type is an anomaly.
    let items: Vec<_> = split_messages(output).collect();
    assert_eq!(items.len(), redacted.len());
    for (item, clean) in items.iter().zip(&redacted) {
        let parsed = item.message.as_ref().expect("redacted messages parse");
        assert_eq!(parsed, clean);
        let decoded = decode(set, parsed);
        if parsed.type_id == 0x01AE_72B3 {
            assert_eq!(decoded.anomalies.len(), 1, "{:?}", decoded.anomalies);
        } else {
            assert!(
                decoded.anomalies.is_empty(),
                "{}: {:?}",
                decoded.name.as_deref().unwrap_or("?"),
                decoded.anomalies
            );
        }
    }

    // Pseudonyms are consistent across messages.
    let login = AuthLogin::from_raw(&redacted[1]).expect("AUTH_LOGIN decodes");
    assert_eq!(login.account_id, 10_000_001);
    let identity =
        GlyphTicket::parse(login.ticket_xml.expose()).expect("placeholder ticket parses");
    assert_eq!(identity.account_id, 10_000_001);
    assert_eq!(identity.email.expose(), "player1@example.invalid");
    assert!(
        !login.ticket_xml.expose().starts_with("Signature:"),
        "field 0 kept its shape"
    );
    assert_eq!(login.signature.len(), SIGNATURE.len());

    let resp1 = AuthResp1::from_raw(&redacted[2]).expect("AUTH_RESP1 decodes");
    let followup = match AuthSessionData::from_raw(&redacted[4]).and_then(|m| m.inner()) {
        Ok(AuthSessionDataInner::SdLoginFollowup(inner)) => inner,
        other => panic!("followup: {other:?}"),
    };
    assert_eq!(followup.account_id, 10_000_001);
    let username = match AuthSessionData::from_raw(&redacted[5]).and_then(|m| m.inner()) {
        Ok(AuthSessionDataInner::SdSetUsername(inner)) => inner,
        other => panic!("username: {other:?}"),
    };
    assert_eq!(username.name.expose(), "player1");

    let handshake = WorldHandshake::from_raw(&redacted[7]).expect("WORLD_HANDSHAKE decodes");
    assert_eq!(handshake.account_id, 10_000_001);
    assert_eq!(handshake.email.expose(), "player1@example.invalid");
    assert_eq!(handshake.version, "STABLE-103-455");

    let world_login = WorldLogin::from_raw(&redacted[8]).expect("WORLD_LOGIN decodes");
    assert_eq!(world_login.account_id, 10_000_001);
    assert_eq!(
        world_login.resp1_token, resp1.resp1_token,
        "RESP1 token and its echo stay linked"
    );
    assert!(world_login.ticket_xml.expose().starts_with("Signature: "));
    let identity = GlyphTicket::parse(world_login.ticket_xml.expose())
        .expect("ticket with signature line parses");
    assert_eq!(identity.account_id, 10_000_001);
    assert_eq!(world_login.signature, login.signature);

    let finished =
        WorldLoginFinished::from_raw(&redacted[9]).expect("WORLD_LOGIN_FINISHED decodes");
    let ack = WorldPostLoginAck::from_raw(&redacted[10]).expect("WORLD_POST_LOGIN_ACK decodes");
    assert_eq!(ack.account_id, 10_000_001);
    assert_eq!(
        ack.session_nonce, world_login.session_nonce,
        "nonce stays linked"
    );
    assert_eq!(
        ack.login_finished_token, finished.login_finished_token,
        "token stays linked"
    );
    assert_ne!(ack.login_finished_token, FINISHED_TOKEN);

    let counts = pseudonyms.counts();
    assert_eq!(counts.0, 1, "one account");
    assert_eq!(counts.2, 1, "one email");
    let debug = format!("{pseudonyms:?}");
    assert!(
        !debug.contains(EMAIL) && !debug.contains(&ACCOUNT_ID.to_string()),
        "{debug}"
    );
}

#[test]
fn pseudonyms_carry_across_connections() {
    let set = p1();
    let mut pseudonyms = Pseudonyms::new();
    let other = WorldHandshake {
        account_id: 999_000_111,
        email: "second@example.com".into(),
        ..WorldHandshake::default()
    }
    .to_raw();
    let mine = session();
    // Connection 1: the other player's world handshake; connection 2: our login.
    let first =
        WorldHandshake::from_raw(&Redactor::apply(set, &other, &mut pseudonyms)).expect("decodes");
    let login =
        AuthLogin::from_raw(&Redactor::apply(set, &mine[1], &mut pseudonyms)).expect("decodes");
    let again =
        WorldHandshake::from_raw(&Redactor::apply(set, &other, &mut pseudonyms)).expect("decodes");
    assert_eq!(first.account_id, 10_000_001);
    assert_eq!(login.account_id, 10_000_002);
    assert_eq!(again, first);
    assert_eq!(first.email.expose(), "player1@example.invalid");
}

#[test]
fn unparseable_sensitive_payloads_are_cut() {
    let set = p1();
    // P1's example: ten fake echo bytes that do not parse as fields.
    let doc = common::hex(
        "1d 00 00 00 cc 6b fd 01 0e 11 03 ce c2 f1 05 aa aa aa aa aa aa aa aa aa aa 21 0f 13 cc fe af 59 0f",
    );
    let raw = RawMessage::parse(doc).expect("parses");
    let mut pseudonyms = Pseudonyms::new();
    let (clean, report) = Redactor::apply_with_report(set, &raw, &mut pseudonyms);
    assert_eq!(report.dropped_bytes, 12, "{report:?}");
    let bytes = clean.encode().expect("encodes");
    assert!(!contains(&bytes, &varint(12_345_678)));
    assert!(!contains(&bytes, &[0xaa; 4]));
    // The parsed prefix (the account id) survives, pseudonymised; the cut tail took field 4 with it, which
    // the decoder reports. The original was no more decodable: its inner sequence did not parse at all.
    let envelope = AuthSessionData::from_raw(&clean).expect("envelope decodes");
    let inner = envelope.body.parse().expect("inner sequence parses now");
    assert_eq!(
        inner,
        [RawField::new(0, trove_codec::RawValue::Varint(10_000_001))]
    );
    let decoded = decode(set, &clean);
    assert_eq!(
        decoded.inner().and_then(|m| m.name.as_deref()),
        Some("SD_LOGIN_FOLLOWUP")
    );
    assert_eq!(
        decoded.anomalies,
        ["body.unknown_4: required field 4 is missing"]
    );
}

#[test]
fn repeats_of_marked_fields_are_redacted_too() {
    let set = p1();
    let mut raw = WorldHandshake {
        account_id: ACCOUNT_ID,
        email: EMAIL.into(),
        ..WorldHandshake::default()
    }
    .to_raw();
    raw.fields.push(RawField::uint(2, 222_333_444_555));
    raw.fields
        .push(RawField::text(3, "other.address@example.com"));
    let mut pseudonyms = Pseudonyms::new();
    let bytes = Redactor::apply(set, &raw, &mut pseudonyms)
        .encode()
        .expect("encodes");
    assert!(!contains(&bytes, &varint(222_333_444_555)));
    assert!(!contains(&bytes, b"other.address@example.com"));
    assert!(!contains(&bytes, EMAIL.as_bytes()));
    assert_eq!(pseudonyms.counts().0, 2, "both account ids got pseudonyms");
}

#[test]
fn messages_without_sensitive_values_are_unchanged() {
    let set = p1();
    let mut pseudonyms = Pseudonyms::new();
    let channel_join =
        RawMessage::parse(common::hex("07 00 00 00 77 ae 99 0f 03 7b 0f")).expect("parses");
    for raw in [AuthHandshake::default().to_raw(), channel_join] {
        assert_eq!(Redactor::apply(set, &raw, &mut pseudonyms), raw);
    }
}

fn login() -> RawMessage {
    AuthLogin {
        ticket_xml: ticket_xml().into(),
        signature: SIGNATURE.into(),
        account_id: ACCOUNT_ID,
        ..AuthLogin::default()
    }
    .to_raw()
}

/// NM_USERNAME marks every unnamed field personal, which rewrites text only; an integer there that equals a
/// known account id must still go.
#[test]
fn integers_in_personal_fields_are_still_scrubbed() {
    let set = p1();
    let mut pseudonyms = Pseudonyms::new();
    Redactor::apply(set, &login(), &mut pseudonyms);
    let nm = NetNm::wrap(NmUsername {
        unknown_fields: vec![
            RawField::text(0, "Some Name"),
            RawField::uint(1, ACCOUNT_ID),
        ],
    })
    .to_raw();
    let bytes = Redactor::apply(set, &nm, &mut pseudonyms)
        .encode()
        .expect("encodes");
    assert!(
        !contains(&bytes, &varint(ACCOUNT_ID)),
        "account id survives"
    );
    assert!(!contains(&bytes, b"Some Name"), "name survives");
}

/// A marked value of fewer than three byte values (four zero bytes in a binary field marked personal) is
/// replaced where it is marked, but not searched for elsewhere: it would match runs in unrelated data.
#[test]
fn low_variety_marked_values_are_not_searched_elsewhere() {
    let set = p1();
    let mut pseudonyms = Pseudonyms::new();
    let nm = NetNm::wrap(NmUsername {
        unknown_fields: vec![
            RawField::bytes(0, vec![0u8; 4]),
            RawField::text(2, "Some Name"),
        ],
    })
    .to_raw();
    Redactor::learn(set, &nm, &mut pseudonyms);
    assert_eq!(pseudonyms.counts().3, 2, "both values got a pseudonym");
    let other = RawMessage {
        type_id: 0x0C0F_1766,
        fields: vec![RawField::bytes(1, b"Some Name \0\0\0\0\0\0 end".to_vec())],
    };
    let bytes = Redactor::apply(set, &other, &mut pseudonyms)
        .encode()
        .expect("encodes");
    assert!(!contains(&bytes, b"Some Name"), "the name survives");
    assert!(
        contains(&bytes, b" \0\0\0\0\0\0 end"),
        "the zero run was overwritten"
    );
}

/// The ticket's own token, the client IP it records and its signature line identify the session or the
/// player; they are scrubbed wherever they reappear.
#[test]
fn ticket_values_are_scrubbed_elsewhere() {
    const LINE_SIGNATURE: &str = "bGluZS1zaWduYXR1cmUtb25seS1pbi10aGUtdGlja2V0LXRleHQtMDAwMDAwMDA=";
    let set = p1();
    let mut pseudonyms = Pseudonyms::new();
    let world_login = WorldLogin {
        account_id: ACCOUNT_ID,
        signature: SIGNATURE.into(),
        ticket_xml: format!("Signature: {LINE_SIGNATURE}\n{}", ticket_xml()).into(),
        ..WorldLogin::default()
    }
    .to_raw();
    Redactor::apply(set, &world_login, &mut pseudonyms);
    let elsewhere = RawMessage {
        type_id: 0x0C0F_1766,
        fields: vec![
            RawField::text(1, &format!("token={TICKET_TOKEN}")),
            RawField::text(2, &format!("peer {IP}:6560")),
            RawField::text(3, LINE_SIGNATURE),
        ],
    };
    let bytes = Redactor::apply(set, &elsewhere, &mut pseudonyms)
        .encode()
        .expect("encodes");
    for (what, needle) in [
        ("token", TICKET_TOKEN),
        ("ip", IP),
        ("signature line", LINE_SIGNATURE),
    ] {
        assert!(
            !contains(&bytes, needle.as_bytes()),
            "the ticket {what} survives"
        );
    }
}

/// Values that show up unmarked before their marked occurrence survive a single pass, and are caught when
/// the capture is learned first.
#[test]
fn learning_first_catches_earlier_unmarked_values() {
    let set = p1();
    let early = RawMessage {
        type_id: 0x0C0F_1766,
        fields: vec![
            RawField::text(1, &format!("hello {EMAIL}")),
            RawField::uint(2, ACCOUNT_ID),
        ],
    };
    let capture = [early.clone(), login()];

    let mut single_pass = Pseudonyms::new();
    let bytes = Redactor::apply(set, &early, &mut single_pass)
        .encode()
        .expect("encodes");
    assert!(
        contains(&bytes, EMAIL.as_bytes()),
        "documents the one-pass limit"
    );

    let mut pseudonyms = Pseudonyms::new();
    for message in &capture {
        Redactor::learn(set, message, &mut pseudonyms);
    }
    for message in &capture {
        let bytes = Redactor::apply(set, message, &mut pseudonyms)
            .encode()
            .expect("encodes");
        for (what, needle) in forbidden() {
            assert!(!contains(&bytes, &needle), "the {what} survives");
        }
    }
    assert_eq!(
        pseudonyms.counts().0,
        1,
        "learning assigned the pseudonym once"
    );
}

/// Session nonces are often negative; a known one in an unmarked field is replaced like any other token.
#[test]
fn negative_tokens_are_scrubbed_in_unmarked_fields() {
    let set = p1();
    let mut pseudonyms = Pseudonyms::new();
    let world_login = WorldLogin {
        account_id: ACCOUNT_ID,
        session_nonce: NONCE,
        signature: SIGNATURE.into(),
        ticket_xml: ticket_xml().into(),
        ..WorldLogin::default()
    }
    .to_raw();
    Redactor::apply(set, &world_login, &mut pseudonyms);
    let echo = RawMessage {
        type_id: 0x0C0F_1766,
        fields: vec![RawField::int(1, i64::from(NONCE))],
    };
    let clean = Redactor::apply(set, &echo, &mut pseudonyms);
    assert_ne!(clean.fields[0].value, RawValue::Zigzag(i64::from(NONCE)));
}

/// A payload walk redacts what parses and drops what does not: an AUTH_LOGIN with a field this codec
/// cannot parse (wire 39) still holds the ticket, so none of it may reach the output.
#[test]
fn payload_redaction_drops_unparseable_messages() {
    let set = p1();
    let mut broken = login().encode().expect("encodes");
    broken.pop(); // the end marker
    broken.extend([0x27, 0x00, 0x0f]); // field 0, wire 39 (payload unknown), then the end marker
    let total = u32::try_from(broken.len() - 4).expect("small");
    broken[..4].copy_from_slice(&total.to_le_bytes());

    let mut payload = Vec::new();
    AuthHandshake::default()
        .to_raw()
        .encode_into(&mut payload)
        .expect("encodes");
    payload.extend_from_slice(&broken);
    WorldReady::default()
        .to_raw()
        .encode_into(&mut payload)
        .expect("encodes");
    payload.extend([1, 2, 3]);

    let mut pseudonyms = Pseudonyms::new();
    let (out, report) = Redactor::apply_payload(set, payload, &mut pseudonyms);
    for (what, needle) in forbidden() {
        assert!(!contains(&out, &needle), "the {what} survives");
    }
    assert_eq!(report.dropped_bytes, broken.len() + 3, "{:?}", report.notes);
    assert_eq!(report.notes.len(), 2, "{:?}", report.notes);
    assert!(
        report.notes.iter().all(|n| !n.contains(EMAIL)),
        "{:?}",
        report.notes
    );
    let kept: Vec<u32> = split_messages(out)
        .map(|item| item.message.map(|m| m.type_id).expect("output parses"))
        .collect();
    assert_eq!(kept, [0x0609_C1E0, 0x01FD_6115]);
}

/// A `HOLDER` of `common::struct_set` with personal names in a struct, in a list of structs, in a struct
/// marked personal and in an unknown field's struct; account ids in a marked list and unmarked in an
/// unknown list and an unknown struct; a struct marked secret.
fn holder() -> RawMessage {
    let chat = |text: &str| RawMessage {
        type_id: 0x100,
        fields: vec![RawField::text(1, text), RawField::uint(4, 3)],
    };
    RawMessage {
        type_id: 1,
        fields: vec![
            RawField::embedded(0, chat("Mallory Example")),
            RawField::list(
                1,
                vec![
                    RawValue::Struct(chat("Trent Example")),
                    RawValue::Struct(chat("Mallory Example")),
                ],
            ),
            RawField::f64(2, 0.527),
            RawField::embedded(
                3,
                RawMessage {
                    type_id: 0x999,
                    fields: vec![RawField::text(0, "Peggy Example"), RawField::uint(1, 42)],
                },
            ),
            RawField::list(4, vec![RawValue::Varint(ACCOUNT_ID)]),
            RawField::embedded(
                5,
                RawMessage {
                    type_id: 0x998,
                    fields: vec![
                        RawField::f64(0, 3.5),
                        RawField::uint(1, RESP2_SECRET),
                        RawField::text(2, "opaque secret text"),
                    ],
                },
            ),
            RawField::embedded(9, chat("Victor Example")),
            RawField::list(10, vec![RawValue::Varint(ACCOUNT_ID), RawValue::One]),
            RawField::embedded(
                11,
                RawMessage {
                    type_id: 0x997,
                    fields: vec![RawField::uint(0, ACCOUNT_ID)],
                },
            ),
        ],
    }
}

#[test]
fn structs_and_lists_are_redacted_inside() {
    let dir = tempfile::tempdir().expect("tempdir");
    let set = struct_set(dir.path());
    let raw = holder();
    let mut pseudonyms = Pseudonyms::new();
    Redactor::learn(&set, &raw, &mut pseudonyms);
    let (clean, report) = Redactor::apply_with_report(&set, &raw, &mut pseudonyms);
    let bytes = clean.encode().expect("encodes");
    for name in ["Mallory", "Trent", "Peggy", "Victor", "opaque secret text"] {
        assert!(!contains(&bytes, name.as_bytes()), "{name} survived");
    }
    assert!(
        !contains(&bytes, &varint(ACCOUNT_ID)),
        "account id survived"
    );
    assert!(!contains(&bytes, &varint(RESP2_SECRET)), "secret survived");
    assert_eq!(report.dropped_bytes, 0, "{:?}", report.notes);

    // The same name gets the same pseudonym in a struct and in a list of structs.
    let text = |value: &RawValue| -> String {
        let text = value.as_struct().expect("struct").fields[0]
            .value
            .as_bytes()
            .expect("text");
        String::from_utf8(text.to_vec()).expect("utf-8")
    };
    let field = |num: u32| &clean.field(num).expect("field").value;
    let list = field(1).as_list().expect("list");
    assert_eq!(text(field(0)), text(&list[1]));
    assert_ne!(text(field(0)), text(&list[0]));
    assert!(text(field(0)).starts_with("player"));
    // The unmarked integer in a CHAT and the double outside any mark stay; under the secret mark the
    // double is zeroed, the integer a placeholder and the text a same-length fill.
    assert_eq!(
        field(0).as_struct().expect("chat").fields[1],
        RawField::uint(4, 3)
    );
    assert_eq!(field(2).as_f64(), Some(0.527));
    let sealed = field(5).as_struct().expect("sealed");
    assert_eq!(sealed.type_id, 0x998);
    assert_eq!(sealed.fields[0].value, RawValue::F64(F64Bits::default()));
    assert_eq!(
        sealed.fields[1].value.as_int(),
        Some(i128::from(trove_codec::redact::TOKEN_PSEUDONYM_BASE))
    );
    assert_eq!(sealed.fields[2], RawField::text(2, &"A".repeat(18)));
    // The account id learned from the marked list is replaced unmarked, in a list and a struct.
    let pseudonym = i128::from(trove_codec::redact::ACCOUNT_PSEUDONYM_BASE);
    assert_eq!(
        field(4).as_list().expect("ids")[0].as_int(),
        Some(pseudonym)
    );
    assert_eq!(
        field(10).as_list().expect("list")[0].as_int(),
        Some(pseudonym)
    );
    assert_eq!(
        field(11).as_struct().expect("struct").fields[0]
            .value
            .as_int(),
        Some(pseudonym)
    );
    // The result still parses back to itself and decodes cleanly.
    assert_eq!(RawMessage::parse(bytes).expect("parses"), clean);
    let decoded = decode(&set, &clean);
    assert!(decoded.anomalies.is_empty(), "{:?}", decoded.anomalies);
}

/// A byte (wire 4), and a float and a result as a hinted parse gives them, are redacted as their kin
/// are: under the secret mark the numbers become 0 and a result's text a same-length fill, under the
/// personal mark the text a pseudonym; unmarked, a result's text is scanned for what was learned.
#[test]
fn bytes_floats_and_results_are_redacted_like_their_kin() {
    let dir = tempfile::tempdir().expect("tempdir");
    let set = struct_set(dir.path());
    let result = |code, text: &'static str| {
        RawValue::Result(Box::new(ResultValue {
            code,
            text: Bytes::from_static(text.as_bytes()),
        }))
    };
    let raw = RawMessage {
        type_id: 1,
        fields: vec![
            RawField::embedded(
                3,
                RawMessage {
                    type_id: 0x999,
                    fields: vec![
                        RawField::new(0, result(2, "Peggy Example")),
                        RawField::new(1, RawValue::Byte(0xEE)),
                    ],
                },
            ),
            RawField::embedded(
                5,
                RawMessage {
                    type_id: 0x998,
                    fields: vec![
                        RawField::new(0, RawValue::Byte(0xEE)),
                        RawField::new(1, RawValue::F32(F32Bits::from_f32(3.5))),
                        RawField::new(2, result(7, "opaque secret text")),
                    ],
                },
            ),
            RawField::new(12, RawValue::Byte(9)),
            RawField::new(13, RawValue::F32(F32Bits::from_f32(0.5))),
            RawField::new(14, result(-5, "it said opaque secret text")),
        ],
    };
    let mut pseudonyms = Pseudonyms::new();
    Redactor::learn(&set, &raw, &mut pseudonyms);
    let (clean, report) = Redactor::apply_with_report(&set, &raw, &mut pseudonyms);
    let bytes = clean.encode().expect("encodes");
    for text in ["Peggy", "opaque secret text"] {
        assert!(!contains(&bytes, text.as_bytes()), "{text} survived");
    }
    assert_eq!(report.dropped_bytes, 0, "{:?}", report.notes);
    let field = |num: u32| &clean.field(num).expect("field").value;
    let private = field(3).as_struct().expect("private");
    let named = private.fields[0].value.as_result().expect("a result");
    assert_eq!(named.code, 2);
    assert!(named.text.starts_with(b"player"), "{named:?}");
    assert_eq!(private.fields[1].value, RawValue::Byte(0xEE));
    let sealed = field(5).as_struct().expect("sealed");
    assert_eq!(sealed.fields[0].value, RawValue::Byte(0));
    assert_eq!(sealed.fields[1].value, RawValue::F32(F32Bits::default()));
    assert_eq!(
        sealed.fields[2].value.as_result(),
        Some(&ResultValue {
            code: 7,
            text: Bytes::from("A".repeat(18)),
        })
    );
    assert_eq!(field(12), &RawValue::Byte(9));
    assert_eq!(field(13), &RawValue::F32(F32Bits::from_f32(0.5)));
    let scanned = field(14).as_result().expect("a result");
    assert_eq!(scanned.code, -5);
    assert!(scanned.text.starts_with(b"it said "), "{scanned:?}");
    assert_eq!(scanned.text.len(), "it said opaque secret text".len());
}

#[test]
fn structs_and_lists_without_sensitive_values_are_unchanged() {
    let raw = RawMessage {
        type_id: 0x0123_4567,
        fields: vec![
            RawField::f64(0, -2.0),
            RawField::embedded(
                1,
                RawMessage {
                    type_id: 0x0C4F_BF93,
                    fields: vec![RawField::text(0, "plain"), RawField::uint(1, 2)],
                },
            ),
            RawField::list(
                2,
                vec![
                    RawValue::List(vec![RawValue::Zero]),
                    RawValue::Struct(RawMessage::empty(3)),
                ],
            ),
        ],
    };
    let bytes = raw.encode().expect("encodes");
    let (out, report) = Redactor::apply_payload(p1(), bytes.clone(), &mut Pseudonyms::new());
    assert_eq!(out, bytes, "{:?}", report.notes);
}

/// Schema set p1-103-455, which marks chat text, chat senders and social-list entries.
fn p455() -> &'static trove_codec::schema::SchemaSet {
    common::catalog()
        .schema_set("p1-103-455")
        .expect("schema set p1-103-455")
}

const CHAT_MESSAGE: u32 = 0x0838_0FE1;
const NET_NM: u32 = 0x0ADD_4D4E;

/// A chat line laid out as CHAT_MESSAGE: line kind, sender, text and channel.
fn chat_fields(sender: &str, text: &str, channel: &str) -> Vec<RawField> {
    vec![
        RawField::int(0, -256),
        RawField::text(1, sender),
        RawField::text(7, text),
        RawField::text(9, channel),
        RawField::new(10, RawValue::One),
    ]
}

/// `fields` as the inner message `inner` of a NET_NM.
fn net_nm(inner: u32, fields: &[RawField]) -> RawMessage {
    RawMessage {
        type_id: NET_NM,
        fields: vec![
            RawField::nested(1, fields),
            RawField::uint(2, u64::from(inner)),
        ],
    }
}

/// Redacts `messages` the way a capture tool does: learn from every one, then apply to each.
fn redact_all(
    set: &trove_codec::schema::SchemaSet,
    messages: &[RawMessage],
) -> (Vec<RawMessage>, RedactionReport) {
    let mut pseudonyms = Pseudonyms::new();
    for raw in messages {
        Redactor::learn(set, raw, &mut pseudonyms);
    }
    let mut total = RedactionReport::default();
    let out = messages
        .iter()
        .map(|raw| {
            let (clean, report) = Redactor::apply_with_report(set, raw, &mut pseudonyms);
            total.replaced += report.replaced;
            total.scrubbed += report.scrubbed;
            total.dropped_bytes += report.dropped_bytes;
            total.non_canonical += report.non_canonical;
            clean
        })
        .collect();
    (out, total)
}

fn all_bytes(messages: &[RawMessage]) -> Vec<u8> {
    messages
        .iter()
        .flat_map(|m| m.encode().expect("encodes"))
        .collect()
}

/// An unknown field that parses as a field sequence is read the same way by the learning pass as by the
/// rewrite: a marked value in a struct inside it is learned first, so its unmarked copy in an earlier
/// field is scrubbed too.
#[test]
fn marked_values_in_guessed_sequences_are_learned_first() {
    let set = p455();
    let line = RawMessage {
        type_id: CHAT_MESSAGE,
        fields: vec![
            RawField::text(1, "zqsender77"),
            RawField::text(7, "zq secret chat line"),
            RawField::text(9, "#c"),
        ],
    };
    let raw = RawMessage {
        type_id: 0x7777_0001,
        fields: vec![
            RawField::text(0, "seen zqsender77 here"),
            RawField::new(
                1,
                RawValue::Bytes(encode_fields(&[RawField::embedded(0, line)]).into()),
            ),
        ],
    };
    let mut pseudonyms = Pseudonyms::new();
    Redactor::learn(set, &raw, &mut pseudonyms);
    assert_eq!(pseudonyms.counts().3, 2, "{pseudonyms:?}");
    let clean = Redactor::apply(set, &raw, &mut pseudonyms);
    let bytes = clean.encode().expect("encodes");
    for value in ["zqsender77", "zq secret chat line"] {
        assert!(!contains(&bytes, value.as_bytes()), "{value} survived");
    }
}

/// A boolean under a secret mark keeps its value (it has no pseudonym, and a placeholder would not
/// decode); integers next to it become placeholders that fit their type.
#[test]
fn booleans_keep_their_value_under_secret_marks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let set = common::temp_set(
        dir.path(),
        &["TOP"],
        &["FLAGS"],
        "TOP:
  fields:
    - {num: 0, name: flags, kind: struct, message: FLAGS, sensitive: secret}
FLAGS:
  fields:
    - {num: 0, name: on, kind: bool, optional: true}
    - {num: 1, name: small, kind: int, int: u8, optional: true}
",
    );
    let raw = RawMessage {
        type_id: 1,
        fields: vec![RawField::embedded(
            0,
            RawMessage {
                type_id: 0x100,
                fields: vec![RawField::new(0, RawValue::One), RawField::uint(1, 200)],
            },
        )],
    };
    let (out, _) = redact_all(&set, std::slice::from_ref(&raw));
    let flags = out[0]
        .field(0)
        .and_then(|f| f.value.as_struct())
        .expect("flags");
    assert_eq!(flags.fields[0].value, RawValue::One);
    assert_eq!(flags.fields[1].value.as_int(), Some(255));
    let decoded = decode(&set, &out[0]);
    assert!(decoded.anomalies.is_empty(), "{:?}", decoded.anomalies);
}

/// Fields of kind byte, f32 and f64 under a secret mark become 0 and still decode as their kind: a 1
/// that travelled as wire 1 becomes wire 0, not an integer placeholder, and none of them is learned as
/// a token. A result keeps its code, and its text becomes a same-length fill.
#[test]
fn numbers_keep_their_kind_under_secret_marks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let set = common::temp_set(
        dir.path(),
        &["TOP"],
        &["NUMBERS"],
        "TOP:
  fields:
    - {num: 0, name: numbers, kind: struct, message: NUMBERS, sensitive: secret}
NUMBERS:
  fields:
    - {num: 0, name: level, kind: byte, optional: true}
    - {num: 1, name: speed, kind: f32, optional: true}
    - {num: 2, name: clock, kind: f64, optional: true}
    - {num: 3, name: big, kind: f64, optional: true}
    - {num: 4, name: outcome, kind: result, optional: true}
",
    );
    let raw = RawMessage {
        type_id: 1,
        fields: vec![RawField::embedded(
            0,
            RawMessage {
                type_id: 0x100,
                fields: vec![
                    RawField::new(0, RawValue::One),
                    RawField::new(1, RawValue::One),
                    RawField::new(2, RawValue::One),
                    RawField::f64(3, 2.5),
                    RawField::new(
                        4,
                        RawValue::Result(Box::new(ResultValue {
                            code: 3,
                            text: Bytes::from_static(b"reason"),
                        })),
                    ),
                ],
            },
        )],
    };
    let mut pseudonyms = Pseudonyms::new();
    Redactor::learn(&set, &raw, &mut pseudonyms);
    assert_eq!(pseudonyms.counts().1, 0, "numbers are no tokens");
    let (out, _) = redact_all(&set, std::slice::from_ref(&raw));
    let numbers = out[0]
        .field(0)
        .and_then(|f| f.value.as_struct())
        .expect("numbers");
    let values: Vec<RawValue> = numbers.fields.iter().map(|f| f.value.clone()).collect();
    assert_eq!(
        values,
        [
            RawValue::Zero,
            RawValue::Zero,
            RawValue::Zero,
            RawValue::F64(F64Bits::default()),
            RawValue::Result(Box::new(ResultValue {
                code: 3,
                text: Bytes::from_static(b"AAAAAA"),
            })),
        ]
    );
    let decoded = decode(&set, &out[0]);
    assert!(decoded.anomalies.is_empty(), "{:?}", decoded.anomalies);
}

/// Personal text becomes an email pseudonym only when it is one address as a whole: a chat line with an
/// `@` becomes `player<k>`, so no address-shaped text is left in the output (the next field's tag byte
/// could otherwise run into its host name).
#[test]
fn chat_lines_with_an_at_sign_are_names() {
    use trove_codec::redact::{email_words, is_email_address};
    assert!(is_email_address("jane.player@example.com"));
    assert!(is_email_address(" jane@mail.example.org "));
    for text in [
        "see you @ 9 tonight",
        "mail jane@mail.test now",
        "a@b",
        "@x.org",
        "a@b.c",
    ] {
        assert!(!is_email_address(text), "{text}");
    }
    assert_eq!(
        email_words("mail <jane@mail.test>, or bob@x.org").collect::<Vec<_>>(),
        ["jane@mail.test", "bob@x.org"]
    );

    let set = p455();
    let raw = net_nm(
        CHAT_MESSAGE,
        &chat_fields("Zorbulax", "see you @ 9 tonight", "$Channel_Global"),
    );
    let (out, _) = redact_all(set, std::slice::from_ref(&raw));
    let bytes = out[0].encode().expect("encodes");
    for value in ["Zorbulax", "see you", "example.invalid"] {
        assert!(!contains(&bytes, value.as_bytes()), "{value}");
    }
    assert!(contains(&bytes, b"$Channel_Global"));
}

/// Chat text is free text: replaced where it is marked, but searched for in unmarked data only when it is
/// specific enough. A short line (often a common word) leaves asset paths alone; a longer one is scrubbed.
#[test]
fn short_chat_lines_are_not_searched_elsewhere() {
    let set = p455();
    let spawn = |num: u64, path: &str| RawMessage {
        type_id: 0x0C31_A170, // WORLD_SPAWN_ENTITY
        fields: vec![
            RawField::uint(0, num),
            RawField::new(1, RawValue::Bytes(path.as_bytes().to_vec().into())),
            RawField::text(2, path),
        ],
    };
    let messages = [
        net_nm(CHAT_MESSAGE, &chat_fields("Zorbulax", "item", "#c")),
        net_nm(
            CHAT_MESSAGE,
            &chat_fields("Zorbulax", "meet me at the portal", "#c"),
        ),
        spawn(1, "item/weapon/sword_1"),
        spawn(2, "notes: meet me at the portal"),
    ];
    let (out, _) = redact_all(set, &messages);
    assert_eq!(out[2], messages[2], "the short line hit an asset path");
    let bytes = all_bytes(&out);
    assert!(!contains(&bytes, b"meet me at the portal"));
    assert!(!contains(&bytes, b"Zorbulax"));
    // Where it is marked, the short line is replaced too.
    let inner = trove_codec::parse_fields(
        out[0]
            .field(1)
            .and_then(|f| f.value.as_bytes())
            .expect("body"),
    )
    .expect("parses");
    let text = inner.iter().find(|f| f.num == 7).expect("text");
    assert!(
        text.value
            .as_bytes()
            .is_some_and(|t| t.starts_with(b"player"))
    );
}

/// A struct whose type id is not the type its field names keeps that type's marks as a floor: a social
/// entry of an unknown type has its name and id replaced too, and decoding masks them.
#[test]
fn a_struct_of_another_type_keeps_the_named_types_marks() {
    let set = p455();
    let entry = |type_id: u32, name: &str, id: u64| {
        RawValue::Struct(RawMessage {
            type_id,
            fields: vec![RawField::text(0, name), RawField::uint(1, id)],
        })
    };
    let raw = net_nm(
        0x09CE_8109, // NM_SOCIAL_LIST
        &[RawField::list(
            0,
            vec![
                entry(0x0C4F_BF93, "Friendy", 123_456_789),
                entry(0x0C4F_BF94, "Hiddenname", 987_654_321),
            ],
        )],
    );
    let decoded = decode(set, &raw);
    let shown = format!("{decoded} {}", decoded.to_json());
    for value in ["Friendy", "Hiddenname", "123456789", "987654321"] {
        assert!(!shown.contains(value), "{value} shown: {shown}");
    }
    assert!(
        decoded
            .anomalies
            .iter()
            .any(|a| a.contains("embedded type 0x0C4FBF94 is not SOCIAL_ENTRY")),
        "{:?}",
        decoded.anomalies
    );
    let (out, _) = redact_all(set, std::slice::from_ref(&raw));
    let bytes = out[0].encode().expect("encodes");
    for value in ["Friendy", "Hiddenname"] {
        assert!(!contains(&bytes, value.as_bytes()), "{value}");
    }
    for id in [123_456_789, 987_654_321] {
        assert!(!contains(&bytes, &varint(id)), "{id}");
    }
}

/// A nested sequence the redactor must re-encode, but whose bytes are not their canonical encoding (a
/// non-minimal varint), is counted: re-encoding it changes a byte nothing targeted.
#[test]
fn non_canonical_nested_sequences_are_counted() {
    let set = p455();
    let mut inner = vec![0x03, 0xff, 0x83, 0x00]; // field 0, wire 3: 511 in three bytes
    inner.extend(encode_fields(
        &chat_fields("Zorbulax", "hello there", "#c")[1..],
    ));
    let raw = RawMessage {
        type_id: NET_NM,
        fields: vec![
            RawField::new(1, RawValue::Bytes(inner.into())),
            RawField::uint(2, u64::from(CHAT_MESSAGE)),
        ],
    };
    let (_, report) = redact_all(set, std::slice::from_ref(&raw));
    assert_eq!(report.non_canonical, 1);
    // The same line in its canonical form is rewritten without a count.
    let canonical = net_nm(CHAT_MESSAGE, &chat_fields("Zorbulax", "hello there", "#c"));
    let (_, report) = redact_all(set, std::slice::from_ref(&canonical));
    assert_eq!(report.non_canonical, 0);
}

/// The ticket-only scope (the owner's policy of 2026-10-23) takes the ticket away, its signature
/// and `<token>` wherever they appear, and nothing else: account ids, the email, session tokens
/// and every message without a ticket travel as they were; the placeholder ticket carries a
/// placeholder identity, and the login's own account id field stays.
#[test]
fn the_ticket_only_scope_removes_the_ticket_and_nothing_else() {
    let set = p1();
    let messages = session();
    let mut pseudonyms = Pseudonyms::with_scope(Scope::TicketOnly);
    for raw in &messages {
        Redactor::learn(set, raw, &mut pseudonyms);
    }
    let redacted: Vec<RawMessage> = messages
        .iter()
        .map(|raw| Redactor::apply(set, raw, &mut pseudonyms))
        .collect();
    let all = all_bytes(&redacted);
    for (what, needle) in [
        ("signature", SIGNATURE.as_bytes().to_vec()),
        ("ticket token", TICKET_TOKEN.as_bytes().to_vec()),
        ("ticket ip", IP.as_bytes().to_vec()),
        ("ticket xml", ticket_xml().into_bytes()),
    ] {
        assert!(!contains(&all, &needle), "the {what} survived");
    }
    for (what, needle) in [
        ("email", EMAIL.as_bytes().to_vec()),
        ("account id digits", ACCOUNT_ID.to_string().into_bytes()),
        ("account id varint", varint(ACCOUNT_ID)),
        ("resp1 token varint", varint(RESP1_TOKEN as u64)),
        ("finished token varint", varint(FINISHED_TOKEN as u64)),
        ("resp2 secret varint", varint(RESP2_SECRET)),
        ("resp2 bytes", b"resp2-token-bytes".to_vec()),
    ] {
        assert!(contains(&all, &needle), "the {what} was removed");
    }
    // Every message without the ticket is byte for byte as it was.
    for (before, after) in messages.iter().zip(&redacted) {
        let ticket = [AuthLogin::TYPE_ID, WorldLogin::TYPE_ID, 0x01AE_72B3];
        if !ticket.contains(&before.type_id) {
            assert_eq!(
                before.encode().unwrap(),
                after.encode().unwrap(),
                "0x{:08X}",
                before.type_id
            );
        }
    }
    // The placeholder ticket carries the placeholder identity; the login's account id stays.
    let login = AuthLogin::from_raw(&redacted[1]).unwrap();
    let identity = GlyphTicket::parse(login.ticket_xml.expose()).unwrap();
    assert_eq!(identity.account_id, 10_000_001);
    assert_eq!(identity.email.expose(), "player@example.invalid");
    assert_eq!(login.account_id, ACCOUNT_ID);
}

/// The ticket-and-account-ids scope (trove-contrib's policy of 2026-10-27) takes the ticket away as
/// the ticket-only scope does, and replaces the account id with its pseudonym wherever it travels:
/// the marked fields, the placeholder ticket and its decimal text (padded to the same length, so it
/// reads as the pseudonym). The email, session tokens and other secrets stay.
#[test]
fn the_ticket_and_account_ids_scope_replaces_the_account_id() {
    let set = p1();
    let messages = session();
    let mut pseudonyms = Pseudonyms::with_scope(Scope::TicketAndAccountIds);
    for raw in &messages {
        Redactor::learn(set, raw, &mut pseudonyms);
    }
    let redacted: Vec<RawMessage> = messages
        .iter()
        .map(|raw| Redactor::apply(set, raw, &mut pseudonyms))
        .collect();
    let all = all_bytes(&redacted);
    for (what, needle) in [
        ("signature", SIGNATURE.as_bytes().to_vec()),
        ("ticket token", TICKET_TOKEN.as_bytes().to_vec()),
        ("ticket xml", ticket_xml().into_bytes()),
        ("account id digits", ACCOUNT_ID.to_string().into_bytes()),
        ("account id varint", varint(ACCOUNT_ID)),
    ] {
        assert!(!contains(&all, &needle), "the {what} survived");
    }
    for (what, needle) in [
        ("email", EMAIL.as_bytes().to_vec()),
        ("resp1 token varint", varint(RESP1_TOKEN as u64)),
        ("finished token varint", varint(FINISHED_TOKEN as u64)),
    ] {
        assert!(contains(&all, &needle), "the {what} was removed");
    }
    let login = AuthLogin::from_raw(&redacted[1]).unwrap();
    let identity = GlyphTicket::parse(login.ticket_xml.expose()).unwrap();
    assert_eq!(identity.account_id, 10_000_001);
    assert_eq!(identity.email.expose(), "player@example.invalid");
    assert_eq!(login.account_id, 10_000_001);
    assert_eq!(pseudonyms.counts(), (1, 0, 0, 0));
}

#[test]
fn padded_digits_read_as_the_pseudonym() {
    use trove_codec::redact::padded_digits;
    assert_eq!(padded_digits(10_000_001, 15), b"000000010000001");
    assert_eq!(padded_digits(10_000_001, 8), b"10000001");
    assert_eq!(padded_digits(10_000_001, 6), b"000000");
}
