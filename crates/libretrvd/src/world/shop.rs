//! The store, as far as the class page needs it: the client's store
//! events, read here, and the answers trvd gives, in the forms S1 showed
//! (docs/research/showcase-store.md, docs/research/s7-net-events.md section 11).
//!
//! | Client event (field 4 = 83) | Answer |
//! |---|---|
//! | `RequestProductList(string category)` | `HandleProductBookResponse(book)`: the [`Catalog`]'s book of the category then (its windows and sales), by the clock a purchase goes by (`crate::world::host::WorldHost::product_list`), for the class page's the [`ClassPage`](crate::world::content::ClassPage) trvd builds from its class table, every class at the prices and in the order of data/store.yaml's `class_page` row; an empty book for a category with no products; for the Deals tab, the player's own list, after `HandleDealsExpirations` in its frame (`crate::world::host::WorldHost::deals`) |
//! | `RequestBalanceUpdate()` | none: S1 answered none of 15 |
//! | `UpdateFeaturedProduct()` (field 4 = 109, on another entity) | none: S1 answered none |
//! | `RequestPaymentMethods()` | `HandlePaymentMethods` with S1's five bytes |
//! | `RequestSteamPurchase(string product, string currency, int64, uint)` | refused in the same frame: trvd sells nothing for money, not even a money product an admin grants (data/store.yaml's `TROVE_STARTER_3_PACK`, the owner's default); `HandlePurchaseUpdate` in S1's refusal form, `{product, {"", 0, false}, 1, 11, ""}`, `ProductNotPurchasable`, whose text the client shows (FACT); the client asks for its book again on it as on a purchase that went through (OBSERVED, the store capture of 2026-12-16) |
//! | `RequestSteamPurchaseCancel`, `RequestSteamPurchaseFinalize` (int64, int64, uint), `RequestStoreURL(string)`, `RequestExternalPurchaseURL(string)`, `RequestEntitlementRefresh(int64, string)` | refused, none (ours: no Steam transaction is ever open, no store page is given, and 0xA6 f8 is whole already); each counted ([`RealMoneyRefusal`]) |
//! | `RequestPurchase(string product, string currency, int -1)` | a class product of the page in one of its currencies: its price taken and the class given as a coin gives it, in one store transaction, and made active (`crate::world::host::WorldHost::buy_class`), then `HandlePurchaseUpdate` in S1's form of a purchase that went through, with the price paid, what the grant told the buyer (the class owned, the old one still active: after the switch's update it would undo it), and in one frame the grant's class events, `OnGrantComplete`, the buyer's own update of its items and wallet and, for a built player, the update of the buyer's own entity with its class rebuilt as after a switch; a class already owned: `HandlePurchaseUpdate` alone, nothing taken; a product of the player's books (`Catalog::resolve`) in one of its currencies: what it gives for its price (`crate::world::host::WorldHost::grant_product`), then in one frame `HandlePurchaseUpdate` with the price paid and the buyer's own update of its items and wallet, its buy-once key pending in 0xA6 f12, and in the next frame the own update that moves the key to f8 and empties f12 (OBSERVED, na's free class coin deal); anything else: `HandlePurchaseUpdate` in S1's refusal form with its reason ([`refusal`]) |
//!
//! The purchase's forms and their order follow the class coin's grant of S1 (s1-gameplay-messages
//! section 2): no class was bought in S1, so the reply to a store purchase of a class is INFERRED
//! until capture shot D14.

use bytes::Bytes;
use libretrv_codec::RawMessage;

use libretrv_store::AccountId;

use crate::protocol;
use crate::world::content::{
    Catalog, PurchaseRefusal, purchase_granted, purchase_refused, transaction_id,
};
use crate::world::net_event::Param;

