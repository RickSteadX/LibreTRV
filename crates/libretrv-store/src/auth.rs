//! trvd's own accounts (`auth.mode: libre`): logins with a password hash, the tickets trvd issued,
//! the invite and setup codes an admin gives out, and the sign-up settings an admin switched.
//!
//! Nothing secret is stored: a password only as the argon2id PHC string trvd made of it, a
//! ticket's token and a code only as their SHA-256 digests ([`digest`]). Hashing and the rules
//! around it (same work for an unknown name, limits) are trvd's; this module keeps the rows and
//! the transitions, each audited with the account's local id and never a login name.
//!
//! An account made by a sign-up takes the client account id [`LIBRE_ID_BASE`] + its local id
//! (kept in `accounts.glyph_account_id`), which no Glyph id reaches (INFERRED from Glyph's ids,
//! all below 2^52; the client carries 2^52 + 1 intact, OBSERVED in spike S0). A Glyph-era account
//! converted by a setup code keeps its Glyph id, so its client-side settings stay its own.

use std::fmt;

use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use tracing::info;

use crate::Store;
use crate::accounts;
use crate::audit::{self, Actor};
use crate::error::{Result, StoreError};
use crate::ids::AccountId;
use crate::import::ImportKind;
use crate::ts::{self, Ts};

/// The client account id of the account a sign-up made: this plus its local id.
pub const LIBRE_ID_BASE: u64 = 1 << 52;

/// Shortest login name.
pub const LOGIN_NAME_MIN: usize = 3;

/// Longest login name.
pub const LOGIN_NAME_MAX: usize = 24;

/// Longest note on a code.
pub const CODE_NOTE_MAX: usize = 200;

/// The SHA-256 of `text`: how a ticket's token and a code are stored and looked up.
#[must_use]
pub fn digest(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

/// The client account id of a signed-up account ([`LIBRE_ID_BASE`] + `account`).
#[must_use]
pub fn libre_wire_id(account: AccountId) -> u64 {
    LIBRE_ID_BASE + account.0.unsigned_abs()
}

/// Whether `name` is a login name trvd takes: [`LOGIN_NAME_MIN`] to [`LOGIN_NAME_MAX`] ASCII
/// letters, digits, `_`, `-` and `.`, starting with a letter or a digit. So it is never an email
/// (the client keeps it as the ticket's `email` and prefills the login window with it).
#[must_use]
pub fn is_login_name(name: &str) -> bool {
    (LOGIN_NAME_MIN..=LOGIN_NAME_MAX).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

fn check_login_name(name: &str) -> Result<()> {
    if is_login_name(name) {
        Ok(())
    } else {
        Err(StoreError::InvalidInput(format!(
            "a login name is {LOGIN_NAME_MIN} to {LOGIN_NAME_MAX} letters, digits, '_', '-' or \
             '.', starting with a letter or a digit"
        )))
    }
}

fn check_password_hash(hash: &str) -> Result<()> {
    if hash.starts_with("$argon2id$") {
        Ok(())
    } else {
        Err(StoreError::InvalidInput(
            "a password hash must be an argon2id PHC string".into(),
        ))
    }
}

/// Why a sign-up or a code was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AuthRefusal {
    /// Another account has the login name (names are unique without regard to case).
    #[error("the login name is taken")]
    NameTaken,
    /// Sign-up is by invite and no code came.
    #[error("sign-up needs an invite code")]
    CodeRequired,
    /// The code is unknown, spent, expired or revoked.
    #[error("the code is not valid")]
    CodeRefused,
}

text_enum! {
    /// What a code is for.
    pub enum CodeKind("code kind") {
        /// Lets its holders sign up, as often as its uses allow.
        Invite => "invite",
        /// Sets the login of the one account it names (one use).
        Setup => "setup",
    }
}

/// An account's login, with what the login check needs of its account.
#[derive(Clone, PartialEq, Eq)]
pub struct Login {
    /// The account.
    pub account: AccountId,
    /// The login name as it was chosen.
    pub login_name: String,
    /// The argon2id PHC string of the password.
    pub password_hash: String,
    /// False while the sign-up waits for an admin's approval.
    pub approved: bool,
    /// Failed password checks since the last right one or lock.
    pub failures: u32,
    /// Until when password checks are refused.
    pub locked_until: Option<OffsetDateTime>,
    /// The account's `allowed` (false once an admin denied it).
    pub allowed: bool,
    /// The client account id its tickets carry.
    pub wire_id: u64,
    /// When the login was made.
    pub created_at: OffsetDateTime,
}

impl fmt::Debug for Login {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Login")
            .field("account", &self.account)
            .field("login_name", &"<private>")
            .field("password_hash", &"<hash>")
            .field("approved", &self.approved)
            .field("failures", &self.failures)
            .field("locked_until", &self.locked_until)
            .field("allowed", &self.allowed)
            .finish_non_exhaustive()
    }
}

