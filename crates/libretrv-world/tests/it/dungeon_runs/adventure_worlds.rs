//! Adventure worlds: what they tell, their rest and stop, their residents and caves.

use super::*;

/// The names of every biome's open-ground mobs.
fn all_kinds() -> std::collections::BTreeSet<&'static str> {
    let data = libretrv_world::data::Data::builtin();
    let open = Biome::ALL
        .into_iter()
        .flat_map(|b| data.biome(b).open_ground.iter().copied());
    let laid = open.chain(data.spawn_layers().mobs());
    laid.map(|id| data.mob(id).name.as_str()).collect()
}

/// The land-world regression of the fog per world: a fresh
/// world gives a lone player its own cells alone, and it gets the same back when it rejoins.
#[test]
fn world_tells_player_explored_cells() {
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let alice = t.account("Alice");
    let joined = t
        .registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let seen = |events: &[WorldEvent]| -> Vec<libretrv_world::explored::Region> {
        events
            .iter()
            .filter_map(|event| match event {
                WorldEvent::Explored { regions } => Some(regions.clone()),
                _ => None,
            })
            .flatten()
            .collect()
    };
    let first = seen(&to(&joined, 1));
    assert!(
        !first.is_empty(),
        "the cells around its spawn, at its entry"
    );
    let spawn = t
        .registry
        .instance(world)
        .unwrap()
        .player(SessionId(1))
        .unwrap()
        .position;
    let mut known = libretrv_world::explored::Explored::default();
    known.reveal(spawn.to_array());
    assert_eq!(first, known.regions());
    // Standing still tells nothing; going 600 blocks tells the regions it saw anew.
    let moved = t
        .registry
        .move_player(SessionId(1), spawn, Rotation::default(), [0.0; 3])
        .unwrap();
    assert!(seen(&to(&moved, 1)).is_empty());
    let far = Position::new(spawn.x + 600.0, spawn.y, spawn.z);
    let moved = t
        .registry
        .move_player(SessionId(1), far, Rotation::default(), [0.0; 3])
        .unwrap();
    let next = seen(&to(&moved, 1));
    assert!(!next.is_empty());
    // It leaves and comes back: what it saw comes back with it, both places.
    t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    let again = t
        .registry
        .join(&mut t.store, world, SessionId(2), PlayerSeed::new(alice))
        .unwrap();
    let back = seen(&to(&again, 2));
    known.reveal(far.to_array());
    assert_eq!(back, known.regions());
    // The hub's players get none.
    let bob = t.account("Bob");
    let hub = t
        .registry
        .join_hub(&mut t.store, SessionId(3), PlayerSeed::new(bob))
        .unwrap();
    assert!(seen(&to(&hub, 3)).is_empty());
}

