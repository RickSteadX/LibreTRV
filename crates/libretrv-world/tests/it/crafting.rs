//! Crafting in the registry ([`Registry::begin_craft`], `libretrv_world::crafting`): an item made
//! each time one is due, its ingredients taken then, the refusals that change nothing, a limit
//! counted until its reset, and a gearcraft's piece (`libretrv_world::gearcraft`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{
    Appearance, ApplyEffects, Category, ClassGear, Collectable, Condition, DROP_COMPONENT, Effect,
    EffectBase, EffectDetail, Equip, ItemCatalog, ItemDef, Lockbox, Param, PickupDrop, Prefab,
    Prefabs, ProfessionTier, Professions, RandomEffect, Recipe, RecipeBook, RecipeItem,
    Requirement, Requirements, Station, UnlockRule, appearance_type, collection_type, item_rarity,
    item_type, lockbox_rule, profession, recipe_item_type, slot_type,
};
use libretrv_store::Store;
use libretrv_world::crafting::PROFESSIONS;
use libretrv_world::data::{Data, LootRules, LootVault};
use libretrv_world::gearcraft::{self, Outcome, Subject, VaultRoute};
use libretrv_world::lootbox::{Karma, LootboxBook, LootboxData};
use libretrv_world::progression::Held;
use libretrv_world::stats::CRAFTING_SPEED;
use libretrv_world::{
    AllTime, CraftEnd, CraftRefusal, CraftRequest, EntityId, History, ItemData, ItemStack,
    Outgoing, PlayerSeed, Position, SessionId, WorldEvent, gear,
};

use crate::common::{Harness, content, flat_worlds, to};

const ORE: &str = "item/zq_ore";
const FLUX: &str = "item/zq_flux";
const LAMP: &str = "placeable/zq_lamp";
const DUST: &str = "item/zq_dust";
const CLUBIT: &str = "item/currency/clubit";
const CLUBIT_PINATA: &str = "item/pinata_clubit";

fn row(prefab: &str, count: i64) -> RecipeItem {
    RecipeItem {
        prefab: prefab.into(),
        count,
        kind: recipe_item_type::PREFAB,
        ..RecipeItem::default()
    }
}

/// A harness whose content has the items and two recipes: a lamp of 3 ore and a flux, a second
/// each at a station, and 2 dust of an ore, at once and anywhere.
fn harness() -> Harness {
    harness_with(Vec::new())
}

/// [`harness`] with the recipes `more` too.
fn harness_with(more: Vec<Recipe>) -> Harness {
    harness_of(more, Vec::new())
}

/// [`harness_with`] whose prefabs are `prefabs` when there are any.
fn harness_of(more: Vec<Recipe>, prefabs: Vec<Prefab>) -> Harness {
    let item = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let items = ItemCatalog::from_items(vec![
        item(ORE, "Crafting"),
        item(FLUX, "Crafting"),
        item(LAMP, "Decoration"),
        item(DUST, "Crafting"),
        item(CLUBIT, "Crafting"),
        item(CLUBIT_PINATA, "Items"),
    ]);
    let lamp = Recipe {
        id: "recipe_zq_Lamp".into(),
        inputs: vec![row(ORE, 3), row(FLUX, 1)],
        results: vec![row(LAMP, 1)],
        seconds: 1.0,
        needs_station: true,
        batch_max: 9999,
        ..Recipe::default()
    };
    let dust = Recipe {
        id: "recipe_zq_dust".into(),
        inputs: vec![row(ORE, 1)],
        results: vec![row(DUST, 2)],
        batch_max: 9999,
        ..Recipe::default()
    };
    let mut content = Arc::unwrap_or_clone(content()).with_items(items);
    if !prefabs.is_empty() {
        content = content.with_prefabs(Prefabs::from_prefabs(prefabs));
    }
    content.recipes = RecipeBook::from_recipes([lamp, dust].into_iter().chain(more));
    let content = Arc::new(content);
    let factory = flat_worlds(&content.blocks);
    Harness::with_factory(Store::open_in_memory().unwrap(), content, Box::new(factory))
}

/// The entity a test's bench is named by: none of the world's, so it holds no effects.
const BENCH: EntityId = EntityId(u64::MAX - 1);

fn bench() -> Station {
    Station {
        profession: -1,
        categories: vec![Category {
            name: "zq_lights".into(),
            recipes: vec!["recipe_zq_lamp".into()],
        }],
        ..Station::default()
    }
}

/// What `session` is told of its crafts, in order.
#[derive(Debug, PartialEq)]
enum Told {
    Started(String, u32),
    Made(u32, Option<CraftEnd>),
}

fn told(events: &[Outgoing], session: u64) -> Vec<Told> {
    to(events, session)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::CraftStarted { recipe, count, .. } => Some(Told::Started(recipe, count)),
            WorldEvent::Crafted { progress, .. } => Some(Told::Made(progress.done, progress.end)),
            _ => None,
        })
        .collect()
}

