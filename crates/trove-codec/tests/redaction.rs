//! Redaction removes every original sensitive value from a whole (fake) session, keeps pseudonyms
//! consistent across messages and connections, and leaves messages that still decode.

mod common;

use common::{contains, p1, varint};
use trove_codec::generated::p1_103_453::{
    AuthHandshake, AuthLogin, AuthResp1, AuthSessionData, AuthSessionDataInner, NetNm, NmUsername,
    SdLoginFollowup, SdSetUsername, WorldHandshake, WorldLogin, WorldLoginFinished,
    WorldPostLoginAck, WorldReady,
};
use trove_codec::{
    GlyphTicket, Message, Pseudonyms, RawField, RawMessage, RawValue, Redactor, decode,
    split_messages, wire,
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
/// cannot parse (wire 31) still holds the ticket, so none of it may reach the output.
#[test]
fn payload_redaction_drops_unparseable_messages() {
    let set = p1();
    let mut broken = login().encode().expect("encodes");
    broken.pop(); // the end marker
    broken.extend([0x1f, 0x00, 0x0f]); // field 0, wire 31 (payload unknown), then the end marker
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
