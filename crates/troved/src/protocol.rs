//! Every wire choice troved makes that the research does not settle, in one place.
//!
//! The message set, type ids and field numbers come from the schema set `p1-103-453` (generated
//! types in `trove_codec::generated::p1_103_453`), which is prior art P1's client-side view
//! (docs/research/p1-message-layer.md). P1 only shows what a *client* sends and what it checks
//! in server messages, so most of what a server sends is chosen here. Each function says where
//! its form comes from:
//!
//! - **P1**: the form follows directly from what P1 checks (the cited section of
//!   p1-message-layer.md).
//! - **INFERRED**: chosen here to fit P1's checks where P1 says nothing more.
//! - **PROVISIONAL**: a placeholder until a capture shows the official form; the spike that
//!   settles it is named. Change these here, and only here, after S2b, S4 and S7a.
//!
//! `docs/flows.md` walks through the whole conversation with trove-client, both sides, and lists
//! what S2b and S4 must check.
//!
//! A few choices act on behaviour rather than on message content, so they live where they act.
//! They are listed here so that this module stays the one index of what a capture may change:
//!
//! | Choice | Where | Basis |
//! |---|---|---|
//! | Server messages go out one per frame, flag 0 | `net` (`Conn::send`) | PROVISIONAL: p1-frame-layer.md section 8; S2b item 9 counts messages per frame and their flags |
//! | A refused login is closed without a reply | `auth` | PROVISIONAL: the official refusal is unknown (S2b) |
//! | The world handshake answers the version only; whether a login waits for this account and world, and its token, are checked at `WORLD_LOGIN` and refused with [`world_login_refused`] | `world::game` | INFERRED: P1 treats a world ack without field 0 like the AS version refusal and `00 00` as the login failure (sections 3.2, 4.10); S7a item 4 |
//! | The AS connection owns a session until the world login; afterwards any open connection keeps it | `sessions` | INFERRED: P1 keeps the AS socket for the whole session (p1-message-layer.md section 4.1) |
//! | A world port tells game and map-data connections apart by the first message | `world` | INFERRED: p1-message-layer.md section 4.6 |
//! | `WORLD_DATA` goes out at the first channel join, or at `WORLD_READY` if no join came | `world::game` | INFERRED: P1's order (section 4.2), S7a item 7 |
//! | The map-data connection stays open until the world connection ends | [`MAP_DATA_LIFETIME`] | PROVISIONAL: S7a item 5 |
//! | Keepalive every `timeouts.keepalive` on every logged-in connection; no client-silence limit by default (`timeouts.idle` 0) | config | INFERRED: P1 never sends a keepalive and ignores the server's, yet stays connected to the official servers (section 4.9), so they evidently tolerate a silent client; S2b item 10 |
//! | Dead peers are found by the transport: troved's own keepalive writes, `TCP_USER_TIMEOUT` and `SO_KEEPALIVE` after `timeouts.dead_peer` | `net` (`tune_socket`) | INFERRED: what replaces the silence limit (docs/flows.md section 1, step 11) |
//! | A send the client takes no data of for `timeouts.idle` (60 s when off) closes the connection | `net` (`Conn::send`) | INFERRED: a client that stops reading is as lost as a silent one |
//! | Before login, a frame above `limits.max_login_frame` ([`DEFAULT_MAX_LOGIN_FRAME`]) closes the connection unparsed | `net` (`Conn::recv`) | INFERRED: what a login holds; S2b item 3 measures a real `AUTH_LOGIN` |
//! | Messages are parsed within [`PRE_AUTH_LIMITS`] until the connection's login, within [`IN_GAME_LIMITS`] after | `net` (`Conn::recv`), typed decoding in `auth` and `world` | INFERRED: trove-codec's preset and our own numbers; S2b item 3 and item 12 |
//! | What the server sends during a world entry | [`crate::WorldEntryContent`] | PROVISIONAL: S4 plugs in captured content |
//! | Players appear on the world's spawn block as trove-world gives it (hub: 0, 32, 0) | `world` | PROVISIONAL: trove-world's flat hub (its `provisional` module) |
//! | Entity ids come from one counter for the whole process, handed out at the world login | `server`, trove-world `PlayerSeed::entity` | INFERRED: unique across worlds, known to the entry content |
//! | Movement in our layout ([`movement_position`], [`movement_rotation`]) goes through trove-world, which applies its interest radius; any other layout goes to everyone in the world unread | `world::host` | INFERRED: trove-client's layout, S7b maps the real one |
//! | A movement message whose fields take more than [`MAX_RELAYED_MOVEMENT`] bytes is dropped and counted | `world::game` | INFERRED: real ticks are tens of bytes |
//! | A player's outbox holds 512 messages and 64 KiB; full, it drops movement, and on a message the client must not miss the client's world connection closes | `world::host` | ours |
//! | `WORLD_NET_EVENT` `SetClass` switches the class; any other event, or one not in P1's form, is logged by name and ignored, the connection kept | `world::game` | P1 for `SetClass` (section 3.2); keeping the connection is ours |
//! | The client's class number names a class through one table, [`crate::world::classes::ClassNumbering`]; a number outside it is refused | `world::classes` | INFERRED until S7c |
//! | A class change, and the class of every player spawned for another, reach the others as [`set_class_event`] | `world::host` | INFERRED: no source shows how the official server tells other clients |
//!
//! What this server never does: send `WORLD_XC_CHALLENGE` (docs/03 §2.5), invent a type id the
//! schema does not have. Known gaps, documented instead of filled:
//!
//! - **No despawn.** The schema has no message that removes an entity, so a player who leaves
//!   stays visible to the others until they reconnect. trove-world will need the real message
//!   (S7a item 9 lists every id seen on the wire).
//! - **Movement layouts are unknown.** `WORLD_POSITION_UPDATE` and `WORLD_ROTATION_UPDATE` have
//!   no known fields (P1 names them only), so troved relays the client's fields as they came; see
//!   [`relay_position`]. Only trove-client's own layout is read ([`movement_position`]).
//! - **Block edits, cornerstones and world changes have no messages.** trove-world handles them,
//!   reachable through [`crate::world::ops::WorldOps`]; S7b and S7c find the messages
//!   (docs/flows.md section 7).

