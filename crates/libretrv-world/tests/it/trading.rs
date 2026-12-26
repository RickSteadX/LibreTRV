//! What trades and what lists, from the install's flags and auction files; the Escrow and the one
//! commit for every move between owners.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::Install;
use libretrv_content::tables::{
    Auction, GemTiers, ItemCatalog, ItemDef, Lockbox, Material, Prefab, Prefabs, UnlockRule,
    interaction_requirements, item_rarity, lockbox_rule,
};
use libretrv_store::{AccountId, ItemRow, ListingState, MovedStack, ObjectId, Store};
use libretrv_world::chests::{COMMUNITY_CHESTS, ChestMove};
use libretrv_world::inventory::{GearData, ItemData};
use libretrv_world::lootbox::{Karma, LootboxBook, LootboxData};

use libretrv_world::market::{ListingAsk, MarketRefusal, PurchaseAsk, Unlistable, listable};
use libretrv_world::trade::{
    CHAOS_TAGS, PostChange, Reason, TRADING_POST, TradeRefusal, TradingData, flag_override,
    post_mastery, tradable, transferable,
};
use libretrv_world::{
    BlockPos, ContainerKind, EntityId, GrantError, InventoryRequest, ItemStack, Outgoing, Position,
    Rotation, SessionId, WorldError, WorldEvent,
};

/// A wall clock for the decay tests: 2023-11-14.
const NOW: i64 = 1_700_000_000_000;

fn one(def: &ItemDef) -> ItemStack {
    ItemStack::new(def.path.clone(), 1)
}

/// The install's flags as the client's tests read them: f14, the rarity rule, the chaos tags, the
/// auction lists and the trading post's mastery need.
#[test]
fn install_marks_tradable_items() {
    let Some(root) = crate::common::install_root() else {
        return;
    };
    let install = Install::open(&root).unwrap();
    let items = ItemCatalog::load(&install).unwrap();
    let auction = Auction::load(&install).unwrap();
    let def = |path: &str| items.get(path).unwrap_or_else(|| panic!("{path}"));
    let trades = |path: &str| tradable(def(path), &one(def(path)), NOW);

    // f14, not the name: the twin keys, flux, every gem; the materials tab opened.
    assert!(trades("item/crafting/goldenkey"));
    assert!(!trades("item/crafting/goldenkey_notrade"));
    assert!(trades("item/crafting/flux"));
    let gems = items.items.iter().filter(|d| d.gem.is_some());
    assert!(gems.clone().count() > 0);
    assert!(
        gems.clone().all(|d| !tradable(d, &one(d), NOW)),
        "a gem trades"
    );
    // The materials tab (the currency bag: Currency and Crafting) trades by trading.yaml's
    // open_categories though its prefab says not (103-457: 248 of its 353 items). One above
    // Radiant1 with no 0x100 still counts as bound, as in the client's test (the Luxion token).
    let tab = |d: &&ItemDef| ContainerKind::for_category(&d.category) == ContainerKind::Currency;
    let opened = |d: &&ItemDef| flag_override(d) == Some(true);
    assert!(items.items.iter().filter(tab).filter(opened).count() > 0);
    // An event coin of category Items goes to the bag, not the tab, and stays bound.
    assert_eq!(def("item/currency/coin_bomb").category, "Items");
    assert!(!trades("item/currency/coin_bomb"));
    let materials = items.items.iter().filter(tab);
    let blocked = materials.filter(|d| !tradable(d, &one(d), NOW));
    assert!(
        blocked
            .clone()
            .all(|d| d.rarity > item_rarity::RADIANT1 && d.gear.is_none()),
        "{:?}",
        blocked.map(|d| &d.path).collect::<Vec<_>>()
    );

    // The chance boxes trade by trading.yaml's open_items, though 103-457 marks every Chaos Chest
    // untradable; a starter box and an auto-open box stay bound.
    assert!(!def("item/lootbox/chaoschest").tradable);
    for path in [
        "item/lootbox/chaoschest",
        "item/lootbox/chaoschest_notrade",
        "item/lootbox/gems/booster",
        "item/lootbox/geode/crystal_greater",
        "item/lootbox/dragon/generic_greater_notrade",
    ] {
        assert!(trades(path), "{path}");
    }
    assert!(!trades("item/lootbox/chaoschest_starter_notrade"));
    assert!(!trades("item/lootbox/event/xp_potion_weekly_autoconsume"));

    // No equippable gear trades, by trading.yaml's closed_item_types, though its prefab lets it:
    // a Radiant1 piece no more than a Stellar1 one.
    let closed = &TradingData::builtin().trade.closed_item_types;
    let piece = items
        .items
        .iter()
        .find(|d| d.tradable && d.gear.is_some() && d.equip.is_some());
    let piece = piece.unwrap();
    assert!(closed.contains(&piece.item_type));
    let rolled = |rarity| {
        one(piece).with_data(ItemData::Gear(GearData {
            rarity,
            ..GearData::default()
        }))
    };
    assert!(!tradable(piece, &rolled(item_rarity::RADIANT1), NOW));
    let gear = items.items.iter().filter(|d| closed.contains(&d.item_type));
    assert!(gear.clone().any(|d| d.tradable));
    assert!(gear.clone().all(|d| !tradable(d, &one(d), NOW)));

    // A chaos tag keeps an item out of a trade, not off the market's transferable test.
    let chaos = |d: &&ItemDef| {
        let tagged = d
            .tags
            .iter()
            .any(|t| CHAOS_TAGS.iter().any(|c| c.eq_ignore_ascii_case(t)));
        tagged && transferable(d, &one(d), NOW)
    };
    match items.items.iter().find(chaos) {
        Some(tagged) => assert!(!tradable(tagged, &one(tagged), NOW), "{}", tagged.path),
        None => eprintln!("no transferable chaos-tagged prefab in this install"),
    }

    // Listing: the whitelisted Credit Pouch though untradable; not the blacklisted Worldlink
    // Portal, nor equipment.
    let lists = |path: &str| listable(items.get(path), &one(def(path)), &auction, NOW);
    assert!(!def("item/consumable/credits250").tradable);
    assert_eq!(lists("item/consumable/credits250"), Ok(()));
    assert_eq!(lists("item/crafting/flux"), Ok(()));
    assert_eq!(
        lists("placeable/portal/specific_world"),
        Err(Unlistable::Blacklisted)
    );
    let gear = listable(Some(piece), &rolled(item_rarity::RADIANT1), &auction, NOW);
    assert_eq!(gear, Err(Unlistable::Untransferrable));
    assert_eq!(auction.currencies, ["item/crafting/flux"]);

    let post = interaction_requirements(&install, TRADING_POST).unwrap();
    assert_eq!(post_mastery(&post), Some(20));
}

