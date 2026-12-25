//! Kill loot, and experience by tier, class level and zone.

use super::*;

/// A dead mob settles once. Its killer gets the kill and its own roll of the mob's tags wherever
/// it stands. Each other player within the mob's 0x4E f19 gets its own roll and no kill. A
/// `noloot` mob gives nothing. A mob that carries `lairchest`, as a world boss does, gives each
/// player near the lair chest's vaults.
#[test]
fn kill_credits_killer_and_glim() {
    use libretrv_content::tables::{ItemCatalog, ItemDef, LootSpec, Prefab, Prefabs};
    use libretrv_world::{abilities::AbilityInput, ability_entities::ShotHit, loot_tags::LootTags};
    const GLIM: &str = "item/crafting/warpseed";
    const CHUNKS: &str = "item/crafting/mushroomparts";
    const VAULT: &str = "item/lootbox/gearcrafting";
    // The file's rows with dice that hit: Glim at 100 %, as the mushroom chunks are.
    let file = include_str!("../../../../../data/loot_tags.yaml");
    let sure = file.replace(
        "commondrop_npc:\n  - {chance: 17,",
        "commondrop_npc:\n  - {chance: 100,",
    );
    let tables = LootTags::parse(&sure).unwrap();
    assert_eq!(tables.rolls("mushroomman")[0].chance, 100.0);
    assert_eq!(tables.rolls("commondrop_npc")[0].chance, 100.0);
    // An ordinary mob's 0x4E: a piece at 15 % for each player within 45 blocks.
    let mob_prefab = |path: &str, tags: [&str; 2]| Prefab {
        path: path.into(),
        tags: tags.map(String::from).to_vec(),
        loot: Some(LootSpec {
            count: 0.15,
            floor: 0,
            reach: 45.0,
        }),
        ..Default::default()
    };
    let mobs = [
        mob_prefab("npc/zq_mushroom", ["commondrop_npc", "mushroomman"]),
        mob_prefab("npc/zq_clone", ["commondrop_npc", "noloot"]),
        mob_prefab("npc/zq_eggkeeper", ["lairchest", "worldboss"]),
    ];
    let gem_box = format!(
        "item/lootbox/gems/{}",
        libretrv_world::data::Data::builtin().loot().gem_boxes[&8]
    );
    let stack = |path: &str| ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let shots = content_for_shots(1.0, 3.0);
    let prefabs = shots.prefabs.iter().cloned().chain(mobs.clone());
    let items = (shots.items.items.iter().cloned())
        .chain([GLIM, CHUNKS, VAULT, &gem_box].map(stack))
        .collect();
    let content = (*shots)
        .clone()
        .with_prefabs(Prefabs::from_prefabs(prefabs));
    let content = content.with_items(ItemCatalog::from_items(items));
    let content = Arc::new(content.with_loot_tags(tables));
    let mut t = harness_of(Store::open_in_memory().unwrap(), content, kits);
    let zone = ZoneLevel::new(8).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    let mut entities = Vec::new();
    for (session, name) in [(1, "Alice"), (2, "Bob")] {
        let mut seed = PlayerSeed::new(t.account(name));
        // Her bullets at their shooter's speed.
        seed.base_stats[27] = 1.0;
        let joined = t
            .registry
            .join(&mut t.store, world, SessionId(session), seed);
        entities.push(joined_entity(&joined.unwrap(), session));
    }
    let (alice, bob) = (entities[0], entities[1]);
    let mut now = Instant::now();
    t.registry.tick(now);
    let put = |t: &mut Harness, session, at: [f32; 3]| {
        let at = Position::new(at[0], at[1], at[2]);
        let moved = t
            .registry
            .move_player(SessionId(session), at, Rotation::default(), [0.0; 3]);
        moved.unwrap();
    };
    // A mob of `prefab` born beside Alice, and where it stands.
    let born = |t: &mut Harness, prefab: &Prefab, now| {
        let mut seed = mob("fae", 1.0);
        seed.prefab = Some(Arc::new(prefab.clone()));
        let spawned = t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap();
        spawned.mobs[0].position
    };
    // Each one's collected stacks by prefab, and the kills each was told it made.
    let got = |told: &[libretrv_world::Outgoing], owner| {
        let mut stacks = std::collections::BTreeMap::new();
        let mut kills = 0;
        for outgoing in told.iter().filter(|outgoing| outgoing.to == SessionId(1)) {
            match &outgoing.event {
                WorldEvent::LootCollected(cube) if cube.owner == owner => {
                    *stacks.entry(cube.prefab.clone()).or_insert(0) += cube.count;
                }
                WorldEvent::ExperienceGained {
                    player, kills: k, ..
                } if *player == owner => {
                    kills += k;
                }
                _ => {}
            }
        }
        (
            stacks.get(GLIM).copied(),
            stacks.get(CHUNKS).copied(),
            kills,
            stacks,
        )
    };
    // 1. Alice kills a mushroom man with Bob 20 blocks off: each gets its own Glim and chunks,
    // and only Alice the kill.
    let at = born(&mut t, &mobs[0], now);
    put(&mut t, 1, at);
    put(&mut t, 2, [at[0] + 20.0, at[1], at[2]]);
    now += Duration::from_millis(100);
    let strike = |t: &mut Harness, now| {
        let struck = t
            .registry
            .strike(SessionId(1), Strike::Ability, Some(&BLOW), now, &everyone);
        struck.unwrap().events
    };
    let told = strike(&mut t, now);
    let (glim, chunks, kills, _) = got(&told, alice);
    assert_eq!(
        (glim, chunks.is_some(), kills),
        (Some(1), true, 1),
        "{told:?}"
    );
    let (glim, chunks, kills, _) = got(&told, bob);
    assert_eq!(
        (glim, chunks.is_some(), kills),
        (Some(1), true, 0),
        "{told:?}"
    );
    // 2. A noloot mob gives nobody anything.
    now += Duration::from_millis(500);
    let at = born(&mut t, &mobs[1], now);
    put(&mut t, 1, at);
    now += Duration::from_millis(100);
    let told = strike(&mut t, now);
    let cube = |outgoing: &libretrv_world::Outgoing| {
        matches!(
            outgoing.event,
            WorldEvent::LootCollected(_) | WorldEvent::LootSpawned(_)
        )
    };
    assert!(!told.iter().any(cube), "{told:?}");
    // 3. A world boss's lair chest rows: each player near gets its vaults.
    now += Duration::from_millis(500);
    let at = born(&mut t, &mobs[2], now);
    put(&mut t, 1, at);
    put(&mut t, 2, [at[0] + 20.0, at[1], at[2]]);
    now += Duration::from_millis(100);
    let told = strike(&mut t, now);
    let row = LootTags::builtin().rolls("lairchest");
    let [low, high] = row
        .iter()
        .find_map(|row| row.items.get(VAULT))
        .copied()
        .unwrap();
    for owner in [alice, bob] {
        let vaults = got(&told, owner).3.get(VAULT).copied().unwrap_or(0);
        assert!((low..=high).contains(&vaults), "{told:?}");
    }
    // 4. Alice's bullet kills a mushroom man after she went 60 blocks off, past its f19: she
    // still gets its Glim and the kill, at the tick that lands it.
    now += Duration::from_millis(500);
    let at = born(&mut t, &mobs[0], now);
    put(&mut t, 2, [at[0] + 200.0, at[1], at[2]]);
    put(&mut t, 1, [at[0] - 4.0, at[1], at[2]]);
    let begin = AbilityInput::Begin {
        item: 77,
        counter: 1,
        path: SHOOTER.into(),
        hit: ShotHit::Full,
    };
    let fired = AbilityInput::Shot {
        counter: 1,
        origin: [at[0] - 4.0, at[1] + 0.5, at[2]],
        direction: [1.0, 0.0, 0.0],
    };
    let mut told = Vec::new();
    for (ms, input) in [(10, begin), (20, fired)] {
        let input = t
            .registry
            .ability_input(SessionId(1), input, now + Duration::from_millis(ms));
        assert_eq!(got(&input, alice).2, 0, "{input:?}");
    }
    put(&mut t, 1, [at[0] - 60.0, at[1], at[2]]);
    for ms in (40..=600).step_by(40) {
        told.extend(t.registry.tick(now + Duration::from_millis(ms)));
    }
    let (glim, _, kills, _) = got(&told, alice);
    assert_eq!((glim, kills), (Some(1), 1), "{told:?}");
    // With an install, a served mob carries each mob drop row's tag, and the rows' items are its.
    let Some(root) = install_root() else {
        return;
    };
    let install = libretrv_content::Install::open(root).expect("the install opens");
    let content = libretrv_world::WorldContent::from_install(&install, "en").unwrap();
    assert_eq!(content.unserved_mob_drops(), Vec::<&str>::new());
    for tag in libretrv_world::MOB_DROPS {
        for row in content.loot_tags.rolls(tag) {
            assert!(
                row.items
                    .keys()
                    .all(|item| content.items.get(item).is_some()),
                "{tag}"
            );
        }
    }
}

