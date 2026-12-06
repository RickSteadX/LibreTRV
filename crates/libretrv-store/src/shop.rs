//! The shop's money and what an account owns of the store (trvd's shop): each account's credits
//! and cubits ([`Wallet`]) and the ledger of every change to them, append-only as the audit log is.
//! A change commits with its ledger row and keeps the balance between 0 and [`BALANCE_MAX`], so an
//! account's rows of a currency sum to its balance; a purchase, or an admin's grant of a product,
//! commits its debit with all it gives ([`Wallets::buy`]), its buy-once key among the account's
//! entitlements ([`Wallets::entitlements`]) and its days of a timed one ([`Timed`], Patron).
//! [`crate::Profiles::reset`] closes the balances with a row each and removes the wallet and the
//! account's entitlements; the ledger keeps all.

use std::collections::BTreeSet;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use time::OffsetDateTime;

use crate::Store;
use crate::accounts;
use crate::audit::{self, Actor, AuditRecord};
use crate::claims::{self, ClaimWrite};
use crate::error::{Result, StoreError};
use crate::ids::AccountId;
use crate::items::{self, ItemRow};
use crate::profile::{self, CollectionEntry};
use crate::ts::{self, Ts};

text_enum! {
    /// A currency of the store, by the code its prices carry (OBSERVED).
    pub enum Currency("currency") {
        /// Credits, the client's 0xA6 field 2 (FACT).
        Credits => "TWC",
        /// Cubits, the client's 0xA6 field 1 (FACT).
        Cubits => "TWP",
    }
}

/// The highest balance: the top of the client's int that holds it (FACT, the 0xA6 fields).
pub const BALANCE_MAX: i64 = 2_147_483_647;

/// The audit action and ledger reason of an admin's [`Wallets::grant`].
pub const WALLET_GRANT_ACTION: &str = "wallet.grant";

/// The ledger reason of a store purchase ([`Wallets::buy`]).
pub const PURCHASE_REASON: &str = "store.purchase";

/// The audit action and ledger reason of an admin's grant of a store product ([`Purchase::admin`]).
pub const STORE_GRANT_ACTION: &str = "store.grant";

/// The ledger reason of a store product an item gives ([`Purchase::used`]): a Credit Pouch's.
pub const ITEM_REASON: &str = "store.item";

/// The ledger reason of what a claim of play gives ([`Purchase::claim`]): a mastery reward's.
pub const CLAIM_REASON: &str = "store.claim";

/// A day, in milliseconds.
const DAY_MS: i64 = 86_400_000;

/// A timed entitlement a purchase lengthens (trvd's Patron): its key, by `days` from its end, or
/// from `now_ms`, Unix milliseconds, when the account holds none that lasts past then.
#[derive(Clone, Copy, Debug)]
pub struct Timed<'a> {
    /// The entitlement.
    pub key: &'a str,
    /// The days it adds.
    pub days: u32,
    /// Now, Unix milliseconds.
    pub now_ms: i64,
}

/// What a store purchase gives, stored with its debit ([`Wallets::buy`]): the collection rows it
/// unlocks, the item slots it fills and empties (as [`crate::Items::write`]), the credits and
/// cubits it adds, its buy-once key, the timed entitlement it lengthens and the profile marks it
/// sets.
#[derive(Clone, Copy, Debug, Default)]
pub struct Purchase<'a> {
    /// The recipes and classes unlocked.
    pub unlocks: &'a [CollectionEntry],
    /// What the filled slots hold now.
    pub filled: &'a [ItemRow],
    /// The emptied slots, `(container, slot)`.
    pub emptied: &'a [(u32, u32)],
    /// The credits it adds.
    pub credits: u32,
    /// The cubits it adds.
    pub cubits: u32,
    /// Its buy-once key, which the account then holds.
    pub once: Option<&'a str>,
    /// The timed entitlement it lengthens.
    pub timed: Option<Timed<'a>>,
    /// The admin who grants it, audited under [`STORE_GRANT_ACTION`]; `None` for a purchase.
    pub admin: Option<Actor>,
    /// Whether an item used up gives it, ledger reason [`ITEM_REASON`].
    pub used: bool,
    /// Whether it is a claim of play or of the Claims window, ledger reason [`CLAIM_REASON`].
    pub claim: bool,
    /// Profile `extra` keys and the values they then hold (trvd's deals a purchase claims, the
    /// mark of a claim paid).
    pub marks: &'a [(&'a str, &'a Value)],
    /// The claims it writes.
    pub claims: &'a [ClaimWrite<'a>],
}

