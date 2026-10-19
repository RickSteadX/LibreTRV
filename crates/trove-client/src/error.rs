//! Errors of the test client. Messages name stages, connections, message types, addresses,
//! counts and rules; they never contain a ticket, a session token, an account id, an email or
//! message bytes.

use std::time::Duration;

use trove_frame::FrameError;

use crate::guard::GuardError;
use crate::identity::IdentityError;
use crate::trace::{Conn, Stage};

/// Why a session failed or a call was refused.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ClientError {
    /// The destination guard refused an address (or could not judge it).
    #[error(transparent)]
    Guard(#[from] GuardError),
    /// A TCP connect to a checked address failed.
    #[error("cannot connect the {conn} connection to {target}: {source}")]
    Connect {
        /// The connection.
        conn: Conn,
        /// The destination.
        target: String,
        /// The socket error.
        #[source]
        source: std::io::Error,
    },
    /// The server stayed silent for longer than the stage timeout.
    #[error(
        "timed out after {:.1}s in stage {stage} waiting for {waiting_for}",
        .after.as_secs_f64()
    )]
    Timeout {
        /// The stage.
        stage: Stage,
        /// What the client was waiting for.
        waiting_for: &'static str,
        /// The timeout.
        after: Duration,
    },
    /// The server refused the client's version string.
    #[error("the server rejected the client version on the {conn} connection ({detail})")]
    VersionRejected {
        /// The connection.
        conn: Conn,
        /// How the rejection showed.
        detail: &'static str,
    },
    /// The server refused the login.
    #[error("login refused on the {conn} connection: {detail}")]
    LoginRefused {
        /// The connection.
        conn: Conn,
        /// How the refusal showed.
        detail: &'static str,
    },
    /// The server sent an anti-cheat challenge, which our troved never does.
    #[error(
        "the server sent WORLD_XC_CHALLENGE on the {conn} connection; troved never challenges, so \
         this is not our server, and the test client does not answer anti-cheat challenges"
    )]
    XcChallenge {
        /// The connection.
        conn: Conn,
    },
    /// A frame could not be opened (bad flag, padding, length or compressed data).
    #[error("malformed frame on the {conn} connection: {source}")]
    Frame {
        /// The connection.
        conn: Conn,
        /// The frame-layer error (lengths and offsets only).
        #[source]
        source: FrameError,
    },
    /// A frame's payload does not split into well-formed messages.
    #[error("malformed message on the {conn} connection: {anomaly}")]
    Malformed {
        /// The connection.
        conn: Conn,
        /// What is wrong (offsets and type ids only).
        anomaly: trove_codec::Anomaly,
    },
    /// The server broke the protocol in some other way.
    #[error("protocol error on the {conn} connection: {detail}")]
    Protocol {
        /// The connection.
        conn: Conn,
        /// What happened.
        detail: String,
    },
    /// The server closed a connection the login still needed.
    #[error("the server closed the {conn} connection during stage {stage}")]
    Closed {
        /// The connection.
        conn: Conn,
        /// The stage.
        stage: Stage,
    },
    /// Reading or writing failed.
    #[error("i/o error on the {conn} connection: {source}")]
    Io {
        /// The connection.
        conn: Conn,
        /// The socket error.
        #[source]
        source: std::io::Error,
    },
    /// Writing queued frames took longer than the send timeout.
    #[error("sending on the {conn} connection timed out after {:.1}s", .after.as_secs_f64())]
    SendTimeout {
        /// The connection.
        conn: Conn,
        /// The timeout.
        after: Duration,
    },
    /// The server exceeded one of the client's limits.
    #[error("limit exceeded on the {conn} connection: {what} (limit {limit})")]
    Limit {
        /// The connection.
        conn: Conn,
        /// Which limit.
        what: &'static str,
        /// Its value.
        limit: u64,
    },
    /// The settings are invalid.
    #[error("invalid client configuration: {0}")]
    Config(&'static str),
    /// The test identity was refused.
    #[error(transparent)]
    Identity(#[from] IdentityError),
    /// The call does not fit the session's stage.
    #[error("not possible in stage {stage}: {what}")]
    WrongStage {
        /// The current stage.
        stage: Stage,
        /// What was attempted.
        what: &'static str,
    },
    /// The session has ended (closed by the server, or an earlier error).
    #[error("the session has ended")]
    Ended,
}

impl ClientError {
    /// The guard rule that refused a destination, if that is what happened.
    #[must_use]
    pub fn guard_rule(&self) -> Option<&'static str> {
        match self {
            Self::Guard(error) => error.rule(),
            _ => None,
        }
    }

    /// Whether this is a timeout of a login stage.
    #[must_use]
    pub fn is_timeout(&self) -> bool {
        matches!(self, Self::Timeout { .. })
    }
}