/// The client asks for the products of a category (OBSERVED).
pub(crate) const REQUEST_PRODUCT_LIST: &str = "RequestProductList";
/// The server's answer, one product book (OBSERVED).
pub(crate) const HANDLE_PRODUCT_BOOK_RESPONSE: &str = "HandleProductBookResponse";
/// The Deals tab's seconds left, before its book (OBSERVED).
pub(crate) const HANDLE_DEALS_EXPIRATIONS: &str = "HandleDealsExpirations";
/// Sent with every product-list request or merchant interaction; S1 answered none (OBSERVED).
pub(crate) const REQUEST_BALANCE_UPDATE: &str = "RequestBalanceUpdate";
/// Sent once per login on another entity (field 4 = 109); S1 answered none (OBSERVED).
pub(crate) const UPDATE_FEATURED_PRODUCT: &str = "UpdateFeaturedProduct";
/// The client asks how it may pay (OBSERVED).
pub(crate) const REQUEST_PAYMENT_METHODS: &str = "RequestPaymentMethods";
/// The server's answer (OBSERVED).
pub(crate) const HANDLE_PAYMENT_METHODS: &str = "HandlePaymentMethods";
/// The client buys a product, `(string product, string currency, int -1)` (OBSERVED).
pub(crate) const REQUEST_PURCHASE: &str = "RequestPurchase";
/// The server's answer to a purchase (OBSERVED).
pub(crate) const HANDLE_PURCHASE_UPDATE: &str = "HandlePurchaseUpdate";
/// The server's item RPC to the player (OBSERVED, s7-net-events section 9.1).
pub(crate) const RECEIVE_ITEM_RPC: &str = "ReceiveItemRPC";
/// The item RPC that ends a grant (OBSERVED for the class coin).
pub(crate) const ON_GRANT_COMPLETE: &str = "OnGrantComplete";
/// The item RPC that shows an unlocker's product (OBSERVED for the mana unlocker).
pub(crate) const ON_PRODUCT_LOADED: &str = "OnProductLoaded";
/// The server's word that the store's books changed (FACT, the exe's net events).
pub(crate) const HANDLE_MTX_SCHEDULED_EVENT: &str = "HandleMTXScheduledEvent";
/// The server's word that the player's Patron level changed (FACT, the exe's net events).
pub(crate) const HANDLE_PATRON_LEVEL_CHANGE: &str = "HandlePatronLevelChange";

/// The client buys a product with money through Steam (FACT, the exe's net events, 0xA6).
pub(crate) const REQUEST_STEAM_PURCHASE: &str = "RequestSteamPurchase";
/// The client's real-money store events trvd refuses, besides [`REQUEST_STEAM_PURCHASE`] (FACT,
/// the exe's net events, 0xA6), each with its refusal.
const REAL_MONEY: [(&str, RealMoneyRefusal); 5] = [
    (
        "RequestSteamPurchaseCancel",
        RealMoneyRefusal::SteamPurchaseCancel,
    ),
    (
        "RequestSteamPurchaseFinalize",
        RealMoneyRefusal::SteamPurchaseFinalize,
    ),
    ("RequestStoreURL", RealMoneyRefusal::StoreUrl),
    (
        "RequestExternalPurchaseURL",
        RealMoneyRefusal::ExternalPurchaseUrl,
    ),
    (
        "RequestEntitlementRefresh",
        RealMoneyRefusal::EntitlementRefresh,
    ),
];

/// The client's store events trvd takes (module docs).
pub const STORE_EVENTS: [&str; 11] = [
    REQUEST_PRODUCT_LIST,
    REQUEST_BALANCE_UPDATE,
    UPDATE_FEATURED_PRODUCT,
    REQUEST_PAYMENT_METHODS,
    REQUEST_PURCHASE,
    REQUEST_STEAM_PURCHASE,
    REAL_MONEY[0].0,
    REAL_MONEY[1].0,
    REAL_MONEY[2].0,
    REAL_MONEY[3].0,
    REAL_MONEY[4].0,
];

/// A real-money store event trvd refuses (module docs): it sells nothing for money.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RealMoneyRefusal {
    /// `RequestSteamPurchase`.
    SteamPurchase,
    /// `RequestSteamPurchaseCancel`.
    SteamPurchaseCancel,
    /// `RequestSteamPurchaseFinalize`.
    SteamPurchaseFinalize,
    /// `RequestStoreURL`.
    StoreUrl,
    /// `RequestExternalPurchaseURL`.
    ExternalPurchaseUrl,
    /// `RequestEntitlementRefresh`.
    EntitlementRefresh,
}

/// Longest category and product id read (S1's longest product id has about 40 bytes).
const MAX_KEY: usize = 128;

/// A store event as trvd reads it. `Debug` leaves texts out.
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
    /// A real-money event, refused; a Steam purchase's product and currency, when they read.
    RealMoney {
        /// Which.
        refusal: RealMoneyRefusal,
        /// The Steam purchase's product id and currency code.
        named: Option<(Bytes, Bytes)>,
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
            Self::RealMoney { refusal, .. } => write!(f, "RealMoney({refusal:?})"),
        }
    }
}

