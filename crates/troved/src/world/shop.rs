//! The store, as far as the class page needs it (docs/showcase.md, step P6): the client's store
//! events, read here, and the answers troved gives, in the forms S1 showed
//! (docs/research/showcase-store.md, docs/research/s7-net-events.md section 11).
//!
//! | Client event (field 4 = 83) | Answer |
//! |---|---|
//! | `RequestProductList(string category)` | `HandleProductBookResponse(book)`: the category's book of [`ProductBooks`] at 0 credits, or an empty book for a category troved has none of (and for every category without `world.product_books`) |
//! | `RequestBalanceUpdate()` | none: S1 answered none of 15 |
//! | `UpdateFeaturedProduct()` (field 4 = 109, on another entity) | none: S1 answered none |
//! | `RequestPaymentMethods()` | `HandlePaymentMethods` with S1's five bytes |
//! | `RequestPurchase(string product, string currency, int -1)` | a class product: the class is granted and made active (`crate::world::host::WorldHost::purchase_class`), then `HandlePurchaseUpdate` in S1's form of a purchase that went through, and in one frame the grant's class events, `OnGrantComplete` and the update of the buyer's own entity: a built player's rebuilt class, as after a switch, or the class marked owned with the class template's ability bar where one exists; a class already owned: `HandlePurchaseUpdate` alone; anything else: the refusal form S1 showed, when the product books carry it, else nothing |
//!
//! The purchase's forms and their order follow the class coin's grant of S1 (s1-gameplay-messages
//! section 2): no class was bought in S1, so the reply to a store purchase of a class is INFERRED
//! until capture shot D14.

use bytes::Bytes;
use trove_codec::RawMessage;

use crate::protocol;
use crate::world::content::{ProductBooks, empty_book, products};
use crate::world::net_event::Param;

/// The client asks for the products of a category (OBSERVED).
pub const REQUEST_PRODUCT_LIST: &str = "RequestProductList";
/// The server's answer, one product book (OBSERVED).
pub const HANDLE_PRODUCT_BOOK_RESPONSE: &str = "HandleProductBookResponse";
/// Sent with every product-list request or merchant interaction; S1 answered none (OBSERVED).
pub const REQUEST_BALANCE_UPDATE: &str = "RequestBalanceUpdate";
/// Sent once per login on another entity (field 4 = 109); S1 answered none (OBSERVED).
pub const UPDATE_FEATURED_PRODUCT: &str = "UpdateFeaturedProduct";
/// The client asks how it may pay (OBSERVED).
pub const REQUEST_PAYMENT_METHODS: &str = "RequestPaymentMethods";
/// The server's answer (OBSERVED).
pub const HANDLE_PAYMENT_METHODS: &str = "HandlePaymentMethods";
/// The client buys a product, `(string product, string currency, int -1)` (OBSERVED).
pub const REQUEST_PURCHASE: &str = "RequestPurchase";
/// The server's answer to a purchase (OBSERVED).
pub const HANDLE_PURCHASE_UPDATE: &str = "HandlePurchaseUpdate";
/// The server's item RPC to the player (OBSERVED, s7-net-events section 9.1).
pub const RECEIVE_ITEM_RPC: &str = "ReceiveItemRPC";
/// The item RPC that ends a grant (OBSERVED for the class coin).
pub const ON_GRANT_COMPLETE: &str = "OnGrantComplete";

/// The client's store events troved takes (module docs).
pub const STORE_EVENTS: [&str; 5] = [
    REQUEST_PRODUCT_LIST,
    REQUEST_BALANCE_UPDATE,
    UPDATE_FEATURED_PRODUCT,
    REQUEST_PAYMENT_METHODS,
    REQUEST_PURCHASE,
];

/// Longest category and product id read (S1's longest product id has about 40 bytes).
const MAX_KEY: usize = 128;

/// A store event as troved reads it. `Debug` leaves texts out.
#[derive(Clone, PartialEq, Eq)]
pub enum Request {
    /// `RequestProductList(category)`.
    ProductList {
        /// The category.
        category: Bytes,
    },
    /// `RequestBalanceUpdate()`.
    Balance,
    /// `UpdateFeaturedProduct()`.
    Featured,
    /// `RequestPaymentMethods()`.
    PaymentMethods,
    /// `RequestPurchase(product, currency, int)`.
    Purchase {
        /// The product id.
        product: Bytes,
        /// The currency code.
        currency: Bytes,
    },
}

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ProductList { category } => write!(f, "ProductList(<{} bytes>)", category.len()),
            Self::Balance => f.write_str("Balance"),
            Self::Featured => f.write_str("Featured"),
            Self::PaymentMethods => f.write_str("PaymentMethods"),
            Self::Purchase { product, .. } => write!(f, "Purchase(<{} bytes>)", product.len()),
        }
    }
}

