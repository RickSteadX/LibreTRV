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
//! cubits once (shop step SH7). The Claims window lists a waiting claim of the store's, and its look
//! marks it seen (rewards step RW1).

mod support;

use std::sync::Arc;
use std::time::Duration;

use trove_admin::results::{
    ClaimGranted, ClaimsReport, InventoryReport, MasteryReport, StoreGrantReport, WalletReport,
};
use trove_admin::{
    AccountParams, AccountRef, AdminError, ClaimsGrantParams, ContainerName, CurrencyName,
    InventoryGrantParams, InventoryRemoveParams, MasterySetParams, PrefabPath, Request,
    StoreGrantParams, WalletGrantParams,
};
use trove_client::{Event, NetParam};
use trove_codec::generated::exe_103_457 as wire;
use trove_codec::{Message, RawMessage};
use trove_content::binfab::{self, Value};
use trove_content::tables::{
    Claim, Claims, GemTiers, ItemCatalog, ItemDef, Lockbox, MasteryTable, StoreItem, UnlockRule,
    lockbox_rule,
};
use trove_entity::{Change, ComponentView, EntityView, Obj, ObjectBuilder, UpdateView, Val};
use trove_store::{AccountId, ClaimRow, Store};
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
/// eleven chests in the bag, 0xA6's credits at 0 and their receipt added to 0x2E8, an ad-hoc
/// claim Claimed (f2 2) of the purchase's text and no f10 (rewards step RW3). A second buy is
/// refused for want of credits (1, 1), naming them; the hidden Credit Pouch conveyance in dollars
/// is not found (1, 5); each refusal comes alone, nothing given and the wallet unmoved.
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
    let receipt = view.component(troved::protocol::CLAIMS_COMPONENT).unwrap();
    let receipt = receipt.patch(0, 0).unwrap().entries;
    let [(_, Change::Replace(Val::Obj(element)) | Change::Update(Val::Obj(element)))] =
        &receipt[..]
    else {
        panic!("not one claim added: {receipt:?}");
    };
    let Some(Val::Obj(claim)) = element.get(0, 1) else {
        panic!("no claim in {element:?}");
    };
    let text = Val::List(vec![Val::Str("$Claims_PurchaseDescription".into())]);
    let receipt = (claim.get(0, 2), claim.get(0, 4), claim.get(0, 10));
    assert_eq!(receipt, (Some(&Val::Int(2)), Some(&text), None));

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
/// data/store.yaml's 100 credits, and level 33 reward 33, whose claim gives 1,000 cubits and an
/// item, an admin's change of a player's mastery from 30 to 33 gives its client the new level,
/// then one own update with 0xA6 at 100 credits and 1,000 cubits; from 33 to 34 the level alone.
/// Only reward 31, given whole, leaves a receipt (rewards step RW3), which its class keeps from
/// the window.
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
    // Both pay at once, as every mastery template of the install does (f11).
    let credits = Claim {
        products: vec!["MASTERY_CREDITS_100_31".into()],
        auto: true,
        ..Claim::default()
    };
    let cubits = Claim {
        points: 1_000,
        items: vec![("item/crafting/zq_ore".into(), 1)],
        auto: true,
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
    let account = AccountRef::Id(trove_admin::AccountId(id));
    let listed = Request::ClaimsList(AccountParams { account });
    let listed: ClaimsReport = admin.call_as(&listed).await.unwrap();
    let listed: Vec<_> = listed.claims.iter().map(|claim| &claim.key[..]).collect();
    assert_eq!(listed, ["meta_rewardId_31"]);
}

