//! A dungeon's teleporters, its wake in a full world, its mob draws, turrets and barricades.

use super::*;

/// A dungeon's teleporters stand once and go with their map columns, as placed objects do: a
/// player who left their columns behind and comes back is shown them again, with their ids.
#[test]
fn teleporters_resend_with_columns() {
    let stream = Some(StreamSettings { radius: 64 });
    let store = Store::open_in_memory().unwrap();
    let mut t = harness_streamed(store, content_with_chest(), kits, stream);
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let (_, dungeon) = ground(TierWorld::of_row(&row).unwrap())
        .mapped_dungeons()
        .remove(0);
    let ends: Vec<[f32; 3]> = (dungeon.spots().into_iter())
        .filter(|(spot, _)| *spot == Spot::Teleporter)
        .map(|(_, at)| stand(at))
        .collect();
    // Its teleporters as `events` show them to her, sorted.
    let shown = |events: &[_]| {
        let mut shown: Vec<_> = (to(events, 1).into_iter())
            .filter_map(|event| match event {
                WorldEvent::PropSpawned {
                    entity,
                    prop: Prop::Teleporter,
                    position,
                    ..
                } if ends.contains(&position) => Some((entity, position)),
                _ => None,
            })
            .collect();
        shown.sort_by_key(|(entity, _)| *entity);
        shown
    };
    // Every column due where she stands.
    let streamed = |t: &mut Harness| {
        let mut events = Vec::new();
        for _ in 0..64 {
            let batch = t.registry.columns_due(SessionId(1), 64);
            if batch.is_empty() {
                return events;
            }
            events.extend(batch);
        }
        panic!("streaming never settled");
    };
    let here = ends[0];
    step(&mut t, here);
    assert!(shown(&streamed(&mut t)).is_empty());
    let start = Instant::now();
    let stood = shown(&t.registry.tick(start));
    assert_eq!(stood.len(), 2);
    // Far off, its columns forgotten; back, they go again with the same teleporters, none made
    // anew.
    step(&mut t, [here[0] + 400.0, here[1], here[2]]);
    assert!(shown(&streamed(&mut t)).is_empty());
    let check = tuning().dungeons.check;
    t.registry.tick(start + check);
    step(&mut t, here);
    assert!(shown(&t.registry.tick(start + check * 2)).is_empty());
    assert_eq!(shown(&streamed(&mut t)), stood);
}

/// A dungeon whose boss finds the world full stays asleep, its teleporters standing, and wakes with
/// it once there is room.
#[test]
fn full_world_delays_boss_wake() {
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let (_, dungeon) = ground_of(TierWorld::of_row(&row).unwrap(), kits())
        .mapped_dungeons()
        .remove(0);
    let spots = dungeon.spots();
    let (_, boss_at) = spots.iter().find(|(s, _)| *s == Spot::Boss).unwrap();
    let here = stand(*boss_at);
    step(&mut t, [here[0] + 1.5, here[1], here[2]]);
    let start = Instant::now();
    let fae = mob("fae", 50.0);
    for count in [5, 1] {
        while t
            .registry
            .spawn_mobs(SessionId(1), fae.clone(), count, start)
            .is_ok()
        {}
    }
    let boss_born = |events: &[_]| {
        to(events, 1)
            .iter()
            .any(|event| matches!(event, WorldEvent::MobSpawned(view) if view.home == *boss_at))
    };
    // Its teleporters stand all the same.
    let full = t.registry.tick(start);
    assert!(!boss_born(&full));
    let teleporters = to(&full, 1).into_iter().filter(|event| {
        matches!(
            event,
            WorldEvent::PropSpawned {
                prop: Prop::Teleporter,
                ..
            }
        )
    });
    assert_eq!(teleporters.count(), 2);
    t.registry.despawn_mobs(SessionId(1), start).unwrap();
    let later = start + tuning().dungeons.check;
    assert!(boss_born(&t.registry.tick(later)));
}

