//! The store's catalogue: the class page ([`ClassPage`]) and the products of data/store.yaml
//! ([`StoreData`]), checked against the install's items at load, and the book that answers
//! `RequestProductList` for each tab.
//!
//! A product that gives only items uses the form the client checks bag room for (FACT,
//! `FUN_140380e40`): f8 names its entitlement, its own id, which its book's f2
//! holds with f1 true and one Item grant per prefab; a product of items with a boost among them
//! also lists them in f11, where the client's active-boost test reads them (FACT). Any other lists
//! its grants in f11, drawn Owned once every collectable or recipe it grants is in the player's
//! 0x1BC; a buy-once key goes in f14 and makes it owned once the account holds the key (FACT, the
//! ownership steps). A pack, a row's `pack` or a Deals row, carries f26 [`PACK_KIND`], so that the
//! store window draws it on a pack's tile, as its art is (FACT). Other fields are the class
//! products' ([`super::store`]). Name and description
//! keys are `$StoreProduct_`, the id in small letters or the row's key, then `_name` or
//! `_description` (OBSERVED).
//!
//! A purchase names a product of a book the player is served ([`Catalog::resolve`]); a product of
//! no tab only an admin grants ([`Catalog::product`], [`Catalog::list`]). "BUY FOR TRADE": a
//! product of items whose bound ones have a tradable copy lists the copies as its tradable grants
//! (f15), and with a cubit price f21, so the client offers to buy it for trade (FACT
//! `FUN_14037d7f0`, `FUN_14040d900`) and sends its id with `_TRADABLE` (FACT, OBSERVED 2 of 2);
//! that purchase gives the copies, ownership aside ([`Uses::tradable_copies`]). A coin or an unlocker
//! gives a product through the class rule's book of conveyances ([`Catalog::unlock`],
//! [`super::store::conveyance`]). Patron: [`Catalog::patron`], [`Catalog::patron_stats`]. Deals
//! are per player ([`DealBook`]), windows and sales govern listing and prices ([`Sales`]), and
//! `world.store` adds or replaces rows ([`StoreData::with_file`]).
//!
//! The load check drops, with a warning, a product of an item the install lacks ([`Uses`]), of a
//! collectable or recipe players cannot own, or whose name, description or image the install lacks
//! ([`WorldContent::shown`]); an item trvd runs no use of yet is sold all the same. Grant targets
//! go on the wire as trvd's players own them. A row's `also` lists it on more tabs, as the
//! official books list a pack on its own tab and on Deals, a costume on Style and on Costumes
//! (OBSERVED, S1).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{LazyLock, Mutex, PoisonError};

use libretrv_content::tables::{Claims, Collectable, Modifier, StoreItem, collection_type};
use libretrv_entity::{BuildError, Val};
use libretrv_store::{AccountId, Actor, Currency};
use libretrv_world::boosts::{boost, effect_use};
use libretrv_world::lootbox::thrown_pinatas;
use libretrv_world::{EntityId, SessionId, WorldContent, stats};
use serde::Deserialize;
use tracing::{info, warn};

use super::deals::{DEALS, DealBook, DealView, Deals, DealsRow, Group, open, unix_ms};
use super::sales::{SaleRow, Sales};
use super::store::{
    CLASS_PAGE, ClassOffer, GRANT_PLAYER_CLASS, PACK_KIND, PurchaseRefusal, book_of,
    class_of_grant, conveyance, entitlement, grant, listed, prices_of,
};
use super::{ClassPage, PlayerBuilder};
use crate::telemetry::lists::List::ProductBook;
use crate::world::classes::enum_name;

/// The credits' currency code (FACT, `$Currency_TWC_Description`).
pub const CREDITS: &str = "TWC";
/// The cubits' currency code (FACT, `$Currency_TWP_Description`).
pub const CUBITS: &str = "TWP";
/// `KGrantType` Recipe (FACT, the enum table at `0x141352330`).
pub const GRANT_RECIPE: i64 = 1;
/// `KGrantType` Item (FACT, as [`GRANT_RECIPE`]).
pub const GRANT_ITEM: i64 = 5;
/// `KGrantType` InventoryExpansion (FACT, as [`GRANT_RECIPE`]): a new account's bags a step
/// bigger (`libretrv_world::new_start`).
pub const GRANT_EXPANSION: i64 = 22;
/// `KGrantType` Equipment (FACT, as [`GRANT_RECIPE`]): a style, by its whole blueprint name.
pub const GRANT_EQUIPMENT: i64 = 7;
/// `KGrantType` Skin (FACT, as [`GRANT_RECIPE`]): a costume.
pub const GRANT_SKIN: i64 = 8;
/// `KGrantType` AuctionSlot (FACT, as [`GRANT_RECIPE`]): one more Marketplace listing slot, the
/// store's `MARKETPLACE_SLOT` (`libretrv_world::market::BOUGHT_SLOTS_KEY`).
pub const GRANT_AUCTION_SLOT: i64 = 24;
/// `KGrantType` ItemLimitExpansion (FACT: the name's string, and the number the carry limits'
/// service handles, `FUN_140769ed0`): its amount added to its item's carry limit, a Mana
/// Maximizer's product (`libretrv_world::item_limits`).
pub const GRANT_ITEM_LIMIT_EXPANSION: i64 = 29;
/// A product id's ending that names the product before it (FACT, the exe strips it).
const DEAL_CONVEYANCE: &str = "_DEAL_CONVEYANCE";
/// A product id's ending that buys the product before it for trade (FACT string; OBSERVED, both
/// cubit purchases of the goldens).
const TRADABLE: &str = "_TRADABLE";
/// What a bound item's path holds beside its tradable copy's (FACT: `goldenkey_notrade` and
/// `goldenkey`, the patron coins, the name changer, the fishing net in the 103-457 install).
const NOTRADE: &str = "_notrade";
/// The tab of the products [`StoreData::new`] names (FACT, the tab list `FUN_14037f880`).
const NEW: &str = "RECENTLY_ADDED";
/// A product id's ending that names the product a coin or an unlocker gives (FACT, the exe strips
/// it).
const CONVEYANCE: &str = "_CONVEYANCE";
/// What a category's grant-only book is named by: the category, then this (FACT, the client asks
/// for it in a coin's claim mode; OBSERVED `PLAYERCLASS_CONVEYANCES`, `UNLOCKS_CONVEYANCES`).
const CONVEYANCES: &str = "_CONVEYANCES";
/// The most products a tab's book lists: the official server's longest book, the Style tab's 157
/// (OBSERVED, S1). The client draws every tile of a tab in one frame (FACT `FUN_140383690`), and
/// its watchdog ends the game once a frame has run 20 s (FACT `FUN_1401f7210`, `FUN_1408ade20`):
/// 670 Style tiles did (OBSERVED, three crashes).
const MOST_LISTED: usize = 157;

/// The collectables a grant names: the collection table, the `KGrantType`, and the
/// `KCollectionType` the client's handler finds by the grant type's name (FACT: the two enums,
/// `FUN_140652c00`; Equipment's is EquipmentAppearance, a costume's styles).
const COLLECTABLES: [(&str, i64, i64); 16] = [
    ("recipe", GRANT_RECIPE, 1),
    ("pet", 2, 3),
    ("mount", 3, 2),
    ("equipment", GRANT_EQUIPMENT, 0),
    ("skin", GRANT_SKIN, 4),
    ("cart", 10, 5),
    ("flask", 11, 6),
    ("wings", 12, 7),
    ("tome", 13, 8),
    ("boat", 14, 9),
    ("sail", 15, 10),
    ("fishingpole", 16, 11),
    ("flaskeffect", 18, 13),
    ("aura", 23, 15),
    ("badge", 25, 14),
    ("secondaryskin", 28, 17),
];

/// `KGrantType` Collectable, which names a collectable of any kind (FACT, as [`GRANT_RECIPE`]).
const GRANT_COLLECTABLE: i64 = 9;

/// The `KCollectionType` of a claim's collectables that [`Catalog::claimed`] gives as a recipe
/// grant ([`GRANT_RECIPE`]), not as a collectable: `recipe_prismatic_*_knowledge` lists its
/// recipe so (FACT, `ClaimCollectable`).
const CLAIMED_RECIPE: i64 = collection_type::RECIPE;

/// The collectable the grant of `KGrantType` `kind` naming `target` gives, its `KCollectionType`
/// and its key as `players` spell it; `None` for a grant of no collectable, a recipe's among
/// them, and for one trvd's players cannot own.
pub(crate) fn granted_collectable<'a>(
    players: &'a PlayerBuilder,
    kind: i64,
    target: &str,
) -> Option<(i64, &'a str)> {
    let found = COLLECTABLES.iter().find(|(_, grant, _)| *grant == kind);
    let collection = match found {
        Some((_, GRANT_RECIPE, _)) => return None,
        Some((_, _, collection)) => *collection,
        None if kind == GRANT_COLLECTABLE => players.kind_of(target)?,
        None => return None,
    };
    Some((collection, players.collectable_key(collection, target)?))
}

const STORE_YAML: &str = include_str!("../../../../../data/store.yaml");

/// data/store.yaml: the store's rows (the file's comments say what each makes).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoreData {
    /// The class page's prices and order.
    pub(crate) class_page: ClassOffer,
    /// The boxes, three products each.
    pub(crate) boxes: Vec<BoxRow>,
    /// The products, one each.
    pub(crate) products: Vec<ProductRow>,
    /// The collectables and recipes of a group of each collection table.
    pub(crate) collectables: CollectablesRow,
    /// The products the New tab lists beside their own tab.
    pub(crate) new: Vec<String>,
    /// The claims play pays.
    #[serde(default)]
    pub(crate) earn: EarnRow,
    /// The Chaos Factor every account has, and its daily Chaos Chest's upgrade.
    #[serde(default)]
    pub(crate) chaos_factor: ChaosFactorData,
    /// Patron.
    #[serde(default)]
    pub(crate) patron: PatronRow,
    /// The deals' turns.
    #[serde(default)]
    pub(crate) deals: DealsRow,
    /// The sales.
    #[serde(default)]
    pub(crate) sales: Vec<SaleRow>,
    /// The named lists an admin grants.
    #[serde(default)]
    pub(crate) entitlements: Vec<ListRow>,
}

/// A runtime store file (`world.store`): rows of data/store.yaml's form.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct StoreFile {
    boxes: Vec<BoxRow>,
    products: Vec<ProductRow>,
    new: Vec<String>,
    sales: Vec<SaleRow>,
    entitlements: Vec<ListRow>,
}

