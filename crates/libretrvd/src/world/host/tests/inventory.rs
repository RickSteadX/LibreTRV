//! Held blocks, inventory changes and requests, and bought classes.

use super::*;

#[test]
fn held_block_and_gear_bound() {
    use libretrv_entity::{ComponentView, Val};

    // The fixture's players hold what a new player holds: every class's starter weapon at its
    // class's weapon slot and the generic blocks in the build bag.
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    let session = SessionId(1);
    let class = f
        .host
        .player_profile(&mut f.store, session)
        .unwrap()
        .active_class;
    let blocks = f
        .host
        .entry
        .starter_items()
        .iter()
        .filter(|(kind, _, _)| *kind == ContainerKind::Build)
        .count() as i64;
    assert!(blocks > 0);
    assert!(f.host.holds_block(session, 200));
    assert!(f.host.holds_block(session, 200 + blocks - 1));
    // Past the build bag's blocks, a class slot holding a weapon, an empty bag slot, no slot.
    for slot in [200 + blocks, 700 + class * 6 + 3, 0, -1] {
        assert!(!f.host.holds_block(session, slot), "{slot}");
    }
    assert!(!f.host.holds_block(SessionId(9), 200));
    // The equipment binds the chosen block and the active class's weapon.
    let body = f.host.equipment(&mut f.store, session, Some(201)).unwrap();
    let equipment = ComponentView::parse(0x84, &body).unwrap();
    let Some(Val::List(bound)) = equipment.get(0, 0) else {
        panic!("the bindings");
    };
    assert_eq!(bound[9], Val::Int(201));
    assert_eq!(bound[0], Val::Int(700 + class * 6 + 3));
    assert_eq!(f.host.equipment(&mut f.store, SessionId(9), None), None);
}

#[test]
fn inventory_change_reaches_viewers() {
    use libretrv_entity::ComponentView;
    use libretrv_world::ItemStack;
    use libretrv_world::inventory::Inventory;

    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    drain(&mut to_bob);
    // A stack into Alice's bag and one into her build bag, as libretrv-world tells of them: Alice
    // every slot, Bob the bag's alone (`InventoryUpdate::for_others`).
    let ids = EntityIds::new(7_000);
    let mut held = Inventory::new();
    let mut update = held
        .put_new(
            ContainerKind::Adventure,
            4,
            &ItemStack::new("item/zq_potion", 3),
            &ids,
        )
        .unwrap();
    update.merge(
        held.put_new(
            ContainerKind::Build,
            9,
            &ItemStack::new("placeable/zq_block", 5),
            &ids,
        )
        .unwrap(),
    );
    let changed = |update| WorldEvent::InventoryChanged {
        player: EntityId(41),
        update,
    };
    let shown = update.for_others();
    f.host.route(
        vec![
            Outgoing::new(SessionId(1), changed(update)),
            Outgoing::new(SessionId(2), changed(shown)),
        ],
        None,
    );
    let wires = |message: &RawMessage| -> Vec<u64> {
        update_components(message)
            .iter()
            .map(|(wire, _)| *wire)
            .collect()
    };
    let mine = drain(&mut to_alice);
    assert_eq!(mine.len(), 1);
    assert_eq!(wires(&mine[0]), [0x196, 0x192]);
    let components = update_components(&mine[0]);
    let bag = ComponentView::parse_delta(0x196, &components[0].1).unwrap();
    let patch = bag.patch(0, 0).unwrap();
    assert_eq!(patch.count, 150);
    assert_eq!(
        patch.entries.iter().map(|(at, _)| *at).collect::<Vec<_>>(),
        [4]
    );
    let seen = drain(&mut to_bob);
    assert_eq!(seen.len(), 1);
    assert_eq!(wires(&seen[0]), [0x196]);
    // The power rank goes to nobody: the client computes it from the stats.
    f.host.route(
        vec![Outgoing::new(
            SessionId(1),
            WorldEvent::PowerRankChanged {
                player: EntityId(41),
                power_rank: 120,
            },
        )],
        None,
    );
    assert!(drain(&mut to_alice).is_empty());
}