/// On the Drowned World the fog is the world's. A second player joining gets the cells the first
/// revealed with its entry, and each is sent the cells the other reveals.
#[test]
fn second_player_gets_explored_cells() {
    use libretrv_world::Outgoing;
    use libretrv_world::explored::{ADVENTURE2_REACH, Explored, Region};
    use libretrv_world::worlds::adventure2::WorldKey;
    let level = ZoneLevel::new(12).unwrap();
    let content = content_with_chest();
    let flat = flat_worlds(&content.blocks);
    let blocks = content.blocks.clone();
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        if let Some(world) = spec.tier {
            let key = WorldKey::of("drowned").unwrap();
            let ground =
                AdventureGround::new(TierWorld::adventure2(key, level, world.seed), template())?;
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
    let seen = |events: &[Outgoing], session| -> Vec<Region> {
        let told = to(events, session).into_iter();
        let regions = told.filter_map(|event| match event {
            WorldEvent::Explored { regions } => Some(regions),
            _ => None,
        });
        regions.flatten().collect()
    };
    let at = |t: &Harness, session| {
        t.instance(world)
            .player(SessionId(session))
            .unwrap()
            .position
    };
    let go = |t: &mut Harness, session, to: Position| {
        (t.registry)
            .move_player(SessionId(session), to, Rotation::default(), [0.0; 3])
            .unwrap()
    };
    let mut known = Explored::default();
    // A fresh world: Alice's entry holds her own disc alone; then she goes 600 blocks east.
    let alice = PlayerSeed::new(t.account("Alice"));
    let joined = t.registry.join(&mut t.store, world, SessionId(1), alice);
    let spawn = at(&t, 1);
    assert_eq!(
        seen(&joined.unwrap(), 1),
        known.reveal_disc(spawn.to_array())
    );
    let east = Position::new(spawn.x + 600.0, spawn.y, spawn.z);
    let moved = go(&mut t, 1, east);
    assert_eq!(
        seen(&moved, 1),
        known.reveal_within(east.to_array(), ADVENTURE2_REACH)
    );
    // Bob's entry holds every cell the world has seen, Alice's far ones too.
    let bob = PlayerSeed::new(t.account("Bob"));
    let joined = t
        .registry
        .join(&mut t.store, world, SessionId(2), bob)
        .unwrap();
    let arrival = at(&t, 2);
    let anew = known.reveal_disc(arrival.to_array());
    assert!(known.has(east.x as i32, east.z as i32));
    assert_eq!(seen(&joined, 2), known.regions());
    assert_eq!(
        seen(&joined, 1),
        anew,
        "Alice is told of the cells Bob's disc revealed"
    );
    // Bob goes 600 blocks west: both are told of the regions that changed, whole.
    let west = Position::new(arrival.x - 600.0, arrival.y, arrival.z);
    let moved = go(&mut t, 2, west);
    let changed = known.reveal_within(west.to_array(), ADVENTURE2_REACH);
    assert!(!changed.is_empty());
    assert_eq!(
        (seen(&moved, 1), seen(&moved, 2)),
        (changed.clone(), changed)
    );
}

#[test]
fn empty_world_stops_and_restores() {
    use libretrv_world::Rest;
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let start = Instant::now();
    assert_eq!(t.registry.rest(start), Rest::Busy);
    let instance = t.registry.instance(world).unwrap();
    let spawn = instance.player(SessionId(1)).unwrap().position;
    let far = Position::new(spawn.x + 600.0, spawn.y, spawn.z);
    (t.registry)
        .move_player(SessionId(1), far, Rotation::default(), [0.0; 3])
        .unwrap();
    t.registry.tick(start);
    t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    // Its residents fall asleep (spawner.sleep_after); then nothing moves or waits in it.
    let mut at = start;
    while t.registry.rest(at) == Rest::Busy && at < start + Duration::from_secs(60) {
        at += Duration::from_secs(1);
        t.registry.tick(at);
    }
    assert!(matches!(t.registry.rest(at), Rest::Until(_)), "it rests");
    assert!(t.registry.stop_idle(&mut t.store, world, at));
    assert!(t.registry.instance(world).is_none());
    // Its next load takes back what it held in memory alone: the fog Alice cleared, both places.
    t.registry.load(&mut t.store, world).unwrap();
    let again = t
        .registry
        .join(&mut t.store, world, SessionId(2), PlayerSeed::new(alice))
        .unwrap();
    let seen: Vec<_> = (to(&again, 2).into_iter())
        .filter_map(|event| match event {
            WorldEvent::Explored { regions } => Some(regions),
            _ => None,
        })
        .flatten()
        .collect();
    let mut known = libretrv_world::explored::Explored::default();
    known.reveal(spawn.to_array());
    known.reveal(far.to_array());
    assert_eq!(seen, known.regions());
}

/// A world whose lair was cleared stops idle and comes back with the lair's completion portals
/// standing from its load at the same cells, each leading where it led.
#[test]
fn completion_portals_survive_idle_stop() {
    use libretrv_world::Rest;
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let start = Instant::now();
    lair_cleared(&mut t, &[(1, 1.5, 0.0)], start);
    // The quest portals the player of `session` is shown, in their order, and where each takes
    // her from beside it.
    let quest_portals = |t: &mut Harness, session: u64, now| {
        let shown = t.registry.show_mobs(SessionId(session), now).unwrap();
        let portals: Vec<_> = (to(&shown, session).into_iter())
            .filter_map(|event| match event {
                WorldEvent::PropSpawned {
                    entity,
                    prop: prop @ (Prop::Completion | Prop::Outside),
                    position,
                    ..
                } => Some((entity, prop, position)),
                _ => None,
            })
            .collect();
        let led = portals.into_iter().map(|(entity, prop, at)| {
            put(t, session, [at[0], at[1], at[2] + 1.0]);
            let to = t.registry.portal_use(SessionId(session), Some(entity));
            (prop, at, to.expect("it takes her"))
        });
        led.collect::<Vec<_>>()
    };
    let before = quest_portals(&mut t, 1, start);
    let [
        (Prop::Completion, one, to_other),
        (Prop::Outside, other, to_one),
    ] = before[..]
    else {
        panic!("{before:?}");
    };
    assert_eq!([to_other, to_one], [other, one], "each to the other");
    // She leaves; its lair and residents fall asleep, and it stops.
    t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    let mut at = start + Duration::from_secs(2);
    while t.registry.rest(at) == Rest::Busy && at < start + Duration::from_secs(300) {
        at += Duration::from_secs(1);
        t.registry.tick(at);
    }
    assert!(t.registry.stop_idle(&mut t.store, world, at), "it stops");
    assert!(t.registry.instance(world).is_none());
    // Loaded again, before anyone comes near the lair: the same portals at the same cells, each
    // leading where it led.
    t.registry.load(&mut t.store, world).unwrap();
    t.registry
        .join(&mut t.store, world, SessionId(2), PlayerSeed::new(alice))
        .unwrap();
    assert_eq!(quest_portals(&mut t, 2, at), before);
}

/// A cleared lair's boss chest that nobody broke outlives the lair's sleep and its world's idle
/// stop, its hits as they were, and breaks at its last hit.
#[test]
fn unbroken_chest_survives_idle_stop() {
    use libretrv_world::Rest;
    let sleep_after = tuning().dungeons.sleep_after;
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let start = Instant::now();
    let (_, cleared) = lair_cleared(&mut t, &[(1, 1.5, 0.0)], start);
    let chest_at = (to(&cleared, 1).into_iter())
        .find_map(|event| match event {
            WorldEvent::PropSpawned {
                prop: Prop::Chest(..),
                position,
                ..
            } => Some(position),
            _ => None,
        })
        .expect("the boss's chest");
    // The hits it has left after a swing of the player of `session` beside it at `now`.
    let swing = |t: &mut Harness, session: u64, now| {
        put(t, session, [chest_at[0] + 0.5, chest_at[1], chest_at[2]]);
        let struck = t.registry.strike(
            SessionId(session),
            Strike::Swing { yaw: None },
            None,
            now,
            &everyone,
        );
        let left = to(&struck.unwrap().events, session).into_iter();
        let left = left.filter_map(|event| match event {
            WorldEvent::PropHit { health_after, .. } => Some(health_after),
            _ => None,
        });
        left.collect::<Vec<_>>()
    };
    let now = start + Duration::from_secs(2);
    assert_eq!(swing(&mut t, 1, now), [2]);
    // She goes 400 blocks off for longer than the lair sleeps after: the chest stays.
    put(
        &mut t,
        1,
        [chest_at[0] + 400.0, chest_at[1] + 40.0, chest_at[2] + 400.0],
    );
    let away = now + Duration::from_secs(1);
    t.registry.tick(away);
    let slept = to(
        &t.registry.tick(away + sleep_after + Duration::from_secs(1)),
        1,
    );
    assert!(
        !slept
            .iter()
            .any(|event| matches!(event, WorldEvent::PropRemoved { .. })),
        "{slept:?}"
    );
    // She leaves, the world rests and stops; loaded again, the chest stands with its 2 hits.
    t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    let mut at = away + sleep_after + Duration::from_secs(2);
    while t.registry.rest(at) == Rest::Busy && at < start + Duration::from_secs(400) {
        at += Duration::from_secs(1);
        t.registry.tick(at);
    }
    assert!(t.registry.stop_idle(&mut t.store, world, at), "it stops");
    t.registry.load(&mut t.store, world).unwrap();
    t.registry
        .join(&mut t.store, world, SessionId(2), PlayerSeed::new(alice))
        .unwrap();
    let shown = t.registry.show_mobs(SessionId(2), at).unwrap();
    let chests: Vec<_> = (to(&shown, 2).into_iter())
        .filter_map(|event| match event {
            WorldEvent::PropSpawned {
                prop: Prop::Chest(..),
                position,
                health,
                ..
            } => Some((position, health)),
            _ => None,
        })
        .collect();
    assert_eq!(chests, [(chest_at, 2)]);
    let now = at + Duration::from_secs(1);
    assert_eq!(swing(&mut t, 2, now), [1]);
    assert_eq!(swing(&mut t, 2, now + Duration::from_secs(1)), [0]);
}

#[test]
fn join_wakes_reach_then_streams() {
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let laid = |t: &Harness| t.registry.instance(world).unwrap().laid_columns();
    let spawner = tuning().spawner;
    let reach = (spawner.wake_radius / 16.0).ceil() as usize + 1;
    let start = Instant::now();
    t.registry.tick(start);
    // The squares of columns a waking player might reach, and a budget of its circle.
    let first = laid(&t);
    assert!(
        first <= (2 * reach + 1).pow(2) + spawner.populate_per_tick,
        "{first}"
    );
    let circle = libretrv_world::stream::stream_offsets(libretrv_world::stream::STREAM_RADIUS);
    let tick = libretrv_world::mobs::TICK;
    for step in 1..=40 {
        t.registry.tick(start + tick * step);
    }
    let whole = laid(&t);
    assert!(whole >= circle.len(), "{whole} of {}", circle.len());
    t.registry.tick(start + tick * 41);
    assert_eq!(laid(&t), whole, "nothing more to lay where it stands");
}

#[test]
fn attacks_wear_an_adventure_worlds_ground() {
    use libretrv_world::attack::AttackReach;
    use libretrv_world::wear::BlockTool;
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let spawn = t
        .registry
        .instance(world)
        .unwrap()
        .player(SessionId(1))
        .unwrap()
        .position;
    let instance = t.registry.instance(world).unwrap();
    let below = libretrv_world::BlockPos::new(
        spawn.x.floor() as i32,
        spawn.y.floor() as i32 - 1,
        spawn.z.floor() as i32,
    );
    eprintln!(
        "spawn {spawn:?} below {:?} cell {:?} block {:?}",
        below,
        instance.cell_at(below, false),
        instance.block_at(below)
    );
    let tool = BlockTool {
        power: 200,
        damage: 100,
        damage_type: 0,
    };
    let hits = t
        .registry
        .attack_blocks(SessionId(1), AttackReach::Around, tool, Instant::now())
        .unwrap();
    assert!(!hits.events.is_empty(), "the ground under it wears");
}

/// The residents the ticks from `start` wake, one check apart, for `checks` checks: the views of
/// the open ground's mobs, and how many of those listed in `watched` went back to sleep.
fn residents_over(
    t: &mut Harness,
    start: Instant,
    checks: u32,
    watched: &[MobView],
) -> (Vec<MobView>, usize) {
    let spawn_check = tuning().spawner.check;
    let mut born = Vec::new();
    let mut slept = 0;
    for check in 0..checks {
        for event in to(&t.registry.tick(start + spawn_check * check), 1) {
            match event {
                WorldEvent::MobSpawned(view) if all_kinds().contains(view.kind.as_str()) => {
                    born.push(*view);
                }
                WorldEvent::MobRemoved { mob, .. }
                    if watched.iter().any(|view| view.entity == mob) =>
                {
                    slept += 1;
                }
                _ => {}
            }
        }
    }
    (born, slept)
}

#[test]
fn residents_spawn_once_per_column() {
    let clear = libretrv_world::data::Data::builtin()
        .spawn_layers()
        .arrival_clear();
    let spawner = tuning().spawner;
    let (spawn_check, sleep_after) = (spawner.check, spawner.sleep_after);
    let mut t = harness();
    let uber = ZoneLevel::new(4).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, uber).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let spawn = t
        .registry
        .instance(world)
        .unwrap()
        .player(SessionId(1))
        .unwrap()
        .position;
    let start = Instant::now();
    let (born, _) = residents_over(&mut t, start, 2, &[]);
    assert!(!born.is_empty(), "the ground round the spawn has residents");
    for view in &born {
        let [dx, dz] = [view.position[0] - spawn.x, view.position[2] - spawn.z];
        let away = (dx * dx + dz * dz).sqrt();
        assert!(away <= spawner.wake_radius + 1.0, "{view:?}");
        assert!(
            away >= clear - 1.0,
            "the spawn's ring stays clear: {view:?}"
        );
    }
    // Standing still, nothing new comes: the columns are populated and their residents awake.
    let (again, _) = residents_over(&mut t, start + spawn_check * 2, 5, &[]);
    assert!(again.is_empty(), "{again:?}");
    // Far away, those left behind leave her sight at once and go to sleep, and the residents
    // there wake.
    let far = Position::new(spawn.x + 400.0, spawn.y, spawn.z);
    t.registry
        .move_player(SessionId(1), far, Rotation::default(), [0.0; 3])
        .unwrap();
    let kept = |t: &Harness| {
        let instance = t.registry.instance(world).unwrap();
        born.iter()
            .filter(|view| instance.mob(view.entity).is_some())
            .count()
    };
    let later = start + spawn_check * 7;
    let (_, gone) = residents_over(&mut t, later, 2, &born);
    assert_eq!(gone, born.len(), "out of her sight");
    assert_eq!(kept(&t), born.len(), "not asleep before sleep_after");
    residents_over(&mut t, later + sleep_after + spawn_check, 2, &born);
    assert_eq!(kept(&t), 0);
    // Back at the spawn, the same residents wake at their homes, and no others.
    t.registry
        .move_player(SessionId(1), spawn, Rotation::default(), [0.0; 3])
        .unwrap();
    let back = later + sleep_after * 3;
    let (woke, _) = residents_over(&mut t, back, 3, &[]);
    assert_eq!(homes(&woke), homes(&born));
    assert!(
        woke.iter()
            .all(|view| born.iter().all(|first| first.entity != view.entity))
    );
}

