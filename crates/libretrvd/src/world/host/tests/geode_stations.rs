//! The Geode caves' host tests of G9a (plan §1.1): the Module Forge's and the Companion Trainer's
//! upgrades with their answer and the slot's reset, and the hub's other stations: the Forever Home
//! Finder's level, Thundros and the Workbench.

use libretrv_content::tables::{
    Category, DeconstructBook, ItemCatalog, MasteryTable, Material, Recipe, RecipeBook, RecipeItem,
    Station, StationBook, UpgradeStation, UpgradeTree, UpgradeTrees, YieldRule, item_type,
    recipe_item_type, upgrade_station,
};
use libretrv_entity::{Body, ComponentView, EntityBuilder, Obj, Val};
use libretrv_store::ItemRow;
use libretrv_world::geode::CaveEvent;
use libretrv_world::inventory::{ContainerKind, global_slot};

use super::*;
use crate::world::host::geode::Route;
use crate::world::host::upgrades::{self, ModuleUpgrade};

/// The hub's stations as the geode hub spawns them (OBSERVED ids 150, 125 and 135; the Forever
/// Home Finder's ours).
const MODULE_FORGE: (u64, &str) = (150, "placeable/crafting/geode/module_interactive");
const TRAINER: (u64, &str) = (125, "placeable/crafting/geode/companion_interactive");
const FOREVER_HOME: (u64, &str) = (
    127,
    "placeable/crafting/geode/deconstructor_foreverhome_interactive",
);
const WORKBENCH: (u64, &str) = (135, "placeable/crafting/geode/module_forge_interactive");
const THUNDROS: (u64, &str) = (69, "npc/merchant_geode_reliquary");
/// Where the stations stand, and the players beside them.
const CELL: [i32; 3] = [64, 90, 64];
const BESIDE: [f32; 3] = [66.5, 90.0, 66.5];

const VACUUM: &str = "abilities/discovery/vacuum";
const VISION: &str = "abilities/discovery/vision";
const VISION_RECIPE: &str = "recipe_abilities_discovery_vision";
const QUBRIK: &str = "item/companion/qubrik_common";
const CRYSTAL: &str = "item/crafting/crystal";
const GEARS: &str = "item/crafting/ancientgears";
const BOND: &str = "item/crafting/bond_crystalizer";
const COGWINE: &str = "item/crafting/cogwine";
const INERT: &str = "item/currency/delve_basic";
const TOKEN: &str = "item/currency/geode_tutorial";
/// Thundros' four offers (OBSERVED, reliquary-guild §3): the reliquary and its price.
const RELIQUARIES: [(&str, &str, i64); 4] = [
    ("item/reliquary/merchant_common", CRYSTAL, 100),
    ("item/reliquary/merchant_uncommon", CRYSTAL, 700),
    ("item/reliquary/merchant_rare", CRYSTAL, 4_000),
    ("item/reliquary/tutorial", TOKEN, 1),
];

/// The bags every container of an upgrade's cost and result is in.
const BAGS: [ContainerKind; 4] = [
    ContainerKind::Currency,
    ContainerKind::Geode,
    ContainerKind::Discovery,
    ContainerKind::Modules,
];

fn material(prefab: &str, count: i64) -> Material {
    Material {
        prefab: prefab.into(),
        count,
    }
}

/// A spawn of the station `prefab` over its prefab, standing at [`CELL`].
fn station_spawn((id, prefab): (u64, &str)) -> wire::WorldSpawnEntity {
    wire::WorldSpawnEntity {
        entity_id: Some(id),
        asset_path: Some(prefab.into()),
        cell_x: Some(CELL[0]),
        cell_y: Some(CELL[1]),
        cell_z: Some(CELL[2]),
        ..wire::WorldSpawnEntity::default()
    }
}