fn ms(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

#[test]
fn a_batch_makes_an_item_each_time_one_is_due_and_an_interrupt_keeps_the_rest() {
    let mut t = harness();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    // A crafting speed of 200: an item of 1 s takes half of one.
    let mut base = Data::builtin().player_base_stats();
    base[CRAFTING_SPEED] = 200.0;
    let seed = PlayerSeed::new(alice).with_base_stats(base);
    t.registry
        .join_hub(&mut t.store, SessionId(1), seed)
        .unwrap();
    t.join(2, bob);
    let stacks = [ItemStack::new(ORE, 30), ItemStack::new(FLUX, 10)];
    t.registry
        .grant_items(&mut t.store, alice, &stacks, &[])
        .unwrap();
    let standing = t.hub().player(SessionId(1)).unwrap().position;
    let (station, unlocked) = (bench(), BTreeSet::new());
    let request = CraftRequest {
        recipe: "recipe_zq_lamp",
        count: 5,
        station: Some((BENCH, standing, &station)),
        unlocked: &unlocked,
        mastery: 0,
        lacks: &|_| None,
        completed: &|_| false,
        tagged: &|_| false,
        scheduled: &|_, _| false,
        host: &|_| None,
    };
    let held = |t: &Harness, prefab| t.registry.inventory(SessionId(1)).unwrap().count_of(prefab);

    let start = Instant::now();
    assert_eq!(t.registry.begin_craft(SessionId(1), &request, start), Ok(5));
    let events = t.registry.tick(start + ms(40));
    assert_eq!(
        told(&events, 1),
        [Told::Started("recipe_zq_Lamp".into(), 5)]
    );
    assert_eq!((held(&t, ORE), held(&t, LAMP)), (30, 0));
    // One item a half second, its ore and flux taken as it is made.
    let events = t.registry.tick(start + ms(500));
    assert_eq!(told(&events, 1), [Told::Made(1, None)]);
    assert_eq!((held(&t, ORE), held(&t, FLUX), held(&t, LAMP)), (27, 9, 1));
    let events = t.registry.tick(start + ms(2490));
    assert_eq!(told(&events, 1), [Told::Made(4, None)]);
    let events = t.registry.tick(start + ms(2500));
    assert_eq!(told(&events, 1), [Told::Made(5, Some(CraftEnd::Completed))]);
    // Bob is told nothing: every slot that changed is in a container of Alice's own.
    assert!(to(&events, 2).is_empty());
    assert_eq!((held(&t, ORE), held(&t, FLUX), held(&t, LAMP)), (15, 5, 5));
    assert!(!t.registry.crafting(SessionId(1)).unwrap().is_crafting());

    // Interrupted after two items, on a clock behind the tick's: the third is not made, and the
    // rest stays.
    let again = start + ms(5000);
    assert_eq!(t.registry.begin_craft(SessionId(1), &request, again), Ok(5));
    t.registry.tick(again + ms(1000));
    let events = t.registry.interrupt_craft(SessionId(1), again + ms(900));
    assert_eq!(told(&events, 1), [Told::Made(2, Some(CraftEnd::Stopped))]);
    assert!(t.registry.tick(again + ms(3000)).is_empty());
    assert_eq!((held(&t, ORE), held(&t, FLUX), held(&t, LAMP)), (9, 3, 7));
}

#[test]
fn a_batch_of_no_time_finishes_in_one_tick_and_a_refused_one_changes_nothing() {
    // A recipe of a live event, which no world holds.
    let festive = Recipe {
        id: "recipe_zq_festive_dust".into(),
        inputs: vec![row(ORE, 1)],
        results: vec![row(DUST, 1)],
        batch_max: 9999,
        event: "zq_festival".into(),
        ..Recipe::default()
    };
    let mut t = harness_with(vec![festive]);
    let alice = t.account("Alice");
    t.join(1, alice);
    t.registry
        .grant_items(&mut t.store, alice, &[ItemStack::new(ORE, 2)], &[])
        .unwrap();
    let standing = t.hub().player(SessionId(1)).unwrap().position;
    let far = Position::new(standing.x + 30.0, standing.y, standing.z);
    let (station, unlocked) = (bench(), BTreeSet::new());
    let craft = |recipe, at: Option<Position>| CraftRequest {
        recipe,
        count: 100,
        station: at.map(|at| (BENCH, at, &station)),
        unlocked: &unlocked,
        mastery: 0,
        lacks: &|_| None,
        completed: &|_| false,
        tagged: &|_| false,
        scheduled: &|_, _| false,
        host: &|_| None,
    };
    let now = Instant::now();
    for (refused, why) in [
        (craft("recipe_zq_none", None), CraftRefusal::NotFound),
        (craft("recipe_zq_lamp", None), CraftRefusal::NotAllowed),
        (craft("recipe_zq_lamp", Some(far)), CraftRefusal::NotAllowed),
        (
            craft("recipe_zq_lamp", Some(standing)),
            CraftRefusal::InsufficientMaterials,
        ),
        (
            craft("recipe_zq_festive_dust", None),
            CraftRefusal::Unavailable,
        ),
    ] {
        assert_eq!(
            t.registry.begin_craft(SessionId(1), &refused, now),
            Err(why)
        );
    }
    assert!(t.registry.tick(now + ms(40)).is_empty());
    let inventory = t.registry.inventory(SessionId(1)).unwrap();
    assert_eq!((inventory.count_of(ORE), inventory.count_of(LAMP)), (2, 0));

    // 100 items of no time: all of them at the first tick.
    t.registry
        .grant_items(&mut t.store, alice, &[ItemStack::new(ORE, 100)], &[])
        .unwrap();
    let dust = craft("recipe_zq_dust", None);
    assert_eq!(t.registry.begin_craft(SessionId(1), &dust, now), Ok(100));
    let events = t.registry.tick(now + ms(40));
    assert_eq!(
        told(&events, 1),
        [
            Told::Started("recipe_zq_dust".into(), 100),
            Told::Made(100, Some(CraftEnd::Completed)),
        ]
    );
    let inventory = t.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(
        (inventory.count_of(ORE), inventory.count_of(DUST)),
        (2, 200)
    );
}

/// A recipe's completion effect (field 19 f0) goes on its crafter once for each item made, and
/// the items count in the all-time history (0x7A f11), a recipe first crafted at its end.
#[test]
fn a_completion_effect_goes_on_at_each_item_and_the_craft_counts_in_the_all_time_history() {
    const CHARM: &str = "effects/zq/charm";
    let stats = libretrv_content::tables::StatEffect {
        modifiers: Vec::new(),
        holder_is_source: false,
    };
    let mut charm = effect(CHARM, 0x110, EffectDetail::Stats(stats), Vec::new());
    if let Some(effect) = charm.effect.as_mut() {
        effect.base.duration = 3_600.0;
    }
    let charmed = Recipe {
        id: "recipe_zq_charmed_dust".into(),
        inputs: vec![row(ORE, 1)],
        results: vec![row(DUST, 1)],
        batch_max: 9999,
        completion: vec![CHARM.into()],
        ..Recipe::default()
    };
    let mut t = harness_of(vec![charmed], vec![charm]);
    let alice = t.account("Alice");
    t.join(1, alice);
    t.registry
        .grant_items(&mut t.store, alice, &[ItemStack::new(ORE, 5)], &[])
        .unwrap();
    let unlocked = BTreeSet::new();
    let craft = |recipe, count: u32| CraftRequest {
        recipe,
        count: count.into(),
        station: None,
        unlocked: &unlocked,
        mastery: 0,
        lacks: &|_| None,
        completed: &|_| false,
        tagged: &|_| false,
        scheduled: &|_, _| false,
        host: &|_| None,
    };
    let at = SessionId(1);
    let mut now = Instant::now();
    let mut run = |t: &mut Harness, recipe, count| {
        assert_eq!(
            t.registry.begin_craft(at, &craft(recipe, count), now),
            Ok(count)
        );
        now += ms(40);
        let events = t.registry.tick(now);
        let added = (to(&events, 1).into_iter())
            .filter(
                |event| matches!(event, WorldEvent::EffectAdded { prefab, .. } if prefab == CHARM),
            )
            .count();
        let all_time = (to(&events, 1).into_iter()).find_map(|event| match event {
            WorldEvent::Crafted { progress, .. } => progress.all_time,
            _ => None,
        });
        (added, all_time)
    };
    let entry = |at, len, count, added: Option<&str>| AllTime {
        at,
        len,
        count,
        added: added.map(str::to_owned),
    };
    let (charm_id, dust_id) = ("recipe_zq_charmed_dust", "recipe_zq_dust");
    assert_eq!(
        run(&mut t, dust_id, 1),
        (0, Some(entry(0, 1, 1, Some(dust_id))))
    );
    assert_eq!(
        run(&mut t, charm_id, 2),
        (2, Some(entry(1, 2, 2, Some(charm_id))))
    );
    assert_eq!(run(&mut t, charm_id, 1), (1, Some(entry(1, 2, 3, None))));
    let crafted = t.registry.crafting(at).unwrap().crafted().to_vec();
    let counts: Vec<_> = (crafted.iter())
        .map(|entry| (entry.recipe.as_str(), entry.count))
        .collect();
    assert_eq!(counts, [(dust_id, 1), (charm_id, 3)]);
}

/// A grand Clubit mint, its auto-use item `auto_clubit_create_02` beside the Clubit (FACT, the
/// recipe), used on grant (data/used_on_grant.yaml): never in the bag, its bag's report has each
/// to use, and each use rolls its pick (data/adventures.yaml: 1 in 20, 9 Clubit piñatas), so 100
/// made at once give piñatas in nines, some items and not most.
#[test]
fn a_grand_clubit_mint_gives_clubit_pinatas_in_nines() {
    const AUTO: &str = "item/consumable/donation/auto_clubit_create_02";
    let mint = Recipe {
        id: "recipe_zq_grand_mint".into(),
        inputs: vec![row(ORE, 1)],
        results: vec![row(CLUBIT, 1), row(AUTO, 1)],
        batch_max: 9999,
        ..Recipe::default()
    };
    let mut t = harness_with(vec![mint]);
    let mut content = libretrv_world::WorldContent::clone(t.registry.content());
    let mut items: Vec<ItemDef> = content.items.under("").cloned().collect();
    items.push(ItemDef {
        category: "Items".into(),
        used_on_grant: true,
        ..ItemDef::new(AUTO)
    });
    content = content.with_items(ItemCatalog::from_items(items));
    t.registry.set_content(Arc::new(content));
    let alice = t.account("Alice");
    t.join(1, alice);
    let ore = [ItemStack::new(ORE, 100)];
    t.registry
        .grant_items(&mut t.store, alice, &ore, &[])
        .unwrap();
    let unlocked = BTreeSet::new();
    let craft = CraftRequest {
        recipe: "recipe_zq_grand_mint",
        count: 100,
        station: None,
        unlocked: &unlocked,
        mastery: 0,
        lacks: &|_| None,
        completed: &|_| false,
        tagged: &|_| false,
        scheduled: &|_, _| false,
        host: &|_| None,
    };
    let now = Instant::now();
    assert_eq!(t.registry.begin_craft(SessionId(1), &craft, now), Ok(100));
    t.registry.take_bag_reports();
    t.registry.tick(now + ms(40));
    let reports = t.registry.take_bag_reports();
    let used: u32 = (reports.iter().flat_map(|(_, report)| &report.used))
        .filter(|stack| stack.prefab == AUTO)
        .map(|stack| stack.count)
        .sum();
    assert_eq!(used, 100);
    for _ in 0..used {
        t.registry.use_on_grant(SessionId(1), AUTO, now);
    }
    let inventory = t.registry.inventory(SessionId(1)).unwrap();
    let pinatas = inventory.count_of(CLUBIT_PINATA);
    assert_eq!(
        (inventory.count_of(CLUBIT), inventory.count_of(AUTO)),
        (100, 0)
    );
    assert!(
        pinatas > 0 && pinatas.is_multiple_of(9) && pinatas < 9 * 50,
        "{pinatas} piñatas"
    );
}

/// A recipe whose result is used on grant with a use trvd does not serve (here an effect the
/// install lacks) is refused, its materials kept; one whose use is nothing crafts.
#[test]
fn a_recipe_whose_used_on_grant_result_is_unserved_is_refused() {
    const UNSERVED: &str = "item/consumable/donation/auto_zq_unserved";
    const GONE: &str = "item/consumable/donation/auto_zq_gone";
    let recipe = |id: &str, made: &str| Recipe {
        id: id.into(),
        inputs: vec![row(ORE, 1)],
        results: vec![row(made, 1)],
        ..Recipe::default()
    };
    let recipes = vec![
        recipe("recipe_zq_unserved", UNSERVED),
        recipe("recipe_zq_gone", GONE),
    ];
    let mut t = harness_with(recipes);
    let mut content = libretrv_world::WorldContent::clone(t.registry.content());
    let mut items: Vec<ItemDef> = content.items.under("").cloned().collect();
    items.push(ItemDef {
        category: "Items".into(),
        used_on_grant: true,
        use_effects: vec!["effects/zq_not_in_the_install".into()],
        ..ItemDef::new(UNSERVED)
    });
    items.push(ItemDef {
        category: "Items".into(),
        used_on_grant: true,
        ..ItemDef::new(GONE)
    });
    content = content.with_items(ItemCatalog::from_items(items));
    t.registry.set_content(Arc::new(content));
    let alice = t.account("Alice");
    t.join(1, alice);
    t.registry
        .grant_items(&mut t.store, alice, &[ItemStack::new(ORE, 2)], &[])
        .unwrap();
    let unlocked = BTreeSet::new();
    let craft = |recipe| CraftRequest {
        recipe,
        count: 1,
        station: None,
        unlocked: &unlocked,
        mastery: 0,
        lacks: &|_| None,
        completed: &|_| false,
        tagged: &|_| false,
        scheduled: &|_, _| false,
        host: &|_| None,
    };
    let now = Instant::now();
    let refused = t
        .registry
        .begin_craft(SessionId(1), &craft("recipe_zq_unserved"), now);
    assert_eq!(refused, Err(CraftRefusal::CannotCollect));
    assert_eq!(t.registry.inventory(SessionId(1)).unwrap().count_of(ORE), 2);
    let made = t
        .registry
        .begin_craft(SessionId(1), &craft("recipe_zq_gone"), now);
    assert_eq!(made, Ok(1));
}

/// A requirement node of `kind` with its own `fields` over `children`.
fn node(kind: &str, fields: &[(u64, Param)], children: &[Requirement]) -> Requirement {
    Requirement {
        kind: kind.into(),
        fields: fields.to_vec(),
        children: children.to_vec(),
    }
}

/// The crafting histories `session` is told of, in order: those reset, and a craft's.
fn histories(events: &[Outgoing], session: u64) -> Vec<BTreeMap<i64, History>> {
    to(events, session)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::CraftingReset { histories, .. } => Some(histories),
            WorldEvent::Crafted { progress, .. } => Some(progress.histories),
            _ => None,
        })
        .collect()
}

