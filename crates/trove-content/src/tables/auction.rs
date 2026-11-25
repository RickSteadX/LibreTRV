//! The Trove Marketplace's rules, the five `prefabs/auction/*` files the client loads too (FACT,
//! the loader `FUN_14054c410`): the currencies a listing may ask
//! (`currency`, flux alone in 103-457), the items listed though untransferable (`whitelist`, the
//! Credit Pouch) and those never listed though transferable (`blacklist`, the Worldlink Portal),
//! the search's categories (`category`) and the listing fee and sale cut (`tax`).
//!
//! | File | Fields | [`Auction`] |
//! |---|---|---|
//! | `currency` | 0 item paths | `currencies` |
//! | `whitelist`, `blacklist` | 0 item paths | `whitelist`, `blacklist` |
//! | `category` | 0 `KCollectionType` ids, 1 `KItemCategory` ids | `categories` |
//! | `tax` | 0 the cut in percent (a double), 1 to 5 the fee curve's points (ints) | [`Tax`] |

use super::catalog::strings;
use super::effects::{double, whole, wholes};
use crate::binfab;
use crate::{Error, Install};

/// The folder of the Marketplace's files.
pub const AUCTION_DIR: &str = "prefabs/auction";

/// The highest total price a listing may ask, and the fee curve's highest point (FACT
/// `FUN_1405ff7c0` and the loader's clamp, the SWF's `MAX_SELL_PRICE`).
pub const MAX_PRICE: i32 = 50_000_000;

/// The tax file of 103-457 (FACT dump:8684): the cut and the fields 1 to 5,
/// each field the install's file lacks taking its value here.
const TAX_FILE: (f64, [i32; 5]) = (10.0, [25, 32_500, 750, 3_000, 20_000_000]);

/// The Marketplace's files, read (module docs); empty lists and the 103-457 tax when the install
/// lacks them.
#[derive(Debug, Clone, PartialEq)]
pub struct Auction {
    /// `currency` field 0: the currencies a listing may ask, item paths.
    pub currencies: Vec<String>,
    /// `whitelist` field 0: items listed whatever the other rules say (FACT `FUN_14054c0c0`).
    pub whitelist: Vec<String>,
    /// `blacklist` field 0: items never listed.
    pub blacklist: Vec<String>,
    /// `category` fields 0 and 1: the `KCollectionType` and the `KItemCategory` ids the search's
    /// Item Type offers.
    pub categories: (Vec<i64>, Vec<i64>),
    /// `tax`: the listing fee and the sale cut.
    pub tax: Tax,
}

impl Default for Auction {
    fn default() -> Self {
        Self {
            currencies: Vec::new(),
            whitelist: Vec::new(),
            blacklist: Vec::new(),
            categories: (Vec::new(), Vec::new()),
            tax: Tax::from_file(TAX_FILE.0, TAX_FILE.1),
        }
    }
}

impl Auction {
    /// Reads the five files; a missing file leaves its part at the default.
    ///
    /// # Errors
    ///
    /// [`Error`] when a file that is there cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        let read = |name: &str| -> Result<Option<Vec<u8>>, Error> {
            let path = format!("{AUCTION_DIR}/{name}.binfab");
            match install.entry(&path) {
                Some(_) => Ok(Some(install.read(&path)?.to_vec())),
                None => Ok(None),
            }
        };
        let paths = |file: Option<Vec<u8>>| {
            let file = file.unwrap_or_default();
            let doc = binfab::parse_sections(&file);
            doc.root().map(|root| strings(root, 0)).unwrap_or_default()
        };
        let (category, tax) = (read("category")?.unwrap_or_default(), read("tax")?);
        let mut auction = Self {
            currencies: paths(read("currency")?),
            whitelist: paths(read("whitelist")?),
            blacklist: paths(read("blacklist")?),
            ..Self::default()
        };
        if let Some(root) = binfab::parse_sections(&category).root() {
            auction.categories = (wholes(root, 0), wholes(root, 1));
        }
        if let Some(tax) = tax
            && let Some(root) = binfab::parse_sections(&tax).root()
        {
            let (cut, mut fields) = TAX_FILE;
            for (number, field) in (1..).zip(&mut fields) {
                let read = whole(root, number).and_then(|v| i32::try_from(v).ok());
                *field = read.unwrap_or(*field);
            }
            auction.tax = Tax::from_file(double(root, 0).unwrap_or(cut), fields);
        }
        Ok(auction)
    }

    /// Whether the whitelist names the item at `path` (ASCII case ignored).
    #[must_use]
    pub fn whitelisted(&self, path: &str) -> bool {
        self.whitelist.iter().any(|p| p.eq_ignore_ascii_case(path))
    }

    /// Whether the blacklist names the item at `path` (ASCII case ignored).
    #[must_use]
    pub fn blacklisted(&self, path: &str) -> bool {
        self.blacklist.iter().any(|p| p.eq_ignore_ascii_case(path))
    }
}

