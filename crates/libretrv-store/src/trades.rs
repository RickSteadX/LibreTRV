//! Player trades: the held item state every move between owners writes, and the log of finished
//! trades.
//!
//! A trade or a Marketplace action moves items between owners, and the world has noted moves of
//! its own that the flush has not written yet. So every such call takes a [`Held`]: the slots of
//! any number of accounts ([`HeldRows`], as [`crate::Items::write`] takes them) and of chests'
//! storage ([`HeldChest`]: a placed object's, as [`crate::ChestItems::write`] takes it, or a
//! club's, as [`crate::ClubChestItems::write`] does), written in the call's one transaction with
//! its log rows, all or none. A crash before the commit leaves every
//! item where the store last had it; after it, where the trade put it. [`Trades::commit`] writes a
//! finished trade: its held state, one `trade_log` row naming the two accounts and what each gave
//! ([`MovedStack`]), and one audit row. `trade_log` is append-only and outlives a profile reset.

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;

use crate::Store;
use crate::accounts;
use crate::audit::{self, Actor};
use crate::error::{Result, StoreError};
use crate::ids::{AccountId, ClubId, ObjectId};
use crate::items::{self, ChestRow, ItemRow, MAX_ITEM_PREFAB};
use crate::ledger::ItemSource;
use crate::ts::{self, Ts};

/// The audit action of a finished trade ([`Trades::commit`]).
pub const TRADE_ACTION: &str = "trade.done";

/// Some of an account's slots, as [`crate::Items::write`] takes them.
#[derive(Clone, Copy, Debug)]
pub struct HeldRows<'a> {
    /// The account.
    pub account: AccountId,
    /// What the filled slots hold now.
    pub filled: &'a [ItemRow],
    /// The emptied slots, `(container, slot)`.
    pub emptied: &'a [(u32, u32)],
}

/// Whose storage a chest's slots are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChestStorage {
    /// A placed object's own ([`crate::ChestItems`]).
    Placed(ObjectId),
    /// A club's Club Chest, or its officer chest with `officer` ([`crate::ClubChestItems`]).
    Club {
        /// The club.
        club: ClubId,
        /// Whether it is the officer chest.
        officer: bool,
    },
}

/// Some of a chest's slots, as [`crate::ChestItems::write`] and [`crate::ClubChestItems::write`]
/// take them.
#[derive(Clone, Copy, Debug)]
pub struct HeldChest<'a> {
    /// Whose storage.
    pub storage: ChestStorage,
    /// What the filled slots hold now.
    pub filled: &'a [ChestRow],
    /// The emptied slots.
    pub emptied: &'a [u32],
}

/// The item state a move between owners writes with it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Held<'a> {
    /// The accounts' slots.
    pub players: &'a [HeldRows<'a>],
    /// The chests' slots.
    pub chests: &'a [HeldChest<'a>],
}

/// A stack one side of a trade gave, as the trade log keeps it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MovedStack {
    /// The item's prefab.
    pub prefab: String,
    /// How many, at least 1.
    pub count: u32,
    /// What the item holds beyond its prefab; `None` for a plain item.
    pub data: Option<Value>,
}

/// A finished trade ([`Trades::recent`]).
#[derive(Clone, Debug, PartialEq)]
pub struct TradeEntry {
    /// The `trade_log` row.
    pub id: i64,
    /// When it was written (UTC).
    pub at: OffsetDateTime,
    /// The two accounts, the initiator first.
    pub between: [AccountId; 2],
    /// What each gave the other, in `between`'s order.
    pub gave: [Vec<MovedStack>; 2],
}

/// Writes `held` in the caller's transaction, which an error must roll back.
pub(crate) fn write_held(conn: &Connection, held: &Held<'_>, source: ItemSource) -> Result<()> {
    for rows in held.players {
        accounts::ensure_exists(conn, rows.account)?;
        items::write(conn, rows.account, rows.filled, rows.emptied, source)?;
    }
    for chest in held.chests {
        let (filled, emptied) = (chest.filled, chest.emptied);
        match chest.storage {
            ChestStorage::Placed(object) => items::write_chest(conn, object, filled, emptied)?,
            ChestStorage::Club { club, officer } => {
                items::write_club_chest(conn, club, officer, filled, emptied)?;
            }
        }
    }
    Ok(())
}

