//! The one-time profile import and the admin-only re-import (docs/03-investigation-answers.md §2.7).
//!
//! # State machine
//!
//! ```text
//! never            --stage(first)-->     staged(first)
//! staged(first)    --apply_first-->      imported
//! never            --skip-->             imported          (profile left as it is, normally empty)
//! imported         --arm-->              armed
//! armed            --stage(reimport)-->  staged(reimport)
//! staged(reimport) --apply-->            imported
//! armed            --cancel-->           imported          (staging cleared)
//! staged(reimport) --cancel-->           imported          (staging cleared)
//! ```
//!
//! * `stage(first)`: the relay finished decoding the account's first entrance (troved).
//! * `apply_first`: troved applies the first import automatically: remote-wins with the
//!   cornerstone, into the empty profile. If troved stops between `stage` and `apply_first`, it
//!   applies on the next start or login, since `staged(first)` can only move forward.
//! * `arm`: an admin asks for the account's next login to be relayed and captured again.
//! * `stage(reimport)`: a relayed login of an armed account was decoded (troved).
//! * `apply`: an admin applies the staged rows ([`ApplyOptions`]); with `dry_run` it only
//!   reports and audits.
//! * `cancel`: an admin abandons an armed or staged re-import; staging is cleared.
//! * `skip`: an admin marks an account that was never imported as imported without importing
//!   anything, so its next login is local. It exists for test accounts and for spike S4, where
//!   an account must reach the local hub before the import relay exists. A real import can
//!   follow later through `arm`, `stage(reimport)` and `apply`, under the merge policy below, so
//!   progress made locally in between is kept. The account records a first import
//!   ([`ImportKind::First`]) with no source build; the `import.skip` audit row tells it apart from
//!   a captured one.
//!
//! Every other combination fails with [`StoreError::InvalidTransition`] and changes nothing. Every
//! transition writes an `audit_log` row in the same transaction, with the actor passed in.
//! `stage` replaces any staging rows left for the account.
//!
//! # Who can reach this
//!
//! No game message may lead here. troved calls `stage` only from the relay while it terminates an
//! allow-listed account's first entrance (or a login of an armed account), and `apply_first` only
//! for an account in `staged(first)`; `arm`, `apply` and `cancel` are reachable only from the
//! admin socket (trovectl), and so is `skip`. Enforcing that is the callers' job; as a second line
//! the store rejects `arm`, `apply`, `cancel` and `skip` from any actor other than [`Actor::Admin`]
//! ([`StoreError::AdminRequired`]).
//!
//! # Merge policy
//!
//! * [`ApplyMode::Merge`] (default): for characters, inventory, collections and profile metadata a
//!   staged row replaces the live row only where the live row is absent or not modified locally.
//! * [`ApplyMode::RemoteWins`]: staged rows replace the live rows of those tables, including rows
//!   modified locally.
//! * In both modes live rows absent from staging are kept: local unlocks are never deleted.
//! * Cornerstones are untouched unless the mode is `RemoteWins` and `include_cornerstone` is set;
//!   then the staged cornerstone becomes a new revision of slot 0 and older revisions are kept.
//!   `include_cornerstone` with `Merge` is rejected as contradictory.
//! * Replaced or added rows get `modified_locally = 0`.
//! * A real apply first writes a `profile_snapshots` row with the canonical JSON of the live
//!   profile; the audit row carries its hash (`before_hash`) and the hash after the apply.
//!
//! [`TableCounts`] classifies each staged row: `added` (no live row), `replaced` (live row
//! overwritten, including a locally modified row whose flag a remote-wins apply clears),
//! `kept_local` (local side wins: a locally modified row under merge, or a cornerstone the options
//! leave out) and `unchanged` (identical live row not modified locally).

use std::collections::{HashMap, HashSet};
use std::fmt;

use rusqlite::{Connection, params};
use serde_json::{Value, json};
use tracing::{info, warn};

use crate::Store;
use crate::accounts::{self, Account};
use crate::audit::{self, Actor, AuditRecord};
use crate::cornerstones::{self, StagedCornerstone};
use crate::encoding;
use crate::error::{Result, StoreError};
use crate::ids::AccountId;
use crate::profile::{self, Character, CollectionEntry, InventoryItem, ProfileMeta, Tracked};
use crate::ts::{self, Ts};

/// Audit action of a dry-run apply.
pub const DRY_RUN_ACTION: &str = "import.apply.dry_run";

/// The widest apply: every staged row that differs from the live profile is written. Used by
/// `apply_first` and by the trial apply that `stage` runs.
const REMOTE_WINS_WITH_CORNERSTONE: ApplyOptions = ApplyOptions {
    mode: ApplyMode::RemoteWins,
    include_cornerstone: true,
    dry_run: false,
};

text_enum! {
    /// Whether an import is the account's first one or an admin re-import.
    pub enum ImportKind("import kind") {
        /// Captured from the first entrance and applied automatically.
        First => "first",
        /// Captured after an admin `arm` and applied by an admin.
        Reimport => "reimport",
    }
}

text_enum! {
    /// How staged rows are applied to live rows.
    #[derive(Default)]
    pub enum ApplyMode("apply mode") {
        /// Local modifications win.
        #[default]
        Merge => "merge",
        /// Staged rows win, including over local modifications.
        RemoteWins => "remote-wins",
    }
}

text_enum! {
    /// Profile tables that an import can stage rows for.
    pub enum ProfileTable("profile table") {
        /// `characters`.
        Characters => "characters",
        /// `inventory`.
        Inventory => "inventory",
        /// `collections`.
        Collections => "collections",
        /// `profile_meta`.
        ProfileMeta => "profile_meta",
        /// `cornerstones`.
        Cornerstones => "cornerstones",
    }
}

/// Where an account is in the import state machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ImportState {
    /// Nothing imported yet; the next login is relayed as the first entrance.
    Never,
    /// An admin armed a re-import; the next login is relayed and captured.
    Armed,
    /// Decoded rows wait in `import_staging`.
    Staged(ImportKind),
    /// The profile is local; logins use it without contacting official servers.
    Imported,
}

