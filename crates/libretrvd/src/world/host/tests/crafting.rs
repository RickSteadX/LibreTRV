//! Recipes, crafting stations, weekly recipes and recipe grants.

use super::*;

/// A key mold placed lists its own categories, made up, then the recipe of
/// the tower's Hard key, made up, under the tower's collection name (shadow_tower.yaml's `molds`).
#[test]
fn key_mold_lists_old_recipes() {
    use libretrv_content::tables::{
        Category, Recipe, RecipeBook, RecipeItem, Station, StationBook,
    };
    use libretrv_entity::{Obj, UpdateView, Val};

    const MOLD_ITEM: &str = "placeable/crafting/zq_mold";
    let tower = libretrv_world::tower::TowerData::builtin();
    let molds = &tower.molds;
    let hard_key = Recipe {
        id: "recipe_zq_hard_key".into(),
        results: vec![RecipeItem {
            prefab: tower.keys[1].clone(),
            count: 1,
            ..RecipeItem::default()
        }],
        ..Recipe::default()
    };
    let own = vec!["recipe_zq_key".to_owned()];
    let name = "zq".to_owned();
    let station = Station {
        profession: -1,
        categories: vec![Category {
            name,
            recipes: own.clone(),
        }],
        ..Station::default()
    };
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    let pair = (MOLD_ITEM.to_owned(), molds.prefabs[0].clone());
    content.objects = libretrv_world::ObjectCatalog::from_pairs([pair]);
    content.stations = StationBook::from_stations([(molds.prefabs[0].clone(), station)]);
    content.recipes = RecipeBook::from_recipes([hard_key]);
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.step(1, [40.0, 0.0, 0.0]);
    let (cell, hub) = ([f.spawn[0] as i32 + 41, 85, f.spawn[2] as i32], f.hub);
    let host = &mut f.host;
    host.place_object_for_admin(&mut f.store, Actor::server(), hub, MOLD_ITEM, cell, 0)
        .unwrap();
    let spawns = drain(&mut to_alice);
    let spawn = spawns
        .iter()
        .find(|message| reading::parse_object_spawn(message).is_some());
    let overrides = spawn.unwrap().field(1).unwrap().value.as_bytes();
    let overrides = UpdateView::parse_lenient(overrides.unwrap()).unwrap();
    let listed = |name: &str, recipes: &[String]| {
        let recipes = Val::List(recipes.iter().cloned().map(Val::Str).collect());
        let category = Obj::new().with(0, Val::Str(name.into()));
        Val::Obj(category.with(1, recipes).with(2, Val::Bool(false)))
    };
    let hard_key = ["recipe_zq_hard_key".to_owned()];
    let listed = vec![listed("zq", &own), listed(&molds.category, &hard_key)];
    let crafting = overrides.component(0x7a).unwrap();
    assert_eq!(crafting.get(0, 14), Some(Val::List(listed)));
}

/// A host whose content has three made-up recipes: two every player knows and one to unlock,
/// spelled in mixed case as the collection spells some ids.
fn recipe_fixture() -> Fixture {
    use libretrv_content::tables::{Recipe, RecipeBook};

    let recipe = |id: &str, needs_unlock| Recipe {
        id: id.to_owned(),
        needs_unlock,
        ..Recipe::default()
    };
    let book = RecipeBook::from_recipes([
        recipe("recipe_zq_a", false),
        recipe("recipe_zq_b", false),
        recipe("recipe_zq_Locked", true),
    ]);
    let players = crate::world::content::PlayerBuilder::synthetic().with_recipes(book.defaults());
    let entry = Arc::new(HubEntry::synthetic_with(players, None).unwrap());
    let mut content = (*tables::placeholder()).clone();
    content.recipes = book;
    Fixture::start_with_content(None, entry, None, FIRST_ID, Arc::new(content))
}

