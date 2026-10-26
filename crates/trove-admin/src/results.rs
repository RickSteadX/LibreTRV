//! Result types, one per method (each [`crate::Request`] variant names its own).
//!
//! Accounts appear by local id and display name; Glyph ids only in masked form.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::types::{
    Aabb, AccountId, AreaId, ContainerName, ImportState, MergeMode, Timestamp, WorldId, WorldKind,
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

/// Result of `account.reset_profile`: the snapshot taken and the rows removed, per table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileResetReport {
    /// The account.
    pub account: AccountLabel,
    /// Id of the snapshot that holds the profile as it was (`profile_snapshots`).
    pub snapshot: i64,
    /// Rows removed, per table (`characters`, `inventory`, `collections`, `profile_meta`,
    /// `items`).
    #[serde(default)]
    pub removed: BTreeMap<String, u64>,
}

/// A slot of a player's container, as the item methods report it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldItem {
    /// The container.
    pub container: ContainerName,
    /// The slot, from 0.
    pub slot: u32,
    /// The item's prefab; `None` for a slot that holds nothing.
    pub prefab: Option<String>,
    /// How many; 0 for a slot that holds nothing.
    pub count: u32,
}

/// Result of `inventory.grant`, `inventory.remove`, `gear.grant` and `gem.grant` (the slots that
/// changed, as they hold now) and of `inventory.list` (every slot that holds an item).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InventoryReport {
    /// The account.
    pub account: AccountLabel,
    /// Whether its player was in a world, so that a change reached it at once; else it finds the
    /// change at its next login.
    pub online: bool,
    /// The slots, in container and slot order.
    pub slots: Vec<HeldItem>,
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
    /// Whether every player there can damage every other (`world.pvp`).
    #[serde(default)]
    pub pvp: bool,
    /// Whether the world's official protection holds (`world.protection`); on when a server
    /// that predates the switch leaves it out.
    #[serde(default = "protection_default")]
    pub protection: bool,
    /// The tier of an adventure world made from its tier's recipe; absent for any other world.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<u8>,
}

/// Result of `world.assign`: where the account's next logins go.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldAssignment {
    /// The account.
    pub account: AccountId,
    /// The world its next logins go to; absent for the hub.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub world: Option<WorldSummary>,
}

/// Result of `world.tp`: where the player went.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorldTravel {
    /// The account.
    pub account: AccountId,
    /// The world it went to.
    pub world: WorldSummary,
    /// The point in it, when one was named; the spawn otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<[f32; 3]>,
    /// Whether it changed worlds (its client logs in to the new one); false for a teleport within
    /// its world.
    pub changed: bool,
}

/// [`WorldSummary::protection`] when absent: on, the official state.
fn protection_default() -> bool {
    true
}

/// Result of `world.pvp`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldPvpReport {
    /// The world after the switch.
    pub world: WorldSummary,
    /// Whether the switch changed anything (an unchanged one writes no audit row).
    pub changed: bool,
}

/// Result of `world.protection`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldProtectionReport {
    /// The world after the switch.
    pub world: WorldSummary,
    /// Whether the switch changed anything (an unchanged one writes no audit row and sends no
    /// columns).
    pub changed: bool,
}

/// Result of `world.reset`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldResetReport {
    /// The world after the reset.
    pub world: WorldSummary,
    /// Block edits discarded.
    pub chunk_edits_removed: u64,
    /// Placed objects discarded (docs/showcase.md step W7); 0 from a troved before it.
    #[serde(default)]
    pub objects_removed: u64,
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