#[test]
fn inventory_request_answers_owner() {
    use libretrv_entity::ComponentView;
    use libretrv_world::InventoryRefusal;

    // The fixture's players hold the starter weapons and the build bag's blocks.
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let wires = |message: &RawMessage| -> Vec<u64> {
        update_components(message)
            .iter()
            .map(|(wire, _)| *wire)
            .collect()
    };
    // Two block stacks swap: Alice gets both slots of her build bag, Bob nothing, the build bag
    // being hers alone.
    f.host
        .inventory_request(
            SessionId(1),
            InventoryRequest::Swap {
                container: ContainerKind::Build,
                from: 0,
                to: 1,
                count: 9_999,
            },
            Instant::now(),
        )
        .unwrap();
    let mine = drain(&mut to_alice);
    assert_eq!(mine.len(), 1);
    assert_eq!(wires(&mine[0]), [0x192]);
    let components = update_components(&mine[0]);
    let delta = ComponentView::parse_delta(0x192, &components[0].1).unwrap();
    let patch = delta.patch(0, 0).unwrap();
    assert_eq!(
        patch.entries.iter().map(|(at, _)| *at).collect::<Vec<_>>(),
        [0, 1]
    );
    assert!(drain(&mut to_bob).is_empty());
    // A change of the active class's slots, which the others are shown: both get it, with the
    // binding of the slot type it touched. (No plain move reaches those slots: a trash does.)
    let class = f
        .host
        .player_profile(&mut f.store, SessionId(1))
        .unwrap()
        .active_class;
    let weapon = usize::try_from(class * 6 + 3).unwrap();
    f.host
        .inventory_request(
            SessionId(1),
            InventoryRequest::Trash {
                container: ContainerKind::Class,
                at: weapon,
                count: 1,
            },
            Instant::now(),
        )
        .unwrap();
    // The weapon left its slot: its part leaves the rig.
    assert_eq!(wires(&drain(&mut to_alice)[0]), [0x1c0, 0x50, 0x84]);
    assert_eq!(wires(&drain(&mut to_bob)[0]), [0x1c0, 0x50, 0x84]);
    // A refused request changes nothing and tells nobody.
    assert_eq!(
        f.host.inventory_request(
            SessionId(1),
            InventoryRequest::Swap {
                container: ContainerKind::Build,
                from: 0,
                to: 1,
                count: 0,
            },
            Instant::now(),
        ),
        Err(InventoryError::Refused(InventoryRefusal::BadCount))
    );
    assert!(drain(&mut to_alice).is_empty() && drain(&mut to_bob).is_empty());
}

