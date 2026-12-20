//! Result types, one per method. Each [`crate::Request`] variant names the type it returns.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::request::{KickTo, ListingStateName, MuteChannelName};
use crate::types::{
    Aabb, AccountId, AreaId, ContainerName, ImportState, MergeMode, Timestamp, WorldId, WorldKind,
};

/// Result of `status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerStatus {
    /// trvd's version.
    pub version: String,
    /// Seconds since trvd started.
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
    /// Its login name on trvd's own login (admins only); absent without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login: Option<String>,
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

/// A login refused because its account is unknown; trvd keeps these in memory only.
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
    /// A sign-up waiting for approval: its account (its token is `signup-<id>`); absent for a
    /// refused Glyph login.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<AccountId>,
}

/// Result of `auth.ticket`: the ticket's text, `Signature:` line and XML, as a `-T` file holds it.
/// It logs in as the account until it expires or is revoked: keep it like a password.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssuedTicket {
    /// The account.
    pub account: AccountId,
    /// The ticket text.
    pub ticket: String,
    /// When it stops logging in.
    pub expires_at: Timestamp,
}

impl std::fmt::Debug for IssuedTicket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IssuedTicket")
            .field("account", &self.account)
            .field("ticket", &"<secret>")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

/// Result of `invite.create`, `redeem.create` and `account.setup_code`: the code, shown this once
/// (trvd keeps only its digest).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeIssued {
    /// Its id, for `invite.revoke`.
    pub id: i64,
    /// The code to hand out.
    pub code: String,
    /// `invite`, `setup` or `redeem`.
    pub kind: String,
    /// The account a setup code sets up.
    #[serde(default)]
    pub account: Option<AccountId>,
    /// Sign-ups it takes.
    pub uses: u32,
    /// When it stops working; never when absent.
    #[serde(default)]
    pub expires_at: Option<Timestamp>,
}

impl std::fmt::Debug for CodeIssued {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodeIssued")
            .field("id", &self.id)
            .field("code", &"<secret>")
            .field("kind", &self.kind)
            .field("account", &self.account)
            .finish_non_exhaustive()
    }
}

/// One row of `invite.list`, the result of `invite.revoke`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeInfo {
    /// Its id.
    pub id: i64,
    /// `invite`, `setup` or `redeem`.
    pub kind: String,
    /// The account a setup code sets up.
    #[serde(default)]
    pub account: Option<AccountId>,
    /// The account that invited an invite's holders.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inviter: Option<AccountId>,
    /// Sign-ups or redemptions it still takes.
    pub uses_left: u32,
    /// Sign-ups or redemptions it took.
    pub uses: u32,
    /// When it stops working; never when absent.
    #[serde(default)]
    pub expires_at: Option<Timestamp>,
    /// When it was made.
    pub created_at: Timestamp,
    /// When it was revoked.
    #[serde(default)]
    pub revoked_at: Option<Timestamp>,
    /// Whether it takes a sign-up or a redemption now.
    pub live: bool,
    /// The admin's note.
    #[serde(default)]
    pub note: Option<String>,
}

/// One row of `auth.sessions`: a live ticket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TicketInfo {
    /// The first 8 hex digits of its token's digest.
    pub id: String,
    /// The account.
    pub account: AccountId,
    /// The address it was asked from; unbound when absent.
    #[serde(default)]
    pub address: Option<String>,
    /// When it was issued.
    pub issued_at: Timestamp,
    /// When it stops logging in.
    pub expires_at: Timestamp,
    /// Its first AS login.
    #[serde(default)]
    pub first_used_at: Option<Timestamp>,
}

/// Result of `auth.status` and `auth.signup`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthStatus {
    /// `glyph` or `libre`.
    pub mode: String,
    /// `invite` or `open`, as in force.
    pub signup: String,
    /// Whether a new sign-up waits for approval, as in force.
    pub approval: bool,
    /// The settings an admin switched over trvd.yaml's (`signup`, `approval`).
    #[serde(default)]
    pub switched: Vec<String>,
    /// `off`, `allow` or `require`.
    pub key_exchange: String,
    /// Accounts with a login.
    pub logins: u32,
    /// Sign-ups waiting for approval.
    pub awaiting: u32,
    /// Live tickets.
    pub live_tickets: u32,
}

/// Result of `auth.revoke`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevokedTickets {
    /// The account.
    pub account: AccountId,
    /// Live tickets revoked.
    pub tickets: u32,
    /// Sessions ended.
    pub sessions: u32,
}

/// Result of `account.reset_profile`: the snapshot taken and the rows removed, per table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileResetReport {
    /// The account.
    pub account: AccountLabel,
    /// Id of the snapshot that holds the profile as it was (`profile_snapshots`).
    pub snapshot: i64,
    /// Rows removed, per table (`characters`, `inventory`, `collections`, `profile_meta`,
    /// `items`, `wallets`, `account_entitlements`, `claims`).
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InventoryReport {
    /// The account.
    pub account: AccountLabel,
    /// Whether the account's player was in a world and saw the change at once. Otherwise the
    /// player sees it at the next login.
    pub online: bool,
    /// The slots, in container and slot order.
    pub slots: Vec<HeldItem>,
    /// What `gear.grant` or `gem.grant` made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made: Option<MadeItem>,
}

/// A piece of gear or a gem made by `gear.grant` or `gem.grant`, with every value it was given.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MadeItem {
    /// Its prefab.
    pub prefab: String,
    /// The display name. For a piece with its own look, this is the style's name.
    pub name: Option<String>,
    /// The rarity of a piece, by the game's name for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rarity: Option<String>,
    /// A gem's tier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<i64>,
    /// Its level.
    pub level: i64,
    /// The style of a piece that has its own look: the look's blueprint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    /// Its stats in order, the primary first.
    pub stats: Vec<MadeStat>,
    /// What was rolled of what a grant may give: `piece`, `gem`, `rarity`, `level`, `style`.
    pub rolled: Vec<String>,
}

/// One stat of a [`MadeItem`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MadeStat {
    /// trvd's name of the stat.
    pub stat: String,
    /// Its amount.
    pub amount: f32,
    /// Whether the admin gave its amount, or else only the stat, or neither.
    pub given: Given,
}

/// How much of a [`MadeStat`] the admin gave.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Given {
    /// The stat and its amount.
    Amount,
    /// The stat; its amount rolled.
    Stat,
    /// Neither: rolled.
    Rolled,
}

/// Result of `xp.grant` and `level.set`: a class's progress before and after.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClassProgressReport {
    /// The account.
    pub account: AccountLabel,
    /// Whether the account's player was in a world and saw the change at once. Otherwise the
    /// player sees it at the next login.
    pub online: bool,
    /// The class, by its file stem.
    pub class: String,
    /// Whether it is the player's active class.
    pub active: bool,
    /// Its progress before.
    pub before: ClassProgress,
    /// Its progress now.
    pub after: ClassProgress,
    /// The experience that took it there, 0 when it went down.
    pub gained: u32,
}

/// A class's level and the experience into it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClassProgress {
    /// 1 to the game's highest, 30.
    pub level: u32,
    /// The experience into the level.
    pub xp: u32,
    /// The experience the level takes in all to the next; `None` at the highest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needed: Option<u32>,
    /// At the highest level, the Paragon levels gathered (the HUD's number there); the
    /// experience is then into the next Paragon level.
    #[serde(default)]
    pub paragon: u32,
    /// At the highest level, the experience a Paragon level takes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paragon_needed: Option<u32>,
}

/// Result of `mastery.grant` and `mastery.set`: a player's TRV mastery before and after.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MasteryReport {
    /// The account.
    pub account: AccountLabel,
    /// Whether the account's player was in a world and saw the change at once. Otherwise the
    /// player sees it at the next login.
    pub online: bool,
    /// Its mastery before.
    pub before: MasteryProgress,
    /// Its mastery now.
    pub after: MasteryProgress,
    /// The experience that took it there, 0 when it went down.
    pub gained: u32,
    /// The power rank its mastery gives now.
    pub power_rank: i64,
    /// The game's highest mastery level.
    pub max_level: u32,
}

/// Result of `collection.grant` and `collection.remove`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionReport {
    /// The account.
    pub account: AccountLabel,
    /// Whether the account's player was in a world and saw the change at once. Otherwise the
    /// player sees it at the next login.
    pub online: bool,
    /// The collectables whose ownership changed, by prefab; none when the account already
    /// owned (or lacked) every one named.
    pub changed: Vec<String>,
    /// Its power rank now, for a player in a world.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_rank: Option<i64>,
    /// Its Light now, for a player in a world.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light: Option<i64>,
}

