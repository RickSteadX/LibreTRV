//! Deals, sales and the one-day ally book.

use super::*;

/// The ids of the Deals tab's book in `frame`, and the ids and seconds left of its expirations.
fn deals_told(frame: &[RawMessage]) -> (Vec<String>, Vec<String>, Vec<f32>) {
    use libretrv_content::binfab::{self, Value};

    assert_eq!(
        names(frame),
        ["HandleDealsExpirations", "HandleProductBookResponse"]
    );
    let blobs = frame.iter().map(|message| {
        let event = wire::WorldNetEvent::from_raw(message).unwrap();
        let params = net_event::parse_params(&event.params.bytes).unwrap();
        let [Param::Text(blob)] = params.as_slice() else {
            panic!("{params:?}");
        };
        blob.expose().clone()
    });
    let [expirations, book] = <[Vec<u8>; 2]>::try_from(blobs.collect::<Vec<_>>()).unwrap();
    let (expirations, book) = (
        binfab::parse_sections(&expirations),
        binfab::parse_sections(&book),
    );
    let (expirations, book) = (expirations.root().unwrap(), book.root().unwrap());
    let products = book.items(1).unwrap().iter().filter_map(Value::as_object);
    let ids = expirations
        .items(0)
        .unwrap()
        .iter()
        .filter_map(Value::as_str);
    let seconds = expirations.items(1).unwrap().iter();
    (
        products
            .map(|product| product.str(0).unwrap().to_owned())
            .collect(),
        ids.map(str::to_owned).collect(),
        seconds.map(|left| left.as_f32().unwrap()).collect(),
    )
}

