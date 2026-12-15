//! The Geode caves' host tests of G8a (plan §1.1): the suit loadout's choices, the bound modules'
//! upgrades, the Space Expander and the Discovery quick slots.

use libretrv_content::tables::{ArmorStat, ClassGear, Equip, ItemCatalog, Modifier};
use libretrv_entity::{Change, ComponentView, EntityView, Patch, Val};
use libretrv_store::{ItemRow, NewWorld};
use libretrv_world::InventoryRequest;
use libretrv_world::geode::Refusal;
use libretrv_world::geode::loadout::{self as world_loadout, NodeGrant, SuitContent, UpgradeValue};
use libretrv_world::inventory::{ContainerKind, QuickSlotMode};

use super::*;
use crate::world::host::geode::world::ARRIVAL;
use crate::world::host::geode::{Call, LOADOUT_COMPONENT, Route, SELECT_MODULE_FOR_SLOT, loadout};
use crate::world::net_event::Param;

const HOOKSHOT: &str = "abilities/discovery/hookshot";
const BARRIER: &str = "abilities/discovery/barrier";
const VISION: &str = "abilities/discovery/vision";
const NCHARGE: &str = "abilities/discovery/ncharge";
const RELIQUARY: &str = "item/reliquary/adventure_rare";
const EXPANDER: &str = "item/unlocker/geode_slot_unlocker";
const TONIC: &str = "item/consumable/geode_tonic";

/// The DiscoveryInventory, by slot: (prefab, 0x82 slot type, upgrades).
const DISCOVERY: [(&str, i64, &[&str]); 7] = [
    ("abilities/discovery/omni_tool", 41, &[]),
    (HOOKSHOT, 42, &["hookshot_02", "hookshot_03"]),
    ("abilities/discovery/battery", 45, &[]),
    (NCHARGE, 47, &["ncharge_02", "ncharge_03"]),
    (VISION, 43, &[]),
    ("abilities/discovery/jump_thruster", 40, &[]),
    (BARRIER, 43, &[]),
];

/// Pell's distance from ARRIVAL in cave b is 6.7; this stands 34 from him.
const FAR: [f32; 3] = [32.5, 217.001, 71.5];

