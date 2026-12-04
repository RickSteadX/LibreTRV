//! The store's class page, built from trvd's class table, and the store's other answers.
//!
//! The official server answers `RequestProductList(category)` with `HandleProductBookResponse`,
//! whose text parameter is one binfab `MTXMetadataBook` (FACT, the handler `FUN_1407bf0c0`,
//! docs/research/showcase-store.md section 8): f0 the category, f1 the products (`MTXProduct`),
//! f2 the entitlements (`MTXEntitlement`), what each product grants. [`ClassPage::build`] makes
//! the class page from trvd's class table: one product and one entitlement per class with a wire
//! number, each object checked against its class in the component schema
//! ([`libretrv_entity::ObjectBuilder`]), at the prices and in the order of data/store.yaml's
//! `class_page` row ([`ClassOffer`]). A class product holds, in the forms of S1's class book
//! (OBSERVED, read in place; the store's constants, the same for every player, not the account's):
//!
//! | Field | Value |
//! |---|---|
//! | f0 | the product id: `PLAYERCLASS_` and the product's name ([`product_name`]: the class file stem in capitals, but for the four classes of [`PRODUCT_NAMES`]) |
//! | f1, f2 | the name and description keys: `$StoreProduct_playerclass_`, the product's name in small letters, then `_name` or `_description` |
//! | f3 | one image: `ui/classes/ui_class_<image>.dds`, `<image>` the stem but for the four classes of [`IMAGE_NAMES`] |
//! | f8 | the grant keys: one, the product id, which is its entitlement's id |
//! | f9 | the row's prices, `MTXPrice {f0 TWC, f1 credits, f2 false}` then `{f0 TWP, f1 cubits, f2 false}`, as a data product of both lists them (ours: S1's class products list one, in TWC) |
//! | f20 | the category |
//! | f28 | 0, Active (INFERRED: the exe's `KProductStatus`, 0 Active, 1 Inactive, 2 VisibleOnly) |
//! | f33 | `USD` |
//! | f42 | the text `-1` |
//! | f44 | -1, the field's default (INFERRED: no limit) |
//!
//! Every other field keeps the client's default: the book is read with the binfab reader, which
//! leaves a field the stream lacks as it is (FACT, docs/research/protocol-map/encoding.md section
//! 3). What else S1's class products held the page leaves out: the fields that are the same in
//! every product of S1's page or empty in its class products (showcase-store.md section 3); the
//! env-gated comparison of `crates/libretrvd/tests/private_store.rs` prints that they hold the
//! client's default anyway. Without f8 the client showed the buy dialog with "Don't buy" alone and
//! the class window empty (OBSERVED), and the store UI takes, per product, whether it is owned and
//! whether it can be bought (KiwiAPI's notes on the store SWF; not read here), which the client
//! works out from what a product grants (INFERRED: f8 names the entitlements; S1's class packs list
//! each one they grant).
//!
//! A class's entitlement is `MTXEntitlement {f0 the product id, f1 false, f2 [MTXGrant {f0 6
//! PlayerClass, f1 the class's name in the exe's class enum (`IceMage`), f2 1.0, f3 ""}]}`
//! (OBSERVED; that 6 is PlayerClass is FACT, the enum table at `0x141352330`). Whether the client
//! matches the name against its class enum is UNKNOWN; S1's names are the enum's
//! ([`crate::world::classes::CLASS_ENUM_NAMES`]).
//!
//! The page is the same for every player and marks nothing as owned: S1's seven class books did
//! not change across the class coin's grant (OBSERVED, showcase-store.md section 4), and the
//! client learns what it owns from its own entity (INFERRED). Another category
//! gets an empty book ([`empty_book`]). A purchase is answered with an `MTXPurchaseUpdate` in one
//! of S1's two forms ([`purchase_granted`], [`purchase_refused`] with its [`PurchaseRefusal`]).
//!
//! The class window sorts the page's tiles itself, by "release date", level or power rank (FACT,
//! the store SWF and `FUN_140304a00`, showcase-store.md section 11). Its "release date" is the
//! tile's place in the book, the first product taken as the newest, and its default sort shows
//! the book's first product first; so the row's order `reversed` lists the classes newest first,
//! as S1's book does (OBSERVED).

use std::fmt;

use libretrv_entity::{BuildError, ObjectBuilder, Val};
use serde::Deserialize;

use super::catalog::{CREDITS, CUBITS};
use crate::world::classes;

/// A product's kind, its f26, that the store window draws on a pack's tile, 262 by 469 pixels of
/// art, where a product's tile has 189 by 164 (FACT: `FUN_1403818c0` calls the window's
/// `addStarterPack` for a product of this kind, or one of a book or a home of [`PACK_CATEGORIES`],
/// and `addProduct` for any other; the art's sizes, the install's images). OBSERVED: S1's books
/// draw 359 of their 361 pictured products on the tile of their art's size this way.
pub const PACK_KIND: &str = "Bundle / Pack";

/// The categories whose book, or a product's home among them, the store window draws on packs'
/// tiles (FACT, `FUN_1403811b0`).
#[cfg(test)]
pub(crate) const PACK_CATEGORIES: [&str; 5] = [
    "DAILY_DEALS",
    "BUNDLES",
    "STARTERPACK",
    "CREDITPACK",
    "PATRONPASS",
];

