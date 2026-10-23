//! The store's product books ([`ProductBooks`]): the class page of docs/showcase.md, item 6, as
//! cut from a capture.
//!
//! Since docs/refactor.md step 4.1 the store answers from the class page troved builds
//! ([`super::ClassPage`]), and these books answer nothing: `world.product_books` is still read and
//! checked, so that a configuration naming it keeps starting, until the built page has shown
//! itself on the real client (owner check O4) and this module goes.
//!
//! The official server answers each `RequestProductList(category)` with
//! `HandleProductBookResponse(book)`, a binfab object (docs/research/showcase-store.md):
//!
//! | Field | Holds |
//! |---|---|
//! | f0 | the category (`PLAYERCLASS` for the class page) |
//! | f1 | the products: f0 the product id, f9 the prices `{f0 currency, f1 amount, f2}`, f28 the status (INFERRED `KProductStatus`: 0 Active, 1 Inactive, 2 VisibleOnly), f33 a currency code, and some forty more fields of keys, images and flags |
//! | f2 | per product of the class page: `{f0 product id, f1, f2 [{f0, f1 the class file stem, f2, f3}]}` |
//!
//! `trovecap product-books` cuts the books of a capture into a file (format
//! `troveps-product-books/1`, documented in crates/trove-tools/src/productbooks.rs);
//! [`ProductBooks::load`] reads it and renders each book once, for every player:
//!
//! - every price amount (f9[].f1) is 0;
//! - a class product (one f2 names, with a class stem) is Active (f28 0) and has a price: one with
//!   none gets a copy of the book's first price entry at 0 (INFERRED, until capture shot D13 shows
//!   the class page on 103-457).
//!
//! Owned products are not marked: S1's seven class books were the same bytes before and after the
//! class coin's grant, so nothing in a book is the player's (OBSERVED). The client learns what it
//! owns from the own entity (INFERRED, capture shot D14). An unknown category gets an empty book
//! ([`empty_book`]). The file also carries S1's refusal form of a purchase
//! ([`ProductBooks::refused`]).
//!
//! The file comes from a private capture. troved only reads it; `Debug`, the summary and every
//! error describe it by counts and line numbers, never a product, a price or a currency.

use std::collections::BTreeMap;
use std::fmt;
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use trove_content::binfab::{self, Element, Field, Object, Value};

use super::captured::{decode_base64, json_problem, parse_line};
use super::store::empty_book;

/// The format name of the file's `meta` record.
pub const FORMAT: &str = "troveps-product-books/1";

/// Largest file read (the S1 class books are about 18 KiB; the largest book of S1 119 KB).
const MAX_FILE: u64 = 16 << 20;
/// Most books, and the largest one.
const MAX_BOOKS: usize = 256;
const MAX_BOOK: usize = 4 << 20;
/// Longest class stem taken from a book.
const MAX_STEM: usize = 32;

/// Book fields (module docs).
const CATEGORY: u64 = 0;
const PRODUCTS: u64 = 1;
const CLASS_TAGS: u64 = 2;
const PRODUCT_ID: u64 = 0;
const PRICES: u64 = 9;
const PRICE_AMOUNT: u64 = 1;
const STATUS: u64 = 28;
const CURRENCY: u64 = 33;

/// Why a product-book file cannot be used. Descriptions hold the path, line numbers and counts.
#[derive(Debug, thiserror::Error)]
pub enum ProductBooksError {
    /// The file cannot be read.
    #[error("{}: {source}", path.display())]
    Io {
        /// The file.
        path: PathBuf,
        /// The error.
        #[source]
        source: std::io::Error,
    },
    /// The file is not a usable `troveps-product-books/1` file.
    #[error("{}: {reason}", path.display())]
    Format {
        /// The file.
        path: PathBuf,
        /// What is wrong (fixed text and numbers).
        reason: String,
    },
}

