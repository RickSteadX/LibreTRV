//! The Drowned World's larges, crews, swarms and bosses, and a Skylands lair's crew.

use super::*;

/// A level 12 Drowned World's first hex of a zone of `biome` in the map's rings that stands the
/// room as the Large `kit`. It has two more NPC cells and three quest cells. Returns the dungeon,
/// and what a player beside its boss cell saw woken in the tick after.
fn a_drowned_large_woken(
    kit: &'static str,
    biome: Biome,
) -> (
    Arc<libretrv_world::dungeons::PlacedDungeon>,
    Vec<WorldEvent>,
) {
    use libretrv_world::worlds::adventure2::WorldKey;
    let npcs = [[2, 1, 2], [6, 1, 6], [3, 1, 6], [6, 1, 3]];
    let rooms = [[1, 1, 7], [7, 1, 1], [7, 1, 7]];
    let extra: Vec<(u8, [i32; 3])> = (npcs[2..].iter().map(|&at| (1, at)))
        .chain(rooms.iter().map(|&at| (3, at)))
        .collect();
    let kits = move || kits_called(kit, KitKind::Dungeon, &extra);
    let level = ZoneLevel::new(12).unwrap();
    let drowned = move |world: TierWorld| {
        let world = TierWorld::adventure2(WorldKey::of("drowned").unwrap(), level, world.seed);
        let ground = AdventureGround::new(world, template())
            .unwrap()
            .with_dungeons(kits());
        let mut hexes = (1..=12).flat_map(|ring| libretrv_world::zones::Hex::ORIGIN.ring(ring));
        let placed = |hex| ground.clone().with_placed([(hex, kit.to_owned())]);
        let of_biome = |hex| {
            let placed = placed(hex);
            let Some(dungeon) = placed.dungeons_of(hex).first().cloned() else {
                return false;
            };
            let zone = placed.zone_at(dungeon.origin[0], dungeon.origin[2]);
            zone.is_some_and(|zone| placed.recipe().zones[zone].biome == biome)
        };
        let hex = hexes.find(|&hex| of_biome(hex));
        (placed(hex.expect("a hex stands it")), hex.unwrap())
    };
    let content = content_with_chest();
    let flat = flat_worlds(&content.blocks);
    let blocks = content.blocks.clone();
    let made = drowned.clone();
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        if spec.kind == WorldKind::Adventure
            && let Some(world) = spec.tier
        {
            let (ground, _) = made(world);
            let spawn = ground.spawn_column();
            let set =
                ColumnSet::adventure(ground, [libretrv_world::column_origin(spawn[0], spawn[1])])?;
            setup.generator = Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?);
        }
        Ok(setup)
    });
    let mut t = Harness::with_options(
        Store::open_in_memory().unwrap(),
        content,
        factory,
        options(),
    );
    let world = t.registry.fixed_tier_world(&mut t.store, level).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let (ground, hex) = drowned(TierWorld::of_row(&row).unwrap());
    let dungeon = ground.dungeons_of(hex)[0].clone();
    assert_eq!(dungeon.class, KitClass::Large);
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let (boss_at, _) = dungeon.boss_spot().unwrap();
    let here = stand(boss_at);
    step(&mut t, [here[0] + 1.5, here[1], here[2]]);
    let woke = to(&t.registry.tick(Instant::now() + Duration::from_secs(1)), 1);
    (dungeon, woke)
}

