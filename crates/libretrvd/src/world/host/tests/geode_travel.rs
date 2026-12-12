//! The Geode caves' travel (G1, plan §2 G1): an admin's `/cave` and a cave portal's trip take a
//! player into the newest open cave world of the letter or one made for it, with the cave's
//! transfer and assignment forms; its entry is the cave's; its exits lead to the geode hub; joins
//! and invites into a cave are refused reason 6; an empty cave ends once nobody may join it.

use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_codec::Message as _;
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_content::binfab::{self, Value};
use libretrv_frame::FramingKeys;
use libretrv_store::{AccountId, Actor, Store, WorldId, WorldKind};
use libretrv_world::delves::store::{DelveRecord, Throttle};
use libretrv_world::geode::events::CaveExit;
use libretrv_world::geode::visits::{self, WorldData};

use crate::protocol;
use crate::sessions::{AccountInfo, AsGuard, Assignment, Session, WorldGrant};
use crate::travel::{self, Destination};
use crate::world::host::geode::{Route, entry, exits, travel::CaveTrip};

/// A player logged in to the hub: its session, its AS travel frames and its world grant.
struct InHub {
    session: Arc<Session>,
    travel: tokio::sync::mpsc::Receiver<Vec<libretrv_codec::RawMessage>>,
    grant: WorldGrant,
    glyph: u64,
    resp: i64,
    _as: AsGuard,
}

fn login(shared: &crate::server::Shared, glyph: u64, id: AccountId) -> InHub {
    let hub = shared.worlds.hub().unwrap();
    let claim = shared.registry.begin_login(glyph, 1).unwrap();
    let account = AccountInfo {
        id,
        label: None,
        ticket: None,
    };
    let assignment = Assignment {
        world: hub.world.id,
        world_name: hub.world.name.clone(),
    };
    let (session, guard, resp) = shared
        .registry
        .complete_login(claim, account, assignment)
        .unwrap();
    let travel = session.take_travel().unwrap();
    let grant = (shared.registry)
        .world_login(glyph, hub.world.id, *resp, 1, 1, None)
        .unwrap();
    session.set_loaded(true);
    InHub {
        session,
        travel,
        grant,
        glyph,
        resp: *resp,
        _as: guard,
    }
}

/// `/cave <letter>` of `player`, an admin.
async fn cave(shared: &Arc<crate::server::Shared>, player: &InHub, letter: &str) {
    let here = shared
        .worlds
        .get(player.session.assignment().world)
        .unwrap();
    let command = wire::SlashCommand {
        command: Some("cave".to_owned().into()),
        arguments: Some(letter.to_owned().into()),
        ..Default::default()
    };
    let said = crate::slash::run(shared, &player.session, &here, &command).await;
    assert!(said.is_empty());
}

