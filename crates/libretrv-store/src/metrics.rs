//! Each account's lifetime counters (`KPlayerMetric` ids with a value) and its leaderboard
//! scores; a counter at 0 has no row. Every write names the account; a board's ranking reads every
//! account's. [`crate::Profiles::reset`] snapshots and removes both. `lb_state` holds the server's
//! `contests_since`, which no profile touches, and the last period end of each board whose contest
//! standing is kept ([`Metrics::keep_standing`]).

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::Store;
use crate::audit::{self, Actor, AuditRecord};
use crate::error::Result;
use crate::ids::AccountId;
use crate::profile::map_account_fk;

/// `account`'s counters that are not 0, by metric.
pub(crate) fn load(conn: &Connection, account: AccountId) -> Result<Vec<(i64, i64)>> {
    let sql = "SELECT metric, value FROM player_metrics WHERE account_id = ?1 ORDER BY metric";
    let mut statement = conn.prepare_cached(sql)?;
    let rows = statement.query_map([account], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// `account`'s counters and scores as its canonical profile holds them, each in key order.
pub(crate) fn canonical(conn: &Connection, account: AccountId) -> Result<(Value, Value)> {
    let sql = "SELECT board, period_ends, score, at FROM board_scores WHERE account_id = ?1
               ORDER BY board, period_ends";
    let mut statement = conn.prepare_cached(sql)?;
    let score = |row: &rusqlite::Row<'_>| {
        let (board, ends, score, at): (i64, i64, f64, i64) =
            (row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?);
        Ok(json!([board, ends, score, at]))
    };
    let scores = statement.query_map([account], score)?;
    let scores = scores.collect::<rusqlite::Result<Vec<Value>>>()?;
    Ok((json!(load(conn, account)?), Value::Array(scores)))
}

/// The last period end whose contest standing of `board` is kept ([`Metrics::keep_standing`]).
fn kept_through(conn: &Connection, board: i64) -> Result<Option<i64>> {
    let sql = "SELECT value FROM lb_state WHERE name = ?1";
    let name = format!("contest_frozen:{board}");
    Ok(conn.query_row(sql, [name], |row| row.get(0)).optional()?)
}

/// One leaderboard score of an account.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Score {
    /// Its board.
    pub board: i64,
    /// Its period's end, Unix ms; 0 for a board that never resets.
    pub period_ends: i64,
    /// The score.
    pub score: f64,
    /// When it last rose, Unix ms.
    pub at: i64,
}

/// What a ranking reads: a counter's values, or a board's scores in one period.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Ranked {
    /// The counter's values.
    Metric(i64),
    /// A board's scores of the period that ends at `period_ends`.
    Board {
        /// The board.
        board: i64,
        /// Its period's end.
        period_ends: i64,
    },
}

/// An account's place on a ranking.
#[derive(Debug, Clone, PartialEq)]
pub struct Standing {
    /// The account.
    pub account: AccountId,
    /// Its display name.
    pub name: Option<String>,
    /// Its score.
    pub score: f64,
    /// When it last rose, Unix ms; 0 for a counter, which keeps no time.
    pub at: i64,
}

/// The accounts' counters; obtained from [`Store::metrics`].
pub struct Metrics<'s> {
    pub(crate) store: &'s mut Store,
}

