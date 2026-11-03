// Client behaviour ported from NepoOwen/trove-network-client (MIT, Copyright (c) 2026 NepoOwen, commit
// aa286acc11c8436e4ac7015558404b04848be644) through docs/research/p1-message-layer.md and
// docs/research/p1-frame-layer.md; re-implemented from those notes, no code copied. See
// THIRD_PARTY_NOTICES.md.

//! Every protocol behaviour this client relies on, in one place, each with its source.
//!
//! The client mirrors what the real client of build 103-455 did in the S1 capture (session
//! `20261019T153155Z_s1`), so that a server it logs in to is exercised the way the real client
//! exercises it. Where S1 is silent, the prior-art client P1 (build 103-453) and static analysis
//! fill in. The sources, through these notes:
//!
//! - "login §N": `docs/research/s2b-s7a-login-anatomy.md` section N (S1);
//! - "game §N": `docs/research/s1-gameplay-messages.md` section N (S1);
//! - "capture §N": `docs/research/s1-capture-results.md` section N (S1);
//! - "msg §N": `docs/research/p1-message-layer.md` section N (P1);
//! - "frame §N": `docs/research/p1-frame-layer.md` section N (P1);
//! - "ticket §N": `docs/research/glyph-ticket-and-handoff.md` section N.
//!
//! Each item names its source. OBSERVED marks what S1 showed, INFERRED a choice the sources do not
//! settle, with the reason next to it. Spike S4 (the real client against troved) checks the server
//! side of the same conversation. The state machine in `machine.rs` only asks the questions
//! answered here. `docs/flows.md` walks through the whole conversation with troved, both sides.
//!
//! Summary of what the client does:
//!
//! | Step | Behaviour | Source |
//! |---|---|---|
//! | AS | `AUTH_HANDSHAKE {0: version, 1: "1", 2: 1}`, one flag-0 frame | login §2.1 |
//! | AS | accept the version when `AUTH_HANDSHAKE_ACK` has any field 0 (S1: `{0: 1}`) | msg §3.1, login §2.1 |
//! | AS | `AUTH_LOGIN {0: ticket XML, 1: signature, 2: account id (wire 3), 3: client constant, 4: 1}` as a login pair | login §2.2 |
//! | any | compressed frames use zlib level 1 (header `78 01`) | login §8 |
//! | AS | `AUTH_RESP1` field 0, as it stood when the world assignment arrived, is `WORLD_LOGIN` field 1 | msg §3.1, login §7 |
//! | AS | on `AUTH_RESP2 {1, 2}`: `SD_LOGIN_FOLLOWUP {0: account id, 1: RESP2 field 1, 2: client constant, 4: 1}` as a raw pair | login §2.3 |
//! | AS | on `NM_RECV_LOGIN`: `SD_SET_PRESENCE {0: 1}` and `SD_SET_LANGUAGE`; on `NM_USERNAME`: the global `CHANNEL_JOIN`; one flag-0 frame each | login §1.1, §2.6 |
//! | AS | the world assignment is `NM_WORLD_INFO {1: "<host>:<port>", 2: world id, 4: world kind}`; the host is an IP literal or a host name, both through the guard | login §3.1 (see [`world_assignment`]) |
//! | AS | the chat channels `NET_NM` joins and leaves are kept, in order | login §3.2 |
//! | AS | each `NET_KEEPALIVE` gets the clock ping `AUTH_PING {0: f64}`; the server's answer is taken | login §3.5 (see [`KeepalivePolicy`]) |
//! | AS | a later, different world assignment is reported, not followed | INFERRED (see [`world_assignment`]) |
//! | AS | the logout notice `AUTH_LOGOUT {0: 1}` (exit) or `{0: 2}` (log off) before the connections close | login §3.4 (see [`Logout`]) |
//! | world | `WORLD_HANDSHAKE {0: version, 1: "1", 2: account id, 3: email, 4: 1}`; on an accepting ack `WORLD_HANDSHAKE_DONE` | login §5 |
//! | world | the first `WORLD_PRE_CHALLENGE` is answered with `WORLD_LOGIN {0, 1: token, 2: 1, 4: client constant, 5: nonce, 6, 7}` as a login pair, no empty frame | login §4.1, §5 |
//! | world | `WORLD_LOGIN_FINISHED` field 0, a result, refuses the login with any code but 0 (FACT: the 103-457 handler `FUN_14043b5d0`; not seen in S1); field 1 is the map-data token | msg §3.2, login §5 |
//! | mapdata | connect to the world socket's peer IP and port; `WORLD_POST_LOGIN_ACK {0: account id, 1: nonce, 2: token}` | login §5 |
//! | mapdata | each map-data ping (0x0D5E6671) is echoed byte for byte | capture §4.2 |
//! | mapdata | in game, `WORLD_MAP_DATA`, `MAPDATA_COLUMN_NOTICE` and `MAPDATA_BLOCK_CHANGE` are reported with their fields; the column blob is not read | s9-map-columns §1, §6 (see [`map_event`]) |
//! | world | on `WORLD_POST_LOGIN_ACK_ACK`: `WORLD_CHANNEL_JOIN {0: world id}` and `WORLD_CHANNEL_JOIN2 {0: 192}` | login §3.2, §5 |
//! | world | `WORLD_READY` once, when the first `WORLD_DATA` and the first `WORLD_MAP_DATA` are both in, or 1.5 s after that `WORLD_DATA` | login §4.1; msg §3.2 for the timer |
//! | world | `WORLD_LOCAL_PLAYER_LOADED` field 0 (wire 3, non-zero) is the own entity, field 2 its whole state with the own position | game §3.4, §12 |
//! | world | in game once `WORLD_READY` went out and the own entity is known | INFERRED (see [`IN_GAME_NEEDS_LOCAL_PLAYER`]) |
//! | world, mapdata | no keepalive is expected or answered there | capture §4.2 |
//! | any | `WORLD_XC_CHALLENGE` ends the session: our server never challenges | docs/03 §2.5, task brief |
//! | world | movement: the `MovementUpdate` net event (position, velocity, clock, interval), field 4 = 28 | game §3.1 (see [`NetEvent::movement_update`]) |
//! | world | class switch: `SetClass (int class, uint 0)`, field 4 = 10; the replies `PlayInitSound`, `OnClassChangeComplete`, `OnSubclassChangeComplete` | game §4 (see [`class_reply`]) |
//! | world | interactions and item RPCs, field 4 of an RPC the item's container | s7-net-events §7.1, §9.1 (see [`NetEvent::begin_interaction`], [`NetEvent::item_rpc`]) |
//! | world | non-player entities arrive by `WORLD_SPAWN_ENTITY` and leave by `WORLD_ENTITY_POSITION`; players arrive by `WORLD_PLAYER_FULL_DATA`, their entity zlib-compressed in it, and leave by `WORLD_PLAYER_REMOVED` | game §5, §12.1 (see [`player_position`]) |
//! | world | others move through `WORLD_ENTITY_UPDATE` component 0x2E; another player's class is its component 0x14 field 2 | game §3.2, §12.3 (see [`update_transform`], [`update_active_class`]) |
//! | world | entities and update runs are read through trove-entity, against the component schema read from the 103-457 client: an entity's bodies whole, an update's and a form-A spawn's as deltas; a body that does not read fails only itself, and the framing must read to its end | `protocol/components/p1-103-457.yaml` (see [`entity_transform`]) |
//! | world | net event parameters through the codec troved and trove-tools share: kinds 0, 1 and 3 to 12, kind 11 a list of tagged parameters | game §3.3, s7-net-events §3.1 (see [`trove_codec::netevent`]) |
//! | any | a server message is parsed within 2^20 fields, nested ones included, and 8 nested levels; a body over the field limit ends the session with a limit error | INFERRED (see [`MAX_FIELDS_PER_MESSAGE`]) |
//!
//! Integers go out by trove-codec's value rule, except that the client leaves out fields whose
//! value is 0, as the official encoders do (game §8.3).

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use bytes::Bytes;
use flate2::{Decompress, FlushDecompress, Status};
use serde::{Serialize, Serializer};
use trove_codec::{Message, ParseLimits, RawField, RawMessage, RawValue};
use trove_entity::{ComponentView, EntityView, UpdateView, Val};
use trove_frame::Flag;
use zeroize::Zeroize;

use crate::config::Limits;
use crate::event::{CellChange, ColumnBlob, Event};
use crate::guard::{Host, is_host_name};
use crate::identity::TestIdentity;
use crate::trace::{Conn, FrameKind};

/// The generated message types of the schema set this client speaks
/// (`protocol/schemas/exe-103-457`).
/// A new schema set means a new `use` here.
pub use trove_codec::generated::exe_103_457 as msgs;

// ---------------------------------------------------------------------------------------------
// Parse limits
// ---------------------------------------------------------------------------------------------

/// Most fields one server message may hold, its nested sequences, structs and lists included: the
/// default of [`Limits::max_fields_per_message`], trove-codec's `ParseLimits::max_fields`.
///
/// INFERRED, sized for real traffic. The largest messages S1 showed are single byte fields
/// (`WORLD_LOCAL_PLAYER_LOADED` field 2, about 500 KB; a `WORLD_MAP_DATA` column), and the largest
/// field lists are envelope inners such as the social list (login §2.5). 2^20 fields cost at most
/// 48 MiB of parse memory for one message, the order of the 32 MiB inflated payload one frame may
/// carry; an unbounded parse of such a payload could take 1.5 GiB. A message, or a `NET_NM` inner
/// body, holding more fields ends the session with a limit error that names the limit, which
/// [`Limits`] can raise. trove-codec's strict pre-authentication preset (`ParseLimits::PRE_AUTH`)
/// is meant for troved's side of a login and would refuse ordinary server traffic, so this client
/// uses it nowhere.
pub const MAX_FIELDS_PER_MESSAGE: usize = 1 << 20;

/// Most levels of nested field sequences, structs and lists read below a server message's body:
/// the default of [`Limits::max_nesting_depth`], trove-codec's `ParseLimits::max_depth`. INFERRED:
/// the deepest this client reads is a `NET_NM` inner body, one level down; the rest is headroom for
/// the wire-23 structs and wire-31 lists inside it (game §8.2).
pub const MAX_NESTING_DEPTH: usize = 8;

/// The parse limits of the readers below when they are called without any: those of the default
/// [`Limits`]. The session applies its configured ones.
#[must_use]
pub fn default_parse_limits() -> ParseLimits {
    Limits::default().parse_limits()
}

// ---------------------------------------------------------------------------------------------
// Frames of outgoing messages
// ---------------------------------------------------------------------------------------------

/// How one outgoing message is put into frames (frame §2, msg §4.4; login §8 shows the real
/// client using the same three builders).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SendFraming {
    /// One flag-0 frame (P1 `build_game`).
    Plain,
    /// A 16-byte empty flag-0 lead frame, then the message compressed in a flag-1 frame (P1
    /// `build_login`).
    LoginPair,
    /// A 16-byte empty flag-1 lead frame, then the message in a flag-0 frame (P1
    /// `build_login_raw`).
    RawPair,
}

impl SendFraming {
    /// The frames this framing produces, as `(flag, carries the message)` pairs in wire order.
    #[must_use]
    pub fn frames(self) -> &'static [(Flag, bool)] {
        match self {
            Self::Plain => &[(Flag::Plain, true)],
            Self::LoginPair => &[(Flag::Plain, false), (Flag::Deflated, true)],
            Self::RawPair => &[(Flag::Deflated, false), (Flag::Plain, true)],
        }
    }

    /// The trace label.
    #[must_use]
    pub fn kind(self) -> FrameKind {
        match self {
            Self::Plain => FrameKind::Plain,
            Self::LoginPair => FrameKind::LoginPair,
            Self::RawPair => FrameKind::RawPair,
        }
    }
}

/// Everything the client sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Outgoing {
    /// `AUTH_HANDSHAKE`.
    AuthHandshake,
    /// `AUTH_LOGIN`.
    AuthLogin,
    /// `AUTH_SESSION_DATA` carrying `SD_LOGIN_FOLLOWUP`.
    LoginFollowup,
    /// `AUTH_SESSION_DATA` carrying anything else: presence, language, the global channel join.
    SessionData,
    /// `AUTH_PING`, the answer to a keepalive.
    AuthPing,
    /// `AUTH_LOGOUT`.
    Logout,
    /// `WORLD_HANDSHAKE`.
    WorldHandshake,
    /// `WORLD_HANDSHAKE_DONE`.
    WorldHandshakeDone,
    /// `WORLD_LOGIN`.
    WorldLogin,
    /// `WORLD_POST_LOGIN_ACK` (map-data connection).
    PostLoginAck,
    /// The echo of a `MAPDATA_PING`.
    MapDataPingEcho,
    /// `WORLD_CHANNEL_JOIN`.
    ChannelJoin,
    /// `WORLD_CHANNEL_JOIN2`.
    ChannelJoin2,
    /// `WORLD_READY`.
    WorldReady,
    /// `WORLD_NET_EVENT`.
    NetEvent,
    /// `WORLD_COLUMN_REQUEST`.
    ColumnRequest,
}

/// How each outgoing message is framed.
///
/// OBSERVED (login §8): login pairs for the logins, a raw pair for the follow-up (and for the first
/// XC response, which this client never sends), one flag-0 frame for everything else. There is no
/// empty frame before `WORLD_LOGIN`, which P1 sends.
#[must_use]
pub const fn framing(out: Outgoing) -> SendFraming {
    match out {
        Outgoing::AuthLogin | Outgoing::WorldLogin => SendFraming::LoginPair,
        Outgoing::LoginFollowup => SendFraming::RawPair,
        Outgoing::AuthHandshake
        | Outgoing::SessionData
        | Outgoing::AuthPing
        | Outgoing::Logout
        | Outgoing::WorldHandshake
        | Outgoing::WorldHandshakeDone
        | Outgoing::PostLoginAck
        | Outgoing::MapDataPingEcho
        | Outgoing::ChannelJoin
        | Outgoing::ChannelJoin2
        | Outgoing::WorldReady
        | Outgoing::NetEvent
        | Outgoing::ColumnRequest => SendFraming::Plain,
    }
}

