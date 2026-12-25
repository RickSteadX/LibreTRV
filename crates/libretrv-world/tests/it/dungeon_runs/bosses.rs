//! A dungeon's boss: its level, its fall, its chest and quest portals, its adds and its lair's
//! skulls.

use super::*;

/// [`large_kits`]' room with a lesser boss's spot (tag 3) in its corner, 4 blocks from its boss's.
fn large_kits_with_lesser() -> Kits {
    kits_tagged(KitKind::Dungeon, &[(3, [1, 1, 7])])
}

/// A run's room on its pad carries its traps' records in its columns, as an adventure world's
/// dungeon does: the client draws a trap, decoration or plant from its block entity.
#[test]
fn pad_room_carries_trap_records() {
    use libretrv_world::pads::{PAD, Pads};

    let kits = kits();
    let kit = Arc::clone(&kits.list()[0]);
    let layout = libretrv_world::dungeons::assemble(&kit, 0).unwrap();
    let pads = Pads::new([(kit, layout)], kits.source().as_ref()).unwrap();
    let mut bodies = Vec::new();
    for x in (0..PAD).step_by(16) {
        for z in (0..PAD).step_by(16) {
            let column = pads.column([x, z], &template()).unwrap();
            for k in 0..16 {
                let records = column.records(k).unwrap();
                bodies.extend(records.block_entities.into_iter().map(|record| record.body));
            }
        }
    }
    assert_eq!(bodies, vec![vec![0x1E]; TRAPS.len()]);
}

/// A large dungeon's boss in an Uber 9 world is born at 5.8 times the level's health and 1.2
/// times its stat 12. Each has its mods' adds (affixed as every boss). Its birth tells its
/// physical, spell, stability and stat 12.
#[test]
fn uber_9_boss_role_level() {
    let mut t = harness_of(
        Store::open_in_memory().unwrap(),
        content_with_chest(),
        large_kits,
    );
    let uber_9 = ZoneLevel::new(12).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, uber_9).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let tier_world = TierWorld::of_row(&row).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let ground = ground_of(tier_world, large_kits());
    let (_, dungeon) = ground.mapped_dungeons().remove(0);
    assert_eq!(dungeon.class, KitClass::Large);
    let (_, boss_at) = dungeon
        .spots()
        .into_iter()
        .find(|(s, _)| *s == Spot::Boss)
        .unwrap();
    step(&mut t, stand(boss_at));
    let woke = to(&t.registry.tick(Instant::now() + Duration::from_secs(1)), 1);
    let boss = woke.iter().find_map(|event| match event {
        WorldEvent::MobSpawned(view) if view.home == boss_at => Some(view),
        _ => None,
    });
    let boss = boss.expect("the boss is born");
    let data = libretrv_world::data::Data::builtin();
    let level = data.mob_tier(uber_9);
    // Its mods, known by their entries in its spawn in draw order, add to its numbers as they
    // add to its seed's (MobSeed::modded).
    let (mut health, mut outgoing) = (level.health * 5.8, level.outgoing * 1.2);
    let mut shown = &boss.affixes[..];
    assert!(!shown.is_empty());
    while !shown.is_empty() {
        let row = (data.mob_tiers().mods().iter())
            .find(|row| {
                let held = shown.iter().map(|affix| &affix.entry);
                !row.entries.is_empty() && held.take(row.entries.len()).eq(&row.entries)
            })
            .expect("a mod's entries");
        if row.health_add != 0.0 {
            health = (health + level.health * row.health_add).round();
        }
        outgoing += level.outgoing * row.damage_add;
        shown = &shown[row.entries.len()..];
    }
    assert_eq!(boss.max_health, health);
    let told: std::collections::BTreeMap<usize, f32> = boss.told.iter().copied().collect();
    let wanted = [(0, 12.0), (1, 12.0), (6, 212.0), (12, outgoing)];
    assert_eq!(told, wanted.into());
}