/// Result of `collection.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionListReport {
    /// The account.
    pub account: AccountLabel,
    /// Whether its all-collections test switch is on (`account.collections`).
    pub mode: crate::request::CollectionsMode,
    /// Whether its player is in a world.
    pub online: bool,
    /// Its power rank, for a player in a world.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_rank: Option<i64>,
    /// Its Light, for a player in a world.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light: Option<i64>,
    /// Each kind listed, in order.
    pub kinds: Vec<CollectionKindHeld>,
}

/// What an account owns of one collection kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionKindHeld {
    /// The kind.
    pub kind: crate::types::CollectionKindName,
    /// How many collectables of the kind the account owns, including those from the switch.
    pub owned: usize,
    /// How many the kind has.
    pub total: usize,
    /// The collectables of the kind the account has earned, not counting the switch, by key.
    /// Recipes are not listed here; `unlocked` lists them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earned: Vec<HeldCollectable>,
    /// For recipes, the ones the account unlocked; `owned` also counts the ones every player
    /// knows.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unlocked: Vec<String>,
}

/// A collectable the account has earned ([`CollectionKindHeld::earned`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldCollectable {
    /// Its key: a prefab path, a style's blueprint name or a skin's stem.
    pub key: String,
    /// Whether the game gives it (to every player, or with a class at its level) rather than a
    /// row of the account's own: no removal takes it away.
    pub default: bool,
}

/// Result of `account.collections`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionsModeReport {
    /// The account.
    pub account: AccountLabel,
    /// The switch now.
    pub mode: crate::request::CollectionsMode,
    /// Whether the account's player was in a world and saw the change at once. Otherwise the
    /// player sees it on entering a world.
    pub online: bool,
    /// Its power rank now, for a player in a world.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_rank: Option<i64>,
    /// Its Light now, for a player in a world.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light: Option<i64>,
}

/// A mastery level and the experience into it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MasteryProgress {
    /// 0 (no mastery) to the game's highest.
    pub level: u32,
    /// The experience into the level.
    pub xp: u32,
    /// The experience the level takes in all to the next; `None` at the highest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needed: Option<u32>,
}

/// Result of `item.search`: the items found, exact matches first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemMatches {
    /// The matches, at most the limit asked.
    pub matches: Vec<ItemMatch>,
    /// How many items match in all.
    pub total: u32,
}

/// One item `item.search` found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemMatch {
    /// Its prefab path, as the grants take it.
    pub prefab: String,
    /// Its display name, when the game has one.
    pub name: Option<String>,
    /// Its rarity, 0 (Common) to 31 (Mystic5).
    pub rarity: i64,
    /// The game's name of its rarity.
    pub rarity_name: String,
    /// The game's name of its item type, empty for none.
    pub item_type: String,
    /// Its category.
    pub category: String,
    /// Whether the query is its whole name, prefab stem or path.
    pub exact: bool,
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

/// A dungeon placed in an adventure world (`world.dungeons`, `world.zone`,
/// `world.dungeon_place`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DungeonSummary {
    /// Its kit's name.
    pub kit: String,
    /// Its kit's class: `lair`, `recipe`, `crowd`, `outpost` or `dungeon` (a large dungeon).
    pub kind: String,
    /// The biome the dungeon is in.
    pub biome: String,
    /// Where its root's plug sits.
    pub origin: [i32; 3],
    /// Where its exit portals take a player: its start.
    pub start: [f32; 3],
    /// Its boss's spot, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boss: Option<[i32; 3]>,
    /// The x and z its pieces span, low corner then high.
    pub span: [i32; 4],
    /// Whether an admin placed it (`world.dungeon_place`) rather than the world's recipe.
    #[serde(default)]
    pub placed_by_admin: bool,
}

/// Result of `world.dungeons`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DungeonList {
    /// The world.
    pub world: WorldSummary,
    /// Its dungeons, by origin.
    pub dungeons: Vec<DungeonSummary>,
}

/// Result of `world.zone`: what an adventure world holds at a column.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ZoneReport {
    /// The world.
    pub world: WorldSummary,
    /// The column.
    pub at: [i32; 2],
    /// The zone's index in the world's recipe; absent outside every zone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone: Option<u32>,
    /// The zone's biome.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub biome: Option<String>,
    /// The world's zone level.
    pub level: u8,
    /// The ground's top block's height there, as generated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<i32>,
    /// The dungeon whose pieces cover the column, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dungeon: Option<DungeonSummary>,
}

/// Result of `world.dungeon_place`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DungeonPlaced {
    /// The world.
    pub world: WorldSummary,
    /// The dungeon placed.
    pub dungeon: DungeonSummary,
    /// Players there whose columns went again.
    pub players: u32,
    /// Its portals, and how a player reaches its boss.
    #[serde(default)]
    pub portals: DungeonPortals,
}

/// A dungeon's portals and how a player reaches its boss (`world.dungeon_place`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DungeonPortals {
    /// The dungeon's teleporters, which appear once a player comes near.
    pub teleporters: Vec<PlannedPortal>,
    /// The portals that appear when the dungeon's quest ends.
    pub quest: Vec<PlannedPortal>,
    /// Whether no path from the open air around the dungeon reaches the boss spot; absent when
    /// there is no boss spot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sealed: Option<bool>,
    /// Whether a linked portal leads into its boss's room; absent without a boss spot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked: Option<bool>,
    /// Whether the boss spot is buried in the dungeon's blocks with no room next to it.
    #[serde(default)]
    pub buried: bool,
}

/// A portal that a dungeon places.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlannedPortal {
    /// Its prefab.
    pub prefab: String,
    /// Its position.
    pub at: [f32; 3],
    /// Where it takes a player.
    pub to: [f32; 3],
    /// Whether a player standing at the dungeon's boss walks to it, no portal taken.
    #[serde(default)]
    pub by_boss: bool,
    /// Whether a player walks to it from the open air around the dungeon, no portal taken.
    #[serde(default)]
    pub open: bool,
}

/// Result of `world.regen`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldRegenReport {
    /// The world with its new seed.
    pub world: WorldSummary,
    /// Its seed before.
    pub old_seed: u64,
    /// Block edits discarded.
    pub edits_discarded: u64,
    /// Players there sent to load it again.
    pub players: u32,
}

/// [`WorldSummary::protection`] when absent: on, the official state.
fn protection_default() -> bool {
    true
}

/// Result of `subclass.set`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubclassReport {
    /// The account.
    pub account: AccountLabel,
    /// Whether the account's player was in a world and saw the change at once. Otherwise the
    /// player sees it on entering a world.
    pub online: bool,
    /// The class, by its file stem.
    pub class: String,
    /// Its subclass now, by its file stem; none for none.
    pub subclass: Option<String>,
}

/// Result of `progression.show` and `progression.set`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgressionReport {
    /// The account.
    pub account: AccountLabel,
    /// Whether the account's player was in a world and saw the change at once. Otherwise the
    /// player sees it on entering a world.
    pub online: bool,
    /// Its statuses, by system name.
    pub systems: Vec<ProgressionStatusShown>,
}

/// One system's status in a [`ProgressionReport`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgressionStatusShown {
    /// The system, by name (`standard` is the star chart).
    pub system: String,
    /// The upgrades held, its roots among them, in the order taken.
    pub upgrades: Vec<String>,
    /// The nodes unlocked by a request or an admin, in order.
    pub unlocked: Vec<String>,
    /// How many (node, claim) and (upgrade, claim) pairs it paid.
    pub claims_paid: usize,
}

/// Result of `account.privilege`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrivilegeReport {
    /// The account.
    pub account: AccountLabel,
    /// Whether the account's player was in a world and was notified at once. Otherwise the
    /// player is notified on entering a world.
    pub online: bool,
    /// The privilege level now.
    pub privilege: i64,
}

/// Result of `wallet.grant`: what was given or taken, never a balance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WalletReport {
    /// The account.
    pub account: AccountLabel,
    /// Whether the account's player was in a world and saw the change at once. Otherwise the
    /// player sees it on entering a world.
    pub online: bool,
    /// The currency.
    pub currency: crate::CurrencyName,
    /// How much was given, below 0 taken.
    pub amount: i64,
}

