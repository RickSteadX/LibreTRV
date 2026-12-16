//! The store and the NPC stores through the world host: a merchant standing over its prefab, its
//! catalog the override the entry cut gave it; a class bought paying its badge.

use super::*;
use crate::world::content::{
    Catalog, Cost, GRANT_AUCTION_SLOT, GRANT_EXPANSION, GRANT_ITEM, GRANT_ITEM_LIMIT_EXPANSION,
    GRANT_PLAYER_CLASS, GRANT_RECIPE, PlayerBuilder, PurchaseRefusal, StoreData,
    granted_collectable,
};
use libretrv_content::tables::{ItemCatalog, ItemDef};
use libretrv_entity::{Body, Obj, Val};
use libretrv_world::inventory::ContainerKind;

const FLUX: &str = "item/crafting/flux";
const LURE: &str = "item/fishing/lure";
const SAM: &str = "npc/merchant_hubpirate";
const SAM_ID: u64 = 900_003;

/// Saltwater Sam over his prefab, his store and behaviour host the overrides `trvcap world-entry
/// --services-from` cut into the November hub: one catalog, the Lure for 40 Flux, plain and
/// unlimited, as the October hub's sixth offer (OBSERVED), and a running behaviour, with
/// `behaviour`.
fn sam_spawn(behaviour: bool) -> wire::WorldSpawnEntity {
    let none = Obj::new()
        .with(0, Val::Str("none".into()))
        .with(1, Val::Obj(Obj::new()));
    let lure = Obj::new()
        .with(0, Val::Str(LURE.into()))
        .with(1, Val::Int(1))
        .with(2, Val::Str(FLUX.into()))
        .with(3, Val::Int(40))
        .with(17, Val::Obj(none));
    let catalog = Obj::new()
        .with(0, Val::List(vec![Val::Obj(lure)]))
        .with(4, Val::Int(-1));
    let mut store = Body::new(0x218).unwrap();
    store
        .set_in(1, 0, Val::List(vec![Val::Obj(catalog)]))
        .unwrap();
    let mut host = Body::new(0xde).unwrap();
    host.set(1, Val::Int(43)).unwrap();
    let mut overrides = Vec::new();
    let hosts = behaviour.then_some(host);
    for body in std::iter::once(store).chain(hosts) {
        let (wire, body) = (body.wire(), body.encode());
        libretrv_codec::wire::put_varint(&mut overrides, wire);
        libretrv_codec::wire::put_varint(&mut overrides, body.len() as u64);
        overrides.extend_from_slice(&body);
    }
    wire::WorldSpawnEntity {
        entity_id: Some(SAM_ID),
        entity: overrides.into(),
        asset_path: Some(SAM.into()),
        ..wire::WorldSpawnEntity::default()
    }
}

/// Saltwater Sam of the hub, a data/merchants.yaml row, sells from his spawn's override: his
/// interaction stands, and the Lure takes 40 Flux and comes in one frame, its answer last. Over
/// his prefab without a running behaviour his window would end the client's game, so he is not
/// served there.
#[test]
fn saltwater_sam_sells_a_lure_for_flux() {
    let still = HubEntry::synthetic(None)
        .unwrap()
        .with_spawn(sam_spawn(false));
    let still =
        Fixture::start_with_content(None, Arc::new(still), None, FIRST_ID, tables::placeholder());
    let mut still = still;
    let bob = still.account("Bob");
    let (mut to_bob, _) = still.join(1, bob, 41);
    drain(&mut to_bob);
    let subject = i64::try_from(SAM_ID).unwrap();
    (still.host).world_interaction(&mut still.store, SessionId(1), subject, 3);
    assert_eq!(drain(&mut to_bob), [protocol::cancel_interaction(41, 3)]);

    let entry = HubEntry::synthetic(None)
        .unwrap()
        .with_spawn(sam_spawn(true));
    let flux = ItemDef {
        category: "Crafting".into(),
        stackable: true,
        ..ItemDef::new(FLUX)
    };
    let lure = ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(LURE)
    };
    let items = ItemCatalog::from_items(vec![flux, lure]);
    let content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    let mut f =
        Fixture::start_with_content(None, Arc::new(entry), None, FIRST_ID, Arc::new(content));
    let alice = f.account("Alice");
    let held = libretrv_store::ItemRow {
        container: ContainerKind::Currency.index(),
        slot: 0,
        prefab: FLUX.into(),
        count: 100,
        data: None,
    };
    f.store.items().write(alice, &[held], &[]).unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);

    (f.host).world_interaction(&mut f.store, SessionId(1), subject, 7);
    assert!(drain(&mut to_alice).is_empty(), "Sam's interaction stands");
    f.host.purchase(&mut f.store, SessionId(1), 0, 0);
    let frames = drain_frames(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("{} frames", frames.len());
    };
    assert_eq!(
        frame.first(),
        Some(&protocol::purchase_completed_official(41, 0))
    );
    let inventory = f.host.registry().inventory(SessionId(1)).unwrap();
    let held = (
        inventory.crafting_count(FLUX),
        inventory.crafting_count(LURE),
    );
    assert_eq!(held, (60, 1));
}

/// The Vanguardian bought on the store's class page in the hub pays its badge, whose tier is met
/// by the class's entitlement, at the next think, not at the next join.
#[test]
fn a_class_bought_in_a_world_pays_the_vanguardian_badge_at_once() {
    use crate::world::content::testing::{built, entry};
    use crate::world::content::{Catalog, PlayerBuilder, StoreData};
    use libretrv_content::tables::{BadgeGroup, BadgeTable, BadgeTier, Claim, Claims, Goal};
    use libretrv_store::Currency;

    const GROUP: &str = "hero_unlocked_badge";
    // A tier of no counter, met while the account owns the Vanguardian, paying 25 cubits.
    let mut points = libretrv_entity::ObjectBuilder::new("claimpoints").unwrap();
    points.set_in(0, 11, Val::Bool(true)).unwrap();
    let claim = Claim {
        kind: "claimpoints".into(),
        object: points.encode(),
        auto: true,
        points: 25,
        ..Claim::default()
    };
    let tier = BadgeTier {
        rank: 0,
        rewards: vec!["cubits_25".into()],
        class: "entitlementunlocked".into(),
        goal: Goal::Entitlement {
            name: "PLAYERCLASS_CRIMEFIGHTER".into(),
        },
    };
    let groups = vec![BadgeGroup {
        id: GROUP.into(),
        tiers: vec![tier],
    }];
    let ids = [("cubits_25".to_owned(), "badge_cubits_25".to_owned())];
    let badges = BadgeTable::from_parts(groups, ids, []);
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    content.claims = Claims::from_claims([("badge_cubits_25".to_owned(), claim)]);
    content.badges = badges;
    // Knights and Vanguardians; a new player owns the knight alone.
    let hub = Arc::new(entry::hub(built::builder_of(&[0, 15]), Some(0)));
    let mut f = Fixture::start_with_content(None, hub, Some(0), 900_000, Arc::new(content));
    let (data, world) = (StoreData::builtin(), f.host.registry().content());
    let catalog = Catalog::load(class_page(), data, world, &PlayerBuilder::synthetic()).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let alice = f.account("Alice");
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let given = f
        .store
        .wallets()
        .grant(admin, alice, Currency::Credits, 500);
    given.unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    let start = Instant::now();
    f.host.think(&mut f.store, start);
    drain(&mut to_alice);

    let id = (b"PLAYERCLASS_CRIMEFIGHTER".as_slice(), b"TWC".as_slice());
    let bought = f.host.buy_class(&mut f.store, SessionId(1), id);
    assert!(matches!(bought, Ok(Some(_))), "not bought");
    f.host
        .think(&mut f.store, start + Duration::from_millis(50));
    let told = drain(&mut to_alice).into_iter();
    let events = told.filter_map(|m| wire::WorldNetEvent::from_raw(&m).ok());
    let badges = events.filter(|event| event.event_name == "OnCompletedBadge");
    assert_eq!(badges.count(), 1);
    assert_eq!(f.store.wallets().get(alice).unwrap().cubits, 25);
}