/// Deals count down above zero, and a bought weekly deal leaves the list until the week turns.
#[test]
fn bought_deal_leaves_list() {
    use crate::world::content::{Catalog, PlayerBuilder, PurchaseRefusal, StoreData};
    use crate::world::shop::Bought;
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    use libretrv_store::Currency;

    // Made-up deals that give credits, so that the placeholder's content sells them. They are a
    // pack, a once deal, two daily deals and one deal of each other group with turns. The week's
    // ending is a day after the clock, the flash turn's 95 hours after.
    const STORE: &str = r#"
class_page: {credits: 500, cubits: 5000, order: reversed, src: made up}
boxes: []
products:
  - {tab: DAILY_DEALS, id: ZQ_PACK, gives_credits: 1, credits: 9, src: made up}
  - {tab: DAILY_DEALS, id: ZQ_ONCE, deal: once, gives_credits: 1, credits: 0, src: made up}
  - {tab: DAILY_DEALS, id: ZQ_FLASH, deal: flash, gives_credits: 1, credits: 9, src: made up}
  - {tab: DAILY_DEALS, id: ZQ_DAILY_EVEN, deal: daily, gives_credits: 1, credits: 9, src: made up}
  - {tab: DAILY_DEALS, id: ZQ_DAILY_ODD, deal: daily, gives_credits: 1, credits: 9, src: made up}
  - {tab: DAILY_DEALS, id: ZQ_WEEKLY, deal: weekly, gives_credits: 1, credits: 9, src: made up}
collectables: {tab: STYLE, tables: {}, observed: {}}
new: []
deals:
  weekly: {from: "2030-01-07T11:00:00Z", every: 168, src: made up}
  flash: {key: zqFlash, from: "2030-01-13T10:00:00Z", every: 96, live: 4, src: made up}
  daily: {key: zqDaily, every: 24, live: 4, src: made up}
  progression: zqProgression
  src: made up
"#;
    const CLOCK_MS: i64 = 1_894_532_400_000; // 2030-01-13T11:00:00Z
    const NO_END: f32 = f32::MAX;
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let content = content.with_items(ItemCatalog::from_items(vec![ItemDef::new("item/zq_ore")]));
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let classes = class_page();
    let data = StoreData::parse(STORE).unwrap();
    let content = f.host.registry().content();
    let catalog = Catalog::load(classes, &data, content, &PlayerBuilder::synthetic()).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let start = Instant::now();
    f.host.registry.set_wall_clock(start, CLOCK_MS);
    let alice = f.account("Alice");
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let granted = f
        .store
        .wallets()
        .grant(admin, alice, Currency::Credits, 100);
    granted.unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let hours = |n: u64| start + Duration::from_secs(n * 3600);
    let keys = ["zqDaily", "zqFlash", "zqProgression"];
    let tab = |f: &mut Fixture, at| {
        let (book, ids, seconds) =
            deals_told(&f.host.deals(&mut f.store, SessionId(1), at).unwrap());
        assert_eq!(ids, [&book[..], &keys.map(str::to_owned)].concat());
        assert!(seconds.iter().all(|left| *left > 0.0), "{seconds:?}");
        (book, seconds)
    };

    // The clock's day is the 21,927th from the epoch, an odd one.
    let (book, seconds) = tab(&mut f, start);
    assert_eq!(
        book,
        [
            "ZQ_PACK",
            "ZQ_ONCE",
            "ZQ_FLASH",
            "ZQ_DAILY_ODD",
            "ZQ_WEEKLY"
        ]
    );
    let day = 86_400.0;
    let listed = [NO_END, NO_END, 3.0 * 3600.0, 4.0 * 3600.0, day];
    assert_eq!(
        seconds,
        [&listed[..], &[day, 95.0 * 3600.0, NO_END]].concat()
    );

    let bought = f
        .host
        .buy(&mut f.store, SessionId(1), (b"ZQ_WEEKLY", b"TWC"), start);
    let (_, Bought::Paid { paid, .. }) = bought.unwrap() else {
        panic!("not paid");
    };
    assert_eq!(paid, 9);
    let again = f
        .host
        .buy(&mut f.store, SessionId(1), (b"ZQ_WEEKLY", b"TWC"), start);
    assert_eq!(again.err(), Some(PurchaseRefusal::ProductNotFound));
    let (book, _) = tab(&mut f, start);
    assert_eq!(book, ["ZQ_PACK", "ZQ_ONCE", "ZQ_FLASH", "ZQ_DAILY_ODD"]);

    // At the exact end of the week's and the day's turns, both rolled: the weekly deal is back,
    // and the next day's daily deal is the other.
    let (book, seconds) = tab(&mut f, hours(24));
    assert_eq!(book, ["ZQ_PACK", "ZQ_ONCE", "ZQ_DAILY_EVEN", "ZQ_WEEKLY"]);
    let listed = [NO_END, NO_END, 4.0 * 3600.0, 7.0 * day];
    assert_eq!(
        seconds,
        [&listed[..], &[day, 71.0 * 3600.0, NO_END]].concat()
    );
    // At the exact end of the flash turn: the next one's flash deal, live for its four hours.
    let (book, seconds) = tab(&mut f, hours(95));
    assert_eq!(
        book,
        [
            "ZQ_PACK",
            "ZQ_ONCE",
            "ZQ_FLASH",
            "ZQ_DAILY_ODD",
            "ZQ_WEEKLY"
        ]
    );
    let listed = [NO_END, NO_END, 4.0 * 3600.0, 4.0 * 3600.0, 97.0 * 3600.0];
    assert_eq!(
        seconds,
        [&listed[..], &[day, 96.0 * 3600.0, NO_END]].concat()
    );
}

