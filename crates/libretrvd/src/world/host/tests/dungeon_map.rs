//! Lairs, dungeons and the world map.

use super::*;

/// An admin's recipe lair shows on the map at its boss and leaves the recipe chest.
#[test]
fn recipe_lair_shows_on_map() {
    use crate::world::content::{DUNGEON_MAP, DUNGEON_RECIPE};
    use libretrv_entity::{ComponentView, Val};
    use libretrv_world::dungeons::{Kits, Spot};
    let (kit, source) = one_room("shrine/fae/recipe", 3);
    let grounds = AdventureGrounds {
        dungeons: Kits::archive(vec![kit], Arc::new(source), &[]),
        ..AdventureGrounds::blank()
    };
    let content = tables::placeholder();
    let mut f = Fixture::start_with_grounds(None, synthetic(), None, FIRST_ID, content, grounds);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let novice = libretrv_world::worlds::ZoneLevel::new(0).unwrap();
    let hosted = f
        .host
        .create_tier_world(&mut f.store, admin, novice, Some(42));
    f.hub = hosted.unwrap().world.id;
    let (placed, dungeon, _) = f
        .host
        .place_dungeon(&mut f.store, admin, f.hub, "shrine/fae/recipe", None)
        .unwrap();
    let spots = dungeon.spots();
    let (_, boss_at) = *spots.iter().find(|(spot, _)| *spot == Spot::Quest).unwrap();
    assert_ne!(boss_at, dungeon.origin);
    // The world map's records, each its type and where it stands.
    let body = placed.dungeon_map.unwrap();
    let view = ComponentView::parse(DUNGEON_MAP, &body).unwrap();
    let Some(Val::Map(cells)) = view.field(0) else {
        panic!("{:?}", view.field(0))
    };
    let records: Vec<(Option<Val>, Option<Val>)> = cells
        .iter()
        .filter_map(|(_, cell)| match cell {
            Val::Obj(cell) => cell.get(0, 0).cloned(),
            _ => None,
        })
        .flat_map(|records| match records {
            Val::List(records) => records,
            _ => Vec::new(),
        })
        .filter_map(|record| match record {
            Val::Obj(record) => Some((record.get(0, 0).cloned(), record.get(0, 1).cloned())),
            _ => None,
        })
        .collect();
    let at = |cell: [i32; 3]| Some(Val::Ints(cell.map(i64::from).to_vec()));
    assert!(records.contains(&(Some(Val::Int(DUNGEON_RECIPE)), at(boss_at))));
    assert!(records.iter().all(|(_, spot)| *spot != at(dungeon.origin)));
    // Alice beside its boss strikes until it falls: the recipe lair's chest comes.
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let here = libretrv_world::dungeon_runs::stand(boss_at);
    f.moved(1, [here[0] + 1.5, here[1], here[2]]);
    let mut now = Instant::now();
    f.host.think(&mut f.store, now);
    let asset = |m: &RawMessage| wire::WorldSpawnEntity::from_raw(m).ok()?.asset_path;
    let chest = (0..5_000).any(|_| {
        now += Duration::from_millis(10);
        f.host
            .strike(&mut f.store, SessionId(1), Strike::Ability, None, now);
        f.host.think(&mut f.store, now);
        let told = drain(&mut to_alice);
        told.iter()
            .any(|m| asset(m).as_deref() == Some("gameplay/chest_quest_recipe"))
    });
    assert!(chest, "the recipe chest");
}

/// A lair's clear tells each player standing in it `$Quest_Complete` in its chat, before the
/// clear's experience (the new-account capture's 10 lair clears); a player elsewhere in
/// the world, whom the clear credits nothing, hears nothing.
#[test]
fn lair_quest_done_before_experience() {
    use libretrv_world::dungeon_runs::stand;
    let grounds = AdventureGrounds {
        dungeons: one_room_kits(),
        ..AdventureGrounds::blank()
    };
    let content = without_skulls(tables::placeholder());
    let mut f = Fixture::start_with_grounds(None, synthetic(), None, FIRST_ID, content, grounds);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let adept = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let hosted = f
        .host
        .create_tier_world(&mut f.store, admin, adept, Some(42));
    f.hub = hosted.unwrap().world.id;
    let (_, dungeon, _) = f
        .host
        .place_dungeon(&mut f.store, admin, f.hub, "lair", None)
        .unwrap();
    let here = stand(dungeon.spots()[0].1);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    f.moved(1, [here[0] + 1.5, here[1], here[2]]);
    f.moved(2, [here[0] + 60.0, here[1], here[2]]);
    let line = protocol::world_line(protocol::QUEST_COMPLETE_LINE);
    let granted = |m: &RawMessage| {
        wire::WorldNetEvent::from_raw(m).is_ok_and(|event| event.event_name == "GrantExperience")
    };
    let mut now = Instant::now();
    f.host.think(&mut f.store, now);
    let (mut alice_told, mut bob_told) = (Vec::new(), Vec::new());
    for _ in 0..5_000 {
        now += Duration::from_millis(10);
        f.host
            .strike(&mut f.store, SessionId(1), Strike::Ability, None, now);
        f.host.think(&mut f.store, now);
        alice_told.extend(drain(&mut to_alice));
        bob_told.extend(drain(&mut to_bob));
        if alice_told.contains(&line) {
            break;
        }
    }
    let at = alice_told.iter().position(|m| *m == line);
    let at = at.expect("the quest's notice");
    assert_eq!(alice_told.iter().filter(|m| **m == line).count(), 1);
    assert!(
        alice_told[at + 1..].iter().any(granted),
        "the clear's experience after it"
    );
    for _ in 0..20 {
        now += Duration::from_millis(50);
        f.host.think(&mut f.store, now);
        bob_told.extend(drain(&mut to_bob));
    }
    assert!(!bob_told.contains(&line));
}

