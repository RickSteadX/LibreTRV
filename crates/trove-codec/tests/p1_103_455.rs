//! Schema set p1-103-455 on synthetic messages: its examples round-trip raw and typed, the renamed and added
//! types decode by their new names, inner types travel through both envelopes, and the values it marks
//! never show in decode output, Debug or redacted bytes. All values here are fake.

mod common;

use common::{catalog, contains};
use trove_codec::generated::p1_103_455::{
    AnyMessage, AuthLogout, AuthPing, AuthSessionData, AuthSessionDataInner, ChannelJoin,
    ChatMessage, MapdataPing, NetNm, NetNmInner, NmAccountId, NmAck, NmChannelLeft, NmLoginQueue,
    NmLootAnnouncement, NmRecvLogin, NmSocialList, NmUsername, NmWordList, NmWorldInfo,
    SdAtlasJoin, SdLoginFollowup, SdSendChat, SdSetLanguage, SdSetPresence, SocialEntry,
    WorldChannelJoin2, WorldLeaderboardEntries, WorldPermissionState, WorldPlayerFullData,
    WorldPostLoginAckAck, WorldPreChallenge, WorldSpawnEntity, decode_any, type_name,
};
use trove_codec::schema::SchemaSet;
use trove_codec::{Blob, DecodedValue, F64Bits, Message, Pseudonyms, RawMessage, Redactor, decode};

const SENDER: &str = "zqsender";
const TEXT: &str = "zq chat text";
const FRIEND: &str = "zqfriend";
const LOOTER: &str = "zqlooter";
const OWN_NAME: &str = "zqowner";
const ACCOUNT: u64 = 987_650_000_123;

fn set() -> &'static SchemaSet {
    catalog()
        .schema_set("p1-103-455")
        .expect("schema set p1-103-455")
}

/// Every example kept in p1-103-455 parses, re-encodes byte for byte, decodes with the anomalies its
/// `clean` flag announces, and decodes typed to the same name; a typed re-encode gives the same bytes.
#[test]
fn schema_examples_round_trip() {
    let set = set();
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
            assert_eq!(
                typed.to_raw().encode().expect("encodes"),
                example.bytes,
                "{}: {}",
                msg.name,
                example.note
            );
            checked += 1;
        }
    }
    assert!(checked >= 40, "only {checked} examples");
}

/// Every top-level type this set renamed or added has an example.
#[test]
fn renamed_and_added_types_have_examples() {
    let old = catalog().schema_set("p1-103-453").expect("p1-103-453");
    let set = set();
    for t in set.types() {
        let unchanged = old.type_by_id(t.id).is_some_and(|o| o.name == t.name);
        if unchanged {
            continue;
        }
        let msg = set.message(&t.name).expect("message");
        assert!(!msg.examples.is_empty(), "{} has no example", t.name);
    }
}

#[test]
fn pings_and_logout_decode_by_their_new_names() {
    let ping = AuthPing {
        clock: F64Bits::from_f64(110_000.25),
        ..AuthPing::default()
    };
    let bytes = ping.to_raw().encode().expect("encodes");
    assert_eq!(bytes.len(), 18, "the official AS ping is 18 bytes");
    let raw = RawMessage::parse(bytes).expect("parses");
    match decode_any(&raw).expect("decodes") {
        AnyMessage::AuthPing(back) => assert_eq!(back.clock.to_f64(), 110_000.25),
        other => panic!("decoded as {:?}", other.name()),
    }
    assert_eq!(type_name(0x0E0C_B65E), Some("AUTH_PING"));

    let empty = MapdataPing::default().to_raw().encode().expect("encodes");
    assert_eq!(empty.len(), 9, "the first map-data ping is empty");
    let raw = RawMessage::parse(empty).expect("parses");
    assert!(decode(set(), &raw).anomalies.is_empty());
    assert_eq!(type_name(0x0D5E_6671), Some("MAPDATA_PING"));

    let logout = AuthLogout {
        reason: Some(2),
        ..AuthLogout::default()
    };
    let raw = RawMessage::parse(logout.to_raw().encode().expect("encodes")).expect("parses");
    assert_eq!(AuthLogout::from_raw(&raw).expect("typed"), logout);
    assert_eq!(type_name(0x0DFA_778D), Some("AUTH_LOGOUT"));
    for gone in [0x0C66_FA4F, 0x01AE_6A33] {
        assert_eq!(type_name(gone), None);
    }
}

