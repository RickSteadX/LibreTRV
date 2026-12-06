//! Moderation (migrations 0037 and 0041): bans, chat mutes, trade blocks and kicks of accounts,
//! the spam reports players file, the server switches an admin sets at run time (the maintenance
//! lock and the message of the day), the notes admins keep on an account, the addresses accounts
//! log in from and the addresses no one may connect from. Every change an admin makes is one
//! transaction with its audit row; a report's audit row names both accounts and never the
//! reported line, which is not kept, and no audit row holds a note's text or an address.
//!
//! A ban, a mute or a trade block holds from when it is made until its end, or for good without
//! one, unless an admin lifts it first ([`Moderation::lift`]). A kick is a row of the history
//! only. So is an address ban ([`Moderation::deny`], [`Moderation::undeny`]).

use std::fmt;

use rusqlite::{Connection, OptionalExtension, params};
use time::OffsetDateTime;

use crate::Store;
use crate::audit::{self, Actor};
use crate::error::{Result, StoreError};
use crate::ids::AccountId;
use crate::profile::map_account_fk;
use crate::ts::{self, Ts};

/// The longest reason a sanction keeps, in characters.
pub const REASON_MAX: usize = 200;

/// The longest outcome a resolved report keeps, in characters.
pub const OUTCOME_MAX: usize = 200;

/// The longest message of the day, in characters.
pub const MOTD_MAX: usize = 500;

/// The longest note on an account, in characters.
pub const NOTE_MAX: usize = 500;

/// What a sanction does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SanctionKind {
    /// The account may not log in.
    Ban,
    /// The account's player may not speak in chat.
    Mute,
    /// The account's session was ended or sent to the hub, once.
    Kick,
    /// The account may not trade, at a trading post or in the Marketplace.
    Trade,
}

impl SanctionKind {
    /// Its name, as the row and the admin protocol keep it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ban => "ban",
            Self::Mute => "mute",
            Self::Kick => "kick",
            Self::Trade => "trade",
        }
    }

    fn of_str(text: &str) -> Option<Self> {
        match text {
            "ban" => Some(Self::Ban),
            "mute" => Some(Self::Mute),
            "kick" => Some(Self::Kick),
            "trade" => Some(Self::Trade),
            _ => None,
        }
    }

    /// The audit action of making one.
    fn action(self) -> &'static str {
        match self {
            Self::Ban => "account.ban",
            Self::Mute => "account.mute",
            Self::Kick => "session.kick",
            Self::Trade => "account.trade_block",
        }
    }

    /// The audit action of lifting one.
    fn lift_action(self) -> &'static str {
        match self {
            Self::Mute => "account.unmute",
            Self::Trade => "account.trade_unblock",
            Self::Ban | Self::Kick => "account.unban",
        }
    }
}

impl fmt::Display for SanctionKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The one kind of chat a mute covers ([`NewSanction::channel`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MuteChannel {
    /// The world's local channel.
    Say,
    /// The world's channel.
    World,
    /// The global channels.
    Global,
    /// The clubs' channels.
    Club,
    /// Whispers.
    Whisper,
}

impl MuteChannel {
    /// Every kind, in order.
    pub const ALL: [Self; 5] = [
        Self::Say,
        Self::World,
        Self::Global,
        Self::Club,
        Self::Whisper,
    ];

    /// Its name, as the row and the admin protocol keep it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Say => "say",
            Self::World => "world",
            Self::Global => "global",
            Self::Club => "club",
            Self::Whisper => "whisper",
        }
    }

    /// The kind named `text`.
    #[must_use]
    pub fn of_str(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == text)
    }
}

/// A sanction to make ([`Moderation::sanction`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewSanction<'a> {
    /// What it does.
    pub kind: SanctionKind,
    /// A mute's one kind of chat; `None` for every kind (and for a ban or a kick).
    pub channel: Option<MuteChannel>,
    /// Why, 1 to [`REASON_MAX`] characters without control characters.
    pub reason: &'a str,
    /// When a ban or a mute ends; `None` for good. A kick ignores it.
    pub ends_at: Option<OffsetDateTime>,
}

