//! The way into the Shadow Tower end to end: the atlas's lobby item lands a player of the lobby's
//! power rank in the lobby, served once, and refuses one below it. The lobby's stations stand
//! closed though the store held them open; the window's OPEN of a floor not open to a player, or
//! without its flux, opens nothing; at the Hard station it takes floor 3's Hard flux once from a
//! player who cleared floors 1 and 2 on Hard, who stays, and opens it there; a second OPEN takes
//! nothing. A player's Loot key at the open portal, and a later one's `InteractWithBlock` at its
//! cell, take them into the run free, whose world data names its Pinnacle's pad on hexes as deep
//! as wide; once they have left, the run ends and the station stands closed again, its Loot key
//! moving nobody, as does a floor nobody went into after its linger. An admin's `!floor` opens
//! past the clears and the Power Rank. In the first room the first in is
//! shown its next portal closed; its Loot key starts the Cursed Skulls, the mini bosses' first,
//! whose two waves an admin takes away, then the boss spot's; once those are done the closed portal
//! goes and the open one comes, and the Loot key there teleports the player on. In a run of a
//! Pinnacle alone its station opens the next floor at a difficulty its prefabs do not name, and the
//! window's LOBBY leads back. The kits, the floor sets, the flux, the linger and the power rank's
//! mastery are made up.

mod support;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use std::collections::BTreeMap;

use libretrv_admin::{AccountRef, InventoryGrantParams, MasterySetParams, PrefabPath, Request};
use libretrv_client::{Event, NetEvent, NetParam, Session};
use libretrv_content::blueprint::BoundingBox;
use libretrv_content::dungeon::{
    Joint, Kit, KitKind, KitPiece, PieceCell, PieceCells, PieceObject, PieceShape, PieceSwitch,
    SWITCHABLE_PORTAL,
};
use libretrv_content::tables::{
    FloorLevel, FloorSet, FloorSets, ItemCatalog, ItemDef, MasteryReward, MasteryTable,
    PowerRankTable, reward_kind,
};
use libretrv_world::dungeon_runs::Prop;
use libretrv_world::dungeons::{Kits, MemoryPieces};
use libretrv_world::pads::PAD;
use libretrv_world::tower::{
    Clears, Difficulty, LOBBY_NAME, NO_FLOOR, PINNACLE_ZONE, Rooted, Tower, TowerData,
};
use libretrv_world::zones::ZoneLayout;
use libretrv_world::{BlockPos, WorldContent};
use libretrvd::protocol::{RUN_SCENARIO, WORLD_REQUIREMENTS_NOT_MET};
use libretrvd::world::content::{LOBBY_ITEM_ID, LOBBY_LEVEL};

use support::e2e::login;
use support::*;

/// How long a world change may take here: the first visit makes the world in a debug build.
const CHANGE: Duration = Duration::from_secs(30);

/// The made-up Normal flux of every floor.
const FLUX: i64 = 50;

/// The made-up Normal zone level of every floor but the last, within the lobby's power rank.
const LEVEL: i64 = 2;

/// The made-up closed forms of the Normal and Hard stations.
const CLOSED: [&str; 2] = [
    "placeable/portal/zq_closed_normal",
    "placeable/portal/zq_closed_hard",
];

/// The made-up open and closed forms of a station like a Pinnacle's, which name no difficulty.
const ARENA: [&str; 2] = [
    "placeable/portal/zq_arena_open",
    "placeable/portal/zq_arena_shut",
];

