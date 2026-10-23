//! The world connection's login: the handshake, the pre-challenge and the login's answer or
//! refusal, and the ack-ack the map-data connection waits for.

use bytes::Bytes;
use trove_codec::generated::exe_103_457 as wire;
use trove_codec::{Message, RawMessage, ResultValue};

/// `WORLD_HANDSHAKE_ACK` accepting the world handshake: `{0: 1}`, OBSERVED byte for byte
/// (s2b-s7a section 5).
#[must_use]
pub fn world_handshake_accepted() -> RawMessage {
    wire::WorldHandshakeAck {
        accept_marker: Some(true),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// `WORLD_HANDSHAKE_ACK` without field 0, then troved closes: P1 aborts on it (section 3.2).
/// troved sends it for a version mismatch only; a login that cannot go ahead is refused at
/// `WORLD_LOGIN` ([`world_login_refused`]). PROVISIONAL, as for
/// [`auth_handshake_rejected`](super::auth_handshake_rejected).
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

/// The result code of a refused world login ([`world_login_refused`]): any code but 0 refuses
/// (FACT, below); 1 is also what P1's refusal `00 00` reads as.
pub const WORLD_LOGIN_REFUSED_CODE: i64 = 1;

/// `WORLD_LOGIN_FINISHED` for a refused world login: field 0 a result with code
/// [`WORLD_LOGIN_REFUSED_CODE`] and no text, and token 0; troved then closes the connection. Sent
/// when no login of the account waits for this world, the account differs from the handshake's,
/// or the token is wrong.
///
/// FACT (docs/refactor.md step 1.6): the 103-457 client's handler of this message, `FUN_14043b5d0`,
/// reads of field 0 only its code. Any code but 0 takes the handler's failure branch, which raises
/// the notice `$GSRejectedLogin`; code 0 goes on with field 1 as the map-data token, as a message
/// without field 0 does (OBSERVED: the official success form). The text is never read. P1's
/// refusal, the bytes `00 00` (section 3.2), reads as code 1, then a stray field 0 on wire 0, which
/// the field's reader refuses (it takes wire 6 only). That the real client shows the notice is
/// UNVERIFIED: S1 shows no refusal.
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
/// map-data connection before it joins the channel. OBSERVED (s2b-s7a section 5).
#[must_use]
pub fn post_login_ack_ack() -> RawMessage {
    wire::WorldPostLoginAckAck {
        unknown_0: true,
        unknown_fields: Vec::new(),
    }
    .to_raw()
}