/// What a Large of `kit` in a zone of `biome` woke ([`a_drowned_large_woken`]) stands by the row
/// `row`. Its boss is on its boss cell, born in the tick its boss controller is first shown, its
/// quest one of the row's bosses naming it. Two rooms stand on two of its three quest cells,
/// each one of the row's rooms, a kill's boss its quest's. A resident of the row's stands on
/// every NPC cell's column, at its integer corner, tagged `dungeon`. The boss quest's name.
fn stands_its_row(
    (kit, biome): (&'static str, Biome),
    row: &libretrv_world::dungeon_runs::KitRow,
) -> String {
    use libretrv_world::kill_quests::QuestRole;
    let (dungeon, woke) = a_drowned_large_woken(kit, biome);
    let data = libretrv_world::data::Data::builtin();
    let quests = libretrv_world::world_quests::WorldQuests::builtin();
    let prefab = |view: &MobView| data.named(&view.kind).unwrap().prefab.clone();
    let born: Vec<&MobView> = (woke.iter())
        .filter_map(|event| match event {
            WorldEvent::MobSpawned(view) => Some(&**view),
            _ => None,
        })
        .collect();
    let shown: Vec<_> = (woke.iter())
        .filter_map(|event| match event {
            WorldEvent::KillQuestShown(quest) => Some(quest),
            _ => None,
        })
        .collect();
    let totems: Vec<_> = (woke.iter())
        .filter_map(|event| match event {
            WorldEvent::QuestShown { at, name, .. } => Some((*at, name.clone())),
            _ => None,
        })
        .collect();
    let column = |at: [i32; 3]| [at[0], at[2]];
    let born_at = |at: [i32; 3]| born.iter().find(|view| column(view.home) == column(at));
    // The boss controller and its boss, in one tick.
    let (boss_at, _) = dungeon.boss_spot().unwrap();
    let [boss_quest] = shown
        .iter()
        .filter(|q| q.role == QuestRole::Boss)
        .collect::<Vec<_>>()[..]
    else {
        panic!("{shown:?}");
    };
    assert_eq!(boss_quest.at, boss_at);
    let name = boss_quest.name.clone().unwrap();
    assert!(row.bosses.contains_key(&name), "{name}");
    let kill = quests.kill_named(&name, &[]).unwrap();
    let boss = born_at(boss_at).expect("its boss");
    assert_eq!(prefab(boss), format!("npc/{}", kill.boss));
    // Two rooms on two of the three quest cells, each its quest's: a kill's boss or skulls.
    let cells_of = |wanted: Spot| {
        let spots = dungeon
            .spots()
            .into_iter()
            .filter(move |(spot, _)| *spot == wanted);
        spots.map(|(_, at)| at).collect::<Vec<[i32; 3]>>()
    };
    let lesser = (shown.iter().filter(|q| q.role == QuestRole::Lesser))
        .map(|q| (q.at, q.name.clone()))
        .chain(totems);
    let lesser: Vec<([i32; 3], Option<String>)> = lesser.collect();
    assert_eq!(lesser.len(), 2, "{shown:?}");
    let cells = cells_of(Spot::Quest);
    for (at, name) in &lesser {
        assert!(cells.contains(at), "{lesser:?} {cells:?}");
        let name = name.as_deref().unwrap();
        assert!(row.rooms.contains_key(name), "{name}");
        if let Some(kill) = quests.kill_named(name, &[]) {
            let boss = born_at(*at).expect("its lesser boss");
            assert_eq!(prefab(boss), format!("npc/{}", kill.boss));
        }
    }
    // A resident on every NPC cell, at its integer corner, of the row's.
    let npc_columns: Vec<[i32; 2]> = cells_of(Spot::Enemy).into_iter().map(column).collect();
    let residents: Vec<&&MobView> = (born.iter())
        .filter(|view| npc_columns.contains(&column(view.home)))
        .collect();
    assert_eq!(residents.len(), npc_columns.len(), "{born:?}");
    for resident in residents {
        let [x, _, z] = resident.position;
        assert_eq!([x, z], column(resident.home).map(|v| v as f32));
        let own = prefab(resident);
        assert!(
            row.residents.keys().any(|mob| own == format!("npc/{mob}")),
            "{own}"
        );
        assert!(
            resident.tags.iter().any(|tag| tag == "dungeon"),
            "{:?}",
            resident.tags
        );
    }
    name
}

/// The Drowned World's kits' book.
fn drowned_kits() -> &'static libretrv_world::dungeon_runs::KitBook {
    use libretrv_world::worlds::adventure2::WorldKey;
    let file = WorldKey::of("drowned").unwrap().file();
    file.kits.as_ref().unwrap()
}

/// In a world: a Drowned World's Large of a kit with a row (the room as rainbowtree)
/// stands its kit's crew ([`stands_its_row`]). Its boss is the wildfae king or
/// queen.
#[test]
fn large_stands_residents_and_boss() {
    let kit = ("rainbowtree", Biome::FloodHighlands);
    let name = stands_its_row(kit, &drowned_kits().rows["rainbowtree"]);
    let king = "quest_kill_wildfae_king_dungeon";
    assert!([king, "quest_kill_wildfae_queen_dungeon"].contains(&name.as_str()));
}

/// A playtest bug (captured: every held Large stood a boss controller, two rooms with quests
/// and a resident on every NPC cell). A fae Large no capture held (ziggurat) stands its zone's
/// held Large's crew ([`stands_its_row`]), not dark fae residents as mini bosses.
#[test]
fn unseen_large_stands_crew() {
    let book = drowned_kits();
    let row = book
        .row("ziggurat", KitClass::Large, Biome::FloodFae)
        .unwrap();
    assert_eq!(row.residents, book.rows["faestatue"].residents);
    stands_its_row(("ziggurat", Biome::FloodFae), &row);
}