/// A dungeon's boss is born without its quest's adds, which wait for its engage
/// (libretrv_world::kill_quests). It falls leaving its quest portals and its chest, the portals
/// each leading to the other. Its teleporters lead to each other. Asleep, it keeps its portals, and
/// wakes without its boss.
#[test]
fn boss_leaves_chest_and_portals() {
    let (removal, sleep_after) = (
        tuning().dungeons.break_removal,
        tuning().dungeons.sleep_after,
    );
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let tier_world = TierWorld::of_row(&row).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let ground = ground(tier_world);
    let (_, dungeon) = ground.mapped_dungeons().remove(0);
    let zone = ground
        .zone_at(dungeon.origin[0], dungeon.origin[2])
        .unwrap();
    let biome = ground.recipe().zones[zone].biome;
    let spots = dungeon.spots();
    let (_, boss_at) = spots.iter().find(|(s, _)| *s == Spot::Boss).unwrap();
    let start = Instant::now();
    // Far from it: nothing of it wakes (the open ground's mobs may come).
    assert!(!to(&t.registry.tick(start), 1).iter().any(|event| matches!(
        event,
        WorldEvent::MobSpawned(view) if view.home == *boss_at
    )));
    // Beside the boss's spot: the boss and two mobs, activated a moment later.
    let here = stand(*boss_at);
    step(&mut t, [here[0] + 1.5, here[1], here[2]]);
    let woke = to(&t.registry.tick(start + Duration::from_secs(1)), 1);
    // The dungeon's own mobs, not the open ground's (libretrv_world::spawner), which stand farther.
    let in_dungeon = |at: [f32; 3]| {
        let [dx, dz] = [at[0] - here[0], at[2] - here[2]];
        (dx * dx + dz * dz).sqrt() < 12.0
    };
    let born: Vec<_> = woke
        .iter()
        .filter_map(|event| match event {
            WorldEvent::MobSpawned(view) if in_dungeon(view.position) => Some(view.clone()),
            _ => None,
        })
        .collect();
    let boss = born
        .iter()
        .find(|view| view.home == *boss_at)
        .unwrap()
        .clone();
    let data = libretrv_world::data::Data::builtin();
    assert_eq!(born.len(), 3, "{woke:?}");
    // Its biome's (biomes.yaml): a lair boss, and its mobs' and mini bosses'.
    let mobs = data.biome(biome);
    let names = |draw: &libretrv_world::data::MobDraw| -> Vec<String> {
        draw.mobs().map(|id| data.mob(id).name.clone()).collect()
    };
    assert!(names(&mobs.bosses).contains(&boss.kind), "{}", boss.kind);
    let others = [
        names(&mobs.dungeon_mobs),
        names(mobs.mini_bosses.or(&mobs.dungeon_mobs)),
    ];
    for view in born.iter().filter(|view| view.home != *boss_at) {
        assert!(
            others.iter().flatten().any(|name| *name == view.kind),
            "{}",
            view.kind
        );
    }
    // A lair's boss of the tier: 3.8 times an ordinary mob of its level (mob_tiers.yaml).
    assert_eq!(boss.max_health, data.mob_tier(adept).health * 3.8);
    let later = to(&t.registry.tick(start + Duration::from_millis(1_100)), 1);
    let activated = later
        .iter()
        .filter(|event| {
            matches!(event, WorldEvent::MobActivated { mob, .. } if born.iter().any(|view| view.entity == *mob))
        })
        .count();
    assert_eq!(activated, born.len());
    // Struck down.
    let mut now = start + Duration::from_millis(1_200);
    let (mut fell, mut cleared) = (false, Vec::new());
    for _ in 0..5_000 {
        let outcome = t
            .registry
            .strike(SessionId(1), Strike::Ability, None, now, &everyone)
            .unwrap();
        let told = to(&outcome.events, 1);
        fell = told.iter().any(|event| {
            matches!(event, WorldEvent::MobHit { mob, died: true, .. } if *mob == boss.entity)
        });
        if fell {
            cleared.extend(told.iter().cloned());
            // A lair boss's kill in an Adept world: a level-1 class counts Novice's kill.
            let xp = &tuning().xp;
            let boss = xp.slowed(f64::from(xp.kill[0]) * xp.boss.lair);
            let gained: u32 = told
                .iter()
                .filter_map(|event| match event {
                    WorldEvent::ExperienceGained { amount, .. } => Some(*amount),
                    _ => None,
                })
                .sum();
            assert!(gained >= boss, "{gained}");
        }
        if fell {
            break;
        }
        now += Duration::from_millis(10);
    }
    assert!(fell, "the boss died");
    // The chest where it fell, the quest portals at their spots, in its death's frame; the world
    // ticks every 40 ms, and the boss goes 80 ms after its death.
    for step in 1..=25 {
        cleared.extend(to(
            &t.registry.tick(now + Duration::from_millis(40 * step)),
            1,
        ));
    }
    let props: Vec<(Prop, [f32; 3])> = cleared
        .iter()
        .filter_map(|event| match event {
            WorldEvent::PropSpawned { prop, position, .. } => Some((*prop, *position)),
            _ => None,
        })
        .collect();
    assert_eq!(props.len(), 3, "{cleared:?}");
    // The world map's marks go again (its cleared dungeon marked).
    assert!(
        cleared
            .iter()
            .any(|event| matches!(event, WorldEvent::DungeonsCleared))
    );
    assert!(
        t.registry
            .instance(world)
            .unwrap()
            .dungeon_cleared(dungeon.origin)
    );
    assert!(matches!(props[2].0, Prop::Chest(_, KitClass::Lair)));
    let spot = |wanted| stand(spots.iter().find(|(s, _)| *s == wanted).unwrap().1);
    let (completion, outside) = (spot(Spot::Completion), spot(Spot::Exit));
    assert_eq!(
        props[..2],
        [(Prop::Completion, completion), (Prop::Outside, outside)]
    );
    // A player who comes now is shown them, and the dungeon's teleporters, which stood since she
    // came near.
    let shown_props = |t: &Harness, now| {
        let shown = t.registry.show_mobs(SessionId(1), now).unwrap();
        let props = to(&shown, 1).into_iter().filter_map(|event| match event {
            WorldEvent::PropSpawned { entity, prop, .. } => Some((entity, prop)),
            _ => None,
        });
        props.collect::<Vec<_>>()
    };
    assert_eq!(shown_props(&t, now).len(), 5);
    // Each teleporter takes a player to the other's place exactly.
    let ends: Vec<[f32; 3]> = spots
        .iter()
        .filter(|(s, _)| *s == Spot::Teleporter)
        .map(|&(_, at)| stand(at))
        .collect();
    assert_eq!(ends.len(), 2);
    for (from, to) in [(ends[0], ends[1]), (ends[1], ends[0])] {
        step(&mut t, [from[0] + 0.5, from[1], from[2]]);
        assert_eq!(t.registry.portal_use(SessionId(1), None), Some(to));
    }
    // The chest stands with its health; each quest portal takes a player near it to the other,
    // and does nothing for one away from it.
    let chest_at = props[2].1;
    assert!(cleared.iter().any(|event| matches!(
        event,
        // The stand-in prefab's MaxHealth.
        WorldEvent::PropSpawned { prop: Prop::Chest(..), health, .. } if *health == 3
    )));
    step(&mut t, [here[0] + 60.0, here[1], here[2]]);
    assert_eq!(t.registry.portal_use(SessionId(1), None), None);
    for (from, to) in [(completion, outside), (outside, completion)] {
        step(&mut t, [from[0], from[1], from[2] + 1.0]);
        assert_eq!(t.registry.portal_use(SessionId(1), None), Some(to));
    }
    // Three hits break the chest, whatever their damage; it goes a moment later.
    step(&mut t, [chest_at[0] + 0.5, chest_at[1], chest_at[2]]);
    let mut left = Vec::new();
    for hit in 0..4 {
        let at = now + Duration::from_millis(1_100 + 500 * hit);
        let outcome = t
            .registry
            .strike(
                SessionId(1),
                Strike::Swing { yaw: None },
                None,
                at,
                &everyone,
            )
            .unwrap();
        left.extend(
            to(&outcome.events, 1)
                .iter()
                .filter_map(|event| match event {
                    WorldEvent::PropHit { health_after, .. } => Some(*health_after),
                    _ => None,
                }),
        );
    }
    assert_eq!(left, [2, 1, 0], "the fourth strike finds no chest");
    let broke = now + Duration::from_millis(2_100);
    let gone = to(&t.registry.tick(broke + removal), 1);
    assert!(gone.iter().any(|event| matches!(
        event,
        WorldEvent::PropRemoved { position, .. } if *position == chest_at
    )));
    let portals = shown_props(&t, broke);
    assert_eq!(portals.len(), 4, "the quest portals and the teleporters");
    assert!(portals.iter().all(|(_, prop)| prop.is_portal()));
    let now = broke + Duration::from_millis(200);
    // Far away for long enough: its mobs go, its portals stay.
    step(&mut t, [here[0] + 400.0, here[1] + 40.0, here[2] + 400.0]);
    let away = now + Duration::from_secs(2);
    t.registry.tick(away);
    let slept = to(
        &t.registry.tick(away + sleep_after + Duration::from_secs(1)),
        1,
    );
    let removed = slept
        .iter()
        .filter(|event| matches!(event, WorldEvent::PropRemoved { .. }))
        .count();
    assert_eq!(removed, 0, "{slept:?}");
    // Back again: its mobs, not its boss, and the same portals, none stood again.
    step(&mut t, [here[0] + 1.5, here[1], here[2]]);
    let again = to(
        &t.registry.tick(away + sleep_after + Duration::from_secs(3)),
        1,
    );
    assert!(
        !again
            .iter()
            .any(|event| matches!(event, WorldEvent::PropSpawned { .. }))
    );
    assert_eq!(shown_props(&t, away + sleep_after), portals);
    let homes: Vec<[i32; 3]> = again
        .iter()
        .filter_map(|event| match event {
            WorldEvent::MobSpawned(view) if in_dungeon(view.position) => Some(view.home),
            _ => None,
        })
        .collect();
    assert_eq!(homes.len(), 2, "{again:?}");
    assert!(!homes.contains(boss_at));
}

