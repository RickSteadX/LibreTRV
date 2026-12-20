//! The Colosseum's invasion and wipe, the archive's Colosseum and the Everdark vault's keys.

use super::*;

/// The middle of [`colosseum_kits`]' arena, on both axes of its base.
const ARENA_MIDDLE: i32 = 23;

/// The radius of [`colosseum_kits`]' arena: its wall's inside.
const ARENA_RADIUS: f64 = 20.0;

/// The Shadow Colosseum's kit (data/adventure2/everdark.yaml `colosseum`) as a large dungeon of one
/// round arena, as the archive's is. That is a floor walled about, with a dais a step up in its
/// middle. Its radius is [`ARENA_RADIUS`], the archive's about 46. Its one quest spot (tag 3) is on
/// the dais in its middle, as the archive's (its base's one tag), and it has neither portal tag.
fn colosseum_kits() -> Kits {
    let colosseum = libretrv_world::worlds::adventure2::colosseum().unwrap();
    let path = PathBuf::from("base.blueprint");
    let c = ARENA_MIDDLE;
    let from_middle = |x: i32, z: i32| f64::from((x - c).pow(2) + (z - c).pow(2)).sqrt();
    let all = (0..=2 * c).flat_map(|x| (0..=2 * c).map(move |z| (x, z)));
    let cells = all.flat_map(|(x, z)| {
        let r = from_middle(x, z);
        let wall = (ARENA_RADIUS..ARENA_RADIUS + 3.0).contains(&r);
        let top = match r {
            _ if wall => 6,
            _ if r <= 2.5 => 1,
            _ if r < ARENA_RADIUS + 3.0 => 0,
            _ => -1,
        };
        (0..=top).map(move |y| PieceCell {
            pos: [x, y, z],
            kind: 21,
            data: 0x30_4050,
        })
    });
    let cells: Vec<PieceCell> = cells.collect();
    let count = cells.len();
    let mut source = MemoryPieces::new();
    source.insert(
        path.clone(),
        PieceCells {
            cells,
            ..PieceCells::default()
        },
    );
    let tag = |number, pos| Joint {
        number,
        turns: 0,
        pos,
    };
    let shape = PieceShape {
        name: "base".into(),
        path,
        plug: tag(0, [0, 0, 0]),
        sockets: Vec::new(),
        tags: vec![tag(3, [c, 2, c])],
        bounds: BoundingBox {
            min: [0, 0, 0],
            max: [2 * c, 6, 2 * c],
        },
        collisions: Vec::new(),
        cells: count,
    };
    let kit = Kit {
        name: colosseum.kit.clone(),
        kind: KitKind::Dungeon,
        pieces: vec![KitPiece {
            shape: Arc::new(shape),
            quantity: 1,
            weight: 1.0,
        }],
        bounds: None,
        skipped: Vec::new(),
        folder: String::new(),
        captured: false,
    };
    Kits::with_biomes(vec![(kit, Biome::ALL.to_vec())], Arc::new(source))
}