/// A Drowned World's kit wakes when a player comes within 64 blocks of its pieces (tuning.yaml
/// `kit_wake_reach`). Captured: its 24 lair quest bosses were born with the player 47 to 76
/// blocks from the lair, median 62. So its crew stands before the player gets there. None of
/// it stands at 66 blocks, and its boss does at 60, where any other world's dungeon
/// (`wake_reach` 32) still sleeps.
#[test]
fn kit_crew_stands_before_arrival() {
    use libretrv_world::worlds::adventure2::WorldKey;
    let level = ZoneLevel::new(12).unwrap();
    // The room as rainbowtree, placed in the first hex of the map's rings that stands it.
    let drowned = move |world: TierWorld| {
        let world = TierWorld::adventure2(WorldKey::of("drowned").unwrap(), level, world.seed);
        let kits = kits_called("rainbowtree", KitKind::Dungeon, &[]);
        let ground = AdventureGround::new(world, template())
            .unwrap()
            .with_dungeons(kits);
        let placed = |hex| {
            ground
                .clone()
                .with_placed([(hex, "rainbowtree".to_owned())])
        };
        let mut hexes = (1..=6).flat_map(|ring| libretrv_world::zones::Hex::ORIGIN.ring(ring));
        let hex = hexes.find(|&hex| !placed(hex).dungeons_of(hex).is_empty());
        (placed(hex.expect("a hex stands it")), hex.unwrap())
    };
    let content = content_with_chest();
    let flat = flat_worlds(&content.blocks);
    let blocks = content.blocks.clone();
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        if let Some(world) = spec.tier {
            let (ground, _) = drowned(world);
            let spawn = ground.spawn_column();
            let origin = libretrv_world::column_origin(spawn[0], spawn[1]);
            let set = ColumnSet::adventure(ground, [origin])?;
            setup.generator = Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?);
        }
        Ok(setup)
    });
    let store = Store::open_in_memory().unwrap();
    let mut t = Harness::with_options(store, content, factory, options());
    let world = t.registry.fixed_tier_world(&mut t.store, level).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let (ground, hex) = drowned(TierWorld::of_row(&row).unwrap());
    let dungeon = ground.dungeons_of(hex)[0].clone();
    let alice = PlayerSeed::new(t.account("Alice"));
    t.registry
        .join(&mut t.store, world, SessionId(1), alice)
        .unwrap();
    // Its mobs standing with a player `off` blocks east of its pieces.
    let ([_, z0], [x1, z1]) = dungeon.extent();
    let mut now = Instant::now();
    let mut crew = |t: &mut Harness, off: i32| {
        let z = (z0 + z1) as f32 / 2.0;
        step(t, [(x1 + off) as f32 + 0.5, dungeon.origin[1] as f32, z]);
        now += Duration::from_secs(1);
        t.registry.tick(now);
        let mobs = t.instance(world).mobs();
        mobs.filter(|mob| dungeon.covers(mob.home[0], mob.home[2], 0))
            .count()
    };
    assert_eq!(crew(&mut t, 66), 0);
    assert!(crew(&mut t, 60) > 0);
}

/// In a world: a Cursed Skylands lair of a kit with a row, sited on its land. The room is
/// lair/highlands/beehive, the only kit its highland lair layer finds. It wakes its kit row's
/// crew as a player comes near: a resident on each of its NPC cells, of the row's (bee,
/// bee_firefly, shadow_knight).
#[test]
fn skylands_lair_wakes_crew() {
    use libretrv_world::worlds::adventure2::WorldKey;
    const KIT: &str = "lair/highlands/beehive";
    let level = ZoneLevel::new(8).unwrap();
    let skylands = move |world: TierWorld| {
        let world = TierWorld::adventure2(WorldKey::of("skylands").unwrap(), level, world.seed);
        let ground = AdventureGround::new(world, template())
            .unwrap()
            .with_dungeons(kits_called(KIT, KitKind::Lair, &[]));
        let mut hexes = (2..=8).flat_map(|ring| libretrv_world::zones::Hex::ORIGIN.ring(ring));
        let lair = |hex| {
            let found = ground.dungeons_of(hex);
            found
                .iter()
                .find(|d| d.class == KitClass::Lair && !d.in_air())
                .cloned()
        };
        let hex = hexes.find(|&hex| lair(hex).is_some());
        let lair = lair(hex.expect("a hex stands it")).unwrap();
        (ground, lair)
    };
    let content = content_with_chest();
    let flat = flat_worlds(&content.blocks);
    let blocks = content.blocks.clone();
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        if let Some(world) = spec.tier {
            let (ground, _) = skylands(world);
            let spawn = ground.spawn_column();
            let origin = libretrv_world::column_origin(spawn[0], spawn[1]);
            let set = ColumnSet::adventure(ground, [origin])?;
            setup.generator = Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?);
        }
        Ok(setup)
    });
    let store = Store::open_in_memory().unwrap();
    let mut t = Harness::with_options(store, content, factory, options());
    let world = t.registry.fixed_tier_world(&mut t.store, level).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let (_, lair) = skylands(TierWorld::of_row(&row).unwrap());
    let alice = PlayerSeed::new(t.account("Alice"));
    t.registry
        .join(&mut t.store, world, SessionId(1), alice)
        .unwrap();
    let ([_, z0], [x1, z1]) = lair.extent();
    let z = (z0 + z1) as f32 / 2.0;
    step(&mut t, [(x1 + 10) as f32 + 0.5, lair.origin[1] as f32, z]);
    t.registry.tick(Instant::now() + Duration::from_secs(1));
    let data = libretrv_world::data::Data::builtin();
    let file = WorldKey::of("skylands").unwrap().file();
    let row = &file.kits.as_ref().unwrap().rows[KIT];
    let column = |at: [i32; 3]| [at[0], at[2]];
    let npcs: Vec<[i32; 2]> = (lair.spots().into_iter())
        .filter(|(spot, _)| *spot == Spot::Enemy)
        .map(|(_, at)| column(at))
        .collect();
    let mobs = t.instance(world).mobs();
    let crew: Vec<&MobView> = mobs
        .filter(|mob| npcs.contains(&column(mob.home)))
        .collect();
    assert_eq!(crew.len(), npcs.len(), "{crew:?}");
    for mob in crew {
        let prefab = &data.named(&mob.kind).unwrap().prefab;
        assert!(
            row.residents
                .keys()
                .any(|kind| *prefab == format!("npc/{kind}")),
            "{prefab}"
        );
    }
}