/// A player knows every default recipe from its entry; an admin's unlock reaches it at once with
/// its whole list, and a later 0x1BC change leaves the list out.
#[test]
fn recipes_sent_whole_on_change() {
    use crate::world::content::SYNTHETIC_MARK;

    let mut f = recipe_fixture();
    let alice = f.account("Alice");
    f.own_all(alice);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let profile = f.host.player_profile(&mut f.store, SessionId(1)).unwrap();
    let defaults = ["recipe_zq_a", "recipe_zq_b"];
    let entry = f.host.entry.collections(&profile).unwrap();
    assert_eq!(known_recipes(&entry).unwrap(), defaults);
    // Named in any case; the registry's spelling is kept.
    let keys = f
        .host
        .recipes_named(Some("recipes/RECIPE_ZQ_LOCKED"))
        .unwrap();
    let made = f
        .host
        .change_recipes(&mut f.store, Actor::server(), alice, &keys, true)
        .unwrap();
    assert_eq!(
        (made.changed, made.online),
        (vec!["recipe_zq_Locked".into()], true)
    );
    let own = drain_frames(&mut to_alice);
    let components = update_components(&own[0][0]);
    assert_eq!(components.len(), 1);
    assert_eq!(
        known_recipes(&components[0].1).unwrap(),
        ["recipe_zq_a", "recipe_zq_b", "recipe_zq_Locked"]
    );
    // A mount chosen: 0x1BC changes without the recipes.
    let mount = format!("collections/mount/{SYNTHETIC_MARK}_2");
    f.host.equip(&mut f.store, SessionId(1), 2, &mount).unwrap();
    let own = drain_frames(&mut to_alice);
    let (wire, collections) = update_components(&own[0][0]).pop().unwrap();
    assert_eq!((wire, known_recipes(&collections)), (0x1bc, None));
    // Locked again: the list goes whole once more.
    f.host
        .change_recipes(&mut f.store, Actor::server(), alice, &keys, false)
        .unwrap();
    let own = drain_frames(&mut to_alice);
    assert_eq!(
        known_recipes(&update_components(&own[0][0])[0].1).unwrap(),
        defaults
    );
}

/// An account in no world finds its unlock at its next entry; a recipe every player knows, or one
/// the registry lacks, cannot be unlocked or locked.
#[test]
fn offline_unlock_waits_for_entry() {
    let mut f = recipe_fixture();
    let bob = f.account("Bob");
    assert!(f.host.recipes_named(Some("recipes/recipe_zq_a")).is_err());
    assert!(
        f.host
            .recipes_named(Some("recipes/recipe_zq_nope"))
            .is_err()
    );
    let every = f.host.recipes_named(None).unwrap();
    assert_eq!(every, ["recipe_zq_Locked"]);
    let made = f
        .host
        .change_recipes(&mut f.store, Actor::server(), bob, &every, true)
        .unwrap();
    assert!(!made.online);
    let held = f.host.recipes_of(&mut f.store, bob);
    assert_eq!((held.known, held.total), (3, 3));
    f.join(2, bob, 42);
    let profile = f.host.player_profile(&mut f.store, SessionId(2)).unwrap();
    assert_eq!(
        known_recipes(&f.host.entry.collections(&profile).unwrap()).unwrap(),
        ["recipe_zq_a", "recipe_zq_b", "recipe_zq_Locked"]
    );
}