impl Metrics<'_> {
    /// `account`'s counters that are not 0, by metric.
    pub fn load(&self, account: AccountId) -> Result<Vec<(i64, i64)>> {
        load(&self.store.conn, account)
    }

    /// `account`'s scores of the periods that end after `wall`, and of the boards that never reset.
    pub fn scores(&self, account: AccountId, wall: i64) -> Result<Vec<Score>> {
        let sql = "SELECT board, period_ends, score, at FROM board_scores
                   WHERE account_id = ?1 AND (period_ends = 0 OR period_ends > ?2)";
        let mut statement = self.store.conn.prepare_cached(sql)?;
        let score = |row: &rusqlite::Row<'_>| {
            Ok(Score {
                board: row.get(0)?,
                period_ends: row.get(1)?,
                score: row.get(2)?,
                at: row.get(3)?,
            })
        };
        let rows = statement.query_map(params![account, wall], score)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Every account's score above 0 of `ranked`, unordered.
    pub fn ranking(&self, ranked: Ranked) -> Result<Vec<Standing>> {
        let standing = |row: &rusqlite::Row<'_>| {
            Ok(Standing {
                account: row.get(0)?,
                name: row.get(1)?,
                score: row.get(2)?,
                at: row.get(3)?,
            })
        };
        let conn = &self.store.conn;
        let rows = match ranked {
            Ranked::Metric(metric) => conn
                .prepare_cached(
                    "SELECT m.account_id, a.display_name, m.value, 0 FROM player_metrics m
                     JOIN accounts a ON a.id = m.account_id WHERE m.metric = ?1 AND m.value > 0",
                )?
                .query_map([metric], standing)?
                .collect::<rusqlite::Result<_>>(),
            Ranked::Board { board, period_ends } => conn
                .prepare_cached(
                    "SELECT s.account_id, a.display_name, s.score, s.at FROM board_scores s
                     JOIN accounts a ON a.id = s.account_id
                     WHERE s.board = ?1 AND s.period_ends = ?2 AND s.score > 0",
                )?
                .query_map([board, period_ends], standing)?
                .collect::<rusqlite::Result<_>>(),
        };
        Ok(rows?)
    }

    /// Removes `board`'s scores of the period that ends at `period_ends`, every account's or
    /// `account`'s alone, under one audit row of `actor` (`boards.clear`); returns how many.
    pub fn clear(
        &mut self,
        actor: Actor,
        (board, period_ends): (i64, i64),
        account: Option<AccountId>,
    ) -> Result<usize> {
        let tx = self.store.conn.transaction()?;
        let removed = tx.execute(
            "DELETE FROM board_scores WHERE board = ?1 AND period_ends = ?2
             AND (?3 IS NULL OR account_id = ?3)",
            params![board, period_ends, account],
        )?;
        let target = account.map_or_else(|| format!("board:{board}"), AccountId::audit_target);
        let note = format!("board {board}, the period ending {period_ends}: {removed} rows");
        let record = AuditRecord {
            action: "boards.clear",
            target: Some(&target),
            note: Some(&note),
            ..AuditRecord::default()
        };
        audit::append(&tx, actor, &record)?;
        tx.commit()?;
        Ok(removed)
    }

    /// Since when contests pay: with `now`, the kept value, or `now` kept
    /// when there is none; without, none, any kept one removed.
    pub fn contests_since(&mut self, now: Option<i64>) -> Result<Option<i64>> {
        let conn = &self.store.conn;
        let Some(now) = now else {
            conn.execute("DELETE FROM lb_state WHERE name = 'contests_since'", [])?;
            return Ok(None);
        };
        conn.execute(
            "INSERT OR IGNORE INTO lb_state (name, value) VALUES ('contests_since', ?1)",
            [now],
        )?;
        let sql = "SELECT value FROM lb_state WHERE name = 'contests_since'";
        Ok(Some(conn.query_row(sql, [], |row| row.get(0))?))
    }

    /// Removes the scores and the kept contest standings of the periods that ended before
    /// `before`; returns how many.
    pub fn prune(&mut self, before: i64) -> Result<usize> {
        let tx = self.store.conn.transaction()?;
        let sql = "DELETE FROM board_scores WHERE period_ends != 0 AND period_ends < ?1";
        let scores = tx.execute(sql, [before])?;
        let sql = "DELETE FROM contest_standings WHERE period_ends < ?1";
        let standings = tx.execute(sql, [before])?;
        tx.commit()?;
        Ok(scores + standings)
    }

    /// Whether `board`'s contest standing at the period end `ends` is kept
    /// ([`Metrics::keep_standing`]).
    pub fn standing_kept(&self, board: i64, ends: i64) -> Result<bool> {
        Ok(kept_through(&self.store.conn, board)?.is_some_and(|kept| kept >= ends))
    }

    /// Keeps `rows`, each an account's rank and score, as `board`'s contest standing at the period
    /// end `ends`, in one transaction, unless one is kept for it or a later end: whether these
    /// were kept.
    pub fn keep_standing(
        &mut self,
        board: i64,
        ends: i64,
        rows: &[(AccountId, i64, f64)],
    ) -> Result<bool> {
        let tx = self.store.conn.transaction()?;
        if kept_through(&tx, board)?.is_some_and(|kept| kept >= ends) {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO lb_state (name, value) VALUES (?1, ?2)
             ON CONFLICT (name) DO UPDATE SET value = excluded.value",
            params![format!("contest_frozen:{board}"), ends],
        )?;
        {
            let mut put = tx.prepare_cached(
                "INSERT INTO contest_standings (board, period_ends, account_id, rank, score)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for &(account, rank, score) in rows {
                put.execute(params![board, ends, account, rank, score])
                    .map_err(|err| map_account_fk(err, account))?;
            }
        }
        tx.commit()?;
        Ok(true)
    }

    /// `account`'s rank and score in `board`'s contest standing kept at the period end `ends`;
    /// `None` when it holds none.
    pub fn kept_standing(
        &self,
        board: i64,
        ends: i64,
        account: AccountId,
    ) -> Result<Option<(i64, f64)>> {
        let sql = "SELECT rank, score FROM contest_standings
                   WHERE board = ?1 AND period_ends = ?2 AND account_id = ?3";
        let row = |row: &rusqlite::Row<'_>| Ok((row.get(0)?, row.get(1)?));
        let found = self
            .store
            .conn
            .query_row(sql, params![board, ends, account], row);
        Ok(found.optional()?)
    }

    /// Writes each account's `(metric, value)` counters and its `scores` in one transaction; a
    /// counter of 0 removes its row.
    pub fn upsert(
        &mut self,
        rows: &[(AccountId, Vec<(i64, i64)>)],
        scores: &[(AccountId, Vec<Score>)],
    ) -> Result<()> {
        let tx = self.store.conn.transaction()?;
        {
            let mut score = tx.prepare_cached(
                "INSERT INTO board_scores (board, period_ends, account_id, score, at)
                 VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT (board, period_ends, account_id)
                 DO UPDATE SET score = excluded.score, at = excluded.at",
            )?;
            for (account, scores) in scores {
                for s in scores {
                    score
                        .execute(params![s.board, s.period_ends, account, s.score, s.at])
                        .map_err(|err| map_account_fk(err, *account))?;
                }
            }
            let mut put = tx.prepare_cached(
                "INSERT INTO player_metrics (account_id, metric, value) VALUES (?1, ?2, ?3)
                 ON CONFLICT (account_id, metric) DO UPDATE SET value = excluded.value",
            )?;
            let mut drop = tx.prepare_cached(
                "DELETE FROM player_metrics WHERE account_id = ?1 AND metric = ?2",
            )?;
            for (account, values) in rows {
                for &(metric, value) in values {
                    if value == 0 {
                        drop.execute(params![account, metric])?;
                    } else {
                        put.execute(params![account, metric, value])
                            .map_err(|err| map_account_fk(err, *account))?;
                    }
                }
            }
        }
        tx.commit()?;
        Ok(())
    }
}