/// An account's balances; both 0 for an account without a wallet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wallet {
    /// Credits ([`Currency::Credits`]).
    pub credits: i64,
    /// Cubits ([`Currency::Cubits`]).
    pub cubits: i64,
}

/// `account`'s wallet; `None` without one.
pub(crate) fn load(conn: &Connection, account: AccountId) -> Result<Option<Wallet>> {
    let mut statement =
        conn.prepare_cached("SELECT credits, cubits FROM wallets WHERE account_id = ?1")?;
    let wallet = |row: &rusqlite::Row<'_>| {
        Ok(Wallet {
            credits: row.get(0)?,
            cubits: row.get(1)?,
        })
    };
    Ok(statement.query_row([account], wallet).optional()?)
}

/// Moves `account`'s `currency` by `delta` for `reason` (and `product`, the store product that
/// moved it) with its ledger row, in the caller's transaction, which an error must roll back: a
/// credit above 0 if the balance stays within [`BALANCE_MAX`], below it a debit if the balance
/// holds it. Returns the wallet after it.
pub(crate) fn apply(
    conn: &Connection,
    account: AccountId,
    (currency, delta): (Currency, i64),
    reason: &str,
    product: Option<&str>,
) -> Result<Wallet> {
    if delta == 0 || delta.unsigned_abs() > BALANCE_MAX.unsigned_abs() {
        return Err(StoreError::InvalidInput(format!(
            "a wallet change moves a balance by 1 to {BALANCE_MAX} either way"
        )));
    }
    let column = match currency {
        Currency::Credits => "credits",
        Currency::Cubits => "cubits",
    };
    conn.prepare_cached("INSERT INTO wallets (account_id) VALUES (?1) ON CONFLICT DO NOTHING")?
        .execute([account])?;
    let moved = conn
        .prepare_cached(&format!(
            "UPDATE wallets SET {column} = {column} + ?2
             WHERE account_id = ?1 AND {column} + ?2 BETWEEN 0 AND ?3"
        ))?
        .execute(params![account, delta, BALANCE_MAX])?;
    if moved == 0 && delta < 0 {
        return Err(StoreError::InsufficientFunds { account, currency });
    }
    if moved == 0 {
        return Err(StoreError::BalanceOutOfRange { account, currency });
    }
    conn.prepare_cached(
        "INSERT INTO wallet_ledger (account_id, at, currency, delta, reason, product)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?
    .execute(params![
        account,
        Ts(ts::now()),
        currency,
        delta,
        reason,
        product
    ])?;
    Ok(load(conn, account)?.unwrap_or_default())
}

/// Closes `account`'s shop for `reason` (a profile reset): a ledger row takes each balance that is
/// not 0 back to 0, and its wallet and entitlements go. Returns the rows removed from `wallets` and
/// from `account_entitlements`.
pub(crate) fn close(conn: &Connection, account: AccountId, reason: &str) -> Result<(u64, u64)> {
    let wallet = load(conn, account)?.unwrap_or_default();
    for (currency, balance) in [
        (Currency::Credits, wallet.credits),
        (Currency::Cubits, wallet.cubits),
    ] {
        if balance != 0 {
            apply(conn, account, (currency, -balance), reason, None)?;
        }
    }
    let delete = |table: &str| -> Result<u64> {
        let sql = format!("DELETE FROM {table} WHERE account_id = ?1");
        Ok(u64::try_from(conn.execute(&sql, [account])?).unwrap_or(u64::MAX))
    };
    Ok((delete("wallets")?, delete("account_entitlements")?))
}

/// The Unix milliseconds of `at`.
fn unix_ms(at: OffsetDateTime) -> i64 {
    i64::try_from(at.unix_timestamp_nanos() / 1_000_000).unwrap_or(i64::MAX)
}

/// The time `ms` Unix milliseconds name.
fn at_ms(ms: i64) -> Result<Ts> {
    let at = OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000);
    at.map(Ts)
        .map_err(|_| StoreError::InvalidInput("a time out of range".into()))
}