/// The patron row of data/store.yaml.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatronRow {
    /// The account's entitlement a product's Patron days lengthen; no Patron when empty.
    pub entitlement: String,
    /// The level the own entity shows while it lasts.
    pub level: i64,
    /// What it adds and multiplies, by the stats' exe names ([`libretrv_world::stats::NAMES`]).
    #[serde(default)]
    pub stats: BTreeMap<String, BTreeMap<String, f32>>,
    /// What it adds to the Chaos Factor, and how many times each Chaos Factor reward is given
    /// (`crate::world::host`'s `chaos_factor`).
    #[serde(default)]
    pub chaos_factor: ChaosFactorRow,
    /// Its source.
    #[expect(dead_code, reason = "the row's source is for the file's readers")]
    pub src: String,
}

/// The patron row's `chaos_factor`.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChaosFactorRow {
    /// Added to the Chaos Factor.
    #[serde(default)]
    pub add: i64,
    /// Each reward's chests multiplied by it; once when 0.
    #[serde(default)]
    pub times: u32,
}

/// The chaos_factor row of data/store.yaml (`crate::world::host`'s `chaos_factor`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChaosFactorData {
    /// The factor every account has before its Chaos Coins and a Patron's add.
    #[serde(default)]
    pub(crate) base: i64,
    /// What each daily Chaos Chest also gives, by chance; nothing when `None`.
    #[serde(default)]
    pub(crate) pouch: Option<PouchRow>,
    /// Its source.
    #[serde(default)]
    #[expect(dead_code, reason = "the row's source is for the file's readers")]
    src: String,
}

/// An item a daily Chaos Chest also gives, `chance` times in 100.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PouchRow {
    pub(crate) item: String,
    pub(crate) chance: u32,
}

/// The earn row of data/store.yaml.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EarnRow {
    /// What a mastery reward's id follows in its claim's key; none paid when empty.
    pub mastery: String,
    /// What a Geode mastery reward's id follows in its claim's key; none paid when empty or
    /// left out.
    #[serde(default)]
    pub geode: String,
    /// Its source.
    #[expect(dead_code, reason = "the row's source is for the file's readers")]
    pub src: String,
}

/// A box row of data/store.yaml.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoxRow {
    /// The tab that lists it.
    pub tab: String,
    /// The products' id, before `single`, `_11` or `_33`.
    pub id: String,
    /// What the one box's id ends with.
    #[serde(default)]
    pub single: String,
    /// The box.
    pub item: String,
    /// What the 33 come with.
    pub bonus: String,
    /// The one box's price in credits.
    pub credits: u32,
    /// The one box's price in cubits.
    pub cubits: Option<u32>,
    /// The three products' images.
    pub images: [String; 3],
    /// Its source.
    #[expect(dead_code, reason = "the row's source is for the file's readers")]
    pub src: String,
}

/// A product row of data/store.yaml.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProductRow {
    /// The tab that lists it; none for a product only an admin grants.
    pub tab: Option<String>,
    /// Its home category, f20, when not its tab.
    pub home: Option<String>,
    /// Its id; an item stack's by the family rule when left out.
    pub id: Option<String>,
    /// Its keys' stem, when not its id in small letters.
    pub key: Option<String>,
    /// What it gives: each prefab and its count.
    #[serde(default)]
    pub items: BTreeMap<String, u32>,
    /// What else it gives: each `KGrantType` and its target or targets.
    #[serde(default)]
    pub grants: BTreeMap<i64, Targets>,
    /// The carry limits it expands: each item path and the amount
    /// ([`GRANT_ITEM_LIMIT_EXPANSION`]).
    #[serde(default)]
    pub limits: BTreeMap<String, u32>,
    /// Its name key, when not by the rule.
    pub name: Option<String>,
    /// Its description key, when not by the rule; empty for none.
    pub description: Option<String>,
    /// Its price in credits.
    pub credits: Option<u32>,
    /// Its price in cubits.
    pub cubits: Option<u32>,
    /// The credits it gives, which no grant type names (FACT).
    #[serde(default)]
    pub gives_credits: u32,
    /// The days of Patron it gives, which no grant type names (FACT).
    #[serde(default)]
    pub patron_days: u32,
    /// Its Patron tile's months, f23.
    pub months: Option<u32>,
    /// Its buy-once key, f14.
    pub once: Option<String>,
    /// Its image; none when empty.
    #[serde(default)]
    pub image: String,
    /// On the Deals tab, its group.
    pub deal: Option<Group>,
    /// When it is first listed, RFC 3339.
    pub from: Option<String>,
    /// When it is listed no more, RFC 3339.
    pub until: Option<String>,
    /// Its sticker's "[Nx] Value!", f24.
    pub value: Option<u32>,
    /// Whether it is a pack, drawn on a pack's tile, as its art is (f26; [`PACK_KIND`]).
    #[serde(default)]
    pub pack: bool,
    /// The other tabs that list it, where its home is its row's, else that tab (OBSERVED, S1: a
    /// costume's home is the book's, STYLE or COSTUMES, 63 of 63; a pack on Deals keeps its own,
    /// 7 of 7).
    #[serde(default)]
    pub also: Vec<String>,
    /// Its source.
    #[expect(dead_code, reason = "the row's source is for the file's readers")]
    pub src: String,
}

/// A row's targets of one `KGrantType`: one, or a list of them.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Targets {
    /// One target.
    One(String),
    /// Several.
    Many(Vec<String>),
}

impl Targets {
    /// Each target.
    fn each(&self) -> &[String] {
        match self {
            Self::One(target) => std::slice::from_ref(target),
            Self::Many(targets) => targets,
        }
    }
}

/// A named list of data/store.yaml: what an admin's grant of its entitlement
/// gives, as a product row gives it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListRow {
    /// Its entitlement's id.
    pub id: String,
    /// What it gives: each prefab and its count.
    #[serde(default)]
    pub items: BTreeMap<String, u32>,
    /// What else it gives: each `KGrantType` and its target or targets.
    #[serde(default)]
    pub grants: BTreeMap<i64, Targets>,
    /// The credits it gives.
    #[serde(default)]
    pub gives_credits: u32,
    /// The days of Patron it gives.
    #[serde(default)]
    pub patron_days: u32,
    /// Its source.
    #[expect(dead_code, reason = "the row's source is for the file's readers")]
    pub src: String,
}

/// The collectables row of data/store.yaml.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CollectablesRow {
    /// The tab that lists them.
    pub tab: String,
    /// The tables by kind (`mount`).
    pub tables: BTreeMap<String, TableRow>,
    /// The collectables' own pictures, by key: only these are sold.
    #[serde(default)]
    pub pictures: BTreeMap<String, String>,
    /// The collectables, by key, of another price.
    pub observed: BTreeMap<String, u32>,
}

/// A collection table's group sold and its price.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableRow {
    /// The group whose members are sold.
    pub group: String,
    /// Their price in credits.
    pub credits: u32,
    /// Its source.
    #[expect(dead_code, reason = "the row's source is for the file's readers")]
    pub src: String,
}