/// A puppet, a player troved runs itself for tests: the result of `puppet.add`, `puppet.status`,
/// `puppet.act` and `puppet.remove` (as it was last), and one row of `puppet.list`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PuppetStatus {
    /// Puppet id, unique while troved runs.
    pub id: u32,
    /// The local account it plays.
    pub account: AccountId,
    /// Its entity id in its world.
    pub entity: u64,
    /// The world it is in.
    pub world: WorldId,
    /// Whether the real players of its world see it.
    pub visible: bool,
    /// Where it stands, in blocks (`[x, y, z]`).
    pub position: [f32; 3],
    /// Where it faces, in degrees: 0 facing +z, 90 facing +x.
    pub yaw_degrees: f32,
    /// What it is doing: `idle`, `walking`, `following`, `attacking`, `fighting`, `jumping` or
    /// `wandering`, or `dead` until its respawn.
    pub mode: String,
    /// Its health as a share of its maximum, in percent, when players have health.
    pub health_percent: Option<f32>,
    /// Hits it dealt (combat texts it got).
    pub hits_dealt: u64,
    /// The damage of those hits in all.
    pub damage_dealt: i64,
    /// Mobs that died after it hit them.
    pub kills: u64,
    /// Hits it took from mobs.
    pub hits_taken: u64,
    /// The mobs it was shown that are still there, nearest first.
    #[serde(default)]
    pub mobs: Vec<SeenMob>,
    /// Messages it received, by name (net events by event name, others by message type), most
    /// first.
    #[serde(default)]
    pub received: Vec<MessageCount>,
    /// What the last action did, when it says more than the state shows.
    pub note: Option<String>,
}

/// A mob as a puppet saw it, in a [`PuppetStatus`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SeenMob {
    /// Its entity id.
    pub entity: u64,
    /// Its asset path, from the message that spawned it.
    pub asset_path: Option<String>,
    /// Where the messages put it now, in blocks.
    pub position: [f32; 3],
    /// Its distance from the puppet on the ground plane, in blocks.
    pub distance: f32,
    /// Its health from the last health message, if any came.
    pub health: Option<i64>,
    /// Whether it died and waits for its removal.
    pub dying: bool,
}

/// How many messages of one name a puppet received, in a [`PuppetStatus`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageCount {
    /// Net event name or message type.
    pub name: String,
    /// Messages received.
    pub count: u64,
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

    #[test]
    fn puppet_status_round_trips_and_tolerates_missing_optionals() {
        let status = PuppetStatus {
            id: 1,
            account: AccountId(3),
            entity: 70_001,
            world: WorldId(1),
            visible: false,
            position: [10.5, 64.0, -3.25],
            yaw_degrees: 90.0,
            mode: "fighting".to_owned(),
            health_percent: Some(87.5),
            hits_dealt: 12,
            damage_dealt: 340,
            kills: 2,
            hits_taken: 5,
            mobs: vec![SeenMob {
                entity: 4_242,
                asset_path: Some("mobs/trex".to_owned()),
                position: [12.0, 64.0, -3.0],
                distance: 1.5,
                health: None,
                dying: true,
            }],
            received: vec![MessageCount {
                name: "SetHealthLocal".to_owned(),
                count: 42,
            }],
            note: None,
        };
        let value = serde_json::to_value(&status).unwrap();
        assert_eq!(value["account"], json!(3));
        assert_eq!(value["position"], json!([10.5, 64.0, -3.25]));
        assert_eq!(value["mobs"][0]["asset_path"], json!("mobs/trex"));
        assert_eq!(
            value["received"][0],
            json!({"name": "SetHealthLocal", "count": 42})
        );
        assert_eq!(
            serde_json::from_value::<PuppetStatus>(value).unwrap(),
            status
        );

        let bare: PuppetStatus = serde_json::from_value(json!({
            "id": 2, "account": 4, "entity": 9, "world": 1, "visible": true,
            "position": [0, 0, 0], "yaw_degrees": 0, "mode": "idle",
            "hits_dealt": 0, "damage_dealt": 0, "kills": 0, "hits_taken": 0
        }))
        .unwrap();
        assert!(bare.mobs.is_empty() && bare.received.is_empty());
        assert_eq!((bare.health_percent, bare.note), (None, None));
    }
}