/// A dungeon's mobs draw by their kind's `MobKind::plan`, never its zone plan.
#[test]
fn mobs_draw_by_kind_plan() {
    use libretrv_world::mobs::{BossPlan, MobKind, MobRole};
    let data = libretrv_world::data::Data::builtin();
    let mut content = Arc::unwrap_or_clone(content_with_chest());
    let plan = Arc::new(BossPlan {
        sequences: Vec::new(),
        action: 2.0,
        search: 0.0,
        retarget: Duration::from_secs(10),
        near: 0.0,
        back: 0.0,
        hold: 0.0,
        stays: false,
        returns: false,
        from_end: false,
        roster: false,
        throws: None,
        shoots: None,
        phases: None,
        wander: None,
    });
    // Every biome's dungeon mobs and mini bosses.
    let kinds = Biome::ALL.into_iter().flat_map(|biome| {
        let mobs = data.biome(biome);
        mobs.dungeon_mobs.mobs().chain(mobs.mini_bosses.mobs())
    });
    for kind in kinds {
        let seed = content.mob_seed(kind, 0, MobRole::Normal);
        let mob = MobKind {
            attack: seed.attack,
            bounds: seed.bounds,
            gravity: seed.gravity,
            reach: seed.reach,
            moves: Vec::new(),
            plan: None,
            zone_plan: Some(Arc::clone(&plan)),
            prefab: Arc::default(),
            body: None,
            hit: None,
            walks: true,
            stance: libretrv_world::mobs::Stance::Walks,
        };
        content.mob_kinds.insert(kind, mob);
    }
    let mut t = harness_with(Store::open_in_memory().unwrap(), Arc::new(content));
    let world = (t.registry)
        .fixed_tier_world(&mut t.store, ZoneLevel::new(1).unwrap())
        .unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let tier = TierWorld::of_row(&row).unwrap();
    let (_, dungeon) = ground(tier).mapped_dungeons().remove(0);
    let seed = PlayerSeed::new(t.account("Alice")).with_max_health(1e9);
    let joined = t.registry.join(&mut t.store, world, SessionId(1), seed);
    let alice = crate::common::joined_entity(&joined.unwrap(), 1);
    let spots = dungeon.spots();
    let (_, boss_at) = spots.iter().find(|(s, _)| *s == Spot::Boss).unwrap();
    let here = stand(*boss_at);
    step(&mut t, [here[0] + 1.5, here[1], here[2]]);
    // The dungeon's own mobs, not the open ground's, which stand farther.
    let in_dungeon = |at: [f32; 3]| (at[0] - here[0]).hypot(at[2] - here[2]) < 12.0;
    let start = Instant::now();
    let mut mobs = Vec::new();
    let mut swung = std::collections::BTreeSet::new();
    for tick in 0..150 {
        for event in to(
            &t.registry.tick(start + libretrv_world::mobs::TICK * tick),
            1,
        ) {
            match event {
                WorldEvent::MobSpawned(view)
                    if in_dungeon(view.position) && view.home != *boss_at =>
                {
                    mobs.push(view.entity);
                }
                WorldEvent::MobAttack { mob, target, .. } if target == alice => {
                    swung.insert(mob);
                }
                _ => {}
            }
        }
    }
    let swung: Vec<bool> = mobs.iter().map(|mob| swung.contains(mob)).collect();
    assert_eq!(swung, [true, true]);
}