/// The Shadow Colosseum's run (data/adventure2/everdark.yaml `colosseum`). One Cursed Skull stands
/// in place of its boss, on the cell the official holds under it (kind 5, protected, its record
/// naming the skull), shown before the skull. It names `quest_invasion_shadow` in the official
/// invasion quest's form: its invaders, its golem, three of them to kill and 60 s to survive.
#[test]
fn invasion_opens_vault() {
    use libretrv_world::invasions::{InvasionChange, InvasionEvent, InvasionQuest};
    use libretrv_world::kill_quests::{Objective, QuestRole};
    let colosseum = libretrv_world::worlds::adventure2::colosseum().unwrap();
    let mut t = harness_of(
        Store::open_in_memory().unwrap(),
        content_with_chest(),
        colosseum_kits,
    );
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let alice = t.account("Alice");
    let joined = t
        .registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let alice = joined_entity(&joined, 1);
    let ground = ground_of(TierWorld::of_row(&row).unwrap(), colosseum_kits());
    let (_, dungeon) = ground.mapped_dungeons().remove(0);
    let (_, skull_at) = dungeon.spots()[0];
    let here = stand(skull_at);
    step(&mut t, [here[0] - 1.5, here[1], here[2]]);
    let start = Instant::now();
    let woke = to(&t.registry.tick(start + Duration::from_secs(1)), 1);
    let boss =
        |event: &WorldEvent| matches!(event, WorldEvent::MobSpawned(view) if view.home == skull_at);
    assert!(!woke.iter().any(boss), "no boss at the skull");
    let quest = woke.iter().find_map(|event| match event {
        WorldEvent::KillQuestShown(quest) => Some(quest.clone()),
        _ => None,
    });
    let quest = quest.expect("the Colosseum's quest");
    assert_eq!(
        (quest.role, quest.name.as_deref(), quest.at, quest.chest),
        (
            QuestRole::Boss,
            Some(colosseum.quest.as_str()),
            skull_at,
            Prop::InvasionVault
        )
    );
    let invasion = InvasionQuest {
        others: colosseum.others.clone(),
        golem: colosseum.golem.clone(),
        golems: 3,
        survive_s: 60,
    };
    assert_eq!(quest.objective, Objective::Invasion(invasion));
    let (totem, totem_at) = woke
        .iter()
        .enumerate()
        .find_map(|(index, event)| match event {
            WorldEvent::PropSpawned {
                entity,
                prop: Prop::Skulls,
                ..
            } => Some((*entity, index)),
            _ => None,
        })
        .expect("its skull");
    // Its cell, and the record naming it, before it.
    let skull_cell = libretrv_world::BlockPos::new(skull_at[0], skull_at[1], skull_at[2]);
    let changed_at = |events: &[WorldEvent]| {
        events.iter().position(|event| {
            matches!(event, WorldEvent::BlocksChanged(changes)
                if changes.iter().any(|change| change.pos == skull_cell))
        })
    };
    assert!(changed_at(&woke).is_some_and(|at| at < totem_at));
    let instance = t.registry.instance(world).unwrap();
    let cell = instance.cell_at(skull_cell, false).unwrap();
    assert_eq!((cell.kind, cell.data), (5, 0x4000_0000));
    let prefab = libretrv_world::data::Data::builtin().prop_prefab(Prop::Skulls);
    let mut record = vec![0x08, prefab.len() as u8];
    record.extend(prefab.as_bytes());
    record.push(0x16);
    record.extend(totem.0.to_le_bytes());
    record.extend([0x28, 0x00, 0x1e]);
    assert_eq!(instance.body_at(skull_cell).as_deref(), Some(&record[..]));

    // The Loot key starts it; every invader is killed at its birth.
    let began = start + Duration::from_millis(1_100);
    let mut now = began;
    let mut told = to(&t.registry.use_skulls(SessionId(1), None, now).unwrap(), 1);
    let (mut warned, mut births, mut blasts) = (Vec::new(), Vec::new(), Vec::new());
    let (mut ended, mut changes) = (Vec::new(), Vec::new());
    while now < began + Duration::from_millis(61_000) {
        for event in std::mem::take(&mut told) {
            match event {
                WorldEvent::Invasion(InvasionEvent::Warned { point }) => warned.push((now, point)),
                WorldEvent::Invasion(InvasionEvent::Exploded { at, prefab, .. }) => {
                    assert_eq!(prefab, colosseum.explosion);
                    blasts.push(at);
                }
                WorldEvent::MobSpawned(view)
                    if warned.iter().any(|(_, point)| *point == view.position) =>
                {
                    births.push((now, view.kind.clone(), view.position));
                }
                WorldEvent::InvasionChanged {
                    quest: of, change, ..
                } => {
                    assert_eq!(of, quest.quest);
                    changes.push((now, change));
                }
                event if now >= began + Duration::from_secs(59) => ended.push((now, event)),
                _ => {}
            }
        }
        if births.last().is_some_and(|&(at, ..)| at == now) {
            t.registry
                .kill_mobs(SessionId(1), 20.0, false, now)
                .unwrap();
        }
        now += Duration::from_millis(40);
        told = to(&t.registry.tick(now), 1);
    }
    let data = libretrv_world::data::Data::builtin();
    let golem_name = &data.mob(data.by_prefab(&colosseum.golem).unwrap()).name;
    // Warned about every 6.7 s; each invader 4 s after its warning, where it was warned of, with
    // its explosion; the golem first in each wave of three.
    assert!(warned.len() >= 9, "{}", warned.len());
    for pair in warned.windows(2) {
        let gap = (pair[1].0 - pair[0].0).as_millis();
        assert!((6_620..=6_780).contains(&gap), "{gap}");
    }
    // On the arena's circle at 4/5 of its radius, on its floor: off the skull's dais.
    let ring = ARENA_RADIUS * f64::from(colosseum.ring);
    for &(_, [x, y, z]) in &warned {
        let off = f64::from(x - here[0]).hypot(f64::from(z - here[2]));
        assert!((ring - 1.0..=ring + 1.0).contains(&off), "{off} of {ring}");
        assert_eq!(y, here[1] - 1.0, "on the floor a step under the skull");
    }
    for (index, (born, kind, at)) in births.iter().enumerate() {
        let (warning, point) = warned[index];
        assert!(
            (4_000..=4_080).contains(&(*born - warning).as_millis()),
            "{index}"
        );
        assert_eq!(*at, point);
        assert_eq!(blasts[index], point);
        let golem = index % 3 == 0 && index < 9;
        assert_eq!(kind == golem_name, golem, "{index}: {kind}");
    }
    // The quest's own changes: its start, each call (the golems' marked), each birth, the golems'
    // count at each golem's death.
    assert_eq!(changes[0], (began, InvasionChange::Started { at: began }));
    let calls: Vec<bool> = (changes.iter())
        .filter_map(|(_, change)| match change {
            InvasionChange::Called { golem, .. } => Some(*golem),
            _ => None,
        })
        .collect();
    assert_eq!(calls.len(), warned.len());
    assert!(
        calls
            .iter()
            .enumerate()
            .all(|(i, &golem)| golem == (i % 3 == 0 && i < 9))
    );
    let born: Vec<&str> = (changes.iter())
        .filter_map(|(_, change)| match change {
            InvasionChange::Born { prefab, .. } => Some(prefab.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(born.len(), births.len());
    assert!(
        born.iter()
            .step_by(3)
            .take(3)
            .all(|&prefab| prefab == colosseum.golem)
    );
    let golems: Vec<usize> = (changes.iter())
        .filter_map(|(_, change)| match change {
            InvasionChange::Gone {
                golems: Some(golems),
                ..
            } => Some(*golems),
            _ => None,
        })
        .collect();
    assert_eq!(golems, [1, 2, 3]);
    // Three golems died by 45 s; the vault waits for the minute.
    let until = |event: &WorldEvent| ended.iter().find(|(_, e)| e == event).map(|(at, _)| *at);
    let vault = ended.iter().find_map(|(at, event)| match event {
        WorldEvent::PropSpawned {
            prop: Prop::InvasionVault,
            position,
            lock: Some(lock),
            ..
        } => Some((*at, *position, lock.clone())),
        _ => None,
    });
    let (at, position, lock) = vault.expect("the Everdark Vault");
    assert!(at >= began + Duration::from_secs(60), "{:?}", at - began);
    assert_eq!(position, quest.rewards());
    let keys: Vec<(&str, &str)> = (lock.keys.iter())
        .map(|key| (key.as_str(), lock.loot_of(key)))
        .collect();
    let want: Vec<(&str, &str)> = (colosseum.lock.iter())
        .map(|key| (key.key.as_str(), key.loot.as_str()))
        .collect();
    assert_eq!(keys, want);
    assert_eq!(lock.reserved, [alice]);
    let offer = ended.iter().find_map(|(_, event)| match event {
        WorldEvent::PropSpawned {
            prop: Prop::Offer,
            position,
            ..
        } => Some(*position),
        _ => None,
    });
    let rewards = quest.rewards();
    assert_eq!(offer, Some([rewards[0], rewards[1], rewards[2] + 2.0]));
    let gone = WorldEvent::PropRemoved {
        entity: totem,
        position: here,
    };
    assert!(
        until(&gone).is_some_and(|gone| gone <= at),
        "the skull goes first"
    );
    // Its cell goes with it.
    let events: Vec<WorldEvent> = ended.iter().map(|(_, event)| event.clone()).collect();
    assert!(changed_at(&events).is_some());
    let instance = t.registry.instance(world).unwrap();
    assert_ne!(
        instance.cell_at(skull_cell, false).map(|cell| cell.kind),
        Some(5)
    );
    assert_eq!(instance.body_at(skull_cell), None);
    let credited = ended.iter().filter_map(|(_, event)| match event {
        WorldEvent::QuestCompleted { name, .. } => name.clone(),
        _ => None,
    });
    assert_eq!(
        credited.collect::<Vec<_>>(),
        std::slice::from_ref(&colosseum.quest)
    );
    let quest_end = ended.iter().any(|(_, event)| {
        matches!(event, WorldEvent::KillQuestEnded { quest: done, .. } if done.quest == quest.quest)
    });
    assert!(quest_end);
    // No portal: the official stood none, and its kit has neither tag.
    let portal = |event: &WorldEvent| matches!(event, WorldEvent::PropSpawned { prop, .. } if prop.is_portal());
    assert!(!woke.iter().chain(&events).any(portal));
}

/// The Shadow Colosseum's skull stays standing on its cell while its waves run, out of sight on
/// the client (its quest's start, [`invasion_opens_vault`]). A wipe takes the invaders away and
/// sets the quest waiting again. That shows the skull again, armed for the Loot key.
#[test]
fn wipe_shows_skull_again() {
    use libretrv_world::invasions::InvasionChange;
    let mut t = harness_of(
        Store::open_in_memory().unwrap(),
        content_with_chest(),
        colosseum_kits,
    );
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let ground = ground_of(TierWorld::of_row(&row).unwrap(), colosseum_kits());
    let (_, dungeon) = ground.mapped_dungeons().remove(0);
    let (_, skull_at) = dungeon.spots()[0];
    let here = stand(skull_at);
    step(&mut t, [here[0] - 1.5, here[1], here[2]]);
    let start = Instant::now();
    t.registry.tick(start + Duration::from_secs(1));
    let mut now = start + Duration::from_millis(1_100);
    let started = to(&t.registry.use_skulls(SessionId(1), None, now).unwrap(), 1);
    assert!(started.iter().any(|event| matches!(
        event,
        WorldEvent::InvasionChanged {
            change: InvasionChange::Started { .. },
            ..
        }
    )));
    // An invader is born, then everyone leaves.
    now += Duration::from_millis(4_100);
    t.registry.tick(now);
    step(&mut t, [here[0] + 300.0, here[1] + 40.0, here[2]]);
    let mut told = Vec::new();
    for _ in 0..100 {
        now += Duration::from_millis(100);
        told.extend(to(&t.registry.tick(now), 1));
    }
    let waiting = told.iter().any(|event| {
        matches!(
            event,
            WorldEvent::InvasionChanged {
                change: InvasionChange::Waiting,
                ..
            }
        )
    });
    assert!(waiting, "{told:?}");
    let instance = t.registry.instance(world).unwrap();
    let cell = instance.cell_at(
        libretrv_world::BlockPos::new(skull_at[0], skull_at[1], skull_at[2]),
        false,
    );
    assert_eq!(cell.map(|cell| cell.kind), Some(5), "the skull stands");
}

/// The archive's Shadow Colosseum kit, alone, in every biome; none without `TRV_DUNGEON_ARCHIVE`.
fn archive_colosseum_kits() -> Kits {
    use libretrv_content::dungeon::{KitLimits, load_archive};
    use libretrv_world::data::KitData;
    use libretrv_world::dungeons::FilePieces;
    let colosseum = libretrv_world::worlds::adventure2::colosseum().unwrap();
    let source = Arc::new(FilePieces::new(KitLimits::DEFAULT));
    let Ok(root) = std::env::var("TRV_DUNGEON_ARCHIVE") else {
        return Kits::with_biomes(Vec::new(), source);
    };
    let kinds = &KitData::builtin().kinds;
    let limits = &KitLimits::DEFAULT;
    let (archive, _) = load_archive(std::path::Path::new(&root), kinds, limits).unwrap();
    let kit = archive.into_iter().find(|kit| kit.name == colosseum.kit);
    let kits = kit
        .map(|kit| (kit, Biome::ALL.to_vec()))
        .into_iter()
        .collect();
    Kits::with_biomes(kits, source)
}

/// The archive's Shadow Colosseum, when `TRV_DUNGEON_ARCHIVE` names the archive. Its invaders come
/// on its arena's floor, off the skull's stepped dais, at 4/5 of the arena's radius (its wall about
/// 44 to 48 blocks from the skull). Each comes where a player stands. Its end stands no portal.
#[test]
fn archive_invaders_on_arena_circle() {
    use libretrv_world::invasions::InvasionEvent;
    if std::env::var_os("TRV_DUNGEON_ARCHIVE").is_none() {
        eprintln!("TRV_DUNGEON_ARCHIVE is not set: skipped");
        return;
    }
    let colosseum = libretrv_world::worlds::adventure2::colosseum().unwrap();
    let store = Store::open_in_memory().unwrap();
    let mut t = harness_of(store, content_with_chest(), archive_colosseum_kits);
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let ground = ground_of(TierWorld::of_row(&row).unwrap(), archive_colosseum_kits());
    let mapped = ground.mapped_dungeons();
    let (_, dungeon) = (mapped.iter())
        .find(|(_, dungeon)| dungeon.kit.name == colosseum.kit)
        .expect("a Colosseum stands");
    let (_, skull_at) = dungeon.spots()[0];
    let here = stand(skull_at);
    step(&mut t, [here[0] - 1.5, here[1], here[2]]);
    let start = Instant::now();
    t.registry.tick(start + Duration::from_secs(1));
    let began = start + Duration::from_millis(1_100);
    let mut now = began;
    let mut told = to(&t.registry.use_skulls(SessionId(1), None, now).unwrap(), 1);
    let (mut warned, mut log) = (Vec::new(), Vec::new());
    while now < began + Duration::from_millis(61_000) {
        let mut born = false;
        for event in std::mem::take(&mut told) {
            match &event {
                WorldEvent::Invasion(InvasionEvent::Warned { point }) => warned.push(*point),
                WorldEvent::MobSpawned(view) => born |= warned.contains(&view.position),
                _ => {}
            }
            log.push(event);
        }
        if born {
            t.registry
                .kill_mobs(SessionId(1), 64.0, false, now)
                .unwrap();
        }
        now += Duration::from_millis(40);
        told = to(&t.registry.tick(now), 1);
    }
    let instance = t.registry.instance(world).unwrap();
    let solid = |x: f32, y: f32, z: f32| {
        let pos =
            libretrv_world::BlockPos::new(x.floor() as i32, y.floor() as i32, z.floor() as i32);
        instance
            .cell_at(pos, false)
            .is_some_and(|cell| cell.is_solid())
    };
    assert!(warned.len() >= 9, "{}", warned.len());
    for &[x, y, z] in &warned {
        let off = f64::from(x - here[0]).hypot(f64::from(z - here[2]));
        assert!((0.8 * 40.0..=0.8 * 50.0).contains(&off), "{off}");
        assert!(
            y <= here[1] - 3.0,
            "under the dais: {y} by the skull's {}",
            here[1]
        );
        let stands = solid(x, y - 1.0, z) && !solid(x, y, z) && !solid(x, y + 1.0, z);
        assert!(stands, "{x} {y} {z}");
    }
    let vault = |event: &WorldEvent| {
        matches!(
            event,
            WorldEvent::PropSpawned {
                prop: Prop::InvasionVault,
                ..
            }
        )
    };
    assert!(log.iter().any(vault), "the fight ends");
    let portal = |event: &WorldEvent| matches!(event, WorldEvent::PropSpawned { prop, .. } if prop.is_portal());
    assert!(!log.iter().any(portal));
}

/// The Everdark Vault's keys reach its lock in play. trvd's world host takes an interaction for a
/// key's use only when its item is one of the content's `vault_keys` (the actions' check). The
/// content reads them from the install, and they hold both of the vault's keys beside the Shadow
/// Tower's. Skipped without `TRV_INSTALL`.
#[test]
fn everdark_vault_keys_match_host() {
    let Some(root) = install_root() else {
        eprintln!("TRV_INSTALL is not set: skipped");
        return;
    };
    let install = libretrv_content::Install::open(root).expect("the install opens");
    let content = libretrv_world::WorldContent::from_install(&install, "en").unwrap();
    let colosseum = libretrv_world::worlds::adventure2::colosseum().unwrap();
    let tower = libretrv_world::tower::TowerData::builtin();
    let keys = colosseum.lock.iter().map(|key| &key.key).chain(&tower.keys);
    for key in keys {
        let taken = content
            .vault_keys
            .iter()
            .any(|k| k.eq_ignore_ascii_case(key));
        assert!(taken, "{key}");
    }
}