/// Reads the store event `name` with `params`; `None` when it is not one or its parameters are in
/// another layout.
#[must_use]
pub fn request(name: &str, params: &[Param]) -> Option<Request> {
    let text = |index: usize| match params.get(index) {
        Some(Param::Text(text)) if text.len() <= MAX_KEY => {
            Some(Bytes::copy_from_slice(text.expose()))
        }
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
        REQUEST_STEAM_PURCHASE => Some(Request::RealMoney {
            refusal: RealMoneyRefusal::SteamPurchase,
            named: text(0).zip(text(1)),
        }),
        other => (REAL_MONEY.iter())
            .find(|(name, _)| *name == other)
            .map(|(_, refusal)| Request::RealMoney {
                refusal: *refusal,
                named: None,
            }),
    }
}

/// The answer to a store event other than a purchase, to `player`'s entity `own` at `now_ms`,
/// Unix milliseconds, from `catalog` (module docs); empty for the events S1 left unanswered.
#[must_use]
pub fn answer(
    request: &Request,
    catalog: &Catalog,
    own: u64,
    player: AccountId,
    now_ms: i64,
) -> Vec<RawMessage> {
    match request {
        Request::ProductList { category } => {
            let book = catalog.book(category, player, now_ms);
            vec![protocol::product_book_response(own, book)]
        }
        Request::PaymentMethods => vec![protocol::payment_methods(own)],
        Request::RealMoney {
            named: Some((product, currency)),
            ..
        } => {
            let refused = PurchaseRefusal::ProductNotPurchasable;
            vec![refusal(own, product, currency, refused)]
        }
        Request::Balance
        | Request::Featured
        | Request::Purchase { .. }
        | Request::RealMoney { .. } => Vec::new(),
    }
}

/// The answer to a purchase of `product` in `currency` refused for `reason`, to the player of
/// entity `own`: `HandlePurchaseUpdate` in S1's refusal form ([`purchase_refused`]).
#[must_use]
pub fn refusal(own: u64, product: &[u8], currency: &[u8], reason: PurchaseRefusal) -> RawMessage {
    protocol::purchase_update(own, purchase_refused(product, currency, reason))
}

/// How a purchase ended, as the buyer's connection answers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bought {
    /// The class was bought and made active: its wire number, the price paid and the updates of
    /// the buyer's own entity that go with the grant.
    Granted {
        /// The class's wire number.
        class: i64,
        /// Its subclass's wire number, -1 for none ([`protocol::class_grant_reply`]).
        subclass: i64,
        /// The price paid.
        paid: u32,
        /// What the grant told the buyer, which goes before the grant's events.
        told: Vec<RawMessage>,
        /// The own update of the buyer's items and wallet, none when it did not build.
        bought: Option<RawMessage>,
        /// The own update: for a player trvd builds, its class rebuilt as after a switch
        /// (`crate::world::game`). `None`, for content that builds no players, sends none.
        update: Option<RawMessage>,
    },
    /// The player owned the class already: nothing changed.
    Owned,
    /// A store product was given for its price `paid`: the update of the buyer's own entity that
    /// goes with it, none when it did not build.
    Paid {
        /// The price paid.
        paid: u32,
        /// The own update of the buyer's items and wallet, with its buy-once key pending (0xA6
        /// f12).
        update: Option<RawMessage>,
        /// The own update that settles the pending key into f8, for the frame after.
        settled: Option<RawMessage>,
    },
}