#[test]
fn clear_drops_turret_and_barricade() {
    use libretrv_content::kiwi::{self, Cell, ChunkCells, KiwiColumn};
    use libretrv_world::{BlockPos, column_origin};
    let mut t = harness_with(Store::open_in_memory().unwrap(), content_with_fireball());
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let alice = PlayerSeed::new(t.account("Alice"));
    t.registry
        .join(&mut t.store, world, SessionId(1), alice)
        .unwrap();
    let (_, dungeon) = ground_of(TierWorld::of_row(&row).unwrap(), kits())
        .mapped_dungeons()
        .remove(0);
    let [x, y, z] = dungeon.origin;
    let placed = dungeon.layout.placed[0];
    let traps = TRAPS.map(|(pos, ..)| {
        let [px, py, pz] = placed.at(pos);
        BlockPos::new(x + px, y + py, z + pz)
    });
    let (spike, barricade) = (traps[1], traps[2]);
    let cells = |t: &Harness| -> [Cell; 7] {
        let instance = t.registry.instance(world).unwrap();
        traps.map(|pos| instance.cell_at(pos, false).unwrap())
    };
    let before = cells(&t);
    assert_eq!(before.map(|cell| cell.kind), TRAPS.map(|(_, kind, _)| kind));
    assert!(before.iter().all(|cell| cell.data >> 24 & 7 == 0), "on");
    // Beside the boss: the dungeon wakes, and the boss falls to her blows.
    let spots = dungeon.spots();
    let (_, boss_at) = spots.iter().find(|(s, _)| *s == Spot::Boss).unwrap();
    let here = stand(*boss_at);
    step(&mut t, [here[0] + 1.5, here[1], here[2]]);
    let start = Instant::now();
    t.registry.tick(start);
    let mut now = start;
    let frame = loop {
        now += Duration::from_millis(40);
        assert!(now < start + Duration::from_secs(5), "no clear");
        let struck = t
            .registry
            .strike(SessionId(1), Strike::Ability, Some(&BLOW), now, &everyone)
            .unwrap();
        let mut told = to(&struck.events, 1);
        told.extend(to(&t.registry.tick(now), 1));
        if told.contains(&WorldEvent::DungeonsCleared) {
            break told;
        }
    };
    // One block change in that frame: the turrets and falling trap off, the barricade air, the
    // spike as it was.
    let changed: Vec<Vec<BlockPos>> = frame
        .iter()
        .filter_map(|event| match event {
            WorldEvent::BlocksChanged(changes) => Some(changes.iter().map(|c| c.pos).collect()),
            _ => None,
        })
        .collect();
    let mut moved: Vec<BlockPos> = traps.into_iter().filter(|&pos| pos != spike).collect();
    moved.sort_unstable();
    assert_eq!(changed, [moved]);
    let after = cells(&t);
    for (was, cell) in before.into_iter().zip(after) {
        match was.kind {
            150 => assert_eq!(cell, was),
            157 => assert_eq!(cell.kind, 0),
            _ => assert_eq!((cell.kind, cell.data), (was.kind, was.data | 7 << 24)),
        }
    }
    // A column built now agrees, and the barricade's record is gone with it.
    let instance = t.registry.instance(world).unwrap();
    for (pos, cell) in traps.into_iter().zip(after) {
        let origin = column_origin(pos.x, pos.z);
        let blob = instance.column(origin, false).unwrap().unwrap().column;
        let column = KiwiColumn::decode(&kiwi::inflate_column(&blob).unwrap()).unwrap();
        let chunk = &column.chunks[usize::try_from(pos.y / 16).unwrap()];
        let local = [pos.x - origin[0], pos.y % 16, pos.z - origin[1]];
        let [lx, ly, lz] = local.map(|v| usize::try_from(v).unwrap());
        let index = ChunkCells::index(lx, ly, lz).unwrap();
        assert_eq!(chunk.cells.as_ref().unwrap().get(index), Some(cell));
        let records = chunk.records().unwrap().block_entities;
        let recorded = records.iter().any(|record| record.pos == local);
        assert_eq!(recorded, pos != barricade, "{pos}");
    }
    assert_eq!(instance.edit_count(), 0, "nothing for the store");
    // Off, the turrets shoot no more, though their slots come by 7.5 s.
    let mut shots = 0;
    while now < start + Duration::from_secs(8) {
        now += Duration::from_millis(40);
        let told = to(&t.registry.tick(now), 1);
        let trap_spawn = |event: &&WorldEvent| matches!(event, WorldEvent::AbilityEntitySpawned(view) if view.trap);
        shots += told.iter().filter(trap_spawn).count();
    }
    assert_eq!(shots, 0);
}

/// Where a shadow dungeon's wing lies ([`shadow_kits`]): its plug, on the room's socket, as a cell
/// of the room.
const WING: [i32; 3] = [9, 0, 0];
/// Its room's barricade, then its wing's, each as a cell of its piece.
const BARRICADES: [[i32; 3]; 2] = [[8, 1, 8], [2, 1, 2]];

/// A shadow dungeon in every biome, as an admin would place one ([`Kits::with_biomes`] sets its
/// draws by hand; a kit data/shadow_tower.yaml names is in no draw otherwise). It is made up but
/// named after one of that file's kits. A 9 * 9 room holds its boss's spot and an elite's, and a 3 *
/// 3 wing at [`WING`] holds another elite's. Each piece holds its [`BARRICADES`].
fn shadow_kits() -> Kits {
    kits_named(&libretrv_world::tower::TowerData::builtin().kits[0])
}

