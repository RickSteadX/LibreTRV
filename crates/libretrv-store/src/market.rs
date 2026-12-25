//! The Marketplace: one market for the server, its listings and the log of their events.

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::Store;
use crate::accounts;
use crate::audit::{self, Actor};
use crate::encoding::{self, json_column, json_param};
use crate::error::{Result, StoreError};
use crate::ids::AccountId;
use crate::items::MAX_ITEM_PREFAB;
use crate::shop::{self, Currency};
use crate::trades::{Held, write_held};
use crate::ts::{self, Ts};

/// The audit action of an admin's cancel ([`Market::admin_cancel`]).
pub const MARKET_CANCEL_ACTION: &str = "market.cancel";

/// The wallet ledger's reason for a Credit Pouch bought on the market ([`Market::buy`]).
pub const MARKET_REASON: &str = "market";

/// The listing slots a seller has, the client's 36 (0x290 f0).
pub const LISTING_SLOTS: u32 = 36;

/// The most items one listing holds (the client's 9,999).
pub const MAX_LISTING_COUNT: u32 = 9_999;

/// The highest total price (the client's 50,000,000).
pub const MAX_LISTING_PRICE: i64 = 50_000_000;

/// Why a market call changed nothing ([`StoreError::Market`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MarketError {
    /// No listing has this id.
    #[error("no such listing")]
    NotFound,
    /// The listing was sold, changed or taken away first, or its slot is used.
    #[error("the listing is taken")]
    Taken,
    /// The listing is not in the state the call needs (not sold for a claim, not expired for a
    /// reclaim, not open for a cancel).
    #[error("the listing is not in the state the call needs")]
    WrongState,
}

text_enum! {
    /// A listing's stored state.
    pub enum ListingState("listing state") {
        /// Up for sale; expired once `ends_at` has passed.
        Open => "open",
        /// Bought; the seller claims what it is owed.
        Sold => "sold",
        /// Cancelled by an admin; the seller claims it back with its fee.
        Revoked => "revoked",
    }
}

/// One used listing slot.
#[derive(Clone, Debug, PartialEq)]
pub struct Listing {
    /// Its id, 36 characters (the client's lowercase UUID form).
    pub id: String,
    pub seller: AccountId,
    /// The seller's listing slot, below [`LISTING_SLOTS`].
    pub slot: u32,
    /// The item's prefab.
    pub prefab: String,
    /// How many, 1 to [`MAX_LISTING_COUNT`].
    pub count: u32,
    /// What the item holds beyond its prefab, decay clocks included; `None` for a plain item.
    pub data: Option<Value>,
    /// The currency's item prefab.
    pub currency: String,
    /// The total price, 1 to [`MAX_LISTING_PRICE`].
    pub price: i64,
    /// The fee the seller paid.
    pub fee: i64,
    /// When it was listed, Unix milliseconds.
    pub listed_at: i64,
    /// When it ends, Unix milliseconds.
    pub ends_at: i64,
    pub state: ListingState,
    /// Who bought it.
    pub buyer: Option<AccountId>,
    /// When it was bought, Unix milliseconds.
    pub sold_at: Option<i64>,
    /// What the seller claims: the price less the cut plus the fee once sold, the fee once
    /// revoked, else 0.
    pub owed: i64,
}

impl Listing {
    /// Whether it is open and past its end at `now`, Unix milliseconds.
    pub fn expired(&self, now: i64) -> bool {
        self.state == ListingState::Open && self.ends_at <= now
    }
}

/// A search of the market ([`Market::search`]).
#[derive(Clone, Copy, Debug)]
pub struct Query<'a> {
    /// Only listings in this currency.
    pub currency: Option<&'a str>,
    /// Only listings of these prefabs; every prefab when empty.
    pub items: &'a [String],
    /// Only listings listed at this time or before, Unix milliseconds (shown to others).
    pub shown_before: i64,
    /// Now, Unix milliseconds: only listings that end after it.
    pub now: i64,
    /// Who asks: its own listings are left out.
    pub viewer: AccountId,
    /// The most listings returned.
    pub limit: usize,
}

/// What a buyer saw of the listing it buys; the buy changes nothing unless the listing still
/// matches ([`Market::buy`]).
#[derive(Clone, Copy, Debug)]
pub struct Expect<'a> {
    /// Who buys: never the seller.
    pub buyer: AccountId,
    /// The item's prefab.
    pub prefab: &'a str,
    /// How many.
    pub count: u32,
    /// The total price.
    pub price: i64,
    pub currency: &'a str,
}

