//! Result types, one per method (each [`crate::Request`] variant names its own).
//!
//! Accounts appear by local id and display name; Glyph ids only in masked form.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::types::{
    Aabb, AccountId, AreaId, ImportState, MergeMode, Timestamp, WorldId, WorldKind,
};

/// Result of `status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerStatus {
    /// troved's version.
    pub version: String,
    /// Seconds since troved started.
    pub uptime_s: u64,
    /// Protocol profile selected for the configured client build, if one matched.
    pub build_profile: Option<String>,
    /// Roles running in this process (such as `as`, `world`, `relay`, `admin`).
    #[serde(default)]
    pub roles: Vec<String>,
    /// Connected players.
    #[serde(default)]
    pub sessions: Vec<SessionInfo>,
}

/// One connected player.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    /// The player's account.
    pub account: AccountLabel,
    /// Name of the world the player is in; `None` before the player reached a world.
    pub world: Option<String>,
    /// When the session started.
    pub connected_since: Timestamp,
}

/// An account as shown to admins: local id and display name, never the Glyph id or email.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountLabel {
    /// Local id.
    pub id: AccountId,
    /// Display name, if one was set.
    pub label: Option<String>,
}

impl fmt::Display for AccountLabel {
    /// `#3 (Rick)`, or `#3` without a display name.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.label {
            Some(label) => write!(f, "{} ({label})", self.id),
            None => write!(f, "{}", self.id),
        }
    }
}

/// One row of `account.list`; also the result of `account.allow`, `account.deny` and
/// `account.allow_pending`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountSummary {
    /// Local id.
    pub id: AccountId,
    /// Display name, if one was set.
    pub label: Option<String>,
    /// Glyph id in masked form ([`crate::types::mask_identifier`]).
    pub masked_glyph_id: String,
    /// Whether the account is on the allow-list.
    pub allowed: bool,
    /// Import state.
    pub import_state: ImportState,
    /// When the last import was applied.
    pub imported_at: Option<Timestamp>,
}

impl AccountSummary {
    /// The account's label.
    pub fn account_label(&self) -> AccountLabel {
        AccountLabel {
            id: self.id,
            label: self.label.clone(),
        }
    }
}

/// A login refused because its account is unknown; troved keeps these in memory only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingLogin {
    /// Handle for `account.allow_pending`.
    pub token: String,
    /// Glyph id in masked form.
    pub masked_glyph_id: String,
    /// Display name taken from the login, if any (never an email).
    pub display_name: Option<String>,
    /// First refused attempt.
    pub first_seen: Timestamp,
    /// Latest refused attempt.
    pub last_seen: Timestamp,
    /// Number of refused attempts.
    pub attempts: u32,
}

/// Result of `import.status`, `import.arm`, `import.cancel` and `import.skip`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportStatus {
    /// The account.
    pub account: AccountLabel,
    /// Current import state.
    pub state: ImportState,
    /// When the last import was applied.
    pub imported_at: Option<Timestamp>,
    /// Client build the last import came from.
    pub imported_from_build: Option<String>,
    /// Rows waiting in staging, per table (empty unless the state is `staged`).
    #[serde(default)]
    pub staged_rows: BTreeMap<String, u64>,
}

/// Result of `import.apply`: what changed or, for a dry run, what would change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplyReport {
    /// The account.
    pub account: AccountLabel,
    /// Whether nothing was changed.
    pub dry_run: bool,
    /// Merge mode used.
    pub mode: MergeMode,
    /// Whether staged cornerstones took part.
    pub include_cornerstone: bool,
    /// Row counts per table.
    #[serde(default)]
    pub tables: Vec<TableChanges>,
    /// Cornerstone revision written (or, for a dry run, that would be written), if any.
    pub cornerstone_revision: Option<u64>,
}

/// Row counts of one table in an [`ApplyReport`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableChanges {
    /// Table name (e.g. `characters`, `inventory`, `collections`).
    pub table: String,
    /// Staged rows with no local counterpart.
    pub added: u64,
    /// Local rows replaced by staged ones.
    pub replaced: u64,
    /// Local rows kept because they were modified locally (or protected by the mode).
    pub kept_local: u64,
    /// Rows identical on both sides.
    pub unchanged: u64,
}

/// One row of `world.list`; also the result of `world.create`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldSummary {
    /// Local id.
    pub id: WorldId,
    /// Unique name.
    pub name: String,
    /// Hub or adventure world.
    pub kind: WorldKind,
    /// Generation seed.
    pub seed: u64,
    /// Number of protected areas.
    pub areas: u32,
    /// Players currently in the world.
    pub players: u32,
}

/// Result of `world.reset`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldResetReport {
    /// The world after the reset.
    pub world: WorldSummary,
    /// Block edits discarded.
    pub chunk_edits_removed: u64,
}

/// A protected, non-editable box in a world.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtectedArea {
    /// Area id.
    pub id: AreaId,
    /// The world it belongs to.
    pub world_id: WorldId,
    /// The protected box.
    pub aabb: Aabb,
    /// Free-text label.
    pub label: Option<String>,
    /// When the area was added.
    pub created_at: Timestamp,
}

/// One audit-log row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEntry {
    /// Row id (increasing).
    pub id: u64,
    /// When the action happened.
    pub ts: Timestamp,
    /// uid of the admin process (from `SO_PEERCRED`), or troved's own uid for automatic actions.
    pub actor_uid: u32,
    /// pid of the admin process, when known.
    pub actor_pid: Option<i32>,
    /// What was done, usually the method name (e.g. `import.apply`).
    pub action: String,
    /// What it was done to, by local id or name (e.g. `#3`, `hub`); never a Glyph id or email.
    pub target: Option<String>,
    /// Hash of the target's state before the action.
    pub before_hash: Option<String>,
    /// Hash of the target's state after the action.
    pub after_hash: Option<String>,
    /// Free-text summary (e.g. the apply diff counts).
    pub note: Option<String>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn account_label_display() {
        let named = AccountLabel {
            id: AccountId(3),
            label: Some("Rick".to_owned()),
        };
        assert_eq!(named.to_string(), "#3 (Rick)");
        let unnamed = AccountLabel {
            id: AccountId(4),
            label: None,
        };
        assert_eq!(unnamed.to_string(), "#4");
    }

    #[test]
    fn results_round_trip_and_tolerate_missing_optionals() {
        let status: ServerStatus = serde_json::from_value(json!({
            "version": "0.1.0", "uptime_s": 5, "build_profile": null
        }))
        .unwrap();
        assert!(status.roles.is_empty() && status.sessions.is_empty());

        let report = ApplyReport {
            account: AccountLabel {
                id: AccountId(1),
                label: None,
            },
            dry_run: true,
            mode: MergeMode::Merge,
            include_cornerstone: false,
            tables: vec![TableChanges {
                table: "characters".to_owned(),
                added: 1,
                replaced: 2,
                kept_local: 3,
                unchanged: 4,
            }],
            cornerstone_revision: None,
        };
        let value = serde_json::to_value(&report).unwrap();
        assert_eq!(value["tables"][0]["kept_local"], json!(3));
        assert_eq!(value["mode"], json!("merge"));
        assert_eq!(
            serde_json::from_value::<ApplyReport>(value).unwrap(),
            report
        );
    }
}