/// A sale lowers the price shown and paid until it ends.
#[test]
fn sale_lowers_price_until_end() {
    use crate::world::content::{Catalog, PlayerBuilder, StoreData};
    use crate::world::shop::{self, Bought, Request};
    use libretrv_content::binfab::{self, Value};
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    use libretrv_store::Currency;

    const STORE: &str = r#"
class_page: {credits: 500, cubits: 5000, order: reversed, src: made up}
boxes: []
products:
  - {tab: MORE, id: ZQ_SALE, gives_credits: 1, credits: 2500, cubits: 9000, src: made up}
  - {tab: MORE, id: ZQ_LATER, gives_credits: 1, credits: 9, from: "2030-01-13T12:00:00Z", src: made up}
collectables: {tab: STYLE, tables: {}, observed: {}}
new: []
"#;
    const FILE: &str = r#"
sales:
  - {products: [ZQ_SALE], percent: 30, from: "2030-01-13T10:00:00Z", until: "2030-01-13T12:00:00Z", src: made up}
"#;
    const CLOCK_MS: i64 = 1_894_532_400_000; // 2030-01-13T11:00:00Z
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let content = content.with_items(ItemCatalog::from_items(vec![ItemDef::new("item/zq_ore")]));
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let classes = class_page();
    let data = StoreData::parse(STORE).unwrap().with_file(FILE).unwrap();
    let content = f.host.registry().content();
    let catalog = Catalog::load(classes, &data, content, &PlayerBuilder::synthetic()).unwrap();
    let catalog = Arc::new(catalog);
    f.host.set_catalog(Arc::clone(&catalog));
    let start = Instant::now();
    f.host.registry.set_wall_clock(start, CLOCK_MS);
    let alice = f.account("Alice");
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let granted = f
        .store
        .wallets()
        .grant(admin, alice, Currency::Credits, 2500);
    granted.unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.host.think(&mut f.store, start);
    drain(&mut to_alice);
    // The More tab as its player is answered at `at`: each product's id and prices, (currency,
    // amount, on sale).
    let more = |f: &Fixture, at| {
        let list = Request::ProductList {
            category: bytes::Bytes::from_static(b"MORE"),
        };
        let answer = shop::answer(&list, &catalog, 41, alice, f.host.registry.wall_ms(at));
        let event = wire::WorldNetEvent::from_raw(&answer[0]).unwrap();
        let params = net_event::parse_params(&event.params.bytes).unwrap();
        let [Param::Text(book)] = params.as_slice() else {
            panic!("{params:?}");
        };
        let book = binfab::parse_sections(book.expose());
        let products = book.root().unwrap().items(1).unwrap().iter();
        let products = products.filter_map(Value::as_object).map(|product| {
            let prices = product
                .items(9)
                .unwrap()
                .iter()
                .filter_map(Value::as_object);
            let prices = prices.map(|price| {
                let int = |field| price.get(field).and_then(Value::as_zigzag).unwrap();
                (price.str(0).unwrap().to_owned(), int(1), int(2) == 1)
            });
            (
                product.str(0).unwrap().to_owned(),
                prices.collect::<Vec<_>>(),
            )
        });
        products.collect::<Vec<_>>()
    };
    let on_sale = |credits, sale| {
        let prices = vec![
            ("TWC".to_owned(), credits, sale),
            ("TWP".to_owned(), 9000, false),
        ];
        ("ZQ_SALE".to_owned(), prices)
    };

    assert_eq!(more(&f, start), [on_sale(1750, true)]);
    let bought = f
        .host
        .buy(&mut f.store, SessionId(1), (b"ZQ_SALE", b"TWC"), start);
    let (_, Bought::Paid { paid, .. }) = bought.unwrap() else {
        panic!("not paid");
    };
    assert_eq!(paid, 1750);
    // The product gives a credit.
    let wallet = f.store.wallets().get(alice).unwrap();
    assert_eq!(wallet.credits, 2500 - 1750 + 1);
    drain(&mut to_alice);

    let end = start + Duration::from_secs(3600);
    f.host.think(&mut f.store, end);
    let told = names(&drain(&mut to_alice));
    let scheduled = told
        .iter()
        .filter(|name| *name == "HandleMTXScheduledEvent");
    assert_eq!(scheduled.count(), 1, "{told:?}");
    let later = ("ZQ_LATER".to_owned(), vec![("TWC".to_owned(), 9, false)]);
    assert_eq!(more(&f, end), [on_sale(2500, false), later]);
}