fn chat_line() -> ChatMessage {
    ChatMessage {
        line_kind: Some(-256),
        sender_name: Some(SENDER.into()),
        text: TEXT.into(),
        channel: "$Channel_Say#-123".into(),
        unknown_10: Some(true),
        ..ChatMessage::default()
    }
}

fn social_list() -> NmSocialList {
    let entry = |name: &str, id: u64| SocialEntry {
        name: name.into(),
        id: Some(id),
        unknown_7: Some(true),
        unknown_8: Some(6),
        ..SocialEntry::default()
    };
    NmSocialList {
        entries: vec![entry(FRIEND, 77), entry("zqfriendtwo", 78)],
        ..NmSocialList::default()
    }
}

fn nm_inners() -> Vec<NetNmInner> {
    vec![
        NmLoginQueue {
            unknown_0: Some(true),
            unknown_2: Some(-1),
            ..NmLoginQueue::default()
        }
        .into(),
        NmRecvLogin {
            cluster_name: "cluster-a".into(),
            ..NmRecvLogin::default()
        }
        .into(),
        NmUsername {
            name: OWN_NAME.into(),
            unknown_1: Some(5),
            ..NmUsername::default()
        }
        .into(),
        NmAck::default().into(),
        NmAccountId {
            account_id: Some(ACCOUNT),
            ..NmAccountId::default()
        }
        .into(),
        ChannelJoin {
            channel_name: "$Channel_World#-123".into(),
            channel_class: Some("$Channel_World".into()),
            ..ChannelJoin::default()
        }
        .into(),
        NmWorldInfo {
            address: "game.example.invalid:37000".into(),
            world_id: Some(-123),
            unknown_3: "*".into(),
            world_kind: Some(10),
            unknown_6: Some(-1),
            unknown_7: Some(32),
            ..NmWorldInfo::default()
        }
        .into(),
        chat_line().into(),
        NmWordList {
            word_list: vec![1, 2, 3].into(),
            language: "en".into(),
            ..NmWordList::default()
        }
        .into(),
        social_list().into(),
        NmChannelLeft {
            channel_name: "$Channel_Say#-123".into(),
            ..NmChannelLeft::default()
        }
        .into(),
        NmLootAnnouncement {
            unknown_0: Some(4),
            player_name: LOOTER.into(),
            item_path: "item/example".into(),
            unknown_3: Some(-16_777_216),
            unknown_4: Some(-1),
            unknown_5: Some(true),
            channel_name: "Global_Example#en".into(),
            source_path: "loot/example".into(),
            ..NmLootAnnouncement::default()
        }
        .into(),
    ]
}

fn session_inners() -> Vec<AuthSessionDataInner> {
    vec![
        SdLoginFollowup {
            account_id: Some(ACCOUNT),
            followup_token: Some(77),
            client_constant: Some(99),
            unknown_4: Some(true),
            ..SdLoginFollowup::default()
        }
        .into(),
        SdSetPresence {
            unknown_0: Some(true),
            ..SdSetPresence::default()
        }
        .into(),
        SdSetLanguage {
            language: "en".into(),
            ..SdSetLanguage::default()
        }
        .into(),
        ChannelJoin {
            channel_name: "Global_Example#en".into(),
            ..ChannelJoin::default()
        }
        .into(),
        SdSendChat {
            chat: ChatMessage {
                text: TEXT.into(),
                channel: "Global_Example#en".into(),
                unknown_10: Some(true),
                ..ChatMessage::default()
            },
            ..SdSendChat::default()
        }
        .into(),
        SdAtlasJoin {
            unknown_0: Some(-3),
            account_id: Some(ACCOUNT),
            unknown_8: Some(-1),
            unknown_9: vec![1, 2, 3, 4].into(),
            unknown_10: Some(true),
            ..SdAtlasJoin::default()
        }
        .into(),
        // P1's naming code sends the username id client to server.
        NmUsername {
            name: OWN_NAME.into(),
            ..NmUsername::default()
        }
        .into(),
    ]
}