/// The frame that answers the window's looks, in order: `None` for each `ClaimsSeenCompleted`,
/// the body of each own 0x2E8 update.
async fn seen_answer(player: &mut Player) -> Vec<Option<Vec<u8>>> {
    loop {
        let frame = player
            .world
            .read_frame_messages(Duration::from_secs(5))
            .await;
        let answer: Vec<Option<Vec<u8>>> = frame
            .expect("no seen answer")
            .iter()
            .filter_map(|message| {
                if message.type_id == wire::WorldNetEvent::TYPE_ID {
                    (server_event(message).1 == "ClaimsSeenCompleted").then_some(None)
                } else if message.type_id == wire::WorldEntityUpdate::TYPE_ID {
                    let run = message.field(1).unwrap().value.as_bytes().unwrap();
                    let view = UpdateView::parse(run).unwrap();
                    let claims = view.component(troved::protocol::CLAIMS_COMPONENT)?;
                    Some(Some(claims.body().to_vec()))
                } else {
                    None
                }
            })
            .collect();
        if answer.contains(&None) {
            return answer;
        }
    }
}

const GLYPH_CLAIMS: u64 = 900_000_000_000_729;
const CLAIMS_EMAIL: &str = "zq.claims@example.invalid";

/// Rewards step RW1. A made-up `tome_flux` template, an auto `claimprefab` of 100 flux, and a store
/// row of it, waiting and unseen: at the login the own 0x2E8 lists it under its `seq`, the
/// template's object with the row's base fields and f11 false. Two `ClientSeenAll` in one frame
/// get one frame of two `ClaimsSeenCompleted`, then one delta, `{1: {f1: [{f13: true}, {}]}}` in
/// the hand-written bytes of a two-section claim; a third gets the completion alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_claims_window_lists_a_waiting_claim_and_its_look_marks_it_seen() {
    let (key, id) = ("tome_flux", "0a1b2c3d-4e5f-1a2b-8c3d-4e5f6a7b8c9d");
    let text = Val::List(vec![Val::Str("$Claims_TomeDescription".into())]);
    let flux = Obj::new().with(0, Val::Str("item/crafting/flux".into()));
    let flux = Val::List(vec![Val::Obj(flux.with(1, Val::Int(100)))]);
    let mut template = ObjectBuilder::new("claimprefab").unwrap();
    template.set_in(0, 4, text.clone()).unwrap();
    template.set_in(0, 11, Val::Bool(true)).unwrap();
    template.set_in(1, 0, flux.clone()).unwrap();
    let template = Claim {
        kind: "ClaimPrefab".into(),
        object: template.encode(),
        auto: true,
        ..Claim::default()
    };
    let mut content = Arc::unwrap_or_clone(troved::world::tables::placeholder());
    content.claims = Claims::from_claims([(key.to_owned(), template)]);
    let options = Options {
        world_content: Some(Arc::new(content)),
        ..Options::default()
    };
    let harness = Harness::start_with(options).await;
    let account = harness.allow_and_skip(GLYPH_CLAIMS, "Zq Claims").await;
    let account = AccountId(i64::try_from(account).unwrap());
    let given = 1_790_000_000_000;
    let row = ClaimRow {
        seq: 0,
        id: id.into(),
        template: Some(key.into()),
        adhoc: None,
        state: trove_store::claims::UNCLAIMED,
        seen: false,
        shown: true,
        given_at: given,
        expires_at: None,
    };
    let mut store = Store::open(&harness.db_path).unwrap();
    assert_eq!(store.claims().add(account, &row).unwrap(), 1);
    let mut player = enter(&harness, GLYPH_CLAIMS, CLAIMS_EMAIL, 1).await;

    let blob = player.loaded.field(2).unwrap().value.as_bytes().unwrap();
    let entity = EntityView::parse(blob).unwrap();
    let window = entity
        .component(troved::protocol::CLAIMS_COMPONENT)
        .unwrap();
    let time = Val::Obj(Obj::new().with(0, Val::I64(given)));
    let (id, key) = (Val::Str(id.into()), Val::Str(key.into()));
    let base = [(1, id), (2, Val::Int(0)), (4, text), (9, time), (10, key)];
    let base = base
        .into_iter()
        .chain([(11, Val::Bool(false)), (13, Val::Bool(false))]);
    let mut claim = base.fold(Obj::new(), |claim, (num, value)| claim.with(num, value));
    claim.put(1, 0, flux);
    let element = Obj::new().with(0, Val::Str("claimprefab".into()));
    let element = element.with(1, Val::Obj(claim));
    assert_eq!(
        window.get(0, 0),
        Some(Val::Map(vec![(1, Val::Obj(element))]))
    );

    // The window's looks, two in one frame, then one more.
    let look = wire::WorldNetEvent {
        entity_id: player.entity,
        params: trove_codec::Blob::new("NetEventParams", encode_params(&[])),
        event_name: "ClientSeenAll".into(),
        event_constant: Some(372),
        ..Default::default()
    };
    let look = look.to_raw().encode().unwrap();
    player.world.send_payload(&look.repeat(2)).await.unwrap();
    // Field 0 map `4e`, count 1 `ae 01`, key 1 op 2 `14`, f1 `ae 01`, f13 true `d0 01 02`, END for
    // the claim's two sections and the element, the map's end `08` and the body's END.
    let seen = [
        0x4e, 0xae, 0x01, 0x14, 0xae, 0x01, 0xd0, 0x01, 0x02, 0x1e, 0x1e, 0x1e, 0x08, 0x1e,
    ];
    assert_eq!(
        seen_answer(&mut player).await,
        [None, None, Some(seen.to_vec())]
    );
    player.world.send_payload(&look).await.unwrap();
    assert_eq!(seen_answer(&mut player).await, [None]);
}