/// The free class coin deal, bought as na's new account bought it: its answer's frame holds the
/// deal's key pending in 0xA6 f12 and not in f8, and the next frame moves it to f8 and empties
/// f12.
#[test]
fn the_free_class_coin_deal_passes_its_pending_stage_as_na() {
    use crate::world::content::{Catalog, PlayerBuilder, StoreData};
    use crate::world::shop::{self, Bought};
    use libretrv_content::tables::StoreItem;
    use libretrv_entity::UpdateView;

    const DEAL: &str = "DEAL_FREE_CLASS_COIN";
    const COIN: &str = "item/unlocker/class_notrade_nodecon";
    let coin = ItemDef {
        category: "Items".into(),
        store_item: Some(StoreItem::Coin("PLAYERCLASS".into())),
        ..ItemDef::new(COIN)
    };
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let content = content.with_items(ItemCatalog::from_items(vec![coin]));
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let players = PlayerBuilder::synthetic();
    let content = f.host.registry().content();
    let catalog = Catalog::load(class_page(), StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);

    let deal = (DEAL.as_bytes(), &b"TWC"[..]);
    let (_, bought) = (f.host)
        .buy(&mut f.store, SessionId(1), deal, Instant::now())
        .unwrap();
    assert!(matches!(bought, Bought::Paid { paid: 0, .. }));
    let frames = shop::purchase_frames(41, DEAL.as_bytes(), b"TWC", &bought);
    // The ids each 0xA6 entitlement set of `frame`'s own updates holds, f8's and f12's, each by
    // the key the client finds it by.
    let key = protocol::entitlement_key(DEAL);
    let sets = |frame: &[RawMessage]| {
        let mut held = BTreeMap::<u64, Vec<bool>>::new();
        for message in frame {
            let run = message.field(1).and_then(|field| field.value.as_bytes());
            let view = run.and_then(|run| UpdateView::parse(run).ok());
            let store = view
                .as_ref()
                .and_then(|v| v.component(protocol::STORE_COMPONENT));
            for num in [8, protocol::PENDING_ENTITLEMENTS_FIELD] {
                let set = store.and_then(|store| store.get(0, num));
                let Some(Val::Obj(set)) = set else {
                    continue;
                };
                let Some(Val::Map(entries)) = set.get(0, 0) else {
                    panic!("f{num} holds no map");
                };
                let named = |entry: &Val| matches!(entry, Val::Obj(entry) if entry.get(0, 0) == Some(&Val::Str(DEAL.into())));
                let holds = entries.iter().any(|(at, entry)| *at == key && named(entry));
                held.entry(num).or_default().push(holds);
            }
        }
        held
    };
    let [answer, settled] = &frames[..] else {
        panic!("{} frames", frames.len());
    };
    assert_eq!(names(answer)[0], "HandlePurchaseUpdate");
    // Pending: in f12 alone.
    assert_eq!(sets(answer), BTreeMap::from([(12, vec![true])]));
    // Then owned: in f8, f12 emptied.
    assert_eq!(
        sets(settled),
        BTreeMap::from([(8, vec![true]), (12, vec![false])])
    );
    // The account holds it: the entry's f8 names it.
    let held = f.store.wallets().entitlements(alice).unwrap();
    assert!(held.contains(DEAL));
}

/// A product of a bound item whose tradable copy trvd sells is offered for trade: its book lists
/// the copy as its tradable grant (f15) and, with a cubit price, f21; bought as `<id>_TRADABLE`
/// it gives the copy, bought as itself the bound item.
#[test]
fn a_tradable_product_gives_the_tradable_item() {
    use crate::world::content::{Catalog, PlayerBuilder, StoreData};
    use libretrv_content::binfab::{self, Value};
    use libretrv_content::tables::{Recipe, RecipeBook, RecipeItem, recipe_item_type};
    use libretrv_store::Currency;

    const BOUND: &str = "item/zq_key_notrade";
    const COPY: &str = "item/zq_key";
    const STORE: &str = "
class_page: {credits: 500, cubits: 5000, order: reversed, src: made up}
boxes: []
products:
  - {tab: MORE, id: ZQ_KEY, items: {item/zq_key_notrade: 1}, credits: 100, cubits: 1000, src: ours}
collectables: {tab: STYLE, tables: {}, observed: {}}
new: []
";
    let key = |path: &str, tradable: bool| ItemDef {
        category: "Items".into(),
        stackable: true,
        tradable,
        ..ItemDef::new(path)
    };
    // A recipe takes either key, so that trvd sells both.
    let input = |path: &str| RecipeItem {
        prefab: path.into(),
        count: 1,
        kind: recipe_item_type::PREFAB,
        ..RecipeItem::default()
    };
    let recipe = Recipe {
        id: "recipe_zq_lock".into(),
        inputs: vec![input(BOUND), input(COPY)],
        ..Recipe::default()
    };
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    content = content.with_items(ItemCatalog::from_items(vec![
        key(BOUND, false),
        key(COPY, true),
    ]));
    content.recipes = RecipeBook::from_recipes([recipe]);
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let (data, players) = (StoreData::parse(STORE).unwrap(), PlayerBuilder::synthetic());
    let catalog = Catalog::load(class_page(), &data, f.host.registry().content(), &players);
    let catalog = Arc::new(catalog.unwrap());
    f.host.set_catalog(Arc::clone(&catalog));
    let alice = f.account("Alice");
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let given = f
        .store
        .wallets()
        .grant(admin, alice, Currency::Credits, 200);
    given.unwrap();
    f.join(1, alice, 41);

    // The book offers it for trade.
    let book = catalog.book(b"MORE", alice, 0);
    let doc = binfab::parse_sections(&book);
    let products = doc.root().unwrap().items(1).unwrap();
    let product = products.iter().filter_map(Value::as_object);
    let product = product
        .into_iter()
        .find(|p| p.str(0) == Some("ZQ_KEY"))
        .unwrap();
    let tradable = product.items(15).unwrap();
    let copy = tradable[0].as_object().unwrap();
    assert_eq!((tradable.len(), copy.str(1)), (1, Some(COPY)));
    assert_eq!(product.get(21).and_then(Value::as_zigzag), Some(1));

    // For trade, the copy; for itself, the bound key; each for 100 credits.
    let held = |f: &Fixture, path| {
        f.host
            .registry()
            .inventory(SessionId(1))
            .unwrap()
            .count_of(path)
    };
    let buy = |f: &mut Fixture, id: &[u8]| {
        let bought = f
            .host
            .buy(&mut f.store, SessionId(1), (id, b"TWC"), Instant::now());
        assert!(bought.is_ok(), "{bought:?}");
    };
    buy(&mut f, b"ZQ_KEY_TRADABLE");
    assert_eq!((held(&f, COPY), held(&f, BOUND)), (1, 0));
    buy(&mut f, b"ZQ_KEY");
    assert_eq!((held(&f, COPY), held(&f, BOUND)), (1, 1));
    assert_eq!(f.store.wallets().get(alice).unwrap().credits, 0);
}