/// zlib level of the client's compressed frames: both directions of S1 deflate at level 1, header
/// `78 01` (login §8), as P1's deflater does (frame §4). Our servers inflate any level.
pub const DEFLATE_LEVEL: u32 = 1;

/// The connection each outgoing message goes on (msg §2.1, §3; login §1 to §5).
#[must_use]
pub const fn connection(out: Outgoing) -> Conn {
    match out {
        Outgoing::AuthHandshake
        | Outgoing::AuthLogin
        | Outgoing::LoginFollowup
        | Outgoing::SessionData
        | Outgoing::AuthPing
        | Outgoing::Logout => Conn::As,
        Outgoing::PostLoginAck | Outgoing::MapDataPingEcho => Conn::MapData,
        Outgoing::WorldHandshake
        | Outgoing::WorldHandshakeDone
        | Outgoing::WorldLogin
        | Outgoing::ChannelJoin
        | Outgoing::ChannelJoin2
        | Outgoing::WorldReady
        | Outgoing::NetEvent
        | Outgoing::ColumnRequest => Conn::World,
    }
}

/// The value of an integer field as the official encoders write it: `None`, so the field is left
/// out, when it is 0 (game §8.3).
fn nonzero<T: Default + PartialEq>(value: T) -> Option<T> {
    (value != T::default()).then_some(value)
}

// ---------------------------------------------------------------------------------------------
// Handshakes
// ---------------------------------------------------------------------------------------------

/// `AUTH_HANDSHAKE`. The version string is the profile's `version_check.value`; all five
/// handshakes of S1 sent `STABLE-103-455` (H11, login §3.3). Fields 1 and 2 are the constants `"1"`
/// and `1`, byte-identical to the schema example in S1 (login §2.1).
#[must_use]
pub fn auth_handshake(version: &str) -> RawMessage {
    msgs::AuthHandshake {
        version: version.to_owned(),
        ..Default::default()
    }
    .to_raw()
}

/// Whether a handshake ack accepts the version: P1 only checks that some field 0 is present,
/// whatever its wire (msg §3.1 for the AS, §3.2 for the world). Both official acks were `{0: 1}`
/// (login §2.1, §5). How the official server refuses a version was never seen (login §12, item 1),
/// so a missing field 0, P1's reading, is the only rejection this client knows.
/// `AUTH_VERSION_ERROR`, which P1 names, turned out to be the client's logout notice (login §3.4).
#[must_use]
pub fn handshake_accepted(ack: &RawMessage) -> bool {
    ack.fields.iter().any(|f| f.num == 0)
}

// ---------------------------------------------------------------------------------------------
// AS login
// ---------------------------------------------------------------------------------------------

/// `AUTH_LOGIN` field 3, `SD_LOGIN_FOLLOWUP` field 2 and `WORLD_LOGIN` field 4: one client-side
/// value, the same in all five logins of S1 (login §2.2, §7). Its meaning is UNKNOWN, and the real
/// value is a secret that never appears here: this is a fake value of our own. A server must not
/// tie it to anything (login §11).
pub const CLIENT_CONSTANT: u64 = 0x7E57_C0DE;

/// `AUTH_LOGIN {0: ticket XML, 1: signature, 2: account id, 3: client constant, 4: 1}` with the
/// minted ticket (login §2.2, ticket §6.1). The account id always travels as wire 3 (the schema's
/// `force_wire: varint`). Fields 0, 1 and 3 are secrets.
#[must_use]
pub fn auth_login(identity: &TestIdentity) -> RawMessage {
    msgs::AuthLogin {
        ticket_xml: identity.ticket().xml().clone(),
        signature: identity.ticket().signature().clone(),
        account_id: identity.account_id(),
        client_constant: nonzero(CLIENT_CONSTANT),
        ..Default::default()
    }
    .to_raw()
}

/// An integer field's value, any integer wire.
fn int_value(field: &RawField) -> Option<i128> {
    field.value.as_int()
}

/// `AUTH_RESP1`'s token: the first field 0 as an integer of any integer wire (P1 keeps the first
/// field 0; msg §3.1). `None` when absent or not an integer (P1 would use 0). S1: one new token per
/// AS login, reused by every world login of the session (login §7).
#[must_use]
pub fn resp1_token(resp1: &RawMessage) -> Option<i64> {
    let field = resp1.fields.iter().find(|f| f.num == 0)?;
    match field.value {
        // P1 stores the token as i64, so a wire-3 value above i64::MAX wraps (msg §3.1).
        RawValue::Varint(v) => Some(v as i64),
        RawValue::Zigzag(v) => Some(v),
        RawValue::Zero => Some(0),
        RawValue::One => Some(1),
        _ => None,
    }
}

/// `AUTH_RESP2` field 1, the per-login value the follow-up carries back (login §2.3), as an
/// unsigned integer of any integer wire. `None` when absent, negative or not an integer; the
/// follow-up then leaves its field 1 out. Field 2 is echoed nowhere (login §7).
#[must_use]
pub fn followup_token(resp2: &RawMessage) -> Option<u64> {
    let field = resp2.fields.iter().find(|f| f.num == 1)?;
    u64::try_from(int_value(field)?).ok()
}

/// `AUTH_SESSION_DATA {1: SD_LOGIN_FOLLOWUP, 2: its type}`, the follow-up the real client sends 6
/// to 31 ms after `AUTH_RESP2`: `{0: account id (wire 3), 1: AUTH_RESP2 field 1, 2: the client
/// constant, 4: 1}`, re-encoded rather than copied (login §2.3). P1 copies 10 raw bytes of
/// `AUTH_RESP2` instead, which the real client does not.
#[must_use]
pub fn login_followup(account_id: u64, followup_token: Option<u64>) -> RawMessage {
    let mut followup = msgs::SdLoginFollowup {
        account_id: Some(account_id),
        followup_token: followup_token.and_then(nonzero),
        client_constant: nonzero(CLIENT_CONSTANT),
        unknown_4: Some(1),
        ..Default::default()
    };
    let raw = msgs::AuthSessionData::wrap(followup.clone()).to_raw();
    // The token is a session value: scrub the copies this function made.
    if let Some(token) = followup.followup_token.as_mut() {
        token.zeroize();
    }
    raw
}

/// The language code the client announces in `SD_SET_LANGUAGE` and puts into its global channel
/// (login §2.6: a two-letter code). INFERRED: any code works for our server; English is ours.
pub const LANGUAGE: &str = "en";

/// The global chat channel the client asks to join, `Global_<name>#<language>` (login §2.6, §3.2).
/// The real name part is not reproduced; `Test` is a placeholder of our own.
pub const GLOBAL_CHANNEL: &str = "Global_Test#en";

/// `AUTH_SESSION_DATA` carrying `SD_SET_PRESENCE {0: 1}`, which the real client sends 6 to 20 ms
/// after `NM_RECV_LOGIN` (login §1.1, §2.6; INFERRED to mean "online").
#[must_use]
pub fn set_presence() -> RawMessage {
    msgs::AuthSessionData::wrap(msgs::SdSetPresence {
        unknown_0: Some(true),
        unknown_fields: Vec::new(),
    })
    .to_raw()
}

/// `AUTH_SESSION_DATA` carrying `SD_SET_LANGUAGE {0: language}`, right after the presence (login
/// §1.1).
#[must_use]
pub fn set_language(language: &str) -> RawMessage {
    msgs::AuthSessionData::wrap(msgs::SdSetLanguage {
        language: language.to_owned(),
        unknown_fields: Vec::new(),
    })
    .to_raw()
}

/// `AUTH_SESSION_DATA` carrying `CHANNEL_JOIN {0: channel}`, the request to join the global chat
/// channel, sent after `NM_USERNAME` (login §1.1, §2.6). The server confirms it with a `NET_NM`
/// `CHANNEL_JOIN` 0.2 to 0.3 s later; the client does not wait for that.
#[must_use]
pub fn global_channel_join(channel: &str) -> RawMessage {
    msgs::AuthSessionData::wrap(msgs::ChannelJoin {
        channel_name: channel.to_owned(),
        ..Default::default()
    })
    .to_raw()
}

/// `AUTH_SESSION_DATA` carrying `SD_SEND_CHAT` holding `CHAT_MESSAGE {7: text, 9: channel, 10:
/// true}`, a chat line as the client sends it on the AS (OBSERVED, S1).
#[must_use]
pub fn chat_line(text: &str, channel: &str) -> RawMessage {
    msgs::AuthSessionData::wrap(msgs::SdSendChat {
        chat: msgs::ChatMessage {
            text: trove_codec::Secret::new(text.to_owned()),
            channel: channel.to_owned(),
            unknown_10: Some(true),
            ..Default::default()
        },
        ..Default::default()
    })
    .to_raw()
}

/// The game menu's hub entry, a net event on the own player (FACT, its sender `FUN_1408cc8e0`).
pub const ASSIGN_TO_HUB_WORLD: &str = "AssignToHubWorld";

/// `SD_ATLAS_JOIN` field 9, the data centre's location string: four bytes in S1 (OBSERVED,
/// docs/research/w1-world-change-and-atlas.md section 3.1); a placeholder of our own.
pub const ATLAS_LOCATION: &[u8] = b"test";

/// `AUTH_SESSION_DATA` carrying `SD_ATLAS_JOIN`, the atlas's join of an item: field 0 its id, 1
/// the account, 3 its level (left out at 0), 8 -1, 9 the location, 10 true, and 17 1 for an item
/// of type 14, one of the atlas's other worlds (FACT, the atlas's builder; S1's form OBSERVED,
/// w1 section 3.1).
#[must_use]
pub fn atlas_join(item_id: i32, account_id: u64, level: i32, other_world: bool) -> RawMessage {
    msgs::AuthSessionData::wrap(msgs::SdAtlasJoin {
        unknown_0: Some(item_id),
        account_id: Some(account_id),
        unknown_3: (level != 0).then_some(level),
        unknown_4: (level != 0).then_some(level),
        unknown_8: Some(-1),
        unknown_9: Bytes::from_static(ATLAS_LOCATION),
        unknown_10: Some(true),
        unknown_17: other_world.then_some(1),
        ..Default::default()
    })
    .to_raw()
}

/// `AUTH_SESSION_DATA` carrying `SD_JOIN_WORLD {0: 2}`, the atlas's join of its hub item (FACT,
/// w1 section 3.2). Built from its fields: the typed form asks for a field 2 the atlas leaves out.
#[must_use]
pub fn hub_join() -> RawMessage {
    let fields = [RawField::uint(0, 2)];
    msgs::AuthSessionData {
        body: trove_codec::EnvelopePayload::from_fields(&fields),
        inner_type: Some(msgs::SdJoinWorld::TYPE_ID),
        ..Default::default()
    }
    .to_raw()
}

// ---------------------------------------------------------------------------------------------
// World assignment (NET_NM)
// ---------------------------------------------------------------------------------------------

/// A world server address taken from `NM_WORLD_INFO`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct WorldAddress {
    /// IP literal or host name.
    pub host: Host,
    /// TCP port, never 0.
    pub port: u16,
}

impl std::fmt::Display for WorldAddress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.host, self.port)
    }
}

/// What `NM_WORLD_INFO` assigns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldAssignment {
    /// Where the world server is.
    pub address: WorldAddress,
    /// The world id, field 2: negative in S1, and also the channel (login §3.2). `None` when the
    /// field is absent, which the official encoders write for 0.
    pub world_id: Option<i64>,
    /// The world kind, field 4: 10 for the hub and 12 for an adventure world in S1 (INFERRED
    /// meaning).
    pub world_kind: Option<u32>,
}

/// Longest address text quoted in an error.
const MAX_QUOTED_ADDRESS: usize = 96;

/// Reads the world assignment of `NM_WORLD_INFO` (login §3.1):
/// `{1: "<host>:<port>", 2: world id, 3: "*", 4: world kind, 6: -1, 7: 32}`. Fields 3, 6 and 7 are
/// not used.
///
/// The address is one string, the port the digits after the last `:`. S1 only showed
/// `trovegame.com` host names, which the client resolves through DNS. INFERRED, so that troved can
/// hand out what it has: the host may also be an IPv4 literal, an IPv6 literal with or without
/// brackets, or a single-label name. Every address goes through the destination guard before any
/// connection, and a host name is resolved once.
///
/// A later `NM_WORLD_INFO` naming another address is a world change on the official server
/// (login §6). After a `WORLD_TRANSFER` this client follows it with a new world login on the
/// session's token ([`crate::Event::WorldChanged`]); without one it reports it as
/// [`crate::Event::WorldReassigned`] and stays where it is (INFERRED choice).
///
/// # Errors
///
/// The address text, cut to 96 characters, when it is not `<host>:<port>` with a port from 1 to
/// 65535.
pub fn world_assignment(info: &msgs::NmWorldInfo) -> Result<WorldAssignment, String> {
    let text = info.address.trim();
    match parse_address(text) {
        Some(address) => Ok(WorldAssignment {
            address,
            world_id: info.world_id.and_then(nonzero),
            world_kind: info.world_kind,
        }),
        None => Err(text.chars().take(MAX_QUOTED_ADDRESS).collect()),
    }
}

/// `<host>:<port>` with an IPv4 literal, an IPv6 literal (bracketed or not) or a host name, and a
/// port from 1 to 65535.
fn parse_address(text: &str) -> Option<WorldAddress> {
    if let Ok(addr) = text.parse::<SocketAddr>() {
        return (addr.port() != 0).then(|| WorldAddress {
            host: Host::Ip(addr.ip()),
            port: addr.port(),
        });
    }
    let (host, port) = text.rsplit_once(':')?;
    if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let port = port.parse::<u16>().ok().filter(|&port| port != 0)?;
    let host = if let Ok(v4) = host.parse::<Ipv4Addr>() {
        Host::Ip(IpAddr::V4(v4))
    } else if let Ok(v6) = host.parse::<Ipv6Addr>() {
        Host::Ip(IpAddr::V6(v6))
    } else if is_host_name(host) {
        Host::Name(host.to_owned())
    } else {
        return None;
    };
    Some(WorldAddress { host, port })
}