/// A sign-up: a login name, its password's hash, the code typed (by its digest) and the
/// settings in force.
#[derive(Clone, Copy, Debug)]
pub struct SignUp<'a> {
    /// The login name ([`is_login_name`]).
    pub login_name: &'a str,
    /// The argon2id PHC string of the password.
    pub password_hash: &'a str,
    /// The [`digest`] of the code typed, if any.
    pub code: Option<[u8; 32]>,
    /// Whether anyone may sign up without an invite (`auth.signup: open`).
    pub open: bool,
    /// Whether a new account waits for an admin's approval (`auth.approval`).
    pub approval: bool,
}

/// What a sign-up did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignedUp {
    /// A new account, approved or waiting for an admin.
    Created {
        /// The new account.
        account: AccountId,
        /// False while it waits for approval.
        approved: bool,
    },
    /// A setup code set the login of an existing account (and revoked its tickets).
    SetUp {
        /// The account.
        account: AccountId,
    },
}

impl SignedUp {
    /// The account signed up or set up.
    #[must_use]
    pub fn account(self) -> AccountId {
        match self {
            Self::Created { account, .. } | Self::SetUp { account } => account,
        }
    }
}

/// A ticket trvd issued.
#[derive(Clone, PartialEq, Eq)]
pub struct TicketRow {
    /// The SHA-256 of its token.
    pub token_hash: [u8; 32],
    /// The account.
    pub account: AccountId,
    /// The address it was asked from; its AS login must come from there.
    pub address: Option<String>,
    /// When it was issued.
    pub issued_at: OffsetDateTime,
    /// When it stops working.
    pub expires_at: OffsetDateTime,
    /// Its first AS login.
    pub first_used_at: Option<OffsetDateTime>,
    /// When it was revoked.
    pub revoked_at: Option<OffsetDateTime>,
}

impl TicketRow {
    /// Whether it still logs in at `now`: not revoked, not expired.
    #[must_use]
    pub fn is_live(&self, now: OffsetDateTime) -> bool {
        self.revoked_at.is_none() && now < self.expires_at
    }

    /// The first 8 hex digits of its token's digest: enough to tell tickets apart in a list.
    #[must_use]
    pub fn short_id(&self) -> String {
        hex::encode(&self.token_hash[..4])
    }
}

impl fmt::Debug for TicketRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TicketRow")
            .field("id", &self.short_id())
            .field("account", &self.account)
            .field("issued_at", &self.issued_at)
            .field("expires_at", &self.expires_at)
            .field("first_used_at", &self.first_used_at)
            .field("revoked_at", &self.revoked_at)
            .finish_non_exhaustive()
    }
}

/// A code as an admin made it ([`Auth::create_code`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewCode<'a> {
    /// What it is for.
    pub kind: CodeKind,
    /// The [`digest`] of the code.
    pub code: [u8; 32],
    /// The account a setup code sets up; `None` for an invite.
    pub account: Option<AccountId>,
    /// How many sign-ups it takes (1 for a setup code).
    pub uses: u32,
    /// When it stops working; `None` for never.
    pub expires_at: Option<OffsetDateTime>,
    /// The admin's note (who it is for), at most [`CODE_NOTE_MAX`] characters.
    pub note: Option<&'a str>,
}