/// The built-in tower data's tower of one made-up room, its runs of `rooms` dungeons lingering
/// 10 s, with its Normal, Hard and [`ARENA`] stations.
fn tower(rooms: usize) -> Arc<Tower> {
    let data = TowerData {
        linger: 10,
        rooms,
        ..TowerData::builtin().clone()
    };
    let [normal, hard, _] = &data.portals;
    let (next, arena) = (&data.next.open, &ARENA[0].to_owned());
    let objects = [
        (normal, [3, 1, 0]),
        (hard, [2, 1, 2]),
        (next, [6, 1, 6]),
        (arena, [5, 1, 4]),
    ];
    // A record: its first section names the open prefab, its second the closed one.
    let record = |open: &str, closed: &str| {
        let open = [&[0x08, open.len() as u8][..], open.as_bytes(), &[0x1E]].concat();
        [
            open,
            vec![0x08, closed.len() as u8],
            closed.into(),
            vec![0x1E],
        ]
        .concat()
    };
    let switches = [
        (normal, CLOSED[0], [3, 1, 0]),
        (hard, CLOSED[1], [2, 1, 2]),
        (arena, ARENA[1], [5, 1, 4]),
    ];
    let switches = switches.map(|(open, closed, pos)| PieceSwitch {
        cell: PieceCell {
            pos,
            kind: SWITCHABLE_PORTAL,
            data: 0,
        },
        record: record(open, closed),
    });
    let objects = objects.map(|(prefab, pos)| PieceObject {
        pos,
        prefab: prefab.clone(),
        turns: 0,
    });
    let path = PathBuf::from("room.blueprint");
    let floor = (0..9).flat_map(|x| (0..9).map(move |z| [x, 0, z]));
    let cells = PieceCells {
        cells: floor
            .map(|pos| PieceCell {
                pos,
                kind: 21,
                data: 0,
            })
            .collect(),
        objects: objects.to_vec(),
        switches: switches.to_vec(),
        ..PieceCells::default()
    };
    let mut pieces = MemoryPieces::new();
    pieces.insert(path.clone(), cells);
    let joint = |number, pos| Joint {
        number,
        turns: 0,
        pos,
    };
    let shape = PieceShape {
        name: "room".into(),
        path,
        plug: joint(0, [0, 0, 0]),
        sockets: Vec::new(),
        tags: vec![
            joint(1, [6, 1, 2]),
            joint(3, [2, 1, 6]),
            joint(4, [4, 1, 6]),
        ],
        bounds: BoundingBox {
            min: [0, 0, 0],
            max: [8, 1, 8],
        },
        collisions: Vec::new(),
        cells: 81,
    };
    let room = |name: &str| Kit {
        name: name.into(),
        kind: KitKind::Dungeon,
        pieces: vec![KitPiece {
            shape: Arc::new(shape.clone()),
            quantity: 1,
            weight: 1.0,
        }],
        bounds: None,
        skipped: Vec::new(),
        folder: String::new(),
        captured: false,
    };
    let kits = Kits::new(
        data.kits[..3].iter().map(|name| room(name)).collect(),
        Arc::new(pieces),
        &[],
    );
    let level = |(flux, level)| FloorLevel {
        flux,
        levels: [level; 2],
        world_tags: Vec::new(),
    };
    let levels = [(FLUX, LEVEL), (5 * FLUX, LEVEL + 1), (10 * FLUX, LEVEL + 2)];
    let sets = data.floors.iter().enumerate().map(|(at, floor)| FloorSet {
        boss: floor.set.clone(),
        name: String::new(),
        levels: levels
            .map(|(flux, level)| (flux, level + 10 * i64::from(at == 5)))
            .map(level)
            .to_vec(),
    });
    let sets = FloorSets {
        sets: sets.collect(),
        ..FloorSets::default()
    };
    // A Pinnacle's or the lobby's kit keeps its own name, so that a run names its Pinnacle's zone.
    let rooted = |rooted: &Rooted| Ok(room(&rooted.kit));
    Arc::new(Tower::new(data, &sets, &kits, rooted).unwrap())
}

/// The placeholder world content with an item catalog of the flux, a mastery whose level 1 gives
/// the lobby's power rank, and the text of a refused opening.
fn content() -> Arc<WorldContent> {
    let texts = [(NO_FLOOR, "Can't enter the floor")];
    let texts = texts.map(|(key, text)| (key.to_owned(), text.to_owned()));
    let flux = ItemDef {
        category: "Crafting".into(),
        stackable: true,
        ..ItemDef::new(&TowerData::builtin().flux)
    };
    let rank = MasteryReward {
        kind: reward_kind::POWER_RANK,
        power_rank_key: 1,
        ..MasteryReward::default()
    };
    let mastery = MasteryTable {
        deltas: vec![0, 0],
        level_rewards: vec![Vec::new(); 2],
        recurring: vec![rank],
        cap: 1,
        ..MasteryTable::default()
    };
    let power_ranks = PowerRankTable {
        rows: BTreeMap::from([(1, LOBBY_LEVEL.power_rank())]),
    };
    let placeholder = Arc::unwrap_or_clone(libretrvd::world::tables::placeholder());
    Arc::new(
        placeholder
            .with_items(ItemCatalog::from_items(vec![flux]))
            .with_power_ranks(power_ranks)
            .with_mastery(mastery)
            .with_names(BTreeMap::from(texts)),
    )
}