/// The frames that answer a purchase (module docs), in order, to the player of entity `own`.
#[must_use]
pub(crate) fn purchase_frames(
    own: u64,
    product: &[u8],
    currency: &[u8],
    bought: &Bought,
) -> Vec<Vec<RawMessage>> {
    let paid = match bought {
        Bought::Paid { paid, .. } | Bought::Granted { paid, .. } => *paid,
        Bought::Owned => 0,
    };
    let granted = purchase_granted(product, currency, paid, &transaction_id());
    let purchased = protocol::purchase_update(own, granted);
    match bought {
        Bought::Owned => vec![vec![purchased]],
        Bought::Paid {
            update, settled, ..
        } => {
            let answer = std::iter::once(purchased).chain(update.clone()).collect();
            std::iter::once(answer)
                .chain(settled.clone().map(|settled| vec![settled]))
                .collect()
        }
        // What the grant told, then in the order of a coin's grant of a class
        // (`crate::world::game`).
        Bought::Granted {
            class,
            subclass,
            told,
            bought,
            update,
            ..
        } => {
            let mut grant = protocol::class_grant_reply(own, *class, *subclass);
            grant.push(protocol::grant_complete(own, 0, 0, true));
            grant.extend(bought.iter().chain(update).cloned());
            let told = (!told.is_empty()).then(|| told.clone());
            std::iter::once(vec![purchased])
                .chain(told)
                .chain(std::iter::once(grant))
                .collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use libretrv_codec::typed::Message;

    use crate::reading;
    use crate::world::classes::CLASS_NUMBERS;
    use crate::world::content::{CLASS_PAGE, ClassPage, StoreData, empty_book};
    use crate::world::net_event;

    fn text(bytes: &'static [u8]) -> Param {
        Param::text(bytes)
    }

    fn event_of(message: &RawMessage) -> (String, Vec<Param>, Option<i128>) {
        let event =
            libretrv_codec::generated::exe_103_457::WorldNetEvent::from_raw(message).unwrap();
        (
            event.event_name.clone(),
            net_event::parse_params(&event.params.bytes).unwrap(),
            message.field(4).and_then(|f| f.value.as_int()),
        )
    }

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
        let long = Param::text(vec![b'A'; MAX_KEY + 1]);
        assert_eq!(request(REQUEST_PRODUCT_LIST, &[long]), None);
        let debug = format!(
            "{:?}",
            request(REQUEST_PRODUCT_LIST, &[text(b"ZQSECRET")]).unwrap()
        );
        assert!(!debug.contains("ZQSECRET"), "{debug}");
    }

    #[test]
    fn lists_and_payment_methods_are_answered_on_the_store_component() {
        let offer = StoreData::builtin().class_page();
        let page = ClassPage::build(CLASS_NUMBERS, CLASS_PAGE, offer).unwrap();
        let content = libretrv_world::WorldContent::new(Default::default(), Default::default());
        let players = crate::world::content::PlayerBuilder::synthetic();
        let catalog =
            Catalog::load(page.clone(), StoreData::builtin(), &content, &players).unwrap();
        let ask = |request: &Request| answer(request, &catalog, 77, AccountId(1), 0);
        let list = request(REQUEST_PRODUCT_LIST, &[text(b"PLAYERCLASS")]).unwrap();
        let answer = ask(&list);
        assert_eq!(answer.len(), 1);
        let (name, params, field4) = event_of(&answer[0]);
        assert_eq!(name, HANDLE_PRODUCT_BOOK_RESPONSE);
        assert_eq!(field4, Some(83));
        let [Param::Text(book)] = params.as_slice() else {
            panic!("{params:?}");
        };
        assert_eq!(book.expose(), &page.book(b"PLAYERCLASS"));
        // Another category: an empty book.
        let other = request(REQUEST_PRODUCT_LIST, &[text(b"COSTUMES")]).unwrap();
        let (_, params, _) = event_of(&ask(&other)[0]);
        let [Param::Text(book)] = params.as_slice() else {
            panic!("{params:?}");
        };
        assert_eq!(book.expose(), &empty_book(b"COSTUMES"));
        let (name, params, _) = event_of(&ask(&Request::PaymentMethods)[0]);
        assert_eq!(name, HANDLE_PAYMENT_METHODS);
        assert_eq!(params, [Param::text([0x3e, 0x2e, 0x00, 0x08, 0x1e])]);
        assert!(ask(&Request::Balance).is_empty());
        assert!(ask(&Request::Featured).is_empty());
        // Real money: a Steam purchase, here of the starter pack an admin may grant, refused in
        // one message in S1's refusal form, reason 11; the rest answered by nothing.
        let steam = [
            text(b"TROVE_STARTER_3_PACK"),
            text(b"USD"),
            Param::Int64(0),
            Param::Uint(0),
        ];
        let steam = request(REQUEST_STEAM_PURCHASE, &steam).unwrap();
        let [refused] = ask(&steam).try_into().unwrap();
        let (name, params, field4) = event_of(&refused);
        assert_eq!((name.as_str(), field4), (HANDLE_PURCHASE_UPDATE, Some(83)));
        let [Param::Text(blob)] = params.as_slice() else {
            panic!("{params:?}");
        };
        let doc = libretrv_content::binfab::parse_sections(blob.expose());
        let root = doc.root().unwrap();
        let fields: Vec<u64> = root.fields.iter().map(|field| field.number).collect();
        assert_eq!(fields, [0, 1, 2, 3, 5]);
        let int = |object: &libretrv_content::binfab::Object<'_>, field| {
            object
                .get(field)
                .and_then(libretrv_content::binfab::Value::as_zigzag)
        };
        let price = root.get(1).unwrap().as_object().unwrap();
        assert_eq!(root.str(0), Some("TROVE_STARTER_3_PACK"));
        assert_eq!(
            (price.str(0), int(price, 1), int(price, 2)),
            (Some(""), Some(0), Some(0))
        );
        assert_eq!((int(root, 2), int(root, 3)), (Some(1), Some(11)));
        assert_eq!(root.str(5), Some(""));
        for (name, refusal) in REAL_MONEY {
            let asked = request(name, &[text(b"x")]).unwrap();
            assert_eq!(
                asked,
                Request::RealMoney {
                    refusal,
                    named: None
                }
            );
            assert!(ask(&asked).is_empty() && STORE_EVENTS.contains(&name));
        }
    }

    #[test]
    fn what_trvd_does_not_sell_is_refused_in_s1s_form() {
        let reason = PurchaseRefusal::ProductNotFound;
        let (name, params, field4) = event_of(&refusal(77, b"ZQ_BUNDLE", b"ZQC", reason));
        assert_eq!(name, HANDLE_PURCHASE_UPDATE);
        assert_eq!(field4, Some(83));
        let [Param::Text(blob)] = params.as_slice() else {
            panic!("{params:?}");
        };
        assert_eq!(
            blob.expose(),
            &purchase_refused(b"ZQ_BUNDLE", b"ZQC", reason)
        );
    }

    #[test]
    fn a_bought_class_is_answered_as_the_coins_grant_was() {
        // The buyer's own update as the connection made it for a built player: the class's
        // bodies in the official update's order, here a bar and the class progression with the
        // bought class active.
        let bar = vec![0xbe, 0x01, 0xae, 0x3c, 0x08, 0x1e];
        let class = vec![0x20, 0x0c, 0x1e];
        let own_update =
            crate::world::host::class_switch_update(77, vec![(0x14, class), (0x194, bar.clone())]);
        // The own update of the buyer's items and wallet, as a store product's.
        let wallet = libretrv_store::Wallet {
            credits: 0,
            cubits: 3,
        };
        let bought = protocol::wallet_update(77, &wallet).unwrap();
        // What the grant told, here an update of the wallet too.
        let told = vec![bought.clone()];
        let frames = purchase_frames(
            77,
            b"PLAYERCLASS_ZQ",
            b"ZQC",
            &Bought::Granted {
                class: 6,
                subclass: -1,
                paid: 500,
                told: told.clone(),
                bought: Some(bought.clone()),
                update: Some(own_update.clone()),
            },
        );
        assert_eq!(frames.len(), 3);
        assert_eq!(frames[1], told);
        let frames = [frames[0].clone(), frames[2].clone()];
        let (name, params, _) = event_of(&frames[0][0]);
        assert_eq!(name, HANDLE_PURCHASE_UPDATE);
        let [Param::Text(blob)] = params.as_slice() else {
            panic!("{params:?}");
        };
        // The price paid, in the currency named.
        let doc = libretrv_content::binfab::parse_sections(blob.expose());
        let price = doc.root().unwrap().get(1).unwrap().as_object().unwrap();
        assert_eq!(price.str(0), Some("ZQC"));
        let paid = price
            .get(1)
            .and_then(libretrv_content::binfab::Value::as_zigzag);
        assert_eq!(paid, Some(500));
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
        assert_eq!(payload.expose(), &[0x02, 0x02, 0x00]);
        // The items and wallet, then the own update close the grant's frame, as given.
        assert_eq!(frames[1].len(), 6);
        assert_eq!(frames[1][4], bought);
        assert_eq!(frames[1][5], own_update);
        assert_eq!(
            reading::parse_own_class_update(&frames[1][5]),
            Some((77, 6, Some(bar)))
        );
        // Without them, the grant's events go alone.
        let frames = purchase_frames(
            77,
            b"PLAYERCLASS_ZQ",
            b"ZQC",
            &Bought::Granted {
                class: 6,
                subclass: -1,
                paid: 500,
                told: Vec::new(),
                bought: None,
                update: None,
            },
        );
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[1].len(), 4);
        // Owned already: the purchase update alone.
        let frames = purchase_frames(77, b"PLAYERCLASS_ZQ", b"ZQC", &Bought::Owned);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].len(), 1);
    }
}
