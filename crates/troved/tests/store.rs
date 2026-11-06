//! The store's class page end to end (docs/showcase.md P6): trove-client sessions send the store
//! events with `send_net_event`; a tap between them and troved reads what troved answers. The
//! class page is the one troved builds from its class table (docs/refactor.md step 4.1); the
//! harness is also given a synthetic product-book file (support::store), which troved loads and
//! does not answer from. troved serves the harness's synthetic entry here, with every class
//! available: a bought class gets the grant's events and the update of the buyer's own entity, its
//! class rebuilt as after a switch, and the watcher gets the switch's components. What the rebuilt
//! player holds is docs/refactor.md step 3.5's test. An admin's credits reach the player's 0xA6 at
//! once and at its next entry (shop step SH3), and buy a store product (shop step SH4); an admin's
//! grant of a pack gives its class unswitched, its items and its credits (shop step SH5), and so
//! does a named list of the store file (shop step SH14); a class coin gives the class it picks,
//! and nothing of another page (shop step SH6); a mastery level pays its rewards' credits and
//! cubits once (shop step SH7).

mod support;

use std::sync::Arc;
use std::time::Duration;

use trove_admin::results::{InventoryReport, MasteryReport, StoreGrantReport, WalletReport};
use trove_admin::{
    AccountRef, ContainerName, CurrencyName, InventoryGrantParams, InventoryRemoveParams,
    MasterySetParams, PrefabPath, Request, StoreGrantParams, WalletGrantParams,
};
use trove_client::{Event, NetParam};
use trove_codec::generated::exe_103_457 as wire;
use trove_codec::{Message, RawMessage};
use trove_content::binfab::{self, Value};
use trove_content::tables::{
    Claim, Claims, GemTiers, ItemCatalog, ItemDef, Lockbox, MasteryTable, StoreItem, UnlockRule,
    lockbox_rule,
};
use trove_entity::{Change, ComponentView, EntityView, UpdateView, Val};
use trove_store::{AccountId, Store};
use trove_world::lootbox::{LootboxBook, LootboxData};
use troved::protocol::STORE_COMPONENT;
use troved::reading;
use troved::world::content::{PRICE_CURRENCY, ProductBooks, StoreData};
use troved::world::net_event::{Param, encode_params};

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

    // Something that is no class of the page and no product: S1's refusal form, failed (1) for
    // ProductNotFound (5).
    a.send_net_event(&purchase(BUNDLE_PRODUCT)).await.unwrap();
    let refused = blob_of(&nth_event(&tap_a, "HandlePurchaseUpdate", 3).await);
    let doc = binfab::parse_sections(&refused);
    let root = doc.root().unwrap();
    assert_eq!(root.str(0), Some(BUNDLE_PRODUCT));
    assert_eq!(root.get(2).and_then(Value::as_zigzag), Some(1));
    assert_eq!(root.get(3).and_then(Value::as_zigzag), Some(5));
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

const GLYPH_WALLET: u64 = 900_000_000_000_723;
const WALLET_EMAIL: &str = "zq.wallet@example.invalid";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_admins_credits_show_at_once_and_at_the_next_entry() {
    let harness = Harness::start().await;
    let id = harness.allow_and_skip(GLYPH_WALLET, "Zq Wallet").await;
    let mut player = enter(&harness, GLYPH_WALLET, WALLET_EMAIL, 1).await;
    let mut admin = harness.admin().await;
    let grant = |amount| {
        Request::WalletGrant(WalletGrantParams {
            account: AccountRef::Id(trove_admin::AccountId(id)),
            currency: CurrencyName::Credits,
            amount,
        })
    };
    let report: WalletReport = admin.call_as(&grant(500)).await.unwrap();
    assert!(report.online);
    // The own client: an update of its 0xA6, 500 credits in field 2 and no cubits in field 1.
    let wallet = loop {
        let message = player.world.next().await;
        if message.type_id != wire::WorldEntityUpdate::TYPE_ID {
            continue;
        }
        let run = message.field(1).unwrap().value.as_bytes().unwrap().to_vec();
        let view = UpdateView::parse(&run).unwrap();
        if let Some(store) = view.component(STORE_COMPONENT) {
            break (store.get(0, 1), store.get(0, 2));
        }
    };
    assert_eq!(wallet, (Some(Val::Int(0)), Some(Val::Int(500))));
    // Taking back more than it holds is refused.
    assert!(admin.call(&grant(-501)).await.is_err());
    drop(player);
    harness.wait_for_sessions(0).await;

    // The next entry's own entity holds the 500.
    let again = enter(&harness, GLYPH_WALLET, WALLET_EMAIL, 2).await;
    let blob = &again.loaded.field(2).unwrap().value;
    let entity = EntityView::parse(blob.as_bytes().unwrap()).unwrap();
    let store = entity.component(STORE_COMPONENT).unwrap();
    assert_eq!(store.get(0, 2), Some(Val::Int(500)));
}