/// A lair's boss quest is spawned with its dungeon. Its region round its boss's cell holds the
/// player beside it, so the HUD lists it there (`FUN_1403c7490`). Its objective names its boss
/// and its adds. Its boss's death ends it in the official order, seen in the Drowned World
/// captures. The order is its quest portals, `$Quest_Complete`, the clear's experience, the
/// chest at its rewards point, `QuestRewardsGranted` there and the controller's end. There is no
/// `OnCompletedObjective`. Without these, no quest shows in a dungeon.
#[test]
fn boss_quest_ends_on_death() {
    use libretrv_entity::{ComponentView, EntityView, Val};
    use libretrv_world::dungeon_runs::stand;
    let grounds = AdventureGrounds {
        dungeons: one_room_kits(),
        ..AdventureGrounds::blank()
    };
    let content = without_skulls(tables::placeholder());
    let mut f = Fixture::start_with_grounds(None, synthetic(), None, FIRST_ID, content, grounds);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let adept = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let hosted = f
        .host
        .create_tier_world(&mut f.store, admin, adept, Some(42));
    f.hub = hosted.unwrap().world.id;
    let (_, dungeon, _) = f
        .host
        .place_dungeon(&mut f.store, admin, f.hub, "lair", None)
        .unwrap();
    let cell = dungeon.spots()[0].1;
    let here = stand(cell);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.moved(1, [here[0] + 1.5, here[1], here[2]]);
    drain(&mut to_alice);
    let mut now = Instant::now();
    f.host.think(&mut f.store, now);
    let woke = drain(&mut to_alice);
    // The quest: kind 0x4E, its controller's region a cylinder (2) round the boss's cell, its
    // objective the boss's prefab and name key, born.
    let spawns: Vec<Vec<u8>> = woke
        .iter()
        .filter_map(|m| Some(wire::WorldSpawnEntity::from_raw(m).ok()?.entity.to_vec()))
        .collect();
    let quests: Vec<EntityView> = (spawns.iter())
        .filter_map(|blob| EntityView::parse(blob).ok())
        .filter(|entity| entity.kind() == 0x4e && entity.component(0xc2).is_some())
        .collect();
    let [entity] = &quests[..] else {
        panic!("one quest: {}", quests.len());
    };
    let quest = &entity.id().cast_unsigned();
    let controller = entity.component(0xc0).unwrap();
    let Some(Val::Obj(region)) = controller.field(9) else {
        panic!("{:?}", controller.field(9));
    };
    assert_eq!(region.get(0, 2), Some(&Val::Int(2)));
    let centre: Vec<f32> = cell.iter().map(|&v| v as f32).collect();
    assert_eq!(region.get(0, 3), Some(&Val::Floats(centre)));
    assert_eq!(controller.field(10), Some(Val::Int(6)));
    let kill = entity.component(0xc2).unwrap();
    let boss = kill.field(0);
    assert!(
        matches!(&boss, Some(Val::Str(path)) if path.starts_with("npc/")),
        "{boss:?}"
    );
    assert!(matches!(kill.field(1), Some(Val::Str(name)) if name.starts_with('$')));
    assert_eq!(kill.field(3), Some(Val::Bool(true)));
    // The adds its row names (data/world_quests.yaml), born.
    let prefab = |field| match kill.field(field) {
        Some(Val::Str(path)) => path,
        other => panic!("{other:?}"),
    };
    let quests = libretrv_world::world_quests::WorldQuests::builtin();
    let adds = quests
        .kill(false, &prefab(0))
        .map(|row| row.adds())
        .unwrap_or_default();
    let adds = Val::List(adds.into_iter().map(Val::Str).collect());
    assert_eq!(kill.field(2), Some(adds));
    // Struck down: its portals, `$Quest_Complete`, the clear's experience, the chest at the
    // rewards point, then `QuestRewardsGranted` there and the controller's end.
    let mut told = Vec::new();
    for _ in 0..5_000 {
        now += Duration::from_millis(10);
        f.host
            .strike(&mut f.store, SessionId(1), Strike::Ability, None, now);
        f.host.think(&mut f.store, now);
        told.extend(drain(&mut to_alice));
        if told.contains(&protocol::world_line(protocol::QUEST_COMPLETE_LINE)) {
            break;
        }
    }
    let rewards = [cell[0] as f32 + 0.5, cell[1] as f32, cell[2] as f32 - 0.5];
    let granted = told.iter().position(|m| {
        let Ok(event) = wire::WorldNetEvent::from_raw(m) else {
            return false;
        };
        let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
        event.entity_id == *quest
            && event.event_name == net_event::QUEST_REWARDS_GRANTED
            && params == [Param::Vec3f(rewards)]
    });
    let granted = granted.expect("the rewards granted");
    let spawned = |asset: &'static str| {
        move |m: &RawMessage| {
            let spawn = wire::WorldSpawnEntity::from_raw(m);
            spawn.is_ok_and(|spawn| spawn.asset_path.as_deref() == Some(asset))
        }
    };
    let chest = told
        .iter()
        .position(spawned("gameplay/chest_quest_standard_small"));
    let chest = chest.expect("the chest");
    let portal = told.iter().position(spawned("portal_questcompleted"));
    let line = protocol::world_line(protocol::QUEST_COMPLETE_LINE);
    let chat = told.iter().position(|m| *m == line).unwrap();
    let experience = told[chat..].iter().position(|m| {
        wire::WorldNetEvent::from_raw(m).is_ok_and(|event| event.event_name == "GrantExperience")
    });
    let experience = chat + experience.expect("the clear's experience");
    assert!(
        portal.is_some_and(|portal| portal < chat)
            && chat < experience
            && experience < chest
            && chest < granted,
        "{portal:?} {chat} {experience} {chest} {granted}"
    );
    let objective = told.iter().any(|m| {
        wire::WorldNetEvent::from_raw(m)
            .is_ok_and(|event| event.event_name == net_event::ON_COMPLETED_OBJECTIVE)
    });
    assert!(!objective, "no OnCompletedObjective");
    let ended = deltas(&told[granted..], *quest, 0xc0).iter().any(|body| {
        let delta = ComponentView::parse_delta(0xc0, body).unwrap();
        delta.get(0, 12) == Some(Val::Bool(true))
    });
    assert!(ended, "the controller's end");
}

