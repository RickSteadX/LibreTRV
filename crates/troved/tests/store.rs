//! The store's class page end to end (docs/showcase.md P6): trove-client sessions send the store
//! events with `send_net_event`; a tap between them and troved reads what troved answers. The
//! class page is the one troved builds from its class table (docs/refactor.md step 4.1); the
//! harness is also given a synthetic product-book file (support::store), which troved loads and
//! does not answer from. troved serves the harness's synthetic entry here, with every class
//! available: a bought class gets the grant's events and the update of the buyer's own entity, its
//! class rebuilt as after a switch, and the watcher gets the switch's components. What the rebuilt
//! player holds is docs/refactor.md step 3.5's test.

mod support;

use std::sync::Arc;
use std::time::Duration;

use trove_client::Event;
use trove_codec::RawMessage;
use trove_content::binfab::{self, Value};
use trove_store::{AccountId, Store};
use troved::reading;
use troved::world::content::{PRICE_CURRENCY, ProductBooks};
use troved::world::net_event::Param;

use support::e2e::*;
use support::store::*;
use support::*;

const GLYPH_A: u64 = 900_000_000_000_721;
const GLYPH_B: u64 = 900_000_000_000_722;
/// The wire number of the icemage, a class the page sells.
const ICEMAGE: i64 = 6;

/// The harness's synthetic entry, with the synthetic product books given: troved loads them and
/// answers from the class page it builds.
fn store_options(dir: &std::path::Path) -> Options {
    Options {
        product_books: Some(Arc::new(
            ProductBooks::load(&write_product_books(dir)).unwrap(),
        )),
        ..Options::default()
    }
}

/// The server's world messages to the client so far.
fn received(tap: &Tap) -> Vec<RawMessage> {
    tap.messages(Leg::World, Dir::ToClient)
}

/// Waits until the tap passed `count` server events named `name`; returns the last one's
/// parameters.
async fn nth_event(tap: &Tap, name: &str, count: usize) -> Vec<Param> {
    let matching = |frames: &[Frame]| -> Vec<Vec<Param>> {
        let messages: Vec<RawMessage> = frames
            .iter()
            .filter(|f| f.leg == Leg::World && f.dir == Dir::ToClient)
            .flat_map(|f| f.messages.clone())
            .collect();
        events_of(&messages)
            .into_iter()
            .filter(|(n, _)| n == name)
            .map(|(_, params)| params)
            .collect()
    };
    wait_for_record(tap, name, |frames| matching(frames).len() >= count).await;
    matching(&tap.frames()).swap_remove(count - 1)
}

/// The class updates of `entity` the tap passed so far: `(class, bar)`.
fn class_updates(tap: &Tap, entity: u64) -> Vec<(i64, Option<Vec<u8>>)> {
    received(tap)
        .iter()
        .filter_map(reading::parse_own_class_update)
        .filter(|(e, _, _)| *e == entity)
        .map(|(_, class, bar)| (class, bar))
        .collect()
}

/// The server events named `name` the tap passed so far.
fn count_events(tap: &Tap, name: &str) -> usize {
    events_of(&received(tap))
        .iter()
        .filter(|(n, _)| n == name)
        .count()
}

async fn wait_for_class_updates(tap: &Tap, entity: u64, count: usize) {
    wait_for_record(tap, "a class update", |_| {
        class_updates(tap, entity).len() >= count
    })
    .await;
}

/// The events the client handed out within `ms` milliseconds.
async fn events_for(session: &mut trove_client::Session, ms: u64) -> Vec<Event> {
    drain_until(
        session,
        tokio::time::Instant::now() + Duration::from_millis(ms),
    )
    .await
}

