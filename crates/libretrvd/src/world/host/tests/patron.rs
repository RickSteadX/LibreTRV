//! Patron status and its experience boost.

use super::*;

/// What `messages` tell the player of entity 41 of its Patron, in order: its own 0x00 f26, whether
/// its 0xA6 f8 holds the Patron's entitlement, and the level of each `HandlePatronLevelChange`.
fn patron_told(messages: &[RawMessage]) -> Vec<(&'static str, i64)> {
    use libretrv_entity::{UpdateView, Val};

    let key = protocol::entitlement_key("TROVE_PATRON");
    let mut told = Vec::new();
    for message in messages {
        if let Ok(event) = wire::WorldNetEvent::from_raw(message) {
            let params = net_event::parse_params(&event.params.bytes).unwrap();
            if let ("HandlePatronLevelChange", [Param::Int(level)]) =
                (event.event_name.as_str(), &params[..])
            {
                told.push(("level", *level));
            }
            continue;
        }
        let own = message.type_id == wire::WorldEntityUpdate::TYPE_ID
            && message.field(0).and_then(|f| f.value.as_int()) == Some(41);
        let run = message.field(1).and_then(|f| f.value.as_bytes());
        let Some(run) = run.filter(|_| own) else {
            continue;
        };
        let view = UpdateView::parse(run).unwrap();
        if let Some(Val::Int(level)) = view.component(0x00).and_then(|own| own.get(1, 26)) {
            told.push(("f26", level));
        }
        if let Some(Val::Obj(set)) = view.component(0xa6).and_then(|store| store.get(0, 8)) {
            let Some(Val::Map(held)) = set.get(0, 0) else {
                panic!("{set:?}");
            };
            told.push(("held", i64::from(held.iter().any(|(hash, _)| *hash == key))));
        }
    }
    told
}

/// A bought Patron shows at once and ends with its days.
#[test]
fn bought_patron_shows_and_expires() {
    use crate::world::content::{Catalog, Cost, PlayerBuilder, StoreData};
    use crate::world::shop::{self, Bought};
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    use libretrv_store::Currency;

    const PASS: &[u8] = b"TROVE_PATRON_30_V2";
    // An item, so that the catalogue sells data/store.yaml's rows beside the class page.
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let content = content.with_items(ItemCatalog::from_items(vec![ItemDef::new("item/zq_ore")]));
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let classes = class_page();
    let players = PlayerBuilder::synthetic();
    let content = f.host.registry().content();
    let catalog = Catalog::load(classes, StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog.clone()));
    let start = Instant::now();
    f.host.registry.set_wall_clock(start, 1_793_793_600_000);
    let alice = f.account("Alice");
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let mut wallets = f.store.wallets();
    let granted = wallets.grant(admin, alice, Currency::Credits, 1675);
    granted.unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);

    let pass = catalog
        .resolve(PASS, &catalog.deals().view(None, 0))
        .unwrap();
    let (currency, paid) = pass.cost(b"TWC").unwrap();
    let cost = Cost::Paid(SessionId(1), currency, paid);
    let given = f.host.grant_product(&mut f.store, alice, pass, cost);
    let given = given.unwrap();
    let (update, settled) = (given.update, given.settled);
    let bought = Bought::Paid {
        paid,
        update,
        settled,
    };
    let frames = shop::purchase_frames(41, PASS, b"TWC", &bought);
    let purchased = names(&frames[0]).remove(0);
    assert_eq!((purchased.as_str(), paid), ("HandlePurchaseUpdate", 1675));
    let began = [("f26", 1), ("held", 1), ("level", 1)];
    assert_eq!(patron_told(&drain(&mut to_alice)), began);

    let day = Duration::from_secs(86_400);
    f.host.think(&mut f.store, start + day * 29);
    assert_eq!(patron_told(&drain(&mut to_alice)), []);
    f.host.think(&mut f.store, start + day * 31);
    let ended = [("f26", 0), ("held", 0), ("level", 0)];
    assert_eq!(patron_told(&drain(&mut to_alice)), ended);
}