/// A code, without the code itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeRow {
    /// Its id, for `trvctl invite revoke`.
    pub id: i64,
    /// What it is for.
    pub kind: CodeKind,
    /// The account of a setup code.
    pub account: Option<AccountId>,
    /// Sign-ups it still takes.
    pub uses_left: u32,
    /// Sign-ups it took.
    pub uses: u32,
    /// When it stops working.
    pub expires_at: Option<OffsetDateTime>,
    /// When it was made.
    pub created_at: OffsetDateTime,
    /// When an admin revoked it.
    pub revoked_at: Option<OffsetDateTime>,
    /// The admin's note.
    pub note: Option<String>,
}

impl CodeRow {
    /// Whether it still takes a sign-up at `now`.
    #[must_use]
    pub fn is_live(&self, now: OffsetDateTime) -> bool {
        self.revoked_at.is_none()
            && self.uses_left > 0
            && self.expires_at.is_none_or(|end| now < end)
    }
}

/// A sign-up waiting for an admin's approval.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Awaiting {
    /// The account.
    pub account: AccountId,
    /// Its login name (shown to admins only).
    pub login_name: String,
    /// When it signed up.
    pub created_at: OffsetDateTime,
}

/// A sign-up setting an admin switched ([`Auth::set_setting`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setting {
    /// `signup` or `approval`.
    pub name: String,
    /// Its value as the admin set it.
    pub value: String,
    /// When.
    pub set_at: OffsetDateTime,
}

const LOGIN_COLUMNS: &str = "l.account_id, l.login_name, l.password_hash, l.approved, l.failures, \
     l.locked_until, a.allowed, a.glyph_account_id, l.created_at";

fn login_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Login> {
    let glyph: String = row.get(7)?;
    let wire_id = glyph.parse::<u64>().map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            7,
            rusqlite::types::Type::Text,
            "an account with a login has a non-numeric client account id".into(),
        )
    })?;
    Ok(Login {
        account: row.get(0)?,
        login_name: row.get(1)?,
        password_hash: row.get(2)?,
        approved: row.get(3)?,
        failures: row.get(4)?,
        locked_until: row.get::<_, Option<Ts>>(5)?.map(|ts| ts.0),
        allowed: row.get(6)?,
        wire_id,
        created_at: row.get::<_, Ts>(8)?.0,
    })
}

const TICKET_COLUMNS: &str =
    "token_hash, account_id, address, issued_at, expires_at, first_used_at, revoked_at";

fn ticket_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<TicketRow> {
    Ok(TicketRow {
        token_hash: row.get(0)?,
        account: row.get(1)?,
        address: row.get(2)?,
        issued_at: row.get::<_, Ts>(3)?.0,
        expires_at: row.get::<_, Ts>(4)?.0,
        first_used_at: row.get::<_, Option<Ts>>(5)?.map(|ts| ts.0),
        revoked_at: row.get::<_, Option<Ts>>(6)?.map(|ts| ts.0),
    })
}

const CODE_COLUMNS: &str =
    "id, kind, account_id, uses_left, uses, expires_at, created_at, revoked_at, note";

fn code_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<CodeRow> {
    Ok(CodeRow {
        id: row.get(0)?,
        kind: row.get(1)?,
        account: row.get(2)?,
        uses_left: row.get(3)?,
        uses: row.get(4)?,
        expires_at: row.get::<_, Option<Ts>>(5)?.map(|ts| ts.0),
        created_at: row.get::<_, Ts>(6)?.0,
        revoked_at: row.get::<_, Option<Ts>>(7)?.map(|ts| ts.0),
        note: row.get(8)?,
    })
}

fn login_of(conn: &Connection, account: AccountId) -> Result<Option<Login>> {
    Ok(conn
        .query_row(
            &format!(
                "SELECT {LOGIN_COLUMNS} FROM account_logins l JOIN accounts a ON a.id = l.account_id
                 WHERE l.account_id = ?1"
            ),
            [account],
            login_from_row,
        )
        .optional()?)
}

fn name_owner(conn: &Connection, login_name: &str) -> Result<Option<AccountId>> {
    Ok(conn
        .query_row(
            "SELECT account_id FROM account_logins WHERE login_name = ?1",
            [login_name],
            |row| row.get(0),
        )
        .optional()?)
}

