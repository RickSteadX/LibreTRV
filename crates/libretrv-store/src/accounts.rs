//! Accounts and the allow-list.
//!
//! An account is keyed by the Glyph account id taken from the login ticket. That id is treated as
//! sensitive: it is stored (the login path must look accounts up by it) but it never appears in
//! `Display`/`Debug` output, error messages, audit rows or logs at info level and above. Everything
//! else names accounts by their local [`AccountId`] or by [`mask_glyph_id`].

use std::fmt;

use rusqlite::{Connection, OptionalExtension, params};
use time::OffsetDateTime;
use tracing::{debug, info};

use crate::Store;
use crate::audit::{self, Actor};
use crate::error::{Result, StoreError};
use crate::ids::AccountId;
use crate::import::{ImportKind, ImportState};
use crate::ts::{self, Ts};

/// Longest Glyph account id accepted by [`Accounts::allow`].
const MAX_GLYPH_ID_LEN: usize = 256;

/// Longest display name accepted by [`Accounts::allow`].
const MAX_DISPLAY_NAME_LEN: usize = 64;

/// An allow-listed (or formerly allow-listed) player account.
#[derive(Clone, PartialEq, Eq)]
pub struct Account {
    /// Local id; safe to log.
    pub id: AccountId,
    glyph_account_id: String,
    /// Display name chosen by the admin (an in-game name, never an email; it is displayed).
    pub display_name: Option<String>,
    /// Whether the account may log in; `deny` clears it, `allow` sets it again.
    pub allowed: bool,
    /// Where the account is in the import state machine (see [`crate::import`]).
    pub import_state: ImportState,
    /// Kind of the last applied import; `None` until the first import has been applied.
    pub import_kind: Option<ImportKind>,
    /// When the last import was applied.
    pub imported_at: Option<OffsetDateTime>,
    /// Client build the last applied import was captured from, when known.
    pub imported_from_build: Option<String>,
    /// When the account was first allow-listed.
    pub created_at: OffsetDateTime,
}

impl Account {
    /// The full Glyph account id. Sensitive: use it for lookups and comparisons only, never for
    /// logs, audit notes or anything displayed; use [`Account::masked_glyph_id`] there.
    pub fn glyph_account_id(&self) -> &str {
        &self.glyph_account_id
    }

    /// The Glyph account id with all but its last few characters hidden, e.g. `***4821`.
    pub fn masked_glyph_id(&self) -> String {
        mask_glyph_id(&self.glyph_account_id)
    }
}

/// Masks a Glyph account id for display: `***` followed by at most the last four characters,
/// and never more than half of the id.
pub fn mask_glyph_id(glyph_account_id: &str) -> String {
    let chars: Vec<char> = glyph_account_id.chars().collect();
    let shown = (chars.len() / 2).min(4);
    let tail: String = chars[chars.len() - shown..].iter().collect();
    format!("***{tail}")
}

impl fmt::Display for Account {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "account {} ({})", self.id, self.masked_glyph_id())?;
        if let Some(name) = &self.display_name {
            write!(f, " {name:?}")?;
        }
        if !self.allowed {
            f.write_str(" [denied]")?;
        }
        Ok(())
    }
}

impl fmt::Debug for Account {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Account")
            .field("id", &self.id)
            .field("glyph_account_id", &self.masked_glyph_id())
            .field("display_name", &self.display_name)
            .field("allowed", &self.allowed)
            .field("import_state", &self.import_state)
            .field("import_kind", &self.import_kind)
            .field("imported_at", &self.imported_at)
            .field("imported_from_build", &self.imported_from_build)
            .field("created_at", &self.created_at)
            .finish()
    }
}

const ACCOUNT_COLUMNS: &str = "id, glyph_account_id, display_name, allowed, import_state, staged_kind, \
     import_kind, imported_at, imported_from_build, created_at";

fn account_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Account> {
    let state: String = row.get(4)?;
    let staged_kind: Option<ImportKind> = row.get(5)?;
    let import_state = ImportState::from_columns(&state, staged_kind).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            4,
            rusqlite::types::Type::Text,
            format!("inconsistent import state {state:?} / staged kind {staged_kind:?}").into(),
        )
    })?;
    Ok(Account {
        id: row.get(0)?,
        glyph_account_id: row.get(1)?,
        display_name: row.get(2)?,
        allowed: row.get(3)?,
        import_state,
        import_kind: row.get(6)?,
        imported_at: row.get::<_, Option<Ts>>(7)?.map(|ts| ts.0),
        imported_from_build: row.get(8)?,
        created_at: row.get::<_, Ts>(9)?.0,
    })
}

/// Loads an account, or `None` if the id is unknown.
pub(crate) fn get(conn: &Connection, id: AccountId) -> Result<Option<Account>> {
    Ok(conn
        .query_row(
            &format!("SELECT {ACCOUNT_COLUMNS} FROM accounts WHERE id = ?1"),
            [id],
            account_from_row,
        )
        .optional()?)
}