/// Whether the store window draws a product of the book `book`, its home `home` (f20) and its
/// kind `kind` (f26) on a pack's tile (FACT, `FUN_1403818c0`; [`PACK_KIND`]).
#[cfg(test)]
pub(crate) fn drawn_as_pack(book: &str, home: &str, kind: &str) -> bool {
    PACK_CATEGORIES.contains(&book) || PACK_CATEGORIES.contains(&home) || kind == PACK_KIND
}

/// The class page's category (OBSERVED: the category of S1's class books, their f0).
pub const CLASS_PAGE: &str = "PLAYERCLASS";

/// The `HandlePaymentMethods` blob: an object holding an empty vector of objects (OBSERVED, all
/// six answers of S1 were these five bytes; docs/research/s7-net-events.md section 11). Its class
/// is UNKNOWN, so it stays the observed bytes.
pub const PAYMENT_METHODS: [u8; 5] = [0x3e, 0x2e, 0x00, 0x08, 0x1e];

/// data/store.yaml's `class_page` row: what the class page sells every class for, and in which
/// order it lists them.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClassOffer {
    /// Every class's price in credits; no credit price when left out.
    pub credits: Option<u32>,
    /// Every class's price in cubits; no cubit price when left out.
    pub cubits: Option<u32>,
    /// The page's order.
    pub order: ClassOrder,
    /// Its source.
    pub src: String,
}

impl ClassOffer {
    /// Its prices in credits and in cubits, as a data product holds them.
    #[must_use]
    pub fn prices(&self) -> [Option<u32>; 2] {
        [self.credits, self.cubits]
    }
}

/// The order of the class page's products (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClassOrder {
    /// The class table's: the knight first, the oldest class.
    Table,
    /// The class table's turned around: the solarion first, the newest class.
    Reversed,
}

/// The classes whose product is not named by their file stem: the store gives them the game's
/// names (OBSERVED, S1's class book). Every other class's product name is its stem in capitals.
pub const PRODUCT_NAMES: [(&str, &str); 4] = [
    ("faetrickster", "TRICKSTER"),
    ("icemage", "ICESAGE"),
    ("piratelord", "PIRATE"),
    ("adventurer", "BOOMERANGER"),
];

/// The classes whose image is not named by their file stem (OBSERVED, S1's class book). The 18
/// images are in the 103-457 install (FACT, the install's index).
pub const IMAGE_NAMES: [(&str, &str); 4] = [
    ("neonninja", "ninja"),
    ("piratelord", "pirate"),
    ("spirittank", "revenant"),
    ("crimefighter", "vanguardian"),
];

/// A class product's id: this, then the product's name (OBSERVED).
const PRODUCT_PREFIX: &str = "PLAYERCLASS_";
/// A class product's name and description keys: this, the product's name in small letters, then
/// `_name` or `_description` (OBSERVED).
const KEY_PREFIX: &str = "$StoreProduct_playerclass_";
/// A class product's image: this, the image's name, then `.dds` (OBSERVED).
const IMAGE_PREFIX: &str = "ui/classes/ui_class_";
/// f33 of a class product (OBSERVED: the same in every product of S1's class book).
const PRODUCT_CURRENCY: &str = "USD";
/// f42 of a class product (OBSERVED: the text `-1` in every product of S1's class book).
const PRODUCT_F42: &str = "-1";
/// f44 of a class product (OBSERVED: -1 in every product of S1's class book, the field's default).
const PRODUCT_F44: i64 = -1;
/// f28 of a class product: Active (INFERRED `KProductStatus`; OBSERVED 0 in 25 of S1's 28).
const ACTIVE: i64 = 0;
/// f28 of a grant-only product: Inactive (OBSERVED, 19 of S1's 20 class conveyances).
const INACTIVE: i64 = 1;
/// The currencies of a grant-only product's prices, each 0 (OBSERVED, every class conveyance of
/// S1 and the mana unlocker's product).
const CONVEYANCE_CURRENCIES: [&str; 3] = ["USD", "GBP", "EUR"];
/// `KGrantType` PlayerClass (FACT, the enum table at `0x141352330`).
pub const GRANT_PLAYER_CLASS: i64 = 6;
/// f2 of a class's grant (OBSERVED: 1.0 in S1's class book, the field's default).
const GRANT_AMOUNT: f32 = 1.0;
/// f2 of S1's refusal form (OBSERVED: the varint 2, zigzag 1), `KPurchaseStatus` failed: the client
/// shows f3's text (FACT, `FUN_1402a2f60`).
const REFUSED_STATUS: i64 = 1;