/// An admin's kill (`mob.kill`, the bosses alone) fells a woken dungeon's boss and none of its
/// other mobs, and the dungeon clears as when a player strikes it down: its chest and its quest
/// portals stand.
#[test]
fn admin_kill_clears_dungeon() {
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let tier_world = TierWorld::of_row(&row).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let (_, dungeon) = ground(tier_world).mapped_dungeons().remove(0);
    let spots = dungeon.spots();
    let (_, boss_at) = spots.iter().find(|(s, _)| *s == Spot::Boss).unwrap();
    let here = stand(*boss_at);
    step(&mut t, [here[0] + 1.5, here[1], here[2]]);
    let start = Instant::now();
    t.registry.tick(start + Duration::from_secs(1));
    let now = start + Duration::from_millis(1_200);
    let killed = t.registry.kill_mobs(SessionId(1), 32.0, true, now).unwrap();
    let [boss] = &killed.killed[..] else {
        panic!("{:?}", killed.killed);
    };
    assert!(boss.boss);
    assert!(to(&killed.events, 1).iter().any(|event| matches!(
        event,
        WorldEvent::MobHit { mob, died: true, .. } if *mob == boss.entity
    )));
    let mut cleared = Vec::new();
    for step in 1..=25 {
        cleared.extend(to(
            &t.registry.tick(now + Duration::from_millis(40 * step)),
            1,
        ));
    }
    let props: Vec<Prop> = cleared
        .iter()
        .filter_map(|event| match event {
            WorldEvent::PropSpawned { prop, .. } => Some(*prop),
            _ => None,
        })
        .collect();
    assert!(matches!(props[2], Prop::Chest(..)), "{props:?}");
    assert_eq!(props[..2], [Prop::Completion, Prop::Outside]);
    assert!(
        t.registry
            .instance(world)
            .unwrap()
            .dungeon_cleared(dungeon.origin)
    );
}