/// The listing fee is the client's curve over the tax file (`FUN_14054c2f0`), and
/// the cut its 10 % truncated.
#[test]
fn listing_fee_follows_client() {
    let install = crate::common::install_root().map(|root| Install::open(&root).unwrap());
    let tax = match &install {
        Some(install) => Auction::load(install).unwrap().tax,
        None => Auction::default().tax,
    };
    let max_price = TradingData::builtin().market.max_price;
    let prices = [
        1, 1_000, 100_000, 1_000_000, 10_000_000, 20_000_000, max_price,
    ];
    let fees = prices.map(|price| tax.fee(price));
    assert_eq!(fees, [50, 50, 59, 164, 2_511, 10_941, 65_000]);
    assert_eq!((tax.cut(1_000), tax.cut(1)), (100, 0));
}

// The Escrow, and one commit for every move between owners

use crate::common::{Harness, joined_entity};

const STONE: &str = "item/zq_stone";
const SCROLL: &str = "item/zq_scroll";
const POTION: &str = "item/zq_potion";
const FLUX: &str = "item/zq_flux";
/// A chest that opens free, its every tier one stone.
const CHEST: &str = "item/lootbox/zq_chest";
const BAG: ContainerKind = ContainerKind::Adventure;

/// [`CHEST`]'s tables: each tier's one row a stone.
const CHEST_TABLES: &str = "
split: {src: ours, common: 86, uncommon: 13, rare: 1}
amounts: {src: ours, material: {common: [1, 1], uncommon: [1, 1], rare: [1, 1]}, other: [1, 1]}
tables:
  zq_common: {src: ours, rows: [{p: 1, item: item/zq_stone, n: [1, 1]}]}
  zq_uncommon: {src: ours, rows: [{p: 1, item: item/zq_stone, n: [1, 1]}]}
  zq_rare: {src: ours, rows: [{p: 1, item: item/zq_stone, n: [1, 1]}]}
";

/// A file-backed harness whose items are four bag items and [`CHEST`], and whose prefabs hold the
/// community chest, 16 slots as the install's, and the trading post.
fn on_file(path: &Path) -> Harness {
    let item = |path: &str| ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let free = UnlockRule {
        kind: lockbox_rule::FREE,
        tiers: (0, 2),
        costs: Vec::new(),
        step: 0,
        patron: 0,
    };
    let chest_box = ItemDef {
        category: "Items".into(),
        lockbox: Some(Box::new(Lockbox {
            rules: vec![free],
            tiers: ["zq_common", "zq_uncommon", "zq_rare"].map(str::to_owned),
        })),
        ..ItemDef::new(CHEST)
    };
    let mut items = [STONE, SCROLL, POTION, FLUX].map(item).to_vec();
    items.push(chest_box);
    items.push(ItemDef {
        category: "Crafting".into(),
        ..item(COIN)
    });
    let items = ItemCatalog::from_items(items);
    let tables = LootboxData::parse(CHEST_TABLES).unwrap();
    let book = LootboxBook::load(&items, &GemTiers::default(), &tables);
    let chest = Prefab {
        path: COMMUNITY_CHESTS[0].to_owned(),
        slots: Some(16),
        ..Default::default()
    };
    let post = Prefab {
        path: TRADING_POST.to_owned(),
        ..Default::default()
    };
    let content = Arc::unwrap_or_clone(crate::common::content())
        .with_items(items)
        .with_lootboxes(book)
        .with_prefabs(Prefabs::from_prefabs([chest, post]));
    let content = Arc::new(content);
    let factory = crate::common::flat_worlds(&content.blocks);
    Harness::with_factory(Store::open(path).unwrap(), content, Box::new(factory))
}

/// How many of each prefab the stored rows hold.
fn tally<'a>(rows: impl IntoIterator<Item = (&'a str, u32)>) -> BTreeMap<String, u64> {
    let mut counts = BTreeMap::new();
    for (prefab, count) in rows {
        *counts.entry(prefab.to_owned()).or_default() += u64::from(count);
    }
    counts
}

/// Every prefab two accounts and a chest hold in the store.
fn stored(store: &mut Store, accounts: [AccountId; 2], chest: ObjectId) -> BTreeMap<String, u64> {
    let mut rows = Vec::new();
    for account in accounts {
        rows.extend(
            store
                .items()
                .load(account)
                .unwrap()
                .into_iter()
                .map(|row| (row.prefab, row.count)),
        );
    }
    let chest = store.chest_items().load(chest).unwrap();
    rows.extend(chest.into_iter().map(|row| (row.prefab, row.count)));
    tally(rows.iter().map(|(prefab, count)| (prefab.as_str(), *count)))
}

/// Two hazards before one swap: a move noted but not flushed, and an item taken
/// from a community chest, unflushed.
#[test]
fn trade_before_flush_no_dupe() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trvd.db");
    let (alice, bob, chest_object, before);
    {
        let mut t = on_file(&path);
        (alice, bob) = (t.account("Alice"), t.account("Bob"));
        t.join(1, alice);
        t.join(2, bob);
        let surface = libretrv_world::provisional::FLAT_SURFACE_Y;
        let near = Position::new(40.5, surface as f32 + 1.0, 42.5);
        for session in [1, 2] {
            t.registry
                .move_player(SessionId(session), near, Rotation::default(), [0.0; 3])
                .unwrap();
        }
        let cell = BlockPos::new(40, surface + 1, 40);
        let placed = t
            .registry
            .place_object(&mut t.store, SessionId(1), COMMUNITY_CHESTS[0], cell, 0)
            .unwrap();
        let (chest, object) = (placed.object.entity.unwrap(), placed.object.id);
        chest_object = object;
        t.registry
            .grant_items(&mut t.store, alice, &[ItemStack::new(STONE, 1)], &[])
            .unwrap();
        t.registry
            .grant_items(&mut t.store, bob, &[ItemStack::new(SCROLL, 3)], &[])
            .unwrap();
        let now = Instant::now();
        let swap = |from, to| InventoryRequest::Swap {
            container: BAG,
            from,
            to,
            count: 1,
        };
        t.registry
            .inventory_request(SessionId(1), swap(0, 5), now, 1_000)
            .unwrap();
        let deposit = ChestMove::Deposit {
            from: BAG,
            at: 0,
            count: 3,
            target: None,
        };
        t.registry
            .chest_move(&mut t.store, SessionId(2), chest, deposit, now)
            .unwrap();
        t.registry.flush_all(&mut t.store).unwrap();
        // Noted, not flushed: Alice's stone 5 -> 9, and Bob's scrolls out of the chest.
        t.registry
            .inventory_request(SessionId(1), swap(5, 9), now, 1_000)
            .unwrap();
        let withdraw = ChestMove::Withdraw {
            at: 0,
            count: 3,
            to: Some(BAG),
            target: None,
        };
        t.registry
            .chest_move(&mut t.store, SessionId(2), chest, withdraw, now)
            .unwrap();
        let live = |t: &Harness| {
            let mut rows = Vec::new();
            for session in [1, 2] {
                let inventory = t.registry.inventory(SessionId(session)).unwrap();
                rows.extend(
                    inventory
                        .items()
                        .map(|(_, _, s)| (s.item.prefab.clone(), s.count)),
                );
            }
            let chest = t.registry.chest_of(object).unwrap();
            rows.extend(
                chest
                    .slots()
                    .flatten()
                    .map(|s| (s.item.prefab.clone(), s.count)),
            );
            tally(rows.iter().map(|(prefab, count)| (prefab.as_str(), *count)))
        };
        before = live(&t);
        assert_eq!(before, tally([(STONE, 1), (SCROLL, 3)]));

        // The swap: Alice's stone for Bob's three scrolls, in one commit.
        let (items, ids) = (
            t.registry.content().items.clone(),
            t.registry.entity_ids().clone(),
        );
        let gave_a = [MovedStack {
            prefab: STONE.into(),
            count: 1,
            data: None,
        }];
        let gave_b = [MovedStack {
            prefab: SCROLL.into(),
            count: 3,
            data: None,
        }];
        let (changes, _) = t
            .registry
            .commit_held(
                &mut t.store,
                &[SessionId(1), SessionId(2)],
                |sides| {
                    let [a, b] = sides else {
                        unreachable!("two sides")
                    };
                    let mut given_a = a.take(BAG, 9, 1)?;
                    let mut given_b = b.take(BAG, 0, 3)?;
                    given_a.merge(a.add(&ItemStack::new(SCROLL, 3), &items, &ids, 0)?);
                    given_b.merge(b.add(&ItemStack::new(STONE, 1), &items, &ids, 0)?);
                    Ok(vec![given_a, given_b])
                },
                |store, held| {
                    let gave: [&[MovedStack]; 2] = [&gave_a, &gave_b];
                    Ok(store
                        .trades()
                        .commit(held, [alice, bob], gave)
                        .map_err(WorldError::from)?)
                },
            )
            .unwrap();
        assert!(changes.iter().all(|change| change.online));
        assert_eq!(live(&t), before);
        // A crash: the registry dropped without a flush.
    }
    let mut store = Store::open(&path).unwrap();
    assert_eq!(stored(&mut store, [alice, bob], chest_object), before);
    let slots = |store: &mut Store, account| -> Vec<(u32, u32, String)> {
        let rows = store.items().load(account).unwrap();
        rows.into_iter()
            .map(|row| (row.container, row.slot, row.prefab))
            .collect()
    };
    let bag = BAG.index();
    assert_eq!(slots(&mut store, alice), [(bag, 0, SCROLL.to_owned())]);
    assert_eq!(slots(&mut store, bob), [(bag, 0, STONE.to_owned())]);
    assert!(store.chest_items().load(chest_object).unwrap().is_empty());
    assert_eq!(store.trades().recent(None, 10).unwrap().len(), 1);
}