/// The live events at an entry are the captured ones brought up to it. On 2026-12-10 the week's
/// Chaos Chest is the Chaos Crafter's next item, after the weeks the captures show (tf's of 12-01
/// the last). Its recipe crafts then, not the weeks before.
#[test]
fn weekly_chaos_chest_crafts() {
    use crate::world::content::live_events_testing::{body, event, lists, null};
    use crate::world::content::{CHAOS_CRAFTER, EventSchedule};
    use libretrv_content::tables::{Category, Recipe, RecipeItem, Station, StationBook};

    const WEEK: i64 = 7 * 86_400_000;
    // Tuesdays 11:00 UTC: S1's week (2026-10-20), and 2026-12-01.
    const CAPTURED: i64 = 1_792_494_000_000;
    const DEC_1: i64 = CAPTURED + 6 * WEEK;
    let goldfish = "chaos_chest_pet_zq_goldfish";
    let recipe = Recipe {
        id: "recipe_zq_goldfish".into(),
        inputs: vec![RecipeItem {
            prefab: ZQ_ORE.into(),
            count: 1,
            ..RecipeItem::default()
        }],
        results: vec![RecipeItem {
            prefab: ZQ_RING.into(),
            count: 1,
            ..RecipeItem::default()
        }],
        needs_station: true,
        batch_max: 1,
        event: goldfish.into(),
        ..Recipe::default()
    };
    let bench = Station {
        profession: -1,
        categories: vec![Category {
            name: "zq".into(),
            recipes: vec![recipe.id.clone()],
        }],
        ..Station::default()
    };
    let mut f = crafting_fixture_with(bench.clone(), vec![recipe]);
    let poop = "chaos_chest_pet_zq_poop";
    let week = || event("ChaosChest", poop, [CAPTURED, CAPTURED + WEEK], "zq/poop");
    let captured = body(vec![null(), week()], vec![week()], Vec::new());
    let stations = StationBook::from_stations([(CHAOS_CRAFTER.to_owned(), bench)]);
    let recipes = &f.host.registry.content().recipes;
    let schedule = EventSchedule::new(&captured, recipes, &stations).unwrap();
    f.host.set_live_events(Some(Arc::new(schedule)));
    let (station, _to_alice, _) = at_station(&mut f, 1);
    let held = |f: &Fixture| {
        let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
        (inventory.count_of(ZQ_ORE), inventory.count_of(ZQ_RING))
    };
    let start = Instant::now();
    let craft = |f: &mut Fixture, wall: i64| {
        f.host.registry.set_wall_clock(start, wall);
        f.host.begin_craft(
            &mut f.store,
            SessionId(1),
            "recipe_zq_goldfish",
            1,
            station as i64,
            start,
        );
        f.host
            .think(&mut f.store, start + Duration::from_millis(40));
        f.host.live_events_body(start).map(|body| lists(&body))
    };

    // Friday 2026-11-20: the capture's last week, its item not yet out.
    let lists = craft(&mut f, DEC_1 - 2 * WEEK + 3 * 86_400_000).unwrap();
    let carpet = (
        "chaos_chest_mount_carpet_ace".to_owned(),
        DEC_1 - 2 * WEEK,
        DEC_1 - WEEK,
    );
    assert_eq!(lists[1], [carpet]);
    assert_eq!(held(&f), (1, 0), "refused: its event never ran");

    // Saturday 2026-12-05: the week tf shows, the Royal Goldfish's.
    let lists = craft(&mut f, DEC_1 + 4 * 86_400_000 + 3_600_000).unwrap();
    let royal = (
        "chaos_chest_pet_goldfish_royal".to_owned(),
        DEC_1,
        DEC_1 + WEEK,
    );
    assert_eq!(lists[1], [royal], "the events on");
    assert_eq!(held(&f), (1, 0), "refused: its event is not on");

    // Thursday 2026-12-10: the Chaos Crafter's first item, after the weeks seen.
    let thursday = DEC_1 + WEEK + 2 * 86_400_000 + 3_600_000;
    let lists = craft(&mut f, thursday).unwrap();
    let live = (goldfish.to_owned(), DEC_1 + WEEK, DEC_1 + 2 * WEEK);
    assert_eq!(lists[1], std::slice::from_ref(&live), "the events on");
    assert_eq!(lists[0], [(String::new(), 0, 0), live], "the Welcome slots");
    let past: Vec<(&str, i64)> = lists[2]
        .iter()
        .map(|(id, at, _)| (id.as_str(), *at))
        .collect();
    let megacore = "chaos_chest_lootbox_chaos_megacore";
    let ran = [poop, megacore, "chaos_chest_mount_blastflower_bell"];
    let ran = ran.into_iter().chain([
        "chaos_chest_pet_caterpillar_duck",
        "chaos_chest_mount_carpet_ace",
        megacore,
        "chaos_chest_pet_goldfish_royal",
    ]);
    let weeks = (0..).map(|week| CAPTURED + week * WEEK);
    assert_eq!(
        past,
        ran.zip(weeks).collect::<Vec<_>>(),
        "the weeks that ran"
    );
    assert_eq!(held(&f), (0, 1), "made: its event is on");

    // The Chaos Forge's weekly event switched on: this week's from Monday 11:00 UTC, after the
    // events on, its own section {0: 3}; a forging goes by it.
    assert_eq!(f.host.chaos_event(), None);
    f.host.set_chaos_forge_event(true);
    let body = f.host.live_events_body(start).unwrap();
    let on = crate::world::content::live_events_testing::lists(&body);
    let monday = DEC_1 + WEEK - 86_400_000;
    let forge = (
        "itemupgradepicknewstats_weekly".to_owned(),
        monday,
        monday + WEEK,
    );
    let chest = (goldfish.to_owned(), DEC_1 + WEEK, DEC_1 + 2 * WEEK);
    assert_eq!(on[1], [chest, forge]);
    assert_eq!(f.host.chaos_event(), Some(3));
    use libretrv_content::binfab::{self, Value};
    let doc = binfab::parse_sections(&body);
    let Some(Value::Map { entries, .. }) = doc.sections[0].get(1) else {
        panic!("no f1");
    };
    let Some((_, Value::Sections(sections))) = entries.last() else {
        panic!("not the event's sections");
    };
    assert_eq!(sections[1].get(0), Some(&Value::Varint(6)), "x 3, zigzag");
}