/// Result of `store.grant`: the product or named list given, never a balance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreGrantReport {
    /// The account.
    pub account: AccountLabel,
    /// Whether the account's player was in a world and saw the change at once. Otherwise the
    /// player sees it on entering a world.
    pub online: bool,
    /// The product's id, when it was a product.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product: Option<String>,
    /// The named list's id, when it was a named list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entitlement: Option<String>,
}

/// Result of `cornerstone.import`: the revision the file became and what it holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CornerstoneImported {
    /// The account.
    pub account: AccountLabel,
    /// The slot it went into.
    pub slot: u8,
    /// The revision written.
    pub revision: u32,
    /// Its cells, air among them.
    pub cells: u32,
    /// How many cells got a block of a different kind because their own kind has no blocks.
    pub stand_ins: u32,
    /// The largest colour distance (redmean) from a cell's colour to its block's, rounded; 0 when
    /// every cell kept its colour.
    pub farthest_colour: u32,
    /// The objects standing in it.
    pub fixtures: u32,
    /// How many of them took their item from the install, the file naming none.
    pub items_found: u32,
}

/// Result of `mob.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MobList {
    /// Every mob `mob.spawn` takes, by name, in the order `!help` lists them.
    pub mobs: Vec<String>,
    /// Whether trvd has the prefabs to spawn them (from the install); without, every
    /// `mob.spawn` is refused.
    pub available: bool,
    /// Most mobs one `mob.spawn` brings.
    pub spawn_max: u32,
}

/// Result of `mob.spawn` and `mob.titan`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MobSpawnReport {
    /// The account whose player the mobs were spawned next to.
    pub account: AccountLabel,
    /// The world they were spawned in.
    pub world: WorldId,
    /// The mob.
    pub mob: String,
    /// How many were born.
    pub spawned: u32,
    /// How many players of the world were shown them.
    pub shown_to: u32,
}

/// Result of `mob.despawn`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MobDespawnReport {
    /// The account whose world it was.
    pub account: AccountLabel,
    /// How many spawned mobs went.
    pub removed: u32,
}

/// Result of `mob.kill`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MobKillReport {
    /// The account whose kill they were.
    pub account: AccountLabel,
    /// The world.
    pub world: WorldId,
    /// The mobs killed.
    pub killed: Vec<KilledMob>,
}

/// Result of `tower.run`: the run's world and its rooms, first the kit's rooms and then the
/// Pinnacle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TowerRunReport {
    /// The account whose player went in.
    pub account: AccountLabel,
    /// The run's world.
    pub world: WorldId,
    /// The rooms, in the run's order.
    pub rooms: Vec<TowerRoom>,
}

/// A room of a `tower.run`: its plan, and what its walk found (`libretrv_world::pads::RoomCheck`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TowerRoom {
    /// Its kit.
    pub kit: String,
    /// Where its players arrive.
    pub arrival: [f32; 3],
    /// The Cursed Skulls totems of the room: those at its quest spots, then the one at its boss
    /// spot.
    pub totems: Vec<TowerTotem>,
    /// The prefab of the chest a totem's quest leaves at its end.
    pub quest_chest: String,
    /// The room's teleporters, each leading to its partner.
    pub teleporters: Vec<PlannedPortal>,
    /// The portals that appear when the room is cleared.
    pub completions: Vec<PlannedPortal>,
    /// The portal to the next room: its position, its open prefab and its destination (the next
    /// room's arrival point); `None` for the run's last room.
    pub next: Option<PlannedPortal>,
    /// The chest the room's clear leaves: prefab and position.
    pub chest: (String, [f32; 3]),
    /// Why its walk finds it uncompletable; empty when it is not.
    pub why: Vec<String>,
}

/// A totem of a `tower.run` room's Cursed Skulls.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TowerTotem {
    /// Its prefab.
    pub prefab: String,
    /// Its spot's cell.
    pub at: [i32; 3],
    /// Whether it is the boss spot's, whose quest's end clears the room.
    pub boss: bool,
    /// Where its quest's end leaves its rewards.
    pub rewards: [f32; 3],
}

/// A mob `mob.kill` killed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KilledMob {
    /// Its entity.
    pub entity: u64,
    /// Its prefab.
    pub prefab: String,
    /// Whether it was a dungeon's boss.
    pub boss: bool,
    /// Where it fell.
    pub position: [f32; 3],
}

/// Result of `claims.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimsReport {
    /// The account.
    pub account: AccountLabel,
    /// Its claims, oldest first.
    pub claims: Vec<ClaimListed>,
}

/// One claim of `claims.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimListed {
    /// Its template's key, or `ad-hoc`.
    pub key: String,
    /// `unclaimed`, `claimed` or `expired`.
    pub state: String,
    /// Whether its player's window looked at it.
    pub seen: bool,
    /// Whether the window may list it.
    pub shown: bool,
    /// When it was given or claimed, Unix ms.
    pub given_at: i64,
    /// When it expires, Unix ms.
    pub expires_at: Option<i64>,
}

/// Result of `metrics.show`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetricsReport {
    /// The account.
    pub account: AccountLabel,
    /// Its counters that are not 0, by `KPlayerMetric` name.
    pub metrics: BTreeMap<String, i64>,
}

/// Result of `adventures.show`, `adventures.grant` and `adventures.complete`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdventuresReport {
    /// The account.
    pub account: AccountLabel,
    /// Whether its player is in a world, where its adventures are shown live; else the store's.
    pub live: bool,
    /// The adventures it holds, in accept order.
    pub held: Vec<AdventureHeld>,
    /// Its completions, each id and Unix ms.
    pub completed: Vec<(String, i64)>,
    /// The tracked one; empty for none.
    pub tracked: String,
    /// Today's completions by category (0 Events to 11 tiny quests).
    pub today: Vec<i64>,
}

/// An adventure of an [`AdventuresReport`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdventureHeld {
    /// Its id.
    pub id: String,
    /// Its category.
    pub category: i64,
    /// Its objective's type.
    pub kind: String,
    /// Its progress and goal.
    pub progress: i64,
    /// Its goal.
    pub count: i64,
    /// When it ends, Unix ms; none for never.
    pub ends: Option<i64>,
    /// Whether it was completed.
    pub done: bool,
}

/// Result of `goldenthread.show`, `goldenthread.set` and `goldenthread.reset`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoldenThreadReport {
    /// The account.
    pub account: AccountLabel,
    /// Whether its player is in a world, where its thread is shown live; else the store's.
    pub live: bool,
    /// Whether it was given the thread's state yet (at its first join, or by an admin).
    pub given: bool,
    /// The step it holds; none once the thread is done (or before it was given).
    pub held: Option<String>,
    /// The thread's steps it completed.
    pub done: usize,
    /// The thread's steps.
    pub steps: usize,
    /// Whether its tutorial is pending: it has not arrived in the hub through the thread (a new
    /// account before its first hub entry).
    pub tutorial_pending: bool,
}

/// Result of `badges.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BadgesReport {
    /// The account.
    pub account: AccountLabel,
    /// Each badge group, in the install's order.
    pub groups: Vec<BadgeHeld>,
}

/// A badge group of a [`BadgesReport`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BadgeHeld {
    /// Its id: `boxesopened_badge`.
    pub group: String,
    /// The highest rank paid (0 Bronze to 6 Trovium); none for none.
    pub paid: Option<i64>,
    /// Whether a tier paid waits in the Claims window, the bag having been full.
    pub waiting: bool,
    /// The tier due next, its goal and the counter's value; none when every tier is paid.
    pub next: Option<String>,
}

/// Result of `titles.list` and `titles.grant`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TitlesReport {
    /// The account.
    pub account: AccountLabel,
    /// Whether its player is in a world, which was shown the change at once.
    pub online: bool,
    /// The titles it owns, oldest first.
    pub titles: Vec<TitleHeld>,
    /// The name colours it holds, by colour.
    pub colours: Vec<NameColourHeld>,
    /// The name colour it prefers: -1 the default, 0 the staff colour, else 1 to 9.
    pub preferred: i64,
}

/// A title of a [`TitlesReport`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TitleHeld {
    /// Its id in the world's `TitleService`.
    pub title: String,
    /// Where it is worn: `prefix`, `suffix`, `both`; none when it is not.
    pub worn: Option<String>,
    /// Whether its player starred it.
    pub favorite: bool,
    /// Whether its player saw it (no longer new).
    pub seen: bool,
}

