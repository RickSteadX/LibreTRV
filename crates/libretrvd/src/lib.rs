//! trvd: the TRV server daemon, up to the hub world, plus the admin endpoint.
//!
//! One process with these roles:
//!
//! - **AS** (`listen.as`, port 6560): version check, login with the Glyph ticket's `accountId`
//!   against the allow-list, world assignment, and the admin chat commands of the accounts in
//!   `admin.chat_accounts` (`!help`, `!where`, `!spawn`, `!despawn`), answered with system lines.
//! - **world**: one instance per world in the store, on `world.port_base` plus its slot; each
//!   port takes the game connection and the map-data connection ([`world`] module docs). The game
//!   side of every world (players, movement, classes, protected areas, block edits, cornerstones)
//!   is crates/libretrv-world's registry, run with the store on one thread. The hub is created on
//!   first start with a protected centre, defined once and audited.
//! - **admin**: every `libretrv-admin` method over the store, on the admin socket; the world methods
//!   go through libretrv-world's registry so they act on the live worlds.
//!
//! # What is verified
//!
//! The forms are the official server's, from the S1 capture and the field kinds of the 103-457 exe;
//! every choice S1 does not settle lives in [`protocol`], marked INFERRED or PROVISIONAL. Of
//! cornerstones only the plots and the claim are on the wire: libretrv-world handles the rest
//! (docs/flows.md section 8). The world change is `travel`'s (docs/flows.md section 7).
//!
//! # Secrets
//!
//! With `auth.mode: libre` trvd keeps its own accounts (`identity`): a password is held only
//! while it is hashed (argon2id) or checked, and only its hash is stored. Glyph tickets,
//! signatures and session tokens are never logged, stored or written anywhere (of the tickets
//! trvd issues, the store keeps a digest of the token): the ticket is read once for its account id and wiped
//! ([`libretrv_codec::Secret`]); tokens live in the in-memory session registry, are compared in
//! constant time and wiped on drop. Emails are never kept. Glyph account ids appear in logs only
//! masked ([`libretrv_store::mask_glyph_id`]) or as local ids, and `Debug` of everything holding
//! one is redacted. [`logging::redact`] is a last line of defence on every formatted log event.
//!
//! # Network
//!
//! trvd only listens: it never opens an outbound connection. Every accepted connection is
//! checked against `access.allowed_cidrs` (IPv4-mapped peers as IPv4) and a per-address
//! connection cap before a byte is read; the frame, message and silence limits are `net`'s. The
//! byte accounting (`traffic`) reads its connections' TCP state from the local kernel over a
//! netlink socket, no network connection.

#![warn(missing_docs)]

pub(crate) mod admin;
pub(crate) mod auth;
pub(crate) mod broadcasts;
pub(crate) mod chat;
pub(crate) mod chat_moderation;
pub(crate) mod chat_spam;
pub mod cli;
pub(crate) mod club_hq;
pub(crate) mod clubs;
pub mod config;
pub mod content_pack;
pub(crate) mod delves;
pub(crate) mod friends;
pub(crate) mod identity;
pub(crate) mod kx;
pub mod logging;
pub mod moderation;
pub(crate) mod net;
pub mod notify;
pub(crate) mod operations;
pub(crate) mod pending;
pub mod protocol;
pub(crate) mod pvp_teams;
pub(crate) mod queue;
pub(crate) mod reach;
pub mod reading;
pub mod reload;
pub(crate) mod renames;
pub mod server;
pub(crate) mod sessions;
pub(crate) mod signup;
pub(crate) mod slash;
pub mod startup;
pub(crate) mod store_actor;
pub(crate) mod tcp_state;
pub mod telemetry;
pub(crate) mod token;
pub(crate) mod tower;
pub(crate) mod traffic;
pub(crate) mod travel;
pub(crate) mod web;
pub mod world;
pub(crate) mod world_threads;

use tokio::time::Instant;

pub use config::{
    Config, ConfigError, ConfigIssue, ContentSource, KeyExchangeMode, LogFormat, MapBeyondKind,
};
pub use identity::kit::write_kit as write_launch_kit;
pub use identity::{AuthSettings, TICKET_KEY_FILE, init_secrets as identity_init};
/// The world logic trvd hosts; its types appear in [`WorldOps`].
pub use libretrv_world;
pub use moderation::{BackupPlan, EXIT_RESTART};
pub use net::canonical_ip;
pub use notify::{NoopNotifier, Notification, Notifier, RecordingNotifier, SystemdNotifier};
pub use server::{
    Budget, BudgetPeriod, ChatLimits, GeodeHub, Limits, RunError, RunningServer, ServerBuilder,
    StartError, Timeouts, WorldEndpoint,
};
pub use world::classes::{ClassNumbering, ClassNumberingError};
pub use world::columns::{
    CapturedColumns, CapturedColumnsError, CapturedColumnsSummary, ColumnsError, ColumnsSummary,
    MapBeyond, MapStreamSettings, ProtectionSummary, StreamPacing,
};
pub use world::content::{EntryContext, HubEntry};
pub use world::ops::{PlayerClass, WorldOpError, WorldOps};
pub use world::stamp::Blueprints;

/// A message type id with its schema name, for logs: `WORLD_READY (0x01FD6115)`.
pub(crate) fn type_name(type_id: u32) -> String {
    let id = libretrv_schema::format_type_id(type_id);
    match libretrv_codec::generated::exe_103_457::type_name(type_id) {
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