/// A locked listing slot's buy button buys the UNLOCKS book's `MARKETPLACE_SLOT` (FACT, the
/// window's lookup): its AuctionSlot grant opens one more slot, told at once in the own 0x290 f0
/// and kept for the next entry, where a listing in it was refused before.
#[test]
fn a_bought_slot_opens_one_more_listing() {
    use crate::world::content::{Catalog, PlayerBuilder, StoreData};
    use crate::world::net_event::AddListing;
    use libretrv_entity::ComponentView;
    use libretrv_store::Currency;
    use libretrv_world::market::{BOUGHT_SLOTS_KEY, MarketRefusal};

    const STONE: &str = "item/zq_stone";
    let item = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let items = ItemCatalog::from_items(vec![item(STONE, "Items"), item(FLUX, "Crafting")]);
    let mut content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    content.auction.currencies = vec![FLUX.to_owned()];
    content.mastery = libretrv_content::tables::MasteryTable {
        deltas: vec![10; 21],
        level_rewards: vec![Vec::new(); 21],
        ..Default::default()
    };
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let (data, players) = (StoreData::builtin(), PlayerBuilder::synthetic());
    let catalog = Catalog::load(class_page(), data, f.host.registry().content(), &players);
    f.host.set_catalog(Arc::new(catalog.unwrap()));
    let alice = f.account("Alice");
    master(&mut f, alice, 20);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let given = f
        .store
        .wallets()
        .grant(admin, alice, Currency::Credits, 200);
    given.unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    for stack in [ItemStack::new(STONE, 2), ItemStack::new(FLUX, 100)] {
        let granted = (f.host).grant_items(
            &mut f.store,
            Actor::server(),
            "inventory.grant",
            alice,
            &[stack],
            "test",
        );
        granted.unwrap();
    }
    drain(&mut to_alice);
    let list_in = |f: &mut Fixture, slot: i64| {
        let (kind, at) = {
            let inventory = f.host.registry().inventory(SessionId(1)).unwrap();
            let mut found = inventory.items().filter(|(_, _, s)| s.item.prefab == STONE);
            let (kind, at, _) = found.next().unwrap();
            (kind, at)
        };
        let asked = AddListing {
            request: 5,
            slot,
            container: i64::from(kind.index()),
            item_slot: i64::try_from(at).unwrap(),
            count: 1,
            currency: FLUX.to_owned(),
            price: 1_000,
        };
        (f.host).add_listing(&mut f.store, SessionId(1), &asked, Instant::now())
    };
    // The unlocked slots (f7 false) of each own 0x290 f0 in `told`.
    let unlocked = |told: &[RawMessage]| -> Vec<usize> {
        let bodies = told
            .iter()
            .filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID)
            .flat_map(update_components)
            .filter(|(wire, _)| *wire == 0x290);
        let count = |(_, body): (u64, Vec<u8>)| {
            let view = ComponentView::parse_delta(0x290, &body).ok()?;
            let Some(Val::List(slots)) = view.get(0, 0) else {
                return None;
            };
            let open =
                |slot: &&Val| matches!(slot, Val::Obj(s) if s.get(0, 7) == Some(&Val::Bool(false)));
            Some(slots.iter().filter(open).count())
        };
        bodies.filter_map(count).collect()
    };

    // One slot, the files' free one: slot 1 is locked.
    assert_eq!(list_in(&mut f, 1), Err(MarketRefusal::BadSlot));
    drain(&mut to_alice);
    let slot = (b"MARKETPLACE_SLOT".as_slice(), b"TWC".as_slice());
    let bought = f.host.buy(&mut f.store, SessionId(1), slot, Instant::now());
    assert!(bought.is_ok(), "{bought:?}");
    assert_eq!(unlocked(&drain(&mut to_alice)), [2]);
    assert_eq!(f.store.wallets().get(alice).unwrap().credits, 0);
    list_in(&mut f, 1).unwrap();
    drain(&mut to_alice);
    // The next entry unlocks two.
    f.host.leave(&mut f.store, SessionId(1));
    let (_, direct) = f.join(2, alice, 42);
    assert_eq!(unlocked(&direct), [2]);
    let kept: u32 = f.host.stored_extra(&mut f.store, alice, BOUGHT_SLOTS_KEY);
    assert_eq!(kept, 1);
}

/// The store sells what the install holds, built or not (the owner, 2026-12-05): a product of an
/// item trvd runs no use of yet is listed and buying it puts the item in the bag; a pack the
/// official books list on its tab and on Deals is in both books, with its row's home in each; a
/// product of an item the install lacks is left out.
#[test]
fn the_store_sells_an_item_trvd_runs_no_use_of() {
    use crate::world::content::{Catalog, PlayerBuilder, StoreData, item_refusal};
    use libretrv_content::binfab::{self, Value};
    use libretrv_store::Currency;

    const EGG: &str = "item/zq_silver_egg";
    const STORE: &str = "
class_page: {credits: 500, cubits: 5000, order: reversed, src: made up}
boxes: []
products:
  - {tab: MORE, id: ZQ_EGG, items: {item/zq_silver_egg: 1}, credits: 100, src: ours}
  - {tab: MORE, home: MORE, id: ZQ_PACK, items: {item/zq_silver_egg: 3}, credits: 50, pack: true, also: [DAILY_DEALS], src: ours}
  - {tab: MORE, id: ZQ_GONE, items: {item/zq_gone: 1}, credits: 10, src: ours}
collectables: {tab: STYLE, tables: {}, observed: {}}
new: []
";
    let egg = ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(EGG)
    };
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let content = content.with_items(ItemCatalog::from_items(vec![egg]));
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let (data, players) = (StoreData::parse(STORE).unwrap(), PlayerBuilder::synthetic());
    let content = f.host.registry().content();
    // No box, recipe or upgrade takes the egg: trvd runs no use of it.
    assert!(item_refusal(content, &players)(EGG).is_some());
    let catalog = Catalog::load(class_page(), &data, content, &players);
    let catalog = Arc::new(catalog.unwrap());
    f.host.set_catalog(Arc::clone(&catalog));
    let alice = f.account("Alice");
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let given = f
        .store
        .wallets()
        .grant(admin, alice, Currency::Credits, 150);
    given.unwrap();
    f.join(1, alice, 41);

    let book = |tab: &[u8]| {
        let book = catalog.book(tab, alice, 0);
        let doc = binfab::parse_sections(&book);
        let products = doc.root().unwrap().items(1).unwrap();
        let products = products.iter().filter_map(Value::as_object);
        let homes = products.map(|p| (p.str(0).unwrap().to_owned(), p.str(20).map(str::to_owned)));
        homes.collect::<BTreeMap<_, _>>()
    };
    let more = book(b"MORE");
    assert_eq!(more.keys().collect::<Vec<_>>(), ["ZQ_EGG", "ZQ_PACK"]);
    assert_eq!(book(b"DAILY_DEALS")["ZQ_PACK"].as_deref(), Some("MORE"));
    assert!(catalog.product("ZQ_GONE").is_none());

    for id in [&b"ZQ_EGG"[..], b"ZQ_PACK"] {
        let bought = f
            .host
            .buy(&mut f.store, SessionId(1), (id, b"TWC"), Instant::now());
        assert!(bought.is_ok(), "{bought:?}");
    }
    let bag = f.host.registry().inventory(SessionId(1)).unwrap();
    assert_eq!(bag.count_of(EGG), 4);
    assert_eq!(f.store.wallets().get(alice).unwrap().credits, 0);
}

