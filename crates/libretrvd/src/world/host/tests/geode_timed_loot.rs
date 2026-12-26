//! Host tests for the Geode caves: the Egg Incubator's and the Reliquary
//! Revealer's slots, from SetSlot to the loot in the bags, kept over a logout.

use libretrv_content::tables::{
    Hastener, Influence, ItemCatalog, ItemDef, LootTimer, TimerKind, collection_type, item_type,
};
use libretrv_entity::{ComponentView, Val};
use libretrv_store::ItemRow;
use libretrv_world::geode::timed_loot::Unlockers;
use libretrv_world::inventory::{ContainerKind, global_slot};

use super::*;
use crate::world::content::PlayerBuilder;
use crate::world::host::geode::{Call, INCUBATOR_COMPONENT, REVEALER_COMPONENT, Route};
use crate::world::host::timed_loot;

const EGG: &str = "item/egg/bronze";
const LODESTAR: &str = "item/influencer/geode";
const ACCELERITE: &str = "item/hastener/geode";
pub(super) const UNLOCKER: &str = "item/unlocker/geode_slot_unlocker";
pub(super) const GLOWING: &str = "item/reliquary/merchant_common";
const DAYDROP: &str = "item/crafting/daydrop";
const METAMATTER: &str = "item/crafting/metamatter";
const FAMILIES: [&str; 8] = [
    "cragglepod",
    "froleek",
    "gleemur",
    "hoppet",
    "howlug",
    "jelotl",
    "qubrik",
    "zepperay",
];
const HOUR: Duration = Duration::from_secs(3_600);

/// The bronze egg's 24 companions.
fn companions() -> Vec<String> {
    let rarities = ["common", "uncommon", "rare"];
    let each = FAMILIES
        .iter()
        .flat_map(|f| rarities.map(|r| format!("item/companion/{f}_{r}")));
    each.collect()
}

/// A loot timer of `kind`, `hours` long, rolling `entry`, or `influenced` once a Lodestar
/// influenced it.
fn timer(kind: TimerKind, hours: f32, (entry, influenced): (&str, &str)) -> LootTimer {
    LootTimer {
        kind,
        hours,
        table: String::new(),
        entry: entry.into(),
        influence: Some(Influence {
            entry: influenced.into(),
            prefab: LODESTAR.into(),
            count: 1,
        }),
    }
}

/// A hub of the stations' items as the install has them. In build 475 these are the bronze
/// egg's 10 h and entries, the Glowing Reliquary's 6 h and 150 charge and the Accelerite's 2
/// h. It also has the unlockers' lists and the companions' collection. Alice (session 1,
/// entity 41) holds `held`.
pub(super) fn timed_fixture(held: &[ItemRow]) -> (Fixture, OutboxReader) {
    let item = |path: &str, kind: i64, stackable: bool| ItemDef {
        category: "Geode".into(),
        item_type: kind,
        stackable,
        ..ItemDef::new(path)
    };
    let mut items = vec![
        ItemDef {
            tags: vec!["2hr_reducable".into(), "bronze_egg".into()],
            timer: Some(Box::new(timer(
                TimerKind::Egg,
                10.0,
                ("common_companion_egg", "common_companion_egg_influenced"),
            ))),
            ..item(EGG, item_type::COMPANION_EGG, true)
        },
        ItemDef {
            tags: vec!["2hr_reducable".into()],
            reliquary: Some(150),
            timer: Some(Box::new(timer(
                TimerKind::Reliquary,
                6.0,
                (
                    "reliquary_merchant_common",
                    "reliquary_merchant_common_lodestar",
                ),
            ))),
            ..item(GLOWING, item_type::RELIQUARY, false)
        },
        ItemDef {
            hastener: Some(Hastener {
                hours: 2.0,
                tags: vec!["2hr_reducable".into()],
            }),
            ..item(ACCELERITE, -1, true)
        },
        item(LODESTAR, -1, true),
        item(UNLOCKER, -1, true),
        item(DAYDROP, -1, true),
        item(METAMATTER, -1, true),
    ];
    let companion = |path: &String| item(path, item_type::GEODE_COMPANION, false);
    items.extend(companions().iter().map(companion));
    let mut content =
        Arc::unwrap_or_clone(tables::placeholder()).with_items(ItemCatalog::from_items(items));
    content.timed_unlockers = Unlockers {
        egg: vec![UNLOCKER.into()],
        reliquary: vec![UNLOCKER.into()],
    };
    let players =
        PlayerBuilder::synthetic().with_owned_only(collection_type::GEODE_COMPANION, companions());
    let entry = Arc::new(HubEntry::synthetic_with(players, None).unwrap());
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, Arc::new(content));
    let alice = f.account("Alice");
    f.store.items().write(alice, held, &[]).unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.host.think(&mut f.store, Instant::now());
    drain(&mut to_alice);
    (f, to_alice)
}

