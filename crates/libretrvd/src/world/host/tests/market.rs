//! The market.

use super::*;

/// A listing on the Marketplace: its fee taken and its slot told to its seller. Another player's
/// search finds it only once it has stood a minute. It is not found under an Item Type it is not
/// of, and is found under its own with no item named. Each answer names the asker's account value,
/// as its entry's `WORLD_PERMISSION_STATE` f0 does.
#[test]
fn listing_shows_after_minute() {
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    use libretrv_entity::{ComponentView, ObjectBuilder, Val};

    use crate::world::net_event::AddListing;

    const STONE: &str = "item/zq_stone";
    const FLUX: &str = "item/crafting/flux";
    const START: i64 = 1_793_793_600_000;
    let item = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let items = ItemCatalog::from_items(vec![item(STONE, "Items"), item(FLUX, "Crafting")]);
    let mut content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    content.auction.currencies = vec![FLUX.to_owned()];
    content.auction.categories = (vec![2, 4], vec![0, 1, 2, 3, 4]);
    // A mastery track up to 20, the Marketplace's need.
    content.mastery = libretrv_content::tables::MasteryTable {
        deltas: vec![10; 21],
        level_rewards: vec![Vec::new(); 21],
        ..Default::default()
    };
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    master(&mut f, alice, 20);
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    for stack in [ItemStack::new(STONE, 3), ItemStack::new(FLUX, 100)] {
        let grant = "inventory.grant";
        (f.host)
            .grant_items(
                &mut f.store,
                Actor::server(),
                grant,
                alice,
                &[stack],
                "test",
            )
            .unwrap();
    }
    f.host.registry.set_wall_clock(Instant::now(), START);
    drain(&mut to_alice);
    drain(&mut to_bob);

    // Alice lists two stones for 1,000 flux: the fee of the client's curve, 25, is taken, and
    // her slot 0 holds the listing her answer names.
    let held = |f: &Fixture, prefab: &str| {
        let inventory = f.host.registry().inventory(SessionId(1)).unwrap();
        inventory.count_of(prefab)
    };
    let (from, at) = {
        let inventory = f.host.registry().inventory(SessionId(1)).unwrap();
        let mut found = inventory.items().filter(|(_, _, s)| s.item.prefab == STONE);
        let (kind, at, _) = found.next().unwrap();
        (kind, at)
    };
    let asked = AddListing {
        request: 5,
        slot: 0,
        container: i64::from(from.index()),
        item_slot: i64::try_from(at).unwrap(),
        count: 2,
        currency: FLUX.to_owned(),
        price: 1_000,
    };
    (f.host)
        .add_listing(&mut f.store, SessionId(1), &asked, Instant::now())
        .unwrap();
    assert_eq!((held(&f, STONE), held(&f, FLUX)), (1, 75));
    let told = drain(&mut to_alice);
    let success = told
        .iter()
        .filter_map(|m| wire::WorldNetEvent::from_raw(m).ok())
        .find(|event| event.event_name == "OnAddListingSuccess")
        .unwrap();
    let params = net_event::parse_params(&success.params.bytes).unwrap();
    let [Param::Int64(5), Param::Text(id), Param::Text(item)] = &params[..] else {
        panic!("OnAddListingSuccess (req, id, item): {params:?}");
    };
    let id = String::from_utf8(id.expose().clone()).unwrap();
    assert_eq!((id.len(), item.expose().as_slice()), (36, STONE.as_bytes()));
    let slot_0 = told
        .iter()
        .filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID)
        .filter(|m| m.field(0).and_then(|f| f.value.as_int()) == Some(41))
        .flat_map(update_components)
        .filter(|(wire, _)| *wire == 0x290)
        .find_map(|(_, body)| {
            let Some(Val::List(slots)) = ComponentView::parse_delta(0x290, &body).ok()?.get(0, 0)
            else {
                return None;
            };
            match slots.first() {
                Some(Val::Obj(slot)) => slot.get(0, 0).cloned(),
                _ => None,
            }
        });
    assert_eq!(slot_0, Some(Val::Str(id.clone())));

    // Bob's searches: the filter's f2 the currency, f1 the Item Type, f3 the text, f8 the items.
    let mut search = |f: &mut Fixture, at: i64, category: &str, text: &str, items: &[&str]| {
        f.host.registry.set_wall_clock(Instant::now(), START + at);
        let mut filter = ObjectBuilder::new("class_14054a0f0").unwrap();
        filter.set(1, Val::Str(category.to_owned())).unwrap();
        filter.set(3, Val::Str(text.to_owned())).unwrap();
        filter.set(2, Val::Str(FLUX.to_owned())).unwrap();
        let items = items
            .iter()
            .map(|item| Val::Str((*item).to_owned()))
            .collect();
        filter.set(8, Val::List(items)).unwrap();
        (f.host).search(
            &mut f.store,
            SessionId(2),
            9,
            &filter.encode(),
            Instant::now(),
        );
        let answers: Vec<_> = (drain(&mut to_bob).iter())
            .filter_map(|m| wire::WorldMarketListings::from_raw(m).ok())
            .collect();
        let [answer] = &answers[..] else {
            panic!("one answer: {answers:?}");
        };
        assert_eq!(
            (answer.unknown_0, answer.account_id),
            (Some(9), Some(bob.0))
        );
        let blob: &[u8] = &answer.listings;
        let count = u32::from_le_bytes(blob[..4].try_into().unwrap());
        let found = blob.windows(id.len()).any(|w| w == id.as_bytes());
        (count, found)
    };
    assert_eq!(search(&mut f, 30_000, "", "", &[STONE]), (0, false));
    assert_eq!(search(&mut f, 61_000, "", "", &[STONE]), (1, true));
    assert_eq!(
        search(
            &mut f,
            61_000,
            "$AuctionItemCategory_Building",
            "",
            &[STONE]
        ),
        (0, false)
    );
    assert_eq!(
        search(&mut f, 61_000, "$AuctionItemCategory_Items", "", &[]),
        (1, true)
    );
    // Text the client found items for finds them; text that named none finds nothing.
    assert_eq!(search(&mut f, 61_000, "", "stone", &[STONE]), (1, true));
    assert_eq!(search(&mut f, 61_000, "", "libre", &[]), (0, false));
    assert_eq!(
        search(&mut f, 61_000, "$AuctionItemCategory_Items", "libre", &[]),
        (0, false)
    );
}