/// A daily history (reset kind 1) that resets at `next` and counts `crafts`.
fn daily(next: i64, crafts: &[(&str, u32)]) -> BTreeMap<i64, History> {
    let crafts = crafts.iter().map(|(id, n)| ((*id).into(), *n)).collect();
    BTreeMap::from([(1, History { next, crafts })])
}

#[test]
fn a_daily_recipe_crafts_its_limit_until_eleven_utc_and_a_requirement_is_tested() {
    // At class level 1 or more and with no tag "zq_tag", once a day; one at level 30; and one
    // that needs a fish, which the host gives none of.
    let level = |low| node("classlevel", &[(0, Param::Int(low))], &[]);
    let tagged = node("tags", &[(0, Param::Texts(vec!["zq_tag".into()]))], &[]);
    let untagged = node("setnone", &[], &[tagged]);
    let once_a_day = Recipe {
        id: "recipe_zq_Daily".into(),
        inputs: vec![row(ORE, 1)],
        results: vec![row(DUST, 1)],
        requirement: Some(node("setall", &[], &[level(1), untagged])),
        reset: 1,
        limit: 1,
        batch_max: 9999,
        ..Recipe::default()
    };
    let veteran = Recipe {
        id: "recipe_zq_veteran".into(),
        requirement: Some(level(30)),
        reset: 0,
        ..once_a_day.clone()
    };
    let fish = Collectable {
        kind: collection_type::FISH,
        key: "zq_fish".into(),
    };
    let fished = [(0, Param::Collectables(vec![fish])), (1, Param::Int(1))];
    let angler = Recipe {
        id: "recipe_zq_angler".into(),
        requirement: Some(node("hascollection", &fished, &[])),
        ..veteran.clone()
    };
    let mut t = harness_with(vec![once_a_day, veteran, angler]);
    // 2026-11-01 10:59 UTC.
    const ELEVEN: i64 = 1_793_530_800_000;
    let start = Instant::now();
    t.registry.set_wall_clock(start, ELEVEN - 60_000);
    let alice = t.account("Alice");
    t.join(1, alice);
    let day = t.registry.crafting(SessionId(1)).unwrap().history(1);
    assert_eq!(day, daily(ELEVEN, &[]).get(&1), "begun at the join");
    let stacks = [ItemStack::new(ORE, 5)];
    t.registry
        .grant_items(&mut t.store, alice, &stacks, &[])
        .unwrap();
    let unlocked = BTreeSet::new();
    let craft = |recipe| CraftRequest {
        recipe,
        count: 5,
        station: None,
        unlocked: &unlocked,
        mastery: 0,
        lacks: &|_| None,
        completed: &|_| false,
        tagged: &|_| false,
        scheduled: &|_, _| false,
        host: &|_| None,
    };

    let (veteran, once) = (craft("recipe_zq_veteran"), craft("recipe_zq_daily"));
    let refused = t.registry.begin_craft(SessionId(1), &veteran, start);
    assert_eq!(refused, Err(CraftRefusal::RequirementsNotMet));
    let angler = craft("recipe_zq_angler");
    let refused = t.registry.begin_craft(SessionId(1), &angler, start);
    assert_eq!(refused, Err(CraftRefusal::RequirementsNotMet));
    assert_eq!(t.registry.begin_craft(SessionId(1), &once, start), Ok(1));
    // The first tick makes the dust and counts it.
    let events = t.registry.tick(start + ms(40));
    let counted = daily(ELEVEN, &[("recipe_zq_Daily", 1)]);
    assert_eq!(histories(&events, 1), [counted]);
    let refused = t.registry.begin_craft(SessionId(1), &once, start + ms(100));
    assert_eq!(refused, Err(CraftRefusal::LimitReached));
    assert!(t.registry.tick(start + ms(59_960)).is_empty());

    // 11:00 passes: the history is reset and told, and the recipe crafts again.
    let events = t.registry.tick(start + ms(60_040));
    assert_eq!(histories(&events, 1), [daily(ELEVEN + 86_400_000, &[])]);
    let again = start + ms(60_100);
    assert_eq!(t.registry.begin_craft(SessionId(1), &once, again), Ok(1));
    t.registry.tick(again + ms(40));
    let inventory = t.registry.inventory(SessionId(1)).unwrap();
    assert_eq!((inventory.count_of(ORE), inventory.count_of(DUST)), (3, 2));
}

/// A recipe that asks a `personalobjective`, as the tutorial's feed trough's asks
/// `golden_thread_adventureworld_harvest_feed`, crafts once the host says the player completed
/// it, and is refused before; one whose `recipe` node asks its station's tag, as the Luxion
/// benches' do, only at a station holding it.
#[test]
fn a_recipe_asking_an_objective_or_its_stations_tag_crafts_once_it_holds() {
    const STEP: &str = "golden_thread_adventureworld_harvest_feed";
    let asked = [
        (0, Param::Text(STEP.into())),
        (1, Param::Text(String::new())),
        (2, Param::Int(0)),
        (3, Param::Int(0)),
    ];
    let trough = Recipe {
        id: "recipe_zq_refill_trough".into(),
        inputs: vec![row(ORE, 1)],
        results: vec![row(DUST, 1)],
        requirement: Some(node("personalobjective", &asked, &[])),
        batch_max: 9999,
        ..Recipe::default()
    };
    // A `recipe` node with field 1 tests the station: its own tags (0xD4).
    let tags = node("tags", &[(0, Param::Texts(vec!["zq_bench".into()]))], &[]);
    let of_station = [(0, Param::Int(0)), (1, Param::Int(1))];
    let delivery = Recipe {
        id: "recipe_zq_delivery".into(),
        requirement: Some(node("recipe", &of_station, &[tags])),
        ..trough.clone()
    };
    let mut t = harness_with(vec![trough, delivery]);
    let alice = t.account("Alice");
    t.join(1, alice);
    let stacks = [ItemStack::new(ORE, 3)];
    t.registry
        .grant_items(&mut t.store, alice, &stacks, &[])
        .unwrap();
    let unlocked = BTreeSet::new();
    let (before, after) = (|_: &str| false, |id: &str| id == STEP);
    let mut craft = |completed: &dyn Fn(&str) -> bool| {
        let request = CraftRequest {
            recipe: "recipe_zq_refill_trough",
            count: 1,
            station: None,
            unlocked: &unlocked,
            mastery: 0,
            lacks: &|_| None,
            completed,
            tagged: &|_| false,
            scheduled: &|_, _| false,
            host: &|_| None,
        };
        t.registry
            .begin_craft(SessionId(1), &request, Instant::now())
    };
    assert_eq!(craft(&before), Err(CraftRefusal::RequirementsNotMet));
    assert_eq!(craft(&after), Ok(1));
    t.registry.tick(Instant::now() + ms(40));

    let standing = t.hub().player(SessionId(1)).unwrap().position;
    let tagged = Station {
        tags: vec!["zq_bench".into()],
        ..bench()
    };
    let mut craft = |station: &Station| {
        let request = CraftRequest {
            recipe: "recipe_zq_delivery",
            count: 1,
            station: Some((BENCH, standing, station)),
            unlocked: &unlocked,
            mastery: 0,
            lacks: &|_| None,
            completed: &|_| false,
            tagged: &|_| true,
            scheduled: &|_, _| false,
            host: &|_| None,
        };
        t.registry
            .begin_craft(SessionId(1), &request, Instant::now())
    };
    assert_eq!(craft(&bench()), Err(CraftRefusal::RequirementsNotMet));
    assert_eq!(craft(&tagged), Ok(1));
}