/// One sanction of an account's history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SanctionRow {
    /// Its id.
    pub id: i64,
    /// The account.
    pub account: AccountId,
    /// What it does.
    pub kind: SanctionKind,
    /// A mute's one kind of chat.
    pub channel: Option<MuteChannel>,
    /// Why.
    pub reason: String,
    /// When it was made.
    pub created_at: OffsetDateTime,
    /// When it ends; `None` for good.
    pub ends_at: Option<OffsetDateTime>,
    /// When an admin lifted it.
    pub lifted_at: Option<OffsetDateTime>,
}

impl SanctionRow {
    /// Whether it holds at `now`: a ban or a mute not lifted and not past its end.
    #[must_use]
    pub fn in_force(&self, now: OffsetDateTime) -> bool {
        self.kind != SanctionKind::Kick
            && self.lifted_at.is_none()
            && self.ends_at.is_none_or(|end| end > now)
    }
}

/// One spam report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportRow {
    /// Its id.
    pub id: i64,
    /// Who reported.
    pub reporter: AccountId,
    /// Whom.
    pub reported: AccountId,
    /// When.
    pub created_at: OffsetDateTime,
    /// When an admin resolved it.
    pub resolved_at: Option<OffsetDateTime>,
    /// What the admin did, as it wrote it.
    pub outcome: Option<String>,
}

/// A note an admin or a moderator wrote on an account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteRow {
    /// Its id.
    pub id: i64,
    /// The account.
    pub account: AccountId,
    /// Who wrote it (`uid 1000`, `account 3`).
    pub author: String,
    /// What it says.
    pub text: String,
    /// When.
    pub created_at: OffsetDateTime,
}

/// Another account that logged in from an address an account did ([`Moderation::alts`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AltRow {
    /// The other account.
    pub account: AccountId,
    /// How many addresses the two share.
    pub shared: u32,
    /// The other account's last login from one of them.
    pub last_seen: OffsetDateTime,
}

/// A network no connection is taken from ([`Moderation::deny`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddressBanRow {
    /// Its id.
    pub id: i64,
    /// The network, as `192.0.2.0/24` or one address.
    pub network: String,
    /// The account whose address it was, when it was made from one.
    pub account: Option<AccountId>,
    /// Why.
    pub reason: String,
    /// When it was made.
    pub created_at: OffsetDateTime,
    /// When it ends; `None` for good.
    pub ends_at: Option<OffsetDateTime>,
    /// When an admin lifted it.
    pub lifted_at: Option<OffsetDateTime>,
}

impl AddressBanRow {
    /// Whether it holds at `now`: not lifted and not past its end.
    #[must_use]
    pub fn in_force(&self, now: OffsetDateTime) -> bool {
        self.lifted_at.is_none() && self.ends_at.is_none_or(|end| end > now)
    }
}

/// The longest network text an address ban keeps: an IPv6 address with its prefix.
const NETWORK_MAX: usize = 49;

/// A switch an admin sets at run time, kept over a restart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerSetting {
    /// Only staff log in: `"1"` while on.
    Locked,
    /// The line every player reads at login.
    Motd,
}

impl ServerSetting {
    fn name(self) -> &'static str {
        match self {
            Self::Locked => "locked",
            Self::Motd => "motd",
        }
    }

    fn action(self) -> &'static str {
        match self {
            Self::Locked => "server.lock",
            Self::Motd => "server.motd",
        }
    }
}

/// Checks a free text of at most `max` characters: not blank, no control characters.
fn check_text(what: &str, text: &str, max: usize) -> Result<()> {
    if text.trim().is_empty() || text.chars().count() > max || text.chars().any(char::is_control) {
        return Err(StoreError::InvalidInput(format!(
            "{what} must be 1 to {max} characters, not blank, without control characters"
        )));
    }
    Ok(())
}

