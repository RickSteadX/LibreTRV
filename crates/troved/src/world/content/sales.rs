//! The store's sales (shop design section 6.2). A sale row lowers the prices of its products, or
//! of every product of its tabs, in its currencies by its percent, rounded down, between its two
//! times, and flags each lowered price, `MTXPrice` f2, which the client draws as SALE (FACT,
//! `FUN_14037ebc0`); the book keeps no regular price (OBSERVED, the books' 20 % and 30 % sales). A
//! purchase pays the lowered price. Where two sales hold a product, the deeper counts (ours).

use std::collections::BTreeSet;

use serde::Deserialize;
use tracing::warn;
use trove_entity::Val;
use trove_store::Currency;

use super::catalog::CREDITS;
use super::deals::unix_ms;

/// `MTXProduct`'s prices (FACT, the store's map of the exe).
const PRICES: u64 = 9;

/// A sale row of the store's data.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaleRow {
    /// The products on sale, by id.
    #[serde(default)]
    pub products: BTreeSet<String>,
    /// The tabs whose every product is on sale.
    #[serde(default)]
    pub tabs: BTreeSet<String>,
    /// What it takes off, in percent: 1 to 99.
    pub percent: u32,
    /// The codes of the currencies whose prices it lowers; credits when left out.
    #[serde(default = "credits")]
    pub currencies: Vec<String>,
    /// When it begins, RFC 3339.
    pub from: String,
    /// When it ends, RFC 3339.
    pub until: String,
    /// Its source.
    #[expect(dead_code, reason = "the row's source is for the file's readers")]
    pub src: String,
}

fn credits() -> Vec<String> {
    vec![CREDITS.to_owned()]
}

/// A sale, read: its row, its currencies and when it begins and ends, Unix milliseconds.
#[derive(Debug, Clone)]
pub struct Sale {
    row: SaleRow,
    currencies: Vec<Currency>,
    from: i64,
    until: i64,
}

impl Sale {
    /// What is left of `amount` in `currency`, rounded down; `None` for a currency it does not
    /// lower.
    pub(super) fn lower(&self, currency: Currency, amount: u32) -> Option<u32> {
        let left = u64::from(amount) * u64::from(100 - self.row.percent) / 100;
        left.try_into()
            .ok()
            .filter(|_| self.currencies.contains(&currency))
    }

    /// The `MTXPrice` `price` lowered and flagged; `None` for one it does not lower, and for a
    /// free one (a free deal's).
    fn flagged(&self, price: &Val) -> Option<Val> {
        let Val::Obj(price) = price else {
            return None;
        };
        let (Some(Val::Str(code)), Some(Val::Int(amount @ 1..))) =
            (price.get(0, 0), price.get(0, 1))
        else {
            return None;
        };
        let amount = self.lower(code.parse().ok()?, u32::try_from(*amount).ok()?)?;
        let price = price.clone().with(1, Val::Int(amount.into()));
        Some(Val::Obj(price.with(2, Val::Bool(true))))
    }
}

/// The store's sales (module docs).
#[derive(Debug, Clone, Default)]
pub struct Sales(Vec<Sale>);

impl Sales {
    /// The sales of `rows`. A row of a percent not from 1 to 99, of times that do not read or end
    /// before they begin, or of a currency not credits or cubits is left out with a warning.
    pub(super) fn of(rows: &[SaleRow]) -> Self {
        let mut sales = Vec::new();
        for row in rows {
            let currencies = row.currencies.iter().map(|code| code.parse().ok());
            match (
                unix_ms(&row.from),
                unix_ms(&row.until),
                currencies.collect(),
            ) {
                (Some(from), Some(until), Some(currencies))
                    if from < until && (1..100).contains(&row.percent) =>
                {
                    let row = row.clone();
                    sales.push(Sale {
                        row,
                        currencies,
                        from,
                        until,
                    });
                }
                _ => warn!(
                    products = ?row.products,
                    tabs = ?row.tabs,
                    "a store sale of a percent, a time or a currency troved does not take, left out"
                ),
            }
        }
        Self(sales)
    }

    /// When the sales begin and end, Unix milliseconds.
    pub(super) fn edges(&self) -> impl Iterator<Item = i64> + '_ {
        self.0.iter().flat_map(|sale| [sale.from, sale.until])
    }

    /// The deepest sale at `now`, Unix milliseconds, of the product `id` of the tab `tab`.
    pub(super) fn on(&self, id: &str, tab: &str, now: i64) -> Option<&Sale> {
        let live = self
            .0
            .iter()
            .filter(|sale| sale.from <= now && now < sale.until);
        let row = |sale: &&Sale| sale.row.products.contains(id) || sale.row.tabs.contains(tab);
        live.filter(row).max_by_key(|sale| sale.row.percent)
    }

    /// The `MTXProduct` `offer` of the product `id` of the tab `tab` at `now`, each price its sale
    /// lowers lowered and flagged (module docs).
    pub(super) fn priced(&self, offer: &Val, id: &str, tab: &str, now: i64) -> Val {
        let (Some(sale), Val::Obj(product)) = (self.on(id, tab, now), offer) else {
            return offer.clone();
        };
        let Some(Val::List(prices)) = product.get(0, PRICES) else {
            return offer.clone();
        };
        let prices = prices
            .iter()
            .map(|p| sale.flagged(p).unwrap_or_else(|| p.clone()));
        Val::Obj(product.clone().with(PRICES, Val::List(prices.collect())))
    }
}
