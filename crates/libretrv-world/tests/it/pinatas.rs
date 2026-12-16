//! Piñatas: a throw bears one where its item may be used, which breaks after its hits and drops
//! its rolls for those near it and its thrower; the hub's loot notices on their cadence. Made-up
//! prefabs and rolls; the creature stands at the roster's Spring Piñata path, the roster being
//! built in.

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
use libretrv_world::{
    EntityId, ItemStack, LootCube, LootDrop, MobKind, Position, Rotation, SessionId, Strike,
    WorldEvent,
};

use crate::common::*;

const THROWN: &str = "item/zq_pinata";
const BULLET: &str = "abilities/zq_pinata_projectile";
const CREATURE: &str = "npc/pinata_spring";

/// Every player's rolls and the thrower's own, each sure to hit, as the Primal Paragon Piñata's
/// are laid out (data/lootboxes.yaml `prestigepinata`): an egg, a common, and the thrower's
/// "2 Mount" apart.
const ROLLS: &str = "
split: {common: 86, uncommon: 13, rare: 1}
amounts: {src: ours, material: {common: [1, 1], uncommon: [1, 1], rare: [1, 1]}, other: [1, 1]}
tables: {}
pinatas:
  src: ours
  others: 7
  tags:
    zq_pinata:
      src: ours
      items: [item/zq_pinata]
      anyone: [{p: 100, item: item/zq_egg}, {p: 100, item: item/zq_anyone, n: [20, 20]}]
      thrower:
        - {p: 100, item: item/zq_thrower, n: [140, 140]}
        - {p: 100, item: item/zq_mount, n: [2, 2], apart: true}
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
    let named = |path: &str, key: &str| ItemDef {
        name_key: key.into(),
        ..material(path)
    };
    let items = ItemCatalog::from_items(vec![
        ItemDef {
            requirements: vec![hub_only],
            ..ItemDef::new(THROWN)
        },
        material("item/zq_egg"),
        material("item/zq_anyone"),
        material("item/zq_thrower"),
        material("item/zq_mount"),
        // Named out of their paths' order.
        named("item/zq_named1", "zq_c_name"),
        named("item/zq_named2", "zq_a_name"),
        named("item/zq_named3", "zq_b_name"),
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

/// Alice (session 1) throws a piñata in the hub, the players of `offsets` stand that far along x
/// from where it is born, and she hits it 20 times: the cubes she is told of, in order, and who
/// gained experience. Nothing falls before the 20th hit.
fn throw_and_break(t: &mut Harness, offsets: &[(u64, f32)]) -> (Vec<LootCube>, BTreeSet<EntityId>) {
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
    for &(session, dx) in offsets {
        let (at, facing) = (Position::new(x + dx, y, z), Rotation::default());
        let moved = t
            .registry
            .move_player(SessionId(session), at, facing, [0.0; 3]);
        moved.unwrap();
    }
    let blow = flat_hit(1_000_000);
    let (mut cubes, mut gained) = (Vec::new(), BTreeSet::new());
    for hit in 1..=20 {
        let at = now + Duration::from_secs(2) + Duration::from_millis(500 * hit);
        let struck = t
            .registry
            .strike(SessionId(1), Strike::Ability, Some(&blow), at, &|_| true);
        for out in struck.unwrap().events {
            match out.event {
                WorldEvent::LootCollected(cube) if out.to == SessionId(1) => {
                    assert_eq!(hit, 20, "a cube before the 20th hit");
                    cubes.push(cube);
                }
                WorldEvent::ExperienceGained { player, .. } => {
                    gained.insert(player);
                }
                _ => {}
            }
        }
    }
    (cubes, gained)
}

/// One throw with 3 bystanders (pinatas §5): Bob, Carol and Dave, near, get the egg first, then
/// the anyone common of 20, in the world's player order; Alice, the thrower, last, her anyone
/// rolls, her common of 140 and the mount as two cubes of 1; Erin, 60 blocks off, beyond the
/// creature's reach (loot.yaml's `near.reach`, it having no 0x4E), none. Every cube appears at the
/// centre of the block it broke in, and its kill's experience is Alice's alone.
#[test]
fn one_throw_drops_for_three_bystanders_then_the_thrower_at_the_block_centre() {
    let content = pinata_content();
    let factory = Box::new(flat_worlds(&content.blocks));
    let mut t = Harness::with_factory(Store::open_in_memory().unwrap(), content, factory);
    let mut players = Vec::new();
    for (session, name) in [
        (1, "Alice"),
        (2, "Bob"),
        (3, "Carol"),
        (4, "Dave"),
        (5, "Erin"),
    ] {
        let account = t.account(name);
        players.push(joined_entity(&t.join(session, account), session));
    }
    let offsets = [(1, -1.0), (2, 3.0), (3, -2.0), (4, 1.5), (5, 60.0)];
    let (cubes, gained) = throw_and_break(&mut t, &offsets);
    let [alice, bob, carol, dave, _] = players[..] else {
        unreachable!()
    };
    let got: Vec<_> = (cubes.iter())
        .map(|cube| (cube.owner, cube.prefab.as_str(), cube.count))
        .collect();
    let bystander = |who| [(who, "item/zq_egg", 1), (who, "item/zq_anyone", 20)];
    let thrower = [
        (alice, "item/zq_egg", 1),
        (alice, "item/zq_anyone", 20),
        (alice, "item/zq_thrower", 140),
        (alice, "item/zq_mount", 1),
        (alice, "item/zq_mount", 1),
    ];
    let wanted = [bystander(bob), bystander(carol), bystander(dave)].concat();
    assert_eq!(got, [&wanted[..], &thrower].concat());
    let at = cubes[0].at;
    let centred = |v: f32| (v - 0.5).rem_euclid(1.0) == 0.0;
    assert!(centred(at.x) && centred(at.y) && centred(at.z), "{at:?}");
    assert!(cubes.iter().all(|cube| cube.at == at));
    assert_eq!(gained, BTreeSet::from([alice]));
}

/// Nine players in range (pinatas §5.2): Alice throws among eight others, and seven of them,
/// drawn, get their rolls, then Alice.
#[test]
fn with_nine_in_range_seven_others_are_drawn_then_the_thrower() {
    let content = pinata_content();
    let factory = Box::new(flat_worlds(&content.blocks));
    let mut t = Harness::with_factory(Store::open_in_memory().unwrap(), content, factory);
    let mut players = Vec::new();
    for session in 1..=9 {
        let account = t.account(&format!("Player{session}"));
        players.push(joined_entity(&t.join(session, account), session));
    }
    let offsets: Vec<(u64, f32)> = (1..=9).map(|session| (session, session as f32)).collect();
    let (cubes, _) = throw_and_break(&mut t, &offsets);
    let mut looters: Vec<EntityId> = Vec::new();
    for cube in &cubes {
        if looters.last() != Some(&cube.owner) {
            looters.push(cube.owner);
        }
    }
    let alice = players[0];
    assert_eq!(looters.len(), 8, "{looters:?}");
    assert_eq!(looters.last(), Some(&alice));
    let others: BTreeSet<EntityId> = looters[..7].iter().copied().collect();
    assert_eq!(others.len(), 7);
    assert!(others.iter().all(|other| players[1..].contains(other)));
}

/// The hub's loot notices go on Alice's own cadence of tuning.yaml's `loot.notice_every` from her
/// start (pinatas §5.1): three items within 2 s give one notice at its next tick, sorted by name
/// key; one more half a period later waits for the tick after, not a period after it came.
#[test]
fn the_hubs_notices_batch_on_a_fixed_cadence_sorted_by_name_key() {
    let content = pinata_content();
    let every = content.data.tuning().loot.notice_every;
    let factory = Box::new(flat_worlds(&content.blocks));
    let mut t = Harness::with_factory(Store::open_in_memory().unwrap(), content, factory);
    let account = t.account("Alice");
    t.join(1, account);
    let hub = t.registry.hub().unwrap();
    let at = t.hub().player(SessionId(1)).unwrap().position;
    let start = Instant::now();
    let ms = Duration::from_millis;
    let mut dropped = [(1, ms(300)), (2, ms(1000)), (3, ms(1800)), (1, ms(3000))]
        .into_iter()
        .peekable();
    let mut noticed = Vec::new();
    for tick in 0..=120 {
        let now = TICK * tick;
        while let Some((n, when)) = dropped.next_if(|(_, when)| *when <= now) {
            let items = vec![ItemStack::new(format!("item/zq_named{n}"), 1)];
            let owner = SessionId(1);
            let drop = LootDrop { owner, at, items };
            t.registry.drop_loot(hub, drop, start + when).unwrap();
        }
        for out in t.registry.tick(start + now) {
            if let WorldEvent::LootNoticed { items } = out.event {
                noticed.push((now, items));
            }
        }
    }
    let entry = |key: &str| (key.to_owned(), 1, false);
    let first = ["zq_a_name", "zq_b_name", "zq_c_name"].map(entry).to_vec();
    let ticks = |due: Duration| due.as_nanos().div_ceil(TICK.as_nanos());
    let tick_at = |due| TICK * u32::try_from(ticks(due)).unwrap();
    let second = (tick_at(every * 2), vec![entry("zq_c_name")]);
    assert_eq!(noticed, [(tick_at(every), first), second]);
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
        cubes.contains(&(alice, "item/zq_thrower".to_owned(), 140)),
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
/// Pinzata's 150), and the Primal Paragon Piñata's reach and commons. Alice's Starglint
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
    // The Primal Paragon Piñata's reach, its 0x4E f19 (FACT 45), and its commons, every row kept.
    let prestige = content.prefabs.get("npc/pinata_prestige");
    let reach = prestige.and_then(|own| own.loot).map(|loot| loot.reach);
    assert_eq!(reach, Some(45.0));
    let tables = content.lootboxes.tables();
    let rows = |name: &str| tables.get(name).map(|table| table.rows.len());
    assert_eq!(rows("pinata_prestige_anyone"), Some(5));
    assert_eq!(rows("pinata_prestige_thrower"), Some(5));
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