/// A gem world's gem boxes are its element's (data/loot.yaml `gem_box_colours`). A world boss
/// killed in a level-12 Drowned World gives its killer the level's tier in water, `tier9_blue`.
/// Its adventure "Collect Water Gem Boxes" counts that box (itemacquired of `tier3_blue` to
/// `tier12_blue`). Captured: every gem box of the two Drowned World visits was blue, 11
/// `tier9_blue` at level 12. The same kill in an adventure world gives the generic box.
#[test]
fn drowned_boss_drops_gem_box() {
    use libretrv_content::tables::{ItemCatalog, ItemDef, LootSpec, Prefab, Prefabs};
    use libretrv_world::loot_tags::LootTags;
    use libretrv_world::worlds::adventure2::WorldKey;
    let level = ZoneLevel::new(12).unwrap();
    // The file's rows, the lair chest's gem box sure, as every world boss carries `lairchest`.
    let file = include_str!("../../../../../data/loot_tags.yaml");
    let row = "{zones: [4, 15], chance: 65, gem_box: [1, 1]}";
    assert!(file.contains(row));
    let tables = LootTags::parse(&file.replace(row, "{zones: [4, 15], gem_box: [1, 1]}")).unwrap();
    let boss = Prefab {
        path: "npc/zq_worldboss".into(),
        tags: ["lairchest", "worldboss"].map(String::from).to_vec(),
        loot: Some(LootSpec {
            count: 0.15,
            floor: 0,
            reach: 45.0,
        }),
        ..Default::default()
    };
    let boxes = [
        "item/lootbox/gems/tier9_blue",
        "item/lootbox/gems/tier9_generic",
    ];
    let stack = |path: &str| ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let base = content();
    let items = (base.items.items.iter().cloned()).chain(boxes.map(stack));
    let content = (*base)
        .clone()
        .with_prefabs(Prefabs::from_prefabs([boss.clone()]));
    let content = content.with_items(ItemCatalog::from_items(items.collect()));
    let content = Arc::new(content.with_loot_tags(tables));
    // The gem boxes the boss's killer collects, in a Drowned World or an adventure world.
    let gem_boxes = |drowned: bool| {
        let flat = flat_worlds(&content.blocks);
        let blocks = content.blocks.clone();
        let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
            let mut setup = flat.setup(spec)?;
            if let Some(mut world) = spec.tier {
                if drowned {
                    world =
                        TierWorld::adventure2(WorldKey::of("drowned").unwrap(), level, world.seed);
                }
                let ground = AdventureGround::new(world, template())?;
                let spawn = ground.spawn_column();
                let origin = libretrv_world::column_origin(spawn[0], spawn[1]);
                let set = ColumnSet::adventure(ground, [origin])?;
                setup.generator = Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?);
            }
            Ok(setup)
        });
        let store = Store::open_in_memory().unwrap();
        let mut t = Harness::with_options(store, Arc::clone(&content), factory, options());
        let world = t.registry.fixed_tier_world(&mut t.store, level).unwrap();
        let alice = PlayerSeed::new(t.account("Alice"));
        let joined = t.registry.join(&mut t.store, world, SessionId(1), alice);
        let alice = joined_entity(&joined.unwrap(), 1);
        let now = Instant::now();
        t.registry.tick(now);
        let mut seed = mob("fae", 1.0);
        seed.prefab = Some(Arc::new(boss.clone()));
        let at = t
            .registry
            .spawn_mobs(SessionId(1), seed, 1, now)
            .unwrap()
            .mobs[0]
            .position;
        step(&mut t, at);
        let later = now + Duration::from_millis(100);
        let struck =
            t.registry
                .strike(SessionId(1), Strike::Ability, Some(&BLOW), later, &everyone);
        let mut found = std::collections::BTreeMap::new();
        for outgoing in struck.unwrap().events {
            if let WorldEvent::LootCollected(cube) = outgoing.event
                && cube.owner == alice
                && cube.prefab.starts_with("item/lootbox/gems/")
            {
                *found.entry(cube.prefab).or_insert(0) += cube.count;
            }
        }
        found
            .into_iter()
            .map(|(prefab, count)| (prefab, count > 0))
            .collect::<Vec<_>>()
    };
    assert_eq!(gem_boxes(true), [(boxes[0].to_owned(), true)]);
    assert_eq!(gem_boxes(false), [(boxes[1].to_owned(), true)]);
}

