//! The AS connection: the handshake and the login's answers, the `NET_NM` notices of the login
//! with the world assignment, chat channels and system lines, the keepalive and the clock ping,
//! and the logout notice.

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{F64Bits, Message, RawField, RawMessage, RawValue, ResultValue, Secret};
use libretrv_store::WorldKind;

/// `AUTH_HANDSHAKE_ACK` accepting the client's version: `{0: 1}`, field 0 as wire 1.
///
/// OBSERVED byte for byte (s2b-s7a section 2.1); P1 accepts any field 0 (section 3.1).
#[must_use]
pub fn auth_handshake_accepted() -> RawMessage {
    wire::AuthHandshakeAck {
        accept_marker: Some(true),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// `AUTH_HANDSHAKE_ACK` refusing the client's version: no field 0, after which trvd closes
/// the connection.
///
/// P1 reads a missing field 0 as `VersionRejected` (section 3.1). PROVISIONAL: S1 shows no
/// refusal, and `AUTH_VERSION_ERROR` turned out to be the client's logout notice.
#[must_use]
pub fn auth_handshake_rejected() -> RawMessage {
    wire::AuthHandshakeAck::default().to_raw()
}

/// `AUTH_RESP1` carrying the token the client echoes as `WORLD_LOGIN` field 1, in every world
/// login of the session.
///
/// OBSERVED form `{0: token}` (s2b-s7a section 2.3). P1 keeps field 0 as an i64 (section 3.1), so
/// trvd issues tokens in `1..2^63` (INFERRED); the official one is a 6- to 10-byte varint.
#[must_use]
pub fn auth_resp1(token: i64) -> RawMessage {
    wire::AuthResp1 {
        resp1_token: token,
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// Smallest value whose varint encoding takes 9 bytes; [`auth_resp2`] field 1 is drawn from
/// `RESP2_TOKEN_MIN..2^63`.
pub const RESP2_TOKEN_MIN: u64 = 1 << 56;

/// `AUTH_RESP2 {1: followup, 2: constant}`.
///
/// OBSERVED: two integer fields, field 1 new per login and echoed by the client in its
/// `SD_LOGIN_FOLLOWUP` field 1, field 2 equal in both logins on two AS hosts and echoed nowhere
/// (s2b-s7a section 2.3). INFERRED: field 2 is a value per server, so trvd draws it once per
/// process. Field 1 is a varint of exactly 9 bytes, the 10 bytes P1 copies (section 3.1).
#[must_use]
pub fn auth_resp2(followup: u64, constant: u64) -> RawMessage {
    RawMessage {
        type_id: wire::AuthResp2::TYPE_ID,
        fields: vec![
            RawField::new(1, RawValue::Varint(followup)),
            RawField::uint(2, constant),
        ],
    }
}

/// `NM_RECV_LOGIN` field 2, the same string in both S1 logins (OBSERVED, s2b-s7a section 2.5).
/// INFERRED: a cluster or realm name; trvd sends the official one, since the client may show or
/// key on it.
const CLUSTER_NAME: &str = "trove-pc-live-us";

/// `NM_REQUEST_NAME` field 0, 3 in both S1 logins (OBSERVED): the login status the client
/// shows as "$LoadingStatus_LS_LoginQueue" (FACT the handler `FUN_1400fbbb0`).
const REQUEST_NAME_VALUE: u32 = 3;

/// `NM_REQUEST_NAME` field 0 that the client shows as "$LoginGenericError" in a dialog (FACT the
/// handler `FUN_1400fbbb0`).
const LOGIN_GENERIC_ERROR: u32 = 2;

/// `NM_REQUEST_NAME` field 0 that the client shows as "$LoadingStatus_LS_PendingQueue" under its
/// loading screen (FACT the handler `FUN_1400fbbb0`): a sign-up waiting for an admin's approval.
const PENDING_QUEUE: u32 = 4;

/// `NM_WORLD_INFO` field 3, `"*"` in all three S1 assignments (OBSERVED); meaning UNKNOWN.
const WORLD_INFO_FIELD_3: &str = "*";

/// `NM_WORLD_INFO` field 6, -1 in the hub and the geode hub and absent in the adventure world
/// (OBSERVED); meaning UNKNOWN.
const WORLD_INFO_HUB_FIELD_6: i32 = -1;

/// `NM_WORLD_INFO` field 6 of the Sky Realm: 4, its zone level (OBSERVED, the Radiant Ruins
/// capture; INFERRED the zone level, with 0 left out as S1's Novice world's is).
const WORLD_INFO_SKY_FIELD_6: i32 = libretrv_world::worlds::SKY_LEVEL.get() as i32;

/// `NM_WORLD_INFO` field 7, 32 in all three S1 assignments (OBSERVED); perhaps a capacity.
const WORLD_INFO_FIELD_7: u32 = 32;

/// `NM_WORLD_INFO` field 7 of a coin game's world (OBSERVED 10, INFERRED its capacity:
/// data/minigames.yaml's `capacity`).
const WORLD_INFO_MINIGAME_FIELD_7: u32 = 10;

/// `NM_WORLD_INFO` field 7 of a club's world and a vault club's (OBSERVED 60 in all 4 club world
/// assignments of the 2026-12-05 capture, the hub's 32 beside them; INFERRED a capacity).
const WORLD_INFO_CLUB_FIELD_7: u32 = 60;

/// Prefix of a world's chat channel, followed by the world id: `$Channel_World#-81498` in S1
/// (OBSERVED, s2b-s7a section 3.2). It is also the channel's class key, without the `#`.
pub const WORLD_CHANNEL: &str = "$Channel_World";

/// The world's local ("say") chat channel, named like [`WORLD_CHANNEL`] (OBSERVED).
pub const SAY_CHANNEL: &str = "$Channel_Say";

/// Class key of the global chat channel the client asks to join (OBSERVED).
pub const GLOBAL_CHANNEL: &str = "$Channel_Global";

/// Prefix of the global channel names the client asks for, `Global_<name>#<language>`
/// (OBSERVED, s2b-s7a section 2.6).
pub const GLOBAL_CHANNEL_PREFIX: &str = "Global_";

/// The trade chat channel's whole name, and its class key: the client shows `$Channel_Trade` for a
/// joined channel named exactly "Trade" (FACT 475 exe, the pair at .data 0x1413bfe28 and its
/// compare at 0x14038d61b); no language part, unlike a global channel's.
pub const TRADE_CHANNEL: &str = "Trade";

/// The trade chat channel's class key ([`TRADE_CHANNEL`]).
pub const TRADE_CHANNEL_CLASS: &str = "$Channel_Trade";

/// Longest global channel name trvd confirms (ours: the observed names are tens of bytes).
pub const MAX_CHANNEL_NAME: usize = 128;

/// What `NM_WORLD_INFO` tells the client about the world it goes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldInfo {
    /// The address part of field 1: `world.public_world_address`, an IP literal or a host name.
    pub host: String,
    /// The world port.
    pub port: u16,
    /// The world id on the wire ([`wire_world_id`](super::wire_world_id)).
    pub world_id: i64,
    /// What the world is for.
    pub kind: WorldKind,
    /// An adventure2 world's level, field 6 where its file says so (OBSERVED the Drowned World's
    /// 6 and 12 and the Cursed Skylands' 8; data/adventure2 `info_f6`); `None` elsewhere.
    pub level: Option<i32>,
}

/// `NM_WORLD_INFO` field 4 for a world kind: 10 for the hub, 12 for an adventure world
/// (INFERRED from S1's pair and from `WORLD_TRANSFER`, s2b-s7a sections 3.1 and 6), and for the
/// Shadow Tower's worlds (ours: the client knows type 12 works) and the Sky Realm (OBSERVED, the
/// Radiant Ruins capture's 12), 11 Home for a club's world and
/// 15 Storage for a vault club's (FACT the exe's world types, `0x1413455C0`; OBSERVED, the
/// 2026-12-05 capture's club worlds), 14 for a coin game's world (OBSERVED, its `WORLD_TRANSFER` and `NM_WORLD_INFO`), 10 for
/// the geode hub (OBSERVED, its `WORLD_TRANSFER` f4), 16 for a geode cave (OBSERVED, the 2026-12-12
/// capture's cave transfers); `None`, and the field left out, for the
/// cornerstone kind, which no player enters, and for the tutorial world, kind 0, which the client
/// reads from the field's absence (OBSERVED: the `$Tutorial` assignment had no f4 and the transfer
/// out of it no f3; FACT 0 Tutorial in the exe's world types).
#[must_use]
pub fn world_kind_number(kind: WorldKind) -> Option<u32> {
    match kind {
        WorldKind::Hub | WorldKind::GeodeHub => Some(10),
        WorldKind::Adventure | WorldKind::Run | WorldKind::TowerLobby | WorldKind::SkyRealm => {
            Some(12)
        }
        WorldKind::Club => Some(11),
        WorldKind::Minigame => Some(14),
        WorldKind::VaultClub => Some(15),
        WorldKind::Cornerstone | WorldKind::Tutorial => None,
        WorldKind::Delve => u32::try_from(delve_data().world.world.wire).ok(),
        // A geode cave is Discovery, 16 (FACT the exe's world types; OBSERVED f4 16).
        WorldKind::GeodeCave => Some(16),
    }
}

/// The delve data (data/delves/), whose world.yaml gives a delve's kind and `NM_WORLD_INFO`.
fn delve_data() -> &'static libretrv_world::delves::DelveData {
    libretrv_world::delves::DelveData::builtin()
}

/// The world address as one `<host>:<port>` string: S1 shows `trove-pc-live-eu-game-5.trovegame.com:37041`
/// (OBSERVED). An IP literal is trvd's default (`world.public_world_address`), with a hosts-mapped
/// `trovegame.com` name as the fallback.
/// An IPv6 literal goes in brackets (INFERRED, the usual notation; S1 shows none).
#[must_use]
pub fn world_address(host: &str, port: u16) -> String {
    match host.parse::<std::net::Ipv6Addr>() {
        Ok(v6) => format!("[{v6}]:{port}"),
        Err(_) => format!("{host}:{port}"),
    }
}

/// `NM_WORLD_INFO {1: "<host>:<port>", 2: world id, 3: "*", 4: world kind, 6: -1 (the hubs), 4
/// (the Sky Realm) or an adventure2 world's level ([`WorldInfo::level`]), 7: 32}`, the world assignment: OBSERVED in all three S1 assignments (s2b-s7a
/// section 3.1), the Radiant Ruins capture's and the geode hub's (the 2026-11 sweep); f7 is 10 in
/// a coin game's world and 60 in a club's (OBSERVED, its f6 left out as for the two new clubs'
/// worlds, 3 of the 4 club assignments); a delve's `{4: 17, 5: 3, 7: 8}`, no f6 (OBSERVED 4 of 4,
/// data/delves/world.yaml); a cave's `{4: 16, 5: 3, 7: 32}`, no f6 (OBSERVED six of six,
/// data/geode/world.yaml).
#[must_use]
pub fn world_info(info: &WorldInfo) -> wire::NmWorldInfo {
    let (delve_f5, delve_f7) = super::delves::entry::world_info_fields(&delve_data().world);
    wire::NmWorldInfo {
        address: world_address(&info.host, info.port),
        world_id: Some(info.world_id),
        unknown_3: WORLD_INFO_FIELD_3.to_owned(),
        world_kind: world_kind_number(info.kind),
        unknown_5: match info.kind {
            WorldKind::Delve => Some(delve_f5),
            WorldKind::GeodeCave => Some(cave_info().f5),
            _ => None,
        },
        unknown_6: match info.kind {
            WorldKind::Hub | WorldKind::GeodeHub => Some(WORLD_INFO_HUB_FIELD_6),
            WorldKind::SkyRealm => Some(WORLD_INFO_SKY_FIELD_6),
            _ => info.level,
        },
        unknown_7: Some(match info.kind {
            WorldKind::Minigame => WORLD_INFO_MINIGAME_FIELD_7,
            WorldKind::Club | WorldKind::VaultClub => WORLD_INFO_CLUB_FIELD_7,
            WorldKind::Delve => delve_f7,
            WorldKind::GeodeCave => cave_info().f7,
            _ => WORLD_INFO_FIELD_7,
        }),
        ..wire::NmWorldInfo::default()
    }
}

/// A cave's `NM_WORLD_INFO` f5 and f7 (data/geode/world.yaml `wire.info`).
fn cave_info() -> libretrv_world::geode::visits::Info {
    libretrv_world::geode::visits::WorldData::builtin()
        .wire
        .info
}

/// A `NET_NM {0: connection, 1: inner body, 2: inner type}` envelope.
///
/// OBSERVED: every official `NET_NM` carries field 0, one value per AS connection (s2b-s7a
/// section 2.4). INFERRED: a session or connection number; trvd writes its session id.
#[must_use]
pub fn net_nm(connection: u64, inner: impl Into<wire::NetNmInner>) -> RawMessage {
    let mut envelope = wire::NetNm::wrap(inner);
    envelope.unknown_0 = (connection != 0).then_some(connection);
    envelope.to_raw()
}

/// A chat channel the server joins the client to: `CHANNEL_JOIN {0: "<class>#<world id>",
/// 1: "<class>"}` (OBSERVED, s2b-s7a section 3.2), with `2: true` for a player muted there
/// ([`muted_flag`]).
pub(super) fn channel_joined(
    connection: u64,
    class: &str,
    world_id: i64,
    muted: bool,
) -> RawMessage {
    net_nm(
        connection,
        wire::ChannelJoin {
            channel_name: world_channel_name(class, world_id),
            channel_class: Some(class.to_owned()),
            unknown_2: muted_flag(muted),
            ..wire::ChannelJoin::default()
        },
    )
}

/// `CHANNEL_JOIN` field 2 of a muted player's join: the client prints
/// `$Chat_JoinedMuteChannelFormat`, "Can listen to channel {0}", in place of the joined line
/// (FACT `FUN_1404c0c70` keeps fields 2 and 3, `FUN_1404c0850` picks the line; field 3 is the
/// deaf line's). OBSERVED never set in the 91 official joins of the captures; absent when false.
#[must_use]
pub fn muted_flag(muted: bool) -> Option<bool> {
    muted.then_some(true)
}

/// What the AS sends once the client's login follow-up came, frame by frame.
#[derive(Debug, Clone)]
pub struct LoginNotices<'a> {
    /// `NET_NM` field 0 ([`net_nm`]).
    pub connection: u64,
    /// The Glyph account id, for `NM_ACCOUNT_ID`.
    pub glyph: u64,
    /// The account's name, for `NM_USERNAME`.
    pub name: &'a str,
    /// Whether the player chose the name at this login ([`name_prompt`]): `NM_USERNAME` field 5
    /// true (OBSERVED, the naming login alone).
    pub named: bool,
    /// When the account was made, Unix ms: `NM_USERNAME` field 1. The client reads it as Unix ms
    /// and joins `Global_NewPlayers#<language>` while it is 168 hours old or less, else
    /// `Global_ExperiencedPlayers#<language>`, when Settings > Social > Join Global Chat is on
    /// (FACT 103-475 `FUN_1405ba250`, its epoch shift `FUN_140a489c0` and hours `FUN_140a46f80`;
    /// 103-457 `FUN_1400fcff0`, `FUN_14058aa50`). INFERRED that it is when the account was made
    /// (OBSERVED one value per account, 2 in 5 logins). `None` leaves it out.
    pub created_ms: Option<i64>,
    /// The world the client goes to.
    pub world: &'a WorldInfo,
    /// The account's clubs as `CLUB_STATE`s (`crate::clubs::login_states`), a frame of their own
    /// before `NM_ACCOUNT_ID`'s; none, no frame.
    pub clubs: &'a [RawMessage],
    /// Whether the player is muted in the world channel and in the say channel
    /// ([`muted_flag`]).
    pub muted: [bool; 2],
}

/// The `NET_NM` messages of an AS login, grouped by the frame they share, in the official order
/// (s2b-s7a section 1.1, steps 7 to 12):
///
/// ```text
/// frame 1: NM_REQUEST_NAME {0: 3}, NM_LOGIN_QUEUE {0: 1, 2: -1}, NM_RECV_LOGIN {2: cluster name}
/// frame 2: NM_USERNAME {0: name, 1: account made, Unix ms, 5: true after a name prompt}, NM_ACK {}
/// frame 3: CLUB_STATE of each of the account's clubs, when it is in any
/// frame 4: NM_ACCOUNT_ID {0: account id}
/// frame 5: CHANNEL_JOIN $Channel_World#<id>, CHANNEL_JOIN $Channel_Say#<id>, NM_WORLD_INFO
/// ```
///
/// OBSERVED forms and order. Left out, since trvd has nothing to put in them: the system chat
/// line after `NM_WORLD_INFO` and the word list `0x0836B4C2`. The social list `0x09CE8109` follows in a frame of its own
/// (`crate::friends`). Which of these messages the client needs
/// before it opens the world connection is UNKNOWN; the likeliest are `NM_WORLD_INFO` and the
/// two channel joins. A new account's name prompt ([`name_prompt`]) comes between frames 1 and 2
/// (OBSERVED, the new-account capture's first login).
#[must_use]
pub fn login_notices(notices: &LoginNotices<'_>) -> Vec<Vec<RawMessage>> {
    let LoginNotices {
        connection,
        glyph,
        name,
        named,
        created_ms,
        world,
        clubs,
        muted,
    } = *notices;
    let clubs = (!clubs.is_empty()).then(|| clubs.to_vec());
    let mut frames = vec![
        login_queue(connection),
        vec![
            net_nm(
                connection,
                wire::NmUsername {
                    name: Secret::new(name.to_owned()),
                    unknown_1: created_ms.and_then(|ms| u64::try_from(ms).ok()),
                    unknown_5: named.then_some(true),
                    ..wire::NmUsername::default()
                },
            ),
            net_nm(connection, wire::NmAck::default()),
        ],
    ];
    // The clubs come before NM_ACCOUNT_ID (OBSERVED, aw's login).
    frames.extend(clubs);
    frames.extend([
        vec![net_nm(
            connection,
            wire::NmAccountId {
                account_id: Some(glyph),
                unknown_fields: Vec::new(),
            },
        )],
        vec![
            channel_joined(connection, WORLD_CHANNEL, world.world_id, muted[0]),
            channel_joined(connection, SAY_CHANNEL, world.world_id, muted[1]),
            net_nm(connection, world_info(world)),
        ],
    ]);
    frames
}

/// `AUTH_RESP2` field 0's code for a banned account: the client shows `$LoginBanned`, "Your
/// account has been banned. ...", as "text\n(#14)" and ends the login (FACT `FUN_1400fb800`: 4
/// shows `$CSOpenedCharacter`, any other non-zero code `$LoginAccessDenied`; the result's text is
/// not shown).
pub const LOGIN_BANNED: i64 = 14;

/// A banned account's `AUTH_RESP2`: the throwaway follow-up and constant as a refused login's,
/// with field 0 the result [`LOGIN_BANNED`] (its text the key, which the client does not show).
#[must_use]
pub fn auth_resp2_banned(followup: u64, constant: u64) -> RawMessage {
    let mut message = auth_resp2(followup, constant);
    let result = ResultValue {
        code: LOGIN_BANNED,
        text: b"$LoginBanned".to_vec().into(),
    };
    message
        .fields
        .insert(0, RawField::new(0, RawValue::Result(Box::new(result))));
    message
}

/// `NM_WORLD_INFO` field 0's code `$ServersLocked`, "The servers are temporarily locked for
/// testing. Please try again soon." (FACT `FUN_1400fbf70`, the login's world assignment: 1
/// `$WorldFullError`, 2 `$WorldAccessDenied`, 3 this, 5 `$WorldNotFound`, ...).
pub const SERVERS_LOCKED: i32 = 3;

/// A login refused while the servers are locked (`crate::moderation`): `NET_NM` carrying
/// `NM_WORLD_INFO {0: 3}` in place of the world assignment, which the client shows in a dialog
/// and connects nowhere (FACT the handler; the rest of the form ours, no other field, as
/// [`world_change_refused`](super::world_change_refused)).
#[must_use]
pub fn login_locked(connection: u64) -> RawMessage {
    net_nm(
        connection,
        wire::NmWorldInfo {
            unknown_0: Some(SERVERS_LOCKED),
            ..wire::NmWorldInfo::default()
        },
    )
}

/// The profanity filter's words: `NET_NM` carrying `NM_WORD_LIST {0: the five lists, 1: "en"}`,
/// in a frame of its own after the social list (OBSERVED in every official login, the same 1,180
/// bytes; `libretrv_world::words`), filed under `language`, the client's (`SD_SET_LANGUAGE`, which
/// the official list followed by about 280 ms, OBSERVED na). The client filters chat by them with
/// Settings > Social > Profanity Filter on (FACT `FUN_14020c250`, `FUN_14020b9b0`). trvd has the
/// English words alone and files them under any language (ours).
#[must_use]
pub fn word_list(connection: u64, language: &str) -> RawMessage {
    static ENCODED: std::sync::LazyLock<Vec<u8>> =
        std::sync::LazyLock::new(|| libretrv_world::words::WordList::builtin().encode());
    net_nm(
        connection,
        wire::NmWordList {
            word_list: ENCODED.clone().into(),
            language: language.to_owned(),
            ..wire::NmWordList::default()
        },
    )
}

/// Whether `language` reads as a client's language code (`SD_SET_LANGUAGE`): two to five ASCII
/// letters, digits, `-` or `_` (ours; the official codes are two letters, OBSERVED "en").
#[must_use]
pub(crate) fn language_code(language: &str) -> bool {
    (2..=5).contains(&language.len())
        && language
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The first frame of [`login_notices`]: `NM_REQUEST_NAME {0: 3}`, `NM_LOGIN_QUEUE {0: 1, 2: -1}`,
/// `NM_RECV_LOGIN {2: cluster name}` (OBSERVED). A login held at a sign-up gate sends it before
/// its name box.
#[must_use]
pub fn login_queue(connection: u64) -> Vec<RawMessage> {
    let mut frame = queued(connection, 1);
    frame.push(login_received(connection));
    frame
}

/// A login added to the login queue at `place` (`crate::queue`): `NM_REQUEST_NAME {0: 3}`, "LS:
/// Added to Login Queue", and its place ([`queue_place`]), the first frame of [`login_queue`]
/// without `NM_RECV_LOGIN`.
#[must_use]
pub fn queued(connection: u64, place: usize) -> Vec<RawMessage> {
    vec![
        net_nm(
            connection,
            wire::NmRequestName {
                unknown_0: Some(REQUEST_NAME_VALUE),
                unknown_fields: Vec::new(),
            },
        ),
        queue_place(connection, place),
    ]
}

/// A queued login's place: `NM_LOGIN_QUEUE {0: place, 2: -1}`, "LS: Queue Position: {0}" under
/// the loading screen (FACT `FUN_1400fd3b0`), with no wait estimate (field 2 -1, as OBSERVED in
/// every official login, which was always first).
#[must_use]
pub fn queue_place(connection: u64, place: usize) -> RawMessage {
    net_nm(
        connection,
        wire::NmLoginQueue {
            unknown_0: Some(i32::try_from(place).unwrap_or(i32::MAX)),
            unknown_2: Some(-1),
            ..wire::NmLoginQueue::default()
        },
    )
}

/// The login taken, its queue left behind: `NM_RECV_LOGIN {2: cluster name}` (OBSERVED, the last
/// of [`login_queue`]).
#[must_use]
pub fn login_received(connection: u64) -> RawMessage {
    net_nm(
        connection,
        wire::NmRecvLogin {
            cluster_name: CLUSTER_NAME.to_owned(),
            ..wire::NmRecvLogin::default()
        },
    )
}

/// A sign-up waiting for an admin's approval, told to the player: `NET_NM`
/// `NM_REQUEST_NAME {0: 4}`, "$LoadingStatus_LS_PendingQueue" under the loading screen (FACT).
#[must_use]
pub fn pending_queue(connection: u64) -> RawMessage {
    net_nm(
        connection,
        wire::NmRequestName {
            unknown_0: Some(PENDING_QUEUE),
            unknown_fields: Vec::new(),
        },
    )
}

/// The name prompt: `NET_NM` `NM_REQUEST_NAME {}`, login status 0, which opens the client's name
/// window (FACT the handler `FUN_1400fbbb0`; OBSERVED 80 ms after the login's first notices in
/// the new-account capture). The client answers with `NM_USERNAME {0: name}` in
/// `AUTH_SESSION_DATA`.
#[must_use]
pub fn name_prompt(connection: u64) -> RawMessage {
    net_nm(connection, wire::NmRequestName::default())
}

/// The result code of [`name_answer`]'s refusal (ours: the client shows the text of any code but
/// 0, FACT `FUN_140363520`).
pub const NAME_REFUSED: i64 = 1;

/// The answer to the name the player typed: `NET_NM` `0x0726950E {}` accepts it and closes the
/// name window (OBSERVED 291 ms after the client's name; FACT result code 0 closes window 0x376,
/// `FUN_140363520`); `{1: (1, text)}` refuses it, the client showing `text` in a dialog and the
/// window staying (OBSERVED), its field cleared once the dialog's OK is pressed (FACT
/// `FUN_140363970`, `CLEAR_INPUT`). The window's own title is fixed: nothing the server sends
/// sets it (FACT `FUN_1400fbe70`), so this text is the only one trvd shows there.
#[must_use]
pub fn name_answer(connection: u64, refusal: Option<&str>) -> RawMessage {
    let result = refusal.map(|text| ResultValue {
        code: NAME_REFUSED,
        text: text.as_bytes().to_vec().into(),
    });
    let answer = wire::RequestFailed {
        unknown_1: result,
        ..wire::RequestFailed::default()
    };
    net_nm(connection, wire::NetNmInner::Unknown(answer.to_raw()))
}

/// A refused login, told to the player: `NET_NM` `NM_REQUEST_NAME {0: 2}`, which the client shows
/// as "$LoginGenericError" (FACT; OBSERVED on the rig, 103-473). `connection` names
/// the connection as a session id would.
#[must_use]
pub fn login_refused(connection: u64) -> RawMessage {
    net_nm(
        connection,
        wire::NmRequestName {
            unknown_0: Some(LOGIN_GENERIC_ERROR),
            unknown_fields: Vec::new(),
        },
    )
}

/// The server's confirmation of the client's request to join a global chat channel:
/// `CHANNEL_JOIN {0: the channel's name, 1: "$Channel_Global"}`, 0.21 to 0.28 s after the
/// request in S1 (OBSERVED, s2b-s7a section 2.6). trvd confirms at once and relays no chat.
#[must_use]
pub fn global_channel_joined(connection: u64, channel: &str, muted: bool) -> RawMessage {
    named_channel_joined(connection, channel, GLOBAL_CHANNEL, muted)
}

/// The server's confirmation of the client's request to join the trade chat channel:
/// `CHANNEL_JOIN {0: "Trade", 1: "$Channel_Trade"}` (INFERRED from the global channel's and the
/// client's pair, [`TRADE_CHANNEL`]; no capture holds a trade join).
#[must_use]
pub fn trade_channel_joined(connection: u64, muted: bool) -> RawMessage {
    named_channel_joined(connection, TRADE_CHANNEL, TRADE_CHANNEL_CLASS, muted)
}

/// `CHANNEL_JOIN {0: channel, 1: class, 2: muted}`.
fn named_channel_joined(connection: u64, channel: &str, class: &str, muted: bool) -> RawMessage {
    net_nm(
        connection,
        wire::ChannelJoin {
            channel_name: channel.to_owned(),
            channel_class: Some(class.to_owned()),
            unknown_2: muted_flag(muted),
            ..wire::ChannelJoin::default()
        },
    )
}

/// `CHAT_MESSAGE` field 0 of a system line: -65536, against -256 for a player's line (OBSERVED,
/// s2b-s7a section 2.5).
pub const SYSTEM_LINE_KIND: i32 = -65_536;

/// `CHAT_MESSAGE` field 9 of a system line, the notice channel (OBSERVED).
pub const INFO_CHANNEL: &str = "#INFO";

/// A line the client shows in its chat as a system notice: `NET_NM` carrying `CHAT_MESSAGE {0:
/// -65536, 7: text, 9: "#INFO"}`.
///
/// OBSERVED form: the official AS sends one per login (`$LS_MarkedOnline`; s2b-s7a section 2.5);
/// trvd answers an admin chat command with it.
#[must_use]
pub fn system_line(connection: u64, text: &str) -> RawMessage {
    net_nm(connection, info_line(text))
}

/// `CHAT_ERROR` code `$ChatError_TooManyMessages` (FACT, `FUN_1404bf840`).
pub const CHAT_TOO_MANY_MESSAGES: i32 = 8;

/// `CHAT_ERROR` code `$ChatError_MuteInChannel`, "You're allowed to listen to this channel, but
/// not speak." (FACT, `FUN_1404bf840`): a muted player's line (`crate::moderation`).
pub const CHAT_MUTED: i32 = 9;

/// `CHAT_ERROR` code `$ChatError_TextTooLong` (FACT, `FUN_1404bf840`).
pub const CHAT_TEXT_TOO_LONG: i32 = 10;

/// `CHAT_ERROR` code `$ChatError_TooManyChannels` (FACT, `FUN_1404bf840`): a channel join past
/// the most a session keeps (`crate::chat_spam`).
pub const CHAT_TOO_MANY_CHANNELS: i32 = 6;

/// A refused chat line's answer: `NET_NM` carrying `CHAT_ERROR {0: code}`, which the client shows
/// in its `#INFO` channel as the code's text (FACT, `FUN_1404bf840`; neither text above takes
/// an argument). Carried in `NET_NM` as the other chat messages of its handler's registrar are
/// (INFERRED; no capture holds one).
#[must_use]
pub fn chat_error(connection: u64, code: i32) -> RawMessage {
    net_nm(
        connection,
        wire::ChatError {
            code: Some(code),
            ..wire::ChatError::default()
        },
    )
}

/// [`system_line`]'s `CHAT_MESSAGE` at top level, as a world connection carries it: the official
/// world server sent a quest notice so (OBSERVED, s1-gameplay-messages section 2, the dungeon
/// clear).
#[must_use]
pub fn world_line(text: &str) -> RawMessage {
    info_line(text).to_raw()
}

/// A system line of the install's key `key` with `args` as its `{0}`, `{1}`...: `CHAT_MESSAGE {0:
/// -65536, 7: key, 9: "#INFO", 11: args}`, top level as a world connection carries it (the form
/// OBSERVED once on the AS, a club invite's accept; on the world INFERRED, as [`world_line`]).
#[must_use]
pub fn keyed_world_line(key: &str, args: &[String]) -> RawMessage {
    keyed_line(key, args).to_raw()
}

/// [`keyed_world_line`]'s line in `NET_NM`, as the AS carries it.
#[must_use]
pub fn keyed_system_line(connection: u64, key: &str, args: &[String]) -> RawMessage {
    net_nm(connection, keyed_line(key, args))
}

fn keyed_line(key: &str, args: &[String]) -> wire::ChatMessage {
    wire::ChatMessage {
        unknown_11: Some(args.iter().cloned().map(Secret::new).collect()),
        ..info_line(key)
    }
}

fn info_line(text: &str) -> wire::ChatMessage {
    wire::ChatMessage {
        line_kind: Some(SYSTEM_LINE_KIND),
        text: Secret::new(text.to_owned()),
        channel: INFO_CHANNEL.to_owned(),
        ..wire::ChatMessage::default()
    }
}

/// `CHAT_MESSAGE` field 0 of a player's line (OBSERVED, s2b-s7a section 2.5).
pub const PLAYER_LINE_KIND: i32 = -256;

/// The name of the world chat channel `class` ([`SAY_CHANNEL`] or [`WORLD_CHANNEL`]) of the world
/// with wire id `world_id`, as the AS joined the client to it at login ([`login_notices`]):
/// `<class>#<world id>`.
#[must_use]
pub fn world_channel_name(class: &str, world_id: i64) -> String {
    format!("{class}#{world_id}")
}

/// A player's chat line as the client shows it: `NET_NM` carrying `CHAT_MESSAGE {0: -256, 1:
/// sender, 7: text, 9: channel, 10: 1}`, the form in which S1's AS echoed the owner's own lines
/// and relayed the others' (OBSERVED, s7-spawn-and-chat section 6.2), on a channel the client
/// joined ([`world_channel_name`]).
///
/// On [`SAY_CHANNEL`] the client looks the sender up by name among the entities it holds, without
/// regard to case: within 40 blocks of its own player it shows the text over that entity's head
/// for 5 s (its speech bubble) and in the chat; a sender it does not hold, or one farther away, it
/// does not show at all (FACT, `FUN_1404bf2c0`, `FUN_1404bccb0`, `FUN_1404c35e0`,
/// `FUN_1401baf30`). Lines on other channels show in the chat alone.
#[must_use]
pub fn player_line(connection: u64, sender: &str, text: &str, channel: &str) -> RawMessage {
    net_nm(
        connection,
        wire::ChatMessage {
            line_kind: Some(PLAYER_LINE_KIND),
            sender_name: Some(Secret::new(sender.to_owned())),
            text: Secret::new(text.to_owned()),
            channel: channel.to_owned(),
            unknown_10: Some(true),
            ..wire::ChatMessage::default()
        },
    )
}

/// `CHAT_MESSAGE` field 9 of a whisper: the channel the client makes for itself beside `#INFO`
/// and `#BROADCAST` (FACT, `FUN_1404bd4a0`), on which `/whisper` sends (FACT, `FUN_1401f7e60`).
pub const WHISPER_CHANNEL: &str = "#WHISPER";

/// `CHAT_ERROR` code `$ChatError_PlayerOffline`, "That player does not appear to be online."
/// (FACT, `FUN_1404bf840` and the install's language file).
pub const CHAT_PLAYER_OFFLINE: i32 = 1;

/// `CHAT_ERROR` code `$ChatError_ChannelDoesNotExist`, "{0} does not exist." (FACT, as
/// [`CHAT_PLAYER_OFFLINE`]).
pub const CHAT_NO_CHANNEL: i32 = 0;

/// `CHAT_ERROR` code `$ChatError_TargetDND`, "{0} is in do not disturb mode." (FACT, as
/// [`CHAT_PLAYER_OFFLINE`]).
pub const CHAT_TARGET_DND: i32 = 2;

/// `CHAT_ERROR` code `$ChatError_SpamReported`, "Report submitted." (FACT, as
/// [`CHAT_PLAYER_OFFLINE`]): the chat menu's Report Spam answered (`crate::friends`).
pub const CHAT_SPAM_REPORTED: i32 = 5;

/// `CHAT_ERROR` code `$ChatError_InvalidForChannel`, "That command cannot be used with the
/// requested channel." (FACT, as [`CHAT_PLAYER_OFFLINE`]).
pub const CHAT_INVALID_FOR_CHANNEL: i32 = 4;

/// [`chat_error`] whose text takes `argument` as its `{0}`, field 1 (FACT, `FUN_1404bf840`).
#[must_use]
pub fn chat_error_about(connection: u64, code: i32, argument: &str) -> RawMessage {
    net_nm(
        connection,
        wire::ChatError {
            code: Some(code),
            argument: Some(Secret::new(argument.to_owned())),
            ..wire::ChatError::default()
        },
    )
}

/// The server's line when a client marks itself online or offline (`SD_SET_PRESENCE`), the first
/// one per login (OBSERVED, s2b-s7a section 2.5; the offline one is its pair in the language file).
#[must_use]
pub fn presence_line(online: bool) -> &'static str {
    if online {
        "$LS_MarkedOnline"
    } else {
        "$LS_MarkedOffline"
    }
}

/// The answer to `/dnd`: `NET_NM` carrying `DO_NOT_DISTURB {0: on}`, whose handler sets the mode
/// and shows `$DNDEnabled` or `$DNDDisabled` (FACT, `FUN_14024dfa0`; carried as the other chat
/// answers, INFERRED).
#[must_use]
pub fn do_not_disturb(connection: u64, on: bool) -> RawMessage {
    net_nm(
        connection,
        wire::DoNotDisturb {
            on: Some(on),
            ..wire::DoNotDisturb::default()
        },
    )
}

/// The answer to `/chatlist`: `NET_NM` carrying `CHAT_CHANNEL_LIST {0: channel, 1: players}`,
/// shown as `Players in <channel>:` and a line per name (FACT, `FUN_1404bfdc0`).
#[must_use]
pub fn channel_list(connection: u64, channel: &str, players: Vec<String>) -> RawMessage {
    net_nm(
        connection,
        wire::ChatChannelList {
            channel_name: Some(Secret::new(channel.to_owned())),
            players: Some(players.into_iter().map(Secret::new).collect()),
            ..wire::ChatChannelList::default()
        },
    )
}

/// The answer to `/leave`: `NET_NM` carrying `NM_CHANNEL_LEFT {0: channel}`, as at a world change
/// (OBSERVED there, s2b-s7a section 6; [`super::channel_left`]).
#[must_use]
pub fn left_channel(connection: u64, channel: &str) -> RawMessage {
    net_nm(
        connection,
        wire::NmChannelLeft {
            channel_name: channel.to_owned(),
            ..wire::NmChannelLeft::default()
        },
    )
}

/// The sender's copy of its whisper: [`player_line`] on [`WHISPER_CHANNEL`] from its own name
/// `own`, with the addressee's name `to` in field 5. The client shows a whisper whose sender is
/// itself as "To: " the addressee's name (FACT, `FUN_1404bf2c0`, `FUN_1402ffa70`); the rest of
/// the form is the player line's (INFERRED, no capture holds a whisper).
#[must_use]
pub fn whisper_echo(connection: u64, own: &str, to: &str, text: &str) -> RawMessage {
    net_nm(
        connection,
        wire::ChatMessage {
            line_kind: Some(PLAYER_LINE_KIND),
            sender_name: Some(Secret::new(own.to_owned())),
            // Field 5, the addressee.
            unknown_5: Some(Secret::new(to.to_owned())),
            text: Secret::new(text.to_owned()),
            channel: WHISPER_CHANNEL.to_owned(),
            unknown_10: Some(true),
            ..wire::ChatMessage::default()
        },
    )
}

/// The account name `NM_USERNAME` carries: the display name the allow-list holds, or
/// `Player<local id>` for an account without one (INFERRED: the official account had a name).
#[must_use]
pub fn account_name(label: Option<&str>, local_id: i64) -> String {
    match label {
        Some(label) if !label.is_empty() => label.to_owned(),
        _ => format!("Player{local_id}"),
    }
}

/// `NET_KEEPALIVE`, empty: the official AS sends one every 2.0 s, on the AS only, and the client
/// answers each with an `AUTH_PING` (OBSERVED, s1-capture-results section 4.2).
#[must_use]
pub fn keepalive() -> RawMessage {
    wire::NetKeepalive::default().to_raw()
}

/// What the official AS adds to the client's clock when it answers an `AUTH_PING`: 0.0099 to
/// 0.0107 s over 1,163 pings (OBSERVED, s2b-s7a section 3.5).
pub const AUTH_PING_STEP: f64 = 0.010;

/// The answer to the client's AS clock ping `AUTH_PING {0: f64}`: the same type with the client's
/// value plus [`AUTH_PING_STEP`]. OBSERVED; the official answer arrives one round trip after the
/// ping, so the server answers at once.
#[must_use]
pub fn auth_ping_answer(clock: f64) -> RawMessage {
    wire::AuthPing {
        clock: F64Bits::from_f64(clock + AUTH_PING_STEP),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// What the client's logout notice `AUTH_LOGOUT {0: reason}` says, for logs: 1 at the game exit
/// and 2 at a log off to the menu, one sample each in S1 (INFERRED, s2b-s7a section 3.4); 205
/// (0xCD) when a Name Change Card's rename is done and the client reconnects (INFERRED, the
/// client's `OnConsumedItem` passes 0xCD to its logoff, `FUN_140261160`).
#[must_use]
pub fn logout_reason(reason: Option<u32>) -> &'static str {
    match reason {
        Some(1) => "game exit",
        Some(2) => "log off",
        Some(205) => "name change",
        _ => "unknown reason",
    }
}
