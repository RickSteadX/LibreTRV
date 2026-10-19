// Client behaviour ported from NepoOwen/trove-network-client (MIT, Copyright (c) 2026 NepoOwen, commit
// aa286acc11c8436e4ac7015558404b04848be644) through docs/research/p1-message-layer.md and
// docs/research/p1-frame-layer.md; re-implemented from those notes, no code copied. See
// THIRD_PARTY_NOTICES.md.

//! Every protocol behaviour this client relies on, in one place, each with its source.
//!
//! Nothing here is confirmed on the wire yet. The knowledge comes from one prior-art client (P1,
//! which targets build 103-453) and static analysis of the 103-455 exe, through these notes:
//!
//! - "msg §N": `docs/research/p1-message-layer.md` section N;
//! - "frame §N": `docs/research/p1-frame-layer.md` section N;
//! - "ticket §N": `docs/research/glyph-ticket-and-handoff.md` section N.
//!
//! Each item names its source. INFERRED marks a choice the notes do not settle; the reason is given
//! next to it. Spikes S2 (frame layer), S2b (AS login and NM anatomy), S4 (never-challenged client)
//! and S7a (login message set) will confirm or correct these. When they do, this module is what
//! changes; the state machine in `machine.rs` only asks the questions answered here.
//! `docs/flows.md` walks through the whole conversation with troved, both sides.
//!
//! Summary of what the client does, following P1 unless marked:
//!
//! | Step | Behaviour | Source |
//! |---|---|---|
//! | AS | `AUTH_HANDSHAKE {0: version, 1: "1", 2: 1}`, one flag-0 frame | msg §3.1, §4.4 |
//! | AS | accept the version when `AUTH_HANDSHAKE_ACK` has any field 0 | msg §3.1 |
//! | AS | `AUTH_LOGIN {0: ticket XML, 1: signature, 2: account id (wire 3), 4: 1}`, compressed, after an empty flag-0 lead | msg §3.1, §4.4 |
//! | any | compressed frames use zlib level 1 (header `78 01`), as P1's deflater | frame §4 |
//! | AS | `AUTH_RESP1` field 0, as it stood when the world address arrived, is echoed in `WORLD_LOGIN` field 1 (0 when absent) | msg §3.1 |
//! | AS | the 10 bytes after `AUTH_RESP2`'s header are echoed in `SD_LOGIN_FOLLOWUP`, sent after the second message following the login, after an empty flag-1 lead | msg §3.1, §1.8, §4.4 |
//! | AS | the world address `host:port` and `$Channel_World#<n>` are found in `NET_NM` text | msg §4.5, INFERRED (see [`scan_nm`]) |
//! | world | `WORLD_HANDSHAKE {0: version, 1: "1", 2: account id, 3: email, 4: 1}`; on an accepting ack `WORLD_HANDSHAKE_DONE` | msg §3.2 |
//! | world | each `WORLD_PRE_CHALLENGE` gets an empty flag-0 frame; the first also `WORLD_LOGIN` (compressed, empty flag-0 lead) | msg §3.2, frame §2 |
//! | world | `WORLD_LOGIN_FINISHED` field 0 = `00 00` refuses the login; field 1 is the map-data token | msg §3.2 |
//! | mapdata | connect to the world socket's peer IP and port; `WORLD_POST_LOGIN_ACK {0: account id, 1: nonce, 2: token}` | msg §3.3, §4.6 |
//! | world | on `WORLD_POST_LOGIN_ACK_ACK`: `WORLD_CHANNEL_JOIN {0: channel}` and `WORLD_CHANNEL_JOIN2 {0: 210}` | msg §3.2 |
//! | world | `WORLD_READY` once, on `WORLD_MAP_DATA` or 1.5 s after the first `WORLD_DATA` | msg §3.2, §3.3 |
//! | world | `WORLD_LOCAL_PLAYER_LOADED` field 0 (wire 3, non-zero) is the own entity; dropped before the first `WORLD_DATA` | msg §3.2 |
//! | world | in game once `WORLD_READY` went out and the own entity is known | INFERRED (see [`IN_GAME_NEEDS_LOCAL_PLAYER`]) |
//! | AS | `AUTH_VERSION_ERROR` or `AUTH_VERSION_REJECTED` means the version was rejected | INFERRED (see [`is_version_rejection`]) |
//! | AS | the AS closing after `AUTH_LOGIN` without a world address is a refused login | INFERRED (see [`AS_CLOSE_BEFORE_ASSIGNMENT_IS_REFUSAL`]) |
//! | AS | a later, different world address is reported, not followed | INFERRED (see [`scan_nm`]) |
//! | any | `WORLD_XC_CHALLENGE` ends the session: our server never challenges | docs/03 §2.5, task brief |
//! | any | `NET_KEEPALIVE` is echoed while in game | INFERRED (see [`KeepalivePolicy`]) |
//! | world | movement: `WORLD_POSITION_UPDATE` and `WORLD_ROTATION_UPDATE` layouts | INFERRED (see [`position_update`]) |
//! | world | entity events: spawn, position and rotation layouts as far as P1's comments go | INFERRED (see [`parse_spawn`]) |
//! | world | another player's movement also as troved relays it: mover in field 0, the mover's own fields nested in field 1 | INFERRED, troved's PROVISIONAL form (see [`parse_entity_position`]) |
//! | AS | a `NET_NM` value that is exactly `host:port` may hold an unbracketed IPv6 literal or a single-label name (troved writes `[ipv6]:port` and any configured name) | INFERRED (see [`scan_nm`]) |
//! | any | a server message is parsed within 2^20 fields, its nested sequences included, and 8 nested levels; a body over the field limit ends the session with a limit error, and a nested sequence that does not fit is read as bytes | INFERRED (see [`MAX_FIELDS_PER_MESSAGE`]) |
//! | world | `WORLD_NET_EVENT {0: own entity id, 1: params, 2: name, 4: constant}`, one flag-0 frame; the params a `NetEventParams` blob; `SetClass` is `(int class, uint 0)` with constant 10 | msg §3.2, §1.11 (see [`net_event`]) |
//! | world | another player's class change: a `SetClass` net event naming that player, as troved tells it | INFERRED, troved's form (see [`class_change`]) |

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use bytes::Bytes;
use serde::Serialize;
use trove_codec::wire::{Reader, Tag, Writer, wires};
use trove_codec::{FieldBudget, Message, ParseLimits, RawField, RawMessage, RawValue};
use trove_frame::Flag;
use zeroize::Zeroize;

use crate::config::Limits;
use crate::guard::{Host, is_host_name};
use crate::identity::TestIdentity;
use crate::trace::{Conn, FrameKind};

/// The generated message types of the schema set this client speaks (`protocol/schemas/p1-103-453`).
/// A new schema set means a new `use` here.
pub use trove_codec::generated::p1_103_453 as msgs;

// ---------------------------------------------------------------------------------------------
// Parse limits
// ---------------------------------------------------------------------------------------------

/// Most fields one server message may hold, its nested sequences included: the default of
/// [`Limits::max_fields_per_message`], trove-codec's `ParseLimits::max_fields`.
///
/// INFERRED, sized for real traffic whose largest messages nobody has seen. P1 never decodes
/// `WORLD_DATA` or `WORLD_MAP_DATA` (msg §3.2, §3.3), so their size and shape stay open until the
/// first capture is read (docs/flows.md section 6). 2^20 fields cost at most 48 MiB of parse
/// memory for one message, the order of the 32 MiB inflated payload one frame may carry. An
/// unbounded parse of such a payload could take 1.5 GiB. A message whose body holds more fields
/// ends the session with a limit error that names the limit, which [`Limits`] can raise. A nested
/// sequence that does not fit in what the body leaves is not parsed. [`scan_nm_with`] then reads it
/// as bytes; [`parse_entity_position_with`] and [`parse_rotation_with`] skip it, and the message
/// becomes a plain [`crate::Event::Message`]. trove-codec's
/// strict pre-authentication preset (`ParseLimits::PRE_AUTH`) is meant for troved's side of a
/// login and would refuse ordinary server traffic, so this client uses it nowhere.
pub const MAX_FIELDS_PER_MESSAGE: usize = 1 << 20;

/// Most levels of nested field sequences read below a server message's body: the default of
/// [`Limits::max_nesting_depth`], trove-codec's `ParseLimits::max_depth`. INFERRED: the deepest this
/// client reads is the `NET_NM` field walk of [`scan_nm`] ([`MAX_NM_DEPTH`] levels); the rest is
/// headroom.
pub const MAX_NESTING_DEPTH: usize = 8;

/// The parse limits of the readers below when they are called without any: those of the default
/// [`Limits`]. The session applies its configured ones.
#[must_use]
pub fn default_parse_limits() -> ParseLimits {
    Limits::default().parse_limits()
}