impl StoreData {
    /// The data file built into the binary.
    ///
    /// # Panics
    ///
    /// Never: the catalogue's tests read it.
    pub fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<StoreData> =
            LazyLock::new(|| StoreData::parse(STORE_YAML).expect("built-in store data"));
        &BUILTIN
    }

    /// Store data of the file's form from `text`.
    ///
    /// # Errors
    ///
    /// The YAML's error, for text of another form.
    pub fn parse(text: &str) -> Result<Self, serde_norway::Error> {
        serde_norway::from_str(text)
    }

    /// What the class page sells every class for and in which order ([`ClassPage::build`]).
    #[must_use]
    pub fn class_page(&self) -> &ClassOffer {
        &self.class_page
    }

    /// These rows and those of the runtime file `text` (`world.store`) after them: its boxes,
    /// products, New products, sales and named lists, one of an id these hold in its place.
    ///
    /// # Errors
    ///
    /// The YAML's error, for text of another form.
    pub fn with_file(&self, text: &str) -> Result<Self, serde_norway::Error> {
        let file: StoreFile = serde_norway::from_str(text)?;
        let mut data = self.clone();
        data.boxes.extend(file.boxes);
        data.products.extend(file.products);
        data.new.extend(file.new);
        data.sales.extend(file.sales);
        data.entitlements.extend(file.entitlements);
        Ok(data)
    }

    /// Every product the rows make, in file order, boxes first, a later product of an id in the
    /// place of the earlier; a row that does not read is left out with a warning.
    #[must_use]
    pub(crate) fn products(&self) -> Vec<Product> {
        let mut products = Vec::new();
        for row in &self.boxes {
            let sizes = [(&row.single[..], 1, 1), ("_11", 11, 10), ("_33", 33, 30)];
            for ((suffix, count, times), image) in sizes.into_iter().zip(&row.images) {
                let mut grants = vec![(GRANT_ITEM, row.item.clone(), count)];
                grants.extend((count == 33).then(|| (GRANT_ITEM, row.bonus.clone(), 1)));
                let id = format!("{}{suffix}", row.id);
                products.push(Product {
                    keys: store_keys(&id.to_ascii_lowercase()),
                    id,
                    tab: Some(row.tab.clone()),
                    home: row.tab.clone(),
                    grants,
                    prices: [Some(row.credits * times), row.cubits.filter(|_| count == 1)],
                    image: image.clone(),
                    ..Product::default()
                });
            }
        }
        for row in &self.products {
            let mut grants = row_grants(&row.items, &row.grants);
            let limits = row.limits.iter();
            grants.extend(limits.map(|(item, n)| (GRANT_ITEM_LIMIT_EXPANSION, item.clone(), *n)));
            let home = row.home.clone().or_else(|| row.tab.clone());
            let id = row.id.clone().or_else(|| stack_id(&grants));
            let (Some(id), Some(home)) = (id, home) else {
                warn!(items = ?row.items, "a store row with no id or no home, left out");
                continue;
            };
            let window = [&row.from, &row.until].map(|at| at.as_deref().map(unix_ms));
            if window.iter().any(|at| matches!(at, Some(None))) {
                warn!(product = %id, "a store row of a time that does not read, left out");
                continue;
            }
            let stem = row.key.clone().unwrap_or_else(|| id.to_ascii_lowercase());
            let [name, description] = store_keys(&stem);
            products.push(Product {
                keys: [
                    row.name.clone().unwrap_or(name),
                    row.description.clone().unwrap_or(description),
                ],
                id,
                tab: row.tab.clone(),
                home,
                grants,
                prices: [row.credits, row.cubits],
                image: row.image.clone(),
                gives_credits: row.gives_credits,
                patron_days: row.patron_days,
                months: row.months,
                once: row.once.clone(),
                deal: row.deal,
                window: window.map(Option::flatten),
                value: row.value,
                pack: row.pack || row.tab.as_deref() == Some(DEALS),
                also: (row.also.iter())
                    .map(|tab| (tab.clone(), row.home.clone().unwrap_or_else(|| tab.clone())))
                    .collect(),
                ..Product::default()
            });
        }
        let (mut kept, mut places) = (Vec::<Product>::new(), BTreeMap::new());
        for product in products {
            match places.get(&product.id) {
                Some(&place) => kept[place] = product,
                None => {
                    places.insert(product.id.clone(), kept.len());
                    kept.push(product);
                }
            }
        }
        kept
    }

    /// The named lists, each a product of no tab, a later list of an id in the place of the
    /// earlier.
    #[must_use]
    pub(crate) fn lists(&self) -> BTreeMap<String, Product> {
        let lists = self.entitlements.iter().map(|row| Product {
            id: row.id.clone(),
            grants: row_grants(&row.items, &row.grants),
            gives_credits: row.gives_credits,
            patron_days: row.patron_days,
            ..Product::default()
        });
        lists.map(|list| (list.id.clone(), list)).collect()
    }

    /// The products the collectables row makes from `content`'s collection tables, recipes and
    /// items, each priced in credits alone; a member with no item is left out with a warning.
    #[must_use]
    pub(crate) fn families(&self, content: &WorldContent) -> Vec<Product> {
        let mut products = Vec::new();
        let row = &self.collectables;
        let mut unpriced: BTreeSet<&String> = row.observed.keys().collect();
        let mut unpictured: BTreeSet<&String> = row.pictures.keys().collect();
        for (name, grant, _) in COLLECTABLES {
            let (Some(table), Some(groups)) = (row.tables.get(name), content.collections.get(name))
            else {
                continue;
            };
            let groups = groups.iter().filter(|(group, _)| *group == table.group);
            for key in groups.flat_map(|(_, keys)| keys) {
                let Some(image) = row.pictures.get(key) else {
                    continue;
                };
                unpictured.remove(key);
                // A recipe is named by the item it makes (OBSERVED, the framework products).
                let named = if grant == GRANT_RECIPE {
                    let made = content.recipes.get(key).and_then(|r| r.results.first());
                    made.map_or("", |result| &result.prefab)
                } else {
                    key
                };
                let Some(item) = content.items.get(named) else {
                    warn!(%key, "a store collectable of no item, left out");
                    continue;
                };
                unpriced.remove(key);
                let id = key.strip_prefix("collections/").unwrap_or(key);
                products.push(Product {
                    id: format!("STORE_{}", id.replace('/', "_").to_ascii_uppercase()),
                    keys: [item.name_key.clone(), item.description_key.clone()],
                    tab: Some(row.tab.clone()),
                    home: row.tab.clone(),
                    grants: vec![(grant, key.clone(), 1)],
                    prices: [Some(*row.observed.get(key).unwrap_or(&table.credits)), None],
                    image: image.clone(),
                    ..Product::default()
                });
            }
        }
        for key in unpriced {
            warn!(%key, "a store price of no collectable sold, left out");
        }
        for key in unpictured {
            warn!(%key, "a store picture of no collectable of a group sold, left out");
        }
        products
    }
}

/// `product`, when it gives a costume (8 Skin) and no style (7 Equipment), with the styles named
/// after each of its costumes ([`super::Costumes::pieces_by_name`], INFERRED), logged; a row
/// that lists styles keeps them as they are.
fn with_named_pieces(mut product: Product, players: &PlayerBuilder) -> Product {
    let kinds = || product.grants.iter().map(|(kind, ..)| *kind);
    if !kinds().any(|kind| kind == GRANT_SKIN) || kinds().any(|kind| kind == GRANT_EQUIPMENT) {
        return product;
    }
    let (costumes, looks) = (players.costumes(), players.looks());
    let named = product
        .grants
        .iter()
        .filter(|(kind, ..)| *kind == GRANT_SKIN);
    let mut pieces: Vec<&str> = Vec::new();
    for (_, costume, _) in named {
        for piece in costumes.pieces_by_name(looks, costume) {
            if !pieces.contains(&piece) {
                pieces.push(piece);
            }
        }
    }
    if !pieces.is_empty() {
        let named = pieces.join(", ");
        info!(product = %product.id, pieces = %named, "a costume row without styles gets its pieces by name");
        let grants = pieces
            .into_iter()
            .map(|piece| (GRANT_EQUIPMENT, piece.to_owned(), 1));
        product.grants.extend(grants);
    }
    product
}

/// The grants of a row's `items`, each an Item grant of its count, then of its other `grants`, one
/// each.
fn row_grants(
    items: &BTreeMap<String, u32>,
    grants: &BTreeMap<i64, Targets>,
) -> Vec<(i64, String, u32)> {
    let items = items
        .iter()
        .map(|(item, count)| (GRANT_ITEM, item.clone(), *count));
    let others = grants.iter().flat_map(|(kind, targets)| {
        let targets = targets.each().iter();
        targets.map(|target| (*kind, target.clone(), 1))
    });
    items.chain(others).collect()
}

/// The stat and the operation of a Patron row's `op` (`add` or `multiply`) of `stat`, by its exe
/// name; `None` for either unknown.
fn patron_stat(op: &str, stat: &str) -> Option<(i64, i64)> {
    let op = match op {
        "add" => stats::op::ADD,
        "multiply" => stats::op::MULTIPLY,
        _ => return None,
    };
    let stat = stats::NAMES.iter().position(|name| *name == stat)?;
    Some((i64::try_from(stat).ok()?, op))
}

/// The name and description keys of the key stem `stem` (module docs).
fn store_keys(stem: &str) -> [String; 2] {
    ["name", "description"].map(|what| format!("$StoreProduct_{stem}_{what}"))
}

/// The id of a stack of one item under `item/`: `ITEM_`, its path after `item/` in capitals with
/// `/` as `_`, then `_` and the count (OBSERVED, every store stack of that form).
fn stack_id(grants: &[(i64, String, u32)]) -> Option<String> {
    let [(GRANT_ITEM, item, count)] = grants else {
        return None;
    };
    let path = item.strip_prefix("item/")?.replace('/', "_");
    Some(format!("ITEM_{}_{count}", path.to_ascii_uppercase()))
}

/// One product of the store's rows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Product {
    /// Its id: `ITEM_LOOTBOX_GEMS_BOOSTER_11`.
    pub id: String,
    /// Its name and description keys: `$StoreProduct_item_lootbox_gems_booster_11_name`, ...
    pub keys: [String; 2],
    /// The tab that lists it; none for one only an admin grants.
    pub tab: Option<String>,
    /// Its home category, f20.
    pub home: String,
    /// What it gives: each `KGrantType`, target and count.
    pub grants: Vec<(i64, String, u32)>,
    /// The collectables a claim gives, each `KCollectionType` and key.
    pub collectables: Vec<(i64, String)>,
    /// Its prices in credits and in cubits.
    pub prices: [Option<u32>; 2],
    /// Its image; none when empty.
    pub image: String,
    /// The credits it gives, beside what it grants.
    pub gives_credits: u32,
    /// The cubits it gives.
    pub gives_cubits: u32,
    /// The days of Patron it gives.
    pub patron_days: u32,
    /// Its Patron tile's months.
    pub months: Option<u32>,
    /// Its buy-once key.
    pub once: Option<String>,
    /// On the Deals tab, its group.
    pub deal: Option<Group>,
    /// When it is listed from and until, Unix milliseconds.
    pub window: [Option<i64>; 2],
    /// Its sticker's "[Nx] Value!".
    pub value: Option<u32>,
    /// What buying it for trade gives: its items' tradable copies, each with its count; empty for
    /// a product not bought for trade ([`Uses::tradable_copies`]).
    pub tradable: Vec<(String, u32)>,
    /// Whether it is a pack: its row's say, or a row of the Deals tab, whose official products
    /// carry the mark too (OBSERVED, 39 of S1's 45).
    pub pack: bool,
    /// The other tabs that list it, each with its home there.
    pub also: Vec<(String, String)>,
}

/// What [`Catalog::claimed`] gives of a claim's items.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Claiming {
    /// Its items too: a Star Bar fill's.
    Items,
    /// None of them: a mastery reward's, of which trvd pays the cubits and credits alone.
    NoItems,
}

/// What a product is given for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cost {
    /// A purchase by the player of the session, its price in the currency it named.
    Paid(SessionId, Currency, u32),
    /// An admin's grant (`store.grant`), audited as the admin's.
    Admin(Actor),
    /// The use of the item of the player of the session, which goes with it.
    Item(SessionId, EntityId),
    /// A claim of play, which its marks mark paid.
    Claim,
    /// A claim of the Claims window its player of the session took.
    Claimed(SessionId),
}

impl Product {
    /// Its price in the currency `code` names, credits or cubits; `None` without one in it.
    #[must_use]
    pub fn cost(&self, code: &[u8]) -> Option<(Currency, u32)> {
        let currency = std::str::from_utf8(code).ok()?.parse().ok()?;
        let amount = match currency {
            Currency::Credits => self.prices[0],
            Currency::Cubits => self.prices[1],
        };
        Some((currency, amount?))
    }

    /// Whether it gives anything a player may lack: an item, a recipe, a class, a collectable,
    /// credits, cubits or Patron days; not a bag's expansion.
    fn gives(&self) -> bool {
        let kinds = [
            GRANT_ITEM,
            GRANT_PLAYER_CLASS,
            GRANT_COLLECTABLE,
            GRANT_ITEM_LIMIT_EXPANSION,
        ];
        let collectable = |kind: &i64| COLLECTABLES.iter().any(|(_, grant, _)| grant == kind);
        let granted =
            (self.grants.iter()).any(|(kind, ..)| kinds.contains(kind) || collectable(kind));
        granted
            || !self.collectables.is_empty()
            || self.gives_credits > 0
            || self.gives_cubits > 0
            || self.patron_days > 0
    }