use bytes::Bytes;
use trove_codec::generated::p1_103_453 as wire;
use trove_codec::{Blob, Message, ParseLimits, RawField, RawMessage, RawValue, encode_fields};
use trove_world::{Position, Rotation};

use crate::world::net_event;

/// Default `limits.max_login_frame`: the largest frame troved reads before a connection has
/// logged in, 256 KiB.
///
/// INFERRED (S2b item 3 measures a real `AUTH_LOGIN`). The login phase carries the handshake,
/// then `AUTH_LOGIN` or `WORLD_LOGIN`: the Glyph ticket XML plus a few fields. The ticket of
/// docs/research/glyph-ticket-and-handoff.md section 2.5 is under 1 KiB, and each
/// `accountEntitlement` element adds about 330 bytes, so this fits some 750 entitlements. It
/// bounds what an unauthenticated client can make troved parse: parsing a payload of one-byte
/// fields costs about 50 times its size (measured: a 1 MiB frame, a few KiB on the wire when
/// deflated, took 47 MiB).
pub const DEFAULT_MAX_LOGIN_FRAME: u32 = 256 * 1024;

/// How messages are parsed before a connection has logged in (the AS handshake and login, the
/// world handshake and login, the map-data connection's first message): trove-codec's strict
/// preset, 64 fields per message counting nested ones, 4 levels of nesting and 16 messages per
/// frame, so one frame costs at most 48 KiB of field slots whatever its size.
///
/// INFERRED (trove-codec derives it from the schema's login messages, prior art P1). A real login
/// that needs more is refused as a malformed message; S2b item 3 reads the real ones.
pub const PRE_AUTH_LIMITS: ParseLimits = ParseLimits::PRE_AUTH;

/// How messages are parsed once a connection has logged in: 1024 fields per message counting
/// nested ones, 8 levels of nesting and 64 messages per frame. troved queues every message of a
/// frame, so one frame costs at most 64 × 1024 field slots (3 MiB), against about 48 MiB for a
/// 1 MiB frame without limits.
///
/// INFERRED: what clients send in game is small (movement, net events, keepalives; msg §3.2);
/// S2b item 12 measures the real traffic. A message over the limit counts as an anomaly.
pub const IN_GAME_LIMITS: ParseLimits = ParseLimits {
    max_fields: 1024,
    max_depth: 8,
    max_messages: 64,
};

