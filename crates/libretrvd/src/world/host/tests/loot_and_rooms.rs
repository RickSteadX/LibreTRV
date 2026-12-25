//! Loot cubes, a room's props and totem quest, a vault's souls and the tower record.

use super::*;

#[test]
fn loot_cubes_match_official() {
    use libretrv_world::LootCube;

    let mut f = Fixture::new();
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    // Made-up values: a cube of two of an ore at a block's centre, for Alice's entity 41.
    let cube = LootCube {
        cube: EntityId(70_000),
        item: EntityId(70_001),
        owner: EntityId(41),
        prefab: "item/crafting/ore_zq".into(),
        count: 2,
        data: libretrv_world::ItemData::Plain,
        collects_itself: true,
        at: Position::new(20.5, 33.5, -4.5),
        toss: [7.0, 7.0, 0.0],
        flight: 0.25,
        particles: String::new(),
        sound: String::new(),
    };
    // One frame: the spawn, the toss and the collection.
    let frames = f.host.encode(
        &WorldEvent::LootCollected(Box::new(cube.clone())),
        SessionId(1),
        &Default::default(),
        None,
    );
    assert_eq!(frames.len(), 1);
    let (messages, via) = &frames[0];
    assert_eq!(*via, Via::World(Delivery::Reliable));
    let at = [20.5, 33.5, -4.5];
    assert_eq!(
        messages,
        &[
            protocol::loot_cube_spawn(&cube, &Default::default()).unwrap(),
            protocol::set_velocity(70_000, cube.toss),
            protocol::loot_cube_collected(70_000, 41, 0.25),
        ]
    );
    // A cube that waits: its spawn and toss alone; its looting later, the collection alone.
    let waiting = LootCube {
        collects_itself: false,
        flight: 0.0,
        ..cube.clone()
    };
    let spawned = f.host.encode(
        &WorldEvent::LootSpawned(Box::new(waiting.clone())),
        SessionId(1),
        &Default::default(),
        None,
    );
    assert_eq!(
        spawned[0].0,
        [
            protocol::loot_cube_spawn(&waiting, &Default::default()).unwrap(),
            protocol::set_velocity(70_000, cube.toss),
        ]
    );
    // A drop's, its field 7 true and with its sound: the same two, its pick-up later.
    let drop = LootCube {
        sound: "$ZQ".to_owned(),
        ..cube.clone()
    };
    let spawned = f.host.encode(
        &WorldEvent::LootSpawned(Box::new(drop)),
        SessionId(1),
        &Default::default(),
        None,
    );
    assert_eq!(spawned[0].0.len(), 2);
    let form = spawned[0].0[0].field(1).unwrap().value.as_bytes().unwrap();
    assert!(form.windows(3).any(|bytes| bytes == b"$ZQ"));
    // A piece Magic Find raised: its owner's `$MagicFind_Triggered` line, then its cube with the
    // find's particles and sound (f9, f10); another player gets no line.
    let raised = LootCube {
        particles: libretrv_world::drops::MAGIC_FIND_PARTICLES.to_owned(),
        sound: libretrv_world::drops::MAGIC_FIND_SOUND.to_owned(),
        ..waiting.clone()
    };
    let line = WorldEvent::MagicFindTriggered {
        player: EntityId(41),
    };
    let said = f
        .host
        .encode(&line, SessionId(1), &Default::default(), None);
    assert_eq!(said[0].0, [protocol::magic_find_line()]);
    let elsewhere = WorldEvent::MagicFindTriggered {
        player: EntityId(42),
    };
    let none = f
        .host
        .encode(&elsewhere, SessionId(1), &Default::default(), None);
    assert!(none.is_empty());
    let spawned = f.host.encode(
        &WorldEvent::LootSpawned(Box::new(raised)),
        SessionId(1),
        &Default::default(),
        None,
    );
    let form = spawned[0].0[0].field(1).unwrap().value.as_bytes().unwrap();
    let holds = |text: &str| {
        form.windows(text.len())
            .any(|bytes| bytes == text.as_bytes())
    };
    assert!(holds("Particles/item_treasureChest_spawn_01.pkfx") && holds("Play_ui_magic_find"));
    let picked = f.host.encode(
        &WorldEvent::LootPickedUp {
            cube: EntityId(70_000),
            collector: EntityId(41),
            flight: 0.25,
        },
        SessionId(1),
        &Default::default(),
        None,
    );
    assert_eq!(
        picked[0].0,
        [protocol::loot_cube_collected(70_000, 41, 0.25)]
    );
    // The cube goes from its cell; the notice goes to the player's own entity.
    let gone = f.host.encode(
        &WorldEvent::LootGone {
            cube: EntityId(70_000),
            at: cube.at,
        },
        SessionId(1),
        &Default::default(),
        None,
    );
    assert_eq!(gone[0].0, [protocol::object_despawn(70_000, at)]);
    let items = vec![(
        "$prefabs_item_crafting_ore_zq_item_name".to_owned(),
        2,
        false,
    )];
    let noticed = f.host.encode(
        &WorldEvent::LootNoticed {
            items: items.clone(),
        },
        SessionId(1),
        &Default::default(),
        None,
    );
    assert_eq!(noticed[0].0, [protocol::queued_text(41, &items)]);
}