/// A row of Alice's Geode bag: `count` of `prefab` in `slot`, a reliquary's `charge`.
pub(super) fn row(slot: u32, prefab: &str, count: u32, charge: Option<u32>) -> ItemRow {
    let data = charge.map(|charge| serde_json::json!({"reliquary": {"charge": charge}}));
    ItemRow {
        container: ContainerKind::Geode.index(),
        slot,
        prefab: prefab.into(),
        count,
        data,
    }
}

/// How many of `prefab` Alice holds.
fn held(f: &Fixture, prefab: &str) -> u64 {
    f.host
        .registry()
        .inventory(SessionId(1))
        .unwrap()
        .count_of(prefab)
}

/// Alice's Geode bag slot `at`: its global slot and item id.
pub(super) fn at(f: &Fixture, at: usize) -> (i64, i64) {
    let inventory = f.host.registry().inventory(SessionId(1)).unwrap();
    let slot = inventory
        .container(ContainerKind::Geode)
        .unwrap()
        .get(at)
        .unwrap();
    let global = global_slot(ContainerKind::Geode, at).unwrap();
    (global, i64::try_from(slot.item.id.0).unwrap())
}

/// The call `name` on `component` with integer `params`.
pub(super) fn call(name: &str, component: u32, params: &[i64]) -> Call {
    Call {
        name: name.into(),
        component: Some(component),
        item: None,
        params: params.iter().map(|&n| Param::Int(n)).collect(),
        in_cave: false,
    }
}

/// A slot as shown: whether it holds an item, influenced and its start.
type Shown = (bool, i64, i64);

/// The last own update of Alice's station `wire` among `messages`: each slot as shown and the
/// open slots.
fn station(messages: &[RawMessage], wire: u64) -> Option<(Vec<Shown>, i64)> {
    let body = deltas(messages, 41, wire).pop()?;
    let view = ComponentView::parse_delta(wire, &body).unwrap();
    let (Some(Val::List(slots)), Some(Val::Int(open))) = (view.get(0, 0), view.get(0, 1)) else {
        return None;
    };
    let slot = |slot: &Val| {
        let Val::Obj(slot) = slot else {
            return None;
        };
        let shown = !matches!(slot.get(0, 0), None | Some(Val::Null));
        let Some(Val::Int(influenced)) = slot.get(0, 1) else {
            return None;
        };
        let Some(Val::Obj(start)) = slot.get(0, 2) else {
            return None;
        };
        let Some(Val::I64(start)) = start.get(0, 0) else {
            return None;
        };
        Some((shown, *influenced, *start))
    };
    Some((slots.iter().map(slot).collect::<Option<_>>()?, open))
}

/// The parameters of each `name` event on `component` among `messages`.
fn told(messages: &[RawMessage], name: &str, component: u32) -> Vec<Vec<Param>> {
    let events = messages
        .iter()
        .filter_map(|m| wire::WorldNetEvent::from_raw(m).ok());
    let named = events.filter(|e| e.event_name == name && e.event_constant == Some(component));
    named
        .map(|e| net_event::parse_params(&e.params.bytes).unwrap())
        .collect()
}