/// A craft starts at the next tick and ends with its notice, as S1's portal craft did.
#[test]
fn craft_starts_next_tick() {
    use libretrv_entity::Val;

    let bench = libretrv_content::tables::Station {
        profession: -1,
        categories: vec![libretrv_content::tables::Category {
            name: "zq".into(),
            recipes: vec!["recipe_zq_portal".into()],
        }],
        ..libretrv_content::tables::Station::default()
    };
    let mut f = crafting_fixture(bench);
    let (station, mut to_alice, mut to_bob) = at_station(&mut f, 15);
    let held = |f: &Fixture| {
        let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
        (inventory.count_of(ZQ_ORE), inventory.count_of(ZQ_PORTAL))
    };
    let ms = Duration::from_millis;
    let start = Instant::now();
    f.host.begin_craft(
        &mut f.store,
        SessionId(1),
        "RECIPE_ZQ_PORTAL",
        1,
        station as i64,
        start,
    );
    assert!(drain(&mut to_alice).is_empty(), "nothing before the tick");
    f.host.think(&mut f.store, start + ms(40));
    let own = drain_frames(&mut to_alice);
    assert_eq!(own.len(), 1);
    assert_eq!(
        crafting_fields(&own[0][0]),
        [
            (3, Val::Str("recipe_zq_Portal".into())),
            (6, Val::Bool(true)),
            (7, Val::Int(0)),
            (8, Val::Int(0)),
        ]
    );
    f.host.think(&mut f.store, start + ms(2_000));
    assert!(drain(&mut to_alice).is_empty());
    assert_eq!(held(&f), (15, 0), "an item takes its ore when it is made");
    f.host.think(&mut f.store, start + ms(3_040));
    let own = drain_frames(&mut to_alice);
    assert_eq!(own.len(), 1);
    let notice = wire::WorldLocNotification::from_raw(&own[0][0]).unwrap();
    assert_eq!(
        (notice.key.as_str(), notice.unknown_3),
        ("$Crafting_Complete", Some(-65_536))
    );
    let mut wires: Vec<u64> = update_components(&own[0][1]).iter().map(|c| c.0).collect();
    assert_eq!(wires.pop(), Some(0x7a));
    wires.sort_unstable();
    assert_eq!(
        wires,
        [0x120, 0x192],
        "the ore's and the portal's containers"
    );
    let portal = "recipe_zq_Portal";
    assert_eq!(
        crafting_fields(&own[0][1]),
        [
            (6, Val::Bool(false)),
            (7, Val::Int(-1)),
            (8, Val::Int(1)),
            (11, all_time(0, 1, 1, Some(portal))),
        ]
    );
    assert_eq!(held(&f), (0, 1));
    assert!(drain(&mut to_bob).is_empty(), "the others see nothing");

    // Two more from 5 s: the first made 3 s later, then the interrupt; the second's ore stays.
    let stack = [libretrv_world::ItemStack::new(ZQ_ORE, 30)];
    let alice = f.host.members[&SessionId(1)].account;
    f.host
        .grant_items(&mut f.store, Actor::server(), "test", alice, &stack, "test")
        .unwrap();
    drain(&mut to_alice);
    f.host.begin_craft(
        &mut f.store,
        SessionId(1),
        "recipe_zq_portal",
        2,
        station as i64,
        start + ms(5_000),
    );
    f.host.think(&mut f.store, start + ms(5_040));
    f.host.think(&mut f.store, start + ms(8_040));
    let own = drain_frames(&mut to_alice);
    assert_eq!(
        (own.len(), own[1].len()),
        (2, 1),
        "no notice before the end"
    );
    assert_eq!(
        crafting_fields(&own[1][0]),
        [
            (7, Val::Int(0)),
            (8, Val::Int(1)),
            (11, all_time(0, 1, 2, None))
        ]
    );
    f.host
        .interrupt_craft(&mut f.store, SessionId(1), start + ms(9_000));
    let own = drain_frames(&mut to_alice);
    assert_eq!((own.len(), own[0].len()), (1, 1));
    assert_eq!(
        crafting_fields(&own[0][0]),
        [(6, Val::Bool(false)), (7, Val::Int(-1)), (8, Val::Int(1))]
    );
    assert_eq!(held(&f), (15, 2));

    f.host.refuse_featured(SessionId(1));
    let own = drain(&mut to_alice);
    assert_eq!(crafting_fields(&own[0]), [(17, Val::Str(String::new()))]);
}