/// A name colour of a [`TitlesReport`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NameColourHeld {
    /// Its `KPlayerTitleColorType`, 1 (Loyalty) to 9 (FishyBlue).
    pub colour: i64,
    /// When it expires, Unix ms.
    pub expires_at: i64,
}

/// Result of `boards.show` and `boards.clear`: a leaderboard's rows in one period.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardReport {
    /// The board.
    pub board: i64,
    /// When the period ends, Unix ms; 0 for a board that never resets.
    pub period_ends: i64,
    /// The rows `boards.clear` removed from the store.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<u64>,
    /// Its rows, first first.
    pub rows: Vec<BoardListed>,
}

/// A row of a [`BoardReport`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardListed {
    /// Its shown rank, which equal scores share.
    pub rank: i32,
    /// The account.
    pub account: AccountLabel,
    /// Its score; seconds for a Shadow Tower board.
    pub score: f64,
}

/// Result of `claims.grant`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimGranted {
    /// The account.
    pub account: AccountLabel,
    /// Whether the account's player was in a world and was notified at once.
    pub online: bool,
}

/// Result of `daily.set`: the Star Bar on today.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailyReport {
    /// The account.
    pub account: AccountLabel,
    /// Whether the account's player was in a world and saw the result at once.
    pub online: bool,
    /// Its stars.
    pub stars: u32,
    /// Its fills done today.
    pub fills: u32,
    /// When its game day ends, Unix ms.
    pub day_ends: i64,
    /// Its New Player days unlocked, and claimed, of seven.
    pub login_days: (i64, i64),
}

/// Result of `challenge.show`, `challenge.start` and `challenge.stop`: the hourly challenge now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChallengeReport {
    /// The runs on now, one per challenge with where it runs; empty between runs.
    pub runs: Vec<ChallengeRun>,
    /// Whether they are an admin's `challenge.start`, on in every hub and adventure world.
    pub forced: bool,
    /// Until when an admin's `challenge.stop` keeps the schedule off, Unix ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_until: Option<i64>,
    /// The next scheduled start, Unix ms.
    pub next_start: i64,
    /// The challenges the schedule draws from, in the install's order.
    pub rotation: Vec<String>,
}

/// One run of [`ChallengeReport`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChallengeRun {
    /// The challenge's key.
    pub key: String,
    /// Its start, Unix ms: the run's id.
    pub starts: i64,
    /// Its end, Unix ms.
    pub ends: i64,
    /// Whether it runs in the hub.
    pub hub: bool,
    /// The zone levels of the adventure worlds it runs in, 0 Novice to 15 Uber 12.
    pub zone_levels: Vec<u8>,
}

/// Result of `pvp.open`, and each of `pvp.show`'s: a PvP match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PvpReport {
    /// Its world.
    pub world: WorldId,
    /// Its mode's key.
    pub mode: String,
    /// Its map, the archive file's stem.
    pub map: String,
    /// Where it is: `lobby`, `starting`, `playing`, `over` or `going home`.
    pub phase: String,
    /// The kills that win.
    pub kills: u32,
    /// Its longest play, in seconds.
    pub seconds: u32,
    /// Its players' entities and kills, in the order they came.
    pub players: Vec<PvpPlayer>,
}

/// A player of [`PvpReport`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PvpPlayer {
    /// Its account.
    pub account: AccountId,
    /// Its team, a lone player's own.
    pub team: i64,
    /// Its kills.
    pub kills: u32,
    /// Its deaths.
    pub deaths: u32,
}

/// Result of `tome.set`: the tome bars in this week.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TomeReport {
    /// The account.
    pub account: AccountLabel,
    /// Whether the account's player was in a world and saw the result at once.
    pub online: bool,
    /// The charge of the tome on its bar.
    pub charge: u32,
    /// The auto-use item's charge.
    pub auto: u32,
    /// The tomes asleep until the week's turn.
    pub cooling: Vec<String>,
}

/// Result of `rested.set`: an account's rested pool.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RestedReport {
    /// The account.
    pub account: AccountLabel,
    /// Whether the account's player was in a world and saw the result at once.
    pub online: bool,
    /// The minutes its pool holds: its player's in a world now, else what its next login finds.
    pub minutes: f64,
    /// The Experience Gain it pays now in a world of no paused kind, in percent.
    pub percent: f32,
    /// Whether its player is in a world that pauses it (a hub, a cornerstone, a club world).
    pub paused: bool,
}

/// Result of `garden.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GardenReport {
    /// The account.
    pub account: AccountLabel,
    /// Whether the account's cornerstone is placed in a world. Otherwise the save of the
    /// selected slot is counted.
    pub standing: bool,
    /// The plants, by kind and state, in that order.
    pub plants: Vec<GardenCount>,
}

/// How many plants of one kind and state a garden holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GardenCount {
    /// The plant, or the seed of a sprout.
    pub plant: String,
    /// `sprout`, `grown`, or a garden plant's `growing`, `watered`, `ready` or `withered`.
    pub state: String,
    /// How many.
    pub count: u32,
}

/// One row of `club.list`; also the result of `club.disband`, the club as it was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClubSummary {
    /// Local id.
    pub id: u64,
    /// Its name.
    pub name: String,
    /// Whether it is a vault club (`KClubType` 1), else a club with a world.
    pub vault: bool,
    /// Its members, invites aside.
    pub members: u32,
    /// The players invited and not yet answering.
    pub invites: u32,
    /// Its world.
    pub world: WorldId,
}

/// Result of `gear.restat`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GearRestatReport {
    /// Whether the changes were written; else a dry run.
    pub applied: bool,
    /// The pieces raised, or that would be.
    pub pieces: Vec<RestattedPiece>,
}

/// A stored piece `gear.restat` raised.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RestattedPiece {
    /// Whose storage: `account:<id>`, `chest:<object id>` or `club:<id>` (`club:<id>:officer`).
    pub holder: String,
    /// The container's registry index, for a player's.
    pub container: Option<u32>,
    /// The slot.
    pub slot: u32,
    /// The piece's prefab.
    pub prefab: String,
    /// Its rarity.
    pub rarity: i64,
    /// Each stat it gives, with its amount before and after.
    pub stats: Vec<RestattedStat>,
}

/// One stat of a [`RestattedPiece`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RestattedStat {
    /// The stat.
    pub stat: i64,
    /// Its modifier's operation.
    pub op: i64,
    /// Its amount before.
    pub before: f32,
    /// Its amount after.
    pub after: f32,
}

/// One row of `club.detached`: a disbanded club the store keeps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetachedClub {
    /// Local id.
    pub id: u64,
    /// Its name, free for a new club while it is disbanded.
    pub name: String,
    /// Whether it is a vault club.
    pub vault: bool,
    /// Its world, kept.
    pub world: WorldId,
    /// When it was disbanded.
    pub disbanded_at: Timestamp,
    /// The filled slots of its club chest and officer chest.
    pub chest_slots: u64,
    /// The filled slots of the community chests placed in its world.
    pub placed_slots: u64,
}

/// Result of `club.purge`: what went for good.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PurgedClub {
    /// The club's id.
    pub id: u64,
    /// Its world.
    pub world: WorldId,
    /// The block edit rows of its world.
    pub edits: u64,
    /// The objects placed in its world.
    pub objects: u64,
}

/// Result of `club.show`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClubReport {
    /// The club.
    pub club: ClubSummary,
    /// Its members and invites, by account.
    pub members: Vec<ClubMemberRank>,
    /// Ranks 0 to 8 and what each may do.
    pub ranks: Vec<ClubRankPermissions>,
}

/// A club member's place: its account and its rank, 1 (Invited) to 8 (Master).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClubMemberRank {
    /// The account.
    pub account: AccountId,
    /// `KClubRank`.
    pub rank: u8,
}

/// What a club's rank may do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClubRankPermissions {
    /// `KClubRank`, 0 to 8.
    pub rank: u8,
    /// The club's own name for it, if it gave one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Its `KClubRankPermissions` ids.
    pub permissions: Vec<u8>,
    /// Whether the club changed them from the defaults (data/clubs.yaml).
    pub changed: bool,
}

/// Result of `garden.age`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GardenAged {
    /// The account.
    pub account: AccountLabel,
    /// How many plants its standing garden holds, every one moved back.
    pub plants: u32,
}

