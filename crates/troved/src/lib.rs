//! troved: the TrovePS server daemon, up to the hub world, plus the admin endpoint.
//!
//! One process with these roles (docs/05-recommended-architecture.md):
//!
//! - **AS** (`listen.as`, port 6560): version check, login with the Glyph ticket's `accountId`
//!   against the allow-list, world assignment.
//! - **world**: one instance per world in the store, on `world.port_base` plus its slot; each
//!   port takes the game connection and the map-data connection ([`world`] module docs). The game
//!   side of every world (players, movement, classes, protected areas, block edits, cornerstones)
//!   is crates/trove-world's registry, run with the store on one thread. The hub is created on
//!   first start with a protected centre, defined once and audited.
//! - **admin**: every `trove-admin` method over the store, on the admin socket; the world methods
//!   go through trove-world's registry so they act on the live worlds.
//!
//! There is no import relay in this build: an account whose first entrance (or an armed
//! re-import) would need it is refused with a log line saying so, and `trovectl import skip`
//! marks a test account as imported with an empty profile.
//!
//! # What is verified, what is not
//!
//! Nothing here has met the real client yet. The frame layer (trove-frame) and the message
//! layer (trove-codec, schema set `p1-103-453`) follow prior art P1 as restated in
//! docs/research/p1-frame-layer.md and p1-message-layer.md, checked statically against the
//! 103-455 exe; spikes S2, S2b and S4 confirm them on the wire. Every server-side choice those
//! notes leave open (the world assignment's form, handshake acknowledgements, refusal forms,
//! the tokens' shapes, keepalive cadence, spawn and movement relay forms, the map-data
//! connection's lifetime, the class numbering and how class changes are told) lives in
//! [`protocol`], marked INFERRED or PROVISIONAL with the spike that settles it. What the server
//! sends while a player enters a world is behind [`WorldEntryContent`], so content taken from a
//! capture plugs in for S4. Block edits, cornerstones and world changes have no known messages
//! yet: trove-world handles them, and [`WorldOps`] reaches them without a wire binding (S7b,
//! S7c; docs/flows.md section 7).
//!
//! # Secrets
//!
//! Passwords are never handled. Glyph tickets, signatures and session tokens are never logged,
//! stored or written anywhere: the ticket is read once for its account id and wiped
//! ([`trove_codec::Secret`]); tokens live in the in-memory session registry, are compared in
//! constant time and wiped on drop. Emails are never kept. Glyph account ids appear in logs only
//! masked ([`trove_store::mask_glyph_id`]) or as local ids, and `Debug` of everything holding
//! one is redacted. [`logging::redact`] is a last line of defence on every formatted log event.
//!
//! # Network
//!
//! troved only listens: it never opens an outbound connection. Every accepted connection is
//! checked against `access.allowed_cidrs` (IPv4-mapped peers as IPv4) and a per-address
//! connection cap before a byte is read; the handshake and login must finish within
//! `timeouts.login`; until then a frame above `limits.max_login_frame` closes the connection
//! unparsed, messages are parsed within trove-codec's strict pre-authentication limits, and
//! afterwards client frames are capped at `limits.max_client_frame`; malformed frames and
//! messages are counted and the connection closed past `limits.max_anomalies`. A client that
//! stays silent is kept by default (`timeouts.idle` 0; P1 never sends a keepalive): troved writes
//! its own keepalives and the kernel finds a dead peer through `TCP_USER_TIMEOUT` and
//! `SO_KEEPALIVE` (`timeouts.dead_peer`); a client that takes no data for the send timeout is
//! dropped. One slow client never stalls the others: world events reach each player through a
//! bounded outbox.
//!
//! # Embedding
//!
//! [`ServerBuilder`] takes already-loaded components (framing keys, the version-check string, a
//! store or its path, listen addresses, limits) and returns a [`RunningServer`] with its bound
//! addresses, so tests run troved in-process on loopback with OS-assigned ports and arbitrary
//! keys. The binary's path (install fingerprint, protocol profile, key material, store) is
//! [`startup`].

#![warn(missing_docs)]

pub(crate) mod admin;
pub(crate) mod auth;
pub mod cli;
pub mod config;
pub mod logging;
pub(crate) mod net;
pub mod notify;
pub(crate) mod pending;
pub mod protocol;
pub mod server;
pub(crate) mod sessions;
pub mod startup;
pub(crate) mod store_actor;
pub(crate) mod token;
pub mod world;

use tokio::time::Instant;

pub use config::{Config, ConfigError, ConfigIssue, ContentSource, LogFormat};
pub use net::canonical_ip;
pub use notify::{NoopNotifier, Notification, Notifier, RecordingNotifier, SystemdNotifier};
pub use server::{
    Limits, RunError, RunningServer, ServerBuilder, StartError, Timeouts, WorldEndpoint,
};
/// The world logic troved hosts; its types appear in [`WorldOps`].
pub use trove_world;
pub use world::classes::{ClassNumbering, ClassNumberingError};
pub use world::content::{EntryContext, MinimalEntryContent, WorldEntryContent};
pub use world::ops::{PlayerClass, WorldOpError, WorldOps};

/// A message type id with its schema name, for logs: `WORLD_READY (0x01FD6115)`.
pub(crate) fn type_name(type_id: u32) -> String {
    let id = trove_schema::format_type_id(type_id);
    match trove_codec::generated::p1_103_453::type_name(type_id) {
        Some(name) => format!("{name} ({id})"),
        None => id,
    }
}

/// Client-supplied text made safe for a log line: control characters escaped, at most 64
/// characters.
pub(crate) fn printable(text: &str) -> String {
    const MAX: usize = 64;
    let mut out = String::with_capacity(text.len().min(MAX + 3));
    for c in text.chars().take(MAX) {
        if c.is_control() {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    if text.chars().nth(MAX).is_some() {
        out.push_str("...");
    }
    out
}

/// Sleeps until `deadline`, or forever without one.
pub(crate) async fn sleep_until_opt(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_names_and_printable_text() {
        assert_eq!(type_name(0x01FD_6115), "WORLD_READY (0x01FD6115)");
        assert_eq!(type_name(0x1234_5678), "0x12345678");
        assert_eq!(printable("STABLE-103-455"), "STABLE-103-455");
        assert_eq!(printable("a\nb\u{1b}"), "a\\nb\\u{1b}");
        assert_eq!(printable(&"x".repeat(70)), format!("{}...", "x".repeat(64)));
    }
}