/// A station's interaction is left to its window, and a profession skill is kept.
#[test]
fn station_left_keeps_skill() {
    use libretrv_entity::Val;

    let ring_bench = libretrv_content::tables::Station {
        profession: 1,
        ..libretrv_content::tables::Station::default()
    };
    let mut f = crafting_fixture(ring_bench);
    let (station, mut to_alice, mut to_bob) = at_station(&mut f, 6);
    let cell = [f.spawn[0] as i32 + 43, 85, f.spawn[2] as i32];
    let (hub, plant) = (f.hub, tables::PLACEHOLDER_OBJECTS[1].0);
    f.host
        .place_object_for_admin(&mut f.store, Actor::server(), hub, plant, cell, 0)
        .unwrap();
    let plant = objects_in(&drain(&mut to_alice)).0[0].entity;
    drain(&mut to_bob);
    let cancelled =
        |messages: Vec<RawMessage>| names(&messages).contains(&"CancelInteractionRPC".into());
    f.host
        .world_interaction(&mut f.store, SessionId(1), station as i64, 7);
    assert!(!cancelled(drain(&mut to_alice)) && !cancelled(drain(&mut to_bob)));
    f.host
        .world_interaction(&mut f.store, SessionId(1), plant as i64, 8);
    assert!(cancelled(drain(&mut to_alice)) && cancelled(drain(&mut to_bob)));

    // Three rings of no time: all made at the first tick, each +1 to profession 1.
    let start = Instant::now();
    f.host.begin_craft(
        &mut f.store,
        SessionId(1),
        "recipe_zq_ring",
        3,
        station as i64,
        start,
    );
    f.host.think(&mut f.store, start);
    let own = drain_frames(&mut to_alice);
    assert_eq!(own.len(), 1, "the start and the end, in one frame");
    let skills = Val::List([0, 3, 0, 0, 0, 0, 0].map(Val::Int).to_vec());
    assert_eq!(
        crafting_fields(own[0].last().unwrap()),
        [
            (6, Val::Bool(false)),
            (7, Val::Int(-1)),
            (8, Val::Int(3)),
            (11, all_time(0, 1, 3, Some("recipe_zq_ring"))),
            (13, skills.clone()),
        ]
    );
    let alice = f.host.members[&SessionId(1)].account;
    f.host.leave(&mut f.store, SessionId(1));
    f.join(3, alice, 43);
    let profile = f.host.player_profile(&mut f.store, SessionId(3)).unwrap();
    let ids = OwnIds {
        entity: 43,
        embedded: Vec::new(),
    };
    let blob = f.host.entry.players().own(&profile, &ids, 7).unwrap();
    let entity = libretrv_entity::EntityView::parse(&blob).unwrap();
    assert_eq!(entity.component(0x7a).unwrap().get(0, 13), Some(skills));
}

/// A forge's interaction is left to its window, and a Ring Polisher's is cancelled.
#[test]
fn forge_left_cancels_polisher() {
    use libretrv_content::tables::upgrade_station::{
        CHAOS_FORGE, COMPOST_DECONSTRUCTOR, DECONSTRUCTOR, UPGRADE_TREE,
    };
    use libretrv_content::tables::{DeconstructBook, Station, UpgradeStation};

    for (kind, yields, cancelled) in [
        (CHAOS_FORGE, true, false),
        (DECONSTRUCTOR, true, false),
        (COMPOST_DECONSTRUCTOR, true, false),
        (DECONSTRUCTOR, false, true),
        (UPGRADE_TREE, true, true),
    ] {
        let upgrades = UpgradeStation {
            kind,
            ..UpgradeStation::default()
        };
        let station = Station {
            upgrades: Some(upgrades),
            ..Station::default()
        };
        let mut content = crafting_content(station, Vec::new());
        if !yields {
            content.deconstruct = DeconstructBook::default();
        }
        let content = Arc::new(content);
        let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, content);
        let (station, mut to_alice, mut to_bob) = at_station(&mut f, 1);
        f.host
            .world_interaction(&mut f.store, SessionId(1), station as i64, 7);
        let cancel = protocol::cancel_interaction(41, 7);
        let told = |to: &mut OutboxReader| drain(to).contains(&cancel);
        let both = (told(&mut to_alice), told(&mut to_bob));
        assert_eq!(both, (cancelled, cancelled), "{kind} {yields}");
    }
}

/// 0x7A field 11 in a delta: the all-time history's entry `at` of `len` counted `count`, its
/// recipe set when the craft `added` it.
fn all_time(at: u64, len: u64, count: i64, added: Option<&str>) -> libretrv_entity::Val {
    use libretrv_entity::{Obj, Val};
    let one = |value| Val::Elements {
        count: len,
        items: vec![(at, value)],
    };
    let mut entry = Obj::new();
    if let Some(recipe) = added {
        entry = entry.with(0, one(Val::Str(recipe.into())));
    }
    let entry = entry
        .with(1, one(Val::Int(count)))
        .with(3, one(Val::Int(count)));
    Val::Obj(entry)
}