/// The inner types S1 showed, wrapped, encoded, parsed and unwrapped again; the schema-driven decode of
/// each envelope names the inner type and reports nothing.
#[test]
fn inner_types_round_trip_through_their_envelopes() {
    let set = set();
    for inner in nm_inners() {
        let id = inner.type_id();
        let envelope = NetNm {
            unknown_0: Some(7),
            ..NetNm::wrap(inner.clone())
        };
        let raw = RawMessage::parse(envelope.to_raw().encode().expect("encodes")).expect("parses");
        let back = NetNm::from_raw(&raw).expect("typed envelope");
        assert_eq!(back, envelope, "0x{id:08X}");
        assert_eq!(back.inner().expect("inner decodes"), inner, "0x{id:08X}");
        let decoded = decode(set, &raw);
        assert!(
            decoded.anomalies.is_empty(),
            "0x{id:08X}: {:?}",
            decoded.anomalies
        );
        assert_eq!(
            decoded.inner().and_then(|m| m.name.as_deref()),
            set.embedded_message(id).map(|m| m.name.as_str())
        );
    }
    for inner in session_inners() {
        let id = inner.type_id();
        let envelope = AuthSessionData::wrap(inner.clone());
        let raw = RawMessage::parse(envelope.to_raw().encode().expect("encodes")).expect("parses");
        let back = AuthSessionData::from_raw(&raw).expect("typed envelope");
        assert_eq!(back.inner().expect("inner decodes"), inner, "0x{id:08X}");
        let decoded = decode(set, &raw);
        assert!(
            decoded.anomalies.is_empty(),
            "0x{id:08X}: {:?}",
            decoded.anomalies
        );
    }
}

/// CHAT_MESSAGE is one entry for its id: the same bytes decode at top level, inside NET_NM and as the
/// wire-23 struct of SD_SEND_CHAT.
#[test]
fn chat_message_travels_in_every_scope() {
    let line = chat_line();
    let top = RawMessage::parse(line.to_raw().encode().expect("encodes")).expect("parses");
    assert!(matches!(decode_any(&top), Ok(AnyMessage::ChatMessage(m)) if m == line));
    let wrapped = NetNm::wrap(line.clone());
    assert!(matches!(wrapped.inner(), Ok(NetNmInner::ChatMessage(m)) if m == line));
    let send = AuthSessionData::wrap(SdSendChat {
        chat: line.clone(),
        ..SdSendChat::default()
    });
    match send.inner().expect("inner decodes") {
        AuthSessionDataInner::SdSendChat(inner) => assert_eq!(inner.chat, line),
        other => panic!("wrong inner type {:08X}", other.type_id()),
    }
}

fn marked_messages() -> Vec<RawMessage> {
    let mut out: Vec<RawMessage> = nm_inners()
        .into_iter()
        .map(|inner| NetNm::wrap(inner).to_raw())
        .collect();
    out.extend(
        session_inners()
            .into_iter()
            .map(|inner| AuthSessionData::wrap(inner).to_raw()),
    );
    out.push(chat_line().to_raw());
    out.push(
        WorldPermissionState {
            account_id: Some(ACCOUNT),
            unknown_1: Some(3),
            ..WorldPermissionState::default()
        }
        .to_raw(),
    );
    out.push(
        WorldLeaderboardEntries {
            records: format!("\x01\x00\x00\x00{FRIEND}").into_bytes().into(),
            ..WorldLeaderboardEntries::default()
        }
        .to_raw(),
    );
    out
}

fn assert_hidden(what: &str, text: &[u8]) {
    for value in [SENDER, TEXT, FRIEND, LOOTER, OWN_NAME, &ACCOUNT.to_string()] {
        assert!(
            !contains(text, value.as_bytes()),
            "{what} shows {value:?}:\n{}",
            String::from_utf8_lossy(text)
        );
    }
}