/// The Sky Realm's map lists its arrival as an outpost, in the entry's body and in the update a
/// Dark Heart's end sends ([`WorldEvent::DungeonsCleared`]), so the marker never drops off.
#[test]
fn sky_map_keeps_arrival() {
    use crate::world::content::{DUNGEON_MAP, DUNGEON_OUTPOST};
    use libretrv_entity::{ComponentView, Val};
    let content = tables::placeholder();
    let mut f = Fixture::start_with_grounds(
        None,
        synthetic(),
        None,
        FIRST_ID,
        content,
        AdventureGrounds::blank(),
    );
    let hosted = f.host.serve_sky_world(&mut f.store, 0, 0x5eed).unwrap();
    let world = hosted.world.id;
    let arrival = libretrv_world::adventure::sky::ARRIVAL_ORIGIN;
    let record = libretrv_world::adventure::sky::ARRIVAL_RECORD;
    let at: Vec<i64> = (0..3)
        .map(|axis| i64::from(arrival[axis] + record[axis]))
        .collect();
    let outpost = (Some(Val::Int(DUNGEON_OUTPOST)), Some(Val::Ints(at)));
    let records = |body: &[u8]| -> Vec<(Option<Val>, Option<Val>)> {
        let view = ComponentView::parse(DUNGEON_MAP, body).unwrap();
        let Some(Val::Map(cells)) = view.field(0) else {
            panic!("{:?}", view.field(0))
        };
        (cells.iter())
            .filter_map(|(_, cell)| match cell {
                Val::Obj(cell) => cell.get(0, 0).cloned(),
                _ => None,
            })
            .flat_map(|records| match records {
                Val::List(records) => records,
                _ => Vec::new(),
            })
            .filter_map(|record| match record {
                Val::Obj(record) => Some((record.get(0, 0).cloned(), record.get(0, 1).cloned())),
                _ => None,
            })
            .collect()
    };
    let entry = hosted.dungeon_map.unwrap();
    assert_eq!(records(&entry).first(), Some(&outpost));
    let update = marked_map_of(&f.host.registry, world).unwrap();
    assert_eq!(records(&update).first(), Some(&outpost));
}