/// A weekly recipe takes more with each craft, and its history is kept and reset on Monday.
#[test]
fn weekly_recipe_cost_rises() {
    use libretrv_content::tables::{Recipe, RecipeItem, recipe_item_type, repeat_increase_type};
    use libretrv_entity::Val;

    let row = |prefab: &str, count, op, factor| RecipeItem {
        prefab: prefab.into(),
        count,
        kind: recipe_item_type::PREFAB,
        op,
        factor,
        ..RecipeItem::default()
    };
    let weekly = Recipe {
        id: "recipe_zq_Weekly".into(),
        inputs: vec![row(ZQ_ORE, 2, repeat_increase_type::SUM, 3.0)],
        results: vec![row(ZQ_RING, 1, 0, 0.0)],
        needs_station: true,
        reset: 2,
        batch_max: 999,
        ..Recipe::default()
    };
    let mut f = crafting_fixture_with(bench(&["recipe_zq_weekly"]), vec![weekly]);
    // Wednesday 2026-11-04 12:00 UTC: the week resets on Monday the 9th at 11:00.
    const MONDAY: i64 = 1_794_222_000_000;
    let start = Instant::now();
    f.host.registry.set_wall_clock(start, 1_793_793_600_000);
    let (station, mut to_alice, _) = at_station(&mut f, 7);

    let held = |f: &Fixture| {
        let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
        (inventory.count_of(ZQ_ORE), inventory.count_of(ZQ_RING))
    };
    let craft = |f: &mut Fixture, at| {
        let (station, at) = (station as i64, start + Duration::from_millis(at));
        f.host.begin_craft(
            &mut f.store,
            SessionId(1),
            "recipe_zq_weekly",
            3,
            station,
            at,
        );
        f.host.think(&mut f.store, at);
    };
    for (n, at, ore) in [(1, 100, 5), (2, 200, 0)] {
        craft(&mut f, at);
        let own = drain_frames(&mut to_alice);
        assert_eq!(own.len(), 1, "the start and the end, in one frame");
        let week = history(2, MONDAY, &[("recipe_zq_Weekly", n)]);
        let added = (n == 1).then_some("recipe_zq_Weekly");
        assert_eq!(
            crafting_fields(own[0].last().unwrap()),
            [
                (6, Val::Bool(false)),
                (7, Val::Int(-1)),
                (8, Val::Int(1)),
                (11, all_time(0, 1, n, added)),
                (18, week),
            ]
        );
        assert_eq!(held(&f), (ore, n as u64));
    }
    craft(&mut f, 300);
    let short = protocol::clubs::club_notice("$Crafting_FailureReason_InsufficientMaterials", &[]);
    assert_eq!(drain(&mut to_alice), [short], "8 ore needed, none held");

    let alice = f.host.members[&SessionId(1)].account;
    f.host.leave(&mut f.store, SessionId(1));
    let (mut to_alice, _) = f.join(3, alice, 43);
    let profile = f.host.player_profile(&mut f.store, SessionId(3)).unwrap();
    let ids = OwnIds {
        entity: 43,
        embedded: Vec::new(),
    };
    let blob = f.host.entry.players().own(&profile, &ids, 7).unwrap();
    let entity = libretrv_entity::EntityView::parse(&blob).unwrap();
    let crafting = entity.component(0x7a).unwrap();
    let Some(Val::Obj(crafted)) = crafting.get(0, 11) else {
        panic!("0x7A field 11 at the entry");
    };
    let all_time = [crafted.get(0, 0), crafted.get(0, 1)];
    let (key, two) = (Val::Str("recipe_zq_Weekly".into()), Val::Int(2));
    let (keys, counts) = (Val::List(vec![key]), Val::List(vec![two]));
    assert_eq!(all_time, [Some(&keys), Some(&counts)]);
    let Some(Val::Obj(kept)) = crafting.get(0, 18) else {
        panic!("0x7A field 18 at the entry");
    };
    let (Val::Obj(week), Val::Obj(day)) = (
        history(2, MONDAY, &[("recipe_zq_Weekly", 2)]),
        history(1, 0, &[]),
    ) else {
        unreachable!()
    };
    assert_eq!(
        (kept.get(0, 1), kept.get(0, 0)),
        (week.get(0, 1), day.get(0, 0))
    );
    assert!(kept.get(0, 7).is_some(), "all eight entries");

    // Monday 11:00 passes: the week's history goes out renewed, empty.
    drain(&mut to_alice);
    let monday = start + Duration::from_millis(400);
    f.host.registry.set_wall_clock(monday, MONDAY);
    f.host.think(&mut f.store, monday);
    let own = drain(&mut to_alice);
    let reset = own
        .iter()
        .find(|m| update_components(m).last().is_some_and(|c| c.0 == 0x7a));
    let next_week = history(2, MONDAY + 7 * 86_400_000, &[]);
    assert_eq!(crafting_fields(reset.unwrap()), [(18, next_week)]);
}