const GLYPH_CLAIMER: u64 = 900_000_000_000_730;
const GLYPH_STRANGER: u64 = 900_000_000_000_731;
const CLAIMER_EMAIL: &str = "zq.claimer@example.invalid";

/// The text parameter `text`.
fn text(text: &str) -> Param {
    Param::Text(text.as_bytes().to_vec().into())
}

/// `name` with one text parameter `id`, or none, on the own 0x2E8 (FACT, field 4 372).
fn claim_event(entity: u64, name: &str, id: Option<&str>) -> Vec<u8> {
    let id = id.map(text);
    let event = wire::WorldNetEvent {
        entity_id: entity,
        params: trove_codec::Blob::new("NetEventParams", encode_params(&Vec::from_iter(id))),
        event_name: name.into(),
        event_constant: Some(372),
        ..Default::default()
    };
    event.to_raw().encode().unwrap()
}

/// The next frame that carries the event `name`.
async fn frame_with(player: &mut Player, name: &str) -> Vec<RawMessage> {
    loop {
        let frame = player
            .world
            .read_frame_messages(Duration::from_secs(5))
            .await
            .expect("no answer");
        if frame.iter().any(|message| {
            message.type_id == wire::WorldNetEvent::TYPE_ID && server_event(message).1 == name
        }) {
            return frame;
        }
    }
}

/// A frame's events, each its name and parameters, and own updates, each the components it
/// changes.
type Told = Vec<Result<Vec<u64>, (String, Vec<Param>)>>;

/// A frame's [`Told`].
fn told(frame: &[RawMessage]) -> Told {
    frame
        .iter()
        .filter_map(|message| match message.type_id {
            wire::WorldNetEvent::TYPE_ID => {
                let (_, name, params) = server_event(message);
                Some(Err((name, params)))
            }
            wire::WorldEntityUpdate::TYPE_ID => {
                let run = message.field(1).unwrap().value.as_bytes().unwrap();
                let view = UpdateView::parse(run).unwrap();
                Some(Ok(view
                    .components()
                    .iter()
                    .map(ComponentView::wire)
                    .collect()))
            }
            _ => None,
        })
        .collect()
}

/// The next frame that carries the event `name`: its events and the own updates, each the
/// components it changes.
async fn claim_frame(player: &mut Player, name: &str) -> Told {
    told(&frame_with(player, name).await)
}