/// Thundros' whole spawn, its 0x218 holding its one catalog of [`RELIQUARIES`].
fn thundros_spawn() -> wire::WorldSpawnEntity {
    let none = Obj::new()
        .with(0, Val::Str("none".into()))
        .with(1, Val::Obj(Obj::new()));
    let offer = |(item, price, cost): (&str, &str, i64)| {
        let offer = Obj::new()
            .with(0, Val::Str(item.into()))
            .with(1, Val::Int(1))
            .with(2, Val::Str(price.into()))
            .with(3, Val::Int(cost))
            .with(17, Val::Obj(none.clone()));
        Val::Obj(offer)
    };
    let catalog = Obj::new()
        .with(0, Val::List(RELIQUARIES.map(offer).into()))
        .with(4, Val::Int(-1));
    let mut store = Body::new(0x218).unwrap();
    (store.set_in(1, 0, Val::List(vec![Val::Obj(catalog)]))).unwrap();
    let mut own = Body::new(0x00).unwrap();
    own.set_in(0, 0, Val::Str(THUNDROS.1.into())).unwrap();
    let mut entity = EntityBuilder::new(0x58, i64::try_from(THUNDROS.0).unwrap());
    entity.push(&own).push(&store);
    wire::WorldSpawnEntity {
        entity_id: Some(THUNDROS.0),
        entity: entity.assemble().into(),
        ..wire::WorldSpawnEntity::default()
    }
}

/// A hub of the geode stations and Thundros, its content the trees, the items, the tracks' points
/// for source 28, the Forever Home Finder's companion yields by level and the Workbench's recipe;
/// Alice (session 1, entity 41) and Bob (2, 42) beside the stations, Alice holding `held`.
fn stations_fixture(held: &[ItemRow]) -> (Fixture, OutboxReader, OutboxReader) {
    use libretrv_content::tables::ItemDef;

    let item = |path: &str, category: &str, kind: i64| ItemDef {
        category: category.into(),
        item_type: kind,
        stackable: true,
        ..ItemDef::new(path)
    };
    let upgradable = |path: &str, category: &str, kind: i64, tree: &str| ItemDef {
        stackable: false,
        slot_count: Some(0),
        upgrade_tree: Some(tree.into()),
        ..item(path, category, kind)
    };
    let mut items = vec![
        upgradable(
            VACUUM,
            "Discovery",
            item_type::MODULE,
            "vacuum_upgrade_tree",
        ),
        upgradable(
            VISION,
            "Discovery",
            item_type::MODULE,
            "vision_upgrade_tree",
        ),
        upgradable(
            QUBRIK,
            "Geode",
            item_type::GEODE_COMPANION,
            "qubrik_common_upgrade_tree",
        ),
        item(CRYSTAL, "Geode", -1),
        item(GEARS, "Geode", -1),
        item(BOND, "Geode", -1),
        item(COGWINE, "Geode", -1),
        item(INERT, "Currency", -1),
        item(TOKEN, "Currency", -1),
    ];
    items.extend(RELIQUARIES.map(|(path, ..)| item(path, "Geode", item_type::RELIQUARY)));
    items.sort_by(|a, b| a.path.cmp(&b.path));
    let mut content =
        Arc::unwrap_or_clone(tables::placeholder()).with_items(ItemCatalog::from_items(items));
    let vacuum = (1..=5).map(|n| {
        let cost = match n {
            4 => vec![
                material(GEARS, 480),
                material(INERT, 375),
                material(CRYSTAL, 700),
            ],
            _ => vec![material(CRYSTAL, 100)],
        };
        (format!("vacuum_0{n}"), cost)
    });
    let qubrik = [(2, 1, 16, 300), (3, 2, 24, 450)].map(|(n, bonds, cogwine, crystal)| {
        let cost = vec![
            material(BOND, bonds),
            material(COGWINE, cogwine),
            material(CRYSTAL, crystal),
        ];
        (format!("qubrik_common_level_0{n}"), cost)
    });
    content.upgrade_trees = UpgradeTrees::from_trees([
        (
            "vacuum_upgrade_tree".into(),
            UpgradeTree::chain("none", vacuum),
        ),
        (
            "qubrik_common_upgrade_tree".into(),
            UpgradeTree::chain("qubrik_common_level_01", qubrik),
        ),
    ]);
    // Source 28's points in both tracks, 50 (FACT, the 475 tables); a TRV level at 25.
    let track = |deltas: Vec<u32>| MasteryTable {
        level_rewards: vec![Vec::new(); deltas.len()],
        deltas,
        points: BTreeMap::from([(28, 50)]),
        ..MasteryTable::default()
    };
    (content.mastery, content.geode_mastery) = (track(vec![0, 0, 25]), track(vec![0, 0, 1_000]));
    let upgrades = |kind| Station {
        profession: -1,
        upgrades: Some(UpgradeStation {
            kind,
            offers: Vec::new(),
        }),
        ..Station::default()
    };
    // The Workbench lists its module recipes (FACT: category "Advanced Modules", Vision's 130
    // crystal among its inputs; the test's recipe takes crystal alone).
    let workbench = Station {
        profession: -1,
        categories: vec![Category {
            name: "Advanced Modules".into(),
            recipes: vec![VISION_RECIPE.into()],
        }],
        ..Station::default()
    };
    content.stations = StationBook::from_stations([
        (
            MODULE_FORGE.1.into(),
            upgrades(upgrade_station::MODULE_UPGRADER),
        ),
        (TRAINER.1.into(), upgrades(upgrade_station::COMPANION_FORGE)),
        (
            FOREVER_HOME.1.into(),
            upgrades(upgrade_station::FOREVER_HOME_FINDER),
        ),
        (WORKBENCH.1.into(), workbench),
    ]);
    // The companions' crystal by level (FACT, deconstruct_geode's common rule: 200 to 1,000).
    let by_level = (0..5).map(|level| (level, vec![material(CRYSTAL, 200 * (level + 1))]));
    let rule = YieldRule {
        by_level: by_level.collect(),
        ..YieldRule::default()
    };
    let kind = upgrade_station::FOREVER_HOME_FINDER;
    content.deconstruct = DeconstructBook::default().with_table(
        item_type::GEODE_COMPANION,
        kind,
        "geode",
        vec![rule],
    );
    let row = |prefab: &str, count| RecipeItem {
        prefab: prefab.into(),
        count,
        kind: recipe_item_type::PREFAB,
        ..RecipeItem::default()
    };
    content.recipes = RecipeBook::from_recipes([Recipe {
        id: VISION_RECIPE.into(),
        inputs: vec![row(CRYSTAL, 130)],
        results: vec![row(VISION, 1)],
        needs_station: true,
        batch_max: 1,
        ..Recipe::default()
    }]);
    let entry = HubEntry::synthetic(None).unwrap();
    let stations = [MODULE_FORGE, TRAINER, FOREVER_HOME, WORKBENCH].map(station_spawn);
    let entry = stations.into_iter().fold(entry, HubEntry::with_spawn);
    let entry = entry.with_spawn(thundros_spawn());
    let mut f =
        Fixture::start_with_content(None, Arc::new(entry), None, FIRST_ID, Arc::new(content));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.store.items().write(alice, held, &[]).unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    f.moved(1, BESIDE);
    f.moved(2, BESIDE);
    f.host.think(&mut f.store, Instant::now());
    drain(&mut to_alice);
    drain(&mut to_bob);
    (f, to_alice, to_bob)
}

