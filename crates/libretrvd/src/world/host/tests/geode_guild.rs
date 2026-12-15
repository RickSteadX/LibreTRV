//! The Geodian Guild, the Geodian thread and the Geode counters, fed by the caves' events (G12,
//! plan §2 G12 test 1): Gabbro's 15 critter deaths, tends and treasure mixed, complete him in
//! order with his claim and the Guild's day count; another Guild adventure is taken the same day
//! until the day's cap; the thread's steps move on a cave entry, a tool's use, an upgrade and a
//! reliquary charged full; and the ores, the eggs and the reliquaries are counted.

use libretrv_content::tables::{
    Activities, Activity, Claim, Claims, ItemCatalog, ItemDef, Objective, Prefab, Prefabs,
    player_metric,
};
use libretrv_entity::{ObjectBuilder, Val};
use libretrv_store::ItemRow;
use libretrv_world::geode::CaveEvent;
use libretrv_world::geode::events::{CareCause, tell_in};
use libretrv_world::inventory::ContainerKind;

use super::*;
use crate::world::content::{Catalog, PlayerBuilder, StoreData};

const GABBRO: &str = "adv_geode_gabbro_interact_critter";
const LAZUL: &str = "adv_geode_lazul_collect_inorganic";
const GUILD_CLAIM: &str = "crystal_lesser_xp_geodeadventure";
const ADVENTURINE: &str = "item/currency/adventurine_01";
const AUTO: &str = "item/consumable/donation/auto_adventure_complete_geodian_hub";
const ROGUE: &str = "item/reliquary/adventure_rare";
const CRYSTAL: &str = "item/crafting/crystal";
const GLEAM: &str = "item/crafting/gleamstone";
const BATTERY: &str = "abilities/discovery/battery";
const HOPPET: &str = "npc/discovery/critter_hoppet";
const THREAD: &str = "geodian_thread";
/// The thread's steps here, in order (FACT, the install's steps 01, 02, 16 and 10).
const STEPS: [&str; 4] = [
    "request_cavea_geodianthread_01",
    "interact_hookshot_geodianthread_02",
    "upgrade_gas_geodianthread_16",
    "charge_reliquary_geodianthread_10",
];
const STEP_CLAIM: &str = "geodianthread_reward_02";
const ALICE: SessionId = SessionId(1);

/// The objective of `kind` with `count` and its own fields as the install writes them.
fn objective(kind: &str, count: i64) -> Objective {
    Objective {
        kind: kind.into(),
        count,
        ..Objective::default()
    }
}

/// The content: the Guild's Gabbro (15 `cavecritter` kills) and Lazul, the thread's four steps,
/// their claims, the items and the hoppet's prefab with its tag (FACT, the install's).
fn content() -> libretrv_world::WorldContent {
    let item = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let mut items = vec![
        item(ADVENTURINE, "Crafting"),
        item(AUTO, "Items"),
        item(ROGUE, "Geode"),
        item(CRYSTAL, "Geode"),
        item(GLEAM, "Geode"),
        ItemDef {
            category: "Discovery".into(),
            ..ItemDef::new(BATTERY)
        },
    ];
    items.sort_by(|a, b| a.path.cmp(&b.path));
    let mut content =
        Arc::unwrap_or_clone(tables::placeholder()).with_items(ItemCatalog::from_items(items));
    let claim = |items: Vec<(String, u32)>| {
        let mut object = ObjectBuilder::new("claimprefab").unwrap();
        object.set_in(0, 11, Val::Bool(true)).unwrap();
        Claim {
            kind: "ClaimPrefab".into(),
            items,
            object: object.encode(),
            auto: true,
            ..Claim::default()
        }
    };
    let guild = claim(vec![(ADVENTURINE.into(), 350), (AUTO.into(), 1)]);
    let step = claim(vec![(CRYSTAL.into(), 25)]);
    content.claims = Claims::from_claims([
        (GUILD_CLAIM.to_owned(), guild),
        (STEP_CLAIM.to_owned(), step),
    ]);
    let guild = |id: &str, kind: &str, count, tag: &str| Activity {
        id: id.into(),
        category: 6,
        claim: GUILD_CLAIM.into(),
        experience: 10.0,
        duration: 64_800.0,
        objective: Objective {
            tags: vec![tag.into()],
            ..objective(kind, count)
        },
        ..Activity::default()
    };
    let step = |id: &str, objective: Objective, claim: &str| Activity {
        id: id.into(),
        category: 1,
        claim: claim.into(),
        experience: 1.0,
        duration: -1.0,
        objective,
        ..Activity::default()
    };
    let steps = [
        step(
            STEPS[0],
            Objective {
                world: Some("Discovery".into()),
                zone: Some(-1),
                place: Some("geode_cave_a".into()),
                ..objective("requestWorld", 1)
            },
            "",
        ),
        step(
            STEPS[1],
            Objective {
                targets: vec!["abilities/discovery/hookshot".into()],
                ..objective("interacted", 1)
            },
            STEP_CLAIM,
        ),
        step(
            STEPS[2],
            Objective {
                targets: vec!["battery_02".into()],
                ..objective("upgradepath", 1)
            },
            "",
        ),
        step(
            STEPS[3],
            Objective {
                metric: Some(71),
                ..objective("metric", 1)
            },
            "",
        ),
    ];
    let mut book = Activities::default();
    let adventures = [
        guild(GABBRO, "npckilled", 15, "cavecritter"),
        guild(LAZUL, "itemacquired", 3, "geode_builder_crate"),
    ];
    for activity in adventures.into_iter().chain(steps) {
        book.by_id.insert(activity.id.clone(), activity);
    }
    book.threads
        .insert(THREAD.into(), STEPS.map(str::to_owned).to_vec());
    book.active_limits = [(6, 1)].into();
    book.daily_caps = [(6, 5)].into();
    content.activities = Arc::new(book);
    let hoppet = Prefab {
        path: HOPPET.into(),
        kind: 0x58,
        tags: vec!["cavecritter".into(), "noMilkGeodeCritter".into()],
        ..Prefab::default()
    };
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([hoppet]));
    content
}

