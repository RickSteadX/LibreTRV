//! Mob spawns, health shown to players and a delve path mob's spawn.

use super::*;

#[test]
fn spawned_mobs_reach_late_arrivals() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (carol, dave) = (f.account("Carol"), f.account("Dave"));
    let mobs = MobCatalog::synthetic();
    let tortoise = mob("tortoise");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    f.step(1, [1.0, 0.0, -1.0]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let at = [f.spawn[0] + 1.0, f.spawn[1], f.spawn[2] - 1.0];
    assert_eq!(
        f.host.whereabouts(alice),
        Some(Whereabouts {
            world: f.hub,
            name: "hub".to_owned(),
            position: Position::new(at[0], at[1], at[2]),
            players: 2,
            objects: 0,
            strikes: 0,
        })
    );

    // A mob whose prefab the install lacks is refused, and nobody is told.
    let none = libretrv_content::tables::Prefabs::default();
    let without = MobCatalog::of(&none, libretrv_world::data::Data::builtin());
    assert!(matches!(
        without.prefab(tortoise),
        Err(MobRefusal::Missing { .. })
    ));
    f.host.set_mobs(Arc::new(without));
    assert_eq!(
        f.host.spawn_objects(alice, tortoise, 1, ROLE),
        Err(ObjectRefusal::Unspawnable {
            mob: "tortoise".to_owned()
        })
    );
    f.host.set_mobs(Arc::new(MobCatalog::synthetic()));
    assert!(drain(&mut to_alice).is_empty() && drain(&mut to_bob).is_empty());
    assert_eq!(f.host.whereabouts(alice).unwrap().objects, 0);

    // Two tortoises beside Alice, born from their prefab, sent to both players as messages
    // they must not miss; the activations come only when asked for.
    let first = FIRST_ID + 2 * f.starters();
    let spawned = f.host.spawn_objects(alice, tortoise, 2, ROLE).unwrap();
    assert_eq!(spawned.told, [SessionId(1), SessionId(2)]);
    let at = Position::new(at[0], at[1], at[2]);
    let offsets = &tuning().admin_spawn.offsets;
    let expected: Vec<(u64, [f32; 3])> = [(first, offsets[0]), (first + 2, offsets[1])]
        .into_iter()
        .map(|(entity, offset)| (entity, mob_place(at, offset).0))
        .collect();
    assert_eq!(spawned.entities, expected);
    let mut births = Vec::new();
    for reader in [&mut to_alice, &mut to_bob] {
        let messages = drain(reader);
        let shown: Vec<(u64, [f32; 3])> = messages
            .iter()
            .map(|message| {
                let object = reading::parse_object_spawn(message).unwrap();
                assert_eq!(object.asset_path.as_deref(), Some("npc/tortoise_giant"));
                (object.entity, object.position.unwrap())
            })
            .collect();
        assert_eq!(shown, expected);
        births.push(messages);
    }
    // The override list is the catalog's birth with this mob's place and ids and the hub's
    // tag, and the activation the catalog's.
    let (position, home, yaw) = mob_place(at, offsets[0]);
    let birth = mobs
        .birth(tortoise, first + 1, position, home, yaw, HUB_TAG)
        .unwrap();
    let shown = &births[0][0];
    assert_eq!(shown.field(1).unwrap().value.as_bytes().unwrap(), &birth);
    assert_eq!(births[0], births[1], "the same births to both");
    assert_eq!(f.host.whereabouts(bob).unwrap().objects, 2);

    // The activations go to the players told, Bob gone meanwhile.
    f.host.leave(&mut f.store, SessionId(2));
    assert_eq!(
        f.host
            .activate_objects(f.hub, &[first, first + 2], &spawned.told),
        2
    );
    let activations = drain(&mut to_alice);
    let activated: Vec<u64> = activations
        .iter()
        .filter_map(|message| reading::parse_object_activation(message).map(|(e, _)| e))
        .collect();
    assert_eq!(activated, [first, first + 2]);
    let activation = activations
        .iter()
        .find(|message| reading::parse_object_activation(message).is_some())
        .unwrap();
    assert_eq!(
        activation.field(1).unwrap().value.as_bytes().unwrap(),
        &MobCatalog::activation(Data::builtin())
    );
    assert!(drain(&mut to_bob).is_empty());
    let (mut to_bob, _) = f.join(5, bob, 45);
    drain(&mut to_alice);

    // Carol enters later: the players present and the velocity Alice last walked at, then each
    // mob's birth and activation.
    let (_to_carol, direct) = f.join(3, carol, 43);
    let kinds: Vec<u32> = direct.iter().map(|message| message.type_id).collect();
    let (full, event, spawn, update) = (
        wire::WorldPlayerFullData::TYPE_ID,
        wire::WorldNetEvent::TYPE_ID,
        wire::WorldSpawnEntity::TYPE_ID,
        wire::WorldEntityUpdate::TYPE_ID,
    );
    assert_eq!(kinds, [full, full, event, spawn, update, spawn, update]);
    assert_eq!(set_velocity_of(&direct[2]), Some((41, [1.0, 0.0, -1.0])));
    assert_eq!(
        reading::parse_object_activation(&direct[6]).unwrap().0,
        first + 2
    );
    drain(&mut to_alice);
    drain(&mut to_bob);

    // Mobs outlive the admin's stay; despawning tells everyone, and the next arrival gets
    // none.
    f.host.leave(&mut f.store, SessionId(1));
    drain(&mut to_bob);
    assert_eq!(f.host.despawn_objects(bob), Ok(2));
    let gone: Vec<u64> = drain(&mut to_bob)
        .iter()
        .map(|message| reading::parse_object_despawn(message).unwrap())
        .collect();
    assert_eq!(gone, [first, first + 2]);
    let (_to_dave, direct) = f.join(4, dave, 44);
    assert!(
        direct
            .iter()
            .all(|message| message.type_id == wire::WorldPlayerFullData::TYPE_ID)
    );
}

