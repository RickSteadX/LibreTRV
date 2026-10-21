//! Every wire choice troved makes, in one place, with where it comes from.
//!
//! The message set, type ids and field numbers come from the schema set `p1-103-455` (generated
//! types in `trove_codec::generated::p1_103_455`): prior art P1's client-side view
//! (docs/research/p1-message-layer.md), corrected by the S1 capture of an official session of
//! build STABLE-103-455-A-339046 (docs/research/s2b-s7a-login-anatomy.md for the logins,
//! docs/research/s1-gameplay-messages.md for the game). Each function says where its form comes
//! from:
//!
//! - **OBSERVED**: the official server sent this form in S1 (the cited section).
//! - **P1**: the form follows directly from what P1 checks (the cited section of
//!   p1-message-layer.md).
//! - **INFERRED**: chosen here to fit what S1 and P1 show where they say nothing more.
//! - **PROVISIONAL**: a placeholder until a capture or spike S4 shows the official form; the
//!   spike that settles it is named. Change these here, and only here.
//!
//! `docs/flows.md` walks through the whole conversation with trove-client, both sides, and lists
//! what S4 must check.
//!
//! A few choices act on behaviour rather than on message content, so they live where they act.
//! They are listed here so that this module stays the one index of what a capture may change:
//!
//! | Choice | Where | Basis |
//! |---|---|---|
//! | Server messages go out one per flag-0 frame, except the AS's `NET_NM` groups, which share a frame as in S1 | `net` (`Conn::send`, `Conn::send_frame`), [`login_notices`] | AS: OBSERVED (s2b-s7a section 8, all flag 0); world and map data send flag 1 officially, PROVISIONAL |
//! | A refused login is closed without a reply | `auth` | PROVISIONAL: S1 shows no refusal |
//! | The `NET_NM` messages go out once the client's `SD_LOGIN_FOLLOWUP` came | `auth` | OBSERVED (s2b-s7a section 1.1) |
//! | The client constant of `AUTH_LOGIN` and `WORLD_LOGIN` is left out unread before the login is decoded ([`without_client_constant`]) | `auth`, `world::game` | INFERRED: its wire and width were lost to redaction (s2b-s7a section 2.2) |
//! | The world handshake answers the version only; whether a login waits for this account and world, and its token, are checked at `WORLD_LOGIN` and refused with [`world_login_refused`] | `world::game` | INFERRED: P1 treats a world ack without field 0 like the AS version refusal and `00 00` as the login failure (sections 3.2, 4.10) |
//! | The AS connection owns a session until the world login; afterwards any open connection keeps it | `sessions` | OBSERVED: the AS stays open for the whole session (s2b-s7a section 3.4) |
//! | The `AUTH_RESP1` token stays good for every world login of its session | `sessions` | OBSERVED (s2b-s7a section 7) |
//! | The client's logout notice ([`logout_reason`]) ends the session cleanly | `auth` | OBSERVED (s2b-s7a section 3.4) |
//! | A world port tells game and map-data connections apart by the first message | `world` | OBSERVED: map data goes to the world connection's IP and port (s1-capture-results section 4.1) |
//! | `WORLD_DATA` goes out at the first channel join, or at `WORLD_READY` if no join came | `world::game` | OBSERVED order (s2b-s7a section 4.1) |
//! | The map-data connection answers with the ack-ack at once and sends its map data [`MAP_DATA_AFTER_WORLD_DATA`] after the world connection has sent `WORLD_DATA` | `world::mapdata`, `sessions` | OBSERVED order (s2b-s7a section 4.1); the delay is INFERRED |
//! | The map-data connection stays open until the world connection ends | [`MAP_DATA_LIFETIME`] | OBSERVED (s1-capture-results section 4.1) |
//! | `NET_KEEPALIVE` every `timeouts.keepalive` (2 s) on the AS only, and an answer to every [`auth_ping_answer`]; none on world or map data; map data gets [`mapdata_ping`] instead | `auth`, `world::mapdata`, config | OBSERVED (s1-capture-results section 4.2) |
//! | No client-silence limit by default (`timeouts.idle` 0) | config | INFERRED: the real client is never silent for long, but a limit would only add a way to lose it |
//! | Dead peers are found by the transport: troved's own writes, `TCP_USER_TIMEOUT` and `SO_KEEPALIVE` after `timeouts.dead_peer` | `net` (`tune_socket`) | INFERRED: what replaces the silence limit (docs/flows.md section 1, step 11) |
//! | A send the client takes no data of for `timeouts.idle` (60 s when off) closes the connection | `net` (`Conn::send`) | INFERRED: a client that stops reading is as lost as a silent one |
//! | Before login, a frame above `limits.max_login_frame` ([`DEFAULT_MAX_LOGIN_FRAME`]) closes the connection unparsed | `net` (`Conn::recv`) | INFERRED: what a login holds; the largest client body in S1 was 1,424 bytes |
//! | Messages are parsed within [`PRE_AUTH_LIMITS`] until the connection's login, within [`IN_GAME_LIMITS`] after; after the login a message whose fields do not parse is skipped, not counted as an anomaly | `net` (`Conn::recv`), typed decoding in `auth` and `world` | INFERRED; S1's client sends messages a codec may not read (s1-gameplay-messages section 8) |
//! | What the server sends during a world entry | [`crate::WorldEntryContent`] | PROVISIONAL: S4 plugs in captured content |
//! | Players appear on the world's spawn block as trove-world gives it (the hub's: 63, 85, 64) | `world` | OBSERVED for the hub (s1-gameplay-messages section 3.4); trove-world's terrain otherwise |
//! | Entity ids come from one counter for the whole process, handed out at the world login | `server`, trove-world `PlayerSeed::entity` | INFERRED: unique across worlds, known to the entry content |
//! | The world's id on the wire is negative ([`wire_world_id`]) | `world` | OBSERVED sign; the value is INFERRED |
//! | `MovementUpdate` ([`crate::world::net_event::movement_update`]) goes through trove-world, which applies its interest radius; the mover gets [`confirm_event`], the others [`transform_update`] | `world::game`, `world::host` | OBSERVED forms (s1-gameplay-messages section 3) |
//! | A player's outbox holds 512 messages and 64 KiB; full, it drops movement, and on a message the client must not miss the client's world connection closes | `world::host` | ours |
//! | `WORLD_NET_EVENT` `SetClass` switches the class and is answered with [`class_switch_reply`]; the game actions (ping, jumps, facing, conveyances, interactions) are answered and relayed with the builders of the section "Game actions" below; any other event is logged by name and parameter kinds and ignored, the connection kept | `world::game`, `world::actions` | OBSERVED (s1-gameplay-messages section 4, s7-net-events) |
//! | The store's events of component 0xA6 are answered by `crate::world::shop` with the builders of the section "The store, and class switches with abilities": the class page from the product books at 0 credits, an empty book for other categories, the payment methods, a class purchase answered as the class coin's grant; a class switch's own update carries the class template's ability bar ([`own_class_update`]) | `world::game`, `world::shop` | OBSERVED forms (docs/research/showcase-store.md); the purchase of a class INFERRED from the coin's grant |
//! | The client's class number names a class through one table, [`crate::world::classes::ClassNumbering`]; a number outside it is refused | `world::classes` | OBSERVED: the exe's class enum, 18 classes |
//! | Players arrive as [`player_full_data_of`] with the generic profile's others' view ([`crate::world::content::OtherView`]), else as [`player_full_data`] with troved's minimal entity, and leave as [`player_removed`]; the others learn of a class switch through an [`entity_update`] of the view's ability bar and class component when there is a view, else through [`class_update`], never a `SetClass` | `world::host` | OBSERVED messages (s1-gameplay-messages sections 4.3 and 5); the entities inside are INFERRED |
//! | A chat line (`SD_SEND_CHAT`) starting with `!` from an account in `admin.chat_accounts` is an admin command, answered with a [`system_line`] on the AS; every other line, a `!` line of anyone else included, is not relayed | `auth`, `chat` | the system line's form OBSERVED (s2b-s7a section 2.5, s7-spawn-and-chat section 6.2); the commands are ours |
//! | `!spawn` brings a mob into being for every player of the admin's world as a form-A [`object_spawn`] built from a captured birth ([`crate::SpawnTemplates`], the mob table [`mobs`]), then [`object_activation`] [`ACTIVATION_DELAY`] later; a player who enters later gets both after the players present; `!despawn` sends [`object_despawn`] | `chat`, `world::host` | OBSERVED forms and timing (s7-spawn-and-chat sections 4 and 5); the borrowed override lists of the mobs S1 did not show are INFERRED |
//!
//! What this server never does: send `WORLD_XC_CHALLENGE` (docs/03 §2.5), invent a type id the
//! schema does not have. Known gaps, documented instead of filled:
//!
//! - **Block edits, cornerstones and world changes have no wire binding.** trove-world handles
//!   them, reachable through [`crate::world::ops::WorldOps`]; S7b and S7c find the messages
//!   (docs/flows.md section 7). A world change request (`SD_ATLAS_JOIN`) is logged and ignored.
//! - **Entities come from the entry content.** troved has no entity blobs of its own: the own
//!   player's `WORLD_LOCAL_PLAYER_LOADED` field 2 and the other players' entities come from the
//!   generic profile; without one, other players are shown as an entity holding only a transform
//!   and the class ([`player_full_data`]).

use std::time::Duration;

use bytes::Bytes;
use trove_codec::generated::p1_103_455 as wire;
use trove_codec::wire::{Writer, zigzag_encode};
use trove_codec::{Blob, F64Bits, Message, ParseLimits, RawField, RawMessage, RawValue, Secret};
use trove_store::WorldKind;
use trove_world::Position;

use crate::world::net_event::{self, Param};

/// Default `limits.max_login_frame`: the largest frame troved reads before a connection has
/// logged in, 256 KiB.
///
/// INFERRED. The login phase carries the handshake, then `AUTH_LOGIN` or `WORLD_LOGIN`: the Glyph
/// ticket XML plus a few fields. The ticket of docs/research/glyph-ticket-and-handoff.md section
/// 2.5 is under 1 KiB, and each `accountEntitlement` element adds about 330 bytes, so this fits
/// some 750 entitlements; the largest client body in S1 was 1,424 bytes. It bounds what an
/// unauthenticated client can make troved parse: parsing a payload of one-byte fields costs about
/// 50 times its size (measured: a 1 MiB frame, a few KiB on the wire when deflated, took 47 MiB).
pub const DEFAULT_MAX_LOGIN_FRAME: u32 = 256 * 1024;

/// How messages are parsed before a connection has logged in (the AS handshake, login and
/// follow-up, the world handshake and login, the map-data connection's first message):
/// trove-codec's strict preset, 64 fields per message counting nested ones, 4 levels of nesting
/// and 16 messages per frame, so one frame costs at most 48 KiB of field slots whatever its size.
///
/// INFERRED (trove-codec derives it from the schema's login messages). A real login that needs
/// more is refused as a malformed message.
pub const PRE_AUTH_LIMITS: ParseLimits = ParseLimits::PRE_AUTH;

/// How messages are parsed once a connection has logged in: 1024 fields per message counting
/// nested ones, 8 levels of nesting and 64 messages per frame. troved queues every message of a
/// frame, so one frame costs at most 64 × 1024 field slots (3 MiB), against about 48 MiB for a
/// 1 MiB frame without limits.
///
/// INFERRED: what the real client sends in game is small (net events of 31 to 73 bytes, pings;
/// s1-gameplay-messages section 3). A message over the limit counts as an anomaly.
pub const IN_GAME_LIMITS: ParseLimits = ParseLimits {
    max_fields: 1024,
    max_depth: 8,
    max_messages: 64,
};

/// `AUTH_LOGIN` or `WORLD_LOGIN` without the client constant (field 3 and field 4), which troved
/// never reads; any other message unchanged. troved decodes the logins only after this.
///
/// OBSERVED: one value in all five S1 logins, repeated in `SD_LOGIN_FOLLOWUP` (s2b-s7a sections
/// 2.2 and 7). Its original wire and width were lost to redaction, so the schema's `u64` is a
/// guess, and decoding it as one would refuse every login if the real value were negative or not
/// an integer at all. Left out, it cannot.
#[must_use]
pub fn without_client_constant(mut message: RawMessage) -> RawMessage {
    let num = match message.type_id {
        wire::AuthLogin::TYPE_ID => 3,
        wire::WorldLogin::TYPE_ID => 4,
        _ => return message,
    };
    message.fields.retain(|field| field.num != num);
    message
}

/// Whether a handshake's version string is the profile's version-check string.
///
/// S1 shows `STABLE-103-455` in upper case in all five handshakes (H11, OBSERVED, s2b-s7a
/// section 3.3). Surrounding whitespace and case are ignored all the same, which costs the real
/// client nothing. INFERRED: a mismatch is refused (see [`auth_handshake_rejected`]).
#[must_use]
pub fn version_matches(received: &str, expected: &str) -> bool {
    received.trim().eq_ignore_ascii_case(expected.trim())
}