const SANCTION_COLUMNS: &str =
    "id, account_id, kind, channel, reason, created_at, ends_at, lifted_at";

fn sanction_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SanctionRow> {
    let bad = |column: usize, text: &str| {
        rusqlite::Error::FromSqlConversionFailure(
            column,
            rusqlite::types::Type::Text,
            format!("unknown value {text:?}").into(),
        )
    };
    let kind: String = row.get(2)?;
    let channel: Option<String> = row.get(3)?;
    Ok(SanctionRow {
        id: row.get(0)?,
        account: AccountId(row.get(1)?),
        kind: SanctionKind::of_str(&kind).ok_or_else(|| bad(2, &kind))?,
        channel: match channel {
            Some(text) => Some(MuteChannel::of_str(&text).ok_or_else(|| bad(3, &text))?),
            None => None,
        },
        reason: row.get(4)?,
        created_at: row.get::<_, Ts>(5)?.0,
        ends_at: row.get::<_, Option<Ts>>(6)?.map(|ts| ts.0),
        lifted_at: row.get::<_, Option<Ts>>(7)?.map(|ts| ts.0),
    })
}

const REPORT_COLUMNS: &str = "id, reporter_id, reported_id, created_at, resolved_at, outcome";

fn report_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ReportRow> {
    Ok(ReportRow {
        id: row.get(0)?,
        reporter: AccountId(row.get(1)?),
        reported: AccountId(row.get(2)?),
        created_at: row.get::<_, Ts>(3)?.0,
        resolved_at: row.get::<_, Option<Ts>>(4)?.map(|ts| ts.0),
        outcome: row.get(5)?,
    })
}

fn report(conn: &Connection, id: i64) -> Result<ReportRow> {
    conn.query_row(
        &format!("SELECT {REPORT_COLUMNS} FROM spam_reports WHERE id = ?1"),
        [id],
        report_from_row,
    )
    .optional()?
    .ok_or(StoreError::ReportNotFound(id))
}

const NOTE_COLUMNS: &str = "id, account_id, author, text, created_at";

fn note_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<NoteRow> {
    Ok(NoteRow {
        id: row.get(0)?,
        account: AccountId(row.get(1)?),
        author: row.get(2)?,
        text: row.get(3)?,
        created_at: row.get::<_, Ts>(4)?.0,
    })
}

const BAN_COLUMNS: &str = "id, network, account_id, reason, created_at, ends_at, lifted_at";

fn address_ban_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<AddressBanRow> {
    Ok(AddressBanRow {
        id: row.get(0)?,
        network: row.get(1)?,
        account: row.get::<_, Option<i64>>(2)?.map(AccountId),
        reason: row.get(3)?,
        created_at: row.get::<_, Ts>(4)?.0,
        ends_at: row.get::<_, Option<Ts>>(5)?.map(|ts| ts.0),
        lifted_at: row.get::<_, Option<Ts>>(6)?.map(|ts| ts.0),
    })
}

fn address_ban(conn: &Connection, id: i64) -> Result<AddressBanRow> {
    conn.query_row(
        &format!("SELECT {BAN_COLUMNS} FROM address_bans WHERE id = ?1"),
        [id],
        address_ban_from_row,
    )
    .optional()?
    .ok_or(StoreError::AddressBanNotFound(id))
}

/// Checks a network's text: an address or an address with a prefix, as its caller parsed it.
fn check_network(network: &str) -> Result<()> {
    let fits = !network.is_empty()
        && network.len() <= NETWORK_MAX
        && network
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || matches!(byte, b'.' | b':' | b'/'));
    if fits {
        Ok(())
    } else {
        Err(StoreError::InvalidInput(format!(
            "a network must be an address, or an address and a prefix, of at most {NETWORK_MAX} \
             characters"
        )))
    }
}

/// The audit note of an address ban: its id and end, never the address.
fn ban_note(id: i64, ends_at: Option<OffsetDateTime>) -> String {
    match ends_at {
        Some(end) => format!(
            "address ban {id}; until {}",
            ts::format(end).unwrap_or_default()
        ),
        None => format!("address ban {id}; for good"),
    }
}