/// A Drowned World lair whose kit runs only a swarm (davyjones: the undead pirates, 30 to
/// kill, 10 alive at most, 10 a call). Its runtime is a guess. It stands its totem on its
/// controller's cell in place of a boss, its quest the swarm.
#[test]
fn swarm_caps_live_then_boss() {
    use libretrv_world::kill_quests::{Objective, QuestRole, SWARM_TAG};
    use libretrv_world::skulls::Stage;
    use libretrv_world::worlds::adventure2::WorldKey;
    const KIT: &str = "lair/isletreasure/davyjones";
    let kits = || kits_called(KIT, KitKind::Lair, &[]);
    let level = ZoneLevel::new(12).unwrap();
    let drowned = move |world: TierWorld| {
        let world = TierWorld::adventure2(WorldKey::of("drowned").unwrap(), level, world.seed);
        let ground = AdventureGround::new(world, template())
            .unwrap()
            .with_dungeons(kits());
        let mut hexes = (1..=6).flat_map(|ring| libretrv_world::zones::Hex::ORIGIN.ring(ring));
        let placed = |hex| ground.clone().with_placed([(hex, KIT.to_owned())]);
        let hex = hexes.find(|&hex| !placed(hex).dungeons_of(hex).is_empty());
        (placed(hex.expect("a hex stands it")), hex.unwrap())
    };
    let content = content_with_chest();
    let flat = flat_worlds(&content.blocks);
    let blocks = content.blocks.clone();
    let made = drowned;
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        if spec.kind == WorldKind::Adventure
            && let Some(world) = spec.tier
        {
            let (ground, _) = made(world);
            let spawn = ground.spawn_column();
            let set =
                ColumnSet::adventure(ground, [libretrv_world::column_origin(spawn[0], spawn[1])])?;
            setup.generator = Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?);
        }
        Ok(setup)
    });
    let store = Store::open_in_memory().unwrap();
    let mut t = Harness::with_options(store, content, factory, options());
    let world = t.registry.fixed_tier_world(&mut t.store, level).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let (ground, hex) = drowned(TierWorld::of_row(&row).unwrap());
    let dungeon = ground.dungeons_of(hex)[0].clone();
    assert_eq!(dungeon.class, KitClass::Lair);
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let (boss_at, _) = dungeon.boss_spot().unwrap();
    let here = stand(boss_at);
    step(&mut t, [here[0] - 1.5, here[1], here[2]]);
    let start = Instant::now();
    let woke = to(&t.registry.tick(start + Duration::from_secs(1)), 1);
    let shown = woke.iter().find_map(|event| match event {
        WorldEvent::KillQuestShown(shown) => Some((**shown).clone()),
        _ => None,
    });
    let shown = shown.expect("its controller's quest");
    assert_eq!((shown.role, shown.at), (QuestRole::Lair, boss_at));
    let Objective::Swarm(swarm) = &shown.objective else {
        panic!("a swarm: {shown:?}");
    };
    assert_eq!(shown.name.as_deref(), Some(swarm.quest.as_str()));
    assert_eq!(
        (swarm.mob.as_str(), swarm.kills, swarm.live, swarm.call),
        ("biped_pirate_undead_melee", 30, 10, 10)
    );
    let totem = woke.iter().find_map(|event| match event {
        WorldEvent::PropSpawned {
            entity,
            prop: Prop::Skulls,
            quest: Some(quest),
            ..
        } if *quest == shown.quest => Some(*entity),
        _ => None,
    });
    let totem = totem.expect("its totem");
    let data = libretrv_world::data::Data::builtin();
    let pirate = swarm.prefab();
    let born_in = |told: &[WorldEvent]| -> Vec<MobView> {
        let born = told.iter().filter_map(|event| match event {
            WorldEvent::MobSpawned(view) if data.named(&view.kind).unwrap().prefab == pirate => {
                Some((**view).clone())
            }
            _ => None,
        });
        born.collect()
    };
    let boss = woke
        .iter()
        .any(|event| matches!(event, WorldEvent::MobSpawned(view) if view.home == boss_at));
    assert!(
        !boss && born_in(&woke).is_empty(),
        "no boss nor swarm before the start"
    );
    // The Loot key calls the first 10; every look after deaths, more, until 30 died.
    let mut now = start + Duration::from_millis(1_100);
    let mut told = to(&t.registry.use_skulls(SessionId(1), None, now).unwrap(), 1);
    let (mut born, mut counts, mut ended) = (Vec::new(), Vec::new(), Vec::new());
    for _ in 0..6 {
        let calls = told.iter().filter_map(|event| match event {
            WorldEvent::QuestChanged {
                quest,
                stage: Stage::Swarm { live, killed, .. },
                ..
            } if *quest == shown.quest => Some((live.len(), *killed)),
            _ => None,
        });
        counts.extend(calls);
        let views = born_in(&told);
        assert!(views.len() <= 10, "{} in a call", views.len());
        for view in &views {
            assert!(
                view.tags.iter().any(|tag| tag == SWARM_TAG),
                "{:?}",
                view.tags
            );
        }
        born.extend(views.into_iter().map(|view| view.entity));
        if told
            .iter()
            .any(|event| matches!(event, WorldEvent::KillQuestEnded { .. }))
        {
            ended = told;
            break;
        }
        t.registry
            .kill_mobs(SessionId(1), 12.0, false, now)
            .unwrap();
        told = Vec::new();
        for _ in 0..15 {
            now += Duration::from_millis(40);
            told.extend(to(&t.registry.tick(now), 1));
        }
    }
    assert_eq!(
        counts,
        [(10, 0), (10, 10), (10, 20)],
        "alive and killed at each call"
    );
    born.sort_unstable();
    born.dedup();
    assert_eq!(born.len(), 30, "as many born as must die");
    // The 30th death: the totem, the chest at the rewards point, then the quest's end.
    let rewards = [here[0], here[1], here[2] - 1.0];
    let gone = ended.iter().position(
        |event| matches!(event, WorldEvent::PropRemoved { entity, .. } if *entity == totem),
    );
    let chest = ended.iter().position(|event| {
        matches!(event, WorldEvent::PropSpawned { prop: Prop::Chest(_, KitClass::Lair), position, .. } if *position == rewards)
    });
    let end = ended.iter().position(|event| {
        matches!(event, WorldEvent::KillQuestEnded { quest, granted } if quest.quest == shown.quest && *granted == rewards)
    });
    let (Some(gone), Some(chest), Some(end)) = (gone, chest, end) else {
        panic!("{ended:?}");
    };
    assert!(gone < chest && chest < end, "the totem, the chest, the end");
    let credited = ended.iter().filter_map(|event| match event {
        WorldEvent::QuestCompleted { name, chest, .. } => Some((name.clone(), *chest)),
        _ => None,
    });
    let lair = Some(libretrv_world::dungeon_runs::ChestRole::Lair);
    assert_eq!(credited.collect::<Vec<_>>(), [(shown.name.clone(), lair)]);
    let instance = t.registry.instance(world).unwrap();
    assert!(instance.dungeon_cleared(dungeon.origin));
}