/// The first of `born` with no other within a strike's reach, which a kill takes alone.
fn lone(born: &[MobView]) -> MobView {
    let apart = |a: &MobView, b: &MobView| {
        let [dx, dz] = [a.position[0] - b.position[0], a.position[2] - b.position[2]];
        a.entity == b.entity || dx.hypot(dz) > 12.0
    };
    let lone = born
        .iter()
        .find(|view| born.iter().all(|other| apart(view, other)));
    lone.expect("a resident alone").clone()
}

/// The home and kind of each of `views`, sorted.
fn homes(views: &[MobView]) -> Vec<([i32; 3], String)> {
    let mut homes: Vec<([i32; 3], String)> = views
        .iter()
        .map(|view| (view.home, view.kind.clone()))
        .collect();
    homes.sort();
    homes
}

#[test]
fn a_killed_resident_never_comes_back() {
    let (spawn_check, sleep_after) = (tuning().spawner.check, tuning().spawner.sleep_after);
    let mut t = harness();
    // An Uber world: residents, one alone among them, stand within the wake radius of its spawn.
    let uber = ZoneLevel::new(4).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, uber).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let spawn = t
        .registry
        .instance(world)
        .unwrap()
        .player(SessionId(1))
        .unwrap()
        .position;
    let start = Instant::now();
    let (born, _) = residents_over(&mut t, start, 2, &[]);
    let victim = lone(&born);
    let now = kill(&mut t, world, &victim, start + spawn_check * 2);
    // Away until the others sleep, then back: the others wake, the killed one does not.
    let far = Position::new(spawn.x + 400.0, spawn.y, spawn.z);
    t.registry
        .move_player(SessionId(1), far, Rotation::default(), [0.0; 3])
        .unwrap();
    let later = now + spawn_check;
    residents_over(&mut t, later, 2, &[]);
    residents_over(&mut t, later + sleep_after + spawn_check, 2, &[]);
    t.registry
        .move_player(SessionId(1), spawn, Rotation::default(), [0.0; 3])
        .unwrap();
    let (woke, _) = residents_over(&mut t, later + sleep_after * 3, 3, &[]);
    assert_eq!(woke.len(), born.len() - 1, "{woke:?}");
    assert!(
        !woke
            .iter()
            .any(|view| view.home == victim.home && view.kind == victim.kind)
    );
}