/// The field budget of one message, its top level charged; `None` when the top level alone is over
/// the limit (splitting under the same limits refuses such a message).
fn message_budget(msg: &RawMessage, limits: ParseLimits) -> Option<FieldBudget> {
    let mut budget = FieldBudget::new(limits);
    budget.charge(msg.fields.len()).ok()?;
    Some(budget)
}

// ---------------------------------------------------------------------------------------------
// Frames of outgoing messages
// ---------------------------------------------------------------------------------------------

/// How one outgoing message is put into frames (frame §2, msg §4.4).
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
    /// One 16-byte flag-0 frame holding only padding, no message.
    Empty,
}

impl SendFraming {
    /// The frames this framing produces, as `(flag, carries the message)` pairs in wire order.
    #[must_use]
    pub fn frames(self) -> &'static [(Flag, bool)] {
        match self {
            Self::Plain => &[(Flag::Plain, true)],
            Self::LoginPair => &[(Flag::Plain, false), (Flag::Deflated, true)],
            Self::RawPair => &[(Flag::Deflated, false), (Flag::Plain, true)],
            Self::Empty => &[(Flag::Plain, false)],
        }
    }

    /// The trace label.
    #[must_use]
    pub fn kind(self) -> FrameKind {
        match self {
            Self::Plain => FrameKind::Plain,
            Self::LoginPair => FrameKind::LoginPair,
            Self::RawPair => FrameKind::RawPair,
            Self::Empty => FrameKind::Empty,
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
    /// `WORLD_HANDSHAKE`.
    WorldHandshake,
    /// `WORLD_HANDSHAKE_DONE`.
    WorldHandshakeDone,
    /// The empty frame that answers `WORLD_PRE_CHALLENGE`.
    PreChallengeReply,
    /// `WORLD_LOGIN`.
    WorldLogin,
    /// `WORLD_POST_LOGIN_ACK` (map-data connection).
    PostLoginAck,
    /// `WORLD_CHANNEL_JOIN`.
    ChannelJoin,
    /// `WORLD_CHANNEL_JOIN2`.
    ChannelJoin2,
    /// `WORLD_READY`.
    WorldReady,
    /// `WORLD_POSITION_UPDATE`.
    PositionUpdate,
    /// `WORLD_ROTATION_UPDATE`.
    RotationUpdate,
    /// `NET_KEEPALIVE`, echoed.
    KeepaliveEcho,
    /// `WORLD_NET_EVENT`.
    NetEvent,
}

/// How each outgoing message is framed.
///
/// P1's three builders (msg §4.4, frame §2): the two logins as a login pair, the login follow-up
/// (and the XC response, which this client never sends) as a raw pair, the pre-challenge reply as
/// one empty frame, everything else as one flag-0 frame. Movement updates and keepalive echoes
/// are not sent by P1; one flag-0 frame like its other messages is INFERRED.
#[must_use]
pub const fn framing(out: Outgoing) -> SendFraming {
    match out {
        Outgoing::AuthLogin | Outgoing::WorldLogin => SendFraming::LoginPair,
        Outgoing::LoginFollowup => SendFraming::RawPair,
        Outgoing::PreChallengeReply => SendFraming::Empty,
        Outgoing::AuthHandshake
        | Outgoing::WorldHandshake
        | Outgoing::WorldHandshakeDone
        | Outgoing::PostLoginAck
        | Outgoing::ChannelJoin
        | Outgoing::ChannelJoin2
        | Outgoing::WorldReady
        | Outgoing::PositionUpdate
        | Outgoing::RotationUpdate
        | Outgoing::KeepaliveEcho
        | Outgoing::NetEvent => SendFraming::Plain,
    }
}

/// zlib level of the client's compressed frames. P1's own deflater writes the header `78 01`, the
/// header of level 1 (frame §4); the real client's level is unknown until S2 reads one. Our
/// servers inflate any level.
pub const DEFLATE_LEVEL: u32 = 1;

/// The connection each outgoing message goes on (msg §2.1, §3). `None` for the keepalive echo,
/// which goes back on the connection the keepalive came on.
#[must_use]
pub const fn connection(out: Outgoing) -> Option<Conn> {
    match out {
        Outgoing::AuthHandshake | Outgoing::AuthLogin | Outgoing::LoginFollowup => Some(Conn::As),
        Outgoing::PostLoginAck => Some(Conn::MapData),
        Outgoing::WorldHandshake
        | Outgoing::WorldHandshakeDone
        | Outgoing::PreChallengeReply
        | Outgoing::WorldLogin
        | Outgoing::ChannelJoin
        | Outgoing::ChannelJoin2
        | Outgoing::WorldReady
        | Outgoing::PositionUpdate
        | Outgoing::RotationUpdate
        | Outgoing::NetEvent => Some(Conn::World),
        Outgoing::KeepaliveEcho => None,
    }
}

// ---------------------------------------------------------------------------------------------
// Handshakes and rejections
// ---------------------------------------------------------------------------------------------

/// `AUTH_HANDSHAKE`. The version string is the profile's `version_check.value` (H11: the first
/// three parts of the manifest version, upper-cased; INFERRED until S2b). Fields 1 and 2 are P1's
/// constants `"1"` and `1` (msg §3.1).
#[must_use]
pub fn auth_handshake(version: &str) -> RawMessage {
    msgs::AuthHandshake {
        version: version.to_owned(),
        ..Default::default()
    }
    .to_raw()
}

/// Whether a handshake ack accepts the version: P1 only checks that some field 0 is present,
/// whatever its wire (msg §3.1 for the AS, §3.2 for the world). Without it P1 logs
/// `VersionRejected` and gives up.
#[must_use]
pub fn handshake_accepted(ack: &RawMessage) -> bool {
    ack.fields.iter().any(|f| f.num == 0)
}

/// Whether a message on the AS connection means "version rejected" by its type alone.
///
/// INFERRED: P1 names `AUTH_VERSION_ERROR` and `AUTH_VERSION_REJECTED` but never handles them
/// (msg §2.1); their names are the only evidence, and S2b item 2 decides what a rejection looks
/// like. A missing field 0 in the ack is the rejection P1 knows.
#[must_use]
pub fn is_version_rejection(type_id: u32) -> bool {
    type_id == msgs::AuthVersionError::TYPE_ID || type_id == msgs::AuthVersionRejected::TYPE_ID
}

// ---------------------------------------------------------------------------------------------
// AS login
// ---------------------------------------------------------------------------------------------

/// `AUTH_LOGIN` with the minted ticket (msg §3.1, ticket §6.1). The account id always travels as
/// wire 3 (P1 writes tag `0x13`; the schema's `force_wire: varint`). Fields 0 and 1 are secrets.
#[must_use]
pub fn auth_login(identity: &TestIdentity) -> RawMessage {
    msgs::AuthLogin {
        ticket_xml: identity.ticket().xml().clone(),
        signature: identity.ticket().signature().clone(),
        account_id: identity.account_id(),
        ..Default::default()
    }
    .to_raw()
}

/// `AUTH_RESP1`'s token: the first field 0 as an integer of any integer wire (P1 keeps the first
/// field 0; msg §3.1). `None` when absent or not an integer (P1 would use 0).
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

/// How many bytes of `AUTH_RESP2` the follow-up echoes (msg §3.1).
pub const RESP2_ECHO_LEN: usize = 10;

/// The bytes `SD_LOGIN_FOLLOWUP` echoes: the first 10 bytes after `AUTH_RESP2`'s 8-byte header.
///
/// P1 copies segment payload bytes 8..18 when the payload has at least 18 bytes, which is right
/// only when `AUTH_RESP2` opens its segment (msg §3.1). This client takes the bytes relative to
/// the message itself, which is what P1's offset means when the message is first (INFERRED to be
/// the intent; the same bytes whenever the server keeps `AUTH_RESP2` first, as frame §8 asks).
/// `None` when the message has fewer than 18 bytes, like P1's length check.
#[must_use]
pub fn resp2_echo(resp2_bytes: &[u8]) -> Option<[u8; RESP2_ECHO_LEN]> {
    resp2_bytes.get(8..8 + RESP2_ECHO_LEN)?.try_into().ok()
}

/// The follow-up goes out right after the second server message that follows the login, if
/// `AUTH_RESP2` arrived by then; otherwise never on that connection (msg §3.1, P1's
/// `segments_since_login_`, which counts messages).
pub const FOLLOWUP_AFTER_MESSAGES: u32 = 2;

/// `AUTH_SESSION_DATA` carrying `SD_LOGIN_FOLLOWUP`: inner body
/// `03 <account id varint> <10 echoed bytes> 21 0f`, inner type `0x0B2BFF4C` (msg §1.8, §3.1).
///
/// P1 hard-codes the inner length as 17, which is only right for a 4-byte account id varint; this
/// client writes the real length (the same bytes for such ids, a well-formed message otherwise).
/// The echoed bytes are written raw, between field 0 and field 4, as P1 does, so the typed
/// `SdLoginFollowup` (which would reorder them) is not used.
#[must_use]
pub fn login_followup(account_id: u64, echo: &[u8; RESP2_ECHO_LEN]) -> RawMessage {
    let mut body = Writer::with_capacity(32);
    if let Some(w) = body.tag(Tag {
        field: 0,
        wire: wires::VARINT,
    }) {
        w.varint(account_id);
    }
    body.bytes(echo);
    if let Some(w) = body.tag(Tag {
        field: 4,
        wire: wires::ONE,
    }) {
        w.end_marker();
    }
    msgs::AuthSessionData {
        unknown_0: None,
        body: trove_codec::EnvelopePayload(Bytes::from(body.into_vec())),
        inner_type: Some(msgs::SdLoginFollowup::TYPE_ID),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

// ---------------------------------------------------------------------------------------------
// World assignment (NET_NM)
// ---------------------------------------------------------------------------------------------

/// The literal before the channel id (msg §4.5).
pub const CHANNEL_MARKER: &[u8] = b"$Channel_World#";

/// How deep [`scan_nm`] descends into nested field sequences.
pub const MAX_NM_DEPTH: usize = 4;

/// A world server address taken from `NET_NM`.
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

/// What one `NET_NM` message says about the world assignment.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NmScan {
    /// The first world address found.
    pub address: Option<WorldAddress>,
    /// A `host:port` whose port is 0 or above 65535 (P1 exits on it; msg §4.5), cut to 96 bytes.
    pub bad_address: Option<String>,
    /// The channel id after `$Channel_World#`, if any and non-zero.
    pub channel_id: Option<u64>,
}

/// Finds the world address and the channel id in a `NET_NM` message.
///
/// P1 never reads them from a field: after its login it scans the whole plaintext of every AS
/// segment for `<host>.trovegame.com` or `.triongames.com` followed by `:<port>`, and for
/// `$Channel_World#<digits>` (msg §4.5). Which message, field and form carry them on the real
/// server is open (S2b item 7), and our troved chooses its own form (an IP literal is "simpler",
/// msg §4.5).
///
/// INFERRED rule for this client, so that both a P1-style host name and an IP literal work:
///
/// - only `NET_NM` messages on the AS connection, after `AUTH_LOGIN` went out, are scanned (the
///   task brief: "the world address the server sends in its NM message");
/// - every wire-6 value of the message is visited; one that parses as a nested field sequence is
///   descended into (up to [`MAX_NM_DEPTH`] levels, within the parse limits), any other is scanned
///   as bytes;
/// - a token is a run of the bytes `A-Z a-z 0-9 . - : [ ]`; a token of the form `a.b.c.d:port`,
///   `[ipv6]:port`, or `name:port` (a host name with at least one dot, or `localhost`) is an
///   address; the first one wins, as P1 takes the first suffix it finds;
/// - a value that is one token as a whole (an address in a field of its own) may also be
///   `ipv6:port` without brackets or `name:port` with a single-label name, the port being the
///   digits after the last `:` as in P1: troved writes `<address>:<port>` in a field of its own
///   (`crates/troved/src/protocol.rs`, `world_assignment`, PROVISIONAL there), with an IPv6
///   literal in brackets, and its configuration accepts single-label host names; the unbracketed
///   IPv6 form is still read. Inside running text these two forms are too easy to hit by
///   accident, so the rule above stays strict there;
/// - `$Channel_World#<digits>` gives the channel id; 0 is ignored (P1 never stores 0).
///
/// Scanning leaf values rather than whole messages keeps a length prefix that happens to be a
/// printable byte from gluing onto the host name.
///
/// A later `NET_NM` naming a different address makes P1 open a new world connection (msg §4.1;
/// world changes are driven from the AS socket, INFERRED there too). This client reports it as
/// [`crate::Event::WorldReassigned`] and stays where it is: world changes (R2) are not part of
/// the test client yet (INFERRED choice).
#[must_use]
pub fn scan_nm(nm: &RawMessage) -> NmScan {
    scan_nm_with(nm, default_parse_limits())
}

/// [`scan_nm`] within `limits`: the message's nested sequences are parsed through one field budget,
/// so the walk allocates at most `limits.max_fields` fields, top level included, and goes no deeper
/// than `limits.max_depth` (nor [`MAX_NM_DEPTH`]) levels. A value the budget refuses is scanned as
/// bytes, like one that does not parse.
#[must_use]
pub fn scan_nm_with(nm: &RawMessage, limits: ParseLimits) -> NmScan {
    let mut scan = NmScan::default();
    // A top level over the limit is only scanned as bytes, never descended into.
    let mut budget = message_budget(nm, limits).unwrap_or_else(|| {
        FieldBudget::new(ParseLimits {
            max_depth: 0,
            ..limits
        })
    });
    visit(&nm.fields, &mut budget, &mut scan);
    scan
}

fn visit(fields: &[RawField], budget: &mut FieldBudget, scan: &mut NmScan) {
    for field in fields {
        let RawValue::Bytes(bytes) = &field.value else {
            continue;
        };
        if budget.depth() < MAX_NM_DEPTH
            && let Ok(inner) = budget.parse_nested(bytes)
        {
            budget.descend(|budget| visit(&inner, budget, scan));
            continue;
        }
        scan_leaf(bytes, scan);
    }
}

fn scan_leaf(bytes: &[u8], scan: &mut NmScan) {
    if scan.channel_id.is_none()
        && let Some(id) = find_channel_id(bytes)
    {
        scan.channel_id = Some(id);
    }
    if scan.address.is_some() || scan.bad_address.is_some() {
        return;
    }
    let is_token_byte =
        |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'[' | b']');
    // The whole value is one token: an address in a field of its own (see `scan_nm`).
    let whole_value = bytes.iter().all(is_token_byte);
    for token in bytes.split(|b| !is_token_byte(b)) {
        let Ok(token) = std::str::from_utf8(token) else {
            continue;
        };
        match parse_address_token(token, whole_value) {
            Some(Ok(address)) => {
                scan.address = Some(address);
                return;
            }
            Some(Err(())) => {
                scan.bad_address = Some(token.chars().take(96).collect());
                return;
            }
            None => {}
        }
    }
}

/// The first `$Channel_World#<digits>` in `bytes`, if its number is non-zero and fits a u64.
fn find_channel_id(bytes: &[u8]) -> Option<u64> {
    let mut rest = bytes;
    while let Some(pos) = rest
        .windows(CHANNEL_MARKER.len())
        .position(|w| w == CHANNEL_MARKER)
    {
        let after = rest.get(pos + CHANNEL_MARKER.len()..).unwrap_or_default();
        let digits = after.iter().take_while(|b| b.is_ascii_digit()).count();
        if let Some(number) = after.get(..digits)
            && let Ok(text) = std::str::from_utf8(number)
            && let Ok(id) = text.parse::<u64>()
            && id != 0
        {
            return Some(id);
        }
        rest = after;
    }
    None
}

/// `Some(Ok)` for an address token, `Some(Err)` for an address-shaped token with a bad port,
/// `None` for anything else. `whole_value` also admits an unbracketed IPv6 literal and a
/// single-label host name (see [`scan_nm`]).
fn parse_address_token(token: &str, whole_value: bool) -> Option<Result<WorldAddress, ()>> {
    if token.starts_with('[') {
        let addr: SocketAddr = token.parse().ok()?;
        return Some(if addr.port() == 0 {
            Err(())
        } else {
            Ok(WorldAddress {
                host: Host::Ip(addr.ip()),
                port: addr.port(),
            })
        });
    }
    let (host, port) = token.rsplit_once(':')?;
    if port.is_empty() || port.len() > 6 || !port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let host = if let Ok(v4) = host.parse::<Ipv4Addr>() {
        Host::Ip(IpAddr::V4(v4))
    } else if let (true, Ok(v6)) = (whole_value, host.parse::<Ipv6Addr>()) {
        Host::Ip(IpAddr::V6(v6))
    } else if is_host_name(host)
        && (whole_value || host.contains('.') || host.eq_ignore_ascii_case("localhost"))
    {
        Host::Name(host.to_owned())
    } else {
        return None;
    };
    Some(match port.parse::<u16>() {
        Ok(port) if port != 0 => Ok(WorldAddress { host, port }),
        _ => Err(()),
    })
}

// ---------------------------------------------------------------------------------------------
// World connection
// ---------------------------------------------------------------------------------------------

/// `WORLD_HANDSHAKE {0: version, 1: "1", 2: account id, 3: email, 4: 1}` (msg §3.2).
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

/// `WORLD_HANDSHAKE_DONE`, empty (msg §3.2).
#[must_use]
pub fn world_handshake_done() -> RawMessage {
    msgs::WorldHandshakeDone::default().to_raw()
}

/// A fresh session nonce for `WORLD_LOGIN` field 5 and `WORLD_POST_LOGIN_ACK` field 1: a random
/// 32-bit value read as signed, so negative values travel as zigzag (msg §3.2; P1 draws it from
/// `mt19937`). Falls back to a clock-derived value if the OS random source fails.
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

/// `WORLD_LOGIN {0: account id, 1: AUTH_RESP1 token, 2: 1, 5: nonce, 6: signature, 7: ticket
/// XML}` (msg §3.2, ticket §6.2). Integers by the value rule, as P1's `put_int_field`.
#[must_use]
pub fn world_login(identity: &TestIdentity, resp1_token: i64, nonce: i32) -> RawMessage {
    let mut message = msgs::WorldLogin {
        account_id: identity.account_id(),
        resp1_token,
        session_nonce: nonce,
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

/// The outcome of `WORLD_LOGIN_FINISHED` (msg §3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginFinished {
    /// Field 0 is exactly `00 00` on wire 6: P1 treats this as a failed login.
    Refused,
    /// Anything else, including a missing field 0. The token is the last field 1 of any integer
    /// wire, 0 when absent (P1 keeps the last match and defaults to 0).
    Accepted {
        /// The token for `WORLD_POST_LOGIN_ACK` field 2.
        token: i64,
    },
}

/// Reads `WORLD_LOGIN_FINISHED` the way P1 does (msg §3.2).
#[must_use]
pub fn login_finished(msg: &RawMessage) -> LoginFinished {
    let refused = msg.fields.iter().any(|f| {
        f.num == 0 && matches!(&f.value, RawValue::Bytes(b) if b.as_ref() == [0u8, 0].as_slice())
    });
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

/// `WORLD_POST_LOGIN_ACK {0: account id, 1: nonce, 2: login-finished token}`, the first and only
/// message on the map-data connection (msg §3.3, §4.6).
#[must_use]
pub fn post_login_ack(account_id: u64, nonce: i32, token: i64) -> RawMessage {
    let mut message = msgs::WorldPostLoginAck {
        account_id,
        session_nonce: nonce,
        login_finished_token: token,
        unknown_fields: Vec::new(),
    };
    let raw = message.to_raw();
    message.session_nonce.zeroize();
    message.login_finished_token.zeroize();
    raw
}

/// The map-data connection goes to the world socket's numeric peer address and the same port
/// (msg §3.2, frame §7; P1 `conn_.peer_ip()`).
#[must_use]
pub fn mapdata_target(world_peer: SocketAddr) -> SocketAddr {
    world_peer
}

/// `WORLD_CHANNEL_JOIN {0: channel id}`; P1 sends 0 (as wire 0) when it never saw a
/// `$Channel_World#` number (msg §3.2).
#[must_use]
pub fn channel_join(channel_id: u64) -> RawMessage {
    msgs::WorldChannelJoin {
        channel_id,
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// `WORLD_CHANNEL_JOIN2 {0: 210}` (msg §3.2; P1's constant, meaning unknown).
#[must_use]
pub fn channel_join2() -> RawMessage {
    msgs::WorldChannelJoin2::default().to_raw()
}

/// `WORLD_READY`, empty, at most once per world connection (msg §3.2).
#[must_use]
pub fn world_ready() -> RawMessage {
    msgs::WorldReady::default().to_raw()
}

/// P1 sends `WORLD_READY` this long after the first `WORLD_DATA` unless `WORLD_MAP_DATA` made it
/// go out first (msg §3.2). The default of [`crate::ClientConfig::ready_delay`].
pub const READY_DELAY: Duration = Duration::from_millis(1500);

/// The own entity id from `WORLD_LOCAL_PLAYER_LOADED`: the last field 0 on wire 3, if non-zero
/// (P1 reads only wire 3 and ignores 0; msg §3.2).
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

/// Whether a world message is game content P1 hands to its API handler, which exists only from
/// the first `WORLD_DATA` on; earlier ones are dropped (msg §3.2). This client drops them too
/// and notes it in the trace.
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
/// `LoadPlayer` status) but needs the entity id as the actor of everything it sends afterwards,
/// and a movement test needs it too.
pub const IN_GAME_NEEDS_LOCAL_PLAYER: bool = true;

// ---------------------------------------------------------------------------------------------
// Anti-cheat, keepalives, refusals
// ---------------------------------------------------------------------------------------------

/// `WORLD_XC_CHALLENGE` ends the session with a clear error, on whichever connection it comes.
/// P1 answers challenges with an anti-cheat response it computes; our server never issues one
/// (docs/03-investigation-answers.md §2.5), so a challenge means the client is not talking to
/// our troved.
#[must_use]
pub fn is_xc_challenge(type_id: u32) -> bool {
    type_id == msgs::WorldXcChallenge::TYPE_ID
}

/// What the client does with `NET_KEEPALIVE`.
///
/// P1 ignores keepalives and never sends one (msg §4.9); whether the real client answers them is
/// unknown (S2b item 10). INFERRED default: while in game, echo each one on the connection it
/// came on, with the same fields, as one flag-0 frame, so a server that measures liveness sees an
/// answer and one that does not can ignore it. During login keepalives are only recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KeepalivePolicy {
    /// Echo each keepalive while in game.
    #[default]
    Echo,
    /// Ignore them, as P1 does.
    Ignore,
}

/// The echo of a keepalive: the same type and fields.
#[must_use]
pub fn keepalive_echo(keepalive: &RawMessage) -> RawMessage {
    RawMessage {
        type_id: msgs::NetKeepalive::TYPE_ID,
        fields: keepalive.fields.clone(),
    }
}

/// INFERRED login refusal: P1 knows no explicit "login refused" message on the AS connection; it
/// moves on to the next AS host when the connection ends before a world address arrived (msg
/// §4.1). This client reports such a close as a refused login. A `WORLD_LOGIN_FINISHED` with
/// status `00 00` is the refusal on the world connection (msg §3.2).
pub const AS_CLOSE_BEFORE_ASSIGNMENT_IS_REFUSAL: bool = true;

// ---------------------------------------------------------------------------------------------
// Movement and world content
// ---------------------------------------------------------------------------------------------

/// A 3-vector of `f32`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct Vec3 {
    /// X.
    pub x: f32,
    /// Y (up, as in Trove's block coordinates; INFERRED).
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
}

/// One movement step: a position, and optionally a rotation and a velocity.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct Movement {
    /// Where the player is.
    pub position: Vec3,
    /// Euler angles in radians: x pitch, y yaw, z roll (INFERRED, see [`rotation_update`]).
    pub rotation: Option<Vec3>,
    /// Velocity in blocks per second (INFERRED).
    pub velocity: Option<Vec3>,
}

/// `WORLD_POSITION_UPDATE` as this client sends it.
///
/// P1 only names the type, "high-frequency position tick", sent and received (msg §5); no layout
/// is known, and S7b maps it. INFERRED layout, chosen to match the hints for the related
/// `WORLD_ENTITY_POSITION` ("entity id + x/y/z") and to use the only vector encoding the protocol
/// is known to have (NetEventParams `vec3f`, msg §1.11):
///
/// - field 0: the own entity id (integer, value rule);
/// - field 1: the position as wire 6, 12 bytes, three `f32` little-endian (x, y, z).
#[must_use]
pub fn position_update(entity_id: u64, position: Vec3) -> RawMessage {
    RawMessage {
        type_id: msgs::WorldPositionUpdate::TYPE_ID,
        fields: vec![
            RawField::uint(0, entity_id),
            RawField::bytes(1, Bytes::copy_from_slice(&position.to_le_bytes())),
        ],
    }
}

/// `WORLD_ROTATION_UPDATE` as this client sends it.
///
/// P1: "high-frequency rotation/velocity tick", sent and received (msg §5); no layout is known.
/// INFERRED layout, parallel to [`position_update`]:
///
/// - field 0: the own entity id;
/// - field 1: the rotation as `vec3f` (pitch, yaw, roll in radians);
/// - field 2: the velocity as `vec3f`, when given.
#[must_use]
pub fn rotation_update(entity_id: u64, rotation: Vec3, velocity: Option<Vec3>) -> RawMessage {
    let mut fields = vec![
        RawField::uint(0, entity_id),
        RawField::bytes(1, Bytes::copy_from_slice(&rotation.to_le_bytes())),
    ];
    if let Some(velocity) = velocity {
        fields.push(RawField::bytes(
            2,
            Bytes::copy_from_slice(&velocity.to_le_bytes()),
        ));
    }
    RawMessage {
        type_id: msgs::WorldRotationUpdate::TYPE_ID,
        fields,
    }
}

/// An integer field as a non-negative id.
fn int_field(msg: &RawMessage, num: u32) -> Option<u64> {
    let field = msg.field(num)?;
    match field.value {
        RawValue::Zero => Some(0),
        RawValue::One => Some(1),
        RawValue::Varint(v) => Some(v),
        RawValue::Zigzag(v) => u64::try_from(v).ok(),
        _ => None,
    }
}

/// A number from an integer wire or a 4- or 8-byte little-endian float (INFERRED: P1's comments
/// give x/y/z fields without wires).
fn number_field(msg: &RawMessage, num: u32) -> Option<f32> {
    let field = msg.field(num)?;
    match &field.value {
        RawValue::Zero => Some(0.0),
        RawValue::One => Some(1.0),
        RawValue::Varint(v) => Some(*v as f32),
        RawValue::Zigzag(v) => Some(*v as f32),
        RawValue::Bytes(b) if b.len() == 4 => {
            Some(f32::from_le_bytes(<[u8; 4]>::try_from(&b[..]).ok()?))
        }
        RawValue::Bytes(b) if b.len() == 8 => {
            Some(f64::from_le_bytes(<[u8; 8]>::try_from(&b[..]).ok()?) as f32)
        }
        _ => None,
    }
}

/// A vector carried as one `vec3f` field, or as three number fields from `num`.
fn vec3_at(msg: &RawMessage, num: u32) -> Option<Vec3> {
    if let Some(RawField {
        value: RawValue::Bytes(b),
        ..
    }) = msg.field(num)
        && let Some(v) = Vec3::from_le_bytes(b)
    {
        return Some(v);
    }
    Some(Vec3::new(
        number_field(msg, num)?,
        number_field(msg, num + 1)?,
        number_field(msg, num + 2)?,
    ))
}

/// Longest type name or event name kept from a received message.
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
    /// The entity id: field 0, else field 1, as an integer (INFERRED; P1 does not say where it
    /// is).
    pub entity_id: Option<u64>,
    /// Field 2, "type name" (P1 comment, msg §3.2).
    pub type_name: Option<String>,
    /// Fields 3 to 5, "x/y/z" (P1 comment), when all three read as numbers.
    pub position: Option<Vec3>,
}

/// Reads `WORLD_SPAWN_ENTITY` leniently: what does not parse stays `None`.
#[must_use]
pub fn parse_spawn(msg: &RawMessage) -> SpawnInfo {
    SpawnInfo {
        entity_id: int_field(msg, 0).or_else(|| int_field(msg, 1)),
        type_name: short_text(msg, 2),
        position: vec3_at(msg, 3),
    }
}

/// The fields of a wire-6 value that holds a nested field sequence, as a message of the same
/// type, parsed within the message's parse limits.
fn nested_fields(msg: &RawMessage, num: u32, limits: ParseLimits) -> Option<RawMessage> {
    let RawValue::Bytes(bytes) = &msg.field(num)?.value else {
        return None;
    };
    let mut budget = message_budget(msg, limits)?;
    Some(RawMessage {
        type_id: msg.type_id,
        fields: budget.parse_nested(bytes).ok()?,
    })
}

/// Reads a position from `WORLD_POSITION_UPDATE` or `WORLD_ENTITY_POSITION`: entity id in field
/// 0 and the position as a `vec3f` in field 1 or as numbers in fields 1 to 3 (INFERRED, the
/// layout this client sends and P1's "entity id + x/y/z").
///
/// Also read (INFERRED): troved's relay form, where field 1 nests the mover's own fields, laid
/// out as [`position_update`] writes them (`crates/troved/src/protocol.rs`, `relay_position`,
/// PROVISIONAL there). The entity is then the outer field 0, the mover troved names.
#[must_use]
pub fn parse_entity_position(msg: &RawMessage) -> Option<(u64, Vec3)> {
    parse_entity_position_with(msg, default_parse_limits())
}

/// [`parse_entity_position`] within `limits`: the nested relay form is parsed only when it fits.
#[must_use]
pub fn parse_entity_position_with(msg: &RawMessage, limits: ParseLimits) -> Option<(u64, Vec3)> {
    let entity = int_field(msg, 0)?;
    let position = vec3_at(msg, 1).or_else(|| vec3_at(&nested_fields(msg, 1, limits)?, 1))?;
    Some((entity, position))
}

/// Reads `WORLD_ROTATION_UPDATE`: entity id, rotation and optional velocity, as this client
/// sends them (INFERRED), or nested in field 1 as troved relays them
/// (`crates/troved/src/protocol.rs`, `relay_rotation`; see [`parse_entity_position`]).
#[must_use]
pub fn parse_rotation(msg: &RawMessage) -> Option<(u64, Vec3, Option<Vec3>)> {
    parse_rotation_with(msg, default_parse_limits())
}

/// [`parse_rotation`] within `limits`: the nested relay form is parsed only when it fits.
#[must_use]
pub fn parse_rotation_with(
    msg: &RawMessage,
    limits: ParseLimits,
) -> Option<(u64, Vec3, Option<Vec3>)> {
    let entity = int_field(msg, 0)?;
    let (rotation, velocity) =
        rotation_fields(msg).or_else(|| rotation_fields(&nested_fields(msg, 1, limits)?))?;
    Some((entity, rotation, velocity))
}

/// Rotation in field 1 and optional velocity in field 2, both as `vec3f`.
fn rotation_fields(msg: &RawMessage) -> Option<(Vec3, Option<Vec3>)> {
    let RawValue::Bytes(rot) = &msg.field(1)?.value else {
        return None;
    };
    let rotation = Vec3::from_le_bytes(rot)?;
    let velocity = match msg.field(2).map(|f| &f.value) {
        Some(RawValue::Bytes(b)) => Vec3::from_le_bytes(b),
        _ => None,
    };
    Some((rotation, velocity))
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
        entity_id: int_field(msg, 0),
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

/// The event that switches the player's class (P1's hotkeys, msg §3.2).
pub const SET_CLASS: &str = "SetClass";

/// Field 4 of `SetClass`, "from real captures" according to P1 (msg §3.2).
pub const SET_CLASS_CONSTANT: u32 = 10;

/// Most parameters read from a received event; more makes it unreadable (ours).
pub const MAX_NET_EVENT_PARAMS: usize = 64;

/// One parameter of a `NetEventParams` blob, by kind (msg §1.11, `blobs.yaml`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum NetParam {
    /// Kind 0: a signed integer, zigzag varint.
    Int(i64),
    /// Kind 1: an unsigned integer or a bool, varint.
    Uint(u64),
    /// Kind 3: a signed 64-bit integer, 8 bytes little-endian.
    Int64(i64),
    /// Kind 4: a string, varint length and bytes.
    Text(String),
    /// Kind 5: an `f32`, 4 bytes little-endian.
    F32(f32),
    /// Kind 6: an `f64`, 8 bytes little-endian.
    F64(f64),
    /// Kind 7: three `f32`, 12 bytes little-endian.
    Vec3f(Vec3),
    /// Kind 8: three zigzag varints.
    Vec3([i64; 3]),
}

impl NetParam {
    fn kind(&self) -> i64 {
        match self {
            Self::Int(_) => 0,
            Self::Uint(_) => 1,
            Self::Int64(_) => 3,
            Self::Text(_) => 4,
            Self::F32(_) => 5,
            Self::F64(_) => 6,
            Self::Vec3f(_) => 7,
            Self::Vec3(_) => 8,
        }
    }

    /// The value as a signed integer, for the integer kinds.
    #[must_use]
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(value) | Self::Int64(value) => Some(*value),
            Self::Uint(value) => i64::try_from(*value).ok(),
            _ => None,
        }
    }
}