impl ImportState {
    /// The state reached by `action`, or `None` when the state machine forbids it.
    pub fn transition(self, action: ImportAction) -> Option<ImportState> {
        use ImportKind::{First, Reimport};
        match (self, action) {
            (ImportState::Never, ImportAction::Stage(First)) => Some(ImportState::Staged(First)),
            (ImportState::Staged(First), ImportAction::ApplyFirst) => Some(ImportState::Imported),
            (ImportState::Never, ImportAction::Skip) => Some(ImportState::Imported),
            (ImportState::Imported, ImportAction::Arm) => Some(ImportState::Armed),
            (ImportState::Armed, ImportAction::Stage(Reimport)) => {
                Some(ImportState::Staged(Reimport))
            }
            (ImportState::Staged(Reimport), ImportAction::Apply) => Some(ImportState::Imported),
            (ImportState::Armed | ImportState::Staged(Reimport), ImportAction::Cancel) => {
                Some(ImportState::Imported)
            }
            _ => None,
        }
    }

    /// Whether the account's next login must go through the import relay (first entrance, or an
    /// armed re-import). All other states log in locally.
    pub fn relays_next_login(self) -> bool {
        matches!(self, ImportState::Never | ImportState::Armed)
    }

    /// Value of the `import_state` column.
    fn state_str(self) -> &'static str {
        match self {
            ImportState::Never => "never",
            ImportState::Armed => "armed",
            ImportState::Staged(_) => "staged",
            ImportState::Imported => "imported",
        }
    }

    /// Value of the `staged_kind` column.
    fn staged_kind(self) -> Option<ImportKind> {
        match self {
            ImportState::Staged(kind) => Some(kind),
            _ => None,
        }
    }

    /// Rebuilds the state from the `import_state` and `staged_kind` columns.
    pub(crate) fn from_columns(state: &str, staged_kind: Option<ImportKind>) -> Option<Self> {
        match (state, staged_kind) {
            ("never", None) => Some(ImportState::Never),
            ("armed", None) => Some(ImportState::Armed),
            ("staged", Some(kind)) => Some(ImportState::Staged(kind)),
            ("imported", None) => Some(ImportState::Imported),
            _ => None,
        }
    }
}

impl fmt::Display for ImportState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImportState::Staged(kind) => write!(f, "staged({kind})"),
            other => f.write_str(other.state_str()),
        }
    }
}

/// An action on the import state machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ImportAction {
    /// Store decoded rows in staging.
    Stage(ImportKind),
    /// Apply a first import (automatic, server).
    ApplyFirst,
    /// Arm a re-import (admin).
    Arm,
    /// Apply a staged re-import (admin).
    Apply,
    /// Abandon an armed or staged re-import (admin).
    Cancel,
    /// Mark a never-imported account as imported without importing anything (admin).
    Skip,
}

impl ImportAction {
    /// Every action, for exhaustive checks.
    pub const ALL: [ImportAction; 7] = [
        ImportAction::Stage(ImportKind::First),
        ImportAction::Stage(ImportKind::Reimport),
        ImportAction::ApplyFirst,
        ImportAction::Arm,
        ImportAction::Apply,
        ImportAction::Cancel,
        ImportAction::Skip,
    ];

    /// Action name written to the audit log.
    pub fn audit_action(self) -> &'static str {
        match self {
            ImportAction::Stage(_) => "import.stage",
            ImportAction::ApplyFirst => "import.apply_first",
            ImportAction::Arm => "import.arm",
            ImportAction::Apply => "import.apply",
            ImportAction::Cancel => "import.cancel",
            ImportAction::Skip => "import.skip",
        }
    }

    /// Whether only an admin actor may perform the action.
    pub fn is_admin_only(self) -> bool {
        matches!(
            self,
            ImportAction::Arm | ImportAction::Apply | ImportAction::Cancel | ImportAction::Skip
        )
    }
}

impl fmt::Display for ImportAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImportAction::Stage(kind) => write!(f, "stage({kind})"),
            ImportAction::ApplyFirst => f.write_str("apply_first"),
            ImportAction::Arm => f.write_str("arm"),
            ImportAction::Apply => f.write_str("apply"),
            ImportAction::Cancel => f.write_str("cancel"),
            ImportAction::Skip => f.write_str("skip"),
        }
    }
}

/// Options of an admin apply.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ApplyOptions {
    /// Merge (default) or remote-wins.
    pub mode: ApplyMode,
    /// Also apply a staged cornerstone; only valid with [`ApplyMode::RemoteWins`].
    pub include_cornerstone: bool,
    /// Compute the report without changing anything except appending an audit row.
    pub dry_run: bool,
}

impl fmt::Display for ApplyOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "mode={} include_cornerstone={}",
            self.mode, self.include_cornerstone
        )?;
        if self.dry_run {
            f.write_str(" dry_run")?;
        }
        Ok(())
    }
}

/// Outcome of applying the staged rows of one table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TableCounts {
    /// Staged rows with no live counterpart, now inserted.
    pub added: u32,
    /// Live rows overwritten by staged rows.
    pub replaced: u32,
    /// Staged rows not applied because the local side wins.
    pub kept_local: u32,
    /// Staged rows identical to a live row that is not modified locally.
    pub unchanged: u32,
}

impl TableCounts {
    /// Total number of staged rows considered.
    pub fn total(&self) -> u32 {
        self.added + self.replaced + self.kept_local + self.unchanged
    }

    fn record(&mut self, decision: Decision) {
        match decision {
            Decision::Add => self.added += 1,
            Decision::Replace => self.replaced += 1,
            Decision::KeepLocal => self.kept_local += 1,
            Decision::Unchanged => self.unchanged += 1,
        }
    }
}

impl fmt::Display for TableCounts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "added {}, replaced {}, kept_local {}, unchanged {}",
            self.added, self.replaced, self.kept_local, self.unchanged
        )
    }
}