/// Most chat channels kept (ours): S1 shows three at a time, the world, say and global channels.
pub const MAX_CHAT_CHANNELS: usize = 16;

// ---------------------------------------------------------------------------------------------
// World connection
// ---------------------------------------------------------------------------------------------

/// `WORLD_HANDSHAKE {0: version, 1: "1", 2: account id, 3: email, 4: 1}` (msg §3.2; login §5
/// confirms it).
#[must_use]
pub fn world_handshake(version: &str, identity: &TestIdentity) -> RawMessage {
    msgs::WorldHandshake {
        version: version.to_owned(),
        account_id: identity.account_id(),
        email: identity.email().clone(),
        ..Default::default()
    }
    .to_raw()
}

/// `WORLD_HANDSHAKE_DONE`, empty (msg §3.2, login §5).
#[must_use]
pub fn world_handshake_done() -> RawMessage {
    msgs::WorldHandshakeDone::default().to_raw()
}

/// A fresh session nonce for `WORLD_LOGIN` field 5 and `WORLD_POST_LOGIN_ACK` field 1: a random
/// 32-bit value read as signed, so negative values travel as zigzag (msg §3.2; P1 draws it from
/// `mt19937`; S1 shows a new one per world login, login §7). Falls back to a clock-derived value
/// if the OS random source fails.
#[must_use]
pub fn session_nonce() -> i32 {
    match getrandom::u32() {
        Ok(value) => value as i32,
        Err(_) => {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.subsec_nanos());
            (nanos ^ std::process::id().rotate_left(16)) as i32
        }
    }
}

/// `WORLD_LOGIN {0: account id, 1: AUTH_RESP1 token, 2: 1, 4: client constant, 5: nonce, 6:
/// signature, 7: ticket XML}` (login §5, ticket §6.2). Field 4 is new against P1.
#[must_use]
pub fn world_login(identity: &TestIdentity, resp1_token: i64, nonce: i32) -> RawMessage {
    let mut message = msgs::WorldLogin {
        account_id: identity.account_id(),
        resp1_token,
        client_constant: nonzero(CLIENT_CONSTANT),
        session_nonce: i64::from(nonce),
        signature: identity.ticket().signature().clone(),
        ticket_xml: identity.ticket().xml().clone(),
        ..Default::default()
    };
    let raw = message.to_raw();
    // The ticket and signature are `Secret`s, zeroed when `message` drops; the tokens are not.
    message.resp1_token.zeroize();
    message.session_nonce.zeroize();
    raw
}

/// The outcome of `WORLD_LOGIN_FINISHED` (msg §3.2, login §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginFinished {
    /// Field 0, a result, carries a code other than 0: the 103-457 client's handler of the message
    /// (`FUN_14043b5d0`) takes its failure branch on it, which raises `$GSRejectedLogin`, and reads
    /// nothing else of the field (FACT, docs/refactor.md step 1.6). P1's refusal `00 00` reads as
    /// code 1. The official failure was not seen in S1.
    Refused,
    /// Anything else, including a missing field 0, the official success form `{1: token}`. The
    /// token is the last field 1 of any integer wire, 0 when absent (P1 keeps the last match and
    /// defaults to 0).
    Accepted {
        /// The token for `WORLD_POST_LOGIN_ACK` field 2.
        token: i64,
    },
}

/// Reads `WORLD_LOGIN_FINISHED` as the 103-457 client does: refused when its first field 0 is a
/// result whose code is not 0, accepted otherwise (FACT, the handler `FUN_14043b5d0`); the message
/// arrives split under the schema set's hints, which read field 0 as a result. The token is read
/// the way P1 reads it (msg §3.2).
#[must_use]
pub fn login_finished(msg: &RawMessage) -> LoginFinished {
    let refused = msg
        .fields
        .iter()
        .find(|f| f.num == 0)
        .and_then(|f| f.value.as_result())
        .is_some_and(|result| result.code != 0);
    if refused {
        return LoginFinished::Refused;
    }
    let token = msg
        .fields
        .iter()
        .rev()
        .find(|f| f.num == 1)
        .and_then(|f| match f.value {
            RawValue::Varint(v) => Some(v as i64),
            RawValue::Zigzag(v) => Some(v),
            RawValue::Zero => Some(0),
            RawValue::One => Some(1),
            _ => None,
        })
        .unwrap_or(0);
    LoginFinished::Accepted { token }
}

/// `WORLD_POST_LOGIN_ACK {0: account id, 1: nonce, 2: login-finished token}`, the first message
/// on the map-data connection (msg §3.3, §4.6; login §5 confirms it).
#[must_use]
pub fn post_login_ack(account_id: u64, nonce: i32, token: i64) -> RawMessage {
    let mut message = msgs::WorldPostLoginAck {
        account_id,
        session_nonce: i64::from(nonce),
        login_finished_token: token,
        unknown_fields: Vec::new(),
    };
    let raw = message.to_raw();
    message.session_nonce.zeroize();
    message.login_finished_token.zeroize();
    raw
}

/// The map-data connection goes to the world socket's numeric peer address and the same port
/// (msg §3.2, frame §7; login §4.1: the real client did so 3 to 26 ms after
/// `WORLD_LOGIN_FINISHED`).
#[must_use]
pub fn mapdata_target(world_peer: SocketAddr) -> SocketAddr {
    world_peer
}

