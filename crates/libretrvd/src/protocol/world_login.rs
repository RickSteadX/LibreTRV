//! The world connection's login: the handshake, the pre-challenge and the login's answer or
//! refusal, and the ack-ack the map-data connection waits for.

use bytes::Bytes;
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message, RawMessage, ResultValue};

/// `WORLD_HANDSHAKE_ACK` accepting the world handshake: `{0: 1}`, seen byte for byte.
#[must_use]
pub fn world_handshake_accepted() -> RawMessage {
    wire::WorldHandshakeAck {
        accept_marker: Some(true),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// `WORLD_HANDSHAKE_ACK` without field 0, then trvd closes: P1 aborts on it. trvd sends it
/// for a version mismatch only; a login that cannot go ahead is refused at `WORLD_LOGIN`
/// ([`world_login_refused`]).
#[must_use]
pub fn world_handshake_rejected() -> RawMessage {
    wire::WorldHandshakeAck::default().to_raw()
}

/// `WORLD_PRE_CHALLENGE` field 0: 20 bytes, identical in all three S1 world logins;
/// meaning unknown.
pub const PRE_CHALLENGE_FIELD_0: [u8; 20] = [
    0x3e, 0x50, 0x00, 0x04, 0x00, 0x14, 0x02, 0x24, 0x0a, 0x34, 0x12, 0x44, 0x14, 0x08, 0xbe, 0x01,
    0x00, 0x00, 0x08, 0x1e,
];

/// `WORLD_PRE_CHALLENGE {0: the 20 constant bytes}`, after which the client sends `WORLD_LOGIN`.
/// It is not `WORLD_XC_CHALLENGE`, which trvd never sends.
#[must_use]
pub fn world_pre_challenge() -> RawMessage {
    wire::WorldPreChallenge {
        unknown_0: Bytes::from_static(&PRE_CHALLENGE_FIELD_0),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// `WORLD_LOGIN_FINISHED {1: token}` for an accepted world login: no field 0, field 1 the token
/// the map-data connection echoes. Seen.
#[must_use]
pub fn world_login_finished(token: i64) -> RawMessage {
    wire::WorldLoginFinished {
        status: None,
        login_finished_token: token,
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// The result code of a refused world login ([`world_login_refused`]): any code but 0 refuses
/// (below); 1 is also what P1's refusal `00 00` reads as.
pub const WORLD_LOGIN_REFUSED_CODE: i64 = 1;

/// `WORLD_LOGIN_FINISHED` for a refused world login: field 0 a result with code
/// [`WORLD_LOGIN_REFUSED_CODE`] and no text, and token 0; trvd then closes the connection.
#[must_use]
pub fn world_login_refused() -> RawMessage {
    wire::WorldLoginFinished {
        status: Some(ResultValue {
            code: WORLD_LOGIN_REFUSED_CODE,
            text: Bytes::new(),
        }),
        login_finished_token: 0,
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// `WORLD_POST_LOGIN_ACK_ACK {0: 1}`, field 0 as wire 1: the answer the client waits for on the
/// map-data connection before it joins the channel. Seen.
#[must_use]
pub fn post_login_ack_ack() -> RawMessage {
    wire::WorldPostLoginAckAck {
        unknown_0: true,
        unknown_fields: Vec::new(),
    }
    .to_raw()
}
