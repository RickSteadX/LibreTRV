//! The Sky Realm's lairs, dark hearts, giants, plants and ore.

use super::*;

/// A Radiant lair of the islands' biome: [`kits`]' room, its tags those of a Dark Heart lair (the
/// boss's, two teleporters, a completion portal and two prisms), with a station on its floor.
fn sky_kits() -> Kits {
    let room = kits_of(KitKind::Lair);
    let kit = Arc::clone(&room.list()[0]);
    let path = kit.pieces[0].shape.path.clone();
    let mut cells = room
        .source()
        .cells(&kit.pieces[0].shape)
        .unwrap()
        .as_ref()
        .clone();
    cells.objects.push(libretrv_content::dungeon::PieceObject {
        pos: [2, 1, 6],
        prefab: "placeable/quest/zq_chassis_interactive".into(),
        turns: 0,
        tilt: 0,
    });
    let mut shape = kit.pieces[0].shape.as_ref().clone();
    let prism = |pos, turns| Joint {
        number: 10,
        turns,
        pos,
    };
    shape
        .tags
        .extend([prism([3, 1, 3], 0), prism([7, 1, 6], 1)]);
    let mut source = MemoryPieces::new();
    source.insert(path, cells);
    let kit = Kit {
        pieces: vec![KitPiece {
            shape: Arc::new(shape),
            quantity: 1,
            weight: 1.0,
        }],
        ..kit.as_ref().clone()
    };
    Kits::with_biomes(vec![(kit, vec![Biome::RadiantIslands])], Arc::new(source))
}

/// A Sky Realm's lair stands no mob: a player 50 blocks off wakes it, its teleporters standing
/// and its station placed once; the end of its quest stands its completion portal and stamps the
/// marker over it, once.
#[test]
fn sky_lair_teleporters_without_mobs() {
    let mut t = sky_harness(content_with_chest());
    let world = t.registry.sky_world(&mut t.store, 0, 0x5eed).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let ground = ground_of(TierWorld::sky(0x5eed), sky_kits());
    let (_, lair) = ground.mapped_dungeons().remove(0);
    let spots = lair.spots();
    let ([x0, _], [_, z1]) = lair.extent();
    let record = lair.record_spot();
    step(
        &mut t,
        [x0 as f32 - 50.0, record[1] as f32, z1 as f32 + 0.5],
    );
    let start = Instant::now();
    let woke = to(&t.registry.tick(start + Duration::from_secs(1)), 1);
    let props: Vec<(Prop, [f32; 3])> = woke
        .iter()
        .filter_map(|event| match event {
            WorldEvent::PropSpawned { prop, position, .. } => Some((*prop, *position)),
            _ => None,
        })
        .collect();
    let ends: Vec<_> = spots
        .iter()
        .filter(|(s, _)| *s == Spot::Teleporter)
        .collect();
    assert_eq!(props.len(), ends.len() + 1, "{woke:?}");
    assert!(props.contains(&(Prop::DarkHeart, stand(record))));
    // No mob at its spots: the only births are the islands' giants.
    assert!(woke.iter().all(|event| match event {
        WorldEvent::MobSpawned(view) => view.kind == "radiant_giant",
        _ => true,
    }));
    assert!(spots.iter().any(|(s, _)| *s == Spot::Prism));
    // Its station, placed once.
    let placed = to(&t.registry.place_standing_objects(&mut t.store), 1);
    assert!(placed.iter().any(|event| matches!(
        event,
        WorldEvent::ObjectPlaced(view) if view.path.ends_with("zq_chassis_interactive")
    )));
    assert_eq!(t.store.objects().list(world).unwrap().len(), 1);

    // Its quest's end: the completion portal at its tag, the marker over it in one change.
    let ended = to(&t.registry.end_dungeon_quest(world, lair.origin), 1);
    let (_, completion) = spots.iter().find(|(s, _)| *s == Spot::Completion).unwrap();
    assert!(ended.iter().any(|event| matches!(
        event,
        WorldEvent::PropSpawned { prop: Prop::Completion, position, .. } if *position == stand(*completion)
    )));
    let changes: Vec<_> = ended
        .iter()
        .filter_map(|event| match event {
            WorldEvent::BlocksChanged(changes) => Some(changes.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(changes.len(), 1, "{ended:?}");
    let (low, high) = lair.bounds();
    let base = [
        (low[0] + high[0]).div_euclid(2),
        high[1] + 1,
        (low[2] + high[2]).div_euclid(2),
    ];
    let mut cells: Vec<[i32; 3]> = changes[0]
        .iter()
        .map(|change| change.pos.to_array())
        .collect();
    cells.sort_unstable();
    let mut wanted: Vec<[i32; 3]> = [[0, 0, 0], [-1, 1, 0], [0, 1, 0], [1, 1, 0], [0, 2, 0]]
        .map(|p| [base[0] + p[0], base[1] + p[1], base[2] + p[2]])
        .to_vec();
    wanted.sort_unstable();
    assert_eq!(cells, wanted);
    assert!(changes[0].iter().all(|change| !change.block.is_air()));
    assert!(t.registry.end_dungeon_quest(world, lair.origin).is_empty());
}

/// A harness whose Sky Realm worlds stand on their ground with [`sky_kits`] and [`marker`], its
/// content `content` with a red colour block for the marker ([`with_red`]).
fn sky_harness(content: Arc<libretrv_world::WorldContent>) -> Harness {
    let content = with_red(content);
    let blocks = content.blocks.clone();
    let flat = flat_worlds(&content.blocks);
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let (WorldKind::SkyRealm, Some(world)) = (spec.kind, spec.tier) else {
            return flat.setup(spec);
        };
        let ground = ground_of(world, sky_kits()).with_quest_marker(marker());
        let spawn = ground.spawn_column();
        let set =
            ColumnSet::adventure(ground, [libretrv_world::column_origin(spawn[0], spawn[1])])?;
        let mut config = libretrv_world::InstanceConfig::adventure();
        config.bounds =
            libretrv_store::Aabb::from_corners([-8_192, 0, -8_192], [8_192, 255, 8_192]);
        Ok(libretrv_world::InstanceSetup {
            config,
            generator: Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?),
            initial_protection: Vec::new(),
            initial_objects: Vec::new(),
            geode: None,
        })
    });
    let store = Store::open_in_memory().unwrap();
    Harness::with_options(store, content, factory, options())
}