/// The install's one-day ally book goes once its offline day has run.
#[test]
fn one_day_ally_book_expires() {
    use crate::protocol::{container_wire, empty_slot};
    use libretrv_content::tables::{DECAY_COMPONENT, ItemCatalog, item_def};
    use libretrv_entity::{Change, ComponentView, Val};
    use libretrv_world::ItemStack;

    const BOOK: &str = "item/consumable/xp_10000_1day_ally_books";
    let Some(root) = std::env::var_os("TRV_INSTALL") else {
        eprintln!("TRV_INSTALL is not set: skipped");
        return;
    };
    let root = std::path::PathBuf::from(root);
    if !root.join("manifest.txt").is_file() {
        eprintln!("no TRV install at {}: skipped", root.display());
        return;
    }
    let install = libretrv_content::Install::open(&root).expect("the install opens");
    let prefab = install.read(&format!("prefabs/{BOOK}.binfab")).unwrap();
    let book = item_def(BOOK, &prefab).unwrap();
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let content = content.with_items(ItemCatalog::from_items(vec![book]));
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let start = Instant::now();
    f.host.registry.set_wall_clock(start, 1_793_793_600_000);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);

    let (starter, stacks) = (f.host.entry.starter_items(), [ItemStack::new(BOOK, 1)]);
    let registry = &mut f.host.registry;
    let before = registry.wall_ms(Instant::now());
    let given = registry.grant_items(&mut f.store, alice, &stacks, &starter);
    let after = registry.wall_ms(Instant::now());
    let given = given.unwrap();
    f.host.route(given.events, None);
    let change = &given.update.changes[0];
    let (wire, at) = (container_wire(change.container), change.slots[0].0 as u64);
    let told = deltas(&drain(&mut to_alice), 41, wire);
    let [body] = told.as_slice() else {
        panic!("{} deltas of the book's container", told.len());
    };
    let view = ComponentView::parse_delta(wire, body).unwrap();
    let entries = view.patch(0, 0).unwrap().entries;
    let [(slot, Change::Update(Val::Obj(filled)))] = entries.as_slice() else {
        panic!("{entries:?}");
    };
    assert_eq!(*slot, at);
    let Some(Val::Prefab { overrides, .. }) = filled.get(0, 0) else {
        panic!("not a prefab reference");
    };
    let decay = overrides.iter().find(|(wire, _)| *wire == DECAY_COMPONENT);
    let decay = ComponentView::parse_delta(DECAY_COMPONENT, &decay.unwrap().1).unwrap();
    let Some(Val::List(statuses)) = decay.get(0, 6) else {
        panic!("no statuses");
    };
    let [Val::Obj(status)] = statuses.as_slice() else {
        panic!("{statuses:?}");
    };
    assert_eq!(status.get(0, 0), Some(&Val::F32(0.0)));
    let Some(Val::I64(stamp)) = status.get(0, 1) else {
        panic!("{status:?}");
    };
    assert!((before..=after).contains(stamp), "{stamp}");
    assert_eq!(status.get(0, 2), Some(&Val::Int(0)));

    let (day, second) = (Duration::from_secs(86_400), Duration::from_secs(1));
    f.host.think(&mut f.store, start + day - second);
    assert!(deltas(&drain(&mut to_alice), 41, wire).is_empty());
    f.host.think(&mut f.store, start + day + second);
    let told = deltas(&drain(&mut to_alice), 41, wire);
    let [body] = told.as_slice() else {
        panic!("{} deltas of the book's container", told.len());
    };
    let view = ComponentView::parse_delta(wire, body).unwrap();
    let emptied = (at, Change::Update(empty_slot()));
    assert_eq!(view.patch(0, 0).unwrap().entries, [emptied]);
}