/// A host whose content holds the modules, their upgrades, a reliquary, a Space Expander, a
/// tonic and an armor row for every class, and a cave b-1 it loaded.
pub(super) fn loadout_fixture() -> (Fixture, WorldId) {
    let item = |path: &str, category: &str, slot_type: Option<i64>| ItemDef {
        category: category.into(),
        equip: slot_type.map(|slot_type| Equip {
            slot_type,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        components: vec![0x62, 0x68],
        ..ItemDef::new(path)
    };
    let mut items: Vec<ItemDef> = (DISCOVERY.iter())
        .map(|(path, slot_type, _)| item(path, "Discovery", Some(*slot_type)))
        .collect();
    items.push(item(RELIQUARY, "Geode", Some(48)));
    items.push(item(EXPANDER, "Geode", None));
    items.push(item(TONIC, "Geode", None));
    items.sort_by(|a, b| a.path.cmp(&b.path));
    let mut world =
        Arc::unwrap_or_clone(tables::placeholder()).with_items(ItemCatalog::from_items(items));
    let value = |name: &str, amount| UpgradeValue {
        name: name.into(),
        op: 1,
        amount,
    };
    let row = |stat, flags| Modifier {
        stat,
        op: 1,
        amount: 10.0,
        label: "nchargeupgrademods".into(),
        flags,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    };
    let grant = |values: Vec<UpgradeValue>, stats: Vec<Modifier>| NodeGrant {
        values,
        stats,
        ..NodeGrant::default()
    };
    world.suit = SuitContent {
        grants: [
            (
                "hookshot_02",
                grant(vec![value("grapple_bullet_index", 1.0)], vec![]),
            ),
            (
                "hookshot_03",
                grant(vec![value("grapple_range", 5.0)], vec![]),
            ),
            ("ncharge_02", grant(vec![], vec![row(42, 20)])),
            ("ncharge_03", grant(vec![], vec![row(43, 16)])),
        ]
        .map(|(id, grant)| (id.to_owned(), grant))
        .into(),
        unlockers: vec![EXPANDER.into()],
    };
    // The knight's square root of maximum health at 0.125 (FACT, docs/research/gear-items.md).
    let armor = ArmorStat {
        kind: ArmorStat::EQUIPPED_STATS.into(),
        profession: String::new(),
        stat: 2,
        mode: 1,
        factor: 0.125,
        weapon_types: Vec::new(),
    };
    let gear = ClassGear {
        armor: vec![armor],
        ..ClassGear::default()
    };
    world.class_gear = (tables::PLACEHOLDER_CLASS_STEMS.iter())
        .map(|stem| ((*stem).to_owned(), gear.clone()))
        .collect();
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(world));
    let new = NewWorld {
        seed: Some(7),
        ..NewWorld::new("geode_cave_b-1", WorldKind::GeodeCave)
    };
    let cave = f.store.worlds().create(Actor::server(), &new).unwrap().id;
    f.host.registry.load(&mut f.store, cave).unwrap();
    (f, cave)
}

/// `account`'s rows: the modules, the companion slot empty and a reliquary in 0x3AA slot 1,
/// a second reliquary, two Space Expanders and a tonic in the GeodeInventory.
pub(super) fn write_rows(f: &mut Fixture, account: AccountId) {
    let row = |kind: ContainerKind, slot: u32, prefab: &str, count: u32, nodes: &[&str]| {
        let data = (!nodes.is_empty()).then(|| serde_json::json!({"upgraded": {"nodes": nodes}}));
        ItemRow {
            container: kind.index(),
            slot,
            prefab: prefab.into(),
            count,
            data,
        }
    };
    let mut rows: Vec<ItemRow> = (0..)
        .zip(DISCOVERY)
        .map(|(slot, (path, _, nodes))| row(ContainerKind::Discovery, slot, path, 1, nodes))
        .collect();
    rows.extend([
        row(ContainerKind::Modules, 1, RELIQUARY, 1, &[]),
        row(ContainerKind::Geode, 0, RELIQUARY, 1, &[]),
        row(ContainerKind::Geode, 1, EXPANDER, 2, &[]),
        row(ContainerKind::Geode, 2, TONIC, 1, &[]),
    ]);
    f.store.items().write(account, &rows, &[]).unwrap();
}

/// `account`'s player joins `world` as session `n`, entity `40 + n`, and stands at ARRIVAL, its
/// items told (the first tick after its load).
pub(super) fn join_in(f: &mut Fixture, world: WorldId, n: u64, account: AccountId) -> OutboxReader {
    let hub = f.hub;
    f.hub = world;
    let (mut reader, _) = f.join(n, account, 40 + n);
    f.hub = hub;
    f.moved(n, ARRIVAL);
    f.host.think(&mut f.store, Instant::now());
    drain(&mut reader);
    reader
}

/// 0x84 f0[40..50] of session `n`'s own entity.
fn entry_bindings(f: &mut Fixture, n: u64) -> Vec<i64> {
    let profile = f.host.own_profile(&mut f.store, SessionId(n)).unwrap();
    let ids = OwnIds {
        entity: 40 + n,
        embedded: Vec::new(),
    };
    let blob = f.host.entry.players().own(&profile, &ids, 7).unwrap();
    let entity = EntityView::parse(&blob).unwrap();
    let Some(Val::List(bound)) = entity.component(0x84).unwrap().get(0, 0) else {
        panic!("0x84 f0 is a list");
    };
    let int = |v: &Val| match v {
        Val::Int(v) => *v,
        _ => panic!("an int"),
    };
    bound[40..50].iter().map(int).collect()
}

/// Each 0x382 entry over its prefab of the item in 0x374 slot `slot` of session `n`'s entry: its
/// key and name.
fn entry_values(f: &mut Fixture, n: u64, slot: usize) -> Vec<(u64, Option<Val>)> {
    let profile = f.host.own_profile(&mut f.store, SessionId(n)).unwrap();
    let ids = OwnIds {
        entity: 40 + n,
        embedded: Vec::new(),
    };
    let blob = f.host.entry.players().own(&profile, &ids, 7).unwrap();
    let entity = EntityView::parse(&blob).unwrap();
    let Some(Val::List(slots)) = entity.component(0x374).unwrap().field(0) else {
        panic!("0x374's slots");
    };
    let Val::Obj(item) = &slots[slot] else {
        panic!("a filled slot");
    };
    let Some(Val::Prefab { overrides, .. }) = item.get(0, 0) else {
        panic!("over its prefab");
    };
    let Some((_, values)) = overrides.iter().find(|(wire, _)| *wire == 0x382) else {
        return Vec::new();
    };
    let values = ComponentView::parse_delta(0x382, values)
        .unwrap()
        .patch(0, 0);
    let entry = |(key, change): (u64, Change)| match change {
        Change::Replace(Val::Obj(entry)) | Change::Update(Val::Obj(entry)) => {
            (key, entry.get(0, 0).cloned())
        }
        _ => panic!("an entry"),
    };
    values.map_or_else(Vec::new, |p| p.entries.into_iter().map(entry).collect())
}

/// `SelectModuleForSlot (global, slot_type)` of session `n` at `now`.
pub(super) fn select(f: &mut Fixture, n: u64, (global, slot_type): (i64, i64), now: Instant) {
    let call = Call {
        name: SELECT_MODULE_FOR_SLOT.into(),
        component: Some(LOADOUT_COMPONENT),
        item: None,
        params: vec![Param::Int(global), Param::Int(slot_type)],
        in_cave: true,
    };
    let routed = loadout::select(&mut f.host, &mut f.store, SessionId(n), &call, now);
    assert_eq!(routed, Route::Handled(()));
}

/// `account`'s stored loadout.
fn stored(f: &mut Fixture, account: AccountId) -> serde_json::Value {
    let extra = f.store.profile().extra(account, "geode_loadout").unwrap();
    extra.expect("a stored loadout")
}

/// The keys of Alice's ArmorMods rows.
fn armor_keys(f: &Fixture) -> Vec<u64> {
    let sheet = f.host.registry().stats(SessionId(1)).unwrap();
    let rows = sheet.modifiers().iter();
    rows.filter(|(_, m)| m.label == "ArmorMods")
        .map(|(key, _)| *key)
        .collect()
}

/// The patch of field `num` of each `wire` delta of entity 41 among `messages`.
fn patches(messages: &[RawMessage], wire: u64, num: u64) -> Vec<Patch> {
    let bodies = deltas(messages, 41, wire);
    let patch = |body: &Vec<u8>| {
        ComponentView::parse_delta(wire, body)
            .unwrap()
            .patch(0, num)
    };
    bodies.iter().filter_map(patch).collect()
}

/// Each 0x374 slot's changes among `messages`: its 0x82 type and its 0x382 patch.
fn module_changes(messages: &[RawMessage]) -> Vec<(u64, Option<Val>, Option<Patch>)> {
    let mut out = Vec::new();
    for patch in patches(messages, 0x374, 0) {
        for (slot, change) in patch.entries {
            let (Change::Update(Val::Obj(item)) | Change::Replace(Val::Obj(item))) = change else {
                panic!("a slot's patch");
            };
            let Some(Val::Patch { changes }) = item.get(0, 0) else {
                panic!("an item patched in place");
            };
            let part = |wire| changes.iter().find(|(w, _)| *w == wire).map(|(_, b)| b);
            let kind = part(0x82).and_then(|b| ComponentView::parse_delta(0x82, b).ok()?.get(0, 0));
            let values =
                part(0x382).and_then(|b| ComponentView::parse_delta(0x382, b).ok()?.patch(0, 0));
            out.push((slot, kind, values));
        }
    }
    out
}

/// The 0x84 f0 entries set among `messages`.
fn bound_set(messages: &[RawMessage]) -> Vec<(u64, Val)> {
    let entries = patches(messages, 0x84, 0)
        .into_iter()
        .flat_map(|p| p.entries);
    let value = |(index, change)| match change {
        Change::Update(value) | Change::Replace(value) => (index, value),
    };
    entries.map(value).collect()
}

/// A choice near Pell binds 91 ms on in one own update, ArmorMods moved to a new key the first
/// time and told again under it after; a module chosen for 42 out of 43 leaves 43 empty; far from
/// Pell, or in the hub, the choice is stored, nothing is told, and the next cave entry binds it;
/// a fixed type is refused; the list outlives a logout.
#[test]
fn choices_are_stored_anywhere_and_bound_near_pell() {
    let (mut f, cave) = loadout_fixture();
    let alice = f.account("Alice");
    write_rows(&mut f, alice);
    let mut to_alice = join_in(&mut f, cave, 1, alice);
    let ms = Duration::from_millis;

    // The entry fills 42 and 43 with the first module of each type and keeps them.
    assert_eq!(
        entry_bindings(&mut f, 1),
        [1905, 1900, 1901, 1904, -1, 1902, -1, 1903, 2101, -1]
    );
    assert_eq!(
        stored(&mut f, alice),
        serde_json::json!({
            "selected": [{"type": 42, "item": 1901}, {"type": 43, "item": 1904}],
            "reliquary_slots": 1,
        })
    );
    let [armor] = armor_keys(&f)[..] else {
        panic!("one ArmorMods row");
    };

    // Near Pell: the barrier for 43, nothing at +90 ms, then the one update at +91.
    let t0 = Instant::now();
    select(&mut f, 1, (1906, 43), t0);
    f.host.think(&mut f.store, t0 + ms(90));
    assert!(bound_set(&drain(&mut to_alice)).is_empty());
    f.host.think(&mut f.store, t0 + ms(91));
    let answer = drain(&mut to_alice);
    assert_eq!(bound_set(&answer), [(43, Val::Int(1906))]);
    let [sheet] = &patches(&answer, 0x0E, 1)[..] else {
        panic!("one 0x0E delta");
    };
    let [renewed] = armor_keys(&f)[..] else {
        panic!("one ArmorMods row");
    };
    assert_eq!(sheet.removed, [armor]);
    assert_eq!(
        sheet.entries.iter().map(|(k, _)| *k).collect::<Vec<_>>(),
        [renewed]
    );
    let sheet = f.host.registry().stats(SessionId(1)).unwrap();
    assert!(sheet.modifiers().keys().all(|&key| key <= renewed));

    // The barrier for 42: 42 the barrier, 43 empty, no swap; the hookshot's values deleted, the
    // barrier shows 42; ArmorMods told again under its key.
    let t1 = t0 + ms(1_000);
    select(&mut f, 1, (1906, 42), t1);
    f.host.think(&mut f.store, t1 + ms(91));
    let answer = drain(&mut to_alice);
    assert_eq!(
        bound_set(&answer),
        [(42, Val::Int(1906)), (43, Val::Int(-1))]
    );
    let sheet = &patches(&answer, 0x0E, 1)[0];
    assert!(sheet.removed.is_empty());
    assert_eq!(
        sheet.entries.iter().map(|(k, _)| *k).collect::<Vec<_>>(),
        [renewed]
    );
    let changes = module_changes(&answer);
    let hookshot = changes.iter().find(|(slot, ..)| *slot == 1).unwrap();
    assert_eq!(hookshot.2.as_ref().unwrap().removed, [0, 1]);
    let barrier = changes.iter().find(|(slot, ..)| *slot == 6).unwrap();
    assert_eq!(barrier.1, Some(Val::Int(42)));

    // A fixed type is refused.
    let fixed = world_loadout::choose(
        &mut f.host.registry,
        &mut f.store,
        SessionId(1),
        (1900, 41),
        t1,
    );
    assert_eq!(fixed, Err(Refusal::SlotFixed));

    // Far from Pell: stored, nothing told; the next entry binds it.
    f.moved(1, FAR);
    let t2 = t1 + ms(1_000);
    select(&mut f, 1, (1904, 43), t2);
    f.host.think(&mut f.store, t2 + ms(500));
    assert!(bound_set(&drain(&mut to_alice)).is_empty());
    let selected = stored(&mut f, alice)["selected"].clone();
    assert_eq!(
        selected,
        serde_json::json!([{"type": 42, "item": 1906}, {"type": 43, "item": 1904}])
    );
    f.host.leave(&mut f.store, SessionId(1));

    // In the hub: stored alone; the cave entry after the logout binds it.
    let (mut in_hub, _) = f.join(1, alice, 41);
    let t3 = Instant::now();
    select(&mut f, 1, (1901, 42), t3);
    f.host.think(&mut f.store, t3 + ms(500));
    assert!(bound_set(&drain(&mut in_hub)).is_empty());
    f.host.leave(&mut f.store, SessionId(1));
    join_in(&mut f, cave, 1, alice);
    let bound = entry_bindings(&mut f, 1);
    assert_eq!(bound[2..4], [1901, 1904]);
}

/// A bound module's upgrades are its 0x382 entries, in the entry over its prefab, and rows on the
/// sheet; displaced, its entries go; a Space Expander opens 49, which then binds a second
/// reliquary; an item of no unlocker is refused; SetQuickSlot in mode 3 is told back unchanged.
#[test]
fn bound_modules_carry_their_upgrades_and_a_space_expander_opens_slot_49() {
    let (mut f, cave) = loadout_fixture();
    let alice = f.account("Alice");
    write_rows(&mut f, alice);
    let hub = f.hub;
    f.hub = cave;
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.hub = hub;
    let ms = Duration::from_millis;

    // The N-Charge module's two rows on the sheet from the entry.
    let sheet = f.host.registry().stats(SessionId(1)).unwrap();
    let rows: Vec<(i64, f32, i64)> = (sheet.modifiers().values())
        .filter(|m| m.label == "nchargeupgrademods")
        .map(|m| (m.stat, m.amount, m.flags))
        .collect();
    assert_eq!(rows, [(42, 10.0, 20), (43, 10.0, 16)]);

    // The entry shows the bound hookshot's values over its prefab; the first tick after the load
    // tells none of the items again.
    assert_eq!(
        entry_values(&mut f, 1, 1),
        [
            (0, Some(Val::Str("grapple_bullet_index".into()))),
            (1, Some(Val::Str("grapple_range".into())))
        ]
    );
    assert!(
        entry_values(&mut f, 1, 6).is_empty(),
        "the barrier, unbound"
    );
    f.moved(1, ARRIVAL);
    f.host.think(&mut f.store, Instant::now());
    assert!(module_changes(&drain(&mut to_alice)).is_empty());

    // Unbound for the barrier: cleared.
    let t0 = Instant::now();
    select(&mut f, 1, (1906, 42), t0);
    f.host.think(&mut f.store, t0 + ms(91));
    let changes = module_changes(&drain(&mut to_alice));
    let (_, _, values) = changes.iter().find(|(slot, ..)| *slot == 1).unwrap();
    assert_eq!(values.as_ref().unwrap().removed, [0, 1]);

    // 49 is locked; a tonic unlocks nothing; a Space Expander opens it, one taken.
    let registry = &mut f.host.registry;
    let locked = world_loadout::choose(registry, &mut f.store, SessionId(1), (1600, 49), t0);
    assert_eq!(locked, Err(Refusal::SlotLocked));
    let tonic = world_loadout::unlock_next_slot(registry, &mut f.store, SessionId(1), 1602);
    assert_eq!(tonic, Err(Refusal::NotUnlocker));
    let call = Call {
        name: crate::world::host::geode::UNLOCK_NEXT_SLOT.into(),
        component: Some(LOADOUT_COMPONENT),
        item: None,
        params: vec![Param::Int(1601)],
        in_cave: true,
    };
    let routed = loadout::unlock_next_slot(&mut f.host, &mut f.store, SessionId(1), &call, t0);
    assert_eq!(routed, Route::Handled(()));
    let unlocked = drain(&mut to_alice);
    let slots = deltas(&unlocked, 41, 0x35C);
    let [slots] = &slots[..] else {
        panic!("one 0x35C delta");
    };
    let slots = ComponentView::parse_delta(0x35C, slots).unwrap().get(0, 5);
    assert_eq!(slots, Some(Val::Int(2)));
    assert_eq!(stored(&mut f, alice)["reliquary_slots"], 2);
    let inventory = f.host.registry().inventory(SessionId(1)).unwrap();
    assert_eq!(inventory.count_of(EXPANDER), 1);

    // The second reliquary into 49: moved into 0x3AA slot 2 and bound there.
    let t1 = t0 + ms(1_000);
    select(&mut f, 1, (1600, 49), t1);
    f.host.think(&mut f.store, t1 + ms(91));
    let answer = drain(&mut to_alice);
    assert_eq!(bound_set(&answer), [(49, Val::Int(2102))]);
    let inventory = f.host.registry().inventory(SessionId(1)).unwrap();
    let modules = inventory.container(ContainerKind::Modules).unwrap();
    assert!(
        modules
            .get(2)
            .is_some_and(|slot| slot.item.prefab == RELIQUARY)
    );

    // SetQuickSlot (3, 0, the tonic) twice: the second, which changes nothing, is told too.
    let quick = InventoryRequest::QuickSlot {
        mode: QuickSlotMode::Discovery,
        index: 0,
        global: 1602,
    };
    for _ in 0..2 {
        let told = f
            .host
            .registry
            .inventory_request(SessionId(1), quick.clone(), t1, 0);
        let told = told.unwrap();
        let echoed = told.iter().any(|out| match &out.event {
            WorldEvent::InventoryChanged { update, .. } => update.quick_slots.len() == 1,
            _ => false,
        });
        assert!(echoed);
    }
}