/// Waits for the world change to `key`'s world and logs in to it; returns the new world's id.
async fn follow_change(player: &mut Session, from: u32, key: &str) -> Option<i64> {
    let transfer =
        player.wait_for_event(CHANGE, |event| matches!(event, Event::WorldTransfer { .. }));
    let expected = Event::WorldTransfer {
        from_kind: Some(from),
        to_kind: Some(12),
        hub: None,
        portal_key: key.to_owned(),
    };
    assert_eq!(transfer.await.unwrap(), expected);
    let changed = |event: &Event| matches!(event, Event::WorldChanged { .. });
    player.wait_for_event(CHANGE, changed).await.unwrap();
    player.login().await.unwrap();
    player.world_id()
}

/// The entity of the first `count`-th object of `prefab` the player is shown.
async fn shown(player: &mut Session, prefab: &str, count: usize) -> i64 {
    let mut seen = Vec::new();
    while seen.len() < count {
        let event = player.wait_for_event(CHANGE, |event| {
            matches!(event, Event::EntitySpawned { asset_path: Some(path), .. } if path.contains(prefab))
        });
        if let Event::EntitySpawned { entity_id, .. } = event.await.unwrap() {
            seen.push(i64::try_from(entity_id.unwrap()).unwrap());
        }
    }
    seen[count - 1]
}

/// The cell of the first object of `prefab` the player is shown.
async fn shown_at(player: &mut Session, prefab: &str) -> BlockPos {
    let event = player.wait_for_event(CHANGE, |event| {
        matches!(event, Event::EntitySpawned { asset_path: Some(path), .. } if path.contains(prefab))
    });
    let Ok(Event::EntitySpawned { position, .. }) = event.await else {
        panic!("{prefab} not shown");
    };
    let [x, y, z] = position
        .map(|at| [at.x.floor(), at.y, at.z.floor()].map(|at| at as i32))
        .unwrap();
    BlockPos::new(x, y, z)
}

/// The player, in the hub, joins the atlas's lobby item.
async fn join_lobby(player: &mut Session) {
    let item = i32::try_from(LOBBY_ITEM_ID).unwrap();
    let level = i32::from(LOBBY_LEVEL.get());
    player.join_atlas(item, level, true).await.unwrap();
}

/// The player, in the hub, joins the atlas's lobby item; returns the lobby's id.
async fn to_lobby(player: &mut Session) -> Option<i64> {
    join_lobby(player).await;
    follow_change(player, 10, "shadowtower_lobby").await
}

/// The player's world change is refused with `code`.
async fn refused(player: &mut Session, code: i32) {
    let answer = player.wait_for_event(CHANGE, |event| {
        matches!(
            event,
            Event::WorldChangeRefused { .. } | Event::WorldTransfer { .. }
        )
    });
    assert_eq!(answer.await.unwrap(), Event::WorldChangeRefused { code });
}

/// The Loot key at the entity `portal`.
async fn loot(player: &mut Session, portal: i64) {
    send(player, "Loot", vec![NetParam::Int64(portal)], None).await;
}

/// The net event `name` of `params` on the component `constant`, as the client sends it.
async fn send(player: &mut Session, name: &str, params: Vec<NetParam>, constant: Option<u32>) {
    let (name, params) = (name.to_owned(), params);
    let event = NetEvent {
        name,
        params,
        constant,
    };
    player.send_net_event(&event).await.unwrap();
}