/// `WORLD_CHANNEL_JOIN {0: world id}`: the world id of `NM_WORLD_INFO` field 2, negative and
/// zigzag in S1 (login §3.2). A world id of 0 leaves the field out, as the official encoders do.
#[must_use]
pub fn channel_join(world_id: i64) -> RawMessage {
    msgs::WorldChannelJoin {
        channel_id: nonzero(world_id),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// The constant of `WORLD_CHANNEL_JOIN2`: 192 in all three joins of S1 (login §3.2), where P1
/// sends 210. Its meaning is UNKNOWN.
pub const CHANNEL_JOIN2_CONSTANT: u32 = 192;

/// `WORLD_CHANNEL_JOIN2 {0: 192}`, right after `WORLD_CHANNEL_JOIN` (login §5).
#[must_use]
pub fn channel_join2() -> RawMessage {
    msgs::WorldChannelJoin2 {
        unknown_0: CHANNEL_JOIN2_CONSTANT,
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// `WORLD_READY`, empty, at most once per world connection (msg §3.2, login §5).
#[must_use]
pub fn world_ready() -> RawMessage {
    msgs::WorldReady::default().to_raw()
}

/// `WORLD_COLUMN_REQUEST {0: x, 1: z}`, on the world connection: the real client asks for the map
/// column at that origin when it lacks it while it holds the four beside it, 2.5 s after it saw
/// the gap and again while the gap lasts (FACT, its builder `FUN_140525c60`,
/// docs/research/protocol-map/world.md section 2.4). Not in S1, so whether it leaves a 0 out is
/// UNKNOWN; here it does, as the official encoders do (game §8.3).
#[must_use]
pub fn column_request(x: i32, z: i32) -> RawMessage {
    msgs::WorldColumnRequest {
        unknown_0: nonzero(x),
        unknown_1: nonzero(z),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// P1 sends `WORLD_READY` this long after the first `WORLD_DATA` unless `WORLD_MAP_DATA` made it
/// go out first (msg §3.2). The default of [`crate::ClientConfig::ready_delay`]. S1: the real
/// client always waited for `WORLD_DATA` and then the first map batch, 1.2 to 2.0 s after
/// `WORLD_DATA` (login §4.1); the timer only matters for a server that sends no map data. Unlike
/// P1, which answers map data alone, this client never sends `WORLD_READY` before `WORLD_DATA`.
pub const READY_DELAY: Duration = Duration::from_millis(1500);

/// The own entity id from `WORLD_LOCAL_PLAYER_LOADED`: the last field 0 on wire 3, if non-zero
/// (P1 reads only wire 3 and ignores 0; msg §3.2). S1: wire 3 in all three logins (game §10).
#[must_use]
pub fn local_player_entity(msg: &RawMessage) -> Option<u64> {
    msg.fields
        .iter()
        .rev()
        .find_map(|f| match (f.num, &f.value) {
            (0, RawValue::Varint(v)) => Some(*v),
            _ => None,
        })
        .filter(|&id| id != 0)
}

/// The own position from `WORLD_LOCAL_PLAYER_LOADED` field 2, the player's whole entity: the
/// position of its transform component (game §3.4, §12.3). The real client learns where it is
/// from this, not from a spawn. `None` when the field is absent or holds no readable transform.
#[must_use]
pub fn local_player_position(msg: &RawMessage) -> Option<Vec3> {
    let entity = msg.field(2)?.value.as_bytes()?;
    entity_transform(entity)?.position
}

/// The own player's containers the client reads from its entity ([`local_player_containers`]):
/// the bag (0x196), the build bag (0x192), the class inventory (0x1C0), the currency bag
/// (0x120), the geode, discovery and module bags (0x368, 0x374, 0x3AA), the six personal chests
/// (0xF2, 0xF4, 0xF6, 0xF8, 0x390, 0x82E), the Deleted list (0x2AA) and the overflow (0x150).
/// Each holds its slots in field 0 (docs/research/gear-inventory.md section 2).
pub const OWN_CONTAINERS: [u64; 15] = [
    0x196, 0x192, 0x1c0, 0x120, 0x368, 0x374, 0x3aa, 0xf2, 0xf4, 0xf6, 0xf8, 0x390, 0x82e, 0x2aa,
    0x150,
];

/// A slot of one of the own player's containers ([`local_player_containers`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeldSlot {
    /// The item's prefab path, below `prefabs/`, and its entity id, when the slot holds an item in
    /// the prefab form (`00`, the path, the id, its overrides); `None` for an empty slot or an
    /// item in another form.
    pub item: Option<(String, i64)>,
    /// How many: 0 for an empty slot.
    pub count: i64,
}

/// The own player's containers in `WORLD_LOCAL_PLAYER_LOADED` field 2, by component wire id:
/// each of [`OWN_CONTAINERS`] the entity holds, with its slots in order, each `{f0: the item, f1:
/// its count}` (docs/research/gear-inventory.md section 2.2). Empty when the field is absent or
/// its entity does not read.
#[must_use]
pub fn local_player_containers(msg: &RawMessage) -> BTreeMap<u64, Vec<HeldSlot>> {
    let Some(entity) = msg.field(2).and_then(|field| field.value.as_bytes()) else {
        return BTreeMap::new();
    };
    let Ok(entity) = EntityView::parse_lenient(entity) else {
        return BTreeMap::new();
    };
    OWN_CONTAINERS
        .iter()
        .filter_map(|wire| match entity.component(*wire)?.get(0, 0)? {
            Val::List(slots) => Some((*wire, slots.iter().map(held_slot).collect())),
            _ => None,
        })
        .collect()
}

/// A container slot's item and count.
fn held_slot(slot: &Val) -> HeldSlot {
    let Val::Obj(obj) = slot else {
        return HeldSlot {
            item: None,
            count: 0,
        };
    };
    let item = match obj.get(0, 0) {
        Some(Val::Prefab { path, id, .. }) => Some((path.clone(), *id)),
        _ => None,
    };
    let count = match obj.get(0, 1) {
        Some(Val::Int(count)) => *count,
        _ => 0,
    };
    HeldSlot { item, count }
}

/// Whether a world message is game content P1 hands to its API handler, which exists only from
/// the first `WORLD_DATA` on; earlier ones are dropped (msg §3.2). This client drops them too
/// and notes it in the trace. S1's server sent none of them before `WORLD_DATA` (login §4.1).
#[must_use]
pub fn needs_world_data_first(type_id: u32) -> bool {
    [
        msgs::WorldLocalPlayerLoaded::TYPE_ID,
        msgs::WorldNetEvent::TYPE_ID,
        msgs::WorldLeaderboardEntries::TYPE_ID,
        msgs::WorldMarketListings::TYPE_ID,
        msgs::WorldSpawnEntity::TYPE_ID,
    ]
    .contains(&type_id)
}

/// The client is in game once `WORLD_READY` went out and `WORLD_LOCAL_PLAYER_LOADED` named the
/// own entity. INFERRED: P1 calls itself loaded when `WORLD_READY` goes out (msg §3.2, the
/// `LoadPlayer` status) but needs the entity id as the actor of everything it sends afterwards.
/// S1 is consistent: `WORLD_LOCAL_PLAYER_LOADED` came after `WORLD_READY` in all three logins, and
/// the client's first net event followed it (login §4.1).
pub const IN_GAME_NEEDS_LOCAL_PLAYER: bool = true;

// ---------------------------------------------------------------------------------------------
// Challenges, liveness, logout, refusals
// ---------------------------------------------------------------------------------------------

/// `WORLD_XC_CHALLENGE` ends the session with a clear error, on whichever connection it comes.
/// The official server challenges every world connection (login §5); our server never does
/// (docs/03-investigation-answers.md §2.5), so a challenge means the client is not talking to our
/// troved. This client never answers or emulates one.
#[must_use]
pub fn is_xc_challenge(type_id: u32) -> bool {
    type_id == msgs::WorldXcChallenge::TYPE_ID
}

/// What the client does with the server's liveness messages.
///
/// OBSERVED (login §3.5, capture §4.2): the official server sends `NET_KEEPALIVE {}` on the AS only,
/// every 2.0 s, and the real client answers each one within 4 to 53 ms with the clock ping
/// `AUTH_PING {0: f64}`, never with a keepalive; the server answers that ping about 110 ms later.
/// On map data the server pings with `MAPDATA_PING` (0x0D5E6671) every 0.527 s and the client
/// echoes each ping byte for byte. The world connection has neither: its liveness is the client's
/// net events. A keepalive on the world or map-data connection is reported and not answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KeepalivePolicy {
    /// Answer as the real client does: a clock ping for each AS keepalive, an echo for each
    /// map-data ping, from the login on.
    #[default]
    Ping,
    /// Answer nothing, as P1 does (msg §4.9).
    Ignore,
}

/// `AUTH_PING {0: clock}`, the answer to an AS keepalive: the client's clock in seconds as a wire-5
/// f64 (login §3.5). The real client's clock read about 110,000 s in S1 and its origin is UNKNOWN;
/// this client counts from the session's start ([`clock_seconds`]), and a server must not depend on
/// the value.
#[must_use]
pub fn auth_ping(clock: f64) -> RawMessage {
    msgs::AuthPing {
        clock: clock.into(),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// The clock of [`auth_ping`] and of `MovementUpdate`: seconds since `since`.
#[must_use]
pub fn clock_seconds(elapsed: Duration) -> f64 {
    elapsed.as_secs_f64()
}

/// The clock an `AUTH_PING` carries: the server's answer repeats the client's value plus about
/// 0.010 s (login §3.5). Read as the schema's double, so a clock of exactly 0.0 or 1.0, which the
/// exe's rule writes as wire 0 or 1 (docs/research/protocol-map/encoding.md section 2), reads too;
/// `None` when field 0 is absent or not a double.
#[must_use]
pub fn ping_clock(msg: &RawMessage) -> Option<f64> {
    msgs::AuthPing::from_raw(msg)
        .ok()
        .map(|ping| ping.clock.to_f64())
}

/// The echo of a map-data ping: the same type and fields, so the same bytes, since trove-codec
/// re-encodes a parsed message exactly (capture §4.2: the client echoes each ping byte for byte,
/// the first empty, later ones `{0: f64}`).
#[must_use]
pub fn mapdata_ping_echo(ping: &RawMessage) -> RawMessage {
    ping.clone()
}

/// How the client says goodbye: the logout notice `AUTH_LOGOUT {0: reason}`, its last message on
/// the AS (login §3.4). Within 0.3 s the real client then closes the world, map-data and AS
/// connections; nothing is sent on world or map data first. S1 shows one sample of each reason,
/// so their reading is INFERRED.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Logout {
    /// Quitting the game: `{0: 1}`.
    Exit,
    /// Logging off to the menu: `{0: 2}`.
    LogOff,
}

impl Logout {
    /// The reason field.
    #[must_use]
    pub fn reason(self) -> u32 {
        match self {
            Self::Exit => 1,
            Self::LogOff => 2,
        }
    }
}

/// `AUTH_LOGOUT {0: reason}` (login §3.4: `06 00 00 00 8d 77 fa 0d 01 0f` at the exit,
/// `07 00 00 00 8d 77 fa 0d 03 02 0f` at the log off).
#[must_use]
pub fn logout(how: Logout) -> RawMessage {
    msgs::AuthLogout {
        reason: nonzero(how.reason()),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// INFERRED login refusal: P1 knows no explicit "login refused" message on the AS connection; it
/// moves on to the next AS host when the connection ends before a world address arrived (msg
/// §4.1). S1 shows no refusal at all (login §12, item 1). This client reports such a close as a
/// refused login. A `WORLD_LOGIN_FINISHED` with status `00 00` is the refusal on the world
/// connection (msg §3.2).
pub const AS_CLOSE_BEFORE_ASSIGNMENT_IS_REFUSAL: bool = true;

// ---------------------------------------------------------------------------------------------
// Movement and world content
// ---------------------------------------------------------------------------------------------

/// A 3-vector of `f32`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct Vec3 {
    /// X.
    pub x: f32,
    /// Y, up (game §7).
    pub y: f32,
    /// Z.
    pub z: f32,
}

impl Vec3 {
    /// A vector.
    #[must_use]
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    /// The 12-byte little-endian `vec3f` encoding (NetEventParams kind 7, msg §1.11).
    #[must_use]
    pub fn to_le_bytes(self) -> [u8; 12] {
        let mut out = [0u8; 12];
        out[0..4].copy_from_slice(&self.x.to_le_bytes());
        out[4..8].copy_from_slice(&self.y.to_le_bytes());
        out[8..12].copy_from_slice(&self.z.to_le_bytes());
        out
    }

    /// Reads the 12-byte `vec3f` encoding.
    #[must_use]
    pub fn from_le_bytes(bytes: &[u8]) -> Option<Self> {
        let f = |i: usize| -> Option<f32> {
            Some(f32::from_le_bytes(bytes.get(i..i + 4)?.try_into().ok()?))
        };
        (bytes.len() == 12).then_some(())?;
        Some(Self::new(f(0)?, f(4)?, f(8)?))
    }

    /// From `[x, y, z]`, as a `vec3f` parameter holds it ([`NetParam::Vec3f`]).
    #[must_use]
    pub const fn from_array([x, y, z]: [f32; 3]) -> Self {
        Self::new(x, y, z)
    }

    /// `[x, y, z]`, as a `vec3f` parameter holds it ([`NetParam::Vec3f`]).
    #[must_use]
    pub const fn to_array(self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }
}

/// One movement step: where the player is and how fast it moves, in blocks and blocks per second
/// (game §3.1, §7). The real client sends no facing with it (game §13, item 5).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct Movement {
    /// Where the player is.
    pub position: Vec3,
    /// Its velocity.
    pub velocity: Vec3,
}

/// The event that carries the player's movement (game §3.1).
pub const MOVEMENT_UPDATE: &str = "MovementUpdate";

/// Field 4 of `MovementUpdate` (game §3.1) and of the server's `Confirm`.
pub const MOVEMENT_UPDATE_CONSTANT: u32 = 28;

/// The interval of the real client's `MovementUpdate`: every 0.205 s (median), about 5 Hz, moving
/// or not (game §3.1). This client sends one per [`crate::Session::send_movement`] call; `trove-hc
/// walk` calls it at this interval while it walks.
pub const MOVEMENT_INTERVAL: Duration = Duration::from_millis(205);

/// The position, velocity and rotation of an entity's transform component, as far as present.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct Transform {
    /// Field 0, `f32[3]`.
    pub position: Option<Vec3>,
    /// Field 1, `f32[3]`, blocks per second.
    pub velocity: Option<Vec3>,
    /// Field 6, a unit quaternion `f32[4]` in wire order (the component order is UNKNOWN).
    pub rotation: Option<[f32; 4]>,
}

/// The component type of an entity's transform (game §3.2, §12.3; p4 §4.5 counts it among the
/// most common prefab components).
pub use trove_entity::wires::TRANSFORM as TRANSFORM_COMPONENT;

/// The component type of a player's per-class data, whose field 2 is the active class (game §4.3,
/// §12.3).
pub use trove_entity::wires::CLASS as CLASS_COMPONENT;

// Entities and component runs are read through trove-entity, against the component schema read
// from the client (`protocol/components/p1-103-457.yaml`): an entity's bodies whole, an update's
// and a form-A spawn's as deltas, each field wherever its body holds it. A body the grammar cannot
// read fails only itself (`EntityView::parse_lenient`, `UpdateView::parse_lenient`), while the
// framing of the entity or the run must parse to its end. What the client makes of the fields
// stays here.

/// Reads a transform component: in the schema `{0: position vector3, 1: velocity vector3, 3:
/// float, 4: float, 5: bool, 6: rotation quaternion}`, OBSERVED as fixed arrays of `f32` (game
/// §3.2, §12.3). A position-only update is 32 bytes and a rotation-only one 34 to 36 (OBSERVED), so
/// every part is optional, and a part counts only with the number of floats its type holds. `None`
/// when none is present.
fn transform_of(component: &ComponentView<'_>) -> Option<Transform> {
    let floats = |num| match component.get(0, num)? {
        Val::Floats(values) => Some(values),
        _ => None,
    };
    let transform = Transform {
        position: floats(0)
            .and_then(|values| values.try_into().ok())
            .map(Vec3::from_array),
        velocity: floats(1)
            .and_then(|values| values.try_into().ok())
            .map(Vec3::from_array),
        rotation: floats(6).and_then(|values| values.try_into().ok()),
    };
    (transform != Transform::default()).then_some(transform)
}

/// The transform of an entity container (`WORLD_LOCAL_PLAYER_LOADED` field 2, a spawn's blob):
/// `[kind][zigzag id][uleb length][components]` (game §5, §12.2), its bodies read whole. `None`
/// for a blob that does not frame as an entity, such as the spawn blobs game §5 saw with kind
/// bytes 0x2E and 0x56: a bare run of components over the prefab of field 2 (FACT,
/// docs/research/protocol-map/entities.md section 8), which [`parse_spawn`] reads as an update's.
#[must_use]
pub fn entity_transform(entity: &[u8]) -> Option<Transform> {
    let entity = EntityView::parse_lenient(entity).ok()?;
    transform_of(entity.component(TRANSFORM_COMPONENT)?)
}

/// The transform in `WORLD_ENTITY_UPDATE` field 1, a run of components read as deltas (game §3.2).
/// The official server moves other entities this way, and never names the receiving client's own
/// entity in one.
#[must_use]
pub fn update_transform(components: &[u8]) -> Option<Transform> {
    let update = UpdateView::parse_lenient(components).ok()?;
    transform_of(update.component(TRANSFORM_COMPONENT)?)
}

/// The active class in `WORLD_ENTITY_UPDATE` field 1: field 2 of component 0x14, in the schema an
/// enum, a zigzag integer (game §12.3, `active_class_id = unzig(0x14.f2)`). The official server
/// tells the other players about a class switch only through this update (game §4.3).
///
/// Field 2 reads wherever the body holds it, behind the vectors of fields 0 and 1 too, which the
/// whole component holds before it. It is written with token `20` in the official component
/// (OBSERVED in every 0x14 of S1, docs/research/showcase-profile-template.md section 7) and in
/// the bodies troved builds; the token `22`, a zigzag of wire type 2, which troved wrote before it
/// followed the official form, reads by its wire type.
#[must_use]
pub fn update_active_class(components: &[u8]) -> Option<i64> {
    let update = UpdateView::parse_lenient(components).ok()?;
    match update.component(CLASS_COMPONENT)?.get(0, 2)? {
        Val::Int(class) => Some(class),
        _ => None,
    }
}

/// An integer field as a non-negative id.
fn id_field(msg: &RawMessage, num: u32) -> Option<u64> {
    u64::try_from(int_value(msg.field(num)?)?).ok()
}

/// An integer field as an `i32`; an absent field is 0, as the official encoders leave 0 out.
fn coordinate(msg: &RawMessage, num: u32) -> Option<i32> {
    match msg.field(num) {
        Some(field) => i32::try_from(int_value(field)?).ok(),
        None => Some(0),
    }
}

/// Longest type name, asset path or event name kept from a received message.
pub const MAX_NAME_LEN: usize = 128;

fn short_text(msg: &RawMessage, num: u32) -> Option<String> {
    let RawValue::Bytes(bytes) = &msg.field(num)?.value else {
        return None;
    };
    let text = std::str::from_utf8(bytes).ok()?;
    Some(text.chars().take(MAX_NAME_LEN).collect())
}

/// What a `WORLD_SPAWN_ENTITY` says, as far as it can be read.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SpawnInfo {
    /// Field 0, the entity id.
    pub entity_id: Option<u64>,
    /// Field 2, an asset path, present on about a fifth of the spawns and never `"Player"`
    /// (game §5).
    pub asset_path: Option<String>,
    /// The position of the transform in the entity blob, field 1 (game §5: the exact position is
    /// there; fields 3 to 5 only hold the 16-block cell).
    pub position: Option<Vec3>,
}

/// The event of a map-data message: a column (`WORLD_MAP_DATA`), an owner notice
/// (`MAPDATA_COLUMN_NOTICE`) or a block change (`MAPDATA_BLOCK_CHANGE`), in the forms of
/// `docs/research/s9-map-columns.md` sections 1 and 6 (OBSERVED in the s1b capture). `None` for any
/// other message, or one that does not parse; a block change whose lists do not line up is `None`
/// too.
#[must_use]
pub fn map_event(msg: &RawMessage) -> Option<Event> {
    let id = msg.type_id;
    if id == msgs::WorldMapData::TYPE_ID {
        // Field 4 is an owner's entity id, wider than the schema's u32: read it raw.
        let owner = msg.field(4).and_then(|field| field.value.as_int());
        let mut typed = msg.clone();
        typed.fields.retain(|field| field.num != 4);
        let column = msgs::WorldMapData::from_raw(&typed).ok()?;
        Some(Event::MapColumn {
            x: column.x.unwrap_or(0),
            z: column.z.unwrap_or(0),
            column: ColumnBlob::new(column.column),
            overrides: column.overrides.is_some(),
            entry: owner.is_some_and(|value| value != 0),
        })
    } else if id == msgs::MapdataColumnNotice::TYPE_ID {
        let notice = msgs::MapdataColumnNotice::from_raw(msg).ok()?;
        Some(Event::ColumnNotice {
            x: notice.x.unwrap_or(0),
            z: notice.z.unwrap_or(0),
        })
    } else if id == msgs::MapdataBlockChange::TYPE_ID {
        let change = msgs::MapdataBlockChange::from_raw(msg).ok()?;
        let lists = &change.overrides;
        let empty = Vec::new();
        let [cells, kinds, data_high, light] =
            [&lists.cells, &lists.kinds, &lists.data_high, &lists.light]
                .map(|list| list.as_ref().unwrap_or(&empty));
        if [kinds, data_high, light]
            .iter()
            .any(|list| list.len() != cells.len())
        {
            return None;
        }
        let cells = (0..cells.len())
            .map(|i| CellChange {
                cell: cells[i],
                kind: kinds[i],
                data_high: data_high[i],
                light: light[i],
            })
            .collect();
        Some(Event::BlockChanged {
            chunk: [change.chunk_x, change.chunk_y, change.chunk_z].map(|v| v.unwrap_or(0)),
            cells,
        })
    } else {
        None
    }
}

/// Reads `WORLD_SPAWN_ENTITY` leniently: what does not parse stays `None`. Spawns bring non-player
/// entities only; players arrive by `WORLD_PLAYER_FULL_DATA` (game §5). Field 1 is a whole entity,
/// or, with a prefab in field 2, a bare component list the client reads over the prefab's
/// (FACT, docs/research/protocol-map/entities.md section 8); the position is read from either.
#[must_use]
pub fn parse_spawn(msg: &RawMessage) -> SpawnInfo {
    SpawnInfo {
        entity_id: id_field(msg, 0),
        asset_path: short_text(msg, 2),
        position: msg
            .field(1)
            .and_then(|f| f.value.as_bytes())
            .and_then(|blob| {
                entity_transform(blob)
                    .and_then(|transform| transform.position)
                    .or_else(|| update_transform(blob)?.position)
            }),
    }
}

/// `WORLD_ENTITY_POSITION {0: entity id, 1 to 3: the 16-aligned cell, each left out when 0}`:
/// the last message about a non-player entity, INFERRED to mean "it left this client's view"
/// (game §5). `(entity, cell)`.
#[must_use]
pub fn entity_left(msg: &RawMessage) -> Option<(u64, [i32; 3])> {
    let entity = id_field(msg, 0)?;
    Some((
        entity,
        [
            coordinate(msg, 1)?,
            coordinate(msg, 2)?,
            coordinate(msg, 3)?,
        ],
    ))
}

/// The entity of `WORLD_PLAYER_FULL_DATA` (another player arrived) or `WORLD_PLAYER_REMOVED` (it
/// left): field 0 (game §5).
#[must_use]
pub fn player_entity(msg: &RawMessage) -> Option<u64> {
    id_field(msg, 0)
}

/// Where another player is when it arrives: `WORLD_PLAYER_FULL_DATA` field 1 holds its entity in
/// an unfinished zlib stream (`78 01`, sync-flushed, never finished), with the layout of
/// `WORLD_LOCAL_PLAYER_LOADED` field 2 (game §5, §12.1); the position is its transform's. The
/// stream is inflated within `max_inflated` bytes ([`Limits::max_inflated_len`]); the official
/// entities are about 500 KB. `None` when it does not inflate within that or holds no readable
/// transform.
#[must_use]
pub fn player_position(msg: &RawMessage, max_inflated: usize) -> Option<Vec3> {
    let stream = msg.field(1)?.value.as_bytes()?;
    entity_transform(&inflate_unfinished(stream, max_inflated)?)?.position
}

/// How much the output of [`inflate_unfinished`] grows at a time.
const INFLATE_STEP: usize = 64 * 1024;

/// Inflates a zlib stream that may be unfinished, as the official server writes another player's
/// entity: header, deflate blocks, a sync flush and no end (game §12.1). `None` when the stream is
/// broken, when input is left that does not inflate, or when the output would exceed `max` bytes.
fn inflate_unfinished(stream: &[u8], max: usize) -> Option<Vec<u8>> {
    let mut inflater = Decompress::new(true);
    let mut out = Vec::new();
    loop {
        if out.len() == out.capacity() {
            // Full: grow within the bound, or give up when the bound is reached.
            let room = max.checked_sub(out.len()).filter(|&room| room > 0)?;
            out.reserve_exact(room.min(out.len().max(INFLATE_STEP)));
        }
        let consumed = usize::try_from(inflater.total_in()).ok()?;
        let input = stream.get(consumed..)?;
        let before = (inflater.total_in(), inflater.total_out());
        let status = inflater
            .decompress_vec(input, &mut out, FlushDecompress::Sync)
            .ok()?;
        if status == Status::StreamEnd {
            return Some(out);
        }
        if (inflater.total_in(), inflater.total_out()) == before {
            // No progress with room to spare: done if every byte was read.
            let read = usize::try_from(inflater.total_in()).ok()?;
            return (read == stream.len()).then_some(out);
        }
    }
}

/// `WORLD_ENTITY_UPDATE {0: entity id, 1: components}` (game §3.2).
#[must_use]
pub fn entity_update(msg: &RawMessage) -> Option<(u64, &Bytes)> {
    Some((id_field(msg, 0)?, msg.field(1)?.value.as_bytes()?))
}

/// What a `WORLD_NET_EVENT` says (msg §3.2): actor in field 0, params blob in field 1, name in
/// field 2. P1 reads fields 0 and 2 on wires 3 and 6 only; this client accepts any integer wire.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NetEventInfo {
    /// The actor entity.
    pub entity_id: Option<u64>,
    /// The event name, cut to [`MAX_NAME_LEN`] characters.
    pub name: Option<String>,
    /// Length of the params blob.
    pub params_len: usize,
}

/// Reads `WORLD_NET_EVENT` leniently.
#[must_use]
pub fn parse_net_event(msg: &RawMessage) -> NetEventInfo {
    NetEventInfo {
        entity_id: id_field(msg, 0),
        name: short_text(msg, 2),
        params_len: msg
            .field(1)
            .and_then(|f| f.value.as_bytes())
            .map_or(0, Bytes::len),
    }
}

// ---------------------------------------------------------------------------------------------
// Net events
// ---------------------------------------------------------------------------------------------

/// The event that switches the player's class (msg §3.2; game §4.1 confirms it).
pub const SET_CLASS: &str = "SetClass";

/// Field 4 of `SetClass` and of the server's three replies (msg §3.2, game §4.3).
pub const SET_CLASS_CONSTANT: u32 = 10;

/// The server's first reply to `SetClass`, `(int class)`, on the switcher's own entity (game §4.3).
pub const PLAY_INIT_SOUND: &str = "PlayInitSound";

/// The server's second reply to `SetClass`, without parameters (game §4.3).
pub const ON_CLASS_CHANGE_COMPLETE: &str = "OnClassChangeComplete";

/// The server's third reply to `SetClass`, `(int 0)`, or -1 after a class coin (game §4.3).
pub const ON_SUBCLASS_CHANGE_COMPLETE: &str = "OnSubclassChangeComplete";

/// The class numbers as the client sends them in `SetClass`, with the class file stems: the
/// client's class enum, 18 classes (OBSERVED in the exes of builds 103-455 and 103-457,
/// `docs/research/s7-action-content.md` section 2.5; the names lowercased). They are not positions
/// in the class table, and the two `_ultimate` class files have none. The enum agrees with every
/// class number S1 showed (game §4.2).
pub const CLASS_NUMBERS: &[(i64, &str)] = &[
    (0, "knight"),
    (1, "gunslinger"),
    (2, "faetrickster"),
    (3, "dracolyte"),
    (4, "neonninja"),
    (5, "candybarbarian"),
    (6, "icemage"),
    (7, "shadowhunter"),
    (8, "piratelord"),
    (9, "adventurer"),
    (10, "tombraiser"),
    (11, "lunarlancer"),
    (12, "spirittank"),
    (13, "chloromancer"),
    (14, "dinotamer"),
    (15, "crimefighter"),
    (16, "bard"),
    (17, "solarion"),
];

/// The class name of a wire number, if the class enum has it.
#[must_use]
pub fn class_name(class: i64) -> Option<&'static str> {
    CLASS_NUMBERS
        .iter()
        .find(|(number, _)| *number == class)
        .map(|(_, name)| *name)
}

/// The wire number of a class name, if the class enum has it (case-insensitive).
#[must_use]
pub fn class_number(name: &str) -> Option<i64> {
    CLASS_NUMBERS
        .iter()
        .find(|(_, known)| known.eq_ignore_ascii_case(name))
        .map(|(number, _)| *number)
}

/// The begin of an interaction ([`NetEvent::begin_interaction`]).
pub const BEGIN_OR_QUEUE_INTERACTION: &str = "BeginOrQueueInteraction";

/// The end of a held interaction ([`NetEvent::end_interaction`]).
pub const END_OR_QUEUE_INTERACTION: &str = "EndOrQueueInteraction";

/// An item RPC ([`NetEvent::item_rpc`]).
pub const RECEIVE_ITEM_RPC_FROM_CLIENT: &str = "ReceiveItemRPCFromClient";

/// Field 4 of an item RPC of a bar ability: 202, the index of the ability bar 0x194 (OBSERVED in
/// 116 of 116 of the ice mage's `SetProjectileOrigin`, docs/research/abilities-icemage.md §3.3).
pub const ABILITY_BAR_CONTAINER: u32 = 202;

/// One parameter of a `NetEventParams` blob (msg §1.11, `blobs.yaml`, game §3.3): the codec
/// troved and trove-tools use too, [`trove_codec::netevent`], with its limits. A text is a
/// [`trove_codec::Secret`], which `Debug` never shows.
pub use trove_codec::netevent::Param as NetParam;

/// A named game event the client sends: `WORLD_NET_EVENT` (msg §3.2). The actor is always the
/// player's own entity.
///
/// In JSON, for traces, each parameter is `{"kind": …, "value": …}` (a `vec3f` an `{x, y, z}`
/// object, a list an array of parameters), the shape of the client's own parameter type before
/// the codec was shared; a text gives its length only, `{"kind": "text", "len": 6}`, and a
/// Result its code and its text's length.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NetEvent {
    /// The event name, e.g. `SetClass`.
    pub name: String,
    /// The parameters, in order.
    #[serde(serialize_with = "params_json")]
    pub params: Vec<NetParam>,
    /// Field 4, the per-name constant; omitted when `None`.
    pub constant: Option<u32>,
}

