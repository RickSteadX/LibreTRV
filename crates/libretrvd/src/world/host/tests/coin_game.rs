//! A coin game in the world host (`super::super::minigame`), on a made-up map. The scoreboard row
//! the client finds its own by, and the join's barred rides and locked slots. A coin taken for
//! good and a fall out of the map.

use super::*;
use crate::protocol::minigames::SCOREBOARD_COMPONENT;
use crate::world::content::{Minigames, MinigamesData, Run};
use libretrv_content::binfab::{self, Field, Object, Value};
use libretrv_content::blueprint::{self, BlueprintEntity, Colour, Voxel};
use libretrv_content::kiwi::{self, KiwiColumn};
use libretrv_content::tables::{
    Challenge, ChallengeGoal, ChallengeLevel, ChallengeShow, Challenges,
};
use libretrv_entity::{Change, ComponentView, Val, wires};
use libretrv_world::minigame::{self, ALL_RIDES, COIN_KIND, SPAWN_TAG};
use libretrv_world::{BlockPos, column_origin};

const KEY: &str = "minigame_collect_zq";
const COIN: &str = "placeable/block/gameplay/pickup_coin_small";

/// The made-up map's cells: a 5 x 5 floor, a small coin on its centre and a spawn tag beside it.
const COIN_AT: [i32; 3] = [0, 1, 0];
const SPAWN_AT: [i32; 3] = [1, 1, 1];

/// Alice (session 1, entity 41) in a coin game of the made-up map, her outbox drained: the
/// fixture, her account and outbox, its world, what her join sent and the map's folder.
struct CoinGame {
    f: Fixture,
    alice: AccountId,
    to_alice: OutboxReader,
    world: WorldId,
    joined: Vec<RawMessage>,
    _archive: tempfile::TempDir,
}

fn coin_game() -> CoinGame {
    let archive = tempfile::tempdir().unwrap();
    let voxel = |pos, block_type, b| Voxel {
        pos,
        block_type,
        colour: Colour { r: 0, g: 0, b },
        flags: 0,
    };
    let mut voxels: Vec<Voxel> = (-2..=2)
        .flat_map(|x| (-2..=2).map(move |z| voxel([x, 0, z], 3, 9)))
        .collect();
    voxels.push(voxel(COIN_AT, COIN_KIND, 2));
    voxels.push(voxel(SPAWN_AT, 38, SPAWN_TAG));
    let s0 = Object {
        fields: vec![Field {
            number: 6,
            value: Value::Bytes(COIN.as_bytes()),
        }],
    };
    let record = binfab::encode_sections(&[s0, Object::default()]);
    let entities = vec![BlueprintEntity {
        pos: COIN_AT,
        data: record,
    }];
    let bytes = blueprint::encode(&Blueprint::from_voxels(voxels, entities)).unwrap();
    std::fs::write(archive.path().join(format!("e_g_{KEY}.blueprint")), bytes).unwrap();
    let challenge = Challenge {
        key: KEY.to_owned(),
        levels: vec![ChallengeLevel::default()],
        goal: ChallengeGoal::Minigame {
            levels: [(1, (0, 1.0))].into(),
        },
        show: ChallengeShow::Portal {
            placeable: "placeable/portal/minigame_pickup_interactive".to_owned(),
            map: format!("poi/e_g_{KEY}"),
        },
    };
    let challenges = Challenges {
        list: vec![challenge],
        ..Challenges::default()
    };
    let data = MinigamesData::builtin();
    let games = Minigames::new(data, archive.path(), &challenges, &[]);
    let mut f = with_abilities();
    f.host.minigames = Some(Arc::new(games));
    let run = Run {
        key: KEY.to_owned(),
        starts_ms: 0,
        ends_ms: 1_200_000,
    };
    let hosted = f.host.serve_minigame(&mut f.store, KEY, run).unwrap();
    f.hub = hosted.world.id;
    let alice = f.account("Alice");
    let (mut to_alice, mut joined) = f.join(1, alice, 41);
    joined.extend(drain(&mut to_alice));
    CoinGame {
        f,
        alice,
        to_alice,
        world: hosted.world.id,
        joined,
        _archive: archive,
    }
}