/// A recipe item teaches its recipe, and a second of a known one stays.
#[test]
fn recipe_item_teaches_recipe() {
    let mut f = crafting_fixture(bench(&["recipe_zq_lamp"]));
    let (station, mut to_alice, _) = at_station(&mut f, 1);
    let held = |f: &Fixture, prefab| {
        let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
        inventory.count_of(prefab)
    };
    let lamp = |f: &mut Fixture, at| {
        let station = station as i64;
        f.host
            .begin_craft(&mut f.store, SessionId(1), "recipe_zq_lamp", 1, station, at);
        f.host.think(&mut f.store, at);
    };
    let start = Instant::now();
    lamp(&mut f, start);
    assert_eq!(held(&f, ZQ_RING), 0, "not known yet");
    let item = give_lesson(&mut f);
    drain(&mut to_alice);
    f.host.consume_item(&mut f.store, SessionId(1), item);
    let own = drain(&mut to_alice);
    let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
    assert_eq!(
        names(&own)[..4],
        ["ReceiveItemRPC", &update, &update, "GrantExperience"]
    );
    let reply = wire::WorldNetEvent::from_raw(&own[0]).unwrap();
    let params = net_event::parse_params(&reply.params.bytes).unwrap();
    let consumed = [
        Param::Int64(item),
        Param::text("OnConsumed"),
        Param::Int(223),
    ];
    let in_bag = Some(203);
    assert_eq!(
        (&params[..3], reply.event_constant),
        (&consumed[..], in_bag)
    );
    assert_eq!(update_components(&own[1])[0].0, 0x196, "the emptied slot");
    let collections = update_components(&own[2]).pop().unwrap().1;
    assert_eq!(known_recipes(&collections).unwrap(), ["recipe_zq_lamp"]);
    assert_eq!(held(&f, ZQ_LESSON), 0);
    lamp(&mut f, start + Duration::from_secs(1));
    assert_eq!(held(&f, ZQ_RING), 1, "known now");

    let item = give_lesson(&mut f);
    drain(&mut to_alice);
    f.host.consume_item(&mut f.store, SessionId(1), item);
    let own = drain(&mut to_alice);
    let fail = wire::RecipeUnlockFail::from_raw(&own[0]).unwrap();
    let recipe = fail.unknown_1.as_ref().map(|key| key.expose().as_str());
    assert_eq!(
        (own.len(), fail.unknown_0, recipe),
        (1, Some(false), Some("recipe_zq_lamp"))
    );
    assert_eq!(held(&f, ZQ_LESSON), 1);
}

/// A used recipe stash and a used Club Card are stored with what they pay for in one commit. With
/// no flush after the use, the store holds the recipe and no stash, and the club and no card. A
/// club whose name is taken keeps the card, in the bag and in the store.
#[test]
fn stash_commits_with_payment() {
    use libretrv_content::tables::{ClubType, ItemCatalog, ItemDef, RandomUnlock, collection_type};
    use libretrv_store::{NewClub, RECIPE_COLLECTION};

    const STASH: &str = "item/unlocker/zq_stash";
    const CARD: &str = "item/zq_clubcard";
    let content = crafting_content(bench(&[]), Vec::new());
    let stash = ItemDef {
        category: "Items".into(),
        random_unlock: Some(Box::new(RandomUnlock {
            groups: vec!["Zq Lamps".into()],
            kinds: vec![collection_type::RECIPE],
        })),
        ..ItemDef::new(STASH)
    };
    let card = ItemDef {
        category: "Items".into(),
        club_card: Some(ClubType::World),
        ..ItemDef::new(CARD)
    };
    let items: Vec<ItemDef> = content
        .items
        .items
        .iter()
        .cloned()
        .chain([stash, card])
        .collect();
    let mut content = content.with_items(ItemCatalog::from_items(items));
    content.recipes = (content.recipes.clone()).with_group("Zq Lamps", ["recipe_zq_lamp".into()]);
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let alice = f.account("Alice");
    let (_rx, _) = f.join(1, alice, 42);
    let give = |f: &mut Fixture, prefab: &str| {
        let stack = [libretrv_world::ItemStack::new(prefab, 1)];
        (f.host)
            .grant_items(&mut f.store, Actor::server(), "test", alice, &stack, "test")
            .unwrap();
        f.host.flush_all(&mut f.store).unwrap();
        let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
        let held = inventory
            .items()
            .find(|(.., slot)| slot.item.prefab == prefab);
        held.unwrap().2.item.id.0 as i64
    };
    let stored = |f: &mut Fixture, prefab: &str| {
        let rows = f.store.items().load(alice).unwrap();
        rows.iter().filter(|row| row.prefab == prefab).count()
    };

    let item = give(&mut f, STASH);
    f.host.consume_item(&mut f.store, SessionId(1), item);
    let known = f.store.profile().collection_keys(alice, RECIPE_COLLECTION);
    assert_eq!(known.unwrap(), ["recipe_zq_lamp"]);
    assert_eq!(
        stored(&mut f, STASH),
        0,
        "the stash's take went with the recipe"
    );

    let new = |name: &str| NewClub {
        name: name.into(),
        kind: 0,
        creator: alice,
        primary: true,
        position: 0,
        joined_at: 1_000,
        template: 1,
    };
    let item = give(&mut f, CARD);
    let made = f
        .host
        .create_with_club_card(&mut f.store, alice, item, &new("Zq Crew"));
    assert!(matches!(made, CardTake::Made(_)));
    assert_eq!(f.store.clubs().list().unwrap().len(), 1);
    assert_eq!(
        stored(&mut f, CARD),
        0,
        "the card's take went with the club"
    );

    let item = give(&mut f, CARD);
    let taken = f
        .host
        .create_with_club_card(&mut f.store, alice, item, &new("zq crew"));
    assert!(matches!(taken, CardTake::NameTaken));
    assert_eq!(f.store.clubs().list().unwrap().len(), 1);
    assert_eq!(stored(&mut f, CARD), 1, "a refused club keeps its card");
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(inventory.count_of(CARD), 1);
}