/// A row of Alice's: `count` of `prefab` in `slot` of `kind`, its upgrades `nodes` when any.
fn row(kind: ContainerKind, slot: u32, prefab: &str, count: u32, nodes: &[&str]) -> ItemRow {
    let data = (!nodes.is_empty()).then(|| serde_json::json!({"upgraded": {"nodes": nodes}}));
    ItemRow {
        container: kind.index(),
        slot,
        prefab: prefab.into(),
        count,
        data,
    }
}

/// How many of `prefab` Alice holds in the bags.
fn held(f: &Fixture, prefab: &str) -> u64 {
    let inventory = f.host.registry().inventory(SessionId(1)).unwrap();
    inventory.count_in(prefab, &BAGS)
}

/// The upgrades of Alice's `prefab`.
fn nodes(f: &Fixture, prefab: &str) -> Vec<String> {
    let inventory = f.host.registry().inventory(SessionId(1)).unwrap();
    let mut items = inventory.items();
    let (.., slot) = items.find(|(.., slot)| slot.item.prefab == prefab).unwrap();
    slot.item.data.upgrades().to_vec()
}

/// The 0x372 f0 values of `entity`'s updates among `messages`.
fn upgrade_slots(messages: &[RawMessage], entity: u64) -> Vec<Val> {
    let wire = crate::world::net_event::UPGRADE_SLOT_WIRE;
    let bodies = deltas(messages, entity, wire);
    let field = |body: &Vec<u8>| ComponentView::parse_delta(wire, body).unwrap().get(0, 0);
    bodies.iter().filter_map(field).collect()
}