/// What an apply did (or, for a dry run, would do).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ApplyReport {
    /// Per-table outcome for `characters`.
    pub characters: TableCounts,
    /// Per-table outcome for `inventory`.
    pub inventory: TableCounts,
    /// Per-table outcome for `collections`.
    pub collections: TableCounts,
    /// Per-table outcome for `profile_meta`.
    pub profile_meta: TableCounts,
    /// Per-table outcome for `cornerstones`.
    pub cornerstones: TableCounts,
    /// Revision the staged cornerstone was saved as (for a dry run: would be saved as).
    pub cornerstone_revision: Option<u32>,
    /// Hex SHA-256 of the canonical live profile before the apply.
    pub before_hash: String,
    /// Hex SHA-256 of the canonical live profile after the apply (for a dry run: as it would be).
    pub after_hash: String,
}

impl ApplyReport {
    /// Counts for one table.
    pub fn counts(&self, table: ProfileTable) -> &TableCounts {
        match table {
            ProfileTable::Characters => &self.characters,
            ProfileTable::Inventory => &self.inventory,
            ProfileTable::Collections => &self.collections,
            ProfileTable::ProfileMeta => &self.profile_meta,
            ProfileTable::Cornerstones => &self.cornerstones,
        }
    }

    /// Whether the live profile changed (equivalently, whether any row was added or replaced).
    pub fn changed(&self) -> bool {
        self.before_hash != self.after_hash
    }

    fn counts_mut(&mut self, table: ProfileTable) -> &mut TableCounts {
        match table {
            ProfileTable::Characters => &mut self.characters,
            ProfileTable::Inventory => &mut self.inventory,
            ProfileTable::Collections => &mut self.collections,
            ProfileTable::ProfileMeta => &mut self.profile_meta,
            ProfileTable::Cornerstones => &mut self.cornerstones,
        }
    }
}

impl fmt::Display for ApplyReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut first = true;
        for table in ProfileTable::ALL {
            let counts = self.counts(*table);
            if counts.total() == 0 {
                continue;
            }
            if !first {
                f.write_str("; ")?;
            }
            first = false;
            write!(f, "{table}: {counts}")?;
        }
        if first {
            f.write_str("no rows")?;
        }
        if let Some(revision) = self.cornerstone_revision {
            write!(f, "; cornerstone revision {revision}")?;
        }
        Ok(())
    }
}

/// One decoded profile row waiting in staging.
#[derive(Clone, Debug, PartialEq)]
pub enum StagedRow {
    /// A class's progress.
    Character(Character),
    /// An inventory slot.
    Inventory(InventoryItem),
    /// An unlocked collectible.
    Collection(CollectionEntry),
    /// Account-level profile metadata.
    ProfileMeta(ProfileMeta),
    /// The account's cornerstone.
    Cornerstone(StagedCornerstone),
}

impl StagedRow {
    /// Table the row belongs to.
    pub fn table(&self) -> ProfileTable {
        match self {
            StagedRow::Character(_) => ProfileTable::Characters,
            StagedRow::Inventory(_) => ProfileTable::Inventory,
            StagedRow::Collection(_) => ProfileTable::Collections,
            StagedRow::ProfileMeta(_) => ProfileTable::ProfileMeta,
            StagedRow::Cornerstone(_) => ProfileTable::Cornerstones,
        }
    }

    fn to_value(&self) -> serde_json::Result<Value> {
        match self {
            StagedRow::Character(row) => serde_json::to_value(row),
            StagedRow::Inventory(row) => serde_json::to_value(row),
            StagedRow::Collection(row) => serde_json::to_value(row),
            StagedRow::ProfileMeta(row) => serde_json::to_value(row),
            StagedRow::Cornerstone(row) => serde_json::to_value(row),
        }
    }

    fn from_json(table: ProfileTable, json: &str) -> serde_json::Result<Self> {
        Ok(match table {
            ProfileTable::Characters => StagedRow::Character(serde_json::from_str(json)?),
            ProfileTable::Inventory => StagedRow::Inventory(serde_json::from_str(json)?),
            ProfileTable::Collections => StagedRow::Collection(serde_json::from_str(json)?),
            ProfileTable::ProfileMeta => StagedRow::ProfileMeta(serde_json::from_str(json)?),
            ProfileTable::Cornerstones => StagedRow::Cornerstone(serde_json::from_str(json)?),
        })
    }
}

/// Rejects empty sets, rows that would violate table constraints, and duplicate keys.
fn validate_staging(rows: &[StagedRow]) -> Result<()> {
    let staging_error = |err: StoreError| match err {
        StoreError::InvalidInput(message) => StoreError::InvalidStaging(message),
        other => other,
    };
    if rows.is_empty() {
        return Err(StoreError::InvalidStaging("no rows to stage".into()));
    }
    let mut classes = HashSet::new();
    let mut slots = HashSet::new();
    let mut collectibles = HashSet::new();
    let (mut metas, mut cornerstone_count) = (0, 0);
    for row in rows {
        match row {
            StagedRow::Character(character) => {
                profile::validate_character(character).map_err(staging_error)?;
                if !classes.insert(character.class_id) {
                    return Err(StoreError::InvalidStaging(format!(
                        "class {} staged twice",
                        character.class_id
                    )));
                }
            }
            StagedRow::Inventory(item) => {
                if !slots.insert(item.slot) {
                    return Err(StoreError::InvalidStaging(format!(
                        "inventory slot {} staged twice",
                        item.slot
                    )));
                }
            }
            StagedRow::Collection(entry) => {
                profile::validate_collection(entry).map_err(staging_error)?;
                if !collectibles.insert((entry.kind.as_str(), entry.key.as_str())) {
                    return Err(StoreError::InvalidStaging(format!(
                        "collection {}/{} staged twice",
                        entry.kind, entry.key
                    )));
                }
            }
            StagedRow::ProfileMeta(_) => metas += 1,
            StagedRow::Cornerstone(_) => cornerstone_count += 1,
        }
    }
    if metas > 1 {
        return Err(StoreError::InvalidStaging(
            "more than one profile_meta row".into(),
        ));
    }
    if cornerstone_count > 1 {
        return Err(StoreError::InvalidStaging(
            "more than one cornerstone".into(),
        ));
    }
    Ok(())
}

