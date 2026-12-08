//! Piñatas: a throw bears one where its item may be used, which breaks after its hits and drops
//! its rolls for its thrower and those near it. Made-up prefabs and rolls; the
//! creature stands at the roster's Spring Piñata path, the roster being built in.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{
    AbilityUse, AbilityUses, BlockAttacks, CreatureKeys, CreatureShots, CreatureSwings, GemTiers,
    HitClamp, ItemCatalog, ItemDef, Param, Prefab, Prefabs, Projectile, Requirement, Spawner,
    Thrower, UseKind,
};
use libretrv_store::Store;
use libretrv_world::abilities::AbilityInput;
use libretrv_world::ability_entities::ShotHit;
use libretrv_world::lootbox::{LootboxBook, LootboxData};
use libretrv_world::mobs::{CREATURE_KIND, TICK};
use libretrv_world::{MobKind, Position, Rotation, SessionId, Strike, WorldEvent};

use crate::common::*;

const THROWN: &str = "item/zq_pinata";
const BULLET: &str = "abilities/zq_pinata_projectile";
const CREATURE: &str = "npc/pinata_spring";

/// Every player's roll and the thrower's own, each sure to hit.
const ROLLS: &str = "
split: {common: 86, uncommon: 13, rare: 1}
amounts: {src: ours, material: {common: [1, 1], uncommon: [1, 1], rare: [1, 1]}, other: [1, 1]}
tables: {}
pinatas:
  src: ours
  nearby: 10
  others: 7
  tags:
    zq_pinata:
      src: ours
      items: [item/zq_pinata]
      anyone: [{p: 100, item: item/zq_anyone, n: [10, 10]}]
      thrower: [{p: 100, item: item/zq_thrower, n: [100, 100]}]
";