#[test]
fn killed_resident_stays_dead() {
    let spawn_check = tuning().spawner.check;
    // An Uber world: residents, one alone among them, stand within the wake radius of its spawn.
    let uber = ZoneLevel::new(4).unwrap();
    let mut t = harness();
    let world = t.registry.fixed_tier_world(&mut t.store, uber).unwrap();
    let alice = t.account("Alice");
    let enter = |t: &mut Harness| {
        t.registry
            .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
            .unwrap();
    };
    enter(&mut t);
    let start = Instant::now();
    let (born, _) = residents_over(&mut t, start, 2, &[]);
    let victim = lone(&born);
    let now = kill(&mut t, world, &victim, start + spawn_check * 2);
    // trvd's timer writes the kill; then trvd stops.
    t.registry.flush_due(&mut t.store, now).unwrap();
    assert_eq!(
        t.store.worlds().dead_residents(world).unwrap(),
        [victim.home]
    );
    t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    t.registry.flush_all(&mut t.store).unwrap();
    let store = std::mem::replace(&mut t.store, Store::open_in_memory().unwrap());
    drop(t);

    // Started anew on the same database: the same residents but the killed one.
    let mut t = harness_with(store, content_with_chest());
    assert_eq!(
        t.registry.fixed_tier_world(&mut t.store, uber).unwrap(),
        world
    );
    enter(&mut t);
    let (woke, _) = residents_over(&mut t, Instant::now(), 2, &[]);
    let mut alive = homes(&born);
    alive.retain(|(home, _)| *home != victim.home);
    assert_eq!(homes(&woke), alive);

    // Made anew from the same seed, the world's columns populate anew, the killed one too.
    let seed = t.store.worlds().get(world).unwrap().unwrap().seed.unwrap();
    t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    t.registry
        .admin_regenerate(&mut t.store, admin(), world, u32::try_from(seed).unwrap())
        .unwrap();
    assert!(t.store.worlds().dead_residents(world).unwrap().is_empty());
    enter(&mut t);
    let (again, _) = residents_over(&mut t, Instant::now(), 2, &[]);
    assert_eq!(homes(&again), homes(&born));
}