/// A sale on the Marketplace, in the harness's one world (it holds no second). The buyer's flux
/// falls by the price and it holds the stack, both in the store at once. So a host gone without a
/// flush loses and doubles nothing. A second buy of it is refused. The seller is told in one
/// frame, its slot sold. Its claim pays the price less the cut plus the fee, once. A bought Credit
/// Pouch is its credits in the wallet, in the same commit, and no pouch in the bag.
#[test]
fn sale_moves_flux_and_item() {
    use libretrv_content::tables::{ItemCatalog, ItemDef, StoreItem};
    use libretrv_entity::{ComponentView, Val};

    use super::super::market::Sold;

    use crate::world::content::{Catalog, PlayerBuilder, StoreData};
    use crate::world::net_event::{AddListing, PurchaseListing, SlotAsk};
    use libretrv_store::market::ListingState;
    use libretrv_world::market::MarketRefusal;

    const STONE: &str = "item/zq_stone";
    const FLUX: &str = "item/crafting/flux";
    const POUCH: &str = "item/consumable/credits250";
    const START: i64 = 1_793_793_600_000;
    let item = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let pouch = ItemDef {
        tradable: false,
        store_item: Some(StoreItem::Unlocker {
            category: "PATRON".into(),
            product: "TRADABLE_CREDITS_250_CONVEYANCE".into(),
        }),
        ..item(POUCH, "Items")
    };
    let items = vec![item(STONE, "Items"), item(FLUX, "Crafting"), pouch];
    let mut content =
        Arc::unwrap_or_clone(tables::placeholder()).with_items(ItemCatalog::from_items(items));
    content.auction.currencies = vec![FLUX.to_owned()];
    content.auction.whitelist = vec![POUCH.to_owned()];
    content.mastery = libretrv_content::tables::MasteryTable {
        deltas: vec![10; 21],
        level_rewards: vec![Vec::new(); 21],
        ..Default::default()
    };
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let classes = class_page();
    let players = PlayerBuilder::synthetic();
    let catalog = Catalog::load(
        classes,
        StoreData::builtin(),
        f.host.registry().content(),
        &players,
    );
    f.host.set_catalog(Arc::new(catalog.unwrap()));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    master(&mut f, alice, 20);
    master(&mut f, bob, 20);
    // A second listing slot, bought.
    let bought = serde_json::json!(1);
    let key = libretrv_world::market::BOUGHT_SLOTS_KEY;
    f.host
        .store_extra(&mut f.store, alice, key, &bought)
        .unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    let gifts = [
        (alice, ItemStack::new(STONE, 3)),
        (alice, ItemStack::new(POUCH, 1)),
        (alice, ItemStack::new(FLUX, 100)),
        (bob, ItemStack::new(FLUX, 2_000)),
    ];
    for (account, stack) in gifts {
        let grant = "inventory.grant";
        (f.host)
            .grant_items(
                &mut f.store,
                Actor::server(),
                grant,
                account,
                &[stack],
                "test",
            )
            .unwrap();
    }
    f.host.registry.set_wall_clock(Instant::now(), START);
    let credits = f.store.wallets().get(bob).unwrap().credits;
    drain(&mut to_alice);
    drain(&mut to_bob);

    let held = |f: &Fixture, session: u64, prefab: &str| {
        let inventory = f.host.registry().inventory(SessionId(session)).unwrap();
        inventory.count_of(prefab)
    };
    // What the store holds, which a host gone without a flush would load again.
    let stored = |f: &mut Fixture, account: AccountId, prefab: &str| -> u64 {
        let rows = f.store.items().load(account).unwrap();
        let rows = rows.into_iter().filter(|row| row.prefab == prefab);
        rows.map(|row| u64::from(row.count)).sum()
    };
    let answer = |told: &[RawMessage], name: &str| {
        let event = (told.iter())
            .filter_map(|m| wire::WorldNetEvent::from_raw(m).ok())
            .find(|event| event.event_name == name);
        net_event::parse_params(&event.unwrap().params.bytes).unwrap()
    };
    let text = |param: &Param| match param {
        Param::Text(text) => String::from_utf8(text.expose().clone()).unwrap(),
        other => panic!("a text: {other:?}"),
    };
    let list = |f: &mut Fixture, to_alice: &mut OutboxReader, slot, prefab: &str, count, price| {
        let (from, at) = {
            let inventory = f.host.registry().inventory(SessionId(1)).unwrap();
            let mut found = inventory
                .items()
                .filter(|(_, _, s)| s.item.prefab == prefab);
            let (kind, at, _) = found.next().unwrap();
            (kind, at)
        };
        let asked = AddListing {
            request: 5,
            slot,
            container: i64::from(from.index()),
            item_slot: i64::try_from(at).unwrap(),
            count,
            currency: FLUX.to_owned(),
            price,
        };
        (f.host)
            .add_listing(&mut f.store, SessionId(1), &asked, Instant::now())
            .unwrap();
        text(&answer(&drain(to_alice), "OnAddListingSuccess")[1])
    };
    let stone = list(&mut f, &mut to_alice, 0, STONE, 2, 1_000);
    let pouch = list(&mut f, &mut to_alice, 1, POUCH, 1, 500);
    // Each listing's fee of the client's curve, 25.
    assert_eq!(held(&f, 1, FLUX), 50);
    f.host
        .registry
        .set_wall_clock(Instant::now(), START + 61_000);

    // Bob buys the stones: 1,000 flux off, the two stones on, in the store as in play.
    let buy = |f: &mut Fixture, id: &str, item: &str, count, price| {
        let asked = PurchaseListing {
            request: 8,
            id: id.to_owned(),
            currency: FLUX.to_owned(),
            price,
            item: item.to_owned(),
            count,
        };
        (f.host).buy_listing(&mut f.store, SessionId(2), &asked, Instant::now())
    };
    let sold = buy(&mut f, &stone, STONE, 2, 1_000).unwrap();
    assert_eq!(
        sold,
        Some(Sold {
            seller: alice,
            id: stone.clone()
        })
    );
    let told = drain(&mut to_bob);
    let bought = answer(&told, "OnPurchaseListingSuccess");
    assert_eq!(
        (&bought[0], text(&bought[1])),
        (&Param::Int64(8), stone.clone())
    );
    assert_eq!((held(&f, 2, STONE), held(&f, 2, FLUX)), (2, 1_000));
    assert_eq!(
        (stored(&mut f, bob, STONE), stored(&mut f, bob, FLUX)),
        (2, 1_000)
    );
    assert_eq!(
        (stored(&mut f, alice, STONE), stored(&mut f, alice, FLUX)),
        (1, 50)
    );
    let listing = f.store.market().get(&stone).unwrap().unwrap();
    // Owed: the price, less the 10 % cut, plus the fee back.
    assert_eq!((listing.state, listing.owed), (ListingState::Sold, 925));
    // A second buy of it moves nothing.
    let again = buy(&mut f, &stone, STONE, 2, 1_000);
    assert_eq!(again, Err(MarketRefusal::Unavailable));
    assert_eq!(
        (stored(&mut f, bob, STONE), stored(&mut f, bob, FLUX)),
        (2, 1_000)
    );
    drain(&mut to_bob);
    drain(&mut to_alice);

    // Alice is told in one frame: her slot 0 sold, and OnListingPurchased.
    f.host.listing_sold(&mut f.store, alice, &stone);
    let frames = drain_frames(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("one frame: {frames:?}");
    };
    assert_eq!(text(&answer(frame, "OnListingPurchased")[0]), stone);
    let slot_0 = frame
        .iter()
        .filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID)
        .flat_map(update_components)
        .filter(|(wire, _)| *wire == 0x290)
        .find_map(|(_, body)| {
            let Some(Val::List(slots)) = ComponentView::parse_delta(0x290, &body).ok()?.get(0, 0)
            else {
                return None;
            };
            match slots.first() {
                Some(Val::Obj(slot)) => Some((slot.get(0, 6).cloned(), slot.get(0, 11).cloned())),
                _ => None,
            }
        });
    // What it made without the 25 fee, which the client adds.
    assert_eq!(slot_0, Some((Some(Val::Bool(true)), Some(Val::Int(900)))));

    // Her claim pays the 925 once, and frees the slot.
    let claim = (SlotAsk::Claim, 7, 0);
    (f.host)
        .listing_slot(&mut f.store, SessionId(1), claim, Instant::now())
        .unwrap();
    let claimed = answer(&drain(&mut to_alice), "OnClaimListingSuccess");
    assert_eq!(claimed[2], Param::Int(925));
    assert_eq!((held(&f, 1, FLUX), stored(&mut f, alice, FLUX)), (975, 975));
    assert_eq!(f.store.market().get(&stone).unwrap(), None);
    let twice = (f.host).listing_slot(&mut f.store, SessionId(1), claim, Instant::now());
    assert_eq!(twice, Err(MarketRefusal::BadSlot));
    assert_eq!(stored(&mut f, alice, FLUX), 975);

    // The Credit Pouch: 250 credits in Bob's wallet, its 0xA6 with the answer, no pouch.
    buy(&mut f, &pouch, POUCH, 1, 500).unwrap();
    let frames = drain_frames(&mut to_bob);
    let answered = frames.iter().find(|frame| {
        (frame.iter()).any(|m| {
            wire::WorldNetEvent::from_raw(m)
                .is_ok_and(|event| event.event_name == "OnPurchaseListingSuccess")
        })
    });
    let wallet_told = answered.unwrap().iter().any(|m| {
        m.type_id == wire::WorldEntityUpdate::TYPE_ID
            && update_components(m).iter().any(|(wire, _)| *wire == 0xA6)
    });
    assert!(wallet_told);
    assert_eq!(f.store.wallets().get(bob).unwrap().credits, credits + 250);
    assert_eq!((held(&f, 2, POUCH), stored(&mut f, bob, POUCH)), (0, 0));
    assert_eq!((held(&f, 2, FLUX), stored(&mut f, bob, FLUX)), (500, 500));
}