/// A lair's boss bears its kill quest's two adds a moment after its first ability's use. None
/// stand at its waking. Then its quest's pair stands beside it at the wave role's numbers (1.0
/// / 0.5), tagged `quest minion`. Killed, they pay no experience.
#[test]
fn lair_boss_adds_pay_nothing() {
    use libretrv_world::kill_quests::{ADDS_AFTER, MINION_TAGS};
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let tier_world = TierWorld::of_row(&row).unwrap();
    let alice = t.account("Alice");
    let joined = t
        .registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let alice = joined_entity(&joined, 1);
    let (_, dungeon) = ground(tier_world).mapped_dungeons().remove(0);
    let (boss_at, _) = dungeon.boss_spot().unwrap();
    let here = stand(boss_at);
    step(&mut t, [here[0] + 1.5, here[1], here[2]]);
    let start = Instant::now() + Duration::from_secs(1);
    let at_spot = |view: &MobView| view.home == boss_at;
    let woke = to(&t.registry.tick(start), 1);
    let born: Vec<&MobView> = (woke.iter())
        .filter_map(|event| match event {
            WorldEvent::MobSpawned(view) if at_spot(view) => Some(&**view),
            _ => None,
        })
        .collect();
    let [boss] = born[..] else {
        panic!("the boss alone: {born:?}");
    };
    let boss = boss.clone();
    // Its first ability's use, then its adds.
    let (mut used, mut adds, mut now) = (None, Vec::new(), start);
    while adds.is_empty() {
        now += Duration::from_millis(40);
        assert!(now < start + Duration::from_secs(10), "no adds");
        for event in to(&t.registry.tick(now), 1) {
            match event {
                WorldEvent::MobAttack { mob, .. } if mob == boss.entity => {
                    used.get_or_insert(now);
                }
                WorldEvent::MobSpawned(view) if at_spot(&view) => adds.push(view),
                _ => {}
            }
        }
    }
    let used = used.expect("its first ability came first");
    assert!(now >= used + ADDS_AFTER, "{:?}", now - used);
    let data = libretrv_world::data::Data::builtin();
    let prefab = &data.named(&boss.kind).unwrap().prefab;
    let quests = libretrv_world::world_quests::WorldQuests::builtin();
    let quest = quests.kill(false, prefab).expect("its kill quest");
    let mut kinds: Vec<String> = (adds.iter())
        .map(|view| data.named(&view.kind).unwrap().prefab.clone())
        .collect();
    kinds.sort();
    assert_eq!(kinds, quest.adds(), "{}", quest.quest);
    let tier = data.mob_tier(adept);
    for add in &adds {
        let tagged = MINION_TAGS
            .iter()
            .all(|tag| add.tags.iter().any(|held| held == tag));
        assert!(tagged, "{:?}", add.tags);
        let told: std::collections::BTreeMap<usize, f32> = add.told.iter().copied().collect();
        assert_eq!(
            (add.max_health, told.get(&12)),
            (tier.health, Some(&(tier.outgoing * 0.5)))
        );
    }
    // Killed with the boss and the lair's mobs: a kill's grant each but theirs.
    let later = now + Duration::from_millis(200);
    let killed = t
        .registry
        .kill_mobs(SessionId(1), 8.0, false, later)
        .unwrap();
    let killed: Vec<EntityId> = killed.killed.iter().map(|mob| mob.entity).collect();
    assert!(
        adds.iter().all(|add| killed.contains(&add.entity)),
        "{killed:?}"
    );
    let ticks = (1..=5).map(|step| later + Duration::from_millis(40 * step));
    let told: Vec<_> = ticks.flat_map(|at| t.registry.tick(at)).collect();
    let kills: u32 = grants(&told, alice).iter().map(|&(_, kills)| kills).sum();
    assert_eq!(kills as usize, killed.len() - adds.len(), "{told:?}");
}