/// Result of `crafting.skill`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillSet {
    /// The account.
    pub account: AccountLabel,
    /// Whether the account's player was in a world and was notified at once.
    pub online: bool,
    /// The profession, by the game's name.
    pub profession: String,
    /// Its skill now.
    pub skill: u32,
}

/// One trading post in use, as listed by `trade.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TradePostReport {
    /// The world the trading post is in.
    pub world: WorldId,
    /// The world's name.
    pub world_name: String,
    /// The post's entity.
    pub post: u64,
    /// How many players are listed at it, waiting for a trade.
    pub pending: u32,
    /// Its running trades.
    pub trades: Vec<TradeReport>,
}

/// One running trade at a post.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TradeReport {
    /// Its key in the post's trades.
    pub key: i64,
    /// Its two sides, the one who started it first.
    pub sides: Vec<TradeSideReport>,
    /// Whole seconds since an offer or a state last changed.
    pub idle_s: u64,
}

/// One side of a trade.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TradeSideReport {
    /// The player's account.
    pub account: AccountId,
    /// `offering`, `locked_in` or `accepted`.
    pub state: String,
    /// How many stacks its Escrow holds.
    pub offered: u32,
}

/// One Marketplace listing, of `market.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListingReport {
    /// Its id.
    pub id: String,
    /// The seller's account.
    pub seller: AccountId,
    /// The seller's listing slot.
    pub slot: u32,
    /// The item's prefab.
    pub prefab: String,
    /// How many.
    pub count: u32,
    /// The total price, in flux.
    pub price: i64,
    /// Its state, an open listing past its end shown as expired.
    pub state: ListingStateName,
    /// When it was listed.
    pub listed: Timestamp,
    /// When it ends.
    pub ends: Timestamp,
}

/// Result of `market.cancel`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListingCancelled {
    /// The listing, revoked.
    pub listing: ListingReport,
    /// Whether its seller was in a world and was shown its slots at once.
    pub told: bool,
}

/// Result of `player.where`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerWhereabouts {
    /// The account.
    pub account: AccountLabel,
    /// The world its player is in.
    pub world: WorldId,
    /// The world's name.
    pub world_name: String,
    /// The player's position, in blocks.
    pub position: [f32; 3],
    /// Players in the world, this one included.
    pub players: u32,
    /// Spawned mobs the world keeps.
    pub mobs: u32,
    /// Its moves past its speed in this world (the movement checks, log-only).
    #[serde(default)]
    pub move_strikes: u32,
}

/// Result of `world.place_object`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectPlaced {
    /// The world.
    pub world: WorldSummary,
    /// The object prefab placed.
    pub object: String,
    /// The block cell.
    pub at: [i32; 3],
    /// Quarter turns.
    pub rotation: u8,
    /// The placed object's id in the store.
    pub id: i64,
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
    /// Placed objects discarded; 0 from an older trvd that does not report them.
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

/// A puppet, a player trvd runs itself for tests: the result of `puppet.add`, `puppet.status`,
/// `puppet.act` and `puppet.remove` (as it was last), and one row of `puppet.list`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PuppetStatus {
    /// Puppet id, unique while trvd runs.
    pub id: u32,
    /// The local account it plays.
    pub account: AccountId,
    /// Its entity id in its world.
    pub entity: u64,
    /// The world it is in.
    pub world: WorldId,
    /// Whether the real players of its world see it.
    pub visible: bool,
    /// The puppet's position, in blocks (`[x, y, z]`).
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
    /// Its energy from the last `SetCombatEnergyLocal` it got, if any came.
    #[serde(default)]
    pub energy: Option<i64>,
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
    /// uid of the admin process (from `SO_PEERCRED`), or trvd's own uid for automatic actions.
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

/// Result of `server.net`: the bytes trvd's connections moved on the wire (TCP payload, after
/// deflate and framing), per player and in all, with the budget it warns about.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetReport {
    /// Seconds since trvd started.
    pub uptime_s: u64,
    /// Each player with a connection, its session's bytes (across world changes).
    pub players: Vec<NetPlayer>,
    /// Connections that have not logged in yet.
    pub anonymous: u64,
    /// Every connection's bytes since trvd started ...
    pub total: NetBytes,
    /// ... and bytes a second over the last seconds.
    pub rate: NetBytes,
    /// The UTC day, `YYYY-MM-DD` ...
    pub day: String,
    /// ... and its bytes, restarts included.
    pub today: NetBytes,
    /// `network.budget`, when set.
    pub budget: Option<NetBudget>,
}

/// Bytes both ways, in [`NetReport`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetBytes {
    /// From the clients.
    pub inbound: u64,
    /// To the clients.
    pub outbound: u64,
}

/// One player in [`NetReport`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetPlayer {
    /// Its account.
    pub account: AccountLabel,
    /// The world it is in, if any.
    pub world: Option<String>,
    /// Its connections now (AS, world, map data).
    pub connections: u64,
    /// Its session's bytes.
    pub bytes: NetBytes,
    /// Bytes a second over the last seconds.
    pub rate: NetBytes,
    /// Its world connection's smoothed round trip, in milliseconds, from the kernel's TCP state.
    pub rtt_ms: Option<f64>,
    /// Its variation, in milliseconds.
    pub rttvar_ms: Option<f64>,
    /// The share of what its connections sent that went again, in percent.
    pub retransmit_percent: Option<f64>,
}

/// The budget in [`NetReport`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetBudget {
    /// Its bytes, both ways.
    pub bytes: u64,
    /// `day` or `month`, in UTC.
    pub period: String,
    /// The period's bytes so far, restarts included.
    pub used: u64,
    /// What the period ends at, at this run's average rate in it.
    pub projected: u64,
    /// When the period ends.
    pub ends: Timestamp,
}

/// Result of `server.metrics`: trvd's measurements of its own work, cumulative since it
/// started, so that the figures for a time window are the difference of two readings. Nothing
/// in it names a player.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Metrics {
    /// The store thread: the store jobs, and with the store in memory every world, movement
    /// tick and world job too.
    pub store: StoreMetrics,
    /// The figures for each world thread, of the same kinds as the store thread's. trvd runs
    /// each served world on its own thread when the store is a file.
    #[serde(default)]
    pub threads: Vec<ThreadMetrics>,
    /// Each loaded world, as its thread last copied it.
    pub worlds: Vec<WorldMetrics>,
    /// Columns of ground waiting for trvd's ground threads when read.
    #[serde(default)]
    pub ground_queued: u64,
    /// Map-data pings the clients echoed ...
    pub map_echoes: u64,
    /// ... and the total of their round trips, in nanoseconds.
    pub map_round_trip_ns: u64,
}

/// One world thread, in [`Metrics`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadMetrics {
    /// The worlds it runs, by name: one, or none while its world is being made.
    pub worlds: Vec<String>,
    /// Its numbers as it last copied them.
    pub thread: StoreMetrics,
}

/// The store thread's numbers as it last copied them, at most a second apart. Times are in
/// nanoseconds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreMetrics {
    /// When the copy was made, on the store thread's own monotonic clock since it started: a
    /// rate is a difference over this clock, not over the reader's.
    pub at_ns: u64,
    /// How old the copy was when it was read, in milliseconds; over 2,000, one item holds the
    /// thread.
    pub age_ms: u64,
    /// Items waiting for the thread when it was read.
    pub queue_depth: u64,
    /// Most items waiting at once in the second before the copy.
    pub queue_max: u64,
    /// Movement ticks their connections did not queue, with 32 of theirs waiting, when read.
    pub ticks_dropped: u64,
    /// Action relays their connections did not queue, with 32 of theirs waiting, when read.
    pub relays_dropped: u64,
    /// Each job's time: admin calls, joins, leaves, relays.
    pub job: Histogram,
    /// Each movement tick's time.
    pub tick: Histogram,
    /// Each think's time, every 40 ms: every world's mobs, abilities and outboxes.
    pub think: Histogram,
    /// Each write of the world edits due, every second.
    pub flush: Histogram,
    /// How long each movement tick waited for the thread.
    pub tick_wait: Histogram,
    /// How late each think started.
    pub think_late: Histogram,
    /// Thinks that started over one period (40 ms) late.
    pub think_overruns: u64,
    /// Where the thinks' time went.
    pub think_phases: ThinkPhases,
    /// Job time by the function the job was written in, as Rust names it; the admin methods
    /// written inline in `handle_request` share its label.
    pub jobs: BTreeMap<String, Histogram>,
}