/// Alice's class experience, all classes.
fn experience(f: &Fixture) -> u64 {
    let progress = f.host.registry().player_progress(ALICE).unwrap();
    progress.values().map(|class| class.total()).sum()
}

/// Alice's counter `name`.
fn metric(f: &Fixture, name: &str) -> i64 {
    let at = usize::try_from(player_metric(name).unwrap()).unwrap();
    f.host.members[&ALICE].tally.as_ref().unwrap().values()[at]
}

/// Whether Alice completed `id`, and her progress of it while she holds it uncompleted.
fn standing(f: &Fixture, id: &str) -> (bool, Option<i64>) {
    let adventurer = f.host.members[&ALICE].quests.as_ref().unwrap().record();
    let held = adventurer.get(id);
    let done = held.is_some_and(|held| held.done) || adventurer.completed.contains_key(id);
    let progress = held.filter(|held| !held.done).map(|held| held.progress);
    (done, progress)
}

/// `events` told in cave `cave`, as Alice's (the critters' by their own carer), then a tick of the
/// host's adventures.
fn tell(f: &mut Fixture, cave: WorldId, events: Vec<CaveEvent>) {
    for event in events {
        assert!(tell_in(&mut f.host.registry, cave, (ALICE, event)));
    }
    f.host.follow_adventures(&mut f.store);
}