/// Chat text, the names of other players and the account id never show in decode output or Debug.
#[test]
fn marked_values_never_show() {
    let set = set();
    for raw in marked_messages() {
        let decoded = decode(set, &raw);
        assert!(decoded.anomalies.is_empty(), "{:?}", decoded.anomalies);
        assert_hidden("text output", decoded.to_string().as_bytes());
        assert_hidden("JSON output", decoded.to_json().to_string().as_bytes());
        assert_hidden("Debug of the decode", format!("{decoded:?}").as_bytes());
        let typed = decode_any(&raw).expect("decodes");
        assert_hidden(
            "Debug of the typed message",
            format!("{typed:?}").as_bytes(),
        );
    }
    for inner in nm_inners() {
        assert_hidden("Debug of an NM inner type", format!("{inner:?}").as_bytes());
    }
    for inner in session_inners() {
        assert_hidden("Debug of an SD inner type", format!("{inner:?}").as_bytes());
    }
    let shown = decode(set, &chat_line().to_raw()).to_string();
    assert!(
        shown.contains("1 sender_name: <personal 8 bytes>"),
        "{shown}"
    );
    assert!(shown.contains("7 text: <personal 12 bytes>"), "{shown}");
    // In the struct of SD_SEND_CHAT, CHAT_MESSAGE's own marks mask the text; the channel, which every
    // player shares, shows.
    let send = AuthSessionData::wrap(SdSendChat {
        chat: ChatMessage {
            text: TEXT.into(),
            channel: "Global_Zqchannel#en".into(),
            ..ChatMessage::default()
        },
        ..SdSendChat::default()
    })
    .to_raw();
    let shown = decode(set, &send).to_string();
    assert!(shown.contains("7 text: <personal 12 bytes>"), "{shown}");
    assert!(shown.contains("Global_Zqchannel#en"), "{shown}");
    // An unmarked channel join still shows its channel.
    let join = NetNm::wrap(ChannelJoin {
        channel_name: "$Channel_World#-123".into(),
        ..ChannelJoin::default()
    })
    .to_raw();
    assert!(
        decode(set, &join)
            .to_string()
            .contains("$Channel_World#-123")
    );
}

/// A capture redacted with p1-103-455 keeps none of those values: learn over every message, then apply.
#[test]
fn redaction_replaces_marked_values() {
    let set = set();
    let messages = marked_messages();
    let mut pseudonyms = Pseudonyms::new();
    for raw in &messages {
        Redactor::learn(set, raw, &mut pseudonyms);
    }
    for raw in &messages {
        let redacted = Redactor::apply(set, raw, &mut pseudonyms);
        let bytes = redacted.encode().expect("encodes");
        assert_hidden("redacted bytes", &bytes);
        let reparsed = RawMessage::parse(bytes).expect("parses");
        assert!(decode(set, &reparsed).anomalies.is_empty());
    }
}

/// The struct and list wires keep their bytes through a typed round trip, and the codec's view of the
/// social list matches the schema's.
#[test]
fn social_list_wire_form() {
    let list = social_list();
    let raw = NetNm::wrap(list.clone()).to_raw();
    let body = raw.field(1).and_then(|f| f.value.as_bytes()).expect("body");
    // Field 0 as wire 31 (tag 0x1f), two items, each a wire-23 struct (tag 0x17) of type 0x0C4FBF93.
    assert_eq!(&body[..3], &[0x1f, 0x02, 0x17]);
    assert_eq!(&body[3..7], &[0x93, 0xff, 0xbe, 0x62]);
    match NetNm::from_raw(&raw)
        .expect("typed")
        .inner()
        .expect("inner")
    {
        NetNmInner::NmSocialList(back) => {
            assert_eq!(back, list);
            assert_eq!(back.entries[1].id, Some(78));
            assert_eq!(back.entries[0].name.expose(), FRIEND);
        }
        other => panic!("wrong inner type {:08X}", other.type_id()),
    }
}

/// The generated defaults of the messages whose field S1 showed constant encode to the bytes S1 carried
/// (docs/research/s2b-s7a-login-anatomy.md section 5).
#[test]
fn observed_constants_are_the_defaults() {
    let hex = |text: &str| -> Vec<u8> {
        text.split_whitespace()
            .map(|pair| u8::from_str_radix(pair, 16).expect("hex"))
            .collect()
    };
    let cases: [(Vec<u8>, &str); 3] = [
        (
            WorldChannelJoin2::default()
                .to_raw()
                .encode()
                .expect("encodes"),
            "08 00 00 00 ac 02 7f 0e 03 c0 01 0f",
        ),
        (
            WorldPostLoginAckAck::default()
                .to_raw()
                .encode()
                .expect("encodes"),
            "06 00 00 00 c3 c0 4a 05 01 0f",
        ),
        (
            WorldPreChallenge::default()
                .to_raw()
                .encode()
                .expect("encodes"),
            "1b 00 00 00 93 72 6a 09 06 14 3e 50 00 04 00 14 02 24 0a 34 12 44 14 08 be 01 00 00 08 1e 0f",
        ),
    ];
    for (encoded, observed) in cases {
        assert_eq!(encoded, hex(observed), "{observed}");
        let raw = RawMessage::parse(encoded).expect("parses");
        assert!(decode(set(), &raw).anomalies.is_empty());
    }
}