const STAFF: &str = "equipment/zq_staff";
const STAFF_BOX: &str = "item/zq_staff_box";
const CHOOSER: &str = "effects/zq/chooser";
const ENHANCER: &str = "effects/zq/enhancer";
const RADIANT_3_TO_5: [i64; 3] = [
    item_rarity::RADIANT3,
    item_rarity::RADIANT4,
    item_rarity::RADIANT5,
];
const SHADOW_3_TO_5: [i64; 3] = [
    item_rarity::SHADOW3,
    item_rarity::SHADOW4,
    item_rarity::SHADOW5,
];

/// An effect prefab at `path` of `component` and `detail`, needing `conditions`.
fn effect(path: &str, component: u64, detail: EffectDetail, conditions: Vec<Condition>) -> Prefab {
    let base = EffectBase {
        world_check: true,
        duration: f32::MIN,
        player_factor: 1.0,
        unique: false,
        immunity: Vec::new(),
        removable: false,
        factor: 1.0,
    };
    Prefab {
        path: path.into(),
        components: vec![component],
        effect: Some(Effect {
            component,
            base,
            detail,
        }),
        requirements: Some(Requirements {
            conditions,
            of_controller: false,
        }),
        ..Prefab::default()
    }
}

/// A 0x5C list of `paths`.
fn list(paths: &[&str]) -> EffectDetail {
    EffectDetail::Apply(ApplyEffects {
        effects: paths.iter().map(|path| (*path).to_owned()).collect(),
        ..ApplyEffects::default()
    })
}

/// A 0x226 pick of `entries` by weight.
fn pick(entries: impl IntoIterator<Item = (String, f32)>) -> EffectDetail {
    EffectDetail::Random(RandomEffect {
        entries: entries.into_iter().collect(),
        as_hit: true,
        field_2: true,
        unique: false,
    })
}

/// A gearcraft leaf at `path` of the ice mage's (6) `slot`, its item type named `kind`, from the
/// `table` prefix (`gearcrafting_crafted_` or `gearcrafting_vault_`), its piece of `rarity`.
fn leaf(path: &str, table: &str, (slot, kind): (&str, &str), rarity: &str) -> Prefab {
    Prefab {
        tags: vec![format!("item_lootbox_gearcrafting_vault_{slot}_{rarity}")],
        ..effect(
            path,
            DROP_COMPONENT,
            EffectDetail::Drop(PickupDrop {
                table: format!("{table}{slot}_icemage"),
                item_type: format!("LootTable_{kind}"),
                ..PickupDrop::default()
            }),
            vec![Condition::ActiveClass(vec![6])],
        )
    }
}

