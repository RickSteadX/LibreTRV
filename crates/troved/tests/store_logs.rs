//! What troved logs of the store, at trace level: the product ids (the class page's and made-up
//! ones), the keys of the page, the currency and the categories asked for never reach a log line,
//! nor the client's output, while the store answers, a purchase grants its class and classes
//! switch (docs/showcase.md P6); nor does anything of the synthetic product books troved is given
//! and no longer answers from (docs/refactor.md step 4.1).
//!
//! This test installs the process-wide tracing subscriber, so it lives in its own test binary.

mod support;

use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use troved::world::content::ProductBooks;
use troved::world::net_event::Param;

use support::e2e::*;
use support::store::*;
use support::*;

const GLYPH: u64 = 900_000_000_000_731;
const NAME: &str = "Zqstorename";
/// The classes switched to after the store's events: icemage, then gunslinger.
const SWITCHES: [i64; 2] = [6, 1];
/// A category no book has, asked for anyway.
const CATEGORY_MARKER: &str = "ZQCATEGORYMARK";

#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn store_values_never_reach_the_logs() {
    let captured = Captured::default();
    let (text_sink, json_sink) = (captured.clone(), captured.clone());
    tracing_subscriber::registry()
        .with(tracing_subscriber::EnvFilter::new("trace"))
        .with(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(move || text_sink.clone()),
        )
        .with(
            tracing_subscriber::fmt::layer()
                .json()
                .with_writer(move || json_sink.clone()),
        )
        .init();

    // The harness's synthetic entry, with the synthetic product books given.
    let dir = tempfile::tempdir().unwrap();
    let mut harness = Harness::start_with(Options {
        product_books: Some(Arc::new(
            ProductBooks::load(&write_product_books(dir.path())).unwrap(),
        )),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(GLYPH, NAME).await;
    let tap = Tap::start(&harness, untouched()).await;
    let mut session = login_with(tap.as_addr(), client_config(GLYPH)).await;
    let mut client_output = String::new();

    for event in [
        store_event("RequestBalanceUpdate", &[]),
        store_event("RequestProductList", &[CLASS_PAGE]),
        store_event("RequestProductList", &[CATEGORY_MARKER]),
        store_event("RequestPaymentMethods", &[]),
        purchase(KNIGHT_PRODUCT),
        purchase(KNIGHT_PRODUCT),
        purchase(BUNDLE_PRODUCT),
        purchase("ZQ_NOWHEREMARK"),
        store_event("UpdateFeaturedProduct", &[]),
        // A purchase in another layout.
        store_event("RequestPurchase", &[ICEMAGE_PRODUCT]),
    ] {
        session.send_net_event(&event).await.unwrap();
    }
    for class in SWITCHES {
        session.switch_class(class).await.unwrap();
    }
    // The second switch's reply means everything above was handled.
    wait_for_record(&tap, "the second switch's reply", |frames| {
        let messages: Vec<_> = frames
            .iter()
            .filter(|frame| frame.leg == Leg::World && frame.dir == Dir::ToClient)
            .flat_map(|frame| frame.messages.iter().cloned())
            .collect();
        events_of(&messages)
            .iter()
            .any(|(name, params)| name == "PlayInitSound" && *params == [Param::Int(SWITCHES[1])])
    })
    .await;
    let events = drain_until(
        &mut session,
        tokio::time::Instant::now() + Duration::from_millis(200),
    )
    .await;
    for event in &events {
        client_output.push_str(&format!("{event:?}\n"));
        client_output.push_str(&serde_json::to_string(event).unwrap());
    }
    client_output.push_str(&format!("{:?}", session.trace()));
    session.close().await;
    harness.wait_for_sessions(0).await;
    harness.stop().await;

    let log = String::from_utf8_lossy(&captured.0.lock().unwrap()).into_owned();
    assert!(
        log.contains("class bought in the store"),
        "the purchase was handled"
    );
    assert!(
        log.contains("RequestProductList"),
        "the event names are logged"
    );
    assert!(
        log.contains("not used for answers"),
        "the product books are said to be unused"
    );
    for marker in [
        "PLAYERCLASS_",
        "$StoreProduct_playerclass",
        "ui_class_",
        CURRENCY,
        ICEMAGE_PRODUCT,
        KNIGHT_PRODUCT,
        STARTER_PRODUCT,
        BUNDLE_PRODUCT,
        "ZQ_NOWHEREMARK",
        CATEGORY_MARKER,
        "ZQICEMARK",
        "ZQKNIGHTMARK",
        "BUNDLEMARK",
        "CURMARK",
        "$StoreProduct_zq",
    ] {
        assert!(!log.contains(marker), "{marker} reached the log");
        assert!(
            !client_output.contains(marker),
            "{marker} reached the client's output"
        );
    }
}