const GLYPH_BUYER: u64 = 900_000_000_000_724;
/// data/store.yaml's eleven Chaos Chests at 500 credits.
const CHESTS_11: &str = "ITEM_LOOTBOX_CHAOSCHEST_10";
/// The chest they give, made up here, and the table of its tag, which makes it open and so sold.
const CHAOS_CHEST: &str = "item/lootbox/chaoschest_notrade";
const CHEST_TABLE: &str = "
split: {src: ours, common: 86, uncommon: 13, rare: 1}
amounts: {src: ours, material: {common: [1, 1], uncommon: [1, 1], rare: [1, 1]}, other: [1, 1]}
tables: {zq_chest: {src: ours, rows: [{p: 1, item: item/crafting/zq_ore, n: [1, 1]}]}}
";

/// `RequestPurchase(product, currency, -1)`.
fn buy(product: &str, currency: &str) -> trove_client::NetEvent {
    let mut event = store_event("RequestPurchase", &[product, currency]);
    event.params.push(NetParam::Int(-1));
    event
}

/// The status, reason, currency and amount of the `n`th `HandlePurchaseUpdate`, and what else its
/// frame held.
async fn purchase_answer(tap: &Tap, n: usize) -> ((i64, i64, String, i64), Vec<RawMessage>) {
    let blob = blob_of(&nth_event(tap, "HandlePurchaseUpdate", n).await);
    let doc = binfab::parse_sections(&blob);
    let (root, int) = (doc.root().unwrap(), |field| Value::as_zigzag(field?));
    let price = root.get(1).and_then(Value::as_object).unwrap();
    let paid = (price.str(0).unwrap().to_owned(), int(price.get(1)).unwrap());
    let answer = (
        int(root.get(2)).unwrap(),
        int(root.get(3)).unwrap(),
        paid.0,
        paid.1,
    );
    let frames = tap
        .frames()
        .into_iter()
        .filter(|frame| frame.dir == Dir::ToClient);
    let mut frames = frames.filter(|frame| {
        let events = events_of(&frame.messages);
        events
            .iter()
            .any(|(name, _)| name == "HandlePurchaseUpdate")
    });
    let mut frame = frames.nth(n - 1).unwrap().messages;
    frame.remove(0);
    (answer, frame)
}