/// The weekday Daily Bonus and an event's loot at a kill (data/loot.yaml `daily_bonus`,
/// `Registry::set_holiday_loot`). A mob's sure Radiant Shard comes once on a Monday. It comes
/// twice on a Tuesday, whose `LootTable_Global_Tues` doubles them, or on a Monday of a Bonus
/// Week. With an event's rows on, its box falls beside them, and Magic Find's tries are noted for
/// the counter.
#[test]
fn tuesday_kill_rolls_day_table() {
    use libretrv_content::tables::{ItemCatalog, ItemDef, LootSpec, Prefab, Prefabs};
    use libretrv_world::loot_tags::LootTags;
    use libretrv_world::{Act, Bonuses};
    const SHARD: &str = "item/crafting/radiantshard";
    const PLUMED: &str = "item/lootbox/event/november2023";
    // Monday 2026-11-23, 12:00 UTC, and the Tuesday after.
    const MONDAY: i64 = 1_795_435_200_000;
    const TUESDAY: i64 = MONDAY + 86_400_000;
    let rows = "zq_day: [{items: {item/crafting/radiantshard: [1, 1]}}]\n\
                zq_event: [{items: {item/lootbox/event/november2023: [1, 1]}}]";
    let tables = LootTags::parse(rows).unwrap();
    let event = tables.rolls("zq_event").to_vec();
    // A mob that always deals one piece.
    let prefab = Prefab {
        path: "npc/zq_digger".into(),
        tags: vec!["zq_day".into()],
        loot: Some(LootSpec {
            count: 1.0,
            floor: 0,
            reach: 45.0,
        }),
        ..Default::default()
    };
    let stack = |path: &str| ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let shots = content_for_shots(1.0, 3.0);
    let prefabs = shots.prefabs.iter().cloned().chain([prefab.clone()]);
    let items = (shots.items.items.iter().cloned())
        .chain([SHARD, PLUMED].map(stack))
        .collect();
    let mut content = (*shots)
        .clone()
        .with_prefabs(Prefabs::from_prefabs(prefabs))
        .with_items(ItemCatalog::from_items(items))
        .with_loot_tags(tables);
    // The install names Tuesday's global table (prefabs/loot/dailybonus f4).
    content.daily_bonus.tables = [(1, vec!["LootTable_Global_Tues".to_owned()])].into();
    let mut t = harness_of(Store::open_in_memory().unwrap(), Arc::new(content), kits);
    let zone = ZoneLevel::new(8).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    let seed = PlayerSeed::new(t.account("Alice"));
    let joined = t.registry.join(&mut t.store, world, SessionId(1), seed);
    let alice = joined_entity(&joined.unwrap(), 1);
    let mut now = Instant::now();
    t.registry.tick(now);
    // Alice kills a mob at `wall`: her collected stacks by prefab, and the pieces noted dealt.
    let kill = |t: &mut Harness, now: Instant, wall: i64| {
        t.registry.set_wall_clock(now, wall);
        let mut seed = mob("fae", 1.0);
        seed.prefab = Some(Arc::new(prefab.clone()));
        let spawned = t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap();
        let at = spawned.mobs[0].position;
        let at = Position::new(at[0], at[1], at[2]);
        let moved = (t.registry).move_player(SessionId(1), at, Rotation::default(), [0.0; 3]);
        moved.unwrap();
        let later = now + Duration::from_millis(100);
        let struck =
            t.registry
                .strike(SessionId(1), Strike::Ability, Some(&BLOW), later, &everyone);
        let mut got = std::collections::BTreeMap::new();
        for outgoing in struck.unwrap().events {
            if let WorldEvent::LootCollected(cube) = &outgoing.event
                && cube.owner == alice
            {
                *got.entry(cube.prefab.clone()).or_insert(0) += cube.count;
            }
        }
        let dealt: u32 = (t.registry.take_acts().into_iter())
            .filter_map(|(_, act)| match act {
                Act::PiecesDealt { pieces, .. } => Some(pieces),
                _ => None,
            })
            .sum();
        (got.get(SHARD).copied(), got.get(PLUMED).copied(), dealt)
    };
    assert_eq!(kill(&mut t, now, MONDAY), (Some(1), None, 1));
    now += Duration::from_secs(1);
    assert_eq!(kill(&mut t, now, TUESDAY), (Some(2), None, 1));
    now += Duration::from_secs(1);
    t.registry.set_bonuses(Bonuses {
        every_day: true,
        ..Bonuses::default()
    });
    assert_eq!(kill(&mut t, now, MONDAY), (Some(2), None, 1));
    t.registry.set_bonuses(Bonuses::default());
    t.registry.set_holiday_loot(event);
    now += Duration::from_secs(1);
    assert_eq!(kill(&mut t, now, MONDAY), (Some(1), Some(1), 1));
}