    /// Its grants, `MTXGrant`s.
    fn grants(&self) -> Result<Vec<Val>, BuildError> {
        // A stack's count, which an f32 holds exactly.
        let grants = self.grants.iter();
        let grants = grants.map(|(kind, target, count)| grant(*kind, target, *count as f32));
        grants.collect()
    }

    /// The product as an unlocker of `category` shows it, `OnProductLoaded`'s `MTXProduct` of the
    /// category's grant-only book (OBSERVED form, the mana unlocker's).
    fn hidden(&self, category: &str) -> Result<Vec<u8>, BuildError> {
        let [name, description] = &self.keys;
        let keys = [self.id.as_str(), name, description];
        let book = format!("{category}{CONVEYANCES}");
        Ok(conveyance(keys, &book, None, self.grants()?)?.encode())
    }

    /// The product of the home `home`, an `MTXProduct`, and for one of items only its
    /// entitlement, an `MTXEntitlement` (module docs); with months, a Patron tile's (OBSERVED,
    /// every Patron product; its f19 `PATRON` never travels by the schema and has no reader,
    /// FACT), with a value its sticker's in f24 (FACT).
    fn objects(&self, home: &str, boost: bool) -> Result<(Val, Option<Val>), BuildError> {
        let [name, description] = &self.keys;
        let prices = prices_of(self.prices)?;
        let keys = [self.id.as_str(), name, description];
        let grants = self.grants()?;
        let once = self.once.as_deref();
        let items = self.grants.iter().all(|(kind, ..)| *kind == GRANT_ITEM);
        let (mut product, granted) = if items && !boost && !grants.is_empty() {
            let product = listed(keys, &self.image, prices, home, None, once)?;
            (product, Some(entitlement(&self.id, true, grants)?))
        } else {
            let product = listed(keys, &self.image, prices, home, Some(grants), once)?;
            (product, None)
        };
        if let Some(months) = self.months {
            product
                .set(12, Val::Bool(true))?
                .set(17, Val::Bool(true))?
                .set(23, Val::Int(months.into()))?;
        }
        if let Some(value) = self.value {
            product.set(24, Val::Int(value.into()))?;
        }
        if self.pack {
            product.set_read(26, Val::Str(PACK_KIND.to_owned()))?;
        }
        if !self.tradable.is_empty() {
            let copies = self.tradable.iter();
            let copies = copies.map(|(item, count)| grant(GRANT_ITEM, item, *count as f32));
            product.set(15, Val::List(copies.collect::<Result<_, _>>()?))?;
            // TWP buys the tradable copy too (FACT `FUN_14040d900`), as the goldens' cubit
            // purchases did (ours: f21 wherever a cubit price is listed).
            if self.prices[1].is_some() {
                product.set(21, Val::Bool(true))?;
            }
        }
        Ok((product.into_val(), granted))
    }
}

/// Why trvd serves no use of an item, by its path; `None` when it serves one. The contests pay out
/// only such items; the store sells any the install holds ([`Uses::served`]).
pub(crate) fn item_refusal<'a>(
    content: &'a WorldContent,
    players: &'a PlayerBuilder,
) -> impl Fn(&str) -> Option<&'static str> + 'a {
    let uses = Uses::of(content, players, &[]);
    move |path| uses.refusal(path)
}

/// The items trvd serves a use of, and the collectables and recipes its players own (module
/// docs).
struct Uses<'a> {
    content: &'a WorldContent,
    players: &'a PlayerBuilder,
    /// The prefabs, in small letters, that the boxes that open, the recipes, the upgrades and the
    /// gem forge take.
    taken: BTreeSet<String>,
    /// The ids of the products an unlocker may give: those that pass the check with no unlocker's
    /// use and give something.
    unlockable: BTreeSet<String>,
}

impl<'a> Uses<'a> {
    /// The uses of `content`, an unlocker's among them for `offered`, the products to check.
    fn of(content: &'a WorldContent, players: &'a PlayerBuilder, offered: &[Product]) -> Self {
        let (book, items) = (&content.lootboxes, &content.items.items);
        let boxes = items.iter().filter_map(|item| item.lockbox.as_ref());
        let served = boxes.flat_map(|l| l.rules.iter().filter(move |r| book.serves(l, r)));
        let keys = served.flat_map(|rule| &rule.costs).map(|cost| &cost.prefab);
        let recipes = content.recipes.iter().flat_map(|recipe| &recipe.inputs);
        let upgrades = content.upgrades.costs.values().flat_map(BTreeMap::values);
        let insurance = &content.gem_insurance.entries;
        let boosters = insurance.iter().map(|(booster, _)| booster);
        let taken = keys
            .chain(recipes.map(|input| &input.prefab))
            .chain(upgrades.flatten().map(|cost| &cost.prefab))
            .chain(boosters)
            .map(|prefab| prefab.to_ascii_lowercase())
            .collect();
        let mut uses = Self {
            content,
            players,
            taken,
            unlockable: BTreeSet::new(),
        };
        let unlockable = offered.iter().filter(|p| p.gives() && uses.passes(p));
        uses.unlockable = unlockable.map(|product| product.id.clone()).collect();
        uses
    }

    /// `product`, its grants' targets as trvd serves them, if it passes the check
    /// ([`Uses::served`], [`Uses::unshown`]); else `None`, with a warning naming it.
    fn checked(&self, mut product: Product) -> Option<Product> {
        for (kind, target, _) in &mut product.grants {
            match self.served(*kind, target) {
                Ok(owned) => *target = owned,
                Err(why) => {
                    warn!(product = %product.id, %target, "a store product of {why}, left out");
                    return None;
                }
            }
        }
        if let Some(why) = self.unshown(&product) {
            warn!(product = %product.id, "a store product of {why}, left out");
            return None;
        }
        Some(product)
    }

    /// Whether `product` passes the check ([`Uses::served`], [`Uses::unshown`]), with no warning.
    fn passes(&self, product: &Product) -> bool {
        let mut grants = product.grants.iter();
        grants.all(|(kind, target, _)| self.served(*kind, target).is_ok())
            && self.unshown(product).is_none()
    }

    /// The target of the grant of `KGrantType` `kind` naming `target` as trvd serves it: an
    /// item's path, a collectable's or a recipe's key, an exe class's enum name; or why not. An
    /// item the install holds is served whether or not trvd runs its use yet: buying it puts it
    /// in the bag (the owner's rule, 2026-12-05: the store keeps what is not built yet).
    fn served(&self, kind: i64, target: &str) -> Result<String, &'static str> {
        let recipes = &self.content.recipes;
        let owned = match kind {
            GRANT_ITEM | GRANT_ITEM_LIMIT_EXPANSION => {
                return self.lacked(target).map_or(Ok(target.to_owned()), Err);
            }
            GRANT_RECIPE => recipes.get(target).map(|recipe| recipe.id.as_str()),
            GRANT_PLAYER_CLASS => enum_name(target),
            GRANT_EXPANSION | GRANT_AUCTION_SLOT => Some(""),
            _ => granted_collectable(self.players, kind, target).map(|(_, key)| key),
        };
        owned
            .map(str::to_owned)
            .ok_or("a grant its players cannot own")
    }

    /// Why the client cannot show the listed `product`: a name or description key the language
    /// table lacks, or an image the install lacks; `None` when it can, for a product of no tab,
    /// and for content that read neither.
    fn unshown(&self, product: &Product) -> Option<&'static str> {
        let shown = &self.content.shown;
        if shown.is_empty() || product.tab.is_none() {
            return None;
        }
        let unnamed = |key: &String| !key.is_empty() && !shown.text(key);
        if product.keys.iter().any(unnamed) {
            return Some("a name or description the install lacks");
        }
        let image = &product.image;
        (!image.is_empty() && !shown.image(image)).then_some("an image the install lacks")
    }

    /// The tradable copies of the items of `product`, which buying it for trade gives: each bound
    /// item's path without `_notrade`, an item the install holds, which trades by trvd's rule
    /// (`libretrv_world::trade::trade_flag`); an item that trades already
    /// itself. None for a product of other grants or of the Deals tab (whose deals each player
    /// claims), an item with no such copy, or items that all trade already (ours: the official
    /// rule is the server's, UNKNOWN).
    fn tradable_copies(&self, product: &Product) -> Vec<(String, u32)> {
        if product.tab.as_deref() == Some(DEALS) {
            return Vec::new();
        }
        let items = &self.content.items;
        let trades = |path: &str| {
            items
                .get(path)
                .is_some_and(libretrv_world::trade::trade_flag)
        };
        let mut copies = Vec::new();
        for (kind, item, count) in &product.grants {
            if *kind != GRANT_ITEM {
                return Vec::new();
            }
            let copy = if trades(item) {
                item.clone()
            } else {
                let copy = item.replacen(NOTRADE, "", 1);
                if copy == *item || !trades(&copy) || self.lacked(&copy).is_some() {
                    return Vec::new();
                }
                copy
            };
            copies.push((copy, *count));
        }
        let bound =
            (copies.iter().zip(&product.grants)).any(|((copy, _), (_, item, _))| copy != item);
        if bound { copies } else { Vec::new() }
    }

    /// Why the store cannot sell the item at `path`: the install lacks it; `None` when it holds
    /// it.
    fn lacked(&self, path: &str) -> Option<&'static str> {
        let held = self.content.items.get(path).is_some();
        (!held).then_some("an item the install lacks")
    }

    /// Why trvd serves no use of the item at `path`, for what pays out only items it serves (the
    /// contests' rewards); `None` when it serves one.
    fn refusal(&self, path: &str) -> Option<&'static str> {
        let (content, book) = (self.content, &self.content.lootboxes);
        let Some(def) = content.items.get(path) else {
            return Some("an item the install lacks");
        };
        let opens = def.lockbox.as_ref().is_some_and(|l| book.opens(l));
        let pinata = thrown_pinatas(content, path) == Some(true);
        let taken = self.taken.contains(&path.to_ascii_lowercase());
        let unlocks = match &def.store_item {
            Some(StoreItem::Coin(page)) => page == CLASS_PAGE,
            Some(StoreItem::Unlocker { product, .. }) => {
                let bare = product.strip_suffix(CONVEYANCE);
                let mut ids = std::iter::once(product.as_str()).chain(bare);
                bare.and_then(class_of_grant).is_some()
                    || ids.any(|id| self.unlockable.contains(id))
            }
            None => false,
        };
        let boost = boost(&content.prefabs, &content.loot_tags, def).is_some()
            || effect_use(&content.prefabs, &content.loot_tags, def)
            || libretrv_world::baits::bait(&content.prefabs, def).is_some();
        let roots = libretrv_world::gearcraft::item_roots(&content.recipes, &content.items, path);
        let gearcraft = roots.is_some();
        // An unlocker of a recipe or collectable trvd gives, or a stash, used from the bag
        // (`crate::world::host`'s unlocks).
        let gives = |found: &Collectable| match found.kind {
            collection_type::RECIPE => content.recipes.get(&found.key).is_some(),
            kind => self.players.collectable_key(kind, &found.key).is_some(),
        };
        let collects = def.unlocks.iter().any(gives) || def.random_unlock.is_some();
        // An experience coin, used from the bag (`crate::world::host`'s progress).
        let coin = def.experience_coin.is_some();
        let used = opens || pinata || taken || unlocks || boost || gearcraft || collects || coin;
        let used = used || def.gear.is_some() || def.gem.is_some();
        (!used).then_some("an item trvd serves no use of")
    }

    /// Whether `product` gives a boost ([`libretrv_world::boosts`]).
    fn boosts(&self, product: &Product) -> bool {
        let items = product
            .grants
            .iter()
            .filter(|(kind, ..)| *kind == GRANT_ITEM);
        let mut defs = items.filter_map(|(_, target, _)| self.content.items.get(target));
        defs.any(|def| boost(&self.content.prefabs, &self.content.loot_tags, def).is_some())
    }
}

