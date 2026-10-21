//! What troved logs of the store and of class switches with abilities, at trace level: the
//! product ids, the currency, the categories asked for, the ability paths of the class templates
//! and the template's own strings (each a marker) never reach a log line, nor the client's
//! output, while the store answers and the switches carry their bars (docs/showcase.md P5, P6).
//!
//! This test installs the process-wide tracing subscriber, so it lives in its own test binary.

mod support;

use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use troved::world::content::{
    AssembledEntryContent, CapturedEntryContent, ClassTemplates, ProductBooks, ProfileTemplate,
};

use support::e2e::*;
use support::profile::{STARTER, write_pair};
use support::store::*;
use support::*;

const GLYPH: u64 = 900_000_000_000_731;
const NAME: &str = "Zqstorename";
const TEMPLATE_MARKER: &str = "zq.template.store.marker";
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
async fn store_and_class_template_values_never_reach_the_logs() {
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

    let dir = tempfile::tempdir().unwrap();
    let (shared, template) = write_pair(dir.path(), TEMPLATE_MARKER.as_bytes(), true);
    let content = AssembledEntryContent::new(
        Arc::new(CapturedEntryContent::load(&shared).unwrap()),
        Arc::new(ProfileTemplate::load(&template).unwrap()),
    )
    .unwrap();
    let mut harness = Harness::start_with(Options {
        content: Some(Arc::new(content)),
        product_books: Some(Arc::new(
            ProductBooks::load(&write_product_books(dir.path())).unwrap(),
        )),
        class_templates: Some(Arc::new(
            ClassTemplates::load(&write_class_templates(dir.path(), &[STARTER, 6])).unwrap(),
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
    for class in [6, STARTER] {
        session.switch_class(class).await.unwrap();
    }
    // The second switch's own update means everything above was handled.
    wait_for_record(&tap, "the starter's own update", |frames| {
        frames
            .iter()
            .flat_map(|frame| frame.messages.iter())
            .filter_map(troved::protocol::parse_own_class_update)
            .any(|(_, class, bar)| class == STARTER && bar.is_some())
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
    for marker in [
        CURRENCY,
        ICEMAGE_PRODUCT,
        KNIGHT_PRODUCT,
        STARTER_PRODUCT,
        BUNDLE_PRODUCT,
        "ZQ_NOWHEREMARK",
        CATEGORY_MARKER,
        "zqabilitymark",
        TEMPLATE_MARKER,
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