impl NetEvent {
    /// `SetClass` with the parameters `(int class, uint 0)` and constant 10 (msg §3.2, game §4.1:
    /// the second parameter was always 0). The class is the wire number of [`CLASS_NUMBERS`], not a
    /// table position.
    #[must_use]
    pub fn set_class(class: i64) -> Self {
        Self {
            name: SET_CLASS.to_owned(),
            params: vec![NetParam::Int(class), NetParam::Uint(0)],
            constant: Some(SET_CLASS_CONSTANT),
        }
    }

    /// `MovementUpdate (vec3f position, vec3f velocity, f64 clock, f32 interval)` with constant 28,
    /// 40 bytes of parameters (game §3.1). The clock is the one of [`auth_ping`], the interval the
    /// seconds since the previous `MovementUpdate`. The server answers the mover with `Confirm`,
    /// which repeats the clock.
    #[must_use]
    pub fn movement_update(step: &Movement, clock: f64, interval: f32) -> Self {
        Self {
            name: MOVEMENT_UPDATE.to_owned(),
            params: vec![
                NetParam::Vec3f(step.position.to_array()),
                NetParam::Vec3f(step.velocity.to_array()),
                NetParam::F64(clock),
                NetParam::F32(interval),
            ],
            constant: Some(MOVEMENT_UPDATE_CONSTANT),
        }
    }

    /// `BeginOrQueueInteraction (i64 subject, i64 counter, string path)`, no field 4: the subject
    /// is the item (a bar ability's entity id) or the world entity, the path the item's prefab
    /// path, empty for a world entity; the counter starts at 1 on each world connection and goes
    /// up by 1 with each interaction (OBSERVED, s7-net-events §7.1 and §3.4).
    #[must_use]
    pub fn begin_interaction(subject: i64, counter: i64, path: &str) -> Self {
        Self {
            name: BEGIN_OR_QUEUE_INTERACTION.to_owned(),
            params: vec![
                NetParam::Int64(subject),
                NetParam::Int64(counter),
                NetParam::text(path),
            ],
            constant: None,
        }
    }

    /// `ReceiveItemRPCFromClient (i64 item, string rpc, int component, i64 counter, string
    /// payload)` with field 4 `container`: the payload is `params` as a parameter blob followed by
    /// one `00`, the component the index of the item's component that handles the RPC (its type
    /// halved: 93 for the shooter 0xBA, 183 for the summon 0x16E), and the counter the open
    /// interaction's, or 0 (OBSERVED, s7-net-events §3.1, §3.4 and §9.1;
    /// docs/research/abilities-icemage.md §3.3).
    #[must_use]
    pub fn item_rpc(
        container: u32,
        item: i64,
        rpc: &str,
        component: i64,
        counter: i64,
        params: &[NetParam],
    ) -> Self {
        let mut payload = trove_codec::netevent::encode_params(params);
        payload.push(0x00);
        Self {
            name: RECEIVE_ITEM_RPC_FROM_CLIENT.to_owned(),
            params: vec![
                NetParam::Int64(item),
                NetParam::text(rpc),
                NetParam::Int(component),
                NetParam::Int64(counter),
                NetParam::text(payload),
            ],
            constant: Some(container),
        }
    }

    /// `EndOrQueueInteraction (i64 counter, string path)`, no field 4, the path the begin's or
    /// the ability variant used (OBSERVED, s7-net-events §7.1).
    #[must_use]
    pub fn end_interaction(counter: i64, path: &str) -> Self {
        Self {
            name: END_OR_QUEUE_INTERACTION.to_owned(),
            params: vec![NetParam::Int64(counter), NetParam::text(path)],
            constant: None,
        }
    }
}

/// [`NetEvent::params`] in JSON (see [`NetEvent`]).
fn params_json<S: Serializer>(params: &[NetParam], s: S) -> Result<S::Ok, S::Error> {
    s.collect_seq(params.iter().map(ParamJson::from))
}

/// One parameter in JSON, `{"kind": …, "value": …}`: the shape the client's own parameter type
/// had, with a text and a Result's text by their length.
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ParamJson {
    Int { value: i64 },
    Uint { value: u64 },
    Int64 { value: i64 },
    Text { len: usize },
    F32 { value: f32 },
    F64 { value: f64 },
    Vec3f { value: Vec3 },
    Vec3 { value: [i64; 3] },
    Quaternion { value: [f32; 4] },
    Color4 { value: [u8; 4] },
    List { value: Vec<ParamJson> },
    Matrix { value: [f32; 9] },
    Result { code: i64, len: usize },
}