/// How a seller takes a listing back ([`Market::reclaim`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reclaim {
    /// Its own cancel of an open listing before its end; the fee is kept.
    Cancel,
    /// The claim of an expired or revoked listing; a revoked one pays its fee back.
    Expired,
}

/// Which listings [`Market::all`] returns.
#[derive(Clone, Copy, Debug, Default)]
pub struct ListFilter {
    /// Only this seller's.
    pub account: Option<AccountId>,
    /// Only those in this stored state.
    pub state: Option<ListingState>,
}

const COLUMNS: &str = "id, account_id, slot, prefab, count, data_json, currency, price, fee, \
                       listed_at, ends_at, state, buyer, sold_at, owed";

fn listing_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Listing> {
    Ok(Listing {
        id: row.get(0)?,
        seller: row.get(1)?,
        slot: row.get(2)?,
        prefab: row.get(3)?,
        count: row.get(4)?,
        data: json_column(row, 5)?,
        currency: row.get(6)?,
        price: row.get(7)?,
        fee: row.get(8)?,
        listed_at: row.get(9)?,
        ends_at: row.get(10)?,
        state: row.get(11)?,
        buyer: row.get(12)?,
        sold_at: row.get(13)?,
        owed: row.get(14)?,
    })
}

/// The open listings a [`Query`] finds, its parameters ?1 to ?5 (shown before, now, viewer,
/// currency, items as a JSON array), and the order they go in. With items, each item's listings are
/// looked up by the index, in the items' order; with none, every open listing is read in the
/// index's own order, so that a search stops at its limit.
fn found_by(items: &[String]) -> (&'static str, &'static str) {
    if items.is_empty() {
        let from = "FROM market_listings
             WHERE state = 'open' AND listed_at <= ?1 AND ends_at > ?2 AND account_id <> ?3
               AND (?4 IS NULL OR currency = ?4) AND ?5 = '[]'";
        return (from, "ORDER BY prefab, price * 1.0 / count, listed_at, id");
    }
    let from =
        "FROM (SELECT value AS item, min(key) AS rank FROM json_each(?5) GROUP BY value) AS named
             CROSS JOIN market_listings ON prefab = named.item
             WHERE state = 'open' AND listed_at <= ?1 AND ends_at > ?2 AND account_id <> ?3
               AND (?4 IS NULL OR currency = ?4)";
    (
        from,
        "ORDER BY named.rank, price * 1.0 / count, listed_at, id",
    )
}

fn get(conn: &Connection, id: &str) -> Result<Option<Listing>> {
    let sql = format!("SELECT {COLUMNS} FROM market_listings WHERE id = ?1");
    Ok(conn
        .prepare_cached(&sql)?
        .query_row([id], listing_from_row)
        .optional()?)
}

fn found(conn: &Connection, id: &str) -> Result<Listing> {
    get(conn, id)?.ok_or_else(|| MarketError::NotFound.into())
}

/// Appends a `market_log` row: `account`'s `event` on `listing`, with the currency it moved for
/// that account.
fn log(
    conn: &Connection,
    listing: &Listing,
    account: AccountId,
    event: &str,
    flux: i64,
) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO market_log (at, listing, account_id, event, prefab, count, flux)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?
    .execute(params![
        Ts(ts::now()),
        listing.id,
        account,
        event,
        listing.prefab,
        listing.count,
        flux
    ])?;
    Ok(())
}

fn check(listing: &Listing) -> Result<()> {
    let text = |value: &str| {
        !value.is_empty() && value.len() <= MAX_ITEM_PREFAB && !value.chars().any(char::is_control)
    };
    let fresh = listing.state == ListingState::Open
        && listing.buyer.is_none()
        && listing.sold_at.is_none()
        && listing.owed == 0;
    if listing.id.len() != 36
        || listing.slot >= LISTING_SLOTS
        || !text(&listing.prefab)
        || !text(&listing.currency)
        || !(1..=MAX_LISTING_COUNT).contains(&listing.count)
        || !(1..=MAX_LISTING_PRICE).contains(&listing.price)
        || listing.fee < 0
        || !fresh
    {
        return Err(StoreError::InvalidInput(
            "a new listing is open, unsold, in a slot of the 36, with a count, price and fee in range"
                .into(),
        ));
    }
    Ok(())
}