/// A progression purchase of data/store.yaml pays in the currency the buyer names and gives what
/// it names: an emblem bought for cubits joins the account's emblems, and an Inventory Expander
/// bought for credits, used from the bag, grows a new account's bags by a row, as the bag window's
/// own expansion does, and is used up.
#[test]
fn a_progression_purchase_pays_in_either_currency_and_gives_what_it_names() {
    use crate::world::content::{
        COLLECTION_KINDS, Catalog, EMBLEM_KIND, Equippable, PlayerBuilder, StoreData,
    };
    use libretrv_content::tables::StoreItem;
    use libretrv_entity::ComponentView;
    use libretrv_store::Currency;

    const EMBLEM: &str = "collections/flask/effect_energyregen";
    const EXPANDER: &str = "item/unlocker/inventory";
    // A builder whose one collectable is the emblem, so that its row sells.
    let collections = COLLECTION_KINDS.iter().map(|kind| {
        let emblem = Equippable {
            path: EMBLEM.to_owned(),
            slot_type: Some(kind.slot_type),
        };
        let emblem = (kind.kind == EMBLEM_KIND).then_some(emblem);
        emblem.into_iter().collect()
    });
    let players = PlayerBuilder::synthetic().with_collections(collections.collect());
    let expander = ItemDef {
        category: "Items".into(),
        stackable: true,
        store_item: Some(StoreItem::Unlocker {
            category: "UNLOCKS".into(),
            product: "INVENTORY_EXPANSION".into(),
        }),
        ..ItemDef::new(EXPANDER)
    };
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let content = Arc::new(content.with_items(ItemCatalog::from_items(vec![expander])));
    let entry = Arc::new(HubEntry::synthetic_with(players.clone(), None).unwrap());
    let f = Fixture::start_with_content(None, entry, None, FIRST_ID, content);
    let mut f = f.on_new_start();
    let content = f.host.registry().content();
    let catalog = Catalog::load(class_page(), StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let alice = f.account("Alice");
    let admin = Actor::Admin { uid: 1, pid: 1 };
    for (currency, amount) in [(Currency::Cubits, 10_000), (Currency::Credits, 500)] {
        let given = f.store.wallets().grant(admin, alice, currency, amount);
        given.unwrap();
    }
    f.join(1, alice, 41);

    for (id, currency) in [
        (&b"FLASK_EFFECT_ENERGYREGEN"[..], &b"TWP"[..]),
        (b"ITEM_INVENTORY_EXPANSION", b"TWC"),
    ] {
        let bought = f
            .host
            .buy(&mut f.store, SessionId(1), (id, currency), Instant::now());
        assert!(bought.is_ok(), "{bought:?}");
    }
    let wallet = f.store.wallets().get(alice).unwrap();
    assert_eq!((wallet.credits, wallet.cubits), (0, 0));
    let owned = &f.host.members[&SessionId(1)].collected;
    assert!(owned.holds(EMBLEM_KIND, EMBLEM));

    let bag = f.host.registry().inventory(SessionId(1)).unwrap();
    let coin = bag.items().find(|(.., slot)| slot.item.prefab == EXPANDER);
    let coin = i64::try_from(coin.unwrap().2.item.id.0).unwrap();
    let given = (f.host).grant_from_item(&mut f.store, SessionId(1), coin, None);
    let update = given.unwrap().update.unwrap();
    let grown: Vec<(u64, u64)> = update_components(&update)
        .iter()
        .filter(|(wire, _)| [0x196, 0x368].contains(wire))
        .map(|(wire, body)| {
            let delta = ComponentView::parse_delta(*wire, body).unwrap();
            (*wire, delta.patch(0, 0).unwrap().count)
        })
        .collect();
    assert_eq!(grown, [(0x196, 50), (0x368, 50)]);
    let bag = f.host.registry().inventory(SessionId(1)).unwrap();
    assert_eq!(bag.count_of(EXPANDER), 0);
}

const LUNAR: &str = "neon_ninja_lunar";
const LUNAR_HELM: &str = "equipment_helm_neon_ninja_lunar[Thelgmo].blueprint";
const LUNAR_SWORD: &str = "equipment_weapon_1h_sword_neon_ninja_lunar[Thelgmo].blueprint";
/// The Neon Ninja's costume group in the loot pools (FACT, the install).
const NINJA_GROUP: &str = "NeonNinjaCostume";

/// The synthetic builder with the Neon Ninja's (4) level skin `neon_ninja_lvl1`, whose words are
/// the class's, its costumes `costumes` and the styles `styles`, each `(blueprint, item type,
/// group)`.
fn ninja_costumes(
    costumes: &[&str],
    styles: &[(&str, i64, &str)],
) -> crate::world::content::PlayerBuilder {
    use crate::world::content::{Costumes, PlayerBuilder, Style};
    use libretrv_content::tables::{Appearance, Skin};
    let synthetic = PlayerBuilder::synthetic();
    let held = synthetic.costumes();
    let mut skins: BTreeMap<String, Skin> = (held.skin_names())
        .map(|name| (name.to_owned(), held.skin(name).unwrap().clone()))
        .collect();
    let ninja = |level_skin| Skin {
        class: Some(4),
        level_skin,
        ..Skin::default()
    };
    skins.insert("neon_ninja_lvl1".to_owned(), ninja(true));
    for costume in costumes {
        skins.insert((*costume).to_owned(), ninja(false));
    }
    let mut looks = synthetic.looks().clone();
    for (blueprint, item_type, group) in styles {
        let appearance = Appearance {
            blueprint: (*blueprint).into(),
            name_key: String::new(),
            description_key: String::new(),
            appearance_type: -1,
            tags: Vec::new(),
            prefab: String::new(),
        };
        looks = looks.with_style(Style {
            appearance,
            item_type: *item_type,
            group: (*group).into(),
        });
    }
    let costumes = Costumes::from_parts(skins, BTreeMap::new(), BTreeMap::new());
    synthetic.with_costumes(costumes).with_looks(looks)
}

/// A fixture of `players` whose store sells data/store.yaml's rows and those of `file`, a
/// `world.store` file, with its catalogue.
fn costume_store(
    players: &crate::world::content::PlayerBuilder,
    file: &str,
) -> (Fixture, Arc<crate::world::content::Catalog>) {
    use crate::world::content::{Catalog, StoreData};
    let entry = Arc::new(HubEntry::synthetic_with(players.clone(), None).unwrap());
    // Content of some item, so that the store sells more than the class page.
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let content = content.with_items(ItemCatalog::from_items(vec![ItemDef::new("item/zq")]));
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, Arc::new(content));
    let data = StoreData::builtin().with_file(file).unwrap();
    let content = f.host.registry().content();
    let catalog = Arc::new(Catalog::load(class_page(), &data, content, players).unwrap());
    f.host.set_catalog(Arc::clone(&catalog));
    (f, catalog)
}

/// A store costume comes with its pieces (the owner, 2026-12-05): buying the Lunar Ronin of
/// data/store.yaml gives the skin, its helm style and its sword style in the one purchase, as the
/// official product lists them (OBSERVED, S1's books), and an admin's grant of the product
/// (`trvctl store grant`) gives an account in no world the same.
#[test]
fn the_lunar_ronin_gives_its_skin_helm_and_sword() {
    use crate::world::content::Cost;
    use libretrv_content::tables::item_type;
    use libretrv_store::Currency;

    let styles = [
        (LUNAR_HELM, item_type::HAT, NINJA_GROUP),
        (LUNAR_SWORD, item_type::WEAPON_MELEE, NINJA_GROUP),
    ];
    let (mut f, catalog) = costume_store(&ninja_costumes(&[LUNAR], &styles), "{}");
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let given = f
        .store
        .wallets()
        .grant(admin, alice, Currency::Credits, 1250);
    given.unwrap();
    f.join(1, alice, 41);

    let bought = f.host.buy(
        &mut f.store,
        SessionId(1),
        (b"ITEM_SKIN_NINJA_LUNAR", b"TWC"),
        Instant::now(),
    );
    assert!(bought.is_ok(), "{bought:?}");
    let pieces = [(4, LUNAR), (0, LUNAR_HELM), (0, LUNAR_SWORD)];
    let owned = &f.host.members[&SessionId(1)].collected;
    assert!(pieces.iter().all(|(kind, key)| owned.holds(*kind, key)));
    assert_eq!(f.store.wallets().get(alice).unwrap().credits, 0);

    let product = catalog.product("ITEM_SKIN_NINJA_LUNAR").unwrap();
    let granted = f
        .host
        .grant_product(&mut f.store, bob, product, Cost::Admin(admin));
    assert!(granted.is_ok(), "{:?}", granted.err());
    let stored = f.host.stored_collected(&mut f.store, bob);
    assert!(pieces.iter().all(|(kind, key)| stored.holds(*kind, key)));
}