/// The flush writes a world's chests and players in one transaction. When the player's rows
/// fail, a deposit into a community chest is stored neither in the chest nor out of the bag.
/// Once the store takes them again, it is stored as both.
#[test]
fn failed_chest_write_saves_neither() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trvd.db");
    let mut t = on_file(&path);
    let alice = t.account("Alice");
    t.join(1, alice);
    let surface = libretrv_world::provisional::FLAT_SURFACE_Y;
    let near = Position::new(40.5, surface as f32 + 1.0, 42.5);
    (t.registry)
        .move_player(SessionId(1), near, Rotation::default(), [0.0; 3])
        .unwrap();
    let cell = BlockPos::new(40, surface + 1, 40);
    let placed = t
        .registry
        .place_object(&mut t.store, SessionId(1), COMMUNITY_CHESTS[0], cell, 0)
        .unwrap();
    let (chest, object) = (placed.object.entity.unwrap(), placed.object.id);
    (t.registry)
        .grant_items(&mut t.store, alice, &[ItemStack::new(SCROLL, 3)], &[])
        .unwrap();
    t.registry.flush_all(&mut t.store).unwrap();
    let deposit = ChestMove::Deposit {
        from: BAG,
        at: 0,
        count: 3,
        target: None,
    };
    (t.registry)
        .chest_move(&mut t.store, SessionId(1), chest, deposit, Instant::now())
        .unwrap();
    // The store refuses Alice's emptied slot, as a failing disk would.
    let side = rusqlite::Connection::open(&path).unwrap();
    side.execute_batch(&format!(
        "CREATE TRIGGER zq_refuse BEFORE DELETE ON items WHEN OLD.account_id = {} \
         BEGIN SELECT RAISE(ABORT, 'zq refused'); END;",
        alice.0
    ))
    .unwrap();
    let in_store = |store: &mut Store| {
        let bag = store.items().load(alice).unwrap();
        let chest = store.chest_items().load(object).unwrap();
        let bag = bag.iter().map(|row| row.count).sum::<u32>();
        (bag, chest.iter().map(|row| row.count).sum::<u32>())
    };
    assert!(t.registry.flush_all(&mut t.store).is_err());
    assert_eq!(in_store(&mut t.store), (3, 0), "saved neither");
    side.execute_batch("DROP TRIGGER zq_refuse;").unwrap();
    t.registry.flush_all(&mut t.store).unwrap();
    assert_eq!(in_store(&mut t.store), (0, 3), "saved both");
}

/// What sits in a player's Escrow at a join goes back to its bag first, once; with a full bag it
/// stays in the Escrow, still once.
#[test]
fn escrow_returns_on_join() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trvd.db");
    let escrow = ContainerKind::Escrow;
    // Puts `count` of the bag's slot 0 into the Escrow, written at once (a test's commit).
    let offer = |t: &mut Harness, session: u64, count| {
        let (items, ids) = (
            t.registry.content().items.clone(),
            t.registry.entity_ids().clone(),
        );
        t.registry
            .commit_held(
                &mut t.store,
                &[SessionId(session)],
                |sides| Ok(vec![sides[0].into_escrow(BAG, 0, count, &items, &ids)?]),
                |store, held| {
                    for rows in held.players {
                        store
                            .items()
                            .write(rows.account, rows.filled, rows.emptied)
                            .map_err(WorldError::from)?;
                    }
                    Ok(())
                },
            )
            .unwrap();
    };
    let alice;
    {
        let mut t = on_file(&path);
        alice = t.account("Alice");
        t.join(1, alice);
        t.registry
            .grant_items(&mut t.store, alice, &[ItemStack::new(SCROLL, 4)], &[])
            .unwrap();
        offer(&mut t, 1, 4);
        let held = t.registry.inventory(SessionId(1)).unwrap();
        assert_eq!(
            held.container(escrow).unwrap().get(0).map(|s| s.count),
            Some(4)
        );
        // A crash with the offer in the Escrow.
    }
    let in_escrow = |store: &mut Store| -> u32 {
        let rows = store.items().load(alice).unwrap();
        rows.iter()
            .filter(|row| row.container == escrow.index())
            .map(|row| row.count)
            .sum()
    };
    {
        let mut t = on_file(&path);
        assert_eq!(in_escrow(&mut t.store), 4);
        t.join(1, alice);
        let held = t.registry.inventory(SessionId(1)).unwrap();
        assert_eq!(held.count_of(SCROLL), 4);
        assert_eq!(
            held.container(BAG).unwrap().get(0).map(|s| s.count),
            Some(4)
        );
        assert!(held.container(escrow).unwrap().get(0).is_none());
        // Into the Escrow again, then a bag filled to its last slot.
        offer(&mut t, 1, 4);
        let full = ItemStack::new(POTION, 150 * 9_999);
        t.registry
            .grant_items(&mut t.store, alice, &[full], &[])
            .unwrap();
        t.registry.flush_all(&mut t.store).unwrap();
    }
    let mut t = on_file(&path);
    t.join(1, alice);
    let held = t.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(held.count_of(SCROLL), 4);
    assert_eq!(
        held.container(escrow).unwrap().get(0).map(|s| s.count),
        Some(4)
    );
    t.registry.flush_all(&mut t.store).unwrap();
    assert_eq!(in_escrow(&mut t.store), 4);
    let scrolls = t.store.items().load(alice).unwrap();
    let scrolls: u32 = scrolls
        .iter()
        .filter(|row| row.prefab == SCROLL)
        .map(|row| row.count)
        .sum();
    assert_eq!(scrolls, 4);
}