impl From<&NetParam> for ParamJson {
    fn from(param: &NetParam) -> Self {
        match param {
            NetParam::Int(value) => Self::Int { value: *value },
            NetParam::Uint(value) => Self::Uint { value: *value },
            NetParam::Int64(value) => Self::Int64 { value: *value },
            NetParam::Text(text) => Self::Text { len: text.len() },
            NetParam::F32(value) => Self::F32 { value: *value },
            NetParam::F64(value) => Self::F64 { value: *value },
            NetParam::Vec3f(value) => Self::Vec3f {
                value: Vec3::from_array(*value),
            },
            NetParam::Vec3(value) => Self::Vec3 { value: *value },
            NetParam::Quat(value) => Self::Quaternion { value: *value },
            NetParam::Color4(value) => Self::Color4 { value: *value },
            NetParam::List(entries) => Self::List {
                value: entries.iter().map(Self::from).collect(),
            },
            NetParam::Matrix(value) => Self::Matrix { value: *value },
            NetParam::Result { code, text } => Self::Result {
                code: *code,
                len: text.len(),
            },
        }
    }
}

/// `WORLD_NET_EVENT {0: actor, 1: params, 2: name, 4: constant}` (msg §3.2, game §3.1): integers
/// by the value rule, the params blob always present (empty for none).
#[must_use]
pub fn net_event(actor: u64, event: &NetEvent) -> RawMessage {
    msgs::WorldNetEvent {
        entity_id: actor,
        params: trove_codec::Blob::new(
            "NetEventParams",
            trove_codec::netevent::encode_params(&event.params),
        ),
        event_name: event.name.clone(),
        event_constant: event.constant,
        ..Default::default()
    }
    .to_raw()
}

/// One of the server's replies to `SetClass` (game §4.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassReply {
    /// `PlayInitSound(int class)`: the new class.
    InitSound {
        /// The class number.
        class: i64,
    },
    /// `OnClassChangeComplete()`: the switch is done.
    ChangeComplete,
    /// `OnSubclassChangeComplete(int)`.
    SubclassComplete,
}

/// A reply to `SetClass`, with its actor: OBSERVED, 90 to 160 ms after each `SetClass` the server
/// sends `PlayInitSound(int class)`, `OnClassChangeComplete()` and `OnSubclassChangeComplete(int 0)`
/// on the switcher's own entity, all with field 4 = 10, to the switcher only (game §4.3).
/// `PlayInitSound` counts only with an integer first parameter.
#[must_use]
pub fn class_reply(msg: &RawMessage) -> Option<(u64, ClassReply)> {
    if msg.type_id != msgs::WorldNetEvent::TYPE_ID {
        return None;
    }
    let name = short_text(msg, 2)?;
    let actor = id_field(msg, 0)?;
    let reply = match name.as_str() {
        PLAY_INIT_SOUND => {
            let RawValue::Bytes(blob) = &msg.field(1)?.value else {
                return None;
            };
            let class = trove_codec::netevent::parse_params(blob)
                .ok()?
                .first()?
                .as_i64()?;
            ClassReply::InitSound { class }
        }
        ON_CLASS_CHANGE_COMPLETE => ClassReply::ChangeComplete,
        ON_SUBCLASS_CHANGE_COMPLETE => ClassReply::SubclassComplete,
        _ => return None,
    };
    Some((actor, reply))
}