/// A full world refuses an admin's spawn as `Full`, with the count it holds (libretrv-world's
/// registry twin checks the bound itself).
#[test]
fn full_world_refuses_spawn() {
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let spider = mob("spider");
    let (offsets, max) = (tuning().admin_spawn.offsets.len(), tuning().world.max_mobs);
    while f.host.whereabouts(alice).unwrap().objects + offsets <= max {
        f.host.spawn_objects(alice, spider, 5, ROLE).unwrap();
        drain(&mut to_alice);
    }
    let held = f.host.whereabouts(alice).unwrap().objects;
    assert_eq!(
        f.host.spawn_objects(alice, spider, 5, ROLE),
        Err(ObjectRefusal::Full { held })
    );
}

#[test]
fn healer_sees_kind_5() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    f.join(2, bob, 42);
    // Made-up values: Alice heals Bob's entity 42 by 59.6 to 640.4.
    let healed = WorldEvent::Healed {
        target: EntityId(42),
        healer: EntityId(41),
        amount: 59.6,
        health_after: 640.4,
    };
    let encode = |to| {
        f.host
            .encode(&healed, SessionId(to), &Default::default(), None)
    };
    let (own, seen) = (encode(1), encode(2));
    assert_eq!(own.len(), 1);
    assert_eq!(own[0].1, Via::World(Delivery::Reliable));
    assert_eq!(names(&own[0].0), ["SetHealthLocal", "QueueCombatText"]);
    assert_eq!(set_health(&own[0].0[0]), Some((42, 640)));
    let text = wire::WorldNetEvent::from_raw(&own[0].0[1]).unwrap();
    assert_eq!(text.entity_id, 41);
    assert_eq!(
        net_event::parse_params(&text.params.bytes).unwrap(),
        [
            Param::Int64(41),
            Param::Int64(42),
            Param::Int64(60),
            Param::Int(5)
        ]
    );
    assert_eq!(seen.len(), 1);
    assert_eq!(names(&seen[0].0), ["SetHealthLocal"]);
}

/// A refresh without its patch goes out as its `ResetActivationTime` alone.
#[test]
fn unpatched_refresh_sends_rpc() {
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    // Made-up values: Alice's untold effect 900.
    let refreshed = |patch| WorldEvent::EffectRefreshed {
        holder: EntityId(41),
        effect: EntityId(900),
        map: libretrv_world::effects::EffectMap::F1,
        component: 0x110,
        index: 0x110 / 2,
        source: None,
        start: Instant::now(),
        grown: Vec::new(),
        patch,
    };
    let encode = |patch| {
        f.host
            .encode(&refreshed(patch), SessionId(1), &Default::default(), None)
    };
    let rpc = protocol::effect_refresh_rpc(41, 900, 0x110);
    assert_eq!(encode(false), [(vec![rpc], Via::World(Delivery::Reliable))]);
    assert!(encode(true).is_empty());
}