/// A Drowned World at zone level 12 of `kits` and `content`, its ground's dungeons those of the
/// hex `find` picks and its quest marker [`marker`]: the harness, Alice's session 1 joined, and
/// that hex's first dungeon.
fn drowned_large(
    kits: Kits,
    content: Arc<libretrv_world::WorldContent>,
    find: fn(&AdventureGround) -> Option<libretrv_world::zones::Hex>,
) -> (Harness, Arc<libretrv_world::dungeons::PlacedDungeon>) {
    use libretrv_world::worlds::adventure2::WorldKey;
    let level = ZoneLevel::new(12).unwrap();
    let drowned = move |world: TierWorld| {
        let world = TierWorld::adventure2(WorldKey::of("drowned").unwrap(), level, world.seed);
        let ground = AdventureGround::new(world, template()).unwrap();
        ground
            .with_dungeons(kits.clone())
            .with_quest_marker(marker())
    };
    let flat = flat_worlds(&content.blocks);
    let blocks = content.blocks.clone();
    let made = drowned.clone();
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        if spec.kind == WorldKind::Adventure
            && let Some(world) = spec.tier
        {
            let ground = made(world);
            let spawn = ground.spawn_column();
            let set =
                ColumnSet::adventure(ground, [libretrv_world::column_origin(spawn[0], spawn[1])])?;
            setup.generator = Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?);
        }
        Ok(setup)
    });
    let store = Store::open_in_memory().unwrap();
    let mut t = Harness::with_options(store, content, factory, options());
    let world = t.registry.fixed_tier_world(&mut t.store, level).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let ground = drowned(TierWorld::of_row(&row).unwrap());
    let hex = find(&ground).expect("a hex stands it");
    let dungeon = ground.dungeons_of(hex)[0].clone();
    assert_eq!(dungeon.class, KitClass::Large);
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    (t, dungeon)
}

/// The first hex of `ground`'s rings 1 to 6 that stands a dungeon.
fn first_large(ground: &AdventureGround) -> Option<libretrv_world::zones::Hex> {
    let mut hexes = (1..=6).flat_map(|ring| libretrv_world::zones::Hex::ORIGIN.ring(ring));
    hexes.find(|&hex| !ground.dungeons_of(hex).is_empty())
}

/// The frame of a Large's boss's death: its boss quest, its quest portals, its loot's count, and
/// where its quest's end and its chest stand in it.
struct DeathFrame {
    frame: Vec<WorldEvent>,
    loot: usize,
    quest: libretrv_world::kill_quests::KillQuest,
    portals: Vec<Prop>,
    done: usize,
    chest: usize,
}