/// A large dungeon's lesser boss, at its quest spot (tag 3), has its own quest, and its death ends
/// it. The lair chest comes at the quest's rewards point (its cell + (0.5, 0, -0.5)), then the
/// quest's end. The dungeon's boss and its own quest still stand (a 3-star dungeon's minor bosses
/// once dropped no chest).
#[test]
fn lesser_boss_leaves_lair_chest() {
    use libretrv_world::kill_quests::QuestRole;
    let mut t = harness_of(
        Store::open_in_memory().unwrap(),
        content_with_chest(),
        large_kits_with_lesser,
    );
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let tier_world = TierWorld::of_row(&row).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let ground = ground_of(tier_world, large_kits_with_lesser());
    let (_, dungeon) = ground.mapped_dungeons().remove(0);
    assert_eq!(dungeon.class, KitClass::Large);
    let spots = dungeon.spots();
    let (_, lesser_at) = *spots.iter().find(|(s, _)| *s == Spot::Quest).unwrap();
    let here = stand(lesser_at);
    step(&mut t, [here[0] - 1.5, here[1], here[2]]);
    let start = Instant::now();
    let woke = to(&t.registry.tick(start + Duration::from_secs(1)), 1);
    let elite = woke.iter().find_map(|event| match event {
        WorldEvent::MobSpawned(view) if view.home == lesser_at => Some(view.entity),
        _ => None,
    });
    let elite = elite.expect("the lesser boss is born");
    let quests: Vec<(QuestRole, [i32; 3])> = woke
        .iter()
        .filter_map(|event| match event {
            WorldEvent::KillQuestShown(quest) => Some((quest.role, quest.at)),
            _ => None,
        })
        .collect();
    assert!(
        quests.contains(&(QuestRole::Lesser, lesser_at)),
        "{quests:?}"
    );
    assert_eq!(quests.len(), 2, "the boss's quest and the lesser boss's");
    // Killed alone: its chest at its quest's rewards point, then its quest's end.
    let now = start + Duration::from_millis(1_200);
    let killed = t.registry.kill_mobs(SessionId(1), 3.0, false, now).unwrap();
    let killed: Vec<_> = killed.killed.iter().map(|mob| mob.entity).collect();
    assert_eq!(killed, [elite]);
    let mut told = Vec::new();
    for step in 1..=25 {
        told.extend(to(
            &t.registry.tick(now + Duration::from_millis(40 * step)),
            1,
        ));
    }
    let rewards = [here[0], here[1], here[2] - 1.0];
    let chest = told.iter().position(|event| {
        matches!(event, WorldEvent::PropSpawned { prop: Prop::Chest(_, KitClass::Lair), position, .. } if *position == rewards)
    });
    let ended = told.iter().position(|event| {
        matches!(event, WorldEvent::KillQuestEnded { quest, granted } if quest.role == QuestRole::Lesser && *granted == rewards)
    });
    let (Some(chest), Some(ended)) = (chest, ended) else {
        panic!("{told:?}");
    };
    assert!(chest < ended, "the chest first");
    // The dungeon is not cleared: its boss stands.
    let instance = t.registry.instance(world).unwrap();
    assert!(!instance.dungeon_cleared(dungeon.origin));
    let boss_quest = told.iter().any(|event| {
        matches!(event, WorldEvent::KillQuestEnded { quest, .. } if quest.role == QuestRole::Boss)
    });
    assert!(!boss_quest);
}