/// A potion and ten flux moved within the bag, unflushed. Then the potion is spent as a pouch
/// is, its claim stored at once. The flux is paid for a stone as a progression's exchange is,
/// its status stored at once.
#[test]
fn spend_stored_with_prior_moves() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trvd.db");
    let alice;
    {
        let mut t = on_file(&path);
        alice = t.account("Alice");
        t.join(1, alice);
        let stacks = [ItemStack::new(POTION, 1), ItemStack::new(FLUX, 10)];
        t.registry
            .grant_items(&mut t.store, alice, &stacks, &[])
            .unwrap();
        t.registry.flush_all(&mut t.store).unwrap();
        for (from, to, count) in [(0, 9, 1), (1, 10, 10)] {
            let moved = InventoryRequest::Swap {
                container: BAG,
                from,
                to,
                count,
            };
            t.registry
                .inventory_request(SessionId(1), moved, Instant::now(), 0)
                .unwrap();
        }
        let held = t.registry.inventory(SessionId(1)).unwrap();
        let potion = held.container(BAG).unwrap().get(9).unwrap().item.id;
        let write = |store: &mut Store, filled: &[ItemRow], emptied: &[(u32, u32)]| {
            let written = store.items().write(alice, filled, emptied);
            written.map_err(|error| GrantError::World(error.into()))
        };
        let spent = (Some(potion), &[][..], &[][..], None);
        t.registry
            .grant_items_with(&mut t.store, alice, spent, &[], write)
            .unwrap();
        let flux = [Material {
            prefab: FLUX.to_owned(),
            count: 10,
        }];
        let status = serde_json::json!({"zq": 1});
        let paid = |store: &mut Store, filled: &[ItemRow], emptied: &[(u32, u32)]| {
            let extras = [("zq_status", &status)];
            let stored = (store.profile()).set_extras_with_items(alice, &extras, (filled, emptied));
            stored.map_err(|error| GrantError::World(error.into()))
        };
        let exchange = (&flux[..], &[ItemStack::new(STONE, 1)][..]);
        t.registry
            .exchange_items(&mut t.store, alice, exchange, &[], paid)
            .unwrap();
        // A crash: the registry dropped without a flush.
    }
    let mut store = Store::open(&path).unwrap();
    assert_eq!(stored_by(&mut store, &[alice]), tally([(STONE, 1)]));
    let meta = store.profile().load(alice).unwrap().meta.unwrap();
    let extra = meta.value.extra.unwrap();
    assert_eq!(extra["zq_status"], serde_json::json!({"zq": 1}));
}

// The trade's session at a post

/// Two players near each other in the hub of [`on_file`]'s store, and a trading post the first
/// placed: their accounts and entities, the post's entity and its cell.
struct AtPost {
    t: Harness,
    accounts: [AccountId; 2],
    entities: [EntityId; 2],
    post: EntityId,
    cell: BlockPos,
}

fn at_post(path: &Path) -> AtPost {
    let mut t = on_file(path);
    let accounts = [t.account("Alice"), t.account("Bob")];
    let entities = [1, 2].map(|session: u64| {
        let events = t.join(session, accounts[session as usize - 1]);
        joined_entity(&events, session)
    });
    let surface = libretrv_world::provisional::FLAT_SURFACE_Y;
    let near = Position::new(40.5, surface as f32 + 1.0, 42.5);
    for session in [1, 2] {
        t.registry
            .move_player(SessionId(session), near, Rotation::default(), [0.0; 3])
            .unwrap();
    }
    let cell = BlockPos::new(40, surface + 1, 40);
    let placed = t
        .registry
        .place_object(&mut t.store, SessionId(1), TRADING_POST, cell, 0)
        .unwrap();
    let post = placed.object.entity.unwrap();
    AtPost {
        t,
        accounts,
        entities,
        post,
        cell,
    }
}

/// Every prefab `accounts` hold in the store.
fn stored_by(store: &mut Store, accounts: &[AccountId]) -> BTreeMap<String, u64> {
    let mut rows = Vec::new();
    for &account in accounts {
        let held = store.items().load(account).unwrap();
        rows.extend(held.into_iter().map(|row| (row.prefab, row.count)));
    }
    tally(rows.iter().map(|(prefab, count)| (prefab.as_str(), *count)))
}

/// Every prefab both players hold in memory, their Escrows included.
fn live_by(t: &Harness) -> BTreeMap<String, u64> {
    let mut rows = Vec::new();
    for session in [1, 2] {
        let inventory = t.registry.inventory(SessionId(session)).unwrap();
        let held = inventory.items();
        rows.extend(held.map(|(_, _, slot)| (slot.item.prefab.clone(), slot.count)));
    }
    tally(rows.iter().map(|(prefab, count)| (prefab.as_str(), *count)))
}

/// The sessions told a trade end of `reason`, in order.
fn ended(events: &[Outgoing], reason: Reason) -> Vec<SessionId> {
    let of = |out: &&Outgoing| matches!(&out.event, WorldEvent::TradeEnded { reason: r, .. } if *r == reason);
    events.iter().filter(of).map(|out| out.to).collect()
}