/// Shop step SH4. A player with 500 credits buys the eleven Chaos Chests: its client gets the
/// purchase update, done (0, 0) with 500 credits paid, and in its frame one own update with the
/// eleven chests in the bag and 0xA6's credits at 0. A second buy is refused for want of credits
/// (1, 1), naming them; the hidden Credit Pouch conveyance in dollars is not found (1, 5); each
/// refusal comes alone, nothing given and the wallet unmoved.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn credits_buy_eleven_chaos_chests_once() {
    let free = UnlockRule {
        kind: lockbox_rule::FREE,
        tiers: (0, 0),
        costs: Vec::new(),
        step: 0,
        patron: 0,
    };
    let lockbox = Lockbox {
        rules: vec![free],
        tiers: ["zq_chest"; 3].map(str::to_owned),
    };
    let chest = ItemDef {
        category: "Items".into(),
        stackable: true,
        lockbox: Some(lockbox),
        ..ItemDef::new(CHAOS_CHEST)
    };
    let ore = ItemDef {
        category: "Crafting".into(),
        ..ItemDef::new("item/crafting/zq_ore")
    };
    let items = ItemCatalog::from_items(vec![chest, ore]);
    let tables = LootboxData::parse(CHEST_TABLE).unwrap();
    let book = LootboxBook::load(&items, &GemTiers::default(), &tables);
    let content = Arc::unwrap_or_clone(troved::world::tables::placeholder());
    let content = content.with_items(items).with_lootboxes(book);
    let harness = Harness::start_with(Options {
        world_content: Some(Arc::new(content)),
        ..Options::default()
    })
    .await;
    let id = harness.allow_and_skip(GLYPH_BUYER, "Zq Buyer").await;
    let grant = Request::WalletGrant(WalletGrantParams {
        account: AccountRef::Id(trove_admin::AccountId(id)),
        currency: CurrencyName::Credits,
        amount: 500,
    });
    let _: WalletReport = harness.admin().await.call_as(&grant).await.unwrap();
    let tap = Tap::start(&harness, untouched()).await;
    let mut player = login_with(tap.as_addr(), client_config(GLYPH_BUYER)).await;
    let own = player.own_entity_id().unwrap();

    player.send_net_event(&buy(CHESTS_11, "TWC")).await.unwrap();
    let (answer, rest) = purchase_answer(&tap, 1).await;
    assert_eq!(answer, (0, 0, "TWC".into(), 500));
    let [update] = &rest[..] else {
        panic!("not one update beside the purchase update: {rest:?}");
    };
    let entity = update.field(0).and_then(|f| f.value.as_int());
    assert_eq!(entity, Some(own.into()));
    let run = update.field(1).unwrap().value.as_bytes().unwrap().to_vec();
    let view = UpdateView::parse(&run).unwrap();
    let bag = view.component(0x196).unwrap().patch(0, 0).unwrap().entries;
    let [(_, Change::Update(Val::Obj(stack)))] = &bag[..] else {
        panic!("not one stack: {bag:?}");
    };
    let Some(Val::Prefab { path, .. }) = stack.get(0, 0) else {
        panic!("not an item: {stack:?}");
    };
    assert_eq!(
        (path.as_str(), stack.get(0, 1)),
        (CHAOS_CHEST, Some(&Val::Int(11)))
    );
    let wallet = view.component(STORE_COMPONENT).unwrap();
    assert_eq!(wallet.get(0, 2), Some(Val::Int(0)));

    player.send_net_event(&buy(CHESTS_11, "TWC")).await.unwrap();
    let refused = ((1, 1, "TWC".into(), 0), Vec::new());
    assert_eq!(purchase_answer(&tap, 2).await, refused);
    let pouch = buy("TRADABLE_CREDITS_250_CONVEYANCE", "USD");
    player.send_net_event(&pouch).await.unwrap();
    let refused = ((1, 5, String::new(), 0), Vec::new());
    assert_eq!(purchase_answer(&tap, 3).await, refused);
}

const GLYPH_PACK: u64 = 900_000_000_000_725;
const PACK_EMAIL: &str = "zq.pack@example.invalid";
/// A made-up pack of no tab, which only an admin grants: the icemage, fifty of a made-up box
/// that opens (so that the store sells it) and 750 credits.
const PACK_STORE: &str = "
boxes: []
products:
  - {home: STARTERPACK, id: ZQ_PACK, grants: {6: IceMage}, items: {item/lootbox/zq_crystal: 50}, gives_credits: 750, src: ours}
collectables: {tab: STYLE, tables: {}, observed: {}}
new: []
";
const CRYSTAL: &str = "item/lootbox/zq_crystal";
const ICEMAGE_HELD: &str = "PLAYERCLASS_ICESAGE";

/// What the own updates of `entity` among `messages` give: the boxes set in the bag, 0xA6's
/// credits, 0x14's active class and owned classes, and whether one names the icemage's product.
#[derive(Debug, Default)]
struct Given {
    boxes: Vec<i64>,
    credits: Option<i64>,
    classes: Option<(i64, Vec<i64>)>,
    held: bool,
}