/// Loads an account that must exist.
pub(crate) fn load(conn: &Connection, id: AccountId) -> Result<Account> {
    get(conn, id)?.ok_or(StoreError::AccountNotFound(id))
}

/// Fails with [`StoreError::AccountNotFound`] unless the account exists.
pub(crate) fn ensure_exists(conn: &Connection, id: AccountId) -> Result<()> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM accounts WHERE id = ?1)",
        [id],
        |row| row.get(0),
    )?;
    if exists {
        Ok(())
    } else {
        Err(StoreError::AccountNotFound(id))
    }
}

fn find_by_glyph(conn: &Connection, glyph_account_id: &str) -> Result<Option<Account>> {
    Ok(conn
        .query_row(
            &format!("SELECT {ACCOUNT_COLUMNS} FROM accounts WHERE glyph_account_id = ?1"),
            [glyph_account_id],
            account_from_row,
        )
        .optional()?)
}

fn validate_glyph_id(glyph_account_id: &str) -> Result<()> {
    if glyph_account_id.is_empty() {
        return Err(StoreError::InvalidInput(
            "glyph account id must not be empty".into(),
        ));
    }
    if glyph_account_id.chars().count() > MAX_GLYPH_ID_LEN {
        return Err(StoreError::InvalidInput(format!(
            "glyph account id is longer than {MAX_GLYPH_ID_LEN} characters"
        )));
    }
    if glyph_account_id
        .chars()
        .any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(StoreError::InvalidInput(
            "glyph account id must not contain whitespace or control characters".into(),
        ));
    }
    Ok(())
}

/// Display names are shown by `Display`/`Debug`, so they must not be an email (the login ticket
/// carries one) and must not contain control characters.
fn validate_display_name(display_name: &str) -> Result<()> {
    if display_name.trim().is_empty() || display_name.chars().count() > MAX_DISPLAY_NAME_LEN {
        return Err(StoreError::InvalidInput(format!(
            "display name must be 1 to {MAX_DISPLAY_NAME_LEN} characters and not blank"
        )));
    }
    if display_name.contains('@') || display_name.chars().any(char::is_control) {
        return Err(StoreError::InvalidInput(
            "display name must not contain '@' (no emails) or control characters".into(),
        ));
    }
    Ok(())
}

/// The shortest and longest name a player chooses in game ([`Accounts::choose_name`]; ours: the
/// official rule is UNKNOWN, the captured name was 10 characters).
pub const CHOSEN_NAME_LEN: std::ops::RangeInclusive<usize> = 3..=16;

/// [`Accounts::choose_name`] within `conn`'s transaction, which the caller commits on `Ok(Ok)`.
pub(crate) fn choose_name_in(
    conn: &Connection,
    actor: Actor,
    id: AccountId,
    name: &str,
) -> Result<std::result::Result<(), NameRefusal>> {
    let form = CHOSEN_NAME_LEN.contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if !form {
        return Ok(Err(NameRefusal::Form));
    }
    if load(conn, id)?.display_name.is_some() {
        return Ok(Err(NameRefusal::Named));
    }
    let taken: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM accounts WHERE lower(display_name) = lower(?1))",
        [name],
        |row| row.get(0),
    )?;
    if taken {
        return Ok(Err(NameRefusal::Taken));
    }
    conn.execute(
        "UPDATE accounts SET display_name = ?2 WHERE id = ?1",
        params![id, name],
    )?;
    audit::note(
        conn,
        actor,
        "account.name",
        &id.audit_target(),
        "named in game",
    )?;
    Ok(Ok(()))
}

/// Why a name a player chose in game was refused ([`Accounts::choose_name`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NameRefusal {
    /// Not 3 to 16 ASCII letters, digits or underscores.
    #[error("a name is 3 to 16 letters, digits or underscores")]
    Form,
    /// Another account holds it, letter case aside.
    #[error("the name is taken")]
    Taken,
    /// The account has a name already.
    #[error("the account has a name")]
    Named,
}

/// Account and allow-list operations; obtained from [`Store::accounts`].
pub struct Accounts<'s> {
    pub(crate) store: &'s mut Store,
}