/// Two players at a post trade a stone for 500 flux, the post kept while they do; after a crash
/// (the registry dropped without a flush) each holds what it received, and each item and the flux
/// exist once.
#[test]
fn a_trade_survives_a_crash_whole() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trvd.db");
    let (accounts, before);
    {
        let at = at_post(&path);
        let AtPost { mut t, post, .. } = at;
        accounts = at.accounts;
        let [alice, bob] = accounts;
        t.registry
            .grant_items(&mut t.store, alice, &[ItemStack::new(STONE, 1)], &[])
            .unwrap();
        t.registry
            .grant_items(&mut t.store, bob, &[ItemStack::new(FLUX, 500)], &[])
            .unwrap();
        t.registry.flush_all(&mut t.store).unwrap();
        before = stored_by(&mut t.store, &accounts);
        let start = Instant::now();
        for session in [1, 2] {
            t.registry
                .use_post(SessionId(session), post, 20, start)
                .unwrap();
        }
        // A post in use stays where it is.
        let pickup = t
            .registry
            .remove_object(&mut t.store, SessionId(1), at.cell, start);
        assert!(
            matches!(pickup, Err(WorldError::Trade(TradeRefusal::PostInUse))),
            "{pickup:?}"
        );
        t.registry
            .initiate_trade(SessionId(1), post, at.entities[1], start)
            .unwrap();
        t.registry
            .escrow_give(SessionId(1), BAG, 0, 1, start)
            .unwrap();
        t.registry
            .escrow_give(SessionId(2), BAG, 0, 500, start)
            .unwrap();
        for session in [1, 2] {
            t.registry.lock_trade(SessionId(session)).unwrap();
        }
        let early = t.registry.accept_trade(&mut t.store, SessionId(1), start);
        assert_eq!(early, Err(TradeRefusal::TooSoon));
        let later = start + Duration::from_secs(2);
        t.registry
            .accept_trade(&mut t.store, SessionId(1), later)
            .unwrap();
        let events = t
            .registry
            .accept_trade(&mut t.store, SessionId(2), later)
            .unwrap();
        assert_eq!(ended(&events, Reason::Done), [SessionId(1), SessionId(2)]);
        assert!(!t.registry.post_in_use(post));
        let held = |session| t.registry.inventory(SessionId(session)).unwrap();
        assert_eq!((held(1).count_of(FLUX), held(1).count_of(STONE)), (500, 0));
        assert_eq!((held(2).count_of(STONE), held(2).count_of(FLUX)), (1, 0));
        assert_eq!(live_by(&t), before);
        assert_eq!(t.store.trades().recent(None, 10).unwrap().len(), 1);
        // A crash: the registry dropped without a flush.
    }
    let mut store = Store::open(&path).unwrap();
    assert_eq!(stored_by(&mut store, &accounts), before);
    let [alice, bob] = accounts;
    assert_eq!(stored_by(&mut store, &[alice]), tally([(FLUX, 500)]));
    assert_eq!(stored_by(&mut store, &[bob]), tally([(STONE, 1)]));
    assert_eq!(store.trades().recent(None, 10).unwrap().len(), 1);
}

/// More of a currency than a slot of the Escrow holds goes into several, or none of it.
#[test]
fn big_offers_fill_several_slots() {
    let dir = tempfile::tempdir().unwrap();
    let AtPost {
        mut t,
        accounts: [alice, _],
        entities,
        post,
        ..
    } = at_post(&dir.path().join("trvd.db"));
    let (now, purse) = (Instant::now(), ContainerKind::Currency);
    t.registry
        .grant_items(&mut t.store, alice, &[ItemStack::new(COIN, 30_000)], &[])
        .unwrap();
    for session in [1, 2] {
        t.registry
            .use_post(SessionId(session), post, 20, now)
            .unwrap();
    }
    t.registry
        .initiate_trade(SessionId(1), post, entities[1], now)
        .unwrap();
    let too_many = t.registry.escrow_give(SessionId(1), purse, 0, 30_001, now);
    assert_eq!(
        too_many,
        Err(TradeRefusal::Refused(
            libretrv_world::InventoryRefusal::BadCount
        ))
    );
    t.registry
        .escrow_give(SessionId(1), purse, 0, 25_000, now)
        .unwrap();
    let held = t.registry.inventory(SessionId(1)).unwrap();
    let counts = |kind| {
        let slots = held.container(kind).unwrap().slots();
        slots.flatten().map(|slot| slot.count).collect::<Vec<u32>>()
    };
    assert_eq!(counts(ContainerKind::Escrow), [9_999, 9_999, 5_002]);
    assert_eq!(counts(purse), [5_000]);
}

/// An offer goes back to the bag at a cancel, the partner listed again; an offer a full bag keeps
/// in the Escrow blocks the next post use, and goes back once the bag has room.
#[test]
fn escrow_returns_on_cancel() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trvd.db");
    let AtPost {
        mut t,
        accounts: [alice, bob],
        entities,
        post,
        ..
    } = at_post(&path);
    let world = t.registry.world_of(SessionId(1)).unwrap();
    let now = Instant::now();
    t.registry
        .grant_items(&mut t.store, alice, &[ItemStack::new(SCROLL, 4)], &[])
        .unwrap();
    let bag_slot = |t: &Harness, prefab: &str| {
        let bag = t.registry.inventory(SessionId(1)).unwrap().container(BAG);
        let mut slots = bag.unwrap().slots();
        slots.position(|slot| slot.is_some_and(|s| s.item.prefab == prefab))
    };
    let offer = |t: &mut Harness| {
        for session in [1, 2] {
            t.registry
                .use_post(SessionId(session), post, 20, now)
                .unwrap();
        }
        t.registry
            .initiate_trade(SessionId(1), post, entities[1], now)
            .unwrap();
        let at = bag_slot(t, SCROLL).unwrap();
        t.registry
            .escrow_give(SessionId(1), BAG, at, 4, now)
            .unwrap();
    };
    let in_escrow = |t: &Harness| {
        let held = t.registry.inventory(SessionId(1)).unwrap();
        let escrow = held.container(ContainerKind::Escrow).unwrap();
        escrow.slots().flatten().map(|s| s.count).sum::<u32>()
    };
    let before = live_by(&t);

    offer(&mut t);
    assert_eq!(in_escrow(&t), 4);
    let events = t.registry.cancel_trade(SessionId(1), now);
    // No TradeTerminated at a cancel (`FUN_1407b2f30`): the entry's removal closes the
    // partner's window.
    let told = |pick: fn(&WorldEvent) -> bool| events.iter().any(|out| pick(&out.event));
    assert!(!told(|e| matches!(e, WorldEvent::TradeEnded { .. })));
    assert!(told(|e| {
        matches!(
            e,
            WorldEvent::TradePost {
                change: PostChange::Removed { .. },
                ..
            }
        )
    }));
    assert_eq!(in_escrow(&t), 4 - 4);
    assert!(bag_slot(&t, SCROLL).is_some());
    let views = t.registry.trade_posts(world);
    let listed: Vec<SessionId> = views[0].pending.iter().map(|(_, t)| t.session).collect();
    assert_eq!((listed, views[0].trades.len()), (vec![SessionId(2)], 0));
    assert_eq!(live_by(&t), before);

    // A full bag: the offer stays in the Escrow at the cancel, and the next use is refused.
    offer(&mut t);
    let bag = t.registry.inventory(SessionId(1)).unwrap().container(BAG);
    let free = bag.unwrap().slots().filter(|s| s.is_none()).count();
    let potions = u32::try_from(free).unwrap() * 9_999;
    t.registry
        .grant_items(&mut t.store, alice, &[ItemStack::new(POTION, potions)], &[])
        .unwrap();
    t.registry.cancel_trade(SessionId(1), now);
    assert_eq!(in_escrow(&t), 4);
    let refused = t.registry.use_post(SessionId(1), post, 20, now);
    assert_eq!(refused, Err(TradeRefusal::NoRoom));
    assert_eq!(in_escrow(&t), 4);
    let listed = |t: &Harness| {
        let views = t.registry.trade_posts(world);
        let mut pending = views.iter().flat_map(|view| &view.pending);
        pending.any(|(_, trader)| trader.session == SessionId(1))
    };
    assert!(!listed(&t));

    // Room again: the next use pours the offer back and lists the player.
    let at = bag_slot(&t, POTION).unwrap();
    t.registry
        .take_items(&mut t.store, alice, BAG, at, 9_999, &[])
        .unwrap();
    t.registry.use_post(SessionId(1), post, 20, now).unwrap();
    assert_eq!(in_escrow(&t), 0);
    assert!(bag_slot(&t, SCROLL).is_some() && listed(&t));
    let mut expected = before.clone();
    expected.insert(POTION.to_owned(), u64::from(potions - 9_999));
    let live = live_by(&t);
    assert_eq!(live, expected);
    // Every item once in the store too, after a flush and a reopen.
    t.registry.flush_all(&mut t.store).unwrap();
    drop(t);
    let mut store = Store::open(&path).unwrap();
    assert_eq!(stored_by(&mut store, &[alice, bob]), live);
}

