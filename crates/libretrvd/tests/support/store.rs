//! The store's events as libretrv-client sends them and readers for what trvd answers, with the
//! products of the class page trvd builds from its class table; and a synthetic product-book
//! file (`trv-product-books/1`) in the format `trvcap product-books` writes, with made-up
//! products and currencies, which trvd still loads but no longer answers from.
//! Nothing here comes from a capture.

use std::path::{Path, PathBuf};

use libretrv_client::choices::{NetEvent, NetParam};
use libretrv_codec::{Message as _, RawMessage};
use libretrv_content::binfab::{self, Element, Field, Object, Value};
use libretrvd::world::net_event::Param;

use super::base64;
use super::entry::write_lines;

/// The class page's category.
pub const CLASS_PAGE: &str = "PLAYERCLASS";
/// A made-up currency code, which the test client names in its purchases: a marker the logs must
/// not hold.
pub const CURRENCY: &str = "ZQCURMARK";
/// Class products of the page trvd builds: the ice mage (6), the knight (0) and the gunslinger
/// (1).
pub const ICEMAGE_PRODUCT: &str = "PLAYERCLASS_ICESAGE";
pub const KNIGHT_PRODUCT: &str = "PLAYERCLASS_KNIGHT";
pub const STARTER_PRODUCT: &str = "PLAYERCLASS_GUNSLINGER";
/// A product that is no class.
pub const BUNDLE_PRODUCT: &str = "ZQ_BUNDLEMARK";

/// The synthetic book's made-up class products: icemage, knight and gunslinger.
const BOOK_ICEMAGE: &str = "PLAYERCLASS_ZQICEMARK";
const BOOK_KNIGHT: &str = "PLAYERCLASS_ZQKNIGHTMARK";
const BOOK_STARTER: &str = "PLAYERCLASS_ZQGUNMARK";

fn field(number: u64, value: Value<'_>) -> Field<'_> {
    Field { number, value }
}

fn objects(items: Vec<Value<'_>>) -> Value<'_> {
    Value::Vector {
        items,
        element: Element::Composite(2),
        header_extra: 0,
    }
}

fn price(amount: u64) -> Value<'static> {
    Value::Object(Object {
        fields: vec![
            field(0, Value::Bytes(CURRENCY.as_bytes())),
            field(1, Value::Varint(amount)),
            field(2, Value::Varint(0)),
        ],
    })
}

fn product(id: &'static str, prices: Vec<Value<'static>>, status: u64) -> Value<'static> {
    Value::Object(Object {
        fields: vec![
            field(0, Value::Bytes(id.as_bytes())),
            field(1, Value::Bytes(b"$StoreProduct_zq")),
            field(9, objects(prices)),
            field(28, Value::Varint(status)),
            field(33, Value::Bytes(CURRENCY.as_bytes())),
        ],
    })
}

fn tag(product: &'static str, stem: &'static str) -> Value<'static> {
    Value::Object(Object {
        fields: vec![
            field(0, Value::Bytes(product.as_bytes())),
            field(1, Value::Varint(0)),
            field(
                2,
                objects(vec![Value::Object(Object {
                    fields: vec![
                        field(0, Value::Varint(2)),
                        field(1, Value::Bytes(stem.as_bytes())),
                        field(2, Value::Fixed32(1.0f32.to_bits())),
                        field(3, Value::Bytes(b"")),
                    ],
                })]),
            ),
        ],
    })
}

/// The synthetic class page: icemage at 1800 and Active, knight without a price and VisibleOnly,
/// the starter at 900, and a bundle at 3000.
fn class_book() -> Vec<u8> {
    binfab::encode_sections(&[Object {
        fields: vec![
            field(0, Value::Bytes(CLASS_PAGE.as_bytes())),
            field(
                1,
                objects(vec![
                    product(BOOK_ICEMAGE, vec![price(1800)], 0),
                    product(BOOK_KNIGHT, Vec::new(), 4),
                    product(BOOK_STARTER, vec![price(900)], 0),
                    product(BUNDLE_PRODUCT, vec![price(3000)], 0),
                ]),
            ),
            field(
                2,
                objects(vec![
                    tag(BOOK_ICEMAGE, "icemage"),
                    tag(BOOK_KNIGHT, "knight"),
                    tag(BOOK_STARTER, "gunslinger"),
                ]),
            ),
        ],
    }])
}