impl Accounts<'_> {
    /// Allow-lists a Glyph account: creates it (import state `never`) or re-enables an existing
    /// one, updating the display name when one is given. A display name is an in-game style name:
    /// at most 64 characters, no `@` (never an email) and no control characters. Audited as
    /// `account.allow`.
    pub fn allow(
        &mut self,
        actor: Actor,
        glyph_account_id: &str,
        display_name: Option<&str>,
    ) -> Result<Account> {
        validate_glyph_id(glyph_account_id)?;
        if let Some(display_name) = display_name {
            validate_display_name(display_name)?;
        }
        let tx = self.store.conn.transaction()?;
        let (id, outcome) = match find_by_glyph(&tx, glyph_account_id)? {
            Some(existing) => {
                tx.execute(
                    "UPDATE accounts SET allowed = 1, display_name = coalesce(?2, display_name) WHERE id = ?1",
                    params![existing.id, display_name],
                )?;
                (
                    existing.id,
                    if existing.allowed {
                        "already allowed"
                    } else {
                        "re-enabled"
                    },
                )
            }
            None => {
                tx.execute(
                    "INSERT INTO accounts (glyph_account_id, display_name, allowed, created_at)
                     VALUES (?1, ?2, 1, ?3)",
                    params![glyph_account_id, display_name, Ts(ts::now())],
                )?;
                (AccountId(tx.last_insert_rowid()), "created")
            }
        };
        let account = load(&tx, id)?;
        let note = format!("{outcome}; glyph {}", account.masked_glyph_id());
        audit::note(&tx, actor, "account.allow", &id.audit_target(), &note)?;
        tx.commit()?;
        info!(account = %id, %actor, outcome, "account allowed");
        debug!(account = %id, glyph = %account.masked_glyph_id(), "allow-list entry");
        Ok(account)
    }

    /// Gives `id`, an account without a display name, the name its player chose in game at its
    /// first login: [`CHOSEN_NAME_LEN`] ASCII letters, digits or underscores, held by no other
    /// account whatever its letter case. Audited as `account.name`. The inner `Err` is the
    /// refusal, nothing written then.
    pub fn choose_name(
        &mut self,
        actor: Actor,
        id: AccountId,
        name: &str,
    ) -> Result<std::result::Result<(), NameRefusal>> {
        let tx = self.store.conn.transaction()?;
        let chosen = choose_name_in(&tx, actor, id, name)?;
        if chosen.is_ok() {
            tx.commit()?;
            info!(account = %id, %actor, "the account's player chose its name");
        }
        Ok(chosen)
    }

    /// Removes an account from the allow-list without touching its data. Audited as
    /// `account.deny`.
    pub fn deny(&mut self, actor: Actor, id: AccountId) -> Result<Account> {
        let tx = self.store.conn.transaction()?;
        let before = load(&tx, id)?;
        tx.execute("UPDATE accounts SET allowed = 0 WHERE id = ?1", [id])?;
        let outcome = if before.allowed {
            "denied"
        } else {
            "already denied"
        };
        audit::note(&tx, actor, "account.deny", &id.audit_target(), outcome)?;
        let account = load(&tx, id)?;
        tx.commit()?;
        info!(account = %id, %actor, outcome, "account denied");
        Ok(account)
    }

    /// Every account, ordered by local id.
    pub fn list(&self) -> Result<Vec<Account>> {
        let mut stmt = self.store.conn.prepare(&format!(
            "SELECT {ACCOUNT_COLUMNS} FROM accounts ORDER BY id"
        ))?;
        Ok(stmt
            .query_map([], account_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// The account with this local id, if any.
    pub fn get(&self, id: AccountId) -> Result<Option<Account>> {
        get(&self.store.conn, id)
    }

    /// The account for a Glyph account id (as found in a login ticket), if any. Whether it may
    /// log in is [`Account::allowed`].
    pub fn find_by_glyph_id(&self, glyph_account_id: &str) -> Result<Option<Account>> {
        find_by_glyph(&self.store.conn, glyph_account_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_shows_at_most_four_trailing_characters_and_never_half() {
        assert_eq!(mask_glyph_id("1234567890"), "***7890");
        assert_eq!(mask_glyph_id("12345678"), "***5678");
        assert_eq!(mask_glyph_id("123456"), "***456");
        assert_eq!(mask_glyph_id("abc"), "***c");
        assert_eq!(mask_glyph_id("a"), "***");
        assert_eq!(mask_glyph_id(""), "***");
        assert_eq!(mask_glyph_id("ééééé"), "***éé");
    }

    #[test]
    fn glyph_id_validation() {
        assert!(validate_glyph_id("1234").is_ok());
        assert!(validate_glyph_id("").is_err());
        assert!(validate_glyph_id("12 34").is_err());
        assert!(validate_glyph_id("12\n").is_err());
        assert!(validate_glyph_id(&"9".repeat(MAX_GLYPH_ID_LEN + 1)).is_err());
    }

    #[test]
    fn display_name_validation() {
        for good in [
            "Rick",
            "Rick Stead",
            "Ríck_2",
            &"x".repeat(MAX_DISPLAY_NAME_LEN),
        ] {
            assert!(validate_display_name(good).is_ok(), "{good:?}");
        }
        for bad in [
            "",
            "   ",
            "rick@example.com",
            "Rick\nforged",
            "Rick\u{1b}[31m",
            &"x".repeat(MAX_DISPLAY_NAME_LEN + 1),
        ] {
            assert!(validate_display_name(bad).is_err(), "{bad:?}");
        }
    }
}
