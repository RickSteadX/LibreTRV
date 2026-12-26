//! Trades and the Marketplace (`trade_log`, `market_listings`, `market_log`, schema version 19):
//! each change is one transaction with the held item rows and chest slots it is given.

use std::path::{Path, PathBuf};

use libretrv_store::{
    AccountId, ChestRow, ChestStorage, Currency, Expect, Held, HeldChest, HeldRows, ItemRow,
    Listing, ListingState, MarketError, MovedStack, NewObject, NewWorld, ObjectId, Query, Store,
    StoreError, WorldKind,
};
use serde_json::json;

use crate::common::*;

/// The bag's registry index, as libretrv-world names it.
const BAG: u32 = 203;
const FLUX: &str = "item/crafting/flux";

fn row(slot: u32, prefab: &str, count: u32) -> ItemRow {
    ItemRow {
        container: BAG,
        slot,
        prefab: prefab.into(),
        count,
        data: None,
    }
}

fn rows<'a>(account: AccountId, filled: &'a [ItemRow], emptied: &'a [(u32, u32)]) -> HeldRows<'a> {
    HeldRows {
        account,
        filled,
        emptied,
    }
}

/// A file store in a temp dir with `n` allow-listed accounts.
fn file_store(n: usize) -> (tempfile::TempDir, PathBuf, Store, Vec<AccountId>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trvd.db");
    let mut store = Store::open(&path).unwrap();
    let accounts = (0..n)
        .map(|i| {
            let glyph = format!("90000000{i}");
            store.accounts().allow(admin(), &glyph, None).unwrap().id
        })
        .collect();
    (dir, path, store, accounts)
}

/// A count of `path`'s rows that `sql` selects, through a second connection.
fn count(path: &Path, sql: &str) -> i64 {
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.query_row(sql, [], |row| row.get(0)).unwrap()
}

fn listing(id: &str, seller: AccountId, slot: u32, prefab: &str, count: u32) -> Listing {
    Listing {
        id: format!("{id:0>36}"),
        seller,
        slot,
        prefab: prefab.into(),
        count,
        data: Some(json!({ "decay": [] })),
        currency: FLUX.into(),
        price: 1_000,
        fee: 25,
        listed_at: 1_000,
        ends_at: 1_000 + 7 * 86_400_000,
        state: ListingState::Open,
        buyer: None,
        sold_at: None,
        owed: 0,
    }
}

/// A trade whose held state holds a bad row writes nothing: not the first side's rows, not the
/// chest's slot, no `trade_log` and no audit row, before or after a reopen. A good one writes all.
#[test]
fn failed_trade_commit_writes_nothing() {
    let (_dir, path, mut store, accounts) = file_store(2);
    let [alice, bob] = [accounts[0], accounts[1]];
    let hub = store
        .worlds()
        .create(admin(), &NewWorld::new("hub", WorldKind::Hub))
        .unwrap()
        .id;
    let chest: ObjectId = store
        .objects()
        .place(
            hub,
            &NewObject {
                path: "placeable/chest/zq_chest".into(),
                pos: [0, 80, 0],
                rotation: 0,
                owner: None,
                item: None,
                tilt: 0,
            },
        )
        .unwrap()
        .id;
    let key = row(0, "item/zq_goldenkey", 1);
    let flux = row(0, FLUX, 100);
    let potion = ChestRow {
        slot: 0,
        prefab: "item/zq_potion".into(),
        count: 3,
        data: None,
    };
    store
        .items()
        .write(alice, std::slice::from_ref(&key), &[])
        .unwrap();
    store
        .items()
        .write(bob, std::slice::from_ref(&flux), &[])
        .unwrap();
    store
        .chest_items()
        .write(chest, std::slice::from_ref(&potion), &[])
        .unwrap();
    let audited = audit_rows(&mut store).len();
    let gave = [
        vec![MovedStack {
            prefab: key.prefab.clone(),
            count: 1,
            data: None,
        }],
        vec![MovedStack {
            prefab: FLUX.into(),
            count: 100,
            data: None,
        }],
    ];
    let gave = [gave[0].as_slice(), gave[1].as_slice()];
    // Alice took the chest's potion before the trade (unflushed), and each gets the other's stack.
    let alice_after = [flux.clone(), row(1, "item/zq_potion", 3)];
    let bob_after = [key.clone()];
    let bad_bob = [row(0, "item/zq_goldenkey", 0)];
    let bad_chest = [ChestRow {
        count: 0,
        ..potion.clone()
    }];
    let emptied_chest = [0];
    let cases = [
        (&bad_bob[..], &[][..], &emptied_chest[..]),
        (&bob_after[..], &bad_chest[..], &[][..]),
    ];
    for (bob_rows, chest_filled, chest_emptied) in cases {
        let players = [rows(alice, &alice_after, &[]), rows(bob, bob_rows, &[])];
        let chests = [HeldChest {
            storage: ChestStorage::Placed(chest),
            filled: chest_filled,
            emptied: chest_emptied,
        }];
        let held = Held {
            players: &players,
            chests: &chests,
        };
        let err = store
            .trades()
            .commit(&held, [alice, bob], gave)
            .unwrap_err();
        assert!(matches!(err, StoreError::InvalidInput(_)), "{err}");
        drop(store);
        store = Store::open(&path).unwrap();
        assert_eq!(
            store.items().load(alice).unwrap(),
            std::slice::from_ref(&key)
        );
        assert_eq!(
            store.items().load(bob).unwrap(),
            std::slice::from_ref(&flux)
        );
        assert_eq!(
            store.chest_items().load(chest).unwrap(),
            std::slice::from_ref(&potion)
        );
        assert!(store.trades().recent(None, 10).unwrap().is_empty());
        assert_eq!(audit_rows(&mut store).len(), audited);
    }

    let players = [rows(alice, &alice_after, &[]), rows(bob, &bob_after, &[])];
    let chests = [HeldChest {
        storage: ChestStorage::Placed(chest),
        filled: &[],
        emptied: &emptied_chest,
    }];
    let held = Held {
        players: &players,
        chests: &chests,
    };
    let id = store.trades().commit(&held, [alice, bob], gave).unwrap();
    drop(store);
    let mut store = Store::open(&path).unwrap();
    assert_eq!(store.items().load(alice).unwrap(), alice_after);
    assert_eq!(store.items().load(bob).unwrap(), bob_after);
    assert!(store.chest_items().load(chest).unwrap().is_empty());
    let trades = store.trades().recent(Some(bob), 10).unwrap();
    assert_eq!(trades.len(), 1);
    assert_eq!((trades[0].id, trades[0].between), (id, [alice, bob]));
    assert_eq!(trades[0].gave[1][0].count, 100);
    let audit = audit_rows(&mut store);
    let last = audit.last().unwrap();
    assert_eq!(last.action, "trade.done");
    assert_eq!(
        last.note.as_deref(),
        Some(format!("with account:{bob}, gave 1 stacks, got 1").as_str())
    );
}