/// Whether a handshake's version string is the profile's version-check string.
///
/// P1 sends the literal `STABLE-103-453`; the 103-455 exe builds `STABLE-103-455` (H11,
/// docs/research/s2-static-exe-check.md section 3.4). The message doc (section 4.8) says to
/// compare without case until S2b reads the real value, so surrounding whitespace and case are
/// ignored. INFERRED: a mismatch is refused (see [`auth_handshake_rejected`]).
#[must_use]
pub fn version_matches(received: &str, expected: &str) -> bool {
    received.trim().eq_ignore_ascii_case(expected.trim())
}

/// `AUTH_HANDSHAKE_ACK` accepting the client's version: field 0 present, as wire 1 (value 1).
///
/// P1 accepts the version when any field 0 is present, whatever its wire or value (section 3.1).
/// The value is PROVISIONAL: S2b item 2 records the official field list.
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
/// P1 reads a missing field 0 as `VersionRejected` (section 3.1). PROVISIONAL: whether the
/// official server answers this way or with `AUTH_VERSION_ERROR` is S2b item 2.
#[must_use]
pub fn auth_handshake_rejected() -> RawMessage {
    wire::AuthHandshakeAck::default().to_raw()
}

/// `AUTH_RESP1` carrying the token the client echoes as `WORLD_LOGIN` field 1.
///
/// P1 keeps field 0 as an i64 (section 3.1), so troved issues tokens in `1..2^63` (INFERRED,
/// the message doc's own advice).
#[must_use]
pub fn auth_resp1(token: i64) -> RawMessage {
    wire::AuthResp1 {
        resp1_token: token,
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// Smallest value whose varint encoding takes 9 bytes; [`auth_resp2`] tokens are drawn from
/// `RESP2_TOKEN_MIN..2^63`.
pub const RESP2_TOKEN_MIN: u64 = 1 << 56;

/// `AUTH_RESP2`: field 1 holding a varint of exactly 9 bytes, so that the field (tag `0b` plus
/// the varint) is exactly 10 bytes.
///
/// P1 copies the 10 bytes after RESP2's header as "token2" and echoes them inside
/// `SD_LOGIN_FOLLOWUP` (section 3.1); it needs the segment's plaintext to be at least 18 bytes.
/// With this shape the echo is one whole field, so the follow-up still parses as a field
/// sequence. INFERRED (RESP2's layout is unknown, S2b item 4); the value is a random session
/// secret troved does not check, since the follow-up carries nothing troved needs.
#[must_use]
pub fn auth_resp2(token2: u64) -> RawMessage {
    RawMessage {
        type_id: wire::AuthResp2::TYPE_ID,
        fields: vec![RawField::new(1, RawValue::Varint(token2))],
    }
}

/// Inner type of the world-assignment `NET_NM`: `NM_RECV_LOGIN` (0x005BE008).
///
/// PROVISIONAL (S2b item 7). P1 finds the world address and channel by scanning the whole AS
/// segment, not by inner type (section 4.5), and its disabled code reads a non-empty
/// `NM_RECV_LOGIN` as "the world server is logged in"; the login answer is where an assignment
/// most plausibly travels.
pub const WORLD_ASSIGNMENT_INNER_TYPE: u32 = wire::NmRecvLogin::TYPE_ID;

/// Prefix of the channel string in the world assignment; P1 reads the decimal digits after it
/// and sends them back in `WORLD_CHANNEL_JOIN` (section 4.5).
pub const CHANNEL_PREFIX: &str = "$Channel_World#";

/// The world assignment ("NM") sent on the AS connection after a successful login.
///
/// PROVISIONAL until S2b shows the official form (p1-message-layer.md section 4.5 and section 6
/// item 7). troved sends:
///
/// ```text
/// NET_NM {
///   1: inner field sequence {
///        0: "<address>:<port>"           string; address as configured (IP literal or name),
///                                        an IPv6 literal in brackets: "[fd00::5]:37001"
///        1: "$Channel_World#<channel>"   string; channel = the world's local id
///      }
///   2: 0x005BE008                        inner type NM_RECV_LOGIN, as a wire-3 varint
/// }
/// ```
///
/// What is from P1: the client expects `<host>:<port>` as one ASCII string and the literal
/// `$Channel_World#` followed by decimal digits somewhere in the AS segment's plaintext, and it
/// sends the channel number back in `WORLD_CHANNEL_JOIN`. What is not known: the message and
/// field that carry them, whether a literal IP is accepted (P1 itself only matches
/// `.triongames.com` and `.trovegame.com` names), and whether a token travels along. The field
/// numbers above are INFERRED, and so are the brackets around an IPv6 literal (the usual
/// `host:port` notation; P1 resolves IPv4 names only, section 4.5, so nothing settles IPv6).
/// Test clients parse it with [`parse_world_assignment`].
#[must_use]
pub fn world_assignment(address: &str, port: u16, channel: u64) -> RawMessage {
    let target = match address.parse::<std::net::Ipv6Addr>() {
        Ok(v6) => format!("[{v6}]:{port}"),
        Err(_) => format!("{address}:{port}"),
    };
    let inner = wire::NmRecvLogin {
        unknown_fields: vec![
            RawField::text(0, &target),
            RawField::text(1, &format!("{CHANNEL_PREFIX}{channel}")),
        ],
    };
    let envelope = wire::NetNm::wrap(inner);
    envelope.to_raw()
}

/// A world assignment as [`world_assignment`] writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldAssignment {
    /// The address part of `<address>:<port>`, an IPv6 literal without its brackets.
    pub address: String,
    /// The world port.
    pub port: u16,
    /// The channel number after [`CHANNEL_PREFIX`].
    pub channel: u64,
}

/// Reads a world assignment written by [`world_assignment`]; `None` for any other message.
#[must_use]
pub fn parse_world_assignment(message: &RawMessage) -> Option<WorldAssignment> {
    let nm = wire::NetNm::from_raw(message).ok()?;
    if nm.inner_type != WORLD_ASSIGNMENT_INNER_TYPE {
        return None;
    }
    let fields = nm.body.parse().ok()?;
    let text = |num: u32| {
        fields
            .iter()
            .find(|field| field.num == num)
            .and_then(|field| field.value.as_bytes())
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .map(str::to_owned)
    };
    let target = text(0)?;
    let (address, port) = target.rsplit_once(':')?;
    let address = match address.strip_prefix('[') {
        Some(bracketed) => bracketed.strip_suffix(']')?,
        None => address,
    };
    let channel = text(1)?;
    Some(WorldAssignment {
        address: address.to_owned(),
        port: port.parse().ok()?,
        channel: channel.strip_prefix(CHANNEL_PREFIX)?.parse().ok()?,
    })
}

/// `NET_KEEPALIVE`, empty. P1 ignores it on every connection and treats 60 s without data as a
/// lost connection (section 4.9), so troved sends one at the configured interval. PROVISIONAL:
/// the official cadence and any fields are S2b item 10.
#[must_use]
pub fn keepalive() -> RawMessage {
    wire::NetKeepalive::default().to_raw()
}

/// `WORLD_HANDSHAKE_ACK` accepting the world handshake: field 0 present (P1 checks presence
/// only, section 3.2). The value is PROVISIONAL, as for [`auth_handshake_accepted`].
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

/// `WORLD_PRE_CHALLENGE`, empty: P1 sends `WORLD_LOGIN` only after it (section 3.2). Its fields
/// are S7a item 2. This is not an anti-cheat challenge; troved never sends
/// `WORLD_XC_CHALLENGE`.
#[must_use]
pub fn world_pre_challenge() -> RawMessage {
    wire::WorldPreChallenge::default().to_raw()
}

/// `WORLD_LOGIN_FINISHED` for an accepted world login: no field 0 (P1 treats a missing status
/// as success) and field 1 holding the token the map-data connection echoes (section 3.2).
/// PROVISIONAL: the official success status is S7a item 4.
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
/// wrong or used. PROVISIONAL (S7a item 4).
#[must_use]
pub fn world_login_refused() -> RawMessage {
    wire::WorldLoginFinished {
        status: Some(Bytes::from_static(&[0, 0])),
        login_finished_token: 0,
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// `WORLD_POST_LOGIN_ACK_ACK`, empty: the answer P1 waits for on the map-data connection before
/// it joins the channel (section 3.3). Its content is S7a item 5.
#[must_use]
pub fn post_login_ack_ack() -> RawMessage {
    wire::WorldPostLoginAckAck::default().to_raw()
}

/// What troved does with the map-data connection once the map data went out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapDataLifetime {
    /// Close it right after the map data (the message doc's INFERRED reading of P1's
    /// "short-lived").
    CloseAfterMapData,
    /// Keep it open, with keepalives and without an idle limit (P1 sends nothing on it), until
    /// the player's world connection ends.
    FollowWorldConnection,
}

/// PROVISIONAL (S7a item 5, "who closes the socket when"): troved keeps the map-data connection
/// open, since closing a socket the client still expects is the riskier mistake.
pub const MAP_DATA_LIFETIME: MapDataLifetime = MapDataLifetime::FollowWorldConnection;

/// The `WORLD_SPAWN_ENTITY` type name for players. INFERRED: P1 only says field 2 is "type
/// name"; the value is S7a item 7.
pub const PLAYER_ENTITY_TYPE: &str = "Player";

/// `WORLD_SPAWN_ENTITY` announcing a player to the others in the instance:
///
/// ```text
/// { 0: entity id (varint), 2: "Player", 3: x, 4: y, 5: z }   coordinates as int fields
/// ```
///
/// Fields 2 to 5 follow P1's comment (`field[2]=type name, field[3..5]=x/y/z`, section 3.2);
/// writing the coordinates as integers by the value rule is INFERRED. Field 0 for the entity id
/// is INFERRED from the messages whose entity-id field P1 does know (`WORLD_LOCAL_PLAYER_LOADED`,
/// `WORLD_NET_EVENT` and `WORLD_ENTITY_UPDATE` all use field 0).
#[must_use]
pub fn spawn_player(entity_id: u64, position: [i32; 3]) -> RawMessage {
    let [x, y, z] = position;
    RawMessage {
        type_id: wire::WorldSpawnEntity::TYPE_ID,
        fields: vec![
            RawField::uint(0, entity_id),
            RawField::text(2, PLAYER_ENTITY_TYPE),
            RawField::int(3, i64::from(x)),
            RawField::int(4, i64::from(y)),
            RawField::int(5, i64::from(z)),
        ],
    }
}

/// Reads the entity id and type name of a [`spawn_player`] message (for test clients).
#[must_use]
pub fn parse_spawn(message: &RawMessage) -> Option<(u64, String)> {
    let spawn = wire::WorldSpawnEntity::from_raw(message).ok()?;
    let entity = spawn
        .unknown_fields
        .iter()
        .find(|field| field.num == 0)
        .and_then(|field| field.value.as_int())
        .and_then(|value| u64::try_from(value).ok())?;
    Some((entity, spawn.type_name))
}

/// What another player receives when a player sends `WORLD_POSITION_UPDATE`:
///
/// ```text
/// WORLD_ENTITY_POSITION { 0: mover's entity id (varint), 1: the client's fields as a nested sequence }
/// ```
///
/// PROVISIONAL (S7a). P1 knows `WORLD_POSITION_UPDATE` only as a "high-frequency position tick
/// (SEND+RECV)" and `WORLD_ENTITY_POSITION` as "entity id + x/y/z", both without field numbers
/// (section 5). Since the client's layout is unknown, its fields are relayed whole, nested the
/// way envelopes nest payloads (`NET_NM`, `AUTH_SESSION_DATA`), and the mover is named by field
/// 0 as in [`spawn_player`]. This is enough for two of our own clients to see each other move;
/// the official form replaces it once a capture shows it.
#[must_use]
pub fn relay_position(entity_id: u64, client_fields: &[RawField]) -> RawMessage {
    RawMessage {
        type_id: wire::WorldEntityPosition::TYPE_ID,
        fields: vec![
            RawField::uint(0, entity_id),
            RawField::bytes(1, encode_fields(client_fields)),
        ],
    }
}

/// What another player receives when a player sends `WORLD_ROTATION_UPDATE`: the same type
/// (P1: "SEND+RECV"), shaped like [`relay_position`]: `{ 0: mover's entity id, 1: the client's
/// fields nested }`. PROVISIONAL (S7a).
#[must_use]
pub fn relay_rotation(entity_id: u64, client_fields: &[RawField]) -> RawMessage {
    RawMessage {
        type_id: wire::WorldRotationUpdate::TYPE_ID,
        fields: vec![
            RawField::uint(0, entity_id),
            RawField::bytes(1, encode_fields(client_fields)),
        ],
    }
}

/// Most bytes the fields of one relayed movement message may take, encoded (the message minus
/// its 8-byte header). A larger `WORLD_POSITION_UPDATE` or `WORLD_ROTATION_UPDATE` is dropped and
/// counted, never relayed.
///
/// INFERRED: real movement needs tens of bytes. trove-client's position tick takes 25 bytes
/// (entity id, 12-byte vector) and its rotation tick 39 (two vectors); P1 describes the related
/// `WORLD_ENTITY_POSITION` as "entity id + x/y/z" (msg §5). S7b measures the real ticks; if they
/// are larger, the log says how many were dropped and this is the number to change.
pub const MAX_RELAYED_MOVEMENT: usize = 64;

/// The bytes a movement message's fields take nested in a relay (their encoding and the end
/// marker), the size [`MAX_RELAYED_MOVEMENT`] bounds.
#[must_use]
pub fn movement_fields_len(fields: &[RawField]) -> usize {
    fields.iter().map(RawField::encoded_len).sum::<usize>() + 1
}

/// A 12-byte `vec3f` field (three little-endian `f32`, NetEventParams kind 7, msg §1.11).
fn vec3f_field(fields: &[RawField], num: u32) -> Option<[f32; 3]> {
    let field = fields.iter().find(|field| field.num == num)?;
    let RawValue::Bytes(bytes) = &field.value else {
        return None;
    };
    let bytes: &[u8; 12] = bytes.as_ref().try_into().ok()?;
    let at = |i: usize| f32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
    Some([at(0), at(4), at(8)])
}

/// The position a `WORLD_POSITION_UPDATE` names, when it uses trove-client's layout: field 1 a
/// 12-byte `vec3f` (x, y, z in blocks, y up). `None` for any other layout, which troved then
/// relays without reading.
///
/// INFERRED: trove-client's choice (its `choices::position_update`), matching P1's "entity id +
/// x/y/z" for `WORLD_ENTITY_POSITION`; S7b maps the real tick. Field 0, the client's entity id,
/// is not trusted: the connection knows its player.
#[must_use]
pub fn movement_position(fields: &[RawField]) -> Option<Position> {
    let [x, y, z] = vec3f_field(fields, 1)?;
    Some(Position::new(x, y, z))
}

/// The facing a `WORLD_ROTATION_UPDATE` names, when it uses trove-client's layout: field 1 a
/// 12-byte `vec3f` of Euler angles in radians (x pitch, y yaw, z roll), field 2 an optional
/// velocity. trove-world keeps yaw and pitch. `None` for any other layout.
///
/// INFERRED, as [`movement_position`]: trove-client's `choices::rotation_update`.
#[must_use]
pub fn movement_rotation(fields: &[RawField]) -> Option<Rotation> {
    let [pitch, yaw, _roll] = vec3f_field(fields, 1)?;
    Some(Rotation::new(yaw, pitch))
}

/// `WORLD_NET_EVENT` telling the players of an instance that `actor` now has class `class` (its
/// wire number, [`crate::world::classes::ClassNumbering`]):
///
/// ```text
/// WORLD_NET_EVENT { 0: actor entity id (wire-3 varint), 1: params (int class, uint 0),
///                   2: "SetClass", 4: 10 }
/// ```
///
/// INFERRED: no source shows how the official server tells other clients about a class change.
/// This is the event a client sends to switch (P1's hotkeys, msg §3.2: params `int class, uint
/// 0`, field 4 = 10), with the switching player as the actor; `WORLD_NET_EVENT` travels both ways
/// and P1 reads the actor and the name of the ones it receives. The actor is written as a wire-3
/// varint whatever its value, the only form P1 reads there. troved sends it to the others when a
/// player switches, and right after a player's spawn so that a newcomer learns the classes of
/// those present (and they the newcomer's). S7a and S7c show the real form.
#[must_use]
pub fn set_class_event(actor: u64, class: i64) -> RawMessage {
    let event = wire::WorldNetEvent {
        entity_id: actor,
        params: Blob::new("NetEventParams", net_event::set_class_params(class)),
        event_name: net_event::SET_CLASS.to_owned(),
        event_constant: Some(net_event::SET_CLASS_CONSTANT),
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

/// Reads a [`relay_position`] or [`relay_rotation`] message: the mover's entity id and the
/// relayed client fields (for test clients).
#[must_use]
pub fn parse_relayed_movement(message: &RawMessage) -> Option<(u64, Vec<RawField>)> {
    let entity = message
        .field(0)
        .and_then(|field| field.value.as_int())
        .and_then(|value| u64::try_from(value).ok())?;
    let nested = message.field(1)?.value.as_bytes()?;
    let fields = trove_codec::parse_fields(nested).ok()?;
    Some((entity, fields))
}

/// `WORLD_LOCAL_PLAYER_LOADED` naming the player's own entity: field 0 as a non-zero wire-3
/// varint, the only form P1 accepts (section 3.2).
#[must_use]
pub fn local_player_loaded(entity_id: u64) -> RawMessage {
    wire::WorldLocalPlayerLoaded {
        entity_id,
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

/// Encodes a field list the way [`relay_position`] nests it, for callers that build test
/// traffic.
#[must_use]
pub fn nested(fields: &[RawField]) -> Bytes {
    Bytes::from(encode_fields(fields))
}

/// Re-exported generated types of the schema set this build implements, so tests and tools use
/// the same ids as troved.
pub use trove_codec::generated::p1_103_453 as messages;

/// The schema set whose generated types troved is written against. A profile naming another
/// set is refused at startup: supporting it needs new generated types and a review of this
/// module.
pub const SCHEMA_SET: &str = "p1-103-453";

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(message: &RawMessage) -> RawMessage {
        RawMessage::parse(message.encode().unwrap()).unwrap()
    }

    #[test]
    fn version_check_ignores_case_and_whitespace() {
        assert!(version_matches("STABLE-103-455", "STABLE-103-455"));
        assert!(version_matches(" stable-103-455\n", "STABLE-103-455"));
        assert!(!version_matches("STABLE-103-453", "STABLE-103-455"));
        assert!(!version_matches("", "STABLE-103-455"));
    }

    #[test]
    fn handshake_acks_differ_only_in_field_0() {
        let accepted = round_trip(&auth_handshake_accepted());
        assert!(accepted.field(0).is_some());
        assert!(round_trip(&auth_handshake_rejected()).field(0).is_none());
        assert!(round_trip(&world_handshake_accepted()).field(0).is_some());
        assert!(round_trip(&world_handshake_rejected()).field(0).is_none());
    }

    #[test]
    fn resp2_leads_with_a_ten_byte_field() {
        let token = RESP2_TOKEN_MIN + 12_345;
        let bytes = auth_resp2(token).encode().unwrap();
        // header (8) + tag (1) + 9-byte varint + end marker
        assert_eq!(bytes.len(), 8 + 10 + 1);
        assert_eq!(bytes[8], 0x0b, "field 1, wire 3");
        let echoed = &bytes[8..18];
        let fields = trove_codec::parse_fields(&Bytes::from([echoed, &[0x0f]].concat())).unwrap();
        assert_eq!(fields, vec![RawField::new(1, RawValue::Varint(token))]);
        let top = (1u64 << 63) - 1;
        assert_eq!(auth_resp2(top).encode().unwrap().len(), 19);
    }

    #[test]
    fn world_assignment_round_trips() {
        let message = round_trip(&world_assignment("10.0.1.12", 37001, 7));
        assert_eq!(message.type_id, 0x0ADD_4D4E);
        let parsed = parse_world_assignment(&message).unwrap();
        assert_eq!(
            parsed,
            WorldAssignment {
                address: "10.0.1.12".to_owned(),
                port: 37001,
                channel: 7,
            }
        );
        let encoded = message.encode().unwrap();
        let text = String::from_utf8_lossy(&encoded);
        assert!(text.contains("10.0.1.12:37001"));
        assert!(text.contains("$Channel_World#7"));
        assert!(parse_world_assignment(&keepalive()).is_none());
        let named = round_trip(&world_assignment("troveps.example.invalid", 1, 2));
        assert_eq!(
            parse_world_assignment(&named).unwrap().address,
            "troveps.example.invalid"
        );
        // An IPv6 literal goes in brackets, so the port cannot be read as part of it.
        let v6 = round_trip(&world_assignment("fd00::5", 37001, 3));
        let encoded = v6.encode().unwrap();
        assert!(String::from_utf8_lossy(&encoded).contains("[fd00::5]:37001"));
        let parsed = parse_world_assignment(&v6).unwrap();
        assert_eq!((parsed.address.as_str(), parsed.port), ("fd00::5", 37001));
    }

    #[test]
    fn login_finished_status() {
        let ok =
            wire::WorldLoginFinished::from_raw(&round_trip(&world_login_finished(77))).unwrap();
        assert_eq!(ok.status, None);
        assert_eq!(ok.login_finished_token, 77);
        let refused =
            wire::WorldLoginFinished::from_raw(&round_trip(&world_login_refused())).unwrap();
        assert_eq!(refused.status.as_deref(), Some(&[0u8, 0][..]));
    }

    #[test]
    fn spawn_and_movement_round_trip() {
        let spawn = round_trip(&spawn_player(42, [-3, 64, 9]));
        assert_eq!(
            parse_spawn(&spawn),
            Some((42, PLAYER_ENTITY_TYPE.to_owned()))
        );
        let typed = wire::WorldSpawnEntity::from_raw(&spawn).unwrap();
        assert_eq!(typed.x, RawValue::Zigzag(-3));
        assert_eq!(typed.y, RawValue::Varint(64));

        let client = vec![RawField::uint(0, 5), RawField::text(3, "tick")];
        for message in [relay_position(9, &client), relay_rotation(9, &client)] {
            let message = round_trip(&message);
            assert_eq!(parse_relayed_movement(&message), Some((9, client.clone())));
        }
        assert_eq!(
            relay_position(1, &[]).type_id,
            wire::WorldEntityPosition::TYPE_ID
        );
        assert_eq!(
            relay_rotation(1, &[]).type_id,
            wire::WorldRotationUpdate::TYPE_ID
        );
    }

    #[test]
    fn local_player_loaded_is_a_wire_3_varint() {
        let message = round_trip(&local_player_loaded(1));
        assert_eq!(message.fields[0].wire, 3, "P1 only accepts wire 3");
        assert_eq!(parse_local_player_loaded(&message), Some(1));
    }

    fn vec3(values: [f32; 3]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect()
    }

    #[test]
    fn movement_in_trove_clients_layout_reads_and_anything_else_does_not() {
        let position = [
            RawField::uint(0, 7),
            RawField::bytes(1, vec3([1.5, 32.0, -4.0])),
        ];
        assert_eq!(
            movement_position(&position),
            Some(Position::new(1.5, 32.0, -4.0))
        );
        let rotation = [
            RawField::uint(0, 7),
            RawField::bytes(1, vec3([0.25, 1.5, 0.0])),
            RawField::bytes(2, vec3([4.0, 0.0, 0.0])),
        ];
        assert_eq!(movement_rotation(&rotation), Some(Rotation::new(1.5, 0.25)));
        for other in [
            vec![
                RawField::int(0, -12),
                RawField::int(1, 70),
                RawField::int(2, 33),
            ],
            vec![RawField::bytes(1, vec![0; 11])],
            vec![RawField::bytes(1, vec![0; 13])],
            vec![],
        ] {
            assert_eq!(movement_position(&other), None, "{other:?}");
            assert_eq!(movement_rotation(&other), None, "{other:?}");
        }
        // Both of trove-client's ticks fit the relay limit with room to spare.
        for fields in [&position[..], &rotation[..]] {
            assert_eq!(movement_fields_len(fields), encode_fields(fields).len());
            assert!(movement_fields_len(fields) <= MAX_RELAYED_MOVEMENT);
        }
    }

    #[test]
    fn set_class_is_p1s_event_with_the_actor_as_a_wire_3_varint() {
        for actor in [1u64, 2, 1 << 40] {
            let message = round_trip(&set_class_event(actor, 11));
            assert_eq!(message.type_id, wire::WorldNetEvent::TYPE_ID);
            assert_eq!(message.field(0).unwrap().wire, 3, "actor {actor}");
            let event = wire::WorldNetEvent::from_raw(&message).unwrap();
            assert_eq!(event.entity_id, actor);
            assert_eq!(event.event_name, "SetClass");
            assert_eq!(event.event_constant, Some(10));
            // msg §1.11: SetClass with (int 11, uint 0) carries 00 16 02 00.
            assert_eq!(event.params.bytes.as_ref(), [0x00, 0x16, 0x02, 0x00]);
        }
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
            session_nonce: -5,
            signature: ticket.signature().clone(),
            ticket_xml: ticket.xml().clone(),
            unknown_fields: Vec::new(),
        }
        .to_raw();
        assert!(wire::WorldLogin::from_raw_with(&login, pre).is_ok());
    }
}