/// Reads the store event `name` with `params`; `None` when it is not one or its parameters are in
/// another layout.
#[must_use]
pub fn request(name: &str, params: &[Param]) -> Option<Request> {
    let text = |index: usize| match params.get(index) {
        Some(Param::Text(text)) if text.len() <= MAX_KEY => Some(text.clone()),
        _ => None,
    };
    match name {
        REQUEST_PRODUCT_LIST => Some(Request::ProductList { category: text(0)? }),
        REQUEST_BALANCE_UPDATE => Some(Request::Balance),
        UPDATE_FEATURED_PRODUCT => Some(Request::Featured),
        REQUEST_PAYMENT_METHODS => Some(Request::PaymentMethods),
        REQUEST_PURCHASE => Some(Request::Purchase {
            product: text(0)?,
            currency: text(1)?,
        }),
        _ => None,
    }
}

/// The answer to a store event other than a purchase, to the player of entity `own` (module
/// docs); empty for the events S1 left unanswered.
#[must_use]
pub fn answer(request: &Request, books: Option<&ProductBooks>, own: u64) -> Vec<RawMessage> {
    match request {
        Request::ProductList { category } => {
            let book = books.map_or_else(|| empty_book(category), |books| books.book(category));
            vec![protocol::product_book_response(own, book)]
        }
        Request::PaymentMethods => vec![protocol::payment_methods(own)],
        Request::Balance | Request::Featured | Request::Purchase { .. } => Vec::new(),
    }
}

/// How a purchase ended, as the buyer's connection answers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bought {
    /// The class was granted and made active: its wire number and the update of the buyer's own
    /// entity that goes with the grant.
    Granted {
        /// The class's wire number.
        class: i64,
        /// The own update: for a player troved builds, its class rebuilt as after a switch;
        /// otherwise the class marked owned, with the class template's ability bar where one
        /// exists ([`protocol::bought_class_update`]). `None` sends none.
        update: Option<RawMessage>,
    },
    /// The player owned the class already: nothing changed.
    Owned,
}