/// A named game event the client sends: `WORLD_NET_EVENT` (msg §3.2). The actor is always the
/// player's own entity.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NetEvent {
    /// The event name, e.g. `SetClass`.
    pub name: String,
    /// The parameters, in order.
    pub params: Vec<NetParam>,
    /// Field 4, the per-name constant P1 sends; omitted when `None`.
    pub constant: Option<u32>,
}

impl NetEvent {
    /// `SetClass` with P1's parameters `(int class, uint 0)` and constant 10 (msg §3.2). Which
    /// class a number names is unknown until S7c; troved maps it through its class table.
    #[must_use]
    pub fn set_class(class: i64) -> Self {
        Self {
            name: SET_CLASS.to_owned(),
            params: vec![NetParam::Int(class), NetParam::Uint(0)],
            constant: Some(SET_CLASS_CONSTANT),
        }
    }
}

/// Writes a `NetEventParams` blob: `[kind as zigzag varint][value]` pairs, no count, no
/// terminator (msg §1.11). An empty list gives an empty blob, as P1's encoder writes it.
#[must_use]
pub fn net_event_params(params: &[NetParam]) -> Vec<u8> {
    let mut out = Writer::with_capacity(4 * params.len());
    for param in params {
        out.zigzag(param.kind());
        match param {
            NetParam::Int(value) => {
                out.zigzag(*value);
            }
            NetParam::Uint(value) => {
                out.varint(*value);
            }
            NetParam::Int64(value) => {
                out.bytes(&value.to_le_bytes());
            }
            NetParam::Text(text) => {
                out.length_delimited(text.as_bytes());
            }
            NetParam::F32(value) => {
                out.bytes(&value.to_le_bytes());
            }
            NetParam::F64(value) => {
                out.bytes(&value.to_le_bytes());
            }
            NetParam::Vec3f(value) => {
                out.bytes(&value.to_le_bytes());
            }
            NetParam::Vec3(values) => {
                for value in values {
                    out.zigzag(*value);
                }
            }
        }
    }
    out.into_vec()
}