/// `account`'s listings as canonical JSON rows, by slot (the profile's snapshot).
pub(crate) fn seller_json(conn: &Connection, account: AccountId) -> Result<Value> {
    let rows = of_seller(conn, account)?.into_iter().map(|listing| {
        json!({
            "id": listing.id,
            "slot": listing.slot,
            "prefab": listing.prefab,
            "count": listing.count,
            "data": listing.data,
            "currency": listing.currency,
            "price": listing.price,
            "fee": listing.fee,
            "listed_at": listing.listed_at,
            "ends_at": listing.ends_at,
            "state": listing.state.as_str(),
            "buyer": listing.buyer.map(|buyer| buyer.0),
            "sold_at": listing.sold_at,
            "owed": listing.owed,
        })
    });
    Ok(Value::Array(rows.collect()))
}

/// Puts back `listings`, those of a snapshot of `account` ([`seller_json`]), in place of the ones
/// it has. One open in the snapshot and bought since comes back sold, as its buyer has the stack.
pub(crate) fn restore(conn: &Connection, account: AccountId, listings: &[Value]) -> Result<()> {
    conn.execute(
        "DELETE FROM market_listings WHERE account_id = ?1",
        [account],
    )?;
    for listing in listings {
        let id = listing["id"].as_str();
        let state = listing["state"].as_str();
        let sold = match state {
            Some("open") => sale(conn, account, id)?,
            _ => None,
        };
        let (state, buyer, sold_at, owed) = match sold {
            Some((buyer, at, owed)) => (Some("sold"), Some(buyer), Some(at), Some(owed)),
            None => (
                state,
                listing["buyer"].as_i64(),
                listing["sold_at"].as_i64(),
                listing["owed"].as_i64(),
            ),
        };
        conn.execute(
            &format!("INSERT INTO market_listings ({COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)"),
            params![
                id,
                account,
                listing["slot"].as_i64(),
                listing["prefab"].as_str(),
                listing["count"].as_i64(),
                json_param(listing.get("data").filter(|data| !data.is_null())),
                listing["currency"].as_str(),
                listing["price"].as_i64(),
                listing["fee"].as_i64(),
                listing["listed_at"].as_i64(),
                listing["ends_at"].as_i64(),
                state,
                buyer,
                sold_at,
                owed,
            ],
        )?;
    }
    Ok(())
}

/// The sale of `account`'s listing `id`, if it was bought: the buyer, when (Unix milliseconds) and
/// what it owes, which its claim logged or else a later snapshot holds.
fn sale(
    conn: &Connection,
    account: AccountId,
    id: Option<&str>,
) -> Result<Option<(i64, i64, i64)>> {
    let sql = "SELECT account_id, at, coalesce(
            (SELECT flux FROM market_log WHERE listing = ?1 AND event = 'claimed' LIMIT 1),
            (SELECT l.value ->> 'owed'
             FROM profile_snapshots s, json_each(s.snapshot_json, '$.market_listings') l
             WHERE s.account_id = ?2 AND l.value ->> 'id' = ?1 AND l.value ->> 'state' = 'sold'
             LIMIT 1),
            0)
        FROM market_log WHERE listing = ?1 AND event = 'sold' LIMIT 1";
    let row = |row: &rusqlite::Row<'_>| {
        let Ts(at) = row.get(1)?;
        Ok((row.get(0)?, at.unix_timestamp() * 1000, row.get(2)?))
    };
    Ok(conn.query_row(sql, params![id, account], row).optional()?)
}