/// When `account`'s entitlement `key` ends, Unix milliseconds; `None` when none with an end.
fn ends(conn: &Connection, account: AccountId, key: &str) -> Result<Option<i64>> {
    let mut statement = conn.prepare_cached(
        "SELECT ends_at FROM account_entitlements WHERE account_id = ?1 AND entitlement = ?2",
    )?;
    let end: Option<Option<Ts>> = statement
        .query_row(params![account, key], |row| row.get(0))
        .optional()?;
    Ok(end.flatten().map(|Ts(at)| unix_ms(at)))
}

/// Lengthens `account`'s timed entitlement as `timed` says, in the caller's transaction.
fn lengthen(conn: &Connection, account: AccountId, timed: Timed<'_>) -> Result<()> {
    let from = ends(conn, account, timed.key)?.filter(|end| *end > timed.now_ms);
    let days = i64::from(timed.days) * DAY_MS;
    let end = from.unwrap_or(timed.now_ms).saturating_add(days);
    conn.prepare_cached(
        "INSERT INTO account_entitlements (account_id, entitlement, count, ends_at)
         VALUES (?1, ?2, 1, ?3)
         ON CONFLICT (account_id, entitlement) DO UPDATE SET ends_at = excluded.ends_at",
    )?
    .execute(params![account, timed.key, at_ms(end)?])?;
    Ok(())
}

/// `account`'s entitlements as canonical JSON rows, by id.
pub(crate) fn entitlements_json(conn: &Connection, account: AccountId) -> Result<Value> {
    let mut statement = conn.prepare_cached(
        "SELECT entitlement, count, ends_at FROM account_entitlements
         WHERE account_id = ?1 ORDER BY entitlement",
    )?;
    let rows = statement
        .query_map([account], |row| {
            let (id, count, ends): (String, i64, Option<String>) =
                (row.get(0)?, row.get(1)?, row.get(2)?);
            Ok(json!({"entitlement": id, "count": count, "ends_at": ends}))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Value::Array(rows))
}

/// The shop's money; obtained from [`Store::wallets`].
pub struct Wallets<'s> {
    pub(crate) store: &'s mut Store,
}