/// Reads a `NetEventParams` blob leniently: `None` for a kind this client does not read (2, 9,
/// 10, 11, 12 and up, negative), a cut-short value, or more than [`MAX_NET_EVENT_PARAMS`]
/// parameters. Never panics.
#[must_use]
pub fn parse_net_event_params(blob: &[u8]) -> Option<Vec<NetParam>> {
    let mut reader = Reader::new(blob);
    let mut params = Vec::new();
    while !reader.is_empty() {
        if params.len() >= MAX_NET_EVENT_PARAMS {
            return None;
        }
        let param = match reader.read_zigzag().ok()? {
            0 => NetParam::Int(reader.read_zigzag().ok()?),
            1 => NetParam::Uint(reader.read_varint().ok()?),
            3 => NetParam::Int64(i64::from_le_bytes(fixed(&mut reader, 8)?.try_into().ok()?)),
            4 => {
                let range = reader.read_length_delimited().ok()?;
                let bytes = blob.get(range)?;
                NetParam::Text(
                    String::from_utf8_lossy(bytes)
                        .chars()
                        .take(MAX_NAME_LEN)
                        .collect(),
                )
            }
            5 => NetParam::F32(f32::from_le_bytes(fixed(&mut reader, 4)?.try_into().ok()?)),
            6 => NetParam::F64(f64::from_le_bytes(fixed(&mut reader, 8)?.try_into().ok()?)),
            7 => NetParam::Vec3f(Vec3::from_le_bytes(fixed(&mut reader, 12)?)?),
            8 => NetParam::Vec3([
                reader.read_zigzag().ok()?,
                reader.read_zigzag().ok()?,
                reader.read_zigzag().ok()?,
            ]),
            _ => return None,
        };
        params.push(param);
    }
    Some(params)
}