/// Why a purchase is refused, f3 of the refusal (`KPurchaseFailureReason`): the number whose text
/// the client shows (FACT, `FUN_1402a2f60`, `FUN_14040dc00`; the names INFERRED from the texts).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PurchaseRefusal {
    /// The balance does not hold the price; the text names f1's currency.
    InsufficientFunds = 1,
    /// Owned already: nothing is left to give.
    AlreadyOwn = 3,
    /// Not in the player's books.
    ProductNotFound = 5,
    /// Not priced in the currency named.
    InvalidCurrency = 6,
    /// What it gives does not fit, or the grant failed.
    NotAllowed = 7,
    /// A kind of purchase trvd does not sell (BUY FOR TRADE).
    ProductNotPurchasable = 11,
    /// A boost of the kind it gives runs ("You already have an active boost of this type.").
    CurrentlyActive = 12,
}

/// The store's forms fit the classes of the committed component schema (unit-tested).
const FORMS: &str = "the store's forms fit the component schema";

/// The product name of the class of file stem `stem`: the name [`PRODUCT_NAMES`] gives, else the
/// stem in capitals (`ICESAGE` for `icemage`, `KNIGHT` for `knight`).
#[must_use]
pub fn product_name(stem: &str) -> String {
    PRODUCT_NAMES
        .iter()
        .find(|(class, _)| *class == stem)
        .map_or_else(|| stem.to_ascii_uppercase(), |(_, name)| (*name).to_owned())
}

/// The id of the class product of the class of file stem `stem`, which 0xA6 f8 holds while its
/// class is owned; `None` for a stem the exe's class enum does not name.
#[must_use]
pub fn class_product(stem: &str) -> Option<String> {
    classes::enum_name(stem).map(|_| format!("{PRODUCT_PREFIX}{}", product_name(stem)))
}

/// The class file stem of the class product `grant` names, as a claim's grants name it
/// (`PLAYERCLASS_ICESAGE`: `icemage`; the install's `crafting_class_*` claims); `None` for any
/// other grant.
#[must_use]
pub fn class_of_grant(grant: &str) -> Option<&'static str> {
    let name = grant.strip_prefix(PRODUCT_PREFIX)?;
    classes::CLASS_NUMBERS
        .iter()
        .map(|(_, stem)| *stem)
        .find(|stem| product_name(stem) == name)
}

/// The class file stem the entitlement `name` names: a class product's, or `PLAYERCLASS_` and the
/// stem in capitals, as the badges spell the Vanguardian's (`PLAYERCLASS_CRIMEFIGHTER`, FACT);
/// `None` for any other.
#[must_use]
pub fn class_of_entitlement(name: &str) -> Option<&'static str> {
    let stem = name.strip_prefix(PRODUCT_PREFIX)?;
    let mut stems = classes::CLASS_NUMBERS.iter().map(|(_, stem)| *stem);
    class_of_grant(name).or_else(|| stems.find(|s| s.eq_ignore_ascii_case(stem)))
}

/// The name of the image of the class of file stem `stem`: the name [`IMAGE_NAMES`] gives, else
/// the stem.
#[must_use]
pub fn image_name(stem: &str) -> &str {
    IMAGE_NAMES
        .iter()
        .find(|(class, _)| *class == stem)
        .map_or(stem, |(_, image)| image)
}

/// One class product of the page (module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ClassProduct {
    /// The class's wire number ([`crate::world::classes`]).
    pub wire: i64,
    /// The class file stem: `icemage`.
    pub stem: String,
    /// The class's name in the exe's class enum, which its grant names: `IceMage`.
    pub enum_name: &'static str,
    /// The product id: `PLAYERCLASS_ICESAGE`.
    pub id: String,
    /// The name key: `$StoreProduct_playerclass_icesage_name`.
    pub name_key: String,
    /// The description key: `$StoreProduct_playerclass_icesage_description`.
    pub description_key: String,
    /// The image: `ui/classes/ui_class_icemage.dds`.
    pub image: String,
}

impl ClassProduct {
    /// The product of the class of wire number `wire` and file stem `stem`; `None` for a stem the
    /// exe's class enum does not name, whose class no grant could name.
    #[must_use]
    pub fn new(wire: i64, stem: &str) -> Option<Self> {
        let enum_name = classes::enum_name(stem)?;
        let name = product_name(stem);
        let key = name.to_ascii_lowercase();
        Some(Self {
            wire,
            stem: stem.to_owned(),
            enum_name,
            id: format!("{PRODUCT_PREFIX}{name}"),
            name_key: format!("{KEY_PREFIX}{key}_name"),
            description_key: format!("{KEY_PREFIX}{key}_description"),
            image: format!("{IMAGE_PREFIX}{}.dds", image_name(stem)),
        })
    }

    /// The product, an `MTXProduct`, on the page of `category` at `prices`, in credits and in
    /// cubits, each listed when given.
    fn product(&self, category: &str, prices: [Option<u32>; 2]) -> Result<Val, BuildError> {
        let keys = [self.id.as_str(), &self.name_key, &self.description_key];
        let prices = prices_of(prices)?;
        Ok(listed(keys, &self.image, prices, category, None, None)?.into_val())
    }

    /// The product's entitlement, an `MTXEntitlement` granting the class.
    fn entitlement(&self) -> Result<Val, BuildError> {
        let class = grant(GRANT_PLAYER_CLASS, self.enum_name, GRANT_AMOUNT)?;
        entitlement(&self.id, false, vec![class])
    }
}