fn code_by_digest(conn: &Connection, code: &[u8; 32]) -> Result<Option<CodeRow>> {
    Ok(conn
        .query_row(
            &format!("SELECT {CODE_COLUMNS} FROM auth_codes WHERE code_hash = ?1"),
            [&code[..]],
            code_from_row,
        )
        .optional()?)
}

fn code_by_id(conn: &Connection, id: i64) -> Result<Option<CodeRow>> {
    Ok(conn
        .query_row(
            &format!("SELECT {CODE_COLUMNS} FROM auth_codes WHERE id = ?1"),
            [id],
            code_from_row,
        )
        .optional()?)
}

fn spend(conn: &Connection, code: &CodeRow) -> Result<()> {
    conn.execute(
        "UPDATE auth_codes SET uses_left = uses_left - 1, uses = uses + 1 WHERE id = ?1",
        [code.id],
    )?;
    Ok(())
}

fn revoke_all(conn: &Connection, account: AccountId, now: OffsetDateTime) -> Result<usize> {
    Ok(conn.execute(
        "UPDATE auth_tickets SET revoked_at = ?2
         WHERE account_id = ?1 AND revoked_at IS NULL AND expires_at > ?2",
        params![account, Ts(now)],
    )?)
}

/// Login, ticket, code and setting operations; obtained from [`Store::auth`].
pub struct Auth<'s> {
    pub(crate) store: &'s mut Store,
}