#[cfg(test)]
mod tests {
    use trove_entity::{Body, Delta, UpdateBuilder};

    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        let digits: String = text.split_whitespace().collect();
        (0..digits.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&digits[i..i + 2], 16).expect("hex"))
            .collect()
    }

    fn f32s(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    /// A transform component (0x2E) with a position and a rotation, built with trove-entity's
    /// `Body` and framed as a component: the form of game §3.2, which
    /// `the_transform_fixture_is_the_observed_form` pins.
    fn transform_component(position: Vec3) -> Vec<u8> {
        let mut transform = Body::new(TRANSFORM_COMPONENT).expect("in the schema");
        transform
            .set(0, Val::Floats(position.to_array().to_vec()))
            .and_then(|transform| transform.set(6, Val::Floats(vec![0.0, 0.0, 0.0, 1.0])))
            .expect("a vector3 and a quaternion");
        UpdateBuilder::new().push(&transform).bytes()
    }

    #[test]
    fn the_transform_fixture_is_the_observed_form() {
        // game §3.2: the position `0c 34` and three f32, the rotation `6c 44` and four, `1e`.
        let position = Vec3::new(63.5, 85.0, 64.5);
        let mut body = vec![0x0c, 0x34];
        body.extend(position.to_le_bytes());
        body.extend([0x6c, 0x44]);
        body.extend(f32s(&[0.0, 0.0, 0.0, 1.0]));
        body.push(0x1e);
        let mut observed = vec![0x2e, u8::try_from(body.len()).expect("short")];
        observed.extend(body);
        assert_eq!(transform_component(position), observed);
    }

    fn world_info(address: &str, world_id: Option<i64>) -> msgs::NmWorldInfo {
        msgs::NmWorldInfo {
            address: address.to_owned(),
            world_id,
            unknown_3: "*".to_owned(),
            world_kind: Some(10),
            unknown_6: Some(-1),
            unknown_7: Some(32),
            ..Default::default()
        }
    }

    #[test]
    fn framing_follows_the_real_clients_builders() {
        assert_eq!(framing(Outgoing::AuthLogin), SendFraming::LoginPair);
        assert_eq!(framing(Outgoing::WorldLogin), SendFraming::LoginPair);
        assert_eq!(framing(Outgoing::LoginFollowup), SendFraming::RawPair);
        assert_eq!(framing(Outgoing::SessionData), SendFraming::Plain);
        assert_eq!(framing(Outgoing::AuthPing), SendFraming::Plain);
        assert_eq!(framing(Outgoing::Logout), SendFraming::Plain);
        assert_eq!(
            SendFraming::LoginPair.frames(),
            &[(Flag::Plain, false), (Flag::Deflated, true)]
        );
        assert_eq!(
            SendFraming::RawPair.frames(),
            &[(Flag::Deflated, false), (Flag::Plain, true)]
        );
        assert_eq!(connection(Outgoing::PostLoginAck), Conn::MapData);
        assert_eq!(connection(Outgoing::MapDataPingEcho), Conn::MapData);
        assert_eq!(connection(Outgoing::AuthPing), Conn::As);
        assert_eq!(connection(Outgoing::Logout), Conn::As);
        assert_eq!(connection(Outgoing::NetEvent), Conn::World);
    }

    #[test]
    fn handshake_matches_the_observed_bytes() {
        let bytes = auth_handshake("STABLE-103-455").encode().expect("encodes");
        assert_eq!(
            bytes,
            hex(
                "19 00 00 00 e0 c1 09 06 06 0e 53 54 41 42 4c 45 2d 31 30 33 2d 34 35 35 0e 01 31 11 0f"
            )
        );
        let ack = RawMessage {
            type_id: msgs::AuthHandshakeAck::TYPE_ID,
            fields: vec![RawField::uint(0, 1)],
        };
        assert_eq!(
            ack.encode().expect("encodes"),
            hex("06 00 00 00 93 58 91 0b 01 0f"),
            "the official ack"
        );
        assert!(handshake_accepted(&ack));
        assert!(!handshake_accepted(&RawMessage::empty(
            msgs::AuthHandshakeAck::TYPE_ID
        )));
    }

    #[test]
    fn the_login_and_its_followup_carry_the_client_constant() {
        let id = TestIdentity::new(12_345_678).expect("identity");
        let login = msgs::AuthLogin::from_raw(&auth_login(&id)).expect("typed");
        assert_eq!(login.account_id, 12_345_678);
        assert_eq!(login.client_constant, Some(CLIENT_CONSTANT));
        assert_eq!(login.unknown_4, 1);
        assert_eq!(login.ticket_xml.expose(), id.ticket().xml().expose());
        let nums: Vec<u32> = auth_login(&id).fields.iter().map(|f| f.num).collect();
        assert_eq!(nums, [0, 1, 2, 3, 4]);
        assert_eq!(
            auth_login(&id).field(2).map(|f| f.wire),
            Some(3),
            "tag 0x13"
        );

        let resp2 = msgs::AuthResp2 {
            followup_token: Some(77),
            unknown_2: Some(99),
            ..Default::default()
        }
        .to_raw();
        assert_eq!(
            resp2.encode().expect("encodes"),
            hex("09 00 00 00 f6 70 c6 07 0b 4d 13 63 0f"),
            "the schema example"
        );
        assert_eq!(followup_token(&resp2), Some(77));
        let envelope =
            msgs::AuthSessionData::from_raw(&login_followup(12_345_678, followup_token(&resp2)))
                .expect("typed");
        assert_eq!(envelope.unknown_0, None, "no field 0 (login §2.4)");
        let msgs::AuthSessionDataInner::SdLoginFollowup(followup) =
            envelope.inner().expect("inner")
        else {
            panic!("a login follow-up");
        };
        assert_eq!(followup.account_id, Some(12_345_678));
        assert_eq!(followup.followup_token, Some(77));
        assert_eq!(followup.client_constant, Some(CLIENT_CONSTANT));
        assert_eq!(followup.unknown_4, Some(1));
        // Without a token the field is left out; a negative one is not a token.
        let bare = login_followup(1, None);
        let msgs::AuthSessionDataInner::SdLoginFollowup(followup) =
            msgs::AuthSessionData::from_raw(&bare)
                .expect("typed")
                .inner()
                .expect("inner")
        else {
            panic!("a login follow-up");
        };
        assert_eq!(followup.followup_token, None);
        let negative = RawMessage {
            type_id: msgs::AuthResp2::TYPE_ID,
            fields: vec![RawField::int(1, -4)],
        };
        assert_eq!(followup_token(&negative), None);
    }

    #[test]
    fn session_data_follow_ups_are_the_observed_inners() {
        for (message, inner_type) in [
            (set_presence(), msgs::SdSetPresence::TYPE_ID),
            (set_language(LANGUAGE), msgs::SdSetLanguage::TYPE_ID),
            (
                global_channel_join(GLOBAL_CHANNEL),
                msgs::ChannelJoin::TYPE_ID,
            ),
        ] {
            let envelope = msgs::AuthSessionData::from_raw(&message).expect("typed");
            assert_eq!(envelope.inner_type, Some(inner_type));
            match envelope.inner().expect("inner") {
                msgs::AuthSessionDataInner::SdSetPresence(presence) => {
                    assert_eq!(presence.unknown_0, Some(true));
                }
                msgs::AuthSessionDataInner::SdSetLanguage(language) => {
                    assert_eq!(language.language, "en");
                }
                msgs::AuthSessionDataInner::ChannelJoin(join) => {
                    assert!(join.channel_name.starts_with("Global_"));
                    assert!(join.channel_name.ends_with("#en"));
                    assert_eq!(join.channel_class, None, "the class key is the server's");
                }
                other => panic!("unexpected {:?}", other.type_id()),
            }
        }
    }

    #[test]
    fn world_info_assigns_literals_and_names() {
        // The schema example, with a host name as S1 showed.
        let assignment =
            world_assignment(&world_info("game.example.invalid:37000", Some(-123))).expect("ok");
        assert_eq!(assignment.address.to_string(), "game.example.invalid:37000");
        assert_eq!(assignment.world_id, Some(-123));
        assert_eq!(assignment.world_kind, Some(10));
        for (text, expected) in [
            ("127.0.0.1:37001", "127.0.0.1:37001"),
            ("localhost:4000", "localhost:4000"),
            ("troveps:6560", "troveps:6560"),
            ("[::1]:37001", "[::1]:37001"),
            ("::1:37001", "[::1]:37001"),
            ("fd00::5:4000", "[fd00::5]:4000"),
            (" 10.0.0.7:37001 ", "10.0.0.7:37001"),
        ] {
            let assignment = world_assignment(&world_info(text, None)).expect(text);
            assert_eq!(assignment.address.to_string(), expected, "{text}");
            assert_eq!(assignment.world_id, None);
        }
        for text in [
            "",
            "10.0.0.1",
            "10.0.0.1:0",
            "host.example:70000",
            "host.example:",
            "under_score:80",
            "a word:80",
            "[::1]:0",
        ] {
            assert!(
                world_assignment(&world_info(text, Some(5))).is_err(),
                "{text}"
            );
        }
        let long = format!("{}:1", "x".repeat(300));
        let error = world_assignment(&world_info(&long, None)).expect_err("too long a name");
        assert_eq!(error.chars().count(), MAX_QUOTED_ADDRESS);
        // A world id of 0 is no world id, as the official encoders leave 0 out.
        let assignment = world_assignment(&world_info("127.0.0.1:1", Some(0))).expect("ok");
        assert_eq!(assignment.world_id, None);
    }

    #[test]
    fn the_world_info_of_the_schema_example_decodes_through_net_nm() {
        let bytes = hex(
            "37 00 00 00 4e 4d dd 0a 03 07 0e 29 0e 1a 67 61 6d 65 2e 65 78 61 6d 70 6c 65 2e 69 6e 76 61 6c 69 64 \
             3a 33 37 30 30 30 12 f5 01 1e 01 2a 23 0a 32 01 3b 20 0f 13 fb a7 e4 55 0f",
        );
        let raw = RawMessage::parse(bytes).expect("parses");
        let nm = msgs::NetNm::from_raw(&raw).expect("typed");
        assert_eq!(nm.unknown_0, Some(7));
        let msgs::NetNmInner::NmWorldInfo(info) = nm.inner().expect("inner") else {
            panic!("NM_WORLD_INFO");
        };
        let assignment = world_assignment(&info).expect("assignment");
        assert_eq!(assignment.address.to_string(), "game.example.invalid:37000");
        assert_eq!(assignment.world_id, Some(-123));
    }

    #[test]
    fn resp1_and_login_finished_follow_p1_and_the_exe() {
        let resp1 = RawMessage {
            type_id: msgs::AuthResp1::TYPE_ID,
            fields: vec![
                RawField::new(0, RawValue::Varint(u64::MAX)),
                RawField::new(0, RawValue::Varint(5)),
            ],
        };
        assert_eq!(resp1_token(&resp1), Some(-1), "first field 0, read as i64");
        assert_eq!(
            resp1_token(&RawMessage::empty(msgs::AuthResp1::TYPE_ID)),
            None
        );

        let finished = |fields| RawMessage {
            type_id: msgs::WorldLoginFinished::TYPE_ID,
            fields,
        };
        let result = |code| {
            let text = Bytes::new();
            RawField::new(
                0,
                RawValue::Result(Box::new(trove_codec::ResultValue { code, text })),
            )
        };
        assert_eq!(
            login_finished(&finished(vec![result(1), RawField::uint(1, 0)])),
            LoginFinished::Refused,
            "troved's refusal"
        );
        assert_eq!(
            login_finished(&finished(vec![result(-7)])),
            LoginFinished::Refused,
            "any code but 0"
        );
        assert_eq!(
            login_finished(&finished(vec![result(0), RawField::uint(1, 7)])),
            LoginFinished::Accepted { token: 7 },
            "code 0 goes on"
        );
        // P1's refusal, the bytes `00 00`, as a session splits it under the set's hints: code 1,
        // then a stray field 0 on wire 0.
        let p1 = finished(vec![RawField::bytes(0, vec![0u8, 0])])
            .encode()
            .expect("encodes");
        let p1 = RawMessage::parse_hinted(p1, &msgs::HINTS).expect("parses under the hints");
        assert_eq!(p1.fields.len(), 2);
        assert_eq!(login_finished(&p1), LoginFinished::Refused);
        assert_eq!(
            login_finished(&finished(vec![RawField::uint(1, 7)])),
            LoginFinished::Accepted { token: 7 },
            "the official success form"
        );
        // A field 0 that is no result, which a split under the hints never gives, is no refusal.
        assert_eq!(
            login_finished(&finished(vec![
                RawField::bytes(0, vec![0u8, 1]),
                RawField::int(1, 7),
                RawField::int(1, -9),
            ])),
            LoginFinished::Accepted { token: -9 }
        );
        assert_eq!(
            login_finished(&finished(vec![])),
            LoginFinished::Accepted { token: 0 }
        );
    }

    #[test]
    fn the_local_player_names_its_entity_and_its_position() {
        let msg = |value| RawMessage {
            type_id: msgs::WorldLocalPlayerLoaded::TYPE_ID,
            fields: vec![RawField::new(0, value)],
        };
        assert_eq!(
            local_player_entity(&msg(RawValue::Varint(4242))),
            Some(4242)
        );
        assert_eq!(local_player_entity(&msg(RawValue::Varint(0))), None);
        assert_eq!(local_player_entity(&msg(RawValue::One)), None);
        assert_eq!(local_player_position(&msg(RawValue::Varint(4242))), None);

        let position = Vec3::new(63.5, 85.0, 64.5);
        let components = transform_component(position);
        let mut entity = vec![
            0x00,
            0xa4,
            0x42,
            u8::try_from(components.len()).expect("short"),
        ];
        entity.extend(&components);
        let typed = msgs::WorldLocalPlayerLoaded {
            entity_id: 4242,
            own_entity: Some(trove_codec::Blob::new("ReflectionBody", entity.clone())),
            ..Default::default()
        }
        .to_raw();
        assert_eq!(local_player_entity(&typed), Some(4242));
        assert_eq!(local_player_position(&typed), Some(position));
        assert_eq!(
            entity_transform(&entity).and_then(|t| t.rotation),
            Some([0.0, 0.0, 0.0, 1.0])
        );
    }

    #[test]
    fn the_local_player_shows_its_containers() {
        use trove_entity::{Body, EntityBuilder, Obj};

        // A made-up own entity: a bag of three slots, the second holding two of an item built
        // from its prefab; a class inventory of none.
        let slot = |item: Val, count| Val::Obj(Obj::new().with(0, item).with(1, Val::Int(count)));
        let mut bag = Body::new(0x196).unwrap();
        bag.set(
            0,
            Val::List(vec![
                slot(Val::Null, 0),
                slot(Val::prefab("item/zq_potion", 77), 2),
                slot(Val::Null, 0),
            ]),
        )
        .unwrap();
        let mut entity = EntityBuilder::new(0, 4242);
        entity.push(&bag);
        entity.push(&Body::new(0x1c0).unwrap());
        let typed = msgs::WorldLocalPlayerLoaded {
            entity_id: 4242,
            own_entity: Some(trove_codec::Blob::new("ReflectionBody", entity.assemble())),
            ..Default::default()
        }
        .to_raw();
        let empty = HeldSlot {
            item: None,
            count: 0,
        };
        let held = local_player_containers(&typed);
        assert_eq!(held.keys().copied().collect::<Vec<_>>(), [0x196]);
        assert_eq!(
            held[&0x196],
            [
                empty.clone(),
                HeldSlot {
                    item: Some(("item/zq_potion".to_owned(), 77)),
                    count: 2,
                },
                empty,
            ]
        );
        let none = RawMessage {
            type_id: msgs::WorldLocalPlayerLoaded::TYPE_ID,
            fields: vec![RawField::new(0, RawValue::Varint(4242))],
        };
        assert!(local_player_containers(&none).is_empty());
    }

    #[test]
    fn spawns_removals_and_players_read_the_observed_fields() {
        let position = Vec3::new(20.5, 85.0, -3.5);
        let components = transform_component(position);
        let mut blob = vec![
            0x4e,
            0x92,
            0x01,
            u8::try_from(components.len()).expect("short"),
        ];
        blob.extend(&components);
        let spawn = msgs::WorldSpawnEntity {
            entity_id: Some(73),
            entity: Bytes::from(blob),
            asset_path: Some("example/asset".to_owned()),
            cell_x: Some(16),
            cell_y: Some(80),
            cell_z: Some(-16),
            ..Default::default()
        }
        .to_raw();
        assert_eq!(
            parse_spawn(&spawn),
            SpawnInfo {
                entity_id: Some(73),
                asset_path: Some("example/asset".to_owned()),
                position: Some(position),
            }
        );
        assert_eq!(parse_spawn(&RawMessage::empty(0)), SpawnInfo::default());
        // A prefab with a bare component list over it, as placed objects come.
        let over_prefab = msgs::WorldSpawnEntity {
            entity_id: Some(74),
            entity: Bytes::from(components.clone()),
            asset_path: Some("example/asset".to_owned()),
            ..Default::default()
        }
        .to_raw();
        assert_eq!(parse_spawn(&over_prefab).position, Some(position));

        let left = msgs::WorldEntityPosition {
            entity_id: Some(73),
            cell_x: Some(16),
            cell_y: None,
            cell_z: Some(-16),
            unknown_fields: vec![],
        }
        .to_raw();
        assert_eq!(entity_left(&left), Some((73, [16, 0, -16])));

        let arrived = msgs::WorldPlayerFullData {
            entity_id: Some(88),
            state: trove_codec::Blob::new("ZlibReflectionBody", vec![0x78, 0x01]),
            unknown_fields: vec![],
        }
        .to_raw();
        assert_eq!(player_entity(&arrived), Some(88));
        assert_eq!(player_position(&arrived, 1 << 20), None);
        // The entity of a player, compressed as the official server does it.
        let mut entity = vec![
            0x00,
            0xb0,
            0x01,
            u8::try_from(components.len()).expect("short"),
        ];
        entity.extend(&components);
        let mut deflater = flate2::Compress::new(flate2::Compression::fast(), true);
        let mut stream = Vec::with_capacity(entity.len() + 64);
        deflater
            .compress_vec(&entity, &mut stream, flate2::FlushCompress::Sync)
            .expect("compresses");
        let arrived = msgs::WorldPlayerFullData {
            entity_id: Some(88),
            state: trove_codec::Blob::new("ZlibReflectionBody", stream),
            unknown_fields: vec![],
        }
        .to_raw();
        assert_eq!(player_position(&arrived, 1 << 20), Some(position));
        assert_eq!(player_position(&arrived, 16), None, "over the bound");
        let removed = msgs::WorldPlayerRemoved {
            entity_id: Some(88),
            unknown_fields: vec![],
        }
        .to_raw();
        assert_eq!(
            removed.encode().expect("encodes"),
            hex("07 00 00 00 b5 01 a4 0a 03 58 0f")
        );
        assert_eq!(player_entity(&removed), Some(88));
    }

    #[test]
    fn entity_updates_carry_transforms_and_the_active_class() {
        let position = Vec3::new(1.0, 2.0, 3.0);
        let mut components = vec![0x14, 0x03, 0x22, 0x0e, 0x1e];
        components.extend(transform_component(position));
        let update = msgs::WorldEntityUpdate {
            entity_or_container_id: 88,
            state: Bytes::from(components.clone()),
            unknown_fields: vec![],
        }
        .to_raw();
        let (entity, blob) = entity_update(&update).expect("an update");
        assert_eq!(entity, 88);
        let transform = update_transform(blob).expect("a transform");
        assert_eq!(transform.position, Some(position));
        assert_eq!(transform.velocity, None);
        assert_eq!(update_active_class(blob), Some(7));
        // The official form, token `20` and field 6 after it, behind an ability bar.
        let official = [0x10, 0x01, 0x1e, 0x14, 0x05, 0x20, 0x0c, 0x60, 0x04, 0x1e];
        assert_eq!(update_active_class(&official), Some(6));
        let negative = [0x14, 0x03, 0x20, 0x01, 0x1e];
        assert_eq!(update_active_class(&negative), Some(-1));

        // Field 2 behind the vectors before it: the whole component, as a built player's entity
        // and the switcher's own update carry it, and a delta that changes a level first. The
        // reader before step 6.1 of docs/refactor.md stopped at the first vector and read no
        // class from either.
        let mut progress = Body::new(CLASS_COMPONENT).expect("in the schema");
        progress
            .set(0, Val::List(vec![Val::Int(1); 18]))
            .and_then(|progress| progress.set(1, Val::List(vec![Val::Int(0); 18])))
            .and_then(|progress| progress.set(2, Val::Int(11)))
            .and_then(|progress| progress.set(4, Val::List(vec![Val::Int(1); 18])))
            .expect("the class progression's fields");
        assert_eq!(progress.encode()[0], 0x3e, "field 0's vector comes first");
        let whole = UpdateBuilder::new().push(&progress).bytes();
        assert_eq!(update_active_class(&whole), Some(11));
        let mut switched = Delta::new(CLASS_COMPONENT).expect("in the schema");
        switched
            .set_index(0, 18, 11, Val::Int(2))
            .and_then(|switched| switched.set(2, Val::Int(11)))
            .expect("a level and the class");
        assert_eq!(switched.encode()[0], 0x3e, "field 0's vector comes first");
        let delta = UpdateBuilder::new().push_delta(&switched).bytes();
        assert_eq!(update_active_class(&delta), Some(11));

        // A body that does not read fails only itself; a run that does not frame to its end gives
        // nothing, not even the components before the break.
        let mut broken = vec![0x14, 0x02, 0x20, 0x8c];
        broken.extend(transform_component(position));
        assert_eq!(update_active_class(&broken), None);
        assert_eq!(
            update_transform(&broken).and_then(|transform| transform.position),
            Some(position)
        );
        let cut = &components[..components.len() - 1];
        assert_eq!(update_active_class(cut), None);
        assert_eq!(update_transform(cut), None);
    }

    /// `data` as the official server writes a player's entity: zlib header `78 01`, deflate, a
    /// sync flush, no end.
    fn unfinished(data: &[u8]) -> Vec<u8> {
        let mut deflater = flate2::Compress::new(flate2::Compression::fast(), true);
        let mut out = Vec::with_capacity(data.len() + 64);
        deflater
            .compress_vec(data, &mut out, flate2::FlushCompress::Sync)
            .expect("compresses");
        out
    }

    #[test]
    fn unfinished_streams_inflate_within_the_bound() {
        let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let stream = unfinished(&data);
        assert_eq!(&stream[..2], [0x78, 0x01]);
        assert_eq!(inflate_unfinished(&stream, 1 << 20), Some(data.clone()));
        assert_eq!(
            inflate_unfinished(&stream, data.len()),
            None,
            "at the bound"
        );
        assert_eq!(inflate_unfinished(&stream, 1000), None);
        // A finished stream reads too; a broken one does not.
        let mut finished = flate2::Compress::new(flate2::Compression::fast(), true);
        let mut whole = Vec::with_capacity(1024);
        finished
            .compress_vec(b"abc", &mut whole, flate2::FlushCompress::Finish)
            .expect("compresses");
        assert_eq!(inflate_unfinished(&whole, 1024), Some(b"abc".to_vec()));
        assert_eq!(inflate_unfinished(&[0x78, 0x01, 0xff, 0xff], 1024), None);
        assert_eq!(inflate_unfinished(&[], 1024), Some(Vec::new()));
    }

    #[test]
    fn hostile_entities_runs_and_streams_never_panic() {
        for a in 0..=255u8 {
            for b in [0u8, 0x0f, 0x7f, 0x80, 0xff] {
                let junk = [a, b, a, 0x80, b, 0xff, 0xff, 0xff, 0xff, 0x0f];
                let _ = entity_transform(&junk);
                let _ = update_transform(&junk);
                let _ = update_active_class(&junk);
                let _ = inflate_unfinished(&junk, 1024);
            }
        }
        // A transform of objects nested in objects (token `2e`) far deeper than the grammar
        // follows reads as no transform, in a run and in an entity, without exhausting the stack.
        let body = vec![0x2e; 100_000];
        let mut run = vec![0x2e];
        trove_codec::wire::put_varint(&mut run, body.len() as u64);
        run.extend(&body);
        assert_eq!(update_transform(&run), None);
        let mut entity = vec![0x00, 0x02];
        trove_codec::wire::put_varint(&mut entity, run.len() as u64);
        entity.extend(&run);
        assert_eq!(entity_transform(&entity), None);
    }

    #[test]
    fn the_liveness_messages_are_the_observed_ones() {
        let ping = auth_ping(1.5);
        assert_eq!(
            ping.encode().expect("encodes"),
            hex("0e 00 00 00 5e b6 0c 0e 05 00 00 00 00 00 00 f8 3f 0f"),
            "the schema example"
        );
        assert_eq!(ping_clock(&ping), Some(1.5));
        assert_eq!(
            ping_clock(&RawMessage::empty(msgs::AuthPing::TYPE_ID)),
            None
        );
        // A clock of exactly 0.0 or 1.0 travels as wire 0 or 1, by the exe's rule.
        for (clock, wire) in [(0.0, 0), (1.0, 1)] {
            let ping = auth_ping(clock);
            assert_eq!(ping.field(0).map(|field| field.wire), Some(wire));
            assert_eq!(ping_clock(&ping), Some(clock));
        }
        let first = RawMessage::parse(hex("05 00 00 00 71 66 5e 0d 0f")).expect("parses");
        let later = RawMessage::parse(hex("0e 00 00 00 71 66 5e 0d 05 00 00 00 00 00 00 d0 3f 0f"))
            .expect("parses");
        for ping in [first, later] {
            let echo = mapdata_ping_echo(&ping);
            assert_eq!(
                echo.encode().expect("encodes"),
                ping.encode().expect("encodes")
            );
        }
        assert_eq!(
            logout(Logout::Exit).encode().expect("encodes"),
            hex("06 00 00 00 8d 77 fa 0d 01 0f")
        );
        assert_eq!(
            logout(Logout::LogOff).encode().expect("encodes"),
            hex("07 00 00 00 8d 77 fa 0d 03 02 0f")
        );
    }

    #[test]
    fn world_messages_encode_like_the_observed_bytes() {
        assert_eq!(
            channel_join(-81498).encode().expect("encodes"),
            hex("09 00 00 00 77 ae 99 0f 02 b3 f9 09 0f")
        );
        assert_eq!(
            channel_join(0).encode().expect("encodes"),
            hex("05 00 00 00 77 ae 99 0f 0f"),
            "0 is left out"
        );
        assert_eq!(
            channel_join2().encode().expect("encodes"),
            hex("08 00 00 00 ac 02 7f 0e 03 c0 01 0f")
        );
        assert_eq!(
            world_ready().encode().expect("encodes"),
            hex("05 00 00 00 15 61 fd 01 0f")
        );
        assert_eq!(
            world_handshake_done().encode().expect("encodes"),
            hex("05 00 00 00 1a 83 25 08 0f")
        );
        assert_eq!(
            post_login_ack(12_345_678, -5, 77)
                .encode()
                .expect("encodes"),
            hex("0e 00 00 00 bf 5c dc 05 03 ce c2 f1 05 0a 09 13 4d 0f")
        );
    }

    #[test]
    fn the_world_login_carries_the_minted_ticket_and_the_constant() {
        let id = TestIdentity::new(12_345_678).expect("identity");
        let world = msgs::WorldLogin::from_raw(&world_login(&id, -4, 77)).expect("typed");
        assert_eq!(world.resp1_token, -4);
        assert_eq!(world.session_nonce, 77);
        assert_eq!(world.unknown_2, 1);
        assert_eq!(world.client_constant, Some(CLIENT_CONSTANT));
        assert_eq!(world.signature.expose(), id.ticket().signature().expose());
        let nums: Vec<u32> = world_login(&id, -4, 77)
            .fields
            .iter()
            .map(|f| f.num)
            .collect();
        assert_eq!(nums, [0, 1, 2, 4, 5, 6, 7]);
        let hs = msgs::WorldHandshake::from_raw(&world_handshake("V", &id)).expect("typed");
        assert_eq!(hs.email.expose(), id.email().expose());
        assert_eq!((hs.unknown_1.as_str(), hs.unknown_4), ("1", 1));
    }

    #[test]
    fn set_class_and_its_replies() {
        let message = net_event(4242, &NetEvent::set_class(11));
        let typed = msgs::WorldNetEvent::from_raw(&message).expect("typed");
        assert_eq!(typed.entity_id, 4242);
        assert_eq!(typed.event_name, SET_CLASS);
        assert_eq!(typed.event_constant, Some(SET_CLASS_CONSTANT));
        // msg §1.11: SetClass with (int 11, uint 0) carries 00 16 02 00.
        assert_eq!(typed.params.bytes.as_ref(), [0x00, 0x16, 0x02, 0x00]);
        assert_eq!(class_reply(&message), None, "a request, not a reply");

        let reply = |name: &str, params: Vec<NetParam>| {
            net_event(
                4242,
                &NetEvent {
                    name: name.to_owned(),
                    params,
                    constant: Some(SET_CLASS_CONSTANT),
                },
            )
        };
        assert_eq!(
            class_reply(&reply(PLAY_INIT_SOUND, vec![NetParam::Int(7)])),
            Some((4242, ClassReply::InitSound { class: 7 }))
        );
        assert_eq!(
            class_reply(&reply(ON_CLASS_CHANGE_COMPLETE, vec![])),
            Some((4242, ClassReply::ChangeComplete))
        );
        assert_eq!(
            class_reply(&reply(ON_SUBCLASS_CHANGE_COMPLETE, vec![NetParam::Int(-1)])),
            Some((4242, ClassReply::SubclassComplete))
        );
        assert_eq!(
            class_reply(&reply(PLAY_INIT_SOUND, vec![NetParam::text("x")])),
            None
        );
        assert_eq!(class_name(1), Some("gunslinger"));
        assert_eq!(class_name(18), None);
        assert_eq!(class_number("GunSlinger"), Some(1));
        assert_eq!(class_number("solarion"), Some(17));
        assert_eq!(class_number("dracolyte_ultimate"), None, "not in the enum");
    }

    /// The name, field 4 and parameters of `event` as the server reads them back.
    fn read_back(event: &NetEvent) -> (String, Option<u32>, Vec<NetParam>) {
        let typed = msgs::WorldNetEvent::from_raw(&net_event(4242, event)).expect("typed");
        assert_eq!(typed.entity_id, 4242);
        let params = trove_codec::netevent::parse_params(&typed.params.bytes).expect("params");
        (typed.event_name, typed.event_constant, params)
    }

    #[test]
    fn begin_interaction_reads_back_as_the_observed_event() {
        let event = NetEvent::begin_interaction(70_001, 3, "abilities/icemage/basic_attack");
        let expected = vec![
            NetParam::Int64(70_001),
            NetParam::Int64(3),
            NetParam::text("abilities/icemage/basic_attack"),
        ];
        let read = (BEGIN_OR_QUEUE_INTERACTION.to_owned(), None, expected);
        assert_eq!(read_back(&event), read);
    }

    #[test]
    fn item_rpc_reads_back_with_its_payload_and_the_closing_zero() {
        let shot = [
            NetParam::Vec3f([1.0, 2.5, -3.0]),
            NetParam::Vec3f([0.0, 0.0, 1.0]),
            NetParam::Int(2),
        ];
        let event = NetEvent::item_rpc(
            ABILITY_BAR_CONTAINER,
            70_001,
            "SetProjectileOrigin",
            93,
            3,
            &shot,
        );
        let (name, container, params) = read_back(&event);
        assert_eq!(name, RECEIVE_ITEM_RPC_FROM_CLIENT);
        assert_eq!(container, Some(ABILITY_BAR_CONTAINER));
        let [item, rpc, component, counter, NetParam::Text(payload)] = &params[..] else {
            panic!("five parameters, the payload a text: {params:?}");
        };
        assert_eq!(
            [item, rpc, component, counter],
            [
                &NetParam::Int64(70_001),
                &NetParam::text("SetProjectileOrigin"),
                &NetParam::Int(93),
                &NetParam::Int64(3)
            ]
        );
        let inner = payload
            .expose()
            .strip_suffix(&[0x00])
            .expect("the closing 00");
        assert_eq!(trove_codec::netevent::parse_params(inner).unwrap(), shot);
    }

    #[test]
    fn end_interaction_reads_back_as_the_observed_event() {
        let event = NetEvent::end_interaction(3, "abilities/icemage/basic_attack");
        let expected = vec![
            NetParam::Int64(3),
            NetParam::text("abilities/icemage/basic_attack"),
        ];
        let read = (END_OR_QUEUE_INTERACTION.to_owned(), None, expected);
        assert_eq!(read_back(&event), read);
    }

    #[test]
    fn movement_update_is_the_observed_event() {
        let step = Movement {
            position: Vec3::new(61.5, 85.001, 64.5),
            velocity: Vec3::new(0.0, 0.0, 4.0),
        };
        let event = NetEvent::movement_update(&step, 123.25, 0.205);
        // An entity id of three varint bytes, as the real client's.
        let message = net_event(70_000, &event);
        let typed = msgs::WorldNetEvent::from_raw(&message).expect("typed");
        assert_eq!(typed.event_name, MOVEMENT_UPDATE);
        assert_eq!(typed.event_constant, Some(28));
        assert_eq!(typed.params.bytes.len(), 40, "40 bytes of parameters");
        assert_eq!(message.encoded_len(), 73, "73 B, as game §3.1 measured");
        assert_eq!(
            trove_codec::netevent::parse_params(&typed.params.bytes),
            Ok(event.params)
        );
    }

    #[test]
    fn net_event_params_keep_their_wire_forms() {
        // The forms the client sends and reads, through the codec troved and trove-tools share
        // (its own tests are in trove-codec). The quaternion of game §3.3 starts with 0x12.
        let quaternion = [NetParam::Quat([0.0, 0.6, 0.0, 0.8])];
        let blob = trove_codec::netevent::encode_params(&quaternion);
        assert_eq!((blob[0], blob.len()), (0x12, 17));
        assert_eq!(
            trove_codec::netevent::parse_params(&blob),
            Ok(quaternion.to_vec())
        );
        // s7-net-events §3.1: Deconstruct's (list[int], list[int], i64) and DamageBlocks'
        // (list[vec3]), each list's count a tagged kind-1 parameter.
        let mut deconstruct = hex("16 02 01 00 0a 16 02 01 00 06 06");
        deconstruct.extend(70_000i64.to_le_bytes());
        let params = vec![
            NetParam::List(vec![NetParam::Int(5)]),
            NetParam::List(vec![NetParam::Int(3)]),
            NetParam::Int64(70_000),
        ];
        assert_eq!(
            trove_codec::netevent::parse_params(&deconstruct),
            Ok(params.clone())
        );
        assert_eq!(trove_codec::netevent::encode_params(&params), deconstruct);
        let damage = hex("16 02 01 10 80 01 a0 01 81 01");
        let params = vec![NetParam::List(vec![NetParam::Vec3([64, 80, -65])])];
        assert_eq!(
            trove_codec::netevent::parse_params(&damage),
            Ok(params.clone())
        );
        assert_eq!(trove_codec::netevent::encode_params(&params), damage);
    }

    #[test]
    fn net_events_serialize_their_parameters_without_text() {
        let event = NetEvent {
            name: "Probe".to_owned(),
            params: vec![
                NetParam::Int(-5),
                NetParam::Uint(7),
                NetParam::Int64(-9),
                NetParam::text("a name"),
                NetParam::F32(1.5),
                NetParam::F64(-2.25),
                NetParam::Vec3f([1.0, -2.0, 3.5]),
                NetParam::Vec3([1, 2, -3]),
                NetParam::Quat([0.0, 0.0, 0.0, 1.0]),
                NetParam::List(vec![NetParam::Int(1), NetParam::List(vec![])]),
                NetParam::Color4([1, 2, 3, 4]),
                NetParam::Matrix([0.5; 9]),
                NetParam::Result {
                    code: 1,
                    text: trove_codec::Secret::new(b"why".to_vec()),
                },
            ],
            constant: Some(10),
        };
        let json = serde_json::to_string(&event).expect("json");
        assert_eq!(
            json,
            concat!(
                r#"{"name":"Probe","params":["#,
                r#"{"kind":"int","value":-5},"#,
                r#"{"kind":"uint","value":7},"#,
                r#"{"kind":"int64","value":-9},"#,
                r#"{"kind":"text","len":6},"#,
                r#"{"kind":"f32","value":1.5},"#,
                r#"{"kind":"f64","value":-2.25},"#,
                r#"{"kind":"vec3f","value":{"x":1.0,"y":-2.0,"z":3.5}},"#,
                r#"{"kind":"vec3","value":[1,2,-3]},"#,
                r#"{"kind":"quaternion","value":[0.0,0.0,0.0,1.0]},"#,
                r#"{"kind":"list","value":[{"kind":"int","value":1},{"kind":"list","value":[]}]},"#,
                r#"{"kind":"color4","value":[1,2,3,4]},"#,
                r#"{"kind":"matrix","value":[0.5,0.5,0.5,0.5,0.5,0.5,0.5,0.5,0.5]},"#,
                r#"{"kind":"result","code":1,"len":3}"#,
                r#"],"constant":10}"#,
            )
        );
        assert!(!json.contains("a name") && !json.contains("why"), "{json}");
        assert!(!format!("{event:?}").contains("a name"));
    }

    #[test]
    fn net_events_read_leniently() {
        let event = msgs::WorldNetEvent {
            entity_id: 5,
            params: trove_codec::Blob::new("NetEventParams", vec![0u8, 0x16, 2, 0]),
            event_name: "SetClass".to_owned(),
            event_constant: Some(10),
            ..Default::default()
        }
        .to_raw();
        assert_eq!(
            parse_net_event(&event),
            NetEventInfo {
                entity_id: Some(5),
                name: Some("SetClass".to_owned()),
                params_len: 4
            }
        );
        assert_eq!(
            parse_net_event(&RawMessage::empty(0)),
            NetEventInfo::default()
        );
    }

    #[test]
    fn the_default_parse_limits_are_far_above_the_pre_auth_preset() {
        assert!(default_parse_limits().max_fields >= MAX_FIELDS_PER_MESSAGE);
        assert!(default_parse_limits().max_depth >= 1);
        assert!(default_parse_limits().max_fields > ParseLimits::PRE_AUTH.max_fields * 1000);
    }
}
