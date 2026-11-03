//! The way into the Shadow Tower end to end (Shadow Tower step T3): the atlas's lobby item lands a
//! player of the lobby's power rank in the lobby, made on that first visit and served once, and
//! refuses one below it; the Loot key at a Normal floor portal takes the floor's Normal flux once
//! from a player who holds twice that and opens floor 1, of its zone level, whose first room it
//! lands in; a second player at another Normal portal joins that run free; a third, holding the
//! Normal flux but not the Hard, is refused at the Hard portal. In the first room the opener is
//! shown its next portal closed; its Loot key starts the Cursed Skulls, the mini bosses' first,
//! whose two waves an admin takes away, then the boss spot's (step T5); once those are done the
//! closed portal goes and the open one comes, and the Loot key there teleports the opener on
//! (step T4). The kits, the floor sets, the flux, the party window and the power rank's mastery
//! are made up.

mod support;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use std::collections::BTreeMap;

use trove_admin::{AccountRef, InventoryGrantParams, MasterySetParams, PrefabPath, Request};
use trove_client::{Event, NetEvent, NetParam, Session};
use trove_content::blueprint::BoundingBox;
use trove_content::dungeon::{
    Joint, Kit, KitKind, KitPiece, PieceCell, PieceCells, PieceObject, PieceShape,
};
use trove_content::tables::{
    FloorLevel, FloorSet, FloorSets, ItemCatalog, ItemDef, MasteryReward, MasteryTable,
    PowerRankTable, reward_kind,
};
use trove_world::WorldContent;
use trove_world::dungeon_runs::Prop;
use trove_world::dungeons::{Kits, MemoryPieces};
use trove_world::pads::PAD;
use trove_world::tower::{Clears, DIFFICULTIES, Difficulty, Rooted, Tower, TowerData, UNREACHABLE};
use troved::protocol::WORLD_REQUIREMENTS_NOT_MET;
use troved::world::content::{LOBBY_ITEM_ID, LOBBY_LEVEL};

use support::e2e::login;
use support::*;

/// How long a world change may take here: the first visit makes the world in a debug build.
const CHANGE: Duration = Duration::from_secs(30);

/// The made-up Normal flux of every floor.
const FLUX: i64 = 50;

/// The made-up Normal zone level of every floor.
const LEVEL: i64 = 7;

/// The built-in tower data's tower of one made-up room, with a party window of 10 minutes: a
/// 9 × 9 floor, its plug at a corner, a mob, a mini boss and a boss, beside its start two Normal
/// portals and a Hard one, and its next portal; the floor sets' Normal flux is [`FLUX`] and their
/// Normal level [`LEVEL`], the Hard's and Ultra's above.
fn tower() -> Arc<Tower> {
    let data = TowerData {
        party_window: 600,
        ..TowerData::builtin().clone()
    };
    let [normal, hard, _] = &data.portals;
    let next = &data.next.open;
    let objects = [
        (normal, [3, 1, 0]),
        (normal, [0, 1, 3]),
        (hard, [2, 1, 2]),
        (next, [6, 1, 6]),
    ];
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
    };
    let kits = Kits::new(
        data.kits[..3].iter().map(|name| room(name)).collect(),
        Arc::new(pieces),
    );
    let level = |(flux, level)| FloorLevel {
        flux,
        levels: [level; 2],
        world_tags: Vec::new(),
    };
    let levels = [(FLUX, LEVEL), (5 * FLUX, LEVEL + 1), (10 * FLUX, LEVEL + 2)];
    let sets = data.floors.iter().map(|floor| FloorSet {
        boss: floor.set.clone(),
        name: String::new(),
        levels: levels.map(level).to_vec(),
    });
    let sets = FloorSets {
        sets: sets.collect(),
    };
    Arc::new(Tower::new(data, &sets, &kits, |_: &Rooted| Ok(room("room"))).unwrap())
}

