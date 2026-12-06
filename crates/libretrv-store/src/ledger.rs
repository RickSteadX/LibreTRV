//! The flow of items and currencies through each account, for tracing a dupe or a scam.
//!
//! Every write of an account's held items ([`crate::items`]) nets what it changes by prefab, against
//! the rows it replaces, into one `item_ledger` row per prefab that rose or fell, named by the path
//! that wrote it ([`ItemSource`]). A move within the account's own containers nets to nothing. A
//! world's saves merge what happened since its last one (loot, crafting, use, admin grants and the
//! rest), so their rows read `world`; the audit log names an admin's grants apart. The rows are kept
//! for as many days as trvd says ([`Ledger::prune`]). The currencies are the append-only
//! `wallet_ledger`'s ([`crate::shop`]), read here alongside.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, params};
use time::OffsetDateTime;

use crate::Store;
use crate::accounts;
use crate::error::Result;
use crate::ids::AccountId;
use crate::items::ItemRow;
use crate::ts::{self, Ts};

/// The path that wrote an item change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemSource {
    /// A world's save of its players' items: loot, crafting, use, chests, admin grants.
    World,
    /// A finished trade ([`crate::Trades::commit`]).
    Trade,
    /// The Marketplace: a listing made, bought, cancelled or claimed.
    Market,
    /// A store purchase ([`crate::Wallets::buy`]).
    Store,
    /// A claim's items ([`crate::Claims::add_marked`]).
    Claim,
    /// An admin's restore of a snapshot ([`crate::Profiles::restore`]).
    Restore,
}

impl ItemSource {
    /// The `source` column's value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::World => "world",
            Self::Trade => "trade",
            Self::Market => "market",
            Self::Store => "store",
            Self::Claim => "claim",
            Self::Restore => "restore",
        }
    }
}

/// Nets what writing `filled` and `emptied` (as [`crate::Items::write`] takes them) does to
/// `account`'s items by prefab, against its rows now, and keeps each prefab that rose or fell, in
/// the caller's transaction and before the write.
pub(crate) fn note(
    conn: &Connection,
    account: AccountId,
    (filled, emptied): (&[ItemRow], &[(u32, u32)]),
    source: ItemSource,
) -> Result<()> {
    let mut after: BTreeMap<(u32, u32), Option<(&str, u32)>> = BTreeMap::new();
    for row in filled {
        after.insert((row.container, row.slot), Some((&row.prefab, row.count)));
    }
    for &slot in emptied {
        after.insert(slot, None);
    }
    let mut held = conn.prepare_cached(
        "SELECT prefab, count FROM items WHERE account_id = ?1 AND container = ?2 AND slot = ?3",
    )?;
    let mut net: BTreeMap<String, i64> = BTreeMap::new();
    for (&(container, slot), now) in &after {
        let before: Option<(String, i64)> = held
            .query_row(params![account, container, slot], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?;
        if let Some((prefab, count)) = before {
            *net.entry(prefab).or_default() -= count;
        }
        if let Some((prefab, count)) = now {
            *net.entry((*prefab).to_owned()).or_default() += i64::from(*count);
        }
    }
    let mut insert = conn.prepare_cached(
        "INSERT INTO item_ledger (account_id, at, prefab, delta, source) VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    let at = Ts(ts::now());
    for (prefab, delta) in net.iter().filter(|(_, delta)| **delta != 0) {
        insert.execute(params![account, at, prefab, delta, source.as_str()])?;
    }
    Ok(())
}

/// One prefab that rose or fell in one write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemFlow {
    /// When.
    pub at: OffsetDateTime,
    /// The item's prefab.
    pub prefab: String,
    /// How many came (above 0) or went (below 0).
    pub delta: i64,
    /// The path that wrote it ([`ItemSource::as_str`]).
    pub source: String,
}

/// One move of a balance ([`crate::shop`]'s ledger).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WalletFlow {
    /// When.
    pub at: OffsetDateTime,
    /// `TWC` (credits) or `TWP` (cubits).
    pub currency: String,
    /// How much came or went.
    pub delta: i64,
    /// Why: `store.purchase`, `wallet.grant`, `market`, ...
    pub reason: String,
    /// The store product that moved it, if one did.
    pub product: Option<String>,
}

/// An account's newest item and currency moves, newest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Flows {
    /// The item ledger's rows.
    pub items: Vec<ItemFlow>,
    /// The wallet ledger's rows.
    pub wallet: Vec<WalletFlow>,
}

/// The flow ledgers; obtained from [`Store::ledger`].
pub struct Ledger<'s> {
    pub(crate) store: &'s mut Store,
}

impl Ledger<'_> {
    /// `account`'s newest `limit` item moves and `limit` currency moves, each newest first; with
    /// `prefab`, only that item's.
    ///
    /// # Errors
    ///
    /// [`crate::StoreError::AccountNotFound`].
    pub fn flows(&self, account: AccountId, prefab: Option<&str>, limit: usize) -> Result<Flows> {
        let conn = &self.store.conn;
        accounts::ensure_exists(conn, account)?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut items = conn.prepare_cached(
            "SELECT at, prefab, delta, source FROM item_ledger
             WHERE account_id = ?1 AND (?2 IS NULL OR prefab = ?2) ORDER BY id DESC LIMIT ?3",
        )?;
        let items = items
            .query_map(params![account, prefab, limit], |row| {
                Ok(ItemFlow {
                    at: row.get::<_, Ts>(0)?.0,
                    prefab: row.get(1)?,
                    delta: row.get(2)?,
                    source: row.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut wallet = conn.prepare_cached(
            "SELECT at, currency, delta, reason, product FROM wallet_ledger
             WHERE account_id = ?1 ORDER BY id DESC LIMIT ?2",
        )?;
        let wallet = wallet
            .query_map(params![account, limit], |row| {
                Ok(WalletFlow {
                    at: row.get::<_, Ts>(0)?.0,
                    currency: row.get(1)?,
                    delta: row.get(2)?,
                    reason: row.get(3)?,
                    product: row.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Flows { items, wallet })
    }

    /// Drops the item moves older than `days` days; returns how many.
    ///
    /// # Errors
    ///
    /// A database error.
    pub fn prune(&mut self, days: u32) -> Result<u64> {
        let before = ts::now() - time::Duration::days(i64::from(days));
        let pruned = (self.store.conn)
            .prepare_cached("DELETE FROM item_ledger WHERE at < ?1")?
            .execute([Ts(before)])?;
        Ok(u64::try_from(pruned).unwrap_or(u64::MAX))
    }
}