/// Experience by tier in a zone level 12 world, with Alice's class at level 22, which counts zone
/// level 8, the highest it is recommended for, with its difficulty pay, and Bob's and Carol's at
/// 30, which count 12.
#[test]
fn experience_by_tier_and_level() {
    use libretrv_world::data::{Data, Xp};
    use libretrv_world::{abilities::AbilityInput, ability_entities::ShotHit};
    let data = Data::builtin();
    let xp = tuning().xp.clone();
    let (eight, zone) = (ZoneLevel::new(8).unwrap(), ZoneLevel::new(12).unwrap());
    assert_eq!(ZoneLevel::highest_for_class(22), eight);
    assert!(ZoneLevel::highest_for_class(30) >= zone);
    assert!(xp.kill[8] < xp.kill[12] && xp.lair[8] < xp.lair[12]);
    // Alice's step from zone level 8 is the most difficulty pays.
    assert_eq!(
        xp.above.factor(zone, eight, data.mob_tiers()),
        xp.above.most
    );
    // What `row` pays at `at` in the zone level 12 world, `times` over, slowed by `xp`.
    let pay = |xp: &Xp, row: [u32; 16], at: ZoneLevel, times: f64| {
        let above = xp.above.factor(zone, at, data.mob_tiers());
        xp.slowed(f64::from(row[usize::from(at.get())]) * times * above)
    };
    // 1. Alice's bullet kills a mob after she went 60 blocks off, past loot.yaml's near.reach,
    // with Bob 20 blocks from it and Carol far off.
    let (mut t, [alice, bob, carol]) = xp_world(Arc::clone(data));
    let mut now = Instant::now();
    t.registry.tick(now);
    let spawned = t.registry.spawn_mobs(SessionId(1), mob("fae", 1.0), 1, now);
    let at = spawned.unwrap().mobs[0].position;
    for (session, x, z) in [(1, -4.0, 0.0), (2, 0.0, 20.0), (3, 200.0, 0.0)] {
        put(&mut t, session, [at[0] + x, at[1], at[2] + z]);
    }
    let begin = AbilityInput::Begin {
        item: 77,
        counter: 1,
        path: SHOOTER.into(),
        hit: ShotHit::Full,
    };
    let fired = AbilityInput::Shot {
        counter: 1,
        origin: [at[0] - 4.0, at[1] + 0.5, at[2]],
        direction: [1.0, 0.0, 0.0],
    };
    for (ms, input) in [(10, begin), (20, fired)] {
        now += Duration::from_millis(ms);
        let input = t.registry.ability_input(SessionId(1), input, now);
        assert!(grants(&input, alice).is_empty(), "{input:?}");
    }
    put(&mut t, 1, [at[0] - 60.0, at[1], at[2]]);
    let mut told = Vec::new();
    for ms in (40..=600).step_by(40) {
        told.extend(t.registry.tick(now + Duration::from_millis(ms)));
    }
    assert_eq!(grants(&told, alice), [(pay(&xp, xp.kill, eight, 1.0), 1)]);
    assert_eq!(grants(&told, bob), [(pay(&xp, xp.kill, zone, 1.0), 0)]);
    assert!(grants(&told, carol).is_empty(), "{told:?}");
    // 2. The lair, at the file's pace, with uncapped clears and at a slowdown of 1.
    let uncapped = Xp {
        cap_clears: false,
        ..xp.clone()
    };
    let official = Xp {
        slowdown: 1.0,
        ..xp.clone()
    };
    for paced in [xp.clone(), uncapped, official] {
        let with = Arc::new(Data::clone(data).with_xp(paced.clone()).unwrap());
        let (mut t, [alice, bob, carol]) = xp_world(with);
        let placed = [(1, 1.5, 0.0), (2, 0.0, 2.5), (3, 0.0, 20.0)];
        let (struck, after) = lair_cleared(&mut t, &placed, now);
        for (player, counted, kills) in [(alice, eight, 1), (bob, zone, 0), (carol, zone, 0)] {
            let boss = (pay(&paced, paced.kill, counted, paced.boss.lair), kills);
            let got = grants(&struck, player);
            assert!(got.contains(&boss), "{paced:?} {got:?}");
            assert!(got.iter().all(|&(_, k)| k == kills || player == alice));
        }
        let alice_counts = if paced.cap_clears { eight } else { zone };
        let clear = |at| (pay(&paced, paced.lair, at, 1.0), 0);
        assert_eq!(grants(&after, alice), [clear(alice_counts)], "{paced:?}");
        assert_eq!(grants(&after, bob), [clear(zone)], "{paced:?}");
        assert!(grants(&after, carol).is_empty(), "{after:?}");
        if paced.slowdown == 1.0 {
            let tripled = (f64::from(xp.lair[8]) * xp.above.most).round() as u32;
            assert_eq!(grants(&after, alice), [(tripled, 0)]);
        }
    }
}