/// A room's props and a totem's quest go out as the world tells them; a wave sets the 209
/// mask.
#[test]
fn room_props_and_totem_quest() {
    use libretrv_content::tables::{Prefab, Prefabs, RigidBody, prefab_key};
    use libretrv_world::dungeon_runs::Prop;
    use libretrv_world::skulls::Stage;

    let mut content = (*tables::placeholder()).clone();
    let prefab = Prefab {
        path: prefab_key(content.data.prop_prefab(Prop::Skulls)),
        rigid_body: Some(RigidBody {
            mask: 209,
            group: 8,
            aabb: None,
            capsule: None,
            parts: Vec::new(),
        }),
        ..Prefab::default()
    };
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([prefab]));
    let f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let data = &f.host.registry().content().data;
    let (chest, totem, quest) = (EntityId(90_001), EntityId(90_002), EntityId(90_003));
    let (at, cell) = ([1.5, 32.0, 2.5], [1, 32, 2]);
    let waves = vec![vec!["npc/zq_mob".to_owned()]];
    let running = Stage::Wave {
        index: 0,
        mobs: vec![(EntityId(90_004), false)],
    };
    let spawned = |entity, prop, health, quest| WorldEvent::PropSpawned {
        entity,
        prop,
        position: at,
        yaw: None,
        health,
        quest,
        lock: None,
    };
    let told = [
        spawned(chest, Prop::ShadowChest, 3, None),
        spawned(totem, Prop::Skulls, 0, Some(quest)),
        WorldEvent::QuestShown {
            quest,
            at: cell,
            name: None,
            waves: waves.clone(),
            titan: None,
        },
        WorldEvent::QuestChanged {
            quest,
            totem,
            stage: running.clone(),
        },
    ];
    let looks = Default::default();
    let sent = told.map(|event| f.host.encode(&event, SessionId(1), &looks, None));
    let spawn = |entity: EntityId, prop, health, quest| {
        protocol::prop_spawn(entity.0, data.prop_prefab(prop), prop, at, health, quest)
    };
    let skulls = data.prop_prefab(Prop::Skulls);
    let expected = [
        vec![spawn(chest, Prop::ShadowChest, 3, None)],
        vec![spawn(totem, Prop::Skulls, 0, Some(quest.0))],
        vec![protocol::quest_spawn(
            quest.0,
            skulls,
            cell,
            &protocol::Assaulted {
                name: None,
                waves: &waves,
                titan: None,
            },
        )],
        protocol::quest_change(quest.0, totem.0, &running, Some(209)),
    ];
    let world = Via::World(Delivery::Reliable);
    assert_eq!(sent, expected.map(|frame| vec![(frame, world)]));
}

/// A Hard vault's Titan Souls come with a member's first `souls_per_week` openings of its floor
/// in a week: three with shadow_tower.yaml's key at 3, the first alone without the key, and again
/// the next week.
#[test]
fn first_openings_grant_vault_souls() {
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    use libretrv_world::ItemStack;
    use libretrv_world::locks::VaultKit;
    use libretrv_world::tower::Difficulty;

    // The shipped file without the key, and with it at 3; floor 3's vault at Hard of each.
    const TOWER: &str = include_str!("../../../../../../data/shadow_tower.yaml");
    const SOUL: &str = "item/crafting/titansoul";
    let keyed = |line: &&str| line.starts_with("souls_per_week:");
    assert_eq!(TOWER.lines().filter(keyed).count(), 1);
    let absent = TOWER.lines().filter(|line| !keyed(line));
    let absent: String = absent.map(|line| format!("{line}\n")).collect();
    let three = format!("{absent}souls_per_week: 3\n");
    let vault = |text: &str| {
        let data = TowerData::parse(text).unwrap();
        VaultKit::of(&data, 3, Difficulty::Hard).unwrap()
    };
    let (three, absent) = (vault(&three), vault(&absent));
    assert_eq!(three.souls, vec![ItemStack::new(SOUL, 3)]);
    let soul = ItemDef {
        category: "Currency".into(),
        stackable: true,
        name_key: "$titansoul".into(),
        ..ItemDef::new(SOUL)
    };
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let mut content = content.with_items(ItemCatalog::from_items(vec![soul]));
    let names = &mut content.names;
    names.insert(EARNED.into(), "Earned: {0} ({1})".into());
    names.insert("$titansoul".into(), "Titan Soul".into());
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let (alices, bobs) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alices, 41);
    let (mut to_bob, _) = f.join(2, bobs, 42);
    let line = protocol::world_line("Earned: Titan Soul (3)");
    // Session `n`'s member through `kit`'s vault: whether it was told the souls, and how many it
    // holds.
    let open = |f: &mut Fixture, to: &mut OutboxReader, n: u64, kit: &VaultKit| {
        drain(to);
        let event = WorldEvent::VaultOpened {
            floor: kit.floor,
            difficulty: kit.difficulty,
            souls: kit.souls.clone(),
            souls_per_week: kit.souls_per_week,
            at: f.spawn,
        };
        let opened = Outgoing {
            to: SessionId(n),
            event,
        };
        let host = &mut f.host;
        host.route_engine(&mut f.store, vec![opened], Instant::now());
        let lined = drain(to).contains(&line);
        let held = f.host.registry().inventory(SessionId(n)).unwrap();
        (lined, held.count_of(SOUL))
    };

    let mut alice = |f: &mut Fixture| open(f, &mut to_alice, 1, &three);
    let mut bob = |f: &mut Fixture| open(f, &mut to_bob, 2, &absent);

    assert_eq!(alice(&mut f), (true, 3));
    assert_eq!(alice(&mut f), (true, 6));
    assert_eq!(alice(&mut f), (true, 9));
    assert_eq!(alice(&mut f), (false, 9), "three a week");
    // The week turned: the store holds the souls given the week before.
    let mut given = Souls::default();
    let week_ago = crate::tower::now_ms() - 7 * 24 * 3_600_000;
    assert!(given.take(3, Difficulty::Hard, week_ago, 3));
    f.host
        .store_extra(&mut f.store, alices, SOULS_KEY, &given)
        .unwrap();
    assert_eq!(alice(&mut f), (true, 12));
    assert_eq!(bob(&mut f), (true, 3));
    assert_eq!(bob(&mut f), (false, 3), "once a week");
}