/// A large dungeon's quest ends go in the official order and credit by their shape. A room's, its
/// lesser boss's, is `$Quest_Complete` with a room's credit and a lair's clear's experience, then
/// its chest, then its `QuestRewardsGranted`. Its boss's is its quest portals first, then
/// `$Quest_Complete` with a large dungeon's credit and its experience, its chest, its
/// `QuestRewardsGranted`.
#[test]
fn large_dungeon_end_rewards() {
    use libretrv_world::dungeon_runs::ChestRole;
    use libretrv_world::kill_quests::QuestRole;
    let mut t = harness_of(
        Store::open_in_memory().unwrap(),
        content_with_chest(),
        large_kits_with_lesser,
    );
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let ground = ground_of(TierWorld::of_row(&row).unwrap(), large_kits_with_lesser());
    let (_, dungeon) = ground.mapped_dungeons().remove(0);
    let (_, lesser_at) = *dungeon
        .spots()
        .iter()
        .find(|(s, _)| *s == Spot::Quest)
        .unwrap();
    let here = stand(lesser_at);
    step(&mut t, [here[0] - 1.5, here[1], here[2]]);
    let start = Instant::now();
    t.registry.tick(start + Duration::from_secs(1));
    // The index in `told` of the first event `wanted` takes.
    let at = |told: &[WorldEvent], wanted: &dyn Fn(&WorldEvent) -> bool| {
        told.iter()
            .position(wanted)
            .unwrap_or_else(|| panic!("{told:?}"))
    };
    let ended = |t: &mut Harness, start: Instant| {
        let ticks = (1..=25).map(|step| t.registry.tick(start + Duration::from_millis(40 * step)));
        ticks.flat_map(|events| to(&events, 1)).collect::<Vec<_>>()
    };
    // Its room's end.
    let now = start + Duration::from_millis(1_200);
    t.registry.kill_mobs(SessionId(1), 2.0, false, now).unwrap();
    let told = ended(&mut t, now);
    let chat = at(&told, &|event| {
        matches!(
            event,
            WorldEvent::QuestCompleted {
                chest: Some(ChestRole::Room),
                ..
            }
        )
    });
    // Its experience next (the kills' own come before).
    let gained = |event: &WorldEvent| matches!(event, WorldEvent::ExperienceGained { .. });
    let paid = chat + at(&told[chat..], &gained);
    let chest = at(&told, &|event| {
        matches!(
            event,
            WorldEvent::PropSpawned {
                prop: Prop::Chest(_, KitClass::Lair),
                ..
            }
        )
    });
    let granted = at(
        &told,
        &|event| matches!(event, WorldEvent::KillQuestEnded { quest, .. } if quest.role == QuestRole::Lesser),
    );
    assert!(chat < paid && paid < chest && chest < granted, "{told:?}");
    // Its boss's end.
    let later = now + Duration::from_secs(2);
    t.registry
        .kill_mobs(SessionId(1), 64.0, true, later)
        .unwrap();
    let told = ended(&mut t, later);
    let portal = |event: &WorldEvent| {
        matches!(
            event,
            WorldEvent::PropSpawned {
                prop: Prop::Completion | Prop::Outside,
                ..
            }
        )
    };
    let portals = told.iter().rposition(portal).expect("its quest portals");
    let chat = at(&told, &|event| {
        matches!(
            event,
            WorldEvent::QuestCompleted {
                chest: Some(ChestRole::Large),
                ..
            }
        )
    });
    let paid = chat + at(&told[chat..], &gained);
    let chest = at(&told, &|event| {
        matches!(
            event,
            WorldEvent::PropSpawned {
                prop: Prop::Chest(_, KitClass::Large),
                ..
            }
        )
    });
    let granted = at(
        &told,
        &|event| matches!(event, WorldEvent::KillQuestEnded { quest, .. } if quest.role == QuestRole::Boss),
    );
    assert!(
        portals < chat && chat < paid && paid < chest && chest < granted,
        "{told:?}"
    );
}