/// A bronze egg set in the incubator's open slot starts now and shows in 0x366, a second slot
/// still locked; a Lodestar influences it and an Accelerite takes 2 h off, each taken from the
/// bag.
#[test]
fn egg_hatches_over_logout() {
    let rows = [
        row(0, EGG, 2, None),
        row(1, LODESTAR, 1, None),
        row(2, ACCELERITE, 1, None),
    ];
    let (mut f, mut to_alice) = timed_fixture(&rows);
    let (alice, session, start) = (
        f.host.members[&SessionId(1)].account,
        SessionId(1),
        Instant::now(),
    );
    let started = f.host.registry.wall_ms(start);
    let (global, egg) = at(&f, 0);
    let ask = |name: &str, params: &[i64]| call(name, INCUBATOR_COMPONENT, params);

    let set = ask("SetSlot", &[0, global, egg]);
    assert_eq!(
        timed_loot::set_slot(&mut f.host, &mut f.store, session, &set, start),
        Route::Handled(())
    );
    let shown = drain(&mut to_alice);
    assert_eq!(held(&f, EGG), 1);
    let empty = (false, 0, 0);
    assert_eq!(
        station(&shown, 0x366),
        Some((vec![(true, 0, started), empty, empty], 1))
    );
    // The next slot is not open, the first is taken: nothing changes.
    for slot in [0, 1] {
        let set = ask("SetSlot", &[slot, global, egg]);
        timed_loot::set_slot(&mut f.host, &mut f.store, session, &set, start);
    }
    assert!(drain(&mut to_alice).is_empty());
    assert_eq!(held(&f, EGG), 1);
    // A call on another component is not the incubator's.
    let other = call("SetSlot", 430, &[0, global, egg]);
    assert_eq!(
        timed_loot::set_slot(&mut f.host, &mut f.store, session, &other, start),
        Route::NotHandled
    );

    timed_loot::apply_influencer(
        &mut f.host,
        &mut f.store,
        session,
        &ask("ApplyInfluencer", &[0]),
        start,
    );
    let (_, accelerite) = at(&f, 2);
    let hasten = ask("ConsumeTimeReductionItem", &[0, accelerite]);
    timed_loot::consume_time_reduction(&mut f.host, &mut f.store, session, &hasten, start);
    let earlier = started - 2 * 3_600_000;
    let shown = drain(&mut to_alice);
    assert_eq!(
        station(&shown, 0x366),
        Some((vec![(true, 1, earlier), empty, empty], 1))
    );
    assert_eq!((held(&f, LODESTAR), held(&f, ACCELERITE)), (0, 0));

    // Kept over a logout: the own update at the next tick.
    f.host.leave(&mut f.store, session);
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.host.think(&mut f.store, Instant::now());
    let shown = drain(&mut to_alice);
    assert_eq!(
        station(&shown, 0x366),
        Some((vec![(true, 1, earlier), empty, empty], 1))
    );
    assert!(told(&shown, "NotifyClientLootReady", INCUBATOR_COMPONENT).is_empty());

    // Not ready a minute early; ready at 8 h, told once.
    let generate = ask("GenerateLoot", &[0]);
    let early = start + 8 * HOUR - Duration::from_secs(60);
    timed_loot::generate_loot(&mut f.host, &mut f.store, session, &generate, early);
    timed_loot::follow(&mut f.host, &mut f.store, early);
    assert!(drain(&mut to_alice).is_empty());
    let ready = start + 8 * HOUR;
    timed_loot::follow(&mut f.host, &mut f.store, ready);
    timed_loot::follow(&mut f.host, &mut f.store, ready);
    let shown = drain(&mut to_alice);
    assert_eq!(
        told(&shown, "NotifyClientLootReady", INCUBATOR_COMPONENT),
        [vec![Param::Int(1)]]
    );

    timed_loot::generate_loot(&mut f.host, &mut f.store, session, &generate, ready);
    let shown = drain(&mut to_alice);
    assert_eq!(station(&shown, 0x366), Some((vec![empty; 3], 1)));
    assert_eq!(told(&shown, "OnLootOpened", INCUBATOR_COMPONENT).len(), 1);
    let hatched: Vec<String> = companions()
        .into_iter()
        .filter(|c| held(&f, c) == 1)
        .collect();
    assert_eq!(hatched.len(), 1, "{hatched:?}");
    let opened = &told(&shown, "OnLootOpened", INCUBATOR_COMPONENT)[0];
    let gave = [
        Param::Int(0),
        Param::text(hatched[0].as_str()),
        Param::Int(1),
    ];
    assert_eq!(opened[1..], gave, "the window's slot, item and count");
    f.host.think(&mut f.store, Instant::now());
    let collected = &f.host.members[&session].collected;
    assert!(collected.holds(collection_type::GEODE_COMPANION, &hatched[0]));
}