/// A store costume's earlier owners get its pieces (the owner, 2026-12-05): at trvd's start, an
/// account that holds the Lunar Ronin without its styles gets the helm and the sword
/// data/store.yaml's row lists, audited as the server's `collection.grant`, and a second start
/// grants nothing. A costume row that lists no styles gives, from the load, those of its class's
/// costume group named after it (INFERRED), and its owners get them at the start too.
#[test]
fn a_costume_s_earlier_owner_gets_its_pieces_at_the_start() {
    use libretrv_admin::CollectionKindName;
    use libretrv_content::tables::item_type;

    const ZQ: &str = "neon_ninja_zq";
    const ZQ_HELM: &str = "equipment_helm_neon_ninja_zq[Zq].blueprint";
    let styles = [
        (LUNAR_HELM, item_type::HAT, NINJA_GROUP),
        (LUNAR_SWORD, item_type::WEAPON_MELEE, NINJA_GROUP),
        (ZQ_HELM, item_type::HAT, NINJA_GROUP),
        // Named after it in another group, and in its group after another costume.
        (
            "equipment_hat_neon_ninja_zq.blueprint",
            item_type::HAT,
            "Event",
        ),
        (
            "equipment_helm_neon_ninja_zz.blueprint",
            item_type::HAT,
            NINJA_GROUP,
        ),
    ];
    let file = "products: [{tab: STYLE, id: ITEM_SKIN_NINJA_ZQ, grants: {8: neon_ninja_zq}, \
                credits: 750, src: ours}]";
    let (mut f, catalog) = costume_store(&ninja_costumes(&[LUNAR, ZQ], &styles), file);
    let zq = &catalog.product("ITEM_SKIN_NINJA_ZQ").unwrap().grants;
    assert_eq!(zq, &[(8, ZQ.to_owned(), 1), (7, ZQ_HELM.to_owned(), 1)]);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    for skin in [LUNAR, ZQ] {
        let costume = CollectionKindName::Costume.as_str();
        let held = f
            .store
            .profile()
            .grant_collection_local(alice, costume, skin);
        assert!(held.unwrap());
    }

    f.host.settle_costume_pieces(&mut f.store);
    let pieces = [(0, LUNAR_HELM), (0, LUNAR_SWORD), (0, ZQ_HELM)];
    let stored = f.host.stored_collected(&mut f.store, alice);
    assert!(pieces.iter().all(|(kind, key)| stored.holds(*kind, key)));
    let others = f.host.stored_collected(&mut f.store, bob);
    assert!(pieces.iter().all(|(kind, key)| !others.holds(*kind, key)));
    let audited = |f: &mut Fixture| f.store.audit().tail(9, Some("collection.")).unwrap();
    let grants = audited(&mut f);
    let [grant] = &grants[..] else {
        panic!("one grant audited: {grants:?}");
    };
    assert_eq!(grant.actor, Actor::server());
    assert_eq!(
        grant.target.as_deref(),
        Some(&*format!("account:{}", alice.0))
    );
    assert_eq!(
        grant.note.as_deref(),
        Some("costume pieces: 3 collectable(s)")
    );

    let rows = f.store.profile().collection_rows(alice).unwrap();
    f.host.settle_costume_pieces(&mut f.store);
    assert_eq!(f.store.profile().collection_rows(alice).unwrap(), rows);
    assert_eq!(audited(&mut f), grants);
}

/// An NPC store's offer listing collectables (f16, Cranny's and Granny's last of a set) sells
/// through the store only to a player holding them all: refused with one held, sold for its
/// credits with both.
#[test]
fn an_offer_listing_collectables_sells_only_to_a_holder_of_them_all() {
    use crate::world::content::{Catalog, PlayerBuilder, PurchaseRefusal, StoreData};
    use libretrv_entity::EntityBuilder;
    use libretrv_store::Currency;

    const KIT: &str = "item/unlocker/granny";
    const PETS: [&str; 2] = [
        "collections/pet/stack_teapot",
        "collections/pet/pebble_eggman",
    ];
    let merchant = 900_031_u64;
    let pet = |key: &str| {
        let pet = Obj::new()
            .with(0, Val::Int(3))
            .with(1, Val::Str(key.into()));
        Val::Obj(pet.with(2, Val::Str(String::new())).with(3, Val::I64(-1)))
    };
    let none = Obj::new().with(0, Val::Str("none".into()));
    let kit = Obj::new()
        .with(0, Val::Str(KIT.into()))
        .with(1, Val::Int(1))
        .with(3, Val::Int(1_000))
        .with(9, Val::Str("NPC_ITEM_LOOTBOX_GRANNY".into()))
        .with(15, Val::Int(1))
        .with(16, Val::List(PETS.map(pet).to_vec()))
        .with(17, Val::Obj(none.with(1, Val::Obj(Obj::new()))));
    let catalog = Obj::new()
        .with(0, Val::List(vec![Val::Obj(kit)]))
        .with(4, Val::Int(-1));
    let mut store = Body::new(0x218).unwrap();
    store
        .set_in(1, 0, Val::List(vec![Val::Obj(catalog)]))
        .unwrap();
    let mut own = Body::new(0x00).unwrap();
    own.set_in(0, 0, Val::Str("npc/merchant_granny_hub".into()))
        .unwrap();
    let mut entity = EntityBuilder::new(0x58, i64::try_from(merchant).unwrap());
    entity.push(&own).push(&store);
    let spawn = wire::WorldSpawnEntity {
        entity_id: Some(merchant),
        entity: entity.assemble().into(),
        ..wire::WorldSpawnEntity::default()
    };
    let entry = HubEntry::synthetic(None).unwrap().with_spawn(spawn);
    let item = ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(KIT)
    };
    let items = ItemCatalog::from_items(vec![item]);
    let content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    let mut f =
        Fixture::start_with_content(None, Arc::new(entry), None, FIRST_ID, Arc::new(content));
    let (data, world) = (StoreData::builtin(), f.host.registry().content());
    let catalog = Catalog::load(class_page(), data, world, &PlayerBuilder::synthetic()).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let alice = f.account("Alice");
    let admin = Actor::Admin { uid: 1, pid: 1 };
    (f.store
        .wallets()
        .grant(admin, alice, Currency::Credits, 1_500))
    .unwrap();
    let alice_s = SessionId(1);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let subject = i64::try_from(merchant).unwrap();
    f.host.world_interaction(&mut f.store, alice_s, subject, 1);
    drain(&mut to_alice);
    let buy = |f: &mut Fixture| {
        let at = (b"NPC_ITEM_LOOTBOX_GRANNY".as_slice(), b"TWC".as_slice());
        f.host.buy(&mut f.store, alice_s, at, Instant::now()).err()
    };
    let held = |f: &mut Fixture| {
        let credits = f.store.wallets().get(alice).unwrap().credits;
        let inventory = f.host.registry().inventory(alice_s).unwrap();
        (credits, inventory.count_of(KIT))
    };
    let collect = |f: &mut Fixture, key: &str| {
        let member = f.host.members.get_mut(&alice_s).unwrap();
        member.collected.insert(3, key);
    };

    collect(&mut f, PETS[0]);
    assert_eq!(buy(&mut f), Some(PurchaseRefusal::NotAllowed));
    assert_eq!(held(&mut f), (1_500, 0));
    collect(&mut f, PETS[1]);
    assert_eq!(buy(&mut f), None);
    assert_eq!(held(&mut f), (500, 1));
}