/// The trade's states as the exe sets them (`FUN_1407b4250`): an accept needs no lock but more
/// than 1.5 s since the last change. A change puts the changer back to 0 and the partner's
/// accept back to LOCK IN, a lock kept. LOCK IN takes back an accept. A side locked in changes
/// its offer too, back to 0 (`FUN_1406cfe90`).
#[test]
fn offer_change_resets_accept() {
    use libretrv_world::trade::Accept::{Accepted, LockedIn, None as Open};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trvd.db");
    let AtPost {
        mut t,
        accounts: [alice, bob],
        entities,
        post,
        ..
    } = at_post(&path);
    let world = t.registry.world_of(SessionId(1)).unwrap();
    t.registry
        .grant_items(&mut t.store, alice, &[ItemStack::new(SCROLL, 4)], &[])
        .unwrap();
    t.registry
        .grant_items(&mut t.store, bob, &[ItemStack::new(FLUX, 500)], &[])
        .unwrap();
    let start = Instant::now();
    for session in [1, 2] {
        t.registry
            .use_post(SessionId(session), post, 20, start)
            .unwrap();
    }
    t.registry
        .initiate_trade(SessionId(1), post, entities[1], start)
        .unwrap();
    let states = |t: &Harness| {
        let views = t.registry.trade_posts(world);
        let [(_, a), (_, b)] = views[0].trades[0].sides;
        (a, b)
    };
    let slot = |t: &Harness, session: u64, prefab: &str| {
        let held = t.registry.inventory(SessionId(session)).unwrap();
        let mut slots = held.container(BAG).unwrap().slots();
        slots.position(|slot| slot.is_some_and(|s| s.item.prefab == prefab))
    };
    let at = slot(&t, 1, SCROLL).unwrap();
    t.registry
        .escrow_give(SessionId(1), BAG, at, 2, start)
        .unwrap();
    // Exactly 1.5 s is too soon; Bob accepts without locking past it.
    let wait = Duration::from_millis(1_500);
    let early = t
        .registry
        .accept_trade(&mut t.store, SessionId(2), start + wait);
    assert_eq!(early, Err(TradeRefusal::TooSoon));
    let later = start + Duration::from_secs(2);
    t.registry
        .accept_trade(&mut t.store, SessionId(2), later)
        .unwrap();
    assert_eq!(states(&t), (Open, Accepted));
    // Alice adds to her offer: Bob's accept goes back to LOCK IN.
    let at = slot(&t, 1, SCROLL).unwrap();
    t.registry
        .escrow_give(SessionId(1), BAG, at, 2, later)
        .unwrap();
    assert_eq!(states(&t), (Open, LockedIn));
    // A locked partner stays locked through a change; LOCK IN takes back an accept.
    let again = later + Duration::from_secs(2);
    t.registry
        .accept_trade(&mut t.store, SessionId(2), again)
        .unwrap();
    t.registry.lock_trade(SessionId(2)).unwrap();
    assert_eq!(states(&t), (Open, LockedIn));
    t.registry.escrow_take(SessionId(1), 0, 1, again).unwrap();
    assert_eq!(states(&t), (Open, LockedIn));
    // Alice locks in; Bob, locked in, offers flux: his side back to 0, hers kept.
    t.registry.lock_trade(SessionId(1)).unwrap();
    let at = slot(&t, 2, FLUX).unwrap();
    t.registry
        .escrow_give(SessionId(2), BAG, at, 100, again)
        .unwrap();
    assert_eq!(states(&t), (LockedIn, Open));
}

/// Alice offers a chest for Bob's 500 flux; both lock and Bob accepts. Her LOOT BOX open sent on
/// the offered chest (field 4 = 113, the Escrow) is refused: the offer stays as Bob accepted it, and
/// her accept gives him the chest.
#[test]
fn offered_item_is_locked() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trvd.db");
    let AtPost {
        mut t,
        accounts: [alice, bob],
        entities,
        post,
        ..
    } = at_post(&path);
    let grant = |t: &mut Harness, account, stack| {
        let granted = t.registry.grant_items(&mut t.store, account, &[stack], &[]);
        granted.unwrap();
    };
    grant(&mut t, alice, ItemStack::new(CHEST, 1));
    grant(&mut t, bob, ItemStack::new(FLUX, 500));
    let start = Instant::now();
    for session in [1, 2] {
        t.registry
            .use_post(SessionId(session), post, 20, start)
            .unwrap();
    }
    t.registry
        .initiate_trade(SessionId(1), post, entities[1], start)
        .unwrap();
    t.registry
        .escrow_give(SessionId(1), BAG, 0, 1, start)
        .unwrap();
    t.registry
        .escrow_give(SessionId(2), BAG, 0, 500, start)
        .unwrap();
    for session in [1, 2] {
        t.registry.lock_trade(SessionId(session)).unwrap();
    }
    let later = start + Duration::from_secs(2);
    t.registry
        .accept_trade(&mut t.store, SessionId(2), later)
        .unwrap();
    let offered = |t: &Harness| {
        let held = t.registry.inventory(SessionId(1)).unwrap();
        held.container(ContainerKind::Escrow)
            .unwrap()
            .get(0)
            .cloned()
    };
    let chest = offered(&t).unwrap();
    assert_eq!(chest.item.prefab, CHEST);

    let id = i64::try_from(chest.item.id.0).unwrap();
    let escrow = ContainerKind::Escrow.index();
    let karma = &mut Karma::new();
    let open = t.registry.open_box(
        SessionId(1),
        id,
        escrow,
        lockbox_rule::FREE,
        (karma, false),
        7,
    );
    let opened = |out: &Outgoing| matches!(out.event, WorldEvent::LockboxOpened { .. });
    assert!(!open.unwrap().iter().any(opened));
    assert_eq!(offered(&t), Some(chest));

    let events = t
        .registry
        .accept_trade(&mut t.store, SessionId(1), later)
        .unwrap();
    assert_eq!(ended(&events, Reason::Done), [SessionId(1), SessionId(2)]);
    let held = |session| t.registry.inventory(SessionId(session)).unwrap();
    assert_eq!((held(2).count_of(CHEST), held(2).count_of(FLUX)), (1, 0));
    assert_eq!((held(1).count_of(FLUX), held(1).count_of(STONE)), (500, 0));
}

// A buy and a claim, each one commit

/// The Marketplace's currency in [`on_market`]: a crafting item, as flux is.
const COIN: &str = "item/zq_coin";