/// The NM_WORLD_INFO of an AS frame, when it ends with one.
fn info_of(frame: &[libretrv_codec::RawMessage]) -> Option<wire::NmWorldInfo> {
    let nm = wire::NetNm::from_raw(frame.last()?).ok()?;
    match nm.inner() {
        Ok(wire::NetNmInner::NmWorldInfo(info)) => Some(info),
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cave_trip_places_players_in_the_newest_open_cave_or_a_made_one() {
    let mut store = Store::open_in_memory().unwrap();
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let allow =
        |store: &mut Store, name: &str| store.accounts().allow(admin, name, None).unwrap().id;
    let (p1, p2, p3) = (
        allow(&mut store, "test-cave-1"),
        allow(&mut store, "test-cave-2"),
        allow(&mut store, "test-cave-3"),
    );
    // P3 made 35 worlds just now: its throttle is full.
    let full = DelveRecord {
        throttle: Throttle {
            at_ms: crate::tower::now_ms(),
            level: 35.0,
            ..Throttle::default()
        },
        ..DelveRecord::default()
    };
    full.save(&mut store, p3).unwrap();
    let server = crate::ServerBuilder::new(FramingKeys::new([1; 16], [2; 16]), "TEST-1")
        .store(store)
        .hub_entry(Arc::new(crate::HubEntry::synthetic(None).unwrap()))
        .chat_accounts(vec![p1, p2, p3])
        .geode_caves(true)
        .cave_kits(Arc::default())
        .start()
        .await
        .unwrap();
    let shared = Arc::clone(&server.shared);
    let mut one = login(&shared, 900_000_000_000_301, p1);

    // P1's `/cave a`: a made cave a, the transfer {0: 3, 2: 1, 3: 10, 4: 16, 6: geode_cave_a}
    // 169 ms or more after the ask, the assignment {4: 16, 5: 3, 7: 32} alone in its frame.
    let asked = Instant::now();
    cave(&shared, &one, "a").await;
    assert!(asked.elapsed() >= Duration::from_millis(169));
    let a1 = one.session.assignment().world;
    let made = shared.worlds.get(a1).unwrap();
    assert_eq!(made.world.kind, WorldKind::GeodeCave);
    assert_eq!(made.portal_key, "geode_cave_a");
    let transfer = wire::WorldTransfer::from_raw(&one.grant.departure.wait().await.unwrap());
    let transfer = transfer.unwrap();
    let fields = (transfer.unknown_0, transfer.unknown_1, transfer.unknown_2);
    assert_eq!(fields, (Some(3), None, Some(1)));
    let kinds = (transfer.from_world_kind, transfer.to_world_kind);
    assert_eq!(kinds, (Some(10), Some(16)));
    assert_eq!(transfer.portal_key, "geode_cave_a");
    let frames = [
        one.travel.recv().await.unwrap(),
        one.travel.recv().await.unwrap(),
        one.travel.recv().await.unwrap(),
    ];
    assert!(info_of(&frames[1]).is_none());
    assert_eq!(frames[2].len(), 1, "a made cave's assignment alone");
    let info = info_of(&frames[2]).unwrap();
    let shown = (
        info.world_kind,
        info.unknown_5,
        info.unknown_6,
        info.unknown_7,
    );
    assert_eq!(shown, (Some(16), Some(3), None, Some(32)));
    // Its maker's throttle took one, the made world last on its list.
    let load = move |store: &mut Store, _: &mut crate::world::host::WorldHost| {
        DelveRecord::load(store, p1).unwrap()
    };
    let record = made.host.call_world(load).await.unwrap();
    assert_eq!(record.worlds.last(), Some(&made.wire_world_id()));
    assert!((record.throttle.level - 1.0).abs() < 0.01);

    // P2 within the window: the same cave, its assignment in the channel frame.
    let mut two = login(&shared, 900_000_000_000_302, p2);
    cave(&shared, &two, "a").await;
    assert_eq!(two.session.assignment().world, a1);
    let _ = two.grant.departure.wait().await.unwrap();
    let frames = [
        two.travel.recv().await.unwrap(),
        two.travel.recv().await.unwrap(),
    ];
    assert_eq!(info_of(&frames[1]).unwrap().unknown_5, Some(3));

    // P1 out to the hub and back: never the cave it left, so a made one.
    let in_cave = (shared.registry)
        .world_login(one.glyph, a1, one.resp, 1, 1, None)
        .unwrap();
    one.session.set_loaded(true);
    travel::change_world(&shared, &one.session, Destination::Hub)
        .await
        .unwrap();
    let out = wire::WorldTransfer::from_raw(&in_cave.departure.wait().await.unwrap()).unwrap();
    assert_eq!(
        (out.unknown_1, out.unknown_2, out.from_world_kind),
        (Some(1), None, Some(16))
    );
    one.grant = (shared.registry)
        .world_login(
            one.glyph,
            shared.worlds.hub().unwrap().world.id,
            one.resp,
            1,
            1,
            None,
        )
        .unwrap();
    one.session.set_loaded(true);
    cave(&shared, &one, "a").await;
    let a2 = one.session.assignment().world;
    assert!(a2 != a1, "a fresh cave a");

    // Cave b opens its own world.
    let in_a2 = (shared.registry)
        .world_login(one.glyph, a2, one.resp, 1, 1, None)
        .unwrap();
    one.session.set_loaded(true);
    cave(&shared, &one, "b").await;
    let b1 = one.session.assignment().world;
    assert!(b1 != a1 && b1 != a2);
    assert_eq!(shared.worlds.get(b1).unwrap().portal_key, "geode_cave_b");
    let _ = in_a2.departure.wait().await;

    // P3's throttle is full: `NM_WORLD_INFO {0: 11}` and it stays.
    let mut three = login(&shared, 900_000_000_000_303, p3);
    let hub = three.session.assignment().world;
    cave(&shared, &three, "c").await;
    assert_eq!(three.session.assignment().world, hub);
    let refused = three.travel.recv().await.unwrap();
    assert_eq!(
        info_of(&refused).unwrap().unknown_0,
        Some(protocol::WORLD_THROTTLED)
    );

    // An invite from a cave is refused reason 6.
    let cave_a = shared.worlds.get(a1).unwrap();
    let answer = crate::friends::invite(&shared, &two.session, 77, &cave_a, "nobody").await;
    let crate::friends::Answer::World(denied) = answer else {
        panic!("no OnRequestDenied");
    };
    assert_eq!(denied, [protocol::request_denied(77, 6, true)]);

    // Idle end: past the join window, the empty a2 ends; a1 (P2 bound for it) and b1 (P1) stay.
    let later = Instant::now() + Duration::from_secs(15 * 60);
    crate::travel::end_idle_caves(&shared, later).await;
    assert!(shared.worlds.get(a2).is_none(), "the empty cave ended");
    assert!(shared.worlds.get(a1).is_some() && shared.worlds.get(b1).is_some());
    server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_made_caves_entry_is_the_caves() {
    let mut store = Store::open_in_memory().unwrap();
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let p1 = store
        .accounts()
        .allow(admin, "test-cave-1", None)
        .unwrap()
        .id;
    let server = crate::ServerBuilder::new(FramingKeys::new([1; 16], [2; 16]), "TEST-1")
        .store(store)
        .hub_entry(Arc::new(crate::HubEntry::synthetic(None).unwrap()))
        .chat_accounts(vec![p1])
        .geode_caves(true)
        .cave_kits(Arc::default())
        .start()
        .await
        .unwrap();
    let shared = Arc::clone(&server.shared);
    let one = login(&shared, 900_000_000_000_311, p1);
    cave(&shared, &one, "c").await;
    let cave = shared.worlds.get(one.session.assignment().world).unwrap();
    let entry = cave.current_entry();

    // WORLD_DATA: f1 19, f13 true, f14 0, f15 the respawn point, f25 0, f28 the empty record;
    // the scenario `First Scenario`, its display `$Cave_C`, its tiers, its one zone cave c's.
    let definition = entry.descriptor().unwrap().world.to_vec();
    let doc = binfab::parse_sections(&definition);
    let world = &doc.sections[0];
    let int = |value: Option<&Value>| match value {
        Some(Value::Varint(v)) => libretrv_content::varint::unzigzag(*v),
        other => panic!("{other:?}"),
    };
    assert_eq!(int(world.get(1)), 19);
    assert_eq!(int(world.get(14)), 0);
    assert_eq!(int(world.get(25)), 0);
    let Some(Value::Object(record)) = world.get(28) else {
        panic!("no f28");
    };
    assert_eq!(record.get(0), Some(&Value::Fixed32(1501.0_f32.to_bits())));
    let text = String::from_utf8_lossy(&definition);
    for expected in [
        "First Scenario",
        "$Cave_C",
        "biome/geode_cave_c",
        "tier5",
        "LootTable_Geode",
    ] {
        assert!(text.contains(expected), "{expected}");
    }

    // Pell the one spawn before WORLD_READY: entity 41, `npc/pebble_pell`, cell (16, 208, 32).
    let spawns: Vec<_> = entry.spawn_burst().collect();
    assert_eq!(spawns.len(), 1);
    let pell = spawns[0];
    assert_eq!(pell.entity_id, Some(41));
    assert_eq!(pell.asset_path.as_deref(), Some("npc/pebble_pell"));
    assert_eq!(
        (pell.cell_x, pell.cell_y, pell.cell_z),
        (Some(16), Some(208), Some(32))
    );

    // The map manifest: the spiral's first 64 cells around the arrival's column (32, 16).
    let manifest = entry::manifest();
    assert_eq!(manifest.len(), 64);
    assert_eq!(&manifest[..3], &[[32, 16], [32, 32], [48, 32]]);
    assert_eq!(
        crate::world::host::geode::world::ARRIVAL,
        WorldData::builtin().arrival.fresh.at
    );

    // The frame after LPL: 0x36 and, for its maker once, the 0x2F0 of the made worlds.
    let first = crate::delves::entry_touch(&shared, &cave, p1, 5000, None).unwrap();
    let again = crate::delves::entry_touch(&shared, &cave, p1, 5000, None).unwrap();
    assert!(first.encoded_len() > again.encoded_len(), "the 0x2F0 once");
    server.shutdown().await;
}

#[test]
fn a_caves_exits_lead_to_the_geode_hub() {
    let (account, world) = (AccountId(1), WorldId(9));
    assert_eq!(
        exits::recall_target(WorldKind::GeodeCave, account, world),
        Route::Handled(Destination::GeodeHub)
    );
    assert_eq!(
        exits::recall_target(WorldKind::Adventure, account, world),
        Route::NotHandled
    );
    assert_eq!(
        exits::death_target(WorldKind::GeodeCave),
        Route::Handled(Destination::CaveDeath)
    );
    assert_eq!(exits::death_target(WorldKind::Delve), Route::NotHandled);
    let trip = CaveTrip {
        letter: 'a',
        asked: Instant::now(),
    };
    assert_eq!(Destination::Cave(trip), Destination::Cave(trip));
    // A value drawn within its span.
    for roll in [0, 1, 18, 19, u64::MAX] {
        let ms = visits::within([124, 142], roll);
        assert!((124..=142).contains(&ms));
    }
    let _ = CaveExit::Death;
}