/// [`shadow_kits`]' dungeon under the kit name `name`.
fn kits_named(name: &str) -> Kits {
    let mut source = MemoryPieces::new();
    let tag = |number, pos| Joint {
        number,
        turns: 0,
        pos,
    };
    let mut piece = |name: &str, side: i32, plug, barricade, tags| {
        let path = PathBuf::from(format!("{name}.blueprint"));
        let floor = (0..side).flat_map(|x| (0..side).map(move |z| ([x, 0, z], 21)));
        let cells = floor.chain([(barricade, 157)]);
        let cells = cells.map(|(pos, kind)| PieceCell { pos, kind, data: 0 });
        let cells: Vec<_> = cells.collect();
        let shape = PieceShape {
            name: name.into(),
            path: path.clone(),
            plug: tag(plug, [0, 0, 0]),
            sockets: Vec::new(),
            tags,
            bounds: BoundingBox {
                min: [0, 0, 0],
                max: [side - 1, 1, side - 1],
            },
            collisions: Vec::new(),
            cells: cells.len(),
        };
        let cells = PieceCells {
            cells,
            ..PieceCells::default()
        };
        source.insert(path, cells);
        shape
    };
    let tags = vec![tag(4, [4, 1, 4]), tag(3, [1, 1, 7])];
    let mut room = piece("room", 9, 0, BARRICADES[0], tags);
    room.sockets.push(tag(1, WING));
    let wing = piece("wing", 3, 1, BARRICADES[1], vec![tag(3, [1, 1, 1])]);
    let pieces = [room, wing].map(|shape| KitPiece {
        shape: Arc::new(shape),
        quantity: 1,
        weight: 1.0,
    });
    let kit = Kit {
        name: name.into(),
        kind: KitKind::Lair,
        pieces: pieces.into(),
        bounds: None,
        skipped: Vec::new(),
        folder: String::new(),
        captured: false,
    };
    Kits::with_biomes(vec![(kit, Biome::ALL.to_vec())], Arc::new(source))
}

/// In any adventure dungeon, a shadow dungeon or a large one as Luminopolis's Command Centre (whose
/// two "minor" wings hold barricades.dungeons kit), a part's barricade goes
/// when its elite dies, and the rest at the clear.
#[test]
fn elite_death_opens_barricade() {
    let both: [fn() -> Kits; 2] = [shadow_kits, || kits_named("luminopolis_commandcentre")];
    for kits in both {
        let (barricades, [at_elite, at_clear]) = opened(kits);
        assert_eq!(at_elite, [vec![barricades[0]]]);
        assert_eq!(at_clear, [vec![barricades[1]]]);
    }
}

/// A dungeon woken with room in the world's mobs for its boss alone leaves its lesser bosses
/// unborn, with no quest. The barricades that waited on them stand open from its wake, so that its
/// boss can be reached. Its death clears it.
#[test]
fn boss_only_wake_opens_barricades() {
    use libretrv_world::BlockPos;
    let kits = || kits_named("luminopolis_commandcentre");
    let mut t = harness_of(Store::open_in_memory().unwrap(), content_with_chest(), kits);
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let alice = PlayerSeed::new(t.account("Alice"));
    t.registry
        .join(&mut t.store, world, SessionId(1), alice)
        .unwrap();
    let ground = ground_of(TierWorld::of_row(&row).unwrap(), kits());
    let (_, dungeon) = ground.mapped_dungeons().remove(0);
    let [x, y, z] = dungeon.origin;
    let barricades = [0, 1].map(|part| {
        let [px, py, pz] = dungeon.layout.placed[part].at(BARRICADES[part]);
        BlockPos::new(x + px, y + py, z + pz)
    });
    let mut both = barricades.to_vec();
    both.sort_unstable();
    let spots = dungeon.spots();
    let (_, boss) = spots.iter().find(|(spot, _)| *spot == Spot::Boss).unwrap();
    // The world's mobs one short of full.
    let start = Instant::now();
    let held = |t: &Harness| t.registry.instance(world).unwrap().mob_count();
    while held(&t) + 1 < tuning().world.max_mobs {
        let fae = mob("fae", 50.0);
        t.registry.spawn_mobs(SessionId(1), fae, 1, start).unwrap();
    }
    step(&mut t, stand(*boss));
    let told = to(&t.registry.tick(start), 1);
    let born = told.iter().filter_map(|event| match event {
        WorldEvent::MobSpawned(view) => Some(view.home),
        _ => None,
    });
    assert_eq!(born.collect::<Vec<_>>(), [*boss]);
    let changed = told.iter().filter_map(|event| match event {
        WorldEvent::BlocksChanged(changes) => {
            let mut cells: Vec<BlockPos> = changes.iter().map(|c| c.pos).collect();
            cells.sort_unstable();
            Some(cells)
        }
        _ => None,
    });
    assert_eq!(changed.collect::<Vec<_>>(), [both]);
    let killed = t
        .registry
        .kill_mobs(SessionId(1), 8.0, true, start)
        .unwrap();
    assert_eq!(killed.killed.len(), 1);
    let told = to(&t.registry.tick(start + tuning().dungeons.check), 1);
    assert!(told.contains(&WorldEvent::DungeonsCleared));
}