fn row_json_error(err: serde_json::Error) -> StoreError {
    StoreError::Corrupt(format!("staged row does not serialise: {err}"))
}

/// Reports a failed trial apply of freshly staged rows as [`StoreError::InvalidStaging`] when the
/// rows themselves are at fault: they do not read back from staging, cannot be bound, or break a
/// table constraint. Other errors (I/O, busy) pass through.
fn unappliable(err: StoreError) -> StoreError {
    match err {
        StoreError::Corrupt(message) => StoreError::InvalidStaging(message),
        StoreError::Sqlite(err)
            if err.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) =>
        {
            StoreError::InvalidStaging(format!("staged rows break a table constraint: {err}"))
        }
        StoreError::Sqlite(rusqlite::Error::ToSqlConversionFailure(err)) => {
            StoreError::InvalidStaging(format!("staged row cannot be stored: {err}"))
        }
        other => other,
    }
}

/// Hex SHA-256 over the canonical JSON of the staged rows, independent of their order.
fn staging_digest(rows: &[StagedRow]) -> Result<String> {
    let mut entries = rows
        .iter()
        .map(|row| {
            let value = row.to_value().map_err(row_json_error)?;
            Ok(encoding::canonical_json(
                &json!({ "table": row.table().as_str(), "row": value }),
            ))
        })
        .collect::<Result<Vec<String>>>()?;
    entries.sort();
    Ok(encoding::sha256_hex(
        format!("[{}]", entries.join(",")).as_bytes(),
    ))
}