/// A Dark Heart started by the Loot key stands a prism on each of its lair's prism spots in its
/// turn. A hit breaks a prism, whose tag gives the player a Radiant Shard. 45 s later the quest
/// grants its experience and its rewards, and stands the lair's completion portal and the
/// marker. The prism left goes 40 ms after. An ended Dark Heart does not start again.
#[test]
fn dark_heart_ends_at_45s() {
    use libretrv_content::tables::{ItemCatalog, ItemDef, Prefab, Prefabs, prefab_key};
    use libretrv_world::dark_hearts::HeartChange;
    const SHARD: &str = "item/crafting/radiantshard";
    let data = libretrv_world::data::Data::builtin();
    // The install's prism (its 0xD4).
    let prism = Prefab {
        path: prefab_key(data.prop_prefab(Prop::Prism)),
        tags: vec!["harvestingradiantprism".into()],
        ..Default::default()
    };
    let item = |path, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let items = vec![
        item(SHARD, "Crafting"),
        item("item/lootbox/radiant", "Items"),
    ];
    let content = Arc::unwrap_or_clone(content_with_chest());
    let content = content.with_prefabs(Prefabs::from_prefabs([prism]));
    let content = content.with_items(ItemCatalog::from_items(items));
    let mut t = sky_harness(Arc::new(content));
    let world = t.registry.sky_world(&mut t.store, 0, 0x5eed).unwrap();
    let alice = t.account("Alice");
    let joined = t
        .registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let alice = joined_entity(&joined, 1);
    let ground = ground_of(TierWorld::sky(0x5eed), sky_kits());
    let (_, lair) = ground.mapped_dungeons().remove(0);
    let heart = stand(lair.record_spot());
    step(&mut t, [heart[0] + 1.0, heart[1], heart[2]]);
    let start = Instant::now();
    let woke = to(&t.registry.tick(start + Duration::from_secs(1)), 1);
    let quest = woke.iter().find_map(|event| match event {
        WorldEvent::HeartShown(quest) => Some(quest.clone()),
        _ => None,
    });
    let quest = quest.expect("the Dark Heart's quest");
    assert_eq!(quest.prisms, lair.prism_spots());
    assert_eq!(quest.prisms.len(), 2);

    // The Loot key: a prism on every spot, in its turn, and the quest's start.
    let now = start + Duration::from_millis(1_100);
    let started = to(&t.registry.use_skulls(SessionId(1), None, now).unwrap(), 1);
    let prisms: Vec<(EntityId, [f32; 3], Option<f32>)> = started
        .iter()
        .filter_map(|event| match event {
            WorldEvent::PropSpawned {
                entity,
                prop: Prop::Prism,
                position,
                yaw,
                health: 1,
                ..
            } => Some((*entity, *position, *yaw)),
            _ => None,
        })
        .collect();
    let wanted: Vec<_> = (quest.prisms.iter())
        .map(|&(at, turns)| {
            (
                stand(at),
                Some(f32::from(turns) * std::f32::consts::FRAC_PI_2),
            )
        })
        .collect();
    let got: Vec<_> = prisms.iter().map(|&(_, at, yaw)| (at, yaw)).collect();
    assert_eq!(got, wanted);
    assert!(started.contains(&WorldEvent::HeartChanged {
        quest: quest.quest,
        trigger: quest.trigger,
        change: HeartChange::Started(now),
    }));
    assert!(t.registry.use_skulls(SessionId(1), None, now).is_none());

    // A swing beside the first prism breaks it, and its tag gives her one Radiant Shard.
    let (first, at, _) = prisms[0];
    step(&mut t, [at[0] + 0.5, at[1], at[2]]);
    let hit = now + Duration::from_millis(500);
    let swing = Strike::Swing { yaw: None };
    let struck = t.registry.strike(SessionId(1), swing, None, hit, &everyone);
    let struck = to(&struck.unwrap().events, 1);
    let broke = |event: &WorldEvent| matches!(event, WorldEvent::PropHit { entity, health_after: 0, .. } if *entity == first);
    assert!(struck.iter().any(broke), "{struck:?}");
    assert!(struck.iter().any(|event| matches!(
        event,
        WorldEvent::LootCollected(cube) if cube.prefab == SHARD && cube.count == 1 && cube.owner == alice
    )));

    // 45 s after the start, in one frame: her experience, the rewards, the portal and the marker.
    let last = data.tuning().dark_heart.last;
    let early = to(&t.registry.tick(now + last - Duration::from_millis(10)), 1);
    assert!(
        !early
            .iter()
            .any(|event| matches!(event, WorldEvent::HeartChanged { .. }))
    );
    let ended = to(&t.registry.tick(now + last), 1);
    let gained = ended.iter().find_map(|event| match event {
        WorldEvent::ExperienceGained { player, amount, .. } if *player == alice => Some(*amount),
        _ => None,
    });
    assert_eq!(gained, Some(data.tuning().xp.slowed(46.0)));
    let [x, y, z] = lair.record_spot().map(|v| v as f32);
    assert!(ended.contains(&WorldEvent::HeartChanged {
        quest: quest.quest,
        trigger: quest.trigger,
        change: HeartChange::Ended {
            granted: Some([x + 0.5, y, z - 0.5]),
            portals: true,
        },
    }));
    assert!(ended.iter().any(|event| matches!(
        event,
        WorldEvent::PropSpawned {
            prop: Prop::Completion,
            ..
        }
    )));
    assert!(
        ended
            .iter()
            .any(|event| matches!(event, WorldEvent::BlocksChanged(_)))
    );
    // The prism left goes 40 ms later.
    let (second, at, _) = prisms[1];
    let removal = data.tuning().dark_heart.removal;
    let gone = to(&t.registry.tick(now + last + removal), 1);
    assert!(gone.contains(&WorldEvent::PropRemoved {
        entity: second,
        position: at,
    }));
    step(&mut t, [heart[0] + 1.0, heart[1], heart[2]]);
    let later = now + last + Duration::from_secs(1);
    assert!(t.registry.use_skulls(SessionId(1), None, later).is_none());
}