/// The MYSTICISM questline's Mana Maximizer (`carry`): at the wild mana's carry limit of 1,000 a
/// harvest gives nothing; the Maximizer's use (its product's grant 29) raises the limit by 100,
/// kept with the account and shown in its own 0x3C4, so the next harvest of 150 gives 100 and
/// loses 50; a use past the row's most adds nothing and keeps the item.
#[test]
fn a_mana_maximizer_raises_the_wild_mana_carry_limit() {
    use crate::world::content::{Catalog, PlayerBuilder, StoreData};
    use libretrv_content::tables::StoreItem;
    use libretrv_world::ItemStack;
    use libretrv_world::item_limits::ItemLimits;

    const MANA: &str = "item/currency/mysticism/wild_trovian_mana";
    const MAXIMIZER: &str = "item/unlocker/mysticism/mana_expansion";
    let maximizer = ItemDef {
        category: "Items".into(),
        stackable: true,
        store_item: Some(StoreItem::Unlocker {
            category: "UNLOCKS".into(),
            product: "MYSTICISM_MANA_EXPANSION_CONVEYANCE".into(),
        }),
        ..ItemDef::new(MAXIMIZER)
    };
    let mana = ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(MANA)
    };
    let players = PlayerBuilder::synthetic();
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let items = ItemCatalog::from_items(vec![maximizer, mana]);
    let content = Arc::new(content.with_items(items));
    let entry = Arc::new(HubEntry::synthetic_with(players.clone(), None).unwrap());
    let f = Fixture::start_with_content(None, entry, None, FIRST_ID, content);
    let mut f = f.on_new_start();
    let content = f.host.registry().content();
    let catalog = Catalog::load(class_page(), StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    // The hub entry's row (OBSERVED): 1,000, and at most 99,000 more.
    f.host
        .registry
        .set_item_limits(ItemLimits::new([(MANA.to_owned(), 1000, 99_000)]));
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    let session = SessionId(1);
    let full = [ItemStack::new(MANA, 1000), ItemStack::new(MAXIMIZER, 2)];
    f.host
        .registry
        .grant_items(&mut f.store, alice, &full, &[])
        .unwrap();
    let harvest = |f: &mut Fixture| {
        let outcome = f.host.registry.credit_loot(
            f.hub,
            session,
            vec![ItemStack::new(MANA, 150)],
            Instant::now(),
        );
        let given: u32 = outcome.unwrap().given.iter().map(|stack| stack.count).sum();
        let held = f.host.registry().inventory(session).unwrap().count_of(MANA);
        (given, held)
    };
    assert_eq!(harvest(&mut f), (0, 1000));

    let bag = f.host.registry().inventory(session).unwrap();
    let used = bag.items().find(|(.., slot)| slot.item.prefab == MAXIMIZER);
    let used = i64::try_from(used.unwrap().2.item.id.0).unwrap();
    assert!(
        (f.host)
            .grant_from_item(&mut f.store, session, used, None)
            .is_some()
    );
    assert_eq!(f.host.registry().expansion(alice, MANA), 100);
    let shown = f
        .host
        .own_profile(&mut f.store, session)
        .unwrap()
        .item_expansions;
    assert_eq!(shown, BTreeMap::from([(MANA.to_owned(), 100)]));
    let body = crate::protocol::item_expansions_body(&shown).unwrap();
    assert_eq!(body.wire(), 0x3c4);
    assert_eq!(harvest(&mut f), (100, 1100));
    assert_eq!(
        f.host
            .registry()
            .inventory(session)
            .unwrap()
            .count_of(MAXIMIZER),
        1
    );

    // At the row's most the next one adds nothing, and stays in the bag.
    let most = BTreeMap::from([(MANA.to_owned(), 99_000)]);
    let key = crate::world::host::carry::EXPANSIONS_KEY;
    f.host.store_extra(&mut f.store, alice, key, &most).unwrap();
    let bag = f.host.registry().inventory(session).unwrap();
    let kept = bag.items().find(|(.., slot)| slot.item.prefab == MAXIMIZER);
    let kept = i64::try_from(kept.unwrap().2.item.id.0).unwrap();
    assert!(
        (f.host)
            .grant_from_item(&mut f.store, session, kept, None)
            .is_none()
    );
    assert_eq!(
        f.host
            .registry()
            .inventory(session)
            .unwrap()
            .count_of(MAXIMIZER),
        1
    );
}

/// A host on the install's content (`TRV_INSTALL`), its players trvd's own, selling
/// data/store.yaml's products; `None` without the install.
fn install_store() -> Option<(Fixture, Arc<Catalog>, PlayerBuilder)> {
    let root = std::path::PathBuf::from(std::env::var_os("TRV_INSTALL")?);
    let content = tables::from_install(&root).expect("the content loads");
    let install = libretrv_content::Install::open(&root).unwrap();
    let stats = BaseStats::of(Data::builtin());
    let players = PlayerBuilder::load(&install, stats)
        .unwrap()
        .with_world(&content);
    let entry = Arc::new(HubEntry::synthetic_with(players.clone(), None).unwrap());
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, content);
    let world = Arc::clone(f.host.registry().content());
    let catalog = Catalog::load(class_page(), StoreData::builtin(), &world, &players).unwrap();
    let catalog = Arc::new(catalog);
    f.host.set_catalog(Arc::clone(&catalog));
    Some((f, catalog, players))
}

/// How many of `prefab` the player of `session` holds, its path's case ignored.
fn held(f: &Fixture, session: SessionId, prefab: &str) -> u64 {
    let bag = f.host.registry().inventory(session).unwrap();
    let slots = bag.items().map(|(.., slot)| slot);
    let slots = slots.filter(|slot| slot.item.prefab.eq_ignore_ascii_case(prefab));
    slots.map(|slot| u64::from(slot.count)).sum()
}

/// The id of the first `prefab` the player of `session` holds.
fn item_id(f: &Fixture, session: SessionId, prefab: &str) -> i64 {
    let bag = f.host.registry().inventory(session).unwrap();
    let found = bag.items().find(|(.., slot)| slot.item.prefab == prefab);
    i64::try_from(found.unwrap().2.item.id.0).unwrap()
}

/// Whether an update of `wire` among `messages` names `key`, its case ignored: told the client.
fn told(messages: &[RawMessage], wire: u64, key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    let updates = messages.iter();
    let updates = updates.filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID);
    let mut bodies = updates.flat_map(update_components);
    bodies.any(|(each, body)| {
        let body = body.to_ascii_lowercase();
        each == wire && body.windows(key.len()).any(|at| at == key.as_bytes())
    })
}

/// Whether `account` has earned the collectable a grant of `kind` and `target` gives.
fn earned(
    f: &mut Fixture,
    players: &PlayerBuilder,
    account: AccountId,
    kind: i64,
    target: &str,
) -> bool {
    let Some((kind, key)) = granted_collectable(players, kind, target) else {
        return false;
    };
    let collected = f.host.stored_collected(&mut f.store, account);
    players.earned_of(&collected, kind, key)
}