#[test]
fn reset_revives_killed_residents() {
    let (spawn_check, sleep_after) = (tuning().spawner.check, tuning().spawner.sleep_after);
    let mut t = harness();
    let uber = ZoneLevel::new(4).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, uber).unwrap();
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let spawn = t
        .registry
        .instance(world)
        .unwrap()
        .player(SessionId(1))
        .unwrap()
        .position;
    let start = Instant::now();
    let (born, _) = residents_over(&mut t, start, 2, &[]);
    let first = born.first().expect("a resident").clone();
    let now = kill(&mut t, world, &first, start + spawn_check * 2);
    t.registry.flush_due(&mut t.store, now).unwrap();
    // A second kill, not yet written when the reset comes.
    let second = born.get(1).expect("two residents").clone();
    let now = kill(&mut t, world, &second, now);
    t.registry
        .admin_reset(&mut t.store, admin(), world)
        .unwrap();
    t.registry.flush_all(&mut t.store).unwrap();
    assert!(t.store.worlds().dead_residents(world).unwrap().is_empty());
    // Away until the others sleep, then back: every resident wakes, the killed ones too.
    let far = Position::new(spawn.x + 400.0, spawn.y, spawn.z);
    t.registry
        .move_player(SessionId(1), far, Rotation::default(), [0.0; 3])
        .unwrap();
    let later = now + spawn_check;
    residents_over(&mut t, later, 2, &[]);
    residents_over(&mut t, later + sleep_after + spawn_check, 2, &[]);
    t.registry
        .move_player(SessionId(1), spawn, Rotation::default(), [0.0; 3])
        .unwrap();
    let (woke, _) = residents_over(&mut t, later + sleep_after * 3, 3, &[]);
    assert_eq!(homes(&woke), homes(&born));
}