fn given(messages: &[RawMessage], entity: u64) -> Given {
    let mut given = Given::default();
    let updates = messages
        .iter()
        .filter(|message| message.type_id == wire::WorldEntityUpdate::TYPE_ID)
        .filter(|update| update.field(0).and_then(|f| f.value.as_int()) == Some(entity.into()));
    for update in updates {
        let run = update.field(1).unwrap().value.as_bytes().unwrap().to_vec();
        let view = UpdateView::parse(&run).unwrap();
        let bag = view.component(0x196).and_then(|bag| bag.patch(0, 0));
        for (_, change) in bag.map(|bag| bag.entries).unwrap_or_default() {
            if let Change::Update(Val::Obj(stack)) = change
                && let (Some(Val::Prefab { path, .. }), Some(Val::Int(n))) =
                    (stack.get(0, 0), stack.get(0, 1))
                && path == CRYSTAL
            {
                given.boxes.push(*n);
            }
        }
        if let Some(store) = view.component(STORE_COMPONENT) {
            given.held |= held(store);
            if let Some(Val::Int(credits)) = store.get(0, 2) {
                given.credits = Some(credits);
            }
        }
        if let Some(classes) = view.component(0x14)
            && let (Some(Val::Int(active)), Some(Val::List(owned))) =
                (classes.get(0, 2), classes.get(0, 4))
        {
            let owned = owned.iter().enumerate().filter(|(_, v)| **v == Val::Int(1));
            let owned = owned.map(|(class, _)| i64::try_from(class).unwrap());
            given.classes = Some((active, owned.collect()));
        }
    }
    given
}

/// Whether 0xA6 `store` holds the icemage's product in f8, as once the class is owned: keyed by
/// its id's hash, the entry naming the id.
fn held(store: &ComponentView<'_>) -> bool {
    let key = u64::from(trove_content::trove_hash(ICEMAGE_HELD.as_bytes()));
    let Some(Val::Obj(set)) = store.get(0, 8) else {
        return false;
    };
    let Some(Val::Map(entries)) = set.get(0, 0) else {
        return false;
    };
    let id = Val::Str(ICEMAGE_HELD.into());
    let named = |entry: &Val| matches!(entry, Val::Obj(entry) if entry.get(0, 0) == Some(&id));
    entries
        .iter()
        .any(|(hash, entry)| *hash == key && named(entry))
}

/// A harness whose store is `data`, and whose content holds the made-up box of [`PACK_STORE`],
/// which opens, an item to fill a bag with and an ore.
async fn pack_harness(data: StoreData) -> Harness {
    let free = UnlockRule {
        kind: lockbox_rule::FREE,
        tiers: (0, 0),
        costs: Vec::new(),
        step: 0,
        patron: 0,
    };
    let lockbox = Lockbox {
        rules: vec![free],
        tiers: ["zq_chest"; 3].map(str::to_owned),
    };
    let crystal = ItemDef {
        category: "Items".into(),
        stackable: true,
        lockbox: Some(lockbox),
        ..ItemDef::new(CRYSTAL)
    };
    let filler = ItemDef {
        category: "Items".into(),
        ..ItemDef::new("item/zq_filler")
    };
    let ore = ItemDef {
        category: "Crafting".into(),
        ..ItemDef::new("item/crafting/zq_ore")
    };
    let items = ItemCatalog::from_items(vec![crystal, filler, ore]);
    let tables = LootboxData::parse(CHEST_TABLE).unwrap();
    let book = LootboxBook::load(&items, &GemTiers::default(), &tables);
    let content = Arc::unwrap_or_clone(troved::world::tables::placeholder());
    let content = content.with_items(items).with_lootboxes(book);
    Harness::start_with(Options {
        world_content: Some(Arc::new(content)),
        store_data: Some(Arc::new(data)),
        ..Options::default()
    })
    .await
}