/// A made-up equipment piece at `path` of `kind` in `slot`.
fn equipment(path: &str, kind: i64, slot: i64) -> ItemDef {
    ItemDef {
        category: "Equipment".into(),
        name_key: format!("$prefabs_loot_{}", path.replace('/', "_")),
        item_type: kind,
        equip: Some(Equip {
            slot_type: slot,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        gear: Some(libretrv_content::tables::Gear {
            level_requirement: 0,
            upgrades: 0,
            level: 0,
            rolls: Vec::new(),
            effects: String::new(),
            bound: true,
        }),
        ..ItemDef::new(path)
    }
}

/// A made-up gearcraft's tree, as the install's (`libretrv_world::gearcraft`): a chooser that needs
/// no `gearcrafting_enhancer` tag, a band from power rank 1,200, a pick of three Radiant staff
/// leaves at 100, 10 and 1, and an enhancer twin that needs the tag, with one Shadow5 leaf. Every
/// leaf is the ice mage's (6) and a crafted one.
fn gearcraft_tree() -> Vec<Prefab> {
    let staff = ("weapon_staff", "Weapon_Staff");
    let leaf = |rarity: &str| {
        let path = format!("effects/zq/{rarity}");
        leaf(&path, "gearcrafting_crafted_", staff, rarity)
    };
    let entries = (3..=5).zip([100.0, 10.0, 1.0]);
    let pick = pick(entries.map(|(n, w)| (format!("effects/zq/radiant_{n}"), w)));
    let (low, high, mode) = (1200, 0, 0);
    let enhancer = Condition::Tags(vec!["gearcrafting_enhancer".into()]);
    let plain = vec![Condition::SetNone(vec![enhancer.clone()])];
    vec![
        effect(CHOOSER, 0x5C, list(&["effects/zq/band"]), plain),
        effect(
            "effects/zq/band",
            0x5C,
            list(&["effects/zq/pick"]),
            vec![Condition::PowerRank { low, high, mode }],
        ),
        effect("effects/zq/pick", 0x226, pick, Vec::new()),
        leaf("radiant_3"),
        leaf("radiant_4"),
        leaf("radiant_5"),
        effect(
            ENHANCER,
            0x5C,
            list(&["effects/zq/shadow_5"]),
            vec![enhancer],
        ),
        leaf("shadow_5"),
    ]
}

#[test]
fn a_gearcraft_gives_the_staff_its_tree_rolls_by_power_rank_class_and_tags_in_place_of_its_box() {
    let base = content();
    let icemage = base.classes.by_key("icemage").unwrap().id;
    let wears = ClassGear {
        item_types: vec![item_type::WEAPON_STAFF],
        ..ClassGear::default()
    };
    let staff = equipment(STAFF, item_type::WEAPON_STAFF, slot_type::WEAPON);
    let stacked = |path, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let items = vec![staff, stacked(STAFF_BOX, "Items"), stacked(ORE, "Crafting")];
    let recipe = Recipe {
        id: "recipe_zq_gearcraft_staff".into(),
        inputs: vec![row(ORE, 1)],
        results: vec![row(STAFF_BOX, 1)],
        batch_max: 1,
        completion: vec![CHOOSER.into(), ENHANCER.into()],
        ..Recipe::default()
    };
    let style = |blueprint: &str| Appearance {
        blueprint: blueprint.into(),
        name_key: "$zq_staff_style".into(),
        description_key: String::new(),
        appearance_type: appearance_type::WEAPON_STAFF,
        tags: Vec::new(),
        prefab: String::new(),
    };
    let styles = vec![style("zq_staff_a.blueprint"), style("zq_staff_b.blueprint")];
    let mut content = Arc::unwrap_or_clone(base)
        .with_items(ItemCatalog::from_items(items))
        .with_class_gear(BTreeMap::from([("icemage".into(), wears.clone())]))
        .with_prefabs(Prefabs::from_prefabs(gearcraft_tree()));
    content.recipes = RecipeBook::from_recipes([recipe.clone()]);
    let crafted = BTreeMap::from([("GearcraftingMagic".into(), styles.clone())]);
    content.style_groups = BTreeMap::from([(item_type::WEAPON_STAFF, crafted)]);
    let content = Arc::new(content);
    let factory = flat_worlds(&content.blocks);
    let store = Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    t.registry.set_class_blocks(BTreeMap::from([(icemage, 6)]));
    let stars = Data::builtin().loot().gear.crafted_stars;

    // An ice mage at a base power rank of 2,000 and one at 100, each with an ore.
    let (unlocked, start) = (BTreeSet::new(), Instant::now());
    let craft = CraftRequest {
        recipe: "recipe_zq_gearcraft_staff",
        count: 1,
        station: None,
        unlocked: &unlocked,
        mastery: 0,
        lacks: &|_| None,
        completed: &|_| false,
        tagged: &|_| false,
        scheduled: &|_, _| false,
        host: &|_| None,
    };
    for (session, rank) in [(1, 2000), (2, 100)] {
        let (account, at) = (t.account(&format!("Mage{session}")), SessionId(session));
        let seed = PlayerSeed::new(account).with_base_power_rank(rank);
        t.registry.join_hub(&mut t.store, at, seed).unwrap();
        t.registry.switch_class(&mut t.store, at, icemage).unwrap();
        let ore = [ItemStack::new(ORE, 1)];
        t.registry
            .grant_items(&mut t.store, account, &ore, &[])
            .unwrap();
        assert_eq!(t.registry.begin_craft(at, &craft, start), Ok(1));
    }
    t.registry.tick(start + ms(40));
    let held = |session, prefab| {
        t.registry
            .inventory(SessionId(session))
            .unwrap()
            .count_of(prefab)
    };

    // At 2,000: one staff in place of the box, a Radiant 3, 4 or 5 at the crafted stars, with a
    // style of the staff pool, which the ice mage wears.
    assert_eq!((held(1, STAFF), held(1, STAFF_BOX)), (1, 0));
    let inventory = t.registry.inventory(SessionId(1)).unwrap();
    let (.., made) = inventory
        .items()
        .find(|(.., slot)| slot.item.prefab == STAFF)
        .unwrap();
    let ItemData::Gear(piece) = &made.item.data else {
        panic!("no rolled staff: {made:?}");
    };
    assert!(RADIANT_3_TO_5.contains(&piece.rarity), "{}", piece.rarity);
    assert_eq!(piece.level, stars);
    assert!(styles.contains(piece.look.as_ref().unwrap()));
    let def = content.items.get(STAFF).unwrap();
    assert!(gear::check(def, &made.item.data, Some(&wears), 6, u32::MAX).is_ok());
    // At 100 no band holds: the box, as any recipe's result.
    assert_eq!((held(2, STAFF), held(2, STAFF_BOX)), (0, 1));

    // The enhancer twin gives nothing without its tag; with it, its own leaf and not the plain
    // chooser's.
    let mut mage = Subject {
        class: 6,
        power_rank: 2000,
        professions: [0; PROFESSIONS],
        tags: BTreeSet::new(),
    };
    for seed in 0..20 {
        let plain = gearcraft::resolve(&recipe.completion, &mage, &content, seed);
        let [Outcome::Piece { rarity, .. }] = plain[..] else {
            panic!("not one piece: {plain:?}");
        };
        assert!(RADIANT_3_TO_5.contains(&rarity));
    }
    mage.tags.insert("gearcrafting_enhancer".into());
    let shadow = Outcome::Piece {
        item_type: item_type::WEAPON_STAFF,
        rarity: item_rarity::SHADOW5,
        stars,
    };
    let enhanced = gearcraft::resolve(&recipe.completion, &mage, &content, 0);
    assert_eq!(enhanced, [shadow]);
}

/// The install's Radiant hat gearcraft at power rank 2,000 and Brightforge gives an ice mage a
/// Radiant 3, 4 or 5 hat at the crafted stars, and a made hat one of the Gearcrafting styles.
#[test]
fn the_installs_radiant_hat_gearcraft_gives_a_radiant_3_to_5_hat() {
    let Some(root) = crate::common::install_root() else {
        return;
    };
    let install = libretrv_content::Install::open(root).unwrap();
    let content = libretrv_world::WorldContent::from_install(&install, "en").unwrap();
    let recipe = content
        .recipes
        .get("recipe_gearcrafting_hat_radiant")
        .unwrap();
    let mut mage = Subject {
        class: 6,
        power_rank: 2000,
        professions: [0; PROFESSIONS],
        tags: BTreeSet::new(),
    };
    // Brightforge, the fourth Gearcrafting tier.
    mage.professions[usize::try_from(profession::GEARCRAFTING).unwrap()] = 4;
    let stars = Data::builtin().loot().gear.crafted_stars;
    for seed in 0..20 {
        let outcomes = gearcraft::resolve(&recipe.completion, &mage, &content, seed);
        let pieces: Vec<&Outcome> = (outcomes.iter())
            .filter(|outcome| matches!(outcome, Outcome::Piece { .. }))
            .collect();
        let [
            &Outcome::Piece {
                item_type: item_type::HAT,
                rarity,
                stars: made,
            },
        ] = pieces[..]
        else {
            panic!("not one hat: {outcomes:?}");
        };
        assert!(
            RADIANT_3_TO_5.contains(&rarity) && made == stars,
            "{outcomes:?}"
        );
    }
    let hat = content.pick_piece(Some(item_type::HAT), 1).unwrap();
    let crafted = libretrv_world::drops::LookFrom::Crafted;
    let rarity = (item_rarity::RADIANT3, stars);
    let made = libretrv_world::drops::piece(&content, hat, rarity, crafted, 1).unwrap();
    let ItemData::Gear(piece) = made.data else {
        panic!("no rolled hat");
    };
    let look = piece.look.unwrap();
    assert!(
        look.blueprint.starts_with("2024/equipment/crafted_hat_"),
        "{look:?}"
    );
}

const VAULT: &str = "item/lootbox/zq_vault";

/// The ice mage's vault slots: each piece's path, item type, slot type and leaf names.
const VAULT_SLOTS: [(&str, i64, i64, (&str, &str)); 3] = [
    (
        "equipment/zq_hat",
        item_type::HAT,
        slot_type::HAT,
        ("hat", "Hat"),
    ),
    (
        "equipment/zq_face",
        item_type::FACE,
        slot_type::FACE,
        ("face", "Face"),
    ),
    (
        STAFF,
        item_type::WEAPON_STAFF,
        slot_type::WEAPON,
        ("weapon_staff", "Weapon_Staff"),
    ),
];

/// A made-up vault splitter for each of the ice mage's slots, as the install's
/// (`libretrv_world::gearcraft`): choosers that each pass at one Gearcrafting tier, Novice (1) Epic
/// from power rank 100, Shadeweaver (3) Shadow 3 to 5 from 700 and Brightforge (4) Radiant 3 to 5
/// from 1,850, each leaf the ice mage's and a vault one.
fn vault_trees() -> Vec<Prefab> {
    let mut trees = Vec::new();
    for (_, _, _, (slot, kind)) in VAULT_SLOTS {
        let at = |name: &str| format!("effects/zq/vault/{slot}/{name}");
        let chooser = |word: &str| at(&format!("{word}_chooser"));
        let choosers = [
            (1.0, 100, "epic"),
            (3.0, 700, "shadow"),
            (4.0, 1850, "radiant"),
        ];
        let paths = choosers.map(|(_, _, word)| chooser(word));
        let splitter = format!("effects/gearcrafting/vault/{slot}_chooser_splitter");
        let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
        trees.push(effect(&splitter, 0x5C, list(&paths), Vec::new()));
        for (tier, low, word) in choosers {
            let rarities = if word == "epic" {
                vec![("epic".to_owned(), 1.0)]
            } else {
                (3..=5)
                    .zip([100.0, 10.0, 1.0])
                    .map(|(n, w)| (format!("{word}_{n}"), w))
                    .collect()
            };
            let gearcrafting = Condition::Profession {
                profession: profession::GEARCRAFTING,
                low: tier,
                high: tier,
                mode: 2,
            };
            let (high, mode) = (0, 0);
            let band = Condition::PowerRank { low, high, mode };
            let entries = rarities.iter().map(|(rarity, w)| (at(rarity), *w));
            trees.push(effect(
                &chooser(word),
                0x226,
                pick(entries),
                vec![gearcrafting, band],
            ));
            for (rarity, _) in &rarities {
                trees.push(leaf(
                    &at(rarity),
                    "gearcrafting_vault_",
                    (slot, kind),
                    rarity,
                ));
            }
        }
    }
    trees
}

/// The Block Elements of the vault's common draw (data/lootboxes.yaml), its uncommon's too.
const BLOCK_ELEMENT: &str = "item/crafting/gearcrafting/block_element";

/// The Vault data/loot_tags.yaml's Gearcrafting leaves give.
const GEARCRAFTERS_VAULT: &str = "item/lootbox/gearcrafting";

/// A made-up `progression/vault_bonus`, as the install's: three leaves, each needing its
/// Vaunted Vaulter upgrade's tag and dropping its own loot tag.
fn vault_bonus_tree() -> Vec<Prefab> {
    let leaf = |n: usize| format!("effects/zq/vault_bonus_prog_{n}");
    let leaves: Vec<String> = (1..=3).map(leaf).collect();
    let paths: Vec<&str> = leaves.iter().map(String::as_str).collect();
    let root = effect(gearcraft::VAULT_BONUS, 0x5C, list(&paths), Vec::new());
    let drops = (1..=3).map(|n| {
        let held = Condition::Tags(vec![format!("gearcrafting_lootbox_lootbox_{n}")]);
        let drop = EffectDetail::Drop(PickupDrop::default());
        Prefab {
            tags: vec![format!("gearcrafting_lootbox_lootbox_prog_0{n}")],
            ..effect(&leaf(n), DROP_COMPONENT, drop, vec![held])
        }
    });
    [root].into_iter().chain(drops).collect()
}

/// What an ice mage at a base power rank of 2,000 and Gearcrafting `skill` gets from a
/// Gearcrafter's Vault whose dice land on the rare tier, its world's vault `route`: the piece's
/// rarity and stars and whether the mage wears it, if it got one; the vaults left; the Block
/// Elements it got.
fn vault_open(route: VaultRoute, skill: u32) -> (Option<(i64, i64, bool)>, u64, u64) {
    let (piece, left, elements, _) = vault_open_holding(route, skill, &[]);
    (piece, left, elements)
}

/// [`vault_open`] by an opener whose upgrades grant `held` tags, and the Gearcrafter's Vaults it
/// got.
fn vault_open_holding(
    route: VaultRoute,
    skill: u32,
    held: &[&str],
) -> (Option<(i64, i64, bool)>, u64, u64, u64) {
    let base = content();
    let icemage = base.classes.by_key("icemage").unwrap().id;
    let wears = ClassGear {
        item_types: vec![item_type::WEAPON_STAFF],
        ..ClassGear::default()
    };
    // Its only rule reaches the rare tier alone, whose table is data/lootboxes.yaml's.
    let free = UnlockRule {
        kind: lockbox_rule::FREE,
        tiers: (2, 2),
        costs: Vec::new(),
        step: 0,
        patron: 0,
    };
    let tiers = ["common", "uncommon", "rare"].map(|tier| format!("lockbox_gearcrafting_{tier}"));
    let vault = ItemDef {
        category: "Items".into(),
        lockbox: Some(Lockbox {
            rules: vec![free],
            tiers,
        }),
        ..ItemDef::new(VAULT)
    };
    let pieces = VAULT_SLOTS.map(|(path, kind, slot, _)| equipment(path, kind, slot));
    let element = ItemDef {
        category: "Crafting".into(),
        stackable: true,
        ..ItemDef::new(BLOCK_ELEMENT)
    };
    let bonus = ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(GEARCRAFTERS_VAULT)
    };
    let items = pieces.into_iter().chain([vault, element, bonus]).collect();
    let items = ItemCatalog::from_items(items);
    let book = LootboxBook::load(&items, &base.gem_tiers, LootboxData::builtin());
    let data = Data::builtin();
    let loot = LootRules {
        vault: LootVault { route },
        ..data.loot().clone()
    };
    // Gearcrafting's tiers at 0, 50, 100, 150 and 200 (FACT, the install's).
    let tier = |skill| ProfessionTier {
        skill,
        ..ProfessionTier::default()
    };
    let mut professions = vec![Vec::new(); PROFESSIONS];
    professions[usize::try_from(profession::GEARCRAFTING).unwrap()] =
        [0, 50, 100, 150, 200].map(tier).to_vec();
    let mut content = Arc::unwrap_or_clone(base)
        .with_items(items)
        .with_class_gear(BTreeMap::from([("icemage".into(), wears.clone())]))
        .with_prefabs(Prefabs::from_prefabs(
            vault_trees().into_iter().chain(vault_bonus_tree()),
        ))
        .with_lootboxes(book);
    content.data = Arc::new(data.as_ref().clone().with_loot(loot).unwrap());
    content.professions = Professions::from_tiers(professions);
    let content = Arc::new(content);
    let factory = flat_worlds(&content.blocks);
    let store = Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    t.registry.set_class_blocks(BTreeMap::from([(icemage, 6)]));
    let (account, at) = (t.account("Mage"), SessionId(1));
    let seed = PlayerSeed::new(account).with_base_power_rank(2000);
    t.registry.join_hub(&mut t.store, at, seed).unwrap();
    t.registry.switch_class(&mut t.store, at, icemage).unwrap();
    let crafting = t.registry.crafting_mut(at).unwrap();
    assert!(crafting.set_skill(profession::GEARCRAFTING, skill));
    let tags = held.iter().map(|tag| (*tag).to_owned()).collect();
    t.registry.hold(
        at,
        Held {
            tags,
            ..Held::default()
        },
    );
    let box_ = [ItemStack::new(VAULT, 1)];
    t.registry
        .grant_items(&mut t.store, account, &box_, &[])
        .unwrap();
    let inventory = t.registry.inventory(at).unwrap();
    let (bag, _, slot) = inventory
        .items()
        .find(|(.., slot)| slot.item.prefab == VAULT)
        .unwrap();
    let item = i64::try_from(slot.item.id.0).unwrap();
    let karma = &mut Karma::new();
    let events = t
        .registry
        .open_box(at, item, bag.index(), lockbox_rule::FREE, (karma, false), 7);
    assert!(
        events
            .unwrap()
            .iter()
            .any(|out| matches!(out.event, WorldEvent::LockboxOpened { .. }))
    );
    let inventory = t.registry.inventory(at).unwrap();
    let mut made = inventory
        .items()
        .filter(|(.., slot)| slot.item.prefab.starts_with("equipment/"));
    let piece = made.next().map(|(.., made)| {
        let ItemData::Gear(piece) = &made.item.data else {
            panic!("no rolled piece: {made:?}");
        };
        let def = content.items.get(&made.item.prefab).unwrap();
        let worn = gear::check(def, &made.item.data, Some(&wears), 6, u32::MAX).is_ok();
        (piece.rarity, piece.level, worn)
    });
    let left = inventory.count_of(VAULT);
    let bonus = inventory.count_of(GEARCRAFTERS_VAULT);
    (piece, left, inventory.count_of(BLOCK_ELEMENT), bonus)
}

/// The Gearcrafter's Vault's Lucky! piece follows the opener's Gearcrafting tier and power rank
/// through loot.yaml's route: official, Brightforge at 2,000 gives a Radiant 3 to 5 hat, face or
/// staff at the vault stars; souls caps the same opener at Shadow 3 to 5; Novice gives Epic. A
/// tier no chooser passes gets no piece, and the open gives the uncommon's draw instead.
#[test]
fn a_gearcrafters_vaults_lucky_piece_follows_gearcrafting_and_power_rank_through_its_route() {
    let stars = Data::builtin().loot().gear.vault_stars;
    let cases: [(VaultRoute, u32, &[i64]); 3] = [
        (VaultRoute::Official, 150, &RADIANT_3_TO_5),
        (VaultRoute::Souls, 150, &SHADOW_3_TO_5),
        (VaultRoute::Official, 0, &[item_rarity::EPIC]),
    ];
    for (route, skill, rarities) in cases {
        let (piece, left, _) = vault_open(route, skill);
        let (rarity, level, worn) = piece.expect("a piece");
        assert!(rarities.contains(&rarity), "{route:?} at {skill}: {rarity}");
        assert_eq!(
            (level, worn, left),
            (stars, true, 0),
            "{route:?} at {skill}"
        );
    }
    // Gearcrafting 50 is the second tier, which the made-up trees skip.
    let (piece, left, elements) = vault_open(VaultRoute::Official, 50);
    assert_eq!((piece, left), (None, 0));
    assert!((3..=5).contains(&elements), "{elements} Block Elements");
    // Vaunted Vaulter I and III held (the made-up leaves test each tag alone): a Lucky! piece
    // brings 1 + 2 Vaults (loot_tags.yaml); no Lucky! piece, none.
    let held = [
        "gearcrafting_lootbox_lootbox_1",
        "gearcrafting_lootbox_lootbox_3",
    ];
    let (piece, .., bonus) = vault_open_holding(VaultRoute::Official, 150, &held);
    assert_eq!((piece.is_some(), bonus), (true, 3));
    let (piece, .., bonus) = vault_open_holding(VaultRoute::Official, 50, &held);
    assert_eq!((piece, bonus), (None, 0));
}

/// The Shadowy Market, the Shadow Tower lobby's soul vendor (FACT, the lobby kit's records).
pub const SHADOWY_MARKET: &str = "placeable/vendor/shadowshard_01_interactive";

/// The two routes on the install: an ice mage at power rank 2,000 and Brightforge gets a Radiant
/// 3 to 5 piece from the vault's hat splitter, a Shadow 3 to 5 one through route B's cap. Route
/// B's only Radiant source is then the Shadowy Market in the Shadow Tower lobby: it lists both
/// soul trades with no unlock (field 5 0, FACT), and a craft there turns 8 Penta-Forged Shadow
/// Souls into a Forged Radiant Soul and 8 of those into a Forged Stellar Soul.
#[test]
fn the_installs_vault_caps_at_shadow_on_route_b_and_its_shadowy_market_trades_up_souls() {
    let Some(root) = crate::common::install_root() else {
        return;
    };
    let install = libretrv_content::Install::open(root).unwrap();
    let content = Arc::new(libretrv_world::WorldContent::from_install(&install, "en").unwrap());
    // The Pureforged Hat's use runs that splitter, the crafted Radiant hat's box its recipe's
    // three roots.
    let pureforged = "item/consumable/gearcrafting/vault/hat";
    let hat = gearcraft::item_roots(&content.recipes, &content.items, pureforged);
    let hat = hat.unwrap();
    assert_eq!(hat, ["effects/gearcrafting/vault/hat_chooser_splitter"]);
    let crafted = "item/consumable/gearcrafting/crafted/hat_radiant";
    let recipe = content
        .recipes
        .get("recipe_gearcrafting_hat_radiant")
        .unwrap();
    let roots = gearcraft::item_roots(&content.recipes, &content.items, crafted);
    assert_eq!(roots.as_ref(), Some(&recipe.completion));
    for (route, rarities) in [
        (VaultRoute::Official, RADIANT_3_TO_5),
        (VaultRoute::Souls, SHADOW_3_TO_5),
    ] {
        let mut mage = Subject {
            class: 6,
            power_rank: 2000,
            professions: [0; PROFESSIONS],
            tags: BTreeSet::new(),
        };
        // Brightforge, the fourth Gearcrafting tier, as the route reads it.
        let gearcrafting = usize::try_from(profession::GEARCRAFTING).unwrap();
        mage.professions[gearcrafting] = route.gearcrafting_tier(4);
        for seed in 0..20 {
            let outcomes = gearcraft::resolve(&hat, &mage, &content, seed);
            let [Outcome::Piece { rarity, .. }] = outcomes[..] else {
                panic!("not one piece: {outcomes:?}");
            };
            assert!(rarities.contains(&rarity), "{route:?}: {rarity}");
        }
    }
    let market = content.stations.get(SHADOWY_MARKET).unwrap().clone();
    // Each trade, what it takes, and how many to give: the second takes the first's soul too.
    let trades = [
        (
            "recipe_item_forge_radiant_01",
            "item/crafting/forge_shadow_05",
            8,
        ),
        (
            "recipe_item_forge_stellar_01",
            "item/crafting/forge_radiant_01",
            7,
        ),
    ];
    let factory = flat_worlds(&content.blocks);
    let store = Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let account = t.account("Trader");
    t.join(1, account);
    let standing = t.hub().player(SessionId(1)).unwrap().position;
    let unlocked = BTreeSet::new();
    let mut now = Instant::now();
    for (id, from, given) in trades {
        let recipe = content.recipes.get(id).unwrap();
        assert!(market.lists(id) && !recipe.needs_unlock, "{id}");
        let souls = [ItemStack::new(from, given)];
        t.registry
            .grant_items(&mut t.store, account, &souls, &[])
            .unwrap();
        let request = CraftRequest {
            recipe: id,
            count: 1,
            station: Some((BENCH, standing, &market)),
            unlocked: &unlocked,
            mastery: 0,
            lacks: &|_| None,
            completed: &|_| false,
            tagged: &|_| false,
            scheduled: &|_, _| false,
            host: &|_| None,
        };
        assert_eq!(
            t.registry.begin_craft(SessionId(1), &request, now),
            Ok(1),
            "{id}"
        );
        t.registry.tick(now + ms(40));
        now += Duration::from_secs(600);
        t.registry.tick(now);
        let inventory = t.registry.inventory(SessionId(1)).unwrap();
        let made = &recipe.results[0].prefab;
        assert_eq!(
            (inventory.count_of(from), inventory.count_of(made)),
            (0, 1),
            "{id}"
        );
    }
}

/// The Gearcrafting Enhancer used from the bag puts on its effect, as the install's: bare, unique,
/// 180 s, with the tag `gearcrafting_enhancer`; a gearcraft made then rolls the enhancer twin's
/// Shadow5 staff in place of the plain chooser's Radiant one.
#[test]
fn the_enhancer_puts_the_gearcraft_tag_on() {
    const ITEM: &str = "item/consumable/zq_gearcrafting_enhancer";
    const TAGGED: &str = "effects/zq/gearcrafting_enhancer";
    let base = content();
    let icemage = base.classes.by_key("icemage").unwrap().id;
    let wears = ClassGear {
        item_types: vec![item_type::WEAPON_STAFF],
        ..ClassGear::default()
    };
    let stacked = |path, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let enhancer = ItemDef {
        spawns: vec![TAGGED.into()],
        ..stacked(ITEM, "Items")
    };
    let staff = equipment(STAFF, item_type::WEAPON_STAFF, slot_type::WEAPON);
    let items = vec![
        staff,
        stacked(STAFF_BOX, "Items"),
        stacked(ORE, "Crafting"),
        enhancer,
    ];
    let mut tagged = effect(TAGGED, 0x1D2, EffectDetail::Bare, Vec::new());
    tagged.tags = vec!["gearcrafting_enhancer".into()];
    if let Some(effect) = tagged.effect.as_mut() {
        effect.base.duration = 180.0;
        effect.base.unique = true;
    }
    let recipe = Recipe {
        id: "recipe_zq_gearcraft_staff".into(),
        inputs: vec![row(ORE, 1)],
        results: vec![row(STAFF_BOX, 1)],
        batch_max: 1,
        completion: vec![CHOOSER.into(), ENHANCER.into()],
        ..Recipe::default()
    };
    let tree = gearcraft_tree().into_iter().chain([tagged]);
    let mut content = Arc::unwrap_or_clone(base)
        .with_items(ItemCatalog::from_items(items))
        .with_class_gear(BTreeMap::from([("icemage".into(), wears)]))
        .with_prefabs(Prefabs::from_prefabs(tree));
    content.recipes = RecipeBook::from_recipes([recipe]);
    let content = Arc::new(content);
    let factory = flat_worlds(&content.blocks);
    let store = Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, content, Box::new(factory));
    t.registry.set_class_blocks(BTreeMap::from([(icemage, 6)]));

    let (account, at, start) = (t.account("Mage"), SessionId(1), Instant::now());
    let seed = PlayerSeed::new(account).with_base_power_rank(2000);
    t.registry.join_hub(&mut t.store, at, seed).unwrap();
    t.registry.switch_class(&mut t.store, at, icemage).unwrap();
    let given = [ItemStack::new(ORE, 1), ItemStack::new(ITEM, 1)];
    t.registry
        .grant_items(&mut t.store, account, &given, &[])
        .unwrap();
    let inventory = t.registry.inventory(at).unwrap();
    let (.., slot) = inventory
        .items()
        .find(|(.., slot)| slot.item.prefab == ITEM)
        .unwrap();
    let item = i64::try_from(slot.item.id.0).unwrap();
    assert_eq!(t.registry.boost_of(at, item).as_deref(), Some(TAGGED));
    t.registry.use_boost(at, item, start).unwrap();

    let unlocked = BTreeSet::new();
    let craft = CraftRequest {
        recipe: "recipe_zq_gearcraft_staff",
        count: 1,
        station: None,
        unlocked: &unlocked,
        mastery: 0,
        lacks: &|_| None,
        completed: &|_| false,
        tagged: &|_| false,
        scheduled: &|_, _| false,
        host: &|_| None,
    };
    assert_eq!(t.registry.begin_craft(at, &craft, start), Ok(1));
    t.registry.tick(start + ms(40));
    let inventory = t.registry.inventory(at).unwrap();
    assert_eq!(inventory.count_of(ITEM), 0);
    let (.., made) = inventory
        .items()
        .find(|(.., slot)| slot.item.prefab == STAFF)
        .unwrap();
    let ItemData::Gear(piece) = &made.item.data else {
        panic!("no rolled staff: {made:?}");
    };
    assert_eq!(piece.rarity, item_rarity::SHADOW5);
}