/// Two buys of one listing: the first sells it, the second is `Taken` and writes none of its
/// buyer's rows; one `sold` row. A Credit Pouch bought with its credit lands in the wallet with
/// one ledger row, in the buy's transaction.
#[test]
fn a_listing_is_bought_once() {
    let (_dir, path, mut store, accounts) = file_store(3);
    let [alice, bob, carol] = [accounts[0], accounts[1], accounts[2]];
    let ore = row(0, "item/zq_ore", 50);
    store
        .items()
        .write(alice, std::slice::from_ref(&ore), &[])
        .unwrap();
    for buyer in [bob, carol] {
        store
            .items()
            .write(buyer, &[row(0, FLUX, 5_000)], &[])
            .unwrap();
    }
    let up = listing("a1", alice, 0, &ore.prefab, 50);
    let players = [rows(alice, &[], &[(BAG, 0)])];
    let held = Held {
        players: &players,
        chests: &[],
    };
    store.market().list(&held, &up).unwrap();
    assert!(store.items().load(alice).unwrap().is_empty());
    // Others find it once it shows; its seller does not.
    let ores = [up.prefab.clone()];
    let search = |viewer, shown_before| Query {
        currency: Some(FLUX),
        items: &ores,
        shown_before,
        now: 2_000_000,
        viewer,
        limit: 200,
    };
    let found = |store: &mut Store, query| store.market().search(&query).unwrap().len();
    assert_eq!(found(&mut store, search(carol, 999)), 0);
    assert_eq!(found(&mut store, search(alice, 1_000)), 0);
    assert_eq!(found(&mut store, search(carol, 1_000)), 1);
    // The items' order applies before the limit, whatever the prefabs' own; the prices are
    // per item over every listing found.
    let ab = listing("a3", alice, 2, "item/zq_ab", 4);
    store.market().list(&Held::default(), &ab).unwrap();
    let both = [up.prefab.clone(), ab.prefab.clone()];
    let first = Query {
        items: &both,
        limit: 1,
        ..search(carol, 1_000)
    };
    let first = store.market().search(&first).unwrap();
    assert_eq!(
        first.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(),
        [up.id.as_str()]
    );
    let prices = store.market().prices(&search(carol, 1_000)).unwrap();
    assert_eq!(prices, Some((1, [20.0; 3])));
    let none = store.market().prices(&search(alice, 1_000)).unwrap();
    assert_eq!(none, None);

    let expect = |buyer| Expect {
        buyer,
        prefab: "item/zq_ore",
        count: 50,
        price: 1_000,
        currency: FLUX,
    };
    let now = 2_000_000;
    let bought = [row(0, FLUX, 4_000), row(1, "item/zq_ore", 50)];
    for (buyer, first) in [(bob, true), (carol, false)] {
        let players = [rows(buyer, &bought, &[])];
        let held = Held {
            players: &players,
            chests: &[],
        };
        let sold = store
            .market()
            .buy(&held, &up.id, &expect(buyer), 100, now, None);
        if first {
            let sold = sold.unwrap();
            assert_eq!(sold.state, ListingState::Sold);
            assert_eq!((sold.buyer, sold.owed), (Some(bob), 1_000 - 100 + 25));
        } else {
            let err = sold.unwrap_err();
            assert!(
                matches!(err, StoreError::Market(MarketError::Taken)),
                "{err}"
            );
        }
    }
    assert_eq!(store.items().load(bob).unwrap(), bought);
    assert_eq!(store.items().load(carol).unwrap(), [row(0, FLUX, 5_000)]);
    let sold_rows = "SELECT count(*) FROM market_log WHERE event = 'sold'";
    assert_eq!(count(&path, sold_rows), 1);

    let pouch = listing("a2", alice, 1, "item/consumable/credits250", 1);
    store.market().list(&Held::default(), &pouch).unwrap();
    let paid = [row(0, FLUX, 4_000)];
    let players = [rows(carol, &paid, &[])];
    let held = Held {
        players: &players,
        chests: &[],
    };
    let expect = Expect {
        prefab: "item/consumable/credits250",
        count: 1,
        ..expect(carol)
    };
    let credit = Some((Currency::Credits, 250));
    store
        .market()
        .buy(&held, &pouch.id, &expect, 100, now, credit)
        .unwrap();
    assert_eq!(store.wallets().get(carol).unwrap().credits, 250);
    assert_eq!(store.items().load(carol).unwrap(), paid);
    let ledger = "SELECT count(*) FROM wallet_ledger WHERE reason = 'market'";
    assert_eq!(count(&path, ledger), 1);
    assert_eq!(count(&path, sold_rows), 2);
}

