//! The store's class page and class switches with abilities, end to end (docs/showcase.md P5 and
//! P6): trove-client sessions send the store events with `send_net_event` and switch classes; a
//! tap between them and troved reads what troved answers. Every value is made up: the product
//! books, the class templates and the generic profile are synthetic files (support::store,
//! support::profile).

mod support;

use std::sync::Arc;
use std::time::Duration;

use trove_client::Event;
use trove_codec::generated::p1_103_455 as wire;
use trove_codec::{Message, RawMessage};
use trove_content::binfab;
use trove_store::{AccountId, Store};
use troved::protocol;
use troved::world::content::{
    AssembledEntryContent, CapturedEntryContent, ClassTemplates, ProductBooks, ProfileTemplate,
};
use troved::world::net_event::Param;

use support::e2e::*;
use support::profile::{STARTER, write_pair};
use support::store::*;
use support::*;

const GLYPH_A: u64 = 900_000_000_000_721;
const GLYPH_B: u64 = 900_000_000_000_722;
/// Wire numbers: icemage (sold, with a template), knight (sold, no template).
const ICEMAGE: i64 = 6;
const KNIGHT: i64 = 0;

/// The generic profile (starter: gunslinger), the synthetic class page and the bars of the starter
/// and the icemage.
fn store_options(dir: &std::path::Path) -> Options {
    let (shared, template) = write_pair(dir, b"zq.template.marker.store", true);
    let content = AssembledEntryContent::new(
        Arc::new(CapturedEntryContent::load(&shared).unwrap()),
        Arc::new(ProfileTemplate::load(&template).unwrap()),
    )
    .unwrap();
    Options {
        content: Some(Arc::new(content)),
        product_books: Some(Arc::new(
            ProductBooks::load(&write_product_books(dir)).unwrap(),
        )),
        class_templates: Some(Arc::new(
            ClassTemplates::load(&write_class_templates(dir, &[STARTER, ICEMAGE])).unwrap(),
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

/// The own class updates of `entity` the tap passed so far: `(class, bar)`.
fn class_updates(tap: &Tap, entity: u64) -> Vec<(i64, Option<Vec<u8>>)> {
    received(tap)
        .iter()
        .filter_map(protocol::parse_own_class_update)
        .filter(|(e, _, _)| *e == entity)
        .map(|(_, class, bar)| (class, bar))
        .collect()
}

/// The ability bar of `entity` in its arrival (`WORLD_PLAYER_FULL_DATA`) the tap passed.
fn arrival_bar(tap: &Tap, entity: u64) -> Vec<u8> {
    let full = received(tap)
        .into_iter()
        .find(|message| {
            message.type_id == wire::WorldPlayerFullData::TYPE_ID
                && message.field(0).and_then(|f| f.value.as_int()) == Some(i128::from(entity))
        })
        .expect("the arrival");
    let stream = full.field(1).unwrap().value.as_bytes().unwrap();
    let blob = protocol::read_zlib_unfinished(stream).unwrap();
    let shown = binfab::parse_entity(&blob).unwrap();
    shown.component(0x194).expect("an ability bar").to_vec()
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
    let entity_b = b.own_entity_id().unwrap();

    // The class page: every price 0; the knight, sold as VisibleOnly without a price, Active
    // with one; the bundle priced 0 as well. Owned classes are not marked in the book.
    a.send_net_event(&store_event("RequestBalanceUpdate", &[]))
        .await
        .unwrap();
    a.send_net_event(&store_event("RequestProductList", &[CLASS_PAGE]))
        .await
        .unwrap();
    let book = blob_of(&nth_event(&tap_a, "HandleProductBookResponse", 1).await);
    assert_eq!(
        book_products(&book),
        [
            (ICEMAGE_PRODUCT.to_owned(), vec![0], Some(0)),
            (KNIGHT_PRODUCT.to_owned(), vec![0], Some(0)),
            (STARTER_PRODUCT.to_owned(), vec![0], Some(0)),
            (BUNDLE_PRODUCT.to_owned(), vec![0], Some(0)),
        ]
    );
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

    // The icemage is not owned yet: switching to it is refused.
    a.switch_class(ICEMAGE).await.unwrap();
    assert!(!own_switches(&events_for(&mut a, 300).await).contains(&Some(ICEMAGE)));

    // Bought: the purchase update, then the grant's class events, OnGrantComplete and the own
    // update with the icemage's bar and fresh ability ids; the watcher learns of it as of any
    // class switch.
    a.send_net_event(&purchase(ICEMAGE_PRODUCT)).await.unwrap();
    let update = blob_of(&nth_event(&tap_a, "HandlePurchaseUpdate", 1).await);
    let doc = binfab::parse_sections(&update);
    let root = doc.root().unwrap();
    assert_eq!(root.str(0), Some(ICEMAGE_PRODUCT));
    let price = root.get(1).unwrap().as_object().unwrap();
    assert_eq!(price.str(0), Some(CURRENCY));
    assert_eq!(price.get(1).unwrap().as_varint(), Some(0));
    assert_eq!(root.str(5).map(str::len), Some(36));
    wait_for_class_updates(&tap_a, entity_a, 1).await;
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
    let (class, bar) = class_updates(&tap_a, entity_a).remove(0);
    assert_eq!(class, ICEMAGE);
    let bar = bar.expect("the icemage's ability bar");
    let ids = bar_ids(&bar);
    assert_eq!(ids.len(), 2);
    for id in &ids {
        assert!(!TEMPLATE_ABILITY_IDS.contains(id), "{ids:?}");
        assert!(
            ![entity_a, entity_b].contains(&u64::try_from(*id).unwrap()),
            "{ids:?}"
        );
    }
    assert!(!bar.windows(8).any(|w| w == TEMPLATE_OWN.to_le_bytes()));
    assert!(bar.windows(8).any(|w| w == entity_a.to_le_bytes()));
    // The grant's frame carries the class events and the own update together.
    let framing = tap_a.framing(Leg::World, Dir::ToClient);
    assert!(
        framing.iter().any(|(_, names)| names.len() == 5
            && names[0] == "WORLD_NET_EVENT"
            && names[4] == "WORLD_ENTITY_UPDATE"),
        "{framing:?}"
    );
    // The client reports the switch once.
    let events = events_for(&mut a, 300).await;
    assert_eq!(own_switches(&events), [Some(ICEMAGE)], "{events:?}");
    // The watcher: the class with the generic profile's ability bar, the one the buyer's arrival
    // showed it (the starter's, with the ids of the buyer's own entity), not the icemage's.
    wait_for_class_updates(&tap_b, entity_a, 1).await;
    let shown_bar = arrival_bar(&tap_b, entity_a);
    assert_ne!(shown_bar, bar);
    assert_eq!(
        class_updates(&tap_b, entity_a),
        [(ICEMAGE, Some(shown_bar))]
    );

    // Bought again: owned already, the purchase update alone.
    a.send_net_event(&purchase(ICEMAGE_PRODUCT)).await.unwrap();
    nth_event(&tap_a, "HandlePurchaseUpdate", 2).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(class_updates(&tap_a, entity_a).len(), 1);

    // Something that is no class: the refusal form.
    a.send_net_event(&purchase(BUNDLE_PRODUCT)).await.unwrap();
    let refused = blob_of(&nth_event(&tap_a, "HandlePurchaseUpdate", 3).await);
    let doc = binfab::parse_sections(&refused);
    let root = doc.root().unwrap();
    assert_eq!(root.str(0), Some(BUNDLE_PRODUCT));
    assert_eq!(root.get(2).unwrap().as_varint(), Some(4));
    assert_eq!(root.str(5), Some(""));

    // The starter switches with its own bar and other fresh ids; the knight, not bought, not.
    a.switch_class(STARTER).await.unwrap();
    wait_for_class_updates(&tap_a, entity_a, 2).await;
    let (class, starter_bar) = class_updates(&tap_a, entity_a).remove(1);
    assert_eq!(class, STARTER);
    let starter_ids = bar_ids(&starter_bar.unwrap());
    assert!(
        starter_ids.iter().all(|id| !ids.contains(id)),
        "{starter_ids:?}"
    );
    a.switch_class(KNIGHT).await.unwrap();
    let events = events_for(&mut a, 300).await;
    assert_eq!(own_switches(&events), [Some(STARTER)], "{events:?}");
    // Nothing answered the balance request.
    assert!(
        events_of(&received(&tap_a))
            .iter()
            .all(|(n, _)| !n.contains("Balance"))
    );

    // A restart keeps what was bought.
    a.close().await;
    b.close().await;
    harness.wait_for_sessions(0).await;
    harness.restart().await;
    let tap_a = Tap::start(&harness, untouched()).await;
    let mut a = login_with(tap_a.as_addr(), client_config(GLYPH_A)).await;
    let entity_a = a.own_entity_id().unwrap();
    a.switch_class(ICEMAGE).await.unwrap();
    wait_for_class_updates(&tap_a, entity_a, 1).await;
    assert_eq!(class_updates(&tap_a, entity_a)[0].0, ICEMAGE);
    a.close().await;
    harness.wait_for_sessions(0).await;
    harness.stop().await;

    let mut store = Store::open(&harness.db_path).unwrap();
    let owned = store
        .profile()
        .owned_classes(AccountId(i64::try_from(account_a).unwrap()))
        .unwrap();
    assert_eq!(owned, ["gunslinger", "icemage"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_class_switch_carries_the_class_abilities_where_a_template_has_them() {
    // No generic profile: every class may be switched to; only the icemage has a template.
    let dir = tempfile::tempdir().unwrap();
    let mut harness = Harness::start_with(Options {
        class_templates: Some(Arc::new(
            ClassTemplates::load(&write_class_templates(dir.path(), &[ICEMAGE])).unwrap(),
        )),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(GLYPH_A, "Zq Switcher").await;
    harness.allow_and_skip(GLYPH_B, "Zq Viewer").await;
    let tap_a = Tap::start(&harness, untouched()).await;
    let mut a = login_with(tap_a.as_addr(), client_config(GLYPH_A)).await;
    let tap_b = Tap::start(&harness, untouched()).await;
    let mut b = login_with(tap_b.as_addr(), client_config(GLYPH_B)).await;
    let entity_a = a.own_entity_id().unwrap();

    // Twice to the icemage (with a class between): each own update has the bar, with fresh ids
    // each time; the viewer gets the class alone, as the entry content (troved's minimal one)
    // shows the others no ability bar.
    for class in [ICEMAGE, 17, ICEMAGE] {
        a.switch_class(class).await.unwrap();
        let events = events_for(&mut a, 300).await;
        assert_eq!(own_switches(&events), [Some(class)], "{events:?}");
    }
    wait_for_class_updates(&tap_a, entity_a, 2).await;
    let own = class_updates(&tap_a, entity_a);
    assert_eq!(
        own.len(),
        2,
        "the solarion has no template: its reply comes alone"
    );
    let first = own[0].1.clone().unwrap();
    let second = own[1].1.clone().unwrap();
    assert_eq!((own[0].0, own[1].0), (ICEMAGE, ICEMAGE));
    let (first_ids, second_ids) = (bar_ids(&first), bar_ids(&second));
    assert_eq!(first_ids.len(), 2);
    assert!(first_ids.iter().all(|id| !second_ids.contains(id)));
    // The viewer: every switch as the class alone, the icemage's too.
    wait_for_record(&tap_b, "three class updates", |_| {
        received(&tap_b)
            .iter()
            .filter(|m| {
                m.type_id == wire::WorldEntityUpdate::TYPE_ID
                    && protocol::parse_own_class_update(m).is_some_and(|(e, _, _)| e == entity_a)
            })
            .count()
            >= 3
    })
    .await;
    let viewed = class_updates(&tap_b, entity_a);
    assert_eq!(viewed, [(ICEMAGE, None), (17, None), (ICEMAGE, None)]);
    let plain: Vec<(u64, i64)> = received(&tap_b)
        .iter()
        .filter_map(protocol::parse_class_update)
        .collect();
    assert_eq!(
        plain,
        [(entity_a, ICEMAGE), (entity_a, 17), (entity_a, ICEMAGE)]
    );
    let events = events_for(&mut b, 200).await;
    assert!(
        events
            .iter()
            .filter(|e| matches!(e, Event::ClassChanged { is_self: false, .. }))
            .count()
            <= 3
    );
    a.close().await;
    b.close().await;
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}
