//! Friends and ignores: each account's view of another, one row per side (migration 0036). A
//! friend request holds an [`Relation::Outgoing`] row on the asker's side and an
//! [`Relation::Incoming`] one on the other's; a friendship a [`Relation::Friend`] row on each; an
//! ignore only the ignorer's [`Relation::Ignored`] row, which nothing the other does removes.
//! Every change is one transaction. The names an account goes by are trvd's
//! (`Player<local id>` for one without a display name); [`Friends::named`] finds one by its name.

use rusqlite::{Connection, OptionalExtension, params};

use crate::Store;
use crate::error::Result;
use crate::ids::AccountId;
use crate::profile::map_account_fk;

/// One side's view of another account: the client's SOCIAL_ENTRY f8.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Relation {
    /// A friend request the other sent, waiting for this side's answer (1).
    Incoming,
    /// A friend request this side sent (2).
    Outgoing,
    /// Friends (3).
    Friend,
    /// Ignored by this side (6).
    Ignored,
}

impl Relation {
    /// Its number, as the row and the client keep it.
    #[must_use]
    pub fn code(self) -> i64 {
        match self {
            Self::Incoming => 1,
            Self::Outgoing => 2,
            Self::Friend => 3,
            Self::Ignored => 6,
        }
    }

    /// The relation of number `code`, if it is one a row holds.
    #[must_use]
    pub fn of_code(code: i64) -> Option<Self> {
        match code {
            1 => Some(Self::Incoming),
            2 => Some(Self::Outgoing),
            3 => Some(Self::Friend),
            6 => Some(Self::Ignored),
            _ => None,
        }
    }
}

/// One row of an account's list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FriendRow {
    /// The other account.
    pub other: AccountId,
    /// How this account sees it.
    pub relation: Relation,
    /// When the row took this relation, Unix seconds.
    pub since: i64,
}

/// What a removal did ([`Friends::remove`]): each side's relation before it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Removed {
    /// The asker's row before, `None` when it had none.
    pub own: Option<Relation>,
    /// The other's row before, `None` when it had none; an [`Relation::Ignored`] row stays.
    pub other: Option<Relation>,
}

/// Friends and ignore operations; obtained from [`Store::friends`].
pub struct Friends<'s> {
    pub(crate) store: &'s mut Store,
}

fn relation(conn: &Connection, account: AccountId, other: AccountId) -> Result<Option<Relation>> {
    let code: Option<i64> = conn
        .query_row(
            "SELECT state FROM friends WHERE account_id = ?1 AND other_id = ?2",
            params![account, other],
            |row| row.get(0),
        )
        .optional()?;
    Ok(code.and_then(Relation::of_code))
}

fn put(
    conn: &Connection,
    account: AccountId,
    other: AccountId,
    relation: Relation,
    now: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO friends (account_id, other_id, state, since) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (account_id, other_id) DO UPDATE SET state = excluded.state, since = excluded.since",
        params![account, other, relation.code(), now],
    )
    .map_err(|err| map_account_fk(err, account))?;
    Ok(())
}

fn delete(conn: &Connection, account: AccountId, other: AccountId) -> Result<()> {
    conn.execute(
        "DELETE FROM friends WHERE account_id = ?1 AND other_id = ?2",
        params![account, other],
    )?;
    Ok(())
}