/// A listed product of `category`, an `MTXProduct` of the class products' fields (module docs):
/// `keys` its id, name key and description key, its image (none when empty), `prices`, and f8 its
/// own id, which its entitlement carries, or f11 its `grants`, if any; f14 its buy-once key `once`.
pub(super) fn listed(
    [id, name_key, description_key]: [&str; 3],
    image: &str,
    prices: Vec<Val>,
    category: &str,
    grants: Option<Vec<Val>>,
    once: Option<&str>,
) -> Result<ObjectBuilder, BuildError> {
    let images = (!image.is_empty()).then(|| text(image));
    let mut product = ObjectBuilder::new("MTXProduct")?;
    product
        .set(0, text(id))?
        .set(1, text(name_key))?
        .set(2, text(description_key))?
        .set(3, Val::List(images.into_iter().collect()))?;
    match grants {
        None => product
            .set(8, Val::List(vec![text(id)]))?
            .set(9, Val::List(prices))?,
        Some(grants) if grants.is_empty() => product.set(9, Val::List(prices))?,
        Some(grants) => product
            .set(9, Val::List(prices))?
            .set(11, Val::List(grants))?,
    };
    if let Some(once) = once {
        product.set(14, text(once))?;
    }
    product
        .set(20, text(category))?
        .set(28, Val::Int(ACTIVE))?
        .set(33, text(PRODUCT_CURRENCY))?
        .set(42, text(PRODUCT_F42))?
        .set(44, Val::Int(PRODUCT_F44))?;
    Ok(product)
}

/// A grant-only product of `category`, an `MTXProduct` in the form of S1's class conveyances and
/// the mana unlocker's `OnProductLoaded` (OBSERVED), Inactive.
pub(super) fn conveyance(
    [id, name_key, description_key]: [&str; 3],
    category: &str,
    class: Option<&str>,
    grants: Vec<Val>,
) -> Result<ObjectBuilder, BuildError> {
    let prices = CONVEYANCE_CURRENCIES.map(|currency| price(currency, 0));
    let mut product = ObjectBuilder::new("MTXProduct")?;
    product.set(0, text(id))?;
    for (field, key) in [(1, name_key), (2, description_key)] {
        if !key.is_empty() {
            product.set(field, text(key))?;
        }
    }
    product.set(7, Val::Bool(true))?;
    if let Some(class) = class {
        product.set(8, Val::List(vec![text(class)]))?;
    }
    product.set(9, Val::List(prices.into_iter().collect::<Result<_, _>>()?))?;
    if !grants.is_empty() {
        product.set(11, Val::List(grants))?;
    }
    product
        .set(20, text(category))?
        .set(28, Val::Int(INACTIVE))?
        .set(33, text(PRODUCT_CURRENCY))?
        .set(42, text(PRODUCT_F42))?
        .set(44, Val::Int(PRODUCT_F44))?;
    Ok(product)
}

/// An `MTXEntitlement` `id` of `grants`, f1 `consumable`.
pub(super) fn entitlement(id: &str, consumable: bool, grants: Vec<Val>) -> Result<Val, BuildError> {
    let mut entitlement = ObjectBuilder::new("MTXEntitlement")?;
    entitlement
        .set(0, text(id))?
        .set(1, Val::Bool(consumable))?
        .set(2, Val::List(grants))?;
    Ok(entitlement.into_val())
}

/// An `MTXGrant` of `KGrantType` `kind` naming `target`, `amount` times.
pub(super) fn grant(kind: i64, target: &str, amount: f32) -> Result<Val, BuildError> {
    let mut grant = ObjectBuilder::new("MTXGrant")?;
    grant
        .set(0, Val::Int(kind))?
        .set(1, text(target))?
        .set(2, Val::F32(amount))?
        .set(3, text(""))?;
    Ok(grant.into_val())
}

/// The store's class page (module docs): built once, the same for every player.
#[derive(Clone)]
pub struct ClassPage {
    category: String,
    products: Vec<ClassProduct>,
    prices: [Option<u32>; 2],
    book: Vec<u8>,
}

impl fmt::Debug for ClassPage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClassPage")
            .field("category", &self.category)
            .field("products", &self.products.len())
            .field("bytes", &self.book.len())
            .finish()
    }
}

impl ClassPage {
    /// The page of `category` selling the classes of `classes`, `(wire number, class file stem)`
    /// pairs in the class table's order, one product per class the exe's class enum names, at the
    /// prices and in the order of `offer`.
    ///
    /// # Errors
    ///
    /// [`BuildError`] when the component schema refuses a field of the page, which a unit test
    /// rules out for the committed schema.
    pub fn build<'a>(
        classes: impl IntoIterator<Item = (i64, &'a str)>,
        category: &str,
        offer: &ClassOffer,
    ) -> Result<Self, BuildError> {
        let mut products: Vec<ClassProduct> = Vec::new();
        for (wire, stem) in classes {
            if let Some(product) = ClassProduct::new(wire, stem)
                && !products.iter().any(|known| known.id == product.id)
            {
                products.push(product);
            }
        }
        if offer.order == ClassOrder::Reversed {
            products.reverse();
        }
        let prices = offer.prices();
        let offers = products
            .iter()
            .map(|product| product.product(category, prices))
            .collect::<Result<Vec<_>, _>>()?;
        let entitlements = products
            .iter()
            .map(ClassProduct::entitlement)
            .collect::<Result<Vec<_>, _>>()?;
        let book = book_of(category, offers, entitlements)?;
        Ok(Self {
            category: category.to_owned(),
            products,
            prices,
            book,
        })
    }