/// Shop step SH5. An admin's `store.grant` of a pack holding the icemage, fifty boxes and 750
/// credits to a player in the hub whose bag is full is refused, and its client gets none of it.
/// With room, the client gets one own update with the fifty boxes in the bag and 0xA6's credits at
/// 750, and one with 0x14 owning the icemage, its active class unchanged and no switch, and 0xA6
/// f8 holding the icemage's product. Granted again to the account in no world, it is stored: the
/// next entry's 0xA6 holds 1,500 credits and the icemage's product.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_admins_pack_owns_its_class_unswitched_with_its_items_and_credits() {
    let harness = pack_harness(StoreData::parse(PACK_STORE).unwrap()).await;
    let id = harness.allow_and_skip(GLYPH_PACK, "Zq Pack").await;
    let tap = Tap::start(&harness, untouched()).await;
    let player = login_with(tap.as_addr(), client_config(GLYPH_PACK)).await;
    let own = player.own_entity_id().unwrap();
    let mut admin = harness.admin().await;
    let account = || AccountRef::Id(trove_admin::AccountId(id));
    let grant = Request::StoreGrant(StoreGrantParams {
        account: account(),
        product: Some("ZQ_PACK".into()),
        entitlement: None,
    });

    // The bag's 150 slots full: twice 75 stacks of 9,999.
    let fill = Request::InventoryGrant(InventoryGrantParams {
        account: account(),
        prefab: PrefabPath::new("item/zq_filler").unwrap(),
        count: 75 * 9_999,
    });
    for _ in 0..2 {
        let _: InventoryReport = admin.call_as(&fill).await.unwrap();
    }
    let mark = received(&tap).len();
    assert!(admin.call(&grant).await.is_err());
    tokio::time::sleep(Duration::from_millis(300)).await;
    let nothing = given(&received(&tap)[mark..], own);
    let nothing = (
        nothing.boxes.is_empty(),
        nothing.credits,
        nothing.classes,
        nothing.held,
    );
    assert_eq!(nothing, (true, None, None, false));

    let room = Request::InventoryRemove(InventoryRemoveParams {
        account: account(),
        container: ContainerName::Bag,
        slot: 0,
        count: None,
    });
    let _: InventoryReport = admin.call_as(&room).await.unwrap();
    let mark = received(&tap).len();
    let report: StoreGrantReport = admin.call_as(&grant).await.unwrap();
    assert!(report.online);
    wait_for_record(&tap, "the pack's updates", |_| {
        let given = given(&received(&tap)[mark..], own);
        !given.boxes.is_empty() && given.classes.is_some()
    })
    .await;
    let now = given(&received(&tap)[mark..], own);
    assert_eq!(
        (&now.boxes[..], now.credits, now.held),
        (&[50][..], Some(750), true)
    );
    let (active, owned) = now.classes.unwrap();
    assert!(
        owned.contains(&ICEMAGE) && active != ICEMAGE,
        "{owned:?} {active}"
    );
    assert_eq!(count_events(&tap, "OnClassChangeComplete"), 0);
    player.close().await;
    harness.wait_for_sessions(0).await;

    let report: StoreGrantReport = admin.call_as(&grant).await.unwrap();
    assert!(!report.online);
    let again = enter(&harness, GLYPH_PACK, PACK_EMAIL, 2).await;
    let blob = &again.loaded.field(2).unwrap().value;
    let entity = EntityView::parse(blob.as_bytes().unwrap()).unwrap();
    let store = entity.component(STORE_COMPONENT).unwrap();
    assert_eq!(store.get(0, 2), Some(Val::Int(1500)));
    assert!(held(store));
}

const GLYPH_LIST: u64 = 900_000_000_000_728;
const LIST_EMAIL: &str = "zq.list@example.invalid";
/// A made-up runtime store file (`world.store`) of one named list: the icemage, fifty of
/// [`PACK_STORE`]'s box and 750 credits.
const LIST_FILE: &str = "
entitlements:
  - {id: ZQ_MAKEGOOD, grants: {6: IceMage}, items: {item/lootbox/zq_crystal: 50}, gives_credits: 750, src: ours}
";

/// Shop step SH14. An admin's `store.grant` of the runtime file's named list to a player in the
/// hub gives it at once: one own update with the fifty boxes in the bag and 0xA6's credits at
/// 750, and 0x14 owning the icemage, its active class unchanged. Granted again to the account in
/// no world, it is stored: the next entry's 0xA6 holds 1,500 credits.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_admins_named_list_of_the_store_file_shows_at_once_and_at_the_next_entry() {
    let data = StoreData::parse(PACK_STORE).unwrap().with_file(LIST_FILE);
    let harness = pack_harness(data.unwrap()).await;
    let id = harness.allow_and_skip(GLYPH_LIST, "Zq List").await;
    let tap = Tap::start(&harness, untouched()).await;
    let player = login_with(tap.as_addr(), client_config(GLYPH_LIST)).await;
    let own = player.own_entity_id().unwrap();
    let mut admin = harness.admin().await;
    let grant = Request::StoreGrant(StoreGrantParams {
        account: AccountRef::Id(trove_admin::AccountId(id)),
        product: None,
        entitlement: Some("ZQ_MAKEGOOD".into()),
    });

    let mark = received(&tap).len();
    let report: StoreGrantReport = admin.call_as(&grant).await.unwrap();
    assert!(report.online);
    wait_for_record(&tap, "the list's updates", |_| {
        let given = given(&received(&tap)[mark..], own);
        !given.boxes.is_empty() && given.classes.is_some()
    })
    .await;
    let now = given(&received(&tap)[mark..], own);
    assert_eq!((&now.boxes[..], now.credits), (&[50][..], Some(750)));
    let (active, owned) = now.classes.unwrap();
    assert!(
        owned.contains(&ICEMAGE) && active != ICEMAGE,
        "{owned:?} {active}"
    );
    player.close().await;
    harness.wait_for_sessions(0).await;

    let report: StoreGrantReport = admin.call_as(&grant).await.unwrap();
    assert!(!report.online);
    let again = enter(&harness, GLYPH_LIST, LIST_EMAIL, 2).await;
    let blob = &again.loaded.field(2).unwrap().value;
    let entity = EntityView::parse(blob.as_bytes().unwrap()).unwrap();
    let store = entity.component(STORE_COMPONENT).unwrap();
    assert_eq!(store.get(0, 2), Some(Val::Int(1500)));
}