/// Writes one address ban and its audit row on `tx`.
fn insert_ban(
    tx: &Connection,
    actor: Actor,
    network: &str,
    account: Option<AccountId>,
    reason: &str,
    ends_at: Option<OffsetDateTime>,
) -> Result<AddressBanRow> {
    check_text("a reason", reason, REASON_MAX)?;
    check_network(network)?;
    let now = ts::now();
    if ends_at.is_some_and(|end| end <= now) {
        return Err(StoreError::InvalidInput("the end must be after now".into()));
    }
    tx.execute(
        "INSERT INTO address_bans (network, account_id, reason, created_at, ends_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![network, account, reason, Ts(now), ends_at.map(Ts)],
    )?;
    let id = tx.last_insert_rowid();
    let target = account.map_or_else(|| "server".to_owned(), AccountId::audit_target);
    audit::note(tx, actor, "access.deny", &target, &ban_note(id, ends_at))?;
    address_ban(tx, id)
}

/// Moderation operations; obtained from [`Store::moderation`].
pub struct Moderation<'s> {
    pub(crate) store: &'s mut Store,
}

impl Moderation<'_> {
    /// Makes a sanction of `account`, audited as `account.ban`, `account.mute` or
    /// `session.kick` with its id, end and channel (never its reason, which the row keeps).
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidInput`] for a bad reason or an end not after now;
    /// [`StoreError::AccountNotFound`].
    pub fn sanction(
        &mut self,
        actor: Actor,
        account: AccountId,
        new: &NewSanction<'_>,
    ) -> Result<SanctionRow> {
        check_text("a reason", new.reason, REASON_MAX)?;
        let now = ts::now();
        let ends_at = match new.kind {
            SanctionKind::Kick => Some(now),
            SanctionKind::Ban | SanctionKind::Mute | SanctionKind::Trade => new.ends_at,
        };
        if new.kind != SanctionKind::Kick && ends_at.is_some_and(|end| end <= now) {
            return Err(StoreError::InvalidInput("the end must be after now".into()));
        }
        let channel = match new.kind {
            SanctionKind::Mute => new.channel,
            SanctionKind::Ban | SanctionKind::Kick | SanctionKind::Trade => None,
        };
        let tx = self.store.conn.transaction()?;
        tx.execute(
            "INSERT INTO sanctions (account_id, kind, channel, reason, created_at, ends_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                account,
                new.kind.as_str(),
                channel.map(MuteChannel::as_str),
                new.reason,
                Ts(now),
                ends_at.map(Ts)
            ],
        )
        .map_err(|err| map_account_fk(err, account))?;
        let id = tx.last_insert_rowid();
        let end = match (new.kind, ends_at) {
            (SanctionKind::Kick, _) => String::new(),
            (_, Some(end)) => format!("; until {}", ts::format(end).unwrap_or_default()),
            (_, None) => "; for good".to_owned(),
        };
        let on = channel.map_or_else(String::new, |channel| {
            format!("; {} only", channel.as_str())
        });
        let note = format!("sanction {id}{end}{on}");
        audit::note(
            &tx,
            actor,
            new.kind.action(),
            &account.audit_target(),
            &note,
        )?;
        let row = tx.query_row(
            &format!("SELECT {SANCTION_COLUMNS} FROM sanctions WHERE id = ?1"),
            [id],
            sanction_from_row,
        )?;
        tx.commit()?;
        Ok(row)
    }

    /// Lifts every ban (or every mute, or trade block) of `account` that holds now, audited as
    /// `account.unban`, `account.unmute` or `account.trade_unblock`; returns how many it lifted
    /// (none: nothing written).
    pub fn lift(&mut self, actor: Actor, account: AccountId, kind: SanctionKind) -> Result<usize> {
        let now = ts::now();
        let tx = self.store.conn.transaction()?;
        let lifted = tx.execute(
            "UPDATE sanctions SET lifted_at = ?3
             WHERE account_id = ?1 AND kind = ?2 AND lifted_at IS NULL
               AND (ends_at IS NULL OR ends_at > ?3)",
            params![account, kind.as_str(), Ts(now)],
        )?;
        if lifted > 0 {
            let note = format!("{lifted} lifted");
            audit::note(
                &tx,
                actor,
                kind.lift_action(),
                &account.audit_target(),
                &note,
            )?;
            tx.commit()?;
        }
        Ok(lifted)
    }

    /// The bans (or mutes) of `account` in force at `now`, the one that ends last first.
    pub fn in_force(
        &mut self,
        account: AccountId,
        kind: SanctionKind,
        now: OffsetDateTime,
    ) -> Result<Vec<SanctionRow>> {
        let mut statement = self.store.conn.prepare_cached(&format!(
            "SELECT {SANCTION_COLUMNS} FROM sanctions
             WHERE account_id = ?1 AND kind = ?2 AND lifted_at IS NULL
               AND (ends_at IS NULL OR ends_at > ?3)
             ORDER BY ends_at IS NOT NULL, ends_at DESC, id DESC"
        ))?;
        let rows =
            statement.query_map(params![account, kind.as_str(), Ts(now)], sanction_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Every sanction of `account`, newest first.
    pub fn history(&mut self, account: AccountId) -> Result<Vec<SanctionRow>> {
        let mut statement = self.store.conn.prepare_cached(&format!(
            "SELECT {SANCTION_COLUMNS} FROM sanctions WHERE account_id = ?1 ORDER BY id DESC"
        ))?;
        let rows = statement.query_map([account], sanction_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Files a spam report of `reported` by `reporter`, audited as `chat.report_spam` with the
    /// report's id and the reporter (never the line); returns the report.
    pub fn report(
        &mut self,
        actor: Actor,
        reporter: AccountId,
        reported: AccountId,
    ) -> Result<ReportRow> {
        let tx = self.store.conn.transaction()?;
        tx.execute(
            "INSERT INTO spam_reports (reporter_id, reported_id, created_at) VALUES (?1, ?2, ?3)",
            params![reporter, reported, Ts(ts::now())],
        )
        .map_err(|err| map_account_fk(err, reported))?;
        let id = tx.last_insert_rowid();
        let note = format!("report {id} by {}", reporter.audit_target());
        audit::note(
            &tx,
            actor,
            "chat.report_spam",
            &reported.audit_target(),
            &note,
        )?;
        let row = report(&tx, id)?;
        tx.commit()?;
        Ok(row)
    }

    /// The spam reports, oldest first: those not resolved, or all with `all`.
    pub fn reports(&mut self, all: bool) -> Result<Vec<ReportRow>> {
        let mut statement = self.store.conn.prepare_cached(&format!(
            "SELECT {REPORT_COLUMNS} FROM spam_reports
             WHERE ?1 OR resolved_at IS NULL ORDER BY id"
        ))?;
        let rows = statement.query_map([all], report_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// How many spam reports name `account`: those not resolved, and all.
    pub fn reports_against(&mut self, account: AccountId) -> Result<(u32, u32)> {
        let counted = self.store.conn.query_row(
            "SELECT count(*) FILTER (WHERE resolved_at IS NULL), count(*)
             FROM spam_reports WHERE reported_id = ?1",
            [account],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok(counted)
    }

    /// Resolves report `id` with `outcome` (what the admin did), audited as `reports.resolve`
    /// with the outcome.
    ///
    /// # Errors
    ///
    /// [`StoreError::ReportNotFound`], [`StoreError::ReportResolved`];
    /// [`StoreError::InvalidInput`] for a bad outcome.
    pub fn resolve(&mut self, actor: Actor, id: i64, outcome: &str) -> Result<ReportRow> {
        check_text("an outcome", outcome, OUTCOME_MAX)?;
        let tx = self.store.conn.transaction()?;
        let before = report(&tx, id)?;
        if before.resolved_at.is_some() {
            return Err(StoreError::ReportResolved(id));
        }
        tx.execute(
            "UPDATE spam_reports SET resolved_at = ?2, outcome = ?3 WHERE id = ?1",
            params![id, Ts(ts::now()), outcome],
        )?;
        let note = format!("report {id}: {outcome}");
        audit::note(
            &tx,
            actor,
            "reports.resolve",
            &before.reported.audit_target(),
            &note,
        )?;
        let row = report(&tx, id)?;
        tx.commit()?;
        Ok(row)
    }

    /// Writes a note on `account` by `author`, audited as `account.note` with its id (never its
    /// text).
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidInput`] for a text that is blank, longer than [`NOTE_MAX`] or holds
    /// control characters; [`StoreError::AccountNotFound`].
    pub fn note(
        &mut self,
        actor: Actor,
        account: AccountId,
        author: &str,
        text: &str,
    ) -> Result<NoteRow> {
        check_text("a note", text, NOTE_MAX)?;
        let tx = self.store.conn.transaction()?;
        tx.execute(
            "INSERT INTO account_notes (account_id, author, text, created_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![account, author, text, Ts(ts::now())],
        )
        .map_err(|err| map_account_fk(err, account))?;
        let id = tx.last_insert_rowid();
        let note = format!("note {id}");
        audit::note(&tx, actor, "account.note", &account.audit_target(), &note)?;
        let row = tx.query_row(
            &format!("SELECT {NOTE_COLUMNS} FROM account_notes WHERE id = ?1"),
            [id],
            note_from_row,
        )?;
        tx.commit()?;
        Ok(row)
    }

    /// The notes on `account`, newest first.
    pub fn notes(&mut self, account: AccountId) -> Result<Vec<NoteRow>> {
        let mut statement = self.store.conn.prepare_cached(&format!(
            "SELECT {NOTE_COLUMNS} FROM account_notes WHERE account_id = ?1 ORDER BY id DESC"
        ))?;
        let rows = statement.query_map([account], note_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Keeps that `account` logged in from `address` at `now`. Not audited.
    pub fn logged_in_from(
        &mut self,
        account: AccountId,
        address: &str,
        now: OffsetDateTime,
    ) -> Result<()> {
        self.store
            .conn
            .prepare_cached(
                "INSERT INTO login_addresses (account_id, address, first_seen, last_seen)
                 VALUES (?1, ?2, ?3, ?3)
                 ON CONFLICT (account_id, address)
                 DO UPDATE SET last_seen = ?3, logins = logins + 1",
            )?
            .execute(params![account, address, Ts(now)])
            .map_err(|err| map_account_fk(err, account))?;
        Ok(())
    }

    /// Deletes the addresses last logged in from before `before`; returns how many. Not audited.
    pub fn forget_addresses(&mut self, before: OffsetDateTime) -> Result<usize> {
        Ok(self.store.conn.execute(
            "DELETE FROM login_addresses WHERE last_seen < ?1",
            [Ts(before)],
        )?)
    }

    /// The addresses `account` logged in from, as kept, the latest first.
    pub fn addresses(&mut self, account: AccountId) -> Result<Vec<String>> {
        let mut statement = self.store.conn.prepare_cached(
            "SELECT address FROM login_addresses WHERE account_id = ?1 ORDER BY last_seen DESC",
        )?;
        let rows = statement.query_map([account], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The other accounts that logged in from an address `account` did, the latest seen first.
    pub fn alts(&mut self, account: AccountId) -> Result<Vec<AltRow>> {
        let mut statement = self.store.conn.prepare_cached(
            "SELECT other.account_id, count(*), max(other.last_seen)
             FROM login_addresses own
             JOIN login_addresses other
               ON other.address = own.address AND other.account_id != own.account_id
             WHERE own.account_id = ?1
             GROUP BY other.account_id
             ORDER BY 3 DESC, 1",
        )?;
        let rows = statement.query_map([account], |row| {
            Ok(AltRow {
                account: AccountId(row.get(0)?),
                shared: row.get(1)?,
                last_seen: row.get::<_, Ts>(2)?.0,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Bans the address or network `network` (the caller parsed it), audited as `access.deny`
    /// with the ban's id and end (never the address).
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidInput`] for a bad reason, network text or an end not after now.
    pub fn deny(
        &mut self,
        actor: Actor,
        network: &str,
        reason: &str,
        ends_at: Option<OffsetDateTime>,
    ) -> Result<AddressBanRow> {
        let tx = self.store.conn.transaction()?;
        let row = insert_ban(&tx, actor, network, None, reason, ends_at)?;
        tx.commit()?;
        Ok(row)
    }

    /// Bans every address `account` logged in from, as kept, each audited as [`Self::deny`]'s.
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidInput`] when none is kept, for a bad reason or an end not after now.
    pub fn deny_account(
        &mut self,
        actor: Actor,
        account: AccountId,
        reason: &str,
        ends_at: Option<OffsetDateTime>,
    ) -> Result<Vec<AddressBanRow>> {
        let addresses = self.addresses(account)?;
        if addresses.is_empty() {
            return Err(StoreError::InvalidInput(format!(
                "no address of account {} is kept",
                account.0
            )));
        }
        let tx = self.store.conn.transaction()?;
        let rows = addresses
            .iter()
            .map(|address| insert_ban(&tx, actor, address, Some(account), reason, ends_at))
            .collect::<Result<Vec<_>>>()?;
        tx.commit()?;
        Ok(rows)
    }

    /// Lifts address ban `id`, audited as `access.undeny`.
    ///
    /// # Errors
    ///
    /// [`StoreError::AddressBanNotFound`]; [`StoreError::InvalidInput`] when it does not hold.
    pub fn undeny(&mut self, actor: Actor, id: i64) -> Result<AddressBanRow> {
        let now = ts::now();
        let tx = self.store.conn.transaction()?;
        let before = address_ban(&tx, id)?;
        if !before.in_force(now) {
            return Err(StoreError::InvalidInput(format!(
                "address ban {id} does not hold"
            )));
        }
        tx.execute(
            "UPDATE address_bans SET lifted_at = ?2 WHERE id = ?1",
            params![id, Ts(now)],
        )?;
        let target = before
            .account
            .map_or_else(|| "server".to_owned(), AccountId::audit_target);
        audit::note(
            &tx,
            actor,
            "access.undeny",
            &target,
            &format!("address ban {id} lifted"),
        )?;
        let row = address_ban(&tx, id)?;
        tx.commit()?;
        Ok(row)
    }

    /// The address bans, oldest first: those in force at `now`, or all with `all`.
    pub fn address_bans(&mut self, all: bool, now: OffsetDateTime) -> Result<Vec<AddressBanRow>> {
        let mut statement = self.store.conn.prepare_cached(&format!(
            "SELECT {BAN_COLUMNS} FROM address_bans
             WHERE ?1 OR (lifted_at IS NULL AND (ends_at IS NULL OR ends_at > ?2))
             ORDER BY id"
        ))?;
        let rows = statement.query_map(params![all, Ts(now)], address_ban_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// A server switch's value; `None` when it was never set or was cleared.
    pub fn setting(&mut self, setting: ServerSetting) -> Result<Option<String>> {
        let value = self
            .store
            .conn
            .query_row(
                "SELECT value FROM server_settings WHERE name = ?1",
                [setting.name()],
                |row| row.get(0),
            )
            .optional()?;
        Ok(value)
    }

    /// Sets a server switch to `value`, or clears it with `None`, audited as `server.lock` or
    /// `server.motd` (the note says on or off, set or cleared, never the text).
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidInput`] for a message of the day that is blank, longer than
    /// [`MOTD_MAX`] or holds control characters.
    pub fn set_setting(
        &mut self,
        actor: Actor,
        setting: ServerSetting,
        value: Option<&str>,
    ) -> Result<()> {
        if let (ServerSetting::Motd, Some(text)) = (setting, value) {
            check_text("a message of the day", text, MOTD_MAX)?;
        }
        let tx = self.store.conn.transaction()?;
        match value {
            Some(value) => tx.execute(
                "INSERT INTO server_settings (name, value, set_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT (name) DO UPDATE SET value = ?2, set_at = ?3",
                params![setting.name(), value, Ts(ts::now())],
            )?,
            None => tx.execute(
                "DELETE FROM server_settings WHERE name = ?1",
                [setting.name()],
            )?,
        };
        let note = match (setting, value) {
            (ServerSetting::Locked, Some(_)) => "on",
            (ServerSetting::Locked, None) => "off",
            (ServerSetting::Motd, Some(_)) => "set",
            (ServerSetting::Motd, None) => "cleared",
        };
        audit::note(&tx, actor, setting.action(), "server", note)?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Trade blocks join the sanctions; notes, shared addresses and address bans are kept, and
    /// only the bans in force are listed.
    #[test]
    fn trade_blocks_notes_alts_and_address_bans() {
        let mut store = Store::open_in_memory().unwrap();
        let admin = Actor::Admin { uid: 1, pid: 1 };
        let mut allow = |glyph: &str| store.accounts().allow(admin, glyph, None).unwrap().id;
        let [alpha, beta, gamma] = ["zq-a", "zq-b", "zq-c"].map(&mut allow);
        let now = ts::now();

        let block = NewSanction {
            kind: SanctionKind::Trade,
            channel: None,
            reason: "scam",
            ends_at: None,
        };
        let row = store.moderation().sanction(admin, alpha, &block).unwrap();
        assert!(row.in_force(now) && row.kind == SanctionKind::Trade);
        let held = store.moderation().in_force(alpha, SanctionKind::Trade, now);
        assert_eq!(held.unwrap().len(), 1);
        assert_eq!(
            store
                .moderation()
                .lift(admin, alpha, SanctionKind::Trade)
                .unwrap(),
            1
        );

        let note = store
            .moderation()
            .note(admin, alpha, "uid 1", "warned")
            .unwrap();
        assert_eq!(store.moderation().notes(alpha).unwrap(), [note]);
        assert!(store.moderation().note(admin, alpha, "uid 1", " ").is_err());

        let earlier = now - time::Duration::days(40);
        for (account, address, at) in [
            (alpha, "192.0.2.7", now),
            (beta, "192.0.2.7", now),
            (alpha, "198.51.100.1", earlier),
            (gamma, "198.51.100.1", earlier),
        ] {
            store
                .moderation()
                .logged_in_from(account, address, at)
                .unwrap();
        }
        let alts = store.moderation().alts(alpha).unwrap();
        let linked: Vec<AccountId> = alts.iter().map(|alt| alt.account).collect();
        assert_eq!(linked, [beta, gamma]);
        let before = now - time::Duration::days(30);
        assert_eq!(store.moderation().forget_addresses(before).unwrap(), 2);
        assert_eq!(store.moderation().alts(alpha).unwrap().len(), 1);

        let net = store
            .moderation()
            .deny(admin, "203.0.113.0/24", "abuse", None)
            .unwrap();
        let own = store.moderation().deny_account(admin, alpha, "alt", None);
        assert_eq!(own.unwrap()[0].network, "192.0.2.7");
        assert!(
            store
                .moderation()
                .deny_account(admin, gamma, "alt", None)
                .is_err()
        );
        store.moderation().undeny(admin, net.id).unwrap();
        assert!(store.moderation().undeny(admin, net.id).is_err());
        let held = store.moderation().address_bans(false, ts::now()).unwrap();
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].account, Some(alpha));
        assert_eq!(
            store
                .moderation()
                .address_bans(true, ts::now())
                .unwrap()
                .len(),
            2
        );
    }
}