/// A full Glowing Reliquary goes in the revealer's open slot. A second one is refused there
/// (`TimerSlotBusy`) until a Space Expander opens the next. Ready 6 h on, both are told, and the
/// first reveals the Day Drop of its entry. An egg is not the revealer's.
#[test]
fn full_reliquary_reveals_entry() {
    let rows = [
        row(0, GLOWING, 1, Some(150)),
        row(1, GLOWING, 1, Some(150)),
        row(2, UNLOCKER, 1, None),
        row(3, EGG, 1, None),
        row(4, GLOWING, 1, Some(149)),
    ];
    let (mut f, mut to_alice) = timed_fixture(&rows);
    let (session, start) = (SessionId(1), Instant::now());
    let ask = |name: &str, params: &[i64]| call(name, REVEALER_COMPONENT, params);
    let [first, second, unlocker, egg, short] = [0, 1, 2, 3, 4].map(|n| at(&f, n));

    let set = |(global, item): (i64, i64), slot: i64| ask("SetSlot", &[slot, global, item]);
    timed_loot::set_slot(&mut f.host, &mut f.store, session, &set(first, 0), start);
    for slot in [0, 1] {
        timed_loot::set_slot(
            &mut f.host,
            &mut f.store,
            session,
            &set(second, slot),
            start,
        );
    }
    let shown = drain(&mut to_alice);
    let (slots, open) = station(&shown, 0x38C).unwrap();
    assert_eq!((slots[0].0, slots[1].0, open), (true, false, 1));
    assert_eq!(held(&f, GLOWING), 2);

    // Opened, the next slot takes neither an egg nor a reliquary short of its charge.
    let unlock = ask("UnlockNextSlot", &[unlocker.0]);
    timed_loot::unlock_next_slot(&mut f.host, &mut f.store, session, &unlock, start);
    for item in [egg, short, second] {
        timed_loot::set_slot(&mut f.host, &mut f.store, session, &set(item, 1), start);
    }
    let shown = drain(&mut to_alice);
    let (slots, open) = station(&shown, 0x38C).unwrap();
    assert_eq!((slots[0].0, slots[1].0, open), (true, true, 2));
    assert_eq!(
        (held(&f, GLOWING), held(&f, UNLOCKER), held(&f, EGG)),
        (1, 0, 1)
    );

    let ready = start + 6 * HOUR;
    timed_loot::follow(&mut f.host, &mut f.store, ready);
    timed_loot::generate_loot(
        &mut f.host,
        &mut f.store,
        session,
        &ask("GenerateLoot", &[0]),
        ready,
    );
    let shown = drain(&mut to_alice);
    assert_eq!(
        told(&shown, "NotifyClientLootReady", REVEALER_COMPONENT),
        [vec![Param::Int(2)]]
    );
    let (slots, _) = station(&shown, 0x38C).unwrap();
    assert_eq!((slots[0].0, slots[1].0), (false, true));
    assert!(
        [35, 45].contains(&held(&f, DAYDROP)),
        "{}",
        held(&f, DAYDROP)
    );
    assert_eq!(told(&shown, "OnLootOpened", REVEALER_COMPONENT).len(), 1);
}