/// The claim an own 0x2E8 update `message` changes: its key and its claim's fields.
fn claim_in(message: &RawMessage) -> Option<(u64, Obj)> {
    let run = message.field(1)?.value.as_bytes()?;
    let claims = UpdateView::parse(run).ok()?;
    let claims = claims.component(troved::protocol::CLAIMS_COMPONENT)?;
    let [(key, change)] = &claims.patch(0, 0).unwrap().entries[..] else {
        panic!("not one claim changed");
    };
    let (Change::Replace(Val::Obj(element)) | Change::Update(Val::Obj(element))) = change else {
        panic!("not a claim: {change:?}");
    };
    let Some(Val::Obj(claim)) = element.get(0, 1) else {
        panic!("no claim in {element:?}");
    };
    Some((*key, claim.clone()))
}

/// The claim the own 0x2E8 changes in `player`'s next update of it: its key and its first
/// section's fields.
async fn claim_change(player: &mut Player) -> (u64, Obj) {
    loop {
        let frame = player
            .world
            .read_frame_messages(Duration::from_secs(5))
            .await;
        if let Some(claim) = frame.expect("no claims update").iter().find_map(claim_in) {
            return claim;
        }
    }
}

/// Rewards step RW2. An admin's gift of the made-up `tome_flux` (100 flux) reaches the player in
/// its world as a 0x2E8 add, waiting (f2 0). Its CLAIM gets one frame: the bag's update, the
/// claim's change, f2 2 with f9 and f11, then `ClaimSucceeded`. An ad-hoc gift of an item the game
/// lacks is refused. With the bag full, an ad-hoc gift of one Starglint Piñata gets `ClaimFailed (id, 0)` alone, and so does another account's claim;
/// CLAIM ALL fails it with code 0, and a second press at once gets the empty answer. Nothing
/// else changed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gift_waits_in_the_claims_window_and_its_claim_pays_or_fails() {
    const FLUX: &str = "item/crafting/flux";
    const PINATA: &str = "item/pinata_starbar_notrade";
    const JUNK: &str = "item/equipment/zq_junk";
    let mut template = ObjectBuilder::new("claimprefab").unwrap();
    template.set_in(0, 11, Val::Bool(true)).unwrap();
    let flux = Obj::new()
        .with(0, Val::Str(FLUX.into()))
        .with(1, Val::Int(100));
    template
        .set_in(1, 0, Val::List(vec![Val::Obj(flux)]))
        .unwrap();
    let template = Claim {
        kind: "ClaimPrefab".into(),
        items: vec![(FLUX.into(), 100)],
        object: template.encode(),
        auto: true,
        ..Claim::default()
    };
    let item = |path: &str, category: &str, stackable| ItemDef {
        category: category.into(),
        stackable,
        ..ItemDef::new(path)
    };
    let items = [
        item(FLUX, "Crafting", true),
        item(PINATA, "Items", true),
        item(JUNK, "Items", false),
    ];
    let mut content = Arc::unwrap_or_clone(troved::world::tables::placeholder());
    content = content.with_items(ItemCatalog::from_items(items.to_vec()));
    content.claims = Claims::from_claims([("tome_flux".to_owned(), template)]);
    let options = Options {
        world_content: Some(Arc::new(content)),
        ..Options::default()
    };
    let harness = Harness::start_with(options).await;
    let account = harness.allow_and_skip(GLYPH_CLAIMER, "Zq Claimer").await;
    let stranger = harness.allow_and_skip(GLYPH_STRANGER, "Zq Stranger").await;
    let stranger = AccountId(i64::try_from(stranger).unwrap());
    let theirs = "0a1b2c3d-4e5f-1a2b-8c3d-4e5f6a7b8c9e";
    let mut store = Store::open(&harness.db_path).unwrap();
    let row = ClaimRow {
        seq: 0,
        id: theirs.into(),
        template: Some("tome_flux".into()),
        adhoc: None,
        state: trove_store::claims::UNCLAIMED,
        seen: false,
        shown: true,
        given_at: 1_790_000_000_000,
        expires_at: None,
    };
    store.claims().add(stranger, &row).unwrap();
    let junk = (0..150).map(|slot| trove_store::ItemRow {
        container: trove_world::inventory::ContainerKind::Adventure.index(),
        slot,
        prefab: JUNK.into(),
        count: 1,
        data: None,
    });
    let own = AccountId(i64::try_from(account).unwrap());
    store
        .items()
        .write(own, &junk.collect::<Vec<_>>(), &[])
        .unwrap();
    let mut player = enter(&harness, GLYPH_CLAIMER, CLAIMER_EMAIL, 1).await;
    let mut admin = harness.admin().await;
    let whose = || AccountRef::Id(trove_admin::AccountId(account));
    let gift = |key: Option<&str>, item: Option<&str>| {
        Request::ClaimsGrant(ClaimsGrantParams {
            account: whose(),
            key: key.map(str::to_owned),
            item: item.map(|item| PrefabPath::new(item).unwrap()),
            count: None,
            text: None,
        })
    };
    let given: ClaimGranted = admin.call_as(&gift(Some("tome_flux"), None)).await.unwrap();
    assert!(given.online);
    let (key, claim) = claim_change(&mut player).await;
    assert_eq!(claim.get(0, 2), Some(&Val::Int(0)));
    let Some(Val::Str(id)) = claim.get(0, 1).cloned() else {
        panic!("no id in {claim:?}");
    };

    // Its CLAIM: the currency bag's flux, the claim's change, then the success.
    let claimed = claim_event(player.entity, "ClientClaimed", Some(&id));
    player.world.send_payload(&claimed).await.unwrap();
    let frame = frame_with(&mut player, "ClaimSucceeded").await;
    let succeeded = Err(("ClaimSucceeded".into(), vec![text(&id)]));
    let [Ok(goods), Ok(change), answer] = &told(&frame)[..] else {
        panic!("not goods, a change and an answer: {:?}", told(&frame));
    };
    assert!(goods.contains(&0x120), "{goods:?}");
    assert_eq!(
        (change, answer),
        (&vec![troved::protocol::CLAIMS_COMPONENT], &succeeded)
    );
    let changes: Vec<_> = frame.iter().filter_map(claim_in).collect();
    let [(changed, claim)] = &changes[..] else {
        panic!("not one claim's change: {changes:?}");
    };
    let fields: Vec<_> = (0..4)
        .flat_map(|section| (0..32).map(move |num| (section, num)))
        .filter(|&(section, num)| claim.get(section, num).is_some())
        .collect();
    assert_eq!(
        (*changed, &fields[..]),
        (key, &[(0, 2), (0, 9), (0, 11)][..])
    );
    assert_eq!(claim.get(0, 2), Some(&Val::Int(2)));
    // A changed element's fields read untyped: f11 true is its 1.
    assert_eq!(claim.get(0, 11), Some(&Val::Int(1)));
    let inventory = Request::InventoryList(AccountParams { account: whose() });
    let held: InventoryReport = admin.call_as(&inventory).await.unwrap();
    let flux = held
        .slots
        .iter()
        .find(|slot| slot.prefab.as_deref() == Some(FLUX))
        .map(|slot| slot.count);
    assert_eq!(flux, Some(100));

    // An item the game lacks is not given; a piñata does not fit the full bag; another
    // account's claim is not this one's.
    let typo = admin
        .call_as::<ClaimGranted>(&gift(None, Some("item/no_such_item")))
        .await;
    assert_eq!(typo.unwrap_err().rpc().unwrap().code, AdminError::NOT_FOUND);
    let _: ClaimGranted = admin.call_as(&gift(None, Some(PINATA))).await.unwrap();
    let (pinata_key, claim) = claim_change(&mut player).await;
    assert!(pinata_key > key);
    let Some(Val::Str(pinata)) = claim.get(0, 1).cloned() else {
        panic!("no id in {claim:?}");
    };
    for id in [pinata.as_str(), theirs] {
        let claimed = claim_event(player.entity, "ClientClaimed", Some(id));
        player.world.send_payload(&claimed).await.unwrap();
        let failed = Err(("ClaimFailed".into(), vec![text(id), Param::Int(0)]));
        assert_eq!(claim_frame(&mut player, "ClaimFailed").await, [failed]);
    }
    let all = claim_event(player.entity, "ClientClaimedAll", None);
    player.world.send_payload(&all.repeat(2)).await.unwrap();
    let list = Param::List;
    let failed = vec![
        list(vec![]),
        list(vec![text(&pinata)]),
        list(vec![Param::Int(0)]),
    ];
    let empty = vec![list(vec![]), list(vec![]), list(vec![])];
    for params in [failed, empty] {
        let completed = Err(("ClaimAllCompleted".into(), params));
        assert_eq!(
            claim_frame(&mut player, "ClaimAllCompleted").await,
            [completed]
        );
    }
    let listed: ClaimsReport = admin
        .call_as(&Request::ClaimsList(AccountParams { account: whose() }))
        .await
        .unwrap();
    let states: Vec<_> = listed
        .claims
        .iter()
        .map(|claim| (claim.key.as_str(), claim.state.as_str()))
        .collect();
    assert_eq!(states, [("tome_flux", "claimed"), ("ad-hoc", "unclaimed")]);
    let theirs = store.claims().get(stranger, theirs).unwrap().unwrap();
    assert_eq!(theirs.state, trove_store::claims::UNCLAIMED);
}

