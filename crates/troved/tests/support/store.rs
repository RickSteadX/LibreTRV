//! Synthetic store and class-switch files: a product-book file (`troveps-product-books/1`) and a
//! class-template file (`troveps-class-templates/1`) in the formats `trovecap product-books` and
//! `trovecap class-templates` write, with made-up products, currencies and ability paths; and
//! readers for what troved answers. Nothing here comes from a capture.

use std::path::{Path, PathBuf};

use trove_client::choices::{NetEvent, NetParam};
use trove_codec::{Message as _, RawMessage};
use trove_content::binfab::{self, DeltaPointer, Element, Field, Object, Value};
use trove_content::varint;
use troved::world::net_event::Param;

use super::base64;
use super::profile::write_lines;

/// The class page's category.
pub const CLASS_PAGE: &str = "PLAYERCLASS";
/// A made-up currency code, a marker the logs must not hold.
pub const CURRENCY: &str = "ZQCURMARK";
/// Made-up class products: icemage (6), knight (0) and the template's starter, gunslinger (1).
pub const ICEMAGE_PRODUCT: &str = "PLAYERCLASS_ZQICEMARK";
pub const KNIGHT_PRODUCT: &str = "PLAYERCLASS_ZQKNIGHTMARK";
pub const STARTER_PRODUCT: &str = "PLAYERCLASS_ZQGUNMARK";
/// A product that is no class.
pub const BUNDLE_PRODUCT: &str = "ZQ_BUNDLEMARK";
/// The ability path prefix of the synthetic class templates (a marker as well).
pub const ABILITY_MARK: &str = "abilities/zqabilitymark/";
/// The ability ids of the synthetic templates.
pub const TEMPLATE_ABILITY_IDS: [i64; 2] = [6_600_001, 6_600_002];
/// The captured own id of the synthetic class templates.
pub const TEMPLATE_OWN: u64 = 0x0007_0809_0a0b;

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

/// The class page: icemage at 1800 and Active, knight without a price and VisibleOnly, the
/// starter at 900, and a bundle at 3000.
pub fn class_book() -> Vec<u8> {
    binfab::encode_sections(&[Object {
        fields: vec![
            field(0, Value::Bytes(CLASS_PAGE.as_bytes())),
            field(
                1,
                objects(vec![
                    product(ICEMAGE_PRODUCT, vec![price(1800)], 0),
                    product(KNIGHT_PRODUCT, Vec::new(), 4),
                    product(STARTER_PRODUCT, vec![price(900)], 0),
                    product(BUNDLE_PRODUCT, vec![price(3000)], 0),
                ]),
            ),
            field(
                2,
                objects(vec![
                    tag(ICEMAGE_PRODUCT, "icemage"),
                    tag(KNIGHT_PRODUCT, "knight"),
                    tag(STARTER_PRODUCT, "gunslinger"),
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
            r#"{"type":"meta","format":"troveps-product-books/1","per_account":[],"counts":{}}"#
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

/// A prefab pointer as updates write it: `00`, the path, the id, then one byte.
fn prefab(path: &[u8], id: i64) -> Vec<u8> {
    let mut out = vec![0x00];
    varint::write_uleb(path.len() as u64, &mut out);
    out.extend_from_slice(path);
    varint::write_uleb(varint::zigzag(id), &mut out);
    out.push(0x00);
    out
}

/// The bar delta of `class`: slots 0 and 2 set to two abilities under [`ABILITY_MARK`], slot 4
/// emptied, and the captured own id as eight bytes in field 2.
pub fn class_bar(class: i64) -> Vec<u8> {
    let mut out = vec![0xbe, 0x01];
    varint::write_uleb((60 << 7) | 0x2e, &mut out);
    for (index, id) in [(0u8, TEMPLATE_ABILITY_IDS[0]), (2, TEMPLATE_ABILITY_IDS[1])] {
        out.push((index << 4) | 4);
        out.push(0x5e);
        let path = format!("{ABILITY_MARK}class{class}_{index}");
        let payload = prefab(path.as_bytes(), id);
        varint::write_uleb(payload.len() as u64, &mut out);
        out.extend(payload);
        out.extend([0x10, 0x02, 0x1e]);
    }
    out.extend([0x44, 0x5e, 0x01, 0x00, 0x10, 0x00, 0x1e, 0x08]);
    out.push(0x26);
    out.extend(TEMPLATE_OWN.to_le_bytes());
    out.push(0x1e);
    out
}

/// Writes a class-template file holding the bars of `classes` into `dir`.
pub fn write_class_templates(dir: &Path, classes: &[i64]) -> PathBuf {
    let path = dir.join("synthetic.class-templates.jsonl");
    let mut lines = vec![format!(
        r#"{{"type":"meta","format":"troveps-class-templates/1","scrubbed":true,"policy_version":1,"own_entity":{TEMPLATE_OWN},"counts":{{}}}}"#
    )];
    let mut bytes = 0;
    for (seq, class) in classes.iter().enumerate() {
        let bar = class_bar(*class);
        let own = bar
            .windows(8)
            .position(|w| w == TEMPLATE_OWN.to_le_bytes())
            .unwrap();
        bytes += bar.len();
        lines.push(format!(
            r#"{{"type":"class","seq":{seq},"class":{class},"source":"switch","components":[{{"component":404,"rule":"keep","body":"{}","own_fixed64":[{own}],"pointer_ids":[{},{}]}}],"left_out":[]}}"#,
            base64(&bar),
            TEMPLATE_ABILITY_IDS[0],
            TEMPLATE_ABILITY_IDS[1]
        ));
    }
    lines.push(format!(
        r#"{{"type":"end","classes":{},"bytes":{bytes}}}"#,
        classes.len()
    ));
    write_lines(&path, &lines);
    path
}

/// A store event as the client sends it: field 4 = 83 and text parameters.
pub fn store_event(name: &str, texts: &[&str]) -> NetEvent {
    NetEvent {
        name: name.to_owned(),
        params: texts
            .iter()
            .map(|t| NetParam::Text((*t).to_owned()))
            .collect(),
        constant: Some(83),
    }
}

/// `RequestPurchase(product, currency, -1)`.
pub fn purchase(product: &str) -> NetEvent {
    let mut event = store_event("RequestPurchase", &[product, CURRENCY]);
    event.params.push(NetParam::Int(-1));
    event
}

/// The text parameter of a store answer: the binfab object it carries.
pub fn blob_of(params: &[Param]) -> Vec<u8> {
    match params {
        [Param::Text(text)] => text.to_vec(),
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

/// The ability ids of a bar delta, in order.
pub fn bar_ids(bar: &[u8]) -> Vec<i64> {
    let walk = binfab::delta_pointers(bar).expect("the bar walks as a delta");
    walk.pointers
        .iter()
        .filter_map(
            |p| match binfab::read_delta_pointer(&bar[p.payload.clone()]) {
                DeltaPointer::Prefab { id, .. } => Some(id),
                _ => None,
            },
        )
        .collect()
}

/// The server net events among `messages`: `(name, params)`.
pub fn events_of(messages: &[RawMessage]) -> Vec<(String, Vec<Param>)> {
    messages
        .iter()
        .filter(|m| m.type_id == trove_codec::generated::p1_103_455::WorldNetEvent::TYPE_ID)
        .map(|m| {
            let (_, name, params) = super::server_event(m);
            (name, params)
        })
        .collect()
}