/// What the loaded books hold, by counts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ProductBooksSummary {
    /// Books (one per category).
    pub books: usize,
    /// Products in them.
    pub products: usize,
    /// Class products (bought, they grant a class).
    pub class_products: usize,
    /// Whether the file carries the refusal form of a purchase.
    pub refusal_form: bool,
}

impl fmt::Display for ProductBooksSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} books, {} products, {} of them classes, {}",
            self.books,
            self.products,
            self.class_products,
            if self.refusal_form {
                "with the refusal form"
            } else {
                "without a refusal form"
            }
        )
    }
}

/// One category's book as troved sends it.
struct Book {
    /// The rendered book (module docs).
    rendered: Vec<u8>,
    /// Class products: product id to class file stem.
    classes: BTreeMap<Vec<u8>, String>,
}

/// The store's books (module docs), read once by [`ProductBooks::load`].
pub struct ProductBooks {
    books: BTreeMap<Vec<u8>, Book>,
    refused: Option<Vec<u8>>,
    summary: ProductBooksSummary,
}

impl fmt::Debug for ProductBooks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProductBooks")
            .field("summary", &self.summary)
            .finish_non_exhaustive()
    }
}

#[derive(Deserialize)]
struct TypeOnly {
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
struct MetaLine {
    format: String,
}

#[derive(Deserialize)]
struct BookLine {
    category: String,
    body: String,
}

#[derive(Deserialize)]
struct RefusedLine {
    body: String,
}

#[derive(Deserialize)]
struct EndLine {
    books: usize,
    bytes: u64,
}

impl ProductBooks {
    /// Reads a file written by `trovecap product-books`.
    ///
    /// # Errors
    ///
    /// [`ProductBooksError::Io`] when the file cannot be read; [`ProductBooksError::Format`] when
    /// it is not a complete `troveps-product-books/1` file (no end record, counts that disagree
    /// with it), is larger than 16 MiB, holds more than 256 books, a book that does not parse
    /// completely, whose category is not the one its line names, or that appears twice, or a
    /// refusal form that does not parse.
    pub fn load(path: &Path) -> Result<Self, ProductBooksError> {
        let io = |source| ProductBooksError::Io {
            path: path.to_path_buf(),
            source,
        };
        let bad = |reason: String| ProductBooksError::Format {
            path: path.to_path_buf(),
            reason,
        };
        let file = File::open(path).map_err(io)?;
        if file.metadata().map_err(io)?.len() > MAX_FILE {
            return Err(bad(format!("larger than {} MiB", MAX_FILE >> 20)));
        }
        let mut lines = BufReader::new(file.take(MAX_FILE)).lines().enumerate();
        let (_, first) = lines.next().ok_or_else(|| bad("empty file".to_owned()))?;
        let first = first.map_err(io)?;
        let kind: TypeOnly = serde_json::from_str(&first)
            .map_err(|e| bad(format!("line 1: {}", json_problem(&e))))?;
        if kind.kind != "meta" {
            return Err(bad("line 1: not a meta record".to_owned()));
        }
        let meta: MetaLine = parse_line(&first, "meta").map_err(|e| bad(format!("line 1: {e}")))?;
        if meta.format != FORMAT {
            return Err(bad(format!("not a {FORMAT} file")));
        }
        let mut books: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
        let mut refused = None;
        let mut bytes = 0u64;
        let mut ended = false;
        for (n, line) in lines {
            let n = n + 1;
            let line = line.map_err(io)?;
            if line.trim().is_empty() {
                continue;
            }
            if ended {
                return Err(bad(format!("line {n}: a record after the end record")));
            }
            let kind: TypeOnly = serde_json::from_str(&line)
                .map_err(|e| bad(format!("line {n}: {}", json_problem(&e))))?;
            match kind.kind.as_str() {
                "book" => {
                    let record: BookLine =
                        parse_line(&line, "book").map_err(|e| bad(format!("line {n}: {e}")))?;
                    if books.len() >= MAX_BOOKS {
                        return Err(bad(format!("more than {MAX_BOOKS} books")));
                    }
                    if record.body.len() / 4 * 3 > MAX_BOOK {
                        return Err(bad(format!(
                            "line {n}: a book larger than {} MiB",
                            MAX_BOOK >> 20
                        )));
                    }
                    let body = decode_base64(&record.body)
                        .ok_or_else(|| bad(format!("line {n}: the body is not valid base64")))?;
                    bytes += body.len() as u64;
                    books.push((record.category.into_bytes(), body));
                }
                "purchase_refused" => {
                    let record: RefusedLine = parse_line(&line, "purchase_refused")
                        .map_err(|e| bad(format!("line {n}: {e}")))?;
                    let body = decode_base64(&record.body)
                        .ok_or_else(|| bad(format!("line {n}: the body is not valid base64")))?;
                    if with_product(&body, b"").is_none() {
                        return Err(bad(format!(
                            "line {n}: the refusal form does not parse completely"
                        )));
                    }
                    refused = Some(body);
                }
                "end" => {
                    let end: EndLine =
                        parse_line(&line, "end").map_err(|e| bad(format!("line {n}: {e}")))?;
                    if end.books != books.len() || end.bytes != bytes {
                        return Err(bad(format!(
                            "the end record counts {} books and {} bytes, the file holds {} and {}",
                            end.books,
                            end.bytes,
                            books.len(),
                            bytes
                        )));
                    }
                    ended = true;
                }
                _ => return Err(bad(format!("line {n}: unknown record type"))),
            }
        }
        if !ended {
            return Err(bad("no end record: the file is incomplete".to_owned()));
        }
        Self::from_books(books, refused).map_err(bad)
    }