impl StoreMetrics {
    /// The time the thread spent on its items; over [`StoreMetrics::at_ns`], the share of the
    /// wall clock it was busy.
    pub fn busy_ns(&self) -> u64 {
        [&self.job, &self.tick, &self.think, &self.flush]
            .iter()
            .fold(0, |busy, kind| busy.saturating_add(kind.sum))
    }
}

/// A think's phases, in [`StoreMetrics`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThinkPhases {
    /// The players' ability inputs handed to the worlds.
    pub inbox: Histogram,
    /// libretrv-world's tick of every loaded world: mobs, abilities, healing, regrowth.
    pub worlds: Histogram,
    /// The tick's events routed to the players.
    pub route: Histogram,
    /// The players' waiting messages moved into their outboxes.
    pub flush: Histogram,
}

/// One loaded world, in [`Metrics`]: what it holds when copied, and what it counted since it
/// loaded. Times are in nanoseconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldMetrics {
    /// Its unique name.
    pub name: String,
    /// Hub, adventure world, run or lobby.
    pub kind: WorldKind,
    /// The tier of an adventure world made from its tier's recipe.
    pub tier: Option<u8>,
    /// Players in it.
    pub players: u64,
    /// Mobs in it, a dead one until it is removed ...
    pub mobs: u64,
    /// ... and of them the residents awake.
    pub mobs_awake: u64,
    /// libretrv-world's ticks of it, one a think, ...
    pub ticks: u64,
    /// ... and their time.
    pub tick_ns: u64,
    /// Map columns its terrain sent from its memo of encoded columns ...
    pub columns_kept: u64,
    /// ... and those it made and encoded anew, generation included; the hubs share one terrain.
    pub columns_made: u64,
    /// The time those took.
    pub made_ns: u64,
    /// Of those made, the ones trvd's ground threads made ahead of the stream; the others
    /// were made on the world's thread.
    #[serde(default)]
    pub columns_warmed: u64,
    /// What its players were sent.
    pub traffic: WorldTraffic,
    /// Each player's outboxes, in no order.
    pub outboxes: Vec<OutboxRow>,
}

/// What a world's players were sent, those who left included, in [`WorldMetrics`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldTraffic {
    /// To their world connections.
    pub world: OutboxCounts,
    /// To their map-data connections.
    pub map: OutboxCounts,
    /// Movement relays among them: each a frame to one other player's world connection, of a
    /// velocity, a transform or both.
    pub relays: u64,
    /// Map columns streamed to them.
    pub columns: u64,
    /// Times streaming found their map-data outbox too full to send.
    pub held_back: u64,
}

impl WorldTraffic {
    /// Adds `other`'s counts to these.
    pub fn add(&mut self, other: &Self) {
        self.world.add(&other.world);
        self.map.add(&other.map);
        self.relays += other.relays;
        self.columns += other.columns;
        self.held_back += other.held_back;
    }
}

/// What players' outboxes of one connection kind took and did, in [`WorldTraffic`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboxCounts {
    /// Frames the host handed to them, each a delivery: a movement relay, an event, a think's
    /// events or a map column (a lane may join several in one wire frame).
    pub frames: u64,
    /// Their messages' bytes, encoded.
    pub bytes: u64,
    /// Frames that waited in the host's lane: the outbox was over half full.
    pub waited: u64,
    /// Waiting movement relays that a newer one of the same entity replaced.
    pub replaced: u64,
    /// Lossy messages dropped while waiting: the client stopped reading.
    pub dropped: u64,
    /// Connections closed because the client stopped reading.
    pub closed: u64,
}

impl OutboxCounts {
    /// Adds `other`'s counts to these.
    pub fn add(&mut self, other: &Self) {
        self.frames += other.frames;
        self.bytes += other.bytes;
        self.waited += other.waited;
        self.replaced += other.replaced;
        self.dropped += other.dropped;
        self.closed += other.closed;
    }
}

/// One player's outboxes when copied, in [`WorldMetrics`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboxRow {
    /// Its world connection's.
    pub world: Occupancy,
    /// Its map-data connection's; empty for a puppet, which has none.
    pub map: Occupancy,
}

/// What an outbox holds, in [`OutboxRow`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Occupancy {
    /// Frames queued for the connection ...
    pub frames: u64,
    /// ... and their bytes.
    pub bytes: u64,
    /// Messages waiting in the host's lane behind them.
    pub waiting: u64,
}

/// Buckets of a [`Histogram`]: one per value below 8, then 8 per power of two up to 2^63.
const BUCKETS: usize = 8 + 8 * 61;

/// Values counted in log-linear buckets, one per value below 8, then 8 per power of two, so that
/// a bucket is at most 12.5 % wide. Cumulative: a window is [`Histogram::since`] an earlier
/// reading. On the wire the non-empty buckets go as `[bucket, count]` pairs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Histogram {
    /// Values counted.
    pub count: u64,
    /// Their sum.
    pub sum: u64,
    /// The largest; in a difference, the top of its highest bucket.
    pub max: u64,
    /// Counts by bucket, up to the highest one counted.
    #[serde(with = "sparse_buckets")]
    buckets: Vec<u64>,
}

impl Histogram {
    /// Counts `value`.
    pub fn record(&mut self, value: u64) {
        let bucket = bucket_of(value);
        if self.buckets.len() <= bucket {
            self.buckets.resize(bucket + 1, 0);
        }
        self.buckets[bucket] += 1;
        self.count += 1;
        self.sum = self.sum.saturating_add(value);
        self.max = self.max.max(value);
    }

    /// Counts `time` in nanoseconds.
    pub fn record_duration(&mut self, time: std::time::Duration) {
        self.record(u64::try_from(time.as_nanos()).unwrap_or(u64::MAX));
    }

    /// Adds `other`'s counts to these.
    pub fn merge(&mut self, other: &Self) {
        if self.buckets.len() < other.buckets.len() {
            self.buckets.resize(other.buckets.len(), 0);
        }
        for (mine, theirs) in self.buckets.iter_mut().zip(&other.buckets) {
            *mine = mine.saturating_add(*theirs);
        }
        self.count += other.count;
        self.sum = self.sum.saturating_add(other.sum);
        self.max = self.max.max(other.max);
    }

    /// What was counted after the reading `earlier` of the same histogram.
    #[must_use]
    pub fn since(&self, earlier: &Self) -> Self {
        let mut buckets: Vec<u64> = self
            .buckets
            .iter()
            .enumerate()
            .map(|(bucket, count)| {
                count.saturating_sub(earlier.buckets.get(bucket).copied().unwrap_or(0))
            })
            .collect();
        while buckets.last() == Some(&0) {
            buckets.pop();
        }
        Self {
            count: self.count.saturating_sub(earlier.count),
            sum: self.sum.saturating_sub(earlier.sum),
            max: buckets
                .len()
                .checked_sub(1)
                .map_or(0, |top| top_of(top).min(self.max)),
            buckets,
        }
    }

    /// The value `percent` % of the counted values are at or below, as the top of its bucket
    /// (at most [`Histogram::max`]); `None` when nothing was counted.
    pub fn percentile(&self, percent: f64) -> Option<u64> {
        if self.count == 0 {
            return None;
        }
        let rank = ((percent / 100.0 * self.count as f64).ceil() as u64).clamp(1, self.count);
        let mut seen = 0;
        let bucket = self.buckets.iter().position(|count| {
            seen += count;
            seen >= rank
        })?;
        Some(top_of(bucket).min(self.max))
    }
}

/// The bucket of a [`Histogram`] that `value` falls in.
fn bucket_of(value: u64) -> usize {
    if value < 8 {
        return value as usize;
    }
    let power = value.ilog2();
    let step = (value >> (power - 3)) & 7;
    8 * (power as usize - 2) + step as usize
}

/// The largest value of a [`Histogram`]'s `bucket`.
fn top_of(bucket: usize) -> u64 {
    if bucket < 8 {
        return bucket as u64;
    }
    let shift = bucket / 8 - 1;
    let width = 1u64 << shift;
    (8 + bucket as u64 % 8) * width + (width - 1)
}