/// [`on_file`]'s store and items, with [`COIN`] the auction files' one currency.
fn on_market(path: &Path) -> Harness {
    let item = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let items = ItemCatalog::from_items(vec![item(STONE, "Items"), item(COIN, "Crafting")]);
    let mut content = Arc::unwrap_or_clone(crate::common::content()).with_items(items);
    content.auction.currencies = vec![COIN.to_owned()];
    let content = Arc::new(content);
    let factory = crate::common::flat_worlds(&content.blocks);
    Harness::with_factory(Store::open(path).unwrap(), content, Box::new(factory))
}

/// Alice lists two of her three stones for 1,000 coins and Bob buys them; after a crash (the
/// registry dropped without a flush) the stones and the coins each exist once, the listing sold.
/// Her claim of the pay, crashed the same way, pays it once and frees the slot.
#[test]
fn buy_and_claim_survive_crash() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trvd.db");
    const ID: &str = "00000000-0000-4000-8000-000000000001";
    let start = Instant::now();
    let (accounts, coins);
    {
        let mut t = on_market(&path);
        accounts = [t.account("Alice"), t.account("Bob")];
        let [alice, bob] = accounts;
        t.join(1, alice);
        t.join(2, bob);
        t.registry.set_wall_clock(start, NOW);
        let gifts = [(alice, STONE, 3), (alice, COIN, 100), (bob, COIN, 2_000)];
        for (account, prefab, count) in gifts {
            let gift = [ItemStack::new(prefab, count)];
            t.registry
                .grant_items(&mut t.store, account, &gift, &[])
                .unwrap();
        }
        t.registry.flush_all(&mut t.store).unwrap();
        coins = 2_100;
        let held = t.registry.inventory(SessionId(1)).unwrap();
        let (from, at, _) = held
            .items()
            .find(|(_, _, s)| s.item.prefab == STONE)
            .unwrap();
        let ask = ListingAsk {
            slot: 0,
            item: Some((from, at)),
            count: 2,
            currency: COIN,
            price: 1_000,
        };
        let (listing, _) = t
            .registry
            .list_item(
                &mut t.store,
                SessionId(1),
                &ask,
                (20, 0),
                ID.to_owned(),
                start,
            )
            .unwrap();
        // The fee of the client's curve for 1,000, kept by the Marketplace until the sale.
        assert_eq!(listing.fee, 50);
        let ask = PurchaseAsk {
            id: ID,
            currency: COIN,
            price: 1_000,
            item: STONE,
            count: 2,
        };
        let shown = start + Duration::from_secs(61);
        t.registry
            .buy_listing(&mut t.store, SessionId(2), &ask, 20, None, shown)
            .unwrap();
        // A crash: the registry dropped without a flush.
    }
    let [alice, bob] = accounts;
    let mut store = Store::open(&path).unwrap();
    assert_eq!(
        stored_by(&mut store, &[alice]),
        tally([(STONE, 1), (COIN, 50)])
    );
    assert_eq!(
        stored_by(&mut store, &[bob]),
        tally([(STONE, 2), (COIN, 1_000)])
    );
    let sold = store.market().get(ID).unwrap().unwrap();
    // Owed: the price less the 10 % cut, plus the fee back; every coin once.
    assert_eq!((sold.state, sold.owed), (ListingState::Sold, 950));
    assert_eq!(50 + 1_000 + 950 + 100, coins);
    drop(store);
    {
        let mut t = on_market(&path);
        t.join(1, alice);
        let later = start + Duration::from_secs(120);
        t.registry.set_wall_clock(start, NOW);
        t.registry
            .claim_listing(&mut t.store, SessionId(1), 0, later)
            .unwrap();
        let again = t
            .registry
            .claim_listing(&mut t.store, SessionId(1), 0, later);
        assert_eq!(again.unwrap_err(), MarketRefusal::BadSlot);
        // A crash again.
    }
    let mut store = Store::open(&path).unwrap();
    assert_eq!(
        stored_by(&mut store, &[alice]),
        tally([(STONE, 1), (COIN, 1_000)])
    );
    assert_eq!(
        stored_by(&mut store, &[bob]),
        tally([(STONE, 2), (COIN, 1_000)])
    );
    assert!(store.market().get(ID).unwrap().is_none());
    assert!(store.market().of_seller(alice).unwrap().is_empty());
}

/// A unique item (carry limit 1, the hub entry's `ItemRestrictionService` row) its taker holds
/// already. The trade's swap ends it, reason 2 and cause the limit, nothing moved. A buy of it
/// is refused with code 4, as the client's own confirmation refuses it, but passes once the
/// buyer is staff.
#[test]
fn refuses_capped_unique() {
    use libretrv_world::item_limits::ItemLimits;

    let dir = tempfile::tempdir().unwrap();
    let unique = |item: &str| ItemLimits::new([(item.to_owned(), 1, 0)]);
    let at = at_post(&dir.path().join("trade.db"));
    let AtPost { mut t, post, .. } = at;
    t.registry.set_item_limits(unique(SCROLL));
    for account in at.accounts {
        t.registry
            .grant_items(&mut t.store, account, &[ItemStack::new(SCROLL, 1)], &[])
            .unwrap();
    }
    let start = Instant::now();
    for session in [1, 2] {
        t.registry
            .use_post(SessionId(session), post, 20, start)
            .unwrap();
    }
    t.registry
        .initiate_trade(SessionId(1), post, at.entities[1], start)
        .unwrap();
    t.registry
        .escrow_give(SessionId(1), BAG, 0, 1, start)
        .unwrap();
    for session in [1, 2] {
        t.registry.lock_trade(SessionId(session)).unwrap();
    }
    let later = start + Duration::from_secs(2);
    t.registry
        .accept_trade(&mut t.store, SessionId(2), later)
        .unwrap();
    let events = t
        .registry
        .accept_trade(&mut t.store, SessionId(1), later)
        .unwrap();
    let causes: Vec<_> = (events.iter())
        .filter_map(|out| match &out.event {
            WorldEvent::TradeEnded { reason, cause, .. } => Some((*reason, *cause)),
            _ => None,
        })
        .collect();
    let over = (Reason::Failed, Some(TradeRefusal::OverLimit));
    assert_eq!(causes, [over, over]);
    let held = |t: &Harness, session| {
        let inventory = t.registry.inventory(SessionId(session)).unwrap();
        inventory.count_of(SCROLL)
    };
    assert_eq!((held(&t, 1), held(&t, 2)), (1, 1));

    // On the Marketplace: Bob holds the one stone he may, and Alice's listing of one is refused
    // him, nothing paid.
    const ID: &str = "00000000-0000-4000-8000-000000000002";
    let mut t = on_market(&dir.path().join("market.db"));
    t.registry.set_item_limits(unique(STONE));
    let [alice, bob] = [t.account("Alice"), t.account("Bob")];
    t.join(1, alice);
    t.join(2, bob);
    t.registry.set_wall_clock(start, NOW);
    let gifts = [
        (alice, STONE, 1),
        (alice, COIN, 100),
        (bob, STONE, 1),
        (bob, COIN, 100),
    ];
    for (account, prefab, count) in gifts {
        let gift = [ItemStack::new(prefab, count)];
        t.registry
            .grant_items(&mut t.store, account, &gift, &[])
            .unwrap();
    }
    let (from, at, _) = (t.registry.inventory(SessionId(1)).unwrap().items())
        .find(|(_, _, s)| s.item.prefab == STONE)
        .unwrap();
    let ask = ListingAsk {
        slot: 0,
        item: Some((from, at)),
        count: 1,
        currency: COIN,
        price: 10,
    };
    t.registry
        .list_item(
            &mut t.store,
            SessionId(1),
            &ask,
            (20, 0),
            ID.to_owned(),
            start,
        )
        .unwrap();
    let ask = PurchaseAsk {
        id: ID,
        currency: COIN,
        price: 10,
        item: STONE,
        count: 1,
    };
    let shown = start + Duration::from_secs(61);
    let bought = (t.registry).buy_listing(&mut t.store, SessionId(2), &ask, 20, None, shown);
    assert_eq!(bought.unwrap_err(), MarketRefusal::OverLimit);
    assert_eq!(MarketRefusal::OverLimit.code(), 4);
    let bob_holds = t.registry.inventory(SessionId(2)).unwrap();
    assert_eq!(
        (bob_holds.count_of(STONE), bob_holds.count_of(COIN)),
        (1, 100)
    );
    // Made staff, privilege 400, he takes it, as his client lets him (`FUN_14076a080`).
    t.registry.set_privilege(bob, 400);
    let bought = (t.registry).buy_listing(&mut t.store, SessionId(2), &ask, 20, None, shown);
    assert!(bought.is_ok(), "{bought:?}");
    let bob_holds = t.registry.inventory(SessionId(2)).unwrap();
    assert_eq!(
        (bob_holds.count_of(STONE), bob_holds.count_of(COIN)),
        (2, 90)
    );
}