/// The own 0x272 holds the week's clears with their times (103-463 capture).
#[test]
fn tower_record_holds_weekly_clears() {
    use libretrv_entity::{ComponentView, EntityView, Obj, Val};
    use libretrv_world::tower::{Clears, Difficulty};

    let mut f = Fixture::new();
    let alice = f.account("Alice");
    let mut clears = Clears::default();
    clears.record(1, Difficulty::Hard, crate::tower::now_ms());
    f.host
        .store_extra(&mut f.store, alice, CLEARS_KEY, &clears)
        .unwrap();
    // The own entity's 0x272 f0 at the entry of session `n`.
    let record = |f: &mut Fixture, n: u64| {
        let (to_alice, _) = f.join(n, alice, 40 + n);
        let profile = f.host.own_profile(&mut f.store, SessionId(n));
        let ids = OwnIds {
            entity: 40 + n,
            embedded: Vec::new(),
        };
        let players = f.host.entry.players();
        let blob = players.own(&profile.unwrap(), &ids, 7).unwrap();
        let entity = EntityView::parse(&blob).unwrap();
        (to_alice, entity.component(0x272).unwrap().get(0, 0))
    };
    // By (floor set, difficulty, seconds).
    let entries = |entries: &[(i64, i64, f32)]| {
        let entry = |&(set, difficulty, seconds): &(i64, i64, f32)| {
            let entry = Obj::new().with(0, Val::Int(set));
            let entry = entry.with(1, Val::Int(difficulty));
            Val::Obj(entry.with(3, Val::F32(seconds)))
        };
        Some(Val::List(entries.iter().map(entry).collect()))
    };
    let (mut to_alice, first) = record(&mut f, 1);
    assert_eq!(first, entries(&[(0, 0, 0.0), (0, 1, 0.0)]));
    drain(&mut to_alice);
    let event = WorldEvent::FloorCleared {
        floor: 2,
        difficulty: Difficulty::Normal,
        seconds: Some(80.0),
        flawless: false,
    };
    let cleared = Outgoing {
        to: SessionId(1),
        event,
    };
    let host = &mut f.host;
    host.route_engine(&mut f.store, vec![cleared], Instant::now());
    let after = entries(&[(0, 0, 0.0), (0, 1, 0.0), (1, 0, 80.0)]);
    let told = drain(&mut to_alice);
    assert_eq!(told.len(), 2);
    let event = wire::WorldNetEvent::from_raw(&told[0]).unwrap();
    let params = net_event::parse_params(&event.params.bytes).unwrap();
    let list = Param::List(Vec::new());
    let clear = [Param::Int(1), Param::Int(0), Param::F32(80.0), list];
    let told_clear = (
        event.event_name.as_str(),
        event.entity_id,
        event.event_constant,
    );
    assert_eq!(told_clear, ("OnFloorSetCompleted", 41, Some(313)));
    assert_eq!(params, clear);
    let components = update_components(&told[1]);
    let entity = told[1].field(0).and_then(|field| field.value.as_int());
    assert_eq!((entity, components[0].0), (Some(41), 0x272));
    let shown = ComponentView::parse(0x272, &components[0].1).unwrap();
    assert_eq!(shown.field(0), after);
    f.host.leave(&mut f.store, SessionId(1));
    assert_eq!(record(&mut f, 2).1, after);
}