/// A lair whose boss spot drew Cursed Skulls stands their totem in place of its boss, naming its
/// spot's quest, a named assault of data/world_quests.yaml with its waves. The Loot key starts the
/// waves, and the next comes once a wave's mobs are dead. The last one's end ends the quest as the
/// boss's death would. The totem goes, and the lair chest stands at the quest's rewards point (its
/// cell + (0.5, 0, -0.5)). Then comes the quest's end, and the lair is cleared, the quest credited
/// by its name to the player in it.
#[test]
fn loot_key_starts_cursed_skulls() {
    use libretrv_world::data::{Data, SkullShares};
    use libretrv_world::kill_quests::{Objective, QuestRole};
    use libretrv_world::skulls::Stage;
    let mut content = Arc::unwrap_or_clone(content_with_chest());
    let every = SkullShares {
        lair: 1.0,
        lesser: 0.0,
    };
    content.data = Arc::new(Data::clone(Data::builtin()).with_skulls(every));
    let mut t = harness_with(Store::open_in_memory().unwrap(), Arc::new(content));
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let tier_world = TierWorld::of_row(&row).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let (_, dungeon) = ground(tier_world).mapped_dungeons().remove(0);
    assert_eq!(dungeon.class, KitClass::Lair);
    let (boss_at, _) = dungeon.boss_spot().unwrap();
    let here = stand(boss_at);
    step(&mut t, [here[0] - 1.5, here[1], here[2]]);
    let start = Instant::now();
    let woke = to(&t.registry.tick(start + Duration::from_secs(1)), 1);
    let boss = woke
        .iter()
        .any(|event| matches!(event, WorldEvent::MobSpawned(view) if view.home == boss_at));
    assert!(!boss, "no boss at the skulls' spot");
    let totem = woke.iter().find_map(|event| match event {
        WorldEvent::PropSpawned {
            entity,
            prop: Prop::Skulls,
            position,
            quest: Some(quest),
            ..
        } if *position == here => Some((*entity, *quest)),
        _ => None,
    });
    let (totem, quest) = totem.expect("the totem stands at the boss spot");
    let shown = woke.iter().find_map(|event| match event {
        WorldEvent::KillQuestShown(shown) if shown.quest == quest => Some(shown.clone()),
        _ => None,
    });
    let shown = shown.expect("its quest goes with its column");
    assert_eq!(
        (shown.role, shown.at, shown.ended),
        (QuestRole::Lair, boss_at, false)
    );
    let Objective::Skulls(waves) = &shown.objective else {
        panic!("an assault: {shown:?}");
    };
    let assaults = libretrv_world::world_quests::WorldQuests::builtin()
        .assaults
        .values();
    let mut assaults = assaults.flatten();
    let named = assaults.find(|assault| assault.quest.is_some() && assault.quest == shown.name);
    assert_eq!(
        named.map(|assault| assault.mobs()).as_ref(),
        Some(waves),
        "{shown:?}"
    );
    // The Loot key starts the first wave; each wave's mobs killed bring the next.
    let mut now = start + Duration::from_millis(1_100);
    let mut told = to(&t.registry.use_skulls(SessionId(1), None, now).unwrap(), 1);
    for (index, kinds) in waves.iter().enumerate() {
        let wave = told.iter().rev().find_map(|event| match event {
            WorldEvent::QuestChanged {
                quest: changed,
                stage: Stage::Wave { index: at, mobs },
                ..
            } if *changed == quest && *at == index => Some(mobs.clone()),
            _ => None,
        });
        let wave = wave.unwrap_or_else(|| panic!("wave {index}: {told:?}"));
        assert_eq!(wave.len(), kinds.len());
        let killed = t
            .registry
            .kill_mobs(SessionId(1), 12.0, false, now)
            .unwrap();
        let killed: Vec<_> = killed.killed.iter().map(|mob| mob.entity).collect();
        assert!(
            wave.iter().all(|(mob, _)| killed.contains(mob)),
            "{killed:?}"
        );
        told.clear();
        for _ in 0..15 {
            now += Duration::from_millis(40);
            told.extend(to(&t.registry.tick(now), 1));
        }
    }
    // The last wave's end: the totem goes, the chest at the rewards point, then the quest's end.
    let rewards = [here[0], here[1], here[2] - 1.0];
    let gone = told.iter().position(
        |event| matches!(event, WorldEvent::PropRemoved { entity, .. } if *entity == totem),
    );
    let chest = told.iter().position(|event| {
        matches!(event, WorldEvent::PropSpawned { prop: Prop::Chest(_, KitClass::Lair), position, .. } if *position == rewards)
    });
    let ended = told.iter().position(|event| {
        matches!(event, WorldEvent::KillQuestEnded { quest: ended, granted } if ended.quest == quest && *granted == rewards)
    });
    let (Some(gone), Some(chest), Some(ended)) = (gone, chest, ended) else {
        panic!("{told:?}");
    };
    assert!(
        gone < chest && chest < ended,
        "the totem, the chest, the quest's end"
    );
    let credited = told.iter().filter_map(|event| match event {
        WorldEvent::QuestCompleted { name, chest, .. } => Some((name.clone(), *chest)),
        _ => None,
    });
    let lair = Some(libretrv_world::dungeon_runs::ChestRole::Lair);
    assert_eq!(credited.collect::<Vec<_>>(), [(shown.name.clone(), lair)]);
    let instance = t.registry.instance(world).unwrap();
    assert!(instance.dungeon_cleared(dungeon.origin));
}