/// A Marketplace buy of three of an `auctionautoconsume` potion uses one at once, its use's
/// effect put on the buyer, and bags the other two. A dead buyer's stays whole.
#[test]
fn potion_stack_applies_one() {
    use libretrv_content::tables::{Effect, EffectBase, EffectDetail, Modifier, StatEffect};
    use libretrv_world::market::AUTO_CONSUME;

    const ID: &str = "00000000-0000-4000-8000-000000000003";
    const SECOND: &str = "00000000-0000-4000-8000-000000000004";
    const BREW: &str = "effects/zq_potion_brew";
    let dir = tempfile::tempdir().unwrap();
    let item = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let potion = ItemDef {
        tags: vec![AUTO_CONSUME.to_owned()],
        spawns: vec![BREW.to_owned()],
        ..item(POTION, "Items")
    };
    let items = ItemCatalog::from_items(vec![potion, item(COIN, "Crafting")]);
    // A 4-hour stat effect, as a mysticism potion's own.
    let modifier = Modifier {
        stat: 0,
        op: 0,
        amount: 0.01,
        label: "zq_potion".into(),
        flags: 1,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    };
    let base = EffectBase {
        world_check: true,
        duration: 14_400.0,
        player_factor: 1.0,
        unique: true,
        immunity: Vec::new(),
        removable: false,
        factor: 1.0,
    };
    let stats = StatEffect {
        modifiers: vec![modifier],
        holder_is_source: false,
    };
    let brew = Prefab {
        path: BREW.into(),
        components: vec![0x110],
        effect: Some(Effect {
            component: 0x110,
            base,
            detail: EffectDetail::Stats(stats),
        }),
        ..Prefab::default()
    };
    let mut content = Arc::unwrap_or_clone(crate::common::content())
        .with_items(items)
        .with_prefabs(Prefabs::from_prefabs([brew]));
    content.auction.currencies = vec![COIN.to_owned()];
    let content = Arc::new(content);
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = Store::open(dir.path().join("trvd.db")).unwrap();
    let mut t = Harness::with_factory(store, content, Box::new(factory));
    let [alice, bob] = [t.account("Alice"), t.account("Bob")];
    t.join(1, alice);
    let bob_entity = joined_entity(&t.join(2, bob), 2);
    let start = Instant::now();
    t.registry.set_wall_clock(start, NOW);
    let gifts = [(alice, POTION, 3), (alice, COIN, 100), (bob, COIN, 100)];
    for (account, prefab, count) in gifts {
        let gift = [ItemStack::new(prefab, count)];
        t.registry
            .grant_items(&mut t.store, account, &gift, &[])
            .unwrap();
    }
    let (from, at, _) = (t.registry.inventory(SessionId(1)).unwrap().items())
        .find(|(_, _, s)| s.item.prefab == POTION)
        .unwrap();
    let listed = ListingAsk {
        slot: 0,
        item: Some((from, at)),
        count: 3,
        currency: COIN,
        price: 30,
    };
    t.registry
        .list_item(
            &mut t.store,
            SessionId(1),
            &listed,
            (20, 0),
            ID.to_owned(),
            start,
        )
        .unwrap();
    let ask = PurchaseAsk {
        id: ID,
        currency: COIN,
        price: 30,
        item: POTION,
        count: 3,
    };
    let shown = start + Duration::from_secs(61);
    let (sold, events) = t
        .registry
        .buy_listing(&mut t.store, SessionId(2), &ask, 20, None, shown)
        .unwrap();
    assert_eq!((sold.state, sold.count), (ListingState::Sold, 3));
    let bags = t.registry.inventory(SessionId(2)).unwrap();
    assert_eq!((bags.count_of(POTION), bags.count_of(COIN)), (2, 70));
    let brewed: Vec<_> = (events.iter())
        .filter_map(|out| match &out.event {
            WorldEvent::EffectAdded { holder, prefab, .. } => Some((*holder, prefab.as_str())),
            _ => None,
        })
        .collect();
    assert!(brewed.contains(&(bob_entity, BREW)), "{brewed:?}");

    // Dead at his next buy, Bob uses none of it and bags it whole.
    (t.registry)
        .claim_listing(&mut t.store, SessionId(1), 0, shown)
        .unwrap();
    let gift = [ItemStack::new(POTION, 1)];
    (t.registry.grant_items(&mut t.store, alice, &gift, &[])).unwrap();
    let (from, at, _) = (t.registry.inventory(SessionId(1)).unwrap().items())
        .find(|(_, _, s)| s.item.prefab == POTION)
        .unwrap();
    let listed = ListingAsk {
        item: Some((from, at)),
        count: 1,
        ..listed
    };
    let id = SECOND.to_owned();
    (t.registry)
        .list_item(&mut t.store, SessionId(1), &listed, (20, 0), id, shown)
        .unwrap();
    let later = shown + Duration::from_secs(61);
    t.registry.kill_player(SessionId(2), later).unwrap();
    let ask = PurchaseAsk {
        id: SECOND,
        count: 1,
        ..ask
    };
    (t.registry)
        .buy_listing(&mut t.store, SessionId(2), &ask, 20, None, later)
        .unwrap();
    let bags = t.registry.inventory(SessionId(2)).unwrap();
    assert_eq!((bags.count_of(POTION), bags.count_of(COIN)), (3, 40));
}