fn of_seller(conn: &Connection, account: AccountId) -> Result<Vec<Listing>> {
    let sql = format!("SELECT {COLUMNS} FROM market_listings WHERE account_id = ?1 ORDER BY slot");
    let rows = conn
        .prepare_cached(&sql)?
        .query_map([account], listing_from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// The Marketplace; obtained from [`Store::market`].
pub struct Market<'s> {
    pub(crate) store: &'s mut Store,
}

impl Market<'_> {
    /// `account`'s listings, by slot.
    pub fn of_seller(&self, account: AccountId) -> Result<Vec<Listing>> {
        of_seller(&self.store.conn, account)
    }

    /// The listing `id`.
    pub fn get(&self, id: &str) -> Result<Option<Listing>> {
        get(&self.store.conn, id)
    }

    /// The open listings `query` finds: shown, not ended, not the viewer's, in its currency and
    /// among its items.
    pub fn search(&self, query: &Query<'_>) -> Result<Vec<Listing>> {
        let items = Value::from(query.items.to_vec()).to_string();
        let limit = i64::try_from(query.limit).unwrap_or(i64::MAX);
        let (from, order) = found_by(query.items);
        let sql = format!("SELECT {COLUMNS} {from} {order} LIMIT ?6");
        let rows = self
            .store
            .conn
            .prepare_cached(&sql)?
            .query_map(
                params![
                    query.shown_before,
                    query.now,
                    query.viewer,
                    query.currency,
                    items,
                    limit
                ],
                listing_from_row,
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// How many open listings `query` finds (its limit aside, as [`Market::search`]) and their
    /// lowest, mean and highest price per item; `None` when it finds none.
    pub fn prices(&self, query: &Query<'_>) -> Result<Option<(u32, [f64; 3])>> {
        let items = Value::from(query.items.to_vec()).to_string();
        let (from, _) = found_by(query.items);
        let sql = format!(
            "SELECT count(*), min(price * 1.0 / count), avg(price * 1.0 / count),
                    max(price * 1.0 / count) {from}"
        );
        let (found, low, mean, high) = self.store.conn.prepare_cached(&sql)?.query_row(
            params![
                query.shown_before,
                query.now,
                query.viewer,
                query.currency,
                items
            ],
            |row| {
                let price = |at| row.get::<_, Option<f64>>(at);
                Ok((row.get::<_, i64>(0)?, price(1)?, price(2)?, price(3)?))
            },
        )?;
        let found = u32::try_from(found).unwrap_or(u32::MAX);
        Ok(low
            .zip(mean)
            .zip(high)
            .map(|((low, mean), high)| (found, [low, mean, high])))
    }

    /// A new listing, open, with `held` (the seller's rows without the stack and the fee) in one
    /// transaction; logs `listed` with the fee paid.
    pub fn list(&mut self, held: &Held<'_>, listing: &Listing) -> Result<()> {
        check(listing)?;
        let tx = self.store.conn.transaction()?;
        accounts::ensure_exists(&tx, listing.seller)?;
        write_held(&tx, held, crate::ItemSource::Market)?;
        let inserted = tx.execute(
            &format!("INSERT INTO market_listings ({COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'open', NULL, NULL, 0)"),
            params![
                listing.id,
                listing.seller,
                listing.slot,
                listing.prefab,
                listing.count,
                json_param(listing.data.as_ref()),
                listing.currency,
                listing.price,
                listing.fee,
                listing.listed_at,
                listing.ends_at,
            ],
        );
        match inserted {
            Err(err)
                if encoding::is_unique_violation(&err)
                    || err.sqlite_extended_error_code()
                        == Some(rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY) =>
            {
                return Err(MarketError::Taken.into());
            }
            inserted => inserted?,
        };
        log(&tx, listing, listing.seller, "listed", -listing.fee)?;
        tx.commit()?;
        Ok(())
    }

    /// `expect.buyer`'s buy of the listing `id` at `now`, Unix milliseconds, in one transaction.
    /// It writes `held` (the buyer's rows with the price taken and the stack added). The listing
    /// is sold to it with `owed` the price less `cut` plus the fee. A `sold` row holds the price
    /// paid.
    pub fn buy(
        &mut self,
        held: &Held<'_>,
        id: &str,
        expect: &Expect<'_>,
        cut: i64,
        now: i64,
        credit: Option<(Currency, i64)>,
    ) -> Result<Listing> {
        if !(0..=expect.price).contains(&cut) {
            return Err(StoreError::InvalidInput(
                "a sale's cut is 0 to its price".into(),
            ));
        }
        let tx = self.store.conn.transaction()?;
        accounts::ensure_exists(&tx, expect.buyer)?;
        found(&tx, id)?;
        write_held(&tx, held, crate::ItemSource::Market)?;
        let sold = tx.execute(
            "UPDATE market_listings
             SET state = 'sold', buyer = ?2, sold_at = ?3, owed = price - ?4 + fee
             WHERE id = ?1 AND state = 'open' AND ends_at > ?3 AND account_id <> ?2
               AND prefab = ?5 AND count = ?6 AND price = ?7 AND currency = ?8",
            params![
                id,
                expect.buyer,
                now,
                cut,
                expect.prefab,
                expect.count,
                expect.price,
                expect.currency
            ],
        )?;
        if sold == 0 {
            return Err(MarketError::Taken.into());
        }
        let listing = found(&tx, id)?;
        if let Some(credit) = credit {
            shop::apply(
                &tx,
                expect.buyer,
                credit,
                MARKET_REASON,
                Some(&listing.prefab),
            )?;
        }
        log(&tx, &listing, expect.buyer, "sold", -listing.price)?;
        tx.commit()?;
        Ok(listing)
    }

    /// `seller`'s claim of its sold listing `id`, in one transaction: `held` (its rows with
    /// `amount` of the currency added), the listing's row deleted, and a `claimed` row. A claim
    /// pays all that is owed. Returns the listing as it was.
    pub fn claim(
        &mut self,
        held: &Held<'_>,
        seller: AccountId,
        id: &str,
        amount: i64,
    ) -> Result<Listing> {
        let tx = self.store.conn.transaction()?;
        let listing = found(&tx, id)?;
        if listing.seller != seller {
            return Err(MarketError::NotFound.into());
        }
        if listing.state != ListingState::Sold {
            return Err(MarketError::WrongState.into());
        }
        if amount != listing.owed {
            return Err(StoreError::InvalidInput(
                "a claim pays all a listing owes".into(),
            ));
        }
        write_held(&tx, held, crate::ItemSource::Market)?;
        let deleted = tx.execute(
            "DELETE FROM market_listings
             WHERE id = ?1 AND account_id = ?2 AND state = 'sold' AND owed = ?3",
            params![id, seller, amount],
        )?;
        if deleted == 0 {
            return Err(MarketError::Taken.into());
        }
        log(&tx, &listing, seller, "claimed", amount)?;
        tx.commit()?;
        Ok(listing)
    }

    /// `seller`'s taking back of its listing `id` at `now`, Unix milliseconds, in one
    /// transaction. It writes `held` (its rows with the stack added, and for a revoked listing
    /// the fee) and deletes the listing's row. It adds a `cancelled` row ([`Reclaim::Cancel`]:
    /// an open listing before its end, the fee kept). Or it adds a `reclaimed` row
    /// ([`Reclaim::Expired`]: an expired or revoked listing, with what it owes).
    pub fn reclaim(
        &mut self,
        held: &Held<'_>,
        seller: AccountId,
        id: &str,
        how: Reclaim,
        now: i64,
    ) -> Result<Listing> {
        let tx = self.store.conn.transaction()?;
        let listing = found(&tx, id)?;
        if listing.seller != seller {
            return Err(MarketError::NotFound.into());
        }
        let (fits, event) = match how {
            Reclaim::Cancel => (
                listing.state == ListingState::Open && !listing.expired(now),
                "cancelled",
            ),
            Reclaim::Expired => (
                listing.expired(now) || listing.state == ListingState::Revoked,
                "reclaimed",
            ),
        };
        if !fits {
            return Err(MarketError::WrongState.into());
        }
        write_held(&tx, held, crate::ItemSource::Market)?;
        let deleted = tx.execute(
            "DELETE FROM market_listings WHERE id = ?1 AND account_id = ?2 AND state = ?3",
            params![id, seller, listing.state],
        )?;
        if deleted == 0 {
            return Err(MarketError::Taken.into());
        }
        log(&tx, &listing, seller, event, listing.owed)?;
        tx.commit()?;
        Ok(listing)
    }

    /// An admin's cancel of the open listing `id`, in one transaction. The listing is revoked,
    /// owing its fee, so its seller claims it back as an expired one. It gets a `revoked` row and
    /// an audit row ([`MARKET_CANCEL_ACTION`], target the seller, the id's first 8 characters).
    pub fn admin_cancel(&mut self, actor: Actor, id: &str) -> Result<Listing> {
        let tx = self.store.conn.transaction()?;
        found(&tx, id)?;
        let revoked = tx.execute(
            "UPDATE market_listings SET state = 'revoked', owed = fee
             WHERE id = ?1 AND state = 'open'",
            [id],
        )?;
        if revoked == 0 {
            return Err(MarketError::WrongState.into());
        }
        let listing = found(&tx, id)?;
        log(&tx, &listing, listing.seller, "revoked", 0)?;
        let short: String = id.chars().take(8).collect();
        let target = listing.seller.audit_target();
        audit::note(&tx, actor, MARKET_CANCEL_ACTION, &target, &short)?;
        tx.commit()?;
        Ok(listing)
    }

    /// Every listing `filter` keeps, by seller, then slot (admin).
    pub fn all(&self, filter: &ListFilter) -> Result<Vec<Listing>> {
        let sql = format!(
            "SELECT {COLUMNS} FROM market_listings
             WHERE (?1 IS NULL OR account_id = ?1) AND (?2 IS NULL OR state = ?2)
             ORDER BY account_id, slot"
        );
        let rows = self
            .store
            .conn
            .prepare_cached(&sql)?
            .query_map(params![filter.account, filter.state], listing_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
}