    /// The page's category.
    #[must_use]
    pub fn category(&self) -> &str {
        &self.category
    }

    /// Every class's prices in credits and in cubits, as a data product holds them.
    #[must_use]
    pub fn prices(&self) -> [Option<u32>; 2] {
        self.prices
    }

    /// The class products, in the page's order.
    #[must_use]
    pub fn products(&self) -> &[ClassProduct] {
        &self.products
    }

    /// The book that answers `RequestProductList(category)`: the page for its category, an empty
    /// book ([`empty_book`]) for any other.
    #[must_use]
    pub fn book(&self, category: &[u8]) -> Vec<u8> {
        if category == self.category.as_bytes() {
            self.book.clone()
        } else {
            empty_book(category)
        }
    }

    /// The file stem of the class product `product` grants; `None` for anything else, which trvd
    /// does not sell.
    #[must_use]
    pub fn class_of(&self, product: &[u8]) -> Option<&str> {
        self.products
            .iter()
            .find(|known| known.id.as_bytes() == product)
            .map(|known| known.stem.as_str())
    }
}

/// A book with no products: `MTXMetadataBook {f0 category, f1 [], f2 []}` (INFERRED: S1 shows no
/// empty book; the empty lists are written as `HandlePaymentMethods` writes its own).
#[must_use]
pub fn empty_book(category: &[u8]) -> Vec<u8> {
    book_of(&String::from_utf8_lossy(category), Vec::new(), Vec::new()).expect(FORMS)
}

/// The `HandlePurchaseUpdate` of a purchase that went through, in S1's form: `MTXPurchaseUpdate
/// {f0 product, f1 MTXPrice {f0 currency, f1 the amount `paid`, f2 false}, f2 0, f3 0, f5 the
/// transaction id}` (OBSERVED, docs/research/showcase-store.md section 5).
#[must_use]
pub fn purchase_granted(product: &[u8], currency: &[u8], paid: u32, transaction: &str) -> Vec<u8> {
    purchase_update(
        &String::from_utf8_lossy(product),
        (&String::from_utf8_lossy(currency), paid),
        0,
        0,
        transaction,
    )
    .expect(FORMS)
}

/// The `HandlePurchaseUpdate` that refuses a purchase of `product` for `reason`, in S1's refusal
/// form: `MTXPurchaseUpdate {f0 product, f1 MTXPrice {f0 "", f1 0, f2 false}, f2 1, f3 reason, f5
/// ""}` (OBSERVED form, with reason 3, docs/research/showcase-store.md section 5), f1 naming
/// `currency` for [`PurchaseRefusal::InsufficientFunds`], whose text names it (FACT). Texts that
/// are not UTF-8 are written with their invalid bytes replaced.
#[must_use]
pub fn purchase_refused(product: &[u8], currency: &[u8], reason: PurchaseRefusal) -> Vec<u8> {
    let currency = if reason == PurchaseRefusal::InsufficientFunds {
        String::from_utf8_lossy(currency)
    } else {
        "".into()
    };
    purchase_update(
        &String::from_utf8_lossy(product),
        (&currency, 0),
        REFUSED_STATUS,
        reason as i64,
        "",
    )
    .expect(FORMS)
}

