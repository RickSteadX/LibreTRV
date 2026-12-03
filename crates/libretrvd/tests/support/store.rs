//! The store's events as libretrv-client sends them and readers for what trvd answers, with the
//! products of the class page trvd builds from its class table and a made-up currency.
//! Nothing here comes from a capture.

use libretrv_client::choices::{NetEvent, NetParam};
use libretrv_codec::{Message as _, RawMessage};
use libretrv_content::binfab::{self, Value};
use libretrvd::world::net_event::Param;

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
