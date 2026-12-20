//! Schema set p1-103-455 on synthetic messages: the values it marks never show in decode output or
//! Debug. All values here are fake.

mod common;

use common::{catalog, contains};
use libretrv_codec::generated::p1_103_455::{
    AuthSessionData, AuthSessionDataInner, ChannelJoin, ChatMessage, NetNm, NetNmInner,
    NmAccountId, NmAck, NmChannelLeft, NmLoginQueue, NmLootAnnouncement, NmRecvLogin, NmSocialList,
    NmUsername, NmWordList, NmWorldInfo, SdAtlasJoin, SdLoginFollowup, SdSendChat, SdSetLanguage,
    SdSetPresence, SocialEntry, WorldLeaderboardEntries, WorldPermissionState, decode_any,
};
use libretrv_codec::schema::SchemaSet;
use libretrv_codec::{Message, RawMessage, decode};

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