/// A host whose classes are the fixture's knight with an Ability1 (slot type 2) from level 1.
fn with_abilities() -> Fixture {
    use crate::world::classes::CLASS_NUMBERS;
    use crate::world::content::PlayerBuilder;
    use crate::world::content::testing::{built, entry};

    let mut knight = built::knight();
    let first = built::item("abilities/zq/first", Some(2));
    knight.abilities.push((1, first));
    let classes = (CLASS_NUMBERS.iter())
        .map(|(number, _)| (*number, knight.clone()))
        .collect();
    let dodge = vec![built::item("ability_dodge", Some(20))];
    let players =
        PlayerBuilder::from_parts(classes, dodge, Vec::new(), BaseStats::of(Data::builtin()));
    Fixture::with_hub_entry(Arc::new(entry::hub(players, None)), None, FIRST_ID)
}

/// The world cell of the made-up map's cell `local`, as data's offset stands it.
fn cell(local: [i32; 3]) -> [i32; 3] {
    let offset = MinigamesData::builtin().offset;
    [0, 1, 2].map(|axis| offset[axis] + local[axis])
}

/// How many of `messages` change the scoreboard.
fn board_changes(messages: &[RawMessage]) -> usize {
    let updates = messages
        .iter()
        .filter(|message| message.type_id == wire::WorldEntityUpdate::TYPE_ID);
    let changes = updates.filter(|message| {
        update_components(message)
            .iter()
            .any(|(c, _)| *c == SCOREBOARD_COMPONENT)
    });
    changes.count()
}

/// The changes of `component` that the entity updates of `entity` among `messages` carry.
fn deltas(messages: &[RawMessage], entity: u64, component: u64) -> Vec<Vec<u8>> {
    let updates = messages.iter().filter(|message| {
        message.type_id == wire::WorldEntityUpdate::TYPE_ID
            && message.field(0).and_then(|f| f.value.as_int()) == Some(i128::from(entity))
    });
    let bodies = updates.flat_map(update_components);
    bodies
        .filter(|(c, _)| *c == component)
        .map(|(_, body)| body)
        .collect()
}

/// The scoreboard's row is keyed by the player's social id (its account), as the client finds its
/// own row and shows its points under the timer. It is not keyed by its entity id. f0 is its
/// entity, f11 the key (103-457 `FUN_140738f60`; seen f11 the key).
#[test]
fn row_keyed_by_social_id() {
    let CoinGame {
        alice: account,
        joined,
        ..
    } = coin_game();
    assert_ne!(account.0, 41);
    let board = joined.iter().find_map(|message| {
        let entity = message.field(0).and_then(|f| f.value.as_int())?;
        let body = deltas(
            std::slice::from_ref(message),
            entity as u64,
            SCOREBOARD_COMPONENT,
        );
        let body = body.into_iter().next()?;
        let view = ComponentView::parse_delta(SCOREBOARD_COMPONENT, &body).ok()?;
        view.patch(0, 4)
    });
    let rows = board.expect("no row at the join");
    let [(key, Change::Replace(Val::Obj(row)))] = &rows.entries[..] else {
        panic!("{rows:?}");
    };
    assert_eq!(*key, account.0.cast_unsigned());
    assert_eq!(row.get(0, 0), Some(&Val::I64(41)));
    assert_eq!(row.get(0, 11), Some(&Val::I64(account.0)));
}