fn check(stacks: &[MovedStack]) -> Result<()> {
    let bad = |stack: &MovedStack| {
        stack.count == 0 || stack.prefab.is_empty() || stack.prefab.len() > MAX_ITEM_PREFAB
    };
    if stacks.iter().any(bad) {
        return Err(StoreError::InvalidInput(format!(
            "a traded stack names a prefab of 1 to {MAX_ITEM_PREFAB} bytes and at least 1 item"
        )));
    }
    Ok(())
}

fn to_json(stacks: &[MovedStack]) -> Result<String> {
    serde_json::to_string(stacks).map_err(|err| {
        StoreError::InvalidInput(format!("a traded stack does not serialise: {err}"))
    })
}

fn from_json(text: &str) -> rusqlite::Result<Vec<MovedStack>> {
    serde_json::from_str(text).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(err))
    })
}

/// Player trades; obtained from [`Store::trades`].
pub struct Trades<'s> {
    pub(crate) store: &'s mut Store,
}

impl Trades<'_> {
    /// A finished trade between `between[0]` (the initiator) and `between[1]`, in one
    /// transaction: `held` (both traders' rows among it), the `trade_log` row of what each gave,
    /// and an audit row ([`TRADE_ACTION`], target the initiator, a note naming the partner and the
    /// stack counts only). Returns the `trade_log` row's id.
    ///
    /// # Errors
    ///
    /// [`StoreError::AccountNotFound`], [`StoreError::ObjectNotFound`],
    /// [`StoreError::InvalidInput`] for one account on both sides or a row out of range; nothing
    /// is written then.
    pub fn commit(
        &mut self,
        held: &Held<'_>,
        between: [AccountId; 2],
        gave: [&[MovedStack]; 2],
    ) -> Result<i64> {
        let [a, b] = between;
        if a == b {
            return Err(StoreError::InvalidInput(
                "a trade is between two accounts".into(),
            ));
        }
        check(gave[0])?;
        check(gave[1])?;
        let tx = self.store.conn.transaction()?;
        accounts::ensure_exists(&tx, a)?;
        accounts::ensure_exists(&tx, b)?;
        write_held(&tx, held, ItemSource::Trade)?;
        tx.execute(
            "INSERT INTO trade_log (at, account_a, account_b, gave_a, gave_b)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![Ts(ts::now()), a, b, to_json(gave[0])?, to_json(gave[1])?],
        )?;
        let id = tx.last_insert_rowid();
        let note = format!(
            "with {}, gave {} stacks, got {}",
            b.audit_target(),
            gave[0].len(),
            gave[1].len()
        );
        audit::note(&tx, Actor::server(), TRADE_ACTION, &a.audit_target(), &note)?;
        tx.commit()?;
        Ok(id)
    }

    /// The last `limit` finished trades, newest first; with `account`, only those it was in.
    pub fn recent(&self, account: Option<AccountId>, limit: usize) -> Result<Vec<TradeEntry>> {
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut statement = self.store.conn.prepare_cached(
            "SELECT id, at, account_a, account_b, gave_a, gave_b FROM trade_log
             WHERE ?1 IS NULL OR account_a = ?1 OR account_b = ?1
             ORDER BY id DESC LIMIT ?2",
        )?;
        let entries = statement
            .query_map(params![account, limit], |row| {
                Ok(TradeEntry {
                    id: row.get(0)?,
                    at: row.get::<_, Ts>(1)?.0,
                    between: [row.get(2)?, row.get(3)?],
                    gave: [
                        from_json(&row.get::<_, String>(4)?)?,
                        from_json(&row.get::<_, String>(5)?)?,
                    ],
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(entries)
    }
}