/// UpgradeItem of the Module Forge's form (OBSERVED `(8, 442, "vacuum_04", 150)`): its answer
/// 131 ms on in one frame with both tracks' 50 points under source 28 and detail 4, the TRV
/// level's effects, the costs taken from the currency and Geode bags, the node in the module's
/// 0x370 and 0x372 {0: 8}, which Bob sees too; Alice's reset clears it 126 ms on for both, its
/// repeats swallowed, and a reset naming another entity is not hers to answer. A skipped node,
/// the wrong station and a cost the bags lack change nothing; the trainer trains a companion along
/// its tree.
#[test]
fn the_module_forge_and_the_trainer_upgrade_along_the_tree_and_clear_the_slot() {
    let rows = [
        row(
            ContainerKind::Discovery,
            8,
            VACUUM,
            1,
            &["vacuum_01", "vacuum_02", "vacuum_03"],
        ),
        row(ContainerKind::Modules, 0, QUBRIK, 1, &[]),
        row(ContainerKind::Geode, 0, CRYSTAL, 2_000, &[]),
        row(ContainerKind::Geode, 1, GEARS, 480, &[]),
        row(ContainerKind::Geode, 2, BOND, 1, &[]),
        row(ContainerKind::Geode, 3, COGWINE, 40, &[]),
        row(ContainerKind::Currency, 0, INERT, 375, &[]),
    ];
    let (mut f, mut to_alice, mut to_bob) = stations_fixture(&rows);
    let alice = SessionId(1);
    let ask =
        |node: &str, (slot, container): (i64, ContainerKind), station: (u64, &str)| ModuleUpgrade {
            slot,
            container: i64::from(container.index()),
            node: node.into(),
            station: i64::try_from(station.0).unwrap(),
        };
    let vacuum = (8, ContainerKind::Discovery);
    let qubrik = (0, ContainerKind::Modules);
    let upgrade = |f: &mut Fixture, request: &ModuleUpgrade, at: Instant| {
        upgrades::module_upgrade(&mut f.host, &mut f.store, alice, request, at)
    };
    let later = |at: Instant, ms: u64| at + Duration::from_millis(ms);
    let t0 = Instant::now();

    // Both stations' windows stand (OBSERVED: the Module Forge's interaction got no answer).
    for (station, counter) in [(MODULE_FORGE, 2), (TRAINER, 3)] {
        let subject = i64::try_from(station.0).unwrap();
        f.host
            .world_interaction(&mut f.store, alice, subject, counter);
    }
    assert!(drain(&mut to_alice).is_empty(), "their windows stand");

    // Another bag's item is the gear forge's; a skipped node, a module at the trainer: nothing.
    let gear = ModuleUpgrade {
        container: i64::from(ContainerKind::Adventure.index()),
        ..ask("vacuum_04", vacuum, MODULE_FORGE)
    };
    assert_eq!(upgrade(&mut f, &gear, t0), Route::NotHandled);
    let skipped = ask("vacuum_05", vacuum, MODULE_FORGE);
    assert_eq!(upgrade(&mut f, &skipped, t0), Route::Handled(()));
    let elsewhere = ask("vacuum_04", vacuum, TRAINER);
    assert_eq!(upgrade(&mut f, &elsewhere, t0), Route::Handled(()));
    f.host.think(&mut f.store, later(t0, 500));
    assert!(mastery_granted(&drain(&mut to_alice)).is_empty());
    assert_eq!((nodes(&f, VACUUM).len(), held(&f, CRYSTAL)), (3, 2_000));

    // The fourth node: nothing before 131 ms, then the one frame.
    let t1 = later(t0, 1_000);
    let fourth = ask("vacuum_04", vacuum, MODULE_FORGE);
    assert_eq!(upgrade(&mut f, &fourth, t1), Route::Handled(()));
    f.host.think(&mut f.store, later(t1, 100));
    assert!(mastery_granted(&drain(&mut to_alice)).is_empty());
    f.host.think(&mut f.store, later(t1, 131));
    let frames = drain_frames(&mut to_alice);
    let answers: Vec<_> = (frames.iter())
        .filter(|frame| !mastery_granted(frame).is_empty())
        .collect();
    let [frame] = answers[..] else {
        panic!("{} answer frames", answers.len());
    };
    let paid = |detail| {
        use crate::world::net_event::Param;
        vec![
            Param::Int(50),
            Param::Int(28),
            Param::Int(detail),
            Param::text(Vec::new()),
        ]
    };
    assert_eq!(mastery_granted(frame), [paid(4), paid(4)]);
    assert!(
        names(frame)
            .iter()
            .any(|name| name == "ApplyLevelUpEffects")
    );
    for bag in [
        ContainerKind::Currency,
        ContainerKind::Geode,
        ContainerKind::Discovery,
    ] {
        let wire = u64::from(bag.index()) * 2;
        assert!(!deltas(frame, 41, wire).is_empty(), "{bag:?}");
    }
    assert_eq!(upgrade_slots(frame, 41), [Val::Int(8)]);
    let all = ["vacuum_01", "vacuum_02", "vacuum_03", "vacuum_04"];
    assert_eq!(nodes(&f, VACUUM), all);
    assert_eq!(
        [GEARS, INERT, CRYSTAL].map(|prefab| held(&f, prefab)),
        [0, 0, 1_300]
    );
    assert_eq!(upgrade_slots(&drain(&mut to_bob), 41), [Val::Int(8)]);
    let module = CaveEvent::ModuleUpgraded {
        module: VACUUM.into(),
        level: 4,
    };
    assert_eq!(f.host.upgrades.take_events(), [(alice, module)]);
    f.host.flush_all(&mut f.store).unwrap();
    let account = f.host.members[&alice].account;
    let rows = f.store.items().load(account).unwrap();
    let stored = rows.iter().find(|row| row.prefab == VACUUM).unwrap();
    assert_eq!(
        stored.data,
        Some(serde_json::json!({"upgraded": {"nodes": all}}))
    );

    // Alice's reset and its repeats: the slot back to -1 for both, 126 ms on; then the gear
    // forge's path again. Bob's reset of his own slot is the gear forge's; one naming Alice is
    // not his.
    let t2 = later(t1, 200);
    let reset =
        |f: &mut Fixture, session, at| upgrades::reset_slot(&mut f.host, &mut f.store, session, at);
    assert_eq!(reset(&mut f, alice, t2), Route::Handled(()));
    assert_eq!(reset(&mut f, alice, later(t2, 40)), Route::Handled(()));
    assert_eq!(reset(&mut f, SessionId(2), t2), Route::NotHandled);
    f.host.think(&mut f.store, later(t2, 100));
    assert!(upgrade_slots(&drain(&mut to_alice), 41).is_empty());
    f.host.think(&mut f.store, later(t2, 126));
    assert_eq!(upgrade_slots(&drain(&mut to_alice), 41), [Val::Int(-1)]);
    assert_eq!(upgrade_slots(&drain(&mut to_bob), 41), [Val::Int(-1)]);
    assert_eq!(reset(&mut f, alice, later(t2, 300)), Route::NotHandled);
    let named = |entity| wire::WorldNetEvent {
        event_name: crate::world::net_event::RESET_UPGRADE_SLOT.into(),
        entity_id: entity,
        ..wire::WorldNetEvent::default()
    };
    let own = libretrv_world::EntityId(42);
    let foreign = crate::world::game::foreign_reset;
    assert_eq!(
        (foreign(&named(41), own), foreign(&named(42), own)),
        (true, false)
    );

    // The trainer: level 2 pays its tree's cost; level 3 needs two Bond Crystalizers.
    let t3 = later(t2, 1_000);
    let trained = ask("qubrik_common_level_02", qubrik, TRAINER);
    assert_eq!(upgrade(&mut f, &trained, t3), Route::Handled(()));
    f.host.think(&mut f.store, later(t3, 131));
    assert_eq!(mastery_granted(&drain(&mut to_alice)), [paid(1), paid(1)]);
    assert_eq!(nodes(&f, QUBRIK), ["qubrik_common_level_02"]);
    assert_eq!(
        [BOND, COGWINE, CRYSTAL].map(|prefab| held(&f, prefab)),
        [0, 24, 1_000]
    );
    let companion = CaveEvent::CompanionTrained {
        key: QUBRIK.into(),
        level: 1,
    };
    assert_eq!(f.host.upgrades.take_events(), [(alice, companion)]);
    let short = ask("qubrik_common_level_03", qubrik, TRAINER);
    assert_eq!(upgrade(&mut f, &short, later(t3, 500)), Route::Handled(()));
    f.host.think(&mut f.store, later(t3, 1_000));
    assert!(mastery_granted(&drain(&mut to_alice)).is_empty());
    assert_eq!(
        (
            nodes(&f, QUBRIK).len(),
            held(&f, COGWINE),
            held(&f, CRYSTAL)
        ),
        (1, 24, 1_000)
    );
}