/// An entity as S1 lays them out (docs/research/s1-gameplay-messages.md section 12.2), with `name` as
/// field 2 of the second section of component 0, then one more component.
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

/// Zlib as S1's WORLD_PLAYER_FULL_DATA carries it: level 1, sync-flushed, never finished.
fn zlib_open(data: &[u8]) -> Vec<u8> {
    use flate2::{Compress, Compression, FlushCompress};
    let mut z = Compress::new(Compression::fast(), true);
    let mut out = Vec::with_capacity(data.len() + 64);
    z.compress_vec(data, &mut out, FlushCompress::Sync)
        .expect("compresses");
    out
}

fn inflate(data: &[u8]) -> Vec<u8> {
    use std::io::Read;
    let mut out = Vec::new();
    let mut decoder = flate2::read::ZlibDecoder::new(data);
    // A stream that was never finished ends without its trailer.
    let _ = decoder.read_to_end(&mut out);
    out
}

/// Another player's name inside the zlib entity of WORLD_PLAYER_FULL_DATA is personal: decoding seals the
/// blob, redaction learns the name, overwrites it inside the stream with the same length, and scrubs its
/// copy in a spawn blob that came first.
#[test]
fn other_players_names_inside_their_entities() {
    const NAME: &str = "Zqotherplayer";
    let set = set();
    let player = WorldPlayerFullData {
        entity_id: Some(4242),
        state: Blob::new("ZlibReflectionBody", zlib_open(&entity(NAME))),
        ..WorldPlayerFullData::default()
    }
    .to_raw();
    let mut blob = vec![0x4e, 0x02, 0x10];
    blob.push(u8::try_from(NAME.len()).expect("short"));
    blob.extend_from_slice(NAME.as_bytes());
    let spawn = WorldSpawnEntity {
        entity_id: Some(77),
        entity: blob.into(),
        ..WorldSpawnEntity::default()
    }
    .to_raw();

    let decoded = decode(set, &player);
    assert!(decoded.anomalies.is_empty(), "{:?}", decoded.anomalies);
    let shown = format!("{decoded} {} {decoded:?}", decoded.to_json());
    assert!(!shown.contains(NAME), "{shown}");
    assert!(shown.contains("1 state: <personal "), "{shown}");
    match decoded.field("state") {
        Some(DecodedValue::Sensitive(s)) => {
            assert_eq!(s.parts().len(), 1);
            assert_eq!(s.parts()[0].expose_text(), Some(NAME));
        }
        other => panic!("{other:?}"),
    }

    let messages = [spawn, player];
    let mut pseudonyms = Pseudonyms::new();
    for raw in &messages {
        Redactor::learn(set, raw, &mut pseudonyms);
    }
    let mut out = Vec::new();
    for raw in &messages {
        let (clean, report) = Redactor::apply_with_report(set, raw, &mut pseudonyms);
        assert_eq!(report.dropped_bytes, 0, "{:?}", report.notes);
        out.push(clean);
    }
    let spawn_bytes = out[0].encode().expect("encodes");
    assert!(!contains(&spawn_bytes, NAME.as_bytes()));
    let state = out[1]
        .field(1)
        .and_then(|f| f.value.as_bytes())
        .expect("state kept");
    let inflated = inflate(state);
    assert_eq!(inflated.len(), entity(NAME).len());
    assert!(!contains(&inflated, NAME.as_bytes()));
    assert!(contains(&inflated, "x".repeat(NAME.len()).as_bytes()));
    let reparsed = RawMessage::parse(out[1].encode().expect("encodes")).expect("parses");
    assert!(decode(set, &reparsed).anomalies.is_empty());

    // A blob whose name cannot be found is sealed whole by decoding, and dropped by redaction.
    let broken = WorldPlayerFullData {
        entity_id: Some(4243),
        state: Blob::new("ZlibReflectionBody", b"not zlib at all".to_vec()),
        ..WorldPlayerFullData::default()
    }
    .to_raw();
    let decoded = decode(set, &broken);
    assert!(
        decoded
            .anomalies
            .iter()
            .any(|a| a.contains("ZlibReflectionBody sealed whole")),
        "{:?}",
        decoded.anomalies
    );
    let (clean, report) = Redactor::apply_with_report(set, &broken, &mut pseudonyms);
    assert!(clean.field(1).is_none());
    assert_eq!(report.dropped_bytes, 2 + "not zlib at all".len());
}