/// The Adventurine Boost used from the bag (the T slot uses the same item): a boost, its unique
/// hour of AdventurineGainBoost +50 put on its player, one taken; a mysticism potion with the same
/// kind of effect stays a potion.
#[test]
fn the_adventurine_boost_raises_the_adventurine_gain() {
    use libretrv_content::tables::{Modifier, StatEffect};
    const ITEM: &str = "item/consumable/zq_adventurine_50";
    const BOOST: &str = "effects/zq/effect_adventurine_50";
    const POTION: &str = "item/consumable/mysticism/potion/zq_luck";
    const ADVENTURINE_GAIN: usize = 34;
    let stats = StatEffect {
        modifiers: vec![Modifier {
            stat: ADVENTURINE_GAIN as i64,
            op: 1,
            amount: 50.0,
            label: "adventurine_boost_50".into(),
            flags: 51,
            depth_factor: 0.0,
            depth_mode: 0,
            added: 0.0,
        }],
        holder_is_source: false,
    };
    let mut boost = effect(BOOST, 0x110, EffectDetail::Stats(stats), Vec::new());
    if let Some(effect) = boost.effect.as_mut() {
        (effect.base.duration, effect.base.unique) = (3_600.0, true);
    }
    let stacked = |path: &str, tags: Vec<String>| ItemDef {
        category: "Items".into(),
        stackable: true,
        spawns: vec![BOOST.into()],
        tags,
        ..ItemDef::new(path)
    };
    let items = vec![
        stacked(ITEM, Vec::new()),
        stacked(POTION, vec![libretrv_world::boosts::POTION_TAG.into()]),
    ];
    let content = Arc::unwrap_or_clone(content())
        .with_items(ItemCatalog::from_items(items))
        .with_prefabs(Prefabs::from_prefabs([boost]));
    let content = Arc::new(content);
    let factory = flat_worlds(&content.blocks);
    let mut t = Harness::with_factory(Store::open_in_memory().unwrap(), content, Box::new(factory));
    let (account, at, start) = (t.account("Seeker"), SessionId(1), Instant::now());
    t.registry
        .join_hub(&mut t.store, at, PlayerSeed::new(account))
        .unwrap();
    let given = [ItemStack::new(ITEM, 2), ItemStack::new(POTION, 1)];
    t.registry
        .grant_items(&mut t.store, account, &given, &[])
        .unwrap();
    let held = |t: &Harness, path: &str| {
        let inventory = t.registry.inventory(at).unwrap();
        let (.., slot) = (inventory.items())
            .find(|(.., slot)| slot.item.prefab == path)
            .unwrap();
        i64::try_from(slot.item.id.0).unwrap()
    };
    let (item, potion) = (held(&t, ITEM), held(&t, POTION));
    assert_eq!(t.registry.boost_of(at, potion), None);
    assert!(t.registry.potion_of(at, potion));
    assert_eq!(t.registry.boost_of(at, item).as_deref(), Some(BOOST));

    let gain = |t: &Harness| t.registry.stats(at).unwrap().value(ADVENTURINE_GAIN);
    let before = gain(&t);
    t.registry.use_boost(at, item, start).unwrap();
    assert_eq!(gain(&t), before + 50.0);
    assert_eq!(t.registry.inventory(at).unwrap().count_of(ITEM), 1);
    // A second while the first runs is refused, as the unique effect's: kept, and answered
    // `OnBlocked (true, "")`.
    let again = t.registry.use_boost(at, item, start).unwrap();
    let blocked = |out: &libretrv_world::Outgoing| matches!(&out.event, WorldEvent::ConsumableBlocked { applied: true, reason, .. } if reason.is_empty());
    assert!(again.iter().any(blocked));
    assert_eq!(t.registry.inventory(at).unwrap().count_of(ITEM), 1);
}