/// A [`Histogram`]'s buckets as `[bucket, count]` pairs of the non-empty ones.
mod sparse_buckets {
    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(buckets: &[u64], to: S) -> Result<S::Ok, S::Error> {
        to.collect_seq(buckets.iter().enumerate().filter(|(_, count)| **count > 0))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<u64>, D::Error> {
        let mut buckets: Vec<u64> = Vec::new();
        for (bucket, count) in Vec::<(usize, u64)>::deserialize(from)? {
            if bucket >= super::BUCKETS {
                return Err(D::Error::custom("no such histogram bucket"));
            }
            if buckets.len() <= bucket {
                buckets.resize(bucket + 1, 0);
            }
            buckets[bucket] = buckets[bucket].saturating_add(count);
        }
        Ok(buckets)
    }
}

/// One client call kind in trvd's telemetry (`telemetry.report`): what the client sent, how
/// trvd met it and where.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallRow {
    /// The connection: `as`, `world` or `map`.
    pub role: String,
    /// `message`, `inner` (a session-data inner), `event` (a net event) or `rpc` (an item,
    /// effect or behaviour RPC, `<wrapper>/<rpc>`).
    pub kind: String,
    /// The type, event or RPC name.
    pub name: String,
    /// A net event's field 4, an item RPC's component.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub f4: Option<i64>,
    /// The feature area (the telemetry data file's `areas:` and `named_areas:`, else `c<n>`).
    pub area: String,
    /// Whether the client waits for an answer: `answer`, `none` or `unknown`.
    pub expects: String,
    /// Whether the official server answered it (data/telemetry.yaml `officially_answered:`);
    /// set by the report, never stored.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub officially_answered: bool,
    /// Times received.
    pub n: u64,
    /// Of those, by outcome: `handled`, `before_entry`, `ignored:<class>`, `unhandled`,
    /// `undecodable`, `not_served`.
    #[serde(default)]
    pub out: BTreeMap<String, u64>,
    /// First seen.
    pub first: String,
    /// Last seen.
    pub last: String,
    /// Times received by world kind (`hub`, `adventure t3`, ...).
    #[serde(default)]
    pub worlds: BTreeMap<String, u64>,
    /// Field shapes, kinds only and never a value: at most 4.
    #[serde(default)]
    pub shapes: Vec<String>,
    /// Shapes past those 4.
    #[serde(default)]
    pub shapes_more: u64,
    /// Of the `ignored` outcomes, trvd's own reason for each (its log line's words): at
    /// most 8.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub reasons: BTreeMap<String, u64>,
}

/// One request kind the client waits on, in trvd's telemetry: how often and how soon it was
/// answered.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplyRow {
    /// The request: a net event, `<wrapper>/<rpc>` or a message type.
    pub ask: String,
    /// Answered.
    pub answered: u64,
    /// Refused.
    pub refused: u64,
    /// Answered past the row's late bound.
    pub late: u64,
    /// Open past the never bound, or when the connection ended.
    pub never: u64,
    /// Not followed: a connection had too many requests open.
    #[serde(default)]
    pub untracked: u64,
    /// Answer and refusal times in milliseconds.
    pub ms: Histogram,
}

/// One kind of potential issue in trvd's telemetry.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueRow {
    /// The class: `refused/<reason>`, `misuse/<cap>`, `pressure`, `handler_error/<level>`,
    /// `panic`, `undecodable`, `data_miss`, `desync`, `disconnect/<role>`, `crash_risk`,
    /// `slow_think`, `outbox`.
    pub class: String,
    /// What in that class: a refusal's `module::Type::Variant`, a callsite, a count's name.
    pub key: String,
    /// Times counted.
    pub n: u64,
    /// First seen.
    pub first: String,
    /// Last seen.
    pub last: String,
}

/// One use count in trvd's telemetry, summed across players.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageRow {
    /// What is counted: `area`, `ability`, `feed`, `world_entry`, `players`, `ticks`, ...
    pub what: String,
    /// Which one.
    pub key: String,
    /// The world kind it was counted in, where it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub world: Option<String>,
    /// Times counted, summed.
    pub n: u64,
    /// The highest value seen (peak players, the worst thread's think time), never summed.
    #[serde(default)]
    pub peak: u64,
}

/// The summary of a `telemetry.report` window.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelemetrySummary {
    /// trvd runs that wrote into the window.
    pub runs: u64,
    /// Minutes the window's records cover.
    pub minutes: u64,
    /// Records read.
    pub records: u64,
    /// Sessions ended, with their length's 50th and 90th percentile in seconds.
    pub sessions: u64,
    /// See [`TelemetrySummary::sessions`].
    pub session_p50_s: Option<u64>,
    /// See [`TelemetrySummary::sessions`].
    pub session_p90_s: Option<u64>,
    /// The most real players at once in one world, by world kind and tier (two worlds of a kind
    /// are not summed).
    pub peak_players: BTreeMap<String, u64>,
    /// Call kinds trvd left unanswered (no handler, undecodable, not served, read and dropped,
    /// cancelled by default, never answered).
    pub unanswered: u64,
    /// The first 10 of them: those the official server answered, then those the client waits
    /// on, then the rest, the most received first.
    pub top_unanswered: Vec<CallRow>,
    /// The 10 issues counted most.
    pub top_issues: Vec<IssueRow>,
    /// Desyncs: what a client sent that trvd set right or met in another layout, and its
    /// `ResyncRNG` calls ([`IssueRow`] `desync`).
    pub desyncs: u64,
    /// Connections that ended like a crash ([`IssueRow`] `crash_risk` `crash_suspect`).
    pub crash_suspects: u64,
    /// Gaps of a client in its world over `stall_ms` ([`IssueRow`] `crash_risk` `stall`).
    #[serde(default)]
    pub stalls: u64,
    /// The 5 largest frames sent, by the message that made them ([`UsageRow`] `frame_max`,
    /// bytes as its peak).
    #[serde(default)]
    pub largest_frames: Vec<UsageRow>,
    /// The longest lists built for the client ([`UsageRow`] `long_list`, elements as its peak).
    #[serde(default)]
    pub longest_lists: Vec<UsageRow>,
    /// The thinks' 99th percentile, every world thread merged, and the worst thread's, in ns.
    pub think_p99_ns: Option<u64>,
    /// See [`TelemetrySummary::think_p99_ns`].
    pub think_p99_worst_ns: Option<u64>,
}

/// Result of `telemetry.report`: trvd's telemetry summed over a window, from its files and
/// what it counted since it last wrote. Nothing in it names a player, an account or an address.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelemetryReport {
    /// The section asked for.
    pub section: String,
    /// The window asked for (`1h`, `24h`, `7d`, `30d`, `all`).
    pub window: String,
    /// Its start, `None` for `all`.
    pub from: Option<String>,
    /// Its end, now.
    pub to: String,
    /// The window in short.
    pub summary: TelemetrySummary,
    /// Client calls (section `calls`).
    #[serde(default)]
    pub calls: Vec<CallRow>,
    /// Requests the client waits on (section `calls`).
    #[serde(default)]
    pub replies: Vec<ReplyRow>,
    /// Potential issues (section `issues`).
    #[serde(default)]
    pub issues: Vec<IssueRow>,
    /// Bounded samples of the issues, by kind (section `issues`).
    #[serde(default)]
    pub samples: BTreeMap<String, Vec<serde_json::Value>>,
    /// Use counts (section `usage`).
    #[serde(default)]
    pub usage: Vec<UsageRow>,
    /// Histograms by name (section `usage`): `think_ns`, `session_s`, ...
    #[serde(default)]
    pub hist: BTreeMap<String, Histogram>,
    /// With `all`, the calls the client can send that the window never saw (section `calls`).
    #[serde(default)]
    pub unseen: Vec<String>,
    /// Lines of the files that did not read as records.
    #[serde(default)]
    pub skipped_lines: u64,
}

/// One trvd run in a [`TelemetryExport`], by its number and never its tag.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportRun {
    /// 1 for the run that wrote first in the window, then on.
    pub run: u32,
    /// Its first record's start, to the UTC hour.
    pub from: String,
    /// Its last record's end, to the UTC hour.
    pub to: String,
    /// Records it wrote into the window; what it has not written yet is in the counts but not
    /// here.
    pub records: u64,
    /// trvd's version.
    pub trvd: String,
    /// The protocol profile it served.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