/// The placeholder world content with an item catalog of the flux, a mastery whose level 1 gives
/// the lobby's power rank, and texts of a locked floor and the Normal difficulty.
fn content() -> Arc<WorldContent> {
    let texts = [
        (UNREACHABLE, "Clear {0} floor {1}"),
        (DIFFICULTIES[0], "NORMAL"),
    ];
    let texts = texts.map(|(key, text)| (key.to_owned(), text.to_owned()));
    let flux = ItemDef {
        category: "Crafting".into(),
        stackable: true,
        ..ItemDef::new(&TowerData::builtin().flux)
    };
    let rank = MasteryReward {
        kind: reward_kind::POWER_RANK,
        power_rank_key: 1,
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
    let placeholder = Arc::unwrap_or_clone(troved::world::tables::placeholder());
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
    let event = NetEvent {
        name: "Loot".to_owned(),
        params: vec![NetParam::Int64(portal)],
        constant: None,
    };
    player.send_net_event(&event).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lobby_portal_opens_a_run_for_its_flux_and_a_second_player_joins_it() {
    let harness = Harness::start_with(Options {
        world_content: Some(content()),
        tower: Some(tower()),
        mobs: Some(Arc::new(troved::world::content::MobCatalog::synthetic())),
        adventure_stream: Some(troved::MapStreamSettings { radius: 32 }),
        ..Options::default()
    })
    .await;
    let data = TowerData::builtin();
    let [normal, hard, _] = &data.portals;
    let mut admin = harness.admin().await;
    let mut players = Vec::new();
    for (glyph, name) in [(811, "Opener"), (812, "Joiner"), (813, "Pauper")] {
        let account = harness
            .allow_and_skip(900_000_000_000_000 + glyph, name)
            .await;
        players.push((account, login(&harness, 900_000_000_000_000 + glyph).await));
    }
    let mastery = |account| {
        Request::MasterySet(MasterySetParams {
            account: AccountRef::Id(trove_admin::AccountId(account)),
            level: 1,
        })
    };
    let grant = |account, runs| {
        Request::InventoryGrant(InventoryGrantParams {
            account: AccountRef::Id(trove_admin::AccountId(account)),
            prefab: PrefabPath::new(&data.flux).unwrap(),
            count: runs * u32::try_from(FLUX).unwrap(),
        })
    };
    let [(opener, first), (joiner, second), (pauper, third)] = &mut players[..] else {
        unreachable!()
    };

    // Below the lobby's power rank the atlas's join is refused; at it, all three go in.
    join_lobby(third).await;
    refused(third, WORLD_REQUIREMENTS_NOT_MET).await;
    for account in [*opener, *joiner, *pauper] {
        admin.call(&mastery(account)).await.unwrap();
    }
    let lobby = to_lobby(first).await;
    let normal_first = shown(first, normal, 1).await;
    assert_eq!(to_lobby(second).await, lobby);
    let normal_second = shown(second, normal, 2).await;
    assert_eq!(to_lobby(third).await, lobby);
    let hard_third = shown(third, hard, 1).await;
    let lobbies = harness.server().worlds().into_iter();
    let lobbies = lobbies.filter(|world| world.kind == trove_store::WorldKind::TowerLobby);
    assert_eq!(lobbies.count(), 1, "one lobby, on one port");
    admin.call(&grant(*opener, 2)).await.unwrap();
    admin.call(&grant(*pauper, 1)).await.unwrap();

    // The opener's flux opens floor 1 at Normal, of its level; it lands in the first room.
    loot(first, normal_first).await;
    let run = follow_change(first, 12, "shadow_dungeon").await;
    assert_ne!(run, lobby);
    let definition = troved::reading::parse_world_data(first.world_data().unwrap()).unwrap();
    assert_eq!(i64::from(definition.level), LEVEL);
    let x = first.own_position().unwrap().x;
    assert!((0.0..PAD as f32).contains(&x), "{x}");
    let worlds = harness.server().worlds();
    assert!(
        worlds.iter().any(|world| world.name == "floor1-normal-1"),
        "{worlds:?}"
    );
    let list = Request::InventoryList(trove_admin::AccountParams {
        account: AccountRef::Id(trove_admin::AccountId(*opener)),
    });
    let held: trove_admin::results::InventoryReport = admin.call_as(&list).await.unwrap();
    let flux = held
        .slots
        .iter()
        .filter(|slot| slot.prefab.as_ref() == Some(&data.flux));
    let flux: u32 = flux.map(|slot| slot.count).sum();
    assert_eq!(i64::from(flux), FLUX, "one run's flux is gone");

    // Its next portal stands closed until its Cursed Skulls are done, then open, leading on.
    let closed = shown(first, &data.next.closed, 1).await;
    shown(first, "npc/", 1).await;
    let skulls = trove_world::data::Data::builtin().prop_prefab(Prop::Skulls);
    let quest = shown(first, skulls, 1).await;
    let despawn = Request::MobDespawn(trove_admin::AccountParams {
        account: AccountRef::Id(trove_admin::AccountId(*opener)),
    });
    let gone = |entity: i64| {
        move |event: &Event| match event {
            Event::EntityLeft { entity_id, .. } => i64::try_from(*entity_id) == Ok(entity),
            _ => false,
        }
    };
    for (waves, totem) in [(&[6, 2][..], Some(quest)), (&[1], None)] {
        loot(first, 0).await;
        for &mobs in waves {
            shown(first, "npc/", mobs).await;
            admin.call(&despawn).await.unwrap();
        }
        if let Some(totem) = totem {
            first.wait_for_event(CHANGE, gone(totem)).await.unwrap();
        }
    }
    first.wait_for_event(CHANGE, gone(closed)).await.unwrap();
    let open = shown(first, &data.next.open, 1).await;
    loot(first, open).await;
    let teleport = |event: &Event| match event {
        Event::NetEvent { name, .. } => name.as_deref() == Some("TeleportTo"),
        _ => false,
    };
    first.wait_for_event(CHANGE, teleport).await.unwrap();

    // A second player at the other Normal portal joins that run, free.
    loot(second, normal_second).await;
    assert_eq!(follow_change(second, 12, "shadow_dungeon").await, run);

    // A third, holding the Normal flux, is short of the Hard and stays.
    loot(third, hard_third).await;
    refused(third, WORLD_REQUIREMENTS_NOT_MET).await;
    for (_, player) in players {
        player.close().await;
    }
}

/// The floors a player cleared this week open the next (Shadow Tower step T9): a player whose
/// store holds floors 1 to 3 cleared on Hard this week and floor 4 on Normal is refused `!floor 6`
/// with the text of a locked floor, and takes `!floor 5`; the Hard portal then refuses that floor,
/// below which floor 4 was not cleared on Hard, and drops the choice, so a second press there
/// opens floor 4, its lowest not cleared, and a Normal portal floor 5.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_portal_opens_the_lowest_floor_not_cleared_this_week_and_floor_replays_one() {
    const GLYPH: u64 = 900_000_000_000_821;
    const EMAIL: &str = "climber@example.invalid";
    let prepare = |store: &mut trove_store::Store| {
        let (admin, glyph) = (
            trove_store::Actor::Admin { uid: 0, pid: 1 },
            GLYPH.to_string(),
        );
        let allowed = store.accounts().allow(admin, &glyph, Some("Climber"));
        let account = allowed.unwrap().id;
        store.import().skip(admin, account).unwrap();
        let mut clears = Clears::default();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        let now = i64::try_from(now.unwrap().as_millis()).unwrap();
        (1..=3).for_each(|floor| clears.record(floor, Difficulty::Hard, now));
        clears.record(4, Difficulty::Normal, now);
        let meta = trove_store::ProfileMeta {
            active_class_id: None,
            extra: Some(serde_json::json!({ "shadow_tower": clears })),
        };
        let profile = store.profile().upsert_profile_meta_local(account, &meta);
        profile.unwrap();
    };
    let harness = Harness::start_with(Options {
        world_content: Some(content()),
        tower: Some(tower()),
        mobs: Some(Arc::new(troved::world::content::MobCatalog::synthetic())),
        adventure_stream: Some(troved::MapStreamSettings { radius: 32 }),
        prepare: Some(Box::new(prepare)),
        ..Options::default()
    })
    .await;
    let mut lines = as_login(&harness, GLYPH, EMAIL).await.ok().unwrap();
    for (line, reply) in [
        ("!floor 6", "Clear NORMAL floor 5"),
        ("!floor 5", "The next Shadow Tower run you open is floor 5."),
    ] {
        lines.conn.send(&chat_line(line)).await;
        assert_eq!(expect_system_line(&mut lines.conn).await, reply);
    }
    drop(lines);
    harness.wait_for_sessions(0).await;

    let climber = AccountRef::Name(trove_admin::DisplayName::new("Climber").unwrap());
    let mut admin = harness.admin().await;
    let mastery = Request::MasterySet(MasterySetParams {
        account: climber.clone(),
        level: 1,
    });
    admin.call(&mastery).await.unwrap();
    let data = TowerData::builtin();
    let grant = Request::InventoryGrant(InventoryGrantParams {
        account: climber,
        prefab: PrefabPath::new(&data.flux).unwrap(),
        count: 6 * u32::try_from(FLUX).unwrap(),
    });
    admin.call(&grant).await.unwrap();
    let mut player = login(&harness, GLYPH).await;
    // By lobby visit, the portal pressed and what each press opens, `None` for a refusal.
    let visits = [
        (10, 1, &[None, Some("floor4-hard-")][..]),
        (12, 0, &[Some("floor5-normal-")]),
    ];
    for (from, portal, presses) in visits {
        join_lobby(&mut player).await;
        follow_change(&mut player, from, "shadowtower_lobby").await;
        let portal = shown(&mut player, &data.portals[portal], 1).await;
        for run in presses {
            loot(&mut player, portal).await;
            let Some(run) = run else {
                refused(&mut player, WORLD_REQUIREMENTS_NOT_MET).await;
                continue;
            };
            follow_change(&mut player, 12, "shadow_dungeon").await;
            let worlds = harness.server().worlds();
            assert!(
                worlds.iter().any(|world| world.name.starts_with(run)),
                "{worlds:?}"
            );
        }
    }
    player.close().await;
}