fn own_switches(events: &[Event]) -> Vec<Option<i64>> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::ClassChanged {
                is_self: true,
                class,
                ..
            } => Some(*class),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_class_page_sells_classes_at_zero_and_a_bought_class_switches() {
    let dir = tempfile::tempdir().unwrap();
    let mut harness = Harness::start_with(store_options(dir.path())).await;
    let account_a = harness.allow_and_skip(GLYPH_A, "Zq Buyer").await;
    harness.allow_and_skip(GLYPH_B, "Zq Watcher").await;
    let tap_a = Tap::start(&harness, untouched()).await;
    let mut a = login_with(tap_a.as_addr(), client_config(GLYPH_A)).await;
    let tap_b = Tap::start(&harness, untouched()).await;
    let b = login_with(tap_b.as_addr(), client_config(GLYPH_B)).await;
    let entity_a = a.own_entity_id().unwrap();

    // The class page troved builds: the 18 classes of its class table in their order, the knight
    // first, each Active with one price of 0 in S1's currency; nothing of the product books
    // given. Owned classes are not marked in the book.
    a.send_net_event(&store_event("RequestBalanceUpdate", &[]))
        .await
        .unwrap();
    a.send_net_event(&store_event("RequestProductList", &[CLASS_PAGE]))
        .await
        .unwrap();
    let book = blob_of(&nth_event(&tap_a, "HandleProductBookResponse", 1).await);
    let products = book_products(&book);
    assert_eq!(products.len(), 18);
    assert!(
        products
            .iter()
            .all(|(_, prices, status)| prices == &[0] && *status == Some(0)),
        "{products:?}"
    );
    assert_eq!(products[0].0, KNIGHT_PRODUCT);
    assert_eq!(products[1].0, STARTER_PRODUCT);
    assert_eq!(products[6].0, ICEMAGE_PRODUCT);
    assert!(
        products
            .iter()
            .all(|(id, ..)| id.starts_with("PLAYERCLASS_") && !id.contains("ZQ")),
        "{products:?}"
    );
    let doc = binfab::parse_sections(&book);
    let root = doc.root().unwrap();
    let ice = root.items(1).unwrap()[6].as_object().unwrap();
    let price = ice.items(9).unwrap()[0].as_object().unwrap();
    assert_eq!(price.str(0), Some(PRICE_CURRENCY));
    // Each class product's entitlement grants its class (PlayerClass, 6) by the enum's name.
    let entitlements = root.items(2).unwrap();
    assert_eq!(entitlements.len(), 18);
    let ice = entitlements[6].as_object().unwrap();
    assert_eq!(ice.str(0), Some(ICEMAGE_PRODUCT));
    let grant = ice.items(2).unwrap()[0].as_object().unwrap();
    assert_eq!(grant.get(0).and_then(Value::as_zigzag), Some(6));
    assert_eq!(grant.str(1), Some("IceMage"));
    // Another category: an empty book. Payment methods: S1's five bytes.
    a.send_net_event(&store_event("RequestProductList", &["COSTUMES"]))
        .await
        .unwrap();
    let empty = blob_of(&nth_event(&tap_a, "HandleProductBookResponse", 2).await);
    assert!(book_products(&empty).is_empty());
    a.send_net_event(&store_event("RequestPaymentMethods", &[]))
        .await
        .unwrap();
    assert_eq!(
        blob_of(&nth_event(&tap_a, "HandlePaymentMethods", 1).await),
        [0x3e, 0x2e, 0x00, 0x08, 0x1e]
    );

    // Bought: the purchase update, then in one frame the grant's class events, OnGrantComplete
    // and the update of the buyer's own entity, its class rebuilt by the builder; the watcher
    // learns of it as of any class switch.
    a.send_net_event(&purchase(ICEMAGE_PRODUCT)).await.unwrap();
    let update = blob_of(&nth_event(&tap_a, "HandlePurchaseUpdate", 1).await);
    let doc = binfab::parse_sections(&update);
    let root = doc.root().unwrap();
    assert_eq!(root.str(0), Some(ICEMAGE_PRODUCT));
    let price = root.get(1).unwrap().as_object().unwrap();
    assert_eq!(price.str(0), Some(CURRENCY));
    assert_eq!(price.get(1).unwrap().as_varint(), Some(0));
    assert_eq!(root.str(5).map(str::len), Some(36));
    nth_event(&tap_a, "ReceiveItemRPC", 1).await;
    let events = events_of(&received(&tap_a));
    let names: Vec<&str> = events.iter().map(|(n, _)| n.as_str()).collect();
    let at = names.iter().position(|n| *n == "PlayInitSound").unwrap();
    assert_eq!(
        &names[at..at + 4],
        [
            "PlayInitSound",
            "OnClassChangeComplete",
            "OnSubclassChangeComplete",
            "ReceiveItemRPC"
        ]
    );
    assert_eq!(events[at].1, [Param::Int(ICEMAGE)]);
    assert_eq!(events[at + 2].1, [Param::Int(-1)]);
    let framing = tap_a.framing(Leg::World, Dir::ToClient);
    assert!(
        framing.iter().any(|(_, names)| names.len() == 5
            && names[..4].iter().all(|name| name == "WORLD_NET_EVENT")
            && names[4] == "WORLD_ENTITY_UPDATE"),
        "{framing:?}"
    );
    let own = class_updates(&tap_a, entity_a);
    assert_eq!(own.len(), 1);
    assert_eq!(own[0].0, ICEMAGE);
    assert!(own[0].1.is_some(), "the ability bar leads the own update");
    // The client reports the switch once.
    let events = events_for(&mut a, 300).await;
    assert_eq!(own_switches(&events), [Some(ICEMAGE)], "{events:?}");
    // The watcher: the switch's components, the ability bar first, naming the abilities the
    // buyer's own update names.
    wait_for_class_updates(&tap_b, entity_a, 1).await;
    assert_eq!(class_updates(&tap_b, entity_a), own);
    let plain: Vec<(u64, i64)> = received(&tap_b)
        .iter()
        .filter_map(reading::parse_class_update)
        .collect();
    assert_eq!(plain, [(entity_a, ICEMAGE)]);

    // Bought again: owned already, the purchase update alone.
    a.send_net_event(&purchase(ICEMAGE_PRODUCT)).await.unwrap();
    nth_event(&tap_a, "HandlePurchaseUpdate", 2).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(count_events(&tap_a, "ReceiveItemRPC"), 1);
    assert_eq!(class_updates(&tap_a, entity_a).len(), 1);
    assert_eq!(class_updates(&tap_b, entity_a).len(), 1);

    // Something that is no class of the page: S1's refusal form, its status numbers 1 and 3.
    a.send_net_event(&purchase(BUNDLE_PRODUCT)).await.unwrap();
    let refused = blob_of(&nth_event(&tap_a, "HandlePurchaseUpdate", 3).await);
    let doc = binfab::parse_sections(&refused);
    let root = doc.root().unwrap();
    assert_eq!(root.str(0), Some(BUNDLE_PRODUCT));
    assert_eq!(root.get(2).and_then(Value::as_zigzag), Some(1));
    assert_eq!(root.get(3).and_then(Value::as_zigzag), Some(3));
    assert_eq!(root.str(5), Some(""));
    assert_eq!(count_events(&tap_a, "ReceiveItemRPC"), 1);
    // Nothing answered the balance request.
    assert!(
        events_of(&received(&tap_a))
            .iter()
            .all(|(n, _)| !n.contains("Balance"))
    );

    // A restart keeps what was bought: bought again, it is owned already.
    a.close().await;
    b.close().await;
    harness.wait_for_sessions(0).await;
    harness.restart().await;
    let tap_a = Tap::start(&harness, untouched()).await;
    let mut a = login_with(tap_a.as_addr(), client_config(GLYPH_A)).await;
    a.send_net_event(&purchase(ICEMAGE_PRODUCT)).await.unwrap();
    nth_event(&tap_a, "HandlePurchaseUpdate", 1).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(count_events(&tap_a, "ReceiveItemRPC"), 0);
    a.close().await;
    harness.wait_for_sessions(0).await;
    harness.stop().await;

    let mut store = Store::open(&harness.db_path).unwrap();
    let owned = store
        .profile()
        .owned_classes(AccountId(i64::try_from(account_a).unwrap()))
        .unwrap();
    assert_eq!(owned, ["icemage"]);
}