/// Difficulty pay (tuning.yaml `xp.above`). A kill of a class at level 20, whose zone is Uber 4, in
/// an Uber 6 world pays its Uber 4 kill times sqrt(450,000 / 93,000). Those are the ordinary mobs'
/// health there and at Uber 4. Bob's class at 25, whose zone is above the world's, gets its kill at *
/// 1.
#[test]
fn overlevel_kill_pays_sqrt_step() {
    use libretrv_world::data::Data;
    let (data, xp) = (Data::builtin(), &tuning().xp);
    let (uber_4, uber_6) = (ZoneLevel::new(7).unwrap(), ZoneLevel::new(9).unwrap());
    assert_eq!(ZoneLevel::highest_for_class(20), uber_4);
    assert!(ZoneLevel::highest_for_class(25) > uber_6);
    let healths = (data.mob_tier(uber_4).health, data.mob_tier(uber_6).health);
    assert_eq!(healths, (93_000.0, 450_000.0));
    let (mut t, [alice, bob, carol]) = xp_world_at(Arc::clone(data), uber_6, [20, 25, 20]);
    let now = Instant::now();
    t.registry.tick(now);
    let spawned = t.registry.spawn_mobs(SessionId(1), mob("fae", 1.0), 1, now);
    let at = spawned.unwrap().mobs[0].position;
    for (session, x) in [(1, -1.0), (2, 1.0), (3, 200.0)] {
        put(&mut t, session, [at[0] + x, at[1], at[2]]);
    }
    let mut told = t
        .registry
        .kill_mobs(SessionId(1), 4.0, false, now)
        .unwrap()
        .events;
    for ms in (40..=400).step_by(40) {
        told.extend(t.registry.tick(now + Duration::from_millis(ms)));
    }
    let stepped = f64::from(xp.kill[7]) * (450_000.0_f64 / 93_000.0).sqrt();
    assert_eq!(grants(&told, alice), [(xp.slowed(stepped), 1)]);
    assert_eq!(grants(&told, bob), [(xp.slowed(f64::from(xp.kill[9])), 0)]);
    assert!(grants(&told, carol).is_empty(), "{told:?}");
}

