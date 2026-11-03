//! Crafting in the registry ([`Registry::begin_craft`], `trove_world::crafting`): an item made
//! each time one is due, its ingredients taken then, the refusals that change nothing, and a
//! limit counted until its reset.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use trove_content::tables::{
    Category, Collectable, ItemCatalog, ItemDef, Param, Recipe, RecipeBook, RecipeItem,
    Requirement, Station, collection_type, recipe_item_type,
};
use trove_store::Store;
use trove_world::data::Data;
use trove_world::stats::CRAFTING_SPEED;
use trove_world::{
    CraftEnd, CraftRefusal, CraftRequest, History, ItemStack, Outgoing, PlayerSeed, Position,
    SessionId, WorldEvent,
};

use crate::common::{Harness, content, flat_worlds, to};

const ORE: &str = "item/zq_ore";
const FLUX: &str = "item/zq_flux";
const LAMP: &str = "placeable/zq_lamp";
const DUST: &str = "item/zq_dust";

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
    content.recipes = RecipeBook::from_recipes([lamp, dust].into_iter().chain(more));
    let content = Arc::new(content);
    let factory = flat_worlds(&content.blocks);
    Harness::with_factory(Store::open_in_memory().unwrap(), content, Box::new(factory))
}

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
        station: Some((standing, &station)),
        unlocked: &unlocked,
        mastery: 0,
        lacks: &|_| None,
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
        station: at.map(|at| (at, &station)),
        unlocked: &unlocked,
        mastery: 0,
        lacks: &|_| None,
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