const GLYPH_DAYS: u64 = 900_000_000_000_733;
const DAYS_EMAIL: &str = "zq.days@example.invalid";

/// Rewards step RW10, by the client's route. In seven made-up New Player days, day one a
/// `claimpoints` of 1,000 cubits, the window's `NotifyOpenedUI` on the own entity (field 4 424)
/// after the entry gets one own frame: 0xA6 at 1,000 cubits, then 0x350 with the 0x2E8 add.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_new_player_windows_opening_pays_the_first_day() {
    use trove_content::tables::LoginSchedule;
    use troved::world::net_event::{LOGIN_REWARDS_COMPONENT_ID, NOTIFY_OPENED_UI};

    let mut object = ObjectBuilder::new("claimpoints").unwrap();
    object.set_in(0, 11, Val::Bool(true)).unwrap();
    let day = Claim {
        kind: "ClaimPoints".into(),
        points: 1_000,
        object: object.encode(),
        auto: true,
        ..Claim::default()
    };
    let mut content = Arc::unwrap_or_clone(troved::world::tables::placeholder());
    content.claims = Claims::from_claims([("zq_day_1".to_owned(), day)]);
    content.new_player = Some(LoginSchedule {
        enabled: true,
        id: 0,
        days: (1..=7).map(|n| format!("zq_day_{n}")).collect(),
        patron: (1..=7).map(|n| format!("zq_day_patron_{n}")).collect(),
    });
    let harness = Harness::start_with(Options {
        world_content: Some(Arc::new(content)),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(GLYPH_DAYS, "Zq Days").await;
    let mut player = enter(&harness, GLYPH_DAYS, DAYS_EMAIL, 1).await;
    let opened = wire::WorldNetEvent {
        entity_id: player.entity,
        params: trove_codec::Blob::new("NetEventParams", encode_params(&[])),
        event_name: NOTIFY_OPENED_UI.into(),
        event_constant: Some(LOGIN_REWARDS_COMPONENT_ID),
        ..Default::default()
    };
    let opened = opened.to_raw().encode().unwrap();
    player.world.send_payload(&opened).await.unwrap();
    let days = troved::protocol::LOGIN_REWARDS_COMPONENT;
    let frame = loop {
        let frame = player
            .world
            .read_frame_messages(Duration::from_secs(5))
            .await
            .expect("no days told");
        if told(&frame).contains(&Ok(vec![days, troved::protocol::CLAIMS_COMPONENT])) {
            break frame;
        }
    };
    assert_eq!(told(&frame)[0], Ok(vec![STORE_COMPONENT]));
    let run = frame[0].field(1).unwrap().value.as_bytes().unwrap();
    let wallet = UpdateView::parse(run).unwrap();
    let wallet = wallet.component(STORE_COMPONENT).unwrap();
    assert_eq!(wallet.get(0, 1), Some(Val::Int(1_000)));
}