/// Difficulty pay looks at most `tiers` (3) zone levels up and pays at most `most` (3). A class
/// 27's zone is Uber 8. An adventure's completion of two lair clears four levels above it pays
/// its Uber 8 clears times sqrt(Uber 11's health / Uber 8's), not Uber 12's. Four above a class
/// 22's, Uber 5, pays * 3.
#[test]
fn high_tier_adventure_is_capped() {
    use libretrv_world::data::Data;
    let (data, xp) = (Data::builtin(), &tuning().xp);
    let level = |level| ZoneLevel::new(level).unwrap();
    let (uber_5, uber_8) = (level(8), level(11));
    assert_eq!(ZoneLevel::highest_for_class(27), uber_8);
    assert_eq!(ZoneLevel::highest_for_class(22), uber_5);
    let (mut t, [alice, bob, _]) = xp_world_at(Arc::clone(data), level(12), [27, 22, 30]);
    let health = |at| data.mob_tier(level(at)).health;
    let third = (health(14) / health(11)).sqrt();
    assert!(third < xp.above.most && (health(15) / health(11)).sqrt() > xp.above.most);
    let told = t
        .registry
        .grant_lair_experience(SessionId(1), Some(level(15)), 2.0);
    let paid = f64::from(xp.lair[11]) * 2.0 * third;
    assert_eq!(grants(&told, alice), [(xp.slowed(paid), 0)]);
    let told = t
        .registry
        .grant_lair_experience(SessionId(2), Some(level(12)), 2.0);
    let paid = f64::from(xp.lair[8]) * 2.0 * xp.above.most;
    assert_eq!(grants(&told, bob), [(xp.slowed(paid), 0)]);
}