/// The hub's content with a thrown item, usable in the hub alone, whose bullet bears a creature of
/// 20 health that takes 1 a hit, tagged with [`ROLLS`]' piñata.
fn pinata_content() -> Arc<libretrv_world::WorldContent> {
    let mut projectile = Projectile::default();
    (projectile.mask, projectile.hit.hit.damage_type) = (0x40F, -1);
    let bullet = Prefab {
        path: BULLET.into(),
        components: vec![0x2E, 0xAE, 0x146],
        projectile: Some(Box::new(projectile)),
        spawner: Some(Box::new(Spawner {
            prefab: CREATURE.into(),
            spawn_type: 1,
            ..Spawner::default()
        })),
        ..Prefab::default()
    };
    // MaxHealth, and the damage taken factors at 1 (FACT, the install's piñatas).
    let mut stats = vec![0.0; 47];
    (stats[2], stats[11], stats[12]) = (20.0, 1.0, 1.0);
    let creature = Prefab {
        path: CREATURE.into(),
        kind: CREATURE_KIND,
        tags: vec!["zq_pinata".into()],
        stats: Some(stats),
        clamp: Some(HitClamp {
            share: -1.0,
            most: 1,
            least: 0,
        }),
        ..Prefab::default()
    };
    let thrower = AbilityUse {
        path: THROWN.into(),
        components: vec![0x72],
        kind: UseKind::Thrower(Thrower {
            bullet: BULLET.into(),
            speed: 5.0,
            gravity: -20.0,
            consumes: true,
            slow: 1.0,
            cost: 0.0,
            predicted: true,
            cooldown: 0.0,
            fuel: 0.0,
            field_22: false,
            masks: [Vec::new(), Vec::new()],
            charges: 1,
            charge: None,
        }),
        ..AbilityUse::default()
    };
    let hub_only = Requirement {
        kind: "worldtype".into(),
        fields: vec![(0, Param::Ints(vec![10]))],
        children: Vec::new(),
    };
    let material = |path: &str| ItemDef {
        category: "Crafting".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let items = ItemCatalog::from_items(vec![
        ItemDef {
            requirements: vec![hub_only],
            ..ItemDef::new(THROWN)
        },
        material("item/zq_anyone"),
        material("item/zq_thrower"),
    ]);
    let data = LootboxData::parse(ROLLS).unwrap();
    let book = LootboxBook::load(&items, &GemTiers::default(), &data);
    let prefabs = Prefabs::from_prefabs([bullet, creature.clone()]);
    let uses = AbilityUses::from_uses([thrower]).with_readiness(&prefabs);
    let mut content = Arc::unwrap_or_clone(content()).with_prefabs(prefabs.clone());
    let roster = content
        .data
        .roster()
        .find(|(_, mob)| mob.prefab == CREATURE);
    let (id, mob) = roster.expect("the roster's Spring Piñata");
    let tables = (
        &BlockAttacks::default(),
        &CreatureSwings::default(),
        &CreatureKeys::default(),
        &CreatureShots::default(),
    );
    let kind = MobKind::of(mob, &creature, &prefabs, tables, &content.data);
    content.mob_kinds.insert(id, kind);
    let content = content.with_abilities(uses).with_items(items);
    Arc::new(content.with_lootboxes(book))
}

/// Alice throws a piñata in the hub and hits it 20 times beside it: nothing falls before the 20th,
/// then she gets her own roll and every player's, Bob, near, every player's, and Carol, far, none;
/// its kill's experience is Alice's alone.
#[test]
fn a_broken_pinata_drops_for_its_thrower_and_those_near_and_none_for_one_far() {
    let content = pinata_content();
    let factory = Box::new(flat_worlds(&content.blocks));
    let mut t = Harness::with_factory(Store::open_in_memory().unwrap(), content, factory);
    let mut players = Vec::new();
    for (session, name) in [(1, "Alice"), (2, "Bob"), (3, "Carol")] {
        let account = t.account(name);
        players.push(joined_entity(&t.join(session, account), session));
    }
    let now = Instant::now();
    let (item, counter, path) = (9_000, 1, THROWN.to_owned());
    let hit = ShotHit::Full;
    let begin = AbilityInput::Begin {
        item,
        counter,
        path,
        hit,
    };
    let (direction, container) = ([1.0, -1.0, 0.0], 0);
    let throw = AbilityInput::Throw {
        item,
        counter,
        direction,
        container,
    };
    let mut events = t.registry.ability_input(SessionId(1), begin, now);
    events.extend(t.registry.ability_input(SessionId(1), throw, now));
    for tick in 1..=25 {
        events.extend(t.registry.tick(now + TICK * tick));
    }
    let born = events.iter().find_map(|out| match &out.event {
        WorldEvent::MobSpawned(view) => Some(view.position),
        _ => None,
    });
    let [x, y, z] = born.expect("the piñata is born");
    for (session, dx) in [(1, -1.0), (2, 3.0), (3, 40.0)] {
        let (at, facing) = (Position::new(x + dx, y, z), Rotation::default());
        let moved = t
            .registry
            .move_player(SessionId(session), at, facing, [0.0; 3]);
        moved.unwrap();
    }
    let blow = flat_hit(1_000_000);
    let (mut cubes, mut gained) = (BTreeSet::new(), BTreeSet::new());
    for hit in 1..=20 {
        let at = now + Duration::from_secs(2) + Duration::from_millis(500 * hit);
        let struck = t
            .registry
            .strike(SessionId(1), Strike::Ability, Some(&blow), at, &|_| true);
        for out in struck.unwrap().events {
            if let WorldEvent::LootCollected(cube) = out.event {
                assert_eq!(hit, 20, "a cube before the 20th hit");
                cubes.insert((cube.owner, cube.prefab, cube.count));
            } else if let WorldEvent::ExperienceGained { player, .. } = out.event {
                gained.insert(player);
            }
        }
    }
    let [alice, bob, _] = players[..] else {
        unreachable!()
    };
    let cube = |owner, prefab: &str, count| (owner, prefab.to_owned(), count);
    assert_eq!(
        cubes,
        BTreeSet::from([
            cube(alice, "item/zq_anyone", 10),
            cube(alice, "item/zq_thrower", 100),
            cube(bob, "item/zq_anyone", 10),
        ])
    );
    assert_eq!(gained, BTreeSet::from([alice]));
}

/// A piñata given (`Registry::give_pinata`, a club adventure's pick) is born at its player's feet
/// as theirs: broken, it drops their thrower's roll as one they threw does.
#[test]
fn a_given_pinata_is_born_at_its_player_and_breaks_for_them() {
    let content = pinata_content();
    let factory = Box::new(flat_worlds(&content.blocks));
    let mut t = Harness::with_factory(Store::open_in_memory().unwrap(), content, factory);
    let account = t.account("Alice");
    let alice = joined_entity(&t.join(1, account), 1);
    let now = Instant::now();
    let standing = t.hub().player(SessionId(1)).unwrap().position;
    let born = t.registry.give_pinata(SessionId(1), CREATURE, now);
    let at = born.iter().find_map(|out| match &out.event {
        WorldEvent::MobSpawned(view) => Some(view.position),
        _ => None,
    });
    assert_eq!(at, Some([standing.x, standing.y, standing.z]));
    let blow = flat_hit(1_000_000);
    let mut cubes = BTreeSet::new();
    for hit in 1..=20 {
        let at = now + Duration::from_millis(500 * hit);
        let struck = t
            .registry
            .strike(SessionId(1), Strike::Ability, Some(&blow), at, &|_| true);
        for out in struck.unwrap().events {
            if let WorldEvent::LootCollected(cube) = out.event {
                cubes.insert((cube.owner, cube.prefab, cube.count));
            }
        }
    }
    assert!(
        cubes.contains(&(alice, "item/zq_thrower".to_owned(), 100)),
        "{cubes:?}"
    );
}

/// The install holds what trvd rolls the Clubit piñatas and the flask fixture from: the creature
/// `npc/pinata_clubit` tagged `clubitpinata`, the Mint's and the Grand Mint's auto-use items among
/// their recipes' results beside the Clubit, and each tier's flask fixture listener a ready consume
/// trigger of 1, 2 and 3 % (data/adventures.yaml, data/club_fixtures.yaml).
#[test]
fn the_installs_clubit_pinatas_and_flask_fixture_read_as_trvd_rolls_them() {
    use libretrv_content::tables::{EffectDetail, Readiness};
    let Some(root) = crate::common::install_root() else {
        return;
    };
    let install = libretrv_content::Install::open(root).unwrap();
    let content = libretrv_world::WorldContent::from_install(&install, "en").unwrap();
    let pinata = content
        .prefabs
        .get("npc/pinata_clubit")
        .expect("the Clubit piñata");
    assert_eq!(pinata.kind, CREATURE_KIND);
    assert!(pinata.tags.iter().any(|tag| tag == "clubitpinata"));
    for (mint, auto) in [
        (
            "recipe_currency_adventurine_to_clubits_01",
            "auto_clubit_create_01",
        ),
        (
            "recipe_currency_adventurine_to_clubits_02",
            "auto_clubit_create_02",
        ),
    ] {
        let recipe = content.recipes.get(mint).expect(mint);
        let results: Vec<&str> = recipe
            .results
            .iter()
            .map(|row| row.prefab.as_str())
            .collect();
        let auto = format!("item/consumable/donation/{auto}");
        assert!(results.contains(&"item/currency/clubit") && results.contains(&auto.as_str()));
    }
    for (tier, chance) in [(1, 0.01), (2, 0.02), (3, 0.03)] {
        let path = format!("abilities/fixture/flask_effect_{tier}");
        let effect = content
            .prefabs
            .get(&path)
            .and_then(|own| own.effect.as_ref());
        let Some(EffectDetail::UseTrigger(heard)) = effect.map(|effect| &effect.detail) else {
            panic!("{path}: no consume trigger");
        };
        assert!(
            heard.on_consume && (heard.chance - chance).abs() < 1e-6,
            "{path}"
        );
        assert!(
            Readiness::of_chain(&path, &content.prefabs).chain_ready(),
            "{path}"
        );
    }
}

/// The install's piñatas are each born of their throw: the world bears every item of
/// data/lootboxes.yaml's piñatas, the roster holding each creature it may bear, at its prefab's
/// own MaxHealth outside a tiered world (FACT the Spring piñata's 20, the Yaba-Nata's 15 and the
/// Pinzata's 150). Alice's Starglint
/// Pinata, thrown in the hub, lands as its creature and breaks after 20 hits for her own rolls and
/// every player's (it was thrown and gone, its creature off the roster).
#[test]
fn every_installed_pinata_is_born_of_its_throw_and_the_starglint_breaks_for_its_rolls() {
    use libretrv_world::lootbox::unborn_pinatas;
    let Some(root) = crate::common::install_root() else {
        return;
    };
    let install = libretrv_content::Install::open(root).unwrap();
    let content = Arc::new(libretrv_world::WorldContent::from_install(&install, "en").unwrap());
    assert_eq!(unborn_pinatas(&content), []);
    let mut own = (content.data.roster()).filter(|(_, mob)| mob.own_health);
    assert!(own.all(|(kind, _)| content.own_health(kind).is_some()));
    let own = |name: &str| content.own_health(content.data.find(name).unwrap());
    let healths = ["spring_pinata", "yaba_nata_pinata", "pinzata"].map(own);
    assert_eq!(healths, [Some(20.0), Some(15.0), Some(150.0)]);
    let factory = Box::new(flat_worlds(&content.blocks));
    let store = Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), factory);
    let account = t.account("Alice");
    let alice = joined_entity(&t.join(1, account), 1);
    let (now, path) = (Instant::now(), "item/pinata_starbar_notrade".to_owned());
    let (item, counter, hit) = (9_000, 1, ShotHit::Full);
    let begin = AbilityInput::Begin {
        item,
        counter,
        path,
        hit,
    };
    let (direction, container) = ([1.0, -1.0, 0.0], 0);
    let throw = AbilityInput::Throw {
        item,
        counter,
        direction,
        container,
    };
    let mut events = t.registry.ability_input(SessionId(1), begin, now);
    events.extend(t.registry.ability_input(SessionId(1), throw, now));
    for tick in 1..=25 {
        events.extend(t.registry.tick(now + TICK * tick));
    }
    let born = events.iter().find_map(|out| match &out.event {
        WorldEvent::MobSpawned(view) => Some(view.clone()),
        _ => None,
    });
    let born = born.expect("the Starglint piñata is born");
    assert_eq!(born.kind, "starglint_pinata");
    let [x, y, z] = born.position;
    let beside = (Position::new(x - 1.0, y, z), Rotation::default());
    let moved = t
        .registry
        .move_player(SessionId(1), beside.0, beside.1, [0.0; 3]);
    moved.unwrap();
    let blow = flat_hit(1_000_000);
    let mut counts = BTreeSet::new();
    for hit in 1..=20 {
        let at = now + Duration::from_secs(2) + Duration::from_millis(500 * hit);
        let struck = t
            .registry
            .strike(SessionId(1), Strike::Ability, Some(&blow), at, &|_| true);
        for out in struck.unwrap().events {
            if let WorldEvent::LootCollected(cube) = out.event {
                assert_eq!((hit, cube.owner), (20, alice), "{cube:?}");
                counts.insert(cube.count);
            }
        }
    }
    // Every player's common x10 and the thrower's x100 (lootboxes.yaml `starbarpinata`).
    assert!(counts.contains(&10) && counts.contains(&100), "{counts:?}");
}