/// A product of a tab's book, built: its offer and its entitlement, its own tab and when it is
/// listed.
#[derive(Clone)]
struct Listing {
    id: String,
    tab: String,
    window: [Option<i64>; 2],
    offer: Val,
    granted: Option<Val>,
    /// Its first grant's type when all it grants are collectables ([`only_collectables`]).
    only_collectables: Option<i64>,
}

/// The type of `product`'s first grant when all it grants are collectables but recipes, which a
/// tab lists after what else it sells ([`cut`]); `None` for any other product.
fn only_collectables(product: &Product) -> Option<i64> {
    let collectable = |kind: &i64| {
        *kind != GRANT_RECIPE && COLLECTABLES.iter().any(|(_, grant, _)| grant == kind)
    };
    let mut kinds = product.grants.iter().map(|(kind, ..)| kind);
    let first = *kinds.clone().next()?;
    kinds.all(collectable).then_some(first)
}

/// Cuts each tab of `tabs` to [`MOST_LISTED`] products, keeping first, each in its order, what
/// else it sells, then the collectable products last, a turn of each grant type at a time; the
/// ids still listed.
fn cut(tabs: &mut BTreeMap<String, Vec<Listing>>) -> BTreeSet<String> {
    for (tab, listed) in tabs.iter_mut() {
        let mut turns = BTreeMap::<i64, usize>::new();
        let mut keyed: Vec<_> = listed
            .drain(..)
            .map(|listing| {
                let turn = listing.only_collectables.map(|kind| {
                    let turn = turns.entry(kind).or_default();
                    *turn += 1;
                    *turn
                });
                (turn, listing)
            })
            .collect();
        keyed.sort_by_key(|(turn, _)| *turn);
        if keyed.len() > MOST_LISTED {
            let products = keyed.len();
            info!(%tab, products, kept = MOST_LISTED, "a store tab cut to the longest the client draws");
            keyed.truncate(MOST_LISTED);
        }
        listed.extend(keyed.into_iter().map(|(_, listing)| listing));
    }
    tabs.values()
        .flatten()
        .map(|listing| listing.id.clone())
        .collect()
}

/// The books built, each tab's with how many times the books had changed then
/// ([`Catalog::changes`]); a clone starts with none.
#[derive(Default)]
struct Built(Mutex<BTreeMap<String, (usize, Vec<u8>)>>);

impl Clone for Built {
    fn clone(&self) -> Self {
        Self::default()
    }
}

/// The store's catalogue (module docs): built once, its books' products by tab.
#[derive(Clone)]
pub struct Catalog {
    classes: ClassPage,
    tabs: BTreeMap<String, Vec<Listing>>,
    built: Built,
    deals: DealBook,
    products: BTreeMap<String, Product>,
    /// Each product bought for trade's purchase ([`Catalog::traded`]), by the product's id.
    for_trade: BTreeMap<String, Product>,
    lists: BTreeMap<String, Product>,
    sales: Sales,
    /// When a sale or a listed product's window begins or ends, Unix milliseconds, in order.
    edges: Vec<i64>,
    earn: EarnRow,
    chaos_factor: ChaosFactorData,
    patron: PatronRow,
}

impl Catalog {
    /// The catalogue of the class page `classes` and the products of `data` that pass the load
    /// check (module docs); the placeholder's content sells the class page alone.
    ///
    /// # Errors
    ///
    /// [`BuildError`] when the component schema refuses a product's field, which a unit test
    /// rules out for the committed schema.
    pub fn load(
        classes: ClassPage,
        data: &StoreData,
        content: &WorldContent,
        players: &PlayerBuilder,
    ) -> Result<Self, BuildError> {
        if content.items.is_empty() {
            info!("the content has no items: the store sells the class page alone");
            return Ok(Self {
                classes,
                tabs: BTreeMap::new(),
                built: Built::default(),
                deals: DealBook::default(),
                products: BTreeMap::new(),
                for_trade: BTreeMap::new(),
                lists: BTreeMap::new(),
                sales: Sales::default(),
                edges: Vec::new(),
                earn: data.earn.clone(),
                chaos_factor: data.chaos_factor.clone(),
                patron: data.patron.clone(),
            });
        }
        let ops = data.patron.stats.iter();
        let named = ops.flat_map(|(op, stats)| stats.keys().map(move |stat| (op, stat)));
        for (op, stat) in named.filter(|(op, stat)| patron_stat(op, stat).is_none()) {
            warn!(%op, %stat, "a Patron stat trvd does not know, left out");
        }
        let offered = data.products().into_iter().chain(data.families(content));
        let offered: Vec<Product> = offered.map(|p| with_named_pieces(p, players)).collect();
        let uses = Uses::of(content, players, &offered);
        let (mut tabs, mut products) = (BTreeMap::<_, Vec<Listing>>::new(), BTreeMap::new());
        let mut deals = Vec::new();
        let offered = offered
            .into_iter()
            .filter_map(|product| uses.checked(product))
            .map(|mut product| {
                product.tradable = uses.tradable_copies(&product);
                product
            });
        for product in offered {
            if let Some(tab) = &product.tab {
                let boost = uses.boosts(&product);
                let new = data.new.contains(&product.id).then(|| NEW.to_owned());
                let new = new.map(|new| (new, product.home.clone()));
                let first = (tab.clone(), product.home.clone());
                let listings = std::iter::once(first).chain(product.also.iter().cloned());
                for (listed, home) in listings.chain(new) {
                    let (offer, granted) = product.objects(&home, boost)?;
                    if listed == DEALS {
                        deals.push((product.id.clone(), offer.clone(), granted.clone()));
                        continue;
                    }
                    tabs.entry(listed).or_default().push(Listing {
                        id: product.id.clone(),
                        tab: tab.clone(),
                        window: product.window,
                        offer: offer.clone(),
                        granted: granted.clone(),
                        only_collectables: only_collectables(&product),
                    });
                }
            }
            products.insert(product.id.clone(), product);
        }
        // A product cut from every book is no longer sold; an admin may still grant it.
        let still = cut(&mut tabs);
        for product in products.values_mut() {
            let tab = product.tab.as_deref();
            if !tab.is_none_or(|tab| tab == DEALS || still.contains(&product.id)) {
                product.tab = None;
            }
        }
        let deals = deals
            .into_iter()
            .map(|(id, offer, granted)| (&products[&id], offer, granted));
        let packs = products.values().filter(|p| p.pack && p.tab.is_some());
        let sales = Sales::of(&data.sales, &packs.map(|p| p.id.clone()).collect());
        let deals = DealBook::new(&data.deals, deals.collect(), sales.clone());
        for id in data.new.iter().filter(|id| !products.contains_key(*id)) {
            warn!(product = %id, "a New tab product the store does not sell, left out");
        }
        let page = format!("{}{CONVEYANCES}", classes.category());
        let conveyances = classes.products().iter().map(|class| {
            let id = format!("{}{CONVEYANCE}", class.id);
            let offer = conveyance([&id, "", ""], &page, Some(&class.id), Vec::new())?.into_val();
            let (tab, window, granted) = (page.clone(), [None; 2], None);
            Ok(Listing {
                id,
                tab,
                window,
                offer,
                granted,
                only_collectables: None,
            })
        });
        let conveyances = conveyances.collect::<Result<_, BuildError>>()?;
        tabs.insert(page, conveyances);
        let mut counts = vec![format!("{DEALS} {}", deals.len())];
        for (tab, listed) in &tabs {
            counts.push(format!("{tab} {}", listed.len()));
        }
        info!(tabs = %counts.join(", "), "the store's books beside the class page");
        let tabbed = products.values().filter(|product| product.tab.is_some());
        let windows = tabbed.flat_map(|p| p.window.into_iter().flatten());
        let mut edges: Vec<i64> = sales.edges().chain(windows).collect();
        edges.sort_unstable();
        let lists = data.lists().into_iter();
        let lists = lists.filter_map(|(id, list)| Some((id, uses.checked(list)?)));
        Ok(Self {
            classes,
            tabs,
            built: Built::default(),
            deals,
            for_trade: (products.values())
                .filter_map(|product| Some((product.id.clone(), Self::traded(product)?)))
                .collect(),
            products,
            lists: lists.collect(),
            sales,
            edges,
            earn: data.earn.clone(),
            chaos_factor: data.chaos_factor.clone(),
            patron: data.patron.clone(),
        })
    }

    /// What buying `product` for trade buys: `<id>_TRADABLE`, its tradable copies for its price,
    /// with no buy-once key (FACT: buying for trade ignores ownership, `FUN_14037d7f0`); `None`
    /// for a product not bought for trade.
    fn traded(product: &Product) -> Option<Product> {
        let copies = product.tradable.iter();
        let grants = copies.map(|(item, count)| (GRANT_ITEM, item.clone(), *count));
        (!product.tradable.is_empty()).then(|| Product {
            id: format!("{}{TRADABLE}", product.id),
            grants: grants.collect(),
            once: None,
            tradable: Vec::new(),
            ..product.clone()
        })
    }

