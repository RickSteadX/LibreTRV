//! Byte-exact round trips of the research notes' examples, raw and typed.

mod common;

use common::{hex, p1};
use time::OffsetDateTime;
use trove_codec::generated::p1_103_453::{
    AnyMessage, AuthHandshake, AuthLogin, AuthSessionData, AuthSessionDataInner, SdLoginFollowup,
    SdSetUsername, WorldChannelJoin, WorldChannelJoin2, WorldHandshakeDone, WorldNetEvent,
    WorldPostLoginAck, WorldReady, decode_any,
};
use trove_codec::{
    Blob, FieldSet, Message, RawField, RawMessage, RawValue, TypedError, decode, mint_local_ticket,
    split_messages,
};

fn expiry() -> OffsetDateTime {
    time::macros::datetime!(2099-01-02 03:04:05 UTC)
}

/// Every example kept in the schema set parses, re-encodes byte for byte, and decodes with the anomalies
/// its `clean` flag announces.
#[test]
fn schema_examples_round_trip() {
    let set = p1();
    let mut checked = 0;
    for msg in set.messages() {
        for example in &msg.examples {
            let raw = RawMessage::parse(example.bytes.clone())
                .unwrap_or_else(|e| panic!("{}: {e}", msg.name));
            assert_eq!(Some(raw.type_id), msg.type_id(), "{}", msg.name);
            assert_eq!(
                raw.encode().expect("encodes"),
                example.bytes,
                "{}: {}",
                msg.name,
                example.note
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
            let typed = decode_any(&raw).unwrap_or_else(|e| panic!("{}: {e}", msg.name));
            assert_eq!(typed.name(), Some(msg.name.as_str()));
            checked += 1;
        }
    }
    assert!(checked >= 8, "only {checked} examples");
}

#[test]
fn world_ready_and_handshake_done() {
    let ready = hex("05 00 00 00 15 61 fd 01 0f");
    assert_eq!(
        WorldReady::default().to_raw().encode().expect("encodes"),
        ready
    );
    let raw = RawMessage::parse(ready).expect("parses");
    assert!(WorldReady::from_raw(&raw).is_ok());
    assert!(matches!(
        WorldHandshakeDone::from_raw(&raw),
        Err(TypedError::WrongType {
            expected: 0x0825_831A,
            got: 0x01FD_6115
        })
    ));
    let done = hex("05 00 00 00 1a 83 25 08 0f");
    assert_eq!(
        WorldHandshakeDone::default()
            .to_raw()
            .encode()
            .expect("encodes"),
        done
    );
}

/// AUTH_HANDSHAKE as the note computes it for 103-455, with P1's fixed tail `0e 01 31 11 0f`.
#[test]
fn auth_handshake_matches_the_doc() {
    let doc = hex(
        "19 00 00 00 e0 c1 09 06 06 0e 53 54 41 42 4c 45 2d 31 30 33 2d 34 35 35 0e 01 31 11 0f",
    );
    let built = AuthHandshake {
        version: "STABLE-103-455".to_owned(),
        ..AuthHandshake::default()
    };
    let bytes = built.to_raw().encode().expect("encodes");
    assert_eq!(bytes, doc);
    assert!(bytes.ends_with(&[0x0e, 0x01, 0x31, 0x11, 0x0f]));
    let parsed = AuthHandshake::from_raw(&RawMessage::parse(doc).expect("parses")).expect("typed");
    assert_eq!(parsed, built);
}

/// AUTH_LOGIN with a minted placeholder ticket; the account id always travels as wire 3 (tag 0x13).
#[test]
fn auth_login_with_placeholder_ticket() {
    let ticket = mint_local_ticket(12_345_678, "tester@example.invalid", expiry());
    let login = AuthLogin {
        ticket_xml: ticket.xml().clone(),
        signature: ticket.signature().clone(),
        account_id: 12_345_678,
        ..AuthLogin::default()
    };
    let bytes = login.to_raw().encode().expect("encodes");
    let raw = RawMessage::parse(bytes.clone()).expect("parses");
    assert_eq!(raw.encode().expect("re-encodes"), bytes);
    assert_eq!(
        raw.fields
            .iter()
            .map(|f| (f.num, f.wire))
            .collect::<Vec<_>>(),
        [(0, 6), (1, 6), (2, 3), (4, 1)]
    );
    // tag 0x13 followed by the account id varint ce c2 f1 05, then tag 0x21 and the end marker.
    assert!(bytes.ends_with(&[0x13, 0xce, 0xc2, 0xf1, 0x05, 0x21, 0x0f]));
    let typed = AuthLogin::from_raw(&raw).expect("typed");
    assert_eq!(typed, login);

    // Forced wire even for the values the value rule would write as wires 0 and 1.
    let tiny = AuthLogin {
        account_id: 1,
        ..login
    };
    let raw = tiny.to_raw();
    assert_eq!(
        raw.field(2).map(|f| (f.wire, f.value.clone())),
        Some((3, RawValue::Varint(1)))
    );
    // Decoders still accept the value-rule wires.
    let mut relaxed = raw.clone();
    relaxed.fields[2] = RawField::new(2, RawValue::One);
    assert_eq!(AuthLogin::from_raw(&relaxed).map(|l| l.account_id), Ok(1));

    let debug = format!("{typed:?}");
    assert!(!debug.contains("tester@example.invalid"), "{debug}");
    assert!(!debug.contains("12345678"), "{debug}");
    assert!(debug.contains("<account_id>"), "{debug}");
}

#[test]
fn login_followup_example() {
    let doc = hex(
        "1d 00 00 00 cc 6b fd 01 0e 11 03 ce c2 f1 05 aa aa aa aa aa aa aa aa aa aa 21 0f 13 cc fe af 59 0f",
    );
    let raw = RawMessage::parse(doc.clone()).expect("parses");
    assert_eq!(raw.encode().expect("encodes"), doc);
    let envelope = AuthSessionData::from_raw(&raw).expect("typed envelope");
    assert_eq!(envelope.inner_type, Some(0x0B2B_FF4C));
    // The fake echo bytes (ten 0xaa) are not a field sequence.
    assert!(matches!(envelope.inner(), Err(TypedError::Nested { .. })));

    // A well-formed followup round-trips through the envelope.
    let followup = SdLoginFollowup {
        account_id: 12_345_678,
        unknown_fields: vec![RawField::uint(1, 7), RawField::bytes(2, vec![1, 2, 3])],
        ..SdLoginFollowup::default()
    };
    let envelope = AuthSessionData::wrap(followup.clone());
    assert_eq!(envelope.inner_type, Some(0x0B2B_FF4C));
    assert_eq!(envelope.unknown_0, None);
    match envelope.inner().expect("inner decodes") {
        AuthSessionDataInner::SdLoginFollowup(inner) => {
            // Canonical order puts the unknown fields after the named ones.
            assert_eq!(inner.account_id, followup.account_id);
            assert_eq!(inner.unknown_fields, followup.unknown_fields);
        }
        other => panic!("wrong inner type {:08X}", other.type_id()),
    }
    let raw = envelope.to_raw();
    assert_eq!(AuthSessionData::from_raw(&raw).expect("decodes"), envelope);

    let named = AuthSessionData::wrap(SdSetUsername {
        name: "pd10000001".into(),
        ..SdSetUsername::default()
    });
    assert!(matches!(
        named.inner(),
        Ok(AuthSessionDataInner::SdSetUsername(_))
    ));
}

#[test]
fn post_login_ack_example() {
    let doc = hex("0e 00 00 00 bf 5c dc 05 03 ce c2 f1 05 0a 09 13 4d 0f");
    let raw = RawMessage::parse(doc.clone()).expect("parses");
    let ack = WorldPostLoginAck::from_raw(&raw).expect("typed");
    assert_eq!(
        (ack.account_id, ack.session_nonce, ack.login_finished_token),
        (12_345_678, -5, 77)
    );
    assert_eq!(ack.to_raw().encode().expect("encodes"), doc);
}

#[test]
fn channel_join_examples() {
    let join = WorldChannelJoin {
        channel_id: 123,
        ..WorldChannelJoin::default()
    };
    assert_eq!(
        join.to_raw().encode().expect("encodes"),
        hex("07 00 00 00 77 ae 99 0f 03 7b 0f")
    );
    let zero = WorldChannelJoin::default();
    assert_eq!(
        zero.to_raw().encode().expect("encodes"),
        hex("06 00 00 00 77 ae 99 0f 00 0f")
    );
    assert_eq!(
        WorldChannelJoin2::default()
            .to_raw()
            .encode()
            .expect("encodes"),
        hex("08 00 00 00 ac 02 7f 0e 03 d2 01 0f")
    );
}

#[test]
fn net_event_set_class() {
    let event = WorldNetEvent {
        entity_id: 4242,
        params: Blob::new("NetEventParams", hex("00 16 02 00")),
        event_name: "SetClass".to_owned(),
        event_constant: Some(10),
        ..WorldNetEvent::default()
    };
    let bytes = event.to_raw().encode().expect("encodes");
    let raw = RawMessage::parse(bytes).expect("parses");
    match decode_any(&raw).expect("decodes") {
        AnyMessage::WorldNetEvent(back) => {
            assert_eq!(back, event);
            assert_eq!(back.params.bytes, hex("00 16 02 00"));
        }
        other => panic!("decoded as {:?}", other.name()),
    }
    // Field 1 is the params blob: tag 0e, length 4.
    assert_eq!(raw.field(1).map(|f| f.encoded_len()), Some(6));
}

#[test]
fn several_messages_in_one_payload() {
    let mut payload = Vec::new();
    WorldReady::default()
        .to_raw()
        .encode_into(&mut payload)
        .expect("encodes");
    WorldChannelJoin2::default()
        .to_raw()
        .encode_into(&mut payload)
        .expect("encodes");
    AuthHandshake::default()
        .to_raw()
        .encode_into(&mut payload)
        .expect("encodes");
    let items: Vec<_> = split_messages(payload.clone()).collect();
    assert_eq!(items.len(), 3);
    let ids: Vec<u32> = items
        .iter()
        .map(|i| i.message.as_ref().map(|m| m.type_id).expect("parses"))
        .collect();
    assert_eq!(ids, [0x01FD_6115, 0x0E7F_02AC, 0x0609_C1E0]);
    let mut again = Vec::new();
    for item in &items {
        again.extend_from_slice(&item.bytes);
    }
    assert_eq!(again, payload);
}

#[test]
fn unknown_fields_are_kept() {
    let mut raw = WorldReady::default().to_raw();
    raw.fields.push(RawField::uint(9, 300));
    raw.fields.push(RawField::text(10, "x"));
    let typed = WorldReady::from_raw(&raw).expect("typed");
    assert_eq!(typed.unknown_fields.len(), 2);
    assert_eq!(typed.to_raw(), raw);
    let fields = typed.to_fields();
    assert_eq!(fields, raw.fields);
}