/// `len` bytes of a parameter, or `None` when the blob ends first.
fn fixed<'a>(reader: &mut Reader<'a>, len: usize) -> Option<&'a [u8]> {
    reader.read_slice(len).ok()
}

/// `WORLD_NET_EVENT {0: actor, 1: params, 2: name, 4: constant}` as P1 builds it (msg §3.2):
/// integers by the value rule, the params blob always present (empty for none).
#[must_use]
pub fn net_event(actor: u64, event: &NetEvent) -> RawMessage {
    msgs::WorldNetEvent {
        entity_id: actor,
        params: trove_codec::Blob::new("NetEventParams", net_event_params(&event.params)),
        event_name: event.name.clone(),
        event_constant: event.constant,
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// Another player's class change: a `SetClass` net event naming that player, with an integer
/// first parameter. `(actor, class number)`.
///
/// INFERRED: no source shows how the official server tells a client that another player
/// switched class. troved sends the event the switching client sent, with the switching player as
/// the actor (`crates/troved/src/protocol.rs`, `set_class_event`), after a player's spawn as well.
#[must_use]
pub fn class_change(msg: &RawMessage) -> Option<(u64, i64)> {
    if msg.type_id != msgs::WorldNetEvent::TYPE_ID || short_text(msg, 2)? != SET_CLASS {
        return None;
    }
    let actor = int_field(msg, 0)?;
    let RawValue::Bytes(blob) = &msg.field(1)?.value else {
        return None;
    };
    let class = parse_net_event_params(blob)?.first()?.as_i64()?;
    Some((actor, class))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        let digits: String = text.split_whitespace().collect();
        (0..digits.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&digits[i..i + 2], 16).expect("hex"))
            .collect()
    }

    fn nm(fields: Vec<RawField>) -> RawMessage {
        RawMessage {
            type_id: msgs::NetNm::TYPE_ID,
            fields,
        }
    }

    fn nm_with_text(texts: &[&str]) -> RawMessage {
        let inner: Vec<RawField> = texts
            .iter()
            .enumerate()
            .map(|(i, t)| RawField::text(i as u32, t))
            .collect();
        nm(vec![
            RawField::nested(1, &inner),
            RawField::new(2, RawValue::Varint(u64::from(msgs::NmWorldInfo::TYPE_ID))),
        ])
    }

    #[test]
    fn framing_follows_p1_builders() {
        assert_eq!(framing(Outgoing::AuthLogin), SendFraming::LoginPair);
        assert_eq!(framing(Outgoing::WorldLogin), SendFraming::LoginPair);
        assert_eq!(framing(Outgoing::LoginFollowup), SendFraming::RawPair);
        assert_eq!(framing(Outgoing::PreChallengeReply), SendFraming::Empty);
        assert_eq!(framing(Outgoing::AuthHandshake), SendFraming::Plain);
        assert_eq!(
            SendFraming::LoginPair.frames(),
            &[(Flag::Plain, false), (Flag::Deflated, true)]
        );
        assert_eq!(
            SendFraming::RawPair.frames(),
            &[(Flag::Deflated, false), (Flag::Plain, true)]
        );
        assert_eq!(connection(Outgoing::PostLoginAck), Some(Conn::MapData));
        assert_eq!(connection(Outgoing::LoginFollowup), Some(Conn::As));
        assert_eq!(connection(Outgoing::KeepaliveEcho), None);
    }

    #[test]
    fn handshake_matches_the_schema_example() {
        let bytes = auth_handshake("STABLE-103-455").encode().expect("encodes");
        assert_eq!(
            bytes,
            hex(
                "19 00 00 00 e0 c1 09 06 06 0e 53 54 41 42 4c 45 2d 31 30 33 2d 34 35 35 0e 01 31 11 0f"
            )
        );
        let ack = RawMessage {
            type_id: msgs::AuthHandshakeAck::TYPE_ID,
            fields: vec![RawField::text(0, "anything")],
        };
        assert!(handshake_accepted(&ack));
        assert!(!handshake_accepted(&RawMessage::empty(
            msgs::AuthHandshakeAck::TYPE_ID
        )));
        assert!(is_version_rejection(0x0DFA_778D));
        assert!(!is_version_rejection(msgs::AuthHandshakeAck::TYPE_ID));
    }

    #[test]
    fn followup_matches_p1_bytes() {
        // The schema example (messages/as.yaml): fake account 12345678, echo bytes aa.
        let bytes = login_followup(12_345_678, &[0xaa; RESP2_ECHO_LEN])
            .encode()
            .expect("encodes");
        assert_eq!(
            bytes,
            hex(
                "1d 00 00 00 cc 6b fd 01 0e 11 03 ce c2 f1 05 aa aa aa aa aa aa aa aa aa aa 21 0f 13 cc fe af 59 0f"
            )
        );
        // A 5-byte account id varint gets the right inner length (P1 would write 17).
        let long = login_followup(1 << 30, &[0; RESP2_ECHO_LEN]);
        let RawValue::Bytes(body) = &long.fields[0].value else {
            panic!("body is wire 6")
        };
        assert_eq!(body.len(), 1 + 5 + RESP2_ECHO_LEN + 2);
    }

    #[test]
    fn resp2_echo_is_relative_to_the_message() {
        let mut resp2 = vec![0x0e, 0, 0, 0, 0xf6, 0x70, 0xc6, 0x07];
        resp2.extend(1..=10u8);
        assert_eq!(resp2_echo(&resp2), Some([1, 2, 3, 4, 5, 6, 7, 8, 9, 10]));
        assert_eq!(resp2_echo(&resp2[..17]), None);
    }

    #[test]
    fn resp1_and_login_finished_follow_p1() {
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
        assert_eq!(
            login_finished(&finished(vec![RawField::bytes(0, vec![0u8, 0])])),
            LoginFinished::Refused
        );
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
    fn local_player_needs_wire_3_and_non_zero() {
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
        // The generated type forces wire 3, so a server built on it is understood.
        let typed = msgs::WorldLocalPlayerLoaded {
            entity_id: 1,
            unknown_fields: vec![],
        }
        .to_raw();
        assert_eq!(local_player_entity(&typed), Some(1));
    }

    #[test]
    fn nm_scan_finds_literals_names_and_channels() {
        let scan = scan_nm(&nm_with_text(&["127.0.0.1:37001", "$Channel_World#123"]));
        assert_eq!(
            scan.address,
            Some(WorldAddress {
                host: Host::Ip("127.0.0.1".parse().expect("ip")),
                port: 37001
            })
        );
        assert_eq!(scan.channel_id, Some(123));

        let scan = scan_nm(&nm_with_text(&[
            "world ams-c12-b01.ams.triongames.com:37001 ready",
        ]));
        assert_eq!(
            scan.address.map(|a| a.to_string()),
            Some("ams-c12-b01.ams.triongames.com:37001".to_owned())
        );

        let scan = scan_nm(&nm_with_text(&["[fd00::5]:4000"]));
        assert_eq!(
            scan.address.map(|a| a.to_string()),
            Some("[fd00::5]:4000".to_owned())
        );

        let scan = scan_nm(&nm_with_text(&["localhost:4000"]));
        assert!(scan.address.is_some());

        // Not addresses: times, version strings, bare words with a port in running text.
        let scan = scan_nm(&nm_with_text(&[
            "12:30:45",
            "STABLE-103-455",
            "a word:80 in text",
            "1.2.3:4",
        ]));
        assert_eq!(scan, NmScan::default());

        // Port 0 or above 65535 is a bad address (P1 exits on it).
        let scan = scan_nm(&nm_with_text(&["10.0.0.1:0"]));
        assert_eq!(scan.bad_address.as_deref(), Some("10.0.0.1:0"));
        let scan = scan_nm(&nm_with_text(&["host.example:70000"]));
        assert!(scan.bad_address.is_some());

        // Channel 0 is never stored; the first non-zero one in a value wins.
        let scan = scan_nm(&nm_with_text(&["$Channel_World#0 $Channel_World#77"]));
        assert_eq!(scan.channel_id, Some(77));
    }

    #[test]
    fn nm_values_that_are_exactly_host_and_port_take_any_ip_or_host_name() {
        // troved writes `<address>:<port>` into a field of its own
        // (crates/troved/src/protocol.rs, `world_assignment`), IPv6 literals in brackets, and
        // its configuration accepts single-label host names; unbracketed IPv6 is read too.
        for (text, expected) in [
            ("::1:37001", "[::1]:37001"),
            ("fd00::5:4000", "[fd00::5]:4000"),
            ("::ffff:10.0.0.1:4000", "[::ffff:10.0.0.1]:4000"),
            ("troveps:6560", "troveps:6560"),
            ("10.0.0.7:37001", "10.0.0.7:37001"),
            ("[fd00::5]:4000", "[fd00::5]:4000"),
        ] {
            let scan = scan_nm(&nm_with_text(&[text]));
            assert_eq!(
                scan.address.map(|a| a.to_string()).as_deref(),
                Some(expected),
                "{text}"
            );
        }
        let scan = scan_nm(&nm_with_text(&["::1:0"]));
        assert_eq!(scan.bad_address.as_deref(), Some("::1:0"));
        let scan = scan_nm(&nm_with_text(&["troveps:70000"]));
        assert!(scan.bad_address.is_some());
        // Inside running text the strict rule stays: no single labels, no bare IPv6.
        for text in ["see word:80 here", "at ::1:37001 now", "12:30:45"] {
            assert_eq!(scan_nm(&nm_with_text(&[text])), NmScan::default(), "{text}");
        }
    }

    #[test]
    fn nm_scan_does_not_glue_length_bytes() {
        // A 49-byte host string has the printable length byte '1' (0x31) in front of it.
        let host = "abcdefghijklmnopqrstuvwxyz0123.triongames.com:37001";
        assert_eq!(host.len(), 51);
        let host49 = &host[2..];
        assert_eq!(host49.len(), 49);
        let scan = scan_nm(&nm_with_text(&[host49]));
        assert_eq!(scan.address.map(|a| a.to_string()), Some(host49.to_owned()));
    }

    #[test]
    fn nm_scan_is_bounded_and_total() {
        // Deep nesting stops at the depth limit without panicking.
        let mut fields = vec![RawField::text(0, "10.0.0.2:5000")];
        for _ in 0..20 {
            fields = vec![RawField::nested(1, &fields)];
        }
        let _ = scan_nm(&nm(fields));
        // Binary junk yields nothing.
        let junk: Vec<u8> = (0..=255u8).collect();
        assert_eq!(
            scan_nm(&nm(vec![RawField::bytes(1, junk)])),
            NmScan::default()
        );
    }

    #[test]
    fn nm_scan_within_the_parse_limits_reads_what_does_not_fit_as_text() {
        let nm = nm_with_text(&[
            "10.0.0.2:5000",
            "$Channel_World#12",
            "filler",
            "more filler",
        ]);
        let full = scan_nm(&nm);
        assert_eq!(
            full.address.as_ref().map(ToString::to_string).as_deref(),
            Some("10.0.0.2:5000")
        );
        // The body holds four fields: with room for the top level only, or no nesting at all, it is
        // scanned as bytes, which still finds both (as P1 finds them in raw segments).
        for limits in [
            ParseLimits {
                max_fields: 5,
                ..default_parse_limits()
            },
            ParseLimits {
                max_depth: 0,
                ..default_parse_limits()
            },
        ] {
            assert_eq!(scan_nm_with(&nm, limits), full, "{limits:?}");
        }
        // A top level over the limit is scanned as bytes too, never descended into.
        let limits = ParseLimits {
            max_fields: 1,
            ..default_parse_limits()
        };
        assert_eq!(scan_nm_with(&nm, limits), full);
    }

    #[test]
    fn nm_scan_does_not_descend_into_a_sequence_the_limits_refuse() {
        // A 58-byte value has the length byte ':' (0x3a) in front of it. Parsed as a nested field
        // it is an address; read as bytes, the ':' glues onto it and it is none.
        let address = "abcdefghijklmnopqrstuvwxyz0123456789abcd.example.com:37001";
        assert_eq!(address.len(), 58);
        let nm = nm_with_text(&[address]);
        assert_eq!(
            scan_nm(&nm).address.map(|a| a.to_string()).as_deref(),
            Some(address)
        );
        // The top level holds two fields: no room for the nested one, then no nesting at all.
        for limits in [
            ParseLimits {
                max_fields: 2,
                ..default_parse_limits()
            },
            ParseLimits {
                max_depth: 0,
                ..default_parse_limits()
            },
        ] {
            assert_eq!(scan_nm_with(&nm, limits).address, None, "{limits:?}");
        }
        assert_eq!(
            scan_nm_with(
                &nm,
                ParseLimits {
                    max_fields: 3,
                    max_depth: 1,
                    ..default_parse_limits()
                }
            )
            .address
            .map(|a| a.to_string())
            .as_deref(),
            Some(address)
        );
    }

    #[test]
    fn the_default_parse_limits_admit_large_nested_messages() {
        // Far beyond trove-codec's strict pre-authentication preset (64 fields, 4 levels).
        let mut inner: Vec<RawField> = (0..2000).map(|i| RawField::uint(i + 2, 5)).collect();
        inner.insert(0, RawField::text(0, "10.0.0.2:5000"));
        let mut fields = vec![RawField::nested(1, &inner)];
        for _ in 0..3 {
            fields = vec![RawField::nested(1, &fields)];
        }
        assert_eq!(
            scan_nm(&nm(fields))
                .address
                .map(|a| a.to_string())
                .as_deref(),
            Some("10.0.0.2:5000")
        );
        assert!(default_parse_limits().max_fields > 2004);
        assert!(default_parse_limits().max_depth >= MAX_NM_DEPTH);
    }

    #[test]
    fn nested_movement_is_read_only_within_the_parse_limits() {
        let pos = Vec3::new(3.5, 64.0, -1.25);
        let msg = RawMessage {
            type_id: msgs::WorldEntityPosition::TYPE_ID,
            fields: vec![
                RawField::uint(0, 77),
                RawField::nested(1, &position_update(77, pos).fields),
            ],
        };
        assert_eq!(
            parse_entity_position_with(&msg, default_parse_limits()),
            Some((77, pos))
        );
        let flat = ParseLimits {
            max_depth: 0,
            ..default_parse_limits()
        };
        assert_eq!(parse_entity_position_with(&msg, flat), None);
        // Two top-level fields and two nested ones: three fields do not fit.
        let tight = ParseLimits {
            max_fields: 3,
            ..default_parse_limits()
        };
        assert_eq!(parse_entity_position_with(&msg, tight), None);
        let enough = ParseLimits {
            max_fields: 4,
            ..default_parse_limits()
        };
        assert_eq!(parse_entity_position_with(&msg, enough), Some((77, pos)));

        let rot = Vec3::new(0.0, 1.5, 0.0);
        let msg = RawMessage {
            type_id: msgs::WorldRotationUpdate::TYPE_ID,
            fields: vec![
                RawField::uint(0, 77),
                RawField::nested(1, &rotation_update(77, rot, None).fields),
            ],
        };
        assert_eq!(
            parse_rotation_with(&msg, default_parse_limits()),
            Some((77, rot, None))
        );
        assert_eq!(parse_rotation_with(&msg, flat), None);
    }

    #[test]
    fn movement_round_trips() {
        let pos = Vec3::new(1.5, -2.0, 300.25);
        let msg = position_update(4242, pos);
        let parsed = RawMessage::parse(msg.encode().expect("encodes")).expect("parses");
        assert_eq!(parse_entity_position(&parsed), Some((4242, pos)));

        let rot = Vec3::new(0.0, 1.25, 0.0);
        let vel = Vec3::new(4.0, 0.0, 0.0);
        let msg = rotation_update(4242, rot, Some(vel));
        let parsed = RawMessage::parse(msg.encode().expect("encodes")).expect("parses");
        assert_eq!(parse_rotation(&parsed), Some((4242, rot, Some(vel))));

        // WORLD_ENTITY_POSITION with three integer fields also reads.
        let msg = RawMessage {
            type_id: msgs::WorldEntityPosition::TYPE_ID,
            fields: vec![
                RawField::uint(0, 7),
                RawField::int(1, -3),
                RawField::uint(2, 64),
                RawField::uint(3, 9),
            ],
        };
        assert_eq!(
            parse_entity_position(&msg),
            Some((7, Vec3::new(-3.0, 64.0, 9.0)))
        );
    }

    #[test]
    fn movement_relayed_in_a_nested_sequence_reads() {
        // troved's relay form (crates/troved/src/protocol.rs, `relay_position` and
        // `relay_rotation`): the mover in field 0, the mover's own fields nested in field 1.
        let relayed = |type_id: u32, sent: RawMessage| {
            let message = RawMessage {
                type_id,
                fields: vec![RawField::uint(0, 77), RawField::nested(1, &sent.fields)],
            };
            RawMessage::parse(message.encode().expect("encodes")).expect("parses")
        };
        let pos = Vec3::new(3.5, 64.0, -1.25);
        let msg = relayed(msgs::WorldEntityPosition::TYPE_ID, position_update(77, pos));
        assert_eq!(parse_entity_position(&msg), Some((77, pos)));
        let rot = Vec3::new(0.0, 1.5, 0.0);
        for velocity in [None, Some(Vec3::new(4.0, 0.0, 0.0))] {
            let msg = relayed(
                msgs::WorldRotationUpdate::TYPE_ID,
                rotation_update(77, rot, velocity),
            );
            assert_eq!(parse_rotation(&msg), Some((77, rot, velocity)));
        }
        // A nested sequence without a vector is still no movement.
        let msg = relayed(
            msgs::WorldEntityPosition::TYPE_ID,
            RawMessage {
                type_id: 0,
                fields: vec![RawField::uint(0, 5)],
            },
        );
        assert_eq!(parse_entity_position(&msg), None);
        assert_eq!(parse_rotation(&msg), None);
    }

    #[test]
    fn spawn_and_net_event_read_leniently() {
        let msg = RawMessage {
            type_id: msgs::WorldSpawnEntity::TYPE_ID,
            fields: vec![
                RawField::uint(0, 99),
                RawField::text(2, "player"),
                RawField::bytes(3, 1.0f32.to_le_bytes().to_vec()),
                RawField::uint(4, 2),
                RawField::int(5, -3),
            ],
        };
        let spawn = parse_spawn(&msg);
        assert_eq!(spawn.entity_id, Some(99));
        assert_eq!(spawn.type_name.as_deref(), Some("player"));
        assert_eq!(spawn.position, Some(Vec3::new(1.0, 2.0, -3.0)));
        assert_eq!(parse_spawn(&RawMessage::empty(0)), SpawnInfo::default());

        let event = msgs::WorldNetEvent {
            entity_id: 5,
            params: trove_codec::Blob::new("NetEventParams", vec![0u8, 0x16, 2, 0]),
            event_name: "SetClass".to_owned(),
            event_constant: Some(10),
            unknown_fields: vec![],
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
    }

    #[test]
    fn set_class_is_p1s_event_and_reads_back() {
        let message = net_event(4242, &NetEvent::set_class(11));
        let typed = msgs::WorldNetEvent::from_raw(&message).expect("typed");
        assert_eq!(typed.entity_id, 4242);
        assert_eq!(typed.event_name, SET_CLASS);
        assert_eq!(typed.event_constant, Some(SET_CLASS_CONSTANT));
        // msg §1.11: SetClass with (int 11, uint 0) carries 00 16 02 00.
        assert_eq!(typed.params.bytes.as_ref(), [0x00, 0x16, 0x02, 0x00]);
        assert_eq!(class_change(&message), Some((4242, 11)));
        let parsed = RawMessage::parse(message.encode().expect("encodes")).expect("parses");
        assert_eq!(class_change(&parsed), Some((4242, 11)));
        // Other events, other first parameters, broken blobs: no class change.
        let other = NetEvent {
            name: "SetMode".to_owned(),
            params: vec![NetParam::Int(1)],
            constant: Some(47),
        };
        assert_eq!(class_change(&net_event(1, &other)), None);
        let text_first = NetEvent {
            params: vec![NetParam::Text("x".to_owned())],
            ..NetEvent::set_class(0)
        };
        assert_eq!(class_change(&net_event(1, &text_first)), None);
        let mut broken = net_event(1, &NetEvent::set_class(3));
        broken.fields[1] = RawField::bytes(1, vec![0x04, 0, 0]);
        assert_eq!(class_change(&broken), None);
    }

    #[test]
    fn net_event_params_round_trip_and_refuse_junk() {
        let params = vec![
            NetParam::Int(-5),
            NetParam::Uint(1 << 40),
            NetParam::Int64(i64::MIN),
            NetParam::Text("a name".to_owned()),
            NetParam::F32(1.5),
            NetParam::F64(-2.25),
            NetParam::Vec3f(Vec3::new(1.0, -2.0, 3.5)),
            NetParam::Vec3([-1, 0, i64::MAX]),
        ];
        let blob = net_event_params(&params);
        assert_eq!(parse_net_event_params(&blob), Some(params));
        assert_eq!(parse_net_event_params(&[]), Some(Vec::new()));
        for junk in [
            &[0x04u8, 0][..],
            &[0x01, 0],
            &[0x16, 1, 0, 0, 0],
            &[0x06, 1, 2],
        ] {
            assert_eq!(parse_net_event_params(junk), None, "{junk:?}");
        }
        let many = net_event_params(&vec![NetParam::Uint(0); MAX_NET_EVENT_PARAMS + 1]);
        assert_eq!(parse_net_event_params(&many), None);
        for a in 0..=255u8 {
            for b in [0u8, 0x7f, 0x80, 0xff] {
                let _ = parse_net_event_params(&[a, b, a, b, 0x80]);
            }
        }
    }

    #[test]
    fn world_messages_encode_like_the_schema_examples() {
        assert_eq!(
            channel_join(123).encode().expect("encodes"),
            hex("07 00 00 00 77 ae 99 0f 03 7b 0f")
        );
        assert_eq!(
            channel_join(0).encode().expect("encodes"),
            hex("06 00 00 00 77 ae 99 0f 00 0f")
        );
        assert_eq!(
            channel_join2().encode().expect("encodes"),
            hex("08 00 00 00 ac 02 7f 0e 03 d2 01 0f")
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
    fn logins_carry_the_minted_ticket() {
        let id = TestIdentity::new(12_345_678).expect("identity");
        let login = msgs::AuthLogin::from_raw(&auth_login(&id)).expect("typed");
        assert_eq!(login.account_id, 12_345_678);
        assert_eq!(login.ticket_xml.expose(), id.ticket().xml().expose());
        assert_eq!(
            auth_login(&id).field(2).map(|f| f.wire),
            Some(3),
            "tag 0x13"
        );
        let world = msgs::WorldLogin::from_raw(&world_login(&id, -4, 77)).expect("typed");
        assert_eq!(world.resp1_token, -4);
        assert_eq!(world.session_nonce, 77);
        assert_eq!(world.unknown_2, 1);
        assert_eq!(world.signature.expose(), id.ticket().signature().expose());
        let hs = msgs::WorldHandshake::from_raw(&world_handshake("V", &id)).expect("typed");
        assert_eq!(hs.email.expose(), id.email().expose());
        assert_eq!((hs.unknown_1.as_str(), hs.unknown_4), ("1", 1));
    }
}
