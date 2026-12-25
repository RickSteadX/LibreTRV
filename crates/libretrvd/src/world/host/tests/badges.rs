//! Badges.

use super::*;

/// A badge tier pays once, or waits once in the claims.
#[test]
fn badge_tier_pays_once() {
    use crate::world::content::{Catalog, PlayerBuilder, StoreData};
    use crate::world::net_event::{Param, parse_params};
    use libretrv_content::tables::{BadgeGroup, BadgeTable, BadgeTier, Claim, Claims, Collectable};
    use libretrv_content::tables::{Goal, ItemDef, MasteryTable};
    use libretrv_store::claims::{CLAIMED as PAID, UNCLAIMED as WAITS};

    const BRONZE: &str = "collections/badge/boxesopened_bronze";
    const WATER: &str = "collections/badge/garden_water_bronze";
    const JUNK: &str = "item/equipment/zq_junk";
    // Each reward id, its claim key, what it gives and its class; each group's tier of rank 0.
    let rewards = [
        ("boxesopened_bronze", BRONZE, 0, "claimcollectable"),
        ("cubits_25", "", 25, "claimpoints"),
        ("garden_water_bronze", WATER, 0, "claimcollectable"),
        ("junk", JUNK, 1, "claimprefab"),
    ];
    let claims = rewards.map(|(id, gives, n, class)| {
        let mut object = libretrv_entity::ObjectBuilder::new(class).unwrap();
        object
            .set_in(0, 11, libretrv_entity::Val::Bool(true))
            .unwrap();
        let (object, auto) = (object.encode(), true);
        let mut claim = Claim {
            kind: class.into(),
            object,
            auto,
            ..Claim::default()
        };
        match n {
            0 => {
                claim.collectables = vec![Collectable {
                    kind: 14,
                    key: gives.into(),
                }]
            }
            1 => claim.items = vec![(gives.into(), 1)],
            _ => claim.points = n,
        }
        (format!("badge_{id}"), claim)
    });
    let tier = |metric, target, rewards: [&str; 2]| BadgeTier {
        rank: 0,
        rewards: rewards.map(str::to_owned).to_vec(),
        class: "metric".into(),
        goal: Goal::Metric { metric, target },
    };
    let groups = [
        (
            "boxesopened_badge",
            tier(12, 50, ["boxesopened_bronze", "cubits_25"]),
            BRONZE,
        ),
        (
            "garden_water_badge",
            tier(102, 10, ["garden_water_bronze", "junk"]),
            WATER,
        ),
    ];
    let ids = rewards.map(|(id, ..)| (id.to_owned(), format!("badge_{id}")));
    let prefabs = groups
        .clone()
        .map(|(g, _, path)| ((g.to_owned(), 0), path.to_owned()));
    let groups = groups.map(|(id, tier, _)| BadgeGroup {
        id: id.into(),
        tiers: vec![tier],
    });
    let badges = BadgeTable::from_parts(groups.to_vec(), ids, prefabs.clone());
    let items = prefabs.map(|((group, _), path)| ItemDef {
        badge: Some((group, 0)),
        ..ItemDef::new(&path)
    });
    let junk = ItemDef {
        category: "Items".into(),
        ..ItemDef::new(JUNK)
    };
    let keys = vec![BRONZE.to_owned(), WATER.to_owned()];
    // The builder knows the badges' groups, so that the all-collections switch leaves them earned.
    let catalog = libretrv_content::tables::ItemCatalog::from_items(items.to_vec());
    let players =
        (PlayerBuilder::synthetic().with_items(Arc::new(catalog))).with_owned_only(14, keys);
    let entry = Arc::new(HubEntry::synthetic_with(players.clone(), None).unwrap());
    let mut f = heap_fixture_with(entry, [items.to_vec(), vec![junk]].concat(), |content| {
        content.claims = Claims::from_claims(claims);
        content.badges = badges;
        let deltas = vec![0, 0, 100];
        content.mastery = MasteryTable {
            deltas,
            level_rewards: vec![Vec::new(); 3],
            // The source Badge's points (the 103-457 track).
            points: BTreeMap::from([(20, 20)]),
            ..MasteryTable::default()
        };
    });
    let classes = class_page();
    let content = f.host.registry().content();
    let catalog = Catalog::load(classes, StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let (alice, actor) = (f.account("Alice"), Actor::server());
    let (start, mut at) = (Instant::now(), 0);
    let holds = |m: &RawMessage, key: &str| {
        let run = m.field(1).and_then(|f| f.value.as_bytes());
        let held = run.is_some_and(|run| run.windows(key.len()).any(|w| w == key.as_bytes()));
        m.type_id == wire::WorldEntityUpdate::TYPE_ID && held
    };
    // After a think, each frame told with `OnCompletedBadge`: its events and whether an update of
    // it holds `key`.
    let mut badge_frames = |f: &mut Fixture, reader: &mut OutboxReader, key: &str| {
        at += 1;
        f.host.think(&mut f.store, start + Duration::from_secs(at));
        let frames = drain_frames(reader).into_iter().map(|frame| {
            let events = frame
                .iter()
                .filter_map(|m| wire::WorldNetEvent::from_raw(m).ok());
            let events = events.map(|e| (e.event_name, parse_params(&e.params.bytes).unwrap()));
            (
                events.collect::<Vec<_>>(),
                frame.iter().any(|m| holds(m, key)),
            )
        });
        frames
            .filter(|(events, _)| events.iter().any(|(name, _)| name == "OnCompletedBadge"))
            .collect::<Vec<_>>()
    };
    let text = |s: &str| Param::text(s.as_bytes().to_vec());
    let rows = |f: &mut Fixture| -> Vec<(String, i64)> {
        let rows = f.store.claims().list(alice).unwrap().into_iter();
        rows.map(|row| (row.template.unwrap(), row.state)).collect()
    };
    let set = |f: &mut Fixture, account, metric| {
        f.host
            .set_metric(&mut f.store, actor, account, metric)
            .unwrap();
    };

    let (mut to_alice, _) = f.join(1, alice, 41);
    set(&mut f, alice, (12, 49));
    open_heap(&mut f, alice, 1);
    let shown = badge_frames(&mut f, &mut to_alice, BRONZE);
    let [(events, true)] = &shown[..] else {
        panic!("not one badge frame with the bronze key: {shown:?}");
    };
    let mastery = vec![Param::Int(20), Param::Int(20), Param::Int(14), text(BRONZE)];
    let badge = vec![text("boxesopened_badge"), Param::Int(0)];
    let wanted = [
        ("GrantExperience".into(), mastery),
        ("OnCompletedBadge".into(), badge),
    ];
    assert_eq!(events[..2], wanted);
    assert_eq!(f.store.wallets().get(alice).unwrap().cubits, 25);
    let paid = [
        ("badge_boxesopened_bronze".into(), PAID),
        ("badge_cubits_25".into(), PAID),
    ];
    assert_eq!(rows(&mut f), paid);
    open_heap(&mut f, alice, 1);
    assert!(badge_frames(&mut f, &mut to_alice, BRONZE).is_empty());

    // The bag full: the tier waits, once, and its badge claimed shows.
    let junk = [libretrv_world::ItemStack::new(JUNK, 1)];
    let mut full = || {
        f.host
            .grant_items(&mut f.store, actor, "test", alice, &junk, "")
            .is_err()
    };
    assert!((0..200).any(|_| full()));
    set(&mut f, alice, (102, 10));
    let shown = badge_frames(&mut f, &mut to_alice, WATER);
    let [(events, false)] = &shown[..] else {
        panic!("not one badge frame without the water key: {shown:?}");
    };
    assert_eq!(events[1].1, [text("garden_water_badge"), Param::Int(0)]);
    let waits = [
        ("badge_garden_water_bronze".into(), WAITS),
        ("badge_junk".into(), WAITS),
    ];
    assert_eq!(rows(&mut f)[2..], waits);
    set(&mut f, alice, (102, 11));
    assert!(badge_frames(&mut f, &mut to_alice, WATER).is_empty());
    f.host.leave(&mut f.store, SessionId(1));
    let (mut to_alice, _) = f.join(2, alice, 42);
    assert!(badge_frames(&mut f, &mut to_alice, WATER).is_empty());
    assert_eq!(rows(&mut f).len(), 4);
    let row = f.store.claims().list(alice).unwrap().swap_remove(2);
    f.host
        .claim(&mut f.store, SessionId(2), &row.id, Instant::now());
    assert!(drain(&mut to_alice).iter().any(|m| holds(m, WATER)));

    // An admin's removal of an earned badge deletes its row; under the all-collections switch a
    // badge is still earned, and pays.
    let gone = [(14, BRONZE.to_owned())];
    f.host
        .change_collections(&mut f.store, actor, alice, &gone, false)
        .unwrap();
    let held = f
        .store
        .profile()
        .collection_keys(alice, libretrv_store::BADGE_COLLECTION);
    assert_eq!(held.unwrap(), [WATER]);
    let bob = f.account("Bob");
    f.host
        .switch_collections(&mut f.store, actor, bob, true)
        .unwrap();
    let (mut to_bob, _) = f.join(3, bob, 43);
    set(&mut f, bob, (12, 49));
    open_heap(&mut f, bob, 3);
    let shown = badge_frames(&mut f, &mut to_bob, BRONZE);
    assert!(matches!(shown[..], [(_, true)]), "{shown:?}");
}

/// A tier that gives a mount beside its badge (100 dragon souls) pays the mastery of both, to the
/// player and in the store.
#[test]
fn badge_and_its_mount_both_pay_mastery() {
    use crate::world::content::{Catalog, PlayerBuilder, SYNTHETIC_MARK, StoreData};
    use libretrv_content::tables::{BadgeGroup, BadgeTable, BadgeTier, Claim, Claims, Collectable};
    use libretrv_content::tables::{Goal, ItemDef, MasteryTable, collection_type};

    const GROUP: &str = "zq_dragon_badge";
    const BADGE: &str = "collections/badge/zq_dragon_trovium";
    let mount = format!("collections/mount/{SYNTHETIC_MARK}_2");
    let rewards = [
        ("badge", collection_type::BADGE, BADGE),
        ("mount", collection_type::MOUNT, mount.as_str()),
    ];
    let claims = rewards.map(|(id, kind, key)| {
        let claim = Claim {
            kind: "claimcollectable".into(),
            auto: true,
            collectables: vec![Collectable {
                kind,
                key: key.into(),
            }],
            ..Claim::default()
        };
        (id.to_owned(), claim)
    });
    let group = BadgeGroup {
        id: GROUP.into(),
        tiers: vec![BadgeTier {
            rank: 0,
            rewards: rewards.map(|(id, ..)| id.to_owned()).to_vec(),
            class: "metric".into(),
            goal: Goal::None,
        }],
    };
    let ids = rewards.map(|(id, ..)| (id.to_owned(), id.to_owned()));
    let prefabs = [((GROUP.to_owned(), 0), BADGE.to_owned())];
    let badges = BadgeTable::from_parts(vec![group], ids, prefabs);
    let item = ItemDef {
        badge: Some((GROUP.into(), 0)),
        ..ItemDef::new(BADGE)
    };
    let players = PlayerBuilder::synthetic().with_owned_only(14, vec![BADGE.into()]);
    let entry = Arc::new(HubEntry::synthetic_with(players.clone(), None).unwrap());
    let mut f = heap_fixture_with(entry, vec![item], |content| {
        content.claims = Claims::from_claims(claims);
        content.badges = badges;
        // The sources Badge's and Mount's points (the 103-457 track).
        content.mastery = MasteryTable {
            deltas: vec![0, 0, 1_000],
            level_rewards: vec![Vec::new(); 3],
            points: BTreeMap::from([(20, 20), (3, 50)]),
            ..MasteryTable::default()
        };
    });
    let content = f.host.registry().content();
    let catalog = Catalog::load(class_page(), StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let alice = f.account("Alice");
    let (_to_alice, _) = f.join(1, alice, 41);
    f.host
        .grant_badge(&mut f.store, Actor::server(), alice, (GROUP, 0))
        .unwrap();
    let member = &f.host.members[&SessionId(1)];
    assert!(member.collected.holds(collection_type::MOUNT, &mount));
    let stored = f.host.stored_mastery(&mut f.store, alice);
    assert_eq!((member.mastery.total, stored.total), (70, 70));
}

/// The Friends Added badge pays once a friend is made and the friends' badges are due.
#[test]
fn new_friend_pays_badge() {
    use crate::world::content::{Catalog, PlayerBuilder, StoreData};
    use crate::world::net_event::{Param, parse_params};
    use libretrv_content::tables::{BadgeGroup, BadgeTable, BadgeTier, Claim, Claims, Collectable};
    use libretrv_content::tables::{Goal, ItemDef};

    const FRIENDS: &str = "collections/badge/friends_bronze";
    let mut object = libretrv_entity::ObjectBuilder::new("claimcollectable").unwrap();
    object
        .set_in(0, 11, libretrv_entity::Val::Bool(true))
        .unwrap();
    let claim = Claim {
        kind: "claimcollectable".into(),
        object: object.encode(),
        auto: true,
        collectables: vec![Collectable {
            kind: 14,
            key: FRIENDS.into(),
        }],
        ..Claim::default()
    };
    let tier = BadgeTier {
        rank: 0,
        rewards: vec!["friends_bronze".into()],
        class: "friends".into(),
        goal: Goal::Friends { count: 1 },
    };
    let group = BadgeGroup {
        id: "friends_badge".into(),
        tiers: vec![tier],
    };
    let ids = [(
        "friends_bronze".to_owned(),
        "badge_friends_bronze".to_owned(),
    )];
    let prefabs = [(("friends_badge".to_owned(), 0), FRIENDS.to_owned())];
    let badges = BadgeTable::from_parts(vec![group], ids, prefabs);
    let item = ItemDef {
        badge: Some(("friends_badge".into(), 0)),
        ..ItemDef::new(FRIENDS)
    };
    let players = PlayerBuilder::synthetic().with_owned_only(14, vec![FRIENDS.into()]);
    let entry = Arc::new(HubEntry::synthetic_with(players.clone(), None).unwrap());
    let mut f = heap_fixture_with(entry, vec![item], |content| {
        content.claims = Claims::from_claims([("badge_friends_bronze".to_owned(), claim)]);
        content.badges = badges;
    });
    let content = f.host.registry().content();
    let catalog = Catalog::load(class_page(), StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let start = Instant::now();
    let completed = |frames: Vec<Vec<RawMessage>>| {
        let events = frames.into_iter().flatten();
        let events = events.filter_map(|m| wire::WorldNetEvent::from_raw(&m).ok());
        let badge = events.filter(|e| e.event_name == "OnCompletedBadge");
        badge
            .map(|e| parse_params(&e.params.bytes).unwrap())
            .collect::<Vec<_>>()
    };

    // No friend at the join: nothing pays.
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.host.think(&mut f.store, start + Duration::from_secs(1));
    assert!(completed(drain_frames(&mut to_alice)).is_empty());
    // A friend made and the badges due: the bronze tier, once.
    f.store.friends().request(bob, alice, 1).unwrap();
    assert!(f.store.friends().accept(alice, bob, 2).unwrap());
    f.host.friends_badges_due(alice);
    f.host.think(&mut f.store, start + Duration::from_secs(2));
    let text = |s: &str| Param::text(s.as_bytes().to_vec());
    let paid = completed(drain_frames(&mut to_alice));
    assert_eq!(paid, [vec![text("friends_badge"), Param::Int(0)]]);
    f.host.friends_badges_due(alice);
    f.host.think(&mut f.store, start + Duration::from_secs(3));
    assert!(completed(drain_frames(&mut to_alice)).is_empty());
}

/// Souls, boss clears and known recipes pay their badges.
#[test]
fn souls_clears_recipes_pay_badges() {
    use crate::world::content::{Catalog, PlayerBuilder, StoreData};
    use crate::world::net_event::{Param, parse_params};
    use libretrv_content::tables::{BadgeGroup, BadgeTable, BadgeTier, Claim, Claims, Collectable};
    use libretrv_content::tables::{Goal, ItemDef, Recipe, RecipeBook};
    use libretrv_entity::{EntityView, Obj, Val};
    use libretrv_world::tower::Difficulty;

    const NEON: &str = "collections/badge/dragon_neon_bronze";
    const RECIPES: &str = "collections/badge/garden_recipe";
    const SOUL: &str = "item/dragon/soul_zq";
    const TOME: &str = "recipe_zq_tome";
    // Each badge's claim, both auto, and each group's one tier.
    let claim = |key: &str| {
        let mut object = libretrv_entity::ObjectBuilder::new("claimcollectable").unwrap();
        object.set_in(0, 11, Val::Bool(true)).unwrap();
        let collectables = vec![Collectable {
            kind: 14,
            key: key.into(),
        }];
        let (object, auto) = (object.encode(), true);
        let kind = "claimcollectable".into();
        let claim = Claim {
            kind,
            object,
            auto,
            collectables,
            ..Claim::default()
        };
        (format!("badge_{}", &key[18..]), claim)
    };
    let tier = |rank, goal| BadgeTier {
        rank,
        rewards: vec![
            if rank == 0 {
                &NEON[18..]
            } else {
                &RECIPES[18..]
            }
            .to_owned(),
        ],
        class: "made-up".into(),
        goal,
    };
    let groups = [
        (
            "dragon_neon_badge",
            tier(
                0,
                Goal::DragonSouls {
                    dragon: 4,
                    souls: 1,
                },
            ),
        ),
        ("garden_recipe_badge", tier(2, Goal::None)),
    ];
    let groups = groups.map(|(id, tier)| BadgeGroup {
        id: id.into(),
        tiers: vec![tier],
    });
    let ids = [NEON, RECIPES].map(|key| (key[18..].to_owned(), format!("badge_{}", &key[18..])));
    let prefabs = [
        ("dragon_neon_badge", 0, NEON),
        ("garden_recipe_badge", 2, RECIPES),
    ];
    let prefabs = prefabs.map(|(g, rank, path)| ((g.to_owned(), rank), path.to_owned()));
    let badges = BadgeTable::from_parts(groups.to_vec(), ids, prefabs.clone());
    let items = prefabs.map(|((group, rank), path)| ItemDef {
        badge: Some((group, rank)),
        ..ItemDef::new(&path)
    });
    let soul = ItemDef {
        category: "Items".into(),
        stackable: true,
        dragon_soul: Some((4, 1)),
        ..ItemDef::new(SOUL)
    };
    // The one recipe item of the gardening badge's tag (data/tuning.yaml).
    let tome = ItemDef {
        tags: vec!["recipe_crafting_seed_tome_gardening".into()],
        teaches: vec![TOME.into()],
        ..ItemDef::new("item/recipe/zq_tome")
    };
    let players = PlayerBuilder::synthetic().with_owned_only(14, vec![NEON.into(), RECIPES.into()]);
    let entry = Arc::new(HubEntry::synthetic_with(players.clone(), None).unwrap());
    let more = [items.to_vec(), vec![soul, tome]].concat();
    let mut f = heap_fixture_with(entry, more, |content| {
        content.claims = Claims::from_claims([claim(NEON), claim(RECIPES)]);
        content.badges = badges;
        let tome = Recipe {
            id: TOME.into(),
            needs_unlock: true,
            ..Recipe::default()
        };
        content.recipes = RecipeBook::from_recipes([tome]);
    });
    let classes = class_page();
    let content = f.host.registry().content();
    let catalog = Catalog::load(classes, StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let mut profile = f.store.profile();
    let known = profile.grant_collection_local(alice, libretrv_store::RECIPE_COLLECTION, TOME);
    known.unwrap();
    let (start, mut at) = (Instant::now(), 0);
    // The frames told at a think.
    let mut think = |f: &mut Fixture, reader: &mut OutboxReader| {
        at += 1;
        f.host.think(&mut f.store, start + Duration::from_secs(at));
        drain_frames(reader)
    };
    let events = |frame: &[RawMessage]| {
        let events = frame
            .iter()
            .filter_map(|m| wire::WorldNetEvent::from_raw(m).ok());
        let events = events.map(|e| (e.event_name, parse_params(&e.params.bytes).unwrap()));
        events.collect::<Vec<_>>()
    };
    // Each frame with `OnCompletedBadge`: its events and whether it holds `key`.
    let badges = |frames: &[Vec<RawMessage>], key: &str| {
        let held = |m: &RawMessage| {
            let run = m.field(1).and_then(|f| f.value.as_bytes());
            run.is_some_and(|run| run.windows(key.len()).any(|w| w == key.as_bytes()))
        };
        let frames = frames
            .iter()
            .map(|frame| (events(frame), frame.iter().any(held)));
        let badge = |(events, _): &(Vec<(String, Vec<Param>)>, bool)| {
            events.iter().any(|(name, _)| name == "OnCompletedBadge")
        };
        frames.filter(badge).collect::<Vec<_>>()
    };
    let text = |s: &str| Param::text(s.as_bytes().to_vec());
    let completed = |group: &str, rank| {
        let badge = (
            "OnCompletedBadge".to_owned(),
            vec![text(group), Param::Int(rank)],
        );
        (vec![badge], true)
    };

    // Known recipes pay at the join.
    let (mut to_alice, _) = f.join(1, alice, 41);
    let shown = think(&mut f, &mut to_alice);
    assert_eq!(
        badges(&shown, RECIPES),
        [completed("garden_recipe_badge", 2)]
    );
    // A soul used up: 0x258 in its frame, then its tier.
    let stack = [libretrv_world::ItemStack::new(SOUL, 1)];
    let given = f
        .host
        .grant_items(&mut f.store, Actor::server(), "test", alice, &stack, "");
    given.unwrap();
    let held = f.host.registry.inventory(SessionId(1)).unwrap();
    let id = held
        .items()
        .find(|(.., slot)| slot.item.prefab == SOUL)
        .unwrap()
        .2
        .item
        .id;
    drain(&mut to_alice);
    f.host
        .consume_soul_item(&mut f.store, SessionId(1), id.0 as i64);
    let shown = think(&mut f, &mut to_alice);
    let consumed = shown
        .iter()
        .find(|frame| events(frame).iter().any(|e| e.0 == "ReceiveItemRPC"));
    let updates = consumed.unwrap().iter();
    let updates = updates.filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID);
    let updates = updates.flat_map(update_components);
    assert_eq!(updates.map(|c| c.0).collect::<Vec<_>>(), [0x258]);
    assert_eq!(badges(&shown, NEON), [completed("dragon_neon_badge", 0)]);
    // A relog shows the souls, and pays nothing again.
    f.host.leave(&mut f.store, SessionId(1));
    let (mut to_alice, _) = f.join(2, alice, 42);
    let profile = f.host.own_profile(&mut f.store, SessionId(2)).unwrap();
    let ids = OwnIds {
        entity: 42,
        embedded: Vec::new(),
    };
    let blob = f.host.entry.players().own(&profile, &ids, 7).unwrap();
    let souls = EntityView::parse(&blob)
        .unwrap()
        .component(0x258)
        .unwrap()
        .get(0, 0);
    let dragon = Obj::new().with(0, Val::Int(1));
    assert_eq!(souls, Some(Val::Map(vec![(4, Val::Obj(dragon))])));
    assert!(badges(&think(&mut f, &mut to_alice), NEON).is_empty());

    // A Hard Hydrakken clear (the built-in tower's floor 4) counts for both players of the run.
    let (_to_bob, _) = f.join(3, bob, 43);
    let cleared = [2, 3].map(|n| Outgoing {
        to: SessionId(n),
        event: WorldEvent::FloorCleared {
            floor: 4,
            difficulty: Difficulty::Hard,
            seconds: None,
            flawless: false,
        },
    });
    f.host
        .route_engine(&mut f.store, cleared.to_vec(), Instant::now());
    f.host.write_tallies(&mut f.store, None);
    for account in [alice, bob] {
        let rows = f.store.metrics().load(account).unwrap();
        assert!(rows.contains(&(61, 1)), "{rows:?}");
    }
}