impl Wallets<'_> {
    /// `account`'s wallet.
    pub fn get(&self, account: AccountId) -> Result<Wallet> {
        accounts::ensure_exists(&self.store.conn, account)?;
        Ok(load(&self.store.conn, account)?.unwrap_or_default())
    }

    /// When `account`'s timed entitlement `key` ends, Unix milliseconds; `None` when it holds none.
    pub fn ends(&self, account: AccountId, key: &str) -> Result<Option<i64>> {
        ends(&self.store.conn, account, key)
    }

    /// Removes `account`'s timed entitlement `key` if it ended by `now_ms`, Unix milliseconds;
    /// whether it did.
    pub fn expire(&mut self, account: AccountId, key: &str, now_ms: i64) -> Result<bool> {
        let removed = self.store.conn.execute(
            "DELETE FROM account_entitlements
             WHERE account_id = ?1 AND entitlement = ?2 AND ends_at <= ?3",
            params![account, key, at_ms(now_ms)?],
        )?;
        Ok(removed > 0)
    }

    /// The entitlements `account` holds: its buy-once keys and its timed ones.
    pub fn entitlements(&self, account: AccountId) -> Result<BTreeSet<String>> {
        let mut statement = self
            .store
            .conn
            .prepare_cached("SELECT entitlement FROM account_entitlements WHERE account_id = ?1")?;
        let keys = statement.query_map([account], |row| row.get(0))?;
        Ok(keys.collect::<rusqlite::Result<_>>()?)
    }

    /// `account`'s purchase of the store product `product` for `price` in `currency`, or an
    /// admin's grant of it ([`Purchase::admin`], audited): the debit with its ledger row (reason
    /// [`PURCHASE_REASON`], an admin's [`STORE_GRANT_ACTION`]), none for a price of 0, and all
    /// `purchase` gives, its claim's mark and its days among it, in one transaction; returns the
    /// wallet after it.
    ///
    /// # Errors
    ///
    /// [`StoreError::AccountNotFound`], [`StoreError::InsufficientFunds`] when the balance does not
    /// hold the price, [`StoreError::BalanceOutOfRange`] when the credits added pass
    /// [`BALANCE_MAX`], [`StoreError::InvalidInput`] for a row out of range, and the database's
    /// error for a buy-once key held already; nothing is written then.
    pub fn buy(
        &mut self,
        account: AccountId,
        product: &str,
        (currency, price): (Currency, u32),
        purchase: &Purchase<'_>,
    ) -> Result<Wallet> {
        let reason = match purchase {
            Purchase { admin: Some(_), .. } => STORE_GRANT_ACTION,
            Purchase { used: true, .. } => ITEM_REASON,
            Purchase { claim: true, .. } => CLAIM_REASON,
            _ => PURCHASE_REASON,
        };
        let tx = self.store.conn.transaction()?;
        accounts::ensure_exists(&tx, account)?;
        if price != 0 {
            let debit = (currency, -i64::from(price));
            apply(&tx, account, debit, reason, Some(product))?;
        }
        for (currency, amount) in [
            (Currency::Credits, purchase.credits),
            (Currency::Cubits, purchase.cubits),
        ] {
            if amount != 0 {
                let credit = (currency, i64::from(amount));
                apply(&tx, account, credit, reason, Some(product))?;
            }
        }
        for &(key, value) in purchase.marks {
            profile::set_extra(&tx, account, key, value.clone())?;
        }
        for write in purchase.claims {
            match *write {
                ClaimWrite::Add(claim) => claims::insert(&tx, account, claim).map(drop)?,
                ClaimWrite::Set { id, state, at } => claims::set(&tx, account, id, state, at)?,
            }
        }
        if let Some(key) = purchase.once {
            tx.execute(
                "INSERT INTO account_entitlements (account_id, entitlement, count) VALUES (?1, ?2, 1)",
                params![account, key],
            )?;
        }
        if let Some(timed) = purchase.timed {
            lengthen(&tx, account, timed)?;
        }
        for unlock in purchase.unlocks {
            profile::validate_collection(unlock)?;
            profile::write_collection(&tx, account, unlock, true)?;
        }
        items::write(
            &tx,
            account,
            purchase.filled,
            purchase.emptied,
            crate::ItemSource::Store,
        )?;
        if let Some(actor) = purchase.admin {
            let target = account.audit_target();
            let record = AuditRecord {
                action: STORE_GRANT_ACTION,
                target: Some(&target),
                note: Some(product),
                ..AuditRecord::default()
            };
            audit::append(&tx, actor, &record)?;
        }
        let wallet = load(&tx, account)?.unwrap_or_default();
        tx.commit()?;
        Ok(wallet)
    }

    /// An admin's credit of `delta` `currency` to `account`, or below 0 its debit if the balance
    /// holds it, with its ledger row (reason [`WALLET_GRANT_ACTION`]) and audit row in one
    /// transaction; returns the wallet after it.
    ///
    /// # Errors
    ///
    /// [`StoreError::AccountNotFound`], [`StoreError::InsufficientFunds`] for a balance it would
    /// take below 0, [`StoreError::BalanceOutOfRange`] for one past [`BALANCE_MAX`],
    /// [`StoreError::InvalidInput`] for a `delta` of 0 or past [`BALANCE_MAX`]; nothing is written
    /// then.
    pub fn grant(
        &mut self,
        actor: Actor,
        account: AccountId,
        currency: Currency,
        delta: i64,
    ) -> Result<Wallet> {
        let tx = self.store.conn.transaction()?;
        accounts::ensure_exists(&tx, account)?;
        let wallet = apply(&tx, account, (currency, delta), WALLET_GRANT_ACTION, None)?;
        let (target, note) = (account.audit_target(), format!("{delta:+} {currency}"));
        let record = AuditRecord {
            action: WALLET_GRANT_ACTION,
            target: Some(&target),
            note: Some(&note),
            ..AuditRecord::default()
        };
        audit::append(&tx, actor, &record)?;
        tx.commit()?;
        Ok(wallet)
    }
}