const GLYPH_COIN: u64 = 900_000_000_000_726;
/// A made-up class coin: its 0x1FC opens the class page.
const COIN: &str = "item/unlocker/zq_class_coin";
/// A made-up Credit Pouch: its 0x26C gives data/store.yaml's pouch product.
const POUCH: &str = "item/consumable/zq_pouch";

/// `ReceiveItemRPCFromClient (item, "Grant", 254, 0, (string pick)·00)` in the bag, a coin's
/// pick; without one an unlocker's `Grant ()` on 310.
fn pick(item: i64, product: Option<&str>) -> trove_client::NetEvent {
    let mut payload = encode_params(&product.into_iter().map(NetParam::text).collect::<Vec<_>>());
    payload.push(0x00);
    let params = vec![
        NetParam::Int64(item),
        NetParam::text("Grant"),
        NetParam::Int(if product.is_some() { 254 } else { 310 }),
        NetParam::Int64(0),
        NetParam::text(payload),
    ];
    trove_client::NetEvent {
        name: "ReceiveItemRPCFromClient".into(),
        params,
        constant: Some(203),
    }
}

/// The bag slots the own updates of `entity` among `messages` set: each slot and its item's id,
/// `None` once emptied.
fn bag(messages: &[RawMessage], entity: u64) -> Vec<(u64, Option<i64>)> {
    let updates = messages
        .iter()
        .filter(|message| message.type_id == wire::WorldEntityUpdate::TYPE_ID)
        .filter(|update| update.field(0).and_then(|f| f.value.as_int()) == Some(entity.into()));
    let mut slots = Vec::new();
    for update in updates {
        let run = update.field(1).unwrap().value.as_bytes().unwrap().to_vec();
        let view = UpdateView::parse(&run).unwrap();
        let bag = view.component(0x196).and_then(|bag| bag.patch(0, 0));
        for (at, change) in bag.map(|bag| bag.entries).unwrap_or_default() {
            let Change::Update(Val::Obj(slot)) = change else {
                continue;
            };
            match slot.get(0, 0) {
                Some(Val::Prefab { id, .. }) => slots.push((at, Some(*id))),
                Some(Val::Null) => slots.push((at, None)),
                _ => {}
            }
        }
    }
    slots
}

/// The payload of the `n`th item RPC, which `rpc` names, and the frame that carried it.
async fn grant_answer(tap: &Tap, n: usize, rpc: &str) -> (Param, Vec<RawMessage>) {
    let answer = nth_event(tap, "ReceiveItemRPC", n).await;
    let [_, Param::Text(name), _, Param::Text(payload)] = &answer[..] else {
        panic!("{answer:?}");
    };
    assert_eq!(name.expose(), rpc.as_bytes());
    let payload = payload.expose();
    let status = troved::world::net_event::parse_params(&payload[..payload.len() - 1]).unwrap();
    let frames = tap.frames();
    let frames = frames.into_iter().filter(|f| f.dir == Dir::ToClient);
    let frames = frames.filter(|frame| {
        let events = events_of(&frame.messages);
        events.iter().any(|(name, _)| name == "ReceiveItemRPC")
    });
    (status[0].clone(), frames.last().unwrap().messages)
}