/// A crafted recipe, class or collectable is granted once, and one no player may own (a fish key
/// no fish prefab has) never; a real fish joins at the Loot Collector
/// (`loot_collector_fish_pays_ver1_rule_and_mastery`).
#[test]
fn crafted_unlock_granted_once() {
    use crate::world::content::SYNTHETIC_MARK;

    let recipes = [
        "recipe_zq_teach",
        "recipe_zq_mage",
        "recipe_zq_mount",
        "recipe_zq_cart",
        "recipe_zq_fish",
    ];
    let mut f = crafting_fixture(bench(&recipes));
    let (station, mut to_alice, _) = at_station(&mut f, 5);
    let alice = f.host.members[&SessionId(1)].account;
    let mount = format!("collections/mount/{SYNTHETIC_MARK}_2");
    drain(&mut to_alice);
    let start = Instant::now();
    let mut craft = |f: &mut Fixture, recipe, seconds| {
        let at = start + Duration::from_secs(seconds);
        f.host
            .begin_craft(&mut f.store, SessionId(1), recipe, 1, station as i64, at);
        f.host.think(&mut f.store, at);
        drain_frames(&mut to_alice)
    };
    let own = craft(&mut f, "recipe_zq_teach", 0);
    let collections = update_components(&own[0][0]).pop().unwrap().1;
    assert_eq!(known_recipes(&collections).unwrap(), ["recipe_zq_lamp"]);
    // What the player has already is refused, with the client's own words for it.
    let had = protocol::clubs::club_notice("$Crafting_FailureReason_CannotCollect", &[]);
    let had = [[had]];
    assert_eq!(craft(&mut f, "recipe_zq_teach", 1), had);

    let own = craft(&mut f, "recipe_zq_mage", 2);
    let wires: Vec<u64> = update_components(&own[0][0]).iter().map(|c| c.0).collect();
    assert_eq!(
        wires,
        [0x14, 0xa6],
        "the class progression, the ice mage owned, and its product in the store's"
    );
    let owned = f.store.profile().owned_classes(alice).unwrap();
    assert!(owned.iter().any(|class| class == "icemage"));
    assert_eq!(craft(&mut f, "recipe_zq_mage", 3), had);

    let own = craft(&mut f, "recipe_zq_mount", 4);
    let wires: Vec<u64> = update_components(&own[0][0]).iter().map(|c| c.0).collect();
    assert_eq!(wires, [0x1bc], "the collections, the mount earned");
    assert!(
        f.host
            .stored_collected(&mut f.store, alice)
            .holds(2, &mount)
    );
    assert_eq!(craft(&mut f, "recipe_zq_mount", 5), had);
    // A claim's collectable too.
    let own = craft(&mut f, "recipe_zq_cart", 6);
    let wires: Vec<u64> = update_components(&own[0][0]).iter().map(|c| c.0).collect();
    assert_eq!(wires, [0x1bc], "the collections, the magrider earned");
    assert_eq!(craft(&mut f, "recipe_zq_cart", 7), had);
    assert_eq!(craft(&mut f, "recipe_zq_fish", 8), had, "no such fish");
    let ore = f
        .host
        .registry
        .inventory(SessionId(1))
        .unwrap()
        .count_of(ZQ_ORE);
    assert_eq!(ore, 1, "the five refused took nothing");
}