/// The tower window's OPEN at the station at `cell`: floor set `set` at `difficulty`.
async fn open(player: &mut Session, cell: BlockPos, set: i64, difficulty: Difficulty) {
    let cell = NetParam::Vec3(cell.to_array().map(i64::from));
    let params = vec![cell, NetParam::Int(set), NetParam::Int(difficulty as i64)];
    send(player, "OpenPortal", params, Some(317)).await;
}

/// The flux `account` holds, as the admin socket lists it.
async fn flux_of(admin: &mut libretrv_admin::AdminClient, account: u64) -> i64 {
    let list = Request::InventoryList(libretrv_admin::AccountParams {
        account: AccountRef::Id(libretrv_admin::AccountId(account)),
    });
    let held: libretrv_admin::results::InventoryReport = admin.call_as(&list).await.unwrap();
    let flux = TowerData::builtin().flux.as_str();
    let flux = held
        .slots
        .iter()
        .filter(|slot| slot.prefab.as_deref() == Some(flux));
    i64::from(flux.map(|slot| slot.count).sum::<u32>())
}

/// Floors 1 to 5 cleared on Hard this week, in `store` for `account`.
fn cleared(store: &mut libretrv_store::Store, account: libretrv_store::AccountId) {
    let mut clears = Clears::default();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let now = i64::try_from(now.unwrap().as_millis()).unwrap();
    (1..=5).for_each(|floor| clears.record(floor, Difficulty::Hard, now));
    let meta = libretrv_store::ProfileMeta {
        active_class_id: None,
        extra: Some(serde_json::json!({ "shadow_tower": clears })),
    };
    let profile = store.profile().upsert_profile_meta_local(account, &meta);
    profile.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_station_opens_its_floor_for_its_flux_until_the_run_ends_and_players_go_in_free() {
    const ALICE: u64 = 900_000_000_000_811;
    let tower = tower(3);
    let stored = Arc::clone(&tower);
    let alice_id = Arc::new(std::sync::OnceLock::new());
    let kept = Arc::clone(&alice_id);
    // The lobby as an older store held it, its stations open, and Alice's clears.
    let prepare = move |store: &mut libretrv_store::Store| {
        let admin = libretrv_store::Actor::Admin { uid: 0, pid: 1 };
        let alice = store
            .accounts()
            .allow(admin, &ALICE.to_string(), Some("Alice"));
        let alice = alice.unwrap().id;
        kept.set(u64::try_from(alice.0).unwrap()).unwrap();
        store.import().skip(admin, alice).unwrap();
        cleared(store, alice);
        let lobby =
            libretrv_store::NewWorld::new(LOBBY_NAME, libretrv_store::WorldKind::TowerLobby);
        let lobby = store.worlds().create(admin, &lobby).unwrap().id;
        for station in stored.stations() {
            let open = libretrv_store::NewObject {
                path: station.open.clone(),
                pos: station.cell.to_array(),
                rotation: 0,
                owner: None,
                item: None,
            };
            store.objects().place(lobby, &open).unwrap();
        }
    };
    let harness = Harness::start_with(Options {
        world_content: Some(content()),
        tower: Some(Arc::clone(&tower)),
        mobs: Some(Arc::new(libretrvd::world::content::MobCatalog::synthetic())),
        adventure_stream: Some(libretrvd::MapStreamSettings { radius: 32 }),
        prepare: Some(Box::new(prepare)),
        ..Options::default()
    })
    .await;
    let data = TowerData::builtin();
    let [normal, hard, _] = &data.portals;
    let cell_of = |open: &String| {
        let mut stations = tower.stations().iter();
        stations.find(|station| &station.open == open).unwrap().cell
    };
    let (normal_cell, cell) = (cell_of(normal), cell_of(hard));
    // Whether the player is shown the Normal station's open portal within 2 s.
    let opens = async |player: &mut Session| {
        let open = |event: &Event| matches!(event, Event::EntitySpawned { asset_path: Some(path), .. } if path.contains(normal.as_str()));
        player
            .wait_for_event(Duration::from_secs(2), open)
            .await
            .is_ok()
    };
    let mut admin = harness.admin().await;
    let alice = *alice_id.get().unwrap();
    let mut players = vec![(alice, login(&harness, ALICE).await)];
    for (glyph, name) in [(812, "Bob"), (813, "Carol")] {
        let account = harness
            .allow_and_skip(900_000_000_000_000 + glyph, name)
            .await;
        players.push((account, login(&harness, 900_000_000_000_000 + glyph).await));
    }
    let mastery = |account, level| {
        Request::MasterySet(MasterySetParams {
            account: AccountRef::Id(libretrv_admin::AccountId(account)),
            level,
            track: Default::default(),
        })
    };
    let grant = |account, count: i64| {
        Request::InventoryGrant(InventoryGrantParams {
            account: AccountRef::Id(libretrv_admin::AccountId(account)),
            prefab: PrefabPath::new(&data.flux).unwrap(),
            count: u32::try_from(count).unwrap(),
        })
    };
    let [(alice, first), (bob, second), (carol, third)] = &mut players[..] else {
        unreachable!()
    };

    // Below the lobby's power rank the atlas's join is refused (an admin's mastery 0, which lasts
    // until the next entry: every entry is at mastery 1 at least); at it, all three go in.
    admin.call(&mastery(*carol, 0)).await.unwrap();
    join_lobby(third).await;
    refused(third, WORLD_REQUIREMENTS_NOT_MET).await;
    for account in [*alice, *bob, *carol] {
        admin.call(&mastery(account, 1)).await.unwrap();
    }
    let lobby = to_lobby(first).await;
    shown(first, CLOSED[1], 1).await;
    assert_eq!(to_lobby(second).await, lobby);
    let lobbies = harness.server().worlds().into_iter();
    let lobbies = lobbies.filter(|world| world.kind == libretrv_store::WorldKind::TowerLobby);
    assert_eq!(lobbies.count(), 1, "one lobby, on one port");
    admin.call(&grant(*alice, 10 * FLUX)).await.unwrap();
    admin.call(&grant(*bob, FLUX)).await.unwrap();

    // Bob, with nothing cleared, may not open floor 2.
    open(second, normal_cell, 1, Difficulty::Normal).await;
    assert!(!opens(second).await, "floor 2 is not open to Bob");
    // Nor Alice floor 6, past her Power Rank, though she cleared floor 5.
    open(first, normal_cell, 5, Difficulty::Normal).await;
    assert!(!opens(first).await, "floor 6 is above Alice's rank");

    // Alice opens floor 3 on Hard at the Hard station, of its level, and stays; Bob's Loot key at
    // its portal takes him into its first room.
    open(first, cell, 2, Difficulty::Hard).await;
    shown(first, hard, 1).await;
    let portal = shown(second, hard, 1).await;
    loot(second, portal).await;
    let run = follow_change(second, 12, "shadow_dungeon").await;
    assert_ne!(run, lobby);
    let definition = libretrvd::reading::parse_world_data(second.world_data().unwrap()).unwrap();
    assert_eq!(i64::from(definition.level), LEVEL + 1);
    // Its hexes are as deep as wide, as the client's cells need, and its fourth pad, the
    // Pinnacle's, is the Pinnacle's zone.
    let [wide, deep] = definition.scenario.hex_size;
    assert_eq!(wide, deep);
    let layout = ZoneLayout::new(&definition.layout(), definition.seed);
    let zone_of = |pad: i32| {
        let at = layout.warped_zone_at((pad * PAD + PAD / 2) as f32, (PAD / 2) as f32);
        definition.scenario.zones[at.unwrap()].name.as_str()
    };
    assert_eq!([0, 3].map(zone_of), [RUN_SCENARIO.1, PINNACLE_ZONE]);
    let x = second.own_position().unwrap().x;
    assert!((0.0..PAD as f32).contains(&x), "{x}");
    let worlds = harness.server().worlds();
    assert!(
        worlds.iter().any(|world| world.name == "floor3-hard-1"),
        "{worlds:?}"
    );
    open(first, cell, 2, Difficulty::Hard).await;

    // Its next portal stands closed until its Cursed Skulls are done, then open, leading on.
    let closed = shown(second, &data.next.closed, 1).await;
    shown(second, "npc/", 1).await;
    let skulls = libretrv_world::data::Data::builtin().prop_prefab(Prop::Skulls);
    let quest = shown(second, skulls, 1).await;
    let despawn = Request::MobDespawn(libretrv_admin::AccountParams {
        account: AccountRef::Id(libretrv_admin::AccountId(*bob)),
    });
    let gone = |entity: i64| {
        move |event: &Event| match event {
            Event::EntityLeft { entity_id, .. } => i64::try_from(*entity_id) == Ok(entity),
            _ => false,
        }
    };
    for (waves, totem) in [(&[6, 2][..], Some(quest)), (&[1], None)] {
        loot(second, 0).await;
        for &mobs in waves {
            shown(second, "npc/", mobs).await;
            admin.call(&despawn).await.unwrap();
        }
        if let Some(totem) = totem {
            second.wait_for_event(CHANGE, gone(totem)).await.unwrap();
        }
    }
    second.wait_for_event(CHANGE, gone(closed)).await.unwrap();
    let next = shown(second, &data.next.open, 1).await;
    loot(second, next).await;
    let teleport = |event: &Event| match event {
        Event::NetEvent { name, .. } => name.as_deref() == Some("TeleportTo"),
        _ => false,
    };
    second.wait_for_event(CHANGE, teleport).await.unwrap();

    // Carol, come after the opening, is shown the open portal; without flux she opens nothing, and
    // goes in at the open one's cell.
    assert_eq!(to_lobby(third).await, lobby);
    shown(third, hard, 1).await;
    open(third, normal_cell, 0, Difficulty::Normal).await;
    assert!(!opens(third).await, "Carol holds no flux");
    let block = NetParam::Vec3(cell.to_array().map(i64::from));
    send(third, "InteractWithBlock", vec![block], None).await;
    assert_eq!(follow_change(third, 12, "shadow_dungeon").await, run);

    // Once both have left, the run ends and the station stands closed: its Loot key moves nobody.
    let (alice, bob) = (*alice, *bob);
    let mut players = players.into_iter().map(|(_, player)| player);
    let mut first = players.next().unwrap();
    for player in players {
        player.close().await;
    }
    let closed = shown(&mut first, CLOSED[1], 1).await;
    loot(&mut first, closed).await;
    let moved = |event: &Event| matches!(event, Event::WorldTransfer { .. });
    assert!(
        first
            .wait_for_event(Duration::from_secs(2), moved)
            .await
            .is_err()
    );

    // A floor nobody goes into stands open until its run's linger is over.
    open(&mut first, normal_cell, 0, Difficulty::Normal).await;
    shown(&mut first, normal, 1).await;
    shown(&mut first, CLOSED[0], 1).await;
    assert_eq!(
        flux_of(&mut admin, alice).await,
        4 * FLUX,
        "two openings' flux"
    );
    assert_eq!(flux_of(&mut admin, bob).await, FLUX, "going in is free");
    first.close().await;
}

/// An admin's `!floor` opens a floor past its clears and rank; a player's is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_admin_opens_a_floor_past_its_clears_and_rank_and_floor_is_for_admins() {
    const WARDEN: u64 = 900_000_000_000_821;
    const CLIMBER: u64 = 900_000_000_000_822;
    let tower = tower(3);
    let harness = Harness::start_with(Options {
        world_content: Some(content()),
        tower: Some(Arc::clone(&tower)),
        mobs: Some(Arc::new(libretrvd::world::content::MobCatalog::synthetic())),
        adventure_stream: Some(libretrvd::MapStreamSettings { radius: 32 }),
        chat_accounts: vec![1],
        ..Options::default()
    })
    .await;
    let warden = harness.allow_and_skip(WARDEN, "Warden").await;
    harness.allow_and_skip(CLIMBER, "Climber").await;
    let lines = as_login(&harness, CLIMBER, "climber@example.invalid").await;
    let mut lines = lines.ok().unwrap();
    lines.conn.send(&chat_line("!floor 2")).await;
    let refused = expect_system_line(&mut lines.conn).await;
    assert_eq!(refused, "Can't enter the floor");

    let data = TowerData::builtin();
    let mut admin = harness.admin().await;
    let account = AccountRef::Id(libretrv_admin::AccountId(warden));
    let mastery = Request::MasterySet(MasterySetParams {
        account: account.clone(),
        level: 1,
        track: Default::default(),
    });
    admin.call(&mastery).await.unwrap();
    let grant = Request::InventoryGrant(InventoryGrantParams {
        account,
        prefab: PrefabPath::new(&data.flux).unwrap(),
        count: u32::try_from(5 * FLUX).unwrap(),
    });
    admin.call(&grant).await.unwrap();
    let mut player = login(&harness, WARDEN).await;
    to_lobby(&mut player).await;
    let hard = &data.portals[1];
    player.send_chat("!floor 6", HUB_SAY).await.unwrap();
    shown(&mut player, hard, 1).await;
    assert_eq!(flux_of(&mut admin, warden).await, 0);
    let worlds = harness.server().worlds();
    assert!(
        worlds.iter().any(|world| world.name == "floor6-hard-1"),
        "{worlds:?}"
    );
    player.close().await;
}