#[test]
fn the_caves_events_move_the_guild_the_thread_and_the_counters() {
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content()));
    let (classes, players) = (class_page(), PlayerBuilder::synthetic());
    let world_content = f.host.registry().content();
    let catalog = Catalog::load(classes, StoreData::builtin(), world_content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let cave = f.host.registry.open_cave(&mut f.store, 'a', 7).unwrap();
    let alice = f.account("Alice");
    let battery = ItemRow {
        container: ContainerKind::Discovery.index(),
        slot: 0,
        prefab: BATTERY.into(),
        count: 1,
        data: Some(serde_json::json!({"upgraded": {"nodes": ["battery_02"]}})),
    };
    f.store.items().write(alice, &[battery], &[]).unwrap();
    let hub = f.hub;
    f.hub = cave;
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.hub = hub;

    // The entry: the thread's first step, `requestWorld Discovery geode_cave_a`, met at the load
    // (`identity`), done at the tick.
    assert_eq!(standing(&f, STEPS[0]), (false, Some(1)));
    f.host.follow_adventures(&mut f.store);
    assert!(standing(&f, STEPS[0]).0);
    assert_eq!(standing(&f, STEPS[1]), (false, Some(0)));

    // A tool's use: the omni tool's moves nothing, the Claw's its step, paid 14,688 a point.
    let tuning = &libretrv_world::data::Data::builtin().tuning().xp;
    let before = experience(&f);
    drain(&mut to_alice);
    let used = |prefab: &str| CaveEvent::ToolUsed {
        prefab: prefab.into(),
    };
    tell(&mut f, cave, vec![used("abilities/discovery/omni_tool")]);
    assert_eq!(standing(&f, STEPS[1]), (false, Some(0)));
    tell(
        &mut f,
        cave,
        vec![used("prefabs/abilities/discovery/hookshot.binfab")],
    );
    assert!(standing(&f, STEPS[1]).0);
    // The player's boosts and the tuning's slowdown over 14,688 (data/adventures.yaml per_unit).
    let step_paid = experience(&f) - before;
    assert!(
        step_paid >= u64::from(tuning.slowed(14_688.0)),
        "{step_paid}"
    );
    let crystal = |f: &Fixture| {
        f.host
            .registry()
            .inventory(ALICE)
            .unwrap()
            .count_of(CRYSTAL)
    };
    assert_eq!(crystal(&f), 25);

    // An upgrade whose module holds the step's node, then a reliquary charged full.
    let upgraded = CaveEvent::ModuleUpgraded {
        module: BATTERY.into(),
        level: 1,
    };
    tell(&mut f, cave, vec![upgraded]);
    assert!(standing(&f, STEPS[2]).0);
    assert_eq!(metric(&f, "GeodeGASModuleUpgrades"), 1);
    assert_eq!(standing(&f, STEPS[3]), (false, Some(0)));
    tell(&mut f, cave, vec![CaveEvent::ReliquaryFull]);
    assert_eq!(metric(&f, "ReliquaryCharged"), 1);
    f.host.follow_adventures(&mut f.store);
    assert!(standing(&f, STEPS[3]).0);

    // Gabbro: 14 of Alice's critters (tends and treasure), one of another carer's and nothing
    // else move him; the 15th completes him at the tick.
    f.host
        .accept_adventure(&mut f.store, ALICE, GABBRO, (138, true))
        .unwrap();
    let died = |cause, by| CaveEvent::CritterDied {
        species: "hoppet".into(),
        cause,
        by,
    };
    let mut deaths: Vec<CaveEvent> = (0..14)
        .map(|n| {
            died(
                if n % 4 == 3 {
                    CareCause::Treasure
                } else {
                    CareCause::Tend
                },
                ALICE,
            )
        })
        .collect();
    deaths.push(died(CareCause::Tend, SessionId(2)));
    deaths.push(CaveEvent::CacheSpawned);
    tell(&mut f, cave, deaths);
    assert_eq!(standing(&f, GABBRO), (false, Some(14)));
    let before = experience(&f);
    drain(&mut to_alice);
    tell(&mut f, cave, vec![died(CareCause::Treasure, ALICE)]);
    assert!(standing(&f, GABBRO).0);
    // The class experience (14,688 × f11 10) before OnCompletedObjective, then the claim's
    // receipt beside 0x23A in one update.
    let told = drain(&mut to_alice);
    let names = names(&told);
    let at = |name: &str| names.iter().position(|of| of == name);
    let (granted, completed) = (at("GrantExperience"), at("OnCompletedObjective"));
    assert!(granted.is_some() && granted < completed, "{names:?}");
    assert_eq!(experience(&f) - before, 10 * step_paid);
    let updates = told
        .iter()
        .filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID);
    let receipt = updates.rev().find(|message| {
        let components = update_components(message);
        let has = |wire| components.iter().any(|(c, _)| *c == wire);
        has(protocol::objectives::OBJECTIVES_COMPONENT) && has(protocol::CLAIMS_COMPONENT)
    });
    assert!(receipt.is_some(), "no 0x23A with its claim");
    let inventory = f.host.registry().inventory(ALICE).unwrap();
    assert_eq!(inventory.crafting_count(ADVENTURINE), 350);
    let adventurer = f.host.members[&ALICE].quests.as_ref().unwrap().record();
    assert_eq!(adventurer.today[6], 1);
    assert_eq!(metric(&f, "AdventuresCompleted"), 1);

    // The same day: Gabbro again refused, Lazul taken; with the Guild's 5 done, Lazul refused.
    let accept = |f: &mut Fixture, id| {
        f.host
            .accept_adventure(&mut f.store, ALICE, id, (142, true))
    };
    assert!(accept(&mut f, GABBRO).is_err());
    assert!(accept(&mut f, LAZUL).is_ok());
    f.host.remove_objective(&mut f.store, ALICE, LAZUL);
    let member = f.host.members.get_mut(&ALICE).unwrap();
    member.quests.as_mut().unwrap().record_mut().today[6] = 5;
    assert!(accept(&mut f, LAZUL).is_err());

    // The counters: an ore's item from an ore cell (kind 27), not from grass; an egg.
    let gathered = |source: &str| CaveEvent::Gathered {
        item: GLEAM.into(),
        count: 2,
        source: source.into(),
    };
    let egg = CaveEvent::EggFound {
        prefab: "item/egg/family/hoppet".into(),
    };
    tell(&mut f, cave, vec![gathered("27:0"), gathered("8:0"), egg]);
    assert_eq!(metric(&f, "GleamstoneMined"), 2);
    assert_eq!(metric(&f, "CompanionEggsFound"), 1);
    // Read once: a later tick counts nothing again.
    f.host.follow_adventures(&mut f.store);
    assert_eq!(metric(&f, "GleamstoneMined"), 2);
}