/// `AUTH_HANDSHAKE_ACK` accepting the client's version: `{0: 1}`, field 0 as wire 1.
///
/// OBSERVED byte for byte (s2b-s7a section 2.1); P1 accepts any field 0 (section 3.1).
#[must_use]
pub fn auth_handshake_accepted() -> RawMessage {
    wire::AuthHandshakeAck {
        accept_marker: Some(RawValue::One),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// `AUTH_HANDSHAKE_ACK` refusing the client's version: no field 0, after which troved closes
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
/// troved issues tokens in `1..2^63` (INFERRED); the official one is a 6- to 10-byte varint.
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
/// (s2b-s7a section 2.3). INFERRED: field 2 is a value per server, so troved draws it once per
/// process. Field 1 is a varint of exactly 9 bytes, so that the field (tag `0b` plus the varint)
/// is the 10 bytes P1 copies into its follow-up (section 3.1); the official client re-encodes the
/// value instead, and both work. troved does not check the echo.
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
/// INFERRED: a cluster or realm name; troved sends the official one, since the client may show or
/// key on it.
pub const CLUSTER_NAME: &str = "trove-pc-live-us";

/// `NM_REQUEST_NAME` field 0, 3 in both S1 logins (OBSERVED); meaning UNKNOWN.
pub const REQUEST_NAME_VALUE: u32 = 3;

/// `NM_WORLD_INFO` field 3, `"*"` in all three S1 assignments (OBSERVED); meaning UNKNOWN.
pub const WORLD_INFO_FIELD_3: &str = "*";

/// `NM_WORLD_INFO` field 6, -1 in the hub and absent in the adventure world (OBSERVED); meaning
/// UNKNOWN.
pub const WORLD_INFO_HUB_FIELD_6: i32 = -1;

/// `NM_WORLD_INFO` field 7, 32 in all three S1 assignments (OBSERVED); perhaps a capacity.
pub const WORLD_INFO_FIELD_7: u32 = 32;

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

/// Longest global channel name troved confirms (ours: the observed names are tens of bytes).
pub const MAX_CHANNEL_NAME: usize = 128;

/// What `NM_WORLD_INFO` tells the client about the world it goes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldInfo {
    /// The address part of field 1: `world.public_world_address`, an IP literal or a host name.
    pub host: String,
    /// The world port.
    pub port: u16,
    /// The world id on the wire ([`wire_world_id`]).
    pub world_id: i64,
    /// What the world is for.
    pub kind: WorldKind,
}

/// How far below zero troved's world ids start on the wire: local world `n` is `-(OFFSET + n)`.
///
/// INFERRED. S1's world ids are negative (-81498 for the hub, -82347 for an adventure world;
/// s2b-s7a section 3.2) and travel as zigzag; the client sends them back in `WORLD_CHANNEL_JOIN`
/// and finds them in the world's chat channel names. The offset keeps troved's ids in the same
/// range and away from -1, which `NM_WORLD_INFO` field 6 uses as a marker.
pub const WIRE_WORLD_ID_OFFSET: i64 = 80_000;

/// The id of local world `local` on the wire (module docs, [`WIRE_WORLD_ID_OFFSET`]).
#[must_use]
pub fn wire_world_id(local: i64) -> i64 {
    WIRE_WORLD_ID_OFFSET.saturating_add(local).saturating_neg()
}

/// `NM_WORLD_INFO` field 4 for a world kind: 10 for the hub, 12 for an adventure world
/// (INFERRED from S1's pair and from `WORLD_TRANSFER`, s2b-s7a sections 3.1 and 6); `None`, and
/// the field left out, for a kind S1 did not show.
#[must_use]
pub fn world_kind_number(kind: WorldKind) -> Option<u32> {
    match kind {
        WorldKind::Hub => Some(10),
        WorldKind::Adventure => Some(12),
        _ => None,
    }
}

/// The world address as one `<host>:<port>` string: S1 shows `trove-pc-live-eu-game-5.trovegame.com:37041`
/// (OBSERVED). An IP literal is troved's default (`world.public_world_address`); whether the real
/// client takes one is S4's question, with a hosts-mapped `trovegame.com` name as the fallback.
/// An IPv6 literal goes in brackets (INFERRED, the usual notation; S1 shows none).
#[must_use]
pub fn world_address(host: &str, port: u16) -> String {
    match host.parse::<std::net::Ipv6Addr>() {
        Ok(v6) => format!("[{v6}]:{port}"),
        Err(_) => format!("{host}:{port}"),
    }
}

/// `NM_WORLD_INFO {1: "<host>:<port>", 2: world id, 3: "*", 4: world kind, 6: -1 (hub only),
/// 7: 32}`, the world assignment: OBSERVED in all three S1 assignments (s2b-s7a section 3.1).
#[must_use]
pub fn world_info(info: &WorldInfo) -> wire::NmWorldInfo {
    wire::NmWorldInfo {
        address: world_address(&info.host, info.port),
        world_id: Some(info.world_id),
        unknown_3: WORLD_INFO_FIELD_3.to_owned(),
        world_kind: world_kind_number(info.kind),
        unknown_6: (info.kind == WorldKind::Hub).then_some(WORLD_INFO_HUB_FIELD_6),
        unknown_7: Some(WORLD_INFO_FIELD_7),
        unknown_fields: Vec::new(),
    }
}

/// A `NET_NM {0: connection, 1: inner body, 2: inner type}` envelope.
///
/// OBSERVED: every official `NET_NM` carries field 0, one value per AS connection (s2b-s7a
/// section 2.4). INFERRED: a session or connection number; troved writes its session id.
#[must_use]
pub fn net_nm(connection: u64, inner: impl Into<wire::NetNmInner>) -> RawMessage {
    let mut envelope = wire::NetNm::wrap(inner);
    envelope.unknown_0 = (connection != 0).then_some(connection);
    envelope.to_raw()
}

/// A chat channel the server joins the client to: `CHANNEL_JOIN {0: "<class>#<world id>",
/// 1: "<class>"}` (OBSERVED, s2b-s7a section 3.2).
fn channel_joined(connection: u64, class: &str, world_id: i64) -> RawMessage {
    net_nm(
        connection,
        wire::ChannelJoin {
            channel_name: format!("{class}#{world_id}"),
            channel_class: Some(class.to_owned()),
            unknown_fields: Vec::new(),
        },
    )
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
    /// The world the client goes to.
    pub world: &'a WorldInfo,
}

/// The `NET_NM` messages of an AS login, grouped by the frame they share, in the official order
/// (s2b-s7a section 1.1, steps 7 to 12):
///
/// ```text
/// frame 1: NM_REQUEST_NAME {0: 3}, NM_LOGIN_QUEUE {0: 1, 2: -1}, NM_RECV_LOGIN {2: cluster name}
/// frame 2: NM_USERNAME {0: name}, NM_ACK {}
/// frame 3: NM_ACCOUNT_ID {0: account id}
/// frame 4: CHANNEL_JOIN $Channel_World#<id>, CHANNEL_JOIN $Channel_Say#<id>, NM_WORLD_INFO
/// ```
///
/// OBSERVED forms and order. Left out, since troved has nothing to put in them: `NM_USERNAME`'s
/// field 1 (an integer of the account), the system chat line after `NM_WORLD_INFO`, the word
/// list `0x0836B4C2` and the social list `0x09CE8109`. Which of these messages the client needs
/// before it opens the world connection is S4's question; the first candidates are
/// `NM_WORLD_INFO` and the two channel joins.
#[must_use]
pub fn login_notices(notices: &LoginNotices<'_>) -> Vec<Vec<RawMessage>> {
    let LoginNotices {
        connection,
        glyph,
        name,
        world,
    } = *notices;
    vec![
        vec![
            net_nm(
                connection,
                wire::NmRequestName {
                    unknown_0: Some(REQUEST_NAME_VALUE),
                    unknown_fields: Vec::new(),
                },
            ),
            net_nm(
                connection,
                wire::NmLoginQueue {
                    unknown_0: Some(true),
                    unknown_2: Some(-1),
                    unknown_fields: Vec::new(),
                },
            ),
            net_nm(
                connection,
                wire::NmRecvLogin {
                    cluster_name: CLUSTER_NAME.to_owned(),
                    unknown_fields: Vec::new(),
                },
            ),
        ],
        vec![
            net_nm(
                connection,
                wire::NmUsername {
                    name: Secret::new(name.to_owned()),
                    unknown_1: None,
                    unknown_fields: Vec::new(),
                },
            ),
            net_nm(connection, wire::NmAck::default()),
        ],
        vec![net_nm(
            connection,
            wire::NmAccountId {
                account_id: Some(glyph),
                unknown_fields: Vec::new(),
            },
        )],
        vec![
            channel_joined(connection, WORLD_CHANNEL, world.world_id),
            channel_joined(connection, SAY_CHANNEL, world.world_id),
            net_nm(connection, world_info(world)),
        ],
    ]
}

/// The server's confirmation of the client's request to join a global chat channel:
/// `CHANNEL_JOIN {0: the channel's name, 1: "$Channel_Global"}`, 0.21 to 0.28 s after the
/// request in S1 (OBSERVED, s2b-s7a section 2.6). troved confirms at once and relays no chat.
#[must_use]
pub fn global_channel_joined(connection: u64, channel: &str) -> RawMessage {
    net_nm(
        connection,
        wire::ChannelJoin {
            channel_name: channel.to_owned(),
            channel_class: Some(GLOBAL_CHANNEL.to_owned()),
            unknown_fields: Vec::new(),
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
/// OBSERVED form: the official AS sends one per login (`$LS_MarkedOnline`), and the world server
/// sends a quest notice the same way at top level (s2b-s7a section 2.5, s1-gameplay-messages
/// section 2); field 7 holds text or a localisation key. troved sends it on the AS connection as
/// the answer to an admin chat command, with plain text.
#[must_use]
pub fn system_line(connection: u64, text: &str) -> RawMessage {
    net_nm(
        connection,
        wire::ChatMessage {
            line_kind: Some(SYSTEM_LINE_KIND),
            text: Secret::new(text.to_owned()),
            channel: INFO_CHANNEL.to_owned(),
            ..wire::ChatMessage::default()
        },
    )
}

/// Reads a [`system_line`] (for test clients): its text; `None` for any other message.
#[must_use]
pub fn parse_system_line(message: &RawMessage) -> Option<String> {
    let nm = wire::NetNm::from_raw(message).ok()?;
    let wire::NetNmInner::ChatMessage(line) = nm.inner().ok()? else {
        return None;
    };
    (line.line_kind == Some(SYSTEM_LINE_KIND) && line.channel == INFO_CHANNEL)
        .then(|| line.text.expose().clone())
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

/// A world assignment as [`login_notices`] writes it, read back by test clients.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldAssignment {
    /// The address part of `<address>:<port>`, an IPv6 literal without its brackets.
    pub address: String,
    /// The world port.
    pub port: u16,
    /// The world id, which the client sends back in `WORLD_CHANNEL_JOIN`.
    pub world_id: i64,
    /// `NM_WORLD_INFO` field 4.
    pub kind: Option<u32>,
}

/// Reads a `NET_NM` carrying `NM_WORLD_INFO`; `None` for any other message.
#[must_use]
pub fn parse_world_assignment(message: &RawMessage) -> Option<WorldAssignment> {
    let nm = wire::NetNm::from_raw(message).ok()?;
    let wire::NetNmInner::NmWorldInfo(info) = nm.inner().ok()? else {
        return None;
    };
    let (address, port) = info.address.rsplit_once(':')?;
    let address = match address.strip_prefix('[') {
        Some(bracketed) => bracketed.strip_suffix(']')?,
        None => address,
    };
    Some(WorldAssignment {
        address: address.to_owned(),
        port: port.parse().ok()?,
        world_id: info.world_id?,
        kind: info.world_kind,
    })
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
/// and 2 at a log off to the menu, one sample each in S1 (INFERRED, s2b-s7a section 3.4).
#[must_use]
pub fn logout_reason(reason: Option<u32>) -> &'static str {
    match reason {
        Some(1) => "game exit",
        Some(2) => "log off",
        _ => "unknown reason",
    }
}

/// `WORLD_HANDSHAKE_ACK` accepting the world handshake: `{0: 1}`, OBSERVED byte for byte
/// (s2b-s7a section 5).
#[must_use]
pub fn world_handshake_accepted() -> RawMessage {
    wire::WorldHandshakeAck {
        accept_marker: Some(RawValue::One),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// `WORLD_HANDSHAKE_ACK` without field 0, then troved closes: P1 aborts on it (section 3.2).
/// troved sends it for a version mismatch only; a login that cannot go ahead is refused at
/// `WORLD_LOGIN` ([`world_login_refused`]). PROVISIONAL, as for [`auth_handshake_rejected`].
#[must_use]
pub fn world_handshake_rejected() -> RawMessage {
    wire::WorldHandshakeAck::default().to_raw()
}

/// `WORLD_PRE_CHALLENGE` field 0: 20 bytes, identical in all three S1 world logins (OBSERVED,
/// s2b-s7a section 5); meaning UNKNOWN.
pub const PRE_CHALLENGE_FIELD_0: [u8; 20] = [
    0x3e, 0x50, 0x00, 0x04, 0x00, 0x14, 0x02, 0x24, 0x0a, 0x34, 0x12, 0x44, 0x14, 0x08, 0xbe, 0x01,
    0x00, 0x00, 0x08, 0x1e,
];

/// `WORLD_PRE_CHALLENGE {0: the 20 constant bytes}`, after which the client sends `WORLD_LOGIN`
/// (OBSERVED). It is not `WORLD_XC_CHALLENGE`, which troved never sends.
#[must_use]
pub fn world_pre_challenge() -> RawMessage {
    wire::WorldPreChallenge {
        unknown_0: Bytes::from_static(&PRE_CHALLENGE_FIELD_0),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// `WORLD_LOGIN_FINISHED {1: token}` for an accepted world login: no field 0, field 1 the token
/// the map-data connection echoes. OBSERVED (s2b-s7a section 5).
#[must_use]
pub fn world_login_finished(token: i64) -> RawMessage {
    wire::WorldLoginFinished {
        status: None,
        login_finished_token: token,
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// `WORLD_LOGIN_FINISHED` for a refused world login: status bytes `00 00`, which P1 reads as
/// failure (section 3.2), and token 0; troved then closes the connection. Sent when no login of
/// the account waits for this world, the account differs from the handshake's, or the token is
/// wrong. PROVISIONAL: S1 shows no failure.
#[must_use]
pub fn world_login_refused() -> RawMessage {
    wire::WorldLoginFinished {
        status: Some(Bytes::from_static(&[0, 0])),
        login_finished_token: 0,
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// `WORLD_POST_LOGIN_ACK_ACK {0: 1}`, field 0 as wire 1: the answer the client waits for on the
/// map-data connection before it joins the channel. OBSERVED (s2b-s7a section 5).
#[must_use]
pub fn post_login_ack_ack() -> RawMessage {
    wire::WorldPostLoginAckAck {
        unknown_0: true,
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// What troved does with the map-data connection once the map data went out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapDataLifetime {
    /// Close it right after the map data (the message doc's INFERRED reading of P1's
    /// "short-lived").
    CloseAfterMapData,
    /// Keep it open, with [`mapdata_ping`]s, until the player's world connection ends.
    FollowWorldConnection,
}

/// How long the map data waits after the world connection has sent `WORLD_DATA`.
///
/// OBSERVED order: in all three S1 world logins `WORLD_DATA` came first and the first map batch
/// 1.2 to 1.4 s later (s2b-s7a section 4.1). INFERRED delay: a client that reads its world and
/// map-data connections side by side could take two messages sent microseconds apart in either
/// order; a tenth of a second keeps `WORLD_DATA` first without the official server's wait.
pub const MAP_DATA_AFTER_WORLD_DATA: Duration = Duration::from_millis(100);

/// OBSERVED: map data lives exactly as long as its world connection (s1-capture-results
/// section 4.1).
pub const MAP_DATA_LIFETIME: MapDataLifetime = MapDataLifetime::FollowWorldConnection;

/// How long after `WORLD_POST_LOGIN_ACK` the first map-data ping goes out: 6.9 to 7.5 s in S1
/// (OBSERVED, s1-capture-results section 4.2).
pub const MAPDATA_FIRST_PING: Duration = Duration::from_secs(7);

/// The map-data ping cadence: every 0.527 s (OBSERVED).
pub const MAPDATA_PING_PERIOD: Duration = Duration::from_millis(527);

/// `MAPDATA_PING`, the server's ping on the map-data connection, which the client echoes byte for
/// byte: empty the first time, then `{0: f64}` (OBSERVED). The value, 0.056 to 1.026 s in S1 and
/// always exactly an f32, is INFERRED to be the server's measured round trip; troved sends the
/// time its previous ping took to come back, rounded to an f32, and leaves the field out until it
/// has one.
#[must_use]
pub fn mapdata_ping(round_trip: Option<Duration>) -> RawMessage {
    wire::MapdataPing {
        seconds: round_trip.map(|elapsed| F64Bits::from_f64(f64::from(elapsed.as_secs_f32()))),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// One changed cell of a 16³ chunk, as `MAPDATA_CHUNK_OVERRIDES` carries it: the cell's index
/// `y·256 + z·16 + x` inside the chunk (OBSERVED order) and what it holds in the map columns' terms:
/// the block kind (a blueprint voxel type; 0 is air), the 32-bit data word and the light
/// (docs/research/s9-map-columns.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellOverride {
    /// `y·256 + z·16 + x` inside the chunk.
    pub cell: u16,
    /// The block kind; 0 is air.
    pub kind: u16,
    /// The data word, as the map columns hold it.
    pub data: u32,
    /// The light word; its low nibble is sky light.
    pub light: u16,
}

/// The `MAPDATA_CHUNK_OVERRIDES` of `cells`: list 0 the cells, list 1 their kinds, list 2 their
/// whole data words (the schema's name `data_high` is older than this), list 3 their light, list 4
/// empty. FACT for 103-457: the client's override code reads them so
/// (docs/research/protocol-map/world.md section 2.2). No cells give the form most column overrides
/// take, list 4 alone (OBSERVED).
#[must_use]
pub fn override_lists(cells: &[CellOverride]) -> wire::MapdataChunkOverrides {
    let list = |part: fn(&CellOverride) -> u32| -> Option<Vec<u32>> {
        (!cells.is_empty()).then(|| cells.iter().map(part).collect())
    };
    wire::MapdataChunkOverrides {
        cells: list(|c| u32::from(c.cell)),
        kinds: list(|c| u32::from(c.kind)),
        data_high: list(|c| c.data),
        light: list(|c| u32::from(c.light)),
        unknown_4: Some(Vec::new()),
        unknown_fields: Vec::new(),
    }
}

/// Reads [`override_lists`] back (for test clients); `None` when the lists do not line up or a value
/// does not fit.
#[must_use]
pub fn parse_override_lists(overrides: &wire::MapdataChunkOverrides) -> Option<Vec<CellOverride>> {
    let empty = Vec::new();
    let cells = overrides.cells.as_ref().unwrap_or(&empty);
    let parts = [&overrides.kinds, &overrides.data_high, &overrides.light]
        .map(|list| list.as_ref().unwrap_or(&empty));
    if parts.iter().any(|part| part.len() != cells.len()) {
        return None;
    }
    cells
        .iter()
        .enumerate()
        .map(|(i, &cell)| {
            Some(CellOverride {
                cell: u16::try_from(cell).ok()?,
                kind: u16::try_from(parts[0][i]).ok()?,
                data: parts[1][i],
                light: u16::try_from(parts[2][i]).ok()?,
            })
        })
        .collect()
}

/// An integer field the official encoders write only when it is not 0.
fn unless_zero(value: i32) -> Option<i32> {
    (value != 0).then_some(value)
}

/// `MAPDATA_BLOCK_CHANGE {0, 1, 2: the chunk's minimum corner, 3: its changed cells}` on the
/// map-data connection, 85 to 125 ms after the edit request, to the editor too (OBSERVED,
/// s1-gameplay-messages section 6). `chunk` is in blocks, a multiple of 16 on each axis.
#[must_use]
pub fn block_change(chunk: [i32; 3], cells: &[CellOverride]) -> RawMessage {
    let [x, y, z] = chunk;
    wire::MapdataBlockChange {
        chunk_x: unless_zero(x),
        chunk_y: unless_zero(y),
        chunk_z: unless_zero(z),
        overrides: override_lists(cells),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// Reads a [`block_change`] (for test clients): the chunk's corner and its cells.
#[must_use]
pub fn parse_block_change(message: &RawMessage) -> Option<([i32; 3], Vec<CellOverride>)> {
    let change = wire::MapdataBlockChange::from_raw(message).ok()?;
    let corner = [change.chunk_x, change.chunk_y, change.chunk_z].map(|v| v.unwrap_or(0));
    Some((corner, parse_override_lists(&change.overrides)?))
}

/// `WORLD_MAP_DATA`: the 256-tall column at (`x`, `z`), its zlib `kiwid` base `column`, and, when
/// given, the 16 chunks' overrides bottom first with field 5 set, as every column that carried
/// them did. `entry` writes field 4 = 1, the owner the official hub entry's columns carry: field 4
/// is the column's owner, an entity id, which the client applies when field 5 is set, and field 5
/// alone sets the owner to 0 (FACT, docs/research/protocol-map/mining.md section 2.3). troved's
/// own columns never carry it; tests use it to build entry columns like the captured ones.
#[must_use]
pub fn map_column(
    x: i32,
    z: i32,
    column: Bytes,
    overrides: Option<Vec<wire::MapdataChunkOverrides>>,
    entry: bool,
) -> RawMessage {
    let carries = overrides.is_some();
    wire::WorldMapData {
        x: unless_zero(x),
        z: unless_zero(z),
        column,
        overrides,
        entry_column: entry.then_some(1),
        unknown_5: carries.then_some(true),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// `MAPDATA_COLUMN_MANIFEST`: the (x, z) of the columns that follow, in the order they are sent,
/// once per map-data connection before the first `WORLD_MAP_DATA` (OBSERVED).
#[must_use]
pub fn column_manifest(columns: &[(i32, i32)]) -> RawMessage {
    wire::MapdataColumnManifest {
        columns: columns
            .iter()
            .map(|&(x, z)| wire::MapdataColumnRef {
                x: unless_zero(x),
                unknown_1: None,
                z: unless_zero(z),
                unknown_fields: Vec::new(),
            })
            .collect(),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// `MAPDATA_COLUMN_NOTICE {0: x, 1: z}`: the column at (`x`, `z`), 80 to 182 blocks from the player
/// (OBSERVED); INFERRED an unload.
#[must_use]
pub fn column_unload(x: i32, z: i32) -> RawMessage {
    wire::MapdataColumnNotice {
        x: unless_zero(x),
        z: unless_zero(z),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// `MAPDATA_BLOCK_DAMAGE` for the block at `pos`: a hit (positive `amount`) carries the block's
/// maximum health and the acting entity, a regrowth (negative, about 5 s after the last hit) neither;
/// field 5 is 1 in all of them (OBSERVED, s1-gameplay-messages section 6.2).
#[must_use]
pub fn block_damage(pos: [i32; 3], amount: i32, hit: Option<(u32, u64)>) -> RawMessage {
    let [x, y, z] = pos;
    wire::MapdataBlockDamage {
        x: unless_zero(x),
        y: unless_zero(y),
        z: unless_zero(z),
        amount: unless_zero(amount),
        max_health: hit.map(|(max, _)| max),
        unknown_5: Some(true),
        actor_entity_id: hit.map(|(_, actor)| actor),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// Component type of the quick-slot mode (`SetMode`, `SetQuickSlot`): field 1 is a `KQuickSlotMode`,
/// Adventure 0, Build 1, PVP 2, Discovery 3 (OBSERVED, s7-net-events section 10).
pub const QUICK_SLOT_COMPONENT: u64 = 0x5E;

/// The answer to `SetMode`: `WORLD_ENTITY_UPDATE {0: player, 1: 5e 03 10 <zigzag mode> 1e}`, field 1
/// the mode the player switched to (OBSERVED in 12 of 12, s7-net-events section 10, with the 0x84
/// hide mask that troved's `HideEquipmentSlot` answer already carries).
#[must_use]
pub fn build_mode_update(player: u64, mode: i64) -> RawMessage {
    let mut body = Writer::with_capacity(4);
    body.bytes(&[0x10]).zigzag(mode).bytes(&[OBJECT_END]);
    entity_update(player, &[component(QUICK_SLOT_COMPONENT, &body.into_vec())])
}

/// Component type of an entity's transform in entity blobs and `WORLD_ENTITY_UPDATE`: field 0 the
/// position (`0c 34`, three f32), field 1 the velocity (`1c 34`), field 6 the rotation (`6c 44`,
/// a quaternion), the body ending `1e` (OBSERVED, s1-gameplay-messages sections 3.2 and 12.3).
pub const TRANSFORM_COMPONENT: u64 = 0x2E;

/// The component's tags, read in the binfab grammar of docs/research/p4-content-formats.md §4.5:
/// field 0 (position) and field 1 (velocity), each a fixed array of three f32; and the end token.
const TRANSFORM_POSITION: [u8; 2] = [0x0c, 0x34];
const TRANSFORM_VELOCITY: [u8; 2] = [0x1c, 0x34];
const OBJECT_END: u8 = 0x1e;

/// Component type of a player's per-class data, whose field 2 is the active class, a zigzag
/// integer (OBSERVED: it equalled the class of every `SetClass` 0.1 to 0.16 s after it;
/// s1-gameplay-messages section 12.3).
pub const CLASS_COMPONENT: u64 = 0x14;

/// Field 2 as the official class components write it: token `20`, a type-0 scalar, which the
/// client reads as zigzag (OBSERVED in every 0x14 of S1's and s1b's strangers;
/// docs/research/showcase-profile-template.md section 7; s7-net-events section 3).
const CLASS_FIELD: u8 = 0x20;

/// The token troved wrote before it followed the official form, still read by the test parsers.
const OLD_CLASS_FIELD: u8 = 0x22;

/// A class component holding only the active class, `[uleb 0x14][uleb body length][20 <zigzag
/// class> 1e]`. INFERRED: the official component also holds the per-class vectors (fields 0 and
/// 1, and more after field 2), which troved has nothing to put in.
#[must_use]
pub fn class_component(class: i64) -> Vec<u8> {
    let mut body = Writer::with_capacity(12);
    body.bytes(&[CLASS_FIELD])
        .zigzag(class)
        .bytes(&[OBJECT_END]);
    let body = body.into_vec();
    let mut out = Writer::with_capacity(body.len() + 2);
    out.varint(CLASS_COMPONENT).length_delimited(&body);
    out.into_vec()
}

/// Reads the active class of a [`class_component`] (for test clients); `None` for any other
/// component.
#[must_use]
pub fn parse_class_component(bytes: &[u8]) -> Option<i64> {
    let mut reader = trove_codec::wire::Reader::new(bytes);
    if reader.read_varint().ok()? != CLASS_COMPONENT {
        return None;
    }
    let range = reader.read_length_delimited().ok()?;
    if range.end != bytes.len() {
        return None;
    }
    let mut body = trove_codec::wire::Reader::new(bytes.get(range)?);
    matches!(body.read_u8().ok()?, CLASS_FIELD | OLD_CLASS_FIELD).then_some(())?;
    let class = body.read_zigzag().ok()?;
    (body.read_u8().ok()? == OBJECT_END && body.is_empty()).then_some(class)
}

/// The components of an entity or an update, one at a time: `(type, the whole component)`.
fn components(mut bytes: &[u8]) -> impl Iterator<Item = (u64, &[u8])> {
    std::iter::from_fn(move || {
        let mut reader = trove_codec::wire::Reader::new(bytes);
        let kind = reader.read_varint().ok()?;
        let range = reader.read_length_delimited().ok()?;
        let (component, rest) = bytes.split_at_checked(range.end)?;
        bytes = rest;
        Some((kind, component))
    })
}

fn push_vec3(body: &mut Vec<u8>, tag: [u8; 2], values: [f32; 3]) {
    body.extend_from_slice(&tag);
    for value in values {
        body.extend_from_slice(&value.to_le_bytes());
    }
}

/// A transform component, `[uleb 0x2E][uleb body length][body]`, with the position and, when
/// given, the velocity and the facing (field 6, the quaternion of [`yaw_quaternion`], after the
/// velocity as in the mobs' 49-byte form). S1's position-only updates are 32 bytes, which this form
/// gives for a three-byte entity id (OBSERVED sizes; the body layout is read from them).
#[must_use]
pub fn transform_component(
    position: [f32; 3],
    velocity: Option<[f32; 3]>,
    yaw: Option<f32>,
) -> Vec<u8> {
    let mut body = Vec::with_capacity(47);
    push_vec3(&mut body, TRANSFORM_POSITION, position);
    if let Some(velocity) = velocity {
        push_vec3(&mut body, TRANSFORM_VELOCITY, velocity);
    }
    if let Some(yaw) = yaw {
        body.extend_from_slice(&TRANSFORM_ROTATION);
        for value in yaw_quaternion(yaw) {
            body.extend_from_slice(&value.to_le_bytes());
        }
    }
    body.push(OBJECT_END);
    let mut out = Writer::with_capacity(body.len() + 2);
    out.varint(TRANSFORM_COMPONENT).length_delimited(&body);
    out.into_vec()
}

/// The parts of a [`transform_component`]: position, velocity and the facing's quaternion.
type TransformParts = ([f32; 3], Option<[f32; 3]>, Option<[f32; 4]>);

/// Reads a [`transform_component`] in the order troved writes it; `None` for any other component.
fn transform_parts(bytes: &[u8]) -> Option<TransformParts> {
    let mut reader = trove_codec::wire::Reader::new(bytes);
    if reader.read_varint().ok()? != TRANSFORM_COMPONENT {
        return None;
    }
    let range = reader.read_length_delimited().ok()?;
    let body = bytes.get(range)?;
    let floats = |at: &[u8], n: usize| -> Option<Vec<f32>> {
        (0..n)
            .map(|i| {
                Some(f32::from_le_bytes(
                    at.get(i * 4..i * 4 + 4)?.try_into().ok()?,
                ))
            })
            .collect()
    };
    let rest = body.strip_prefix(&TRANSFORM_POSITION)?;
    let position = floats(rest, 3)?.try_into().ok()?;
    let mut rest = rest.get(12..)?;
    let mut velocity = None;
    if let Some(after) = rest.strip_prefix(&TRANSFORM_VELOCITY) {
        velocity = Some(floats(after, 3)?.try_into().ok()?);
        rest = after.get(12..)?;
    }
    let mut rotation = None;
    if let Some(after) = rest.strip_prefix(&TRANSFORM_ROTATION) {
        rotation = Some(floats(after, 4)?.try_into().ok()?);
        rest = after.get(16..)?;
    }
    (rest == [OBJECT_END]).then_some((position, velocity, rotation))
}

/// Reads the position and velocity of a [`transform_component`] (for test clients); `None` for
/// any other component.
#[must_use]
pub fn parse_transform_component(bytes: &[u8]) -> Option<([f32; 3], Option<[f32; 3]>)> {
    transform_parts(bytes).map(|(position, velocity, _)| (position, velocity))
}

/// The yaw of a [`transform_component`]'s facing, `2·atan2(qy, qw)` (for test clients); `None`
/// when it carries none.
#[must_use]
pub fn parse_transform_yaw(bytes: &[u8]) -> Option<f32> {
    let [_, qy, _, qw] = transform_parts(bytes)?.2?;
    Some(2.0 * qy.atan2(qw))
}

/// `WORLD_ENTITY_UPDATE {0: entity id, 1: transform component}`: how a client sees another
/// player move (OBSERVED, s1-gameplay-messages section 3.2). troved sends the position and
/// velocity of the mover's `MovementUpdate`, and its facing when given: S1's updates also carry a
/// rotation, which the real client's `MovementUpdate` does not (section 3.1), so troved takes it
/// from `SetInput`.
#[must_use]
pub fn transform_update(
    entity: u64,
    position: [f32; 3],
    velocity: Option<[f32; 3]>,
    yaw: Option<f32>,
) -> RawMessage {
    RawMessage {
        type_id: wire::WorldEntityUpdate::TYPE_ID,
        fields: vec![
            RawField::new(0, RawValue::Varint(entity)),
            RawField::bytes(1, transform_component(position, velocity, yaw)),
        ],
    }
}

/// Reads a [`transform_update`] (for test clients): the entity, its position and its velocity.
#[must_use]
pub fn parse_transform_update(message: &RawMessage) -> Option<(u64, [f32; 3], Option<[f32; 3]>)> {
    if message.type_id != wire::WorldEntityUpdate::TYPE_ID {
        return None;
    }
    let entity = message
        .field(0)
        .and_then(|field| field.value.as_int())
        .and_then(|value| u64::try_from(value).ok())?;
    let (position, velocity) = parse_transform_component(message.field(1)?.value.as_bytes()?)?;
    Some((entity, position, velocity))
}

/// The entity blob of a player as troved shows it to others:
/// `[0x00][zigzag id][uleb length of the rest][transform component][class component]`, the class
/// component left out for a class without a wire number.
///
/// The layout is OBSERVED for `WORLD_LOCAL_PLAYER_LOADED` field 2 and the entities of
/// `WORLD_PLAYER_FULL_DATA` (s1-gameplay-messages section 12.2). INFERRED: an entity holding only
/// its transform and active class. The official ones hold about 130 components; how the real
/// client takes one without them is S4's question once two real clients meet.
#[must_use]
pub fn player_entity(entity: u64, position: Position, yaw: f32, class: Option<i64>) -> Vec<u8> {
    let mut components = transform_component([position.x, position.y, position.z], None, Some(yaw));
    if let Some(class) = class {
        components.extend(class_component(class));
    }
    let mut out = Writer::with_capacity(components.len() + 12);
    out.bytes(&[0x00])
        .varint(zigzag_encode(i64::try_from(entity).unwrap_or(i64::MAX)))
        .length_delimited(&components);
    out.into_vec()
}

/// `data` as a zlib stream the way the official server writes `WORLD_PLAYER_FULL_DATA` field 1:
/// deflated at level 1 (header `78 01`), ending in a sync flush (`00 00 ff ff`), never finished
/// (OBSERVED, docs/research/s2b-s7a-login-anatomy.md section 5 and s1-gameplay-messages section
/// 12.1; the redacted goldens hold `78 9c` there because redaction compressed the streams again
/// after masking the names). A generic profile's entity is some 30 to 60 KB and deflates to a
/// fraction of that.
#[must_use]
pub fn zlib_unfinished(data: &[u8]) -> Vec<u8> {
    use flate2::{Compress, Compression, FlushCompress};
    let mut deflater = Compress::new(Compression::fast(), true);
    let mut out = Vec::with_capacity(data.len() / 2 + 64);
    loop {
        // Stored blocks grow data by 5 bytes in 65,535 at worst; the flush adds a few more.
        out.reserve(data.len() / 8 + 1024);
        let room = out.capacity() - out.len();
        let before = deflater.total_out();
        let rest = usize::try_from(deflater.total_in())
            .ok()
            .and_then(|taken| data.get(taken..))
            .unwrap_or_default();
        if deflater
            .compress_vec(rest, &mut out, FlushCompress::Sync)
            .is_err()
        {
            // miniz_oxide does not fail on a fresh stream with room to write; were it to, the
            // stream so far stays as it is, and an inflater reads it up to there.
            return out;
        }
        let made = usize::try_from(deflater.total_out() - before).unwrap_or(usize::MAX);
        // The flush is complete once every byte is taken and the output did not fill up.
        if u64::try_from(data.len()).ok() == Some(deflater.total_in()) && made < room {
            return out;
        }
    }
}

/// Most bytes [`read_zlib_unfinished`] inflates: 16 MiB, far above any player entity (the
/// official others' entities are under 200 KB, the own entity about 500 KB).
pub const MAX_PLAYER_ENTITY: usize = 16 << 20;

/// Reads back a zlib stream that may be unfinished, as [`zlib_unfinished`] writes it (for test
/// clients); `None` for a broken stream, input left over, or more than [`MAX_PLAYER_ENTITY`]
/// bytes.
#[must_use]
pub fn read_zlib_unfinished(stream: &[u8]) -> Option<Vec<u8>> {
    use flate2::{Decompress, FlushDecompress, Status};
    if stream.len() < 2 {
        // Not even a zlib header.
        return None;
    }
    let mut inflater = Decompress::new(true);
    let mut out = Vec::with_capacity(stream.len().saturating_mul(4).min(MAX_PLAYER_ENTITY));
    loop {
        if out.len() == out.capacity() {
            let room = MAX_PLAYER_ENTITY
                .checked_sub(out.len())
                .filter(|room| *room > 0)?;
            out.reserve_exact(room.min(out.len().max(64 * 1024)));
        }
        let taken = usize::try_from(inflater.total_in()).ok()?;
        let before = (inflater.total_in(), inflater.total_out());
        let status = inflater
            .decompress_vec(stream.get(taken..)?, &mut out, FlushDecompress::Sync)
            .ok()?;
        if status == Status::StreamEnd {
            return Some(out);
        }
        if (inflater.total_in(), inflater.total_out()) == before {
            let read = usize::try_from(inflater.total_in()).ok()?;
            return (read == stream.len()).then_some(out);
        }
    }
}

/// `WORLD_PLAYER_FULL_DATA {0: entity id, 1: zlib of the entity}`: another player is present,
/// shown as troved's minimal entity ([`player_entity`]) when there is no generic profile to show
/// it with ([`player_full_data_of`]).
///
/// OBSERVED: players arrive this way, one per flag-0 frame, never as a `WORLD_SPAWN_ENTITY`
/// (s1-gameplay-messages section 5). The minimal entity is INFERRED.
#[must_use]
pub fn player_full_data(
    entity: u64,
    position: Position,
    yaw: f32,
    class: Option<i64>,
) -> RawMessage {
    player_full_data_of(entity, &player_entity(entity, position, yaw, class))
}

/// `WORLD_PLAYER_FULL_DATA {0: entity id, 1: zlib of blob}`, the entity in the framing of
/// [`player_entity`]: the others' view of the generic profile
/// ([`crate::world::content::OtherView::render`]), with the 130 components the official entities
/// had (OBSERVED form, s1-gameplay-messages sections 5 and 12; the content INFERRED,
/// docs/research/showcase-profile-template.md section 7). [`zlib_unfinished`] compresses it.
#[must_use]
pub fn player_full_data_of(entity: u64, blob: &[u8]) -> RawMessage {
    RawMessage {
        type_id: wire::WorldPlayerFullData::TYPE_ID,
        fields: vec![
            RawField::uint(0, entity),
            RawField::bytes(1, zlib_unfinished(blob)),
        ],
    }
}

/// Another player as a [`player_full_data`] message shows it. Its name is left out, so that what
/// a test client reports never carries one; tests read it from the entity themselves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShownPlayer {
    /// Its entity id.
    pub entity: u64,
    /// Where it stands, when the entity holds a transform.
    pub position: Option<[f32; 3]>,
    /// Its facing, `2·atan2(qy, qw)` of the transform's field 6, when the entity holds one.
    pub yaw: Option<f32>,
    /// Its class's wire number, when the entity carries one.
    pub class: Option<i64>,
}

/// Reads a [`player_full_data`] or [`player_full_data_of`] message (for test clients). The
/// components are read in the binfab grammar, so the minimal entity and the generic profile's
/// both read.
#[must_use]
pub fn parse_player_full_data(message: &RawMessage) -> Option<ShownPlayer> {
    if message.type_id != wire::WorldPlayerFullData::TYPE_ID {
        return None;
    }
    let entity = message
        .field(0)
        .and_then(|field| field.value.as_int())
        .and_then(|value| u64::try_from(value).ok())?;
    let mut shown = ShownPlayer {
        entity,
        position: None,
        yaw: None,
        class: None,
    };
    let Some(blob) = message
        .field(1)
        .and_then(|field| field.value.as_bytes())
        .and_then(|stream| read_zlib_unfinished(stream))
    else {
        return Some(shown);
    };
    let Ok(parsed) = trove_content::binfab::parse_entity(&blob) else {
        return Some(shown);
    };
    for (kind, body) in &parsed.components {
        let doc = trove_content::binfab::parse_sections(body);
        let Some(root) = doc.root() else { continue };
        match *kind {
            TRANSFORM_COMPONENT => {
                let floats = |number| -> Option<Vec<f32>> {
                    root.items(number)?.iter().map(|v| v.as_f32()).collect()
                };
                shown.position = floats(0).and_then(|v| v.try_into().ok());
                shown.yaw = floats(6)
                    .filter(|q| q.len() == 4)
                    .map(|q| 2.0 * q[1].atan2(q[3]));
            }
            CLASS_COMPONENT => shown.class = root.get(2).and_then(active_class_value),
            _ => {}
        }
    }
    Some(shown)
}

/// The active class in a class component's field 2, a zigzag integer: written `20 <zigzag>` in
/// the official component (OBSERVED in every own and stranger's 0x14 of S1 and s1b) and
/// `22 <zigzag>` by [`class_component`].
fn active_class_value(value: &trove_content::binfab::Value<'_>) -> Option<i64> {
    match value {
        trove_content::binfab::Value::Signed(class) => Some(*class),
        other => other.as_zigzag(),
    }
}

/// `WORLD_ENTITY_UPDATE {0: entity id, 1: class component}`: how the other players learn of a
/// class switch. OBSERVED: the official server tells them only through an update of the player's
/// entity whose component 0x14 sets the active class (s1-gameplay-messages sections 4.3 and
/// 12.3); its updates are 10 to 40 KB and also carry the new class's abilities, which troved
/// cannot build (INFERRED: an update of the class alone).
#[must_use]
pub fn class_update(entity: u64, class: i64) -> RawMessage {
    RawMessage {
        type_id: wire::WorldEntityUpdate::TYPE_ID,
        fields: vec![
            RawField::new(0, RawValue::Varint(entity)),
            RawField::bytes(1, class_component(class)),
        ],
    }
}

/// Reads a [`class_update`] (for test clients): the entity and its class, from the class
/// component among the update's components, in either form [`parse_player_full_data`] reads (a
/// generic profile's update carries the ability bar before it).
#[must_use]
pub fn parse_class_update(message: &RawMessage) -> Option<(u64, i64)> {
    if message.type_id != wire::WorldEntityUpdate::TYPE_ID {
        return None;
    }
    let entity = message
        .field(0)
        .and_then(|field| field.value.as_int())
        .and_then(|value| u64::try_from(value).ok())?;
    let (_, component) = components(message.field(1)?.value.as_bytes()?)
        .find(|(kind, _)| *kind == CLASS_COMPONENT)?;
    let mut reader = trove_codec::wire::Reader::new(component);
    reader.read_varint().ok()?;
    let body = component.get(reader.read_length_delimited().ok()?)?;
    let doc = trove_content::binfab::parse_sections(body);
    Some((entity, doc.root()?.get(2).and_then(active_class_value)?))
}

/// `WORLD_PLAYER_REMOVED {0: entity id}` (0x0AA401B5): a player left. OBSERVED: it named a
/// player of an earlier `WORLD_PLAYER_FULL_DATA` in 104 of 104 cases (s1-gameplay-messages
/// section 5).
#[must_use]
pub fn player_removed(entity: u64) -> RawMessage {
    wire::WorldPlayerRemoved {
        entity_id: Some(entity),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// Reads a [`player_removed`] message (for test clients).
#[must_use]
pub fn parse_player_removed(message: &RawMessage) -> Option<u64> {
    if message.type_id != wire::WorldPlayerRemoved::TYPE_ID {
        return None;
    }
    wire::WorldPlayerRemoved::from_raw(message).ok()?.entity_id
}

/// Asset path of the hub's hostile mob, and of the cave spider: both born in form A in S1, with
/// override lists that differ only in the biome tag (docs/research/s7-spawn-and-chat.md section
/// 5.4).
pub const FAE: &str = "npc/fae_shadow_mwarrior";
/// See [`FAE`].
pub const SPIDER: &str = "npc/spider_brown";

/// A mob an admin's `!spawn <name>` can place: the name the command takes, the asset path its
/// `WORLD_SPAWN_ENTITY` names (field 2, the client's prefab `prefabs/<path>.binfab`), and the
/// asset paths of the captured births whose override list it borrows, in order of preference
/// ([`crate::SpawnTemplates`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mob {
    /// The name `!spawn` takes: lower-case ASCII letters, digits and `_`.
    pub name: &'static str,
    /// `WORLD_SPAWN_ENTITY` field 2.
    pub asset_path: &'static str,
    /// The templates it may borrow, by asset path.
    pub templates: &'static [&'static str],
}

/// Every mob `!spawn` knows, in the order `!help` lists them.
///
/// `fae` and `spider` are S1's own births, the controls. The others are prefabs that no client file
/// names and that never spawned in the captures (docs/research/s7-mob-assets.md section 4); they
/// share the spider's 26-component layout, so they borrow the hub fae's override list (the hub's
/// biome tag), or the spider's, with only field 2 changed (INFERRED, sections 5.3 and 5.4 of the
/// two notes). `trex` names an ability and an animation the client lacks (mob-assets section 4).
#[must_use]
pub fn mobs() -> &'static [Mob] {
    const BORROWED: &[&str] = &[FAE, SPIDER];
    const MOBS: &[Mob] = &[
        Mob {
            name: "fae",
            asset_path: FAE,
            templates: &[FAE],
        },
        Mob {
            name: "spider",
            asset_path: SPIDER,
            templates: &[SPIDER],
        },
        Mob {
            name: "tortoise",
            asset_path: "npc/tortoise_giant",
            templates: BORROWED,
        },
        Mob {
            name: "tortoise_small",
            asset_path: "npc/tortoise_small",
            templates: BORROWED,
        },
        Mob {
            name: "hoppet",
            asset_path: "npc/hoppet_greybox",
            templates: BORROWED,
        },
        Mob {
            name: "howlug",
            asset_path: "npc/howlug_greybox",
            templates: BORROWED,
        },
        Mob {
            name: "trex",
            asset_path: "npc/trex_dev",
            templates: BORROWED,
        },
    ];
    MOBS
}

/// The mob of [`mobs`] named `name` (exactly), if any.
#[must_use]
pub fn mob(name: &str) -> Option<&'static Mob> {
    mobs().iter().find(|mob| mob.name == name)
}

/// The origin of the 16-block cell holding `position`, `floor(v / 16) * 16` on each axis: what
/// `WORLD_SPAWN_ENTITY` fields 3 to 5 and `WORLD_ENTITY_POSITION` fields 1 to 3 carry (OBSERVED
/// in 97 of 97 mob births, docs/research/s7-spawn-and-chat.md section 3.1). Saturates at the `i32`
/// range.
#[must_use]
pub fn cell_origin(position: [f32; 3]) -> [i32; 3] {
    // `as` saturates (and takes NaN to 0); positions in a world are far inside the range.
    position.map(|value| ((f64::from(value) / 16.0).floor() * 16.0) as i32)
}

/// The cell coordinates as fields `first` to `first + 2`, each left out when 0, as the official
/// encoder does (OBSERVED, s7-spawn-and-chat section 3.1).
fn cell_fields(first: u32, position: [f32; 3]) -> impl Iterator<Item = RawField> {
    cell_origin(position)
        .into_iter()
        .zip(first..)
        .filter(|(value, _)| *value != 0)
        .map(|(value, num)| RawField::int(num, i64::from(value)))
}

/// How long after a mob's birth its activation update goes out: S1's came 0.039 s after in the
/// median, always in the next frame (OBSERVED, docs/research/s7-spawn-and-chat.md section 4.1).
pub const ACTIVATION_DELAY: Duration = Duration::from_millis(40);

/// `WORLD_SPAWN_ENTITY {0: entity id, 1: override list, 2: asset path, 3/4/5: cell origin}`: a mob
/// comes into being from the client's own prefab `prefabs/<asset path>.binfab` with `overrides`
/// applied, the form-A spawn every new entity of S1 got (OBSERVED, docs/research/s7-spawn-and-chat.md
/// sections 2.1, 3.1 and 5.2). Field 0 travels as a wire-3 varint, as in every official spawn;
/// `position` gives the cell.
#[must_use]
pub fn object_spawn(
    entity: u64,
    asset_path: &str,
    overrides: Vec<u8>,
    position: [f32; 3],
) -> RawMessage {
    let mut fields = vec![
        RawField::new(0, RawValue::Varint(entity)),
        RawField::bytes(1, overrides),
        RawField::text(2, asset_path),
    ];
    fields.extend(cell_fields(3, position));
    RawMessage {
        type_id: wire::WorldSpawnEntity::TYPE_ID,
        fields,
    }
}

/// `WORLD_ENTITY_UPDATE {0: entity id, 1: activation}`: what followed 77 of S1's 97 mob births
/// about 40 ms later ([`ACTIVATION_DELAY`]), the components 0x58, 0x26, 0x0E and 0x76 that make the
/// mob active (OBSERVED, s7-spawn-and-chat section 4.1).
#[must_use]
pub fn object_activation(entity: u64, activation: Vec<u8>) -> RawMessage {
    RawMessage {
        type_id: wire::WorldEntityUpdate::TYPE_ID,
        fields: vec![
            RawField::new(0, RawValue::Varint(entity)),
            RawField::bytes(1, activation),
        ],
    }
}

/// A mob as an [`object_spawn`] message shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct ShownObject {
    /// Its entity id.
    pub entity: u64,
    /// `WORLD_SPAWN_ENTITY` field 2.
    pub asset_path: Option<String>,
    /// The cell origin of fields 3 to 5, an absent field as 0.
    pub cell: [i32; 3],
    /// Where it stands: the position at the start of the override list's transform, if it has one.
    pub position: Option<[f32; 3]>,
    /// The yaw of the transform's facing, `2·atan2(qy, qw)`, when it carries one (a placed
    /// object's turn, [`placed_object_spawn`]).
    pub yaw: Option<f32>,
    /// The override list's length.
    pub overrides: usize,
}

/// Reads an [`object_spawn`] message (for test clients).
#[must_use]
pub fn parse_object_spawn(message: &RawMessage) -> Option<ShownObject> {
    if message.type_id != wire::WorldSpawnEntity::TYPE_ID {
        return None;
    }
    let spawn = wire::WorldSpawnEntity::from_raw(message).ok()?;
    let transform = components(&spawn.entity).find(|(kind, _)| *kind == TRANSFORM_COMPONENT);
    let yaw = transform.and_then(|(_, component)| parse_transform_yaw(component));
    let position = transform.and_then(|(_, component)| {
        let mut reader = trove_codec::wire::Reader::new(component);
        reader.read_varint().ok()?;
        let body = component.get(reader.read_length_delimited().ok()?)?;
        let at = body.strip_prefix(&TRANSFORM_POSITION)?;
        let float = |i: usize| Some(f32::from_le_bytes(at.get(i..i + 4)?.try_into().ok()?));
        Some([float(0)?, float(4)?, float(8)?])
    });
    Some(ShownObject {
        entity: spawn.entity_id?,
        asset_path: spawn.asset_path,
        cell: [spawn.cell_x, spawn.cell_y, spawn.cell_z].map(|value| value.unwrap_or(0)),
        position,
        yaw,
        overrides: spawn.entity.len(),
    })
}

/// Reads an [`object_activation`] message (for test clients): the entity and the activation's
/// length; `None` for an update whose field 1 does not hold exactly the components 0x58, 0x26,
/// 0x0E and 0x76.
#[must_use]
pub fn parse_object_activation(message: &RawMessage) -> Option<(u64, usize)> {
    if message.type_id != wire::WorldEntityUpdate::TYPE_ID {
        return None;
    }
    let entity = message
        .field(0)
        .and_then(|field| field.value.as_int())
        .and_then(|value| u64::try_from(value).ok())?;
    let blob = message.field(1)?.value.as_bytes()?;
    let kinds: Vec<u64> = components(blob).map(|(kind, _)| kind).collect();
    let framed: usize = components(blob).map(|(_, component)| component.len()).sum();
    (kinds == [0x58, 0x26, 0x0E, 0x76] && framed == blob.len()).then_some((entity, blob.len()))
}

/// `WORLD_ENTITY_POSITION {0: entity id, 1/2/3: cell origin}`: a mob of [`object_spawn`] at
/// `position` goes away (an admin's `!despawn`). OBSERVED: the last message about a mob, after its
/// death or when it leaves view, with the spawn's cell for a mob that never moved, 14 to 22 bytes
/// (docs/research/s7-spawn-and-chat.md section 4.3). INFERRED: the client drops the mob's ability
/// entities with it.
#[must_use]
pub fn object_despawn(entity: u64, position: [f32; 3]) -> RawMessage {
    let mut fields = vec![RawField::new(0, RawValue::Varint(entity))];
    fields.extend(cell_fields(1, position));
    RawMessage {
        type_id: wire::WorldEntityPosition::TYPE_ID,
        fields,
    }
}

/// Where a placed object on the block cell `cell` stands: the centre of the cell's floor, as the
/// official server put a crafting station placed on a cell (OBSERVED once in S1, 0.209 s after its
/// `SetPlacement`: the cell plus (0.5, 0, 0.5); docs/research/s9-map-columns.md section 14).
#[must_use]
pub fn placed_object_position(cell: [i32; 3]) -> [f32; 3] {
    // Cells lie in the world's bounds, far inside the range an f32 holds exactly.
    let [x, y, z] = cell.map(f64::from);
    [(x + 0.5) as f32, y as f32, (z + 0.5) as f32]
}

/// The yaw of a placed object turned `rotation` quarter turns: a quarter turn is −90° about the
/// vertical axis, written as 270° (INFERRED from the one OBSERVED pair, S1: `SetPlacement`'s
/// fourth parameter 1 and the spawn's quaternion (0, 0.707, 0, −0.707), which [`yaw_quaternion`]
/// gives for 3π/2; docs/research/s9-map-columns.md section 14).
#[must_use]
pub fn placed_object_yaw(rotation: u8) -> f32 {
    let quarters = f32::from(rotation % 4);
    (-quarters * std::f32::consts::FRAC_PI_2).rem_euclid(std::f32::consts::TAU)
}

/// `WORLD_SPAWN_ENTITY {0: entity id, 1: transform, 2: path, 3/4/5: cell origin}`: a placed object
/// (a decoration, a crafting station) spawned from the client's own prefab `prefabs/<path>.binfab`
/// with a transform alone, the form-A spawn of S1's 273 placeables (OBSERVED: 271 carried only the
/// transform; docs/research/s7-spawn-and-chat.md section 5.5 and docs/research/s9-map-columns.md
/// section 14). With field 2 the client builds that prefab, whose own entity kind it keeps, and
/// reads field 1 over it as a bare component list (FACT, docs/research/protocol-map/entities.md
/// section 8), so no kind byte travels. It stands on `cell` ([`placed_object_position`]) turned
/// `rotation` quarter turns ([`placed_object_yaw`]); an unturned object carries no facing.
#[must_use]
pub fn placed_object_spawn(entity: u64, path: &str, cell: [i32; 3], rotation: u8) -> RawMessage {
    let position = placed_object_position(cell);
    let yaw = (!rotation.is_multiple_of(4)).then(|| placed_object_yaw(rotation));
    object_spawn(
        entity,
        path,
        transform_component(position, None, yaw),
        position,
    )
}

/// Reads an [`object_despawn`] message (for test clients): its entity.
#[must_use]
pub fn parse_object_despawn(message: &RawMessage) -> Option<u64> {
    if message.type_id != wire::WorldEntityPosition::TYPE_ID {
        return None;
    }
    wire::WorldEntityPosition::from_raw(message).ok()?.entity_id
}

/// A `WORLD_NET_EVENT {0: actor, 1: params, 2: name, 4: constant}` from the server, the actor
/// as a wire-3 varint whatever its value (the only form P1 reads there, section 3.2).
#[must_use]
pub fn net_event_message(actor: u64, name: &str, params: &[Param], constant: u32) -> RawMessage {
    let event = wire::WorldNetEvent {
        entity_id: actor,
        params: Blob::new("NetEventParams", net_event::encode_params(params)),
        event_name: name.to_owned(),
        event_constant: Some(constant),
        unknown_fields: Vec::new(),
    };
    let mut message = event.to_raw();
    for field in &mut message.fields {
        if field.num == 0 {
            *field = RawField::new(0, RawValue::Varint(actor));
        }
    }
    message
}

/// `Confirm`, the server's answer to each `MovementUpdate`, to the mover only:
/// `WORLD_NET_EVENT {0: mover, 1: (f64 time), 2: "Confirm", 4: 28}`, repeating the
/// `MovementUpdate`'s time (OBSERVED: all 11,561 of S1, 35 bytes each; s1-gameplay-messages
/// section 3.1).
#[must_use]
pub fn confirm_event(mover: u64, time: f64) -> RawMessage {
    net_event_message(
        mover,
        net_event::CONFIRM,
        &[Param::F64(time)],
        net_event::MOVEMENT_CONSTANT,
    )
}

/// The server's answer to a class switch, to the switcher only, all on its own entity with field
/// 4 = 10: `PlayInitSound(int class)`, `OnClassChangeComplete()`, `OnSubclassChangeComplete(int
/// 0)` (OBSERVED: 90 to 160 ms after each `SetClass`, 34, 40 and 45 bytes; s1-gameplay-messages
/// section 4.3). The official server also sends the switcher an update of its entity with the new
/// class's abilities, which troved cannot build; the other players get a [`class_update`].
#[must_use]
pub fn class_switch_reply(entity: u64, class: i64) -> Vec<RawMessage> {
    let constant = net_event::SET_CLASS_CONSTANT;
    vec![
        net_event_message(
            entity,
            net_event::PLAY_INIT_SOUND,
            &[Param::Int(class)],
            constant,
        ),
        net_event_message(entity, net_event::ON_CLASS_CHANGE_COMPLETE, &[], constant),
        net_event_message(
            entity,
            net_event::ON_SUBCLASS_CHANGE_COMPLETE,
            &[Param::Int(0)],
            constant,
        ),
    ]
}

/// `WORLD_LOCAL_PLAYER_LOADED` naming the player's own entity: field 0 as a non-zero wire-3
/// varint, the only form P1 accepts (section 3.2). The official message also carries the whole
/// own entity in field 2 (about 500 KB, the player's profile; s1-gameplay-messages section 12),
/// which entry content may add.
#[must_use]
pub fn local_player_loaded(entity_id: u64) -> RawMessage {
    wire::WorldLocalPlayerLoaded {
        entity_id,
        own_entity: None,
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// The client-side half of [`local_player_loaded`] (for test clients).
#[must_use]
pub fn parse_local_player_loaded(message: &RawMessage) -> Option<u64> {
    wire::WorldLocalPlayerLoaded::from_raw(message)
        .ok()
        .map(|loaded| loaded.entity_id)
}

/// Re-exported generated types of the schema set this build implements, so tests and tools use
/// the same ids as troved.
pub use trove_codec::generated::p1_103_455 as messages;

/// The schema set whose generated types troved is written against. A profile naming another
/// set is refused at startup: supporting it needs new generated types and a review of this
/// module.
pub const SCHEMA_SET: &str = "p1-103-455";

// ===== Game actions =============================================================================
//
// What troved sends when a player acts in game, to the player and to the others
// (docs/research/s7-net-events.md for the wire forms, sections 5 to 8 and 15;
// docs/research/s7-action-content.md for the game data behind them). `crate::world::actions`
// decides when each goes out, and its module docs list what answers what.
//
// Every event is `WORLD_NET_EVENT {0: actor (wire 3), 1: params, 2: name, 4: component id}`, where
// field 4 is the id of the actor's component that handles the event, the component's type halved,
// and is left out when the event acts on the entity itself (OBSERVED, s7-net-events section 3.2).
// A component delta travels in `WORLD_ENTITY_UPDATE {0: entity, 1: components}`, each component
// `[uleb type][uleb body length][body ending 1e]` in the binfab grammar, a field missing from a
// delta being unchanged (OBSERVED, section 3.3). The tests of these builders are in
// `crate::world::actions`.

/// A server net event with field 4 = `component`, the field left out when it is 0, as the official
/// encoder leaves out every zero (OBSERVED, s7-net-events section 3.2).
fn action_event(actor: u64, name: &str, params: &[Param], component: u32) -> RawMessage {
    let mut message = net_event_message(actor, name, params, component);
    if component == 0 {
        message.fields.retain(|field| field.num != 4);
    }
    message
}

/// The answer to the client's world `Ping (f64 client time, f64 0.0)`: `{0: own, 1: (f64 client
/// time, f64 world time), 2: "Ping", 4: 84}`, 41 B with a three-byte entity id, which the client
/// closes with `FinishPing`.
///
/// OBSERVED form, one answer per ping about 109 ms after it (s7-net-events section 5.1). The
/// official first value is the client's time minus 15 to 22 ms, for a reason UNKNOWN; troved
/// echoes the client's time and answers at once (INFERRED, section 15 item 2). The second value is
/// the world clock of the player's instance (`crate::world::actions`); the official one runs at
/// the same rate on an epoch the capture cannot tell.
#[must_use]
pub fn ping_answer(own: u64, client_time: f64, world_time: f64) -> RawMessage {
    action_event(
        own,
        net_event::PING,
        &[Param::F64(client_time), Param::F64(world_time)],
        net_event::PING_COMPONENT,
    )
}

/// The actor of `ReceiveWorldTimeSynchronization`: entity 12, the world service the official
/// `WORLD_SERVICE_STATE` names `worldhealthservice` (OBSERVED, s7-net-events section 5.2). The
/// captured entry content spawns it; with the minimal content no such entity exists.
pub const WORLD_SERVICE_ENTITY: u64 = 12;

/// How often the world clock is sent again: every 60.0 s (OBSERVED, p10 59.98 s, p90 61.51 s;
/// s7-net-events section 5.2). The default of `timeouts.world_time_sync`.
pub const WORLD_TIME_SYNC_PERIOD: Duration = Duration::from_secs(60);

/// `ReceiveWorldTimeSynchronization {0: 12, 1: (f64 world seconds), 4: 359}`, 58 B: the world
/// clock that `MovementUpdate` and `Confirm` carry (OBSERVED, s7-net-events section 5.2).
#[must_use]
pub fn world_time_sync(world_time: f64) -> RawMessage {
    action_event(
        WORLD_SERVICE_ENTITY,
        net_event::RECEIVE_WORLD_TIME_SYNCHRONIZATION,
        &[Param::F64(world_time)],
        net_event::WORLD_TIME_COMPONENT,
    )
}

/// The conveyance component: field 1 the conveyance's collectable slot, field 2 its kind, both
/// zigzag scalars (OBSERVED, s7-net-events section 8; `SetClientMounted` field 4 is its id, 81).
pub const CONVEYANCE_COMPONENT: u64 = 0xA2;

/// The equipment component, whose field 2 is a vector of 53 integers, element 0 the mask of the
/// reasons the held equipment is hidden (OBSERVED, s7-net-events section 8;
/// `HideEquipmentSlot` field 4 is its id, 66).
pub const EQUIPMENT_COMPONENT: u64 = 0x84;

/// Conveyance kind of a player on foot: -1 (`20 01`, OBSERVED).
pub const ON_FOOT: i64 = -1;

/// Conveyance kind while gliding on wings: 2 (`20 04`, OBSERVED); the exe's conveyance enum is
/// `Mount` 0, `Cart` 1, `Wings` 2, `Boat` 3 (s7-action-content section 2.5).
pub const WINGS_KIND: i64 = 2;

/// The wings' collectable slot, 13 (OBSERVED: `SetClientMounted (2, 13)`; `Wings` in the
/// equipment-slot enum).
pub const WINGS_SLOT: i64 = 13;

/// The `HideEquipmentSlot` reason a conveyance gives: 1 (OBSERVED in 51 of 51 with a conveyance;
/// build mode gives 8).
pub const CONVEYANCE_HIDE_REASON: i64 = 1;

/// The conveyance kind a collectable slot of `SetClientMounted` stands for: slot 12 (`Mount`) is
/// kind 0, slot 22 (`Cart`, the magrider) kind 1, slot 13 (`Wings`) kind 2 (OBSERVED pairs,
/// s7-net-events section 8). `None` for a slot S1 did not show (boats and sails among them).
#[must_use]
pub fn conveyance_kind(slot: i64) -> Option<i64> {
    match slot {
        12 => Some(0),
        22 => Some(1),
        WINGS_SLOT => Some(WINGS_KIND),
        _ => None,
    }
}

/// Field 1 and field 2 of the conveyance component as zigzag scalars (p4 §4.5 tokens
/// `(field << 4) | 0`); field 2 of the equipment component as a vector, `be 02`, of 53 type-0
/// elements, `d0 06`, with the index token of element 0, `04`, and the vector's end, `08`.
const CONVEYANCE_SLOT_FIELD: u8 = 0x10;
const CONVEYANCE_KIND_FIELD: u8 = 0x20;
const HIDE_MASK_VECTOR: [u8; 5] = [0xbe, 0x02, 0xd0, 0x06, 0x04];
const VECTOR_END: u8 = 0x08;

/// A component framed for `WORLD_ENTITY_UPDATE` ([`entity_update`]): `[uleb type][uleb body
/// length][body]`.
#[must_use]
pub fn component_bytes(kind: u64, body: &[u8]) -> Vec<u8> {
    component(kind, body)
}

/// `[uleb type][uleb body length][body]`.
fn component(kind: u64, body: &[u8]) -> Vec<u8> {
    let mut out = Writer::with_capacity(body.len() + 4);
    out.varint(kind).length_delimited(body);
    out.into_vec()
}

/// A delta of the conveyance component: `a2 01 <len> [10 <zigzag slot>] 20 <zigzag kind> 1e`.
/// The official server put the slot in the updates other players got when the kind changed to a
/// conveyance, never in the rider's own (OBSERVED, s7-net-events section 8).
#[must_use]
pub fn conveyance_component(kind: i64, slot: Option<i64>) -> Vec<u8> {
    let mut body = Writer::with_capacity(8);
    if let Some(slot) = slot {
        body.bytes(&[CONVEYANCE_SLOT_FIELD]).zigzag(slot);
    }
    body.bytes(&[CONVEYANCE_KIND_FIELD])
        .zigzag(kind)
        .bytes(&[OBJECT_END]);
    component(CONVEYANCE_COMPONENT, &body.into_vec())
}

/// A delta of the equipment component setting the hide mask, the OR of the active
/// `HideEquipmentSlot` reasons: `84 01 <len> be 02 d0 06 04 <zigzag mask> 08 1e` (OBSERVED form:
/// 1 with a conveyance, `04 02`; 8 in build mode, `04 10`; both, `04 12`).
#[must_use]
pub fn hide_mask_component(mask: i64) -> Vec<u8> {
    let mut body = Writer::with_capacity(10);
    body.bytes(&HIDE_MASK_VECTOR)
        .zigzag(mask)
        .bytes(&[VECTOR_END, OBJECT_END]);
    component(EQUIPMENT_COMPONENT, &body.into_vec())
}

/// `WORLD_ENTITY_UPDATE {0: entity, 1: the components one after the other}`, each framed
/// `[uleb type][uleb length][body]` (OBSERVED, s1-gameplay-messages section 3.2).
#[must_use]
pub fn entity_update(entity: u64, components: &[Vec<u8>]) -> RawMessage {
    RawMessage {
        type_id: wire::WorldEntityUpdate::TYPE_ID,
        fields: vec![
            RawField::new(0, RawValue::Varint(entity)),
            RawField::bytes(1, components.concat()),
        ],
    }
}

/// The answer to a conveyance change (`SetClientMounted`, and the wing events while gliding):
/// `WORLD_ENTITY_UPDATE {0: rider, 1: <0xA2> <0x84>}`, to the rider without the slot and to the
/// other players with it (OBSERVED: 88 to 162 ms after the request, the same set to the others;
/// s7-net-events sections 8 and 15 item 1). The official answer also changes 0x50 (the weapon's
/// attachment), 0x102 (the mount's harvesting ability), 0x0E (speed) and sometimes 0x194; their
/// forms come from the player's own entity, which troved does not build (INFERRED: the conveyance
/// shows without them; UNKNOWN whether the client waits for them).
#[must_use]
pub fn conveyance_update(rider: u64, kind: i64, slot: Option<i64>, hide_mask: i64) -> RawMessage {
    entity_update(
        rider,
        &[
            conveyance_component(kind, slot),
            hide_mask_component(hide_mask),
        ],
    )
}

/// The answer to `HideEquipmentSlot`: `WORLD_ENTITY_UPDATE {0: player, 1: <0x84>}`, to the player
/// and the others (OBSERVED, s7-net-events section 15 item 1).
#[must_use]
pub fn hide_mask_update(player: u64, hide_mask: i64) -> RawMessage {
    entity_update(player, &[hide_mask_component(hide_mask)])
}

/// What a test client reads of a [`conveyance_update`] or [`hide_mask_update`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionUpdate {
    /// The entity updated.
    pub entity: u64,
    /// The conveyance component's kind and slot, when the update carries it.
    pub conveyance: Option<(i64, Option<i64>)>,
    /// The equipment component's hide mask, when the update carries it.
    pub hide_mask: Option<i64>,
}

/// Reads a [`conveyance_update`] or [`hide_mask_update`] (for test clients); `None` for any other
/// message or component.
#[must_use]
pub fn parse_action_update(message: &RawMessage) -> Option<ActionUpdate> {
    if message.type_id != wire::WorldEntityUpdate::TYPE_ID {
        return None;
    }
    let entity = message
        .field(0)
        .and_then(|field| field.value.as_int())
        .and_then(|value| u64::try_from(value).ok())?;
    let mut update = ActionUpdate {
        entity,
        conveyance: None,
        hide_mask: None,
    };
    let bytes = message.field(1)?.value.as_bytes()?;
    let mut seen = 0;
    for (kind, whole) in components(bytes) {
        let mut reader = trove_codec::wire::Reader::new(whole);
        reader.read_varint().ok()?;
        let range = reader.read_length_delimited().ok()?;
        let mut body = trove_codec::wire::Reader::new(whole.get(range)?);
        seen += whole.len();
        match kind {
            CONVEYANCE_COMPONENT => {
                let mut token = body.read_u8().ok()?;
                let mut slot = None;
                if token == CONVEYANCE_SLOT_FIELD {
                    slot = Some(body.read_zigzag().ok()?);
                    token = body.read_u8().ok()?;
                }
                (token == CONVEYANCE_KIND_FIELD).then_some(())?;
                let kind = body.read_zigzag().ok()?;
                (body.read_u8().ok()? == OBJECT_END && body.is_empty()).then_some(())?;
                update.conveyance = Some((kind, slot));
            }
            EQUIPMENT_COMPONENT => {
                (body.read_slice(HIDE_MASK_VECTOR.len()).ok()? == HIDE_MASK_VECTOR).then_some(())?;
                let mask = body.read_zigzag().ok()?;
                (body.read_slice(2).ok()? == [VECTOR_END, OBJECT_END] && body.is_empty())
                    .then_some(())?;
                update.hide_mask = Some(mask);
            }
            _ => return None,
        }
    }
    (seen == bytes.len() && (update.conveyance.is_some() || update.hide_mask.is_some()))
        .then_some(update)
}

/// `CooldownComplete {0: own, 1: (string path, "", ""), 4: 137}`: the item's cooldown ended, the
/// path being the one its `BeginOrQueueInteraction` named. OBSERVED 0.46 to 0.65 s after each
/// mount, magrider and wings use (s7-net-events section 8).
#[must_use]
pub fn cooldown_complete(own: u64, path: Bytes) -> RawMessage {
    action_event(
        own,
        net_event::COOLDOWN_COMPLETE,
        &[
            Param::Text(path),
            Param::Text(Bytes::new()),
            Param::Text(Bytes::new()),
        ],
        net_event::COOLDOWN_COMPONENT_ID,
    )
}

/// `CancelInteractionRPC {0: player, 1: (i64 counter)}`, no field 4, 46 B: the server ends the
/// interaction the counter names, to the player and the others (OBSERVED 0.19 to 0.28 s after the
/// begin, 3 times to the player and 8 times for other players; s7-net-events section 7.2). troved
/// sends it at once for every subject it does not serve; that the client takes it as a refusal is
/// INFERRED.
#[must_use]
pub fn cancel_interaction(player: u64, counter: i64) -> RawMessage {
    action_event(
        player,
        net_event::CANCEL_INTERACTION_RPC,
        &[Param::Int64(counter)],
        0,
    )
}

/// `BeginInteraction {0: player, 1: (i64 subject)}`, no field 4, 42 B: how the others see a
/// `BeginOrQueueInteraction`, without its counter and path (OBSERVED, s7-net-events section 7.4).
#[must_use]
pub fn begin_interaction(player: u64, subject: i64) -> RawMessage {
    action_event(
        player,
        net_event::BEGIN_INTERACTION,
        &[Param::Int64(subject)],
        0,
    )
}

/// `EndInteraction {0: player, 1: ()}`, no field 4, 31 B: how the others see an
/// `EndOrQueueInteraction` (OBSERVED, s7-net-events section 7.4).
#[must_use]
pub fn end_interaction(player: u64) -> RawMessage {
    action_event(player, net_event::END_INTERACTION, &[], 0)
}

/// `DisableWingsMovement {}` (294, 40 B) and `BeginJumpWithId (i64 jump)` (no field 4, 41 B), to
/// share one frame: how the others see a jump, with the jumper's own counter (OBSERVED in 3,059 of
/// 3,060 relayed jumps; s7-net-events section 6).
#[must_use]
pub fn jump_begin_relay(jumper: u64, jump: i64) -> Vec<RawMessage> {
    vec![
        wings_movement(jumper, false),
        action_event(
            jumper,
            net_event::BEGIN_JUMP_WITH_ID,
            &[Param::Int64(jump)],
            0,
        ),
    ]
}

/// `EndJumpWithId (i64 jump)`, no field 4, 39 B, relayed to the others (OBSERVED, a median of
/// 160 ms after the begin; s7-net-events section 6).
#[must_use]
pub fn jump_end_relay(jumper: u64, jump: i64) -> RawMessage {
    action_event(
        jumper,
        net_event::END_JUMP_WITH_ID,
        &[Param::Int64(jump)],
        0,
    )
}

/// `EnableWingsMovement {}` (39 B) or `DisableWingsMovement {}` (40 B), field 4 = 294, relayed to
/// the others under the player's id (OBSERVED, s7-net-events section 6).
#[must_use]
pub fn wings_movement(player: u64, enabled: bool) -> RawMessage {
    let name = if enabled {
        net_event::ENABLE_WINGS_MOVEMENT
    } else {
        net_event::DISABLE_WINGS_MOVEMENT
    };
    action_event(player, name, &[], net_event::WINGS_COMPONENT)
}

/// The rotation about the vertical axis by `yaw` radians as the kind-9 quaternion
/// `(0, sin(yaw/2), 0, cos(yaw/2))`. OBSERVED: x and z are 0 in all 7,629 player rotations checked,
/// and `2·atan2(qy, qw)` follows the heading; INFERRED: this is how `SetInput`'s yaw becomes one
/// (s7-net-events section 5.3).
#[must_use]
pub fn yaw_quaternion(yaw: f32) -> [f32; 4] {
    let half = yaw / 2.0;
    [0.0, half.sin(), 0.0, half.cos()]
}

/// `SetRotationLocal {0: player, 1: (quaternion), 4: 23}`: how the others see a player's facing
/// (OBSERVED form, a median of 0.25 s apart; s7-net-events section 5.3).
#[must_use]
pub fn rotation_local(player: u64, yaw: f32) -> RawMessage {
    action_event(
        player,
        net_event::SET_ROTATION_LOCAL,
        &[Param::Quat(yaw_quaternion(yaw))],
        net_event::TRANSFORM_COMPONENT_ID,
    )
}

/// `TeleportTo {0: own, 1: (vec3f position, f32 0.0)}`, no field 4, 45 B, which the client
/// confirms with `FinishTeleport (vec3f position)` (OBSERVED: 2.115 and 2.128 s after an
/// `ability_homeworld` begin, to the hub's spawn; s7-net-events section 7.3).
#[must_use]
pub fn teleport_to(own: u64, position: [f32; 3]) -> RawMessage {
    action_event(
        own,
        net_event::TELEPORT_TO,
        &[Param::Vec3f(position), Param::F32(0.0)],
        0,
    )
}

// ===== Mobs and combat ===========================================================================
//
// What troved sends while a spawned mob moves and fights, and when players and mobs hit each other
// (`crate::world::mobs` decides when, `crate::world::host` to whom). The forms are those the
// official server used: docs/research/s8-mob-motion.md for motion and AI state,
// docs/research/s8-combat.md for hits on mobs and their deaths, and
// docs/research/s8-mob-attacks.md for hits on players and their health. In every official frame
// the net events come before the entity updates (OBSERVED, 46,732 of 46,732 frames), and the
// frames these builders make keep that order.

/// The mob component whose field 0 flips at each start and stop: 4 while the mob moves, 16 while
/// it stands (OBSERVED, s8-mob-motion section 3.3; INFERRED: it picks the walk or idle animation).
pub const MOB_MOTION_COMPONENT: u64 = 0x58;
const MOB_MOVING: u8 = 4;
const MOB_STANDING: u8 = 16;
/// The mob component that names its aggro target (f8, a fixed64) and whether it has one (f18).
const MOB_TARGET_COMPONENT: u64 = 0x56;
/// The stats component, whose modifier 0 is the `npcmovement` slow (×0.3) of a mob that is not
/// chasing.
const STATS_COMPONENT: u64 = 0x0E;
/// The AI component: section 0 f0 is the current state's key in the state map.
const AI_COMPONENT: u64 = 0x76;
/// The health component: f22 is the health as an `f64`.
pub const HEALTH_COMPONENT: u64 = 0x02;
/// Field 4 of the health component's events (`SetHealthLocal`, `DamageReceived`,
/// `OnDamageDealt`).
pub const HEALTH_COMPONENT_ID: u32 = 1;
/// Field 4 of `QueueCombatText`.
pub const COMBAT_TEXT_COMPONENT_ID: u32 = 308;
/// Field 4 of `PlayDyingEffects`.
pub const DYING_EFFECTS_COMPONENT_ID: u32 = 32;
/// Field 4 of `CancelFishing`.
pub const FISHING_COMPONENT_ID: u32 = 257;

/// The transform token of a rotation (f6), followed by four `f32`.
const TRANSFORM_ROTATION: [u8; 2] = [0x6c, 0x44];

/// A delta of [`MOB_MOTION_COMPONENT`]: `58 04 00 <4 or 16> 1e 1e`, field 0 and an empty second
/// section (OBSERVED, 2,531 starts and 2,642 stops; s8-mob-motion section 3.3).
#[must_use]
pub fn mob_motion_component(moving: bool) -> Vec<u8> {
    let value = if moving { MOB_MOVING } else { MOB_STANDING };
    component(MOB_MOTION_COMPONENT, &[0x00, value, OBJECT_END, OBJECT_END])
}

/// A mob's transform with position, velocity and rotation, the 49-byte form of every official
/// update of a moving mob: `2e 2f 0c 34 <p> 1c 34 <v> 6c 44 <q> 1e` (OBSERVED, 5,299 times;
/// s8-mob-motion section 3.2).
#[must_use]
pub fn mob_transform_component(position: [f32; 3], velocity: [f32; 3], yaw: f32) -> Vec<u8> {
    let mut body = Vec::with_capacity(47);
    push_vec3(&mut body, TRANSFORM_POSITION, position);
    push_vec3(&mut body, TRANSFORM_VELOCITY, velocity);
    body.extend_from_slice(&TRANSFORM_ROTATION);
    for value in yaw_quaternion(yaw) {
        body.extend_from_slice(&value.to_le_bytes());
    }
    body.push(OBJECT_END);
    component(TRANSFORM_COMPONENT, &body)
}

/// `WORLD_ENTITY_UPDATE {0: mob, 1: <mob_transform_component>}`: where a moving mob is, about once
/// a second and once after it stops (OBSERVED cadence 1.05 s, s8-mob-motion section 4.1).
#[must_use]
pub fn mob_position(entity: u64, position: [f32; 3], velocity: [f32; 3], yaw: f32) -> RawMessage {
    entity_update(entity, &[mob_transform_component(position, velocity, yaw)])
}

/// Reads a [`mob_position`] (for puppets and test clients): the entity, its position and its
/// velocity; `None` for any other update.
#[must_use]
pub fn parse_mob_position(message: &RawMessage) -> Option<(u64, [f32; 3], [f32; 3])> {
    if message.type_id != wire::WorldEntityUpdate::TYPE_ID {
        return None;
    }
    let entity = message
        .field(0)
        .and_then(|field| field.value.as_int())
        .and_then(|value| u64::try_from(value).ok())?;
    let blob = message.field(1)?.value.as_bytes()?;
    let (kind, component) = components(blob).next()?;
    if kind != TRANSFORM_COMPONENT {
        return None;
    }
    let mut reader = trove_codec::wire::Reader::new(component);
    reader.read_varint().ok()?;
    let body = component.get(reader.read_length_delimited().ok()?)?;
    let vec3 = |at: &[u8]| -> Option<[f32; 3]> {
        let float = |i: usize| Some(f32::from_le_bytes(at.get(i..i + 4)?.try_into().ok()?));
        Some([float(0)?, float(4)?, float(8)?])
    };
    let position = body.strip_prefix(&TRANSFORM_POSITION)?;
    let velocity = position.get(12..)?.strip_prefix(&TRANSFORM_VELOCITY)?;
    velocity
        .get(12..)?
        .starts_with(&TRANSFORM_ROTATION)
        .then(|| Some((entity, vec3(position)?, vec3(velocity)?)))?
}

/// `SetVelocity {0: entity, 1: (vec3f velocity), 4: 23}`: the entity moves at `velocity` from
/// where it is, until told otherwise; the client carries it along (OBSERVED form and dead
/// reckoning, s8-mob-motion sections 3.1 and 8).
#[must_use]
pub fn set_velocity(entity: u64, velocity: [f32; 3]) -> RawMessage {
    action_event(
        entity,
        net_event::SET_VELOCITY,
        &[Param::Vec3f(velocity)],
        net_event::TRANSFORM_COMPONENT_ID,
    )
}

/// A mob sets off from `position` facing `yaw` at `velocity`, or stops there (a zero velocity), in
/// one frame: `SetRotationLocal`, `SetVelocity`, then an update of 0x58 and one of its transform.
/// The official server sent the facing a tick before the velocity and the first transform about a
/// second later (OBSERVED, s8-mob-motion section 4.1); troved sends all at once, with the position,
/// so that every client starts the mob from the same place (ours).
#[must_use]
pub fn mob_motion(
    entity: u64,
    position: [f32; 3],
    yaw: f32,
    velocity: [f32; 3],
) -> Vec<RawMessage> {
    let moving = velocity != [0.0; 3];
    vec![
        rotation_local(entity, yaw),
        set_velocity(entity, velocity),
        entity_update(entity, &[mob_motion_component(moving)]),
        mob_position(entity, position, velocity, yaw),
    ]
}

/// `UseItemInSlot {0: mob, 1: (uint slot)}`, no field 4: the mob uses the ability of its slot
/// `slot` (0, the basic attack), which shows its swing (OBSERVED, 16 in S1; s8-mob-attacks section
/// 2.1).
#[must_use]
pub fn mob_attack(mob: u64, slot: u64) -> RawMessage {
    action_event(mob, net_event::USE_ITEM_IN_SLOT, &[Param::Uint(slot)], 0)
}

/// A mob's AI state as its 0x56, 0x0E and 0x76 deltas show it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MobState {
    /// Idle or wandering, back home.
    Idle,
    /// Chasing the player entity `target`.
    Chase {
        /// The target.
        target: u64,
    },
    /// It gave up and walks home.
    GiveUp,
    /// It died.
    Dead,
}

/// The `npcmovement` slow (×0.3 on stat 8, `MovementSpeed`) as modifier 0 of the stats map, which
/// the activation adds and a give-up adds again (OBSERVED, s8-mob-motion section 3.3).
const SLOW_ON: [u8; 41] = [
    0xce, 0x01, 0xae, 0x01, 0x02, 0x00, 0x10, 0x10, 0x08, 0x24, 0x9a, 0x99, 0x99, 0x3e, 0x38, 0x0b,
    b'n', b'p', b'c', b'm', b'o', b'v', b'e', b'm', b'e', b'n', b't', 0x46, 0xff, 0xff, 0xff, 0xff,
    0xff, 0xff, 0xff, 0xff, 0x50, 0x66, 0x1e, 0x08, 0x1e,
];
/// Modifier 0 removed: the mob runs at its full speed (OBSERVED at aggro).
const SLOW_OFF: [u8; 6] = [0xce, 0x01, 0x2e, 0x06, 0x08, 0x1e];
/// 0x76 bodies: the state key (zigzag) in section 0, and the patch of the attack state's entry
/// (OBSERVED, s8-mob-motion section 3.3).
const AI_IDLE: [u8; 4] = [0x00, 0x02, 0x1e, 0x1e];
const AI_CHASE: [u8; 13] = [
    0x00, 0x04, 0x1e, 0x4e, 0xae, 0x04, 0x24, 0xae, 0x01, 0x1e, 0x1e, 0x08, 0x1e,
];
const AI_RETURN: [u8; 18] = [
    0x00, 0x0c, 0x1e, 0x4e, 0xae, 0x04, 0x24, 0xae, 0x01, 0x1e, 0x1e, 0x64, 0xae, 0x01, 0x1e, 0x1e,
    0x08, 0x1e,
];
const AI_DEAD: [u8; 13] = [
    0x00, 0x08, 0x1e, 0x4e, 0xae, 0x04, 0x24, 0xae, 0x01, 0x1e, 0x1e, 0x08, 0x1e,
];

/// The 0x56 body that names (or clears) the target: f8 `86 01 <i64>`, then f18 `a0 02 <0 or 1>`;
/// at death f18 is left out.
fn target_body(target: u64, flag: Option<u8>) -> Vec<u8> {
    let mut body = vec![0x86, 0x01];
    body.extend_from_slice(&target.to_le_bytes());
    if let Some(flag) = flag {
        body.extend_from_slice(&[0xa0, 0x02, flag]);
    }
    body.push(OBJECT_END);
    body
}

/// `WORLD_ENTITY_UPDATE {0: mob, 1: ...}` that shows a change of the mob's AI state, in the
/// entity's component order (OBSERVED forms, s8-mob-motion section 3.3, s8-combat section 8.3):
///
/// | State | Components |
/// |---|---|
/// | chase | 0x56 target and flag 1, 0x0E slow off, 0x76 state 2 |
/// | give-up | 0x56 cleared, 0x0E slow on, 0x76 state 6 |
/// | idle (home again) | 0x76 state 1 |
/// | dead | 0x56 cleared, 0x76 state 4 |
#[must_use]
pub fn mob_state(entity: u64, state: MobState) -> RawMessage {
    let components = match state {
        MobState::Idle => vec![component(AI_COMPONENT, &AI_IDLE)],
        MobState::Chase { target } => vec![
            component(MOB_TARGET_COMPONENT, &target_body(target, Some(2))),
            component(STATS_COMPONENT, &SLOW_OFF),
            component(AI_COMPONENT, &AI_CHASE),
        ],
        MobState::GiveUp => vec![
            component(MOB_TARGET_COMPONENT, &target_body(0, Some(0))),
            component(STATS_COMPONENT, &SLOW_ON),
            component(AI_COMPONENT, &AI_RETURN),
        ],
        MobState::Dead => vec![
            component(MOB_TARGET_COMPONENT, &target_body(0, None)),
            component(AI_COMPONENT, &AI_DEAD),
        ],
    };
    entity_update(entity, &components)
}

/// The health component's delta: `02 0b e6 02 <f64> 1e` (OBSERVED for players' regeneration,
/// s8-mob-attacks section 5).
#[must_use]
pub fn health_component(health: f64) -> Vec<u8> {
    let mut body = vec![0xe6, 0x02];
    body.extend_from_slice(&health.to_le_bytes());
    body.push(OBJECT_END);
    component(HEALTH_COMPONENT, &body)
}

/// `WORLD_ENTITY_UPDATE {0: entity, 1: <health_component>}`: the health bar's value, to the entity's
/// player and its viewers about every 1.05 s while it regenerates (OBSERVED, s8-mob-attacks
/// section 5).
#[must_use]
pub fn health_update(entity: u64, health: f64) -> RawMessage {
    entity_update(entity, &[health_component(health)])
}

/// Reads the health of a [`health_update`] (for test clients): the entity and the `f64`.
#[must_use]
pub fn parse_health_update(message: &RawMessage) -> Option<(u64, f64)> {
    if message.type_id != wire::WorldEntityUpdate::TYPE_ID {
        return None;
    }
    let entity = message
        .field(0)
        .and_then(|field| field.value.as_int())
        .and_then(|value| u64::try_from(value).ok())?;
    let blob = message.field(1)?.value.as_bytes()?;
    let (kind, component) = components(blob).next()?;
    let mut reader = trove_codec::wire::Reader::new(component);
    reader.read_varint().ok()?;
    let body = component.get(reader.read_length_delimited().ok()?)?;
    let value = body.strip_prefix(&[0xe6, 0x02])?.get(..8)?;
    (kind == HEALTH_COMPONENT).then(|| {
        (
            entity,
            f64::from_le_bytes(value.try_into().unwrap_or_default()),
        )
    })
}

/// `SetHealthLocal {0: entity, 1: (i64 health), 4: 1}`: the health after a hit, whole (OBSERVED on
/// mobs and players, s8-combat section 4.1, s8-mob-attacks section 4.1).
#[must_use]
pub fn set_health_local(entity: u64, health: i64) -> RawMessage {
    action_event(
        entity,
        net_event::SET_HEALTH_LOCAL,
        &[Param::Int64(health)],
        HEALTH_COMPONENT_ID,
    )
}

/// How a hit came, as `DamageReceived`'s two ints show it (OBSERVED: a melee hit on a mob
/// `(1, 0)`, a projectile's or a mob's hit `(0, 0)`; meanings UNKNOWN, s8-combat section 4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitKind {
    /// A player's melee swing.
    Melee,
    /// A projectile, or a mob's attack on a player.
    Other,
}

/// `DamageReceived {0: entity, 1: (int a, i64 attacker, i64 source, int b), 4: 1}`, with the
/// attacker as source (OBSERVED, s8-combat section 8.3, s8-mob-attacks section 4.1).
#[must_use]
pub fn damage_received(entity: u64, attacker: u64, kind: HitKind) -> RawMessage {
    let a = match kind {
        HitKind::Melee => 1,
        HitKind::Other => 0,
    };
    let attacker = i64::try_from(attacker).unwrap_or(0);
    action_event(
        entity,
        net_event::DAMAGE_RECEIVED,
        &[
            Param::Int(a),
            Param::Int64(attacker),
            Param::Int64(attacker),
            Param::Int(0),
        ],
        HEALTH_COMPONENT_ID,
    )
}

/// `PlayDyingEffects {0: mob, 1: (uint 2, vec3f facing, f32 1.0, f32 4.0), 4: 32}`, after the
/// killing blow's `DamageReceived`; the facing is the dying mob's forward vector (OBSERVED form,
/// 44 deaths; the meaning of 2, 1.0 and 4.0 UNKNOWN; s8-combat section 5).
#[must_use]
pub fn play_dying_effects(mob: u64, yaw: f32) -> RawMessage {
    action_event(
        mob,
        net_event::PLAY_DYING_EFFECTS,
        &[
            Param::Uint(2),
            Param::Vec3f([yaw.sin(), 0.0, yaw.cos()]),
            Param::F32(1.0),
            Param::F32(4.0),
        ],
        DYING_EFFECTS_COMPONENT_ID,
    )
}

/// `QueueCombatText {0: attacker, 1: (i64 attacker, i64 target, i64 amount, int kind), 4: 308}`,
/// to the attacker only: the number over the target. Kind 3 on about a fifth of the hits
/// (INFERRED: a critical hit), 1 otherwise (OBSERVED, s8-combat sections 4.1 and 4.2).
#[must_use]
pub fn queue_combat_text(attacker: u64, target: u64, amount: i64, critical: bool) -> RawMessage {
    let signed = |id: u64| i64::try_from(id).unwrap_or(0);
    action_event(
        attacker,
        net_event::QUEUE_COMBAT_TEXT,
        &[
            Param::Int64(signed(attacker)),
            Param::Int64(signed(target)),
            Param::Int64(amount),
            Param::Int(if critical { 3 } else { 1 }),
        ],
        COMBAT_TEXT_COMPONENT_ID,
    )
}

/// `OnDamageDealt {0: dealer, 1: (i64 target, i64 amount), 4: 1}`, to the dealer's player only: a
/// player that hit a mob, or a mob's hit to the player it hit (OBSERVED, s8-combat section 4.1,
/// s8-mob-attacks section 4.1).
#[must_use]
pub fn on_damage_dealt(dealer: u64, target: u64, amount: i64) -> RawMessage {
    action_event(
        dealer,
        net_event::ON_DAMAGE_DEALT,
        &[
            Param::Int64(i64::try_from(target).unwrap_or(0)),
            Param::Int64(amount),
        ],
        HEALTH_COMPONENT_ID,
    )
}

/// `CancelFishing {0: player, 1: (), 4: 257}`, with every hit on a player, fishing or not
/// (OBSERVED, 46 of 46; s8-mob-attacks section 4.1).
#[must_use]
pub fn cancel_fishing(player: u64) -> RawMessage {
    action_event(player, net_event::CANCEL_FISHING, &[], FISHING_COMPONENT_ID)
}

// ----- the store, and class switches with abilities (docs/showcase.md P5, P6) ------------------
//
// The store's events travel on the player's component 0xA6 (field 4 = 83) and carry their data as
// one text parameter holding a binfab object (OBSERVED, docs/research/showcase-store.md; the
// objects are built in `crate::world::content::products`). A class switch's own update carries
// the ability bar of `crate::world::content::ClassTemplates` (docs/research/s1-gameplay-messages.md
// section 4.3).

/// Field 4 of the store's events: the account and store component 0xA6 (OBSERVED, every store
/// event of S1).
pub const STORE_COMPONENT_ID: u32 = 83;

/// The ability bar component (s1-gameplay-messages section 12.3).
pub const ABILITY_BAR_COMPONENT: u64 = 0x194;

/// Field 4 of `OnGrantComplete`: the container of the granting item, the inventory 0x196
/// (OBSERVED for the class coin's grant; the reply repeats the request's field 4).
pub const GRANT_CONTAINER_ID: u32 = 203;

/// The one parameter of `OnGrantComplete`'s payload, a kind-1 value (OBSERVED: 2 for the class
/// coin's grant; its meaning UNKNOWN, INFERRED success).
pub const GRANT_COMPLETE_STATUS: u64 = 2;

/// A store event of the server, `{0: own, 1: (string blob), 2: name, 4: 83}` (OBSERVED form of
/// `HandleProductBookResponse`, `HandlePaymentMethods` and `HandlePurchaseUpdate`).
#[must_use]
pub fn store_event(own: u64, name: &str, blob: Vec<u8>) -> RawMessage {
    net_event_message(
        own,
        name,
        &[Param::Text(Bytes::from(blob))],
        STORE_COMPONENT_ID,
    )
}

/// `HandleProductBookResponse(book)`, the answer to `RequestProductList` (OBSERVED: 57 of 57
/// requests of S1 answered, a median of 111 ms later).
#[must_use]
pub fn product_book_response(own: u64, book: Vec<u8>) -> RawMessage {
    store_event(own, crate::world::shop::HANDLE_PRODUCT_BOOK_RESPONSE, book)
}

/// `HandlePaymentMethods(3e 2e 00 08 1e)`, the answer to `RequestPaymentMethods` (OBSERVED: all
/// six answers of S1 carried these five bytes).
#[must_use]
pub fn payment_methods(own: u64) -> RawMessage {
    store_event(
        own,
        crate::world::shop::HANDLE_PAYMENT_METHODS,
        crate::world::content::PAYMENT_METHODS.to_vec(),
    )
}

/// `HandlePurchaseUpdate(update)`, the answer to `RequestPurchase` (OBSERVED, 5 of 5 in S1).
#[must_use]
pub fn purchase_update(own: u64, update: Vec<u8>) -> RawMessage {
    store_event(own, crate::world::shop::HANDLE_PURCHASE_UPDATE, update)
}

/// `ReceiveItemRPC {0: own, 1: (i64 item, "OnGrantComplete", int component, string payload·00),
/// 4: 203}` with the payload `(uint 2)`: what the class coin's grant got (OBSERVED, S1 15:56:00;
/// the reply named the request's item and component). A store purchase has no item: troved names
/// item 0 and component 0 (INFERRED, capture shot D14).
#[must_use]
pub fn grant_complete(own: u64, item: i64, component: i64) -> RawMessage {
    let mut payload = net_event::encode_params(&[Param::Uint(GRANT_COMPLETE_STATUS)]);
    payload.push(0x00);
    net_event_message(
        own,
        crate::world::shop::RECEIVE_ITEM_RPC,
        &[
            Param::Int64(item),
            Param::Text(Bytes::from_static(
                crate::world::shop::ON_GRANT_COMPLETE.as_bytes(),
            )),
            Param::Int(component),
            Param::Text(Bytes::from(payload)),
        ],
        GRANT_CONTAINER_ID,
    )
}

/// The class events of a grant, to the player only, on its own entity with field 4 = 10:
/// `PlayInitSound(int class)`, `OnClassChangeComplete()`, `OnSubclassChangeComplete(int -1)`
/// (OBSERVED for the class coin's grant, S1 15:56:00; a switch's last is 0,
/// [`class_switch_reply`]).
#[must_use]
pub fn class_grant_reply(entity: u64, class: i64) -> Vec<RawMessage> {
    let mut reply = class_switch_reply(entity, class);
    if let Some(last) = reply.last_mut() {
        *last = net_event_message(
            entity,
            net_event::ON_SUBCLASS_CHANGE_COMPLETE,
            &[Param::Int(-1)],
            net_event::SET_CLASS_CONSTANT,
        );
    }
    reply
}

/// The class component with the active class and, in the per-class levels (field 4, 18 entries,
/// INFERRED as the generic profile reads them), level 1 for `class`: `[22 <zigzag class>] [be 04
/// a0 02 <index token> 02 08] 1e`, field 4 as a vector delta that changes one entry
/// (s7-net-events section 3.3).
#[must_use]
pub fn owned_class_component(class: i64) -> Vec<u8> {
    let mut body = Writer::with_capacity(16);
    body.bytes(&[CLASS_FIELD]).zigzag(class);
    // Field 4, a vector (composite kind 3): (4 << 7) | (3 << 4) | 0xE; 18 varints: 18 << 4.
    body.varint((4 << 7) | (3 << 4) | 0xE).varint(18 << 4);
    let index = u64::try_from(class).unwrap_or(0);
    body.varint((index << 4) | 4)
        .zigzag(1)
        .bytes(&[0x08, OBJECT_END]);
    component(CLASS_COMPONENT, &body.into_vec())
}

/// `WORLD_ENTITY_UPDATE {0: entity, 1: [0x194 the ability bar] [0x14 the class]}`: the update of a
/// player's entity after a class switch, to the switcher and to the others alike (OBSERVED: the
/// official update's leading components are 0x194 and, after four more, 0x14, 6 to 9 KB; INFERRED
/// that everyone gets the same update, s1-gameplay-messages section 4.3). Without `bar` it holds
/// the class alone, as [`class_update`].
#[must_use]
pub fn own_class_update(entity: u64, class: i64, bar: Option<&[u8]>) -> RawMessage {
    class_change_update(entity, bar, class_component(class))
}

/// The update after a class bought in the store: as [`own_class_update`], with the class marked
/// owned in the per-class levels ([`owned_class_component`]; OBSERVED that the coin's grant
/// changed three vectors of 0x14 where a switch changes one, which ones UNKNOWN).
#[must_use]
pub fn bought_class_update(entity: u64, class: i64, bar: Option<&[u8]>) -> RawMessage {
    class_change_update(entity, bar, owned_class_component(class))
}

/// `WORLD_ENTITY_UPDATE {0: entity, 1: [0x194 bar] <class>}`.
fn class_change_update(entity: u64, bar: Option<&[u8]>, class: Vec<u8>) -> RawMessage {
    match bar {
        Some(bar) => entity_update(entity, &[component(ABILITY_BAR_COMPONENT, bar), class]),
        None => entity_update(entity, &[class]),
    }
}

/// Reads an [`own_class_update`] or [`bought_class_update`] (for test clients): the entity, the
/// active class and the ability bar, if the update carries one.
#[must_use]
pub fn parse_own_class_update(message: &RawMessage) -> Option<(u64, i64, Option<Vec<u8>>)> {
    if message.type_id != wire::WorldEntityUpdate::TYPE_ID {
        return None;
    }
    let entity = message
        .field(0)
        .and_then(|field| field.value.as_int())
        .and_then(|value| u64::try_from(value).ok())?;
    let bytes = message.field(1)?.value.as_bytes()?;
    let mut class = None;
    let mut bar = None;
    for (kind, component) in components(bytes) {
        let mut reader = trove_codec::wire::Reader::new(component);
        reader.read_varint().ok()?;
        let range = reader.read_length_delimited().ok()?;
        let body = component.get(range)?;
        match kind {
            CLASS_COMPONENT => {
                let mut body = trove_codec::wire::Reader::new(body);
                matches!(body.read_u8().ok()?, CLASS_FIELD | OLD_CLASS_FIELD).then_some(())?;
                class = Some(body.read_zigzag().ok()?);
            }
            ABILITY_BAR_COMPONENT => bar = Some(body.to_vec()),
            _ => {}
        }
    }
    Some((entity, class?, bar))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(message: &RawMessage) -> RawMessage {
        RawMessage::parse(message.encode().unwrap()).unwrap()
    }

    fn hex(bytes: &[u8]) -> String {
        bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn the_client_constant_is_never_decoded() {
        // A negative constant (zigzag) or one that is no integer: the schema's u64 refuses both,
        // troved reads the logins without them.
        for constant in [
            RawField::int(0, -0x7E57_C0DE),
            RawField::bytes(0, vec![1, 2]),
        ] {
            let login = RawMessage {
                type_id: wire::AuthLogin::TYPE_ID,
                fields: vec![
                    RawField::text(0, "<ticket/>"),
                    RawField::text(1, "signature"),
                    RawField::uint(2, 900_000_000_000_001),
                    RawField {
                        num: 3,
                        ..constant.clone()
                    },
                    RawField::uint(4, 1),
                ],
            };
            assert!(wire::AuthLogin::from_raw(&login).is_err());
            let read = wire::AuthLogin::from_raw(&without_client_constant(login)).unwrap();
            assert_eq!(
                (read.account_id, read.client_constant),
                (900_000_000_000_001, None)
            );
            let world = RawMessage {
                type_id: wire::WorldLogin::TYPE_ID,
                fields: vec![
                    RawField::uint(0, 900_000_000_000_001),
                    RawField::int(1, 5),
                    RawField::uint(2, 1),
                    RawField { num: 4, ..constant },
                    RawField::int(5, -9),
                    RawField::text(6, "signature"),
                    RawField::text(7, "<ticket/>"),
                ],
            };
            assert!(wire::WorldLogin::from_raw(&world).is_err());
            let read = wire::WorldLogin::from_raw(&without_client_constant(world)).unwrap();
            assert_eq!((read.session_nonce, read.client_constant), (-9, None));
        }
        let other = RawMessage {
            type_id: wire::WorldPostLoginAck::TYPE_ID,
            fields: vec![RawField::uint(3, 1), RawField::uint(4, 1)],
        };
        assert_eq!(without_client_constant(other.clone()).fields, other.fields);
    }

    /// The nonce is read as i64: a client that writes it as an unsigned 32-bit varint still logs in.
    #[test]
    fn a_nonce_above_i32_max_decodes() {
        let nonce = u64::from(u32::MAX);
        let world = RawMessage {
            type_id: wire::WorldLogin::TYPE_ID,
            fields: vec![
                RawField::uint(0, 900_000_000_000_001),
                RawField::int(1, 5),
                RawField::uint(2, 1),
                RawField::uint(5, nonce),
                RawField::text(6, "signature"),
                RawField::text(7, "<ticket/>"),
            ],
        };
        let read = wire::WorldLogin::from_raw(&world).unwrap();
        assert_eq!(read.session_nonce, i64::from(u32::MAX));
        let ack = RawMessage {
            type_id: wire::WorldPostLoginAck::TYPE_ID,
            fields: vec![
                RawField::uint(0, 900_000_000_000_001),
                RawField::uint(1, nonce),
                RawField::int(2, 7),
            ],
        };
        let read = wire::WorldPostLoginAck::from_raw(&ack).unwrap();
        assert_eq!(read.session_nonce, i64::from(u32::MAX));
    }

    #[test]
    fn version_check_ignores_case_and_whitespace() {
        assert!(version_matches("STABLE-103-455", "STABLE-103-455"));
        assert!(version_matches(" stable-103-455\n", "STABLE-103-455"));
        assert!(!version_matches("STABLE-103-453", "STABLE-103-455"));
        assert!(!version_matches("", "STABLE-103-455"));
    }

    #[test]
    fn the_handshake_acks_are_the_official_bytes() {
        // s2b-s7a sections 2.1 and 5.
        assert_eq!(
            hex(&auth_handshake_accepted().encode().unwrap()),
            "06 00 00 00 93 58 91 0b 01 0f"
        );
        assert_eq!(
            hex(&world_handshake_accepted().encode().unwrap()),
            "06 00 00 00 4f af 66 0c 01 0f"
        );
        assert!(round_trip(&auth_handshake_rejected()).field(0).is_none());
        assert!(round_trip(&world_handshake_rejected()).field(0).is_none());
    }

    #[test]
    fn the_world_entry_constants_are_the_official_bytes() {
        // s2b-s7a section 5.
        let pre = pre_challenge_bytes();
        assert_eq!(
            hex(&pre),
            "1b 00 00 00 93 72 6a 09 06 14 3e 50 00 04 00 14 02 24 0a 34 12 44 14 08 be 01 00 00 \
             08 1e 0f"
        );
        assert_eq!(pre.len(), 31, "31 B in S1");
        assert_eq!(
            hex(&post_login_ack_ack().encode().unwrap()),
            "06 00 00 00 c3 c0 4a 05 01 0f"
        );
    }

    fn pre_challenge_bytes() -> Vec<u8> {
        world_pre_challenge().encode().unwrap()
    }

    #[test]
    fn resp2_carries_two_fields_and_leads_with_a_ten_byte_one() {
        let token = RESP2_TOKEN_MIN + 12_345;
        let bytes = auth_resp2(token, 99).encode().unwrap();
        assert_eq!(bytes[8], 0x0b, "field 1, wire 3");
        // P1 copies the 10 bytes after the header: field 1 whole.
        let echoed = &bytes[8..18];
        let fields = trove_codec::parse_fields(&Bytes::from([echoed, &[0x0f]].concat())).unwrap();
        assert_eq!(fields, vec![RawField::new(1, RawValue::Varint(token))]);
        let typed = wire::AuthResp2::from_raw(&round_trip(&auth_resp2(token, 99))).unwrap();
        assert_eq!(
            (typed.followup_token, typed.unknown_2),
            (Some(token), Some(99))
        );
    }

    fn info(host: &str, kind: WorldKind) -> WorldInfo {
        WorldInfo {
            host: host.to_owned(),
            port: 37001,
            world_id: wire_world_id(1),
            kind,
        }
    }

    #[test]
    fn world_info_has_the_official_fields() {
        let hub = round_trip(&net_nm(7, world_info(&info("10.0.1.12", WorldKind::Hub))));
        let nm = wire::NetNm::from_raw(&hub).unwrap();
        assert_eq!(nm.unknown_0, Some(7));
        assert_eq!(nm.inner_type, wire::NmWorldInfo::TYPE_ID);
        // Field numbers and wires in order: 1 (w6), 2 (zigzag), 3 (w6), 4 (w3), 6 (zigzag), 7 (w3).
        let fields = nm.body.parse().unwrap();
        let layout: Vec<(u32, u8)> = fields.iter().map(|field| (field.num, field.wire)).collect();
        assert_eq!(layout, [(1, 6), (2, 2), (3, 6), (4, 3), (6, 2), (7, 3)]);
        assert_eq!(
            parse_world_assignment(&hub),
            Some(WorldAssignment {
                address: "10.0.1.12".to_owned(),
                port: 37001,
                world_id: -80_001,
                kind: Some(10),
            })
        );
        // The adventure world has no field 6; a host name and an IPv6 literal both read back.
        let adventure = net_nm(
            7,
            world_info(&info("game.example.invalid", WorldKind::Adventure)),
        );
        let nm = wire::NetNm::from_raw(&adventure).unwrap();
        let fields = nm.body.parse().unwrap();
        assert!(fields.iter().all(|field| field.num != 6));
        let parsed = parse_world_assignment(&adventure).unwrap();
        assert_eq!(
            (parsed.address.as_str(), parsed.kind),
            ("game.example.invalid", Some(12))
        );
        let v6 = round_trip(&net_nm(7, world_info(&info("fd00::5", WorldKind::Hub))));
        assert!(String::from_utf8_lossy(&v6.encode().unwrap()).contains("[fd00::5]:37001"));
        let parsed = parse_world_assignment(&v6).unwrap();
        assert_eq!((parsed.address.as_str(), parsed.port), ("fd00::5", 37001));
        assert!(parse_world_assignment(&keepalive()).is_none());
    }

    #[test]
    fn the_world_info_body_matches_the_official_layout() {
        // The S1 hub body is `0e 2b <43-byte host:port> 12 b3 f9 09 1e 01 2a 23 0a 32 01 3b 20 0f`
        // for world -81498 (s2b-s7a section 3.1); the same with a fake host here.
        let body = world_info(&WorldInfo {
            host: "game.example.invalid".to_owned(),
            port: 37000,
            world_id: -81_498,
            kind: WorldKind::Hub,
        })
        .to_raw();
        let encoded = body.encode().unwrap();
        let tail = &encoded[encoded.len() - 14..];
        assert_eq!(hex(tail), "12 b3 f9 09 1e 01 2a 23 0a 32 01 3b 20 0f");
    }

    #[test]
    fn the_login_notices_follow_the_official_order() {
        let world = info("10.0.1.12", WorldKind::Hub);
        let frames = login_notices(&LoginNotices {
            connection: 3,
            glyph: 12_345_678,
            name: "Tester",
            world: &world,
        });
        let inner: Vec<Vec<u32>> = frames
            .iter()
            .map(|frame| {
                frame
                    .iter()
                    .map(|message| wire::NetNm::from_raw(message).unwrap().inner_type)
                    .collect()
            })
            .collect();
        assert_eq!(
            inner,
            [
                vec![
                    wire::NmRequestName::TYPE_ID,
                    wire::NmLoginQueue::TYPE_ID,
                    wire::NmRecvLogin::TYPE_ID
                ],
                vec![wire::NmUsername::TYPE_ID, wire::NmAck::TYPE_ID],
                vec![wire::NmAccountId::TYPE_ID],
                vec![
                    wire::ChannelJoin::TYPE_ID,
                    wire::ChannelJoin::TYPE_ID,
                    wire::NmWorldInfo::TYPE_ID
                ],
            ]
        );
        // The constants are the official bytes: NM_REQUEST_NAME {0: 3}, NM_LOGIN_QUEUE
        // {0: 1 (wire 1), 2: -1 (zigzag)}.
        let body = |message: &RawMessage| wire::NetNm::from_raw(message).unwrap().body.0;
        assert_eq!(hex(&body(&frames[0][0])), "03 03 0f");
        assert_eq!(hex(&body(&frames[0][1])), "01 12 01 0f");
        let channels: Vec<(String, Option<String>)> = frames[3][..2]
            .iter()
            .map(|message| {
                let nm = wire::NetNm::from_raw(message).unwrap();
                let wire::NetNmInner::ChannelJoin(join) = nm.inner().unwrap() else {
                    panic!("not a channel join");
                };
                (join.channel_name, join.channel_class)
            })
            .collect();
        assert_eq!(
            channels,
            [
                (
                    "$Channel_World#-80001".to_owned(),
                    Some("$Channel_World".to_owned())
                ),
                (
                    "$Channel_Say#-80001".to_owned(),
                    Some("$Channel_Say".to_owned())
                ),
            ]
        );
        let assignment = parse_world_assignment(&frames[3][2]).unwrap();
        assert_eq!(assignment.world_id, wire_world_id(1));
        // Every message carries the connection number in field 0.
        for message in frames.iter().flatten() {
            assert_eq!(wire::NetNm::from_raw(message).unwrap().unknown_0, Some(3));
        }
    }

    #[test]
    fn world_ids_are_negative_on_the_wire() {
        assert_eq!(wire_world_id(1), -80_001);
        assert_eq!(wire_world_id(0), -80_000);
        assert!(wire_world_id(i64::MAX) < 0);
        assert_eq!(world_kind_number(WorldKind::Hub), Some(10));
        assert_eq!(world_kind_number(WorldKind::Adventure), Some(12));
        assert_eq!(world_kind_number(WorldKind::Cornerstone), None);
    }

    #[test]
    fn the_auth_ping_answer_adds_ten_milliseconds() {
        let answer = round_trip(&auth_ping_answer(110_000.25));
        let ping = wire::AuthPing::from_raw(&answer).unwrap();
        assert!((ping.clock.to_f64() - 110_000.26).abs() < 1e-6);
        assert_eq!(answer.encoded_len(), 18, "18 B, as every official ping");
        assert_eq!(logout_reason(Some(1)), "game exit");
        assert_eq!(logout_reason(Some(2)), "log off");
        assert_eq!(logout_reason(None), "unknown reason");
    }

    #[test]
    fn map_data_pings_are_empty_first_then_carry_an_f32_round_trip() {
        let first = mapdata_ping(None).encode().unwrap();
        assert_eq!(hex(&first), "05 00 00 00 71 66 5e 0d 0f", "9 B in S1");
        let later = round_trip(&mapdata_ping(Some(Duration::from_millis(110))));
        assert_eq!(later.encoded_len(), 18);
        let seconds = wire::MapdataPing::from_raw(&later)
            .unwrap()
            .seconds
            .unwrap()
            .to_f64();
        assert_eq!(seconds, f64::from(0.11f32), "exactly an f32, as in S1");
    }

    #[test]
    fn transform_updates_have_the_official_sizes() {
        // s1-gameplay-messages section 3.2: position-only updates are 32 B (a three-byte id).
        let update = transform_update(70_000, [63.5, 85.0, 64.5], None, None);
        assert_eq!(update.encoded_len(), 32);
        assert_eq!(
            parse_transform_update(&round_trip(&update)),
            Some((70_000, [63.5, 85.0, 64.5], None))
        );
        let moving = transform_update(5, [1.0, 2.0, 3.0], Some([0.5, -9.8, 0.0]), None);
        assert_eq!(
            parse_transform_update(&round_trip(&moving)),
            Some((5, [1.0, 2.0, 3.0], Some([0.5, -9.8, 0.0])))
        );
        assert_eq!(
            hex(&transform_component([0.0; 3], None, None)),
            "2e 0f 0c 34 00 00 00 00 00 00 00 00 00 00 00 00 1e"
        );
        assert!(parse_transform_component(&[0x2f, 0x01, 0x1e]).is_none());
    }

    #[test]
    fn a_players_facing_rides_in_its_transform() {
        // A turn adds field 6 after the velocity, as in the mobs' 49-byte form: 18 bytes more.
        let turned = transform_update(70_000, [63.5, 85.0, 64.5], None, Some(1.25));
        assert_eq!(turned.encoded_len(), 32 + 18);
        let moving = round_trip(&transform_update(
            5,
            [1.0, 2.0, 3.0],
            Some([0.5, -9.8, 0.0]),
            Some(-2.0),
        ));
        assert_eq!(
            parse_transform_update(&moving),
            Some((5, [1.0, 2.0, 3.0], Some([0.5, -9.8, 0.0])))
        );
        let component = moving.field(1).unwrap().value.as_bytes().unwrap();
        assert_eq!(
            component,
            mob_transform_component([1.0, 2.0, 3.0], [0.5, -9.8, 0.0], -2.0).as_slice(),
            "the same bytes as a mob's transform"
        );
        let yaw = parse_transform_yaw(component).unwrap();
        assert!((yaw + 2.0).abs() < 1e-5, "{yaw}");
        assert_eq!(
            parse_transform_yaw(&transform_component([0.0; 3], None, None)),
            None
        );
    }

    #[test]
    fn map_data_builders_give_the_schema_examples() {
        // The fake examples of protocol/schemas/p1-103-455/messages/mapdata.yaml, built.
        let cell = CellOverride {
            cell: 1878,
            kind: 1,
            data: 1,
            light: 0,
        };
        let change = block_change([16, 80, 112], &[cell]);
        assert_eq!(
            hex(&change.encode().unwrap()),
            "25 00 00 00 fa 50 1c 0f 03 10 0b 50 13 70 d7 01 df ba 94 2a 1f 01 03 d6 0e 5f 01 01 9f 01 \
             01 01 df 01 01 00 9f 02 00 0f 0f"
        );
        assert_eq!(
            parse_block_change(&round_trip(&change)),
            Some(([16, 80, 112], vec![cell]))
        );
        assert_eq!(
            hex(&column_manifest(&[(16, 0), (0, 16)]).encode().unwrap()),
            "17 00 00 00 f2 c5 88 06 1f 02 17 d8 eb be 3f 03 10 0f 17 d8 eb be 3f 13 10 0f 0f"
        );
        let empty_zlib = Bytes::from_static(&[0x78, 0x01, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01]);
        assert_eq!(
            hex(&map_column(16, -32, empty_zlib.clone(), None, false)
                .encode()
                .unwrap()),
            "13 00 00 00 98 d0 44 07 03 10 0a 3f 16 08 78 01 03 00 00 00 00 01 0f"
        );
        let entry = map_column(16, -32, empty_zlib, Some(vec![override_lists(&[])]), true);
        assert_eq!(
            hex(&entry.encode().unwrap()),
            "21 00 00 00 98 d0 44 07 03 10 0a 3f 16 08 78 01 03 00 00 00 00 01 df 01 01 17 df ba 94 2a \
             9f 02 00 0f 21 29 0f"
        );
        assert_eq!(
            hex(&column_unload(160, -32).encode().unwrap()),
            "0a 00 00 00 4a 2a 29 00 03 a0 01 0a 3f 0f"
        );
        assert_eq!(
            hex(&block_damage([12, 85, -3], 40, Some((100, 4242)))
                .encode()
                .unwrap()),
            "13 00 00 00 4c 4d fc 04 03 0c 0b 55 12 05 1b 28 23 64 29 3b 92 21 0f"
        );
        // A regrowth carries neither the maximum nor the actor.
        let regrowth =
            wire::MapdataBlockDamage::from_raw(&block_damage([12, 85, -3], -40, None)).unwrap();
        assert_eq!(
            (
                regrowth.amount,
                regrowth.max_health,
                regrowth.actor_entity_id
            ),
            (Some(-40), None, None)
        );
    }

    #[test]
    fn override_lists_carry_whole_words_and_read_back() {
        let cells = [
            // Air lit by the sky, and a solid block in the dark.
            CellOverride {
                cell: 0,
                kind: 0,
                data: 0,
                light: 15,
            },
            CellOverride {
                cell: 4095,
                kind: 24,
                data: 0xf81f_6000,
                light: 0,
            },
        ];
        let lists = override_lists(&cells);
        assert_eq!(lists.cells, Some(vec![0, 4095]));
        assert_eq!(lists.kinds, Some(vec![0, 24]));
        assert_eq!(lists.data_high, Some(vec![0, 0xf81f_6000]));
        assert_eq!(lists.light, Some(vec![15, 0]));
        // The whole data word travels.
        assert_eq!(parse_override_lists(&lists), Some(cells.to_vec()));
        // Lists that do not line up are refused.
        let mut uneven = lists;
        uneven.kinds = Some(vec![0]);
        assert_eq!(parse_override_lists(&uneven), None);
        // No cells: list 4 alone, as most column overrides are.
        let none = override_lists(&[]);
        assert_eq!(
            (none.cells, none.kinds, none.unknown_4),
            (None, None, Some(Vec::new()))
        );
    }

    #[test]
    fn set_mode_is_answered_with_the_quick_slot_mode() {
        for (mode, tail) in [(1, "5e 03 10 02 1e"), (0, "5e 03 10 00 1e")] {
            let update = round_trip(&build_mode_update(70_000, mode));
            assert_eq!(update.type_id, wire::WorldEntityUpdate::TYPE_ID);
            let components = update.field(1).unwrap().value.as_bytes().unwrap();
            assert_eq!(hex(components), tail);
        }
    }

    #[test]
    fn players_arrive_as_full_data_and_leave_as_removed() {
        let full = round_trip(&player_full_data(
            42,
            Position::new(63.5, 85.0, 64.5),
            0.5,
            Some(7),
        ));
        assert_eq!(full.type_id, 0x0E3E_4612);
        let stream = full.field(1).unwrap().value.as_bytes().unwrap();
        assert_eq!(&stream[..2], [0x78, 0x01], "level-1 zlib header");
        assert_eq!(
            &stream[stream.len() - 4..],
            [0x00, 0x00, 0xff, 0xff],
            "sync flush"
        );
        let shown = parse_player_full_data(&full).unwrap();
        assert_eq!(
            (shown.entity, shown.position, shown.class),
            (42, Some([63.5, 85.0, 64.5]), Some(7))
        );
        assert!((shown.yaw.unwrap() - 0.5).abs() < 1e-5, "{shown:?}");
        // The entity: [00][zigzag 42][length][transform with the facing][class].
        let entity = read_zlib_unfinished(stream).unwrap();
        assert_eq!(&entity[..3], [0x00, 0x54, 0x28]);
        assert_eq!(hex(&entity[entity.len() - 5..]), "14 03 20 0e 1e");
        let yaw = parse_transform_yaw(&entity[3..entity.len() - 5]).unwrap();
        assert!((yaw - 0.5).abs() < 1e-5, "{yaw}");
        let classless = player_full_data(42, Position::new(0.0, 0.0, 0.0), 0.0, None);
        assert_eq!(parse_player_full_data(&classless).unwrap().class, None);
        // 13 B with a three-byte entity id, as in S1.
        let removed = round_trip(&player_removed(70_000));
        assert_eq!(removed.type_id, 0x0AA4_01B5);
        assert_eq!(removed.encoded_len(), 13);
        assert_eq!(parse_player_removed(&removed), Some(70_000));
        assert_eq!(parse_player_removed(&full), None);
        // Large data: deflated (smaller than the data), level 1, sync-flushed, never finished, and
        // it reads back.
        let data: Vec<u8> = (0..150_000u32).map(|i| (i % 251) as u8).collect();
        let stream = zlib_unfinished(&data);
        assert!(stream.len() < data.len() / 4, "{} bytes", stream.len());
        assert_eq!(&stream[..2], [0x78, 0x01]);
        assert_eq!(&stream[stream.len() - 4..], [0x00, 0x00, 0xff, 0xff]);
        let inflated =
            trove_content::inflate::inflate_zlib(&stream, data.len(), data.len()).unwrap();
        assert!(!inflated.finished, "no final block");
        assert_eq!(inflated.data, data);
        assert_eq!(read_zlib_unfinished(&stream).as_deref(), Some(&data[..]));
        assert_eq!(
            zlib_unfinished(&[]).len(),
            7,
            "header and an empty sync flush"
        );
        assert_eq!(
            read_zlib_unfinished(&zlib_unfinished(&[])),
            Some(Vec::new())
        );
        // Broken streams: a reserved block type, no zlib header, nothing at all.
        assert_eq!(read_zlib_unfinished(&[0x78, 0x01, 0xff, 0xff]), None);
        assert_eq!(read_zlib_unfinished(&[0x00, 0x01, 0x02]), None);
        assert_eq!(read_zlib_unfinished(&[]), None);
    }

    #[test]
    fn class_updates_read_in_the_official_form_and_beside_the_ability_bar() {
        // `20 <zigzag 6>`: the official form of field 2 (wire type 0, zigzag value), after
        // another component, as a generic profile's update has the ability bar first.
        let mut components = vec![0x10, 0x03, 0x00, 0x01, 0x1e];
        components.extend([0x14, 0x05, 0x20, 0x0c, 0x60, 0x04, 0x1e]);
        let update = RawMessage {
            type_id: wire::WorldEntityUpdate::TYPE_ID,
            fields: vec![
                RawField::new(0, RawValue::Varint(77)),
                RawField::bytes(1, components),
            ],
        };
        assert_eq!(parse_class_update(&update), Some((77, 6)));
        assert_eq!(
            entity_update(77, &[class_component(6)]).field(1),
            class_update(77, 6).field(1)
        );
    }

    #[test]
    fn system_lines_are_chat_messages_on_the_info_channel() {
        let line = round_trip(&system_line(7, "Spawned 2 dummy beside you."));
        let nm = wire::NetNm::from_raw(&line).unwrap();
        assert_eq!(
            (nm.unknown_0, nm.inner_type),
            (Some(7), wire::ChatMessage::TYPE_ID)
        );
        let wire::NetNmInner::ChatMessage(chat) = nm.inner().unwrap() else {
            panic!("not a chat line");
        };
        assert_eq!(chat.line_kind, Some(-65_536));
        assert_eq!(chat.channel, "#INFO");
        assert_eq!(chat.text.expose(), "Spawned 2 dummy beside you.");
        // Only fields 0, 7 and 9, as the official system lines: no sender, no field 10. The body
        // and envelope byte for byte as in s7-spawn-and-chat section 6.2.
        assert_eq!(
            hex(&nm.body.0),
            format!(
                "02 ff ff 07 3e 1b {} 4e 05 23 49 4e 46 4f 0f",
                hex(b"Spawned 2 dummy beside you.")
            )
        );
        let envelope: Vec<(u32, u8)> = line.fields.iter().map(|f| (f.num, f.wire)).collect();
        assert_eq!(envelope, [(0, 3), (1, 6), (2, 3)]);
        assert_eq!(
            line.field(2).unwrap().value.as_int(),
            Some(0x0838_0FE1),
            "the inner type"
        );
        assert_eq!(
            parse_system_line(&line).as_deref(),
            Some("Spawned 2 dummy beside you.")
        );
        assert_eq!(parse_system_line(&global_channel_joined(7, "x")), None);
        assert_eq!(parse_system_line(&keepalive()), None);
    }

    #[test]
    fn cells_are_the_16_aligned_origins() {
        assert_eq!(cell_origin([63.5, 85.0, 64.5]), [48, 80, 64]);
        assert_eq!(cell_origin([0.0, 15.9, 16.0]), [0, 0, 16]);
        assert_eq!(cell_origin([-0.5, -16.0, -16.5]), [-16, -16, -32]);
        assert_eq!(
            cell_origin([f32::NAN, f32::MAX, f32::MIN]),
            [0, i32::MAX, i32::MIN]
        );
    }

    #[test]
    fn mobs_are_born_in_form_a_activated_and_removed() {
        // Every name is one `!spawn` takes, and each mob borrows S1's own births.
        for mob in mobs() {
            assert!(
                mob.name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b == b'_')
            );
            assert!(mob.asset_path.starts_with("npc/"));
            assert!(
                mob.templates
                    .iter()
                    .all(|path| [FAE, SPIDER].contains(path))
            );
        }
        assert_eq!(mob("fae").unwrap().templates, [FAE]);
        assert!(mob("Fae").is_none(), "exact names");

        // A made-up override list: a transform at (66.5, 85, 3.5) and one other component.
        let mut transform = vec![0x2e, 0x0f, 0x0c, 0x34];
        for value in [66.5f32, 85.0, 3.5] {
            transform.extend(value.to_le_bytes());
        }
        transform.push(0x1e);
        let overrides = [transform, vec![0xd4, 0x01, 0x02, 0x00, 0x1e]].concat();
        let spawn = round_trip(&object_spawn(
            70_000,
            "npc/tortoise_giant",
            overrides.clone(),
            [66.5, 85.0, 3.5],
        ));
        assert_eq!(spawn.type_id, 0x0C31_A170);
        assert_eq!(
            parse_object_spawn(&spawn),
            Some(ShownObject {
                entity: 70_000,
                asset_path: Some("npc/tortoise_giant".to_owned()),
                cell: [64, 80, 0],
                position: Some([66.5, 85.0, 3.5]),
                yaw: None,
                overrides: overrides.len(),
            })
        );
        // Fields 0 to 4 as the official form-A spawn writes them: the id as wire 3, the bare
        // override list, the path, the cell with z (0) left out.
        let layout: Vec<(u32, u8)> = spawn.fields.iter().map(|f| (f.num, f.wire)).collect();
        assert_eq!(layout, [(0, 3), (1, 6), (2, 6), (3, 3), (4, 3)]);
        assert_eq!(
            spawn.field(1).unwrap().value.as_bytes().unwrap(),
            &overrides
        );
        let below = object_spawn(70_000, "npc/x", overrides.clone(), [-0.5, 85.0, -20.0]);
        let cells: Vec<(u32, u8)> = below.fields[3..].iter().map(|f| (f.num, f.wire)).collect();
        assert_eq!(cells, [(3, 2), (4, 3), (5, 2)], "negative cells as zigzag");

        // The activation: the four components, on the mob's id as wire 3.
        let activation = [
            vec![0x58, 0x02, 0x00, 0x1e],
            vec![0x26, 0x01, 0x1e],
            vec![0x0e, 0x01, 0x1e],
            vec![0x76, 0x02, 0x00, 0x1e],
        ]
        .concat();
        let update = round_trip(&object_activation(70_000, activation.clone()));
        assert_eq!(update.type_id, wire::WorldEntityUpdate::TYPE_ID);
        assert_eq!(update.field(0).unwrap().wire, 3);
        assert_eq!(
            parse_object_activation(&update),
            Some((70_000, activation.len()))
        );
        assert_eq!(
            parse_object_activation(&transform_update(1, [0.0; 3], None, None)),
            None
        );
        assert_eq!(ACTIVATION_DELAY, Duration::from_millis(40));

        let gone = round_trip(&object_despawn(70_000, [66.5, 85.0, 3.5]));
        assert_eq!(gone.type_id, 0x0460_DFBC);
        let typed = wire::WorldEntityPosition::from_raw(&gone).unwrap();
        assert_eq!(
            (typed.cell_x, typed.cell_y, typed.cell_z),
            (Some(64), Some(80), None)
        );
        assert_eq!(gone.field(0).unwrap().wire, 3);
        assert_eq!(gone.encoded_len(), 17, "14 to 22 B in S1");
        assert_eq!(parse_object_despawn(&gone), Some(70_000));
        assert_eq!(parse_object_despawn(&spawn), None);
        assert_eq!(parse_object_spawn(&gone), None);
    }

    #[test]
    fn placed_objects_spawn_from_their_prefab_with_a_transform_alone() {
        // A quarter turn: the 33-byte transform of S1's placed station, its facing the quaternion
        // (0, 0.707, 0, -0.707) (docs/research/s9-map-columns.md section 14).
        let spawn = round_trip(&placed_object_spawn(
            70_001,
            "placeable/crafting/forge_interactive",
            [-3, 85, 20],
            1,
        ));
        let overrides = spawn.field(1).unwrap().value.as_bytes().unwrap().to_vec();
        assert_eq!(&overrides[..4], [0x2e, 0x21, 0x0c, 0x34]);
        assert_eq!(overrides.len(), 2 + 33);
        assert_eq!(&overrides[16..18], [0x6c, 0x44]);
        let quaternion: Vec<f32> = overrides[18..34]
            .chunks(4)
            .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
            .collect();
        let half = std::f32::consts::FRAC_1_SQRT_2;
        for (got, want) in quaternion.iter().zip([0.0, half, 0.0, -half]) {
            assert!((got - want).abs() < 1e-6, "{quaternion:?}");
        }
        let shown = parse_object_spawn(&spawn).unwrap();
        assert_eq!(
            shown.asset_path.as_deref(),
            Some("placeable/crafting/forge_interactive")
        );
        assert_eq!(shown.position, Some([-2.5, 85.0, 20.5]));
        assert_eq!(shown.cell, [-16, 80, 16]);
        let yaw = shown.yaw.unwrap();
        assert!(
            (yaw.rem_euclid(std::f32::consts::TAU) - 3.0 * std::f32::consts::FRAC_PI_2).abs()
                < 1e-5
        );
        // Unturned: the 15-byte transform, position only.
        let plain = placed_object_spawn(70_002, "placeable/deco/plant", [0, 85, 0], 0);
        let overrides = plain.field(1).unwrap().value.as_bytes().unwrap();
        assert_eq!(&overrides[..2], [0x2e, 0x0f]);
        assert_eq!(parse_object_spawn(&plain).unwrap().yaw, None);
        // Each turn is another quarter, all four apart.
        let yaws: Vec<f32> = (0..4).map(placed_object_yaw).collect();
        assert_eq!(yaws[0], 0.0);
        assert!((yaws[2] - std::f32::consts::PI).abs() < 1e-6);
        assert!((yaws[3] - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        assert_eq!(placed_object_yaw(5), yaws[1]);
    }

    #[test]
    fn class_updates_carry_the_active_class_in_component_0x14() {
        // s1-gameplay-messages section 12.3: active_class_id = unzig(0x14.f2).
        assert_eq!(hex(&class_component(7)), "14 03 20 0e 1e");
        assert_eq!(hex(&class_component(0)), "14 03 20 00 1e");
        let update = round_trip(&class_update(70_000, 11));
        assert_eq!(update.type_id, wire::WorldEntityUpdate::TYPE_ID);
        assert_eq!(update.field(0).unwrap().wire, 3);
        assert_eq!(parse_class_update(&update), Some((70_000, 11)));
        assert_eq!(
            parse_class_update(&transform_update(1, [0.0; 3], None, None)),
            None
        );
        assert_eq!(parse_transform_update(&update), None);
        let bad: [&[u8]; 3] = [
            &[0x14, 0x03, 0x12, 0x0e, 0x1e],
            &[0x14, 0x02, 0x22, 0x0e],
            &[0x2e, 0x01, 0x1e],
        ];
        for bytes in bad {
            assert_eq!(parse_class_component(bytes), None, "{bytes:?}");
        }
    }

    #[test]
    fn the_class_switch_reply_has_the_official_sizes() {
        // s1-gameplay-messages section 4.3: 34, 40 and 45 B with a three-byte entity id.
        let entity = 70_000;
        let reply = class_switch_reply(entity, 7);
        let sizes: Vec<usize> = reply.iter().map(RawMessage::encoded_len).collect();
        assert_eq!(sizes, [34, 40, 45]);
        let names: Vec<String> = reply
            .iter()
            .map(|message| {
                let event = wire::WorldNetEvent::from_raw(message).unwrap();
                assert_eq!(event.entity_id, entity);
                assert_eq!(event.event_constant, Some(10));
                assert_eq!(message.field(0).unwrap().wire, 3);
                event.event_name
            })
            .collect();
        assert_eq!(
            names,
            [
                "PlayInitSound",
                "OnClassChangeComplete",
                "OnSubclassChangeComplete"
            ]
        );
        let sound = wire::WorldNetEvent::from_raw(&reply[0]).unwrap();
        assert_eq!(
            net_event::parse_params(&sound.params.bytes).unwrap(),
            [Param::Int(7)]
        );
        // Confirm is 35 B with a three-byte entity id (s1-gameplay-messages section 3.1).
        let confirm = confirm_event(entity, 1234.5);
        assert_eq!(confirm.encoded_len(), 35);
        let event = wire::WorldNetEvent::from_raw(&confirm).unwrap();
        assert_eq!(
            (event.event_name.as_str(), event.event_constant),
            ("Confirm", Some(28))
        );
        assert_eq!(
            net_event::parse_params(&event.params.bytes).unwrap(),
            [Param::F64(1234.5)]
        );
    }

    #[test]
    fn local_player_loaded_is_a_wire_3_varint() {
        let message = round_trip(&local_player_loaded(1));
        assert_eq!(message.fields[0].wire, 3, "P1 only accepts wire 3");
        assert_eq!(parse_local_player_loaded(&message), Some(1));
    }

    #[test]
    fn the_parse_limits_are_strict_before_login() {
        assert_eq!(PRE_AUTH_LIMITS, ParseLimits::PRE_AUTH);
        let (pre, game) = (PRE_AUTH_LIMITS, IN_GAME_LIMITS);
        assert!(pre.max_fields < game.max_fields);
        assert!(pre.max_messages < game.max_messages);
        assert!(pre.max_depth <= game.max_depth);
        // Every login message fits the strict preset: WORLD_LOGIN has the most fields.
        let ticket = trove_codec::mint_local_ticket(
            12_345_678,
            "marker@example.invalid",
            time::macros::datetime!(2099-01-01 0:00 UTC),
        );
        let login = wire::WorldLogin {
            account_id: 12_345_678,
            resp1_token: 1 << 40,
            unknown_2: 1,
            client_constant: Some(20_000_004),
            session_nonce: -5,
            signature: ticket.signature().clone(),
            ticket_xml: ticket.xml().clone(),
            unknown_fields: Vec::new(),
        }
        .to_raw();
        assert!(wire::WorldLogin::from_raw_with(&login, pre).is_ok());
    }
}
