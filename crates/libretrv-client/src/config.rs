//! Settings of a session: identity, version string, timeouts, limits and policies.
//!
//! Nothing here can widen the destination guard: the guard has no setting at all.

use std::time::Duration;

use libretrv_codec::ParseLimits;

use crate::choices::{KeepalivePolicy, MAX_FIELDS_PER_MESSAGE, MAX_NESTING_DEPTH, READY_DELAY};
use crate::error::ClientError;
use crate::identity::TestIdentity;

/// Longest version-check string accepted (P1's is 14 bytes).
pub const MAX_VERSION_LEN: usize = 64;

/// Timeouts on every wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeouts {
    /// Resolving a host name, and each TCP connect attempt.
    pub connect: Duration,
    /// How long one login stage may wait for the server.
    pub stage: Duration,
    /// Writing queued frames to a connection.
    pub send: Duration,
    /// Shutting the connections down in [`crate::Session::close`].
    pub close: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(5),
            stage: Duration::from_secs(15),
            send: Duration::from_secs(10),
            close: Duration::from_secs(2),
        }
    }
}

impl Timeouts {
    /// The same timeout for every wait (handy in tests).
    #[must_use]
    pub fn uniform(timeout: Duration) -> Self {
        Self {
            connect: timeout,
            stage: timeout,
            send: timeout,
            close: timeout,
        }
    }
}

/// Bounds that keep a hostile or broken server from making the client use unbounded memory or
/// time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Largest frame body accepted (clamped to `16..=`[`libretrv_frame::MAX_BODY_LEN`], P1's 16 MiB
    /// cap; frame §1).
    pub max_body_len: u32,
    /// Most bytes one compressed frame may inflate to, and one player's entity in
    /// `WORLD_PLAYER_FULL_DATA` ([`crate::choices::player_position`]).
    pub max_inflated_len: usize,
    /// Most messages one frame may carry.
    pub max_messages_per_frame: usize,
    /// Most fields one server message may hold, its nested sequences included; parsing counts
    /// before it allocates. A message whose body alone is over the limit costs no memory and ends
    /// the session with [`ClientError::Limit`]; a nested sequence that does not fit is left
    /// unparsed (see [`MAX_FIELDS_PER_MESSAGE`]). Default [`MAX_FIELDS_PER_MESSAGE`] (INFERRED, see
    /// there).
    pub max_fields_per_message: usize,
    /// Most levels of nested field sequences read below a server message's body. Default
    /// [`MAX_NESTING_DEPTH`].
    pub max_nesting_depth: usize,
    /// Most messages accepted before the client is in game.
    pub max_login_messages: u64,
    /// Message records kept per stage of the trace; the rest are counted in `omitted`.
    pub max_records_per_stage: usize,
    /// Events held for the caller; past this, events are dropped and counted.
    pub max_queued_events: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_body_len: libretrv_frame::MAX_BODY_LEN,
            max_inflated_len: 32 * 1024 * 1024,
            max_messages_per_frame: 4096,
            max_fields_per_message: MAX_FIELDS_PER_MESSAGE,
            max_nesting_depth: MAX_NESTING_DEPTH,
            max_login_messages: 100_000,
            max_records_per_stage: 512,
            max_queued_events: 4096,
        }
    }
}

impl Limits {
    /// The parse limits of server messages: [`Limits::max_fields_per_message`],
    /// [`Limits::max_nesting_depth`] and [`Limits::max_messages_per_frame`] as libretrv-codec's
    /// [`ParseLimits`].
    #[must_use]
    pub fn parse_limits(&self) -> ParseLimits {
        ParseLimits {
            max_fields: self.max_fields_per_message,
            max_depth: self.max_nesting_depth,
            max_messages: self.max_messages_per_frame,
        }
    }
}

/// Everything a session needs besides the framing keys and the AS address.
#[derive(Debug, Clone)]
pub struct ClientConfig {
    /// The test account.
    pub identity: TestIdentity,
    /// The version-check string sent in both handshakes: the profile's `version_check.value`
    /// (`protocol/profiles/<BUILD>.yaml`).
    pub version: String,
    pub timeouts: Timeouts,
    pub limits: Limits,
    /// How to answer the server's liveness messages: the AS keepalives and the map-data pings.
    pub keepalive: KeepalivePolicy,
    /// Delay between the first `WORLD_DATA` and `WORLD_READY` when no `WORLD_MAP_DATA` comes
    /// sooner (P1: 1.5 s).
    pub ready_delay: Duration,
    /// The server's key exchange key, as the real client's `[KeyExchange] PublicKeyFile`: every
    /// connection starts with the exchange ([`KeyExchange`]); none by default.
    pub key_exchange: Option<KeyExchange>,
    /// The names typed at the server's name prompt (`NM_REQUEST_NAME {}`), in order, the next one
    /// after each refusal; none by default, and a prompt then ends the login.
    pub names: Vec<String>,
}