/// A profile reset removes the account's listings, and its snapshot holds them.
#[test]
fn a_profile_reset_takes_the_listings() {
    let (_dir, _path, mut store, accounts) = file_store(1);
    let alice = accounts[0];
    let up = listing("b1", alice, 3, "item/zq_ore", 7);
    store.market().list(&Held::default(), &up).unwrap();
    assert_eq!(
        store.market().of_seller(alice).unwrap(),
        std::slice::from_ref(&up)
    );

    let report = store.profile().reset(admin(), alice).unwrap();
    assert_eq!(report.listings, 1);
    assert!(store.market().of_seller(alice).unwrap().is_empty());
    let snapshots = store.profile().snapshots(alice).unwrap();
    let snapshot: serde_json::Value =
        serde_json::from_str(&snapshots.last().unwrap().snapshot_json).unwrap();
    let listings = snapshot["market_listings"].as_array().unwrap();
    assert_eq!(listings.len(), 1);
    assert_eq!(listings[0]["id"], json!(up.id));
    assert_eq!(listings[0]["slot"], json!(3));
}

/// A restore puts a snapshot's listings, titles and name colours back in place of the ones the
/// account has. A stack listed after the snapshot is not both listed and in the bag, and a listing
/// bought since comes back sold, claimed or not.
#[test]
fn a_restore_puts_listings_and_titles_back() {
    let (_dir, _path, mut store, accounts) = file_store(2);
    let [alice, bob] = [accounts[0], accounts[1]];
    let ore = row(0, "item/zq_ore", 50);
    store
        .items()
        .write(alice, std::slice::from_ref(&ore), &[])
        .unwrap();
    store.titles().grant(alice, "zq_title", 5).unwrap();
    store.titles().grant_colour(alice, 3, 9_000).unwrap();
    let titles = store.titles().list(alice).unwrap();
    let in_bag = store.profile().reset(admin(), alice).unwrap().snapshot;
    let restore = |store: &mut Store, snapshot| {
        store.profile().restore(admin(), alice, snapshot).unwrap();
        store.market().of_seller(alice).unwrap()
    };
    assert!(restore(&mut store, in_bag).is_empty());
    assert_eq!(store.titles().list(alice).unwrap(), titles);
    assert_eq!(store.titles().colours(alice).unwrap(), [(3, 9_000)]);

    let up = listing("a1", alice, 0, &ore.prefab, 50);
    let players = [rows(alice, &[], &[(BAG, 0)])];
    let held = Held {
        players: &players,
        chests: &[],
    };
    store.market().list(&held, &up).unwrap();
    let listed = store.profile().reset(admin(), alice).unwrap().snapshot;
    assert!(restore(&mut store, in_bag).is_empty());
    assert_eq!(store.items().load(alice).unwrap(), [ore]);
    assert_eq!(restore(&mut store, listed), std::slice::from_ref(&up));
    assert!(store.items().load(alice).unwrap().is_empty());

    let expect = Expect {
        buyer: bob,
        prefab: &up.prefab,
        count: 50,
        price: 1_000,
        currency: FLUX,
    };
    let sold = (store.market())
        .buy(&Held::default(), &up.id, &expect, 100, 2_000_000, None)
        .unwrap();
    let owed = |listings: &[Listing]| {
        let of = |listing: &Listing| (listing.state, listing.buyer, listing.owed);
        listings.iter().map(of).collect::<Vec<_>>()
    };
    let wanted = [(ListingState::Sold, Some(bob), sold.owed)];
    assert_eq!(owed(&restore(&mut store, listed)), wanted);
    (store.market())
        .claim(&Held::default(), alice, &up.id, sold.owed)
        .unwrap();
    assert_eq!(owed(&restore(&mut store, listed)), wanted);
}