/// `dungeon`'s boss, woken by session 1 beside it, felled by one hit (as the captured sea dragon's
/// death frame). Its frame holds, in order, its kill's experience, its loot at its death spot, its
/// quest portals and its quest's end and experience. Then its chest and the quest's rewards at the
/// chest, then the dungeon's clear.
fn felled_in_one_frame(
    t: &mut Harness,
    dungeon: &libretrv_world::dungeons::PlacedDungeon,
) -> DeathFrame {
    use libretrv_world::kill_quests::QuestRole;
    let (boss_at, _) = dungeon.boss_spot().unwrap();
    let here = stand(boss_at);
    step(t, [here[0] + 1.5, here[1], here[2]]);
    let mut now = Instant::now() + Duration::from_secs(1);
    let woke = to(&t.registry.tick(now), 1);
    let quest = woke.iter().find_map(|event| match event {
        WorldEvent::KillQuestShown(quest) if quest.role == QuestRole::Boss => {
            Some((**quest).clone())
        }
        _ => None,
    });
    let quest = quest.expect("its boss quest");
    let data = libretrv_world::data::Data::builtin();
    let row = libretrv_world::world_quests::WorldQuests::builtin()
        .kill_named(quest.name.as_deref().unwrap(), &[])
        .unwrap();
    let keeper = format!("npc/{}", row.boss);
    let boss = woke.iter().find_map(|event| match event {
        WorldEvent::MobSpawned(view) if data.named(&view.kind).unwrap().prefab == keeper => {
            Some(view.clone())
        }
        _ => None,
    });
    let boss = boss.expect("its boss");
    let [bx, by, bz] = boss.position;
    step(t, [bx + 1.5, by, bz]);
    // One hit takes its whole health.
    let felling = DamageInfo {
        health_share: 1.0,
        ..FELLING
    };
    let fell = |event: &WorldEvent| matches!(event, WorldEvent::MobHit { mob, died: true, .. } if *mob == boss.entity);
    let start = now;
    let frame = loop {
        now += Duration::from_millis(40);
        assert!(now < start + Duration::from_secs(5), "the boss lives");
        let struck = t
            .registry
            .strike(
                SessionId(1),
                Strike::Ability,
                Some(&felling),
                now,
                &everyone,
            )
            .unwrap();
        let struck = to(&struck.events, 1);
        if struck.iter().any(fell) {
            break struck;
        }
        t.registry.tick(now);
    };
    let place = |wanted: &dyn Fn(&WorldEvent) -> bool| {
        (frame.iter().position(wanted)).unwrap_or_else(|| panic!("{frame:#?}"))
    };
    let died = place(&fell);
    let xp = |event: &WorldEvent| matches!(event, WorldEvent::ExperienceGained { .. });
    let kill_xp = died + frame[died..].iter().position(xp).unwrap();
    let loot: Vec<usize> = (frame.iter().enumerate())
        .filter(|(_, event)| {
            matches!(
                event,
                WorldEvent::LootSpawned(_) | WorldEvent::LootCollected(_)
            )
        })
        .map(|(at, _)| at)
        .collect();
    let portals: Vec<(usize, Prop)> = (frame.iter().enumerate())
        .filter_map(|(at, event)| match event {
            WorldEvent::PropSpawned { prop, .. } if prop.is_portal() => Some((at, *prop)),
            _ => None,
        })
        .collect();
    let done = place(&|event| matches!(event, WorldEvent::QuestCompleted { .. }));
    let chest =
        place(&|event| matches!(event, WorldEvent::PropSpawned { prop, .. } if prop.is_chest()));
    let rewards = place(&|event| matches!(event, WorldEvent::KillQuestEnded { .. }));
    let cleared = place(&|event| *event == WorldEvent::DungeonsCleared);
    // Its loot, where its prefab gives some (the install's).
    let last = loot.last().copied().unwrap_or(kill_xp);
    assert!(!portals.is_empty(), "{frame:#?}");
    assert!(
        died < kill_xp && loot.first().is_none_or(|&at| kill_xp < at),
        "{frame:#?}"
    );
    assert!(last < portals[0].0, "{frame:#?}");
    assert!(portals[portals.len() - 1].0 < done, "{frame:#?}");
    assert!(xp(&frame[done + 1]) && done + 1 < chest, "{frame:#?}");
    assert!(chest < rewards && rewards < cleared, "{frame:#?}");
    for &at in &loot {
        let (WorldEvent::LootSpawned(cube) | WorldEvent::LootCollected(cube)) = &frame[at] else {
            unreachable!()
        };
        assert_eq!([cube.at.x, cube.at.z], [bx, bz], "{cube:?}");
    }
    let (WorldEvent::PropSpawned { position, .. }, WorldEvent::KillQuestEnded { granted, .. }) =
        (&frame[chest], &frame[rewards])
    else {
        unreachable!()
    };
    assert_eq!(granted, position);
    let dungeons = &tuning().dungeons;
    let spots = dungeon.spots();
    for (wanted, delay) in [
        (Spot::Teleporter, dungeons.teleporter_delay),
        (Spot::Exit, dungeons.quest_portal_delay),
    ] {
        let (_, at) = spots.iter().find(|(spot, _)| *spot == wanted).unwrap();
        let from = stand(*at);
        step(t, [from[0] + 0.5, from[1], from[2]]);
        let trip = t.registry.portal_trip(SessionId(1), None);
        assert_eq!(trip.map(|(_, after)| after), Some(delay), "{wanted:?}");
    }
    let portals = portals.into_iter().map(|(_, prop)| prop).collect();
    DeathFrame {
        loot: loot.len(),
        frame,
        quest,
        portals,
        done,
        chest,
    }
}