    /// The book that answers `RequestProductList(tab)` for `player` at `now_ms`, Unix
    /// milliseconds: the class page for its category, the tab's products listed then at their
    /// prices then, an empty book for any other tab.
    #[must_use]
    pub fn book(&self, tab: &[u8], _player: AccountId, now_ms: i64) -> Vec<u8> {
        if tab == DEALS.as_bytes() {
            let view = self.deals.view(Some(&Deals::default()), now_ms);
            let answer = self.deals.answer(&view);
            return answer.map_or_else(|_| super::empty_book(tab), |(_, book)| book);
        }
        let tabs = std::str::from_utf8(tab).ok();
        let Some((name, listed)) = tabs.and_then(|tab| self.tabs.get_key_value(tab)) else {
            return self.classes.book(tab);
        };
        // The products sent: the tab's listed now. Tabs are cut to MOST_LISTED at load, so the
        // bound guards that cut.
        let sent = listed.iter().filter(|listing| open(listing.window, now_ms));
        crate::telemetry::lists::listed(ProductBook, sent.count(), Some(MOST_LISTED));
        let changes = self.changes(now_ms);
        let mut built = self.built.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, book)) = built.get(name).filter(|(at, _)| *at == changes) {
            return book.clone();
        }
        let listed = listed.iter().filter(|listing| open(listing.window, now_ms));
        let offers = listed.clone().map(|listing| {
            let (id, tab) = (&listing.id, &listing.tab);
            self.sales.priced(&listing.offer, id, tab, now_ms)
        });
        let entitlements = listed.filter_map(|listing| listing.granted.clone());
        let book = book_of(name, offers.collect(), entitlements.collect());
        let book = book.inspect_err(|error| warn!(%error, "a store book did not build"));
        let book = book.unwrap_or_else(|_| super::empty_book(tab));
        built.insert(name.clone(), (changes, book.clone()));
        book
    }

    /// How many times a sale or a listed product's window began or ended by `now_ms`, Unix
    /// milliseconds: the books change when it does.
    #[must_use]
    pub(crate) fn changes(&self, now_ms: i64) -> usize {
        self.edges.partition_point(|edge| *edge <= now_ms)
    }

    /// The price at `now`, Unix milliseconds, of the listed `product` in the currency `code`
    /// names, credits or cubits, a sale's then ([`Sales`]); `None` without one in it.
    #[must_use]
    pub(crate) fn cost(&self, product: &Product, code: &[u8], now: i64) -> Option<(Currency, u32)> {
        let (currency, amount) = product.cost(code)?;
        let tab = product.tab.as_deref().unwrap_or_default();
        let sale = self.sales.on(&product.id, tab, now);
        let price = sale.and_then(|sale| sale.lower(currency, amount));
        Some((currency, price.unwrap_or(amount)))
    }

    /// The Deals tab, each player's own ([`DealBook`]).
    #[must_use]
    pub fn deals(&self) -> &DealBook {
        &self.deals
    }

    /// The product a purchase of `id` buys, `_DEAL_CONVEYANCE` stripped: one of the book of its tab
    /// that the player is served then, or with `_TRADABLE` its purchase for trade
    /// ([`Catalog::traded`]); or why it is refused ([`PurchaseRefusal`]).
    ///
    /// # Errors
    ///
    /// The [`PurchaseRefusal`] the purchase gets.
    pub(crate) fn resolve(&self, id: &[u8], deals: &DealView) -> Result<&Product, PurchaseRefusal> {
        let id = std::str::from_utf8(id).map_err(|_| PurchaseRefusal::ProductNotFound)?;
        let id = id.strip_suffix(DEAL_CONVEYANCE).unwrap_or(id);
        let (id, for_trade) = match id.strip_suffix(TRADABLE) {
            Some(id) => (id, true),
            None => (id, false),
        };
        let served = |product: &&Product| match product.tab.as_deref() {
            Some(DEALS) => self.deals.lists(deals, &product.id),
            tab => tab.is_some() && open(product.window, deals.now),
        };
        let product = self.product(id).filter(served);
        let product = product.ok_or(PurchaseRefusal::ProductNotFound)?;
        if for_trade {
            let traded = self.for_trade.get(&product.id);
            return traded.ok_or(PurchaseRefusal::ProductNotPurchasable);
        }
        Ok(product)
    }

    /// The product `id`, of a tab or of none, that passed the load check: what an admin may grant.
    #[must_use]
    pub(crate) fn product(&self, id: &str) -> Option<&Product> {
        self.products.get(id)
    }

    /// Each costume the products give, as trvd's players own it, with the styles they list with
    /// it: what owning the costume owns (`crate::world::host`'s costume pieces). A product's
    /// styles go with its one costume; a pack's each with those of its costumes it is named after
    /// ([`super::Costumes::pieces_by_name`]: all 42 styles of data/store.yaml's packs, 103-475),
    /// else with none.
    #[must_use]
    pub(crate) fn costume_pieces(
        &self,
        players: &PlayerBuilder,
    ) -> BTreeMap<String, BTreeSet<String>> {
        use libretrv_content::tables::collection_type::{EQUIPMENT_APPEARANCE, SKIN};
        let (costumes, looks) = (players.costumes(), players.looks());
        let mut pieces: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for product in self.products.values() {
            let given = product.grants.iter();
            let given =
                given.filter_map(|(kind, target, _)| granted_collectable(players, *kind, target));
            let (mut skins, mut styles) = (Vec::new(), Vec::new());
            for (kind, key) in given {
                match kind {
                    SKIN => skins.push(key),
                    EQUIPMENT_APPEARANCE => styles.push(key),
                    _ => {}
                }
            }
            if let [skin] = skins[..] {
                let held = pieces.entry(skin.to_owned()).or_default();
                held.extend(styles.into_iter().map(str::to_owned));
                continue;
            }
            for skin in skins {
                let named = costumes.pieces_by_name(looks, skin);
                let held = styles.iter().filter(|style| named.contains(style));
                let held = held.map(|style| (*style).to_owned());
                pieces.entry(skin.to_owned()).or_default().extend(held);
            }
        }
        pieces.retain(|_, styles| !styles.is_empty());
        pieces
    }

    /// The named list `id` that passed the load check, a product of no tab: what an admin's grant
    /// of its entitlement gives.
    #[must_use]
    pub(crate) fn list(&self, id: &str) -> Option<&Product> {
        self.lists.get(id)
    }

    /// What an item gives of the product `id`: a class page's product,
    /// `_CONVEYANCE` stripped, granting its class, or a product of the data, of the page `page`
    /// alone for a coin's pick; `None` for any other.
    #[must_use]
    pub(crate) fn unlock(&self, id: &str, page: Option<&str>) -> Option<Product> {
        let bare = id.strip_suffix(CONVEYANCE).unwrap_or(id);
        let category = self.classes.category();
        let classes = self.classes.products();
        let class = classes.iter().find(|class| class.id == bare);
        let product = class.map(|class| Product {
            id: id.to_owned(),
            keys: [class.name_key.clone(), class.description_key.clone()],
            tab: Some(category.to_owned()),
            home: category.to_owned(),
            grants: vec![(GRANT_PLAYER_CLASS, class.enum_name.to_owned(), 1)],
            image: class.image.clone(),
            ..Product::default()
        });
        let sold = || [id, bare].into_iter().find_map(|id| self.product(id));
        let product = product.or_else(|| sold().cloned())?;
        page.is_none_or(|page| product.tab.as_deref() == Some(page))
            .then_some(product)
    }

    /// The product `id` the unlocker of `category` gives ([`Catalog::unlock`]) as
    /// `OnProductLoaded` shows it; `None` for one it does not give.
    #[must_use]
    pub(crate) fn loaded(&self, category: &str, id: &str) -> Option<Vec<u8>> {
        let product = self.unlock(id, None)?;
        let hidden = product.hidden(category);
        hidden
            .inspect_err(|error| warn!(%error, "an unlocker's product did not build"))
            .ok()
    }

    /// What the claims `keys` of `claims` give: one product of no tab, named by the claims that
    /// give something ([`Catalog::unlock`]).
    #[must_use]
    pub(crate) fn claimed(&self, claims: &Claims, keys: &[String], claiming: Claiming) -> Product {
        let (mut named, mut grants, mut collectables) = (Vec::new(), Vec::new(), Vec::new());
        let (mut credits, mut cubits, mut days) = (0_u32, 0_u32, 0_u32);
        for (key, claim) in keys.iter().filter_map(|key| Some((key, claims.get(key)?))) {
            let conveyed = claim.products.iter().filter_map(|id| self.unlock(id, None));
            let conveyed: Vec<Product> = conveyed.collect();
            let stacks = claim.items.iter().filter(|_| claiming == Claiming::Items);
            let (recipes, given): (Vec<_>, Vec<_>) =
                (claim.collectables.iter()).partition(|c| c.kind == CLAIMED_RECIPE);
            let given: Vec<(i64, String)> = given.iter().map(|c| (c.kind, c.key.clone())).collect();
            if claim.points == 0
                && conveyed.is_empty()
                && stacks.clone().next().is_none()
                && given.is_empty()
                && recipes.is_empty()
            {
                continue;
            }
            named.push(key.as_str());
            collectables.extend(given);
            for recipe in recipes {
                let granted = |(kind, target, _): &(i64, String, u32)| {
                    *kind == GRANT_RECIPE && target.eq_ignore_ascii_case(&recipe.key)
                };
                if !grants.iter().any(granted) {
                    grants.push((GRANT_RECIPE, recipe.key.clone(), 1));
                }
            }
            cubits = cubits.saturating_add(claim.points);
            grants.extend(stacks.map(|(item, count)| (GRANT_ITEM, item.clone(), *count)));
            for product in conveyed {
                grants.extend(product.grants);
                credits = credits.saturating_add(product.gives_credits);
                days = days.saturating_add(product.patron_days);
            }
        }
        Product {
            id: named.join(","),
            grants,
            collectables,
            gives_credits: credits,
            gives_cubits: cubits,
            patron_days: days,
            ..Product::default()
        }
    }

    /// What a mastery reward's id follows in its claim's key; `None` when the data names none.
    #[must_use]
    pub(crate) fn mastery_prefix(&self) -> Option<&str> {
        let prefix = &self.earn.mastery;
        (!prefix.is_empty()).then_some(prefix.as_str())
    }

    /// What a Geode mastery reward's id follows in its claim's key; `None` when the data names
    /// none.
    #[must_use]
    pub(crate) fn geode_mastery_prefix(&self) -> Option<&str> {
        let prefix = &self.earn.geode;
        (!prefix.is_empty()).then_some(prefix.as_str())
    }

    /// The account's entitlement that Patron days lengthen and the level it shows while it lasts;
    /// `None` when the data names none.
    #[must_use]
    pub(crate) fn patron(&self) -> Option<(&str, i64)> {
        let PatronRow { entitlement, .. } = &self.patron;
        (!entitlement.is_empty()).then_some((entitlement.as_str(), self.patron.level))
    }

    /// The Chaos Factor every account has before its Chaos Coins and a Patron's add.
    #[must_use]
    pub(crate) fn chaos_factor_base(&self) -> i64 {
        self.chaos_factor.base
    }

    /// The item each daily Chaos Chest also gives and the chance of it in 100; `None` for none.
    #[must_use]
    pub(crate) fn chaos_pouch(&self) -> Option<(&str, u32)> {
        let pouch = self.chaos_factor.pouch.as_ref();
        pouch.map(|pouch| (pouch.item.as_str(), pouch.chance))
    }

    /// What the account's Patron adds to the Chaos Factor and how many times it gives each of its
    /// rewards, at least once.
    #[must_use]
    pub(crate) fn patron_chaos_factor(&self) -> (i64, u32) {
        let row = self.patron.chaos_factor;
        (row.add, row.times.max(1))
    }

    /// What the account's Patron gives its stats while it lasts: a modifier
    /// per stat the data's row adds or multiplies, labelled with its entitlement.
    #[must_use]
    pub(crate) fn patron_stats(&self) -> Vec<Modifier> {
        let PatronRow { entitlement, .. } = &self.patron;
        let ops = self.patron.stats.iter();
        let ops = ops.flat_map(|(op, stats)| stats.iter().map(move |stat| (op, stat)));
        ops.filter_map(|(op, (stat, amount))| {
            let (stat, op) = patron_stat(op, stat)?;
            Some(Modifier {
                stat,
                op,
                amount: *amount,
                label: entitlement.clone(),
                flags: Modifier::DEFAULT_FLAGS,
                depth_factor: 0.0,
                depth_mode: 0,
                added: 0.0,
            })
        })
        .collect()
    }

    /// The file stem of the class product `product` grants ([`ClassPage::class_of`]).
    #[must_use]
    pub fn class_of(&self, product: &[u8]) -> Option<&str> {
        self.classes.class_of(product)
    }

    /// What a purchase of the class product `id` buys: the product an item gives of it
    /// ([`Catalog::unlock`]) at the class page's prices ([`ClassPage::prices`]), and its class's
    /// file stem; `None` for any other product.
    #[must_use]
    pub(crate) fn class_sale(&self, id: &[u8]) -> Option<(Product, &str)> {
        let stem = self.classes.class_of(id)?;
        let mut product = self.unlock(std::str::from_utf8(id).ok()?, None)?;
        product.prices = self.classes.prices();
        Some((product, stem))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use libretrv_codec::typed::Message as _;
    use libretrv_content::binfab::{self, Object, Value};

    use super::*;
    use crate::world::classes::CLASS_NUMBERS;
    use crate::world::content::{BaseStats, CLASS_PAGE, PlayerProfile};
    use crate::world::net_event::{self, Param};
    use crate::world::shop;

    /// The content and players of the install `TRV_INSTALL` names (a 103-457 one), its class
    /// page and the catalogue of data/store.yaml on them, if it is set and there.
    fn install_catalog() -> Option<(Arc<WorldContent>, PlayerBuilder, ClassPage, Catalog)> {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            eprintln!("TRV_INSTALL is not set: skipped");
            return None;
        };
        let root = std::path::PathBuf::from(root);
        if !root.join("manifest.txt").is_file() {
            eprintln!("no TRV install at {}: skipped", root.display());
            return None;
        }
        let content = crate::world::tables::from_install(&root).expect("the content loads");
        let install = libretrv_content::Install::open(&root).expect("the install opens");
        let stats = BaseStats::of(libretrv_world::data::Data::builtin());
        let players = PlayerBuilder::load(&install, stats).expect("the players load");
        let players = players.with_world(&content);
        let data = StoreData::builtin();
        let classes = ClassPage::build(CLASS_NUMBERS, CLASS_PAGE, data.class_page()).unwrap();
        let catalog = Catalog::load(classes.clone(), data, &content, &players).unwrap();
        Some((content, players, classes, catalog))
    }

    /// The book `catalog` answers `RequestProductList(tab)` with, through the store's events.
    fn book_of_tab(catalog: &Catalog, tab: &str) -> Vec<u8> {
        let list = Param::text(tab.as_bytes().to_vec());
        let list = shop::request(shop::REQUEST_PRODUCT_LIST, &[list]).unwrap();
        let answer = shop::answer(&list, catalog, 77, AccountId(1), 0);
        let event =
            libretrv_codec::generated::exe_103_457::WorldNetEvent::from_raw(&answer[0]).unwrap();
        assert_eq!(event.event_name, shop::HANDLE_PRODUCT_BOOK_RESPONSE);
        let params = net_event::parse_params(&event.params.bytes).unwrap();
        let [Param::Text(book)] = params.as_slice() else {
            panic!("{params:?}");
        };
        book.expose().to_vec()
    }

    /// The objects of `list`, an object's f0 to it.
    fn by_id<'a>(list: &'a [Value<'a>]) -> BTreeMap<&'a str, &'a Object<'a>> {
        let objects = list.iter().filter_map(Value::as_object);
        objects
            .map(|object| (object.str(0).unwrap(), object))
            .collect()
    }

    /// The objects of `object`'s field `field`.
    fn objects<'a>(object: &'a Object<'a>, field: u64) -> impl Iterator<Item = &'a Object<'a>> {
        let list = object.items(field).into_iter().flatten();
        list.filter_map(Value::as_object)
    }

    /// The integer of `object`'s field `field`.
    fn int(object: &Object<'_>, field: u64) -> i64 {
        object.get(field).and_then(Value::as_zigzag).unwrap()
    }

    /// A pack sold on a tab of products carries the pack's kind, so that the store window draws it
    /// on a pack's tile, as its art is (FACT, `FUN_1403818c0`); another product on that tab is
    /// drawn on a product's tile.
    #[test]
    fn a_pack_on_a_tab_of_products_is_drawn_on_a_packs_tile() {
        let product = |pack| Product {
            id: "ZQ_PACK".to_owned(),
            keys: ["$zq_name".to_owned(), "$zq_description".to_owned()],
            tab: Some("MORE".to_owned()),
            home: "MORE".to_owned(),
            grants: vec![(GRANT_ITEM, "item/zq".to_owned(), 5)],
            prices: [Some(750), None],
            image: "ui/store/zq_pack.dds".to_owned(),
            pack,
            ..Product::default()
        };
        for pack in [true, false] {
            let (listed, granted) = product(pack).objects("MORE", false).unwrap();
            let book = book_of("MORE", vec![listed], granted.into_iter().collect()).unwrap();
            let doc = binfab::parse_sections(&book);
            let listed = doc.root().unwrap().items(1).unwrap()[0]
                .as_object()
                .unwrap();
            let (home, kind) = (listed.str(20).unwrap(), listed.str(26).unwrap_or_default());
            assert_eq!(super::super::store::drawn_as_pack("MORE", home, kind), pack);
        }
    }

    /// Every product the install's tabs list has art of the size of the tile the store window
    /// draws it on: 262 by 469 pixels on a pack's, 189 by 164 to 167 on a product's (FACT, the
    /// tiles' rule `FUN_1403818c0` and the install's images).
    #[test]
    fn every_listed_product_s_art_fits_the_tile_it_is_drawn_on() {
        let Some((.., catalog)) = install_catalog() else {
            return;
        };
        let root = std::path::PathBuf::from(std::env::var_os("TRV_INSTALL").unwrap());
        let install = libretrv_content::Install::open(&root).unwrap();
        // A DDS's height and width follow its magic and its header's size and flags; a PNG's width
        // and height are its IHDR's.
        let size = |path: &str| {
            let bytes = install.read(path).ok()?;
            let word = |at: usize, big: bool| {
                let b: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
                Some(if big {
                    u32::from_be_bytes(b)
                } else {
                    u32::from_le_bytes(b)
                })
            };
            match bytes.get(..4)? {
                b"DDS " => Some([word(16, false)?, word(12, false)?]),
                [0x89, b'P', b'N', b'G'] => Some([word(16, true)?, word(20, true)?]),
                _ => None,
            }
        };
        let tabs = [
            "DAILY_DEALS",
            "MORE",
            "GEMS",
            "CRYSTAL",
            "DRAGONS",
            "STYLE",
            "PATRONPASS",
        ];
        let mut misfits = Vec::new();
        for tab in tabs {
            let book = book_of_tab(&catalog, tab);
            let doc = binfab::parse_sections(&book);
            for listed in objects(doc.root().unwrap(), 1) {
                let Some(image) = listed.items(3).and_then(|images| images.first()) else {
                    continue;
                };
                let image = image.as_str().unwrap();
                let (home, kind) = (listed.str(20).unwrap(), listed.str(26).unwrap_or_default());
                let pack = super::super::store::drawn_as_pack(tab, home, kind);
                let fits = match size(image) {
                    Some([262, 469]) => pack,
                    Some([189, 164..=167]) => !pack,
                    _ => false,
                };
                if !fits {
                    let id = listed.str(0).unwrap().to_owned();
                    misfits.push((tab, id, image.to_owned(), size(image), pack));
                }
            }
        }
        assert!(misfits.is_empty(), "{misfits:#?}");
    }

    /// The install's Dragons tab sells the three Dragon Coin Boosts, which have a use, and its More
    /// tab every flask the official store sold (4 vials, 15 emblems) and the other progression
    /// purchases of the wiki's Store page: the load check drops none of them.
    #[test]
    fn the_install_s_books_sell_the_dragon_coin_boosts_and_the_progression_purchases() {
        let Some((.., catalog)) = install_catalog() else {
            return;
        };
        let boosts =
            [50, 100, 250].map(|coins| format!("ITEM_CONSUMABLE_DRAGONCOIN_DOUBLE_{coins}"));
        let rows = &StoreData::builtin().products;
        let flasks = rows.iter().filter_map(|row| row.id.clone());
        let flasks: Vec<String> = flasks.filter(|id| id.starts_with("FLASK_")).collect();
        assert_eq!(flasks.len(), 19);
        let more = [
            "ITEM_CRAFTING_EYE",
            "ITEM_CRAFTING_TENTACLE",
            "ITEM_CRAFTING_PEARL",
            "ITEM_CRAFTING_PEARL_10",
            "ITEM_KEY_GEARCRAFTING",
            "ITEM_INVENTORY_EXPANSION",
            "ITEM_INVENTORY_EXPANSION_10",
        ];
        let more = more.map(str::to_owned);
        for id in boosts.iter().chain(&flasks).chain(&more) {
            assert!(catalog.product(id).is_some(), "{id}");
        }
    }

    /// The install's Gems tab sells the gem booster box as the official store does.
    #[test]
    fn the_gems_book_sells_the_gem_booster_box_as_officially() {
        let Some((_, _, classes, catalog)) = install_catalog() else {
            return;
        };

        let book = book_of_tab(&catalog, "GEMS");
        let doc = binfab::parse_sections(&book);
        let root = doc.root().unwrap();
        assert_eq!(root.str(0), Some("GEMS"));
        let products = by_id(root.items(1).unwrap());
        let entitlements = by_id(root.items(2).unwrap());
        let boxes = |count| (5, "item/lootbox/gems/booster", count);
        let gem_key = (5, "item/crafting/goldenkey_gem_notrade", 1.0);
        for (id, prices, grants) in [
            (
                "ITEM_LOOTBOX_GEMS_BOOSTER_1",
                vec![(CREDITS, 50), (CUBITS, 500)],
                vec![boxes(1.0)],
            ),
            (
                "ITEM_LOOTBOX_GEMS_BOOSTER_11",
                vec![(CREDITS, 500)],
                vec![boxes(11.0)],
            ),
            (
                "ITEM_LOOTBOX_GEMS_BOOSTER_33",
                vec![(CREDITS, 1500)],
                vec![boxes(33.0), gem_key],
            ),
        ] {
            let product = products[id];
            assert_eq!(product.str(20), Some("GEMS"));
            assert_eq!(product.items(8).unwrap(), [Value::Bytes(id.as_bytes())]);
            let priced = objects(product, 9).map(|price| (price.str(0).unwrap(), int(price, 1)));
            assert_eq!(priced.collect::<Vec<_>>(), prices, "{id}");
            let entitlement = entitlements[id];
            assert_eq!(int(entitlement, 1), 1, "consumable");
            let granted = objects(entitlement, 2).map(|grant| {
                let count = grant.get(2).and_then(Value::as_f32).unwrap();
                (int(grant, 0), grant.str(1).unwrap(), count)
            });
            assert_eq!(granted.collect::<Vec<_>>(), grants, "{id}");
        }
        assert_eq!(
            book_of_tab(&catalog, CLASS_PAGE),
            classes.book(CLASS_PAGE.as_bytes())
        );
    }

    /// The Style, New, Deals and Patron tabs list the collectables a new player lacks and the
    /// frameworks.
    #[test]
    fn the_style_book_lists_what_players_own_and_the_frameworks_they_lack() {
        let Some((content, players, _, catalog)) = install_catalog() else {
            return;
        };
        let book = book_of_tab(&catalog, "STYLE");
        let doc = binfab::parse_sections(&book);
        let products = doc.root().unwrap().items(1).unwrap();
        let body = players.collections_body(&PlayerProfile::new("zq", 0, [0.0; 3]));
        let body = body.unwrap();
        let body = binfab::parse_sections(&body);
        let owned = |field| {
            let kind = body.sections.iter().find_map(|s| s.get(field))?;
            let keys = kind.as_object()?.items(0)?.iter().filter_map(Value::as_str);
            Some(keys.collect::<BTreeSet<_>>())
        };
        // 0x1BC's field of each grant type's collection kind: the kind below 6, one more from 6
        // on (FACT, the two enums and FUN_14064ee90).
        let field = |kind: i64| u64::try_from(kind + i64::from(kind >= 6)).unwrap();
        let fields = COLLECTABLES
            .iter()
            .map(|(_, grant, kind)| (*grant, field(*kind)));
        let fields: BTreeMap<i64, u64> = fields.collect();
        let (mut by_type, mut lacking) = (BTreeMap::new(), BTreeSet::new());
        let mut collectables = 0;
        for product in products.iter().filter_map(Value::as_object) {
            for grant in objects(product, 11) {
                let (kind, target) = (int(grant, 0), grant.str(1).unwrap());
                *by_type.entry(kind).or_insert(0) += 1;
                let Some(field) = fields.get(&kind) else {
                    continue;
                };
                if owned(*field).is_some_and(|keys| keys.contains(target)) {
                    continue;
                }
                let price = objects(product, 9).next().unwrap();
                assert_eq!(price.str(0), Some(CREDITS));
                assert!(int(price, 1) > 0, "{target}");
                if kind == 1 {
                    lacking.insert(target);
                } else {
                    collectables += 1;
                }
            }
        }
        // A new player owns none of the collectables sold: they are earned.
        assert!(collectables > 0);
        let frameworks = content.recipes.group("Store Frameworks");
        let pictured = &StoreData::builtin().collectables.pictures;
        let pictured = |id: &str| pictured.keys().any(|key| key.eq_ignore_ascii_case(id));
        let locked = frameworks.filter(|recipe| recipe.needs_unlock && pictured(&recipe.id));
        let locked: BTreeSet<&str> = locked.map(|recipe| recipe.id.as_str()).collect();
        assert!(!locked.is_empty());
        assert_eq!(lacking, locked);
        let sold = |kind: &i64| *kind == GRANT_ITEM || fields.contains_key(kind);
        assert!(by_type.keys().all(sold), "{by_type:?}");
        // The client draws a tab's tiles in one frame: the official server's longest book at
        // most, and what is cut is not sold; each tile shows its own picture, no other's.
        assert!(products.len() <= MOST_LISTED, "{}", products.len());
        let pictures = products.iter().filter_map(Value::as_object);
        let mut pictures = pictures.filter_map(|product| product.items(3)?.first()?.as_str());
        let mut seen = BTreeSet::new();
        assert!(pictures.all(|picture| seen.insert(picture)), "{seen:?}");
        let new = book_of_tab(&catalog, NEW);
        let new = binfab::parse_sections(&new);
        let new = by_id(new.root().unwrap().items(1).unwrap());
        let style = by_id(products);
        let sold = catalog.products.values();
        let mut sold = sold.filter(|product| product.tab.as_deref() == Some("STYLE"));
        assert!(sold.all(|p| style.contains_key(p.id.as_str()) || new.contains_key(p.id.as_str())));
        let pack = new["CORNERSTONE_JUKEBOX_PACK_INGAME"];
        assert_eq!(pack.str(20), Some("MORE"));
        let unlocks = book_of_tab(&catalog, "UNLOCKS");
        let unlocks = binfab::parse_sections(&unlocks);
        let expansion = by_id(unlocks.root().unwrap().items(1).unwrap())["INVENTORY_EXPANSION"];
        let grant = objects(expansion, 11).next().unwrap();
        assert_eq!((int(grant, 0), grant.str(1)), (22, Some("")));
        let deals = book_of_tab(&catalog, "DAILY_DEALS");
        let deals = binfab::parse_sections(&deals);
        let deals = by_id(deals.root().unwrap().items(1).unwrap());
        let (mut unsold, mut hidden) = (Vec::new(), 0);
        for row in &StoreData::builtin().products {
            let id = row.id.as_deref().unwrap_or_default();
            let sold = catalog.product(id).is_some();
            match (row.tab.as_deref(), row.deal) {
                (Some(DEALS), None | Some(Group::Once | Group::Recurring)) => {
                    assert!(deals.contains_key(id), "{id}");
                }
                (Some(DEALS), Some(_)) if !sold => unsold.push(id),
                (None, _) => hidden += usize::from(sold),
                _ => {}
            }
        }
        // The 461-475 real-money packs, the Jump Starter Pack, the welcome-back Patron pass and
        // the five currency expanders among them, all sold.
        assert_eq!(hidden, 41);
        // Every deal is sold, the Geodian deal's Silver Egg and the Boosted deal's Prestige Boxes
        // too, though trvd runs no use of them yet.
        assert!(unsold.is_empty(), "{unsold:?}");
        let patron = book_of_tab(&catalog, "PATRONPASS");
        let patron = binfab::parse_sections(&patron);
        let passes = by_id(patron.root().unwrap().items(1).unwrap());
        let month = int(passes["TROVE_PATRON_30_V2"], 23);
        assert_eq!((passes.len(), month), (5, 1));
        let pouch = content.items.get("item/consumable/credits250_noauction");
        let pouch = pouch.and_then(|item| item.store_item.clone());
        let Some(StoreItem::Unlocker { category, product }) = pouch else {
            panic!("{pouch:?}");
        };
        assert!(catalog.loaded(&category, &product).is_some());
    }

    /// A tab longer than the client draws keeps [`MOST_LISTED`] products: first what else it
    /// sells, then the collectable products last, a turn of each grant type at a time.
    #[test]
    fn a_long_tab_keeps_what_can_be_bought_then_a_turn_of_each_owned_kind() {
        let listing = |id: String, owned| Listing {
            id,
            tab: "STYLE".to_owned(),
            window: [None; 2],
            offer: Val::Int(0),
            granted: None,
            only_collectables: owned,
        };
        let mounts = (0..200).map(|n| listing(format!("MOUNT_{n}"), Some(3)));
        let wings = (0..2).map(|n| listing(format!("WINGS_{n}"), Some(12)));
        let listed = mounts
            .chain(wings)
            .chain([listing("FRAMEWORK".to_owned(), None)]);
        let mut tabs = BTreeMap::from([("STYLE".to_owned(), listed.collect())]);
        let still = cut(&mut tabs);
        let ids: Vec<&str> = tabs["STYLE"].iter().map(|l| l.id.as_str()).collect();
        assert_eq!(ids.len(), MOST_LISTED);
        assert_eq!(
            ids[..5],
            ["FRAMEWORK", "MOUNT_0", "WINGS_0", "MOUNT_1", "WINGS_1"]
        );
        assert!(still.contains("MOUNT_153") && !still.contains("MOUNT_154"));
    }
}