/// Every product of data/store.yaml passes the install's load check, and an admin's grant of
/// each to a new account gives every entry it lists: its items in the bag, its class owned, its
/// recipes known and its collectables earned (the owner's report of 2026-12-11: a pack must give
/// all it lists). Install-gated.
#[test]
fn every_store_product_gives_every_entry_it_lists() {
    let Some((mut f, catalog, players)) = install_store() else {
        return eprintln!("TRV_INSTALL is not set: skipped");
    };
    let ids = StoreData::builtin()
        .products()
        .into_iter()
        .map(|product| product.id);
    let ids: Vec<String> = ids.collect();
    let left_out: Vec<&String> = ids
        .iter()
        .filter(|id| catalog.product(id).is_none())
        .collect();
    assert!(left_out.is_empty(), "left out at load: {left_out:?}");
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let counted = |kind: &i64| matches!(*kind, GRANT_EXPANSION | GRANT_ITEM_LIMIT_EXPANSION);
    let mut missing = Vec::new();
    for (n, id) in ids.iter().enumerate() {
        let product = catalog.product(id).unwrap().clone();
        let account = f.account(&format!("Buyer{n}"));
        let session = SessionId(1_000 + n as u64);
        let (mut to, _) = f.join(session.0, account, 5_000 + n as u64);
        drain(&mut to);
        match f
            .host
            .grant_product(&mut f.store, account, &product, Cost::Admin(admin))
        {
            Ok(_) => {}
            // The synthetic entry's bags are at their largest, and it holds no carry limits.
            Err(PurchaseRefusal::AlreadyOwn) if product.grants.iter().all(|g| counted(&g.0)) => {
                f.host.leave(&mut f.store, session);
                continue;
            }
            Err(refusal) => {
                missing.push(format!("{id}: refused {refusal:?}"));
                f.host.leave(&mut f.store, session);
                continue;
            }
        }
        let owned = f.store.profile().owned_classes(account).unwrap();
        let known = f.host.stored_recipes(&mut f.store, account);
        for (kind, target, count) in &product.grants {
            let given = match *kind {
                GRANT_ITEM => held(&f, session, target) >= u64::from(*count),
                GRANT_RECIPE => {
                    let recipe = f.host.registry().content().recipes.get(target).unwrap();
                    !recipe.needs_unlock || known.contains(&recipe.id)
                }
                GRANT_PLAYER_CLASS => owned.contains(&target.to_ascii_lowercase()),
                GRANT_EXPANSION | GRANT_AUCTION_SLOT | GRANT_ITEM_LIMIT_EXPANSION => true,
                _ => earned(&mut f, &players, account, *kind, target),
            };
            if !given {
                missing.push(format!("{id}: {kind} {target}"));
            }
        }
        f.host.leave(&mut f.store, session);
    }
    assert!(missing.is_empty(), "{missing:#?}");
}

/// The Amperium Dragon Pack bought for credits gives its Golden Dragon Egg, told in the
/// purchase's bag change, as the official pack did (its entitlement an Item grant); the egg used
/// unlocks Rhom-10, told in the collections (0x1BC), the egg gone. The Dragon Weekly Deal's Golden Dragon Effigy used unlocks one of its
/// dragons the same way, and a pack of each other kind of unlock tells each collectable it gives.
/// Install-gated.
#[test]
fn a_dragon_pack_s_dragon_and_each_kind_of_unlock_reach_the_client() {
    use crate::world::shop::Bought;
    use libretrv_content::tables::collection_type::MOUNT;
    use libretrv_store::Currency;
    const EGG: &str = "item/mount/dragon_amperium";
    const RHOM: &str = "collections/mount/dragon_amperium";
    const EFFIGY: &str = "item/unlocker/dragon";
    const GRANT_MOUNT: i64 = 3;
    let Some((mut f, catalog, players)) = install_store() else {
        return eprintln!("TRV_INSTALL is not set: skipped");
    };
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let alice = f.account("Alice");
    let session = SessionId(1);
    f.store
        .wallets()
        .grant(admin, alice, Currency::Credits, 10_000)
        .unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);

    let pack = (&b"TROVE_AMPERIUM_DRAGON_PACK"[..], &b"TWC"[..]);
    let bought = f.host.buy(&mut f.store, session, pack, Instant::now());
    let Ok((
        _,
        Bought::Paid {
            update: Some(update),
            ..
        },
    )) = bought
    else {
        panic!("not bought: {bought:?}");
    };
    assert!(told(&[update], 0x196, EGG), "the egg in the bag's change");
    drain(&mut to_alice);
    assert!(
        !earned(&mut f, &players, alice, GRANT_MOUNT, RHOM),
        "the egg is the dragon's"
    );
    let egg = item_id(&f, session, EGG);
    f.host.consume_item(&mut f.store, session, egg);
    assert!(told(&drain(&mut to_alice), 0x1bc, RHOM));
    assert!(earned(&mut f, &players, alice, GRANT_MOUNT, RHOM));
    assert_eq!(held(&f, session, EGG), 0);

    let deal = catalog.product("DEAL_WEEKLY_DRAGON_7500").unwrap().clone();
    f.host
        .grant_product(&mut f.store, alice, &deal, Cost::Admin(admin))
        .unwrap();
    drain(&mut to_alice);
    let dragons = f
        .host
        .registry()
        .content()
        .items
        .get(EFFIGY)
        .unwrap()
        .unlocks
        .clone();
    let lacked: Vec<&str> = (dragons.iter())
        .filter(|dragon| dragon.kind == MOUNT)
        .filter(|dragon| !earned(&mut f, &players, alice, GRANT_MOUNT, &dragon.key))
        .map(|dragon| dragon.key.as_str())
        .collect();
    let effigy = item_id(&f, session, EFFIGY);
    f.host.consume_item(&mut f.store, session, effigy);
    let drained = drain(&mut to_alice);
    let drawn: Vec<&&str> = (lacked.iter())
        .filter(|key| earned(&mut f, &players, alice, GRANT_MOUNT, key))
        .collect();
    assert_eq!(drawn.len(), 1, "one dragon of the effigy's");
    assert!(told(&drained, 0x1bc, drawn[0]));

    let mut kinds = BTreeSet::from([GRANT_MOUNT]);
    for id in [
        "TROVE_SOLARION_FLARE_PACK",
        "TROVE_MUMMY_SCARAB_OCT_22_PACK",
        "TROVE_STEAM_PUBLISHER_PACK",
        "FLASK_VIAL_AUTO",
        "FLASK_EFFECT_PHYSICALDAMAGE",
        "BOMBER_ROYALE_STYLES_PACK",
    ] {
        let product = catalog.product(id).unwrap().clone();
        f.host
            .grant_product(&mut f.store, alice, &product, Cost::Admin(admin))
            .unwrap();
        let drained = drain(&mut to_alice);
        for (kind, target, _) in &product.grants {
            let Some((_, key)) = granted_collectable(&players, *kind, target) else {
                continue;
            };
            assert!(
                earned(&mut f, &players, alice, *kind, target),
                "{id}: {target}"
            );
            assert!(told(&drained, 0x1bc, key), "{id}: {key} told");
            kinds.insert(*kind);
        }
    }
    assert!(
        f.store
            .profile()
            .owned_classes(alice)
            .unwrap()
            .contains(&"solarion".to_owned())
    );
    // Ally, mount, style, costume, magrider, flask, wings, tome, boat, sail, emblem and secondary
    // skin: every kind of unlock data/store.yaml sells (its one recipe every player knows).
    assert_eq!(
        kinds,
        BTreeSet::from([2, 3, 7, 8, 10, 11, 12, 13, 14, 15, 18, 28])
    );
}