/// The join bars every ride (the map holds no ride rule tag; seen [1, 1, 1, 1]) and locks slot
/// types 1, 2 and 3 (0x14 f7). A begin of an ability at one of them is no begin of the bar's,
/// while the basic attack's still is.
#[test]
fn join_bars_rides_and_abilities() {
    let CoinGame { f, joined, .. } = coin_game();
    let session = SessionId(1);
    assert_eq!(f.host.inbox(session).unwrap().barred_rides(), ALL_RIDES);
    let locks = deltas(&joined, 41, wires::CLASS)
        .into_iter()
        .find_map(|body| {
            let view = ComponentView::parse_delta(wires::CLASS, &body).ok()?;
            view.patch(0, 7)
        });
    let locks = locks.expect("no slot lock at the join");
    let locked: Vec<u64> = locks.entries.iter().map(|(slot, _)| *slot).collect();
    assert_eq!(locked, [1, 2, 3]);
    let bar = f.host.usable_bar(session).unwrap();
    let slots: Vec<(Option<i64>, &(String, u64))> = (bar.iter())
        .map(|item| (f.host.bar_slot_type(session, &item.0), item))
        .collect();
    let at = |locked: bool| {
        let found = slots
            .iter()
            .find(|(slot, _)| slot.is_some_and(|slot| (1..=3).contains(&slot) == locked));
        let (_, (path, id)) = found.unwrap_or_else(|| panic!("{slots:?}"));
        (path.clone(), *id)
    };
    let ((ability, id), (free, free_id)) = (at(true), at(false));
    assert!(!f.host.on_bar(session, id, &ability), "{ability}");
    assert!(f.host.on_bar(session, free_id, &free), "{free}");
}

/// A coin a player took stays taken in a column built again, as a column sent after (past the
/// draw distance, a teleport's) carries it, and a second pass takes it no more.
#[test]
fn taken_coin_stays_taken() {
    let CoinGame {
        mut f,
        mut to_alice,
        world,
        ..
    } = coin_game();
    // Past the lobby and the countdown: the game plays.
    f.host
        .think(&mut f.store, Instant::now() + Duration::from_secs(25));
    drain(&mut to_alice);
    let [x, y, z] = cell(COIN_AT);
    let on_coin = [x as f32 + 0.5, y as f32, z as f32 + 0.5];
    f.moved(1, on_coin);
    assert_eq!(board_changes(&drain(&mut to_alice)), 1, "the coin's points");
    let instance = f.host.registry().instance(world).unwrap();
    let origin = column_origin(x, z);
    let blob = instance.column(origin, false).unwrap().unwrap().column;
    let column = KiwiColumn::decode(&kiwi::inflate_column(&blob).unwrap()).unwrap();
    let chunk = &column.chunks[usize::try_from(y / 16).unwrap()];
    let local = [x - origin[0], y % 16, z - origin[1]];
    let records = chunk.records().unwrap().block_entities;
    let record = records.iter().find(|record| record.pos == local).unwrap();
    assert_eq!(record.body, minigame::coin_body(COIN, &[EntityId(41)]));
    assert_eq!(
        instance.body_at(BlockPos::new(x, y, z)).as_deref(),
        Some(&minigame::coin_body(COIN, &[EntityId(41)])[..])
    );
    // Back off it and on again: nothing changes.
    f.moved(1, [on_coin[0] + 3.0, on_coin[1], on_coin[2]]);
    f.moved(1, on_coin);
    assert_eq!(board_changes(&drain(&mut to_alice)), 0);
}