/// The frames that answer a purchase of a class (module docs), in order, to the player of entity
/// `own`.
#[must_use]
pub fn purchase_frames(
    own: u64,
    product: &[u8],
    currency: &[u8],
    bought: &Bought,
) -> Vec<Vec<RawMessage>> {
    let purchased = protocol::purchase_update(
        own,
        products::purchase_granted(product, currency, &products::transaction_id()),
    );
    match bought {
        Bought::Owned => vec![vec![purchased]],
        Bought::Granted { class, update } => {
            let mut grant = protocol::class_grant_reply(own, *class);
            grant.push(protocol::grant_complete(own, 0, 0));
            grant.extend(update.iter().cloned());
            vec![vec![purchased], grant]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::content::products::testing::{class_book, file_lines, write};
    use crate::world::net_event;

    fn text(bytes: &'static [u8]) -> Param {
        Param::Text(Bytes::from_static(bytes))
    }

    fn event_of(message: &RawMessage) -> (String, Vec<Param>, Option<i128>) {
        let event = trove_codec::generated::p1_103_455::WorldNetEvent::from_raw(message).unwrap();
        (
            event.event_name.clone(),
            net_event::parse_params(&event.params.bytes).unwrap(),
            message.field(4).and_then(|f| f.value.as_int()),
        )
    }

    use trove_codec::typed::Message;

    #[test]
    fn store_events_read_in_the_official_layout() {
        assert_eq!(
            request(REQUEST_PRODUCT_LIST, &[text(b"PLAYERCLASS")]),
            Some(Request::ProductList {
                category: Bytes::from_static(b"PLAYERCLASS")
            })
        );
        assert_eq!(
            request(
                REQUEST_PURCHASE,
                &[text(b"PLAYERCLASS_ZQ"), text(b"ZQC"), Param::Int(-1)]
            ),
            Some(Request::Purchase {
                product: Bytes::from_static(b"PLAYERCLASS_ZQ"),
                currency: Bytes::from_static(b"ZQC"),
            })
        );
        assert_eq!(request(REQUEST_BALANCE_UPDATE, &[]), Some(Request::Balance));
        assert_eq!(
            request(UPDATE_FEATURED_PRODUCT, &[]),
            Some(Request::Featured)
        );
        assert_eq!(
            request(REQUEST_PAYMENT_METHODS, &[]),
            Some(Request::PaymentMethods)
        );
        assert_eq!(request(REQUEST_PRODUCT_LIST, &[Param::Int(1)]), None);
        assert_eq!(request(REQUEST_PURCHASE, &[text(b"X")]), None);
        assert_eq!(request("SetClass", &[]), None);
        let long = Param::Text(Bytes::from(vec![b'A'; MAX_KEY + 1]));
        assert_eq!(request(REQUEST_PRODUCT_LIST, &[long]), None);
        let debug = format!(
            "{:?}",
            request(REQUEST_PRODUCT_LIST, &[text(b"ZQSECRET")]).unwrap()
        );
        assert!(!debug.contains("ZQSECRET"), "{debug}");
    }

    #[test]
    fn lists_and_payment_methods_are_answered_on_the_store_component() {
        let (_dir, path) = write(&file_lines(&[("PLAYERCLASS", class_book())], true));
        let books = ProductBooks::load(&path).unwrap();
        let list = request(REQUEST_PRODUCT_LIST, &[text(b"PLAYERCLASS")]).unwrap();
        let answer = answer(&list, Some(&books), 77);
        assert_eq!(answer.len(), 1);
        let (name, params, field4) = event_of(&answer[0]);
        assert_eq!(name, HANDLE_PRODUCT_BOOK_RESPONSE);
        assert_eq!(field4, Some(83));
        let [Param::Text(book)] = params.as_slice() else {
            panic!("{params:?}");
        };
        assert_eq!(book.as_ref(), books.book(b"PLAYERCLASS").as_slice());
        // Without books, and for another category, an empty book.
        let other = request(REQUEST_PRODUCT_LIST, &[text(b"COSTUMES")]).unwrap();
        for books in [Some(&books), None] {
            let (_, params, _) = event_of(&super::answer(&other, books, 77)[0]);
            let [Param::Text(book)] = params.as_slice() else {
                panic!("{params:?}");
            };
            assert_eq!(book.as_ref(), empty_book(b"COSTUMES").as_slice());
        }
        let (name, params, _) = event_of(&super::answer(&Request::PaymentMethods, None, 77)[0]);
        assert_eq!(name, HANDLE_PAYMENT_METHODS);
        assert_eq!(
            params,
            [Param::Text(Bytes::from_static(&[
                0x3e, 0x2e, 0x00, 0x08, 0x1e
            ]))]
        );
        assert!(super::answer(&Request::Balance, Some(&books), 77).is_empty());
        assert!(super::answer(&Request::Featured, None, 77).is_empty());
    }

    #[test]
    fn a_bought_class_is_answered_as_the_coins_grant_was() {
        // The buyer's own update as the connection made it: here the generic profile's, the
        // class template's bar beside the class marked owned.
        let bar = vec![0xbe, 0x01, 0xae, 0x3c, 0x08, 0x1e];
        let own_update = protocol::bought_class_update(77, 6, Some(&bar));
        let frames = purchase_frames(
            77,
            b"PLAYERCLASS_ZQ",
            b"ZQC",
            &Bought::Granted {
                class: 6,
                update: Some(own_update.clone()),
            },
        );
        assert_eq!(frames.len(), 2);
        assert_eq!(event_of(&frames[0][0]).0, HANDLE_PURCHASE_UPDATE);
        let names: Vec<String> = frames[1][..4].iter().map(|m| event_of(m).0).collect();
        assert_eq!(
            names,
            [
                "PlayInitSound",
                "OnClassChangeComplete",
                "OnSubclassChangeComplete",
                RECEIVE_ITEM_RPC
            ]
        );
        assert_eq!(event_of(&frames[1][0]).1, [Param::Int(6)]);
        assert_eq!(event_of(&frames[1][2]).1, [Param::Int(-1)]);
        let (_, grant, field4) = event_of(&frames[1][3]);
        assert_eq!(field4, Some(203));
        assert_eq!(grant[1], text(b"OnGrantComplete"));
        let Param::Text(payload) = &grant[3] else {
            panic!("{grant:?}");
        };
        assert_eq!(payload.as_ref(), [0x02, 0x02, 0x00]);
        // The own update closes the grant's frame, as given.
        assert_eq!(frames[1].len(), 5);
        assert_eq!(frames[1][4], own_update);
        assert_eq!(
            protocol::parse_own_class_update(&frames[1][4]),
            Some((77, 6, Some(bar)))
        );
        // Without one, the grant's events go alone.
        let frames = purchase_frames(
            77,
            b"PLAYERCLASS_ZQ",
            b"ZQC",
            &Bought::Granted {
                class: 6,
                update: None,
            },
        );
        assert_eq!(frames[1].len(), 4);
        // Owned already: the purchase update alone.
        let frames = purchase_frames(77, b"PLAYERCLASS_ZQ", b"ZQC", &Bought::Owned);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].len(), 1);
    }
}