/// Each player gets an effect's change or a mob's move as if it were encoded for that player alone:
/// with the size of the holder's map as its own client was told it, the holder's with its
/// `ResetActivationTime`, and the mob's locomotion where that client does not hold it yet.
#[test]
fn shared_events_go_to_each_as_its_own() {
    let mut f = Fixture::new();
    let mut join = |name, n, entity| {
        let account = f.account(name);
        f.join(n, account, entity).0
    };
    let mut readers = [
        join("Alice", 1, 41),
        join("Bob", 2, 42),
        join("Carol", 3, 43),
    ];
    readers.iter_mut().for_each(|reader| drop(drain(reader)));
    // Made-up values: two effects of Alice's and two moves of a mob, the first of each never told
    // to Carol.
    let (now, map) = (Instant::now(), libretrv_world::effects::EffectMap::F1);
    let added = |effect| WorldEvent::EffectAdded {
        holder: EntityId(41),
        effect: EntityId(effect),
        map,
        prefab: "effects/made_up".to_owned(),
        component: 0x110,
        source: None,
        caster: EntityId(41),
        team: 2,
        start: now,
        transient: false,
        next_tick: None,
        from: EntityId(41),
    };
    let refreshed = WorldEvent::EffectRefreshed {
        holder: EntityId(41),
        effect: EntityId(901),
        map,
        component: 0x110,
        index: 0x110 / 2,
        source: None,
        start: now,
        grown: Vec::new(),
        patch: true,
    };
    let moved = |x| WorldEvent::MobMoved {
        mob: EntityId(77),
        position: [x, 32.0, 0.5],
        yaw: 0.5,
        look: 0.5,
        velocity: [1.0, 0.0, 0.0],
    };
    let told = [
        (added(900), &[1, 2][..]),
        (added(901), &[1, 2, 3]),
        (refreshed, &[1, 2, 3]),
        (moved(1.5), &[1, 2]),
        (moved(2.5), &[1, 2, 3]),
    ];
    let events = (told.iter())
        .flat_map(|(event, to)| Outgoing::each(to.iter().map(|&n| SessionId(n)), event))
        .collect();
    f.host.route(events, None);
    for (n, sizes) in [
        (1, &[1, 2, 2, 1, 0][..]),
        (2, &[1, 2, 2, 1, 0]),
        (3, &[1, 1, 1]),
    ] {
        let events = told.iter().filter(|(_, to)| to.contains(&n));
        let alone: Vec<RawMessage> = (events.zip(sizes))
            .flat_map(|((event, _), &size)| {
                (f.host).encode(event, SessionId(n), &Default::default(), Some(size))
            })
            .flat_map(|(frame, _)| frame)
            .collect();
        assert_eq!(drain(&mut readers[n as usize - 1]), alone, "player {n}");
    }
}

/// A delve path mob goes out as its own prefab's form-A spawn. Its f2 is the prefab path,
/// 0xD4 f1 its delve tags alone (no hub biome tag), 0x0E f0 its told stats alone. It has
/// the birth's eight components (no 0x0C: the prefab's team holds).
#[test]
fn delve_path_mob_asset_spawn() {
    use crate::world::content::{BIRTH_COMPONENTS, CREATURE_KIND, plain_view};
    use libretrv_content::tables::{Prefab, Prefabs};
    use libretrv_entity::{Change, ComponentView, UpdateView, Val, wires};
    use libretrv_world::delves::births::DelveBirth;
    use libretrv_world::delves::types::SpawnForm;
    let path = "npc/delve/path/zq_crab";
    let mut content = (*tables::placeholder()).clone();
    let prefab = Prefab {
        path: path.to_owned(),
        kind: CREATURE_KIND,
        components: BIRTH_COMPONENTS.into(),
        slots: Some(16),
        stats: Some(vec![0.0; 47]),
        team: Some(protocol::MOB_TEAM),
        ..Prefab::default()
    };
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([prefab]));
    let f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let data = Data::builtin();
    let mut view = plain_view(
        data,
        mob("hoppet"),
        70_002,
        [3.5, 32.0, 3.5],
        [3, 32, 3],
        0.5,
    );
    view.kind = path.to_owned();
    view.tags = [
        "Placebo",
        "dark0",
        "taggedaffixes",
        "delveRoom5888",
        "tier0",
    ]
    .map(str::to_owned)
    .to_vec();
    view.told = vec![(2, 4_242.0), (11, 1.0)];
    view.delve = Some(Box::new(DelveBirth {
        form: SpawnForm::Asset,
        tier: 0,
        dark: 0.0,
        context: 51,
        effects: Vec::new(),
    }));
    let event = WorldEvent::MobSpawned(Box::new(view.clone()));
    let frames = f
        .host
        .encode(&event, SessionId(1), &Default::default(), None);
    let spawn = &frames[0].0[0];
    assert_eq!(spawn.type_id, wire::WorldSpawnEntity::TYPE_ID);
    let named = spawn
        .field(2)
        .unwrap()
        .value
        .as_bytes()
        .map(|bytes| bytes.to_vec());
    assert_eq!(named, Some(path.as_bytes().to_vec()));
    let run = spawn.field(1).unwrap().value.as_bytes().unwrap();
    let update = UpdateView::parse(run).unwrap();
    assert_eq!(update.wires().collect::<Vec<_>>(), BIRTH_COMPONENTS);
    let tags = update.component(wires::TAGS).unwrap().field(1);
    let tags_told = view.tags.iter().map(|tag| Val::Str(tag.clone())).collect();
    assert_eq!(tags, Some(Val::List(tags_told)));
    let stats = update.component(wires::STATS).unwrap();
    let stats = ComponentView::parse_delta(wires::STATS, stats.body()).unwrap();
    let told = [
        (2, Change::Update(Val::F32(4_242.0))),
        (11, Change::Update(Val::F32(1.0))),
    ];
    assert_eq!(stats.patch(0, 0).unwrap().entries, told);
}