/// A Pinnacle's station opens the next floor, and its LOBBY button leads back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pinnacles_station_opens_the_next_floor_and_its_lobby_button_leads_back() {
    const ALICE: u64 = 900_000_000_000_831;
    let tower = tower(0);
    let alice_id = Arc::new(std::sync::OnceLock::new());
    let kept = Arc::clone(&alice_id);
    let prepare = move |store: &mut libretrv_store::Store| {
        let admin = libretrv_store::Actor::Admin { uid: 0, pid: 1 };
        let alice = store
            .accounts()
            .allow(admin, &ALICE.to_string(), Some("Alice"));
        let alice = alice.unwrap().id;
        kept.set(u64::try_from(alice.0).unwrap()).unwrap();
        store.import().skip(admin, alice).unwrap();
        cleared(store, alice);
    };
    let harness = Harness::start_with(Options {
        world_content: Some(content()),
        tower: Some(Arc::clone(&tower)),
        mobs: Some(Arc::new(libretrvd::world::content::MobCatalog::synthetic())),
        adventure_stream: Some(libretrvd::MapStreamSettings { radius: 32 }),
        prepare: Some(Box::new(prepare)),
        ..Options::default()
    })
    .await;
    let data = TowerData::builtin();
    let mut admin = harness.admin().await;
    let id = *alice_id.get().unwrap();
    let account = AccountRef::Id(libretrv_admin::AccountId(id));
    let mastery = Request::MasterySet(MasterySetParams {
        account: account.clone(),
        level: 1,
        track: Default::default(),
    });
    admin.call(&mastery).await.unwrap();
    let grant = Request::InventoryGrant(InventoryGrantParams {
        account,
        prefab: PrefabPath::new(&data.flux).unwrap(),
        count: u32::try_from(6 * FLUX).unwrap(),
    });
    admin.call(&grant).await.unwrap();
    let mut alice = login(&harness, ALICE).await;
    let lobby = to_lobby(&mut alice).await;
    let normal = &data.portals[0];
    let station = tower.stations().iter().find(|at| &at.open == normal);
    open(&mut alice, station.unwrap().cell, 0, Difficulty::Normal).await;
    let portal = shown(&mut alice, normal, 1).await;
    loot(&mut alice, portal).await;
    let first = follow_change(&mut alice, 12, "shadow_dungeon").await;

    // In the Pinnacle its station stands closed; OPEN there takes floor 2 on Hard, and its Loot
    // key there.
    let cell = shown_at(&mut alice, ARENA[1]).await;
    open(&mut alice, cell, 1, Difficulty::Hard).await;
    let portal = shown(&mut alice, ARENA[0], 1).await;
    assert_eq!(flux_of(&mut admin, id).await, 0);
    loot(&mut alice, portal).await;
    let second = follow_change(&mut alice, 12, "shadow_dungeon").await;
    assert_ne!(second, first);
    let worlds = harness.server().worlds();
    assert!(
        worlds.iter().any(|world| world.name == "floor2-hard-1"),
        "{worlds:?}"
    );

    // The window's LOBBY, the atlas's join of the lobby, takes her back.
    join_lobby(&mut alice).await;
    assert_eq!(
        follow_change(&mut alice, 12, "shadowtower_lobby").await,
        lobby
    );
    alice.close().await;
}