/// The refusal form: an empty product, an empty price, two status numbers, no transaction.
pub fn refusal() -> Vec<u8> {
    binfab::encode_sections(&[Object {
        fields: vec![
            field(0, Value::Bytes(b"")),
            field(
                1,
                Value::Object(Object {
                    fields: vec![
                        field(0, Value::Bytes(b"")),
                        field(1, Value::Varint(0)),
                        field(2, Value::Varint(0)),
                    ],
                }),
            ),
            field(2, Value::Varint(4)),
            field(3, Value::Varint(6)),
            field(5, Value::Bytes(b"")),
        ],
    }])
}

/// Writes the product-book file (the class page and the refusal form) into `dir`.
pub fn write_product_books(dir: &Path) -> PathBuf {
    let book = class_book();
    let path = dir.join("synthetic.product-books.jsonl");
    write_lines(
        &path,
        &[
            r#"{"type":"meta","format":"trv-product-books/1","per_account":[],"counts":{}}"#
                .to_owned(),
            format!(
                r#"{{"type":"book","seq":0,"category":"{CLASS_PAGE}","body":"{}","products":4,"books_seen":1}}"#,
                base64(&book)
            ),
            format!(
                r#"{{"type":"purchase_refused","body":"{}"}}"#,
                base64(&refusal())
            ),
            format!(r#"{{"type":"end","books":1,"bytes":{}}}"#, book.len()),
        ],
    );
    path
}

/// A store event as the client sends it: field 4 = 83 and text parameters.
pub fn store_event(name: &str, texts: &[&str]) -> NetEvent {
    NetEvent {
        name: name.to_owned(),
        params: texts.iter().map(|t| NetParam::text(*t)).collect(),
        constant: Some(83),
    }
}

/// `RequestPurchase(product, currency, -1)` in the made-up currency, which no price is in.
pub fn purchase(product: &str) -> NetEvent {
    purchase_in(product, CURRENCY)
}

/// `RequestPurchase(product, currency, -1)`.
pub fn purchase_in(product: &str, currency: &str) -> NetEvent {
    let mut event = store_event("RequestPurchase", &[product, currency]);
    event.params.push(NetParam::Int(-1));
    event
}

/// The text parameter of a store answer: the binfab object it carries.
pub fn blob_of(params: &[Param]) -> Vec<u8> {
    match params {
        [Param::Text(text)] => text.expose().clone(),
        other => panic!("not one text parameter: {other:?}"),
    }
}

/// The products of a book: `(id, price amounts, status)`.
pub fn book_products(book: &[u8]) -> Vec<(String, Vec<u64>, Option<u64>)> {
    let doc = binfab::parse_sections(book);
    assert!(doc.is_complete(), "{doc}");
    doc.root()
        .unwrap()
        .items(1)
        .unwrap()
        .iter()
        .map(|product| {
            let first = &product.as_sections().unwrap()[0];
            (
                first.str(0).unwrap().to_owned(),
                first
                    .items(9)
                    .unwrap()
                    .iter()
                    .map(|p| p.as_object().unwrap().get(1).unwrap().as_varint().unwrap())
                    .collect(),
                first.get(28).and_then(Value::as_varint),
            )
        })
        .collect()
}

/// The server net events among `messages`: `(name, params)`.
pub fn events_of(messages: &[RawMessage]) -> Vec<(String, Vec<Param>)> {
    messages
        .iter()
        .filter(|m| m.type_id == libretrv_codec::generated::exe_103_457::WorldNetEvent::TYPE_ID)
        .map(|m| {
            let (_, name, params) = super::server_event(m);
            (name, params)
        })
        .collect()
}