/// A mysticism potion drunk from the bag: one of the stack taken and its use's effect put on its
/// player, cast by itself; an item not tagged a potion is none. Its recipe's completion, the
/// crafting payout as in the install, does not make it a gearcraft item, which the bag would
/// answer `OnBlocked` (the real client's "You cannot use this item at this time").
#[test]
fn a_mysticism_potion_drunk_from_the_bag_puts_its_effect_on() {
    const POTION: &str = "item/consumable/mysticism/potion/zq_brew";
    const BREW: &str = "effects/mysticism/potion/zq_brew_apply";
    let potion = ItemDef {
        category: "Items".into(),
        stackable: true,
        tags: vec![libretrv_world::boosts::POTION_TAG.into()],
        spawns: vec![BREW.into()],
        ..ItemDef::new(POTION)
    };
    assert!(!libretrv_world::boosts::potion(&ItemDef::new(POTION)));
    // A 4-hour stat effect, as a potion's own.
    let stats = libretrv_content::tables::StatEffect {
        modifiers: vec![libretrv_content::tables::Modifier {
            stat: 0,
            op: 0,
            amount: 0.01,
            label: "zq_brew".into(),
            flags: 1,
            depth_factor: 0.0,
            depth_mode: 0,
            added: 0.0,
        }],
        holder_is_source: false,
    };
    let mut brew = effect(BREW, 0x110, EffectDetail::Stats(stats), Vec::new());
    if let Some(effect) = brew.effect.as_mut() {
        (effect.base.duration, effect.base.unique) = (14_400.0, true);
    }
    let mut content = Arc::unwrap_or_clone(content())
        .with_items(ItemCatalog::from_items(vec![potion]))
        .with_prefabs(Prefabs::from_prefabs([brew]));
    content.recipes = RecipeBook::from_recipes([Recipe {
        id: "recipe_zq_brew".into(),
        results: vec![row(POTION, 1)],
        completion: vec!["effects/mysticism/system/recipe_random_payout".into()],
        ..Recipe::default()
    }]);
    let content = Arc::new(content);
    let factory = flat_worlds(&content.blocks);
    let mut t = Harness::with_factory(Store::open_in_memory().unwrap(), content, Box::new(factory));
    let (account, at, start) = (t.account("Mystic"), SessionId(1), Instant::now());
    t.registry
        .join_hub(&mut t.store, at, PlayerSeed::new(account))
        .unwrap();
    t.registry
        .grant_items(&mut t.store, account, &[ItemStack::new(POTION, 3)], &[])
        .unwrap();
    let inventory = t.registry.inventory(at).unwrap();
    let (.., slot) = (inventory.items())
        .find(|(.., slot)| slot.item.prefab == POTION)
        .unwrap();
    let item = i64::try_from(slot.item.id.0).unwrap();
    assert!(t.registry.potion_of(at, item));
    assert_eq!(t.registry.gearcraft_of(at, item), None);

    let events = t.registry.use_potion(at, item, start).unwrap();
    let brewed = events
        .iter()
        .any(|out| matches!(&out.event, WorldEvent::EffectAdded { prefab, .. } if prefab == BREW));
    assert!(brewed, "{events:?}");
    assert_eq!(t.registry.inventory(at).unwrap().count_of(POTION), 2);
}