/// A dungeon past the world map's first rings (`MAP_RINGS` of the spawn's hex) joins the map as a
/// player comes near it. An update of the map service inserts its cell with its record. A player
/// who comes later has it in the whole map. Otherwise a dungeon shows its boss and chest with no
/// record on the map.
#[test]
fn far_dungeon_joins_map() {
    use crate::world::content::{DUNGEON_LAIR, DUNGEON_MAP};
    use libretrv_entity::{Body, Change, ComponentView, EntityBuilder, Val};
    use libretrv_world::adventure::dungeons::{MAP_REACH, MAP_RINGS};
    use libretrv_world::dungeon_runs::stand;
    // The official map service's entity, its body empty.
    const SERVICE: u64 = 22;
    let mut service = EntityBuilder::new(0x36, SERVICE.cast_signed());
    service.push_raw(DUNGEON_MAP, Body::new(DUNGEON_MAP).unwrap().encode());
    let entry = HubEntry::synthetic(None).unwrap();
    let entry = Arc::new(entry.with_sent_service(SERVICE, service.assemble().into()));
    let grounds = AdventureGrounds {
        dungeons: one_room_kits(),
        ..AdventureGrounds::blank()
    };
    let content = tables::placeholder();
    let mut f = Fixture::start_with_grounds(None, entry, None, FIRST_ID, content, grounds);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let adept = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let hosted = f
        .host
        .create_tier_world(&mut f.store, admin, adept, Some(42));
    f.hub = hosted.unwrap().world.id;
    // A lair one ring past the map's first rings.
    let instance = f.host.registry.instance(f.hub).unwrap();
    let ground = instance.adventure_ground().unwrap();
    let size = ground.layout().hex_size();
    let far = ground.spawn_hex().ring(MAP_RINGS + 1);
    let dungeon = far.into_iter().find_map(|hex| {
        let [x, z] = hex.centre(size);
        let at = Some([x as i32, z as i32]);
        let placed = f.host.place_dungeon(&mut f.store, admin, f.hub, "lair", at);
        placed.ok().map(|(_, dungeon, _)| dungeon)
    });
    let dungeon = dungeon.expect("a hex past the rings that takes a lair");
    let spot = dungeon.record_spot();
    let record = (
        Some(Val::Int(DUNGEON_LAIR)),
        Some(Val::Ints(spot.iter().map(|&v| i64::from(v)).collect())),
    );
    let records_of = |cell: &Val| -> Vec<(Option<Val>, Option<Val>)> {
        let Val::Obj(cell) = cell else {
            return Vec::new();
        };
        let Some(Val::List(records)) = cell.get(0, 0) else {
            return Vec::new();
        };
        let records = records.iter().filter_map(|record| match record {
            Val::Obj(record) => Some((record.get(0, 0).cloned(), record.get(0, 1).cloned())),
            _ => None,
        });
        records.collect()
    };
    let whole = |body: &[u8]| -> Vec<(Option<Val>, Option<Val>)> {
        let view = ComponentView::parse(DUNGEON_MAP, body).unwrap();
        let Some(Val::Map(cells)) = view.field(0) else {
            return Vec::new();
        };
        cells
            .iter()
            .flat_map(|(_, cell)| records_of(cell))
            .collect()
    };
    let before = marked_map_of(&f.host.registry, f.hub).unwrap();
    assert!(
        !whole(&before).contains(&record),
        "the map lists it from the load"
    );
    // Alice comes within the map's reach of its record: the update inserts its cell with it.
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let here = stand(spot);
    let off = MAP_REACH - 40.0;
    f.moved(1, [here[0] + off, here[1], here[2]]);
    drain(&mut to_alice);
    f.host.think(&mut f.store, Instant::now());
    let told = drain(&mut to_alice);
    let inserted: Vec<(Option<Val>, Option<Val>)> = deltas(&told, SERVICE, DUNGEON_MAP)
        .iter()
        .filter_map(|body| {
            ComponentView::parse_delta(DUNGEON_MAP, body)
                .ok()?
                .patch(0, 0)
        })
        .flat_map(|patch| patch.entries)
        .flat_map(|(_, change)| match change {
            Change::Replace(cell) => records_of(&cell),
            Change::Update(_) => Vec::new(),
        })
        .collect();
    assert!(inserted.contains(&record), "{inserted:?}");
    // Bob, who comes later, has it in the whole map his entry sends.
    let bob = f.account("Bob");
    let (mut to_bob, joined) = f.join(2, bob, 42);
    let mut told = joined;
    told.extend(drain(&mut to_bob));
    let bodies = deltas(&told, SERVICE, DUNGEON_MAP);
    assert!(bodies.iter().any(|body| whole(body).contains(&record)));
}