/// A fall below the map kills the player, with no respawn screen. A late move of the fall kills it
/// no more. The server brings it back at the map's spawn tag after the respawn rule's 3 s (a coin
/// game's death and respawn).
#[test]
fn fall_out_respawns_at_spawn() {
    let CoinGame {
        mut f,
        mut to_alice,
        world,
        ..
    } = coin_game();
    let session = SessionId(1);
    let [x, y, z] = cell(COIN_AT);
    let below = y as f32 - 1.0 - tuning().void.below_map - 1.0;
    f.moved(1, [x as f32, below, z as f32]);
    let told = names(&drain(&mut to_alice));
    assert!(f.host.registry().is_dead(session), "{told:?}");
    for name in ["OnPlayerDeath", "ShowDeathUI"] {
        assert!(told.iter().any(|told| told == name), "{name}: {told:?}");
    }
    f.moved(1, [x as f32, below - 5.0, z as f32]);
    assert!(
        !names(&drain(&mut to_alice))
            .iter()
            .any(|n| n == "OnPlayerDeath")
    );

    f.host
        .think(&mut f.store, Instant::now() + Duration::from_secs(4));
    let told = names(&drain(&mut to_alice));
    assert!(!f.host.registry().is_dead(session), "{told:?}");
    for name in ["PlayerSpawned", "OnPlayerResurrect"] {
        assert!(told.iter().any(|told| told == name), "{name}: {told:?}");
    }
    let at = f
        .host
        .registry()
        .instance(world)
        .unwrap()
        .player(session)
        .unwrap();
    let spawn = minigame::spawn_at(cell(SPAWN_AT));
    assert_eq!(at.position.to_array(), spawn);
}

/// A hub that a fresh hub took over from and one made beside a full hub stand the coin game's and
/// the PvP match's portals and an event's givers as the hub logins go to does. The portals work,
/// and go with their run and match.
#[test]
fn every_hub_stands_its_portals() {
    use crate::world::content::{Override, Today};
    use crate::world::host::OpenMatch;
    use libretrv_world::adventures::AdventuresData;

    let CoinGame { mut f, .. } = coin_game();
    let retired = f.host.registry().hub().unwrap();
    let beside = libretrv_world::Overflow::Hub;
    let overflow = f.host.serve_overflow(&mut f.store, retired, beside, 1);
    let overflow = overflow.unwrap().world.id;
    f.host.retire_hub(overflow);
    assert_eq!(f.host.registry().hub(), None);

    let run = Run {
        key: KEY.to_owned(),
        starts_ms: 0,
        ends_ms: i64::MAX,
    };
    *f.host.challenge_override.lock().unwrap() = Override::Run(run);
    let pvp = MinigamesData::builtin().pvp.modes["dm_10"].portal.clone();
    *f.host.pvp_open.lock().unwrap() = Some(OpenMatch {
        world: f.hub,
        portal: pvp.clone(),
    });
    let (event, row) = AdventuresData::builtin().events.iter().next().unwrap();
    f.host.today = Today {
        until: i64::MAX,
        events: [event.clone()].into_iter().collect(),
        ..Today::default()
    };
    let follow = |f: &mut Fixture| {
        f.host.follow_event_adventures(&mut f.store);
        f.host.follow_minigames(&mut f.store, Instant::now());
        f.host.follow_matches(&mut f.store, Instant::now());
    };
    follow(&mut f);
    let coins = "placeable/portal/minigame_pickup_interactive";
    let match_world = f.hub;
    for (session, hub) in [(2, retired), (3, overflow)] {
        f.hub = hub;
        let account = f.account(&format!("Player{session}"));
        f.join(session, account, 40 + session);
        let session = SessionId(session);
        f.host.members.get_mut(&session).unwrap().mastery.level = 10;
        let entity = |path: &str| {
            let hub = f.host.registry().instance(hub).unwrap();
            let object = (hub.objects()).find(|object| object.path.eq_ignore_ascii_case(path));
            let entity = object.unwrap_or_else(|| panic!("no {path}")).entity;
            entity.unwrap().0.cast_signed()
        };
        entity(&row.givers[0].prefab);
        assert!(f.host.minigame_portal_use(session, entity(coins)));
        let led = f.host.pvp_portal_use(session, entity(&pvp));
        assert_eq!(led, Some(match_world));
    }

    *f.host.challenge_override.lock().unwrap() = Override::Stopped { until_ms: i64::MAX };
    *f.host.pvp_open.lock().unwrap() = None;
    follow(&mut f);
    for hub in [retired, overflow] {
        let hub = f.host.registry().instance(hub).unwrap();
        let mut portals = hub.objects().filter(|o| o.path == coins || o.path == pvp);
        assert!(portals.next().is_none());
    }
}
