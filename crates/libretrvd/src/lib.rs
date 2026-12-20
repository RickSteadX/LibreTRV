//! trvd, the TRV server daemon. One process runs the login server (AS), the world servers and
//! the admin endpoint.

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
/// The world logic crate that trvd hosts. Its types appear in [`WorldOps`].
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

/// Formats a message type id with its schema name for logs: `WORLD_READY (0x01FD6115)`.
pub(crate) fn type_name(type_id: u32) -> String {
    let id = libretrv_schema::format_type_id(type_id);
    match libretrv_codec::generated::exe_103_457::type_name(type_id) {
        Some(name) => format!("{name} ({id})"),
        None => id,
    }
}

/// Makes client-supplied text safe for a log line: escapes control characters and keeps at most
/// 64 characters.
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