/// The Master's Good Karma crystals (data/merchants.yaml, the hub entry's offers): one behind a
/// `PersonalObjective` sells only once the player completed that objective, once a day by its
/// key; another of the same requirement stays refused for a player without it.
#[test]
fn a_good_karma_crystal_sells_once_its_objective_is_done() {
    use libretrv_entity::{EntityBuilder, ObjectBuilder, POLYMORPHIC};

    const MASTER: &str = "npc/hub/martialarts_master";
    const CRYSTAL: &str = "item/consumable/martialarts/dailies/daily_fishfood";
    const STEP: &str = "expertise_martialarts_13";
    let master = 900_031_u64;
    let requirement = || {
        let mut node = ObjectBuilder::new("personalobjective").unwrap();
        (node.set_in(
            0,
            0,
            Val::Str("$adv_good_karma_expertise_failureLoc".into()),
        ))
        .and_then(|node| node.set_in(1, 0, Val::Str(STEP.into())))
        .and_then(|node| node.set_in(1, 1, Val::Str(String::new())))
        .and_then(|node| node.set_in(1, 2, Val::Int(0)))
        .and_then(|node| node.set_in(1, 3, Val::Bool(false)))
        .unwrap();
        let mut holder = ObjectBuilder::new(POLYMORPHIC).unwrap();
        (holder.set(0, Val::Str("PersonalObjective".into())))
            .and_then(|holder| holder.set(1, node.into_val()))
            .unwrap();
        holder.into_val()
    };
    let offer = Obj::new()
        .with(0, Val::Str(CRYSTAL.into()))
        .with(1, Val::Int(1))
        .with(2, Val::Str(FLUX.into()))
        .with(3, Val::Int(10_000))
        .with(6, Val::Str("master_daily_limit".into()))
        .with(10, Val::Int(1))
        .with(
            11,
            Val::Str("master_daily_limit-2026-10-22-DailyReset".into()),
        )
        .with(17, requirement());
    let limit = Val::Obj(Obj::new().with(0, Val::Int(1)));
    let catalog = Obj::new()
        .with(0, Val::List(vec![Val::Obj(offer)]))
        .with(
            1,
            Val::StrMap(vec![(
                "master_daily_limit-2026-10-22-DailyReset".into(),
                limit,
            )]),
        )
        .with(4, Val::Int(-1));
    let mut store = Body::new(0x218).unwrap();
    store
        .set_in(1, 0, Val::List(vec![Val::Obj(catalog)]))
        .unwrap();
    let mut own = Body::new(0x00).unwrap();
    own.set_in(0, 0, Val::Str(MASTER.into())).unwrap();
    let mut entity = EntityBuilder::new(0x58, i64::try_from(master).unwrap());
    entity.push(&own).push(&store);
    let spawn = wire::WorldSpawnEntity {
        entity_id: Some(master),
        entity: entity.assemble().into(),
        ..wire::WorldSpawnEntity::default()
    };
    let entry = HubEntry::synthetic(None).unwrap().with_spawn(spawn);
    let item = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let items = ItemCatalog::from_items(vec![item(CRYSTAL, "Items"), item(FLUX, "Currency")]);
    let content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    let mut f =
        Fixture::start_with_content(None, Arc::new(entry), None, FIRST_ID, Arc::new(content));
    let alice = f.account("Alice");
    let flux = libretrv_store::ItemRow {
        container: ContainerKind::Currency.index(),
        slot: 0,
        prefab: FLUX.into(),
        count: 30_000,
        data: None,
    };
    f.store.items().write(alice, &[flux], &[]).unwrap();
    let alice_s = SessionId(1);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    f.host
        .world_interaction(&mut f.store, alice_s, i64::try_from(master).unwrap(), 1);
    drain(&mut to_alice);
    let mut buy = |f: &mut Fixture, at| {
        f.host.purchase(&mut f.store, alice_s, 0, at);
        let frames = drain_frames(&mut to_alice);
        frames.last().and_then(|frame| frame.first().cloned())
    };
    let answer = |at, ok| Some(protocol::purchase_completed(41, at, ok));

    assert_eq!(buy(&mut f, 0), answer(0, false));
    let wall = f.host.registry.wall_ms(Instant::now());
    let member = f.host.members.get_mut(&alice_s).unwrap();
    let adventurer = member
        .quests
        .get_or_insert_with(Default::default)
        .record_mut();
    adventurer.completed.insert(STEP.into(), wall);
    assert_eq!(buy(&mut f, 0), answer(0, true));
    assert_eq!(buy(&mut f, 0), answer(0, false));
    let bag = f.host.registry().inventory(alice_s).unwrap();
    assert_eq!(bag.count_of(CRYSTAL), 1);
}

/// The Jump Starter Pack (data/store.yaml), a money product only an admin grants (the owner's
/// default): its player cannot buy it in credits, it being in no book, and a Steam purchase of it
/// is refused in S1's form; an admin's grant gives its contents' items and its two mounts, told
/// the player, and holds its buy-once key, so that a second grant is refused.
#[test]
fn an_admin_grant_of_the_starter_pack_gives_its_items() {
    use crate::world::content::{COLLECTION_KINDS, Equippable};
    use crate::world::net_event::Param;
    use crate::world::shop;
    use libretrv_store::Currency;

    const PACK: &str = "TROVE_STARTER_3_PACK";
    const GRANT_MOUNT: i64 = 3;
    const MOUNTS: [&str; 2] = [
        "collections/mount/rocket_trove",
        "collections/mount/dragon_friend_03",
    ];
    // Its contents entitlement's (OBSERVED, the Deals book of 2026-12-16).
    let items = [
        ("item/lootbox/chaoschest_notrade", 10),
        ("item/lootbox/dragon/generic_greater_notrade", 10),
        ("item/unlocker/inventory_notrade", 4),
        ("item/unlocker/style_omni", 10),
    ];
    // A builder of the pack's mounts and content of its items, so that its row loads.
    let collections = COLLECTION_KINDS.iter().map(|kind| {
        let mount = |path: &str| Equippable {
            path: path.to_owned(),
            slot_type: Some(kind.slot_type),
        };
        let mounts = (kind.kind == 2).then(|| MOUNTS.map(mount));
        mounts.into_iter().flatten().collect()
    });
    let players = PlayerBuilder::synthetic().with_collections(collections.collect());
    let defs = items.map(|(path, _)| ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(path)
    });
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let content = Arc::new(content.with_items(ItemCatalog::from_items(defs.to_vec())));
    let entry = Arc::new(HubEntry::synthetic_with(players.clone(), None).unwrap());
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, content);
    let content = f.host.registry().content();
    let catalog = Catalog::load(class_page(), StoreData::builtin(), content, &players).unwrap();
    let catalog = Arc::new(catalog);
    f.host.set_catalog(Arc::clone(&catalog));
    let alice = f.account("Alice");
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let given = f
        .store
        .wallets()
        .grant(admin, alice, Currency::Credits, 10_000);
    given.unwrap();
    let session = SessionId(1);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);

    let bought = (f.host).buy(
        &mut f.store,
        session,
        (PACK.as_bytes(), b"TWC"),
        Instant::now(),
    );
    assert_eq!(bought.err(), Some(PurchaseRefusal::ProductNotFound));
    let steam = [
        Param::text(PACK),
        Param::text("USD"),
        Param::Int64(0),
        Param::Uint(0),
    ];
    let steam = shop::request(shop::REQUEST_STEAM_PURCHASE, &steam).unwrap();
    let refused = PurchaseRefusal::ProductNotPurchasable;
    let refused = shop::refusal(41, PACK.as_bytes(), b"USD", refused);
    assert_eq!(shop::answer(&steam, &catalog, 41, alice, 0), [refused]);

    let pack = catalog.product(PACK).unwrap().clone();
    let granted = (f.host).grant_product(&mut f.store, alice, &pack, Cost::Admin(admin));
    assert!(granted.is_ok(), "{:?}", granted.err());
    let drained = drain(&mut to_alice);
    for (item, count) in items {
        assert_eq!(held(&f, session, item), count, "{item}");
        assert!(told(&drained, 0x196, item), "{item} told");
    }
    for mount in MOUNTS {
        assert!(
            earned(&mut f, &players, alice, GRANT_MOUNT, mount),
            "{mount}"
        );
        assert!(told(&drained, 0x1bc, mount), "{mount} told");
    }
    let held_keys = f.store.wallets().entitlements(alice).unwrap();
    assert!(held_keys.contains(PACK));
    let again = (f.host).grant_product(&mut f.store, alice, &pack, Cost::Admin(admin));
    assert_eq!(again.err(), Some(PurchaseRefusal::AlreadyOwn));
    assert_eq!(f.store.wallets().get(alice).unwrap().credits, 10_000);
}