/// The public key of trvd's key exchange (`auth.key_exchange`, the launch kit's `server.pem`):
/// each connection seals a fresh AES key and IV to it with PKCS#1 v1.5, sends them as
/// `KEY_EXCHANGE_DATA` under the static key, re-keys both directions and waits for the server's
/// `KEY_EXCHANGE` (FACT, the real client's `FUN_1404e41a0` and `FUN_1404e4b50`).
#[derive(Clone)]
pub struct KeyExchange(pub(crate) rsa::PublicKey);

impl KeyExchange {
    /// The key of a SubjectPublicKeyInfo PEM (`-----BEGIN PUBLIC KEY-----`).
    ///
    /// # Errors
    ///
    /// [`ClientError::Config`] when `pem` is not an RSA public key.
    pub fn from_pem(pem: &str) -> Result<Self, ClientError> {
        use rsa::pkcs8::DecodePublicKey;
        rsa::PublicKey::from_public_key_pem(pem)
            .map(Self)
            .map_err(|_| ClientError::Config("the key exchange key is not an RSA public key PEM"))
    }
}

impl std::fmt::Debug for KeyExchange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("KeyExchange(<public key>)")
    }
}

impl ClientConfig {
    /// Default timeouts, limits and policies for `identity` and the version string.
    pub fn new(identity: TestIdentity, version: impl Into<String>) -> Self {
        Self {
            identity,
            version: version.into(),
            timeouts: Timeouts::default(),
            limits: Limits::default(),
            keepalive: KeepalivePolicy::default(),
            ready_delay: READY_DELAY,
            key_exchange: None,
            names: Vec::new(),
        }
    }

    /// Checks the settings.
    ///
    /// # Errors
    ///
    /// [`ClientError::Config`] naming the problem.
    pub fn validate(&self) -> Result<(), ClientError> {
        let version = self.version.as_bytes();
        if version.is_empty() || version.len() > MAX_VERSION_LEN {
            return Err(ClientError::Config(
                "the version string must be 1 to 64 bytes",
            ));
        }
        if !version.iter().all(|b| b.is_ascii_graphic()) {
            return Err(ClientError::Config(
                "the version string must be printable ASCII without spaces",
            ));
        }
        let t = &self.timeouts;
        if [t.connect, t.stage, t.send, t.close].contains(&Duration::ZERO) {
            return Err(ClientError::Config("timeouts must be greater than zero"));
        }
        let l = &self.limits;
        if l.max_body_len < 16
            || l.max_inflated_len == 0
            || l.max_messages_per_frame == 0
            || l.max_fields_per_message == 0
            || l.max_login_messages == 0
            || l.max_queued_events == 0
        {
            return Err(ClientError::Config("limits must be greater than zero"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validation() {
        let identity = TestIdentity::new(12_345_678).expect("identity");
        let mut config = ClientConfig::new(identity, "STABLE-103-455");
        assert!(config.validate().is_ok());
        config.version = "STABLE 103".to_owned();
        assert!(config.validate().is_err());
        config.version = String::new();
        assert!(config.validate().is_err());
        config.version = "STABLE-103-455".to_owned();
        config.timeouts.stage = Duration::ZERO;
        assert!(config.validate().is_err());
        config.timeouts = Timeouts::uniform(Duration::from_millis(50));
        config.limits.max_messages_per_frame = 0;
        assert!(config.validate().is_err());
        config.limits.max_messages_per_frame = 4;
        config.limits.max_fields_per_message = 0;
        assert!(config.validate().is_err());
        // No nesting at all is a valid, if strict, choice.
        config.limits.max_fields_per_message = 1;
        config.limits.max_nesting_depth = 0;
        assert!(config.validate().is_ok());
    }

    #[test]
    fn parse_limits_follow_the_limits() {
        let mut limits = Limits::default();
        assert_eq!(
            limits.parse_limits(),
            ParseLimits {
                max_fields: MAX_FIELDS_PER_MESSAGE,
                max_depth: MAX_NESTING_DEPTH,
                max_messages: 4096,
            }
        );
        // Never the strict pre-authentication preset: it would refuse ordinary server traffic.
        assert_ne!(limits.parse_limits(), ParseLimits::PRE_AUTH);
        assert!(limits.parse_limits().max_fields > ParseLimits::PRE_AUTH.max_fields * 1000);
        limits.max_fields_per_message = 7;
        limits.max_nesting_depth = 2;
        limits.max_messages_per_frame = 3;
        assert_eq!(
            limits.parse_limits(),
            ParseLimits {
                max_fields: 7,
                max_depth: 2,
                max_messages: 3,
            }
        );
    }

    #[test]
    fn debug_does_not_show_the_identity() {
        let identity = TestIdentity::new(12_345_678).expect("identity");
        let shown = format!("{:?}", ClientConfig::new(identity, "STABLE-103-455"));
        assert!(!shown.contains("12345678") && !shown.contains("example.invalid"));
    }
}