#[test]
fn patron_kill_boosts_experience() {
    use crate::world::content::{Catalog, Cost, PlayerBuilder, StoreData};
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    use libretrv_entity::{Change, UpdateView, Val};

    // An item, so that the catalogue holds data/store.yaml's rows beside the class page; and a
    // made-up base ExperienceBoost, as a base stats file may hold.
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let content = content.with_items(ItemCatalog::from_items(vec![ItemDef::new("item/zq_ore")]));
    let mut base = BaseStats::of(Data::builtin());
    base.0[libretrv_world::stats::EXPERIENCE_BOOST] = 40.0;
    let players = PlayerBuilder::synthetic().with_stats(base);
    let entry = Arc::new(HubEntry::synthetic_with(players, None).unwrap());
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, Arc::new(content));
    let classes = class_page();
    let content = f.host.registry().content();
    let data = StoreData::builtin();
    let catalog = Catalog::load(classes, data, content, &PlayerBuilder::synthetic()).unwrap();
    f.host.set_catalog(Arc::new(catalog.clone()));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    let pass = catalog.product("TROVE_PATRON_30").unwrap();
    let admin = Cost::Admin(Actor::Admin { uid: 1, pid: 1 });
    f.host
        .grant_product(&mut f.store, alice, pass, admin)
        .unwrap();
    drain(&mut to_bob);
    // Her own 0x0E's new modifiers: (stat, operation, amount).
    let mut added = Vec::new();
    for message in drain(&mut to_alice) {
        let own = message.type_id == wire::WorldEntityUpdate::TYPE_ID
            && message.field(0).and_then(|f| f.value.as_int()) == Some(41);
        let run = message.field(1).and_then(|f| f.value.as_bytes());
        let Some(view) = run
            .filter(|_| own)
            .map(|run| UpdateView::parse(run).unwrap())
        else {
            continue;
        };
        if let Some(stats) = view.component(0x0E) {
            for (_, change) in stats.patch(0, 1).map(|p| p.entries).unwrap_or_default() {
                let Change::Replace(Val::Obj(modifier)) = change else {
                    continue;
                };
                let (Some(Val::Int(stat)), Some(Val::Int(op)), Some(Val::F32(amount))) =
                    (modifier.get(0, 0), modifier.get(0, 1), modifier.get(0, 2))
                else {
                    continue;
                };
                added.push((*stat, *op, *amount));
            }
        }
    }
    assert!(
        added.contains(&(13, libretrv_world::stats::op::MULTIPLY, 2.0)),
        "{added:?}"
    );

    // Each kills a fae of its own with abilities: the experience of its kill.
    let mut kill = |session: u64, account, to: &mut OutboxReader| -> i64 {
        let mob = fae_beside(&mut f, account);
        f.moved(session, [mob[0] - 1.0, mob[1], mob[2]]);
        drain(to);
        for _ in 0..10 {
            let strike = Strike::Ability;
            f.host.strike(
                &mut f.store,
                SessionId(session),
                strike,
                None,
                Instant::now(),
            );
            for message in drain(to) {
                let Ok(event) = wire::WorldNetEvent::from_raw(&message) else {
                    continue;
                };
                let params = net_event::parse_params(&event.params.bytes).unwrap();
                if let ("GrantExperience", [Param::Int(amount)]) =
                    (event.event_name.as_str(), &params[..])
                {
                    return *amount;
                }
            }
        }
        panic!("no kill within ten abilities");
    };
    let patron = kill(1, alice, &mut to_alice);
    let plain = kill(2, bob, &mut to_bob);
    let factor = 1.0 + f64::from(data.patron.stats["add"]["ExperienceBoost"]) / 100.0;
    let boosted = (plain as f64 * factor).round() as i64;
    assert!(plain > 0);
    assert_eq!(patron, boosted);
}