/// A zone level 12 world of the made-up lairs ([`xp_world_at`]), every class of Alice's at level
/// 22 and of Bob's and Carol's at 30.
fn xp_world(data: Arc<libretrv_world::data::Data>) -> (Harness, [EntityId; 3]) {
    xp_world_at(data, ZoneLevel::new(12).unwrap(), [22, 30, 30])
}

/// A world of zone level `zone` of the made-up lairs, with [`content_for_shots`]' shooters and
/// `data`, its lairs' bosses all bosses (no Cursed Skulls), and Alice, Bob and Carol in it, every
/// class of each at its level of `levels`.
fn xp_world_at(
    data: Arc<libretrv_world::data::Data>,
    zone: ZoneLevel,
    levels: [u32; 3],
) -> (Harness, [EntityId; 3]) {
    use libretrv_world::data::{Data, SkullShares};
    let mut content = Arc::unwrap_or_clone(content_for_shots(1.0, 3.0));
    content.data = Arc::new(Data::clone(&data).with_skulls(SkullShares::NONE));
    let mut t = harness_of(Store::open_in_memory().unwrap(), Arc::new(content), kits);
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    let classes: Vec<_> = (t.registry.content().classes.iter())
        .map(|class| class.id)
        .collect();
    let mut players = [EntityId(0); 3];
    let named = [(1, "Alice"), (2, "Bob"), (3, "Carol")]
        .into_iter()
        .zip(levels);
    for ((session, name), level) in named {
        let progress = classes
            .iter()
            .map(|&class| (class, libretrv_world::Progress::at(level, 0)));
        let mut seed = PlayerSeed::new(t.account(name)).with_progress(progress.collect());
        // Its bullets at their shooter's speed.
        seed.base_stats[27] = 1.0;
        let joined = t
            .registry
            .join(&mut t.store, world, SessionId(session), seed);
        players[usize::try_from(session).unwrap() - 1] = joined_entity(&joined.unwrap(), session);
    }
    (t, players)
}