/// A Drowned World's Large, its boss of no prefab: the boss's death frame in the official
/// order, and the portals' delays ([`felled_in_one_frame`]). Its quest's end stamps the
/// marker in that frame after its rewards, unturned on its quest box. The marker is centred
/// on the floor of the box's centre, its base at the box's top (DW c7).
#[test]
fn large_ends_on_boss_death() {
    let kits = kits_called("rainbowtree", KitKind::Dungeon, &[]);
    let (mut t, dungeon) = drowned_large(kits, with_red(content_with_chest()), first_large);
    let felled = felled_in_one_frame(&mut t, &dungeon);
    let rewards = (felled.frame.iter())
        .position(|event| matches!(event, WorldEvent::KillQuestEnded { .. }))
        .unwrap();
    // The frame's first change of blocks, before its traps' clear.
    let stamped = (felled.frame.iter())
        .position(|event| matches!(event, WorldEvent::BlocksChanged(_)))
        .unwrap_or_else(|| panic!("{:#?}", felled.frame));
    assert!(rewards < stamped, "{:#?}", felled.frame);
    let WorldEvent::BlocksChanged(changes) = &felled.frame[stamped] else {
        unreachable!()
    };
    let mut cells: Vec<[i32; 3]> = changes.iter().map(|c| c.pos.to_array()).collect();
    cells.sort_unstable();
    let [x, _, z] = dungeon.box_centre();
    let base = [x, dungeon.union_box().1[1], z];
    let mut wanted: Vec<[i32; 3]> = (marker().voxels.iter())
        .map(|voxel| std::array::from_fn(|axis| base[axis] + voxel.pos[axis]))
        .collect();
    wanted.sort_unstable();
    assert_eq!(cells, wanted);
    assert_eq!(felled.portals, [Prop::Completion, Prop::Outside]);
    let WorldEvent::PropSpawned { prop, .. } = &felled.frame[felled.chest] else {
        unreachable!()
    };
    assert!(matches!(prop, Prop::Chest(_, KitClass::Large)), "{prop:?}");
    assert_eq!(
        (
            tuning().dungeons.teleporter_delay,
            tuning().dungeons.quest_portal_delay
        ),
        (Duration::from_millis(118), Duration::from_millis(101))
    );
}

/// With the game files and the archive: the sea dragon's lair (zone 8, `_base_pinzo`), on the
/// map as a Large. Its eggkeeper of its kit row falls in its death frame in order with its loot
/// at its death spot ([`felled_in_one_frame`]). It leaves its blueprint's two quest-outside
/// portals and no completion portal. It also leaves its own egg chest of 5 health (stat 2) by
/// its boss cell. Its quest names the chest, which pays a Large's stars.
#[test]
fn eggkeeper_leaves_egg_chest() {
    use libretrv_world::dungeon_runs::ChestRole;
    let (Some(kits), Some(install)) = (archive_kits(), install_root()) else {
        return;
    };
    let install = libretrv_content::Install::open(install).unwrap();
    let content = Arc::new(libretrv_world::WorldContent::from_install(&install, "en").unwrap());
    let data = libretrv_world::data::Data::builtin();
    /// The first hex of the lair zones (`flood_dragonlair`) that stands a dragon lair.
    fn lair_of(ground: &AdventureGround) -> Option<libretrv_world::zones::Hex> {
        let (layout, zones) = (ground.layout(), &ground.recipe().zones);
        let mut hexes = (0..=16).flat_map(|ring| libretrv_world::zones::Hex::ORIGIN.ring(ring));
        hexes.find(|&hex| {
            let zone = layout.zone_of(hex);
            zone.is_some_and(|zone| zones[zone].biome == Biome::FloodDragonlair)
                && (ground.dungeons_of(hex).iter()).any(|d| d.kit.name.contains("dragonlair"))
        })
    }
    let (mut t, dungeon) = drowned_large(kits, content, lair_of);
    assert!(
        dungeon.kit.name.ends_with("dragonlair_sea"),
        "{}",
        dungeon.kit.name
    );
    assert_eq!(dungeon.class, KitClass::Large);
    let felled = felled_in_one_frame(&mut t, &dungeon);
    assert!(felled.loot > 0, "{:#?}", felled.frame);
    assert_eq!(
        felled.quest.name.as_deref(),
        Some("quest_kill_egg_keeper_dungeon_water")
    );
    let own = data.prop_prefab(Prop::OwnChest(Biome::Sea, KitClass::Large, 0));
    assert_eq!(own, "gameplay/chest_quest_dragonegg_water");
    assert_eq!(felled.quest.chest_prefab.as_deref(), Some(own));
    let ours = |prop: &Prop| matches!(prop, Prop::OwnChest(_, KitClass::Large, 0));
    assert!(ours(&felled.quest.chest), "{:?}", felled.quest.chest);
    assert_eq!(felled.portals, [Prop::Outside; 2]);
    let WorldEvent::QuestCompleted { chest: role, .. } = &felled.frame[felled.done] else {
        unreachable!()
    };
    assert_eq!(*role, Some(ChestRole::Large));
    let WorldEvent::PropSpawned {
        prop,
        health,
        position,
        ..
    } = &felled.frame[felled.chest]
    else {
        unreachable!()
    };
    assert!(ours(prop), "{prop:?}");
    assert_eq!(*health, 5);
    // At its boss cell + (0.5, 0, -0.5).
    let [x, y, z] = dungeon.boss_spot().unwrap().0.map(|v| v as f32);
    assert_eq!(*position, [x + 0.5, y, z - 0.5]);
}