    /// Books from `(category, body)` pairs and an optional refusal form, rendered (module docs).
    ///
    /// # Errors
    ///
    /// A description (counts and positions only) when a book does not parse completely, names
    /// another category than its pair, or a category comes twice.
    pub fn from_books(
        books: Vec<(Vec<u8>, Vec<u8>)>,
        refused: Option<Vec<u8>>,
    ) -> Result<Self, String> {
        let mut out = BTreeMap::new();
        let mut summary = ProductBooksSummary {
            refusal_form: refused.is_some(),
            ..ProductBooksSummary::default()
        };
        for (index, (category, body)) in books.into_iter().enumerate() {
            let rendered = render(&body).ok_or_else(|| {
                format!("book {index} does not parse completely as a product book")
            })?;
            if rendered.category != category {
                return Err(format!(
                    "book {index} holds another category than its record names"
                ));
            }
            if out.contains_key(&category) {
                return Err(format!("book {index}: its category comes twice"));
            }
            summary.books += 1;
            summary.products += rendered.products;
            summary.class_products += rendered.classes.len();
            out.insert(
                category,
                Book {
                    rendered: rendered.body,
                    classes: rendered.classes,
                },
            );
        }
        Ok(Self {
            books: out,
            refused,
            summary,
        })
    }

    /// What the books hold, by counts.
    #[must_use]
    pub fn summary(&self) -> &ProductBooksSummary {
        &self.summary
    }

    /// The book of `category` as every player gets it (module docs); an empty book for a
    /// category the file does not hold.
    #[must_use]
    pub fn book(&self, category: &[u8]) -> Vec<u8> {
        self.books
            .get(category)
            .map_or_else(|| empty_book(category), |book| book.rendered.clone())
    }

    /// The class file stem a class product grants (lowercase), from the tags of its book; `None`
    /// for any other product.
    #[must_use]
    pub fn class_of(&self, product: &[u8]) -> Option<&str> {
        self.books
            .values()
            .find_map(|book| book.classes.get(product))
            .map(String::as_str)
    }

