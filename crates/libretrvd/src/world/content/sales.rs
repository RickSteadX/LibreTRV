//! The store's sales.

use std::collections::BTreeSet;

use libretrv_entity::Val;
use libretrv_store::Currency;
use serde::Deserialize;
use tracing::warn;

use super::catalog::CREDITS;
use super::deals::unix_ms;

/// `MTXProduct`'s prices (the store's map of the exe).
const PRICES: u64 = 9;

/// A sale row of the store's data.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SaleRow {
    /// The products on sale, by id.
    #[serde(default)]
    pub products: BTreeSet<String>,
    /// The tabs whose every product is on sale.
    #[serde(default)]
    pub tabs: BTreeSet<String>,
    /// The beginnings of the ids of the products on sale.
    #[serde(default)]
    pub prefixes: BTreeSet<String>,
    /// Whether every pack is on sale.
    #[serde(default)]
    pub packs: bool,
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
    pub src: String,
}

fn credits() -> Vec<String> {
    vec![CREDITS.to_owned()]
}

/// A sale, read: its row, its currencies and when it begins and ends, Unix milliseconds.
#[derive(Debug, Clone)]
pub(crate) struct Sale {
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

/// The store's sales.
#[derive(Debug, Clone, Default)]
pub struct Sales(Vec<Sale>);

impl Sales {
    /// The sales of `rows`, `packs` the ids of the packs a row of `packs` puts on sale. A row of a
    /// percent not from 1 to 99, of times that do not read or end before they begin, or of a
    /// currency not credits or cubits is left out with a warning.
    pub(super) fn of(rows: &[SaleRow], packs: &BTreeSet<String>) -> Self {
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
                    let mut row = row.clone();
                    if row.packs {
                        row.products.extend(packs.iter().cloned());
                    }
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
                    src = %row.src,
                    "a store sale of a percent, a time or a currency trvd does not take, left out"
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
        let row = |sale: &&Sale| {
            let row = &sale.row;
            row.products.contains(id)
                || row.tabs.contains(tab)
                || row
                    .prefixes
                    .iter()
                    .any(|prefix| id.starts_with(prefix.as_str()))
        };
        live.filter(row).max_by_key(|sale| sale.row.percent)
    }

    /// The `MTXProduct` `offer` of the product `id` of the tab `tab` at `now`, each price its sale
    /// lowers lowered and flagged.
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A sale's prefixes and its packs put their products on sale, and no other, until it ends.
    #[test]
    fn sale_takes_prefixes_and_packs() {
        let row = |prefixes: &[&str], packs| SaleRow {
            products: BTreeSet::new(),
            tabs: BTreeSet::new(),
            prefixes: prefixes.iter().map(|prefix| (*prefix).to_owned()).collect(),
            packs,
            percent: 50,
            currencies: credits(),
            from: "2030-01-01T11:00:00Z".to_owned(),
            until: "2030-01-02T11:00:00Z".to_owned(),
            src: "made up".to_owned(),
        };
        let packs = BTreeSet::from(["ZQ_PACK".to_owned()]);
        let sales = Sales::of(&[row(&["FLASK_"], false), row(&[], true)], &packs);
        let (now, end) = (
            unix_ms("2030-01-01T12:00:00Z"),
            unix_ms("2030-01-02T11:00:00Z"),
        );
        let (now, end) = (now.unwrap(), end.unwrap());
        assert!(sales.on("FLASK_VIAL_AUTO", "MORE", now).is_some());
        assert!(sales.on("ZQ_PACK", "DAILY_DEALS", now).is_some());
        assert!(
            sales
                .on("NPC_FLASK_VIAL_AUTO_CREDIT", "NPC_STORE_FLASKS", now)
                .is_none()
        );
        assert!(sales.on("FLASK_VIAL_AUTO", "MORE", end).is_none());
    }
}