/// Result of `telemetry.export`: every section of the telemetry of a window, made to be handed
/// on. Times are cut to the UTC hour (`2026-11-24T10:00Z`), runs are numbered instead of
/// tagged, and nothing in it names a player, an account, a session or an address.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelemetryExport {
    /// `trv-telemetry/1`.
    pub format: String,
    /// The exporting trvd's version.
    pub trvd: String,
    /// The commit it was built from, when its build set `TRVD_COMMIT`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// The schema set its call catalogue names (`exe-103-457`).
    pub schema_set: String,
    /// The protocol profile it serves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// The window (`1h`, `24h`, `7d`, `30d`, `all`).
    pub window: String,
    /// Its start, to the hour; `None` for `all`.
    pub from: Option<String>,
    /// Its end, to the hour.
    pub to: String,
    /// The runs that wrote into it.
    pub runs: Vec<ExportRun>,
    /// The window in short.
    pub summary: TelemetrySummary,
    /// Every client call kind.
    pub calls: Vec<CallRow>,
    /// The requests the client waits on.
    pub replies: Vec<ReplyRow>,
    /// The calls the client can send that the window never saw.
    pub unseen: Vec<String>,
    /// Potential issues.
    pub issues: Vec<IssueRow>,
    /// Bounded samples of the issues, by kind (kinds and milliseconds only).
    pub samples: BTreeMap<String, Vec<serde_json::Value>>,
    /// Use counts.
    pub usage: Vec<UsageRow>,
    /// Histograms by name.
    pub hist: BTreeMap<String, Histogram>,
    /// Lines of the files that did not read as records.
    pub skipped_lines: u64,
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
    fn results_tolerate_missing_optionals() {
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
    fn puppet_status_tolerates_missing() {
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
            energy: None,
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

/// What an admin did to an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SanctionKindName {
    /// Kept from logging in.
    Ban,
    /// Kept from speaking in chat.
    Mute,
    /// Logged off or sent to the hub once.
    Kick,
    /// Kept from trading at a trading post or in the Marketplace.
    Trade,
}

/// One ban, mute, trade block or kick of an account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SanctionInfo {
    /// Its id.
    pub id: u64,
    /// The account.
    pub account: AccountLabel,
    /// Ban, mute, trade block or kick.
    pub kind: SanctionKindName,
    /// The one kind of chat a mute covers; every kind when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<MuteChannelName>,
    /// Why.
    pub reason: String,
    /// When it was made.
    pub created_at: Timestamp,
    /// When it ends; for good when absent (a kick ends when made).
    pub ends_at: Option<Timestamp>,
    /// When an admin lifted it.
    pub lifted_at: Option<Timestamp>,
    /// Whether it holds now.
    pub in_force: bool,
}

/// Result of `account.ban`, `account.mute` and `account.trade_block`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sanctioned {
    /// The ban or mute made.
    pub sanction: SanctionInfo,
    /// Whether the player was online. A banned player was disconnected, and a muted player was
    /// notified.
    pub online: bool,
}

/// Result of `account.unban`, `account.unmute` and `account.trade_unblock`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lifted {
    /// The account.
    pub account: AccountLabel,
    /// The bans or mutes in force that were lifted.
    pub lifted: u32,
}

/// Result of `account.sanctions`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountSanctions {
    /// The account.
    pub account: AccountLabel,
    /// Its bans, mutes and kicks, newest first.
    #[serde(default)]
    pub sanctions: Vec<SanctionInfo>,
    /// Spam reports against it still open.
    pub reports_open: u32,
    /// Spam reports against it in all.
    pub reports_all: u32,
}

/// Result of `session.kick`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kicked {
    /// The account.
    pub account: AccountLabel,
    /// Off or to the hub.
    pub to: KickTo,
    /// The kick's id in the account's history.
    pub sanction: u64,
}

/// One spam report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportInfo {
    /// Its id.
    pub id: u64,
    /// The player who filed it.
    pub reporter: AccountLabel,
    /// The player reported.
    pub reported: AccountLabel,
    /// When it was filed.
    pub created_at: Timestamp,
    /// When an admin resolved it.
    pub resolved_at: Option<Timestamp>,
    /// What came of it.
    pub outcome: Option<String>,
    /// Open reports against the reported player, this one among them while open.
    pub against_open: u32,
}

/// Result of `server.say`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Announced {
    /// Players the line went to.
    pub players: u32,
}

/// A shutdown counting down.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShutdownInfo {
    /// When trvd stops.
    pub at: Timestamp,
    /// Seconds left.
    pub seconds_left: u64,
    /// Whether trvd exits for its service to start it again.
    pub restart: bool,
}

/// Result of `server.state`, `server.lock`, `server.motd` and `server.shutdown`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerState {
    /// Whether logins are kept to staff and chat admins, by `server.lock` or a countdown's last
    /// minute.
    pub locked: bool,
    /// The message of the day.
    pub motd: Option<String>,
    /// The countdown, when one runs.
    pub shutdown: Option<ShutdownInfo>,
    /// Spam reports still open.
    pub open_reports: u32,
    /// The most players logged in at once (`limits.max_players`); `None` without a cap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_players: Option<u32>,
    /// Logins waiting in the login queue for a place under that cap.
    #[serde(default)]
    pub login_queue: u32,
}

/// Result of `account.rename`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Renamed {
    /// The account as it is now: its new name, or none while its player chooses one.
    pub account: AccountLabel,
    /// The sessions logged off for the player to come back under it.
    pub ended: u32,
}

/// Result of `account.reclaim_names`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reclaimed {
    /// The days without a login it took.
    pub days: u32,
    /// Whether the names were freed, or only listed.
    pub applied: bool,
    /// The accounts, by their names before.
    pub accounts: Vec<AccountLabel>,
}

/// Result of `server.backup`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupReport {
    /// The copy's file.
    pub path: String,
    /// Its size in bytes.
    pub bytes: u64,
    /// Copies the folder keeps now, this one among them.
    pub kept: u32,
    /// Older copies removed.
    pub removed: u32,
}

/// Result of `admin.role`: what the connection may do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleInfo {
    /// Every method, or the moderation methods alone.
    pub role: crate::access::Role,
    /// The methods it may call, in [`crate::METHODS`]'s order.
    pub methods: Vec<String>,
}

/// A note on an account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteInfo {
    /// Its id.
    pub id: u64,
    /// Who wrote it: `uid 1000` through the admin socket, `account 3` in chat.
    pub author: String,
    /// What it says.
    pub text: String,
    /// When.
    pub created_at: Timestamp,
}

/// Another account that logged in from an address the account did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AltInfo {
    /// The other account.
    pub account: AccountLabel,
    /// How many addresses the two share.
    pub shared: u32,
    /// Its last login from one of them.
    pub last_seen: Timestamp,
}

/// Result of `account.record`: what moderation knows of an account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountRecord {
    /// The account.
    pub account: AccountLabel,
    /// Its last login.
    pub last_login: Option<Timestamp>,
    /// The world its player is in, when online.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub online_in: Option<String>,
    /// Its bans, mutes, trade blocks and kicks, newest first.
    #[serde(default)]
    pub sanctions: Vec<SanctionInfo>,
    /// Spam reports against it still open.
    pub reports_open: u32,
    /// Spam reports against it in all.
    pub reports_all: u32,
    /// The notes on it, newest first.
    #[serde(default)]
    pub notes: Vec<NoteInfo>,
    /// The accounts that logged in from one of its addresses within the days kept.
    #[serde(default)]
    pub alts: Vec<AltInfo>,
    /// The days a login's address is kept (`admin.address_days`); 0 keeps none.
    pub address_days: u32,
}

/// One address ban.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddressBanInfo {
    /// Its id.
    pub id: u64,
    /// The address, or the network with its prefix.
    pub network: String,
    /// The account it was an address of, when made from one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<AccountLabel>,
    /// Why.
    pub reason: String,
    /// When it was made.
    pub created_at: Timestamp,
    /// When it ends; for good when absent.
    pub ends_at: Option<Timestamp>,
    /// When an admin lifted it.
    pub lifted_at: Option<Timestamp>,
    /// Whether it holds now.
    pub in_force: bool,
}

/// Result of `access.deny`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Denied {
    /// The bans made: one, or one per address of the account.
    pub bans: Vec<AddressBanInfo>,
    /// Players online from a banned address, logged off.
    pub ended: u32,
}

/// Result of `player.command`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandReply {
    /// The account whose player ran it.
    pub account: AccountLabel,
    /// The command's answer, as its chat line reads.
    pub reply: String,
}