/// Shop step SH6. A player holding a made-up class coin, whose 0x1FC opens the class page, picks
/// the Credit Pouch's product with it: `OnGrantComplete (0)` alone, the coin kept and the wallet
/// unmoved (design M2). It picks the icemage: in one frame the class events, `OnGrantComplete (2)`
/// and an own update emptying the coin's slot, and the icemage is its class. Its made-up pouch's
/// use shows the pouch's product, and its `Grant ()` gives 250 credits for the pouch.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_class_coin_gives_the_class_it_picks_and_nothing_of_another_page() {
    let coin = ItemDef {
        category: "Items".into(),
        store_item: Some(StoreItem::Coin("PLAYERCLASS".into())),
        ..ItemDef::new(COIN)
    };
    let pouch = ItemDef {
        category: "Items".into(),
        store_item: Some(StoreItem::Unlocker {
            category: "PATRON".into(),
            product: "TRADABLE_CREDITS_250_CONVEYANCE".into(),
        }),
        ..ItemDef::new(POUCH)
    };
    let content = Arc::unwrap_or_clone(troved::world::tables::placeholder());
    let content = content.with_items(ItemCatalog::from_items(vec![coin, pouch]));
    let harness = Harness::start_with(Options {
        world_content: Some(Arc::new(content)),
        ..Options::default()
    })
    .await;
    let id = harness.allow_and_skip(GLYPH_COIN, "Zq Coin").await;
    let tap = Tap::start(&harness, untouched()).await;
    let mut player = login_with(tap.as_addr(), client_config(GLYPH_COIN)).await;
    let own = player.own_entity_id().unwrap();
    for item in [COIN, POUCH] {
        let grant = Request::InventoryGrant(InventoryGrantParams {
            account: AccountRef::Id(trove_admin::AccountId(id)),
            prefab: PrefabPath::new(item).unwrap(),
            count: 1,
        });
        let _: InventoryReport = harness.admin().await.call_as(&grant).await.unwrap();
    }
    wait_for_record(&tap, "the items", |_| bag(&received(&tap), own).len() == 2).await;
    let [(slot, Some(coin)), (pouch_slot, Some(pouch))] = bag(&received(&tap), own)[..] else {
        panic!("not a coin and a pouch");
    };

    let mark = received(&tap).len();
    let other = pick(coin, Some("TRADABLE_CREDITS_250_CONVEYANCE"));
    player.send_net_event(&other).await.unwrap();
    let (status, frame) = grant_answer(&tap, 1, "OnGrantComplete").await;
    assert_eq!((status, frame.len()), (Param::Uint(0), 1));
    tokio::time::sleep(Duration::from_millis(200)).await;
    let since = &received(&tap)[mark..];
    assert!(bag(since, own).is_empty() && given(since, own).credits.is_none());

    let icemage = pick(coin, Some(ICEMAGE_HELD));
    player.send_net_event(&icemage).await.unwrap();
    let (status, frame) = grant_answer(&tap, 2, "OnGrantComplete").await;
    assert_eq!(status, Param::Uint(2));
    let events = events_of(&frame);
    let names: Vec<&str> = events.iter().map(|(name, _)| name.as_str()).collect();
    let class = [
        "PlayInitSound",
        "OnClassChangeComplete",
        "OnSubclassChangeComplete",
    ];
    assert_eq!(names, [&class[..], &["ReceiveItemRPC"]].concat());
    assert_eq!(events[0].1, [Param::Int(ICEMAGE)]);
    assert_eq!(bag(&frame, own), [(slot, None)]);
    let switched = frame.iter().filter_map(reading::parse_own_class_update);
    let switched: Vec<i64> = switched.map(|(_, class, _)| class).collect();
    assert_eq!(switched, [ICEMAGE]);

    let path = NetParam::text(POUCH);
    let params = vec![NetParam::Int64(pouch), NetParam::Int64(7), path];
    let name = "BeginOrQueueInteraction".into();
    let begin = trove_client::NetEvent {
        name,
        params,
        constant: None,
    };
    player.send_net_event(&begin).await.unwrap();
    let (Param::Text(shown), _) = grant_answer(&tap, 3, "OnProductLoaded").await else {
        panic!("no product");
    };
    let shown = binfab::parse_sections(shown.expose());
    let shown = shown.root().and_then(|product| product.str(0));
    assert_eq!(shown, Some("TRADABLE_CREDITS_250_CONVEYANCE"));
    player.send_net_event(&pick(pouch, None)).await.unwrap();
    let (status, frame) = grant_answer(&tap, 4, "OnGrantComplete").await;
    let credits = given(&frame, own).credits;
    assert_eq!((status, credits), (Param::Uint(2), Some(250)));
    assert_eq!(bag(&frame, own), [(pouch_slot, None)]);
}