/// The hub's other stations: the Forever Home Finder collects a companion with three upgrades at
/// level 3's yield; Thundros' window stands and he sells his common reliquary for 100 crystal and
/// the tutorial one for its token; the Workbench crafts a module into the Discovery bag (0x374).
#[test]
fn the_forever_home_finder_thundros_and_the_workbench_serve_the_hub() {
    let three = [
        "qubrik_common_level_02",
        "qubrik_common_level_03",
        "qubrik_common_level_04",
    ];
    let rows = [
        row(ContainerKind::Geode, 5, QUBRIK, 1, &three),
        row(ContainerKind::Geode, 0, CRYSTAL, 230, &[]),
        row(ContainerKind::Currency, 0, TOKEN, 1, &[]),
    ];
    let (mut f, mut to_alice, _) = stations_fixture(&rows);
    let alice = SessionId(1);
    let id = |(id, _): (u64, &str)| i64::try_from(id).unwrap();

    // The Forever Home Finder's window stands; the companion of three nodes, unlocked, yields
    // level 3's 800.
    f.host
        .world_interaction(&mut f.store, alice, id(FOREVER_HOME), 3);
    assert!(drain(&mut to_alice).is_empty(), "its window stands");
    let inventory = f.host.registry().inventory(alice).unwrap();
    let companion = inventory
        .items()
        .find(|(.., slot)| slot.item.prefab == QUBRIK);
    let companion = i64::try_from(companion.unwrap().2.item.id.0).unwrap();
    f.host.set_lock(alice, companion, false).unwrap();
    let slot = global_slot(ContainerKind::Geode, 5).unwrap();
    let collect = Deconstruct {
        operation: Operation::Collect,
        items: vec![(slot, 1)],
        station: id(FOREVER_HOME),
    };
    f.host.deconstruct(&mut f.store, alice, &collect).unwrap();
    assert_eq!((held(&f, QUBRIK), held(&f, CRYSTAL)), (0, 1_030));

    // Thundros: the common reliquary for 100 crystal, the tutorial one for the token.
    drain(&mut to_alice);
    f.host
        .world_interaction(&mut f.store, alice, id(THUNDROS), 4);
    assert!(drain(&mut to_alice).is_empty(), "his window stands");
    f.host.purchase(&mut f.store, alice, 0, 0);
    f.host.purchase(&mut f.store, alice, 0, 3);
    let bought = RELIQUARIES.map(|(reliquary, ..)| held(&f, reliquary));
    assert_eq!(bought, [1, 0, 0, 1]);
    assert_eq!((held(&f, CRYSTAL), held(&f, TOKEN)), (930, 0));

    // The Workbench: the Vision module made into the Discovery bag.
    drain(&mut to_alice);
    f.host
        .world_interaction(&mut f.store, alice, id(WORKBENCH), 5);
    assert!(drain(&mut to_alice).is_empty(), "its window stands");
    let t0 = Instant::now();
    f.host
        .begin_craft(&mut f.store, alice, VISION_RECIPE, 1, id(WORKBENCH), t0);
    f.host.think(&mut f.store, t0 + Duration::from_millis(40));
    f.host.think(&mut f.store, t0 + Duration::from_millis(80));
    let made = drain(&mut to_alice);
    let discovery = u64::from(ContainerKind::Discovery.index()) * 2;
    assert!(!deltas(&made, 41, discovery).is_empty());
    let inventory = f.host.registry().inventory(alice).unwrap();
    let vision = inventory.count_in(VISION, &[ContainerKind::Discovery]);
    assert_eq!((vision, held(&f, CRYSTAL)), (1, 800));
}