/// A tier-3 bait used from the bag puts on the variant of its 0x5C list whose 0x1DE its player
/// meets, with that variant's uses: the plain one, asking for no recipe tag, as the install's
/// `bait_trophy_03_splitter` lists it (FACT).
#[test]
fn a_tier_three_bait_puts_on_the_variant_its_player_meets() {
    use libretrv_content::tables::{BAIT_COMPONENT, Bait};
    const ITEM: &str = "item/consumable/fishingbait/zq_trophy_03";
    const SPLITTER: &str = "effects/fishingbait/zq_trophy_03_splitter";
    const PLAIN: &str = "effects/fishingbait/zq_trophy_03";
    const TAGGED: &str = "effects/fishingbait/zq_trophy_03_rarity";
    let list = ApplyEffects {
        effects: vec![TAGGED.into(), PLAIN.into()],
        ..ApplyEffects::default()
    };
    let splitter = effect(SPLITTER, 0x5C, EffectDetail::Apply(list), Vec::new());
    let tag = || Condition::Tags(vec!["zq_bait_recipe_tag".into()]);
    let variant = |path, conditions| {
        let mut prefab = effect(path, BAIT_COMPONENT, EffectDetail::Other, conditions);
        if let Some(effect) = prefab.effect.as_mut() {
            effect.base.duration = 7_200.0;
        }
        prefab
    };
    let plain = variant(PLAIN, vec![Condition::SetNone(vec![tag()])]);
    let tagged = variant(TAGGED, vec![tag()]);
    let bait = ItemDef {
        category: "Items".into(),
        stackable: true,
        spawns: vec![SPLITTER.into()],
        ..ItemDef::new(ITEM)
    };
    let mut content = Arc::unwrap_or_clone(content())
        .with_items(ItemCatalog::from_items(vec![bait]))
        .with_prefabs(Prefabs::from_prefabs([splitter, plain, tagged]));
    let keys = |uses| Bait {
        seconds: 7_200.0,
        uses,
        rarity: 0,
        trophy: 6,
        speed: 3,
    };
    content.fishing.baits.insert(PLAIN.into(), keys(125));
    content.fishing.baits.insert(TAGGED.into(), keys(150));
    let content = Arc::new(content);
    let factory = flat_worlds(&content.blocks);
    let mut t = Harness::with_factory(Store::open_in_memory().unwrap(), content, Box::new(factory));
    let (account, at, start) = (t.account("Angler"), SessionId(1), Instant::now());
    t.registry
        .join_hub(&mut t.store, at, PlayerSeed::new(account))
        .unwrap();
    t.registry
        .grant_items(&mut t.store, account, &[ItemStack::new(ITEM, 2)], &[])
        .unwrap();
    let inventory = t.registry.inventory(at).unwrap();
    let (.., slot) = (inventory.items())
        .find(|(.., slot)| slot.item.prefab == ITEM)
        .unwrap();
    let item = i64::try_from(slot.item.id.0).unwrap();
    assert_eq!(t.registry.bait_of(at, item).as_deref(), Some(SPLITTER));

    t.registry.use_bait(at, item, start).unwrap();
    let held = t.registry.held_bait(at, start).unwrap();
    assert_eq!((held.effect.as_str(), held.uses_left), (PLAIN, 125));
    assert_eq!(t.registry.inventory(at).unwrap().count_of(ITEM), 1);
}

/// A trophy fish collected at a Loot Collector yields its `fish/fish` row's wall trophy of its
/// size class beside its rules' yield, an average one none (FACT `FUN_1405ad700`,
/// `FUN_1407db2d0`).
#[test]
fn a_trophy_fish_yields_its_wall_trophy() {
    use libretrv_content::tables::{DeconstructBook, Fish, Material, YieldRule, upgrade_station};
    use libretrv_world::inventory::global_slot;
    use libretrv_world::{FishData, Registry};

    const FISH: &str = "item/fish/water/common_01";
    const PASTE: &str = "item/zq_fish_paste";
    let trophies =
        ["basic", "silver", "gold"].map(|size| format!("placeable/deco/trophy_fish_zq_{size}"));
    let fish = ItemDef {
        category: "Items".into(),
        item_type: item_type::FISH,
        tags: vec!["common_01".into()],
        components: vec![0x26e],
        stackable: true,
        ..ItemDef::new(FISH)
    };
    let item = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let mut defs = vec![fish, item(PASTE, "Crafting")];
    defs.extend(trophies.iter().map(|path| item(path, "Decoration")));
    let mut content = Arc::unwrap_or_clone(content()).with_items(ItemCatalog::from_items(defs));
    let rule = YieldRule {
        tags: vec!["common_01_ver1".into()],
        fixed: vec![Material {
            prefab: PASTE.into(),
            count: 3,
        }],
        ..YieldRule::default()
    };
    let kind = upgrade_station::DECONSTRUCTOR;
    content.deconstruct =
        DeconstructBook::default().with_table(item_type::FISH, kind, "fish", vec![rule]);
    let row = Fish {
        tags: vec!["common_01".into()],
        trophies: trophies.clone(),
        ..Fish::default()
    };
    content.fishing.fish.insert(FISH.into(), row);
    let content = Arc::new(content);
    let factory = flat_worlds(&content.blocks);
    let mut t = Harness::with_factory(Store::open_in_memory().unwrap(), content, Box::new(factory));
    let alice = t.account("Alice");
    t.join(1, alice);
    let caught = |size| {
        ItemData::Fish(FishData {
            weight: 900,
            size,
            version: 1,
        })
    };
    let stacks = [
        ItemStack::new(FISH, 1).with_data(caught(0)),
        ItemStack::new(FISH, 1).with_data(caught(2)),
    ];
    t.registry
        .grant_items(&mut t.store, alice, &stacks, &[])
        .unwrap();
    let standing = t.hub().player(SessionId(1)).unwrap().position;
    let collect = |registry: &mut Registry, size| {
        let held = registry.inventory(SessionId(1)).unwrap().items();
        let held = held.filter(|(.., slot)| slot.item.data == caught(size));
        let (bag, at, _) = held.into_iter().next().expect("the fish");
        let slot = global_slot(bag, at).unwrap();
        let station = Some((standing, kind));
        registry
            .deconstruct(SessionId(1), &[(slot, 1)], station, 1_000)
            .unwrap();
    };
    let count =
        |t: &Harness, prefab: &str| t.registry.inventory(SessionId(1)).unwrap().count_of(prefab);

    collect(&mut t.registry, 0);
    assert_eq!(count(&t, PASTE), 3, "its rules' yield");
    assert!(
        trophies.iter().all(|trophy| count(&t, trophy) == 0),
        "an average fish, none"
    );

    collect(&mut t.registry, 2);
    assert_eq!(count(&t, PASTE), 6);
    let held: Vec<u64> = trophies.iter().map(|trophy| count(&t, trophy)).collect();
    assert_eq!(held, [0, 1, 0], "a silver trophy's own");
}