const GLYPH_MASTERY: u64 = 900_000_000_000_727;

/// The 0x1C4 level and the 0xA6 cubits and credits of each own update of `entity` among
/// `messages` that holds either.
fn mastery_and_wallet(
    messages: &[RawMessage],
    entity: u64,
) -> Vec<(Option<Val>, Option<[Val; 2]>)> {
    let updates = messages
        .iter()
        .filter(|message| message.type_id == wire::WorldEntityUpdate::TYPE_ID)
        .filter(|update| update.field(0).and_then(|f| f.value.as_int()) == Some(entity.into()));
    let shown = updates.filter_map(|update| {
        let view = UpdateView::parse(update.field(1)?.value.as_bytes()?).ok()?;
        let level = view.component(0x1c4).and_then(|mastery| mastery.get(0, 1));
        let wallet = view.component(STORE_COMPONENT);
        let wallet = wallet.and_then(|store| Some([store.get(0, 1)?, store.get(0, 2)?]));
        (level.is_some() || wallet.is_some()).then_some((level, wallet))
    });
    shown.collect()
}

/// Shop step SH7. In a made-up mastery track whose level 31 names reward 31, whose claim conveys
/// data/store.yaml's 100 credits, and level 33 reward 33, whose claim gives 1,000 cubits, an
/// admin's change of a player's mastery from 30 to 33 gives its client the new level, then one own
/// update with 0xA6 at 100 credits and 1,000 cubits; from 33 to 34 the level alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mastery_levels_pay_their_rewards_credits_and_cubits() {
    let mut level_rewards = vec![Vec::new(); 35];
    (level_rewards[31], level_rewards[33]) = (vec![31], vec![33]);
    let deltas = vec![10; 35];
    let mastery = MasteryTable {
        deltas,
        level_rewards,
        ..MasteryTable::default()
    };
    let credits = Claim {
        products: vec!["MASTERY_CREDITS_100_31".into()],
        ..Claim::default()
    };
    let cubits = Claim {
        points: 1_000,
        ..Claim::default()
    };
    let claims = [("meta_rewardId_31", credits), ("meta_rewardId_33", cubits)];
    let content = Arc::unwrap_or_clone(troved::world::tables::placeholder());
    let items = ItemCatalog::from_items(vec![ItemDef::new("item/crafting/zq_ore")]);
    let mut content = content.with_items(items).with_mastery(mastery);
    content.claims = Claims::from_claims(claims.map(|(key, claim)| (key.to_owned(), claim)));
    let harness = Harness::start_with(Options {
        world_content: Some(Arc::new(content)),
        ..Options::default()
    })
    .await;
    let id = harness.allow_and_skip(GLYPH_MASTERY, "Zq Mastery").await;
    let mut admin = harness.admin().await;
    let set = |level| {
        let account = AccountRef::Id(trove_admin::AccountId(id));
        Request::MasterySet(MasterySetParams { account, level })
    };
    let _: MasteryReport = admin.call_as(&set(30)).await.unwrap();
    let tap = Tap::start(&harness, untouched()).await;
    let player = login_with(tap.as_addr(), client_config(GLYPH_MASTERY)).await;
    let own = player.own_entity_id().unwrap();

    for (level, paid) in [(33, Some([Val::Int(1_000), Val::Int(100)])), (34, None)] {
        let mark = received(&tap).len();
        let _: MasteryReport = admin.call_as(&set(level)).await.unwrap();
        wait_for_record(&tap, "the level's update", |_| {
            !mastery_and_wallet(&received(&tap)[mark..], own).is_empty()
        })
        .await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let level = (Some(Val::Int(i64::from(level))), None);
        let told = std::iter::once(level).chain(paid.map(|paid| (None, Some(paid))));
        let told: Vec<_> = told.collect();
        assert_eq!(mastery_and_wallet(&received(&tap)[mark..], own), told);
    }
}