/// The listing fee and the sale cut, as the client's loader clamps the tax file (FACT
/// `FUN_14054c410`).
#[derive(Debug, Clone, PartialEq)]
pub struct Tax {
    /// Field 0, clamped to 0 to 100 and rounded to two decimals: the cut of a sale, in percent.
    pub cut_percent: f64,
    /// The fee curve's points t0 to t4: the least fee, the most, the two weights between, and the
    /// price at which the most is reached.
    pub fee: [i64; 5],
}

impl Tax {
    /// The tax of a file whose field 0 is `cut` and fields 1 to 5 are `fields`, clamped as the
    /// loader clamps them (FACT `FUN_14054c410`, its comparisons kept: t2's is unsigned):
    /// t0 = f1; t1 = f1 when f2 is below it, else f2 at most [`MAX_PRICE`]; t2 = f3, or t0 when
    /// f3 is below it; t3 = f4 within t2 and t1; t4 = f5.
    #[must_use]
    pub fn from_file(cut: f64, fields: [i32; 5]) -> Self {
        let [f1, f2, f3, f4, f5] = fields;
        // NaN and below 0 give 0, as the loader's `0.0 <= cut` test does.
        let cut = if cut >= 0.0 { cut.min(100.0) } else { 0.0 };
        let hundredths = if cut > 0.0 {
            cut * 100.0 + 0.5
        } else {
            cut * 100.0 - 0.5
        };
        // Within 0 to 10,000: the exe's (int).
        let cut_percent = f64::from(hundredths as i32) / 100.0;
        let t0 = f1;
        let t1 = if f1 <= f2 { f2.min(MAX_PRICE) } else { f1 };
        // The exe compares them unsigned.
        let t2 = if (f3 as u32) < (t0 as u32) { t0 } else { f3 };
        let t3 = if t2 <= f4 { f4.min(t1) } else { t2 };
        let t4 = f5;
        Self {
            cut_percent,
            fee: [t0, t1, t2, t3, t4].map(i64::from),
        }
    }

    /// The fee to list for `price` in all (FACT `FUN_14054c2f0`, bit for bit): the cubic curve
    /// through t0, t2, t3 and t1 at x = (price − 1) / (t4 − 1), clamped to 0 to 1, each of its
    /// lerps truncated to an int as the exe's are. Price 1 costs 25, 20,000,000 and more 32,500
    /// with the 103-457 file.
    #[must_use]
    pub fn fee(&self, price: i64) -> i64 {
        let int = |value: i64| {
            i32::try_from(value).unwrap_or(if value < 0 { i32::MIN } else { i32::MAX })
        };
        let [t0, t1, t2, t3, t4] = self.fee.map(int);
        let x = f64::from(int(price).wrapping_sub(1)) / f64::from(t4.wrapping_sub(1));
        // NaN and below 0 give 0, as the exe's `0.0 <= x` test does.
        let x = if x >= 0.0 { x.min(1.0) } else { 0.0 };
        // The exe's (int).
        let lerp =
            |from: i32, to: i32| (f64::from(to.wrapping_sub(from)) * x + f64::from(from)) as i32;
        let a = lerp(t0, t2);
        let b = lerp(t2, t3);
        let ab = lerp(a, b);
        let c = lerp(t3, t1);
        let bc = lerp(b, c);
        i64::from(lerp(ab, bc))
    }

    /// The Marketplace's cut of a sale for `price`, truncated: price × (cut × 0.01), the exe's
    /// order (FACT `FUN_1405ffe40`, `FUN_14054be60`). 100 of 1,000 and 0 of 1 at 10 %.
    #[must_use]
    pub fn cut(&self, price: i64) -> i64 {
        // Prices stay below 2^31, so the casts lose nothing.
        (price as f64 * (self.cut_percent * 0.01)) as i64
    }
}
