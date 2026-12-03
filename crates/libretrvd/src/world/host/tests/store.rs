//! The store and the NPC stores through the world host: a merchant standing over its prefab, its
//! catalog the override the entry cut gave it; a class bought paying its badge.

use super::*;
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
        frame.last(),
        Some(&protocol::purchase_completed(41, 0, true))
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