#[test]
fn cave_player_wakes_surface_residents() {
    use libretrv_world::adventure::dungeons::CLEAR_MARGIN;
    let spawn_check = tuning().spawner.check;
    let mut t = harness();
    let uber = ZoneLevel::new(4).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, uber).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let ground = ground(TierWorld::of_row(&row).unwrap());
    // The cave open to the sky nearest the spawn, and a floor well under its ground.
    let [sx, sz] = ground.spawn_column();
    let mut grid: Vec<(i32, i32)> = (-400..400)
        .step_by(3)
        .flat_map(|x| (-400..400).step_by(3).map(move |z| (sx + x, sz + z)))
        .collect();
    grid.sort_by_key(|&(x, z)| (x - sx).pow(2) + (z - sz).pow(2));
    let cave = grid.into_iter().find_map(|(x, z)| {
        if !ground.open(x, z) {
            return None;
        }
        let top = ground.height(x, z);
        (0..top - 12)
            .rev()
            .find(|&y| {
                ground.solid(x, y - 1, z) && !ground.solid(x, y, z) && !ground.solid(x, y + 1, z)
            })
            .map(|y| (x, y, z))
    });
    let Some((x, y, z)) = cave else {
        eprintln!("no open cave in the test world: skipped");
        return;
    };
    let alice = t.account("Alice");
    t.registry
        .join(&mut t.store, world, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    let floor = Position::new(x as f32 + 0.5, y as f32, z as f32 + 0.5);
    t.registry
        .move_player(SessionId(1), floor, Rotation::default(), [0.0; 3])
        .unwrap();
    let start = Instant::now();
    let mut born = Vec::new();
    for check in 0..20 {
        let now = start + spawn_check * check;
        born.extend(
            to(&t.registry.tick(now), 1)
                .into_iter()
                .filter_map(|event| match event {
                    WorldEvent::MobSpawned(view) if all_kinds().contains(view.kind.as_str()) => {
                        Some(*view)
                    }
                    _ => None,
                }),
        );
    }
    // The residents near it, each on the ground's top, none down in the cave by it; a dungeon's
    // own mobs are none of them.
    let residents = born.iter().filter(|view| {
        let [bx, _, bz] = view.home;
        ground.dungeons_covering(bx, bz, CLEAR_MARGIN).is_empty()
    });
    let residents: Vec<&MobView> = residents.collect();
    assert!(!residents.is_empty(), "{born:?}");
    for view in residents {
        let [bx, _, bz] = view.home;
        assert!(
            view.home[1] > ground.height(bx, bz),
            "on the ground's top: {view:?}"
        );
        assert!(view.home[1] > y, "not in the cave: {view:?}");
    }
}