impl Auth<'_> {
    /// Signs up: with an invite (or none while `open`), a new account with the login, the client
    /// account id [`LIBRE_ID_BASE`] + its id, its first import skipped (nothing to import) and
    /// approved unless `approval`; with a setup code, the login of the code's account, whose
    /// tickets are then revoked. A code is spent by one use. Audited as `auth.signup` or
    /// `auth.setup`, by the account's id.
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidInput`] for a bad name or hash; [`StoreError::Auth`] when the name is
    /// taken, a code is needed and none came, or the code is not valid.
    pub fn sign_up(&mut self, actor: Actor, sign_up: &SignUp<'_>) -> Result<SignedUp> {
        check_login_name(sign_up.login_name)?;
        check_password_hash(sign_up.password_hash)?;
        let now = ts::now();
        let tx = self.store.conn.transaction()?;
        let code = match sign_up.code {
            Some(digest) => {
                let code = code_by_digest(&tx, &digest)?
                    .filter(|code| code.is_live(now))
                    .ok_or(StoreError::Auth(AuthRefusal::CodeRefused))?;
                Some(code)
            }
            None if sign_up.open => None,
            None => return Err(StoreError::Auth(AuthRefusal::CodeRequired)),
        };
        let owner = name_owner(&tx, sign_up.login_name)?;
        let done = match code.as_ref().and_then(|code| code.account) {
            Some(account) => {
                if owner.is_some_and(|owner| owner != account) {
                    return Err(StoreError::Auth(AuthRefusal::NameTaken));
                }
                accounts::ensure_exists(&tx, account)?;
                tx.execute(
                    "INSERT INTO account_logins (account_id, login_name, password_hash, approved,
                         created_at, changed_at)
                     VALUES (?1, ?2, ?3, 1, ?4, ?4)
                     ON CONFLICT (account_id) DO UPDATE SET login_name = ?2, password_hash = ?3,
                         approved = 1, failures = 0, locked_until = NULL, changed_at = ?4",
                    params![account, sign_up.login_name, sign_up.password_hash, Ts(now)],
                )?;
                let revoked = revoke_all(&tx, account, now)?;
                let note = format!("login set by a setup code; {revoked} ticket(s) revoked");
                audit::note(&tx, actor, "auth.setup", &account.audit_target(), &note)?;
                SignedUp::SetUp { account }
            }
            None => {
                if owner.is_some() {
                    return Err(StoreError::Auth(AuthRefusal::NameTaken));
                }
                // The client account id needs the local id: a placeholder first, unique within
                // this transaction.
                tx.execute(
                    "INSERT INTO accounts (glyph_account_id, allowed, import_state, import_kind,
                         imported_at, created_at)
                     VALUES ('libre-sign-up', 1, 'imported', ?1, ?2, ?2)",
                    params![ImportKind::First, Ts(now)],
                )?;
                let account = AccountId(tx.last_insert_rowid());
                tx.execute(
                    "UPDATE accounts SET glyph_account_id = ?2 WHERE id = ?1",
                    params![account, libre_wire_id(account).to_string()],
                )?;
                let approved = !sign_up.approval;
                tx.execute(
                    "INSERT INTO account_logins (account_id, login_name, password_hash, approved,
                         created_at, changed_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
                    params![
                        account,
                        sign_up.login_name,
                        sign_up.password_hash,
                        approved,
                        Ts(now)
                    ],
                )?;
                let how = match &code {
                    Some(code) => format!("invite {}", code.id),
                    None => "open sign-up".to_owned(),
                };
                let wait = if approved { "" } else { "; waits for approval" };
                let note = format!("signed up by {how}{wait}");
                audit::note(&tx, actor, "auth.signup", &account.audit_target(), &note)?;
                SignedUp::Created { account, approved }
            }
        };
        if let Some(code) = &code {
            spend(&tx, code)?;
        }
        tx.commit()?;
        info!(account = %done.account(), %actor, outcome = ?done, "signed up");
        Ok(done)
    }

    /// The login named `login_name` (without regard to case), if any.
    pub fn login(&self, login_name: &str) -> Result<Option<Login>> {
        Ok(self
            .store
            .conn
            .query_row(
                &format!(
                    "SELECT {LOGIN_COLUMNS} FROM account_logins l
                     JOIN accounts a ON a.id = l.account_id WHERE l.login_name = ?1"
                ),
                [login_name],
                login_from_row,
            )
            .optional()?)
    }

    /// `account`'s login, if it has one.
    pub fn login_of(&self, account: AccountId) -> Result<Option<Login>> {
        login_of(&self.store.conn, account)
    }

    /// Every login, by account id.
    pub fn logins(&self) -> Result<Vec<Login>> {
        let mut stmt = self.store.conn.prepare(&format!(
            "SELECT {LOGIN_COLUMNS} FROM account_logins l JOIN accounts a ON a.id = l.account_id
             ORDER BY l.account_id"
        ))?;
        Ok(stmt
            .query_map([], login_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Counts a failed password check of `account`; at `max` failures the login locks until
    /// `now + lock_for` and the count starts again. Returns whether it is now locked.
    pub fn record_failure(
        &mut self,
        account: AccountId,
        now: OffsetDateTime,
        max: u32,
        lock_for: time::Duration,
    ) -> Result<bool> {
        let tx = self.store.conn.transaction()?;
        let failures: u32 = tx.query_row(
            "UPDATE account_logins SET failures = failures + 1 WHERE account_id = ?1
             RETURNING failures",
            [account],
            |row| row.get(0),
        )?;
        let locked = failures >= max;
        if locked {
            tx.execute(
                "UPDATE account_logins SET failures = 0, locked_until = ?2 WHERE account_id = ?1",
                params![account, Ts(now.saturating_add(lock_for))],
            )?;
            audit::note(
                &tx,
                Actor::server(),
                "auth.lock",
                &account.audit_target(),
                &format!("{max} failed password checks; locked"),
            )?;
        }
        tx.commit()?;
        Ok(locked)
    }

    /// Clears `account`'s failed checks and lock after a right password.
    pub fn record_success(&mut self, account: AccountId) -> Result<()> {
        self.store.conn.execute(
            "UPDATE account_logins SET failures = 0, locked_until = NULL
             WHERE account_id = ?1 AND (failures > 0 OR locked_until IS NOT NULL)",
            [account],
        )?;
        Ok(())
    }

    /// Sets `account`'s password hash, clears its failed checks and revokes its tickets. Audited
    /// as `auth.password`. Returns the tickets revoked.
    pub fn set_password(
        &mut self,
        actor: Actor,
        account: AccountId,
        password_hash: &str,
    ) -> Result<usize> {
        check_password_hash(password_hash)?;
        let now = ts::now();
        let tx = self.store.conn.transaction()?;
        let changed = tx.execute(
            "UPDATE account_logins SET password_hash = ?2, failures = 0, locked_until = NULL,
                 changed_at = ?3 WHERE account_id = ?1",
            params![account, password_hash, Ts(now)],
        )?;
        if changed == 0 {
            return Err(StoreError::AccountNotFound(account));
        }
        let revoked = revoke_all(&tx, account, now)?;
        let note = format!("password changed; {revoked} ticket(s) revoked");
        audit::note(&tx, actor, "auth.password", &account.audit_target(), &note)?;
        tx.commit()?;
        Ok(revoked)
    }

    /// Approves a sign-up that waits ([`Auth::awaiting`]). Audited as `auth.approve`. Returns
    /// false when it was approved already.
    pub fn approve(&mut self, actor: Actor, account: AccountId) -> Result<bool> {
        let tx = self.store.conn.transaction()?;
        let login = login_of(&tx, account)?.ok_or(StoreError::AccountNotFound(account))?;
        if login.approved {
            return Ok(false);
        }
        tx.execute(
            "UPDATE account_logins SET approved = 1 WHERE account_id = ?1",
            [account],
        )?;
        audit::note(
            &tx,
            actor,
            "auth.approve",
            &account.audit_target(),
            "approved",
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// The sign-ups waiting for approval, of accounts not denied, oldest first.
    pub fn awaiting(&self) -> Result<Vec<Awaiting>> {
        let mut stmt = self.store.conn.prepare(
            "SELECT l.account_id, l.login_name, l.created_at FROM account_logins l
             JOIN accounts a ON a.id = l.account_id
             WHERE l.approved = 0 AND a.allowed = 1 ORDER BY l.created_at, l.account_id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(Awaiting {
                account: row.get(0)?,
                login_name: row.get(1)?,
                created_at: row.get::<_, Ts>(2)?.0,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Records a ticket issued to `account`, asked from `address`, and drops the rows of tickets
    /// that expired a day before `issued`.
    pub fn issue_ticket(
        &mut self,
        account: AccountId,
        token_hash: &[u8; 32],
        address: Option<&str>,
        issued: OffsetDateTime,
        expires: OffsetDateTime,
    ) -> Result<()> {
        let tx = self.store.conn.transaction()?;
        accounts::ensure_exists(&tx, account)?;
        tx.execute(
            "DELETE FROM auth_tickets WHERE expires_at < ?1",
            [Ts(issued.saturating_sub(time::Duration::DAY))],
        )?;
        tx.execute(
            &format!("INSERT INTO auth_tickets ({TICKET_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, NULL, NULL)"),
            params![&token_hash[..], account, address, Ts(issued), Ts(expires)],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The ticket whose token has digest `token_hash`, if trvd issued it.
    pub fn ticket(&self, token_hash: &[u8; 32]) -> Result<Option<TicketRow>> {
        Ok(self
            .store
            .conn
            .query_row(
                &format!("SELECT {TICKET_COLUMNS} FROM auth_tickets WHERE token_hash = ?1"),
                [&token_hash[..]],
                ticket_from_row,
            )
            .optional()?)
    }

    /// Notes a ticket's first AS login at `now` (later ones keep the first).
    pub fn mark_used(&mut self, token_hash: &[u8; 32], now: OffsetDateTime) -> Result<()> {
        self.store.conn.execute(
            "UPDATE auth_tickets SET first_used_at = ?2 WHERE token_hash = ?1 AND first_used_at IS NULL",
            params![&token_hash[..], Ts(now)],
        )?;
        Ok(())
    }

    /// The tickets that still log in at `now`, of `account` or of all, newest first.
    pub fn live_tickets(
        &self,
        account: Option<AccountId>,
        now: OffsetDateTime,
    ) -> Result<Vec<TicketRow>> {
        let mut stmt = self.store.conn.prepare(&format!(
            "SELECT {TICKET_COLUMNS} FROM auth_tickets
             WHERE revoked_at IS NULL AND expires_at > ?1 AND (?2 IS NULL OR account_id = ?2)
             ORDER BY issued_at DESC"
        ))?;
        let rows = stmt.query_map(params![Ts(now), account], ticket_from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Revokes every live ticket of `account`. Audited as `auth.revoke`. Returns how many.
    pub fn revoke_tickets(&mut self, actor: Actor, account: AccountId) -> Result<usize> {
        let tx = self.store.conn.transaction()?;
        accounts::ensure_exists(&tx, account)?;
        let revoked = revoke_all(&tx, account, ts::now())?;
        let note = format!("{revoked} ticket(s) revoked");
        audit::note(&tx, actor, "auth.revoke", &account.audit_target(), &note)?;
        tx.commit()?;
        Ok(revoked)
    }

    /// Makes a code. Audited as `invite.create` or `account.setup_code`.
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidInput`] for an invite naming an account, a setup code naming none or
    /// with more than one use, no uses, or a long note; [`StoreError::AccountNotFound`].
    pub fn create_code(&mut self, actor: Actor, code: &NewCode<'_>) -> Result<CodeRow> {
        match (code.kind, code.account) {
            (CodeKind::Invite, None) | (CodeKind::Setup, Some(_)) => {}
            _ => {
                return Err(StoreError::InvalidInput(
                    "a setup code names its account, an invite none".into(),
                ));
            }
        }
        if code.uses == 0 || (code.kind == CodeKind::Setup && code.uses != 1) {
            return Err(StoreError::InvalidInput(
                "an invite takes at least one use, a setup code exactly one".into(),
            ));
        }
        if code.note.is_some_and(|note| {
            note.chars().count() > CODE_NOTE_MAX || note.chars().any(char::is_control)
        }) {
            return Err(StoreError::InvalidInput(format!(
                "a note is at most {CODE_NOTE_MAX} characters, without control characters"
            )));
        }
        let tx = self.store.conn.transaction()?;
        if let Some(account) = code.account {
            accounts::ensure_exists(&tx, account)?;
        }
        tx.execute(
            "INSERT INTO auth_codes (code_hash, kind, account_id, uses_left, expires_at, created_at, note)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                &code.code[..],
                code.kind,
                code.account,
                code.uses,
                code.expires_at.map(Ts),
                Ts(ts::now()),
                code.note
            ],
        )?;
        let id = tx.last_insert_rowid();
        let (action, target) = match code.account {
            Some(account) => ("account.setup_code", account.audit_target()),
            None => ("invite.create", format!("invite:{id}")),
        };
        let end = code
            .expires_at
            .and_then(|end| ts::format(end).ok())
            .unwrap_or_else(|| "never".to_owned());
        let note = format!("code {id}: {} use(s), ends {end}", code.uses);
        audit::note(&tx, actor, action, &target, &note)?;
        let row =
            code_by_id(&tx, id)?.ok_or_else(|| StoreError::Corrupt("code vanished".into()))?;
        tx.commit()?;
        Ok(row)
    }

    /// Every code, newest first.
    pub fn codes(&self) -> Result<Vec<CodeRow>> {
        let mut stmt = self.store.conn.prepare(&format!(
            "SELECT {CODE_COLUMNS} FROM auth_codes ORDER BY id DESC"
        ))?;
        Ok(stmt
            .query_map([], code_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Revokes code `id`. Audited as `invite.revoke`.
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidInput`] when no code has that id.
    pub fn revoke_code(&mut self, actor: Actor, id: i64) -> Result<CodeRow> {
        let tx = self.store.conn.transaction()?;
        let before = code_by_id(&tx, id)?
            .ok_or_else(|| StoreError::InvalidInput(format!("no code has id {id}")))?;
        if before.revoked_at.is_none() {
            tx.execute(
                "UPDATE auth_codes SET revoked_at = ?2 WHERE id = ?1",
                params![id, Ts(ts::now())],
            )?;
            audit::note(
                &tx,
                actor,
                "invite.revoke",
                &format!("invite:{id}"),
                "revoked",
            )?;
        }
        let row =
            code_by_id(&tx, id)?.ok_or_else(|| StoreError::Corrupt("code vanished".into()))?;
        tx.commit()?;
        Ok(row)
    }

    /// The sign-up settings an admin switched.
    pub fn settings(&self) -> Result<Vec<Setting>> {
        let mut stmt = self
            .store
            .conn
            .prepare("SELECT name, value, set_at FROM auth_settings ORDER BY name")?;
        let rows = stmt.query_map([], |row| {
            Ok(Setting {
                name: row.get(0)?,
                value: row.get(1)?,
                set_at: row.get::<_, Ts>(2)?.0,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Switches sign-up setting `name` (`signup` or `approval`) to `value`. Audited as
    /// `auth.signup_mode`.
    pub fn set_setting(&mut self, actor: Actor, name: &str, value: &str) -> Result<()> {
        if !matches!(name, "signup" | "approval") {
            return Err(StoreError::InvalidInput(format!(
                "no sign-up setting {name:?}"
            )));
        }
        let tx = self.store.conn.transaction()?;
        tx.execute(
            "INSERT INTO auth_settings (name, value, set_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (name) DO UPDATE SET value = ?2, set_at = ?3",
            params![name, value, Ts(ts::now())],
        )?;
        let note = format!("{name} = {value}");
        audit::note(&tx, actor, "auth.signup_mode", "server", &note)?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "$argon2id$v=19$m=19456,t=2,p=1$c2FsdHNhbHQ$aGFzaGhhc2hoYXNoaGFzaA";

    fn admin() -> Actor {
        Actor::Admin { uid: 1000, pid: 1 }
    }

    #[test]
    fn login_names_are_never_emails_or_blank() {
        for good in [
            "abc",
            "Rick_Stead",
            "a.b-c",
            "9lives",
            &"x".repeat(LOGIN_NAME_MAX),
        ] {
            assert!(is_login_name(good), "{good:?}");
        }
        for bad in [
            "ab",
            "",
            "_rick",
            "rick@example.com",
            "rick stead",
            "ríck",
            &"x".repeat(25),
        ] {
            assert!(!is_login_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_setup_code_sets_an_existing_accounts_login_and_a_spent_invite_is_refused() {
        let mut store = Store::open_in_memory().unwrap();
        let glyph = store.accounts().allow(admin(), "123456789", None).unwrap();
        let setup = NewCode {
            kind: CodeKind::Setup,
            code: digest("SETUP"),
            account: Some(glyph.id),
            uses: 1,
            expires_at: None,
            note: None,
        };
        store.auth().create_code(admin(), &setup).unwrap();
        let set_up = store
            .auth()
            .sign_up(
                Actor::server(),
                &SignUp {
                    login_name: "Glyphy",
                    password_hash: HASH,
                    code: Some(digest("SETUP")),
                    open: false,
                    approval: true,
                },
            )
            .unwrap();
        assert_eq!(set_up, SignedUp::SetUp { account: glyph.id });
        let login = store.auth().login("glyphy").unwrap().unwrap();
        assert_eq!(
            login.wire_id, 123_456_789,
            "a converted account keeps its Glyph id"
        );
        assert!(login.approved, "a setup code needs no approval");

        let invite = NewCode {
            kind: CodeKind::Invite,
            code: digest("INVITE"),
            account: None,
            uses: 1,
            expires_at: None,
            note: Some("for a friend"),
        };
        store.auth().create_code(admin(), &invite).unwrap();
        let sign_up = |name| SignUp {
            login_name: name,
            password_hash: HASH,
            code: Some(digest("INVITE")),
            open: false,
            approval: false,
        };
        let taken = store.auth().sign_up(Actor::server(), &sign_up("GLYPHY"));
        assert!(matches!(
            taken,
            Err(StoreError::Auth(AuthRefusal::NameTaken))
        ));
        let made = store
            .auth()
            .sign_up(Actor::server(), &sign_up("newbie"))
            .unwrap();
        let SignedUp::Created { account, approved } = made else {
            panic!("{made:?}")
        };
        assert!(approved);
        let login = store.auth().login("newbie").unwrap().unwrap();
        assert_eq!(login.wire_id, LIBRE_ID_BASE + account.0.unsigned_abs());
        let spent = store.auth().sign_up(Actor::server(), &sign_up("another"));
        assert!(matches!(
            spent,
            Err(StoreError::Auth(AuthRefusal::CodeRefused))
        ));
        let codes = store.auth().codes().unwrap();
        assert_eq!((codes[0].uses, codes[0].uses_left), (1, 0));
    }
}