    /// The refusal of a purchase of `product`, in the form the file carries; `None` without one.
    #[must_use]
    pub fn refused(&self, product: &[u8]) -> Option<Vec<u8>> {
        with_product(self.refused.as_deref()?, product)
    }
}

/// A rendered book.
struct Rendered {
    category: Vec<u8>,
    body: Vec<u8>,
    products: usize,
    classes: BTreeMap<Vec<u8>, String>,
}

/// A complete parse of `body` that writes back to the same bytes, or `None`.
fn parse_complete(body: &[u8]) -> Option<binfab::Document<'_>> {
    let doc = binfab::parse_sections(body);
    (doc.is_complete() && binfab::encode_document(&doc) == body).then_some(doc)
}

/// The sections of an object value (one, or several for a multi-section element).
fn sections_mut<'v, 'a>(value: &'v mut Value<'a>) -> Option<&'v mut [Object<'a>]> {
    match value {
        Value::Object(object) | Value::Tagged { object, .. } => Some(std::slice::from_mut(object)),
        Value::Sections(sections) => Some(sections),
        _ => None,
    }
}

/// Class products of a book: product id to class stem, from the root's tags (module docs).
fn class_tags(root: &Object<'_>) -> BTreeMap<Vec<u8>, String> {
    let mut out = BTreeMap::new();
    for entry in root.items(CLASS_TAGS).unwrap_or(&[]) {
        let Some(object) = entry.as_sections().and_then(<[Object<'_>]>::first) else {
            continue;
        };
        let Some(product) = object.get(0).and_then(Value::as_bytes) else {
            continue;
        };
        let stem = object.items(2).unwrap_or(&[]).iter().find_map(|tag| {
            let text = tag.as_sections()?.first()?.get(1)?.as_bytes()?;
            ((1..=MAX_STEM).contains(&text.len()) && text.iter().all(u8::is_ascii_alphanumeric))
                .then(|| String::from_utf8_lossy(text).to_ascii_lowercase())
        });
        if let Some(stem) = stem {
            out.insert(product.to_vec(), stem);
        }
    }
    out
}

/// The book with every price at 0 and its class products Active with a price (module docs);
/// `None` when it does not parse completely as a book.
fn render(body: &[u8]) -> Option<Rendered> {
    let mut doc = parse_complete(body)?;
    let [root] = doc.sections.as_mut_slice() else {
        return None;
    };
    let category = root.get(CATEGORY)?.as_bytes()?.to_vec();
    let classes = class_tags(root);
    // The first price entry of the book, at 0: the form a class product without a price gets.
    let template = root.items(PRODUCTS).and_then(|products| {
        products.iter().find_map(|product| {
            let first = product.as_sections()?.first()?;
            let mut price = first.items(PRICES)?.first()?.clone();
            zero_amount(&mut price);
            Some(price)
        })
    });
    let mut products = 0;
    for field in &mut root.fields {
        if field.number != PRODUCTS {
            continue;
        }
        let Value::Vector { items, .. } = &mut field.value else {
            return None;
        };
        for product in items.iter_mut() {
            products += 1;
            let Some(first) = sections_mut(product).and_then(<[Object<'_>]>::first_mut) else {
                continue;
            };
            let id = first.get(PRODUCT_ID).and_then(Value::as_bytes);
            let is_class = id.is_some_and(|id| classes.contains_key(id));
            let currency = first.get(CURRENCY).and_then(Value::as_bytes);
            for field in &mut first.fields {
                match (field.number, &mut field.value) {
                    (PRICES, Value::Vector { items, element, .. }) => {
                        for price in items.iter_mut() {
                            zero_amount(price);
                        }
                        if is_class && items.is_empty() {
                            let price = template.clone().unwrap_or_else(|| {
                                Value::Object(Object {
                                    fields: vec![
                                        Field {
                                            number: 0,
                                            value: Value::Bytes(currency.unwrap_or_default()),
                                        },
                                        Field {
                                            number: PRICE_AMOUNT,
                                            value: Value::Varint(0),
                                        },
                                        Field {
                                            number: 2,
                                            value: Value::Varint(0),
                                        },
                                    ],
                                })
                            });
                            *element = Element::Composite(2);
                            items.push(price);
                        }
                    }
                    (STATUS, Value::Varint(status)) if is_class => *status = 0,
                    (STATUS, Value::Signed(status)) if is_class => *status = 0,
                    _ => {}
                }
            }
        }
    }
    Some(Rendered {
        category,
        body: binfab::encode_document(&doc),
        products,
        classes,
    })
}

/// A price entry with its amount (f1) at 0.
fn zero_amount(price: &mut Value<'_>) {
    if let Some(first) = sections_mut(price).and_then(<[Object<'_>]>::first_mut) {
        for field in &mut first.fields {
            match (field.number, &mut field.value) {
                (PRICE_AMOUNT, Value::Varint(amount)) => *amount = 0,
                (PRICE_AMOUNT, Value::Signed(amount)) => *amount = 0,
                _ => {}
            }
        }
    }
}

/// `blob` (a `HandlePurchaseUpdate` form) with its product (f0) set to `product`; `None` when it
/// does not parse completely or has no product field.
fn with_product(blob: &[u8], product: &[u8]) -> Option<Vec<u8>> {
    let mut doc = parse_complete(blob)?;
    let field = doc
        .sections
        .first_mut()?
        .fields
        .iter_mut()
        .find(|field| field.number == 0)?;
    let Value::Bytes(slot) = &mut field.value else {
        return None;
    };
    *slot = product;
    Some(binfab::encode_document(&doc))
}

/// Synthetic books for tests: made-up products in the layout of the module docs.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    /// The made-up currency of the synthetic books.
    pub(crate) const CURRENCY_CODE: &[u8] = b"ZQC";

    fn bytes(number: u64, text: &'static [u8]) -> Field<'static> {
        Field {
            number,
            value: Value::Bytes(text),
        }
    }

    fn varint(number: u64, value: u64) -> Field<'static> {
        Field {
            number,
            value: Value::Varint(value),
        }
    }

    fn price(amount: u64) -> Value<'static> {
        Value::Object(Object {
            fields: vec![bytes(0, b"ZQP"), varint(1, amount), varint(2, 0)],
        })
    }

    /// A product: id, name key, prices, status and currency.
    fn product(id: &'static [u8], prices: Vec<Value<'static>>, status: u64) -> Value<'static> {
        Value::Object(Object {
            fields: vec![
                bytes(0, id),
                bytes(1, b"$StoreProduct_zq"),
                Field {
                    number: PRICES,
                    value: Value::Vector {
                        items: prices,
                        element: Element::Composite(2),
                        header_extra: 0,
                    },
                },
                varint(STATUS, status),
                bytes(CURRENCY, CURRENCY_CODE),
            ],
        })
    }

    fn tag(product: &'static [u8], stem: &'static [u8]) -> Value<'static> {
        Value::Object(Object {
            fields: vec![
                bytes(0, product),
                varint(1, 0),
                Field {
                    number: 2,
                    value: Value::Vector {
                        items: vec![Value::Object(Object {
                            fields: vec![
                                varint(0, 2),
                                bytes(1, stem),
                                Field {
                                    number: 2,
                                    value: Value::Fixed32(1.0f32.to_bits()),
                                },
                                bytes(3, b""),
                            ],
                        })],
                        element: Element::Composite(2),
                        header_extra: 0,
                    },
                },
            ],
        })
    }

    /// A class page: two class products (gunslinger priced at 900 and Active; icemage without a
    /// price and VisibleOnly (2, zigzag 4)) and a bundle priced at 1500.
    pub(crate) fn class_book() -> Vec<u8> {
        binfab::encode_sections(&[Object {
            fields: vec![
                bytes(0, b"PLAYERCLASS"),
                Field {
                    number: PRODUCTS,
                    value: Value::Vector {
                        items: vec![
                            product(b"PLAYERCLASS_ZQGUN", vec![price(1800)], 0),
                            product(b"PLAYERCLASS_ZQICE", Vec::new(), 4),
                            product(b"ZQ_BUNDLE", vec![price(3000), price(10)], 0),
                        ],
                        element: Element::Composite(2),
                        header_extra: 0,
                    },
                },
                Field {
                    number: CLASS_TAGS,
                    value: Value::Vector {
                        items: vec![
                            tag(b"PLAYERCLASS_ZQGUN", b"gunslinger"),
                            tag(b"PLAYERCLASS_ZQICE", b"IceMage"),
                        ],
                        element: Element::Composite(2),
                        header_extra: 0,
                    },
                },
            ],
        }])
    }

    /// A refusal form: f0 empty, an empty price, two status numbers, no transaction.
    pub(crate) fn refusal() -> Vec<u8> {
        binfab::encode_sections(&[Object {
            fields: vec![
                bytes(0, b""),
                Field {
                    number: 1,
                    value: Value::Object(Object {
                        fields: vec![bytes(0, b""), varint(1, 0), varint(2, 0)],
                    }),
                },
                varint(2, 4),
                varint(3, 6),
                bytes(5, b""),
            ],
        }])
    }

    /// The lines of a product-book file holding `books` and the refusal form.
    pub(crate) fn file_lines(books: &[(&str, Vec<u8>)], refused: bool) -> Vec<String> {
        use crate::world::content::spawns::testing::base64;
        let mut lines = vec![format!(
            r#"{{"type":"meta","format":"{FORMAT}","per_account":[],"counts":{{}}}}"#
        )];
        let mut bytes = 0;
        for (seq, (category, body)) in books.iter().enumerate() {
            bytes += body.len();
            lines.push(format!(
                r#"{{"type":"book","seq":{seq},"category":"{category}","body":"{}","products":3,"books_seen":1}}"#,
                base64(body)
            ));
        }
        if refused {
            lines.push(format!(
                r#"{{"type":"purchase_refused","body":"{}"}}"#,
                base64(&refusal())
            ));
        }
        lines.push(format!(
            r#"{{"type":"end","books":{},"bytes":{bytes}}}"#,
            books.len()
        ));
        lines
    }

    /// Writes `lines` into a new temporary directory.
    pub(crate) fn write(lines: &[String]) -> (tempfile::TempDir, PathBuf) {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("synthetic.product-books.jsonl");
        let mut file = File::create(&path).unwrap();
        for line in lines {
            writeln!(file, "{line}").unwrap();
        }
        (dir, path)
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

    fn load(lines: &[String]) -> Result<ProductBooks, ProductBooksError> {
        let (_dir, path) = write(lines);
        ProductBooks::load(&path)
    }

    fn products(book: &[u8]) -> Vec<(Vec<u8>, Vec<u64>, Option<u64>)> {
        let doc = parse_complete(book).expect("a complete book");
        doc.root()
            .unwrap()
            .items(PRODUCTS)
            .unwrap()
            .iter()
            .map(|product| {
                let first = &product.as_sections().unwrap()[0];
                let amounts = first
                    .items(PRICES)
                    .unwrap()
                    .iter()
                    .map(|p| p.as_object().unwrap().get(1).unwrap().as_varint().unwrap())
                    .collect();
                (
                    first.get(0).unwrap().as_bytes().unwrap().to_vec(),
                    amounts,
                    first.get(STATUS).and_then(Value::as_varint),
                )
            })
            .collect()
    }

    #[test]
    fn books_render_at_zero_with_every_class_for_sale() {
        let books = load(&file_lines(&[("PLAYERCLASS", class_book())], true)).unwrap();
        let summary = books.summary();
        assert_eq!(
            (summary.books, summary.products, summary.class_products),
            (1, 3, 2)
        );
        assert!(summary.refusal_form);
        let book = books.book(b"PLAYERCLASS");
        assert_eq!(
            products(&book),
            [
                (b"PLAYERCLASS_ZQGUN".to_vec(), vec![0], Some(0)),
                // Without a price before: the book's first entry, at 0; Active now.
                (b"PLAYERCLASS_ZQICE".to_vec(), vec![0], Some(0)),
                // Not a class: its prices at 0, its status as it was.
                (b"ZQ_BUNDLE".to_vec(), vec![0, 0], Some(0)),
            ]
        );
        assert_eq!(books.class_of(b"PLAYERCLASS_ZQGUN"), Some("gunslinger"));
        assert_eq!(books.class_of(b"PLAYERCLASS_ZQICE"), Some("icemage"));
        assert_eq!(books.class_of(b"ZQ_BUNDLE"), None);
        assert_eq!(books.class_of(b"ZQ_NOWHERE"), None);
        // Everything else of the book is as captured.
        let original = class_book();
        let before = parse_complete(&original).unwrap();
        let after = parse_complete(&book).unwrap();
        assert_eq!(before.root().unwrap().get(2), after.root().unwrap().get(2));
        // Debug and the summary hold counts only.
        let text = format!("{books:?} {summary}");
        assert!(!text.contains("ZQ"), "{text}");
    }

    #[test]
    fn unknown_categories_get_an_empty_book() {
        let books = load(&file_lines(&[("PLAYERCLASS", class_book())], false)).unwrap();
        let empty = books.book(b"COSTUMES");
        assert_eq!(empty, empty_book(b"COSTUMES"));
        let doc = parse_complete(&empty).unwrap();
        let root = doc.root().unwrap();
        assert_eq!(root.get(0).unwrap().as_bytes(), Some(&b"COSTUMES"[..]));
        assert!(root.items(1).unwrap().is_empty());
        assert!(root.items(2).unwrap().is_empty());
        // The empty vectors are written as HandlePaymentMethods writes its own.
        assert!(empty.windows(3).any(|w| w == [0x2e, 0x00, 0x08]));
        assert!(books.refused(b"ZQ_BUNDLE").is_none());
    }

    #[test]
    fn the_refusal_form_takes_the_product() {
        let books = load(&file_lines(&[("PLAYERCLASS", class_book())], true)).unwrap();
        let refused = books.refused(b"ZQ_BUNDLE").unwrap();
        let doc = parse_complete(&refused).unwrap();
        let root = doc.root().unwrap();
        assert_eq!(root.get(0).unwrap().as_bytes(), Some(&b"ZQ_BUNDLE"[..]));
        assert_eq!(root.get(2).unwrap().as_varint(), Some(4));
        assert_eq!(root.get(5).unwrap().as_bytes(), Some(&b""[..]));
    }

    #[test]
    fn unusable_files_are_refused_without_their_content() {
        let good = file_lines(&[("PLAYERCLASS", class_book())], true);
        let refused = |lines: Vec<String>, expected: &str| {
            let (_dir, path) = write(&lines);
            let error = ProductBooks::load(&path).unwrap_err().to_string();
            assert!(error.contains(expected), "{error}");
            // The file's path aside, whose random temporary directory may hold the marker.
            let error = error.replace(&path.display().to_string(), "<path>");
            assert!(!error.contains("ZQ"), "{error}");
        };
        let mut lines = good.clone();
        lines.pop();
        refused(lines, "no end record");
        let mut lines = good.clone();
        lines[0] = lines[0].replace(FORMAT, "troveps-product-books/9");
        refused(lines, "not a troveps-product-books/1 file");
        let mut lines = good.clone();
        let end = lines.len() - 1;
        lines[end] = lines[end].replace(r#""books":1"#, r#""books":2"#);
        refused(lines, "the end record counts 2 books");
        // A book under another category than its own.
        refused(
            file_lines(&[("COSTUMES", class_book())], false),
            "another category",
        );
        refused(
            file_lines(
                &[("PLAYERCLASS", class_book()), ("PLAYERCLASS", class_book())],
                false,
            ),
            "comes twice",
        );
        let mut broken = class_book();
        broken.truncate(broken.len() - 3);
        refused(
            file_lines(&[("PLAYERCLASS", broken)], false),
            "does not parse completely",
        );
    }
}
