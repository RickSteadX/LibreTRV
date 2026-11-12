//! troved: the TrovePS server daemon, up to the hub world, plus the admin endpoint.
//!
//! One process with these roles (docs/05-recommended-architecture.md):
//!
//! - **AS** (`listen.as`, port 6560): version check, login with the Glyph ticket's `accountId`
//!   against the allow-list, world assignment, and the admin chat commands of the accounts in
//!   `admin.chat_accounts` (`!help`, `!where`, `!spawn`, `!despawn`), answered with system lines.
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
//! Nothing here has met the real client yet, but its forms come from one: the frame layer
//! (trove-frame) and the message layer (trove-codec, schema set `exe-103-457`, which keeps the
//! names of `p1-103-455`) follow prior art P1 (docs/research/p1-frame-layer.md and
//! p1-message-layer.md) as the S1 capture of an official session corrected them
//! (docs/research/s1-capture-results.md, s2b-s7a-login-anatomy.md and s1-gameplay-messages.md),
//! and the field kinds the 103-457 exe reads (protocol/seeds/exe-103-457/). The AS login and its
//! `NET_NM` sequence, the world assignment, the AS keepalive and ping, the world-entry constants,
//! the map-data ping, movement, class switches and players arriving and leaving all take the forms
//! the official server sent. Every choice S1 does
//! not settle lives in [`protocol`], marked INFERRED or PROVISIONAL with the spike that settles it;
//! spike S4 runs the real client against troved. What the server sends while a player enters a
//! world is the hub entry ([`HubEntry`]): the official entry cut from a capture, held as a world
//! model, with every player's own entity built by troved. Of cornerstones only the plots and the
//! claim are on the wire: trove-world handles the rest, and [`WorldOps`] reaches it (S7c;
//! docs/flows.md section 8). The world change is `travel`'s (docs/flows.md section 7).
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
//! messages are counted and the connection closed past `limits.max_anomalies`; after the login a
//! message whose fields do not parse is skipped instead. A client that stays silent is kept by
//! default (`timeouts.idle` 0): troved writes keepalives on the AS and pings on map data, and the
//! kernel finds a dead peer through `TCP_USER_TIMEOUT` and `SO_KEEPALIVE` (`timeouts.dead_peer`);
//! a client that takes no data for the send timeout is dropped. One slow client never stalls the others: world events reach each player through a
//! bounded outbox.
//!
//! # Embedding
//!
//! [`ServerBuilder`] takes already-loaded components (framing keys, the version-check string, a
//! store or its path, the hub entry, listen addresses, limits) and returns a [`RunningServer`]
//! with its bound addresses, so tests run troved in-process on loopback with OS-assigned ports,
//! arbitrary keys and a synthetic hub entry whose players troved builds without an install
//! ([`HubEntry::synthetic`]). The binary's path (install fingerprint,
//! protocol profile, key material, hub entry, store) is [`startup`].

#![warn(missing_docs)]

pub(crate) mod admin;
pub(crate) mod auth;
pub(crate) mod chat;
pub mod cli;
pub mod config;
pub mod logging;
pub(crate) mod net;
pub mod notify;
pub(crate) mod pending;
pub mod protocol;
pub mod reading;
pub mod server;
pub(crate) mod sessions;
pub mod startup;
pub(crate) mod store_actor;
pub(crate) mod token;
pub(crate) mod tower;
pub(crate) mod travel;
pub mod world;
pub(crate) mod world_threads;

use tokio::time::Instant;

pub use config::{Config, ConfigError, ConfigIssue, ContentSource, LogFormat, MapBeyondKind};
pub use net::canonical_ip;
pub use notify::{NoopNotifier, Notification, Notifier, RecordingNotifier, SystemdNotifier};
pub use server::{
    Limits, RunError, RunningServer, ServerBuilder, StartError, Timeouts, WorldEndpoint,
};
/// The world logic troved hosts; its types appear in [`WorldOps`].
pub use trove_world;
pub use world::classes::{ClassNumbering, ClassNumberingError};
pub use world::columns::{
    CapturedColumns, CapturedColumnsError, CapturedColumnsSummary, ColumnsError, ColumnsSummary,
    MapBeyond, MapStreamSettings, ProtectionSummary, StreamPacing,
};
pub use world::content::{
    EntryContext, HubEntry, SpawnTemplates, SpawnTemplatesError, SpawnTemplatesSummary,
};
pub use world::ops::{PlayerClass, WorldOpError, WorldOps};
pub use world::stamp::Blueprints;

/// A message type id with its schema name, for logs: `WORLD_READY (0x01FD6115)`.
pub(crate) fn type_name(type_id: u32) -> String {
    let id = trove_schema::format_type_id(type_id);
    match trove_codec::generated::exe_103_457::type_name(type_id) {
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