/// A class bought in the store takes the class page's price with the class, 500 credits or 5,000
/// cubits. A short balance or another currency is refused with nothing taken or given. A class
/// owned already is answered with nothing taken.
#[test]
fn class_purchase_takes_price() {
    use crate::world::content::testing::{built, entry};
    use crate::world::content::{Catalog, PlayerBuilder, PurchaseRefusal, StoreData};
    use libretrv_store::Currency;

    // Knights, gunslingers and ice mages; a new player owns the knight alone.
    let content = Arc::new(entry::hub(built::builder_of(&[0, 1, 6]), Some(0)));
    let mut f = Fixture::with_hub_entry(content, Some(0), 900_000);
    let (data, world) = (StoreData::builtin(), f.host.registry().content());
    let catalog = Catalog::load(class_page(), data, world, &PlayerBuilder::synthetic()).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let alice = f.account("Alice");
    let give = |f: &mut Fixture, currency, amount| {
        let admin = Actor::Admin { uid: 1, pid: 1 };
        f.store
            .wallets()
            .grant(admin, alice, currency, amount)
            .unwrap();
    };
    give(&mut f, Currency::Credits, 499);
    let _ = f.join(1, alice, 41);
    let wallet = |f: &mut Fixture| {
        let wallet = f.store.wallets().get(alice).unwrap();
        (wallet.credits, wallet.cubits)
    };
    let owned = |f: &mut Fixture| f.store.profile().owned_classes(alice).unwrap();
    let buy = |f: &mut Fixture, id: &str, code: &str| {
        let (id, code) = (id.as_bytes(), code.as_bytes());
        f.host.buy_class(&mut f.store, SessionId(1), (id, code))
    };
    const ICE: &str = "PLAYERCLASS_ICESAGE";
    assert_eq!(owned(&mut f), ["knight"]);

    // 499 credits do not buy the ice mage, nor does a currency it has no price in.
    let short = buy(&mut f, ICE, "TWC").err();
    assert_eq!(short, Some(PurchaseRefusal::InsufficientFunds));
    let other = buy(&mut f, ICE, "ZQC").err();
    assert_eq!(other, Some(PurchaseRefusal::InvalidCurrency));
    assert_eq!(
        (wallet(&mut f), owned(&mut f)),
        ((499, 0), vec!["knight".into()])
    );

    // 500 do, in the transaction that grants it; it is active, the wallet's update with it.
    give(&mut f, Currency::Credits, 1);
    let bought = buy(&mut f, ICE, "TWC").unwrap().expect("not owned before");
    let switch = bought.switch.expect("switched to");
    assert_eq!((bought.paid, switch.wire, switch.changed), (500, 6, true));
    assert!(bought.update.is_some());
    // What the grant told, the class owned and the knight still active, is held for the
    // connection to send before the switch's update, which it would otherwise undo.
    let told = bought.told.iter().filter_map(reading::parse_class_update);
    assert_eq!(told.collect::<Vec<_>>(), [(41, 0)]);
    assert_eq!(wallet(&mut f), (0, 0));
    assert_eq!(owned(&mut f), ["icemage", "knight"]);

    // Owned already: nothing taken.
    give(&mut f, Currency::Credits, 500);
    assert!(matches!(buy(&mut f, ICE, "TWC"), Ok(None)));
    assert_eq!(wallet(&mut f), (500, 0));

    // 5,000 cubits buy the gunslinger, the credits left as they were.
    give(&mut f, Currency::Cubits, 5000);
    let bought = buy(&mut f, "PLAYERCLASS_GUNSLINGER", "TWP")
        .unwrap()
        .unwrap();
    assert_eq!(bought.paid, 5000);
    assert_eq!(wallet(&mut f), (500, 0));
    assert_eq!(owned(&mut f), ["gunslinger", "icemage", "knight"]);
    // What no class of the page is is not sold here.
    let none = buy(&mut f, "ZQ_BUNDLE", "TWC").err();
    assert_eq!(none, Some(PurchaseRefusal::ProductNotFound));
}

#[test]
fn new_class_gets_fresh_ids() {
    use crate::world::content::testing::{built, entry};

    // Nobody is told of the switch, and the switcher's own update still needs new entities.
    let content = Arc::new(entry::hub(built::builder_of(&[0, 6]), None));
    let embedded = content.embedded_entities() as u64;
    let mut f = Fixture::with_hub_entry(content, None, 500);
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    let switch = f.host.switch_class(&mut f.store, SessionId(1), 6).unwrap();
    assert!(switch.changed);
    // Fresh ids for the two class abilities from the counter, the others as the join gave them.
    let first = 500 + f.starters();
    let mut ids: Vec<u64> = (1..=embedded).map(|n| 41_000 + n).collect();
    ids[..2].copy_from_slice(&[first, first + 1]);
    assert_eq!(
        switch.ids,
        OwnIds {
            entity: 41,
            embedded: ids
        }
    );
    assert!(!switch.own.is_empty(), "its own update");
}