/// A transaction id in the text form S1's showed: 36 characters, a random UUID (version 4).
/// Falls back to the clock when the system's randomness fails.
#[must_use]
pub fn transaction_id() -> String {
    let mut bytes = [0u8; 16];
    if getrandom::fill(&mut bytes).is_err() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        bytes = nanos.to_le_bytes();
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

fn text(value: &str) -> Val {
    Val::Str(value.to_owned())
}

/// An `MTXPrice` of `amount` in `currency`, with its flag false, as S1 writes every price.
pub(super) fn price(currency: &str, amount: u32) -> Result<Val, BuildError> {
    let mut price = ObjectBuilder::new("MTXPrice")?;
    price
        .set(0, text(currency))?
        .set(1, Val::Int(amount.into()))?
        .set(2, Val::Bool(false))?;
    Ok(price.into_val())
}

/// The `MTXPrice`s of `prices`, in credits then in cubits, each listed when given.
pub(super) fn prices_of(prices: [Option<u32>; 2]) -> Result<Vec<Val>, BuildError> {
    let prices = [CREDITS, CUBITS].into_iter().zip(prices);
    let prices = prices.filter_map(|(currency, amount)| Some(price(currency, amount?)));
    prices.collect()
}

/// An `MTXMetadataBook` of `category` with these products and entitlements.
pub(super) fn book_of(
    category: &str,
    products: Vec<Val>,
    entitlements: Vec<Val>,
) -> Result<Vec<u8>, BuildError> {
    let mut book = ObjectBuilder::new("MTXMetadataBook")?;
    book.set(0, text(category))?
        .set(1, Val::List(products))?
        .set(2, Val::List(entitlements))?;
    Ok(book.encode())
}

/// An `MTXPurchaseUpdate` of a price of `amount` in `currency`.
fn purchase_update(
    product: &str,
    (currency, amount): (&str, u32),
    status: i64,
    reason: i64,
    transaction: &str,
) -> Result<Vec<u8>, BuildError> {
    let mut update = ObjectBuilder::new("MTXPurchaseUpdate")?;
    update
        .set(0, text(product))?
        .set(1, price(currency, amount)?)?
        .set(2, Val::Int(status))?
        .set(3, Val::Int(reason))?
        .set(5, text(transaction))?;
    Ok(update.encode())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use libretrv_content::Install;
    use libretrv_content::binfab::{self, Field, Object, Value};
    use libretrv_content::tables::LanguageTable;

    use super::*;
    use crate::world::classes::CLASS_NUMBERS;

    fn parse(bytes: &[u8]) -> binfab::Document<'_> {
        let doc = binfab::parse_sections(bytes);
        assert!(doc.is_complete(), "{:?}", doc.failure);
        assert_eq!(binfab::encode_document(&doc), bytes, "writes back whole");
        doc
    }

    /// The page of every class of the exe's enum, as trvd builds it on the install from the
    /// built-in data's row.
    fn page() -> ClassPage {
        let offer = super::super::StoreData::builtin().class_page();
        ClassPage::build(CLASS_NUMBERS, CLASS_PAGE, offer).unwrap()
    }

    #[test]
    fn the_class_page_sells_every_class_newest_first_at_the_rows_prices() {
        let page = page();
        assert_eq!(page.category(), CLASS_PAGE);
        assert_eq!(page.products().len(), 18);
        assert_eq!(page.prices(), [Some(500), Some(5000)]);
        let book = page.book(CLASS_PAGE.as_bytes());
        let doc = parse(&book);
        let root = doc.root().unwrap();
        assert_eq!(root.str(0), Some(CLASS_PAGE));
        let products = root.items(1).unwrap();
        let entitlements = root.items(2).unwrap();
        assert_eq!((products.len(), entitlements.len()), (18, 18));
        let classes = page.products().iter().zip(CLASS_NUMBERS.iter().rev());
        for ((product, entitlement), (class, &(wire, stem))) in
            products.iter().zip(entitlements).zip(classes)
        {
            // In the class table's order turned around, the solarion first, with the fields of
            // S1's class products trvd sets.
            assert_eq!((class.wire, class.stem.as_str()), (wire, stem));
            let product = product.as_object().unwrap();
            let numbers: Vec<u64> = product.fields.iter().map(|f| f.number).collect();
            assert_eq!(numbers, [0, 1, 2, 3, 8, 9, 20, 28, 33, 42, 44], "{stem}");
            assert_eq!(product.str(0), Some(class.id.as_str()));
            // Its grant keys: its own id, which its entitlement carries.
            assert_eq!(
                product.items(8).unwrap(),
                [Value::Bytes(class.id.as_bytes())]
            );
            assert!(class.id.starts_with("PLAYERCLASS_"), "{stem}");
            assert_eq!(product.str(1), Some(class.name_key.as_str()));
            assert_eq!(product.str(2), Some(class.description_key.as_str()));
            assert_eq!(
                product.items(3).unwrap(),
                [Value::Bytes(class.image.as_bytes())]
            );
            // The row's two prices, 500 credits then 5,000 cubits, each flag false.
            let prices = product.items(9).unwrap().iter().map(|price| {
                let price = price.as_object().unwrap();
                assert_eq!(price.get(2), Some(&Value::Varint(0)));
                (
                    price.str(0).unwrap(),
                    price.get(1).and_then(Value::as_zigzag),
                )
            });
            let prices: Vec<_> = prices.collect();
            assert_eq!(
                prices,
                [(CREDITS, Some(500)), (CUBITS, Some(5000))],
                "{stem}"
            );
            assert_eq!(product.str(20), Some(CLASS_PAGE));
            assert_eq!(product.get(28).and_then(Value::as_zigzag), Some(0));
            assert_eq!(product.str(33), Some("USD"));
            assert_eq!(product.str(42), Some("-1"));
            assert_eq!(product.get(44).and_then(Value::as_zigzag), Some(-1));
            // Its entitlement grants the class, PlayerClass by the enum's name.
            let entitlement = entitlement.as_object().unwrap();
            assert_eq!(entitlement.str(0), Some(class.id.as_str()));
            assert_eq!(entitlement.get(1), Some(&Value::Varint(0)));
            let grants = entitlement.items(2).unwrap();
            assert_eq!(grants.len(), 1, "{stem}");
            let grant = grants[0].as_object().unwrap();
            assert_eq!(grant.get(0).and_then(Value::as_zigzag), Some(6));
            assert_eq!(grant.str(1), Some(class.enum_name));
            assert_eq!(
                grant.str(1).map(str::to_ascii_lowercase).as_deref(),
                Some(stem)
            );
            assert_eq!(grant.get(2).and_then(Value::as_f32), Some(1.0));
            assert_eq!(grant.str(3), Some(""));
            // A purchase of the product names the class.
            assert_eq!(page.class_of(class.id.as_bytes()), Some(stem));
        }
        // The game's names of four classes, and four images of other names (OBSERVED).
        let ids: Vec<&str> = page.products().iter().map(|p| p.id.as_str()).collect();
        for id in [
            "PLAYERCLASS_KNIGHT",
            "PLAYERCLASS_TRICKSTER",
            "PLAYERCLASS_ICESAGE",
            "PLAYERCLASS_PIRATE",
            "PLAYERCLASS_BOOMERANGER",
            "PLAYERCLASS_SPIRITTANK",
            "PLAYERCLASS_SOLARION",
        ] {
            assert!(ids.contains(&id), "{id}");
        }
        assert_eq!(
            (ids[0], ids[17]),
            ("PLAYERCLASS_SOLARION", "PLAYERCLASS_KNIGHT")
        );
        let ice = &page.products()[11];
        assert_eq!((ice.stem.as_str(), ice.enum_name), ("icemage", "IceMage"));
        assert_eq!(ice.name_key, "$StoreProduct_playerclass_icesage_name");
        assert_eq!(
            ice.description_key,
            "$StoreProduct_playerclass_icesage_description"
        );
        assert_eq!(ice.image, "ui/classes/ui_class_icemage.dds");
        let tank = &page.products()[5];
        assert_eq!(
            (tank.id.as_str(), tank.image.as_str()),
            ("PLAYERCLASS_SPIRITTANK", "ui/classes/ui_class_revenant.dds")
        );
        // Nothing else is sold, and every request gets the same page.
        assert_eq!(page.class_of(b"PLAYERCLASS_ICEMAGE"), None);
        assert_eq!(page.class_of(b"ZQ_BUNDLE"), None);
        assert_eq!(page.book(CLASS_PAGE.as_bytes()), book);
        assert!(!format!("{page:?}").contains("PLAYERCLASS_"));
    }

    #[test]
    fn classes_the_enum_does_not_name_get_no_product() {
        // In the table's order, at a price in credits alone.
        let offer = ClassOffer {
            credits: Some(9),
            cubits: None,
            order: ClassOrder::Table,
            src: String::new(),
        };
        let page = ClassPage::build(
            [
                (0, "knight"),
                (99, "dracolyte_ultimate"),
                (5, "zqclass"),
                (0, "knight"),
                (6, "icemage"),
            ],
            CLASS_PAGE,
            &offer,
        )
        .unwrap();
        let stems: Vec<&str> = page.products().iter().map(|p| p.stem.as_str()).collect();
        assert_eq!(stems, ["knight", "icemage"]);
        let book = page.book(CLASS_PAGE.as_bytes());
        let doc = parse(&book);
        let root = doc.root().unwrap();
        let products = root.items(1).unwrap();
        assert_eq!(products.len(), 2);
        assert_eq!(root.items(2).map(<[Value<'_>]>::len), Some(2));
        let prices = products[1].as_object().unwrap().items(9).unwrap();
        let price = prices[0].as_object().unwrap();
        assert_eq!(prices.len(), 1);
        assert_eq!(price.str(0), Some(CREDITS));
        assert_eq!(price.get(1).and_then(Value::as_zigzag), Some(9));
        // Reversed: the icemage first.
        let reversed = ClassOffer {
            order: ClassOrder::Reversed,
            ..offer.clone()
        };
        let page = ClassPage::build([(0, "knight"), (6, "icemage")], CLASS_PAGE, &reversed);
        let page = page.unwrap();
        let stems: Vec<&str> = page.products().iter().map(|p| p.stem.as_str()).collect();
        assert_eq!(stems, ["icemage", "knight"]);
        // Without classes, an empty page.
        let empty = ClassPage::build([], CLASS_PAGE, &offer).unwrap();
        assert!(empty.products().is_empty());
        assert_eq!(
            empty.book(CLASS_PAGE.as_bytes()),
            empty_book(CLASS_PAGE.as_bytes())
        );
    }

    #[test]
    fn other_categories_get_an_empty_book() {
        let page = page();
        let empty = page.book(b"COSTUMES");
        assert_eq!(empty, empty_book(b"COSTUMES"));
        // The bytes of before: f0 the category, then two empty vectors of objects, written as
        // HandlePaymentMethods writes its own (`2e 00 08`).
        let mut expected = vec![0x08, 0x08];
        expected.extend_from_slice(b"COSTUMES");
        expected.extend_from_slice(&[
            0xbe, 0x01, 0x2e, 0x00, 0x08, 0xbe, 0x02, 0x2e, 0x00, 0x08, 0x1e,
        ]);
        assert_eq!(empty, expected);
        // S1's other class page, of conveyances, is the catalogue's.
        assert_eq!(
            page.book(b"PLAYERCLASS_CONVEYANCES"),
            empty_book(b"PLAYERCLASS_CONVEYANCES")
        );
    }

    /// A purchase update as products.rs wrote it with the binfab tree: f0, f1 a
    /// price, f2 and f3 two varints, f5 the transaction.
    fn update_before(
        product: &[u8],
        currency: &[u8],
        numbers: [u64; 2],
        transaction: &[u8],
    ) -> Vec<u8> {
        let varint = |number, value| Field {
            number,
            value: Value::Varint(value),
        };
        binfab::encode_sections(&[Object {
            fields: vec![
                Field {
                    number: 0,
                    value: Value::Bytes(product),
                },
                Field {
                    number: 1,
                    value: Value::Object(Object {
                        fields: vec![
                            Field {
                                number: 0,
                                value: Value::Bytes(currency),
                            },
                            varint(1, 0),
                            varint(2, 0),
                        ],
                    }),
                },
                varint(2, numbers[0]),
                varint(3, numbers[1]),
                Field {
                    number: 5,
                    value: Value::Bytes(transaction),
                },
            ],
        }])
    }

    #[test]
    fn purchases_are_answered_in_the_s1_forms() {
        let transaction = transaction_id();
        assert_eq!(transaction.len(), 36);
        assert_eq!(&transaction[14..15], "4");
        assert_ne!(transaction, transaction_id());
        // Gone through: the bytes of before.
        let granted = purchase_granted(b"PLAYERCLASS_ICESAGE", b"ZQC", 0, &transaction);
        assert_eq!(
            granted,
            update_before(
                b"PLAYERCLASS_ICESAGE",
                b"ZQC",
                [0, 0],
                transaction.as_bytes()
            )
        );
        let doc = parse(&granted);
        let root = doc.root().unwrap();
        let numbers: Vec<u64> = root.fields.iter().map(|f| f.number).collect();
        assert_eq!(numbers, [0, 1, 2, 3, 5]);
        let price = root.get(1).unwrap().as_object().unwrap();
        assert_eq!(price.str(0), Some("ZQC"));
        assert_eq!(price.get(1), Some(&Value::Varint(0)));
        assert_eq!(root.str(5), Some(transaction.as_str()));
        // Refused: S1's refusal form, its varints 2 and 6, naming the product.
        let refused = purchase_refused(b"ZQ_BUNDLE", b"ZQC", PurchaseRefusal::AlreadyOwn);
        assert_eq!(refused, update_before(b"ZQ_BUNDLE", b"", [2, 6], b""));
        let doc = parse(&refused);
        let root = doc.root().unwrap();
        assert_eq!(root.str(0), Some("ZQ_BUNDLE"));
        assert_eq!(root.get(2).and_then(Value::as_zigzag), Some(1));
        assert_eq!(root.get(3).and_then(Value::as_zigzag), Some(3));
        assert_eq!(root.str(5), Some(""));
        // A product that is not UTF-8 is still answered.
        let odd = purchase_refused(&[0xff, b'Z'], b"", PurchaseRefusal::ProductNotFound);
        assert!(parse(&odd).root().unwrap().str(0).is_some());
    }

    /// The install `TRV_INSTALL` names (a 103-457 one), if it is set and there.
    fn install() -> Option<Install> {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            eprintln!("TRV_INSTALL is not set: skipped");
            return None;
        };
        let root = std::path::PathBuf::from(root);
        if !root.join("manifest.txt").is_file() {
            eprintln!("no TRV install at {}: skipped", root.display());
            return None;
        }
        Some(Install::open(root).expect("the install opens"))
    }

    #[test]
    fn the_install_holds_every_class_products_keys_and_image() {
        let Some(install) = install() else { return };
        let english = LanguageTable::load(&install, "en").expect("the English table");
        let exact: HashSet<&str> = english.iter().map(|(key, _)| key).collect();
        let page = page();
        let (mut keys, mut same_case, mut images) = (0, 0, 0);
        let (mut missing, mut no_image) = (Vec::new(), Vec::new());
        // And the store's products, data/store.yaml's every row with the collectables' pictures.
        let data = super::super::StoreData::builtin();
        let store = data.products().into_iter().map(|product| {
            let [name_key, description_key] = product.keys;
            [name_key, description_key, product.image]
        });
        let pictures = data.collectables.pictures.values();
        let pictures = pictures.map(|image| [String::new(), String::new(), image.clone()]);
        let store = store.chain(pictures);
        let classes = page.products().iter().map(|product| {
            [&product.name_key, &product.description_key, &product.image].map(String::clone)
        });
        let products: Vec<[String; 3]> = classes.chain(store).collect();
        for [name_key, description_key, image] in &products {
            for key in [name_key, description_key]
                .into_iter()
                .filter(|k| !k.is_empty())
            {
                if english.get(key).is_some() {
                    keys += 1;
                    same_case += usize::from(exact.contains(key.as_str()));
                } else {
                    missing.push(key.clone());
                }
            }
            if image.is_empty() || install.entry(image).is_some() {
                images += 1;
            } else {
                no_image.push(image.clone());
            }
        }
        eprintln!(
            "store: {keys} of {} name and description keys in the English table \
             ({same_case} in the same case), {images} of {} images in the install",
            keys + missing.len(),
            products.len()
        );
        assert_eq!(page.products().len(), 18);
        assert!(
            missing.is_empty(),
            "keys not in the English table: {missing:?}"
        );
        assert!(
            no_image.is_empty(),
            "images not in the install: {no_image:?}"
        );
    }
}