/// The Sky Realm's loot: a Radiant Giant's kill gives its killer the giant's own 115 experience
/// (slowed), whatever the zone level. It also gives one cube of 18, 20, 22 or 24 Radiant Shards
/// and a loot piece of the world's own row, Legendary or Relic. A radiant plant broken gives Glim
/// near 44 % of the time where a land plant gives none. A Sky ore cell gives its Sky ore and,
/// rarely, the Golden Vale egg fragment.
#[test]
fn sky_realm_drops_its_loot() {
    use libretrv_content::kiwi::Cell;
    use libretrv_content::tables::{ItemCatalog, ItemDef, LootSpec, Prefab, Prefabs, item_rarity};
    use libretrv_world::inventory::ItemData;
    const SHARD: &str = "item/crafting/radiantshard";
    const GLIM: &str = "item/crafting/warpseed";
    const SKY_ORE: &str = "item/crafting/ore_sky";
    const FRAGMENT: &str = "item/dragon/egg/bird_notrade_fragment";
    let data = libretrv_world::data::Data::builtin();
    // The install's giant: its loot tag, one piece, Legendary at least, 45 blocks.
    let giant = Prefab {
        path: "npc/giant_radiant".into(),
        tags: vec!["radiantgiant".into()],
        loot: Some(LootSpec {
            count: 1.0,
            floor: item_rarity::LEGENDARY,
            reach: 45.0,
        }),
        ..Default::default()
    };
    let stack = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let shots = content_for_shots(1.0, 3.0);
    let prefabs = shots.prefabs.iter().cloned().chain([giant.clone()]);
    let added = [
        stack(SHARD, "Crafting"),
        stack(GLIM, "Crafting"),
        stack(SKY_ORE, "Crafting"),
        stack("item/lootbox/radiant", "Items"),
        stack(FRAGMENT, "Items"),
    ];
    let items = shots.items.items.iter().cloned().chain(added).collect();
    let content = (*shots)
        .clone()
        .with_prefabs(Prefabs::from_prefabs(prefabs));
    let content = Arc::new(content.with_items(ItemCatalog::from_items(items)));
    let mut t = sky_harness(Arc::clone(&content));
    let world = t.registry.sky_world(&mut t.store, 0, 0x5eed).unwrap();
    let seed = PlayerSeed::new(t.account("Alice"));
    let joined = t.registry.join(&mut t.store, world, SessionId(1), seed);
    let alice = joined_entity(&joined.unwrap(), 1);
    let mut now = Instant::now();
    t.registry.tick(now);
    for _ in 0..12 {
        now += Duration::from_millis(500);
        let mut seed = mob("radiant_giant", 1.0);
        seed.prefab = Some(Arc::new(giant.clone()));
        let spawned = t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap();
        step(&mut t, spawned.mobs[0].position);
        now += Duration::from_millis(100);
        let struck = t
            .registry
            .strike(SessionId(1), Strike::Ability, Some(&BLOW), now, &everyone);
        let told = to(&struck.unwrap().events, 1);
        let gained = told.iter().find_map(|event| match event {
            WorldEvent::ExperienceGained {
                player,
                amount,
                kills: 1,
                ..
            } if *player == alice => Some(*amount),
            _ => None,
        });
        assert_eq!(gained, Some(data.tuning().xp.slowed(115.0)), "{told:?}");
        let shards: Vec<u32> = (told.iter())
            .filter_map(|event| match event {
                WorldEvent::LootCollected(cube) if cube.prefab == SHARD => Some(cube.count),
                _ => None,
            })
            .collect();
        assert!(matches!(shards[..], [18 | 20 | 22 | 24]), "{shards:?}");
        let rarities: Vec<i64> = (told.iter())
            .filter_map(|event| match event {
                WorldEvent::LootSpawned(cube) => match &cube.data {
                    ItemData::Gear(piece) => Some(piece.rarity),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        let sky_row = [item_rarity::LEGENDARY, item_rarity::RELIC];
        assert!(
            matches!(rarities[..], [rarity] if sky_row.contains(&rarity)),
            "{rarities:?}"
        );
    }

    // The islands' blocks, broken 4,000 times each with seeded dice.
    let breaks = |cell: Cell, biome: Biome| {
        let mut given = std::collections::BTreeMap::new();
        for seed in 0..4_000_u64 {
            let items = libretrv_world::drops::of_break(
                cell,
                Some(biome),
                &content,
                libretrv_world::loot_tags::RollAt::new(0, 0),
                || seed,
            );
            for item in items {
                *given.entry(item.prefab).or_insert(0) += item.count;
            }
        }
        given
    };
    let plant = Cell {
        kind: 8,
        data: 11,
        light: 0,
    };
    let glim = breaks(plant, Biome::RadiantIslands)[GLIM];
    assert!((1_640..=1_880).contains(&glim), "{glim} Glim in 4,000");
    assert_eq!(breaks(plant, Biome::RadiantBigIsland).len(), 1);
    // A biome without a row of its own: the adventure worlds' one rate (data/loot.yaml
    // `plants_elsewhere`, 36 %).
    let elsewhere = breaks(plant, Biome::Highlands)[GLIM];
    assert!(
        (1_320..=1_560).contains(&elsewhere),
        "{elsewhere} Glim in 4,000"
    );
    let ore = Cell {
        kind: libretrv_world::adventure::ORE_KIND,
        data: 8,
        light: 0,
    };
    let given = breaks(ore, Biome::RadiantIslands);
    assert_eq!(given[SKY_ORE], 4_000);
    let fragments = given.get(FRAGMENT).copied().unwrap_or(0);
    assert!(
        (10..=50).contains(&fragments),
        "{fragments} fragments in 4,000"
    );
}