/// The kits of `TRV_DUNGEONS` and the dungeon archive's lairs of `TRV_DUNGEON_ARCHIVE`, read from
/// their files; `None` (after a note) where either is not set.
fn archive_kits() -> Option<Kits> {
    use libretrv_content::dungeon::{KitLimits, load_archive, load_kits};
    use libretrv_world::dungeons::FilePieces;
    let (Some(dungeons), Some(archive)) = (
        std::env::var_os("TRV_DUNGEONS"),
        std::env::var_os("TRV_DUNGEON_ARCHIVE"),
    ) else {
        eprintln!("TRV_DUNGEONS or TRV_DUNGEON_ARCHIVE is not set: skipped");
        return None;
    };
    let limits = KitLimits::DEFAULT;
    let files = || Arc::new(FilePieces::new(limits));
    let (large, _) = load_kits(std::path::Path::new(&dungeons), &limits).unwrap();
    let kinds = &libretrv_world::data::KitData::builtin().kinds;
    let (lairs, _) = load_archive(std::path::Path::new(&archive), kinds, &limits).unwrap();
    Some(Kits::new(large, files(), &[]).join(Kits::archive(lairs, files(), &[])))
}

/// With the archive: Flakbeard, the open isles' mini-boss in dragon form with no lair, stands in
/// about half the Drowned Worlds (tuning.yaml's `flakbeard.world_rate`), at most once. He stands
/// on the isles' land in a moderately open spot: every column within `open_radius` dry, bare, of
/// no dungeon and within `open_rise` of his top. He is `lair_gap` or more from every dungeon's
/// record near (captured: open so to 8 blocks, 93 from the nearest lair). No world stands a
/// dungeon of the pirate dragon lair.
#[test]
fn flakbeard_in_half_the_worlds() {
    use libretrv_world::spawner::{Ground, OpenGround, flakbeard};
    use libretrv_world::worlds::adventure2::WorldKey;
    let Some(kits) = archive_kits() else {
        return;
    };
    let data = libretrv_world::data::Data::builtin();
    let rule = &tuning().flakbeard;
    let bounds = libretrv_store::Aabb::from_corners([-8_192, 0, -8_192], [8_192, 255, 8_192]);
    let level = ZoneLevel::new(12).unwrap();
    let mut stood = 0;
    for seed in 0..16 {
        let world = TierWorld::adventure2(WorldKey::of("drowned").unwrap(), level, seed);
        let ground = AdventureGround::new(world, template()).unwrap();
        let ground = ground.with_dungeons(kits.clone());
        let open = OpenGround {
            ground: &ground,
            bounds: &bounds,
        };
        let Some(resident) = flakbeard(&ground, &open, data) else {
            continue;
        };
        stood += 1;
        let prefab = &data.mob(resident.kind).prefab;
        assert_eq!(prefab, "npc/dragonboss_eggkeeper_pirate_world");
        let [x, y, z] = resident.home;
        let zone = ground.zone_at(x, z).unwrap();
        assert_eq!(ground.recipe().zones[zone].biome, Biome::FloodIsles);
        let r = rule.open_radius;
        for (dx, dz) in (-r..=r).flat_map(|dx| (-r..=r).map(move |dz| (dx, dz))) {
            if dx * dx + dz * dz <= r * r {
                let top = open.top(x + dx, z + dz, 0).expect("bare ground");
                assert!(!top.wet && !top.deco, "{seed}: {dx},{dz} {top:?}");
                assert!((top.y - y).abs() <= rule.open_rise, "{seed}: {dx},{dz}");
            }
        }
        let hex = ground.layout().cell_at(x as f32, z as f32);
        for near in (0..=2).flat_map(|ring| hex.ring(ring)) {
            let dungeons = ground.dungeons_of(near);
            assert!(
                dungeons
                    .iter()
                    .all(|d| !d.kit.name.contains("dragonlair_pirate"))
            );
            for dungeon in dungeons.iter().filter(|d| d.class != KitClass::Ship) {
                let [rx, _, rz] = dungeon.record_spot();
                let away = ((rx - x) as f32).hypot((rz - z) as f32);
                assert!(away >= rule.lair_gap, "{seed}: {} {away}", dungeon.kit.name);
            }
        }
    }
    assert!((4..=12).contains(&stood), "{stood} of 16");
}