impl Friends<'_> {
    /// `account`'s whole list, by the other account's id.
    pub fn list(&self, account: AccountId) -> Result<Vec<FriendRow>> {
        let mut stmt = self.store.conn.prepare_cached(
            "SELECT other_id, state, since FROM friends WHERE account_id = ?1 ORDER BY other_id",
        )?;
        let rows = stmt.query_map([account], |row| {
            Ok((
                row.get::<_, AccountId>(0)?,
                row.get::<_, i64>(1)?,
                row.get(2)?,
            ))
        })?;
        let mut list = Vec::new();
        for row in rows {
            let (other, code, since) = row?;
            if let Some(relation) = Relation::of_code(code) {
                list.push(FriendRow {
                    other,
                    relation,
                    since,
                });
            }
        }
        Ok(list)
    }

    /// How `account` sees `other`, `None` when its list does not hold it.
    pub fn relation(&self, account: AccountId, other: AccountId) -> Result<Option<Relation>> {
        relation(&self.store.conn, account, other)
    }

    /// The accounts whose lists hold `other` as `relation`, by id.
    pub fn holders(&self, other: AccountId, relation: Relation) -> Result<Vec<AccountId>> {
        let mut stmt = self.store.conn.prepare_cached(
            "SELECT account_id FROM friends WHERE other_id = ?1 AND state = ?2 ORDER BY account_id",
        )?;
        let rows = stmt.query_map(params![other, relation.code()], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// How many rows of `account`'s list are `relation`.
    pub fn count(&self, account: AccountId, relation: Relation) -> Result<usize> {
        let count: i64 = self.store.conn.query_row(
            "SELECT count(*) FROM friends WHERE account_id = ?1 AND state = ?2",
            params![account, relation.code()],
            |row| row.get(0),
        )?;
        Ok(usize::try_from(count).unwrap_or_default())
    }

    /// `from`'s friend request to `to` at `now`: `from`'s row becomes [`Relation::Outgoing`],
    /// `to`'s [`Relation::Incoming`]. The caller has judged it (an ignore of either side, a
    /// friendship or a request already there refuse it).
    pub fn request(&mut self, from: AccountId, to: AccountId, now: i64) -> Result<()> {
        let tx = self.store.conn.transaction()?;
        put(&tx, from, to, Relation::Outgoing, now)?;
        put(&tx, to, from, Relation::Incoming, now)?;
        tx.commit()?;
        Ok(())
    }

    /// `account` accepts `other`'s request at `now`: both rows become [`Relation::Friend`].
    /// `false`, nothing written, when `account`'s row for `other` is no [`Relation::Incoming`]
    /// or `other` no longer asks.
    pub fn accept(&mut self, account: AccountId, other: AccountId, now: i64) -> Result<bool> {
        let tx = self.store.conn.transaction()?;
        let asked = relation(&tx, account, other)? == Some(Relation::Incoming)
            && relation(&tx, other, account)? == Some(Relation::Outgoing);
        if asked {
            put(&tx, account, other, Relation::Friend, now)?;
            put(&tx, other, account, Relation::Friend, now)?;
            tx.commit()?;
        }
        Ok(asked)
    }

    /// `account` drops `other` from its list (a decline, a cancel, a removal or an unignore):
    /// its own row goes, and the other's too unless it is an ignore.
    pub fn remove(&mut self, account: AccountId, other: AccountId) -> Result<Removed> {
        let tx = self.store.conn.transaction()?;
        let removed = Removed {
            own: relation(&tx, account, other)?,
            other: relation(&tx, other, account)?,
        };
        delete(&tx, account, other)?;
        if removed
            .other
            .is_some_and(|other| other != Relation::Ignored)
        {
            delete(&tx, other, account)?;
        }
        tx.commit()?;
        Ok(removed)
    }

    /// `account` ignores `other` at `now`: its row becomes [`Relation::Ignored`], ending a
    /// friendship or a request; the other's row goes unless it is an ignore too. Returns the
    /// other's row before.
    pub fn ignore(
        &mut self,
        account: AccountId,
        other: AccountId,
        now: i64,
    ) -> Result<Option<Relation>> {
        let tx = self.store.conn.transaction()?;
        let before = relation(&tx, other, account)?;
        put(&tx, account, other, Relation::Ignored, now)?;
        if before.is_some_and(|before| before != Relation::Ignored) {
            delete(&tx, other, account)?;
        }
        tx.commit()?;
        Ok(before)
    }

    /// The account whose name is `name` without regard to ASCII case: its display name, or
    /// `Player<local id>` for one without (trvd's names), with that name as it is spelt.
    pub fn named(&self, name: &str) -> Result<Option<(AccountId, String)>> {
        let name = name.trim();
        if name.is_empty() {
            return Ok(None);
        }
        let conn = &self.store.conn;
        let shown: Option<(AccountId, String)> = conn
            .query_row(
                "SELECT id, display_name FROM accounts
                 WHERE display_name = ?1 COLLATE NOCASE ORDER BY id LIMIT 1",
                [name],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if shown.is_some() {
            return Ok(shown);
        }
        let digits = name
            .get(..6)
            .filter(|head| head.eq_ignore_ascii_case("player"))
            .and_then(|_| name.get(6..))
            .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|id| id.parse::<i64>().ok());
        let Some(id) = digits else {
            return Ok(None);
        };
        let unnamed: Option<AccountId> = conn
            .query_row(
                "SELECT id FROM accounts WHERE id = ?1 AND coalesce(display_name, '') = ''",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(unnamed.map(|account| (account, format!("Player{}", account.0))))
    }

    /// The names of `accounts` as [`Friends::named`] finds them, in their order; one gone gives
    /// `None`.
    pub fn names(&self, accounts: &[AccountId]) -> Result<Vec<Option<String>>> {
        let mut stmt = self
            .store
            .conn
            .prepare_cached("SELECT display_name FROM accounts WHERE id = ?1")?;
        let mut names = Vec::with_capacity(accounts.len());
        for &account in accounts {
            let shown: Option<Option<String>> =
                stmt.query_row([account], |row| row.get(0)).optional()?;
            names.push(shown.map(|name| match name {
                Some(name) if !name.is_empty() => name,
                _ => format!("Player{}", account.0),
            }));
        }
        Ok(names)
    }
}