fn staging_summary(rows: &[StagedRow]) -> String {
    ProfileTable::ALL
        .iter()
        .filter_map(|table| {
            let n = rows.iter().filter(|row| row.table() == *table).count();
            (n > 0).then(|| format!("{table} {n}"))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Staged rows of an account plus the client build they were captured from.
struct Staged {
    rows: Vec<StagedRow>,
    source_build: Option<String>,
}

fn load_staging(conn: &Connection, account: AccountId) -> Result<Staged> {
    let mut stmt = conn.prepare(
        "SELECT id, table_name, row_json, source_build FROM import_staging WHERE account_id = ?1 ORDER BY id",
    )?;
    let raw = stmt
        .query_map([account], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, ProfileTable>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut staged = Staged {
        rows: Vec::with_capacity(raw.len()),
        source_build: None,
    };
    for (id, table, json, source_build) in raw {
        let row = StagedRow::from_json(table, &json).map_err(|err| {
            StoreError::Corrupt(format!("import_staging row {id} ({table}): {err}"))
        })?;
        staged.rows.push(row);
        if staged.source_build.is_none() {
            staged.source_build = source_build;
        }
    }
    Ok(staged)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Decision {
    Add,
    Replace,
    KeepLocal,
    Unchanged,
}

impl Decision {
    fn writes(self) -> bool {
        matches!(self, Decision::Add | Decision::Replace)
    }
}

/// The merge policy for one staged row of a profile table.
fn decide<T: PartialEq>(live: Option<&Tracked<T>>, staged: &T, mode: ApplyMode) -> Decision {
    match live {
        None => Decision::Add,
        Some(live) if live.modified_locally && mode == ApplyMode::Merge => Decision::KeepLocal,
        Some(live) if !live.modified_locally && live.value == *staged => Decision::Unchanged,
        Some(_) => Decision::Replace,
    }
}

/// Applies `rows` to the live profile on `conn` and reports what happened. Writes nothing but
/// profile rows and (when included) a cornerstone revision; the caller owns the transaction.
fn execute(
    conn: &Connection,
    account: AccountId,
    rows: &[StagedRow],
    options: ApplyOptions,
    before_hash: String,
) -> Result<ApplyReport> {
    let live = profile::load(conn, account)?;
    let characters: HashMap<u32, &Tracked<Character>> = live
        .characters
        .iter()
        .map(|row| (row.value.class_id, row))
        .collect();
    let inventory: HashMap<u32, &Tracked<InventoryItem>> = live
        .inventory
        .iter()
        .map(|row| (row.value.slot, row))
        .collect();
    let collections: HashMap<(&str, &str), &Tracked<CollectionEntry>> = live
        .collections
        .iter()
        .map(|row| ((row.value.kind.as_str(), row.value.key.as_str()), row))
        .collect();

    let mut report = ApplyReport {
        before_hash,
        ..ApplyReport::default()
    };
    for row in rows {
        let decision = match row {
            StagedRow::Character(staged) => {
                let decision = decide(
                    characters.get(&staged.class_id).copied(),
                    staged,
                    options.mode,
                );
                if decision.writes() {
                    profile::write_character(conn, account, staged, false)?;
                }
                decision
            }
            StagedRow::Inventory(staged) => {
                let decision = decide(inventory.get(&staged.slot).copied(), staged, options.mode);
                if decision.writes() {
                    profile::write_inventory(conn, account, staged, false)?;
                }
                decision
            }
            StagedRow::Collection(staged) => {
                let key = (staged.kind.as_str(), staged.key.as_str());
                let decision = decide(collections.get(&key).copied(), staged, options.mode);
                if decision.writes() {
                    profile::write_collection(conn, account, staged, false)?;
                }
                decision
            }
            StagedRow::ProfileMeta(staged) => {
                let decision = decide(live.meta.as_ref(), staged, options.mode);
                if decision.writes() {
                    profile::write_meta(conn, account, staged, false)?;
                }
                decision
            }
            StagedRow::Cornerstone(staged) => {
                if options.mode == ApplyMode::RemoteWins && options.include_cornerstone {
                    let decision = match cornerstones::latest(conn, account, Some(0))? {
                        None => Decision::Add,
                        Some(latest)
                            if latest.voxel_blob == staged.voxel_blob
                                && latest.fixtures == staged.fixtures =>
                        {
                            Decision::Unchanged
                        }
                        Some(_) => Decision::Replace,
                    };
                    if decision.writes() {
                        let revision = cornerstones::insert_revision(
                            conn,
                            account,
                            0,
                            &staged.voxel_blob,
                            staged.fixtures.as_ref(),
                            None,
                        )?;
                        report.cornerstone_revision = Some(revision);
                    }
                    decision
                } else {
                    Decision::KeepLocal
                }
            }
        };
        report.counts_mut(row.table()).record(decision);
    }
    report.after_hash = profile::hash(conn, account)?;
    Ok(report)
}

fn require_admin(actor: Actor, action: ImportAction) -> Result<()> {
    if action.is_admin_only() && !actor.is_admin() {
        Err(StoreError::AdminRequired { action, actor })
    } else {
        Ok(())
    }
}

fn check_transition(account: &Account, action: ImportAction) -> Result<ImportState> {
    account
        .import_state
        .transition(action)
        .ok_or(StoreError::InvalidTransition {
            account: account.id,
            from: account.import_state,
            action,
        })
}

fn set_state(conn: &Connection, account: AccountId, state: ImportState) -> Result<()> {
    conn.execute(
        "UPDATE accounts SET import_state = ?2, staged_kind = ?3 WHERE id = ?1",
        params![account, state.state_str(), state.staged_kind()],
    )?;
    Ok(())
}

/// Import operations; obtained from [`Store::import`]. See the module docs for the state machine
/// and the merge policy.
pub struct Import<'s> {
    pub(crate) store: &'s mut Store,
}

impl Import<'_> {
    /// Replaces the account's staging with `rows` decoded by the relay and moves it to
    /// `staged(kind)`: `kind` must be [`ImportKind::First`] for an account in `never` and
    /// [`ImportKind::Reimport`] for an armed one. Returns the number of rows staged.
    ///
    /// The set must be non-empty, satisfy the table constraints and hold each key once (at most
    /// one profile_meta row and one cornerstone). Before the state moves, the rows are read back
    /// from staging and applied (remote-wins with the cornerstone) in a savepoint that is rolled
    /// back, so a later apply cannot fail on data; `staged(first)` has no other exit. The audit
    /// row's `after_hash` is the order-independent digest of the staged rows.
    pub fn stage(
        &mut self,
        actor: Actor,
        account: AccountId,
        kind: ImportKind,
        source_build: Option<&str>,
        rows: &[StagedRow],
    ) -> Result<usize> {
        let action = ImportAction::Stage(kind);
        validate_staging(rows)?;
        let encoded = rows
            .iter()
            .map(|row| {
                let json = row.to_value().map_err(row_json_error)?.to_string();
                Ok((row.table(), json))
            })
            .collect::<Result<Vec<_>>>()?;
        let digest = staging_digest(rows)?;

        let mut tx = self.store.conn.transaction()?;
        let current = accounts::load(&tx, account)?;
        let next = check_transition(&current, action)?;
        tx.execute(
            "DELETE FROM import_staging WHERE account_id = ?1",
            [account],
        )?;
        {
            let captured_at = Ts(ts::now());
            let mut insert = tx.prepare(
                "INSERT INTO import_staging (account_id, table_name, row_json, captured_at, source_build)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for (table, json) in &encoded {
                insert.execute(params![account, table, json, captured_at, source_build])?;
            }
        }
        let stored = load_staging(&tx, account).map_err(unappliable)?;
        {
            let trial = tx.savepoint()?;
            execute(
                &trial,
                account,
                &stored.rows,
                REMOTE_WINS_WITH_CORNERSTONE,
                String::new(),
            )
            .map_err(unappliable)?;
            trial.finish()?;
        }
        set_state(&tx, account, next)?;
        let note = format!(
            "{} -> {next}; {} row(s): {}; build {}",
            current.import_state,
            rows.len(),
            staging_summary(rows),
            source_build.unwrap_or("unknown"),
        );
        audit::append(
            &tx,
            actor,
            &AuditRecord {
                action: action.audit_action(),
                target: Some(&account.audit_target()),
                after_hash: Some(&digest),
                note: Some(&note),
                ..AuditRecord::default()
            },
        )?;
        tx.commit()?;
        info!(account = %account, from = %current.import_state, to = %next, rows = rows.len(), %actor, "import staged");
        Ok(rows.len())
    }

    /// Applies a staged first import (`staged(first)` → `imported`): remote-wins including the
    /// cornerstone, into what is normally an empty profile. Called by troved, automatically.
    pub fn apply_first(&mut self, actor: Actor, account: AccountId) -> Result<ApplyReport> {
        self.apply_staged(
            actor,
            account,
            ImportAction::ApplyFirst,
            REMOTE_WINS_WITH_CORNERSTONE,
        )
    }

    /// Arms a re-import (`imported` → `armed`): the account's next login is relayed and its
    /// decoded profile lands in staging only. Admin-only.
    pub fn arm(&mut self, actor: Actor, account: AccountId) -> Result<()> {
        self.simple_transition(actor, account, ImportAction::Arm)
    }

    /// Applies a staged re-import (`staged(reimport)` → `imported`) with the given options; with
    /// `dry_run` the state, staging and profile are left untouched and only an
    /// [`DRY_RUN_ACTION`] audit row is written. Admin-only.
    pub fn apply(
        &mut self,
        actor: Actor,
        account: AccountId,
        options: ApplyOptions,
    ) -> Result<ApplyReport> {
        require_admin(actor, ImportAction::Apply)?;
        if options.include_cornerstone && options.mode != ApplyMode::RemoteWins {
            return Err(StoreError::InvalidInput(
                "include_cornerstone requires mode remote-wins; merge never touches cornerstones"
                    .into(),
            ));
        }
        self.apply_staged(actor, account, ImportAction::Apply, options)
    }

    /// Abandons an armed or staged re-import (→ `imported`) and clears staging. Admin-only.
    pub fn cancel(&mut self, actor: Actor, account: AccountId) -> Result<()> {
        self.simple_transition(actor, account, ImportAction::Cancel)
    }

    /// Skips the first-entrance import (`never` → `imported`) without importing anything: the
    /// account's next login is local, with whatever profile rows it has locally (normally
    /// none). For test accounts and for spike S4, where an account must reach the local hub
    /// before the import relay exists; a real import can follow through [`Import::arm`] and
    /// [`Import::apply`] under the merge policy.
    ///
    /// The account records a first import ([`ImportKind::First`], applied now, no source
    /// build). Staging rows left over from an interrupted capture are discarded. The audit row
    /// (`import.skip`) carries the hash of the live profile as `after_hash`. Admin-only.
    pub fn skip(&mut self, actor: Actor, account: AccountId) -> Result<()> {
        require_admin(actor, ImportAction::Skip)?;
        let tx = self.store.conn.transaction()?;
        let current = accounts::load(&tx, account)?;
        let next = check_transition(&current, ImportAction::Skip)?;
        let discarded = tx.execute(
            "DELETE FROM import_staging WHERE account_id = ?1",
            [account],
        )?;
        let live = profile::load(&tx, account)?;
        let live_rows = live.characters.len()
            + live.inventory.len()
            + live.collections.len()
            + usize::from(live.meta.is_some());
        let profile_hash = profile::hash(&tx, account)?;
        tx.execute(
            "UPDATE accounts SET import_state = ?2, staged_kind = NULL, import_kind = ?3, imported_at = ?4,
                 imported_from_build = NULL
             WHERE id = ?1",
            params![account, next.state_str(), ImportKind::First, Ts(ts::now())],
        )?;
        let mut note = format!(
            "{} -> {next}; first-entrance import skipped, ",
            current.import_state
        );
        if live_rows == 0 {
            note.push_str("profile left empty");
        } else {
            note.push_str(&format!("{live_rows} local profile row(s) kept"));
        }
        if discarded > 0 {
            note.push_str(&format!("; {discarded} staged row(s) discarded"));
        }
        audit::append(
            &tx,
            actor,
            &AuditRecord {
                action: ImportAction::Skip.audit_action(),
                target: Some(&account.audit_target()),
                after_hash: Some(&profile_hash),
                note: Some(&note),
                ..AuditRecord::default()
            },
        )?;
        tx.commit()?;
        info!(account = %account, from = %current.import_state, to = %next, %actor, "import skipped");
        Ok(())
    }

    /// The rows currently staged for an account, in staging order.
    pub fn staged(&self, account: AccountId) -> Result<Vec<StagedRow>> {
        Ok(load_staging(&self.store.conn, account)?.rows)
    }

    fn simple_transition(
        &mut self,
        actor: Actor,
        account: AccountId,
        action: ImportAction,
    ) -> Result<()> {
        require_admin(actor, action)?;
        let tx = self.store.conn.transaction()?;
        let current = accounts::load(&tx, account)?;
        let next = check_transition(&current, action)?;
        let discarded = tx.execute(
            "DELETE FROM import_staging WHERE account_id = ?1",
            [account],
        )?;
        set_state(&tx, account, next)?;
        let note = match action {
            ImportAction::Arm => format!(
                "{} -> {next}; next login is relayed and staged",
                current.import_state
            ),
            _ => format!(
                "{} -> {next}; {discarded} staged row(s) discarded",
                current.import_state
            ),
        };
        audit::append(
            &tx,
            actor,
            &AuditRecord {
                action: action.audit_action(),
                target: Some(&account.audit_target()),
                note: Some(&note),
                ..AuditRecord::default()
            },
        )?;
        tx.commit()?;
        info!(account = %account, from = %current.import_state, to = %next, %actor, "import {action}");
        Ok(())
    }

    fn apply_staged(
        &mut self,
        actor: Actor,
        account: AccountId,
        action: ImportAction,
        options: ApplyOptions,
    ) -> Result<ApplyReport> {
        let mut tx = self.store.conn.transaction()?;
        let current = accounts::load(&tx, account)?;
        let next = check_transition(&current, action)?;
        let staged = load_staging(&tx, account)?;
        if staged.rows.is_empty() {
            return Err(StoreError::InvalidStaging("no staged rows to apply".into()));
        }
        let before_json = profile::canonical_json(&tx, account)?;
        let before_hash = encoding::sha256_hex(before_json.as_bytes());
        let target = account.audit_target();

        if options.dry_run {
            // Run the real apply inside a savepoint and roll it back, so the report is exactly what
            // the real apply would produce; only the audit row below survives.
            let savepoint = tx.savepoint()?;
            let report = execute(&savepoint, account, &staged.rows, options, before_hash)?;
            savepoint.finish()?;
            let note = format!("{} (unchanged); {options}; {report}", current.import_state);
            audit::append(
                &tx,
                actor,
                &AuditRecord {
                    action: DRY_RUN_ACTION,
                    target: Some(&target),
                    before_hash: Some(&report.before_hash),
                    after_hash: Some(&report.after_hash),
                    note: Some(&note),
                },
            )?;
            tx.commit()?;
            info!(account = %account, %actor, %report, "import apply dry run");
            return Ok(report);
        }

        if action == ImportAction::ApplyFirst && !profile::load(&tx, account)?.is_empty() {
            warn!(account = %account, "first import applied over existing local profile rows; they were snapshotted");
        }
        let reason = format!("before {}", action.audit_action());
        let snapshot = profile::insert_snapshot(&tx, account, &reason, &before_json)?;
        let report = execute(&tx, account, &staged.rows, options, before_hash)?;
        tx.execute(
            "DELETE FROM import_staging WHERE account_id = ?1",
            [account],
        )?;
        let kind = if action == ImportAction::ApplyFirst {
            ImportKind::First
        } else {
            ImportKind::Reimport
        };
        tx.execute(
            "UPDATE accounts SET import_state = ?2, staged_kind = NULL, import_kind = ?3, imported_at = ?4,
                 imported_from_build = ?5
             WHERE id = ?1",
            params![account, next.state_str(), kind, Ts(ts::now()), staged.source_build],
        )?;
        let note = format!(
            "{} -> {next}; {options}; snapshot {snapshot}; {report}",
            current.import_state
        );
        audit::append(
            &tx,
            actor,
            &AuditRecord {
                action: action.audit_action(),
                target: Some(&target),
                before_hash: Some(&report.before_hash),
                after_hash: Some(&report.after_hash),
                note: Some(&note),
            },
        )?;
        tx.commit()?;
        info!(account = %account, from = %current.import_state, to = %next, %actor, %report, "import applied");
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATES: [ImportState; 5] = [
        ImportState::Never,
        ImportState::Staged(ImportKind::First),
        ImportState::Imported,
        ImportState::Armed,
        ImportState::Staged(ImportKind::Reimport),
    ];

    #[test]
    fn transition_table_has_exactly_the_documented_edges() {
        let allowed: Vec<(ImportState, ImportAction, ImportState)> = STATES
            .iter()
            .flat_map(|from| {
                ImportAction::ALL.iter().filter_map(move |action| {
                    from.transition(*action).map(|to| (*from, *action, to))
                })
            })
            .collect();
        assert_eq!(
            allowed,
            [
                (
                    ImportState::Never,
                    ImportAction::Stage(ImportKind::First),
                    ImportState::Staged(ImportKind::First)
                ),
                (
                    ImportState::Never,
                    ImportAction::Skip,
                    ImportState::Imported
                ),
                (
                    ImportState::Staged(ImportKind::First),
                    ImportAction::ApplyFirst,
                    ImportState::Imported
                ),
                (ImportState::Imported, ImportAction::Arm, ImportState::Armed),
                (
                    ImportState::Armed,
                    ImportAction::Stage(ImportKind::Reimport),
                    ImportState::Staged(ImportKind::Reimport)
                ),
                (
                    ImportState::Armed,
                    ImportAction::Cancel,
                    ImportState::Imported
                ),
                (
                    ImportState::Staged(ImportKind::Reimport),
                    ImportAction::Apply,
                    ImportState::Imported
                ),
                (
                    ImportState::Staged(ImportKind::Reimport),
                    ImportAction::Cancel,
                    ImportState::Imported
                ),
            ]
        );
    }

    #[test]
    fn columns_round_trip() {
        for state in STATES {
            assert_eq!(
                ImportState::from_columns(state.state_str(), state.staged_kind()),
                Some(state)
            );
        }
        assert_eq!(ImportState::from_columns("staged", None), None);
        assert_eq!(
            ImportState::from_columns("armed", Some(ImportKind::First)),
            None
        );
    }

    #[test]
    fn only_never_and_armed_relay_the_next_login() {
        let relayed: Vec<_> = STATES
            .into_iter()
            .filter(|s| s.relays_next_login())
            .collect();
        assert_eq!(relayed, [ImportState::Never, ImportState::Armed]);
    }

    #[test]
    fn decide_follows_the_merge_policy() {
        let live = |value: u32, modified_locally| Tracked {
            value,
            modified_locally,
        };
        use ApplyMode::{Merge, RemoteWins};
        use Decision::*;
        let cases = [
            (None, 1, Merge, Add),
            (None, 1, RemoteWins, Add),
            (Some(live(1, false)), 1, Merge, Unchanged),
            (Some(live(1, false)), 1, RemoteWins, Unchanged),
            (Some(live(1, false)), 2, Merge, Replace),
            (Some(live(1, false)), 2, RemoteWins, Replace),
            (Some(live(1, true)), 2, Merge, KeepLocal),
            (Some(live(1, true)), 1, Merge, KeepLocal),
            (Some(live(1, true)), 2, RemoteWins, Replace),
            (Some(live(1, true)), 1, RemoteWins, Replace),
        ];
        for (live, staged, mode, expected) in cases {
            assert_eq!(
                decide(live.as_ref(), &staged, mode),
                expected,
                "{live:?} {staged} {mode}"
            );
        }
    }

    #[test]
    fn apply_mode_parses_cli_spelling() {
        assert_eq!("merge".parse::<ApplyMode>(), Ok(ApplyMode::Merge));
        assert_eq!(
            "remote-wins".parse::<ApplyMode>(),
            Ok(ApplyMode::RemoteWins)
        );
        assert!("remote_wins".parse::<ApplyMode>().is_err());
        assert_eq!(ApplyMode::default(), ApplyMode::Merge);
    }

    #[test]
    fn staging_validation_rejects_duplicates_and_bad_rows() {
        let character = |class_id, xp| {
            StagedRow::Character(Character {
                class_id,
                level: 1,
                xp,
                prestige: 0,
                gear: None,
            })
        };
        let meta = || StagedRow::ProfileMeta(ProfileMeta::default());
        let cornerstone = || {
            StagedRow::Cornerstone(StagedCornerstone {
                voxel_blob: vec![1],
                fixtures: None,
            })
        };
        let collection = |key: &str| {
            StagedRow::Collection(CollectionEntry {
                kind: "mount".into(),
                key: key.into(),
                unlocked_at: None,
            })
        };

        assert!(
            validate_staging(&[character(1, 0), meta(), cornerstone(), collection("a")]).is_ok()
        );
        for bad in [
            vec![],
            vec![character(1, 0), character(1, 5)],
            vec![character(1, -1)],
            vec![meta(), meta()],
            vec![cornerstone(), cornerstone()],
            vec![collection("a"), collection("a")],
            vec![collection("")],
            vec![
                StagedRow::Inventory(InventoryItem {
                    slot: 3,
                    item_blob: None,
                }),
                StagedRow::Inventory(InventoryItem {
                    slot: 3,
                    item_blob: Some(vec![1]),
                }),
            ],
        ] {
            assert!(
                matches!(validate_staging(&bad), Err(StoreError::InvalidStaging(_))),
                "{bad:?} should be rejected"
            );
        }
    }

    #[test]
    fn staged_rows_round_trip_through_json() {
        let rows = [
            StagedRow::Character(Character {
                class_id: 7,
                level: 30,
                xp: 123_456,
                prestige: 2,
                gear: Some(json!({"hat": [1, 2]})),
            }),
            StagedRow::Inventory(InventoryItem {
                slot: 4,
                item_blob: Some(vec![0, 255, 16]),
            }),
            StagedRow::Inventory(InventoryItem {
                slot: 5,
                item_blob: None,
            }),
            StagedRow::Collection(CollectionEntry {
                kind: "mount".into(),
                key: "m-1".into(),
                unlocked_at: Some(ts::now()),
            }),
            StagedRow::ProfileMeta(ProfileMeta {
                active_class_id: Some(7),
                extra: None,
            }),
            StagedRow::Cornerstone(StagedCornerstone {
                voxel_blob: vec![9; 10],
                fixtures: Some(json!([])),
            }),
        ];
        for row in rows {
            let json = row.to_value().unwrap().to_string();
            assert_eq!(StagedRow::from_json(row.table(), &json).unwrap(), row);
        }
    }

    #[test]
    fn stage_replaces_leftover_staging_rows() {
        let mut store = Store::open_in_memory().unwrap();
        let account = store
            .accounts()
            .allow(Actor::Admin { uid: 1, pid: 1 }, "1234567890", None)
            .unwrap()
            .id;
        store
            .conn
            .execute(
                "INSERT INTO import_staging (account_id, table_name, row_json, captured_at)
                 VALUES (?1, 'profile_meta', '{\"active_class_id\":9,\"extra\":null}', '2026-01-01T00:00:00.000000Z')",
                [account],
            )
            .unwrap();
        assert_eq!(store.import().staged(account).unwrap().len(), 1);

        let rows = [StagedRow::ProfileMeta(ProfileMeta {
            active_class_id: Some(1),
            extra: None,
        })];
        store
            .import()
            .stage(
                Actor::server(),
                account,
                ImportKind::First,
                Some("b1"),
                &rows,
            )
            .unwrap();
        assert_eq!(store.import().staged(account).unwrap(), rows);
    }

    #[test]
    fn corrupt_staging_is_reported_not_applied() {
        let mut store = Store::open_in_memory().unwrap();
        let account = store
            .accounts()
            .allow(Actor::Admin { uid: 1, pid: 1 }, "1234567890", None)
            .unwrap()
            .id;
        let rows = [StagedRow::ProfileMeta(ProfileMeta {
            active_class_id: Some(1),
            extra: None,
        })];
        store
            .import()
            .stage(Actor::server(), account, ImportKind::First, None, &rows)
            .unwrap();
        store
            .conn
            .execute(
                "UPDATE import_staging SET row_json = '{\"active_class_id\":\"x\"}'",
                [],
            )
            .unwrap();
        let err = store
            .import()
            .apply_first(Actor::server(), account)
            .unwrap_err();
        assert!(matches!(err, StoreError::Corrupt(_)), "{err:?}");
        let state = store.accounts().get(account).unwrap().unwrap().import_state;
        assert_eq!(state, ImportState::Staged(ImportKind::First));
    }

    #[test]
    fn stage_refuses_rows_a_table_constraint_rejects_and_changes_nothing() {
        let mut store = Store::open_in_memory().unwrap();
        let account = store
            .accounts()
            .allow(Actor::Admin { uid: 1, pid: 1 }, "1234567890", None)
            .unwrap()
            .id;
        // Stands in for a constraint that validate_staging does not mirror.
        store
            .conn
            .execute_batch(
                "CREATE TEMP TRIGGER level_cap BEFORE INSERT ON main.characters WHEN NEW.level > 100
                 BEGIN SELECT RAISE(ABORT, 'level above cap'); END;",
            )
            .unwrap();
        let rows = |level| {
            [
                StagedRow::Character(Character {
                    class_id: 1,
                    level,
                    xp: 0,
                    prestige: 0,
                    gear: None,
                }),
                StagedRow::Cornerstone(StagedCornerstone {
                    voxel_blob: vec![1, 2, 3],
                    fixtures: None,
                }),
            ]
        };

        let err = store
            .import()
            .stage(
                Actor::server(),
                account,
                ImportKind::First,
                None,
                &rows(101),
            )
            .unwrap_err();
        assert!(
            matches!(&err, StoreError::InvalidStaging(message) if message.contains("level above cap")),
            "{err:?}"
        );
        let current = store.accounts().get(account).unwrap().unwrap();
        assert_eq!(current.import_state, ImportState::Never);
        assert!(store.import().staged(account).unwrap().is_empty());
        assert!(store.audit().tail(10, Some("import.")).unwrap().is_empty());

        // An acceptable set stages; its trial apply leaves no trace in the live profile.
        store
            .import()
            .stage(
                Actor::server(),
                account,
                ImportKind::First,
                None,
                &rows(100),
            )
            .unwrap();
        assert!(profile::load(&store.conn, account).unwrap().is_empty());
        assert_eq!(
            cornerstones::latest(&store.conn, account, None).unwrap(),
            None
        );
        let report = store
            .import()
            .apply_first(Actor::server(), account)
            .unwrap();
        assert_eq!(report.characters.added, 1);
        assert_eq!(report.cornerstone_revision, Some(1));
    }

    #[test]
    fn unappliable_blames_the_rows_only_for_data_errors() {
        assert!(matches!(
            unappliable(StoreError::Corrupt("row 1".into())),
            StoreError::InvalidStaging(_)
        ));
        let busy = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
            None,
        );
        assert!(matches!(
            unappliable(StoreError::Sqlite(busy)),
            StoreError::Sqlite(_)
        ));
        let check = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CONSTRAINT_CHECK),
            Some("CHECK constraint failed".into()),
        );
        assert!(matches!(
            unappliable(StoreError::Sqlite(check)),
            StoreError::InvalidStaging(_)
        ));
    }

    #[test]
    fn staging_digest_ignores_row_order() {
        let a = StagedRow::ProfileMeta(ProfileMeta {
            active_class_id: Some(1),
            extra: None,
        });
        let b = StagedRow::Inventory(InventoryItem {
            slot: 1,
            item_blob: Some(vec![1]),
        });
        assert_eq!(
            staging_digest(&[a.clone(), b.clone()]).unwrap(),
            staging_digest(&[b, a]).unwrap()
        );
    }
}