/// In an adventure world of `kits`, its dungeon's [`BARRICADES`] and the cells each block change
/// turned to air (sorted) at the check after the room's elite died, then at the boss's: the clear.
fn opened(
    kits: fn() -> Kits,
) -> (
    [libretrv_world::BlockPos; 2],
    [Vec<Vec<libretrv_world::BlockPos>>; 2],
) {
    use libretrv_world::BlockPos;
    let store = Store::open_in_memory().unwrap();
    let mut t = harness_of(store, content_with_chest(), kits);
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let alice = PlayerSeed::new(t.account("Alice"));
    t.registry
        .join(&mut t.store, world, SessionId(1), alice)
        .unwrap();
    let ground = ground_of(TierWorld::of_row(&row).unwrap(), kits());
    let (_, dungeon) = ground.mapped_dungeons().remove(0);
    let [x, y, z] = dungeon.origin;
    let barricades = [0, 1].map(|part| {
        let [px, py, pz] = dungeon.layout.placed[part].at(BARRICADES[part]);
        BlockPos::new(x + px, y + py, z + pz)
    });
    let spot = |part, wanted| {
        let mut spots = dungeon.spots_of(part).into_iter();
        spots.find(|&(kind, _)| kind == wanted).unwrap().1
    };
    let (elite, boss) = (spot(0, Spot::Quest), spot(0, Spot::Boss));
    // From where a mob stands, a shot straight up meets it alone; what it tells.
    let shoot = |t: &mut Harness, at: [i32; 3], now| {
        let here = stand(at);
        step(t, here);
        let shot = Strike::Shot {
            origin: here,
            direction: [0.0, 1.0, 0.0],
        };
        let registry = &mut t.registry;
        let struck = registry.strike(SessionId(1), shot, Some(&BLOW), now, &everyone);
        let struck = struck.unwrap();
        assert_eq!(struck.hits, 1);
        to(&struck.events, 1)
    };
    let changed = |told: &[WorldEvent]| -> Vec<Vec<BlockPos>> {
        let changes = told.iter().filter_map(|event| match event {
            WorldEvent::BlocksChanged(changes) => {
                let mut cells: Vec<BlockPos> = changes.iter().map(|c| c.pos).collect();
                cells.sort_unstable();
                Some(cells)
            }
            _ => None,
        });
        changes.collect()
    };
    let start = Instant::now();
    step(&mut t, stand(elite));
    t.registry.tick(start);
    shoot(&mut t, elite, start);
    let now = start + tuning().dungeons.check;
    let told = to(&t.registry.tick(now), 1);
    let at_elite = changed(&told);
    assert!(!told.contains(&WorldEvent::DungeonsCleared));
    let mut told = shoot(&mut t, boss, now);
    told.extend(to(&t.registry.tick(now + tuning().dungeons.check), 1));
    assert!(told.contains(&WorldEvent::DungeonsCleared));
    (barricades, [at_elite, changed(&told)])
}
